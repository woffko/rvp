//! Whether Direct3D 11 works on this computer, found out before mpv starts
//! (D27).
//!
//! The Direct3D 11 renderer is Windows' default, and mpv has no way back of
//! its own: where it cannot make its output, the video area stays empty. So
//! RVP tries first what mpv will do (`cpp/direct3d.cpp`): a device of the
//! graphics card's own, not Windows' software one, and a flip-model
//! swapchain on a hidden window of the probe's own. When that fails, or
//! gives no answer within [`LIMIT`], this run draws with OpenGL as if the
//! settings named it: the setting stays, the reason goes to the log as one
//! warning, and nothing shows on the screen (the context menu's Filters
//! names the output that runs).
//!
//! The probe has a thread of its own from [`start`], while Qt loads the
//! window (about 450 ms on Windows, `docs/goals/goal-e-status.md`), and
//! [`works`] waits only for what is left of it. It starts once the
//! application object exists, not with the skin's thread: Qt sets the
//! process's DPI awareness there, which Windows allows only while the
//! process has made no window. A start that only hands its files to a
//! running RVP has ended by then and loads no graphics driver.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use rvp_app::log::Level;
use rvp_app::render::Renderer;
use rvp_app::{App, Cli};

/// How long the window's thread waits for the probe's answer at most.
const LIMIT: Duration = Duration::from_secs(2);

/// What the probe found, and how long it took.
struct Answer {
    /// What works, or why it does not: RVP's own words and numbers.
    found: Result<String, String>,
    took: Duration,
}

/// The probe under way since [`start`].
static PROBE: Mutex<Option<Receiver<Answer>>> = Mutex::new(None);

/// Whether `renderer` needs the probe. `--selftest=direct3d11` checks the
/// video window's place where no swapchain can be made (the test VM's
/// session 0), so it takes the renderer as the settings name it.
fn needed(cli: &Cli, renderer: Renderer) -> bool {
    cfg!(windows) && renderer == Renderer::Direct3d11 && cli.value("selftest") != Some("direct3d11")
}

/// Starts the probe when the settings read at the start name Direct3D 11.
/// Only once the application object exists (the module comment).
pub(crate) fn start(cli: &Cli, renderer: Renderer) {
    if needed(cli, renderer)
        && let Ok(mut slot) = PROBE.lock()
    {
        *slot = begin(crate::ffi::bridge::rvp_direct3d_probe);
    }
}

/// Runs `probe` on a thread of its own; `None` when it cannot start. A
/// thread that hangs in a driver is left to itself: nobody waits for it.
fn begin(probe: impl FnOnce() -> String + Send + 'static) -> Option<Receiver<Answer>> {
    let (sender, receiver) = channel();
    std::thread::Builder::new()
        .name("rvp-direct3d".to_owned())
        .spawn(move || {
            let started = Instant::now();
            let found = parse(&probe());
            let took = started.elapsed();
            // Nobody listens when the settings named another renderer
            // after all, or RVP went on without the answer.
            drop(sender.send(Answer { found, took }));
        })
        .ok()?;
    Some(receiver)
}

/// The probe's answer: `ok`, or `no`, a tab and the words for the log.
fn parse(answer: &str) -> Result<String, String> {
    match answer.split_once('\t') {
        Some(("ok", facts)) => Ok(facts.to_owned()),
        Some((_, reason)) => Err(reason.to_owned()),
        None => Err("the probe said nothing".to_owned()),
    }
}

/// Whether the renderer `app`'s settings name can run here, as far as the
/// probe tells; the log gets what it found. `false`: OpenGL runs.
///
/// The settings in force decide, not those [`start`] read: a preset may
/// name another renderer, and then a probe that nobody started runs now.
pub(crate) fn works(app: &mut App, cli: &Cli) -> bool {
    if !needed(cli, app.settings.render.renderer) {
        return true;
    }
    let probe = PROBE
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
        .or_else(|| begin(crate::ffi::bridge::rvp_direct3d_probe));
    let (works, lines) = wait(probe.as_ref(), LIMIT);
    for (level, line) in lines {
        app.keep_line(level, line);
    }
    works
}

/// Waits up to `limit` for the answer of `probe` (`None`: its thread could
/// not start): whether Direct3D 11 works, and the lines for the log.
fn wait(probe: Option<&Receiver<Answer>>, limit: Duration) -> (bool, Vec<(Level, String)>) {
    let started = Instant::now();
    let answer = probe.map_or(Err(RecvTimeoutError::Disconnected), |probe| {
        probe.recv_timeout(limit)
    });
    let waited = started.elapsed().as_millis();
    let fallback = |reason: &str| {
        (
            Level::Warning,
            format!("Direct3D 11 does not work here: {reason}; OpenGL draws the video in this run"),
        )
    };
    match answer {
        Ok(Answer { found, took }) => {
            let took = took.as_millis();
            let time = format!("the probe took {took} ms, the start waited {waited} ms for it");
            match found {
                Ok(facts) => (
                    true,
                    vec![(Level::Debug, format!("Direct3D 11 works: {facts}; {time}"))],
                ),
                Err(reason) => (
                    false,
                    vec![
                        fallback(&reason),
                        (Level::Debug, format!("Direct3D 11: {time}")),
                    ],
                ),
            }
        }
        Err(RecvTimeoutError::Timeout) => (
            false,
            vec![fallback(&format!("no answer within {waited} ms"))],
        ),
        Err(RecvTimeoutError::Disconnected) => (false, vec![fallback("the probe could not run")]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(lines: &[(Level, String)]) -> Vec<Level> {
        lines.iter().map(|(level, _)| *level).collect()
    }

    #[test]
    fn a_probe_that_works_leaves_direct3d_and_a_debug_line() {
        let probe = begin(|| "ok\tfeature level 12_1".to_owned());
        let (works, lines) = wait(probe.as_ref(), Duration::from_secs(10));
        assert!(works);
        assert_eq!(levels(&lines), [Level::Debug]);
        assert!(lines[0].1.contains("feature level 12_1"), "{lines:?}");
        assert!(lines[0].1.contains("the probe took "), "{lines:?}");
    }

    #[test]
    fn a_probe_that_fails_gives_opengl_and_one_warning_with_the_reason() {
        let probe = begin(|| "no\tno flip-model swapchain (0x887a0022)".to_owned());
        let (works, lines) = wait(probe.as_ref(), Duration::from_secs(10));
        assert!(!works);
        assert_eq!(levels(&lines), [Level::Warning, Level::Debug]);
        assert!(
            lines[0]
                .1
                .contains("no flip-model swapchain (0x887a0022); OpenGL"),
            "{lines:?}"
        );
    }

    /// A driver that hangs holds the start up for the limit and no longer.
    #[test]
    fn a_probe_without_an_answer_gives_opengl_after_the_limit() {
        let (release, held) = channel::<()>();
        let probe = begin(move || {
            let _ = held.recv();
            "ok\ttoo late".to_owned()
        });
        let limit = Duration::from_millis(50);
        let started = Instant::now();
        let (works, lines) = wait(probe.as_ref(), limit);
        assert!(started.elapsed() >= limit);
        assert!(!works);
        assert_eq!(levels(&lines), [Level::Warning]);
        assert!(lines[0].1.contains("no answer within "), "{lines:?}");
        drop(release);
        // A thread that could not start, or ended without a word.
        let (works, lines) = wait(None, limit);
        assert!(!works);
        assert_eq!(levels(&lines), [Level::Warning]);
    }

    #[test]
    fn only_a_chosen_direct3d_11_is_probed_and_never_for_its_own_self_test() {
        let cli = |args: &[&str]| Cli::parse(args.iter().map(|arg| (*arg).to_owned()));
        let plain = cli(&["a.mkv"]);
        assert_eq!(needed(&plain, Renderer::Direct3d11), cfg!(windows));
        assert!(!needed(&plain, Renderer::OpenGl));
        assert!(!needed(&plain, Renderer::Vulkan));
        assert_eq!(
            needed(&cli(&["--selftest=m12"]), Renderer::Direct3d11),
            cfg!(windows)
        );
        assert!(!needed(
            &cli(&["--selftest=direct3d11"]),
            Renderer::Direct3d11
        ));
    }

    #[test]
    fn the_probes_words_are_read() {
        assert_eq!(parse("ok\tlevel"), Ok("level".to_owned()));
        assert_eq!(parse("no\twhy"), Err("why".to_owned()));
        assert!(parse("").is_err());
        // What this system's probe says is one of the two.
        #[cfg(not(windows))]
        assert!(parse(&crate::ffi::bridge::rvp_direct3d_probe()).is_err());
    }
}
