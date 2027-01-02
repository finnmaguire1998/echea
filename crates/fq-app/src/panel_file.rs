//! Remembers whether the Instruments panel is open, how wide it is and which tab it shows, in
//! a small file of its own.

use std::{fs, path::Path};

use crate::{
    file_scan::Sort,
    instruments::{GROUPS, WIDTH, bit},
};

/// Holds "open" or "closed", then the width, "files" if that tab was open, the preview
/// volume if it was changed, a word for each of the two buttons below it that is not as at
/// first, and the folded groups of sounds if there are any, such as "folded=drums,pad".
const FILE: &str = "instruments.txt";
const OPEN: &str = "open";
const CLOSED: &str = "closed";
const FILES: &str = "files";
const NOT_IN_TIME: &str = "own-time";
const ON_TRACK: &str = "on-track";
const FOLDED: &str = "folded=";
const SORTS: [(&str, Sort); 2] = [("by-date", Sort::Date), ("by-length", Sort::Length)];

/// How the panel was left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Left {
    pub open: bool,
    pub width: f32,
    /// The Files tab showed.
    pub files: bool,
    /// How loud a file is heard, in dB, if someone changed it.
    pub volume: Option<f32>,
    /// Files start on the beat, and loops follow the song's tempo.
    pub in_time: bool,
    /// Files are heard through the chosen track.
    pub on_track: bool,
    /// The order of the files.
    pub sort: Sort,
    /// Which groups of sounds are folded, with a bit for each.
    pub folded: u16,
}

/// Open, [`WIDTH`] and the instruments if there is no file, or if it cannot be read or
/// understood.
pub fn load(folder: Option<&Path>) -> Left {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    let loaded = text.as_deref().and_then(parse);
    loaded.unwrap_or(Left {
        open: true,
        width: WIDTH,
        files: false,
        volume: None,
        in_time: true,
        on_track: false,
        sort: Sort::Name,
        folded: 0,
    })
}

fn parse(text: &str) -> Option<Left> {
    let mut words = text.split_whitespace().peekable();
    let open = match words.next()? {
        OPEN => true,
        CLOSED => false,
        _ => return None,
    };
    let number = |word: &str| word.parse::<f32>().ok().filter(|number| number.is_finite());
    let width = match words.next() {
        Some(word) => number(word)?,
        None => WIDTH,
    };
    let files = words.next_if_eq(&FILES).is_some();
    let is_sort = |word: &str| SORTS.iter().any(|(other, _)| *other == word);
    let is_word = |word: &&str| {
        [NOT_IN_TIME, ON_TRACK].contains(word) || is_sort(word) || word.starts_with(FOLDED)
    };
    let volume = match words.next_if(|word| !is_word(word)) {
        Some(word) => Some(number(word)?),
        None => None,
    };
    let in_time = words.next_if_eq(&NOT_IN_TIME).is_none();
    let on_track = words.next_if_eq(&ON_TRACK).is_some();
    let sort = words.next_if(|word| is_sort(word));
    let sort = SORTS.iter().find(|(word, _)| Some(*word) == sort);
    let sort = sort.map_or(Sort::Name, |(_, sort)| *sort);
    let names = words.next_if(|word| word.starts_with(FOLDED));
    let names = names.and_then(|word| word.strip_prefix(FOLDED));
    let mut folded = 0;
    for name in names.into_iter().flat_map(|names| names.split(',')) {
        // A group that is not known is ignored.
        let group = GROUPS
            .iter()
            .find(|group| group.name().to_lowercase() == name);
        folded |= group.map_or(0, |group| bit(*group));
    }
    words.next().is_none().then_some(Left {
        open,
        width,
        files,
        volume,
        in_time,
        on_track,
        sort,
        folded,
    })
}

/// If this fails, the panel still changes, but that is not remembered.
pub fn save(folder: Option<&Path>, left: Left) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old word or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| {
            let word = if left.open { OPEN } else { CLOSED };
            let tab = if left.files { " files" } else { "" };
            let volume = left.volume.map_or(String::new(), |db| format!(" {db}"));
            let word_if = |on: bool, word| {
                if on {
                    format!(" {word}")
                } else {
                    String::new()
                }
            };
            let own_time = word_if(!left.in_time, NOT_IN_TIME);
            let on_track = word_if(left.on_track, ON_TRACK);
            let sort = SORTS.iter().find(|(_, sort)| *sort == left.sort);
            let sort = sort.map_or(String::new(), |(word, _)| format!(" {word}"));
            let folded = GROUPS
                .iter()
                .filter(|group| left.folded & bit(**group) != 0)
                .map(|group| group.name().to_lowercase())
                .collect::<Vec<_>>()
                .join(",");
            let folded = match folded.as_str() {
                "" => folded,
                names => format!(" {FOLDED}{names}"),
            };
            let text = format!(
                "{word} {}{tab}{volume}{own_time}{on_track}{sort}{folded}",
                left.width
            );
            fs::write(&new, text)
        })
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use fq_devices::presets::Category;

    use super::*;

    /// A new folder that does not exist yet.
    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-panel-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn left(open: bool, width: f32, files: bool) -> Left {
        Left {
            open,
            width,
            files,
            volume: None,
            in_time: true,
            on_track: false,
            sort: Sort::Name,
            folded: 0,
        }
    }

    #[test]
    fn it_is_open_the_first_time_and_then_as_it_was_left() {
        let folder = folder("saved");
        assert_eq!(
            load(Some(&folder)),
            left(true, WIDTH, false),
            "no folder yet"
        );
        for saved in [
            left(false, 200.0, true),
            left(true, 312.5, false),
            left(false, WIDTH, true),
            Left {
                volume: Some(-12.0),
                ..left(true, 200.0, false)
            },
            Left {
                volume: Some(0.0),
                ..left(true, 200.0, true)
            },
            Left {
                in_time: false,
                ..left(true, 200.0, false)
            },
            Left {
                volume: Some(-3.0),
                in_time: false,
                on_track: true,
                ..left(false, 200.0, true)
            },
            Left {
                on_track: true,
                ..left(true, 200.0, true)
            },
            Left {
                folded: 0b100_0010_0001,
                ..left(true, 200.0, false)
            },
            Left {
                volume: Some(-3.0),
                on_track: true,
                folded: 0b10,
                ..left(true, 200.0, true)
            },
        ] {
            save(Some(&folder), saved);
            assert_eq!(load(Some(&folder)), saved);
        }
        // A file from before there was a width.
        fs::write(folder.join(FILE), "closed").unwrap();
        assert_eq!(load(Some(&folder)), left(false, WIDTH, false));
        // A group that is not known is ignored.
        fs::write(folder.join(FILE), "open 200 folded=choir,drums").unwrap();
        let drums = Left {
            folded: 1,
            ..left(true, 200.0, false)
        };
        assert_eq!(load(Some(&folder)), drums);
        // A file from before there were more than six groups.
        fs::write(folder.join(FILE), "open 200 folded=keys,pluck").unwrap();
        let before = Left {
            folded: bit(Category::Keys) | bit(Category::Pluck),
            ..left(true, 200.0, false)
        };
        assert_eq!(load(Some(&folder)), before);
        // The last group is past the eighth.
        let effects = Left {
            folded: bit(Category::Effects),
            ..left(true, 200.0, false)
        };
        save(Some(&folder), effects);
        assert_eq!(load(Some(&folder)), effects);
        let text = fs::read_to_string(folder.join(FILE)).unwrap();
        assert_eq!(text, "open 200 folded=effects");
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_damaged_file_or_no_folder_leaves_it_open() {
        save(None, left(false, 200.0, true));
        assert_eq!(load(None), left(true, WIDTH, false));
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        let damaged: [&[u8]; 7] = [
            b"",
            b"\xFF\xFEclosed",
            b"shut",
            b"closed open",
            b"closed NaN",
            b"closed 200 open",
            b"closed 200 on-track own-time",
        ];
        for bytes in damaged {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)), left(true, WIDTH, false), "{bytes:?}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
