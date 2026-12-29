//! The window's thread while mpv's core is busy and looks at nothing, as
//! when it loads a smoothing script after a file's start and after each seek
//! (2026-12-29: a key press waited up to 234 ms, and a menu 2.7 s). FFmpeg's
//! `realtime` filter holds the core here: it sleeps in the core's thread
//! before each frame. RVP drains as the shell does: only once mpv has woken
//! it. Headless libmpv, no window, no sound.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rvp_app::media::MediaCommand;
use rvp_app::menu::Live;
use rvp_app::{Action, App, Repeat, SeekStep, Settings, Speed, UiRequest};
use rvp_engine::{Engine, EngineEvent, EngineOptions, PropertyId};

/// 96x72 at 10 fps, 60 s long.
const LONG: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-60s.mkv"
);
const CHAPTERS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-chapters.mkv"
);
const SUBTITLES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-chapters.srt"
);
const SHORT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-3s.mkv"
);
/// How long the filter holds the core for a frame: one of 0.1 s at a tenth
/// of the speed.
const HOLD: Duration = Duration::from_secs(1);

struct Player {
    engine: Engine,
    app: App,
    dir: PathBuf,
    /// mpv has events.
    woken: Arc<AtomicBool>,
    events: Vec<EngineEvent>,
    requests: Vec<UiRequest>,
    /// The longest call since [`Player::watched`] began, and what it was.
    longest: (Duration, String),
}

impl Player {
    /// RVP on a core that is held for each frame but the first ones after a
    /// start and a seek.
    fn new(name: &str, settings: Settings) -> Self {
        Self::with_options(
            name,
            settings,
            &[("vf", "@hold:lavfi=[realtime=speed=0.1]")],
        )
    }

    fn with_options(name: &str, settings: Settings, given: &[(&str, &str)]) -> Self {
        let dir = std::env::temp_dir().join(format!("rvp-held-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut options = EngineOptions::headless();
        let given = given.iter();
        options
            .extra
            .extend(given.map(|&(name, value)| (name.to_owned(), value.to_owned())));
        let mut engine = Engine::new(&options).expect("engine");
        let woken = Arc::new(AtomicBool::new(true));
        let wake = Arc::clone(&woken);
        engine.set_wakeup_callback(move || wake.store(true, Ordering::SeqCst));
        let mut app = App::new(settings, &dir).expect("app");
        app.start(&engine, &[]).expect("start");
        Self {
            engine,
            app,
            dir,
            woken,
            events: Vec::new(),
            requests: Vec::new(),
            longest: (Duration::ZERO, String::new()),
        }
    }

    fn timed<T>(&mut self, what: &str, call: impl FnOnce(&mut App, &Engine) -> T) -> T {
        let started = Instant::now();
        let result = call(&mut self.app, &self.engine);
        let took = started.elapsed();
        if took > self.longest.0 {
            self.longest = (took, what.to_owned());
        }
        result
    }

    fn drain(&mut self) {
        if self.woken.swap(false, Ordering::SeqCst) {
            let drained = self.timed("drain", |app, engine| app.drain(engine, Instant::now()));
            self.events.extend(drained.events);
            self.requests.extend(drained.requests);
        }
    }

    fn go_on_for(&mut self, time: Duration) {
        let until = Instant::now() + time;
        while Instant::now() < until {
            // The shell's timer.
            self.engine.look_again(Instant::now());
            self.drain();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn open(&mut self, file: &Path) {
        let file = file.to_string_lossy().into_owned();
        self.app.open(&self.engine, &[file], false).expect("open");
        self.until("playback", |app| {
            app.model.loaded_path().is_some()
                && app.model.double(PropertyId::Volume).is_some()
                && app
                    .model
                    .double(PropertyId::TimePos)
                    .is_some_and(|t| t > 0.0)
        });
    }

    fn act(&mut self, name: &str) {
        let action = Action::from_name(name).expect(name);
        self.timed(name, |app, engine| app.dispatch(engine, action));
    }

    fn time(&self) -> f64 {
        self.app.model.double(PropertyId::TimePos).unwrap_or(-1.0)
    }

    /// mpv has done all it was asked for, and says where it is.
    fn settled(&self) -> bool {
        !self.engine.seek_waits() && self.app.model.flag(PropertyId::Seeking) == Some(false)
    }

    /// Until playback is at `seconds` and mpv says so.
    fn arrive(&mut self, seconds: f64) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !self.settled() || (self.time() - seconds).abs() > 0.25 {
            assert!(
                Instant::now() < deadline,
                "at {} s, not at {seconds} s",
                self.time()
            );
            self.go_on_for(Duration::from_millis(1));
        }
    }

    /// Pauses, from where nothing moves any more on its own.
    fn pause(&mut self) {
        self.app.media_command(&self.engine, MediaCommand::Pause);
        self.until("the pause", |app| {
            app.model.flag(PropertyId::Pause) == Some(true)
                && app.model.flag(PropertyId::Seeking) == Some(false)
        });
    }

    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        self.drain();
        while !done(&self.app) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {:?}",
                self.app.model
            );
            std::thread::sleep(Duration::from_millis(1));
            self.drain();
        }
    }

    /// The core really is held: a read that waits for it takes most of a
    /// frame's sleep, at the latest at the next frame.
    fn assert_held(&self) {
        let held = (0..10).any(|_| {
            drop(self.engine.get_text("pause"));
            std::thread::sleep(HOLD / 10);
            let asked = Instant::now();
            drop(self.engine.get_text("pause"));
            asked.elapsed() > HOLD / 2
        });
        assert!(held, "the core is not held");
    }

    fn assert_free(&self) {
        println!("the longest call: {:?}", self.longest);
        assert!(
            self.longest.0 < HOLD / 4,
            "the window's thread stood still: {:?}",
            self.longest
        );
    }

    fn end(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn settings() -> Settings {
    Settings {
        reopen_last_file: false,
        remember_positions: false,
        ..Settings::default()
    }
}

/// A file starts, menus are made and keys pressed all the while: nothing
/// waits for the core.
#[test]
fn a_start_and_the_keys_after_it_do_not_wait_for_a_busy_core() {
    let mut player = Player::new("start", settings());
    let engine = &player.engine;
    player
        .app
        .open(engine, &[CHAPTERS.to_owned()], false)
        .expect("open");
    let mut keys = 0;
    let until = Instant::now() + HOLD * 5;
    let mut next = Instant::now();
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
        player.drain();
        if player.app.model.media_loaded() && Instant::now() >= next {
            // Not in step with the frames.
            next = Instant::now() + HOLD * 23 / 100;
            keys += 1;
            player.timed("the menu", |app, _| Live::of(&app.model));
            player.timed("a key", |app, engine| {
                app.dispatch(engine, Action::SeekForward(SeekStep::Short))
            });
            player.timed("the wheel", |app, engine| {
                app.dispatch(engine, Action::VolumeDown)
            });
        }
    }
    assert!(keys > 10, "{keys} keys");
    let live = Live::of(&player.app.model);
    assert_eq!(live.tracks, player.engine.tracks());
    assert_eq!(live.chapters, player.engine.chapters());
    assert!(!live.chapters.is_empty() && live.tracks.len() >= 2);
    player.assert_held();
    player.assert_free();
    player.end();
}

/// A held key while the core is busy: the steps add up, of a seek and of the
/// volume, as they do when mpv answers at once.
#[test]
fn the_steps_of_a_held_key_add_up_while_the_core_is_busy() {
    let mut player = Player::new("steps", settings());
    player.open(LONG.as_ref());
    let volume = player.app.model.double(PropertyId::Volume).expect("volume");
    player.assert_held();
    player.longest = (Duration::ZERO, String::new());
    player.timed("a seek", |app, engine| {
        app.seek_to_fraction(engine, 1.0 / 3.0);
    });
    for _ in 0..3 {
        player.timed("a key", |app, engine| {
            app.dispatch(engine, Action::SeekForward(SeekStep::Short))
        });
        player.timed("the wheel", |app, engine| {
            app.dispatch(engine, Action::VolumeDown)
        });
        player.drain();
    }
    player.timed("a key", |app, engine| {
        app.dispatch(engine, Action::PlayPause)
    });
    player.assert_free();
    let step = player.app.settings.seek_seconds(SeekStep::Short);
    let there = 20.0 + 3.0 * step;
    // What the window, the control API and the desktop show has them.
    let shown = [
        player.app.control_position(),
        player.app.media_state().position,
    ];
    assert!(
        shown.iter().all(|time| (time - there).abs() < 0.5),
        "{shown:?}, not {there}"
    );
    player.until("the steps' sum", |app| {
        app.model.flag(PropertyId::Pause) == Some(true)
            && app
                .model
                .double(PropertyId::TimePos)
                .is_some_and(|time| (time - there).abs() < 0.5)
    });
    let now = player.app.model.double(PropertyId::Volume).expect("volume");
    // mpv keeps it in single precision.
    let mpv = player.engine.get_double("volume").expect("volume");
    assert!((mpv - now).abs() < 1e-4, "{mpv}, not {now}");
    let lower = rvp_app::volume::percent(volume) - rvp_app::volume::percent(now);
    let step = player.app.settings.volume_step;
    assert!((lower - 3.0 * step).abs() < 0.01, "{lower} for 3 x {step}");
    player.end();
}

/// Keys pressed when mpv has the file open and RVP has not handled its start
/// yet: they come after it, or the start (which plays, at the speed 1.0)
/// would undo them.
#[test]
fn keys_pressed_while_a_file_opens_follow_its_start() {
    let mut player = Player::new("early", settings());
    let engine = &player.engine;
    player
        .app
        .open(engine, &[LONG.to_owned()], false)
        .expect("open");
    // A call that waits behind a posted one takes mpv's events, and leaves
    // the file's start to the next drain.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !engine.opening() {
        assert!(Instant::now() < deadline, "the file does not open");
        std::thread::sleep(Duration::from_millis(5));
        engine.post_flag("mute", false).expect("post");
        drop(engine.get_text("mute"));
    }
    assert_eq!(player.app.model.loaded_path(), None);
    for action in [
        Action::Speed(Speed::Faster),
        Action::SeekForward(SeekStep::Short),
        Action::SeekForward(SeekStep::Short),
        Action::PlayPause,
    ] {
        player.app.dispatch(&player.engine, action);
    }
    let there = 2.0 * player.app.settings.seek_seconds(SeekStep::Short);
    player.until("the keys", |app| {
        app.model.flag(PropertyId::Pause) == Some(true)
            && app
                .model
                .double(PropertyId::TimePos)
                .is_some_and(|time| (time - there).abs() < 0.5)
    });
    let speed = player.app.model.double(PropertyId::Speed).expect("speed");
    assert!(speed > 1.0, "{speed}");
    player.end();
}

/// A film of the chapters' fixture under a name of its own, so that mpv finds
/// its subtitles only if they are wanted.
fn film(player: &Player, subtitles: bool) -> PathBuf {
    std::fs::create_dir_all(&player.dir).expect("the folder");
    let film = player.dir.join("film.mkv");
    std::fs::copy(CHAPTERS, &film).expect("the film");
    if subtitles {
        std::fs::copy(SUBTITLES, film.with_extension("srt")).expect("its subtitles");
    }
    film
}

/// mpv takes a step to a subtitle line that is not there and moves nothing:
/// what comes after it goes on, paused as well.
#[test]
fn a_step_that_moves_nothing_holds_up_no_other() {
    // As quick as two keys get, and once mpv has long answered the first.
    for gap in [Duration::ZERO, Duration::from_millis(400)] {
        let mut player = Player::with_options("no-line", settings(), &[]);
        let film = film(&player, false);
        player.open(&film);
        player.pause();
        player.act("jump-next-subtitle");
        player.go_on_for(gap);
        player.act("next-chapter");
        player.arrive(5.0);
        // A relative seek too.
        player.act("jump-next-subtitle");
        player.go_on_for(gap);
        player.act("seek-forward-short");
        player.arrive(10.0);
        player.end();

        // Behind the last line there is no other, and then back to its start.
        let mut player = Player::with_options("last-line", settings(), &[]);
        let film = self::film(&player, true);
        player.open(&film);
        player.pause();
        let last = player
            .app
            .model
            .double(PropertyId::Duration)
            .expect("length")
            - 0.4;
        player
            .app
            .jump_to_text(&player.engine, &format!("{last}"), false)
            .expect("a jump");
        player.arrive(last);
        player.act("jump-next-subtitle");
        player.go_on_for(gap);
        player.act("current-subtitle");
        player.arrive(16.0);
        player.end();
    }
}

/// Each end of a repeated file is handled once, though mpv answers the seek
/// back before it leaves the end.
#[test]
fn a_repeated_file_ends_once_each_time() {
    let mut settings = settings();
    settings.repeat = Repeat::Item;
    settings.playback.recycle_played = true;
    let mut player = Player::with_options("repeat", settings, &[]);
    // A copy: it is offered to the Recycle Bin.
    std::fs::create_dir_all(&player.dir).expect("the folder");
    let film = player.dir.join("short.mkv");
    std::fs::copy(SHORT, &film).expect("the film");
    player.open(&film);
    for round in 1..=3 {
        player.app.seek_to_fraction(&player.engine, 0.9);
        player.arrive(2.7);
        player.events.clear();
        player.requests.clear();
        player.app.media_command(&player.engine, MediaCommand::Play);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !player.events.contains(&EngineEvent::Seek) {
            assert!(Instant::now() < deadline, "round {round}: no repeat");
            std::thread::sleep(Duration::from_millis(1));
            player.drain();
        }
        // Paused at its start it does not come to its end again.
        player.pause();
        player.go_on_for(Duration::from_millis(300));
        let seeks = player
            .events
            .iter()
            .filter(|event| **event == EngineEvent::Seek);
        let asked = player
            .requests
            .iter()
            .filter(|request| matches!(request, UiRequest::ConfirmRecycle { .. }));
        assert_eq!((seeks.count(), asked.count()), (1, 1), "round {round}");
        assert!(player.time() < 1.5, "round {round}: {}", player.time());
    }
    player.end();
}

/// "Prevent backward navigation from point A": quick presses count from
/// where the ones before them lead, and stop at A.
#[test]
fn quick_steps_back_stop_at_point_a() {
    let mut settings = settings();
    settings.playback.ab.prevent_backward = true;
    let mut player = Player::new("point-a", settings);
    player.open(LONG.as_ref());
    for (at, act) in [(10, Some("ab-set-a")), (22, Some("ab-set-b")), (17, None)] {
        player
            .app
            .jump_to_text(&player.engine, &at.to_string(), false)
            .expect("a jump");
        player.arrive(f64::from(at));
        if let Some(act) = act {
            player.act(act);
        }
    }
    let a = player.app.session().point_a.expect("point A");
    player.assert_held();
    player.events.clear();
    let mut lowest = f64::MAX;
    for _ in 0..3 {
        player.act("seek-backward-short");
        player.go_on_for(Duration::from_millis(33));
        lowest = lowest.min(player.time());
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while !player.events.contains(&EngineEvent::PlaybackRestart) || player.engine.seek_waits() {
        assert!(Instant::now() < deadline, "{:?}", player.events);
        player.go_on_for(Duration::from_millis(5));
        lowest = lowest.min(player.time());
    }
    player.arrive(a);
    assert!(lowest > a - 0.25, "{lowest} is before A = {a}");
    player.end();
}

/// mpv asks the source again for each place it goes back to.
const NO_CACHE: [(&str, &str); 4] = [
    ("cache", "no"),
    ("demuxer-seekable-cache", "no"),
    ("demuxer-readahead-secs", "0"),
    ("stream-buffer-size", "4096"),
];

/// How a source gives the film.
#[derive(Clone, Copy)]
enum Source {
    /// From the place asked for, after a while.
    Late(Duration),
    /// From its start, whatever is asked for.
    Whole,
    /// Its first half and the index at its end; the rest never comes.
    Half,
}

/// Serves the long film on this computer; its address.
fn served(source: Source) -> String {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a port");
    let port = listener.local_addr().expect("its address").port();
    let film: Arc<[u8]> = std::fs::read(LONG).expect("the film").into();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let film = Arc::clone(&film);
            std::thread::spawn(move || {
                // mpv closes what it needs no more: that is no error.
                drop(serve(client, &film, source));
            });
        }
    });
    format!("http://127.0.0.1:{port}/film.mkv")
}

fn serve(mut client: TcpStream, film: &[u8], source: Source) -> std::io::Result<()> {
    let mut from = 0;
    for line in BufReader::new(client.try_clone()?).lines() {
        let line = line?.to_ascii_lowercase();
        if let Some(range) = line.strip_prefix("range: bytes=") {
            from = range
                .split('-')
                .next()
                .and_then(|from| from.parse().ok())
                .unwrap_or(0);
        }
        if line.is_empty() {
            break;
        }
    }
    if let Source::Late(delay) = source {
        std::thread::sleep(delay);
    }
    if matches!(source, Source::Whole) {
        write!(
            client,
            "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n",
            film.len()
        )?;
        return client.write_all(film);
    }
    let (size, rest) = (film.len(), film.get(from..).unwrap_or_default());
    write!(
        client,
        "HTTP/1.0 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n\
         Content-Range: bytes {from}-{}/{size}\r\n\r\n",
        rest.len(),
        size - 1
    )?;
    if matches!(source, Source::Half) && from < size - 4000 {
        client.write_all(film.get(from..size / 2).unwrap_or_default())?;
        // Longer than any test.
        std::thread::sleep(Duration::from_secs(300));
    }
    client.write_all(rest)
}

/// A step that counts from where one only mpv knows goes: mpv's word for the
/// place comes a while after its word that it seeks.
#[test]
fn an_arrow_after_a_subtitle_step_counts_from_the_line() {
    // Each frame of the film takes 0.1 s, also those before a seek's target.
    let slow = [("vf", "@slow:lavfi=[realtime]")];
    let mut player = Player::with_options("line-arrow", settings(), &slow);
    player.open(CHAPTERS.as_ref());
    player.pause();
    player.act("jump-start");
    player.arrive(0.0);
    let step = player.app.settings.seek_seconds(SeekStep::Short);
    // Its lines are 5 s apart, the first at 1 s.
    for line in [1.0, 6.0, 11.0] {
        player.act("jump-next-subtitle");
        player.act("seek-forward-short");
        player.act("seek-backward-short");
        player.act("seek-backward-short");
        let there = (line - step).max(0.0);
        player.arrive(there);
        player
            .app
            .jump_to_text(&player.engine, &line.to_string(), false)
            .expect("the line's time");
        player.arrive(line);
    }
    player.end();
}

/// A click on the seek bar and an arrow key soon after it: the step counts
/// from the click, whatever mpv has done with it by then. mpv puts the seek of
/// the release off, for up to 0.3 s after the press's, until a frame shows:
/// here the film's source is late with it, as a script that loads is, and the
/// core is free meanwhile.
#[test]
fn an_arrow_after_a_click_counts_from_the_click() {
    let mut player = Player::with_options("click", settings(), &NO_CACHE);
    player.open(served(Source::Late(Duration::from_millis(250))).as_ref());
    let click = 0.2
        * player
            .app
            .model
            .double(PropertyId::Duration)
            .expect("length");
    let there = click + player.app.settings.seek_seconds(SeekStep::Medium);
    for gap in [0, 100, 200, 300] {
        // Back: forward mpv reads on without asking the source again.
        player.app.seek_to_fraction(&player.engine, 0.9);
        player.arrive(54.0);
        player.app.drag_seek_bar(&player.engine, 0.2);
        player.go_on_for(Duration::from_millis(60));
        player
            .app
            .release_seek_bar(&player.engine, 0.2, Instant::now());
        player.go_on_for(Duration::from_millis(gap));
        player.act("seek-forward-medium");
        println!("the arrow {gap} ms after the click");
        player.arrive(there);
    }
    player.end();
}

/// mpv takes a seek in a stream that has none and stays where it is: what RVP
/// shows comes back there.
#[test]
fn a_seek_that_is_not_made_leaves_the_place_as_it_was() {
    let mut player = Player::with_options("no-seek", settings(), &NO_CACHE);
    player.open(served(Source::Whole).as_ref());
    player.pause();
    let before = player.time();
    player.events.clear();
    for _ in 0..2 {
        player.act("seek-forward-medium");
    }
    assert!((player.time() - before - 60.0).abs() < 1.0);
    let deadline = Instant::now() + Duration::from_secs(20);
    while player.engine.seek_waits() {
        assert!(Instant::now() < deadline, "the seek is still under way");
        player.go_on_for(Duration::from_millis(1));
    }
    assert!((player.time() - before).abs() < 0.25, "{}", player.time());
    assert!(!player.events.contains(&EngineEvent::Seek), "mpv sought");
    player.end();
}

/// What a user presses while a film plays: tracks, sync, picture and sound
/// are asked for and not waited for, and a second press counts from the first.
#[test]
fn the_keys_of_a_playing_film_do_not_wait_for_a_busy_core() {
    let mut player = Player::new("keys", settings());
    // It has one subtitle file beside it.
    player.open(CHAPTERS.as_ref());
    player.until("the subtitles", |app| {
        app.model.int(PropertyId::Sid) == Some(1) && !app.model.tracks().is_empty()
    });
    player.assert_held();
    player.longest = (Duration::ZERO, String::new());
    for name in [
        "cycle-subtitles",
        "cycle-audio",
        "audio-delay-up",
        "audio-delay-up",
        "subtitle-delay-up",
        "subtitle-delay-up",
        "subtitle-bigger",
        "subtitle-up",
        "subtitle-align-left",
        "brightness-up",
        "deband",
        "deinterlace-on",
        "rotate-cycle",
        "volume-up",
        "toggle-mute",
        "speed-up",
        "zoom-in",
        "toggle-normalizer",
    ] {
        player.act(name);
        player.drain();
    }
    player.assert_free();
    let app = &player.app;
    let (audio, subtitles) = (
        2.0 * app.settings.audio_delay_step,
        2.0 * app.settings.subtitle_delay_step,
    );
    let there = |app: &App| {
        let near = |id, value: f64| {
            app.model
                .double(id)
                .is_some_and(|now| (now - value).abs() < 1e-6)
        };
        near(PropertyId::AudioDelay, audio)
            && near(PropertyId::SubDelay, subtitles)
            && app.model.int(PropertyId::Sid).is_none()
    };
    assert!(there(app), "{:?}", app.model);
    // Off, and on again.
    player.act("cycle-subtitles");
    assert_eq!(player.app.model.int(PropertyId::Sid), Some(1));
    player.act("cycle-subtitles");
    player.go_on_for(2 * HOLD);
    assert!(there(&player.app), "{:?}", player.app.model);
    // What mpv has, once it has come to all of it.
    let delay = player.engine.get_double("audio-delay");
    assert!(delay.is_some_and(|delay| (delay - audio).abs() < 1e-6));
    assert_eq!(player.engine.get_text("sid").as_deref(), Some("no"));
    assert_eq!(
        player.engine.get_text("video-rotate").as_deref(),
        Some("90")
    );
    player.end();
}

/// Frame steps and the subtitles' switch do not wait for the core either,
/// and keep their order with the seeks.
#[test]
fn frame_steps_do_not_wait_for_a_busy_core() {
    let mut player = Player::new("frames", settings());
    player.open(LONG.as_ref());
    player.app.seek_to_fraction(&player.engine, 0.5);
    player.arrive(30.0);
    player.assert_held();
    player.longest = (Duration::ZERO, String::new());
    player.act("seek-forward-short");
    for name in [
        "frame-back",
        "toggle-subtitles",
        "frame-back",
        "frame-forward",
    ] {
        player.act(name);
        player.drain();
    }
    player.assert_free();
    let there = 30.0 + player.app.settings.seek_seconds(SeekStep::Short);
    player.until("the frame", |app| {
        app.model.flag(PropertyId::Pause) == Some(true)
            && app.model.flag(PropertyId::SubVisibility) == Some(false)
            && app
                .model
                .double(PropertyId::TimePos)
                .is_some_and(|time| (time - there).abs() < 0.35)
    });
    player.end();
}

/// A seek into what a stalled source never sends, a key that waits for mpv
/// behind it, and then what the user does about it: that is done at once.
#[test]
fn nothing_waits_for_a_source_that_stalls() {
    for waits in ["frame-back", "jump-next-subtitle"] {
        let mut player = Player::with_options("stall", settings(), &[]);
        player.open(served(Source::Half).as_ref());
        for then in ["-45", "seek-bar", "play-pause"] {
            player
                .app
                .jump_to_text(&player.engine, "50", false)
                .expect("a jump");
            player.go_on_for(Duration::from_millis(300));
            assert_eq!(player.app.model.flag(PropertyId::Seeking), Some(true));
            player.act(waits);
            player.go_on_for(Duration::from_millis(50));
            let asked = Instant::now();
            match then {
                "seek-bar" => player.app.seek_to_fraction(&player.engine, 0.05),
                "play-pause" => player.act(then),
                text => player
                    .app
                    .jump_to_text(&player.engine, text, false)
                    .expect("a jump"),
            }
            while if then == "play-pause" {
                player.engine.get_text("pause").as_deref() != Some("yes")
            } else {
                player.time() > 12.0 || !player.settled()
            } {
                assert!(
                    asked.elapsed() < Duration::from_secs(3),
                    "{waits}, {then}: at {} s",
                    player.time()
                );
                player.go_on_for(Duration::from_millis(1));
            }
            println!("{waits}, {then}: {:?}", asked.elapsed());
        }
        player.end();
    }
}

/// A section or a subtitle's line chosen in its list: the steps that still
/// wait do not move playback away from it.
#[test]
fn a_place_chosen_in_a_list_undoes_the_steps_that_wait() {
    let slow = [("vf", "@slow:lavfi=[realtime]")];
    let mut player = Player::with_options("lists", settings(), &slow);
    let film = film(&player, true);
    player.open(&film);
    player.pause();
    for (time, point) in [("11", "ab-set-a"), ("14", "ab-set-b")] {
        player
            .app
            .jump_to_text(&player.engine, time, false)
            .expect("a jump");
        player.arrive(time.parse().expect("a time"));
        player.act(point);
    }
    player.app.section_edit(&player.engine, "add", None, "");
    player.act("ab-clear");
    for list in ["sections", "lines"] {
        player.act("jump-start");
        player.arrive(0.0);
        player.act("jump-next-subtitle");
        player.act("seek-forward-short");
        player.act("jump-next-subtitle");
        if list == "sections" {
            player
                .app
                .section_edit(&player.engine, "repeat", Some(0), "");
        } else {
            // The third line, at 11 s.
            player.app.subtitle_edit(&player.engine, "jump", 2, "");
        }
        player.arrive(11.0);
        player.go_on_for(Duration::from_millis(500));
        player.arrive(11.0);
        player.act("ab-clear");
    }
    player.end();
}

/// The media controls' Play and Pause go by what was asked for last, not by
/// what mpv has come to.
#[test]
fn quick_media_commands_count_from_each_other() {
    let mut player = Player::new("media", settings());
    player.open(LONG.as_ref());
    player.assert_held();
    for (commands, paused) in [
        (vec![MediaCommand::Pause, MediaCommand::Play], false),
        (vec![MediaCommand::Pause, MediaCommand::Pause], true),
        (vec![MediaCommand::Play, MediaCommand::Play], false),
        (vec![MediaCommand::PlayPause, MediaCommand::Pause], true),
        (vec![MediaCommand::Play, MediaCommand::Pause], true),
        (vec![MediaCommand::Play, MediaCommand::PlayPause], true),
    ] {
        for command in commands.clone() {
            player.app.media_command(&player.engine, command);
            player.drain();
        }
        assert_eq!(player.app.model.flag(PropertyId::Pause), Some(paused));
        let mpv = player.engine.get_text("pause");
        assert_eq!(mpv.as_deref(), Some(if paused { "yes" } else { "no" }));
        player.go_on_for(Duration::from_millis(50));
        let now = player.app.model.flag(PropertyId::Pause);
        assert_eq!(now, Some(paused), "{commands:?}");
    }
    player.end();
}
