//! What the box lists when it is not finding actions: versions of the song, its sound files,
//! and the tracks of another song.

use std::path::PathBuf;

use fq_format::{Lost, Opened, SoundState, Version};
use fq_model::{SoundFile, TrackId};
use fq_ui::finder::{Finder, Row};

use super::share::Share;
use super::*;
use crate::{
    changes,
    loader::{Searched, Wanted},
};

const ENTER: &str = "↑ ↓ choose     Enter opens it     Esc closes";

/// What the box lists.
pub(super) enum Listing {
    Versions(Vec<Saved>),
    /// A name is being typed for the song as it is now.
    Name,
    Sounds(Vec<(Row, Option<Does>)>),
    Tracks(Box<(PathBuf, Opened)>),
}

/// An earlier version in the list.
#[derive(Clone)]
pub(super) struct Saved {
    version: Version,
    name: String,
    differs: String,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Does {
    Find,
    Collect,
    Copy,
}

fn row(name: String, note: &str, enabled: bool) -> Row {
    Row {
        name,
        group: String::new(),
        note: note.into(),
        keys: None,
        can_change: false,
        enabled,
    }
}

fn has_words(name: &str, typed: &str) -> bool {
    let name = name.to_lowercase();
    let typed = typed.to_lowercase();
    typed.split_whitespace().all(|word| name.contains(word))
}

impl Listing {
    pub(super) fn finder(&self) -> Finder {
        let (label, question, nothing, hint) = match self {
            Self::Versions(_) => (
                "Earlier saves",
                "Which save do you want?",
                "No save matches that.",
                ENTER,
            ),
            Self::Name => (
                "Name this version",
                "What should it be called?",
                "",
                "Enter keeps it     Esc closes",
            ),
            Self::Sounds(_) => (
                "Sound files",
                "The sounds of this song",
                "Nothing matches that.",
                "↑ ↓ choose     Enter does it     Esc closes",
            ),
            Self::Tracks(_) => (
                "Bring in a track",
                "Which track do you want?",
                "No track matches that.",
                "↑ ↓ choose     Enter brings it in     Esc closes",
            ),
        };
        Finder::new(label, question, nothing).with_hint(hint)
    }
}

impl<O: Output> Studio<O> {
    /// Opens the box on the earlier saves and named versions of the song.
    pub(super) fn open_earlier_list(&mut self, text: &mut TextSystem) -> bool {
        // Others may have come or gone since the last look.
        self.files.look_for_earlier();
        if self.files.why_no_earlier().is_some() {
            return false;
        }
        let named = self.files.named_versions();
        let dated = |version: &Version| (*version, fq_platform::date::text(version.saved()));
        let earlier: Vec<_> = self.files.earlier().iter().map(dated).collect();
        let now = self.history.song().clone();
        let saved = (named.into_iter().chain(earlier))
            .map(|(version, name)| {
                let then = self.files.version_song(version);
                let differs =
                    then.map_or("Cannot be read".into(), |then| changes::since(&then, &now));
                Saved {
                    version,
                    name,
                    differs,
                }
            })
            .collect();
        self.open_box(Some(Listing::Versions(saved)), text)
    }

    /// Opens the box to type a name for the song as it is now.
    pub(super) fn open_name_box(&mut self, text: &mut TextSystem) -> bool {
        if self.files.why_no_name().is_some() {
            return false;
        }
        self.open_box(Some(Listing::Name), text)
    }

    /// Opens the box on the sounds of the song, and where each one is.
    pub(super) fn open_sounds_box(&mut self, text: &mut TextSystem) -> bool {
        // A sound that has just been recorded or dropped belongs in the list.
        self.record();
        let media = self.files.media();
        let sounds: Vec<(SoundFile, SoundState)> = (self.song().sound_files())
            .map(|sound| {
                let state = media.as_ref().map(|media| media.state(&sound.file));
                (sound.clone(), state.unwrap_or(SoundState::Missing))
            })
            .collect();
        let count = |wanted: SoundState| sounds.iter().filter(|(_, s)| *s == wanted).count();
        let lost = count(SoundState::Missing) + count(SoundState::Damaged);
        let outside = count(SoundState::Outside);
        let action = |name: &str, note: &str, can: bool, does| {
            (row(name.into(), note, can), can.then_some(does))
        };
        let mut rows = vec![
            action(
                "Find missing files…",
                if lost == 0 { "Nothing is missing" } else { "" },
                lost > 0,
                Does::Find,
            ),
            action(
                "Collect files into the song",
                if outside == 0 {
                    "All are with the song"
                } else {
                    ""
                },
                outside > 0,
                Does::Collect,
            ),
            action(
                "Save a whole copy to send…",
                if lost > 0 {
                    "Find the missing first"
                } else {
                    ""
                },
                lost == 0,
                Does::Copy,
            ),
        ];
        rows.extend(sounds.into_iter().map(|(sound, state)| {
            let note = match state {
                SoundState::Here => "With the song",
                SoundState::Outside => "Outside the song",
                SoundState::Missing => "Missing",
                SoundState::Damaged => "Damaged",
            };
            (row(sound.name, note, false), None)
        }));
        self.open_box(Some(Listing::Sounds(rows)), text)
    }

    /// The rows of the list that match what is typed, and the place of each in the list.
    fn listed_rows(&mut self) -> Vec<(usize, Row)> {
        let typed = self.finder().text().to_owned();
        let song = self.history.song();
        let rows: Vec<Row> = match &self.finding.listing {
            None => Vec::new(),
            Some(Listing::Versions(saved)) => (saved.iter())
                .map(|saved| row(saved.name.clone(), &saved.differs, true))
                .collect(),
            Some(Listing::Name) => {
                let name = fq_format::good_name(&typed);
                let shown = name.map_or("Type a name".into(), |name| {
                    format!("Keep this version as “{name}”")
                });
                return vec![(0, row(shown, "", name.is_some()))];
            }
            Some(Listing::Sounds(rows)) => rows.iter().map(|(row, _)| row.clone()).collect(),
            Some(Listing::Tracks(other)) => {
                let full = song.tracks().count() >= Song::MOST_TRACKS;
                let note = if full { "The song is full" } else { "" };
                (other.1.song.tracks())
                    .map(|(_, track)| row(track.info().name.clone(), note, !full))
                    .collect()
            }
        };
        let rows = rows.into_iter().enumerate();
        rows.filter(|(_, row)| has_words(&row.name, &typed))
            .collect()
    }

    pub(super) fn show_listing(&mut self) {
        let rows = self.listed_rows().into_iter().map(|(_, row)| row).collect();
        self.finder().set_rows(rows);
    }

    /// Does what the chosen row of the list is for.
    pub(super) fn choose_listed(&mut self, chosen: usize, text: &mut TextSystem) {
        let rows = self.listed_rows();
        let Some(&(place, ref listed)) = rows.get(chosen) else {
            return;
        };
        if !listed.enabled {
            return;
        }
        let typed = self.finder().text().to_owned();
        let Some(listing) = self.finding.listing.take() else {
            return;
        };
        self.close_finder(text);
        self.finish_typing_length(false);
        match listing {
            Listing::Versions(saved) => {
                self.settle_playing(text);
                let song = self
                    .files
                    .open_earlier(saved[place].version, self.history.song());
                self.replace_song(song, text);
            }
            Listing::Name => {
                self.record();
                let Some(name) = fq_format::good_name(&typed) else {
                    return;
                };
                if self.files.name_version(name, self.history.song()) {
                    self.note_message = Some(format!("Kept this version as “{name}”."));
                }
            }
            Listing::Sounds(rows) => match rows[place].1 {
                Some(Does::Find) => self.files.ask_where_to_search(),
                Some(Does::Collect) => self.collect_sounds(),
                Some(Does::Copy) => {
                    self.record();
                    self.files.ask_where_to_copy();
                }
                None => {}
            },
            Listing::Tracks(other) => {
                if let Some((id, _)) = other.1.song.tracks().nth(place) {
                    self.bring_track(&other.1, id);
                }
            }
        }
    }

    fn collect_sounds(&mut self) {
        let Some(media) = self.files.media() else {
            return;
        };
        let mut failed = None;
        for sound in self.history.song().sound_files() {
            if media.state(&sound.file) == SoundState::Outside
                && let Err(error) = media.collect(&sound.file)
            {
                failed = Some(error);
            }
        }
        self.note_message = Some(match failed {
            None => "Every sound is with the song.".into(),
            Some(error) => format!("A sound could not be collected: {error}."),
        });
    }

    /// Takes in what the user chose in a window of the Mac's.
    pub(super) fn follow_chosen(&mut self, text: &mut TextSystem) {
        if let Some(folder) = self.files.take_search_folder() {
            self.search_for_lost(folder);
        }
        if let Some(copy) = self.files.take_copied() {
            let name = copy.file_stem().unwrap_or_default().to_string_lossy();
            self.note_message = Some(format!("Saved “{name}” with all its sounds."));
            self.reveal(copy);
        }
        if let Some(other) = self.files.take_borrow() {
            self.open_box(Some(Listing::Tracks(other)), text);
        }
        while let Some(found) = self.files.take_accepted() {
            self.use_found(&found.file, &found.path);
        }
    }

    fn reveal(&mut self, place: PathBuf) {
        self.ask_the_mac(Share::Reveal(place));
    }

    fn search_for_lost(&mut self, folder: PathBuf) {
        let Some(media) = self.files.media() else {
            return;
        };
        let song = self.history.song();
        let recordings: Vec<&str> = (song.recordings())
            .map(|recording| recording.sound.file.as_str())
            .collect();
        let wanted: Vec<Wanted> = (song.sound_files())
            .filter(|sound| {
                let state = media.state(&sound.file);
                matches!(state, SoundState::Missing | SoundState::Damaged)
            })
            .map(|sound| Wanted {
                lost: Lost {
                    file: sound.file.clone(),
                    name: sound.name.clone(),
                },
                // One of many recordings is only ever itself.
                shape: (!recordings.contains(&sound.file.as_str()))
                    .then_some((sound.sample_rate, sound.frames)),
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.note_message = Some("Looking for the missing files…".into());
        self.loader.search(folder, wanted, &media);
    }

    /// Takes in what a search found. Returns whether there was one.
    pub(super) fn follow_search(&mut self) -> bool {
        let Some(Searched {
            back,
            likely,
            wanted,
        }) = self.loader.take_searched()
        else {
            return false;
        };
        for file in &back {
            self.loader.look_again(file);
        }
        let found = back.len();
        let might = likely.len();
        let mut message = format!("Found {found} of {wanted} missing files.");
        if might > 0 {
            message += &format!(" {might} more might be right.");
        }
        self.show_song();
        self.note_message = Some(message);
        self.files.ask_to_use(likely);
        true
    }

    /// Makes the song play this file in place of a lost one, as one step to undo.
    fn use_found(&mut self, lost: &str, path: &std::path::Path) {
        let Some(media) = self.files.media() else {
            return;
        };
        let ending = lost.rsplit('.').next().unwrap_or_default();
        let added = crate::loader::read_file(path)
            .and_then(|bytes| media.add(&bytes, ending).map_err(|error| error.to_string()));
        let file = match added {
            Ok(file) => file,
            Err(why) => {
                self.note_message = Some(why);
                return;
            }
        };
        let commands = self.history.song().replace_sound_file(lost, &file);
        self.history.end_step();
        if let Err(error) = self.history.apply_to(None, &commands) {
            self.note_message = Some(format!("That file was not used, because {error}."));
        }
        self.history.end_step();
        self.show_song();
    }

    /// Adds a track of another song with its sounds, as one step to undo.
    fn bring_track(&mut self, other: &Opened, id: TrackId) {
        let commands = match self.history.song().bring_track(&other.song, id) {
            Ok(commands) => commands,
            Err(error) => {
                self.note_message = Some(format!("The track was not brought in, because {error}."));
                return;
            }
        };
        // The sounds come first, so that an edit never names one that is not there.
        let mut after = self.history.song().clone();
        for command in &commands {
            let _ = after.apply(command.clone());
        }
        let had: Vec<&str> = (self.history.song().sound_files())
            .map(|sound| sound.file.as_str())
            .collect();
        let recordings: Vec<&str> = (after.recordings())
            .map(|recording| recording.sound.file.as_str())
            .collect();
        let mut missing = false;
        if let Some(media) = self.files.media() {
            for sound in after.sound_files() {
                if had.contains(&sound.file.as_str()) {
                    continue;
                }
                let ending = sound.file.rsplit('.').next().unwrap_or_default();
                let copied = other.media.read(&sound.file).and_then(|bytes| {
                    if recordings.contains(&sound.file.as_str()) {
                        media.add_recording(&bytes, ending)
                    } else {
                        media.add(&bytes, ending)
                    }
                });
                missing |= copied.is_err();
            }
        }
        self.history.end_step();
        let made = self.history.apply_to(None, &commands);
        self.history.end_step();
        match made {
            Ok(_) => {
                let last = self.song().tracks().count() - 1;
                if let Some(track) = self.track_at(last) {
                    self.set_chosen(track);
                    self.tracks.reveal = true;
                }
                self.note_message = Some(if missing {
                    "The track is here, but some of its sounds are missing.".into()
                } else {
                    "Brought the track in.".into()
                });
            }
            Err(error) => {
                self.note_message = Some(format!("The track was not brought in, because {error}."));
            }
        }
        self.show_song();
    }
}
