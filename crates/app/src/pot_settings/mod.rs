//! M20: the import of PotPlayer's settings (D24, issue #4).
//!
//! * [`read`] takes what PotPlayer stored from the registry (Windows), a
//!   `.reg` export or an `.ini` file; [`table`] has one row for each value
//!   whose meaning was seen: PotPlayer's Preferences changed one option at
//!   a time in a test copy, the registry compared before and after
//!   (PotPlayer 260819, `docs/goals/goal-aa-status.md`); `known.tsv` names
//!   the options seen that have no row.
//! * PotPlayer stores a value only while it differs from its own default
//!   and removes it when it is set back, so what is not stored stands for
//!   PotPlayer's default (the row's `default`). RVP's differ in places:
//!   those are offered as a group of their own ([`Group::Defaults`]),
//!   never taken unasked.
//! * [`plan`] compares the rows with the settings in force: what would
//!   change, by group, and what is left out and why. Nothing is moved into
//!   a range: a value outside what its row expects is left out, and so is
//!   one RVP has no counterpart for.
//! * [`App::import_potplayer_settings`] saves the settings in force as a
//!   preset, whose values are filled in at once, and then changes them
//!   (the active preset's, or the default's); [`App::undo_potplayer_import`]
//!   puts the old values back where the import changed them.

mod keys;
pub mod labels;
pub mod parts;
pub mod read;
pub mod table;
pub mod view;

use serde_json::Value;

use crate::app::App;
use crate::input::{Bindings, KeyChord, MouseGesture};
use crate::preferences::Applied;
use crate::presets::Preset;
use crate::settings::Settings;
use crate::video::VideoEffect;
pub use read::{Raw, Stored};

/// The preset an import leaves the settings before it in.
const BEFORE: &str = "Before PotPlayer import";

/// The parts of the import, each with a check box in its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Playback,
    Audio,
    Keys,
    Mouse,
    Window,
    Playlist,
    Subtitles,
    Skins,
    Osd,
    Video,
    /// PotPlayer's own values where RVP's defaults differ.
    Defaults,
}

impl Group {
    pub const ALL: [Group; 11] = [
        Group::Playback,
        Group::Audio,
        Group::Keys,
        Group::Mouse,
        Group::Window,
        Group::Playlist,
        Group::Subtitles,
        Group::Skins,
        Group::Osd,
        Group::Video,
        Group::Defaults,
    ];

    /// Its name for the window.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Group::Playback => "playback",
            Group::Audio => "audio",
            Group::Keys => "keys",
            Group::Mouse => "mouse",
            Group::Window => "window",
            Group::Playlist => "playlist",
            Group::Subtitles => "subtitles",
            Group::Skins => "skins",
            Group::Osd => "osd",
            Group::Video => "video",
            Group::Defaults => "defaults",
        }
    }
}

/// One setting the import would change.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub group: Group,
    /// PotPlayer's name of the value.
    pub name: String,
    /// The setting's place in settings.json (as `preferences::change`
    /// takes it), or a key's or mouse action's (`keys.Ctrl+H`).
    pub path: String,
    /// What the settings have there; `null` where there is nothing (a key
    /// with no binding of the user's).
    pub old: Value,
    /// The action a key or gesture runs now, RVP's own too.
    pub runs: Option<&'static str>,
    pub new: Value,
}

/// Why a stored value is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// PotPlayer's choice has no counterpart in RVP.
    NoCounterpart,
    /// RVP has the option in another form or on another scale.
    OtherForm,
    /// Not a value PotPlayer's Preferences write.
    Unexpected,
    /// A file it names is not on this computer.
    Missing,
}

impl Reason {
    /// Its name for the window.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Reason::NoCounterpart => "no-counterpart",
            Reason::OtherForm => "other-form",
            Reason::Unexpected => "unexpected",
            Reason::Missing => "missing",
        }
    }
}

/// The options of PotPlayer's Preferences the import has no row for, seen
/// on the test VM as the table's were: the value's name, whether RVP has
/// the option in another form (`scale`) or not at all (`none`), the page
/// and PotPlayer's words.
const KNOWN: &str = include_str!("known.tsv");

/// The options of [`KNOWN`]: name, reason and PotPlayer's words.
fn known() -> impl Iterator<Item = (&'static str, Reason, String)> {
    KNOWN.lines().filter_map(|line| {
        let mut parts = line.split('\t');
        let (name, kind, page, label) =
            (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let reason = if kind == "scale" {
            Reason::OtherForm
        } else {
            Reason::NoCounterpart
        };
        Some((name, reason, format!("{page} › {label}")))
    })
}

/// A value that is not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// PotPlayer's name of the value.
    pub name: String,
    /// The setting a row of the table has for it; empty without one.
    pub path: String,
    /// PotPlayer's words for an option without a row.
    pub words: String,
    pub reason: Reason,
}

/// What an import would do.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub changes: Vec<Change>,
    pub left_out: Vec<LeftOut>,
    /// Values taken that RVP has already.
    pub same: usize,
}

/// What an import of `stored` would change in `settings`. `offer_defaults`:
/// also PotPlayer's own values where the user never changed them and RVP
/// has another ([`Group::Defaults`]).
#[must_use]
pub fn plan(stored: &Stored, settings: &Settings, offer_defaults: bool) -> Plan {
    let current = serde_json::to_value(settings).unwrap_or(Value::Null);
    let bindings = settings.bindings().0;
    let mut plan = Plan::default();
    let mut add = |group: Group, name: &str, path: &str, value: Result<Value, Reason>| {
        let old = place(&current, path).cloned().unwrap_or(Value::Null);
        match value {
            Ok(new) if same(&old, &new) || bound(&bindings, path).is_some_and(|now| new == now) => {
                plan.same += usize::from(group != Group::Defaults);
            }
            Ok(new) => plan.changes.push(Change {
                group,
                name: name.to_owned(),
                path: path.to_owned(),
                old,
                runs: bound(&bindings, path),
                new,
            }),
            // A default RVP has no counterpart for says nothing.
            Err(_) if group == Group::Defaults => {}
            Err(reason) => plan.left_out.push(LeftOut {
                name: name.to_owned(),
                path: path.to_owned(),
                words: String::new(),
                reason,
            }),
        }
    };
    for part in parts::parts(stored) {
        add(part.group, &part.name, &part.path, part.value);
    }
    for row in table::rows() {
        let raw = stored.setting(row.name);
        let switched = table::switch_of(row.name)
            .and_then(|switch| stored.setting(switch)?.number())
            .is_some_and(|on| on != 0);
        let group = if raw.is_some() || switched {
            row.group
        } else {
            Group::Defaults
        };
        if group == Group::Defaults && !offer_defaults {
            continue;
        }
        let value = row.convert(raw.unwrap_or(&row.default));
        add(group, row.name, row.path, value);
    }
    plan.changes.sort_by_key(|change| change.group);
    for (name, reason, words) in known() {
        if stored.setting(name).is_some() {
            plan.left_out.push(LeftOut {
                name: name.to_owned(),
                path: String::new(),
                words,
                reason,
            });
        }
    }
    plan
}

/// The effect `effects.levels` stands for: `effects` is a list of those
/// that are on.
fn effect(path: &str) -> Option<VideoEffect> {
    let name = path.strip_prefix("effects.")?;
    serde_json::from_value(Value::from(name)).ok()
}

/// The settings whose fields are the user's own bindings.
const BINDINGS: [&str; 3] = ["keys", "playlist-keys", "mouse"];

/// The binding list and the key or gesture of `keys.Ctrl+H` (a key's name
/// may hold a point itself: `Num.`).
fn binding(path: &str) -> Option<(&str, &str)> {
    path.split_once('.')
        .filter(|(list, _)| BINDINGS.contains(list))
}

/// What a key or gesture does in RVP now, by its name in the settings;
/// `None` for other paths, and `Some("")` for one that does nothing.
fn bound(bindings: &Bindings, path: &str) -> Option<&'static str> {
    let (list, name) = binding(path)?;
    let action = match list {
        "keys" => KeyChord::parse(name).and_then(|key| Some(bindings.keys.get(&key)?.name())),
        "mouse" => {
            MouseGesture::from_name(name).and_then(|of| Some(bindings.mouse.get(&of)?.name()))
        }
        _ => KeyChord::parse(name).and_then(|key| Some(bindings.list_keys.get(&key)?.name())),
    };
    Some(action.unwrap_or_default())
}

/// `settings` with one value of a plan (`null` takes a binding away).
fn write(settings: &Settings, path: &str, value: &Value) -> Result<Settings, String> {
    if let Some(effect) = effect(path) {
        let mut next = settings.clone();
        if value == &Value::Bool(true) {
            next.effects.insert(effect);
        } else {
            next.effects.remove(&effect);
        }
        return Ok(next);
    }
    let Some((list, name)) = binding(path) else {
        let (next, notes) = crate::preferences::change(settings, path, value.clone())?;
        // The rows' ranges are within the settings': a repair here would
        // be a value the user never saw in the window.
        debug_assert!(notes.is_empty(), "{path}: {notes:?}");
        return Ok(next);
    };
    let mut next = settings.clone();
    let bindings = match list {
        "keys" => &mut next.keys,
        "mouse" => &mut next.mouse,
        _ => &mut next.playlist_keys,
    };
    match value.as_str() {
        Some(action) => bindings.insert(name.to_owned(), action.to_owned()),
        None => bindings.remove(name),
    };
    Ok(next)
}

/// The value at a setting's place (`a.b.0`).
fn place<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    const SWITCH: [Value; 2] = [Value::Bool(false), Value::Bool(true)];
    if effect(path).is_some() {
        let name = path.strip_prefix("effects.")?;
        let on = root.get("effects")?.as_array()?.iter().any(|e| e == name);
        return Some(&(&SWITCH as &'static [Value; 2])[usize::from(on)]);
    }
    if let Some((list, name)) = binding(path) {
        return root.get(list)?.get(name);
    }
    path.split('.').try_fold(root, |value, part| match value {
        Value::Array(items) => items.get(part.parse::<usize>().ok()?),
        value => value.get(part),
    })
}

/// Equal values, numbers to a ten-thousandth (5 and 5.0 are one).
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() < 1e-4,
        _ => a == b,
    }
}

/// `settings` with the changes of the chosen `groups`.
///
/// # Errors
/// The setting and the reason when one does not take its value; nothing is
/// changed then.
pub fn apply(settings: &Settings, plan: &Plan, groups: &[Group]) -> Result<Settings, String> {
    let mut changed = settings.clone();
    for change in &plan.changes {
        if groups.contains(&change.group) {
            changed = write(&changed, &change.path, &change.new)?;
        }
    }
    Ok(changed)
}

/// The import the window shows, and what Undo Import puts back.
#[derive(Debug, Default)]
pub struct Import {
    stored: Stored,
    undo: Vec<Change>,
}

impl App {
    /// Takes `stored` for the import window; what it would change.
    #[must_use]
    pub fn open_potplayer_import(&mut self, mut stored: Stored) -> Plan {
        stored.skins = self.skin_list().into_iter().flatten().collect();
        self.pot_import.stored = stored;
        self.potplayer_import_plan()
    }

    /// What the import would change now.
    #[must_use]
    pub fn potplayer_import_plan(&self) -> Plan {
        plan(&self.pot_import.stored, &self.settings, true)
    }

    /// Imports the chosen groups into the settings in force (the active
    /// preset's, or the default's). The settings before it stay as a
    /// preset, whose name is returned.
    ///
    /// # Errors
    /// The reason when a value is not taken; nothing is changed then.
    pub fn import_potplayer_settings(
        &mut self,
        engine: &rvp_engine::Engine,
        groups: &[Group],
    ) -> Result<(Applied, String), String> {
        let plan = self.potplayer_import_plan();
        let mut settings = apply(&self.settings, &plan, groups)?;
        let undo: Vec<Change> = plan
            .changes
            .into_iter()
            .filter(|change| groups.contains(&change.group))
            .collect();
        if undo.is_empty() {
            return Err("Nothing to import".to_owned());
        }
        let list = &mut settings.presets.list;
        // One more name than there are presets: one of them is free.
        let name = (1..=list.len() + 1)
            .map(|number| match number {
                1 => BEFORE.to_owned(),
                number => format!("{BEFORE} ({number})"),
            })
            .find(|name| !list.iter().any(|preset| preset.name == *name))
            .unwrap_or_default();
        list.push(Preset {
            name: name.clone(),
            values: crate::presets::values(&self.settings),
            ..Preset::default()
        });
        let applied = self.apply_settings(engine, settings);
        self.pot_import.undo = undo;
        Ok((applied, name))
    }

    /// Whether [`Self::undo_potplayer_import`] has something to put back.
    #[must_use]
    pub fn potplayer_import_done(&self) -> bool {
        !self.pot_import.undo.is_empty()
    }

    /// Puts back what the last import changed; a setting changed since then
    /// keeps its new value.
    ///
    /// # Errors
    /// The reason when an old value is not taken any more.
    pub fn undo_potplayer_import(
        &mut self,
        engine: &rvp_engine::Engine,
    ) -> Result<Applied, String> {
        let mut settings = self.settings.clone();
        for change in &self.pot_import.undo {
            let current = serde_json::to_value(&settings).unwrap_or(Value::Null);
            if place(&current, &change.path).is_some_and(|now| same(now, &change.new)) {
                settings = write(&settings, &change.path, &change.old)?;
            }
        }
        self.pot_import.undo.clear();
        Ok(self.apply_settings(engine, settings))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn stored(values: &[(&str, Raw)]) -> Stored {
        let mut stored = Stored::default();
        for (name, value) in values {
            stored.insert("Settings", name, value.clone());
        }
        stored
    }

    /// The path and the new value of each change.
    fn changes(plan: &Plan) -> Vec<(&str, Value)> {
        plan.changes
            .iter()
            .map(|change| (change.path.as_str(), change.new.clone()))
            .collect()
    }

    #[test]
    fn nothing_stored_changes_nothing_but_by_the_defaults() {
        let settings = Settings::default();
        let empty = Stored::default();
        assert_eq!(plan(&empty, &settings, false), Plan::default());
        let offered = plan(&empty, &settings, true);
        assert!(!offered.changes.is_empty() && offered.left_out.is_empty());
        assert!(offered.changes.iter().all(|c| c.group == Group::Defaults));
        assert_eq!(offered.same, 0);
    }

    #[test]
    fn stored_values_change_their_settings_and_only_the_chosen_groups() {
        let settings = Settings::default();
        let stored = stored(&[
            ("PlayMoveTime0", Raw::Number(10)),
            ("PlayMoveTime1", Raw::Number(30)),
            ("AudioVolumeUnit", Raw::Number(2)),
            ("PlayScreenSize", Raw::Number(3)),
            ("PlayPriority2", Raw::Number(5)),
            ("PlayMoveTime2", Raw::Number(-4)),
            ("SomethingElse", Raw::Number(1)),
        ]);
        let found = plan(&stored, &settings, false);
        assert_eq!(
            changes(&found),
            [
                ("seek-seconds.0", json!(10.0)),
                ("volume-step", json!(2.0)),
                ("window.open-scale", json!(1.5)),
            ]
        );
        // The second seek step is RVP's already, and so is the window's
        // choice of the video's size.
        assert_eq!(found.same, 2);
        let reasons: Vec<_> = found
            .left_out
            .iter()
            .map(|l| (&*l.name, l.reason))
            .collect();
        assert_eq!(
            reasons,
            [
                ("PlayMoveTime2", Reason::Unexpected),
                ("PlayPriority2", Reason::NoCounterpart)
            ]
        );
        let changed = apply(&settings, &found, &[Group::Playback]).unwrap();
        assert!((changed.seek_seconds[0] - 10.0).abs() < 1e-9);
        assert!((changed.volume_step - settings.volume_step).abs() < 1e-9);
        let mut back = changed.clone();
        back.seek_seconds = settings.seek_seconds;
        assert_eq!(back, settings);
    }

    #[test]
    fn a_subtitle_style_gives_the_fields_that_differ() {
        let style = "5;5;5;5;3;1;2.000000;2.000000;3.000000;3.000000;0x00ffff;0x000000;\
            0x000000;0x000000;0x40;0x00;0x00;0x90;1;Arial;27.000000;100.000000;100.000000;0.000000;\
            400;1;0;0;0;0.000000;0.000000;0.000000;0.000000;1;0;1;50;90;0.000000;0;0";
        let found = plan(
            &stored(&[("CaptionStyle", Raw::Text(style.to_owned()))]),
            &Settings::default(),
            false,
        );
        assert_eq!(
            changes(&found),
            [
                ("subtitle-font", json!("Arial")),
                ("subtitle-scale", json!(1.5)),
                ("subtitles.italic", json!(true)),
                ("subtitles.color", json!("#BFFFFF00")),
                ("subtitles.align", json!("right")),
                ("subtitles.border-style", json!("opaque-box")),
                ("subtitles.text-inside", json!(true)),
                ("subtitles.position", json!(95.0)),
            ]
        );
        assert!(found.left_out.is_empty() && found.same == 1);
        apply(&Settings::default(), &found, &Group::ALL).unwrap();
        // A text that is no style, and one with values out of place.
        for text in ["", "1;2", &"x;".repeat(41), &"9".repeat(300)] {
            let raw = Raw::Text(text.to_owned());
            let found = plan(
                &stored(&[("CaptionStyle", raw)]),
                &Settings::default(),
                false,
            );
            assert!(
                found
                    .left_out
                    .iter()
                    .all(|l| l.reason == Reason::Unexpected)
            );
            assert!(!found.left_out.is_empty(), "{text}");
            apply(&Settings::default(), &found, &Group::ALL).unwrap();
        }
    }

    #[test]
    fn the_skin_is_taken_when_this_computer_has_it() {
        let text = |name: &str| Raw::Text(name.to_owned());
        let mut stored = stored(&[
            ("LastSkinName", text("some_EN.dsf")),
            ("SkinPopupMenuScale", Raw::Number(2)),
            ("SkinPopupMenuScaleVal", Raw::Number(1)),
            ("MessageNowTime", text("%#H:%M:%S")),
        ]);
        let settings = Settings::default();
        let missing = plan(&stored, &settings, false);
        assert_eq!(missing.left_out[0].reason, Reason::Missing);
        let folder = std::env::temp_dir().join(format!("rvp-pot-skin-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let skin = folder.join("Some_en.dsf");
        std::fs::write(&skin, "").unwrap();
        stored.skins = vec!["other.dsf".into(), skin.clone()];
        let found = plan(&stored, &settings, false);
        assert!(found.left_out.is_empty());
        let changed = apply(&settings, &found, &Group::ALL).unwrap();
        assert_eq!(changed.skin, Some(skin));
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(changed.skins.menu_size, 150);
        assert_eq!(changed.osd.misc.clock, "seconds");
    }

    #[test]
    fn a_switch_brings_the_values_that_belong_to_it() {
        let settings = Settings::default();
        let found = plan(
            &stored(&[
                ("LevelControl", Raw::Number(1)),
                ("LevelInMax", Raw::Number(200)),
                ("FlipVertVideo", Raw::Number(1)),
                ("VideoExtendMode", Raw::Number(135)),
                ("VideoExtUserX", Raw::Number(21)),
                ("VideoLumOffset", Raw::Number(-64)),
                ("VideoSaturaction", Raw::Number(96)),
            ]),
            &settings,
            false,
        );
        assert!(found.left_out.is_empty(), "{:?}", found.left_out);
        let changed = apply(&settings, &found, &Group::ALL).unwrap();
        assert!(changed.effects.contains(&VideoEffect::Levels));
        assert!(changed.effects.contains(&VideoEffect::FlipVertical));
        let levels = &changed.video_effects.levels;
        assert_eq!((levels.input, levels.output), ([16.0, 200.0], [0.0, 255.0]));
        assert!(levels.full_range);
        assert_eq!(changed.picture.extend_ratio, "21:3");
        assert_eq!(
            (changed.color.brightness, changed.color.saturation),
            (-25, 50)
        );
        // Without the switch PotPlayer's own values are only its defaults.
        let alone = plan(
            &stored(&[("LevelGamma", Raw::Number(150))]),
            &settings,
            false,
        );
        assert_eq!(
            changes(&alone),
            [("video-effects.levels.gamma", json!(1.5))]
        );
        let turned = plan(
            &stored(&[("LevelInMin", Raw::Number(240))]),
            &settings,
            false,
        );
        assert_eq!(turned.left_out[0].reason, Reason::Unexpected);
    }

    #[test]
    fn an_equalizer_preset_is_known_by_its_sliders() {
        let bytes = |positions: [f32; 10]| {
            Raw::Binary(positions.iter().flat_map(|p| p.to_le_bytes()).collect())
        };
        let club = [0.0, 0.0, 10.0, 20.0, 20.0, 20.0, 10.0, 0.0, 0.0, 0.0];
        let settings = Settings::default();
        let found = plan(&stored(&[("EqulizerValue", bytes(club))]), &settings, false);
        let changed = apply(&settings, &found, &[Group::Audio]).unwrap();
        assert_eq!(changed.equalizer.preset, "Club");
        assert!((changed.equalizer.bands[3] - 2.3).abs() < 1e-9);
        let own = [100.0, 0.0, 10.0, 20.0, 20.0, 20.0, 10.0, 0.0, 0.0, 0.0];
        let left = plan(&stored(&[("EqulizerValue", bytes(own))]), &settings, false);
        assert!(left.changes.is_empty());
        assert_eq!(left.left_out[0].reason, Reason::NoCounterpart);
    }

    #[test]
    fn the_window_fits_a_video_or_keeps_its_size() {
        for (choice, expected) in [
            (0, vec![("fit-window-to-video", json!(false))]),
            (1, vec![("window.open-scale", json!(0.5))]),
            (8, vec![("window.open-size", json!("custom"))]),
        ] {
            let stored = stored(&[("PlayScreenSize", Raw::Number(choice))]);
            assert_eq!(
                changes(&plan(&stored, &Settings::default(), false)),
                expected
            );
        }
        let stored = stored(&[("VisVideoRes", Raw::Number(13))]);
        assert_eq!(
            changes(&plan(&stored, &Settings::default(), false)),
            [
                ("visual.size.0", json!(1024)),
                ("visual.size.1", json!(768))
            ]
        );
    }

    #[test]
    fn keys_of_the_user_become_rvps() {
        let mut stored = Stored::default();
        for (section, name, text) in [
            ("MainShortCutList", "0", "72,2,10014,0"),
            ("MainShortCutList", "1", "72,2,10369,0"),
            ("MainShortCutList", "10", "110,5,10014,1"),
            ("MainShortCutList", "2", "32,0,10014,0"),
            ("MainShortCutList", "3", "74,0,1,0"),
            ("MainShortCutList", "4", "74,9,10014,0"),
            ("MainShortCutList", "5", "what"),
            ("MainShortCutList", "6", ""),
            ("PlayShortCutList", "0", "81,0,10199,0"),
        ] {
            stored.insert(section, name, Raw::Text(text.to_owned()));
        }
        let settings = Settings::default();
        let found = plan(&stored, &settings, false);
        assert_eq!(
            changes(&found),
            [
                ("keys.Ctrl+H", json!("play-pause")),
                ("keys.Alt+Shift+Num.", json!("play-pause")),
                ("playlist-keys.Q", json!("play")),
            ]
        );
        // The space bar plays and pauses already.
        assert_eq!(found.same, 1);
        let reasons: Vec<_> = found
            .left_out
            .iter()
            .map(|l| (&*l.name, l.reason))
            .collect();
        assert_eq!(
            reasons,
            [
                ("J", Reason::NoCounterpart),
                ("74,9,10014,0", Reason::Unexpected),
                ("what", Reason::Unexpected),
            ]
        );
        let changed = apply(&settings, &found, &[Group::Keys]).unwrap();
        assert_eq!(changed.keys["Alt+Shift+Num."], "play-pause");
        assert!(changed.bindings().1.is_empty());
        let back = found.changes.iter().fold(changed, |settings, change| {
            write(&settings, &change.path, &change.old).unwrap()
        });
        assert_eq!(back, settings);
    }

    #[test]
    fn options_without_a_row_are_told_in_potplayers_words() {
        let names: Vec<_> = known().map(|(name, ..)| name).collect();
        assert_eq!(names.len(), KNOWN.lines().count());
        assert!(names.is_sorted_by(|a, b| a < b), "in order, each once");
        for row in table::rows() {
            assert!(!names.contains(&row.name), "{} has a row", row.name);
        }
        let found = plan(
            &stored(&[
                ("Sharpen", Raw::Number(1)),
                ("AvisynthUse", Raw::Number(1)),
                ("LastWindowPos", Raw::Number(5)),
            ]),
            &Settings::default(),
            false,
        );
        assert!(found.changes.is_empty());
        let told: Vec<_> = found
            .left_out
            .iter()
            .map(|left| (left.words.as_str(), left.reason))
            .collect();
        assert_eq!(
            told,
            [
                (
                    "Video > AviSynth › Enable AviSynth processing",
                    Reason::NoCounterpart
                ),
                ("Video > Effects › Sharpen", Reason::OtherForm),
            ]
        );
    }

    #[test]
    fn values_that_belong_together_make_one_setting() {
        let plan_of = |values: &[(&str, Raw)]| {
            let found = plan(&stored(values), &Settings::default(), false);
            apply(&Settings::default(), &found, &Group::ALL).unwrap();
            found
        };
        let volumes: Vec<u8> = [100_i32, 200, 0, 100, 100, 100, 100, 50]
            .iter()
            .flat_map(|percent| percent.to_le_bytes())
            .collect();
        let found = plan_of(&[
            ("AudioVolumeValue", Raw::Binary(volumes)),
            ("AudioVolumeStart", Raw::Number(1)),
            ("sAudioVolumeStartValue", Raw::Number(40)),
            ("LoadExactSameCaption", Raw::Number(0)),
            ("ForceCaptionLoad", Raw::Number(1)),
        ]);
        assert_eq!(
            changes(&found),
            [
                ("audio.startup-volume", json!(40)),
                ("audio.channel-volumes.right", json!(6.0206)),
                ("audio.channel-volumes.lfe", json!(-6.0206)),
                ("subtitle-auto", json!("all")),
            ]
        );
        assert_eq!(found.left_out[0].reason, Reason::NoCounterpart);
        let found = plan_of(&[("AudioVolumeValue", Raw::Number(3))]);
        assert_eq!(found.left_out[0].reason, Reason::Unexpected);
    }
}
