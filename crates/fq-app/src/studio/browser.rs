//! What the Files tab of the panel does: the user's folders, and using a file from them.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fq_compiler::{FileLoop, FilePlay, FileStart};
use fq_devices::sampler;
use fq_engine::{player::Place, sample::SoundData};
use fq_media::Info;
use fq_model::{Track, TrackId};
use fq_time::Tempo;
use fq_ui::{
    scroll::ScrollArea,
    tree::{Action, Key, Modifiers, Services},
};

use super::*;
use crate::{
    drop::{self, Files as Dropped, Over},
    file_browser::{Asked, Choice, FileList, Shows},
    file_index::{File, MOST_FILES, name_of},
    file_key::{self, Of},
    file_preview::{About, Preview},
    file_scan::{Library, Snapshot, View, Wake as WakeWindow},
    file_strip::{self, Heard, MenuFor, Playing},
    folders_file,
    instruments::{FILES_TAB, thousands},
    loop_name::find_loop,
    track_list::short_name,
};

const READING: &str = "Reading…";

/// A file that is being dragged from the list.
struct Drag {
    file: Arc<File>,
    /// Where it is, if that is over somewhere that takes it.
    point: Option<[f32; 2]>,
}

/// The song was playing when a file was asked for.
struct AskedAt {
    /// Where it was, if it had started.
    place: Option<Place>,
}

/// What the studio knows about the Files tab.
pub(super) struct Browser {
    library: Library,
    /// The user's folders, in the order that they were added.
    folders: Vec<PathBuf>,
    /// The folders that are open.
    open: BTreeSet<PathBuf>,
    /// Files that could not be read.
    failed: BTreeSet<PathBuf>,
    /// The words that were last asked about.
    typed: String,
    drag: Option<Drag>,
    /// The file that is heard, or that was last.
    preview: Preview,
    /// Files start on the beat, and loops follow the song's tempo.
    pub(super) in_time: bool,
    /// Files go through the chosen track.
    pub(super) on_track: bool,
    /// Loops are moved to the song's key.
    pub(super) fit_key: bool,
    /// The keys that someone chose for files that do not say.
    pub(super) keys: file_key::Chosen,
    /// When the file was asked for, if the song was playing.
    asked: Option<AskedAt>,
    /// The menu gets the keyboard once it has been laid out.
    to_menu: bool,
    /// What the menu is about.
    menu_about: Option<MenuAbout>,
    /// The search box gets it once it has been laid out.
    to_search: bool,
}

/// What the menu of the list was opened on.
enum MenuAbout {
    Folder(PathBuf),
    File(Arc<File>),
}

/// What can be done with a file, in the order of the menu.
const FILE_ITEMS: [&str; 2] = ["Put in the song", "Play it with notes"];

/// What can be done with a folder, in the order of [`Choice`].
const FOLDER_ITEMS: [&str; 2] = ["Look again", "Remove from the list"];

impl Browser {
    pub(super) fn new(folder: Option<&Path>) -> Self {
        let library = Library::new();
        let preview = Preview::new(library.wake_slot());
        Self {
            library,
            preview,
            folders: folders_file::load(folder),
            open: BTreeSet::new(),
            failed: BTreeSet::new(),
            typed: String::new(),
            drag: None,
            in_time: true,
            on_track: false,
            fit_key: false,
            keys: file_key::Chosen::load(folder),
            asked: None,
            to_menu: false,
            menu_about: None,
            to_search: false,
        }
    }
}

impl<O: Output> Studio<O> {
    /// Looks through the remembered folders. Call this once, at the start.
    pub(super) fn start_browser(&mut self) {
        for folder in &self.browser.folders {
            self.browser.library.look(folder.clone());
        }
        self.show_files(Vec::new(), true);
        self.ask_files();
    }

    /// Calls `wake` when there is news about the second copies.
    pub fn set_copy_waker(&mut self, wake: WakeWindow) {
        self.files.second.set_waker(wake);
    }

    /// Calls `wake` when there is news about the files. [`update`](Self::update) takes it in.
    pub fn set_waker(&mut self, wake: WakeWindow) {
        self.browser.library.set_wake(wake);
    }

    /// Asks for the rows that the list should have now.
    fn ask_files(&mut self) {
        // No threads are started for someone who never adds a folder.
        if self.browser.folders.is_empty() && !self.browser.library.has_started() {
            self.show_files(Vec::new(), false);
            let searches = !self.browser.typed.trim().is_empty();
            self.instruments
                .count_files(&mut self.tree, searches.then_some(0));
            self.show_rail();
            return;
        }
        self.browser.library.show(View {
            typed: self.browser.typed.clone(),
            open: self.browser.open.clone(),
            folders: self.browser.folders.clone(),
        });
    }

    /// The words in the search box may have changed.
    pub(super) fn search_files(&mut self) {
        let typed = self.instruments.typed(&self.tree);
        if typed == self.browser.typed {
            return;
        }
        self.browser.typed = typed;
        self.forget_preview();
        // Never rows for other words than those in the box.
        let searches = !self.browser.typed.trim().is_empty();
        self.show_files(Vec::new(), searches);
        self.instruments.count_files(&mut self.tree, None);
        self.ask_files();
        self.show_rail();
    }

    fn show_files(&mut self, rows: Vec<crate::file_scan::Row>, waiting: bool) {
        let list = self.file_list();
        let shows = list.shows();
        let lost = shows.lost.clone();
        self.set_shows(Shows {
            rows,
            typed: self.browser.typed.clone(),
            waiting,
            has_folders: !self.browser.folders.is_empty(),
            lost,
            failed: self.browser.failed.clone(),
        });
    }

    /// Shows other rows, without moving those that are in view.
    fn set_shows(&mut self, shows: Shows) {
        let moved = self.file_list().show(shows);
        if moved != 0.0 {
            let id = self.instruments.files_scroll();
            let area = self.tree.get_mut::<ScrollArea>(id);
            let area = area.expect("this widget scrolls");
            area.set_scroll(area.scroll() + moved);
        }
    }

    fn file_list(&mut self) -> &mut FileList {
        let id = self.instruments.files();
        let list = self.tree.get_mut::<FileList>(id);
        list.expect("this widget is the files")
    }

    /// Takes in what was found. Returns whether anything changed.
    pub(super) fn follow_library(&mut self) -> bool {
        let Some(snapshot) = self.browser.library.poll() else {
            return false;
        };
        let Snapshot {
            typed,
            rows,
            looking,
            lost,
            full,
            ..
        } = snapshot;
        // Those for older words are not wanted.
        if typed != self.browser.typed {
            return false;
        }
        let searches = !typed.trim().is_empty();
        let count = searches.then_some(rows.len());
        self.instruments.count_files(&mut self.tree, count);
        self.show_rail();
        let note = note(looking, full);
        self.set_shows(Shows {
            rows,
            typed,
            waiting: false,
            has_folders: !self.browser.folders.is_empty(),
            lost,
            failed: self.browser.failed.clone(),
        });
        self.instruments.say_files(&mut self.tree, &note);
        true
    }

    /// What Return would do with the chosen file, in the words of a drop.
    fn files_footer(&mut self) -> String {
        let Some(file) = self.file_list().chosen_file() else {
            return String::new();
        };
        let files = one(file.full_path());
        let can_keep = self.files.media().is_some();
        let over = self.return_over();
        let (plan, words) = drop::plan(self.song(), &files, Some(over), can_keep);
        match plan {
            drop::Plan::Nothing => words,
            _ => format!("Return: {words}"),
        }
    }

    /// Keeps the words at the bottom right, and measures only the rows in view. Returns
    /// whether to lay out again.
    pub(super) fn settle_files(&mut self, text: &mut TextSystem) -> bool {
        // Hiding the panel stops it, however it was hidden.
        let shows =
            self.shell().instruments_open() && self.instruments.tab(&self.tree) == FILES_TAB;
        if !shows && self.is_previewing() {
            self.silence();
        }
        let track = self.song().track(self.tracks.chosen);
        let track = track.map_or(String::new(), |track| track.info().name.clone());
        let wanted = MenuFor {
            in_time: self.browser.in_time,
            track,
            on_track: self.browser.on_track,
            fit_key: self.browser.fit_key,
            choose: self.key_to_choose(),
        };
        let strip = &mut self.instruments.strip;
        let named = strip.set_menu(&mut self.tree, wanted, text);
        let heard = self.show_heard() | named | self.instruments.settle(&mut self.tree);
        let id = self.instruments.files_scroll();
        let area = self.tree.get::<ScrollArea>(id);
        let scroll = area.expect("this widget scrolls").scroll();
        let window = (scroll, self.tree.rect(id).h);
        let list = self.file_list();
        let changed = heard || list.window() != window;
        list.set_window(window);
        changed
    }

    /// Gives the keyboard to whatever waited for a layout.
    pub(super) fn focus_browser(&mut self, text: &mut TextSystem) {
        let menu = std::mem::take(&mut self.browser.to_menu);
        let search = std::mem::take(&mut self.browser.to_search);
        if !menu && !search {
            return;
        }
        let id = if menu {
            self.instruments.menu()
        } else {
            self.instruments.field()
        };
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.focus(id, &mut services);
        if search {
            // Typing then takes the place of the old words.
            let all = Event::KeyDown {
                key: Key::Character('a'),
                modifiers: Modifiers {
                    command: true,
                    ..Modifiers::default()
                },
                repeat: false,
            };
            self.tree.event(&all, &mut services);
        }
    }

    pub(super) fn open_tab(&mut self, tab: usize) {
        if tab != self.instruments.tab(&self.tree) {
            self.silence();
        }
        self.instruments.show_tab(&mut self.tree, tab);
        self.save_instruments();
        self.show_rail();
    }

    /// Opens the panel on the Files tab.
    pub(super) fn show_your_files(&mut self) {
        if !self.shell().instruments_open() {
            self.toggle_instruments();
        }
        self.open_tab(FILES_TAB);
    }

    /// Opens the panel, goes to the search box and selects its words.
    pub(super) fn search_panel(&mut self) {
        if !self.shell().instruments_open() {
            self.toggle_instruments();
        }
        self.browser.to_search = true;
    }

    /// Down in the search box goes to the first result. Returns whether the key was that.
    pub(super) fn leaves_search(&mut self, event: &Event, text: &mut TextSystem) -> bool {
        let down = matches!(
            event,
            Event::KeyDown { key: Key::Down, modifiers, .. } if *modifiers == Modifiers::default()
        );
        if !down || self.tree.focused() != Some(self.instruments.field()) {
            return false;
        }
        let files = self.instruments.tab(&self.tree) == FILES_TAB;
        let id = if files {
            self.instruments.files()
        } else {
            self.instruments.sound_list()
        };
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.focus(id, &mut services);
        if files {
            self.file_list().choose_first();
            if let Some(file) = self.file_list().chosen_file().cloned() {
                self.hear(file.full_path());
            }
        }
        true
    }

    /// Does what was asked of the list, its button and its menu.
    pub(super) fn use_files_tab(&mut self, id: WidgetId, action: &Action, text: &mut TextSystem) {
        if self.instruments.is_add_folder(id) {
            self.files.ask_for_sound_folder();
            return;
        }
        if id == self.instruments.volume() {
            let db = self.instruments.volume_value(&self.tree);
            self.sound.set_file_volume(db);
            self.save_instruments();
            return;
        }
        if id == self.instruments.strip.id() {
            if self.is_previewing() {
                self.silence();
            } else {
                let chosen = self.file_list().chosen_file().map(|file| file.full_path());
                if let Some(path) = chosen {
                    self.hear(path);
                }
            }
            return;
        }
        if id == self.instruments.strip.menu() {
            match *action {
                Action::Chosen(file_strip::IN_TIME) => {
                    let again = self.is_previewing();
                    self.hear_files(!self.browser.in_time, self.browser.on_track);
                    self.save_instruments();
                    self.hear_again(again);
                }
                Action::Chosen(file_strip::FIT_KEY) => {
                    let again = self.is_previewing();
                    self.browser.fit_key = !self.browser.fit_key;
                    self.save_instruments();
                    self.hear_again(again);
                }
                Action::Chosen(item) if item >= file_strip::FIRST_KEY => {
                    let again = self.is_previewing();
                    let path = self.browser.preview.path().map(Path::to_path_buf);
                    let key = file_key::choices().nth(item - file_strip::FIRST_KEY);
                    if let (Some(path), Some(key)) = (path, key) {
                        self.browser.keys.set(Of::Path(&path), key);
                        self.hear_again(again);
                    }
                }
                Action::Chosen(file_strip::ON_TRACK) => {
                    self.hear_files(self.browser.in_time, !self.browser.on_track);
                    self.save_instruments();
                }
                _ => {}
            }
            return;
        }
        let menu = self.instruments.menu();
        if id == menu {
            // The keyboard goes back to the list, unless something else took it.
            let kept = self.tree.focused().is_none_or(|id| id == menu);
            let about = self.browser.menu_about.take();
            match (about, action) {
                (Some(MenuAbout::Folder(folder)), Action::Chosen(item)) => {
                    match [Choice::LookAgain, Choice::Remove][*item] {
                        Choice::LookAgain => self.look_again(folder),
                        Choice::Remove => self.remove_folder(&folder),
                    }
                }
                (Some(MenuAbout::File(file)), Action::Chosen(item)) => {
                    let over = match *item {
                        0 => self.song_over(),
                        _ => Over::Track(self.tracks.chosen),
                    };
                    self.use_file(&file, Some(over));
                }
                _ => {}
            }
            if !kept {
                return;
            }
            let list = self.instruments.files();
            let mut services = Services {
                text,
                clipboard: &mut *self.clipboard,
            };
            self.tree.focus(list, &mut services);
            return;
        }
        for asked in self.instruments.take_asked(&mut self.tree) {
            self.follow_asked(asked);
        }
    }

    fn follow_asked(&mut self, asked: Asked) {
        match asked {
            Asked::Toggle(folder) => {
                if !self.browser.open.remove(&folder) {
                    self.browser.open.insert(folder);
                }
                self.ask_files();
            }
            Asked::Use(file) => {
                let over = self.return_over();
                self.use_file(&file, Some(over));
            }
            Asked::Add(file) => {
                let over = Over::Time(None, self.tracks.list.timeline().cursor());
                self.use_file(&file, Some(over));
            }
            Asked::Dragged(file, point) => self.drag_file(file, point),
            Asked::Dropped(keep) => {
                let drag = self.browser.drag.take();
                self.leave_files();
                if let Some(Drag {
                    file,
                    point: Some(point),
                }) = drag.filter(|_| keep)
                {
                    let over = self.over(Some(point));
                    self.use_file(&file, over);
                }
            }
            Asked::AddFolder => self.files.ask_for_sound_folder(),
            Asked::Chose => {
                self.note_message = None;
            }
            Asked::Hear(file) => self.hear(file.full_path()),
            Asked::Silence => self.silence(),
            Asked::Menu(folder) => self.open_list_menu(FOLDER_ITEMS, MenuAbout::Folder(folder)),
            Asked::FileMenu(file) => self.open_list_menu(FILE_ITEMS, MenuAbout::File(file)),
        }
    }

    fn open_list_menu(&mut self, items: [&str; 2], about: MenuAbout) {
        let id = self.instruments.menu();
        let menu = self.tree.get_mut::<MenuButton>(id);
        let items = items.map(MenuItem::new).into();
        menu.expect("this widget is the menu").open_at(items);
        self.browser.menu_about = Some(about);
        self.browser.to_menu = true;
    }

    /// Where "Put in the song" puts a file: at the cursor, on the chosen track if that
    /// plays sound files.
    fn song_over(&mut self) -> Over {
        let cursor = self.tracks.list.timeline().cursor();
        let chosen = self.tracks.chosen;
        let sound = self.song().track(chosen).is_some_and(Track::is_sound);
        Over::Time(sound.then_some(chosen), cursor)
    }

    /// Where Return puts a file. A drum track and a track that plays one file by notes
    /// take it for themselves.
    fn return_over(&mut self) -> Over {
        let chosen = self.tracks.chosen;
        let takes = self
            .song()
            .track(chosen)
            .is_some_and(|track| track.kind() == Track::RACK || track.kind() == sampler::ID);
        if takes {
            Over::Track(chosen)
        } else {
            self.song_over()
        }
    }

    /// Asks for files to put in the song at the cursor, each on a new track.
    pub(super) fn put_chosen_files(&mut self) {
        let cursor = self.tracks.list.timeline().cursor();
        self.files
            .ask_for_sounds(Some(Over::Time(None, cursor)), true);
    }

    /// The point of a drag is measured from the list.
    fn drag_file(&mut self, file: Arc<File>, [x, y]: [f32; 2]) {
        self.silence();
        let list = self.tree.rect(self.instruments.files());
        let point = [list.x + x, list.y + y];
        let below = [self.ids.divider, self.ids.tabs];
        let on_song = self
            .tracks
            .list
            .drop_at(&self.tree, point, &below)
            .is_some();
        let sound = self.tree.rect(self.ids.sound.id);
        let on_sound = self.shows(SOUND) && sound.contains(point);
        let point = (on_song || on_sound).then_some(point);
        match point {
            Some(point) => {
                if !self.has_files_over() {
                    self.hover_file(file.full_path());
                }
                self.move_files(Some(point));
            }
            None => drop(self.leave_files()),
        }
        self.browser.drag = Some(Drag { file, point });
    }

    /// Lets go of a file that is being dragged from the list.
    pub(super) fn cancel_file_drag(&mut self) {
        if self.browser.drag.take().is_some() {
            self.leave_files();
        }
    }

    /// Does what dropping this file would do, on this track or below them all.
    fn use_file(&mut self, file: &File, over: Option<Over>) {
        self.silence();
        let path = file.full_path();
        if !path.is_file() {
            let name = drop::short(file.name());
            self.note_message = Some(format!("“{name}” is no longer there."));
            self.browser.library.forget(path);
            return;
        }
        self.use_files(&one(path), over);
    }

    /// Plays a file from its start, as soon as it is read. It takes the place of any other.
    fn hear(&mut self, path: PathBuf) {
        self.browser.asked = self.sound.is_playing().then(|| AskedAt {
            place: self.sound.place(),
        });
        let about = self.browser.preview.about().cloned();
        let same = self.browser.preview.path() == Some(&path);
        if let Some(About::Ready(data, _, info)) = about.filter(|_| same) {
            self.play_file(&path, data, &info);
        } else {
            self.sound.stop_file(self.history.song());
            self.browser.preview.ask(path);
        }
    }

    /// Starts the file again, to hear what has changed, if it was heard.
    fn hear_again(&mut self, again: bool) {
        let path = self.browser.preview.path().map(Path::to_path_buf);
        if let Some(path) = path.filter(|_| again) {
            self.hear(path);
        }
    }

    /// The key that someone can choose for the chosen file: `None` if it is no loop or says
    /// its own, and otherwise the one that was chosen, if any.
    fn key_to_choose(&mut self) -> Option<Option<fq_model::Key>> {
        let chosen = self.file_list().chosen_file()?.full_path();
        let preview = &self.browser.preview;
        let about = preview.about().filter(|_| preview.path() == Some(&chosen));
        let Some(About::Ready(data, _, info)) = about else {
            return None;
        };
        let name = chosen.file_name()?.to_string_lossy();
        let is_loop = loop_of(&chosen, data, info).is_some();
        let says = file_key::own_key(&name, info.key.as_deref()).is_some();
        (is_loop && !says && !file_key::is_drums(&chosen))
            .then(|| self.browser.keys.get(Of::Path(&chosen)))
    }

    /// How files are heard from now on.
    pub(super) fn hear_files(&mut self, in_time: bool, on_track: bool) {
        (self.browser.in_time, self.browser.on_track) = (in_time, on_track);
        self.move_heard();
    }

    /// Sends what is heard through the chosen track, if it should.
    fn move_heard(&mut self) {
        let through = self.heard_through();
        self.sound.set_file_track(through, self.history.song());
    }

    fn heard_through(&self) -> Option<TrackId> {
        self.browser.on_track.then_some(self.tracks.chosen)
    }

    fn play_file(&mut self, path: &Path, sound: SoundData, info: &Info) {
        let start = if self.browser.in_time {
            let found = loop_of(path, &sound, info);
            let repeats = found.and_then(|(bpm, beats)| {
                let tempo = Tempo::new(bpm)?;
                Some(FileLoop { tempo, beats })
            });
            let asked = self.browser.asked.as_ref().and_then(|asked| asked.place);
            FileStart::InTime { asked, repeats }
        } else {
            FileStart::Now
        };
        // A loop that follows the tempo takes its pitch from that.
        let follows = matches!(
            start,
            FileStart::InTime {
                repeats: Some(_),
                ..
            }
        );
        let tune = self.shift_for(path, &sound, info).filter(|_| !follows);
        let file = FilePlay {
            tune: tune.map_or(0.0, f32::from),
            sound,
            start,
            through: self.heard_through(),
        };
        self.sound.play_file(file, self.history.song());
    }

    /// Stops the file that is heard, and any that is still to be.
    pub(super) fn silence(&mut self) {
        self.browser.preview.stop();
        self.sound.stop_file(self.history.song());
    }

    /// Stops it, and forgets which it was.
    pub(super) fn forget_preview(&mut self) {
        self.silence();
        self.browser.preview.forget();
    }

    /// Whether a file is heard, or on its way.
    pub(super) fn is_previewing(&self) -> bool {
        self.sound.is_playing_file() || self.browser.preview.is_coming()
    }

    /// Plays a file that has been read. Returns whether anything on screen changed.
    pub(super) fn follow_preview(&mut self) -> bool {
        // It was to start with a bar that never comes.
        let stopped = self.browser.asked.is_some() && !self.sound.is_playing();
        if stopped && self.browser.in_time {
            self.browser.preview.stop();
        }
        if let Some((path, play)) = self.browser.preview.poll() {
            match self.browser.preview.about().cloned() {
                Some(About::Ready(data, _, info)) => {
                    if play {
                        self.play_file(&path, data, &info);
                    }
                    if self.browser.failed.remove(&path) {
                        self.ask_files();
                    }
                }
                _ => self.files_failed(std::slice::from_ref(&path)),
            }
        }
        self.show_heard()
    }

    /// Says what the chosen file is, and puts ■ on the one that plays. Returns whether that
    /// changed.
    fn show_heard(&mut self) -> bool {
        // The chosen track may be another now.
        self.move_heard();
        let playing = self.browser.preview.path().filter(|_| self.is_previewing());
        let playing = playing.map(Path::to_path_buf);
        let is_coming = self.browser.preview.is_coming() && self.sound.is_playing();
        let waits = self.browser.in_time && is_coming || self.sound.file_waits();
        let mut changed = self.file_list().set_playing(playing, waits);
        let through = self.heard_through().and_then(|id| self.song().track(id));
        let muted = through.filter(|_| !self.is_heard(self.tracks.chosen));
        let muted = muted.map(|track| short_name(track.info()));
        let song_tempo = self.song().tempo().bpm();
        let song_key = self.song().key();
        let returns = self.files_footer();
        let playing = self.file_list().playing().map(Path::to_path_buf);
        let list = self.file_list();
        let chosen = list
            .chosen_file()
            .map(|file| (file.full_path(), list.chosen_name()));
        let heard = chosen.map(|(chosen, name)| {
            let preview = &self.browser.preview;
            let mut heard = Heard {
                name,
                muted,
                returns,
                playing: match &playing {
                    Some(path) if *path == chosen && waits => Playing::Waits,
                    Some(path) if *path == chosen => Playing::Yes,
                    _ => Playing::No,
                },
                ..Heard::default()
            };
            match preview.about().filter(|_| preview.path() == Some(&chosen)) {
                Some(About::Ready(data, picture, info)) => {
                    let found = loop_of(&chosen, data, info);
                    let name = chosen.file_name().unwrap_or_default().to_string_lossy();
                    let own = file_key::own_key(&name, info.key.as_deref());
                    let picked = self.browser.keys.get(Of::Path(&chosen));
                    let key = own.or(picked).filter(|_| !file_key::is_drums(&chosen));
                    let moves = key.zip(song_key).filter(|_| found.is_some());
                    if let Some((bpm, _)) = found {
                        let song = self.browser.in_time.then_some(song_tempo);
                        heard.tempo = tempo_words(bpm, song);
                        // It is not moved while it follows the tempo.
                        let shift = moves.map_or(0, |(key, song)| key.shift_to_fit(song));
                        if let Some(song) = song.filter(|_| self.browser.fit_key && shift != 0) {
                            let shown = (bpm * 10.0).round() / 10.0;
                            heard.tempo = format!("{shown} → {} bpm, not in key", song.round());
                        }
                    }
                    heard.key = match (moves, key) {
                        (Some((key, song)), _) => file_key::fit_words(key, song),
                        (None, None) => {
                            let unknown = found.is_some() && !file_key::is_drums(&chosen);
                            if unknown {
                                "Key not known".to_owned()
                            } else {
                                said_words(info.tempo.filter(|_| found.is_some()), None)
                            }
                        }
                        (None, Some(key)) => said_words(found.map(|(bpm, _)| bpm), Some(key)),
                    };
                    heard.about = describe(data);
                    heard.picture = Some(picture.clone());
                }
                Some(About::Refused(why)) => {
                    heard.about = why.clone();
                    heard.refused = true;
                }
                None if preview.is_slow() => heard.about = READING.into(),
                None => {}
            }
            heard
        });
        changed |= self.instruments.say_heard(&mut self.tree, heard);
        changed
    }

    /// When the panel should say that a file is being read.
    pub(super) fn reading_shows_in(&self) -> Option<Duration> {
        self.browser.preview.slow_in()
    }

    #[cfg(test)]
    pub(super) fn pretend_to_be_reading(&mut self) {
        self.browser.preview.pretend_to_be_reading();
    }

    #[cfg(test)]
    pub(super) fn is_reading_preview(&self) -> bool {
        self.browser.preview.is_coming()
    }

    /// These were chosen from the list, and could not be read.
    pub(super) fn files_failed(&mut self, paths: &[PathBuf]) {
        let ours = paths.iter().filter(|path| {
            let mut folders = self.browser.folders.iter();
            folders.any(|folder| path.starts_with(folder))
        });
        let ours: Vec<_> = ours.cloned().collect();
        if ours.is_empty() {
            return;
        }
        self.browser.failed.extend(ours);
        self.ask_files();
    }

    /// Adds the folder that was chosen.
    pub(super) fn add_folder(&mut self, folder: PathBuf) {
        match folders_file::add(&mut self.browser.folders, folder.clone()) {
            Err(why) => {
                self.note_message = Some(why);
                return;
            }
            Ok(replaced) => {
                for old in replaced {
                    self.browser.library.remove(old);
                }
            }
        }
        folders_file::save(self.folder.as_deref(), &self.browser.folders);
        self.browser.library.look(folder.clone());
        self.browser.open.insert(folder);
        self.show_files(Vec::new(), true);
        self.ask_files();
        self.show_your_files();
    }

    fn look_again(&mut self, folder: PathBuf) {
        self.browser
            .failed
            .retain(|file| !file.starts_with(&folder));
        self.browser.library.look(folder);
        self.ask_files();
    }

    /// Never touches the files.
    fn remove_folder(&mut self, folder: &Path) {
        self.browser.folders.retain(|other| other != folder);
        self.browser.open.retain(|other| !other.starts_with(folder));
        self.browser.failed.retain(|file| !file.starts_with(folder));
        folders_file::save(self.folder.as_deref(), &self.browser.folders);
        self.browser.library.remove(folder.to_path_buf());
        let name = name_of(folder);
        self.note_message = Some(format!(
            "“{name}” is off the list. Its files are untouched."
        ));
        self.show_files(Vec::new(), false);
        self.ask_files();
    }

    #[cfg(test)]
    pub(super) fn look_again_for_test(&mut self, folder: PathBuf) {
        self.look_again(folder);
    }

    #[cfg(test)]
    pub(super) fn is_looking(&self) -> bool {
        self.browser.library.is_busy()
    }

    /// The list, for tests.
    #[cfg(test)]
    pub(super) fn listed(&self) -> &FileList {
        let list = self.tree.get::<FileList>(self.instruments.files());
        list.expect("this widget is the files")
    }

    #[cfg(test)]
    pub(super) fn chosen_in_files(&mut self) -> Option<crate::file_browser::Chosen> {
        self.file_list().chosen()
    }
}

/// The tempo and the beats of a file that is a loop.
pub(super) fn loop_of(path: &Path, data: &SoundData, info: &Info) -> Option<(f64, u32)> {
    let seconds = data.frames() as f64 / f64::from(data.sample_rate());
    find_loop(&path.file_name()?.to_string_lossy(), info.tempo, seconds)
}

/// Such as "96 · A minor", with what is known.
fn said_words(tempo: Option<f64>, key: Option<fq_model::Key>) -> String {
    let tempo = tempo.map(|tempo| ((tempo * 10.0).round() / 10.0).to_string());
    let words: Vec<_> = tempo.into_iter().chain(key.map(|key| key.name())).collect();
    words.join(" · ")
}

/// What the panel says of a loop, such as "90 → 120 bpm, pitch +5.0" if it follows a song.
fn tempo_words(own: f64, song: Option<f64>) -> String {
    let shown = (own * 10.0).round() / 10.0;
    let Some(song) = song else {
        return format!("Loop, {shown} bpm");
    };
    let pitch = (120.0 * (song / own).log2()).round() / 10.0;
    let pitch = if pitch == 0.0 {
        "same pitch".to_owned()
    } else {
        let sign = if pitch > 0.0 { '+' } else { '−' };
        format!("pitch {sign}{:.1}", pitch.abs())
    };
    // The song's is shown as at the top of the window.
    format!("{shown} → {} bpm, {pitch}", song.round())
}

/// What the panel says of a file that can be heard, such as "0.4 s · stereo".
fn describe(data: &SoundData) -> String {
    let seconds = data.frames() as f64 / f64::from(data.sample_rate());
    let length = if seconds < 59.95 {
        format!("{seconds:.1} s")
    } else {
        let seconds = seconds.round() as u64;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    };
    let stereo = data
        .levels()
        .first()
        .is_some_and(|level| level.right.is_some());
    let sides = if stereo { "stereo" } else { "mono" };
    format!("{length} · {sides}")
}

/// What is said below the list.
fn note(looking: Option<usize>, full: bool) -> String {
    if let Some(found) = looking {
        format!("Looking… {} so far", thousands(found))
    } else if full {
        let most = thousands(MOST_FILES);
        format!("Showing the first {most} sounds. Add smaller folders to see the rest.")
    } else {
        String::new()
    }
}

/// One file, as if it was dropped, without asking the disk about it.
fn one(path: PathBuf) -> Dropped {
    Dropped {
        paths: vec![path],
        folders: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_says_how_its_tempo_and_pitch_change() {
        assert_eq!(tempo_words(90.0, None), "Loop, 90 bpm");
        assert_eq!(tempo_words(92.5, None), "Loop, 92.5 bpm");
        for (own, song, words) in [
            (90.0, 120.0, "90 → 120 bpm, pitch +5.0"),
            (120.0, 60.0, "120 → 60 bpm, pitch −12.0"),
            (120.0, 120.0, "120 → 120 bpm, same pitch"),
        ] {
            assert_eq!(tempo_words(own, Some(song)), words);
        }
    }

    #[test]
    fn below_the_list_it_says_how_the_looking_is_going() {
        assert_eq!(note(Some(12_400), false), "Looking… 12,400 so far");
        let full = "Showing the first 200,000 sounds. Add smaller folders to see the rest.";
        assert_eq!(note(None, true), full);
        assert_eq!(note(None, false), "");
    }
}
