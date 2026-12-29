//! The sound device's loss and return (`rvp_app::audio::output`) with
//! headless libmpv: an output that cannot open (a file in a missing
//! folder, as the last sound device gone on a desktop) makes mpv drop the
//! audio track, RVP says so, and once an output opens again RVP selects
//! the track again by itself. Playback that goes on after a long pause
//! opens its output again: `ao=pcm` writes the file of the moment it
//! opened. No window, no sound.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rvp_app::audio::output::{IDLE, RETRY, has_device};
use rvp_app::general::Attention;
use rvp_app::media::MediaCommand;
use rvp_app::{Action, AfterPlayback, App, Settings, UiRequest};
use rvp_engine::{Changes, Engine, EngineOptions, PropertyId, Seek};

const LONG: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-60s.mkv"
);
const SHORT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-3s.mkv"
);

/// Sound and a cover picture, 60 s.
const SONG: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-song.mp3"
);
/// The same, 3 s, with a codec nothing decodes.
const UNKNOWN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-unknown.mka"
);

/// The same with a decoder that does not open.
const DAMAGED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-damaged.mka"
);

/// Drains for `ms` and returns the notices shown meanwhile.
fn pump(app: &mut App, engine: &Engine, ms: u64) -> Vec<String> {
    let mut notices = Vec::new();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        for request in app.drain(engine, Instant::now()).requests {
            if let UiRequest::Osd(text) = request {
                notices.push(text);
            }
        }
    }
    notices
}

/// The track plays through an output: mpv names the track while it tries
/// one, before the output opens or fails.
fn sounds(app: &App) -> bool {
    app.model.int(PropertyId::CurrentAudio).is_some()
        && app.model.text(PropertyId::CurrentAo).is_some()
}

/// RVP playing `files`, its folder and its engine; `output` says whether
/// an output opens.
struct Playing {
    dir: PathBuf,
    engine: Engine,
    app: App,
    notices: Vec<String>,
}

impl Playing {
    fn new(name: &str, files: &[&str], output: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("rvp-output-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let engine = Engine::new(&EngineOptions::headless()).expect("engine");
        let missing = dir.join("missing").join("out.wav");
        engine
            .set_text("ao-pcm-file", &missing.display().to_string())
            .expect("file");
        if !output {
            engine.set_text("ao", "pcm").expect("ao");
        }
        let settings = Settings {
            reopen_last_file: false,
            remember_positions: false,
            ipc_server: String::new(),
            ..Settings::default()
        };
        let mut app = App::new(settings, &dir).expect("app");
        let files: Vec<String> = files.iter().map(|&file| file.to_owned()).collect();
        app.start(&engine, &files).expect("start");
        Self {
            dir,
            engine,
            app,
            notices: Vec::new(),
        }
    }

    fn pump(&mut self, ms: u64) {
        let notices = pump(&mut self.app, &self.engine, ms);
        self.notices.extend(notices);
    }

    /// Drains until `done`, or fails after `limit`.
    fn wait(&mut self, what: &str, limit: Duration, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + limit;
        while !done(&self.app) {
            assert!(
                Instant::now() < deadline,
                "{what}: {:?}, track {:?}, output {:?}, time {:?}",
                self.notices,
                self.engine.get_text("current-tracks/audio/id"),
                self.engine.get_text("current-ao"),
                self.engine.get_text("time-pos"),
            );
            self.pump(20);
        }
    }

    fn open(&mut self, file: &str) {
        self.app
            .open(&self.engine, &[file.to_owned()], false)
            .expect("open");
    }

    /// The output goes, as the last sound device does: it cannot open
    /// again until [`Self::plug`].
    fn unplug(&self) {
        self.engine.set_text("ao", "pcm").expect("ao");
        self.engine.command("ao-reload", &[]).expect("reload");
    }

    fn plug(&self) {
        self.engine.set_text("ao", "null").expect("ao");
    }

    /// How often RVP said that no sound device is left.
    fn losses(&self) -> usize {
        self.notices
            .iter()
            .filter(|notice| *notice == "Audio: no sound device")
            .count()
    }

    /// Whether the system names a sound device (a build machine without
    /// sound does not: a lost track waits there for good).
    fn listed(&self) -> bool {
        let listed = self
            .engine
            .get_text("audio-device-list")
            .is_some_and(|list| has_device(&list));
        if !listed {
            eprintln!("note: no sound device is listed here; the track waits for one");
        }
        listed
    }

    fn end(self) {
        self.engine.quit().expect("quit");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn silent(app: &App) -> bool {
    app.model.int(PropertyId::CurrentAudio).is_none()
}

const SOON: Duration = Duration::from_secs(10);

#[test]
fn the_track_comes_back_each_time_an_output_opens_again() {
    let mut playing = Playing::new("again", &[LONG], true);
    playing.wait("the file plays with sound", SOON, sounds);
    playing.pump(300);
    // The first loss is of the track mpv chose, the next ones of the track
    // RVP asked for to end the one before: mpv reports those as it does
    // audio turned off (the owner's log of 2026-12-21, sound lost twice in
    // one film and back only once).
    for loss in 1..=3 {
        playing.unplug();
        playing.wait("the track goes", SOON, silent);
        playing.pump(200);
        assert_eq!(playing.losses(), loss, "{:?}", playing.notices);
        if !playing.listed() {
            break;
        }
        if loss == 1 {
            // Listed, but it does not open yet (the owner's log of
            // 2026-12-17): the track stays lost and RVP tries again later.
            playing.pump((RETRY * 3 / 2).as_millis().try_into().unwrap_or(3000));
            assert!(!sounds(&playing.app), "no output opens yet");
        }
        playing.plug();
        playing.wait("sound again", RETRY * 5, sounds);
        assert_eq!(playing.app.model.int(PropertyId::CurrentAudio), Some(1));
        playing.pump(200);
        assert_eq!(playing.losses(), loss, "{:?}", playing.notices);
    }
    playing.end();
}

#[test]
fn the_sound_comes_back_while_playback_is_paused() {
    let mut playing = Playing::new("paused", &[LONG], true);
    playing.wait("the file plays with sound", SOON, sounds);
    playing.pump(300);
    playing.engine.set_text("pause", "yes").expect("pause");
    playing.pump(200);
    playing.unplug();
    playing.wait("the track goes", SOON, silent);
    playing.pump(200);
    assert_eq!(playing.losses(), 1, "{:?}", playing.notices);
    playing.plug();
    if playing.listed() {
        // Paused, mpv reports nothing and RVP drains nothing: only the
        // shell's one-second tick asks.
        let deadline = Instant::now() + RETRY * 5;
        while playing.engine.get_text("current-ao").is_none() {
            assert!(Instant::now() < deadline, "sound again");
            std::thread::sleep(Duration::from_millis(100));
            drop(playing.app.watch_audio_output(
                &playing.engine,
                Changes::default(),
                &[],
                Instant::now(),
            ));
        }
    }
    playing.end();
}

#[test]
fn a_file_opened_without_an_output_gets_its_sound_later() {
    let mut playing = Playing::new("opened", &[LONG], false);
    playing.wait("RVP says so", SOON, |app| {
        app.model
            .double(PropertyId::TimePos)
            .is_some_and(|time| time > 0.3)
    });
    assert_eq!(playing.losses(), 1, "{:?}", playing.notices);
    // The next file starts as silent as this one: mpv reports no change,
    // and RVP still knows.
    playing.open(SHORT);
    playing.wait("the next file", SOON, |app| {
        app.model
            .loaded_path()
            .is_some_and(|path| path.ends_with("fixture-3s.mkv"))
            && app
                .model
                .double(PropertyId::TimePos)
                .is_some_and(|time| time > 0.3)
    });
    assert_eq!(playing.losses(), 2, "{:?}", playing.notices);
    playing.open(LONG);
    playing.pump(500);
    playing.plug();
    if playing.listed() {
        playing.wait("sound", RETRY * 5, sounds);
    }
    playing.end();
}

#[test]
fn audio_turned_off_and_the_ends_of_files_are_no_loss() {
    let mut playing = Playing::new("off", &[SHORT, LONG], true);
    playing.wait("the file plays with sound", SOON, sounds);
    // On to the next file by itself, then the end of playback.
    playing.wait("the next file", SOON, |app| {
        app.model
            .loaded_path()
            .is_some_and(|path| path.ends_with("fixture-60s.mkv"))
            && sounds(app)
    });
    playing.pump(300);
    // Off, as an on-screen controller's button does it: also once the
    // track had been asked for by its number.
    playing.engine.set_text("aid", "1").expect("aid");
    playing.pump(100);
    playing.engine.command("cycle", &["audio"]).expect("cycle");
    playing.wait("the track goes", SOON, silent);
    playing.pump((RETRY * 3 / 2).as_millis().try_into().unwrap_or(3000));
    assert!(silent(&playing.app), "audio stays off");
    // Off while a lost track waits: it stays off too.
    playing.engine.set_text("aid", "1").expect("aid");
    playing.wait("sound", SOON, sounds);
    assert_eq!(playing.losses(), 0, "{:?}", playing.notices);
    playing.unplug();
    playing.wait("the track goes", SOON, silent);
    playing.engine.set_text("aid", "no").expect("aid");
    playing.plug();
    playing.pump((RETRY * 3 / 2).as_millis().try_into().unwrap_or(3000));
    assert!(silent(&playing.app), "audio stays off");
    playing.engine.command("stop", &[]).expect("stop");
    playing.pump(300);
    assert!(playing.losses() <= 1, "{:?}", playing.notices);
    playing.end();
}

#[test]
fn a_file_whose_output_changes_as_it_starts_plays_on() {
    let mut playing = Playing::new("starts", &[LONG], true);
    // Some of these starts leave mpv without an output, waiting for good.
    for start in 1..=10 {
        playing.wait("an output", SOON, sounds);
        playing
            .engine
            .command("ao-reload", &[])
            .expect("the device changes");
        playing.wait("playback starts", SOON, |app| {
            sounds(app)
                && app
                    .model
                    .double(PropertyId::TimePos)
                    .is_some_and(|time| time > 0.2)
        });
        assert_eq!(playing.losses(), 0, "start {start}: {:?}", playing.notices);
        playing.engine.command("stop", &[]).expect("stop");
        playing.wait("the file closed", SOON, silent);
        playing.open(LONG);
    }
    playing.end();
}

impl Playing {
    /// The file the outputs opened from now on write (`ao=pcm`): it is
    /// there once one was.
    fn next_output(&self, name: &str) -> PathBuf {
        let file = self.dir.join(name);
        self.engine
            .set_text("ao-pcm-file", &file.display().to_string())
            .expect("file");
        file
    }

    fn pause(&mut self, length: Duration) {
        self.app.dispatch(&self.engine, Action::PlayPause);
        self.wait("the pause", SOON, |app| {
            app.model.flag(PropertyId::Pause) == Some(true)
        });
        self.pump(length.as_millis().try_into().unwrap_or(0));
    }

    /// Playback of the file named `name` runs with sound.
    fn plays(&mut self, what: &str, name: &str) {
        let loaded = |app: &App| {
            app.model
                .loaded_path()
                .is_some_and(|path| path.ends_with(name))
        };
        let from = self
            .app
            .model
            .double(PropertyId::TimePos)
            .filter(|_| loaded(&self.app))
            .unwrap_or(0.0);
        self.wait(what, SOON, |app| {
            sounds(app)
                && loaded(app)
                && app.model.flag(PropertyId::Pause) == Some(false)
                && app
                    .model
                    .double(PropertyId::TimePos)
                    .is_some_and(|time| time > from + 0.3)
        });
        assert_eq!(self.losses(), 0, "{what}: {:?}", self.notices);
    }
}

/// A file that plays through an output with a file of its own, and the
/// pause that asks for a new one.
fn idle(name: &str) -> (Playing, Duration) {
    let mut playing = Playing::new(name, &[LONG], true);
    let first = playing.next_output("first.wav");
    playing.engine.set_text("ao", "pcm").expect("ao");
    playing.plays("the file plays", "fixture-60s.mkv");
    assert!(first.is_file(), "an output that opens writes its file");
    (playing, IDLE + Duration::from_millis(300))
}

#[test]
fn play_after_a_long_pause_opens_the_output_again() {
    let (mut playing, long) = idle("play");
    let short = playing.next_output("short.wav");
    playing.pause(IDLE / 5);
    playing.app.dispatch(&playing.engine, Action::PlayPause);
    playing.plays("after a short pause", "fixture-60s.mkv");
    assert!(!short.exists(), "a short pause keeps the output");

    let again = playing.next_output("again.wav");
    playing.pause(long);
    assert!(!again.exists(), "nothing opens in the pause");
    playing.app.dispatch(&playing.engine, Action::PlayPause);
    playing.plays("after a long pause", "fixture-60s.mkv");
    assert!(again.is_file(), "a long pause opens the output again");
    playing.end();
}

#[test]
fn a_long_pause_mpv_ends_itself_opens_the_output_again() {
    let (mut playing, long) = idle("script");
    let again = playing.next_output("again.wav");
    playing.pause(long);
    // As an on-screen controller's button does it.
    playing.engine.set_text("pause", "no").expect("play");
    playing.plays("after a long pause", "fixture-60s.mkv");
    assert!(again.is_file(), "a long pause opens the output again");
    playing.end();
}

#[test]
fn another_file_after_a_long_pause_gets_a_new_output() {
    let (mut playing, long) = idle("next");
    // mpv keeps an output from file to file.
    let again = playing.next_output("again.wav");
    playing.pause(long);
    playing.open(SHORT);
    playing.plays("the next file", "fixture-3s.mkv");
    assert!(again.is_file(), "a long pause opens the output again");
    playing.end();
}

impl Playing {
    fn loaded(&self, name: &str) -> bool {
        self.app
            .model
            .loaded_path()
            .is_some_and(|path| path.ends_with(name))
    }

    /// A song paused at 20 s for `length`. It plays through `ao=null`, which
    /// keeps the time: `ao=pcm` takes a song's sound as fast as it comes.
    fn song(name: &str, files: &[&str], length: Duration) -> Self {
        let mut playing = Self::new(name, files, true);
        playing.plays("the song plays", "fixture-song.mp3");
        playing.pause(Duration::ZERO);
        playing.engine.seek(Seek::Absolute(20.0)).expect("seek");
        playing.pump(length.as_millis().try_into().unwrap_or(0));
        playing
    }

    /// Where the song plays, once it does.
    fn plays_from(&mut self, what: &str) -> f64 {
        self.wait(what, SOON, |app| {
            sounds(app) && app.model.flag(PropertyId::Pause) == Some(false)
        });
        self.pump(300);
        assert!(self.loaded("fixture-song.mp3"), "{what}");
        self.app.model.double(PropertyId::TimePos).unwrap_or(0.0)
    }
}

const LONG_PAUSE: Duration = Duration::from_millis(5300);

#[test]
fn a_song_plays_on_from_its_place_after_a_long_pause() {
    let mut playing = Playing::song("song", &[SONG, SHORT], LONG_PAUSE);
    playing.app.dispatch(&playing.engine, Action::PlayPause);
    let at = playing.plays_from("after a long pause");
    assert!((19.5..25.0).contains(&at), "{at}");
    // Its own end is one: the album moves on.
    playing.engine.seek(Seek::Absolute(59.0)).expect("seek");
    playing.wait("the next file", SOON, |app| {
        app.model
            .loaded_path()
            .is_some_and(|path| path.ends_with("fixture-3s.mkv"))
    });
    playing.end();
}

#[test]
fn a_song_whose_output_does_not_open_waits_for_it() {
    let mut playing = Playing::song("waits", &[SONG, SHORT], LONG_PAUSE);
    // The output that plays stays until Play opens it again, which fails.
    playing.engine.set_text("ao", "pcm").expect("ao");
    playing.app.dispatch(&playing.engine, Action::PlayPause);
    playing.wait("the output is lost", SOON, silent);
    playing.pump(1000);
    assert!(playing.loaded("fixture-song.mp3"), "the album waits");
    assert_eq!(playing.losses(), 1, "{:?}", playing.notices);
    let path = playing.app.model.loaded_path().unwrap_or_default();
    let kept = playing.app.store().position(path).unwrap_or(0.0);
    assert!((19.5..25.0).contains(&kept), "{kept}");
    // Pressed again, it is tried again.
    drop(playing.app.dispatch(&playing.engine, Action::PlayPause));
    playing.pump(500);
    assert!(playing.loaded("fixture-song.mp3"), "the album still waits");
    playing.plug();
    if playing.listed() {
        let at = playing.plays_from("the sound is back");
        assert!((19.5..25.0).contains(&at), "{at}");
    }
    // Another file is not held.
    playing.open(SHORT);
    playing.wait("another file", SOON, sounds);
    playing.end();
}

#[test]
fn a_paused_song_that_loses_its_output_stays_paused() {
    let mut playing = Playing::song("silent", &[SONG, SHORT], Duration::from_millis(200));
    playing.unplug();
    playing.wait("the output is lost", SOON, silent);
    playing.pump(300);
    playing.plug();
    if playing.listed() {
        playing.wait("the sound is back", RETRY * 5, sounds);
        playing.pump(500);
        assert_eq!(playing.app.model.flag(PropertyId::Pause), Some(true));
        let at = playing.app.model.double(PropertyId::TimePos);
        assert!(at.is_some_and(|at| (19.0..21.0).contains(&at)), "{at:?}");
    }
    assert!(playing.loaded("fixture-song.mp3"));
    playing.end();
}

#[test]
fn a_song_that_ended_does_not_play_again_with_a_new_output() {
    let mut playing = Playing::song("ended", &[SONG], Duration::ZERO);
    playing.app.dispatch(&playing.engine, Action::PlayPause);
    playing.engine.seek(Seek::Absolute(59.0)).expect("seek");
    let ended = |app: &App| app.model.flag(PropertyId::EofReached) == Some(true);
    playing.wait("the end", SOON, ended);
    playing.pump(200);
    playing.unplug();
    playing.pump(500);
    playing.plug();
    playing.pump((RETRY * 2).as_millis().try_into().unwrap_or(4000));
    assert!(playing.loaded("fixture-song.mp3"));
    let at = playing.app.model.double(PropertyId::TimePos);
    assert!(
        at.is_some_and(|at| at > 59.0),
        "it stays at its end: {at:?}"
    );
    playing.end();
}

impl Playing {
    /// The song plays from 20 s and loses its output.
    fn held(name: &str, files: &[&str]) -> Self {
        let mut playing = Self::song(name, files, Duration::from_millis(200));
        playing.app.dispatch(&playing.engine, Action::PlayPause);
        playing.plays_from("the song plays on");
        playing.unplug();
        playing.wait("the output is lost", SOON, silent);
        playing.pump(300);
        assert!(playing.loaded("fixture-song.mp3"), "the album waits");
        playing
    }

    fn at(&self) -> f64 {
        self.app.model.double(PropertyId::TimePos).unwrap_or(0.0)
    }
}

#[test]
fn a_seek_moves_the_place_a_song_waits_at() {
    let mut playing = Playing::held("moves", &[SONG, SHORT]);
    playing.app.seek_to_fraction(&playing.engine, 0.5);
    playing.pump(200);
    playing
        .app
        .media_command(&playing.engine, MediaCommand::SeekBy(10.0));
    playing.pump(200);
    playing.plug();
    if playing.listed() {
        let at = playing.plays_from("the sound is back");
        assert!((39.5..45.0).contains(&at), "{at}");
    }
    playing.end();
}

#[test]
fn a_song_that_waits_can_be_paused() {
    let mut playing = Playing::held("pausing", &[SONG, SHORT]);
    playing
        .app
        .media_command(&playing.engine, MediaCommand::Pause);
    playing.plug();
    if playing.listed() {
        playing.wait("the sound is back", RETRY * 5, sounds);
        playing.pump(500);
        assert_eq!(playing.app.model.flag(PropertyId::Pause), Some(true));
        assert!((19.5..25.0).contains(&playing.at()), "{}", playing.at());
    }
    playing.end();
}

#[test]
fn a_song_the_lock_screen_paused_plays_on_with_its_sound() {
    let mut playing = Playing::new("locked", &[SONG, SHORT], true);
    playing.app.settings.general.pause_screen_locked = true;
    playing.plays("the song plays", "fixture-song.mp3");
    let lock = |playing: &mut Playing, on| {
        playing
            .app
            .window_attention(&playing.engine, Attention::ScreenLocked(on));
        playing.pump(300);
    };
    lock(&mut playing, true);
    playing.unplug();
    playing.wait("the output is lost", SOON, silent);
    playing.pump(300);
    lock(&mut playing, false);
    playing.plug();
    if playing.listed() {
        playing.wait("the sound is back", RETRY * 5, sounds);
        playing.plays_from("the song plays on");
    }
    // Locked while the song waits: it stays silent until the unlocking.
    playing.unplug();
    playing.wait("the output is lost again", SOON, silent);
    playing.pump(300);
    lock(&mut playing, true);
    playing.plug();
    if playing.listed() {
        playing.wait("the sound is back again", RETRY * 5, sounds);
        playing.pump(500);
        assert_eq!(playing.app.model.flag(PropertyId::Pause), Some(true));
        lock(&mut playing, false);
        playing.plays_from("unlocked");
    }
    playing.end();
}

#[test]
fn audio_turned_off_ends_the_wait_of_a_song() {
    let mut playing = Playing::held("turned-off", &[SONG, LONG]);
    playing.engine.set_text("aid", "no").expect("aid");
    // Without another event of mpv's: the shell's tick notices it.
    std::thread::sleep(Duration::from_millis(100));
    drop(
        playing
            .app
            .watch_audio_output(&playing.engine, Changes::default(), &[], Instant::now()),
    );
    playing.wait("the next file", SOON, |app| {
        app.model
            .loaded_path()
            .is_some_and(|path| path.ends_with("fixture-60s.mkv"))
    });
    playing.end();
}

#[test]
fn rvp_exits_after_a_list_whose_song_lost_its_output() {
    let mut playing = Playing::song("exits", &[SONG], Duration::from_millis(200));
    playing.app.dispatch(
        &playing.engine,
        Action::SetAfterPlayback(AfterPlayback::ExitAfterList),
    );
    playing.app.dispatch(&playing.engine, Action::PlayPause);
    playing.plays_from("the song plays on");
    playing.unplug();
    let deadline = Instant::now() + SOON;
    loop {
        let requests = playing.app.drain(&playing.engine, Instant::now()).requests;
        if requests.contains(&UiRequest::Exit) {
            break;
        }
        assert!(Instant::now() < deadline, "RVP exits");
        std::thread::sleep(Duration::from_millis(5));
    }
    playing.end();
}

#[test]
fn a_damaged_song_does_not_hold_the_album() {
    let mut playing = Playing::new("damaged", &[SHORT, DAMAGED, LONG], true);
    playing.plays("a file that sounds", "fixture-3s.mkv");
    playing.wait("the file after the damaged one", SOON, |app| {
        sounds(app)
            && app
                .model
                .loaded_path()
                .is_some_and(|path| path.ends_with("fixture-60s.mkv"))
    });
    playing.end();
}

#[test]
fn a_song_played_again_after_a_stop_waits_for_its_output() {
    let mut playing = Playing::song("stopped", &[SONG, SHORT], Duration::from_millis(200));
    playing.app.dispatch(&playing.engine, Action::PlayPause);
    playing.plays_from("the song plays on");
    playing.app.dispatch(&playing.engine, Action::CloseMedia);
    playing.wait("stopped", SOON, |app| !app.model.media_loaded());
    playing.unplug();
    playing.app.dispatch(&playing.engine, Action::PlayPause);
    playing.wait("played again", SOON, |app| app.model.media_loaded());
    playing.pump(1500);
    assert!(playing.loaded("fixture-song.mp3"), "the album waits");
    playing.end();
}

#[test]
fn a_song_opened_without_an_output_waits_for_it() {
    let mut playing = Playing::new("opened-song", &[SONG, SHORT], false);
    playing.pump(1500);
    assert!(playing.loaded("fixture-song.mp3"), "the album waits");
    assert_eq!(playing.losses(), 1, "{:?}", playing.notices);
    playing.plug();
    if playing.listed() {
        playing.wait("the sound comes", RETRY * 5, sounds);
        let at = playing.plays_from("the song plays");
        assert!(at < 5.0, "{at}");
    }
    playing.end();
}

#[test]
fn a_song_nothing_decodes_does_not_hold_the_album() {
    let mut playing = Playing::new("unknown", &[UNKNOWN, LONG], true);
    playing.wait("the next file", SOON, sounds);
    assert!(playing.loaded("fixture-60s.mkv"));
    playing.end();
}
