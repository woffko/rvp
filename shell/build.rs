//! Builds the QML module, the cxx-qt bridges and the C++ video item, and
//! draws RVP's own art (crates/look): the icons and logo images become Qt
//! resources under `qrc:/qt/qml/Rvp/look/`, and on Windows the icon
//! resource is linked into `rvp.exe`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use cxx_qt_build::{CxxQtBuilder, QmlModule};

/// Writes the files built from the art to `OUT_DIR/look` and a `.qrc` file
/// listing the images; returns the `.qrc` path.
fn build_look(out: &Path) -> PathBuf {
    println!("cargo::rerun-if-changed=../crates/look/art");
    let look = out.join("look");
    let mut qrc = String::from("<RCC>\n  <qresource prefix=\"/qt/qml/Rvp\">\n");
    let outputs = rvp_look::outputs::outputs().expect("draw RVP's art");
    for (name, bytes) in outputs {
        // The Unified Remote remote's icons go into packages only.
        if name.starts_with(rvp_look::outputs::REMOTE_DIR) {
            continue;
        }
        let path = look.join(&name);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("create look folder");
        std::fs::write(&path, bytes).expect("write built art");
        let extension = Path::new(&name)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        if extension.as_deref() == Some("png") {
            let _ = writeln!(
                qrc,
                "    <file alias=\"look/{name}\">{}</file>",
                path.display()
            );
        }
        if extension.as_deref() == Some("res")
            && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        {
            // The exe's icon in Explorer and the taskbar (link.exe and
            // lld-link take a .res file as an input).
            println!("cargo::rustc-link-arg-bins={}", path.display());
        }
    }
    qrc.push_str("  </qresource>\n</RCC>\n");
    let qrc_path = out.join("look.qrc");
    std::fs::write(&qrc_path, qrc).expect("write look.qrc");
    qrc_path
}

/// Compiles RVP's translations into `OUT_DIR/i18n/qml_<code>.qm`, one
/// per language, with Qt's lrelease, and lists them beside Main.qml, where
/// the QML engine loads `i18n/qml_<code>.qm` as `Qt.uiLanguage` changes;
/// returns the `.qrc` path. A language is its files `i18n/<part>_<code>.ts`
/// (`qml` from lupdate, `menu` and `packaging` RVP's own lists), written
/// for RVP: no language is named here (M19).
fn build_translations(out: &Path) -> PathBuf {
    println!("cargo::rerun-if-changed=i18n");
    println!("cargo::rerun-if-env-changed=QMAKE");
    let qmake = std::env::var("QMAKE").unwrap_or_else(|_| "qmake".to_owned());
    let bins = std::process::Command::new(&qmake)
        .args(["-query", "QT_HOST_BINS"])
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_default();
    let lrelease = ["lrelease", "lrelease.exe"]
        .iter()
        .map(|name| Path::new(&bins).join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("lrelease"));
    let folder = out.join("i18n");
    std::fs::create_dir_all(&folder).expect("create i18n folder");
    let mut languages: std::collections::BTreeMap<String, Vec<PathBuf>> =
        std::collections::BTreeMap::new();
    for entry in std::fs::read_dir("i18n").expect("read i18n") {
        let path = entry.expect("i18n entry").path();
        if path.extension().is_none_or(|extension| extension != "ts") {
            continue;
        }
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned());
        if let Some((_, code)) = stem.as_deref().and_then(|stem| stem.split_once('_')) {
            languages.entry(code.to_owned()).or_default().push(path);
        }
    }
    let mut qrc = String::from("<RCC>\n  <qresource prefix=\"/qt/qml/Rvp\">\n");
    for (code, mut files) in languages {
        files.sort();
        let qm = folder.join(format!("qml_{code}.qm"));
        let status = std::process::Command::new(&lrelease)
            .arg("-silent")
            .args(&files)
            .arg("-qm")
            .arg(&qm)
            .status()
            .unwrap_or_else(|error| panic!("cannot run {}: {error}", lrelease.display()));
        assert!(status.success(), "lrelease failed for {code}: {status}");
        writeln!(
            qrc,
            "    <file alias=\"qml/i18n/qml_{code}.qm\">{}</file>",
            qm.display()
        )
        .expect("write to a String");
    }
    qrc.push_str("  </qresource>\n</RCC>\n");
    let qrc_path = out.join("i18n.qrc");
    std::fs::write(&qrc_path, qrc).expect("write i18n.qrc");
    qrc_path
}

fn main() {
    // cxx-qt-build 0.10 compiles the QML ahead of time (qmlcachegen) before
    // it writes this build's type information, so an incremental build used
    // the previous build's `plugin.qmltypes`: once a bridge gained a
    // method, the compiled bindings called methods by stale indexes and the
    // window crashed at start. Without the old file every build compiles the
    // QML the same way a clean build does.
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let _ = std::fs::remove_file(out.join("qt-build-utils/qml_modules/Rvp/plugin.qmltypes"));
    let look_qrc = build_look(&out);
    let i18n_qrc = build_translations(&out);
    let module = QmlModule::new("Rvp")
        .qml_file("qml/Main.qml")
        .qml_file("qml/Menus.qml")
        .qml_file("qml/OpenDialog.qml")
        .qml_file("qml/Tip.qml")
        .qml_file("qml/CheckBox.qml")
        .qml_file("qml/RadioButton.qml")
        .qml_file("qml/AlbumName.qml")
        .qml_file("qml/FolderDialog.qml")
        .qml_file("qml/KeysAndMouse.qml")
        .qml_file("qml/Settings.qml")
        .qml_file("qml/UrlDialog.qml")
        .qml_file("qml/About.qml")
        .qml_file("qml/AudioSync.qml")
        .qml_file("qml/SubtitleSync.qml")
        .qml_file("qml/SubtitleBrowser.qml")
        .qml_file("qml/ColorTheme.qml")
        .qml_file("qml/SystemInfo.qml")
        .qml_file("qml/Calibration.qml")
        .qml_file("qml/PotPlayerImport.qml")
        .qml_file("qml/PhoneTexts.qml")
        .qml_file("qml/Update.qml")
        .qml_file("qml/DropMenu.qml")
        .qml_file("qml/Tray.qml")
        .qml_file("qml/ControlPanel.qml")
        .qml_file("qml/PlaybackDialogs.qml")
        .qml_file("qml/VideoDialogs.qml")
        .qml_file("qml/SelfTestM12.qml")
        .qml_file("qml/Slideshow.qml")
        .qml_file("qml/SceneBrowser.qml")
        .qml_file("qml/SelfTestM11.qml")
        .qml_file("qml/SelfTestGpu.qml")
        .qml_file("qml/SelfTestFullscreen.qml")
        .qml_file("qml/SelfTestUpdate.qml")
        .qml_file("qml/SelfTestSmoothing.qml")
        .qml_file("qml/SelfTestM13.qml")
        .qml_file("qml/SelfTestM14.qml")
        .qml_file("qml/SelfTestM15.qml")
        .qml_file("qml/SelfTestM16.qml")
        .qml_file("qml/SelfTestM20.qml")
        .qml_file("qml/SelfTestM21.qml")
        .qml_file("qml/SelfTestM9.qml")
        .qml_file("qml/SkinWindow.qml")
        .qml_file("qml/SelfTestClassic.qml")
        .qml_file("qml/SelfTestVlc.qml")
        .qml_file("qml/SelfTestTour.qml");
    CxxQtBuilder::new_qml_module(module)
        .qt_module("Gui")
        .qt_module("Qml")
        .qt_module("Quick")
        .qt_module("QuickControls2")
        .qt_module("OpenGL")
        .qt_module("Network")
        .files([
            "src/ffi.rs",
            "src/disc_ffi.rs",
            "src/bluray_ffi.rs",
            "src/player_qobject.rs",
            "src/skin_view_qobject.rs",
            "src/thumb_view_qobject.rs",
        ])
        .cpp_file("cpp/shell.h")
        .cpp_file("cpp/shell.cpp")
        .cpp_file("cpp/instance.cpp")
        .cpp_file("cpp/video_window.cpp")
        .cpp_file("cpp/direct3d.cpp")
        .cpp_file("cpp/gpu_power.cpp")
        .cpp_file("cpp/pointer.cpp")
        .cpp_file("cpp/taskbar.cpp")
        .cpp_file("cpp/registry.cpp")
        .cpp_file("cpp/tts.cpp")
        .cpp_file("cpp/xinput.cpp")
        .cpp_file("cpp/disc.h")
        .cpp_file("cpp/disc.cpp")
        .cpp_file("cpp/bluray.h")
        .cpp_file("cpp/bluray.cpp")
        .qrc(&look_qrc)
        .qrc(&i18n_qrc)
        .build();

    // libmpv outside the default library path: `MPV_LIB_DIR` holds mpv.lib
    // (Windows) or libmpv.so (Linux).
    println!("cargo::rerun-if-env-changed=MPV_LIB_DIR");
    if let Ok(dir) = std::env::var("MPV_LIB_DIR") {
        println!("cargo::rustc-link-search=native={dir}");
    }
    // Linux's native video window changes its X11 event mask
    // (cpp/video_window.cpp): libxcb, which Qt's X11 platform loads too.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-lib=xcb");
    }
}
