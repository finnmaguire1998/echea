//! Remembers how the metronome clicks, in a small file of its own. It belongs to the app, and
//! not to any song.

use std::{fs, path::Path};

use fq_compiler::ClickPattern;
use fq_devices::click::{Kind, MOST_PARTS};

/// Holds the bars of the count-in, the level in percent, and one of the words below. Then the
/// parts of a beat, a letter for each beat of a bar, and one of the last two words. A file of
/// only the first three is from before there were more.
const FILE: &str = "click.txt";
const ALWAYS: &str = "always";
const RECORDING: &str = "recording";
const ON_NOTE: &str = "on-note";
const AT_ONCE: &str = "count";
/// For [`Kind::Strong`], [`Kind::Ordinary`] and [`Kind::Silent`].
const LETTERS: [(Kind, char); 3] = [
    (Kind::Strong, 's'),
    (Kind::Ordinary, 'o'),
    (Kind::Silent, 'x'),
];

/// How the metronome clicks, apart from whether it is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clicks {
    /// How many bars of clicks come before a recording.
    pub count_in: u8,
    /// How loud a click is, where 1 is the usual.
    pub level: f32,
    /// The metronome is silent unless something records. The count-in is always heard.
    pub only_recording: bool,
    /// What it clicks, in the metronome and in the count-in.
    pub pattern: ClickPattern,
    /// A recording waits for the first note, with no count-in.
    pub start_on_note: bool,
}

impl Clicks {
    pub const MOST_BARS: u8 = 2;
    pub const MOST_LEVEL: f32 = 2.0;
}

impl Default for Clicks {
    fn default() -> Self {
        Self {
            count_in: 1,
            level: 1.0,
            only_recording: false,
            pattern: ClickPattern::default(),
            start_on_note: false,
        }
    }
}

/// The usual if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>) -> Clicks {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    text.as_deref().and_then(parse).unwrap_or_default()
}

fn parse(text: &str) -> Option<Clicks> {
    let mut words = text.split_whitespace();
    let count_in = words.next()?.parse().ok()?;
    let percent: u16 = words.next()?.parse().ok()?;
    let level = f32::from(percent) / 100.0;
    let only_recording = match words.next()? {
        ALWAYS => false,
        RECORDING => true,
        _ => return None,
    };
    let mut pattern = ClickPattern::default();
    let mut start_on_note = false;
    if let Some(parts) = words.next() {
        pattern.parts = parts
            .parse()
            .ok()
            .filter(|n| (1..=MOST_PARTS).contains(n))?;
        let mut letters = words.next()?.chars();
        for beat in &mut pattern.beats {
            let letter = letters.next()?;
            *beat = LETTERS.iter().find(|(_, other)| *other == letter)?.0;
        }
        if letters.next().is_some() {
            return None;
        }
        start_on_note = match words.next()? {
            ON_NOTE => true,
            AT_ONCE => false,
            _ => return None,
        };
    }
    let is_right =
        words.next().is_none() && count_in <= Clicks::MOST_BARS && level <= Clicks::MOST_LEVEL;
    is_right.then_some(Clicks {
        count_in,
        level,
        only_recording,
        pattern,
        start_on_note,
    })
}

/// If this fails, the metronome still changes, but that is not remembered.
pub fn save(folder: Option<&Path>, clicks: Clicks) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old words or the new ones, and never half of them.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| {
            let word = if clicks.only_recording {
                RECORDING
            } else {
                ALWAYS
            };
            let percent = (clicks.level * 100.0).round();
            let letter = |beat: &Kind| LETTERS.iter().find(|(kind, _)| kind == beat);
            let beats = clicks.pattern.beats.iter();
            let beats: String = beats.filter_map(letter).map(|(_, letter)| letter).collect();
            let starts = if clicks.start_on_note {
                ON_NOTE
            } else {
                AT_ONCE
            };
            let (count_in, parts) = (clicks.count_in, clicks.pattern.parts);
            let text = format!("{count_in} {percent} {word} {parts} {beats} {starts}");
            fs::write(&new, text)
        })
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A new folder that does not exist yet.
    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-click-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn it_counts_one_bar_the_first_time_and_is_then_as_it_was_left() {
        let folder = folder("saved");
        let usual = load(Some(&folder));
        assert_eq!(
            (usual.count_in, usual.level, usual.only_recording),
            (1, 1.0, false)
        );
        for (count_in, level, only_recording) in [(0, 0.0, true), (2, 2.0, false), (1, 0.35, true)]
        {
            let left = Clicks {
                count_in,
                level,
                only_recording,
                ..Clicks::default()
            };
            save(Some(&folder), left);
            assert_eq!(load(Some(&folder)), left);
        }
        let left = Clicks {
            pattern: ClickPattern {
                parts: 3,
                beats: [Kind::Silent, Kind::Strong, Kind::Ordinary, Kind::Strong],
            },
            start_on_note: true,
            ..Clicks::default()
        };
        save(Some(&folder), left);
        assert_eq!(load(Some(&folder)), left);
        fs::write(folder.join(FILE), "2 50 recording").unwrap();
        let old = load(Some(&folder));
        assert_eq!((old.count_in, old.only_recording), (2, true));
        assert_eq!(
            (old.pattern, old.start_on_note),
            (ClickPattern::default(), false)
        );
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_damaged_file_or_no_folder_leaves_the_usual() {
        save(None, Clicks::default());
        assert_eq!(load(None), Clicks::default());
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        let damaged: [&[u8]; 14] = [
            b"1 100 always 5 sooo count",
            b"1 100 always 0 sooo count",
            b"1 100 always 2 soo count",
            b"1 100 always 2 soooo count",
            b"1 100 always 2 sooo",
            b"1 100 always 2 sooz count",
            b"",
            b"\xFF\xFE2 50 always",
            b"3 100 always",
            b"2 201 always",
            b"2 -5 always",
            b"2 NaN always",
            b"2 50 never",
            b"2 50 always 1",
        ];
        for bytes in damaged {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)), Clicks::default(), "{bytes:?}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
