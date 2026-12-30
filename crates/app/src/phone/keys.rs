//! The paired phones, each with its key: `phones.json` in a folder of the
//! page's own ([`FOLDER`]) in the state folder, for the user alone (on
//! Windows by that folder's rules, [`super::service::System::keep_private`]),
//! never in settings.json (presets copy the settings, Export writes them
//! out) and never in a log.
//!
//! Several RVPs may run on one folder, and a phone removed in one must be
//! refused by the other, which may be the one that serves the page: so the
//! file is read for each request that names a phone, and each change is
//! made onto the file as it is then, under its lock. A file that cannot be
//! read lets no phone in, and nothing is written over it.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// The page's folder in the state folder.
pub const FOLDER: &str = "phone-page";

/// The page's folder in the state folder. A portable RVP carried to another
/// PC, or kept over a new Windows, finds the folder of an account it may
/// not read, and takes one with a number behind its name.
#[must_use]
pub fn folder(state_dir: &Path) -> PathBuf {
    let first = state_dir.join(FOLDER);
    let denied = |folder: &Path| {
        std::fs::read_dir(folder)
            .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied)
    };
    if !denied(&first) {
        return first;
    }
    (2..10)
        .map(|number| state_dir.join(format!("{FOLDER}-{number}")))
        .find(|folder| !denied(folder))
        .unwrap_or(first)
}

/// The phones' file in it.
pub const FILE: &str = "phones.json";

/// A phone's key ends this long after its last use (90 days).
pub const KEY_LIFE: u64 = 90 * 24 * 60 * 60;

/// The last use is written down again only after this (seconds): a phone
/// sends requests all the time.
const USE_STEP: u64 = 60 * 60;

/// The phones kept; one more drops the one used longest ago.
pub const MOST: usize = 16;

/// The longest name kept, in characters.
const NAME: usize = 40;

/// A paired phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phone {
    /// 16 hex digits.
    pub id: String,
    /// What its browser calls itself; the user's to recognise it.
    pub name: String,
    /// 64 hex digits.
    pub(super) key: String,
    /// Seconds since 1970.
    pub paired: u64,
    pub used: u64,
    /// It was paired over HTTPS, and its key serves there alone; one paired
    /// over HTTP serves over HTTP alone. A browser may hold both, and a key
    /// that anyone could have taken over HTTP must not open the encrypted
    /// page.
    #[serde(default)]
    pub https: bool,
}

impl Phone {
    fn expired(&self, now: u64) -> bool {
        // A clock set back must not keep a key alive for good.
        now.abs_diff(self.used) >= KEY_LIFE
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct List {
    phones: Vec<Phone>,
}

/// The phones' file.
#[derive(Debug, Clone)]
pub struct Phones {
    file: PathBuf,
}

/// Seconds since 1970.
#[must_use]
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// A name for the list: one line without control characters, not too long.
#[must_use]
pub fn clean_name(name: &str) -> String {
    let text: String = name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !invisible(*c))
        .collect();
    let words: Vec<&str> = text.split(' ').filter(|word| !word.is_empty()).collect();
    let name: String = words.join(" ").chars().take(NAME).collect();
    if name.is_empty() {
        "?".to_owned()
    } else {
        name
    }
}

/// Characters that turn the text's direction or show nothing: a name must
/// not pass for another.
fn invisible(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

impl Phones {
    #[must_use]
    pub fn new(state_dir: &Path) -> Self {
        Self {
            file: folder(state_dir).join(FILE),
        }
    }

    /// A missing file, or a damaged one, is an empty list.
    fn read(&self) -> io::Result<List> {
        Ok(crate::storage::read_json_patiently(&self.file)?.unwrap_or_default())
    }

    /// The phones that may still come in, the last used first.
    ///
    /// # Errors
    /// Fails when the file cannot be read.
    pub fn list(&self, now: u64) -> io::Result<Vec<Phone>> {
        let mut phones = self.read()?.phones;
        phones.retain(|phone| !phone.expired(now));
        phones.sort_by(|a, b| b.used.cmp(&a.used).then_with(|| a.id.cmp(&b.id)));
        Ok(phones)
    }

    /// The phone with this ID, unless its key has ended.
    ///
    /// # Errors
    /// Fails when the file cannot be read.
    pub fn find(&self, id: &str, now: u64) -> io::Result<Option<Phone>> {
        Ok(self
            .read()?
            .phones
            .into_iter()
            .find(|phone| phone.id == id && !phone.expired(now)))
    }

    /// Changes the list as the file has it now, and drops the keys that
    /// have ended.
    fn change(&self, now: u64, change: impl FnOnce(&mut Vec<Phone>)) -> io::Result<()> {
        let _lock = crate::storage::take_lock(&self.file);
        let mut list = self.read()?;
        list.phones.retain(|phone| !phone.expired(now));
        change(&mut list.phones);
        crate::storage::write_json(&self.file, &list)
    }

    /// Adds a phone.
    ///
    /// # Errors
    /// Fails when the file cannot be read or written.
    pub fn add(&self, phone: Phone, now: u64) -> io::Result<()> {
        self.change(now, |phones| {
            phones.retain(|other| other.id != phone.id);
            while phones.len() >= MOST {
                let oldest = phones
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, phone)| phone.used)
                    .map_or(0, |(at, _)| at);
                phones.remove(oldest);
            }
            phones.push(phone);
        })
    }

    /// Removes a phone: its next request is refused.
    ///
    /// # Errors
    /// Fails when the file cannot be read or written.
    pub fn remove(&self, id: &str, now: u64) -> io::Result<()> {
        self.change(now, |phones| phones.retain(|phone| phone.id != id))
    }

    /// The phone sent a correctly signed request.
    pub(super) fn used(&self, phone: &Phone, now: u64) {
        if now.abs_diff(phone.used) < USE_STEP {
            return;
        }
        // Not written down: the key ends earlier than it had to.
        let _ = self.change(now, |phones| {
            if let Some(known) = phones.iter_mut().find(|known| known.id == phone.id) {
                known.used = now;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(id: &str, used: u64) -> Phone {
        Phone {
            id: id.to_owned(),
            name: id.to_owned(),
            key: "00".repeat(32),
            paired: used,
            used,
            https: false,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rvp-phones-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn phones_come_and_go_in_the_file() {
        let dir = scratch("file");
        let (here, there) = (Phones::new(&dir), Phones::new(&dir));
        let now = 2_000_000_000;
        assert_eq!(here.list(now).unwrap(), []);
        here.add(phone("a", now - 10), now).unwrap();
        there.add(phone("b", now), now).unwrap();
        let ids = |phones: &Phones, now| -> Vec<String> {
            phones
                .list(now)
                .unwrap()
                .into_iter()
                .map(|p| p.id)
                .collect()
        };
        assert_eq!(ids(&here, now), ["b", "a"]);
        // Removed by one RVP, refused by the other.
        there.remove("a", now).unwrap();
        assert!(here.find("a", now).unwrap().is_none());
        assert!(here.find("b", now).unwrap().is_some());
        // A key ends after its last use, also when the clock was set back.
        assert!(here.find("b", now + KEY_LIFE - 1).unwrap().is_some());
        assert!(here.find("b", now + KEY_LIFE).unwrap().is_none());
        assert!(here.find("b", now - KEY_LIFE).unwrap().is_none());
        // Its use moves that on, in steps.
        here.used(&phone("b", now), now + 10);
        assert_eq!(here.find("b", now).unwrap().unwrap().used, now);
        here.used(&phone("b", now), now + USE_STEP);
        assert_eq!(here.find("b", now).unwrap().unwrap().used, now + USE_STEP);
        // A phone removed meanwhile does not come back by its use.
        here.used(&phone("a", 0), now);
        assert!(here.find("a", now).unwrap().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_file_lets_no_phone_in() {
        let dir = scratch("damaged");
        std::fs::create_dir(dir.join(FOLDER)).unwrap();
        let file = dir.join(FOLDER).join(FILE);
        std::fs::write(&file, "{\"phones\": [{\"id\": 1}]").unwrap();
        assert!(Phones::new(&dir).find("1", 0).unwrap().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        let dir = scratch("unreadable");
        let phones = Phones::new(&dir);
        let now = 2_000_000_000;
        phones.add(phone("a", now), now).unwrap();
        // A folder in the file's place fails to be read on both systems.
        let file = dir.join(FOLDER).join(FILE);
        let kept = dir.join("kept");
        std::fs::rename(&file, &kept).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(phones.find("a", now).is_err());
        assert!(phones.remove("b", now).is_err());
        assert!(phones.add(phone("b", now), now).is_err());
        std::fs::remove_dir(&file).unwrap();
        std::fs::rename(&kept, &file).unwrap();
        assert!(phones.find("a", now).unwrap().is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_of_another_account_is_left_alone() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = scratch("account");
        assert_eq!(folder(&dir), dir.join(FOLDER));
        std::fs::create_dir(dir.join(FOLDER)).unwrap();
        assert_eq!(folder(&dir), dir.join(FOLDER));
        let closed = |mode| {
            std::fs::set_permissions(dir.join(FOLDER), std::fs::Permissions::from_mode(mode))
                .unwrap();
        };
        closed(0o000);
        // Root reads it all the same.
        if std::fs::read_dir(dir.join(FOLDER)).is_err() {
            assert_eq!(folder(&dir), dir.join("phone-page-2"));
        }
        closed(0o700);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_list_has_an_end() {
        let dir = scratch("most");
        let phones = Phones::new(&dir);
        let now = 2_000_000_000;
        for at in 0..=MOST as u64 {
            phones
                .add(phone(&format!("{at:02}"), now + at), now)
                .unwrap();
        }
        let list = phones.list(now).unwrap();
        assert_eq!(list.len(), MOST);
        assert!(
            phones.find("00", now).unwrap().is_none(),
            "used longest ago"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_are_one_short_line() {
        assert_eq!(clean_name("  Chrome\n on\tAndroid "), "Chrome on Android");
        assert_eq!(clean_name("a\u{202e}b\u{7}c\u{200b}"), "abc");
        assert_eq!(clean_name("\n"), "?");
        assert_eq!(clean_name(&"я".repeat(99)).chars().count(), NAME);
    }
}
