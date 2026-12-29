# Goal AA: import of PotPlayer's settings (M20, D24)

RVP takes over what the user changed in PotPlayer's Preferences (issue
#4): from the registry, from the `.ini` file PotPlayer keeps instead of
it, or from an exported file on both systems. Until now it took the
playlists only.

State (2026-12-29): built and checked in WSL and on the Windows VM. Open:
the owner's try with their own settings.

| Step | What | State |
|------|------|-------|
| 1 | What PotPlayer's values mean, seen on the test VM | done |
| 2 | Reading: registry, `.ini`, `.reg` | done |
| 3 | The table, the plan, import and undo | done |
| 4 | The window, the offer at the first start | done |
| 5 | Translations | done |
| 6 | Checks on Linux and Windows | done |

## What the VM showed

A PotPlayer without settings of its own ran on the Windows test VM. A
script changed each option of its Preferences, applied, and compared the
registry before and after; nothing was taken from the program's files.

- PotPlayer stores a value only while it differs from its default, and
  deletes it when it is set back. RVP's list therefore holds what the
  user changed, and PotPlayer's defaults that differ from RVP's (about
  70) are a group of their own, unchecked.
- Some check boxes have three states; the third has no counterpart in RVP
  and is named as left out.
- Numbers are list positions or the numbers shown; the speed step, the
  equalizer and the channel volumes are bytes (single precision or
  32-bit numbers). Colours are 0xBBGGRR.
- "Store settings into .ini file" writes `PotPlayerMini64.ini` into the
  program's folder, or into `%APPDATA%\PotPlayerMini64` when that folder
  takes no files. The registry keeps its old values, and PotPlayer shows
  the file's. When the option goes off, the file goes. Bytes are written
  there as two letters each, A to P, the lower half first.

- Export Settings... writes a `.reg` file with the old header
  (`REGEDIT4`) in UTF-16, or an `.ini` file.

## What is taken

`crates/app/src/pot_settings/table.rs` (one row per value) and `parts.rs`
(values that make several settings, or several that make one): playback,
audio with the effects and the equalizer's presets, keys, mouse, the
window and the start, the playlist, subtitles and their style, the skin
by its file's name, messages, accessibility and video.

## What is not, and is told

The window lists each such value the user has, with the reason:

- what RVP has nothing for (AviSynth, exclusive fullscreen, PotPlayer's
  file navigator...);
- what RVP has in another form or on another scale (the strengths of the
  filters, sizes in pixels, shaders and scripts, Super Resolution, which
  depends on the card);
- a user's own equalizer curve: RVP's bands are others, and the best fit
  missed by 3 dB and more;
- a skin whose file is not on the computer, and a value outside what
  PotPlayer writes.

Values that are no option of the Preferences (places of windows, the last
folder, histories) are not read or named.

## Checks

- `crates/app/src/pot_settings` (unit tests): synthetic registry, `.reg`
  and `.ini`, damaged and oversized files, every row's setting has a
  control in the settings window, import and undo.
- `rvp --selftest=m20 --potplayer-file=testdata/settings/potplayer.reg`:
  the window, its rows, each value, the preset, undo.
- `tools/windows-vm/m20-all.ps1`: the same from the file, the registry
  and an `.ini` file that counts before the registry, and the window the
  first start opens.
- End to end (2026-12-29): the PotPlayer on the VM changed 17 options on
  eleven pages of its Preferences; RVP listed the 17 with the same
  meaning from the registry on Windows and from PotPlayer's own export on
  Linux. The PotPlayer and its registry key were removed afterwards.
