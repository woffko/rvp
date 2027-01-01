//! The property model: the mpv properties RVP observes and their current
//! values, as the skin and the application read them.
//!
//! Every observed property has a [`PropertyId`]; its numeric value is the
//! `reply_userdata` of the observation, so property-change events map back
//! without string comparisons. A drain of the event queue reports which
//! properties changed as a [`Changes`] bit set.

use std::collections::BTreeMap;

use crate::engine::{Chapter, Track, parse_chapters, parse_tracks};

/// mpv value type of an observed property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Flag,
    Int,
    Double,
    Text,
}

macro_rules! properties {
    ($($id:ident = $name:literal, $kind:ident;)*) => {
        /// The observed properties. The discriminant is the observation's
        /// `reply_userdata` and the bit in [`Changes`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        #[repr(u64)]
        pub enum PropertyId {
            $($id,)*
        }

        impl PropertyId {
            /// All observed properties, in declaration order.
            pub const ALL: &'static [PropertyId] = &[$(PropertyId::$id,)*];

            /// The mpv property name.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(PropertyId::$id => $name,)*
                }
            }

            /// The mpv value type it is observed as.
            #[must_use]
            pub const fn kind(self) -> Kind {
                match self {
                    $(PropertyId::$id => Kind::$kind,)*
                }
            }
        }
    };
}

properties! {
    Path = "path", Text;
    MediaTitle = "media-title", Text;
    PlaylistPos = "playlist-pos", Int;
    PlaylistCount = "playlist-count", Int;
    TimePos = "time-pos", Double;
    Duration = "duration", Double;
    Pause = "pause", Flag;
    IdleActive = "idle-active", Flag;
    EofReached = "eof-reached", Flag;
    Seeking = "seeking", Flag;
    Volume = "volume", Double;
    Mute = "mute", Flag;
    FileFormat = "file-format", Text;
    VideoFormat = "video-format", Text;
    VideoOutFormat = "video-params/pixelformat", Text;
    VideoWidth = "video-params/w", Int;
    VideoHeight = "video-params/h", Int;
    VideoBitrate = "video-bitrate", Double;
    ContainerFps = "container-fps", Double;
    EstimatedVfFps = "estimated-vf-fps", Double;
    AudioCodecName = "audio-codec-name", Text;
    AudioChannels = "audio-params/channel-count", Int;
    AudioSampleRate = "audio-params/samplerate", Int;
    AudioBitrate = "audio-bitrate", Double;
    VideoFilters = "vf", Text;
    CurrentAo = "current-ao", Text;
    HwdecCurrent = "hwdec-current", Text;
    SubVisibility = "sub-visibility", Flag;
    FrameDropCount = "frame-drop-count", Int;
    DecoderFrameDropCount = "decoder-frame-drop-count", Int;
    VoDelayedFrameCount = "vo-delayed-frame-count", Int;
    MistimedFrameCount = "mistimed-frame-count", Int;
    AudioFilters = "af", Text;
    VideoAspect = "video-params/aspect", Double;
    Speed = "speed", Double;
    AbLoopA = "ab-loop-a", Double;
    AbLoopB = "ab-loop-b", Double;
    AudioDelay = "audio-delay", Double;
    SubDelay = "sub-delay", Double;
    SubScale = "sub-scale", Double;
    SubPos = "sub-pos", Double;
    Chapter = "chapter", Int;
    Chapters = "chapters", Int;
    VideoOutAspect = "video-out-params/aspect", Double;
    Aid = "aid", Int;
    SubStart = "sub-start", Double;
    SubEnd = "sub-end", Double;
    Sid = "sid", Int;
    VideoRotation = "video-params/rotate", Int;
    // M14: the subtitle's text, for reading it aloud.
    SubText = "sub-text", Text;
    // M9: the window state an on-screen controller asks for.
    Fullscreen = "fullscreen", Flag;
    WindowMaximized = "window-maximized", Flag;
    WindowMinimized = "window-minimized", Flag;
    OnTop = "ontop", Flag;
    // M9: the OSD's size in pixels (the video's): the pointer's scale.
    OsdWidth = "osd-dimensions/w", Int;
    OsdHeight = "osd-dimensions/h", Int;
    // The video's distance from the OSD's edges (negative where a zoom
    // takes it past them): where a seek's picture goes.
    OsdMarginLeft = "osd-dimensions/ml", Int;
    OsdMarginTop = "osd-dimensions/mt", Int;
    OsdMarginRight = "osd-dimensions/mr", Int;
    OsdMarginBottom = "osd-dimensions/mb", Int;
    // mpv's sound devices (JSON), which change as devices come and go, and
    // the audio track that plays: mpv drops it without changing `aid` when
    // no output opens, and it comes back with a device
    // (rvp_app::audio::output). The change set holds 128 properties.
    AudioDeviceList = "audio-device-list", Text;
    CurrentAudio = "current-tracks/audio/id", Int;
    // The file's tracks and chapters (JSON), kept parsed
    // (`PlayerModel::tracks`): a menu never asks mpv for them.
    TrackList = "track-list", Text;
    ChapterList = "chapter-list", Text;
    VideoStereo = "video-params/stereo-in", Text;
    // The decoded frame's pixels' shape (width by height), and the part of
    // it the container shows: filters get the whole frame (rvp_app::shape).
    VideoPixel = "video-params/par", Double;
    VideoCropWidth = "video-params/crop-w", Int;
    VideoCropHeight = "video-params/crop-h", Int;
    // The turn the decoded frame itself asks for: `video-params` counts the
    // container's and RVP's own in.
    FrameRotation = "video-dec-params/rotate", Int;
    // mpv's own deinterlacer runs: it gives a frame for each field
    // (libmpv from 0.38 on).
    Deinterlaced = "deinterlace-active", Flag;
}

impl PropertyId {
    /// The property for an observation's `reply_userdata`.
    #[must_use]
    pub fn from_userdata(value: u64) -> Option<Self> {
        usize::try_from(value)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
    }

    const fn bit(self) -> u128 {
        1 << (self as u128)
    }
}

/// The set of properties that changed in one drain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changes(u128);

impl Changes {
    pub fn insert(&mut self, id: PropertyId) {
        self.0 |= id.bit();
    }

    #[must_use]
    pub const fn contains(self, id: PropertyId) -> bool {
        self.0 & id.bit() != 0
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// True if any of `ids` changed.
    #[must_use]
    pub fn any(self, ids: &[PropertyId]) -> bool {
        ids.iter().any(|&id| self.contains(id))
    }
}

/// A property value as observed; `None` while mpv has no value for it.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Flag(bool),
    Int(i64),
    Double(f64),
    Text(String),
}

/// The current values of all observed properties.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayerModel {
    values: Vec<Option<Value>>,
    /// The file between its `FileLoaded` and `EndFile` events.
    loaded_path: Option<String>,
    /// `track-list` and `chapter-list`, parsed.
    tracks: Vec<Track>,
    chapters: Vec<Chapter>,
    /// What mpv said of the file as it loaded (`crate::queue::FIRST_VALUES`).
    first: BTreeMap<&'static str, String>,
}

impl PlayerModel {
    #[must_use]
    pub fn new() -> Self {
        Self {
            values: vec![None; PropertyId::ALL.len()],
            ..Self::default()
        }
    }

    /// The file's tracks as mpv last reported them.
    #[must_use]
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// The file's chapters as mpv last reported them.
    #[must_use]
    pub fn chapters(&self) -> &[Chapter] {
        &self.chapters
    }

    /// What mpv said of property `name` as the file loaded, for the handling
    /// of its `FileLoaded` event: later the value may be another.
    #[must_use]
    pub fn first_value(&self, name: &str) -> Option<&str> {
        self.first.get(name).map(String::as_str)
    }

    pub(crate) fn set_first_values(&mut self, values: BTreeMap<&'static str, String>) {
        self.first = values;
    }

    /// The file that is open, from its `FileLoaded` to its `EndFile` event
    /// (unlike the `path` property, it is never ahead of or behind the
    /// events).
    #[must_use]
    pub fn loaded_path(&self) -> Option<&str> {
        self.loaded_path.as_deref()
    }

    /// Replaces the loaded path, returning the previous one. The engine sets
    /// it from its events; previews and tests set it directly.
    pub fn set_loaded_path(&mut self, path: Option<String>) -> Option<String> {
        std::mem::replace(&mut self.loaded_path, path)
    }

    /// Stores a value; returns true if it differs from the previous one.
    pub fn set(&mut self, id: PropertyId, value: Option<Value>) -> bool {
        let slot = &mut self.values[id as usize];
        if *slot == value {
            return false;
        }
        *slot = value;
        match id {
            PropertyId::TrackList => {
                self.tracks = self.text(id).map(parse_tracks).unwrap_or_default();
            }
            PropertyId::ChapterList => {
                self.chapters = self.text(id).map(parse_chapters).unwrap_or_default();
            }
            _ => {}
        }
        true
    }

    #[must_use]
    pub fn value(&self, id: PropertyId) -> Option<&Value> {
        self.values.get(id as usize).and_then(Option::as_ref)
    }

    #[must_use]
    pub fn flag(&self, id: PropertyId) -> Option<bool> {
        match self.value(id) {
            Some(Value::Flag(value)) => Some(*value),
            _ => None,
        }
    }

    #[must_use]
    pub fn int(&self, id: PropertyId) -> Option<i64> {
        match self.value(id) {
            Some(Value::Int(value)) => Some(*value),
            _ => None,
        }
    }

    #[must_use]
    pub fn double(&self, id: PropertyId) -> Option<f64> {
        match self.value(id) {
            Some(Value::Double(value)) => Some(*value),
            _ => None,
        }
    }

    #[must_use]
    pub fn text(&self, id: PropertyId) -> Option<&str> {
        match self.value(id) {
            Some(Value::Text(value)) => Some(value),
            _ => None,
        }
    }

    /// True while a file is loaded, not paused and not stopped at its end
    /// (with `keep-open`, mpv stays on the last frame without setting
    /// `pause`).
    #[must_use]
    pub fn playing(&self) -> bool {
        self.flag(PropertyId::IdleActive) == Some(false)
            && self.flag(PropertyId::Pause) == Some(false)
            && self.flag(PropertyId::EofReached) != Some(true)
    }

    /// True while a file is loaded (playing or paused).
    #[must_use]
    pub fn media_loaded(&self) -> bool {
        self.flag(PropertyId::IdleActive) == Some(false) && self.text(PropertyId::Path).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_userdata() {
        for (index, &id) in PropertyId::ALL.iter().enumerate() {
            assert_eq!(id as usize, index);
            assert_eq!(PropertyId::from_userdata(id as u64), Some(id));
        }
        assert_eq!(
            PropertyId::from_userdata(PropertyId::ALL.len() as u64),
            None
        );
        assert!(PropertyId::ALL.len() <= 128, "Changes is a 128-bit set");
    }

    #[test]
    fn every_property_has_a_bit_in_the_change_set() {
        assert!(
            PropertyId::ALL.len() <= 128,
            "{} properties",
            PropertyId::ALL.len()
        );
    }

    #[test]
    fn changes_track_ids() {
        let mut changes = Changes::default();
        assert!(changes.is_empty());
        changes.insert(PropertyId::TimePos);
        assert!(changes.contains(PropertyId::TimePos));
        assert!(!changes.contains(PropertyId::Duration));
        assert!(changes.any(&[PropertyId::Duration, PropertyId::TimePos]));
    }

    #[test]
    fn set_reports_differences() {
        let mut model = PlayerModel::new();
        assert!(model.set(PropertyId::Pause, Some(Value::Flag(true))));
        assert!(!model.set(PropertyId::Pause, Some(Value::Flag(true))));
        assert_eq!(model.flag(PropertyId::Pause), Some(true));
        assert!(model.set(PropertyId::Pause, None));
        assert_eq!(model.flag(PropertyId::Pause), None);
    }

    #[test]
    fn playing_needs_a_loaded_unpaused_file() {
        let mut model = PlayerModel::new();
        assert!(!model.playing());
        model.set(PropertyId::IdleActive, Some(Value::Flag(false)));
        model.set(PropertyId::Pause, Some(Value::Flag(false)));
        model.set(PropertyId::Path, Some(Value::Text("a.mkv".into())));
        assert!(model.playing());
        assert!(model.media_loaded());
        model.set(PropertyId::EofReached, Some(Value::Flag(true)));
        assert!(!model.playing());
        model.set(PropertyId::EofReached, Some(Value::Flag(false)));
        model.set(PropertyId::Pause, Some(Value::Flag(true)));
        assert!(!model.playing());
        assert!(model.media_loaded());
    }
}
