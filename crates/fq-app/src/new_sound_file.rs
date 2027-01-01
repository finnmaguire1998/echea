//! The sound that new synth tracks start with, remembered in a small file of its own.

use std::{fs, path::Path};

use fq_devices::presets::PresetId;

/// Holds the sound's number and its name, with a tab character between them.
const FILE: &str = "new-track-sound.txt";

/// The sound that was chosen. Its name is kept so that it can be said if it has gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSound {
    pub id: PresetId,
    pub name: String,
}

/// `None`, which is the usual sound, if there is no file or it cannot be understood.
pub fn load(folder: Option<&Path>) -> Option<NewSound> {
    let text = fs::read_to_string(folder?.join(FILE)).ok()?;
    let (id, name) = text.strip_suffix('\n').unwrap_or(&text).split_once('\t')?;
    let id = PresetId(id.parse().ok()?);
    let name = name.to_owned();
    (!name.trim().is_empty()).then_some(NewSound { id, name })
}

/// `None` forgets the choice. If this fails, the choice still counts until the app closes.
pub fn save(folder: Option<&Path>, sound: Option<&NewSound>) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    let Some(sound) = sound else {
        let _ = fs::remove_file(file);
        return;
    };
    // A crash leaves the old choice or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let name = sound.name.replace(char::is_control, " ");
    let text = format!("{}\t{name}\n", sound.id.0);
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-new-sound-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn the_choice_comes_back_until_it_is_removed() {
        let folder = folder("saved");
        assert_eq!(load(Some(&folder)), None);
        let sound = NewSound {
            id: PresetId(7),
            name: "Flute, plain".into(),
        };
        save(Some(&folder), Some(&sound));
        assert_eq!(load(Some(&folder)), Some(sound));
        save(Some(&folder), None);
        assert_eq!(load(Some(&folder)), None);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        save(None, None);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_damaged_file_means_the_usual_sound() {
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        for bytes in [&b""[..], b"\xFF\xFE", b"seven\tFlute", b"7", b"7\t \n"] {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)), None, "{bytes:?}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
