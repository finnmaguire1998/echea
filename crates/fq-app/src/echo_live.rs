//! Which repeats of an echo's picture are heard while the song plays.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    time::Instant,
};

use fq_model::{DeviceId, PadId, Swing, Track, TrackId};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH};

use crate::playing::{AFTER_JUMP, JUMP, Playing, Reach};

/// The part of its strength that a bar keeps while the song plays and it is not heard.
const RESTING: f32 = 0.7;

/// The notes that have gone into the echoes, on a clock that only goes on, so that their
/// repeats still come after the song jumps back to the start of the loop. The clock counts
/// nanoseconds of playing, as an echo waits for a time and not for a place in the song: a
/// new tempo changes the wait of what is already in it.
#[derive(Debug, Default)]
pub struct Sent {
    /// Where the song was at the last frame, in ticks.
    last: Option<i64>,
    clock: i64,
    /// When each note starts and ends on that clock.
    notes: Vec<[i64; 2]>,
    /// How long a tick lasted at the last frame.
    per_tick: i64,
    /// Goes up when what was on its way is forgotten.
    run: u64,
    /// The `longest` of the last frame.
    longest: i64,
}

impl Sent {
    /// Moves on to the tick `at`, where `None` means that the song is stopped. `per_tick` is
    /// how many nanoseconds a tick lasts now. `loop_range` is the loop, if it is on.
    /// `starting_in` gives where each note that starts in a stretch of the song starts and
    /// ends. `longest` is the longest time from a note to its last repeat, in nanoseconds.
    pub fn advance(
        &mut self,
        at: Option<i64>,
        per_tick: i64,
        loop_range: Option<Range<i64>>,
        longest: i64,
        mut starting_in: impl FnMut(Range<i64>) -> Vec<[i64; 2]>,
    ) -> Option<Reach> {
        let last = std::mem::replace(&mut self.last, at);
        // A note that still sounds ends later or sooner at a new tempo.
        let old = std::mem::replace(&mut self.per_tick, per_tick);
        if old != per_tick && old > 0 {
            for [_, end] in &mut self.notes {
                if *end > self.clock {
                    *end = self.clock + (*end - self.clock) / old * per_tick;
                }
            }
        }
        self.longest = longest;
        let Some(at) = at else {
            self.run += 1;
            self.notes.clear();
            return None;
        };
        // `tick` is where the song is when the clock shows `clock`.
        let mut take = |window: Range<i64>, tick: i64, clock: i64, notes: &mut Vec<[i64; 2]>| {
            let time = |place: i64| clock + (place - tick) * per_tick;
            let found = starting_in(window).into_iter();
            notes.extend(found.map(|note| note.map(time)));
        };
        let on = |last: i64| (0..=JUMP).contains(&(at - last));
        let wrapped = |last: i64| {
            let range = loop_range.clone()?;
            let (left, new) = (range.end - last, at - range.start);
            let both = (0..=JUMP).contains(&left) && (0..=JUMP).contains(&new);
            both.then_some((last, range, left + new))
        };
        let mut since = self.clock;
        match last {
            Some(last) if on(last) => {
                self.clock += (at - last) * per_tick;
                take(last + 1..at + 1, at, self.clock, &mut self.notes);
            }
            _ => {
                if let Some((last, range, ticks)) = last.and_then(wrapped) {
                    take(last + 1..range.end, last, since, &mut self.notes);
                    self.clock += ticks * per_tick;
                    take(range.start..at + 1, at, self.clock, &mut self.notes);
                } else {
                    // Nothing in between was heard.
                    self.run += 1;
                    self.notes.clear();
                    take(at - AFTER_JUMP..at + 1, at, self.clock, &mut self.notes);
                    since = self.clock - (AFTER_JUMP + 1) * per_tick;
                }
            }
        }
        self.notes.retain(|[_, end]| end + longest >= since);
        Some(Reach::new(since, self.clock))
    }
}

/// One way that a note goes round an echo: how long it waits each time, in nanoseconds, and
/// the bar of the picture that it brings, if any.
pub type Hops = Vec<(i64, Option<usize>)>;

/// A stretch of sound in an echo's memory, on the clock, which has been round this many
/// times.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    from: i64,
    to: i64,
    round: usize,
}

/// What one echo holds, and how its bars fade. It keeps a memory as the echo does, and reads
/// it as far back as the waits are now. So a new tempo or Time moves, and can repeat, what
/// is already in it, just as it does in the sound.
#[derive(Debug, Default)]
struct Card {
    playing: Playing<usize>,
    /// For each chain, what has gone into the memory.
    memory: Vec<Vec<Stretch>>,
    /// Which run of the song the memory holds.
    run: u64,
}

impl Card {
    /// Which bars are heard now. `takes` says that new notes go into this echo, and `late`
    /// is how much later Nudge makes what is heard.
    fn heard(
        &mut self,
        sent: &Sent,
        reach: Reach,
        chains: &[Hops],
        late: i64,
        takes: bool,
    ) -> BTreeSet<usize> {
        if std::mem::replace(&mut self.run, sent.run) != sent.run {
            self.memory.clear();
        }
        self.memory.resize(chains.len(), Vec::new());
        let (since, now) = (reach.since(), reach.at());
        let mut heard = BTreeSet::new();
        if sent.notes.iter().any(|[from, to]| reach.hears(*from, *to)) {
            heard.insert(0);
        }
        for (chain, memory) in chains.iter().zip(&mut self.memory) {
            let mut new = Vec::new();
            for stretch in memory.iter() {
                let Some((wait, bar)) = chain.get(stretch.round) else {
                    continue;
                };
                let (from, to) = (stretch.from + wait, stretch.to + wait);
                if reach.hears(from + late, to + late) {
                    heard.extend(*bar);
                }
                new.push(Stretch {
                    from: from.max(since),
                    to: to.min(now),
                    round: stretch.round + 1,
                });
            }
            if takes {
                new.extend(sent.notes.iter().map(|[from, to]| Stretch {
                    from: (*from).max(since),
                    to: (*to).min(now),
                    round: 0,
                }));
            }
            for stretch in new {
                let last =
                    (stretch.round < chain.len() && stretch.from < stretch.to).then_some(stretch);
                let Some(stretch) = last else { continue };
                // One that carries on from the last frame is made longer.
                let same = memory.iter_mut().rev().find(|held| {
                    held.round == stretch.round
                        && held.from <= stretch.from
                        && held.to >= stretch.from
                });
                match same {
                    Some(held) => held.to = held.to.max(stretch.to),
                    None => memory.push(stretch),
                }
            }
            // Nothing reads further back than this.
            let longest = chain.iter().map(|(wait, _)| *wait).max().unwrap_or(0);
            memory.retain(|stretch| stretch.to + longest.max(sent.longest) >= now);
        }
        heard
    }
}

/// Where each note of a track that starts in this stretch of the song starts and ends, for
/// the pitches that are `wanted`. As they are heard: with the loops and timing of their clips,
/// and the swing of the song.
pub fn starting_in(
    track: &Track,
    window: Range<i64>,
    swing: Swing,
    wanted: impl Fn(u8) -> bool,
) -> Vec<[i64; 2]> {
    let mut found = Vec::new();
    // Swing makes a note late by less than this.
    let written = window.start - TICKS_PER_QUARTER..window.end;
    for (_, clip) in track.clips() {
        let times = clip.times();
        if times.end() <= written.start || times.start >= written.end {
            continue;
        }
        let notes = clip.heard_notes();
        for pass in times.passes() {
            let end = pass.at + (pass.content.end - pass.content.start);
            if end <= written.start || pass.at >= written.end {
                continue;
            }
            for (_, note) in notes.iter().filter(|(_, note)| wanted(note.pitch)) {
                let start = note.start.max(pass.content.start);
                let length = note.end().min(pass.content.end) - start;
                // The rest of a note that began before this pass, if it is long enough.
                let shortest = if note.start < start {
                    TICKS_PER_SIXTEENTH
                } else {
                    1
                };
                let at = pass.at + (start - pass.content.start);
                let heard = swing.heard(at)..swing.heard(at + length.max(0));
                if length >= shortest && window.contains(&heard.start) {
                    found.push([heard.start, heard.end]);
                }
            }
        }
    }
    found
}

/// What the echoes on the cards show.
#[derive(Debug, Default)]
pub struct EchoLive {
    /// Whose notes these are: a track's, or one of its pads'.
    of: Option<(TrackId, Option<PadId>)>,
    pub sent: Sent,
    cards: BTreeMap<DeviceId, Card>,
    /// Changes happen at once.
    pub at_once: bool,
}

impl EchoLive {
    /// Nothing fades until the window says what may move.
    pub fn still() -> Self {
        Self {
            at_once: true,
            ..Self::default()
        }
    }

    /// Forgets what was heard if these are other notes than before.
    pub fn follow_notes_of(&mut self, of: (TrackId, Option<PadId>)) {
        if self.of.replace(of) != Some(of) {
            self.sent = Sent::default();
            self.cards.clear();
        }
    }

    pub fn forget(&mut self) {
        self.of = None;
        self.sent = Sent::default();
        self.cards.clear();
    }

    /// An echo that is switched off loses what is in it.
    pub fn empty(&mut self, device: DeviceId) {
        if let Some(card) = self.cards.get_mut(&device) {
            card.memory.clear();
        }
    }

    /// Forgets the echoes that are no longer among these, so that none is left half faded.
    pub fn keep_only(&mut self, devices: &BTreeSet<DeviceId>) {
        self.cards.retain(|device, _| devices.contains(device));
    }

    /// Fades the bars of one echo, which has these `chains`. Without a `reach`, or while
    /// it is not `heard`, its picture stays still. Returns the strength of each of its
    /// `bars`.
    #[allow(clippy::too_many_arguments)]
    pub fn strengths(
        &mut self,
        device: DeviceId,
        bars: usize,
        reach: Option<Reach>,
        (chains, late): (&[Hops], i64),
        (takes, heard): (bool, bool),
        now: Instant,
    ) -> Vec<f32> {
        let card = self.cards.entry(device).or_default();
        let sounding = reach.map(|reach| card.heard(&self.sent, reach, chains, late, takes));
        card.playing.set_at_once(self.at_once);
        card.playing
            .follow(sounding.as_ref().filter(|_| heard), now);
        (0..bars)
            .map(|bar| card.playing.strength(bar, RESTING))
            .collect()
    }

    /// Whether a bar still fades, so that another frame must follow.
    pub fn is_moving(&self) -> bool {
        self.cards.values().any(|card| card.playing.is_moving())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUARTER: i64 = TICKS_PER_QUARTER;
    /// A bar of four beats.
    const LOOP: Range<i64> = 0..4 * QUARTER;
    /// A test's ticks are 960 to a beat, to keep the numbers short.
    const UNIT: i64 = QUARTER / 960;

    /// A song with these notes, followed from tick to tick.
    struct Song {
        sent: Sent,
        card: Card,
        notes: Vec<[i64; 2]>,
        looped: bool,
    }

    impl Song {
        fn new(notes: &[[i64; 2]]) -> Self {
            Self {
                sent: Sent::default(),
                card: Card::default(),
                notes: notes
                    .iter()
                    .map(|note| note.map(|tick| tick * UNIT))
                    .collect(),
                looped: false,
            }
        }

        /// Which of the note and its repeats after 1 and 2 beats are heard here.
        fn at(&mut self, at: i64) -> Vec<usize> {
            let at = at * UNIT;
            let notes = &self.notes;
            let loop_range = self.looped.then_some(LOOP);
            let reach = self
                .sent
                .advance(Some(at), 1, loop_range, 5 * QUARTER, |window| {
                    let notes = notes.iter().filter(|[start, _]| window.contains(start));
                    notes.copied().collect()
                });
            let chains = [vec![(QUARTER, Some(1)), (QUARTER, Some(2))]];
            let heard = self
                .card
                .heard(&self.sent, reach.unwrap(), &chains, 0, true);
            heard.into_iter().collect()
        }

        /// Plays from one tick to another in steps, and says when each bar began to sound.
        fn play(&mut self, from: i64, to: i64) -> Vec<(usize, i64)> {
            let mut was = Vec::new();
            let mut began = Vec::new();
            for at in (from..=to).step_by(40) {
                let heard = self.at(at);
                let new = heard.iter().filter(|bar| !was.contains(*bar));
                began.extend(new.map(|bar| (*bar, at)));
                was = heard;
            }
            began
        }
    }

    #[test]
    fn a_note_and_each_repeat_are_heard_when_their_time_comes() {
        let mut song = Song::new(&[[960, 1_080]]);
        let began = song.play(0, 3_800);
        assert_eq!(began, [(0, 960), (1, 1_920), (2, 2_880)]);
        // As long as the note.
        assert_eq!(song.play(960, 960), [(0, 960)]);
        assert_eq!(song.at(1_040), [0]);
        assert_eq!(song.at(1_120), [0_usize; 0]);
    }

    #[test]
    fn repeats_of_the_end_of_a_loop_come_after_the_jump_back() {
        let mut song = Song::new(&[[3_360, 3_480]]);
        song.looped = true;
        assert_eq!(song.play(2_880, 3_800), [(0, 3_360)]);
        let began = song.play(0, 2_000);
        assert_eq!(began, [(1, 480), (2, 1_440)]);
    }

    #[test]
    fn a_note_just_before_the_end_of_a_loop_is_not_missed() {
        // It starts and ends between the last frame of one pass and the first of the next.
        let mut song = Song::new(&[[3_820, 3_830]]);
        song.looped = true;
        assert_eq!(song.play(3_000, 3_800), []);
        assert_eq!(song.at(20), [0]);
        assert!(song.play(60, 2_000).contains(&(1, 940)));
    }

    #[test]
    fn a_jump_forgets_what_was_on_its_way() {
        let mut song = Song::new(&[[0, 120]]);
        assert_eq!(song.play(0, 400), [(0, 0)]);
        // Where the first repeat would still be to come.
        assert_eq!(song.play(20_000, 23_000), []);
    }

    #[test]
    fn stopping_forgets_everything() {
        let mut song = Song::new(&[[0, 120]]);
        song.play(0, 400);
        assert!(
            song.sent
                .advance(None, 1, None, 0, |_| Vec::new())
                .is_none()
        );
        assert!(song.sent.notes.is_empty());
    }
}
