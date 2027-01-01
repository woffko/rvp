# M18 study: motion smoothing without SVP

Goal T (D16) asked what RVP can use for smooth motion without SVP. This
file records what each engine reached on the Windows VM and the host, what
it looks like on synthetic clips and on two of the owner's films, how RVP
would get it onto the user's machine, and a recommendation. The owner picks
the engines and the defaults; M18's delivery follows that choice.

## How it was measured

- `crates/engine/examples/smoothing_bench.rs` runs one engine in a headless
  libmpv core (shinchiro's libmpv of 2026-10-10, as RVP ships it):
  - `speed` plays a clip as fast as the chain allows and prints the output
    rate it sustains (`capacity_fps`);
  - `square` finds a white square moving over grey in each output frame
    and measures how far its edge is from where it should be halfway
    (`edge_error`, pixels) and how many smeared pixels it leaves
    (`ghost_ratio`);
  - `grab` writes the output frames from the keyframe before a time.
- `tools/windows-vm/m18-study.ps1` runs every engine, preset and size, and
  on the host checks the GPU before and after each run. Since D17 those
  runs go at 90 % of the card's power limit.
- The clips come from `tools/test-clips/make-clips.sh`: a square at
  1080p24 and a Mandelbrot pan at 720p, 1080p and 2160p. The owner's clips
  are Apex (1080p, 24 fps, a fast pan through trees) and 28 Years Later
  (720p, 23.976 fps, letterboxed, people walking). The frames stay local.
- The machines are the Windows VM (2 vCPUs, no GPU) and the host (64
  threads, RTX 30-series card, driver 617.42).

The target is 2.5x of 23.976 fps, a 60 Hz display, so an engine needs 60
fps to keep up. At 2x it needs 48.

## The engines

| Engine | What it is | Where it runs |
|--------|------------|---------------|
| Blend | mpv's own interpolation (`interpolation`, `tscale`, `video-sync=display-resample`): neighbouring frames blended at the display's rate, no motion estimation | The renderer, almost free |
| MVTools | Block motion estimation and compensation (`mv.Super`, `mv.Analyse`, `mv.FlowFPS`/`BlockFPS`) in VapourSynth: the method SVP grew from | CPU |
| RIFE | A neural network's optical flow (the vs-rife ncnn-Vulkan plugin, model v4.6) in VapourSynth | GPU through Vulkan |
| fruc_vulkan | FFmpeg's filter over NVIDIA's optical flow hardware (`VK_NV_optical_flow`) | GPU, RTX 30 and later |
| minterpolate | FFmpeg's motion-compensated interpolation | CPU, one thread |
| NVIDIA Optical Flow SDK FRUC | NVIDIA's library | Not usable: see licences |

Presets as the bench sets them:

- **MVTools fast:** `BlockFPS`, blocks of 32, pel 1.
- **MVTools medium:** `FlowFPS`, blocks of 16, pel 2.
- **MVTools quality:** medium with `Recalculate` at blocks of 8.
- **RIFE:** fast, medium and quality are 1, 2 and 4 GPU threads.
- **fruc_vulkan:** `perf` fast, medium and slow.
- **minterpolate:** from OBMC with EPZS search up to AOBMC with UMH.

## Speed

The output rate each chain sustains, frames a second (60 needed at 2.5x,
48 at 2x):

| Engine and preset | Host 720p | Host 1080p | Host 2160p | VM 720p | VM 1080p | VM 2160p |
|-------------------|----------:|-----------:|-----------:|--------:|---------:|---------:|
| Decoding only | 2355 | 1294 | 447 | | | |
| MVTools fast | 481 | 166 | 37.3 | 67 | 29.5 | 7.1 |
| MVTools medium | 186 | 74.1 | 16.5 | 30.6 | 12.7 | 2.9 |
| MVTools quality | 157 | 51.0 | 14.2 | 24.8 | 10.1 | 2.4 |
| RIFE v4.6, 1 thread | 53.9 | 26.6 | 6.5 | no Vulkan | | |
| RIFE v4.6, 2 threads | 101 | 51.3 | 11.4 | | | |
| RIFE v4.6, 4 threads | 113 | 59.8 | 13.6 | | | |
| fruc_vulkan fast | 193 | 101 | 26.9 | no Vulkan | | |
| fruc_vulkan medium | 114 | 55.4 | 14.4 | | | |
| fruc_vulkan slow | 80.1 | 36.4 | 9.3 | | | |
| minterpolate fast | 4.9 | 2.0 | 0.4 | at most 2.4 | | |

Notes on the speed figures:

- **MVTools at 1080p** uses about 7 of the host's cores. More of
  VapourSynth's frames in flight did not help (medium with 32: 69.1 fps).
- **Other RIFE models are slower** than v4.6 and no better on the square:
  v4.22 lite, v4.25 lite and v4.26 reached 42.8 to 45.8 fps at 1080p.
- **The power limit costs RIFE speed.** At 1080p with 2 threads it reached
  42.5 fps at the 315 W limit (D17), against 51.3 without it.

## Accuracy on the square (2x)

| Engine | Edge error, mean (max), px | Ghost ratio |
|--------|---------------------------|------------:|
| MVTools fast, medium, quality | 0.01 (0) | 0.000 to 0.002 |
| RIFE v4.6 | 0.09 (1) | 0.002 |
| RIFE v4.22 lite / v4.25 lite / v4.26 | 0.17 / 0.34 / 0.42 (1 to 2) | 0.001 to 0.002 |
| minterpolate fast, medium | 0.18 (1) | 0.006 |
| fruc_vulkan slow | 0.34 (1) | 0.010 |
| fruc_vulkan fast / medium | 1.59 (8) / 1.67 (9) | 0.026 |

On the VM, MVTools fast missed by 1.06 px on average (12 at most), medium
by 0.08 and quality by 0.01.

## In RVP, in real time (host)

- **Blend** works with the Direct3D 11 renderer. With OpenGL, mpv does not
  know the display's rate in the render API and needs
  `display-fps-override`; RVP can take the rate from the screen Qt reports.
- **MVTools medium at 1080p** dropped no frames after a burst in the first
  3 s.
- **RIFE with 2 threads at 1080p** dropped about 41 frames a second: it did
  not keep up at the display's rate.
- **At 4K** nothing kept up. RIFE at 4K hung the GPU on 2026-10-18 (below).

## The owner's clips (part C)

Frames halfway between two source frames, after MVTools' first frames
(below), compared with the source frames on each side:

- **Blend** shows both pictures at half strength: doubled branches in
  Apex, doubled edges on the people in 28 Years Later.
- **MVTools, medium and quality,** make one picture halfway, slightly
  softer than the source at edges that move fast.
- **RIFE** makes one picture halfway, the sharpest of the engines.
- **fruc_vulkan** makes one picture halfway, but the rows at the
  letterbox's edges flicker. Their change against both neighbouring frames
  is 2.4 to 11.7 at medium and 2.0 to 4.1 at slow. It is 1.4 to 1.6 in the
  source and with MVTools, and at most 1.2 with RIFE.

## Findings

- **MVTools after a seek.** In mpv's VapourSynth filter MVTools gives three
  black frames after a seek, and the fourth is half black, before its first
  picture. During playback this would flash black after every seek;
  delivery has to hide it.
- **RIFE at process exit.** After every run with RIFE, the process crashes
  at exit. The plugin's ncnn instance is torn down by static destructors
  during process shutdown, calls NVIDIA's Vulkan driver, and jumps to
  address 0. ncnn needs `destroy_gpu_instance()` before exit, which the
  VapourSynth plugin never gets. RVP would have to end its process without
  running those destructors once RIFE has run, after saving its state. The
  plugin also needs `vcomp140.dll` (Microsoft's OpenMP runtime).
- **The GPU loss.** RVP with RIFE on a 2160p clip, with the OpenGL renderer,
  hung the RTX 30-series card at 21:54 on 2026-10-18:
  - the driver could not recover from the TDR, and only a reboot brought
    the card back;
  - the video had stalled about 2 s before it;
  - VRAM went from a baseline of 3.1 GB to 7.1 GB with RIFE at 4K and 2
    threads, and to 10.7 GB of 12 with 4 threads (the bench).

  Contributing factors stay open: hardware-accelerated GPU scheduling, the
  Windows Insider build, the driver, and the card at its full power limit.
  Since then host runs check the GPU before and after each run, RIFE at
  2160p needs the owner's separate permission, and D17 brought a power
  limit for the tests and the budget in the player.
- **DLLs from the user's PATH.** `rvp.exe` had SVP's `libEGL.dll` and
  `libGLESv2.dll` loaded from the user's PATH (SVP 4\mpv64), because libmpv
  probes ANGLE. Bandicam's implicit Vulkan layer was loaded too. RVP should
  load its libraries from its own folder only. It must use a VapourSynth
  runtime of its own, never SVP's (goal T's rule).
- **fruc_vulkan is not in RVP's libmpv.** The filter was merged into FFmpeg
  on 2026-08-29 and is in FFmpeg's master builds, not in shinchiro's
  libmpv. It also needs Vulkan decoding (`hwdec=vulkan`) and NVIDIA's
  optical flow hardware.

## Licences and how each engine reaches the user

| Engine | Licence | Files (Windows) | Delivery |
|--------|---------|-----------------|----------|
| Blend | mpv's | none | Always there |
| MVTools | MVTools GPL-2.0-or-later; VapourSynth LGPL-2.1; Python PSF | VapourSynth R73 portable (13.6 MB zipped), embeddable Python 3.12 (11.1 MB), mvtools v24 (2.5 MB); 57 MB unpacked with mvtools | In RVP's packages: RVP's own runtime, found before any other. On Linux, the distribution's `vapoursynth` and `vapoursynth-mvtools` or the AppImage (goal S). |
| RIFE | Plugin MIT, ncnn BSD-3-Clause, models MIT | Plugin 5.1 MB, model v4.6 11 MB, `vcomp140.dll` | Bundled with the MVTools runtime |
| fruc_vulkan | FFmpeg LGPL/GPL | An FFmpeg and libmpv of RVP's own build | Not before RVP's libmpv has it |
| minterpolate | FFmpeg's | none | Too slow |
| NVIDIA Optical Flow SDK FRUC | NVIDIA's SDK licence | | Section 4(e) forbids open-source licence terms on it |

All bundled licences are compatible with RVP's GPL-3.0-or-later.

## Recommendation

1. **Off by default.** Turned on, the default is MVTools medium at the
   display's rate up to 1080p, with Blend above that.
   - MVTools runs on any machine with enough cores, keeps up at 1080p on
     the host (74 fps), and is the most exact on the square.
   - It needs no GPU, so it cannot hang one.
   - The size limit and an automatic choice of preset follow the measured
     capacity, since a 2-core machine reaches only 720p.
2. **Blend is always there**: Direct3D 11, or OpenGL with the screen's
   rate.
3. **RIFE as an opt-in GPU mode, up to 1080p.** It is the sharpest on real
   films. It needs a Vulkan GPU, keeps up only at 720p, or at 1080p at 2x
   with 4 threads, and needs the exit fix and its power-budget steps.
4. **Not now:** fruc_vulkan (not in RVP's libmpv, RTX 30 and later only,
   flicker at letterbox edges); minterpolate (too slow); NVIDIA's FRUC SDK
   (licence).
5. **Budget steps (D17)**, before RVP's other steps:
   - MVTools quality → medium → fast → Blend → off.
   - RIFE → MVTools medium → Blend → off.
6. **Fix MVTools' black frames after seeks**, and load libraries from RVP's
   own folder only.

## The owner's choice (D18, 2026-10-19)

- Engines: MVTools, RIFE and fruc_vulkan. Blend is always there.
  fruc_vulkan comes through a libmpv that RVP builds itself with
  FFmpeg's master branch.
- Default: off. Turned on, MVTools medium up to 1080p and Blend above.
- Target rate: the display's.

## 4K films without SVP (D28, 2026-12-31)

What was seen on 2026-12-30 on Windows, with 64 logical processors, a
2560x1440 screen at 60 Hz, a 3840x2160 HEVC film of 23.976 fps in 10 bits
and the Direct3D 11 renderer:

- MVTools Fast at 2160p made about 48 of the 60 frames a second needed;
  mpv dropped about 45 of 60, and RVP went to Blend. The calibration had
  promised 75: it measured FFmpeg's `testsrc2`, 8 bits and mostly still.
- With RVP's own Resize to 2560x1440 before the smoothing the same preset
  held 59.94: 137 of 153 s without a dropped frame. 384 of the 385 dropped
  frames fell into bursts of 1 to 3 s in which other programs kept the
  processors over 80 % busy. About a quarter of a second of finished
  frames stood ready then.
- RVP still chose the preset for 2160 lines.

### What RVP does since

| Part | Rule | Where |
|------|------|-------|
| Smaller first | MVTools and RIFE get a picture larger than the screen at the largest even size of its shape that fits (since D29 by the performance profile, `smoothing.profile`, below). Not one within 2 % of the screen, nor a file whose container crops the picture. | `crates/app/src/shape.rs` |
| The plan's size | `max-height`, the calibration's answer, the log and the page's "Now:" go by the size the engine gets. | `smoothing::Facts::picture` |
| Record Video | The recording keeps the video's size. The engine is chosen anew by that size, with a script of its own, or there is none. | `App::recorded_smoothing` |
| Above 1080p | An engine runs only once the calibration has all of its measurements, otherwise Blend. "Now:" and the log say why Blend runs: "Blend (not calibrated yet)". "Above" is more than 1080 lines or more pixels than 1920x1080: a film of 2560x1066 is a third more work than 1080p. | `smoothing::large` |
| Search | Fast and Medium above 1080p search on a half-size 8-bit copy; Quality searches the full picture, once. | `smoothing::half_search` |
| Reserve | mpv asks 0.75 s of the output ahead, within 2 GB for the frames on both sides of the script; the script works on 16 (MVTools) or 8 (RIFE) at once. | `smoothing::Work::queue` |
| Calibration | Version 4: a moving 10-bit picture with grain through playback's script. A run that a file stops keeps what it measured, on the disk too, and goes on from there. | `calibration.rs`, `calibration_picture.py` |
| Memory | What takes more than half of the machine's memory is not measured, and so does not run above 1080p. | `Work::memory` |

Settings that name `max-height` keep it, but for one value: RVP before D28
wrote its limit of 1080 lines into every settings file, so a 1080 without
`profile` beside it (which came with D29) becomes 2160, in the presets
too (the owner, 2026-12-31; `smoothing::raise_old_limit`, on reading and on
merging the file). Nobody can tell there who had chosen 1080: the
calibration still decides whether the engine runs above it, and a 1080
chosen since stays. A picture above the limit gets Blend, and "Now:" says
"Blend (higher than the Motion Smoothing page allows)". The release notes
have to say that the limit was raised.

mpv's queue: `concurrent-frames` is how many frames are asked for ahead,
and so the most that stand finished; `buffered-frames` times that is how
many decoded frames mpv keeps, and a script that asks for one mpv has let
go fails. VapourSynth's own `core.num_threads` sets how many are worked on
at once (each script load has a core of its own). In the numbers below the
first is `buffered-frames`, the second `concurrent-frames`. The memory is
calculated from the frames' sizes: it is that of the queues alone.

| Picture, 23.976 to 59.94 | Before | Since | Decoded + finished frames, before | Since |
|--------------------------|--------|-------|-----------------------------------|-------|
| 2560x1440, 10 bits | 4, 16 | 1, 45 | 0.7 + 0.2 GB | 0.5 + 0.5 GB |
| 3840x2160, 10 bits | 4, 16 | 1, 43 | 1.6 + 0.4 GB | 1.1 + 1.1 GB |

The engine's own frames, vectors and caches take two to four times as much
again. Measured on 2026-12-31 as the whole player process on Linux, with a
3840x2160 10-bit source, 64 logical processors and 16 threads for the
script:

| MVTools works on | Fast | Medium | Quality |
|------------------|------|--------|---------|
| nothing (no smoothing) | 0.27 GB | | |
| 2560x1440 | 3.0 GB | 4.3 GB | not measured |
| 3840x2160 | 6.1 GB | 8.7 to 8.9 GB | 12.7 GB (the calibration's script) |

At 2160p the queue of before (4, 16) took 8.2 GB, so the longer reserve
adds little. A smaller `core.max_cache_size` (1024 or 256 MB) changed
nothing; 8 threads instead of 16 took 7.0 GB. `Work::memory` goes by these
numbers for each pixel (800, 1150 and 1550 bytes).

### What functional tests showed

They ran on Linux with libmpv and the VapourSynth runtime of the released
package, on small fixtures. They say what happens, not how fast.

- **Reserve.** A script held up for half a second, with sound: 12 frames
  dropped with 16 asked ahead, none with 45.
- **Seek.** mpv waits for the frames whose work has begun, about as many
  as the threads (6 to 13); the others end at once. The reserve does not
  make a seek longer by its own length.
- **A filter put in anew** while a file plays loses the frames the old one
  held: playback jumped by 0.9 s. RVP seeks to where playback is after it.
- **The half-size search** on a moving square at 1600x1200, Medium: the
  edge of a made frame lies within 1 pixel of halfway in most frames and 6
  to 7 pixels off in 2 of 28; the full search stays within 3. The mask of
  `FlowFPS` makes no difference to it, the coarser vectors do. On moving
  textures the mean error of the luma is that of the full search; the
  colours of Medium come out less exact (0.008 against 0.002 of the
  range), as Fast's always were.
- **Cuts** hold the scene's last frame as before.
- **Colours.** The smaller picture keeps the matrix, the levels, the
  primaries, HDR's transfer and its metadata, Dolby Vision's included.
- **Saved frames.** What mpv saves of its picture (Save Current Source
  Frame, Copy, consecutive images) has the smaller size.
- **Record Video** keeps the video's: a picture of 1600x1200 that played at
  960x720 came out at 1600x1200 with twice the frames, by a calibration
  that promises it, and with its own frames without one.
- **Interlaced frames.** zimg refuses frames marked as interlaced in 4:2:0
  whose height does not divide by four, and the smaller picture may have
  such a height: RIFE's scripts take the mark off before they convert.

### Measured on the host (2026-12-31)

Windows 11, 64 logical processors, a balanced power scheme, no window and
no graphics card: RVP's scripts on the calibration's moving 10-bit picture
of 3840x2160, 23.976 to 59.94. Other programs kept 4 to 5 processors busy
all the time. Each number is one run of 4 s; "before" is 0.1.0-beta.1.

Frames a second the script can make (RVP takes a preset from 72 on):

| Preset | 1440p, before | Since | 2160p, before | Since |
|--------|---------------|-------|---------------|-------|
| Fast | 112 | 153 | 54 | 70 |
| Medium | 64 | 151 | 22 | 70 |
| Quality | 53 | 67 | 18 | 22 |

The half-size search makes Medium as fast as Fast. "1440p" is the film made
smaller for a screen of 2560x1440, which is part of the cost. On the film of
2026-12-30 Fast at 2160p made about 48 where this picture gave 54: a film
may be about a tenth slower.

Frames worked on at once (`core.num_threads`), quiet and with half of the
processors taken by another load:

| | 12 | 16 | 24 | 32 |
|--|----|----|----|----|
| Medium at 1440p, quiet | 134 | 158 | 157 | 152 |
| Medium at 1440p, loaded | 113 | 120 | 140 | 144 |
| Fast at 2160p, quiet | 63 | 72 | 82 | 75 |
| Fast at 2160p, loaded | 51 | 59 | 66 | 70 |

RVP takes 24. The other tables were measured with 16.

Frames dropped in playback around a load on half of the processors for 2 s
(240 frames), on all of them for 1 s (210) and for 2 s (240):

| Asked for ahead | Half, 2 s | All, 1 s | All, 2 s |
|-----------------|-----------|----------|----------|
| Medium at 1440p, before | 185 | 44 | 48 |
| Medium at 1440p, 16, 30, 45 or 60 | 0 | 0 | 0 |
| Fast at 2160p, 16 | 5 | 20 | 50 |
| Fast at 2160p, 43 (the reserve) | 0 | 0 | 7 |

At 1440p this load does not tell the reserves apart: the speed alone
outlasts it. At 2160p the reserve does the work.

A seek in a 2160p film with a keyframe every 5 s, the mean of four, at
1440p with Medium: 0.23 s without smoothing, 0.80 s with it, 0.71 s without
the reserve, 1.14 s before.

### Still to be measured

1. The film above with the defaults, for some minutes, in quiet and with
   other programs' load: the preset chosen, the dropped frames, how long a
   burst the reserve outlasts.
2. The half-size search against the full one by eye.
3. RVP's whole memory on Windows at 1440p and 2160p with each preset; the
   script alone took 2.9 GB (Medium, 1440p) and 4.0, 5.4 and 10.2 GB
   (Fast, Medium and Quality, 2160p) with 16 threads.
4. RIFE and RIFE (TensorRT) with the longer queue and the calibration's
   new picture, at the card's test power limit.

## Artifacts, RIFE's half-size search and the profiles (D29, 2026-12-31)

The owner watched the 2160p film at 1440p with MVTools Medium: smooth, but
with many artifacts, and asked whether the smaller picture was the reason.

### How it was measured

From a 23.976 fps film every second frame was left out, each engine made it
again, and the result was compared with the real one: the mean difference in
luma (10 bits), six frames a scene, at 1440p. Scene A is calm, B and C have
fast motion, C has cuts too (none inside a pair that was compared). The
gap is twice that of playback, so these are hard cases. Two scenes of Big
Buck Bunny (Blender, CC BY; 60 fps, 1080p) stand for clean animation. RIFE
ran through its ONNX model on the processor. "Size" is the picture RIFE
works on. Lower is better.

| | A | B | C | Animation 1 | Animation 2 |
|--|---|---|---|---|---|
| MVTools Medium | 1.50 | 3.84 | 3.93 | 0.78 | 0.65 |
| RIFE, 1440p | 1.23 | 3.37 | 2.97 | | |
| RIFE, 1440p, half-size search | 1.29 | 2.46 | 2.70 | | |
| RIFE, 1080p | 1.23 | 3.17 | 2.81 | 0.58 | 0.55 |
| RIFE, 1080p, half-size search | 1.30 | 2.51 | 2.68 | 0.61 | 0.60 |
| RIFE, 720p | 1.24 | 2.41 | 2.66 | 0.72 | 0.77 |
| RIFE, 720p, half-size search | 1.29 | 2.73 | 2.57 | 0.78 | 0.87 |

### What it says

- **The smaller picture is not the reason.** MVTools on the 2160p film made
  1440p after the smoothing instead of before it: 4.08 against 3.97; bicubic
  against Lanczos: 3.97 and 3.99 (another set of frames). Nor is D28's
  half-size search of MVTools: its error is a little below the full one's in
  all three scenes.
- **MVTools tears what moves fast.** Another mask (`mask=2`) gained 4 to 6 %,
  hiding the torn places by their error or a lower threshold for scene
  changes made it worse.
- **RIFE is closer everywhere.** Its search sees only so far: in fast scenes
  a smaller picture, or the search on a half-size one, brings more of the
  motion within its reach. At 1440p the half-size search takes 27 and 9 % off
  the error in fast scenes and adds 5 % in the calm one. At 720p it gains
  nothing in most, so those pictures get the whole search.
  (Three scenes of one film at twice playback's gap: the wider study below
  found this for very long moves only, not on average.)
- **It is softer.** The fine detail (the mean of a Laplacian) of its new
  frames is 0.85 to 0.97 at 1440p where the film has 1.05 to 1.17; the whole
  search has 1.35 to 1.60, more than the film: false detail.

### The half-size search

RIFE v4.6 looks for the motion in four rounds on the picture made 8, 4, 2
and 1 times smaller. Practical-RIFE's `scale=0.5` makes each half as large
again: the factors before the rounds are halved, those after them and the
motion's lengths doubled; the weights stay. In ncnn's `flownet.param` these
are 18 layers, in vs-mlrt's ONNX 18 constants. RVP's
ONNX file is byte for byte what vs-mlrt's own `scale=0.5` makes, which
needs Python's `onnx` at run time. The rounds work on a quarter of the pixels: with Mesa's Vulkan driver
on the processor a scene at 720p took 12 s instead of 25.

### Still to be measured

1. Both half-size searches on a graphics card: the calibration measures
   them, and builds TensorRT's engine for it first (minutes, once). The
   build runs outside the script since then: inside it, it held every other
   script of the process up, a film's too.
2. That TensorRT computes the changed model as ncnn does (TensorRT 10.16
   computed the whole one wrongly on a card, `m18-tensorrt.md`):
   `render_vf` with both.
3. The modes by eye, in a film.

## The automatic choice (D30, 2027-01-01)

The owner asked for an engine RVP chooses itself, by the best quality for
the screen and the picture. That needs an order of the engines that holds
for more than one film.

### How it was measured

Frames of 50 and 60 fps clips were left out, each engine made them again,
and the results were compared with the real ones, on the processor (RIFE
through its ONNX model with RVP's changes for the half-size search, MVTools
through RVP's scripts). The clips are SVT's and Netflix's from
media.xiph.org (2160p) and Big Buck Bunny (1080p): sport, crowds, pans,
foliage, water, faces, dark rooms, grain, near still, animation, scrolling text,
fades. The first study has 31 scenes with 12 pairs each, at a gap near
playback's (1/25 to 1/30 s) and at twice that. A second one, made to refute
the first, has metric code of its own, 22 live and 21 animated places
(mostly other frames of the same clips), film's motion blur, and a look at
the pictures. It confirmed the method and the order, with corrections that
are in the text below.

The error is the mean difference in luma in steps of 1023, over the frames
shown at 24 to 60 (one in five is the film's own). The second study's
figures, live clips, playback's gap; "blurred" is the error after an equal
blur of both pictures, which takes sharpness and grain out of it:

| Shown at | Engine | Error | Blurred, new frames | SSIM, new frames |
|--|--|--|--|--|
| 1440p | RIFE, 1440p | 10.89 | 7.01 | 0.911 |
| | RIFE, 1080p | 11.66 | 7.12 | 0.912 |
| | RIFE, half-size search, 1440p | 11.92 | 7.64 | 0.899 |
| | MVTools Quality | 12.04 | 8.09 | 0.899 |
| | MVTools Fast | 12.71 | 8.70 | 0.895 |
| | MVTools Medium | 12.77 | 8.63 | 0.892 |
| | RIFE, 720p | 13.35 | 7.60 | 0.900 |
| | Blend | 25.17 | 19.72 | 0.743 |
| 1080p | RIFE, 1080p | 10.42 | 7.12 | 0.921 |
| | MVTools Quality | 11.38 | 8.09 | 0.911 |
| | MVTools Medium | 11.52 | 8.27 | 0.910 |
| | RIFE, half-size search, 1080p | 12.28 | 8.39 | 0.900 |
| | RIFE, 720p | 12.47 | 7.59 | 0.912 |
| | MVTools Fast | 12.65 | 9.27 | 0.901 |
| 2160p | RIFE, 2160p | 12.09 | 7.07 | 0.887 |
| | RIFE, half-size search, 2160p | 12.27 | 7.15 | 0.884 |
| | RIFE, 1440p | 12.65 | 7.01 | 0.894 |
| | RIFE, 1080p | 13.10 | 7.12 | 0.893 |
| | MVTools Quality | 13.31 | 8.15 | 0.873 |
| | MVTools Fast | 13.58 | 8.47 | 0.874 |
| | MVTools Medium | 13.68 | 8.40 | 0.869 |

(MVTools' figures are without its brightness fault, see below.)

### What it says

- **RIFE's whole search is the best at every size**, live and animated: at
  1080p in 18 of 22 live places and 17 of 21 animated ones against MVTools
  Medium.
- **The half-size search is worse on average**, by 12 % at 1440p and 22 % at
  1080p at playback's gap (17 of 22 and 20 of 22 places), by 4 and 9 % at
  twice that. It wins where things really move far: blocks that moved more
  than 96 pixels (of a 1080p picture) had 10 % less error at 1440p, most of
  it in a few places (7 of 14 were better). In even pans it wins from 72 to
  96 pixels on, with film's motion blur from 48 to 72. D29's two fast scenes
  may have been of that kind; how far things moved in them was not measured.
  Neither study found D29's gain of 9 to 27 % over a whole scene at
  playback's gap; the most in one place was 17 %, at a wide gap.
- **RIFE on a smaller picture is worth it.** For a 1440p screen the whole
  search at 1080p has the error of the half-size one at 1440p (11.66 against
  11.92, 12 of 22 places) and better structure (SSIM: 21 of 22); it keeps
  58 % of the fine detail, the half-size search 69 %. With film's motion
  blur, at twice that gap, the two are level by error (12.93 against 12.83,
  7 of 22 places) and the whole search has the better structure (17 of 22).
  With TensorRT on the host's RTX 50-series card the calibration measured
  141 frames a second for it against 80 for the half-size one at 1440p; by
  the processor's timings the two cost about the same. For a 2160p screen
  1440p and 1080p both beat MVTools at 2160p by structure (18 to 22 of 22),
  and 1080p is level with it by plain error. At 720p RIFE loses to MVTools
  at 1080p and 1440p by plain error (7 and 6 of 22 places) and is level with
  it by structure (12 of 22 in both).
- **Where only the half-size search is fast enough** it still beats Blend by
  far (12.28 against 24.59 at 1080p, 21 of 22 places) and MVTools Fast by a
  little (12.65, 13 of 22; 15 of 18 at twice the gap), but not MVTools Medium
  (11.52). For a 2160p screen the half-size search at 1440p beats MVTools
  Fast at 1440p (13.66 against 14.44, 16 of 22).
- **MVTools' presets**: at 1080p Medium has 11 % less error than Fast in
  live clips and 5 % in animation, and Quality 1 to 2 % less than Medium at
  most. At 1440p, where Medium searches on a half-size copy, it is 2 %
  behind Fast, and Quality has 8 % less error than Medium. At 2160p Quality
  is level with Fast at playback's gap and behind it at
  wider ones.
- **Text in the picture** is MVTools' best case and the half-size search's
  worst: on the letters of small burnt-in subtitles the error was 36 with
  RIFE, 93 with the half-size search and 10 with MVTools Medium. The whole
  picture was still closer with RIFE. Subtitles mpv draws are not in the
  picture.
- **Choosing by the kind of scene** would gain 1 to 1.5 % at playback's gap,
  with hindsight: not built.
- **By eye**: MVTools Medium and Quality tear around fast limbs, feathers
  and falling water at 1440p, where Fast blurs and both RIFEs stay whole.
  RIFE's whole search can break a thin fast object in two, and leaves a
  faint pixel pattern on smooth areas (1 to 2 steps of 1023), seen at high
  zoom only.

### Found on the way

MVTools makes 10-bit frames 1 to 3 steps of 1023 darker than their sources
(a value loses its 256th part, rounded down), so 8-bit video is not
affected. At 24 to 60 every new frame has it and the film's own have not. Not
corrected yet.

### Not measured

Real 24 fps film with the frames between; a street at night; drawn animation; animation above
1080p; colour; movement (flicker, a change between the film's sharper
frames and softer new ones); RIFE through TensorRT or ncnn on a card, whose
pictures may differ from the ONNX model's on the processor.
