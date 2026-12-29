//! The settings that several of PotPlayer's values make together, and the
//! values that hold several settings.

use serde_json::{Value, json};

use super::table::level;
use super::{Group, Raw, Reason, Stored};

/// One setting taken from such a value.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub group: Group,
    pub name: String,
    pub path: String,
    pub value: Result<Value, Reason>,
}

impl Part {
    pub(super) fn new(group: Group, name: &str, path: &str, value: Result<Value, Reason>) -> Self {
        Self {
            group,
            name: name.to_owned(),
            path: path.to_owned(),
            value,
        }
    }
}

/// The settings these make.
#[cfg(test)]
pub(super) const PATHS: [&str; 36] = [
    "skins.menu-design",
    "skins.menu-size",
    "picture.extend",
    "picture.extend-ratio",
    "equalizer.preset",
    BANDS,
    "fit-window-to-video",
    "visual.size.0",
    "visual.size.1",
    "window.open-size",
    "window.open-scale",
    "audio.startup-volume",
    "audio.channel-volumes.left",
    "audio.channel-volumes.right",
    "audio.channel-volumes.center",
    "audio.channel-volumes.back-left",
    "audio.channel-volumes.back-right",
    "audio.channel-volumes.side-left",
    "audio.channel-volumes.side-right",
    "audio.channel-volumes.lfe",
    "audio.passthrough-min-channels",
    "subtitle-auto",
    "subtitle-font",
    "subtitle-scale",
    "subtitles.scale-x",
    "subtitles.scale-y",
    "subtitles.bold",
    "subtitles.italic",
    "subtitles.color",
    "subtitles.outline-color",
    "subtitles.back-color",
    "subtitles.align",
    "subtitles.border-style",
    "subtitles.text-inside",
    "subtitles.under-video",
    "subtitles.position",
];

/// The settings `stored` makes this way. A field that is PotPlayer's
/// default within a stored value is the default's, so it says nothing.
#[must_use]
pub fn parts(stored: &Stored) -> Vec<Part> {
    let mut parts = Vec::new();
    window_size(stored, &mut parts);
    start_volume(stored, &mut parts);
    channel_volumes(stored, &mut parts);
    passthrough_channels(stored, &mut parts);
    subtitle_files(stored, &mut parts);
    subtitle_style(stored, &mut parts);
    visual_size(stored, &mut parts);
    super::keys::keys(stored, &mut parts);
    equalizer(stored, &mut parts);
    skin(stored, &mut parts);
    extend(stored, &mut parts);
    levels(stored, &mut parts);
    parts
}

fn number(stored: &Stored, name: &str) -> Option<i64> {
    stored.setting(name).and_then(Raw::number)
}

/// "Default window size": the video's size times a factor, the last or a
/// size of its own.
fn window_size(stored: &Stored, parts: &mut Vec<Part>) {
    const NAME: &str = "PlayScreenSize";
    let Some(choice) = stored.setting(NAME) else {
        return;
    };
    let mut push = |path, value| parts.push(Part::new(Group::Window, NAME, path, value));
    if choice.number() == Some(0) {
        return push("fit-window-to-video", Ok(json!(false)));
    }
    let mut size = |value| push("window.open-size", value);
    let factor = match choice.number() {
        Some(8) => return size(Ok(json!("custom"))),
        Some(1) => 0.5,
        Some(2) => 1.0,
        Some(3) => 1.5,
        Some(4) => 2.0,
        // Fullscreen, maximized, the video's shape.
        Some(5..=7 | 9 | 10) => return size(Err(Reason::NoCounterpart)),
        _ => return size(Err(Reason::Unexpected)),
    };
    size(Ok(json!("video")));
    push("window.open-scale", Ok(json!(factor)));
}

/// Level control's input and output ranges, each as one: an end alone could
/// lie past the other.
fn levels(stored: &Stored, parts: &mut Vec<Part>) {
    let on = number(stored, "LevelControl") == Some(1);
    for (path, ends) in LEVELS.into_iter().zip([
        [("LevelInMin", 16), ("LevelInMax", 235)],
        [("LevelOutMin", 0), ("LevelOutMax", 255)],
    ]) {
        let is_set = |(name, _): &(&str, i64)| stored.setting(name).is_some();
        if !on && !ends.iter().any(is_set) {
            continue;
        }
        let [from, to] = ends.map(|(name, own)| match stored.setting(name) {
            None => Some(own),
            Some(raw) => raw.number().filter(|level| (0..=255).contains(level)),
        });
        let range = from.zip(to).filter(|(from, to)| from < to);
        // As the settings have them, real numbers.
        let value = range
            .map(|(from, to)| json!([super::table::whole(from), super::table::whole(to)]))
            .ok_or(Reason::Unexpected);
        parts.push(Part::new(Group::Video, ends[0].0, path, value));
    }
}

/// The places of the ranges, which the import's window names itself.
pub(super) const LEVELS: [&str; 2] = ["video-effects.levels.input", "video-effects.levels.output"];

/// The skin by its file's name, when this computer has it; its menus'
/// design and size.
fn skin(stored: &Stored, parts: &mut Vec<Part>) {
    let mut push = |name: &str, path, value| {
        parts.push(Part::new(Group::Skins, name, path, value));
    };
    if let Some(raw) = stored.setting("LastSkinName") {
        let value = raw.text().ok_or(Reason::Unexpected).and_then(|name| {
            stored
                .skins
                .iter()
                .find(|skin| {
                    skin.file_name()
                        .and_then(|file| file.to_str())
                        .is_some_and(|file| file.eq_ignore_ascii_case(name))
                })
                .map(|skin| json!(skin))
                .ok_or(Reason::Missing)
        });
        push("LastSkinName", SKIN, value);
    }
    if let Some(raw) = stored.setting("LastMenuName") {
        let value = match raw.text() {
            Some("") => Ok(json!("skin")),
            Some("Default") => Ok(json!("default")),
            Some(_) => Err(Reason::NoCounterpart),
            None => Err(Reason::Unexpected),
        };
        push("LastMenuName", "skins.menu-design", value);
    }
    // Normal, large with a touch skin (the default) and large, whose size
    // is a list of its own.
    if stored.setting("SkinPopupMenuScale").is_some() {
        let step = stored
            .setting("SkinPopupMenuScaleVal")
            .map_or(Some(0), Raw::number);
        let value = match (number(stored, "SkinPopupMenuScale"), step) {
            (Some(0 | 1), _) => Ok(json!(100)),
            (Some(2), Some(step @ 0..=3)) => Ok(json!(125 + 25 * step)),
            _ => Err(Reason::Unexpected),
        };
        push("SkinPopupMenuScale", "skins.menu-size", value);
    }
}

/// The skin's place in the settings, which the import's window names.
pub(super) const SKIN: &str = "skin";

/// Video > Extend/Crop's method, its ratio with it.
fn extend(stored: &Stored, parts: &mut Vec<Part>) {
    const NAME: &str = "VideoExtendMode";
    const RATIOS: [&str; 5] = ["4:3", "16:9", "16:10", "1.85:1", "2.35:1"];
    if stored.setting(NAME).is_none() {
        return;
    }
    let mut push = |path, value| parts.push(Part::new(Group::Video, NAME, path, value));
    let mode = number(stored, NAME);
    // Cropping's numbers are extending's and 128.
    let method = match mode {
        Some(0) => return push("picture.extend", Ok(json!("none"))),
        Some(1..=5 | 7) => "extend",
        Some(129..=133 | 135) => "crop",
        // By pixels: RVP's is a size, PotPlayer's a number of rows.
        Some(6) => return push("picture.extend", Err(Reason::NoCounterpart)),
        _ => return push("picture.extend", Err(Reason::Unexpected)),
    };
    let own = |name, default| match stored.setting(name) {
        None => Some(default),
        Some(raw) => raw.number().filter(|side| (1..=9_999).contains(side)),
    };
    let ratio = match mode.map(|mode| mode % 128) {
        Some(7) => own("VideoExtUserX", 4)
            .zip(own("VideoExtUserY", 3))
            .map(|(x, y)| format!("{x}:{y}")),
        Some(mode) => usize::try_from(mode - 1)
            .ok()
            .and_then(|index| RATIOS.get(index))
            .map(|ratio| (*ratio).to_owned()),
        None => None,
    };
    let Some(ratio) = ratio else {
        return push("picture.extend-ratio", Err(Reason::Unexpected));
    };
    push("picture.extend", Ok(json!(method)));
    push("picture.extend-ratio", Ok(json!(ratio)));
}

/// The slider positions (-100 to 100) of PotPlayer's equalizer presets.
/// Its bands are broad and overlap, so positions are not what is heard:
/// RVP's presets of the same names have the levels PotPlayer's were
/// measured at (`crate::equalizer`). Other positions have no such levels
/// (a fit to these presets missed by 3 dB and more).
const EQUALIZER: [(&str, [f32; 10]); 19] = [
    ("(Default)", [0.0; 10]),
    (
        "Classical",
        [0.0, 0.0, 0.0, 0.0, 0.0, 10.0, -40.0, -40.0, -40.0, -50.0],
    ),
    (
        "Club",
        [0.0, 0.0, 10.0, 20.0, 20.0, 20.0, 10.0, 0.0, 0.0, 0.0],
    ),
    (
        "Dance",
        [50.0, 40.0, 20.0, -5.0, 0.0, -20.0, -30.0, -20.0, 0.0, 0.0],
    ),
    (
        "Full Bass",
        [
            50.0, 50.0, 50.0, 30.0, 10.0, -10.0, -30.0, -50.0, -50.0, -50.0,
        ],
    ),
    (
        "Full Bass & Treble",
        [30.0, 20.0, 0.0, -30.0, -20.0, 10.0, 40.0, 50.0, 50.0, 50.0],
    ),
    (
        "Full Treble",
        [
            -50.0, -50.0, -50.0, -20.0, 10.0, 50.0, 80.0, 80.0, 80.0, 90.0,
        ],
    ),
    (
        "Laptop",
        [15.0, 50.0, 25.0, -20.0, -10.0, 5.0, 15.0, 30.0, 50.0, 60.0],
    ),
    (
        "Large Hall",
        [50.0, 50.0, 30.0, 20.0, 0.0, -20.0, -30.0, -30.0, 0.0, 0.0],
    ),
    (
        "Live",
        [-30.0, 0.0, 10.0, 15.0, 20.0, 20.0, 10.0, 5.0, 5.0, 0.0],
    ),
    (
        "Loudness",
        [90.0, 70.0, 50.0, 20.0, 0.0, 10.0, 20.0, 50.0, 70.0, 90.0],
    ),
    (
        "Party",
        [30.0, 30.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 30.0, 30.0],
    ),
    (
        "Pop",
        [
            -10.0, 15.0, 25.0, 25.0, 15.0, -10.0, -20.0, -20.0, -10.0, -10.0,
        ],
    ),
    (
        "Reggae",
        [0.0, 0.0, -5.0, -30.0, 0.0, 30.0, 30.0, 0.0, 0.0, 0.0],
    ),
    (
        "Rock",
        [
            40.0, 30.0, -30.0, -40.0, -20.0, 20.0, 40.0, 40.0, 40.0, 40.0,
        ],
    ),
    (
        "Ska",
        [-10.0, -20.0, -10.0, 0.0, 10.0, 20.0, 30.0, 35.0, 30.0, 25.0],
    ),
    (
        "Soft",
        [15.0, 5.0, -5.0, -15.0, -5.0, 15.0, 30.0, 40.0, 45.0, 50.0],
    ),
    (
        "Soft Rock",
        [
            15.0, 15.0, 10.0, -5.0, -15.0, -25.0, -15.0, -5.0, 10.0, 30.0,
        ],
    ),
    (
        "Techno",
        [30.0, 30.0, 0.0, -30.0, -20.0, 0.0, 20.0, 30.0, 30.0, 20.0],
    ),
];

/// The equalizer's preset, by its slider positions.
fn equalizer(stored: &Stored, parts: &mut Vec<Part>) {
    const NAME: &str = "EqulizerValue";
    const PRESET: &str = "equalizer.preset";
    let Some(raw) = stored.setting(NAME) else {
        return;
    };
    let Some(positions) = raw.floats().filter(|positions| positions.len() == 10) else {
        parts.push(Part::new(
            Group::Audio,
            NAME,
            PRESET,
            Err(Reason::Unexpected),
        ));
        return;
    };
    let same = |known: &[f32; 10]| {
        known
            .iter()
            .zip(&positions)
            .all(|(a, b)| (a - b).abs() < 0.5)
    };
    let preset = EQUALIZER
        .iter()
        .find(|(_, known)| same(known))
        .and_then(|(name, _)| crate::equalizer::PRESETS.iter().find(|p| p.name == *name));
    match preset {
        Some(preset) => {
            // The bands first: a changed band leaves no preset's name.
            for (path, value) in [(BANDS, json!(preset.bands)), (PRESET, json!(preset.name))] {
                parts.push(Part::new(Group::Audio, NAME, path, Ok(value)));
            }
        }
        None => parts.push(Part::new(
            Group::Audio,
            NAME,
            PRESET,
            Err(Reason::NoCounterpart),
        )),
    }
}

/// The equalizer's levels: they go with the preset, so the import's window
/// shows only that.
pub(super) const BANDS: &str = "equalizer.bands";

/// "Visualization res.": the width and the height.
fn visual_size(stored: &Stored, parts: &mut Vec<Part>) {
    const NAME: &str = "VisVideoRes";
    const SIZES: [[u32; 2]; 21] = [
        [320, 240],
        [352, 288],
        [400, 300],
        [480, 360],
        [512, 384],
        [560, 420],
        [640, 360],
        [640, 480],
        [720, 480],
        [720, 540],
        [720, 576],
        [800, 600],
        [960, 540],
        [1024, 768],
        [1280, 720],
        [1280, 768],
        [1280, 800],
        [1280, 960],
        [1280, 1024],
        [1440, 1080],
        [1920, 1080],
    ];
    if stored.setting(NAME).is_none() {
        return;
    }
    let index = number(stored, NAME).and_then(|index| usize::try_from(index).ok());
    let size = index.and_then(|index| SIZES.get(index));
    for (side, path) in ["visual.size.0", "visual.size.1"].iter().enumerate() {
        let value = size.map(|size| json!(size[side])).ok_or(Reason::Unexpected);
        parts.push(Part::new(Group::Video, NAME, path, value));
    }
}

/// "Startup volume" and its percent.
fn start_volume(stored: &Stored, parts: &mut Vec<Part>) {
    const NAME: &str = "sAudioVolumeStartValue";
    let Some(on) = stored.setting("AudioVolumeStart") else {
        return;
    };
    let value = match (on.number(), stored.setting(NAME).map(Raw::number)) {
        (Some(0), _) => Ok(Value::Null),
        (Some(1), None) => Ok(json!(100.0)),
        (Some(1), Some(Some(percent @ 0..=100))) => Ok(json!(percent)),
        _ => Err(Reason::Unexpected),
    };
    parts.push(Part::new(Group::Audio, NAME, "audio.startup-volume", value));
}

/// The levels of the channels in percent: eight whole numbers.
fn channel_volumes(stored: &Stored, parts: &mut Vec<Part>) {
    const NAME: &str = "AudioVolumeValue";
    const CHANNELS: [&str; 8] = [
        "left",
        "right",
        "center",
        "back-left",
        "back-right",
        "side-left",
        "side-right",
        "lfe",
    ];
    let Some(raw) = stored.setting(NAME) else {
        return;
    };
    let percents = raw
        .whole_numbers()
        .filter(|all| all.len() == CHANNELS.len());
    let Some(percents) = percents else {
        let path = "audio.channel-volumes.left";
        parts.push(Part::new(Group::Audio, NAME, path, Err(Reason::Unexpected)));
        return;
    };
    for (channel, percent) in CHANNELS.iter().zip(percents) {
        if percent != 100 {
            let path = format!("audio.channel-volumes.{channel}");
            let value = level(percent.into(), 0.0);
            parts.push(Part::new(Group::Audio, NAME, &path, value));
        }
    }
}

/// "Use pass-through output when at least # channels exist".
fn passthrough_channels(stored: &Stored, parts: &mut Vec<Part>) {
    const NAME: &str = "AudAc3SpdifCh";
    let Some(on) = number(stored, "AudAc3SpdifUseCh") else {
        return;
    };
    let value = match (on, number(stored, NAME).unwrap_or(1)) {
        (0, _) => Ok(Value::Null),
        (1, channels @ 1..=8) => Ok(json!(channels)),
        _ => Err(Reason::Unexpected),
    };
    let path = "audio.passthrough-min-channels";
    parts.push(Part::new(Group::Audio, NAME, path, value));
}

/// "Load only subs that match filenames" and "Load any subs in folder if
/// none match" (whose third state, the default, RVP does not have).
fn subtitle_files(stored: &Stored, parts: &mut Vec<Part>) {
    const EXACT: &str = "LoadExactSameCaption";
    const ANY: &str = "ForceCaptionLoad";
    let (exact, any) = (number(stored, EXACT), number(stored, ANY));
    let (name, value) = match (exact, any) {
        (None, None | Some(2)) => return,
        (_, Some(1)) => (ANY, "all"),
        (Some(0), _) => (EXACT, "fuzzy"),
        _ => (EXACT, "exact"),
    };
    parts.push(Part::new(
        Group::Subtitles,
        name,
        "subtitle-auto",
        Ok(json!(value)),
    ));
}

/// The subtitles' style: one text of 41 fields, the first ones those of
/// `VSFilter`'s style texts. Its sizes in pixels are left out, as in
/// [`super::table`].
const STYLE: &str = "CaptionStyle";
/// PotPlayer's own style, as it writes it with one other option changed.
const DEFAULT_STYLE: &str = "5;5;5;5;2;0;2.000000;2.000000;3.000000;3.000000;0xffffff;0x000000;\
    0x000000;0x000000;0x00;0x00;0x00;0x90;1;Segoe UI;18.000000;100.000000;100.000000;0.000000;700;\
    0;0;0;0;0.000000;0.000000;0.000000;0.000000;2;0;1;50;95;0.000000;0;0";

fn subtitle_style(stored: &Stored, parts: &mut Vec<Part>) {
    let Some(raw) = stored.setting(STYLE) else {
        return;
    };
    let mut push = |path: &str, value| parts.push(Part::new(Group::Subtitles, STYLE, path, value));
    let defaults: Vec<&str> = DEFAULT_STYLE.split(';').collect();
    let fields: Vec<&str> = raw.text().unwrap_or_default().split(';').collect();
    if fields.len() < defaults.len() {
        push("subtitle-font", Err(Reason::Unexpected));
        return;
    }
    let changed = |index: usize| fields[index] != defaults[index];
    let real = |index: usize, low: f64, high: f64| {
        let value = fields[index].trim().parse::<f64>().ok();
        value
            .filter(|value| (low..=high).contains(value))
            .ok_or(Reason::Unexpected)
    };
    if changed(19) {
        let font = fields[19].trim();
        let plain = !font.is_empty() && font.len() <= 64 && !font.chars().any(char::is_control);
        push(
            "subtitle-font",
            plain.then(|| json!(font)).ok_or(Reason::Unexpected),
        );
    }
    if changed(20) {
        // The size as a share of PotPlayer's own.
        let scale = real(20, 1.0, 500.0).map(|size| (size / 18.0 * 100.0).round() / 100.0);
        push("subtitle-scale", scale.map(|scale| json!(scale)));
    }
    for (index, path) in [(21, "subtitles.scale-x"), (22, "subtitles.scale-y")] {
        if changed(index) {
            push(path, real(index, 10.0, 400.0).map(|percent| json!(percent)));
        }
    }
    if changed(24) {
        push(
            "subtitles.bold",
            real(24, 0.0, 1000.0).map(|weight| json!(weight >= 600.0)),
        );
    }
    if changed(25) {
        push(
            "subtitles.italic",
            real(25, 0.0, 1.0).map(|italic| json!(italic > 0.0)),
        );
    }
    for (rgb, alpha, path) in [
        (10, 14, "subtitles.color"),
        (12, 16, "subtitles.outline-color"),
        (13, 17, "subtitles.back-color"),
    ] {
        if changed(rgb) || changed(alpha) {
            push(path, color(fields[rgb], fields[alpha]));
        }
    }
    if changed(4) {
        push(
            "subtitles.align",
            match fields[4] {
                "1" => Ok(json!("left")),
                "2" => Ok(json!("center")),
                "3" => Ok(json!("right")),
                _ => Err(Reason::Unexpected),
            },
        );
    }
    if changed(5) {
        let style = match fields[5] {
            "1" => Ok(json!("opaque-box")),
            _ => Err(Reason::Unexpected),
        };
        push("subtitles.border-style", style);
    }
    if changed(33) {
        push(
            "subtitles.text-inside",
            real(33, 0.0, 1.0).map(|inside| json!(inside > 0.0)),
        );
    }
    if changed(34) {
        push(
            "subtitles.under-video",
            real(34, 0.0, 1.0).map(|under| json!(under > 0.0)),
        );
    }
    if changed(37) {
        // PotPlayer's 95 % is where mpv puts them by itself (100).
        push(
            "subtitles.position",
            real(37, 0.0, 100.0).map(|percent| json!(percent + 5.0)),
        );
    }
}

/// A Windows colour (`0xBBGGRR`) and its transparency (`0x90`, 0 opaque) as
/// mpv's `#AARRGGBB`.
fn color(bgr: &str, transparency: &str) -> Result<Value, Reason> {
    let digits = |text: &str| {
        let hex = text.trim().strip_prefix("0x").ok_or(Reason::Unexpected)?;
        u32::from_str_radix(hex, 16).map_err(|_| Reason::Unexpected)
    };
    let (bgr, transparency) = (digits(bgr)?, digits(transparency)?);
    if bgr > 0x00ff_ffff || transparency > 0xff {
        return Err(Reason::Unexpected);
    }
    let [_, blue, green, red] = bgr.to_be_bytes();
    let alpha = 255 - transparency;
    Ok(json!(format!("#{alpha:02X}{red:02X}{green:02X}{blue:02X}")))
}
