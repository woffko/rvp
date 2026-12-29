//! The nonces of the phones' signed requests. RVP remembers none it hands
//! out: a nonce carries its time and RVP's own signature, so a device that
//! asks for nonces without end takes no memory and pushes none of a
//! phone's out. What is kept are the nonces correctly signed requests have
//! spent, until they are too old to be used again.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::control::sign::{hex, hmac_sha256};
use crate::control::token;

/// How long a nonce serves. The page takes the next nonce from each
/// answer, so it is older than one from `GET /api/nonce` would be.
pub const LIFE: Duration = Duration::from_secs(20);

/// The time in ms (6 bytes) and random bytes (10), then half a signature.
const HEAD: usize = 16;
const MAC: usize = 16;

pub(super) struct Nonces {
    key: [u8; 32],
    started: Instant,
    spent: Mutex<Spent>,
}

#[derive(Default)]
struct Spent {
    /// The latest time a request came with (ms since `started`).
    latest: u64,
    /// The nonces and when they were made.
    nonces: BTreeMap<[u8; HEAD], u64>,
}

/// A nonce RVP made that is not too old.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Nonce {
    head: [u8; HEAD],
    made: u64,
}

impl Nonces {
    /// `None` when the system gives no random bytes.
    pub fn new() -> Option<Self> {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).ok()?;
        Some(Self {
            key,
            started: Instant::now(),
            spent: Mutex::default(),
        })
    }

    fn millis(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.started).as_millis()).unwrap_or(u64::MAX)
    }

    fn mac(&self, head: &[u8; HEAD]) -> String {
        hex(&hmac_sha256(&self.key, head)[..MAC])
    }

    /// A new nonce in hex digits; `None` when the system gives no random
    /// bytes.
    pub fn issue(&self, now: Instant) -> Option<String> {
        let mut head = [0u8; HEAD];
        getrandom::fill(&mut head[6..]).ok()?;
        head[..6].copy_from_slice(&self.millis(now).to_be_bytes()[2..]);
        Some(hex(&head) + &self.mac(&head))
    }

    /// The nonce in `text`, if RVP made it less than [`LIFE`] ago.
    pub fn read(&self, text: &str, now: Instant) -> Option<Nonce> {
        let (digits, mac) = text.split_at_checked(HEAD * 2)?;
        if !digits
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        let mut head = [0u8; HEAD];
        for (at, byte) in head.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&digits[at * 2..at * 2 + 2], 16).ok()?;
        }
        if !token::matches(mac, &self.mac(&head)) {
            return None;
        }
        let mut time = [0u8; 8];
        time[2..].copy_from_slice(&head[..6]);
        let made = u64::from_be_bytes(time);
        fresh(made, self.millis(now)).then_some(Nonce { head, made })
    }

    /// Spends it, once its request's signature held: false when another
    /// request had it before, or when it has grown too old since it was
    /// read. The age is judged by the latest time any request came with:
    /// one that was read just before its end must not count as new after
    /// another request, later by the clock, had it forgotten.
    pub fn spend(&self, nonce: Nonce, now: Instant) -> bool {
        let mut spent = self.spent.lock().unwrap_or_else(PoisonError::into_inner);
        let latest = spent.latest.max(self.millis(now));
        spent.latest = latest;
        spent.nonces.retain(|_, made| fresh(*made, latest));
        fresh(nonce.made, latest) && spent.nonces.insert(nonce.head, nonce.made).is_none()
    }
}

fn fresh(made: u64, now: u64) -> bool {
    u128::from(now.saturating_sub(made)) < LIFE.as_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nonce_serves_once_and_not_for_long() {
        let nonces = Nonces::new().expect("random bytes");
        let now = Instant::now();
        let text = nonces.issue(now).expect("random bytes");
        assert_eq!(text.len(), 64);
        let nonce = nonces.read(&text, now).expect("RVP made it");
        assert!(nonces.spend(nonce, now));
        assert!(!nonces.spend(nonce, now));
        let later = now + LIFE;
        assert_eq!(nonces.read(&text, later), None);
        // What was spent is forgotten once it is too old anyway.
        let other = nonces.issue(later).expect("random bytes");
        let other = nonces.read(&other, later).expect("RVP made it");
        assert!(nonces.spend(other, later));
        assert_eq!(nonces.spent.lock().unwrap().nonces.len(), 1);
    }

    #[test]
    fn a_used_nonce_is_not_new_again_at_the_end_of_its_life() {
        let nonces = Nonces::new().expect("random bytes");
        let start = Instant::now();
        let text = nonces.issue(start).expect("random bytes");
        let used = nonces.read(&text, start).expect("RVP made it");
        assert!(nonces.spend(used, start));
        // The same request again, read just before the end...
        let little = Duration::from_millis(2);
        let last = start + LIFE.saturating_sub(little);
        let again = nonces.read(&text, last).expect("still its time");
        // ...while a later one makes RVP forget the old nonces.
        let later = start + LIFE + little;
        let other = nonces.issue(later).expect("random bytes");
        let other = nonces.read(&other, later).expect("RVP made it");
        assert!(nonces.spend(other, later));
        assert!(!nonces.spend(again, last));
    }

    #[test]
    fn a_nonce_made_or_changed_by_others_is_refused() {
        let nonces = Nonces::new().expect("random bytes");
        let now = Instant::now();
        let text = nonces.issue(now).expect("random bytes");
        for at in 0..text.len() {
            let mut changed = text.clone().into_bytes();
            changed[at] = if changed[at] == b'0' { b'1' } else { b'0' };
            let changed = String::from_utf8(changed).unwrap();
            assert_eq!(nonces.read(&changed, now), None, "digit {at}");
        }
        assert_eq!(nonces.read(&text.to_uppercase(), now), None);
        for broken in ["", "00", "é", &text[1..], &format!("{text}0")] {
            assert_eq!(nonces.read(broken, now), None, "{broken:?}");
        }
        // Another RVP's, or this one's from before it started again.
        let others = Nonces::new().expect("random bytes");
        assert_eq!(others.read(&text, now), None);
    }
}
