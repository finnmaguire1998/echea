//! The names of the sound files in the user's folders, and searching them. Nothing here
//! touches the disk.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::instruments::plain;

/// The most files that are kept, from all folders together.
pub const MOST_FILES: usize = 200_000;

/// One sound file in the user's folders.
#[derive(Debug)]
pub struct File {
    /// One of the user's folders.
    folder: Arc<Path>,
    /// Where it is inside that.
    path: PathBuf,
    name: String,
    /// Puts names in order, with "Kick 2" before "Kick 10".
    key: String,
    /// The names of the folder, of every folder inside it on the way, and of the file,
    /// ready to search.
    words: String,
    /// Where the file's own name starts in `words`.
    name_at: usize,
}

impl File {
    fn new(folder: &Arc<Path>, path: PathBuf) -> Self {
        let name = name_of(&path);
        let mut words = plain(&name_of(folder));
        for part in path.parent().into_iter().flat_map(Path::components) {
            words.push('/');
            words.push_str(&plain(&part.as_os_str().to_string_lossy()));
        }
        words.push('/');
        let name_at = words.len();
        let folded = plain(&name);
        words.push_str(&folded);
        Self {
            folder: Arc::clone(folder),
            key: sort_key(&folded),
            path,
            name,
            words,
            name_at,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Which of the user's folders it is in.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn full_path(&self) -> PathBuf {
        self.folder.join(&self.path)
    }

    /// The folders that it is in, such as "Samples / Dusty drums".
    pub fn folders(&self) -> String {
        let inside = self.path.parent().into_iter().flat_map(Path::components);
        let inside = inside.map(|part| part.as_os_str().to_string_lossy().into_owned());
        let names: Vec<_> = [name_of(&self.folder)].into_iter().chain(inside).collect();
        names.join(" / ")
    }

    fn order(&self) -> (&str, &Path, &Path) {
        (&self.key, &self.path, &self.folder)
    }
}

/// The last part of a path, or all of it if it has none.
pub fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Text that sorts as the names do, with numbers in them by their size.
fn sort_key(folded: &str) -> String {
    let mut key = String::with_capacity(folded.len());
    let mut rest = folded;
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_digit() {
            let end = rest.find(|c: char| !c.is_ascii_digit());
            let (number, after) = rest.split_at(end.unwrap_or(rest.len()));
            let number = number.trim_start_matches('0');
            // More digits is more, so the count comes first.
            key.push('0');
            key.push(char::from_u32(number.len() as u32).unwrap_or(char::MAX));
            key.push_str(number);
            rest = after;
        } else {
            key.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    key
}

/// What a folder holds, by the order of the names.
#[derive(Debug, Default)]
pub struct Folder {
    folders: BTreeMap<(String, String), Folder>,
    files: BTreeMap<(String, String), Arc<File>>,
}

impl Folder {
    /// The folders inside, with their names.
    pub fn folders(&self) -> impl Iterator<Item = (&str, &Folder)> {
        self.folders
            .iter()
            .map(|((_, name), folder)| (name.as_str(), folder))
    }

    pub fn files(&self) -> impl Iterator<Item = &Arc<File>> {
        self.files.values()
    }

    fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.files.is_empty()
    }

    /// Takes out the file at this path inside, and any folder that is left with nothing.
    fn take(&mut self, path: &Path) {
        let mut parts = path.components();
        let Some(first) = parts.next() else { return };
        let name = first.as_os_str().to_string_lossy().into_owned();
        let at = (sort_key(&plain(&name)), name);
        let rest = parts.as_path();
        if rest.as_os_str().is_empty() {
            self.files.remove(&at);
        } else if let Some(folder) = self.folders.get_mut(&at) {
            folder.take(rest);
            if folder.is_empty() {
                self.folders.remove(&at);
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Index {
    /// Every file, in the order of their names.
    files: Vec<Arc<File>>,
    folders: BTreeMap<PathBuf, (Arc<Path>, Folder)>,
    /// Some files were left out.
    full: bool,
}

impl Index {
    /// Adds what a scan has found so far. Never opens a file.
    pub fn add(&mut self, folder: &Path, found: Vec<PathBuf>) {
        let (root, tree) = self
            .folders
            .entry(folder.to_path_buf())
            .or_insert_with(|| (folder.into(), Folder::default()));
        let mut new = Vec::with_capacity(found.len());
        for path in found {
            if self.files.len() + new.len() >= MOST_FILES {
                self.full = true;
                break;
            }
            let file = Arc::new(File::new(root, path));
            let mut at = &mut *tree;
            for part in file.path.parent().into_iter().flat_map(Path::components) {
                let name = part.as_os_str().to_string_lossy().into_owned();
                let key = sort_key(&plain(&name));
                at = at.folders.entry((key, name)).or_default();
            }
            let key = (file.key.clone(), file.name.clone());
            if let std::collections::btree_map::Entry::Vacant(place) = at.files.entry(key) {
                place.insert(Arc::clone(&file));
                new.push(file);
            }
        }
        // Both are in order, so this is one pass.
        new.sort_by(|a, b| a.order().cmp(&b.order()));
        let old = std::mem::take(&mut self.files);
        self.files.reserve(old.len() + new.len());
        let mut new = new.into_iter().peekable();
        for file in old {
            while let Some(next) = new.next_if(|next| next.order() < file.order()) {
                self.files.push(next);
            }
            self.files.push(file);
        }
        self.files.extend(new);
    }

    /// Whether anything has been added from this folder.
    pub fn has(&self, folder: &Path) -> bool {
        self.folders.contains_key(folder)
    }

    pub fn remove(&mut self, folder: &Path) {
        if self.folders.remove(folder).is_some() {
            self.files.retain(|file| file.folder() != folder);
            self.full = false;
        }
    }

    /// Takes out one file, which has gone.
    pub fn forget(&mut self, path: &Path) {
        let Some(place) = self.files.iter().position(|file| file.full_path() == path) else {
            return;
        };
        let file = self.files.remove(place);
        if let Some((_, tree)) = self.folders.get_mut(file.folder()) {
            tree.take(&file.path);
        }
    }

    /// The places of the files that have every word, best first: those with every word in
    /// their own name, and then those that need a folder's name too.
    #[cfg(test)]
    pub fn find(&self, typed: &str) -> Vec<usize> {
        self.find_with(typed, |_| String::new())
    }

    /// The same, where `own` gives more words that a file can be found by. They are
    /// counted like the names of folders.
    pub fn find_with(&self, typed: &str, own: impl Fn(&File) -> String) -> Vec<usize> {
        let typed = plain(typed);
        let words: Vec<_> = typed.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let (mut best, mut others) = (Vec::new(), Vec::new());
        for (place, file) in self.files.iter().enumerate() {
            let name = &file.words[file.name_at..];
            if words.iter().all(|word| name.contains(word)) {
                best.push(place);
            } else {
                let own = plain(&own(file));
                let has = |word: &&str| file.words.contains(word) || own.contains(word);
                if words.iter().all(has) {
                    others.push(place);
                }
            }
        }
        best.append(&mut others);
        best
    }

    /// Parts 2 and 3 of the sound browser are to use this.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn file(&self, place: usize) -> Option<&File> {
        self.files.get(place).map(|file| &**file)
    }

    /// The same, to keep.
    pub fn shared(&self, place: usize) -> Option<Arc<File>> {
        self.files.get(place).cloned()
    }

    /// What one of the user's folders holds, if anything was found in it.
    pub fn folder(&self, folder: &Path) -> Option<&Folder> {
        self.folders.get(folder).map(|(_, tree)| tree)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// How many files of this folder there are.
    pub fn count(&self, folder: &Path) -> usize {
        self.files
            .iter()
            .filter(|file| file.folder() == folder)
            .count()
    }

    pub fn is_full(&self) -> bool {
        self.full
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(folder: &str, found: &[&str]) -> Index {
        let mut index = Index::default();
        index.add(Path::new(folder), found.iter().map(PathBuf::from).collect());
        index
    }

    fn names(index: &Index, typed: &str) -> Vec<String> {
        let places = index.find(typed).into_iter();
        places
            .map(|i| index.file(i).unwrap().name().to_string())
            .collect()
    }

    #[test]
    fn a_file_is_found_by_its_name_and_its_folders() {
        let found = [
            "Dusty/Kick 10.wav",
            "Dusty/Kick 2.wav",
            "Kicks/Dusty.wav",
            "Snare.wav",
        ];
        let index = index("/Samples", &found);
        assert_eq!(
            names(&index, "KICK dusty"),
            ["Dusty.wav", "Kick 2.wav", "Kick 10.wav"]
        );
        assert_eq!(names(&index, "kick 2"), ["Kick 2.wav"]);
        assert!(names(&index, "clap").is_empty());
        assert!(names(&index, "  ").is_empty());
        // The folder that was added counts too.
        assert_eq!(names(&index, "samples snare"), ["Snare.wav"]);
    }

    #[test]
    fn files_with_every_word_in_their_own_name_come_first() {
        let index = index("/S", &["Kick/a.wav", "b kick.wav", "BigKick01.wav"]);
        assert_eq!(
            names(&index, "kick"),
            ["b kick.wav", "BigKick01.wav", "a.wav"]
        );
    }

    #[test]
    fn capitals_and_accents_do_not_matter_in_either_form() {
        // The second "é" is an "e" and a mark, as macOS may store it.
        let index = index("/S", &["Caf\u{e9}.wav", "Cafe\u{301} two.wav"]);
        for typed in ["cafe", "CAF\u{c9}", "cafe\u{301}"] {
            assert_eq!(index.find(typed).len(), 2, "{typed}");
        }
    }

    #[test]
    fn numbers_in_names_are_in_order_of_size() {
        let found = [
            "Kick 10.wav",
            "kick 2.wav",
            "Kick 002b.wav",
            "Kick.wav",
            "Kick 1.wav",
        ];
        let index = index("/S", &found);
        let want = [
            "Kick 1.wav",
            "kick 2.wav",
            "Kick 002b.wav",
            "Kick 10.wav",
            "Kick.wav",
        ];
        assert_eq!(names(&index, "kick"), want);
    }

    #[test]
    fn a_later_part_of_a_scan_is_put_in_order_with_the_first() {
        let mut index = index("/S", &["a.wav", "c.wav"]);
        index.add(
            Path::new("/S"),
            vec!["d.wav".into(), "b.wav".into(), "a.wav".into()],
        );
        assert_eq!(names(&index, "wav"), ["a.wav", "b.wav", "c.wav", "d.wav"]);
    }

    #[test]
    fn a_removed_folder_and_a_forgotten_file_are_not_found() {
        let mut index = index("/S", &["Kicks/a.wav", "b.wav"]);
        index.add(Path::new("/T"), vec!["c.wav".into()]);
        index.forget(Path::new("/S/Kicks/a.wav"));
        assert_eq!(names(&index, "wav"), ["b.wav", "c.wav"]);
        let folders = index.folder(Path::new("/S")).unwrap().folders().count();
        assert_eq!(folders, 0, "an empty folder goes too");
        index.remove(Path::new("/S"));
        assert_eq!(names(&index, "wav"), ["c.wav"]);
        assert!(index.folder(Path::new("/S")).is_none());
    }

    #[test]
    fn folders_and_files_are_listed_in_order() {
        let index = index("/S", &["z.wav", "B 10/x.wav", "B 9/x.wav", "a.wav"]);
        let root = index.folder(Path::new("/S")).unwrap();
        let folders: Vec<_> = root.folders().map(|(name, _)| name).collect();
        assert_eq!(folders, ["B 9", "B 10"]);
        let files: Vec<_> = root.files().map(|file| file.name()).collect();
        assert_eq!(files, ["a.wav", "z.wav"]);
        let kick = index.file(index.find("x b 9")[0]).unwrap();
        assert_eq!(kick.folders(), "S / B 9");
        assert_eq!(kick.full_path(), Path::new("/S/B 9/x.wav"));
    }

    #[test]
    fn no_more_than_the_most_files_are_kept() {
        let mut index = Index::default();
        let found = |from: usize, to: usize| (from..to).map(|i| format!("{i}.wav").into());
        index.add(Path::new("/S"), found(0, MOST_FILES - 1).collect());
        assert!(!index.is_full());
        index.add(Path::new("/T"), found(0, 3).collect());
        assert!(index.is_full());
        assert_eq!(index.len(), MOST_FILES);
        assert_eq!(index.count(Path::new("/T")), 1);
    }
}
