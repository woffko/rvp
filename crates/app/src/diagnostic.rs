//! The diagnostic log: a log made to be sent to RVP's developers (a bug
//! nobody can repeat here, issue #1's lost pointer).
//!
//! A file [`MARKER`] beside the program turns it on for every start of that
//! copy, whatever the Log page says: the log takes Debug, goes into
//! [`FILE_NAME`] beside the program (into the state folder when that cannot
//! be written), and names nothing of the user's.
//!
//! What may be written is chosen by the line, not by looking for what must
//! not be. [`crate::log::write_plain`] is for lines made only of numbers and
//! of words from RVP's own code; [`plain`] checks them once more for paths,
//! addresses and the user's and the computer's names. Of every other line
//! (`log::write`, `log::report`) the diagnostic log keeps the level and the
//! place in RVP's code, never the text, and of mpv's only what its video
//! output and its video decoder say ([`mpv_module`]). Changed settings keep
//! their names and, of their values, numbers and switches. The times count
//! from RVP's start: neither the date nor the time zone shows.
//!
//! [`PointerWatch`] makes the lines about the pointer, at Debug in every
//! log: what RVP does with it and what the system says of it.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The file beside the program that turns the diagnostic log on.
pub const MARKER: &str = "rvp.debug";
/// The diagnostic log's file.
pub const FILE_NAME: &str = "rvp-debug.log";
/// How often the pointer's line comes while it only moves.
const MOVED_EVERY: Duration = Duration::from_secs(1);
/// How often it comes while nothing about the pointer changes.
const SAME_EVERY: Duration = Duration::from_secs(10);

struct Diagnostic {
    file: PathBuf,
    since: Instant,
    /// The user's and the computer's names.
    names: Vec<String>,
}

static ON: OnceLock<Diagnostic> = OnceLock::new();

/// Turns the diagnostic log on for this process when [`MARKER`] is in
/// `folder` (the program's); `state` takes the file when `folder` cannot.
/// Call it before anything is logged. Returns whether it is on.
pub fn start(folder: Option<&Path>, state: Option<&Path>) -> bool {
    let Some(folder) = folder.filter(|folder| folder.join(MARKER).is_file()) else {
        return false;
    };
    let file = [Some(folder), state]
        .into_iter()
        .flatten()
        .map(|folder| folder.join(FILE_NAME))
        .find(|file| crate::storage::open_private_append(file).is_ok())
        .unwrap_or_else(|| folder.join(FILE_NAME));
    drop(ON.set(Diagnostic {
        file,
        since: Instant::now(),
        names: own_names(),
    }));
    on()
}

/// The diagnostic log is on.
#[must_use]
pub fn on() -> bool {
    ON.get().is_some()
}

/// Its file, while it is on.
#[must_use]
pub fn file() -> Option<&'static Path> {
    ON.get().map(|on| on.file.as_path())
}

/// Seconds since RVP started, for its lines' beginning.
pub(crate) fn stamp() -> Option<String> {
    ON.get()
        .map(|on| format!("{:>10.3}", on.since.elapsed().as_secs_f64()))
}

/// The names of the user's account, home folder and computer.
fn own_names() -> Vec<String> {
    let mut names: Vec<String> = ["USERNAME", "USER", "LOGNAME", "COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .collect();
    names.extend(
        ["USERPROFILE", "HOME"]
            .iter()
            .filter_map(std::env::var_os)
            .filter_map(|home| {
                Path::new(&home)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            }),
    );
    if let Ok(host) = std::fs::read_to_string("/etc/hostname") {
        names.push(host);
    }
    names = names
        .into_iter()
        .map(|name| name.trim().to_owned())
        .filter(|name| name.chars().count() > 1)
        .collect();
    // The longest first: one may be the beginning of another.
    names.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    names.dedup();
    names
}

/// `text`, a line of RVP's own words and numbers, as the diagnostic log
/// takes it: `None` when it holds a path or an address after all.
pub(crate) fn plain(text: &str) -> Option<Cow<'_, str>> {
    let names = ON.get().map_or(&[][..], |on| on.names.as_slice());
    (!names_a_place(text)).then(|| without_names(text, names))
}

/// Whether `text` holds something like a path or an address: a drive, a
/// share, `scheme://`, an absolute path, or a mail address.
fn names_a_place(text: &str) -> bool {
    if text.contains(":\\") || text.contains(":/") || text.contains("\\\\") || text.contains("~/") {
        return true;
    }
    let mut before = ' ';
    let mut rest = text.chars().peekable();
    while let Some(letter) = rest.next() {
        let next = rest.peek().copied().unwrap_or(' ');
        // "H.264 / AVC" and "bt.709/bt.709" are no paths, " /home" is.
        let starts = !before.is_alphanumeric() && !matches!(before, ')' | ']' | '.');
        if letter == '/' && starts && (next.is_alphanumeric() || matches!(next, '.' | '_')) {
            return true;
        }
        // "1920x1200@60" is a display's mode.
        if letter == '@' && before.is_alphanumeric() && next.is_alphabetic() {
            return true;
        }
        before = letter;
    }
    false
}

/// `text` with each of `names` that stands in it as a word left out,
/// whatever its case.
fn without_names<'a>(text: &'a str, names: &[String]) -> Cow<'a, str> {
    let mut out = String::new();
    let mut copied = 0;
    let mut before = ' ';
    for (at, letter) in text.char_indices() {
        if at >= copied
            && !before.is_alphanumeric()
            && let Some(end) = names
                .iter()
                .filter_map(|name| ends_name(&text[at..], name))
                .find(|end| {
                    text[at + end..]
                        .chars()
                        .next()
                        .is_none_or(|next| !next.is_alphanumeric())
                })
        {
            out.push_str(&text[copied..at]);
            out.push_str("(a name)");
            copied = at + end;
        }
        before = letter;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// Where `name` ends in `text`, when `text` begins with it (any case).
fn ends_name(text: &str, name: &str) -> Option<usize> {
    let mut letters = text.char_indices();
    for wanted in name.chars() {
        let (_, letter) = letters.next()?;
        if !letter.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
    }
    Some(letters.next().map_or(text.len(), |(at, _)| at))
}

/// The parts of mpv whose messages the diagnostic log keeps: the video
/// output, its hardware interface and the video decoder, which speak of
/// sizes, formats, drivers and cards.
pub(crate) fn mpv_module(prefix: &str) -> bool {
    matches!(prefix, "vd" | "libmpv_render" | "vo")
        || ["vo/", "d3d11", "hwdec", "opengl"]
            .iter()
            .any(|start| prefix.starts_with(start))
}

/// A place in RVP's code as the diagnostic log names it, without the folder
/// it was built in: `crates/app/src/log.rs:12`.
pub(crate) fn code_place(file: &str, line: u32) -> String {
    let file = file.replace('\\', "/");
    let start = ["crates/", "shell/", "vendor/"]
        .iter()
        .filter_map(|folder| {
            let at = file.rfind(folder)?;
            (at == 0 || file[..at].ends_with('/')).then_some(at)
        })
        .min();
    let name = match start {
        Some(at) => &file[at..],
        None => file.rsplit('/').next().unwrap_or("?"),
    };
    format!("{name}:{line}")
}

/// A changed setting for the diagnostic log: its name when RVP's own
/// settings have it (`known`: their defaults as JSON), and its values when
/// they are numbers or switches (JSON texts).
pub(crate) fn setting(known: &serde_json::Value, path: &str, before: &str, after: &str) -> String {
    let mut at = Some(known);
    for key in path.split('.') {
        at = at.and_then(|value| value.get(key));
    }
    let shown = |value: &str| {
        if matches!(value, "true" | "false" | "null") || value.parse::<f64>().is_ok() {
            value.to_owned()
        } else {
            "(text)".to_owned()
        }
    };
    format!(
        "setting {}: {} -> {}",
        if at.is_some() { path } else { "(a name)" },
        shown(before),
        shown(after)
    )
}

/// The pointer's lines for the log: one when anything but its place
/// changes, one a second while it moves, one every ten seconds otherwise.
#[derive(Debug, Default)]
pub struct PointerWatch {
    last: Option<Last>,
}

#[derive(Debug)]
struct Last {
    window: String,
    system: String,
    place: Option<(i32, i32)>,
    written: Instant,
}

impl PointerWatch {
    /// The line due at `now`, if any: `window` is what RVP's window does
    /// with the pointer, `system` what the system says of it, `place` where
    /// it is in the window's pixels.
    pub fn line(
        &mut self,
        now: Instant,
        window: &str,
        system: &str,
        place: Option<(i32, i32)>,
    ) -> Option<String> {
        if let Some(last) = &self.last {
            let since = now.duration_since(last.written);
            let same = last.window == window && last.system == system;
            if same && since < SAME_EVERY && (last.place == place || since < MOVED_EVERY) {
                return None;
            }
        }
        self.last = Some(Last {
            window: window.to_owned(),
            system: system.to_owned(),
            place,
            written: now,
        });
        Some(pointer_text(window, system, place))
    }
}

/// The pointer's state as the log writes it.
#[must_use]
pub fn pointer_text(window: &str, system: &str, place: Option<(i32, i32)>) -> String {
    let system = if system.is_empty() {
        "tells nothing"
    } else {
        system
    };
    let place = place.map_or_else(String::new, |(x, y)| format!(", at {x},{y} in the window"));
    format!("pointer: the system: {system}{place}; RVP: {window}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_addresses_are_found() {
        for text in [
            r"cannot open C:\Users\ivan\Film.mkv",
            "C:/Users/ivan/Film.mkv",
            r"\\nas\films\a.mkv",
            "https://example.org/a.mkv?sig=1",
            "file /home/ivan/a.mkv is gone",
            "(/run/media/ivan/a.mkv)",
            "\"/mnt/a\"",
            "~/a.mkv",
            "/.config",
            "ivan@example.org",
        ] {
            assert!(names_a_place(text), "{text}");
        }
        for text in [
            "Selected codec: H.264 / AVC / MPEG-4 AVC",
            "reconfig to 1920x1080 nv12 bt.709/bt.709/bt.1886/limited/display CL=mpeg2/4/h264",
            "GL_RENDERER='NVIDIA GeForce RTX 5070 Ti/PCIe/SSE2'",
            "Intel(R) UHD Graphics 770 driver 32.0.101.5768",
            "1920x1200@60.000",
            "4.6 (Compatibility Profile) Mesa 26.0.1",
            "scale: 1/2, 3 / 4",
        ] {
            assert!(!names_a_place(text), "{text}");
        }
    }

    #[test]
    fn names_leave_as_words_in_any_case() {
        let names = ["Иван Петров".to_owned(), "ivan".to_owned()];
        assert_eq!(
            without_names("window of IVAN, not of ivanhoe or Divan", &names),
            "window of (a name), not of ivanhoe or Divan"
        );
        assert_eq!(
            without_names("иван петров, ivan", &names),
            "(a name), (a name)"
        );
        assert_eq!(without_names("ivan", &names), "(a name)");
        assert_eq!(without_names("nothing here", &names), "nothing here");
    }

    #[test]
    fn places_in_the_code_lose_the_builders_folder() {
        assert_eq!(
            code_place("crates/app/src/log.rs", 7),
            "crates/app/src/log.rs:7"
        );
        assert_eq!(
            code_place(r"C:\build\ivan\shell\src\player.rs", 12),
            "shell/src/player.rs:12"
        );
        assert_eq!(code_place("/home/ivan/other/main.rs", 3), "main.rs:3");
    }

    #[test]
    fn settings_show_numbers_and_switches_only() {
        let known =
            serde_json::json!({ "log": { "folder": null }, "volume-step": 5, "drive-map": {} });
        assert_eq!(
            setting(&known, "volume-step", "5", "2.5"),
            "setting volume-step: 5 -> 2.5"
        );
        assert_eq!(
            setting(&known, "log.folder", "null", "\"C:\\\\Ivan\""),
            "setting log.folder: null -> (text)"
        );
        assert_eq!(
            setting(&known, "drive-map.Ivan:", "null", "\"/mnt/q\""),
            "setting (a name): null -> (text)"
        );
    }

    #[test]
    fn mpvs_video_parts_are_kept_and_no_others() {
        for prefix in [
            "vd",
            "vo/libmpv",
            "vo/gpu-next/d3d11",
            "libmpv_render",
            "d3d11va",
        ] {
            assert!(mpv_module(prefix), "{prefix}");
        }
        for prefix in [
            "cplayer",
            "lavf",
            "file",
            "osc",
            "vapoursynth",
            "vdivan",
            "ffmpeg/video",
        ] {
            assert!(!mpv_module(prefix), "{prefix}");
        }
    }

    #[test]
    fn the_pointers_lines_come_with_changes() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut watch = PointerWatch::default();
        assert_eq!(
            watch
                .line(at(0), "shown", "shown, arrow", Some((3, 4)))
                .as_deref(),
            Some("pointer: the system: shown, arrow, at 3,4 in the window; RVP: shown")
        );
        // Nothing new, then a move within the second and after it.
        assert_eq!(
            watch.line(at(100), "shown", "shown, arrow", Some((3, 4))),
            None
        );
        assert_eq!(
            watch.line(at(200), "shown", "shown, arrow", Some((9, 4))),
            None
        );
        assert!(
            watch
                .line(at(1100), "shown", "shown, arrow", Some((9, 5)))
                .is_some()
        );
        // Its state shows at once.
        assert!(
            watch
                .line(at(1200), "hidden", "shown, arrow", Some((9, 5)))
                .is_some()
        );
        assert!(
            watch
                .line(at(1300), "hidden", "hidden", Some((9, 5)))
                .is_some()
        );
        assert_eq!(watch.line(at(9000), "hidden", "hidden", Some((9, 5))), None);
        assert!(
            watch
                .line(at(11_400), "hidden", "hidden", Some((9, 5)))
                .is_some()
        );
        assert_eq!(
            pointer_text("shown", "", None),
            "pointer: the system: tells nothing; RVP: shown"
        );
    }
}
