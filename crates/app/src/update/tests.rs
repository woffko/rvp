use std::io::Write as _;

use sha2::{Digest as _, Sha256};

use super::*;
use crate::Settings;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn scratch(name: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("rvp-update-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).expect("scratch");
    Scratch(dir)
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    std::fs::write(path, bytes).expect("write");
}

fn sha256(bytes: &[u8]) -> String {
    crate::fetch::hex(&Sha256::digest(bytes))
}

/// A release as GitHub lists it, its packages by name and bytes.
fn listed(tag: &str, pre: bool, packages: &[(&str, &[u8])]) -> serde_json::Value {
    let assets: Vec<_> = packages
        .iter()
        .map(|(name, bytes)| {
            serde_json::json!({
                "name": name, "size": bytes.len(), "digest": format!("sha256:{}", sha256(bytes)),
            })
        })
        .collect();
    serde_json::json!({
        "tag_name": tag, "draft": false, "prerelease": pre, "assets": assets,
        "body": format!("The words.\r\n\r\n## Downloads\r\n\r\n| a | b |\r\n\r\n## Changed since then\r\n\r\n- {tag} changed"),
    })
}

fn folder_kind() -> Kind {
    Kind::Folder {
        folder: PathBuf::from("rvp"),
    }
}

#[test]
fn versions_follow_semantic_versioning() {
    let order = [
        "0.1.0-alpha.4",
        "0.1.0-alpha.5",
        "0.1.0-alpha.10",
        "0.1.0-alpha.beta",
        "0.1.0-beta.1",
        "0.1.0",
        "0.1.1-alpha.1",
        "0.1.1",
        "0.2.0",
        "0.10.0",
        "1.0.0",
    ];
    let versions: Vec<Version> = order
        .iter()
        .map(|text| Version::parse(text).expect("version"))
        .collect();
    assert!(versions.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        Version::parse("0.1.0-alpha.4+git.20261219.a5fa882"),
        Version::parse("0.1.0-alpha.4")
    );
    for bad in [
        "",
        "1",
        "1.0",
        "1.0.0.0",
        "1.0.x",
        "1.0.0-",
        "1.0.0-a..b",
        "1.0.0-a/b",
        "+1.0.0",
        "20261029",
    ] {
        assert_eq!(Version::parse(bad), None, "{bad}");
    }
    assert!(Version::parse(CURRENT).is_some());
}

#[test]
fn the_newest_release_with_this_copys_package_is_offered() {
    let source = Source::github();
    let zip = |version: &str| format!("RVP-{version}-windows-x64-portable.zip");
    let five = zip("0.1.0-alpha.5");
    let mut without_digest = listed("v0.1.0-alpha.7", true, &[(&zip("0.1.0-alpha.7"), b"7")]);
    without_digest["assets"][0]["digest"] = serde_json::Value::Null;
    let mut draft = listed("v0.1.0-alpha.8", true, &[(&zip("0.1.0-alpha.8"), b"8")]);
    draft["draft"] = true.into();
    let answer = serde_json::json!([
        draft,
        without_digest,
        // Still uploading: only the installer is there.
        listed(
            "v0.1.0-alpha.6",
            true,
            &[("RVP-0.1.0-alpha.6-windows-x64-setup.exe", b"6")]
        ),
        listed("libmpv-20270101", true, &[(&zip("20270101"), b"m")]),
        listed("v0.1.0-alpha.5", true, &[(&five, b"five")]),
        listed("v0.1.0-alpha.4", true, &[(&zip("0.1.0-alpha.4"), b"four")]),
    ])
    .to_string();
    let found = newest(&answer, "0.1.0-alpha.4", &folder_kind(), &source)
        .expect("a list")
        .expect("a release");
    assert_eq!(found.version, "0.1.0-alpha.5");
    assert_eq!(
        found.page,
        "https://github.com/woffko/rvp/releases/tag/v0.1.0-alpha.5"
    );
    assert_eq!(
        found.package,
        Some(Package {
            url: format!("https://github.com/woffko/rvp/releases/download/v0.1.0-alpha.5/{five}"),
            name: five,
            size: 4,
            sha256: sha256(b"five"),
        })
    );
    assert_eq!(found.notes, "- v0.1.0-alpha.5 changed");

    // The installer's copy gets the later one, a copy RVP does not update
    // hears of the newest.
    let setup = Kind::Setup {
        folder: PathBuf::from("rvp"),
    };
    let version = |kind: &Kind, current: &str| {
        newest(&answer, current, kind, &source)
            .expect("a list")
            .map(|release| release.version)
    };
    assert_eq!(
        version(&setup, "0.1.0-alpha.4").as_deref(),
        Some("0.1.0-alpha.6")
    );
    assert_eq!(
        version(&Kind::Other, "0.1.0-alpha.4").as_deref(),
        Some("0.1.0-alpha.7")
    );
    // The same version, a newer one, and a finished one, which hears of no
    // pre-release.
    assert_eq!(version(&folder_kind(), "0.1.0-alpha.5"), None);
    assert_eq!(version(&folder_kind(), "0.1.0-alpha.9"), None);
    assert_eq!(version(&Kind::Other, "0.0.9"), None);

    assert!(newest("{}", "0.1.0", &folder_kind(), &source).is_err());
    assert_eq!(newest("[]", "0.1.0", &folder_kind(), &source), Ok(None));
}

#[test]
fn notes_name_each_release_and_hold_no_pictures_or_html() {
    let answer = serde_json::json!([
        listed("v0.1.0-alpha.6", true, &[]),
        listed("v0.1.0-alpha.5", true, &[]),
        listed("v0.1.0-alpha.4", true, &[]),
    ])
    .to_string();
    let found = newest(&answer, "0.1.0-alpha.4", &Kind::Other, &Source::github())
        .expect("a list")
        .expect("a release");
    assert_eq!(
        found.notes,
        "## RVP 0.1.0-alpha.6\n\n- v0.1.0-alpha.6 changed\n\n\
         ## RVP 0.1.0-alpha.5\n\n- v0.1.0-alpha.5 changed"
    );
    assert_eq!(
        without_markup(
            "a <img src=\"https://x/y.png\"> b ![shot](https://x/z.png) 1 < 2! <https://x/>"
        ),
        "a  b shot 1 < 2! https://x/"
    );
    assert_eq!(without_markup("ends in <img"), "ends in ");
    assert_eq!(
        without_markup("- [x] See [the **page**](https://x/) (more), [no link] [a](b"),
        "- [x] See the **page** (more), [no link] [a](b"
    );
}

#[test]
fn a_copy_knows_how_it_is_updated() {
    let dir = scratch("kind");
    let none = |_: &str| None;
    let exe = dir.0.join("rvp.exe");
    let windows = || Kind::of(&exe, none, true, || false);
    let folder = dir.0.clone();
    if !cfg!(target_arch = "x86_64") {
        assert_eq!(windows(), Kind::Other);
        return;
    }
    write(&exe, b"");
    assert_eq!(windows(), Kind::Other);
    write(&dir.0.join("Qt6Core.dll"), b"");
    assert_eq!(
        windows(),
        Kind::Folder {
            folder: folder.clone()
        }
    );
    write(&dir.0.join("uninstall.exe"), b"");
    assert_eq!(
        windows(),
        Kind::Setup {
            folder: folder.clone()
        }
    );
    write(&dir.0.join(PORTABLE_MARKER), b"");
    assert_eq!(windows(), Kind::Folder { folder });

    // Linux: an AppImage's own program, not one it started; the .deb's
    // program once dpkg knows it.
    let file = dir.0.join("RVP.AppImage");
    write(&file, b"");
    let image = dir.0.join("mount");
    let var = |name: &str| match name {
        "APPIMAGE" => Some(file.clone().into_os_string()),
        "APPDIR" => Some(image.clone().into_os_string()),
        _ => None,
    };
    let linux = |exe: &Path, packaged: bool| Kind::of(exe, var, false, || packaged);
    if cfg!(unix) {
        assert_eq!(
            linux(&image.join("usr/bin/rvp"), false),
            Kind::AppImage { file: file.clone() }
        );
        assert_eq!(linux(Path::new("/usr/bin/rvp"), false), Kind::Other);
        assert_eq!(linux(Path::new(PACKAGE_EXE), true), Kind::Package);
        assert_eq!(linux(Path::new(PACKAGE_EXE), false), Kind::Other);
    }
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .expect("entry");
        zip.write_all(bytes).expect("bytes");
    }
    zip.finish().expect("zip").into_inner()
}

/// A portable copy with a user's files, and the ZIP of the next version.
fn portable(dir: &Path) -> (PathBuf, PathBuf) {
    let folder = dir.join("RVP");
    for (name, bytes) in [
        ("rvp.exe", &b"old program"[..]),
        ("Qt6Core.dll", b"old library"),
        (PORTABLE_MARKER, b""),
        ("settings.json", b"mine"),
        ("libdvdcss-2.dll", b"mine too"),
        ("qml/Rvp/a.qml", b"old a"),
    ] {
        write(&folder.join(name), bytes);
    }
    let zip = dir.join("new.zip");
    write(
        &zip,
        &zip_of(&[
            ("RVP/rvp.exe", b"new program"),
            ("RVP/Qt6Core.dll", b"new library"),
            ("RVP/rvp.portable", b""),
            ("RVP/qml/Rvp/a.qml", b"new a"),
            ("RVP/qml/Rvp/deep/b.qml", b"new b"),
        ]),
    );
    (folder, zip)
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| format!("{}: {error}", path.display()))
}

#[test]
fn a_portable_folder_takes_the_new_files_and_keeps_the_users() {
    let dir = scratch("swap");
    let (folder, zip) = portable(&dir.0);
    // Without the marker the folder keeps its settings elsewhere: the ZIP's
    // does not move them.
    std::fs::remove_file(folder.join(PORTABLE_MARKER)).expect("marker");
    let go = AtomicBool::new(false);
    let mut last = (0, 0);
    unpack(&zip, &folder, &go, &mut |done, total| last = (done, total)).expect("unpacked");
    assert_eq!(last.0, last.1);
    assert_eq!(text(&folder.join("rvp.exe")), "old program");
    swap(&folder).expect("swapped");
    for (name, now) in [
        ("rvp.exe", "new program"),
        ("Qt6Core.dll", "new library"),
        ("qml/Rvp/a.qml", "new a"),
        ("qml/Rvp/deep/b.qml", "new b"),
        ("settings.json", "mine"),
        ("libdvdcss-2.dll", "mine too"),
        ("rvp-update/old/rvp.exe", "old program"),
    ] {
        assert_eq!(text(&folder.join(name)), now, "{name}");
    }
    assert!(!folder.join(PORTABLE_MARKER).exists());
}

#[test]
fn a_failed_swap_puts_every_file_back() {
    let dir = scratch("back");
    let (folder, zip) = portable(&dir.0);
    let go = AtomicBool::new(false);
    unpack(&zip, &folder, &go, &mut |_, _| {}).expect("unpacked");
    // A file where the new version has a folder.
    write(&folder.join("qml/Rvp/deep"), b"a file");
    let error = swap(&folder).expect_err("a file is in the way");
    assert!(!error.contains("not put back"), "{error}");
    for (name, now) in [
        ("rvp.exe", "old program"),
        ("Qt6Core.dll", "old library"),
        ("qml/Rvp/a.qml", "old a"),
        ("qml/Rvp/deep", "a file"),
        ("settings.json", "mine"),
    ] {
        assert_eq!(text(&folder.join(name)), now, "{name}");
    }
}

#[test]
fn a_zip_that_is_not_rvps_is_refused() {
    let dir = scratch("zip");
    let go = AtomicBool::new(false);
    for files in [
        &[("RVP/../../out.txt", &b"x"[..]), ("RVP/rvp.exe", b"x")][..],
        &[("other/rvp.exe", b"x")],
        &[("RVP/readme.txt", b"x")],
    ] {
        let folder = dir.0.join("RVP");
        let zip = dir.0.join("bad.zip");
        write(&zip, &zip_of(files));
        std::fs::create_dir_all(&folder).expect("folder");
        assert!(unpack(&zip, &folder, &go, &mut |_, _| {}).is_err());
        assert!(!dir.0.join("out.txt").exists());
    }
}

/// An App on `dir`, updated as `kind` from the feed folder there; `None`
/// without curl.
fn app(dir: &Path, kind: Kind) -> Option<App> {
    let curl = std::process::Command::new("curl").arg("--version").output();
    if !curl.is_ok_and(|output| output.status.success()) {
        eprintln!("skipped: no curl");
        return None;
    }
    let feed = dir.join("feed").display().to_string().replace('\\', "/");
    let url = format!("file:///{}", feed.trim_start_matches('/'));
    let mut app = App::new(Settings::default(), &dir.join("state")).expect("app");
    app.set_updates(kind, Source::folder(&url), true);
    Some(app)
}

/// Ticks until `done` or a request comes (20 s at most).
fn until(app: &mut App, done: impl Fn(&App) -> bool) -> Option<UiRequest> {
    let start = Instant::now();
    // The first tick starts the wait after the start; the next is past it.
    if let Some(request) = app.update_tick(start) {
        return Some(request);
    }
    while start.elapsed() < Duration::from_secs(20) && !done(app) {
        let request = app.update_tick(Instant::now() + 2 * AFTER_START);
        if request.is_some() {
            return request;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

fn state(app: &App) -> String {
    app.update_status()["state"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The feed's one release: 9.0.0 with an `AppImage` of `bytes`, listed as
/// `said`.
fn feed(dir: &Path, bytes: &[u8], said: &[u8]) {
    let name = "RVP-9.0.0-x86_64.AppImage";
    write(&dir.join("feed/v9.0.0").join(name), bytes);
    let answer = serde_json::json!([listed("v9.0.0", false, &[(name, said)])]);
    write(
        &dir.join("feed/releases.json"),
        answer.to_string().as_bytes(),
    );
}

#[test]
fn the_start_offers_a_release_once_unless_it_was_skipped_or_is_off() {
    let dir = scratch("offer");
    feed(&dir.0, b"new", b"new");
    let Some(mut first) = app(&dir.0, Kind::Other) else {
        return;
    };
    assert_eq!(
        until(&mut first, |_| false),
        Some(UiRequest::Update { asked: false })
    );
    let status = first.update_status();
    assert_eq!(status["version"], "9.0.0");
    assert_eq!(status["current"], CURRENT);
    assert_eq!(status["own"], false);
    first.skip_update();

    // Skipped: the next start is quiet, the menu's command still finds it.
    let mut second = app(&dir.0, Kind::Other).expect("curl");
    let listed = |app: &App| app.updates.release.is_some();
    assert_eq!(until(&mut second, listed), None);
    assert!(listed(&second));
    assert_eq!(second.check_updates(), UiRequest::Update { asked: true });
    assert_eq!(until(&mut second, |app| state(app) == "available"), None);
    assert_eq!(state(&second), "available");

    let mut third = app(&dir.0, Kind::Other).expect("curl");
    third.settings.general.check_updates = false;
    for _ in 0..3 {
        assert_eq!(third.update_tick(Instant::now() + 2 * AFTER_START), None);
    }
    assert_eq!(state(&third), "idle");
}

#[test]
fn a_file_that_is_not_the_releases_is_deleted() {
    let dir = scratch("changed");
    feed(&dir.0, b"evil", b"good");
    let file = dir.0.join("RVP.AppImage");
    write(&file, b"old");
    let Some(mut app) = app(&dir.0, Kind::AppImage { file: file.clone() }) else {
        return;
    };
    until(&mut app, |_| false);
    app.prepare_update(true);
    assert_eq!(
        until(&mut app, |_| false),
        Some(UiRequest::Update { asked: false })
    );
    let status = app.update_status();
    assert_eq!(status["state"], "available");
    assert!(
        status["error"]
            .as_str()
            .is_some_and(|error| error.contains("not the release's file")),
        "{status}"
    );
    assert_eq!(text(&file), "old");
    let left = dir.0.join("state/updates/RVP-9.0.0-x86_64.AppImage");
    assert!(!left.exists());
}

/// The whole way: offered, downloaded, checked, installed as RVP ends, and
/// started again, waiting for the end of the old one.
#[cfg(unix)]
#[test]
fn an_appimage_is_replaced_and_started_again() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch("appimage");
    let said = dir.0.join("said.txt");
    let new = format!(
        "#!/bin/sh\necho \"$1 ${{MINE-unset}} $PWD\" > '{0}.part'\ncat\necho ended >> '{0}.part'\nmv '{0}.part' '{0}'\n",
        said.display()
    );
    feed(&dir.0, new.as_bytes(), new.as_bytes());
    let file = dir.0.join("bin/RVP.AppImage");
    write(&file, b"old");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let Some(mut app) = app(&dir.0, Kind::AppImage { file: file.clone() }) else {
        return;
    };
    app.settings.general.download_updates = true;
    // Downloaded on its own, it waits for the user.
    assert_eq!(
        until(&mut app, |_| false),
        Some(UiRequest::Update { asked: false })
    );
    assert_eq!(state(&app), "ready");
    assert_eq!(text(&file), "old");
    let Some(UiRequest::InstallUpdate(install)) = app.install_update() else {
        panic!("not installed: {}", app.update_status());
    };
    let state_dir = dir.0.join("state");
    drop(app);
    let child = install
        .run(&state_dir, &["MINE".to_owned()])
        .expect("started again");
    assert_eq!(text(&file), new);
    let mode = std::fs::metadata(&file).expect("file").permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
    // It waits as long as the old process lives.
    std::thread::sleep(Duration::from_millis(300));
    assert!(!said.exists());
    drop(child);
    let start = Instant::now();
    while !said.exists() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let bin = dir.0.join("bin");
    assert_eq!(
        text(&said),
        format!("--after-update unset {}\nended\n", bin.display())
    );

    // The next start is still this version: it says that 9.0.0 did not
    // come, once.
    let mut next = App::new(Settings::default(), &state_dir).expect("app");
    let kind = Kind::AppImage { file };
    next.set_updates(kind.clone(), Source::github(), false);
    // It waits for the window's start: nothing shows before.
    assert_eq!(next.update_tick(Instant::now()), None);
    next.started = true;
    assert_eq!(
        next.update_tick(Instant::now()),
        Some(UiRequest::Message("RVP 9.0.0 was not installed".to_owned()))
    );
    assert_eq!(next.update_tick(Instant::now()), None);
    // As the new version it says so and clears up.
    let updates = state_dir.join("updates");
    assert!(updates.join("RVP-9.0.0-x86_64.AppImage").exists());
    let kept = Kept {
        skip: None,
        pending: Some(Pending {
            to: CURRENT.to_owned(),
            error: None,
        }),
    };
    kept.write(&updates);
    next.set_updates(kind, Source::github(), false);
    assert_eq!(
        next.update_tick(Instant::now()),
        Some(UiRequest::Osd(format!("RVP was updated to {CURRENT}")))
    );
    let start = Instant::now();
    while updates.join("RVP-9.0.0-x86_64.AppImage").exists() {
        assert!(start.elapsed() < Duration::from_secs(10), "not cleared up");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_download_never_installed_is_cleared_up() {
    let dir = scratch("clear");
    let downloads = dir.0.join("updates");
    let image = dir.0.join("RVP.AppImage");
    let unused = dir.0.join(".RVP-9.0.0-x86_64.AppImage.new");
    let package = downloads.join("RVP-9.0.0-x86_64.AppImage");
    for path in [&image, &unused, &package, &downloads.join(KEPT)] {
        write(path, b"x");
    }
    let kind = Kind::AppImage {
        file: image.clone(),
    };
    let lock = std::fs::File::create(downloads.join(LOCK)).expect("lock");
    lock.lock().expect("another RVP's");
    clear_up_now(&kind, Some(&downloads));
    assert!(unused.exists() && package.exists(), "in use");
    // Not only closed: a program another test starts meanwhile holds the
    // file too, from its fork to its exec.
    lock.unlock().expect("unlock");
    clear_up_now(&kind, Some(&downloads));
    assert!(!unused.exists() && !package.exists());
    assert!(image.exists() && downloads.join(KEPT).exists());

    let folder = dir.0.join("RVP");
    write(&folder.join(STAGING).join("new/rvp.exe"), b"x");
    write(&folder.join("rvp.exe"), b"x");
    clear_up_now(
        &Kind::Folder {
            folder: folder.clone(),
        },
        Some(&downloads),
    );
    assert!(!folder.join(STAGING).exists() && folder.join("rvp.exe").exists());
}
