//! The recordings that are in the instrument: where each one goes, which keys play it, and
//! the undo history. It also says what Echea would play for them.

use std::{
    cmp::Reverse,
    collections::BTreeSet,
    mem::{Discriminant, discriminant},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use fq_compiler::Sounds;
use fq_devices::recorded;
use fq_engine::sample::{self, SmallSound};
use fq_maker::{Fixed, Heard, Named, Placed};
use fq_media::{Audio, LongAudio, Samples};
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

/// The furthest that the tuning and the loudness can be moved from what was found.
pub const MOST_TUNING: f32 = 50.0;
pub const MOST_GAIN: f32 = 12.0;
/// The shortest that a recording can be cut to, in samples.
const SHORTEST: u64 = 480;

/// The longest name of a file that is kept, in characters.
const LONGEST_NAME: usize = 200;
/// How many steps can be undone.
const MOST_STEPS: usize = 100;

/// One recording that was read and is ready to play. It never changes.
#[derive(Clone)]
pub struct Item {
    /// Tells it apart from every other of the instrument.
    pub id: u64,
    /// The name of its file, without the folder.
    pub name: String,
    pub heard: Heard,
    pub named: Named,
    /// All of it, from which any part can be cut.
    pub audio: Arc<LongAudio>,
    pub sample_rate: u32,
    pub frames: u64,
    /// The highest level of each of some equal parts of it, from 0 to 1.
    pub picture: Vec<f32>,
    /// Without the silence that was found at its ends.
    pub found: Arc<Cut>,
    /// The name of the app's own copy of the file, if it could make one.
    pub stored: Option<String>,
}

impl Item {
    /// How much of an instrument's room it takes: the samples that it would have at 48,000 a
    /// second, so that the room is in minutes. A song from before may hold more of a lower
    /// rate than this allows, but a project's recordings are restored whatever their room.
    pub fn counted(&self) -> u64 {
        let rate = u64::from(self.sample_rate.clamp(1, 192_000));
        (self.frames.saturating_mul(48_000)).div_ceil(rate)
    }
}

/// The part of a recording that is played, ready for the engine.
pub struct Cut {
    /// Tells it apart from every other cut, so that the engine never takes one for another.
    number: u64,
    /// The first sample, and the one after the last.
    pub start: u64,
    pub end: u64,
    pub sound: SmallSound,
    pub loudness_db: f32,
}

impl Cut {
    /// `start` and `end` are moved inside the sound, at least [`SHORTEST`] apart. `None` if
    /// there is no sound at all.
    pub fn new(audio: &LongAudio, (start, end): (u64, u64), otherwise_db: f32) -> Option<Self> {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let frames = audio.left.len() as u64;
        let (start, end) = inside(start, end, frames);
        let (left, right) = part_of(audio, (start as usize, end as usize));
        let left = left.into_decimals();
        let right = right.map(Samples::into_decimals);
        let loudness = fq_maker::loudness_db(&left, right.as_deref(), audio.sample_rate);
        let sound = recorded::prepare(audio.sample_rate, left, right, None)?;
        Some(Self {
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            start,
            end,
            sound,
            // A part that is silent counts as the whole did.
            loudness_db: loudness.unwrap_or(otherwise_db),
        })
    }

    pub fn frames(&self) -> u64 {
        self.end - self.start
    }

    /// The name that the song has for its sound. No two are the same.
    fn file(&self) -> String {
        format!("{:016x}.wav", self.number)
    }
}

/// How long it takes to fade in or out at an end that was cut.
const FADE_SECONDS: f64 = 0.002;

/// The samples from `start` up to `end`, as the app plays them and as it gives them to Echea.
/// An end that is inside the sound fades, so that it does not click.
pub fn part_of(audio: &LongAudio, (start, end): (usize, usize)) -> (Samples, Option<Samples>) {
    let fade = (f64::from(audio.sample_rate) * FADE_SECONDS) as usize;
    let fade = fade.min((end - start) / 2);
    // Nothing at the very end.
    let level = |place: usize| place as f32 / fade as f32;
    let part = |side: &Samples| {
        let mut part = match side {
            Samples::Whole(samples) => Samples::Whole(samples[start..end].to_vec()),
            Samples::Decimal(samples) => Samples::Decimal(samples[start..end].to_vec()),
        };
        // The places to fade, each with how far it is from its end.
        let first = (0..fade).filter(|_| start > 0).map(|i| (i, i));
        let frames = match side {
            Samples::Whole(samples) => samples.len(),
            Samples::Decimal(samples) => samples.len(),
        };
        let last = (0..fade).filter(|_| end < frames);
        let last = last.map(|i| (end - start - 1 - i, i));
        for (place, from_end) in first.chain(last) {
            let level = level(from_end);
            match &mut part {
                Samples::Whole(samples) => {
                    samples[place] = (f32::from(samples[place]) * level).round() as i16;
                }
                Samples::Decimal(samples) => samples[place] *= level,
            }
        }
        part
    };
    (part(&audio.left), audio.right.as_ref().map(part))
}

fn inside(start: u64, end: u64, frames: u64) -> (u64, u64) {
    let shortest = SHORTEST.min(frames);
    let start = start.min(frames - shortest);
    (start, end.clamp(start + shortest, frames))
}

impl Item {
    /// A recording that has been heard. `None` if it has no sound.
    pub fn read(
        id: u64,
        name: String,
        heard: Heard,
        named: Named,
        audio: Audio,
        picture: Vec<f32>,
    ) -> Option<Self> {
        let sample_rate = audio.sample_rate;
        let frames = audio.left.len() as u64;
        let mut audio = audio;
        // As Echea does, a sound that is the same on both sides is kept once.
        audio.right = audio.right.filter(|right| *right != audio.left);
        let audio = audio.compact();
        let silence = (heard.sound.start as u64, heard.sound.end as u64);
        let found = Cut::new(&audio, silence, heard.loudness_db)?;
        Some(Self {
            id,
            name,
            heard,
            named,
            audio: Arc::new(audio),
            sample_rate,
            frames,
            picture,
            found: Arc::new(found),
            stored: None,
        })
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

/// What someone changed about one recording.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edit {
    pub fixed: Fixed,
    /// Someone said that the key is right.
    pub sure: bool,
    /// How much higher it plays than was found right, in hundredths of a semitone.
    pub tuning: f32,
    /// How much louder it plays, in dB.
    pub gain_db: f32,
    /// Of several at one key and strength, the one with the highest plays.
    pub picked: u64,
}

/// One change to one recording.
#[derive(Clone, Copy, Debug)]
pub enum Change {
    Key(u8),
    /// The key is right as it is.
    Confirm,
    Soft(bool),
    Tuning(f32),
    Gain(f32),
    /// The first sample to play, and the one after the last.
    Trim(u64, u64),
}

/// How far [`Instrument::even_out`] got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evened {
    All,
    /// The limit of the loudness stopped some of them.
    Limited,
    /// They were even already.
    Nothing,
}

/// A recording and what was changed about it, which the history keeps.
#[derive(Clone)]
pub struct Entry {
    pub item: Arc<Item>,
    pub edit: Edit,
    pub cut: Arc<Cut>,
}

impl Entry {
    /// A recording as it was kept.
    pub fn kept(item: Arc<Item>, edit: Edit, ends: (u64, u64)) -> Self {
        let cut = if ends == (item.found.start, item.found.end) {
            Arc::clone(&item.found)
        } else {
            let cut = Cut::new(&item.audio, ends, item.heard.loudness_db);
            cut.map_or_else(|| Arc::clone(&item.found), Arc::new)
        };
        let mut entry = Self::new(item);
        entry.edit = edit;
        entry.edit.tuning = edit.tuning.clamp(-MOST_TUNING, MOST_TUNING);
        entry.edit.gain_db = edit.gain_db.clamp(-MOST_GAIN, MOST_GAIN);
        entry.cut = cut;
        entry
    }

    fn new(item: Arc<Item>) -> Self {
        let cut = Arc::clone(&item.found);
        Self {
            item,
            edit: Edit::default(),
            cut,
        }
    }
}

/// A recording in its place.
#[derive(Clone)]
pub struct Row {
    pub item: Arc<Item>,
    pub edit: Edit,
    pub cut: Arc<Cut>,
    pub placed: Placed,
}

impl Row {
    /// How loud it plays, in dB.
    pub fn loudness_db(&self) -> f32 {
        self.cut.loudness_db + self.edit.gain_db
    }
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
    items: Vec<Entry>,
    /// By key, the loud before the soft.
    rows: Vec<Row>,
    undo: Vec<Vec<Entry>>,
    redo: Vec<Vec<Entry>>,
    /// The last step, if another change of the same kind may still join it.
    open: Option<(u64, Discriminant<Change>)>,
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
        let used: u64 = self.items.iter().map(|entry| entry.item.counted()).sum();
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
            if count > 0 && item.counted() <= frames {
                count -= 1;
                frames -= item.counted();
                fits.push(item);
            } else {
                left_out.push(item.name.clone());
            }
        }
        if !fits.is_empty() {
            let mut items = self.items.clone();
            items.extend(fits.into_iter().map(Entry::new));
            self.change_all(items);
        }
        left_out
    }

    /// Takes one out, as one step. Returns whether it was there.
    pub fn remove(&mut self, id: u64) -> bool {
        let mut items = self.items.clone();
        items.retain(|entry| entry.item.id != id);
        let found = items.len() < self.items.len();
        if found {
            self.change_all(items);
        }
        found
    }

    /// The recordings as they are now, in the order that they were added.
    pub fn entries(&self) -> &[Entry] {
        &self.items
    }

    /// Takes these as what there is, with nothing to undo.
    pub fn restore(&mut self, entries: Vec<Entry>) {
        *self = Self {
            items: entries,
            ..Self::default()
        };
        self.arrange();
    }

    /// Makes one change, as a step of its own. Returns whether anything changed.
    pub fn change(&mut self, id: u64, change: Change) -> bool {
        self.end_step();
        let changed = self.change_joined(id, change);
        self.end_step();
        changed
    }

    /// As [`change`](Self::change), but joins the step of the last change of this kind to
    /// this recording, until [`end_step`](Self::end_step). For what is dragged.
    pub fn change_joined(&mut self, id: u64, change: Change) -> bool {
        let Some(place) = self.items.iter().position(|e| e.item.id == id) else {
            return false;
        };
        let Some(row) = self.row(id).cloned() else {
            return false;
        };
        let mut entry = self.items[place].clone();
        let edit = &mut entry.edit;
        match change {
            Change::Key(key) => {
                edit.fixed.key = Some(key.min(127));
                // It stays in its row, whatever is at the new key.
                edit.fixed.soft = Some(row.placed.soft);
            }
            Change::Confirm => {
                edit.fixed.key = Some(row.placed.key);
                edit.sure = true;
            }
            Change::Soft(soft) => edit.fixed.soft = Some(soft),
            Change::Tuning(cents) => edit.tuning = cents.clamp(-MOST_TUNING, MOST_TUNING),
            Change::Gain(db) => edit.gain_db = db.clamp(-MOST_GAIN, MOST_GAIN),
            Change::Trim(start, end) => {
                let (start, end) = inside(start, end, entry.item.frames);
                if (start, end) != (entry.cut.start, entry.cut.end) {
                    let item = &entry.item;
                    let cut = Cut::new(&item.audio, (start, end), item.heard.loudness_db);
                    if let Some(cut) = cut {
                        entry.cut = Arc::new(cut);
                    }
                }
            }
        }
        let old = &self.items[place];
        if old.edit == entry.edit && Arc::ptr_eq(&old.cut, &entry.cut) {
            return false;
        }
        let mut items = self.items.clone();
        items[place] = entry;
        let step = (id, discriminant(&change));
        if self.open == Some(step) {
            self.items = items;
            self.redo.clear();
            self.arrange();
        } else {
            self.step(items);
            self.open = Some(step);
        }
        true
    }

    /// No further change joins the last step.
    pub fn end_step(&mut self) {
        self.open = None;
    }

    /// Makes the recordings of each row equally loud, as one step.
    pub fn even_out(&mut self) -> Evened {
        let mut items = self.items.clone();
        let mut limited = false;
        for soft in [false, true] {
            let row: Vec<&Row> = self.rows.iter().filter(|r| r.placed.soft == soft).collect();
            let mut levels: Vec<f32> = row.iter().map(|r| r.cut.loudness_db).collect();
            levels.sort_by(f32::total_cmp);
            let (Some(&quietest), Some(&loudest)) = (levels.first(), levels.last()) else {
                continue;
            };
            let middle = levels[levels.len() / 2];
            // A level that all can reach, if there is one, as near the middle as can be.
            let (low, high) = (loudest - MOST_GAIN, quietest + MOST_GAIN);
            let target = if low <= high {
                middle.clamp(low, high)
            } else {
                limited = true;
                middle
            };
            for row in row {
                let gain = ((target - row.cut.loudness_db) * 2.0).round() / 2.0;
                if let Some(entry) = items.iter_mut().find(|e| e.item.id == row.item.id) {
                    entry.edit.gain_db = gain.clamp(-MOST_GAIN, MOST_GAIN);
                }
            }
        }
        let same = items.iter().zip(&self.items).all(|(a, b)| a.edit == b.edit);
        if !same {
            self.change_all(items);
        }
        match (limited, same) {
            (true, _) => Evened::Limited,
            (false, true) => Evened::Nothing,
            (false, false) => Evened::All,
        }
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
        let before = std::mem::replace(&mut self.items, items);
        self.keep_picks(&before);
        self.redo.push(before);
        self.end_step();
        self.arrange();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(items) = self.redo.pop() else {
            return false;
        };
        let before = std::mem::replace(&mut self.items, items);
        self.keep_picks(&before);
        self.undo.push(before);
        self.end_step();
        self.arrange();
        true
    }

    /// Which take plays was never a step, so undo and redo leave it as it was `before`.
    fn keep_picks(&mut self, before: &[Entry]) {
        for entry in &mut self.items {
            if let Some(was) = before.iter().find(|was| was.item.id == entry.item.id) {
                entry.edit.picked = was.edit.picked;
            }
        }
    }

    fn change_all(&mut self, items: Vec<Entry>) {
        self.end_step();
        self.step(items);
    }

    fn step(&mut self, items: Vec<Entry>) {
        self.undo.push(std::mem::replace(&mut self.items, items));
        self.redo.clear();
        self.forget_old();
        self.arrange();
    }

    /// The history keeps sounds that are not in the instrument any more. If those are longer
    /// than a whole instrument can be, the oldest steps go, which frees them.
    fn forget_old(&mut self) {
        let now: BTreeSet<u64> = self.items.iter().map(|e| e.cut.number).collect();
        loop {
            let mut seen = now.clone();
            let old = self.undo.iter().flatten();
            let old = old.filter(|entry| seen.insert(entry.cut.number));
            let frames: u64 = old.map(|entry| entry.cut.frames()).sum();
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
            .map(|Entry { item, .. }| (item.heard.clone(), item.named))
            .collect();
        let fixed: Vec<_> = self.items.iter().map(|entry| entry.edit.fixed).collect();
        let placed = fq_maker::place_fixed(&heard, &fixed);
        self.rows = self
            .items
            .iter()
            .zip(placed)
            .map(|(Entry { item, edit, cut }, mut placed)| {
                placed.sure |= edit.sure;
                Row {
                    item: Arc::clone(item),
                    edit: *edit,
                    cut: Arc::clone(cut),
                    placed,
                }
            })
            .collect();
        self.rows
            .sort_by_key(|row| (row.placed.key, row.placed.soft));
    }

    /// The rows in the order that the engine gets them. Of several at one key and strength it
    /// plays the first, so the one chosen last comes first.
    pub fn playing_rows(&self) -> impl Iterator<Item = &Row> {
        let mut rows: Vec<&Row> = self.rows.iter().collect();
        rows.sort_by_key(|r| (r.placed.key, r.placed.soft, Reverse(r.edit.picked)));
        rows.into_iter()
    }

    /// Makes this the one that plays of those at its key and strength. It is kept, but is
    /// not a step that can be undone.
    pub fn prefer(&mut self, id: u64) {
        let Some(row) = self.row(id) else { return };
        let (key, soft) = (row.placed.key, row.placed.soft);
        let first = self
            .playing_rows()
            .find(|r| r.placed.key == key && r.placed.soft == soft)
            .map(|r| (r.item.id, r.edit.picked));
        let Some((first, highest)) = first else {
            return;
        };
        if first == id {
            return;
        }
        let picked = highest + 1;
        if let Some(entry) = self.items.iter_mut().find(|e| e.item.id == id) {
            entry.edit.picked = picked;
        }
        if let Some(row) = self.rows.iter_mut().find(|r| r.item.id == id) {
            row.edit.picked = picked;
        }
    }

    /// A song with one track that plays this instrument as Echea does.
    pub fn song(&self) -> Song {
        let mut song = Song::default();
        let Some(track) = song.tracks().next().map(|(id, _)| id) else {
            return song;
        };
        let recordings: Vec<_> = self
            .playing_rows()
            .map(|row @ Row { item, placed, .. }| Recording {
                sound: SoundFile {
                    file: row.cut.file(),
                    name: item.song_name(),
                    sample_rate: item.sample_rate,
                    frames: row.cut.frames(),
                },
                key: placed.key,
                keys: (0, 127),
                soft: placed.soft,
                cents: (placed.cents - row.edit.tuning)
                    .clamp(-Recording::MOST_CENTS, Recording::MOST_CENTS),
                gain_db: row.edit.gain_db,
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
            sounds.insert_recording(row.cut.file(), None, row.cut.sound.clone());
        }
        sounds
    }

    /// These as the engine gets them, for asking it which one a note plays.
    fn engine_view(rows: &[&Row]) -> Vec<sample::Recording> {
        rows.iter()
            .map(|row| sample::Recording {
                sound: row.cut.sound.clone(),
                key: row.placed.key,
                keys: (0, 127),
                soft: row.placed.soft,
                cents: row.placed.cents,
                gain: 1.0,
                plays_on: false,
            })
            .collect()
    }

    /// Which recordings these notes play, each given by its pitch and velocity.
    pub fn played_by(&self, notes: &[(u8, u8)]) -> BTreeSet<u64> {
        if notes.is_empty() {
            return BTreeSet::new();
        }
        let rows: Vec<&Row> = self.playing_rows().collect();
        let all = Self::engine_view(&rows);
        notes
            .iter()
            .filter_map(|&(pitch, velocity)| recorded::chosen(&all, pitch, velocity))
            .filter_map(|place| rows.get(place).map(|row| row.item.id))
            .collect()
    }

    /// The keys that play each row, in the order of [`rows`](Self::rows). `None` for one that
    /// no key plays.
    pub fn spans(&self) -> Vec<Option<Span>> {
        let all = Self::engine_view(&self.rows.iter().collect::<Vec<_>>());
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
