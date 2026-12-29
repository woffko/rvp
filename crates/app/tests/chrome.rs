//! The window's skin logic on a small synthetic skin with a generated atlas
//! (no third-party files): the static layer and dynamic regions, damage
//! after changes, and what mouse input does.

use rvp_app::chrome::{Chrome, Mode};
use rvp_app::playback::SeekHover;
use rvp_app::playlist::{Album, Entry, Playlists, Select};
use rvp_app::pointer::{
    Button, Context, Cursor, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP, Effect, Focus, ListEffect, Modifiers,
    Pointer,
};
use rvp_app::{Action, Bindings, view};
use rvp_engine::{PlayerModel, PropertyId, Value};
use rvp_skin::playlist::ListHit;
use rvp_skin::state::ListScroll;
use rvp_skin::{Image, Rect, Skin, SkinArchive};

fn put(image: &mut Image, rect: Rect, color: [u8; 4]) {
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            let offset = image.offset(x, y).expect("inside atlas");
            image.data_mut()[offset..offset + 4].copy_from_slice(&color);
        }
    }
}

/// 64x64 atlas: bar sprites, two buttons with four states each, a bitmap
/// font, slider parts and a label colour.
fn atlas() -> Vec<u8> {
    let mut image = Image::new(64, 64);
    put(&mut image, Rect::new(0, 0, 30, 10), [40, 40, 40, 255]);
    put(&mut image, Rect::new(30, 0, 30, 10), [90, 90, 90, 255]);
    for (state, grey) in [10_u8, 20, 30, 40].iter().enumerate() {
        let x = i32::try_from(state).expect("small") * 8;
        put(&mut image, Rect::new(x, 10, 8, 8), [*grey, *grey, 200, 255]);
        // Pause: another four states.
        put(&mut image, Rect::new(x, 40, 8, 8), [200, *grey, *grey, 255]);
    }
    for cell in 0..22_u8 {
        put(
            &mut image,
            Rect::new(i32::from(cell) * 2, 20, 2, 2),
            [cell * 10, 100, 100, 255],
        );
    }
    put(&mut image, Rect::new(0, 30, 10, 2), [1, 100, 1, 255]);
    put(&mut image, Rect::new(0, 32, 10, 2), [2, 150, 2, 255]);
    put(&mut image, Rect::new(0, 34, 10, 2), [3, 50, 3, 255]);
    put(&mut image, Rect::new(12, 30, 2, 4), [250, 250, 0, 255]);
    put(&mut image, Rect::new(60, 60, 1, 1), [123, 45, 67, 255]);
    image.encode_png().expect("encode atlas")
}

const VIDEO_SKIN: &str = "<Skin Version='1.0'>
<MainSkinArea Image='Atlas.png'>
<Control>
\t<Static Align='Top' Height='10' ImageLeft='0' ImageTop='0' ImageWidth='30' ImageHeight='10' LeftMargin='4' RightMargin='4' AltImageLeft='30' AltImageTop='0' IsTitleBar='1'>
\t\t<Label CmdID='CMD_TITLE_MESSAGE' ColorX='60' ColorY='60' Left='12' Top='1' Width='-32' Height='8' FontSize='8' />
\t\t<Button Tooltip='Maximize' CmdID='CMD_MAX_WINDOW' Left='-20' Top='1' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Button Tooltip='Restore' CmdID='CMD_RESTORE_WINDOW' Left='-20' Top='1' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Button Tooltip='Exit' CmdID='ID_APP_EXIT' Left='-10' Top='1' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Button Tooltip='Open' CmdID='CMD_POPUP_USER_MENU' UserMenuName='OpenMenu' AltCmdID='CMD_POPUPMENU_SIZE' Left='2' Top='1' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t</Static>
\t<Static Align='Bottom' Height='20' ImageLeft='0' ImageTop='0' ImageWidth='30' ImageHeight='10' LeftMargin='4' RightMargin='4' AltImageLeft='30' AltImageTop='0'>
\t\t<Slider CmdID='CMD_TIMEBAR_CTRL' Left='12' Top='0' Width='-40' Height='4' ImageWidth='10' ImageHeight='2' ImageLeft='0' ImageTop='32' BackImageLeft='0' BackImageTop='30' AltImageLeft='0' AltImageTop='34' ThumbWidth='2' ThumbHeight='4' ThumbImageLeft='12' ThumbImageTop='30' />
\t\t<Slider CmdID='CMD_VOLUME_CTRL' Left='-26' Top='0' Width='20' Height='4' ImageWidth='10' ImageHeight='2' ImageLeft='0' ImageTop='32' BackImageLeft='0' BackImageTop='30' ThumbWidth='2' ThumbHeight='4' ThumbImageLeft='12' ThumbImageTop='30' />
\t\t<PicLabel CmdID='CMD_CURRENTTIME_MESSAGE' Left='12' Top='12' Width='40' Height='2' ImageLeft='0' ImageTop='20' ImageWidth='44' ImageHeight='2' />
\t\t<Button Tooltip='Play< >Open' CmdID='CMD_MEDIA_PLAY' AltCmdID='ID_OPEN_FILE' Left='0' Top='8' Width='8' Height='8' ImageLeft='0' ImageTop='10' HoriCenter='1' />
\t\t<Button Tooltip='Pause' CmdID='CMD_MEDIA_PAUSE' Left='0' Top='8' Width='8' Height='8' ImageLeft='0' ImageTop='40' HoriCenter='1' />
\t\t<Button Tooltip='Page' CmdID='CMD_SELECT_PAGE' PageIndex='2' Left='2' Top='8' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Button Tooltip='Previous< >30 Sec Backward' CmdID='ID_PROCESS_PREV' AltCmdID='ID_PLAYBACK_30SEC_BACK' Left='-20' Top='8' Width='8' Height='8' ImageLeft='0' ImageTop='10' HoriCenter='1' />
\t</Static>
\t<Static Align='Client' Contain='CMD_VIDEO_WINDOW' />
</Control>
</MainSkinArea>
<MainSkinAreaOscInside Image='Atlas.png'>
<Control>
\t<Static Align='Bottom' Height='20' ImageLeft='0' ImageTop='0' ImageWidth='30' ImageHeight='10'>
\t\t<Button CmdID='CMD_MEDIA_PLAY' Left='0' Top='8' Width='8' Height='8' ImageLeft='0' ImageTop='10' HoriCenter='1' />
\t\t<Button CmdID='CMD_MEDIA_PAUSE' Left='0' Top='8' Width='8' Height='8' ImageLeft='0' ImageTop='10' HoriCenter='1' />
\t</Static>
\t<Static Align='Client' Contain='CMD_VIDEO_WINDOW' />
</Control>
</MainSkinAreaOscInside>
<ControlBoxSkinArea Image='Atlas.png' Width='60' Height='40'>
<Control>
\t<Static Align='Client' ImageLeft='0' ImageTop='0' ImageWidth='30' ImageHeight='10'>
\t\t<Button CmdID='ID_CONTROL_BOX_WINDOW' Left='-10' Top='1' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Button CmdID='CMD_SELECT_PAGE' PageIndex='0' Left='2' Top='12' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Button CmdID='CMD_SELECT_PAGE' PageIndex='1' Left='2' Top='22' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Static State='CMD_PAGE_CONTROL' PageIndex='0' Left='20' Top='10' Width='38' Height='28'>
\t\t\t<Button CmdID='ID_AUDIO_EQULIZER' DownFlag='1' Left='0' Top='0' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t\t<Slider CmdID='CMD_EQULIZER_0' Vert='1' Left='12' Top='2' Width='4' Height='21' ImageWidth='2' ImageHeight='10' ImageLeft='0' ImageTop='32' BackImageLeft='0' BackImageTop='30' ThumbWidth='2' ThumbHeight='0' />
\t\t</Static>
\t\t<Static State='CMD_PAGE_CONTROL' PageIndex='1' Left='20' Top='10' Width='38' Height='28'>
\t\t\t<Slider CmdID='CMD_COLOR_OFFSET' Left='0' Top='4' Width='21' Height='4' ImageWidth='10' ImageHeight='2' ImageLeft='0' ImageTop='32' BackImageLeft='0' BackImageTop='30' ThumbWidth='0' ThumbHeight='4' />
\t\t\t<Button CmdID='CMD_COLOR_OFFSET_DEFAULT' Left='24' Top='2' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t</Static>
\t</Static>
</Control>
</ControlBoxSkinArea>
</Skin>
";

const WIDTH: i32 = 200;
const HEIGHT: i32 = 120;

fn chrome() -> Chrome {
    let archive = SkinArchive::from_files(
        "Synthetic",
        [
            ("VideoSkin.xml", VIDEO_SKIN.as_bytes().to_vec()),
            ("atlas.png", atlas()),
        ],
    );
    let skin = Skin::load(archive, "VideoSkin.xml").expect("load synthetic skin");
    assert!(skin.warnings().is_empty(), "{:?}", skin.warnings());
    let mut chrome = Chrome::new(Box::leak(Box::new(skin)));
    chrome.data = view::data_model(&PlayerModel::new(), &Playlists::default(), 100.0);
    chrome.resize(Mode::Window, WIDTH, HEIGHT).expect("layout");
    chrome
}

fn center(chrome: &Chrome, command: &str) -> (i32, i32) {
    let rect = chrome
        .layout()
        .and_then(|placed| placed.find_command(command))
        .expect(command)
        .rect;
    (rect.x + rect.w / 2, rect.y + rect.h / 2)
}

/// The topmost region at a control's centre.
fn region_of(chrome: &Chrome, command: &str) -> usize {
    let (x, y) = center(chrome, command);
    chrome
        .frame()
        .regions
        .iter()
        .rposition(|region| region.contains(x, y))
        .expect("control lies in a region")
}

fn window() -> Context {
    Context {
        width: WIDTH,
        height: HEIGHT,
        movable: true,
        chrome_shown: true,
        panel: false,
        turn_view: false,
        modifiers: Modifiers::default(),
        options: rvp_app::pointer::PointerOptions::default(),
    }
}

fn playing_model(seconds: f64) -> PlayerModel {
    let mut model = PlayerModel::new();
    model.set(PropertyId::Path, Some(Value::Text("/a/film.mkv".into())));
    model.set_loaded_path(Some("/a/film.mkv".into()));
    model.set(PropertyId::IdleActive, Some(Value::Flag(false)));
    model.set(PropertyId::Pause, Some(Value::Flag(false)));
    model.set(PropertyId::Duration, Some(Value::Double(600.0)));
    model.set(PropertyId::TimePos, Some(Value::Double(seconds)));
    model
}

fn show(chrome: &mut Chrome, model: &PlayerModel) -> rvp_app::chrome::Damage {
    chrome.data = view::data_model(model, &Playlists::default(), 100.0);
    view::apply_playback_state(&mut chrome.state, model);
    chrome.refresh()
}

#[test]
fn regions_cover_every_control() {
    let chrome = chrome();
    let frame = chrome.frame();
    let placed = chrome.layout().expect("layout");
    for node in &placed.nodes {
        if node.command().is_some() && node.slot().is_none() {
            assert!(
                frame
                    .regions
                    .iter()
                    .any(|region| { region.intersect(&node.clip) == node.clip }),
                "{:?} at {} is in no region",
                node.command(),
                node.clip
            );
        }
    }
    assert_eq!(
        chrome.video_rect(),
        Rect::new(0, 10, WIDTH, HEIGHT - 30),
        "the video slot lies between the bars"
    );
}

#[test]
fn a_layout_at_the_same_size_repaints_everything() {
    let mut chrome = chrome();
    show(&mut chrome, &playing_model(5.0));
    // The regions stay the same (a playlist view's new row height asks
    // for a layout at the same size).
    let damage = chrome.resize(Mode::Window, WIDTH, HEIGHT).expect("layout");
    assert!(damage.static_layer && damage.regions_changed);
    assert_eq!(damage.regions.len(), chrome.frame().regions.len());
    let damage = show(&mut chrome, &playing_model(6.0));
    assert_eq!(
        damage.regions,
        vec![region_of(&chrome, "CMD_CURRENTTIME_MESSAGE")]
    );
}

#[test]
fn time_changes_repaint_only_their_region() {
    let mut chrome = chrome();
    show(&mut chrome, &playing_model(5.0));
    let damage = show(&mut chrome, &playing_model(5.4));
    // Same second and the seek thumb on the same pixel: nothing to paint.
    assert!(damage.is_empty(), "{damage:?}");
    let damage = show(&mut chrome, &playing_model(6.0));
    assert!(!damage.static_layer);
    assert!(!damage.regions_changed);
    assert_eq!(
        damage.regions,
        vec![region_of(&chrome, "CMD_CURRENTTIME_MESSAGE")]
    );
}

#[test]
fn hover_and_activation() {
    let mut chrome = chrome();
    show(&mut chrome, &PlayerModel::new());
    let element = chrome
        .layout()
        .and_then(|placed| placed.find_command("CMD_MEDIA_PLAY"))
        .expect("play")
        .element
        .id;
    chrome.state.hover = Some(element);
    let damage = chrome.refresh();
    assert_eq!(damage.regions, vec![region_of(&chrome, "CMD_MEDIA_PLAY")]);
    assert!(!damage.static_layer);
    // An inactive window swaps the bar sprites: the static layer and every
    // region over the bars repaint.
    chrome.state.window_active = false;
    let damage = chrome.refresh();
    assert!(damage.static_layer);
    assert!(damage.regions.contains(&region_of(&chrome, "ID_APP_EXIT")));
}

#[test]
fn playing_swaps_play_for_pause_in_the_same_region() {
    let mut chrome = chrome();
    show(&mut chrome, &PlayerModel::new());
    let play_region = region_of(&chrome, "CMD_MEDIA_PLAY");
    let damage = show(&mut chrome, &playing_model(10.0));
    assert!(!damage.regions_changed);
    assert!(damage.regions.contains(&play_region));
    assert!(
        chrome
            .layout()
            .and_then(|placed| placed.find_command("CMD_MEDIA_PAUSE"))
            .is_some()
    );
}

#[test]
fn buttons_act_on_release_over_the_same_button() {
    let mut chrome = chrome();
    let bindings = Bindings::potplayer_defaults();
    let mut pointer = Pointer::default();
    let (x, y) = center(&chrome, "CMD_MEDIA_PLAY");
    assert!(
        pointer
            .press(&mut chrome, window(), x, y, Button::Left)
            .is_empty()
    );
    assert!(chrome.state.pressed.is_some());
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), x, y, Button::Left),
        vec![Effect::Action(Action::PlayPause)]
    );
    assert_eq!(chrome.state.pressed, None);
    // Released elsewhere: cancelled.
    pointer.press(&mut chrome, window(), x, y, Button::Left);
    pointer.moved(&mut chrome, window(), x, y - 40);
    assert_eq!(chrome.state.pressed, None);
    assert!(
        pointer
            .release(&mut chrome, &bindings, window(), x, y - 40, Button::Left)
            .is_empty()
    );
}

#[test]
fn menu_and_page_buttons() {
    let mut chrome = chrome();
    let bindings = Bindings::potplayer_defaults();
    let mut pointer = Pointer::default();
    let (x, y) = center(&chrome, "CMD_POPUP_USER_MENU");
    pointer.press(&mut chrome, window(), x, y, Button::Left);
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), x, y, Button::Left),
        vec![Effect::Popup {
            command: "CMD_POPUP_USER_MENU",
            menu: Some("OpenMenu")
        }]
    );
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), x, y, Button::Right),
        vec![Effect::Popup {
            command: "CMD_POPUPMENU_SIZE",
            menu: None
        }]
    );
    let (x, y) = center(&chrome, "CMD_SELECT_PAGE");
    pointer.press(&mut chrome, window(), x, y, Button::Left);
    assert!(
        pointer
            .release(&mut chrome, &bindings, window(), x, y, Button::Left)
            .is_empty()
    );
    assert_eq!(chrome.state.current_page, 2);
}

#[test]
fn right_click_runs_the_alternative_command_or_opens_the_menu() {
    let mut chrome = chrome();
    let bindings = Bindings::potplayer_defaults();
    let mut pointer = Pointer::default();
    let (x, y) = center(&chrome, "CMD_MEDIA_PLAY");
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), x, y, Button::Right),
        vec![Effect::Action(Action::OpenFiles)]
    );
    let (x, y) = center(&chrome, "ID_PROCESS_PREV");
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), x, y, Button::Right),
        vec![Effect::Action(Action::SeekBackward(
            rvp_app::SeekStep::Medium
        ))]
    );
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), 100, 50, Button::Right),
        vec![Effect::Action(Action::ContextMenu)]
    );
}

#[test]
fn hovering_the_seek_bar_asks_for_its_tooltip() {
    let mut chrome = chrome();
    let mut pointer = Pointer::default();
    let rect = chrome
        .layout()
        .and_then(|placed| placed.find_command("CMD_TIMEBAR_CTRL"))
        .expect("seek bar")
        .rect;
    let x = rect.x + (rect.w - 1) / 2;
    match pointer
        .moved(&mut chrome, window(), x, rect.y + 1)
        .as_slice()
    {
        [Effect::SeekHover(Some(hover))] => {
            assert!((hover.fraction - 0.5).abs() < 0.02, "{hover:?}");
            assert_eq!((hover.x, hover.top, hover.held), (x, rect.y, false));
        }
        other => panic!("{other:?}"),
    }
    // The control's own tooltip gives way to the time.
    assert_eq!(pointer.tooltip, None);
    assert_eq!(
        pointer.moved(&mut chrome, window(), 5, 5),
        vec![Effect::SeekHover(None)]
    );
    assert!(pointer.moved(&mut chrome, window(), 6, 5).is_empty());
    pointer.moved(&mut chrome, window(), x, rect.y + 1);
    assert!(
        pointer.leave(&mut chrome),
        "leaving the window leaves the bar"
    );
}

#[test]
fn sliders_follow_the_pointer() {
    let mut chrome = chrome();
    let mut pointer = Pointer::default();
    let rect = chrome
        .layout()
        .and_then(|placed| placed.find_command("CMD_TIMEBAR_CTRL"))
        .expect("seek bar")
        .rect;
    let y = rect.y + 1;
    assert_eq!(
        pointer.press(&mut chrome, window(), rect.x, y, Button::Left),
        vec![Effect::SeekFraction(0.0)]
    );
    // The time tooltip follows the held bar (M11).
    assert_eq!(
        pointer.moved(&mut chrome, window(), rect.right() + 50, y),
        vec![
            Effect::SeekFraction(1.0),
            Effect::SeekHover(Some(SeekHover {
                fraction: 1.0,
                x: rect.right() - 1,
                top: rect.y,
                held: true
            }))
        ]
    );
    // Let go: the seek bar seeks for good there.
    assert_eq!(
        pointer.release(
            &mut chrome,
            &Bindings::potplayer_defaults(),
            window(),
            rect.right() + 50,
            y,
            Button::Left
        ),
        vec![Effect::SeekRelease(1.0)]
    );
    let rect = chrome
        .layout()
        .and_then(|placed| placed.find_command("CMD_VOLUME_CTRL"))
        .expect("volume")
        .rect;
    let mut pointer = Pointer::default();
    let effects = pointer.press(
        &mut chrome,
        window(),
        rect.x + rect.w / 2,
        rect.y + 1,
        Button::Left,
    );
    assert!(
        matches!(effects.as_slice(), [Effect::VolumeFraction(f)] if (f - 0.5).abs() < 0.06),
        "{effects:?}"
    );
}

/// A button before the seek bar shows by a state of its own, and the bar
/// by another; the bar's width follows the window's.
const DRAG_SKIN: &str = "<Skin Version='1.0'>
<MainSkinArea Image='atlas.png'>
<Control>
\t<Static Align='Client'>
\t\t<Button CmdID='CMD_MEDIA_STOP' State='TEST_EXTRA' Left='0' Top='0' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Slider CmdID='CMD_TIMEBAR_CTRL' State='TEST_BAR' Left='10' Top='20' Width='-60' Height='4' ImageWidth='10' ImageHeight='2' ImageLeft='0' ImageTop='32' BackImageLeft='0' BackImageTop='30' ThumbWidth='2' ThumbHeight='4' ThumbImageLeft='12' ThumbImageTop='30' />
\t</Static>
</Control>
</MainSkinArea>
</Skin>
";

fn drag_chrome(width: i32) -> Chrome {
    let archive = SkinArchive::from_files(
        "Drag",
        [
            ("VideoSkin.xml", DRAG_SKIN.as_bytes().to_vec()),
            ("atlas.png", atlas()),
        ],
    );
    let skin = Skin::load(archive, "VideoSkin.xml").expect("load the skin");
    let mut chrome = Chrome::new(Box::leak(Box::new(skin)));
    chrome.state.flags.insert("TEST_BAR".to_owned());
    chrome.resize(Mode::Window, width, 60).expect("layout");
    chrome
}

fn seek_bar(chrome: &Chrome) -> Option<(usize, Rect)> {
    let placed = chrome.layout()?;
    let node = placed
        .nodes
        .iter()
        .position(|node| node.command() == Some("CMD_TIMEBAR_CTRL"))?;
    Some((node, placed.nodes[node].rect))
}

#[test]
fn a_held_slider_follows_its_element_through_a_new_layout() {
    let mut chrome = drag_chrome(200);
    let ctx = Context {
        width: 200,
        height: 60,
        ..window()
    };
    let mut pointer = Pointer::default();
    let (before, rect) = seek_bar(&chrome).expect("seek bar");
    assert_eq!(rect.w, 130);
    let y = rect.y + 1;
    assert_eq!(
        pointer.press(&mut chrome, ctx, rect.x, y, Button::Left),
        vec![Effect::SeekFraction(0.0)]
    );
    // Under the drag a control before the bar shows: the bar's node is
    // numbered anew, and the drag goes on along the bar.
    chrome.state.flags.insert("TEST_EXTRA".to_owned());
    chrome.refresh();
    let (after, moved) = seek_bar(&chrome).expect("seek bar");
    assert_ne!(before, after);
    assert_eq!(moved, rect);
    let effects = pointer.moved(&mut chrome, ctx, rect.x + 43, y);
    assert!(
        matches!(effects.as_slice(), [Effect::SeekFraction(f), Effect::SeekHover(Some(_))] if (f - 1.0 / 3.0).abs() < 1e-9),
        "{effects:?}"
    );
    // The bar leaves the layout: the drag ends where it was last, and the
    // release does nothing more.
    chrome.state.flags.remove("TEST_BAR");
    chrome.refresh();
    assert!(seek_bar(&chrome).is_none());
    let effects = pointer.moved(&mut chrome, ctx, rect.x + 100, y);
    assert!(
        matches!(effects.as_slice(), [Effect::SeekRelease(f), Effect::SeekHover(None)] if (f - 1.0 / 3.0).abs() < 1e-9),
        "{effects:?}"
    );
    assert_eq!(chrome.state.pressed, None);
    assert!(
        pointer
            .release(
                &mut chrome,
                &Bindings::potplayer_defaults(),
                ctx,
                rect.x + 100,
                y,
                Button::Left
            )
            .is_empty()
    );
}

#[test]
fn a_held_seek_bar_left_with_no_room_keeps_its_left_end() {
    let mut chrome = drag_chrome(200);
    let ctx = Context {
        width: 200,
        height: 60,
        ..window()
    };
    let mut pointer = Pointer::default();
    let (_, rect) = seek_bar(&chrome).expect("seek bar");
    let y = rect.y + 1;
    pointer.press(&mut chrome, ctx, rect.x + 10, y, Button::Left);
    // The window narrows under the drag until the bar has no width.
    chrome.resize(Mode::Window, 70, 60).expect("layout");
    let (_, narrow) = seek_bar(&chrome).expect("seek bar");
    assert_eq!(narrow.w, 0);
    let effects = pointer.moved(&mut chrome, ctx, narrow.x + 5, y);
    assert_eq!(
        effects,
        vec![
            Effect::SeekFraction(0.0),
            Effect::SeekHover(Some(SeekHover {
                fraction: 0.0,
                x: narrow.x,
                top: narrow.y,
                held: true
            }))
        ]
    );
}

#[test]
fn a_drag_on_360_video_turns_the_view() {
    let mut chrome = chrome();
    let bindings = Bindings::potplayer_defaults();
    let mut pointer = Pointer::default();
    let vr = Context {
        turn_view: true,
        ..window()
    };
    pointer.press(&mut chrome, vr, 100, 50, Button::Left);
    assert_eq!(
        pointer.moved(&mut chrome, vr, 110, 47),
        vec![Effect::TurnView { dx: 10, dy: -3 }]
    );
    assert_eq!(
        pointer.moved(&mut chrome, vr, 115, 47),
        vec![Effect::TurnView { dx: 5, dy: 0 }]
    );
    // Not a click when it ends.
    assert!(
        pointer
            .release(&mut chrome, &bindings, vr, 115, 47, Button::Left)
            .is_empty()
    );
}

#[test]
fn title_bar_and_video_drag_move_the_window() {
    let mut chrome = chrome();
    let bindings = Bindings::potplayer_defaults();
    let mut pointer = Pointer::default();
    let (x, y) = center(&chrome, "CMD_TITLE_MESSAGE");
    // The title label is not clickable: the title bar under it is.
    pointer.press(&mut chrome, window(), x, y, Button::Left);
    assert_eq!(
        pointer.moved(&mut chrome, window(), x + 10, y),
        vec![Effect::StartMove]
    );
    pointer.release(&mut chrome, &bindings, window(), x + 10, y, Button::Left);
    assert_eq!(
        pointer.double_click(&mut chrome, &bindings, window(), x, y, Button::Left),
        vec![Effect::Action(Action::MaximizeRestore)]
    );
    assert!(
        pointer
            .release(&mut chrome, &bindings, window(), x, y, Button::Left)
            .is_empty()
    );
    // Dragging the video moves the window and is not a click.
    pointer.press(&mut chrome, window(), 100, 50, Button::Left);
    assert_eq!(
        pointer.moved(&mut chrome, window(), 110, 50),
        vec![Effect::StartMove]
    );
    assert!(
        pointer
            .release(&mut chrome, &bindings, window(), 110, 50, Button::Left)
            .is_empty()
    );
    // A hand's tremble while clicking stays a click: the move starts at
    // Qt's drag distance (10 pixels), not at 4.
    pointer.press(&mut chrome, window(), 100, 50, Button::Left);
    assert!(pointer.moved(&mut chrome, window(), 103, 53).is_empty());
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), 103, 53, Button::Left),
        vec![Effect::Action(Action::PlayPause)]
    );
    // Not while maximized, where a press on the video stays a click
    // however far it travels.
    let maximized = Context {
        movable: false,
        ..window()
    };
    pointer.press(&mut chrome, maximized, 100, 50, Button::Left);
    assert!(pointer.moved(&mut chrome, maximized, 110, 50).is_empty());
    assert_eq!(
        pointer.release(&mut chrome, &bindings, maximized, 130, 60, Button::Left),
        vec![Effect::Action(Action::PlayPause)]
    );
}

/// M14's Mouse page options: only the title bar moves the window, drags
/// with modifiers adjust the picture or the subtitles, and the wheel with
/// X1 held is a gesture of its own whose button click is left out.
#[test]
fn mouse_page_options_change_drags_and_the_wheel() {
    use rvp_app::pointer::{DragKind, Modifiers, PointerOptions};
    let mut chrome = chrome();
    let mut bindings = Bindings::potplayer_defaults();
    let mut pointer = Pointer::default();
    let options = PointerOptions {
        drag_title_only: true,
        drag_picture: true,
        drag_subtitles: true,
        x_wheel: true,
    };
    let ctx = Context {
        options,
        ..window()
    };
    // The video no longer moves the window; the title bar still does.
    pointer.press(&mut chrome, ctx, 100, 50, Button::Left);
    assert!(pointer.moved(&mut chrome, ctx, 110, 50).is_empty());
    pointer.release(&mut chrome, &bindings, ctx, 110, 50, Button::Left);
    let (x, y) = center(&chrome, "CMD_TITLE_MESSAGE");
    pointer.press(&mut chrome, ctx, x, y, Button::Left);
    assert_eq!(
        pointer.moved(&mut chrome, ctx, x + 10, y),
        vec![Effect::StartMove]
    );
    pointer.release(&mut chrome, &bindings, ctx, x + 10, y, Button::Left);
    // Alt pans, Ctrl zooms, Shift stretches, Ctrl+Alt moves subtitles.
    for (modifiers, kind) in [
        (
            Modifiers {
                alt: true,
                ..Modifiers::default()
            },
            DragKind::Pan,
        ),
        (
            Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
            DragKind::Zoom,
        ),
        (
            Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            DragKind::Stretch,
        ),
        (
            Modifiers {
                ctrl: true,
                alt: true,
                ..Modifiers::default()
            },
            DragKind::Subtitles,
        ),
    ] {
        let held = Context { modifiers, ..ctx };
        pointer.press(&mut chrome, held, 100, 50, Button::Left);
        let effects = pointer.moved(&mut chrome, held, 110, 40);
        assert_eq!(effects.len(), 1, "{kind:?}");
        let Effect::Adjust { kind: got, dx, dy } = effects[0] else {
            panic!("{effects:?}");
        };
        assert_eq!(got, kind);
        assert!(dx > 0.0 && dy < 0.0, "{dx} {dy}");
        // Not a click when it ends.
        assert!(
            pointer
                .release(&mut chrome, &bindings, held, 110, 40, Button::Left)
                .is_empty()
        );
    }
    // The wheel with X1 held: its own gesture, and no X1 click after it.
    bindings.mouse.insert(
        rvp_app::MouseGesture::X1WheelUp,
        Action::SeekForward(rvp_app::SeekStep::Short),
    );
    pointer.press(&mut chrome, ctx, 100, 50, Button::Back);
    assert_eq!(
        pointer.wheel(&chrome, &bindings, ctx, (100, 50), 120),
        vec![Effect::Action(Action::SeekForward(
            rvp_app::SeekStep::Short
        ))]
    );
    assert!(
        pointer
            .release(&mut chrome, &bindings, ctx, 100, 50, Button::Back)
            .is_empty()
    );
    // Without the option the wheel is the plain one.
    pointer.press(&mut chrome, window(), 100, 50, Button::Back);
    assert_eq!(
        pointer.wheel(&chrome, &bindings, window(), (100, 50), 120),
        vec![Effect::Action(Action::VolumeUp)]
    );
}

#[test]
fn video_clicks_follow_the_mouse_bindings() {
    let mut chrome = chrome();
    let bindings = Bindings::potplayer_defaults();
    let mut pointer = Pointer::default();
    pointer.press(&mut chrome, window(), 100, 50, Button::Left);
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), 100, 50, Button::Left),
        vec![Effect::Action(Action::PlayPause)]
    );
    // The second click of a double click undoes play/pause, then goes
    // fullscreen; its release does nothing.
    pointer.press(&mut chrome, window(), 100, 50, Button::Left);
    assert_eq!(
        pointer.double_click(&mut chrome, &bindings, window(), 100, 50, Button::Left),
        vec![
            Effect::Action(Action::PlayPause),
            Effect::Action(Action::ToggleFullscreen)
        ]
    );
    assert!(
        pointer
            .release(&mut chrome, &bindings, window(), 100, 50, Button::Left)
            .is_empty()
    );
    // Middle click and the side buttons.
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), 100, 50, Button::Middle),
        vec![Effect::Action(Action::ToggleFullscreen)]
    );
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), 100, 50, Button::Forward),
        vec![Effect::Action(Action::SeekForward(
            rvp_app::SeekStep::Short
        ))]
    );
    // A left click on an empty part of a bar does nothing (video area only).
    pointer.press(&mut chrome, window(), 60, 117, Button::Left);
    assert!(
        pointer
            .release(&mut chrome, &bindings, window(), 60, 117, Button::Left)
            .is_empty()
    );
}

#[test]
fn edges_resize_and_show_resize_cursors() {
    let mut chrome = chrome();
    let mut pointer = Pointer::default();
    assert_eq!(
        pointer.press(&mut chrome, window(), 1, 60, Button::Left),
        vec![Effect::StartResize(EDGE_LEFT)]
    );
    pointer.moved(&mut chrome, window(), 1, 60);
    assert_eq!(pointer.cursor, rvp_app::pointer::Cursor::SizeHorizontal);
    let (x, y) = center(&chrome, "ID_APP_EXIT");
    pointer.moved(&mut chrome, window(), x, y);
    assert_eq!(pointer.cursor, rvp_app::pointer::Cursor::Arrow);
    assert_eq!(pointer.tooltip, Some("Exit"));
}

#[test]
fn buttons_that_reach_into_the_edges_take_their_whole_picture() {
    let mut chrome = chrome();
    let mut pointer = Pointer::default();
    let bindings = Bindings::potplayer_defaults();
    let close = chrome
        .layout()
        .and_then(|placed| placed.find_command("ID_APP_EXIT"))
        .expect("Close")
        .rect;
    // A pixel below the top edge and two from the right one: most of it
    // lies in the border and the corner.
    assert_eq!(close, Rect::new(190, 1, 8, 8));
    for y in close.y..close.bottom() {
        for x in close.x..close.right() {
            pointer.moved(&mut chrome, window(), x, y);
            assert_eq!(pointer.cursor, rvp_app::pointer::Cursor::Arrow, "{x},{y}");
            assert!(
                pointer
                    .press(&mut chrome, window(), x, y, Button::Left)
                    .is_empty(),
                "{x},{y}"
            );
            assert_eq!(
                pointer.release(&mut chrome, &bindings, window(), x, y, Button::Left),
                vec![Effect::Action(Action::Exit)],
                "{x},{y}"
            );
        }
    }
    // Around it the corner still resizes.
    for (x, y) in [(199, 0), (198, 5), (190, 0)] {
        assert_eq!(
            pointer.press(&mut chrome, window(), x, y, Button::Left),
            vec![Effect::StartResize(EDGE_RIGHT | EDGE_TOP)],
            "{x},{y}"
        );
    }
    // Hidden bars (Skins > "Auto hide main skin") leave the edge alone.
    let hidden = Context {
        chrome_shown: false,
        ..window()
    };
    assert_eq!(
        pointer.press(&mut chrome, hidden, 195, 2, Button::Left),
        vec![Effect::StartResize(EDGE_RIGHT | EDGE_TOP)]
    );
}

#[test]
fn a_button_replaced_while_it_is_pressed_still_clicks() {
    let mut chrome = chrome();
    let mut pointer = Pointer::default();
    let bindings = Bindings::potplayer_defaults();
    let (x, y) = center(&chrome, "CMD_MEDIA_PLAY");
    pointer.press(&mut chrome, window(), x, y, Button::Left);
    // Playback starts meanwhile (a click before this one, answered late):
    // Pause takes Play's place.
    show(&mut chrome, &playing_model(10.0));
    assert!(
        chrome
            .layout()
            .is_some_and(|placed| placed.find_command("CMD_MEDIA_PLAY").is_none())
    );
    assert_eq!(
        pointer.release(&mut chrome, &bindings, window(), x, y, Button::Left),
        vec![Effect::Action(Action::PlayPause)]
    );
    // Let go elsewhere it is no click.
    pointer.press(&mut chrome, window(), x, y, Button::Left);
    assert!(
        pointer
            .release(&mut chrome, &bindings, window(), 100, 50, Button::Left)
            .is_empty()
    );
}

#[test]
fn fullscreen_uses_the_overlay_bars() {
    let mut chrome = chrome();
    let bindings = Bindings::potplayer_defaults();
    chrome
        .resize(Mode::Fullscreen, WIDTH, HEIGHT)
        .expect("overlay layout");
    assert_eq!(chrome.video_rect(), Rect::new(0, 0, WIDTH, HEIGHT));
    // The bars lie over the video: a video slot there is neither a bar
    // (the pointer over the video would show the bars) nor black.
    assert_eq!(chrome.bar_rects(), vec![Rect::new(0, 100, WIDTH, 20)]);
    let frame = chrome.frame();
    assert!(
        !frame.list.ops.iter().any(|op| matches!(
            op,
            rvp_skin::paint::Op::Fill { rect, .. } if rect.intersect(&Rect::new(0, 0, WIDTH, 100)).w > 0
        )),
        "something covers the video: {:?}",
        frame.list.ops
    );
    let (x, y) = center(&chrome, "CMD_MEDIA_PLAY");
    let mut pointer = Pointer::default();
    let shown = Context {
        movable: false,
        ..window()
    };
    pointer.press(&mut chrome, shown, x, y, Button::Left);
    assert_eq!(
        pointer.release(&mut chrome, &bindings, shown, x, y, Button::Left),
        vec![Effect::Action(Action::PlayPause)]
    );
    // Bars hidden: the same spot is video.
    let hidden = Context {
        chrome_shown: false,
        ..shown
    };
    assert_eq!(
        pointer.double_click(&mut chrome, &bindings, hidden, x, y, Button::Left),
        vec![Effect::Action(Action::ToggleFullscreen)]
    );
}

#[test]
fn the_control_panel_has_its_own_window_pages_and_sliders() {
    let mut chrome = chrome();
    let skin = chrome.skin();
    assert_eq!(Mode::ControlBox.area_size(skin), Some((60, 40)));
    assert_eq!(Mode::Window.area_size(skin), None);
    chrome.resize(Mode::ControlBox, 60, 40).expect("layout");
    let bindings = Bindings::potplayer_defaults();
    let panel = Context {
        width: 60,
        height: 40,
        panel: true,
        turn_view: false,
        ..window()
    };
    let mut pointer = Pointer::default();
    // Page 0: the equalizer's band reads the pointer from the bottom up.
    let slider = chrome
        .layout()
        .and_then(|placed| placed.find_command("CMD_EQULIZER_0"))
        .expect("band slider")
        .rect;
    assert_eq!(slider, Rect::new(32, 12, 4, 21));
    assert_eq!(
        pointer.press(&mut chrome, panel, 33, slider.bottom() - 1, Button::Left),
        vec![Effect::Slider {
            command: "CMD_EQULIZER_0",
            fraction: 0.0
        }]
    );
    assert_eq!(
        pointer.moved(&mut chrome, panel, 40, slider.y + 5),
        vec![Effect::Slider {
            command: "CMD_EQULIZER_0",
            fraction: 0.75
        }]
    );
    assert_eq!(
        pointer.release(
            &mut chrome,
            &bindings,
            panel,
            40,
            slider.y - 3,
            Button::Left
        ),
        vec![Effect::Slider {
            command: "CMD_EQULIZER_0",
            fraction: 1.0
        }]
    );
    assert_eq!(chrome.toggle_commands(), vec!["ID_AUDIO_EQULIZER"]);
    // The second page button shows the colour page.
    pointer.press(&mut chrome, panel, 5, 25, Button::Left);
    assert!(
        pointer
            .release(&mut chrome, &bindings, panel, 5, 25, Button::Left)
            .is_empty()
    );
    assert_eq!(chrome.state.current_page, 1);
    chrome.refresh();
    assert!(chrome.toggle_commands().is_empty());
    let (x, y) = center(&chrome, "CMD_COLOR_OFFSET");
    assert_eq!(
        pointer.press(&mut chrome, panel, x, y, Button::Left),
        vec![Effect::Slider {
            command: "CMD_COLOR_OFFSET",
            fraction: 0.5
        }]
    );
    pointer.release(&mut chrome, &bindings, panel, x, y, Button::Left);
    let (x, y) = center(&chrome, "CMD_COLOR_OFFSET_DEFAULT");
    pointer.press(&mut chrome, panel, x, y, Button::Left);
    assert_eq!(
        pointer.release(&mut chrome, &bindings, panel, x, y, Button::Left),
        vec![Effect::Action(Action::Color(
            rvp_app::video::ColorChange::Reset(rvp_app::video::ColorKind::Brightness)
        ))]
    );
    // The close button hides the panel.
    let (x, y) = center(&chrome, "ID_CONTROL_BOX_WINDOW");
    pointer.press(&mut chrome, panel, x, y, Button::Left);
    assert_eq!(
        pointer.release(&mut chrome, &bindings, panel, x, y, Button::Left),
        vec![Effect::Action(Action::ControlPanel)]
    );
    // No resize border: the corner moves the panel like its background,
    // and a right click is no gesture there.
    assert!(
        pointer
            .press(&mut chrome, panel, 1, 1, Button::Left)
            .is_empty()
    );
    assert!(pointer.moved(&mut chrome, panel, 9, 1).is_empty());
    assert_eq!(
        pointer.moved(&mut chrome, panel, 11, 1),
        vec![Effect::StartMove]
    );
    pointer.release(&mut chrome, &bindings, panel, 11, 1, Button::Left);
    pointer.press(&mut chrome, panel, 15, 30, Button::Right);
    assert!(
        pointer
            .release(&mut chrome, &bindings, panel, 15, 30, Button::Right)
            .is_empty()
    );
}

#[test]
fn fullscreen_bars_leave_the_video_slot_out() {
    let mut chrome = chrome();
    assert!(chrome.bars().is_empty(), "the window has a video slot");
    chrome
        .resize(Mode::Fullscreen, WIDTH, HEIGHT)
        .expect("layout");
    // The control bar, not the client part that holds the video.
    assert_eq!(chrome.bars(), vec![Rect::new(0, HEIGHT - 20, WIDTH, 20)]);
}

/// Controls as RVP builds them from a VLC theme (M9): a title bar with its
/// own double click, a guarded toggle, and two stacked buttons that take
/// the pointer where their pictures are opaque.
const VLC_SKIN: &str = "<Skin Version='1.0'>
<MainSkinArea Image='atlas.png' Width='100' Height='60'>
<Control>
\t<Static Align='Client'>
\t\t<Static Left='0' Top='0' Width='100' Height='10' IsTitleBar='1' RvpDoubleCmd='RVP:toggle-fullscreen' ImageLeft='0' ImageTop='0' ImageWidth='30' ImageHeight='10' />
\t\t<Button CmdID='RVP:toggle-equalizer' RvpUnless='VLCX:0' Left='20' Top='20' Width='8' Height='8' ImageLeft='0' ImageTop='10' />
\t\t<Button CmdID='RVP:next' RvpHit='alpha' Left='20' Top='40' Width='16' Height='8' ImageLeft='0' ImageTop='10' ImageWidth='16' ImageHeight='8' />
\t\t<Button CmdID='RVP:previous' RvpHit='alpha' Image='holes.png' Left='20' Top='40' Width='16' Height='8' ImageLeft='0' ImageTop='0' ImageWidth='16' ImageHeight='8' />
\t</Static>
</Control>
</MainSkinArea>
</Skin>
";

#[test]
fn vlc_controls_take_their_own_clicks() {
    // Three button states of 16x8, each opaque in its left half only.
    let mut holes = Image::new(48, 8);
    for state in 0..3 {
        put(&mut holes, Rect::new(state * 16, 0, 8, 8), [200, 0, 0, 255]);
    }
    let mut atlas = Image::new(64, 32);
    put(&mut atlas, Rect::new(0, 0, 64, 32), [90, 90, 90, 255]);
    let archive = SkinArchive::from_files(
        "VLC",
        [
            ("VideoSkin.xml", VLC_SKIN.as_bytes().to_vec()),
            ("atlas.png", atlas.encode_png().expect("png")),
            ("holes.png", holes.encode_png().expect("png")),
        ],
    );
    let skin = Skin::load(archive, "VideoSkin.xml").expect("load the skin");
    let mut chrome = Chrome::new(Box::leak(Box::new(skin)));
    chrome.resize(Mode::Window, 100, 60).expect("layout");
    let ctx = Context {
        width: 100,
        height: 60,
        ..window()
    };
    let bindings = Bindings::potplayer_defaults();
    let mut pointer = Pointer::default();
    let action = |name| Action::from_name(name).expect(name);
    let mut click = |chrome: &mut Chrome, x, y| {
        pointer.press(chrome, ctx, x, y, Button::Left);
        pointer.release(chrome, &bindings, ctx, x, y, Button::Left)
    };
    // The upper button's opaque half, then its hole over the lower one.
    assert_eq!(
        click(&mut chrome, 22, 44),
        vec![Effect::Action(action("previous"))]
    );
    assert_eq!(
        click(&mut chrome, 32, 44),
        vec![Effect::Action(action("next"))]
    );
    // `equalizer.enable()` does nothing while the equalizer is on.
    assert_eq!(
        click(&mut chrome, 24, 24),
        vec![Effect::Action(action("toggle-equalizer"))]
    );
    chrome.state.flags.insert("VLCX:0".to_owned());
    assert!(click(&mut chrome, 24, 24).is_empty());
    // The title bar's double click runs the theme's action.
    assert_eq!(
        Pointer::default().double_click(&mut chrome, &bindings, ctx, 50, 5, Button::Left),
        vec![Effect::Action(action("toggle-fullscreen"))]
    );
}

/// A skin that is all playlist panel, with three albums and more entries
/// than fit.
fn playlist_chrome() -> Chrome {
    let markup = "<Skin Version='1.0'>
<MainSkinArea Image='Atlas.png'>
<Control>
\t<Static Align='Client' Contain='CMD_PLAY_LIST_ALBUM_TAB' />
</Control>
</MainSkinArea>
</Skin>
";
    let archive = SkinArchive::from_files(
        "Playlist",
        [
            ("VideoSkin.xml", markup.as_bytes().to_vec()),
            ("atlas.png", atlas()),
        ],
    );
    let skin = Skin::load(archive, "VideoSkin.xml").expect("load the playlist skin");
    let mut chrome = Chrome::new(Box::leak(Box::new(skin)));
    let mut lists = Playlists::default();
    for name in ["Second", "Third"] {
        lists.albums.push(Album::new(name));
    }
    lists.albums[0].entries = (0..100)
        .map(|index| Entry::new(&format!("/films/{index}.mkv")))
        .collect();
    chrome.data = view::data_model(&PlayerModel::new(), &lists, 100.0);
    chrome.resize(Mode::Window, 400, 300).expect("layout");
    chrome
}

/// The middle of what the playlist panel has of this kind.
fn list_point(chrome: &Chrome, wanted: ListHit) -> (i32, i32) {
    let geometry = chrome.list_geometry().expect("a playlist panel");
    let mut points = (0..300)
        .flat_map(|y| (0..400).map(move |x| (x, y)))
        .filter(|&(x, y)| rvp_skin::playlist::hit(&geometry, 100, x, y) == Some(wanted));
    let (left, top) = points.next().expect("shown");
    let (right, bottom) = points.next_back().unwrap_or((left, top));
    (i32::midpoint(left, right), i32::midpoint(top, bottom))
}

#[test]
fn two_quick_clicks_in_the_playlist_act_twice() {
    let mut chrome = playlist_chrome();
    let bindings = Bindings::potplayer_defaults();
    let ctx = Context {
        width: 400,
        height: 300,
        ..window()
    };
    for (what, effect) in [
        (ListHit::ScrollDown, ListEffect::ScrollBy(1)),
        (ListHit::TabDelete(0), ListEffect::DeleteAlbum(0)),
    ] {
        let (x, y) = list_point(&chrome, what);
        let mut pointer = Pointer::default();
        // As Qt reports two quick clicks: press, release, press, double
        // click, release.
        let mut effects = pointer.press(&mut chrome, ctx, x, y, Button::Left);
        effects.extend(pointer.release(&mut chrome, &bindings, ctx, x, y, Button::Left));
        effects.extend(pointer.press(&mut chrome, ctx, x, y, Button::Left));
        effects.extend(pointer.double_click(&mut chrome, &bindings, ctx, x, y, Button::Left));
        effects.extend(pointer.release(&mut chrome, &bindings, ctx, x, y, Button::Left));
        let done = effects
            .iter()
            .filter(|&&done| done == Effect::List(effect))
            .count();
        assert_eq!(done, 2, "{what:?}: {effects:?}");
    }
}

#[test]
fn a_tremble_on_a_playlist_row_is_no_drag() {
    let mut chrome = playlist_chrome();
    let bindings = Bindings::potplayer_defaults();
    let ctx = Context {
        width: 400,
        height: 300,
        ..window()
    };
    chrome.data.playlist.selected = [1, 2].into_iter().collect();
    let (x, y) = list_point(&chrome, ListHit::Row(1));
    let mut pointer = Pointer::default();
    pointer.press(&mut chrome, ctx, x, y, Button::Left);
    assert!(pointer.moved(&mut chrome, ctx, x, y + 6).is_empty());
    // Still a click: it leaves this row alone selected.
    assert_eq!(
        pointer.release(&mut chrome, &bindings, ctx, x, y + 6, Button::Left),
        vec![Effect::List(ListEffect::Select {
            index: 1,
            how: Select::Only,
        })]
    );
    pointer.press(&mut chrome, ctx, x, y, Button::Left);
    assert!(matches!(
        pointer.moved(&mut chrome, ctx, x, y + 40)[..],
        [Effect::List(ListEffect::DropMarker(Some(_)))]
    ));
    assert!(matches!(
        pointer.release(&mut chrome, &bindings, ctx, x, y + 40, Button::Left)[..],
        [
            Effect::List(ListEffect::DropMarker(None)),
            Effect::List(ListEffect::MoveBefore(_))
        ]
    ));
}

#[test]
fn the_list_never_starts_past_its_last_page() {
    let mut chrome = playlist_chrome();
    let shown = |chrome: &Chrome| {
        let geometry = chrome.list_geometry().expect("a playlist panel");
        (
            geometry.first,
            geometry.visible,
            geometry.scrollbar.is_some(),
        )
    };
    chrome.data.playlist.scroll = ListScroll::Entry(95);
    let (first, visible, _) = shown(&chrome);
    assert_eq!(first, 100 - visible);
    // Entries went: the rows before them come into view.
    chrome.data.playlist.entries.truncate(visible + 3);
    chrome.data.playlist.scroll = ListScroll::Entry(visible + 1);
    assert_eq!(shown(&chrome), (3, visible, true));
    chrome.data.playlist.entries.truncate(4);
    assert_eq!(shown(&chrome), (0, visible, false));
}

#[test]
fn the_shown_albums_tab_is_in_view() {
    let mut chrome = playlist_chrome();
    let mut lists = Playlists::default();
    for index in 1..12 {
        lists.albums.push(Album::new(&format!("Album {index}")));
    }
    let bindings = Bindings::potplayer_defaults();
    let ctx = Context {
        width: 400,
        height: 300,
        ..window()
    };
    for shown in 0..lists.albums.len() {
        lists.shown = shown;
        chrome.data = view::data_model(&PlayerModel::new(), &lists, 100.0);
        let geometry = chrome.list_geometry().expect("a playlist panel");
        let (tab, clip) = (geometry.tabs[shown], geometry.tabs_clip);
        assert_eq!(
            tab.intersect(&clip),
            tab,
            "album {shown}: {tab:?} in {clip:?}"
        );
        // The first albums stay where they are.
        assert!(shown > 1 || geometry.tabs[0].x == geometry.tab_bar.x);
        // The menu of a tab is about its album.
        if shown > 0 {
            let (x, y) = list_point(&chrome, ListHit::Tab(shown - 1));
            assert_eq!(
                Pointer::default().release(&mut chrome, &bindings, ctx, x, y, Button::Right),
                vec![
                    Effect::Focus(Focus::Playlist),
                    Effect::List(ListEffect::ShowAlbum(shown - 1)),
                    Effect::List(ListEffect::Menu),
                ]
            );
        }
    }
}

/// No tab moves away under a click: the second press of a double click and
/// a right click after a left one meet the same album.
#[test]
fn a_click_on_a_tab_in_view_moves_none() {
    let mut chrome = playlist_chrome();
    let mut lists = Playlists::default();
    for index in 1..12 {
        lists.albums.push(Album::new(&format!("Album {index}")));
    }
    let mut show = |chrome: &mut Chrome, album: usize| {
        lists.shown = album;
        let mut data = view::data_model(&PlayerModel::new(), &lists, 100.0);
        // As the window gives it.
        data.playlist.first_tab = chrome.first_tab();
        chrome.data = data;
        chrome.list_geometry().expect("a playlist panel")
    };
    let geometry = show(&mut chrome, 8);
    let whole =
        |album: usize| geometry.tabs[album].intersect(&geometry.tabs_clip) == geometry.tabs[album];
    let in_view: Vec<usize> = (0..12).filter(|&album| whole(album)).collect();
    assert!(in_view.len() > 2 && in_view.ends_with(&[8]), "{in_view:?}");
    for &album in &in_view {
        assert_eq!(
            show(&mut chrome, album).tabs,
            geometry.tabs,
            "album {album}"
        );
    }
    // One beside them comes into view by one tab.
    let left = show(&mut chrome, in_view[0] - 1);
    assert_eq!(left.first_tab, in_view[0] - 1);
}

/// A docked playlist with a divider, in a window of 400 x 300.
fn divided_chrome() -> Chrome {
    let markup = "<Skin Version='1.0'>
<MainSkinArea Image='Atlas.png'>
<Control>
\t<Static Align='Right' Contain='CMD_PLAYLIST_TOGGLE' Width='1' ConstSize='100' />
\t<Static Align='Right' Contain='CMD_PLAYLIST_TOGGLE' Width='6' IsSplitter='1' MinSplitterSizeLT='120' MinSplitterSizeRB='86' />
\t<Static Align='Client' Contain='CMD_VIDEO_WINDOW' />
</Control>
</MainSkinArea>
<PlaylistSkinArea Image='Atlas.png'>
<Control><Static Align='Client' Contain='CMD_PLAY_LIST_ALBUM_TAB' /></Control>
</PlaylistSkinArea>
</Skin>
";
    let archive = SkinArchive::from_files(
        "Divided",
        [
            ("VideoSkin.xml", markup.as_bytes().to_vec()),
            ("atlas.png", atlas()),
        ],
    );
    let skin = Skin::load(archive, "VideoSkin.xml").expect("load the skin");
    let mut chrome = Chrome::new(Box::leak(Box::new(skin)));
    chrome.resize(Mode::Window, 400, 300).expect("layout");
    chrome
}

/// A drag of the divider beside the playlist changes the list's width, and
/// never moves the window.
#[test]
fn the_divider_resizes_the_playlist() {
    let mut chrome = divided_chrome();
    assert!(chrome.has_list_slot());
    // The room beside the list is no limit of this skin's.
    assert_eq!(chrome.least_width(), 106);
    let bindings = Bindings::potplayer_defaults();
    let ctx = Context {
        width: 400,
        height: 300,
        ..window()
    };
    let mut pointer = Pointer::default();
    pointer.moved(&mut chrome, ctx, 296, 150);
    assert_eq!(pointer.cursor, Cursor::SizeHorizontal);
    // A click changes nothing.
    assert!(
        pointer
            .press(&mut chrome, ctx, 296, 150, Button::Left)
            .is_empty()
    );
    assert!(
        pointer
            .release(&mut chrome, &bindings, ctx, 296, 150, Button::Left)
            .is_empty()
    );
    assert_eq!(chrome.state.list_width, None);
    // Whichever button ends the drag, the width is kept.
    for (button, to, width) in [(Button::Left, 256, 140), (Button::Right, 226, 170)] {
        let list = chrome.layout().and_then(rvp_skin::Layout::list_width);
        let x = 400 - list.expect("the list") - 4;
        pointer.press(&mut chrome, ctx, x, 150, Button::Left);
        assert_eq!(
            pointer.moved(&mut chrome, ctx, to, 150),
            vec![Effect::ListWidth { released: false }]
        );
        chrome.resize(Mode::Window, 400, 300).expect("layout");
        assert_eq!(
            chrome.layout().and_then(rvp_skin::Layout::list_width),
            Some(width)
        );
        // The divider stays under the pointer: nothing more to do.
        assert!(pointer.moved(&mut chrome, ctx, to, 150).is_empty());
        assert_eq!(
            pointer.release(&mut chrome, &bindings, ctx, to, 150, button),
            vec![Effect::ListWidth { released: true }]
        );
    }
    // The window may get as narrow as the list's least leaves it.
    assert_eq!(chrome.least_width(), 86);
}

/// The thumb stays under the pointer that takes it, and a slider with a
/// middle has it.
#[test]
fn a_sliders_thumb_stays_under_the_pointer() {
    let mut chrome = chrome();
    let rect = chrome
        .layout()
        .and_then(|placed| placed.find_command("CMD_VOLUME_CTRL"))
        .expect("volume")
        .rect;
    let mut at =
        |x: i32| match Pointer::default().press(&mut chrome, window(), x, rect.y + 1, Button::Left)
            [..]
        {
            [Effect::VolumeFraction(fraction)] => fraction,
            ref other => panic!("{other:?}"),
        };
    // 20 wide with a thumb of 2: the thumb's middle runs from 1 to 19.
    assert!(at(rect.x).abs() < 1e-9);
    assert!((at(rect.x + 10) - 0.5).abs() < 1e-9);
    assert!((at(rect.x + 19) - 1.0).abs() < 1e-9);
}

/// A thumb of one pixel (BlackSpace's volume) has no middle to take: the
/// slider's first and last pixel are its ends.
#[test]
fn a_thin_thumb_reaches_both_ends() {
    let markup = VIDEO_SKIN.replace("ThumbWidth='2'", "ThumbWidth='1'");
    let archive = SkinArchive::from_files(
        "Thin",
        [
            ("VideoSkin.xml", markup.into_bytes()),
            ("atlas.png", atlas()),
        ],
    );
    let skin = Skin::load(archive, "VideoSkin.xml").expect("load the skin");
    let mut chrome = Chrome::new(Box::leak(Box::new(skin)));
    chrome.resize(Mode::Window, WIDTH, HEIGHT).expect("layout");
    let rect = chrome
        .layout()
        .and_then(|placed| placed.find_command("CMD_VOLUME_CTRL"))
        .expect("volume")
        .rect;
    for (x, end) in [(rect.x, 0.0), (rect.right() - 1, 1.0)] {
        assert_eq!(
            Pointer::default().press(&mut chrome, window(), x, rect.y + 1, Button::Left),
            vec![Effect::VolumeFraction(end)]
        );
    }
}

#[test]
fn a_touchpads_small_turns_add_up_to_a_step() {
    let mut pointer = Pointer::default();
    // A wheel's notch is a step at once, a fast turn's too.
    assert_eq!(pointer.wheel_step(120), 120);
    assert_eq!(pointer.wheel_step(-240), -120);
    // Its sideways parts, with no turn of their own, take nothing back.
    let steps: Vec<i32> = [30, 0, 30, 30, 0, 30, 30, 30, 30, 30]
        .into_iter()
        .map(|part| pointer.wheel_step(part))
        .collect();
    assert_eq!(steps, [0, 0, 0, 0, 0, 120, 0, 0, 0, 120]);
    // The other way begins anew.
    assert_eq!(pointer.wheel_step(100), 0);
    assert_eq!(pointer.wheel_step(-30), 0);
    assert_eq!(pointer.wheel_step(-90), -120);
}
