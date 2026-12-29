//! Reads what PotPlayer stored: a `.reg` export, an `.ini` file or the
//! registry's values handed over by the shell.
//!
//! * PotPlayer keeps its options under `HKCU\Software\DAUM\PotPlayerMini64`
//!   (32-bit: `PotPlayerMini`), or, with "Store settings into .ini file",
//!   in a file with the same names, each key a section.
//! * A `.reg` file is REGEDIT4 (one byte a character) or version 5
//!   (UTF-16): `"Name"=dword:0000000a`, `"Name"="text"` with `\\` and
//!   `\"`, `"Name"=hex:9a,99,\` going on in the next line.
//! * An `.ini` file has numbers as signed decimals and no types, so a
//!   value is asked for as what its row expects ([`Raw::number`]...).
//!
//! The file is untrusted: its size, its values and their lengths are
//! limited, and only [`SECTIONS`] are kept. The history of files and
//! addresses is never read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The largest file read. An export of a heavily used PotPlayer (1,400
/// history entries) is under 1 MB.
pub const FILE_BYTES: usize = 8 << 20;
/// The most values kept of a section (PotPlayer's key list has about 300).
const VALUES: usize = 4_096;
/// The longest text or binary value kept.
const VALUE_BYTES: usize = 16 << 10;

/// The sections the import reads.
pub const SECTIONS: [&str; 3] = ["Settings", "MainShortCutList", "PlayShortCutList"];

/// PotPlayer's keys in the registry, 64-bit first, below
/// `HKEY_CURRENT_USER`.
pub const KEYS: [&str; 2] = [
    r"Software\DAUM\PotPlayerMini64",
    r"Software\DAUM\PotPlayerMini",
];

/// Where PotPlayer's installer names the program's folder, and the name of
/// its settings.
const PROGRAMS: [(&str, &str); 2] = [
    (r"Software\DAUM\PotPlayer64", "PotPlayerMini64"),
    (r"Software\DAUM\PotPlayer", "PotPlayerMini"),
];

/// One stored value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Raw {
    Number(i64),
    Text(String),
    Binary(Vec<u8>),
}

impl Raw {
    /// The value as a whole number.
    #[must_use]
    pub fn number(&self) -> Option<i64> {
        match self {
            Raw::Number(number) => Some(*number),
            Raw::Text(text) => text.trim().parse().ok(),
            Raw::Binary(_) => None,
        }
    }

    /// The value as text.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Raw::Text(text) => Some(text),
            Raw::Number(_) | Raw::Binary(_) => None,
        }
    }

    /// The value as 32-bit whole numbers (`AudioVolumeValue`), stored as
    /// [`Self::floats`]' are.
    #[must_use]
    pub fn whole_numbers(&self) -> Option<Vec<i32>> {
        let floats = self.floats()?;
        Some(
            floats
                .iter()
                .map(|four| i32::from_le_bytes(four.to_le_bytes()))
                .collect(),
        )
    }

    /// The value as single precision numbers (`PlaySpeedUnit`,
    /// `EqulizerValue`), little-endian; an `.ini` file has their bytes as
    /// letters.
    #[must_use]
    pub fn floats(&self) -> Option<Vec<f32>> {
        let bytes = match self {
            Raw::Binary(bytes) => bytes.clone(),
            Raw::Text(text) => letters(text)?,
            Raw::Number(_) => return None,
        };
        let (floats, rest) = bytes.as_chunks::<4>();
        (rest.is_empty() && !floats.is_empty()).then(|| {
            floats
                .iter()
                .map(|four| f32::from_le_bytes(*four))
                .collect()
        })
    }
}

/// The bytes of `9A99993E`, as the shell gives the registry's (spaces and
/// commas between them, a `.reg` file's, left out).
fn hex_digits(text: &str) -> Option<Vec<u8>> {
    let digits = text
        .chars()
        .filter(|c| !matches!(c, ' ' | ',' | '-'))
        .map(|c| c.to_digit(16).and_then(|digit| u8::try_from(digit).ok()))
        .collect::<Option<Vec<u8>>>()?;
    let (pairs, rest) = digits.as_chunks::<2>();
    rest.is_empty()
        .then(|| pairs.iter().map(|[high, low]| high << 4 | low).collect())
}

/// The bytes PotPlayer writes into its `.ini` file as two letters each, A
/// for 0 to P for 15, the lower half first: `NMMMMEOD` is cd cc 4c 3e, 0.2.
fn letters(text: &str) -> Option<Vec<u8>> {
    let halves = text
        .trim()
        .bytes()
        .map(|c| matches!(c, b'A'..=b'P').then(|| c - b'A'))
        .collect::<Option<Vec<u8>>>()?;
    let (pairs, rest) = halves.as_chunks::<2>();
    rest.is_empty()
        .then(|| pairs.iter().map(|[low, high]| high << 4 | low).collect())
}

/// What a PotPlayer stored, by section and name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stored {
    sections: BTreeMap<&'static str, BTreeMap<String, Raw>>,
    /// The skins on this computer: PotPlayer's is one of them, by its
    /// file's name, or is left out.
    pub skins: Vec<PathBuf>,
}

impl Stored {
    /// Keeps a value of a section the import reads.
    pub fn insert(&mut self, section: &str, name: &str, value: Raw) {
        let Some(section) = SECTIONS
            .iter()
            .find(|known| known.eq_ignore_ascii_case(section))
        else {
            return;
        };
        let length = match &value {
            Raw::Number(_) => 0,
            Raw::Text(text) => text.len(),
            Raw::Binary(bytes) => bytes.len(),
        };
        let values = self.sections.entry(section).or_default();
        if length <= VALUE_BYTES && name.len() <= 256 && values.len() < VALUES {
            values.insert(name.to_owned(), value);
        }
    }

    /// The value `name` of `Settings`.
    #[must_use]
    pub fn setting(&self, name: &str) -> Option<&Raw> {
        self.sections.get("Settings")?.get(name)
    }

    /// The values of a section in their names' order.
    pub fn section(&self, section: &str) -> impl Iterator<Item = (&str, &Raw)> {
        self.sections
            .get(section)
            .into_iter()
            .flatten()
            .map(|(name, value)| (name.as_str(), value))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sections.values().all(BTreeMap::is_empty)
    }

    /// The first of [`KEYS`] with settings in the registry, read by the
    /// shell's `values`: a line for each value of a key, its name, its type
    /// (`REG_SZ` 1 to `REG_DWORD` 4) and its bytes as hexadecimal digits, with
    /// tabs between.
    #[must_use]
    pub fn from_registry(values: impl Fn(&str) -> String) -> Self {
        for key in KEYS {
            let mut stored = Self::default();
            for section in SECTIONS {
                for line in values(&format!(r"{key}\{section}")).lines() {
                    let mut parts = line.split('\t');
                    if let (Some(name), Some(kind), Some(digits)) =
                        (parts.next(), parts.next(), parts.next())
                        && let Some(value) = registry_value(kind, digits)
                    {
                        stored.insert(section, name, value);
                    }
                }
            }
            if !stored.is_empty() {
                return stored;
            }
        }
        Self::default()
    }

    /// The `.ini` files a PotPlayer of this computer may keep its settings
    /// in ("Store settings into .ini file"): in its own folder, or in
    /// `roaming` (`%APPDATA%`) when that folder takes no files. PotPlayer
    /// follows such a file before the registry, whose values may be old
    /// then, and removes it when the option goes off. `values` as in
    /// [`Self::from_registry`].
    #[must_use]
    pub fn ini_files(values: impl Fn(&str) -> String, roaming: Option<&Path>) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for (program, name) in PROGRAMS {
            let folder = values(program).lines().find_map(|line| {
                let mut parts = line.split('\t');
                let (key, kind, digits) = (parts.next()?, parts.next()?, parts.next()?);
                if !key.eq_ignore_ascii_case("ProgramFolder") {
                    return None;
                }
                match registry_value(kind, digits)? {
                    Raw::Text(folder) if !folder.is_empty() => Some(PathBuf::from(folder)),
                    _ => None,
                }
            });
            let file = format!("{name}.ini");
            files.extend(folder.map(|folder| folder.join(&file)));
            files.extend(roaming.map(|roaming| roaming.join(name).join(&file)));
        }
        files
    }

    /// Reads a `.reg` or `.ini` file.
    ///
    /// # Errors
    /// The reason in words when it is neither or holds nothing of
    /// PotPlayer's.
    pub fn from_file(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > FILE_BYTES {
            return Err("The file is too large for PotPlayer's settings".to_owned());
        }
        let text = decode(bytes);
        let first = text.lines().map(str::trim).find(|line| !line.is_empty());
        let stored = match first {
            Some("REGEDIT4") => from_reg(&text, false),
            Some(line) if line.starts_with("Windows Registry Editor") => from_reg(&text, true),
            Some(line) if line.starts_with('[') => from_ini(&text),
            _ => {
                return Err("The file is neither a .reg nor an .ini file of PotPlayer's".to_owned());
            }
        };
        if stored.is_empty() {
            return Err("The file holds no settings of PotPlayer's".to_owned());
        }
        Ok(stored)
    }
}

/// UTF-16 with a byte order mark, UTF-8, or bytes of which only ASCII is
/// known (REGEDIT4 in the system's code page): their other characters are
/// marked as unknown, and a value with such a mark is not taken.
fn decode(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], order: fn([u8; 2]) -> u16| {
        let units = rest.as_chunks::<2>().0.iter().map(|pair| order(*pair));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn registry_value(kind: &str, digits: &str) -> Option<Raw> {
    let bytes = hex_digits(digits)?;
    Some(match kind {
        "1" | "2" => Raw::Text(utf16_text(&bytes)),
        "3" => Raw::Binary(bytes),
        "4" => Raw::Number(i32::from_le_bytes(bytes.try_into().ok()?).into()),
        _ => return None,
    })
}

/// A registry text: UTF-16, ending with a zero.
fn utf16_text(bytes: &[u8]) -> String {
    let units = bytes.as_chunks::<2>().0.iter();
    let units: Vec<u16> = units.map(|pair| u16::from_le_bytes(*pair)).collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_owned()
}

/// The section of a `.reg` file's key line: below one of [`KEYS`].
fn reg_section(line: &str) -> Option<&str> {
    let key = line.strip_prefix('[')?.strip_suffix(']')?;
    let (root, key) = key.split_once('\\')?;
    if !root.eq_ignore_ascii_case("HKEY_CURRENT_USER") {
        return None;
    }
    KEYS.iter().find_map(|known| {
        let (head, rest) = key.split_at_checked(known.len())?;
        head.eq_ignore_ascii_case(known)
            .then(|| rest.strip_prefix('\\'))?
    })
}

fn from_reg(text: &str, wide: bool) -> Stored {
    let mut stored = Stored::default();
    let mut section = None;
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = line.trim();
        if line.starts_with('[') {
            section = reg_section(line);
            continue;
        }
        let (Some(section), Some((name, mut rest))) = (section, quoted(line)) else {
            continue;
        };
        rest = rest.trim_start();
        let Some(data) = rest.strip_prefix('=').map(str::trim) else {
            continue;
        };
        let value = if let Some((text, _)) = quoted(data) {
            Raw::Text(text)
        } else if let Some(number) = data.strip_prefix("dword:") {
            // A signed 32-bit number, as an `.ini` file writes it.
            let Ok(number) = u32::from_str_radix(number.trim(), 16) else {
                continue;
            };
            Raw::Number(i64::from(number.cast_signed()))
        } else if let Some(rest) = data.strip_prefix("hex") {
            let Some((kind, first)) = rest.split_once(':') else {
                continue;
            };
            let mut digits = String::new();
            let mut part = first.trim();
            while let Some(head) = part.strip_suffix('\\') {
                digits.push_str(head);
                part = lines.next().unwrap_or_default().trim();
                if digits.len() > 4 * VALUE_BYTES {
                    break;
                }
            }
            digits.push_str(part);
            let Some(bytes) = hex_digits(&digits) else {
                continue;
            };
            match kind {
                "" | "(3)" => Raw::Binary(bytes),
                // REG_SZ and REG_EXPAND_SZ, ending with a zero.
                "(1)" | "(2)" if wide => Raw::Text(utf16_text(&bytes)),
                _ => continue,
            }
        } else {
            continue;
        };
        stored.insert(section, &name, value);
    }
    stored
}

/// A quoted text at the start of `line`, its escapes undone, and what
/// follows it.
fn quoted(line: &str) -> Option<(String, &str)> {
    let rest = line.strip_prefix('"')?;
    let mut text = String::new();
    let mut chars = rest.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((text, &rest[index + 1..])),
            '\\' => text.push(chars.next()?.1),
            c => text.push(c),
        }
    }
    None
}

fn from_ini(text: &str) -> Stored {
    let mut stored = Stored::default();
    let mut section = "";
    for line in text.lines() {
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(name) = line.trim().strip_prefix('[') {
            section = name.strip_suffix(']').unwrap_or_default();
        } else if let Some((name, value)) = line.split_once('=') {
            stored.insert(section, name.trim(), Raw::Text(value.to_owned()));
        }
    }
    stored
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        let units = text.encode_utf16().flat_map(u16::to_le_bytes);
        [0xFF, 0xFE].into_iter().chain(units).collect()
    }

    const REG: &str = "REGEDIT4\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\DAUM\\PotPlayerMini64]\r\n\"AddMyComPL\"=dword:00000001\r\n\
        [HKEY_CURRENT_USER\\Software\\DAUM\\PotPlayerMini64\\Settings]\r\n\
        @=\"x\"\r\n\"PlayMoveTime0\"=dword:0000000a\r\n\"AudioSyncUnit\"=dword:ffffffce\r\n\
        \"LastSkinName\"=\"A \\\"b\\\" \\\\ c.dsf\"\r\n\
        \"PlaySpeedUnit\"=hex:9a,99,\\\r\n  99,3e\r\n\"Broken\"=dword:zz\r\n\
        [HKEY_CURRENT_USER\\Software\\DAUM\\PotPlayerMini64\\UrlHistory]\r\n\"0\"=\"https://example.org\"\r\n\
        [HKEY_CURRENT_USER\\Software\\Other\\Settings]\r\n\"PlayMoveTime0\"=dword:00000063\r\n";

    #[test]
    fn a_reg_file_gives_the_settings_only() {
        for bytes in [
            REG.as_bytes().to_vec(),
            utf16(&REG.replace("REGEDIT4", "Windows Registry Editor Version 5.00")),
        ] {
            let stored = Stored::from_file(&bytes).expect("read");
            let names: Vec<_> = stored.section("Settings").map(|(name, _)| name).collect();
            assert_eq!(
                names,
                [
                    "AudioSyncUnit",
                    "LastSkinName",
                    "PlayMoveTime0",
                    "PlaySpeedUnit"
                ]
            );
            assert_eq!(stored.setting("PlayMoveTime0").unwrap().number(), Some(10));
            assert_eq!(stored.setting("AudioSyncUnit").unwrap().number(), Some(-50));
            assert_eq!(
                stored.setting("LastSkinName").unwrap().text(),
                Some("A \"b\" \\ c.dsf")
            );
            let step = stored.setting("PlaySpeedUnit").unwrap().floats().unwrap();
            assert!((step[0] - 0.3).abs() < 1e-6, "{step:?}");
        }
    }

    #[test]
    fn an_ini_file_gives_the_same_values() {
        let text = "[Settings]\r\nPlayMoveTime0=10\r\nAudioSyncUnit=-50\r\n\
                    PlaySpeedUnit=NMMMMEOD\r\nDaumCut=NMMMM\r\n\
                    LastSkinName=A b.dsf\r\n[RememberFiles]\r\n0=5=C:\\x.mkv\r\n\
                    [MainShortCutList]\r\n0=72,2,10369,0\r\n";
        let stored = Stored::from_file(&utf16(text)).expect("read");
        assert_eq!(stored.setting("PlayMoveTime0").unwrap().number(), Some(10));
        assert_eq!(stored.setting("AudioSyncUnit").unwrap().number(), Some(-50));
        assert_eq!(
            stored.setting("PlaySpeedUnit").unwrap().floats(),
            Some(vec![0.2])
        );
        assert_eq!(stored.setting("DaumCut").unwrap().floats(), None);
        let keys: Vec<_> = stored.section("MainShortCutList").collect();
        assert_eq!(keys, [("0", &Raw::Text("72,2,10369,0".to_owned()))]);
        assert_eq!(stored.section("RememberFiles").count(), 0);
    }

    #[test]
    fn potplayers_own_export_is_read() {
        // Its Export Settings: the old header in UTF-16, the key removed
        // first, "Daum" in small letters, the bare key last.
        let text = "REGEDIT4\r\n\r\n[-HKEY_CURRENT_USER\\Software\\Daum\\PotPlayerMini64]\r\n\r\n\
                    [HKEY_CURRENT_USER\\Software\\Daum\\PotPlayerMini64\\Settings]\r\n\
                    \"PlayMoveTime0\"=dword:00000007\r\n\"PrefAudLang\"=\"rus eng\"\r\n\
                    \"CaptionSyncUnit0\"=hex:00,00,20,40\r\n\r\n\
                    [HKEY_CURRENT_USER\\Software\\Daum\\PotPlayerMini64]\r\n\"\"=dword:00000000\r\n";
        let stored = Stored::from_file(&utf16(text)).expect("read");
        assert_eq!(stored.section("Settings").count(), 3);
        assert_eq!(stored.setting("PlayMoveTime0").unwrap().number(), Some(7));
        assert_eq!(
            stored.setting("PrefAudLang").unwrap().text(),
            Some("rus eng")
        );
        assert_eq!(
            stored.setting("CaptionSyncUnit0").unwrap().floats(),
            Some(vec![2.5])
        );
    }

    #[test]
    fn the_places_of_the_ini_file() {
        let read = |key: &str| match key {
            // "C:\P", UTF-16 with its end.
            r"Software\DAUM\PotPlayer64" => {
                "ProgramPath\t1\t41000000\nProgramFolder\t1\t43003A005C0050000000\n".to_owned()
            }
            _ => String::new(),
        };
        let files = Stored::ini_files(read, Some(Path::new("roaming")));
        assert_eq!(
            files,
            [
                Path::new(r"C:\P").join("PotPlayerMini64.ini"),
                Path::new("roaming")
                    .join("PotPlayerMini64")
                    .join("PotPlayerMini64.ini"),
                Path::new("roaming")
                    .join("PotPlayerMini")
                    .join("PotPlayerMini.ini"),
            ]
        );
        assert!(Stored::ini_files(|_| String::new(), None).is_empty());
    }

    #[test]
    fn the_registry_gives_the_same_values() {
        let read = |key: &str| match key {
            r"Software\DAUM\PotPlayerMini\Settings" => "PlayMoveTime0\t4\t0A000000\n\
                AudioSyncUnit\t4\tCEFFFFFF\nPrefAudLang\t1\t7200750000000000\n\
                PlaySpeedUnit\t3\t9A99993E\nOdd\t11\t00\nCut\t4\t00\n"
                .to_owned(),
            _ => String::new(),
        };
        let stored = Stored::from_registry(read);
        assert_eq!(stored.section("Settings").count(), 4);
        assert_eq!(stored.setting("PlayMoveTime0").unwrap().number(), Some(10));
        assert_eq!(stored.setting("AudioSyncUnit").unwrap().number(), Some(-50));
        assert_eq!(stored.setting("PrefAudLang").unwrap().text(), Some("ru"));
        assert!(stored.setting("PlaySpeedUnit").unwrap().floats().is_some());
        assert!(Stored::from_registry(|_| String::new()).is_empty());
    }

    #[test]
    fn other_and_oversized_files_are_refused() {
        assert!(Stored::from_file(b"").is_err());
        assert!(Stored::from_file(b"MZ\x90\0").is_err());
        assert!(Stored::from_file(b"[Other]\nx=1\n").is_err());
        assert!(Stored::from_file(&vec![b'['; FILE_BYTES + 1]).is_err());
        // Cut in the middle of a value, of a pair and of a unit.
        for bytes in [REG.as_bytes().to_vec(), utf16(REG)] {
            for end in 0..bytes.len() {
                let _ = Stored::from_file(&bytes[..end]);
            }
        }
        let long = format!("[Settings]\nA={}\nB=1\n", "x".repeat(VALUE_BYTES + 1));
        let stored = Stored::from_file(long.as_bytes()).expect("read");
        assert!(stored.setting("A").is_none() && stored.setting("B").is_some());
    }
}
