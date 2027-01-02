# Which PotPlayer features work in RVP?

Find an item in the linked table. The entry gives the corresponding
RVP action or setting, or explains why it is missing.

| Question | Report |
|---|---|
| Which menu commands work? | [Menus](menus.md) |
| What happened to my preference? | [Preferences](preferences.md) |
| Can I keep using a switch in a shortcut? | [Command line](command-line.md) |
| What changes on a Linux desktop? | [Linux](linux.md) |
| Which parts of the built-in skin work? | [RVP Default](rvp-default.md) |
| What can a BlackSpace skin do? | [BlackSpace](blackspace.md) |
| Which actions work in a VLC skin? | [VLC](vlc.md) |

The seven tables are generated. Check them with
`cargo test -p rvp-app --test coverage`. Changes belong in the
implementation or the report generator in `crates/app/src/coverage.rs`.
