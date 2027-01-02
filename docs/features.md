# Everything RVP can do

## Open a source

Open a file, folder, network address, FTP, WebDAV or HTTP source.
For streaming sites install [yt-dlp](https://github.com/yt-dlp/yt-dlp)
and choose its path and format. RVP accepts standard input as `-`.
For `.avs` files install [AviSynth+](https://github.com/AviSynth/AviSynthPlus).

Use disc menus or open DVD `.ifo` and Blu-ray `.mpls` files. Select
title, chapter, angle or speed, or jump straight to the DVD menu. RVP
includes no disc decryption. Encrypted media requires separate libraries
and keys supplied by the user. Java-based Blu-ray menus need Java
installed on your computer and, on Linux, `libbluray-bdj`. Audio CDs
also play.

Webcams and capture devices supply **video only**, through DirectShow
on Windows or v4l2 on Linux. Screen capture takes the whole screen
without sound. On Linux it needs an X11 session.

## Windows, albums and playback

- **Windows.** Use one window or several. `/new` and `/current` let you
  choose per file. Drop files on the window or open files and URLs from
  the clipboard. RVP can ask what to do with dropped files.
- **Opening files.** Reopen the last item, save favorite files and folders,
  or include matching files or the whole folder when opening one file.
- **Albums.** Use tabs, a queue, shuffle, repeat, search and list or
  thumbnail views. Sort by release date or other fields. Inspect file
  information and remove duplicate or missing entries.
- **Files and playlists.** Rename, move, copy or delete files together
  with their subtitles. Read and write DPL, M3U, M3U8 and PLS. On Linux
  you can map Windows drive letters to folders.
- **Decoding.** Select hardware decoding by codec, an AV1 software
  decoder and the number of threads.
- **Speed and navigation.** Change speed with time stretching or pitch
  shifting. Step by frame or keyframe, jump to a time or frame, or browse
  scenes by time, marker or subtitle line.
- **Repeat and skip.** Save and fine-tune A-B ranges. Repeat the current,
  previous or next subtitle line. Skip openings, endings or chapters by
  name or number.
- **Automatic actions.** Pause on minimization, focus loss or screen lock.
  Choose process priority and apply a settings preset to matching files.
  After playback RVP can exit, suspend, hibernate or shut down the computer.
  A shutdown timer gives notice. Played files can go to the trash.

## Picture and recording

- Adjust brightness, contrast, saturation, hue, gamma and levels, including
  automatic levels. Crop or extend, change aspect ratio, leave margins for
  subtitles, pan, zoom, flip, deinterlace and rotate upright video automatically.
- Sharpen, use warpsharp, soften, deblock, denoise, deband or add motion blur.
  Try FSR, CAS, NVIDIA Image Scaling, FSRCNNX, RAVU or KrigBilateral.
  Supply mpv shaders or let RVP translate HLSL shaders when it loads them
  from an installed PotPlayer or your folder. VapourSynth scripts can use plugins.
- Select 3D input by file name. Output includes 14 anaglyph modes,
  interleaving, side-by-side and one eye. H.264 MVC plays only the base
  view. Shutter glasses are unsupported. Use the mouse to look around
  360-degree video in equirectangular, fisheye or cube-map format.
- Choose OpenGL (the Linux default), Vulkan (X11 or XWayland on Linux)
  or Direct3D 11 (the default on new Windows installations). Use HDR
  tone mapping and an ICC profile. Direct3D 11 offers HDR
  and 10-bit output, NVIDIA and Intel Super Resolution and RTX Video HDR.
- Copy frames to the clipboard or save PNG, JPEG, BMP or WebP, consecutive
  frames or contact sheets. Record the original stream or re-encode
  the filtered picture.

## Sound and subtitles

- **Volume.** Choose player or system volume, a starting volume and amplification.
- **Effects.** Use the ten-band equalizer or 18-band SuperEQ. Adjust the
  normalizer, boost, reverb, Crystality, noise reduction and crossfeed.
  Remove or emphasize voices, or swap channels.
- **Output.** Set speaker layout, mixer levels, per-channel volume, AC3 or
  DTS boost, virtual headphones, resampling, output format, exclusive mode
  and pass-through, including after AC3 re-encoding.
- **Audio tracks.** Load external sound, set delay, use two devices and
  record the player's audio. Audio files can show visualizations, album
  art or a slideshow.
- **Subtitles.** Use embedded subtitles, closed captions and teletext.
  Load, combine or paste subtitles. Display two languages at once. Set the
  font, style, position, frame rate and encoding. Remove hearing-impaired notes.
- **Subtitle editor.** Adjust timing for all lines or from one line onwards.
  Edit SRT, ASS or WebVTT and save the timing changes.

## Window and desktop

- **Appearance.** Choose a separate audio skin, set colors by hue or RGB
  and change the logo, opacity and window zoom. Hide or restyle menu items.
- **Position.** Snap the window to an edge or keep it on top. Choose
  a fullscreen monitor and darken the others.
- **Controls.** Use text to speech for notices, touch gestures or an Xbox
  controller. Controller input on Linux has not been tested with hardware.
- **Desktop controls.** Use media keys, Linux MPRIS, Windows media controls,
  taskbar progress, recent files and the tray icon where supported.
- **File associations.** RVP registers file types and leaves the default
  to you. Set AutoPlay for DVD, Blu-ray, audio CD, VCD and SVCD in Windows
  or your Linux desktop. You can start RVP with the system.
- **Windows extras.** File and folder context menus and the `rvp.scr` screensaver.
