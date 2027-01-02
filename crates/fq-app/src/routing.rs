//! Which track plays what a MIDI keyboard sends.
//!
//! Every track that a keyboard can play has a queue of its own, which only that track
//! reads. The MIDI thread puts each message in the queue of every track that should hear
//! it, as a [`Table`] says. The window writes the table, and the MIDI thread reads it without
//! ever waiting.

use std::{
    ops::RangeInclusive,
    sync::{Arc, Mutex},
};

use fq_engine::{
    live::{LiveKeeper, LiveSender, live_queues},
    player::{LiveAction, LiveKey, LiveNote},
};
use fq_model::Song;
use fq_platform::midi::MidiSourceId;

use crate::midi::{MIDI_KEYS, live_key, voice_key};

/// How many tracks can have a queue at once.
pub const SLOTS: usize = Song::MOST_TRACKS;
// A set of slots is one bit for each.
const _: () = assert!(SLOTS <= 64);

/// Every channel of a keyboard, one bit for each.
pub const EVERY_CHANNEL: u16 = u16::MAX;
const CHANNELS: u8 = 16;

/// What one track has chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub source: MidiSourceId,
    /// One bit for each channel.
    pub channels: u16,
    /// The slot of the track, as one bit.
    pub slot: u64,
}

/// Where each message goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table {
    /// The slot of the chosen track, as one bit.
    chosen: u64,
    /// Every slot that has a track, which hears the end of every note.
    used: u64,
    rules: [Option<Rule>; SLOTS],
    /// The slots of tracks whose notes are their own. See [`Router::plays_plain`].
    plain: u64,
}

impl Default for Table {
    /// Everything goes to the first slot.
    fn default() -> Self {
        Self::new(1, 1, std::iter::empty())
    }
}

impl Table {
    /// Rules past [`SLOTS`] are left out, which cannot happen with one for each track.
    pub fn new(chosen: u64, used: u64, rules: impl Iterator<Item = Rule>) -> Self {
        let mut table = Self {
            chosen,
            used: used | chosen,
            rules: [None; SLOTS],
            plain: 0,
        };
        for (place, rule) in table.rules.iter_mut().zip(rules) {
            *place = Some(rule);
            table.used |= rule.slot;
        }
        table
    }

    /// The same, where these slots have notes of their own.
    pub fn with_plain(self, plain: u64) -> Self {
        Self { plain, ..self }
    }

    /// The slots that hear this channel of a keyboard: those that chose it, or else the
    /// chosen track. Real-time safe.
    pub fn targets(&self, source: MidiSourceId, channel: u8) -> u64 {
        let channel = 1 << (channel % CHANNELS);
        let chose = |rule: &&Rule| rule.source == source && rule.channels & channel != 0;
        let rules = self.rules.iter().flatten().filter(chose);
        match rules.fold(0, |slots, rule| slots | rule.slot) {
            0 => self.chosen,
            slots => slots,
        }
    }

    /// The keys that this slot does not hear, as ranges in order. A slot that has just lost
    /// some of them must end their notes.
    pub fn deaf_to(&self, slot: u64) -> Vec<RangeInclusive<u64>> {
        // The channels that a rule names are the only ones that can differ from the rest.
        let mut named: Vec<(u64, u64, bool)> = Vec::new();
        for rule in self.rules.iter().flatten() {
            let source = rule.source;
            for channel in (0..CHANNELS).filter(|c| rule.channels & (1 << c) != 0) {
                let from = live_key(source, channel, 0).0;
                let to = voice_key(source, channel, 127, 7).0;
                let hears = self.targets(source, channel) & slot != 0;
                named.push((from, to, hears));
            }
        }
        named.sort_unstable();
        named.dedup();
        // Whatever no rule names goes to the chosen track.
        let rest_is_heard = self.chosen & slot != 0;
        let mut deaf: Vec<RangeInclusive<u64>> = Vec::new();
        let mut add = |from: u64, to: u64| match deaf.last_mut() {
            Some(last) if last.end().checked_add(1) == Some(from) => *last = *last.start()..=to,
            _ => deaf.push(from..=to),
        };
        let mut next = Some(*MIDI_KEYS.start());
        for (from, to, hears) in named {
            if let Some(next) = next.filter(|next| !rest_is_heard && *next < from) {
                add(next, from - 1);
            }
            if !hears {
                add(from, to);
            }
            next = to.checked_add(1);
        }
        if let Some(next) = next.filter(|_| !rest_is_heard) {
            add(next, *MIDI_KEYS.end());
        }
        deaf
    }
}

/// The table as the window last wrote it.
pub type Shared = Arc<Mutex<Table>>;

/// The MIDI thread's end of every queue.
pub struct Router {
    senders: Vec<LiveSender>,
    shared: Shared,
    /// The last table that was read.
    table: Table,
}

/// Makes a queue for each slot. The keepers are in the order of the slots.
pub fn queues() -> (Router, Vec<LiveKeeper>, Shared) {
    let (senders, keepers) = live_queues(SLOTS);
    let shared = Shared::default();
    // On macOS the first lock of a `Mutex` takes memory, which the MIDI thread must not.
    drop(shared.lock());
    let router = Router {
        senders,
        shared: Arc::clone(&shared),
        table: Table::default(),
    };
    (router, keepers, shared)
}

/// The keyboard and channel that a key of theirs came from. See [`voice_key`].
fn keyboard(key: LiveKey) -> (MidiSourceId, u8) {
    let source = MidiSourceId(((key.0 >> 14) as u32).cast_signed());
    (source, (key.0 >> 10) as u8 % CHANNELS)
}

impl Router {
    /// Whether what this channel of a keyboard plays goes to a track whose notes are its own,
    /// such as drums. Such a track takes no notice of playing in key. Real-time safe.
    pub fn plays_plain(&mut self, source: MidiSourceId, channel: u8) -> bool {
        self.read_table();
        self.table.targets(source, channel) & self.table.plain != 0
    }

    fn read_table(&mut self) {
        if let Ok(table) = self.shared.try_lock() {
            self.table = *table;
        }
    }

    /// Puts a message of a MIDI keyboard in the queue of each track that should hear it.
    /// Real-time safe: if the table is being written, the last one still counts.
    pub fn send(&mut self, note: LiveNote) {
        self.read_table();
        let slots = match note.action {
            // The track that heard its start may not be where the key points now. The
            // others ignore it.
            // Nor may a key's pressure: it goes where its note went.
            LiveAction::End | LiveAction::Press(_) => self.table.used,
            LiveAction::Start { .. } | LiveAction::Move(_) => {
                // See `live_key`.
                let (source, channel) = keyboard(note.key);
                self.table.targets(source, channel)
            }
        };
        for (place, sender) in self.senders.iter_mut().enumerate() {
            if slots & (1 << place) != 0 {
                sender.send(note);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use fq_engine::player::Movement;

    use super::*;

    const PIANO: MidiSourceId = MidiSourceId(7);
    const ORGAN: MidiSourceId = MidiSourceId(-1_000);

    fn rule(source: MidiSourceId, channels: u16, slot: u64) -> Rule {
        Rule {
            source,
            channels,
            slot,
        }
    }

    fn table(chosen: u64, rules: &[Rule]) -> Table {
        Table::new(chosen, chosen, rules.iter().copied())
    }

    #[test]
    fn a_keyboard_that_no_track_chose_plays_the_chosen_one() {
        let table = table(0b1, &[]);
        assert_eq!(table.targets(PIANO, 0), 0b1);
        assert_eq!(table.targets(ORGAN, 15), 0b1);
    }

    #[test]
    fn a_chosen_keyboard_plays_its_tracks_and_not_the_chosen_one() {
        let rules = [
            rule(PIANO, EVERY_CHANNEL, 0b10),
            // Two tracks choose one channel of the organ.
            rule(ORGAN, 1 << 2, 0b100),
            rule(ORGAN, 1 << 2, 0b1000),
        ];
        let table = table(0b1, &rules);
        assert_eq!(table.targets(PIANO, 9), 0b10);
        assert_eq!(table.targets(ORGAN, 2), 0b1100);
        assert_eq!(table.targets(ORGAN, 3), 0b1);
    }

    /// Whether the ranges of `deaf_to` agree with `targets` for every key of these.
    fn agrees(table: &Table, slot: u64) {
        let deaf = table.deaf_to(slot);
        for pair in deaf.windows(2) {
            assert!(pair[0].end() + 1 < *pair[1].start(), "{deaf:?}");
        }
        for source in [
            PIANO,
            ORGAN,
            MidiSourceId(0),
            MidiSourceId(-1),
            MidiSourceId(8),
        ] {
            for channel in 0..16 {
                let heard = table.targets(source, channel) & slot != 0;
                for note in [0, 127] {
                    let key = live_key(source, channel, note).0;
                    let is_deaf = deaf.iter().any(|range| range.contains(&key));
                    assert_eq!(is_deaf, !heard, "{source:?} {channel} {note} {deaf:?}");
                }
            }
        }
    }

    #[test]
    fn a_track_is_deaf_to_exactly_what_goes_elsewhere() {
        let rules = [
            rule(PIANO, EVERY_CHANNEL, 0b10),
            rule(ORGAN, 1 | 1 << 2 | 1 << 15, 0b100),
            rule(MidiSourceId(-1), EVERY_CHANNEL, 0b10),
        ];
        let table = table(0b1, &rules);
        for slot in [0b1, 0b10, 0b100, 0b1000] {
            agrees(&table, slot);
        }
        assert_eq!(table.deaf_to(0b1000), [MIDI_KEYS]);
        agrees(&Table::default(), 0b1);
        assert_eq!(Table::default().deaf_to(0b1), []);
    }

    fn note(source: MidiSourceId, channel: u8, action: LiveAction) -> LiveNote {
        LiveNote {
            key: live_key(source, channel, 60),
            time_nanos: 1,
            action,
        }
    }

    fn arrived(keepers: &mut [LiveKeeper]) -> u64 {
        keepers
            .iter_mut()
            .enumerate()
            .filter_map(|(place, keeper)| {
                // A start is the only thing that `discard` reports.
                keeper.discard().then_some(1 << place)
            })
            .sum()
    }

    #[test]
    fn each_message_goes_to_the_queues_that_the_table_names() {
        let (mut router, mut keepers, shared) = queues();
        let start = LiveAction::Start {
            pitch: 60,
            velocity: 1,
        };
        router.send(note(PIANO, 0, start));
        assert_eq!(arrived(&mut keepers), 0b1);
        *shared.lock().unwrap() = table(0b10, &[rule(ORGAN, 1 << 3, 0b100)]);
        router.send(note(PIANO, 0, start));
        assert_eq!(arrived(&mut keepers), 0b10);
        router.send(note(ORGAN, 3, start));
        assert_eq!(arrived(&mut keepers), 0b100);
        // While the table is being written, the last one counts, and nothing waits.
        let held = shared.lock().unwrap();
        router.send(note(ORGAN, 3, start));
        drop(held);
        assert_eq!(arrived(&mut keepers), 0b100);
    }

    #[test]
    fn the_end_of_a_note_reaches_every_track_and_a_movement_only_its_own() {
        let (mut router, mut keepers, shared) = queues();
        *shared.lock().unwrap() = table(0b1, &[rule(ORGAN, EVERY_CHANNEL, 0b100)]);
        let start = LiveAction::Start {
            pitch: 60,
            velocity: 1,
        };
        // A queue that is full says which ends it lost.
        for _ in 0..1_000 {
            router.send(note(PIANO, 0, start));
            router.send(note(ORGAN, 0, start));
        }
        let mut lost = |action| {
            router.send(note(ORGAN, 0, action));
            let keepers = keepers.iter_mut().enumerate();
            keepers
                .filter_map(|(place, k)| k.lost_an_end().then_some(1_u64 << place))
                .sum::<u64>()
        };
        assert_eq!(lost(LiveAction::End), 0b101);
        assert_eq!(lost(LiveAction::Move(Movement::Pedal(false))), 0b100);
    }
}
