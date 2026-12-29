//! What the settings window calls each setting, read from its source
//! (`shell/qml/Settings.qml`), so that the import's window names a setting
//! with the same words and the same translations: `qsTranslate("Settings",
//! text)` finds them.
//!
//! An option there is one QML object with a `path`, a `label` or `text`,
//! and for a choice its `values` and their `texts`:
//! `Choice { label: qsTr("Repeat"); path: "repeat"; texts: ({ "off":
//! qsTr("Off") }) }`.

use std::collections::BTreeMap;

/// One setting's words, in English.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Label {
    /// The heading above it.
    pub heading: String,
    pub text: String,
    /// A choice's values and what they are called.
    pub choices: BTreeMap<String, String>,
}

/// The labels of every option in the source, by its path.
#[must_use]
pub fn labels(source: &str) -> BTreeMap<String, Label> {
    /// A setting, and one of the effects that `effects` lists.
    const KEYS: [(&str, &str); 2] = [("path: \"", ""), ("Effect { effect: \"", "effects.")];
    const HEADING: &str = "Heading { text: qsTr(\"";
    let mut labels = BTreeMap::new();
    let found = KEYS.iter().flat_map(|(key, before)| {
        source
            .match_indices(key)
            .map(move |(at, key)| (at + key.len() - 1, before))
    });
    for (at, before) in found {
        let Some((path, _)) = quoted(&source[at..]) else {
            continue;
        };
        let object = object_around(source, at);
        let mut label = Label {
            heading: source[..at]
                .rfind(HEADING)
                .and_then(|at| quoted(&source[at + HEADING.len() - 1..]))
                .map(|(text, _)| text)
                .unwrap_or_default(),
            ..Label::default()
        };
        for key in ["label: ", "text: "] {
            if label.text.is_empty()
                && let Some(text) = object.find(&format!("{key}qsTr(\""))
            {
                label.text = quoted(&object[text + key.len() + "qsTr(".len()..])
                    .map(|(text, _)| text)
                    .unwrap_or_default();
            }
        }
        if let Some(texts) = object.find("texts: ({") {
            choices(&object[texts..], &mut label.choices);
        }
        labels.entry(format!("{before}{path}")).or_insert(label);
    }
    labels
}

/// The pairs of `"value": qsTr("text")` up to the `})` that ends them.
fn choices(texts: &str, into: &mut BTreeMap<String, String>) {
    let mut rest = &texts[..texts.find("})").unwrap_or(texts.len())];
    while let Some(at) = rest.find('"') {
        let Some((value, after)) = quoted(&rest[at..]) else {
            return;
        };
        rest = &rest[at + after..];
        let Some(call) = rest.strip_prefix(": qsTr(") else {
            continue;
        };
        let Some((text, after)) = quoted(call) else {
            return;
        };
        into.insert(value, text);
        rest = &call[after..];
    }
}

/// The text in quotation marks `source` starts with, and where it ends.
fn quoted(source: &str) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut chars = source.char_indices();
    if chars.next()?.1 != '"' {
        return None;
    }
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some((text, at + 1)),
            '\\' => text.push(chars.next()?.1),
            '\n' => return None,
            c => text.push(c),
        }
    }
    None
}

/// The inside of the braces around `at`.
fn object_around(source: &str, at: usize) -> &str {
    let mut depth = 0;
    let start = source[..at]
        .bytes()
        .rposition(|c| {
            depth += i32::from(c == b'}') - i32::from(c == b'{');
            depth < 0
        })
        .map_or(0, |start| start + 1);
    depth = 0;
    let end = source[at..]
        .bytes()
        .position(|c| {
            depth += i32::from(c == b'{') - i32::from(c == b'}');
            depth < 0
        })
        .map_or(source.len(), |end| at + end);
    &source[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: &str = include_str!("../../../../shell/qml/Settings.qml");

    #[test]
    fn the_settings_window_names_what_the_import_changes() {
        let labels = labels(WINDOW);
        let repeat = &labels["repeat"];
        assert_eq!(repeat.choices["off"], "Play the next one");
        assert!(!repeat.text.is_empty() && !repeat.heading.is_empty());
        let nameless: Vec<&str> = crate::pot_settings::table::rows()
            .iter()
            .map(|row| row.path)
            .chain(crate::pot_settings::parts::PATHS.iter().copied())
            // The import's window names these itself.
            .filter(|path| {
                !["picture.fit", "picture.aspect", "equalizer.preset", "equalizer.bands"]
                    .contains(path)
                    && !path.starts_with("mouse.")
            })
            .filter(|path| labels.get(*path).is_none_or(|label| label.text.is_empty()))
            .collect();
        assert!(nameless.is_empty(), "no name for {nameless:?}");
    }

    #[test]
    fn odd_sources_do_no_harm() {
        for source in [
            "",
            "path: \"",
            "path: \"a",
            "}{ path: \"a\"",
            "path: \"a\" }",
            "{ texts: ({ \"a\": qsTr(\"b path: \"c\"",
            "Choice { path: \"a\"; label: qsTr(\"q\\\"r\"); texts: ({ \"x\": qsTr(\"y\"), \"z\": 1 }) }",
        ] {
            let _ = labels(source);
        }
    }
}
