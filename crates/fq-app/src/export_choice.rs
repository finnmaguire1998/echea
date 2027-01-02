//! Which part of a song to export, and remembering the last export of each song on this
//! Mac, for "Export again". None of this is part of the song.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fq_compiler::Stretch;
use fq_format::SongId;
use fq_model::Song;
use fq_time::bar_start;

use crate::export;

/// The last bar that can be typed, which is as far as a song can go.
pub const LAST_BAR: i64 = 1_000;

/// Which part of the song to write.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Which {
    #[default]
    Whole,
    Loop,
    Bars,
}

/// What was chosen in the menu beside Export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub which: Which,
    /// The first and last bars, counted from 1. `None` until bars are chosen.
    pub bars: Option<(i64, i64)>,
    /// Whether to let the last sounds fade, after the loop.
    pub fade_loop: bool,
    /// The same, after bars.
    pub fade_bars: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            which: Which::Whole,
            bars: None,
            fade_loop: false,
            fade_bars: true,
        }
    }
}

/// The bar that this tick is in, counted from 1.
fn bar_of(tick: i64) -> i64 {
    tick.max(0) / bar_start(1) + 1
}

/// The first and last bars that the song's clips are in.
pub fn song_bars(song: &Song) -> (i64, i64) {
    let starts = song.tracks().flat_map(|(_, track)| {
        let sounds = track.sound_clips().map(|(_, clip)| clip.times.start);
        track
            .clips()
            .map(|(_, clip)| clip.times().start)
            .chain(sounds)
    });
    let first = starts.min();
    let first = bar_of(first.unwrap_or(0));
    (first, bar_of(song.end() - 1).max(first))
}

impl Choice {
    /// What the boxes start with.
    pub fn bars_or_song(&self, song: &Song) -> (i64, i64) {
        self.bars.unwrap_or_else(|| song_bars(song))
    }

    /// `None` for the whole song.
    pub fn stretch(&self, song: &Song) -> Option<Stretch> {
        match self.which {
            Which::Whole => None,
            Which::Loop => {
                let range = song.loop_range();
                Some(Stretch {
                    from: range.start,
                    to: range.start + range.length,
                    ring_out: self.fade_loop,
                })
            }
            Which::Bars => {
                let (first, last) = self.bars_or_song(song);
                Some(Stretch {
                    from: bar_start(first - 1),
                    to: bar_start(last),
                    ring_out: self.fade_bars,
                })
            }
        }
    }

    /// What goes after the song's name in the file's name, such as "bars 9 to 16". Empty
    /// for the whole song.
    pub fn words(&self, song: &Song) -> String {
        let Some(stretch) = self.stretch(song) else {
            return String::new();
        };
        match (bar_of(stretch.from), bar_of(stretch.to - 1)) {
            (first, last) if first == last => format!("bar {first}"),
            (first, last) => format!("bars {first} to {last}"),
        }
    }

    /// Whether "Let the last sounds fade" is ticked. The whole song always does.
    pub fn fades(&self) -> bool {
        match self.which {
            Which::Whole => true,
            Which::Loop => self.fade_loop,
            Which::Bars => self.fade_bars,
        }
    }

    pub fn toggle_fade(&mut self) {
        match self.which {
            Which::Whole => {}
            Which::Loop => self.fade_loop = !self.fade_loop,
            Which::Bars => self.fade_bars = !self.fade_bars,
        }
    }
}

/// The last export of one song that worked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Last {
    pub choice: Choice,
    /// The words that its name was given. See [`Choice::words`].
    pub words: String,
    pub place: PathBuf,
}

/// A line for each song: its ID, the choice, the words, and the place. The latest is last.
const FILE: &str = "exports.txt";
/// The most songs that are remembered.
const MOST_SONGS: usize = 200;

fn lines(folder: &Path) -> Vec<String> {
    let text = fs::read_to_string(folder.join(FILE)).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

fn is_of(line: &str, song: &str) -> bool {
    line.split('\t').next() == Some(song)
}

fn parse(line: &str) -> Option<Last> {
    let mut fields = line.splitn(4, '\t').skip(1);
    let mut numbers = fields.next()?.split(' ');
    let which = match numbers.next()? {
        "whole" => Which::Whole,
        "loop" => Which::Loop,
        "bars" => Which::Bars,
        _ => return None,
    };
    let mut number = || numbers.next()?.parse::<i64>().ok();
    let (first, last) = (number()?, number()?);
    let bars = (1 <= first && first <= last && last <= LAST_BAR).then_some((first, last));
    let choice = Choice {
        which,
        bars,
        fade_loop: number()? == 1,
        fade_bars: number()? == 1,
    };
    let words = fields.next()?.to_owned();
    let place = PathBuf::from(fields.next()?);
    place.is_absolute().then_some(Last {
        choice,
        words,
        place,
    })
}

/// `None` if the song has none, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>, song: SongId) -> Option<Last> {
    let song = song.to_string();
    let lines = lines(folder?);
    parse(lines.iter().rev().find(|line| is_of(line, &song))?)
}

/// If this fails, "Export again" forgets it when the app closes.
pub fn save(folder: Option<&Path>, song: SongId, last: &Last) {
    let Some(folder) = folder else { return };
    // A place that does not fit on a line is not remembered.
    let Some(place) = last.place.to_str() else {
        return;
    };
    if place.contains(['\n', '\r']) {
        return;
    }
    let song = song.to_string();
    let mut kept = lines(folder);
    kept.retain(|line| !is_of(line, &song));
    let Choice {
        which,
        bars,
        fade_loop,
        fade_bars,
    } = last.choice;
    let which = match which {
        Which::Whole => "whole",
        Which::Loop => "loop",
        Which::Bars => "bars",
    };
    let (first, end) = bars.unwrap_or((0, 0));
    let words = &last.words;
    let (fade_loop, fade_bars) = (u8::from(fade_loop), u8::from(fade_bars));
    kept.push(format!(
        "{song}\t{which} {first} {end} {fade_loop} {fade_bars}\t{words}\t{place}"
    ));
    let extra = kept.len().saturating_sub(MOST_SONGS);
    let text: String = kept[extra..]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    // If this stops half way, the old file is still whole.
    let _ = fs::create_dir_all(folder)
        .and_then(|()| export::write_whole(&folder.join(FILE), text.as_bytes()));
}

/// Splits a number off the end of a name. "Mix 007" gives "Mix ", 7 and 3 digits.
fn number_at_end(name: &str) -> Option<(&str, u64, usize)> {
    let start = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let digits = &name[start..];
    let number = digits
        .parse()
        .ok()
        .filter(|number| *number < u64::MAX / 2)?;
    Some((&name[..start], number, digits.len()))
}

/// The place for the next export after `last`, which now has these words. Nothing is there.
pub fn next_place(last: &Last, words: &str) -> PathBuf {
    let stem = last.place.file_stem().unwrap_or_default().to_string_lossy();
    let extension = last.place.extension().unwrap_or_default().to_string_lossy();
    // A name that ends with the bars goes on after them, not from the last bar's number.
    let after_bars = (!last.words.is_empty())
        .then(|| {
            let ending = format!(" {}", last.words);
            if let Some(base) = stem.strip_suffix(&ending) {
                return Some((base, 1));
            }
            let (before, number, _) = number_at_end(&stem)?;
            let base = before.strip_suffix(' ')?.strip_suffix(&ending)?;
            Some((base, number))
        })
        .flatten();
    let (before, mut number, width) = match after_bars {
        Some((base, number)) => {
            let space = if words.is_empty() { "" } else { " " };
            let named = format!("{base}{space}{words}");
            // The loop may have moved, so this name may be free without a number.
            if words != last.words {
                let place = last.place.with_file_name(format!("{named}.{extension}"));
                if !export::exists(&place) {
                    return place;
                }
            }
            (format!("{named} "), number, 0)
        }
        None => match number_at_end(&stem) {
            Some((before, number, width)) => (before.to_owned(), number, width),
            None => (format!("{stem} "), 1, 0),
        },
    };
    loop {
        number += 1;
        let name = format!("{before}{number:0width$}.{extension}");
        let place = last.place.with_file_name(name);
        if !export::exists(&place) {
            return place;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(name: &str, words: &str) -> Last {
        Last {
            choice: Choice::default(),
            words: words.into(),
            place: std::env::temp_dir().join("fq-no-such-folder").join(name),
        }
    }

    fn next(name: &str, words: &str, now: &str) -> String {
        let place = next_place(&last(name, words), now);
        place.file_name().unwrap().to_string_lossy().into()
    }

    #[test]
    fn the_songs_bars_count_its_sound_files() {
        let mut song = Song::default();
        let clips = song.tracks().flat_map(|(_, track)| track.clips());
        for id in clips.map(|(id, _)| id).collect::<Vec<_>>() {
            song.apply(fq_model::Command::RemoveClip(id)).unwrap();
        }
        let sound = fq_model::SoundFile {
            file: "00000000000000aa.wav".into(),
            name: "a.wav".into(),
            sample_rate: 48_000,
            frames: 48_000,
        };
        let clip = fq_model::SoundClip {
            times: fq_model::SoundTimes::whole(bar_start(2), &sound),
            sound,
        };
        let info = song.new_track_info();
        let track = fq_model::Track::new(info, song.new_device_id())
            .with_kind(fq_model::Track::SOUND)
            .with_sound_clip(song.new_clip_id(), clip);
        let add = fq_model::Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
        assert_eq!(song_bars(&song).0, 3);
    }

    #[test]
    fn the_number_goes_up() {
        assert_eq!(next("Low tide.wav", "", ""), "Low tide 2.wav");
        assert_eq!(next("Low tide 2.wav", "", ""), "Low tide 3.wav");
        assert_eq!(next("Mix 7.wav", "", ""), "Mix 8.wav");
        assert_eq!(next("Take09.wav", "", ""), "Take10.wav");
        assert_eq!(next("Mix 007.wav", "", ""), "Mix 008.wav");
        // Too long to count with.
        let long = "9".repeat(30);
        assert_eq!(
            next(&format!("{long}.wav"), "", ""),
            format!("{long} 2.wav")
        );
    }

    #[test]
    fn a_name_with_its_bars_keeps_them() {
        let words = "bars 9 to 16";
        assert_eq!(
            next("Tide bars 9 to 16.wav", words, words),
            "Tide bars 9 to 16 2.wav"
        );
        assert_eq!(
            next("Tide bars 9 to 16 2.wav", words, words),
            "Tide bars 9 to 16 3.wav"
        );
        // The loop has moved since.
        assert_eq!(
            next("Tide bars 9 to 16 2.wav", words, "bar 3"),
            "Tide bar 3.wav"
        );
        // Someone chose another name, which counts like any other.
        assert_eq!(next("Verse.wav", words, words), "Verse 2.wav");
    }

    #[test]
    fn a_taken_number_is_passed_over() {
        let folder = std::env::temp_dir().join(format!("fq-next-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for name in ["Tune 2.wav", "Tune 3.wav"] {
            fs::write(folder.join(name), "").unwrap();
        }
        let mut last = last("Tune.wav", "");
        last.place = folder.join("Tune.wav");
        assert_eq!(next_place(&last, ""), folder.join("Tune 4.wav"));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn each_songs_last_export_is_remembered() {
        let folder = std::env::temp_dir().join(format!("fq-exports-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let now = std::time::SystemTime::now();
        let one = fq_format::Identity::new(now).id;
        let two = fq_format::Identity::new(now).id;
        assert_eq!(load(Some(&folder), one), None);
        let mut kept = last("A\tname.wav", "bar 2");
        kept.choice = Choice {
            which: Which::Bars,
            bars: Some((2, 2)),
            fade_loop: true,
            fade_bars: false,
        };
        save(Some(&folder), one, &kept);
        save(Some(&folder), two, &last("Other.wav", ""));
        assert_eq!(load(Some(&folder), one), Some(kept));
        save(Some(&folder), one, &last("Newer.wav", ""));
        assert_eq!(load(Some(&folder), one), Some(last("Newer.wav", "")));
        assert_eq!(load(Some(&folder), two), Some(last("Other.wav", "")));
        fs::write(folder.join(FILE), format!("{one}\tnonsense\n")).unwrap();
        assert_eq!(load(Some(&folder), one), None);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_last_bar_is_the_songs_longest() {
        assert_eq!(bar_start(LAST_BAR), Song::LONGEST);
    }

    #[test]
    fn a_choice_says_which_ticks_and_which_bars() {
        let song = Song::default();
        let mut choice = Choice::default();
        assert_eq!(
            (choice.stretch(&song), choice.words(&song)),
            (None, "".into())
        );
        assert!(choice.fades());
        choice.which = Which::Loop;
        assert!(!choice.fades());
        choice.which = Which::Bars;
        assert!(choice.fades());
        choice.toggle_fade();
        assert!(!choice.fades() && !choice.fade_loop);
        choice.bars = Some((9, 16));
        let stretch = choice.stretch(&song).unwrap();
        assert_eq!((stretch.from, stretch.to), (bar_start(8), bar_start(16)));
        assert_eq!(choice.words(&song), "bars 9 to 16");
        choice.bars = Some((3, 3));
        assert_eq!(choice.words(&song), "bar 3");
    }
}
