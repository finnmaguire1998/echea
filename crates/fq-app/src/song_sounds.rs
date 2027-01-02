//! The recordings that a song uses, each once, with who plays it and where it came from. This
//! knows nothing about widgets.

use fq_model::{PadId, Recorded, Song, SoundFile, SoundNote, TrackId};

const NOT_KNOWN: &str = "Not known";

/// The pack that a recorded instrument came from, as far as it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub pack: String,
    pub licence: Option<String>,
}

/// One sound, or one recorded instrument with all of its recordings.
#[derive(Clone, Debug, PartialEq)]
pub struct Used {
    pub name: String,
    /// How long a sound is, or how many recordings an instrument has.
    pub length: String,
    /// The tracks and pads that play it, from the top. Never empty.
    pub by: Vec<String>,
    /// The first of them.
    pub first: (TrackId, Option<PadId>),
    pub missing: bool,
    pub from: From,
}

#[derive(Clone, Debug, PartialEq)]
pub enum From {
    /// A file of the user's own, by its name in `media/`, which is what a note is kept under.
    Own { file: String },
    /// A recorded instrument, which only a pack can bring. `None` if that pack is not here.
    Pack(Option<Origin>),
}

/// Every sound of the song. Those that are missing come first, and otherwise they are in the
/// order of the tracks. `origin` finds the pack of an instrument, and `has` says whether a
/// file in `media/` is there.
pub fn list(
    song: &Song,
    origin: impl Fn(&Recorded) -> Option<Origin>,
    has: impl Fn(&str) -> bool,
) -> Vec<Used> {
    let mut all: Vec<Used> = Vec::new();
    // What each entry is of, to find it again.
    let mut seen: Vec<Vec<&str>> = Vec::new();
    // Who was last named in each.
    let mut last: Vec<(TrackId, Option<PadId>)> = Vec::new();
    for (track_id, track) in song.tracks() {
        let name = &track.info().name;
        let sampler = track.zone().map(|zone| (zone, name.clone(), None));
        let pads = track.pads().filter_map(|(id, pad)| {
            let by = format!("{name} (pad {})", pad.info().name);
            Some((pad.zone()?, by, Some(id)))
        });
        let zones = sampler.into_iter().chain(pads);
        let zones = zones.map(|(zone, by, pad)| (&zone.sound, by, pad));
        let clips = track.sound_clips();
        let clips = clips.map(|(_, clip)| (&clip.sound, name.clone(), None::<PadId>));
        for (sound, by, pad) in zones.chain(clips) {
            let key = vec![sound.file.as_str()];
            if let Some(at) = seen.iter().position(|one| *one == key) {
                // A track can play one file in many clips.
                if last[at] != (track_id, pad) {
                    all[at].by.push(by);
                    last[at] = (track_id, pad);
                }
                continue;
            }
            seen.push(key);
            last.push((track_id, pad));
            all.push(Used {
                name: sound.name.clone(),
                length: duration(sound),
                by: vec![by],
                first: (track_id, pad),
                missing: !has(&sound.file),
                from: From::Own {
                    file: sound.file.clone(),
                },
            });
        }
        if let Some(recorded) = track.recorded() {
            let files = recorded.recordings.iter();
            let mut key: Vec<_> = files.map(|one| one.sound.file.as_str()).collect();
            key.sort_unstable();
            key.dedup();
            // A file of the user's own with the same sound stays an entry of its own.
            key.push("");
            if let Some(at) = seen.iter().position(|one| *one == key) {
                all[at].by.push(name.clone());
                continue;
            }
            let count = key.len() - 1;
            let s = if count == 1 { "" } else { "s" };
            all.push(Used {
                name: recorded.name.clone(),
                length: format!("{count} recording{s}"),
                by: vec![name.clone()],
                first: (track_id, None),
                missing: !key[..count].iter().all(|file| has(file)),
                from: From::Pack(origin(recorded)),
            });
            seen.push(key);
            last.push((track_id, None));
        }
    }
    // The sort keeps the order of the tracks.
    all.sort_by_key(|used| !used.missing);
    all
}

fn duration(sound: &SoundFile) -> String {
    let seconds = sound.frames as f64 / f64::from(sound.sample_rate.max(1));
    if seconds < 59.95 {
        format!("{seconds:.1} s")
    } else {
        let whole = seconds.round() as u64;
        format!("{} min {} s", whole / 60, whole % 60)
    }
}

impl Used {
    /// Its first line.
    pub fn title(&self) -> String {
        let missing = if self.missing { "Missing: " } else { "" };
        format!("{missing}{}, {}", self.name, self.length)
    }

    pub fn users(&self) -> String {
        format!("Used by {}", self.by.join(", "))
    }

    /// Where it came from, without what can be typed.
    pub fn origin(&self) -> String {
        match &self.from {
            From::Own { .. } => "Your own file".into(),
            From::Pack(Some(origin)) => format!(
                "From the pack “{}”. Licence: {}",
                origin.pack,
                origin.licence.as_deref().unwrap_or(NOT_KNOWN)
            ),
            From::Pack(None) => {
                format!("From a sound pack that is not on this computer. Licence: {NOT_KNOWN}")
            }
        }
    }
}

/// The whole list, one line for each sound.
pub fn as_text(song: &Song, all: &[Used]) -> String {
    let line = |used: &Used| {
        let mut line = format!("{}. {}. {}.", used.title(), used.users(), used.origin());
        if let From::Own { file } = &used.from {
            let none = SoundNote::default();
            let note = song.sound_note(file).unwrap_or(&none);
            let or_not = |text: &str| {
                if text.is_empty() {
                    NOT_KNOWN.to_owned()
                } else {
                    text.to_owned()
                }
            };
            let (source, licence) = (or_not(&note.source), or_not(&note.licence));
            line += &format!(" Source: {source}. Licence: {licence}.");
        }
        line
    };
    all.iter().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use fq_model::{
        ClipId, Command, DeviceId, Pad, PadInfo, Recording, SoundClip, SoundTimes, Track,
        TrackInfo, Zone,
    };

    use super::*;

    const KICK: &str = "85944171f73967e8.wav";
    const FLUTE: &str = "1111111111111111.ogg";

    fn sound(file: &str, name: &str) -> SoundFile {
        SoundFile {
            file: file.into(),
            name: name.into(),
            sample_rate: 48_000,
            frames: 24_000,
        }
    }

    fn add(song: &mut Song, name: &str, build: impl FnOnce(Track) -> Track) {
        let info = TrackInfo {
            name: name.into(),
            ..song.new_track_info()
        };
        let track = build(Track::new(info, song.new_device_id()));
        let id = song.new_track_id();
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
    }

    fn sampler(track: Track) -> Track {
        let zone = Zone::whole(sound(KICK, "Kick 04.wav"));
        track.with_kind("freequency.sampler").with_zone(Some(zone))
    }

    fn flute(track: Track) -> Track {
        let recording = Recording {
            sound: sound(FLUTE, "060.ogg"),
            key: 60,
            keys: (0, 127),
            soft: false,
            cents: 0.0,
            gain_db: 0.0,
            repeat: None,
            plays_on: false,
        };
        let recorded = Recorded {
            name: "Flute, plain".into(),
            recordings: vec![recording],
        };
        track
            .with_kind(Track::RECORDED)
            .with_recorded(Some(Arc::new(recorded)))
    }

    fn song() -> Song {
        let mut song = Song::default();
        add(&mut song, "Bass", sampler);
        add(&mut song, "Flute", flute);
        add(&mut song, "Lead", sampler);
        add(&mut song, "Drums", |track| {
            let info = PadInfo {
                note: 36,
                name: "Boom".into(),
                color: 0,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                cut_by: Default::default(),
            };
            let zone = Zone::whole(sound(KICK, "Kick 04.wav"));
            let pad = Pad::new(info, DeviceId::new(100))
                .with_kind("freequency.sampler")
                .with_zone(Some(zone));
            track.with_kind(Track::RACK).with_pad(PadId::new(0), pad)
        });
        song
    }

    #[test]
    fn a_sound_on_several_tracks_and_pads_is_listed_once_with_all_of_them() {
        let all = list(&song(), |_| None, |_| true);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].title(), "Kick 04.wav, 0.5 s");
        assert_eq!(all[0].users(), "Used by Bass, Lead, Drums (pad Boom)");
        assert_eq!(all[1].title(), "Flute, plain, 1 recording");
        assert_eq!(all[1].users(), "Used by Flute");
    }

    #[test]
    fn a_sound_on_the_timeline_is_listed_with_its_track_once() {
        let mut song = song();
        let kick = sound(KICK, "Kick 04.wav");
        add(&mut song, "Loops", |track| {
            let clip = |start| SoundClip {
                sound: kick.clone(),
                times: SoundTimes::whole(start, &kick),
            };
            track
                .with_kind(Track::SOUND)
                .with_sound_clip(ClipId::new(50), clip(0))
                .with_sound_clip(ClipId::new(51), clip(96_000))
        });
        let all = list(&song, |_| None, |_| true);
        assert_eq!(all.len(), 2);
        assert_eq!(
            all[0].users(),
            "Used by Bass, Lead, Drums (pad Boom), Loops"
        );
    }

    #[test]
    fn two_tracks_with_the_same_name_are_both_named() {
        let mut song = Song::default();
        add(&mut song, "Bass", sampler);
        add(&mut song, "Bass", sampler);
        let all = list(&song, |_| None, |_| true);
        assert_eq!(all[0].users(), "Used by Bass, Bass");
    }

    #[test]
    fn what_is_missing_is_at_the_top_and_marked() {
        let all = list(&song(), |_| None, |file| file != FLUTE);
        assert_eq!(all[0].title(), "Missing: Flute, plain, 1 recording");
        assert!(!all[1].missing);
    }

    #[test]
    fn the_text_has_one_line_for_each_sound_with_what_is_known() {
        let mut song = song();
        let note = SoundNote {
            source: "My kitchen".into(),
            licence: String::new(),
        };
        song.apply(Command::SetSoundNote(KICK.into(), note))
            .unwrap();
        let origin = Origin {
            pack: "Orchestra".into(),
            licence: Some("CC0".into()),
        };
        let all = list(&song, |_| Some(origin.clone()), |_| true);
        assert_eq!(
            as_text(&song, &all),
            "Kick 04.wav, 0.5 s. Used by Bass, Lead, Drums (pad Boom). Your own file. \
             Source: My kitchen. Licence: Not known.\n\
             Flute, plain, 1 recording. Used by Flute. From the pack “Orchestra”. Licence: CC0."
        );
        let all = list(&song, |_| None, |_| true);
        assert!(all[1].origin().ends_with("Licence: Not known"));
    }

    #[test]
    fn a_long_sound_is_timed_in_minutes() {
        let mut long = sound(KICK, "a");
        long.frames = 48_000 * 65;
        assert_eq!(duration(&long), "1 min 5 s");
    }
}
