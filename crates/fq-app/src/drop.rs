//! What dropping files on the window would do, and the box that says so meanwhile.
//!
//! [`plan`] decides both what happens and what the box says, so they always agree.

use std::path::{Path, PathBuf};

use fq_devices::sampler;
use fq_gfx::{Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_model::{ClipId, PadId, Song, SoundFile, Track, TrackId, TrackInfo};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, bar_at, bar_start};
use fq_ui::look::{self, Theme};

use crate::{
    rack::{empty_notes, first_empty},
    track_list::{FULL, shorten},
};

pub const ADDS_PACK: &str = "Let go to add these instruments.";
pub const ADDS_MIDI: &str = "Let go to add these notes.";
pub const FOLDER: &str = "Drop sound files, not a folder.";
pub const NOWHERE: &str = "There is nowhere to keep this sound. Save the song first.";
pub const FULL_RACK: &str = "A drum track can have 64 pads.";
pub const ALL_PADS: &str = "A song can have 256 pads.";
pub const NO_PADS_ABOVE: &str = "There are not enough empty pads from here on.";

/// The most characters of a file's or a track's name in a sentence.
const NAME_IN_WORDS: usize = 40;
/// The letters of a name beside the Share button, in the widths of `width_of`.
const WIDTH_BESIDE_SHARE: i32 = 120;
/// What a file or track is called if its name has nothing to show.
const NO_NAME: &str = "Sound";

/// The height of the box, and the room beside its words.
pub const HEIGHT: f32 = 36.0;
const PADDING: f32 = 14.0;
/// The line around the box and around what would change.
const EDGE: f32 = 1.5;

/// The files that someone drags or has chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    /// In the order of their names.
    pub paths: Vec<PathBuf>,
    /// How many more were folders.
    pub folders: usize,
}

impl Files {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        let mut files = Self::default();
        paths.into_iter().for_each(|path| files.add(path));
        files
    }

    /// Asks the disk whether it is a folder, so call this once for each file.
    pub fn add(&mut self, path: PathBuf) {
        if path.is_dir() {
            self.folders += 1;
            return;
        }
        let key = |path: &Path| (file_name(path).to_lowercase(), path.to_owned());
        let place = self.paths.partition_point(|other| key(other) <= key(&path));
        self.paths.insert(place, path);
    }
}

/// Whether the name says that this is a MIDI file.
pub fn is_midi(path: &Path) -> bool {
    path.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case("mid") || ending.eq_ignore_ascii_case("midi")
    })
}

/// What files are held over or were chosen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// This track, or its sound.
    Track(TrackId),
    /// The pad of this drum rack that plays this note. It may be empty.
    Pad(TrackId, u8),
    /// This place on the timeline: on the row of that track, or on none of them.
    Time(Option<TrackId>, i64),
    /// The file of this clip of sound, which is to be found again.
    Find(ClipId),
    /// This clip alone gets another file.
    ReplaceClip(ClipId),
}

/// What a drop would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Give this track the only file.
    Replace(TrackId),
    /// Give this pad the only file.
    ReplacePad(PadId),
    /// Make a pad for each file, on the empty ones of this track from this note on.
    AddPads(TrackId, u8),
    /// Make a track for each file, which notes play.
    Add,
    /// Put the only file on this sound track, from this tick.
    Clip(TrackId, i64),
    /// Make a sound track for each file, all starting at this tick, just below that track
    /// or after all of them.
    SoundTracks(Option<TrackId>, i64),
    /// Play the only file wherever the timeline plays the file with this name in `media/`.
    Find(String),
    /// The clip that gets another file.
    ReplaceClip(ClipId),
    /// Nothing. The label says why.
    Nothing,
}

/// What dropping these files would do, and the words for it. `over` is where the pointer is.
/// `can_keep` is whether there is a place for sounds.
pub fn plan(song: &Song, files: &Files, over: Option<Over>, can_keep: bool) -> (Plan, String) {
    let nothing = |why: &str| (Plan::Nothing, why.to_owned());
    let [first, ..] = &files.paths[..] else {
        return nothing(FOLDER);
    };
    let is_pack = |path: &PathBuf| {
        let ending = path.extension();
        ending.is_some_and(|ending| ending.eq_ignore_ascii_case("zip"))
    };
    if files.paths.iter().all(is_pack) {
        return nothing(ADDS_PACK);
    }
    if files.paths.iter().all(|path| is_midi(path)) {
        return nothing(ADDS_MIDI);
    }
    if !can_keep {
        return nothing(NOWHERE);
    }
    let is_one = files.paths.len() + files.folders == 1;
    if let Some(Over::Time(track, at)) = over {
        return on_timeline(song, files, track, at, is_one);
    }
    if let Some(Over::ReplaceClip(clip)) = over {
        return match (song.sound_clip(clip), is_one) {
            (Some(old), true) => (
                Plan::ReplaceClip(clip),
                format!("Replace “{}”", short(&old.sound.name)),
            ),
            _ => nothing("Choose one file."),
        };
    }
    if let Some(Over::Find(clip)) = over {
        return match (song.sound_clip(clip), is_one) {
            (Some(clip), true) => (
                Plan::Find(clip.sound.file.clone()),
                format!("Find “{}”", short(&clip.sound.name)),
            ),
            _ => nothing("Choose one file."),
        };
    }
    let (id, note) = match over {
        Some(Over::Track(id)) => (Some(id), None),
        Some(Over::Pad(id, note)) => (Some(id), Some(note)),
        Some(Over::Time(..) | Over::Find(_) | Over::ReplaceClip(_)) | None => (None, None),
    };
    let track = id.and_then(|id| Some((id, song.track(id)?)));
    if let Some((id, track)) = track.filter(|(_, track)| track.kind() == Track::RACK) {
        let mut pads = track.pads();
        let pad = pads.find(|(_, pad)| Some(pad.info().note) == note);
        if let Some((pad_id, pad)) = pad.filter(|_| is_one) {
            let name = short(&pad.info().name);
            return (Plan::ReplacePad(pad_id), format!("Replace “{name}”"));
        }
        let count = files.paths.len();
        if track.pads().count() + count > Track::MOST_PADS {
            return nothing(FULL_RACK);
        }
        if song.tracks().map(|(_, t)| t.pads().count()).sum::<usize>() + count > Song::MOST_PADS {
            return nothing(ALL_PADS);
        }
        let from = note.unwrap_or(first_empty(track));
        if empty_notes(track, from).count() < count {
            return nothing(NO_PADS_ABOVE);
        }
        let label = match count {
            1 => format!("New pad: “{}”", short(&track_name(first))),
            _ => format!("{count} new pads"),
        };
        return (Plan::AddPads(id, from), label);
    }
    if let Some((id, track)) = track.filter(|(_, track)| is_one && track.kind() == sampler::ID) {
        let name = short(&track.info().name);
        return (Plan::Replace(id), format!("Replace the sound of “{name}”"));
    }
    if song.tracks().count() + files.paths.len() > Song::MOST_TRACKS {
        return nothing(FULL);
    }
    let label = match files.paths.len() {
        1 => format!("New track: play “{}” as notes", short(&track_name(first))),
        count => format!("{count} new tracks"),
    };
    (Plan::Add, label)
}

/// [`plan`] for a place on the timeline.
fn on_timeline(
    song: &Song,
    files: &Files,
    track: Option<TrackId>,
    at: i64,
    is_one: bool,
) -> (Plan, String) {
    let found = track.and_then(|id| Some((id, song.track(id)?)));
    let place = place_words(at);
    let name = short(&track_name(&files.paths[0]));
    if let Some((id, track)) = found.filter(|(_, track)| is_one && track.is_sound()) {
        let on = short(&track.info().name);
        return (Plan::Clip(id, at), format!("“{name}” on {on} at {place}"));
    }
    let count = files.paths.len();
    if song.tracks().count() + count > Song::MOST_TRACKS {
        return (Plan::Nothing, FULL.to_owned());
    }
    let label = match count {
        1 => format!("New track: “{name}” at {place}"),
        count => format!("{count} new tracks at {place}"),
    };
    (Plan::SoundTracks(found.map(|(id, _)| id), at), label)
}

/// A place in words: "bar 5", or "bar 5.3" between two bar lines.
fn place_words(at: i64) -> String {
    let bar = bar_at(at);
    let past = at - bar_start(bar);
    if past == 0 {
        return format!("bar {}", bar + 1);
    }
    let beat = past / TICKS_PER_QUARTER + 1;
    let sixteenth = past % TICKS_PER_QUARTER / TICKS_PER_SIXTEENTH;
    match sixteenth {
        0 => format!("bar {}.{beat}", bar + 1),
        _ => format!("bar {}.{beat}.{}", bar + 1, sixteenth + 1),
    }
}

/// A name in a sentence, which ends in "…" if some was left out.
pub fn short(name: &str) -> String {
    cut(name, NAME_IN_WORDS)
}

/// Shorter still, for what is said beside the Share button, which leaves less room. It
/// allows for how wide the letters are, so that the widest names are cut soonest.
pub fn shorter(name: &str) -> String {
    let mut room = WIDTH_BESIDE_SHARE;
    let kept = name.chars().take_while(|&letter| {
        room -= width_of(letter);
        room >= 0
    });
    cut(name, kept.count())
}

/// About how wide a letter is, in fifths of a small one.
fn width_of(letter: char) -> i32 {
    match letter {
        'W' | 'M' | 'm' | 'w' | '@' | '%' => 9,
        _ if letter.is_uppercase() || letter.is_ascii_digit() || letter == '_' => 7,
        _ if letter.is_ascii() => 5,
        _ => 10,
    }
}

fn cut(name: &str, most: usize) -> String {
    let start: String = name.chars().take(most).collect();
    if start.len() < name.len() {
        format!("{}…", start.trim_end())
    } else {
        start
    }
}

/// What the song calls this file.
pub fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    clean(&name, SoundFile::MOST_NAME)
}

/// What a pad with this file is called, and a track before a number that makes it the only one.
pub fn track_name(path: &Path) -> String {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    clean(&name, TrackInfo::MOST_NAME)
}

fn clean(name: &str, most: usize) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(most).collect();
    let name = name.trim_end();
    if name.is_empty() { NO_NAME } else { name }.to_owned()
}

/// Says what a drop would do, over the place where it would.
pub struct Sign {
    pub label: String,
    /// The box goes here. If this is much higher than the box, it also gets a line around it.
    pub place: Rect,
    /// More places that would change, which each get a line around them.
    pub also: Vec<Rect>,
    /// The box is only as wide as its words, and stays inside this.
    within: Option<Rect>,
    /// The width that the words were made for.
    shaped: Option<(TextLayout, f32)>,
}

impl Sign {
    pub fn new(label: String, place: Rect) -> Self {
        Self {
            label,
            place,
            also: Vec::new(),
            within: None,
            shaped: None,
        }
    }

    /// A line round `strip`, and a box over it that is as wide as its words need.
    pub fn over(label: String, strip: Rect, window: f32, text: &mut TextSystem) -> Self {
        let words = text.layout(&label, look::STRONG_TEXT, None).width();
        let w = (words.ceil() + 2.0 * PADDING).min(window);
        let x = (strip.x + (strip.w - w) / 2.0).clamp(0.0, window - w);
        let y = strip.y + (strip.h - HEIGHT) / 2.0;
        let mut sign = Self::new(label, Rect::new(x, y, w, HEIGHT));
        sign.also.push(strip);
        sign
    }

    /// A box that starts at `place` but is moved to stay inside `within`.
    pub fn beside(label: String, place: Rect, within: Rect) -> Self {
        Self {
            within: Some(within),
            ..Self::new(label, place)
        }
    }

    /// Call this before painting, and after the window changes.
    pub fn shape(&mut self, text: &mut TextSystem) {
        let width = (self.place.w - 2.0 * PADDING).max(0.0);
        if self.shaped.as_ref().is_none_or(|(_, old)| *old != width) {
            let shaped = shorten(&self.label, look::STRONG_TEXT, width, text).1;
            self.shaped = Some((shaped, width));
        }
    }

    /// Where the box is.
    pub fn area(&self) -> Rect {
        let Rect { x, y, w, h } = self.place;
        if let Some(within) = self.within {
            let words = self.shaped.as_ref().map_or(0.0, |(text, _)| text.width());
            let wide = (words + 2.0 * PADDING).min(within.w);
            let x = x.min(within.x + within.w - wide).max(within.x);
            let y = y.min(within.y + within.h - h).max(within.y);
            return Rect::new(x, y, wide, h);
        }
        if !self.is_inside() {
            return self.place;
        }
        let words = self.shaped.as_ref().map_or(0.0, |(text, _)| text.width());
        let wide = (words + 2.0 * PADDING).min(w);
        Rect::new(x + (w - wide) / 2.0, y + (h - HEIGHT) / 2.0, wide, HEIGHT)
    }

    /// Whether the box is only a part of the place.
    fn is_inside(&self) -> bool {
        self.place.h > 2.0 * HEIGHT
    }

    pub fn paint(&self, theme: Theme, scene: &mut Scene) {
        let quad = |rect, fill| Primitive::Quad {
            rect,
            radius: look::RADIUS,
            fill,
            border: EDGE,
            border_color: theme.accent(),
        };
        let whole = self.is_inside().then_some(self.place);
        for place in whole.iter().chain(&self.also) {
            scene.push(quad(*place, fq_gfx::Color::TRANSPARENT));
        }
        let area = self.area();
        scene.push(quad(area, theme.control()));
        if let Some((text, _)) = &self.shaped {
            scene.push(Primitive::Text {
                layout: text.clone(),
                origin: [area.x + PADDING, area.y + (area.h - text.height()) / 2.0],
                color: theme.text(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use fq_devices::drum_kit;
    use fq_model::{Command, Track};

    use super::*;

    /// A synth, drums, a sampler called "Kick 04", and an instrument from the future.
    fn song() -> (Song, [TrackId; 4]) {
        let mut song = Song::default();
        for (kind, name) in [
            (drum_kit::ID, "Drums"),
            (sampler::ID, "Kick 04"),
            ("freequency.organ", "Organ"),
        ] {
            add(&mut song, kind, name);
        }
        let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        (song, ids.try_into().unwrap())
    }

    fn add(song: &mut Song, kind: &str, name: &str) {
        let mut info = song.new_track_info();
        info.name = name.into();
        let track = Track::new(info, song.new_device_id()).with_kind(kind);
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
    }

    fn files(names: &[&str]) -> Files {
        let folder = Path::new("/no such folder");
        Files::new(names.iter().map(|name| folder.join(name)).collect())
    }

    #[test]
    fn one_file_replaces_only_the_sound_of_a_sampler() {
        let (song, [synth, drums, sampler, organ]) = song();
        let one = files(&["Snare.wav"]);
        assert_eq!(
            plan(&song, &one, Some(Over::Track(sampler)), true),
            (
                Plan::Replace(sampler),
                "Replace the sound of “Kick 04”".into()
            )
        );
        for over in [None, Some(synth), Some(drums), Some(organ)] {
            assert_eq!(
                plan(&song, &one, over.map(Over::Track), true),
                (Plan::Add, "New track: play “Snare” as notes".into())
            );
        }
        // A track that has gone meanwhile.
        let gone = Some(Over::Track(TrackId::new(99)));
        assert_eq!(plan(&song, &one, gone, true).0, Plan::Add);
    }

    #[test]
    fn several_files_make_tracks_anywhere() {
        let (song, tracks) = song();
        let three = files(&["b.wav", "a.wav", "C.wav"]);
        let overs = tracks.map(Some).into_iter().chain([None]);
        for over in overs {
            assert_eq!(
                plan(&song, &three, over.map(Over::Track), true),
                (Plan::Add, "3 new tracks".into())
            );
        }
        let names: Vec<_> = three.paths.iter().map(|path| file_name(path)).collect();
        assert_eq!(names, ["a.wav", "b.wav", "C.wav"]);
    }

    #[test]
    fn a_full_song_only_takes_another_sound_for_a_sampler() {
        let (mut song, [synth, _, sampler, _]) = song();
        while song.tracks().count() < Song::MOST_TRACKS - 1 {
            add(&mut song, Track::SYNTH, "More");
        }
        let (one, two) = (files(&["a.wav"]), files(&["a.wav", "b.wav"]));
        assert_eq!(
            plan(&song, &one, Some(Over::Track(synth)), true).0,
            Plan::Add
        );
        let full = (Plan::Nothing, FULL.to_owned());
        assert_eq!(plan(&song, &two, Some(Over::Track(synth)), true), full);
        add(&mut song, Track::SYNTH, "Last");
        assert_eq!(plan(&song, &one, None, true), full);
        assert_eq!(plan(&song, &two, Some(Over::Track(sampler)), true), full);
        assert_eq!(
            plan(&song, &one, Some(Over::Track(sampler)), true).0,
            Plan::Replace(sampler)
        );
    }

    #[test]
    fn a_song_has_a_limit_of_pads() {
        let mut song = Song::default();
        let mut rack = |pads: u8| {
            let id = song.new_track_id();
            let track = Track::new(song.new_track_info(), song.new_device_id());
            let track = track.with_kind(Track::RACK);
            song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
                .unwrap();
            for note in 36..36 + pads {
                let pad = Box::new(crate::rack::drum_pad(&song, 0, note, 0, 0));
                song.apply(Command::AddPad(id, song.new_pad_id(), pad))
                    .unwrap();
            }
            id
        };
        for _ in 0..3 {
            rack(64);
        }
        let last = [rack(62), rack(1)][1];
        let on = |note| Some(Over::Pad(last, note));
        let (one, two) = (files(&["a.wav"]), files(&["a.wav", "b.wav"]));
        assert_eq!(plan(&song, &one, on(40), true).0, Plan::AddPads(last, 40));
        let full = (Plan::Nothing, ALL_PADS.to_owned());
        assert_eq!(plan(&song, &two, on(40), true), full);
        let replaced = plan(&song, &one, on(36), true).0;
        assert!(matches!(replaced, Plan::ReplacePad(_)));
    }

    #[test]
    fn folders_and_songs_without_a_place_are_refused() {
        let (song, [_, _, sampler, _]) = song();
        let folder = std::env::temp_dir();
        let only = Files::new(vec![folder.clone()]);
        assert_eq!(
            plan(&song, &only, Some(Over::Track(sampler)), true),
            (Plan::Nothing, FOLDER.into())
        );
        // The others still go in, and never into the track below the pointer.
        let mixed = Files::new(vec![folder, "/no such folder/Kick.wav".into()]);
        assert_eq!(
            plan(&song, &mixed, Some(Over::Track(sampler)), true).0,
            Plan::Add
        );
        assert_eq!(
            plan(&song, &files(&["a.wav"]), Some(Over::Track(sampler)), false),
            (Plan::Nothing, NOWHERE.into())
        );
    }

    #[test]
    fn names_fit_the_song() {
        let name = |name: &str| track_name(Path::new(name));
        assert_eq!(name("/a/Kick 04.wav"), "Kick 04");
        assert_eq!(name("Kick.04.wav"), "Kick.04");
        assert_eq!(name("Kick"), "Kick");
        assert_eq!(name("  .wav"), "Sound");
        assert_eq!(name("a\nb.wav"), "ab");
        assert_eq!(name(&"é".repeat(120)), "é".repeat(100));
        assert_eq!(file_name(Path::new("/a/Kick 04.wav")), "Kick 04.wav");
        assert_eq!(file_name(Path::new(&"é".repeat(300))), "é".repeat(255));
        assert_eq!(short(&"a".repeat(41)), format!("{}…", "a".repeat(40)));
    }

    #[test]
    fn the_sign_stays_in_its_place() {
        let mut text = TextSystem::default();
        let long = format!("Replace the sound of “{}”", "Kick ".repeat(9));
        for place in [
            Rect::new(10.0, 20.0, 300.0, 36.0),
            Rect::new(10.0, 20.0, 180.0, 400.0),
            Rect::new(0.0, 0.0, 900.0, 260.0),
        ] {
            let mut sign = Sign::new(long.clone(), place);
            sign.shape(&mut text);
            let area = sign.area();
            assert!(area.x >= place.x && area.x + area.w <= place.x + place.w + 0.01);
            assert!(area.y >= place.y && area.y + area.h <= place.y + place.h);
            let words = sign.shaped.as_ref().unwrap().0.width();
            assert!(words + 2.0 * PADDING <= area.w + 0.01);
        }
    }
}
