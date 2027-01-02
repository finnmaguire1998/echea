//! The parts that are kept, each one a very small song folder in the library. The same
//! reader that opens songs reads them, so a damaged one is treated the same way.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use fq_devices::sampler;
use fq_engine::sample::SoundData;
use fq_format::{EXTENSION, Identity, Media, OpenError, Project};
use fq_model::Song;
use fq_time::Tempo;

use crate::{loader::all_sounds, sound::instrument};

/// The most characters in the name of a part, so that it fits in a file's name.
pub const MOST_NAME: usize = 60;
/// Parts are heard at the rate that songs are exported at.
const SAMPLE_RATE: u32 = 48_000;

/// A kept part, as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub name: String,
    pub folder: PathBuf,
    /// What is in it, or why it cannot be used.
    pub look: Result<Look, &'static str>,
}

/// What the row of a part shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Each note's start and length as shares of the part, and its height from 0, the
    /// lowest, to 1.
    pub notes: Vec<[f32; 3]>,
    /// In ticks.
    pub length: i64,
    pub bpm: f64,
}

pub const NEWER: &str = "Made by a newer Echea";
pub const DAMAGED: &str = "Damaged";

/// A part's name with nothing that a file's name cannot have. `None` if nothing is left.
pub fn clean(name: &str) -> Option<String> {
    let name = name.replace(|c: char| c.is_control() || c == '/' || c == ':', " ");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name
        .trim_start_matches('.')
        .chars()
        .take(MOST_NAME)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Where a part with this name goes: with the first number from 2 that is free.
fn free_folder(parts: &Path, name: &str) -> PathBuf {
    let at = |name: &str| parts.join(format!("{name}.{EXTENSION}"));
    let numbered = (2..).map(|number| at(&format!("{name} {number}")));
    let mut all = std::iter::once(at(name)).chain(numbered);
    let free = all.find(|folder| fs::symlink_metadata(folder).is_err());
    free.expect("there are always more numbers")
}

fn name_of(folder: &Path) -> String {
    let name = folder.file_stem().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Every part in this folder, in the order of their names.
pub fn list(parts: &Path) -> Vec<Saved> {
    let entries = fs::read_dir(parts).into_iter().flatten().flatten();
    let folders = entries
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ending| ending == EXTENSION) && path.is_dir());
    let mut list: Vec<_> = folders
        .map(|folder| Saved {
            name: name_of(&folder),
            look: read(&folder).map(|(part, _)| look(&part)),
            folder,
        })
        .collect();
    list.sort_by_key(|saved| saved.name.to_lowercase());
    list
}

/// A part and its sounds. This changes nothing on the disk.
pub fn read(folder: &Path) -> Result<(Song, Media), &'static str> {
    let opened = Project::read_saved(folder).map_err(|error| match error {
        OpenError::Newer => NEWER,
        _ => DAMAGED,
    })?;
    if !opened.problems.is_empty() || opened.song.part_of().is_none() {
        return Err(DAMAGED);
    }
    Ok((opened.song, opened.media))
}

/// The small picture never needs more notes than this.
const MOST_SHOWN: usize = 2_000;

fn look(part: &Song) -> Look {
    let (_, clip, times) = part.part_of().expect("`read` checked this");
    let clip = part.clip(clip).expect("this is its clip");
    // The notes as the clip plays them, with its loop and its trimmed ends.
    let heard = clip.heard_notes();
    let notes: Vec<_> = (times.passes())
        .flat_map(|pass| {
            heard.iter().filter_map(move |(_, note)| {
                let start = note.start.max(pass.content.start);
                let end = (note.start + note.length).min(pass.content.end);
                (end > start).then(|| fq_model::Note {
                    start: pass.at + (start - pass.content.start),
                    length: end - start,
                    ..*note
                })
            })
        })
        .take(MOST_SHOWN)
        .collect();
    let low = notes.iter().map(|note| note.pitch).min().unwrap_or(0);
    let high = notes.iter().map(|note| note.pitch).max().unwrap_or(0);
    let length = times.length.max(1);
    let share = |ticks: i64| (ticks as f64 / length as f64) as f32;
    let shown = notes.iter().map(|note| {
        let above = f32::from(note.pitch - low) / f32::from((high - low).max(1));
        [share(note.start), share(note.length), above]
    });
    Look {
        notes: shown.collect(),
        length: times.length,
        bpm: part.tempo().bpm(),
    }
}

/// Writes a part with copies of its sounds, and returns its folder.
pub fn keep(parts: &Path, name: &str, part: &Song, from: &Media) -> Result<PathBuf, String> {
    let failed = |error: String| format!("The part could not be kept. {error}");
    fs::create_dir_all(parts).map_err(|error| failed(format!("{error}.")))?;
    let folder = free_folder(parts, name);
    let identity = Identity::new(SystemTime::now());
    let made = Project::create(&folder, part, &identity, Some(from))
        .map_err(|error| failed(error.to_string()))
        .and_then(|project| {
            let closed = project.close();
            closed.map_err(|error| failed(format!("{error}.")))
        });
    // Nothing was there before, so all of it is from this try.
    made.inspect_err(|_| drop(fs::remove_dir_all(&folder)))?;
    Ok(folder)
}

/// Gives a part another name, and returns its new folder.
pub fn rename(folder: &Path, name: &str) -> Result<PathBuf, String> {
    if name_of(folder) == name {
        return Ok(folder.to_owned());
    }
    let parts = folder.parent().unwrap_or(Path::new("."));
    let new = match only_the_capitals_change(parts, folder, name) {
        true => parts.join(format!("{name}.{EXTENSION}")),
        false => free_folder(parts, name),
    };
    let renamed = fs::rename(folder, &new);
    renamed.map_err(|error| format!("The part could not be renamed. {error}."))?;
    Ok(new)
}

/// Whether the new name is the part's own in other capitals. A Mac sees one name there, so the
/// part must not count as being in its own way.
fn only_the_capitals_change(parts: &Path, folder: &Path, name: &str) -> bool {
    let wanted = format!("{name}.{EXTENSION}");
    let taken = fs::read_dir(parts).into_iter().flatten().flatten();
    name_of(folder).to_lowercase() == name.to_lowercase()
        && !taken
            .map(|entry| entry.file_name())
            .any(|found| found == wanted.as_str())
}

/// The sound of a part at this tempo, with its own instrument and effects, and its end
/// faded out. `None` if it cannot be read or played. This takes a while.
pub fn render(folder: &Path, tempo: Tempo) -> Option<SoundData> {
    let (mut part, media) = read(folder).ok()?;
    part.apply(fq_model::Command::SetTempo(tempo)).ok()?;
    let sounds = all_sounds(&part, &media);
    let mut carry_on = |_| true;
    let sound = fq_compiler::render_to_end(&part, &sounds, instrument, SAMPLE_RATE, &mut carry_on);
    let (left, right) = sound.ok()??;
    sampler::prepare(SAMPLE_RATE, left, Some(right))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use fq_model::{ClipId, Command};

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-parts-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn part() -> Song {
        let mut song = Song::default();
        let clip = ClipId::new(0);
        for (pitch, start) in [(60, 0), (72, 3840)] {
            let note = fq_model::Note {
                pitch,
                velocity: 100,
                start,
                length: 960,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            song.apply(add).unwrap();
        }
        song.part(clip).unwrap()
    }

    fn nowhere() -> Media {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let song = folder(&format!("nowhere-{number}"));
        let project = Project::create(
            &song,
            &Song::default(),
            &Identity::new(SystemTime::now()),
            None,
        );
        project.unwrap().media()
    }

    #[test]
    fn a_kept_part_comes_back_with_its_look() {
        let parts = folder("kept");
        let first = keep(&parts, "Beat", &part(), &nowhere()).unwrap();
        let second = keep(&parts, "Beat", &part(), &nowhere()).unwrap();
        assert_ne!(first, second);
        let all = list(&parts);
        let names: Vec<_> = all.iter().map(|saved| saved.name.as_str()).collect();
        assert_eq!(names, ["Beat", "Beat 2"]);
        let look = all[0].look.as_ref().unwrap();
        assert_eq!(look.bpm, 120.0);
        assert_eq!(look.length, part().part_of().unwrap().2.length);
        assert_eq!(look.notes.len(), 2);
        assert_eq!([look.notes[0][2], look.notes[1][2]], [0.0, 1.0]);
        assert!(!first.join("journal.log").exists(), "nothing is left open");
        let renamed = rename(&second, "Fill").unwrap();
        assert_eq!(name_of(&renamed), "Fill");
        assert_eq!(list(&parts)[1].name, "Fill");
        fs::remove_dir_all(&parts).unwrap();
    }

    #[test]
    fn a_damaged_or_newer_part_is_named_and_left_alone() {
        let parts = folder("damaged");
        let damaged = keep(&parts, "Damaged one", &part(), &nowhere()).unwrap();
        let newer = keep(&parts, "Newer one", &part(), &nowhere()).unwrap();
        let file = damaged.join("project.json");
        fs::write(&file, b"{ not a song").unwrap();
        let text = fs::read_to_string(newer.join("project.json")).unwrap();
        let version = text.find("\"version\": ").unwrap() + "\"version\": ".len();
        let end = version + text[version..].find(',').unwrap();
        let later = format!("{}9999{}", &text[..version], &text[end..]);
        fs::write(newer.join("project.json"), &later).unwrap();
        let all = list(&parts);
        assert_eq!(all[0].look, Err(DAMAGED));
        assert_eq!(all[1].look, Err(NEWER));
        assert_eq!(fs::read(&file).unwrap(), b"{ not a song");
        assert_eq!(
            fs::read_to_string(newer.join("project.json")).unwrap(),
            later
        );
        fs::remove_dir_all(&parts).unwrap();
    }

    /// The same kind of damage that songs are tried with.
    #[test]
    fn random_damage_to_a_part_never_breaks_anything() {
        let parts = folder("random");
        let kept = keep(&parts, "Beat", &part(), &nowhere()).unwrap();
        let file = kept.join("project.json");
        let whole = fs::read(&file).unwrap();
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |most: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % most as u64) as usize
        };
        for _ in 0..2_000 {
            let mut bytes = whole.clone();
            for _ in 0..1 + below(4) {
                // One cut short and then shortened again can be empty.
                if bytes.is_empty() {
                    break;
                }
                let at = below(bytes.len());
                match below(4) {
                    0 => bytes[at] = below(256) as u8,
                    1 => drop(bytes.remove(at)),
                    2 => bytes.insert(at, b"\"{}[],:-9e"[below(10)]),
                    _ => bytes.truncate(at.max(1)),
                }
            }
            fs::write(&file, &bytes).unwrap();
            let all = list(&parts);
            assert_eq!(all.len(), 1);
            if all[0].look.is_ok() {
                read(&kept).unwrap();
            }
        }
        fs::remove_dir_all(&parts).unwrap();
    }

    #[test]
    fn the_picture_shows_the_notes_as_the_part_plays_them() {
        let parts = folder("looped");
        let mut looped = part();
        let (_, clip, times) = looped.part_of().unwrap();
        let longer = fq_model::ClipTimes {
            length: times.length * 2,
            ..times
        };
        let track = looped.tracks().next().unwrap().0;
        let placed = fq_model::Command::ChangeClip(clip, track, longer);
        looped.apply(placed).unwrap();
        let kept = keep(&parts, "Beat", &looped, &nowhere()).unwrap();
        let look = list(&parts).remove(0).look.unwrap();
        assert_eq!(look.notes.len(), 4, "{kept:?}");
        assert!(look.notes[2][0] >= 0.5);
        fs::remove_dir_all(&parts).unwrap();
    }

    #[test]
    fn a_part_is_played_at_the_tempo_asked_for() {
        let parts = folder("tempo");
        let kept = keep(&parts, "Beat", &part(), &nowhere()).unwrap();
        let heard = |bpm| {
            let sound = render(&kept, Tempo::new(bpm).unwrap()).unwrap();
            sound.frames()
        };
        assert!(heard(60.0) * 2 > heard(120.0) * 3);
        fs::remove_dir_all(&parts).unwrap();
    }

    #[test]
    fn a_name_keeps_only_what_a_file_can_have() {
        assert_eq!(clean("  ..Drum/loop:\t1 "), Some("Drum loop 1".into()));
        assert_eq!(clean(" / "), None);
        assert_eq!(clean(&"a".repeat(90)).unwrap().len(), MOST_NAME);
    }
}
