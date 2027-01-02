<p align="center">
  <img src="crates/look/art/logo/icon.svg" width="112" alt="RVP's logo">
</p>

<h1 align="center">RVP</h1>

<p align="center"><b>A PotPlayer-style video player for Linux and Windows</b></p>

![RVP playing a video in its own skin, RVP Default, with the playlist beside it](docs/images/player.webp)

RVP (Rust Video Player) is a fan project. It was started by a long-time
[PotPlayer](https://potplayer.tv) user who wanted the player they know on Linux as well as on
Windows: the same window, the same menus and keys, the same settings and
the same sound. RVP follows PotPlayer function by function, as closely
as it can, and adds a few things of its own.

RVP is not affiliated with PotPlayer or its makers. It contains none of
PotPlayer's files: it draws its own skin and logo, and reads PotPlayer's
skins only from where you already have them.

## Getting RVP

Download 0.1.0-beta.2 from [Releases](https://github.com/woffko/rvp/releases).
The release notes list the changes and known issues.

| System | File | How |
|--------|------|-----|
| Windows 10 and 11, 64-bit | `...-windows-x64-setup.exe` | An installer for the current user, without administrator rights. |
| Windows 10 and 11, 64-bit | `...-windows-x64-portable.zip` | Unpack it anywhere; the settings stay in that folder. |
| Ubuntu 22.04 and newer, Debian | `rvp_..._amd64.deb` | `sudo apt install ./FILE.deb` |
| Fedora and other Linux, 64-bit | `...-x86_64.AppImage` | Make it executable (`chmod +x`) and run it. |

For Arch Linux there is a [PKGBUILD](packaging/aur/PKGBUILD) in this
repository. It hasn't been submitted to the AUR. You'll need to
[make a source archive first](docs/building.md#arch-linux).

The downloads are unsigned. Windows SmartScreen may say it protected
your PC. Check that you got the file from the release page and compare
its SHA-256 with `SHA256SUMS.txt` there. If it matches and you trust
the download, choose **More info** and **Run anyway**. This is a beta.
Expect rough edges.

## What it can do

See the [full list](docs/features.md) for sources, recording, subtitles
and differences between systems. The right-click menu shows the keys next
to its items, and **Preferences > General > Keys and Mouse** lists them
all. You can also
[control playback from a phone](#remote-control-from-your-phone).

![The right-click menu, with PotPlayer's items and keys](docs/images/menu.webp)

**Playback**

- Audio and video files, folders and streams. For videos on streaming
  sites, install [yt-dlp](https://github.com/yt-dlp/yt-dlp) separately.
- DVDs and Blu-ray discs with menus, and audio CDs. RVP includes no
  decryption software. Encrypted discs need your own libraries and keys.
  Java-based Blu-ray menus also need Java.
- Webcams, capture devices and the screen as video sources, without
  audio. Screen capture on Linux needs X11.
- One window or several, a sleep timer and actions when playback ends.
- Hardware decoding, speed control, frame stepping, A-B repeat, skipping
  intros and endings, bookmarks and chapters.
- Remembers where you stopped in every file, and still knows it after a
  crash or a power cut.

**Playlist**

- Albums in tabs, as in PotPlayer, with shuffle, repeat and a queue.
- Reads and writes PotPlayer playlists, M3U, M3U8 and PLS.
- A scene browser and a thumbnail when you point at the seek bar.

**Picture**

- Brightness, contrast and color controls, aspect ratio, crop, zoom,
  rotation and deinterlacing.
- PotPlayer's pixel shaders, translated so they run in RVP.
- Upscalers, sharpening, 3D and 360° video.
- Frame captures to a file or the clipboard, and contact sheets.
- VapourSynth scripts and a choice of renderers. New Windows installations
  use Direct3D 11 and automatic hardware decoding. If the Direct3D check
  fails or takes over two seconds, RVP uses OpenGL for that session.
  Linux starts with OpenGL. Upgrades keep your settings.
- Record a stream as it arrives or save the picture with filters.

**Sound**

- A ten-band equalizer with PotPlayer's presets, reverb, Crystality and
  noise reduction. In tests, the normalizer matched recordings of
  PotPlayer's output to within 0.1 dB.
- Speaker setups and downmixing, audio delay, a second audio device, and
  recording what RVP plays.
- External tracks, pass-through and exclusive audio.
- Visualizations, album art and slideshows.
- If a USB DAC disconnects, a monitor goes to sleep or playback resumes
  after a long pause, RVP restores sound on an available device.

**Subtitles**

![Subtitles over the video and a thumbnail over the seek bar](docs/images/subtitles.webp)

- SRT, ASS, WebVTT and the subtitles inside videos, with their styles,
  position and timing.
- A second subtitle in another language, a browser and an editor.
- RVP can turn speech into subtitles offline on your computer. Transcribe
  a whole file, follow the dialogue in real time or have RVP start when
  a file has no subtitles. The packages include the CPU and Vulkan engines.
  Download a [whisper.cpp](https://github.com/ggml-org/whisper.cpp) model.
  In Preferences, the page for subtitles from audio shows the models
  folder. Click **Open** and put the `ggml-<model>.bin` file there.

**Settings, keys and the control panel**

![Preferences: every key and mouse action can be changed](docs/images/settings-keys.webp)

- Every key, mouse button and wheel action can be changed, starting from
  PotPlayer's own.
- Preferences with search, and presets you can switch between, export and
  import.
  RVP can choose a preset automatically for a file.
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
- A screen saver, spoken notices, touch and Xbox controller support.

## Smooth motion

![Preferences: Motion Smoothing](docs/images/settings-smoothing.webp)

Smoothing is off by default. Press **Ctrl+Shift+I** to switch it on or open
**Preferences > Video > Motion Smoothing**. On a new installation,
**Automatic** picks an engine for each film based on measurements on
your computer. An upgrade keeps your choice. You can also
select any of the seven engines yourself. Press **Tab** for INFO
to see which engine is running, at what rate and size, or why it is off.

| Engine | What it needs |
|---|---|
| Blend | Little processing power. It mixes neighboring frames. |
| MVTools | CPU |
| [RIFE](https://github.com/hzwer/Practical-RIFE) or RIFE (half-size search) | A graphics card with Vulkan |
| RIFE (TensorRT) or RIFE (TensorRT, half-size search) | NVIDIA GeForce RTX 20 series or newer |
| NVIDIA Optical Flow | RTX 30 series or newer, up to 1080p. It needs the Vulkan renderer on Windows and Linux. Select Vulkan in **Preferences > Video** and restart RVP. |

The two half-size variants look for movement at half resolution.
Try them for fast scenes. TensorRT needs an extra download from NVIDIA
after you accept its terms. Allow 2.2 GB on Windows or 3.8 GB on Linux.

RVP measures your computer while smoothing is on and nothing plays. Leave
it open like that for a few minutes after you first switch smoothing on,
and again after upgrading to beta.2. Until the measurements are done,
films above 1080p use Blend.

In beta.2 the **Motion compensation up to** setting changes from
1080p to 2160p for MVTools and RIFE. To keep the old limit, set it
back to 1080p once.

If the sound drifts out of sync on variable-frame-rate recordings,
turn smoothing off. RIFE can also make full-range video look washed out.

Profiles range from **Full size** to **Low power**. RVP steps down
if frames drop. On NVIDIA and AMD cards, the power budget is on by
default. RVP reduces its own workload in steps to stay below 90% of
the card's rated power. It never changes the card's limits.

To use [SVP 4](https://www.svp-team.com), start SVP 4 Manager and turn
on **Enable SVP support** in Preferences.

## Coming from PotPlayer

Leave your `.dsf` skin where it is. RVP loads BlackSpace and other
PotPlayer skins with their color themes. Or stay with RVP Default.
RVP also reads classic Winamp and VLC skins and mpv's on-screen controllers.

On Windows, import settings from the registry. On Linux, export them
from PotPlayer first and open the `.reg` or `.ini` file in RVP. Preview
the changes before applying them. **Undo Import** or the preset saved
before import takes you back.

RVP implements [550 of 672 menu commands](docs/coverage/menus.md),
[635 of 1,040 preferences](docs/coverage/preferences.md) and
[26 of 29 command-line switches](docs/coverage/command-line.md).
The [tables](docs/coverage/README.md) explain what is missing, including
DirectShow filters and renderers, TV tuners, Daum's discontinued
services and some 3D subtitle modes. Online subtitle search is pending.


Changes are checked on both Windows and Linux. RVP has built-in
self-tests that drive the player as a user would, and the sound and the
skins were compared with PotPlayer recordings and screenshots.

## Remote control from your phone

**In the phone's browser.** RVP can serve a remote control page to phones
in your home network, on Windows and Linux: playback, position, volume,
audio and subtitle tracks and their delays, speed, and your albums.

<img src="docs/images/phone-page-player.webp" width="220" alt="RVP's page in a phone's browser: playback, position and volume"> <img src="docs/images/phone-page-tracks.webp" width="220" alt="The page's tracks, delays and speed"> <img src="docs/images/phone-page-list.webp" width="220" alt="The page's playlist">

**Pair a phone**

1. In RVP open Preferences > Remote Control, let phones control RVP and
   choose your network. On Windows, press **Let phones in…** once if RVP
   says that the firewall holds them back. If Windows calls your home
   network public, say in RVP that it is your own; if your phone is in
   another subnet, let in the other subnets too.
2. Press **Pair a phone…** and scan the QR code with the phone's camera.
3. RVP shows four digits. When the phone shows the same ones, press
   **Allow**.

**What the phone can do**

The page is off until you turn it on, works only in the network you chose
and only for phones you allowed, and cannot open files, close RVP or turn
the computer off. Use it only in a network you trust. Turning it off or
uninstalling RVP leaves the rule "RVP remote control page" in Windows'
firewall: delete it there, under Inbound Rules.

**HTTP or HTTPS**

HTTP leaves the connection unencrypted. Others on the network could
see what plays and read playlist names. Someone who can change traffic
could take control in a paired phone's place.

HTTPS encrypts the connection. RVP makes its own certificate, so the
browser warns about it and may ask again from time to time. Compare
the fingerprint on the phone with the one in RVP's settings. Skipping
this check leaves room for someone to intercept the connection.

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

This option is also off by default. RVP listens only on this computer.
The phone talks to Unified Remote's server. Control requests need
RVP's secret token. The [local JSON API](docs/control-api.md) also
works with scripts.

## Updates

Since 0.1.0-alpha.5, RVP asks GitHub about new releases at startup.
The check sends no information about your files. Turn it off on the
General page or check manually under **Misc > Check for updates**
or in About.

**Download and install** fetches the new version and checks its SHA-256.
RVP then closes, installs the update and starts again. If a file is open,
RVP waits for you to press **Install and restart** before it closes.
Settings and playlists stay in place.
This works for the Windows installer and portable version, AppImage
and .deb (which asks for your password). On alpha.4 and earlier,
install a newer version manually once.

## Known limits

Some things cannot work everywhere. On Linux, a Wayland desktop does not
let programs place their windows or keep them on top, and Direct3D's HDR
output and NVIDIA's RTX Video are Windows-only. Such limits are listed in
[docs/coverage/linux.md](docs/coverage/linux.md).

A second launch on Wayland cannot raise the first window. For a tray
icon on GNOME, install the AppIndicator extension. The pointer can
disappear on [some Intel graphics](https://github.com/woffko/rvp/issues/1).
The Xbox controller hasn't been tried on Linux. The remote page has had little testing on phones.
On iPhone, the browser may refuse to continue past the HTTPS warning.

## Help and bugs

[Report a problem](https://github.com/woffko/rvp/issues) with the version
from About and the steps to reproduce it. The playback and system
information window and the Log page can help. By default, crash logs go
to `%APPDATA%\RVP` on Windows or `~/.local/state/rvp` on Linux
(`$XDG_STATE_HOME/rvp` if set). The portable version uses `state` beside
the executable. Check for private details before sharing logs.

## Building from source

With Rust, Qt 6.10 and libmpv set up, run
`cargo build --release --locked -p rvp-shell`. See the
[build instructions](docs/building.md) for dependencies and checks.

## Thanks

[mpv](https://mpv.io) and [FFmpeg](https://github.com/FFmpeg/FFmpeg)
play the media. Qt draws the windows.
[VapourSynth](https://github.com/vapoursynth/vapoursynth),
[MVTools](https://github.com/dubhatervapoursynth/vapoursynth-mvtools)
and RIFE smooth the motion. whisper.cpp writes subtitles. libdvdnav
and libbluray play the discs. And PotPlayer started it all.

RVP Lite, the fork by
KurosagiStar, gave RVP the ideas for its fullscreen on Windows, the
shuffle and repeat buttons of its default skin and the RTX Video Super
Resolution switch.

The screenshots show frames from *Sintel* and *Big Buck Bunny*,
© Blender Foundation, under the Creative Commons Attribution 3.0 license
([durian.blender.org](https://durian.blender.org),
[peach.blender.org](https://peach.blender.org)); the subtitle text is
RVP's own. `tools/screenshots/tour.sh` takes them, except those of the
remote control.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
