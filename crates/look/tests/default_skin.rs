//! RVP Default as RVP draws it: the archive loads without warnings, its
//! layout matches the geometry snapshots, and its renders match the golden
//! images at three window sizes, for the control panel's pages, for the
//! fullscreen bars and in two colour themes of Skins > Color Themes >
//! Customize (M14). The art is RVP's own, so the snapshots and golden
//! images are committed (`tests/snapshots`, `tests/golden`); `RVP_BLESS=1`
//! rewrites them after a deliberate change. Renders carry no text: they
//! use no fonts, so they do not depend on the fonts of the machine.

use std::path::PathBuf;

use rvp_look::skin;
use rvp_skin::compare::flatten;
use rvp_skin::demo::{self, Demo};
use rvp_skin::hit::{Hit, hit_test};
use rvp_skin::layout::{Kind, Node};
use rvp_skin::theme::Tint;
use rvp_skin::{Fonts, Image, Skin, SkinArchive, UiState, layout, render_area};

const SIZES: [(i32, i32); 3] = [(960, 540), (1280, 720), (1920, 1080)];
const PANEL: (i32, i32) = (320, 178);
/// The largest difference of a colour channel two renders of the same
/// skin may show: drawing on another system can round a pixel apart.
const TOLERANCE: u8 = 3;

fn built() -> Skin {
    let bytes = skin::dsf().expect("RVP Default builds");
    let archive = SkinArchive::from_zip_bytes(skin::NAME, bytes).expect("a readable archive");
    Skin::load(archive, "VideoSkin.xml").expect("RVP Default loads")
}

fn preview() -> Demo {
    demo::parse(include_str!("demo.txt")).expect("demo content")
}

fn path(folder: &str, name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(folder)
        .join(name)
}

fn bless() -> bool {
    std::env::var_os("RVP_BLESS").is_some()
}

/// Every layout the tests check: (name, area, width, height, page).
fn views() -> Vec<(String, &'static str, i32, i32, i32)> {
    let mut views: Vec<(String, &'static str, i32, i32, i32)> = SIZES
        .iter()
        .map(|&(w, h)| (format!("main-{w}x{h}"), "MainSkinArea", w, h, 0))
        .collect();
    views.push((
        "fullscreen-1280x720".to_owned(),
        "MainSkinAreaOscInside",
        1280,
        720,
        0,
    ));
    for page in 0..5 {
        views.push((
            format!("control-panel-{page}"),
            "ControlBoxSkinArea",
            PANEL.0,
            PANEL.1,
            page,
        ));
    }
    views
}

#[test]
fn loads_without_warnings() {
    let skin = built();
    assert!(skin.warnings().is_empty(), "{:?}", skin.warnings());
    for area in [
        "MainSkinArea",
        "MainSkinAreaOscInside",
        "PlaylistSkinArea",
        "ControlBoxSkinArea",
    ] {
        assert!(skin.area(area).is_some(), "{area}");
    }
    for image in ["Main.png", "PlayList.png", "Control.png", "ScrollBar.bmp"] {
        assert!(skin.image(image).is_some(), "{image}");
    }
    // Its own logo button is marked, so RVP leaves it as drawn.
    assert!(skin.logo_slots().is_empty());
}

#[test]
fn the_archive_is_reproducible() {
    assert_eq!(skin::dsf().expect("first"), skin::dsf().expect("second"));
}

#[test]
fn geometry_matches_the_snapshots() {
    let skin = built();
    let preview = preview();
    for (name, area, width, height, page) in views() {
        let mut state = preview.state.clone();
        state.current_page = page;
        let placed = layout(&skin, area, width, height, &state).expect(area);
        let actual = placed.dump();
        let file = path("snapshots", &format!("{name}.txt"));
        if bless() {
            std::fs::create_dir_all(file.parent().expect("folder")).expect("snapshot folder");
            std::fs::write(&file, &actual).expect("write snapshot");
        }
        let expected = std::fs::read_to_string(&file)
            .unwrap_or_else(|_| panic!("{} is missing; run with RVP_BLESS=1", file.display()));
        assert_eq!(actual, expected, "{name}");
    }
}

#[test]
fn renders_match_the_golden_images() {
    let skin = built();
    let preview = preview();
    let mut fonts = Fonts::new(Vec::new());
    for (name, area, width, height, page) in views() {
        let mut state = preview.state.clone();
        state.current_page = page;
        let image = render_area(
            &skin,
            area,
            width,
            height,
            &state,
            &preview.data,
            &mut fonts,
        )
        .expect(area);
        matches_golden(&name, &image);
    }
}

/// The render `name` is its golden image (written instead with
/// `RVP_BLESS`).
fn matches_golden(name: &str, image: &Image) {
    let file = path("golden", &format!("{name}.png"));
    if bless() {
        std::fs::create_dir_all(file.parent().expect("folder")).expect("golden folder");
        std::fs::write(&file, image.encode_png().expect("encode")).expect("write golden");
    }
    let bytes = std::fs::read(&file)
        .unwrap_or_else(|_| panic!("{} is missing; run with RVP_BLESS=1", file.display()));
    let golden = Image::decode(name, &bytes).expect("decode golden");
    assert_eq!(
        (golden.width(), golden.height()),
        (image.width(), image.height()),
        "{name}"
    );
    let (actual, expected) = (flatten(image, [0, 0, 0]), flatten(&golden, [0, 0, 0]));
    let worst = actual
        .data()
        .iter()
        .zip(expected.data())
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(worst <= TOLERANCE, "{name}: a channel differs by {worst}");
}

#[test]
fn colour_themes_match_the_golden_images() {
    let skin = built();
    let preview = preview();
    let mut fonts = Fonts::new(Vec::new());
    for (name, tint) in [
        ("theme-hsb-1280x720", Tint::Hsb { hue: 64, sat: 60 }),
        ("theme-rgb-1280x720", Tint::Rgb([40, -20, -20])),
    ] {
        let tinted = skin.tinted(tint);
        let image = render_area(
            &tinted,
            "MainSkinArea",
            1280,
            720,
            &preview.state,
            &preview.data,
            &mut fonts,
        )
        .expect("MainSkinArea");
        matches_golden(name, &image);
    }
}

/// Every width of the bar: the playlist leaves it 165 pixels in the
/// smallest window; below 260 the playback buttons take all of it.
const BAR_WIDTHS: std::ops::RangeInclusive<i32> = 260..=2000;

/// The bar at the bottom of a window without a playlist, whose frame takes
/// `FRAME` pixels.
const FRAME: i32 = 8;

fn bar_state(page: i32) -> UiState {
    UiState {
        playlist_attached: false,
        current_page: page,
        ..preview().state
    }
}

/// Whether the pointer finds the node itself all over its place.
fn found_everywhere(placed: &rvp_skin::Layout<'_>, index: usize) -> bool {
    let rect = placed.nodes[index].rect;
    let (right, bottom) = (rect.right() - 1, rect.bottom() - 1);
    [
        (rect.x, rect.y),
        (right, rect.y),
        (rect.x, bottom),
        (right, bottom),
        (rect.x + rect.w / 2, rect.y + rect.h / 2),
    ]
    .iter()
    .all(|&(x, y)| {
        matches!(hit_test(placed, x, y), Some(Hit::Control { node, .. }) if node == index)
    })
}

fn is_control(node: &Node<'_>) -> bool {
    matches!(node.kind, Kind::Button | Kind::Slider)
        || node.kind == Kind::Image && node.element.attrs.flag("Enabled")
}

/// No control of the bar lies over another at any width, with the time
/// played, the time left, the clock and both; those three cover the two
/// buttons below them on purpose.
#[test]
fn the_bars_controls_keep_apart() {
    let skin = built();
    for (width, page) in BAR_WIDTHS
        .into_iter()
        .flat_map(|width| [0, 1, 10, 11].map(|page| (width, page)))
    {
        let state = bar_state(page);
        let placed = layout(&skin, "MainSkinArea", width + FRAME, 300, &state).expect("layout");
        for (index, node) in placed.nodes.iter().enumerate() {
            let below = page != 0 && node.command() == Some("CMD_SELECT_PAGE");
            if is_control(node) && !below {
                assert!(
                    found_everywhere(&placed, index),
                    "{:?} at a bar of {width}, page {page}",
                    node.command()
                );
            }
        }
    }
}

/// The control panel's button is there from a bar of 560 pixels on, once.
#[test]
fn the_control_panel_has_its_button() {
    let skin = built();
    for width in BAR_WIDTHS {
        let state = bar_state(0);
        let placed = layout(&skin, "MainSkinArea", width + FRAME, 300, &state).expect("layout");
        let buttons = placed
            .nodes
            .iter()
            .filter(|node| node.command() == Some("ID_CONTROL_BOX_WINDOW"))
            .count();
        assert_eq!(buttons, usize::from(width >= 560), "at a bar of {width}");
    }
}

/// With the playlist open the window still fits half of a screen of 1280
/// pixels (1920 at 150 %), with the playlist button on its bar.
#[test]
fn the_open_playlist_fits_half_a_screen() {
    let skin = built();
    let state = UiState {
        playlist_attached: true,
        ..bar_state(0)
    };
    let least = layout(&skin, "MainSkinArea", 1280, 720, &state)
        .expect("layout")
        .least_width(&state)
        .expect("the room beside the list");
    assert_eq!(least, 640);
    let placed = layout(&skin, "MainSkinArea", least, 480, &state).expect("layout");
    assert!(placed.find_command("ID_PLAYLIST_WINDOW").is_some());
}
