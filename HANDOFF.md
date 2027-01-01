# Handoff: what comes next

State on 2026-11-17: every goal of `docs/PLAN.md` is done, goals U-W
and V-W (the Windows parts of U and V) last. Before them, on 2026-11-15:
the Ubuntu boot run (M6 to M18 on the owner's Ubuntu 26.10 boot, GNOME
Wayland, RTX 50-series card) is in `docs/test-runs/2026-11-15-ubuntu-boot.md`
and `docs/goals/goal-s-status.md`; the Linux audit that followed is
`docs/audits/linux.md`, and goal U fixed it (`docs/goals/goal-u-status.md`).
After goal U, on the same boot: the README for readers with screenshots
(`tools/screenshots/tour.sh`), a closed file's last frame no longer left
under the logo (3da5d59), the Unified Remote notes below, and goal V's
twelve interface languages.

## The next goals

Goals U-W and V-W, the Windows parts of U and V, ran on 2026-11-17 from
WSL on the Windows test VM (`docs/goals/goal-u-status.md` and
`goal-v-status.md`, "Windows"). Goals AA (M20, PotPlayer's settings) and
AB (M21, the page for a phone's browser) followed on 2026-12-29 and 30
(`docs/goals/goal-aa-status.md`, `goal-ab-status.md`; a real phone over
HTTPS is open); no goal is planned after them. The `/goal` texts of every
goal are in PLAN.md section 10.

## Starting on the Ubuntu boot

1. Log in to the GNOME Wayland session; `git -C ~/rvp pull`.
2. The local test material (never committed) is in `~/rvp-local`, and
   `~/rvp-local/kit-env.sh` sets the kit's variables (`source` it).
3. In a terminal inside the GNOME session (not over SSH): `cd ~/rvp`,
   start Claude Code, and give it the goal's text.

Never use sudo: the owner installs packages. Silent checks (Xvfb, no
sound) need no notice; anything that opens a window on the desktop or
plays sound is announced first, and GPU work is guarded with
`nvidia-smi` before and after.

## Starting in WSL

`git -C ~/rvp pull`, then the goal's text. The Windows test VM
is shared: ask every session that uses it (`ListAgents`) before a run.
Anything on the Windows host desktop needs the owner's permission each
time.

## Open items

- **Windows' media controls in CI**: the "Opened" for the first 30 s was
  intermittent; since 29f9529 the state passes through a real change in
  the controls' first 30 s, and CI's `m8-smtc.ps1` passed at once there.
  Watch the next CI runs.
- **Han characters on Windows** (goal V-W): Chinese mixed Yu Gothic
  UI's Japanese shapes with Microsoft YaHei or JhengHei UI on an English
  Windows; fixed on 2026-11-18 (the language's own UI font first). Look
  at Chinese once on Windows 11, where the controls' font is Segoe UI
  Variable.
- **Menus over fullscreen on Windows** (2026-11-28, 74034b1): while the
  window covers its screen, the menus and tooltips are drawn in it
  (`popupsInside`), as popup windows over a fullscreen OpenGL window
  made the screen blink. Checked by the self-test on Linux; the owner's
  look at it on the host is owed. The settings window, the control panel
  and the file dialogs are still windows of their own over fullscreen.
- **SVP and a second window** (2026-11-18): SVP attached to the first
  window only after the second (`--svp-second`) had closed, 174 s later.
- The repository is public since 2026-11-18 with its history rewritten
  (D21): every commit has a new hash. Clones made before (the owner's
  Ubuntu boot, the kit's copies) must be cloned again; the private
  original is `woffko/rvp-private`. Kit runs set `RVP_KIT_LABEL`
  (`ubuntu-boot`, `ubuntu-vm`) for their reports' names.
- **Smoothing, open after the second beta**: a real film for some minutes
  with a new installation's settings, Direct3D 11's check at the start on
  more graphics cards, RIFE's half-size search by eye, TensorRT's result
  against ncnn's.
- **Found in the review before the second beta, open** (2027-01-01):
  smoothing with VapourSynth on a file whose frame rate changes falls
  behind the sound (an `fps` filter before the script, once it is shown to
  drop nothing on ordinary MKV files); RIFE's scripts write full-range
  video as limited; grey video without colour planes (FFV1) ends RVP on
  Linux in libmpv's assertion, and mpv names the format only with the first
  frame; a script's engine is left out for the session for one file's
  fault. Smaller: a Direct3D 11 chosen before the second beta falls back to
  OpenGL with no word in the window (`direct3d.rs`); the smoothing page's
  reasons ("Why: ...") are English in every language; the settings' search
  finds "Preset" while the automatic engine hides it; with "rotate by the
  file" off, Rotate adds the file's own turn; `trtexec` outlives an RVP
  that crashed and leaves its `.part` file; RIFE's folder on a drive
  without short names.
- **A test that hangs with libmpv 0.37** (Ubuntu's, in WSL): in about one
  run of four
  `a_video_filter_changed_on_a_clip_shorter_than_the_wait_comes_at_its_next_start`
  (`crates/app/tests/album_end.rs`) waits for good at the clip's second
  start (`seeking` stays "yes"), with 0.1.0-beta.1's code as well (7 of 24
  runs). None of 32 runs did with the libmpv of RVP's packages.
- The second beta, v0.1.0-beta.2 (a1e5829, 2027-01-02), is the newest
  pre-release on the repository's Releases page, made as the ones before:
  smoothing on films up to 2160p (D28), RIFE's half-size search and the
  profiles (D29), the engine RVP chooses itself (D30), Direct3D 11 for new
  installations on Windows (D27), a remote control's double tap, and zbus
  6.12.0 (RUSTSEC-2026-0752). Before it went out: a review of everything
  since the first beta, the whole set of checks here and GitHub's CI, on
  the Windows VM `m3`, `m18`, `m21`, `m20` and `m8` on the release's own
  files and the update from the first beta (installed and portable), the
  whole self-test, `m21`, the smoothing, MPRIS and the awake request on a
  Fedora 44 desktop, and the .deb's update on the Ubuntu VM. An RVP
  started without a self-test over SSH on the Windows VM shows no window
  and opens no log, and a plain one holds the channel the update check's
  new RVP hands itself over to: start nothing beside that check.
- The first beta, v0.1.0-beta.1 (23917bf, 2026-12-30), was made as the
  ones before:
  the page for a phone's browser (M21), PotPlayer's settings (M20), the
  settings window's pages on demand, seeks that do not hold the window,
  smoothing while the camera moves, and zbus 6.10.0 (RUSTSEC-2026-0740).
  Before it went out: `cargo xtask ci`, GitHub's CI, on the Windows VM the
  update from alpha.7 (installed and portable) and `m3`, `m18`, `m21`,
  `m20` and `m8` on the release's own files, the whole self-test, `m21`,
  MPRIS and the awake request on a Fedora 44 desktop, and the .deb's
  update from alpha.7 on the Ubuntu VM. Open: a real phone over HTTPS.
- The seventh alpha, v0.1.0-alpha.7 (bae4e92, 2026-12-28), was made as the
  ones before:
  the video drawn on the render thread and the menus kept and made ready
  (a580510, 8715a33), an end to the tries for a lost audio track in a
  pause, and zbus 6.9.0 (RUSTSEC-2026-0724). Before it went out: `cargo
  xtask ci`, GitHub's CI, the Windows VM's `m3`, `m18` and `m8` and the
  updater's check on the release's own files, the whole self-test, MPRIS
  and the awake request on a Fedora 44 desktop, and the .deb's update from
  alpha.6 on the Ubuntu VM.
- The sixth alpha, v0.1.0-alpha.6 (78c5dd4, 2026-12-25), was made as the
  fifth was:
  an AppImage that starts on Fedora (issue #3, checked on a Fedora 44
  Workstation VM), the pointer over a menu opened while it was hidden,
  RVP's own fullscreen window on Windows, and shuffle and repeat, partly
  from the fork RVP Lite (its author is named in those commits). Before it
  went out: `cargo xtask ci`, GitHub's CI, the Windows VM's `m3`, `m18` and
  `m8` and the updater's check on the release's own files, and the .deb's
  update from alpha.5 on the Ubuntu VM. Once it was out, an alpha.5
  AppImage found it on GitHub (GitHub's answer can lag a minute).
- Issue #1 is open: over RVP the pointer does not reach one reporter's
  display (Intel UHD 770) while screenshots show it. The cause is unknown;
  a driver that loses the pointer while RVP's window goes straight to the
  screen is a guess. The diagnostic version of AGENTS.md's "Shell notes"
  is for that reporter; the next step is their `rvp-debug.log`.
- The fifth alpha, v0.1.0-alpha.5 (7b41280, 2026-12-24), was the first that
  updates itself (D23): the Windows installer and portable ZIP built in
  WSL with the libmpv of the release `libmpv-20261029` (which CI's
  Windows jobs build and test with too), the Linux AppImage and .deb from
  CI at that commit, and SHA256SUMS.txt. Before it went out: `cargo xtask
  ci`, GitHub's CI, the Windows VM's `m3`, `m18`, `m8` and `m14` and the
  kit's `m2build` and then `m18` on the Ubuntu VM (three self-tests of
  `m8` had one failed check each, the test's own: the film's end taken for
  a click's pause, and a wait that was over before its first look; `m7`
  again passed whole, and the self-test is corrected since). The release's
  own installer, portable ZIP and .deb each updated themselves to a test
  build 0.1.0-alpha.6 (`tools/windows-vm/update-all.ps1`; the .deb with
  `sudo` in `pkexec`'s place), and once it was out an installed older
  build found it on GitHub and downloaded it. The desktop's password
  question for the .deb is not tried yet. The second to fourth alphas, v0.1.0-alpha.2 (45ae990,
  2026-11-21), v0.1.0-alpha.3 (3671ee3, 2026-11-28) and v0.1.0-alpha.4
  (a5fa882, 2026-12-19), were made the same way.
- A release from now on is what installed copies fetch: its tag and file
  names must be the ones `crates/app/src/update.rs` asks for (AGENTS.md,
  "Updates (D23)"), and its notes need the "## Changed" heading.
- The first alpha, v0.1.0-alpha.1 (792c29f), keeps its Linux AppImage
  and .deb. Its Windows installer and portable ZIP were withdrawn on
  2026-11-21: they were packaged with an older libmpv build than the one
  a release takes.
- Motion smoothing and seeks (2026-11-21): mpv's `vapoursynth` filter
  counts its frames, so `hr-seek-framedrop` stays off beside it and the
  frames before a seek's target pass as the original (AGENTS.md, "Shell
  notes", M18). The fast path was checked with MVTools on both VMs; with
  RIFE and RIFE (TensorRT) it is unchecked on a GPU.
  The AviSynth+ headers' licence file is missing from the Linux
  packages' notices (no licence file at the top of their repository).
- Wayland: a second `rvp` cannot hand the window its activation token
  (needs Qt's private Wayland API); GNOME may say "RVP is ready" instead
  of raising it.
- `tools/linux-kit/sources.sh` mirrors neither vs-mlrt nor TensorRT.
- Not tried on hardware: an Xbox controller on Linux; GNOME without the
  AppIndicator extension (no tray).
- A crash log in the owner's state folder, `crash-20261115-052321-native.log`
  (c3f58dc, signal 11, no backtrace): its cause is unknown.
- Unified Remote on the owner's boot (not RVP's code): the owner's own
  server starts with the session, and RVP's remote is not installed in
  it yet (Remote Control page: enable, then Add to Unified Remote);
  custom remotes such as RVP's need Unified Remote's Full app. Its Power
  remote has no Lock on Linux (Unified Remote's own layout), and its
  mouse moves but does not click on Wayland: its uinput device sends a
  button's press and release in one frame (`evtest`, 2026-11-15), which
  libinput drops. Workarounds: GSConnect for the mouse, or a small proxy
  that splits the frames (not made; the owner chooses).
- The owner's look at the Unified Remote remote's design (postponed in
  goal Q).
- M3's one-week trial, if the owner still wants it.
