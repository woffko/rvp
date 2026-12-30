// RVP's remote control page (M21). The exchange with RVP is written down in
// crates/app/src/phone/mod.rs: change both together. A page on plain HTTP
// has no crypto.subtle, so SHA-256 (FIPS 180-4) and HMAC (RFC 2104) are
// here; crates/app/tests/phone.rs checks them against the standard vectors.
'use strict'

const bytesOf = text => new TextEncoder().encode(text)
const hex = bytes => Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')

const ROUNDS = (() => {
  const words = []
  for (let n = 2; words.length < 64; n++) {
    let prime = true
    for (let d = 2; d * d <= n; d++) prime = prime && n % d !== 0
    if (prime) words.push(Math.floor((Math.cbrt(n) % 1) * 2 ** 32) | 0)
  }
  return words
})()

function sha256(message) {
  const state = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]
  const padded = new Uint8Array(((message.length + 8 >> 6) + 1) * 64)
  padded.set(message)
  padded[message.length] = 0x80
  const view = new DataView(padded.buffer)
  view.setUint32(padded.length - 8, Math.floor(message.length / 2 ** 29))
  view.setUint32(padded.length - 4, message.length << 3 >>> 0)
  const turn = (word, by) => word >>> by | word << 32 - by
  const w = new Int32Array(64)
  for (let at = 0; at < padded.length; at += 64) {
    for (let i = 0; i < 16; i++) w[i] = view.getInt32(at + i * 4)
    for (let i = 16; i < 64; i++) {
      const a = w[i - 15], b = w[i - 2]
      w[i] = w[i - 16] + w[i - 7] + (turn(a, 7) ^ turn(a, 18) ^ a >>> 3) + (turn(b, 17) ^ turn(b, 19) ^ b >>> 10) | 0
    }
    let [a, b, c, d, e, f, g, h] = state
    for (let i = 0; i < 64; i++) {
      const one = h + (turn(e, 6) ^ turn(e, 11) ^ turn(e, 25)) + (e & f ^ ~e & g) + ROUNDS[i] + w[i] | 0
      const two = (turn(a, 2) ^ turn(a, 13) ^ turn(a, 22)) + (a & b ^ a & c ^ b & c) | 0
      h = g; g = f; f = e; e = d + one | 0; d = c; c = b; b = a; a = one + two | 0
    }
    ;[a, b, c, d, e, f, g, h].forEach((word, i) => { state[i] = state[i] + word | 0 })
  }
  const out = new DataView(new ArrayBuffer(32))
  state.forEach((word, i) => out.setInt32(i * 4, word))
  return new Uint8Array(out.buffer)
}

function hmac(key, message) {
  const block = new Uint8Array(64)
  block.set(key.length > 64 ? sha256(key) : key)
  const inner = new Uint8Array(64 + message.length)
  inner.set(block.map(byte => byte ^ 0x36))
  inner.set(message, 64)
  const outer = new Uint8Array(96)
  outer.set(block.map(byte => byte ^ 0x5c))
  outer.set(sha256(inner), 64)
  return sha256(outer)
}

// What the phone and RVP each derive while pairing.
function derive(secret, host, phone, rvp) {
  const part = what => hmac(bytesOf(secret), bytesOf(`${what}\n${host}\n${phone}\n${rvp}\n`))
  const code = part('RVP-PHONE-CODE')
  return {
    key: hex(part('RVP-PHONE-KEY')),
    id: hex(part('RVP-PHONE-ID')).slice(0, 16),
    proof: hex(part('RVP-PHONE-PROOF')),
    code: String(new DataView(code.buffer).getUint32(0) % 10000).padStart(4, '0'),
  }
}

function signature(key, scheme, host, id, nonce, method, target, body) {
  return hex(hmac(bytesOf(key), bytesOf(`${scheme}\n${host}\n${id}\n${nonce}\n${method}\n${target}\n${body}`)))
}

// Seconds as 1:02:03 or 2:03.
function clock(seconds) {
  const whole = Math.max(0, Math.floor(seconds))
  const two = number => String(number).padStart(2, '0')
  const hours = Math.floor(whole / 3600), minutes = Math.floor(whole / 60) % 60
  return hours > 0 ? `${hours}:${two(minutes)}:${two(whole % 60)}` : `${minutes}:${two(whole % 60)}`
}

// The tests read the functions above without a page.
if (typeof document !== 'undefined') start()
else if (typeof module !== 'undefined') module.exports = { sha256, hmac, derive, signature, clock, hex, bytesOf }

function start() {
  const STORE = 'rvp-phone'
  // A nonce serves 20 s (RVP's nonce::LIFE).
  const NONCE_LIFE = 15000
  const POLL = 25
  // The longest wait for any other answer, ms: a PC that sleeps or left the
  // network does not refuse a request, it never answers.
  const ANSWER = 8000
  // How long RVP does not answer over HTTPS before the page offers to load
  // itself again, ms.
  const RELOAD = 10000
  // How long RVP asks its user about a phone, ms (RVP's pair::ASK_LIFE).
  const ASK_LIFE = 120000
  const host = location.host
  const $ = id => document.getElementById(id)
  let texts = {}
  const text = name => texts[name] || name

  // The phone's ID and key; kept by the browser for this address, where
  // another tab may have put newer ones.
  let refused = null
  function kept() {
    try {
      const known = JSON.parse(localStorage.getItem(STORE))
      const valid = known && /^[0-9a-f]{16}$/.test(known.id) && /^[0-9a-f]{64}$/.test(known.key)
      return valid && known.id !== refused ? known : null
    } catch { return null }
  }
  let phone = kept()

  // The QR code's secret, taken out of the address at once: a page loaded
  // again must not pair again. (The browser's history can keep it; RVP
  // takes it once only.)
  let secret = null
  // The one RVP is asked about now: scanned again, it is no other.
  let pairing = null
  function takeSecret() {
    const found = /^#([0-9a-f]{32})$/.exec(location.hash)
    if (location.hash) history.replaceState(null, '', '/')
    if (!found || found[1] === pairing) return false
    secret = found[1]
    return true
  }

  // --- Requests ---

  let spare = null
  async function nonce(signal) {
    if (spare && Date.now() - spare.at < NONCE_LIFE) {
      const known = spare.text
      spare = null
      return known
    }
    const answer = await fetch('/api/nonce', { cache: 'no-store', signal })
    const data = await answer.json()
    if (!answer.ok) throw new Refusal(answer.status, data.error || 'busy')
    return data.nonce
  }

  class Refusal extends Error {
    constructor(status, word) {
      super(word)
      this.status = status
      this.word = word
    }
  }

  // Without a signal of the caller's the request ends by itself.
  async function ask(method, target, value, { signal, ...how } = {}) {
    if (signal) return exchange(method, target, value, how, signal)
    const limit = new AbortController()
    const timer = setTimeout(() => limit.abort(), ANSWER)
    try {
      return await exchange(method, target, value, how, limit.signal)
    } finally {
      clearTimeout(timer)
    }
  }

  async function exchange(method, target, value, { scheme = 'RVP-PHONE', id = phone.id, key = phone.key }, signal) {
    const body = value === undefined ? '' : JSON.stringify(value)
    for (let again = false; ; again = true) {
      const once = await nonce(signal)
      const headers = {
        Authorization: `${scheme} phone=${id}, nonce=${once}, `
          + `signature=${signature(key, scheme, host, id, once, method, target, body)}`,
      }
      if (body) headers['Content-Type'] = 'application/json'
      const answer = await fetch(target, { method, headers, body: body || undefined, cache: 'no-store', signal })
      const next = answer.headers.get('RVP-Nonce')
      if (next) spare = { text: next, at: Date.now() }
      const data = await answer.json()
      if (answer.ok) return data
      if (data.error === 'nonce' && !again) continue
      throw new Refusal(answer.status, data.error)
    }
  }

  // --- Pairing ---

  function showPairing(title, note, code) {
    $('remote').hidden = true
    $('pairing').hidden = false
    $('pairing-title').textContent = text(title)
    $('pairing-text').textContent = note ? text(note) : ''
    $('pairing-code').hidden = !code
    $('pairing-code').textContent = code || ''
  }

  function browserName() {
    const agent = navigator.userAgent
    const find = pairs => (pairs.find(([part]) => agent.includes(part)) || [])[1]
    const browser = find([['Firefox', 'Firefox'], ['FxiOS', 'Firefox'], ['EdgA', 'Edge'], ['EdgiOS', 'Edge'], ['Edg/', 'Edge'],
      ['SamsungBrowser', 'Samsung Internet'], ['OPR', 'Opera'], ['CriOS', 'Chrome'], ['Chrome', 'Chrome'], ['Safari', 'Safari']])
    const system = find([['Android', 'Android'], ['iPhone', 'iPhone'], ['iPad', 'iPad'], ['Windows', 'Windows'],
      ['Macintosh', 'Mac'], ['Linux', 'Linux']])
    return [browser || 'Browser', system].filter(Boolean).join(', ')
  }

  // Why it failed, as a text's name; null when it did not.
  async function pair() {
    const mine = secret
    secret = null
    pairing = mine
    showPairing('connecting')
    const random = hex(crypto.getRandomValues(new Uint8Array(16)))
    try {
      const answer = await ask('POST', '/api/pair', { phone: random, name: browserName() },
        { scheme: 'RVP-PAIR', id: 'new', key: mine })
      const both = derive(mine, host, random, answer.rvp)
      if (both.proof !== answer.proof) throw new Refusal(403, 'refused')
      showPairing('confirm', 'confirm-note', both.code)
      const end = Date.now() + ASK_LIFE
      for (;;) {
        // Another code was scanned meanwhile.
        if (secret !== null) return null
        let heard
        const asked = Date.now()
        const limit = new AbortController()
        const timer = setTimeout(() => limit.abort(), (POLL + 5) * 1000)
        try {
          heard = await ask('GET', `/api/pair?wait=${POLL}`, undefined, { id: both.id, key: both.key, signal: limit.signal })
        } catch (failure) {
          if (failure instanceof Refusal && failure.status !== 503) throw failure
          // A phone that slept through the end asks once more: RVP keeps
          // its answer for a while.
          if (asked > end) throw new Refusal(0, 'lost')
          await pause(1000)
          continue
        } finally {
          clearTimeout(timer)
        }
        if (heard.pair === 'allowed') break
        if (heard.pair === 'refused') throw new Refusal(403, 'refused')
      }
      phone = { id: both.id, key: both.key }
      try { localStorage.setItem(STORE, JSON.stringify(phone)) } catch { /* Kept until the page closes. */ }
      return null
    } catch (failure) {
      let word = failure instanceof Refusal ? failure.word : 'lost'
      if (word === 'busy') word = 'lost'
      if (word !== 'refused' && word !== 'lost') word = 'code-used'
      showPairing(word, 'scan')
      return word
    } finally {
      pairing = null
    }
  }

  const pause = ms => new Promise(done => setTimeout(done, ms))

  // --- The state ---

  let state = null
  // When it came: the position runs on from there.
  let came = 0
  let poll = null
  let version

  function position() {
    if (!state) return 0
    const ran = state.state === 'playing' ? (Date.now() - came) / 1000 * state.speed : 0
    return Math.min(state.position + ran, state.duration ?? Infinity)
  }

  // A browser takes RVP's own certificate for a while only after its user
  // went on past the warning; then its requests fail as if RVP were gone,
  // and only a page loaded again shows the warning again.
  // (Those come back at once; one that runs into its limit went to a PC
  // that sleeps.) It loads in another tab: this one goes on by itself once
  // RVP answers, which a browser's error page would not.
  let gone = 0
  function reloadable(failed) {
    if (!failed) gone = 0
    else if (gone === 0) gone = Date.now()
    const offer = failed && location.protocol === 'https:' && navigator.onLine && Date.now() - gone > RELOAD
    for (const link of document.querySelectorAll('.reload')) link.hidden = !offer
  }

  async function follow() {
    if (!state) showPairing('connecting')
    for (;;) {
      // A new code was scanned meanwhile.
      if (secret !== null) return
      if (document.hidden) {
        await new Promise(done => document.addEventListener('visibilitychange', done, { once: true }))
        continue
      }
      poll = new AbortController()
      // The first answer comes at once, the others after a wait. A PC that
      // sleeps or a changed network leaves a request that never ends.
      let late = false
      const most = version === undefined ? ANSWER : (POLL + 5) * 1000
      const asked = Date.now()
      const limit = setTimeout(() => {
        // Not when the phone slept: that says nothing about RVP.
        late = !document.hidden && Date.now() - asked < most + 2000
        poll.abort()
      }, most)
      try {
        const target = version === undefined ? '/api/status' : `/api/status?since=${version}&wait=${POLL}`
        const answer = await ask('GET', target, undefined, { signal: poll.signal })
        version = answer.version
        state = answer
        came = Date.now()
        if (away) lost(null)
        away = false
        reloadable(false)
        show()
      } catch (failure) {
        if (failure instanceof Refusal) reloadable(false)
        if (failure instanceof Refusal && failure.word === 'unpaired') return
        if (failure instanceof Refusal && failure.word === 'https') {
          // The user chose HTTPS: another page, with a code of its own. This
          // one works again if they change back.
          state = null
          version = undefined
          unpaired()
          await pause(3000)
          continue
        }
        // The next one asks for the state at once.
        version = undefined
        if (poll.signal.aborted && !late) continue
        away = true
        if (state) lost('lost')
        else showPairing('lost')
        reloadable(!late && !(failure instanceof Refusal))
        await pause(1500)
      } finally {
        clearTimeout(limit)
      }
    }
  }

  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && poll && Date.now() - came > 3000) {
      version = undefined
      poll.abort()
    }
  })

  // RVP does not answer.
  let away = false
  let noticeTimer = 0
  function lost(word) {
    clearTimeout(noticeTimer)
    $('lost').hidden = word === null
    if (word !== null) $('lost').textContent = text(word)
  }
  function notice(word) {
    lost(word)
    noticeTimer = setTimeout(() => lost(away ? 'lost' : null), 3000)
  }

  // Sends what a button asks for; the state comes by the long poll. False
  // when RVP did not do it.
  async function send(target, value) {
    try {
      await ask('POST', target, value)
      return true
    } catch (failure) {
      if (!(failure instanceof Refusal)) {
        // The state may be as old: it is asked for again.
        away = true
        lost('lost')
        version = undefined
        poll?.abort()
      } else if (['unpaired', 'https'].includes(failure.word)) unpaired()
      else notice(failure.word === 'busy' ? 'lost' : 'cannot')
      return false
    }
  }
  const command = name => send(`/api/command/${name}`)

  function unpaired() {
    // The key is kept: only a new pairing replaces it.
    showPairing('unpaired', 'scan')
  }

  // --- The page ---

  const setText = (element, value) => { if (element.textContent !== value) element.textContent = value }
  const icon = (button, name) => button.querySelector('use').setAttribute('href', `#${name}`)
  const label = (button, name) => {
    button.setAttribute('aria-label', text(name))
    button.title = text(name)
  }
  const on = (button, value) => {
    button.classList.toggle('on', value)
    button.setAttribute('aria-pressed', String(value))
  }
  function fill(range, value, most) {
    range.max = most
    range.value = value
    range.style.setProperty('--part', `${most > 0 ? value / most * 100 : 0}%`)
  }

  let dragging = false
  let sounding = 0
  function showTime() {
    if (!state || dragging) return
    const length = state.duration ?? 0
    fill($('position'), Math.min(position(), length || 1), length || 1)
    $('position').disabled = !length
    setText($('time'), clock(position()))
    setText($('duration'), length ? clock(length) : '')
  }

  function show() {
    $('pairing').hidden = true
    $('remote').hidden = false
    const open = state.state !== 'stopped'
    setText($('title'), state.title || text('nothing'))
    setText($('album'), open ? state.album_name ?? '' : '')
    document.title = state.title || 'RVP'
    const playing = state.state === 'playing'
    icon($('play-pause'), playing ? 'pause' : 'play')
    label($('play-pause'), playing ? 'pause' : 'play')
    for (const button of document.querySelectorAll('[data-by]')) button.disabled = !open
    if (Date.now() - sounding > 700) {
      fill($('volume-bar'), state.volume, state.volume_max)
      setText($('volume-text'), String(Math.round(state.volume)))
    }
    icon($('mute-button'), state.mute ? 'mute' : 'volume')
    on($('mute-button'), state.mute)
    on($('shuffle-button'), state.shuffle)
    on($('repeat-button'), state.repeat !== 'off')
    label($('repeat-button'), `repeat-${state.repeat}`)
    $('repeat-one').hidden = state.repeat !== 'item'
    on($('fullscreen-button'), state.fullscreen)
    showTime()
    choices($('audio'), state.audio_tracks, id => send('/api/track', { audio: id }), false)
    choices($('subtitle'), state.subtitle_tracks, id => send('/api/track', { subtitle: id }), true)
    $('shown').checked = state.subtitles_shown
    const signed = value => `${value > 0 ? '+' : ''}${value.toLocaleString(undefined, { maximumFractionDigits: 2 })}`
    const delay = value => text('seconds').replace('%1', () => signed(value))
    steps['audio-delay'](delay(state.audio_delay))
    steps['subtitle-delay'](delay(state.subtitle_delay))
    steps.speed(`${state.speed.toLocaleString(undefined, { maximumFractionDigits: 2 })}×`)
    if (!$('tab-list').hidden) list()
  }

  function choices(box, tracks, choose, none) {
    const rows = tracks.map(track => ({ id: track.id, title: track.title, selected: track.selected }))
    if (none && rows.length) rows.unshift({ id: false, title: text('none'), selected: !rows.some(row => row.selected) })
    const now = JSON.stringify(rows)
    if (box.dataset.rows === now) return
    box.dataset.rows = now
    box.replaceChildren(...rows.map(row => {
      const button = document.createElement('button')
      button.textContent = row.title
      button.setAttribute('aria-pressed', String(row.selected))
      button.addEventListener('click', () => choose(row.id))
      return button
    }))
    if (!rows.length) {
      const nothing = document.createElement('p')
      nothing.textContent = text('no-tracks')
      box.append(nothing)
    }
  }

  // The rows with a value between two buttons.
  const steps = {}
  function makeSteps() {
    for (const row of document.querySelectorAll('.step')) {
      const name = document.createElement('span')
      name.textContent = text(row.dataset.name)
      const value = document.createElement('output')
      const button = (sign, action, what) => {
        const made = document.createElement('button')
        made.textContent = sign
        made.setAttribute('aria-label', `${text(row.dataset.name)}: ${text(what)}`)
        made.addEventListener('click', () => command(action))
        return made
      }
      const reset = button('', row.dataset.reset, 'reset')
      reset.className = 'reset'
      reset.append($('reset-icon').content.cloneNode(true))
      row.append(name, button('−', row.dataset.down, 'less'), value, button('+', row.dataset.up, 'more'), reset)
      steps[row.dataset.name] = shown => setText(value, shown)
    }
  }

  // --- The playlist ---

  let chosen = null
  let listed = ''
  // The newest run: the answers of an older one come too late.
  let listing = 0
  async function list(force) {
    // What the lists depend on; the entries can change unseen, so opening
    // the tab asks again.
    const now = JSON.stringify([chosen, state.album, state.entry, state.entries])
    if (now === listed && !force) return
    listed = now
    const run = ++listing
    try {
      const albums = await ask('GET', '/api/albums')
      if (run !== listing) return
      const known = albums.find(album => album.index === chosen) || albums.find(album => album.playing) || albums[0]
      $('albums').replaceChildren(...albums.map(album => {
        const option = document.createElement('option')
        option.value = album.index
        option.textContent = album.name
        option.selected = album === known
        return option
      }))
      const album = known ? await ask('GET', `/api/albums/${known.index}`) : { entries: [] }
      if (run !== listing) return
      const top = $('entries').querySelector('.on') === null
      $('entries').replaceChildren(...album.entries.map(entry => {
        const row = document.createElement('li')
        const button = document.createElement('button')
        const title = document.createElement('span')
        title.textContent = `${entry.index + 1}. ${entry.title}`
        button.append(title)
        if (entry.duration) {
          const time = document.createElement('time')
          time.textContent = clock(entry.duration)
          button.append(time)
        }
        button.classList.toggle('on', album.current === entry.index)
        // The tag says which entry is meant: the playlist may have
        // changed on the PC since, and then RVP plays none.
        button.addEventListener('click', async () => {
          if (!await send(`/api/albums/${album.index}/play/${entry.index}`, { tag: entry.tag })) list(true)
        })
        row.append(button)
        return row
      }))
      $('empty').hidden = album.entries.length > 0
      if (top || force) $('entries').querySelector('.on')?.scrollIntoView({ block: 'center' })
    } catch (failure) {
      if (run === listing) listed = ''
      if (failure instanceof Refusal && ['unpaired', 'https'].includes(failure.word)) unpaired()
    }
  }

  function tab(name) {
    for (const other of ['player', 'tracks', 'list']) {
      $(`tab-${other}`).hidden = other !== name
      $(`show-${other}`).setAttribute('aria-selected', String(other === name))
    }
    scrollTo(0, 0)
    if (name === 'list' && state) list(true)
  }

  function wire() {
    for (const element of document.querySelectorAll('[data-text]')) element.textContent = text(element.dataset.text)
    for (const button of document.querySelectorAll('[data-label]')) label(button, button.dataset.label)
    for (const [bar, name] of [['position', 'position'], ['volume-bar', 'volume'], ['albums', 'playlist']])
      $(bar).setAttribute('aria-label', text(name))
    makeSteps()
    for (const button of document.querySelectorAll('[data-command]'))
      button.addEventListener('click', () => command(button.dataset.command))
    for (const button of document.querySelectorAll('[data-by]'))
      button.addEventListener('click', () => send('/api/seek', { by: Number(button.dataset.by) }))
    $('repeat-button').addEventListener('click', () => {
      const next = { off: 'album', album: 'item', item: 'off' }[state?.repeat ?? 'off']
      command(`repeat-${next}`)
    })
    $('shown').addEventListener('change', () => command('toggle-subtitles'))
    const bar = $('position')
    bar.addEventListener('input', () => {
      dragging = true
      bar.style.setProperty('--part', `${bar.value / bar.max * 100}%`)
      setText($('time'), clock(bar.value))
    })
    bar.addEventListener('change', () => {
      dragging = false
      const to = Number(bar.value)
      if (state) {
        state.position = to
        came = Date.now()
      }
      send('/api/seek', { to })
    })
    // The volume follows the finger: one request at a time, the newest value.
    const volume = $('volume-bar')
    let wanted = null
    let sending = false
    volume.addEventListener('input', async () => {
      sounding = Date.now()
      wanted = Number(volume.value)
      volume.style.setProperty('--part', `${wanted / volume.max * 100}%`)
      setText($('volume-text'), String(Math.round(wanted)))
      if (sending) return
      sending = true
      while (wanted !== null) {
        const percent = wanted
        wanted = null
        await send('/api/volume', { percent })
      }
      sending = false
    })
    for (const name of ['player', 'tracks', 'list']) $(`show-${name}`).addEventListener('click', () => tab(name))
    $('albums').addEventListener('change', () => {
      chosen = Number($('albums').value)
      list(true)
    })
    setInterval(showTime, 250)
    tab('player')
  }

  async function run() {
    for (;;) {
      if (secret !== null) {
        const failed = await pair()
        if (secret !== null) continue
        // A phone that is paired already stays so.
        if (failed !== null && phone !== null) notice(failed)
      }
      if (phone === null) phone = kept()
      if (phone === null) {
        if ($('pairing').hidden) showPairing('welcome', 'scan')
        await new Promise(done => { scanned = done })
        continue
      }
      version = undefined
      await follow()
      if (secret !== null) continue
      unpaired()
      refused = phone.id
      phone = null
      state = null
    }
  }

  // Another code scanned while the page is open, or a key another tab got.
  let scanned = () => {}
  addEventListener('storage', () => scanned())
  document.addEventListener('visibilitychange', () => scanned())
  addEventListener('hashchange', () => {
    if (!takeSecret()) return
    poll?.abort()
    scanned()
  })
  takeSecret()
  async function start() {
    for (;;) {
      const limit = new AbortController()
      const timer = setTimeout(() => limit.abort(), ANSWER)
      try {
        const answer = await fetch('/texts.json', { cache: 'no-store', signal: limit.signal })
        if (answer.status === 401) {
          // The user chose HTTPS since this page came: it leads there.
          location.reload()
          return
        }
        if (!answer.ok) throw new Refusal(answer.status, 'busy')
        texts = await answer.json()
        break
      } catch {
        // The only text there is without them.
        texts = { lost: 'No connection to RVP' }
        showPairing('lost')
        await pause(1500)
      } finally {
        clearTimeout(timer)
      }
    }
    document.documentElement.lang = texts.language || 'en'
    wire()
    run()
  }
  start()
}
