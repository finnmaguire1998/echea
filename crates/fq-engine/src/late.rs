//! Lets a player do what its pattern does a fixed time late, so that a track can be a little
//! later or earlier than the others.
//!
//! Only the song waits here. A live note goes straight to the instrument, so holding a track
//! back never makes its keyboard slow. That is why this holds back notes and not sound, as an
//! [`Align`](crate::align::Align) does.

use std::collections::VecDeque;
use std::hint::black_box;

use crate::conductor::{Course, Span};
use crate::cue::Now;
use crate::device::{DeviceEvent, NoteKey, Transport};
use crate::player::Movement;

/// The longest that the song can be held back.
const MOST_SECONDS: f64 = 0.2;
/// How many things can wait. If there are more, the oldest come early.
pub(crate) const STEPS: usize = 1_024;
/// How often the song can jump or change in [`MOST_SECONDS`]. If it does so more often, the
/// oldest changes are forgotten.
const CHANGES: usize = 32;

/// The longest wait in samples. One more than the time itself, for someone who adds two that
/// were rounded up.
pub(crate) fn most_wait(sample_rate: f64) -> u32 {
    ((MOST_SECONDS * sample_rate).ceil() as u32).saturating_add(1)
}

/// Something that the pattern does.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Step {
    /// The start or end of a note that the note device can change.
    Key(DeviceEvent),
    /// For the instrument only.
    Direct(DeviceEvent),
    /// Moves a wheel, unless someone holds it.
    Move(Movement),
    /// Ends every note that the note device plays.
    Cut,
}

/// The tempo and the part of the song that a pattern is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Speed {
    pub span: Span,
    pub samples_per_tick: f64,
    pub ticks_per_quarter: i64,
}

/// How far the song has got at some moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Moment {
    /// `None` while stopped.
    pub course: Option<Course>,
    /// There is a count before the song.
    pub counting: bool,
    /// Without this, the time stands still.
    pub speed: Option<Speed>,
}

impl Moment {
    /// This many samples later, if nothing jumps or changes until then.
    fn later(mut self, samples: u64) -> Self {
        if let (Some(course), Some(_)) = (&mut self.course, &self.speed) {
            course.advance(usize::try_from(samples).unwrap_or(usize::MAX));
        }
        self
    }

    /// The time this many samples ago. The song must not have jumped or stopped since.
    pub(crate) fn transport(&self, ago: usize, sample_rate: f64, usual_bpm: f64) -> Transport {
        let bpm = self.speed.map_or(usual_bpm, |speed| {
            let quarter = speed.samples_per_tick * speed.ticks_per_quarter as f64;
            sample_rate * 60.0 / quarter
        });
        // The time stands still without a pattern.
        let playing = self.course.as_ref().filter(|_| !self.counting);
        let position = playing.and_then(|course| match &self.speed {
            Some(speed) => {
                let ticks = course.heard(ago, &speed.span)?;
                Some(ticks / speed.ticks_per_quarter as f64)
            }
            None => Some(0.0),
        });
        Transport {
            playing: position.is_some(),
            bpm,
            position: position.unwrap_or(0.0),
        }
    }

    /// The position this many samples ago, for the note device. Just after a jump, it can be a
    /// little before the start of the part that repeats. Otherwise, notes would depend on where
    /// the blocks begin.
    pub(crate) fn exact_position(&self, ago: usize) -> Option<f64> {
        let (course, speed) = (self.course.as_ref()?, self.speed.as_ref()?);
        Some(course.tick_ago(ago) / speed.ticks_per_quarter as f64)
    }

    /// What a cue needs to know, or `None` without a pattern.
    pub(crate) fn now(&self) -> Option<Now<'_>> {
        let speed = self.speed.as_ref()?;
        Some(Now {
            course: self.course.as_ref(),
            span: &speed.span,
            samples_per_tick: speed.samples_per_tick,
            ticks_per_quarter: speed.ticks_per_quarter,
        })
    }
}

/// What the pattern has done and nobody has heard yet, and how the song got here. Real-time
/// safe, except [`new`](Self::new).
pub(crate) struct Late {
    /// How many samples the player has played.
    time: u64,
    /// With the time at which each was done. Never longer than [`STEPS`], so that it never
    /// allocates.
    steps: VecDeque<(u64, Step)>,
    /// Each place where the song jumped or changed, with its time. Never longer than
    /// [`CHANGES`].
    changes: VecDeque<(u64, Moment)>,
    /// Changes are kept for this many samples after the next one.
    kept: u64,
}

impl Late {
    pub(crate) fn new(sample_rate: f64, max_frames: usize) -> Self {
        let mut steps = VecDeque::with_capacity(STEPS);
        // The system only finds the memory when it is first written to, which can be slow. So
        // write to it here. `black_box` stops the compiler from leaving this out.
        let nothing = Step::Key(DeviceEvent::NoteOff { key: NoteKey(0) });
        steps.extend([(0, nothing); STEPS]);
        black_box(&mut steps).clear();
        Self {
            time: 0,
            steps,
            changes: VecDeque::with_capacity(CHANGES),
            kept: u64::from(most_wait(sample_rate)).saturating_add(max_frames as u64),
        }
    }

    pub(crate) fn advance(&mut self, frames: usize) {
        self.time = self.time.saturating_add(frames as u64);
    }

    /// Remembers something that is done now. The caller must
    /// [make room](Self::take_if_full) first.
    pub(crate) fn add(&mut self, step: Step) {
        if self.steps.len() < STEPS {
            self.steps.push_back((self.time, step));
        }
    }

    /// The oldest step, if there is no room for another.
    pub(crate) fn take_if_full(&mut self) -> Option<Step> {
        if self.steps.len() < STEPS {
            return None;
        }
        self.steps.pop_front().map(|(_, step)| step)
    }

    /// The next step that is due by now, if each waits this long.
    pub(crate) fn take_due(&mut self, wait: u32) -> Option<Step> {
        let (at, step) = *self.steps.front()?;
        if at.saturating_add(wait.into()) > self.time {
            return None;
        }
        self.steps.pop_front();
        Some(step)
    }

    /// How many samples there are until the next step is due.
    pub(crate) fn next_step(&self, wait: u32) -> Option<usize> {
        let (at, _) = self.steps.front()?;
        let left = at.saturating_add(wait.into()).saturating_sub(self.time);
        usize::try_from(left).ok()
    }

    /// Remembers where the song is now, if it did not just go on from the last change. Call
    /// this after every message and every jump.
    pub(crate) fn follow(&mut self, now: Moment) {
        if let Some((at, last)) = self.changes.back_mut() {
            if last.later(self.time.saturating_sub(*at)) == now {
                return;
            }
            if *at == self.time {
                *last = now;
                return;
            }
        }
        let old = |(at, _): &(u64, Moment)| at.saturating_add(self.kept) <= self.time;
        // One that is over may still have been under way at the oldest time that counts.
        while self.changes.len() >= CHANGES || self.changes.get(1).is_some_and(old) {
            self.changes.pop_front();
        }
        self.changes.push_back((self.time, now));
    }

    /// Where the song was this many samples ago.
    pub(crate) fn before(&self, samples: u64) -> Moment {
        let past = self.time.checked_sub(samples);
        let found = past.and_then(|past| {
            let mut changes = self.changes.iter().rev();
            let (at, moment) = changes.find(|(at, _)| *at <= past)?;
            Some(moment.later(past.saturating_sub(*at)))
        });
        // Before the first, the song was stopped.
        found.unwrap_or_else(|| Moment {
            speed: self.changes.front().and_then(|(_, first)| first.speed),
            ..Moment::default()
        })
    }

    /// How many samples there are until the song, heard this late, jumps or changes. Never 0.
    pub(crate) fn next_change(&self, wait: u32) -> Option<usize> {
        let heard = |at: u64| at.saturating_add(wait.into());
        let mut changes = self.changes.iter().map(|(at, _)| heard(*at));
        let next = changes.find(|at| *at > self.time)?;
        usize::try_from(next.saturating_sub(self.time)).ok()
    }
}
