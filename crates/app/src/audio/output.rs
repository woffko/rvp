//! The sound device going and coming back. mpv follows the system's
//! default device while one is left, but when the last one goes it fails
//! to open any and drops the audio track, and it stays silent when a
//! device comes back, until the next file. The owner's log of 2026-12-01:
//! the USB DAC went and the sound moved to the monitor's HDMI, the
//! monitor's device went five minutes later, and its return a minute after
//! that brought no sound back.
//!
//! mpv drops the track for a failed output as for audio turned off: the
//! track (`current-tracks/audio/id`) and the output (`current-ao`) go, and
//! `aid` with them once the track had been asked for by its number (by the
//! user, a remembered track, or RVP's own try after an earlier loss: the
//! owner's log of 2026-12-21, two losses in one file, the second taken for
//! the user's choice). What tells them apart is the option,
//! `options/aid`: mpv sets it back to "auto" for a track it gave up
//! (`mp_deselect_track`), and it says "no" when audio was turned off
//! (`tests/headless.rs` in rvp-engine checks both). RVP keeps the last
//! track and selects it again once mpv's `audio-device-list` names a
//! device: when the list changes, and at reads of the list while it waits,
//! [`RETRY`] apart and twice as far each time up to [`RETRY_MOST`].
//!
//! A device the list names may still not open: Windows makes a monitor's
//! HDMI endpoint the default while it is not ready yet
//! (`AUDCLNT_E_DEVICE_INVALIDATED`, the owner's log of 2026-12-17). The
//! track stays lost until it plays: after a try mpv may drop it again so
//! fast that no observed value changes, and the next read tries again.
//! While playback is paused mpv reports nothing, so the shell's one-second
//! tick asks too, and RVP compares the list with the last one itself.
//!
//! Each try costs: mpv reads the audio of the film's cached part again (up
//! to 170 MB off the disk) and kept about 1 MB of memory (the owner's log
//! of 2026-12-27, 281 tries in a pause of two and a half hours without a
//! device). So a pause ends the tries after [`TRIES`] of them, until the
//! list changes or playback goes on; and on Windows a driver's own name in
//! the list is no device ([`has_device`]): "openal" is there always.
//!
//! A device that changes just as a file starts (Windows reports such
//! changes in bursts) can leave mpv without an output and without an
//! error: the track is selected and its sound decoded, but no output opens
//! and playback never starts (libmpv 0.37 and the build of October 2026,
//! one start in twenty to one in six under load, measured 2026-12-22;
//! never once a file plays). Selecting the same track again does nothing
//! then; turning audio off and on starts both.
//!
//! An output may also go silent while playback is paused without mpv
//! hearing of it. In the owner's log of 2026-12-23 the time ran after each
//! long pause and mpv reported nothing, yet there was no sound until the
//! file was stopped and played, which opens the output anew. Likely causes:
//! mpv opened the monitor's HDMI device while it was still coming back in
//! the pause, or the USB DAC switched itself off and stayed listed; the log
//! cannot tell. So playback that goes on after a pause of [`IDLE`] or more
//! opens its output again (`App::reopen_idle_output`), on the system's
//! default device of that moment unless the user chose one, which brought
//! the owner's sound back. mpv keeps an output from file to file, so the
//! next file needs it as much. Not while a file starts (see above).
//!
//! In a song nothing but the sound runs (a cover is a picture of one
//! frame): when the output goes and no other opens, mpv reports the end of
//! the file at 0:00 and pauses. That is no end: RVP keeps the song and its
//! place and plays on from there once the sound is back
//! (`App::hold_song`), or it went through the album in a second, and with
//! Repeat it never stopped (2026-12-29). A song whose decoder does not
//! open looks the same and does end, so one that never sounded waits only
//! where the outputs are to blame ([`Watch::may_wait`]).

use std::time::{Duration, Instant};

/// How long after a loss, a try or a change of the device list the list
/// is read again; it doubles with each read that did not bring the sound
/// back.
pub const RETRY: Duration = Duration::from_secs(2);
/// The longest wait between reads.
pub const RETRY_MOST: Duration = Duration::from_secs(32);
/// How often a track is tried in a pause while the device list stays the
/// same: for about a minute.
pub const TRIES: u32 = 6;
/// A pause this long may have cost the output its device: playback that
/// goes on opens it again. A shorter one keeps its output: opening one
/// takes 0.02 to 0.1 s, and a receiver may take longer to lock on to it.
pub const IDLE: Duration = Duration::from_secs(5);

/// The tries of a song that never sounded while nothing says whether the
/// outputs or its decoder are to blame: for half a minute.
const DOUBTS: u32 = 4;
/// The same after a file that lost its output: for about five minutes.
const DOUBTS_GONE: u32 = 10;

/// What the files so far say of the system's outputs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Outputs {
    /// Nothing yet, or nothing sure any more.
    #[default]
    Unknown,
    /// The last file sounded, and no stop or long pause came since.
    Open,
    /// A file that sounded lost its output, and none sounded since.
    Gone,
}

/// What the watch found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// The track went with the output: the sound comes back with a
    /// device.
    Lost,
    /// A device is listed: select this track again, the `attempt`th time
    /// for this loss.
    Back { track: i64, attempt: u32 },
    /// mpv opened no output as the file started and waits: audio off, then
    /// this track again.
    Stuck { track: i64 },
}

/// A track without an output, in which file, when the device list was
/// last read for it, how often since it last changed, how often the track
/// was selected again, how often of that since the list changed or
/// playback went on, the list as last read, whether a song waits for it,
/// and whether that is in vain.
#[derive(Debug, Clone)]
struct Lost {
    path: String,
    looked: Instant,
    reads: u32,
    attempts: u32,
    tries: u32,
    list: Option<String>,
    song: bool,
    given_up: bool,
}

impl Lost {
    fn new(path: &str, now: Instant) -> Self {
        Self {
            path: path.to_owned(),
            looked: now,
            reads: 0,
            attempts: 0,
            tries: 0,
            list: None,
            song: false,
            given_up: false,
        }
    }

    /// The wait before the next read: [`RETRY`], doubled for each read.
    fn wait(&self) -> Duration {
        RETRY.saturating_mul(1 << self.reads.min(4)).min(RETRY_MOST)
    }
}

/// Follows mpv's audio track, output and device list.
#[derive(Debug, Default)]
pub struct Watch {
    /// The track that played or was asked for last in this file.
    track: Option<i64>,
    /// A track RVP selected that has not been heard yet: mpv may give it
    /// up before any observed value names it.
    chosen: Option<i64>,
    /// Playback of this file has started.
    started: bool,
    /// Since when a track is selected without an output before playback of
    /// the file started.
    opening: Option<Instant>,
    lost: Option<Lost>,
    /// The file sounded.
    heard: bool,
    /// Kept from file to file.
    outputs: Outputs,
    /// Since when playback is paused; a new file does not end it.
    paused: Option<Instant>,
}

/// mpv's audio state as observed.
#[derive(Debug, Clone, Copy)]
pub struct Audio<'a> {
    /// The track that plays (`current-tracks/audio/id`).
    pub playing: Option<i64>,
    /// The track asked for (`aid`; `None` when audio is off or mpv gave a
    /// track up that was asked for).
    pub asked: Option<i64>,
    /// The output (`current-ao`).
    pub output: Option<&'a str>,
    /// The file loaded.
    pub path: Option<&'a str>,
}

/// The device list as read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Devices {
    /// It names a device ([`has_device`]).
    pub listed: bool,
    /// mpv reported a change of it, or it differs from the last one
    /// ([`Watch::differs`]); else RVP read it as [`Watch::due`] said.
    pub changed: bool,
}

impl Watch {
    /// A new file: its own tracks.
    pub fn start_file(&mut self) {
        *self = Self {
            paused: self.paused,
            outputs: match self.outputs {
                Outputs::Open if !self.heard => Outputs::Unknown,
                outputs => outputs,
            },
            ..Self::default()
        };
    }

    /// mpv paused or went on; the length of a pause that ended without
    /// [`Self::goes_on`] and was long enough for the output to be opened
    /// again (a controller's script set mpv's `pause` itself).
    pub fn pause_changed(&mut self, paused: bool, now: Instant) -> Option<Duration> {
        if paused {
            self.paused.get_or_insert(now);
            return None;
        }
        self.goes_on(now)
    }

    /// Playback goes on, in this file or with the next one: the length of
    /// the pause when the output is to be opened again for it. A lost track
    /// has no output to open: its next read of the device list comes within
    /// [`RETRY`] then.
    pub fn goes_on(&mut self, now: Instant) -> Option<Duration> {
        let paused = now.saturating_duration_since(self.paused.take()?);
        if let Some(lost) = &mut self.lost {
            lost.reads = 0;
            lost.tries = 0;
            return None;
        }
        if paused >= IDLE {
            self.outputs_unsure();
        }
        (self.started && paused >= IDLE).then_some(paused)
    }

    /// Playback stopped, or paused for long: a device may have gone.
    pub fn outputs_unsure(&mut self) {
        if self.outputs == Outputs::Open {
            self.outputs = Outputs::Unknown;
        }
    }

    /// Playback started or went on after a seek; true the first time in a
    /// file. mpv has tried its audio by then, and a track given up as the
    /// one of the file before was changes no observed value.
    pub fn first_restart(&mut self) -> bool {
        self.opening = None;
        !std::mem::replace(&mut self.started, true)
    }

    /// RVP selects this audio track.
    pub fn chosen(&mut self, track: i64) {
        self.chosen = Some(track);
    }

    /// Play while a track waits for a device: it is tried at once, and the
    /// tries start over.
    pub fn try_now(&mut self, now: Instant) -> Option<Output> {
        let track = self.last_track()?;
        let lost = self.lost.as_mut()?;
        lost.looked = now;
        lost.reads = 0;
        lost.tries = 0;
        lost.attempts += 1;
        Some(Output::Back {
            track,
            attempt: lost.attempts,
        })
    }

    /// Audio was turned off: nothing to bring back.
    pub fn turned_off(&mut self) {
        self.lost = None;
    }

    /// Whether a song without its sound is to wait for an output. One that
    /// sounded is. One that never did may be damaged: it is not when the
    /// file before it sounded, and is given up after some tries
    /// ([`DOUBTS`], [`DOUBTS_GONE`]) unless playback is paused.
    #[must_use]
    pub fn may_wait(&self) -> bool {
        self.heard
            || (self.outputs != Outputs::Open
                && self.lost.as_ref().is_none_or(|lost| !lost.given_up))
    }

    /// A song waits for its sound: its track too, `track` when none was
    /// observed before mpv gave it up.
    pub fn song_waits(&mut self, track: i64, path: &str, now: Instant) {
        if self.last_track().is_none() {
            self.track = Some(track);
        }
        self.lost.get_or_insert_with(|| Lost::new(path, now)).song = true;
    }

    /// Whether a track waits for a device.
    #[must_use]
    pub const fn waits(&self) -> bool {
        self.lost.is_some()
    }

    /// mpv's audio state changed. `gave_up` says whether mpv gave a track
    /// of the file up (audio was not turned off, and the file has one); it
    /// is asked only when neither a track nor an output is left.
    pub fn audio(
        &mut self,
        audio: Audio<'_>,
        gave_up: impl FnOnce() -> bool,
        now: Instant,
    ) -> Option<Output> {
        let asked = audio.asked.filter(|track| *track > 0);
        self.track = asked.or(audio.playing).or(self.track);
        // Sound only with a track and an output: mpv names the track as
        // it tries one, before the output opens or fails.
        if audio.playing.is_some() {
            if audio.output.is_some() {
                self.heard = true;
                self.outputs = Outputs::Open;
                self.lost = None;
                self.chosen = None;
                self.opening = None;
            } else if !self.started {
                self.opening.get_or_insert(now);
            }
            return None;
        }
        self.opening = None;
        let path = audio.path?;
        if audio.output.is_some() || self.lost.is_some() || self.last_track().is_none() {
            return None;
        }
        if !gave_up() {
            return None;
        }
        self.lost = Some(Lost::new(path, now));
        if self.heard {
            self.outputs = Outputs::Gone;
        }
        Some(Output::Lost)
    }

    /// Whether mpv waits for an output it does not open: a file has not
    /// started [`RETRY`] after its track was left without one. `decoded`
    /// says whether mpv has sound for an output and none open now (a slow
    /// source has no sound yet); it is asked only then.
    pub fn stuck(&mut self, decoded: impl FnOnce() -> bool, now: Instant) -> Option<Output> {
        let since = self.opening?;
        if now.saturating_duration_since(since) < RETRY {
            return None;
        }
        self.opening = Some(now);
        let track = self.last_track()?;
        decoded().then_some(Output::Stuck { track })
    }

    fn last_track(&self) -> Option<i64> {
        self.chosen.or(self.track)
    }

    /// Whether to read the device list now: a track waits, and the list
    /// was read last its wait ago.
    #[must_use]
    pub fn due(&self, now: Instant) -> bool {
        self.lost
            .as_ref()
            .is_some_and(|lost| now.saturating_duration_since(lost.looked) >= lost.wait())
    }

    /// Keeps the device list just read; whether it differs from the last
    /// one read for this loss.
    pub fn differs(&mut self, devices: Option<&str>) -> bool {
        self.lost.as_mut().is_some_and(|lost| {
            let before = std::mem::replace(&mut lost.list, devices.map(str::to_owned));
            before.is_some() && before.as_deref() != devices
        })
    }

    /// The device list was read; `path` is the file loaded now.
    ///
    /// A list changes in bursts as a device comes or goes: a try comes at
    /// least [`RETRY`] after the last one, and a change in between makes
    /// the next read come that soon.
    pub fn devices(
        &mut self,
        devices: Devices,
        path: Option<&str>,
        now: Instant,
    ) -> Option<Output> {
        let track = self.last_track();
        let lost = self.lost.as_mut()?;
        if path != Some(lost.path.as_str()) {
            // Its file is gone.
            self.lost = None;
            return None;
        }
        if devices.changed {
            lost.reads = 0;
            lost.tries = 0;
            if lost.attempts > 0 && now.saturating_duration_since(lost.looked) < RETRY {
                return None;
            }
        } else {
            lost.reads = lost.reads.saturating_add(1);
        }
        lost.looked = now;
        if !devices.listed || (self.paused.is_some() && lost.tries >= TRIES) {
            return None;
        }
        let doubts = match self.outputs {
            Outputs::Gone => DOUBTS_GONE,
            Outputs::Unknown | Outputs::Open => DOUBTS,
        };
        let in_doubt = lost.song && !self.heard && self.paused.is_none();
        if in_doubt && lost.attempts >= doubts {
            lost.given_up = true;
            return None;
        }
        // Kept until the track plays (`Watch::audio`).
        lost.attempts += 1;
        lost.tries += 1;
        if in_doubt && lost.attempts == doubts {
            // The last try has [`RETRY`] to bring the sound.
            lost.reads = 0;
        }
        Some(Output::Back {
            track: track?,
            attempt: lost.attempts,
        })
    }
}

/// Whether mpv's `audio-device-list` (its JSON) names a device besides
/// "auto", which it always lists.
#[must_use]
pub fn has_device(list: &str) -> bool {
    names_device(list, cfg!(windows))
}

/// mpv lists a driver that cannot name its devices by the driver's own name
/// ("openal") whether it has one or not, the others as "driver/device". On
/// Windows WASAPI names every device there is, so only such names count;
/// on Linux a system's one working driver may be of the first kind.
fn names_device(list: &str, windows: bool) -> bool {
    match serde_json::from_str::<serde_json::Value>(list) {
        Ok(serde_json::Value::Array(devices)) => devices.iter().any(|device| {
            device
                .get("name")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|name| name != "auto" && (!windows || name.contains('/')))
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "/films/one.mkv";

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    fn audio(playing: Option<i64>, asked: Option<i64>, output: Option<&str>) -> Audio<'_> {
        Audio {
            playing,
            asked,
            output,
            path: Some(FILE),
        }
    }

    const LISTED: Devices = Devices {
        listed: true,
        changed: false,
    };
    const EMPTY: Devices = Devices {
        listed: false,
        changed: false,
    };
    const CHANGED: Devices = Devices {
        listed: true,
        changed: true,
    };

    /// mpv gave the track up, or audio was turned off.
    fn gave_up() -> bool {
        true
    }
    fn off() -> bool {
        false
    }

    fn back(track: i64, attempt: u32) -> Output {
        Output::Back { track, attempt }
    }

    #[test]
    fn the_track_comes_back_with_a_device() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let plays = audio(Some(2), Some(2), Some("wasapi"));
        assert_eq!(watch.audio(plays, gave_up, start), None);
        // The output goes first, then the track, while `aid` stays.
        let tries = audio(Some(2), Some(2), None);
        assert_eq!(watch.audio(tries, gave_up, at(start, 10)), None);
        let gone = audio(None, Some(2), None);
        assert_eq!(
            watch.audio(gone, gave_up, at(start, 20)),
            Some(Output::Lost)
        );
        assert_eq!(watch.audio(gone, gave_up, at(start, 30)), None);
        assert!(!watch.due(at(start, 1000)));
        assert!(watch.due(at(start, 2020)));
        assert_eq!(watch.devices(EMPTY, Some(FILE), at(start, 2020)), None);
        assert!(!watch.due(at(start, 3000)));
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, 70_000)),
            Some(back(2, 1))
        );
        // It plays again: nothing is left to try.
        assert_eq!(watch.audio(plays, gave_up, at(start, 70_050)), None);
        assert!(!watch.waits());
        assert!(!watch.due(at(start, 200_000)));
        assert_eq!(watch.devices(CHANGED, Some(FILE), at(start, 200_000)), None);
    }

    #[test]
    fn a_second_loss_in_the_file_is_one_too() {
        // The owner's log of 2026-12-21: RVP's own try asked for the track
        // by its number, so the next loss takes `aid` with it.
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), gave_up, start);
        watch.audio(audio(None, Some(1), None), gave_up, at(start, 10));
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, 20)),
            Some(back(1, 1))
        );
        watch.audio(
            audio(Some(1), Some(1), Some("wasapi")),
            gave_up,
            at(start, 60),
        );
        assert_eq!(
            watch.audio(audio(None, None, None), gave_up, at(start, 9000)),
            Some(Output::Lost)
        );
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, 9010)),
            Some(back(1, 1))
        );
    }

    #[test]
    fn a_device_that_does_not_open_yet_is_tried_again_later() {
        let start = Instant::now();
        let mut watch = Watch::default();
        assert_eq!(
            watch.audio(audio(None, Some(1), None), gave_up, start),
            Some(Output::Lost)
        );
        // Listed at once, but it does not open: mpv drops the track again.
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, 2)),
            Some(back(1, 1))
        );
        let tries = audio(Some(1), Some(1), None);
        assert_eq!(watch.audio(tries, gave_up, at(start, 3)), None);
        // No new loss to tell.
        let gone = audio(None, None, None);
        assert_eq!(watch.audio(gone, gave_up, at(start, 18)), None);
        // The waits double: 2, 4, 8, 16 then 32 s, and stay there.
        let mut now = 2;
        for (attempt, wait) in [
            (2, 2000),
            (3, 4000),
            (4, 8000),
            (5, 16_000),
            (6, 32_000),
            (7, 32_000),
        ] {
            assert!(!watch.due(at(start, now + wait - 1)), "attempt {attempt}");
            assert!(watch.due(at(start, now + wait)), "attempt {attempt}");
            now += wait;
            assert_eq!(
                watch.devices(LISTED, Some(FILE), at(start, now)),
                Some(back(1, attempt))
            );
        }
        // A change of the list soon after a try waits for the next read,
        // which comes RETRY after that try; a later one tries at once.
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, now + 100)),
            None
        );
        assert!(!watch.due(at(start, now + 1999)));
        assert!(watch.due(at(start, now + 2000)));
        assert_eq!(
            watch.devices(LISTED, Some(FILE), at(start, now + 2000)),
            Some(back(1, 8))
        );
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, now + 4500)),
            Some(back(1, 9))
        );
    }

    #[test]
    fn a_pause_ends_the_tries_until_something_changes() {
        // The owner's log of 2026-12-27: 281 tries in one pause.
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), gave_up, start);
        assert_eq!(watch.pause_changed(true, at(start, 1000)), None);
        watch.audio(audio(None, Some(1), None), gave_up, at(start, 2000));
        let mut now = 2000;
        let mut tries = 0;
        let mut waits_through = |watch: &mut Watch, until: u64| {
            let mut found = 0;
            while now < until {
                now += 1000;
                if watch.due(at(start, now))
                    && watch.devices(LISTED, Some(FILE), at(start, now)).is_some()
                {
                    found += 1;
                }
            }
            found
        };
        tries += waits_through(&mut watch, 10_000_000);
        assert_eq!(tries, TRIES);
        // The list is still read: a device that comes is tried at once.
        assert!(!watch.differs(Some("[1]")), "the first list read");
        assert!(!watch.differs(Some("[1]")));
        assert!(watch.differs(Some("[1,2]")));
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, 10_005_000)),
            Some(back(1, TRIES + 1))
        );
        tries = waits_through(&mut watch, 20_000_000);
        assert_eq!(tries, TRIES - 1);
        // Playback goes on: tried within RETRY, and then for as long as it
        // plays.
        assert_eq!(watch.pause_changed(false, at(start, 20_000_500)), None);
        assert!(watch.due(at(start, 20_002_500)));
        tries = waits_through(&mut watch, 21_000_000);
        assert!(tries > 2 * TRIES, "{tries}");
    }

    #[test]
    fn a_drivers_own_name_is_no_device_on_windows() {
        let list = r#"[{"name":"auto","description":"Autoselect device"},{"name":"openal","description":"Default (openal)"}]"#;
        assert!(!names_device(list, true));
        assert!(names_device(list, false));
        let list = r#"[{"name":"auto"},{"name":"wasapi/{0ee5}","description":"BenQ LCD"},{"name":"openal"}]"#;
        assert!(names_device(list, true));
        assert!(!names_device(r#"[{"name":"auto"}]"#, false));
    }

    #[test]
    fn a_song_waits_only_for_an_output() {
        let start = Instant::now();
        let mut watch = Watch::default();
        // Nothing is known of the outputs yet: tried for half a minute.
        assert!(watch.may_wait());
        watch.song_waits(1, FILE, start);
        let mut now = start;
        let tries = |watch: &mut Watch, now: &mut Instant, count: u32| {
            for _ in 0..count {
                assert!(watch.may_wait());
                *now += RETRY_MOST;
                assert!(watch.devices(LISTED, Some(FILE), *now).is_some());
            }
        };
        tries(&mut watch, &mut now, DOUBTS);
        // The last try had its time; not while playback is paused.
        watch.pause_changed(true, now);
        tries(&mut watch, &mut now, 1);
        assert!(watch.may_wait());
        watch.goes_on(now);
        assert_eq!(watch.devices(LISTED, Some(FILE), now + RETRY), None);
        assert!(!watch.may_wait(), "its decoder is to blame");
        // One that sounded waits, however long.
        watch.start_file();
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), gave_up, now);
        watch.audio(audio(None, None, None), gave_up, now);
        tries(&mut watch, &mut now, 2 * DOUBTS_GONE);
        assert!(watch.may_wait());
        // So does the next, which never had an output to sound with, but
        // not for good.
        watch.start_file();
        assert!(watch.may_wait());
        watch.start_file();
        watch.song_waits(1, FILE, now);
        tries(&mut watch, &mut now, DOUBTS_GONE);
        assert!(watch.may_wait());
        assert!(!watch.due(now) && watch.due(now + RETRY));
        assert_eq!(watch.devices(LISTED, Some(FILE), now + RETRY), None);
        assert!(!watch.may_wait());
        // After one that sounded a silent one is damaged; the next silent
        // one is not known to be.
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), gave_up, now);
        watch.start_file();
        assert!(!watch.may_wait());
        watch.start_file();
        assert!(watch.may_wait());
        // Nor after a stop or a long pause.
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), gave_up, now);
        watch.outputs_unsure();
        watch.start_file();
        assert!(watch.may_wait());
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), gave_up, now);
        watch.pause_changed(true, now);
        watch.goes_on(now + IDLE);
        watch.start_file();
        assert!(watch.may_wait());
    }

    #[test]
    fn play_tries_a_lost_track_at_once() {
        let start = Instant::now();
        let mut watch = Watch::default();
        assert_eq!(watch.try_now(start), None);
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), gave_up, start);
        assert_eq!(watch.try_now(start), None, "nothing is lost");
        watch.pause_changed(true, start);
        watch.audio(audio(None, Some(1), None), gave_up, start);
        let mut now = start;
        for attempt in 1..=TRIES {
            now += RETRY_MOST;
            assert_eq!(
                watch.devices(LISTED, Some(FILE), now),
                Some(back(1, attempt))
            );
        }
        now += RETRY_MOST;
        assert_eq!(watch.devices(LISTED, Some(FILE), now), None);
        assert_eq!(watch.try_now(now), Some(back(1, TRIES + 1)));
        assert!(!watch.due(now));
        now += RETRY;
        assert!(watch.due(now));
        assert_eq!(
            watch.devices(LISTED, Some(FILE), now),
            Some(back(1, TRIES + 2))
        );
    }

    #[test]
    fn audio_turned_off_stays_off() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), off, start);
        assert_eq!(
            watch.audio(audio(None, None, None), off, at(start, 10)),
            None
        );
        assert!(!watch.waits());
        assert_eq!(watch.devices(CHANGED, Some(FILE), at(start, 5000)), None);
        // Turned off while the track waits for a device.
        watch.audio(audio(None, Some(1), None), gave_up, at(start, 6000));
        assert!(watch.waits());
        watch.turned_off();
        assert_eq!(watch.devices(CHANGED, Some(FILE), at(start, 9000)), None);
    }

    #[test]
    fn the_track_chosen_last_comes_back() {
        let start = Instant::now();
        let mut watch = Watch::default();
        // A file starts with no device: RVP selects the remembered track,
        // and what mpv reports still names the one mpv chose.
        watch.chosen(3);
        watch.audio(audio(Some(1), Some(1), None), gave_up, start);
        assert_eq!(
            watch.audio(audio(None, None, None), gave_up, at(start, 10)),
            Some(Output::Lost)
        );
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, 20)),
            Some(back(3, 1))
        );
        // Another one while it waits.
        watch.chosen(2);
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, 3000)),
            Some(back(2, 2))
        );
        // Heard: from now on the track that plays counts (a controller's
        // script changes it without RVP).
        watch.audio(
            audio(Some(2), Some(2), Some("wasapi")),
            gave_up,
            at(start, 3100),
        );
        watch.audio(
            audio(Some(4), Some(4), Some("wasapi")),
            gave_up,
            at(start, 4000),
        );
        watch.audio(audio(None, None, None), gave_up, at(start, 5000));
        assert_eq!(
            watch.devices(CHANGED, Some(FILE), at(start, 5010)),
            Some(back(4, 1))
        );
    }

    #[test]
    fn a_file_that_does_not_start_for_want_of_an_output_is_stuck() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let waits = audio(Some(1), Some(1), None);
        watch.audio(waits, gave_up, start);
        watch.audio(waits, gave_up, at(start, 500));
        assert_eq!(watch.stuck(|| true, at(start, 1999)), None);
        // No sound decoded yet: a slow source.
        assert_eq!(watch.stuck(|| false, at(start, 2000)), None);
        assert_eq!(watch.stuck(|| true, at(start, 3999)), None);
        let stuck = Some(Output::Stuck { track: 1 });
        assert_eq!(watch.stuck(|| true, at(start, 4000)), stuck);
        assert_eq!(watch.stuck(|| true, at(start, 4001)), None);
        // It starts.
        let plays = audio(Some(1), Some(1), Some("wasapi"));
        watch.audio(plays, gave_up, at(start, 4100));
        assert_eq!(watch.stuck(|| true, at(start, 9000)), None);
        // Once a file plays, a track without an output is no such wait: it
        // opens one or is given up.
        assert!(watch.first_restart());
        watch.audio(waits, gave_up, at(start, 9000));
        assert_eq!(watch.stuck(|| true, at(start, 20_000)), None);
    }

    #[test]
    fn an_output_that_stays_is_no_loss() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.audio(audio(Some(1), Some(1), Some("wasapi")), gave_up, start);
        // The end of a file: the track goes, the output stays.
        assert_eq!(
            watch.audio(audio(None, Some(1), Some("wasapi")), gave_up, at(start, 10)),
            None
        );
        assert!(!watch.waits());
    }

    #[test]
    fn a_new_file_or_another_file_forgets_the_track() {
        let start = Instant::now();
        let mut watch = Watch::default();
        assert!(watch.first_restart());
        assert!(!watch.first_restart());
        watch.audio(audio(None, Some(1), None), gave_up, start);
        watch.start_file();
        assert!(!watch.waits());
        assert!(watch.first_restart());
        // No track of this file is known: nothing to bring back.
        assert_eq!(
            watch.audio(audio(None, None, None), gave_up, at(start, 5000)),
            None
        );
        watch.audio(audio(None, Some(1), None), gave_up, at(start, 6000));
        assert_eq!(
            watch.devices(CHANGED, Some("/films/two.mkv"), at(start, 9000)),
            None
        );
        assert!(!watch.waits());
        watch.audio(audio(None, Some(1), None), gave_up, at(start, 21_000));
        assert_eq!(watch.devices(CHANGED, None, at(start, 24_000)), None);
    }

    #[test]
    fn only_a_named_device_counts() {
        assert!(!has_device(
            r#"[{"name":"auto","description":"Autoselect device"}]"#
        ));
        assert!(has_device(
            r#"[{"name":"auto"},{"name":"wasapi/{21d366cf}","description":"Speakers"}]"#
        ));
        assert!(!has_device(""));
        assert!(!has_device("[]"));
    }

    #[test]
    fn a_long_pause_opens_the_output_again() {
        let start = Instant::now();
        let long = |millis: u64| at(start, millis);
        let plays = audio(Some(1), None, Some("wasapi"));
        let mut watch = Watch::default();
        watch.audio(plays, gave_up, start);
        // Paused as the file starts: nothing until it has started.
        assert_eq!(watch.pause_changed(true, start), None);
        assert_eq!(watch.goes_on(long(9000)), None);
        assert!(watch.first_restart());

        assert_eq!(watch.pause_changed(true, long(10_000)), None);
        // Reported again: the pause is as long as it is.
        assert_eq!(watch.pause_changed(true, long(14_000)), None);
        assert_eq!(watch.goes_on(long(15_000)), Some(IDLE));
        // mpv's own report of it comes after.
        assert_eq!(watch.pause_changed(false, long(15_010)), None);

        // A short one, and one that ended by itself.
        assert_eq!(watch.pause_changed(true, long(20_000)), None);
        assert_eq!(watch.pause_changed(false, long(24_000)), None);
        assert_eq!(watch.pause_changed(true, long(30_000)), None);
        assert_eq!(
            watch.pause_changed(false, long(40_000)),
            Some(Duration::from_secs(10))
        );
    }

    #[test]
    fn a_pause_goes_on_into_the_next_file() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.first_restart();
        watch.pause_changed(true, start);
        // The next file, paused too.
        watch.start_file();
        watch.first_restart();
        assert_eq!(watch.goes_on(at(start, 6000)), Some(Duration::from_secs(6)));
    }

    #[test]
    fn a_lost_track_is_tried_soon_after_a_pause() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.audio(audio(Some(1), None, Some("wasapi")), gave_up, start);
        watch.first_restart();
        watch.pause_changed(true, start);
        watch.audio(audio(None, None, None), gave_up, start);
        let mut now = start;
        for _ in 0..5 {
            while !watch.due(now) {
                now += Duration::from_secs(1);
            }
            assert_eq!(watch.devices(EMPTY, Some(FILE), now), None);
        }
        let played = now + RETRY;
        assert!(!watch.due(played), "the reads are far apart by now");
        assert_eq!(watch.goes_on(played), None);
        assert!(watch.due(played));
    }
}
