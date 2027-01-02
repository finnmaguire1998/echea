//! Remembers which theme was chosen, in a small file of its own.

use std::{fs, path::Path};

use fq_ui::look::Theme;

/// The first line holds the theme's name, or [`MATCH`]. A second line holds the dark theme
/// that was used last, where the first does not say it.
const FILE: &str = "theme.txt";
const MATCH: &str = "Match the Mac";

/// What was chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Saved {
    /// The theme chosen by hand. While `follows`, it is the same as `dark`.
    pub theme: Theme,
    /// The dark theme that was used last.
    pub dark: Theme,
    /// Light when the Mac is light, and `dark` when it is dark.
    pub follows: bool,
}

/// Charcoal if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>) -> Theme {
    load_saved(folder).theme
}

/// The same, with all that was chosen.
pub fn load_saved(folder: Option<&Path>) -> Saved {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    let mut lines = text.iter().flat_map(|text| text.lines()).map(str::trim);
    let named = |name: Option<&str>| {
        let mut themes = Theme::ALL.into_iter();
        themes.find(|theme| Some(theme.name()) == name)
    };
    let first = lines.next();
    let second = named(lines.next()).filter(|theme| theme.is_dark());
    let follows = first == Some(MATCH);
    let chosen = named(first);
    let dark = chosen.filter(|theme| theme.is_dark());
    let dark = dark.or(second).unwrap_or_default();
    Saved {
        theme: if follows {
            dark
        } else {
            chosen.unwrap_or_default()
        },
        dark,
        follows,
    }
}

/// Remembers a theme chosen by hand. If this fails, the theme still changes, but is not
/// remembered.
pub fn save(folder: Option<&Path>, theme: Theme) {
    let dark = if theme.is_dark() {
        theme
    } else {
        load_saved(folder).dark
    };
    save_saved(
        folder,
        Saved {
            theme,
            dark,
            follows: false,
        },
    );
}

/// The same for all that was chosen.
pub fn save_saved(folder: Option<&Path>, saved: Saved) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    let first = if saved.follows {
        MATCH
    } else {
        saved.theme.name()
    };
    let said = first == saved.dark.name() || !saved.follows && saved.dark == Theme::default();
    let text = if said {
        first.to_owned()
    } else {
        format!("{first}\n{}", saved.dark.name())
    };
    // A crash leaves the old words or the new ones, and never half of them.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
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
    fn matching_the_mac_and_the_last_dark_theme_come_back() {
        let folder = folder("matching");
        save(Some(&folder), Theme::Black);
        save(Some(&folder), Theme::Light);
        let saved = load_saved(Some(&folder));
        assert_eq!(
            (saved.theme, saved.dark, saved.follows),
            (Theme::Light, Theme::Black, false)
        );
        for dark in [Theme::Charcoal, Theme::Black] {
            let following = Saved {
                theme: dark,
                dark,
                follows: true,
            };
            save_saved(Some(&folder), following);
            assert_eq!(load_saved(Some(&folder)), following);
        }
        // A choice by hand ends it.
        save(Some(&folder), Theme::Light);
        assert!(!load_saved(Some(&folder)).follows);
        // As a file from before says it.
        fs::write(folder.join(FILE), "Black").unwrap();
        let saved = load_saved(Some(&folder));
        assert_eq!(
            (saved.theme, saved.dark, saved.follows),
            (Theme::Black, Theme::Black, false)
        );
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
