//! The recordings that are in the instrument: where each one goes, which keys play it, and
//! the undo history. It also says what Echea would play for them.

use std::{collections::BTreeSet, sync::Arc};

use fq_compiler::Sounds;
use fq_devices::recorded;
use fq_engine::sample::{self, SmallSound};
use fq_maker::{Heard, Named, Placed};
use fq_model::{Command, Instrument as Played, Recorded, Recording, Song, SoundFile};

#[cfg(test)]
mod tests;

/// How hard a click plays loud and soft. The loud one is what Echea's letters play with.
pub const LOUD: u8 = 100;
pub const SOFT: u8 = 60;

/// The most recordings of one instrument, and the most sound that a song with it can hold.
/// Echea counts a recording as half of its samples.
pub const MOST_RECORDINGS: usize = Recorded::MOST;
pub const MOST_FRAMES: u64 = 2 * Song::MOST_SOUND;

/// The longest name of a file that is kept, in characters.
const LONGEST_NAME: usize = 200;
/// How many steps can be undone.
const MOST_STEPS: usize = 100;

/// One recording that was read and is ready to play. It never changes.
pub struct Item {
    /// Tells it apart from every other that was read.
    pub id: u64,
    /// The name of its file, without the folder.
    pub name: String,
    pub heard: Heard,
    pub named: Named,
    pub sound: SmallSound,
    pub sample_rate: u32,
    pub frames: u64,
    /// The highest level of each of some equal parts of it, from 0 to 1.
    pub picture: Vec<f32>,
}

impl Item {
    /// The name that the song has for its sound. No two are the same.
    fn file(&self) -> String {
        format!("{:016x}.wav", self.id)
    }

    fn song_name(&self) -> String {
        let name = self.name.chars().filter(|c| !c.is_control());
        let name: String = name.take(LONGEST_NAME).collect();
        if name.is_empty() {
            "Recording".into()
        } else {
            name
        }
    }
}

/// A recording in its place.
#[derive(Clone)]
pub struct Row {
    pub item: Arc<Item>,
    pub placed: Placed,
}

/// The keys that a block of the map covers, and where it is among the blocks that share them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub low: u8,
    pub high: u8,
    /// Several recordings of one key and strength share its keys: this one's turn, and how
    /// many there are.
    pub share: (u8, u8),
    /// It is drawn in the row of soft recordings.
    pub soft: bool,
}

#[derive(Default)]
pub struct Instrument {
    /// In the order that they were added.
    items: Vec<Arc<Item>>,
    /// By key, the loud before the soft.
    rows: Vec<Row>,
    undo: Vec<Vec<Arc<Item>>>,
    redo: Vec<Vec<Arc<Item>>>,
}

impl Instrument {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn row(&self, id: u64) -> Option<&Row> {
        self.rows.iter().find(|row| row.item.id == id)
    }

    /// How many more recordings and samples there is room for.
    pub fn room(&self) -> (usize, u64) {
        let used: u64 = self.items.iter().map(|item| item.frames).sum();
        (
            MOST_RECORDINGS.saturating_sub(self.items.len()),
            MOST_FRAMES.saturating_sub(used),
        )
    }

    /// Adds these as one step, as far as there is room. Returns the names of those that did
    /// not fit.
    pub fn add(&mut self, new: Vec<Arc<Item>>) -> Vec<String> {
        let (mut count, mut frames) = self.room();
        let mut fits = Vec::new();
        let mut left_out = Vec::new();
        for item in new {
            if count > 0 && item.frames <= frames {
                count -= 1;
                frames -= item.frames;
                fits.push(item);
            } else {
                left_out.push(item.name.clone());
            }
        }
        if !fits.is_empty() {
            let mut items = self.items.clone();
            items.extend(fits);
            self.change(items);
        }
        left_out
    }

    /// Takes one out, as one step. Returns whether it was there.
    pub fn remove(&mut self, id: u64) -> bool {
        let mut items = self.items.clone();
        items.retain(|item| item.id != id);
        let found = items.len() < self.items.len();
        if found {
            self.change(items);
        }
        found
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(items) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.items, items));
        self.arrange();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(items) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.items, items));
        self.arrange();
        true
    }

    fn change(&mut self, items: Vec<Arc<Item>>) {
        self.undo.push(std::mem::replace(&mut self.items, items));
        self.redo.clear();
        self.forget_old();
        self.arrange();
    }

    /// The history keeps sounds that are not in the instrument any more. If those are longer
    /// than a whole instrument can be, the oldest steps go, which frees them.
    fn forget_old(&mut self) {
        let now: BTreeSet<u64> = self.items.iter().map(|item| item.id).collect();
        loop {
            let mut seen = now.clone();
            let old = self.undo.iter().flatten();
            let old = old.filter(|item| seen.insert(item.id));
            let frames: u64 = old.map(|item| item.frames).sum();
            if self.undo.len() <= MOST_STEPS && frames <= MOST_FRAMES || self.undo.is_empty() {
                break;
            }
            self.undo.remove(0);
        }
        sample::free_unused();
    }

    /// Places every recording again.
    fn arrange(&mut self) {
        let heard: Vec<_> = self
            .items
            .iter()
            .map(|item| (item.heard.clone(), item.named))
            .collect();
        let placed = fq_maker::place(&heard);
        self.rows = self
            .items
            .iter()
            .zip(placed)
            .map(|(item, placed)| Row {
                item: Arc::clone(item),
                placed,
            })
            .collect();
        self.rows
            .sort_by_key(|row| (row.placed.key, row.placed.soft));
    }

    /// The rows in the order that the engine gets them. Of several at one key and strength it
    /// plays the first, so the chosen one comes first.
    fn in_playing_order(&self, chosen: Option<u64>) -> impl Iterator<Item = &Row> {
        let first = self.rows.iter().filter(move |r| Some(r.item.id) == chosen);
        first.chain(self.rows.iter().filter(move |r| Some(r.item.id) != chosen))
    }

    /// A song with one track that plays this instrument as Echea does.
    pub fn song(&self, chosen: Option<u64>) -> Song {
        let mut song = Song::default();
        let Some(track) = song.tracks().next().map(|(id, _)| id) else {
            return song;
        };
        let recordings: Vec<_> = self
            .in_playing_order(chosen)
            .map(|Row { item, placed }| Recording {
                sound: SoundFile {
                    file: item.file(),
                    name: item.song_name(),
                    sample_rate: item.sample_rate,
                    frames: item.frames,
                },
                key: placed.key,
                keys: (0, 127),
                soft: placed.soft,
                cents: placed
                    .cents
                    .clamp(-Recording::MOST_CENTS, Recording::MOST_CENTS),
                gain_db: 0.0,
                repeat: None,
                plays_on: false,
            })
            .collect();
        let recorded = (!recordings.is_empty()).then(|| {
            Arc::new(Recorded {
                name: "New instrument".into(),
                recordings,
            })
        });
        let instrument = Played {
            kind: recorded::ID.into(),
            sound: Default::default(),
            zone: None,
            recorded,
        };
        let command = Command::SetInstrument(track, song.new_device_id(), Box::new(instrument));
        // Everything was limited to what a song can hold.
        let applied = song.apply(command);
        debug_assert!(applied.is_ok(), "{applied:?}");
        song
    }

    /// The sounds that the song plays.
    pub fn sounds(&self) -> Sounds {
        let mut sounds = Sounds::default();
        for row in &self.rows {
            sounds.insert_recording(row.item.file(), None, row.item.sound.clone());
        }
        sounds
    }

    /// The rows as the engine gets them, for asking it which one a note plays.
    fn engine_view(&self) -> Vec<sample::Recording> {
        self.rows
            .iter()
            .map(|row| sample::Recording {
                sound: row.item.sound.clone(),
                key: row.placed.key,
                keys: (0, 127),
                soft: row.placed.soft,
                cents: row.placed.cents,
                gain: 1.0,
                plays_on: false,
            })
            .collect()
    }

    /// Which recordings these notes play, each given by its pitch and velocity. `chosen` is as
    /// for [`song`](Self::song).
    pub fn played_by(&self, notes: &[(u8, u8)], chosen: Option<u64>) -> BTreeSet<u64> {
        if notes.is_empty() {
            return BTreeSet::new();
        }
        let rows: Vec<&Row> = self.in_playing_order(chosen).collect();
        let all: Vec<_> = self.engine_view();
        let order: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                let place = self.rows.iter().position(|r| r.item.id == row.item.id)?;
                all.get(place).cloned()
            })
            .collect();
        notes
            .iter()
            .filter_map(|&(pitch, velocity)| recorded::chosen(&order, pitch, velocity))
            .filter_map(|place| rows.get(place).map(|row| row.item.id))
            .collect()
    }

    /// The keys that play each row, in the order of [`rows`](Self::rows). `None` for one that
    /// no key plays.
    pub fn spans(&self) -> Vec<Option<Span>> {
        let all = self.engine_view();
        let mut spans: Vec<Option<Span>> = vec![None; all.len()];
        for velocity in [LOUD, SOFT] {
            for pitch in 0..=127 {
                let Some(place) = recorded::chosen(&all, pitch, velocity) else {
                    continue;
                };
                // A soft one that stands in for a missing loud one stays in its own row.
                if all[place].soft != (velocity == SOFT) {
                    continue;
                }
                let span = spans[place].get_or_insert(Span {
                    low: pitch,
                    high: pitch,
                    share: (0, 1),
                    soft: all[place].soft,
                });
                span.high = pitch;
            }
        }
        // Those that share a key and strength with one of these share its keys.
        for first in 0..all.len() {
            let Some(span) = spans[first] else { continue };
            if span.share != (0, 1) {
                continue;
            }
            let twins: Vec<_> = (0..all.len())
                .filter(|&i| all[i].key == all[first].key && all[i].soft == all[first].soft)
                .collect();
            let count = u8::try_from(twins.len()).unwrap_or(u8::MAX);
            for (turn, i) in twins.into_iter().enumerate() {
                let turn = u8::try_from(turn).unwrap_or(u8::MAX);
                spans[i] = Some(Span {
                    share: (turn, count),
                    ..span
                });
            }
        }
        spans
    }
}
