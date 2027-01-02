//! What may be wrong with a song that is about to be exported. Each check is a function of
//! its own, which knows nothing about the screen.

use std::collections::BTreeSet;

use fq_model::{DeviceId, PadId, Song, Track, TrackId, TrackInfo};
use fq_time::{bar_at, bar_start};

/// Where a press on a line goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Go {
    /// Show these tracks.
    Tracks(Vec<TrackId>),
    /// Show these muted tracks in the Mixer.
    Muted(Vec<TrackId>),
    /// Show this pad of a drum track.
    Pad(TrackId, PadId),
    /// Show the card of this effect.
    Effect(TrackId, DeviceId),
    /// Show this place in the song, in ticks.
    Place(i64),
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub words: String,
    pub go: Go,
    /// It is about muted tracks or pads, which a song can be told not to mention.
    pub muted: bool,
}

impl Finding {
    fn new(words: String, go: Go) -> Self {
        Self {
            words,
            go,
            muted: false,
        }
    }
}

/// A sound that the export would leave out, because it cannot be played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost {
    /// The name of the sound.
    pub sound: String,
    /// "is missing" or "is damaged".
    pub trouble: &'static str,
    pub track: TrackId,
    pub pad: Option<PadId>,
}

/// What the app knows that the song does not say.
#[derive(Default)]
pub struct Known {
    pub lost: Vec<Lost>,
    /// Where the song first went over full level when it was last played, in ticks.
    pub over: Option<i64>,
    pub solo: BTreeSet<TrackId>,
}

/// Everything that is wrong, with the most important first.
pub fn check(song: &Song, known: &Known) -> Vec<Finding> {
    let mut found: Vec<_> = lost(&known.lost);
    found.extend(too_loud(known.over));
    found.extend(solo(&known.solo));
    found.extend(muted_tracks(song));
    found.extend(muted_pads(song));
    found.extend(effects_off(song));
    found.extend(effects_unknown(song));
    found.extend(empty_start(song));
    found.extend(past_the_loop(song));
    found
}

pub fn lost(lost: &[Lost]) -> Vec<Finding> {
    let lines = lost.iter().map(|lost| {
        let words = format!("The sound of “{}” {}", lost.sound, lost.trouble);
        let go = match lost.pad {
            Some(pad) => Go::Pad(lost.track, pad),
            None => Go::Tracks(vec![lost.track]),
        };
        Finding::new(words, go)
    });
    lines.collect()
}

pub fn too_loud(over: Option<i64>) -> Option<Finding> {
    let at = over?;
    let bar = bar_at(at) + 1;
    let words = format!("The song went over 0 dB at bar {bar} when it was last played");
    Some(Finding::new(words, Go::Place(bar_start(bar - 1))))
}

pub fn solo(solo: &BTreeSet<TrackId>) -> Option<Finding> {
    let words = "A solo is on. The file will have every track.".to_owned();
    let tracks: Vec<_> = solo.iter().copied().collect();
    (!tracks.is_empty()).then(|| Finding::new(words, Go::Tracks(tracks)))
}

/// Whether anything of this track would be heard if it were not muted.
fn has_sound(track: &Track) -> bool {
    let has_notes = || {
        let mut clips = track.clips();
        clips.any(|(_, clip)| !clip.heard_notes().is_empty())
    };
    track.sound_clips().next().is_some() || has_notes()
}

/// The tracks that the file will have.
fn heard_tracks(song: &Song) -> impl Iterator<Item = (TrackId, &Track)> {
    song.tracks().filter(|(_, track)| {
        let info = track.info();
        !info.muted && info.volume_db > TrackInfo::SILENT_DB && has_sound(track)
    })
}

pub fn muted_tracks(song: &Song) -> Option<Finding> {
    let muted = song.tracks();
    let muted = muted.filter(|(_, track)| track.info().muted && has_sound(track));
    let (ids, names): (Vec<_>, Vec<_>) = muted
        .map(|(id, track)| (id, track.info().name.as_str()))
        .unzip();
    if ids.is_empty() {
        return None;
    }
    let words = match ids.len() {
        1 => format!("1 track is muted: {}", names[0]),
        count => format!("{count} tracks are muted: {}", names.join(", ")),
    };
    Some(Finding {
        muted: true,
        ..Finding::new(words, Go::Muted(ids))
    })
}

/// The muted drum pads that have notes, on tracks that are heard.
pub fn muted_pads(song: &Song) -> Option<Finding> {
    let mut first = None;
    let mut names = Vec::new();
    for (id, track) in heard_tracks(song) {
        let played: BTreeSet<_> = track
            .clips()
            .flat_map(|(_, clip)| clip.heard_notes())
            .map(|(_, note)| note.pitch)
            .collect();
        for (pad_id, pad) in track.pads() {
            let info = pad.info();
            if info.muted && played.contains(&info.note) {
                first.get_or_insert(Go::Pad(id, pad_id));
                names.push(info.name.as_str());
            }
        }
    }
    let words = match names.len() {
        0 => return None,
        1 => format!("1 drum pad is muted: {}", names[0]),
        count => format!("{count} drum pads are muted: {}", names.join(", ")),
    };
    Some(Finding {
        muted: true,
        ..Finding::new(words, first?)
    })
}

/// The effects of heard tracks and their pads that pass `is_one`, with where they are.
fn effects_where(
    song: &Song,
    is_one: impl Fn(&fq_model::Effect) -> bool,
) -> Vec<(TrackId, DeviceId, &str)> {
    let mut found = Vec::new();
    for (id, track) in heard_tracks(song) {
        let pads = track.pads().filter(|(_, pad)| !pad.info().muted);
        let all = track
            .effects()
            .chain(pads.flat_map(|(_, pad)| pad.effects()));
        let ones = all.filter(|(_, effect)| is_one(effect));
        found.extend(ones.map(|(device, _)| (id, device, track.info().name.as_str())));
    }
    found
}

/// Such as "Bass", "Bass and Pad" or "Bass, Keys and Pad". Each name once.
fn on_tracks(found: &[(TrackId, DeviceId, &str)]) -> String {
    let mut seen = BTreeSet::new();
    let names = found.iter().filter(|(id, ..)| seen.insert(*id));
    let names: Vec<_> = names.map(|(.., name)| *name).collect();
    match names.split_last() {
        Some((last, [])) => (*last).to_owned(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

pub fn effects_off(song: &Song) -> Option<Finding> {
    let found = effects_where(song, |effect| !effect.is_on());
    let (track, device, _) = *found.first()?;
    let on = on_tracks(&found);
    let words = match found.len() {
        1 => format!("1 effect is switched off, on {on}"),
        count => format!("{count} effects are switched off, on {on}"),
    };
    Some(Finding::new(words, Go::Effect(track, device)))
}

pub fn effects_unknown(song: &Song) -> Option<Finding> {
    let found = effects_where(song, |effect| fq_devices::create(effect.kind()).is_none());
    let (track, device, _) = *found.first()?;
    let on = on_tracks(&found);
    let words = match found.len() {
        1 => format!("This version cannot play 1 effect, on {on}"),
        count => format!("This version cannot play {count} effects, on {on}"),
    };
    Some(Finding::new(words, Go::Effect(track, device)))
}

/// Where the first sound of the song is heard, in ticks.
fn first_heard(song: &Song) -> Option<i64> {
    let mut first: Option<i64> = None;
    for (_, track) in heard_tracks(song) {
        let muted: BTreeSet<_> = track
            .pads()
            .filter(|(_, pad)| pad.info().muted)
            .map(|(_, pad)| pad.info().note)
            .collect();
        let sounds = track.sound_clips().map(|(_, clip)| clip.times.start);
        let notes = track.clips().flat_map(|(_, clip)| {
            let notes = clip.heard_notes();
            let passes = clip.times().passes().filter_map(|pass| {
                let inside = notes.iter().filter(|(_, note)| {
                    pass.content.contains(&note.start) && !muted.contains(&note.pitch)
                });
                let start = inside.map(|(_, note)| note.start).min()?;
                Some(pass.at + (start - pass.content.start))
            });
            passes.min()
        });
        let here = sounds.chain(notes).min();
        first = first.into_iter().chain(here).min();
    }
    first
}

/// Silence of a bar or more at the start of the file. A file begins where the first clip
/// does, so silence before that clip is not in it.
pub fn empty_start(song: &Song) -> Option<Finding> {
    let clips = song.tracks().flat_map(|(_, track)| {
        let sounds = track.sound_clips().map(|(_, clip)| clip.times.start);
        let notes = track.clips().map(|(_, clip)| clip.times().start);
        notes.chain(sounds)
    });
    let file_starts = clips.min()?;
    let bars = (first_heard(song)? - file_starts) / bar_start(1);
    let words = match bars {
        ..=0 => return None,
        1 => "1 empty bar at the start".to_owned(),
        _ => format!("{bars} empty bars at the start"),
    };
    Some(Finding::new(words, Go::Place(file_starts)))
}

/// Tracks that carry on after the loop, so that the file has more than what repeats.
pub fn past_the_loop(song: &Song) -> Option<Finding> {
    let range = song.loop_range();
    if !range.on {
        return None;
    }
    let end = range.start + range.length;
    let past = heard_tracks(song).filter(|(_, track)| {
        let mut notes = track.clips().flat_map(|(_, clip)| {
            let notes = clip.heard_notes();
            clip.times().passes().filter_map(move |pass| {
                let inside = notes.iter();
                let inside = inside.filter(|(_, note)| pass.content.contains(&note.start));
                let last = inside.map(|(_, note)| note.start).max()?;
                Some(pass.at + (last - pass.content.start))
            })
        });
        let sounds = track.sound_clips();
        let mut sounds = sounds.map(|(_, clip)| clip.whole_end(song.tempo()));
        notes.any(|start| start >= end) || sounds.any(|last| last > end)
    });
    let names: Vec<_> = past.map(|(_, track)| &track.info().name).collect();
    let words = match names.len() {
        0 => return None,
        1 => format!("“{}” ends after the loop", names[0]),
        count => format!("{count} tracks end after the loop"),
    };
    Some(Finding::new(words, Go::Place(end)))
}

#[cfg(test)]
mod tests;
