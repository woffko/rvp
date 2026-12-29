//! Calls of the window's thread while mpv's core is busy and looks at
//! nothing (it loads a smoothing script after each start and seek): what is
//! posted returns at once, in order and with its errors (`crate::queue`).
//! The core is held on purpose by FFmpeg's `realtime` filter, which sleeps
//! in the core's thread before each frame.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rvp_engine::{
    Changes, Engine, EngineEvent, EngineOptions, PlayerModel, PropertyId, Seek, Value,
};

/// 96x72 at 10 fps, 60 s long.
const LONG: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-60s.mkv"
);
const SHORT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-3s.mkv"
);
/// How long the filter holds the core for each frame: a frame of 0.1 s at a
/// tenth of the speed.
const HOLD: Duration = Duration::from_secs(1);
const HOLDING: &str = "@hold:lavfi=[realtime=speed=0.1]";

struct Player {
    engine: Engine,
    model: PlayerModel,
    events: Vec<EngineEvent>,
    /// mpv woke RVP since the last drain.
    woken: Arc<AtomicBool>,
}

impl Player {
    fn playing(file: &str) -> Self {
        let mut engine = Engine::new(&EngineOptions::headless()).expect("libmpv starts");
        let woken = Arc::new(AtomicBool::new(true));
        let wake = Arc::clone(&woken);
        engine.set_wakeup_callback(move || wake.store(true, Ordering::SeqCst));
        let mut player = Self {
            engine,
            model: PlayerModel::new(),
            events: Vec::new(),
            woken,
        };
        player.engine.load(file, false).expect("loadfile");
        player.wait("playback", |model, events| {
            events.contains(&EngineEvent::PlaybackRestart)
                && model.double(PropertyId::TimePos).is_some()
        });
        player
    }

    /// As the shell does: only when mpv woke it.
    fn drain(&mut self) -> Changes {
        if self.woken.swap(false, Ordering::SeqCst) {
            return self.engine.drain(&mut self.model, &mut self.events);
        }
        std::thread::sleep(Duration::from_millis(1));
        Changes::default()
    }

    fn wait(&mut self, what: &str, done: impl Fn(&PlayerModel, &[EngineEvent]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(&self.model, &self.events) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {:?}",
                self.events
            );
            self.drain();
        }
    }

    /// A seek as the player makes it.
    fn seek(&mut self, target: Seek) {
        self.engine
            .seek_known(&mut self.model, target, true)
            .expect("seek");
    }

    fn time(&self) -> f64 {
        self.model.double(PropertyId::TimePos).unwrap_or(-1.0)
    }

    /// Until no move is under way: what the model has then is mpv's word.
    fn wait_for_moves(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.engine.seek_waits() {
            assert!(Instant::now() < deadline, "a move is still under way");
            let changes = self.drain();
            assert!(self.engine.seek_waits() || changes.contains(PropertyId::TimePos));
        }
    }

    fn wait_for_time(&mut self, seconds: f64) {
        self.wait(&format!("{seconds} s"), |model, _| {
            (model.double(PropertyId::TimePos).unwrap_or(-1.0) - seconds).abs() < 0.25
        });
    }

    /// Puts the filter that holds the core in.
    fn hold(&self) {
        self.engine
            .command("vf", &["add", HOLDING])
            .expect("FFmpeg's realtime filter");
    }

    fn release(&self) {
        self.engine
            .command("vf", &["remove", "@hold"])
            .expect("the filter goes");
    }

    /// How long a call that waits for the core takes, right after another:
    /// the core has just gone to sleep again.
    fn held_for(&self) -> Duration {
        for _ in 0..10 {
            drop(self.engine.get_flag_now());
            std::thread::sleep(HOLD / 10);
            let asked = Instant::now();
            drop(self.engine.get_flag_now());
            let held = asked.elapsed();
            if held > HOLD / 2 {
                return held;
            }
        }
        panic!("the core is not held");
    }

    /// `calls`, begun while the core is held, and proof that it still was
    /// when they returned: the call after them had to wait.
    fn while_held(&mut self, calls: impl FnOnce(&Engine, &mut PlayerModel)) {
        self.held_for();
        std::thread::sleep(HOLD / 10);
        let started = Instant::now();
        calls(&self.engine, &mut self.model);
        let took = started.elapsed();
        let asked = Instant::now();
        drop(self.engine.get_flag_now());
        let held = asked.elapsed();
        println!("the calls took {took:?}, the one after them {held:?}");
        assert!(held > HOLD / 4, "the core was free: {held:?}");
        assert!(took < HOLD / 4, "the calls waited for mpv: {took:?}");
    }
}

/// A read that waits for the core.
trait Now {
    fn get_flag_now(&self) -> Option<String>;
}

impl Now for Engine {
    fn get_flag_now(&self) -> Option<String> {
        self.get_text("pause")
    }
}

#[test]
fn a_players_calls_return_while_the_core_is_busy() {
    let mut player = Player::playing(LONG);
    player.hold();
    player.while_held(|engine, model| {
        for (target, exact) in [
            (Seek::Absolute(20.0), true),
            (Seek::Relative(5.0), false),
            (Seek::Fraction(0.5), true),
            (Seek::Relative(5.0), true),
        ] {
            engine.seek_known(model, target, exact).expect("seek");
        }
        engine.seek_here().expect("seek");
        engine.step_subtitle(1).expect("a subtitle line");
        engine.step_chapter(1).expect("a chapter");
        engine.seek_chapter(0).expect("a chapter");
        engine.step_keyframe(0.05).expect("a keyframe");
        engine.step_frame(false).expect("a frame");
        engine.step_frame(true).expect("a frame");
        engine
            .post_known(model, PropertyId::SubVisibility, Value::Flag(false))
            .expect("subtitles");
        engine.set_pause(true).expect("pause");
        engine.set_pause(false).expect("pause");
        engine.set_volume(40.0).expect("volume");
        engine.set_mute(true).expect("mute");
    });
}

#[test]
fn seeks_and_pauses_keep_their_order() {
    let mut player = Player::playing(LONG);
    player.hold();
    player.while_held(|engine, model| {
        // A held key: its steps add up, to the place asked for before them.
        engine
            .seek_known(model, Seek::Absolute(20.0), true)
            .expect("seek");
        for _ in 0..4 {
            engine
                .seek_known(model, Seek::Relative(5.0), true)
                .expect("seek");
        }
        engine.set_pause(false).expect("pause");
        engine.set_pause(true).expect("pause");
    });
    // The model is there already, and stays there until mpv is.
    assert_eq!(player.model.double(PropertyId::TimePos), Some(40.0));
    player.release();
    while player.engine.seek_waits() {
        player.drain();
        assert!((player.time() - 40.0).abs() < 0.25, "{}", player.time());
    }
    player.wait_for_time(40.0);
    player.wait("the pause", |model, _| {
        model.flag(PropertyId::Pause) == Some(true)
    });

    // Steps behind a fraction, which mpv leaves out as they are.
    for _ in 0..5 {
        player.seek(Seek::Fraction(0.5));
        player.seek(Seek::Relative(-7.0));
        player.seek(Seek::Relative(-3.0));
        assert!((player.time() - 20.0).abs() < 0.1, "{}", player.time());
        player.wait_for_moves();
        player.wait_for_time(20.0);
        player.seek(Seek::Absolute(5.0));
        player.wait_for_moves();
        player.wait_for_time(5.0);
    }
}

/// A step whose target only mpv knows, and one that moves nothing: both are
/// over in the end, and only then the place is known again.
#[test]
fn a_step_only_mpv_can_count_ends() {
    let mut player = Player::playing(LONG);
    player.engine.set_pause(true).expect("pause");
    player.seek(Seek::Absolute(20.0));
    assert!(player.engine.place_known(), "the model has it");
    player.wait_for_moves();
    // The file has no subtitles, and it is paused.
    for _ in 0..3 {
        player.engine.step_subtitle(1).expect("posted");
        assert!(player.engine.seek_waits() && !player.engine.place_known());
        player.wait_for_moves();
        assert!(player.engine.place_known());
        assert!((player.time() - 20.0).abs() < 0.25, "{}", player.time());
    }
    // Right behind a seek, which mpv may still be at.
    player.seek(Seek::Absolute(30.0));
    player.engine.step_subtitle(1).expect("posted");
    player.wait_for_moves();
    assert!((player.time() - 30.0).abs() < 0.25, "{}", player.time());
    while player.engine.seeking() {
        player.drain();
    }
    player.engine.step_frame(false).expect("posted");
    player.wait_for_moves();
    player.wait("the frame before", |model, _| {
        model
            .double(PropertyId::TimePos)
            .is_some_and(|time| time < 29.95)
    });
}

#[test]
fn a_call_that_waits_comes_behind_what_was_posted() {
    let mut player = Player::playing(LONG);
    player.hold();
    player.held_for();
    player.engine.set_volume(31.0).expect("volume");
    assert_eq!(player.engine.get_double("volume"), Some(31.0));
    player.engine.set_pause(true).expect("pause");
    player.engine.set_flag("pause", false).expect("pause");
    assert_eq!(player.engine.get_text("pause").as_deref(), Some("no"));

    // A file change behind a seek: the seek is the old file's.
    player.events.clear();
    player.engine.seek(Seek::Absolute(50.0)).expect("seek");
    player.engine.load(SHORT, false).expect("load");
    player.wait("the short file", |model, events| {
        events.contains(&EngineEvent::PlaybackRestart)
            && model
                .loaded_path()
                .is_some_and(|path| path.ends_with("fixture-3s.mkv"))
            && model
                .double(PropertyId::TimePos)
                .is_some_and(|time| time < 1.0)
    });
    assert!(
        !player
            .events
            .iter()
            .any(|event| matches!(event, EngineEvent::Refused { .. })),
        "{:?}",
        player.events
    );
}

#[test]
fn what_mpv_refuses_is_reported() {
    let mut player = Player::playing(LONG);
    player.engine.post("no-such-command", &[]).unwrap_or(());
    player
        .engine
        .post_text("no-such-property", "1")
        .expect("post");
    player.wait("the refusal", |_, events| {
        events.iter().any(|event| {
            matches!(event, EngineEvent::Refused { request, seek: false, .. }
                if request == "no-such-property")
        })
    });

    // The file ends before RVP hears of it: mpv refuses the seek.
    player.engine.stop().expect("stop");
    player.engine.seek(Seek::Absolute(5.0)).unwrap_or(());
    player
        .engine
        .command("no-such-command", &[])
        .expect_err("waits");
    // With no file open the refusal comes back at once.
    player.wait("the end", |model, _| model.loaded_path().is_none());
    player
        .engine
        .seek(Seek::Absolute(5.0))
        .expect_err("nothing is open");
}

#[test]
fn a_known_value_stays_until_mpv_has_it() {
    let mut player = Player::playing(LONG);
    player.hold();
    player.held_for();
    for step in 1..=5 {
        let volume = player.model.double(PropertyId::Volume).expect("volume");
        player
            .engine
            .post_known(
                &mut player.model,
                PropertyId::Volume,
                rvp_engine::Value::Double(volume - 10.0),
            )
            .expect("volume");
        player.engine.drain(&mut player.model, &mut player.events);
        assert_eq!(
            player.model.double(PropertyId::Volume),
            Some(100.0 - 10.0 * f64::from(step))
        );
    }
    assert_eq!(player.engine.get_double("volume"), Some(50.0));
    // Refused, the model has mpv's again.
    player
        .engine
        .post_known(
            &mut player.model,
            PropertyId::Volume,
            rvp_engine::Value::Double(5000.0),
        )
        .expect("posted");
    player.release();
    player.wait("mpv's volume", |model, _| {
        model.double(PropertyId::Volume) == Some(50.0)
    });
}

/// A file's first values come with it: its handling needs no call that
/// waits, though mpv loads the filters right then.
#[test]
fn a_file_is_reported_with_its_first_values() {
    let player = Player::playing(LONG);
    let model = &player.model;
    assert!(
        model
            .first_value("path")
            .is_some_and(|path| path.ends_with("fixture-60s.mkv"))
    );
    assert_eq!(
        model.first_value("current-tracks/audio/codec"),
        Some("opus")
    );
    assert_eq!(
        model.first_value("current-tracks/video/codec"),
        Some("h264")
    );
    assert!(
        model
            .first_value("duration")
            .and_then(|text| text.parse::<f64>().ok())
            .is_some_and(|seconds| (seconds - 60.0).abs() < 0.1)
    );
    assert_eq!(model.tracks(), player.engine.tracks());
    assert_eq!(model.tracks().len(), 2);
    assert_eq!(model.chapters(), player.engine.chapters());
}

/// The next file is asked for before RVP heard that the last one is open:
/// only the next one is reported.
#[test]
fn a_file_passed_over_is_not_reported() {
    let mut player = Player::playing(LONG);
    player.events.clear();
    player.engine.load(LONG, false).expect("load");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !player
        .engine
        .get_text("path")
        .is_some_and(|path| path.ends_with("60s.mkv"))
        || player.engine.get_text("duration").is_none()
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    player.engine.load(SHORT, false).expect("load");
    player.wait("the short file", |model, _| {
        model
            .loaded_path()
            .is_some_and(|path| path.ends_with("fixture-3s.mkv"))
    });
    let loaded: Vec<&EngineEvent> = player
        .events
        .iter()
        .filter(|event| matches!(event, EngineEvent::FileLoaded { .. }))
        .collect();
    assert_eq!(loaded.len(), 1, "{:?}", player.events);
}

/// A capture asks mpv from a thread of its own: while that waits for the
/// core, the window's thread goes on.
#[test]
fn a_waiting_thread_holds_up_nobody_else() {
    let mut player = Player::playing(LONG);
    player.hold();
    player.held_for();
    player.engine.set_volume(30.0).expect("volume");
    let engine = &player.engine;
    std::thread::scope(|scope| {
        let capture = scope.spawn(|| engine.get_double("volume"));
        std::thread::sleep(HOLD / 10);
        let mut longest = Duration::ZERO;
        while !capture.is_finished() {
            let asked = Instant::now();
            engine.drain(&mut player.model, &mut player.events);
            engine.set_mute(true).expect("mute");
            engine.set_mute(false).expect("mute");
            longest = longest.max(asked.elapsed());
            // Long enough that the thread finds everything answered.
            std::thread::sleep(HOLD * 3 / 2);
        }
        assert_eq!(capture.join().expect("the thread"), Some(30.0));
        println!("the longest stop: {longest:?}");
        assert!(longest < HOLD / 4, "{longest:?}");
    });
}
