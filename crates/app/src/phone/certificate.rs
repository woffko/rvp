//! The certificate RVP makes itself for the page over HTTPS: no program,
//! server or authority but this RVP vouches for it, so a phone's browser
//! warns of it, and the user can compare its fingerprint with the one the
//! Remote Control page shows.
//!
//! * One certificate and its key, for the PC's address, in
//!   `certificate.json` in the page's folder, for the user alone as the
//!   phones' keys are ([`keys`]); never in a log. It stays from start to
//!   start: a browser that was told to go on asks again when it changes.
//! * It is made anew, with a new key, when the address is another, when it
//!   is about to end, when the clock says it has not begun, and when the
//!   file is damaged. A clock that is certainly wrong ([`WRITTEN`]: a PC
//!   without a battery for it) changes nothing. A file that cannot be read
//!   or written is an error: the page does not listen then, and never
//!   without encryption instead.
//! * Its form (X.509 v3, RFC 5280) never varies, so its DER is written
//!   here: a P-256 key, signed by itself with SHA-256; the name "RVP" and
//!   nothing of the PC or its user; the address as the subject's
//!   alternative name; for a server's authentication alone and no
//!   authority. That is what Apple asks of any server's certificate
//!   (<https://support.apple.com/en-us/103769>), its longest life too.

use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::Arc;

use aws_lc_rs::digest;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _};
use rustls::ServerConfig;
use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};

use super::keys;
use crate::control::sign::hex;

/// The certificate's file in the page's folder.
pub const FILE: &str = "certificate.json";

const DAY: u64 = 24 * 60 * 60;
/// It begins two days before it is made: the phone's clock may be behind.
const BEFORE: u64 = 2 * DAY;
/// How long it holds in all; Apple's limit is 825 days.
const LIFE: u64 = 800 * DAY;
/// A server that starts so shortly before its end makes another.
const RENEW: u64 = 30 * DAY;

/// When this was written, 2026-12-29: no right clock is behind it.
const WRITTEN: u64 = 1_798_502_400;

/// Whether a certificate made at `made` can be given to phones for a while.
fn holds(made: u64, now: u64) -> bool {
    now < WRITTEN
        || now.saturating_add(BEFORE) >= made
            && now.saturating_add(BEFORE + RENEW) < made.saturating_add(LIFE)
}

/// The file. It holds the private key: no `Debug`.
#[derive(Serialize, Deserialize)]
struct Kept {
    address: Ipv4Addr,
    /// Seconds since 1970.
    made: u64,
    /// DER, in hex digits.
    certificate: String,
    /// PKCS #8, in hex digits.
    key: String,
}

impl Kept {
    fn identity(&self) -> Option<Identity> {
        let certificate = bytes(&self.certificate)?;
        let key = PrivatePkcs8KeyDer::from(bytes(&self.key)?);
        let fingerprint = digest::digest(&digest::SHA256, &certificate)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut provider = default_provider();
        // Without P-384, which rustls would rather have than X25519: a
        // browser that does not offer it at once needs one more round.
        provider.kx_groups = vec![
            kx_group::X25519MLKEM768,
            kx_group::X25519,
            kx_group::SECP256R1,
        ];
        let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .ok()?
            .with_no_client_auth()
            // Fails for a key that is not the certificate's.
            .with_single_cert(vec![CertificateDer::from(certificate)], key.into())
            .ok()?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Some(Identity {
            config: Arc::new(config),
            fingerprint,
            made: self.made,
        })
    }
}

/// What the page speaks TLS with.
pub struct Identity {
    pub(super) config: Arc<ServerConfig>,
    /// The certificate's SHA-256, `AB CD ...`, as browsers show it.
    pub fingerprint: String,
    made: u64,
}

impl Identity {
    /// False when it is time for another certificate.
    pub(super) fn holds(&self, now: u64) -> bool {
        holds(self.made, now)
    }
}

/// The certificate for the page at `address`, the kept one or a new one.
///
/// # Errors
/// Fails when its file cannot be read or written, or the system gives no
/// random bytes; the error names the file.
pub fn identity(state_dir: &Path, address: Ipv4Addr, now: u64) -> io::Result<Identity> {
    let file = keys::folder(state_dir).join(FILE);
    kept_or_made(&file, address, now).map_err(|error| {
        let file = file.display();
        io::Error::new(error.kind(), format!("the certificate {file}: {error}"))
    })
}

fn kept_or_made(file: &Path, address: Ipv4Addr, now: u64) -> io::Result<Identity> {
    // Several RVPs on one folder take the same one.
    let _lock = crate::storage::take_lock(file);
    let kept: Option<Kept> = crate::storage::read_json_patiently(file)?;
    if let Some(identity) = kept
        .filter(|kept| kept.address == address && holds(kept.made, now))
        .and_then(|kept| kept.identity())
    {
        return Ok(identity);
    }
    let made = make(address, now.max(WRITTEN))
        .ok_or_else(|| io::Error::other("the system gave no random bytes"))?;
    let identity = made
        .identity()
        .ok_or_else(|| io::Error::other("the new one does not work"))?;
    crate::storage::write_json(file, &made)?;
    Ok(identity)
}

/// Makes the kept one so old that it holds for `left` seconds more.
#[cfg(test)]
pub(super) fn age(file: &Path, now: u64, left: u64) {
    let mut kept: Kept = crate::storage::read_json(file).unwrap().unwrap();
    kept.made = now + left + BEFORE + RENEW - LIFE;
    crate::storage::write_json(file, &kept).unwrap();
}

fn make(address: Ipv4Addr, now: u64) -> Option<Kept> {
    let random = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).ok()?;
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref()).ok()?;
    let mut serial = [0; 16];
    getrandom::fill(&mut serial).ok()?;
    let body = body(address, now, serial, pair.public_key().as_ref());
    let signature = pair.sign(&random, &body).ok()?;
    let certificate = tlv(
        SEQUENCE,
        &[
            &body,
            &tlv(SEQUENCE, &[ECDSA_SHA256]),
            &tlv(BIT_STRING, &[&[0], signature.as_ref()]),
        ],
    );
    Some(Kept {
        address,
        made: now,
        certificate: hex(&certificate),
        key: hex(pkcs8.as_ref()),
    })
}

fn bytes(digits: &str) -> Option<Vec<u8>> {
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok())
        .collect()
}

// DER's tags.
const BOOLEAN_TRUE: &[u8] = &[0x01, 1, 0xff];
const INTEGER: u8 = 0x02;
const BIT_STRING: u8 = 0x03;
const OCTET_STRING: u8 = 0x04;
const OBJECT: u8 = 0x06;
const UTF8_STRING: u8 = 0x0c;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;
const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;

// Object identifiers, encoded.
const ECDSA_SHA256: &[u8] = &[OBJECT, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2];
const EC_KEY: &[u8] = &[OBJECT, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1];
const P256: &[u8] = &[OBJECT, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7];
const COMMON_NAME: &[u8] = &[OBJECT, 3, 0x55, 4, 3];
const SERVER_AUTH: &[u8] = &[OBJECT, 8, 0x2b, 6, 1, 5, 5, 7, 3, 1];
const SUBJECT_KEY: &[u8] = &[OBJECT, 3, 0x55, 0x1d, 14];
const KEY_USAGE: &[u8] = &[OBJECT, 3, 0x55, 0x1d, 15];
const ALTERNATIVE_NAME: &[u8] = &[OBJECT, 3, 0x55, 0x1d, 17];
const BASIC_CONSTRAINTS: &[u8] = &[OBJECT, 3, 0x55, 0x1d, 19];
const AUTHORITY_KEY: &[u8] = &[OBJECT, 3, 0x55, 0x1d, 35];
const EXTENDED_USAGE: &[u8] = &[OBJECT, 3, 0x55, 0x1d, 37];

/// The part of the certificate that is signed (`TBSCertificate`); `point`
/// is the public key, uncompressed.
fn body(address: Ipv4Addr, now: u64, mut serial: [u8; 16], point: &[u8]) -> Vec<u8> {
    // Positive, and no leading zero byte.
    serial[0] = serial[0] & 0x7f | 0x40;
    let name = {
        let value = tlv(UTF8_STRING, &[b"RVP"]);
        let part = tlv(SEQUENCE, &[COMMON_NAME, &value]);
        tlv(SEQUENCE, &[&tlv(SET, &[&part])])
    };
    let id = digest::digest(&digest::SHA256, point);
    let id = &id.as_ref()[..20];
    let begins = now.saturating_sub(BEFORE);
    let extensions = [
        extension(SUBJECT_KEY, false, &tlv(OCTET_STRING, &[id])),
        extension(AUTHORITY_KEY, false, &tlv(SEQUENCE, &[&tlv(0x80, &[id])])),
        // No authority.
        extension(BASIC_CONSTRAINTS, true, &tlv(SEQUENCE, &[])),
        // `digitalSignature`: iOS 18.4 is reported to refuse a certificate
        // without it.
        extension(KEY_USAGE, true, &tlv(BIT_STRING, &[&[7, 0x80]])),
        extension(EXTENDED_USAGE, false, &tlv(SEQUENCE, &[SERVER_AUTH])),
        extension(
            ALTERNATIVE_NAME,
            false,
            &tlv(SEQUENCE, &[&tlv(0x87, &[&address.octets()])]),
        ),
    ];
    tlv(
        SEQUENCE,
        &[
            // Version 3.
            &tlv(0xa0, &[&tlv(INTEGER, &[&[2]])]),
            &tlv(INTEGER, &[&serial]),
            &tlv(SEQUENCE, &[ECDSA_SHA256]),
            &name,
            &tlv(SEQUENCE, &[&time(begins), &time(begins + LIFE)]),
            &name,
            &tlv(
                SEQUENCE,
                &[
                    &tlv(SEQUENCE, &[EC_KEY, P256]),
                    &tlv(BIT_STRING, &[&[0], point]),
                ],
            ),
            &tlv(0xa3, &[&tlv(SEQUENCE, &[&extensions.concat()])]),
        ],
    )
}

/// A tag, the length and the contents.
fn tlv(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let contents = parts.concat();
    let length = contents.len().to_be_bytes();
    let skipped = length.iter().take_while(|byte| **byte == 0).count();
    let digits = &length[skipped.min(length.len() - 1)..];
    let mut out = Vec::with_capacity(contents.len() + 1 + length.len() + 1);
    out.push(tag);
    if contents.len() > 0x7f {
        // At most eight, a usize's bytes.
        out.push(0x80 | u8::try_from(digits.len()).unwrap_or(0));
    }
    out.extend_from_slice(digits);
    out.extend(contents);
    out
}

fn extension(id: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let critical = if critical { BOOLEAN_TRUE } else { &[] };
    tlv(SEQUENCE, &[id, critical, &tlv(OCTET_STRING, &[value])])
}

/// `UTCTime` through 2049, `GeneralizedTime` from 2050 on (RFC 5280,
/// 4.1.2.5), of seconds since 1970.
fn time(at: u64) -> Vec<u8> {
    let (days, second) = (at / DAY, at % DAY);
    // Howard Hinnant's `civil_from_days`
    // (<https://howardhinnant.github.io/date_algorithms.html>): years that
    // begin in March.
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * from_march + 2) / 5 + 1;
    let month = if from_march < 10 {
        from_march + 3
    } else {
        from_march - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let rest = format!(
        "{month:02}{day:02}{:02}{:02}{:02}Z",
        second / 3600,
        second / 60 % 60,
        second % 60
    );
    if year < 2050 {
        tlv(UTC_TIME, &[format!("{:02}{rest}", year % 100).as_bytes()])
    } else {
        tlv(GENERALIZED_TIME, &[format!("{year:04}{rest}").as_bytes()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 7);
    const NOW: u64 = 1_800_000_000;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rvp-certificate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn dates_are_written_as_the_standard_asks() {
        for (at, tag, text) in [
            (0, UTC_TIME, "700101000000Z"),
            (951_782_399, UTC_TIME, "000228235959Z"),
            (951_782_400, UTC_TIME, "000229000000Z"),
            (1_798_675_199, UTC_TIME, "261230235959Z"),
            (2_524_607_999, UTC_TIME, "491231235959Z"),
            (2_524_608_000, GENERALIZED_TIME, "20500101000000Z"),
        ] {
            assert_eq!(time(at), tlv(tag, &[text.as_bytes()]), "{at}");
        }
    }

    #[test]
    fn lengths_are_written_as_short_as_they_can_be() {
        for (length, head) in [
            (0, &[SET, 0][..]),
            (127, &[SET, 127]),
            (128, &[SET, 0x81, 128]),
            (256, &[SET, 0x82, 1, 0]),
        ] {
            let made = tlv(SET, &[&vec![0; length]]);
            assert_eq!(&made[..head.len()], head);
            assert_eq!(made.len(), head.len() + length);
        }
    }

    #[test]
    fn a_certificate_stays_until_the_address_or_the_time_is_another() {
        let dir = scratch("stays");
        let print = |address, now| identity(&dir, address, now).unwrap().fingerprint;
        let first = print(HOME, NOW);
        assert_eq!(first.len(), 32 * 3 - 1);
        assert_eq!(print(HOME, NOW + 700 * DAY), first);
        // The phone's clock, or the PC's, a day behind.
        assert_eq!(print(HOME, NOW - DAY), first);
        let elsewhere = print(Ipv4Addr::new(10, 0, 0, 7), NOW);
        assert_ne!(elsewhere, first);
        let back = print(HOME, NOW);
        assert_ne!(back, first);
        // Near its end, and before its beginning.
        let later = print(HOME, NOW + 769 * DAY);
        assert_ne!(later, back);
        let earlier = print(HOME, NOW);
        assert_ne!(earlier, later);
        assert_eq!(print(HOME, NOW), earlier);
        // A PC whose clock begins at 1970 keeps it, and makes one that
        // serves once the clock is right.
        assert_eq!(print(HOME, 100), earlier);
        let elsewhere = print(Ipv4Addr::new(10, 0, 0, 7), 100);
        assert_eq!(print(Ipv4Addr::new(10, 0, 0, 7), NOW), elsewhere);
        let made = identity(&dir, HOME, NOW).unwrap();
        for (now, holds) in [(100, true), (NOW, true), (NOW + 769 * DAY, false)] {
            assert_eq!(made.holds(now), holds, "{now}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_file_is_made_again_and_one_that_cannot_be_read_is_not() {
        let dir = scratch("damaged");
        let first = identity(&dir, HOME, NOW).unwrap().fingerprint;
        let file = keys::folder(&dir).join(FILE);
        let good = std::fs::read_to_string(&file).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Another key than the certificate's.
        let other = make(HOME, NOW).unwrap();
        let mut kept: Kept = serde_json::from_str(&good).unwrap();
        kept.key = other.key;
        for damaged in [
            String::new(),
            good.replace("\"key\": \"30", "\"key\": \"3x"),
            serde_json::to_string(&kept).unwrap(),
        ] {
            assert_ne!(damaged, good);
            std::fs::write(&file, damaged).unwrap();
            let made = identity(&dir, HOME, NOW).unwrap().fingerprint;
            assert_ne!(made, first);
            assert_eq!(identity(&dir, HOME, NOW).unwrap().fingerprint, made);
        }
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let error = identity(&dir, HOME, NOW).err().unwrap().to_string();
        assert!(
            error.starts_with("the certificate ") && error.contains(FILE),
            "{error}"
        );
        assert!(file.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
