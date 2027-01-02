//! Writes the instrument into the folder of packs that every app of the suite shares, where
//! Echea finds it.

use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
};

use fq_format::pack::{self, OwnZone, PackError};
use fq_media::{LongAudio, Samples};
use fq_model::{Recording, SoundFile};

use crate::instrument::Row;

#[cfg(test)]
mod tests;

/// The longest name of an instrument, in characters.
const LONGEST_NAME: usize = 100;

/// One recording as it goes into the pack.
struct Part {
    audio: std::sync::Arc<LongAudio>,
    range: (usize, usize),
    key: u8,
    soft: bool,
    cents: f32,
    gain: f32,
}

/// What to write, taken from the instrument while it may still change.
pub struct Publication {
    folder: PathBuf,
    id: String,
    name: String,
    group: String,
    parts: Vec<Part>,
}

impl Publication {
    /// `rows` in the order that Echea is to get them.
    pub fn new<'a>(
        folder: &Path,
        id: &str,
        name: &str,
        group: &str,
        rows: impl Iterator<Item = &'a Row>,
    ) -> Result<Self, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give it a name first.".into());
        }
        if name.chars().count() > LONGEST_NAME || !SoundFile::is_good_name(name) {
            return Err("That name is too long, or has a character that cannot be used.".into());
        }
        let parts: Vec<_> = rows
            .map(|row| Part {
                audio: std::sync::Arc::clone(&row.item.audio),
                range: (row.cut.start as usize, row.cut.end as usize),
                key: row.placed.key,
                soft: row.placed.soft,
                cents: (row.placed.cents - row.edit.tuning)
                    .clamp(-Recording::MOST_CENTS, Recording::MOST_CENTS),
                gain: row.edit.gain_db,
            })
            .collect();
        if parts.is_empty() {
            return Err("There is nothing to add yet.".into());
        }
        Ok(Self {
            folder: folder.to_owned(),
            id: id.to_owned(),
            name: name.into(),
            group: group.into(),
            parts,
        })
    }

    /// Writes it. Takes a while, and waits while another app changes the packs.
    pub fn write(self) -> Result<(), String> {
        // Echea takes a name to be one instrument.
        let others = pack::installed(&self.folder);
        let mut others = others.iter().filter(|pack| pack.id != self.id);
        if others.any(|pack| pack.instruments.iter().any(|one| one.name == self.name)) {
            return Err(format!(
                "There is already an instrument called “{}”. Choose another name.",
                self.name
            ));
        }
        let size: u64 = self.parts.iter().map(Part::size).sum();
        if size > pack::MOST_BYTES {
            return Err(format!(
                "This is more sound than Echea can take at once, which is {} MB.",
                pack::MOST_BYTES >> 20
            ));
        }
        let zones = self.parts.iter().map(Part::zone);
        let zones: io::Result<Vec<_>> = zones.collect();
        let zones = zones.map_err(|error| why(error.kind()))?;
        let added = pack::install_own(
            &self.folder,
            &self.id,
            &self.name,
            &self.group,
            zones,
            |bytes| {
                let audio = fq_media::read(bytes).ok()?;
                Some((audio.sample_rate, audio.left.len() as u64))
            },
        );
        added.map(drop).map_err(|error| match error {
            PackError::Damaged => "It could not be added. Nothing changed.".into(),
            PackError::NotKept(kind) => why(kind),
        })
    }

    /// Writes it on a thread of its own, and calls `done` with how it went.
    pub fn start(self) -> Receiver<Result<(), String>> {
        let (sender, result) = mpsc::channel();
        let work = move || {
            // Nobody listens if the app is closing.
            let _ = sender.send(self.write());
        };
        // If there is no thread, the sender is gone, which the receiver sees.
        let _ = thread::Builder::new()
            .name("fq-maker-publish".into())
            .spawn(work);
        result
    }
}

fn why(kind: io::ErrorKind) -> String {
    match kind {
        io::ErrorKind::StorageFull => "The disk is full. Nothing changed.".into(),
        kind => format!("It could not be added: {kind}. Nothing changed."),
    }
}

impl Part {
    /// About how many bytes its file has.
    fn size(&self) -> u64 {
        let sample = match self.audio.left {
            Samples::Whole(_) => 2,
            Samples::Decimal(_) => 4,
        };
        let channels = if self.audio.right.is_some() { 2 } else { 1 };
        (self.range.1 - self.range.0) as u64 * sample * channels
    }

    /// Its samples as they are, so that Echea plays exactly what is played here.
    fn zone(&self) -> io::Result<OwnZone> {
        let (start, end) = self.range;
        let rate = self.audio.sample_rate;
        let mut sound = Vec::new();
        match (&self.audio.left, &self.audio.right) {
            (Samples::Whole(left), right) => {
                let right = match right {
                    Some(Samples::Whole(right)) => Some(&right[start..end]),
                    // Both sides are always stored in the same way.
                    _ => None,
                };
                fq_format::wav::write_16_bits(&mut sound, rate, &left[start..end], right)?;
            }
            (Samples::Decimal(left), right) => {
                let right = match right {
                    Some(Samples::Decimal(right)) => Some(&right[start..end]),
                    _ => None,
                };
                fq_format::wav::write_decimals(&mut sound, rate, &left[start..end], right)?;
            }
        }
        Ok(OwnZone {
            sound,
            key: self.key,
            soft: self.soft,
            cents: self.cents,
            gain: self.gain,
        })
    }
}
