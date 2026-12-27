//! How quickly RVP answers, in the log at Debug, also while a file is
//! paused (the owner, 2026-12-26: after a night's pause the buttons took
//! their time, and the log, whose seconds are playback's, said nothing).
//! A press is followed from the system to the screen, and only what took
//! long is written, but for the first press after a rest, which always is:
//!
//! * `press: waited`: its time in the window thread's queue (Windows, whose
//!   messages carry the time they were made);
//! * `press: took`: RVP's own work for it on the window's thread;
//! * `press: shown`: from the press to the first frame on the screen after
//!   the skin was drawn anew for it;
//! * `mpv answered`: from the press, or from the second's tick, to the
//!   answer to a question put to mpv's core (`rvp_engine::Engine::ask`),
//!   which waits its turn there as a pause or a seek does;
//! * `window thread: held`: a beat of `video::beat` that came late,
//!   whatever held the thread.
//!
//! While nothing plays, a line a minute has the slowest of these and the
//! memory: how much of RVP's lies in RAM, and the page faults.

use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rvp_app::log::{Level, enabled, write_plain};

/// What takes less is not written.
const SLOW_WAIT: Duration = Duration::from_millis(100);
const SLOW_WORK: Duration = Duration::from_millis(50);
const SLOW_FRAME: Duration = Duration::from_millis(150);
const SLOW_ANSWER: Duration = Duration::from_millis(150);
/// A beat this late is written at once.
pub(crate) const HELD: Duration = Duration::from_millis(200);
/// A press after this long without one is the first after a rest.
const REST: Duration = Duration::from_secs(60);
/// How long after that press the memory it brought back is counted.
const AFTER_REST: Duration = Duration::from_secs(3);
/// While nothing plays, a line this often.
const REPORT: Duration = Duration::from_secs(60);
/// mpv is told of once it has not answered for this long.
const SILENT: Duration = Duration::from_secs(1);

/// RVP's memory in bytes, and its page faults so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Memory {
    /// In RAM now.
    resident: u64,
    /// All of RVP's own, in RAM or paged out.
    private: u64,
    faults: u64,
}

/// A question to mpv that has no answer yet.
#[derive(Debug, Clone, Copy)]
struct Question {
    asked: Instant,
    /// Asked for the first press after a rest: the answer is written.
    always: bool,
    /// Its lateness is in the log.
    told: bool,
}

/// A press on its way to the screen.
#[derive(Debug, Clone, Copy)]
struct Shown {
    pressed: Instant,
    always: bool,
    /// The skin was drawn anew: the next frame shows it.
    drawn: bool,
}

struct State {
    /// The last press.
    last: Option<Instant>,
    question: Option<Question>,
    /// A press wants mpv asked.
    due: Option<(Instant, bool)>,
    shown: Option<Shown>,
    /// The first press after a rest and the memory then.
    woken: Option<(Instant, Option<Memory>)>,
    /// The report under way: its start, the memory then, the longest hold
    /// of the window's thread and mpv's slowest answer.
    report: Option<(Instant, Option<Memory>)>,
    longest_hold: Duration,
    slowest_answer: Duration,
}

static STATE: Mutex<State> = Mutex::new(State {
    last: None,
    question: None,
    due: None,
    shown: None,
    woken: None,
    report: None,
    longest_hold: Duration::ZERO,
    slowest_answer: Duration::ZERO,
});

/// A press waits for its frame: the render thread looks at nothing else
/// for each frame it shows.
static WAITS_FOR_FRAME: AtomicBool = AtomicBool::new(false);

/// Runs `f` on the state while the log takes Debug, and writes the lines
/// it gives once the state is free again.
fn with_state(f: impl FnOnce(&mut State) -> Vec<String>) {
    if !enabled(Level::Debug) {
        return;
    }
    let lines = STATE
        .lock()
        .map(|mut state| f(&mut state))
        .unwrap_or_default();
    for line in lines {
        write_plain(Level::Debug, &line);
    }
}

/// A press's time on the window's thread: from here until it is dropped.
pub(crate) struct Press {
    kind: &'static str,
    started: Instant,
    always: bool,
}

/// A press reached RVP on the window's thread.
pub(crate) fn press(kind: &'static str) -> Press {
    let now = Instant::now();
    let mut always = false;
    with_state(|state| {
        let mut lines = Vec::new();
        let rested = state.last.replace(now).map(|last| now.duration_since(last));
        if let Some(rested) = rested.filter(|rested| *rested >= REST) {
            always = true;
            let memory = memory();
            let mut line = format!(
                "press: the first ({kind}) after {} s without one",
                rested.as_secs()
            );
            if let Some(memory) = memory {
                let _ = write!(line, "; {}", memory.text());
            }
            lines.push(line);
            state.woken = Some((now, memory));
        }
        state.due = Some((now, always));
        state.shown = Some(Shown {
            pressed: now,
            always,
            drawn: false,
        });
        lines
    });
    Press {
        kind,
        started: now,
        always,
    }
}

impl Drop for Press {
    fn drop(&mut self) {
        let took = self.started.elapsed();
        if (self.always || took >= SLOW_WORK) && enabled(Level::Debug) {
            write_plain(
                Level::Debug,
                &format!(
                    "press: took {} ms on the window's thread ({})",
                    took.as_millis(),
                    self.kind
                ),
            );
        }
    }
}

/// A press lay this long in the window thread's queue (Windows).
pub(crate) fn waited(milliseconds: u32) {
    if Duration::from_millis(u64::from(milliseconds)) >= SLOW_WAIT {
        write_plain(
            Level::Debug,
            &format!("press: waited {milliseconds} ms for the window's thread"),
        );
    }
}

/// The skin was drawn anew (the window's thread).
pub(crate) fn drawn() {
    with_state(|state| {
        if let Some(shown) = &mut state.shown {
            shown.drawn = true;
            WAITS_FOR_FRAME.store(true, Ordering::Release);
        }
        Vec::new()
    });
}

/// The window showed a frame (the render thread).
pub(crate) fn frame_shown() {
    if !WAITS_FOR_FRAME.load(Ordering::Acquire) {
        return;
    }
    WAITS_FOR_FRAME.store(false, Ordering::Release);
    with_state(|state| {
        let Some(shown) = state.shown.take_if(|shown| shown.drawn) else {
            return Vec::new();
        };
        let time = shown.pressed.elapsed();
        if shown.always || time >= SLOW_FRAME {
            vec![format!("press: shown after {} ms", time.as_millis())]
        } else {
            Vec::new()
        }
    });
}

/// Whether mpv is to be asked now: once for each press, and at each
/// second's tick (`tick`), while no question is open.
pub(crate) fn question(tick: bool) -> bool {
    let mut ask = false;
    with_state(|state| {
        let due = state.due.take();
        if state.question.is_none()
            && let Some((asked, always)) = due.or_else(|| tick.then(|| (Instant::now(), false)))
        {
            state.question = Some(Question {
                asked,
                always,
                told: false,
            });
            ask = true;
        }
        Vec::new()
    });
    ask
}

/// mpv answered.
pub(crate) fn answered() {
    with_state(|state| {
        let Some(question) = state.question.take() else {
            return Vec::new();
        };
        let time = question.asked.elapsed();
        state.slowest_answer = state.slowest_answer.max(time);
        if question.always || time >= SLOW_ANSWER {
            vec![format!("mpv answered after {} ms", time.as_millis())]
        } else {
            Vec::new()
        }
    });
}

/// The window's thread was held for `time` beyond its beat.
pub(crate) fn held(time: Duration) {
    with_state(|state| {
        state.longest_hold = state.longest_hold.max(time);
        if time >= HELD {
            vec![format!("window thread: held for {} ms", time.as_millis())]
        } else {
            Vec::new()
        }
    });
}

/// The second's tick: what the first press after a rest brought back into
/// memory, an mpv that does not answer and, while nothing plays, the
/// minute's line. `processors` is the load of the last second.
pub(crate) fn tick(playing: bool, processors: Option<(f64, f64)>) {
    with_state(|state| {
        let now = Instant::now();
        let mut lines = Vec::new();
        if let Some(question) = &mut state.question
            && !question.told
            && now.duration_since(question.asked) >= SILENT
        {
            question.told = true;
            lines.push(format!(
                "mpv has not answered for {} ms",
                now.duration_since(question.asked).as_millis()
            ));
        }
        if let Some((pressed, before)) = state
            .woken
            .take_if(|(pressed, _)| now.duration_since(*pressed) >= AFTER_REST)
            && let (Some(before), Some(memory)) = (before, memory())
        {
            lines.push(format!(
                "press: {} s after the first, {} page faults since; {}",
                now.duration_since(pressed).as_secs(),
                memory.faults.saturating_sub(before.faults),
                memory.text()
            ));
        }
        if playing {
            state.report = None;
            return lines;
        }
        let Some((from, before)) = state.report else {
            state.restart_report(now, memory());
            return lines;
        };
        if now.duration_since(from) >= REPORT {
            let memory = memory();
            lines.push(state.report_line(before, memory, processors));
            state.restart_report(now, memory);
        }
        lines
    });
}

impl State {
    fn restart_report(&mut self, now: Instant, memory: Option<Memory>) {
        self.report = Some((now, memory));
        self.longest_hold = Duration::ZERO;
        self.slowest_answer = Duration::ZERO;
    }

    fn report_line(
        &self,
        before: Option<Memory>,
        memory: Option<Memory>,
        processors: Option<(f64, f64)>,
    ) -> String {
        let mut line = format!(
            "idle: window thread held for {} ms at most, mpv answered within {} ms",
            self.longest_hold.as_millis(),
            self.slowest_answer.as_millis()
        );
        if let Some((busy, ours)) = processors {
            let _ = write!(
                line,
                "; processors {:.0} % busy, RVP {:.1} %",
                busy * 100.0,
                ours * 100.0
            );
        }
        if let Some(memory) = memory {
            let _ = write!(line, "; {}", memory.text());
            if let Some(before) = before {
                let _ = write!(
                    line,
                    ", {} page faults",
                    memory.faults.saturating_sub(before.faults)
                );
            }
        }
        line
    }
}

impl Memory {
    fn text(&self) -> String {
        const MIB: u64 = 1024 * 1024;
        format!(
            "{} MB in RAM, {} MB of its own",
            self.resident / MIB,
            self.private / MIB
        )
    }
}

#[cfg(target_os = "linux")]
fn memory() -> Option<Memory> {
    let [resident, private, faults] = rvp_platform::load::memory()?;
    Some(Memory {
        resident,
        private,
        faults,
    })
}

#[cfg(windows)]
fn memory() -> Option<Memory> {
    use windows::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS_EX>()).ok()?;
    // SAFETY: FFI point. GetCurrentProcess returns a pseudo handle, which
    // needs no closing; the call writes at most `size` bytes, the whole of
    // the local above (the extended counters begin with the plain ones,
    // which the declaration names); on failure it returns false and the
    // reading ends.
    #[allow(unsafe_code)]
    unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
    }
    .ok()
    .ok()?;
    Some(Memory {
        resident: u64::try_from(counters.WorkingSetSize).ok()?,
        private: u64::try_from(counters.PrivateUsage).ok()?,
        faults: u64::from(counters.PageFaultCount),
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn memory() -> Option<Memory> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_idle_line_has_the_slowest_and_the_memory() {
        let mib = 1024 * 1024;
        let state = State {
            last: None,
            question: None,
            due: None,
            shown: None,
            woken: None,
            report: None,
            longest_hold: Duration::from_millis(340),
            slowest_answer: Duration::from_millis(12),
        };
        let at = |resident, faults| Memory {
            resident: resident * mib,
            private: 2648 * mib,
            faults,
        };
        assert_eq!(
            state.report_line(Some(at(2181, 100)), Some(at(310, 175)), Some((0.25, 0.012))),
            "idle: window thread held for 340 ms at most, mpv answered within 12 ms; \
             processors 25 % busy, RVP 1.2 %; 310 MB in RAM, 2648 MB of its own, 75 page faults"
        );
        assert_eq!(
            state.report_line(None, None, None),
            "idle: window thread held for 340 ms at most, mpv answered within 12 ms"
        );
    }

    #[test]
    fn the_system_gives_the_memory() {
        assert!(memory().is_some_and(|memory| memory.resident > 0 && memory.private > 0));
    }
}
