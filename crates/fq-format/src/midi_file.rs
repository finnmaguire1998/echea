//! MIDI files, the usual format for swapping tunes between programs.
//!
//! A file may come from a stranger, so reading one never panics. It uses only as much
//! memory as the limits below allow, and gives a plain reason when it refuses.
//!
//! Only the notes, the names of the parts and the first tempo are read. Pedal and wheel
//! movements, instrument choices and later changes of tempo are left out.

use std::collections::BTreeMap;
use std::io::{self, Error, ErrorKind, Read};

use fq_model::{MIDI_MAX, Note, Song, TrackInfo};
use fq_time::{TICKS_PER_QUARTER, Tempo};

/// The largest file that is read.
const MOST_BYTES: u64 = 4 * 1024 * 1024;
/// The most notes in a file that is read or written.
const MOST_NOTES: usize = 100_000;
/// The steps in a quarter note of the files that are written. Most programs use it.
const STEPS: i64 = 960;
/// Channel 10, which is kept for drums, counted from 0 as files do.
const DRUMS: u8 = 9;

/// What a MIDI file holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Midi {
    /// The first tempo in the file, if it has one, kept within the app's limits.
    pub tempo: Option<Tempo>,
    pub parts: Vec<Part>,
}

/// The notes that one track of the file plays on one channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Empty if the file gives none.
    pub name: String,
    /// Whether it is on channel 10.
    pub drums: bool,
    /// Times are in the app's ticks from the start of the file.
    pub notes: Vec<Note>,
}

/// Reads a MIDI file.
///
/// In what it gives back, each part's notes are in order of time and then pitch, and no two
/// of the same pitch overlap: a note that starts again ends the one before it. A note
/// without an end lasts until its track does. Parts without notes are left out.
///
/// It opens nothing itself. Whoever opens the file must make sure that it is an ordinary
/// one, because reading a pipe could wait for ever.
pub fn read(from: impl Read) -> io::Result<Midi> {
    let mut bytes = Vec::new();
    // The length is not asked for first, because the file could still be growing.
    from.take(MOST_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err(refused("the file is too big"));
    }

    let mut file = Bytes(&bytes);
    if file.take(4).ok() != Some(b"MThd") {
        return Err(refused("this is not a MIDI file"));
    }
    let mut header = Bytes(file.chunk()?);
    let (Ok(format), Ok(tracks), Ok(steps)) = (header.number(), header.number(), header.number())
    else {
        return Err(damaged());
    };
    if format > 1 {
        return Err(refused("this kind of MIDI file cannot be read"));
    }
    // The top bit says that times are parts of a second, not of a quarter note.
    if steps >= 0x8000 {
        return Err(refused(
            "this MIDI file counts time in seconds, which cannot be read",
        ));
    }
    if steps == 0 {
        return Err(damaged());
    }

    let mut reader = Reader {
        steps: steps.into(),
        tempo: None,
        parts: Vec::new(),
        notes: 0,
    };
    let mut read = 0;
    while read < tracks {
        let kind = file.take(4).map_err(|_| cut_short())?;
        let chunk = file.chunk()?;
        // Other programs may add chunks of their own, which are skipped.
        if kind == b"MTrk" {
            reader.track(Bytes(chunk))?;
            read += 1;
        }
    }
    Ok(Midi {
        tempo: reader.tempo.map(|(_, tempo)| tempo),
        parts: reader.parts,
    })
}

/// What has been read so far.
struct Reader {
    /// The file's steps in a quarter note.
    steps: u64,
    /// The earliest tempo, and the step that it is at.
    tempo: Option<(u64, Tempo)>,
    parts: Vec<Part>,
    notes: usize,
}

/// A note that has started and not yet ended.
struct Open {
    start: u64,
    velocity: u8,
    /// Whether its start ended an earlier note of this pitch, whose own end may still come.
    replaced: bool,
}

/// The notes of one track so far, by channel.
#[derive(Default)]
struct Track {
    open: BTreeMap<(u8, u8), Open>,
    notes: BTreeMap<u8, Vec<Note>>,
}

impl Reader {
    fn track(&mut self, mut bytes: Bytes) -> io::Result<()> {
        let mut track = Track::default();
        let mut name = None;
        let mut now = 0_u64;
        // A message may leave out its first byte if it is the same as the last one's.
        let mut status = None;
        while !bytes.0.is_empty() {
            now = now.saturating_add(bytes.variable()?.into());
            let first = bytes.byte()?;
            match first {
                // Something about the file, not a message to an instrument.
                0xFF => {
                    let kind = bytes.byte()?;
                    let length = bytes.variable()?;
                    let data = bytes.take(length as usize)?;
                    match (kind, data) {
                        (0x2F, _) => break,
                        (0x03, _) if name.is_none() => name = Some(readable(data)),
                        (0x51, &[a, b, c]) => self.tempo(now, u32::from_be_bytes([0, a, b, c])),
                        _ => {}
                    }
                }
                // A maker's own message.
                0xF0 | 0xF7 => {
                    let length = bytes.variable()?;
                    bytes.take(length as usize)?;
                }
                0xF1..=0xFE => return Err(damaged()),
                _ => {
                    let (kind, one) = if first >= 0x80 {
                        status = Some(first);
                        (first, bytes.data()?)
                    } else {
                        (status.ok_or_else(damaged)?, first)
                    };
                    // A change of instrument and channel pressure have one number.
                    let two = match kind & 0xF0 {
                        0xC0 | 0xD0 => 0,
                        _ => bytes.data()?,
                    };
                    let channel = kind & 0x0F;
                    match kind & 0xF0 {
                        0x90 if two > 0 => self.start(&mut track, (channel, one), two, now)?,
                        0x80 | 0x90 => self.end(&mut track, (channel, one), now)?,
                        _ => {}
                    }
                }
            }
        }

        for (key, open) in std::mem::take(&mut track.open) {
            self.add(&mut track, key, &open, now)?;
        }
        let name = name.unwrap_or_default();
        for (channel, mut notes) in track.notes {
            notes.sort_by_key(|note| (note.start, note.pitch));
            self.parts.push(Part {
                name: name.clone(),
                drums: channel == DRUMS,
                notes,
            });
        }
        Ok(())
    }

    fn tempo(&mut self, now: u64, microseconds: u32) {
        if microseconds == 0 || self.tempo.is_some_and(|(at, _)| at <= now) {
            return;
        }
        // The file holds whole microseconds, so 130 would come back as 130.0001.
        let bpm = (60e8 / f64::from(microseconds)).round() / 100.0;
        let tempo = Tempo::new(bpm.clamp(Tempo::MIN, Tempo::MAX));
        self.tempo = tempo.map(|tempo| (now, tempo));
    }

    fn start(
        &mut self,
        track: &mut Track,
        key: (u8, u8),
        velocity: u8,
        now: u64,
    ) -> io::Result<()> {
        let before = track.open.remove(&key);
        let replaced = before.is_some();
        if let Some(before) = before {
            self.add(track, key, &before, now)?;
        }
        let open = Open {
            start: now,
            velocity,
            replaced,
        };
        track.open.insert(key, open);
        Ok(())
    }

    fn end(&mut self, track: &mut Track, key: (u8, u8), now: u64) -> io::Result<()> {
        match track.open.get_mut(&key) {
            // Some programs start the next note before they end the last one.
            Some(open) if open.replaced && open.start == now => open.replaced = false,
            Some(_) => {
                if let Some(open) = track.open.remove(&key) {
                    self.add(track, key, &open, now)?;
                }
            }
            None => {}
        }
        Ok(())
    }

    /// Keeps a note that has ended, unless it has no length.
    fn add(
        &mut self,
        track: &mut Track,
        (channel, pitch): (u8, u8),
        open: &Open,
        end: u64,
    ) -> io::Result<()> {
        if end <= open.start {
            return Ok(());
        }
        let (start, end) = (self.ticks(open.start)?, self.ticks(end)?);
        self.notes += 1;
        if self.notes > MOST_NOTES {
            return Err(refused("the file has too many notes"));
        }
        track.notes.entry(channel).or_default().push(Note {
            pitch,
            start,
            length: end - start,
            velocity: open.velocity,
        });
        Ok(())
    }

    /// The app's time for a number of the file's steps. A file's step is never shorter than
    /// a tick, so two different steps give two different ticks.
    fn ticks(&self, steps: u64) -> io::Result<i64> {
        let ticks = steps.saturating_mul(TICKS_PER_QUARTER as u64);
        let ticks = ticks.saturating_add(self.steps / 2) / self.steps;
        i64::try_from(ticks)
            .ok()
            .filter(|ticks| *ticks <= Song::LONGEST)
            .ok_or_else(|| refused("the music in the file is too long for a song"))
    }
}

/// A name without anything that could upset the screen, no longer than a track's may be.
fn readable(bytes: &[u8]) -> String {
    // Older programs wrote one byte for each letter.
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&byte| char::from(byte)).collect(),
    };
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    text.trim().chars().take(TrackInfo::MOST_NAME).collect()
}

/// The part of a file that is still to be read.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, length: usize) -> io::Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length).ok_or_else(damaged)?;
        self.0 = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    /// A byte of a message, whose top bit is never set.
    fn data(&mut self) -> io::Result<u8> {
        let byte = self.byte()?;
        if byte < 0x80 {
            Ok(byte)
        } else {
            Err(damaged())
        }
    }

    fn number(&mut self) -> io::Result<u16> {
        Ok(u16::from_be_bytes([self.byte()?, self.byte()?]))
    }

    /// A length, and then that much.
    fn chunk(&mut self) -> io::Result<&'a [u8]> {
        let length = self.take(4).map_err(|_| cut_short())?;
        let length = u32::from_be_bytes([length[0], length[1], length[2], length[3]]);
        self.take(length as usize).map_err(|_| cut_short())
    }

    /// A number in one to four bytes of seven bits each. All but the last have the top
    /// bit set.
    fn variable(&mut self) -> io::Result<u32> {
        let mut number = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            number = number << 7 | u32::from(byte & 0x7F);
            if byte < 0x80 {
                return Ok(number);
            }
        }
        Err(damaged())
    }
}

/// Writes a MIDI file that other programs can read, with one track for each part. Times are
/// rounded to the file's steps, of which a quarter note has 960, and every note keeps at
/// least one. Names longer than a track's may be are cut short.
///
/// It reads back the same, apart from that rounding, as long as every part has notes and no
/// two of the same pitch in it overlap. Where they do, the earlier one is cut short.
pub fn write(midi: &Midi) -> io::Result<Vec<u8>> {
    let notes: usize = midi.parts.iter().map(|part| part.notes.len()).sum();
    if notes > MOST_NOTES {
        return Err(unwritable("there are too many notes for one MIDI file"));
    }
    // The tempo has a track of its own.
    let tracks = u16::try_from(midi.parts.len() + 1)
        .map_err(|_| unwritable("there are too many parts for one MIDI file"))?;

    let mut file = b"MThd".to_vec();
    file.extend(6_u32.to_be_bytes());
    // The usual kind, with several tracks that play together.
    file.extend(1_u16.to_be_bytes());
    file.extend(tracks.to_be_bytes());
    file.extend((STEPS as u16).to_be_bytes());

    let mut first = Vec::new();
    if let Some(tempo) = midi.tempo {
        let microseconds = (60e6 / tempo.bpm()).round() as u32;
        first.extend([0, 0xFF, 0x51, 3]);
        first.extend(&microseconds.to_be_bytes()[1..]);
    }
    push_track(&mut file, first);

    // Channel 10 is left for the drums.
    let mut melodic = (0..16).filter(|&channel| channel != DRUMS).cycle();
    for part in &midi.parts {
        let channel = if part.drums {
            DRUMS
        } else {
            melodic.next().unwrap_or_default()
        };
        let mut track = Vec::new();
        let name: String = part.name.chars().take(TrackInfo::MOST_NAME).collect();
        if !name.is_empty() {
            track.extend([0, 0xFF, 0x03]);
            push_variable(&mut track, name.len() as u32);
            track.extend(name.as_bytes());
        }
        let mut now = 0;
        for (step, starts, pitch, velocity) in events(&part.notes)? {
            push_variable(&mut track, step - now);
            now = step;
            let kind = if starts { 0x90 } else { 0x80 };
            track.extend([kind | channel, pitch, velocity]);
        }
        push_track(&mut file, track);
    }
    Ok(file)
}

/// The starts and ends of these notes, in the file's steps and in order of time: the step,
/// whether it is a start, the pitch and the velocity.
fn events(notes: &[Note]) -> io::Result<Vec<(u32, bool, u8, u8)>> {
    let fits = |note: &Note| {
        let end = note.start.checked_add(note.length);
        note.pitch <= MIDI_MAX
            && (1..=MIDI_MAX).contains(&note.velocity)
            && note.start >= 0
            && note.length > 0
            && end.is_some_and(|end| end <= Song::LONGEST)
    };
    if !notes.iter().all(fits) {
        return Err(unwritable("a note cannot be written to a MIDI file"));
    }
    let mut sorted = notes.to_vec();
    sorted.sort_by_key(|note| (note.pitch, note.start));

    let mut events = Vec::with_capacity(sorted.len() * 2);
    for same_pitch in sorted.chunk_by(|one, next| one.pitch == next.pitch) {
        for (note, (start, end)) in same_pitch.iter().zip(places(same_pitch)) {
            events.push((start, true, note.pitch, note.velocity));
            // 64 is what to send when the speed of letting go is not known.
            events.push((end, false, note.pitch, 64));
        }
    }
    // At the same step, ends come before starts.
    events.sort_unstable();
    Ok(events)
}

/// The start and end of each note in the file's steps, for notes of one pitch in order of
/// time. Each lasts at least one step, and none overlaps the next. Where there is any way
/// to keep every start and length to within one step, this finds one.
fn places(notes: &[Note]) -> Vec<(u32, u32)> {
    const STEP: i64 = TICKS_PER_QUARTER / STEPS;
    let nearest = |tick: i64| (tick + STEP / 2) / STEP;
    let up = |tick: i64| (tick + STEP - 1).div_euclid(STEP);
    // The last step that a song reaches.
    let last = Song::LONGEST / STEP;

    // A note that runs into the next one is cut short.
    let lengths: Vec<i64> = notes
        .iter()
        .enumerate()
        .map(|(i, note)| {
            let next = notes.get(i + 1).map(|next| next.start - note.start);
            next.map_or(note.length, |next| note.length.min(next))
        })
        .collect();
    // The fewest steps that each may last.
    let fewest: Vec<i64> = lengths
        .iter()
        .map(|&length| up(length - STEP).max(1))
        .collect();

    // Forwards, the earliest step at which each can start.
    let mut free = 0;
    let earliest: Vec<i64> = notes
        .iter()
        .zip(&fewest)
        .map(|(note, fewest)| {
            let start = up(note.start - STEP).max(free);
            free = start + fewest;
            start
        })
        .collect();

    // Backwards, as near to its time as the notes around it allow.
    let mut next = last;
    let mut places = vec![(0, 0); notes.len()];
    for i in (0..notes.len()).rev() {
        let note = &notes[i];
        let latest = ((note.start + STEP) / STEP).min(next - fewest[i]);
        let near = nearest(note.start);
        // Where too many are crowded together, the later ones have to move along.
        let start = near.min(latest).max(earliest[i]).min(next - 1);
        // A start that had to move takes the end with it, so that the length stays.
        let end = if start == near {
            nearest(note.start + lengths[i])
        } else {
            start + nearest(lengths[i])
        };
        let end = end.max(start + fewest[i]).min(next).max(start + 1);
        places[i] = (start as u32, end as u32);
        next = start;
    }
    places
}

fn push_track(file: &mut Vec<u8>, mut track: Vec<u8>) {
    // The end of the track.
    track.extend([0, 0xFF, 0x2F, 0]);
    file.extend(b"MTrk");
    file.extend((track.len() as u32).to_be_bytes());
    file.append(&mut track);
}

/// See [`Bytes::variable`]. The number must be below 2 to the power of 28.
fn push_variable(out: &mut Vec<u8>, number: u32) {
    for shift in [21, 14, 7] {
        if number >= 1 << shift {
            out.push((number >> shift) as u8 | 0x80);
        }
    }
    out.push(number as u8 & 0x7F);
}

fn refused(why: &str) -> Error {
    Error::new(ErrorKind::InvalidData, why)
}

fn damaged() -> Error {
    refused("the MIDI file is damaged")
}

fn cut_short() -> Error {
    refused("the MIDI file is cut short")
}

fn unwritable(why: &str) -> Error {
    Error::new(ErrorKind::InvalidInput, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: i64 = TICKS_PER_QUARTER;

    fn note(pitch: u8, start: i64, length: i64, velocity: u8) -> Note {
        Note {
            pitch,
            start,
            length,
            velocity,
        }
    }

    fn part(name: &str, drums: bool, notes: &[Note]) -> Part {
        Part {
            name: name.into(),
            drums,
            notes: notes.to_vec(),
        }
    }

    /// A file with 96 steps in a quarter note, from the contents of its tracks.
    fn file(format: u16, tracks: &[&[u8]]) -> Vec<u8> {
        let mut file = b"MThd\0\0\0\x06".to_vec();
        file.extend(format.to_be_bytes());
        file.extend((tracks.len() as u16).to_be_bytes());
        file.extend(96_u16.to_be_bytes());
        for track in tracks {
            file.extend(b"MTrk");
            file.extend((track.len() as u32).to_be_bytes());
            file.extend(*track);
        }
        file
    }

    fn notes_of(track: &[u8]) -> Vec<Note> {
        let midi = read(&file(0, &[track])[..]).unwrap();
        midi.parts.into_iter().flat_map(|part| part.notes).collect()
    }

    fn refusal(bytes: &[u8]) -> String {
        read(bytes).unwrap_err().to_string()
    }

    #[test]
    fn a_file_with_one_part() {
        #[rustfmt::skip]
        let track: &[u8] = &[
            // 500,000 microseconds in a quarter note.
            0, 0xFF, 0x51, 3, 0x07, 0xA1, 0x20,
            0, 0xFF, 0x03, 4, b'L', b'e', b'a', b'd',
            // Middle C for a quarter, then E for an eighth, without repeating the status.
            0, 0x90, 60, 100,
            96, 60, 0,
            0, 64, 1,
            48, 0x80, 64, 0,
            0, 0xFF, 0x2F, 0,
        ];
        let midi = read(&file(0, &[track])[..]).unwrap();
        assert_eq!(midi.tempo, Tempo::new(120.0));
        let notes = [note(60, 0, Q, 100), note(64, Q, Q / 2, 1)];
        assert_eq!(midi.parts, [part("Lead", false, &notes)]);
    }

    #[test]
    fn a_track_for_each_part() {
        let tempo: &[u8] = &[0, 0xFF, 0x51, 3, 0x0F, 0x42, 0x40, 0, 0xFF, 0x2F, 0];
        #[rustfmt::skip]
        let bass: &[u8] = &[
            0, 0xFF, 0x03, 4, b'B', b'a', b's', b's',
            // Things that are skipped: an instrument, a pedal, a bend, pressure and a
            // maker's own message.
            0, 0xC0, 5, 0, 0xB0, 64, 127, 0, 0xE0, 0, 64, 0, 0xD0, 3, 0, 0xA0, 1, 2,
            0, 0xF0, 2, 0x7E, 0xF7,
            0, 0x90, 40, 90, 96, 0x80, 40, 0,
        ];
        // A later tempo, on channel 10, with a Latin-1 name.
        #[rustfmt::skip]
        let drums: &[u8] = &[
            0, 0xFF, 0x03, 4, b'D', b'r', 0xFC, b'm',
            96, 0xFF, 0x51, 3, 0x07, 0xA1, 0x20,
            0, 0x99, 36, 127, 24, 0x89, 36, 0,
        ];
        let midi = read(&file(1, &[tempo, bass, drums])[..]).unwrap();
        assert_eq!(midi.tempo, Tempo::new(60.0));
        let expected = [
            part("Bass", false, &[note(40, 0, Q, 90)]),
            part("Drüm", true, &[note(36, Q, Q / 4, 127)]),
        ];
        assert_eq!(midi.parts, expected);
    }

    #[test]
    fn channels_in_one_track_are_parts_of_their_own() {
        #[rustfmt::skip]
        let track: &[u8] = &[
            0, 0x91, 50, 80, 0, 0x99, 38, 70,
            96, 0x81, 50, 0, 0, 0x89, 38, 0,
        ];
        let midi = read(&file(0, &[track])[..]).unwrap();
        assert_eq!(midi.tempo, None);
        let expected = [
            part("", false, &[note(50, 0, Q, 80)]),
            part("", true, &[note(38, 0, Q, 70)]),
        ];
        assert_eq!(midi.parts, expected);
    }

    #[test]
    fn a_note_with_no_end_lasts_to_the_end_of_its_track() {
        let track = &[0, 0x90, 60, 100, 96, 0xFF, 0x2F, 0];
        assert_eq!(notes_of(track), [note(60, 0, Q, 100)]);
        // One that only starts at the very end has no length.
        assert_eq!(notes_of(&[96, 0x90, 60, 100]), []);
    }

    #[test]
    fn a_second_end_is_ignored() {
        let track = &[0, 0x90, 60, 100, 96, 60, 0, 96, 60, 0, 0, 0x80, 61, 0];
        assert_eq!(notes_of(track), [note(60, 0, Q, 100)]);
    }

    #[test]
    fn a_note_that_starts_again_ends_the_one_before() {
        // Two starts and then two ends.
        let track = &[0, 0x90, 60, 100, 96, 60, 90, 96, 60, 0, 96, 60, 0];
        assert_eq!(notes_of(track), [note(60, 0, Q, 100), note(60, Q, Q, 90)]);
        // The new note's start comes before the old one's end, at the same time.
        let track = &[0, 0x90, 60, 100, 96, 60, 90, 0, 60, 0, 96, 60, 0];
        assert_eq!(notes_of(track), [note(60, 0, Q, 100), note(60, Q, Q, 90)]);
    }

    #[test]
    fn what_is_written_reads_back() {
        // Times on the file's steps come back exactly.
        let step = Q / STEPS;
        let midi = Midi {
            tempo: Tempo::new(130.0),
            parts: vec![
                part(
                    "Keys ♯",
                    false,
                    &[
                        note(0, 0, step, 1),
                        note(127, 0, Q, 127),
                        note(60, Q, Q / 3, 64),
                        note(60, Q + Q / 3, 900 * Q, 65),
                    ],
                ),
                part("", true, &[note(36, 5 * step, Q / 4, 100)]),
            ],
        };
        let file = write(&midi).unwrap();
        assert_eq!(read(&file[..]).unwrap(), midi);
    }

    #[test]
    fn times_are_kept_to_within_one_step() {
        let step = Q / STEPS;
        // Lengths down to a single tick, including two of one pitch inside one step.
        let mut notes = vec![note(70, 1, 1, 2), note(70, 2, 1, 3), note(70, 3, 500, 4)];
        notes.extend((1..200).map(|i| note(60, i * 10_007, 10_007 - i % 90, 100)));
        notes.sort_by_key(|note| (note.start, note.pitch));
        let midi = Midi {
            tempo: None,
            parts: vec![part("a", false, &notes)],
        };
        let back = read(&write(&midi).unwrap()[..]).unwrap();
        assert_eq!(back.tempo, None);
        assert_eq!(back.parts[0].notes.len(), notes.len());
        let sorted = |notes: &[Note]| {
            let mut notes = notes.to_vec();
            notes.sort_by_key(|note| (note.pitch, note.start));
            notes
        };
        for (was, is) in sorted(&notes).iter().zip(sorted(&back.parts[0].notes)) {
            assert_eq!((was.pitch, was.velocity), (is.pitch, is.velocity));
            // The three very short notes are pushed along by each other.
            let most = if was.pitch == 70 { 2 * step } else { step };
            assert!((was.start - is.start).abs() <= most, "{was:?} {is:?}");
            assert!((was.length - is.length).abs() <= most, "{was:?} {is:?}");
        }
    }

    #[test]
    fn two_notes_inside_one_step_are_both_kept_to_within_one_step() {
        let step = Q / STEPS;
        // Both are nearest the same step, on either side of it or halfway to the one before.
        let chosen = [
            0,
            1,
            step / 2,
            9 * step + step / 2,
            10 * step,
            10 * step + 20,
        ];
        let chosen = chosen.map(|first| (first, 1, 0, 500));
        // And every place within a step, with short notes, gaps and long ones after them.
        let others = (0..3 * step).flat_map(|first| {
            [1, 40, 83, 130].into_iter().flat_map(move |short| {
                [(0, 1), (0, 500), (30, 59), (90, 127)].map(|(gap, long)| (first, short, gap, long))
            })
        });
        for (first, short, gap, long) in chosen.into_iter().chain(others) {
            let notes = [
                note(60, first, short, 2),
                note(60, first + short + gap, long, 3),
            ];
            let midi = Midi {
                tempo: None,
                parts: vec![part("", false, &notes)],
            };
            let back = read(&write(&midi).unwrap()[..]).unwrap();
            let back = &back.parts[0].notes;
            assert_eq!(back.len(), 2, "{first}");
            for (was, is) in notes.iter().zip(back) {
                assert!((was.start - is.start).abs() <= step, "{was:?} {is:?}");
                assert!((was.length - is.length).abs() <= step, "{was:?} {is:?}");
            }
        }
    }

    /// Whether any start and end steps could hold these notes of one pitch, each to within
    /// one step, without overlap. It tries every one of them.
    fn can_be_kept(notes: &[Note], from: i64) -> bool {
        let step = Q / STEPS;
        let Some((note, rest)) = notes.split_first() else {
            return true;
        };
        let near = |steps: i64, ticks: i64| (steps * step - ticks).abs() <= step;
        (from..note.start / step + 3).any(|start| {
            near(start, note.start)
                && (start + 1..start + note.length / step + 3)
                    .any(|end| near(end - start, note.length) && can_be_kept(rest, end))
        })
    }

    #[test]
    fn crowded_notes_are_kept_to_within_one_step_wherever_a_file_can() {
        let step = Q / STEPS;
        let trio = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| {
            [a, b, c].map(|(start, length)| note(60, start, length, 9))
        };
        let mut runs = vec![
            trio((228, 39), (303, 13), (316, 225)),
            trio((294, 254), (548, 17), (565, 473)),
        ];
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = move |below: i64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as i64
        };
        for _ in 0..20_000 {
            let mut end = random(3 * step);
            runs.push([(); 3].map(|()| {
                let start = end + [0, random(step)][random(2) as usize];
                let length = 1 + [random(step), random(4 * step)][random(2) as usize];
                end = start + length;
                note(60, start, length, 9)
            }));
        }
        let mut kept = 0;
        for notes in runs {
            let midi = Midi {
                tempo: None,
                parts: vec![part("", false, &notes)],
            };
            let back = read(&write(&midi).unwrap()[..]).unwrap();
            assert_eq!(back.parts[0].notes.len(), 3, "{notes:?}");
            if !can_be_kept(&notes, 0) {
                continue;
            }
            kept += 1;
            for (was, is) in notes.iter().zip(&back.parts[0].notes) {
                assert!((was.start - is.start).abs() <= step, "{notes:?} {is:?}");
                assert!((was.length - is.length).abs() <= step, "{notes:?} {is:?}");
            }
        }
        assert!(kept > 15_000, "{kept}");
    }

    #[test]
    fn every_whole_tempo_reads_back() {
        for bpm in 20..=300 {
            let midi = Midi {
                tempo: Tempo::new(bpm.into()),
                parts: Vec::new(),
            };
            assert_eq!(read(&write(&midi).unwrap()[..]).unwrap(), midi, "{bpm}");
        }
    }

    #[test]
    fn nothing_after_the_end_of_a_track_is_read() {
        let track = &[0, 0xFF, 0x2F, 0, 0, 0x90, 60, 100, 96, 60, 0];
        assert_eq!(notes_of(track), []);
    }

    #[test]
    fn what_cannot_be_written_is_refused() {
        let written = |tempo, notes: &[Note]| {
            write(&Midi {
                tempo,
                parts: vec![part("", false, notes)],
            })
        };
        for bad in [
            note(128, 0, 1, 1),
            note(1, -1, 1, 1),
            note(1, 0, 0, 1),
            note(1, 0, 1, 0),
            note(1, 0, 1, 128),
            note(1, Song::LONGEST, 1, 1),
            note(1, 1, i64::MAX, 1),
        ] {
            assert!(written(None, &[bad]).is_err(), "{bad:?}");
        }
        let many: Vec<_> = (0..=MOST_NOTES as i64)
            .map(|i| note(1, i * Q / 100, 1, 1))
            .collect();
        assert!(written(None, &many[1..]).is_ok());
        assert!(written(None, &many).is_err());
        // The longest wait that a song can hold.
        let far = [note(1, Song::LONGEST - Q, Q, 1)];
        let file = written(None, &far).unwrap();
        assert_eq!(read(&file[..]).unwrap().parts[0].notes, far);
    }

    #[test]
    fn a_file_that_is_too_big_is_refused() {
        let mut big = file(0, &[&[0, 0x90, 60, 100, 96, 60, 0]]);
        big.resize(MOST_BYTES as usize, 0);
        assert!(read(&big[..]).is_ok());
        big.push(0);
        assert!(refusal(&big).contains("too big"));
        // Only as much of it is read as shows that.
        assert!(read(io::repeat(0)).is_err());
    }

    #[test]
    fn a_file_with_too_many_notes_is_refused() {
        let starts_and_ends = |notes: usize| [1, 0x90, 60, 1, 1, 60, 0].repeat(notes);
        assert_eq!(notes_of(&starts_and_ends(MOST_NOTES)).len(), MOST_NOTES);
        let file = file(0, &[&starts_and_ends(MOST_NOTES + 1)]);
        assert!(refusal(&file).contains("too many notes"));
    }

    #[test]
    fn broken_files_give_a_plain_reason() {
        let good = file(1, &[&[0, 0x90, 60, 100, 96, 60, 0]]);
        let header = |at: usize, value: u8| {
            let mut file = good.clone();
            file[at] = value;
            file
        };
        assert!(refusal(b"").contains("not a MIDI file"));
        assert!(refusal(b"RIFF and so on").contains("not a MIDI file"));
        // A header that is too short, the third kind of file, and no steps.
        assert!(refusal(&header(7, 5)).contains("damaged"));
        assert!(refusal(&header(9, 2)).contains("kind"));
        assert!(refusal(&header(13, 0)).contains("damaged"));
        // Time counted in seconds.
        assert!(refusal(&header(12, 0xE7)).contains("seconds"));
        // A track that is missing, or cut short anywhere.
        assert!(refusal(&header(11, 2)).contains("cut short"));
        for length in 4..good.len() {
            assert!(read(&good[..length]).is_err(), "{length}");
        }
        for track in [
            // No status, half a note, a number that never ends, a wild status and data,
            // and text longer than the track.
            &[0, 60, 100][..],
            &[0, 0x90, 60],
            &[0xFF, 0xFF, 0xFF, 0xFF, 0x7F],
            &[0, 0xF4],
            &[0, 0x90, 200, 1],
            &[0, 0xFF, 0x03, 9, b'a'],
        ] {
            assert!(refusal(&file(0, &[track])).contains("damaged"), "{track:?}");
        }
        // Further than a song can go.
        let far = [0xFF, 0xFF, 0xFF, 0x7F, 0x90, 60, 1, 1, 60, 0];
        assert!(refusal(&file(0, &[&far])).contains("too long"));
    }

    #[test]
    fn other_chunks_and_odd_values_are_put_up_with() {
        let mut file = file(0, &[&[0, 0x90, 60, 100, 96, 60, 0]]);
        // Something of another program's before the track.
        file.splice(14..14, *b"XFIH\0\0\0\x02hi");
        assert_eq!(read(&file[..]).unwrap().parts.len(), 1);
        // Tempos outside the app's limits, and one of nothing.
        let tempo = |a, b, c| {
            let track = [0, 0xFF, 0x51, 3, a, b, c];
            read(&super::tests::file(0, &[&track])[..]).unwrap().tempo
        };
        assert_eq!(tempo(0, 0, 1), Tempo::new(Tempo::MAX));
        assert_eq!(tempo(0xFF, 0xFF, 0xFF), Tempo::new(Tempo::MIN));
        assert_eq!(tempo(0, 0, 0), None);
    }

    #[test]
    fn names_are_made_safe_to_show() {
        let mut track = vec![0, 0xFF, 0x03, 0x7F];
        track.extend(b" a\0b\n");
        track.resize(4 + 0x7F, b'c');
        track.extend([0, 0x90, 60, 100, 96, 60, 0]);
        let midi = read(&file(0, &[&track])[..]).unwrap();
        let name = &midi.parts[0].name;
        assert!(name.starts_with("abc"), "{name:?}");
        assert_eq!(name.chars().count(), TrackInfo::MOST_NAME);
    }

    #[test]
    fn random_and_damaged_files_never_cause_a_panic() {
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut random = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below.max(1) as u64) as usize
        };
        let good = write(&Midi {
            tempo: Tempo::new(120.0),
            parts: vec![
                part("One", false, &[note(60, 0, Q, 100), note(62, Q, Q, 100)]),
                part("Two", true, &[note(36, 0, Q, 100)]),
            ],
        })
        .unwrap();
        let mut readable = 0;
        for round in 0..10_000 {
            let mut bytes = if round % 4 == 0 {
                // Nothing but noise, sometimes after a sound start.
                let start = if round % 8 == 0 { &good[..22] } else { &[] };
                let mut bytes = start.to_vec();
                bytes.extend((0..random(200)).map(|_| random(256) as u8));
                bytes
            } else {
                good.clone()
            };
            for _ in 0..1 + random(4) {
                let at = random(bytes.len() + 1);
                match random(4) {
                    0 => bytes.truncate(at.max(bytes.len() / 2)),
                    1 => bytes.insert(at, random(256) as u8),
                    _ if at < bytes.len() => bytes[at] = random(256) as u8,
                    _ => {}
                }
            }
            let Ok(midi) = read(&bytes[..]) else { continue };
            readable += 1;
            for part in &midi.parts {
                let mut ends = [0; 128];
                for note in &part.notes {
                    assert!(note.pitch <= MIDI_MAX && (1..=MIDI_MAX).contains(&note.velocity));
                    assert!(note.length > 0 && note.end() <= Song::LONGEST);
                    let end = &mut ends[usize::from(note.pitch)];
                    assert!(note.start >= *end, "overlap");
                    *end = note.end();
                }
            }
            // Whatever is read can be written again.
            write(&midi).unwrap();
        }
        assert!(readable > 100, "{readable}");
    }
}
