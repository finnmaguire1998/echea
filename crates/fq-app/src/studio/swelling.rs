//! Putting a swell before a note or a piece of sound, as a new piece of sound.

use fq_format::wav;
use fq_model::{ClipId, Command, SoundClip, SoundFile, SoundTimes, Track, TrackId};

use super::{dropping::TOO_MUCH_ON_TIMELINE, tracks::free_name, *};
use crate::swell::{self, Swell};

/// One bar of four quarter notes, in ticks.
const BAR: i64 = 4 * fq_time::TICKS_PER_QUARTER;
/// How long a swell can be, and what each choice is called.
pub const LENGTHS: [(i64, &str); 4] = [
    (BAR / 4, "Quarter bar"),
    (BAR / 2, "Half a bar"),
    (BAR, "One bar"),
    (BAR * 2, "Two bars"),
];
/// The track that swells go on.
const NAME: &str = "Swell";

impl<O: Output> Studio<O> {
    /// Adds a swell of the chosen length that ends where this clip's first note starts, as one
    /// undo step, and says why if it cannot.
    pub(super) fn add_swell(&mut self, clip: ClipId, choice: usize) {
        let Some(&(length, _)) = LENGTHS.get(choice) else {
            return;
        };
        let sounds = self.loader.sounds().clone();
        match swell::render(self.song(), &sounds, clip, length) {
            Ok(swell) => {
                if let Err(why) = self.put_swell(clip, &swell) {
                    self.note_message = Some(why);
                }
            }
            Err(why) => self.note_message = Some(why.words().into()),
        }
    }

    fn put_swell(&mut self, clip: ClipId, swell: &Swell) -> Result<(), String> {
        let Some(media) = self.files.media() else {
            return Err("Save the song first, so that the swell can be kept with it.".into());
        };
        let failed = |error: &dyn std::fmt::Display| format!("The swell was not added: {error}.");
        let mut file = Vec::new();
        wav::write_stereo(&mut file, swell::SAMPLE_RATE, &swell.left, &swell.right)
            .map_err(|error| failed(&error))?;
        let name = media.add(&file, "wav").map_err(|error| failed(&error))?;
        let sound = SoundFile {
            file: name,
            name: "Swell.wav".into(),
            sample_rate: swell::SAMPLE_RATE,
            frames: swell.left.len() as u64,
        };
        if self.check_timeline(std::iter::once(&sound), None).is_err() {
            return Err(TOO_MUCH_ON_TIMELINE.into());
        }
        self.keep_typed_names();
        let song = self.song();
        let Some(source) = song.track_of(clip) else {
            return Ok(());
        };
        // One that is already there, if it has room, or else a new one below the note's.
        let tempo = song.tempo();
        let has_room = |track: &Track| {
            track.is_sound()
                && track.info().name.starts_with(NAME)
                && !track
                    .sound_places(tempo)
                    .any(|(_, _, place)| place.start < swell.onset && place.end > swell.start)
        };
        let there = song.tracks().find(|(_, track)| has_room(track));
        let id = song.new_clip_id();
        let piece = SoundClip {
            times: SoundTimes::whole(swell.start, &sound),
            sound,
        };
        let (track, command): (TrackId, _) = match there {
            Some((track, _)) => (track, Command::AddSoundClip(track, id, Box::new(piece))),
            None => {
                let track = song.new_track_id();
                let mut info = song.new_track_info();
                info.name = free_name(song, NAME);
                if let Some(from) = song.track(source) {
                    info.volume_db = from.info().volume_db;
                    info.pan = from.info().pan;
                }
                let new = Track::new(info, song.new_device_id())
                    .with_kind(Track::SOUND)
                    .with_sound_clip(id, piece);
                let place = song.tracks().position(|(other, _)| other == source);
                let place = place.map_or(usize::MAX, |place| place + 1);
                (track, Command::AddTrack(track, place, Box::new(new)))
            }
        };
        self.history
            .apply_to(None, &[command])
            .map_err(|error| failed(&error))?;
        self.show_clip(track, id);
        Ok(())
    }
}
