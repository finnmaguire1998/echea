//! What the user chose for the whole app, such as their own shortcuts, in one small file.
//!
//! A newer version of the app may have written the file, so whatever this one does not
//! know is kept and written back.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use serde_json::{Map, Value};

use crate::safe_file;

const NAME: &str = "settings.json";
/// Far more than any real file.
const MOST_BYTES: u64 = 1_000_000;
const VERSION: u32 = 1;
const HIDES_HELD: &str = "hide_held_shortcuts";

/// What the user chose for the whole app, not for one song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// By action id. `None` means no shortcut.
    pub shortcuts: BTreeMap<String, Option<String>>,
    /// Whether shortcuts do not show while Command is held.
    pub hides_held_shortcuts: bool,
    /// Shortcuts that this version cannot read.
    other_shortcuts: Map<String, Value>,
    /// Every other field.
    other: Map<String, Value>,
}

impl Settings {
    /// `None` if the file is damaged.
    fn read(bytes: &[u8]) -> Option<Self> {
        let Ok(Value::Object(mut other)) = serde_json::from_slice(bytes) else {
            return None;
        };
        let mut settings = Self::default();
        match other.remove("shortcuts") {
            None => {}
            Some(Value::Object(shortcuts)) => {
                for (id, keys) in shortcuts {
                    match keys {
                        Value::Null => _ = settings.shortcuts.insert(id, None),
                        Value::String(keys) => _ = settings.shortcuts.insert(id, Some(keys)),
                        keys => _ = settings.other_shortcuts.insert(id, keys),
                    }
                }
            }
            Some(_) => return None,
        }
        if other.get(HIDES_HELD) == Some(&Value::Bool(true)) {
            settings.hides_held_shortcuts = true;
        }
        other.remove(HIDES_HELD);
        settings.other = other;
        Some(settings)
    }

    /// Who makes the songs, to offer in a new one. Empty if nobody has said.
    pub fn artist(&self) -> &str {
        let artist = self.other.get("artist").and_then(Value::as_str);
        artist.unwrap_or_default()
    }

    pub fn set_artist(&mut self, artist: &str) {
        self.other.insert("artist".into(), artist.into());
    }

    fn write(&self) -> Vec<u8> {
        let mut shortcuts = self.other_shortcuts.clone();
        for (id, keys) in &self.shortcuts {
            shortcuts.insert(id.clone(), keys.clone().into());
        }
        let mut all = self.other.clone();
        // A newer version keeps its own number.
        all.entry("version").or_insert(VERSION.into());
        all.insert("shortcuts".into(), shortcuts.into());
        if self.hides_held_shortcuts {
            all.insert(HIDES_HELD.into(), true.into());
        }
        let mut text = format!("{:#}", Value::Object(all));
        text.push('\n');
        text.into_bytes()
    }
}

/// What was found where the file should be.
enum Found {
    Settings(Settings),
    Missing,
    Damaged,
}

/// The settings file in the app's own folder.
pub struct SettingsFile {
    path: PathBuf,
    /// As they were last read or written, in case the file is lost while the app is open.
    last: Settings,
}

impl SettingsFile {
    /// Also returns whether the file was damaged. A missing file is not.
    pub fn open(folder: &Path) -> (Self, Settings, bool) {
        let path = folder.join(NAME);
        let (settings, damaged) = match find(&path) {
            Ok(Found::Settings(settings)) => (settings, false),
            Ok(Found::Missing) => (Settings::default(), false),
            Ok(Found::Damaged) | Err(_) => (Settings::default(), true),
        };
        let last = settings.clone();
        (Self { path, last }, settings, damaged)
    }

    /// The settings as they were last read or written.
    pub fn last(&self) -> &Settings {
        &self.last
    }

    /// Reads the file again, changes it and writes it. A second copy of the app may have
    /// changed something else in the meantime. A damaged file is kept under another name.
    pub fn change(&mut self, change: impl FnOnce(&mut Settings)) -> io::Result<()> {
        let (mut settings, damaged) = match find(&self.path)? {
            Found::Settings(settings) => (settings, false),
            Found::Missing => (self.last.clone(), false),
            Found::Damaged => (self.last.clone(), true),
        };
        change(&mut settings);
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder)?;
        }
        // A crash leaves the old file or the new one, and never half of one.
        let new = self.path.with_extension("json.new");
        let mut file = safe_file::replace(&new)?;
        file.write_all(&settings.write())?;
        file.sync_all()?;
        drop(file);
        if damaged {
            fs::rename(&self.path, self.free_name())?;
        }
        fs::rename(&new, &self.path)?;
        self.last = settings;
        Ok(())
    }

    /// Where to keep a damaged file, without losing an earlier one.
    fn free_name(&self) -> PathBuf {
        let names = (1..).map(|number: u32| match number {
            1 => "settings-damaged.json".into(),
            _ => format!("settings-damaged-{number}.json"),
        });
        let mut paths = names.map(|name| self.path.with_file_name(name));
        let free = paths.find(|path| fs::symlink_metadata(path).is_err());
        free.expect("the numbers do not run out")
    }
}

/// Fails if there is a file that cannot be read now, but may be in order.
fn find(path: &Path) -> io::Result<Found> {
    let open: io::Result<File> = safe_file::open(OpenOptions::new().read(true), path);
    let mut file = match open {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Found::Missing),
        Err(error) => return Err(error),
    };
    match safe_file::read(&mut file, MOST_BYTES, path) {
        Ok(bytes) => Ok(Settings::read(&bytes).map_or(Found::Damaged, Found::Settings)),
        Err(error) if error.kind() == ErrorKind::InvalidData => Ok(Found::Damaged),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A new folder that is deleted at the end of the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let number = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("fq-settings-{}-{number}", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn with(text: &str) -> Self {
            let folder = Self::new();
            fs::write(folder.0.join(NAME), text).unwrap();
            folder
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.0.join(name)).unwrap()
        }

        fn names(&self) -> Vec<String> {
            let files = fs::read_dir(&self.0).unwrap();
            let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
            let mut names: Vec<_> = names.collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn set(id: &str, keys: Option<&str>) -> impl FnOnce(&mut Settings) {
        let (id, keys) = (id.to_owned(), keys.map(String::from));
        move |settings| _ = settings.shortcuts.insert(id, keys)
    }

    #[test]
    fn a_missing_file_is_no_problem_and_the_first_change_makes_it() {
        let folder = Folder::new();
        let (mut file, settings, damaged) = SettingsFile::open(&folder.0);
        assert_eq!((settings, damaged), (Settings::default(), false));
        assert_eq!(
            folder.names(),
            [""; 0],
            "nothing is written before a change"
        );
        file.change(set("notes.duplicate", Some("cmd+e"))).unwrap();
        file.change(set("song.export", None)).unwrap();
        assert_eq!(folder.names(), [NAME]);
        let text = folder.read(NAME);
        for part in [
            "\"version\": 1",
            "\"notes.duplicate\": \"cmd+e\"",
            "\"song.export\": null",
        ] {
            assert!(text.contains(part), "{text}");
        }
        let (_, settings, damaged) = SettingsFile::open(&folder.0);
        assert!(!damaged);
        let shortcuts: Vec<_> = settings.shortcuts.into_iter().collect();
        let expected = [
            ("notes.duplicate".into(), Some("cmd+e".into())),
            ("song.export".into(), None),
        ];
        assert_eq!(shortcuts, expected);
    }

    #[test]
    fn hiding_the_held_shortcuts_is_remembered_and_can_be_undone() {
        let folder = Folder::new();
        let (mut file, settings, _) = SettingsFile::open(&folder.0);
        assert!(!settings.hides_held_shortcuts);
        file.change(|settings| settings.hides_held_shortcuts = true)
            .unwrap();
        assert!(SettingsFile::open(&folder.0).1.hides_held_shortcuts);
        file.change(|settings| settings.hides_held_shortcuts = false)
            .unwrap();
        assert!(!folder.read(NAME).contains(HIDES_HELD));
        assert!(!SettingsFile::open(&folder.0).1.hides_held_shortcuts);
    }

    #[test]
    fn a_damaged_file_is_kept() {
        let huge = format!("{{\"a\": \"{}\"}}", "b".repeat(MOST_BYTES as usize));
        for text in ["", "{", "[]", "7", "{\"shortcuts\": []}", &huge] {
            let folder = Folder::with(text);
            let (mut file, settings, damaged) = SettingsFile::open(&folder.0);
            assert_eq!((settings, damaged), (Settings::default(), true));
            assert_eq!(folder.names(), [NAME], "nothing moves before a change");
            file.change(set("a", None)).unwrap();
            assert_eq!(folder.read("settings-damaged.json"), text);
            let (_, settings, damaged) = SettingsFile::open(&folder.0);
            assert!(!damaged && settings.shortcuts.len() == 1);
        }
    }

    #[test]
    fn a_second_damaged_file_does_not_replace_the_first() {
        let folder = Folder::with("first");
        let (mut file, ..) = SettingsFile::open(&folder.0);
        file.change(set("a", None)).unwrap();
        fs::write(folder.0.join(NAME), "second").unwrap();
        file.change(set("b", None)).unwrap();
        assert_eq!(folder.read("settings-damaged.json"), "first");
        assert_eq!(folder.read("settings-damaged-2.json"), "second");
        let (_, settings, _) = SettingsFile::open(&folder.0);
        assert_eq!(settings.shortcuts.len(), 2, "the app still knew the first");
    }

    #[test]
    fn what_is_not_known_is_written_back() {
        let folder = Folder::with(
            r#"{"version": 9, "theme": {"name": "Black"},
                "shortcuts": {"new.action": "fn+cmd+e", "chain": ["a", "b"], "c": "cmd+d"}}"#,
        );
        let (mut file, settings, damaged) = SettingsFile::open(&folder.0);
        assert!(!damaged);
        assert_eq!(settings.shortcuts["new.action"], Some("fn+cmd+e".into()));
        assert_eq!(settings.shortcuts.len(), 2);
        file.change(set("c", None)).unwrap();
        let after: Value = serde_json::from_str(&folder.read(NAME)).unwrap();
        let expected = serde_json::json!({
            "version": 9, "theme": {"name": "Black"},
            "shortcuts": {"new.action": "fn+cmd+e", "chain": ["a", "b"], "c": null}
        });
        assert_eq!(after, expected);
    }

    #[test]
    fn two_copies_of_the_app_keep_each_others_changes() {
        let folder = Folder::new();
        let (mut one, ..) = SettingsFile::open(&folder.0);
        let (mut two, ..) = SettingsFile::open(&folder.0);
        one.change(set("a", Some("cmd+1"))).unwrap();
        two.change(set("b", Some("cmd+2"))).unwrap();
        one.change(set("c", Some("cmd+3"))).unwrap();
        let (_, settings, _) = SettingsFile::open(&folder.0);
        assert_eq!(settings.shortcuts.len(), 3);
    }

    #[test]
    fn a_crash_before_the_rename_leaves_the_old_file() {
        let folder = Folder::with(r#"{"shortcuts": {"a": "cmd+1"}}"#);
        fs::write(folder.0.join("settings.json.new"), "{\"shortc").unwrap();
        let (mut file, settings, damaged) = SettingsFile::open(&folder.0);
        assert!(!damaged && settings.shortcuts.len() == 1);
        file.change(set("b", None)).unwrap();
        assert_eq!(folder.names(), [NAME]);
        assert_eq!(SettingsFile::open(&folder.0).1.shortcuts.len(), 2);
    }

    #[test]
    fn a_folder_that_cannot_be_made_is_an_error() {
        let folder = Folder::new();
        let missing = folder.0.join("missing");
        let (mut file, _, damaged) = SettingsFile::open(&missing);
        assert!(!damaged);
        fs::write(&missing, "in its place").unwrap();
        assert!(file.change(set("a", None)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_written_or_read_is_an_error_and_stays_as_it_was() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let text = r#"{"shortcuts": {"a": "cmd+1"}}"#;
        let folder = Folder::with(text);
        let allow = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        let (mut file, ..) = SettingsFile::open(&folder.0);
        allow(&folder.0, 0o500);
        // The administrator may write anywhere, as in some containers.
        let may_write = File::create(folder.0.join("probe")).is_ok();
        let result = file.change(set("b", None));
        allow(&folder.0, 0o700);
        if !may_write {
            assert!(result.is_err());
            assert_eq!(folder.read(NAME), text);
            // It may be in order, so it is neither moved nor replaced.
            allow(&folder.0.join(NAME), 0o000);
            let (mut file, settings, unread) = SettingsFile::open(&folder.0);
            assert!(unread && settings == Settings::default());
            assert!(file.change(set("b", None)).is_err());
            allow(&folder.0.join(NAME), 0o600);
            assert_eq!(folder.read(NAME), text);
        }
        // A link could lead to a file that is not the app's own.
        let other = Folder::new();
        symlink(folder.0.join(NAME), other.0.join(NAME)).unwrap();
        let (mut file, _, unread) = SettingsFile::open(&other.0);
        assert!(unread && file.change(set("b", None)).is_err());
    }

    #[test]
    fn the_folder_does_not_have_to_exist() {
        let folder = Folder::new();
        let inside = folder.0.join("New");
        let (mut file, _, damaged) = SettingsFile::open(&inside);
        assert!(!damaged && !inside.exists());
        file.change(|_| {}).unwrap();
        assert!(inside.join(NAME).exists());
    }
}
