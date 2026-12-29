//! The shell asks its window for things by number (`request` in
//! `shell/src/player.rs`, `handleRequest` in `shell/qml/Main.qml`).

use std::collections::BTreeSet;
use std::path::Path;

/// The window's requests by their names and numbers, from the shell's
/// constants or `Main.qml`'s properties.
fn requests(text: &str, before: &str, between: &str) -> Vec<(String, u32)> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix(before)?.split_once(between))
        .filter_map(|(name, number)| {
            let name = name.replace('_', "").to_lowercase();
            Some((name, number.trim_end_matches(';').parse().ok()?))
        })
        .collect()
}

/// Each request of the shell's has a number of its own, and the window
/// knows it by the same one: of two with one number the first in
/// `handleRequest` takes both.
#[test]
fn every_request_has_its_own_number() {
    let read = |path: &str| {
        let shell = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shell");
        std::fs::read_to_string(shell.join(path)).expect("read the source")
    };
    let player = read("src/player.rs");
    let start = player.find("mod request {").expect("the requests");
    let end = start + player[start..].find("\n}").expect("the module's end");
    let shell = requests(&player[start..end], "pub const ", ": i32 = ");
    let window = requests(&read("qml/Main.qml"), "readonly property int request", ": ");
    assert!(shell.len() > 40, "{shell:?}");
    let numbers: BTreeSet<u32> = shell.iter().map(|(_, number)| *number).collect();
    assert_eq!(numbers.len(), shell.len(), "{shell:?}");
    let sorted = |list: Vec<(String, u32)>| list.into_iter().collect::<BTreeSet<_>>();
    assert_eq!(sorted(shell), sorted(window));
}
