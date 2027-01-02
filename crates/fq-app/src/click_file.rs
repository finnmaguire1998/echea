//! Remembers how the metronome clicks, in a small file of its own. It belongs to the app, and
//! not to any song.

use std::{fs, path::Path};

use fq_model::TrackInfo;

/// Holds the bars of the count-in, the level in percent, one of the words below, and the pair of
/// outputs, which older versions left out.
const FILE: &str = "click.txt";
const ALWAYS: &str = "always";
const RECORDING: &str = "recording";

/// How the metronome clicks, apart from whether it is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clicks {
    /// How many bars of clicks come before a recording.
    pub count_in: u8,
    /// How loud a click is, where 1 is the usual.
    pub level: f32,
    /// The metronome is silent unless something records. The count-in is always heard.
    pub only_recording: bool,
    /// The pair of outputs that the clicks go to, as `TrackInfo::output`.
    pub output: u8,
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
            output: 0,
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
    let output = match words.next() {
        None => 0,
        Some(word) => word
            .parse()
            .ok()
            .filter(|output| *output < TrackInfo::OUTPUTS)?,
    };
    let is_right =
        words.next().is_none() && count_in <= Clicks::MOST_BARS && level <= Clicks::MOST_LEVEL;
    is_right.then_some(Clicks {
        count_in,
        level,
        only_recording,
        output,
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
            let Clicks {
                count_in, output, ..
            } = clicks;
            fs::write(&new, format!("{count_in} {percent} {word} {output}"))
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
        for (count_in, level, only_recording, output) in
            [(0, 0.0, true, 0), (2, 2.0, false, 1), (1, 0.35, true, 31)]
        {
            let left = Clicks {
                count_in,
                level,
                only_recording,
                output,
            };
            save(Some(&folder), left);
            assert_eq!(load(Some(&folder)), left);
        }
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
        // From before the clicks had outputs.
        fs::write(folder.join(FILE), "2 50 recording").unwrap();
        let older = load(Some(&folder));
        assert_eq!((older.count_in, older.output), (2, 0));
        let damaged: [&[u8]; 10] = [
            b"",
            b"\xFF\xFE2 50 always",
            b"3 100 always",
            b"2 201 always",
            b"2 -5 always",
            b"2 NaN always",
            b"2 50 never",
            b"2 50 always 32",
            b"2 50 always -1",
            b"2 50 always 1 1",
        ];
        for bytes in damaged {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)), Clicks::default(), "{bytes:?}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
