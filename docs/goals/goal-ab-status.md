# Goal AB: the remote control page for a phone's browser (M21, D25)

RVP serves a page to a phone in the home network, with no other program on
the PC or the phone (issue #4). Off by default; the Unified Remote remote
and the API on 127.0.0.1 (M15) stay as they are.

State (2026-12-30): built; checked in WSL and on the Windows VM with a
headless browser, there over the network. HTTP or HTTPS is the user's
choice (D26, 2026-12-29). Open: the owner's try with a phone on Windows and
on Linux, over HTTPS with an iPhone too.

| Step | What | State |
|------|------|-------|
| 1 | The server, pairing, keys, nonces (`crates/app/src/phone`) | done |
| 2 | The page | done |
| 3 | Networks, firewall, the settings page (`shell`) | done |
| 4 | Translations | done |
| 5 | A review by agents that did not write it | done |
| 6 | Checks on Linux and Windows | done |
| 7 | HTTPS as the user's choice (D26) | done |
| 8 | A real phone, over HTTP and over HTTPS | open |

## What was settled

- **HTTP or HTTPS**, the user's choice (D26, the owner, 2026-12-29), HTTP
  by default. Over HTTP others in the network can read the titles, and one
  who can change the traffic could take a phone's key, which controls RVP
  within the fixed list until it is removed; the settings page says both,
  and keys end after 90 days without use. Over HTTPS nobody reads along,
  but every browser warns of a certificate RVP made itself: Chrome asks
  again after a week, Firefox for Android after each restart, and there are
  reports of iPhones that do not get past the warning, which is untried
  here. So HTTPS is not the default.
- **The certificate** (`crates/app/src/phone/certificate.rs`): P-256, for
  the PC's address alone, 800 days, no name of the PC or its user. It stays
  from start to start, since a browser asks again when it changes. An
  authority of RVP's own to install on the phone was left out: it would
  vouch for any site there, and its key would lie on the PC.
- **One kind at a time, on one port.** Both at once would let whoever can
  change the traffic lead a phone back to HTTP. A key serves only over the
  kind of connection it was paired over, so one that leaked over HTTP opens
  nothing after the change; the phone stays listed, marked, and works again
  when the user changes back. No error leads from HTTPS to HTTP: without
  its certificate the page does not listen, nor while RVP cannot read what
  the user chose. A page that runs gets a new certificate in time and goes
  on with the old one until then.
- **TLS from rustls with AWS-LC**, compiled in: Windows' own takes no ECDSA
  key as it is, Linux' OpenSSL differs between releases, and rustls gives up
  its other provider. The program grows by about 2 to 3 MB.
- **Another address.** A browser keeps the key by the address, so the phone
  has to be paired again when the router gives the PC another one. The
  settings page says so and advises a fixed address. No `.local` name: not
  every phone finds one.
- **A home screen icon** on an iPhone may open the page apart from the
  browser, without its storage and so without the key: a bookmark in the
  browser keeps it.
- **Public networks and other subnets.** Windows calls many home networks
  public, and a phone may be in another subnet than the PC. A check box
  says that the chosen network is the user's own; another lets in phones with any local address (RFC 1918).
  Both are kept with that network and end with it. The range alone does not
  open the page: hotels and cafés have the same addresses. Windows gives
  all networks it cannot identify one and the same ID; RVP tells them by
  their adapter, subnet and router, and takes no such Wi-Fi network for the
  user's own.
- **Windows' firewall.** The page does not listen before a rule for RVP's
  program, its port, networks of the chosen one's kind and the addresses
  it serves is there, so Windows never asks by itself (a refusal there
  leaves a rule that blocks).
  The settings page makes the rule with one administrator prompt, and takes
  out a rule that blocks RVP with the same one. A portable copy that moved
  has no rule: the page says so and offers the button again. The installer
  leaves the rule, which names a program that is gone.
- **A wired network on Linux** is remembered by NetworkManager's
  connection, its subnet and its router: the connection alone belongs to
  the network card, whatever cable is in it.
- **On Linux** RVP does not know whether a firewall holds phones back: the
  text beside the QR code names the port to let in.

## Checks

- `crates/app/tests/phone.rs`: pairing, a refused, a removed and a second
  phone, wrong `Host`, `Origin`, signatures, replayed and flooded nonces,
  each command outside the list, long polls, limits per address; the page's
  SHA-256 and HMAC against RVP's on the standard vectors and random input.
  Each test runs over HTTP and over HTTPS; the certificate's and the
  service's own tests are beside them (`certificate.rs`, `service.rs`).
- `tools/phone/page.mjs`: 49 checks over HTTP and 47 over HTTPS of the page
  in a headless Chromium with a phone's screen, three sizes, each language;
  among them an RVP that stops answering, a used code, a playlist changed
  on the PC and the user's change to HTTPS and back.
- `rvp --selftest=m21`, and `tools/phone/rvp.mjs` against it, over both:
  pairing with the real program, the digits and over HTTPS the certificate's
  fingerprint compared, pause, volume, mute, the album,
  seeking, the removed phone. In WSL a press shows within 0.1 s. On the
  Windows VM, over the network, everything works; a press takes seconds
  there, because its window is drawn by the processor and holds RVP's
  window thread for 0.5 to 2 s with or without the page.
- `tools/windows-vm/m21-all.ps1`: the networks as Windows names them; the
  firewall's rule made, found, blocked, replaced and removed.
- The review (three reviewers and one who tried to refute them) confirmed
  22 findings, all put right: a phone removed within two minutes of being
  let in could come back by itself, a second RVP on the same folder took
  the page over when the first turned it off, a used nonce served again in
  the last instant of its life, a stream's key could be in a title, the
  settings page told less than the risk, and the page showed playback
  without end when the PC fell asleep.
- A second look at those fixes, by two others: 20 held, two in part, and
  seven smaller things on each side were new. Put right too: a subtitle or
  audio file opened by its address gave the phones its query, a key with
  it, as the track's title; a choice that could not be written was never
  written later; a phone that slept through the end of its two minutes
  lost a pairing RVP had allowed; two entries of one file name were taken
  for one another; a portable RVP carried to another PC could not read its
  folder there.
- HTTPS had a review of its own (two reviewers, then one for the fixes).
  Nothing lets others control RVP. Put right: a phone that stopped reading
  kept its place three times as long over HTTPS, a page the user had
  turned off could still carry out a command that was on its way, a wrong
  clock could cost the certificate, a phone's page lost its key when the
  user tried HTTPS and went back, and a file that could not be read at the
  start brought the page up over HTTP.
