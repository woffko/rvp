//! What the import's window shows of a [`Plan`]: each group's changes with
//! the words of the settings window ([`super::labels`]) or of the menus,
//! and what is left out with the reason. The window translates the texts:
//! `from` names where a text's translations are.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::labels::Label;
use super::parts::{BANDS, LEVELS, SKIN};
use super::{Group, LeftOut, Plan, binding};
use crate::action::{Action, ListAction};

/// Puts a step's length into a menu text (`App::fill_step`).
pub type Fill<'a> = dyn Fn(Action, &str) -> String + 'a;

/// The window's data.
#[must_use]
pub fn view(plan: &Plan, labels: &BTreeMap<String, Label>, fill: &Fill) -> Value {
    let groups: Vec<Value> = Group::ALL
        .into_iter()
        .filter_map(|group| {
            let changes: Vec<Value> = plan
                .changes
                .iter()
                .filter(|change| change.group == group && change.path != BANDS)
                .map(|change| {
                    let old = change.runs.map_or_else(|| change.old.clone(), Value::from);
                    json!({
                        "path": change.path,
                        "name": name(&change.path, labels),
                        "old": value(&change.path, &old, labels, fill),
                        "new": value(&change.path, &change.new, labels, fill),
                    })
                })
                .collect();
            (!changes.is_empty()).then(|| json!({ "group": group.key(), "changes": changes }))
        })
        .collect();
    let left_out: Vec<Value> = plan
        .left_out
        .iter()
        .map(|left| left_view(left, labels))
        .collect();
    json!({ "groups": groups, "left_out": left_out, "same": plan.same })
}

fn left_view(left: &LeftOut, labels: &BTreeMap<String, Label>) -> Value {
    json!({
        "name": if !left.words.is_empty() {
            text("raw", &left.words)
        } else if left.path.contains('.') || labels.contains_key(&left.path) {
            name(&left.path, labels)
        } else {
            text("raw", &left.name)
        },
        "reason": left.reason.key(),
    })
}

/// A text and where its translations are: the settings window's
/// (`settings`), the menus' (`menu`), the import window's own table (`own`:
/// the text is its key there) or nowhere (`raw`).
fn text(from: &str, text: &str) -> Value {
    json!({ "from": from, "text": text })
}

/// What a setting is called.
fn name(path: &str, labels: &BTreeMap<String, Label>) -> Value {
    if let Some((list, name)) = binding(path) {
        return text(if list == "mouse" { "own" } else { "raw" }, name);
    }
    if let "picture.fit" | "picture.aspect" = path {
        return text("menu", "Aspect Ratio");
    }
    if path == "equalizer.preset" {
        return text("settings", "Equalizer");
    }
    if path == SKIN || LEVELS.contains(&path) {
        return text("own", path);
    }
    match labels.get(path) {
        Some(label) => json!({
            "from": "settings",
            "text": label.text,
            "heading": label.heading,
        }),
        None => text("raw", path),
    }
}

/// How a value reads: a choice by its name, a switch and a number as they
/// are (the window writes On and Off), an action by its menu's text.
fn value(path: &str, value: &Value, labels: &BTreeMap<String, Label>, fill: &Fill) -> Value {
    let Some(name) = value.as_str() else {
        return json!({ "from": "value", "value": value });
    };
    if let Some((list, _)) = binding(path) {
        let action = if list == "playlist-keys" {
            ListAction::from_name(name).map(|action| action.label().to_owned())
        } else {
            Action::from_name(name).map(|action| fill(action, action.menu_text().0))
        };
        return action.map_or_else(|| text("raw", name), |action| text("menu", &action));
    }
    if path == SKIN {
        // A file's name says enough.
        return text("raw", crate::view::file_name(name));
    }
    // These two are the menu's own choices (Video > Aspect Ratio).
    let chosen = |action: Action| {
        let kept = match action {
            Action::VideoFit(fit) if path == "picture.fit" => serde_json::to_value(fit),
            Action::SetAspect(aspect) if path == "picture.aspect" => serde_json::to_value(aspect),
            _ => return false,
        };
        kept.is_ok_and(|kept| kept == *value)
    };
    if let Some(action) = Action::all().find(|action| chosen(*action)) {
        return text("menu", action.menu_text().0);
    }
    match labels
        .get(path)
        .and_then(|label| label.choices.get(name))
        .filter(|choice| !choice.is_empty())
    {
        Some(choice) => text("settings", choice),
        None => text("raw", name),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Raw, Stored, labels::labels, plan};
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn the_window_reads_the_settings_words() {
        let labels = labels(include_str!("../../../../shell/qml/Settings.qml"));
        let mut stored = Stored::default();
        for (section, name, raw) in [
            ("Settings", "RepeatPlay2", Raw::Number(1)),
            ("Settings", "RandomPlay", Raw::Number(1)),
            ("Settings", "ScreenFitMode", Raw::Number(2)),
            ("Settings", "PlaybackFailSkip", Raw::Number(77)),
            (
                "MainShortCutList",
                "0",
                Raw::Text("72,2,10014,0".to_owned()),
            ),
            ("MainShortCutList", "1", Raw::Text("what".to_owned())),
        ] {
            stored.insert(section, name, raw);
        }
        let shown = view(
            &plan(&stored, &Settings::default(), true),
            &labels,
            &|_, text| text.to_owned(),
        );
        let groups = shown["groups"].as_array().unwrap();
        let find = |path: &str| {
            groups
                .iter()
                .flat_map(|group| group["changes"].as_array().unwrap())
                .find(|change| change["path"] == path)
                .unwrap_or_else(|| panic!("{path} is not shown"))
        };
        let repeat = find("repeat");
        assert_eq!(repeat["name"]["from"], "settings");
        assert_eq!(repeat["old"], text("settings", "Play the next one"));
        assert_eq!(repeat["new"]["from"], "settings");
        assert_eq!(
            find("playback.shuffle")["new"],
            json!({ "from": "value", "value": true })
        );
        assert_eq!(find("picture.fit")["new"]["from"], "menu");
        let key = find("keys.Ctrl+H");
        assert_eq!(key["name"], text("raw", "Ctrl+H"));
        // Ctrl+H is RVP's own key for another action already.
        assert_eq!(key["old"], text("menu", "Deblock"));
        assert_eq!(key["new"]["from"], "menu");
        assert_eq!(groups.last().unwrap()["group"], "defaults");
        let left = shown["left_out"].as_array().unwrap();
        assert!(left.iter().any(|left| left["name"] == text("raw", "what")));
        assert!(left.iter().any(|left| left["name"]["from"] == "settings"));
        // Every change of the defaults has a name of the window's.
        for change in groups.iter().flat_map(|g| g["changes"].as_array().unwrap()) {
            let path = change["path"].as_str().unwrap();
            assert!(
                binding(path).is_some() || change["name"]["from"] != "raw",
                "{path} has no name"
            );
        }
    }
}
