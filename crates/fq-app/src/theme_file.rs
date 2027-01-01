//! Remembers which theme was chosen, in a small file of its own.

use std::{fs, path::Path};

use fq_ui::look::Theme;

/// Holds the theme's name.
const FILE: &str = "theme.txt";

/// Charcoal if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>) -> Theme {
    let name = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    let name = name.as_deref().map(str::trim);
    let mut themes = Theme::ALL.into_iter();
    themes
        .find(|theme| Some(theme.name()) == name)
        .unwrap_or_default()
}

/// If this fails, the theme still changes, but is not remembered.
pub fn save(folder: Option<&Path>, theme: Theme) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old name or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, theme.name()))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A new folder that does not exist yet.
    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-theme-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn each_theme_comes_back() {
        let folder = folder("saved");
        for theme in Theme::ALL {
            save(Some(&folder), theme);
            assert_eq!(load(Some(&folder)), theme);
        }
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn anything_else_gives_charcoal() {
        save(None, Theme::Light);
        assert_eq!(load(None), Theme::Charcoal);
        let folder = folder("other");
        assert_eq!(load(Some(&folder)), Theme::Charcoal, "no folder");
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(load(Some(&folder)), Theme::Charcoal, "no file");
        for bytes in [&b""[..], b"\xFF\xFELight", b"Sepia", b"Light Black"] {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)), Theme::Charcoal, "{bytes:?}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
