//! Pairing a phone by the QR code the Remote Control page shows (the
//! exchange is in [`super`]'s module comment). One code is out at a time,
//! it serves one phone, and the user lets the phone in on the PC.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::keys::{Phone, clean_name};
use crate::control::sign::{hex, hmac_sha256};

/// How long a QR code waits for a phone.
pub const CODE_LIFE: Duration = Duration::from_mins(5);

/// How long RVP asks whether to let the phone in, and then waits for the
/// phone to hear it.
pub const ASK_LIFE: Duration = Duration::from_mins(2);

/// The digits of a random number or a secret of 16 bytes.
const DIGITS: usize = 32;

/// 16 random bytes in hex digits.
fn random() -> Option<String> {
    let mut bytes = [0u8; DIGITS / 2];
    getrandom::fill(&mut bytes).ok()?;
    Some(hex(&bytes))
}

fn is_random(text: &str) -> bool {
    text.len() == DIGITS && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// What both sides mix with the secret: the address and both random
/// numbers, so that the key of one pairing serves no other.
#[derive(Debug, Clone, Copy)]
pub struct Exchange<'a> {
    pub secret: &'a str,
    /// The address and port of the page.
    pub host: &'a str,
    /// The phone's random number, and RVP's.
    pub phone: &'a str,
    pub rvp: &'a str,
}

impl Exchange<'_> {
    fn derive(&self, what: &str) -> [u8; 32] {
        let text = format!("{what}\n{}\n{}\n{}\n", self.host, self.phone, self.rvp);
        hmac_sha256(self.secret.as_bytes(), text.as_bytes())
    }

    /// The phone's key, which neither side sends.
    #[must_use]
    pub fn key(&self) -> String {
        hex(&self.derive("RVP-PHONE-KEY"))
    }

    /// The phone's name in its requests.
    #[must_use]
    pub fn id(&self) -> String {
        hex(&self.derive("RVP-PHONE-ID")[..8])
    }

    /// RVP's proof that it knows the secret.
    #[must_use]
    pub fn proof(&self) -> String {
        hex(&self.derive("RVP-PHONE-PROOF"))
    }

    /// Four digits both screens show, so that the user lets in the phone
    /// they hold.
    #[must_use]
    pub fn code(&self) -> String {
        let bytes = self.derive("RVP-PHONE-CODE");
        let number = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        format!("{:04}", number % 10_000)
    }
}

/// How far the pairing is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    /// The code waits for a phone.
    Shown,
    /// A phone that knows the secret waits for the user's answer.
    Asked {
        phone: Phone,
        code: String,
    },
    /// The user let it in; its next request writes it to the list.
    Allowed(Phone),
    /// That request is at it. It happens once: a phone that asks again
    /// after the user removed it must not get back into the list.
    Listing(Phone),
    Refused(Phone),
    /// It is in the list.
    Done(Phone),
}

#[derive(Debug, Clone)]
struct Offer {
    secret: String,
    until: Instant,
    step: Step,
}

/// What the Remote Control page shows of it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct View {
    /// "none", "shown", "asked", "allowed", "refused" or "done".
    pub step: &'static str,
    /// Seconds left.
    pub left: u64,
    /// The phone's ID, name and digits, once one asks.
    pub id: String,
    pub name: String,
    pub code: String,
}

/// What a waiting phone hears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Heard {
    Waiting,
    /// The one that hears this writes the phone to the list and says how
    /// it went ([`Pairing::listed`]).
    Allowed(Phone),
    /// It was written to the list, and may have been removed since.
    Done,
    Refused,
}

#[derive(Debug, Default)]
pub struct Pairing {
    offer: Mutex<Option<Offer>>,
    changed: Condvar,
}

impl Pairing {
    /// The offer that is still good.
    fn lock(&self, now: Instant) -> MutexGuard<'_, Option<Offer>> {
        let mut offer = self.offer.lock().unwrap_or_else(PoisonError::into_inner);
        if offer.as_ref().is_some_and(|offer| now >= offer.until) {
            *offer = None;
        }
        offer
    }

    /// A new code's secret; the code before it ends. `None` when the
    /// system gives no random bytes.
    pub fn offer(&self, now: Instant) -> Option<String> {
        let secret = random()?;
        *self.lock(now) = Some(Offer {
            secret: secret.clone(),
            until: now + CODE_LIFE,
            step: Step::Shown,
        });
        self.changed.notify_all();
        Some(secret)
    }

    /// The code is no longer shown: no phone can use it, and one that waits
    /// for the user's answer is refused. A phone let in stays.
    pub fn withdraw(&self, now: Instant) {
        let mut offer = self.lock(now);
        if let Some(Offer {
            step: Step::Shown | Step::Asked { .. },
            ..
        }) = &*offer
        {
            *offer = None;
            self.changed.notify_all();
        }
    }

    #[must_use]
    pub fn view(&self, now: Instant) -> View {
        let offer = self.lock(now);
        let Some(offer) = offer.as_ref() else {
            return View {
                step: "none",
                ..View::default()
            };
        };
        let (step, phone, code) = match &offer.step {
            Step::Shown => ("shown", None, ""),
            Step::Asked { phone, code } => ("asked", Some(phone), code.as_str()),
            Step::Allowed(phone) | Step::Listing(phone) => ("allowed", Some(phone), ""),
            Step::Refused(phone) => ("refused", Some(phone), ""),
            Step::Done(phone) => ("done", Some(phone), ""),
        };
        View {
            step,
            left: offer.until.saturating_duration_since(now).as_secs(),
            id: phone.map(|phone| phone.id.clone()).unwrap_or_default(),
            name: phone.map(|phone| phone.name.clone()).unwrap_or_default(),
            code: code.to_owned(),
        }
    }

    /// The secret of a code no phone has used.
    pub(super) fn secret(&self, now: Instant) -> Option<String> {
        self.lock(now)
            .as_ref()
            .filter(|offer| offer.step == Step::Shown)
            .map(|offer| offer.secret.clone())
    }

    /// A phone has proved that it knows `secret`: RVP's random number, or
    /// `None` when its own is malformed, the code serves another phone by
    /// now, or the system gives no random bytes. The user is asked.
    pub(super) fn ask(
        &self,
        now: Instant,
        secret: &str,
        host: &str,
        random_of_phone: &str,
        name: &str,
    ) -> Option<String> {
        if !is_random(random_of_phone) {
            return None;
        }
        let rvp = random()?;
        let mut offer = self.lock(now);
        let offer = offer
            .as_mut()
            .filter(|offer| offer.step == Step::Shown && offer.secret == secret)?;
        let exchange = Exchange {
            secret,
            host,
            phone: random_of_phone,
            rvp: &rvp,
        };
        let time = super::keys::now();
        offer.step = Step::Asked {
            phone: Phone {
                id: exchange.id(),
                name: clean_name(name),
                key: exchange.key(),
                paired: time,
                used: time,
                // The server knows, and says so in the list.
                https: false,
            },
            code: exchange.code(),
        };
        offer.until = now + ASK_LIFE;
        Some(rvp)
    }

    /// The user's answer about the phone `id`; one about another phone than
    /// the one that waits does nothing.
    pub fn answer(&self, now: Instant, id: &str, allow: bool) {
        let mut offer = self.lock(now);
        let Some(offer) = offer.as_mut() else { return };
        if let Step::Asked { phone, .. } = &offer.step
            && phone.id == id
        {
            let phone = phone.clone();
            offer.step = if allow {
                Step::Allowed(phone)
            } else {
                Step::Refused(phone)
            };
            offer.until = now + ASK_LIFE;
            self.changed.notify_all();
        }
    }

    /// The phone of this pairing, by its ID.
    pub(super) fn phone(&self, now: Instant, id: &str) -> Option<Phone> {
        match &self.lock(now).as_ref()?.step {
            Step::Shown => None,
            Step::Asked { phone, .. }
            | Step::Allowed(phone)
            | Step::Listing(phone)
            | Step::Refused(phone)
            | Step::Done(phone) => (phone.id == id).then(|| phone.clone()),
        }
    }

    /// Waits at most `wait` for the user's answer about the phone `id`,
    /// and no longer than the phone does (`gone`, asked each
    /// [`super::LISTEN`]).
    pub(super) fn hear(&self, id: &str, wait: Duration, mut gone: impl FnMut() -> bool) -> Heard {
        let deadline = Instant::now() + wait;
        let mut offer = self.lock(Instant::now());
        loop {
            match offer.as_mut().map(|offer| &mut offer.step) {
                Some(Step::Asked { phone, .. } | Step::Listing(phone)) if phone.id == id => {}
                Some(step) => match step {
                    Step::Allowed(phone) if phone.id == id => {
                        let phone = phone.clone();
                        *step = Step::Listing(phone.clone());
                        return Heard::Allowed(phone);
                    }
                    Step::Done(phone) if phone.id == id => return Heard::Done,
                    _ => return Heard::Refused,
                },
                None => return Heard::Refused,
            }
            let now = Instant::now();
            let ends = offer.as_ref().map_or(now, |offer| offer.until);
            let left = deadline.min(ends).saturating_duration_since(now);
            if left.is_zero() || gone() {
                return if now >= ends {
                    Heard::Refused
                } else {
                    Heard::Waiting
                };
            }
            offer = self
                .changed
                .wait_timeout(offer, left.min(super::LISTEN))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The phone that heard [`Heard::Allowed`] is in the list, or could not
    /// be written to it: then its next request tries again.
    pub(super) fn listed(&self, now: Instant, id: &str, written: bool) {
        let mut offer = self.lock(now);
        if let Some(offer) = offer.as_mut()
            && let Step::Listing(phone) = &offer.step
            && phone.id == id
        {
            let phone = phone.clone();
            offer.step = if written {
                Step::Done(phone)
            } else {
                Step::Allowed(phone)
            };
            self.changed.notify_all();
        }
    }

    /// The server stops: nobody waits any longer.
    pub(super) fn stop(&self) {
        *self.lock(Instant::now()) = None;
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "192.0.2.7:48932";
    const PHONE: &str = "00112233445566778899aabbccddeeff";

    #[test]
    fn a_code_serves_one_phone_for_a_while() {
        let pairing = Pairing::default();
        let now = Instant::now();
        assert_eq!(pairing.view(now).step, "none");
        let secret = pairing.offer(now).unwrap();
        assert_eq!(pairing.secret(now), Some(secret.clone()));
        assert_eq!(pairing.view(now).left, CODE_LIFE.as_secs());
        // A new code ends the old one, and time ends each.
        let newer = pairing.offer(now).unwrap();
        assert_ne!(newer, secret);
        assert_eq!(pairing.ask(now, &secret, HOST, PHONE, "a"), None);
        assert_eq!(pairing.secret(now + CODE_LIFE), None);
        let secret = pairing.offer(now).unwrap();
        for broken in ["", "00", &PHONE.to_uppercase(), &format!("{PHONE}0")] {
            assert_eq!(pairing.ask(now, &secret, HOST, broken, "a"), None);
        }
        let rvp = pairing.ask(now, &secret, HOST, PHONE, "a\nb").unwrap();
        // The second phone comes too late.
        assert_eq!(pairing.secret(now), None);
        assert_eq!(pairing.ask(now, &secret, HOST, PHONE, "c"), None);
        let exchange = Exchange {
            secret: &secret,
            host: HOST,
            phone: PHONE,
            rvp: &rvp,
        };
        let view = pairing.view(now);
        assert_eq!((view.step, view.name.as_str()), ("asked", "a b"));
        assert_eq!((view.id, view.code), (exchange.id(), exchange.code()));
        assert_eq!(
            pairing.phone(now, &exchange.id()).unwrap().key,
            exchange.key()
        );
        assert_eq!(pairing.phone(now, "other"), None);
    }

    #[test]
    fn the_user_answers_for_the_phone_that_waits() {
        for allow in [true, false] {
            let pairing = Pairing::default();
            let now = Instant::now();
            let secret = pairing.offer(now).unwrap();
            pairing.ask(now, &secret, HOST, PHONE, "a").unwrap();
            let id = pairing.view(now).id;
            assert_eq!(pairing.hear(&id, Duration::ZERO, || false), Heard::Waiting);
            assert_eq!(
                pairing.hear("other", Duration::ZERO, || false),
                Heard::Refused
            );
            pairing.answer(now, "other", true);
            assert_eq!(pairing.view(now).step, "asked");
            std::thread::scope(|scope| {
                let waits = scope.spawn(|| pairing.hear(&id, Duration::from_secs(60), || false));
                pairing.answer(now, &id, allow);
                let heard = waits.join().unwrap();
                assert_eq!(matches!(heard, Heard::Allowed(_)), allow);
            });
            // An answer is given once.
            pairing.answer(now, &id, !allow);
            let step = if allow { "allowed" } else { "refused" };
            assert_eq!(pairing.view(now).step, step);
            pairing.listed(now, &id, true);
            assert_eq!(pairing.view(now).step == "done", allow);
        }
    }

    #[test]
    fn a_phone_is_written_to_the_list_once() {
        let pairing = Pairing::default();
        let now = Instant::now();
        let secret = pairing.offer(now).unwrap();
        pairing.ask(now, &secret, HOST, PHONE, "a").unwrap();
        let id = pairing.view(now).id;
        pairing.answer(now, &id, true);
        let hear = || pairing.hear(&id, Duration::ZERO, || false);
        assert!(matches!(hear(), Heard::Allowed(_)));
        // The phone asks again while the first request writes, which fails.
        assert_eq!(hear(), Heard::Waiting);
        pairing.listed(now, &id, false);
        assert!(matches!(hear(), Heard::Allowed(_)));
        pairing.listed(now, &id, true);
        assert_eq!(hear(), Heard::Done);
    }

    #[test]
    fn a_wait_ends_with_its_phone() {
        let pairing = Pairing::default();
        let now = Instant::now();
        let secret = pairing.offer(now).unwrap();
        pairing.ask(now, &secret, HOST, PHONE, "a").unwrap();
        let id = pairing.view(now).id;
        let heard = pairing.hear(&id, Duration::from_secs(60), || true);
        assert_eq!(heard, Heard::Waiting);
        assert!(now.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_withdrawn_code_refuses_the_phone_that_waits() {
        let pairing = Pairing::default();
        let now = Instant::now();
        let secret = pairing.offer(now).unwrap();
        pairing.ask(now, &secret, HOST, PHONE, "a").unwrap();
        let id = pairing.view(now).id;
        std::thread::scope(|scope| {
            let waits = scope.spawn(|| pairing.hear(&id, Duration::from_secs(60), || false));
            pairing.withdraw(now);
            assert_eq!(waits.join().unwrap(), Heard::Refused);
        });
    }

    /// The page's own code derives the same (`tests/phone_page.rs`).
    #[test]
    fn what_both_sides_derive_is_fixed() {
        let exchange = Exchange {
            secret: "ffeeddccbbaa99887766554433221100",
            host: HOST,
            phone: PHONE,
            rvp: "0123456789abcdef0123456789abcdef",
        };
        let all = [
            exchange.key(),
            exchange.id(),
            exchange.proof(),
            exchange.code(),
        ];
        assert_eq!(
            all.iter().map(String::len).collect::<Vec<_>>(),
            [64, 16, 64, 4]
        );
        // Each part changes all of them.
        for other in [
            Exchange {
                host: "192.0.2.8:48932",
                ..exchange
            },
            Exchange {
                phone: exchange.rvp,
                ..exchange
            },
            Exchange {
                rvp: exchange.phone,
                ..exchange
            },
            Exchange {
                secret: PHONE,
                ..exchange
            },
        ] {
            assert_ne!(other.key(), all[0]);
            assert_ne!(other.id(), all[1]);
            assert_ne!(other.proof(), all[2]);
        }
    }
}
