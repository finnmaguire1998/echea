//! Which project is open, and what stands between its edits and being lost.
//!
//! This decides what to ask the user, and the window does the asking. It hands
//! over [`Request`]s and gets a [`Reply`] to each one.
//!
//! Every edit goes into a journal at once. A song that has not been saved
//! anywhere yet has its own project in a private folder, so it is just as safe.

use crate::part_export::Held;
use std::{
    collections::VecDeque,
    fs::{self, File},
    io, iter,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, SystemTime},
};

use fq_format::{
    EXTENSION, Identity, Media, OpenError, Opened, Project, SongId, Version,
    second_copy::original_of,
};
use fq_model::{Chain, Command, DeviceId, Effect, Pad, Song, Track, words::Splice};

use crate::{
    drop::Over,
    export, recent_file,
    second_copy::{News, SecondCopy},
    starter,
};

/// How long to wait before the journal is forced to the disk again.
const DISK_REST: Duration = Duration::from_millis(200);
/// How many problems to list. More would not fit on the screen.
const LISTED: usize = 8;
/// Why a song that has no folder has no earlier saves.
pub const NEVER_SAVED: &str = "Save the song first.";
/// What to say if the song was saved, but what was there before was not.
const NOT_KEPT: &str = "Saved, but the earlier save of this song could not be kept.";

/// Holds the path of the last song that was saved or opened. It is empty if there
/// is none, and missing if nobody has made or opened anything here yet.
pub(crate) const LAST_SONG: &str = "last-song.txt";
/// The folder, among the app's own files, of the song that New copies.
const START_SONG: &str = "Starting song.echea";
/// How songs ended when the app was called Freequency. They are left as they are.
const OLD_EXTENSION: &str = "freeq";
const FROM_BEFORE: &str = "This song was saved before the app was renamed, and songs ending in \
    .freeq are not supported. It has not been changed.";

/// The ending of a sound file's name.
const SOUND: &str = "wav";
const MIDI: &str = "mid";
/// What to say if exporting would replace a file that the user was not asked about.
pub const NAME_TAKEN: [&str; 2] = [
    "A file with this name already exists",
    "Choose another name.",
];

/// What the window about second copies says, and offers.
const SECOND_COPY: &str = "Keep a second copy of every song";
const SECOND_COPY_WHY: &str = "Choose another disk or folder, and each save also writes the song \
    there, so that a lost or broken disk does not take your songs with it.";
const SECOND_COPY_BUTTONS: &[&str] = &["Choose a folder…", "Cancel", "Off"];

/// Something the window should do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Drag a sound file of this out of the window. It needs no reply.
    DragOut {
        name: String,
        colour: [u8; 3],
        held: Held,
    },
    /// Let the user choose a project. Reply with its path.
    ChooseProject,
    /// Let the user choose where to put something new. Reply with a path.
    ChoosePlace {
        name: String,
        extension: &'static str,
        /// Why the window is open, if that needs saying.
        message: Option<&'static str>,
    },
    /// Let the user choose sound files, or only one. Reply with their paths.
    ChooseSounds {
        several: bool,
    },
    /// Let the user choose a folder of sounds. Reply with its path.
    ChooseSoundFolder,
    /// Let the user choose where second copies go. Reply with its path.
    ChooseCopyFolder,
    /// Let the user choose a file of recorded instruments. Reply with its path.
    ChoosePack,
    /// Let the user choose a MIDI file. Reply with its path.
    ChooseMidi,
    /// Let the user choose a picture. Reply with its path.
    ChoosePicture,
    /// Ask a question. Reply with the number of a button.
    Ask {
        title: String,
        detail: String,
        buttons: &'static [&'static str],
    },
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// `None` if the user cancelled.
    Path(Option<PathBuf>),
    /// Empty if the user cancelled.
    Paths(Vec<PathBuf>),
    Button(usize),
}

const SAVE_BUTTONS: &[&str] = &["Save", "Cancel", "Don’t Save"];

/// What to do once the current song is safe or no longer wanted.
#[derive(Clone, Copy, Debug)]
enum Next {
    New,
    Open,
    Quit,
    /// Open [`Files::chosen`].
    Earlier,
    /// Open [`Files::chosen_recent`].
    Recent,
}

/// What the user is being asked.
#[derive(Debug)]
enum Waiting {
    Project,
    /// A question of yes or no that the studio asked.
    Confirm,
    /// Where to save, and what to do after that.
    Place(Option<Next>),
    /// Where to put the sound.
    /// Where to put a file of a track or parts.
    PartPlace(Held),
    ExportPlace,
    /// Which sound files to use, and the track whose sound to replace, if any.
    Sounds(Option<Over>),
    SoundFolder,
    /// Where second copies go, or nowhere.
    SecondCopy,
    CopyFolder,
    Pack,
    Midi,
    Picture,
    /// Where to save this MIDI file.
    MidiPlace(Vec<u8>),
    /// Whether to save first.
    Save(Next),
    /// Whether to restore unsaved edits.
    Restore(Box<Found>),
    /// The user only needs to read something.
    Read,
}

/// A project with edits that were never saved.
#[derive(Debug)]
struct Found {
    /// Where the user saved it, if they did.
    place: Option<PathBuf>,
    opened: Opened,
    /// See [`Files::original`].
    original: Option<PathBuf>,
    /// See [`Files::earlier_of`].
    earlier_of: Option<PathBuf>,
    /// The private folder of the window that crashed. `None` if the user opened
    /// this project themself.
    left_by: Option<Private>,
}

pub struct Files {
    /// Where private folders go. `None` if there should not be any.
    folder: Option<PathBuf>,
    /// `None` if unsaved songs cannot be kept anywhere.
    private: Option<Private>,
    /// Where edits are recorded.
    project: Option<Project>,
    /// Where the song's sounds are, if there is no project that has them.
    sounds: Option<Media>,
    /// Where the user saved the song, if they did.
    place: Option<PathBuf>,
    /// A damaged project that the song came from. It must not be replaced.
    original: Option<PathBuf>,
    /// The name of the song that was opened from its second copy, until it is saved.
    copy_name: Option<String>,
    /// The second copy of each song.
    pub(crate) second: SecondCopy,
    /// The project that the song is an earlier save of, until it is saved.
    earlier_of: Option<PathBuf>,
    /// The earlier saves, newest first. Kept here because reading them takes the disk.
    earlier: Vec<Version>,
    /// The earlier save to open, and the folder that it is from.
    chosen: Option<Box<(PathBuf, Opened)>>,
    /// The song as it was last saved.
    saved: Song,
    /// Which song it is, whatever is done to its music.
    identity: Identity,
    /// Found when the app started, and not dealt with yet.
    found: VecDeque<Found>,
    /// See [`LAST_SONG`]. `None` if this program may not keep files.
    last_song: Option<PathBuf>,
    /// This program's own folder, for the list of recent songs. Unlike `folder`, it stays
    /// when the app is about to close.
    own_folder: Option<PathBuf>,
    /// The songs that were opened or saved lately, newest first. Kept here so that the
    /// menus do not read the disk each time.
    recent: Vec<PathBuf>,
    /// The recent song to open.
    chosen_recent: Option<PathBuf>,
    /// Whether a starting song is kept. Kept here so that the menus do not look on the disk
    /// each time.
    has_start: bool,
    /// The last song, until the questions from the start have been answered.
    reopen: Option<PathBuf>,
    /// There is no [`LAST_SONG`], so the starter loop is the song to show.
    first_time: bool,
    /// See [`is_starter`](Self::is_starter).
    is_starter: bool,
    /// Where the user wants the sound, until that is taken.
    export_place: Option<PathBuf>,
    /// What to write, and where the user wants it, until it is taken.
    part_place: Option<(Held, PathBuf)>,
    /// The picture that was chosen.
    picture: Option<PathBuf>,
    /// The sound files that the user chose, until they are taken.
    chosen_sounds: Option<(Vec<PathBuf>, Option<Over>)>,
    sound_folder: Option<PathBuf>,
    /// The answer to a question of the studio's, until it is taken.
    confirmed: Option<usize>,
    pack: Option<PathBuf>,
    /// The MIDI file that the user chose, until it is taken.
    midi: Option<PathBuf>,
    /// The name of the MIDI file that was just saved, until that has been said.
    midi_saved: Option<String>,
    waiting: Option<Waiting>,
    requests: VecDeque<Request>,
    disk: Disk,
    /// Why edits are not safe from a crash at the moment.
    problem: Option<String>,
    /// Something else that the user should know, until the next save.
    notice: Option<&'static str>,
}

impl Files {
    /// `folder` is where this program keeps its own files. Without one, only
    /// songs that have been saved are safe from a crash.
    ///
    /// Also returns the song to show first.
    pub fn new(folder: Option<&Path>) -> (Self, Song) {
        let mut files = Self {
            folder: folder.map(|folder| folder.join("Unsaved")),
            private: None,
            project: None,
            sounds: None,
            place: None,
            original: None,
            copy_name: None,
            second: SecondCopy::new(folder),
            earlier_of: None,
            earlier: Vec::new(),
            chosen: None,
            saved: Song::default(),
            identity: Identity::new(SystemTime::now()),
            found: VecDeque::new(),
            last_song: folder.map(|folder| folder.join(LAST_SONG)),
            own_folder: folder.map(Path::to_owned),
            recent: recent_file::load(folder),
            chosen_recent: None,
            has_start: folder.is_some_and(|folder| is_there(&folder.join(START_SONG))),
            reopen: None,
            first_time: false,
            is_starter: false,
            export_place: None,
            part_place: None,
            picture: None,
            chosen_sounds: None,
            sound_folder: None,
            confirmed: None,
            pack: None,
            midi: None,
            midi_saved: None,
            waiting: None,
            requests: VecDeque::new(),
            disk: Disk::new(),
            problem: None,
            notice: None,
        };
        let mut useless = Vec::new();
        if let Some(folder) = &files.folder {
            (files.found, useless) = left_behind(folder);
        }
        match files.last_song.as_ref().map(fs::read_to_string) {
            Some(Ok(path)) => files.reopen = (!path.is_empty()).then(|| path.into()),
            Some(Err(error)) => files.first_time = error.kind() == io::ErrorKind::NotFound,
            None => {}
        }
        if files.first_time && files.found.is_empty() && useless.is_empty() {
            let song = files.start_with_loop();
            return (files, song);
        }
        files.start_untitled(&Song::default(), None);
        let mut song = None;
        if useless.is_empty() {
            song = files.ask_about_found();
        } else {
            files.tell(
                "An unsaved song could not be restored",
                &format!(
                    "Its files are damaged. They have been kept, in case someone can repair \
                     them:\n\n{}",
                    useless.join("\n")
                ),
            );
        }
        (files, song.unwrap_or_default())
    }

    pub fn next_request(&mut self) -> Option<Request> {
        self.requests.pop_front()
    }

    /// The name of the open project.
    pub fn name(&self) -> String {
        let name = self.place.as_ref().and_then(|place| place.file_stem());
        let name = name.map(|name| name.to_string_lossy().into_owned());
        let name = name.or_else(|| self.copy_name.clone());
        name.unwrap_or_else(|| "Untitled".into())
    }

    /// Which song is open, for remembering how it is viewed.
    pub fn song_id(&self) -> SongId {
        self.identity.id
    }

    /// Whether the starter loop is open and nobody has done anything to it yet.
    pub fn is_starter(&self) -> bool {
        self.is_starter
    }

    /// Whether nothing would be lost without this song's edits. An empty song that
    /// has not been saved anywhere is not worth keeping.
    pub fn is_saved(&self, song: &Song) -> bool {
        *song == self.saved || (self.place.is_none() && *song == Song::default())
    }

    /// Something the user should know.
    pub fn message(&self) -> Option<&str> {
        self.problem.as_deref().or(self.notice)
    }

    /// Starts a new song, unless the user has to answer something first.
    /// Returns the song to show instead of the current one, if there is one.
    pub fn new_song(&mut self, song: &Song) -> Option<Song> {
        self.leave(Next::New, song)
    }

    /// Lets the user open a project. See [`new_song`](Self::new_song).
    pub fn open(&mut self, song: &Song) -> Option<Song> {
        self.leave(Next::Open, song)
    }

    /// The recent songs, newest first, as of the latest look.
    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }

    /// Reads the list again, because another window may have changed it.
    pub fn look_for_recent(&mut self) {
        self.recent = recent_file::load(self.own_folder.as_deref());
        let start = self.start_place();
        self.has_start = start.is_some_and(|place| is_there(&place));
    }

    /// Whether New copies a song that the user chose.
    pub fn has_start(&self) -> bool {
        self.has_start
    }

    fn start_place(&self) -> Option<PathBuf> {
        Some(self.own_folder.as_ref()?.join(START_SONG))
    }

    /// Keeps a copy of this song and its sounds, for New to copy from now on. Returns what to
    /// say, if it worked. If not, the user has been told.
    pub fn use_for_new(&mut self, song: &Song) -> Option<&'static str> {
        if self.waiting.is_some() {
            return None;
        }
        let Some(place) = self.start_place() else {
            self.tell(
                "The starting song could not be kept",
                "Echea has nowhere to keep its own files.",
            );
            return None;
        };
        // A new song is another song, so its title and cover are its own.
        let mut song = song.clone();
        song.apply(Command::SetDetails(Box::default()))
            .expect("a song can always have no details");
        if let Err(error) = keep_copy(&place, &song, self.media().as_ref()) {
            self.tell("The starting song could not be kept", &error.to_string());
            return None;
        }
        self.has_start = true;
        Some("New songs will start from this one.")
    }

    /// Gives up the starting song. Returns what to say, if it worked. If not, the user has
    /// been told.
    pub fn start_blank(&mut self) -> Option<&'static str> {
        if self.waiting.is_some() {
            return None;
        }
        match fs::remove_dir_all(self.start_place()?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                self.tell("The starting song could not be removed", &error.to_string());
                None
            }
            _ => {
                self.has_start = false;
                Some("New songs will start blank.")
            }
        }
    }

    /// Shows a new song: a copy of the starting one, if there is one that can be used.
    fn begin_new(&mut self) -> Song {
        self.end_first_time();
        self.forget_current();
        self.identity = Identity::new(SystemTime::now());
        let kept = self.start_place().filter(|place| is_there(place));
        self.has_start = kept.is_some();
        match kept.as_deref().map(Project::read_saved) {
            Some(Ok(opened)) if opened.problems.is_empty() => {
                // As if it had just been saved, so there is nothing to lose until someone
                // changes it.
                let song = opened.song;
                if self.make_untitled(song.clone())
                    && let Some(project) = &mut self.project
                {
                    // If this fails, recording the edits tries again, and says why.
                    let _ = project.take_sounds(&song, &opened.media);
                } else {
                    self.sounds = Some(opened.media);
                }
                song
            }
            other => {
                let song = Song::default();
                self.start_untitled(&song, None);
                let why = match other {
                    Some(Ok(opened)) => Some(opened.problems.join("\n")),
                    Some(Err(error)) => Some(error.to_string()),
                    None => None,
                };
                if let Some(why) = why {
                    self.tell(
                        "Your starting song could not be used",
                        &format!("This new song is empty instead.\n\n{why}"),
                    );
                }
                song
            }
        }
    }

    /// Empties the list of recent songs. No song is touched.
    pub fn clear_recent(&mut self) {
        recent_file::save(self.own_folder.as_deref(), &[]);
        self.recent.clear();
    }

    /// Opens a song from the list. See [`new_song`](Self::new_song).
    pub fn open_recent(&mut self, place: PathBuf, song: &Song) -> Option<Song> {
        // Looked at before anything is asked, so that nobody saves for nothing.
        if self.waiting.is_some() || self.is_already_open(&place) || self.is_gone(&place) {
            return None;
        }
        self.chosen_recent = Some(place);
        self.leave(Next::Recent, song)
    }

    /// Whether this is the song in this window. If so, the user has been told.
    fn is_already_open(&mut self, path: &Path) -> bool {
        let open = self.place.as_ref().is_some_and(|place| same(place, path)) && self.is_in_place();
        if open {
            self.tell(
                "This project is already open",
                "It is the one in this window.",
            );
        }
        open
    }

    /// Whether a recent song cannot be found. If so, the user has been told, and it has
    /// left the list, unless its disk is only not connected.
    fn is_gone(&mut self, place: &Path) -> bool {
        let reason = if let Some(disk) = unconnected_disk(place) {
            format!("The disk “{disk}” is not connected. Connect it and try again. It is here:")
        } else if matches!(place.try_exists(), Ok(false)) {
            self.recent = recent_file::remove(self.own_folder.as_deref(), place);
            "It may have been moved, renamed or deleted, so it has been taken off the list. \
             It was here:"
                .into()
        } else {
            return false;
        };
        let name = place.file_stem().unwrap_or_default().to_string_lossy();
        self.tell(
            &format!("“{name}” could not be opened"),
            &format!("{reason}\n\n{}", place.display()),
        );
        true
    }

    /// The earlier saves of this song, newest first, as of the latest look.
    pub fn earlier(&self) -> &[Version] {
        &self.earlier
    }

    /// Why there is no earlier save to open, if there is none.
    pub fn why_no_earlier(&self) -> Option<&'static str> {
        match self.project_folder() {
            None => Some(NEVER_SAVED),
            Some(_) if self.earlier.is_empty() => Some("There are no earlier saves yet."),
            Some(_) => None,
        }
    }

    /// Looks on the disk again for the earlier saves.
    pub fn look_for_earlier(&mut self) {
        let found = self.project_folder().map(fq_format::versions);
        self.earlier = found.unwrap_or_default();
    }

    /// The folder that the song is saved in, or came from.
    fn project_folder(&self) -> Option<&Path> {
        let place = self.place.as_deref().or(self.original.as_deref());
        place.or(self.earlier_of.as_deref())
    }

    /// Opens an earlier save as an unsaved song. See [`new_song`](Self::new_song).
    pub fn open_earlier(&mut self, version: Version, song: &Song) -> Option<Song> {
        if self.waiting.is_some() {
            return None;
        }
        let folder = self.project_folder()?.to_owned();
        // Read before anything is asked, because saving first could remove this copy.
        match Project::open_version(&folder, version) {
            Ok(opened) => self.chosen = Some(Box::new((folder, opened))),
            Err(error) => {
                self.look_for_earlier();
                self.tell("The earlier save could not be opened", &error.to_string());
                return None;
            }
        }
        self.leave(Next::Earlier, song)
    }

    /// Shows the chosen earlier save as a song that has not been saved anywhere.
    fn show_chosen(&mut self) -> Option<Song> {
        let (folder, opened) = *self.chosen.take()?;
        self.end_first_time();
        // Still not to be replaced.
        let original = self.original.clone();
        self.forget_current();
        self.identity = opened.identity;
        self.start_untitled(&opened.song, Some(opened.media));
        if let (Some(private), Some(original)) = (&self.private, &original) {
            private.write(ORIGINAL, Some(original));
        }
        self.original = original;
        if let Some(private) = &self.private {
            private.write(EARLIER_OF, Some(&folder));
        }
        self.earlier_of = Some(folder);
        self.look_for_earlier();
        self.tell_problems(&opened.problems);
        Some(opened.song)
    }

    fn tell_problems(&mut self, problems: &[String]) {
        if problems.is_empty() {
            return;
        }
        let mut detail = problems[..problems.len().min(LISTED)].join("\n");
        if problems.len() > LISTED {
            detail += &format!("\nThere are {} more.", problems.len() - LISTED);
        }
        if self.original.is_some() {
            detail += "\n\nThe original has not been changed. Save this one under another name.";
        }
        self.tell("Some of this project could not be used", &detail);
    }

    /// Closes the app, unless the user has to answer something first.
    pub fn quit(&mut self, song: &Song) {
        self.leave(Next::Quit, song);
    }

    /// The app is closing and nothing more can be asked. Unsaved edits stay in
    /// the journal, and are offered when the app starts again.
    pub fn close(&mut self, song: &Song) {
        self.second.close();
        if self.is_saved(song) {
            self.forget_current();
            if let Some(private) = self.private.take() {
                private.remove();
            }
        } else if !self.is_in_place() || self.problem.is_some() {
            // This is the last chance to keep them.
            self.protect(song);
        }
    }

    pub fn save(&mut self, song: &Song) {
        if self.waiting.is_none() {
            self.save_then(None, song);
        }
    }

    pub fn save_as(&mut self) {
        if self.waiting.is_none() {
            self.choose_place(None);
        }
    }

    /// Asks for a file of `held`, called `name`, to be dragged out of the window.
    pub fn ask_to_drag(&mut self, name: String, colour: [u8; 3], held: Held) {
        if self.waiting.is_none() {
            let request = Request::DragOut { name, colour, held };
            self.requests.push_back(request);
        }
    }

    /// As [`ask_where_to_export`](Self::ask_where_to_export), for a track or parts.
    pub fn ask_where_to_export_part(&mut self, name: String, held: Held) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::PartPlace(held));
            self.requests.push_back(Request::ChoosePlace {
                name,
                extension: SOUND,
                message: None,
            });
        }
    }

    pub fn take_part_place(&mut self) -> Option<(Held, PathBuf)> {
        self.part_place.take()
    }

    /// Asks where to put the sound. Does nothing if something else is being asked.
    pub fn ask_where_to_export(&mut self, name: &str, message: Option<&'static str>) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::ExportPlace);
            self.requests.push_back(Request::ChoosePlace {
                name: format!("{name}.{SOUND}"),
                extension: SOUND,
                message,
            });
        }
    }

    /// Asks for a picture file. Does nothing if something else is being asked.
    pub fn ask_for_picture(&mut self) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::Picture);
            self.requests.push_back(Request::ChoosePicture);
        }
    }

    /// The picture that was chosen, once.
    pub fn take_picture(&mut self) -> Option<PathBuf> {
        self.picture.take()
    }

    /// Whether the song has been saved under a name.
    pub fn is_named(&self) -> bool {
        self.place.is_some()
    }

    /// The place that was chosen, once.
    pub fn take_export_place(&mut self) -> Option<PathBuf> {
        self.export_place.take()
    }

    /// Asks for `several` sound files or only one, to do what dropping them there would do.
    /// Does nothing if something else is being asked.
    pub fn ask_for_sounds(&mut self, over: Option<Over>, several: bool) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::Sounds(over));
            self.requests.push_back(Request::ChooseSounds { several });
        }
    }

    /// Asks for a pack file. Does nothing if something else is being asked.
    pub fn ask_for_pack(&mut self) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::Pack);
            self.requests.push_back(Request::ChoosePack);
        }
    }

    /// The pack file that was chosen, once.
    pub fn take_pack(&mut self) -> Option<PathBuf> {
        self.pack.take()
    }

    /// Asks for a folder of sounds. Does nothing if something else is being asked.
    pub fn ask_for_sound_folder(&mut self) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::SoundFolder);
            self.requests.push_back(Request::ChooseSoundFolder);
        }
    }

    /// The folder of sounds that was chosen, once.
    pub fn take_sound_folder(&mut self) -> Option<PathBuf> {
        self.sound_folder.take()
    }

    /// The files that were chosen and what they are for, once.
    pub fn take_chosen_sounds(&mut self) -> Option<(Vec<PathBuf>, Option<Over>)> {
        self.chosen_sounds.take()
    }

    /// Asks where second copies go. Does nothing if something else is being asked.
    pub fn ask_about_second_copy(&mut self) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::SecondCopy);
            let now = match self.second.folder() {
                Some(folder) => format!("Copies go to:\n{}", folder.display()),
                None => "It is off.".into(),
            };
            self.requests.push_back(Request::Ask {
                title: SECOND_COPY.into(),
                detail: format!("{SECOND_COPY_WHY}\n\n{now}"),
                buttons: SECOND_COPY_BUTTONS,
            });
        }
    }

    fn choose_copy_folder(&mut self, folder: Option<PathBuf>) {
        // A song's own files are all that belong in its folder.
        if let Some(folder) = &folder
            && is_in_project(&folder.join("copy"))
        {
            return self.tell(
                "Choose another folder",
                "This folder is an Echea song, and only the song’s own files belong in it.",
            );
        }
        if let Err(error) = self.second.choose(folder) {
            self.tell("The second copy could not be set up", &format!("{error}."));
        }
    }

    /// Takes in what the second copy has to say. Returns what to show on the status line.
    pub fn follow_second_copy(&mut self) -> Option<String> {
        let mut status = None;
        // The others wait until the user can read them.
        while self.waiting.is_none()
            && let Some(news) = self.second.news()
        {
            match news {
                News::Away(disk) => {
                    status = Some(format!(
                        "Saved. The second copy will follow when “{disk}” is back."
                    ));
                }
                News::Failed { song, why } => self.tell(
                    &format!("The second copy of “{song}” could not be made"),
                    &format!("The song itself is safe.\n\n{why}"),
                ),
            }
        }
        status
    }

    /// Asks for a MIDI file. Does nothing if something else is being asked.
    pub fn ask_for_midi(&mut self) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::Midi);
            self.requests.push_back(Request::ChooseMidi);
        }
    }

    /// The MIDI file that was chosen, once.
    pub fn take_midi(&mut self) -> Option<PathBuf> {
        self.midi.take()
    }

    /// Asks where to save this MIDI file. Does nothing if something else is being asked.
    pub fn ask_where_to_save_midi(&mut self, name: &str, file: Vec<u8>) {
        if self.waiting.is_none() {
            self.waiting = Some(Waiting::MidiPlace(file));
            // These two have a meaning of their own in a file's name.
            let name = name.replace(['/', ':'], "-");
            self.requests.push_back(Request::ChoosePlace {
                name: format!("{name}.{MIDI}"),
                extension: MIDI,
                message: None,
            });
        }
    }

    /// The name of the MIDI file that was just saved, once.
    pub fn take_midi_saved(&mut self) -> Option<String> {
        self.midi_saved.take()
    }

    fn save_midi(&mut self, chosen: PathBuf, file: &[u8]) {
        let Some(place) = self.checked_place(chosen, MIDI) else {
            return;
        };
        match export::write_whole(&place, file) {
            Ok(()) => {
                let name = place.file_name().unwrap_or_default().to_string_lossy();
                self.midi_saved = Some(name.into_owned());
            }
            Err(error) => self.tell("The MIDI file could not be saved", &format!("{error}.")),
        }
    }

    /// Whether the user has something to answer or read first.
    pub fn is_asking(&self) -> bool {
        self.waiting.is_some()
    }

    fn export_to(&mut self, chosen: PathBuf) {
        self.export_place = self.checked_place(chosen, SOUND);
    }

    /// Where a new file with this ending can go. If it cannot go where the user chose, they
    /// have been told.
    fn checked_place(&mut self, chosen: PathBuf, ending: &str) -> Option<PathBuf> {
        let place = with_extension(chosen.clone(), ending);
        if is_in_project(&place) {
            self.tell(
                "Choose another place",
                "This folder is an Echea song, and only the song’s own files belong in it.",
            );
        } else if place != chosen && export::exists(&place) {
            // The system's window asked about another name.
            let [title, detail] = NAME_TAKEN;
            self.tell(title, detail);
        } else {
            return Some(place);
        }
        None
    }

    /// Records edits, in the order they were made. `song` already has them.
    pub fn record(&mut self, edits: &[Command], song: &Song) {
        if edits.is_empty() {
            return;
        }
        self.end_first_time();
        if self.problem.is_some() || !self.is_in_place() {
            // Some earlier edits are missing from the journal.
            return self.protect(song);
        }
        if let Some(project) = &mut self.project {
            // An edit must never name a sound that is not there yet.
            let sounds = project.follow_sounds(song);
            let result = project.record(edits);
            self.recorded(result.and(sounds));
        }
    }

    fn is_in_place(&self) -> bool {
        self.project.as_ref().is_some_and(Project::is_in_place)
    }

    /// Records all of the song's unsaved edits again, somewhere else if the
    /// project has gone.
    fn protect(&mut self, song: &Song) {
        if !self.is_in_place() {
            return self.lose_project(song);
        }
        if let Some(project) = &mut self.project {
            let sounds = project.follow_sounds(song);
            let result = project.record_again(&edits_between(&self.saved, song));
            self.recorded(result.and(sounds));
        }
    }

    fn recorded(&mut self, result: io::Result<()>) {
        match result {
            Ok(()) => {
                self.problem = None;
                // If this fails, only a power cut could lose the edits.
                if let Some(Ok(journal)) = self.project.as_ref().map(Project::journal) {
                    self.disk.sync(journal);
                }
            }
            Err(error) => self.unprotected(&error),
        }
    }

    /// The project's folder has been moved or deleted, or was never made. Its
    /// journal is no use there, so the song becomes an unsaved one.
    fn lose_project(&mut self, song: &Song) {
        // The old project still has its sounds open.
        let sounds = self.media();
        self.project = None;
        if self.place.take().is_some() {
            self.notice =
                Some("This song’s project was moved or deleted. Choose Save to keep the song.");
            self.earlier.clear();
        }
        if let Some(private) = &self.private {
            private.point_to(None);
        }
        self.start_untitled(song, sounds);
    }

    /// The song's sounds, wherever they are.
    pub fn media(&self) -> Option<Media> {
        let project = self.project.as_ref().map(Project::media);
        project.or_else(|| self.sounds.clone())
    }

    /// Takes in what the user chose. Returns the song to show instead of the
    /// current one, if there is one.
    pub fn reply(&mut self, reply: Reply, song: &Song) -> Option<Song> {
        if !self.is_saved(song) {
            // The user has already started on something else.
            self.reopen = None;
        }
        match (self.waiting.take()?, reply) {
            (Waiting::Project, Reply::Path(Some(path))) => return self.open_project(&path),
            (Waiting::Place(next), Reply::Path(Some(path))) => {
                if self.save_in(path, song) {
                    return next.and_then(|next| self.go_on(next));
                }
            }
            (Waiting::ExportPlace, Reply::Path(Some(path))) => self.export_to(path),
            (Waiting::PartPlace(held), Reply::Path(Some(path))) => {
                let place = self.checked_place(path, SOUND);
                self.part_place = place.map(|place| (held, place));
            }
            (Waiting::MidiPlace(file), Reply::Path(Some(path))) => self.save_midi(path, &file),
            (Waiting::Midi, Reply::Paths(paths)) => self.midi = paths.into_iter().next(),
            (Waiting::Picture, Reply::Paths(paths)) => self.picture = paths.into_iter().next(),
            (Waiting::SoundFolder, Reply::Path(Some(path))) => self.sound_folder = Some(path),
            (Waiting::SecondCopy, Reply::Button(0)) => {
                self.waiting = Some(Waiting::CopyFolder);
                self.requests.push_back(Request::ChooseCopyFolder);
            }
            (Waiting::SecondCopy, Reply::Button(2)) => self.choose_copy_folder(None),
            (Waiting::CopyFolder, Reply::Path(Some(path))) => self.choose_copy_folder(Some(path)),
            (Waiting::Pack, Reply::Path(Some(path))) => self.pack = Some(path),
            (Waiting::Sounds(over), Reply::Paths(paths)) if !paths.is_empty() => {
                self.chosen_sounds = Some((paths, over));
            }
            (Waiting::Save(next), Reply::Button(0)) => return self.save_then(Some(next), song),
            (Waiting::Save(next), Reply::Button(2)) => return self.go_on(next),
            (Waiting::Restore(found), Reply::Button(0)) => {
                // The others are offered again the next time.
                self.found.clear();
                self.reopen = None;
                return self.take_over(*found, true);
            }
            (Waiting::Restore(found), Reply::Button(2)) => {
                if found.left_by.is_none() {
                    return self.take_over(*found, false);
                }
                self.discard(*found);
                return self.ask_about_found();
            }
            (Waiting::Restore(found), _) => {
                if let (Some(place), Some(last)) = (&found.place, &self.reopen)
                    && same(place, last)
                {
                    // Opening it now would ask the same again.
                    self.reopen = None;
                }
                drop(found);
                return self.ask_about_found();
            }
            (Waiting::Read, _) => return self.ask_about_found(),
            (Waiting::Confirm, Reply::Button(button)) => self.confirmed = Some(button),
            _ => {}
        }
        None
    }

    /// Asks about unsaved edits, or goes straight on if there are none.
    fn leave(&mut self, next: Next, song: &Song) -> Option<Song> {
        if self.waiting.is_some() {
            return None;
        }
        if self.is_saved(song) {
            return self.go_on(next);
        }
        self.waiting = Some(Waiting::Save(next));
        self.requests.push_back(Request::Ask {
            title: format!("Do you want to save the changes to “{}”?", self.name()),
            detail: "If you don’t save, they will be lost.".into(),
            buttons: SAVE_BUTTONS,
        });
        None
    }

    fn go_on(&mut self, next: Next) -> Option<Song> {
        match next {
            Next::New => Some(self.begin_new()),
            Next::Open => {
                // The current song stays until another one has been opened.
                self.waiting = Some(Waiting::Project);
                self.requests.push_back(Request::ChooseProject);
                None
            }
            Next::Earlier => self.show_chosen(),
            Next::Recent => {
                let place = self.chosen_recent.take()?;
                // It may have gone while the user was answering.
                if self.is_gone(&place) {
                    return None;
                }
                self.open_project(&place)
            }
            Next::Quit => {
                self.forget_current();
                if let Some(private) = self.private.take() {
                    private.remove();
                }
                // Keep nothing more, now that the user has decided.
                self.folder = None;
                self.requests.push_back(Request::Quit);
                None
            }
        }
    }

    fn save_then(&mut self, next: Option<Next>, song: &Song) -> Option<Song> {
        if self.place.is_some() && !self.is_in_place() {
            self.lose_project(song);
        }
        let Some(place) = self.place.clone() else {
            self.choose_place(next);
            return None;
        };
        if self.save_in(place, song) {
            return next.and_then(|next| self.go_on(next));
        }
        None
    }

    fn choose_place(&mut self, next: Option<Next>) {
        self.waiting = Some(Waiting::Place(next));
        let name = format!("{}.{EXTENSION}", self.name());
        self.requests.push_back(Request::ChoosePlace {
            name,
            extension: EXTENSION,
            message: None,
        });
    }

    /// Returns whether it worked. If not, the user has been told.
    fn save_in(&mut self, place: PathBuf, song: &Song) -> bool {
        if self.place.is_some() && !self.is_in_place() {
            // This also unlocks it, so that it can be saved where it is now.
            self.lose_project(song);
        }
        let place = with_extension(place, EXTENSION);
        if self.original.as_ref().is_some_and(|o| same(o, &place)) {
            self.tell(
                "Choose another name",
                "Echea never replaces a damaged project, because someone may be able to \
                 repair it.",
            );
            return false;
        }
        let here = self.place.as_ref().is_some_and(|p| same(p, &place));
        if !here && original_of(&place).is_some() {
            self.tell(
                "Choose another place",
                "That song is a second copy, which Echea keeps up to date itself.",
            );
            return false;
        }
        // A song that already has a place stays there, so this is another one.
        let from = self.place.as_ref().or(self.earlier_of.as_ref());
        let identity = match from {
            Some(from) if !same(from, &place) => self.identity.copy(SystemTime::now()),
            _ => self.identity,
        };
        let sounds = self.media();
        let result = match &mut self.project {
            Some(project) if here => (project.follow_sounds(song))
                .and_then(|()| project.save(song))
                .map_err(OpenError::Io),
            _ => Project::create(&place, song, &identity, sounds.as_ref()).map(|project| {
                self.forget_current();
                self.project = Some(project);
            }),
        };
        if let Err(error) = result {
            self.tell("The song could not be saved", &error.to_string());
            return false;
        }
        if let Some(private) = &self.private {
            private.point_to(Some(&place));
            private.write(EARLIER_OF, None);
        }
        self.remember(Some(&place));
        self.recent = recent_file::add(self.own_folder.as_deref(), &place);
        self.end_first_time();
        self.second.saved(&place);
        self.copy_name = None;
        self.place = Some(place);
        self.original = None;
        self.identity = identity;
        self.saved = song.clone();
        self.problem = None;
        let unkept = self.project.as_mut().is_some_and(Project::take_unkept);
        self.notice = unkept.then_some(NOT_KEPT);
        self.earlier_of = None;
        self.look_for_earlier();
        true
    }

    fn open_project(&mut self, path: &Path) -> Option<Song> {
        if self.is_already_open(path) {
            return None;
        }
        if is_from_before(path) {
            self.tell("The project could not be opened", FROM_BEFORE);
            return None;
        }
        if let Some(first) = original_of(path) {
            return self.open_copy(path, &first);
        }
        let opened = match Project::open(path) {
            Ok(opened) => opened,
            Err(error) => {
                self.tell("The project could not be opened", &error.to_string());
                return None;
            }
        };
        self.open_found(path, opened)
    }

    /// Opens a second copy as a song that has not been saved anywhere, so that nothing is
    /// ever saved into it.
    fn open_copy(&mut self, path: &Path, first: &Path) -> Option<Song> {
        let opened = match Project::read_saved(path) {
            Ok(opened) => opened,
            Err(error) => {
                self.tell("The project could not be opened", &error.to_string());
                return None;
            }
        };
        self.end_first_time();
        self.forget_current();
        self.identity = opened.identity;
        self.start_untitled(&opened.song, Some(opened.media));
        if let Some(private) = &self.private {
            private.write(EARLIER_OF, Some(path));
        }
        self.earlier_of = Some(path.to_owned());
        self.copy_name = name_of_first(path);
        self.look_for_earlier();
        let mut detail = format!(
            "The first one is here:\n{}\n\nSaving this one asks for a new place.",
            first.display()
        );
        if !opened.problems.is_empty() {
            let listed = opened.problems.len().min(LISTED);
            detail += &format!("\n\n{}", opened.problems[..listed].join("\n"));
        }
        self.tell("This is a second copy", &detail);
        Some(opened.song)
    }

    /// Opens the song that was open last, or the starter loop, if it is not too late
    /// for that.
    fn open_last(&mut self) -> Option<Song> {
        if self.first_time && !self.is_starter {
            return Some(self.start_with_loop());
        }
        let place = self.reopen.take()?;
        // Looking inside would already change an old one.
        let error = if is_from_before(&place) {
            FROM_BEFORE.into()
        } else {
            match Project::open(&place) {
                Ok(opened) => return self.open_found(&place, opened),
                // Two windows are normal.
                Err(OpenError::InUse) => return None,
                Err(error) => error.to_string(),
            }
        };
        let reason = if place.try_exists().unwrap_or(true) {
            format!("{error} It is here:")
        } else {
            "It may have been moved, renamed or deleted, or its drive may not be connected. \
             It was here:"
                .into()
        };
        let name = place.file_stem().unwrap_or_default().to_string_lossy();
        self.tell(
            &format!("“{name}” could not be opened"),
            &format!("{reason}\n\n{}", place.display()),
        );
        // Saying so once is enough.
        self.remember(None);
        None
    }

    fn open_found(&mut self, path: &Path, opened: Opened) -> Option<Song> {
        let found = Found {
            place: Some(path.to_owned()),
            opened,
            original: None,
            earlier_of: None,
            left_by: None,
        };
        if found.opened.unsaved.is_some() {
            self.ask_to_restore(found);
            return None;
        }
        self.take_over(found, false)
    }

    /// Makes a project the current one, with or without its unsaved edits.
    fn take_over(&mut self, found: Found, restore: bool) -> Option<Song> {
        let Found {
            place,
            opened,
            original,
            earlier_of,
            left_by,
        } = found;
        let mut project = opened.project;
        if let Some(project) = &mut project {
            let result = if restore {
                project.keep_unsaved()
            } else {
                project.discard_unsaved()
            };
            if let Err(error) = result {
                let error = OpenError::Io(error).to_string();
                self.tell("The project could not be opened", &error);
                return None;
            }
        }
        self.end_first_time();
        self.forget_current();
        if let Some(place) = &place {
            self.recent = recent_file::add(self.own_folder.as_deref(), place);
        }
        self.identity = opened.identity;
        let unsaved = opened.unsaved.filter(|_| restore);
        let song = unsaved.unwrap_or_else(|| opened.song.clone());
        match (project, place) {
            (Some(project), place) => {
                self.project = Some(project);
                self.saved = opened.song;
                match (&place, left_by) {
                    (Some(place), left_by) => {
                        if let Some(private) = &self.private {
                            private.point_to(Some(place));
                        }
                        if let Some(left_by) = left_by {
                            left_by.remove();
                        }
                    }
                    // An untitled song lives in the folder of the window that
                    // crashed, so that becomes ours.
                    (None, left_by) => {
                        if let Some(old) = std::mem::replace(&mut self.private, left_by) {
                            old.remove();
                        }
                    }
                }
                if let Some(place) = &place {
                    self.remember(Some(place));
                }
                self.place = place;
                self.original = original;
                self.earlier_of = earlier_of;
            }
            (None, place) => {
                self.start_untitled(&song, Some(opened.media));
                if let Some(private) = &self.private {
                    private.write(ORIGINAL, place.as_deref());
                }
                // The song is a copy now. Its project keeps the original edits.
                if let Some(left_by) = left_by.filter(|_| place.is_some())
                    && self.problem.is_none()
                {
                    left_by.remove();
                }
                if place.is_some() && place == self.remembered() {
                    // Explaining this at every start would be tiresome.
                    self.remember(None);
                }
                self.original = place;
            }
        }
        self.copy_name = self.earlier_of.as_deref().and_then(name_of_first);
        self.look_for_earlier();
        self.tell_problems(&opened.problems);
        Some(song)
    }

    fn discard(&mut self, found: Found) {
        let result = match (found.opened.project, &found.place) {
            (Some(mut project), Some(_)) => {
                project.discard_unsaved().and_then(|()| project.close())
            }
            _ => Ok(()),
        };
        if let Some(left_by) = found.left_by {
            left_by.remove();
        }
        if let Err(error) = result {
            self.tell("The changes could not be discarded", &error.to_string());
        }
    }

    /// Asks about the next unsaved edits. Once there are none left, returns the
    /// last song, if it can be opened.
    fn ask_about_found(&mut self) -> Option<Song> {
        if self.waiting.is_some() {
            return None;
        }
        if let Some(found) = self.found.pop_front() {
            self.ask_to_restore(found);
            return None;
        }
        self.open_last()
    }

    /// The last song that any window saved or opened.
    fn remembered(&self) -> Option<PathBuf> {
        let path = fs::read_to_string(self.last_song.as_ref()?).ok()?;
        (!path.is_empty()).then(|| path.into())
    }

    /// The user has made or opened something, so the starter loop does not come back.
    /// If this fails, it is simply there again the next time.
    fn end_first_time(&mut self) {
        self.is_starter = false;
        if std::mem::take(&mut self.first_time)
            && let Some(file) = &self.last_song
        {
            // Another window may have written it by now, and knows better.
            let _ = File::create_new(file);
        }
    }

    /// Makes this the song to open the next time, or none. If this fails, at worst
    /// an earlier song opens.
    fn remember(&self, place: Option<&Path>) {
        let Some(file) = &self.last_song else { return };
        if place == self.remembered().as_deref() {
            return;
        }
        let path = place.and_then(Path::to_str).unwrap_or_default();
        // A crash leaves the old path or the new one, and never half of one.
        let new = file.with_extension("txt.new");
        let _ = fs::write(&new, path).and_then(|()| fs::rename(&new, file));
    }

    fn ask_to_restore(&mut self, found: Found) {
        let name = found.place.as_ref().and_then(|place| place.file_stem());
        let (title, detail) = match name {
            Some(name) => (
                format!(
                    "Restore the unsaved changes to “{}”?",
                    name.to_string_lossy()
                ),
                "Echea closed before they were saved. If you discard them, they are gone \
                 for good.",
            ),
            None => (
                "Restore your unsaved song?".into(),
                "Echea closed before it was saved. If you discard it, it is gone for good.",
            ),
        };
        self.requests.push_back(Request::Ask {
            title,
            detail: detail.into(),
            buttons: match name {
                Some(_) => &["Restore", "Not Now", "Discard Changes"],
                None => &["Restore", "Not Now", "Discard Song"],
            },
        });
        self.waiting = Some(Waiting::Restore(Box::new(found)));
    }

    /// Lets the user read something. Only call this while nothing is being asked.
    pub fn confirm(&mut self, title: &str, detail: &str, buttons: &'static [&'static str]) {
        self.waiting = Some(Waiting::Confirm);
        self.requests.push_back(Request::Ask {
            title: title.into(),
            detail: detail.into(),
            buttons,
        });
    }

    /// The button that answered [`confirm`](Self::confirm), once.
    pub fn take_confirmed(&mut self) -> Option<usize> {
        self.confirmed.take()
    }

    pub fn tell(&mut self, title: &str, detail: &str) {
        self.waiting = Some(Waiting::Read);
        self.requests.push_back(Request::Ask {
            title: title.into(),
            detail: detail.into(),
            buttons: &["OK"],
        });
    }

    /// Closes the current project, without its unsaved edits.
    fn forget_current(&mut self) {
        if let Some(project) = self.project.take()
            && self.place.is_some()
        {
            // At worst, the edits are offered again.
            let _ = project.close();
        }
        if let Some(private) = &self.private {
            private.point_to(None);
            private.write(ORIGINAL, None);
            private.write(EARLIER_OF, None);
        }
        self.sounds = None;
        self.place = None;
        self.original = None;
        self.copy_name = None;
        self.earlier_of = None;
        self.earlier.clear();
        self.problem = None;
        self.notice = None;
    }

    /// Keeps a song that has not been saved anywhere in the private folder, with its sounds,
    /// which are here now.
    fn start_untitled(&mut self, song: &Song, sounds: Option<Media>) {
        self.sounds = sounds;
        if self.make_untitled(Song::default()) {
            if let (Some(project), Some(sounds)) = (&mut self.project, self.sounds.take()) {
                // If this fails, recording the edits tries again, and says why.
                let _ = project.take_sounds(song, &sounds);
            }
            self.record(&edits_between(&self.saved, song), song);
        }
    }

    /// Shows the loop as if it had just been saved, so there is nothing to lose until
    /// someone changes it.
    fn start_with_loop(&mut self) -> Song {
        self.forget_current();
        self.identity = Identity::new(SystemTime::now());
        self.is_starter = true;
        let song = starter::song();
        self.make_untitled(song.clone());
        song
    }

    /// Makes a project in the private folder for edits that follow this song. Returns
    /// whether it worked.
    fn make_untitled(&mut self, song: Song) -> bool {
        self.saved = song;
        let Some(folder) = &self.folder else {
            return false;
        };
        if self.private.is_none() {
            match Private::new(folder) {
                Ok(private) => self.private = Some(private),
                Err(error) => self.unprotected(&error),
            }
        }
        let Some(private) = &self.private else {
            return false;
        };
        private.set_starter(self.is_starter);
        match Project::create_private(&private.untitled(), &self.saved, &self.identity) {
            Ok(project) => {
                self.project = Some(project);
                self.problem = None;
                return true;
            }
            Err(OpenError::Io(error)) => self.unprotected(&error),
            Err(error) => self.unprotected(&io::Error::other(error)),
        }
        false
    }

    fn unprotected(&mut self, error: &io::Error) {
        self.problem = Some(format!(
            "Changes are not safe from a crash until you save: {error}."
        ));
    }
}

/// The name of the song that a second copy was made from, if this folder is one.
fn name_of_first(copy: &Path) -> Option<String> {
    let first = original_of(copy)?;
    Some(first.file_stem()?.to_string_lossy().into_owned())
}

/// Whether anything has this name.
fn is_there(place: &Path) -> bool {
    place.symlink_metadata().is_ok()
}

/// Puts a copy of the song and its sounds at `place`. A copy that is there already is only
/// replaced once the new one is whole.
fn keep_copy(place: &Path, song: &Song, sounds: Option<&Media>) -> Result<(), OpenError> {
    // Each window makes its own, so that two never write the same files.
    let beside = |ending: &str| {
        let mut name = place.as_os_str().to_owned();
        name.push(format!(".{ending}-{}", std::process::id()));
        PathBuf::from(name)
    };
    let (new, old) = (beside("new"), beside("old"));
    let _ = fs::remove_dir_all(&new);
    let _ = fs::remove_dir_all(&old);
    let identity = Identity::new(SystemTime::now());
    if let Err(error) = Project::create(&new, song, &identity, sounds) {
        let _ = fs::remove_dir_all(&new);
        return Err(error);
    }
    let had = is_there(place);
    if had {
        fs::rename(place, &old)?;
    }
    if let Err(error) = fs::rename(&new, place) {
        if had {
            let _ = fs::rename(&old, place);
        }
        return Err(error.into());
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

/// The name of the disk that a path is on, if that disk is not connected. The Mac puts
/// other disks under `/Volumes`.
pub fn unconnected_disk(place: &Path) -> Option<String> {
    let volumes = Path::new("/Volumes");
    let disk = place.strip_prefix(volumes).ok()?.components().next()?;
    let there = volumes.join(disk).is_dir();
    (!there).then(|| disk.as_os_str().to_string_lossy().into_owned())
}

/// Edits that turn one song into another. No step on the way breaks a limit, such
/// as the most tracks a song can have.
pub fn edits_between(from: &Song, to: &Song) -> Vec<Command> {
    if from == to {
        return Vec::new();
    }
    let mut song = from.clone();
    let mut edits = Vec::new();
    let mut edit = |song: &mut Song, command: Command| {
        let made = song.apply(command.clone());
        debug_assert!(made.is_ok(), "{command:?} was refused: {made:?}");
        edits.push(command);
    };
    // What was typed about sounds. Notes that go are taken away first, to make room.
    for (file, _) in from.sound_notes() {
        if to.sound_note(file).is_none() {
            let gone = Command::SetSoundNote(file.into(), Default::default());
            edit(&mut song, gone);
        }
    }
    for (file, note) in to.sound_notes() {
        if from.sound_note(file) != Some(note) {
            edit(&mut song, Command::SetSoundNote(file.into(), note.clone()));
        }
    }
    // A track with another instrument than before is taken out and put back. Other recordings
    // make it another instrument.
    let ids = |track: &Track| {
        let recorded = track.recorded().cloned();
        (track.instrument().0, track.kind().to_owned(), recorded)
    };
    let in_both = |id| match (from.track(id), to.track(id)) {
        (Some(from), Some(to)) => ids(from) == ids(to),
        _ => false,
    };
    let mut old: Vec<_> = from.tracks().map(|(id, _)| id).collect();
    old.retain(|id| !in_both(*id));
    let new: Vec<_> = to.tracks().filter(|(id, _)| !in_both(*id)).collect();
    // Emptied first, so that no clip is in the way of another and there is room for them.
    // The same goes for effects and pads, but those that stay where they are are left there.
    // And for sounds, because a song has room for only so many.
    for (id, track) in from.tracks().filter(|(id, _)| in_both(*id)) {
        if track.zone().is_some() && to.track(id).and_then(Track::zone) != track.zone() {
            edit(&mut song, Command::SetZone(track.instrument().0, None));
        }
        for (clip, _) in track.clips() {
            edit(&mut song, Command::RemoveClip(clip));
        }
        for (clip, _) in track.sound_clips() {
            edit(&mut song, Command::RemoveClip(clip));
        }
        let new = to.track(id);
        let row = new.into_iter().flat_map(Track::effects);
        remove_effects(&mut edit, &mut song, track.effects(), row);
        for (pad_id, pad) in track.pads() {
            // No edit can change what a pad's instrument is. One that changes note is added
            // again, so that no two pads ever want the same one.
            let ids = |pad: &Pad| (pad.instrument().0, pad.kind().to_owned(), pad.info().note);
            let new = new.into_iter().flat_map(Track::pads);
            match new.into_iter().find(|(i, _)| *i == pad_id) {
                Some((_, new)) if ids(new) == ids(pad) => {
                    if pad.zone().is_some() && new.zone() != pad.zone() {
                        edit(&mut song, Command::SetZone(pad.instrument().0, None));
                    }
                    remove_effects(&mut edit, &mut song, pad.effects(), new.effects());
                }
                _ => edit(&mut song, Command::RemovePad(pad_id)),
            }
        }
    }
    // A song always needs a track. If all of them go, an empty one holds the place
    // until the first new one is there.
    let mut empty = None;
    if old.len() == from.tracks().count() {
        for id in old.split_off(1) {
            edit(&mut song, Command::RemoveTrack(id));
        }
        let id = from.new_track_id().max(to.new_track_id());
        let synth = from.new_device_id().max(to.new_device_id());
        let track = Box::new(Track::new(from.new_track_info(), synth));
        edit(&mut song, Command::AddTrack(id, 0, track));
        empty = Some(id);
    }
    for id in old {
        edit(&mut song, Command::RemoveTrack(id));
    }
    for (id, track) in to.tracks().filter(|(id, _)| in_both(*id)) {
        if song.track(id).map(Track::info) != Some(track.info()) {
            edit(&mut song, Command::ChangeTrack(id, track.info().clone()));
        }
        for (clip_id, clip) in track.clips() {
            let clip = Box::new(clip.clone());
            edit(&mut song, Command::AddClip(id, clip_id, clip));
        }
        for (clip_id, clip) in track.sound_clips() {
            let clip = Box::new(clip.clone());
            edit(&mut song, Command::AddSoundClip(id, clip_id, clip));
        }
        add_effects(&mut edit, &mut song, Chain::Track(id), track.effects());
        // New pads come without what stops them, which may not be there yet.
        for (pad_id, pad) in track.pads() {
            if song.pad(pad_id).is_none() {
                let mut info = pad.info().clone();
                info.cut_by.clear();
                let mut new = Pad::new(info, pad.instrument().0)
                    .with_kind(pad.kind())
                    .with_sound(pad.instrument().1.clone())
                    .with_zone(pad.zone().cloned());
                for (effect, old) in pad.effects() {
                    new = new.with_effect(effect, old.clone());
                }
                edit(&mut song, Command::AddPad(id, pad_id, Box::new(new)));
            }
        }
        for (pad_id, pad) in track.pads() {
            if song.pad(pad_id).map(Pad::info) != Some(pad.info()) {
                edit(&mut song, Command::ChangePad(pad_id, pad.info().clone()));
            }
            add_effects(&mut edit, &mut song, Chain::Pad(pad_id), pad.effects());
            if let Some(zone) = pad.zone()
                && song.pad(pad_id).and_then(Pad::zone) != Some(zone)
            {
                let zone = Some(Box::new(zone.clone()));
                edit(&mut song, Command::SetZone(pad.instrument().0, zone));
            }
        }
        if let Some(zone) = track.zone()
            && song.track(id).and_then(Track::zone) != Some(zone)
        {
            let zone = Some(Box::new(zone.clone()));
            edit(&mut song, Command::SetZone(track.instrument().0, zone));
        }
        if song.track(id).map(Track::kit) != Some(track.kit()) {
            edit(&mut song, Command::SetKitDials(id, track.kit()));
        }
        // After everything else about the track. Start empty sends these through the locks,
        // which have to stop it before a lock can come off.
        if song.track(id).map(Track::is_locked) != Some(track.is_locked()) {
            edit(&mut song, Command::LockTrack(id, track.is_locked()));
        }
        let effects = track.effects().map(|(id, effect)| (id, effect.sound()));
        let pads = track.pads().flat_map(|(_, pad)| {
            let effects = pad.effects().map(|(id, effect)| (id, effect.sound()));
            iter::once(pad.instrument()).chain(effects)
        });
        for (device, sound) in iter::once(track.instrument()).chain(effects).chain(pads) {
            let old = song.sound(device).cloned().unwrap_or_default();
            // Cleared first, so that there is room for the others.
            for (id, _) in old
                .controls()
                .filter(|(id, _)| sound.control(*id).is_none())
            {
                edit(&mut song, Command::SetControl(device, id, None));
            }
            for (id, value) in sound.controls() {
                if old.control(id) != Some(value) {
                    edit(&mut song, Command::SetControl(device, id, Some(value)));
                }
            }
            if old.preset() != sound.preset() {
                edit(&mut song, Command::SetPreset(device, sound.preset()));
            }
        }
    }
    for (id, track) in new {
        let track = Box::new(track.clone());
        edit(&mut song, Command::AddTrack(id, usize::MAX, track));
        if let Some(empty) = empty.take() {
            edit(&mut song, Command::RemoveTrack(empty));
        }
    }
    for (place, (id, _)) in to.tracks().enumerate() {
        if song.tracks().nth(place).map(|(id, _)| id) != Some(id) {
            edit(&mut song, Command::MoveTrack(id, place));
        }
    }
    edit(&mut song, Command::SetTempo(to.tempo()));
    edit(&mut song, Command::SetSwing(to.swing()));
    edit(&mut song, Command::SetKey(to.key()));
    edit(&mut song, Command::SetMainVolume(to.main_volume_db()));
    edit(
        &mut song,
        Command::SetDetails(Box::new(to.details().clone())),
    );
    edit(&mut song, Command::SetLoop(to.loop_range()));
    if song.words() != to.words() {
        let words = Splice {
            at: 0,
            remove: song.words().len(),
            insert: to.words().to_vec(),
        };
        edit(&mut song, Command::SpliceWords(words));
    }
    debug_assert!(song == *to, "the edits led to another song");
    edits
}

/// Removes the effects of a row that do not stay in it. No edit can change what an effect is.
fn remove_effects<'a>(
    edit: &mut impl FnMut(&mut Song, Command),
    song: &mut Song,
    old: impl Iterator<Item = (DeviceId, &'a Effect)>,
    new: impl Iterator<Item = (DeviceId, &'a Effect)>,
) {
    let new: Vec<_> = new.collect();
    for (effect, old) in old {
        let stays = new
            .iter()
            .any(|(id, new)| *id == effect && new.kind() == old.kind());
        if !stays {
            edit(song, Command::RemoveEffect(effect));
        }
    }
}

/// Adds the missing effects to a row, and puts the others in their places.
fn add_effects<'a>(
    edit: &mut impl FnMut(&mut Song, Command),
    song: &mut Song,
    chain: Chain,
    wanted: impl Iterator<Item = (DeviceId, &'a Effect)>,
) {
    for (place, (effect, new)) in wanted.enumerate() {
        let row: Vec<_> = match chain {
            Chain::Track(id) => {
                let row = song.track(id).into_iter().flat_map(Track::effects);
                row.map(|(id, _)| id).collect()
            }
            Chain::Pad(id) => {
                let row = song.pad(id).into_iter().flat_map(Pad::effects);
                row.map(|(id, _)| id).collect()
            }
        };
        let Some(old) = row.iter().position(|id| *id == effect) else {
            let new = Box::new(new.clone());
            edit(song, Command::AddEffect(chain, effect, place, new));
            continue;
        };
        if old != place {
            edit(song, Command::MoveEffect(effect, place));
        }
        if song
            .effect(effect)
            .is_some_and(|old| old.is_on() != new.is_on())
        {
            edit(song, Command::SwitchEffect(effect, new.is_on()));
        }
    }
}

/// Forces journals to the disk on another thread, because that can be slow.
struct Disk(Arc<Shared>);

#[derive(Default)]
struct Shared {
    next: Mutex<Pending>,
    changed: Condvar,
}

#[derive(Default)]
struct Pending {
    /// Only the latest matters, so a slow disk cannot make them pile up.
    journal: Option<File>,
    finished: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.next.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self) {
        loop {
            let mut next = self
                .changed
                .wait_while(self.lock(), |next| next.journal.is_none() && !next.finished)
                .unwrap_or_else(PoisonError::into_inner);
            let Some(journal) = next.journal.take() else {
                return;
            };
            drop(next);
            // If this fails, only a power cut could lose the edits.
            let _ = journal.sync_data();
            drop(journal);
            thread::sleep(DISK_REST);
        }
    }
}

impl Disk {
    fn new() -> Self {
        let shared = Arc::<Shared>::default();
        let disk = Self(shared.clone());
        // If this fails, a crash of the program still loses nothing.
        let _ = thread::Builder::new()
            .name("fq-journal".into())
            .spawn(move || shared.run());
        disk
    }

    fn sync(&self, journal: File) {
        self.0.lock().journal = Some(journal);
        self.0.changed.notify_one();
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        self.0.lock().finished = true;
        self.0.changed.notify_one();
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

fn with_extension(path: PathBuf, extension: &str) -> PathBuf {
    if has_extension(&path, extension) {
        return path;
    }
    let mut path = path.into_os_string();
    path.push(".");
    path.push(extension);
    path.into()
}

fn is_from_before(song: &Path) -> bool {
    has_extension(song, OLD_EXTENSION)
}

/// Whether a file would be inside a project's folder.
fn is_in_project(file: &Path) -> bool {
    let folder = file.parent().unwrap_or(file);
    // A link can lead into one.
    let real = folder.canonicalize().unwrap_or_default();
    let mut folders = folder.ancestors().chain(real.ancestors());
    // A song from before the rename is still someone's song.
    folders.any(|folder| has_extension(folder, EXTENSION) || is_from_before(folder))
}

/// Whether two paths lead to the same place.
fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// One window's private folder. It exists while the window does, so finding one
/// that nobody has locked means that a window crashed.
#[derive(Debug)]
struct Private {
    folder: PathBuf,
    /// Locked for as long as this exists.
    lock: File,
}

/// Holds the path of the project that the window had open.
const POINTER: &str = "project.txt";
/// Holds the path of the damaged project that the song came from.
const ORIGINAL: &str = "original.txt";
/// Holds the path of the project that the untitled song is an earlier save of.
const EARLIER_OF: &str = "earlier-of.txt";
/// Is there if the untitled song began as the starter loop.
const STARTER: &str = "starter.txt";

impl Private {
    fn new(parent: &Path) -> io::Result<Self> {
        fs::create_dir_all(parent)?;
        let mut number = 1;
        loop {
            let folder = parent.join(number.to_string());
            match fs::create_dir(&folder) {
                Ok(()) => match Self::lock(folder) {
                    Ok(Some(private)) => return Ok(private),
                    // Another window took it for an old one, and tidied it up.
                    Ok(None) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                },
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            number += 1;
        }
    }

    /// `None` if a window is using it.
    fn lock(folder: PathBuf) -> io::Result<Option<Self>> {
        let path = folder.join("lock");
        let lock = File::create(&path)?;
        Ok(match lock.try_lock() {
            Err(fs::TryLockError::WouldBlock) => None,
            // Its last user removed it just before we locked it.
            _ if !path.exists() => None,
            _ => Some(Self { folder, lock }),
        })
    }

    /// Where a song is kept until the user saves it.
    fn untitled(&self) -> PathBuf {
        self.folder.join("Untitled").with_extension(EXTENSION)
    }

    /// Remembers which project is open, to look there after a crash. If this
    /// fails, opening the project still offers its unsaved edits.
    fn point_to(&self, place: Option<&Path>) {
        self.write(POINTER, place);
    }

    /// Remembers a path, or forgets it.
    fn write(&self, name: &str, path: Option<&Path>) {
        let file = self.folder.join(name);
        let _ = match path.and_then(Path::to_str) {
            Some(path) => fs::write(file, path),
            None => fs::remove_file(file),
        };
    }

    /// Remembers what the untitled song began as. It takes that to make sense of the
    /// journal if the song's own file is damaged.
    fn set_starter(&self, is_starter: bool) {
        self.write(STARTER, is_starter.then_some(Path::new("yes")));
    }

    fn began_as(&self) -> Song {
        if self.folder.join(STARTER).exists() {
            starter::song()
        } else {
            Song::default()
        }
    }

    fn read(&self, name: &str) -> Option<PathBuf> {
        let path = fs::read_to_string(self.folder.join(name)).ok()?;
        Some(path.into())
    }

    /// Moves a damaged song out of the way, so that the user hears about it
    /// only once. Returns where it is now, which is where it was if it could not
    /// be moved.
    fn set_aside(self) -> PathBuf {
        let from = self.untitled();
        let unsaved = self.folder.parent().unwrap_or(&self.folder);
        let damaged = unsaved.with_file_name("Damaged");
        drop(self.lock);
        let mut places = (1..1000).map(|number| damaged.join(format!("{number}.{EXTENSION}")));
        if fs::create_dir_all(&damaged).is_ok()
            && let Some(to) = places.find(|place| !place.exists())
            && fs::rename(&from, &to).is_ok()
        {
            let _ = fs::remove_dir_all(&self.folder);
            return to;
        }
        from
    }

    fn remove(self) {
        // At worst, an empty folder is left and removed the next time.
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Finds the unsaved edits of windows that crashed, and tidies up after those
/// that had none. Also returns where the songs are that cannot be restored.
fn left_behind(parent: &Path) -> (VecDeque<Found>, Vec<String>) {
    let mut found = VecDeque::new();
    let mut useless = Vec::new();
    let Ok(entries) = fs::read_dir(parent) else {
        return (found, useless);
    };
    let mut folders: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    folders.sort();
    for folder in folders.into_iter().filter(|folder| folder.is_dir()) {
        // Unsaved work from before the rename is not for this app to open or tidy.
        if folder
            .join("Untitled")
            .with_extension(OLD_EXTENSION)
            .exists()
        {
            continue;
        }
        let Ok(Some(private)) = Private::lock(folder) else {
            continue;
        };
        let place = private.read(POINTER);
        if place.as_deref().is_some_and(is_from_before) {
            continue;
        }
        let result = match &place {
            Some(place) => Project::open(place),
            None => Project::open_made_with(&private.untitled(), &private.began_as()),
        };
        // See `Files::is_saved`.
        let worth_keeping = |song: &Song| place.is_some() || *song != Song::default();
        match result {
            Ok(opened) if opened.unsaved.as_ref().is_some_and(worth_keeping) => {
                found.push_back(Found {
                    place,
                    opened,
                    original: private.read(ORIGINAL),
                    earlier_of: private.read(EARLIER_OF),
                    left_by: Some(private),
                })
            }
            // Its drive may be back another time.
            Err(OpenError::Io(_)) if place.is_some() => {}
            Err(OpenError::NotAProject)
                if place
                    .as_ref()
                    .and_then(|p| p.parent())
                    .is_some_and(|p| !p.exists()) => {}
            // Whatever is wrong with it will be said when it is opened.
            _ if place.is_some() => private.remove(),
            Ok(opened) if !opened.problems.is_empty() => {
                drop(opened);
                useless.push(private.set_aside().display().to_string());
            }
            // There were no edits.
            Ok(_) | Err(OpenError::NotAProject) => private.remove(),
            // It may still be of use to a newer version, or another time.
            Err(OpenError::Newer | OpenError::Io(_) | OpenError::InUse) => {}
        }
    }
    (found, useless)
}

#[cfg(test)]
mod tests {
    use fq_model::KitDials;

    use super::*;
    use fq_model::{
        Clip, ClipId, ClipTimes, ControlId, Key, LoopRange, MoveKind, Note, NoteId, NoteMoveKind,
        NoteMoves, PadId, PadInfo, PresetId, Scale, Sound, SoundClip, SoundFile, SoundTimes, Swing,
        Timing, TrackId, TrackInfo, Zone,
    };
    use fq_time::{TICKS_PER_SIXTEENTH as STEP, Tempo, bar_start, grid::GridSize};

    fn two_bars() -> Clip {
        Clip::new(ClipTimes::new(0, bar_start(2)))
    }

    fn zone(file: &str, frames: u64) -> Zone {
        Zone::whole(SoundFile {
            file: file.into(),
            name: "Kick.wav".into(),
            sample_rate: 48_000,
            frames,
        })
    }

    /// Some pads for a rack, with few notes so that two songs often have one in common.
    fn random_pads(song: &mut Song, track: TrackId, below: &mut impl FnMut(u64) -> u64) {
        for _ in 0..below(5) {
            let id = song.new_pad_id();
            let info = PadInfo {
                note: 36 + below(5) as u8,
                name: "Pad".into(),
                color: 0,
                volume_db: -(below(3) as f32),
                pan: 0.0,
                muted: below(2) == 0,
                cut_by: Default::default(),
            };
            let kinds = [Track::SYNTH, "freequency.unknown"];
            let pad = Pad::new(info, song.new_device_id()).with_kind(kinds[below(2) as usize]);
            // The note may be taken.
            if song
                .apply(Command::AddPad(track, id, Box::new(pad)))
                .is_err()
            {
                continue;
            }
            let ids: Vec<_> = (song.track(track).into_iter())
                .flat_map(Track::pads)
                .map(|(id, _)| id)
                .collect();
            let other = ids[below(ids.len() as u64) as usize];
            if other != id && below(2) == 0 {
                let mut info = song.pad(id).unwrap().info().clone();
                info.cut_by = [other].into();
                song.apply(Command::ChangePad(id, info)).unwrap();
            }
            for _ in 0..below(3) {
                let effect = Box::new(Effect::new("freequency.echo").with_on(below(2) == 0));
                let device = song.new_device_id();
                let add = Command::AddEffect(Chain::Pad(id), device, 0, effect);
                song.apply(add).unwrap();
                let set = Command::SetControl(device, ControlId(1), Some(below(3) as f32));
                song.apply(set).unwrap();
            }
            let device = song.pad(id).unwrap().instrument().0;
            let set = Command::SetControl(device, ControlId(1), Some(below(3) as f32));
            song.apply(set).unwrap();
            if below(2) == 0 {
                let mut zone = zone(&format!("{:016x}.wav", below(5)), 20_000_000);
                zone.start = below(2);
                // Three files are too much for one song.
                let _ = song.apply(Command::SetZone(device, Some(Box::new(zone))));
            }
        }
    }

    /// Some clips of sound, often at the same places and with the same files as in another song.
    fn random_sounds(song: &mut Song, track: TrackId, below: &mut impl FnMut(u64) -> u64) {
        for _ in 0..below(4) {
            let sound = zone(&format!("{:016x}.wav", below(5)), 20_000_000).sound;
            let mut times = SoundTimes::whole(below(4) as i64 * bar_start(1), &sound);
            times.from = below(2);
            times.length = 1_000 + below(2);
            let add = Box::new(SoundClip { sound, times });
            // The place may be taken, or the song full.
            let _ = song.apply(Command::AddSoundClip(track, song.new_clip_id(), add));
        }
    }

    /// A song with up to this many tracks. Ids start at a random place, so two
    /// songs can have some, all or none in common.
    fn random_song(below: &mut impl FnMut(u64) -> u64, tracks: u64, first_id: u64) -> Song {
        let mut song = Song::default();
        song.start_ids_at(
            TrackId::new(first_id),
            ClipId::new(first_id + below(2)),
            NoteId::new(below(20)),
            DeviceId::new(first_id + below(2)),
        );
        song.start_pad_ids_at(PadId::new(first_id + below(3)));
        for _ in 0..tracks {
            let (id, clip) = (song.new_track_id(), song.new_clip_id());
            let info = TrackInfo {
                volume_db: below(60) as f32 - 59.0,
                pan: below(9) as f32 / 4.0 - 1.0,
                muted: below(2) == 0,
                ..song.new_track_info()
            };
            let place = below(17) as usize;
            let full = song.tracks().count() == Song::MOST_TRACKS;
            if full || below(8) == 0 {
                let (id, _) = song.tracks().next().unwrap();
                // The song may refuse, if it is the only one.
                let _ = song.apply(Command::RemoveTrack(id));
            }
            let synth = song.new_device_id();
            let kinds = [
                Track::SYNTH,
                "freequency.drum-kit",
                "freequency.unknown",
                Track::RACK,
                Track::SOUND,
            ];
            let kind = kinds[below(5) as usize];
            let track = Track::new(info, synth).with_kind(kind);
            // Some have no clip, and some have several.
            let track = match below(4) {
                _ if kind == Track::SOUND => track,
                0 => track,
                _ => track.with_clip(clip, two_bars()),
            };
            song.apply(Command::AddTrack(id, place, Box::new(track)))
                .unwrap();
            for _ in 0..below(3) {
                let effect = Box::new(Effect::new("freequency.echo"));
                let add = Command::AddEffect(Chain::Track(id), song.new_device_id(), 0, effect);
                song.apply(add).unwrap();
            }
            if kind == Track::SOUND {
                random_sounds(&mut song, id, below);
                continue;
            }
            for _ in 0..below(4) {
                let (id, value) = (ControlId(below(4) as u32), below(2) as f32);
                song.apply(Command::SetControl(synth, id, Some(value)))
                    .unwrap();
            }
            let preset = [None, Some(PresetId(1)), Some(PresetId(2))][below(3) as usize];
            song.apply(Command::SetPreset(synth, preset)).unwrap();
            if below(2) == 0 {
                let mut zone = zone(&format!("{:016x}.wav", below(5)), 20_000_000);
                zone.start = below(2);
                // Three files are too much for one song.
                let _ = song.apply(Command::SetZone(synth, Some(Box::new(zone))));
            }
            if kind == Track::RACK {
                random_pads(&mut song, id, below);
            }
            for _ in 0..below(4) {
                let start = below(8) as i64 * bar_start(1) + below(2) as i64;
                let times = ClipTimes::new(start, STEP + below(3) as i64 * bar_start(1));
                let note = Note {
                    pitch: 60,
                    start: below(2) as i64,
                    length: 1 + below(3) as i64,
                    velocity: 100,
                };
                let note_id = song.new_note_id();
                let points = (0..below(3)).map(|i| (i as i64, below(9) as i16)).collect();
                let moves = NoteMoves::default().with(NoteMoveKind::Pitch, points);
                let new = Clip::new(times).with_notes([(note_id, note)]);
                let new = new.with_note_moves(note_id, moves);
                let kind = MoveKind::ALL[below(5) as usize];
                let new = new.with_moves(kind, [(below(3) as i64, below(2) as i16)]);
                let timing = (below(2) == 0).then(|| Timing {
                    grid: GridSize::ALL[below(GridSize::ALL.len() as u64) as usize],
                    strength: 1 + below(100) as u8,
                });
                let new = new.with_timing(timing);
                // It may be in the way of another.
                let _ = song.apply(Command::AddClip(id, song.new_clip_id(), Box::new(new)));
            }
            for _ in 0..below(6) {
                let note = Note {
                    pitch: 60 + below(3) as u8,
                    start: below(6) as i64,
                    length: 1 + below(3) as i64,
                    velocity: 100,
                };
                // It may be in the way of another.
                let _ = song.apply(Command::AddNote(clip, song.new_note_id(), note));
            }
        }
        let tempo = Tempo::new(100.0 + below(3) as f64).unwrap();
        song.apply(Command::SetTempo(tempo)).unwrap();
        let volume = Command::SetMainVolume(below(3) as f32 - 1.0);
        song.apply(volume).unwrap();
        let grid = [GridSize::Eighth, GridSize::Sixteenth][below(2) as usize];
        let late = below(3) as i64 * 3_226;
        song.apply(Command::SetSwing(Swing { grid, late })).unwrap();
        let key = (below(3) > 0).then(|| Key::new(below(2) as u8, Scale::Major));
        song.apply(Command::SetKey(key)).unwrap();
        let range = LoopRange {
            start: below(2) as i64 * bar_start(1),
            length: bar_start(1 + below(2) as i64),
            on: below(2) == 0,
        };
        song.apply(Command::SetLoop(range)).unwrap();
        song
    }

    fn check(from: &Song, to: &Song) {
        let mut song = from.clone();
        for command in edits_between(from, to) {
            song.apply(command.clone())
                .unwrap_or_else(|error| panic!("{command:?}: {error}"));
        }
        assert_eq!(song, *to);
    }

    #[test]
    fn edits_lead_from_any_song_to_any_other() {
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        let (mut shared, mut apart, mut sounds) = (0, 0, 0);
        for i in 0..1000 {
            let mut song = || {
                let (tracks, first_id) = (below(20), below(4) * 6);
                random_song(&mut below, tracks, first_id)
            };
            let (mut from, mut to) = (song(), song());
            // Typed about files that the other song may also have a note of, or not.
            for (song, n) in [(&mut from, i % 5), (&mut to, i % 7)] {
                let note = fq_model::SoundNote {
                    source: format!("{}", n % 2),
                    licence: String::new(),
                };
                let file = format!("{:016x}.wav", n % 3);
                song.apply(Command::SetSoundNote(file, note)).unwrap();
            }
            let common = from.tracks().any(|(id, _)| to.track(id).is_some());
            *(if common { &mut shared } else { &mut apart }) += 1;
            sounds += from
                .tracks()
                .filter_map(|(id, track)| Some((track, to.track(id)?)))
                .filter(|(from, to)| from.is_sound() && to.is_sound() && from != to)
                .count();
            check(&from, &to);
        }
        assert!(shared > 100 && apart > 100, "{shared} and {apart}");
        assert!(sounds > 100, "{sounds}");
    }

    /// What the crash-recovery record is made of, when it cannot go by the edits as they were.
    #[test]
    fn edits_lead_between_songs_that_differ_in_locks() {
        let plain = Song::default();
        let (track, _) = plain.tracks().next().unwrap();
        let (clip, _) = plain.track(track).unwrap().clips().next().unwrap();
        let mut locked = plain.clone();
        locked.apply(Command::LockTrack(track, true)).unwrap();
        check(&plain, &locked);
        check(&locked, &plain);
        let mut both = locked.clone();
        both.apply(Command::LockClip(clip, true)).unwrap();
        check(&locked, &both);
        check(&both, &locked);
        // A locked track that only one of the songs has.
        let mut more = both.clone();
        let added = more.new_track_id();
        let new = Track::new(more.new_track_info(), more.new_device_id());
        more.apply(Command::AddTrack(added, 1, Box::new(new)))
            .unwrap();
        more.apply(Command::LockTrack(added, true)).unwrap();
        check(&plain, &more);
        check(&more, &plain);
    }

    #[test]
    fn edits_lead_between_songs_that_differ_in_kit_dials() {
        let mut plain = Song::default();
        let rack = plain.new_track_id();
        let new = Track::new(plain.new_track_info(), plain.new_device_id()).with_kind(Track::RACK);
        plain
            .apply(Command::AddTrack(rack, 1, Box::new(new)))
            .unwrap();
        let mut turned = plain.clone();
        let dials = KitDials {
            pitch: -3.0,
            length: 0.5,
            punch: 0.25,
        };
        turned.apply(Command::SetKitDials(rack, dials)).unwrap();
        check(&plain, &turned);
        check(&turned, &plain);
        // A turned track that only one of the songs has.
        check(&Song::default(), &turned);
        check(&turned, &Song::default());
    }

    #[test]
    fn edits_lead_between_songs_that_differ_only_in_an_instrument() {
        assert_eq!(Track::SYNTH, fq_devices::synth::ID);
        let with = |kind| {
            let info = Song::default().new_track_info();
            let (id, clip) = (TrackId::new(0), ClipId::new(0));
            let track = Track::new(info, DeviceId::new(0)).with_kind(kind);
            let note = Note {
                pitch: 36,
                start: 0,
                length: 1,
                velocity: 100,
            };
            let notes = two_bars().with_notes([(NoteId::new(0), note)]);
            let mut song = Song::with_track(id, track.with_clip(clip, notes)).unwrap();
            let control = Command::SetControl(DeviceId::new(0), ControlId(10), Some(-3.0));
            song.apply(control).unwrap();
            song
        };
        let (synth, kit) = (with(Track::SYNTH), with(fq_devices::drum_kit::ID));
        assert_ne!(synth, kit);
        check(&synth, &kit);
        check(&kit, &synth);
    }

    #[test]
    fn edits_lead_between_songs_whose_pads_have_other_sounds() {
        let (mut plain, mut pads) = (Song::default(), Vec::new());
        let track = plain.new_track_id();
        let rack = Track::new(plain.new_track_info(), plain.new_device_id());
        let rack = Box::new(rack.with_kind(Track::RACK));
        plain.apply(Command::AddTrack(track, 1, rack)).unwrap();
        for _ in 0..2 {
            let (id, device) = (plain.new_pad_id(), plain.new_device_id());
            let pad = crate::rack::drum_pad(&plain, 0, 36 + id.number() as u8, 0, 0);
            plain
                .apply(Command::AddPad(track, id, Box::new(pad)))
                .unwrap();
            pads.push(device);
        }
        // Two of these files are nearly all that fits in a song.
        let with = |files: [Option<&str>; 2]| {
            let mut song = plain.clone();
            for (device, file) in pads.iter().zip(files) {
                let zone = file.map(|file| Box::new(zone(file, Song::MOST_SOUND / 2)));
                song.apply(Command::SetZone(*device, zone)).unwrap();
            }
            song
        };
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|name| format!("{:0>16}.wav", name));
        let [a, b, c, d] = [&a, &b, &c, &d].map(|name| Some(name.as_str()));
        let songs = [[a, b], [b, a], [c, d], [a, a], [None, c], [None, None]].map(with);
        for from in &songs {
            for to in &songs {
                let mut song = from.clone();
                for edit in edits_between(from, to) {
                    song.apply(edit).unwrap();
                }
                assert!(song == *to);
            }
        }
    }

    #[test]
    fn edits_lead_between_any_rows_of_effects() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        // Two tracks that are in every song. Their effects share 20 numbers, so the same one
        // can be elsewhere, or be something else.
        let mut song = || {
            let mut song = Song::default();
            let track = Track::new(song.new_track_info(), DeviceId::new(1));
            let second = TrackId::new(1);
            song.apply(Command::AddTrack(second, 1, Box::new(track)))
                .unwrap();
            for track in [TrackId::new(0), second] {
                let full = below(2) == 0;
                for _ in 0..if full { 40 } else { below(9) } {
                    let id = DeviceId::new(2 + below(20));
                    let kind = ["freequency.echo", "freequency.unknown"][below(4) as usize / 3];
                    let effect = Effect::new(kind).with_on(below(2) == 0);
                    let add = Command::AddEffect(Chain::Track(track), id, 0, Box::new(effect));
                    // The number may be taken, or the row full.
                    if song.apply(add).is_ok() {
                        let value = Some(below(3) as f32);
                        let control = ControlId(below(3) as u32);
                        song.apply(Command::SetControl(id, control, value)).unwrap();
                        let preset = (below(2) == 0).then_some(PresetId(1));
                        song.apply(Command::SetPreset(id, preset)).unwrap();
                    }
                }
            }
            song
        };
        let mut full = 0;
        for _ in 0..2_000 {
            let (from, to) = (song(), song());
            let count = |song: &Song| song.tracks().next().unwrap().1.effects().count();
            let most = Track::MOST_EFFECTS;
            full += usize::from(count(&from) == most && count(&to) == most);
            check(&from, &to);
        }
        assert!(full > 100, "{full}");
    }

    #[test]
    fn edits_lead_between_two_songs_full_of_clips() {
        // In the same track, and with ids that are in both songs but in another order.
        let full = |backwards: bool| {
            let mut song = Song::default();
            song.apply(Command::RemoveClip(ClipId::new(0))).unwrap();
            for i in 0..Song::MOST_CLIPS as u64 {
                let last = Song::MOST_CLIPS as u64 - 1;
                let place = if backwards { last - i } else { i };
                let times = ClipTimes::new(place as i64 * STEP, STEP);
                let notes = (0..16).map(|pitch| {
                    let note = Note {
                        pitch,
                        start: 0,
                        length: 1,
                        velocity: 1,
                    };
                    (NoteId::new(i * 16 + u64::from(pitch)), note)
                });
                let clip = Clip::new(times).with_notes(notes);
                let add = Command::AddClip(TrackId::new(0), ClipId::new(i), Box::new(clip));
                song.apply(add).unwrap();
            }
            assert_eq!(song.notes().count(), Song::MOST_NOTES);
            song
        };
        check(&full(false), &full(true));
        check(&full(true), &Song::default());
    }

    #[test]
    fn edits_lead_between_two_full_sounds() {
        let full = |from: u32| {
            let mut song = Song::default();
            for id in from..from + Sound::MOST_CONTROLS as u32 {
                let set = Command::SetControl(DeviceId::new(0), ControlId(id), Some(1.0));
                song.apply(set).unwrap();
            }
            song
        };
        check(&full(0), &full(500));
        check(&full(5_000), &full(0));
        check(&full(0), &Song::default());
    }

    #[test]
    fn edits_lead_between_two_full_songs_with_nothing_in_common() {
        let full = |first_id: u64| {
            let mut song = Song::default();
            song.start_ids_at(
                TrackId::new(first_id),
                ClipId::new(first_id),
                NoteId::new(first_id * 1000),
                DeviceId::new(first_id),
            );
            for _ in 0..Song::MOST_TRACKS {
                let (id, clip) = (song.new_track_id(), song.new_clip_id());
                if song.tracks().count() == Song::MOST_TRACKS {
                    song.apply(Command::RemoveTrack(TrackId::new(0))).unwrap();
                }
                let synth = song.new_device_id();
                let track = Track::new(song.new_track_info(), synth);
                let track = Box::new(track.with_clip(clip, two_bars()));
                song.apply(Command::AddTrack(id, usize::MAX, track))
                    .unwrap();
                for i in 0..(Song::MOST_NOTES / Song::MOST_TRACKS) as i64 {
                    let note = Note {
                        pitch: 60,
                        start: i,
                        length: 1,
                        velocity: 100,
                    };
                    let add = Command::AddNote(clip, song.new_note_id(), note);
                    song.apply(add).unwrap();
                }
            }
            song
        };
        let (from, to) = (full(1), full(100));
        assert_eq!(from.tracks().count(), Song::MOST_TRACKS);
        assert_eq!(to.notes().count(), Song::MOST_NOTES);
        assert!(from.tracks().all(|(id, _)| to.track(id).is_none()));
        check(&from, &to);
        check(&to, &from);
    }

    /// A new folder that is deleted at the end of the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("fq-app-sounds-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            fs::create_dir_all(&folder).unwrap();
            // So that this is not the first time that anyone opens the app.
            fs::write(folder.join(LAST_SONG), "").unwrap();
            Self(folder)
        }

        fn project(&self, name: &str) -> PathBuf {
            self.0.join(name).with_extension(EXTENSION)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Adds a sound to the song's folder and gives it to the first instrument, as the app does.
    /// Returns its name.
    fn use_sound(files: &mut Files, song: &mut Song, sound: &[u8]) -> String {
        let file = files.media().unwrap().add(sound, "wav").unwrap();
        set_sound(files, song, &file);
        file
    }

    fn set_sound(files: &mut Files, song: &mut Song, file: &str) {
        let device = song.tracks().next().unwrap().1.instrument().0;
        let edit = Command::SetZone(device, Some(Box::new(zone(file, 1_000))));
        song.apply(edit.clone()).unwrap();
        files.record(&[edit], song);
    }

    fn save_as(files: &mut Files, song: &Song, place: &Path) {
        files.save_as();
        files.reply(Reply::Path(Some(place.to_owned())), song);
        assert!(!files.is_asking(), "{:?}", files.requests);
    }

    fn read(project: &Path, file: &str) -> io::Result<Vec<u8>> {
        fs::read(project.join("media").join(file))
    }

    #[test]
    fn saving_takes_the_sounds_along_and_undo_gets_others_back() {
        let folder = Folder::new("save");
        let (mut files, mut song) = Files::new(Some(&folder.0));
        let kick = use_sound(&mut files, &mut song, b"kick");
        let snare = use_sound(&mut files, &mut song, b"snare");
        let (one, two) = (folder.project("One"), folder.project("Two"));
        save_as(&mut files, &song, &one);
        assert_eq!(read(&one, &snare).unwrap(), b"snare");
        assert!(read(&one, &kick).is_err(), "the song does not use it");
        save_as(&mut files, &song, &two);
        // As undo does.
        set_sound(&mut files, &mut song, &kick);
        assert_eq!(read(&two, &kick).unwrap(), b"kick");
        assert_eq!(files.message(), None);
        // Saving in the same place needs no copies.
        files.save(&song);
        assert_eq!(Project::open(&one).unwrap().song.sound_files().count(), 1);
        assert_eq!(files.saved, song);
    }

    #[test]
    fn a_song_whose_folder_goes_keeps_its_sounds() {
        let folder = Folder::new("gone");
        let (mut files, mut song) = Files::new(Some(&folder.0));
        let kick = use_sound(&mut files, &mut song, b"kick");
        let (one, two) = (folder.project("One"), folder.project("Two"));
        save_as(&mut files, &song, &one);
        // Even if the first copy goes too.
        fs::remove_dir_all(files.private.as_ref().unwrap().untitled()).unwrap();
        fs::remove_dir_all(&one).unwrap();
        let tempo = Command::SetTempo(Tempo::new(90.0).unwrap());
        song.apply(tempo.clone()).unwrap();
        files.record(&[tempo], &song);
        assert!(files.message().unwrap().contains("moved or deleted"));
        assert_eq!(files.media().unwrap().read(&kick).unwrap(), b"kick");
        save_as(&mut files, &song, &two);
        assert_eq!(read(&two, &kick).unwrap(), b"kick");

        // The private folder can go as well.
        files.new_song(&song);
        let mut song = Song::default();
        let snare = use_sound(&mut files, &mut song, b"snare");
        fs::remove_dir_all(files.private.as_ref().unwrap().untitled()).unwrap();
        let tempo = Command::SetTempo(Tempo::new(91.0).unwrap());
        song.apply(tempo.clone()).unwrap();
        files.record(&[tempo], &song);
        assert_eq!(files.media().unwrap().read(&snare).unwrap(), b"snare");
        assert_eq!(files.message(), None);
    }

    #[test]
    fn an_unsaved_song_comes_back_with_its_sounds_after_a_crash() {
        let folder = Folder::new("crash");
        let (mut files, mut song) = Files::new(Some(&folder.0));
        let kick = use_sound(&mut files, &mut song, b"kick");
        drop(files);
        let (mut files, new) = Files::new(Some(&folder.0));
        let found = files.reply(Reply::Button(0), &new);
        assert_eq!(found, Some(song));
        assert_eq!(files.media().unwrap().read(&kick).unwrap(), b"kick");
    }

    #[test]
    fn a_damaged_song_opens_as_a_copy_with_its_sounds() {
        // Without a private folder, the sounds stay where they are until the song is saved.
        for private in [true, false] {
            let folder = Folder::new(if private { "copy" } else { "copy-without" });
            let (mut files, mut song) = Files::new(Some(&folder.0));
            let kick = use_sound(&mut files, &mut song, b"kick");
            let (one, two) = (folder.project("One"), folder.project("Two"));
            save_as(&mut files, &song, &one);
            drop(files);
            let file = one.join("project.json");
            let text = fs::read_to_string(&file).unwrap();
            fs::write(
                &file,
                text.replacen("\"tempo\": 120.0", "\"tempo\": 0.0", 1),
            )
            .unwrap();

            fs::write(folder.0.join(LAST_SONG), "").unwrap();
            let (mut files, new) = Files::new(private.then_some(&*folder.0));
            files.open(&new);
            let opened = files.reply(Reply::Path(Some(one.clone())), &new).unwrap();
            assert_eq!(opened, song);
            assert!(files.is_asking(), "the user reads what was wrong");
            files.reply(Reply::Button(0), &opened);
            assert_eq!(files.media().unwrap().read(&kick).unwrap(), b"kick");
            files.requests.clear();
            save_as(&mut files, &opened, &two);
            assert_eq!(read(&two, &kick).unwrap(), b"kick");
        }
    }
}
