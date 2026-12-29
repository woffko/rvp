//! RVP's own updates (D23, the owner, 2026-12-24): when it starts, RVP
//! asks GitHub for the releases of its repository and, when a newer one is
//! there, offers to download and install it.
//!
//! * The question is one HTTPS request to GitHub's API
//!   ([`Source::github`]) from a thread of its own, a few seconds after the
//!   start ([`AFTER_START`]), through the system's `curl` (`crate::fetch`).
//!   It names no more of the asker than "RVP". The General page turns it
//!   off; Misc > Check for updates asks at any time. A failed question at
//!   the start is a line in the log only.
//! * A release is a tag `v<version>`, compared by semantic versioning's
//!   order ([`Version`]). Other tags (`libmpv-<date>`, a build input) are
//!   left out, and pre-releases are offered to pre-releases only. A release
//!   counts once it has the package this copy is updated with ([`Kind`]),
//!   with the size and the SHA-256 GitHub gives for it. The addresses are
//!   built from the tag here, never taken from the answer.
//! * What comes is checked by its size and SHA-256 before anything uses it.
//!   Both come from GitHub like the package: they guard against a broken
//!   download, not against someone who can publish releases there.
//! * How a copy is updated is its [`Kind`]: RVP's installer runs again in
//!   its folder (`/UPDATE`, `packaging/windows/rvp.nsi`); a portable folder
//!   takes the ZIP's files in place of its own ([`swap`]; the settings, the
//!   state and files the ZIP does not name stay); an `AppImage`'s file is
//!   replaced; the .deb goes through `pkexec apt-get install`, which asks
//!   for the administrator's password. Any other copy (a distribution's
//!   package, a build folder) is told of the release and shown its page.
//! * All but the .deb is installed by the process's last act
//!   ([`Install::run`]), after the window closed and everything was saved:
//!   a running program's files are in use. RVP then starts again; the new
//!   process waits for the old one's end on its standard input
//!   ([`wait_for_the_old`]), or the installer waits for it.
//! * `<state>/updates` holds the download, the version the user skipped and
//!   the update under way (`state.json`), so that the next start can say
//!   whether it worked, and clear up.
//!
//! Tests take releases from a folder (`--update-feed=URL`, a test hook:
//! `releases.json` as GitHub writes it, each package in a folder of its
//! tag's name). Self-tests never ask GitHub.

use std::cmp::Ordering as Order;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::app::{App, UiRequest};
use crate::storage::PORTABLE_MARKER;

/// This RVP's version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// RVP's page (Misc > Go to website...).
pub const WEBSITE: &str = "https://github.com/woffko/rvp";
/// The option a restarted RVP gets ([`wait_for_the_old`]).
pub const AFTER_UPDATE: &str = "after-update";
/// How long after the start RVP asks: the start itself comes first.
const AFTER_START: Duration = Duration::from_secs(3);
/// GitHub's answer: thirty releases with their notes are about 200 KB.
const ANSWER_LIMIT: u64 = 8 << 20;
/// How long the question may take, in seconds.
const ANSWER_SECONDS: u32 = 20;
/// The largest package taken (alpha.4's are under 200 MB).
const PACKAGE_LIMIT: u64 = 2 << 30;
/// What a portable ZIP may unpack to (alpha.4's holds about 500 MB).
const UNPACKED_LIMIT: u64 = 8 << 30;
/// The notes shown: of this many releases, and this many characters.
const NOTES_RELEASES: usize = 5;
const NOTES_LIMIT: usize = 20_000;
/// Where a portable folder keeps an update's new and old files.
const STAGING: &str = "rvp-update";
/// Where the .deb puts RVP.
const PACKAGE_EXE: &str = "/opt/rvp/bin/rvp";
/// How long a new RVP waits for the old one's end.
const OLD_LIMIT: Duration = Duration::from_secs(30);

/// A version by semantic versioning: `0.1.0-alpha.4`, build data (`+...`)
/// left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    core: [u64; 3],
    pre: Vec<Part>,
}

/// A part of a pre-release's name; numbers come before words.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Word(String),
}

impl Version {
    /// `None` when `text` is no version.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.split_once('+').map_or(text, |(version, _)| version);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let number = |part: &str| {
            (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| part.parse::<u64>().ok())
                .flatten()
        };
        let core: Vec<u64> = core.split('.').map(number).collect::<Option<_>>()?;
        let pre = pre.map_or(Some(Vec::new()), |pre| {
            pre.split('.')
                .map(|part| {
                    number(part).map(Part::Number).or_else(|| {
                        (!part.is_empty()
                            && part
                                .bytes()
                                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
                        .then(|| Part::Word(part.to_owned()))
                    })
                })
                .collect()
        })?;
        Some(Self {
            core: core.try_into().ok()?,
            pre,
        })
    }

    #[must_use]
    pub fn is_pre_release(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Order {
        self.core.cmp(&other.core).then_with(|| {
            // A release comes after its pre-releases.
            match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, false) => Order::Greater,
                (false, true) => Order::Less,
                _ => self.pre.cmp(&other.pre),
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Order> {
        Some(self.cmp(other))
    }
}

/// Where the releases come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The list of releases, as GitHub's API writes it.
    list: String,
    /// The packages: `<files>/<tag>/<name>`.
    files: String,
}

impl Source {
    /// The releases of RVP's repository.
    #[must_use]
    pub fn github() -> Self {
        Self {
            list: "https://api.github.com/repos/woffko/rvp/releases?per_page=30".to_owned(),
            files: format!("{WEBSITE}/releases/download"),
        }
    }

    /// A folder's (`--update-feed`, tests).
    #[must_use]
    pub fn folder(url: &str) -> Self {
        let url = url.trim_end_matches('/');
        Self {
            list: format!("{url}/releases.json"),
            files: url.to_owned(),
        }
    }
}

/// How this copy of RVP is updated.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Kind {
    /// Installed in `folder` by RVP's Windows installer (its uninstaller is
    /// there).
    Setup { folder: PathBuf },
    /// Windows' portable folder, or the ZIP unpacked without its marker.
    Folder { folder: PathBuf },
    /// Linux's `AppImage`.
    AppImage { file: PathBuf },
    /// The .deb.
    Package,
    /// Not by RVP: a distribution's package, a build folder.
    #[default]
    Other,
}

impl Kind {
    /// This process's.
    #[must_use]
    pub fn detect() -> Self {
        let Ok(exe) = std::env::current_exe() else {
            return Self::Other;
        };
        let packaged = || {
            std::fs::read_to_string("/var/lib/dpkg/info/rvp.list")
                .is_ok_and(|files| files.lines().any(|file| file == PACKAGE_EXE))
        };
        Self::of(&exe, |name| std::env::var_os(name), cfg!(windows), packaged)
    }

    /// The kind of the copy whose program is `exe`; `packaged`: the .deb's
    /// files are installed.
    fn of(
        exe: &Path,
        var: impl Fn(&str) -> Option<std::ffi::OsString>,
        windows: bool,
        packaged: impl Fn() -> bool,
    ) -> Self {
        let Some(folder) = exe.parent().map(Path::to_path_buf) else {
            return Self::Other;
        };
        if !cfg!(target_arch = "x86_64") {
            return Self::Other;
        }
        if windows {
            let has = |name: &str| folder.join(name).is_file();
            return if has("uninstall.exe") && !has(PORTABLE_MARKER) {
                Self::Setup { folder }
            } else if has("Qt6Core.dll") && has("rvp.exe") {
                Self::Folder { folder }
            } else {
                Self::Other
            };
        }
        // The variables reach programs an AppImage starts too: RVP is the
        // AppImage's when its program lies in the mounted image.
        let set = |name: &str| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
        if let (Some(file), Some(image)) = (set("APPIMAGE"), set("APPDIR"))
            && exe.starts_with(&image)
            && file.is_file()
        {
            return Self::AppImage { file };
        }
        if exe == Path::new(PACKAGE_EXE) && packaged() {
            return Self::Package;
        }
        Self::Other
    }

    /// The name of the package of `version` for this copy, as the releases
    /// name them (D21).
    fn package(&self, version: &str) -> Option<String> {
        match self {
            Self::Setup { .. } => Some(format!("RVP-{version}-windows-x64-setup.exe")),
            Self::Folder { .. } => Some(format!("RVP-{version}-windows-x64-portable.zip")),
            Self::AppImage { .. } => Some(format!("RVP-{version}-x86_64.AppImage")),
            Self::Package => Some(format!("rvp_{version}_amd64.deb")),
            Self::Other => None,
        }
    }
}

/// A release's package for this copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    name: String,
    url: String,
    size: u64,
    sha256: String,
}

/// A release newer than this RVP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// What changed since this RVP, as Markdown.
    pub notes: String,
    /// Its page on GitHub.
    pub page: String,
    /// `None`: this copy is not updated by RVP ([`Kind::Other`]).
    pub package: Option<Package>,
}

/// A release in GitHub's answer, what RVP reads of it.
#[derive(Debug, Deserialize)]
struct Listed {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ListedAsset>,
}

#[derive(Debug, Deserialize)]
struct ListedAsset {
    name: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

/// The newest release after `current` in GitHub's answer `text` that
/// `kind` can take.
///
/// # Errors
/// Fails when the answer is not a list of releases.
pub fn newest(
    text: &str,
    current: &str,
    kind: &Kind,
    source: &Source,
) -> Result<Option<Release>, String> {
    let listed: Vec<Listed> = serde_json::from_str(text)
        .map_err(|error| format!("the list of releases cannot be read: {error}"))?;
    let current = Version::parse(current).ok_or("this RVP has no version")?;
    let mut newer: Vec<(Version, &Listed)> = listed
        .iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix('v')?)?;
            let pre = release.prerelease || version.is_pre_release();
            (version > current && (current.is_pre_release() || !pre)).then_some((version, release))
        })
        .collect();
    newer.sort_by(|a, b| b.0.cmp(&a.0));
    let found = newer.iter().enumerate().find_map(|(at, (_, release))| {
        let version = &release.tag_name[1..];
        let package = match kind.package(version) {
            None => None,
            Some(name) => Some(package(release, name, source)?),
        };
        Some((at, version.to_owned(), package))
    });
    let Some((at, version, package)) = found else {
        return Ok(None);
    };
    Ok(Some(Release {
        notes: notes(newer[at..].iter().map(|(_, release)| *release)),
        page: format!("{WEBSITE}/releases/tag/v{version}"),
        version,
        package,
    }))
}

/// The package `name` of `release`, when GitHub gives its size and
/// SHA-256.
fn package(release: &Listed, name: String, source: &Source) -> Option<Package> {
    let asset = release.assets.iter().find(|asset| asset.name == name)?;
    let sha256 = asset.digest.as_deref()?.strip_prefix("sha256:")?;
    let hex = sha256.len() == 64 && sha256.bytes().all(|byte| byte.is_ascii_hexdigit());
    (hex && (1..=PACKAGE_LIMIT).contains(&asset.size)).then(|| Package {
        url: format!("{}/{}/{name}", source.files, release.tag_name),
        name,
        size: asset.size,
        sha256: sha256.to_ascii_lowercase(),
    })
}

/// What changed in `releases`, the newest first: each one's notes from
/// their "Changed" heading on (the downloads' table comes before it), under
/// its version when there are several. No pictures and no HTML: the window
/// would fetch what they name.
fn notes<'a>(releases: impl Iterator<Item = &'a Listed>) -> String {
    let releases: Vec<&Listed> = releases.take(NOTES_RELEASES).collect();
    let mut text = String::new();
    for release in &releases {
        let body = release.body.as_deref().unwrap_or_default();
        let body = body.replace("\r\n", "\n");
        let changed = body
            .find("\n## Changed")
            .and_then(|at| body[at + 1..].split_once('\n'))
            .map_or(body.as_str(), |(_, rest)| rest);
        if releases.len() > 1 {
            text.push_str("## RVP ");
            text.push_str(&release.tag_name[1..]);
            text.push_str("\n\n");
        }
        text.push_str(&without_markup(changed.trim()));
        text.push_str("\n\n");
    }
    if let Some((end, _)) = text.char_indices().nth(NOTES_LIMIT) {
        text.truncate(end);
        text.push('…');
    }
    text.trim_end().to_owned()
}

/// `markdown` without HTML tags, pictures and links, whose texts stay: the
/// window has a button for the release's page, and Qt draws links in the
/// system's colour for them, dark blue on GNOME's dark windows too.
fn without_markup(markdown: &str) -> String {
    let mut text = String::with_capacity(markdown.len());
    let mut rest = markdown;
    while let Some(at) = rest.find(['<', '!', '[']) {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let tag = rest.starts_with('<')
            && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "/!?".contains(c));
        if tag {
            // An address in angle brackets is a link, a tag is not.
            let end = rest.find('>').map_or(rest.len(), |end| end + 1);
            if rest.starts_with("<https://") {
                text.push_str(rest[..end].trim_matches(['<', '>']));
            }
            rest = &rest[end..];
        } else if rest.starts_with("![") {
            rest = &rest[1..];
        } else if let Some((label, after)) = rest[1..]
            .split_once("](")
            .filter(|(label, _)| rest.starts_with('[') && !label.contains(['[', ']', '\n']))
            .and_then(|(label, after)| Some((label, after.split_once(')')?.1)))
        {
            text.push_str(&without_markup(label));
            rest = after;
        } else {
            text.push_str(&rest[..1]);
            rest = &rest[1..];
        }
    }
    text.push_str(rest);
    text
}

/// Where a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    Downloading,
    Checking,
    Unpacking,
}

/// An update ready for [`Install::run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// The installer `setup`, for `folder`.
    Setup { setup: PathBuf, folder: PathBuf },
    /// The new files in `folder`'s [`STAGING`] take the old ones' places.
    Folder { folder: PathBuf },
    /// `new` takes the place of the `AppImage` `file`.
    AppImage { file: PathBuf, new: PathBuf },
    /// The .deb `file`, installed while RVP runs.
    Package { file: PathBuf },
    /// Installed already: RVP only starts again.
    Restart { exe: PathBuf },
}

/// What a thread needs to prepare an update.
#[derive(Debug, Clone)]
struct Job {
    /// `<state>/updates`.
    folder: PathBuf,
    package: Package,
    kind: Kind,
}

/// What a thread tells the window's.
#[derive(Debug)]
enum Event {
    Listed(Result<Option<Release>, String>),
    Progress { stage: Stage, done: u64, total: u64 },
    Prepared(Result<Install, String>),
    Cancelled,
}

/// A thread at work: the question, a download or the .deb's installation.
struct Worker {
    events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    /// The download's thread, which ends within a moment once cancelled;
    /// the others end with their programs.
    download: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Worker").finish_non_exhaustive()
    }
}

impl Worker {
    fn start(
        download: bool,
        work: impl FnOnce(&AtomicBool, &Sender<Event>) -> Event + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, events) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let thread = std::thread::Builder::new()
            .name("rvp-update".to_owned())
            .spawn(move || {
                let event = work(&stop, &sender);
                drop(sender.send(event));
            })?;
        Ok(Self {
            events,
            cancel,
            download: download.then_some(thread),
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(thread) = self.download.take() {
            drop(thread.join());
        }
    }
}

/// Downloads and checks `job`'s package, and unpacks what RVP itself puts
/// in place.
fn prepare(job: &Job, cancel: &AtomicBool, sender: &Sender<Event>) -> Result<Install, String> {
    let report = |stage: Stage, done: u64, total: u64| {
        drop(sender.send(Event::Progress { stage, done, total }));
    };
    let Package {
        name,
        url,
        size,
        sha256,
    } = &job.package;
    crate::storage::create_private_dir(&job.folder).map_err(|error| error.to_string())?;
    let lock = std::fs::File::create(job.folder.join(LOCK)).map_err(|error| error.to_string())?;
    if matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
        return Err("another RVP is downloading an update".to_owned());
    }
    let target = job.folder.join(name);
    // Another version's download, whole or not.
    clear_downloads(&job.folder, &[&target, &target.with_extension("part")]);
    if !crate::fetch::complete(&target, *size) {
        crate::fetch::download(url, &target, *size, cancel, &mut |done| {
            report(Stage::Downloading, done, *size);
        })?;
    }
    let found = crate::fetch::file_sha256(&target, cancel, &mut |done| {
        report(Stage::Checking, done, *size);
    })?;
    if found != *sha256 {
        drop(std::fs::remove_file(&target));
        return Err(format!(
            "{name} is not the release's file (SHA-256 {found}): it was deleted"
        ));
    }
    Ok(match &job.kind {
        Kind::Setup { folder } => Install::Setup {
            setup: target,
            folder: folder.clone(),
        },
        Kind::Folder { folder } => {
            unpack(&target, folder, cancel, &mut |done, total| {
                report(Stage::Unpacking, done, total);
            })?;
            Install::Folder {
                folder: folder.clone(),
            }
        }
        Kind::AppImage { file } => {
            // Beside the AppImage: the change is then one rename.
            let new = file.with_file_name(format!(".{name}{NEW}"));
            copy_runnable(&target, &new, file)
                .map_err(|error| format!("{}: {error}", new.display()))?;
            Install::AppImage {
                file: file.clone(),
                new,
            }
        }
        Kind::Package => Install::Package { file: target },
        Kind::Other => return Err("this copy of RVP is not updated by RVP".to_owned()),
    })
}

/// Copies `from` to `new`, with the modes of `old` and the owner's right to
/// run it.
fn copy_runnable(from: &Path, new: &Path, old: &Path) -> std::io::Result<()> {
    std::fs::copy(from, new)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(old)?.permissions().mode() & 0o777;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(mode | 0o500))?;
    }
    #[cfg(not(unix))]
    let _ = old;
    Ok(())
}

/// What the name of an `AppImage`'s copy beside it ends in: `.RVP-` and the
/// version come before it.
const NEW: &str = ".new";
const APPIMAGE_NEW: &str = "-x86_64.AppImage.new";
/// The lock of the RVP that prepares an update.
const LOCK: &str = "lock";
/// The version the user skipped and the update under way ([`Kept`]).
const KEPT: &str = "state.json";

/// Removes the downloads in `<state>/updates` but `keep`.
fn clear_downloads(folder: &Path, keep: &[&Path]) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_name() != LOCK && entry.file_name() != KEPT && !keep.contains(&path.as_path())
        {
            drop(std::fs::remove_file(path));
        }
    }
}

/// Unpacks the portable ZIP `path` into `folder`'s [`STAGING`]`/new`:
/// the files under its `RVP/`, without the portable marker (the folder
/// keeps the settings where it has them). `progress` gets the bytes done
/// and their total.
fn unpack(
    path: &Path,
    folder: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    use std::io::Read as _;
    let staging = folder.join(STAGING);
    if staging.exists() {
        std::fs::remove_dir_all(&staging)
            .map_err(|error| format!("{}: {error}", staging.display()))?;
    }
    let new = staging.join("new");
    std::fs::create_dir_all(&new).map_err(|error| format!("{}: {error}", new.display()))?;
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let mut total = 0_u64;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|error| error.to_string())?;
        total = total.saturating_add(entry.size());
    }
    if total > UNPACKED_LIMIT {
        return Err(format!("the package unpacks to {total} bytes"));
    }
    let mut done = 0;
    for index in 0..zip.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".to_owned());
        }
        let mut entry = zip.by_index(index).map_err(|error| error.to_string())?;
        if !entry.is_file() {
            continue;
        }
        let name = entry
            .enclosed_name()
            .and_then(|name| name.strip_prefix("RVP").ok().map(Path::to_path_buf))
            .filter(|name| !name.as_os_str().is_empty())
            .ok_or("the package is not RVP's portable ZIP")?;
        if name == Path::new(PORTABLE_MARKER) {
            continue;
        }
        let target = new.join(&name);
        let size = entry.size();
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::File::create(&target)
            .and_then(|mut out| std::io::copy(&mut entry.by_ref().take(size), &mut out))
            .map_err(|error| format!("{}: {error}", target.display()))?;
        done += size;
        progress(done, total);
    }
    if !new.join("rvp.exe").is_file() {
        return Err("the package has no rvp.exe".to_owned());
    }
    Ok(())
}

/// The files under `folder`, relative to it, `rvp.exe` last: a folder left
/// half changed (the power went) still has a program that starts.
fn files_of(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(at) = folders.pop() {
        for entry in std::fs::read_dir(folder.join(&at))? {
            let entry = entry?;
            let name = at.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                folders.push(name);
            } else {
                files.push(name);
            }
        }
    }
    files.sort_by_key(|name| (name == Path::new("rvp.exe"), name.clone()));
    Ok(files)
}

/// Renames `from` to `to`, trying again for two seconds: a virus scanner
/// holds a new file for a moment.
fn rename(from: &Path, to: &Path) -> Result<(), String> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if tries == 20 || error.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("{}: {error}", to.display()));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
        tries += 1;
    }
}

/// Puts the new files of `folder`'s [`STAGING`]`/new` in place; the ones
/// they replace go to `old` there (Windows renames the files of a running
/// program, but writes over none). A failure puts all of them back.
fn swap(folder: &Path) -> Result<(), String> {
    let new = folder.join(STAGING).join("new");
    let old = folder.join(STAGING).join("old");
    let files = files_of(&new).map_err(|error| format!("{}: {error}", new.display()))?;
    let mut done: Vec<(&PathBuf, bool)> = Vec::with_capacity(files.len());
    let place = |file: &PathBuf| -> Result<bool, String> {
        let target = folder.join(file);
        let made = |path: &Path| {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(|error| format!("{}: {error}", path.display()))
        };
        let had = std::fs::symlink_metadata(&target).is_ok();
        if had {
            made(&old.join(file))?;
            rename(&target, &old.join(file))?;
        }
        made(&target)
            .and_then(|()| rename(&new.join(file), &target))
            .map_err(
                |error| match had.then(|| rename(&old.join(file), &target)) {
                    Some(Err(back)) => format!("{error}; not put back: {back}"),
                    _ => error,
                },
            )?;
        Ok(had)
    };
    for file in &files {
        match place(file) {
            Ok(had) => done.push((file, had)),
            Err(mut error) => {
                for (file, had) in done.into_iter().rev() {
                    let target = folder.join(file);
                    let back = rename(&target, &new.join(file)).and_then(|()| {
                        if had {
                            rename(&old.join(file), &target)
                        } else {
                            Ok(())
                        }
                    });
                    if let Err(back) = back {
                        error = format!("{error}; not put back: {back}");
                    }
                }
                return Err(error);
            }
        }
    }
    Ok(())
}

/// Starts `exe` again, without the variables RVP set for itself; it waits
/// for this process's end ([`wait_for_the_old`]) as long as the process
/// returned here is kept.
fn start_again(exe: &Path, own_variables: &[String]) -> Result<std::process::Child, String> {
    let mut command = std::process::Command::new(exe);
    command
        .arg(format!("--{AFTER_UPDATE}"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    for name in own_variables {
        command.env_remove(name);
    }
    if let Some(folder) = exe.parent() {
        command.current_dir(folder);
    }
    command
        .spawn()
        .map_err(|error| format!("{}: {error}", exe.display()))
}

/// The start of an RVP that an update started (`--after-update`): waits
/// for the end of the RVP before it, which holds the other end of this
/// one's standard input ([`OLD_LIMIT`] at most).
pub fn wait_for_the_old() {
    let (sender, ended) = channel();
    let reading = std::thread::Builder::new()
        .name("rvp-old".to_owned())
        .spawn(move || {
            drop(std::io::copy(
                &mut std::io::stdin().lock(),
                &mut std::io::sink(),
            ));
            let _ = sender.send(());
        });
    if reading.is_ok() {
        let _ = ended.recv_timeout(OLD_LIMIT);
    }
}

impl Install {
    /// Installs the update as the process's last act and starts RVP again
    /// (the installer does so itself). A failure leaves the copy as it was,
    /// started again, and is told by it (`<state>/updates`). The process
    /// returned must be kept to the end: the new RVP waits for it.
    /// `own_variables`: what RVP set in its environment for itself.
    #[must_use]
    pub fn run(self, state: &Path, own_variables: &[String]) -> Option<std::process::Child> {
        let (exe, installed) = match self {
            Self::Setup { setup, folder } => {
                let started = start_setup(&setup, &folder, own_variables);
                if started.is_ok() {
                    return None;
                }
                (folder.join("rvp.exe"), started)
            }
            Self::Folder { folder } => {
                let swapped = swap(&folder);
                (folder.join("rvp.exe"), swapped)
            }
            Self::AppImage { file, new } => {
                let renamed = rename(&new, &file);
                if renamed.is_err() {
                    drop(std::fs::remove_file(&new));
                }
                (file, renamed)
            }
            Self::Package { file } => (
                PathBuf::from(PACKAGE_EXE),
                Err(format!("{} was not installed", file.display())),
            ),
            Self::Restart { exe } => (exe, Ok(())),
        };
        let folder = state.join("updates");
        let failed = |error: &str| {
            let mut kept = Kept::read(&folder);
            if let Some(pending) = &mut kept.pending {
                pending.error = Some(error.to_owned());
            }
            kept.write(&folder);
        };
        if let Err(error) = &installed {
            failed(error);
        }
        match start_again(&exe, own_variables) {
            Ok(child) => Some(child),
            Err(error) => {
                if installed.is_ok() {
                    failed(&error);
                }
                None
            }
        }
    }
}

/// Starts RVP's installer for `folder`: it waits for this process's end,
/// asks nothing and starts the new RVP (`/UPDATE` in
/// `packaging/windows/rvp.nsi`).
fn start_setup(setup: &Path, folder: &Path, own_variables: &[String]) -> Result<(), String> {
    let mut command = std::process::Command::new(setup);
    command.arg("/UPDATE");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // NSIS takes the rest of the line after `/D=`, never in quotes.
        command.raw_arg(format!("/D={}", folder.display()));
    }
    #[cfg(not(windows))]
    command.arg(format!("/D={}", folder.display()));
    for name in own_variables {
        command.env_remove(name);
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|error| format!("{}: {error}", setup.display()))
}

/// Installs the .deb `file` with the administrator's password, which the
/// desktop asks for.
fn install_package(file: &Path) -> Result<Install, String> {
    let by_hand = || format!("install it yourself: sudo apt install {}", file.display());
    let output = std::process::Command::new("pkexec")
        .args(["/usr/bin/apt-get", "install", "--yes", "--"])
        .arg(file)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("pkexec: {error}; {}", by_hand()))?;
    match output.status.code() {
        Some(0) => Ok(Install::Restart {
            exe: PathBuf::from(PACKAGE_EXE),
        }),
        // pkexec's: the question was dismissed, or nobody may answer it.
        Some(126) => Err("the administrator's password was not given".to_owned()),
        Some(127) => Err(format!("no authorization; {}", by_hand())),
        _ => {
            let text = String::from_utf8_lossy(&output.stderr);
            let last = text
                .lines()
                .rev()
                .find(|line| line.starts_with("E:"))
                .or_else(|| text.lines().rev().find(|line| !line.trim().is_empty()))
                .unwrap_or_default();
            Err(format!("apt-get: {}; {}", last.trim(), by_hand()))
        }
    }
}

/// What `<state>/updates/state.json` keeps.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The version the user does not want to hear of again.
    skip: Option<String>,
    /// The update RVP closed for.
    pending: Option<Pending>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Pending {
    to: String,
    error: Option<String>,
}

impl Kept {
    fn read(folder: &Path) -> Self {
        std::fs::read(folder.join(KEPT))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write(&self, folder: &Path) {
        let written = crate::storage::create_private_dir(folder)
            .and_then(|()| serde_json::to_vec_pretty(self).map_err(std::io::Error::other))
            .and_then(|bytes| crate::storage::write_unflushed(&folder.join(KEPT), &bytes));
        if let Err(error) = written {
            crate::log::report(
                crate::log::Level::Warning,
                &format!("updates: cannot write {KEPT}: {error}"),
            );
        }
    }
}

/// Where the update is.
#[derive(Debug, Default)]
enum Phase {
    #[default]
    Idle,
    Asking,
    /// This RVP is the newest.
    Newest,
    /// A newer release waits for the user ([`State::release`]).
    Available,
    Preparing(Stage, u64, u64),
    Ready(Install),
    /// The .deb's installation runs.
    Installing,
}

/// The updates' state in the [`App`].
#[derive(Debug, Default)]
pub(crate) struct State {
    source: Option<Source>,
    kind: Kind,
    /// RVP asks on its own once the start is over.
    automatic: bool,
    started: Option<Instant>,
    phase: Phase,
    worker: Option<Worker>,
    release: Option<Release>,
    /// The user asked: every answer shows.
    asked: bool,
    /// The user chose Download and install: it is installed once ready,
    /// unless something plays.
    install: bool,
    error: Option<String>,
    /// What the update before this start did, for the first tick.
    notice: Option<UiRequest>,
    kept: Kept,
}

impl App {
    /// `<state>/updates`.
    fn updates_folder(&self) -> PathBuf {
        self.state_dir().join("updates")
    }

    /// The shell's part at start: how this copy is updated, where the
    /// releases come from, and whether RVP asks on its own (self-tests and
    /// the screen saver do not). Without it RVP never asks. Tells what the
    /// update before this start did and clears up after it.
    pub fn set_updates(&mut self, kind: Kind, source: Source, automatic: bool) {
        let folder = self.updates_folder();
        let mut kept = Kept::read(&folder);
        if let Some(pending) = kept.pending.take() {
            let done = pending.to == CURRENT;
            let text = if done {
                format!("RVP was updated to {CURRENT}")
            } else {
                let why = pending.error.map(|why| format!(": {why}"));
                format!(
                    "RVP {} was not installed{}",
                    pending.to,
                    why.unwrap_or_default()
                )
            };
            kept.write(&folder);
            clear_up(&kind, done.then_some(folder));
            self.updates.notice = Some(if done {
                UiRequest::Osd(text)
            } else {
                UiRequest::Message(text)
            });
        }
        self.updates.kept = kept;
        self.updates.kind = kind;
        self.updates.source = Some(source);
        self.updates.automatic = automatic;
    }

    /// Each second: asks once after the start, and takes what the threads
    /// say.
    pub fn update_tick(&mut self, now: Instant) -> Option<UiRequest> {
        // The log and the picture the notice shows over come with the start.
        if self.started
            && let Some(notice) = self.updates.notice.take()
        {
            if let UiRequest::Osd(text) | UiRequest::Message(text) = &notice {
                crate::log::report(crate::log::Level::Info, &format!("updates: {text}"));
            }
            return Some(notice);
        }
        let started = *self.updates.started.get_or_insert(now);
        if self.updates.automatic && now.duration_since(started) >= AFTER_START {
            self.updates.automatic = false;
            if self.settings.general.check_updates {
                self.ask_for_releases();
            }
        }
        let events: Vec<Event> = self.updates.worker.as_ref()?.events.try_iter().collect();
        let mut request = None;
        for event in events {
            request = self.update_event(event).or(request);
        }
        request
    }

    fn update_event(&mut self, event: Event) -> Option<UiRequest> {
        let updates = &mut self.updates;
        match event {
            Event::Progress { stage, done, total } => {
                updates.phase = Phase::Preparing(stage, done, total);
                None
            }
            Event::Listed(Err(error)) => {
                updates.worker = None;
                updates.phase = Phase::Idle;
                crate::log::report(
                    crate::log::Level::Info,
                    &format!("updates: cannot ask for the newest version: {error}"),
                );
                updates.error = updates.asked.then_some(error);
                None
            }
            Event::Listed(Ok(None)) => {
                updates.worker = None;
                updates.phase = Phase::Newest;
                crate::log::report(
                    crate::log::Level::Info,
                    &format!("updates: RVP {CURRENT} is the newest"),
                );
                // A download never installed: this RVP came another way.
                let kind = updates.kind.clone();
                clear_up(&kind, Some(self.updates_folder()));
                None
            }
            Event::Listed(Ok(Some(release))) => {
                updates.worker = None;
                updates.phase = Phase::Available;
                let skipped = updates.kept.skip.as_deref() == Some(&release.version);
                let own = release.package.is_some();
                crate::log::report(
                    crate::log::Level::Info,
                    &format!("updates: RVP {} is available", release.version),
                );
                updates.release = Some(release);
                if updates.asked {
                    None
                } else if skipped {
                    updates.phase = Phase::Idle;
                    None
                } else if own && self.settings.general.download_updates {
                    // The window shows once it is downloaded.
                    self.prepare_update(false);
                    None
                } else {
                    Some(UiRequest::Update { asked: false })
                }
            }
            Event::Cancelled => {
                updates.worker = None;
                updates.phase = Phase::Available;
                None
            }
            Event::Prepared(Err(error)) => {
                updates.worker = None;
                updates.phase = Phase::Available;
                crate::log::report(
                    crate::log::Level::Warning,
                    &format!("updates: the update failed: {error}"),
                );
                updates.error = Some(error);
                Some(UiRequest::Update { asked: false })
            }
            Event::Prepared(Ok(install)) => {
                updates.worker = None;
                let installed = matches!(install, Install::Restart { .. });
                let go = installed || (updates.install && !self.model.media_loaded());
                updates.phase = Phase::Ready(install);
                if go {
                    self.install_update()
                } else {
                    Some(UiRequest::Update { asked: false })
                }
            }
        }
    }

    /// Misc > Check for updates: asks again unless a download runs or waits
    /// for its installation, and shows the window.
    pub fn check_updates(&mut self) -> UiRequest {
        self.updates.asked = true;
        if self.updates.worker.is_none() && !matches!(self.updates.phase, Phase::Ready(_)) {
            self.ask_for_releases();
        }
        UiRequest::Update { asked: true }
    }

    fn ask_for_releases(&mut self) {
        let Some(source) = self.updates.source.clone() else {
            return;
        };
        let kind = self.updates.kind.clone();
        self.updates.error = None;
        let worker = Worker::start(false, move |_, _| {
            let answer = crate::fetch::text(
                &source.list,
                &["Accept: application/vnd.github+json"],
                ANSWER_LIMIT,
                ANSWER_SECONDS,
            );
            Event::Listed(answer.and_then(|text| newest(&text, CURRENT, &kind, &source)))
        });
        self.updates.phase = Phase::Asking;
        self.update_worker(worker);
    }

    /// Downloads and checks the release that waits; `install`: the user
    /// chose Download and install.
    pub fn prepare_update(&mut self, install: bool) {
        let updates = &mut self.updates;
        let Some(package) = updates.release.as_ref().and_then(|r| r.package.clone()) else {
            return;
        };
        if updates.worker.is_some() || !matches!(updates.phase, Phase::Available | Phase::Idle) {
            return;
        }
        updates.install = install;
        updates.error = None;
        updates.phase = Phase::Preparing(Stage::Downloading, 0, package.size);
        let job = Job {
            package,
            kind: updates.kind.clone(),
            folder: self.updates_folder(),
        };
        let worker = Worker::start(true, move |cancel, sender| {
            match prepare(&job, cancel, sender) {
                Err(_) if cancel.load(Ordering::Relaxed) => Event::Cancelled,
                prepared => Event::Prepared(prepared),
            }
        });
        self.update_worker(worker);
    }

    fn update_worker(&mut self, worker: std::io::Result<Worker>) {
        match worker {
            Ok(worker) => self.updates.worker = Some(worker),
            Err(error) => {
                self.updates.phase = Phase::Idle;
                self.updates.error = Some(error.to_string());
            }
        }
    }

    /// Stops the download (what came stays for the next one).
    pub fn cancel_update(&mut self) {
        if let (Some(worker), Phase::Preparing(..)) = (&self.updates.worker, &self.updates.phase) {
            worker.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The start does not offer this release again (Misc > Check for
    /// updates still does).
    pub fn skip_update(&mut self) {
        let Some(release) = &self.updates.release else {
            return;
        };
        self.updates.kept.skip = Some(release.version.clone());
        self.updates.kept.write(&self.updates_folder());
    }

    /// Install and restart: RVP closes and installs what is ready (the
    /// .deb first, while RVP runs).
    pub fn install_update(&mut self) -> Option<UiRequest> {
        let folder = self.updates_folder();
        let state = self.state_dir().to_path_buf();
        let updates = &mut self.updates;
        let Phase::Ready(install) = &updates.phase else {
            return None;
        };
        let install = install.clone();
        updates.error = None;
        if let Install::Package { file } = install {
            let worker = Worker::start(false, move |_, _| Event::Prepared(install_package(&file)));
            updates.phase = Phase::Installing;
            self.update_worker(worker);
            return None;
        }
        // On Windows another window of this copy would go on with files of
        // two versions.
        let shared = matches!(install, Install::Setup { .. } | Install::Folder { .. });
        if shared && crate::skin_marker::others(&state, std::process::id()) {
            updates.error = Some("close the other RVP windows first".to_owned());
            return Some(UiRequest::Update { asked: true });
        }
        updates.kept.pending = Some(Pending {
            to: updates
                .release
                .as_ref()
                .map(|release| release.version.clone())
                .unwrap_or_default(),
            error: None,
        });
        updates.kept.write(&folder);
        Some(UiRequest::InstallUpdate(install))
    }

    /// The update window's texts: `state` (`idle`, `asking`, `newest`,
    /// `available`, `downloading`, `checking`, `unpacking`, `ready`,
    /// `installing`), `current` and the release's `version`, `notes`,
    /// `page` and `size`, `own` (RVP updates this copy itself), `password`
    /// (the installation asks for the administrator's), `done` and `total`
    /// bytes, `error`, `checks` (the start's question is on).
    #[must_use]
    pub fn update_status(&self) -> serde_json::Value {
        let updates = &self.updates;
        let (state, done, total) = match &updates.phase {
            Phase::Idle => ("idle", 0, 0),
            Phase::Asking => ("asking", 0, 0),
            Phase::Newest => ("newest", 0, 0),
            Phase::Available => ("available", 0, 0),
            Phase::Preparing(Stage::Downloading, done, total) => ("downloading", *done, *total),
            Phase::Preparing(Stage::Checking, done, total) => ("checking", *done, *total),
            Phase::Preparing(Stage::Unpacking, done, total) => ("unpacking", *done, *total),
            Phase::Ready(_) => ("ready", 0, 0),
            Phase::Installing => ("installing", 0, 0),
        };
        let release = updates.release.as_ref();
        let package = release.and_then(|release| release.package.as_ref());
        serde_json::json!({
            "state": state,
            "current": CURRENT,
            "version": release.map(|release| &release.version),
            "notes": release.map(|release| &release.notes),
            "page": release.map_or_else(|| format!("{WEBSITE}/releases"), |r| r.page.clone()),
            "size": package.map(|package| package.size),
            "own": package.is_some(),
            "password": updates.kind == Kind::Package,
            "done": done,
            "total": total,
            "error": updates.error,
            "checks": self.settings.general.check_updates,
        })
    }
}

/// Removes what an update left, on a thread of its own (a version's files
/// are half a gigabyte): the portable folder's old and unpacked files, an
/// `AppImage`'s copy beside it and the `downloads`, unless another RVP
/// prepares an update there now.
fn clear_up(kind: &Kind, downloads: Option<PathBuf>) {
    let kind = kind.clone();
    let clearing = std::thread::Builder::new()
        .name("rvp-update".to_owned())
        .spawn(move || clear_up_now(&kind, downloads.as_deref()));
    drop(clearing);
}

fn clear_up_now(kind: &Kind, downloads: Option<&Path>) {
    let lock = downloads.and_then(|folder| std::fs::File::open(folder.join(LOCK)).ok());
    if let Some(lock) = &lock
        && matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock))
    {
        return;
    }
    match kind {
        Kind::Folder { folder } => {
            let staging = folder.join(STAGING);
            if staging.is_dir() {
                drop(std::fs::remove_dir_all(staging));
            }
        }
        Kind::AppImage { file } => {
            let folder = file.parent().unwrap_or(Path::new("/"));
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with(".RVP-") && name.ends_with(APPIMAGE_NEW) {
                    drop(std::fs::remove_file(entry.path()));
                }
            }
        }
        Kind::Setup { .. } | Kind::Package | Kind::Other => {}
    }
    if let Some(downloads) = downloads {
        clear_downloads(downloads, &[]);
    }
    // Not left to the file's end: a program RVP starts meanwhile holds it
    // too, from its fork to its exec.
    if let Some(lock) = &lock {
        drop(lock.unlock());
    }
}

#[cfg(test)]
mod tests;
