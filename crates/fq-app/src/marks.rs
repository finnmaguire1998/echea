//! The user's star, coloured lists and tags on sounds and files, remembered in a small text
//! file that reads well and can be exported. Tags guessed from names are worked out when
//! they are shown and are never stored, so they cannot take the place of chosen ones.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use fq_devices::presets::PresetId;

/// The coloured lists, in the order of the menu. Each is a bit of [`Marks::lists`].
pub const LISTS: [&str; 4] = ["Red", "Yellow", "Green", "Blue"];

/// Holds one sound or file on each line.
const FILE: &str = "favourites-and-tags.txt";
const HEADING: &str = "\
# Echea favourites and tags.
# Each line: what it is, its name, star, coloured lists, tags. Tabs divide them.
";
/// A longer tag than this is cut.
const LONGEST_TAG: usize = 40;
/// More than this is not read.
const LARGEST_FILE: u64 = 4 << 20;

/// What can be marked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Marked {
    Sound { kind: String, id: PresetId },
    File(std::path::PathBuf),
}

impl Marked {
    pub fn sound(kind: &str, id: PresetId) -> Self {
        Self::Sound {
            kind: kind.into(),
            id,
        }
    }

    /// How it is written down. A path that cannot be a field of the file has none.
    fn key(&self) -> Option<String> {
        match self {
            Self::Sound { kind, id } => Some(format!("sound {kind} {}", id.0)),
            Self::File(path) => {
                let path = path.to_str()?;
                let fits = !path.contains(['\t', '\n', '\r']);
                fits.then(|| format!("file {path}"))
            }
        }
    }
}

/// What the user has put on one sound or file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub star: bool,
    pub lists: u8,
    pub tags: BTreeSet<String>,
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        !self.star && self.lists == 0 && self.tags.is_empty()
    }

    pub fn is_in(&self, list: usize) -> bool {
        self.lists & (1 << list) != 0
    }

    /// The words that a search finds it by, such as "starred red list dusty".
    pub fn words(&self) -> String {
        let star = self.star.then(|| "starred favourite".to_owned());
        let lists = LISTS.iter().enumerate();
        let lists = lists
            .filter(|(list, _)| self.is_in(*list))
            .map(|(_, name)| format!("{name} list"));
        let words = star
            .into_iter()
            .chain(lists)
            .chain(self.tags.iter().cloned());
        words.collect::<Vec<_>>().join(" ")
    }
}

/// The tags in words that were typed, separated by commas.
pub fn tags_in(typed: &str) -> BTreeSet<String> {
    let tags = typed.split(',').map(|tag| {
        let tag: String = tag
            .chars()
            .filter(|c| !c.is_control())
            .take(LONGEST_TAG)
            .collect();
        tag.split_whitespace().collect::<Vec<_>>().join(" ")
    });
    tags.filter(|tag| !tag.is_empty()).collect()
}

/// Every sound and file that has a mark, by how it is written down.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Library {
    entries: BTreeMap<String, (String, Marks)>,
}

impl Library {
    pub fn get(&self, marked: &Marked) -> Option<&Marks> {
        let (_, marks) = self.entries.get(&marked.key()?)?;
        Some(marks)
    }

    /// Changes the marks of this, which is called `name`. Returns whether anything changed.
    pub fn change(&mut self, marked: &Marked, name: &str, change: impl FnOnce(&mut Marks)) -> bool {
        let Some(key) = marked.key() else {
            return false;
        };
        let old = self.entries.get(&key).map(|(_, marks)| marks.clone());
        let mut new = old.clone().unwrap_or_default();
        change(&mut new);
        if new == old.unwrap_or_default() {
            return false;
        }
        if new.is_empty() {
            self.entries.remove(&key);
        } else {
            let name = name.replace(['\t', '\n', '\r'], " ");
            self.entries.insert(key, (name, new));
        }
        true
    }

    /// The whole of it, as readable text.
    pub fn to_text(&self) -> String {
        let lines = self.entries.iter().map(|(key, (name, marks))| {
            let star = if marks.star { "star" } else { "" };
            let lists = LISTS.iter().enumerate();
            let lists = lists.filter(|(list, _)| marks.is_in(*list));
            let lists: Vec<_> = lists.map(|(_, name)| *name).collect();
            let tags: Vec<_> = marks.tags.iter().map(String::as_str).collect();
            let (lists, tags) = (lists.join(", "), tags.join(", "));
            format!("{key}\t{name}\t{star}\t{lists}\t{tags}\n")
        });
        std::iter::once(HEADING.to_owned()).chain(lines).collect()
    }

    /// A line that cannot be read is left out.
    pub fn from_text(text: &str) -> Self {
        let lines = text.lines().filter(|line| !line.starts_with('#'));
        let entries = lines.filter_map(|line| {
            let mut fields = line.split('\t');
            let (key, name) = (fields.next()?, fields.next()?);
            let star = fields.next()? == "star";
            let lists = fields.next()?.split(", ");
            let lists = lists.filter_map(|list| LISTS.iter().position(|name| *name == list));
            let lists = lists.fold(0, |lists, list| lists | (1 << list));
            let tags = tags_in(fields.next()?);
            let marks = Marks { star, lists, tags };
            // A kind of thing that a later version marks is kept.
            let keyed = key.contains(' ');
            (keyed && !marks.is_empty()).then(|| (key.to_owned(), (name.to_owned(), marks)))
        });
        Self {
            entries: entries.collect(),
        }
    }

    pub fn load(folder: Option<&Path>) -> Self {
        let Some(path) = folder.map(|folder| folder.join(FILE)) else {
            return Self::default();
        };
        let too_big = fs::metadata(&path).is_ok_and(|data| data.len() > LARGEST_FILE);
        let text = match fs::read_to_string(&path) {
            Ok(text) if !too_big => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            // It is moved aside, so that the next mark does not write over it.
            _ => {
                let _ = fs::rename(&path, path.with_extension("txt.unread"));
                String::new()
            }
        };
        Self::from_text(&text)
    }

    /// If this fails, the marks still change, but that is not remembered.
    pub fn save(&self, folder: Option<&Path>) {
        let Some(folder) = folder else { return };
        let file = folder.join(FILE);
        // A crash leaves the old marks or the new ones, and never half of either.
        let new = file.with_extension("txt.new");
        let _ = fs::create_dir_all(folder)
            .and_then(|()| fs::write(&new, self.to_text()))
            .and_then(|()| fs::rename(&new, &file));
    }
}

/// Kinds of sound that a name can say, and the tag for each.
const KINDS: [(&str, &str); 14] = [
    ("kick", "kick"),
    ("snare", "snare"),
    ("hat", "hat"),
    ("hihat", "hat"),
    ("clap", "clap"),
    ("tom", "tom"),
    ("cymbal", "cymbal"),
    ("ride", "cymbal"),
    ("crash", "cymbal"),
    ("perc", "percussion"),
    ("bass", "bass"),
    ("pad", "pad"),
    ("lead", "lead"),
    ("vocal", "vocal"),
];

/// Tags guessed from the name of a sound or file and of the folders that it is in: what
/// it is, its tempo and its key. A tempo or key that was chosen takes the place of a
/// guessed one.
pub fn guess(name: &str, folders: &str, chosen: &BTreeSet<String>) -> Vec<String> {
    let text = format!("{folders} {name}").to_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric() && c != '#')
        .filter(|word| !word.is_empty())
        .collect();
    let mut found = Vec::new();
    let mut add = |tag: String| {
        if !found.contains(&tag) {
            found.push(tag);
        }
    };
    for word in &words {
        // "Kicks" is a kick too, and "Bass" is not a "Bas".
        let one = word.strip_suffix('s').unwrap_or(word);
        let found_kind = KINDS
            .iter()
            .find(|(kind, _)| *kind == *word || *kind == one);
        if let Some((_, tag)) = found_kind {
            add((*tag).to_owned());
        }
    }
    let tempo = words.iter().enumerate().find_map(|(place, word)| {
        let number = word.strip_suffix("bpm");
        let number = match number {
            Some("") => words.get(place.checked_sub(1)?).copied(),
            number => number,
        };
        number?
            .parse::<u32>()
            .ok()
            .filter(|bpm| (40..=240).contains(bpm))
    });
    if let Some(bpm) = tempo
        && !chosen.iter().any(|tag| tag.ends_with("bpm"))
    {
        add(format!("{bpm} bpm"));
    }
    // A key is only read from the file's own name, where "Am" and "F#maj" stand alone.
    let key = name
        .split(|c: char| !c.is_alphanumeric() && c != '#')
        .find_map(key_of);
    if let Some(key) = key
        && !chosen.iter().any(|tag| key_of(tag).is_some())
    {
        add(key);
    }
    found.retain(|tag| !chosen.iter().any(|other| other.eq_ignore_ascii_case(tag)));
    found
}

/// "Am", "C#min" and "Bbmaj" are keys. A lone letter is not taken to be one.
fn key_of(word: &str) -> Option<String> {
    let mut letters = word.chars();
    let note = letters.next().filter(|c| ('A'..='G').contains(c))?;
    let rest = letters.as_str();
    let (sharp, rest) = match rest.strip_prefix(['#', 'b']) {
        Some(after) => (&rest[..1], after),
        None => ("", rest),
    };
    let minor = matches!(rest, "m" | "min" | "minor");
    let major = matches!(rest, "maj" | "major");
    (minor || major).then(|| format!("{note}{sharp}{}", if minor { "m" } else { "" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn marks_are_written_as_text_that_reads_back_the_same() {
        let mut library = Library::default();
        let sound = Marked::sound("freequency.synth", PresetId(12));
        let file = Marked::File("/samples/Kick 2.wav".into());
        library.change(&sound, "Warm\tPad", |marks| {
            marks.star = true;
            marks.tags = tags_in(" dusty , warm  pad,,");
        });
        library.change(&file, "Kick 2", |marks| marks.lists = 0b101);
        let text = library.to_text();
        assert!(text.contains("sound freequency.synth 12\tWarm Pad\tstar\t\tdusty, warm pad\n"));
        assert!(text.contains("file /samples/Kick 2.wav\tKick 2\t\tRed, Green\t\n"));
        assert_eq!(Library::from_text(&text), library);
    }

    #[test]
    fn a_thing_with_no_marks_left_is_let_go_and_bad_lines_are_left_out() {
        let mut library = Library::default();
        let file = Marked::File("/a.wav".into());
        assert!(library.change(&file, "a", |marks| marks.star = true));
        assert!(!library.change(&file, "a", |marks| marks.star = true));
        assert!(library.change(&file, "a", |marks| marks.star = false));
        assert_eq!(library, Library::default());
        let text = "half a line\nfile /a.wav\ta\t\t\t\nnokind\tb\tstar\t\t\n";
        assert_eq!(Library::from_text(text), Library::default());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        let folder = std::env::temp_dir().join(format!("fq-marks-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(FILE);
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        let library = Library::load(Some(&folder));
        library.save(Some(&folder));
        let kept = fs::read(path.with_extension("txt.unread")).unwrap();
        assert_eq!(kept, [0xff, 0xfe, 0x00]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_words_of_marks_can_be_searched_for() {
        let marks = Marks {
            star: true,
            lists: 0b10,
            tags: tags(&["dusty"]),
        };
        assert_eq!(marks.words(), "starred favourite Yellow list dusty");
    }

    #[test]
    fn tags_are_guessed_from_names_but_never_over_one_that_was_chosen() {
        let none = BTreeSet::new();
        assert_eq!(
            guess("Dusty_Am_90bpm.wav", "Samples / Kicks", &none),
            ["kick", "90 bpm", "Am"]
        );
        assert_eq!(guess("loop 128 BPM F#min", "", &none), ["128 bpm", "F#m"]);
        assert_eq!(
            guess("Kick 90bpm Am", "", &tags(&["kick", "100 bpm", "Cm"])),
            Vec::<String>::new()
        );
        assert_eq!(guess("Deep Water", "Bass", &none), ["bass"]);
        // A letter on its own, or a word such as "Bad", is no key.
        assert_eq!(guess("A Bad Dream", "", &none), Vec::<String>::new());
    }
}
