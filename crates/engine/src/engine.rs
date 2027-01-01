//! The libmpv player: options, observed properties, events and commands.
//!
//! Threading (docs/PLAN.md section 5): libmpv runs its own threads. The
//! wakeup callback must only queue work for the owner's thread; that thread
//! calls [`Engine::drain`], which never blocks. The render context for the
//! video item is created from [`Engine::mpv`] on the render thread. Seeks,
//! pauses and what else the user does while a file plays are posted and do
//! not wait for mpv's core; every other call does (`crate::queue`).
//!
//! libmpv reads no `mpv.conf` and loads no scripts here: every option RVP
//! relies on is set through the API.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use libmpv2::events::{Event, PropertyData};
use libmpv2::{EndFileReason, Format, Mpv, mpv_end_file_reason, mpv_error};

use crate::model::{Changes, Kind, PlayerModel, PropertyId, Value};
use crate::queue::{FIRST_VALUES, Move, Queue, Received, Request};

/// Where video goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoOutput {
    /// The libmpv render API (`vo=libmpv`): the shell's video item draws.
    RenderApi,
    /// No video output (`vo=null`), for headless tests.
    Null,
    /// mpv's own video output (`vo=gpu-next`) in the native window `wid`
    /// (D4's child window); mpv takes no pointer input there.
    Window(i64),
}

/// Where audio goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioOutput {
    /// mpv's automatic choice (`PipeWire` first on Linux when libmpv is built
    /// with it, see goal D rule 5).
    Auto,
    /// No audio output (`ao=null`), for headless tests.
    Null,
}

/// How an [`Engine`] is created.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineOptions {
    pub video: VideoOutput,
    pub audio: AudioOutput,
    /// mpv `hwdec`; SVP needs a copy-back mode (`auto-copy`).
    pub hwdec: String,
    /// mpv `input-ipc-server` (SVP attaches through it; goal C/D S1).
    pub ipc_server: Option<String>,
    /// Further `name=value` options, applied last.
    pub extra: Vec<(String, String)>,
    /// `name=value` options applied after `extra` and skipped when this
    /// libmpv does not know them: versions differ (M9's controllers).
    pub optional: Vec<(String, String)>,
    /// mpv's built-in scripts besides the OSC (console, stats, select and
    /// the rest; `BUILTIN_SCRIPTS`): only an on-screen controller (M9)
    /// uses them for its menus, and each is a Lua state of its own.
    pub builtin_scripts: bool,
}

/// The options that load mpv's built-in scripts; older libmpv lacks some.
pub(crate) const BUILTIN_SCRIPTS: [&str; 7] = [
    "load-stats-overlay",
    "load-console",
    "load-auto-profiles",
    "load-select",
    "load-positioning",
    "load-commands",
    "load-context-menu",
];

impl EngineOptions {
    /// Options for the player window.
    #[must_use]
    pub fn player() -> Self {
        Self {
            video: VideoOutput::RenderApi,
            audio: AudioOutput::Auto,
            hwdec: "auto-copy".to_owned(),
            ipc_server: Some(default_ipc_server().to_owned()),
            extra: Vec::new(),
            optional: Vec::new(),
            builtin_scripts: false,
        }
    }

    /// Options for tests: no video or audio device, no IPC server.
    #[must_use]
    pub fn headless() -> Self {
        Self {
            video: VideoOutput::Null,
            audio: AudioOutput::Null,
            hwdec: "no".to_owned(),
            ipc_server: None,
            extra: Vec::new(),
            optional: Vec::new(),
            builtin_scripts: false,
        }
    }
}

/// The IPC endpoint SVP 4 looks for: a named pipe on Windows, a socket on
/// Linux (docs/spikes/s1-svp-attach.md).
#[must_use]
pub const fn default_ipc_server() -> &'static str {
    if cfg!(windows) {
        "mpvpipe"
    } else {
        "/tmp/mpvsocket"
    }
}

/// Why a file stopped playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    /// Played to the end.
    Eof,
    /// Stopped by a command (stop, loading another file).
    Stop,
    /// The player is quitting.
    Quit,
    /// The file could not be played.
    Error,
    /// The file was a playlist that was expanded.
    Redirect,
}

/// Engine events other than property changes.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    StartFile,
    /// A file is open; `path` is mpv's `path` for it.
    FileLoaded {
        path: String,
    },
    /// The file loaded before (if any) stopped playing.
    EndFile {
        reason: EndReason,
        path: Option<String>,
    },
    /// A seek started (mpv's `seek`; [`EngineEvent::PlaybackRestart`]
    /// follows when it is done).
    Seek,
    /// A seek finished and playback continues from the new position.
    PlaybackRestart,
    /// mpv's video output started, changed its size or format, or is gone
    /// (sent after mpv removed it, when playback stops or a file without
    /// video starts).
    VideoReconfig,
    /// An error reported by libmpv, for example a file that cannot be opened.
    Error(String),
    /// mpv refused a posted command or property (`request`); `seek` when it
    /// was to move playback.
    Refused {
        request: String,
        seek: bool,
        error: String,
    },
    /// A message to RVP's client (`script-message-to main ...`, or
    /// `key-binding` from `script-binding main/...`; M9).
    ClientMessage(Vec<String>),
    Shutdown,
    /// A file is open and its streams known, before any is decoded (mpv's
    /// `on_preloaded` hook, after [`Engine::hold_preloaded`]): mpv waits
    /// until [`Engine::continue_preloaded`] with `hook`. Not reported after
    /// [`Engine::release_hooks`]: the engine lets the file go on itself. `video` is the
    /// video track mpv will choose, as the demuxer describes it.
    Preloaded {
        hook: u64,
        video: Option<DemuxVideo>,
    },
}

/// A video track as the demuxer describes it, before its first frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DemuxVideo {
    pub width: u32,
    pub height: u32,
    /// Frames a second (0 when the container does not say).
    pub fps: f64,
    /// The pixels' shape, width by height (1 when it does not say).
    pub pixel: f64,
    /// Degrees mpv turns the picture clockwise.
    pub rotation: u16,
    /// The container shows a part of the frame only.
    pub cropped: bool,
}

/// How long a call from another thread than the window's waits for the
/// answers the window's takes: it goes ahead when that one has stopped.
const WINDOW_ANSWERS: Duration = Duration::from_secs(5);

/// The `reply_userdata` of RVP's `on_preloaded` hook.
const PRELOADED_HOOK: u64 = u64::MAX;
/// The `reply_userdata` of [`Engine::ask`]'s question.
const QUESTION: u64 = u64::MAX - 1;
/// The `reply_userdata` of [`Engine::ask_wave_volume`]'s question.
const WAVE_VOLUME: u64 = u64::MAX - 2;
/// The value RVP sets behind each move, and the `reply_userdata` of its
/// observation (`crate::queue`).
const MARK: &str = "user-data/rvp-moves";
const MARKED: u64 = u64::MAX - 2;

/// An engine failure.
/// A frame from [`Engine::screenshot_raw`]: `stride` bytes a row in mpv's
/// `format` (`bgr0` unless asked otherwise), rows top first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub format: String,
    pub data: Vec<u8>,
}

impl Image {
    /// The red, green and blue of the pixel at (`x`, `y`) of an 8-bit
    /// image (`bgr0`, `bgra`, `rgba`), or `None` outside it.
    #[must_use]
    pub fn rgb(&self, x: usize, y: usize) -> Option<[u8; 3]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = y.checked_mul(self.stride)?.checked_add(x.checked_mul(4)?)?;
        let pixel = self.data.get(at..at + 4)?;
        match self.format.as_str() {
            "bgr0" | "bgra" => Some([pixel[2], pixel[1], pixel[0]]),
            "rgba" | "rgb0" => Some([pixel[0], pixel[1], pixel[2]]),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineError(pub String);

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EngineError {}

fn error(context: &str, error: &libmpv2::Error) -> EngineError {
    EngineError(format!("{context}: {error}"))
}

/// A seek target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seek {
    /// Seconds from the start.
    Absolute(f64),
    /// Seconds from the current position.
    Relative(f64),
    /// Fraction of the duration, 0.0 to 1.0.
    Fraction(f64),
}

/// What a track carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TrackKind {
    Audio,
    Video,
    Subtitle,
}

/// One of a file's tracks (mpv's `track-list`).
// Each flag is one of mpv's own about the track, not a mode.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    /// mpv's ID within its kind (`aid`, `vid`, `sid`).
    pub id: i64,
    pub kind: TrackKind,
    pub title: Option<String>,
    pub language: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
    /// Which of the selected subtitles this is: 0 the first, 1 the second
    /// (`secondary-sid`); mpv's `main-selection`.
    pub main_selection: Option<i64>,
    /// Loaded from a separate file (a subtitle added later).
    pub external: bool,
    /// That file, or its address (`external-filename`).
    pub external_file: Option<String>,
    /// An audio track's channels, sample rate (Hz) and bitrate (bit/s),
    /// as the demuxer reports them.
    pub channels: Option<i64>,
    pub sample_rate: Option<i64>,
    pub bitrate: Option<i64>,
    /// A video track that is a cover picture (`albumart`).
    pub album_art: bool,
    /// One that is a still picture: a cover, or an image file (`image`).
    pub still: bool,
    /// Degrees the container turns a video track clockwise.
    pub rotation: Option<i64>,
}

/// One chapter (mpv's `chapter-list`).
#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: Option<String>,
    /// Start in seconds.
    pub time: f64,
}

/// The libmpv player.
pub struct Engine {
    mpv: Mpv,
    /// RVP closes: held files go on at once ([`Engine::release_hooks`]).
    released: AtomicBool,
    /// mpv answered [`Engine::ask`]'s question.
    answered: AtomicBool,
    /// The answer to [`Engine::ask_wave_volume`].
    wave_volume: Mutex<Option<f64>>,
    /// The events taken from mpv and the requests without an answer.
    queue: Mutex<Queue>,
    /// The thread that drains: it alone takes events from mpv.
    window: OnceLock<ThreadId>,
}

impl Engine {
    /// Creates and initializes libmpv and observes the properties of
    /// [`PropertyId`].
    ///
    /// # Errors
    /// Fails when libmpv cannot be created or rejects an option.
    pub fn new(options: &EngineOptions) -> Result<Self, EngineError> {
        let mpv = Mpv::with_initializer(|init| {
            match options.video {
                VideoOutput::RenderApi => init.set_option("vo", "libmpv")?,
                VideoOutput::Null => init.set_option("vo", "null")?,
                VideoOutput::Window(wid) => {
                    init.set_option("vo", "gpu-next")?;
                    init.set_option("wid", wid)?;
                    // The pointer belongs to RVP's window (the shell keeps
                    // it from mpv's) and RVP hides it itself.
                    init.set_option("input-cursor", "no")?;
                    init.set_option("cursor-autohide", "no")?;
                    // mpv keeps the display on by itself in a window it
                    // owns, whatever RVP's setting says. On Windows RVP asks
                    // the system instead (the shell's `awake`), as the
                    // setting says. On Linux RVP's own way needs a D-Bus
                    // service that a bare X11 session may lack: mpv's stays.
                    if cfg!(windows) {
                        init.set_option("stop-screensaver", "no")?;
                    }
                }
            }
            if options.audio == AudioOutput::Null {
                init.set_option("ao", "null")?;
            }
            init.set_option("hwdec", options.hwdec.as_str())?;
            // SVP needs exact seeks (S1), the window stays on the last frame
            // at the end, and mpv's own input and OSC stay off.
            init.set_option("hr-seek-framedrop", "no")?;
            init.set_option("keep-open", "yes")?;
            init.set_option("idle", "yes")?;
            init.set_option("input-default-bindings", "no")?;
            init.set_option("input-vo-keyboard", "no")?;
            init.set_option("terminal", "no")?;
            // The OSC and the youtube-dl hook are Lua scripts; libmpv built
            // without Lua (the Linux kit's) has neither option, and nothing
            // to turn off.
            for name in ["osc", "ytdl"] {
                drop(init.set_option(name, "no"));
            }
            if !options.builtin_scripts {
                for name in BUILTIN_SCRIPTS {
                    drop(init.set_option(name, "no"));
                }
            }
            if let Some(server) = &options.ipc_server {
                init.set_option("input-ipc-server", server.as_str())?;
            }
            for (name, value) in &options.extra {
                init.set_option(name.as_str(), value.as_str())?;
            }
            for (name, value) in &options.optional {
                drop(init.set_option(name.as_str(), value.as_str()));
            }
            Ok(())
        })
        .map_err(|e| error("libmpv initialization failed", &e))?;
        for &id in PropertyId::ALL {
            let format = match id.kind() {
                Kind::Flag => Format::Flag,
                Kind::Int => Format::Int64,
                Kind::Double => Format::Double,
                Kind::Text => Format::String,
            };
            mpv.observe_property(id.name(), format, id as u64)
                .map_err(|e| error(id.name(), &e))?;
        }
        mpv.observe_property(MARK, Format::Int64, MARKED)
            .map_err(|e| error(MARK, &e))?;
        Ok(Self {
            mpv,
            released: AtomicBool::new(false),
            answered: AtomicBool::new(false),
            wave_volume: Mutex::new(None),
            queue: Mutex::default(),
            window: OnceLock::new(),
        })
    }

    /// The libmpv handle, for the render context and for diagnostics.
    #[must_use]
    pub fn mpv(&self) -> &Mpv {
        &self.mpv
    }

    /// Sets the function libmpv calls (on its own thread) when events are
    /// waiting. It must only schedule a call to [`Engine::drain`].
    pub fn set_wakeup_callback<F: Fn() + Send + 'static>(&mut self, callback: F) {
        self.mpv.set_wakeup_callback(callback);
    }

    /// Handles all waiting events without blocking: property changes go into
    /// `model` and are returned as a change set, other events are appended to
    /// `events`.
    pub fn drain(&self, model: &mut PlayerModel, events: &mut Vec<EngineEvent>) -> Changes {
        let mut changes = std::mem::take(&mut self.queue().touched);
        while self.handle_next(0.0, model, events, &mut changes) {}
        changes
    }

    /// Waits up to `timeout` seconds for one event, then drains the rest.
    /// For headless use; the shell uses the wakeup callback instead.
    pub fn wait_and_drain(
        &self,
        timeout: f64,
        model: &mut PlayerModel,
        events: &mut Vec<EngineEvent>,
    ) -> Changes {
        let mut changes = std::mem::take(&mut self.queue().touched);
        if self.handle_next(timeout, model, events, &mut changes) {
            while self.handle_next(0.0, model, events, &mut changes) {}
        }
        changes
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// mpv for a call that waits, once it has answered everything posted:
    /// such a call would go before that. [`Engine::mpv`] does not wait.
    pub fn settle(&self) -> &Mpv {
        let here = std::thread::current().id();
        if self.window.get().is_some_and(|window| *window != here) {
            self.await_window();
            return &self.mpv;
        }
        let mut queue = self.queue();
        while !queue.ended && queue.waits() {
            self.receive(&mut queue, -1.0);
        }
        &self.mpv
    }

    /// [`Engine::settle`] on another thread (a capture's): the window's
    /// takes the answers, and must not find the queue locked meanwhile.
    fn await_window(&self) {
        let deadline = Instant::now() + WINDOW_ANSWERS;
        while Instant::now() < deadline {
            {
                let queue = self.queue();
                if queue.ended || !queue.waits() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Takes one event from mpv into the queue; false when none came within
    /// `timeout` seconds (negative: without a limit).
    fn receive(&self, queue: &mut Queue, timeout: f64) -> bool {
        match self.mpv.wait_event(timeout) {
            None => return false,
            Some(Ok(event)) => self.take(queue, event),
            // libmpv2 reports an end-file with an error code (an unplayable
            // file) this way.
            Some(Err(e)) => {
                queue.open = false;
                queue.file(false);
                queue.push(Received::Other(EngineEvent::Error(e.to_string())));
            }
        }
        true
    }

    /// Observed values and answers; the rest is [`Engine::take_news`].
    fn take(&self, queue: &mut Queue, event: Event<'_>) {
        match event {
            Event::PropertyChange {
                change: PropertyData::Int64(number),
                reply_userdata: MARKED,
                ..
            } => queue.marked(number),
            Event::PropertyChange {
                change,
                reply_userdata,
                ..
            } => {
                if let Some(id) = PropertyId::from_userdata(reply_userdata) {
                    queue.report(id, Some(owned(&change)));
                }
            }
            Event::PropertyUnavailable { reply_userdata, .. } => {
                if let Some(id) = PropertyId::from_userdata(reply_userdata) {
                    queue.report(id, None);
                }
            }
            Event::GetPropertyReply {
                reply_userdata: QUESTION,
                ..
            }
            | Event::RequestFailed {
                reply_userdata: QUESTION,
                ..
            } => self.answered.store(true, Ordering::Release),
            Event::GetPropertyReply {
                result,
                reply_userdata: WAVE_VOLUME,
                ..
            } => {
                if let Value::Text(text) = owned(&result) {
                    *self.wave_answer() = text.parse().ok();
                }
            }
            // No output is open.
            Event::RequestFailed {
                reply_userdata: WAVE_VOLUME,
                ..
            } => {}
            Event::GetPropertyReply {
                result,
                reply_userdata,
                ..
            } => {
                let text = match owned(&result) {
                    Value::Text(text) => Some(text),
                    _ => None,
                };
                queue.answer(reply_userdata, Ok(text));
            }
            Event::SetPropertyReply(id) | Event::CommandReply(id) => {
                queue.answer(id, Ok(None));
            }
            Event::RequestFailed {
                reply_userdata,
                error,
            } => queue.answer(reply_userdata, Err(error.to_string())),
            event => self.take_news(queue, event),
        }
    }

    /// What happens in mpv.
    fn take_news(&self, queue: &mut Queue, event: Event<'_>) {
        match event {
            Event::StartFile { .. } => {
                queue.file(true);
                queue.push(Received::Other(EngineEvent::StartFile));
            }
            Event::FileLoaded => {
                queue.open = true;
                let file = queue.loaded();
                for name in FIRST_VALUES {
                    let id = queue.register(Request::First { file, name });
                    if self.mpv.request_text(name, id).is_err() {
                        queue.forget(id);
                    }
                }
            }
            Event::EndFile(reason) => {
                queue.open = false;
                queue.file(false);
                queue.push(Received::Ended(end_reason(reason)));
            }
            Event::Seek => {
                if queue.sought() {
                    self.mark(queue);
                }
                queue.push(Received::Other(EngineEvent::Seek));
            }
            Event::PlaybackRestart => {
                if queue.restarted() {
                    self.mark(queue);
                }
                queue.push(Received::Other(EngineEvent::PlaybackRestart));
            }
            // The restart may be among what was lost.
            Event::QueueOverflow => {
                if queue.restarted() {
                    self.mark(queue);
                }
            }
            Event::VideoReconfig => {
                queue.push(Received::Other(EngineEvent::VideoReconfig));
            }
            Event::Shutdown => {
                queue.end();
                queue.push(Received::Other(EngineEvent::Shutdown));
            }
            Event::ClientMessage(args) => {
                queue.push(Received::Other(EngineEvent::ClientMessage(
                    args.into_iter().map(str::to_owned).collect(),
                )));
            }
            Event::Hook {
                id, reply_userdata, ..
            } => {
                if reply_userdata == PRELOADED_HOOK {
                    queue.push(Received::Hook(id));
                } else {
                    drop(self.mpv.hook_continue(id));
                }
            }
            _ => {}
        }
    }

    /// Handles one event; false when there was none.
    fn handle_next(
        &self,
        timeout: f64,
        model: &mut PlayerModel,
        events: &mut Vec<EngineEvent>,
        changes: &mut Changes,
    ) -> bool {
        self.window.get_or_init(|| std::thread::current().id());
        let deadline = Instant::now() + Duration::from_secs_f64(timeout.max(0.0));
        let event = loop {
            let mut queue = self.queue();
            if let Some(event) = queue.pop() {
                break event;
            }
            if self.receive(&mut queue, 0.0) {
                continue;
            }
            if queue.arrive() {
                // Also where the model had it already: whoever waited for
                // mpv's word looks at the place now.
                changes.insert(PropertyId::TimePos);
                continue;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if !self.receive(&mut queue, left.as_secs_f64()) && left.is_zero() {
                return false;
            }
        };
        match event {
            Received::Property(id, value) => {
                if model.set(id, value) {
                    changes.insert(id);
                }
            }
            Received::Loaded(file) => {
                let values = self.queue().values(file);
                // The observed values may arrive in a later batch than this
                // event.
                for (id, name) in [
                    (PropertyId::TrackList, "track-list"),
                    (PropertyId::ChapterList, "chapter-list"),
                ] {
                    if let Some(text) = values.get(name)
                        && model.set(id, Some(Value::Text(text.clone())))
                    {
                        changes.insert(id);
                    }
                }
                let path = values
                    .get("path")
                    .cloned()
                    .or_else(|| model.text(PropertyId::Path).map(str::to_owned))
                    .unwrap_or_default();
                model.set_first_values(values);
                model.set_loaded_path(Some(path.clone()));
                events.push(EngineEvent::FileLoaded { path });
            }
            Received::Ended(reason) => {
                let path = model.set_loaded_path(None);
                events.push(EngineEvent::EndFile { reason, path });
            }
            Received::Hook(id) => {
                if self.released.load(Ordering::Acquire) {
                    drop(self.mpv.hook_continue(id));
                } else {
                    events.push(EngineEvent::Preloaded {
                        hook: id,
                        video: self.demux_video(),
                    });
                }
            }
            Received::Refused {
                request,
                seek,
                sets,
                error,
            } => {
                if let Some(id) = sets
                    && model.set(id, self.read(id))
                {
                    changes.insert(id);
                }
                events.push(EngineEvent::Refused {
                    request,
                    seek,
                    error,
                });
            }
            Received::Other(event) => events.push(event),
        }
        true
    }

    /// Whether mpv has a file open that is not reported yet: its first
    /// values are on their way (`crate::queue`).
    #[must_use]
    pub fn opening(&self) -> bool {
        self.queue().opening()
    }

    /// Whether a posted move is under way: mpv has not said yet where it
    /// goes, and the model's place and end are not mpv's word
    /// (`crate::queue`). It ends in a drain that mpv wakes RVP for, which
    /// reports `TimePos` as changed.
    #[must_use]
    pub fn seek_waits(&self) -> bool {
        self.queue().under_way().is_some()
    }

    /// Whether a move is under way or mpv has not finished its seek: it takes
    /// no step to the frame before meanwhile.
    #[must_use]
    pub fn seeking(&self) -> bool {
        let queue = self.queue();
        queue.seeking || queue.under_way().is_some()
    }

    /// About ten times a second: a move that only waits for mpv's word that
    /// no seek of its own is left, behind one a stalled source never ends,
    /// is over soon all the same (`crate::queue`).
    pub fn look_again(&self, now: Instant) {
        let mut queue = self.queue();
        if queue.look_again(now) {
            self.mark(&mut queue);
        }
    }

    /// Whether the model's place is the one the next step counts from: not
    /// behind a move whose target only mpv knows, until that is over.
    #[must_use]
    pub fn place_known(&self) -> bool {
        matches!(
            self.queue().under_way(),
            None | Some(Move::Known | Move::Fraction)
        )
    }

    /// Whether mpv counts a chapter step from the right chapter: it adds
    /// them up, but behind another move it counts from the old place.
    #[must_use]
    pub fn chapter_known(&self) -> bool {
        matches!(self.queue().under_way(), None | Some(Move::Chapters))
    }

    /// Posts a command: it runs behind everything posted before, and the
    /// caller does not wait for mpv. mpv's refusal comes as
    /// [`EngineEvent::Refused`].
    ///
    /// # Errors
    /// Fails when libmpv does not take the command.
    pub fn post(&self, name: &str, args: &[&str]) -> Result<(), EngineError> {
        self.post_move(name, args, None)
    }

    fn post_move(&self, name: &str, args: &[&str], moves: Option<Move>) -> Result<(), EngineError> {
        let request = Request::Posted {
            name: name.to_owned(),
            moves,
            sets: None,
        };
        self.posted(name, request, |id| self.mpv.command_async(name, args, id))
            .unwrap_or_else(|| self.command(name, args))
    }

    /// Sets a new mark behind the moves under way.
    fn mark(&self, queue: &mut Queue) {
        let number = queue.mark();
        let id = queue.register(Request::Mark);
        if self.mpv.set_property_async(MARK, number, id).is_err() {
            queue.forget(id);
            queue.marked(number);
        }
    }

    /// Posts a change of an mpv property or option, in one order with
    /// [`Engine::post`].
    ///
    /// # Errors
    /// Fails when libmpv does not take it.
    pub fn post_text(&self, name: &str, value: &str) -> Result<(), EngineError> {
        self.posted(name, setting(name), |id| {
            self.mpv.set_property_async(name, value, id)
        })
        .unwrap_or_else(|| self.set_text(name, value))
    }

    /// As [`Engine::post_text`].
    ///
    /// # Errors
    /// Fails when libmpv does not take it.
    pub fn post_double(&self, name: &str, value: f64) -> Result<(), EngineError> {
        self.posted(name, setting(name), |id| {
            self.mpv.set_property_async(name, value, id)
        })
        .unwrap_or_else(|| self.set_double(name, value))
    }

    /// As [`Engine::post_text`].
    ///
    /// # Errors
    /// Fails when libmpv does not take it.
    pub fn post_flag(&self, name: &str, value: bool) -> Result<(), EngineError> {
        self.posted(name, setting(name), |id| {
            self.mpv.set_property_async(name, value, id)
        })
        .unwrap_or_else(|| self.set_flag(name, value))
    }

    /// Posts a change of an observed property and puts the value into the
    /// model at once: the next step of a held key or of the wheel counts from
    /// it before mpv has come to this one. Refused, the model gets mpv's.
    ///
    /// # Errors
    /// Fails when libmpv does not take it.
    pub fn post_known(
        &self,
        model: &mut PlayerModel,
        id: PropertyId,
        value: Value,
    ) -> Result<(), EngineError> {
        let name = id.name();
        let request = Request::Posted {
            name: name.to_owned(),
            moves: None,
            sets: Some(id),
        };
        self.posted(name, request, |reply| match &value {
            Value::Flag(value) => self.mpv.set_property_async(name, *value, reply),
            Value::Int(value) => self.mpv.set_property_async(name, *value, reply),
            Value::Double(value) => self.mpv.set_property_async(name, *value, reply),
            Value::Text(value) => self.mpv.set_property_async(name, value.as_str(), reply),
        })
        .unwrap_or_else(|| match &value {
            Value::Flag(value) => self.set_flag(name, *value),
            Value::Int(value) => self.set_text(name, &value.to_string()),
            Value::Double(value) => self.set_double(name, *value),
            Value::Text(value) => self.set_text(name, value),
        })?;
        self.touch(model, id, Some(value));
        Ok(())
    }

    /// Chooses a track (`aid`, `sid`; `None`: none), as
    /// [`Engine::post_known`] does: the next step through the tracks counts
    /// from it.
    ///
    /// # Errors
    /// Fails when libmpv does not take it.
    pub fn post_track(
        &self,
        model: &mut PlayerModel,
        id: PropertyId,
        track: Option<i64>,
    ) -> Result<(), EngineError> {
        let name = id.name();
        let value = track.map_or_else(|| "no".to_owned(), |track| track.to_string());
        let request = Request::Posted {
            name: name.to_owned(),
            moves: None,
            sets: Some(id),
        };
        self.posted(name, request, |reply| {
            self.mpv.set_property_async(name, value.as_str(), reply)
        })
        .unwrap_or_else(|| self.set_text(name, &value))?;
        self.touch(model, id, track.map(Value::Int));
        Ok(())
    }

    /// Puts a value of RVP's own into the model; the next drain reports the
    /// change, since mpv's report of the same value is none.
    fn touch(&self, model: &mut PlayerModel, id: PropertyId, value: Option<Value>) {
        if model.set(id, value) {
            self.queue().touched.insert(id);
        }
    }

    /// An observed property's value now.
    fn read(&self, id: PropertyId) -> Option<Value> {
        match id.kind() {
            Kind::Flag => self
                .settle()
                .get_property::<bool>(id.name())
                .ok()
                .map(Value::Flag),
            Kind::Int => self.get_int(id.name()).map(Value::Int),
            Kind::Double => self.get_double(id.name()).map(Value::Double),
            Kind::Text => self.get_text(id.name()).map(Value::Text),
        }
    }

    /// Sends a request; `None` when mpv holds no more of them (1000 events),
    /// so the caller waits after all.
    fn posted(
        &self,
        name: &str,
        request: Request,
        send: impl FnOnce(u64) -> libmpv2::Result<()>,
    ) -> Option<Result<(), EngineError>> {
        let mut queue = self.queue();
        let moves = match &request {
            Request::Posted { moves, .. } => *moves,
            _ => None,
        };
        let id = queue.register(request);
        let result = send(id);
        if result.is_err() {
            queue.forget(id);
        } else if let Some(moves) = moves {
            queue.moves(moves);
            self.mark(&mut queue);
        }
        match result {
            Err(libmpv2::Error::Raw(mpv_error::EventQueueFull)) => None,
            result => Some(result.map_err(|e| error(name, &e))),
        }
    }

    /// A file that loaded and is not reported yet is no longer the one asked
    /// for: what follows its start (its resume position) would meet the next
    /// file.
    fn pass_over(&self) {
        let mut queue = self.queue();
        while self.receive(&mut queue, 0.0) {}
        queue.pass_over();
    }

    /// Puts a question to mpv's core that it answers when its turn comes,
    /// behind whatever the core is doing: how long that takes shows how
    /// quickly mpv follows ([`Engine::take_answer`]). False when mpv did
    /// not take it.
    pub fn ask(&self) -> bool {
        self.mpv
            .request_flag(PropertyId::Pause.name(), QUESTION)
            .is_ok()
    }

    /// Asks for the wave volume (`ao-volume`, 0 to 100) without waiting:
    /// mpv reports no change of it by itself. False when mpv did not take
    /// the question.
    pub fn ask_wave_volume(&self) -> bool {
        self.mpv.request_text("ao-volume", WAVE_VOLUME).is_ok()
    }

    /// The answer to [`Engine::ask_wave_volume`], once; it comes with the
    /// events ([`Engine::drain`]).
    pub fn take_wave_volume(&self) -> Option<f64> {
        self.wave_answer().take()
    }

    fn wave_answer(&self) -> std::sync::MutexGuard<'_, Option<f64>> {
        self.wave_volume
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether mpv answered since the last call; the answer comes with the
    /// events ([`Engine::drain`]).
    pub fn take_answer(&self) -> bool {
        self.answered.swap(false, Ordering::AcqRel)
    }

    /// Opens a file or URL. `append` adds it to mpv's playlist instead of
    /// replacing the playlist; the first appended file starts playing when
    /// nothing plays.
    ///
    /// # Errors
    /// Fails when libmpv rejects the command.
    pub fn load(&self, target: &str, append: bool) -> Result<(), EngineError> {
        let mode = if append { "append-play" } else { "replace" };
        if !append {
            self.pass_over();
        }
        self.settle()
            .command("loadfile", &[target, mode])
            .map_err(|e| error("loadfile", &e))
    }

    /// Opens a file or URL in place of the one that plays, with options
    /// for this file only (`name=value`, as mpv's `loadfile` takes them:
    /// `http-header-fields`, `force-media-title`).
    ///
    /// # Errors
    /// Fails when libmpv rejects the command.
    pub fn load_with_options(
        &self,
        target: &str,
        options: &[(String, String)],
    ) -> Result<(), EngineError> {
        if options.is_empty() {
            return self.load(target, false);
        }
        self.pass_over();
        // Commas inside a value would split it: mpv takes `%N%` lengths.
        let options = options
            .iter()
            .map(|(name, value)| format!("{name}=%{}%{value}", value.len()))
            .collect::<Vec<_>>()
            .join(",");
        // mpv 0.38 put an index before the options.
        let result = if self.version() >= (0, 38) {
            self.settle()
                .command("loadfile", &[target, "replace", "-1", &options])
        } else {
            self.settle()
                .command("loadfile", &[target, "replace", &options])
        };
        result.map_err(|e| error("loadfile", &e))
    }

    /// libmpv's version as (major, minor), from `mpv-version` (`mpv
    /// 0.37.0`, `mpv v0.40.0-12-gabcdef`); (0, 0) when unknown.
    #[must_use]
    pub fn version(&self) -> (u32, u32) {
        self.get_text("mpv-version")
            .as_deref()
            .map_or((0, 0), parse_version)
    }

    /// The protocols libmpv opens (`protocol-list`: `dvd`, `bd`, `cdda`,
    /// `av`, `http`...).
    #[must_use]
    pub fn protocols(&self) -> Vec<String> {
        // A string list: mpv gives it as text separated by commas.
        self.get_text("protocol-list")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Posted ([`Engine::post`]), without a model: for a core nobody
    /// presses keys for.
    ///
    /// # Errors
    /// Fails when libmpv does not take the change.
    pub fn set_pause(&self, pause: bool) -> Result<(), EngineError> {
        self.post_flag("pause", pause)
    }

    /// Pauses or plays, as [`Engine::post_known`] does: what is pressed next
    /// goes by it.
    ///
    /// # Errors
    /// Fails when libmpv does not take the change.
    pub fn pause(&self, model: &mut PlayerModel, pause: bool) -> Result<(), EngineError> {
        self.post_known(model, PropertyId::Pause, Value::Flag(pause))
    }

    /// Seeks exactly (SVP needs exact seeks), without a model: for a core
    /// nobody steps through.
    ///
    /// # Errors
    /// See [`Engine::seek_known`].
    pub fn seek(&self, target: Seek) -> Result<(), EngineError> {
        self.send_seek(target, true, Move::Unknown)
    }

    /// Seeks exactly, or to a keyframe near the target (fast, but up to a
    /// few seconds off). Posted while a file is open: mpv's refusal comes as
    /// [`EngineEvent::Refused`]. The model is there at once, so that the
    /// next step counts from the target; mpv's own place follows. Relative
    /// targets count from the model's place: only while
    /// [`Engine::place_known`].
    ///
    /// # Errors
    /// Fails when libmpv rejects the command: with nothing loaded, as far as
    /// the events taken from mpv say, it is asked and waited for.
    pub fn seek_known(
        &self,
        model: &mut PlayerModel,
        target: Seek,
        exact: bool,
    ) -> Result<(), EngineError> {
        let under_way = self.queue().under_way();
        let duration = model
            .double(PropertyId::Duration)
            .filter(|seconds| *seconds > 0.0);
        let place = match target {
            Seek::Absolute(seconds) => Some(seconds),
            Seek::Relative(_) if !self.place_known() => None,
            Seek::Relative(seconds) => model.double(PropertyId::TimePos).map(|time| time + seconds),
            Seek::Fraction(fraction) => duration.map(|seconds| fraction * seconds),
        }
        .map(|place| place.clamp(0.0, duration.unwrap_or(f64::MAX)));
        let target = match (target, place) {
            (Seek::Relative(_), Some(place)) if under_way == Some(Move::Fraction) => {
                Seek::Absolute(place)
            }
            _ => target,
        };
        let moves = match (target, place) {
            (_, None) => Move::Unknown,
            (Seek::Fraction(_), _) => Move::Fraction,
            _ => Move::Known,
        };
        self.send_seek(target, exact, moves)?;
        if let Some(place) = place
            && self.seek_waits()
        {
            self.touch(model, PropertyId::TimePos, Some(Value::Double(place)));
            self.touch(model, PropertyId::EofReached, Some(Value::Flag(false)));
        }
        Ok(())
    }

    /// Plays on from the place that plays or is asked for already: what mpv
    /// had ready is made anew.
    ///
    /// # Errors
    /// See [`Engine::seek_known`].
    pub fn seek_here(&self) -> Result<(), EngineError> {
        let moves = self.queue().under_way().unwrap_or(Move::Known);
        self.send_seek(Seek::Relative(0.0), true, moves)
    }

    fn send_seek(&self, target: Seek, exact: bool, moves: Move) -> Result<(), EngineError> {
        let precision = if exact { "exact" } else { "keyframes" };
        let (amount, mode) = match target {
            Seek::Absolute(seconds) => (seconds, "absolute"),
            Seek::Relative(seconds) => (seconds, "relative"),
            Seek::Fraction(fraction) => (fraction.clamp(0.0, 1.0) * 100.0, "absolute-percent"),
        };
        self.move_playback(
            "seek",
            &[&format!("{amount:.3}"), &format!("{mode}+{precision}")],
            moves,
        )
    }

    // The steps below count from where mpv plays: only once no other move
    // is under way ([`Engine::seek_waits`]).

    /// A keyframe seek by `seconds`, however short.
    ///
    /// # Errors
    /// See [`Engine::seek_known`].
    pub fn step_keyframe(&self, seconds: f64) -> Result<(), EngineError> {
        self.move_playback(
            "seek",
            &[&format!("{seconds:.4}"), "relative+keyframes"],
            Move::Unknown,
        )
    }

    /// Seeks to a subtitle line, counted from the one now.
    ///
    /// # Errors
    /// See [`Engine::seek_known`].
    pub fn step_subtitle(&self, lines: i32) -> Result<(), EngineError> {
        self.move_playback("sub-seek", &[&lines.to_string()], Move::Unknown)
    }

    /// Seeks by chapters; also behind another such step
    /// ([`Engine::chapter_known`]).
    ///
    /// # Errors
    /// See [`Engine::seek_known`].
    pub fn step_chapter(&self, chapters: i32) -> Result<(), EngineError> {
        self.move_playback("add", &["chapter", &chapters.to_string()], Move::Chapters)
    }

    /// Seeks to a chapter, counted from 0.
    ///
    /// # Errors
    /// See [`Engine::seek_known`].
    pub fn seek_chapter(&self, index: usize) -> Result<(), EngineError> {
        self.move_playback("set", &["chapter", &index.to_string()], Move::Chapters)
    }

    /// Shows the next frame, or the one before, and pauses there. mpv
    /// leaves a step back out while it seeks ([`Engine::seeking`]).
    ///
    /// # Errors
    /// See [`Engine::seek_known`].
    pub fn step_frame(&self, forward: bool) -> Result<(), EngineError> {
        if forward {
            // mpv plays on until the frame shows: no seek.
            self.post("frame-step", &[])
        } else {
            self.move_playback("frame-back-step", &[], Move::Unknown)
        }
    }

    fn move_playback(&self, name: &str, args: &[&str], moves: Move) -> Result<(), EngineError> {
        if self.queue().open {
            self.post_move(name, args, Some(moves))
        } else {
            self.command(name, args)
        }
    }

    /// Runs an mpv command (`frame-step`, `sub-seek -1`, ...).
    ///
    /// # Errors
    /// Fails when libmpv rejects the command.
    pub fn command(&self, name: &str, args: &[&str]) -> Result<(), EngineError> {
        self.settle()
            .command(name, args)
            .map_err(|e| error(name, &e))
    }

    /// Turns audio off and audio track `track` on in one step, which closes
    /// the output and opens it again. In two steps mpv's core could go on in
    /// between: a file without a picture then has nothing left to play, and
    /// it loses its place or ends.
    ///
    /// # Errors
    /// Fails when libmpv rejects the command.
    pub fn reselect_audio(&self, track: i64) -> Result<(), EngineError> {
        self.settle()
            .command_string(&format!("no-osd set aid no; no-osd set aid {track}"))
            .map_err(|e| error("aid", &e))
    }

    /// Sets an mpv property or option.
    ///
    /// # Errors
    /// Fails when libmpv rejects the value.
    pub fn set_double(&self, name: &str, value: f64) -> Result<(), EngineError> {
        self.settle()
            .set_property(name, value)
            .map_err(|e| error(name, &e))
    }

    /// Sets an mpv property or option.
    ///
    /// # Errors
    /// Fails when libmpv rejects the value.
    pub fn set_text(&self, name: &str, value: &str) -> Result<(), EngineError> {
        self.settle()
            .set_property(name, value)
            .map_err(|e| error(name, &e))
    }

    /// Sets an mpv property or option.
    ///
    /// # Errors
    /// Fails when libmpv rejects the value.
    pub fn set_flag(&self, name: &str, value: bool) -> Result<(), EngineError> {
        self.settle()
            .set_property(name, value)
            .map_err(|e| error(name, &e))
    }

    /// Reads a property now. This waits for mpv's core: for menus and
    /// dialogs, never in a loop during playback.
    #[must_use]
    pub fn get_double(&self, name: &str) -> Option<f64> {
        self.settle().get_property::<f64>(name).ok()
    }

    /// Reads a property now (see [`Engine::get_double`]).
    #[must_use]
    pub fn get_int(&self, name: &str) -> Option<i64> {
        self.settle().get_property::<i64>(name).ok()
    }

    /// Reads a property now (see [`Engine::get_double`]).
    #[must_use]
    pub fn get_text(&self, name: &str) -> Option<String> {
        self.settle().get_property::<String>(name).ok()
    }

    /// The file's audio, video and subtitle tracks, read now: this waits for
    /// mpv's core. [`PlayerModel::tracks`] has them as mpv last reported
    /// them, for menus and what else must not wait.
    #[must_use]
    pub fn tracks(&self) -> Vec<Track> {
        self.get_text("track-list")
            .map(|text| parse_tracks(&text))
            .unwrap_or_default()
    }

    /// Holds each file after it is opened, before its streams are
    /// decoded, until [`Engine::continue_preloaded`]: reported as
    /// [`EngineEvent::Preloaded`] (until [`Engine::release_hooks`]). Once
    /// added, the hold stays for the core's life.
    ///
    /// # Errors
    /// Fails when libmpv refuses the hook.
    pub fn hold_preloaded(&self) -> Result<(), EngineError> {
        self.mpv
            .hook_add("on_preloaded", 0, PRELOADED_HOOK)
            .map_err(|e| error("on_preloaded", &e))
    }

    /// From now on a file mpv holds ([`Engine::hold_preloaded`]) goes on at
    /// once, unreported: for closing, when the events drained after this
    /// are no longer handled. mpv waits for a held file whatever `stop` or
    /// `quit` say, so one caught as RVP closes would keep mpv from going
    /// idle and from ending.
    pub fn release_hooks(&self) {
        self.released.store(true, Ordering::Release);
    }

    /// Lets mpv go on with the file held by [`EngineEvent::Preloaded`].
    ///
    /// # Errors
    /// Fails when libmpv does not know the hook.
    pub fn continue_preloaded(&self, hook: u64) -> Result<(), EngineError> {
        self.mpv
            .hook_continue(hook)
            .map_err(|e| error("on_preloaded", &e))
    }

    /// The video track mpv will choose, by `track-list` before the tracks
    /// are selected (`on_preloaded`): the one asked for (`vid`), else the
    /// first marked default, else the first; never a still picture.
    fn demux_video(&self) -> Option<DemuxVideo> {
        let list = self.get_json("track-list")?;
        let wanted = self.get_int("vid");
        let videos: Vec<&serde_json::Value> = list
            .as_array()?
            .iter()
            .filter(|track| {
                track["type"].as_str() == Some("video")
                    && !track["albumart"].as_bool().unwrap_or(false)
                    && !track["image"].as_bool().unwrap_or(false)
            })
            .collect();
        let track = videos
            .iter()
            .find(|track| wanted.is_some() && track["id"].as_i64() == wanted)
            .or_else(|| {
                videos
                    .iter()
                    .find(|track| track["default"].as_bool() == Some(true))
            })
            .or_else(|| videos.first())?;
        let size = |key: &str| {
            track[key]
                .as_i64()
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0)
        };
        let (width, height) = (size("demux-w")?, size("demux-h")?);
        Some(DemuxVideo {
            width,
            height,
            fps: track["demux-fps"].as_f64().unwrap_or(0.0),
            pixel: track["demux-par"]
                .as_f64()
                .filter(|pixel| *pixel > 0.0)
                .unwrap_or(1.0),
            rotation: track["demux-rotation"]
                .as_i64()
                .and_then(|degrees| u16::try_from(degrees.rem_euclid(360)).ok())
                .unwrap_or(0),
            // mpv gives a crop only when the container has one.
            cropped: size("demux-crop-w").is_some_and(|crop| crop != width)
                || size("demux-crop-h").is_some_and(|crop| crop != height),
        })
    }

    /// The file's chapters, read now, as [`Engine::tracks`];
    /// [`PlayerModel::chapters`] has them without waiting.
    #[must_use]
    pub fn chapters(&self) -> Vec<Chapter> {
        self.get_text("chapter-list")
            .map(|text| parse_chapters(&text))
            .unwrap_or_default()
    }

    /// A node property (lists, maps) as JSON, which mpv gives for them as
    /// text.
    #[must_use]
    pub fn get_json(&self, name: &str) -> Option<serde_json::Value> {
        serde_json::from_str(&self.get_text(name)?).ok()
    }

    /// The frame as `screenshot-raw` gives it: `flags` is `video` (the
    /// source frame after the filters), `subtitles` or `window` (as the
    /// screen shows it).
    ///
    /// # Errors
    /// Fails without a frame, or when libmpv refuses.
    pub fn screenshot_raw(&self, flags: &str) -> Result<Image, EngineError> {
        let raw = self
            .settle()
            .screenshot_raw(flags)
            .map_err(|e| error("screenshot-raw", &e))?;
        Ok(Image {
            width: raw.width,
            height: raw.height,
            stride: raw.stride,
            format: raw.format,
            data: raw.data,
        })
    }

    /// Sets the volume in percent (100 is unchanged). Posted
    /// ([`Engine::post`]).
    ///
    /// # Errors
    /// Fails when libmpv does not take the change.
    pub fn set_volume(&self, percent: f64) -> Result<(), EngineError> {
        self.post_double("volume", percent)
    }

    /// Posted ([`Engine::post`]).
    ///
    /// # Errors
    /// Fails when libmpv does not take the change.
    pub fn set_mute(&self, mute: bool) -> Result<(), EngineError> {
        self.post_flag("mute", mute)
    }

    /// Sets RVP's audio filter with this label (`Some("@label:filter")`) or
    /// removes it (`None`). Other filters in the chain are left alone.
    ///
    /// # Errors
    /// Fails when libmpv rejects the filter.
    pub fn set_audio_filter(&self, label: &str, entry: Option<&str>) -> Result<(), EngineError> {
        // Removing a filter that is not there fails; that is fine.
        drop(
            self.settle()
                .command("af", &["remove", &format!("@{label}")]),
        );
        match entry {
            Some(entry) => self
                .settle()
                .command("af", &["add", entry])
                .map_err(|e| error("af add", &e)),
            None => Ok(()),
        }
    }

    /// Puts an audio filter (`@label:...`) in front of the chain, replacing
    /// the one with the same label; `None` removes it. Other filters keep
    /// their places.
    ///
    /// # Errors
    /// Fails when libmpv rejects the filter.
    pub fn set_audio_filter_first(
        &self,
        label: &str,
        entry: Option<&str>,
    ) -> Result<(), EngineError> {
        drop(
            self.settle()
                .command("af", &["remove", &format!("@{label}")]),
        );
        match entry {
            Some(entry) => self
                .settle()
                .command("af", &["pre", entry])
                .map_err(|e| error("af pre", &e)),
            None => Ok(()),
        }
    }

    /// Removes the video filter with this label (`vf remove @label`); other
    /// filters keep their places.
    ///
    /// # Errors
    /// Fails when no filter has the label.
    pub fn remove_video_filter(&self, label: &str) -> Result<(), EngineError> {
        self.settle()
            .command("vf", &["remove", &format!("@{label}")])
            .map_err(|e| error("vf remove", &e))
    }

    /// Puts a video filter (`@label:...`) in front of the chain (`vf pre`).
    ///
    /// # Errors
    /// Fails when libmpv rejects the filter.
    pub fn prepend_video_filter(&self, entry: &str) -> Result<(), EngineError> {
        self.settle()
            .command("vf", &["pre", entry])
            .map_err(|e| error("vf pre", &e))
    }

    /// Next (`1`) or previous (`-1`) entry of mpv's playlist.
    ///
    /// # Errors
    /// Fails when there is no such entry.
    pub fn playlist_step(&self, step: i32) -> Result<(), EngineError> {
        let command = if step >= 0 {
            "playlist-next"
        } else {
            "playlist-prev"
        };
        self.settle()
            .command(command, &["weak"])
            .map_err(|e| error(command, &e))
    }

    /// The entries of mpv's playlist (file names or URLs as loaded), in
    /// order. Entries that disappear while reading are skipped.
    #[must_use]
    pub fn playlist(&self) -> Vec<String> {
        let count = self
            .settle()
            .get_property::<i64>("playlist-count")
            .unwrap_or(0);
        (0..count)
            .filter_map(|index| {
                self.settle()
                    .get_property::<String>(&format!("playlist/{index}/filename"))
                    .ok()
            })
            .collect()
    }

    /// Keeps the video's aspect ratio (`true`) or stretches it to the
    /// output (PotPlayer's "Fullscreen (Stretch)").
    ///
    /// # Errors
    /// Fails when libmpv rejects the value.
    pub fn set_keep_aspect(&self, keep: bool) -> Result<(), EngineError> {
        self.settle()
            .set_property("keepaspect", keep)
            .map_err(|e| error("keepaspect", &e))
    }

    /// Stops playback and clears the playlist.
    ///
    /// # Errors
    /// Fails when libmpv rejects the command.
    pub fn stop(&self) -> Result<(), EngineError> {
        self.pass_over();
        self.settle()
            .command("stop", &[])
            .map_err(|e| error("stop", &e))
    }

    /// Asks the core to shut down; a [`EngineEvent::Shutdown`] follows. Stop
    /// playback first (goal D rule 6).
    ///
    /// # Errors
    /// Fails when libmpv rejects the command.
    pub fn quit(&self) -> Result<(), EngineError> {
        self.settle()
            .command("quit", &[])
            .map_err(|e| error("quit", &e))
    }
}

/// (major, minor) of an `mpv-version` text.
fn parse_version(text: &str) -> (u32, u32) {
    let digits = text
        .trim_start_matches("mpv")
        .trim_start()
        .trim_start_matches('v');
    let mut parts = digits
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// An event's value, whose text is mpv's.
fn owned(data: &PropertyData<'_>) -> Value {
    match data {
        PropertyData::Flag(value) => Value::Flag(*value),
        PropertyData::Int64(value) => Value::Int(*value),
        PropertyData::Double(value) => Value::Double(*value),
        PropertyData::Str(value) | PropertyData::OsdStr(value) => Value::Text((*value).to_owned()),
    }
}

/// A posted change of a property.
fn setting(name: &str) -> Request {
    Request::Posted {
        name: name.to_owned(),
        moves: None,
        sets: None,
    }
}

/// The tracks in mpv's `track-list`, which it gives as JSON text.
pub(crate) fn parse_tracks(text: &str) -> Vec<Track> {
    let list: Vec<serde_json::Value> = serde_json::from_str(text).unwrap_or_default();
    let text = |value: &serde_json::Value| value.as_str().map(str::to_owned);
    list.iter()
        .filter_map(|track| {
            let kind = match track["type"].as_str()? {
                "audio" => TrackKind::Audio,
                "video" => TrackKind::Video,
                "sub" => TrackKind::Subtitle,
                _ => return None,
            };
            Some(Track {
                id: track["id"].as_i64()?,
                kind,
                title: text(&track["title"]),
                language: text(&track["lang"]),
                codec: text(&track["codec"]),
                selected: track["selected"].as_bool().unwrap_or(false),
                main_selection: track["main-selection"].as_i64(),
                external: track["external"].as_bool().unwrap_or(false),
                external_file: text(&track["external-filename"]),
                channels: track["demux-channel-count"].as_i64(),
                sample_rate: track["demux-samplerate"].as_i64(),
                bitrate: track["demux-bitrate"].as_i64(),
                album_art: track["albumart"].as_bool().unwrap_or(false),
                still: track["image"].as_bool().unwrap_or(false),
                rotation: track["demux-rotation"].as_i64(),
            })
        })
        .collect()
}

/// The chapters in mpv's `chapter-list`, as [`parse_tracks`].
pub(crate) fn parse_chapters(text: &str) -> Vec<Chapter> {
    let list: Vec<serde_json::Value> = serde_json::from_str(text).unwrap_or_default();
    list.iter()
        .map(|chapter| Chapter {
            title: chapter["title"].as_str().map(str::to_owned),
            time: chapter["time"].as_f64().unwrap_or(0.0),
        })
        .collect()
}

fn end_reason(reason: EndFileReason) -> EndReason {
    match reason {
        mpv_end_file_reason::Eof => EndReason::Eof,
        mpv_end_file_reason::Quit => EndReason::Quit,
        mpv_end_file_reason::Error => EndReason::Error,
        mpv_end_file_reason::Redirect => EndReason::Redirect,
        _ => EndReason::Stop,
    }
}

#[cfg(test)]
mod tests {
    use super::parse_version;

    #[test]
    fn versions_read_from_mpv_version() {
        assert_eq!(parse_version("mpv 0.37.0"), (0, 37));
        assert_eq!(parse_version("mpv v0.40.0-12-gabcdef"), (0, 40));
        assert_eq!(parse_version("mpv 0.38.0+git"), (0, 38));
        assert_eq!(parse_version("something"), (0, 0));
    }
}
