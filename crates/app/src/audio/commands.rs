//! The Audio menu's commands (M10) and the audio options mpv takes from
//! RVP's settings: the output, the volume methods, the effects' switches,
//! the sync, the time stretching and recording.
//!
//! * The wave volume is mpv's `ao-volume` (the stream's volume in the
//!   system's mixer, WASAPI's session or PipeWire's stream); the master
//!   volume is the output device's, which only the window can change
//!   ([`UiRequest::SystemVolume`]).
//! * Recording records what RVP plays, after its chain, through the
//!   system ([`UiRequest::Record`]): Windows' process loopback.
//! * The sync is mpv's `audio-delay`. "Never keep" sets the default sync at
//!   every file, "whole runtime" leaves it, "always" also keeps it in the
//!   settings for the next start.

use std::path::PathBuf;
use std::time::Instant;

use rvp_engine::{Engine, EngineEvent, PropertyId, Seek, Value};

use crate::action::AfterPlayback;
use crate::app::Place;
use crate::app::{App, UiRequest};
use crate::audio::second::Second;
use crate::audio::{
    OutputMode, SampleFormat, Selection, StereoChannel, Stretch, SyncKeep, VolumeMethod,
};
use crate::settings::Settings;

/// A change of the system's volume, which the window makes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SystemVolume {
    /// The output device's volume by this many percent.
    MasterStep(f64),
    /// The output device's volume at this fraction (0 to 1).
    MasterSet(f64),
    MasterMute,
}

/// A recording to start or stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Start(PathBuf),
    Stop,
}

/// One of the Audio menu's commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AudioCommand {
    Channel(StereoChannel),
    SwapChannels,
    Crystality,
    NoiseReduction,
    Freeverb,
    VoiceRemoval,
    VoiceEmphasis,
    Crossfeed,
    Method(VolumeMethod),
    ChannelVolumes,
    MasterUp,
    MasterDown,
    Preamp,
    PreampUp,
    PreampDown,
    SystemMasterUp,
    SystemMasterDown,
    SystemMasterMute,
    SystemWaveUp,
    SystemWaveDown,
    SystemWaveMute,
    SyncDialog,
    Keep(SyncKeep),
    Stretch(Stretch),
    StretchingDown,
    StretchingUp,
    StretchingOff,
    RecordDialog,
    RecordToggle,
    RecordFolderDialog,
    OpenRecordFolder,
    RecordInMediaFolder,
}

/// A step of the individual volume's master and of the pre-amplifier, dB.
const GAIN_STEP: f64 = 1.0;

/// The audio track of the highest quality ("Prefer highest quality
/// ones"): the most channels, then the highest sample rate, then the
/// highest bitrate; the first of equals. `None` with fewer than two.
fn best_quality(tracks: &[rvp_engine::Track]) -> Option<i64> {
    if tracks.len() < 2 {
        return None;
    }
    let mut best: Option<&rvp_engine::Track> = None;
    for track in tracks {
        let key = |t: &rvp_engine::Track| {
            (
                t.channels.unwrap_or(0),
                t.sample_rate.unwrap_or(0),
                t.bitrate.unwrap_or(0),
            )
        };
        if best.is_none_or(|current| key(track) > key(current)) {
            best = Some(track);
        }
    }
    best.map(|track| track.id)
}

/// Whether audio settings that RVP's filter chain is built from changed.
fn chain_settings_changed(new: &crate::audio::Audio, previous: &crate::audio::Audio) -> bool {
    new.mixer != previous.mixer
        || new.lfe_redirect != previous.lfe_redirect
        || new.virtualizer != previous.virtualizer
        || new.channel_volumes != previous.channel_volumes
        || new.preamp != previous.preamp
        || new.crystality != previous.crystality
        || new.noise_reduction != previous.noise_reduction
        || new.freeverb != previous.freeverb
        || new.crossfeed != previous.crossfeed
        || (new.voice_removal, new.voice_emphasis, new.swap_channels)
            != (
                previous.voice_removal,
                previous.voice_emphasis,
                previous.swap_channels,
            )
        || new.stretch != previous.stretch
        || new.output_mode != previous.output_mode
        || new.ac3_bitrate != previous.ac3_bitrate
}

/// The playing audio track's sample rate as its demuxer reports it.
fn source_rate(engine: &Engine) -> Option<u32> {
    engine
        .get_int("current-tracks/audio/demux-samplerate")
        .and_then(|rate| u32::try_from(rate).ok())
}

/// "Audio Stretching"'s range in percent from 100: 50 % to 200 %
/// (PotPlayer's limits are unknown).
const STRETCHING_RANGE: (i32, i32) = (-50, 100);

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

impl App {
    /// mpv's options for the audio settings, at start: only those that
    /// differ from mpv's defaults (mpv refuses `audio-format=no`, its own
    /// default).
    #[must_use]
    pub fn audio_options(&self) -> Vec<(String, String)> {
        let audio = &self.settings.audio;
        let mut options: Vec<(&str, String)> = Vec::new();
        if audio.exclusive {
            options.push(("audio-exclusive", "yes".to_owned()));
        }
        let spdif = audio.spdif(None);
        if !spdif.is_empty() {
            options.push(("audio-spdif", spdif));
        }
        if audio.sample_format != SampleFormat::Same {
            options.push(("audio-format", audio.sample_format.mpv().to_owned()));
        }
        if audio.sample_format == SampleFormat::S16Dither {
            options.push(("audio-swresample-o", "dither_method=triangular".to_owned()));
        }
        // Each file then gets the rate its source asks for (`audio_file_loaded`).
        if audio.sample_rate != 0 {
            options.push(("audio-samplerate", audio.output_rate(None).to_string()));
        }
        if audio.resample_quality != crate::audio::ResampleQuality::Normal {
            let (filter_size, phase_shift) = audio.resample_quality.mpv();
            options.push(("audio-resample-filter-size", filter_size.to_string()));
            options.push(("audio-resample-phase-shift", phase_shift.to_string()));
        }
        if audio.stretch == Stretch::Pitch {
            options.push(("audio-pitch-correction", "no".to_owned()));
        }
        let delay = match audio.sync_keep {
            SyncKeep::Always => audio.kept_delay,
            SyncKeep::Never | SyncKeep::Runtime => audio.default_delay / 1000.0,
        };
        if delay.abs() > 1e-9 {
            options.push(("audio-delay", format!("{delay:.3}")));
        }
        if audio.selection != Selection::Default && !audio.languages.trim().is_empty() {
            options.push(("alang", audio.languages.trim().to_owned()));
        }
        options
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect()
    }

    /// A file loaded: what the chain needs to know about its audio, the
    /// options that depend on it, and the sync it starts with.
    pub(crate) fn audio_file_loaded(&mut self, engine: &Engine) {
        let first = |name: &str| self.model.first_value(name);
        let codec = first("current-tracks/audio/codec").map(str::to_owned);
        let layout = first("current-tracks/audio/demux-channels");
        let count = first("current-tracks/audio/demux-channel-count")
            .and_then(|count| count.parse::<u32>().ok());
        let rate = first("current-tracks/audio/demux-samplerate")
            .and_then(|rate| rate.parse::<u32>().ok());
        let video = first("current-tracks/video/codec").is_some()
            && first("current-tracks/video/albumart") != Some("yes");
        let source = crate::audio::chain::Source {
            codec,
            channels: layout
                .map(crate::speakers::layout_channels)
                .unwrap_or_default(),
            video,
        };
        let audio = &self.settings.audio;
        let set = |name: &str, value: &str| {
            if let Err(error) = engine.post_text(name, value) {
                crate::log::report(
                    crate::log::Level::Warning,
                    &format!("cannot set {name}: {error}"),
                );
            }
        };
        set("audio-spdif", &audio.spdif(count));
        if audio.sample_rate != 0 {
            set("audio-samplerate", &audio.output_rate(rate).to_string());
        }
        // Pass-through goes to its own device when one is chosen.
        let passes = audio.output_mode == OutputMode::Passthrough
            && !audio.passthrough_device.is_empty()
            && !audio.spdif(count).is_empty()
            && source.codec.as_deref().is_some_and(|codec| {
                audio
                    .passthrough_codecs
                    .split(',')
                    .any(|wanted| wanted.trim().split('-').next() == Some(codec))
            });
        let device = if passes {
            audio.passthrough_device.clone()
        } else {
            self.settings.audio_device.clone()
        };
        set("audio-device", &device);
        if audio.sync_keep == SyncKeep::Never {
            set(
                "audio-delay",
                &format!("{:.3}", audio.default_delay / 1000.0),
            );
        }
        if audio.volume_method == VolumeMethod::Master && audio.wave_to_max {
            set("ao-volume", "100");
        }
        self.choose_audio_track(engine);
        if source != self.audio_source {
            self.audio_source = source;
            self.apply_audio_chain(engine);
        }
    }

    /// The audio track a file starts with: the one chosen in it before
    /// ("Remember audio track selections"), else the preferred stream when
    /// no preferred language matches; subtitles off for the languages the
    /// settings name.
    fn choose_audio_track(&mut self, engine: &Engine) {
        let audio = &self.settings.audio;
        let tracks: Vec<rvp_engine::Track> = self
            .model
            .tracks()
            .iter()
            .filter(|track| track.kind == rvp_engine::TrackKind::Audio)
            .cloned()
            .collect();
        let remembered = audio
            .remember_tracks
            .then(|| {
                self.model
                    .loaded_path()
                    .and_then(|path| self.store().audio_track(path))
            })
            .flatten()
            .filter(|id| tracks.iter().any(|track| track.id == *id));
        let languages: Vec<String> = audio
            .languages
            .split(',')
            .map(|language| language.trim().to_ascii_lowercase())
            .filter(|language| !language.is_empty())
            .collect();
        let language_matches = tracks.iter().any(|track| {
            track
                .language
                .as_deref()
                .is_some_and(|language| languages.contains(&language.to_ascii_lowercase()))
        });
        let preferred = i64::from(audio.preferred_stream);
        let preferred = (preferred > 0 && tracks.iter().any(|track| track.id == preferred))
            .then_some(preferred);
        let rule = match audio.selection {
            Selection::Languages => preferred.filter(|_| !language_matches),
            Selection::Stream => preferred,
            Selection::Quality => best_quality(&tracks),
            Selection::Default => None,
        };
        let chosen = remembered.or(rule);
        if let Some(id) = chosen {
            self.audio_output.chosen(id);
            drop(engine.post_text("aid", &id.to_string()));
        }
        let off: Vec<String> = audio
            .subtitles_off
            .split(',')
            .map(|language| language.trim().to_ascii_lowercase())
            .filter(|language| !language.is_empty())
            .collect();
        if !off.is_empty() {
            let playing = tracks
                .iter()
                .find(|track| chosen.map_or(track.selected, |id| track.id == id));
            if playing
                .and_then(|track| track.language.as_deref())
                .is_some_and(|language| off.contains(&language.to_ascii_lowercase()))
            {
                drop(engine.post_text("sid", "no"));
            }
        }
    }

    /// An audio track was chosen in the file that plays.
    pub(crate) fn audio_track_chosen(&mut self, id: i64) {
        self.audio_output.chosen(id);
        if self.settings.audio.remember_tracks
            && let Some(path) = self.model.loaded_path().map(str::to_owned)
        {
            self.store_mut().set_audio_track(&path, id);
        }
    }

    /// Whether an audio command's menu entry is checked.
    #[must_use]
    pub fn audio_checked(&self, command: AudioCommand) -> Option<bool> {
        let audio = &self.settings.audio;
        Some(match command {
            AudioCommand::Channel(channel) => self.session.stereo_channel == channel,
            AudioCommand::SwapChannels => audio.swap_channels,
            AudioCommand::Crystality => audio.crystality.enabled,
            AudioCommand::NoiseReduction => audio.noise_reduction.enabled,
            AudioCommand::Freeverb => audio.freeverb.enabled,
            AudioCommand::VoiceRemoval => audio.voice_removal,
            AudioCommand::VoiceEmphasis => audio.voice_emphasis,
            AudioCommand::Crossfeed => audio.crossfeed.enabled,
            AudioCommand::Method(method) => audio.volume_method == method,
            AudioCommand::ChannelVolumes => audio.channel_volumes.enabled,
            AudioCommand::Preamp => audio.preamp.enabled,
            AudioCommand::Keep(keep) => audio.sync_keep == keep,
            AudioCommand::Stretch(stretch) => audio.stretch == stretch,
            AudioCommand::RecordToggle => self.session.recording.is_some(),
            AudioCommand::RecordInMediaFolder => audio.recording.in_media_folder,
            _ => return None,
        })
    }

    /// Carries out an audio command.
    pub fn audio_command(&mut self, engine: &Engine, command: AudioCommand) -> Option<UiRequest> {
        match command {
            AudioCommand::Channel(_)
            | AudioCommand::SwapChannels
            | AudioCommand::Crystality
            | AudioCommand::NoiseReduction
            | AudioCommand::Freeverb
            | AudioCommand::VoiceRemoval
            | AudioCommand::VoiceEmphasis
            | AudioCommand::Crossfeed => Some(self.effect_command(engine, command)),
            AudioCommand::SyncDialog | AudioCommand::Keep(_) | AudioCommand::Stretch(_) => {
                Some(self.sync_command(engine, command))
            }
            AudioCommand::StretchingDown
            | AudioCommand::StretchingUp
            | AudioCommand::StretchingOff => Some(self.stretching_command(engine, command)),
            AudioCommand::RecordDialog
            | AudioCommand::RecordToggle
            | AudioCommand::RecordFolderDialog
            | AudioCommand::OpenRecordFolder
            | AudioCommand::RecordInMediaFolder => Some(self.record_command(command)),
            _ => self.volume_command(engine, command),
        }
    }

    /// The channels and the effects.
    fn effect_command(&mut self, engine: &Engine, command: AudioCommand) -> UiRequest {
        match command {
            AudioCommand::Channel(channel) => {
                self.session.stereo_channel = channel;
                self.audio_chain_changed(engine);
                UiRequest::Osd(format!(
                    "Audio channel: {}",
                    match channel {
                        StereoChannel::Both => "Both",
                        StereoChannel::Left => "Left",
                        StereoChannel::Right => "Right",
                    }
                ))
            }
            AudioCommand::SwapChannels => {
                self.toggle_audio(engine, "Swap Stereo Channels", |a| &mut a.swap_channels)
            }
            AudioCommand::Crystality => {
                self.toggle_audio(engine, "Crystality", |a| &mut a.crystality.enabled)
            }
            AudioCommand::NoiseReduction => self.toggle_audio(engine, "Noise Reduction", |a| {
                &mut a.noise_reduction.enabled
            }),
            AudioCommand::Freeverb => {
                self.toggle_audio(engine, "Freeverb", |a| &mut a.freeverb.enabled)
            }
            AudioCommand::VoiceRemoval => {
                self.toggle_audio(engine, "Voice Removal", |a| &mut a.voice_removal)
            }
            AudioCommand::VoiceEmphasis => {
                self.toggle_audio(engine, "Voice Emphasis", |a| &mut a.voice_emphasis)
            }
            _ => self.toggle_audio(engine, "Crossfeed", |a| &mut a.crossfeed.enabled),
        }
    }

    /// The volume methods, the individual volume, the pre-amplifier and
    /// the system's volume.
    fn volume_command(&mut self, engine: &Engine, command: AudioCommand) -> Option<UiRequest> {
        let notice = |text: String| Some(UiRequest::Osd(text));
        match command {
            AudioCommand::Method(method) => {
                self.settings.audio.volume_method = method;
                self.save_settings();
                notice(
                    match method {
                        VolumeMethod::Player => "Volume: RVP's own",
                        VolumeMethod::Wave => "Volume: the system's wave volume",
                        VolumeMethod::Master => "Volume: the system's master volume",
                    }
                    .to_owned(),
                )
            }
            AudioCommand::ChannelVolumes => {
                Some(self.toggle_audio(engine, "Individual volume control", |a| {
                    &mut a.channel_volumes.enabled
                }))
            }
            AudioCommand::MasterUp | AudioCommand::MasterDown => {
                let step = if command == AudioCommand::MasterUp {
                    GAIN_STEP
                } else {
                    -GAIN_STEP
                };
                let volumes = &mut self.settings.audio.channel_volumes;
                volumes.master = (volumes.master + step).clamp(-40.0, 12.0);
                volumes.enabled = true;
                let master = volumes.master;
                self.audio_chain_changed(engine);
                self.save_settings();
                notice(format!("Master volume: {master:+.0} dB"))
            }
            AudioCommand::Preamp => Some(self.toggle_audio(
                engine,
                "Pre-amplify AC3/DTS Volume to proper level",
                |a| &mut a.preamp.enabled,
            )),
            AudioCommand::PreampUp | AudioCommand::PreampDown => {
                let step = if command == AudioCommand::PreampUp {
                    GAIN_STEP
                } else {
                    -GAIN_STEP
                };
                let preamp = &mut self.settings.audio.preamp;
                preamp.gain = (preamp.gain + step).clamp(0.0, 20.0);
                preamp.enabled = true;
                let gain = preamp.gain;
                self.audio_chain_changed(engine);
                self.save_settings();
                notice(format!("PreAmp: {gain:+.0} dB"))
            }
            AudioCommand::SystemMasterUp => Some(UiRequest::SystemVolume(
                SystemVolume::MasterStep(self.settings.volume_step),
            )),
            AudioCommand::SystemMasterDown => Some(UiRequest::SystemVolume(
                SystemVolume::MasterStep(-self.settings.volume_step),
            )),
            AudioCommand::SystemMasterMute => {
                Some(UiRequest::SystemVolume(SystemVolume::MasterMute))
            }
            AudioCommand::SystemWaveUp => change_wave(engine, self.settings.volume_step),
            AudioCommand::SystemWaveDown => change_wave(engine, -self.settings.volume_step),
            AudioCommand::SystemWaveMute => {
                let mute = engine.get_text("ao-mute").as_deref() != Some("yes");
                engine.set_flag("ao-mute", mute).ok().and_then(|()| {
                    notice(format!("Wave volume: {}", if mute { "mute" } else { "on" }))
                })
            }
            _ => None,
        }
    }

    /// The sync and the time stretching.
    fn sync_command(&mut self, engine: &Engine, command: AudioCommand) -> UiRequest {
        match command {
            AudioCommand::Keep(keep) => {
                self.settings.audio.sync_keep = keep;
                if keep == SyncKeep::Always {
                    self.settings.audio.kept_delay =
                        self.model.double(PropertyId::AudioDelay).unwrap_or(0.0);
                }
                self.save_settings();
                UiRequest::Osd(
                    match keep {
                        SyncKeep::Never => "Audio sync changes: not kept",
                        SyncKeep::Runtime => "Audio sync changes: kept until RVP exits",
                        SyncKeep::Always => "Audio sync changes: always kept",
                    }
                    .to_owned(),
                )
            }
            AudioCommand::Stretch(stretch) => {
                self.settings.audio.stretch = stretch;
                drop(engine.post_flag("audio-pitch-correction", stretch != Stretch::Pitch));
                self.audio_chain_changed(engine);
                self.save_settings();
                UiRequest::Osd(
                    match stretch {
                        Stretch::HighQuality => "Audio time stretching: high quality",
                        Stretch::DefaultQuality => "Audio time stretching: default quality",
                        Stretch::Pitch => "Audio pitch shifting",
                    }
                    .to_owned(),
                )
            }
            _ => {
                UiRequest::AudioSyncDialog(self.model.double(PropertyId::AudioDelay).unwrap_or(0.0))
            }
        }
    }

    /// "Audio Stretching": PotPlayer's raises or lowers the pitch by 1 %
    /// at a time and keeps the speed (goal L's host session: at 110 % a
    /// 1 kHz tone played at 1.1 kHz, its timing unchanged). RVP's is
    /// rubberband's pitch in its tempo filter's place
    /// ([`crate::audio::chain::build`]); a change of pitch goes to the
    /// running filter, a change to or from 100 % builds the chain again.
    fn stretching_command(&mut self, engine: &Engine, command: AudioCommand) -> UiRequest {
        let before = self.session.audio_stretching;
        let after = match command {
            AudioCommand::StretchingDown => (before - 1).max(STRETCHING_RANGE.0),
            AudioCommand::StretchingUp => (before + 1).min(STRETCHING_RANGE.1),
            _ => 0,
        };
        self.session.audio_stretching = after;
        // A chain that waits for the next file takes the new pitch then.
        if before != 0 && after != 0 && !self.chain_pending {
            let pitch = format!("{:.4}", crate::audio::chain::stretching_pitch(after));
            let arguments = [crate::normalizer::TEMPO_LABEL, "set-pitch", &pitch];
            if let Some(second) = &self.second {
                drop(second.engine().command("af-command", &arguments));
            }
            if engine.command("af-command", &arguments).is_err() {
                self.audio_chain_changed(engine);
            }
        } else if before != after {
            self.audio_chain_changed(engine);
            // A libmpv built without rubberband refuses the chain: say so
            // and leave the pitch as it is.
            if after != 0
                && !self.chain_pending
                && !engine
                    .get_text("af")
                    .is_some_and(|af| af.contains("@rvptempo:rubberband"))
            {
                self.session.audio_stretching = 0;
                return UiRequest::Osd(
                    "Audio Stretching: this libmpv has no rubberband".to_owned(),
                );
            }
        }
        UiRequest::Osd(format!("Audio Stretching : {}%", 100 + after))
    }

    /// Audio recording.
    fn record_command(&mut self, command: AudioCommand) -> UiRequest {
        match command {
            AudioCommand::RecordDialog => UiRequest::RecordDialog(self.recording_path()),
            AudioCommand::RecordToggle => {
                if self.session.recording.is_some() {
                    self.session.recording = None;
                    UiRequest::Record(Record::Stop)
                } else {
                    let path = self.recording_path();
                    self.session.recording = Some(path.clone());
                    UiRequest::Record(Record::Start(path))
                }
            }
            AudioCommand::RecordFolderDialog => UiRequest::RecordFolderDialog,
            AudioCommand::OpenRecordFolder => {
                let folder = self.recording_folder();
                drop(std::fs::create_dir_all(&folder));
                UiRequest::OpenExternal(folder)
            }
            _ => {
                let recording = &mut self.settings.audio.recording;
                recording.in_media_folder = !recording.in_media_folder;
                let on = recording.in_media_folder;
                self.save_settings();
                UiRequest::Osd(format!(
                    "Store recorded audios into play folders: {}",
                    on_off(on)
                ))
            }
        }
    }

    /// Switches a setting of `settings.audio` and rebuilds the chain.
    fn toggle_audio(
        &mut self,
        engine: &Engine,
        name: &str,
        flag: impl Fn(&mut crate::audio::Audio) -> &mut bool,
    ) -> UiRequest {
        let slot = flag(&mut self.settings.audio);
        *slot = !*slot;
        let on = *slot;
        self.audio_chain_changed(engine);
        self.save_settings();
        UiRequest::Osd(format!("{name}: {}", on_off(on)))
    }

    /// The volume step, faster while a volume key is held ("Accelerate
    /// control speed"): repeats within 250 ms grow the step up to fivefold.
    pub(crate) fn volume_step_now(&mut self) -> f64 {
        let step = self.settings.volume_step;
        if !self.settings.audio.accelerate {
            return step;
        }
        let now = Instant::now();
        let repeated = self
            .session
            .last_volume_key
            .is_some_and(|last| now.saturating_duration_since(last).as_millis() < 250);
        self.session.volume_acceleration = if repeated {
            (self.session.volume_acceleration * 1.25).min(5.0)
        } else {
            1.0
        };
        self.session.last_volume_key = Some(now);
        step * self.session.volume_acceleration
    }

    /// Where recordings go: next to the media when asked and possible,
    /// else the recording folder.
    #[must_use]
    pub fn recording_folder(&self) -> PathBuf {
        let recording = &self.settings.audio.recording;
        if recording.in_media_folder
            && let Some(path) = self.model.loaded_path()
            && let Some(parent) = std::path::Path::new(path).parent()
            && parent.is_dir()
        {
            return parent.to_path_buf();
        }
        recording
            .folder
            .clone()
            .unwrap_or_else(|| dirs_music().join("RVP"))
    }

    /// A new recording's file: the media's name and the time.
    #[must_use]
    pub fn recording_path(&self) -> PathBuf {
        let stem = self
            .model
            .loaded_path()
            .and_then(|path| std::path::Path::new(path).file_stem())
            .map_or_else(
                || "RVP".to_owned(),
                |stem| stem.to_string_lossy().into_owned(),
            );
        let seconds = self.model.double(PropertyId::TimePos).unwrap_or(0.0);
        // Positions are far below 2^63 seconds.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = seconds.max(0.0) as u64;
        let mut path = self.recording_folder().join(format!(
            "{stem} {:02}.{:02}.{:02}.wav",
            whole / 3600,
            whole / 60 % 60,
            whole % 60
        ));
        let mut n = 2;
        while path.exists() {
            path.set_file_name(format!(
                "{stem} {:02}.{:02}.{:02} ({n}).wav",
                whole / 3600,
                whole / 60 % 60,
                whole % 60
            ));
            n += 1;
        }
        path
    }

    /// A recording stopped, or could not start (the window reports it).
    pub fn recording_stopped(&mut self) {
        self.session.recording = None;
    }

    /// A recording started into `path`.
    pub fn recording_started(&mut self, path: PathBuf) {
        self.session.recording = Some(path);
    }

    /// Sets the folder audio recordings go to.
    pub fn set_record_folder(&mut self, folder: &std::path::Path) {
        self.settings.audio.recording.folder = Some(folder.to_path_buf());
        self.save_settings();
    }

    /// Sets the audio sync from the Adjust Audio Sync dialog (seconds).
    pub fn set_audio_delay(&mut self, engine: &Engine, seconds: f64) -> Option<UiRequest> {
        let seconds = seconds.clamp(-10.0, 10.0);
        engine
            .post_known(
                &mut self.model,
                PropertyId::AudioDelay,
                Value::Double(seconds),
            )
            .ok()?;
        self.audio_delay_changed(seconds);
        Some(UiRequest::Osd(format!(
            "Audio sync: {}",
            crate::commands::signed_seconds(seconds)
        )))
    }

    /// An audio sync change: "always keep" stores it for the next start.
    pub(crate) fn audio_delay_changed(&mut self, seconds: f64) {
        if self.settings.audio.sync_keep == SyncKeep::Always {
            self.settings.audio.kept_delay = seconds;
            self.save_settings();
        }
    }

    /// The audio part of `App::apply_settings`: mpv's options and the
    /// chain.
    pub(crate) fn apply_audio_settings(
        &mut self,
        engine: &Engine,
        old: &Settings,
        notes: &mut Vec<String>,
    ) {
        let (new, previous) = (&self.settings.audio, &old.audio);
        let mut set = |name: &str, value: &str| {
            if let Err(error) = engine.set_text(name, value) {
                notes.push(format!("cannot set {name}: {error}"));
            }
        };
        if new.exclusive != previous.exclusive {
            set("audio-exclusive", if new.exclusive { "yes" } else { "no" });
        }
        let count = self
            .audio_source
            .channels
            .len()
            .try_into()
            .ok()
            .filter(|count: &u32| *count > 0);
        if new.spdif(count) != previous.spdif(count) {
            set("audio-spdif", &new.spdif(count));
        }
        // mpv takes no value for its own choice back.
        let format_waits =
            new.sample_format != previous.sample_format && new.sample_format == SampleFormat::Same;
        if new.sample_format != previous.sample_format {
            if !format_waits {
                set("audio-format", new.sample_format.mpv());
            }
            set(
                "audio-swresample-o",
                if new.sample_format == SampleFormat::S16Dither {
                    "dither_method=triangular"
                } else {
                    ""
                },
            );
        }
        if (new.sample_rate, new.resample_when, new.resample_limit)
            != (
                previous.sample_rate,
                previous.resample_when,
                previous.resample_limit,
            )
        {
            set(
                "audio-samplerate",
                &new.output_rate(source_rate(engine)).to_string(),
            );
        }
        if new.resample_quality != previous.resample_quality {
            let (size, shift) = new.resample_quality.mpv();
            set("audio-resample-filter-size", &size.to_string());
            set("audio-resample-phase-shift", &shift.to_string());
        }
        if new.stretch != previous.stretch {
            set(
                "audio-pitch-correction",
                if new.stretch == Stretch::Pitch {
                    "no"
                } else {
                    "yes"
                },
            );
        }
        if (&new.languages, new.selection) != (&previous.languages, previous.selection) {
            set(
                "alang",
                if new.selection == Selection::Default {
                    ""
                } else {
                    new.languages.trim()
                },
            );
        }
        let second_device = new.second_device != previous.second_device;
        let second_options = new.stretch != previous.stretch;
        if format_waits {
            notes.push("The output format goes back to the device's at the next start".to_owned());
        }
        let chain = chain_settings_changed(new, previous)
            || self.settings.equalizer.superequalizer != old.equalizer.superequalizer
            || self.settings.normalizer.video_only != old.normalizer.video_only;
        if second_device {
            self.second_device_changed(engine);
        } else if second_options {
            self.update_second_options();
        }
        if chain {
            self.audio_chain_changed(engine);
        }
    }
}

impl App {
    /// Reads mpv's audio devices (`audio-device-list`) for the menus.
    pub fn read_audio_devices(&mut self, engine: &Engine) {
        if let Some(serde_json::Value::Array(list)) = engine.get_json("audio-device-list") {
            self.audio_devices = list
                .iter()
                .filter_map(|device| {
                    Some(crate::menu::Device {
                        name: device.get("name")?.as_str()?.to_owned(),
                        description: device
                            .get("description")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect();
        }
    }

    /// Carries out a choice of the Audio menu's output lists.
    pub fn audio_choice(
        &mut self,
        engine: &Engine,
        choice: crate::menu::AudioChoice,
    ) -> Option<UiRequest> {
        use crate::menu::AudioChoice;
        let device = |index: usize| {
            index
                .checked_sub(1)
                .and_then(|index| self.audio_devices.get(index))
                .map(|device| (device.name.clone(), device.description.clone()))
        };
        let text = match choice {
            AudioChoice::Device(index) => {
                let (name, description) =
                    device(index).unwrap_or_else(|| ("auto".to_owned(), "Auto select".to_owned()));
                self.settings.audio_device.clone_from(&name);
                drop(engine.post_text("audio-device", &name));
                format!("Audio Renderer: {description}")
            }
            AudioChoice::PassthroughDevice(index) => {
                let (name, description) = device(index)
                    .unwrap_or_else(|| (String::new(), "Default Audio Device".to_owned()));
                self.settings.audio.passthrough_device = name;
                format!("Pass-through Renderer: {description}")
            }
            AudioChoice::SecondDevice(index) => {
                let (name, description) =
                    device(index).unwrap_or_else(|| (String::new(), "Disable".to_owned()));
                self.settings.audio.second_device = name;
                format!("2nd Audio Renderer: {description}")
            }
            AudioChoice::Format(index) => {
                let (format, label) = crate::menu::FORMATS.get(index)?;
                self.settings.audio.sample_format = *format;
                if *format != SampleFormat::Same {
                    drop(engine.post_text("audio-format", format.mpv()));
                }
                drop(engine.post_text(
                    "audio-swresample-o",
                    if *format == SampleFormat::S16Dither {
                        "dither_method=triangular"
                    } else {
                        ""
                    },
                ));
                format!("Output Format: {label}")
            }
            AudioChoice::Rate(index) => {
                let rate = *crate::audio::SAMPLE_RATES.get(index)?;
                self.settings.audio.sample_rate = rate;
                drop(engine.post_text("audio-samplerate", &rate.to_string()));
                if rate == 0 {
                    "Sample rate: same as input".to_owned()
                } else {
                    format!("Sample rate: {rate}Hz")
                }
            }
            AudioChoice::Resample(index) => {
                let (quality, label) = crate::menu::QUALITIES.get(index)?;
                self.settings.audio.resample_quality = *quality;
                let (size, shift) = quality.mpv();
                drop(engine.post_text("audio-resample-filter-size", &size.to_string()));
                drop(engine.post_text("audio-resample-phase-shift", &shift.to_string()));
                format!("Resample: {label}")
            }
            AudioChoice::Mode(index) => {
                let (mode, label) = crate::menu::MODES.get(index)?;
                self.settings.audio.output_mode = *mode;
                self.output_mode_changed(engine);
                format!("Output Mode: {label}")
            }
            AudioChoice::PassthroughAny => {
                let audio = &mut self.settings.audio;
                audio.passthrough_min_channels = if audio.passthrough_min_channels.is_some() {
                    None
                } else {
                    Some(3)
                };
                let any = audio.passthrough_min_channels.is_none();
                self.output_mode_changed(engine);
                format!(
                    "Pass-through: {}",
                    if any {
                        "with any source"
                    } else {
                        "with 3 channels or more"
                    }
                )
            }
        };
        if matches!(choice, AudioChoice::SecondDevice(_)) {
            self.second_device_changed(engine);
        }
        self.save_settings();
        Some(UiRequest::Osd(text))
    }

    /// Starts, changes or stops the second audio device's core
    /// (`crate::audio::second`) after `audio.second-device` changed.
    pub(crate) fn second_device_changed(&mut self, engine: &Engine) {
        let wanted = self.settings.audio.second_device.clone();
        let current = self.second.as_ref().map(Second::device);
        if current == Some(wanted.as_str()) || (current.is_none() && wanted.is_empty()) {
            return;
        }
        self.stop_second();
        if wanted.is_empty() {
            return;
        }
        match Second::start(&wanted, &self.second_options()) {
            Ok(second) => {
                if let Some(control) = &self.normalizer {
                    control.follow(Some(second.engine()));
                }
                self.second = Some(second);
                self.apply_audio_chain(engine);
                self.follow_second(engine, &[], Instant::now());
            }
            Err(error) => crate::log::report(
                crate::log::Level::Warning,
                &format!("cannot start the second audio device: {error}"),
            ),
        }
    }

    /// Stops the second device's core; the normalizer's thread lets go of
    /// it first (`normalizer::Control::follow`).
    pub(crate) fn stop_second(&mut self) {
        if let Some(control) = &self.normalizer {
            control.follow(None);
        }
        self.second = None;
    }

    /// The options of the main core's the second core shares: the
    /// speakers and the speed's pitch correction.
    fn second_options(&self) -> Vec<(String, String)> {
        let pitch = if self.settings.audio.stretch == Stretch::Pitch {
            "no"
        } else {
            "yes"
        };
        let mut options = vec![
            ("audio-channels".to_owned(), self.audio_channels()),
            ("audio-pitch-correction".to_owned(), pitch.to_owned()),
        ];
        options.extend(self.second_mpv_options.iter().cloned());
        options
    }

    /// Gives a running second core the main core's shared options again.
    pub(crate) fn update_second_options(&self) {
        if let Some(second) = &self.second {
            for (name, value) in self.second_options() {
                drop(second.engine().set_text(&name, &value));
            }
        }
    }

    /// Another file, or this one from its start, plays after a pause: after
    /// a long one (`crate::audio::output::IDLE`) the output, which mpv keeps
    /// from file to file, is opened again, on the default device of now.
    /// Called before mpv's `pause` changes, or the old output sounds first.
    pub fn reopen_idle_output(&mut self, engine: &Engine, now: Instant) {
        if let Some(paused) = self.audio_output.goes_on(now) {
            self.open_output_again(engine, paused, false);
        }
    }

    /// The file plays on from where it is paused, as
    /// [`App::reopen_idle_output`]; at its very end Play starts it again.
    pub(crate) fn reopen_paused_output(&mut self, engine: &Engine, now: Instant) {
        if self.model.flag(PropertyId::Pause) != Some(true) {
            return;
        }
        self.place.playing = true;
        if self.model.flag(PropertyId::EofReached) == Some(true) {
            self.reopen_idle_output(engine, now);
        } else if let Some(paused) = self.audio_output.goes_on(now) {
            self.open_output_in_place(engine, paused);
        }
    }

    /// mpv's own `pause` as observed: a pause ended by an on-screen
    /// controller's script gets its new output as well.
    fn watch_pause(&mut self, engine: &Engine, now: Instant) {
        // mpv pauses at what it takes for the song's end; the user did not.
        if self.held.is_some_and(|place| place.playing) {
            return;
        }
        if let Some(paused) = self.model.flag(PropertyId::Pause)
            && let Some(paused) = self.audio_output.pause_changed(paused, now)
        {
            self.open_output_in_place(engine, paused);
        }
    }

    /// Not in the last moments of a file, where mpv may then never report
    /// its end (`App::near_end`).
    fn open_output_in_place(&self, engine: &Engine, paused: std::time::Duration) {
        if !self.near_end() {
            self.open_output_again(engine, paused, true);
        }
    }

    /// `ao-reload` throws away the sound mpv had ready: 0.4 to 0.6 s of
    /// silence, or a jump in a file without a picture (measured
    /// 2026-12-23). A file that plays on `in_place` has its track turned
    /// off, which closes the output, and on: mpv reads the sound again from
    /// there, nothing is missing, and the video filters run on. Only a local
    /// file, where reading again always works, and not under a visualization,
    /// whose graph holds the track. Off and on is one step for mpv
    /// (`Engine::reselect_audio`): a song has nothing else to play in
    /// between.
    fn open_output_again(&self, engine: &Engine, paused: std::time::Duration, in_place: bool) {
        // None is open after a stop, nor with audio turned off.
        if self.model.text(PropertyId::CurrentAo).is_none() {
            return;
        }
        crate::log::report(
            crate::log::Level::Info,
            &format!(
                "audio: playback goes on after a pause of {} s; the output is opened again",
                paused.as_secs()
            ),
        );
        let local = self
            .model
            .loaded_path()
            .is_some_and(|path| !path.contains("://"));
        let track = self
            .model
            .int(PropertyId::CurrentAudio)
            .filter(|_| in_place && local && self.visual.graph.is_empty());
        let opened = match track {
            Some(track) => engine.reselect_audio(track),
            None => engine.command("ao-reload", &[]),
        };
        if let Err(error) = opened {
            crate::log::report(
                crate::log::Level::Warning,
                &format!("audio: cannot open the output again: {error}"),
            );
        }
    }

    /// Whether the file stopped because its output went and no other opened:
    /// the sound was all it had to play (see `crate::audio::output`). A film
    /// plays on without its sound, and a track nothing decodes needs no
    /// device.
    fn song_lost_its_sound(engine: &Engine) -> bool {
        engine.get_text("current-ao").is_none()
            && engine.get_text("current-tracks/audio/id").is_none()
            && engine.get_text("options/aid").as_deref() != Some("no")
            && engine.get_text("current-tracks/video/albumart").as_deref() != Some("no")
            && {
                let decoders = engine.get_text("decoder-list").unwrap_or_default();
                engine.tracks().iter().any(|track| {
                    track.kind == rvp_engine::TrackKind::Audio
                        && decodes(&decoders, track.codec.as_deref())
                })
            }
    }

    /// Keeps a song that lost its sound where it was, until
    /// [`App::play_held`] plays it on; false when the file is no such song.
    /// Not when RVP is to exit or the system to turn off after playback:
    /// they do not wait for a device. Chosen while a song waits, they wait
    /// with it, rather than turn the system off at once.
    pub(crate) fn hold_song(
        &mut self,
        engine: &Engine,
        now: Instant,
        requests: &mut Vec<UiRequest>,
    ) -> bool {
        // One that played to its end needs no sound any more.
        let ended = self.model.flag(PropertyId::EofReached) == Some(true)
            && self.end_handled
            && !self.false_end;
        let Some(path) = self.model.loaded_path().map(str::to_owned) else {
            return false;
        };
        if ended
            || crate::disc::play::is_segment(&path)
            || !matches!(
                self.session.after,
                AfterPlayback::Nothing | AfterPlayback::Stay
            )
            || !self.audio_output.may_wait()
            || !Self::song_lost_its_sound(engine)
        {
            return false;
        }
        let place = self.last_place();
        if !self.audio_output.waits() {
            // mpv gave the track up before RVP saw it.
            requests.extend(act_on_output(engine, crate::audio::output::Output::Lost));
        }
        let track = engine
            .tracks()
            .iter()
            .find(|track| track.kind == rvp_engine::TrackKind::Audio)
            .map_or(1, |track| track.id);
        self.audio_output.song_waits(track, &path, now);
        if place.playing {
            // A pause mpv made itself, see `App::watch_pause`.
            let _ = self.audio_output.goes_on(now);
        }
        crate::log::report(
            crate::log::Level::Info,
            &format!(
                "audio: the song waits at {:.1} s for its sound",
                place.at.unwrap_or(0.0)
            ),
        );
        self.held = Some(place);
        // What mpv reports now, and maybe still as the song plays on or
        // another file starts, is not the end's own work.
        self.false_end = true;
        self.end_handled = true;
        true
    }

    /// The song [`App::hold_song`] keeps plays on from its place once its
    /// track has an output again. The place it was held at, or `None` while
    /// it waits.
    pub(crate) fn play_held(&mut self, engine: &Engine) -> Option<Place> {
        let sounds = self.model.int(PropertyId::CurrentAudio).is_some()
            && self.model.text(PropertyId::CurrentAo).is_some()
            && engine.get_text("current-ao").is_some();
        self.held.take_if(|_| sounds)
    }

    /// A song waits no longer when audio was turned off or its decoder is
    /// likely to blame: the end mpv reported counts.
    fn end_song_in_vain(
        &mut self,
        engine: &Engine,
        now: Instant,
        turned_off: impl FnOnce() -> bool,
        requests: &mut Vec<UiRequest>,
    ) {
        if self.held.is_none() {
            return;
        }
        if !self.model.media_loaded() {
            self.held = None;
        } else if turned_off() || !self.audio_output.may_wait() {
            self.held = None;
            self.false_end = false;
            self.end_handled = false;
            self.track_position(engine, now, requests);
        }
    }

    /// The song that waits goes on once its sound is back, or stays paused.
    pub(crate) fn set_held_playing(&mut self, playing: bool, now: Instant) -> bool {
        let Some(place) = &mut self.held else {
            return false;
        };
        place.playing = playing;
        if playing {
            let _ = self.audio_output.goes_on(now);
        } else {
            let _ = self.audio_output.pause_changed(true, now);
        }
        true
    }

    /// A seek from where the song waits, not from where mpv stopped.
    pub(crate) fn seek_from_held(&self, target: Seek) -> Seek {
        match (target, self.held.and_then(|place| place.at)) {
            (Seek::Relative(seconds), Some(at)) => Seek::Absolute((at + seconds).max(0.0)),
            _ => target,
        }
    }

    /// A seek while a song waits: it plays on from there.
    pub(crate) fn move_held(&mut self, target: Seek) {
        let duration = self.model.double(PropertyId::Duration);
        if let Some(place) = &mut self.held {
            let at = match target {
                Seek::Absolute(seconds) => Some(seconds),
                Seek::Relative(_) => None,
                Seek::Fraction(fraction) => duration.map(|duration| fraction * duration),
            };
            place.at = at
                .map(|at| at.clamp(0.0, duration.unwrap_or(f64::MAX).max(0.0)))
                .or(place.at);
        }
    }

    /// Play while a song waits for its sound: tried at once, with a notice
    /// when the system has no device to try.
    pub(crate) fn play_song_that_waits(
        &mut self,
        engine: &Engine,
        now: Instant,
    ) -> Option<UiRequest> {
        self.set_held_playing(true, now);
        let listed = engine
            .get_text("audio-device-list")
            .is_some_and(|list| crate::audio::output::has_device(&list));
        if !listed {
            return Some(UiRequest::Osd(NO_DEVICE.to_owned()));
        }
        self.audio_output
            .try_now(now)
            .and_then(|output| act_on_output(engine, output))
    }

    /// The sound device's loss and return (`crate::audio::output`). While a
    /// track waits for a device, the device list is read every
    /// `output::RETRY` and more (a rare read on the window's thread, besides
    /// mpv's own change of the list). Called with each drain's changes and
    /// from the shell's one-second tick with none: mpv reports nothing
    /// while playback is paused. What the window is to show or do comes back.
    pub fn watch_audio_output(
        &mut self,
        engine: &Engine,
        changes: rvp_engine::Changes,
        events: &[EngineEvent],
        now: Instant,
    ) -> Vec<UiRequest> {
        use crate::audio::output::{Audio, Devices, Output, has_device};
        let turned_off = || engine.get_text("options/aid").as_deref() == Some("no");
        let mut found = Vec::new();
        // Of the file that plays now, not of the one before it.
        let first_restart = events
            .iter()
            .rev()
            .take_while(|event| !matches!(event, EngineEvent::StartFile))
            .any(|event| matches!(event, EngineEvent::PlaybackRestart))
            && self.audio_output.first_restart();
        if first_restart
            || changes.any(&[
                PropertyId::CurrentAudio,
                PropertyId::Aid,
                PropertyId::CurrentAo,
                PropertyId::TrackList,
            ])
        {
            let audio = Audio {
                playing: self.model.int(PropertyId::CurrentAudio),
                asked: self.model.int(PropertyId::Aid),
                output: self.model.text(PropertyId::CurrentAo),
                path: self.model.loaded_path(),
            };
            // Asked of mpv now: the observed values may be older. The
            // file's tracks go with it, as its audio does. But not while
            // the file has no sound or a track is still selected, as when
            // it starts and mpv has not named the track yet: the question
            // would wait for the smoothing's script. A track given up
            // changes the list.
            let sound = |tracks: &[rvp_engine::Track], selected: bool| {
                tracks.iter().any(|track| {
                    track.kind == rvp_engine::TrackKind::Audio && (track.selected || !selected)
                })
            };
            let gave_up = || {
                sound(self.model.tracks(), false)
                    && !sound(self.model.tracks(), true)
                    && !turned_off()
                    && engine.get_text("current-tracks/audio/id").is_none()
                    && sound(&engine.tracks(), false)
            };
            found.extend(self.audio_output.audio(audio, gave_up, now));
        }
        if changes.contains(PropertyId::Pause) {
            self.watch_pause(engine, now);
        }
        if changes.contains(PropertyId::IdleActive)
            && self.model.flag(PropertyId::IdleActive) == Some(true)
        {
            self.audio_output.outputs_unsure();
        }
        let decoded = || {
            engine.get_text("current-ao").is_none()
                && engine.get_text("audio-params/format").is_some()
        };
        found.extend(self.audio_output.stuck(decoded, now));
        let reported = changes.contains(PropertyId::AudioDeviceList);
        if self.audio_output.waits() && (reported || self.audio_output.due(now)) {
            let list = if reported {
                self.model
                    .text(PropertyId::AudioDeviceList)
                    .map(str::to_owned)
            } else {
                engine.get_text("audio-device-list")
            };
            // Turned off since the loss (a controller's script): it stays
            // off.
            if turned_off() {
                self.audio_output.turned_off();
            }
            let devices = Devices {
                listed: list.as_deref().is_some_and(has_device),
                changed: self.audio_output.differs(list.as_deref()) || reported,
            };
            let path = self.model.loaded_path();
            found.extend(self.audio_output.devices(devices, path, now));
        }
        let mut requests = Vec::new();
        // A song that is paused may lose its place without an end.
        if found.contains(&Output::Lost) && self.held.is_none() {
            self.hold_song(engine, now, &mut requests);
        }
        requests.extend(
            found
                .into_iter()
                .filter_map(|output| act_on_output(engine, output))
                .last(),
        );
        self.end_song_in_vain(engine, now, turned_off, &mut requests);
        requests
    }

    /// The second core follows the main core; `events` are what the main
    /// core's last drain brought.
    pub(crate) fn follow_second(&mut self, engine: &Engine, events: &[EngineEvent], now: Instant) {
        let delay = self.settings.audio.second_delay / 1000.0;
        if let Some(second) = self.second.as_mut() {
            second.follow(engine, &self.model, events, delay, now);
        }
    }

    /// The shell's tick: the second core follows while the main core sends
    /// no events (paused, or between files).
    pub fn tick_second(&mut self, engine: &Engine, now: Instant) {
        self.follow_second(engine, &[], now);
    }

    /// The second device's core, while one plays.
    #[must_use]
    pub fn second(&self) -> Option<&Second> {
        self.second.as_ref()
    }

    /// The output mode changed: pass-through for the file that plays, and
    /// the AC3 encoder in the chain.
    fn output_mode_changed(&mut self, engine: &Engine) {
        let count = u32::try_from(self.audio_source.channels.len())
            .ok()
            .filter(|count| *count > 0);
        drop(engine.post_text("audio-spdif", &self.settings.audio.spdif(count)));
        self.audio_chain_changed(engine);
    }
}

/// The wave volume (mpv's `ao-volume`) by `delta` percent.
pub(crate) fn change_wave(engine: &Engine, delta: f64) -> Option<UiRequest> {
    let current = engine.get_double("ao-volume")?;
    let volume = (current + delta).clamp(0.0, 100.0);
    engine
        .set_double("ao-volume", volume)
        .ok()
        .map(|()| UiRequest::Osd(format!("Wave volume: {volume:.0} %")))
}

/// The user's music folder (Linux: `user-dirs.dirs`'s).
fn dirs_music() -> PathBuf {
    crate::storage::user_folder("XDG_MUSIC_DIR", "Music")
}

/// The notice when no sound device is left.
const NO_DEVICE: &str = "Audio: no sound device";

/// Whether mpv's `decoder-list` (its JSON) has a decoder for `codec`; a list
/// that cannot be read says nothing against it.
fn decodes(decoders: &str, codec: Option<&str>) -> bool {
    match serde_json::from_str::<serde_json::Value>(decoders) {
        Ok(serde_json::Value::Array(decoders)) => codec.is_some_and(|codec| {
            decoders.iter().any(|decoder| {
                decoder.get("codec").and_then(serde_json::Value::as_str) == Some(codec)
            })
        }),
        _ => true,
    }
}

/// Says what the watch found and brings the track back; a notice for the
/// window when no device is left.
fn act_on_output(engine: &Engine, output: crate::audio::output::Output) -> Option<UiRequest> {
    use crate::audio::output::Output;
    match output {
        Output::Lost => {
            crate::log::report(
                crate::log::Level::Warning,
                "audio: the sound device went and no other opened; \
                 the sound comes back with a device",
            );
            return Some(UiRequest::Osd(NO_DEVICE.to_owned()));
        }
        Output::Back { track, attempt } => {
            crate::log::report(
                crate::log::Level::Info,
                &format!(
                    "audio: a sound device is listed; audio track {track} again \
                     (try {attempt})"
                ),
            );
            drop(engine.post_text("aid", &track.to_string()));
        }
        Output::Stuck { track } => {
            crate::log::report(
                crate::log::Level::Info,
                &format!(
                    "audio: no output opened as the file started; audio off and \
                     track {track} again"
                ),
            );
            drop(engine.reselect_audio(track));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: i64, channels: i64, sample_rate: i64, bitrate: i64) -> rvp_engine::Track {
        rvp_engine::Track {
            id,
            kind: rvp_engine::TrackKind::Audio,
            title: None,
            language: None,
            codec: None,
            selected: id == 1,
            main_selection: None,
            external: false,
            external_file: None,
            channels: Some(channels),
            sample_rate: Some(sample_rate),
            bitrate: Some(bitrate),
            album_art: false,
        }
    }

    #[test]
    fn the_best_track_has_the_most_channels_then_rate_then_bitrate() {
        assert_eq!(best_quality(&[track(1, 2, 48_000, 192_000)]), None);
        let tracks = [
            track(1, 2, 48_000, 320_000),
            track(2, 6, 48_000, 448_000),
            track(3, 6, 48_000, 640_000),
            track(4, 6, 44_100, 1_500_000),
        ];
        assert_eq!(best_quality(&tracks), Some(3));
        let equal = [track(1, 2, 48_000, 0), track(2, 2, 48_000, 0)];
        assert_eq!(best_quality(&equal), Some(1));
    }
}
