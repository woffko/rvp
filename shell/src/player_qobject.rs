//! The `Player` `QObject`'s bridge; the implementation is in `player.rs`.
//!
//! This file holds only the bridge, so the `unsafe` the generated code needs
//! is allowed for the file (cxx-qt accepts no attributes on the bridge
//! module itself).

// SAFETY: cxx-qt bridge (owner decision 2026-10-10). The declarations are
// plain Qt value types and safe methods; nothing here is called unsafely by
// hand.
#![allow(unsafe_code)]
// The generated setters compare a property's old and new value with `==`
// to skip unchanged updates; for `video_aspect` an exact comparison is
// what is wanted.
#![allow(clippy::float_cmp)]

pub use crate::player::PlayerRust;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qrectf.h");
        type QRectF = cxx_qt_lib::QRectF;
    }

    unsafe extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, window_title)]
        #[qproperty(QRectF, video_rect)]
        #[qproperty(i32, region_count)]
        #[qproperty(i32, layout_serial)]
        #[qproperty(QString, tooltip)]
        #[qproperty(i32, cursor_shape)]
        #[qproperty(bool, fullscreen)]
        #[qproperty(bool, chrome_shown)]
        #[qproperty(QString, message)]
        #[qproperty(bool, has_skin)]
        /// The skin's other windows (M9), JSON: a list of `area`, `width`,
        /// `height`, `dock`, `shown`, `step` and `region`.
        #[qproperty(QString, extra_windows)]
        /// The main window's shape (M9: a VLC theme's drawn pixels) as
        /// `x,y,w,h;...` in the skin's pixels; empty: rectangular.
        #[qproperty(QString, window_mask)]
        /// The tooltip of the control under the pointer in one of them.
        #[qproperty(QString, extra_tooltip)]
        #[qproperty(bool, has_video)]
        #[qproperty(i32, restore_x)]
        #[qproperty(i32, restore_y)]
        #[qproperty(i32, restore_width)]
        #[qproperty(i32, restore_height)]
        #[qproperty(bool, restore_position)]
        #[qproperty(bool, restore_maximized)]
        #[qproperty(QString, osd)]
        #[qproperty(QString, album_name)]
        #[qproperty(QString, settings_page)]
        #[qproperty(bool, on_top)]
        #[qproperty(bool, info_shown)]
        #[qproperty(QString, external_url)]
        #[qproperty(bool, panel_shown)]
        #[qproperty(i32, panel_width)]
        #[qproperty(i32, panel_height)]
        #[qproperty(QString, panel_tooltip)]
        #[qproperty(QString, frame_path)]
        #[qproperty(QString, subtitle_font)]
        #[qproperty(bool, panel_has_position)]
        #[qproperty(i32, panel_x)]
        #[qproperty(i32, panel_y)]
        #[qproperty(QString, record_path)]
        #[qproperty(QString, seek_tip)]
        #[qproperty(i32, seek_tip_x)]
        #[qproperty(i32, seek_tip_y)]
        #[qproperty(bool, seek_tip_shown)]
        #[qproperty(i32, preview_serial)]
        #[qproperty(i32, preview_width)]
        #[qproperty(i32, preview_height)]
        /// A seek's picture over the video (`thumb/seek`): its size in
        /// pixels, its place in fractions of the video area, and a serial
        /// that grows with each picture; hidden with a width of 0.
        #[qproperty(i32, seek_picture_serial)]
        #[qproperty(i32, seek_picture_width)]
        #[qproperty(i32, seek_picture_height)]
        #[qproperty(QRectF, seek_picture_place)]
        /// The window thread's beat timer runs (the log's seconds at
        /// Debug while a file plays; `video::beat`).
        #[qproperty(bool, beat_running)]
        /// The log takes Debug: the window reports what it does with the
        /// mouse pointer (`rvp_app::diagnostic`).
        #[qproperty(bool, pointer_log)]
        /// This copy writes the diagnostic log (`rvp.debug` beside the
        /// program): F12 marks a place in it.
        #[qproperty(bool, diagnostic)]
        #[qproperty(bool, hide_pointer)]
        #[qproperty(bool, center_window)]
        /// mpv draws into the Direct3D 11 renderer's native window (D4,
        /// M12); QML places it and cuts holes for its own layers.
        #[qproperty(bool, native_video)]
        /// The skin's bars over the video in fullscreen, as JSON
        /// `[[x, y, w, h]...]` (`Chrome::bars`).
        #[qproperty(QString, chrome_bars)]
        /// The bar over the video the pointer is on, which alone shows
        /// (window coordinates; empty: every bar), M14.
        #[qproperty(QRectF, shown_bar)]
        /// The video's display aspect ratio (0 without video), for the
        /// window's sizes (M12).
        #[qproperty(f64, video_aspect)]
        /// Fullscreen Mode's "Fill other monitors black" (M12).
        #[qproperty(bool, black_other_displays)]
        /// Fullscreen goes to the primary display (M12).
        #[qproperty(bool, fullscreen_primary)]
        /// The main window's and the control panel's opacity (M14; 0 until
        /// the core starts, which QML reads as 1).
        #[qproperty(f64, window_opacity)]
        #[qproperty(f64, panel_opacity)]
        /// The window's smallest size from the skin (M14, `Mode::limits`;
        /// 0 until a skin is laid out, which QML reads as 320x200).
        #[qproperty(i32, min_width)]
        #[qproperty(i32, min_height)]
        /// A VLC layout's largest window (M9); 0: none.
        #[qproperty(i32, max_width)]
        #[qproperty(i32, max_height)]
        /// The logo over the video area (M14, `App::logo`): a picture's
        /// URL, empty while the skin draws its own (`skin_logo`), and where
        /// it goes (`skins.logo-position`).
        #[qproperty(QString, logo_source)]
        #[qproperty(bool, skin_logo)]
        #[qproperty(QString, logo_position)]
        /// The skin's bars lie over the video (M14): fullscreen, or the
        /// window with Skins > "Auto hide main skin" while a video shows;
        /// their opacity there, and whether they fade.
        #[qproperty(bool, overlay)]
        /// The skin shown draws the audio's spectrum and a file is loaded:
        /// QML ticks [`tick_spectrum`] (M14).
        #[qproperty(bool, spectrum_shown)]
        #[qproperty(f64, osc_opacity)]
        #[qproperty(bool, animations)]
        /// The OSD Messages page's look (M14, JSON: `App::osd_look`) and
        /// the misc info line (Scroll Lock), refreshed each second.
        #[qproperty(QString, osd_look)]
        #[qproperty(QString, misc_info)]
        /// The General page's window options for QML (M14, JSON: `tray`,
        /// `hideWithOwner`, `resizeCenter`, `snap`, `dialogOnTop`,
        /// `dialogFont`, `dialogFontSize`, `noFocusAtStart`).
        #[qproperty(QString, general_look)]
        /// The Accessibility pages' options for QML (M14, JSON:
        /// `AccessibilitySettings::look`) and the text subtitle showing
        /// now (read aloud, announced or shown as the title).
        #[qproperty(QString, accessibility_look)]
        #[qproperty(QString, sub_text)]
        /// The slideshow for audio files (JSON, `App::slideshow_json`).
        #[qproperty(QString, slideshow)]
        #[qproperty(QString, power_notice)]
        #[qproperty(i32, power_seconds)]
        #[qproperty(QString, dialog)]
        type Player = super::PlayerRust;

        /// Loads settings, the skin and libmpv; sets the `restore_*`
        /// properties. Files open once the video item is ready.
        #[qinvokable]
        fn start(self: Pin<&mut Self>);

        /// The window's content size changed.
        #[qinvokable]
        fn resized(self: Pin<&mut Self>, width: i32, height: i32);

        /// The window was maximized or restored, activated or deactivated.
        #[qinvokable]
        fn window_state(self: Pin<&mut Self>, maximized: bool, active: bool);

        /// The window system changed fullscreen on its own (not at RVP's
        /// request).
        #[qinvokable]
        fn window_fullscreen(self: Pin<&mut Self>, fullscreen: bool);

        /// The normal (not maximized, not fullscreen) geometry, for the
        /// resume store.
        #[qinvokable]
        fn window_geometry(
            self: Pin<&mut Self>,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            has_position: bool,
        );

        /// `modifiers`: `Qt::KeyboardModifiers` (Ctrl and Shift select in
        /// the playlist).
        #[qinvokable]
        fn mouse_press(self: Pin<&mut Self>, x: f64, y: f64, button: i32, modifiers: i32);
        #[qinvokable]
        fn mouse_double(self: Pin<&mut Self>, x: f64, y: f64, button: i32);
        #[qinvokable]
        fn mouse_release(self: Pin<&mut Self>, x: f64, y: f64, button: i32);
        #[qinvokable]
        fn mouse_move(self: Pin<&mut Self>, x: f64, y: f64);
        #[qinvokable]
        fn mouse_wheel(self: Pin<&mut Self>, x: f64, y: f64, delta: i32);
        #[qinvokable]
        fn mouse_leave(self: Pin<&mut Self>);
        /// A key for an on-screen controller's open menu (M9): true when
        /// it went to mpv, before `key`.
        #[qinvokable]
        fn controller_key(self: &Player, key: i32, modifiers: i32, text: &QString) -> bool;
        /// Pointer input in the skin's other windows (M9), in their
        /// coordinates, as the `mouse_*` calls of the main window.
        #[qinvokable]
        fn extra_press(
            self: Pin<&mut Self>,
            index: i32,
            x: f64,
            y: f64,
            button: i32,
            modifiers: i32,
        );
        #[qinvokable]
        fn extra_double(self: Pin<&mut Self>, index: i32, x: f64, y: f64, button: i32);
        #[qinvokable]
        fn extra_release(self: Pin<&mut Self>, index: i32, x: f64, y: f64, button: i32);
        #[qinvokable]
        fn extra_move(self: Pin<&mut Self>, index: i32, x: f64, y: f64);
        #[qinvokable]
        fn extra_wheel(self: Pin<&mut Self>, index: i32, x: f64, y: f64, delta: i32);
        #[qinvokable]
        fn extra_leave(self: Pin<&mut Self>, index: i32);
        /// Where a self-test can click a command's control in any window
        /// (JSON `window`, `x`, `y`; else `bound`).
        #[qinvokable]
        fn control_point(self: &Self, command: &QString) -> QString;
        /// One of them has a new size (the classic playlist resizes).
        #[qinvokable]
        fn extra_resized(self: Pin<&mut Self>, index: i32, width: i32, height: i32);
        /// The window system closed one.
        #[qinvokable]
        fn extra_closed(self: Pin<&mut Self>, index: i32);
        /// A classic skin's displays move on (M9): a few times a second.
        #[qinvokable]
        fn classic_tick(self: Pin<&mut Self>);

        /// Self-tests only (`--selftest`): runs an mpv command given as a
        /// JSON list of strings, as a controller's script would (M9).
        #[qinvokable]
        fn selftest_mpv(self: &Player, command: &QString) -> bool;

        /// Pointer input in the control panel's window (F7), in its
        /// coordinates, as the `mouse_*` calls of the main window.
        #[qinvokable]
        fn panel_press(self: Pin<&mut Self>, x: f64, y: f64, button: i32);
        #[qinvokable]
        fn panel_double(self: Pin<&mut Self>, x: f64, y: f64, button: i32);
        #[qinvokable]
        fn panel_release(self: Pin<&mut Self>, x: f64, y: f64, button: i32);
        #[qinvokable]
        fn panel_move(self: Pin<&mut Self>, x: f64, y: f64);
        #[qinvokable]
        fn panel_leave(self: Pin<&mut Self>);

        /// The window system closed the control panel's window.
        #[qinvokable]
        fn panel_closed(self: Pin<&mut Self>);

        /// The rectangle of the control panel's control bound to a command
        /// (self-test); empty when it is not shown. `CMD_SELECT_PAGE:1`
        /// names the button of page 1.
        #[qinvokable]
        fn panel_rect(self: &Self, command: &QString) -> QRectF;

        /// Saves the current frame to a file chosen in the save dialog.
        #[qinvokable]
        fn save_frame_to(self: Pin<&mut Self>, path: &QString);

        /// Sets the subtitle font chosen in the font dialog (empty: mpv's
        /// default).
        #[qinvokable]
        fn apply_subtitle_font(self: Pin<&mut Self>, family: &QString);

        /// Linux: puts RVP's remote into Unified Remote Server's custom
        /// remotes; returns what to show.
        #[qinvokable]
        fn add_unified_remote(self: &Self) -> QString;

        /// The control panel's window moved (screen coordinates).
        #[qinvokable]
        fn panel_moved(self: Pin<&mut Self>, x: i32, y: i32);

        /// The settings window shows the page `key`: Preferences opens
        /// there next time.
        #[qinvokable]
        fn settings_page_shown(self: Pin<&mut Self>, key: &QString);

        /// A key press (`QKeyEvent::key()`, `modifiers()`); true when bound.
        #[qinvokable]
        fn key(self: Pin<&mut Self>, key: i32, modifiers: i32) -> bool;

        /// Runs an action by its settings name (menus, self-test).
        #[qinvokable]
        fn run_action(self: Pin<&mut Self>, name: &QString);

        /// A menu as JSON (`rvp_app::menu::to_json`): `context`,
        /// `playlist`, or `skin` (the skin menu a control asked for).
        #[qinvokable]
        fn menu_json(self: &Self, kind: &QString) -> QString;

        /// Carries out a menu item's command (`rvp_app::menu::Command::id`).
        #[qinvokable]
        fn run_menu_command(self: Pin<&mut Self>, id: &QString);

        /// Runs a playlist action by its settings name (self-test).
        #[qinvokable]
        fn run_list_action(self: Pin<&mut Self>, name: &QString);

        /// The settings window's data as JSON (`App::settings_view`).
        #[qinvokable]
        fn settings_view(self: &Self) -> QString;

        /// What one of its pages lists from folders, as JSON
        /// (`App::settings_lists`; `page` is the page's key).
        #[qinvokable]
        fn settings_lists(self: &Self, page: &QString) -> QString;

        /// Changes one setting (`rvp_app::preferences::change`; the value
        /// is JSON) and applies it; returns JSON with `notes`, `restart` and
        /// `error`.
        #[qinvokable]
        fn set_setting(self: Pin<&mut Self>, path: &QString, value: &QString) -> QString;

        /// Puts the settings a page shows (a JSON list of paths) back at
        /// their defaults (`rvp_app::preferences::reset`) and applies them;
        /// JSON as `set_setting`.
        #[qinvokable]
        fn reset_settings(self: Pin<&mut Self>, paths: &QString) -> QString;

        /// Imports a settings file and applies it; JSON as `set_setting`.
        #[qinvokable]
        fn import_settings(self: Pin<&mut Self>, path: &QString) -> QString;

        /// Whether PotPlayer's settings are in this computer's registry.
        #[qinvokable]
        fn potplayer_found(self: &Player) -> bool;

        /// Whether to offer the import of PotPlayer's settings: at the first
        /// start on a computer with a PotPlayer.
        #[qinvokable]
        fn potplayer_offered(self: &Player) -> bool;

        /// Reads PotPlayer's settings, from the registry or from `file`
        /// (a `.reg` or `.ini`), for the import's window; what
        /// `potplayer_import_view` gives, with an `error`.
        #[qinvokable]
        fn open_potplayer_import(self: Pin<&mut Self>, file: &QString) -> QString;

        /// What the import would change now (JSON,
        /// `rvp_app::pot_settings::view`; `undo`: whether there is an
        /// import to undo).
        #[qinvokable]
        fn potplayer_import_view(self: &Player) -> QString;

        /// Imports the groups of a JSON list; JSON as `set_setting`.
        #[qinvokable]
        fn import_potplayer(self: Pin<&mut Self>, groups: &QString) -> QString;

        /// Puts back what the last import changed; JSON as `set_setting`.
        #[qinvokable]
        fn undo_potplayer_import(self: Pin<&mut Self>) -> QString;

        /// Renames a preset (`App::rename_preset`: the list and the active
        /// name in one change); JSON as `set_setting`.
        #[qinvokable]
        fn rename_preset(self: Pin<&mut Self>, old: &QString, name: &QString) -> QString;

        /// Adds a copy of a preset with the values in force
        /// (`App::duplicate_preset`); JSON as `set_setting`.
        #[qinvokable]
        fn duplicate_preset(self: Pin<&mut Self>, name: &QString) -> QString;

        /// Exports the settings; JSON as `set_setting`.
        #[qinvokable]
        fn export_settings(self: &Self, path: &QString) -> QString;

        /// Opens a folder's media files (Open Folder).
        #[qinvokable]
        fn open_folder(self: Pin<&mut Self>, path: &QString);

        /// RVP's `skins`, `logos` or `menus` folder (or `log`, the state
        /// folder with the log) as a URL for the file manager, made when
        /// missing (M14's Open ... Folder buttons).
        #[qinvokable]
        fn settings_folder_url(self: &Self, kind: &QString) -> QString;

        /// The log's last lines, oldest first (the Log page).
        #[qinvokable]
        fn log_recent(self: &Self) -> QString;

        /// Writes `text` to the log at Debug (the menus' sizes as they
        /// open).
        #[qinvokable]
        fn log_debug(self: &Self, text: &QString);

        /// Writes `text`, made of RVP's own words and numbers, to the log
        /// at Debug; the diagnostic log keeps it.
        #[qinvokable]
        fn log_state(self: &Self, text: &QString);

        /// The pointer's line for the log: `window` is what RVP's window
        /// does with it. Ten times a second while the log takes Debug;
        /// written when something changed.
        #[qinvokable]
        fn pointer_beat(self: Pin<&mut Self>, window: &QString);

        /// Marks a place in the diagnostic log with everything known of
        /// the pointer and the displays; returns the mark's number.
        #[qinvokable]
        fn pointer_mark(self: Pin<&mut Self>, window: &QString) -> i32;

        /// Motion smoothing's calibration as JSON (the calibration window
        /// and the Motion Smoothing page): `state`, `date`, `rows`,
        /// `failed`, `done`, `left`, `current`, `playing`.
        #[qinvokable]
        fn calibration_status(self: &Self) -> QString;

        /// The calibration window's Start: pauses playback and measures
        /// the smoothing engines.
        #[qinvokable]
        fn calibrate_now(self: Pin<&mut Self>);

        /// The calibration window's Cancel.
        #[qinvokable]
        fn cancel_calibration(self: Pin<&mut Self>);

        /// A beat of the window thread's timer (`video::beat`).
        #[qinvokable]
        fn window_beat(self: &Self);

        /// RIFE (TensorRT)'s installation as JSON (the Motion Smoothing
        /// page): `state`, `stage`, `done`, `total`, `download`, `kept`,
        /// `builder`, `error`, `ready`.
        #[qinvokable]
        fn tensorrt_status(self: &Self) -> QString;

        /// Downloads NVIDIA's TensorRT (after the page's consent).
        #[qinvokable]
        fn tensorrt_install(self: Pin<&mut Self>);

        /// Stops the download.
        #[qinvokable]
        fn tensorrt_cancel(self: Pin<&mut Self>);

        /// Deletes the installation; an error text, or empty.
        #[qinvokable]
        fn tensorrt_remove(self: Pin<&mut Self>) -> QString;

        /// RVP's own update as JSON (`rvp_app::update`,
        /// `App::update_status`), for the update window.
        #[qinvokable]
        fn update_status(self: &Self) -> QString;

        /// The update window's buttons: `check`, `download`, `cancel`,
        /// `skip` and `install` (RVP closes for it).
        #[qinvokable]
        fn update_command(self: Pin<&mut Self>, command: &QString);

        /// How the menus look (M14, Skins > Context Menu Style): JSON with
        /// `native`, `dark`, `opacity`, `scale` and the skin's `colors`.
        #[qinvokable]
        fn menu_look_json(self: &Self) -> QString;

        /// The Playback/System Info window's rows (M14, JSON: a list of
        /// sections, each a title and its name and value pairs), read from
        /// mpv now (once a second while the window shows).
        #[qinvokable]
        fn system_info_json(self: &Self) -> QString;

        /// The window was minimized (`kind` 0), got or lost the focus (1;
        /// `on`: focused) or the screen was locked (2): RVP pauses or plays
        /// on as the General page says (M14).
        #[qinvokable]
        fn window_attention(self: Pin<&mut Self>, kind: i32, on: bool);

        /// The choice of the dropped files' menu (M14): play them (0), add
        /// them to the album (1) or load them as subtitles (2).
        #[qinvokable]
        fn drop_choice(self: Pin<&mut Self>, choice: i32, paths: &QString);

        /// The Association page's types (M14, JSON: extension, kind,
        /// description, `on` in the settings and `registered` in the
        /// registry now).
        #[qinvokable]
        fn associations_json(self: &Self) -> QString;

        /// Apply to System: writes the Association page's registration for
        /// the current user (Windows); the outcome as text.
        #[qinvokable]
        fn apply_associations(self: Pin<&mut Self>) -> QString;

        /// Clear and Rebuild the Icon Cache (Windows' `ie4uinit -show`).
        #[qinvokable]
        fn rebuild_icon_cache(self: &Self) -> bool;

        /// Reads `text` aloud with the Accessibility page's voice (Windows'
        /// speech, speech-dispatcher on Linux).
        #[qinvokable]
        fn speak(self: &Self, text: &QString);

        /// The voices and outputs the speech offers (JSON lists; Linux
        /// has voices only, listed once its thread has connected).
        #[qinvokable]
        fn tts_voices_json(self: &Self) -> QString;
        #[qinvokable]
        fn tts_outputs_json(self: &Self) -> QString;
        /// "loading" while Linux's speech thread connects, then "ready" or
        /// "none" (no speech-dispatcher); always "ready" on Windows.
        #[qinvokable]
        fn tts_state(self: &Self) -> QString;

        /// A finger swiped over the video by `dx`, `dy` (shares of its
        /// width and height): seeks or changes the volume (M14's touch).
        #[qinvokable]
        fn touch_swipe(self: Pin<&mut Self>, dx: f64, dy: f64);

        /// Screen Saver > Set up: RVP's `rvp.scr` as the current user's
        /// screen saver and, with `settings`, Windows' settings opened
        /// (Windows); the outcome as text.
        #[qinvokable]
        fn use_as_screensaver(self: &Self, settings: bool) -> QString;

        /// Loads a subtitle file for the playing video.
        #[qinvokable]
        fn load_subtitle(self: Pin<&mut Self>, path: &QString);

        /// Sets the folder for saved frames.
        #[qinvokable]
        fn set_image_folder(self: Pin<&mut Self>, path: &QString);

        /// Sets the audio sync from the Adjust Audio Sync dialog (seconds).
        #[qinvokable]
        fn set_audio_delay(self: Pin<&mut Self>, seconds: f64);
        #[qinvokable]
        fn set_subtitle_delay(self: Pin<&mut Self>, seconds: f64);
        #[qinvokable]
        fn set_subtitle_fps(self: Pin<&mut Self>, fps: f64);
        #[qinvokable]
        fn subtitle_fps(self: &Player) -> f64;
        #[qinvokable]
        fn combine_subtitle(self: Pin<&mut Self>, path: &QString);

        // M13.
        /// The subtitle browser's data (JSON, `App::subtitle_browser_json`).
        #[qinvokable]
        fn subtitle_browser_json(self: Pin<&mut Self>) -> QString;
        /// The cue that shows now, or the next (-1: none).
        #[qinvokable]
        fn subtitle_cue_now(self: &Player) -> i32;
        /// An edit of the subtitle browser or Input Subtitles
        /// (`App::subtitle_edit`).
        #[qinvokable]
        fn subtitle_edit(self: Pin<&mut Self>, op: &QString, index: i32, text: &QString);

        /// Records what RVP plays into the file the save dialog chose.
        #[qinvokable]
        fn start_recording(self: Pin<&mut Self>, path: &QString);

        /// Sets the folder audio recordings go to.
        #[qinvokable]
        fn set_record_folder(self: Pin<&mut Self>, path: &QString);

        /// The About box's text.
        #[qinvokable]
        fn about_text(self: &Self) -> QString;

        /// Playback information over the video (Tab), from the model.
        #[qinvokable]
        fn info_text(self: &Self) -> QString;

        /// Shows a message with mpv's own OSD for `milliseconds` (over the
        /// Direct3D 11 renderer's window, where RVP's cannot draw).
        #[qinvokable]
        fn mpv_osd(self: &Self, text: &QString, milliseconds: i32);

        /// The local time for the skin's clock (`HH:MM:SS`).
        #[qinvokable]
        fn set_clock(self: Pin<&mut Self>, text: &QString);

        /// Opens files (one path or URL per line).
        #[qinvokable]
        fn open_files(self: Pin<&mut Self>, paths: &QString, append: bool);

        /// Adds a folder's media files to the shown album.
        #[qinvokable]
        fn add_folder(self: Pin<&mut Self>, path: &QString);

        /// Names a new album, or renames the shown one.
        #[qinvokable]
        fn name_album(self: Pin<&mut Self>, name: &QString, rename: bool);

        /// Imports PotPlayer's `.dpl` playlists from a folder (read-only).
        #[qinvokable]
        fn import_playlists(self: Pin<&mut Self>, folder: &QString);

        /// A request from another instance (one JSON line).
        #[qinvokable]
        fn remote_message(self: Pin<&mut Self>, message: &QString);

        /// The window was resized: keep the video's aspect ratio (R1
        /// finding 1) by asking for a size that fits it (`fitWindow`).
        #[qinvokable]
        fn fit_aspect(self: Pin<&mut Self>);

        /// The key and mouse editor: starts editing a copy of the bindings.
        #[qinvokable]
        fn editor_open(self: Pin<&mut Self>);

        /// Every action with its keys and gestures, as JSON.
        #[qinvokable]
        fn editor_rows(self: &Self) -> QString;

        /// The mouse gesture names, as JSON.
        #[qinvokable]
        fn editor_gestures(self: &Self) -> QString;

        /// The action a pressed key belongs to in a scope: JSON with the
        /// key's text and the owner's settings name and label (empty when
        /// free). Pure modifier keys give `{}`.
        #[qinvokable]
        fn editor_key_owner(self: &Self, scope: &QString, key: i32, modifiers: i32) -> QString;

        /// The label of the action a gesture is bound to (empty when free).
        #[qinvokable]
        fn editor_gesture_owner(self: &Self, gesture: &QString) -> QString;

        /// Binds the pressed key to an action; returns JSON with the key's
        /// text and the action that lost it (empty when none).
        #[qinvokable]
        fn editor_bind_key(
            self: Pin<&mut Self>,
            scope: &QString,
            action: &QString,
            key: i32,
            modifiers: i32,
        ) -> QString;

        #[qinvokable]
        fn editor_unbind_key(self: Pin<&mut Self>, scope: &QString, key: &QString);

        /// Binds a gesture; returns the action that lost it (empty when
        /// none).
        #[qinvokable]
        fn editor_bind_gesture(
            self: Pin<&mut Self>,
            action: &QString,
            gesture: &QString,
        ) -> QString;

        #[qinvokable]
        fn editor_unbind_gesture(self: Pin<&mut Self>, gesture: &QString);

        #[qinvokable]
        fn editor_reset(self: Pin<&mut Self>, scope: &QString, action: &QString);

        #[qinvokable]
        fn editor_reset_all(self: Pin<&mut Self>);

        /// Ends editing; `save` applies and stores the bindings.
        #[qinvokable]
        fn editor_close(self: Pin<&mut Self>, save: bool);

        /// Rectangle of a dynamic region; `serial` only makes QML bindings
        /// re-evaluate after a new layout.
        #[qinvokable]
        fn region_rect(self: &Self, index: i32, serial: i32) -> QRectF;

        /// A playlist panel rectangle (self-test): `what` is "row" or
        /// "tab" with its index, or "area".
        #[qinvokable]
        fn list_rect(self: &Self, what: &QString, index: i32) -> QRectF;

        /// Seeks to a fraction of the duration (self-test).
        #[qinvokable]
        fn seek_fraction(self: Pin<&mut Self>, fraction: f64);

        /// About ten times a second: shows a held-back playback update.
        #[qinvokable]
        fn flush_chrome(self: Pin<&mut Self>);

        /// About once a second: saves pending state.
        #[qinvokable]
        fn tick(self: Pin<&mut Self>);

        /// A reading for the GPU power budget, in watts (self-test): the
        /// cards are no longer read and the budget's waits are seconds.
        #[qinvokable]
        fn feed_gpu_power(self: Pin<&mut Self>, draw: f64, rated: f64);

        /// The GPU power budget as JSON: on, reading, the cards' last
        /// reading (`name`, `draw`, `rated`) and the steps taken.
        #[qinvokable]
        fn gpu_power_json(self: &Self) -> QString;

        /// Stops playback, waits for mpv to go idle and saves (goal D rule
        /// 6). Called when the window closes.
        #[qinvokable]
        fn shutdown(self: Pin<&mut Self>);

        /// `name=milliseconds` lines of the usability measurements.
        #[qinvokable]
        fn metrics(self: &Self) -> QString;

        /// The player state as JSON (self-test and diagnostics).
        #[qinvokable]
        fn status(self: &Self) -> QString;

        /// The control API for the Remote page as JSON: `enabled`,
        /// `listening`, `address` and the `error` that stops it (M15).
        #[qinvokable]
        fn control_info(self: &Self) -> QString;

        /// Whether the page for a phone's browser is on (M21).
        #[qinvokable]
        fn phone_wanted(self: &Self) -> bool;

        /// Its texts as JSON (`PhoneTexts.qml`); the first start it.
        #[qinvokable]
        fn phone_texts(self: Pin<&mut Self>, texts: &QString);

        /// What the Remote Control page shows of it, as JSON.
        #[qinvokable]
        fn phone_info(self: Pin<&mut Self>) -> QString;

        /// The Remote Control page's orders (`m21.rs` lists them).
        #[qinvokable]
        fn phone_order(self: Pin<&mut Self>, order: &QString, value: &QString);

        /// The QR code's address, in a self-test only.
        #[qinvokable]
        fn phone_code(self: &Self) -> QString;

        /// The control API's token (made on first use); never logged.
        #[qinvokable]
        fn control_token(self: &Self) -> QString;

        /// A new token for the control API; the old one stops working.
        #[qinvokable]
        fn renew_control_token(self: Pin<&mut Self>) -> QString;

        /// Frame timing and output diagnostics from mpv as JSON (dropped
        /// frames, display rate, audio output; goal D rule 5).
        #[qinvokable]
        fn diagnostics(self: &Self) -> QString;

        /// True when `--name` was given on the command line.
        #[qinvokable]
        fn has_option(self: &Self, name: &QString) -> bool;

        /// The value of `--name=value`, empty when absent.
        #[qinvokable]
        fn option(self: &Self, name: &QString) -> QString;

        // M11.
        /// The Jump to Time/Frame dialog's answer; returns the error to
        /// show (empty when it jumped).
        #[qinvokable]
        fn jump_to(self: Pin<&mut Self>, text: &QString, frames: bool) -> QString;

        /// Adds a bookmark with the title the dialog asked for.
        #[qinvokable]
        fn add_bookmark(self: Pin<&mut Self>, time: f64, title: &QString);

        /// The playing file's bookmarks as JSON (`time`, `title`).
        #[qinvokable]
        fn bookmarks_json(self: &Self) -> QString;

        /// The bookmark dialog: `jump`, `rename` (to `text`), `delete` or
        /// `add` (at the current time) a bookmark.
        #[qinvokable]
        fn bookmark_edit(self: Pin<&mut Self>, op: &QString, index: i32, text: &QString);

        /// The playing file's A-B repeat list as JSON (`start`, `end`,
        /// `title`).
        #[qinvokable]
        fn sections_json(self: &Self) -> QString;

        /// The A-B list dialog: `add` (the current A-B points), `repeat`,
        /// `rename` (to `text`) or `delete` a section.
        #[qinvokable]
        fn section_edit(self: Pin<&mut Self>, op: &QString, index: i32, text: &QString);

        /// The notice's Cancel before shutting down or exiting.
        #[qinvokable]
        fn cancel_countdown(self: Pin<&mut Self>);

        /// The shutdown timer's dialog: fire in `seconds` (`kind` 0 at a
        /// time, 1 after a duration), exiting RVP or powering off.
        #[qinvokable]
        fn set_power_timer(
            self: Pin<&mut Self>,
            kind: i32,
            seconds: f64,
            exit: bool,
            label: &QString,
        );

        /// The Recycle Bin dialog's Yes: the files (JSON list) go there
        /// and the album entries (JSON list) are removed; returns the error
        /// (empty when done).
        #[qinvokable]
        fn recycle(self: Pin<&mut Self>, files: &QString, entries: &QString) -> QString;

        /// The clipboard's text for a purpose (0 open, 1 add to the album,
        /// 2 add below the selected entry).
        #[qinvokable]
        fn paste_text(self: Pin<&mut Self>, purpose: i32, text: &QString);

        /// Load External Audio's file.
        #[qinvokable]
        fn load_external_audio(self: Pin<&mut Self>, path: &QString);

        /// A disc folder or file from its dialog.
        #[qinvokable]
        fn open_disc(self: Pin<&mut Self>, path: &QString, bluray: bool);

        /// A capture device from its dialog.
        #[qinvokable]
        fn open_device(self: Pin<&mut Self>, name: &QString);

        /// The capture devices the system has, as JSON (`name`, `audio`).
        #[qinvokable]
        fn devices_json(self: &Self) -> QString;

        /// A playlist dialog's answer (`rvp_app::UiRequest::ListDialog`).
        #[qinvokable]
        fn list_dialog_answer(self: Pin<&mut Self>, kind: &QString, text: &QString);

        /// A scene of the scene browser was chosen.
        #[qinvokable]
        fn scene_chosen(self: Pin<&mut Self>, time: f64);

        /// The scene browser closed: its pictures are no longer wanted.
        #[qinvokable]
        fn scenes_closed(self: Pin<&mut Self>);

        /// The rectangle of the main window's control bound to a command
        /// (self-test); empty when it is not shown.
        #[qinvokable]
        fn control_rect(self: &Self, command: &QString) -> QRectF;

        /// The favorites as JSON (`path`, `title`, `folder`).
        #[qinvokable]
        fn favorites_json(self: &Self) -> QString;

        /// The favorites' dialog's answer (the whole list as JSON).
        #[qinvokable]
        fn set_favorites(self: Pin<&mut Self>, json: &QString);

        /// Files dropped on the window (one a line): sorted first when the
        /// Playlist page says so, then opened.
        #[qinvokable]
        fn drop_files(self: Pin<&mut Self>, paths: &QString);

        /// The thumbnail core finished pictures (queued from its thread).
        #[qinvokable]
        fn thumbnails_ready(self: Pin<&mut Self>);

        /// The screen the window is on, as `Tools.screen_json` gives it
        /// (M12: the output device's aspect, rotation by aspect ratio).
        #[qinvokable]
        fn set_screen(self: Pin<&mut Self>, json: &QString);

        /// An M12 dialog's answer (`VideoDialogs.qml`): the purpose it was
        /// opened for and the text entered.
        #[qinvokable]
        fn video_dialog_answer(self: Pin<&mut Self>, purpose: &QString, text: &QString);

        /// The skin's spectrum bars move on (a few dozen times a second
        /// while `spectrum_shown`).
        #[qinvokable]
        fn tick_spectrum(self: Pin<&mut Self>);

        /// Keeps the mouse pointer on the window's display while `wanted`
        /// (fullscreen and active) and the setting asks for it (M12).
        #[qinvokable]
        fn confine_cursor(self: Pin<&mut Self>, wanted: bool);

        /// Something only the window can do; see [`super::request`].
        #[qsignal]
        #[cxx_name = "uiRequest"]
        fn ui_request(self: Pin<&mut Self>, kind: i32, argument: i32);

        /// A scene browser's picture arrived (atlas `thumb/scene/INDEX`).
        #[qsignal]
        #[cxx_name = "sceneReady"]
        fn scene_ready(self: Pin<&mut Self>, index: i32);

        /// Chrome items to repaint: the static layer, region indexes
        /// separated by commas, and whether to wait for the next video
        /// frame.
        #[qsignal]
        #[cxx_name = "damaged"]
        fn damaged(self: Pin<&mut Self>, static_layer: bool, regions: QString, synced: bool);

        /// The control panel's window repaints (all of it: it is small).
        #[qsignal]
        #[cxx_name = "panelDamaged"]
        fn panel_damaged(self: Pin<&mut Self>);

        /// One of the skin's other windows repaints, all of it (M9).
        #[qsignal]
        #[cxx_name = "extraDamaged"]
        fn extra_damaged(self: Pin<&mut Self>, index: i32);

        /// The skin's logo repaints (M14, `SkinView.surface` 2).
        #[qsignal]
        #[cxx_name = "logoDamaged"]
        fn logo_damaged(self: Pin<&mut Self>);

        /// Resize the window to this size (a new video at 100 %).
        #[qsignal]
        #[cxx_name = "fitWindow"]
        fn fit_window(self: Pin<&mut Self>, width: i32, height: i32);
    }

    impl cxx_qt::Threading for Player {}
}
