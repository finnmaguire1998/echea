//! Carrying the app's folders over from its old name, Freequency, and its sound packs to the
//! library that people can see.
//!
//! Each folder moves with one rename, so nothing is ever copied or deleted.

use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
};

use fq_format::pack;

/// The folders that the app keeps outside any song.
#[derive(Debug, PartialEq, Eq)]
pub struct Folders {
    /// Settings, and songs that have not been saved.
    pub data: PathBuf,
    /// Sound packs.
    pub sounds: PathBuf,
}

/// Moves the app's folder in `root` to its new name, and the sound packs to `library`, if that
/// can be done safely, and returns where they are now.
pub fn folders(root: &Path, library: Option<&Path>) -> Folders {
    let (old_data, data) = (root.join("Freequency"), root.join("Echea"));
    // Newest first.
    let old_sounds = [root.join("Echea Sounds"), root.join("Freequency Sounds")];
    // While a window uses the old folder, nothing is moved from under it. An older app holds
    // its window's lock in one or the other.
    let old_open = is_open(&old_data);
    let open = old_open || is_open(&data);
    let moved_data = if old_open && !data.is_dir() {
        old_data.clone()
    } else {
        carry(&old_data, &data)
    };
    let sounds = match library {
        Some(library) => carry_packs(&old_sounds, &library.join("Packs"), open),
        None => old_sounds[0].clone(),
    };
    // Only paths into a folder that is no longer there change.
    let [newer, older] = &old_sounds;
    repoint(
        &moved_data,
        &[(&old_data, &data), (newer, &sounds), (older, &sounds)],
    );
    Folders {
        data: moved_data,
        sounds,
    }
}

/// Where the packs are, after moving them into the library if they can be.
fn carry_packs(old: &[PathBuf], new: &Path, open: bool) -> PathBuf {
    // A folder with no whole pack in it is left behind, so what a crash left there is
    // cleared now.
    if !open {
        let without = old.iter().filter(|old| !pack::holds_packs(old));
        without.for_each(|old| pack::clear_leftovers(old));
    }
    let Some(old) = old.iter().find(|old| pack::holds_packs(old)) else {
        return new.to_owned();
    };
    // If both hold packs, neither is changed.
    if pack::holds_packs(new) {
        return new.to_owned();
    }
    if !open {
        // Not while an app of the suite is adding or removing one.
        pack::while_unchanged(old, || move_into(old, new));
    }
    // Another copy of the app may have moved them at the same moment, so look again.
    let kept = if pack::holds_packs(new) { new } else { old };
    kept.to_owned()
}

/// Renames `old` to `new`, making the folders above it. They go again if that fails.
fn move_into(old: &Path, new: &Path) {
    let missing: Vec<_> = new
        .ancestors()
        .skip(1)
        .take_while(|folder| !folder.exists())
        .collect();
    let above = new.parent().map(fs::create_dir_all);
    if !matches!(above, Some(Ok(()))) || fs::rename(old, new).is_err() {
        // Only an empty folder can be removed this way.
        for folder in missing {
            let _ = fs::remove_dir(folder);
        }
    }
}

/// Where the folder is, after moving it to its new name if it can be.
fn carry(old: &Path, new: &Path) -> PathBuf {
    // Another copy of the app may move it at the same moment, so look again afterwards.
    if new.is_dir() || !old.is_dir() || fs::rename(old, new).is_ok() || new.is_dir() {
        new.to_owned()
    } else {
        old.to_owned()
    }
}

/// Whether a window of the app is using this data folder. Each one holds a lock on a file
/// of its own for as long as it is open.
fn is_open(data: &Path) -> bool {
    windows(data).any(|window| {
        let lock = File::open(window.join("lock"));
        lock.is_ok_and(|lock| matches!(lock.try_lock(), Err(TryLockError::WouldBlock)))
    })
}

/// The private folders of windows, in this data folder.
fn windows(data: &Path) -> impl Iterator<Item = PathBuf> {
    let entries = fs::read_dir(data.join("Unsaved"));
    entries
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
}

/// Changes the remembered paths that lead into a folder that is no longer there.
fn repoint(data: &Path, moves: &[(&Path, &Path)]) {
    let gone: Vec<_> = moves
        .iter()
        .filter(|(old, new)| new.is_dir() && fs::symlink_metadata(old).is_err())
        .collect();
    if gone.is_empty() {
        return;
    }
    let mut files = vec![data.join("last-song.txt"), data.join("folders.txt")];
    for window in windows(data) {
        let names = ["project.txt", "original.txt", "earlier-of.txt"];
        files.extend(names.map(|name| window.join(name)));
    }
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        let lines = text.split('\n').map(|line| {
            let path = Path::new(line);
            let moved = gone.iter().find_map(|(old, new)| {
                let inside = path.strip_prefix(old).ok()?;
                new.join(inside).to_str().map(str::to_owned)
            });
            moved.unwrap_or_else(|| line.to_owned())
        });
        let changed = lines.collect::<Vec<_>>().join("\n");
        if changed != text {
            // A crash leaves the old text or the new one, and never half of one.
            let new = file.with_extension("txt.new");
            let _ = fs::write(&new, changed).and_then(|()| fs::rename(&new, &file));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "Freequency";
    const OLD_SOUNDS: &str = "Freequency Sounds";
    const HIDDEN: &str = "Echea Sounds";
    const PACKS: &str = "Music/Echea Library/Packs";
    const PACK: &str = "Music/Echea Library/Packs/orchestra/pack.json";

    struct Root(PathBuf);

    /// With the packs going into a made-up Music folder inside the same made-up place.
    fn carried(root: &Root) -> Folders {
        folders(&root.0, Some(&root.0.join("Music/Echea Library")))
    }

    /// Holds the lock of a window's or a pack's folder, as another app would.
    fn locked(root: &Root, file: &str) -> File {
        root.write(file, "");
        let lock = File::open(root.0.join(file)).unwrap();
        lock.lock().unwrap();
        lock
    }

    impl Root {
        fn new(name: &str) -> Self {
            let name = format!("fq-carry-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn write(&self, file: &str, text: &str) {
            let file = self.0.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }

        fn read(&self, file: &str) -> Option<String> {
            fs::read_to_string(self.0.join(file)).ok()
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).to_str().unwrap().to_owned()
        }

        fn named(&self, data: &str, sounds: &str) -> Folders {
            Folders {
                data: self.0.join(data),
                sounds: self.0.join(sounds),
            }
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_computer_with_no_packs_makes_no_folder() {
        let root = Root::new("fresh");
        assert_eq!(carried(&root), root.named("Echea", PACKS));
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);
    }

    #[test]
    fn an_empty_old_folder_makes_no_folder_either() {
        let root = Root::new("empty");
        fs::create_dir_all(root.0.join("Echea Sounds/.adding-half")).unwrap();
        assert_eq!(carried(&root), root.named("Echea", PACKS));
        assert!(!root.0.join("Music").exists());
        // What was half added is cleared, as at any start.
        assert!(!root.0.join("Echea Sounds/.adding-half").exists());
    }

    #[test]
    fn a_half_added_first_pack_under_the_old_name_is_cleared_when_nothing_is_open() {
        let root = Root::new("first");
        let half = "Freequency Sounds/.download-orchestra.zip";
        root.write(half, "half");
        let lock = locked(&root, "Echea/Unsaved/1/lock");
        carried(&root);
        assert!(root.0.join(half).exists());
        drop(lock);
        carried(&root);
        assert!(!root.0.join(half).exists() && !root.0.join("Music").exists());
    }

    #[test]
    fn packs_move_into_the_library_and_settings_to_the_new_name() {
        let root = Root::new("move");
        root.write("Freequency/theme.txt", "Light");
        root.write("Echea Sounds/orchestra/pack.json", "{}");
        assert_eq!(carried(&root), root.named("Echea", PACKS));
        assert_eq!(root.read("Echea/theme.txt").unwrap(), "Light");
        assert_eq!(root.read(PACK).unwrap(), "{}");
        assert!(!root.0.join(OLD).exists() && !root.0.join(HIDDEN).exists());
        // And again, at the next start.
        assert_eq!(carried(&root), root.named("Echea", PACKS));
        assert_eq!(root.read(PACK).unwrap(), "{}");
    }

    #[test]
    fn packs_from_the_old_name_reach_the_library() {
        let root = Root::new("oldest");
        root.write("Freequency Sounds/orchestra/pack.json", "{}");
        assert_eq!(carried(&root), root.named("Echea", PACKS));
        assert_eq!(root.read(PACK).unwrap(), "{}");
        assert!(!root.0.join(OLD_SOUNDS).exists());
    }

    #[test]
    fn remembered_places_inside_the_old_folders_follow_them() {
        for sounds in [HIDDEN, OLD_SOUNDS] {
            let root = Root::new("paths");
            let song = root.path("Freequency/Kept.echea");
            let loops = root.path(&format!("{sounds}/Loops"));
            let other = root.path("Music/Freequency");
            root.write(&format!("{sounds}/Loops/beat.wav"), "");
            root.write("Freequency/last-song.txt", &song);
            root.write("Freequency/folders.txt", &format!("{loops}\n{other}\n"));
            root.write("Freequency/Unsaved/1/project.txt", &song);
            root.write("Freequency/Unsaved/1/original.txt", &song);
            root.write("Freequency/Unsaved/1/earlier-of.txt", &song);
            carried(&root);
            let song = root.path("Echea/Kept.echea");
            let loops = root.path(&format!("{PACKS}/Loops"));
            assert_eq!(root.read("Echea/last-song.txt").unwrap(), song);
            assert_eq!(
                root.read("Echea/folders.txt").unwrap(),
                format!("{loops}\n{other}\n")
            );
            for file in ["project", "original", "earlier-of"] {
                let file = format!("Echea/Unsaved/1/{file}.txt");
                assert_eq!(root.read(&file).unwrap(), song);
            }
        }
    }

    #[test]
    fn while_an_older_copy_is_open_nothing_moves() {
        for (data, sounds) in [(OLD, OLD_SOUNDS), ("Echea", HIDDEN)] {
            let root = Root::new("open");
            root.write(&format!("{data}/theme.txt"), "Light");
            root.write(&format!("{sounds}/orchestra/pack.json"), "{}");
            let lock = locked(&root, &format!("{data}/Unsaved/1/lock"));
            assert_eq!(carried(&root), root.named(data, sounds));
            assert!(root.0.join(data).is_dir() && !root.0.join("Music").exists());
            drop(lock);
            assert_eq!(carried(&root), root.named("Echea", PACKS));
            assert_eq!(root.read(PACK).unwrap(), "{}");
        }
    }

    #[test]
    fn nothing_moves_while_another_app_changes_the_packs() {
        let root = Root::new("changing");
        root.write("Echea Sounds/orchestra/pack.json", "{}");
        let lock = locked(&root, "Echea Sounds/.lock");
        assert_eq!(carried(&root), root.named("Echea", HIDDEN));
        assert!(!root.0.join("Music").exists());
        drop(lock);
        assert_eq!(carried(&root), root.named("Echea", PACKS));
    }

    #[test]
    fn packs_that_cannot_be_moved_stay_where_they_are() {
        let root = Root::new("stuck");
        root.write("Freequency/last-song.txt", "");
        root.write("Freequency Sounds/orchestra/pack.json", "{}");
        // Files in the way of the new places.
        root.write("Echea", "");
        root.write("Music", "");
        assert_eq!(carried(&root), root.named(OLD, OLD_SOUNDS));
        assert_eq!(root.read("Freequency/last-song.txt").unwrap(), "");
        assert_eq!(
            root.read("Freequency Sounds/orchestra/pack.json").unwrap(),
            "{}"
        );
    }

    #[test]
    fn folders_made_for_a_move_that_fails_go_again() {
        let root = Root::new("unmade");
        // A rename onto a folder that holds something fails, as one to another disk does.
        root.write("Echea Sounds/orchestra/pack.json", "{}");
        move_into(&root.0.join("nowhere"), &root.0.join(PACKS));
        assert!(!root.0.join("Music").exists());
    }

    #[test]
    fn when_both_folders_hold_packs_the_new_one_is_used_and_neither_changes() {
        let root = Root::new("both");
        root.write("Echea Sounds/theirs/pack.json", "old");
        root.write(PACK, "new");
        root.write("Echea/folders.txt", &root.path("Echea Sounds/theirs"));
        assert_eq!(carried(&root), root.named("Echea", PACKS));
        assert_eq!(root.read(PACK).unwrap(), "new");
        assert_eq!(root.read("Echea Sounds/theirs/pack.json").unwrap(), "old");
        // The old folder is still there, so a path into it still leads somewhere.
        let kept = root.path("Echea Sounds/theirs");
        assert_eq!(root.read("Echea/folders.txt").unwrap(), kept);
    }

    #[test]
    fn an_empty_library_folder_takes_the_packs() {
        let root = Root::new("emptied");
        fs::create_dir_all(root.0.join(PACKS)).unwrap();
        root.write("Echea Sounds/orchestra/pack.json", "{}");
        assert_eq!(carried(&root), root.named("Echea", PACKS));
        assert_eq!(root.read(PACK).unwrap(), "{}");
    }

    #[test]
    fn paths_into_moved_sound_packs_follow_even_if_the_settings_cannot_move() {
        let root = Root::new("half");
        root.write("Freequency Sounds/Loops/beat.wav", "");
        let loops = root.path("Freequency Sounds/Loops");
        root.write("Freequency/folders.txt", &loops);
        root.write("Echea", "");
        assert_eq!(carried(&root), root.named(OLD, PACKS));
        let loops = root.path(&format!("{PACKS}/Loops"));
        assert_eq!(root.read("Freequency/folders.txt").unwrap(), loops);
    }
}
