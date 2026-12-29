//! M20's part of `Player`: the import of PotPlayer's settings
//! (`rvp_app::pot_settings`) for its window (`PotPlayerImport.qml`).

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::OnceLock;

use cxx_qt_lib::QString;
use rvp_app::App;
use rvp_app::pot_settings::labels::{Label, labels};
use rvp_app::pot_settings::read::{FILE_BYTES, KEYS};
use rvp_app::pot_settings::view::view;
use rvp_app::pot_settings::{Group, Plan, Stored};
use serde_json::json;

use super::settings_result;
use crate::player_qobject::qobject;

/// The settings window's own names of the settings.
fn names() -> &'static std::collections::BTreeMap<String, Label> {
    static NAMES: OnceLock<std::collections::BTreeMap<String, Label>> = OnceLock::new();
    NAMES.get_or_init(|| labels(include_str!("../../qml/Settings.qml")))
}

/// PotPlayer's settings file, at most [`FILE_BYTES`] of it.
fn read_file(path: &Path) -> Result<Stored, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    // One byte more than allowed tells a file that is too large.
    file.take(FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Stored::from_file(&bytes)
}

fn shown(app: Option<&App>, plan: &Plan, error: &str) -> QString {
    let mut value = view(plan, names(), &|action, text| {
        app.map_or_else(|| text.to_owned(), |app| app.fill_step(action, text))
    });
    value["undo"] = json!(app.is_some_and(App::potplayer_import_done));
    value["error"] = json!(error);
    QString::from(&value.to_string())
}

/// The `.ini` file this computer's PotPlayer keeps its settings in instead
/// of the registry.
fn own_file() -> Option<PathBuf> {
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    Stored::ini_files(crate::ffi::bridge::rvp_registry_values, roaming.as_deref())
        .into_iter()
        .find(|file| file.is_file())
}

impl qobject::Player {
    /// Whether this computer has PotPlayer's settings.
    // The bridge calls it on the player.
    #[allow(clippy::unused_self)]
    pub(crate) fn potplayer_found(&self) -> bool {
        own_file().is_some()
            || KEYS
                .iter()
                .any(|key| crate::ffi::bridge::rvp_registry_has_key(&format!("{key}\\Settings")))
    }

    /// Whether to offer the import: at RVP's first start, once a PotPlayer
    /// is there.
    pub(crate) fn potplayer_offered(&self) -> bool {
        self.core().is_some_and(|core| core.app.is_first_start()) && self.potplayer_found()
    }

    pub(crate) fn open_potplayer_import(mut self: Pin<&mut Self>, file: &QString) -> QString {
        let Some(core) = self.as_mut().core_mut() else {
            return shown(None, &Plan::default(), "not started");
        };
        let file = file.to_string();
        let stored = if !file.is_empty() {
            read_file(Path::new(&file))
        } else if let Some(own) = own_file() {
            read_file(&own)
        } else {
            Ok(Stored::from_registry(
                crate::ffi::bridge::rvp_registry_values,
            ))
        };
        match stored {
            Ok(stored) => {
                let plan = core.app.open_potplayer_import(stored);
                shown(Some(&core.app), &plan, "")
            }
            Err(error) => shown(Some(&core.app), &Plan::default(), &error),
        }
    }

    pub(crate) fn potplayer_import_view(&self) -> QString {
        let Some(core) = self.core() else {
            return shown(None, &Plan::default(), "not started");
        };
        shown(Some(&core.app), &core.app.potplayer_import_plan(), "")
    }

    pub(crate) fn import_potplayer(mut self: Pin<&mut Self>, groups: &QString) -> QString {
        let Some(core) = self.as_mut().core_mut() else {
            return settings_result(&[], false, Some("not started"));
        };
        let names: Vec<String> = match serde_json::from_str(&groups.to_string()) {
            Ok(names) => names,
            Err(error) => return settings_result(&[], false, Some(&error.to_string())),
        };
        let groups: Vec<Group> = Group::ALL
            .into_iter()
            .filter(|group| names.iter().any(|name| name == group.key()))
            .collect();
        match core.app.import_potplayer_settings(core.engine, &groups) {
            Ok((applied, _)) => {
                self.as_mut().settings_applied();
                settings_result(&applied.notes, applied.restart, None)
            }
            Err(error) => settings_result(&[], false, Some(&error)),
        }
    }

    pub(crate) fn undo_potplayer_import(mut self: Pin<&mut Self>) -> QString {
        let Some(core) = self.as_mut().core_mut() else {
            return settings_result(&[], false, Some("not started"));
        };
        match core.app.undo_potplayer_import(core.engine) {
            Ok(applied) => {
                self.as_mut().settings_applied();
                settings_result(&applied.notes, applied.restart, None)
            }
            Err(error) => settings_result(&[], false, Some(&error)),
        }
    }
}
