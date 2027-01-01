//! The searches that the user keeps, remembered in a small file of their own.

use std::{fs, path::Path};

use crate::instruments::{FILES_TAB, INSTRUMENTS_TAB};

/// Holds one search on each line: its tab, its words and its name, with a tab character
/// between them.
const FILE: &str = "searches.txt";
const TABS: [(&str, usize); 2] = [("instruments", INSTRUMENTS_TAB), ("files", FILES_TAB)];

/// A search that was kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// The tab that it opens.
    pub tab: usize,
    /// What goes in the search box.
    pub words: String,
    /// What its row is called.
    pub name: String,
}

impl Kept {
    /// A search for what was typed, named after it. `None` if there are no words.
    pub fn new(tab: usize, typed: &str) -> Option<Self> {
        let words = field(typed)?;
        let name = words.clone();
        Some(Self { tab, words, name })
    }
}

/// Text that can be one field of a line, or `None` if nothing is left of it.
pub fn field(text: &str) -> Option<String> {
    let text = text.replace(char::is_control, " ");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// The searches in their order. A damaged line is left out.
pub fn load(folder: Option<&Path>) -> Vec<Kept> {
    let bytes = folder.and_then(|folder| fs::read(folder.join(FILE)).ok());
    let bytes = bytes.unwrap_or_default();
    let lines = bytes.split(|byte| *byte == b'\n');
    let lines = lines.filter_map(|line| std::str::from_utf8(line).ok());
    lines.filter_map(parse).collect()
}

fn parse(line: &str) -> Option<Kept> {
    let mut fields = line.split('\t');
    let tab = fields.next()?;
    let (_, tab) = TABS.into_iter().find(|(word, _)| *word == tab)?;
    let words = field(fields.next()?)?;
    let name = field(fields.next()?)?;
    fields.next().is_none().then_some(Kept { tab, words, name })
}

/// If this fails, the searches still change, but that is not remembered.
pub fn save(folder: Option<&Path>, searches: &[Kept]) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old list or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let lines = searches.iter().filter_map(|kept| {
        let (tab, _) = TABS.into_iter().find(|(_, tab)| *tab == kept.tab)?;
        Some(format!("{tab}\t{}\t{}\n", kept.words, kept.name))
    });
    let text: String = lines.collect();
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-searches-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn kept(tab: usize, words: &str, name: &str) -> Kept {
        Kept {
            tab,
            words: words.into(),
            name: name.into(),
        }
    }

    #[test]
    fn a_search_is_named_after_its_words() {
        let new = Kept::new(FILES_TAB, "  dark\tpad \n");
        assert_eq!(new, Some(kept(FILES_TAB, "dark pad", "dark pad")));
        assert_eq!(Kept::new(FILES_TAB, "   "), None);
    }

    #[test]
    fn the_searches_come_back_in_their_order() {
        let folder = folder("saved");
        assert_eq!(load(Some(&folder)), [], "no file");
        let searches = [
            kept(INSTRUMENTS_TAB, "dark pad", "Night"),
            kept(FILES_TAB, "kick", "kick"),
        ];
        save(Some(&folder), &searches);
        assert_eq!(load(Some(&folder)), searches);
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        save(Some(&folder), &[]);
        assert_eq!(load(Some(&folder)), []);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_damaged_line_is_ignored_and_the_others_stay() {
        save(None, &[kept(FILES_TAB, "a", "a")]);
        assert_eq!(load(None), []);
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        let text = b"files\tkick\tKicks\n\xFF\xFE\neffects\ta\tb\nfiles\tonly two\n\
            files\t \tblank words\nfiles\tx\t \n\ninstruments\tpad\tPads\textra\n\
            instruments\tbass\tBass\n";
        fs::write(folder.join(FILE), text).unwrap();
        let expected = [
            kept(FILES_TAB, "kick", "Kicks"),
            kept(INSTRUMENTS_TAB, "bass", "Bass"),
        ];
        assert_eq!(load(Some(&folder)), expected);
        fs::remove_dir_all(&folder).unwrap();
    }
}
