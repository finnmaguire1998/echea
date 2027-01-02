//! Keeping versions, sharing a whole copy, looking for lost sounds and reading another song.

use std::path::{Path, PathBuf};

use fq_format::{EXTENSION, Opened, Project, SoundState};
use fq_model::Song;

use super::*;

/// Why the present song was not left, said as the title of the problem.
const NOT_KEPT_TITLE: &str = "The song as it is now could not be kept";

/// A lost sound, and a file that may be it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFile {
    /// Its name in `media/`.
    pub file: String,
    /// What it was called when it was added.
    pub name: String,
    pub path: PathBuf,
}

/// What the user is being asked.
#[derive(Debug)]
pub(super) enum Asking {
    SearchFolder,
    CopyPlace,
    Borrow,
    /// Whether to use the first of these, which have only the right name.
    Use(Vec<FoundFile>),
}

/// What the user chose that the window has not taken yet.
#[derive(Default)]
pub(super) struct Chosen {
    search_in: Option<PathBuf>,
    copied: Option<PathBuf>,
    borrow: Option<Box<(PathBuf, Opened)>>,
    accepted: Vec<FoundFile>,
}

const USE_BUTTONS: &[&str] = &["Use it", "Leave it"];

impl Files {
    /// Keeps the present song among the earlier saves. Returns whether it could.
    pub(super) fn keep_present(&mut self, folder: &Path, song: &Song) -> bool {
        match fq_format::keep_version(folder, song, &self.identity, self.media().as_ref(), None) {
            Ok(()) => {
                self.notice = Some("The song as it was just now is in Earlier saves.");
                true
            }
            Err(error) => {
                self.tell(NOT_KEPT_TITLE, &error.to_string());
                false
            }
        }
    }

    /// The copies with names, newest first. This reads the disk.
    pub fn named_versions(&self) -> Vec<(Version, String)> {
        let found = self.project_folder().map(fq_format::named_versions);
        found.unwrap_or_default()
    }

    /// Why no version can be named, if none can.
    pub fn why_no_name(&self) -> Option<&'static str> {
        self.project_folder().is_none().then_some(NEVER_SAVED)
    }

    /// The song of a version, for showing how it differs.
    pub fn version_song(&self, version: Version) -> Option<Song> {
        let folder = self.project_folder()?;
        Project::open_version(folder, version)
            .ok()
            .map(|opened| opened.song)
    }

    /// Keeps the song as it is now under a name. Returns whether it did. If not, the user has
    /// been told.
    pub fn name_version(&mut self, name: &str, song: &Song) -> bool {
        if self.waiting.is_some() {
            return false;
        }
        let Some(folder) = self.project_folder().map(Path::to_owned) else {
            return false;
        };
        // A damaged original is never written to.
        if self.original.is_some() {
            self.tell(
                "Save the song first",
                "This song came from a damaged project, which Echea does not write to.",
            );
            return false;
        }
        let media = self.media();
        let kept =
            fq_format::keep_version(&folder, song, &self.identity, media.as_ref(), Some(name));
        match kept {
            Ok(()) => {
                self.look_for_earlier();
                true
            }
            Err(error) => {
                self.tell("This version could not be kept", &error.to_string());
                false
            }
        }
    }

    /// Asks for a folder to look for lost sounds in.
    pub fn ask_where_to_search(&mut self) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::More(Asking::SearchFolder));
            self.requests.push_back(Request::ChooseSearchFolder);
        }
    }

    pub fn take_search_folder(&mut self) -> Option<PathBuf> {
        self.more.search_in.take()
    }

    /// Asks where to put a copy of the song with all its sounds.
    pub fn ask_where_to_copy(&mut self) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::More(Asking::CopyPlace));
            let name = format!("{} copy.{EXTENSION}", self.name());
            self.requests.push_back(Request::ChoosePlace {
                name,
                extension: EXTENSION,
            });
        }
    }

    /// Where the whole copy was just made, once.
    pub fn take_copied(&mut self) -> Option<PathBuf> {
        self.more.copied.take()
    }

    /// Asks for a song to bring a track in from.
    pub fn ask_for_song_to_borrow(&mut self) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::More(Asking::Borrow));
            self.requests.push_back(Request::ChooseProject);
        }
    }

    /// The other song that was chosen, and its folder, once.
    pub fn take_borrow(&mut self) -> Option<Box<(PathBuf, Opened)>> {
        self.more.borrow.take()
    }

    /// Asks about each file that only has a lost sound's name.
    pub fn ask_to_use(&mut self, found: Vec<FoundFile>) {
        let Some(first) = found.first() else {
            return;
        };
        if self.waiting.is_some() {
            return;
        }
        let title = format!("Use this file for “{}”?", first.name);
        let detail = format!(
            "It has the same name, but its contents differ from what the song used:\n\n{}",
            first.path.display()
        );
        self.waiting = Some(Waiting::More(Asking::Use(found)));
        self.requests.push_back(Request::Ask {
            title,
            detail,
            buttons: USE_BUTTONS,
        });
    }

    /// The next file that the user agreed to, once.
    pub fn take_accepted(&mut self) -> Option<FoundFile> {
        self.more.accepted.pop()
    }

    pub(super) fn more_reply(&mut self, asking: Asking, reply: Reply, song: &Song) {
        match (asking, reply) {
            (Asking::SearchFolder, Reply::Path(Some(path))) => self.more.search_in = Some(path),
            (Asking::CopyPlace, Reply::Path(Some(path))) => self.copy_whole(path, song),
            (Asking::Borrow, Reply::Path(Some(path))) => match Project::read_saved(&path) {
                Ok(opened) => self.more.borrow = Some(Box::new((path, opened))),
                Err(error) => self.tell("That song could not be read", &error.to_string()),
            },
            (Asking::Use(mut found), Reply::Button(button)) => {
                let first = found.remove(0);
                if button == 0 {
                    self.more.accepted.push(first);
                }
                self.ask_to_use(found);
            }
            _ => {}
        }
    }

    /// Makes a copy of the song that has every one of its sounds with it.
    fn copy_whole(&mut self, chosen: PathBuf, song: &Song) {
        const TITLE: &str = "The copy could not be made";
        let Some(place) = self.checked_place(chosen, EXTENSION) else {
            return;
        };
        if self.place.as_ref().is_some_and(|here| same(here, &place)) {
            self.tell(
                TITLE,
                "Choose another name, so that this song is not replaced.",
            );
            return;
        }
        let media = self.media();
        let lost = song.sound_files().any(|sound| {
            let state = media.as_ref().map(|media| media.state(&sound.file));
            !matches!(state, Some(SoundState::Here | SoundState::Outside))
        });
        if lost {
            self.tell(
                TITLE,
                "Some of the song’s sounds are missing. Find them first, in Sound files.",
            );
            return;
        }
        match keep_copy(&place, song, media.as_ref()) {
            Ok(()) => self.more.copied = Some(place),
            Err(error) => self.tell(TITLE, &error.to_string()),
        }
    }
}
