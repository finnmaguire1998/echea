//! The user's folders of sounds, and remembering them in a small file of its own.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::file_index::name_of;

/// Holds one full path on each line.
const FILE: &str = "folders.txt";

pub const CANNOT_REMEMBER: &str = "Echea cannot remember a folder with this name.";

/// The folders, in the order that they were added. A damaged line is left out.
pub fn load(folder: Option<&Path>) -> Vec<PathBuf> {
    let bytes = folder.and_then(|folder| fs::read(folder.join(FILE)).ok());
    let bytes = bytes.unwrap_or_default();
    let lines = bytes.split(|byte| *byte == b'\n');
    let paths = lines
        .filter_map(|line| std::str::from_utf8(line).ok())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && can_remember(path));
    let mut folders = Vec::new();
    for path in paths {
        if !folders.iter().any(|other: &PathBuf| overlap(other, &path)) {
            folders.push(path);
        }
    }
    folders
}

/// If this fails, the folders still change, but that is not remembered.
pub fn save(folder: Option<&Path>, folders: &[PathBuf]) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old list or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let lines = folders.iter().filter_map(|path| path.to_str());
    let text: String = lines.map(|line| format!("{line}\n")).collect();
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, &file));
}

/// Whether the path can be a line of the file.
fn can_remember(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|path| !path.contains(['\n', '\r']) && !path.contains('\0'))
}

fn overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Adds a folder. One that contains others takes the place of the first of them. Returns
/// those that it replaced, or why it was not added.
pub fn add(folders: &mut Vec<PathBuf>, new: PathBuf) -> Result<Vec<PathBuf>, String> {
    if !can_remember(&new) {
        return Err(CANNOT_REMEMBER.into());
    }
    if let Some(outer) = folders.iter().find(|outer| new.starts_with(outer)) {
        let (new_name, outer_name) = (name_of(&new), name_of(outer));
        return Err(if *outer == new {
            format!("“{new_name}” is already in the list.")
        } else {
            format!("“{new_name}” is already in “{outer_name}”.")
        });
    }
    let inside = |other: &PathBuf| other.starts_with(&new);
    let place = folders.iter().position(inside).unwrap_or(folders.len());
    let replaced = folders
        .iter()
        .filter(|other| inside(other))
        .cloned()
        .collect();
    folders.retain(|other| !inside(other));
    folders.insert(place, new);
    Ok(replaced)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new folder that does not exist yet.
    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-folders-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn paths(paths: &[&str]) -> Vec<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_folders_come_back_whether_they_are_there_or_not() {
        let folder = folder("saved");
        assert_eq!(load(Some(&folder)), paths(&[]), "no file");
        let kept = paths(&["/Volumes/Red drive/Sounds", "/Users/a/Café"]);
        save(Some(&folder), &kept);
        assert_eq!(load(Some(&folder)), kept);
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        save(Some(&folder), &[]);
        assert_eq!(load(Some(&folder)), paths(&[]));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_damaged_line_is_ignored_and_the_others_stay() {
        save(None, &paths(&["/a"]));
        assert_eq!(load(None), paths(&[]));
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        let text = b"/one\n\xFF\xFE\nnot a full path\n\n/a\0b\n/two\n/two/inside\n";
        fs::write(folder.join(FILE), text).unwrap();
        assert_eq!(load(Some(&folder)), paths(&["/one", "/two"]));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn folders_inside_each_other_are_listed_once() {
        let mut folders = paths(&["/Music", "/Samples/Kicks", "/x", "/Samples/Hats"]);
        let inside = add(&mut folders, "/Music/Loops".into());
        assert_eq!(inside, Err("“Loops” is already in “Music”.".into()));
        let again = add(&mut folders, "/x".into());
        assert_eq!(again, Err("“x” is already in the list.".into()));
        let replaced = add(&mut folders, "/Samples".into()).unwrap();
        assert_eq!(replaced, paths(&["/Samples/Kicks", "/Samples/Hats"]));
        assert_eq!(folders, paths(&["/Music", "/Samples", "/x"]));
        // A name that only starts the same is another folder.
        assert_eq!(add(&mut folders, "/Music 2".into()), Ok(Vec::new()));
    }

    #[test]
    fn a_name_that_cannot_be_a_line_is_refused() {
        let mut folders = Vec::new();
        let refused = Err(CANNOT_REMEMBER.to_owned());
        assert_eq!(add(&mut folders, "/a\nb".into()), refused);
        #[cfg(unix)]
        {
            use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
            let odd = Path::new(OsStr::from_bytes(b"/a\xFF"));
            assert_eq!(add(&mut folders, odd.into()), refused);
        }
        assert!(folders.is_empty());
    }
}
