//! How hard a MIDI keyboard's keys have to be hit, which is one setting for every keyboard.
//! It changes a note's loudness as it arrives, so what is heard and what is recorded agree.

use std::{fs, path::Path};

/// The loudness of every note while the setting is "always the same".
const SAME: u8 = 100;
/// The power that softer playing is lifted by, and the one that it is held down by.
const LIGHT_POWER: f64 = 0.6;
const HEAVY_POWER: f64 = 1.6;
/// Holds the setting's name.
const FILE: &str = "keyboard.txt";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Touch {
    #[default]
    AsPlayed,
    Light,
    Heavy,
    Same,
}

impl Touch {
    pub const ALL: [Self; 4] = [Self::AsPlayed, Self::Light, Self::Heavy, Self::Same];

    /// What the menus call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::AsPlayed => "MIDI keyboard: as played",
            Self::Light => "MIDI keyboard: light touch",
            Self::Heavy => "MIDI keyboard: heavy touch",
            Self::Same => "MIDI keyboard: always the same",
        }
    }

    /// What the file and the shortcuts call it. Never change one.
    pub fn id(self) -> &'static str {
        match self {
            Self::AsPlayed => "as_played",
            Self::Light => "light",
            Self::Heavy => "heavy",
            Self::Same => "same",
        }
    }

    /// The loudness that a key hit this hard plays at, from 1 to 127. Real-time safe.
    pub fn velocity(self, hit: u8) -> u8 {
        let power = match self {
            Self::AsPlayed => return hit,
            Self::Same => return SAME,
            Self::Light => LIGHT_POWER,
            Self::Heavy => HEAVY_POWER,
        };
        let part = f64::from(hit.clamp(1, 127)) / 127.0;
        (127.0 * part.powf(power)).round().clamp(1.0, 127.0) as u8
    }
}

/// As played if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>) -> Touch {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    let text = text.as_deref().map(str::trim);
    let found = Touch::ALL
        .into_iter()
        .find(|touch| Some(touch.id()) == text);
    found.unwrap_or_default()
}

/// If this fails, the setting still changes, but is not remembered.
pub fn save(folder: Option<&Path>, touch: Touch) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old setting or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, touch.id()))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn every_choice_keeps_1_to_127_and_a_harder_hit_is_never_quieter() {
        for touch in Touch::ALL {
            let heard: Vec<u8> = (1..=127).map(|hit| touch.velocity(hit)).collect();
            assert!(heard.iter().all(|v| (1..=127).contains(v)), "{touch:?}");
            assert!(heard.windows(2).all(|pair| pair[0] <= pair[1]), "{touch:?}");
        }
    }

    #[test]
    fn each_choice_follows_its_curve() {
        for hit in 1..=127u8 {
            let part = f64::from(hit) / 127.0;
            let curve = |power: f64| (127.0 * part.powf(power)).round().clamp(1.0, 127.0) as u8;
            assert_eq!(Touch::AsPlayed.velocity(hit), hit);
            assert_eq!(Touch::Light.velocity(hit), curve(0.6), "{hit}");
            assert_eq!(Touch::Heavy.velocity(hit), curve(1.6), "{hit}");
            assert_eq!(Touch::Same.velocity(hit), 100);
        }
        // Worked out by hand, so that the curves cannot quietly change.
        let at = |touch: Touch| [1, 64, 127].map(|hit| touch.velocity(hit));
        assert_eq!(at(Touch::Light), [7, 84, 127]);
        assert_eq!(at(Touch::Heavy), [1, 42, 127]);
    }

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-touch-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn each_choice_comes_back_and_anything_else_gives_as_played() {
        let folder = folder("saved");
        assert_eq!(load(None), Touch::AsPlayed);
        assert_eq!(load(Some(&folder)), Touch::AsPlayed, "no folder");
        for touch in Touch::ALL {
            save(Some(&folder), touch);
            assert_eq!(load(Some(&folder)), touch);
        }
        for bytes in [&b""[..], b"\xFF\xFElight", b"soft", b"light heavy"] {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)), Touch::AsPlayed, "{bytes:?}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
