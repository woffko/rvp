//! The mouse pointer in the log (`rvp_app::diagnostic`): what RVP's window
//! does with it (`Main.qml`'s `pointerState`) beside what the system says
//! of it, ten times a second while the log takes Debug, written when
//! something changed; the displays once; and the diagnostic log's marks.

use std::pin::Pin;
use std::time::Instant;

use cxx_qt::CxxQtType as _;
use cxx_qt_lib::QString;
use rvp_app::diagnostic;
use rvp_app::log::{self, Level};

use crate::ffi::bridge::{rvp_display_facts, rvp_pointer_state};
use crate::player_qobject::qobject;

/// The pointer's place in the window's pixels and the system's words for
/// its state (`rvp_pointer_state`).
fn system_state() -> (Option<(i32, i32)>, String) {
    let text = rvp_pointer_state();
    let (place, state) = text.split_once('\t').unwrap_or(("", ""));
    let place = place
        .split_once(',')
        .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
    (place, state.to_owned())
}

fn write_facts() {
    for line in rvp_display_facts().lines() {
        log::write_plain(Level::Debug, line);
    }
    if let Some(names) = crate::video::gl_names() {
        log::write_plain(Level::Debug, &format!("OpenGL: {names}"));
    }
}

impl qobject::Player {
    /// In a copy that writes the diagnostic log: F12 marks a place in it,
    /// which the first message says.
    pub(super) fn start_diagnostic(self: Pin<&mut Self>, messages: &mut Vec<String>) {
        if diagnostic::on() {
            self.set_diagnostic(true);
            messages.insert(
                0,
                format!(
                    "Diagnostic version: press F12 while the pointer is missing. \
                     The log is {} beside the program.",
                    diagnostic::FILE_NAME
                ),
            );
        }
    }

    /// The window reports the pointer while the log takes Debug (`debug`);
    /// the displays and the pointer's settings come first.
    pub(super) fn follow_pointer(mut self: Pin<&mut Self>, debug: bool) {
        if *self.pointer_log() == debug {
            return;
        }
        if debug {
            write_facts();
        }
        self.as_mut().set_pointer_log(debug);
    }

    // A QML invokable, so a method even though it writes only the log.
    #[allow(clippy::unused_self)]
    pub(crate) fn log_state(&self, text: &QString) {
        if log::enabled(Level::Debug) {
            log::write_plain(Level::Debug, &text.to_string());
        }
    }

    pub(crate) fn pointer_beat(mut self: Pin<&mut Self>, window: &QString) {
        let (place, system) = system_state();
        let line = self.as_mut().rust_mut().pointer_watch.line(
            Instant::now(),
            &window.to_string(),
            &system,
            place,
        );
        if let Some(line) = line {
            log::write_plain(Level::Debug, &line);
        }
    }

    pub(crate) fn pointer_mark(mut self: Pin<&mut Self>, window: &QString) -> i32 {
        self.as_mut().rust_mut().marks += 1;
        let mark = self.rust().marks;
        let (place, system) = system_state();
        log::write_plain(
            Level::Critical,
            &format!(
                "MARK {mark}: {}",
                diagnostic::pointer_text(&window.to_string(), &system, place)
            ),
        );
        write_facts();
        if diagnostic::on() {
            self.as_mut().set_osd(QString::from(&format!(
                "Mark {mark} is in {}",
                diagnostic::FILE_NAME
            )));
        }
        mark
    }
}
