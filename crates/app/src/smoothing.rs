//! M18: RVP's own motion smoothing for users without SVP (D16, D18).
//!
//! * Modes: off (the default), Blend (mpv's interpolation: neighbouring
//!   frames blended at the display's rate, no motion estimation) and three
//!   motion-compensated engines: MVTools (CPU) and RIFE (GPU, Vulkan) in
//!   VapourSynth, and `fruc_vulkan` (NVIDIA's optical flow, RTX 30 and later)
//!   in FFmpeg. Turned on, smoothing goes to the display's rate (owner,
//!   2026-10-19) with the engine RVP chooses ([`Engine::Automatic`], the
//!   default of new installations, D30): the one whose new frames came
//!   closest to real ones of those the calibration found fast enough for
//!   the picture, and until it ran MVTools Medium ([`Facts::automatic`]).
//!   Above 1080p ([`large`]) every engine runs only once the calibration
//!   has shown that it keeps the rate there, and Blend until then (D28).
//!   `docs/spikes/m18-smoothing.md` has the study.
//! * RIFE also comes with its motion search on a half-size picture
//!   (`crate::rife_half`, D29): engines of their own in the list, and the
//!   step below the whole search. Pictures up to 720p get the whole search
//!   whichever is chosen ([`Facts::rifes`]).
//! * How large a picture MVTools and RIFE get is the performance profile's
//!   ([`Profile`], `crate::shape`): the screen's size at most, and smaller
//!   step by step where the calibration found the engine too slow for that
//!   ([`Facts::ladder`]). The plan, the calibration's answer and
//!   `max-height` go by the size they get ([`Picture`]). Not for
//!   `fruc_vulkan`, whose frames are on the card, nor for Blend, which mpv
//!   does as it draws.
//! * mpv asks a script for frames well ahead ([`Work::queue`]): the
//!   finished ones are a reserve for the moments in which other programs
//!   hold the processors. How many are worked on at once is the script's
//!   own limit ([`Work::at_once`]).
//! * Above 1080p MVTools' Fast and Medium look for the motion on a
//!   half-size copy and move the full picture by it ([`half_search`]).
//! * Record Video keeps the video's own size, so it has a plan and a script
//!   of its own (`App::recording_plan`): the size playback works on says
//!   nothing of the one a recording gets.
//! * The motion-compensated engines are RVP's labelled filter
//!   [`LABEL`] after RVP's other filters (`App::video_filters`); like them
//!   they need copy-back decoding. `fruc_vulkan` works on frames on the
//!   Vulkan device of mpv's output: mpv uploads them in two filters of
//!   RVP's before it ([`FRUC_LABELS`]), since FFmpeg's own `hwupload` now
//!   wants its device when the graph is parsed, before mpv's lavfi filter
//!   hands it over. Blend is mpv's `interpolation` with
//!   `video-sync=display-resample`; with the OpenGL renderer mpv does not
//!   know the display's rate, so RVP gives it (`display-fps-override`).
//! * Smoothing stays off while SVP is attached (`@svp` in the chain; RVP
//!   never touches SVP's filter), while RVP's own VapourSynth script slot
//!   runs, and when the video already plays at the target rate. In SVP
//!   mode it waits for SVP for `svp::ATTACH_WAIT` after a file starts
//!   while SVP 4 Manager runs: SVP does not attach to a video RVP's filter
//!   already plays. An engine
//!   that cannot run here gives way: RIFE and `fruc_vulkan` to MVTools,
//!   MVTools to Blend. One that runs but leaves the output dropping more
//!   than 5 % of its frames over the page's drop window, or more than half
//!   of them over 5 s, takes a lighter step for the rest of the file (the
//!   owner, 2026-10-20 and 2026-11-06): a lighter preset, RIFE's half-size
//!   search, a smaller picture where the profile has one, then MVTools, then
//!   Blend; RIFE over half takes the next search or size at once (its
//!   presets change only its GPU threads). On the host (an RTX
//!   30-series card at its test power limit) RIFE and `fruc_vulkan` medium reach 720p
//!   at 60 fps but not 1080p (RIFE quality at 1080p: 40 to 50 of 60 frames
//!   a second dropped, the card at 99 %), and a minute's drop window held
//!   such a step for a minute before the step at once came in.
//! * A filter that keeps up while the output drops a frame in each second
//!   (the screen takes 59 frames a second for minutes at a time, in
//!   fullscreen only: the owner's logs of 2026-12-31 and 2027-01-01) is left
//!   alone, with a line in the log (`LagWatch`). One frame in sixty hardly
//!   shows. From 2026-11-11 RVP sought to where playback was: the picture
//!   stood for 0.8 s and the filter's start dropped 14 to 40 frames more,
//!   and in none of five such seeks did the drops stop.
//! * MVTools and RIFE run in the VapourSynth runtime RVP ships (never
//!   SVP's). The scripts end with `core.clear_cache()`: mpv answers the
//!   frames a script asks for while it loads with black ones (MVTools asks
//!   for one in each `Analyse`), and VapourSynth's cache would hand them
//!   out as the first frames after every start and seek.
//! * The GPU power budget's first steps are the smoothing's (D17,
//!   `crate::gpu_power`): a lighter preset (RIFE gives way to MVTools),
//!   then Blend, then off.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rvp_engine::{Changes, DemuxVideo, Engine as Mpv, PropertyId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app::{App, UiRequest};
use crate::gpu_power::Step;
use crate::shape::Fit;

/// The label of RVP's smoothing filter.
pub const LABEL: &str = "rvpsmooth";

/// The labels of the filters before `fruc_vulkan`: to NV12, then mpv's
/// upload to its output's Vulkan device.
pub const FRUC_LABELS: [&str; 2] = ["rvpsmoothnv12", "rvpsmoothvk"];

/// The target rates the settings offer: the display's, twice the
/// source's, or a rate.
pub const TARGETS: &[&str] = &[
    "display", "2x", "48", "50", "60", "72", "90", "100", "120", "144",
];

/// The heights the size limit offers.
pub const MAX_HEIGHTS: &[u32] = &[480, 576, 720, 1080, 1440, 2160];

/// The Motion Smoothing page's choices for `drop-window`: how many seconds
/// of the output's dropped frames are counted before smoothing steps down
/// (0: it never does). Short windows step down for a moment's stutter that
/// the next seconds would not have shown (the owner's host, 2026-11-02).
pub const DROP_WINDOWS: &[u32] = &[0, 6, 10, 20, 30, 60];

/// The Motion Smoothing page's choices for `original-first`: seconds of
/// the original video after a start or a seek before a VapourSynth engine
/// takes over (0: at once). SVP's way (the owner, 2026-11-04): while
/// MVTools or RIFE fill their pipeline, the picture stutters.
pub const ORIGINAL_FIRST: &[u32] = &[0, 1, 2, 3, 5];

/// How long a script waits for RVP's sign that playback runs before its
/// engine takes over anyway ([`original_script`]): a sign that got lost
/// must not leave the original for good.
pub const SIGN_WAIT: Duration = Duration::from_secs(5);

/// How long after RVP gave mpv its filters again the sign follows
/// (`App::smoothing_sign_tick`): mpv loads the script with the next frame,
/// and a sign before that would be the script's own beginning.
pub const SIGN_AFTER: Duration = Duration::from_millis(500);

/// The Motion Smoothing page's choices for `scene-change`: how a cut
/// shows (the owner, 2026-11-08: RIFE morphed one scene into the next).
/// `off` interpolates across it, as the engines do on their own. `normal`
/// and `high` take a source frame for the last of a scene when its next
/// one differs from it by more than [`scene_threshold`] in mean luma, and
/// by more than [`CUT_ABOVE_MOTION`] times what the frames before it
/// differed by, and repeat it in place of the frames between the two
/// (SVP's "repeat the last frame"). The higher sensitivity catches cuts
/// between alike scenes.
pub const SCENE_CHANGES: &[&str] = &["off", "normal", "high"];

/// The mean luma difference between two source frames (0 to 1,
/// VapourSynth's `PlaneStatsDiff`) above which `scene_change` takes them
/// for a cut; `None`: no cut is looked for. 0.1 is `misc.SCDetect`'s,
/// which RVP's VapourSynth (R73, no `misc`) lacks.
#[must_use]
pub fn scene_threshold(scene_change: &str) -> Option<f64> {
    match scene_change {
        "normal" => Some(0.1),
        "high" => Some(0.05),
        _ => None,
    }
}

/// How far a cut stands out from the motion before it. A cut is one large
/// difference; a moving camera makes one after the other, and by the
/// threshold alone each of its frames was a cut: the smoothing stopped for
/// as long as the camera moved (the owner, 2026-12-29: a film with a
/// handheld camera, "as if smoothing had been turned off"). Of 8398 frames
/// there `high` took 1633 for cuts; with this it takes 119, all but three
/// of them cuts by their pictures too. Of 17136 frames of Tears of Steel
/// `normal` took 1709, now 154.
pub const CUT_ABOVE_MOTION: f64 = 1.3;

/// The differences before a frame's that it is compared with. Three: an
/// animation drawn on every second or third frame moves in one step and
/// stands still in the next.
pub const CUT_LOOKS_BACK: u32 = 3;

/// RIFE's model, as the study measured it.
pub const RIFE_MODEL: &str = "rife-v4.6_ensembleFalse";

/// A smoothing engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum Engine {
    /// The settings' word for the best engine that keeps the rate, file by
    /// file ([`Facts::ladder`]); no plan runs it.
    #[default]
    #[serde(rename = "automatic")]
    Automatic,
    #[serde(rename = "blend")]
    Blend,
    #[serde(rename = "mvtools")]
    MvTools,
    #[serde(rename = "rife")]
    Rife,
    /// RIFE with its motion search on a half-size picture
    /// (`crate::rife_half`).
    #[serde(rename = "rife-half")]
    RifeHalf,
    /// RIFE through NVIDIA's TensorRT (`crate::tensorrt`).
    #[serde(rename = "rife-trt")]
    RifeTrt,
    /// The same with the half-size search.
    #[serde(rename = "rife-trt-half")]
    RifeTrtHalf,
    #[serde(rename = "fruc-vulkan")]
    FrucVulkan,
}

impl Engine {
    pub const ALL: [Self; 8] = [
        Self::Automatic,
        Self::Blend,
        Self::MvTools,
        Self::Rife,
        Self::RifeHalf,
        Self::RifeTrt,
        Self::RifeTrtHalf,
        Self::FrucVulkan,
    ];

    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Blend => "Blend",
            Self::MvTools => "MVTools",
            Self::Rife => "RIFE",
            Self::RifeHalf => "RIFE (half-size search)",
            Self::RifeTrt => "RIFE (TensorRT)",
            Self::RifeTrtHalf => "RIFE (TensorRT, half-size search)",
            Self::FrucVulkan => "NVIDIA Optical Flow (fruc_vulkan)",
        }
    }

    /// The settings name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Blend => "blend",
            Self::MvTools => "mvtools",
            Self::Rife => "rife",
            Self::RifeHalf => "rife-half",
            Self::RifeTrt => "rife-trt",
            Self::RifeTrtHalf => "rife-trt-half",
            Self::FrucVulkan => "fruc-vulkan",
        }
    }

    /// RIFE on ncnn or on TensorRT: presets that change only how much of
    /// the GPU runs at once, and a lighter step gives way to MVTools.
    #[must_use]
    pub fn is_rife(self) -> bool {
        matches!(
            self,
            Self::Rife | Self::RifeHalf | Self::RifeTrt | Self::RifeTrtHalf
        )
    }

    /// RIFE on NVIDIA's TensorRT.
    #[must_use]
    pub fn is_trt(self) -> bool {
        matches!(self, Self::RifeTrt | Self::RifeTrtHalf)
    }

    /// RIFE with the half-size search.
    #[must_use]
    pub fn is_half(self) -> bool {
        matches!(self, Self::RifeHalf | Self::RifeTrtHalf)
    }

    /// The same engine with the whole search, and with the half-size one
    /// (itself where it has no such pair).
    #[must_use]
    fn pair(self) -> (Self, Self) {
        match self {
            Self::Rife | Self::RifeHalf => (Self::Rife, Self::RifeHalf),
            Self::RifeTrt | Self::RifeTrtHalf => (Self::RifeTrt, Self::RifeTrtHalf),
            other => (other, other),
        }
    }
}

/// A quality preset: MVTools' block size and search, RIFE's GPU threads,
/// `fruc_vulkan`'s `perf`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    Fast,
    #[default]
    Medium,
    Quality,
}

impl Preset {
    pub const ALL: [Self; 3] = [Self::Fast, Self::Medium, Self::Quality];

    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Medium => "Medium",
            Self::Quality => "Quality",
        }
    }

    /// One step lighter; Fast stays.
    #[must_use]
    pub fn lighter(self) -> Self {
        match self {
            Self::Quality => Self::Medium,
            Self::Medium | Self::Fast => Self::Fast,
        }
    }
}

/// How large a picture MVTools and RIFE work on (the page's performance
/// profile, the owner, 2026-12-31): what a smaller one costs less it shows
/// softer. None but [`Profile::FullSize`] goes past the screen's size,
/// which shows no more of a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    /// The screen's size; where the calibration says the engine is too
    /// slow for it, 1440p, then 1080p, before another engine takes over.
    #[default]
    Automatic,
    /// The video's own size.
    FullSize,
    /// The screen's size.
    Screen,
    /// At most 1440p.
    Balanced,
    /// At most 1080p.
    Performance,
    /// At most 720p.
    LowPower,
}

impl Profile {
    pub const ALL: [Self; 6] = [
        Self::Automatic,
        Self::FullSize,
        Self::Screen,
        Self::Balanced,
        Self::Performance,
        Self::LowPower,
    ];

    /// What Automatic goes down to, largest first.
    pub const SMALLER: [(u32, u32); 2] = [(2560, 1440), (1920, 1080)];

    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::FullSize => "Full size",
            Self::Screen => "Screen size",
            Self::Balanced => "Balanced (at most 1440p)",
            Self::Performance => "Performance (at most 1080p)",
            Self::LowPower => "Low power (at most 720p)",
        }
    }

    /// The settings name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::FullSize => "full-size",
            Self::Screen => "screen",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
            Self::LowPower => "low-power",
        }
    }

    /// The largest picture it allows beside the screen's, a landscape one.
    #[must_use]
    pub fn limit(self) -> Option<(u32, u32)> {
        match self {
            Self::Automatic | Self::FullSize | Self::Screen => None,
            Self::Balanced => Some((2560, 1440)),
            Self::Performance => Some((1920, 1080)),
            Self::LowPower => Some((1280, 720)),
        }
    }
}

/// The smoothing settings (`smoothing` in `settings.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct SmoothingSettings {
    /// Smoothing is on (Video > Motion Smoothing, Ctrl+Shift+I).
    pub enabled: bool,
    /// The engine when it is on.
    pub engine: Engine,
    pub preset: Preset,
    /// The rate it makes: one of [`TARGETS`].
    pub target: String,
    /// Pictures taller than this, as the engine gets them, get Blend
    /// instead of motion compensation.
    pub max_height: u32,
    /// How large a picture MVTools or RIFE works on: a larger one is made
    /// smaller before them (`crate::shape`).
    pub profile: Profile,
    /// Seconds of dropped frames counted before a lighter step (0:
    /// never; [`DROP_WINDOWS`]).
    pub drop_window: u32,
    /// Seconds of the original after a start or a seek ([`ORIGINAL_FIRST`]).
    pub original_first: u32,
    /// How a cut shows: one of [`SCENE_CHANGES`].
    pub scene_change: String,
    /// The original first for RIFE (TensorRT) too (off by default: its
    /// first frames after a start or seek take about a second, which mpv
    /// waits for when they come first; with the original first, motion
    /// resumes at once but about 60 frames drop at the switch, the host's
    /// runs of 2026-11-08).
    pub original_first_tensorrt: bool,
}

/// The page's limit RVP before D28 wrote into every settings file.
const OLD_MAX_HEIGHT: u64 = 1080;

/// Gives `smoothing`, as a settings file holds it, today's form. The limit
/// RVP before D28 wrote there by itself becomes today's (the owner,
/// 2026-12-31): `profile` tells newer files, beside which a 1080 is the
/// user's own choice and stays. So does `fit-screen`, the switch the
/// profile took the place of before any release had it.
pub(crate) fn raise_old_limit(smoothing: &mut Value) {
    let Some(values) = smoothing.as_object_mut() else {
        return;
    };
    let fit_screen = values.remove("fit-screen");
    if values.contains_key("profile") {
        return;
    }
    let new = SmoothingSettings::default();
    if fit_screen.is_none()
        && values.get("max-height").and_then(Value::as_u64) == Some(OLD_MAX_HEIGHT)
    {
        values.insert("max-height".to_owned(), new.max_height.into());
    }
    let profile = if fit_screen == Some(Value::Bool(false)) {
        Profile::FullSize
    } else {
        new.profile
    };
    values.insert("profile".to_owned(), profile.name().into());
}

/// The settings file's key for RIFE's half-size search ([`to_file`]).
const HALF_SEARCH: &str = "half-size-search";

/// The one for a limit above [`OLD_MAX_HEIGHT`], beside that one.
const SIZE_LIMIT: &str = "size-limit";

/// And the one for [`Engine::Automatic`], beside [`STAND_IN`].
const AUTOMATIC: &str = "automatic-engine";

/// What an RVP without the automatic choice runs for it.
const STAND_IN: Engine = Engine::MvTools;

/// Gives `smoothing` the form a settings file holds: RIFE's half-size
/// search is a key beside the name of the engine with the whole one, the
/// automatic choice one beside MVTools. RVP up to 0.1.0-beta.1 knows no
/// engine of another name, and put a whole file aside for one it does not
/// know; these keys it ignores. A limit above 1080 lines is a key beside
/// 1080 too: that RVP ran every engine up to its limit, measured or not,
/// and RIFE at 2160p has taken a graphics card down.
pub(crate) fn to_file(smoothing: &mut Value) {
    let Some(values) = smoothing.as_object_mut() else {
        return;
    };
    let limit = values.get("max-height").and_then(Value::as_u64);
    if let Some(limit) = limit.filter(|limit| *limit != OLD_MAX_HEIGHT) {
        values.remove(SIZE_LIMIT);
        if limit > OLD_MAX_HEIGHT {
            values.insert(SIZE_LIMIT.to_owned(), limit.into());
            values.insert("max-height".to_owned(), OLD_MAX_HEIGHT.into());
        }
    }
    let Some(engine) = values.get("engine").and_then(known::<Engine>) else {
        return;
    };
    // A preset's values that never ran since the file was read hold it so
    // already.
    let held = |key: &str| values.get(key) == Some(&Value::Bool(true));
    let half = engine.is_half() || held(HALF_SEARCH);
    let automatic = engine == Engine::Automatic || (engine == STAND_IN && held(AUTOMATIC));
    let name = if automatic {
        STAND_IN.name()
    } else {
        engine.pair().0.name()
    };
    values.insert("engine".to_owned(), name.into());
    values.insert(HALF_SEARCH.to_owned(), half.into());
    values.insert(AUTOMATIC.to_owned(), automatic.into());
}

/// Gives `smoothing`, as a settings file holds it, the form of
/// [`SmoothingSettings`]: today's limit ([`raise_old_limit`]) and
/// [`to_file`]'s key back in the engine's name.
pub(crate) fn as_read(smoothing: &mut Value) {
    raise_old_limit(smoothing);
    let Some(values) = smoothing.as_object_mut() else {
        return;
    };
    // Another limit was chosen in an RVP that does not know the key.
    if let Some(limit) = values.remove(SIZE_LIMIT)
        && values.get("max-height").and_then(Value::as_u64) == Some(OLD_MAX_HEIGHT)
    {
        values.insert("max-height".to_owned(), limit);
    }
    // Beside a name this RVP does not know the keys stay, for the file's
    // sake.
    let engine = values.get("engine").map(known::<Engine>);
    if engine == Some(None) {
        return;
    }
    let mut held = |key: &str| values.remove(key) == Some(Value::Bool(true));
    let (half, automatic) = (held(HALF_SEARCH), held(AUTOMATIC));
    let engine = match engine.flatten() {
        // Another engine was chosen in an RVP that does not know the key.
        Some(STAND_IN) if automatic => Engine::Automatic,
        Some(engine) if half => engine.pair().1,
        _ => return,
    };
    values.insert("engine".to_owned(), engine.name().into());
}

/// `value` as a `T`, where it names one.
fn known<T: serde::de::DeserializeOwned>(value: &Value) -> Option<T> {
    T::deserialize(value).ok()
}

/// Takes the names this RVP does not know out of a settings file's
/// `smoothing`, each with a note: a newer one wrote them, and the rest of
/// the file is good.
pub(crate) fn drop_unknown_names(smoothing: &mut Value, notes: &mut Vec<String>) {
    let Some(values) = smoothing.as_object_mut() else {
        return;
    };
    for key in ["engine", "preset", "profile"] {
        let unknown = values.get(key).filter(|name| match key {
            "engine" => known::<Engine>(name).is_none(),
            "preset" => known::<Preset>(name).is_none(),
            _ => known::<Profile>(name).is_none(),
        });
        if let Some(name) = unknown {
            notes.push(format!("smoothing.{key}: {name} is not known here"));
            values.remove(key);
        }
    }
}

/// The smoothing settings out of a settings file ([`as_read`]).
pub(crate) fn from_file<'de, D: serde::Deserializer<'de>>(
    file: D,
) -> Result<SmoothingSettings, D::Error> {
    let mut smoothing = Value::deserialize(file)?;
    as_read(&mut smoothing);
    serde_json::from_value(smoothing).map_err(serde::de::Error::custom)
}

impl SmoothingSettings {
    /// The seconds of the original first for `engine` (the scripts'
    /// `original`).
    #[must_use]
    pub fn original_for(&self, engine: Engine) -> u32 {
        if engine.is_trt() && !self.original_first_tensorrt {
            0
        } else {
            self.original_first
        }
    }
}

impl Default for SmoothingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            engine: Engine::Automatic,
            preset: Preset::Medium,
            target: "display".to_owned(),
            max_height: 2160,
            profile: Profile::Automatic,
            drop_window: 20,
            original_first: 1,
            scene_change: "normal".to_owned(),
            original_first_tensorrt: false,
        }
    }
}

impl SmoothingSettings {
    pub(crate) fn validate(&mut self, notes: &mut Vec<String>) {
        if !TARGETS.contains(&self.target.as_str()) {
            notes.push(format!(
                "smoothing.target {:?} is not one of {}: display used",
                self.target,
                TARGETS.join(", ")
            ));
            "display".clone_into(&mut self.target);
        }
        if !(240..=4320).contains(&self.max_height) {
            let repaired = self.max_height.clamp(240, 4320);
            notes.push(format!(
                "smoothing.max-height must be 240 to 4320: {repaired} used"
            ));
            self.max_height = repaired;
        }
        if !SCENE_CHANGES.contains(&self.scene_change.as_str()) {
            notes.push(format!(
                "smoothing.scene-change {:?} is not one of {}: normal used",
                self.scene_change,
                SCENE_CHANGES.join(", ")
            ));
            "normal".clone_into(&mut self.scene_change);
        }
        if self.original_first > 30 {
            notes.push(format!(
                "smoothing.original-first must be 0 to 30 seconds: 30 used (was {})",
                self.original_first
            ));
            self.original_first = 30;
        }
        if self.drop_window != 0 && !(3..=600).contains(&self.drop_window) {
            let repaired = self.drop_window.clamp(3, 600);
            notes.push(format!(
                "smoothing.drop-window must be 0 or 3 to 600 seconds: {repaired} used"
            ));
            self.drop_window = repaired;
        }
    }
}

/// mpv's values the plan is made from: a change makes it again.
const PLANNED_BY: [PropertyId; 10] = [
    PropertyId::VideoWidth,
    PropertyId::VideoHeight,
    PropertyId::VideoPixel,
    PropertyId::VideoRotation,
    PropertyId::VideoCropWidth,
    PropertyId::VideoCropHeight,
    PropertyId::ContainerFps,
    PropertyId::VideoFilters,
    PropertyId::TrackList,
    PropertyId::Deinterlaced,
];

/// What the plan needs to know about the file and the machine.
// Independent facts, each asked on its own.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Facts {
    /// The picture's width and height as RVP's own filters leave it for
    /// the smoothing (height 0: no video).
    pub width: u32,
    pub height: u32,
    /// Those filters changed the video's own size.
    pub resized: bool,
    /// mpv's deinterlacer gives a frame for each field in this file: twice
    /// the rate the container tells.
    pub interlaced: bool,
    /// What the profile makes it for MVTools and RIFE (`crate::shape`).
    pub fit: Option<Fit>,
    /// The source's frame rate (0: unknown).
    pub source_fps: f64,
    /// The display's refresh rate (0: unknown).
    pub display_fps: f64,
    /// SVP's filter is in the chain.
    pub svp_attached: bool,
    /// SVP may still attach to the file (`svp::Watch::holds_smoothing`).
    pub svp_waiting: bool,
    /// RVP's VapourSynth script slot runs.
    pub script_slot: bool,
    pub engines: Engines,
    /// What keeps the file's rate by the calibration
    /// (`crate::calibration`; `None`: not calibrated, all may run on
    /// pictures that are not [`large`]).
    pub fitting: Option<crate::calibration::Fitting>,
    /// The sizes below that one the profile may go down to, largest first.
    pub smaller: [Option<Smaller>; Profile::SMALLER.len()],
}

/// A size [`Profile::Automatic`] may go down to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Smaller {
    pub fit: Fit,
    /// As [`Facts::fitting`], for this size.
    pub fitting: Option<crate::calibration::Fitting>,
}

/// [`Facts::refusal`]'s word for what the calibration measured: the one
/// reason for which [`Profile::Automatic`] makes a picture smaller.
const TOO_SLOW: &str = "too slow here at this size";

impl Facts {
    /// The picture `engine` works on: at `size` 0 the one it starts from, at
    /// the others [`Facts::smaller`]'s, where there are. `fruc_vulkan` works
    /// on the graphics card on frames in its own memory and gets them as
    /// they are.
    fn picture(&self, engine: Engine, size: usize) -> Option<Picture> {
        let fit = match size.checked_sub(1) {
            None => self.fit,
            Some(smaller) => Some(self.smaller.get(smaller).copied().flatten()?.fit),
        };
        match fit {
            Some(_) if engine == Engine::FrucVulkan && size > 0 => None,
            Some(fit) if engine != Engine::FrucVulkan => Some(Picture {
                width: fit.width,
                height: fit.height,
                resized: true,
                fit: Some(fit),
            }),
            _ => Some(Picture {
                width: self.width,
                height: self.height,
                resized: self.resized,
                fit: None,
            }),
        }
    }

    /// Why `rung` may not work on this file's pictures (`None`: it may):
    /// the page's height, and the calibration's measurements. A [`large`]
    /// picture needs one that says the engine keeps the rate: guessed, it
    /// left most frames out on the machines that cannot. NVIDIA Optical Flow
    /// is never measured, so it stays below.
    fn refusal(&self, settings: &SmoothingSettings, rung: Rung) -> Option<&'static str> {
        let Rung {
            engine,
            preset,
            size,
        } = rung;
        if let Some(missing) = self.engines.missing(engine) {
            return Some(missing);
        }
        let Some(picture) = self.picture(engine, size) else {
            return Some(TOO_SLOW);
        };
        // `fruc_vulkan` is a filter of FFmpeg's and keeps each frame's own
        // time; the others are VapourSynth scripts.
        if engine != Engine::FrucVulkan
            && let Some(unfit) = self.unfit(picture)
        {
            return Some(unfit);
        }
        if picture.height > settings.max_height {
            return Some("higher than the Motion Smoothing page allows");
        }
        let fitting = self.fitting(size);
        match fitting.filter(|fitting| fitting.knows(engine)) {
            Some(fitting) if fitting.fits(engine, preset) => None,
            Some(_) => Some(TOO_SLOW),
            None if large(picture.width, picture.height) => {
                Some(if crate::calibration::ENGINES.contains(&engine) {
                    "not calibrated yet"
                } else {
                    "it is not measured, so it runs up to 1080p only"
                })
            }
            None => None,
        }
    }

    /// Why mpv's `vapoursynth` filter cannot take this file's frames as
    /// `picture` (`None`: it can). It refuses a size its colour planes do
    /// not divide, and the scripts count the frames at the container's rate.
    fn unfit(&self, picture: Picture) -> Option<&'static str> {
        if self.interlaced {
            Some("interlaced video")
        } else if picture.width % 2 == 1 || picture.height % 2 == 1 {
            Some("a picture of an odd size")
        } else {
            None
        }
    }

    /// RIFE's engines for the page's `chosen` one, best first, at `size`:
    /// the whole search, then the half-size one, which does less work. Who
    /// chose the half-size search gets the whole one on pictures up to 720p
    /// only, where it is the better and costs no more than the other does on
    /// a 1440p one. RIFE on ncnn stands in while TensorRT's engines are not
    /// ready.
    fn rifes(&self, chosen: Engine, size: usize) -> Vec<Engine> {
        let there = |engine: Engine| self.engines.missing(engine).is_none();
        let (mut whole, mut half) = chosen.pair();
        if chosen.is_trt() && !there(whole) && !there(half) {
            (whole, half) = Engine::Rife.pair();
        }
        let small = self
            .picture(chosen, size)
            .is_some_and(|picture| is_small(picture.width, picture.height));
        let engines = if chosen.is_half() && !small && there(half) {
            vec![half]
        } else {
            vec![whole, half]
        };
        engines
            .into_iter()
            .filter(|engine| there(*engine))
            .collect()
    }

    /// The steps that may run here, best first, and why the last one that
    /// may not does not ([`Ladder`]).
    fn ladder(&self, settings: &SmoothingSettings) -> Ladder {
        if settings.engine == Engine::Automatic {
            return self.automatic(settings);
        }
        let mut ladder = Ladder::default();
        let chosen = settings.engine;
        let sizes = 0..=self.smaller.len();
        if chosen.is_rife() {
            for size in sizes.clone() {
                let below = !ladder.rungs.is_empty();
                for engine in self.rifes(chosen, size) {
                    // Past a size that runs, a smaller one is a step down.
                    if !below || engine.is_half() {
                        self.climb(settings, &mut ladder, (engine, settings.preset, size));
                    }
                }
            }
        } else if chosen != Engine::MvTools {
            self.climb(settings, &mut ladder, (chosen, settings.preset, 0));
        }
        // In the place of an engine that is not here MVTools takes the
        // page's preset; as a step down from one that is, Medium at most.
        let gone = if chosen.is_rife() {
            self.rifes(chosen, 0).is_empty()
        } else {
            self.engines.missing(chosen).is_some()
        };
        let mut best = if chosen == Engine::MvTools || gone {
            settings.preset
        } else {
            settings.preset.min(Preset::Medium)
        };
        let before = ladder.rungs.len();
        for size in sizes {
            self.climb(settings, &mut ladder, (Engine::MvTools, best, size));
            if ladder.rungs.len() > before {
                // MVTools' better presets take longer at 1080p than its Fast
                // does at 1440p: no step down.
                best = Preset::Fast;
            }
        }
        ladder
    }

    /// The steps of [`Engine::Automatic`], in the order of how close the new
    /// frames came to real ones (`docs/spikes/m18-smoothing.md`, "The
    /// automatic choice"):
    ///
    /// * RIFE with the whole search, at the largest of the profile's sizes
    ///   that keeps the rate and then the smaller ones;
    /// * where it does at none, RIFE with the half-size search: before
    ///   MVTools on a [`large`] picture, and on others only where MVTools'
    ///   first step would be Fast on such a picture, or there is none;
    /// * MVTools with the presets of [`Picture::best_mvtools`].
    ///
    /// RIFE only where the calibration measured it as fast enough: guessed,
    /// a graphics card that is not would start each film with dropped
    /// frames.
    fn automatic(&self, settings: &SmoothingSettings) -> Ladder {
        let mut ladder = Ladder::default();
        let sizes = || 0..=self.smaller.len();
        for size in sizes() {
            self.add_rife(settings, &mut ladder, WHOLE_SEARCH, size);
        }
        let whole = !ladder.rungs.is_empty();
        let is_large = |size| {
            self.picture(Engine::Rife, size)
                .is_some_and(|picture| large(picture.width, picture.height))
        };
        if !whole {
            for size in sizes().filter(|size| is_large(*size)) {
                self.add_rife(settings, &mut ladder, HALF_SIZE_SEARCH, size);
            }
        }
        let mvtools = self.best_mvtools(settings);
        let enough = mvtools
            .rungs
            .first()
            .is_some_and(|rung| is_large(rung.size) || rung.preset > Preset::Fast);
        if !whole && !enough {
            for size in sizes().filter(|size| !is_large(*size)) {
                self.add_rife(settings, &mut ladder, HALF_SIZE_SEARCH, size);
            }
        }
        ladder.rungs.extend(mvtools.rungs);
        ladder.why = mvtools.why;
        ladder
    }

    /// MVTools' steps of [`Facts::automatic`].
    fn best_mvtools(&self, settings: &SmoothingSettings) -> Ladder {
        let mut ladder = Ladder::default();
        for size in 0..=self.smaller.len() {
            if !self.stands_in(settings, Engine::MvTools, size) {
                continue;
            }
            // What is lighter than a step above is Fast at a smaller size.
            let presets: &[Preset] = match self.picture(Engine::MvTools, size) {
                Some(picture) if ladder.rungs.is_empty() => picture.best_mvtools(),
                _ => &[Preset::Fast],
            };
            for preset in presets {
                let rung = Rung {
                    engine: Engine::MvTools,
                    preset: *preset,
                    size,
                };
                match self.refusal(settings, rung) {
                    None => ladder.rungs.push(rung),
                    Some(why) => ladder.why = why,
                }
            }
        }
        ladder
    }

    /// Adds the first of `engines` that is known to keep the rate at `size`.
    /// RIFE on ncnn stands in where TensorRT's engine is not ready, or takes
    /// no picture of that size.
    fn add_rife(
        &self,
        settings: &SmoothingSettings,
        ladder: &mut Ladder,
        engines: [Engine; 2],
        size: usize,
    ) {
        let rung = engines
            .into_iter()
            .filter(|engine| self.stands_in(settings, *engine, size))
            .flat_map(|engine| {
                RIFE_PRESETS.map(|preset| Rung {
                    engine,
                    preset,
                    size,
                })
            })
            .find(|rung| self.unmeasured(settings, *rung).is_none());
        ladder.rungs.extend(rung);
    }

    /// [`Facts::refusal`], which also takes an engine the calibration has not
    /// measured for refused.
    fn unmeasured(&self, settings: &SmoothingSettings, rung: Rung) -> Option<&'static str> {
        self.refusal(settings, rung).or_else(|| {
            let known = self
                .fitting(rung.size)
                .is_some_and(|fitting| fitting.knows(rung.engine));
            (!known).then_some("not calibrated yet")
        })
    }

    /// Why [`Engine::Automatic`] runs `engine` on `picture`, for the settings
    /// window: what keeps RIFE's whole search from the next larger picture,
    /// or from any.
    fn automatic_reason(
        &self,
        settings: &SmoothingSettings,
        engine: Engine,
        picture: Picture,
    ) -> String {
        const BEST: &str = "RIFE's new frames come closest to real ones";
        let whole = engine.is_rife() && !engine.is_half();
        let runs = |size: &usize| self.picture(engine, *size) == Some(picture);
        let size = if whole {
            // The profile leaves sizes out: a 1440p screen's next smaller
            // picture is the second of `smaller`.
            let Some(larger) = (0..=self.smaller.len())
                .take_while(|size| !runs(size))
                .filter(|size| self.picture(engine, *size).is_some())
                .last()
            else {
                return format!("{BEST}, and it keeps the rate here");
            };
            larger
        } else {
            (0..=self.smaller.len())
                .rev()
                .find(|size| {
                    WHOLE_SEARCH
                        .into_iter()
                        .any(|rife| self.stands_in(settings, rife, *size))
                })
                .unwrap_or(0)
        };
        let why = self.no_whole_search(settings, size);
        if whole {
            format!("{BEST}; {why}")
        } else if engine.is_rife() {
            format!("{BEST}; with the whole search {why}")
        } else {
            format!("RIFE would come closer to real frames, but {why}")
        }
    }

    /// Why RIFE's whole search does not run at `size`.
    fn no_whole_search(&self, settings: &SmoothingSettings, size: usize) -> String {
        let here = WHOLE_SEARCH
            .into_iter()
            .filter(|engine| self.engines.missing(*engine).is_none());
        // One preset that may run is enough; what does was left for dropped
        // frames or the power budget, which the notice and the log told.
        let whys: Vec<_> = here
            .map(|engine| {
                let why = RIFE_PRESETS
                    .map(|preset| {
                        self.unmeasured(
                            settings,
                            Rung {
                                engine,
                                preset,
                                size,
                            },
                        )
                    })
                    .into_iter()
                    .reduce(Option::and)
                    .flatten();
                let takes = self.picture(engine, size).is_some_and(|picture| {
                    crate::calibration::takes(engine, picture.width, picture.height)
                });
                (why, takes)
            })
            .collect();
        let at = self
            .picture(Engine::Rife, size)
            .map(|picture| format!("at {}x{}", picture.width, picture.height))
            .unwrap_or_default();
        if whys.iter().any(|(why, _)| why.is_none()) {
            format!("{at} it dropped frames or gave way to the power budget")
        } else if whys.contains(&(Some(TOO_SLOW), true)) {
            format!("{at} it does not keep the rate here")
        } else if whys.contains(&(Some(TOO_SLOW), false)) {
            let (width, height) = TRT_LARGEST;
            format!("TensorRT takes pictures up to {width}x{height}")
        } else {
            let why = whys.into_iter().find_map(|(why, _)| why);
            let missing = self.engines.missing(Engine::Rife);
            format!("it cannot run: {}", why.or(missing).unwrap_or_default())
        }
    }

    /// What the calibration says of the picture at `size`.
    fn fitting(&self, size: usize) -> Option<crate::calibration::Fitting> {
        match size.checked_sub(1) {
            None => self.fitting,
            Some(smaller) => self
                .smaller
                .get(smaller)
                .copied()
                .flatten()
                .and_then(|smaller| smaller.fitting),
        }
    }

    /// Whether `engine` may work at `size`: a smaller one is for what the
    /// calibration found too slow at the first; one it did not measure, or
    /// higher than the page allows, has no business there.
    fn stands_in(&self, settings: &SmoothingSettings, engine: Engine, size: usize) -> bool {
        let first = Rung {
            engine,
            preset: Preset::Fast,
            size: 0,
        };
        size == 0
            || (self.picture(engine, size).is_some()
                && self
                    .refusal(settings, first)
                    .is_none_or(|why| why == TOO_SLOW))
    }

    /// Adds `engine`'s steps at `size` to the ladder, from the preset `best`
    /// down to Fast.
    fn climb(
        &self,
        settings: &SmoothingSettings,
        ladder: &mut Ladder,
        (engine, best, size): (Engine, Preset, usize),
    ) {
        let rung = |preset| Rung {
            engine,
            preset,
            size,
        };
        if !self.stands_in(settings, engine, size) {
            return;
        }
        for preset in Preset::ALL.into_iter().rev().filter(|step| *step <= best) {
            match self.refusal(settings, rung(preset)) {
                None => ladder.rungs.push(rung(preset)),
                Some(why) => ladder.why = why,
            }
        }
    }
}

/// One step of the plan: an engine, its preset and which of the sizes it
/// works on ([`Facts::picture`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rung {
    engine: Engine,
    preset: Preset,
    size: usize,
}

/// The steps the plan can take ([`Facts::ladder`]).
#[derive(Debug, Default)]
struct Ladder {
    rungs: Vec<Rung>,
    /// Why the last step that may not run does not: the plan's reason for
    /// Blend when none may.
    why: &'static str,
}

/// RIFE's engines for [`Facts::automatic`], the faster first: the same
/// frames, on TensorRT and on ncnn.
const WHOLE_SEARCH: [Engine; 2] = [Engine::RifeTrt, Engine::Rife];
const HALF_SIZE_SEARCH: [Engine; 2] = [Engine::RifeTrtHalf, Engine::RifeHalf];

/// RIFE's presets for [`Facts::automatic`]: they make the same frames with
/// fewer or more of the graphics card's threads. Medium, and another where
/// only that keeps the rate: on a card with little memory it can be Fast.
const RIFE_PRESETS: [Preset; 3] = [Preset::Medium, Preset::Quality, Preset::Fast];

/// Whether a picture gets RIFE's whole search whichever is chosen: up to
/// 720p, where the half-size one is the least exact and saves the least.
fn is_small(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) <= 1280 * 720
}

/// The picture an engine works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// The size is not the video's own: RVP's filters or the screen
    /// changed it.
    pub resized: bool,
    /// It is made smaller for the engine first.
    pub fit: Option<Fit>,
}

impl Picture {
    /// MVTools' presets for it, the one whose new frames came closest to
    /// real ones first (`docs/spikes/m18-smoothing.md`, "The automatic
    /// choice"). Quality adds nothing to Medium up to 1080p; above, Medium
    /// searches as Fast does and is no better, and at 2160p Quality is not
    /// either.
    fn best_mvtools(self) -> &'static [Preset] {
        if !large(self.width, self.height) {
            &[Preset::Medium, Preset::Fast]
        } else if u64::from(self.width) * u64::from(self.height) <= 2560 * 1440 {
            &[Preset::Quality, Preset::Fast]
        } else {
            &[Preset::Fast]
        }
    }
}

/// Whether a picture is larger than 1080p, by its lines or its pixels (a
/// 2560x1066 film has a third more than 1080p). This one border decides
/// how MVTools searches ([`half_search`]), that the plan needs a
/// calibration ([`Facts::refusal`]), and which measurements stand for which
/// pictures (`crate::calibration`): MVTools' scripts differ on its two
/// sides, so a speed measured on one says nothing of the other.
#[must_use]
pub fn large(width: u32, height: u32) -> bool {
    height > 1080 || u64::from(width) * u64::from(height) > 1920 * 1080
}

/// The motion-compensated engines this machine has, without those the
/// calibration found not to run.
// One flag an engine: a set would hide which engine each test sets.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Engines {
    /// A VapourSynth runtime with MVTools.
    pub mvtools: bool,
    /// RIFE's plugin and model next to the runtime.
    pub rife: bool,
    /// The same with the half-size search's model (`crate::rife_half`).
    pub rife_half: bool,
    /// libmpv's FFmpeg has `fruc_vulkan`.
    pub fruc: bool,
    /// RIFE (TensorRT) is installed, and the calibration built and
    /// measured its engine for this card.
    pub rife_trt: bool,
    /// The same for its half-size search.
    pub rife_trt_half: bool,
}

impl Engines {
    /// Why this machine cannot run `engine` at all (`None`: it can).
    fn missing(self, engine: Engine) -> Option<&'static str> {
        let (there, why) = match engine {
            Engine::Automatic | Engine::Blend => (true, ""),
            Engine::MvTools => (self.mvtools, "MVTools is missing or did not run here"),
            Engine::Rife => (self.rife, "RIFE is missing or did not run here"),
            Engine::RifeHalf => (self.rife_half, "it is missing or did not run here"),
            Engine::RifeTrt => (self.rife_trt, "TensorRT's engine is not ready here"),
            Engine::RifeTrtHalf => (self.rife_trt_half, "TensorRT's engine is not ready here"),
            Engine::FrucVulkan => (
                self.fruc,
                "it needs the Vulkan renderer and an RTX 30 card or later",
            ),
        };
        (!there).then_some(why)
    }
}

/// The GPU power budget's smoothing steps that are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Lightened {
    /// One preset lighter (RIFE gives way to MVTools).
    pub lighter: bool,
    /// Blend instead of motion compensation.
    pub blend: bool,
    /// Off.
    pub off: bool,
    /// Steps taken because the output dropped frames while the file
    /// played (`App::smoothing_watch`): a lighter preset, then RIFE or
    /// `fruc_vulkan` give way to MVTools, then Blend.
    pub dropped: u8,
    /// Such steps taken while the lighter step was: with RIFE that one goes
    /// to MVTools, whose drops say nothing of RIFE once it is given back.
    pub below: u8,
}

/// What runs for the file that plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Nothing; why, for the status.
    Off(&'static str),
    /// mpv's interpolation at the display's rate; why in place of the
    /// engine the settings ask for, for the status (empty: they ask for
    /// Blend).
    Blend(&'static str),
    /// RVP's filter: a motion-compensated engine, its preset and the rate
    /// it makes (a fraction).
    Filter {
        engine: Engine,
        preset: Preset,
        rate: (u64, u64),
        picture: Picture,
    },
}

impl Plan {
    /// A VapourSynth script runs, which tells the time by counting the
    /// frames it gets.
    #[must_use]
    pub fn counts_frames(&self) -> bool {
        matches!(self, Plan::Filter { engine, .. } if *engine != Engine::FrucVulkan)
    }

    /// The status's text: `MVTools Medium, 59.94 fps`, with the picture's
    /// size where it is not the video's (`MVTools Fast, 59.94 fps at
    /// 2560x1440`), `Blend (not calibrated yet)`, `Off (SVP is attached)`.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Plan::Off("off") => "Off".to_owned(),
            Plan::Off(reason) => format!("Off ({reason})"),
            Plan::Blend("") => "Blend".to_owned(),
            Plan::Blend(reason) => format!("Blend ({reason})"),
            Plan::Filter {
                engine,
                preset,
                rate,
                picture,
            } => {
                let mut text = format!(
                    "{} {}, {:.2} fps",
                    engine.text(),
                    preset.text(),
                    per_second(*rate)
                );
                if picture.resized {
                    let _ = write!(text, " at {}x{}", picture.width, picture.height);
                }
                text
            }
        }
    }
}

/// The frames a second of a rate.
fn per_second(rate: (u64, u64)) -> f64 {
    // Rates are small fractions, far inside f64's exact range.
    #[allow(clippy::cast_precision_loss)]
    let fps = rate.0 as f64 / rate.1.max(1) as f64;
    fps
}

/// A frame rate as a fraction: within 0.05 % of an NTSC rate (half the
/// distance to the whole number) that rate's /1001, near a whole number
/// that number, others to a thousandth.
#[must_use]
pub fn rational(fps: f64) -> (u64, u64) {
    for base in [24_000_u64, 30_000, 48_000, 60_000, 120_000, 144_000] {
        // Small whole numbers; exact in f64.
        #[allow(clippy::cast_precision_loss)]
        let ntsc = base as f64 / 1001.0;
        if (fps - ntsc).abs() < ntsc * 0.0005 {
            return (base, 1001);
        }
    }
    if (fps - fps.round()).abs() < 0.05 {
        // A frame rate is a small positive number.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        return (fps.round().max(1.0) as u64, 1);
    }
    // As above.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let thousandths = (fps * 1000.0).round().max(1.0) as u64;
    (thousandths, 1000)
}

/// The rate `target` asks for, as a fraction: the display's (twice the
/// source's while the display's is unknown), twice the source's, or a
/// number. `None` without the rates it needs.
#[must_use]
pub fn target_rate(target: &str, source_fps: f64, display_fps: f64) -> Option<(u64, u64)> {
    let double = || {
        (source_fps > 0.0)
            .then(|| rational(source_fps))
            .map(|(n, d)| (n * 2, d))
    };
    match target {
        "display" if display_fps > 1.0 => Some(rational(display_fps)),
        "display" | "2x" => double(),
        number => number
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .map(|n| (n, 1)),
    }
}

/// The most frames an engine makes of one of the source's. mpv tells
/// `VapourSynth` of a clip without an end (a sixteenth of the largest `int`
/// in frames), and from 16 times as many on `MVTools`' count of its own
/// overflows, which ends the process: a clip of 1 fps, 8 fps on a 144 Hz
/// screen, a film on a 480 Hz one.
const MOST_FRAMES: f64 = 15.0;

/// What runs, from the settings, the file and the machine, and the GPU
/// power budget's steps (the module's documentation).
#[must_use]
pub fn plan(settings: &SmoothingSettings, facts: &Facts, lightened: Lightened) -> Plan {
    if !settings.enabled {
        return Plan::Off("off");
    }
    if facts.height == 0 {
        return Plan::Off("no video");
    }
    if facts.svp_attached {
        return Plan::Off("SVP is attached");
    }
    if facts.svp_waiting {
        return Plan::Off("waiting for SVP");
    }
    if facts.script_slot {
        return Plan::Off("RVP's VapourSynth script runs");
    }
    if lightened.off {
        return Plan::Off("the GPU power budget");
    }
    let Some(rate) = target_rate(&settings.target, facts.source_fps, facts.display_fps) else {
        return Plan::Off("the frame rate is unknown");
    };
    if facts.source_fps > 0.0 && per_second(rate) <= facts.source_fps * 1.05 {
        return Plan::Off("the video plays at that rate already");
    }
    if settings.engine == Engine::Blend {
        return Plan::Blend("");
    }
    let most = facts.source_fps * MOST_FRAMES;
    let too_many = |rate| facts.source_fps > 0.0 && per_second(rate) > most;
    // A 480 Hz screen: each frame twice.
    let rate = if settings.target == "display" && too_many(rate) {
        (rate.0, rate.1 * 2)
    } else {
        rate
    };
    if too_many(rate) {
        return Plan::Blend("the video has too few frames a second");
    }
    if lightened.blend {
        return Plan::Blend("the GPU power budget");
    }
    // The calibration's start: the first step that keeps the rate with
    // room, or why the last one, MVTools Fast, does not run.
    let ladder = facts.ladder(settings);
    let Some(first) = ladder.rungs.first().copied() else {
        return Plan::Blend(ladder.why);
    };
    let rife = first.engine.is_rife();
    let lighter = ladder.rungs.iter().position(|rung| {
        if rife {
            rung.engine == Engine::MvTools
        } else {
            rung.engine != first.engine || rung.preset <= first.preset.lighter()
        }
    });
    let (dropped, below) = (usize::from(lightened.dropped), usize::from(lightened.below));
    let at = match (lightened.lighter, lighter) {
        (true, None) => return Plan::Blend("the GPU power budget"),
        (true, Some(lighter)) if rife => lighter.max(dropped) + below,
        (true, Some(lighter)) => lighter + dropped + below,
        (false, Some(mvtools)) if rife && dropped < mvtools => dropped,
        (false, _) => dropped + below,
    };
    let step = ladder.rungs.get(at);
    let Some((rung, picture)) =
        step.and_then(|rung| Some((*rung, facts.picture(rung.engine, rung.size)?)))
    else {
        return Plan::Blend("frames were dropped");
    };
    Plan::Filter {
        engine: rung.engine,
        preset: rung.preset,
        rate,
        picture,
    }
}

/// Why `plan` runs something else than the page's engine at the size the
/// profile starts from, for the settings window (`None`: it does run it, or
/// the plan's own text says why).
#[must_use]
pub fn instead(settings: &SmoothingSettings, facts: &Facts, plan: &Plan) -> Option<String> {
    let Plan::Filter {
        engine, picture, ..
    } = plan
    else {
        return None;
    };
    if settings.engine == Engine::Automatic {
        return Some(facts.automatic_reason(settings, *engine, *picture));
    }
    let chosen = settings.engine;
    let wanted = facts.picture(chosen, 0)?;
    if (*engine, *picture) == (chosen, wanted) {
        return None;
    }
    if chosen.is_half() && *engine == chosen.pair().0 && is_small(picture.width, picture.height) {
        return Some("pictures up to 720p get the whole search".to_owned());
    }
    // The lightest preset says whether any runs there: one that does was
    // left for dropped frames or the power budget, which the notice and the
    // log told.
    let why = Preset::ALL
        .into_iter()
        .map(|preset| {
            facts.refusal(
                settings,
                Rung {
                    engine: chosen,
                    preset,
                    size: 0,
                },
            )
        })
        .reduce(Option::and)??;
    let takes = crate::calibration::takes(chosen, wanted.width, wanted.height);
    Some(if why == TOO_SLOW && !takes {
        let (width, height) = TRT_LARGEST;
        format!("{} takes pictures up to {width}x{height}", chosen.text())
    } else if why == TOO_SLOW {
        format!(
            "{} does not keep the rate here at {}x{}",
            chosen.text(),
            wanted.width,
            wanted.height
        )
    } else {
        format!("{}: {why}", chosen.text())
    })
}

impl Lightened {
    /// With `steps` more for dropped frames.
    #[must_use]
    pub fn stepped(self, steps: u8) -> Self {
        let (dropped, below) = if self.lighter {
            (self.dropped, self.below.saturating_add(steps))
        } else {
            (self.dropped.saturating_add(steps), self.below)
        };
        Self {
            dropped,
            below,
            ..self
        }
    }
}

/// The steps of dropped frames ([`Lightened::stepped`]) that take the plan
/// past its engine at its picture's size, as [`plan`] takes them; at most
/// twelve.
#[must_use]
pub fn steps_past(settings: &SmoothingSettings, facts: &Facts, lightened: Lightened) -> u8 {
    let at = |steps: u8| match plan(settings, facts, lightened.stepped(steps)) {
        Plan::Filter {
            engine, picture, ..
        } => Some((engine, picture)),
        _ => None,
    };
    let running = at(0);
    (1..=12).find(|steps| at(*steps) != running).unwrap_or(12)
}

/// What a script and its filter are made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Work {
    pub engine: Engine,
    pub preset: Preset,
    /// The source's frames a second and the ones to make, as fractions.
    pub source: (u64, u64),
    pub rate: (u64, u64),
    /// The size of the pictures they get.
    pub width: u32,
    pub height: u32,
}

// The numbers of the reserve ([`Work::queue`]) and of the work done at
// once, measured on the host on 2026-12-31 with the calibration's picture
// (`docs/spikes/m18-smoothing.md`).

/// The finished frames kept ahead, in seconds of the output. What takes the
/// processors for shorter than this shows no dropped frame: on a 4K film
/// 384 of 385 dropped frames fell into bursts of 1 to 3 s of other
/// programs' load, which a quarter of a second did not outlast. At 2160p
/// (Fast), a load on every processor for 2 s cost 7 of 240 frames with this
/// reserve and 50 without it. A seek takes about 0.08 s longer.
pub const RESERVE: f64 = 0.75;

/// The most memory the queues on both sides of a script may take, the
/// decoded frames before it and the finished ones after it: at 2160p about
/// 1 GB each. It bounds these only: what the engine itself works in is two
/// to four times as much ([`Work::memory`]).
pub const RESERVE_BYTES: u64 = 2 << 30;

/// What MVTools' scripts work in above 1080p, in bytes a pixel of the
/// picture they get, at Fast, Medium and Quality: the whole process with a
/// 10-bit 2160p film and 16 threads, 3.0 and 4.3 GB at 1440p, 6.1, 8.8 and
/// 12.7 GB at 2160p (`docs/spikes/m18-smoothing.md`). On Windows the
/// script alone took less: 2.9 GB for Medium at 1440p, 5.4 GB at 2160p, and
/// [`MVTOOLS_AT_ONCE`]'s 24 threads up to 0.9 GB more than 16.
pub const MVTOOLS_BYTES: [u64; 3] = [800, 1150, 1550];

/// The frames MVTools works on at once; a machine with fewer processors
/// works on as many as it has. The host's runs of 2026-11-04 (Quality,
/// 1080p23.976 at 59.94, 64 threads), when frames asked for ahead were also
/// the ones worked on: 12 to 24 dropped none, 8 fell short of the rate, 32
/// dropped one in 48 s and 64 dropped 162. Those of 2026-12-31, frames a
/// second with 16, 24 and 32, quiet and with half of the processors taken:
/// Medium at 1440p 158, 157, 152 and 120, 140, 144; Fast at 2160p 72, 82,
/// 75 and 59, 66, 70.
pub const MVTOOLS_AT_ONCE: u32 = 24;

/// The frames RIFE works on at once: they keep its GPU threads busy.
pub const RIFE_AT_ONCE: u32 = 8;

/// The source's frames mpv keeps for a script beyond those the frames
/// asked for lie over: the engines look one or two frames further, the
/// cuts' part ([`cut_script`]) three back. A script that asks for one mpv
/// has let go fails.
const SOURCE_SPARE: f64 = 8.0;

/// The most mpv's `concurrent-frames` takes.
const MOST_ASKED: u32 = 99;

/// The queues of mpv's `vapoursynth` filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Queue {
    /// `buffered-frames`: the decoded frames kept for the script, as a
    /// multiple of `asked`.
    pub buffered: u32,
    /// `concurrent-frames`: the frames asked for ahead, and so the most
    /// that stand finished.
    pub asked: u32,
}

impl Work {
    /// The frames worked on at once (the script's `core.num_threads`).
    #[must_use]
    pub fn at_once(&self) -> u32 {
        if self.engine.is_rife() {
            RIFE_AT_ONCE
        } else {
            MVTOOLS_AT_ONCE
        }
    }

    /// How far ahead mpv asks for frames: [`RESERVE`] of the output within
    /// [`RESERVE_BYTES`], and never fewer than are worked on at once.
    ///
    /// The script's own thread limit makes this a reserve only: asked for
    /// without it, 64 frames were worked on at once, and the frame due next
    /// waited for its turn. A seek waits for the frames whose work has
    /// begun, about as many as the threads; the others end at once.
    #[must_use]
    pub fn queue(&self) -> Queue {
        let rate = per_second(self.rate);
        let share = per_second(self.source) / rate;
        let buffered = |asked: u32| {
            let frames = f64::from(asked);
            // A small whole number.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let buffered = ((frames * share + SOURCE_SPARE) / frames).ceil() as u32;
            buffered.clamp(1, 8)
        };
        // As above.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mut asked = ((RESERVE * rate).ceil() as u32).clamp(self.at_once(), MOST_ASKED);
        // Ten bits of 4:2:0, the largest frames films come in: three bytes
        // a pixel.
        let frame = u64::from(self.width) * u64::from(self.height) * 3;
        let bytes = |asked: u32| frame * u64::from(asked) * u64::from(1 + buffered(asked));
        while asked > self.at_once() && bytes(asked) > RESERVE_BYTES {
            asked -= 1;
        }
        Queue {
            buffered: buffered(asked),
            asked,
        }
    }

    /// The memory a [`large`] picture's MVTools script works in, both queues
    /// included, in bytes ([`MVTOOLS_BYTES`]); `None` where it was not
    /// measured.
    #[must_use]
    pub fn memory(&self) -> Option<u64> {
        let pixels = u64::from(self.width) * u64::from(self.height);
        (self.engine == Engine::MvTools && large(self.width, self.height)).then(|| {
            pixels
                * match self.preset {
                    Preset::Fast => MVTOOLS_BYTES[0],
                    Preset::Medium => MVTOOLS_BYTES[1],
                    Preset::Quality => MVTOOLS_BYTES[2],
                }
        })
    }

    /// Whether MVTools looks for the motion on a half-size picture and
    /// moves the full one by it ([`half_search`]). Quality keeps the search
    /// on the full picture.
    #[must_use]
    pub fn half_search(&self) -> bool {
        self.engine == Engine::MvTools
            && self.preset != Preset::Quality
            && large(self.width, self.height)
    }
}

/// What a script does beside its engine's work.
#[derive(Debug, Clone, Copy, Default)]
pub struct Parts<'a> {
    /// Seconds of the original first ([`SmoothingSettings::original_for`]).
    pub original: u32,
    /// The cut threshold ([`scene_threshold`]).
    pub scene: Option<f64>,
    /// The file whose change tells the script that playback runs
    /// ([`original_script`]; none where nothing writes one).
    pub sign: Option<&'a Path>,
    /// The calibration's moving picture takes the place of the video's
    /// ([`CALIBRATION_PICTURE`]).
    pub calibration: bool,
    /// Where the script asks for a TensorRT engine that is not built
    /// (`crate::tensorrt::build_engine`; none: it only fails).
    pub request: Option<&'a Path>,
}

/// The calibration's picture, a part of its script: 10 bits, a texture with
/// grain that moves two ways in three bands. It is made once, and each
/// frame is cut out of it, which costs next to nothing beside an engine.
/// Its names stay inside one function: a script's parts share theirs.
pub const CALIBRATION_PICTURE: &str = include_str!("calibration_picture.py");

/// The engines' files a script loads.
#[derive(Debug, Clone, Copy, Default)]
pub struct Files<'a> {
    /// RIFE's ncnn plugin and model.
    pub rife: Option<(&'a Path, &'a Path)>,
    /// The model with the half-size search for the same plugin
    /// (`crate::rife_half::make_ncnn`).
    pub rife_half: Option<&'a Path>,
    /// MVTools' plugin where the runtime does not load it itself.
    pub mvtools: Option<&'a Path>,
    /// RIFE (TensorRT): the install folder (`crate::tensorrt`: `vstrt.dll`
    /// and NVIDIA's libraries next to it) and vs-mlrt's `vsmlrt.py` in the
    /// package.
    pub tensorrt: Option<(&'a Path, &'a Path)>,
    /// The models folder of its half-size search
    /// (`crate::rife_half::make_trt`).
    pub tensorrt_half: Option<&'a Path>,
}

/// The clip RIFE's scripts convert to RGB: its frames without the mark of
/// interlaced ones, which RIFE takes as whole pictures anyway. For a marked
/// frame zimg wants a height that divides by four in 4:2:0, and a picture
/// made smaller for the screen may have 810 or 946 lines: the script then
/// failed, and mpv played on without it.
const PROGRESSIVE: &str = "core.std.SetFieldBased(clip, 0)";

/// The lines that name RIFE's `model` for Windows in ASCII as `model`. The
/// plugin looks for the model by the bytes of its path, which Windows reads
/// in the system's code page: under a folder with other letters, such as an
/// account's name, it was not found ("failed to load model", the test VM,
/// 2026-12-31). That folder's short name has none. The model's own name
/// stays: the plugin knows RIFE's version by it.
fn short_folder(model: &Path) -> String {
    format!(
        "import ctypes, os\n\
         folder, name = os.path.split({})\n\
         short = ctypes.create_unicode_buffer(1024)\n\
         if ctypes.windll.kernel32.GetShortPathNameW(folder, short, 1024):\n    \
         folder = short.value\n\
         model = os.path.join(folder, name)\n",
        python_path(model)
    )
}

/// RIFE v4.6 on ncnn; the presets are its GPU threads (1, 2 and 4). The
/// plugin fills the frames up to multiples of 32 itself; the half-size
/// search wants [`crate::rife_half::MULTIPLE`].
fn rife_script(text: &mut String, work: &Work, plugin: &Path, model: &Path) {
    let threads = match work.preset {
        Preset::Fast => 1,
        Preset::Medium => 2,
        Preset::Quality => 4,
    };
    let _ = write!(
        text,
        "core.std.LoadPlugin({plugin})\n\
         matrix = '709' if clip.height > 576 else '170m'\n\
         rgb = core.resize.Bicubic({PROGRESSIVE}, format=vs.RGBS, matrix_in_s=matrix)\n",
        plugin = python_path(plugin),
    );
    let half = work.engine.is_half();
    if half {
        let _ = write!(
            text,
            "more = (-clip.width % {multiple}, -clip.height % {multiple})\n\
             if any(more):\n    \
             rgb = core.std.AddBorders(rgb, right=more[0], bottom=more[1])\n",
            multiple = crate::rife_half::MULTIPLE,
        );
    }
    let model = if cfg!(windows) && !model.to_string_lossy().is_ascii() {
        text.push_str(&short_folder(model));
        "model".to_owned()
    } else {
        python_path(model)
    };
    let _ = writeln!(
        text,
        "rgb = core.rife.RIFE(rgb, model_path={model}, fps_num={num}, fps_den={den}, \
         gpu_thread={threads})",
        num = work.rate.0,
        den = work.rate.1,
    );
    if half {
        text.push_str(
            "if any(more):\n    rgb = core.std.Crop(rgb, right=more[0], bottom=more[1])\n",
        );
    }
    text.push_str("clip = core.resize.Bicubic(rgb, format=clip.format.id, matrix_s=matrix)\n");
}

/// The shapes of RIFE (TensorRT)'s engine, as SVP builds its own: one
/// engine for every picture from 128x128 to [`TRT_LARGEST`], fastest at
/// 1920x1088.
pub const TRT_LARGEST: (u32, u32) = (2560, 1440);

/// RIFE v4.6 through vs-mlrt's TensorRT backend (fp16, frames padded to
/// multiples of 32 and cropped back, 1080 to 1088): `vsmlrt.RIFE` with the
/// rate's ratio, its engine in the install folder's `engines`; the presets
/// are its CUDA streams (1, 2 and 3).
///
/// vs-mlrt runs `trtexec` out of the script for an engine that is not
/// there, two minutes on the host's RTX 30-series card, and `VapourSynth`
/// evaluates one script at a time in a process: a film opened meanwhile
/// stood still, and the window with it. So the script fails instead, and
/// writes the command into `request` for RVP to run
/// (`crate::tensorrt::build_engine`).
///
/// `half` is the models folder of the half-size search: `vsmlrt.py` looks
/// for its models in one folder for the whole module, and every script of
/// the process shares Python's modules, so that search has a copy of the
/// module of its own. Its frames are padded to multiples of 64, and its
/// engine takes as much more. Engines are named by their model's checksum.
fn rife_trt_script(
    text: &mut String,
    work: &Work,
    folder: &Path,
    scripts: &Path,
    half: Option<&Path>,
    request: Option<&Path>,
) {
    let (source, rate) = (work.source, work.rate);
    let streams = match work.preset {
        Preset::Fast => 1,
        Preset::Medium => 2,
        Preset::Quality => 3,
    };
    let multiple = if half.is_some() {
        crate::rife_half::MULTIPLE
    } else {
        32
    };
    let _ = write!(
        text,
        "import json\n\
         import sys\n\
         import types\n\
         from fractions import Fraction\n\
         core.std.LoadPlugin({vstrt})\n",
        vstrt = python_path(&folder.join(crate::tensorrt::VSTRT)),
    );
    let _ = if let Some(models) = half {
        write!(
            text,
            "import importlib.util\n\
             vsmlrt = sys.modules.get('rvp_vsmlrt_half')\n\
             if vsmlrt is None:\n    \
             spec = importlib.util.spec_from_file_location('rvp_vsmlrt_half', {module})\n    \
             vsmlrt = importlib.util.module_from_spec(spec)\n    \
             sys.modules['rvp_vsmlrt_half'] = vsmlrt\n    \
             try:\n        \
             spec.loader.exec_module(vsmlrt)\n    \
             except BaseException:\n        \
             del sys.modules['rvp_vsmlrt_half']\n        \
             raise\n\
             vsmlrt.models_path = {models}\n",
            module = python_path(&scripts.join("vsmlrt.py")),
            models = python_path(models),
        )
    } else {
        write!(
            text,
            "if {scripts} not in sys.path:\n    sys.path.insert(0, {scripts})\n\
             import vsmlrt\n",
            scripts = python_path(scripts),
        )
    };
    let _ = write!(
        text,
        "matrix = '709' if clip.height > 576 else '170m'\n\
         width, height = clip.width, clip.height\n\
         padded = ((width + {rest}) // {multiple} * {multiple}, \
         (height + {rest}) // {multiple} * {multiple})\n\
         rgb = core.resize.Bicubic({PROGRESSIVE}, format=vs.RGBH, matrix_in_s=matrix)\n\
         if padded != (width, height):\n    \
         rgb = core.std.AddBorders(rgb, right=padded[0] - width, bottom=padded[1] - height)\n\
         backend = vsmlrt.Backend.TRT(fp16=True, device_id=0, num_streams={streams}, \
         static_shape=False, min_shapes=(128, 128), opt_shapes=(1920, 1088), \
         max_shapes=({largest_w}, {largest_h}), output_format=1, engine_folder={engines})\n\
         def ask(args, env=None, **rest):\n    \
         request = {request}\n    \
         if request:\n        \
         with open(request, 'w', encoding='utf-8') as file:\n            \
         json.dump({{'args': args, 'env': env}}, file)\n    \
         raise RuntimeError('the engine is not built')\n\
         kept = vsmlrt.subprocess\n\
         vsmlrt.subprocess = types.SimpleNamespace(run=ask)\n\
         try:\n    \
         rgb = vsmlrt.RIFE(rgb, multi=Fraction({num}, {den}), model=vsmlrt.RIFEModel.v4_6, \
         backend=backend, video_player=True)\n\
         finally:\n    \
         vsmlrt.subprocess = kept\n\
         if padded != (width, height):\n    \
         rgb = core.std.Crop(rgb, right=padded[0] - width, bottom=padded[1] - height)\n\
         clip = core.resize.Bicubic(rgb, format=clip.format.id, matrix_s=matrix)\n",
        rest = multiple - 1,
        engines = python_path(&folder.join("engines")),
        largest_w = TRT_LARGEST.0.next_multiple_of(multiple),
        largest_h = TRT_LARGEST.1.next_multiple_of(multiple),
        request = request.map_or_else(|| "None".to_owned(), python_path),
        num = rate.0 * source.1,
        den = rate.1 * source.0,
    );
}

/// [`script`]'s part for cuts ([`SCENE_CHANGES`]): the engine's frames
/// past a cut's last source frame, up to the next scene's first, are that
/// frame repeated; `AssumeFPS` gives them the rate's durations, which mpv's
/// timestamps follow. A frame is compared with those before it only: one
/// further ahead than the engine's own would be missing at the file's end,
/// and the output's last frames with it.
fn cut_script(text: &mut String, source: (u64, u64), rate: (u64, u64), threshold: f64) {
    let _ = write!(
        text,
        "scene = core.std.PlaneStats(src, src[1:] + src[-1], plane=0, prop='RvpScene')\n\
         def mark(n, f):\n    \
         here, *motion = [frame.props['RvpSceneDiff'] for frame in f]\n    \
         marked = f[0].copy()\n    \
         marked.props['RvpCut'] = \
         int(here > {threshold} and here > {CUT_ABOVE_MOTION} * max(motion))\n    \
         return marked\n\
         scene = core.std.ModifyFrame(scene, \
         [scene] + [scene[0] * back + scene for back in range(1, {})], mark)\n\
         def held(n):\n    \
         return scene[min(n * {} // {}, scene.num_frames - 1)] * (n + 1)\n\
         cuts = core.std.FrameEval(clip, held)\n\
         smooth = clip\n\
         def at_cut(n, f):\n    \
         return cuts if f.props['RvpCut'] else smooth\n\
         clip = core.std.AssumeFPS(core.std.FrameEval(smooth, at_cut, prop_src=cuts), \
         fpsnum={}, fpsden={})\n",
        CUT_LOOKS_BACK + 1,
        rate.1 * source.0,
        rate.0 * source.1,
        rate.0,
        rate.1,
    );
}

/// [`script`]'s part for the original first: the source's frames,
/// repeated at the rate, before the engine's. (The parts share the
/// script's names, and a function reads them when a frame is asked for:
/// [`cut_script`]'s `smooth` must stay what it was there, or its frames
/// ask for themselves and nothing comes.)
///
/// Without `sign` they are the script's first `first` frames. With it
/// (the file RVP writes anew whenever playback restarted,
/// `App::smoothing_sign`) they last until that file changes and `first`
/// frames more, less the frames mpv had asked for ahead by then
/// ([`Work::queue`]): those come as the original too, and the engine starts
/// on its first frame that much before it shows. An exact seek makes mpv play every frame from the keyframe
/// on through the filter before its target (the filter counts its frames:
/// `App::apply_seek_framedrop`), up to ten seconds of film that nobody
/// sees: as the original they cost a copy each, through the engine they
/// made a seek take seconds (the owner, 2026-11-10). The script cannot
/// know where the target is; RVP can tell when mpv got there. A sign that
/// never comes is taken as given after [`SIGN_WAIT`].
fn original_script(text: &mut String, work: &Work, first: u64, sign: Option<&Path>) {
    let (source, rate) = (work.source, work.rate);
    let _ = write!(
        text,
        "def original(n):\n    \
         return src[min(n * {} // {}, src.num_frames - 1)] * (n + 1)\n\
         shown = core.std.AssumeFPS(core.std.FrameEval(clip, original), \
         fpsnum={}, fpsden={})\n",
        rate.1 * source.0,
        rate.0 * source.1,
        rate.0,
        rate.1,
    );
    let Some(sign) = sign else {
        let _ = writeln!(text, "clip = shown[:{first}] + clip[{first}:]");
        return;
    };
    let _ = write!(
        text,
        "import time\n\
         def sign():\n    \
         try:\n        \
         with open({path}, 'rb') as file:\n            \
         return file.read()\n    \
         except OSError:\n        \
         return None\n\
         before, loaded, since, asked = sign(), time.monotonic(), [], [0.0]\n\
         made = clip\n\
         def started(n):\n    \
         now = time.monotonic()\n    \
         if not since and now - asked[0] > 0.01:\n        \
         asked[0] = now\n        \
         if sign() != before or now - loaded > {wait}:\n            \
         since.append(n)\n    \
         return made if since and n >= since[0] + {rest} else shown\n\
         clip = core.std.FrameEval(clip, started)\n",
        rest = first.saturating_sub(u64::from(work.queue().asked)),
        path = python_path(sign),
        wait = SIGN_WAIT.as_secs(),
    );
}

/// A Python string literal for a path.
fn python_path(path: &Path) -> String {
    crate::video::python_string(&path.to_string_lossy())
}

/// MVTools' search and rendering of `clip` on the full picture, as lines
/// of a script. (Pel, block, search, flow, recalculate.) A [`large`]
/// picture's Quality is a smaller one's Medium: the second search would
/// cost more than what is left to gain at that size.
fn full_search(preset: Preset, large: bool, rate: (u64, u64)) -> String {
    let (pel, block, search, flow, recalculate) = match preset {
        Preset::Fast => (1, 32, 2, false, false),
        Preset::Medium => (2, 16, 3, true, false),
        Preset::Quality => (2, 16, 3, true, !large),
    };
    let mut text = format!(
        "sup = core.mv.Super(clip, pel={pel}, hpad=16, vpad=16, sharp=2, rfilter=4)\n\
         kw = dict(blksize={block}, overlap={half}, search={search}, truemotion=True)\n\
         bv = core.mv.Analyse(sup, isb=True, **kw)\n\
         fv = core.mv.Analyse(sup, isb=False, **kw)\n",
        half = block / 2,
    );
    if recalculate {
        text.push_str(
            "rkw = dict(blksize=8, overlap=4, search=3, truemotion=True)\n\
             bv = core.mv.Recalculate(sup, bv, **rkw)\n\
             fv = core.mv.Recalculate(sup, fv, **rkw)\n",
        );
    }
    let _ = if flow {
        writeln!(
            text,
            "clip = core.mv.FlowFPS(clip, sup, bv, fv, num={}, den={}, mask=2, ml=100)",
            rate.0, rate.1
        )
    } else {
        writeln!(
            text,
            "clip = core.mv.BlockFPS(clip, sup, bv, fv, num={}, den={}, mode=3, \
             thscd1=400, thscd2=130)",
            rate.0, rate.1
        )
    };
    text
}

/// MVTools' search on a half-size picture ([`Work::half_search`]), as
/// lines of a script: the motion is looked for on a half-size 8-bit copy of
/// the luma, a quarter of the pixels in half the bytes, to half a pixel of
/// the copy, which is a whole one of the picture; the full picture is then
/// moved by it in its own depth, chroma too. Fast's blocks are 32 pixels of
/// the full picture and Medium's 16, as on smaller pictures.
///
/// MVTools describes a vector clip in a property of its frames
/// (`MVTools_MVAnalysisData`, 21 numbers), which its renderers compare with
/// the picture they are given: `full` rewrites it to the full picture's
/// (the block, the overlap, the padding and the size doubled, whole-pixel
/// vectors, the picture's subsampling), and the vectors, in halves of the
/// copy's pixels, are then whole pixels of the picture. The sums of
/// differences stay the half-size blocks', a quarter of the full ones', and
/// so does the scene change threshold (`thscd1` 100 for 400).
///
/// An MVTools that keeps other numbers there refuses the clip as the script
/// loads, and the full search takes its place.
fn half_search(preset: Preset, rate: (u64, u64)) -> String {
    let (block, render) = match preset {
        Preset::Fast => (16, "BlockFPS(clip, sup, bv, fv, mode=3, "),
        Preset::Medium | Preset::Quality => (8, "FlowFPS(clip, sup, bv, fv, mask=1, ml=100, "),
    };
    let full: String =
        full_search(preset, true, rate)
            .lines()
            .fold(String::new(), |mut text, line| {
                let _ = writeln!(text, "    {line}");
                text
            });
    format!(
        "import struct\n\
         def half_search(clip):\n    \
         hw, hh = clip.width // 4 * 2, clip.height // 4 * 2\n    \
         low = core.resize.Bilinear(core.std.SetFieldBased(core.std.ShufflePlanes(clip, 0, vs.GRAY), 0), \
         hw, hh, format=vs.GRAY8, src_width=hw * 2, src_height=hh * 2)\n    \
         half = core.mv.Super(low, pel=2, hpad=8, vpad=8, sharp=1, rfilter=2)\n    \
         kw = dict(blksize={block}, overlap={overlap}, search=2, truemotion=True)\n    \
         def full(vectors):\n        \
         header = vectors.get_frame(0).props['MVTools_MVAnalysisData']\n        \
         h = list(struct.unpack('21i', header))\n        \
         for i in (2, 3, 12, 13, 19, 20):\n            \
         h[i] *= 2\n        \
         h[4], h[10], h[11] = 1, clip.width, clip.height\n        \
         h[17], h[18] = 1 << clip.format.subsampling_h, 1 << clip.format.subsampling_w\n        \
         return core.std.SetFrameProps(vectors, MVTools_MVAnalysisData=struct.pack('21i', *h))\n    \
         bv = full(core.mv.Analyse(half, isb=True, **kw))\n    \
         fv = full(core.mv.Analyse(half, isb=False, **kw))\n    \
         sup = core.mv.Super(clip, pel=1, hpad=16, vpad=16, levels=1)\n    \
         return core.mv.{render}num={num}, den={den}, thscd1=100, thscd2=130)\n\
         def full_search(clip):\n\
         {full}    \
         return clip\n\
         try:\n    \
         clip = half_search(clip)\n\
         except Exception:\n    \
         clip = full_search(clip)\n",
        overlap = block / 2,
        num = rate.0,
        den = rate.1,
    )
}

/// The VapourSynth script of a motion-compensated engine that runs in
/// VapourSynth (MVTools, RIFE) for `work`. `files` names the engines'
/// plugins (MVTools' where the runtime does not load it itself: RVP's
/// Linux runtime, whose compiled-in plugin folder is the build's).
#[must_use]
pub fn script(work: &Work, files: &Files<'_>, parts: &Parts<'_>) -> String {
    let (preset, source, rate) = (work.preset, work.source, work.rate);
    let mut text = format!(
        "# Generated by RVP (M18): motion smoothing.\n\
         import vapoursynth as vs\n\
         core = vs.core\n\
         # mpv asks for more frames ahead than are worked on at once.\n\
         core.num_threads = min(core.num_threads, {})\n\
         clip = core.std.AssumeFPS(video_in, fpsnum={}, fpsden={})\n",
        work.at_once(),
        source.0,
        source.1
    );
    if parts.calibration {
        text.push_str(CALIBRATION_PICTURE);
    }
    text.push_str("src = clip\n");
    let half = work.engine.is_half();
    if let Some((folder, scripts)) = files.tensorrt
        && work.engine.is_trt()
        && files.tensorrt_half.is_some() >= half
    {
        let models = files.tensorrt_half.filter(|_| half);
        rife_trt_script(&mut text, work, folder, scripts, models, parts.request);
    } else if let Some((plugin, model)) = files.rife
        && matches!(work.engine, Engine::Rife | Engine::RifeHalf)
        && files.rife_half.is_some() >= half
    {
        let model = files.rife_half.filter(|_| half).unwrap_or(model);
        rife_script(&mut text, work, plugin, model);
    } else {
        if let Some(plugin) = files.mvtools {
            let _ = writeln!(
                text,
                "if not hasattr(core, 'mv'):\n    core.std.LoadPlugin({})",
                python_path(plugin)
            );
        }
        text.push_str(&if work.half_search() {
            half_search(preset, rate)
        } else {
            full_search(preset, large(work.width, work.height), rate)
        });
    }
    // SVP's way (the owner, 2026-11-04): mpv loads the script again after
    // each start and seek, and for its first `original` seconds the output
    // is the source's frames, repeated at the rate, while the engine fills
    // its pipeline from the frames asked for ahead. Adding the filter later
    // instead dropped 80 frames as mpv's chain changed (the host, 1080p).
    // RIFE (TensorRT) gets none unless the page asks for it
    // (`SmoothingSettings::original_for`).
    if let Some(threshold) = parts.scene {
        cut_script(&mut text, source, rate, threshold);
    }
    let first = rate.0 * u64::from(parts.original) / rate.1.max(1);
    if first > 0 {
        original_script(&mut text, work, first, parts.sign);
    }
    text.push_str(
        "# mpv answers frames asked for while the script loads with black ones;\n\
         # the cache would keep them as the first frames after a start or seek.\n\
         core.clear_cache()\n\
         clip.set_output()\n",
    );
    text
}

/// The `vf` entry of RVP's smoothing filter: VapourSynth on `script`
/// (mpv splits its arguments at `:`, so the path goes with its length), or
/// FFmpeg's `fruc_vulkan`. With `fit` the filter that makes the picture
/// smaller for the screen comes before it, in one entry: mpv loads the
/// script anew for each size it gets, so the two go in together.
#[must_use]
pub fn filter_entry(work: &Work, fit: Option<Fit>, script: &Path) -> String {
    if work.engine == Engine::FrucVulkan {
        let perf = match work.preset {
            Preset::Fast => "fast",
            Preset::Medium => "medium",
            Preset::Quality => "slow",
        };
        // Decoded frames (copy-back, as RVP's other filters have them) go
        // up to the Vulkan device of mpv's output through mpv's own
        // conversion (a format filter asking for Vulkan frames), and the
        // frames it makes stay there for the output to show.
        let [nv12, vulkan] = FRUC_LABELS;
        return format!(
            "@{nv12}:format=fmt=nv12,@{vulkan}:format=fmt=vulkan,\
             @{LABEL}:lavfi=[fruc_vulkan=fps={}/{}:perf={perf}]:hwdec_interop=vulkan",
            work.rate.0, work.rate.1
        );
    }
    let path = script.to_string_lossy().replace('\\', "/");
    let queue = work.queue();
    let smaller = fit.map_or_else(String::new, |fit| fit.entry() + ",");
    format!(
        "{smaller}@{LABEL}:vapoursynth=file=%{}%{path}:buffered-frames={}:concurrent-frames={}",
        path.len(),
        queue.buffered,
        queue.asked
    )
}

/// RIFE's plugin and model in the VapourSynth runtime whose VSScript
/// library is `vsscript`: `rife/` next to it.
#[must_use]
pub fn rife_files(vsscript: &Path) -> Option<(PathBuf, PathBuf)> {
    let folder = vsscript.parent()?.join("rife");
    let plugin = folder.join(if cfg!(windows) {
        "librife_windows_x86-64.dll"
    } else {
        "librife_linux_x86-64.so"
    });
    let model = folder.join("models").join(RIFE_MODEL);
    (plugin.is_file() && model.join("flownet.param").is_file()).then_some((plugin, model))
}

/// MVTools' plugin in the `vs-plugins` of the runtime whose VSScript
/// library is `vsscript`, when it is there.
#[must_use]
pub fn mvtools_file(vsscript: &Path) -> Option<PathBuf> {
    let plugin = vsscript
        .parent()?
        .join("vs-plugins")
        .join(if cfg!(windows) {
            "libmvtools.dll"
        } else {
            "libmvtools.so"
        });
    plugin.is_file().then_some(plugin)
}

/// vs-mlrt's folder in the runtime of `vsscript` (`vs-mlrt` next to it),
/// when it has all `crate::tensorrt` needs from the package and
/// `vsmlrt.py`.
#[must_use]
pub fn tensorrt_package(vsscript: &Path) -> Option<PathBuf> {
    let folder = vsscript.parent()?.join("vs-mlrt");
    (folder.join("vsmlrt.py").is_file()
        && crate::tensorrt::PACKAGE_FILES
            .iter()
            .all(|(file, _)| folder.join(file).is_file()))
    .then_some(folder)
}

/// True when the runtime of `vsscript` has MVTools: RVP's own runtime
/// keeps it in `vs-plugins`; another runtime is trusted to have it.
#[must_use]
pub fn has_mvtools(vsscript: &Path) -> bool {
    let Some(folder) = vsscript.parent() else {
        return false;
    };
    let plugins = folder.join("vs-plugins");
    if !plugins.is_dir() {
        return true;
    }
    ["libmvtools.dll", "libmvtools.so"]
        .iter()
        .any(|name| plugins.join(name).is_file())
}

/// The VapourSynth runtime's engines, found once when RVP starts
/// (`App::prepare_svp`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Runtime {
    /// MVTools is there.
    mvtools: bool,
    /// MVTools' plugin in RVP's own runtime (`vs-plugins`).
    pub(crate) mvtools_plugin: Option<PathBuf>,
    /// RIFE's plugin and model.
    rife: Option<(PathBuf, PathBuf)>,
    /// vs-mlrt's files in the package (`vs-mlrt` next to VSScript): its
    /// TensorRT plugin, `trtexec`, `vsmlrt.py` and RIFE's ONNX model.
    tensorrt: Option<PathBuf>,
}

impl Runtime {
    /// What the runtime of `vsscript` has.
    pub(crate) fn probe(vsscript: Option<&Path>) -> Self {
        Self {
            mvtools: vsscript.is_some_and(has_mvtools),
            mvtools_plugin: vsscript.and_then(mvtools_file),
            rife: vsscript.and_then(rife_files),
            tensorrt: vsscript.and_then(tensorrt_package),
        }
    }

    /// The package's vs-mlrt folder (its `vsmlrt.py` and the files
    /// `crate::tensorrt` copies), when it is there.
    pub(crate) fn tensorrt_scripts(&self) -> Option<&Path> {
        self.tensorrt.as_deref()
    }

    /// MVTools is there.
    pub(crate) fn has_mvtools(&self) -> bool {
        self.mvtools
    }

    /// RIFE's plugin and model, when they are there.
    pub(crate) fn rife_files(&self) -> Option<(&Path, &Path)> {
        self.rife
            .as_ref()
            .map(|(plugin, model)| (plugin.as_path(), model.as_path()))
    }
}

/// Where the half-size search's models are (`crate::rife_half`).
#[derive(Debug, Default)]
pub(crate) struct HalfModels {
    pub(crate) ncnn: Option<PathBuf>,
    pub(crate) trt: Option<PathBuf>,
    /// Those that could not be made: not tried again in this session.
    failed: std::collections::BTreeSet<Engine>,
}

/// The smoothing's state in the [`App`].
#[derive(Debug, Default)]
// Independent facts, each asked on its own.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Smoothing {
    pub(crate) runtime: Runtime,
    /// libmpv's FFmpeg has `fruc_vulkan`.
    pub(crate) fruc: bool,
    /// The plan mpv got last.
    applied: Option<Plan>,
    /// The plan whose filter mpv was given last (`App::video_filters`):
    /// other filters' changes give it the plan of the moment too, before
    /// `App::apply_smoothing` hears of it.
    given: std::cell::RefCell<Option<Plan>>,
    /// Blend's options are set.
    blend: bool,
    /// What mpv got last for `hr-seek-framedrop` (`None`: the engine's
    /// "no", `App::apply_seek_framedrop`).
    framedrop: Option<bool>,
    /// When the sign that playback runs is due after mpv got its filters
    /// again without a seek (`App::smoothing_sign_tick`).
    sign_due: std::cell::Cell<Option<Instant>>,
    /// The source's rate the script was written with last
    /// (`App::smoothing_source_check`).
    script_source: std::cell::Cell<Option<(u64, u64)>>,
    /// The watch over the filter in force (`App::smoothing_watch`).
    watch: FilterWatch,
    /// The watch over a steady frame a second the output drops
    /// (`App::smoothing_watch`).
    lag: LagWatch,
    /// The plan waited for SVP when it was made (`App::drain` re-plans
    /// when that ends).
    pub(crate) svp_hold: bool,
    /// Steps the output's dropped frames took for this file
    /// ([`Lightened::dropped`]), and those taken while the budget's lighter
    /// step was ([`Lightened::below`]).
    dropped: u8,
    below: u8,
    /// The engines whose filter raised the rate in this file: a dip after
    /// a seek or a lighter step leaves them in.
    ran: std::collections::BTreeSet<Engine>,
    /// Engines left out for the session that have no flag of their own.
    pub(crate) left_out: std::collections::BTreeSet<Engine>,
    /// The half-size search's models, once made
    /// (`App::make_half_models`).
    pub(crate) half: HalfModels,
    /// The share of the processors other programs took over the last
    /// second (0 to 1; `App::set_processors`), and at the last step down.
    busy: Option<f64>,
    busy_at_step: Option<f64>,
    /// mpv's deinterlacer ran in this file ([`Facts::interlaced`]). It
    /// stays so until the next: the deinterlacer stops with the filters at
    /// a seek and starts again with the next interlaced frame.
    interlaced: bool,
    /// Once mpv holds each file before its first frame for the plan
    /// (`Engine::hold_preloaded`): the video track as the demuxer
    /// describes it while no frame came.
    held: Option<Preloaded>,
}

/// What mpv's hold before a file's first frame told
/// (`App::smoothing_preloaded`).
#[derive(Debug, Clone, Copy, Default)]
struct Preloaded {
    video: Option<DemuxVideo>,
}

impl Smoothing {
    /// mpv starts a file: what the demuxer said of the last one goes.
    pub(crate) fn start_file(&mut self) {
        self.interlaced = false;
        if let Some(held) = &mut self.held {
            held.video = None;
        }
    }

    /// The steps down that dropped frames took are counted anew: they stand
    /// for places on the plan's ladder, and that one is another now.
    pub(crate) fn forget_steps(&mut self) {
        self.dropped = 0;
        self.below = 0;
        self.busy_at_step = None;
    }

    /// A file started: the drops of the last one count no longer.
    pub(crate) fn file_started(&mut self) {
        self.forget_steps();
        self.ran.clear();
        self.watch = FilterWatch::default();
        self.lag = LagWatch::default();
    }
}

/// One second's readings for [`FilterWatch::tick`].
#[derive(Debug, Clone, Copy)]
struct Tick {
    now: Instant,
    playing: bool,
    /// The playback time and speed.
    time: f64,
    speed: f64,
    /// The file's rate and the rate mpv's filters put out.
    source_fps: f64,
    filter_fps: f64,
    /// The rate the filter was asked for.
    planned_fps: f64,
    /// Frames the output dropped so far.
    dropped: i64,
}

impl Tick {
    /// The filter raises the rate: mpv measures more than halfway from the
    /// file's to the planned one (50 to 59.94 is a fifth only).
    fn raised(&self) -> bool {
        self.filter_fps > f64::midpoint(self.source_fps, self.planned_fps)
    }
}

/// What the watch makes of a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Wait,
    /// The filter never raised the rate: its engine did not run here.
    LeaveOut,
    /// The output dropped too many of the filter's frames.
    Lighter,
}

/// The watch over a motion-compensated filter since it went in: it has to
/// raise the rate within [`WATCH`] of steady playback, and after that the
/// output's dropped frames are counted over windows of the Motion
/// Smoothing page's length (`drop-window`), more than [`DROP_SHARE`] of
/// the frames making it lighter, and over windows of [`AT_ONCE`], where
/// more than [`AT_ONCE_SHARE`] makes it lighter at once (unless the page
/// never steps down). A seek, a loop or a pause starts the wait again and
/// leaves the windows unjudged; once the filter has raised the rate, a dip
/// after a seek is no failure (mpv's estimate starts again after it).
#[derive(Debug, Default)]
struct FilterWatch {
    /// Steady playback since.
    since: Option<Instant>,
    /// The filter has raised the rate.
    proven: bool,
    /// The last tick's time and playback time.
    last: Option<(Instant, f64)>,
    /// The drop window's start: when, the drops then, the playback time.
    drops_from: Option<(Instant, i64, f64)>,
    /// The short window's start ([`AT_ONCE`]), as `drops_from`.
    at_once_from: Option<(Instant, i64, f64)>,
    /// The window judged at the last tick (the log): the drop window's,
    /// or a short one that made the filter lighter at once.
    judged: Option<Judged>,
}

/// A window of dropped frames the watch judged.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Judged {
    /// The frames the output dropped and the frames the filter made.
    dropped: i64,
    frames: f64,
    /// The window's length.
    seconds: f64,
    /// More than the window's share: a lighter step.
    too_many: bool,
    /// A short window ([`AT_ONCE`]).
    at_once: bool,
}

impl FilterWatch {
    /// One second's readings; `window` is how long dropped frames are
    /// counted (`None`: they never make it lighter).
    fn tick(&mut self, tick: &Tick, window: Option<Duration>) -> Verdict {
        self.judged = None;
        if !tick.playing {
            self.since = None;
            self.drops_from = None;
            self.at_once_from = None;
            self.last = None;
            return Verdict::Wait;
        }
        if let Some((at, time)) = self.last {
            let seconds = tick.now.duration_since(at).as_secs_f64();
            if !played_on(time, tick.time, seconds, tick.speed) {
                self.since = None;
                self.drops_from = None;
                self.at_once_from = None;
            }
        }
        self.last = Some((tick.now, tick.time));
        let since = *self.since.get_or_insert(tick.now);
        if tick.now.duration_since(since) < WATCH || tick.source_fps <= 0.0 {
            return Verdict::Wait;
        }
        if !tick.raised() {
            return if self.proven {
                Verdict::Wait
            } else {
                Verdict::LeaveOut
            };
        }
        self.proven = true;
        let Some(window) = window else {
            return Verdict::Wait;
        };
        // An engine far beyond this machine does not wait for the drop
        // window (the owner, 2026-11-06).
        if let Some(judged) = judge(&mut self.at_once_from, tick, AT_ONCE, AT_ONCE_SHARE)
            && judged.too_many
        {
            self.judged = Some(Judged {
                at_once: true,
                ..judged
            });
            self.drops_from = None;
            return Verdict::Lighter;
        }
        let Some(judged) = judge(&mut self.drops_from, tick, window, DROP_SHARE) else {
            return Verdict::Wait;
        };
        self.judged = Some(judged);
        if judged.too_many {
            Verdict::Lighter
        } else {
            Verdict::Wait
        }
    }
}

/// The log's line for a window of dropped frames the watch judged.
fn log_judged(judged: Judged, before: &str) {
    crate::log::write_plain(
        if judged.too_many {
            crate::log::Level::Warning
        } else {
            crate::log::Level::Debug
        },
        &format!(
            "smoothing: {before} dropped {} of {:.0} frames over {:.0} s ({})",
            judged.dropped,
            judged.frames,
            judged.seconds,
            if judged.at_once {
                "over half: a lighter step at once"
            } else if judged.too_many {
                "over 5 %: a lighter step"
            } else {
                "kept"
            }
        ),
    );
}

/// The watch over a filter that keeps up while the output drops a frame
/// in each second: told in the log, once in a file (the module's comment
/// says why nothing is done about it).
#[derive(Debug, Default)]
struct LagWatch {
    /// The last tick: the drops so far, the playback time, when.
    last: Option<(i64, f64, Instant)>,
    /// Seconds in a row that dropped one to [`LAG_MOST`] frames.
    steady: u32,
    told: bool,
}

/// Seconds in a row of a few dropped frames before the log says so, and
/// the most a second may drop to count.
const LAG_SECONDS: u32 = 10;
const LAG_MOST: i64 = 3;

impl LagWatch {
    /// True once, when the pattern has lasted [`LAG_SECONDS`].
    fn tick(&mut self, tick: &Tick) -> bool {
        let Some((dropped, time, at)) = self.last.replace((tick.dropped, tick.time, tick.now))
        else {
            return false;
        };
        let seconds = tick.now.duration_since(at).as_secs_f64();
        let new = tick.dropped - dropped;
        let steady = tick.playing
            && (tick.speed - 1.0).abs() < 1e-6
            && played_on(time, tick.time, seconds, tick.speed)
            && (1..=LAG_MOST).contains(&new)
            && tick.raised();
        self.steady = if steady { self.steady + 1 } else { 0 };
        if self.told || self.steady < LAG_SECONDS {
            return false;
        }
        self.told = true;
        true
    }
}

/// Once `length` has passed since `from` (a window's start: when, the
/// drops then, the playback time), counts the drops over it against
/// `share` of the filter's frames and starts the next window; `None`
/// while the window runs, and when a seek or a loop left it unjudged.
fn judge(
    from: &mut Option<(Instant, i64, f64)>,
    tick: &Tick,
    length: Duration,
    share: f64,
) -> Option<Judged> {
    let Some((at, at_dropped, at_time)) = *from else {
        *from = Some((tick.now, tick.dropped, tick.time));
        return None;
    };
    let seconds = tick.now.duration_since(at).as_secs_f64();
    if seconds < length.as_secs_f64() {
        return None;
    }
    *from = Some((tick.now, tick.dropped, tick.time));
    if tick.dropped < at_dropped || !played_on(at_time, tick.time, seconds, tick.speed) {
        return None;
    }
    let dropped = tick.dropped - at_dropped;
    Some(Judged {
        dropped,
        frames: tick.filter_fps * seconds,
        seconds,
        too_many: too_many_drops(dropped, tick.filter_fps, seconds, share),
        at_once: false,
    })
}

/// The share of the filter's frames that the output may drop over a drop
/// window before smoothing takes a lighter step: 5 % (the owner,
/// 2026-10-20).
const DROP_SHARE: f64 = 0.05;

/// The short window: more than [`AT_ONCE_SHARE`] of the frames dropped
/// over it make smoothing lighter at once, whatever the drop window (the
/// owner, 2026-11-06: RIFE at 1080p, which the host's card cannot keep up
/// with, otherwise dropped 40 to 50 frames a second for a minute's window
/// at each step).
const AT_ONCE: Duration = Duration::from_secs(5);

/// The share of the frames over [`AT_ONCE`] that makes smoothing lighter
/// at once: half.
const AT_ONCE_SHARE: f64 = 0.5;

/// Other programs' share of the processors at a step down that makes it
/// theirs, and the share under which their load is gone again
/// (`App::smoothing_seek`): the owner's WSL builds took 85 to 100 %.
const BUSY_STEP: f64 = 0.6;
const BUSY_GONE: f64 = 0.3;

/// Whether `dropped` frames over `seconds` of a filter that makes `rate`
/// frames a second are more than `share` of them.
#[must_use]
fn too_many_drops(dropped: i64, rate: f64, seconds: f64, share: f64) -> bool {
    // Frame counts of a few seconds.
    #[allow(clippy::cast_precision_loss)]
    let dropped = dropped as f64;
    dropped > share * rate * seconds
}

/// Whether playback went on from `from` to `to` (playback times) over
/// `seconds` at `speed` without a seek: forward, and not further than it
/// could play. A machine that cannot keep up plays less, which is no
/// reason to leave its drops unjudged.
#[must_use]
fn played_on(from: f64, to: f64, seconds: f64, speed: f64) -> bool {
    let advanced = to - from;
    (0.0..=seconds * speed + 1.0).contains(&advanced)
}

/// How long a motion-compensated filter plays before its rate is looked
/// at (`App::smoothing_watch`).
const WATCH: Duration = Duration::from_secs(6);

/// A command of Video > Motion Smoothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SmoothingCommand {
    /// On or off (Ctrl+Shift+I).
    Toggle,
    Engine(Engine),
    Preset(Preset),
    /// How large a picture it works on.
    Profile(Profile),
    /// The display's rate (`true`) or twice the video's.
    DisplayRate(bool),
}

impl App {
    /// What the plan knows about the file that plays and this machine.
    fn smoothing_facts(&self) -> Facts {
        self.facts_for(false)
    }

    /// Makes the half-size search's models where RIFE is, or looks whether
    /// they are whole (once in a process, some tens of milliseconds): before
    /// the calibration asks for them, or the plan with RIFE chosen.
    pub(crate) fn make_half_models(&mut self) {
        let folder = self.state_dir().join("vapoursynth").join("rife-half");
        let installation = self.tensorrt_installed().then(|| self.tensorrt_folder());
        let smoothing = &mut self.smoothing;
        let half = &mut smoothing.half;
        let report = |engine: Engine, error: &str| {
            crate::log::report(
                crate::log::Level::Warning,
                &format!("smoothing: no {}: {error}", engine.text()),
            );
            engine
        };
        if half.ncnn.is_none()
            && !half.failed.contains(&Engine::RifeHalf)
            && let Some((_, model)) = smoothing.runtime.rife_files()
        {
            match crate::rife_half::make_ncnn(model, &folder) {
                Ok(model) => half.ncnn = Some(model),
                Err(error) => {
                    half.failed.insert(report(Engine::RifeHalf, &error));
                }
            }
        }
        if half.trt.is_none()
            && !half.failed.contains(&Engine::RifeTrtHalf)
            && let Some(installation) = installation
        {
            match crate::rife_half::make_trt(&installation) {
                Ok(models) => half.trt = Some(models),
                Err(error) => {
                    half.failed.insert(report(Engine::RifeTrtHalf, &error));
                }
            }
        }
    }

    /// Whether RIFE on ncnn has its half-size search here.
    pub(crate) fn has_rife_half(&self) -> bool {
        self.smoothing.runtime.rife.is_some()
            && self.smoothing.half.ncnn.is_some()
            && !self.smoothing.left_out.contains(&Engine::RifeHalf)
    }

    /// [`App::smoothing_facts`], or with `recorded` the ones for Record
    /// Video: the picture keeps its own size, and mpv's encoder has no
    /// Vulkan device for `fruc_vulkan`.
    fn facts_for(&self, recorded: bool) -> Facts {
        let vs = &self.settings.vapoursynth;
        // The decoded size and rate once a frame came, the demuxer's before
        // (`App::smoothing_preloaded`).
        let preloaded = self.smoothing.held.and_then(|held| held.video);
        // A song's cover or an image is no film.
        let still = preloaded.is_none()
            && self.model.tracks().iter().any(|track| {
                track.kind == rvp_engine::TrackKind::Video
                    && track.selected
                    && (track.still || track.album_art)
            });
        let shape = self.smoothing_shape(preloaded).filter(|_| !still);
        let sizes = shape
            .filter(|_| !recorded)
            .map(|(_, shape)| self.smoothing_sizes(shape, preloaded))
            .unwrap_or_default();
        let (decoded, width, height) = shape.map_or(((0, 0), 0, 0), |(decoded, shape)| {
            (decoded, shape.width, shape.height)
        });
        let source_fps = self
            .model
            .double(PropertyId::ContainerFps)
            .filter(|fps| *fps > 0.0)
            .or(preloaded.map(|video| video.fps))
            .unwrap_or(0.0);
        let display_fps = self.picture.screen.refresh;
        // What the calibration says of the sizes its engines may get.
        let fitting =
            |width, height| self.calibration_fitting(width, height, source_fps, display_fps);
        let runs = |engine| !self.calibration_failed(engine);
        Facts {
            width,
            height,
            resized: (width, height) != decoded,
            interlaced: self.smoothing.interlaced,
            fit: sizes.first,
            source_fps,
            display_fps,
            svp_attached: self
                .model
                .text(PropertyId::VideoFilters)
                .is_some_and(|vf| vf.contains("@svp")),
            svp_waiting: self.svp.holds_smoothing(),
            script_slot: vs.enabled && vs.script.is_some() && !self.gpu_step_taken(Step::Script),
            engines: Engines {
                mvtools: self.smoothing.runtime.mvtools && runs(Engine::MvTools),
                rife: self.smoothing.runtime.rife.is_some() && runs(Engine::Rife),
                rife_half: self.has_rife_half() && runs(Engine::RifeHalf),
                // Its frames stay on the Vulkan device of mpv's output.
                fruc: self.smoothing.fruc
                    && !recorded
                    && self.running_renderer == crate::render::Renderer::Vulkan,
                rife_trt: self.trt_ready(Engine::RifeTrt),
                rife_trt_half: self.trt_ready(Engine::RifeTrtHalf),
            },
            fitting: sizes.first.map_or_else(
                || fitting(width, height),
                |fit| fitting(fit.width, fit.height),
            ),
            smaller: sizes.smaller.map(|fit| {
                fit.map(|fit| Smaller {
                    fit,
                    fitting: fitting(fit.width, fit.height),
                })
            }),
        }
    }

    /// The GPU power budget's smoothing steps that are taken.
    fn smoothing_lightened(&self) -> Lightened {
        Lightened {
            lighter: self.gpu_step_taken(Step::SmoothingLighter),
            blend: self.gpu_step_taken(Step::SmoothingBlend),
            off: self.gpu_step_taken(Step::SmoothingOff),
            dropped: self.smoothing.dropped,
            below: self.smoothing.below,
        }
    }

    /// What runs for the file that plays.
    #[must_use]
    pub fn smoothing_plan(&self) -> Plan {
        plan(
            &self.settings.smoothing,
            &self.smoothing_facts(),
            self.smoothing_lightened(),
        )
    }

    /// Why that is not the page's engine at its first size ([`instead`]).
    #[must_use]
    pub fn smoothing_instead(&self) -> Option<String> {
        instead(
            &self.settings.smoothing,
            &self.smoothing_facts(),
            &self.smoothing_plan(),
        )
    }

    /// The smoothing's line of the playback information
    /// ([`crate::view::info_text`]): what runs, whether RVP chose the engine
    /// itself, and SVP where that smooths.
    #[must_use]
    pub fn smoothing_info(&self) -> String {
        let plan = self.smoothing_plan();
        if self.smoothing_facts().svp_attached {
            return "Smoothing: SVP".to_owned();
        }
        let chosen = match (self.settings.smoothing.engine, &plan) {
            (_, Plan::Off(_)) => "",
            (Engine::Automatic, _) => " (automatic)",
            _ => "",
        };
        format!("Smoothing{chosen}: {}", plan.text())
    }

    /// What runs for a recording of the file that plays (Record Video), as
    /// [`App::smoothing_plan`] but by the size the recording has, the
    /// video's own. The engine of a film made smaller for the screen may be
    /// far beyond what this machine does at the film's size: RIFE at 2160p
    /// took a graphics card down (`docs/spikes/m18-smoothing.md`). The
    /// frames the display dropped say nothing of an encoder, which waits
    /// for each.
    pub(crate) fn recording_plan(&self) -> Plan {
        plan(
            &self.settings.smoothing,
            &self.facts_for(true),
            Lightened {
                dropped: 0,
                below: 0,
                ..self.smoothing_lightened()
            },
        )
    }

    /// The script mpv reads again at every start and seek: this process's
    /// own, as each RVP plays its own file.
    pub(crate) fn smoothing_script_path(&self) -> PathBuf {
        self.state_dir()
            .join("vapoursynth")
            .join(crate::storage::process_file_name("rvp-smooth", "vpy"))
    }

    /// Where that script asks for a TensorRT engine that is gone
    /// ([`Parts::request`]).
    pub(crate) fn smoothing_request_path(&self) -> PathBuf {
        self.smoothing_script_path().with_extension("json")
    }

    /// The script of Record Video's core, which goes on with it while the
    /// player's is written for the next file.
    pub(crate) fn recording_script_path(&self) -> PathBuf {
        self.state_dir()
            .join("vapoursynth")
            .join(crate::storage::process_file_name("rvp-record", "vpy"))
    }

    /// The file whose change tells this process's script that playback
    /// runs ([`original_script`]).
    pub(crate) fn smoothing_sign_path(&self) -> PathBuf {
        self.state_dir()
            .join("vapoursynth")
            .join(crate::storage::process_file_name("rvp-smooth", "go"))
    }

    /// Tells the script that playback runs: after mpv restarted it (a
    /// start, a seek's target reached) and [`SIGN_AFTER`] after mpv got its
    /// filters again while a file plays. The file's text is the time, new
    /// each time; it is written only while a script reads it (a
    /// VapourSynth engine with the original first).
    pub(crate) fn smoothing_sign(&self) {
        self.smoothing.sign_due.set(None);
        let reads = matches!(
            self.smoothing.applied,
            Some(Plan::Filter { engine, .. })
                if engine != Engine::FrucVulkan && self.settings.smoothing.original_for(engine) > 0
        );
        if !reads {
            return;
        }
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = self.smoothing_sign_path();
        if let Err(error) = crate::storage::write_unflushed(&path, time.to_string().as_bytes()) {
            crate::log::report(
                crate::log::Level::Warning,
                &format!("smoothing: {}: {error}", path.display()),
            );
        }
    }

    /// The sign that was put off until mpv had loaded the script again.
    /// Not while mpv seeks or starts a file: the frames before its target
    /// are coming then, and the restart gives the sign.
    pub(crate) fn smoothing_sign_tick(&self, now: Instant) {
        if self.smoothing.sign_due.get().is_some_and(|due| now >= due)
            && self.model.flag(PropertyId::Seeking) != Some(true)
        {
            self.smoothing_sign();
        }
    }

    /// What `plan`'s filter is made for; `None` without one.
    fn smoothing_work(&self, plan: &Plan) -> Option<Work> {
        let Plan::Filter {
            engine,
            preset,
            rate,
            picture,
        } = *plan
        else {
            return None;
        };
        Some(Work {
            engine,
            preset,
            source: self.smoothing_source(),
            rate,
            width: picture.width,
            height: picture.height,
        })
    }

    /// RVP's smoothing filter while a motion-compensated engine runs
    /// (`App::video_filters`), and before it the one that makes the picture
    /// smaller for the screen.
    pub(crate) fn smoothing_filter(&self) -> Option<(String, String)> {
        let plan = self.smoothing_plan();
        let work = self.smoothing_work(&plan)?;
        let fit = match plan {
            Plan::Filter { picture, .. } => picture.fit,
            _ => None,
        };
        Some((
            LABEL.to_owned(),
            filter_entry(&work, fit, &self.smoothing_script_path()),
        ))
    }

    /// The smoothing filter for a recording ([`App::recording_plan`]), its
    /// script written; `None` where no engine keeps the rate at the video's
    /// size: the recording has the video's own frames then.
    pub(crate) fn recorded_smoothing(&self) -> Option<(String, String)> {
        let plan = self.recording_plan();
        let work = self.smoothing_work(&plan)?;
        let path = self.recording_script_path();
        // The encoder waits for every frame: no original first.
        let parts = Parts {
            scene: scene_threshold(&self.settings.smoothing.scene_change),
            ..Parts::default()
        };
        let text = self.smoothing_script(&work, &parts);
        if let Err(error) = crate::storage::write_unflushed(&path, text.as_bytes()) {
            crate::log::report(
                crate::log::Level::Warning,
                &format!(
                    "smoothing: the recording goes without it: {}: {error}",
                    path.display()
                ),
            );
            return None;
        }
        crate::log::write_plain(
            crate::log::Level::Info,
            &format!("smoothing: the recording gets {}", plan.text()),
        );
        Some((LABEL.to_owned(), filter_entry(&work, None, &path)))
    }

    /// The script for `work` with this machine's engines.
    fn smoothing_script(&self, work: &Work, parts: &Parts<'_>) -> String {
        let folder = self.tensorrt_folder();
        let runtime = &self.smoothing.runtime;
        let files = Files {
            rife: runtime.rife_files(),
            rife_half: self.smoothing.half.ncnn.as_deref(),
            mvtools: runtime.mvtools_plugin.as_deref(),
            tensorrt: runtime
                .tensorrt_scripts()
                .map(|scripts| (folder.as_path(), scripts)),
            tensorrt_half: self.smoothing.half.trt.as_deref(),
        };
        script(work, &files, parts)
    }

    /// Writes the VapourSynth script of the plan in force, for the filter
    /// that `App::apply_video_filters` gives mpv next.
    pub(crate) fn write_smoothing_script(&self) -> Result<(), String> {
        let plan = self.smoothing_plan();
        let work = self.smoothing_work(&plan);
        *self.smoothing.given.borrow_mut() = Some(plan);
        let Some(work) = work.filter(|work| work.engine != Engine::FrucVulkan) else {
            self.smoothing.script_source.set(None);
            return Ok(());
        };
        let path = self.smoothing_script_path();
        let smoothing = &self.settings.smoothing;
        let sign = self.smoothing_sign_path();
        let request = self.smoothing_request_path();
        let parts = Parts {
            original: smoothing.original_for(work.engine),
            scene: scene_threshold(&smoothing.scene_change),
            sign: Some(&sign),
            calibration: false,
            request: Some(&request),
        };
        // One left by an earlier file would be taken for this script's.
        let _ = std::fs::remove_file(&request);
        // mpv loads the script with the next frame; when no seek follows
        // (a filter changed while a file plays), no restart says so.
        self.smoothing
            .sign_due
            .set(Some(Instant::now() + SIGN_AFTER));
        crate::storage::write_unflushed(&path, self.smoothing_script(&work, &parts).as_bytes())
            .map_err(|error| format!("{}: {error}", path.display()))?;
        self.smoothing.script_source.set(Some(work.source));
        Ok(())
    }

    /// The source's rate as the script takes it: mpv's `container-fps`
    /// once known, the demuxer's track before it (the script is written
    /// while mpv holds the file before its first frame, when
    /// `container-fps` is not there yet), else NTSC film's.
    fn smoothing_source(&self) -> (u64, u64) {
        let fps = self.smoothing_facts().source_fps;
        rational(if fps > 0.0 { fps } else { 24000.0 / 1001.0 })
    }

    /// mpv told a source rate other than the one the script was written
    /// with: the script again, and a seek to where playback is, at which
    /// mpv loads it (it loads the script at every start and seek). The
    /// script counts the source's frames at its rate, so a 24 fps file
    /// taken for 24000/1001 left the picture 0.1 % behind the sound, two
    /// seconds after 36 minutes (the owner, 2026-12-02; the script took
    /// the fallback rate while `container-fps` was not there yet).
    fn smoothing_source_check(&mut self, engine: &Mpv) {
        let Some(written) = self.smoothing.script_source.get() else {
            return;
        };
        let source = self.smoothing_source();
        if source == written {
            return;
        }
        crate::log::report(
            crate::log::Level::Info,
            &format!(
                "smoothing: the source runs at {}/{} fps, the script took {}/{}: written again",
                source.0, source.1, written.0, written.1
            ),
        );
        // The filter keeps more of the source's frames for some rates
        // ([`Work::queue`]).
        let queue = |source| {
            self.smoothing_work(&self.smoothing_plan())
                .map(|work| Work { source, ..work }.queue())
        };
        let result = if queue(written) == queue(source) {
            self.write_smoothing_script()
                .map(|()| self.resync_audio(engine))
        } else {
            self.apply_video_filters(engine)
        };
        if let Err(error) = result {
            crate::log::report(crate::log::Level::Warning, &format!("smoothing: {error}"));
        }
    }

    /// Asks mpv to hold each file before its first frame while smoothing
    /// may run a filter (on, and not Blend), so the filter is in place as
    /// playback starts: added after it, it stopped mpv's core while the
    /// script loaded as the sound played on, and the video then dropped
    /// what it was behind (the host's runs of 2026-11-08: 44 to 62 frames
    /// at each start). Without smoothing the start does not wait for the
    /// window's thread, which is busy while RVP starts.
    pub(crate) fn hold_preloaded(&mut self, engine: &Mpv) {
        let smoothing = &self.settings.smoothing;
        if self.smoothing.held.is_some() || !smoothing.enabled || smoothing.engine == Engine::Blend
        {
            return;
        }
        match engine.hold_preloaded() {
            Ok(()) => self.smoothing.held = Some(Preloaded::default()),
            Err(error) => crate::log::report(
                crate::log::Level::Warning,
                &format!("smoothing: no filter before playback starts: {error}"),
            ),
        }
    }

    /// A file is open and mpv waits before its first frame: the plan from
    /// the demuxer's video track, then mpv goes on. The file starts here
    /// for SVP's wait and the drop watch, as it does again when it is
    /// loaded.
    pub(crate) fn smoothing_preloaded(
        &mut self,
        engine: &Mpv,
        hook: u64,
        video: Option<DemuxVideo>,
        now: Instant,
    ) {
        self.svp
            .file_started(crate::svp::svp_mode(&self.settings), now);
        self.smoothing.file_started();
        self.smoothing.held = Some(Preloaded { video });
        self.apply_smoothing(engine);
        if let Err(error) = engine.continue_preloaded(hook) {
            crate::log::report(crate::log::Level::Warning, &format!("smoothing: {error}"));
        }
    }

    /// mpv's `video-sync`: display-resample while Blend runs, else the
    /// setting.
    #[must_use]
    pub fn effective_video_sync(&self) -> &str {
        if self.smoothing.blend {
            "display-resample"
        } else {
            &self.settings.video_sync
        }
    }

    /// What the plan goes by changed in the file that plays: the plan anew.
    pub(crate) fn smoothing_video_changed(&mut self, engine: &Mpv, changes: Changes) {
        if changes.contains(PropertyId::Deinterlaced)
            && self.model.flag(PropertyId::Deinterlaced) == Some(true)
        {
            self.smoothing.interlaced = true;
        }
        if changes.any(&PLANNED_BY) && self.model.int(PropertyId::VideoHeight).is_some() {
            self.apply_smoothing(engine);
        }
    }

    /// Gives mpv the plan in force when it changed: Blend's options and
    /// RVP's filter (with the decoder it needs). Returns the new plan.
    pub(crate) fn apply_smoothing(&mut self, engine: &Mpv) -> Option<Plan> {
        let smoothing = &self.settings.smoothing;
        if smoothing.enabled
            && (smoothing.engine.is_rife() || smoothing.engine == Engine::Automatic)
        {
            self.make_half_models();
        }
        let plan = self.smoothing_plan();
        self.apply_seek_framedrop(engine, &plan);
        if self.smoothing.applied.as_ref() == Some(&plan) {
            if matches!(plan, Plan::Filter { .. }) {
                self.smoothing_source_check(engine);
            }
            return None;
        }
        let blend = matches!(plan, Plan::Blend(_));
        if blend != self.smoothing.blend {
            self.smoothing.blend = blend;
            drop(engine.post_text("interpolation", if blend { "yes" } else { "no" }));
            drop(engine.post_text("video-sync", self.effective_video_sync()));
            if blend {
                drop(engine.post_text("tscale", "oversample"));
            }
            // mpv knows the display's rate only when it owns the window.
            let refresh = self.picture.screen.refresh;
            let fps = if blend && !self.native_video() && refresh > 1.0 {
                format!("{refresh:.3}")
            } else {
                "0".to_owned()
            };
            drop(engine.post_text("display-fps-override", &fps));
        }
        let filter_before = matches!(self.smoothing.applied, Some(Plan::Filter { .. }));
        let filter_now = matches!(plan, Plan::Filter { .. });
        crate::log::write_plain(
            crate::log::Level::Info,
            &format!(
                "smoothing: {} -> {}",
                self.smoothing
                    .applied
                    .as_ref()
                    .map_or_else(|| "nothing yet".to_owned(), Plan::text),
                plan.text()
            ),
        );
        self.smoothing.applied = Some(plan.clone());
        self.smoothing.watch = FilterWatch::default();
        // Another filter's change may have given mpv this plan's already.
        let given = self.smoothing.given.borrow().as_ref() == Some(&plan);
        if (filter_before || filter_now) && !given {
            drop(self.apply_video_filters(engine));
        }
        Some(plan)
    }

    /// A motion-compensated engine's filter is what mpv got last.
    pub(crate) fn smoothing_filter_in_force(&self) -> bool {
        matches!(self.smoothing.applied, Some(Plan::Filter { .. }))
    }

    /// Exact seeks let mpv's decoder leave out frames before the target
    /// (`hr-seek-framedrop`) while the Playback page allows it
    /// (`Playback::seek_skip_before_target`) and no VapourSynth filter can
    /// be in the chain. The decoder then decodes none of the non-reference
    /// frames before the target, and the others still go through the
    /// filters. mpv's `vapoursynth` filter times its frames by counting
    /// them from the first it gets, so after such a seek its picture is as
    /// many frames ahead of its timestamps, and of the sound, as were left
    /// out, until the next seek (the owner's film, 2026-11-21, 2.8 s past a
    /// keyframe; from 2026-11-10 until then this was on beside RVP's own
    /// smoothing). So never beside RVP's smoothing through VapourSynth
    /// (MVTools, RIFE), RVP's script slot or SVP's filter (SVP mode):
    /// every frame from the keyframe on goes through them. `fruc_vulkan`
    /// and mpv's own filters keep each frame's timestamp. The engine starts
    /// mpv with "no".
    pub(crate) fn apply_seek_framedrop(&mut self, engine: &Mpv, plan: &Plan) {
        let scripts = &self.settings.vapoursynth;
        let counted = plan.counts_frames()
            || (scripts.enabled && scripts.script.is_some())
            || crate::svp::svp_mode(&self.settings);
        let skip = self.settings.playback.seek_skip_before_target && !counted;
        if self.smoothing.framedrop.unwrap_or(false) != skip {
            self.smoothing.framedrop = Some(skip);
            drop(engine.post_text("hr-seek-framedrop", if skip { "yes" } else { "no" }));
        }
    }

    /// Video > Motion Smoothing's commands; the notice says what runs.
    pub(crate) fn smoothing_command(
        &mut self,
        engine: &Mpv,
        command: SmoothingCommand,
    ) -> UiRequest {
        let smoothing = &mut self.settings.smoothing;
        match command {
            SmoothingCommand::Toggle => smoothing.enabled = !smoothing.enabled,
            SmoothingCommand::Engine(chosen) => {
                smoothing.engine = chosen;
                smoothing.enabled = true;
            }
            SmoothingCommand::Preset(preset) => smoothing.preset = preset,
            SmoothingCommand::Profile(profile) => smoothing.profile = profile,
            SmoothingCommand::DisplayRate(display) => {
                let target = if display { "display" } else { "2x" };
                target.clone_into(&mut smoothing.target);
            }
        }
        self.smoothing.forget_steps();
        self.save_settings();
        self.hold_preloaded(engine);
        self.apply_smoothing(engine);
        UiRequest::Osd(format!(
            "Motion smoothing: {}",
            self.smoothing_plan().text()
        ))
    }

    /// The check mark of a Motion Smoothing item.
    pub(crate) fn smoothing_checked(&self, command: SmoothingCommand) -> bool {
        let smoothing = &self.settings.smoothing;
        match command {
            SmoothingCommand::Toggle => smoothing.enabled,
            SmoothingCommand::Engine(engine) => smoothing.engine == engine,
            SmoothingCommand::Preset(preset) => smoothing.preset == preset,
            SmoothingCommand::Profile(profile) => smoothing.profile == profile,
            SmoothingCommand::DisplayRate(display) => (smoothing.target == "display") == display,
        }
    }

    /// Looks once, while nothing plays, whether libmpv's FFmpeg has
    /// `fruc_vulkan`: mpv takes libavfilter's filters by name and refuses
    /// unknown ones when they are added, before any frame. OpenGL, chosen
    /// or in Direct3D 11's place, has no use for it.
    pub(crate) fn probe_fruc(&mut self, engine: &Mpv) {
        if !self.native_video() {
            return;
        }
        self.smoothing.fruc = engine
            .command("vf", &["add", "@rvpprobe:lavfi-fruc_vulkan"])
            .is_ok();
        if self.smoothing.fruc {
            drop(engine.command("vf", &["remove", "@rvpprobe"]));
        }
    }

    /// Once a second, the watch over the filter in force
    /// ([`FilterWatch`]): an engine whose filter never raised the rate did
    /// not start here (RIFE or `fruc_vulkan` without their GPU, MVTools
    /// without its plugin; mpv drops a filter that fails) and is left out
    /// for the session; one that leaves the output dropping more than
    /// [`DROP_SHARE`] of its frames over the drop window, or more than
    /// [`AT_ONCE_SHARE`] over [`AT_ONCE`], takes one step lighter for the
    /// rest of the file. Either way the next plan runs, with a notice.
    pub fn smoothing_watch(&mut self, engine: &Mpv, now: Instant) -> Option<UiRequest> {
        let Some(Plan::Filter {
            engine: running,
            rate,
            ..
        }) = self.smoothing.applied.clone()
        else {
            self.smoothing.watch = FilterWatch::default();
            self.smoothing.lag.last = None;
            self.smoothing.lag.steady = 0;
            return None;
        };
        let tick = Tick {
            now,
            playing: self.model.playing(),
            time: self.model.double(PropertyId::TimePos).unwrap_or(0.0),
            speed: self.model.double(PropertyId::Speed).unwrap_or(1.0),
            source_fps: self.model.double(PropertyId::ContainerFps).unwrap_or(0.0),
            filter_fps: self.model.double(PropertyId::EstimatedVfFps).unwrap_or(0.0),
            planned_fps: per_second(rate),
            dropped: self.model.int(PropertyId::FrameDropCount).unwrap_or(0),
        };
        let before = self.smoothing_plan().text();
        if self.smoothing.lag.tick(&tick) {
            crate::log::write_plain(
                crate::log::Level::Info,
                &format!(
                    "smoothing: {before} keeps up, but the output drops a frame in each second"
                ),
            );
        }
        let window = match self.settings.smoothing.drop_window {
            0 => None,
            seconds => Some(Duration::from_secs(u64::from(seconds))),
        };
        let verdict = self.smoothing.watch.tick(&tick, window);
        if self.smoothing.watch.proven {
            self.smoothing.ran.insert(running);
        }
        if let Some(judged) = self.smoothing.watch.judged {
            log_judged(judged, &before);
        }
        match verdict {
            Verdict::Wait => return None,
            Verdict::Lighter => {
                let at_once = self
                    .smoothing
                    .watch
                    .judged
                    .is_some_and(|judged| judged.at_once);
                // RIFE's presets change only its GPU threads (the host's
                // RIFE at 1080p dropped as many frames at Medium as at
                // Quality): one far beyond the card gives way to its
                // half-size search or a smaller picture, then to MVTools.
                let steps = if at_once && running.is_rife() {
                    steps_past(
                        &self.settings.smoothing,
                        &self.smoothing_facts(),
                        self.smoothing_lightened(),
                    )
                } else {
                    1
                };
                let stepped = self.smoothing_lightened().stepped(steps);
                self.smoothing.dropped = stepped.dropped;
                self.smoothing.below = stepped.below;
                self.smoothing.busy_at_step = self.smoothing.busy;
                self.apply_smoothing(engine);
                return Some(UiRequest::Osd(format!(
                    "Motion smoothing: {before} dropped frames here; {}",
                    self.smoothing_plan().text()
                )));
            }
            Verdict::LeaveOut if self.smoothing.ran.contains(&running) => return None,
            Verdict::LeaveOut => {}
        }
        if let Some(lost) = self.lost_engine(engine, running) {
            return Some(lost);
        }
        match running {
            Engine::FrucVulkan => self.smoothing.fruc = false,
            Engine::Rife => self.smoothing.runtime.rife = None,
            Engine::RifeHalf | Engine::RifeTrt | Engine::RifeTrtHalf => {
                self.smoothing.left_out.insert(running);
            }
            Engine::MvTools => self.smoothing.runtime.mvtools = false,
            Engine::Automatic | Engine::Blend => return None,
        }
        crate::log::write_plain(
            crate::log::Level::Warning,
            &format!(
                "smoothing: {} did not raise the rate ({:.3} fps in, {:.3} out): left out for the session",
                running.text(),
                tick.source_fps,
                tick.filter_fps
            ),
        );
        self.apply_smoothing(engine);
        Some(UiRequest::Osd(format!(
            "Motion smoothing: {} did not run here; {}",
            running.text(),
            self.smoothing_plan().text()
        )))
    }

    /// The notice when `running`'s script asked for a TensorRT engine: it
    /// was measured, so it is in the plan, but its file is gone. The
    /// calibration builds it again.
    fn lost_engine(&mut self, engine: &Mpv, running: Engine) -> Option<UiRequest> {
        if !running.is_trt() || std::fs::remove_file(self.smoothing_request_path()).is_err() {
            return None;
        }
        crate::log::write_plain(
            crate::log::Level::Warning,
            &format!(
                "smoothing: {} has lost its engine: the calibration builds it again when nothing plays",
                running.text()
            ),
        );
        self.calibrate_engines(&[running]);
        self.apply_smoothing(engine);
        Some(UiRequest::Osd(format!(
            "Motion smoothing: {} needs its engine built again; {}",
            running.text(),
            self.smoothing_plan().text()
        )))
    }

    /// The processors' load over the last second, from the shell: all of
    /// it and RVP's share (0 to 1).
    pub fn set_processors(&mut self, processors: Option<(f64, f64)>) {
        self.smoothing.busy = processors.map(|(all, own)| (all - own).max(0.0));
    }

    /// A seek started: steps down that other programs' load took come back
    /// once that load is gone, while mpv restarts the filter anyway (the
    /// owner, 2026-11-07); steps the engine took on its own stay.
    pub(crate) fn smoothing_seek(&mut self, engine: &Mpv) {
        let smoothing = &self.smoothing;
        let (Some(then), Some(now)) = (smoothing.busy_at_step, smoothing.busy) else {
            return;
        };
        let taken = smoothing.dropped > 0 || smoothing.below > 0;
        if !taken || then < BUSY_STEP || now > BUSY_GONE {
            return;
        }
        crate::log::write_plain(
            crate::log::Level::Info,
            &format!(
                "smoothing: other programs' load is gone ({:.0} % of the processors, {:.0} % at the step): the steps down come back at the seek",
                now * 100.0,
                then * 100.0
            ),
        );
        self.smoothing.forget_steps();
        self.apply_smoothing(engine);
    }

    /// Which engines this machine has, for the settings window.
    #[must_use]
    pub fn smoothing_engines(&self) -> Value {
        serde_json::json!({
            "mvtools": self.smoothing.runtime.mvtools,
            "rife": self.smoothing.runtime.rife.is_some(),
            "fruc": self.smoothing.fruc,
            "rife-half": self.has_rife_half(),
            "rife-trt": self.trt_ready(Engine::RifeTrt),
            "rife-trt-half": self.trt_ready(Engine::RifeTrtHalf),
        })
    }

    /// True when taking a smoothing step of the GPU power budget now
    /// would change what runs.
    pub(crate) fn smoothing_step_changes(&self, step: Step) -> bool {
        match (step, self.smoothing_plan()) {
            (Step::SmoothingLighter, now @ Plan::Filter { .. }) => {
                let lighter = Lightened {
                    lighter: true,
                    ..self.smoothing_lightened()
                };
                plan(&self.settings.smoothing, &self.smoothing_facts(), lighter) != now
            }
            (Step::SmoothingBlend, Plan::Filter { .. })
            | (Step::SmoothingOff, Plan::Filter { .. } | Plan::Blend(_)) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_paths_stay_one_python_literal() {
        // A folder whose name has a line break and a quote.
        let path = python_path(Path::new("/state/odd\nname's/vs-mlrt"));
        assert_eq!(path, "'/state/odd\\nname\\'s/vs-mlrt'");
        assert!(!path.contains('\n'));
    }

    /// Windows reads the plugin's path in the system's code page; the
    /// model's own name says RIFE's version and stays.
    #[test]
    fn rifes_model_is_found_under_other_letters() {
        let model = Path::new("/Проба/rife-v4.6_ensembleFalse");
        let mut text = String::new();
        let work = work(Engine::Rife, Preset::Fast, (24, 1), (60, 1));
        rife_script(&mut text, &work, Path::new("/librife"), model);
        let whole = "model_path='/Проба/rife-v4.6_ensembleFalse'";
        assert_eq!(text.contains(whole), !cfg!(windows), "{text}");
        assert_eq!(text.contains("model_path=model,"), cfg!(windows), "{text}");
        let lines = short_folder(model);
        assert!(lines.contains("GetShortPathNameW(folder, short, 1024)"));
        assert!(lines.ends_with("model = os.path.join(folder, name)\n"));
        let mut text = String::new();
        rife_script(&mut text, &work, Path::new("/librife"), Path::new("/a/b"));
        assert!(text.contains("model_path='/a/b'"), "{text}");
    }

    /// The budget offers its lighter step where it changes what runs. With
    /// RIFE (TensorRT) at Fast it took the step for none and went on to
    /// Blend (the Linux audit's M11).
    #[test]
    fn the_lighter_step_takes_both_rifes_to_mvtools() {
        let changes = |engine, preset, dropped| {
            let settings = SmoothingSettings {
                preset,
                ..on(engine)
            };
            let machine = Facts {
                engines: Engines {
                    rife_trt: true,
                    ..facts().engines
                },
                ..facts()
            };
            let now = Lightened {
                dropped,
                ..Lightened::default()
            };
            let lighter = Lightened {
                lighter: true,
                ..now
            };
            plan(&settings, &machine, now) != plan(&settings, &machine, lighter)
        };
        for engine in [Engine::Rife, Engine::RifeTrt] {
            assert!(changes(engine, Preset::Fast, 0), "{engine:?}");
        }
        assert!(!changes(Engine::MvTools, Preset::Fast, 0));
        assert!(changes(Engine::MvTools, Preset::Medium, 0));
        // Dropped frames had taken RIFE to MVTools already.
        assert!(changes(Engine::Rife, Preset::Medium, 1));
        assert!(!changes(Engine::Rife, Preset::Medium, 2));
    }

    /// Frames mpv's `vapoursynth` filter does not take, or the scripts
    /// would count wrongly, get Blend, and no engine is blamed for them;
    /// `fruc_vulkan` is no script and takes them.
    #[test]
    fn frames_no_script_takes_are_blended() {
        let cases = [
            (
                Facts {
                    interlaced: true,
                    ..facts()
                },
                "interlaced video",
            ),
            (
                Facts {
                    width: 853,
                    height: 480,
                    ..facts()
                },
                "a picture of an odd size",
            ),
        ];
        for (facts, why) in cases {
            for engine in [Engine::Automatic, Engine::MvTools, Engine::Rife] {
                assert_eq!(
                    plan(&on(engine), &facts, Lightened::default()),
                    Plan::Blend(why),
                    "{engine:?}"
                );
            }
            let fruc = plan(&on(Engine::FrucVulkan), &facts, Lightened::default());
            assert!(matches!(
                fruc,
                Plan::Filter {
                    engine: Engine::FrucVulkan,
                    ..
                }
            ));
        }
    }

    /// Never 16 times the source's frames: `MVTools` ends the process.
    #[test]
    fn few_frames_a_second_are_not_multiplied_too_far() {
        let rate = |source_fps, display_fps| {
            let facts = Facts {
                source_fps,
                display_fps,
                ..facts()
            };
            match plan(&on(Engine::MvTools), &facts, Lightened::default()) {
                Plan::Filter { rate, .. } => Ok(per_second(rate)),
                other => Err(other.text()),
            }
        };
        assert_eq!(rate(24.0, 144.0), Ok(144.0));
        assert_eq!(rate(24.0, 360.0), Ok(360.0));
        assert_eq!(rate(24.0, 480.0), Ok(240.0));
        assert_eq!(rate(8.0, 144.0), Ok(72.0));
        let few = "Blend (the video has too few frames a second)".to_owned();
        assert_eq!(rate(1.0, 60.0), Err(few));
    }

    /// 50 fps to a 59.94 Hz screen is a fifth more and no failure; the
    /// file's own rate after the filter is one.
    #[test]
    fn a_small_rise_of_the_rate_counts() {
        let run = |filter_fps: f64| {
            let start = Instant::now();
            let mut watch = FilterWatch::default();
            (0..20_u32)
                .map(|n| {
                    watch.tick(
                        &Tick {
                            now: start + Duration::from_secs(u64::from(n)),
                            playing: true,
                            time: f64::from(n),
                            speed: 1.0,
                            source_fps: 50.0,
                            filter_fps,
                            planned_fps: 60000.0 / 1001.0,
                            dropped: 0,
                        },
                        None,
                    )
                })
                .find(|verdict| *verdict != Verdict::Wait)
        };
        assert_eq!(run(59.94), None);
        assert_eq!(run(50.0), Some(Verdict::LeaveOut));
    }

    /// 1080p as the video has it.
    const HD: Picture = Picture {
        width: 1920,
        height: 1080,
        resized: false,
        fit: None,
    };

    fn facts() -> Facts {
        Facts {
            width: 1920,
            height: 1080,
            source_fps: 24000.0 / 1001.0,
            display_fps: 60.0,
            engines: Engines {
                mvtools: true,
                rife: true,
                fruc: true,
                rife_trt: false,
                ..Engines::default()
            },
            ..Facts::default()
        }
    }

    /// What a script and a filter are made for at 1080p.
    fn work(engine: Engine, preset: Preset, source: (u64, u64), rate: (u64, u64)) -> Work {
        Work {
            engine,
            preset,
            source,
            rate,
            width: 1920,
            height: 1080,
        }
    }

    fn on(engine: Engine) -> SmoothingSettings {
        SmoothingSettings {
            enabled: true,
            engine,
            ..SmoothingSettings::default()
        }
    }

    #[test]
    fn rates_become_fractions() {
        assert_eq!(rational(23.976), (24000, 1001));
        assert_eq!(rational(24000.0 / 1001.0), (24000, 1001));
        assert_eq!(rational(59.94), (60000, 1001));
        assert_eq!(rational(59.951), (60000, 1001));
        assert_eq!(rational(60.0), (60, 1));
        assert_eq!(rational(143.98), (144, 1));
        assert_eq!(rational(25.0), (25, 1));
        assert_eq!(rational(75.2), (75200, 1000));
        assert_eq!(target_rate("display", 23.976, 60.0), Some((60, 1)));
        assert_eq!(target_rate("display", 23.976, 0.0), Some((48000, 1001)));
        assert_eq!(target_rate("2x", 25.0, 60.0), Some((50, 1)));
        assert_eq!(target_rate("2x", 0.0, 60.0), None);
        assert_eq!(target_rate("120", 0.0, 0.0), Some((120, 1)));
    }

    #[test]
    fn the_plan_follows_the_owners_defaults_and_gives_way() {
        // Off by default.
        assert_eq!(
            plan(
                &SmoothingSettings::default(),
                &facts(),
                Lightened::default()
            ),
            Plan::Off("off")
        );
        // On: MVTools medium at the display's rate up to 1080p; above it
        // Blend as long as no calibration says what keeps the rate.
        let settings = on(Engine::MvTools);
        assert_eq!(
            plan(&settings, &facts(), Lightened::default()),
            Plan::Filter {
                engine: Engine::MvTools,
                preset: Preset::Medium,
                rate: (60, 1),
                picture: HD,
            }
        );
        let tall = Facts {
            width: 3840,
            height: 2160,
            ..facts()
        };
        let blend = plan(&settings, &tall, Lightened::default());
        assert_eq!(blend, Plan::Blend("not calibrated yet"));
        assert_eq!(blend.text(), "Blend (not calibrated yet)");
        // SVP attached, RVP's own script, or nothing to gain: off.
        for (changed, reason) in [
            (
                Facts {
                    svp_attached: true,
                    ..facts()
                },
                "SVP is attached",
            ),
            (
                Facts {
                    svp_waiting: true,
                    ..facts()
                },
                "waiting for SVP",
            ),
            (
                Facts {
                    script_slot: true,
                    ..facts()
                },
                "RVP's VapourSynth script runs",
            ),
            (
                Facts {
                    source_fps: 59.94,
                    ..facts()
                },
                "the video plays at that rate already",
            ),
            (
                Facts {
                    height: 0,
                    ..facts()
                },
                "no video",
            ),
        ] {
            assert_eq!(
                plan(&settings, &changed, Lightened::default()),
                Plan::Off(reason)
            );
        }
        // Engines that cannot run give way.
        let bare = Facts {
            engines: Engines {
                mvtools: true,
                rife: false,
                fruc: false,
                rife_trt: false,
                ..Engines::default()
            },
            ..facts()
        };
        for engine in [Engine::Rife, Engine::FrucVulkan] {
            assert!(matches!(
                plan(&on(engine), &bare, Lightened::default()),
                Plan::Filter {
                    engine: Engine::MvTools,
                    ..
                }
            ));
        }
        let none = Facts {
            engines: Engines::default(),
            ..bare
        };
        assert_eq!(
            plan(&on(Engine::Rife), &none, Lightened::default()),
            Plan::Blend("MVTools is missing or did not run here")
        );
        let chosen = plan(&on(Engine::Blend), &facts(), Lightened::default());
        assert_eq!(chosen, Plan::Blend(""));
        assert_eq!(chosen.text(), "Blend");
    }

    /// In the place of an engine that is not here MVTools takes the page's
    /// preset; Medium is for steps down.
    #[test]
    fn a_missing_engine_leaves_mvtools_the_pages_preset() {
        let bare = Facts {
            engines: Engines {
                mvtools: true,
                ..Engines::default()
            },
            ..facts()
        };
        for engine in [Engine::Rife, Engine::RifeTrtHalf, Engine::FrucVulkan] {
            let quality = SmoothingSettings {
                preset: Preset::Quality,
                ..on(engine)
            };
            let first = steps(&quality, &bare).first().copied();
            let best = (Engine::MvTools, Preset::Quality, 1080);
            assert_eq!(first, Some(best), "{engine:?}");
        }
    }

    /// A 4K film as a 2560x1440 screen gets it.
    fn film(fitting: Option<crate::calibration::Fitting>) -> Facts {
        Facts {
            width: 3840,
            height: 2160,
            fit: Some(Fit {
                width: 2560,
                height: 1440,
                screen: (2560, 1440),
            }),
            fitting,
            ..facts()
        }
    }

    /// A finished calibration of MVTools by which every preset keeps 60
    /// frames a second up to 1080p, Fast alone at 1440p and none at 2160p.
    fn fast_at_1440p() -> crate::calibration::Calibration {
        let mut points = Vec::new();
        while let Some((engine, preset, (width, height))) =
            crate::calibration::next(&points, &[Engine::MvTools], &[])
        {
            let fps = match (preset, height) {
                (_, ..=1080) => 200.0,
                (Preset::Fast, 1440) => 140.0,
                (Preset::Medium, 1440) => 70.0,
                _ => 48.0,
            };
            points.push(crate::calibration::Point {
                engine,
                preset,
                width,
                height,
                fps,
            });
        }
        crate::calibration::Calibration {
            version: crate::calibration::VERSION,
            points,
            ..crate::calibration::Calibration::default()
        }
    }

    #[test]
    fn the_plan_goes_by_the_size_the_engine_gets() {
        let calibration = fast_at_1440p();
        let settings = on(Engine::MvTools);
        let run = |facts: &Facts| plan(&settings, facts, Lightened::default());
        // Made smaller for the screen, the film gets the preset that keeps
        // the rate at that size, and the status says the size.
        let smaller = run(&film(Some(calibration.fitting(2560, 1440, 60.0))));
        assert_eq!(
            smaller,
            Plan::Filter {
                engine: Engine::MvTools,
                preset: Preset::Fast,
                rate: (60, 1),
                picture: Picture {
                    width: 2560,
                    height: 1440,
                    resized: true,
                    fit: film(None).fit,
                },
            }
        );
        assert_eq!(smaller.text(), "MVTools Fast, 60.00 fps at 2560x1440");
        // On a 4K screen the engine gets all of it: nothing keeps that.
        let whole = Facts {
            fit: None,
            ..film(Some(calibration.fitting(3840, 2160, 60.0)))
        };
        assert_eq!(run(&whole), Plan::Blend("too slow here at this size"));
        // The video's own size goes unsaid.
        assert_eq!(run(&facts()).text(), "MVTools Medium, 60.00 fps");
        // RVP's own filters changed it (Video > Resize): it is said.
        let resized = Facts {
            width: 1280,
            height: 720,
            resized: true,
            ..facts()
        };
        assert_eq!(
            run(&resized).text(),
            "MVTools Medium, 60.00 fps at 1280x720"
        );
    }

    #[test]
    fn above_1080p_an_engine_runs_only_when_the_calibration_promises_it() {
        let settings = on(Engine::MvTools);
        let run = |facts: &Facts| plan(&settings, facts, Lightened::default());
        // Not calibrated: Blend, however the picture got its size; a film of
        // 1066 lines has a third more pixels than 1080p.
        let uncalibrated = Plan::Blend("not calibrated yet");
        assert_eq!(run(&film(None)), uncalibrated);
        for (width, height) in [(2560, 1440), (2560, 1066), (1440, 1100)] {
            let native = Facts {
                width,
                height,
                ..facts()
            };
            assert_eq!(run(&native), uncalibrated, "{width}x{height}");
        }
        // Up to 1080p an engine runs at once, a film made that small too.
        let small = Facts {
            fit: Some(Fit {
                width: 1920,
                height: 1080,
                screen: (1920, 1080),
            }),
            ..film(None)
        };
        assert_eq!(run(&small).text(), "MVTools Medium, 60.00 fps at 1920x1080");
        // The page's height counts for the picture the engine gets.
        let fitting = Some(fast_at_1440p().fitting(2560, 1440, 60.0));
        let limit = |max_height| SmoothingSettings {
            max_height,
            ..on(Engine::MvTools)
        };
        for (max_height, runs) in [(1080, false), (1440, true), (2160, true)] {
            let plan = plan(&limit(max_height), &film(fitting), Lightened::default());
            assert_eq!(matches!(plan, Plan::Filter { .. }), runs, "{max_height}");
            if !runs {
                let why = "higher than the Motion Smoothing page allows";
                assert_eq!(plan, Plan::Blend(why));
            }
        }
        // A calibration stopped in MVTools' measurements says nothing of it
        // yet: Blend above 1080p, the engine below.
        let mut stopped = fast_at_1440p();
        stopped.points.pop();
        let half = |width, height| Some(stopped.fitting(width, height, 60.0));
        assert_eq!(run(&film(half(2560, 1440))), uncalibrated);
        let hd = Facts {
            fitting: half(1920, 1080),
            ..facts()
        };
        assert_eq!(run(&hd).text(), "MVTools Medium, 60.00 fps");
        // NVIDIA Optical Flow gets the film as it is and is not measured:
        // MVTools takes its place, or Blend.
        let optical = |fitting| {
            plan(
                &on(Engine::FrucVulkan),
                &film(fitting),
                Lightened::default(),
            )
        };
        assert_eq!(
            optical(fitting).text(),
            "MVTools Fast, 60.00 fps at 2560x1440"
        );
        assert_eq!(optical(None), uncalibrated);
        let hd = plan(&on(Engine::FrucVulkan), &facts(), Lightened::default());
        assert!(matches!(
            hd,
            Plan::Filter {
                engine: Engine::FrucVulkan,
                picture: HD,
                ..
            }
        ));
    }

    #[test]
    fn the_reserve_is_bounded_by_time_and_memory() {
        let queue = |engine, source, rate, width, height| {
            let queue = Work {
                width,
                height,
                ..work(engine, Preset::Fast, source, rate)
            }
            .queue();
            (queue.buffered, queue.asked)
        };
        let film = (24000, 1001);
        let ntsc = (60000, 1001);
        // Three quarters of a second of the output, of 1080p and 1440p.
        assert_eq!(queue(Engine::MvTools, film, ntsc, 1920, 1080), (1, 45));
        assert_eq!(queue(Engine::MvTools, film, ntsc, 2560, 1440), (1, 45));
        assert_eq!(queue(Engine::Rife, film, ntsc, 1920, 1080), (1, 45));
        // At 2160p as many as 1 GB of finished and 1 GB of decoded frames
        // hold: 25 MB each in 10 bits.
        assert_eq!(queue(Engine::MvTools, film, ntsc, 3840, 2160), (1, 43));
        // Never fewer than are worked on at once, nor more than mpv takes.
        assert_eq!(queue(Engine::MvTools, film, ntsc, 7680, 4320), (1, 24));
        assert_eq!(queue(Engine::Rife, film, (48, 1), 7680, 4320), (2, 8));
        assert_eq!(queue(Engine::MvTools, film, (240, 1), 1920, 1080), (1, 99));
        // Little to make between the source's frames: those the script
        // reads lie as far as the frames asked for, and mpv keeps more.
        assert_eq!(
            queue(Engine::MvTools, (50, 1), (60, 1), 1920, 1080),
            (2, 45)
        );
        assert_eq!(
            queue(Engine::MvTools, (57, 1), (60, 1), 1920, 1080),
            (2, 45)
        );
        // The script works on as many at once as before, however many are
        // asked for.
        for (engine, threads) in [(Engine::MvTools, 24), (Engine::Rife, 8)] {
            let text = script(
                &work(engine, Preset::Fast, film, ntsc),
                &Files::default(),
                &Parts::default(),
            );
            assert!(
                text.contains(&format!(
                    "core.num_threads = min(core.num_threads, {threads})\n"
                )),
                "{text}"
            );
        }
    }

    #[test]
    fn above_1080p_mvtools_searches_on_a_half_size_copy() {
        let text = |preset, width, height| {
            script(
                &Work {
                    width,
                    height,
                    ..work(Engine::MvTools, preset, (24000, 1001), (60, 1))
                },
                &Files::default(),
                &Parts::default(),
            )
        };
        // Blocks of 16 on the copy are Fast's 32 of the picture, 8 are
        // Medium's 16; the full picture is moved.
        let fast = text(Preset::Fast, 2560, 1440);
        assert!(fast.contains("kw = dict(blksize=16, overlap=8, search=2"));
        assert!(fast.contains(
            "return core.mv.BlockFPS(clip, sup, bv, fv, mode=3, num=60, den=1, thscd1=100"
        ));
        let medium = text(Preset::Medium, 2560, 1066);
        assert!(medium.contains("kw = dict(blksize=8, overlap=4, search=2"));
        assert!(medium.contains("return core.mv.FlowFPS(clip, sup, bv, fv, mask=1, ml=100"));
        for half in [&fast, &medium] {
            assert!(half.contains("format=vs.GRAY8"), "{half}");
            // The full search stands behind it.
            assert!(
                half.contains(
                    "try:\n    clip = half_search(clip)\n\
                     except Exception:\n    clip = full_search(clip)\n"
                ),
                "{half}"
            );
        }
        assert!(medium.contains("    kw = dict(blksize=16, overlap=8, search=3"));
        assert!(
            medium.contains("    clip = core.mv.FlowFPS(clip, sup, bv, fv, num=60, den=1, mask=2")
        );
        // Quality searches the full picture, once.
        let quality = text(Preset::Quality, 3840, 2160);
        assert!(!quality.contains("half_search") && !quality.contains("Recalculate"));
        assert!(quality.contains("\nkw = dict(blksize=16, overlap=8, search=3"));
        // Up to 1080p every preset is what it was.
        for preset in Preset::ALL {
            assert!(!text(preset, 1920, 1080).contains("half_search"));
        }
        assert!(text(Preset::Quality, 1920, 1080).contains("Recalculate"));
    }

    #[test]
    fn the_smaller_picture_comes_before_the_script_in_one_entry() {
        let fit = Fit {
            width: 2560,
            height: 1440,
            screen: (2560, 1440),
        };
        let entry = filter_entry(
            &work(Engine::MvTools, Preset::Fast, (24000, 1001), (60, 1)),
            Some(fit),
            Path::new("/s.vpy"),
        );
        assert!(
            entry.starts_with("@rvpsmoothfit:lavfi=[scale=w='min(iw,"),
            "{entry}"
        );
        assert!(
            entry.contains(":flags=bicubic],@rvpsmooth:vapoursynth=file=%6%/s.vpy:"),
            "{entry}"
        );
    }

    #[test]
    fn the_calibration_measures_a_moving_picture_through_the_same_script() {
        let work = work(Engine::MvTools, Preset::Fast, (24000, 1001), (60, 1));
        let measured = script(
            &work,
            &Files::default(),
            &Parts {
                calibration: true,
                ..Parts::default()
            },
        );
        let played = script(&work, &Files::default(), &Parts::default());
        assert_eq!(measured.replacen(CALIBRATION_PICTURE, "", 1), played);
        // Before the source's frames are taken for the cuts and the
        // original.
        let at = |part: &str| measured.find(part).unwrap_or(usize::MAX);
        assert!(at("clip = calibration_picture(clip)\n") < at("src = clip\n"));
    }

    #[test]
    fn the_budgets_steps_lighten_then_blend_then_stop() {
        let quality = SmoothingSettings {
            preset: Preset::Quality,
            ..on(Engine::MvTools)
        };
        let lighter = Lightened {
            lighter: true,
            ..Lightened::default()
        };
        assert!(matches!(
            plan(&quality, &facts(), lighter),
            Plan::Filter {
                preset: Preset::Medium,
                ..
            }
        ));
        assert!(matches!(
            plan(&on(Engine::Rife), &facts(), lighter),
            Plan::Filter {
                engine: Engine::MvTools,
                preset: Preset::Medium,
                ..
            }
        ));
        let blend = Lightened {
            blend: true,
            ..lighter
        };
        assert_eq!(
            plan(&quality, &facts(), blend),
            Plan::Blend("the GPU power budget")
        );
        let off = Lightened { off: true, ..blend };
        assert_eq!(
            plan(&quality, &facts(), off),
            Plan::Off("the GPU power budget")
        );
    }

    /// Steps that dropped frames took among RIFE's own before the budget's:
    /// that one goes to MVTools' first, and the next drops go on from there.
    #[test]
    fn the_budgets_lighter_step_takes_rife_to_mvtools_after_drops_too() {
        let machine = Facts {
            engines: Engines {
                rife_half: true,
                ..facts().engines
            },
            ..facts()
        };
        let settings = on(Engine::Rife);
        let at = |lightened| match plan(&settings, &machine, lightened) {
            Plan::Filter { engine, preset, .. } => Some((engine, preset)),
            _ => None,
        };
        let (medium, fast) = (
            Some((Engine::MvTools, Preset::Medium)),
            Some((Engine::MvTools, Preset::Fast)),
        );
        let rifes = [
            Some((Engine::Rife, Preset::Medium)),
            Some((Engine::Rife, Preset::Fast)),
            Some((Engine::RifeHalf, Preset::Medium)),
            Some((Engine::RifeHalf, Preset::Fast)),
        ];
        for (dropped, rife) in (0..).zip(rifes) {
            let before = Lightened {
                dropped,
                ..Lightened::default()
            };
            assert_eq!(at(before), rife);
            let taken = Lightened {
                lighter: true,
                ..before
            };
            assert_eq!(at(taken), medium);
            let stepped = taken.stepped(1);
            assert_eq!(at(stepped), fast);
            assert_eq!(at(stepped.stepped(1)), None);
            // Given back, RIFE is where it was; taken again, MVTools is.
            let given = Lightened {
                lighter: false,
                ..stepped
            };
            assert_eq!(at(given), rife);
            // Its own drops go on among RIFE's steps; past them MVTools is
            // as light as it had to be.
            let next = rifes.get(usize::from(dropped) + 1).copied();
            assert_eq!(at(given.stepped(1)), next.unwrap_or(fast));
        }
        let own = |dropped| Lightened {
            lighter: true,
            dropped,
            ..Lightened::default()
        };
        assert_eq!((at(own(4)), at(own(5)), at(own(6))), (medium, fast, None));
    }

    /// The steps are places on a ladder: another profile, engine or screen
    /// makes another ladder, on which they would be anything, Blend too.
    #[test]
    fn steps_down_end_with_the_ladder_they_were_taken_on() {
        let dir = std::env::temp_dir().join(format!("rvp-smoothing-steps-{}", std::process::id()));
        let mut app = App::new(crate::Settings::default(), &dir).expect("app");
        let engine = Mpv::new(&rvp_engine::EngineOptions::headless()).expect("engine");
        let taken = |app: &mut App| {
            app.smoothing.dropped = 2;
            app.smoothing.below = 1;
        };
        let gone = |app: &App| {
            let left = app.smoothing_lightened();
            assert_eq!((left.dropped, left.below), (0, 0));
        };
        taken(&mut app);
        app.smoothing_command(&engine, SmoothingCommand::Profile(Profile::Performance));
        gone(&app);
        taken(&mut app);
        let mut settings = app.settings.clone();
        settings.smoothing.max_height = 1440;
        app.apply_settings(&engine, settings);
        gone(&app);
        taken(&mut app);
        let screen = crate::picture::Screen {
            width: 1920,
            height: 1080,
            ..app.picture.screen
        };
        app.set_screen(&engine, screen);
        gone(&app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropped_frames_lighten_the_preset_then_the_engine_then_blend() {
        let quality = |engine| SmoothingSettings {
            preset: Preset::Quality,
            ..on(engine)
        };
        let dropped = |steps| Lightened {
            dropped: steps,
            ..Lightened::default()
        };
        let machine = Facts {
            engines: Engines {
                mvtools: true,
                rife: true,
                fruc: true,
                rife_trt: false,
                ..Engines::default()
            },
            ..facts()
        };
        let filter = |engine, preset| Plan::Filter {
            engine,
            preset,
            rate: (60, 1),
            picture: HD,
        };
        // A RIFE far beyond the card gives way to MVTools at once from
        // the preset it runs at.
        for (taken, running) in [(0, Preset::Quality), (1, Preset::Medium), (2, Preset::Fast)] {
            assert_eq!(
                plan(&quality(Engine::Rife), &machine, dropped(taken)),
                filter(Engine::Rife, running)
            );
            let past = steps_past(&quality(Engine::Rife), &machine, dropped(taken));
            assert_eq!(
                plan(&quality(Engine::Rife), &machine, dropped(taken + past)),
                filter(Engine::MvTools, Preset::Medium)
            );
        }
        for gpu in [Engine::Rife, Engine::FrucVulkan] {
            let steps: Vec<Plan> = (0..6)
                .map(|n| plan(&quality(gpu), &machine, dropped(n)))
                .collect();
            assert_eq!(
                steps,
                [
                    filter(gpu, Preset::Quality),
                    filter(gpu, Preset::Medium),
                    filter(gpu, Preset::Fast),
                    filter(Engine::MvTools, Preset::Medium),
                    filter(Engine::MvTools, Preset::Fast),
                    Plan::Blend("frames were dropped"),
                ]
            );
        }
        assert_eq!(
            plan(&on(Engine::MvTools), &machine, dropped(1)),
            filter(Engine::MvTools, Preset::Fast)
        );
        assert_eq!(
            plan(&on(Engine::MvTools), &machine, dropped(2)),
            Plan::Blend("frames were dropped")
        );
        // 5 % of 60 frames a second over 6 s: 18 frames.
        assert!(!too_many_drops(18, 60.0, 6.0, DROP_SHARE));
        assert!(too_many_drops(19, 60.0, 6.0, DROP_SHARE));
        assert!(!too_many_drops(150, 60.0, 5.0, AT_ONCE_SHARE));
        assert!(too_many_drops(151, 60.0, 5.0, AT_ONCE_SHARE));
        // A seek between leaves the drops unjudged; a machine that plays
        // slower than real time is judged.
        assert!(played_on(10.0, 16.1, 6.0, 1.0));
        assert!(played_on(10.0, 13.0, 6.0, 1.0));
        assert!(played_on(10.0, 19.0, 6.0, 1.5));
        assert!(!played_on(10.0, 40.0, 6.0, 1.0));
        assert!(!played_on(10.0, 5.0, 6.0, 1.0));
    }

    /// Ticks once a second from `start`: playback time `time(n)`, the
    /// filter's rate `fps(n)` and `dropped(n)` frames dropped so far, for
    /// the seconds `seconds`; the verdicts that are not waits.
    fn ticks(
        watch: &mut FilterWatch,
        window: Option<u64>,
        seconds: std::ops::Range<u64>,
        time: impl Fn(u64) -> f64,
        fps: impl Fn(u64) -> f64,
        dropped: impl Fn(u64) -> i64,
    ) -> Vec<(u64, Verdict)> {
        let start = Instant::now();
        seconds
            .filter_map(|n| {
                let tick = Tick {
                    now: start + Duration::from_secs(n),
                    playing: true,
                    time: time(n),
                    speed: 1.0,
                    source_fps: 24.0,
                    filter_fps: fps(n),
                    planned_fps: 60.0,
                    dropped: dropped(n),
                };
                let verdict = watch.tick(&tick, window.map(Duration::from_secs));
                (verdict != Verdict::Wait).then_some((n, verdict))
            })
            .collect()
    }

    #[test]
    fn the_filter_watch_leaves_out_lightens_and_forgives_seeks() {
        #[allow(clippy::cast_precision_loss)] // seconds of a test
        let steady = |n: u64| n as f64;
        // A filter that never raises the rate is left out after 6 s.
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(&mut watch, Some(6), 0..8, steady, |_| 24.0, |_| 0),
            [(6, Verdict::LeaveOut), (7, Verdict::LeaveOut)]
        );
        // One that raised it is not, when a loop starts mpv's estimate
        // again (the host, 2026-10-20: MVTools went at a clip's end).
        let mut watch = FilterWatch::default();
        #[allow(clippy::cast_precision_loss)] // seconds of a test
        let looping = |n: u64| (n % 10) as f64;
        let low_after_loop = |n: u64| if n % 10 < 2 { 24.0 } else { 60.0 };
        assert_eq!(
            ticks(&mut watch, Some(6), 0..30, looping, low_after_loop, |_| 0),
            []
        );
        // A seek during the first 6 s starts the wait again.
        let mut watch = FilterWatch::default();
        #[allow(clippy::cast_precision_loss)] // seconds of a test
        let seek_at_3 = |n: u64| if n < 3 { n as f64 } else { 100.0 + n as f64 };
        assert_eq!(
            ticks(&mut watch, Some(6), 0..10, seek_at_3, |_| 24.0, |_| 0),
            [(9, Verdict::LeaveOut)]
        );
        // 10 dropped frames a second at 60: lighter after 6 s and a window.
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(
                &mut watch,
                Some(6),
                0..13,
                steady,
                |_| 60.0,
                |n| 10 * i64::try_from(n).unwrap_or(0)
            ),
            [(12, Verdict::Lighter)]
        );
        // A slow machine plays less than real time and is still judged.
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(
                &mut watch,
                Some(6),
                0..13,
                |n| 0.6 * steady(n),
                |_| 60.0,
                |n| 10 * i64::try_from(n).unwrap_or(0)
            ),
            [(12, Verdict::Lighter)]
        );
        // A loop inside a window leaves it unjudged; the next one counts.
        let mut watch = FilterWatch::default();
        #[allow(clippy::cast_precision_loss)] // seconds of a test
        let loop_at_9 = |n: u64| if n < 9 { n as f64 } else { (n - 9) as f64 };
        assert_eq!(
            ticks(
                &mut watch,
                Some(6),
                0..22,
                loop_at_9,
                |_| 60.0,
                |n| 10 * i64::try_from(n).unwrap_or(0)
            ),
            [(21, Verdict::Lighter)]
        );
    }

    #[test]
    fn a_hopeless_engine_steps_down_at_once() {
        #[allow(clippy::cast_precision_loss)] // seconds of a test
        let steady = |n: u64| n as f64;
        let per_second = |frames: i64| move |n: u64| frames * i64::try_from(n).unwrap_or(0);
        // RIFE at 1080p on the host: 45 of 60 frames a second dropped.
        // With a minute's drop window it steps down 5 s after it proved
        // itself, not a minute later.
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(
                &mut watch,
                Some(60),
                0..12,
                steady,
                |_| 60.0,
                per_second(45)
            ),
            [(11, Verdict::Lighter)]
        );
        let judged = watch.judged.expect("judged");
        assert!(judged.at_once && judged.too_many);
        assert_eq!((judged.dropped, judged.seconds), (225, 5.0));
        // A third of the frames waits for the drop window.
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(
                &mut watch,
                Some(60),
                0..67,
                steady,
                |_| 60.0,
                per_second(20)
            ),
            [(66, Verdict::Lighter)]
        );
        assert!(!watch.judged.expect("judged").at_once);
        // "Never" never steps down, however many frames drop.
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(&mut watch, None, 0..70, steady, |_| 60.0, per_second(45)),
            []
        );
        // A seek inside the short window leaves it unjudged: the wait
        // starts again at the seek, and the next short window counts.
        let mut watch = FilterWatch::default();
        #[allow(clippy::cast_precision_loss)] // seconds of a test
        let seek_at_9 = |n: u64| if n < 9 { n as f64 } else { 100.0 + n as f64 };
        assert_eq!(
            ticks(
                &mut watch,
                Some(60),
                0..21,
                seek_at_9,
                |_| 60.0,
                per_second(45)
            ),
            [(20, Verdict::Lighter)]
        );
    }

    #[test]
    fn with_a_sign_the_original_lasts_until_playback_runs() {
        let sign = Path::new("/state/vapoursynth/rvp-smooth-7.go");
        let text = script(
            &work(Engine::MvTools, Preset::Medium, (24, 1), (60000, 1001)),
            &Files::default(),
            &Parts {
                original: 1,
                sign: Some(sign),
                ..Parts::default()
            },
        );
        // The original as without a sign, but no fixed count of it: it
        // lasts until RVP's file changed (or the wait is over) and a
        // second more: the 45 frames mpv had asked for ahead by then and
        // 14 of the engine's 59.
        assert!(text.contains("shown = core.std.AssumeFPS(core.std.FrameEval(clip, original)"));
        assert!(!text.contains("shown[:"), "{text}");
        assert!(text.contains(&format!("with open({}, 'rb') as file:", python_path(sign))));
        assert!(text.contains("if sign() != before or now - loaded > 5:"));
        assert!(text.contains("return made if since and n >= since[0] + 14 else shown"));
        assert!(text.contains("clip = core.std.FrameEval(clip, started)\n# mpv answers"));
        // With cuts looked for as well, each part keeps its own names.
        let cuts = script(
            &work(Engine::MvTools, Preset::Medium, (24, 1), (60000, 1001)),
            &Files::default(),
            &Parts {
                original: 1,
                scene: Some(0.1),
                sign: Some(sign),
                ..Parts::default()
            },
        );
        assert_eq!(cuts.matches("smooth = ").count(), 1, "{cuts}");
        assert_eq!(cuts.matches("made = ").count(), 1, "{cuts}");
        // With no original first nothing waits for a sign: the engine's
        // frames from the first one on (RIFE (TensorRT) by default).
        let at_once = script(
            &work(Engine::MvTools, Preset::Medium, (24, 1), (60000, 1001)),
            &Files::default(),
            &Parts {
                sign: Some(sign),
                ..Parts::default()
            },
        );
        assert!(!at_once.contains("sign()") && !at_once.contains("FrameEval"));
        if std::env::var_os("RVP_PRINT_SCRIPT").is_some() {
            println!("{text}");
        }
    }

    #[test]
    fn the_original_frames_come_first_after_each_start() {
        // A second at 60 frames a second of the 24000/1001 source: output
        // frame n shows source frame n * 1 * 24000 / (60 * 1001).
        let first = script(
            &work(Engine::MvTools, Preset::Medium, (24000, 1001), (60, 1)),
            &Files::default(),
            &Parts {
                original: 1,
                ..Parts::default()
            },
        );
        assert!(first.contains("src = clip\n"));
        assert!(
            first.contains("return src[min(n * 24000 // 60060, src.num_frames - 1)] * (n + 1)")
        );
        assert!(first.contains("fpsnum=60, fpsden=1)\nclip = shown[:60] + clip[60:]\n"));
        assert!(first.ends_with("core.clear_cache()\nclip.set_output()\n"));
        let at_once = script(
            &work(Engine::MvTools, Preset::Medium, (24000, 1001), (60, 1)),
            &Files::default(),
            &Parts::default(),
        );
        assert!(!at_once.contains("FrameEval"));
        // RIFE (TensorRT) starts with its own frames unless the page asks
        // for the original first.
        let mut settings = on(Engine::RifeTrt);
        assert_eq!(settings.original_for(Engine::RifeTrt), 0);
        assert_eq!(settings.original_for(Engine::MvTools), 1);
        settings.original_first_tensorrt = true;
        assert_eq!(settings.original_for(Engine::RifeTrt), 1);
        let tensorrt = |original| {
            script(
                &work(Engine::RifeTrt, Preset::Medium, (24000, 1001), (60, 1)),
                &Files {
                    tensorrt: Some((Path::new("/trt"), Path::new("/vs-mlrt"))),
                    ..Files::default()
                },
                &Parts {
                    original,
                    ..Parts::default()
                },
            )
        };
        assert!(tensorrt(0).contains("vsmlrt.RIFE(") && !tensorrt(0).contains("FrameEval"));
        assert!(tensorrt(1).contains("vsmlrt.RIFE(") && tensorrt(1).contains("FrameEval"));
        let mut settings = on(Engine::MvTools);
        settings.original_first = 90;
        let mut notes = Vec::new();
        settings.validate(&mut notes);
        assert_eq!((settings.original_first, notes.len()), (30, 1));
    }

    #[test]
    fn a_frame_dropped_each_second_is_told_once() {
        let start = Instant::now();
        let tick = |n: u32, time: f64, dropped: i64| Tick {
            now: start + Duration::from_secs(u64::from(n)),
            playing: true,
            time,
            speed: 1.0,
            source_fps: 23.976,
            filter_fps: 59.94,
            planned_fps: 59.94,
            dropped,
        };
        let run = |watch: &mut LagWatch, seconds: std::ops::Range<u32>, per_second: i64| {
            seconds
                .filter(|&n| watch.tick(&tick(n, f64::from(n), i64::from(n) * per_second)))
                .collect::<Vec<_>>()
        };
        // A frame each second: told after 10 s in a row, once for the file.
        let mut watch = LagWatch::default();
        assert_eq!(run(&mut watch, 0..300, 1), [10]);
        // Smooth playback, or a burst the steps judge, is not it.
        let mut watch = LagWatch::default();
        assert!(run(&mut watch, 0..60, 0).is_empty());
        assert!(run(&mut watch, 60..120, 20).is_empty());
        // A seek in between starts the count again: 7 steady seconds, a
        // jump, then 9 more are not 10 in a row; the 10th is.
        let mut watch = LagWatch::default();
        assert!(run(&mut watch, 0..8, 1).is_empty());
        let after_seek = |n: u32| tick(n, 300.0 + f64::from(n), i64::from(n));
        for n in 8..18 {
            assert!(!watch.tick(&after_seek(n)), "second {n}");
        }
        assert!(watch.tick(&after_seek(18)));
        // A pause between: not playing breaks the count too.
        let mut watch = LagWatch::default();
        assert!(run(&mut watch, 0..8, 1).is_empty());
        assert!(!watch.tick(&Tick {
            playing: false,
            ..tick(8, 8.0, 8)
        }));
        assert_eq!(watch.steady, 0);
        // A filter that does not keep up is the steps'.
        let mut watch = LagWatch::default();
        for n in 0..30 {
            assert!(!watch.tick(&Tick {
                filter_fps: 24.0,
                ..tick(n, f64::from(n), i64::from(n))
            }));
        }
    }

    #[test]
    fn a_longer_drop_window_forgives_a_moments_stutter() {
        #[allow(clippy::cast_precision_loss)] // seconds of a test
        let steady = |n: u64| n as f64;
        // 40 frames dropped in second 10 (two thirds of a second at 60):
        // over 5 % of a 6 s window, under 5 % of a 20 s one (60 frames).
        let burst = |n: u64| if n < 10 { 0 } else { 40 };
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(&mut watch, Some(6), 0..40, steady, |_| 60.0, burst),
            [(12, Verdict::Lighter)]
        );
        assert_eq!(watch.judged, None);
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(&mut watch, Some(20), 0..40, steady, |_| 60.0, burst),
            []
        );
        assert_eq!(watch.judged, None);
        // Steady drops of 10 a second still step down, after 6 s and 20.
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(
                &mut watch,
                Some(20),
                0..27,
                steady,
                |_| 60.0,
                |n| 10 * i64::try_from(n).unwrap_or(0)
            ),
            [(26, Verdict::Lighter)]
        );
        assert_eq!(
            watch.judged,
            Some(Judged {
                dropped: 200,
                frames: 1200.0,
                seconds: 20.0,
                too_many: true,
                at_once: false,
            })
        );
        // Never: the filter is still left out when it does not run.
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(
                &mut watch,
                None,
                0..40,
                steady,
                |_| 60.0,
                |n| 10 * i64::try_from(n).unwrap_or(0)
            ),
            []
        );
        let mut watch = FilterWatch::default();
        assert_eq!(
            ticks(&mut watch, None, 0..7, steady, |_| 24.0, |_| 0),
            [(6, Verdict::LeaveOut)]
        );
    }

    #[test]
    fn rife_through_tensorrt_runs_vs_mlrt_and_stands_in_while_not_ready() {
        let folder = Path::new(r"C:\Users\me\AppData\Local\RVP\tensorrt");
        let scripts = Path::new(r"C:\RVP\vapoursynth\vs-mlrt");
        let text = script(
            &work(
                Engine::RifeTrt,
                Preset::Medium,
                (24000, 1001),
                (60000, 1001),
            ),
            &Files {
                tensorrt: Some((folder, scripts)),
                ..Files::default()
            },
            &Parts::default(),
        );
        let vstrt = format!(
            "core.std.LoadPlugin({})",
            python_path(&folder.join(crate::tensorrt::VSTRT))
        );
        assert!(text.contains(&vstrt), "{text}");
        let path = format!("sys.path.insert(0, {})", python_path(scripts));
        assert!(text.contains(&path), "{text}");
        // 59.94 out of 23.976: vsmlrt.RIFE takes the ratio, 5/2.
        assert!(
            text.contains("multi=Fraction(60060000, 24024000)"),
            "{text}"
        );
        assert!(text.contains("num_streams=2"), "{text}");
        assert!(
            text.contains("rgb = core.resize.Bicubic(core.std.SetFieldBased(clip, 0), "),
            "{text}"
        );
        assert!(text.contains("max_shapes=(2560, 1440)"), "{text}");
        let engines = format!("engine_folder={}", python_path(&folder.join("engines")));
        assert!(text.contains(&engines), "{text}");
        assert!(text.ends_with("core.clear_cache()\nclip.set_output()\n"));
        assert!(
            filter_entry(
                &work(Engine::RifeTrt, Preset::Medium, (24000, 1001), (60, 1)),
                None,
                Path::new("/s.vpy")
            )
            .ends_with(":buffered-frames=1:concurrent-frames=45")
        );
        // Not ready (not installed, or its engine not built yet): RIFE on
        // ncnn stands in, else MVTools; ready, it runs; the budget's lighter
        // step gives way to MVTools, as RIFE's does.
        let settings = on(Engine::RifeTrt);
        let with = |rife, rife_trt| Facts {
            engines: Engines {
                mvtools: true,
                rife,
                fruc: false,
                rife_trt,
                ..Engines::default()
            },
            ..facts()
        };
        let engine_of = |plan: Plan| match plan {
            Plan::Filter { engine, .. } => Some(engine),
            _ => None,
        };
        assert_eq!(
            engine_of(plan(&settings, &with(true, false), Lightened::default())),
            Some(Engine::Rife)
        );
        assert_eq!(
            engine_of(plan(&settings, &with(false, false), Lightened::default())),
            Some(Engine::MvTools)
        );
        assert_eq!(
            engine_of(plan(&settings, &with(false, true), Lightened::default())),
            Some(Engine::RifeTrt)
        );
        let lighter = Lightened {
            lighter: true,
            ..Lightened::default()
        };
        assert_eq!(
            engine_of(plan(&settings, &with(false, true), lighter)),
            Some(Engine::MvTools)
        );
    }

    #[test]
    fn cuts_repeat_the_last_frame_of_a_scene() {
        assert_eq!(scene_threshold("off"), None);
        assert_eq!(scene_threshold("normal"), Some(0.1));
        assert_eq!(scene_threshold("high"), Some(0.05));
        let text = script(
            &work(
                Engine::MvTools,
                Preset::Medium,
                (24000, 1001),
                (60000, 1001),
            ),
            &Files::default(),
            &Parts {
                original: 1,
                scene: Some(0.1),
                ..Parts::default()
            },
        );
        // Each source frame against the next, in mean luma.
        assert!(text.contains("PlaneStats(src, src[1:] + src[-1], plane=0, prop='RvpScene')"));
        // Output frame n shows source frame n * 24000 / 60000 at a cut.
        assert!(text.contains(
            "return scene[min(n * 24024000 // 60060000, scene.num_frames - 1)] * (n + 1)"
        ));
        // A cut stands out from the three differences before it.
        assert!(text.contains("for back in range(1, 4)]"));
        assert!(text.contains("int(here > 0.1 and here > 1.3 * max(motion))"));
        assert!(text.contains("return cuts if f.props['RvpCut'] else smooth"));
        // Repeated frames take the rate's durations (mpv times frames by them).
        assert!(text.contains("prop_src=cuts), fpsnum=60000, fpsden=1001)\n"));
        // Before the original's first second, which shows the source anyway.
        let cuts = text.find("at_cut").unwrap_or(usize::MAX);
        assert!(cuts < text.find("def original").unwrap_or(0));
        let off = script(
            &work(
                Engine::MvTools,
                Preset::Medium,
                (24000, 1001),
                (60000, 1001),
            ),
            &Files::default(),
            &Parts {
                original: 1,
                ..Parts::default()
            },
        );
        assert!(!off.contains("RvpScene"));
        let mut settings = on(Engine::MvTools);
        assert_eq!(settings.scene_change, "normal");
        settings.scene_change = "always".to_owned();
        let mut notes = Vec::new();
        settings.validate(&mut notes);
        assert_eq!((settings.scene_change.as_str(), notes.len()), ("normal", 1));
    }

    #[test]
    fn scripts_clear_the_cache_and_make_the_rate() {
        let mvtools = script(
            &work(Engine::MvTools, Preset::Quality, (24000, 1001), (60, 1)),
            &Files::default(),
            &Parts::default(),
        );
        assert!(mvtools.contains("AssumeFPS(video_in, fpsnum=24000, fpsden=1001)"));
        assert!(!mvtools.contains("LoadPlugin"));
        assert!(mvtools.contains("blksize=16, overlap=8, search=3"));
        assert!(mvtools.contains("core.mv.Recalculate(sup, bv"));
        assert!(mvtools.contains("FlowFPS(clip, sup, bv, fv, num=60, den=1"));
        assert!(mvtools.ends_with("core.clear_cache()\nclip.set_output()\n"));
        let fast = script(
            &work(Engine::MvTools, Preset::Fast, (25, 1), (50, 1)),
            &Files {
                mvtools: Some(Path::new(
                    "/opt/rvp/bin/vapoursynth/vs-plugins/libmvtools.so",
                )),
                ..Files::default()
            },
            &Parts::default(),
        );
        assert!(fast.contains("BlockFPS(clip, sup, bv, fv, num=50, den=1, mode=3"));
        assert!(fast.contains(
            "if not hasattr(core, 'mv'):\n    core.std.LoadPlugin('/opt/rvp/bin/vapoursynth/vs-plugins/libmvtools.so')\n"
        ));
        let plugin = Path::new(r"C:\RVP\vapoursynth\rife\librife_windows_x86-64.dll");
        let model = Path::new(r"C:\RVP\vapoursynth\rife\models\it's");
        let rife = script(
            &work(Engine::Rife, Preset::Quality, (24000, 1001), (60000, 1001)),
            &Files {
                rife: Some((plugin, model)),
                ..Files::default()
            },
            &Parts::default(),
        );
        assert!(rife.contains(
            r"core.std.LoadPlugin('C:\\RVP\\vapoursynth\\rife\\librife_windows_x86-64.dll')"
        ));
        assert!(rife.contains(r"model_path='C:\\RVP\\vapoursynth\\rife\\models\\it\'s'"));
        assert!(rife.contains("fps_num=60000, fps_den=1001, gpu_thread=4"));
        assert!(rife.contains("format=clip.format.id"));
        assert!(rife.contains("rgb = core.resize.Bicubic(core.std.SetFieldBased(clip, 0), "));
        assert!(rife.contains("core.clear_cache()"));
        assert_eq!(
            filter_entry(
                &work(Engine::MvTools, Preset::Medium, (24000, 1001), (60, 1)),
                None,
                Path::new(r"C:\s\a.vpy")
            ),
            "@rvpsmooth:vapoursynth=file=%10%C:/s/a.vpy:buffered-frames=1:concurrent-frames=45"
        );
        assert_eq!(
            filter_entry(
                &work(Engine::FrucVulkan, Preset::Quality, (24000, 1001), (60, 1)),
                None,
                Path::new("unused")
            ),
            "@rvpsmoothnv12:format=fmt=nv12,@rvpsmoothvk:format=fmt=vulkan,\
             @rvpsmooth:lavfi=[fruc_vulkan=fps=60/1:perf=slow]:hwdec_interop=vulkan"
        );
    }

    /// Optical Flow's filter runs only on the Vulkan device of mpv's
    /// output: a renderer changed in the settings runs from the next start
    /// on, and until then the plan goes by the one that runs.
    #[test]
    fn optical_flow_needs_the_running_renderer_to_be_vulkan() {
        use crate::render::Renderer;
        let dir = std::env::temp_dir().join(format!("rvp-smoothing-fruc-{}", std::process::id()));
        let mut app = App::new(crate::Settings::default(), &dir).expect("app");
        let _ = std::fs::remove_dir_all(&dir);
        // This libmpv has the filter.
        app.smoothing.fruc = true;
        for (chosen, running, runs) in [
            (Renderer::Vulkan, Renderer::Direct3d11, false),
            (Renderer::Vulkan, Renderer::OpenGl, false),
            (Renderer::Vulkan, Renderer::Vulkan, true),
            (Renderer::Direct3d11, Renderer::Vulkan, true),
            (Renderer::Direct3d11, Renderer::OpenGl, false),
        ] {
            app.settings.render.renderer = chosen;
            app.set_running_renderer(running);
            assert_eq!(
                app.smoothing_facts().engines.fruc,
                runs,
                "chosen {chosen:?}, running {running:?}"
            );
        }
    }

    #[test]
    fn settings_are_checked() {
        let mut settings = SmoothingSettings {
            target: "fast".to_owned(),
            max_height: 100,
            ..SmoothingSettings::default()
        };
        let mut notes = Vec::new();
        settings.validate(&mut notes);
        assert_eq!(settings.target, "display");
        assert_eq!(settings.max_height, 240);
        assert_eq!(notes.len(), 2);
        let json = serde_json::to_value(SmoothingSettings::default()).expect("json");
        assert_eq!(json["engine"], "automatic");
        assert_eq!(json["preset"], "medium");
        assert_eq!(json["max-height"], 2160);
        assert_eq!(json["profile"], "automatic");
        let parsed: SmoothingSettings =
            serde_json::from_str(r#"{"enabled": true, "engine": "fruc-vulkan"}"#).expect("parse");
        assert_eq!(parsed.engine, Engine::FrucVulkan);
        assert!(parsed.enabled);
    }

    /// The 1080 lines RVP before D28 wrote into every settings file become
    /// today's limit; any other value, and a 1080 chosen since, stay. The
    /// switch before the profiles becomes one of them.
    #[test]
    fn the_old_limit_of_a_settings_file_is_raised() {
        let read = |text: &str| {
            let file: crate::settings::Settings =
                serde_json::from_str(&format!(r#"{{"smoothing": {text}}}"#)).expect("parse");
            (file.smoothing.max_height, file.smoothing.profile)
        };
        let automatic = Profile::Automatic;
        assert_eq!(
            read(r#"{"enabled": true, "max-height": 1080}"#),
            (2160, automatic)
        );
        assert_eq!(read("{}"), (2160, automatic));
        for kept in [720, 1440, 2160, 4320] {
            assert_eq!(
                read(&format!(r#"{{"max-height": {kept}}}"#)),
                (kept, automatic)
            );
        }
        for (switch, profile) in [("false", Profile::FullSize), ("true", automatic)] {
            let old = format!(r#"{{"max-height": 1080, "fit-screen": {switch}}}"#);
            assert_eq!(read(&old), (1080, profile));
        }
        for profile in Profile::ALL {
            let name = profile.name();
            let chosen = format!(r#"{{"max-height": 1080, "profile": "{name}"}}"#);
            assert_eq!(read(&chosen), (1080, profile));
            // A file both wrote: the profile is the newer.
            let both = format!(r#"{{"profile": "{name}", "fit-screen": false}}"#);
            assert_eq!(read(&both), (2160, profile));
        }
        let wrong = serde_json::from_str::<crate::settings::Settings>(
            r#"{"smoothing": {"max-height": "high"}}"#,
        );
        assert!(wrong.is_err());
    }

    /// RVP before the half-size search reads the file too, and would put it
    /// aside whole for an engine it does not know.
    #[test]
    fn a_settings_file_names_engines_older_versions_know() {
        for engine in Engine::ALL {
            let settings = SmoothingSettings {
                engine,
                ..SmoothingSettings::default()
            };
            let mut file = serde_json::to_value(&settings).expect("json");
            to_file(&mut file);
            let name = file["engine"].as_str().expect("name").to_owned();
            assert!(
                ["blend", "mvtools", "rife", "rife-trt", "fruc-vulkan"].contains(&name.as_str()),
                "{name}"
            );
            // Written again without having run, as an inactive preset is.
            to_file(&mut file);
            let back: SmoothingSettings = from_file(file).expect("read");
            assert_eq!(back, settings);
        }
        // That RVP ran every engine up to its limit: it reads 1080 for a
        // higher one, and a limit chosen there is what counts here.
        for limit in [720, 1080, 1440, 2160] {
            let settings = SmoothingSettings {
                max_height: limit,
                ..SmoothingSettings::default()
            };
            let mut file = serde_json::to_value(&settings).expect("json");
            for _ in 0..2 {
                to_file(&mut file);
                assert_eq!(file["max-height"], limit.min(1080));
            }
            let chosen = {
                let mut file = file.clone();
                file["max-height"] = 480.into();
                from_file(file).expect("read")
            };
            assert_eq!(chosen.max_height, 480);
            let back: SmoothingSettings = from_file(file).expect("read");
            assert_eq!(back, settings);
        }
        // Without the choice's key an older RVP runs MVTools; an engine
        // chosen there is what counts here, whatever the key says.
        let mut file = serde_json::to_value(on(Engine::Automatic)).expect("json");
        to_file(&mut file);
        assert_eq!(file["engine"], "mvtools");
        file["engine"] = "rife".into();
        let back: SmoothingSettings = from_file(file).expect("read");
        assert_eq!(back.engine, Engine::Rife);
        // Names of a later RVP cost the setting, not the file.
        let mut later = serde_json::json!({
            "enabled": true, "engine": "rife-9", "preset": "fast", "profile": "tiny"
        });
        let mut notes = Vec::new();
        drop_unknown_names(&mut later, &mut notes);
        assert_eq!(notes.len(), 2, "{notes:?}");
        let read: SmoothingSettings = from_file(later).expect("read");
        assert_eq!(
            read,
            SmoothingSettings {
                enabled: true,
                preset: Preset::Fast,
                ..SmoothingSettings::default()
            }
        );
    }

    /// A finished calibration of `engines` by which the first preset `best`
    /// gives at a height is the best that keeps 60 frames a second.
    fn measured(
        engines: &[Engine],
        best: impl Fn(Engine, u32) -> Option<Preset>,
    ) -> crate::calibration::Calibration {
        let mut points = Vec::new();
        while let Some((engine, preset, (width, height))) =
            crate::calibration::next(&points, engines, &[])
        {
            let keeps = best(engine, height).is_some_and(|best| preset <= best);
            points.push(crate::calibration::Point {
                engine,
                preset,
                width,
                height,
                fps: if keeps { 140.0 } else { 40.0 },
            });
        }
        crate::calibration::Calibration {
            version: crate::calibration::VERSION,
            points,
            ..crate::calibration::Calibration::default()
        }
    }

    /// A 2160p film on a screen of its size, with every engine there and
    /// the sizes the automatic profile goes down to.
    fn on_a_4k_screen(calibration: &crate::calibration::Calibration) -> Facts {
        let fitting = |width, height| Some(calibration.fitting(width, height, 60.0));
        let smaller = |(width, height)| {
            Some(Smaller {
                fit: Fit {
                    width,
                    height,
                    screen: (width, height),
                },
                fitting: fitting(width, height),
            })
        };
        Facts {
            width: 3840,
            height: 2160,
            engines: Engines {
                mvtools: true,
                rife: true,
                rife_half: true,
                rife_trt: true,
                rife_trt_half: true,
                fruc: true,
            },
            fitting: fitting(3840, 2160),
            smaller: Profile::SMALLER.map(smaller),
            ..facts()
        }
    }

    /// The plans of one, two, ... steps of dropped frames, as engine,
    /// preset and height, up to Blend.
    fn steps(settings: &SmoothingSettings, facts: &Facts) -> Vec<(Engine, Preset, u32)> {
        (0..20)
            .map_while(|dropped| {
                let lightened = Lightened {
                    dropped,
                    ..Lightened::default()
                };
                match plan(settings, facts, lightened) {
                    Plan::Filter {
                        engine,
                        preset,
                        picture,
                        ..
                    } => Some((engine, preset, picture.height)),
                    _ => None,
                }
            })
            .collect()
    }

    #[test]
    fn the_automatic_profile_goes_down_to_what_the_engine_keeps() {
        use Engine::{MvTools, RifeTrt, RifeTrtHalf};
        use Preset::{Fast, Medium, Quality};
        let calibration = measured(&[MvTools, RifeTrt, RifeTrtHalf], |engine, height| {
            match (engine, height) {
                (RifeTrt | MvTools, ..=1080) | (RifeTrtHalf, ..=1440) => Some(Quality),
                (MvTools, 1440) => Some(Medium),
                _ => None,
            }
        });
        let film = on_a_4k_screen(&calibration);
        let medium = |engine| on(engine);
        // MVTools: too slow at 2160p, so 1440p and then 1080p, where only
        // its Fast is less work than what ran before.
        assert_eq!(
            steps(&medium(MvTools), &film),
            [
                (MvTools, Medium, 1440),
                (MvTools, Fast, 1440),
                (MvTools, Fast, 1080)
            ]
        );
        // RIFE: the half-size search at the larger picture before the whole
        // one at the smaller, then MVTools.
        let rife = [
            (RifeTrtHalf, Medium, 1440),
            (RifeTrtHalf, Fast, 1440),
            (RifeTrtHalf, Medium, 1080),
            (RifeTrtHalf, Fast, 1080),
            (MvTools, Medium, 1440),
            (MvTools, Fast, 1440),
            (MvTools, Fast, 1080),
        ];
        assert_eq!(steps(&medium(RifeTrt), &film), rife);
        assert_eq!(steps(&medium(RifeTrtHalf), &film), rife);
        // Frames dropped by the second take the whole engine out at that
        // size, not its presets one after another.
        assert_eq!(steps_past(&medium(RifeTrt), &film, Lightened::default()), 2);
        // The window says why.
        let settings = medium(RifeTrt);
        let first = plan(&settings, &film, Lightened::default());
        assert_eq!(
            instead(&settings, &film, &first).as_deref(),
            Some("RIFE (TensorRT) takes pictures up to 2560x1440")
        );
        // Another profile keeps its size: MVTools, or Blend, takes over.
        let screen = Facts {
            smaller: [None; 2],
            ..film
        };
        assert_eq!(steps(&medium(RifeTrt), &screen), []);
        // Above the page's height, or not calibrated, nothing is made
        // smaller for the engine's sake.
        let limited = SmoothingSettings {
            max_height: 1080,
            ..medium(MvTools)
        };
        assert_eq!(steps(&limited, &film), []);
        let uncalibrated = Facts {
            fitting: None,
            smaller: film.smaller.map(|size| {
                size.map(|size| Smaller {
                    fitting: None,
                    ..size
                })
            }),
            ..film
        };
        assert_eq!(
            plan(&medium(MvTools), &uncalibrated, Lightened::default()),
            Plan::Blend("not calibrated yet")
        );
    }

    /// The automatic choice: RIFE's whole search at the largest size the
    /// calibration found it fast enough for, TensorRT's first, else MVTools,
    /// else Blend; and why.
    #[test]
    fn the_automatic_engine_is_the_best_that_keeps_the_rate() {
        use Engine::{Automatic, MvTools, Rife, RifeHalf, RifeTrt, RifeTrtHalf};
        use Preset::{Fast, Medium, Quality};
        let settings = on(Automatic);
        let first = |facts: &Facts| steps(&settings, facts).first().copied();
        let why = |facts: &Facts, dropped| {
            let lightened = Lightened {
                dropped,
                ..Lightened::default()
            };
            instead(&settings, facts, &plan(&settings, facts, lightened)).expect("a reason")
        };
        // A computer whose card runs TensorRT's whole search up to 1080p
        // and its half-size one up to 1440p; RIFE on ncnn up to 720p.
        let fast = measured(
            &[MvTools, Rife, RifeHalf, RifeTrt, RifeTrtHalf],
            |engine, height| match (engine, height) {
                (Rife | RifeHalf, ..=720)
                | (RifeTrt, ..=1080)
                | (RifeTrtHalf | MvTools, ..=1440) => Some(Quality),
                _ => None,
            },
        );
        let engines = Engines {
            rife_half: true,
            rife_trt: true,
            rife_trt_half: true,
            ..facts().engines
        };
        let here = |width, height| Facts {
            width,
            height,
            fitting: Some(fast.fitting(width, height, 60.0)),
            engines,
            ..facts()
        };
        assert_eq!(first(&here(1280, 720)), Some((RifeTrt, Medium, 720)));
        assert_eq!(first(&here(1920, 1080)), Some((RifeTrt, Medium, 1080)));
        assert!(why(&here(1920, 1080), 0).ends_with("it keeps the rate here"));
        // A screen of 1440 lines: the whole search at 1080p before the
        // half-size one, then MVTools, whose Medium is no better than Fast
        // there. The page's preset has no say.
        let film = Facts {
            smaller: [None, on_a_4k_screen(&fast).smaller[1]],
            ..here(2560, 1440)
        };
        let ladder = [
            (RifeTrt, Medium, 1080),
            (MvTools, Quality, 1440),
            (MvTools, Fast, 1440),
            (MvTools, Fast, 1080),
        ];
        assert_eq!(steps(&settings, &film), ladder);
        for preset in Preset::ALL {
            let settings = SmoothingSettings {
                preset,
                ..settings.clone()
            };
            assert_eq!(steps(&settings, &film), ladder);
        }
        assert!(why(&film, 0).ends_with("at 2560x1440 it does not keep the rate here"));
        assert!(why(&film, 1).starts_with("RIFE would come closer"));
        // Dropped frames where it does keep the rate by the calibration.
        assert!(why(&here(1920, 1080), 1).contains("at 1920x1080 it dropped frames"));
        // Without a smaller size: the half-size search, which up to 1080p
        // is no better than MVTools.
        assert_eq!(
            steps(&settings, &here(2560, 1440)),
            [
                (RifeTrtHalf, Medium, 1440),
                (MvTools, Quality, 1440),
                (MvTools, Fast, 1440)
            ]
        );
        // Without TensorRT, RIFE is too slow for 1080p.
        let plain = Facts {
            engines: facts().engines,
            ..here(1920, 1080)
        };
        assert_eq!(
            steps(&settings, &plain),
            [(MvTools, Medium, 1080), (MvTools, Fast, 1080)]
        );
        // On a 2160p screen the next larger size is the reason.
        let screen = Facts {
            engines,
            ..on_a_4k_screen(&fast)
        };
        assert_eq!(first(&screen), Some((RifeTrt, Medium, 1080)));
        assert!(why(&screen, 0).ends_with("at 2560x1440 it does not keep the rate here"));
        // Pictures higher than the page allows get no smaller one instead.
        let limited = SmoothingSettings {
            max_height: 1080,
            ..settings.clone()
        };
        assert_eq!(steps(&limited, &film), []);
        // Not measured: no guess with RIFE.
        let new = Facts {
            fitting: None,
            ..here(1920, 1080)
        };
        assert_eq!(first(&new), Some((MvTools, Medium, 1080)));
        assert!(why(&new, 0).ends_with("it cannot run: not calibrated yet"));
        let bare = Facts {
            engines: Engines::default(),
            ..new
        };
        assert!(matches!(
            plan(&settings, &bare, Lightened::default()),
            Plan::Blend(_)
        ));
    }

    /// The automatic choice where RIFE's whole search on TensorRT is not all
    /// there is, or not enough.
    #[test]
    fn the_automatic_engine_finds_what_stands_in_for_the_best() {
        use Engine::{Automatic, MvTools, Rife, RifeHalf, RifeTrt, RifeTrtHalf};
        use Preset::{Fast, Medium, Quality};
        let settings = on(Automatic);
        let every = Engines {
            rife_half: true,
            rife_trt: true,
            rife_trt_half: true,
            ..facts().engines
        };
        // What runs, and why, at the sizes the profile gives a screen of
        // 1080, 1440 or 2160 lines.
        let runs = |best: &dyn Fn(Engine, u32) -> Option<Preset>, engines: Engines, lines: u32| {
            let measured = measured(&[MvTools, Rife, RifeHalf, RifeTrt, RifeTrtHalf], best);
            let screen = on_a_4k_screen(&measured);
            let smaller = match lines {
                1080 => [None; 2],
                1440 => [None, screen.smaller[1]],
                _ => screen.smaller,
            };
            let width = lines * 16 / 9;
            let facts = Facts {
                width,
                height: lines,
                fitting: Some(measured.fitting(width, lines, 60.0)),
                smaller,
                engines,
                ..facts()
            };
            let why = instead(
                &settings,
                &facts,
                &plan(&settings, &facts, Lightened::default()),
            );
            (steps(&settings, &facts).first().copied(), why)
        };
        // TensorRT's whole search did not run here, its half-size one does:
        // RIFE on ncnn.
        let best = |engine, height| match (engine, height) {
            (Rife | MvTools, ..=1080) | (RifeTrtHalf, ..=1440) => Some(Quality),
            _ => None,
        };
        let without_whole = Engines {
            rife_trt: false,
            ..every
        };
        for lines in [1080, 1440, 2160] {
            let (first, _) = runs(&best, without_whole, lines);
            assert_eq!(first, Some((Rife, Medium, 1080)), "{lines}");
        }
        // Only the half-size search keeps 1440p: before MVTools there, also
        // on a larger screen.
        let best = |engine, height| match (engine, height) {
            (RifeHalf | MvTools, ..=1440) => Some(Quality),
            _ => None,
        };
        for lines in [1440, 2160] {
            let (first, why) = runs(&best, every, lines);
            assert_eq!(first, Some((RifeHalf, Medium, 1440)), "{lines}");
            let why = why.expect("a reason");
            assert!(
                why.ends_with("with the whole search at 1920x1080 it does not keep the rate here"),
                "{why}"
            );
        }
        // At 1080p it stands in for MVTools Fast and for Blend, not for
        // Medium.
        for (mvtools, first) in [
            (None, (RifeHalf, Medium, 1080)),
            (Some(Fast), (RifeHalf, Medium, 1080)),
            (Some(Medium), (MvTools, Medium, 1080)),
        ] {
            let best = |engine, height| match (engine, height) {
                (RifeHalf, ..=1080) => Some(Quality),
                (MvTools, ..=1080) => mvtools,
                _ => None,
            };
            for lines in [1080, 1440, 2160] {
                assert_eq!(runs(&best, every, lines).0, Some(first), "{lines}");
            }
        }
    }

    /// The reason names the next larger picture there is, and what keeps
    /// RIFE from it: the rate, dropped frames or TensorRT's largest one.
    #[test]
    fn the_automatic_engines_reason_is_about_the_next_larger_picture() {
        use Engine::{Automatic, MvTools, RifeTrt};
        let settings = on(Automatic);
        let measured = measured(&[MvTools, RifeTrt], |_, height| {
            (height <= 1440).then_some(Preset::Quality)
        });
        let engines = Engines {
            rife: false,
            rife_trt: true,
            ..facts().engines
        };
        let why = |facts: &Facts, dropped| {
            let lightened = Lightened {
                dropped,
                ..Lightened::default()
            };
            let plan = plan(&settings, facts, lightened);
            instead(&settings, facts, &plan).expect("a reason")
        };
        let screen = Facts {
            engines,
            ..on_a_4k_screen(&measured)
        };
        let best = "RIFE's new frames come closest to real ones";
        assert_eq!(
            why(&screen, 0),
            format!("{best}; TensorRT takes pictures up to 2560x1440")
        );
        let film = Facts {
            width: 2560,
            height: 1440,
            fitting: Some(measured.fitting(2560, 1440, 60.0)),
            smaller: [None, screen.smaller[1]],
            ..screen
        };
        assert_eq!(why(&film, 0), format!("{best}, and it keeps the rate here"));
        assert_eq!(
            why(&film, 1),
            format!("{best}; at 2560x1440 it dropped frames or gave way to the power budget")
        );
    }

    /// TensorRT's engines take no more than 1440 lines: an upright video
    /// gets RIFE on ncnn where that is fast enough.
    #[test]
    fn upright_videos_get_the_automatic_engine_too() {
        use Engine::{MvTools, Rife, RifeTrt};
        let measured = measured(&[MvTools, Rife, RifeTrt], |_, height| {
            (height <= 1080).then_some(Preset::Quality)
        });
        let upright = Facts {
            width: 1080,
            height: 1920,
            fitting: Some(measured.fitting(1080, 1920, 60.0)),
            engines: Engines {
                rife_trt: true,
                ..facts().engines
            },
            ..facts()
        };
        assert_eq!(
            steps(&on(Engine::Automatic), &upright).first(),
            Some(&(Rife, Preset::Medium, 1920))
        );
    }

    /// The automatic choice takes the threads RIFE needs: more of them where
    /// Medium's do not keep the rate, and Fast's one where more run out of
    /// the card's memory.
    #[test]
    fn the_automatic_engine_takes_the_threads_rife_needs() {
        use Engine::{Automatic, MvTools, Rife};
        for only in [Preset::Fast, Preset::Quality] {
            let mut points = Vec::new();
            while let Some((engine, preset, (width, height))) =
                crate::calibration::next(&points, &[MvTools, Rife], &[])
            {
                let keeps = engine == MvTools || (preset == only && height <= 480);
                points.push(crate::calibration::Point {
                    engine,
                    preset,
                    width,
                    height,
                    fps: if keeps { 140.0 } else { 40.0 },
                });
            }
            let calibration = crate::calibration::Calibration {
                version: crate::calibration::VERSION,
                points,
                ..crate::calibration::Calibration::default()
            };
            let small = Facts {
                width: 854,
                height: 480,
                fitting: Some(calibration.fitting(854, 480, 60.0)),
                ..facts()
            };
            assert_eq!(
                steps(&on(Automatic), &small).first(),
                Some(&(Rife, only, 480))
            );
        }
    }

    #[test]
    fn small_pictures_get_rifes_whole_search() {
        use Engine::{MvTools, Rife, RifeHalf, RifeTrtHalf};
        let settings = on(RifeHalf);
        let of = |width, height, engines| Facts {
            width,
            height,
            engines,
            ..facts()
        };
        let all = Engines {
            mvtools: true,
            rife: true,
            rife_half: true,
            ..Engines::default()
        };
        let first = |settings: &SmoothingSettings, facts: &Facts| {
            steps(settings, facts).first().map(|(engine, ..)| *engine)
        };
        assert_eq!(first(&settings, &of(1920, 1080, all)), Some(RifeHalf));
        let small = of(1280, 720, all);
        assert_eq!(first(&settings, &small), Some(Rife));
        assert_eq!(
            instead(
                &settings,
                &small,
                &plan(&settings, &small, Lightened::default())
            )
            .as_deref(),
            Some("pictures up to 720p get the whole search")
        );
        // The whole search chosen: the half-size one is the step below it.
        let engines: Vec<Engine> = steps(&on(Rife), &of(1920, 1080, all))
            .into_iter()
            .map(|(engine, ..)| engine)
            .collect();
        assert_eq!(engines, [Rife, Rife, RifeHalf, RifeHalf, MvTools, MvTools]);
        // TensorRT's not ready: the same search on ncnn stands in, and what
        // is missing goes unsaid nowhere.
        let settings = on(RifeTrtHalf);
        let facts = of(1920, 1080, all);
        assert_eq!(first(&settings, &facts), Some(RifeHalf));
        assert_eq!(
            instead(
                &settings,
                &facts,
                &plan(&settings, &facts, Lightened::default())
            )
            .as_deref(),
            Some("RIFE (TensorRT, half-size search): TensorRT's engine is not ready here")
        );
        // No model could be made: the whole search.
        let whole = Engines {
            rife_half: false,
            ..all
        };
        assert_eq!(first(&on(RifeHalf), &of(1920, 1080, whole)), Some(Rife));
    }

    #[test]
    fn the_half_size_search_has_its_own_model_and_module() {
        let plugin = Path::new("/rvp/rife/librife.so");
        let model = Path::new("/rvp/rife/models/rife-v4.6_ensembleFalse");
        let half = Path::new("/state/vapoursynth/rife-half/rife-v4.6_ensembleFalse");
        let folder = Path::new("/state/tensorrt");
        let models = folder.join(crate::rife_half::TRT_MODELS);
        let files = Files {
            rife: Some((plugin, model)),
            rife_half: Some(half),
            tensorrt: Some((folder, Path::new("/rvp/vs-mlrt"))),
            tensorrt_half: Some(&models),
            ..Files::default()
        };
        let text = |engine| {
            script(
                &work(engine, Preset::Medium, (24000, 1001), (60, 1)),
                &files,
                &Parts::default(),
            )
        };
        let whole = text(Engine::Rife);
        assert!(whole.contains(&format!("model_path={}", python_path(model))));
        assert!(!whole.contains("AddBorders"));
        let ncnn = text(Engine::RifeHalf);
        assert!(ncnn.contains(&format!("model_path={}", python_path(half))));
        assert!(ncnn.contains("more = (-clip.width % 64, -clip.height % 64)"));
        assert!(ncnn.contains("core.std.Crop(rgb, right=more[0], bottom=more[1])"));
        let trt = text(Engine::RifeTrt);
        assert!(trt.contains("import vsmlrt\n") && !trt.contains("models_path"));
        assert!(trt.contains("// 32 * 32") && trt.contains("max_shapes=(2560, 1440)"));
        // Python's modules are the process's: the module that has the other
        // models folder is not the one the whole search imports.
        let trt = text(Engine::RifeTrtHalf);
        assert!(!trt.contains("import vsmlrt\n"));
        assert!(trt.contains("sys.modules['rvp_vsmlrt_half'] = vsmlrt"));
        assert!(trt.contains(&format!("vsmlrt.models_path = {}", python_path(&models))));
        assert!(trt.contains("// 64 * 64") && trt.contains("max_shapes=(2560, 1472)"));
    }
}
