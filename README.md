<p align="center">
  <img src="crates/look/art/logo/icon.svg" width="112" alt="RVP's logo">
</p>

<h1 align="center">RVP</h1>

<p align="center"><b>A PotPlayer-style video player for Linux and Windows</b></p>

![RVP playing a video in its own skin, RVP Default, with the playlist beside it](docs/images/player.webp)

RVP (Rust Video Player) is a fan project. It was started by a long-time
PotPlayer user who wanted the player they know on Linux as well as on
Windows: the same window, the same menus and keys, the same settings and
the same sound. RVP follows PotPlayer function by function, as closely
as it can, and adds a few things of its own.

RVP is not affiliated with PotPlayer or its makers. It contains none of
PotPlayer's files: it draws its own skin and logo, and reads PotPlayer's
skins only from where you already have them.

## The idea

PotPlayer is one of the most complete video players there is, but it
runs only on Windows. RVP aims to feel familiar to anyone who uses it:

- **It looks the same.** The classic PotPlayer window, with RVP's own
  skin, RVP Default, or with the PotPlayer skins you have (BlackSpace and
  the others load as they are, colour themes included).
- **It works the same.** PotPlayer's right-click menu, its default keys
  and mouse actions, and its Preferences tree, page by page.
- **It sounds the same.** PotPlayer's volume steps and its normalizer
  were measured and reproduced: RVP's normalizer follows recordings of
  PotPlayer's within 0.1 dB.

How far it got: 550 of the 672 commands in PotPlayer's menus, 635 of the
1,040 options in its Preferences and 26 of its 29 command-line switches.
Every item that is missing is listed with the reason in
[docs/coverage](docs/coverage). They are mostly
Windows' own machinery (DirectShow filters and renderers), TV tuners,
Daum's online services, which no longer exist, and 3D subtitle modes that
mpv cannot draw; searching for subtitles online is put off for later.

## What it can do

![The right-click menu, with PotPlayer's items and keys](docs/images/menu.webp)

**Playback**

- Plays almost any video or audio file, network streams, and videos from
  streaming sites (through yt-dlp, if you have it).
- DVDs and Blu-ray discs with their menus, audio CDs, webcams and capture
  devices, and screen capture.
- Hardware decoding, speed control, frame stepping, A-B repeat, skipping
  intros and endings, bookmarks and chapters.
- Remembers where you stopped in every file, and still knows it after a
  crash or a power cut.

**Playlist**

- Albums in tabs, as in PotPlayer, with shuffle, repeat and a queue.
- Imports PotPlayer's own playlists.
- Thumbnails over the seek bar and a scene browser.

**Picture**

- Brightness, contrast and colour controls, aspect ratio, crop, zoom,
  rotation and deinterlacing.
- PotPlayer's pixel shaders, translated so they run in RVP.
- Upscalers, sharpening, 3D and 360° video.
- Frame captures to a file or the clipboard, and contact sheets.

**Sound**

- A ten-band equalizer with PotPlayer's presets, the normalizer, reverb,
  Crystality and noise reduction.
- Speaker setups and downmixing, audio delay, a second audio device, and
  recording what RVP plays.
- Sound that comes back by itself: after a USB DAC was switched off, a
  monitor went to sleep, or a film was paused for long, RVP opens the
  sound again on the device that is there.

**Subtitles**

![Subtitles over the video and a thumbnail over the seek bar](docs/images/subtitles.webp)

- SRT, ASS, WebVTT and the subtitles inside videos, with their styles,
  position and timing.
- A subtitle browser and editor.
- Subtitles made from a video's speech, on your own computer and offline
  (with whisper.cpp).

**Settings, keys and the control panel**

![Preferences: every key and mouse action can be changed](docs/images/settings-keys.webp)

- Every key, mouse button and wheel action can be changed, starting from
  PotPlayer's own.
- Preferences with search, and presets you can switch between, export and
  import.
- Takes over PotPlayer's settings: a list shows first what will change, and
  Undo Import, or the preset RVP saves before, takes you back.
- The F7 control panel for sound, picture, subtitles and playback.
- The interface in fourteen languages: English, Russian, Brazilian
  Portuguese, German, Spanish, French, Italian, Polish, Ukrainian,
  Turkish, Simplified and Traditional Chinese, Japanese and Korean. RVP
  starts in the system's language. The translations were written and
  cross-checked by AI agents, so corrections from native speakers are
  welcome.

![The control panel (F7) over the video](docs/images/control-panel.webp)

**On the desktop**

- Media keys and the system's media controls, the playback progress on
  the taskbar button, a tray icon, and file associations.
- Windows that follow the system's light or dark theme.
- Keeps the screen awake while a video plays and can pause when the
  screen locks.
- Updates itself: RVP finds a new version, downloads it, installs it and
  starts again (see [Updates](#updates)).
- Can read its notices aloud and takes an Xbox controller.

## A little more than PotPlayer

![Preferences: Motion Smoothing](docs/images/settings-smoothing.webp)

- **Linux.** RVP runs on Linux as well as Windows, with the same
  settings and the same look.
- **Smooth motion without SVP.** Like PotPlayer, RVP works with SVP 4.
  It can also make films smoother by itself: seven engines, from a light
  blend to motion compensation and AI-based frame interpolation (RIFE),
  three of them NVIDIA's for its cards. RVP measures what your
  computer can manage and picks the best engine that keeps up.
- **A power budget for the graphics card.** RVP keeps the card under a
  share of its power by turning down its own work step by step, so heavy
  settings do not push the card to its limit.
- **Other players' skins.** Classic Winamp skins, VLC skins, and mpv's
  on-screen controllers.
- **Remote control.** From your phone's browser with nothing to install,
  or with a ready-made remote for Unified Remote
  ([below](#remote-control-from-your-phone)).

Some things cannot work everywhere. On Linux, a Wayland desktop does not
let programs place their windows or keep them on top, and Direct3D's HDR
output and NVIDIA's RTX Video are Windows-only. Such limits are listed in
[docs/coverage/linux.md](docs/coverage/linux.md).

### Remote control from your phone

**In the phone's browser.** RVP can serve a remote control page to phones
in your home network, on Windows and Linux: playback, position, volume,
audio and subtitle tracks and their delays, speed, and your albums.

<img src="docs/images/phone-page-player.webp" width="220" alt="RVP's page in a phone's browser: playback, position and volume"> <img src="docs/images/phone-page-tracks.webp" width="220" alt="The page's tracks, delays and speed"> <img src="docs/images/phone-page-list.webp" width="220" alt="The page's playlist">

1. In RVP open Preferences > Remote Control, let phones control RVP and
   choose your network. On Windows, press **Let phones in…** once if RVP
   says that the firewall holds them back. If Windows calls your home
   network public, say in RVP that it is your own; if your phone is in
   another subnet, let in the other subnets too.
2. Press **Pair a phone…** and scan the QR code with the phone's camera.
3. RVP shows four digits. When the phone shows the same ones, press
   **Allow**.

The page is off until you turn it on, works only in the network you chose
and only for phones you allowed, and cannot open files, close RVP or turn
the computer off. Use it only in a network you trust. Turning it off or
uninstalling RVP leaves the rule "RVP remote control page" in Windows'
firewall: delete it there, under Inbound Rules.

It can run over HTTP or HTTPS, as you choose there. Over HTTP it is not
encrypted: others in the same network could see what plays and the names in
your playlists, and someone who can change the network's traffic could
control RVP in a paired phone's place. Over HTTPS nobody reads along, but the
phone's browser warns that it does not know RVP's certificate, because RVP
makes that itself, and it asks again from time to time. Compare the
fingerprint it shows with the one on the settings page: without that,
someone who can change the network's traffic could still get in between.
Pair the phone again after changing between the two, or when the router
gives the computer another address.

![Preferences: Remote Control](docs/images/settings-remote.webp)

**With Unified Remote.** RVP brings its own remote for
[Unified Remote](https://www.unifiedremote.com), on Windows and Linux. It
plays and pauses, seeks, sets the volume, goes to the next or previous file
and to fullscreen, chooses the audio track and the subtitles, changes the
speed and plays any entry of your albums.

1. Install Unified Remote's server on the computer and its app on the
   phone, both on the same network. Remotes such as RVP's need the app's
   paid Full version.
2. In RVP open Preferences > Remote Control. Under "Unified Remote and
   scripts on this computer" tick **Let remotes control RVP** and press
   **Add to Unified Remote**.
3. Choose RVP among the remotes on the phone.

<img src="docs/images/remote-phone.webp" width="220" alt="RVP's remote in Unified Remote's app on an Android phone">

This way is off until you turn it on too. RVP then listens on your computer
only and refuses requests without its secret token; the phone talks to
Unified Remote's server.

## How it was made

RVP was built step by step, in this order:

1. **Studies.** Can mpv's playback library carry a PotPlayer-like
   player? Does SVP work with it? Every PotPlayer key, menu item and
   setting was catalogued, and its normalizer and volume were measured.
2. **The skin engine.** RVP reads PotPlayer's skin files itself and draws
   them as PotPlayer does, checked against screenshots of PotPlayer.
3. **The player.** The window, playback and resume, then the menus and
   the settings window.
4. **Its own look.** RVP got its own logo and its own skin, drawn from
   scratch, so it needs nothing of PotPlayer's.
5. **Packages.** Installers for Windows and packages for Linux, and the
   desktop's file associations and media controls.
6. **Parity, area by area.** Sound, playback and the playlist, the
   picture and the window, subtitles, the remaining preferences and
   skins, remote control, and DVD and Blu-ray menus. Each area was
   compared with PotPlayer item by item, and every gap got its reason.
7. **Other players' skins** (Winamp, VLC, mpv's controllers).
8. **Smooth motion without SVP.** First a study of the engines that
   exist, then RVP's own smoothing and the power budget.
9. **Linux.** The Linux side of every part, then checks on a real Linux
   PC with an NVIDIA card, an audit of the Linux version, and its fixes.

Changes are checked on both Windows and Linux. RVP has built-in
self-tests that drive the player as a user would, and the sound and the
skins were compared with recordings and screenshots of PotPlayer itself.
The full plan and the report of each step are in [docs](docs).

## Getting RVP

RVP is in beta. The newest pre-release, 0.1.0-beta.2, is on the
[Releases](https://github.com/woffko/rvp/releases) page, with what
changed in it:

| System | File | How |
|--------|------|-----|
| Windows 10 and 11, 64-bit | `...-windows-x64-setup.exe` | An installer for the current user, without administrator rights. |
| Windows 10 and 11, 64-bit | `...-windows-x64-portable.zip` | Unpack it anywhere; the settings stay in that folder. |
| Ubuntu 22.04 and newer, Debian | `rvp_..._amd64.deb` | `sudo apt install ./FILE.deb` |
| Fedora and other Linux, 64-bit | `...-x86_64.AppImage` | Make it executable (`chmod +x`) and run it. |

For Arch Linux the repository has an AUR recipe
([packaging/aur](packaging/aur)).

The files are not signed: Windows' SmartScreen may say it protected your
PC. Choose "More info", then "Run anyway". `SHA256SUMS.txt` on the release
has each file's SHA-256.

Expect rough edges: [report](https://github.com/woffko/rvp/issues) what
breaks with the version from the About window.

### Updates

From 0.1.0-alpha.5 on, RVP updates itself. When it starts, it asks GitHub
whether a newer version is out, and shows what changed in it. Download and
install fetches it, checks it, closes RVP, installs it and starts RVP
again; your settings and playlists stay, and a film that plays is not
interrupted. This works for the installer, the portable folder, the
AppImage and the .deb, which asks for your password.

- Ask at any time with Misc > Check for updates in the right-click menu,
  or with the button in the About window.
- Turn the question at the start off in the settings, on the General
  page. The question goes to GitHub alone and says nothing about you or
  your files.
- 0.1.0-alpha.4 and older cannot do this yet: install the new version over
  them by hand once.

For building from source and the developers' notes, see
[AGENTS.md](AGENTS.md) and [docs/PLAN.md](docs/PLAN.md).

## Thanks

RVP stands on the work of others: mpv and FFmpeg play the media, Qt
draws the windows, VapourSynth, MVTools and RIFE smooth the motion,
whisper.cpp writes subtitles, libdvdnav and libbluray play the discs.
And PotPlayer, the player it all started from.

[RVP Lite](https://github.com/KurosagiStar/rvp-Lite), the fork by
KurosagiStar, gave RVP the ideas for its fullscreen on Windows, the
shuffle and repeat buttons of its default skin and the RTX Video Super
Resolution switch.

The screenshots show frames from *Sintel* and *Big Buck Bunny*,
© Blender Foundation, under the Creative Commons Attribution 3.0 licence
([durian.blender.org](https://durian.blender.org),
[peach.blender.org](https://peach.blender.org)); the subtitle text is
RVP's own. `tools/screenshots/tour.sh` takes them, except those of the
remote control.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
