//! Carrying the app's folders over from its old name, Freequency.
//!
//! Each folder moves with one rename, so nothing is ever copied or deleted.

use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
};

/// The folders that the app keeps beside other apps' folders.
#[derive(Debug, PartialEq, Eq)]
pub struct Folders {
    /// Settings, and songs that have not been saved.
    pub data: PathBuf,
    /// Sound packs.
    pub sounds: PathBuf,
}

/// Moves the folders in `root` to their new names, if that can be done safely, and returns
/// where they are now.
pub fn folders(root: &Path) -> Folders {
    let (old_data, data) = (root.join("Freequency"), root.join("Echea"));
    let (old_sounds, sounds) = (root.join("Freequency Sounds"), root.join("Echea Sounds"));
    // While a window uses the old folder, nothing is moved from under it.
    let open = is_open(&old_data);
    let moved = Folders {
        data: if open && !data.is_dir() {
            old_data.clone()
        } else {
            carry(&old_data, &data)
        },
        sounds: match (open, sounds.is_dir()) {
            (false, _) => carry(&old_sounds, &sounds),
            (true, true) => sounds.clone(),
            // Even if there are none yet: the old app may be about to add some.
            (true, false) => old_sounds.clone(),
        },
    };
    // Only paths into a folder that is no longer there change.
    repoint(&moved.data, &[(&old_data, &data), (&old_sounds, &sounds)]);
    moved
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

    struct Root(PathBuf);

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
    fn a_computer_that_never_had_the_old_app_uses_the_new_names() {
        let root = Root::new("fresh");
        assert_eq!(folders(&root.0), root.named("Echea", "Echea Sounds"));
        // Nothing is made until something is kept there.
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);
    }

    #[test]
    fn settings_and_sound_packs_move_to_the_new_names() {
        let root = Root::new("move");
        root.write("Freequency/theme.txt", "Light");
        root.write("Freequency Sounds/orchestra/pack.json", "{}");
        assert_eq!(folders(&root.0), root.named("Echea", "Echea Sounds"));
        assert_eq!(root.read("Echea/theme.txt").unwrap(), "Light");
        assert_eq!(root.read("Echea Sounds/orchestra/pack.json").unwrap(), "{}");
        assert!(!root.0.join(OLD).exists() && !root.0.join(OLD_SOUNDS).exists());
        // And again, at the next start.
        assert_eq!(folders(&root.0), root.named("Echea", "Echea Sounds"));
        assert_eq!(root.read("Echea/theme.txt").unwrap(), "Light");
    }

    #[test]
    fn remembered_places_inside_the_old_folders_follow_them() {
        let root = Root::new("paths");
        let song = root.path("Freequency/Kept.echea");
        let loops = root.path("Freequency Sounds/Loops");
        let other = root.path("Music/Freequency");
        root.write("Freequency Sounds/Loops/beat.wav", "");
        root.write("Freequency/last-song.txt", &song);
        root.write("Freequency/folders.txt", &format!("{loops}\n{other}\n"));
        root.write("Freequency/Unsaved/1/project.txt", &song);
        root.write("Freequency/Unsaved/1/original.txt", &song);
        root.write("Freequency/Unsaved/1/earlier-of.txt", &song);
        folders(&root.0);
        let song = root.path("Echea/Kept.echea");
        let loops = root.path("Echea Sounds/Loops");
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

    #[test]
    fn an_open_copy_under_the_old_name_keeps_the_old_folders_until_it_closes() {
        let root = Root::new("open");
        root.write("Freequency/theme.txt", "Light");
        root.write("Freequency Sounds/orchestra/pack.json", "{}");
        root.write("Freequency/Unsaved/1/lock", "");
        let lock = fs::File::open(root.0.join("Freequency/Unsaved/1/lock")).unwrap();
        lock.lock().unwrap();
        assert_eq!(folders(&root.0), root.named(OLD, OLD_SOUNDS));
        assert_eq!(root.read("Freequency/theme.txt").unwrap(), "Light");
        assert!(!root.0.join("Echea").exists() && !root.0.join("Echea Sounds").exists());
        drop(lock);
        assert_eq!(folders(&root.0), root.named("Echea", "Echea Sounds"));
        assert_eq!(root.read("Echea/theme.txt").unwrap(), "Light");
    }

    #[test]
    fn an_open_old_copy_keeps_its_sound_packs_even_if_both_data_folders_exist() {
        let root = Root::new("open-both");
        root.write("Echea/theme.txt", "Light");
        root.write("Freequency Sounds/orchestra/pack.json", "{}");
        root.write("Freequency/Unsaved/1/lock", "");
        let lock = fs::File::open(root.0.join("Freequency/Unsaved/1/lock")).unwrap();
        lock.lock().unwrap();
        assert_eq!(folders(&root.0), root.named("Echea", OLD_SOUNDS));
        assert!(root.0.join(OLD_SOUNDS).is_dir() && !root.0.join("Echea Sounds").exists());
    }

    #[test]
    fn when_both_folders_exist_the_new_one_is_used_and_neither_changes() {
        let root = Root::new("both");
        for (folder, text) in [(OLD, "old"), ("Echea", "new")] {
            root.write(&format!("{folder}/theme.txt"), text);
            root.write(&format!("{folder} Sounds/theme.txt"), text);
        }
        root.write("Echea/last-song.txt", &root.path("Freequency/Kept.echea"));
        assert_eq!(folders(&root.0), root.named("Echea", "Echea Sounds"));
        for (folder, text) in [(OLD, "old"), ("Echea", "new")] {
            assert_eq!(root.read(&format!("{folder}/theme.txt")).unwrap(), text);
            let sounds = format!("{folder} Sounds/theme.txt");
            assert_eq!(root.read(&sounds).unwrap(), text);
        }
        // The old folder is still there, so a path into it still leads somewhere.
        let kept = root.path("Freequency/Kept.echea");
        assert_eq!(root.read("Echea/last-song.txt").unwrap(), kept);
    }

    #[test]
    fn paths_into_moved_sound_packs_follow_even_if_the_settings_cannot_move() {
        let root = Root::new("half");
        root.write("Freequency Sounds/Loops/beat.wav", "");
        let loops = root.path("Freequency Sounds/Loops");
        root.write("Freequency/folders.txt", &loops);
        root.write("Echea", "");
        assert_eq!(folders(&root.0), root.named(OLD, "Echea Sounds"));
        let loops = root.path("Echea Sounds/Loops");
        assert_eq!(root.read("Freequency/folders.txt").unwrap(), loops);
    }

    #[test]
    fn a_folder_that_cannot_be_moved_is_used_as_it_is() {
        let root = Root::new("stuck");
        root.write("Freequency/last-song.txt", "");
        root.write("Freequency Sounds/orchestra/pack.json", "{}");
        // Files in the way of the new names.
        root.write("Echea", "");
        root.write("Echea Sounds", "");
        assert_eq!(folders(&root.0), root.named(OLD, OLD_SOUNDS));
        assert_eq!(root.read("Freequency/last-song.txt").unwrap(), "");
    }
}
