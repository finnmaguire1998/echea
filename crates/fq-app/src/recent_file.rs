//! Remembers the songs that were opened or saved lately, in a small file of its own.
//!
//! Nothing here looks at the songs, so a slow or missing disk cannot hold up a menu.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// One song's folder to a line, the newest first.
const FILE: &str = "recent-songs.txt";
/// The most songs that the list holds.
pub const MOST: usize = 10;

/// Empty if there is no list, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>) -> Vec<PathBuf> {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    let mut list = Vec::new();
    for line in text.as_deref().unwrap_or_default().lines() {
        let place = PathBuf::from(line);
        if !place.is_absolute() || line.contains('\0') {
            return Vec::new();
        }
        if list.len() < MOST && !list.contains(&place) {
            list.push(place);
        }
    }
    list
}

/// If this fails, the list on the disk stays as it was.
pub fn save(folder: Option<&Path>, list: &[PathBuf]) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    let lines = list.iter().filter_map(|place| place.to_str());
    let text: String = lines.map(|line| format!("{line}\n")).collect();
    // A crash leaves the old list or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, &file));
}

/// Puts this song at the top. Returns the list as it is now. The list is read again
/// first, because another window may have changed it.
pub fn add(folder: Option<&Path>, place: &Path) -> Vec<PathBuf> {
    let mut list = load(folder);
    let fits = place
        .to_str()
        .is_some_and(|line| !line.contains(['\n', '\r', '\0']));
    if folder.is_some() && fits {
        list.retain(|other| other != place);
        list.insert(0, place.to_owned());
        list.truncate(MOST);
        save(folder, &list);
    }
    list
}

/// Takes this song off the list. Returns the list as it is now.
pub fn remove(folder: Option<&Path>, place: &Path) -> Vec<PathBuf> {
    let mut list = load(folder);
    list.retain(|other| other != place);
    save(folder, &list);
    list
}

/// What to call each song in a menu. Two with the same name also show their folder, and
/// the whole way to it if those have the same name too.
pub fn names(list: &[PathBuf]) -> Vec<String> {
    let stem = |place: &Path| {
        place
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let folder = |place: &Path| {
        let parent = place.parent().and_then(Path::file_name);
        parent.unwrap_or_default().to_string_lossy().into_owned()
    };
    let names = list.iter().map(|place| {
        let name = stem(place);
        let mut same = list
            .iter()
            .filter(|other| *other != place && stem(other) == name)
            .peekable();
        if same.peek().is_none() {
            name
        } else if same.any(|other| folder(other) == folder(place)) {
            let parent = place.parent().unwrap_or(place);
            format!("{name} ({})", parent.display())
        } else {
            format!("{name} ({})", folder(place))
        }
    });
    names.collect()
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    /// A new folder that does not exist yet.
    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-recent-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn songs(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_newest_come_first_each_once_and_only_ten() {
        let folder = folder("ten");
        assert_eq!(load(Some(&folder)), songs(&[]), "no folder");
        for n in 0..12 {
            add(Some(&folder), &PathBuf::from(format!("/songs/{n}.echea")));
        }
        let list = add(Some(&folder), "/songs/5.echea".as_ref());
        let expected = [5, 11, 10, 9, 8, 7, 6, 4, 3, 2].map(|n| format!("/songs/{n}.echea"));
        assert_eq!(list, expected.map(PathBuf::from));
        assert_eq!(load(Some(&folder)), list);
        let list = remove(Some(&folder), "/songs/11.echea".as_ref());
        assert_eq!(
            (list.len(), &list[1]),
            (9, &PathBuf::from("/songs/10.echea"))
        );
        save(Some(&folder), &[]);
        assert_eq!(load(Some(&folder)), songs(&[]));
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_damaged_list_counts_as_empty() {
        assert_eq!(load(None), songs(&[]));
        assert_eq!(add(None, "/songs/A.echea".as_ref()), songs(&[]));
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        for bytes in [&b"\xFF\xFE/a"[..], b"not a path\n", b"/a.echea\n\0\0\0"] {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)), songs(&[]), "{bytes:?}");
        }
        fs::remove_file(folder.join(FILE)).unwrap();
        fs::create_dir(folder.join(FILE)).unwrap();
        assert_eq!(load(Some(&folder)), songs(&[]), "cannot be read");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_path_that_a_line_cannot_hold_is_left_out() {
        let folder = folder("lines");
        add(Some(&folder), "/songs/A.echea".as_ref());
        let list = add(Some(&folder), "/songs/Two\nLines.echea".as_ref());
        assert_eq!(list, songs(&["/songs/A.echea"]));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn two_with_the_same_name_also_show_their_folder() {
        let list = songs(&[
            "/music/Live/Beat.echea",
            "/music/Home/Beat.echea",
            "/music/Home/Tune.echea",
        ]);
        assert_eq!(names(&list), ["Beat (Live)", "Beat (Home)", "Tune"]);
        let list = songs(&["/a/Home/Beat.echea", "/b/Home/Beat.echea"]);
        assert_eq!(names(&list), ["Beat (/a/Home)", "Beat (/b/Home)"]);
    }
}
