//! The events RVP has taken from mpv, and what RVP has asked of mpv
//! without waiting.
//!
//! mpv's core is one thread, and a call into it waits until that thread
//! looks at its queue. It does not while it works: loading a smoothing
//! script again after a seek took 50 to 234 ms and once, for a file that
//! started, 2.7 s (2026-12-29). So what the window's thread asks for as the
//! user plays, seeks and pauses is posted
//! (`mpv_command_async`, `mpv_set_property_async`): the call returns at
//! once, and mpv answers with an event.
//!
//! Two things keep that as it was with calls that wait:
//! - Order. mpv runs what is posted in its order, but lets a call that waits
//!   go before all of it. So such a call first waits for the answers
//!   (`Engine::settle`), and keeps the events that come meanwhile here for
//!   the next drain. `mpv_wait_async_requests` is not used for that: it
//!   also waits for mpv's own reads of the observed properties, and nobody
//!   wakes it when they bring no change.
//! - The place. mpv answers a move (a seek, a chapter or subtitle step)
//!   before it makes it, and what it reports of the place and the end is
//!   still from before. Where RVP knows the target, the model has it at once
//!   and the next step counts from it (`Engine::seek_known`); mpv's reports
//!   of the two are kept back here until the move is over
//!   ([`Queue::report`]). A step from a place only mpv knows waits for that
//!   too, in the caller (`Engine::place_known`).
//!
//! A move is over when mpv has said where the seek it began for the last one
//! goes, or when none is left in mpv to begin: a line that is not there
//! moves nothing, and mpv says no more about it than that the command ran.
//! It may also put a seek off until the one before shows a frame, for up to
//! 0.3 s, so no time limit tells the two apart. A mark does: behind each
//! move RVP sets a value of its own that it observes, and mpv's core reports
//! the change of such a value only after its play loop went round, which
//! begins the seek that waits unless one before it is still under way
//! (`mp_wait_events` and `execute_queued_seek`, player/playloop.c). In that
//! case mpv's `playback-restart` is still to come, and a second mark behind
//! it decides ([`Queue::restarted`]). A source that stalls keeps that away
//! for long, but not the seek that waits: a mark RVP sets once those 0.3 s
//! are over decides as well ([`Queue::look_again`]). The place is told by a mark too, one
//! behind mpv's `seek` ([`Queue::sought`]): mpv reports the place in the
//! same round, but only if it is not the one it reported last, and the
//! model may have had another since.
//!
//! So no move stays under way for good: mpv sends the mark's change (or
//! refuses the mark), and a seek or a file's start that has begun ends with
//! `playback-restart` or the file's end. Each of these wakes RVP, paused or
//! not; the timer that looks again only makes a stalled source's moves end
//! sooner.
//!
//! A file that loaded is reported once mpv has answered what RVP wants to
//! know of it first ([`FIRST_VALUES`]): mpv loads the filters' scripts
//! right after its `file-loaded`, and a call that waits would stand still
//! that long. Everything mpv reports meanwhile keeps its place behind.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use crate::engine::{EndReason, EngineEvent};
use crate::model::{Changes, PropertyId, Value};

/// What a file's handling reads of mpv as it starts, as text.
pub const FIRST_VALUES: [&str; 11] = [
    "path",
    "track-list",
    "chapter-list",
    "duration",
    "metadata/by-key/title",
    "current-tracks/audio/codec",
    "current-tracks/audio/demux-channels",
    "current-tracks/audio/demux-channel-count",
    "current-tracks/audio/demux-samplerate",
    "current-tracks/video/codec",
    "current-tracks/video/albumart",
];

/// The longest mpv puts a seek off for the one before (0.3 s), and some.
const PUT_OFF: Duration = Duration::from_millis(350);

/// How a posted command moves playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Move {
    /// To a time the model has already.
    Known,
    /// As [`Move::Known`], but mpv has the place as a fraction of the file:
    /// it leaves out a relative seek behind that.
    Fraction,
    /// By chapters, which mpv adds up.
    Chapters,
    /// To a place only mpv knows.
    Unknown,
}

/// What an answer of mpv's belongs to.
#[derive(Debug, Clone)]
pub(crate) enum Request {
    /// A posted command or property.
    Posted {
        name: String,
        moves: Option<Move>,
        /// The observed property it sets, which the model has already
        /// (`Engine::post_known`).
        sets: Option<PropertyId>,
    },
    /// One of [`FIRST_VALUES`] of the file with this number.
    First { file: u64, name: &'static str },
    /// The mark behind a move.
    Mark,
}

/// An event taken from mpv.
#[derive(Debug, Clone)]
pub(crate) enum Received {
    Property(PropertyId, Option<Value>),
    /// The file with this number loaded.
    Loaded(u64),
    Ended(EndReason),
    Hook(u64),
    /// See [`EngineEvent::Refused`]; `sets` as in [`Request::Posted`].
    Refused {
        request: String,
        seek: bool,
        sets: Option<PropertyId>,
        error: String,
    },
    Other(EngineEvent),
}

/// A file that loaded and is not reported yet.
#[derive(Debug, Clone, Default)]
struct File {
    /// The values still to come.
    missing: usize,
    values: BTreeMap<&'static str, String>,
    /// Another file was asked for before this one was reported.
    passed: bool,
}

/// The moves under way, from the first one posted until all are over.
#[derive(Debug, Clone, Copy)]
struct Way {
    /// How the last one moves.
    last: Move,
    /// The number of the newest mark, and whether mpv has come to it.
    mark: i64,
    marked: bool,
    /// mpv began a seek since it took the last move.
    sought: bool,
    /// Since when only a seek before the last move keeps it under way, and
    /// whether a mark was set after [`PUT_OFF`] of that.
    behind: Option<Instant>,
    looked: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Queue {
    events: VecDeque<Received>,
    requests: BTreeMap<u64, Request>,
    files: BTreeMap<u64, File>,
    way: Option<Way>,
    /// mpv seeks or starts a file, until its `playback-restart`.
    pub seeking: bool,
    /// What mpv last reported of the place and the end.
    reported: BTreeMap<PropertyId, Option<Value>>,
    /// What RVP changed in the model itself since the last drain.
    pub touched: Changes,
    marks: i64,
    /// The number of the next request or file.
    next: u64,
    /// A file is open in mpv.
    pub open: bool,
    /// mpv is shutting down.
    pub ended: bool,
}

impl Queue {
    /// Registers a request; its number is the `reply_userdata` of its
    /// answer.
    pub fn register(&mut self, request: Request) -> u64 {
        self.next += 1;
        self.requests.insert(self.next, request);
        self.next
    }

    /// mpv did not take the request.
    pub fn forget(&mut self, id: u64) {
        if let Some(Request::First { file, .. }) = self.requests.remove(&id) {
            self.answered(file, None);
        }
    }

    pub fn push(&mut self, event: Received) {
        self.events.push_back(event);
    }

    /// A file loaded: its number.
    pub fn loaded(&mut self) -> u64 {
        self.next += 1;
        let file = File {
            missing: FIRST_VALUES.len(),
            ..File::default()
        };
        self.files.insert(self.next, file);
        self.events.push_back(Received::Loaded(self.next));
        self.next
    }

    /// mpv answered request `id`: with a value of a file's first ones, or
    /// with an error, which is reported for a posted command.
    pub fn answer(&mut self, id: u64, answer: Result<Option<String>, String>) {
        match self.requests.remove(&id) {
            Some(Request::First { file, name }) => {
                self.answered(file, answer.ok().flatten().map(|value| (name, value)));
            }
            Some(Request::Posted { name, moves, sets }) => match answer {
                Ok(_) => {
                    if moves.is_some()
                        && let Some(way) = &mut self.way
                    {
                        way.sought = false;
                    }
                }
                Err(error) => self.push(Received::Refused {
                    request: name,
                    seek: moves.is_some(),
                    sets,
                    error,
                }),
            },
            // A libmpv without `user-data`: its answer has to do.
            Some(Request::Mark) if answer.is_err() => self.marked(i64::MAX),
            Some(Request::Mark) | None => {}
        }
    }

    fn answered(&mut self, file: u64, value: Option<(&'static str, String)>) {
        if let Some(file) = self.files.get_mut(&file) {
            file.missing = file.missing.saturating_sub(1);
            file.values.extend(value);
        }
    }

    /// mpv shuts down: no more answers are waited for.
    pub fn end(&mut self) {
        self.ended = true;
        for file in self.files.values_mut() {
            file.missing = 0;
        }
    }

    /// The oldest event, unless it is a file whose first values are still to
    /// come. A file that was passed over is left out.
    pub fn pop(&mut self) -> Option<Received> {
        while let Some(event) = self.events.front() {
            let Received::Loaded(number) = event else {
                break;
            };
            let file = self.files.get(number)?;
            if !file.passed {
                if file.missing > 0 {
                    return None;
                }
                break;
            }
            self.files.remove(number);
            self.events.pop_front();
        }
        self.events.pop_front()
    }

    /// The first values of the file [`Self::pop`] gave.
    pub fn values(&mut self, file: u64) -> BTreeMap<&'static str, String> {
        self.files
            .remove(&file)
            .map(|file| file.values)
            .unwrap_or_default()
    }

    /// Another file is asked for, or none: what loaded and is not reported
    /// yet never is.
    pub fn pass_over(&mut self) {
        for file in self.files.values_mut() {
            file.passed = true;
        }
    }

    /// A file loaded and is not reported yet.
    pub fn opening(&self) -> bool {
        self.files.values().any(|file| !file.passed)
    }

    fn posted(&self) -> impl Iterator<Item = (Option<Move>, Option<PropertyId>)> + '_ {
        self.requests.values().filter_map(|request| match request {
            Request::Posted { moves, sets, .. } => Some((*moves, *sets)),
            Request::First { .. } | Request::Mark => None,
        })
    }

    /// Something posted has no answer yet.
    pub fn waits(&self) -> bool {
        self.posted().next().is_some()
    }

    fn moves_asked(&self) -> bool {
        self.posted().any(|(moves, _)| moves.is_some())
    }

    /// A move was posted.
    pub fn moves(&mut self, last: Move) {
        self.way = Some(Way {
            last,
            mark: 0,
            marked: false,
            sought: false,
            behind: None,
            looked: false,
        });
    }

    /// The number of a new mark behind the moves.
    pub fn mark(&mut self) -> i64 {
        self.marks += 1;
        if let Some(way) = &mut self.way {
            way.mark = self.marks;
            way.marked = false;
        }
        self.marks
    }

    /// mpv has come to the mark with this number.
    pub fn marked(&mut self, number: i64) {
        if let Some(way) = &mut self.way {
            way.marked |= way.mark <= number;
        }
    }

    /// mpv began a seek, which leaves the file's end. True when it may be a
    /// move's: a new mark tells when mpv has said where it goes.
    pub fn sought(&mut self) -> bool {
        self.seeking = true;
        if let Some(way) = &mut self.way {
            way.sought = true;
        }
        let end = Some(Value::Flag(false));
        if self
            .reported
            .insert(PropertyId::EofReached, end.clone())
            .is_some_and(|last| last != end)
        {
            self.push(Received::Property(PropertyId::EofReached, end));
        }
        self.way.is_some()
    }

    /// mpv plays on after a seek or a start. True when a seek may still wait
    /// behind it: a new mark tells.
    pub fn restarted(&mut self) -> bool {
        self.seeking = false;
        self.way.is_some_and(|way| !way.sought)
    }

    /// A file starts, or (`false`) ended: the moves were the last one's.
    pub fn file(&mut self, starts: bool) {
        self.seeking = starts;
        self.way = None;
    }

    /// How the last of the moves under way moves.
    pub fn under_way(&self) -> Option<Move> {
        self.way.map(|way| way.last)
    }

    /// Ends the moves that are over; false when there are none. Called with
    /// everything mpv has sent taken in.
    pub fn arrive(&mut self) -> bool {
        let Some(way) = self.way else {
            return false;
        };
        if self.moves_asked() || !way.marked || (self.seeking && !way.sought && !way.looked) {
            return false;
        }
        self.way = None;
        for (id, value) in self.reported.clone() {
            self.push(Received::Property(id, value));
        }
        true
    }

    /// Whether a new mark can tell that no seek waits behind the one mpv is
    /// at: it would have begun by now.
    pub fn look_again(&mut self, now: Instant) -> bool {
        let asked = self.moves_asked();
        let Some(way) = &mut self.way else {
            return false;
        };
        if asked || !way.marked || !self.seeking || way.sought || way.looked {
            return false;
        }
        way.looked = now.duration_since(*way.behind.get_or_insert(now)) >= PUT_OFF;
        way.looked
    }

    /// mpv reported an observed property. The place and the end are of
    /// before the moves until mpv has begun the last one.
    pub fn report(&mut self, id: PropertyId, value: Option<Value>) {
        if matches!(id, PropertyId::TimePos | PropertyId::EofReached) {
            self.reported.insert(id, value.clone());
            if self.way.is_some_and(|way| !way.sought) || self.moves_asked() {
                return;
            }
        }
        // A property that is gone is, whatever RVP set.
        if value.is_none() || !self.outdated(id) {
            self.push(Received::Property(id, value));
        }
    }

    /// Whether the model has a newer value of this property than the one mpv
    /// sent now.
    fn outdated(&self, id: PropertyId) -> bool {
        self.posted().any(|(_, sets)| sets == Some(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posted(moves: Move) -> Request {
        Request::Posted {
            name: "seek".to_owned(),
            moves: Some(moves),
            sets: None,
        }
    }

    fn ask(queue: &mut Queue, file: u64) -> Vec<u64> {
        FIRST_VALUES
            .map(|name| queue.register(Request::First { file, name }))
            .to_vec()
    }

    #[test]
    fn a_loaded_file_waits_for_its_first_values_and_what_follows_waits_behind_it() {
        let mut queue = Queue::default();
        queue.push(Received::Other(EngineEvent::StartFile));
        let file = queue.loaded();
        let asked = ask(&mut queue, file);
        queue.push(Received::Other(EngineEvent::PlaybackRestart));
        assert!(matches!(
            queue.pop(),
            Some(Received::Other(EngineEvent::StartFile))
        ));
        assert!(queue.opening());
        for (index, id) in asked.iter().enumerate() {
            assert!(queue.pop().is_none(), "after {index} answers");
            queue.answer(
                *id,
                if index == 0 {
                    Ok(Some("/a.mkv".to_owned()))
                } else {
                    Err("unavailable".to_owned())
                },
            );
        }
        assert!(matches!(queue.pop(), Some(Received::Loaded(number)) if number == file));
        assert_eq!(
            queue.values(file),
            BTreeMap::from([("path", "/a.mkv".to_owned())])
        );
        assert!(!queue.opening());
        assert!(matches!(
            queue.pop(),
            Some(Received::Other(EngineEvent::PlaybackRestart))
        ));
        assert!(queue.pop().is_none());
    }

    #[test]
    fn a_file_passed_over_is_not_reported() {
        let mut queue = Queue::default();
        let first = queue.loaded();
        let asked = ask(&mut queue, first);
        queue.pass_over();
        assert!(!queue.opening());
        queue.push(Received::Ended(EndReason::Stop));
        let second = queue.loaded();
        assert!(matches!(queue.pop(), Some(Received::Ended(_))));
        // Its answers still come.
        for id in asked {
            queue.answer(id, Ok(None));
        }
        assert!(queue.pop().is_none());
        assert!(queue.opening());
        for id in ask(&mut queue, second) {
            queue.answer(id, Ok(None));
        }
        assert!(matches!(queue.pop(), Some(Received::Loaded(number)) if number == second));
    }

    #[test]
    fn mpvs_end_waits_for_no_answers() {
        let mut queue = Queue::default();
        let file = queue.loaded();
        ask(&mut queue, file);
        queue.end();
        assert!(matches!(queue.pop(), Some(Received::Loaded(_))));
    }

    /// A move as the engine posts it: its request and its mark's number.
    fn go(queue: &mut Queue, moves: Move) -> (u64, i64) {
        let id = queue.register(posted(moves));
        queue.moves(moves);
        (id, queue.mark())
    }

    fn time(seconds: f64) -> Value {
        Value::Double(seconds)
    }

    /// The places the model gets.
    fn places(queue: &mut Queue) -> Vec<f64> {
        std::iter::from_fn(|| queue.pop())
            .filter_map(|event| match event {
                Received::Property(PropertyId::TimePos, Some(Value::Double(time))) => Some(time),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_move_is_over_once_mpv_has_said_where_its_seek_goes() {
        let mut queue = Queue::default();
        assert!(!queue.arrive() && queue.under_way().is_none());
        assert!(!queue.sought(), "nobody's");
        queue.restarted();
        queue.report(PropertyId::TimePos, Some(time(1.0)));
        let (first, _) = go(&mut queue, Move::Known);
        let (second, _) = go(&mut queue, Move::Unknown);
        queue.report(PropertyId::TimePos, Some(time(1.1)));
        queue.answer(first, Ok(None));
        // The first one's.
        assert!(queue.sought());
        let mark = queue.mark();
        assert!(queue.waits() && !queue.arrive());
        queue.answer(second, Ok(None));
        assert!(!queue.waits() && !queue.arrive());
        queue.report(PropertyId::TimePos, Some(time(5.0)));
        assert_eq!(queue.under_way(), Some(Move::Unknown));
        assert_eq!(places(&mut queue), [1.0], "what comes is of the old place");
        queue.marked(mark);
        assert!(!queue.arrive(), "the second one may wait behind it");
        assert!(queue.sought());
        let mark = queue.mark();
        assert!(!queue.arrive(), "to where?");
        queue.report(PropertyId::TimePos, Some(time(9.0)));
        queue.marked(mark);
        assert!(queue.arrive() && queue.under_way().is_none());
        assert_eq!(places(&mut queue), [9.0, 9.0]);
    }

    /// mpv says nothing of the place when it is the one it reported last,
    /// whatever the model has had since.
    #[test]
    fn a_seek_to_the_place_mpv_reported_last_reaches_the_model() {
        let mut queue = Queue::default();
        queue.report(PropertyId::TimePos, Some(time(30.0)));
        assert_eq!(places(&mut queue), [30.0]);
        let (id, _) = go(&mut queue, Move::Known);
        queue.answer(id, Ok(None));
        assert!(queue.sought());
        let mark = queue.mark();
        queue.marked(mark);
        assert!(queue.arrive());
        assert_eq!(places(&mut queue), [30.0]);
    }

    #[test]
    fn a_move_that_moves_nothing_is_over_at_its_mark() {
        let mut queue = Queue::default();
        queue.report(PropertyId::TimePos, Some(time(1.0)));
        queue.report(PropertyId::EofReached, Some(Value::Flag(true)));
        let (id, _) = go(&mut queue, Move::Unknown);
        let (_, mark) = go(&mut queue, Move::Unknown);
        queue.answer(id, Err("no file".to_owned()));
        queue.marked(mark - 1);
        queue.answer(id + 1, Ok(None));
        assert!(!queue.arrive(), "an older mark says nothing");
        while queue.pop().is_some() {}
        queue.marked(mark);
        assert!(queue.arrive());
        // The model may hold the target: it gets mpv's word again.
        assert!(matches!(
            queue.pop(),
            Some(Received::Property(PropertyId::TimePos, Some(value))) if value == time(1.0)
        ));
        assert!(matches!(
            queue.pop(),
            Some(Received::Property(
                PropertyId::EofReached,
                Some(Value::Flag(true))
            ))
        ));
        assert!(queue.pop().is_none());
    }

    #[test]
    fn a_mark_while_mpv_seeks_says_nothing_until_that_seek_is_done() {
        let mut queue = Queue::default();
        queue.sought();
        let (id, mark) = go(&mut queue, Move::Unknown);
        queue.answer(id, Ok(None));
        queue.marked(mark);
        assert!(!queue.arrive(), "it may wait behind the seek");
        assert!(queue.restarted(), "a new mark is needed");
        let mark = queue.mark();
        assert!(!queue.arrive());
        queue.marked(mark);
        assert!(queue.arrive());
        assert!(!queue.restarted());
    }

    /// The source stalls: the seek before goes on for long.
    #[test]
    fn a_seek_waits_behind_another_only_so_long() {
        let mut queue = Queue::default();
        let start = Instant::now();
        queue.sought();
        assert!(!queue.look_again(start), "no move");
        let (id, mark) = go(&mut queue, Move::Unknown);
        queue.answer(id, Ok(None));
        assert!(!queue.look_again(start), "mpv has not come to it");
        queue.marked(mark);
        assert!(!queue.look_again(start) && !queue.look_again(start + PUT_OFF / 2));
        assert!(queue.look_again(start + PUT_OFF));
        let mark = queue.mark();
        assert!(!queue.arrive() && !queue.look_again(start + 3 * PUT_OFF));
        queue.marked(mark);
        assert!(queue.arrive() && queue.seeking);
        // One that waited began after all: it says where it goes.
        let (id, mark) = go(&mut queue, Move::Unknown);
        queue.answer(id, Ok(None));
        queue.marked(mark);
        assert!(!queue.look_again(start) && queue.look_again(start + PUT_OFF));
        let late = queue.mark();
        assert!(queue.sought());
        let mark = queue.mark();
        queue.marked(late);
        assert!(!queue.arrive());
        queue.marked(mark);
        assert!(queue.arrive());
    }

    #[test]
    fn a_seek_leaves_the_end_before_mpv_says_so() {
        let mut queue = Queue::default();
        queue.sought();
        assert!(queue.pop().is_none());
        queue.report(PropertyId::EofReached, Some(Value::Flag(true)));
        assert!(queue.pop().is_some());
        queue.sought();
        assert!(matches!(
            queue.pop(),
            Some(Received::Property(
                PropertyId::EofReached,
                Some(Value::Flag(false))
            ))
        ));
        assert!(queue.pop().is_none());
    }

    /// mpv's side of the moves, as far as the queue sees it. `choices`, taken
    /// bit by bit, says what it does next; after them all it goes on.
    struct Core {
        choices: u32,
        /// Posted and not run yet: a move's request, or a mark.
        posted: VecDeque<Result<u64, i64>>,
        /// A seek waits in mpv; one is under way.
        waiting: bool,
        seeking: bool,
        /// The newest mark set, and the newest reported.
        set: i64,
        told: i64,
        /// The place: the number of seeks begun.
        place: u32,
    }

    impl Core {
        fn choose(&mut self) -> bool {
            let choice = self.choices & 1 == 1;
            self.choices = self.choices >> 1 | 1 << 31;
            choice
        }

        fn idle(&self) -> bool {
            self.posted.is_empty() && !self.waiting && !self.seeking && self.told == self.set
        }

        /// What a drain finds, at any point of the pass.
        fn drain(&self, queue: &mut Queue) {
            if queue.arrive() {
                let moves_wait = self.posted.iter().any(Result::is_ok);
                assert!(!self.waiting && !moves_wait, "too early");
                let place = places(queue).pop();
                assert_eq!(place, Some(f64::from(self.place)), "an old place");
            }
        }

        /// A pass of the play loop.
        fn pass(&mut self, queue: &mut Queue) {
            if self.seeking && self.choose() {
                self.seeking = false;
                if queue.restarted() {
                    self.posted.push_back(Err(queue.mark()));
                }
                self.drain(queue);
            }
            // Behind a seek under way mpv may put the next one off.
            if self.waiting && (!self.seeking || self.choose()) {
                self.waiting = false;
                self.seeking = true;
                self.place += 1;
                if queue.sought() {
                    self.posted.push_back(Err(queue.mark()));
                }
                self.drain(queue);
            }
            queue.report(PropertyId::TimePos, Some(time(f64::from(self.place))));
            if self.told < self.set {
                self.told = self.set;
                queue.marked(self.told);
            }
            self.drain(queue);
            while let Some(posted) = self.posted.pop_front() {
                match posted {
                    Ok(id) => {
                        let refused = self.choose();
                        // A line that is not there queues no seek.
                        self.waiting |= !refused && self.choose();
                        let answer = if refused {
                            Err("refused".to_owned())
                        } else {
                            Ok(None)
                        };
                        queue.answer(id, answer);
                    }
                    Err(mark) => self.set = mark,
                }
                if self.choose() {
                    break;
                }
            }
        }
    }

    /// The invariant: whatever mpv does with the moves, they are over once
    /// it has nothing left to do, and never while a seek still waits in it.
    #[test]
    fn no_move_stays_under_way_for_good_nor_ends_too_early() {
        for choices in 0..1 << 16 {
            let mut core = Core {
                choices,
                posted: VecDeque::new(),
                waiting: false,
                seeking: false,
                set: 0,
                told: 0,
                place: 0,
            };
            core.seeking = core.choose();
            let mut queue = Queue::default();
            queue.file(core.seeking);
            let mut moves = 0;
            while moves == 0 || !core.idle() {
                if moves == 0 || (moves < 3 && core.choose()) {
                    moves += 1;
                    let (id, mark) = go(&mut queue, Move::Unknown);
                    core.posted.extend([Ok(id), Err(mark)]);
                }
                core.pass(&mut queue);
                core.drain(&mut queue);
            }
            assert!(queue.under_way().is_none(), "for good: {choices:#b}");
        }
    }

    #[test]
    fn a_refused_command_is_reported_with_its_name() {
        let mut queue = Queue::default();
        let id = queue.register(posted(Move::Known));
        queue.answer(id, Err("no file".to_owned()));
        let Some(Received::Refused {
            request,
            seek,
            sets: None,
            error,
        }) = queue.pop()
        else {
            panic!("no refusal");
        };
        assert_eq!((request.as_str(), seek), ("seek", true));
        assert_eq!(error, "no file");
    }

    #[test]
    fn a_value_from_before_rvps_own_change_is_outdated() {
        let mut queue = Queue::default();
        let id = queue.register(Request::Posted {
            name: "volume".to_owned(),
            moves: None,
            sets: Some(PropertyId::Volume),
        });
        assert!(queue.outdated(PropertyId::Volume));
        assert!(!queue.outdated(PropertyId::Mute));
        queue.answer(id, Ok(None));
        assert!(!queue.outdated(PropertyId::Volume));
    }
}
