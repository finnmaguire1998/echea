//! A short phrase that a [`Player`] plays by itself, so that a sound can be heard before it is
//! used. It counts its own samples, so it works whatever the song does.
//!
//! [`Player`]: crate::player::Player

use crate::device::NoteKey;

/// How many notes of a phrase can sound at once.
const MOST_AT_ONCE: usize = 8;

/// A note in a [`Phrase`]. Times are in steps from its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhraseNote {
    /// A MIDI pitch from 0 to 127.
    pub pitch: u8,
    /// A MIDI velocity from 1 to 127.
    pub velocity: u8,
    pub start: u32,
    pub length: u32,
}

impl PhraseNote {
    const fn end(&self) -> u32 {
        self.start + self.length
    }
}

/// A few notes that are part of the program, so that nobody ever has to free them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phrase {
    notes: &'static [PhraseNote],
    steps: u32,
}

impl Phrase {
    /// `notes` must be in the order that they start in. Those that start together do so in
    /// this order, so a sound that plays one note at a time keeps the last of them.
    ///
    /// # Panics
    ///
    /// Panics if a note is not in order, is not a real one, does not end within `steps`, or
    /// sounds together with more than seven others. For a constant, that stops the build.
    pub const fn new(notes: &'static [PhraseNote], steps: u32) -> Self {
        let mut place = 0;
        while place < notes.len() {
            let note = notes[place];
            assert!(note.pitch < 128, "a pitch is at most 127");
            assert!(note.velocity > 0 && note.velocity < 128, "a real velocity");
            assert!(note.length > 0, "a note lasts a while");
            assert!(note.end() <= steps, "a note ends within its phrase");
            let (mut other, mut together) = (0, 1);
            while other < place {
                assert!(notes[other].start <= note.start, "notes are in order");
                if notes[other].end() > note.start {
                    together += 1;
                }
                other += 1;
            }
            assert!(together <= MOST_AT_ONCE, "too many notes at once");
            place += 1;
        }
        Self { notes, steps }
    }

    pub fn notes(&self) -> &'static [PhraseNote] {
        self.notes
    }

    /// How long it lasts.
    pub fn steps(&self) -> u32 {
        self.steps
    }
}

/// How far a phrase has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhrasePlace {
    /// The place in [`Phrase::notes`] of the first note that has not started. After the last
    /// one, this is how many there are.
    pub next: usize,
    /// It has played to its end. It has not if it was stopped before that.
    pub ended: bool,
}

/// What one number says about a phrase, so that the audio thread can publish all of it at
/// once: which phrase it is, then whether it ended, and then its next note.
pub(crate) fn news(id: u32, place: PhrasePlace) -> u64 {
    let next = u32::try_from(place.next).unwrap_or(u32::MAX) & !ENDED;
    let ended = if place.ended { ENDED } else { 0 };
    u64::from(id) << 32 | u64::from(next | ended)
}

/// The other way around, unless it is about another phrase.
pub(crate) fn read_news(news: u64, id: u32) -> Option<PhrasePlace> {
    let place = news as u32;
    (news >> 32 == u64::from(id)).then_some(PhrasePlace {
        next: (place & !ENDED) as usize,
        ended: place & ENDED != 0,
    })
}

const ENDED: u32 = 1 << 31;

/// What a [`Phrasing`] needs on this sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Due {
    End(NoteKey),
    /// Tell [`Phrasing::hold`] its key.
    Start(PhraseNote),
    /// Nothing for this many samples, which is never 0.
    Nothing(usize),
    /// Every note has ended, and nothing more comes.
    Over,
}

/// A note that sounds.
#[derive(Clone, Copy)]
struct Held {
    /// Its place in the phrase.
    place: usize,
    key: NoteKey,
    end: u32,
}

/// A [`Phrase`] that is playing. Real-time safe, and dropping it frees nothing.
pub(crate) struct Phrasing {
    /// Tells it from every other that this player had.
    id: u32,
    phrase: Phrase,
    /// The first note that has not started.
    next: usize,
    held: [Option<Held>; MOST_AT_ONCE],
    samples_per_step: f64,
    /// Where it was, in steps, when it started or its speed last changed.
    from: f64,
    /// How many samples have gone by since.
    samples: u64,
}

impl Phrasing {
    /// Starts with this note, or after the last one if there are not so many.
    pub(crate) fn new(id: u32, phrase: Phrase, next: usize, samples_per_step: f64) -> Self {
        let start = phrase.notes.get(next).map_or(phrase.steps, |n| n.start);
        Self {
            id,
            phrase,
            next,
            held: [None; MOST_AT_ONCE],
            samples_per_step,
            from: start.into(),
            samples: 0,
        }
    }

    /// Changes its speed from this sample on.
    pub(crate) fn set_speed(&mut self, samples_per_step: f64) {
        self.from += self.samples as f64 / self.samples_per_step;
        self.samples = 0;
        self.samples_per_step = samples_per_step;
    }

    /// What this says about itself.
    pub(crate) fn news(&self, ended: bool) -> u64 {
        let next = self.next;
        news(self.id, PhrasePlace { next, ended })
    }

    /// How many samples there are until this step.
    fn wait(&self, step: u32) -> u64 {
        let at = (f64::from(step) - self.from) * self.samples_per_step;
        (at.round() as u64).saturating_sub(self.samples)
    }

    /// What happens on this sample. Ask again until this is [`Due::Nothing`] or [`Due::Over`].
    /// Notes end before others start.
    pub(crate) fn due(&mut self) -> Due {
        let mut wait = self.wait(self.phrase.steps);
        let ending = self.held.iter().flatten().map(|held| self.wait(held.end));
        if let Some(end) = ending.min() {
            if end == 0
                && let Some(key) = self.end_oldest(|phrasing, held| phrasing.wait(held.end) == 0)
            {
                return Due::End(key);
            }
            wait = wait.min(end);
        }
        if let Some(note) = self.phrase.notes.get(self.next).copied() {
            let start = self.wait(note.start);
            if start == 0 {
                self.next += 1;
                return Due::Start(note);
            }
            wait = wait.min(start);
        }
        if wait == 0 {
            return Due::Over;
        }
        Due::Nothing(usize::try_from(wait).unwrap_or(usize::MAX))
    }

    /// Remembers the note that just started, to end it in time.
    pub(crate) fn hold(&mut self, note: PhraseNote, key: NoteKey) {
        // A phrase never has more notes at once than there is room for.
        if let Some(free) = self.held.iter_mut().find(|held| held.is_none()) {
            *free = Some(Held {
                place: self.next,
                key,
                end: note.end(),
            });
        }
    }

    /// Forgets one note that sounds, which then has to end. Call this until there is none.
    /// The oldest comes first. Otherwise, a synth that plays one note at a time would slide
    /// back through the old ones as they end.
    pub(crate) fn release(&mut self) -> Option<NoteKey> {
        self.end_oldest(|_, _| true)
    }

    fn end_oldest(&mut self, which: impl Fn(&Self, &Held) -> bool) -> Option<NoteKey> {
        let held = self.held.iter().enumerate();
        let held = held.filter_map(|(slot, held)| held.as_ref().map(|held| (slot, held)));
        let ending = held.filter(|(_, held)| which(self, held));
        let (slot, _) = ending.min_by_key(|(_, held)| held.place)?;
        Some(self.held.get_mut(slot)?.take()?.key)
    }

    pub(crate) fn advance(&mut self, frames: usize) {
        self.samples = self.samples.saturating_add(frames as u64);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::device::{
        Device, DeviceDescriptor, DeviceEvent, DeviceKind, ProcessConfig, ProcessContext, Tail,
    };
    use crate::engine::tests::heap_calls;
    use crate::plan::{Node, StereoMut};
    use crate::player::{Pattern, PatternNote, Player, PlayerControls, Sounding};

    const RATE: f64 = 48_000.0;
    const BLOCKS: [usize; 5] = [1, 7, 64, 480, 4_096];
    /// The small ones take many minutes under Miri.
    fn blocks() -> impl Iterator<Item = usize> {
        BLOCKS.into_iter().skip(if cfg!(miri) { 3 } else { 0 })
    }

    /// A step at 120 beats per minute.
    const STEP: f64 = 6_000.0;

    const fn note(pitch: u8, start: u32, length: u32) -> PhraseNote {
        PhraseNote {
            pitch,
            velocity: 100,
            start,
            length,
        }
    }

    /// Two notes, a rest, a chord, and a step of silence at the end.
    const NOTES: &[PhraseNote] = &[
        note(60, 0, 1),
        note(62, 1, 2),
        note(64, 5, 2),
        note(67, 5, 2),
    ];
    const PHRASE: Phrase = Phrase::new(NOTES, 8);
    const OTHER: Phrase = Phrase::new(&[note(40, 0, 4)], 4);

    /// The sample, the pitch, and whether it starts.
    type Event = (usize, u8, bool);

    #[derive(Default)]
    struct Log {
        samples: usize,
        events: Vec<Event>,
        keys: Vec<(NoteKey, u8)>,
    }

    /// Writes down the notes that it is asked to play. It makes no list longer while blocks
    /// are made.
    struct Recorder(Arc<Mutex<Log>>);

    impl Device for Recorder {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Recorder".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {
            let mut log = self.0.lock().unwrap();
            log.events.reserve(1_000);
            log.keys.reserve(1_000);
        }

        fn process(&mut self, context: ProcessContext<'_>) {
            let mut log = self.0.lock().unwrap();
            for event in context.events {
                let at = log.samples + event.frame;
                match event.event {
                    DeviceEvent::NoteOn { key, pitch, .. } => {
                        log.keys.push((key, pitch));
                        log.events.push((at, pitch, true));
                    }
                    DeviceEvent::NoteOff { key } => {
                        let place = log.keys.iter().position(|(other, _)| *other == key);
                        let place = place.expect("a note ends once, after it starts");
                        let (_, pitch) = log.keys.remove(place);
                        log.events.push((at, pitch, false));
                    }
                    _ => {}
                }
            }
            log.samples += context.output.len();
            context.output.both(|output| output.fill(0.0));
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    struct Bench {
        player: Player,
        controls: PlayerControls,
        log: Arc<Mutex<Log>>,
    }

    impl Bench {
        fn new() -> Self {
            let log = Arc::<Mutex<Log>>::default();
            let (player, controls) = Player::new(RATE, 4_096, Box::new(Recorder(log.clone())));
            Self {
                player,
                controls,
                log,
            }
        }

        fn play(&mut self, phrase: Phrase, from: usize) {
            self.controls.play_phrase(phrase, from, STEP).unwrap();
        }

        /// Renders this many samples, and checks that the heap is never used.
        fn run(&mut self, frames: usize, block: usize) {
            let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
            let calls = heap_calls(|| {
                for (left, right) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
                    self.player.process(&[], StereoMut { left, right });
                }
            });
            assert_eq!(calls, 0);
        }

        fn events(&self) -> Vec<Event> {
            self.log.lock().unwrap().events.clone()
        }

        /// How many notes sound.
        fn held(&self) -> usize {
            self.log.lock().unwrap().keys.len()
        }

        fn place(&self) -> (usize, bool) {
            let place = self.controls.phrase_place().expect("there is a phrase");
            (place.next, place.ended)
        }
    }

    /// The whole of [`PHRASE`] from this sample on.
    fn whole(at: usize) -> Vec<Event> {
        let events = [
            (0, 60, true),
            (6_000, 60, false),
            (6_000, 62, true),
            (18_000, 62, false),
            (30_000, 64, true),
            (30_000, 67, true),
            (42_000, 64, false),
            (42_000, 67, false),
        ];
        events.map(|(sample, p, on)| (at + sample, p, on)).to_vec()
    }

    #[test]
    fn each_note_starts_and_ends_on_its_sample_in_blocks_of_any_size() {
        for block in blocks() {
            let mut bench = Bench::new();
            bench.run(1_000, block);
            bench.play(PHRASE, 0);
            bench.run(60_000, block);
            assert_eq!(bench.events(), whole(1_000), "blocks of {block}");
        }
    }

    #[test]
    fn each_note_is_within_a_sample_of_its_step_at_any_tempo() {
        for bpm in [40.0, 120.0, 133.7, 240.0] {
            for rate in [44_100.0, 48_000.0] {
                let step = rate * 60.0 / bpm / 4.0;
                let mut bench = Bench::new();
                bench.controls.play_phrase(PHRASE, 0, step).unwrap();
                bench.run((step * 9.0) as usize, 512);
                let starts = bench.events().into_iter().filter(|(.., on)| *on);
                let starts: Vec<_> = starts.map(|(at, ..)| at).collect();
                assert_eq!(starts.len(), NOTES.len());
                for (at, note) in starts.into_iter().zip(NOTES) {
                    let late = at as f64 - f64::from(note.start) * step;
                    assert!(late.abs() < 1.0, "{late} samples late at {bpm}");
                }
            }
        }
    }

    #[test]
    fn a_pause_ends_what_sounds_and_the_phrase_carries_on_with_the_next_note() {
        for block in blocks() {
            let mut bench = Bench::new();
            bench.play(PHRASE, 0);
            bench.run(10_000, block);
            assert_eq!(bench.held(), 1);
            bench.controls.stop_phrase().unwrap();
            bench.run(50_000, block);
            assert_eq!(bench.held(), 0);
            assert_eq!(bench.events()[3..], [(10_000, 62, false)]);
            assert_eq!(bench.place(), (2, false), "it has not ended");
            bench.play(PHRASE, 2);
            bench.run(30_000, block);
            let rest = [
                (60_000, 64, true),
                (60_000, 67, true),
                (72_000, 64, false),
                (72_000, 67, false),
            ];
            assert_eq!(bench.events()[4..], rest, "blocks of {block}");
            assert_eq!(bench.place(), (4, true));
        }
    }

    #[test]
    fn a_pause_in_a_chord_ends_all_of_it() {
        let mut bench = Bench::new();
        bench.play(PHRASE, 0);
        bench.run(31_000, 64);
        assert_eq!(bench.held(), 2);
        bench.controls.stop_phrase().unwrap();
        bench.run(1, 1);
        // The oldest first.
        assert_eq!(
            bench.events()[6..],
            [(31_000, 64, false), (31_000, 67, false)]
        );
        assert_eq!(bench.place(), (4, false));
    }

    #[test]
    fn a_new_phrase_replaces_the_old_one_part_way() {
        let mut bench = Bench::new();
        bench.play(PHRASE, 0);
        bench.run(10_000, 64);
        bench.play(OTHER, 0);
        assert_eq!(bench.place(), (0, false), "at once");
        bench.run(60_000, 64);
        let rest = [(10_000, 62, false), (10_000, 40, true), (34_000, 40, false)];
        assert_eq!(bench.events()[3..], rest);
        assert_eq!(bench.place(), (1, true));
    }

    #[test]
    fn the_end_is_told_once_the_phrase_is_over_and_only_for_that_phrase() {
        let mut bench = Bench::new();
        assert_eq!(bench.controls.phrase_place(), None);
        bench.play(PHRASE, 0);
        bench.run(48_000, 480);
        assert_eq!(bench.place(), (4, false), "two steps of it are silent");
        bench.run(480, 480);
        assert_eq!(bench.place(), (4, true));
        // The next one has not ended, even before the player knows of it.
        bench.play(PHRASE, 0);
        assert_eq!(bench.place(), (0, false));
        bench.run(480, 480);
        assert_eq!(bench.place(), (1, false));
        // From after the last note, there is nothing left.
        bench.play(PHRASE, 4);
        bench.run(480, 480);
        assert_eq!(bench.place(), (4, true));
        assert_eq!(bench.held(), 0);
    }

    #[test]
    fn a_change_of_tempo_moves_what_is_still_to_come() {
        let mut bench = Bench::new();
        bench.play(PHRASE, 0);
        // Two and a half steps.
        bench.run(15_000, 64);
        bench.controls.set_phrase_speed(2.0 * STEP).unwrap();
        bench.run(60_000, 64);
        let rest = [
            (21_000, 62, false),
            (45_000, 64, true),
            (45_000, 67, true),
            (69_000, 64, false),
            (69_000, 67, false),
        ];
        assert_eq!(bench.events()[3..], rest);
    }

    #[test]
    fn the_song_and_a_phrase_do_not_disturb_each_other() {
        let song = [PatternNote {
            pitch: 60,
            velocity: 100,
            start: 0,
            length: 50_000,
        }];
        let pattern = Pattern::new(&song, 100_000, None, 1.0, 24_000).unwrap();
        let mut bench = Bench::new();
        bench.controls.set_pattern(pattern).unwrap();
        bench.controls.play_from(0, Sounding::default()).unwrap();
        bench.run(1_000, 64);
        bench.play(PHRASE, 0);
        bench.run(9_000, 64);
        bench.controls.stop().unwrap();
        bench.run(60_000, 64);
        let mut expected = whole(1_000);
        expected.insert(0, (0, 60, true));
        expected.insert(4, (10_000, 60, false));
        assert_eq!(bench.events(), expected);
        assert_eq!(bench.controls.next_played().into_iter().count(), 1);
        assert_eq!(bench.controls.next_played(), None, "only that it stopped");
    }

    #[test]
    fn random_use_leaves_no_note_stuck() {
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % limit as u64) as usize
        };
        let mut bench = Bench::new();
        for _ in 0..300 {
            let speed = [1.0, 0.3, 700.0, 6_000.0][below(4)];
            match below(4) {
                0 => bench.controls.stop_phrase().unwrap(),
                1 => bench.controls.set_phrase_speed(speed).unwrap(),
                2 => bench.controls.preview(50, 100).unwrap(),
                _ => {
                    let phrase = [PHRASE, OTHER][below(2)];
                    let sent = bench.controls.play_phrase(phrase, below(6), speed);
                    sent.unwrap();
                }
            }
            bench.run(1 + below(5_000), 1 + below(300));
        }
        bench.controls.stop_phrase().unwrap();
        bench.run(13_000, 128);
        assert_eq!(bench.held(), 0);
    }

    #[test]
    #[should_panic(expected = "notes are in order")]
    fn notes_out_of_order_are_refused() {
        const WRONG: &[PhraseNote] = &[note(60, 1, 1), note(60, 0, 1)];
        Phrase::new(WRONG, 2);
    }
}
