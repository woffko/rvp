//! M18: RVP's own motion smoothing for users without SVP (D16, D18).
//!
//! * Modes: off (the default), Blend (mpv's interpolation: neighbouring
//!   frames blended at the display's rate, no motion estimation) and three
//!   motion-compensated engines: MVTools (CPU) and RIFE (GPU, Vulkan) in
//!   VapourSynth, and `fruc_vulkan` (NVIDIA's optical flow, RTX 30 and later)
//!   in FFmpeg. Turned on, smoothing is MVTools medium at the display's
//!   rate (owner, 2026-10-19), above 1080p ([`large`]) only once the
//!   calibration has shown that an engine keeps the rate there, and Blend
//!   until then (D28). `docs/spikes/m18-smoothing.md` has the study.
//! * A picture larger than the screen is made as large as the screen
//!   before MVTools or RIFE get it (`crate::shape`, `fit-screen`), and the
//!   plan, the calibration's answer and `max-height` go by the size they
//!   get ([`Picture`]). Not for `fruc_vulkan`, whose frames are on the
//!   card, nor for Blend, which mpv does as it draws.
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
//!   owner, 2026-10-20 and 2026-11-06): a lighter preset, then RIFE or
//!   `fruc_vulkan` give way to MVTools, then Blend; RIFE over half gives
//!   way at once (its presets change only its GPU threads). On the host (an RTX
//!   30-series card at its test power limit) RIFE and `fruc_vulkan` medium reach 720p
//!   at 60 fps but not 1080p (RIFE quality at 1080p: 40 to 50 of 60 frames
//!   a second dropped, the card at 99 %), and a minute's drop window held
//!   such a step for a minute before the step at once came in.
//! * A filter that keeps up while the output drops a frame in each second
//!   for 10 s (the state other programs' load left behind until the next
//!   seek, the owner's log of 2026-11-11) gets a seek to where playback is,
//!   at most once a minute, and none again in a file where the drops came
//!   back within that minute (`LagWatch`).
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

use rvp_engine::{DemuxVideo, Engine as Mpv, PropertyId};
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
    #[serde(rename = "blend")]
    Blend,
    #[default]
    #[serde(rename = "mvtools")]
    MvTools,
    #[serde(rename = "rife")]
    Rife,
    /// RIFE through NVIDIA's TensorRT (`crate::tensorrt`).
    #[serde(rename = "rife-trt")]
    RifeTrt,
    #[serde(rename = "fruc-vulkan")]
    FrucVulkan,
}

impl Engine {
    pub const ALL: [Self; 5] = [
        Self::Blend,
        Self::MvTools,
        Self::Rife,
        Self::RifeTrt,
        Self::FrucVulkan,
    ];

    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Blend => "Blend",
            Self::MvTools => "MVTools",
            Self::Rife => "RIFE",
            Self::RifeTrt => "RIFE (TensorRT)",
            Self::FrucVulkan => "NVIDIA Optical Flow (fruc_vulkan)",
        }
    }

    /// The settings name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Blend => "blend",
            Self::MvTools => "mvtools",
            Self::Rife => "rife",
            Self::RifeTrt => "rife-trt",
            Self::FrucVulkan => "fruc-vulkan",
        }
    }

    /// RIFE on ncnn or on TensorRT: presets that change only how much of
    /// the GPU runs at once, and a lighter step gives way to MVTools.
    #[must_use]
    pub fn is_rife(self) -> bool {
        matches!(self, Self::Rife | Self::RifeTrt)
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
    /// A picture larger than the screen is made smaller before MVTools or
    /// RIFE works on it (`crate::shape`).
    pub fit_screen: bool,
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

/// Gives `smoothing`, as a settings file holds it, today's limit for the
/// one RVP before D28 wrote there by itself (the owner, 2026-12-31).
/// `fit-screen` came with D28 and tells such a file: beside it a 1080 is
/// the user's own choice and stays.
pub(crate) fn raise_old_limit(smoothing: &mut Value) {
    if let Some(values) = smoothing.as_object_mut()
        && !values.contains_key("fit-screen")
        && values.get("max-height").and_then(Value::as_u64) == Some(OLD_MAX_HEIGHT)
    {
        let new = SmoothingSettings::default();
        values.insert("max-height".to_owned(), new.max_height.into());
        values.insert("fit-screen".to_owned(), new.fit_screen.into());
    }
}

/// The smoothing settings out of a settings file ([`raise_old_limit`]).
pub(crate) fn from_file<'de, D: serde::Deserializer<'de>>(
    file: D,
) -> Result<SmoothingSettings, D::Error> {
    let mut smoothing = Value::deserialize(file)?;
    raise_old_limit(&mut smoothing);
    serde_json::from_value(smoothing).map_err(serde::de::Error::custom)
}

impl SmoothingSettings {
    /// The seconds of the original first for `engine` (the scripts'
    /// `original`).
    #[must_use]
    pub fn original_for(&self, engine: Engine) -> u32 {
        if engine == Engine::RifeTrt && !self.original_first_tensorrt {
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
            engine: Engine::MvTools,
            preset: Preset::Medium,
            target: "display".to_owned(),
            max_height: 2160,
            fit_screen: true,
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
pub(crate) const PLANNED_BY: [PropertyId; 8] = [
    PropertyId::VideoWidth,
    PropertyId::VideoHeight,
    PropertyId::VideoPixel,
    PropertyId::VideoRotation,
    PropertyId::VideoCropWidth,
    PropertyId::VideoCropHeight,
    PropertyId::ContainerFps,
    PropertyId::VideoFilters,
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
    /// What it is made for a smaller screen (`crate::shape`).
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
}

impl Facts {
    /// The picture `engine` works on. `fruc_vulkan` works on the graphics
    /// card on frames in its own memory and gets them as they are.
    fn picture(&self, engine: Engine) -> Picture {
        match self.fit {
            Some(fit) if engine != Engine::FrucVulkan => Picture {
                width: fit.width,
                height: fit.height,
                resized: true,
                fit: Some(fit),
            },
            _ => Picture {
                width: self.width,
                height: self.height,
                resized: self.resized,
                fit: None,
            },
        }
    }

    /// Why `engine` at `preset` may not work on this file's pictures
    /// (`None`: it may): the page's height, and the calibration's
    /// measurements. A [`large`] picture needs one that says the engine
    /// keeps the rate: guessed, it left most frames out on the machines
    /// that cannot. NVIDIA Optical Flow is never measured, so it stays
    /// below.
    fn refusal(
        &self,
        settings: &SmoothingSettings,
        engine: Engine,
        preset: Preset,
    ) -> Option<&'static str> {
        let picture = self.picture(engine);
        if engine == Engine::MvTools && !self.engines.mvtools {
            return Some("MVTools is missing");
        }
        if picture.height > settings.max_height {
            return Some("higher than the Motion Smoothing page allows");
        }
        match self.fitting.filter(|fitting| fitting.knows(engine)) {
            Some(fitting) if fitting.fits(engine, preset) => None,
            Some(_) => Some("too slow here at this size"),
            None if large(picture.width, picture.height) => Some("not calibrated yet"),
            None => None,
        }
    }
}

/// The picture an engine works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// The size is not the video's own: RVP's filters or the screen
    /// changed it.
    pub resized: bool,
    /// It is made smaller for the screen first.
    pub fit: Option<Fit>,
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

/// The motion-compensated engines this machine has.
// One flag an engine: a set would hide which engine each test sets.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Engines {
    /// A VapourSynth runtime with MVTools.
    pub mvtools: bool,
    /// RIFE's plugin and model next to the runtime.
    pub rife: bool,
    /// libmpv's FFmpeg has `fruc_vulkan`.
    pub fruc: bool,
    /// RIFE (TensorRT) is installed, and the calibration built and
    /// measured its engine for this card.
    pub rife_trt: bool,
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
    if lightened.blend {
        return Plan::Blend("the GPU power budget");
    }
    let mut engine = match settings.engine {
        Engine::FrucVulkan if !facts.engines.fruc => Engine::MvTools,
        // RIFE on ncnn stands in while TensorRT's engine is not ready.
        Engine::RifeTrt if !facts.engines.rife_trt && facts.engines.rife => Engine::Rife,
        Engine::RifeTrt if !facts.engines.rife_trt => Engine::MvTools,
        Engine::Rife if !facts.engines.rife => Engine::MvTools,
        engine => engine,
    };
    let mut preset = settings.preset;
    // The calibration's start: the first step that keeps the rate with
    // room (each step that does not is passed over, here and below), or
    // why the last one, MVTools Fast, does not run.
    let fit = |mut step: (Engine, Preset)| {
        while let Some(why) = facts.refusal(settings, step.0, step.1) {
            step = step_down(step.0, step.1, settings.preset).ok_or(why)?;
        }
        Ok(step)
    };
    (engine, preset) = match fit((engine, preset)) {
        Ok(start) => start,
        Err(why) => return Plan::Blend(why),
    };
    if lightened.lighter {
        if engine.is_rife() {
            engine = Engine::MvTools;
        } else {
            preset = preset.lighter();
        }
        let Ok(lighter) = fit((engine, preset)) else {
            return Plan::Blend("the GPU power budget");
        };
        (engine, preset) = lighter;
    }
    for _ in 0..lightened.dropped {
        let lighter = step_down(engine, preset, settings.preset);
        let Some(Ok(lighter)) = lighter.map(fit) else {
            return Plan::Blend("frames were dropped");
        };
        (engine, preset) = lighter;
    }
    Plan::Filter {
        engine,
        preset,
        rate,
        picture: facts.picture(engine),
    }
}

/// Whether the GPU budget's lighter step changes a filter of `engine` at
/// `preset`, as [`plan`] takes it: RIFE, on Vulkan or TensorRT, gives way
/// to MVTools, the others take a lighter preset down to Fast. With RIFE
/// (TensorRT) at Fast the budget took the step for none and went on to
/// Blend (the Linux audit's M11).
fn lighter_changes(engine: Engine, preset: Preset) -> bool {
    engine.is_rife() || preset != Preset::Fast
}

/// One step down the plan's ladder from `engine` at `preset`: a lighter
/// preset down to Fast, then MVTools at the `wanted` preset but at most
/// Medium (RIFE and `fruc_vulkan` give way), then nothing (Blend).
#[must_use]
fn step_down(engine: Engine, preset: Preset, wanted: Preset) -> Option<(Engine, Preset)> {
    if preset != Preset::Fast {
        Some((engine, preset.lighter()))
    } else if engine != Engine::MvTools {
        Some((Engine::MvTools, wanted.min(Preset::Medium)))
    } else {
        None
    }
}

/// The steps of dropped frames ([`Lightened::dropped`]) beyond
/// `lightened`'s that take the plan past `engine`, as [`plan`] takes them
/// (passing over what the calibration says cannot keep the rate); at most
/// eight.
#[must_use]
pub fn steps_past(
    settings: &SmoothingSettings,
    facts: &Facts,
    lightened: Lightened,
    engine: Engine,
) -> u8 {
    (1..=8)
        .find(|steps| {
            let further = Lightened {
                dropped: lightened.dropped.saturating_add(*steps),
                ..lightened
            };
            !matches!(
                plan(settings, facts, further),
                Plan::Filter { engine: running, .. } if running == engine
            )
        })
        .unwrap_or(8)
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
    /// MVTools' plugin where the runtime does not load it itself.
    pub mvtools: Option<&'a Path>,
    /// RIFE (TensorRT): the install folder (`crate::tensorrt`: `vstrt.dll`
    /// and NVIDIA's libraries next to it) and vs-mlrt's `vsmlrt.py` in the
    /// package.
    pub tensorrt: Option<(&'a Path, &'a Path)>,
}

/// The clip RIFE's scripts convert to RGB: its frames without the mark of
/// interlaced ones, which RIFE takes as whole pictures anyway. For a marked
/// frame zimg wants a height that divides by four in 4:2:0, and a picture
/// made smaller for the screen may have 810 or 946 lines: the script then
/// failed, and mpv played on without it.
const PROGRESSIVE: &str = "core.std.SetFieldBased(clip, 0)";

/// The shapes of RIFE (TensorRT)'s engine, as SVP builds its own: one
/// engine for every picture from 128x128 to [`TRT_LARGEST`], fastest at
/// 1920x1088.
pub const TRT_LARGEST: (u32, u32) = (2560, 1440);

/// RIFE v4.6 through vs-mlrt's TensorRT backend (fp16, frames padded to
/// multiples of 32 and cropped back, 1080 to 1088): `vsmlrt.RIFE` with the
/// rate's ratio, its engine in the install folder's `engines` (built by
/// `trtexec` the first time, two minutes on the host's RTX 30-series card); the
/// presets are its CUDA streams (1, 2 and 3).
fn rife_trt_script(text: &mut String, work: &Work, folder: &Path, scripts: &Path) {
    let (source, rate) = (work.source, work.rate);
    let streams = match work.preset {
        Preset::Fast => 1,
        Preset::Medium => 2,
        Preset::Quality => 3,
    };
    let _ = write!(
        text,
        "import sys\n\
         from fractions import Fraction\n\
         core.std.LoadPlugin({vstrt})\n\
         if {scripts} not in sys.path:\n    sys.path.insert(0, {scripts})\n\
         import vsmlrt\n\
         matrix = '709' if clip.height > 576 else '170m'\n\
         width, height = clip.width, clip.height\n\
         padded = ((width + 31) // 32 * 32, (height + 31) // 32 * 32)\n\
         rgb = core.resize.Bicubic({PROGRESSIVE}, format=vs.RGBH, matrix_in_s=matrix)\n\
         if padded != (width, height):\n    \
         rgb = core.std.AddBorders(rgb, right=padded[0] - width, bottom=padded[1] - height)\n\
         backend = vsmlrt.Backend.TRT(fp16=True, device_id=0, num_streams={streams}, \
         static_shape=False, min_shapes=(128, 128), opt_shapes=(1920, 1088), \
         max_shapes=({largest_w}, {largest_h}), output_format=1, engine_folder={engines})\n\
         rgb = vsmlrt.RIFE(rgb, multi=Fraction({num}, {den}), model=vsmlrt.RIFEModel.v4_6, \
         backend=backend, video_player=True)\n\
         if padded != (width, height):\n    \
         rgb = core.std.Crop(rgb, right=padded[0] - width, bottom=padded[1] - height)\n\
         clip = core.resize.Bicubic(rgb, format=clip.format.id, matrix_s=matrix)\n",
        vstrt = python_path(&folder.join(crate::tensorrt::VSTRT)),
        scripts = python_path(scripts),
        engines = python_path(&folder.join("engines")),
        largest_w = TRT_LARGEST.0,
        largest_h = TRT_LARGEST.1,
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
    if let (Engine::RifeTrt, Some((folder, scripts))) = (work.engine, files.tensorrt) {
        rife_trt_script(&mut text, work, folder, scripts);
    } else if let (Engine::Rife, Some((plugin, model))) = (work.engine, files.rife) {
        let threads = match preset {
            Preset::Fast => 1,
            Preset::Medium => 2,
            Preset::Quality => 4,
        };
        let _ = write!(
            text,
            "core.std.LoadPlugin({plugin})\n\
                 matrix = '709' if clip.height > 576 else '170m'\n\
                 rgb = core.resize.Bicubic({PROGRESSIVE}, format=vs.RGBS, matrix_in_s=matrix)\n\
                 rgb = core.rife.RIFE(rgb, model_path={model}, fps_num={num}, fps_den={den}, \
                 gpu_thread={threads})\n\
                 clip = core.resize.Bicubic(rgb, format=clip.format.id, matrix_s=matrix)\n",
            plugin = python_path(plugin),
            model = python_path(model),
            num = rate.0,
            den = rate.1,
        );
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

/// The smoothing's state in the [`App`].
#[derive(Debug, Default)]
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
    /// ([`Lightened::dropped`]).
    dropped: u8,
    /// The engines whose filter raised the rate in this file: a dip after
    /// a seek or a lighter step leaves them in.
    ran: std::collections::BTreeSet<Engine>,
    /// Engines left out for the session that have no flag of their own.
    pub(crate) left_out: std::collections::BTreeSet<Engine>,
    /// The share of the processors other programs took over the last
    /// second (0 to 1; `App::set_processors`), and at the last step down.
    busy: Option<f64>,
    busy_at_step: Option<f64>,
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
        if let Some(held) = &mut self.held {
            held.video = None;
        }
    }

    /// A file started: the drops of the last one count no longer.
    pub(crate) fn file_started(&mut self) {
        self.dropped = 0;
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
    /// Frames the output dropped so far.
    dropped: i64,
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
        if tick.filter_fps <= tick.source_fps * 1.2 {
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

/// The watch over a filter that keeps up while the output stays a frame
/// behind the sound: after other programs had taken the processors, mpv
/// went on dropping a frame in each second until the next seek (the
/// owner's log of 2026-11-11: 57 s with RIFE (TensorRT), five and a half
/// minutes with MVTools). A seek to where playback is lets the filter's
/// frames come in time again.
#[derive(Debug, Default)]
struct LagWatch {
    /// The last tick: the drops so far, the playback time, when.
    last: Option<(i64, f64, Instant)>,
    /// Seconds in a row that dropped one to [`LAG_MOST`] frames.
    steady: u32,
    /// When playback last picked up again.
    resynced: Option<Instant>,
    /// The pattern came back soon after a seek: none again for the file.
    given_up: bool,
}

/// Seconds in a row of a few dropped frames before playback picks up
/// again, and the most a second may drop to count.
const LAG_SECONDS: u32 = 10;
const LAG_MOST: i64 = 3;
/// The pattern back this soon after a seek means seeks do not help here.
const LAG_AGAIN: Duration = Duration::from_secs(60);

/// What the lag watch makes of a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lag {
    Wait,
    /// Seek to where playback is.
    PickUp,
    /// The pattern came back after the last seek: left for this file.
    GiveUp,
}

impl LagWatch {
    fn tick(&mut self, tick: &Tick) -> Lag {
        if self.given_up {
            return Lag::Wait;
        }
        let Some((dropped, time, at)) = self.last.replace((tick.dropped, tick.time, tick.now))
        else {
            return Lag::Wait;
        };
        let seconds = tick.now.duration_since(at).as_secs_f64();
        let new = tick.dropped - dropped;
        let steady = tick.playing
            && (tick.speed - 1.0).abs() < 1e-6
            && played_on(time, tick.time, seconds, tick.speed)
            && (1..=LAG_MOST).contains(&new)
            && tick.filter_fps > tick.source_fps * 1.2;
        if !steady {
            self.steady = 0;
            return Lag::Wait;
        }
        self.steady += 1;
        if self.steady < LAG_SECONDS {
            return Lag::Wait;
        }
        self.steady = 0;
        if self
            .resynced
            .is_some_and(|at| tick.now.duration_since(at) < LAG_AGAIN)
        {
            self.given_up = true;
            return Lag::GiveUp;
        }
        self.resynced = Some(tick.now);
        Lag::PickUp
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
    /// The display's rate (`true`) or twice the video's.
    DisplayRate(bool),
}

impl App {
    /// What the plan knows about the file that plays and this machine.
    fn smoothing_facts(&self) -> Facts {
        self.facts_for(false)
    }

    /// [`App::smoothing_facts`], or with `recorded` the ones for Record
    /// Video: the picture keeps its own size, and mpv's encoder has no
    /// Vulkan device for `fruc_vulkan`.
    fn facts_for(&self, recorded: bool) -> Facts {
        let vs = &self.settings.vapoursynth;
        // The decoded size and rate once a frame came, the demuxer's before
        // (`App::smoothing_preloaded`).
        let preloaded = self.smoothing.held.and_then(|held| held.video);
        let shape = self.smoothing_shape(preloaded);
        let fit = shape
            .filter(|_| !recorded)
            .and_then(|(_, shape)| self.smoothing_fit(shape, preloaded));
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
        // What the engines the calibration measures get.
        let (worked_width, worked_height) =
            fit.map_or((width, height), |fit| (fit.width, fit.height));
        Facts {
            width,
            height,
            resized: (width, height) != decoded,
            fit,
            source_fps,
            display_fps,
            svp_attached: self
                .model
                .text(PropertyId::VideoFilters)
                .is_some_and(|vf| vf.contains("@svp")),
            svp_waiting: self.svp.holds_smoothing(),
            script_slot: vs.enabled && vs.script.is_some() && !self.gpu_step_taken(Step::Script),
            engines: Engines {
                mvtools: self.smoothing.runtime.mvtools,
                rife: self.smoothing.runtime.rife.is_some(),
                // Its frames stay on the Vulkan device of mpv's output.
                fruc: self.smoothing.fruc
                    && !recorded
                    && self.running_renderer == crate::render::Renderer::Vulkan,
                rife_trt: self.rife_trt_ready(),
            },
            fitting: self.calibration_fitting(worked_width, worked_height, source_fps, display_fps),
        }
    }

    /// The GPU power budget's smoothing steps that are taken.
    fn smoothing_lightened(&self) -> Lightened {
        Lightened {
            lighter: self.gpu_step_taken(Step::SmoothingLighter),
            blend: self.gpu_step_taken(Step::SmoothingBlend),
            off: self.gpu_step_taken(Step::SmoothingOff),
            dropped: self.smoothing.dropped,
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

    /// What runs for a recording of the file that plays (Record Video), as
    /// [`App::smoothing_plan`] but by the size the recording has, the
    /// video's own. The engine of a film made smaller for the screen may be
    /// far beyond what this machine does at the film's size: RIFE at 2160p
    /// took a graphics card down (`docs/spikes/m18-smoothing.md`).
    fn recording_plan(&self) -> Plan {
        plan(
            &self.settings.smoothing,
            &self.facts_for(true),
            self.smoothing_lightened(),
        )
    }

    /// The script mpv reads again at every start and seek: this process's
    /// own, as each RVP plays its own file.
    pub(crate) fn smoothing_script_path(&self) -> PathBuf {
        self.state_dir()
            .join("vapoursynth")
            .join(crate::storage::process_file_name("rvp-smooth", "vpy"))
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
            mvtools: runtime.mvtools_plugin.as_deref(),
            tensorrt: runtime
                .tensorrt_scripts()
                .map(|scripts| (folder.as_path(), scripts)),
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
            return Ok(());
        };
        let path = self.smoothing_script_path();
        let smoothing = &self.settings.smoothing;
        let sign = self.smoothing_sign_path();
        let parts = Parts {
            original: smoothing.original_for(work.engine),
            scene: scene_threshold(&smoothing.scene_change),
            sign: Some(&sign),
            calibration: false,
        };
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

    /// Gives mpv the plan in force when it changed: Blend's options and
    /// RVP's filter (with the decoder it needs). Returns the new plan.
    pub(crate) fn apply_smoothing(&mut self, engine: &Mpv) -> Option<Plan> {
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

    /// The lag watch's tick ([`LagWatch`]): a seek to where playback is,
    /// once the output dropped a frame in each second for a while.
    fn smoothing_lag(&mut self, engine: &Mpv, tick: &Tick, before: &str) {
        match self.smoothing.lag.tick(tick) {
            Lag::Wait => {}
            Lag::PickUp => {
                crate::log::write_plain(
                    crate::log::Level::Info,
                    &format!(
                        "smoothing: {before} kept up, but the output dropped a frame in each \
                         second for {LAG_SECONDS} s: playback picks up from here"
                    ),
                );
                self.resync_audio(engine);
            }
            Lag::GiveUp => crate::log::write_plain(
                crate::log::Level::Info,
                &format!(
                    "smoothing: {before}: the dropped frames came back after the seek; \
                     left as they are for this file"
                ),
            ),
        }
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
        let counted = matches!(plan, Plan::Filter { engine, .. } if *engine != Engine::FrucVulkan)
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
            SmoothingCommand::DisplayRate(display) => {
                let target = if display { "display" } else { "2x" };
                target.clone_into(&mut smoothing.target);
            }
        }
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
    /// rest of the file. Either way the next plan runs, with a notice. A
    /// filter that keeps up while the output drops a frame in each second
    /// gets a seek to where playback is ([`LagWatch`]).
    pub fn smoothing_watch(&mut self, engine: &Mpv, now: Instant) -> Option<UiRequest> {
        let Some(Plan::Filter {
            engine: running, ..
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
            dropped: self.model.int(PropertyId::FrameDropCount).unwrap_or(0),
        };
        let before = self.smoothing_plan().text();
        self.smoothing_lag(engine, &tick, &before);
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
                // Quality): one far beyond the card gives way to MVTools.
                let steps = if at_once && running.is_rife() {
                    steps_past(
                        &self.settings.smoothing,
                        &self.smoothing_facts(),
                        self.smoothing_lightened(),
                        running,
                    )
                } else {
                    1
                };
                self.smoothing.dropped = self.smoothing.dropped.saturating_add(steps);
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
        match running {
            Engine::FrucVulkan => self.smoothing.fruc = false,
            Engine::Rife => self.smoothing.runtime.rife = None,
            Engine::RifeTrt => {
                self.smoothing.left_out.insert(Engine::RifeTrt);
            }
            Engine::MvTools => self.smoothing.runtime.mvtools = false,
            Engine::Blend => return None,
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
        if smoothing.dropped == 0 || then < BUSY_STEP || now > BUSY_GONE {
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
        self.smoothing.dropped = 0;
        self.smoothing.busy_at_step = None;
        self.apply_smoothing(engine);
    }

    /// Which engines this machine has, for the settings window.
    #[must_use]
    pub fn smoothing_engines(&self) -> Value {
        serde_json::json!({
            "mvtools": self.smoothing.runtime.mvtools,
            "rife": self.smoothing.runtime.rife.is_some(),
            "fruc": self.smoothing.fruc,
            "rife-trt": self.rife_trt_ready(),
        })
    }

    /// True when taking a smoothing step of the GPU power budget now
    /// would change what runs.
    pub(crate) fn smoothing_step_changes(&self, step: Step) -> bool {
        match (step, self.smoothing_plan()) {
            (Step::SmoothingLighter, Plan::Filter { engine, preset, .. }) => {
                lighter_changes(engine, preset)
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

    #[test]
    fn the_lighter_step_takes_both_rifes_to_mvtools() {
        for engine in [Engine::Rife, Engine::RifeTrt] {
            assert!(lighter_changes(engine, Preset::Fast), "{engine:?}");
        }
        assert!(!lighter_changes(Engine::MvTools, Preset::Fast));
        assert!(lighter_changes(Engine::MvTools, Preset::Medium));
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
            Plan::Blend("MVTools is missing")
        );
        let chosen = plan(&on(Engine::Blend), &facts(), Lightened::default());
        assert_eq!(chosen, Plan::Blend(""));
        assert_eq!(chosen.text(), "Blend");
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
            let past = steps_past(
                &quality(Engine::Rife),
                &machine,
                dropped(taken),
                Engine::Rife,
            );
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
    fn a_frame_dropped_each_second_picks_playback_up_once_a_minute_at_most() {
        let start = Instant::now();
        let tick = |n: u64, time: f64, dropped: i64| Tick {
            now: start + Duration::from_secs(n),
            playing: true,
            time,
            speed: 1.0,
            source_fps: 23.976,
            filter_fps: 59.94,
            dropped,
        };
        #[allow(clippy::cast_precision_loss)] // seconds of a test
        let run = |watch: &mut LagWatch, seconds: std::ops::Range<u64>, per_second: i64| {
            seconds
                .filter_map(|n| {
                    let lag = watch.tick(&tick(
                        n,
                        n as f64,
                        i64::try_from(n).unwrap_or(0) * per_second,
                    ));
                    (lag != Lag::Wait).then_some((n, lag))
                })
                .collect::<Vec<_>>()
        };
        // A frame each second: after 10 s in a row, a seek; the pattern back
        // within a minute: left for the file.
        let mut watch = LagWatch::default();
        assert_eq!(
            run(&mut watch, 0..40, 1),
            [(10, Lag::PickUp), (20, Lag::GiveUp)]
        );
        assert!(run(&mut watch, 40..100, 1).is_empty());
        // Back after more than a minute: another seek.
        let mut watch = LagWatch::default();
        assert_eq!(run(&mut watch, 0..11, 1), [(10, Lag::PickUp)]);
        assert!(run(&mut watch, 11..12, 0).is_empty());
        assert_eq!(run(&mut watch, 80..91, 1), [(90, Lag::PickUp)]);
        // Smooth playback, or a burst the steps judge, is left alone.
        let mut watch = LagWatch::default();
        assert!(run(&mut watch, 0..60, 0).is_empty());
        assert!(run(&mut watch, 60..120, 20).is_empty());
        // A seek in between starts the count again: 7 steady seconds, a
        // jump, then 9 more are not 10 in a row; the 10th is.
        let mut watch = LagWatch::default();
        assert!(run(&mut watch, 0..8, 1).is_empty());
        let after_seek = |n: u64| {
            tick(
                n,
                300.0 + f64::from(u32::try_from(n).unwrap_or(0)),
                i64::try_from(n).unwrap_or(0),
            )
        };
        assert_eq!(watch.tick(&after_seek(8)), Lag::Wait);
        for n in 9..18 {
            assert_eq!(watch.tick(&after_seek(n)), Lag::Wait, "second {n}");
        }
        assert_eq!(watch.tick(&after_seek(18)), Lag::PickUp);
        // A pause between: not playing breaks the count too.
        let mut watch = LagWatch::default();
        assert!(run(&mut watch, 0..8, 1).is_empty());
        assert_eq!(
            watch.tick(&Tick {
                playing: false,
                ..tick(8, 8.0, 8)
            }),
            Lag::Wait
        );
        assert_eq!(watch.steady, 0);
        // A filter that does not keep up is the steps' (not a seek's).
        let mut watch = LagWatch::default();
        for n in 0..30 {
            let slow = Tick {
                filter_fps: 24.0,
                ..tick(
                    n,
                    f64::from(u32::try_from(n).unwrap_or(0)),
                    i64::try_from(n).unwrap_or(0),
                )
            };
            assert_eq!(watch.tick(&slow), Lag::Wait);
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
        assert_eq!(json["engine"], "mvtools");
        assert_eq!(json["preset"], "medium");
        assert_eq!(json["max-height"], 2160);
        assert_eq!(json["fit-screen"], true);
        let parsed: SmoothingSettings =
            serde_json::from_str(r#"{"enabled": true, "engine": "fruc-vulkan"}"#).expect("parse");
        assert_eq!(parsed.engine, Engine::FrucVulkan);
        assert!(parsed.enabled);
    }

    /// The 1080 lines RVP before D28 wrote into every settings file become
    /// today's limit; any other value, and a 1080 chosen since, stay.
    #[test]
    fn the_old_limit_of_a_settings_file_is_raised() {
        let read = |text: &str| {
            let file: crate::settings::Settings =
                serde_json::from_str(&format!(r#"{{"smoothing": {text}}}"#)).expect("parse");
            (file.smoothing.max_height, file.smoothing.fit_screen)
        };
        assert_eq!(
            read(r#"{"enabled": true, "max-height": 1080}"#),
            (2160, true)
        );
        assert_eq!(read("{}"), (2160, true));
        for kept in [720, 1440, 2160, 4320] {
            assert_eq!(read(&format!(r#"{{"max-height": {kept}}}"#)), (kept, true));
        }
        for fit in [false, true] {
            let chosen = format!(r#"{{"max-height": 1080, "fit-screen": {fit}}}"#);
            assert_eq!(read(&chosen), (1080, fit));
        }
        let wrong = serde_json::from_str::<crate::settings::Settings>(
            r#"{"smoothing": {"max-height": "high"}}"#,
        );
        assert!(wrong.is_err());
    }
}
