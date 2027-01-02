//! The level that each sound file was last given, so that it has it again next time it is put
//! on the timeline. Remembered in a small file of their own.

use std::{fs, path::Path};

use fq_model::SoundTimes;

/// Holds one file on each line: its name in `media/`, a tab character and its level in tenths
/// of a decibel. The name follows from what is in the file.
const FILE: &str = "levels.txt";
/// The oldest are forgotten after this many.
const MOST: usize = 2_000;

/// The remembered levels, from the oldest to the newest.
#[derive(Default)]
pub struct Levels(Vec<(String, i16)>);

impl Levels {
    /// A damaged line is left out.
    pub fn load(folder: Option<&Path>) -> Self {
        let bytes = folder.and_then(|folder| fs::read(folder.join(FILE)).ok());
        let text = String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned();
        let parse = |line: &str| {
            let (name, level) = line.split_once('\t')?;
            let level: i16 = level.parse().ok()?;
            let allowed = SoundTimes::QUIETEST..=SoundTimes::LOUDEST;
            (!name.is_empty() && allowed.contains(&level)).then(|| (name.to_owned(), level))
        };
        Self(text.lines().filter_map(parse).collect())
    }

    /// 0 for a file that was never given one.
    pub fn of(&self, file: &str) -> i16 {
        let found = self.0.iter().find(|(name, _)| name == file);
        found.map_or(0, |(_, level)| *level)
    }

    /// If saving fails, the level is still used, but not remembered after the app closes.
    pub fn remember(&mut self, folder: Option<&Path>, file: &str, level: i16) {
        if self.of(file) == level {
            return;
        }
        self.0.retain(|(name, _)| name != file);
        if level != 0 {
            self.0.push((file.to_owned(), level));
        }
        let extra = self.0.len().saturating_sub(MOST);
        self.0.drain(..extra);
        let Some(folder) = folder else { return };
        let file = folder.join(FILE);
        // A crash leaves the old list or the new one, and never half of one.
        let new = file.with_extension("txt.new");
        let lines = self.0.iter();
        let text: String = lines
            .map(|(name, level)| format!("{name}\t{level}\n"))
            .collect();
        let _ = fs::create_dir_all(folder)
            .and_then(|()| fs::write(&new, text))
            .and_then(|()| fs::rename(&new, &file));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_remembered_and_a_damaged_line_is_left_out() {
        let name = format!("fq-levels-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        let place = Some(folder.as_path());
        let mut levels = Levels::load(place);
        assert_eq!(levels.of("a.wav"), 0);
        levels.remember(place, "a.wav", 35);
        levels.remember(place, "b.wav", -20);
        levels.remember(place, "a.wav", 40);
        let levels = Levels::load(place);
        assert_eq!((levels.of("a.wav"), levels.of("b.wav")), (40, -20));
        fs::write(
            folder.join(FILE),
            "a.wav\tloud\n\t3\nb.wav\t9999\nc.wav\t5\n",
        )
        .unwrap();
        let mut levels = Levels::load(place);
        assert_eq!((levels.of("a.wav"), levels.of("c.wav")), (0, 5));
        levels.remember(place, "c.wav", 0);
        assert_eq!(Levels::load(place).of("c.wav"), 0);
        fs::remove_dir_all(&folder).unwrap();
    }
}
