//! The key of a sound file: where it is known from, what is said about it, and the keys that
//! someone chose for files that do not say.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use fq_model::{Key, Scale};

use crate::loop_name::{name_key, tag_key};

/// Holds one chosen key on each line: its first note, "major" or "minor", and the file. A
/// line of "drums" and a file says that the song's copy of it is drums.
const FILE: &str = "keys.txt";
/// The most that are remembered.
const MOST: usize = 10_000;

/// The words in the name of a file or its folder that mean that it is drums.
const DRUMS: [&str; 24] = [
    "drum",
    "drums",
    "drumloop",
    "beat",
    "beats",
    "break",
    "breaks",
    "breakbeat",
    "kick",
    "snare",
    "clap",
    "hat",
    "hats",
    "hihat",
    "perc",
    "percussion",
    "shaker",
    "cymbal",
    "toms",
    "kit",
    "kicks",
    "snares",
    "claps",
    "kits",
];

/// Whether its name or its folder's says that it is drums, which have no key.
pub fn is_drums(path: &Path) -> bool {
    let folder = path.parent().and_then(Path::file_name);
    [path.file_stem(), folder]
        .into_iter()
        .flatten()
        .any(|name| {
            let name = name.to_string_lossy().to_lowercase();
            let mut words = name.split(|c: char| !c.is_alphabetic());
            words.any(|word| DRUMS.contains(&word))
        })
}

/// The keys that can be chosen: every major one, then every minor one.
pub fn choices() -> impl Iterator<Item = Key> {
    let all = |scale| (0..12).map(move |root| Key::new(root, scale));
    all(Scale::Major).chain(all(Scale::Minor))
}

/// The key that the file gives, in a tag or else in its name.
pub fn own_key(name: &str, tag: Option<&str>) -> Option<Key> {
    tag.and_then(tag_key).or_else(|| name_key(name))
}

/// What is said of a loop in `key`, in a song in `song`.
pub fn fit_words(key: Key, song: Key) -> String {
    let shift = key.shift_to_fit(song);
    let name = key.name();
    if shift == 0 {
        return format!("{name}. Fits your song.");
    }
    let (way, far) = (if shift > 0 { "up" } else { "down" }, shift.unsigned_abs());
    let plural = if far == 1 { "" } else { "s" };
    // Higher is faster.
    let length = (-f64::from(shift) / 12.0).exp2();
    let percent = ((length - 1.0).abs() * 100.0).round();
    let change = if shift > 0 { "shorter" } else { "longer" };
    format!("{name}. {far} semitone{plural} {way} fits your song, {percent}% {change}.")
}

/// Whether a loop in `key`, moved by this many semitones, no longer fits the song.
pub fn misfits(key: Key, tune: f32, song: Key) -> bool {
    let moved = (f32::from(key.root()) + tune.round()).rem_euclid(12.0) as u8;
    Key::new(moved, key.scale).shift_to_fit(song) != 0
}

/// A file, by its full path or by the name of the song's copy of it.
#[derive(Clone, Copy)]
pub enum Of<'a> {
    Path(&'a Path),
    Copy(&'a str),
}

impl Of<'_> {
    fn word(self) -> Option<String> {
        let word = match self {
            Self::Path(path) => format!("path {}", path.to_str()?),
            Self::Copy(file) => format!("copy {file}"),
        };
        (!word.contains(['\n', '\r'])).then_some(word)
    }
}

/// The keys that someone chose, kept in a small file of their own.
#[derive(Default)]
pub struct Chosen {
    keys: BTreeMap<String, Key>,
    /// The song's copies that came from a file or folder of drums. A copy has neither name.
    drums: BTreeSet<String>,
    folder: Option<PathBuf>,
}

impl Chosen {
    /// A damaged line is left out.
    pub fn load(folder: Option<&Path>) -> Self {
        let folder = folder.map(Path::to_path_buf);
        let text = folder.as_ref().map(|folder| fs::read(folder.join(FILE)));
        let text = text.and_then(Result::ok).unwrap_or_default();
        let lines = String::from_utf8_lossy(&text);
        let drums = lines.lines().take(MOST);
        let drums = drums.filter_map(|line| line.strip_prefix("drums "));
        let drums = drums.map(str::to_owned).collect();
        let keys = lines.lines().take(2 * MOST).filter_map(|line| {
            let (root, rest) = line.split_once(' ')?;
            let (scale, file) = rest.split_once(' ')?;
            let scale = match scale {
                "major" => Scale::Major,
                "minor" => Scale::Minor,
                _ => return None,
            };
            Some((file.to_owned(), Key::new(root.parse().ok()?, scale)))
        });
        Self {
            keys: keys.collect(),
            drums,
            folder,
        }
    }

    pub fn is_drums_copy(&self, file: &str) -> bool {
        self.drums.contains(file)
    }

    pub fn set_drums_copy(&mut self, file: &str) {
        if self.drums.len() < MOST && self.drums.insert(file.to_owned()) {
            self.save();
        }
    }

    pub fn get(&self, of: Of<'_>) -> Option<Key> {
        self.keys.get(&of.word()?).copied()
    }

    /// If this cannot be saved, it still counts until the app closes.
    pub fn set(&mut self, of: Of<'_>, key: Key) {
        let Some(word) = of.word() else { return };
        if self.keys.get(&word) == Some(&key)
            || (self.keys.len() >= MOST && !self.keys.contains_key(&word))
        {
            return;
        }
        self.keys.insert(word, key);
        self.save();
    }

    fn save(&self) {
        let Some(folder) = &self.folder else { return };
        let file = folder.join(FILE);
        // A crash leaves the old list or the new one, and never half of one.
        let new = file.with_extension("txt.new");
        let text: String = self
            .keys
            .iter()
            .map(|(file, key)| format!("{} {} {file}\n", key.root(), key.scale.name()))
            .chain(self.drums.iter().map(|file| format!("drums {file}\n")))
            .collect();
        let _ = fs::create_dir_all(folder)
            .and_then(|()| fs::write(&new, text))
            .and_then(|()| fs::rename(&new, &file));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minor(root: u8) -> Key {
        Key::new(root, Scale::Minor)
    }

    #[test]
    fn a_loop_says_how_it_fits_and_how_its_length_changes() {
        assert_eq!(fit_words(minor(9), minor(9)), "A minor. Fits your song.");
        assert_eq!(
            fit_words(minor(5), minor(9)),
            "F minor. 4 semitones up fits your song, 21% shorter."
        );
        assert_eq!(
            fit_words(minor(9), minor(8)),
            "A minor. 1 semitone down fits your song, 6% longer."
        );
    }

    #[test]
    fn a_moved_loop_is_judged_by_where_it_now_is() {
        assert!(!misfits(minor(5), 4.0, minor(9)));
        assert!(!misfits(minor(5), -8.0, minor(9)), "an octave apart");
        assert!(misfits(minor(5), 4.0, minor(11)));
        assert!(misfits(minor(5), 0.0, minor(9)));
    }

    #[test]
    fn drums_are_known_by_their_names() {
        for name in [
            "Drum Loop 90.wav",
            "Beats/01.wav",
            "x/Kick_100.wav",
            "Kicks/01.wav",
            "a/perc-2.aif",
        ] {
            assert!(is_drums(Path::new(name)), "{name}");
        }
        for name in [
            "Keys Am.wav",
            "Heartbeatless/Pad.wav",
            "Chat 90.wav",
            "Bass.wav",
        ] {
            assert!(!is_drums(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn chosen_keys_are_remembered() {
        let name = format!("fq-keys-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        let path = Path::new("/Loops/Pad 90.wav");
        let mut chosen = Chosen::load(Some(&folder));
        assert_eq!(chosen.get(Of::Path(path)), None);
        chosen.set(Of::Path(path), minor(9));
        chosen.set(Of::Copy("abc.wav"), Key::new(1, Scale::Major));
        let mut again = Chosen::load(Some(&folder));
        assert_eq!(again.get(Of::Path(path)), Some(minor(9)));
        assert_eq!(
            again.get(Of::Copy("abc.wav")),
            Some(Key::new(1, Scale::Major))
        );
        again.set_drums_copy("def.wav");
        again = Chosen::load(Some(&folder));
        assert!(again.is_drums_copy("def.wav") && !again.is_drums_copy("abc.wav"));
        fs::write(
            folder.join(FILE),
            "nonsense\n99 minor path /a\n1 odd path /b\n",
        )
        .unwrap();
        again = Chosen::load(Some(&folder));
        assert_eq!(again.get(Of::Path(Path::new("/b"))), None);
        fs::remove_dir_all(folder).unwrap();
    }
}
