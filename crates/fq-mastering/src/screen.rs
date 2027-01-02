//! What the window shows and does: the top bar, the list of songs with their aim, the chosen
//! song's picture and readings, and the status line. None of it knows about the window, so all
//! of it can be tested anywhere.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use fq_format::handover::Held;
use fq_gfx::{Scene, TextSystem};
use fq_master::{Aim, BANDS, EffectSettings, Finished, LIMITER, MOST_SONGS, Song, Source};
use fq_shell::{theme_file, zoom::Zoom};
use fq_ui::{
    button::Button,
    look::Theme,
    menu::{MenuButton, MenuItem},
    tabs::Tabs,
    tree::{
        Action, Clipboard, Event, Key, Modifiers, Motion, PointerShape, Services, Size, Tree,
        WidgetId,
    },
};

use crate::{
    doc::Document,
    export::{Export, Request, Wanted},
    player::{Listen, Output, Player, Spec},
    sound::{Column, Sound, Unreadable},
    worker::{Event as Told, Job, News, Worker},
};
use cards::Cards;
use layout::{Layout, Words};
use panel::{ExportButton, Panel, Row};
use widgets::{Check, DropBox, Line, List, Pick, Picture, PlayButton};

mod cards;
mod echea;
mod layout;
mod panel;
#[cfg(test)]
mod tests;
mod widgets;

/// Any smaller, and the screen would be cramped.
pub const SMALLEST_WINDOW: (f32, f32) = (900.0, 620.0);
pub use layout::BAR_HEIGHT;

/// How often to look for news while a song is read or worked out.
const WORKING: Duration = Duration::from_millis(100);
/// How long the dials must be left alone before the loudness is worked out again.
const QUIET: Duration = Duration::from_millis(400);
const ORIGINAL: usize = 0;
const FINISHED: usize = 1;

/// Something to do that the menus offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    AddSongs,
    NewRelease,
    /// One of the recent releases, from 0.
    Open(usize),
    Undo,
    Redo,
    MoveUp,
    MoveDown,
    Remove,
    Export,
    Theme(Theme),
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

impl Choice {
    /// The key that does it with Command, and whether with Shift too.
    pub fn key(self) -> Option<(char, bool)> {
        match self {
            Self::AddSongs => Some(('o', false)),
            Self::NewRelease => Some(('n', false)),
            Self::Undo => Some(('z', false)),
            Self::Redo => Some(('z', true)),
            Self::Export => Some(('e', false)),
            Self::ZoomIn => Some(('=', false)),
            Self::ZoomOut => Some(('-', false)),
            Self::ZoomReset => Some(('0', false)),
            _ => None,
        }
    }
}

/// What is known about one song.
#[derive(Default)]
struct Known {
    loudness: Option<f32>,
    picture: Vec<Column>,
    worked_out: Option<WorkedOut>,
    problem: Option<Unreadable>,
    /// How its sound is balanced between low and high, unless it is silent.
    tone: Option<[f32; BANDS]>,
}

struct WorkedOut {
    aim: Aim,
    /// The settings that it was worked out for.
    settings: Settings,
    finished: Finished,
    picture: Vec<Column>,
    held: Vec<f32>,
    /// `None` until the picture of these settings is drawn.
    evens: Option<f32>,
}

/// What a song is set to, as far as its sound goes.
#[derive(Clone, PartialEq)]
struct Settings {
    effects: [EffectSettings; 4],
    beside_db: f32,
}

impl Settings {
    fn of(song: &Song) -> Self {
        Self {
            effects: song.effects.clone(),
            beside_db: song.beside_db,
        }
    }
}

/// The trim and Louder to play the song with, from how it was last worked out. Until it is
/// worked out again, a change of how loud it is beside the others already counts.
fn gains(song: &Song, worked_out: Option<&WorkedOut>) -> (f32, f32) {
    let Some(worked_out) = worked_out else {
        return (0.0, 0.0);
    };
    let finished = worked_out.finished;
    if !song.effects[LIMITER].on {
        return (0.0, 0.0);
    }
    let shift = song.beside_db - worked_out.settings.beside_db;
    if shift == 0.0 {
        return (finished.trim_db, finished.louder_db);
    }
    let gain = finished.trim_db + finished.louder_db + shift;
    (gain.min(0.0), gain.max(0.0))
}

/// The chosen song in memory.
#[derive(Clone)]
struct InMemory {
    id: u64,
    sound: Arc<Sound>,
    played: Arc<Sound>,
    rate: u32,
}

/// The job that the worker has.
struct Running {
    ticket: u64,
    id: u64,
    aim: Option<Aim>,
    /// The settings that it is worked out for.
    settings: Settings,
    read: Option<InMemory>,
    /// For a mix from Echea, which one is to be read.
    mix_saved: Option<u64>,
}

struct Ids {
    name: WidgetId,
    equally: WidgetId,
    compare: WidgetId,
    list: WidgetId,
    aim: WidgetId,
    play: WidgetId,
    picture: WidgetId,
    drop_box: WidgetId,
    context: WidgetId,
    export: WidgetId,
    open_in_echea: WidgetId,
    panel: WidgetId,
    reveal: WidgetId,
}

pub struct Screen {
    tree: Tree,
    ids: Ids,
    folder: Option<PathBuf>,
    zoom: Zoom,
    doc: Document,
    known: HashMap<u64, Known>,
    chosen: Option<u64>,
    in_memory: Option<InMemory>,
    worker: Worker,
    running: Option<Running>,
    tickets: u64,
    player: Player,
    /// What the player was last given: the song, its rate, trim, Louder and settings.
    given: Option<(u64, u32, u32, u32, Settings)>,
    /// What the changes of settings that are being made belong to, while they do.
    gesture: Option<(WidgetId, usize)>,
    /// Until then, no loudness is worked out again.
    quiet: Option<Instant>,
    /// The widget that is to have the keyboard.
    wants_focus: Option<WidgetId>,
    /// The songs that the right-click menu is about: the one it was opened on, and then
    /// each that it can copy to, where `None` is all of them.
    copying: Option<(u64, Vec<Option<u64>>)>,
    /// The finished sound is wanted, and not the original.
    finished: bool,
    equally: bool,
    wants_files: bool,
    /// Something that has just happened, for the status line.
    news: Option<String>,
    /// The panel to export with is open.
    asking: bool,
    wants_folder: bool,
    export: Option<Export>,
    /// What was said when an export ended, and the folder that it wrote.
    exported: Option<(String, PathBuf)>,
    wants_reveal: Option<PathBuf>,
    echea: echea::Echea,
}

impl Screen {
    /// `folder` is where the app keeps its own files, if it may. `wake` is called when a
    /// song has been read or worked out.
    pub fn new(
        folder: Option<&Path>,
        output: Box<dyn Output>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let mut tree = Tree::new(Layout::default());
        tree.set_theme(theme_file::load(folder));
        let root = tree.root();
        let name = tree.add(root, MenuButton::new("New release", Vec::new()));
        let equally = tree.add(root, Check::new("Equally loud", true));
        let mut compare = Tabs::new("Listen to", &["Original", "Finished"]);
        compare.select(FINISHED);
        let compare = tree.add(root, compare);
        let export = tree.add(root, ExportButton::default());
        let list = tree.add(root, List::default());
        let aim = tree.add(root, Tabs::new("How loud", &["Gentle", "Balanced", "Loud"]));
        let play = tree.add(root, PlayButton::default());
        let picture = tree.add(root, Picture::default());
        let drop_box = tree.add(root, DropBox::default());
        let cards = Cards::new(&mut tree, root);
        let context = tree.add(root, MenuButton::at_pointer("Song"));
        let reveal = tree.add(root, Button::new("Show in Finder").quiet());
        let open_in_echea = tree.add(root, Button::new("Open in Echea").quiet());
        // Last, so that it is over everything else.
        let panel = tree.add(root, Panel::default());
        if let Some(layout) = tree.get_mut::<Layout>(root) {
            layout.cards = Some(cards);
        }
        let ids = Ids {
            name,
            equally,
            compare,
            list,
            aim,
            play,
            picture,
            drop_box,
            context,
            export,
            panel,
            reveal,
            open_in_echea,
        };
        let mut screen = Self {
            tree,
            ids,
            folder: folder.map(Path::to_owned),
            zoom: Zoom::load(folder, SMALLEST_WINDOW),
            doc: Document::open(folder),
            known: HashMap::new(),
            chosen: None,
            in_memory: None,
            worker: Worker::new(wake),
            running: None,
            tickets: 0,
            player: Player::new(output),
            given: None,
            gesture: None,
            quiet: None,
            wants_focus: None,
            copying: None,
            finished: true,
            equally: true,
            wants_files: false,
            news: None,
            asking: false,
            wants_folder: false,
            export: None,
            exported: None,
            wants_reveal: None,
            echea: Default::default(),
        };
        screen.news = screen.doc.take_problem();
        screen.follow_release();
        screen
    }

    pub fn theme(&self) -> Theme {
        self.tree.theme()
    }

    /// The size to draw at in a window of this many of the system's points.
    pub fn zoom_for(&mut self, window: Size) -> f32 {
        let before = self.zoom.now();
        let now = self.zoom.fit(window);
        if before != now {
            self.refresh();
        }
        now
    }

    /// Everything that the menus offer now.
    pub fn choices(&self) -> Vec<Choice> {
        let mut choices = vec![Choice::AddSongs, Choice::NewRelease];
        choices.extend((0..self.doc.recent().len()).map(Choice::Open));
        choices.extend([
            Choice::Undo,
            Choice::Redo,
            Choice::MoveUp,
            Choice::MoveDown,
            Choice::Remove,
            Choice::Export,
        ]);
        choices.extend(Theme::ALL.map(Choice::Theme));
        choices.extend([Choice::ZoomIn, Choice::ZoomOut, Choice::ZoomReset]);
        choices
    }

    pub fn label(&self, choice: Choice) -> String {
        match choice {
            Choice::AddSongs => "Add songs…".into(),
            Choice::NewRelease => "New release".into(),
            Choice::Open(place) => {
                let recent = self.doc.recent();
                recent
                    .get(place)
                    .map_or_else(String::new, |(_, name)| name.clone())
            }
            Choice::Undo => "Undo".into(),
            Choice::Redo => "Redo".into(),
            Choice::MoveUp => "Move song up".into(),
            Choice::MoveDown => "Move song down".into(),
            Choice::Remove => "Remove song".into(),
            Choice::Export => "Export…".into(),
            Choice::Theme(theme) => theme.name().into(),
            Choice::ZoomIn => "Zoom in".into(),
            Choice::ZoomOut => "Zoom out".into(),
            Choice::ZoomReset => "Actual size".into(),
        }
    }

    fn place(&self) -> Option<usize> {
        let songs = &self.doc.release().songs;
        songs.iter().position(|song| Some(song.id) == self.chosen)
    }

    /// Whether the choice would change anything now.
    pub fn can(&self, choice: Choice) -> bool {
        let songs = self.doc.release().songs.len();
        // With the panel open, the release stays as it is.
        if self.asking
            && !matches!(
                choice,
                Choice::Theme(_) | Choice::ZoomIn | Choice::ZoomOut | Choice::ZoomReset
            )
        {
            return false;
        }
        match choice {
            // Only a Mac has the dialog to choose them with.
            Choice::AddSongs => cfg!(target_os = "macos") && songs < MOST_SONGS,
            Choice::NewRelease => songs > 0,
            Choice::Open(_) | Choice::Theme(_) => true,
            Choice::Undo => self.doc.can_undo(),
            Choice::Redo => self.doc.can_redo(),
            Choice::MoveUp => self.place().is_some_and(|place| place > 0),
            Choice::MoveDown => self.place().is_some_and(|place| place + 1 < songs),
            Choice::Remove => self.chosen.is_some(),
            Choice::Export => songs > 0 && self.export.is_none(),
            Choice::ZoomIn => self.zoom.can_go_closer(),
            Choice::ZoomOut => self.zoom.can_go_further(),
            Choice::ZoomReset => !self.zoom.is_usual(),
        }
    }

    /// Does it. Returns whether anything changed.
    pub fn choose(&mut self, choice: Choice) -> bool {
        if !self.can(choice) && (self.asking || choice != Choice::AddSongs) {
            return false;
        }
        let changed = match choice {
            Choice::AddSongs => {
                self.wants_files = self.can(choice);
                false
            }
            Choice::NewRelease => {
                let changed = self.doc.new_release();
                if changed {
                    self.forget_release();
                }
                changed
            }
            Choice::Open(place) => {
                let file = self.doc.recent().get(place).map(|(file, _)| file.clone());
                let changed = file.is_some_and(|file| self.doc.open_file(&file));
                if changed {
                    self.forget_release();
                }
                changed
            }
            // What was said about the last change no longer holds.
            Choice::Undo => {
                self.news = None;
                self.doc.undo()
            }
            Choice::Redo => {
                self.news = None;
                self.doc.redo()
            }
            Choice::MoveUp | Choice::MoveDown => {
                let down = choice == Choice::MoveDown;
                match (self.chosen, self.place()) {
                    (Some(id), Some(place)) => {
                        let to = if down { place + 1 } else { place - 1 };
                        self.doc.move_to(id, to)
                    }
                    _ => false,
                }
            }
            Choice::Remove => self.remove(),
            Choice::Export => {
                self.ask_what_to_export();
                true
            }
            Choice::Theme(theme) => {
                let changed = theme != self.theme();
                if changed {
                    self.tree.set_theme(theme);
                    theme_file::save(self.folder.as_deref(), theme);
                }
                changed
            }
            Choice::ZoomIn => self.zoom.closer(),
            Choice::ZoomOut => self.zoom.further(),
            Choice::ZoomReset => self.zoom.reset(),
        };
        if changed && matches!(choice, Choice::ZoomIn | Choice::ZoomOut | Choice::ZoomReset) {
            self.zoom.save(self.folder.as_deref());
        }
        self.follow_release();
        changed
    }

    fn remove(&mut self) -> bool {
        let (Some(id), Some(place)) = (self.chosen, self.place()) else {
            return false;
        };
        let name = self.doc.song(id).map(|song| song.name.clone());
        self.player.pause();
        let mix = self.doc.song(id).and_then(mix_of);
        if !self.doc.remove(id) {
            return false;
        }
        self.echea.removed(mix);
        // The next one, so that several can be removed one after another.
        let songs = &self.doc.release().songs;
        let next = songs.get(place).or(songs.last()).map(|song| song.id);
        match next {
            Some(next) => self.pick(next),
            None => self.put_away(),
        }
        let undo = shortcut('z', false);
        let name = name.unwrap_or_default();
        self.news = Some(format!("Removed “{name}”. Press {undo} to put it back."));
        true
    }

    fn put_away(&mut self) {
        self.player.pause();
        self.player.unload();
        (self.chosen, self.in_memory, self.given) = (None, None, None);
    }

    /// Another release is open.
    fn forget_release(&mut self) {
        // Undo cannot bring a song back any more.
        self.drop_unused_mixes();
        self.echea.forget_release();
        self.put_away();
        self.known.clear();
        self.running = None;
        self.worker.stop();
        self.news = None;
    }

    /// Chooses this song. If one is playing, this one plays from its start.
    fn pick(&mut self, id: u64) {
        // The file may be back.
        self.known.entry(id).or_default().problem = None;
        if self.chosen == Some(id) {
            return;
        }
        self.player.unload();
        self.with_cards(|_, cards| cards.forget());
        (self.chosen, self.given, self.news) = (Some(id), None, None);
        self.in_memory = None;
        if let Some(running) = &self.running
            && running.id == id
        {
            self.in_memory = running.read.clone();
        }
    }

    /// Brings everything up to date after the release, or what is chosen, may have changed.
    fn follow_release(&mut self) {
        let songs = &self.doc.release().songs;
        if self.chosen.and_then(|id| self.doc.song(id)).is_none() {
            match songs.first().map(|song| song.id) {
                Some(first) => self.pick(first),
                None if self.chosen.is_some() => self.put_away(),
                None => {}
            }
        }
        // A change that could not be kept.
        if let Some(problem) = self.doc.take_problem() {
            self.news = Some(problem);
        }
        self.give_player();
        self.schedule();
        self.refresh();
    }

    fn needs_reading(&self, id: u64) -> bool {
        self.chosen == Some(id)
            && (self.echea.sound_is_old(id)
                || !self
                    .in_memory
                    .as_ref()
                    .is_some_and(|memory| memory.id == id && memory.rate == self.player.rate()))
    }

    fn needs_working_out(&self, id: u64) -> bool {
        let known = self.known.get(&id);
        let worked_out = known.and_then(|known| known.worked_out.as_ref());
        let song = self.doc.song(id);
        let now = worked_out.zip(song).is_some_and(|(worked_out, song)| {
            worked_out.aim == self.doc.release().aim && worked_out.settings == Settings::of(song)
        });
        !now || self.echea.result_is_old(id)
    }

    fn needs(&self, id: u64) -> bool {
        let problem = self
            .known
            .get(&id)
            .is_some_and(|known| known.problem.is_some());
        !problem && (self.needs_reading(id) || self.needs_working_out(id))
    }

    /// Gives the worker what is most wanted: the chosen song, and then the others in order.
    /// While a dial is still being turned, songs are only read.
    fn schedule(&mut self) {
        let quiet = self.quiet.is_some();
        let songs = self.doc.release().songs.iter().map(|song| song.id);
        let chosen = self.chosen.filter(|id| self.needs(*id));
        let wanted = chosen.or_else(|| songs.clone().find(|id| self.needs(*id)));
        if let Some(running) = &self.running {
            let song = self.doc.song(running.id);
            let gone = song.is_none();
            // A newer change makes the work on an older one useless.
            let old = running.aim.is_some_and(|aim| {
                aim != self.doc.release().aim
                    || song.is_some_and(|song| Settings::of(song) != running.settings)
            });
            // The chosen song cannot be heard until it has been read.
            let in_the_way = chosen.is_some_and(|id| id != running.id && self.needs_reading(id));
            if !gone && !old && !in_the_way {
                return;
            }
            self.running = None;
            self.worker.stop();
        }
        let Some(id) = wanted else { return };
        let Some(song) = self.doc.song(id).cloned() else {
            return;
        };
        let aim = self.needs_working_out(id).then_some(self.doc.release().aim);
        let aim = aim.filter(|_| !quiet);
        if aim.is_none() && !self.needs_reading(id) {
            return;
        }
        let memory = self.in_memory.as_ref().filter(|memory| memory.id == id);
        let memory = memory.filter(|_| !self.echea.sound_is_old(id));
        let known = self.known.get(&id);
        let last_time = known.and_then(|known| known.worked_out.as_ref());
        let last_time = last_time.map(|worked_out| worked_out.finished);
        let sound = memory
            .filter(|memory| memory.rate == self.player.rate())
            .map(|memory| (Arc::clone(&memory.sound), Arc::clone(&memory.played)));
        let tone = known.is_none_or(|known| known.tone.is_none());
        let found = self.echea.source(&song);
        let mix_saved = found.as_ref().ok().and_then(|(_, saved)| *saved);
        let from = found.map(|(path, _)| path);
        self.tickets += 1;
        self.running = Some(Running {
            ticket: self.tickets,
            id,
            aim,
            settings: Settings::of(&song),
            read: memory.cloned(),
            mix_saved,
        });
        self.worker.start(Job {
            ticket: self.tickets,
            from,
            song,
            aim,
            sound,
            device_rate: self.player.rate(),
            last_time,
            tone,
        });
    }

    /// Takes in what the worker says. Returns whether it said anything that shows.
    fn follow_worker(&mut self) -> bool {
        let mut any = false;
        while let Some(Told { ticket, news }) = self.worker.next() {
            let Some(running) = &mut self.running else {
                continue;
            };
            if running.ticket != ticket {
                continue;
            }
            let id = running.id;
            let known = self.known.entry(id).or_default();
            any = true;
            match news {
                News::Read {
                    sound,
                    played,
                    rate,
                    picture,
                    loudness,
                    tone,
                } => {
                    (known.picture, known.loudness) = (picture, loudness);
                    if let Some(tone) = tone {
                        known.tone = tone.map(|tone| *tone);
                    }
                    let memory = InMemory {
                        id,
                        sound,
                        played,
                        rate,
                    };
                    running.read = Some(memory.clone());
                    self.echea.sound_read(id);
                    self.echea.reading(id, running.mix_saved);
                    if self.chosen == Some(id) {
                        self.in_memory = Some(memory);
                    }
                }
                News::WorkedOut {
                    aim,
                    song,
                    finished,
                } => {
                    // The picture is the old one until the new one is drawn.
                    let (picture, held) = known
                        .worked_out
                        .take()
                        .map(|old| (old.picture, old.held))
                        .unwrap_or_default();
                    self.echea.result_made(id);
                    known.worked_out = Some(WorkedOut {
                        aim,
                        settings: Settings::of(&song),
                        finished,
                        picture,
                        held,
                        evens: None,
                    });
                }
                News::Drawn {
                    picture,
                    held,
                    evens,
                } => {
                    if let Some(worked_out) = &mut known.worked_out {
                        (worked_out.picture, worked_out.held) = (picture, held);
                        worked_out.evens = Some(evens);
                    }
                }
                News::Unreadable(why) => {
                    self.echea.sound_read(id);
                    self.echea.result_made(id);
                    known.problem = Some(why);
                    if self.chosen == Some(id) {
                        self.player.pause();
                    }
                }
                News::Over => self.running = None,
            }
        }
        if any {
            self.give_player();
            self.schedule();
            self.refresh();
        }
        any
    }

    /// Gives the player the chosen song, if it is ready and has changed, and how to play it.
    fn give_player(&mut self) {
        let Some(id) = self.chosen else { return };
        let known = self.known.get(&id);
        let worked_out = known.and_then(|known| known.worked_out.as_ref());
        let finished = worked_out.map(|worked_out| worked_out.finished);
        let memory = self.in_memory.as_ref().filter(|memory| memory.id == id);
        if let (Some(memory), Some(song)) = (memory, self.doc.song(id)) {
            let (trim_db, louder_db) = gains(song, worked_out);
            let now = (
                id,
                memory.rate,
                trim_db.to_bits(),
                louder_db.to_bits(),
                Settings::of(song),
            );
            if memory.rate == self.player.rate() && self.given.as_ref() != Some(&now) {
                self.given = Some(now);
                self.player.load(Spec {
                    sound: Arc::clone(&memory.played),
                    rate: memory.rate,
                    song: song.clone(),
                    trim_db,
                    louder_db,
                });
            }
        }
        let mut listen = Listen {
            // Until it is worked out, there is only the original to hear.
            finished: self.finished && finished.is_some(),
            ..Listen::default()
        };
        let original = known.and_then(|known| known.loudness);
        let louder = finished.and_then(|f| f.loudness).zip(original);
        if let (true, Some((finished, original))) = (self.equally, louder) {
            let down = |db: f32| 10.0_f32.powf(db / 20.0);
            if finished > original {
                listen.finished_gain = down(original - finished);
            } else {
                listen.original_gain = down(finished - original);
            }
        }
        self.player.listen(listen);
    }

    fn toggle_play(&mut self) {
        let known = self.chosen.and_then(|id| self.known.get_mut(&id));
        if known.is_some_and(|known| known.problem.take().is_some()) {
            // The file may be back, so it is read again.
            self.follow_release();
        } else if self.player.playing() {
            self.player.pause();
        } else {
            self.player.play();
        }
    }

    fn set_finished(&mut self, finished: bool) {
        self.finished = finished;
        if let Some(compare) = self.tree.get_mut::<Tabs>(self.ids.compare) {
            compare.select(if finished { FINISHED } else { ORIGINAL });
        }
        self.give_player();
    }

    pub fn set_window_buttons(&mut self, width: f32) {
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.window_buttons = width;
        }
    }

    pub fn set_window_active(&mut self, active: bool) {
        self.tree.set_window_active(active);
    }

    pub fn set_motion(&mut self, motion: Motion) {
        self.tree.set_motion(motion);
    }

    /// The time that the next frame shows.
    pub fn set_time(&mut self, now: Instant) {
        self.tree.set_time(now);
    }

    pub fn layout(&mut self, size: Size, text: &mut TextSystem) {
        self.tree.layout(size, text);
        // Only now can a menu that has just opened, or a new point, take the keyboard.
        if let Some(id) = self.wants_focus.take() {
            let mut clipboard = NoClipboard;
            let mut services = services_of(text, &mut clipboard);
            self.tree.focus(id, &mut services);
            self.tree.layout(size, text);
        }
    }

    pub fn paint(&self, scene: &mut Scene) {
        self.tree.paint(scene);
    }

    /// Handles input. Returns whether to draw again.
    pub fn event(
        &mut self,
        event: &Event,
        text: &mut TextSystem,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        // The changes of one drag, or of one turn of a wheel, are undone together.
        let new_gesture = matches!(
            event,
            Event::PointerDown { .. }
                | Event::SecondaryDown { .. }
                | Event::KeyDown { repeat: false, .. }
        );
        if new_gesture {
            self.gesture = None;
        }
        if let Event::KeyDown {
            key,
            modifiers,
            repeat,
        } = *event
            && self.tree.popup().is_none()
            && !self.asking
            && self.app_key(key, modifiers, repeat)
        {
            return true;
        }
        // The keyboard stays in the panel while it is open.
        if self.asking && matches!(event, Event::KeyDown { key: Key::Tab, .. }) {
            return false;
        }
        let mut services = Services { text, clipboard };
        let outcome = self.tree.event(event, &mut services);
        let mut redraw = outcome.redraw;
        let any = !outcome.actions.is_empty();
        for (id, action) in outcome.actions {
            self.act(id, action);
        }
        let picks = self
            .tree
            .get_mut::<List>(self.ids.list)
            .map(List::take_picks);
        let picks = picks.unwrap_or_default();
        let picked = !picks.is_empty();
        for pick in picks {
            match pick {
                Pick::Choose(id) => self.pick(id),
                Pick::Move(id, place) => {
                    self.doc.move_to(id, place);
                }
                Pick::Menu(id, point) => self.open_menu(id, point),
            }
        }
        if !outcome.used
            && !self.asking
            && let Event::KeyDown { key, modifiers, .. } = *event
        {
            redraw |= self.command_key(key, modifiers);
        }
        if any || picked {
            self.follow_release();
            redraw = true;
        }
        if matches!(event, Event::PointerUp { .. } | Event::PointerCancel) {
            self.gesture = None;
        }
        redraw
    }

    /// The keys that work wherever the keyboard is.
    fn app_key(&mut self, key: Key, modifiers: Modifiers, repeat: bool) -> bool {
        if modifiers.command {
            return false;
        }
        match key {
            // With a ring showing, Space presses what it is around. The list and the picture
            // have nothing for it to press.
            Key::Space if !self.ring_on_a_button() => {
                if !repeat {
                    self.toggle_play();
                }
            }
            Key::Character('b') => {
                if !repeat {
                    self.set_finished(!self.finished);
                }
            }
            // The equaliser takes its own points away.
            Key::Delete | Key::Backspace if !self.on_the_equaliser() => {
                self.choose(Choice::Remove);
            }
            Key::Up | Key::Down if modifiers.word => {
                let down = key == Key::Down;
                self.choose(if down {
                    Choice::MoveDown
                } else {
                    Choice::MoveUp
                });
            }
            _ => return false,
        }
        self.refresh();
        true
    }

    fn ring_on_a_button(&self) -> bool {
        let focused = self.tree.focused();
        let plays = focused.is_some_and(|id| {
            let turns = self.cards().is_some_and(|cards| {
                let dials = [
                    cards.starts,
                    cards.strength,
                    cards.width,
                    cards.this_song,
                    cards.ceiling,
                ];
                dials.contains(&id) || cards.is_picture(id)
            });
            [self.ids.list, self.ids.picture].contains(&id) || turns
        });
        self.tree.shows_ring() && !plays
    }

    fn cards(&self) -> Option<&Cards> {
        let root = self.tree.root();
        self.tree.get::<Layout>(root)?.cards.as_ref()
    }

    /// Lends the cards out, together with the widgets that they change.
    fn with_cards<T>(&mut self, then: impl FnOnce(&mut Tree, &mut Cards) -> T) -> Option<T> {
        let root = self.tree.root();
        let mut cards = self.tree.get_mut::<Layout>(root)?.cards.take()?;
        let done = then(&mut self.tree, &mut cards);
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.cards = Some(cards);
        }
        Some(done)
    }

    fn on_the_equaliser(&self) -> bool {
        let focused = self.tree.focused();
        self.cards()
            .zip(focused)
            .is_some_and(|(cards, id)| cards.is_picture(id))
    }

    /// Opens the menu of this song, at this place in the list.
    fn open_menu(&mut self, id: u64, [x, y]: [f32; 2]) {
        let songs = &self.doc.release().songs;
        let others = songs.iter().filter(|song| song.id != id);
        let mut to = vec![None];
        let mut items = vec![MenuItem::new("Use these settings on all songs")];
        for song in others {
            to.push(Some(song.id));
            items.push(MenuItem::new(format!(
                "Use these settings on “{}”",
                song.name
            )));
        }
        if to.len() == 1 {
            items = vec![MenuItem::new("Use these settings on all songs").disabled()];
        }
        self.copying = Some((id, to));
        let area = self.tree.rect(self.ids.list);
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.context = Some((self.ids.context, [area.x + x, area.y + y]));
        }
        if let Some(menu) = self.tree.get_mut::<MenuButton>(self.ids.context) {
            menu.open_at(items);
            self.wants_focus = Some(self.ids.context);
        }
    }

    fn copy_settings(&mut self, item: usize) {
        let Some((from, to)) = self.copying.take() else {
            return;
        };
        let Some(&to) = to.get(item) else { return };
        let count = self.doc.copy_settings(from, to);
        let songs = match count {
            0 => return,
            1 => "1 song".to_owned(),
            count => format!("{count} songs"),
        };
        let undo = shortcut('z', false);
        self.news = Some(format!(
            "Copied the settings to {songs}. Press {undo} to undo."
        ));
    }

    /// What an action on the cards asks for. Returns whether it was about them.
    fn act_on_cards(&mut self, id: WidgetId, action: &Action) -> bool {
        let chosen = self.chosen.and_then(|id| self.doc.song(id)).cloned();
        let Some(song) = chosen else { return false };
        let followed = self
            .with_cards(|tree, cards| cards.follow(tree, id, action, &song))
            .flatten();
        let Some(followed) = followed else {
            return false;
        };
        if let Some(new) = followed.song {
            let joins = followed.gesture.is_some() && followed.gesture == self.gesture;
            if self.doc.edit(new, joins) {
                self.gesture = followed.gesture;
                self.quiet = Some(Instant::now() + QUIET);
                self.news = None;
            }
        }
        if followed.focus.is_some() {
            self.wants_focus = followed.focus;
        }
        true
    }

    fn command_key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        let Key::Character(key) = key else {
            return false;
        };
        if !modifiers.command {
            return false;
        }
        // The key with `+` on it also has `=`.
        let key = if key == '+' { '=' } else { key };
        // Shift only tells Undo and Redo apart.
        let shift = modifiers.shift && key == 'z';
        let choice = self
            .choices()
            .into_iter()
            .find(|choice| choice.key() == Some((key, shift)));
        choice.is_some_and(|choice| self.choose(choice))
    }

    fn act(&mut self, id: WidgetId, action: Action) {
        if self.act_on_cards(id, &action) {
            return;
        }
        match action {
            Action::Pressed if id == self.ids.export => match &self.export {
                Some(export) => export.cancel(),
                None => {
                    self.choose(Choice::Export);
                }
            },
            Action::Pressed if id == self.ids.panel => self.wants_folder = true,
            Action::Closed if id == self.ids.panel => self.close_panel(),
            Action::Pressed if id == self.ids.open_in_echea => self.open_in_echea(),
            Action::Pressed if id == self.ids.reveal => {
                self.wants_reveal = self.exported.as_ref().map(|(_, folder)| folder.clone());
            }
            Action::Chosen(item) if id == self.ids.context => self.copy_settings(item),
            Action::Chosen(item) if id == self.ids.name => {
                if let Some(choice) = self.choices().get(item) {
                    self.choose(*choice);
                }
            }
            Action::Selected(index) if id == self.ids.compare => {
                self.set_finished(index == FINISHED);
            }
            Action::Selected(index) if id == self.ids.aim => {
                if let Some(aim) = Aim::ALL.get(index) {
                    self.news = None;
                    self.doc.set_aim(*aim);
                }
            }
            Action::Pressed if id == self.ids.equally => {
                self.equally = !self.equally;
                if let Some(check) = self.tree.get_mut::<Check>(self.ids.equally) {
                    check.on = self.equally;
                }
            }
            Action::Pressed if id == self.ids.play => self.toggle_play(),
            Action::Pressed if id == self.ids.picture => {
                let picture = self.tree.get_mut::<Picture>(self.ids.picture);
                let at = picture.and_then(Picture::take_click);
                let seconds = self.seconds();
                if let (Some(at), true) = (at, self.player.loaded()) {
                    self.player.seek(f64::from(at) * seconds);
                    self.player.play();
                }
            }
            _ => {}
        }
    }

    fn ask_what_to_export(&mut self) {
        let songs = &self.doc.release().songs;
        let rows = songs
            .iter()
            .map(|song| Row {
                id: song.id,
                name: song.name.clone(),
                ticked: true,
            })
            .collect();
        let mut notes = Vec::new();
        let mut still_working = false;
        for song in songs {
            let name = &song.name;
            let known = self.known.get(&song.id);
            let current = self.current(song);
            match known.and_then(|known| known.problem.as_ref()) {
                Some(Unreadable::Missing) => notes.push(format!("“{name}” can't be found.")),
                Some(Unreadable::Because(_)) => notes.push(format!("“{name}” can't be read.")),
                None => match current {
                    Some(finished) if finished.held_db > cards::SQUASHED => {
                        notes.push(format!("“{name}” may sound squashed."));
                    }
                    Some(finished) if !finished.reached => {
                        notes.push(format!("“{name}” can't get that loud."));
                    }
                    Some(_) => {}
                    None => still_working = true,
                },
            }
        }
        if still_working {
            notes.push("Some songs are still being worked out. Exporting finishes them.".into());
        }
        if let Some(panel) = self.tree.get_mut::<Panel>(self.ids.panel) {
            panel.open(rows, notes);
        }
        self.asking = true;
        self.wants_focus = Some(self.ids.panel);
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.panel = Some(self.ids.panel);
        }
    }

    fn close_panel(&mut self) {
        self.asking = false;
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.panel = None;
        }
    }

    /// How the song came out, if that is still how it is set.
    fn current(&self, song: &Song) -> Option<Finished> {
        // It was worked out from an older mix than the one there is.
        if self.echea.result_is_old(song.id) {
            return None;
        }
        let worked_out = self.known.get(&song.id)?.worked_out.as_ref()?;
        let current =
            worked_out.aim == self.doc.release().aim && worked_out.settings == Settings::of(song);
        current.then_some(worked_out.finished)
    }

    /// Whether someone asked for a folder to export into since the last call.
    pub fn take_wants_folder(&mut self) -> bool {
        std::mem::take(&mut self.wants_folder)
    }

    /// The folder that someone asked to have shown, if they did since the last call.
    pub fn take_wants_reveal(&mut self) -> Option<PathBuf> {
        self.wants_reveal.take()
    }

    /// Writes the ticked songs into a new folder inside this one, as they are now. With no
    /// folder, the panel stays as it was.
    // Only a Mac has the dialog that gives it one.
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn export_to(&mut self, folder: Option<PathBuf>) {
        let Some(inside) = folder.filter(|_| self.asking && self.export.is_none()) else {
            return;
        };
        let rows = self.tree.get::<Panel>(self.ids.panel);
        let ticked: Vec<u64> = rows
            .into_iter()
            .flat_map(|panel| &panel.rows)
            .filter(|row| row.ticked)
            .map(|row| row.id)
            .collect();
        let release = self.doc.release();
        let songs = release
            .songs
            .iter()
            .enumerate()
            .filter(|(_, song)| ticked.contains(&song.id))
            .map(|(place, song)| {
                let found = self.echea.source(song).ok();
                let (from, saved) = found.map_or((None, None), |(path, saved)| (Some(path), saved));
                // A mix from Echea is held, so that a newer save cannot take it away.
                let held = saved
                    .and(from.as_deref())
                    .and_then(|mix| Held::new(mix).ok());
                let from = held.as_ref().map(|held| held.path().to_owned()).or(from);
                // A newer mix may be there that has not been looked at yet.
                let same = self.echea.is_as_read(song.id, saved);
                Wanted {
                    song: song.clone(),
                    from,
                    _held: held,
                    finished: self.current(song).filter(|_| same),
                    place,
                }
            })
            .collect();
        let request = Request {
            inside,
            name: release.name.clone(),
            aim: release.aim,
            count: release.songs.len(),
            songs,
        };
        match Export::start(request) {
            Ok(export) => {
                self.export = Some(export);
                self.news = None;
            }
            Err(error) => self.news = Some(format!("Couldn't export: {error}.")),
        }
        self.close_panel();
        self.refresh();
    }

    /// Takes in how an export is going. Returns whether that shows.
    fn follow_export(&mut self) -> bool {
        let Some(export) = &mut self.export else {
            return false;
        };
        let ended = export.take_result();
        let percent = ended.is_none().then(|| export.percent());
        if let Some(ended) = ended {
            self.export = None;
            let words = ended.words();
            self.exported = ended.folder.map(|folder| (words.clone(), folder));
            self.news = Some(words);
            self.refresh();
        }
        let button = self.tree.get_mut::<ExportButton>(self.ids.export);
        button.is_some_and(|button| std::mem::replace(&mut button.percent, percent) != percent)
    }

    /// How long the chosen song is.
    fn seconds(&self) -> f64 {
        let memory = self
            .in_memory
            .as_ref()
            .filter(|m| Some(m.id) == self.chosen);
        memory.map_or(0.0, |memory| {
            memory.sound.frames() as f64 / f64::from(crate::sound::RATE)
        })
    }

    /// Files are held over the window, or have left it. Returns whether that is a change.
    pub fn hover_files(&mut self, over: bool) -> bool {
        let drop_box = self.tree.get_mut::<DropBox>(self.ids.drop_box);
        let changed =
            drop_box.is_some_and(|drop_box| std::mem::replace(&mut drop_box.over, over) != over);
        if let Some(list) = self.tree.get_mut::<List>(self.ids.list) {
            list.over = over;
        }
        changed
    }

    /// Adds these files, and the sound files in these folders.
    pub fn drop_files(&mut self, paths: &[PathBuf]) {
        self.hover_files(false);
        if paths.is_empty() || self.asking {
            return;
        }
        let mut files = Vec::new();
        for path in paths {
            if path.is_dir() {
                let inside = fs::read_dir(path).into_iter().flatten().flatten();
                let mut inside: Vec<_> = inside
                    .map(|entry| entry.path())
                    .filter(|path| is_sound(path) && path.is_file())
                    .collect();
                inside.sort();
                files.extend(inside);
            } else if is_sound(path) {
                files.push(path.clone());
            }
        }
        let found = files.len();
        let added = self.doc.add(files);
        self.news = if found == 0 {
            Some("There are no sound files in that.".into())
        } else if added.len() < found {
            Some(format!(
                "A release can have {MOST_SONGS} songs. The rest were left out."
            ))
        } else {
            self.doc.take_problem()
        };
        self.follow_release();
    }

    /// Whether someone asked to choose files since the last call.
    pub fn take_wants_files(&mut self) -> bool {
        std::mem::take(&mut self.wants_files)
    }

    /// Does whatever is due: reading and sound. Returns whether to draw again.
    pub fn update(&mut self, now: Instant) -> bool {
        let mut redraw = self.follow_worker();
        redraw |= self.follow_export();
        redraw |= self.follow_echea(now);
        if self.quiet.take_if(|quiet| *quiet <= now).is_some() {
            self.schedule();
        }
        let rate = self.player.rate();
        let playing = self.player.playing();
        self.player.update();
        if self.player.rate() != rate {
            // The chosen song is made again for the new rate.
            self.given = None;
            self.schedule();
        }
        redraw |= playing != self.player.playing();
        self.refresh_words() | self.tree.update_help(now) | redraw
    }

    /// How long until [`update`](Self::update) has something to do.
    pub fn due(&self, now: Instant) -> Option<Duration> {
        let working = self.running.as_ref().map(|_| WORKING);
        let quiet = self.quiet.map(|quiet| quiet.saturating_duration_since(now));
        let exporting = self.export.as_ref().map(|_| WORKING);
        let look = self.echea.due(now);
        let all = [
            working,
            exporting,
            look,
            quiet,
            self.player.wake(),
            self.tree.help_due(now),
        ];
        all.into_iter().flatten().min()
    }

    /// Stops playing.
    pub fn shutdown(&mut self) {
        // Dropped, which cancels it and waits, so that no unfinished file is left.
        self.export = None;
        self.drop_unused_mixes();
        self.worker.stop();
        self.player.shutdown();
    }

    /// Brings every part of the window up to date.
    fn refresh(&mut self) {
        let release = self.doc.release();
        let lines: Vec<_> = release
            .songs
            .iter()
            .map(|song| {
                let known = self.known.get(&song.id);
                let loudness = known
                    .and_then(|known| known.worked_out.as_ref())
                    .filter(|worked_out| worked_out.aim == release.aim)
                    .and_then(|worked_out| worked_out.finished.loudness);
                let from = match &song.from {
                    Source::File(path) => path.file_name().map_or_else(
                        || path.to_string_lossy().into_owned(),
                        |name| name.to_string_lossy().into_owned(),
                    ),
                    Source::Echea { .. } => self.echea.line(song.id),
                };
                Line {
                    id: song.id,
                    name: song.name.clone(),
                    from,
                    loudness: loudness.map_or_else(|| "–".into(), number),
                }
            })
            .collect();
        let empty = release.songs.is_empty();
        let aim = Aim::ALL.iter().position(|aim| *aim == release.aim);
        let name = release.name.clone();
        let chosen = self.chosen;
        if let Some(list) = self.tree.get_mut::<List>(self.ids.list) {
            list.show(lines, chosen);
        }
        if let Some(tabs) = self.tree.get_mut::<Tabs>(self.ids.aim) {
            tabs.select(aim.unwrap_or(1));
        }
        if let Some(button) = self.tree.get_mut::<ExportButton>(self.ids.export) {
            button.faint = empty && button.percent.is_none();
        }
        let items = self.menu_items();
        if let Some(menu) = self.tree.get_mut::<MenuButton>(self.ids.name) {
            if menu.shown()[0] != name {
                menu.set_label(name);
            }
            if menu.items() != items {
                menu.set_items(items);
            }
        }
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.empty = empty;
        }
        self.refresh_cards();
        self.refresh_words();
    }

    /// Makes the four cards agree with the chosen song.
    fn refresh_cards(&mut self) {
        let Some(id) = self.chosen else { return };
        let Some(song) = self.doc.song(id).cloned() else {
            return;
        };
        let songs = &self.doc.release().songs;
        let tones: Vec<&[f32; BANDS]> = songs
            .iter()
            .filter(|other| other.id != id)
            .filter_map(|other| self.known.get(&other.id)?.tone.as_ref())
            .collect();
        let others = (!tones.is_empty()).then(|| {
            std::array::from_fn(|band| {
                tones.iter().map(|tone| tone[band]).sum::<f32>() / tones.len() as f32
            })
        });
        let known = self.known.get(&id);
        let worked_out = known.and_then(|known| known.worked_out.as_ref());
        let (trim_db, louder_db) = gains(&song, worked_out);
        let shown = cards::Known {
            evens: worked_out.and_then(|worked_out| worked_out.evens),
            turned: worked_out.map(|_| trim_db + louder_db),
            held: worked_out.map_or(0.0, |worked_out| worked_out.finished.held_db),
            tone: known.and_then(|known| known.tone),
            others,
        };
        self.with_cards(|tree, cards| cards.show(tree, &song, shown));
    }

    /// The items of the menu on the release's name.
    fn menu_items(&self) -> Vec<MenuItem> {
        let choices = self.choices();
        choices
            .into_iter()
            .map(|choice| {
                let label = self.label(choice);
                let label = match choice {
                    Choice::Open(_) => format!("Open “{label}”"),
                    _ => label,
                };
                let mut item = MenuItem::new(label).ticked(choice == Choice::Theme(self.theme()));
                if let Some((key, shift)) = choice.key() {
                    item = item.shortcut(shortcut(key, shift));
                }
                if matches!(
                    choice,
                    Choice::Undo | Choice::Theme(Theme::Charcoal) | Choice::ZoomIn
                ) {
                    item = item.line_above();
                }
                if !self.can(choice) {
                    item = item.disabled();
                }
                item
            })
            .collect()
    }

    /// What changes while a song plays or is worked on. Returns whether any of it did.
    fn refresh_words(&mut self) -> bool {
        let aim = self.doc.release().aim;
        let song = self.chosen.and_then(|id| self.doc.song(id));
        let known = self.chosen.and_then(|id| self.known.get(&id));
        let worked_out = known.and_then(|known| known.worked_out.as_ref());
        let seconds = self.seconds();
        let position = self.player.position().min(seconds);
        let words = Words {
            song: song.map_or_else(String::new, |song| song.name.clone()),
            time: if seconds > 0.0 {
                format!("{} / {}", clock(position), clock(seconds))
            } else {
                String::new()
            },
            readings: readings(known, worked_out),
            aim: match aim {
                Aim::Gentle => "−16 LUFS: keeps the most life.",
                Aim::Balanced => "−14 LUFS: suits most streaming.",
                Aim::Loud => "−11 LUFS: dense and close.",
            }
            .into(),
            status: self.status(),
        };
        let at = (position / seconds) as f32;
        let at = (seconds > 0.0).then_some(at);
        let original = known.map(|known| known.picture.clone()).unwrap_or_default();
        let finished = worked_out.map(|w| w.picture.clone()).unwrap_or_default();
        let held = worked_out.map(|w| w.held.clone()).unwrap_or_default();
        let playing = self.player.playing();
        let loaded = self.player.loaded();
        let mut changed = false;
        if let Some(picture) = self.tree.get_mut::<Picture>(self.ids.picture) {
            changed |=
                picture.at != at || picture.original != original || picture.finished != finished;
            picture.at = at;
            picture.original = original;
            picture.finished = finished;
            picture.held = held;
        }
        if let Some(play) = self.tree.get_mut::<PlayButton>(self.ids.play) {
            changed |= (play.playing, play.faint) != (playing, !loaded);
            (play.playing, play.faint) = (playing, !loaded);
        }
        let reveal = self
            .exported
            .as_ref()
            .is_some_and(|(said, _)| *said == words.status);
        let reveal = reveal.then_some(self.ids.reveal);
        let echea = self
            .chosen
            .and_then(|id| self.doc.song(id))
            .and_then(mix_of)
            .map(|_| self.ids.open_in_echea);
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            changed |= std::mem::replace(&mut layout.open_in_echea, echea) != echea;
            changed |= std::mem::replace(&mut layout.reveal, reveal) != reveal;
            changed |= layout.words != words;
            layout.words = words;
        }
        changed
    }

    /// One sentence on what to do next, or on what is wrong.
    fn status(&self) -> String {
        if let Some(problem) = self.player.problem() {
            return problem.into();
        }
        if let Some(news) = &self.news {
            return news.clone();
        }
        let Some((id, song)) = self.chosen.and_then(|id| Some((id, self.doc.song(id)?))) else {
            return String::new();
        };
        let name = &song.name;
        let known = self.known.get(&id);
        match known.and_then(|known| known.problem.as_ref()) {
            Some(Unreadable::Missing) => {
                return format!("“{name}” can't be found. Put it back, or remove it here.");
            }
            Some(Unreadable::Because(why)) => return format!("Couldn't read “{name}”: {why}"),
            None => {}
        }
        if self.needs_reading(id) {
            return format!("Reading “{name}”…");
        }
        if self.needs_working_out(id) {
            return format!("Working out “{name}”…");
        }
        let finished = known.and_then(|known| known.worked_out.as_ref());
        match finished.map(|worked_out| worked_out.finished) {
            Some(finished) if finished.held_db > cards::SQUASHED => {
                "This may sound squashed. Try a gentler aim.".into()
            }
            Some(finished) if !finished.reached => "This song can't get that loud.".into(),
            _ => "Press Space to play, and B to compare.".into(),
        }
    }

    /// Whether a press here should move the window, as a press of a title bar does.
    pub fn moves_window(&self, point: [f32; 2]) -> bool {
        point[1] < BAR_HEIGHT
            && self.tree.popup().is_none()
            && self.tree.hit_test(point) == Some(self.tree.root())
    }

    pub fn pointer_shape(&self) -> PointerShape {
        self.tree.pointer_shape()
    }

    /// Whether something is moving, so that another frame is needed after the one at
    /// this time.
    pub fn is_moving(&self, now: Instant) -> bool {
        self.player.playing() || self.tree.is_moving(now)
    }
}

/// Taking the keyboard needs one, and uses none.
struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read(&mut self) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn write(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

fn services_of<'a>(text: &'a mut TextSystem, clipboard: &'a mut dyn Clipboard) -> Services<'a> {
    Services { text, clipboard }
}

/// The id of the mix that Echea makes for this song.
fn mix_of(song: &Song) -> Option<String> {
    match &song.from {
        Source::Echea { id, .. } => Some(id.clone()),
        Source::File(_) => None,
    }
}

fn is_sound(path: &Path) -> bool {
    let ending = path.extension().and_then(|ending| ending.to_str());
    ending.is_some_and(|ending| {
        let ending = ending.to_ascii_lowercase();
        fq_media::EXTENSIONS.contains(&ending.as_str())
    })
}

/// The names and values of the line below the picture.
fn readings(known: Option<&Known>, worked_out: Option<&WorkedOut>) -> Vec<(String, String)> {
    let (Some(known), Some(worked_out)) = (known, worked_out) else {
        return Vec::new();
    };
    let finished = worked_out.finished;
    let lufs = |loudness: Option<f32>| loudness.map_or_else(|| "–".into(), number);
    let peak = if finished.peak_db.is_finite() {
        format!("{} dB", number(finished.peak_db))
    } else {
        "–".into()
    };
    vec![
        (
            "Loudness".into(),
            format!(
                "{} → {} LUFS",
                lufs(known.loudness),
                lufs(finished.loudness)
            ),
        ),
        ("Highest peak".into(), peak),
        (
            "Held back".into(),
            format!("up to {} dB", number(finished.held_db)),
        ),
    ]
}

/// With one figure after the point, and a true minus sign.
fn number(value: f32) -> String {
    // Adding 0 turns "-0.0" into "0.0".
    let rounded = (value * 10.0).round() / 10.0 + 0.0;
    format!("{rounded:.1}").replace('-', "−")
}

/// Such as "1:07".
fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

/// Such as "⌘Z".
fn shortcut(key: char, shift: bool) -> String {
    let (command, shifted) = if cfg!(target_os = "macos") {
        ("⌘", "⇧")
    } else {
        ("Ctrl+", "Shift+")
    };
    let shifted = if shift { shifted } else { "" };
    format!("{shifted}{command}{}", key.to_ascii_uppercase())
}
