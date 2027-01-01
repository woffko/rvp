//! Motion smoothing's calibration (M18, the owner, 2026-11-07: "as SVP
//! does"): RVP measures once how many frames a second each of its
//! VapourSynth engines makes on this machine, at each preset and at 480p,
//! 720p, 1080p, 1440p and 2160p, and each file then starts at the best step of
//! the smoothing's ladder that keeps the rate with [`HEADROOM`] to spare,
//! instead of stepping down from a preset the machine cannot keep (each
//! step changes mpv's filter chain: about 100 dropped frames on the host).
//!
//! * The measurements run while nothing plays, one at a time on a thread
//!   of their own ([`Runner`]): a core without a window or sound plays a
//!   generated picture through the same script and filter entry as
//!   playback, its reserve of finished frames and its search included, at
//!   the measurement's rate ([`SOURCE_RATE`] to [`RATE`]), as fast as they
//!   go up to `rvp_engine::calibrate::SPEED` times real time. A file
//!   starting stops them; they go on when nothing plays, from what was
//!   measured by then, over a restart of RVP too. An engine's measurements
//!   count from the moment all of its own are there
//!   ([`Calibration::settled`]): above 1080p smoothing waits for them
//!   (D28), and who plays one film after the other would never get to the
//!   end of a run.
//! * The picture is what a film gives an engine to do: 10 bits, moving,
//!   with grain (`smoothing::CALIBRATION_PICTURE`). FFmpeg's test picture,
//!   taken until version 3, has 8 bits and mostly stands still: with it the
//!   calibration promised 75 frames a second for a film that got 48.
//! * Larger pictures are measured only while the last one could keep the
//!   rate, and not when the last one's rate, scaled by the pictures' pixel
//!   counts, falls short of it ([`next`]): RIFE at 2160p took the host's
//!   GPU down on 2026-10-18, and an engine is never pushed far past what
//!   it can do.
//! * MVTools runs another script on pictures larger than 1080p
//!   (`smoothing::large`: Fast and Medium search on a half-size copy), so a
//!   measurement stands only for pictures on its own side of that border
//!   ([`comparable`]), and the first larger size is measured on a wider
//!   guess ([`ACROSS_SHARE`]).
//! * What would take more than half of the machine's memory
//!   (`smoothing::Work::memory`) is not measured and counts as too slow:
//!   MVTools at 2160p works in 6 to 13 GB, and a machine short of memory
//!   stands still.
//! * The results go to `calibration.json` in the state folder with the
//!   machine's key: the processors, the graphics cards and their drivers,
//!   libmpv, the engines' files and [`VERSION`]. Another key measures again.
//!   An engine the results left out because it could not run then (RIFE
//!   (TensorRT) while its card slept, `crate::tensorrt`) is measured alone
//!   later, the others' measurements kept.
//! * NVIDIA Optical Flow (`fruc_vulkan`) needs mpv's Vulkan output and is
//!   not measured: up to 1080p the drop watch decides for it, and above
//!   that it never runs (`smoothing::Facts::refusal`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use rvp_engine::Engine as Mpv;

use crate::app::{App, UiRequest};
use crate::smoothing::{Engine, Preset};

/// The picture sizes measured, smallest first.
pub const SIZES: [(u32, u32); 5] = [
    (854, 480),
    (1280, 720),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

/// The engines measured, in order.
pub const ENGINES: [Engine; 5] = [
    Engine::MvTools,
    Engine::Rife,
    Engine::RifeHalf,
    Engine::RifeTrt,
    Engine::RifeTrtHalf,
];

/// Whether `engine` takes pictures of `width` x `height` at all: RIFE
/// (TensorRT)'s engines are built for ones up to
/// `smoothing::TRT_LARGEST` each way, and RIFE's half-size search on ncnn
/// gets no more pixels than that, upright or not.
#[must_use]
pub fn takes(engine: Engine, width: u32, height: u32) -> bool {
    let (most_wide, most_high) = crate::smoothing::TRT_LARGEST;
    if engine.is_trt() {
        width <= most_wide && height <= most_high
    } else {
        !engine.is_half() || pixels(width, height) <= pixels(most_wide, most_high)
    }
}

/// How long a measurement may take, its start included, and the build of a
/// TensorRT engine before it (two minutes on the host's RTX 30-series card,
/// more on smaller ones).
const MEASURE_LONGEST: Duration = Duration::from_mins(2);
const BUILD_LONGEST: Duration = Duration::from_mins(20);

/// Measures `probe`; when its script asked for a TensorRT engine in
/// `request` ([`crate::smoothing::Parts::request`]), builds that first.
///
/// # Errors
/// As `rvp_engine::calibrate::measure`, and when the engine cannot be built.
pub fn measure(
    probe: &rvp_engine::calibrate::Probe,
    request: &Path,
    cancel: &AtomicBool,
) -> Result<rvp_engine::calibrate::Measurement, String> {
    let once = || {
        rvp_engine::calibrate::measure(probe, cancel, MEASURE_LONGEST)
            .map_err(|error| error.to_string())
    };
    let _ = std::fs::remove_file(request);
    let measured = once();
    if !request.exists() {
        return measured;
    }
    crate::tensorrt::build_engine(request, cancel, BUILD_LONGEST)?;
    once()
}

/// The generated picture's rate and the rate the filters make of it: the
/// commonest case, film on a 60 Hz display.
pub const SOURCE_RATE: (u64, u64) = (24000, 1001);
pub const RATE: (u64, u64) = (60, 1);

/// The frames a second an engine must make over the ones a file shows.
pub const HEADROOM: f64 = 1.2;

/// What is measured: a new number measures again (the scripts, their
/// filter entries, the sizes or the rates changed). 2: the scripts look
/// for cuts (2026-11-08); 3: a moving camera is no cut any more, and its
/// frames are made too (2026-12-29); 4: a moving picture of 10 bits with
/// grain, MVTools' search on a half-size copy above 1080p and the reserve
/// of finished frames (2026-12-31).
pub const VERSION: u32 = 4;

/// The file in the state folder.
pub const FILE_NAME: &str = "calibration.json";

/// A filter whose rate stays below this share over the source's did not
/// run (as the drop watch judges, `smoothing::FilterWatch`).
const RAISED: f64 = 1.2;

/// A larger picture is still measured when the last one's rate, scaled by
/// the pixel counts, reaches this share of what a file needs: engines do
/// a little better on larger pictures than the pixel counts say.
const SCALED_SHARE: f64 = 0.8;

/// MVTools' first size above 1080p is measured when the last smaller one,
/// scaled to 1080p, reaches this share of what a file needs: it runs
/// another script there, whose search costs a fraction of the smaller
/// sizes', so their rate says little of it.
const ACROSS_SHARE: f64 = 0.5;

/// One measurement: the frames a second `engine` at `preset` made of a
/// `width` x `height` picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Point {
    pub engine: Engine,
    pub preset: Preset,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

/// The calibration's results.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Calibration {
    pub version: u32,
    /// The machine it was measured on ([`key`]).
    pub key: String,
    /// When, as `YYYY-MM-DD` (local).
    pub date: String,
    pub points: Vec<Point>,
    /// Engines that did not run here (their filter never raised the rate).
    pub failed: Vec<Engine>,
}

/// What of a machine's memory an engine may take ([`Work::memory`]) to be
/// measured, and so to run above 1080p: the rest is for the other programs.
///
/// [`Work::memory`]: crate::smoothing::Work::memory
const MEMORY_SHARE: f64 = 0.5;

/// Which engines and presets keep a file's rate, for the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fitting {
    /// One bit per engine and preset that keeps it.
    kept: u16,
    /// One bit per engine whose measurements are all there.
    known: u8,
}

impl Fitting {
    fn bit(engine: Engine, preset: Preset) -> Option<u8> {
        let row = ENGINES.iter().position(|known| *known == engine)?;
        let column = Preset::ALL.iter().position(|known| *known == preset)?;
        u8::try_from(row * Preset::ALL.len() + column).ok()
    }

    /// Whether `engine` at `preset` keeps the rate; engines the
    /// calibration does not measure (Blend, NVIDIA Optical Flow) do.
    #[must_use]
    pub fn fits(self, engine: Engine, preset: Preset) -> bool {
        Self::bit(engine, preset).is_none_or(|bit| self.kept & (1 << bit) != 0)
    }

    /// Whether the calibration can say anything of `engine`: it measures it,
    /// and has done so ([`Calibration::settled`]).
    #[must_use]
    pub fn knows(self, engine: Engine) -> bool {
        ENGINES
            .iter()
            .position(|known| *known == engine)
            .is_some_and(|row| self.known & (1 << row) != 0)
    }

    fn set(&mut self, engine: Engine, preset: Preset) {
        if let Some(bit) = Self::bit(engine, preset) {
            self.kept |= 1 << bit;
        }
    }
}

/// The pixels of a picture.
fn pixels(width: u32, height: u32) -> f64 {
    f64::from(width) * f64::from(height)
}

/// Whether a measurement of `engine` at one size says anything of
/// another: MVTools' only on the same side of `smoothing::large`.
fn comparable(engine: Engine, a: (u32, u32), b: (u32, u32)) -> bool {
    engine != Engine::MvTools
        || crate::smoothing::large(a.0, a.1) == crate::smoothing::large(b.0, b.1)
}

/// The most lines `points` (one engine's at one preset) keep at `needed`
/// frames a second, with every smaller size measured kept too: MVTools'
/// other script may keep 1440p where 1080p falls short. `None`: not the
/// smallest either.
fn kept_lines<'a>(points: impl Iterator<Item = &'a Point>, needed: f64) -> Option<u32> {
    let mut points: Vec<&Point> = points.collect();
    points.sort_by_key(|point| point.height);
    points
        .into_iter()
        .take_while(|point| point.fps >= needed)
        .last()
        .map(|point| point.height)
}

impl Calibration {
    /// Whether it was measured on the machine `key` describes, by this
    /// version of RVP's measurements.
    #[must_use]
    pub fn valid_for(&self, key: &str) -> bool {
        self.version == VERSION && self.key == key
    }

    /// The frames a second `engine` at `preset` makes of a `width` x
    /// `height` picture: the smallest size measured that is at least as
    /// large (no credit for a smaller picture), else the largest measured,
    /// scaled down by the pixel counts; only sizes that say something of
    /// this one ([`comparable`]). `None` when none was measured, and for
    /// RIFE above 1440p without a measurement as large: at 2160p it took a
    /// graphics card down.
    #[must_use]
    pub fn capacity(&self, engine: Engine, preset: Preset, width: u32, height: u32) -> Option<f64> {
        if !takes(engine, width, height) {
            return None;
        }
        let wanted = pixels(width, height);
        let mut measured: Vec<&Point> = self
            .points
            .iter()
            .filter(|point| {
                point.engine == engine
                    && point.preset == preset
                    && comparable(engine, (point.width, point.height), (width, height))
            })
            .collect();
        measured.sort_by(|a, b| pixels(a.width, a.height).total_cmp(&pixels(b.width, b.height)));
        if let Some(point) = measured
            .iter()
            .find(|point| pixels(point.width, point.height) >= wanted)
        {
            return Some(point.fps);
        }
        let (w, h) = crate::smoothing::TRT_LARGEST;
        if engine.is_rife() && wanted > pixels(w, h) {
            return None;
        }
        let largest = measured.last()?;
        Some(largest.fps * pixels(largest.width, largest.height) / wanted.max(1.0))
    }

    /// Whether `engine` was measured to its end, or does not run here. A run
    /// that a file stopped leaves some engines without measurements, and one
    /// with a part of them.
    #[must_use]
    pub fn settled(&self, engine: Engine) -> bool {
        self.failed.contains(&engine)
            || (self.points.iter().any(|point| point.engine == engine)
                && next(&self.points, &[engine], &self.failed).is_none())
    }

    /// Which engines and presets keep `fps` frames a second of a `width`
    /// x `height` file with [`HEADROOM`].
    #[must_use]
    pub fn fitting(&self, width: u32, height: u32, fps: f64) -> Fitting {
        let mut fitting = Fitting::default();
        for (row, engine) in ENGINES.into_iter().enumerate() {
            if self.settled(engine) {
                fitting.known |= 1 << row;
            }
            for preset in Preset::ALL {
                if !self.failed.contains(&engine)
                    && self
                        .capacity(engine, preset, width, height)
                        .is_some_and(|capacity| capacity >= HEADROOM * fps)
                {
                    fitting.set(engine, preset);
                }
            }
        }
        fitting
    }

    /// The largest measured size each engine and preset keeps at the
    /// measurement's rate, for the log and the notice, the presets that keep
    /// the same one together: "MVTools Fast/Medium up to 1440p, ...".
    #[must_use]
    pub fn summary(&self) -> String {
        let needed = HEADROOM * rate_fps(RATE);
        let mut parts = Vec::new();
        for engine in ENGINES {
            if self.failed.contains(&engine) {
                parts.push(format!("{} does not run here", engine.text()));
                continue;
            }
            let mut kept: Vec<(String, Option<u32>)> = Vec::new();
            for preset in Preset::ALL {
                let measured = || {
                    self.points
                        .iter()
                        .filter(move |point| point.engine == engine && point.preset == preset)
                };
                if measured().next().is_none() {
                    continue;
                }
                let height = kept_lines(measured(), needed);
                match kept.last_mut() {
                    Some((presets, last)) if *last == height => {
                        presets.push('/');
                        presets.push_str(preset.text());
                    }
                    _ => kept.push((preset.text().to_owned(), height)),
                }
            }
            parts.extend(kept.into_iter().map(|(presets, height)| match height {
                Some(height) => format!("{} {presets} up to {height}p", engine.text()),
                None => format!("{} {presets} below 480p", engine.text()),
            }));
        }
        parts.join(", ")
    }
}

/// A fraction's value.
#[must_use]
fn rate_fps(rate: (u64, u64)) -> f64 {
    // Rates are small numbers.
    #[allow(clippy::cast_precision_loss)]
    let fps = rate.0 as f64 / rate.1.max(1) as f64;
    fps
}

/// The next measurement after `done`: engine, preset and size, in the
/// order of [`ENGINES`], `Preset::ALL` and [`SIZES`]. An engine that is
/// missing or `failed` is left out; a larger size is left out once the
/// last one fell short of the rate, or would fall short of it scaled by
/// the pixel counts ([`SCALED_SHARE`]); MVTools' sizes above 1080p by a
/// guess of their own ([`ACROSS_SHARE`]).
#[must_use]
pub fn next(
    done: &[Point],
    available: &[Engine],
    failed: &[Engine],
) -> Option<(Engine, Preset, (u32, u32))> {
    let needed = HEADROOM * rate_fps(RATE);
    for engine in ENGINES {
        if !available.contains(&engine) || failed.contains(&engine) {
            continue;
        }
        for preset in Preset::ALL {
            let mut last: Option<&Point> = None;
            for size in SIZES {
                if !takes(engine, size.0, size.1) {
                    break;
                }
                let measured = done.iter().find(|point| {
                    point.engine == engine
                        && point.preset == preset
                        && (point.width, point.height) == size
                });
                if let Some(point) = measured {
                    last = Some(point);
                    continue;
                }
                if let Some(last) = last {
                    let at = (last.width, last.height);
                    let scaled = |to: (u32, u32)| {
                        last.fps * pixels(at.0, at.1) / pixels(to.0, to.1).max(1.0)
                    };
                    let worth = if comparable(engine, at, size) {
                        last.fps >= needed && scaled(size) >= SCALED_SHARE * needed
                    } else {
                        scaled((1920, 1080)) >= ACROSS_SHARE * needed
                    };
                    if !worth {
                        // The larger sizes of its own side fall away with
                        // it; those of the other have their own guess.
                        continue;
                    }
                }
                return Some((engine, preset, size));
            }
        }
    }
    None
}

/// The number of measurements [`next`] can still ask for, at most: for
/// the progress shown.
#[must_use]
pub fn most_left(done: &[Point], available: &[Engine], failed: &[Engine]) -> usize {
    let engines = ENGINES
        .iter()
        .filter(|engine| available.contains(engine) && !failed.contains(engine))
        .count();
    (engines * Preset::ALL.len() * SIZES.len()).saturating_sub(done.len())
}

/// The machine's key: `hardware` (the processors, the graphics cards and
/// their drivers, from the shell), libmpv's version and the engines'
/// files (their contents), with [`VERSION`]. Not the files' times: a
/// package update sets them all, and the calibration ran again for
/// engines that had not changed (the owner, 2026-11-14, the Linux audit's
/// L3).
#[must_use]
pub fn key(hardware: &str, mpv_version: &str, files: &[PathBuf]) -> String {
    let mut parts = vec![
        format!("v{VERSION}"),
        hardware.trim().to_owned(),
        mpv_version.trim().to_owned(),
    ];
    for file in files {
        let stamp = content_stamp(file);
        parts.push(format!(
            "{}={}",
            file.file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            stamp.unwrap_or_else(|| "missing".to_owned())
        ));
    }
    parts.join("; ")
}

/// A file's size and the SHA-256 of its first and last 64 KiB: what a
/// rebuilt library or another model changes (its header, its build ID),
/// read without the whole file (TensorRT's library is over 1 GB).
fn content_stamp(file: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    use std::io::{Read as _, Seek as _, SeekFrom};
    const SAMPLE: u64 = 64 * 1024;
    let mut open = std::fs::File::open(file).ok()?;
    let size = open.metadata().ok()?.len();
    let mut hash = Sha256::new();
    let mut buffer = Vec::new();
    open.by_ref().take(SAMPLE).read_to_end(&mut buffer).ok()?;
    if size > SAMPLE {
        open.seek(SeekFrom::Start(size.saturating_sub(SAMPLE).max(SAMPLE)))
            .ok()?;
        open.take(SAMPLE).read_to_end(&mut buffer).ok()?;
    }
    hash.update(&buffer);
    let digest = hash.finalize();
    let mut short = String::new();
    for byte in digest.iter().take(8) {
        // Writing to a String does not fail.
        let _ = write!(short, "{byte:02x}");
    }
    Some(format!("{size}:{short}"))
}

/// Reads the calibration in `folder`; `None` when there is none or it
/// cannot be read.
#[must_use]
pub fn load(folder: &Path) -> Option<Calibration> {
    let text = std::fs::read_to_string(folder.join(FILE_NAME)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Writes `calibration` to `folder` ([`crate::storage::write_atomic`]).
///
/// # Errors
/// Fails when the file cannot be written.
pub fn save(folder: &Path, calibration: &Calibration) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(calibration).map_err(std::io::Error::other)?;
    crate::storage::write_atomic(&folder.join(FILE_NAME), text.as_bytes())
}

/// What a calibration needs: the machine's key, the engines and their
/// files, where to write its script and results.
#[derive(Debug, Clone)]
pub struct Job {
    pub key: String,
    pub date: String,
    /// The engines this machine has (of [`ENGINES`]).
    pub available: Vec<Engine>,
    /// RIFE's plugin and model, MVTools' plugin, and RIFE (TensorRT)'s
    /// install folder and vs-mlrt's scripts (as the scripts take them).
    pub rife: Option<(PathBuf, PathBuf)>,
    pub mvtools: Option<PathBuf>,
    pub tensorrt: Option<(PathBuf, PathBuf)>,
    /// The half-size search's models for both (`crate::rife_half`).
    pub rife_half: Option<PathBuf>,
    pub tensorrt_half: Option<PathBuf>,
    /// The state folder: the script goes to its `vapoursynth`, the
    /// results to [`FILE_NAME`].
    pub folder: PathBuf,
    /// How long each measurement warms up and measures.
    pub warm_up: Duration,
    pub measure: Duration,
    /// The machine's memory in bytes, where the shell could tell
    /// ([`MEMORY_SHARE`]).
    pub memory: Option<u64>,
    /// Measurements not made again, and the engines that did not run then:
    /// an interrupted run's, or the other engines' (RIFE (TensorRT)
    /// installed since).
    pub kept: Vec<Point>,
    pub kept_failed: Vec<Engine>,
    /// What an interrupted run has measured counts. Not where finished
    /// results are measured again: they stand until the new ones are.
    pub adds: bool,
}

/// What the runner tells the window's thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A measurement starts.
    Started {
        engine: Engine,
        preset: Preset,
        width: u32,
        height: u32,
    },
    /// A measurement: done and the most left.
    Measured {
        point: Point,
        done: usize,
        left: usize,
    },
    /// An engine that did not run, and why.
    Failed { engine: Engine, why: String },
    /// What is there so far, written too: an engine is done, or the run
    /// stops ([`Job::adds`]).
    Partial(Calibration, Result<(), String>),
    /// All measured and written (`Err`: why the file was not).
    Finished(Calibration, Result<(), String>),
    /// Stopped: a file started.
    Cancelled,
}

/// The calibration's thread.
pub struct Runner {
    events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Runner {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Runner").finish_non_exhaustive()
    }
}

impl Runner {
    /// Starts measuring `job` on a thread of its own; returns at once.
    ///
    /// # Errors
    /// Fails when the thread cannot start.
    pub fn start(job: Job) -> std::io::Result<Self> {
        let (sender, events) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let thread = std::thread::Builder::new()
            .name("rvp-calibration".to_owned())
            .spawn(move || run(&job, &stop, &sender))?;
        Ok(Self {
            events,
            cancel,
            thread: Some(thread),
        })
    }

    /// The events since the last call.
    #[must_use]
    pub fn take(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Asks the thread to stop; the measurement in progress ends within a
    /// twentieth of a second.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

/// The thread: measures until [`next`] has nothing left, then writes the
/// results.
fn run(job: &Job, cancel: &AtomicBool, sender: &Sender<Event>) {
    let script = job
        .folder
        .join("vapoursynth")
        .join(crate::storage::process_file_name("rvp-calibrate", "vpy"));
    measure_all(job, &script, cancel, sender);
    let _ = std::fs::remove_file(&script);
}

/// [`run`]'s measurements with the script at `script`.
fn measure_all(job: &Job, script: &Path, cancel: &AtomicBool, sender: &Sender<Event>) {
    let mut calibration = Calibration {
        version: VERSION,
        key: job.key.clone(),
        date: job.date.clone(),
        points: job.kept.clone(),
        failed: job.kept_failed.clone(),
    };
    let files = crate::smoothing::Files {
        rife: job
            .rife
            .as_ref()
            .map(|(plugin, model)| (plugin.as_path(), model.as_path())),
        mvtools: job.mvtools.as_deref(),
        tensorrt: job
            .tensorrt
            .as_ref()
            .map(|(folder, scripts)| (folder.as_path(), scripts.as_path())),
        rife_half: job.rife_half.as_deref(),
        tensorrt_half: job.tensorrt_half.as_deref(),
    };
    let keep = |calibration: &Calibration| {
        if job.adds && (&calibration.points, &calibration.failed) != (&job.kept, &job.kept_failed) {
            let written = save(&job.folder, calibration).map_err(|error| error.to_string());
            drop(sender.send(Event::Partial(calibration.clone(), written)));
        }
    };
    let mut engine = None;
    while let Some(step) = next(&calibration.points, &job.available, &calibration.failed) {
        if engine.replace(step.0).is_some_and(|last| last != step.0) {
            keep(&calibration);
        }
        if cancel.load(Ordering::Relaxed)
            || !measure_step(job, &files, script, step, &mut calibration, cancel, sender)
        {
            keep(&calibration);
            drop(sender.send(Event::Cancelled));
            return;
        }
    }
    let written = save(&job.folder, &calibration).map_err(|error| error.to_string());
    drop(sender.send(Event::Finished(calibration, written)));
}

/// Why `work` is not for a machine with `installed` bytes of memory.
fn too_much_memory(work: &crate::smoothing::Work, installed: Option<u64>) -> Option<String> {
    let needed = work.memory()?;
    // Far inside f64's exact range.
    #[allow(clippy::cast_precision_loss)]
    let (needed, installed) = (needed as f64 / 1e9, installed? as f64 / 1e9);
    (needed > MEMORY_SHARE * installed).then(|| {
        format!(
            "{} at {}x{} takes about {needed:.0} GB, too much with {installed:.0} GB of memory",
            work.preset.text(),
            work.width,
            work.height
        )
    })
}

/// One measurement of [`run`]: writes the script, measures `step` and
/// records it in `calibration`; `false` when it was cancelled.
fn measure_step(
    job: &Job,
    files: &crate::smoothing::Files<'_>,
    script: &Path,
    (engine, preset, (width, height)): (Engine, Preset, (u32, u32)),
    calibration: &mut Calibration,
    cancel: &AtomicBool,
    sender: &Sender<Event>,
) -> bool {
    // A preset that fails where another of its engine ran only does not
    // keep the rate (RIFE's streams can run out of the card's memory); a
    // first failure leaves the engine out.
    let ran_before = calibration
        .points
        .iter()
        .any(|point| point.engine == engine);
    let fell_short = |calibration: &mut Calibration, why: String| {
        if ran_before {
            calibration.points.push(Point {
                engine,
                preset,
                width,
                height,
                fps: 0.0,
            });
        } else {
            calibration.failed.push(engine);
        }
        drop(sender.send(Event::Failed { engine, why }));
    };
    let work = crate::smoothing::Work {
        engine,
        preset,
        source: SOURCE_RATE,
        rate: RATE,
        width,
        height,
    };
    if let Some(why) = too_much_memory(&work, job.memory) {
        calibration.points.push(Point {
            engine,
            preset,
            width,
            height,
            fps: 0.0,
        });
        drop(sender.send(Event::Failed { engine, why }));
        return true;
    }
    // With cuts looked for, as a file plays by default (the picture has
    // none).
    let request = script.with_extension("json");
    let parts = crate::smoothing::Parts {
        scene: crate::smoothing::scene_threshold("normal"),
        calibration: true,
        request: Some(&request),
        ..crate::smoothing::Parts::default()
    };
    let text = crate::smoothing::script(&work, files, &parts);
    if let Err(error) = crate::storage::write_unflushed(script, text.as_bytes()) {
        fell_short(
            calibration,
            format!("the script cannot be written: {error}"),
        );
        return true;
    }
    drop(sender.send(Event::Started {
        engine,
        preset,
        width,
        height,
    }));
    let probe = rvp_engine::calibrate::Probe {
        width,
        height,
        rate: SOURCE_RATE,
        vf: crate::smoothing::filter_entry(&work, None, script),
        warm_up: job.warm_up,
        measure: job.measure,
        extra: Vec::new(),
    };
    match measure(&probe, &request, cancel) {
        Ok(measurement) if measurement.filter_fps >= RAISED * rate_fps(SOURCE_RATE) => {
            let point = Point {
                engine,
                preset,
                width,
                height,
                fps: measurement.speed * measurement.filter_fps,
            };
            calibration.points.push(point.clone());
            drop(sender.send(Event::Measured {
                point,
                done: calibration.points.len(),
                left: most_left(&calibration.points, &job.available, &calibration.failed),
            }));
        }
        Ok(measurement) => fell_short(
            calibration,
            format!(
                "its filter did not raise the rate ({:.3} fps): {}",
                measurement.filter_fps,
                measurement.errors.join("; ")
            ),
        ),
        Err(_) if cancel.load(Ordering::Relaxed) => return false,
        Err(error) => fell_short(calibration, error),
    }
    true
}

/// The log's line on results that could not be written.
fn log_not_written(written: Result<(), String>) {
    if let Err(error) = written {
        crate::log::report(
            crate::log::Level::Warning,
            &format!("calibration: {FILE_NAME} cannot be written: {error}"),
        );
    }
}

/// How long nothing has to play before a calibration starts on its own.
const IDLE: Duration = Duration::from_secs(5);

/// The calibration's state in the [`App`].
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The machine's description from the shell (`None` until told).
    hardware: Option<String>,
    /// The machine's memory in bytes, from the shell.
    memory: Option<u64>,
    /// libmpv's version, read when the player's core started.
    mpv_version: String,
    /// The results in force: measured on this machine, of an interrupted
    /// run only a part ([`App::calibration_complete`]).
    results: Option<Calibration>,
    /// The thread while it measures, its progress (done, most left) and
    /// the measurement it is at.
    runner: Option<Runner>,
    progress: (usize, usize),
    current: Option<String>,
    /// Since when nothing plays.
    idle_since: Option<Instant>,
    /// The calibration window asked for a run.
    asked: bool,
    /// The calibration window cancelled one: no run on its own until
    /// asked again.
    declined: bool,
    /// Runs only when asked (self-tests).
    manual: bool,
}

use std::time::Instant;

impl App {
    /// The player's core started: libmpv's version is part of the key.
    pub(crate) fn calibration_started(&mut self, engine: &Mpv) {
        self.calibration.mpv_version = engine.get_text("mpv-version").unwrap_or_default();
    }

    /// The machine's description (the processors, the graphics cards and
    /// their drivers), told by the shell once at start; the results
    /// measured on this machine are read from the state folder.
    pub fn set_hardware(&mut self, hardware: String) {
        self.calibration.hardware = Some(hardware);
        let key = self.calibration_key();
        self.calibration.results = key.and_then(|key| {
            load(self.state_dir()).filter(|calibration| calibration.valid_for(&key))
        });
        if let Some(results) = &self.calibration.results {
            crate::log::write(
                crate::log::Level::Info,
                &format!(
                    "calibration of {}{}: {}",
                    results.date,
                    if self.calibration_complete() {
                        ""
                    } else {
                        " (not finished)"
                    },
                    results.summary()
                ),
            );
        }
    }

    /// The machine's memory in bytes, told by the shell once at start.
    pub fn set_memory(&mut self, bytes: Option<u64>) {
        self.calibration.memory = bytes;
    }

    /// A self-test measures only when asked (`--calibrate`).
    pub fn set_calibration_manual(&mut self, manual: bool) {
        self.calibration.manual = manual;
    }

    /// The key of this machine's calibration: `None` until the shell has
    /// described it. (Tests write results of their own under it.)
    #[must_use]
    pub fn calibration_key(&self) -> Option<String> {
        let hardware = self.calibration.hardware.as_deref()?;
        let runtime = &self.smoothing.runtime;
        let mut files: Vec<PathBuf> = Vec::new();
        files.extend(runtime.mvtools_plugin.iter().cloned());
        if let Some((plugin, model)) = runtime.rife_files() {
            files.push(plugin.to_path_buf());
            files.push(model.to_path_buf());
        }
        // Whether the card's answer came or not (it comes after the key is
        // first read), and for whichever card.
        if self.tensorrt_present() {
            let folder = self.tensorrt_folder();
            files.push(folder.join(crate::tensorrt::VSTRT));
            files.push(folder.join("vsmlrt-cuda").join(crate::tensorrt::NVINFER));
        }
        Some(key(hardware, &self.calibration.mpv_version, &files))
    }

    /// The engines a calibration can measure here.
    fn calibration_engines(&self) -> Vec<Engine> {
        let runtime = &self.smoothing.runtime;
        ENGINES
            .into_iter()
            .filter(|engine| match engine {
                Engine::MvTools => runtime.has_mvtools(),
                Engine::Rife => runtime.rife_files().is_some(),
                Engine::RifeHalf => self.has_rife_half(),
                Engine::RifeTrt => self.tensorrt_installed(),
                Engine::RifeTrtHalf => {
                    self.tensorrt_installed() && self.smoothing.half.trt.is_some()
                }
                Engine::Automatic | Engine::Blend | Engine::FrucVulkan => false,
            })
            .collect()
    }

    /// What keeps the rate of a `width` x `height` file by the
    /// calibration, at the rate smoothing's target asks for (`None`: not
    /// calibrated, or nothing to judge).
    pub(crate) fn calibration_fitting(
        &self,
        width: u32,
        height: u32,
        source_fps: f64,
        display_fps: f64,
    ) -> Option<Fitting> {
        let results = self.calibration.results.as_ref()?;
        let rate = crate::smoothing::target_rate(
            &self.settings.smoothing.target,
            source_fps,
            display_fps,
        )?;
        (height > 0).then(|| results.fitting(width.max(1), height, rate_fps(rate)))
    }

    /// Whether a calibration is to run: smoothing is on, an engine can be
    /// measured, and this machine has none, or one that is not complete (or
    /// the settings window asked).
    fn calibration_due(&self) -> bool {
        let state = &self.calibration;
        // An installation of TensorRT under way adds an engine to measure:
        // it asks for its run when it ends. Whether the installation is
        // this card's is known a moment after the start, or once a card
        // that sleeps wakes (the others are measured meanwhile).
        state.hardware.is_some()
            && !self.tensorrt_installing()
            && !self.tensorrt_checking()
            && self.settings.smoothing.enabled
            && !self.calibration_engines().is_empty()
            && (state.asked || (!state.manual && !state.declined && !self.calibration_complete()))
    }

    /// Whether the results in force have all that can be measured here. Not
    /// those of a run a file stopped, nor without RIFE (TensorRT), whose
    /// card slept then (the key names its files whether the card answered or
    /// not).
    fn calibration_complete(&self) -> bool {
        self.calibration.results.as_ref().is_some_and(|results| {
            next(
                &results.points,
                &self.calibration_engines(),
                &results.failed,
            )
            .is_none()
        })
    }

    /// Whether the calibration in force measured `engine` (RIFE
    /// (TensorRT)'s engine is built then).
    #[must_use]
    pub(crate) fn calibration_measured(&self, engine: Engine) -> bool {
        self.calibration.results.as_ref().is_some_and(|results| {
            !results.failed.contains(&engine)
                && results.settled(engine)
                && results
                    .points
                    .iter()
                    .any(|point| point.engine == engine && point.fps > 0.0)
        })
    }

    /// The calibration window's Start: pauses playback and measures at the
    /// next tick.
    pub fn calibrate_now(&mut self, engine: &Mpv) {
        self.calibration.asked = true;
        self.calibration.declined = false;
        if self.model.playing() {
            drop(engine.set_pause(true));
        }
    }

    /// The command line's `--calibrate`: measures as soon as nothing plays.
    pub fn calibrate_at_start(&mut self) {
        self.calibration.asked = true;
    }

    /// Measures `engines` as soon as nothing plays, keeping the others'
    /// measurements (engines just installed).
    pub(crate) fn calibrate_engines(&mut self, engines: &[Engine]) {
        self.calibration.asked = true;
        self.forget_measurements(engines);
    }

    /// Takes what was measured of `engines` out of the results in force and
    /// the file: their files go, or came anew, and with them the engines
    /// the calibration builds.
    pub(crate) fn forget_measurements(&mut self, engines: &[Engine]) {
        let folder = self.state_dir().to_path_buf();
        let Some(results) = &mut self.calibration.results else {
            return;
        };
        let measured = (results.points.len(), results.failed.len());
        results
            .points
            .retain(|point| !engines.contains(&point.engine));
        results.failed.retain(|engine| !engines.contains(engine));
        if (results.points.len(), results.failed.len()) != measured {
            log_not_written(save(&folder, results).map_err(|error| error.to_string()));
        }
    }

    /// A run that Remove stopped still tells what it had measured.
    fn forget_removed(&mut self) {
        if !self.tensorrt_present() {
            self.forget_measurements(&[Engine::RifeTrt, Engine::RifeTrtHalf]);
        }
    }

    /// Whether the calibration in force found that `engine` does not run
    /// here.
    #[must_use]
    pub(crate) fn calibration_failed(&self, engine: Engine) -> bool {
        self.calibration
            .results
            .as_ref()
            .is_some_and(|results| results.failed.contains(&engine))
    }

    /// Stops a calibration that runs (its files are about to go), without
    /// the Cancel's "none on its own until Start".
    pub(crate) fn stop_calibration_run(&self) {
        if let Some(runner) = &self.calibration.runner {
            runner.cancel();
        }
    }

    /// The calibration window's Cancel: stops the run; none starts on its
    /// own until Start.
    pub fn cancel_calibration(&mut self) {
        self.calibration.asked = false;
        self.calibration.declined = true;
        if let Some(runner) = &self.calibration.runner {
            runner.cancel();
        }
    }

    /// Once a second: the runner's news, a stop when a file plays, a
    /// start after a moment when nothing does. A finished calibration
    /// plans the file that is open again.
    pub fn calibration_tick(&mut self, engine: &Mpv, now: Instant) -> Option<UiRequest> {
        let events = self
            .calibration
            .runner
            .as_ref()
            .map(Runner::take)
            .unwrap_or_default();
        let finished = events
            .iter()
            .any(|event| matches!(event, Event::Finished(..)));
        let mut changed = false;
        for event in events {
            changed |= self.calibration_event(event);
        }
        if changed {
            self.smoothing.forget_steps();
            self.apply_smoothing(engine);
        }
        if finished {
            return Some(UiRequest::Osd(format!(
                "Motion smoothing calibrated: {}",
                self.calibration
                    .results
                    .as_ref()
                    .map(Calibration::summary)
                    .unwrap_or_default()
            )));
        }
        if self.model.playing() {
            self.calibration.idle_since = None;
            if let Some(runner) = &self.calibration.runner {
                runner.cancel();
            }
            return None;
        }
        let since = *self.calibration.idle_since.get_or_insert(now);
        if self.calibration.runner.is_some()
            || !self.calibration_due()
            || (!self.calibration.asked && now.duration_since(since) < IDLE)
        {
            return None;
        }
        self.start_calibration()
    }

    /// What the next run need not measure again: the measurements it keeps,
    /// the engines that did not run, and whether it adds to the results in
    /// force ([`Job::adds`]).
    fn calibration_kept(&self) -> (Vec<Point>, Vec<Engine>, bool) {
        let complete = self.calibration_complete();
        match &self.calibration.results {
            // Asked for again: everything anew.
            Some(_) if complete => (Vec::new(), Vec::new(), false),
            // A run goes on where it was stopped.
            Some(results) => (results.points.clone(), results.failed.clone(), true),
            None => (Vec::new(), Vec::new(), true),
        }
    }

    /// Starts the runner; a notice when it cannot start.
    fn start_calibration(&mut self) -> Option<UiRequest> {
        let key = self.calibration_key()?;
        self.make_half_models();
        let available = self.calibration_engines();
        let (kept, kept_failed, adds) = self.calibration_kept();
        let runtime = &self.smoothing.runtime;
        let job = Job {
            key,
            date: crate::log::local_time().chars().take(10).collect(),
            memory: self.calibration.memory,
            kept,
            kept_failed,
            adds,
            available,
            rife: runtime
                .rife_files()
                .map(|(plugin, model)| (plugin.to_path_buf(), model.to_path_buf())),
            mvtools: runtime.mvtools_plugin.clone(),
            tensorrt: runtime
                .tensorrt_scripts()
                .filter(|_| self.tensorrt_installed())
                .map(|scripts| (self.tensorrt_folder(), scripts.to_path_buf())),
            rife_half: self.smoothing.half.ncnn.clone(),
            tensorrt_half: self.smoothing.half.trt.clone(),
            folder: self.state_dir().to_path_buf(),
            warm_up: Duration::from_millis(1500),
            measure: Duration::from_millis(2500),
        };
        self.calibration.asked = false;
        match Runner::start(job) {
            Ok(runner) => {
                crate::log::write_plain(
                    crate::log::Level::Info,
                    "calibration: measuring the smoothing engines while nothing plays",
                );
                self.calibration.runner = Some(runner);
                self.calibration.progress = (0, 0);
                Some(UiRequest::Osd(
                    "Motion smoothing: calibrating while nothing plays".to_owned(),
                ))
            }
            Err(error) => {
                let text = format!("Motion smoothing: the calibration cannot start: {error}");
                crate::log::report(crate::log::Level::Warning, &text);
                Some(UiRequest::Message(text))
            }
        }
    }

    /// One event of the runner; `true` when it changed the results in force.
    fn calibration_event(&mut self, event: Event) -> bool {
        match event {
            Event::Started {
                engine,
                preset,
                width,
                height,
            } => {
                self.calibration.current = Some(format!(
                    "{} {} {width}x{height}",
                    engine.text(),
                    preset.text()
                ));
                false
            }
            Event::Measured { point, done, left } => {
                crate::log::write_plain(
                    crate::log::Level::Info,
                    &format!(
                        "calibration: {} {} at {}x{}: {:.0} frames a second",
                        point.engine.text(),
                        point.preset.text(),
                        point.width,
                        point.height,
                        point.fps
                    ),
                );
                self.calibration.progress = (done, left);
                false
            }
            Event::Failed { engine, why } => {
                crate::log::write(
                    crate::log::Level::Warning,
                    &format!("calibration: {} did not run: {why}", engine.text()),
                );
                false
            }
            Event::Partial(calibration, written) => {
                log_not_written(written);
                self.calibration.results = Some(calibration);
                self.forget_removed();
                true
            }
            Event::Finished(calibration, written) => {
                log_not_written(written);
                crate::log::write_plain(
                    crate::log::Level::Info,
                    &format!("calibration: done: {}", calibration.summary()),
                );
                self.calibration.results = Some(calibration);
                self.forget_removed();
                self.calibration.runner = None;
                self.calibration.current = None;
                true
            }
            Event::Cancelled => {
                crate::log::write_plain(crate::log::Level::Info, "calibration: stopped");
                self.calibration.runner = None;
                self.calibration.current = None;
                false
            }
        }
    }

    /// The calibration for the settings window: its state, date, the
    /// largest size each engine and preset keeps at 60 frames a second
    /// (`height` 0: below 480p) of the engines measured to their end, the
    /// engines that did not run, the progress of a run, and whether motion
    /// smoothing is on (`smoothing`): no run starts while it is off, not
    /// even one asked for.
    #[must_use]
    pub fn calibration_status(&self) -> serde_json::Value {
        let state = &self.calibration;
        let mut rows = Vec::new();
        let mut failed = Vec::new();
        if let Some(results) = &state.results {
            let needed = HEADROOM * rate_fps(RATE);
            for engine in ENGINES {
                if results.failed.contains(&engine) {
                    failed.push(engine.text());
                    continue;
                }
                if !results.settled(engine) {
                    continue;
                }
                for preset in Preset::ALL {
                    let points: Vec<&Point> = results
                        .points
                        .iter()
                        .filter(|point| point.engine == engine && point.preset == preset)
                        .collect();
                    if points.is_empty() {
                        continue;
                    }
                    let height = kept_lines(points.into_iter(), needed).unwrap_or(0);
                    rows.push(serde_json::json!({
                        "engine": engine.text(),
                        "preset": preset.text(),
                        "height": height,
                    }));
                }
            }
        }
        let status = if state.runner.is_some() {
            "running"
        } else if self.calibration_complete() {
            "measured"
        } else if self.calibration_engines().is_empty() {
            "unavailable"
        } else if state.declined {
            "cancelled"
        } else if state.results.is_some() {
            "unfinished"
        } else {
            "waiting"
        };
        serde_json::json!({
            "state": status,
            "date": state.results.as_ref().map(|results| results.date.clone()),
            "rows": rows,
            "failed": failed,
            "done": state.progress.0,
            "left": state.progress.1,
            "current": state.current,
            "playing": self.model.playing(),
            "smoothing": self.settings.smoothing.enabled,
            "now": self.smoothing_plan().text(),
            "instead": self.smoothing_instead(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_follows_the_engines_contents_not_their_times() {
        let dir =
            std::env::temp_dir().join(format!("rvp-calibration-contents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let plugin = dir.join("libmvtools.so");
        std::fs::write(&plugin, vec![7u8; 200_000]).expect("plugin");
        let files = [plugin.clone()];
        let before = key("cpu; cards", "mpv 0.41", &files);
        // A package update touches every file: the same key.
        let file = std::fs::File::options()
            .write(true)
            .open(&plugin)
            .expect("open");
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
            .expect("time");
        drop(file);
        assert_eq!(key("cpu; cards", "mpv 0.41", &files), before);
        // Another build of the plugin: another key.
        let mut changed = vec![7u8; 200_000];
        changed[10] = 8;
        std::fs::write(&plugin, changed).expect("plugin");
        assert_ne!(key("cpu; cards", "mpv 0.41", &files), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn point(engine: Engine, preset: Preset, size: (u32, u32), fps: f64) -> Point {
        Point {
            engine,
            preset,
            width: size.0,
            height: size.1,
            fps,
        }
    }

    /// The measurements [`next`] asks for when each engine and preset
    /// makes `fps(engine, preset, size)` frames a second.
    fn order(
        available: &[Engine],
        fps: impl Fn(Engine, Preset, (u32, u32)) -> f64,
    ) -> Vec<(Engine, Preset, u32)> {
        let mut done = Vec::new();
        let mut asked = Vec::new();
        while let Some((engine, preset, size)) = next(&done, available, &[]) {
            asked.push((engine, preset, size.1));
            done.push(point(engine, preset, size, fps(engine, preset, size)));
            assert!(asked.len() <= 24, "{asked:?}");
        }
        asked
    }

    #[test]
    fn larger_pictures_are_measured_only_while_they_could_keep_the_rate() {
        // The host's RIFE: 113 frames a second at 720p, about 2.25 times
        // fewer at 1080p (50 scaled, under 0.8 of the 72 needed): 1080p is
        // not measured, nor anything larger.
        let rife =
            |_: Engine, _: Preset, size: (u32, u32)| 113.0 * 921_600.0 / pixels(size.0, size.1);
        assert_eq!(
            order(&[Engine::Rife], rife),
            [
                (Engine::Rife, Preset::Fast, 480),
                (Engine::Rife, Preset::Fast, 720),
                (Engine::Rife, Preset::Medium, 480),
                (Engine::Rife, Preset::Medium, 720),
                (Engine::Rife, Preset::Quality, 480),
                (Engine::Rife, Preset::Quality, 720),
            ]
        );
        // The test VM's two processors: about 80 frames a second at 480p,
        // 36 scaled to 720p, under 0.8 of the 72 needed: each preset stops
        // at 480p.
        let vm = |_: Engine, _: Preset, size: (u32, u32)| 80.0 * 409_920.0 / pixels(size.0, size.1);
        assert_eq!(order(&[Engine::MvTools], vm).len(), 3);
        // A strong CPU: 600 at 720p goes on to 2160p, measured once
        // there although its 67 falls short of 72: 1440p's 150, scaled by
        // the pixels, reached 0.8 of it.
        let mvtools =
            |_: Engine, _: Preset, size: (u32, u32)| 600.0 * 921_600.0 / pixels(size.0, size.1);
        let asked = order(&[Engine::MvTools], mvtools);
        assert_eq!(asked.len(), 15);
        assert!(asked.contains(&(Engine::MvTools, Preset::Quality, 2160)));
        // Nothing is asked of a missing engine, nor of a failed one.
        assert_eq!(next(&[], &[], &[]), None);
        assert_eq!(next(&[], &[Engine::Rife], &[Engine::Rife]), None);
    }

    #[test]
    fn rife_through_tensorrt_is_measured_and_fits_up_to_its_engines_largest() {
        // The host's TensorRT: 316 frames a second at 720p; 1440p's 99
        // scaled to 2160p would be measured, but the engine stops at 1440p.
        let trt =
            |_: Engine, _: Preset, size: (u32, u32)| 316.0 * 921_600.0 / pixels(size.0, size.1);
        let asked = order(&[Engine::RifeTrt], trt);
        assert!(
            asked
                .iter()
                .all(|(engine, _, height)| *engine == Engine::RifeTrt && *height <= 1440),
            "{asked:?}"
        );
        assert!(asked.contains(&(Engine::RifeTrt, Preset::Quality, 1440)));
        let calibration = Calibration {
            version: VERSION,
            points: vec![point(Engine::RifeTrt, Preset::Medium, (2560, 1440), 300.0)],
            ..Calibration::default()
        };
        assert_eq!(
            calibration.capacity(Engine::RifeTrt, Preset::Medium, 3840, 2160),
            None
        );
        assert!(
            calibration
                .fitting(2560, 1440, 60.0)
                .fits(Engine::RifeTrt, Preset::Medium)
        );
        assert!(
            !calibration
                .fitting(3840, 2160, 60.0)
                .fits(Engine::RifeTrt, Preset::Medium)
        );
    }

    /// RIFE at 2160p took a graphics card down: a slower display's rate
    /// does not get it there by a guess from 1440p.
    #[test]
    fn rife_above_1440p_runs_as_measured_only() {
        let at_1440p = |engine| Calibration {
            version: VERSION,
            points: vec![point(engine, Preset::Medium, (2560, 1440), 100.0)],
            ..Calibration::default()
        };
        let fits = |calibration: &Calibration, engine, (width, height), fps| {
            calibration
                .fitting(width, height, fps)
                .fits(engine, Preset::Medium)
        };
        for engine in [Engine::Rife, Engine::RifeHalf, Engine::RifeTrt] {
            let calibration = at_1440p(engine);
            assert!(fits(&calibration, engine, (2560, 1440), 30.0));
            for size in [(3840, 2160), (3840, 1600), (3200, 1800)] {
                assert!(!fits(&calibration, engine, size, 30.0), "{engine:?}");
            }
        }
        let mut calibration = at_1440p(Engine::Rife);
        calibration
            .points
            .push(point(Engine::Rife, Preset::Medium, (3840, 2160), 60.0));
        assert!(fits(&calibration, Engine::Rife, (3840, 2160), 30.0));
        assert!(fits(&calibration, Engine::Rife, (3840, 1600), 30.0));
        // MVTools runs on the processor.
        let calibration = at_1440p(Engine::MvTools);
        assert!(fits(&calibration, Engine::MvTools, (3840, 2160), 30.0));
    }

    /// TensorRT's engines have sides, the half-size search on ncnn only a
    /// number of pixels.
    #[test]
    fn upright_pictures_get_the_half_size_search() {
        assert!(takes(Engine::RifeHalf, 1080, 1920));
        assert!(takes(Engine::RifeHalf, 1440, 2560));
        assert!(!takes(Engine::RifeHalf, 3840, 2160));
        assert!(!takes(Engine::RifeTrtHalf, 1080, 1920));
        assert!(takes(Engine::RifeTrtHalf, 2560, 1440));
        assert!(takes(Engine::Rife, 3840, 2160));
    }

    #[test]
    fn an_engine_added_later_is_measured_alone() {
        // MVTools and RIFE were measured; only RIFE (TensorRT) is asked for.
        let kept = vec![
            point(Engine::MvTools, Preset::Fast, (854, 480), 480.0),
            point(Engine::Rife, Preset::Fast, (854, 480), 90.0),
        ];
        let (engine, _, size) = next(&kept, &[Engine::RifeTrt], &[]).expect("a step");
        assert_eq!((engine, size), (Engine::RifeTrt, (854, 480)));
    }

    /// Every measurement [`next`] asks for of `engine`, at `fps` for 1080p
    /// and by the pixels for the rest.
    fn whole(engine: Engine, fps: f64) -> Vec<Point> {
        let mut done = Vec::new();
        while let Some((engine, preset, size)) = next(&done, &[engine], &[]) {
            let fps = fps * pixels(1920, 1080) / pixels(size.0, size.1);
            // Whole numbers come back from JSON as they were.
            done.push(point(engine, preset, size, fps.round()));
        }
        done
    }

    #[test]
    fn an_engine_counts_once_its_measurements_are_all_there() {
        let mut results = Calibration {
            version: VERSION,
            points: whole(Engine::MvTools, 400.0),
            failed: vec![Engine::Rife],
            ..Calibration::default()
        };
        assert!(results.settled(Engine::MvTools));
        assert!(results.settled(Engine::Rife));
        assert!(!results.settled(Engine::RifeTrt));
        let fitting = results.fitting(2560, 1440, 60.0);
        assert!(fitting.knows(Engine::MvTools) && fitting.knows(Engine::Rife));
        assert!(!fitting.knows(Engine::RifeTrt) && !fitting.knows(Engine::FrucVulkan));
        // One short: nothing is said of the engine yet.
        results.points.pop();
        assert!(!results.settled(Engine::MvTools));
        assert!(!results.fitting(2560, 1440, 60.0).knows(Engine::MvTools));
    }

    /// An app with MVTools' and RIFE's files (stand-ins: nothing loads them)
    /// and smoothing on, in a folder of its own.
    fn with_engines(name: &str) -> (App, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("rvp-calibration-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        let mut settings = crate::Settings::default();
        settings.smoothing.enabled = true;
        let mut app = App::new(settings, &dir.join("state")).expect("app");
        let model = Path::new("rife/models").join(crate::smoothing::RIFE_MODEL);
        for file in [
            Path::new("vs-plugins/libmvtools.so"),
            Path::new("rife/librife_windows_x86-64.dll"),
            Path::new("rife/librife_linux_x86-64.so"),
            &model.join("flownet.param"),
        ] {
            let file = dir.join(file);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
            std::fs::write(file, "a stand-in").expect("file");
        }
        app.smoothing.runtime = crate::smoothing::Runtime::probe(Some(&dir.join("vsscript")));
        app.set_hardware("cpu; cards".to_owned());
        assert_eq!(app.calibration_engines(), [Engine::MvTools, Engine::Rife]);
        (app, dir)
    }

    /// A film stops the run: what was measured counts, over a restart too,
    /// and the next run goes on from there.
    #[test]
    fn an_interrupted_calibration_goes_on_where_it_stopped() {
        let (mut app, dir) = with_engines("interrupted");
        assert_eq!(app.calibration_status()["state"], "waiting");
        assert!(app.calibration_due());
        assert_eq!(app.calibration_kept(), (Vec::new(), Vec::new(), true));
        // MVTools is done, RIFE has one measurement.
        let mut points = whole(Engine::MvTools, 400.0);
        points.push(point(Engine::Rife, Preset::Fast, (854, 480), 90.0));
        let partial = Calibration {
            version: VERSION,
            key: app.calibration_key().expect("key"),
            date: "2026-12-31".to_owned(),
            points: points.clone(),
            failed: Vec::new(),
        };
        save(app.state_dir(), &partial).expect("written");
        assert!(app.calibration_event(Event::Partial(partial, Ok(()))));
        assert!(!app.calibration_event(Event::Cancelled));
        for restarted in [false, true] {
            if restarted {
                app.set_hardware("cpu; cards".to_owned());
            }
            let status = app.calibration_status();
            assert_eq!(status["state"], "unfinished", "{status}");
            // The rows are the finished engine's.
            assert!(
                status["rows"].as_array().is_some_and(
                    |rows| rows.len() == 3 && rows.iter().all(|row| row["engine"] == "MVTools")
                ),
                "{status}"
            );
            assert!(app.calibration_measured(Engine::MvTools));
            assert!(!app.calibration_measured(Engine::Rife));
            assert!(app.calibration_due());
            assert_eq!(app.calibration_kept(), (points.clone(), Vec::new(), true));
        }
        // All there: measured; asked for again, everything anew, and those
        // results stand until the new ones are complete.
        points.pop();
        points.extend(whole(Engine::Rife, 50.0));
        app.calibration.results.as_mut().expect("results").points = points;
        assert_eq!(app.calibration_status()["state"], "measured");
        assert!(!app.calibration_due());
        assert_eq!(app.calibration_kept(), (Vec::new(), Vec::new(), false));
        // An engine installed since is measured alone, even when that run
        // is stopped before its first measurement.
        app.calibrate_engines(&[Engine::Rife]);
        for _ in 0..2 {
            let (kept, failed, adds) = app.calibration_kept();
            assert_eq!(kept, whole(Engine::MvTools, 400.0));
            assert!(failed.is_empty() && adds);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The thread's part of it: an engine done and a run stopped each hand
    /// over what is there and write it, and a repeated run leaves the
    /// results in force alone.
    #[test]
    fn a_stopped_run_hands_over_what_it_measured() {
        let (app, dir) = with_engines("stopped");
        let job = |kept: Vec<Point>, adds| Job {
            key: "machine".to_owned(),
            date: "2026-12-31".to_owned(),
            available: vec![Engine::MvTools, Engine::Rife],
            rife: None,
            mvtools: None,
            tensorrt: None,
            rife_half: None,
            tensorrt_half: None,
            folder: app.state_dir().to_path_buf(),
            warm_up: Duration::ZERO,
            measure: Duration::ZERO,
            // Room for no large picture: those are settled unmeasured.
            memory: Some(4_000_000_000),
            kept,
            kept_failed: Vec::new(),
            adds,
        };
        // All but MVTools' large pictures measured before; the script cannot
        // be written (its folder is a file), so RIFE fails at once.
        let small: Vec<Point> = whole(Engine::MvTools, 400.0)
            .into_iter()
            .filter(|point| point.height <= 1080)
            .collect();
        let script = dir.join("vs-plugins/libmvtools.so/no.vpy");
        for adds in [true, false] {
            let _ = std::fs::remove_file(app.state_dir().join(FILE_NAME));
            let (sender, events) = channel();
            let cancel = AtomicBool::new(false);
            measure_all(&job(small.clone(), adds), &script, &cancel, &sender);
            let events: Vec<Event> = events.try_iter().collect();
            let partial = events.iter().find_map(|event| match event {
                Event::Partial(calibration, Ok(())) => Some(calibration),
                _ => None,
            });
            assert_eq!(partial.is_some(), adds, "{events:?}");
            // MVTools' large pictures stopped at the memory, before their
            // script was written.
            let whys: Vec<&str> = events
                .iter()
                .filter_map(|event| match event {
                    Event::Failed {
                        engine: Engine::MvTools,
                        why,
                    } => Some(why.as_str()),
                    _ => None,
                })
                .collect();
            assert!(
                !whys.is_empty() && whys.iter().all(|why| why.contains("GB of memory")),
                "{whys:?}"
            );
            if let Some(partial) = partial {
                assert!(partial.settled(Engine::MvTools) && !partial.settled(Engine::Rife));
                // Too large for the memory: not measured, and too slow.
                assert_eq!(
                    partial.capacity(Engine::MvTools, Preset::Medium, 2560, 1440),
                    Some(0.0)
                );
            }
            assert!(
                matches!(events.last(), Some(Event::Finished(all, Ok(())))
                    if all.failed == [Engine::Rife]),
                "{events:?}"
            );
            // Stopped before the first measurement: nothing new, nothing
            // handed over (after one: `tests/smoothing.rs`).
            let _ = std::fs::remove_file(app.state_dir().join(FILE_NAME));
            let (sender, events) = channel();
            measure_all(
                &job(small.clone(), adds),
                &script,
                &AtomicBool::new(true),
                &sender,
            );
            assert_eq!(events.try_iter().collect::<Vec<_>>(), [Event::Cancelled]);
            assert_eq!(load(app.state_dir()), None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picture_too_large_for_the_memory_is_not_measured() {
        let work = |preset, width, height| crate::smoothing::Work {
            engine: Engine::MvTools,
            preset,
            source: SOURCE_RATE,
            rate: RATE,
            width,
            height,
        };
        let gigabytes = |count: u64| Some(count * 1_000_000_000);
        // 16 GB: 1440p at every preset and Fast at 2160p; Medium there takes
        // over half.
        for (preset, size, fits) in [
            (Preset::Quality, (2560, 1440), true),
            (Preset::Fast, (3840, 2160), true),
            (Preset::Medium, (3840, 2160), false),
            (Preset::Quality, (3840, 2160), false),
        ] {
            let why = too_much_memory(&work(preset, size.0, size.1), gigabytes(16));
            assert_eq!(why.is_none(), fits, "{preset:?} {size:?}: {why:?}");
        }
        assert_eq!(
            too_much_memory(&work(Preset::Quality, 3840, 2160), gigabytes(32)),
            None
        );
        // Up to 1080p nothing changes, nor where the memory is not known.
        assert_eq!(
            too_much_memory(&work(Preset::Quality, 1920, 1080), gigabytes(2)),
            None
        );
        assert_eq!(
            too_much_memory(&work(Preset::Quality, 3840, 2160), None),
            None
        );
    }

    /// The calibration with TensorRT installed, on a laptop whose NVIDIA
    /// card sleeps when RVP starts: MVTools is measured at once, RIFE
    /// (TensorRT) alone once the card woke and said the installation is
    /// its own.
    #[test]
    fn a_sleeping_card_holds_only_rife_through_tensorrt() {
        use crate::tensorrt::Answer;
        if crate::tensorrt::archives().is_empty() {
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("rvp-calibration-asleep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A runtime with MVTools and the package's vs-mlrt.
        let runtime = dir.join("runtime");
        let vs_mlrt = runtime.join("vs-mlrt");
        for (file, _) in crate::tensorrt::PACKAGE_FILES
            .iter()
            .chain([&("vsmlrt.py", "")])
        {
            let path = vs_mlrt.join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(&path, file).expect("file");
        }
        let mut settings = crate::Settings::default();
        settings.smoothing.enabled = true;
        let mut app = App::new(settings, &dir.join("state")).expect("app");
        app.smoothing.runtime =
            crate::smoothing::Runtime::probe(Some(&runtime.join("vsscript.dll")));
        app.set_hardware("cpu; cards".to_owned());
        let card = app.tensorrt_asked_for_tests("sm86");
        // While nvidia-smi answers (a moment), the calibration waits.
        assert!(app.tensorrt_checking());
        assert!(!app.calibration_due());
        // The card sleeps: the other engines are measured meanwhile.
        card.send(Answer::Asleep).expect("send");
        assert!(!app.tensorrt_answer());
        assert!(!app.tensorrt_checking());
        assert_eq!(app.calibration_engines(), [Engine::MvTools]);
        assert!(app.calibration_due());
        app.calibration.results = Some(Calibration {
            version: VERSION,
            key: app.calibration_key().expect("key"),
            date: "2026-11-21".to_owned(),
            points: whole(Engine::MvTools, 400.0),
            failed: Vec::new(),
        });
        assert!(!app.calibration_due());
        // It woke and answered: RIFE (TensorRT) is due, measured alone.
        card.send(Answer::Card(Some("sm86".to_owned())))
            .expect("send");
        assert!(app.tensorrt_answer());
        assert!(app.tensorrt_installed());
        assert!(app.calibration_due());
        let kept = app.calibration_kept();
        assert_eq!(kept, (whole(Engine::MvTools, 400.0), Vec::new(), true));
        // Not after the calibration window's Cancel, nor in a self-test.
        app.calibration.declined = true;
        assert!(!app.calibration_due());
        app.calibration.declined = false;
        app.calibration.manual = true;
        assert!(!app.calibration_due());
        app.calibration.asked = true;
        assert!(app.calibration_due());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The calibration window says why no run starts, not even with Start:
    /// motion smoothing is off, as it is in new settings.
    #[test]
    fn the_status_says_whether_smoothing_is_on() {
        let dir =
            std::env::temp_dir().join(format!("rvp-calibration-status-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = App::new(crate::Settings::default(), &dir).expect("app");
        app.set_hardware("cpu; cards".to_owned());
        assert_eq!(app.calibration_status()["smoothing"], false);
        app.calibration.asked = true;
        assert!(!app.calibration_due());
        app.settings.smoothing.enabled = true;
        assert_eq!(app.calibration_status()["smoothing"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_fits_what_the_next_larger_measured_size_keeps() {
        let calibration = Calibration {
            version: VERSION,
            key: "machine".to_owned(),
            date: "2026-11-07".to_owned(),
            points: vec![
                point(Engine::MvTools, Preset::Quality, (1280, 720), 300.0),
                point(Engine::MvTools, Preset::Quality, (1920, 1080), 140.0),
                point(Engine::MvTools, Preset::Quality, (2560, 1440), 70.0),
                point(Engine::Rife, Preset::Quality, (1280, 720), 113.0),
            ],
            failed: Vec::new(),
        };
        // A 1920x800 film counts as 1080p (no credit for being smaller).
        assert_eq!(
            calibration.capacity(Engine::MvTools, Preset::Quality, 1920, 800),
            Some(140.0)
        );
        // Larger than all measured: the largest, scaled by the pixels.
        let scaled = calibration
            .capacity(Engine::MvTools, Preset::Quality, 3840, 2160)
            .expect("scaled");
        assert!((scaled - 70.0 * 3_686_400.0 / 8_294_400.0).abs() < 1e-9);
        let fitting = calibration.fitting(1920, 1080, 59.94);
        assert!(fitting.fits(Engine::MvTools, Preset::Quality));
        assert!(!fitting.fits(Engine::Rife, Preset::Quality));
        // Not measured: does not fit; not calibrated at all: fits.
        assert!(!fitting.fits(Engine::MvTools, Preset::Fast));
        assert!(fitting.fits(Engine::FrucVulkan, Preset::Quality));
        assert!(fitting.fits(Engine::Blend, Preset::Fast));
        // 120 Hz asks for 144 frames a second at 1080p: 140 is short.
        assert!(
            !calibration
                .fitting(1920, 1080, 120.0)
                .fits(Engine::MvTools, Preset::Quality)
        );
        assert!(
            calibration
                .fitting(1280, 720, 120.0)
                .fits(Engine::MvTools, Preset::Quality)
        );
        assert_eq!(
            calibration.summary(),
            "MVTools Quality up to 1080p, RIFE Quality up to 720p"
        );
        // Another machine or version needs a new calibration.
        assert!(calibration.valid_for("machine"));
        assert!(!calibration.valid_for("other"));
        assert!(
            !Calibration {
                version: VERSION + 1,
                ..calibration.clone()
            }
            .valid_for("machine")
        );
    }

    #[test]
    fn mvtools_two_scripts_are_measured_apart() {
        // 1080p through the full search says nothing of 1440p through the
        // half-size one, nor of a film with more pixels than 1080p.
        let calibration = Calibration {
            version: VERSION,
            points: vec![
                point(Engine::MvTools, Preset::Medium, (1920, 1080), 160.0),
                point(Engine::MvTools, Preset::Fast, (1920, 1080), 60.0),
                point(Engine::MvTools, Preset::Fast, (2560, 1440), 80.0),
                point(Engine::Rife, Preset::Fast, (1920, 1080), 160.0),
            ],
            ..Calibration::default()
        };
        let capacity =
            |engine, preset, width, height| calibration.capacity(engine, preset, width, height);
        assert_eq!(capacity(Engine::MvTools, Preset::Medium, 2560, 1440), None);
        assert_eq!(capacity(Engine::MvTools, Preset::Medium, 2560, 1066), None);
        assert_eq!(
            capacity(Engine::MvTools, Preset::Fast, 2560, 1066),
            Some(80.0)
        );
        assert_eq!(
            capacity(Engine::MvTools, Preset::Fast, 1920, 1080),
            Some(60.0)
        );
        // RIFE runs one script at every size: scaled, as before.
        let rife = capacity(Engine::Rife, Preset::Fast, 2560, 1440).expect("scaled");
        assert!((rife - 90.0).abs() < 1e-9, "{rife}");
        // Fast keeps 1440p but not 1080p: no size up to which it keeps all.
        assert_eq!(
            calibration.summary(),
            "MVTools Fast below 480p, MVTools Medium up to 1080p, RIFE Fast up to 1080p"
        );
    }

    #[test]
    fn mvtools_first_large_size_is_measured_on_a_guess_of_its_own() {
        // 60 frames a second at 1080p fall short of the 72 needed, and 34
        // at 1440p by the pixels: the half-size search may still keep it.
        let near = |_: Engine, _: Preset, size: (u32, u32)| {
            60.0 * pixels(1920, 1080) / pixels(size.0, size.1)
        };
        let asked = order(&[Engine::MvTools], near);
        assert!(
            asked.contains(&(Engine::MvTools, Preset::Fast, 1440)),
            "{asked:?}"
        );
        assert!(!asked.contains(&(Engine::MvTools, Preset::Fast, 2160)));
        // RIFE's 1440p is as its 1080p says.
        let asked = order(&[Engine::Rife], near);
        assert!(!asked.contains(&(Engine::Rife, Preset::Fast, 1440)));
        // A machine at half of what 1080p needs is not asked.
        let far = |_: Engine, _: Preset, size: (u32, u32)| {
            35.0 * pixels(1920, 1080) / pixels(size.0, size.1)
        };
        let asked = order(&[Engine::MvTools], far);
        assert!(
            asked.iter().all(|(_, _, height)| *height <= 1080),
            "{asked:?}"
        );
    }

    #[test]
    fn a_failed_engine_fits_nothing_and_says_so() {
        let calibration = Calibration {
            version: VERSION,
            key: "machine".to_owned(),
            points: vec![point(Engine::MvTools, Preset::Fast, (1280, 720), 500.0)],
            failed: vec![Engine::Rife],
            ..Calibration::default()
        };
        let fitting = calibration.fitting(1280, 720, 60.0);
        assert!(fitting.fits(Engine::MvTools, Preset::Fast));
        assert!(!fitting.fits(Engine::Rife, Preset::Fast));
        assert_eq!(
            calibration.summary(),
            "MVTools Fast up to 720p, RIFE does not run here"
        );
    }

    #[test]
    fn the_results_are_kept_in_the_state_folder() {
        let folder = std::env::temp_dir().join(format!("rvp-calibration-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&folder));
        assert_eq!(load(&folder), None);
        let calibration = Calibration {
            version: VERSION,
            key: "machine".to_owned(),
            date: "2026-11-07".to_owned(),
            points: vec![point(Engine::Rife, Preset::Medium, (1920, 1080), 61.5)],
            failed: vec![Engine::MvTools],
        };
        save(&folder, &calibration).expect("save");
        assert_eq!(load(&folder), Some(calibration));
        drop(std::fs::remove_dir_all(&folder));
    }

    #[test]
    fn the_key_changes_with_the_machine_and_the_engines() {
        let folder =
            std::env::temp_dir().join(format!("rvp-calibration-key-{}", std::process::id()));
        drop(std::fs::create_dir_all(&folder));
        let file = folder.join("plugin.dll");
        std::fs::write(&file, b"one").expect("write");
        let first = key("CPU A; GPU B 1.0", "mpv 0.41", std::slice::from_ref(&file));
        assert_eq!(
            first,
            key("CPU A; GPU B 1.0", "mpv 0.41", std::slice::from_ref(&file))
        );
        assert_ne!(
            first,
            key("CPU A; GPU B 2.0", "mpv 0.41", std::slice::from_ref(&file))
        );
        std::fs::write(&file, b"longer").expect("write");
        assert_ne!(
            first,
            key("CPU A; GPU B 1.0", "mpv 0.41", std::slice::from_ref(&file))
        );
        assert!(key("x", "y", &[folder.join("gone")]).ends_with("gone=missing"));
        drop(std::fs::remove_dir_all(&folder));
    }
}
