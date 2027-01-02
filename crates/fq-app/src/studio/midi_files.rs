//! MIDI files on their way into the song, and out of it.

use std::{fs, io, ops::Range, path::Path};

use fq_format::midi_file::{self, Midi, Part};
use fq_model::{NoteId, TrackId};
use fq_time::bar_at;

use super::{tracks::free_name, *};
use crate::{drop, rack};

/// Why a file is not used or not made, without its name.
const NO_NOTES: &str = "it has no notes";
const TOO_MANY_TRACKS: &str = "it would need more than 16 tracks";

impl<O: Output> Studio<O> {
    /// Brings a MIDI file in, as one step to undo. `over` is the track that it is for, which
    /// only a file with one part can use. If it cannot be used, says why and changes nothing.
    pub(super) fn import_midi(&mut self, path: &Path, over: Option<TrackId>) {
        let cursor = self.tracks.list.timeline().cursor();
        let start = bar_start(bar_at(cursor));
        let made = read(path)
            .and_then(|midi| brought_in(self.song(), &midi, &drop::track_name(path), over, start));
        match made {
            Ok((edits, track, clip)) => {
                self.keep_typed_names();
                // As before any other edit that is not about the notes.
                self.keep_reshape();
                self.history.end_step();
                if let Err(error) = self.history.apply_to(None, &edits) {
                    self.note_message = Some(refused(path, &why(error)));
                    return;
                }
                self.history.end_step();
                self.note_message = None;
                self.set_chosen(track);
                self.tracks.clip = Some(clip);
                self.tracks.reveal = true;
                self.show_song();
            }
            Err(reason) => self.note_message = Some(refused(path, &reason)),
        }
    }

    /// Asks where to save the chosen clip as a MIDI file.
    pub(super) fn save_clip_midi(&mut self) {
        self.record();
        match self.chosen_part() {
            Some((name, part)) => self.ask_to_save_midi(&name, vec![part]),
            None => self.nothing_to_save("Choose a clip with notes first."),
        }
    }

    /// Asks where to save the whole song as a MIDI file.
    pub(super) fn save_song_midi(&mut self) {
        self.record();
        let song = self.song();
        let parts = song.tracks().map(|(id, _)| part_of(song, id, 0..i64::MAX));
        let parts: Vec<_> = parts.filter(|part| !part.notes.is_empty()).collect();
        if parts.is_empty() {
            return self.nothing_to_save("Add a note first.");
        }
        let name = self.files.name();
        self.ask_to_save_midi(&name, parts);
    }

    /// Whether the chosen clip, and then the song, has notes. Cheap, because the menus ask
    /// this often.
    pub(super) fn has_notes(&self) -> [bool; 2] {
        let clip = self.tracks.clip.and_then(|id| self.song().clip(id));
        [
            clip.is_some_and(|clip| clip.notes().next().is_some()),
            self.song().notes().next().is_some(),
        ]
    }

    /// The chosen clip as it is heard, from its own start, if it has notes that are.
    pub(super) fn chosen_part(&self) -> Option<(String, Part)> {
        let chosen = self.tracks.clip?;
        let song = self.song();
        song.tracks().find_map(|(id, track)| {
            let (_, clip) = track.clips().find(|(clip, _)| *clip == chosen)?;
            let times = clip.times();
            // Swing can take its notes past where it ends, but never past the next clip's.
            let swing = song.swing();
            let heard = swing.heard(times.start)..swing.heard(times.end());
            let part = part_of(song, id, heard);
            (!part.notes.is_empty()).then(|| (track.info().name.clone(), part))
        })
    }

    fn nothing_to_save(&mut self, why: &str) {
        if !self.files.is_asking() {
            self.files.tell("There is nothing to save yet", why);
        }
    }

    fn ask_to_save_midi(&mut self, name: &str, parts: Vec<Part>) {
        let midi = Midi {
            tempo: Some(self.song().tempo()),
            parts,
        };
        match midi_file::write(&midi) {
            Ok(file) => self.files.ask_where_to_save_midi(name, file),
            Err(error) => self
                .files
                .tell("The MIDI file could not be made", &format!("{error}.")),
        }
    }
}

fn refused(path: &Path, reason: &str) -> String {
    let name = drop::short(&drop::file_name(path));
    format!("“{name}” could not be used: {reason}.")
}

fn read(path: &Path) -> Result<Midi, String> {
    let text = |error: io::Error| error.to_string();
    // A pipe or a device could make the app wait for ever.
    if !fs::metadata(path).map_err(text)?.is_file() {
        return Err("it is not an ordinary file".into());
    }
    let midi = fs::File::open(path)
        .and_then(midi_file::read)
        .map_err(text)?;
    if midi.parts.is_empty() {
        return Err(NO_NOTES.into());
    }
    Ok(midi)
}

fn why(error: EditError) -> String {
    match error {
        EditError::TooManyTracks => TOO_MANY_TRACKS.into(),
        EditError::TooManyNotes => "the song would have too many notes".into(),
        EditError::TooManyClips => "the song would have too many clips".into(),
        EditError::TooManyPads => "the song would have too many pads".into(),
        error => error.to_string(),
    }
}

fn is_drums(track: &Track) -> bool {
    track.kind() == Track::RACK || track.kind() == drum_kit::ID
}

/// A clip as long as the whole bars that these notes take, and its notes.
fn clip_of(song: &Song, part: &Part, start: i64) -> Result<Clip, String> {
    let end = part
        .notes
        .iter()
        .map(fq_model::Note::end)
        .max()
        .unwrap_or(0);
    let bar = bar_start(1);
    let length = (end.max(1) + bar - 1) / bar * bar;
    if start.saturating_add(length) > Song::LONGEST {
        return Err("its music would go past the end of the song".into());
    }
    let first = song.new_note_id().number();
    let notes = part.notes.iter().zip(first..);
    let notes = notes.map(|(note, id)| (NoteId::new(id), *note));
    Ok(Clip::new(ClipTimes::new(start, length)).with_notes(notes))
}

/// The edits that bring these parts in at `start`, and the track and clip to show after them.
fn brought_in(
    before: &Song,
    midi: &Midi,
    file: &str,
    over: Option<TrackId>,
    start: i64,
) -> Result<(Vec<Command>, TrackId, ClipId), String> {
    let mut song = before.clone();
    let mut edits = Vec::new();
    let mut edit = |song: &mut Song, command: Command| {
        song.apply(command.clone()).map_err(why)?;
        edits.push(command);
        Ok::<_, String>(())
    };
    if before.notes().next().is_none()
        // Another tempo would move the sounds on the timeline.
        && before.timeline_files().next().is_none()
        && let Some(tempo) = midi.tempo
        && tempo != before.tempo()
    {
        edit(&mut song, Command::SetTempo(tempo))?;
    }

    // One part goes on the track that it is for, if that has room for it.
    if let [part] = &midi.parts[..]
        && let Some((id, track)) = over.and_then(|id| Some((id, before.track(id)?)))
        && !track.is_sound()
        && is_drums(track) == part.drums
    {
        let clip = clip_of(&song, part, start)?;
        let times = clip.times();
        let in_the_way: Vec<_> = track
            .clips()
            .filter(|(_, old)| old.times().start < times.end() && times.start < old.times().end())
            .collect();
        if in_the_way
            .iter()
            .all(|(_, old)| old.notes().next().is_none())
        {
            for (old, _) in in_the_way {
                edit(&mut song, Command::RemoveClip(old))?;
            }
            let clip_id = song.new_clip_id();
            edit(&mut song, Command::AddClip(id, clip_id, Box::new(clip)))?;
            return Ok((edits, id, clip_id));
        }
    }

    // The track that a song starts with makes way, if nothing has been done to it.
    let mut unused = crate::files::is_untouched(before)
        .then(|| before.tracks().next().map(|(id, _)| id))
        .flatten();
    let mut first = None;
    for part in &midi.parts {
        let id = song.new_track_id();
        let clip_id = song.new_clip_id();
        let mut info = song.new_track_info();
        let name = if part.name.is_empty() {
            file
        } else {
            &part.name
        };
        info.name = free_name(&song, name);
        let clip = clip_of(&song, part, start)?;
        let mut track = Track::new(info, song.new_device_id()).with_clip(clip_id, clip);
        if part.drums {
            track = rack::new_rack(&song, track, None);
        }
        // Taken out just before a song would have too many.
        if song.tracks().count() == Song::MOST_TRACKS
            && let Some(old) = unused.take()
        {
            edit(&mut song, Command::RemoveTrack(old))?;
        }
        edit(
            &mut song,
            Command::AddTrack(id, usize::MAX, Box::new(track)),
        )?;
        first.get_or_insert((id, clip_id));
    }
    if let Some(old) = unused {
        edit(&mut song, Command::RemoveTrack(old))?;
    }
    let (track, clip) = first.ok_or(NO_NOTES)?;
    Ok((edits, track, clip))
}

/// What is heard of a track in this stretch of the song, with times from its start.
fn part_of(song: &Song, id: TrackId, range: Range<i64>) -> Part {
    let track = song.track(id);
    let heard = fq_compiler::track_notes(song, id).into_iter();
    let mut notes: Vec<_> = heard
        .filter(|note| range.contains(&note.start))
        .map(|note| fq_model::Note {
            pitch: note.pitch,
            velocity: note.velocity,
            start: note.start - range.start,
            length: note.length,
        })
        .collect();
    notes.sort_by_key(|note| (note.start, note.pitch));
    Part {
        name: track.map_or_else(String::new, |track| track.info().name.clone()),
        drums: track.is_some_and(is_drums),
        notes,
    }
}
