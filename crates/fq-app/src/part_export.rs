//! A track, or some of its parts, as a song of its own, to be written as a sound file.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use fq_model::{ClipId, Command, Song, SoundTimes, Track, TrackId};

use crate::export::exists;

/// What of a song to write on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    /// A whole track, from bar 1.
    Track(TrackId),
    /// Parts of one track, and whatever lies between the first and the last.
    Parts(Vec<ClipId>),
}

/// A song with only what was held.
pub struct Cut {
    pub song: Song,
    /// Where the file starts, if not at the first part.
    pub from: Option<i64>,
    /// The track's name.
    pub name: String,
}

/// Each clip of a track, of notes or of sound, with the ticks in which it is heard.
fn places(song: &Song, track: &Track) -> Vec<(ClipId, Range<i64>)> {
    let notes = track.clips().map(|(id, clip)| {
        let times = clip.times();
        (id, times.start..times.end())
    });
    let sounds = track
        .sound_places(song.tempo())
        .map(|(id, _, heard)| (id, heard));
    notes.chain(sounds).collect()
}

/// `None` if what was held is no longer in the song.
pub fn cut(song: &Song, held: &Held) -> Option<Cut> {
    let (track, range, from) = match held {
        Held::Track(id) => (*id, 0..Song::LONGEST, Some(0)),
        Held::Parts(ids) => {
            let (id, track) = song.tracks().find(|(_, track)| {
                let all = places(song, track);
                all.iter().any(|(clip, _)| ids.contains(clip))
            })?;
            let all = places(song, track).into_iter();
            let chosen: Vec<_> = all.filter(|(clip, _)| ids.contains(clip)).collect();
            let start = chosen.iter().map(|(_, heard)| heard.start).min()?;
            let end = chosen.iter().map(|(_, heard)| heard.end).max()?;
            (id, start..end, None)
        }
    };
    let mut info = song.track(track)?.info().clone();
    let name = info.name.clone();
    let heard = places(song, song.track(track)?);
    let mut song = song.clone();
    let others: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    for other in others.into_iter().filter(|other| *other != track) {
        song.apply(Command::RemoveTrack(other)).ok()?;
    }
    // Someone who drags a muted track wants to hear it in the file.
    info.muted = false;
    song.apply(Command::ChangeTrack(track, info)).ok()?;
    for (clip, heard) in heard {
        if !range.contains(&heard.start) {
            song.apply(Command::RemoveClip(clip)).ok()?;
            continue;
        }
        // A clip of sound that the next one cuts short stays short without it.
        let Some(sound) = song.sound_clip(clip) else {
            continue;
        };
        let tempo = song.tempo();
        if sound.whole_end(tempo) > heard.end {
            let ticks = (heard.end - heard.start) as f64;
            let per_tick = tempo.samples_per_tick(sound.sound.sample_rate.into());
            let length = (ticks * per_tick).round() as u64;
            let times = SoundTimes {
                length: length.min(sound.times.length),
                ..sound.times
            };
            song.apply(Command::ChangeSoundClip(clip, track, times))
                .ok()?;
        }
    }
    Some(Cut { song, from, name })
}

/// A file name for a track with this name, without what a file name cannot hold.
pub fn file_name(track: &str) -> String {
    let kept = track
        .chars()
        .filter(|c| !matches!(c, '/' | ':' | '\\') && !c.is_control());
    let kept: String = kept.collect();
    // A name that starts with a dot would hide the file.
    let mut name = kept.trim().trim_start_matches('.').trim();
    // Names of files have a limit in bytes.
    while name.len() > 200 {
        let mut letters = name.chars();
        letters.next_back();
        name = letters.as_str();
    }
    let name = if name.is_empty() { "Track" } else { name };
    format!("{name}.wav")
}

/// `wanted`, or else the same name with the first number that no file there has.
pub fn free_place(wanted: &Path) -> PathBuf {
    if !exists(wanted) {
        return wanted.to_owned();
    }
    let stem = wanted.file_stem().unwrap_or_default().to_string_lossy();
    let ending = wanted.extension().unwrap_or_default().to_string_lossy();
    let mut numbered = (2u32..).map(|n| wanted.with_file_name(format!("{stem} {n}.{ending}")));
    numbered
        .find(|place| !exists(place))
        .unwrap_or_else(|| wanted.to_owned())
}

#[cfg(test)]
mod tests {
    use fq_model::{SoundClip, SoundFile};
    use fq_time::TICKS_PER_QUARTER;

    use super::*;

    #[test]
    fn a_file_name_leaves_out_what_it_cannot_hold() {
        assert_eq!(file_name("Bass"), "Bass.wav");
        assert_eq!(file_name("Kick/Snare: one"), "KickSnare one.wav");
        assert_eq!(file_name("..hidden"), "hidden.wav");
        assert_eq!(file_name("/:"), "Track.wav");
        assert_eq!(file_name("Bäss 低音"), "Bäss 低音.wav");
        let long = file_name(&"é".repeat(300));
        assert!(long.len() <= 204 && long.ends_with("é.wav"), "{long}");
    }

    #[test]
    fn clips_of_sound_are_cut_to_what_was_chosen() {
        let mut song = Song::default();
        let id = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id());
        let track = track.with_kind(Track::SOUND);
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        let sound = SoundFile {
            file: "0123456789abcdef.wav".into(),
            name: "Take".into(),
            sample_rate: 48_000,
            frames: 48_000,
        };
        // A second of sound is two beats, so the second clip cuts the first in half.
        let clips = [0, TICKS_PER_QUARTER, 8 * TICKS_PER_QUARTER].map(|start| {
            let clip = song.new_clip_id();
            let times = SoundTimes::whole(start, &sound);
            let sound = sound.clone();
            let add = Command::AddSoundClip(id, clip, Box::new(SoundClip { sound, times }));
            song.apply(add).unwrap();
            clip
        });
        let cut = cut(&song, &Held::Parts(vec![clips[0]])).unwrap();
        assert_eq!(cut.song.tracks().count(), 1);
        let track = cut.song.track(id).unwrap();
        let left: Vec<_> = track
            .sound_clips()
            .map(|(id, clip)| (id, clip.times.length))
            .collect();
        assert_eq!(left, [(clips[0], 24_000)]);
    }

    #[test]
    fn a_taken_name_gets_the_next_number() {
        let folder = std::env::temp_dir().join(format!("fq-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let wanted = folder.join("Bass.wav");
        assert_eq!(free_place(&wanted), wanted);
        std::fs::write(&wanted, "").unwrap();
        assert_eq!(free_place(&wanted), folder.join("Bass 2.wav"));
        std::fs::write(folder.join("Bass 2.wav"), "").unwrap();
        assert_eq!(free_place(&wanted), folder.join("Bass 3.wav"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
