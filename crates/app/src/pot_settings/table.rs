//! One row for each of PotPlayer's values the import knows. Every pair of
//! a value and its meaning was seen in PotPlayer's own Preferences (the
//! module comment of [`super`]); `default` is what PotPlayer shows while
//! the value is not stored.

use std::ops::RangeInclusive;

use serde_json::{Value, json};

use super::{Group, Raw, Reason};

/// How PotPlayer's value becomes RVP's.
#[derive(Debug, Clone)]
pub enum To {
    /// A check box: 0 or 1. Some have a third state (2), which RVP lacks.
    Switch,
    /// A list's index and RVP's names of its choices; an empty name is a
    /// choice RVP has no counterpart for.
    Choice(&'static [&'static str]),
    /// A list's index and the numbers its choices stand for ([`NONE`]: a
    /// choice RVP has no counterpart for).
    Numbers(&'static [u32]),
    /// A whole number in PotPlayer's range, times a factor.
    Number(f64, RangeInclusive<i64>),
    /// The same for a setting that is a whole number.
    Whole(RangeInclusive<i64>),
    /// A single precision number in a range.
    Float(RangeInclusive<f32>),
    /// A level in percent as dB above a base level.
    Level(f64),
    /// Language codes, separated by spaces in PotPlayer and commas in RVP.
    Languages,
    /// An entry of the mouse page's lists: RVP's action, the first entry
    /// being the gesture's own default.
    Mouse(&'static str),
    /// A press and hold or a click RVP has no gesture for: only the first
    /// entry, which does nothing of its own, needs none.
    NoGesture,
    /// What needs more than one line.
    With(fn(&Raw) -> Result<Value, Reason>),
}

/// The entries of the mouse page's lists after the first (the same in all
/// of them); `None` has no counterpart: maximizing to the screen, the chat
/// and the broadcast windows, and a command of the user's.
const MOUSE_ACTIONS: [Option<&str>; 23] = [
    Some("toggle-fullscreen"),
    Some("toggle-fullscreen-stretch"),
    None,
    Some("play-pause"),
    Some("next"),
    Some("previous"),
    Some("seek-forward-short"),
    Some("seek-backward-short"),
    Some("speed-default"),
    Some("speed-down"),
    Some("speed-up"),
    Some("toggle-playlist"),
    None,
    None,
    None,
    Some("frame-forward"),
    Some("frame-back"),
    Some("volume-up"),
    Some("volume-down"),
    Some("jump-previous-subtitle"),
    Some("jump-next-subtitle"),
    Some(""),
    None,
];

/// In [`To::Numbers`]: a choice RVP has no counterpart for.
const NONE: u32 = u32::MAX;

/// One of PotPlayer's values.
#[derive(Debug, Clone)]
pub struct Row {
    pub group: Group,
    /// Its name in the section `Settings`.
    pub name: &'static str,
    /// The setting's place in settings.json.
    pub path: &'static str,
    pub to: To,
    pub default: Raw,
}

impl Row {
    /// RVP's value for PotPlayer's.
    ///
    /// # Errors
    /// Why it is left out.
    pub fn convert(&self, raw: &Raw) -> Result<Value, Reason> {
        let number = || raw.number().ok_or(Reason::Unexpected);
        let within = |range: &RangeInclusive<i64>| {
            let number = number()?;
            range
                .contains(&number)
                .then_some(number)
                .ok_or(Reason::Unexpected)
        };
        match &self.to {
            To::Switch => match number()? {
                0 => Ok(json!(false)),
                1 => Ok(json!(true)),
                2 => Err(Reason::NoCounterpart),
                _ => Err(Reason::Unexpected),
            },
            To::Choice(names) => {
                let index = usize::try_from(number()?).map_err(|_| Reason::Unexpected)?;
                match names.get(index) {
                    None => Err(Reason::Unexpected),
                    Some(&"") => Err(Reason::NoCounterpart),
                    Some(name) => Ok(json!(name)),
                }
            }
            To::Numbers(numbers) => usize::try_from(number()?)
                .ok()
                .and_then(|index| numbers.get(index))
                .map_or(Err(Reason::Unexpected), |&number| match number {
                    NONE => Err(Reason::NoCounterpart),
                    number => Ok(json!(number)),
                }),
            To::Number(factor, range) => Ok(json!(rounded(whole(within(range)?) * factor))),
            To::Whole(range) => Ok(json!(within(range)?)),
            To::Float(range) => {
                let floats = raw.floats().ok_or(Reason::Unexpected)?;
                let [value] = floats[..] else {
                    return Err(Reason::Unexpected);
                };
                if !range.contains(&value) {
                    return Err(Reason::Unexpected);
                }
                // 0.1 as PotPlayer shows it, not 0.10000000149.
                Ok(json!(rounded(f64::from(value))))
            }
            To::Level(base) => level(within(&(0..=1000))?, *base),
            To::Languages => {
                let text = raw.text().ok_or(Reason::Unexpected)?;
                // `forced&english` is a condition on the track besides its
                // language, which mpv's list has no word for.
                let codes: Vec<&str> = text
                    .split([' ', ',', ';'])
                    .filter(|code| !code.is_empty() && !code.contains('&'))
                    .collect();
                if codes.is_empty() && !text.trim().is_empty() {
                    return Err(Reason::NoCounterpart);
                }
                let plain = |code: &&str| {
                    code.len() <= 35 && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                };
                if codes.len() > 32 || !codes.iter().all(plain) {
                    return Err(Reason::Unexpected);
                }
                Ok(json!(codes.join(",")))
            }
            To::Mouse(own) => match usize::try_from(number()?) {
                Ok(0) => Ok(json!(own)),
                Ok(index) => MOUSE_ACTIONS
                    .get(index - 1)
                    .ok_or(Reason::Unexpected)?
                    .map(|action| json!(action))
                    .ok_or(Reason::NoCounterpart),
                Err(_) => Err(Reason::Unexpected),
            },
            To::NoGesture => Err(match number()? {
                0..=100 => Reason::NoCounterpart,
                _ => Reason::Unexpected,
            }),
            To::With(convert) => convert(raw),
        }
    }
}

/// A whole number of PotPlayer's as a real one (all are small).
#[allow(clippy::cast_precision_loss)]
pub(super) fn whole(number: i64) -> f64 {
    number as f64
}

/// To a ten-thousandth, which PotPlayer's numbers never reach.
fn rounded(value: f64) -> f64 {
    (value * 1e4).round() / 1e4
}

/// A level in percent (100: as it is) in dB above `base`. Silence and what
/// RVP's sliders do not reach (-30 dB and 12 dB) have no counterpart.
pub(super) fn level(percent: i64, base: f64) -> Result<Value, Reason> {
    if percent <= 0 {
        return Err(Reason::NoCounterpart);
    }
    let decibels = base + 20.0 * (whole(percent) / 100.0).log10();
    if (-30.0..=12.0).contains(&decibels) {
        Ok(json!(rounded(decibels)))
    } else {
        Err(Reason::NoCounterpart)
    }
}

/// `row!(Group, "PotPlayer's name" (default) => "RVP's path", To)`.
macro_rules! row {
    ($group:ident, $name:literal ($default:expr) => $path:literal, $to:expr) => {
        Row {
            group: Group::$group,
            name: $name,
            path: $path,
            to: $to,
            default: ($default).into(),
        }
    };
}

impl From<i64> for Raw {
    fn from(number: i64) -> Self {
        Raw::Number(number)
    }
}

impl From<&str> for Raw {
    fn from(text: &str) -> Self {
        Raw::Text(text.to_owned())
    }
}

impl From<f32> for Raw {
    fn from(number: f32) -> Self {
        Raw::Binary(number.to_le_bytes().to_vec())
    }
}

/// The table.
#[must_use]
pub fn rows() -> Vec<Row> {
    let mut rows = playback();
    rows.extend(audio());
    rows.extend(audio_output());
    rows.extend(general());
    rows.extend(subtitles());
    rows.extend(start_and_input());
    rows.extend(mouse());
    rows.extend(picture_and_window());
    rows.extend(browsers());
    rows.extend(accessibility());
    rows.extend(skins());
    rows.extend(osd());
    rows.extend(video());
    rows.extend(resize_and_extend());
    rows
}

/// Preferences > Playback and its Time Jump page.
fn playback() -> Vec<Row> {
    use To::{Choice, Float, Number, Switch};
    vec![
        row!(Playback, "PlayMoveTime0" (5) => "seek-seconds.0", Number(1.0, 1..=3600)),
        row!(Playback, "PlayMoveTime1" (30) => "seek-seconds.1", Number(1.0, 1..=3600)),
        row!(Playback, "PlayMoveTime2" (60) => "seek-seconds.2", Number(1.0, 1..=3600)),
        row!(Playback, "PlayMoveTime3" (300) => "seek-seconds.3", Number(1.0, 1..=3600)),
        row!(Playback, "PlayUseKeyFrame" (1) => "keyframe-seeks", Switch),
        row!(Playback, "PlaySpeedUnit" (0.1_f32) => "playback.speed-step", Float(0.01..=1.0)),
        row!(Playback, "PlaybackFailSkip" (0) => "playback.on-failure", Choice(&["", "next", "stop"])),
        row!(Playback, "PlayPriority2" (3) => "playback.priority",
            Choice(&["idle", "belownormal", "normal", "abovenormal", "high", ""])),
        row!(Playback, "RepeatPlay2" (0) => "repeat", Choice(&["off", "album", "item"])),
        row!(Playback, "RandomPlay" (0) => "playback.shuffle", Switch),
        row!(Playback, "AutoLoadExtAudio" (0) => "playback.external-audio", Switch),
        row!(Playback, "PlaybackSearchFile" (0) => "playback.folder-neighbours", Switch),
        row!(Playback, "UseRotateInfo" (1) => "playback.auto-rotate", Switch),
        row!(Playback, "UseTagTitle" (1) => "playback.retitle", Switch),
        row!(Playback, "RememberPosition" (0) => "remember-positions", Switch),
        row!(Playback, "RememberPositionAudio" (0) => "playback.remember-audio-positions", Switch),
        row!(Playback, "PreventScreenSave" (1) => "prevent-screen-saver", Switch),
        row!(Playback, "AutoHideMouse" (1) => "playback.hide-pointer", Switch),
        row!(Playback, "CloseOnComplete" (0) => "playback.close-at-end", Switch),
        row!(Playback, "DeleteOnComplete" (0) => "playback.recycle-played", Switch),
        row!(Playback, "PreviewThumbnail" (0) => "playback.seek-preview", Switch),
        row!(Playback, "PreviewThumbnailChapter" (1) => "playback.preview-title", Switch),
        row!(Playback, "PreviewThumbnailTime" (1) => "playback.preview-time", Switch),
        row!(Playback, "DisplayBookmark" (1) => "playback.seek-markers", Switch),
        row!(Playback, "PreviewSeekTime" (0) => "playback.seek-tooltip", Switch),
        row!(Playback, "SeekbarPauseResume" (0) => "playback.pause-while-seeking", Switch),
    ]
}

/// Preferences > Audio and its pages. The devices are left out: DirectShow's
/// names are not mpv's.
#[allow(clippy::too_many_lines)]
fn audio() -> Vec<Row> {
    use To::{Choice, Float, Languages, Level, Number, Switch, Whole};
    vec![
        row!(Audio, "AudSpkIndex_new" (1) => "output-speakers", To::With(speakers)),
        row!(Audio, "AudOutBit_new" (0) => "audio.sample-format",
            Choice(&["s16", "s24", "s32", "float", "s16-dither"])),
        row!(Audio, "AudioSpeedMode" (1) => "audio.stretch",
            Choice(&["default-quality", "high-quality", "pitch", ""])),
        row!(Audio, "VirtualHeadPhone" (10) => "audio.virtualizer.distance", Number(1.0, 0..=100)),
        row!(Audio, "VirtualDolbyDecoder" (20) => "audio.virtualizer.delay", Number(1.0, 0..=100)),
        row!(Audio, "AudMatrixNormalize" (0) => "audio.mixer.normalize", Switch),
        row!(Audio, "AudExpandCenter" (1) => "audio.mixer.expand-center", Switch),
        row!(Audio, "AudExpandSurround" (1) => "audio.mixer.expand-surround", Switch),
        row!(Audio, "AudLRLevel" (100) => "audio.mixer.front", Level(0.0)),
        row!(Audio, "AudCenterLevel" (100) => "audio.mixer.center", Level(-3.0103)),
        row!(Audio, "AudSurroundLevel" (100) => "audio.mixer.surround", Level(0.0)),
        row!(Audio, "AudLfeLevel" (100) => "audio.mixer.lfe", Level(-3.0103)),
        row!(Audio, "AudioLfeRedirectUse" (0) => "audio.lfe-redirect.enabled", Switch),
        row!(Audio, "AudioLfeRedirectFreq" (180) => "audio.lfe-redirect.frequency", Number(1.0, 20..=300)),
        row!(Audio, "AudioLfeRedirectGain" (-200) => "audio.lfe-redirect.gain", Number(0.01, -2000..=2000)),
        row!(Audio, "AudioLfeRedirectCut" (0) => "audio.lfe-redirect.remove-low", Switch),
        row!(Audio, "AudioVolumeMode" (0) => "audio.volume-method", Choice(&["player", "wave", "master"])),
        row!(Audio, "AudioVolumeWaveMax" (0) => "audio.wave-to-max", Switch),
        row!(Audio, "AudioVolumeAccel" (0) => "audio.accelerate", Switch),
        row!(Audio, "AudioVolumeUnit" (5) => "volume-step", Number(1.0, 1..=50)),
        row!(Audio, "AudioVolumeControl" (0) => "audio.channel-volumes.enabled", Switch),
        row!(Audio, "AudioVolumeMaster" (100) => "audio.channel-volumes.master", Level(0.0)),
        row!(Audio, "Ac3DtsVolumeControl" (0) => "audio.preamp.enabled", Switch),
        row!(Audio, "Ac4DtsVolumedB" (50) => "audio.preamp.gain", Number(0.1, 0..=200)),
        row!(Audio, "AudioNormalize" (1) => "normalizer.enabled", Switch),
        row!(Audio, "AudioNormalizeVideo" (0) => "normalizer.video-only", Switch),
        row!(Audio, "AudioNormalizeBoost" (1) => "normalizer.boost", Switch),
        row!(Audio, "AudioNormalizeAmp" (75) => "normalizer.level", Number(1.0, 10..=100)),
        row!(Audio, "sAudioNormalizeSmooth" (8) => "normalizer.release", Number(1.0, 5..=10)),
        row!(Audio, "AudioFreeVerb" (0) => "audio.freeverb.enabled", Switch),
        row!(Audio, "AudioFreeVerbRoom" (500) => "audio.freeverb.room-size", Number(0.001, 0..=1000)),
        row!(Audio, "AudioFreeVerbDamp" (250) => "audio.freeverb.damping", Number(0.001, 0..=1000)),
        row!(Audio, "AudioFreeVerbWet" (333) => "audio.freeverb.wet", Number(0.001, 0..=1000)),
        row!(Audio, "AudioFreeVerbDry" (750) => "audio.freeverb.dry", Number(0.001, 0..=1000)),
        row!(Audio, "AudioFreeVerbWidth" (1000) => "audio.freeverb.width", Number(0.001, 0..=1000)),
        row!(Audio, "AudioCrystalityUse" (0) => "audio.crystality.enabled", Switch),
        row!(Audio, "AudioCrystalityBand" (28) => "audio.crystality.bandwidth-extender", Number(1.0, 0..=100)),
        row!(Audio, "AudioCrystalityHpf" (3) => "audio.crystality.extender-hpf", Number(1.0, 1..=3)),
        row!(Audio, "AudioCrystalityBoost" (43) => "audio.crystality.harmonic-booster", Number(1.0, 0..=100)),
        row!(Audio, "AudioCrystalityVol" (11) => "audio.crystality.echo-volume", Number(1.0, 0..=100)),
        row!(Audio, "AudioCrystalityFeed" (30) => "audio.crystality.echo-feedback", Number(1.0, 0..=100)),
        row!(Audio, "AudioCrystalityStereo" (11) => "audio.crystality.extra-stereo", Number(1.0, 0..=100)),
        row!(Audio, "AudioCrossfeedUse" (0) => "audio.crossfeed.enabled", Switch),
        row!(Audio, "AudioCrossfeedCut" (700) => "audio.crossfeed.cut", Number(1.0, 300..=2000)),
        row!(Audio, "AudioCrossfeedGain" (6.0_f32) => "audio.crossfeed.feed", Float(1.0..=15.0)),
        row!(Audio, "AudStreamSelect" (0) => "audio.selection", Choice(&["languages", "stream", "quality", "default"])),
        row!(Audio, "PrefAudOrder" (1) => "audio.preferred-stream", Whole(1..=99)),
        row!(Audio, "PrefAudLang" ("") => "audio.languages", Languages),
        row!(Audio, "HideCapAudLang" ("") => "audio.subtitles-off", Languages),
        row!(Audio, "SaveAudioSel" (1) => "audio.remember-tracks", Switch),
        row!(Audio, "AudioSyncKeeping" (1) => "audio.sync-keep", Choice(&["never", "runtime", "always"])),
        row!(Audio, "AudioSyncUnit" (50) => "audio-delay-step", Number(0.001, 10..=10_000)),
        row!(Audio, "AudioDefaultSync" (0) => "audio.default-delay", Number(1.0, -10_000..=10_000)),
        row!(Audio, "AudioSecondSync" (0) => "audio.second-delay", Number(1.0, -2_000..=2_000)),
        row!(Audio, "UseAudioVoiceRemove" (0) => "audio.voice-removal", Switch),
        row!(Audio, "UseAudioVoicePass" (0) => "audio.voice-emphasis", Switch),
        row!(Audio, "UseAudioSwapStereo" (0) => "audio.swap-channels", Switch),
    ]
}

/// The rows of the audio pages that have a choice of numbers.
fn audio_output() -> Vec<Row> {
    use To::{Choice, Numbers, Switch, Whole};
    vec![
        row!(Audio, "AudOutMode" (0) => "audio.output-mode", Choice(&["pcm", "", "ac3-encode", ""])),
        row!(Audio, "AudioResampleMode" (0) => "audio.sample-rate", Numbers(&crate::audio::SAMPLE_RATES)),
        row!(Audio, "AudioResampleQuality" (1) => "audio.resample-quality", Choice(&["high", "normal", "low"])),
        row!(Audio, "AudioResampleCond" (0) => "audio.resample-when", Choice(&["always", "below", "above"])),
        row!(Audio, "AudioResampleCondRate" (48_000) => "audio.resample-limit", Whole(8_000..=192_000)),
        row!(Audio, "AudAc3BitRate" (14) => "audio.ac3-bitrate",
            Numbers(&[64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640])),
        row!(Audio, "AudioDenoiseUse" (0) => "audio.noise-reduction.enabled", Switch),
        row!(Audio, "AudioEqulizer" (0) => "equalizer.enabled", Switch),
        row!(Audio, "AudioEqulizerSuperEQ" (0) => "equalizer.superequalizer", Switch),
    ]
}

/// Preferences > Accessibility. `EngineTTS` is an index in the system's
/// own list of voices, which says nothing elsewhere.
fn accessibility() -> Vec<Row> {
    use To::{Switch, Whole};
    vec![
        row!(Osd, "MessageTTS" (0) => "accessibility.tts.messages", Switch),
        row!(Osd, "CaptionTTS" (0) => "accessibility.tts.subtitles", Switch),
        row!(Osd, "TooltipTTS" (0) => "accessibility.tts.tooltips", Switch),
        row!(Osd, "SpeedTTS" (0) => "accessibility.rate", Whole(-10..=10)),
        row!(Osd, "VolumeTTS" (100) => "accessibility.volume", Whole(0..=100)),
        row!(Osd, "MessageUIA2" (0) => "accessibility.screen-reader.messages", Switch),
        row!(Osd, "CaptionUIA2" (0) => "accessibility.screen-reader.subtitles", Switch),
        row!(Osd, "TooltipUIA2" (0) => "accessibility.screen-reader.tooltips", Switch),
        row!(Osd, "MessageUIA" (0) => "accessibility.title.messages", Switch),
        row!(Osd, "CaptionUIA" (0) => "accessibility.title.subtitles", Switch),
        row!(Osd, "TooltipUIA" (0) => "accessibility.title.tooltips", Switch),
    ]
}

/// Preferences > Subtitles and its Language/Sync/Other page. Sizes in
/// pixels (margins, outlines, spacing) are left out: PotPlayer's are of
/// another picture height than mpv's.
fn subtitles() -> Vec<Row> {
    use To::{Choice, Float, Languages, Switch};
    vec![
        row!(Subtitles, "CaptionVisible" (1) => "subtitles.show", Switch),
        row!(Subtitles, "ForceSetDefStyle" (0) => "subtitles.ass-override", Choice(&["scale", "", "force", ""])),
        row!(Subtitles, "CaptionIgnoreFace" (0) => "subtitles.override-font", Switch),
        row!(Subtitles, "CaptionIgnoreColor" (0) => "subtitles.override-color", Switch),
        row!(Subtitles, "CaptionCorrectRatio" (1) => "subtitles.fix-aspect", Switch),
        row!(Subtitles, "LoadExternalFonts" (1) => "subtitles.fonts-folder", Switch),
        row!(Subtitles, "CaptionAutoLoad" (0) => "subtitles.auto-reload", Switch),
        row!(Subtitles, "CaptionSubPicExtend" (1) => "subtitles.bitmap-outside", Switch),
        row!(Subtitles, "CaptionRemoveEmpty" (0) => "subtitles.remove-blank", Switch),
        row!(Subtitles, "CaptionRemoveHearImpa" (0) => "subtitles.remove-sdh", Switch),
        row!(Subtitles, "PrefCapLang" ("") => "subtitle-languages", Languages),
        row!(Subtitles, "PrefCapLangHide" (0) => "subtitles.only-preferred", Switch),
        row!(Subtitles, "PrefCapLangSecond" ("") => "subtitles.second-languages", Languages),
        row!(Subtitles, "CaptionForceSecond" (0) => "subtitles.second-auto", Switch),
        row!(Subtitles, "CaptionSupportAutoGen" (0) => "speech.show", Switch),
        row!(Subtitles, "SaveCaptionSel" (1) => "subtitles.remember-tracks", Switch),
        row!(Subtitles, "CaptionSyncKeeping" (0) => "subtitles.keep-sync", Switch),
        row!(Subtitles, "CaptionSyncUnit0" (0.5_f32) => "subtitle-delay-step", Float(0.01..=60.0)),
        row!(Subtitles, "CaptionSyncUnit1" (5.0_f32) => "subtitles.sync-step-2", Float(0.01..=600.0)),
        row!(Subtitles, "CaptionSyncUnit2" (50.0_f32) => "subtitles.sync-step-3", Float(0.01..=600.0)),
    ]
}

/// PotPlayer's Output Speakers by their place in the list, which is RVP's.
fn speakers(raw: &Raw) -> Result<Value, Reason> {
    let index = raw.number().and_then(|index| usize::try_from(index).ok());
    let choice = index.and_then(|index| crate::speakers::CHOICES.get(index));
    choice
        .map(|choice| json!(choice.value))
        .ok_or(Reason::Unexpected)
}

/// Preferences > General.
fn general() -> Vec<Row> {
    use To::{Choice, Switch};
    vec![
        row!(Window, "OnTopMode" (3) => "on-top",
            Choice(&["never", "always", "while-playing", "fullscreen-playing"])),
        row!(Playlist, "OpenWithSameName" (1) => "open.when-opened", Choice(&["selected", "similar", "all"])),
        row!(Window, "TrayiconMode" (0) => "general.tray", Choice(&["taskbar", "both", "", "minimize-to-tray"])),
        row!(Window, "AllowMultiple" (1) => "general.instances", Choice(&["single", "multiple", ""])),
        row!(Window, "MinimizeWindowAll" (1) => "general.hide-windows-minimized", Switch),
        row!(Playlist, "ShowRememberList" (0) => "open.recent", Switch),
        row!(Playback, "PauseOnMin" (0) => "general.pause-minimized", Switch),
        row!(Playback, "AutoPauseResume" (0) => "general.pause-focus-lost", Switch),
        row!(Playback, "PauseOnLock" (2) => "general.pause-screen-locked", Switch),
        row!(Window, "MoveSizeByCenter" (0) => "general.resize-from-center", Switch),
        row!(Window, "IgnoreFocus" (0) => "general.no-focus-at-start", Switch),
        row!(Window, "UseFileDropUI" (1) => "general.drop-menu", Switch),
        row!(Osd, "IgnoreErrorMsg" (0) => "general.hide-errors-when-playing", Switch),
        row!(Window, "UseTooltip" (1) => "general.tooltips", Switch),
        row!(Window, "UseMagWindow" (1) => "general.snap", Switch),
        row!(Window, "Win7WorkTool" (1) => "general.taskbar", Switch),
        row!(Window, "Win10MediaControl" (1) => "general.media-controls", Switch),
        row!(Window, "DefSizeOnClose" (0) => "general.default-size-on-close", Switch),
        row!(Window, "AutoAlignWindow" (1) => "general.cascade", Switch),
    ]
}

/// General > Mouse: what each click and the wheel do.
fn mouse() -> Vec<Row> {
    use To::{Mouse, NoGesture};
    vec![
        row!(Mouse, "MouseLeftSClick" (0) => "mouse.left-click", Mouse("")),
        row!(Mouse, "MouseLeftDClick" (0) => "mouse.left-double-click", Mouse("play-pause")),
        row!(Mouse, "MouseRightClick" (0) => "mouse.right-click", Mouse("context-menu")),
        row!(Mouse, "MouseRightDClick" (0) => "mouse.right-double-click", Mouse("")),
        row!(Mouse, "MouseMouseX1Click" (0) => "mouse.x1-click", Mouse("seek-backward-short")),
        row!(Mouse, "MouseMouseX1DClick" (0) => "mouse.x1-double-click", Mouse("")),
        row!(Mouse, "MouseMouseX2Click" (0) => "mouse.x2-click", Mouse("seek-forward-short")),
        row!(Mouse, "MouseMouseX2DClick" (0) => "mouse.x2-double-click", Mouse("")),
        row!(Mouse, "MouseMiddleClick" (0) => "mouse.middle-click", Mouse("toggle-fullscreen")),
        row!(Mouse, "MouseMiddleDClick" (0) => "mouse.middle-double-click", Mouse("")),
        row!(Mouse, "MouseWheelUp" (0) => "mouse.wheel-up", Mouse("volume-up")),
        row!(Mouse, "MouseWheelDown" (0) => "mouse.wheel-down", Mouse("volume-down")),
        row!(Mouse, "MouseLeftDClickLeft" (0) => "mouse.left-area-double-click", NoGesture),
        row!(Mouse, "MouseLeftDClickRight" (0) => "mouse.right-area-double-click", NoGesture),
        row!(Mouse, "MouseLeftPush" (0) => "mouse.left-hold", NoGesture),
        row!(Mouse, "MouseRightPush" (0) => "mouse.right-hold", NoGesture),
        row!(Mouse, "MouseMiddlePush" (0) => "mouse.middle-hold", NoGesture),
        row!(Mouse, "MouseX1Push" (0) => "mouse.x1-hold", NoGesture),
        row!(Mouse, "MouseX2Push" (0) => "mouse.x2-hold", NoGesture),
    ]
}

/// Preferences > General > Startup, Keyboard and Mouse.
fn start_and_input() -> Vec<Row> {
    use To::{Choice, Switch, Whole};
    vec![
        row!(Window, "StartCenterPos" (0) => "general.start.position", Choice(&["last", "center", "custom", ""])),
        row!(Window, "sStartScreenPosUserX" (0) => "general.start.x", Whole(-32_768..=32_767)),
        row!(Window, "sStartScreenPosUserY" (0) => "general.start.y", Whole(-32_768..=32_767)),
        row!(Window, "StartScreenSize" (1) => "general.start.size", Choice(&["last", "", "", "custom", "", ""])),
        row!(Window, "StartScreenSizeUserW" (320) => "general.start.width", Whole(200..=16_384)),
        row!(Window, "StartScreenSizeUserH" (240) => "general.start.height", Whole(120..=16_384)),
        row!(Window, "RestoreLastState" (0) => "general.start.restore-state", Switch),
        row!(Playback, "AutoPlayOnStart" (0) => "reopen-last-file", Switch),
        row!(Keys, "DisableShortKey" (0) => "input.disable-default-keys", Switch),
        row!(Keys, "UseMediaKey" (1) => "input.media-keys", Switch),
        row!(Keys, "MediaKeyGlobal" (0) => "input.global-media-keys", Switch),
        row!(Keys, "MediaKeyVolume" (0) => "input.volume-keys", Switch),
        row!(Keys, "MediaKeyBrowser" (1) => "input.navigation-keys", Switch),
        row!(Mouse, "MouseWorkAtVideo" (1) => "input.left-click-video-only", Switch),
        row!(Mouse, "MouseMoveOnlyTitle" (0) => "input.drag-title-only", Switch),
        row!(Mouse, "MousePanScanControl" (0) => "input.drag-picture", Switch),
        row!(Mouse, "MouseCaptionMove" (0) => "input.drag-subtitles", Switch),
    ]
}

/// Preferences > Playback's pages about the picture and the window. The
/// aspect ratio mode for small margins in fullscreen is left out: RVP's
/// limits the mode chosen, PotPlayer's puts another in its place.
fn picture_and_window() -> Vec<Row> {
    use To::{Choice, Number, Switch, Whole};
    vec![
        row!(Window, "PlayScreenMoveCenter" (0) => "playback.center-window", Switch),
        row!(Window, "PlayScreenSizeFirst" (0) => "window.open-first-only", Switch),
        row!(Window, "PlayScreenUserWidth" (320) => "window.custom-size.0", Whole(160..=16_384)),
        row!(Window, "PlayScreenUserHeight" (240) => "window.custom-size.1", Whole(160..=16_384)),
        row!(Window, "MonitorScreenSize0" (30) => "window.desktop-sizes.0", Number(1.0, 10..=100)),
        row!(Window, "MonitorScreenSize1" (45) => "window.desktop-sizes.1", Number(1.0, 10..=100)),
        row!(Window, "MonitorScreenSize2" (60) => "window.desktop-sizes.2", Number(1.0, 10..=100)),
        row!(Window, "MonitorScreenSize3" (75) => "window.desktop-sizes.3", Number(1.0, 10..=100)),
        row!(Window, "FillBlackFullScreen" (0) => "window.black-other-displays", Switch),
        row!(Video, "ScreenFitMode" (0) => "picture.fit",
            Choice(&["keep-aspect", "crop", "stretch", "frame-half", "frame-one", "frame-one-and-half", "frame-double"])),
        row!(Video, "ScreenRatio" (0) => "picture.aspect",
            Choice(&["default", "original", "r4x3", "r16x9", "r16x10", "r185x1", "r235x1", ""])),
        row!(Video, "MonitorTvOut" (0) => "picture.output-device", Choice(&["monitor", "tv4x3", "tv16x9", "auto"])),
        row!(Video, "ScreenFitBySize" (0) => "picture.adjust-to-window", Switch),
        row!(Subtitles, "AutoVideoMargin" (0) => "picture.subtitle-margin", Switch),
        row!(Subtitles, "ForceVideoMargin" (0) => "picture.subtitle-margin-resize", Switch),
        row!(Subtitles, "VideoMarginFull" (0) => "picture.subtitle-margin-fullscreen-only", Switch),
        row!(Subtitles, "VideoMarginLine" (1) => "picture.subtitle-room",
            Choice(&["one-line", "two-lines", "three-lines", "available", "available-always"])),
    ]
}

/// The Video pages but those on the picture's place. Filter strengths have
/// other units than FFmpeg's filters, PotPlayer's shaders and scripts run
/// in no other player, and Super Resolution depends on the card: none of
/// them is taken.
fn video() -> Vec<Row> {
    use To::{Choice, Number, Switch, Whole, With};
    vec![
        row!(Video, "VideoRen2" (0) => "render.renderer", With(renderer)),
        row!(Video, "DX11ResizeMode" (0) => "scaler", With(scaler)),
        row!(Video, "10BitOutput" (0) => "render.ten-bit", Switch),
        row!(Video, "UseD3D11HDR" (0) => "render.rtx-hdr", Switch),
        row!(Video, "UseHwHDR" (0) => "render.hdr-output", Switch),
        row!(Video, "EVROutputRange" (0) => "render.limited-range", Switch),
        row!(Window, "D3DFullScreenClip" (1) => "window.restrict-cursor", Switch),
        row!(Video, "VMR9ColorManagementEnable" (0) => "render.icc", Switch),
        row!(Video, "UseSmpte2084Shader" (1) => "render.tone-mapping-on", Switch),
        row!(Video, "NitsSmpte2084Shader" (125) => "render.target-peak", Whole(25..=400)),
        row!(Video, "ToneMappingSmpte2084Shader" (0) => "render.tone-mapping",
            Choice(&["auto", "hable", "mobius", "reinhard", "", "", ""])),
        row!(Video, "UseSmpte2086Shader" (0) => "render.hdr-metadata", Switch),
        row!(Video, "ItuRecSpec" (0) => "render.matrix", Choice(&["auto", "bt.601", "bt.709", "smpte-240m"])),
        row!(Video, "DeinterlaceMode" (0) => "deinterlace", Choice(&["auto", "on", "off"])),
        row!(Video, "DeinterlaceSwField" (0) => "render.field-order", Choice(&["auto", "top", "bottom"])),
        // An offset and gains of the luma and the colours: 256 is white,
        // and 128 and 64 leave the picture as it is; mpv's -100 to 100
        // stand for the same.
        row!(Video, "VideoLumOffset" (0) => "color.brightness", With(|raw| share(raw, -256..=256, 0, 256))),
        row!(Video, "VideoLumGain" (128) => "color.contrast", With(|raw| share(raw, 0..=256, 128, 128))),
        row!(Video, "VideoSaturaction" (64) => "color.saturation", With(|raw| share(raw, 0..=128, 64, 64))),
        row!(Video, "VideoHUE" (0) => "color.hue", With(|raw| share(raw, -180..=180, 0, 180))),
        row!(Video, "PixelShader3DUse" (2) => "stereo.mode", Choice(&["off", "on", "auto"])),
        row!(Video, "PixelShader3DSrcMode" (0) => "stereo.input", Choice(&["side-by-side", "top-bottom", "original"])),
        row!(Video, "PixelShader3DSrcFull" (0) => "stereo.full-resolution", Switch),
        row!(Video, "PixelShader3DSrcSwap" (0) => "stereo.swap", Switch),
        row!(Video, "PixelShader3DFromName" (0) => "stereo.auto-detect", Switch),
        row!(Video, "PixelShader3DDst" (2) => "stereo.output",
            Choice(&["side-by-side", "top-bottom", "left", "right", "rows", "columns",
                "red-cyan-gray", "red-cyan-half", "red-cyan-color", "red-cyan-dubois",
                "green-magenta-gray", "green-magenta-half", "green-magenta-color", "green-magenta-dubois",
                "yellow-blue-gray", "yellow-blue-half", "yellow-blue-color", "yellow-blue-dubois",
                "red-blue-gray", "red-green-gray", "", "", ""])),
        row!(Video, "FlipVertVideo" (0) => "effects.flip-vertical", Switch),
        row!(Video, "FlipHoriVideo" (0) => "effects.flip-horizontal", Switch),
        row!(Video, "LevelFix" (0) => "effects.auto-level", Switch),
        row!(Video, "LevelFixFull" (1) => "video-effects.levels.auto-full-range", Switch),
        row!(Video, "LevelControl" (0) => "effects.levels", Switch),
        row!(Video, "LevelControlFull" (1) => "video-effects.levels.full-range", Switch),
        // The box "Modify only luminance" writes whether the colours change.
        row!(Video, "LevelControlChroma" (0) => "video-effects.levels.luma-only", With(unswitched)),
        row!(Video, "LevelInAuto" (0) => "video-effects.levels.auto-input", Switch),
        row!(Video, "LevelGamma" (100) => "video-effects.levels.gamma", Number(0.01, 10..=400)),
        row!(Video, "VideoOffset" (0) => "effects.offset", Switch),
        row!(Video, "VideoOffsetLumaX" (0) => "video-effects.levels.luma-offset.0", Whole(-32..=32)),
        row!(Video, "VideoOffsetLumaY" (0) => "video-effects.levels.luma-offset.1", Whole(-32..=32)),
        row!(Video, "VideoOffsetChromaX" (0) => "video-effects.levels.chroma-offset.0", Whole(-32..=32)),
        row!(Video, "VideoOffsetChromaY" (0) => "video-effects.levels.chroma-offset.1", Whole(-32..=32)),
    ]
}

/// The renderers with a counterpart, by PotPlayer's numbers: its own for
/// Direct3D 11 (Windows' alone) and OpenGL. Auto is RVP's default (D27).
fn renderer(raw: &Raw) -> Result<Value, Reason> {
    match raw.number() {
        Some(0) => Ok(json!(crate::render::Renderer::default())),
        Some(12) => Ok(json!("opengl")),
        Some(15) if cfg!(windows) => Ok(json!("direct3d11")),
        Some(0..=16) => Err(Reason::NoCounterpart),
        _ => Err(Reason::Unexpected),
    }
}

/// "Resizer", by PotPlayer's numbers: the texture's and the shader's
/// bilinear ones and Lanczos 3; its bicubic ones are none of mpv's.
fn scaler(raw: &Raw) -> Result<Value, Reason> {
    match raw.number() {
        Some(0) => Ok(json!("")),
        Some(5 | 9) => Ok(json!("bilinear")),
        Some(19) => Ok(json!("lanczos")),
        Some(4..=25) => Err(Reason::NoCounterpart),
        _ => Err(Reason::Unexpected),
    }
}

/// A slider's distance from `middle` as mpv's percent of `reach`.
fn share(raw: &Raw, range: RangeInclusive<i64>, middle: i64, reach: i64) -> Result<Value, Reason> {
    let number = raw
        .number()
        .filter(|number| range.contains(number))
        .ok_or(Reason::Unexpected)?;
    let (distance, half) = ((number - middle) * 100, reach / 2);
    Ok(json!((distance + distance.signum() * half) / reach))
}

/// A switch that is kept the other way round.
fn unswitched(raw: &Raw) -> Result<Value, Reason> {
    match raw.number() {
        Some(0) => Ok(json!(true)),
        Some(1) => Ok(json!(false)),
        _ => Err(Reason::Unexpected),
    }
}

/// Video > Resize and Extend/Crop.
fn resize_and_extend() -> Vec<Row> {
    use To::{Choice, Float, Number, Numbers, Switch, Whole, With};
    vec![
        row!(Video, "ResizeMode" (0) => "picture.resize.when", Choice(&["never", "smaller", "larger", "always"])),
        row!(Video, "ResizeCondMon" (0) => "picture.resize.condition-display", Switch),
        row!(Video, "ResizeMinWidth" (300) => "picture.resize.condition-size.0", Whole(100..=16_384)),
        row!(Video, "ResizeMinHeight" (200) => "picture.resize.condition-size.1", Whole(100..=16_384)),
        row!(Video, "ResizeMulUse" (0) => "picture.resize.target", Choice(&["size", "multiply", "display"])),
        row!(Video, "ResizeMulVal" (2.0_f32) => "picture.resize.factor", Float(0.1..=8.0)),
        row!(Video, "ResizeWidth" (640) => "picture.resize.width", Whole(100..=16_384)),
        row!(Video, "ResizeHeight" (480) => "picture.resize.height", Whole(100..=16_384)),
        row!(Video, "ResizeAutoHeight" (1) => "picture.resize.auto-height", Switch),
        row!(Video, "VideoResizeMode" (0) => "picture.resize.method",
            Choice(&["fast_bilinear", "bilinear", "bicubic", "gauss", "lanczos", "spline"])),
        // 2 and 3 crop to keep the shape.
        row!(Video, "ResizeAdjustRatio" (1) => "picture.resize.keep-aspect", Switch),
        // Off, the frames marked as interlaced, always.
        row!(Video, "ResizeInterlace" (0) => "picture.resize.interlaced", With(interlaced)),
        row!(Video, "VideoExtFirst" (1) => "picture.extend-first", Switch),
        row!(Video, "VideoExtVert" (0) => "picture.extend-scale-height", Switch),
        row!(Video, "VideoXPosPercent" (50) => "picture.position.0", Number(1.0, 0..=100)),
        row!(Video, "VideoYPosPercent" (50) => "picture.position.1", Number(1.0, 0..=100)),
        row!(Video, "VideoBottomMarginVal" (0) => "picture.bottom-margin", Numbers(&[0, 5, 10, 15, 20, 25, 30])),
        row!(Video, "VideoBottomMarginUseCaption" (1) => "picture.bottom-margin-subtitles-only", Switch),
    ]
}

/// "Interlaced mode": disabled, automatic (which RVP lacks) and enabled.
fn interlaced(raw: &Raw) -> Result<Value, Reason> {
    match raw.number() {
        Some(0) => Ok(json!(false)),
        Some(1) => Err(Reason::NoCounterpart),
        Some(2) => Ok(json!(true)),
        _ => Err(Reason::Unexpected),
    }
}

/// The switch a value belongs to. While it is on, what the user left as
/// PotPlayer has it counts as chosen: levels taken without the output range
/// PotPlayer used with them would be another picture.
#[must_use]
pub fn switch_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "LevelFixFull" => "LevelFix",
        "LevelControlFull" | "LevelControlChroma" | "LevelInAuto" | "LevelGamma" => "LevelControl",
        "ResizeCondMon" | "ResizeMinWidth" | "ResizeMinHeight" | "ResizeMulUse"
        | "ResizeMulVal" | "ResizeWidth" | "ResizeHeight" | "ResizeAutoHeight"
        | "VideoResizeMode" | "ResizeAdjustRatio" | "ResizeInterlace" => "ResizeMode",
        "VideoBottomMarginUseCaption" => "VideoBottomMarginVal",
        _ => return None,
    })
}

/// General > Skins, Skin Advanced and Logo (the skin itself is
/// [`super::parts`]'), and Dialog Box.
fn skins() -> Vec<Row> {
    use To::{Choice, Numbers, Switch, With};
    vec![
        row!(Skins, "SkinPopupMenuStyle" (0) => "skins.menu-style", Choice(&["auto", "system", "skin-1", "skin-2"])),
        row!(Skins, "SkinDarkMenu" (0) => "skins.menu-dark", Switch),
        // PotPlayer's 100 % is a menu one cannot see through.
        row!(Skins, "SkinPopupMenuTrans" (9) => "skins.menu-transparency",
            Numbers(&[90, 80, 70, 60, 50, 40, 30, 20, 10, 0])),
        row!(Skins, "AutoHideSkin" (0) => "skins.auto-hide", Switch),
        row!(Skins, "AutoResizeFullScreen" (0) => "skins.fullscreen-resize", Switch),
        row!(Skins, "SkinDefaultStart" (0) => "skins.video-skin-at-start", Switch),
        row!(Skins, "SkinDefaultOnly" (0) => "skins.lock-mode", Switch),
        row!(Skins, "SkinSaveSep" (0) => "skins.remember-mode-window", Switch),
        row!(Skins, "SkinSizePersist" (0) => "skins.keep-size", Switch),
        row!(Skins, "Win7AeroSnap" (1) => "skins.animations", Switch),
        row!(Skins, "SkinCurrentLeftTime" (0) => "skins.reverse-times", Switch),
        row!(Skins, "SkinTimeAdjSpeed" (0) => "skins.speed-times", Switch),
        row!(Skins, "PersistOsc" (1) => "skins.osc-keep-while-over", Switch),
        row!(Skins, "SkinTransparent" (180) => "skins.osc-opacity", With(|raw| share(raw, 50..=255, 0, 255))),
        row!(Skins, "SkinScaleMain" (0) => "skins.zoom", With(zoom)),
        row!(Skins, "SkinScaleControl" (0) => "skins.panel-zoom", With(zoom)),
        row!(Skins, "LogoDrawMode" (0) => "skins.logo-position", Choice(&["center", "", "", "fit"])),
        row!(Skins, "LogoRandomSelect" (0) => "skins.random-logo", Switch),
        row!(Osd, "UseDPIAware" (1) => "general.dialog.dpi-aware", Switch),
        row!(Osd, "UseModelessOnTop" (0) => "general.dialog.on-top", Switch),
    ]
}

/// "Zoom Skinned Windows": -1 is "Do nothing", 0 is 100 %.
fn zoom(raw: &Raw) -> Result<Value, Reason> {
    match raw.number() {
        Some(-1) => Err(Reason::NoCounterpart),
        Some(step @ 0..=4) => Ok(json!(100 + 25 * step)),
        _ => Err(Reason::Unexpected),
    }
}

/// General > OSD Messages. Its font sizes are points of a dialog, RVP's
/// are pixels over the video: they are left out.
fn osd() -> Vec<Row> {
    use To::{Choice, Switch, Whole, With};
    vec![
        row!(Osd, "MessageVisible" (1) => "osd.messages", Switch),
        row!(Osd, "MessageToImage" (0) => "osd.output", Choice(&["window", "video", ""])),
        row!(Osd, "MessageHoriPos" (0) => "osd.h-align", Choice(&["left", "center", "right"])),
        row!(Osd, "MessageVertPos" (0) => "osd.v-align", Choice(&["top", "bottom"])),
        row!(Osd, "MessageTopMargin" (10) => "osd.top-margin", Whole(0..=200)),
        row!(Osd, "MessageLeftMargin" (10) => "osd.right-margin", Whole(0..=200)),
        row!(Osd, "MessageAutoSize" (0) => "osd.auto-size", Switch),
        row!(Osd, "MessagePlayInfo" (0) => "osd.misc.show", Switch),
        row!(Osd, "MessagePlayInfoFull" (0) => "osd.misc.key-fullscreen-only", Switch),
        // None, elapsed and total, elapsed, total, remaining, elapsed and
        // remaining, remaining and total, remaining and the end's hour.
        row!(Osd, "MessagePlayTime" (1) => "osd.misc.time",
            Choice(&["none", "", "elapsed", "", "remaining", "both", "", ""])),
        row!(Osd, "MessagePlayPercent" (1) => "osd.misc.percent", Switch),
        row!(Osd, "MessagePlayFrame" (0) => "osd.misc.frames", Switch),
        row!(Osd, "MessageNowTime" ("") => "osd.misc.clock", With(clock)),
        row!(Osd, "MessageNowTimeFull" (0) => "osd.misc.fullscreen-only", Switch),
        row!(Osd, "MessagePlayIndex" (1) => "osd.misc.position", Switch),
        row!(Osd, "MessageFileName" (1) => "osd.misc.file", Switch),
        row!(Osd, "MessageChapter" (1) => "osd.misc.chapter", Switch),
        row!(Osd, "MessageBetery" (0) => "osd.misc.power", Switch),
        row!(Osd, "ShortMessageFile" (1) => "osd.short.file", Switch),
        row!(Osd, "ShortMessageCaption" (1) => "osd.short.subtitle", Switch),
        row!(Osd, "ShortMessageTime" (1) => "osd.short.time", Switch),
        row!(Osd, "ShortMessageChapter" (1) => "osd.short.section", Switch),
        row!(Osd, "ShortMessageCodec" (1) => "osd.short.codec", Switch),
    ]
}

/// "Local time": a date's format, of which RVP has the hours with seconds.
fn clock(raw: &Raw) -> Result<Value, Reason> {
    match raw.text().ok_or(Reason::Unexpected)? {
        "" => Ok(json!("none")),
        "%#H:%M:%S" => Ok(json!("seconds")),
        _ => Err(Reason::NoCounterpart),
    }
}

/// Preferences > Playback > Preview (the scene browser; PotPlayer keeps
/// the settings of its three kinds apart, RVP takes the time-based one's),
/// Playlist and Visualization.
fn browsers() -> Vec<Row> {
    use To::{Choice, Number, Numbers, Switch, Whole};
    vec![
        row!(Osd, "SceneExpMaxSize" (160) => "scenes.size", Whole(64..=480)),
        row!(Osd, "SceneExpTime" (2) => "scenes.interval", Numbers(&[1, 5, 15, 30, 60, 120, 180, 240, 300])),
        row!(Osd, "SceneExpTrans" (9) => "scenes.opacity", Numbers(&[NONE, 20, 30, 40, 50, 60, 70, 80, 90, 100])),
        row!(Osd, "SceneExpAutoClose" (0) => "scenes.close-on-change", Switch),
        row!(Osd, "SceneExpNoExist_Chapter" (1) => "scenes.fall-back-to-time", Switch),
        row!(Playlist, "DisplayAsThumbnail" (0) => "playlist.thumbnail-rows", Numbers(&[0, 2, 3, 4, 5, 6, 7])),
        row!(Playlist, "ThumbnailPosPercent" (10) => "playlist.thumbnail-position", Number(1.0, 0..=95)),
        row!(Playlist, "SavePlayList" (1) => "playlist.remember-default", Switch),
        row!(Playlist, "AutoDetectTimePL" (0) => "playlist.detect-durations", Switch),
        row!(Playlist, "AutoPlayPL" (1) => "playlist.instant-albums", Switch),
        row!(Playlist, "AppendFilePL" (0) => "playlist.append-on-open", Switch),
        row!(Playlist, "NoSameFileAddPL" (0) => "playlist.no-duplicates", Switch),
        row!(Playlist, "FocusSetPL" (0) => "playlist.focus-main", Switch),
        row!(Playlist, "DropSortPL" (0) => "playlist.sort-dropped", Switch),
        row!(Video, "VisualUse" (0) => "visual.enabled", Switch),
        row!(Video, "VisualAlbum" (1) => "visual.album-art", Switch),
        row!(Video, "VisualType" (0) => "visual.mode", Choice(&["", "", "", "slideshow"])),
        row!(Video, "VisVideoFPS" (6) => "visual.rate",
            Numbers(&[NONE, 5, 10, 15, 20, 24, 25, 29, 30, 35, 40, 45, 50, 55, 60])),
        row!(Video, "VisualPersistTime" (5) => "visual.slide-seconds", Number(1.0, 1..=600)),
        row!(Video, "VisualDrawMode" (3) => "visual.fill", Choice(&["", "", "stretch", "fit", ""])),
        row!(Video, "VisualRandomSelect" (1) => "visual.random", Switch),
        row!(Video, "VisualOutputName" (1) => "visual.show-name", Switch),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::settings::Settings;

    /// Values each row takes, its range's ends among them.
    fn samples(row: &Row) -> Vec<Raw> {
        match &row.to {
            To::Switch => vec![0.into(), 1.into()],
            To::Choice(names) => (0..names.len())
                .filter(|index| !names[*index].is_empty())
                .map(|index| i64::try_from(index).unwrap().into())
                .collect(),
            To::Numbers(numbers) => (0..numbers.len())
                .filter(|index| numbers[*index] != NONE)
                .map(|index| Raw::Number(i64::try_from(index).unwrap()))
                .collect(),
            To::Number(_, range) | To::Whole(range) => {
                vec![(*range.start()).into(), (*range.end()).into()]
            }
            To::Float(range) => vec![(*range.start()).into(), (*range.end()).into()],
            To::Level(_) => vec![5.into(), 100.into(), 398.into()],
            To::Languages => vec!["".into(), "ru en".into(), "eng, pt-BR;".into()],
            To::Mouse(_) => (0..=MOUSE_ACTIONS.len())
                .filter(|index| *index == 0 || MOUSE_ACTIONS[index - 1].is_some())
                .map(|index| Raw::Number(i64::try_from(index).unwrap()))
                .collect(),
            To::NoGesture => Vec::new(),
            To::With(_) => vec![row.default.clone()],
        }
    }

    #[test]
    fn every_value_is_one_the_settings_take_as_it_is() {
        let settings = Settings::default();
        let mut names = BTreeSet::new();
        let mut wrong = Vec::new();
        for row in rows() {
            assert!(names.insert((row.name, row.path)), "{} twice", row.name);
            for raw in samples(&row) {
                let value = row
                    .convert(&raw)
                    .unwrap_or_else(|reason| panic!("{} {raw:?}: {reason:?}", row.name));
                let listed = super::super::effect(row.path).is_some();
                let notes = if listed || super::super::binding(row.path).is_some() {
                    super::super::write(&settings, row.path, &value).map(|new| new.bindings().1)
                } else {
                    crate::preferences::change(&settings, row.path, value.clone())
                        .map(|(_, notes)| notes)
                };
                if notes.as_ref().is_ok_and(Vec::is_empty) {
                    continue;
                }
                wrong.push(format!("{} {raw:?} {value}: {notes:?}", row.name));
            }
            // PotPlayer's default is a value of its own.
            assert_ne!(
                row.convert(&row.default).err(),
                Some(Reason::Unexpected),
                "{}",
                row.name
            );
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn potplayers_automatic_renderer_is_rvps_default() {
        let auto = renderer(&Raw::Number(0));
        assert_eq!(auto, Ok(json!(Settings::default().render.renderer)));
        assert_eq!(renderer(&Raw::Number(12)), Ok(json!("opengl")));
    }

    #[test]
    fn values_out_of_their_range_are_left_out() {
        for row in rows() {
            for raw in [Raw::Number(1 << 40), Raw::Binary(vec![1, 2, 3])] {
                assert_eq!(row.convert(&raw), Err(Reason::Unexpected), "{}", row.name);
            }
        }
    }
}
