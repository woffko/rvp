//! The diagnostic log (`rvp_app::diagnostic`) of a session with headless
//! libmpv: a film in a folder of the user's, with a title and a subtitle of
//! its own, an address with a password, a file that does not play and
//! changed settings. The file names none of them. One test: the log is one
//! per process.

use std::path::Path;
use std::time::{Duration, Instant};

use rvp_app::log::{self, Level};
use rvp_app::render::Renderer;
use rvp_app::{App, Settings, diagnostic};
use rvp_engine::{Engine, EngineOptions, PropertyId};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/media/fixture-60s.mkv"
);

fn pump(app: &mut App, engine: &Engine, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        app.drain(engine, Instant::now());
        app.log_second(&log::Second::default());
    }
}

/// What the log must not have, in any case.
fn names_nothing(text: &str, root: &Path) {
    let lower = text.to_lowercase();
    let mut private: Vec<String> = [
        "geheim",
        "password",
        "example.org",
        "headphones",
        ".mkv",
        ".srt",
        "://",
        "utc",
    ]
    .map(str::to_owned)
    .to_vec();
    private.push(root.display().to_string().to_lowercase());
    for name in ["USER", "USERNAME", "COMPUTERNAME", "HOME", "USERPROFILE"] {
        private.extend(std::env::var(name).ok().map(|value| value.to_lowercase()));
    }
    for word in private.iter().filter(|word| word.len() > 2) {
        // A short account name may be a part of an ordinary word.
        let found = lower.match_indices(word.as_str()).any(|(at, _)| {
            word.len() > 5
                || !word.chars().all(char::is_alphanumeric)
                || (!lower[..at].ends_with(char::is_alphanumeric)
                    && !lower[at + word.len()..].starts_with(char::is_alphanumeric))
        });
        assert!(!found, "{word:?} is in the log:\n{text}");
    }
}

#[test]
fn it_names_nothing_of_the_users() {
    let root = std::env::temp_dir().join(format!("rvp-diagnostic-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    let (program, films) = (root.join("program"), root.join("Geheim Holiday"));
    for folder in [&program, &films] {
        std::fs::create_dir_all(folder).expect("folder");
    }
    // Without the marker nothing starts.
    assert!(!diagnostic::start(Some(&program), Some(&root)));
    assert!(!diagnostic::start(None, Some(&root)));
    std::fs::write(program.join(diagnostic::MARKER), "").expect("marker");
    assert!(diagnostic::start(Some(&program), Some(&root)));
    let file = program.join(diagnostic::FILE_NAME);
    assert_eq!(diagnostic::file(), Some(file.as_path()));

    let movie = films.join("Geheim film.mkv");
    std::fs::copy(FIXTURE, &movie).expect("film");
    std::fs::write(
        films.join("Geheim film.srt"),
        "1\n00:00:00,000 --> 00:00:50,000\nGeheim words\n",
    )
    .expect("subtitle");
    let broken = films.join("Geheim broken.mkv");
    std::fs::write(&broken, "no film").expect("broken");

    let engine = Engine::new(&EngineOptions::headless()).expect("engine");
    engine
        .set_text("force-media-title", "Geheim title")
        .expect("title");
    // The settings say off: the marker alone decides.
    let settings = Settings {
        reopen_last_file: false,
        ipc_server: String::new(),
        ..Settings::default()
    };
    let mut app = App::new(settings, &root.join("state")).expect("app");
    // Direct3D 11's fallback, as the shell keeps it before the log opens:
    // whole here, where it says why another renderer draws.
    app.settings.render.renderer = Renderer::Direct3d11;
    app.set_running_renderer(Renderer::OpenGl);
    app.keep_line(
        Level::Warning,
        "Direct3D 11 does not work here: no flip-model swapchain (0x887a0022)".to_owned(),
    );
    app.start(&engine, &[movie.display().to_string()])
        .expect("start");
    assert_eq!(app.log_file(), file);
    // A busy machine takes longer to start it.
    let since = Instant::now();
    while app.model.double(PropertyId::TimePos).is_none() && since.elapsed().as_secs() < 20 {
        pump(&mut app, &engine, 100);
    }
    assert!(app.model.double(PropertyId::TimePos).is_some(), "it plays");
    pump(&mut app, &engine, 1500);
    let mut settings = app.settings.clone();
    settings.audio.passthrough_device = "Geheim headphones".to_owned();
    settings.log.folder = Some(films.clone());
    settings.audio.resample_limit = 96_000;
    app.apply_settings(&engine, settings);
    app.open(&engine, &[broken.display().to_string()], false)
        .expect("open");
    pump(&mut app, &engine, 1000);

    log::write(Level::Warning, "a device: Geheim headphones");
    log::report(
        Level::Critical,
        &format!("cannot open {}", broken.display()),
    );
    log::write_plain(Level::Debug, "numbers: 12 of 34, H.264 / AVC");
    log::write_plain(Level::Debug, &format!("folder {}", films.display()));
    log::write_plain(
        Level::Debug,
        "from https://geheim:password@example.org/a.mkv",
    );
    drop(app);
    drop(engine);
    assert_eq!(log::configure(None, &file), Ok(false));

    let text = std::fs::read_to_string(&file).expect("log");
    // What it is for.
    for wanted in [
        "RVP ",
        "diagnostic log: it names no files",
        "video: renderer OpenGl (drawn by the window; the settings name Direct3d11), hwdec ",
        "WARN  Direct3D 11 does not work here: no flip-model swapchain (0x887a0022)",
        "file: one was loaded",
        "video: 96x72, 10.000 fps",
        "mpv [vd] ",
        "playback ",
        "setting audio.passthrough-device: (text) -> (text)",
        " -> 96000",
        "WARN  (text left out, crates/app/tests/diagnostic.rs:",
        "CRIT  (text left out, crates/app/tests/diagnostic.rs:",
        "numbers: 12 of 34, H.264 / AVC",
    ] {
        assert!(text.contains(wanted), "{wanted:?} is missing:\n{text}");
    }
    names_nothing(&text, &root);
    // No date: the lines begin with seconds.
    for line in text.lines() {
        let first = line.split_whitespace().next().unwrap_or("");
        assert!(first.parse::<f64>().is_ok(), "{line}");
    }
    drop(std::fs::remove_dir_all(&root));
}
