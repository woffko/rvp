// Drives a running RVP's remote control page (M21) as a phone does, in a
// headless Chromium: `rvp --selftest=m21 --phone-serve=60` writes the
// pairing address into its output and allows the phone (over HTTPS with
// `--phone-https`).
//
//   node rvp.mjs PLAYWRIGHT CHROMIUM RVP_OUTPUT OUT
//
// PLAYWRIGHT is playwright-core's folder, CHROMIUM a headless shell,
// RVP_OUTPUT the file RVP's output goes to, OUT a folder for the pictures.
// Prints `check` lines and ends with 1 when one failed.
import { mkdirSync, readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join, resolve } from 'node:path'
import { connect } from 'node:tls'

const [playwright, chromium, output, out] = process.argv.slice(2).map(path => resolve(path))
const { chromium: browserType } = createRequire(import.meta.url)(playwright)
mkdirSync(out, { recursive: true })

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
const written = pattern => {
  try {
    return (readFileSync(output, 'utf8').match(pattern) || [])[1] || ''
  } catch {
    return ''
  }
}

let browser
try {
  const said = () => written(/m21_code url=(https?:\S+)/)
  check('rvp_shows_a_code', await until(said, 60000))
  const { protocol, hostname, port } = new URL(said())
  if (protocol === 'https:') {
    // The certificate is the one RVP's settings page shows.
    const certificate = await new Promise((done, failed) => {
      const socket = connect({ host: hostname, port, rejectUnauthorized: false }, () => {
        done(socket.getPeerCertificate().fingerprint256)
        socket.destroy()
      }).on('error', failed)
    })
    check('fingerprint_agrees', certificate.replaceAll(':', ' ') === written(/m21_fingerprint ([0-9A-F ]+)/).trim(), certificate)
  }
  browser = await browserType.launch({ executablePath: chromium })
  const context = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 390, height: 780 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true })
  const page = await context.newPage()
  const complaints = []
  page.on('console', message => { if (message.type() === 'error') complaints.push(message.text()) })
  page.on('pageerror', error => complaints.push(String(error)))
  await page.goto(said())
  const digits = await page.waitForSelector('#pairing-code:not([hidden])').then(found => found.textContent()).catch(() => '')
  await page.screenshot({ path: join(out, 'rvp-digits.png') })
  check('pairs', await until(() => page.isVisible('#remote')))
  check('digits_agree', digits !== '' && digits === written(/m21_asked code=(\d+)/), digits)
  const title = () => page.textContent('#title')
  check('shows_the_file', await until(async () => (await title()).includes('fixture-60s')), await title())
  // Its time moves with RVP's.
  const time = await page.textContent('#time')
  check('time_moves', await until(async () => await page.textContent('#time') !== time, 3000), time)
  const icon = () => page.getAttribute('#play-pause use', 'href')
  const press = async (name, action, seen) => {
    const start = Date.now()
    await action()
    check(name, await until(seen), `${Date.now() - start} ms`)
  }
  await press('pauses', () => page.tap('#play-pause'), async () => await icon() === '#play')
  const sound = await page.locator('#volume-bar').boundingBox()
  const volume = await page.textContent('#volume-text')
  await press('volume', () => page.touchscreen.tap(sound.x + sound.width * 0.3, sound.y + sound.height / 2),
    async () => await page.textContent('#volume-text') !== volume)
  await press('mutes', () => page.tap('#mute-button'), async () => await page.getAttribute('#mute-button', 'aria-pressed') === 'true')
  await page.tap('#show-list')
  check('lists_the_file', await until(async () => (await page.textContent('#entries')).includes('fixture-60s')))
  await page.tap('#show-player')
  await page.screenshot({ path: join(out, 'rvp-player.png') })
  await press('plays', () => page.tap('#play-pause'), async () => await icon() === '#pause')
  await press('seeks', () => page.tap('[data-by="10"]'), async () => !/^0:0/.test(await page.textContent('#time')))
  // With the sound back the self-test removes the phone.
  await page.tap('#mute-button')
  check('removed_phone_is_told', await until(() => page.isVisible('#pairing'), 20000), await page.textContent('#pairing-title'))
  check('no_complaints', complaints.filter(text => !/401/.test(text)).length === 0, complaints.join(' | '))
} catch (error) {
  check('no_error', false, String(error))
} finally {
  await browser?.close()
}
console.log(`status failures=${failures}`)
process.exitCode = failures ? 1 : 0
