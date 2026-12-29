//! What the skins' controls do in the application, on a real player
//! (headless libmpv, no window, no sound): the list follows the entry that
//! plays and the ones that move, the volume slider shows the volume it
//! sets, the colours show what the picture has, and the playlist beside
//! the video is as it was left (the check of RVP Default's controls,
//! 2026-12-29).

use std::path::PathBuf;
use std::time::Instant;

use rvp_app::audio::VolumeMethod;
use rvp_app::audio::commands::SystemVolume;
use rvp_app::playlist::Select;
use rvp_app::video::{ColorChange, ColorKind};
use rvp_app::{Action, App, ListAction, Settings, UiRequest};
use rvp_engine::Engine;
use rvp_skin::DataModel;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rvp-controls-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn app(dir: &std::path::Path) -> (App, Engine) {
    let settings = Settings {
        reopen_last_file: false,
        remember_positions: false,
        ipc_server: String::new(),
        ..Settings::default()
    };
    let app = App::new(settings, dir).expect("app");
    let mut options = app.engine_options();
    options.extra.push(("ao".to_owned(), "null".to_owned()));
    options.extra.push(("vo".to_owned(), "null".to_owned()));
    let engine = Engine::new(&options).expect("libmpv starts");
    (app, engine)
}

#[test]
fn the_list_follows_what_plays_and_what_moves() {
    const ROWS: usize = 10;
    let dir = scratch("list");
    let (mut app, engine) = app(&dir);
    let files: Vec<String> = (0..40).map(|index| format!("/films/{index}.mkv")).collect();
    app.start(&engine, &files).expect("start");
    let top = |app: &App| app.library().shown().top;
    app.follow_playing(ROWS);
    assert_eq!(top(&app), 0);
    app.play_entry(&engine, 0, 30, true).expect("play");
    app.follow_playing(ROWS);
    assert_eq!(top(&app), 21, "the entry is the last row");
    // Once: the user may look elsewhere while it plays.
    app.library_mut().scroll_to(0, 3, ROWS);
    app.follow_playing(ROWS);
    assert_eq!(top(&app), 3);
    // An album looked at meanwhile stays as it is.
    app.name_album("Other", false);
    let other = app.library().lists().shown;
    assert_ne!(other, 0);
    app.play_entry(&engine, 0, 1, true).expect("play");
    app.follow_playing(ROWS);
    assert_eq!(top(&app), 0);
    app.library_mut().show_album(0);
    app.library_mut().scroll_to(0, 0, ROWS);
    // The selected entries stay in view where the buttons put them.
    app.library_mut().select(0, 3, Select::Only);
    app.list_action(&engine, ListAction::MoveBottom, false, ROWS);
    assert_eq!(top(&app), 30);
    app.list_action(&engine, ListAction::MoveTop, false, ROWS);
    assert_eq!(top(&app), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stored first row past the last page (the list grew, entries went) is
/// not where the rows are: moves and the wheel start from the row shown.
#[test]
fn moves_by_page_go_where_the_rows_are() {
    const ROWS: usize = 40;
    let dir = scratch("page");
    let (mut app, engine) = app(&dir);
    let files: Vec<String> = (0..100)
        .map(|index| format!("/films/{index}.mkv"))
        .collect();
    app.start(&engine, &files).expect("start");
    app.library_mut().scroll_to(0, 80, 10);
    assert_eq!(app.library().shown().top, 80);
    assert_eq!(app.library().first_row(ROWS), 60);
    app.library_mut().select(0, 95, Select::Only);
    app.list_action(&engine, ListAction::MoveTopOfPage, false, ROWS);
    assert!(app.library().shown().entries[60].path.ends_with("95.mkv"));
    app.library_mut().scroll_to(0, 80, 10);
    app.list_effect(&engine, rvp_app::pointer::ListEffect::ScrollBy(-3), ROWS);
    assert_eq!(app.library().shown().top, 57);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_volume_slider_shows_what_it_sets() {
    let dir = scratch("volume");
    let (mut app, engine) = app(&dir);
    let slider = |app: &App| {
        let mut data = DataModel::default();
        app.panel_data(&mut data);
        assert_eq!(
            data.sliders["CMD_VOLUME_CTRL"],
            data.sliders["CMD_MASTER_VOLUME"]
        );
        data.sliders["CMD_VOLUME_CTRL"].value
    };
    let own = slider(&app);
    app.settings.audio.volume_method = VolumeMethod::Master;
    // Not known yet: RVP's own.
    assert!((slider(&app) - own).abs() < 1e-6);
    assert_eq!(
        app.set_volume_fraction(&engine, 0.25),
        Some(UiRequest::SystemVolume(SystemVolume::MasterSet(0.25)))
    );
    assert!((slider(&app) - 0.25).abs() < 1e-6);
    // Another program's change, as the window reads it.
    app.system_volume_is(0.75);
    assert!((slider(&app) - 0.75).abs() < 1e-6);
    // RVP's own volume again, and the wave volume, which is another one:
    // not known without an output, and no answer of the master's.
    for method in [VolumeMethod::Player, VolumeMethod::Wave] {
        app.settings.audio.volume_method = method;
        app.system_volume_is(0.9);
        assert!((slider(&app) - own).abs() < 1e-6, "{method:?}");
        assert!(!app.wave_tick(&engine));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn colours_that_are_off_stay_off_when_one_is_reset() {
    let dir = scratch("colours");
    let (mut app, engine) = app(&dir);
    let slider = |app: &App| {
        let mut data = DataModel::default();
        app.panel_data(&mut data);
        data.sliders["CMD_COLOR_OFFSET"].value
    };
    app.set_color(&engine, ColorKind::Brightness, 60);
    assert!((slider(&app) - 0.8).abs() < 1e-6);
    app.dispatch(&engine, Action::Color(ColorChange::Toggle));
    assert!((slider(&app) - 0.5).abs() < 1e-6, "the picture has none");
    app.dispatch(
        &engine,
        Action::Color(ColorChange::Reset(ColorKind::Contrast)),
    );
    assert!(!app.settings.color.enabled);
    assert!((slider(&app) - 0.5).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_subtitles_button_says_what_it_did() {
    let dir = scratch("subtitles");
    let (mut app, engine) = app(&dir);
    app.drain(&engine, Instant::now());
    // Also for the second of two quick presses, before mpv answered.
    for state in ["off", "on", "off"] {
        assert_eq!(
            app.dispatch(&engine, Action::ToggleSubtitles),
            Some(UiRequest::Osd(format!("Subtitles: {state}")))
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_playlist_is_as_it_was_left() {
    let dir = scratch("panel");
    {
        let (mut app, engine) = app(&dir);
        assert!(app.playlist_shown());
        assert_eq!(app.playlist_width(), None);
        app.set_playlist_panel(false, Some(420));
        app.shutdown(&engine, Instant::now()).expect("save");
    }
    let (app, _engine) = app(&dir);
    assert!(!app.playlist_shown());
    assert_eq!(app.playlist_width(), Some(420));
    let _ = std::fs::remove_dir_all(&dir);
}
