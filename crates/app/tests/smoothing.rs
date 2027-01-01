//! M18's motion smoothing in headless libmpv (no window, no sound): Blend's
//! options, and where a VapourSynth runtime with MVTools is (`VSSCRIPT_PATH`
//! or a system install; skipped elsewhere) the smoothed moving square of
//! `fixture-square.mkv` (twice the frames, the square halfway in the frames
//! between), the picture after exact seeks in `fixture-square-b.mkv`
//! (non-reference B-frames) and the original before a seek's target,
//! toggles during playback, SVP's `@svp` untouched and RVP's own script
//! slot taking smoothing's place; and D28's parts: the picture made smaller
//! for the screen, the search on a half-size copy above 1080p, the reserve
//! of finished frames and the calibration's moving picture.
//!
//! `RVP_TESTDATA` points at `testdata/media` when the test runs elsewhere
//! (the Windows VM).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rvp_app::calibration::{Calibration, Point, SIZES, VERSION};
use rvp_app::picture::{ExtendMethod, Resize, ResizeTarget, ResizeWhen, Screen};
use rvp_app::record::RecordCommand;
use rvp_app::smoothing::{
    Engine as SmoothingEngine, Files, Parts, Plan, Preset, Profile, SmoothingCommand, Work,
    filter_entry, mvtools_file, rife_files, script,
};
use rvp_app::video::Rotation;
use rvp_app::{Action, App, Aspect, Settings, UiRequest};
use rvp_engine::{Engine, EngineOptions, PropertyId};

fn fixture(name: &str) -> String {
    let dir = std::env::var_os("RVP_TESTDATA").map_or_else(
        || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/media")),
        PathBuf::from,
    );
    dir.join(name).to_string_lossy().into_owned()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rvp-smoothing-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// The VSScript library mpv will load: `VSSCRIPT_PATH` or a system install.
fn vsscript() -> Option<PathBuf> {
    std::env::var_os("VSSCRIPT_PATH")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            [
                "/usr/lib/x86_64-linux-gnu/libvapoursynth-script.so.0",
                "/usr/lib/x86_64-linux-gnu/libvapoursynth-script.so",
                "/usr/local/lib/libvapoursynth-script.so",
            ]
            .map(PathBuf::from),
        )
        .find(|path| path.is_file())
}

fn pump(app: &mut App, engine: &Engine, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        app.drain(engine, Instant::now());
    }
}

/// A headless engine and an app playing `file` with smoothing on: the
/// filter's frames at once (they are under test; the original shown first
/// after a start or a seek has its own test and the self-test).
fn playing(dir: &Path, file: &str, engine_choice: SmoothingEngine) -> (Engine, App) {
    playing_with(dir, file, engine_choice, 0)
}

/// [`playing`] with `original_first` seconds of the original first.
fn playing_with(
    dir: &Path,
    file: &str,
    engine_choice: SmoothingEngine,
    original_first: u32,
) -> (Engine, App) {
    playing_as(dir, file, |settings| {
        settings.smoothing.engine = engine_choice;
        settings.smoothing.original_first = original_first;
    })
}

/// [`playing`] with settings of the test's own.
fn playing_as(dir: &Path, file: &str, change: impl FnOnce(&mut Settings)) -> (Engine, App) {
    let engine = Engine::new(&EngineOptions::headless()).expect("engine");
    let app = playing_in(&engine, dir, file, change);
    (engine, app)
}

/// [`playing_as`] in an engine of the test's own.
fn playing_in(engine: &Engine, dir: &Path, file: &str, change: impl FnOnce(&mut Settings)) -> App {
    let mut settings = Settings {
        reopen_last_file: false,
        remember_positions: false,
        // SVP mode off: its watch is not under test here.
        ipc_server: String::new(),
        hwdec: "auto-safe".to_owned(),
        ..Settings::default()
    };
    settings.smoothing.enabled = true;
    settings.smoothing.preset = Preset::Quality;
    // The headless player knows no display: twice the source's rate.
    "2x".clone_into(&mut settings.smoothing.target);
    settings.smoothing.original_first = 0;
    change(&mut settings);
    let mut app = App::new(settings, dir).expect("app");
    app.prepare_svp(vsscript());
    app.start(engine, &[file.to_owned()]).expect("start");
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.model.double(PropertyId::TimePos).unwrap_or(0.0) < 0.3 {
        assert!(Instant::now() < deadline, "the fixture plays");
        pump(&mut app, engine, 20);
    }
    app
}

/// [`playing_as`] on a screen of `screen` pixels, with a calibration by
/// which every preset of MVTools keeps any rate at every size.
fn playing_calibrated(
    dir: &Path,
    file: &str,
    screen: (u32, u32),
    change: impl FnOnce(&mut Settings),
) -> (Engine, App) {
    let engine = Engine::new(&EngineOptions::headless()).expect("engine");
    let mut settings = Settings {
        reopen_last_file: false,
        remember_positions: false,
        ipc_server: String::new(),
        hwdec: "auto-safe".to_owned(),
        ..Settings::default()
    };
    settings.smoothing.enabled = true;
    settings.smoothing.engine = SmoothingEngine::MvTools;
    "2x".clone_into(&mut settings.smoothing.target);
    settings.smoothing.original_first = 0;
    change(&mut settings);
    let mut app = App::new(settings, dir).expect("app");
    app.prepare_svp(vsscript());
    app.start(&engine, &[]).expect("start");
    app.set_screen(&engine, on_screen(screen));
    app.set_hardware("the test's machine".to_owned());
    let points = Preset::ALL
        .into_iter()
        .flat_map(|preset| {
            SIZES.map(|(width, height)| Point {
                engine: SmoothingEngine::MvTools,
                preset,
                width,
                height,
                fps: 1000.0,
            })
        })
        .collect();
    let calibration = Calibration {
        version: VERSION,
        key: app.calibration_key().expect("a key"),
        date: "2026-12-31".to_owned(),
        points,
        failed: rvp_app::calibration::ENGINES[1..].to_vec(),
    };
    rvp_app::calibration::save(dir, &calibration).expect("calibration.json");
    // Told again, the app reads it.
    app.set_hardware("the test's machine".to_owned());
    app.open(&engine, &[file.to_owned()], false).expect("open");
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.model.double(PropertyId::TimePos).unwrap_or(0.0) < 0.3 {
        assert!(Instant::now() < deadline, "the fixture plays");
        pump(&mut app, &engine, 20);
    }
    (engine, app)
}

/// A screen of this many pixels whose rate is not known.
fn on_screen((width, height): (u32, u32)) -> Screen {
    Screen {
        width,
        height,
        ..Screen::default()
    }
}

/// The labels of mpv's video filter chain, in order.
fn labels(engine: &Engine) -> Vec<String> {
    engine
        .get_text("vf")
        .unwrap_or_default()
        .split(',')
        .filter_map(|entry| entry.strip_prefix('@'))
        .filter_map(|entry| entry.split(':').next())
        .map(str::to_owned)
        .collect()
}

#[test]
fn blend_is_mpvs_interpolation_and_gives_the_sync_back() {
    let dir = scratch("blend");
    let (engine, mut app) = playing(&dir, &fixture("fixture-60s.mkv"), SmoothingEngine::Blend);
    assert_eq!(app.smoothing_plan(), Plan::Blend(""));
    assert_eq!(engine.get_text("interpolation").as_deref(), Some("yes"));
    assert_eq!(
        engine.get_text("video-sync").as_deref(),
        Some("display-resample")
    );
    assert!(!labels(&engine).contains(&"rvpsmooth".to_owned()));
    app.dispatch(&engine, Action::Smoothing(SmoothingCommand::Toggle));
    assert_eq!(app.smoothing_plan(), Plan::Off("off"));
    assert_eq!(engine.get_text("interpolation").as_deref(), Some("no"));
    assert_eq!(engine.get_text("video-sync").as_deref(), Some("audio"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The square's left edge on row 120: the first column whose run of 30
/// white pixels starts there.
fn square_edge(image: &rvp_engine::Image) -> Option<usize> {
    edge_in(image, 320)
}

/// [`square_edge`] in a picture made `width` columns wide.
fn edge_in(image: &rvp_engine::Image, width: usize) -> Option<usize> {
    let run = 30 * width / 320;
    let white = |x: usize| {
        image
            .rgb(x, 120 * width / 320)
            .is_some_and(|pixel| pixel.iter().all(|value| *value > 200))
    };
    (0..image.width.saturating_sub(run)).find(|x| (*x..*x + run).all(white))
}

#[test]
fn mvtools_doubles_the_frames_and_puts_the_square_halfway() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("square");
    let (engine, mut app) = playing(
        &dir,
        &fixture("fixture-square.mkv"),
        SmoothingEngine::MvTools,
    );
    assert!(
        matches!(
            app.smoothing_plan(),
            Plan::Filter {
                engine: SmoothingEngine::MvTools,
                rate: (48, 1),
                ..
            }
        ),
        "{:?}",
        app.smoothing_plan()
    );
    assert_eq!(labels(&engine), ["rvpsmooth"]);
    assert!(app.effective_hwdec().ends_with("copy") || app.effective_hwdec() == "no");
    // The script takes the source at its own 24 frames a second: it is
    // written before mpv knows `container-fps`, from the demuxer's track,
    // and 24000/1001 there left the picture 0.1 % behind the sound.
    let script = dir
        .join("vapoursynth")
        .join(format!("rvp-smooth-{}.vpy", std::process::id()));
    let text = std::fs::read_to_string(&script).expect("the script");
    assert!(
        text.contains("clip = core.std.AssumeFPS(video_in, fpsnum=24, fpsden=1)\n"),
        "{text}"
    );
    // Paused where the square moves right (frames 12 to 17 of the source:
    // 8 pixels a frame), then one output frame at a time.
    engine.set_pause(true).expect("pause");
    engine
        .command("seek", &["0.5", "absolute+exact"])
        .expect("seek");
    pump(&mut app, &engine, 1500);
    let mut frames = Vec::new();
    for index in 0..6 {
        if index > 0 {
            step(&engine, &mut app);
        }
        let time = engine.get_double("time-pos").expect("time");
        let image = engine.screenshot_raw("video").expect("screenshot");
        frames.push((time, square_edge(&image)));
    }
    for pair in frames.windows(2) {
        let ((t0, e0), (t1, e1)) = (pair[0], pair[1]);
        assert!(
            ((t1 - t0) - 1.0 / 48.0).abs() < 0.002,
            "frames 1/48 s apart: {frames:?}"
        );
        let (Some(e0), Some(e1)) = (e0, e1) else {
            panic!("the square is in every frame: {frames:?}");
        };
        assert!(
            e1 > e0 && (e1 - e0).abs_diff(4) <= 1,
            "the square moves 4 pixels a frame (halfway between the source's 8): {frames:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// One output frame on, paused: its time.
fn step(engine: &Engine, app: &mut App) -> f64 {
    let before = engine.get_double("time-pos").unwrap_or(f64::NAN);
    engine.command("frame-step", &[]).expect("frame-step");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        pump(app, engine, 20);
        if let Some(time) = engine.get_double("time-pos")
            && (time - before).abs() > 1e-6
        {
            return time;
        }
        assert!(Instant::now() < deadline, "a frame step");
    }
}

/// `fixture-pan.mkv`'s bright bars start at this place of their period of
/// 80 pixels, tall ones on row 120 and wide ones on column 160.
fn bar_edge(image: &rvp_engine::Image, wide: bool) -> Option<i64> {
    let bright = |at: usize| {
        let pixel = if wide {
            image.rgb(160, at)
        } else {
            image.rgb(at, 120)
        };
        pixel.is_some_and(|pixel| pixel[1] > 128)
    };
    let edge = (100..180).find(|at| bright(*at) && !bright(at - 1))?;
    i64::try_from(edge % 80).ok()
}

/// A panning camera makes each frame differ much from the last, by more
/// than both thresholds for a cut: none of these is one, and the frames
/// between are made. The cut in the pan's middle still is: the frame
/// between its two scenes is the first one's last. (The owner's film,
/// 2026-12-29: the smoothing stopped while the camera moved.)
#[test]
fn a_moving_camera_is_no_cut() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    for scene_change in ["normal", "high"] {
        let dir = scratch(&format!("pan-{scene_change}"));
        let (engine, mut app) = playing_as(&dir, &fixture("fixture-pan.mkv"), |settings| {
            settings.smoothing.engine = SmoothingEngine::MvTools;
            scene_change.clone_into(&mut settings.smoothing.scene_change);
        });
        let script = dir
            .join("vapoursynth")
            .join(format!("rvp-smooth-{}.vpy", std::process::id()));
        let text = std::fs::read_to_string(&script).expect("the script");
        let threshold = rvp_app::smoothing::scene_threshold(scene_change).expect("a threshold");
        assert!(text.contains(&format!("here > {threshold} and")), "{text}");
        engine.set_pause(true).expect("pause");
        engine
            .command("seek", &["1.0", "absolute+exact"])
            .expect("seek");
        pump(&mut app, &engine, 1500);
        let edge = |engine: &Engine, wide: bool| {
            bar_edge(&engine.screenshot_raw("video").expect("screenshot"), wide)
        };
        let mut edges = vec![edge(&engine, false).expect("a bar")];
        for _ in 0..8 {
            step(&engine, &mut app);
            edges.push(edge(&engine, false).expect("a bar"));
        }
        for pair in edges.windows(2) {
            let moved = (pair[0] - pair[1]).rem_euclid(80);
            assert!(
                (3..=5).contains(&moved),
                "{scene_change}: 4 pixels to the left in each frame: {edges:?}"
            );
        }
        // Source frame 143, the frame after it, and frame 144.
        engine
            .command("seek", &["5.9584", "absolute+exact"])
            .expect("seek");
        pump(&mut app, &engine, 1500);
        let last = edge(&engine, false);
        assert!(
            last.is_some(),
            "{scene_change}: the first scene's last frame"
        );
        step(&engine, &mut app);
        assert_eq!(
            edge(&engine, false),
            last,
            "{scene_change}: held at the cut"
        );
        step(&engine, &mut app);
        assert_eq!(edge(&engine, false), None, "{scene_change}: the next scene");
        assert!(edge(&engine, true).is_some(), "{scene_change}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The square's left edge at `time` of the source (make-m18-fixtures.sh:
/// its frame `n`, counted from 1, has it at `abs(mod(8 n + 240, 480) -
/// 240) + 20`; between two frames, in between).
fn square_at(time: f64) -> f64 {
    let n = time * 24.0 + 1.0;
    ((8.0 * n + 240.0).rem_euclid(480.0) - 240.0).abs() + 20.0
}

/// An exact seek into the middle of a group of pictures. mpv decodes from
/// the keyframe on, and with `hr-seek-framedrop` none of the non-reference
/// frames before the target, while the others still go through the
/// filters. mpv's `vapoursynth` filter times its frames by counting them,
/// so the picture then is as many frames ahead of its timestamps, and of
/// the sound, as were left out (the owner's film, 2026-11-21: a seek 2.8 s
/// past a keyframe). `fixture-square-b.mkv` is one group with three such
/// frames in four: the picture after a seek must be its own time's.
#[test]
fn an_exact_seek_shows_the_picture_of_its_time() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("seek");
    let (engine, mut app) = playing(
        &dir,
        &fixture("fixture-square-b.mkv"),
        SmoothingEngine::MvTools,
    );
    assert_eq!(labels(&engine), ["rvpsmooth"]);
    engine.set_pause(true).expect("pause");
    // Away from where the square turns (every 1.25 s from 1.208 s on), and
    // back again: every seek starts at the file's one keyframe.
    for target in [4.2, 1.9, 7.9] {
        let took = seek_exact(&engine, &mut app, target);
        eprintln!("the seek to {target} through the engine took {took:?}");
        let time = engine.get_double("time-pos").expect("time");
        let image = engine.screenshot_raw("video").expect("screenshot");
        // A column of a 320-pixel picture: exact as a float.
        let edge = square_edge(&image).and_then(|edge| u32::try_from(edge).ok());
        let expected = square_at(time);
        assert!(
            edge.is_some_and(|edge| (f64::from(edge) - expected).abs() <= 3.0),
            "after a seek to {target} the picture at {time} is that time's: \
             the square's edge at {edge:?}, that time's at {expected:.1}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Seeks exactly to `target` while paused and waits until mpv shows it.
fn seek_exact(engine: &Engine, app: &mut App, target: f64) -> Duration {
    let start = Instant::now();
    engine
        .command("seek", &[&target.to_string(), "absolute+exact"])
        .expect("seek");
    let deadline = start + Duration::from_secs(60);
    let mut settled = 0;
    while settled < 10 {
        assert!(Instant::now() < deadline, "the seek to {target} ends");
        pump(app, engine, 30);
        let near = engine
            .get_double("time-pos")
            .is_some_and(|time| (time - target).abs() < 0.1);
        let seeking = engine.get_text("seeking").as_deref() != Some("no");
        settled = if near && !seeking { settled + 1 } else { 0 };
    }
    start.elapsed()
}

/// The square's left edge in the frame that shows and in the `steps`
/// output frames after it (paused: one frame step each).
fn edges(engine: &Engine, app: &mut App, steps: usize) -> Vec<i64> {
    let mut found = Vec::new();
    for step in 0..=steps {
        if step > 0 {
            let before = engine.get_double("time-pos").unwrap_or(f64::NAN);
            engine.command("frame-step", &[]).expect("frame-step");
            let deadline = Instant::now() + Duration::from_secs(15);
            while engine
                .get_double("time-pos")
                .is_none_or(|time| (time - before).abs() < 1e-6)
            {
                assert!(Instant::now() < deadline, "a frame step");
                pump(app, engine, 20);
            }
        }
        let image = engine.screenshot_raw("video").expect("screenshot");
        let edge = square_edge(&image).and_then(|edge| i64::try_from(edge).ok());
        found.push(edge.expect("the square is in the frame"));
    }
    found
}

/// With the original first, the frames mpv plays through the filter before
/// a seek's target are the source's as well (a copy each: through the
/// engine a seek took seconds), and the engine takes over once playback
/// runs at the target and the original's second is over.
#[test]
fn after_a_seek_the_original_comes_until_playback_runs() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("sign");
    let (engine, mut app) = playing_with(
        &dir,
        &fixture("fixture-square-b.mkv"),
        SmoothingEngine::MvTools,
        1,
    );
    assert_eq!(labels(&engine), ["rvpsmooth"]);
    engine.set_pause(true).expect("pause");
    let took = seek_exact(&engine, &mut app, 4.2);
    eprintln!("the seek with the original before its target took {took:?}");
    // The picture is its time's: a frame of the source, so up to one
    // output frame (4 pixels) behind where an engine's frame would be.
    let time = engine.get_double("time-pos").expect("time");
    let at_target = edges(&engine, &mut app, 4);
    assert!(
        (f64::from(i32::try_from(at_target[0]).expect("a column")) - square_at(time)).abs() <= 9.0,
        "the picture at {time} is that time's: {at_target:?}, that time's at {:.1}",
        square_at(time)
    );
    // Paused at the target, the frames are the source's, each twice.
    assert!(
        at_target
            .windows(2)
            .all(|pair| [0, 8].contains(&(pair[1] - pair[0]).abs())),
        "the original's frames at the target: {at_target:?}"
    );
    // Playing on, the engine's frames come after the original's second:
    // the square moves 4 pixels a frame (it turns at 6.208 and 7.458 s).
    engine.set_pause(false).expect("play");
    let deadline = Instant::now() + Duration::from_secs(60);
    while engine.get_double("time-pos").unwrap_or(0.0) < 6.5 {
        assert!(Instant::now() < deadline, "the fixture plays on");
        pump(&mut app, &engine, 20);
    }
    engine.set_pause(true).expect("pause");
    pump(&mut app, &engine, 500);
    let later = edges(&engine, &mut app, 5);
    assert!(
        later
            .windows(2)
            .all(|pair| ((pair[1] - pair[0]).abs() - 4).abs() <= 1),
        "the engine's frames once playback runs: {later:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn toggles_leave_svp_alone_and_the_script_slot_takes_over() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("toggles");
    let (engine, mut app) = playing(&dir, &fixture("fixture-60s.mkv"), SmoothingEngine::MvTools);
    assert_eq!(labels(&engine), ["rvpsmooth"]);
    // The playback information says what runs.
    let running = format!("Smoothing: {}", app.smoothing_plan().text());
    assert!(running.starts_with("Smoothing: MVTools "), "{running}");
    assert_eq!(app.smoothing_info(), running);
    app.dispatch(&engine, Action::Smoothing(SmoothingCommand::Toggle));
    assert!(labels(&engine).is_empty());
    assert_eq!(app.smoothing_info(), "Smoothing: Off");
    // SVP attaches (a stand-in): smoothing stays off and leaves it alone.
    engine
        .command("vf", &["add", "@svp:lavfi=[null]"])
        .expect("vf add");
    let svp = engine.get_text("vf").expect("vf");
    pump(&mut app, &engine, 200);
    app.dispatch(&engine, Action::Smoothing(SmoothingCommand::Toggle));
    pump(&mut app, &engine, 200);
    assert_eq!(app.smoothing_plan(), Plan::Off("SVP is attached"));
    assert_eq!(app.smoothing_info(), "Smoothing: SVP");
    assert_eq!(engine.get_text("vf").as_deref(), Some(svp.as_str()));
    // SVP goes: smoothing comes back by itself.
    engine
        .command("vf", &["remove", "@svp"])
        .expect("vf remove");
    pump(&mut app, &engine, 300);
    assert_eq!(labels(&engine), ["rvpsmooth"]);
    // RVP's own script slot takes smoothing's place.
    let script = dir.join("same.vpy");
    std::fs::write(&script, "video_in.set_output()\n").expect("script");
    app.settings.vapoursynth.slots = vec![script.clone()];
    app.settings.vapoursynth.script = Some(script);
    app.dispatch(&engine, Action::ToggleVapourSynth);
    assert_eq!(labels(&engine), ["rvpvs"]);
    assert_eq!(
        app.smoothing_plan(),
        Plan::Off("RVP's VapourSynth script runs")
    );
    app.dispatch(&engine, Action::ToggleVapourSynth);
    assert_eq!(labels(&engine), ["rvpsmooth"]);
    assert!(app.model.playing(), "still playing");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Ticks the calibration to `state`; to "cancelled" by its window's Cancel
/// after two measurements.
fn calibrates_until(engine: &Engine, app: &mut App, state: &str) {
    let deadline = Instant::now() + Duration::from_secs(300);
    while app.calibration_status()["state"] != state {
        assert!(
            Instant::now() < deadline,
            "the calibration is not {state}: {}",
            app.calibration_status()
        );
        app.drain(engine, Instant::now());
        drop(app.calibration_tick(engine, Instant::now()));
        let status = app.calibration_status();
        if state == "cancelled" && status["done"].as_u64() >= Some(2) {
            app.cancel_calibration();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The calibration (`rvp_app::calibration`) where a VapourSynth runtime
/// with MVTools is: asked for while nothing plays, it measures MVTools'
/// presets on a generated picture (each at least at the smallest size), writes `calibration.json`, and the next
/// file starts at the first preset it says keeps the rate.
#[test]
fn the_calibration_measures_mvtools_and_the_plan_follows_it() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("calibration");
    let engine = Engine::new(&EngineOptions::headless()).expect("engine");
    let mut settings = Settings {
        reopen_last_file: false,
        remember_positions: false,
        ipc_server: String::new(),
        hwdec: "auto-safe".to_owned(),
        ..Settings::default()
    };
    settings.smoothing.enabled = true;
    settings.smoothing.engine = SmoothingEngine::MvTools;
    settings.smoothing.preset = Preset::Quality;
    "2x".clone_into(&mut settings.smoothing.target);
    settings.smoothing.original_first = 0;
    let mut app = App::new(settings, &dir).expect("app");
    app.prepare_svp(vsscript());
    app.start(&engine, &[]).expect("start");
    app.set_hardware("the test's machine".to_owned());
    assert_eq!(app.calibration_status()["state"], "waiting");
    app.calibrate_now(&engine);
    // Stopped after its first measurements: they are kept, on the disk too,
    // and Start goes on from there.
    calibrates_until(&engine, &mut app, "cancelled");
    let partial = rvp_app::calibration::load(&dir).expect("calibration.json");
    assert!(
        partial.points.len() >= 2 && !partial.settled(SmoothingEngine::MvTools),
        "{partial:?}"
    );
    app.calibrate_now(&engine);
    calibrates_until(&engine, &mut app, "measured");
    let calibration = rvp_app::calibration::load(&dir).expect("calibration.json");
    assert_eq!(
        calibration.points[..partial.points.len()],
        partial.points,
        "not measured again"
    );
    assert!(
        calibration.key.contains("the test's machine"),
        "{calibration:?}"
    );
    // RIFE may not run (the test VM has no GPU); MVTools has to.
    assert!(
        !calibration.failed.contains(&SmoothingEngine::MvTools),
        "{calibration:?}"
    );
    let measured: Vec<_> = calibration
        .points
        .iter()
        .filter(|point| {
            point.engine == SmoothingEngine::MvTools
                && (point.width, point.height) == rvp_app::calibration::SIZES[0]
        })
        .collect();
    assert_eq!(measured.len(), 3, "{calibration:?}");
    assert!(
        measured.iter().all(|point| point.fps > 1.0),
        "{calibration:?}"
    );
    let rows = app.calibration_status()["rows"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(!rows.is_empty(), "{}", app.calibration_status());
    // The next file starts at the first MVTools preset that keeps twice
    // its rate with room, by the calibration, or with Blend.
    app.open(&engine, &[fixture("fixture-square.mkv")], false)
        .expect("open");
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.model.double(PropertyId::TimePos).unwrap_or(0.0) < 0.3 {
        assert!(Instant::now() < deadline, "the fixture did not play");
        pump(&mut app, &engine, 50);
    }
    let width = u32::try_from(app.model.int(PropertyId::VideoWidth).unwrap_or(0)).unwrap_or(0);
    let height = u32::try_from(app.model.int(PropertyId::VideoHeight).unwrap_or(0)).unwrap_or(0);
    let fps = 2.0 * app.model.double(PropertyId::ContainerFps).unwrap_or(0.0);
    let fitting = calibration.fitting(width, height, fps);
    let expected = [Preset::Quality, Preset::Medium, Preset::Fast]
        .into_iter()
        .find(|preset| fitting.fits(SmoothingEngine::MvTools, *preset));
    match (app.smoothing_plan(), expected) {
        (Plan::Filter { engine, preset, .. }, Some(wanted)) => {
            assert_eq!((engine, preset), (SmoothingEngine::MvTools, wanted));
        }
        (Plan::Blend(_), None) => {}
        (plan, wanted) => panic!("plan {plan:?}, calibration {wanted:?}: {calibration:?}"),
    }
}

/// The square's edge in the frame that shows and the five after it, in a
/// picture `width` columns wide.
fn six_edges(engine: &Engine, app: &mut App, width: usize) -> Vec<i64> {
    let edge = |engine: &Engine| {
        let image = engine.screenshot_raw("video").expect("screenshot");
        assert_eq!(image.width, width, "the picture's width");
        edge_in(&image, width)
            .and_then(|edge| i64::try_from(edge).ok())
            .expect("the square is in the frame")
    };
    let mut found = vec![edge(engine)];
    for _ in 0..5 {
        step(engine, app);
        found.push(edge(engine));
    }
    found
}

/// A picture larger than the screen is made smaller before the engine gets
/// it, and the plan says so; the screen the window is on next has its own
/// size, and the page's check box leaves the picture as it is.
#[test]
fn a_picture_larger_than_the_screen_is_smoothed_at_its_size() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("fit");
    let file = fixture("fixture-square.mkv");
    let (engine, mut app) = playing_calibrated(&dir, &file, (160, 120), |_| {});
    assert_eq!(labels(&engine), ["rvpsmoothfit", "rvpsmooth"]);
    assert_eq!(
        app.smoothing_plan().text(),
        "MVTools Medium, 48.00 fps at 160x120"
    );
    engine.set_pause(true).expect("pause");
    seek_exact(&engine, &mut app, 0.5);
    // Half the size, half the way: 2 pixels a frame.
    let edges = six_edges(&engine, &mut app, 160);
    assert!(
        edges
            .windows(2)
            .all(|pair| ((pair[1] - pair[0]) - 2).abs() <= 1)
            && (edges[5] - edges[0] - 10).abs() <= 1,
        "the smaller square moves 2 pixels a frame: {edges:?}"
    );
    // The window goes to a screen that shows all of it.
    app.set_screen(&engine, on_screen((1920, 1080)));
    pump(&mut app, &engine, 300);
    assert_eq!(labels(&engine), ["rvpsmooth"]);
    assert_eq!(app.smoothing_plan().text(), "MVTools Medium, 48.00 fps");
    seek_exact(&engine, &mut app, 0.5);
    let edges = six_edges(&engine, &mut app, 320);
    assert!((edges[5] - edges[0] - 20).abs() <= 1, "{edges:?}");
    // And back, with the check box off.
    app.settings.smoothing.profile = Profile::FullSize;
    app.set_screen(&engine, on_screen((160, 120)));
    pump(&mut app, &engine, 300);
    assert_eq!(labels(&engine), ["rvpsmooth"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Turned or given another aspect ratio while it plays, a picture as large
/// as the screen no longer fits it: the plan is made again, and mpv gets a
/// filter and a script for the size that does (up to 1080p the full search).
#[test]
fn a_turned_or_stretched_picture_gets_its_new_size() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("turned");
    let file = fixture("fixture-square.mkv");
    let (engine, mut app) = playing_calibrated(&dir, &file, (1600, 1200), five_times);
    let script = dir
        .join("vapoursynth")
        .join(format!("rvp-smooth-{}.vpy", std::process::id()));
    // On its side 1600x1200 is 1200 pixels wide and 1600 high at most; at
    // 2.35:1 it is 2820 of the screen's pixels wide. mpv turns the picture
    // behind the filters (the headless output cannot).
    for (action, size, shown) in [
        (None, (1600, 1200), (1600, 1200)),
        (
            Some(Action::Rotate(Rotation::To(90))),
            (1200, 900),
            (900, 1200),
        ),
        (
            Some(Action::Rotate(Rotation::To(0))),
            (1600, 1200),
            (1600, 1200),
        ),
        (
            Some(Action::SetAspect(Aspect::R235x1)),
            (908, 680),
            (908, 680),
        ),
        (
            Some(Action::SetAspect(Aspect::Default)),
            (1600, 1200),
            (1600, 1200),
        ),
    ] {
        if let Some(action) = action {
            drop(app.dispatch(&engine, action));
        }
        let whole = size == (1600, 1200);
        let plan = format!("MVTools Medium, 48.00 fps at {}x{}", size.0, size.1);
        let chain: &[&str] = if whole {
            &["rvpresize", "rvpsmooth"]
        } else {
            &["rvpresize", "rvpsmoothfit", "rvpsmooth"]
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let text = std::fs::read_to_string(&script).expect("the script");
            let out = ["video-out-params/w", "video-out-params/h"].map(|side| engine.get_int(side));
            if app.smoothing_plan().text() == plan
                && labels(&engine) == chain
                && text.contains("clip = half_search(clip)") == whole
                && out == [Some(shown.0), Some(shown.1)]
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{action:?}: {} for {plan}, {out:?} by {:?}, {text}",
                app.smoothing_plan().text(),
                engine.get_text("vf")
            );
            pump(&mut app, &engine, 20);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Record Video of the last moment that played.
fn recorded(engine: &Engine, app: &mut App, output: &Path) -> rvp_engine::encode::EncodeJob {
    let start = engine.get_double("time-pos").expect("time");
    drop(app.start_video_record(output.to_path_buf()));
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.model.double(PropertyId::TimePos).unwrap_or(0.0) < start + 0.3 {
        assert!(Instant::now() < deadline, "the fixture plays on");
        pump(app, engine, 20);
    }
    let stop = Action::Record(RecordCommand::VideoToggle);
    match app.dispatch(engine, stop) {
        Some(UiRequest::Encode(job)) => job,
        other => panic!("a recording: {other:?}"),
    }
}

/// RVP's Resize makes the fixture larger than 1080p: 1600x1200.
fn five_times(settings: &mut Settings) {
    settings.picture.extend = ExtendMethod::None;
    settings.picture.resize = Resize {
        when: ResizeWhen::Always,
        target: ResizeTarget::Multiply,
        factor: 5.0,
        ..Resize::default()
    };
}

/// Record Video keeps the video's size, so it gets the engine that suits
/// that size, not the one of the smaller picture that plays: none where the
/// calibration promises none (RIFE at 2160p took a graphics card down).
#[test]
fn a_recording_is_smoothed_by_its_own_size() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let file = fixture("fixture-square.mkv");
    // Not calibrated: the smaller picture is smoothed, the recording's not.
    let dir = scratch("record-uncalibrated");
    let (engine, mut app) = playing_as(&dir, &file, |settings| {
        settings.smoothing.engine = SmoothingEngine::MvTools;
        five_times(settings);
    });
    assert_eq!(app.smoothing_plan().text(), "Blend (not calibrated yet)");
    app.set_screen(&engine, on_screen((1280, 720)));
    pump(&mut app, &engine, 300);
    assert_eq!(
        app.smoothing_plan().text(),
        "MVTools Quality, 48.00 fps at 960x720"
    );
    let chain = ["rvpresize", "rvpsmoothfit", "rvpsmooth"];
    assert_eq!(labels(&engine), chain);
    let job = recorded(&engine, &mut app, &dir.join("out.mkv"));
    assert!(job.vf.starts_with("@rvpresize:"), "{}", job.vf);
    assert!(!job.vf.contains("rvpsmooth"), "{}", job.vf);
    drop((engine, app));
    let _ = std::fs::remove_dir_all(&dir);

    // Calibrated for it: a script of its own, for the whole picture.
    let dir = scratch("record-calibrated");
    let (engine, mut app) = playing_calibrated(&dir, &file, (1280, 720), five_times);
    assert_eq!(labels(&engine), chain);
    let playing = |dir: &Path| {
        let name = format!("rvp-smooth-{}.vpy", std::process::id());
        std::fs::read_to_string(dir.join("vapoursynth").join(name)).expect("the script")
    };
    let before = playing(&dir);
    assert!(!before.contains("clip = half_search(clip)"), "{before}");
    let output = dir.join("out.mkv");
    let job = recorded(&engine, &mut app, &output);
    assert!(!job.vf.contains("rvpsmoothfit"), "{}", job.vf);
    let name = format!("rvp-record-{}.vpy", std::process::id());
    assert!(
        job.vf.contains("@rvpsmooth:vapoursynth=") && job.vf.contains(&name),
        "{}",
        job.vf
    );
    let script = std::fs::read_to_string(dir.join("vapoursynth").join(&name)).expect("its script");
    assert!(script.contains("clip = half_search(clip)"), "{script}");
    assert_eq!(playing(&dir), before, "the player's script stays");
    // And it records: the whole picture at twice the rate.
    drop((engine, app));
    rvp_engine::encode::encode(&job, Duration::from_secs(120)).expect("encode");
    let engine = Engine::new(&EngineOptions::headless()).expect("engine");
    engine.set_pause(true).expect("pause");
    engine
        .load(&output.to_string_lossy(), false)
        .expect("the recording");
    let deadline = Instant::now() + Duration::from_secs(20);
    // Until the first frame shows: a step asked for before it is that frame's
    // (the test VM's two processors, 2026-12-31).
    while engine.get_int("video-params/w").is_none()
        || engine.get_text("seeking").as_deref() != Some("no")
    {
        assert!(Instant::now() < deadline, "the recording opens");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(engine.get_int("video-params/w"), Some(1600));
    assert_eq!(engine.get_int("video-params/h"), Some(1200));
    for _ in 0..3 {
        let before = engine.get_double("time-pos").unwrap_or(0.0);
        engine.command("frame-step", &[]).expect("frame-step");
        while engine.get_double("time-pos").unwrap_or(0.0) <= before {
            assert!(Instant::now() < deadline, "a frame step");
            std::thread::sleep(Duration::from_millis(10));
        }
        let step = engine.get_double("time-pos").unwrap_or(0.0) - before;
        // Matroska keeps milliseconds.
        assert!((step - 1.0 / 48.0).abs() < 0.0021, "{step}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// mpv tells the source's rate after the filter was made for another: 50
/// frames a second for 60 need more of the source's frames kept than 24 do,
/// so the filter comes in anew, not its script alone.
#[test]
fn a_rate_known_late_gets_the_filter_it_needs() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("late-rate");
    let mut options = EngineOptions::headless();
    options
        .extra
        .push(("container-fps-override".to_owned(), "50".to_owned()));
    let engine = Engine::new(&options).expect("engine");
    let mut app = playing_in(&engine, &dir, &fixture("fixture-square.mkv"), |settings| {
        settings.smoothing.engine = SmoothingEngine::MvTools;
        "60".clone_into(&mut settings.smoothing.target);
    });
    let script = dir
        .join("vapoursynth")
        .join(format!("rvp-smooth-{}.vpy", std::process::id()));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(&script).unwrap_or_default();
        let chain = engine.get_text("vf").unwrap_or_default();
        if text.contains("fpsnum=50, fpsden=1") && chain.contains("buffered-frames=2") {
            break;
        }
        assert!(Instant::now() < deadline, "{chain}\n{text}");
        pump(&mut app, &engine, 20);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A filter put in anew while a file plays loses the frames the old one
/// held, up to a second of film: playback goes on from where it was.
#[test]
fn a_changed_filter_skips_no_film() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("skip");
    let file = fixture("fixture-square.mkv");
    let (engine, mut app) = playing_calibrated(&dir, &file, (1920, 1080), |_| {});
    pump(&mut app, &engine, 1500);
    for screen in [(160, 120), (1920, 1080)] {
        let before = engine.get_double("time-pos").expect("time");
        app.set_screen(&engine, on_screen(screen));
        let mut times = vec![before];
        let end = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < end {
            pump(&mut app, &engine, 5);
            times.extend(engine.get_double("time-pos"));
        }
        let jump = times
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .fold(0.0, f64::max);
        assert!(
            jump < 0.25,
            "on {screen:?} playback jumps {jump:.2} s from {before:.2}: {times:?}"
        );
    }
    assert!(app.model.playing(), "still playing");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Files no script of RVP's may get: mpv's deinterlacer gives a frame for
/// each field, and a script that counts frames showed interlaced video at
/// half its speed, and a song's cover is no film. Neither costs an engine.
#[test]
fn frames_a_script_cannot_take_go_without_it() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("unfit");
    let plans = [
        ("fixture-interlaced.mkv", Plan::Blend("interlaced video")),
        ("fixture-song.mp3", Plan::Off("no video")),
    ];
    let engine = Engine::new(&EngineOptions::headless()).expect("engine");
    for (name, plan) in plans {
        let mut app = playing_in(&engine, &dir, &fixture(name), |settings| {
            settings.smoothing.engine = SmoothingEngine::MvTools;
        });
        pump(&mut app, &engine, 700);
        assert_eq!(app.smoothing_plan(), plan, "{name}");
        let filters = labels(&engine);
        assert!(
            !filters.iter().any(|label| label == "rvpsmooth"),
            "{name}: {filters:?}"
        );
        // The engine is there for the next film.
        let mut app = playing_in(&engine, &dir, &fixture("fixture-square.mkv"), |settings| {
            settings.smoothing.engine = SmoothingEngine::MvTools;
        });
        pump(&mut app, &engine, 300);
        assert!(app.smoothing_plan().counts_frames(), "after {name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Above 1080p, on the app's own path: RVP's Resize makes the picture
/// large, the plan names the size, the script searches on the half-size
/// copy, and a cut still holds the scene's last frame.
#[test]
fn a_large_picture_keeps_its_cuts() {
    if vsscript().is_none() {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    }
    let dir = scratch("large");
    let file = fixture("fixture-pan.mkv");
    let (engine, mut app) = playing_calibrated(&dir, &file, (3840, 2160), five_times);
    assert_eq!(labels(&engine), ["rvpresize", "rvpsmooth"]);
    assert_eq!(
        app.smoothing_plan().text(),
        "MVTools Medium, 48.00 fps at 1600x1200"
    );
    let text = std::fs::read_to_string(
        dir.join("vapoursynth")
            .join(format!("rvp-smooth-{}.vpy", std::process::id())),
    )
    .expect("the script");
    assert!(text.contains("clip = half_search(clip)"), "{text}");
    engine.set_pause(true).expect("pause");
    // Source frame 143, the frame after it, and frame 144.
    seek_exact(&engine, &mut app, 5.9584);
    let row = |engine: &Engine| {
        let image = engine.screenshot_raw("video").expect("screenshot");
        (0..image.width)
            .step_by(8)
            .filter_map(|x| image.rgb(x, 600))
            .map(|pixel| i32::from(pixel[1]))
            .collect::<Vec<_>>()
    };
    let apart = |a: &[i32], b: &[i32]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| (a - b).abs())
            .max()
            .unwrap_or(0)
    };
    let last = row(&engine);
    step(&engine, &mut app);
    let held = row(&engine);
    step(&engine, &mut app);
    let next = row(&engine);
    assert!(apart(&last, &held) <= 4, "held at the cut");
    assert!(apart(&last, &next) > 100, "the next scene");
    let _ = std::fs::remove_dir_all(&dir);
}

/// libmpv alone, playing `file` through `vf` in front of `text` as the
/// script of `work`.
fn through(dir: &Path, file: &str, before: &str, work: &Work, text: &str) -> Engine {
    let path = dir.join("test.vpy");
    std::fs::write(&path, text).expect("script");
    let engine = Engine::new(&EngineOptions::headless()).expect("engine");
    engine
        .command(
            "vf",
            &[
                "set",
                &format!("{before}{}", filter_entry(work, None, &path)),
            ],
        )
        .expect("vf");
    engine.load(file, false).expect("load");
    engine
}

/// Waits until mpv shows `time` or a later one: with Vulkan on the
/// processor RIFE takes up to a minute for its shaders and first frames.
fn reaches(engine: &Engine, time: f64) {
    let deadline = Instant::now() + Duration::from_mins(3);
    while engine.get_double("time-pos").unwrap_or(-1.0) < time {
        assert!(Instant::now() < deadline, "playback reaches {time}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// [`seek_exact`] without the app. A frame step asked for before the seek
/// ended goes to the seek's own frame, and the time never moves.
fn seek_alone(engine: &Engine, target: f64) {
    engine
        .command("seek", &[&target.to_string(), "absolute+exact"])
        .expect("seek");
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut settled = 0;
    while settled < 10 {
        assert!(Instant::now() < deadline, "the seek to {target} ends");
        std::thread::sleep(Duration::from_millis(30));
        let near = engine
            .get_double("time-pos")
            .is_some_and(|time| (time - target).abs() < 0.1);
        let seeking = engine.get_text("seeking").as_deref() != Some("no");
        settled = if near && !seeking { settled + 1 } else { 0 };
    }
}

/// The motion looked for on the half-size copy moves the full picture, in 8
/// and in 10 bits: the square halfway between the source's frames. With the
/// fallback taken out, so that it cannot stand in; and an MVTools that keeps
/// other numbers in its header gets the full search.
#[test]
fn the_half_size_search_moves_the_full_picture() {
    let Some(runtime) = vsscript() else {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    };
    let dir = scratch("half");
    let plugin = mvtools_file(&runtime);
    let files = Files {
        mvtools: plugin.as_deref(),
        ..Files::default()
    };
    let file = fixture("fixture-square.mkv");
    for (preset, format, fallback) in [
        (Preset::Fast, "yuv420p", false),
        (Preset::Medium, "yuv420p", false),
        (Preset::Fast, "yuv420p10le", false),
        (Preset::Medium, "yuv420p10le", false),
        (Preset::Medium, "yuv420p10le", true),
    ] {
        let work = Work {
            engine: SmoothingEngine::MvTools,
            preset,
            source: (24, 1),
            rate: (48, 1),
            width: 1600,
            height: 1200,
        };
        let parts = Parts {
            scene: Some(0.1),
            ..Parts::default()
        };
        let text = script(&work, &files, &parts);
        let text = if fallback {
            text.replacen("props['MVTools_MVAnalysisData']", "props['Gone']", 1)
        } else {
            text.replacen("    clip = full_search(clip)\n", "    raise\n", 1)
        };
        let engine = through(
            &dir,
            &file,
            &format!("lavfi=[scale=1600:1200,format={format}],"),
            &work,
            &text,
        );
        reaches(&engine, 0.2);
        engine.set_pause(true).expect("pause");
        seek_alone(&engine, 0.5);
        let mut edges = Vec::new();
        let mut times = Vec::new();
        for _ in 0..6 {
            let time = engine.get_double("time-pos").expect("time");
            let image = engine.screenshot_raw("video").expect("screenshot");
            assert_eq!((image.width, image.height), (1600, 1200));
            let edge = edge_in(&image, 1600).and_then(|edge| i64::try_from(edge).ok());
            edges.push(edge.expect("the square is in the frame"));
            times.push(time);
            engine.command("frame-step", &[]).expect("frame-step");
            let deadline = Instant::now() + Duration::from_secs(15);
            while engine
                .get_double("time-pos")
                .is_none_or(|now| (now - time).abs() < 1e-6)
            {
                assert!(Instant::now() < deadline, "a frame step");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let what = format!("{preset:?}, {format}, fallback {fallback}: {edges:?} at {times:?}");
        assert!((times[5] - times[0] - 5.0 / 48.0).abs() < 0.002, "{what}");
        // 40 pixels a source frame, 20 a frame made. The full search puts
        // the edge within 3 pixels of halfway; the half-size one's coarser
        // vectors leave it up to 7 off in one made frame of 14 (measured
        // over this fixture, 2026-12-31). A repeated frame would be 20 off
        // and vectors of the wrong scale 10 or more.
        let most = if fallback { 3 } else { 8 };
        let mut steps: Vec<i64> = edges.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(
            steps.iter().all(|moved| (moved - 20).abs() <= most),
            "{what}"
        );
        steps.sort_unstable();
        assert!((steps[2] - 20).abs() <= 1, "{what}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Frames marked as interlaced, of a height that does not divide by four
/// (a film made smaller for the screen has any even one): zimg refuses them
/// with that mark, and mpv played on without RIFE's script.
#[test]
fn rife_takes_interlaced_frames_of_any_height() {
    let Some(runtime) = vsscript() else {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    };
    let Some((plugin, model)) = rife_files(&runtime) else {
        eprintln!("skipped: the VapourSynth runtime has no RIFE");
        return;
    };
    let dir = scratch("interlaced");
    // The half-size search fills the sides up to its own multiples.
    let half = rvp_app::rife_half::make_ncnn(&model, &dir).expect("the half-size search's model");
    let files = Files {
        rife: Some((&plugin, &model)),
        rife_half: Some(&half),
        ..Files::default()
    };
    for engine in [SmoothingEngine::Rife, SmoothingEngine::RifeHalf] {
        let work = Work {
            engine,
            preset: Preset::Fast,
            source: (24, 1),
            rate: (48, 1),
            width: 160,
            height: 122,
        };
        let text = script(&work, &files, &Parts::default());
        for fields in ["prog", "tff"] {
            let before = format!("lavfi=[scale=160:122,format=yuv420p,setfield={fields}],");
            let mpv = through(&dir, &fixture("fixture-square.mkv"), &before, &work, &text);
            // The first frames wait for the GPU's shaders to be built.
            reaches(&mpv, 1.0);
            let fps = mpv.get_double("estimated-vf-fps").unwrap_or(0.0);
            let chain = mpv.get_text("vf").unwrap_or_default();
            let made = (fps - 48.0).abs() <= 2.0;
            if !made && (engine, fields) == (SmoothingEngine::Rife, "prog") {
                eprintln!("skipped: RIFE does not run on this machine ({fps} fps by {chain})");
                return;
            }
            assert!(made, "{engine:?}, {fields}: {fps} by {chain}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A vs-mlrt whose engine is a file a shell writes, and which shows each
/// frame as often as the rate needs.
#[cfg(unix)]
const VSMLRT: &str = r#"
import enum, os, subprocess, sys
import vapoursynth as vs

models_path = ''

class RIFEModel(enum.Enum):
    v4_6 = 46

class Backend:
    class TRT:
        def __init__(self, engine_folder, **rest):
            self.folder = engine_folder

def RIFE(clip, multi, model, backend, video_player):
    engine = os.path.join(backend.folder, 'engine' + os.path.basename(models_path))
    if not os.path.isfile(engine):
        os.makedirs(backend.folder, exist_ok=True)
        subprocess.run(['/bin/sh', '-c', 'echo built > "${1#*=}"', 'sh', f'--saveEngine={engine}'],
                       env={'CUDA_MODULE_LOADING': 'LAZY'}, check=True, stdout=sys.stderr)
    rate = clip.fps * multi
    more = vs.core.std.BlankClip(clip, length=1000000)
    more = vs.core.std.FrameEval(more, lambda n: clip[int(n / multi)] * (n + 1))
    return vs.core.std.AssumeFPS(more, fpsnum=rate.numerator, fpsden=rate.denominator)
"#;

/// RIFE (TensorRT)'s engine is built out of the script, which only asks for
/// it: `VapourSynth` evaluates one script at a time in a process, and a film
/// opened during a build stood still.
#[cfg(unix)]
#[test]
fn a_script_asks_for_tensorrts_engine_and_does_not_build_it() {
    let Some(plugins) = vsscript()
        .and_then(|runtime| Some(runtime.parent()?.join("vs-plugins")))
        .filter(|plugins| plugins.is_dir())
    else {
        eprintln!("skipped: no VapourSynth runtime of RVP's (set VSSCRIPT_PATH to run this test)");
        return;
    };
    let dir = scratch("trt-build");
    // Any plugin stands in for vstrt: the script loads one.
    let vstrt = dir.join(rvp_app::tensorrt::VSTRT);
    let stand_in = plugins.join("libmvtools.so");
    let text = |work: &Work, files: &Files<'_>, parts: &Parts<'_>| {
        script(work, files, parts).replace(
            &vstrt.display().to_string(),
            &stand_in.display().to_string(),
        )
    };
    std::fs::write(dir.join("vsmlrt.py"), VSMLRT).expect("vsmlrt.py");
    let path = dir.join("measure.vpy");
    let request = path.with_extension("json");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    for engine in [SmoothingEngine::RifeTrt, SmoothingEngine::RifeTrtHalf] {
        let half = engine == SmoothingEngine::RifeTrtHalf;
        let models = dir.join("models-half");
        let files = Files {
            tensorrt: Some((&dir, &dir)),
            tensorrt_half: half.then_some(models.as_path()),
            ..Files::default()
        };
        let work = Work {
            engine,
            preset: Preset::Fast,
            source: (24, 1),
            rate: (60, 1),
            width: 320,
            height: 180,
        };
        let built = dir
            .join("engines")
            .join(if half { "enginemodels-half" } else { "engine" });
        let probe = rvp_engine::calibrate::Probe {
            width: work.width,
            height: work.height,
            rate: work.source,
            vf: filter_entry(&work, None, &path),
            warm_up: Duration::from_millis(300),
            measure: Duration::from_millis(500),
            extra: Vec::new(),
        };
        // As a film plays: no engine, no filter, and no wait for a build.
        std::fs::write(&path, text(&work, &files, &Parts::default())).expect("script");
        let without = rvp_app::calibration::measure(&probe, &request, &cancel).expect("plays");
        assert!(without.filter_fps < 30.0, "{engine:?}: {without:?}");
        assert!(!built.exists(), "{engine:?}");
        // The calibration's script asks, and RVP builds.
        let parts = Parts {
            calibration: true,
            request: Some(&request),
            ..Parts::default()
        };
        std::fs::write(&path, text(&work, &files, &parts)).expect("script");
        let with = rvp_app::calibration::measure(&probe, &request, &cancel).expect("measures");
        assert!(with.filter_fps > 55.0, "{engine:?}: {with:?}");
        assert_eq!(std::fs::read(&built).expect("engine"), b"built\n");
        assert!(!request.exists());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The frames mpv keeps for a script hold all it reads, at rates far from
/// the source's and close to it: a script that asks for one let go fails,
/// and mpv plays on without it.
#[test]
fn the_queue_holds_what_a_script_reads() {
    let Some(runtime) = vsscript() else {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    };
    let dir = scratch("queue");
    let plugin = mvtools_file(&runtime);
    let files = Files {
        mvtools: plugin.as_deref(),
        ..Files::default()
    };
    for rate in [(25, 1), (28, 1), (30, 1), (60, 1), (144, 1)] {
        let work = Work {
            engine: SmoothingEngine::MvTools,
            preset: Preset::Medium,
            source: (24, 1),
            rate,
            width: 320,
            height: 240,
        };
        let parts = Parts {
            scene: Some(0.1),
            ..Parts::default()
        };
        let text = script(&work, &files, &parts);
        let engine = through(&dir, &fixture("fixture-square.mkv"), "", &work, &text);
        reaches(&engine, 4.0);
        let fps = engine.get_double("estimated-vf-fps").unwrap_or(0.0);
        #[allow(clippy::cast_precision_loss)] // a small rate
        let wanted = rate.0 as f64;
        assert!(
            (fps - wanted).abs() < 0.02 * wanted,
            "{wanted} frames a second with {:?}: {fps}",
            work.queue()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Half a second in which no frame gets finished (other programs took the
/// processors) passes unseen: the finished frames ahead last longer. With
/// the 16 asked for before, they did not.
#[test]
fn a_stall_shorter_than_the_reserve_drops_no_frames() {
    let Some(runtime) = vsscript() else {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    };
    let dir = scratch("stall");
    let plugin = mvtools_file(&runtime);
    let files = Files {
        mvtools: plugin.as_deref(),
        ..Files::default()
    };
    let work = Work {
        engine: SmoothingEngine::MvTools,
        preset: Preset::Fast,
        source: (10, 1),
        rate: (60, 1),
        width: 96,
        height: 72,
    };
    let stall = "import time\n\
                 ready = clip\n\
                 def stall(n, f):\n    \
                 if n == 180:\n        \
                 time.sleep(0.5)\n    \
                 return f\n\
                 clip = core.std.ModifyFrame(ready, ready, stall)\n\
                 core.clear_cache()\n";
    let text = script(&work, &files, &Parts::default()).replacen("core.clear_cache()\n", stall, 1);
    let path = dir.join("test.vpy");
    std::fs::write(&path, text).expect("script");
    let entry = filter_entry(&work, None, &path);
    let before = entry.replace("concurrent-frames=45", "concurrent-frames=16");
    assert_ne!(entry, before);
    let dropped = [entry, before].map(|entry| {
        let engine = Engine::new(&EngineOptions::headless()).expect("engine");
        // Without sound mpv shows late frames late and drops none.
        engine.set_text("aid", "auto").expect("aid");
        engine.command("vf", &["set", &entry]).expect("vf");
        engine
            .load(&fixture("fixture-60s.mkv"), false)
            .expect("load");
        reaches(&engine, 2.5);
        let at = engine.get_int("frame-drop-count").unwrap_or(0);
        reaches(&engine, 4.5);
        engine.get_int("frame-drop-count").unwrap_or(0) - at
    });
    eprintln!("frames dropped over the stall: {dropped:?} (45 and 16 asked for)");
    assert!(dropped[0] <= 2, "{dropped:?}");
    assert!(dropped[1] >= 5, "the stall is one: {dropped:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The calibration's picture gives an engine a film's work: 10 bits, every
/// frame another, moved and grainy, and none taken for a cut (a cut's
/// frames are repeated, which costs nothing).
#[test]
fn the_calibrations_picture_moves_without_a_cut() {
    let Some(runtime) = vsscript() else {
        eprintln!("skipped: no VapourSynth runtime (set VSSCRIPT_PATH to run this test)");
        return;
    };
    let dir = scratch("moving");
    let plugin = mvtools_file(&runtime);
    let files = Files {
        mvtools: plugin.as_deref(),
        ..Files::default()
    };
    for (width, height) in [(854, 480), (2560, 1440)] {
        let work = Work {
            engine: SmoothingEngine::MvTools,
            preset: Preset::Fast,
            source: rvp_app::calibration::SOURCE_RATE,
            rate: rvp_app::calibration::RATE,
            width,
            height,
        };
        let parts = Parts {
            scene: Some(0.1),
            calibration: true,
            ..Parts::default()
        };
        let source = rvp_engine::calibrate::source(&rvp_engine::calibrate::Probe {
            width,
            height,
            rate: work.source,
            vf: String::new(),
            warm_up: Duration::ZERO,
            measure: Duration::ZERO,
            extra: Vec::new(),
        });
        let engine = through(&dir, &source, "", &work, &script(&work, &files, &parts));
        reaches(&engine, 0.3);
        engine.set_pause(true).expect("pause");
        std::thread::sleep(Duration::from_millis(300));
        let format = engine.get_text("video-out-params/pixelformat");
        assert_eq!(format.as_deref(), Some("yuv420p10"), "{width}x{height}");
        let row = |engine: &Engine, y: usize| {
            let image = engine.screenshot_raw("video").expect("screenshot");
            (0..image.width)
                .filter_map(|x| image.rgb(x, y))
                .map(|pixel| i32::from(pixel[1]))
                .collect::<Vec<_>>()
        };
        let mean = |values: &mut dyn Iterator<Item = i32>| {
            let (sum, count) = values.fold((0, 0), |(sum, count), value| (sum + value, count + 1));
            f64::from(sum) / f64::from(count.max(1))
        };
        // Two and a half frames made of each of the picture's: ten show
        // four of them and the ones between.
        let y = usize::try_from(height / 2).expect("a row");
        let mut last = row(&engine, y);
        let grain = mean(&mut last.windows(2).map(|pair| (pair[0] - pair[1]).abs()));
        assert!(grain > 1.0, "{width}x{height}: grain and texture: {grain}");
        for index in 0..10 {
            let time = engine.get_double("time-pos").expect("time");
            engine.command("frame-step", &[]).expect("frame-step");
            let deadline = Instant::now() + Duration::from_secs(20);
            while engine
                .get_double("time-pos")
                .is_none_or(|now| (now - time).abs() < 1e-6)
            {
                assert!(Instant::now() < deadline, "a frame step");
                std::thread::sleep(Duration::from_millis(10));
            }
            let next = row(&engine, y);
            let moved = mean(&mut last.iter().zip(&next).map(|(a, b)| (a - b).abs()));
            assert!(
                moved > 0.5,
                "{width}x{height}: frame {index} is another: {moved}"
            );
            last = next;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
