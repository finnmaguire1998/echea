//! Makes a sound file that has just come in ready to play: its silence is skipped, it is about
//! as loud as the other sounds, and a single clear note plays in tune.
//!
//! [`listen`] looks at the file, in the background. [`edits`] then sets only what someone can see
//! and undo, and remembers what it was, so that the card can offer the sound as it was. The
//! file itself is never changed.

use fq_media::Audio;
use fq_model::{Command, ControlId, DeviceId, Song, Zone};
use fq_ui::piano;

use crate::sound_panel::OWN_PITCH;

/// The sampler's controls, by their permanent numbers.
const VOLUME: ControlId = ControlId(1);
const FINE_TUNE: ControlId = ControlId(5);
/// Everything that this can set.
const SET: [ControlId; 3] = [VOLUME, OWN_PITCH, FINE_TUNE];

/// How loud the loudest 0.3 seconds should be, in dB, measured as [`fq_maker`] does. The
/// synth and the drum kit's kick and tom are between -24 and -20.
const LOUDNESS_DB: f32 = -22.0;
/// The level never changes by more than this, so that a quiet recording does not become loud
/// hiss.
const MOST_CHANGE_DB: f32 = 12.0;
/// The first sound is the first sample above this share of the highest one, which is 60 dB
/// under it.
const QUIET: f32 = 0.001;
/// Hiss never raises that limit above this share, which is 30 dB under the highest sample.
const MOST_HISS: f32 = 0.0316;
/// What is left before the first sound, in seconds. The sampler fades in the first 0.002
/// seconds of a sound that does not start at the start of its file.
const LEAD: f64 = 0.003;
/// What is before the start that [`fq_maker`] found is hiss, except for this much next to it,
/// which can be the soft start of the sound.
const SOFT_START: f64 = 0.02;

/// [`fq_maker`] was made for recordings of instruments, so it also hears a pitch in some drum
/// hits and chords. A single note for a person also passes these. Seconds count from the first
/// sound. Its wave repeats this well from the start, where that of a drum whose pitch falls
/// does not yet,
const REPEATS_AT_ONCE: f64 = 0.8;
/// and this well at these times, where that of a chord does not,
const REPEATS: f64 = 0.96;
const LATER: [f64; 2] = [0.1, 0.25];
/// and it has not died away by the last of them, as a short hit has.
const STILL_THERE_DB: f64 = -30.0;
/// The length of sound that is compared, in seconds, or this many waves if that is longer.
const WINDOW: f64 = 0.02;
const WAVES: f64 = 3.0;

/// What was heard in a file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    /// The first sample to play, and the first one not to.
    pub start: u64,
    pub end: u64,
    /// What the volume of the sampler should be.
    pub volume_db: f32,
    /// The key of its one clear note, and how far the sound is above it, in hundredths of a
    /// semitone.
    pub note: Option<(u8, f32)>,
}

/// `None` if the file is silent. It takes a while, so call it in the background.
pub fn listen(audio: &Audio) -> Option<Found> {
    let heard = fq_maker::hear(audio).ok()?;
    let frames = audio.left.len() as u64;
    let start = first_sound(audio, heard.sound.start) as u64;
    let end = (heard.sound.end as u64).min(frames);
    let end = end.max(start.saturating_add(Zone::SHORTEST)).min(frames);
    let start = start.min(end.saturating_sub(Zone::SHORTEST));

    let sides = std::iter::once(&audio.left).chain(&audio.right);
    let peak = sides.fold(0.0, |most, side| f32::max(most, highest(side)));
    // Never above full level.
    let most = -20.0 * peak.max(f32::MIN_POSITIVE).log10();
    let change = (LOUDNESS_DB - heard.loudness_db)
        .min(most)
        .clamp(-MOST_CHANGE_DB, MOST_CHANGE_DB);
    Some(Found {
        start,
        end,
        volume_db: (change * 10.0).round() / 10.0,
        note: (heard.clear && is_one_note(audio, start as usize, heard.key, heard.cents))
            .then_some((heard.key, heard.cents)),
    })
}

/// Whether the sound from `start` is a note that lasts, of this key.
fn is_one_note(audio: &Audio, start: usize, key: u8, cents: f32) -> bool {
    let rate = f64::from(audio.sample_rate);
    let left = &audio.left;
    let side = match &audio.right {
        Some(right) if highest(right) > highest(left) => right,
        _ => left,
    };
    let key = f64::from(key) + f64::from(cents) / 100.0;
    // How many samples one wave takes.
    let wave = rate / (440.0 * ((key - 69.0) / 12.0).exp2());
    let window = (WINDOW * rate).max(WAVES * wave) as usize;
    let at = |seconds: f64| start + ((LEAD + seconds) * rate) as usize;
    let loudness = |from: usize| {
        let part = side.get(from..from + (WINDOW * rate) as usize)?;
        let power: f64 = part.iter().map(|&s| f64::from(s).powi(2)).sum();
        Some(10.0 * (power / part.len() as f64).log10())
    };
    let parts = (0..20).filter_map(|i| loudness(at(f64::from(i) * 0.01)));
    let loudest = parts.fold(f64::NEG_INFINITY, f64::max);
    let [middle, late] = LATER;
    repeats(side, at(0.0), window, wave) >= REPEATS_AT_ONCE
        && repeats(side, at(middle), window, wave) >= REPEATS
        && repeats(side, at(late), window, wave) >= REPEATS
        && loudness(at(late)).is_some_and(|late| late - loudest >= STILL_THERE_DB)
}

/// How much alike the sound is one wave later, where 1 is the same shape. The wave may be a
/// little longer or shorter, as with vibrato.
fn repeats(side: &[f32], from: usize, window: usize, wave: f64) -> f64 {
    let lags = (wave * 0.94) as usize..=(wave * 1.06) as usize + 1;
    let all = lags.filter_map(|lag| {
        let here = side.get(from..from + window)?;
        let there = side.get(from + lag..from + lag + window)?;
        let (mut both, mut first, mut second) = (0.0, 0.0, 0.0);
        for (&a, &b) in here.iter().zip(there) {
            let (a, b) = (f64::from(a), f64::from(b));
            (both, first, second) = (both + a * b, first + a * a, second + b * b);
        }
        let size = (first * second).sqrt();
        (size > 0.0).then_some(both / size)
    });
    all.fold(0.0, f64::max)
}

fn highest(side: &[f32]) -> f32 {
    let finite = side.iter().filter(|sample| sample.is_finite());
    finite.fold(0.0, |most, sample| most.max(sample.abs()))
}

/// Where to start playing, a little before the first sound. `coarse` is near it, and never
/// after it by more than a few thousandths of a second.
fn first_sound(audio: &Audio, coarse: usize) -> usize {
    let left = &audio.left[..];
    let right = audio.right.as_deref().unwrap_or(left);
    let rate = f64::from(audio.sample_rate);
    let samples = |seconds: f64| (seconds * rate) as usize;
    let frames = left.len().min(right.len());
    let before = coarse.saturating_sub(samples(SOFT_START)).min(frames);
    // A file can sit beside its centre line, which nobody hears. What is before the sound
    // shows where that is.
    let centre = |side: &[f32]| {
        let finite = side.iter().take(before).filter(|s| s.is_finite());
        let sum: f64 = finite.map(|&s| f64::from(s)).sum();
        (sum / before.max(1) as f64) as f32
    };
    let centres = [centre(left), centre(right)];
    let size = |i: usize| {
        let sides = [left.get(i), right.get(i)];
        let all = sides.into_iter().zip(centres);
        all.fold(0.0_f32, |most, (sample, centre)| {
            let sample = sample.copied().filter(|s| s.is_finite());
            most.max(sample.map_or(0.0, |sample| (sample - centre).abs()))
        })
    };
    let peak = (0..frames).fold(0.0_f32, |most, i| most.max(size(i)));
    let hiss = (0..before).fold(0.0_f32, |most, i| most.max(size(i)));
    let limit = (peak * QUIET).max(hiss * 1.1).min(peak * MOST_HISS);
    let first = (0..frames).find(|&i| size(i) > limit).unwrap_or(coarse);
    first.saturating_sub(samples(LEAD))
}

/// What was done to the sound of one sampler.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    zone: Zone,
    /// [`SET`] before and after.
    before: [Option<f32>; 3],
    after: [Option<f32>; 3],
    words: String,
}

impl Record {
    /// Whether it is about this file on a sampler.
    pub fn is_about(&self, zone: &Zone) -> bool {
        self.zone.sound == zone.sound
    }

    /// Whether it is about exactly this part of the file.
    pub fn is_of(&self, zone: &Zone) -> bool {
        self.zone == *zone
    }

    /// Whether a sampler is just as this left one, as a copy of it is.
    pub fn is_as_left(&self, song: &Song, device: DeviceId) -> bool {
        song.zone(device) == Some(&self.zone) && set(song, device) == self.after
    }

    /// What the card says, while the sampler still plays the part that this chose, unless all
    /// of it has been taken back.
    pub fn words(&self, song: &Song, device: DeviceId) -> Option<&str> {
        let is_taken_back = self.after != self.before && set(song, device) == self.before;
        let is_there = song.zone(device).is_some_and(|zone| self.is_of(zone));
        (is_there && !is_taken_back).then_some(&self.words)
    }

    /// Gives the sampler the whole file and its own settings again, whatever has been turned
    /// since. Empty if it has both already.
    pub fn as_it_was(&self, song: &Song, device: DeviceId) -> Vec<Command> {
        let whole = Zone::whole(self.zone.sound.clone());
        let mut edits = Vec::new();
        if song.zone(device) != Some(&whole) {
            edits.push(Command::SetZone(device, Some(Box::new(whole))));
        }
        edits.extend(changes(device, set(song, device), self.before));
        edits
    }

    /// What takes back the settings that this made, before the sampler gets another sound.
    /// What someone has turned since then stays.
    pub fn hand_back(&self, song: &Song, device: DeviceId) -> Vec<Command> {
        let now = set(song, device);
        let back = std::array::from_fn(|i| match now[i] == self.after[i] {
            true => self.before[i],
            false => now[i],
        });
        changes(device, now, back).collect()
    }
}

fn set(song: &Song, device: DeviceId) -> [Option<f32>; 3] {
    let sound = song.sound(device);
    SET.map(|id| sound.and_then(|sound| sound.control(id)))
}

fn changes(
    device: DeviceId,
    from: [Option<f32>; 3],
    to: [Option<f32>; 3],
) -> impl Iterator<Item = Command> {
    let all = SET.into_iter().zip(from.into_iter().zip(to));
    let changed = all.filter(|(_, (from, to))| from != to);
    changed.map(move |(id, (_, to))| Command::SetControl(device, id, to))
}

/// The edits that make the sampler ready to play the sound that it has in `song`. With `tune`,
/// a single clear note also sets its own pitch. A drum keeps its pitch.
pub fn edits(
    song: &Song,
    device: DeviceId,
    found: Found,
    tune: bool,
) -> Option<(Vec<Command>, Record)> {
    let zone = song.zone(device)?;
    let zone = Zone {
        start: found.start,
        end: found.end,
        loop_start: found.start,
        loop_end: found.end,
        ..zone.clone()
    };
    let before = set(song, device);
    let [_, mut own, mut fine] = before;
    let volume = (found.volume_db != 0.0).then_some(found.volume_db);
    let note = found.note.filter(|_| tune);
    let words = match note {
        Some((key, cents)) => {
            own = Some(f32::from(key));
            let off = -cents.round();
            fine = (off != 0.0).then_some(off);
            format!("Trimmed, and tuned from {}", piano::name(key))
        }
        None if tune => "Trimmed. No single note found".to_owned(),
        None => "Trimmed".to_owned(),
    };
    let after = [volume, own, fine];
    let mut edits = vec![Command::SetZone(device, Some(Box::new(zone.clone())))];
    edits.extend(changes(device, before, after));
    let record = Record {
        zone,
        before,
        after,
        words,
    };
    Some((edits, record))
}

#[cfg(test)]
#[path = "ready_tests.rs"]
mod tests;
