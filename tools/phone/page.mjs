// Drives RVP's remote control page (M21) in a headless Chromium with a
// phone's screen against `phone_page`, the player that only pretends:
//
//   node page.mjs PLAYWRIGHT CHROMIUM PHONE_PAGE OUT [LANGUAGE] [https]
//
// PLAYWRIGHT is playwright-core's folder, CHROMIUM a headless shell,
// PHONE_PAGE the built example, OUT a folder for the pictures, LANGUAGE one
// of shell/i18n's (English without it). Prints `check` lines and ends with
// 1 when one failed.
import { spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const [playwright, chromium, program, out] = process.argv.slice(2, 6).map(path => resolve(path))
const https = process.argv.slice(6).includes('https')
const language = process.argv.slice(6).find(word => word !== 'https') || 'en'
const { chromium: browserType } = createRequire(import.meta.url)(playwright)
// The texts as RVP's window hands them over (PhoneTexts.qml), in the
// language's translation.
const shell = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'shell')
const plain = text => text.replace(/&(lt|gt|quot|apos|amp);/g, (_, name) => ({ lt: '<', gt: '>', quot: '"', apos: "'", amp: '&' })[name])
const texts = { language: language.replace('_', '-') }
for (const [, name, source] of readFileSync(join(shell, 'qml', 'PhoneTexts.qml'), 'utf8').matchAll(/"([a-z-]+)": qsTr\("([^"]*)"\)/g))
  texts[name] = source
if (language !== 'en') {
  const file = readFileSync(join(shell, 'i18n', `qml_${language}.ts`), 'utf8')
  const context = file.split('<context>').find(part => part.includes('<name>PhoneTexts</name>')) || ''
  const translated = new Map([...context.matchAll(/<source>([^<]*)<\/source>[^]*?<translation>([^<]*)<\/translation>/g)]
    .map(([, source, translation]) => [plain(source), plain(translation)]))
  for (const name of Object.keys(texts))
    if (name !== 'language') texts[name] = translated.get(texts[name]) ?? `? ${texts[name]}`
}
const text = name => texts[name] || name
mkdirSync(out, { recursive: true })
const folder = mkdtempSync(join(tmpdir(), 'rvp-phone-page-'))
writeFileSync(join(folder, 'texts.json'), JSON.stringify(texts))
const rvp = spawn(program, [folder, join(folder, 'texts.json'), 'allow', ...(https ? ['https'] : [])], { stdio: ['pipe', 'pipe', 'pipe'] })
let printed = ''
let commands = ''
rvp.stdout.on('data', data => { printed += data })
rvp.stderr.on('data', data => { commands += data })

let failures = 0
const check = (name, passed, detail = '') => {
  console.log(`check ${name}=${passed ? 'PASS' : 'FAIL'} ${detail}`)
  failures += passed ? 0 : 1
}
const until = async (what, limit = 10000) => {
  const end = Date.now() + limit
  while (Date.now() < end) {
    if (await what()) return true
    await new Promise(done => setTimeout(done, 25))
  }
  return false
}
const pause = ms => new Promise(done => setTimeout(done, ms))
const codes = () => printed.match(/https?:\S+#[0-9a-f]{32}/g) || []

let browser
try {
  await until(() => codes().length === 1)
  browser = await browserType.launch({ executablePath: chromium })
  const context = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 390, height: 780 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true })
  const page = await context.newPage()
  const complaints = []
  page.on('console', message => { if (message.type() === 'error') complaints.push(message.text()) })
  page.on('pageerror', error => complaints.push(String(error)))
  const picture = name => page.screenshot({ path: join(out, `${name}.png`) })
  const heard = async (part, action) => {
    const before = commands.length
    await action()
    const came = await until(() => commands.slice(before).includes(part))
    check(`command_${part}`, came, commands.slice(before).trim().slice(0, 80))
  }

  // Pairing: the digits show on both sides, and the secret leaves the
  // address.
  await page.goto(codes()[0])
  const digits = await page.waitForSelector('#pairing-code:not([hidden])').then(found => found.textContent()).catch(() => '')
  const paired = await until(() => page.isVisible('#remote'))
  check('pairs', paired, await page.textContent('#pairing-title'))
  check('digits_agree', digits !== '' && printed.includes(digits), digits)
  check('secret_leaves_the_address', !page.url().includes('#'), page.url().replace(/\d+/g, 'N'))
  await picture('player')
  check('title', (await page.textContent('#title')).includes('A Film'))

  await heard('PlayPause', () => page.tap('#play-pause'))
  check('shows_paused', await until(async () => await page.getAttribute('#play-pause use', 'href') === '#play'))
  await heard('By(10.0)', () => page.tap('[data-by="10"]'))
  await heard('Next', () => page.tap('[data-command=next]'))
  check('says_what_failed', await until(async () => await page.isVisible('#lost')), await page.textContent('#lost'))
  await heard('Mute', () => page.tap('#mute-button'))
  await heard('SetRepeat(Album)', () => page.tap('#repeat-button'))
  await until(async () => await page.getAttribute('#repeat-button', 'aria-pressed') === 'true')
  await heard('SetRepeat(Item)', () => page.tap('#repeat-button'))
  const bar = await page.locator('#position').boundingBox()
  await heard('To(', () => page.touchscreen.tap(bar.x + bar.width / 2, bar.y + bar.height / 2))
  check('position_moves', await until(async () => /^(50|51):/.test(await page.textContent('#time'))), await page.textContent('#time'))
  const sound = await page.locator('#volume-bar').boundingBox()
  await heard('percent: Some(', () => page.touchscreen.tap(sound.x + sound.width * 0.25, sound.y + sound.height / 2))

  await page.tap('#show-tracks')
  await picture('tracks')
  await heard('Track(Audio, Some(2))', () => page.tap('#audio button:nth-child(2)'))
  check('track_marked', await until(async () => await page.getAttribute('#audio button:nth-child(2)', 'aria-pressed') === 'true'))
  await heard('Track(Subtitle, None)', () => page.tap('#subtitle button:first-child'))
  await heard('AudioDelay(Later)', () => page.tap('[data-name=audio-delay] button:nth-of-type(2)'))
  check('delay_shows', await until(async () => /0[.,]05/.test(await page.textContent('[data-name=audio-delay] output'))))
  await heard('ToggleSubtitles', () => page.tap('.switch'))

  await page.tap('#show-list')
  await page.waitForSelector('#entries li')
  await picture('playlist')
  check('entries', await page.locator('#entries li').count() === 40)
  await heard('entry: 4,', () => page.tap('#entries li:nth-child(5) button'))
  check('entry_marked', await until(async () => await page.locator('#entries li:nth-child(5) button.on').count() === 1))
  // The playlist changes on the PC: a tap on an old row plays nothing and
  // brings the new ones.
  rvp.stdin.write('edit\n')
  await pause(300)
  await page.tap('#entries li:nth-child(7) button')
  check('old_row_brings_the_new_list', await until(async () => (await page.textContent('#entries li:nth-child(7)')).includes('Film number 7')),
    await page.textContent('#entries li:nth-child(7)'))
  check('old_row_plays_nothing', !(await page.textContent('#title')).includes('Film number 6'), await page.textContent('#title'))
  await page.selectOption('#albums', '1')
  check('empty_list', await until(() => page.isVisible('#empty')))

  // The key is kept for the next visit; the page has no width to scroll.
  await page.reload()
  check('knows_the_phone_again', await until(() => page.isVisible('#title')))
  for (const [width, height] of [[320, 568], [780, 360]]) {
    await page.setViewportSize({ width, height })
    for (const tab of ['player', 'tracks', 'list']) {
      await page.tap(`#show-${tab}`)
      const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
      check(`fits_${width}_${tab}`, wide <= 0, `${wide} pixels too wide`)
      await picture(`${tab}-${width}`)
    }
  }
  // Nothing is cut short on a phone of 360 pixels, the narrowest usual one.
  await page.setViewportSize({ width: 360, height: 740 })
  for (const tab of ['player', 'tracks', 'list']) {
    await page.tap(`#show-${tab}`)
    const cut = await page.evaluate(() => [...document.querySelectorAll('nav span, .step span, h2, .switch span, #empty, .nothing')]
      .filter(shown => shown.offsetParent && shown.scrollWidth > shown.clientWidth).map(shown => shown.textContent))
    check(`whole_texts_${tab}`, cut.length === 0, cut.join(' | '))
    await picture(`${tab}-360`)
  }
  await page.setViewportSize({ width: 390, height: 780 })

  // The PC falls asleep: it refuses nothing and answers nothing.
  await page.tap('#show-player')
  rvp.kill('SIGSTOP')
  await page.tap('#play-pause')
  check('says_when_rvp_is_gone', await until(async () => await page.isVisible('#lost') && await page.textContent('#lost') === text('lost'), 12000))
  await pause(3500)
  check('keeps_saying_it', await page.isVisible('#lost'))
  rvp.kill('SIGCONT')
  check('finds_rvp_again', await until(async () => !await page.isVisible('#lost'), 12000))
  // Requests that fail at once: RVP is off or, over HTTPS, the browser has
  // forgotten that its user went on past the warning. Then a page loaded
  // again asks again.
  await context.route('**/api/**', route => route.abort('failed'))
  // A press ends the wait that is still out.
  await page.tap('#play-pause')
  const offered = await until(() => page.isVisible('#remote .reload'), 20000)
  check(https ? 'offers_to_load_again' : 'offers_no_reload', offered === https
    && (!https || await page.textContent('#remote .reload') === text('reload')))
  await picture('reload')
  await context.unroute('**/api/**')
  if (https) {
    const [other] = await Promise.all([context.waitForEvent('page'), page.tap('#remote .reload')])
    check('loads_again', await until(() => other.isVisible('#title')))
    await other.close()
  }
  check('goes_on_by_itself', await until(async () => !await page.isVisible('#lost') && !await page.isVisible('#remote .reload'), 12000))

  // The user changes to HTTPS and back: this page keeps its key.
  if (!https) {
    // Between the page and its texts: it asks for itself again.
    let loaded = 0
    const count = request => { if (request.isNavigationRequest()) loaded += 1 }
    page.on('request', count)
    await context.route('**/texts.json', route => route.fulfill({ status: 401, json: { error: 'https' } }), { times: 1 })
    await page.reload()
    check('loads_again_for_its_texts', await until(() => page.isVisible('#title')) && loaded === 2, loaded)
    page.off('request', count)
    await context.route('**/api/**', route => route.fulfill({ status: 401, json: { error: 'https' } }))
    await page.reload()
    check('says_when_the_page_went_to_https', await until(async () => await page.isVisible('#pairing') && await page.textContent('#pairing-title') === text('unpaired')))
    await context.unroute('**/api/**')
    check('comes_back_with_its_key', await until(() => page.isVisible('#title')))
  }

  // A second code while the page is open, and one used before: the phone
  // stays paired.
  rvp.stdin.write('code\n')
  await until(() => codes().length === 2)
  await page.goto(codes()[1])
  check('pairs_again', await until(() => (printed.match(/asks:/g) || []).length === 2) && await until(() => page.isVisible('#remote')))
  await page.goto(codes()[0])
  check('old_code_changes_nothing', await until(async () => await page.isVisible('#lost') && await page.textContent('#lost') === text('code-used'))
    && await page.isVisible('#title'), await page.textContent('#lost'))
  await picture('old-code')

  // Removed on the PC.
  await page.reload()
  await until(() => page.isVisible('#remote'))
  // Until the use of its key is written.
  await pause(500)
  rmSync(join(folder, 'phone-page', 'phones.json'))
  await page.tap('#play-pause')
  check('removed_phone_is_told', await until(async () => await page.textContent('#pairing-title') === text('unpaired')), await page.textContent('#pairing-title'))
  // A refused request is a failed one to the browser's console, and so are
  // a handshake with the RVP that was held and those let fail above.
  const own = complaints.filter(line => !/status of 4\d\d|net::ERR_(TIMED_OUT|FAILED)/.test(line))
  check('no_complaints', own.length === 0, own.join(' | ').slice(0, 300))
} catch (error) {
  check('ran_to_the_end', false, String(error).slice(0, 400))
} finally {
  await browser?.close()
  rvp.stdin.write('quit\n')
  rvp.kill()
  rmSync(folder, { recursive: true, force: true })
}
console.log(`status failures=${failures}`)
process.exit(failures ? 1 : 0)
