//! What the window shows and does: the top bar, the list of recordings, the map over a
//! piano, the chosen recording and the status line. None of it knows about the window, so all
//! of it can be tested anywhere.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

use fq_engine::{live::LiveSender, player::LiveKey};
use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle, TextSystem};
use fq_platform::midi::{MidiError, MidiInput};
use fq_shell::{
    midi::{self, Keyboards},
    theme_file,
    zoom::Zoom,
};
use fq_ui::{
    accesskit,
    button::Button,
    look::{self, Theme},
    menu::{MenuButton, MenuItem},
    piano::name,
    slider::Slider,
    text_field::TextField,
    tree::{
        Action, Clipboard, Event, Key, LayoutCtx, Modifiers, Motion, PaintCtx, PointerShape,
        Services, Size, Tree, Widget, WidgetId,
    },
};

use crate::{
    instrument::{
        Change, Entry, Evened, Instrument, Item, LOUD, MOST_GAIN, MOST_TUNING, Row, SOFT,
    },
    loader::{Loader, News},
    player::{Output, Player},
    project::{Kept, Project, Saved},
    publish::Publication,
};
use choosing::Pick;
use detail::{Detail, Facts, Wave};
use keys::{Keys, Press, Range};
use list::{Line, List};
use map::{Block, Map};

mod choosing;
mod detail;
mod keys;
mod list;
mod map;
#[cfg(test)]
mod tests;

/// Any smaller, and the screen would be cramped.
pub const SMALLEST_WINDOW: (f32, f32) = (900.0, 620.0);
/// The top bar, which is also the window's title bar.
pub const BAR_HEIGHT: f32 = 52.0;
const STATUS_HEIGHT: f32 = 28.0;
/// Between the sides of the window and what is nearest to them in the top bar.
const BAR_MARGIN: f32 = 14.0;
const STATUS_MARGIN: f32 = 20.0;
const LINE: f32 = 1.0;
const LIST_WIDTH: f32 = 236.0;
/// Between the left of the map and its first key, which the piano below shares.
const KEYS_LEFT: f32 = 56.0;
const KEYS_RIGHT: f32 = 16.0;
const KEYS_HEIGHT: f32 = 92.0;
/// Between the piano and the chosen recording.
const KEYS_GAP: f32 = 14.0;
const DETAIL_HEIGHT: f32 = 186.0;
/// The bar above the map.
const TOOLS_HEIGHT: f32 = 40.0;
const TOOLS_MARGIN: f32 = 12.0;

const HEADING: &str = "Drop your recordings here";
const HEADING_TEXT: TextStyle = TextStyle {
    size: 17.0,
    weight: 500.0,
};
const EXPLANATION: &str = "One sound in each file. It doesn't matter what they're called. Each is placed on the key that it was played at.";
/// The widest line of the explanation.
const EXPLANATION_WIDTH: f32 = 330.0;
/// Between the heading and the explanation.
const HEADING_GAP: f32 = 8.0;
/// Between the words and the sides of the box.
const BOX_PADDING: [f32; 2] = [72.0, 52.0];
const BOX_RADIUS: f32 = 12.0;
/// The length of each dash of the box's edge, and of each gap.
const DASH: [f32; 2] = [4.0, 3.0];

/// The note that `A` plays at first, C3.
const FIRST_LETTER: u8 = 48;
/// The highest that `A` can be moved to, which keeps every letter a note.
const LAST_LETTER: u8 = 108;
/// What 5 takes off how hard the letters play, and 6 adds.
const TOUCH_STEP: u8 = 20;
/// The live keys of the pointer on the piano and of a recording that was clicked. A letter
/// has the next ones, by its place.
const POINTER: LiveKey = LiveKey(0);
const CLICKED: LiveKey = LiveKey(1);
const LETTERS: u64 = 2;
/// A clicked recording is heard to its end, but no longer than this.
const LONGEST_HEARD: Duration = Duration::from_secs(10);
/// How soon a change is saved.
const SAVE_AFTER: Duration = Duration::from_millis(500);
/// What an instrument is called in lists until someone names it.
const NEW_NAME: &str = "New instrument";
/// The groups of Echea's list of instruments that it can join, and the first choice.
const GROUPS: [&str; 12] = [
    "Keys", "Organ", "Guitar", "Bass", "Strings", "Brass", "Woodwind", "Lead", "Pad", "Pluck",
    "Bells", "Effects",
];
const NAME_WIDTH: f32 = 220.0;
const BAR_GAP: f32 = 10.0;
/// How often to look for what was read.
const READING: Duration = Duration::from_millis(30);
/// The longest name that the status line shows, in characters.
const SHORT: usize = 40;

/// The colour of a note that is not certain.
fn warning(theme: Theme) -> Color {
    theme.track(3)
}

/// Something to do that the menus offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    NewInstrument,
    AddRecordings,
    Undo,
    Redo,
    Remove,
    RemoveFromEchea,
    Theme(Theme),
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

impl Choice {
    pub const ALL: [Self; 12] = [
        Self::NewInstrument,
        Self::AddRecordings,
        Self::RemoveFromEchea,
        Self::Undo,
        Self::Redo,
        Self::Remove,
        Self::Theme(Theme::Charcoal),
        Self::Theme(Theme::Black),
        Self::Theme(Theme::Light),
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomReset,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::NewInstrument => "New instrument",
            Self::AddRecordings => "Add recordings…",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Remove => "Remove recording",
            Self::RemoveFromEchea => "Remove from Echea",
            Self::Theme(theme) => theme.name(),
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
            Self::ZoomReset => "Actual size",
        }
    }

    /// The key that does it with Command, and whether with Shift too.
    pub fn key(self) -> Option<(char, bool)> {
        match self {
            Self::NewInstrument => Some(('n', false)),
            Self::AddRecordings => Some(('o', false)),
            Self::Undo => Some(('z', false)),
            Self::Redo => Some(('z', true)),
            Self::Remove | Self::RemoveFromEchea | Self::Theme(_) => None,
            Self::ZoomIn => Some(('=', false)),
            Self::ZoomOut => Some(('-', false)),
            Self::ZoomReset => Some(('0', false)),
        }
    }
}

/// What a letter of the computer's keyboard does, as in Echea.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Letter {
    /// Plays the note this many semitones above the first one.
    Note(u8),
    OctaveDown,
    OctaveUp,
    Softer,
    Harder,
}

/// What is being read from one drop.
#[derive(Default)]
struct Batch {
    total: usize,
    items: Vec<Arc<Item>>,
    /// The name of each file that was refused, and why.
    refused: Vec<(String, String)>,
    /// What was kept from before.
    restored: Vec<(Arc<Item>, Kept)>,
    lost: Vec<Kept>,
    /// The names of those that could not be copied.
    not_kept: Vec<String>,
}

struct Ids {
    title: WidgetId,
    group: WidgetId,
    menu: WidgetId,
    add: WidgetId,
    drop_box: WidgetId,
    list: WidgetId,
    map: WidgetId,
    keys: WidgetId,
    detail: WidgetId,
    even: WidgetId,
    wave: WidgetId,
    down: WidgetId,
    up: WidgetId,
    yes: WidgetId,
    soft: WidgetId,
    loud: WidgetId,
    tuning: WidgetId,
    loudness: WidgetId,
}

/// The whole window's content, and the choices that are remembered.
pub struct Screen {
    tree: Tree,
    ids: Ids,
    folder: Option<PathBuf>,
    zoom: Zoom,
    instrument: Instrument,
    loader: Loader,
    batch: Batch,
    player: Player,
    keyboards: Keyboards,
    chosen: Option<u64>,
    /// The note that `A` plays, and how hard the letters play.
    first: u8,
    touch: u8,
    /// The notes that letters and the pointer hold: their key, pitch and velocity.
    held: Vec<(LiveKey, u8, u8)>,
    /// When the recording that was clicked has been heard.
    clicked_until: Option<Instant>,
    /// Someone asked to choose files, until the window does that.
    wants_files: bool,
    /// What the status line says about the recordings.
    news: String,
    /// The button is down, so what changes joins one step.
    pressed: bool,
    /// Something was dragged, and is to be heard when it is let go.
    hear: bool,
    /// Where this instrument is kept. `None` if the app keeps nothing.
    project: Option<Project>,
    /// The folder of packs that Echea reads. `None` if the app adds nothing.
    library: Option<PathBuf>,
    /// The other instruments that are kept, by their ids and names.
    others: Vec<(String, String)>,
    /// The instrument is in the folder of packs.
    published: bool,
    /// News of the instrument being added to Echea.
    publishing: Option<Receiver<Result<(), String>>>,
    /// The name field has yet to get the name of the instrument that was opened.
    name_changed: bool,
    name: String,
    group: String,
    /// What was kept and cannot be read now, so that saving does not forget it.
    lost: Vec<Kept>,
    /// What is on the disk is still being read, so nothing is saved over it.
    restoring: bool,
    /// The instrument as it was last saved, and when it is to be saved again.
    saved: Option<Saved>,
    save_at: Option<Instant>,
}

impl Screen {
    /// `folder` is where the app keeps its own files, if it may.
    pub fn new(folder: Option<&Path>, output: Box<dyn Output>) -> Self {
        let mut tree = Tree::new(Layout::default());
        tree.set_theme(theme_file::load(folder));
        let root = tree.root();
        let title = tree.add(
            root,
            TextField::new("Name of the instrument", NEW_NAME).bare(),
        );
        let groups = GROUPS.map(MenuItem::new).into();
        let group = tree.add(root, MenuButton::choice("Group", groups, Some(0)));
        let menu = tree.add(root, MenuButton::new("Instrument", Vec::new()));
        // It becomes the main button once there is something to add.
        let add = tree.add(root, Button::new("Add to Echea"));
        let ids = Ids {
            title,
            group,
            menu,
            add,
            drop_box: tree.add(root, DropBox::default()),
            list: tree.add(root, List::default()),
            map: tree.add(root, Map::default()),
            keys: tree.add(root, Keys::default()),
            detail: tree.add(root, Detail::default()),
            even: tree.add(root, Button::new("Even out the loudness")),
            wave: tree.add(root, Wave::default()),
            down: tree.add(root, Button::new("−").named("Note down").width(30.0)),
            up: tree.add(root, Button::new("+").named("Note up").width(30.0)),
            yes: tree.add(root, Button::new("Yes, that's it")),
            soft: tree.add(root, Button::new("Soft").width(56.0)),
            loud: tree.add(root, Button::new("Loud").width(56.0)),
            tuning: tree.add(
                root,
                Slider::new("Tuning", " cents", tuning_range(), 1.0, 0.0)
                    .bare()
                    .centered(),
            ),
            loudness: tree.add(
                root,
                Slider::new("Loudness", " dB", gain_range(), 0.5, 0.0)
                    .bare()
                    .centered(),
            ),
        };
        let mut screen = Self {
            tree,
            ids,
            folder: folder.map(Path::to_owned),
            zoom: Zoom::load(folder, SMALLEST_WINDOW),
            instrument: Instrument::default(),
            loader: Loader::default(),
            batch: Batch::default(),
            player: Player::new(output),
            keyboards: Keyboards::for_app("the instrument maker"),
            chosen: None,
            first: FIRST_LETTER,
            touch: LOUD,
            held: Vec::new(),
            clicked_until: None,
            wants_files: false,
            news: String::new(),
            pressed: false,
            hear: false,
            project: None,
            library: None,
            others: Vec::new(),
            published: false,
            publishing: None,
            name_changed: false,
            name: String::new(),
            group: GROUPS[0].into(),
            lost: Vec::new(),
            restoring: false,
            saved: None,
            save_at: None,
        };
        if let Some(folder) = folder {
            screen.open(Project::last(folder));
        }
        screen.refresh();
        screen
    }

    /// Where Echea looks for instruments that are added.
    pub fn set_library(&mut self, folder: PathBuf) {
        self.library = Some(folder);
        self.look_for_others();
        self.look_at_library();
        self.refresh();
    }

    fn look_at_library(&mut self) {
        self.published = match (&self.library, &self.project) {
            (Some(library), Some(project)) => library.join(&project.id).is_dir(),
            _ => false,
        };
    }

    /// Something is under way for this instrument, which has to finish before another
    /// takes its place.
    pub fn is_busy(&self) -> bool {
        self.loader.is_busy() || self.publishing.is_some()
    }

    /// The names of the other instruments that are kept, for the menus.
    pub fn others(&self) -> impl Iterator<Item = &str> {
        self.others.iter().map(|(_, name)| {
            if name.is_empty() {
                NEW_NAME
            } else {
                name.as_str()
            }
        })
    }

    pub fn theme(&self) -> Theme {
        self.tree.theme()
    }

    /// The size to draw at in a window of this many of the system's points.
    pub fn zoom_for(&mut self, window: Size) -> f32 {
        let before = self.zoom.now();
        let now = self.zoom.fit(window);
        if before != now {
            self.show_choices();
        }
        now
    }

    /// Whether the choice would change anything now.
    pub fn can(&self, choice: Choice) -> bool {
        match choice {
            Choice::NewInstrument => {
                self.project.is_some()
                    && (!self.instrument.is_empty() || self.published)
                    && !self.is_busy()
            }
            Choice::RemoveFromEchea => self.published && self.publishing.is_none(),
            // Only a Mac has the dialog to choose them with.
            Choice::AddRecordings => cfg!(target_os = "macos"),
            Choice::Undo => self.instrument.can_undo(),
            Choice::Redo => self.instrument.can_redo(),
            Choice::Remove => self.chosen.is_some(),
            Choice::Theme(_) => true,
            Choice::ZoomIn => self.zoom.can_go_closer(),
            Choice::ZoomOut => self.zoom.can_go_further(),
            Choice::ZoomReset => !self.zoom.is_usual(),
        }
    }

    /// Does it, and remembers it. Returns whether anything changed.
    pub fn choose(&mut self, choice: Choice) -> bool {
        let changed = match choice {
            Choice::NewInstrument => self.can(choice) && self.new_instrument(),
            Choice::RemoveFromEchea => self.can(choice) && self.remove_from_echea(),
            Choice::AddRecordings => {
                self.wants_files = self.can(choice);
                false
            }
            Choice::Undo => self.instrument.undo() && self.changed(),
            Choice::Redo => self.instrument.redo() && self.changed(),
            Choice::Remove => self.remove(),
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
        if changed {
            self.show_choices();
        }
        changed
    }

    /// Ticks the theme in the name's menu, and makes faint what would do nothing.
    fn show_choices(&mut self) {
        let items = Choice::ALL.into_iter().map(|choice| {
            let mut item =
                MenuItem::new(choice.name()).ticked(choice == Choice::Theme(self.theme()));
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
        });
        // The others can be opened from the same menu.
        let others = self.others().enumerate().map(|(i, name)| {
            let item = MenuItem::new(format!("Open “{}”", short(name)));
            let item = if i == 0 { item.line_above() } else { item };
            if self.is_busy() {
                item.disabled()
            } else {
                item
            }
        });
        let items = items.chain(others).collect();
        if let Some(menu) = self.tree.get_mut::<MenuButton>(self.ids.menu) {
            menu.set_items(items);
        }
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
        if std::mem::take(&mut self.name_changed) {
            let mut clipboard = NoClipboard;
            let mut services = Services {
                text,
                clipboard: &mut clipboard,
            };
            let name = &self.name;
            let field = self.ids.title;
            self.tree
                .change::<TextField>(field, &mut services, |field, ctx| {
                    field.set_text(name, ctx);
                });
        }
        self.tree.layout(size, text);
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
        if matches!(event, Event::PointerDown { .. } | Event::KeyDown { .. }) {
            // Someone may play at any moment.
            self.player.stay_ready();
        }
        if matches!(event, Event::PointerDown { .. }) {
            self.pressed = true;
            self.instrument.end_step();
        }
        let mut services = Services { text, clipboard };
        let outcome = self.tree.event(event, &mut services);
        let mut redraw = outcome.redraw;
        for (id, action) in outcome.actions {
            redraw |= self.follow(id, action);
        }
        if let Event::PointerDown {
            point, clicks: 2, ..
        } = *event
            && self.tree.hit_test(point) == Some(self.ids.tuning)
        {
            // A double click puts back what was found, and drags no further.
            redraw |= self.change(Change::Tuning(0.0));
            let mut services = Services { text, clipboard };
            self.tree.event(&Event::PointerCancel, &mut services);
        }
        if matches!(event, Event::PointerUp { .. } | Event::PointerCancel) {
            self.pressed = false;
            self.instrument.end_step();
            if std::mem::take(&mut self.hear) {
                self.hear_chosen();
                redraw = true;
            }
        }
        if !outcome.used
            && let Event::KeyDown { key, modifiers, .. } = *event
        {
            redraw |= self.shortcut_key(key, modifiers);
        }
        redraw |= self.take_picks();
        redraw |= self.take_presses();
        redraw
    }

    /// Does what a control asked for.
    fn follow(&mut self, id: WidgetId, action: Action) -> bool {
        let ids = &self.ids;
        let chosen = self.chosen.and_then(|id| self.instrument.row(id));
        let placed = chosen.map(|row| (row.placed.key, row.placed.soft));
        let change = match action {
            Action::Chosen(item) if id == ids.menu => return self.choose_item(item),
            Action::Chosen(item) if id == ids.group => return self.choose_group(item),
            Action::TextChanged if id == ids.title => {
                if let Some(field) = self.tree.get::<TextField>(self.ids.title) {
                    field.text().clone_into(&mut self.name);
                }
                return true;
            }
            Action::Pressed if id == ids.add => return self.add_to_echea(),
            Action::Pressed if id == ids.even => return self.even_out(),
            Action::Pressed if id == ids.down => {
                placed.map(|(key, _)| Change::Key(key.saturating_sub(1)))
            }
            Action::Pressed if id == ids.up => {
                placed.map(|(key, _)| Change::Key(key.saturating_add(1)))
            }
            Action::Pressed if id == ids.yes => Some(Change::Confirm),
            Action::Pressed if id == ids.soft => Some(Change::Soft(true)),
            Action::Pressed if id == ids.loud => Some(Change::Soft(false)),
            Action::ValueChanged(value) if id == ids.tuning => Some(Change::Tuning(value as f32)),
            Action::ValueChanged(value) if id == ids.loudness => Some(Change::Gain(value as f32)),
            Action::PointMoved(edge, [place, _]) if id == ids.wave => {
                chosen.map(|row| trim(row, edge, f64::from(place) * row.item.frames as f64))
            }
            Action::PointStepped(edge, [step, _]) if id == ids.wave => chosen.map(|row| {
                // A hundredth of a second.
                let step = f64::from(row.item.sample_rate) / 100.0 * f64::from(step);
                let from = [row.cut.start, row.cut.end][edge.min(1)];
                trim(row, edge, from as f64 + step)
            }),
            _ => None,
        };
        change.is_some_and(|change| self.change(change))
    }

    /// The group of Echea's list that the instrument joins.
    fn choose_group(&mut self, place: usize) -> bool {
        if let Some(group) = GROUPS.get(place) {
            self.group = (*group).into();
        }
        true
    }

    /// Does what the item of the instrument menu at this place says.
    pub fn choose_item(&mut self, item: usize) -> bool {
        if let Some(choice) = Choice::ALL.get(item) {
            return self.choose(*choice);
        }
        let other = self.others.get(item - Choice::ALL.len());
        let folder = self.folder.as_deref();
        let project = other.and_then(|(id, _)| Project::open(folder?, id));
        let Some(project) = project else { return false };
        if self.is_busy() {
            self.news = "Wait until this instrument has been read and added.".into();
            self.refresh();
            return true;
        }
        self.save();
        self.open(project);
        self.refresh();
        true
    }

    /// Puts this instrument away, and starts on another.
    fn new_instrument(&mut self) -> bool {
        self.save();
        let Some(folder) = &self.folder else {
            return false;
        };
        let project = Project::new(folder);
        self.open(project);
        self.news = String::new();
        self.refresh();
        true
    }

    fn add_to_echea(&mut self) -> bool {
        if self.publishing.is_some() || self.restoring {
            return false;
        }
        // What is in Echea is kept here, so that it can be changed and taken out.
        self.save();
        let (Some(library), Some(project)) = (&self.library, &self.project) else {
            return false;
        };
        // In the order that the engine gets them here too.
        let publication = Publication::new(
            library,
            &project.id,
            &self.name,
            &self.group,
            self.instrument.playing_rows(),
        );
        match publication {
            Ok(publication) => {
                self.publishing = Some(publication.start());
                self.news = "Adding to Echea…".into();
            }
            Err(why) => self.news = why,
        }
        self.refresh();
        true
    }

    /// Takes in how adding to Echea went. Returns whether there was news.
    fn follow_publishing(&mut self) -> bool {
        let Some(result) = &self.publishing else {
            return false;
        };
        let result = match result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("It could not be added.".into()),
        };
        self.publishing = None;
        self.news = match result {
            Ok(()) => format!(
                "Added to Echea. “{}” is in the Instruments list, under {}. Press the button \
                 again after a change to update it.",
                short(self.name.trim()),
                self.group
            ),
            Err(why) => why,
        };
        self.look_at_library();
        self.refresh();
        true
    }

    fn remove_from_echea(&mut self) -> bool {
        let (Some(library), Some(project)) = (&self.library, &self.project) else {
            return false;
        };
        // This waits only if Echea is adding a pack just now.
        self.news = match fq_format::pack::while_unchanged(library, || ()) {
            None => "Echea is changing its sound packs. Try again in a moment.".into(),
            Some(()) => match fq_format::pack::remove(library, &project.id) {
                Ok(()) => "Removed from Echea. Songs that use it keep the sound they have.".into(),
                Err(error) => format!("It could not be removed: {error}."),
            },
        };
        self.look_at_library();
        self.refresh();
        true
    }

    /// Changes the chosen recording, and lets it be heard.
    fn change(&mut self, change: Change) -> bool {
        let Some(id) = self.chosen else { return false };
        let drags = self.pressed && matches!(change, Change::Tuning(_) | Change::Gain(_));
        let changed = if drags {
            self.instrument.change_joined(id, change)
        } else {
            self.instrument.change(id, change)
        };
        if changed {
            self.edited();
            if drags {
                self.hear = true;
            } else {
                self.hear_chosen();
            }
        }
        changed
    }

    /// A recording is other than it was.
    fn edited(&mut self) {
        self.give_player();
        self.news = self.summary();
        self.refresh();
    }

    fn hear_chosen(&mut self) {
        if let Some(id) = self.chosen {
            self.pick(id);
        }
    }

    fn even_out(&mut self) -> bool {
        let evened = self.instrument.even_out();
        self.edited();
        self.news = match evened {
            Evened::All => "The lines on the map are level now. Soft notes are still softer \
                            than loud ones."
                .into(),
            Evened::Limited => {
                format!("Evened out as far as {MOST_GAIN} dB allows. Some are still further apart.")
            }
            Evened::Nothing => "The recordings are level already.".into(),
        };
        true
    }

    /// A key that no widget used.
    fn shortcut_key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        match key {
            Key::Delete | Key::Backspace => self.choose(Choice::Remove),
            Key::Character(key) if modifiers.command => {
                // The key with `+` on it also has `=`.
                let key = if key == '+' { '=' } else { key };
                // Shift only tells Undo and Redo apart.
                let shift = modifiers.shift && key == 'z';
                let choice = Choice::ALL
                    .into_iter()
                    .find(|c| c.key() == Some((key, shift)));
                choice.is_some_and(|choice| self.choose(choice))
            }
            _ => false,
        }
    }

    /// Chooses and plays what was clicked in the list or the map.
    fn take_picks(&mut self) -> bool {
        let mut picks = Vec::new();
        if let Some(list) = self.tree.get_mut::<List>(self.ids.list) {
            picks.extend(list.take_picks());
        }
        if let Some(map) = self.tree.get_mut::<Map>(self.ids.map) {
            picks.extend(map.take_picks());
        }
        let any = !picks.is_empty();
        for Pick::Play(id) in picks {
            self.pick(id);
        }
        any
    }

    /// Plays what the pointer did on the piano.
    fn take_presses(&mut self) -> bool {
        let keys = self.tree.get_mut::<Keys>(self.ids.keys);
        let presses = keys.map(Keys::take_presses).unwrap_or_default();
        let any = !presses.is_empty();
        for press in presses {
            self.release(POINTER);
            if let Press::Down { pitch, soft } = press {
                self.start(POINTER, pitch, if soft { SOFT } else { LOUD });
            }
        }
        if any {
            self.show_lit();
        }
        any
    }

    fn pick(&mut self, id: u64) {
        let Some(row) = self.instrument.row(id).cloned() else {
            return;
        };
        self.chosen = Some(id);
        let note = name(row.placed.key);
        self.news = if row.placed.sure {
            let strength = if row.placed.soft { "soft" } else { "loud" };
            format!("{note}, {strength}.")
        } else {
            format!("This sounds like {note}, but it isn't certain. Compare it with a key.")
        };
        self.release(CLICKED);
        // Of several at this key and strength, this one then plays, here and in Echea. Only a
        // choice by the user does that, not what the window chooses by itself.
        self.instrument.prefer(id);
        self.give_player();
        let velocity = if row.placed.soft { SOFT } else { LOUD };
        self.start(CLICKED, row.placed.key, velocity);
        let seconds = row.cut.frames() as f64 / f64::from(row.item.sample_rate.max(1));
        let length = Duration::from_secs_f64(seconds).min(LONGEST_HEARD);
        self.clicked_until = Some(Instant::now() + length);
        self.refresh();
    }

    fn start(&mut self, key: LiveKey, pitch: u8, velocity: u8) {
        if !self.instrument.is_empty() {
            self.held.push((key, pitch, velocity));
            self.player.start(key, pitch, velocity);
        }
    }

    fn release(&mut self, key: LiveKey) {
        let before = self.held.len();
        self.held.retain(|(held, ..)| *held != key);
        if self.held.len() < before {
            self.player.end(key);
        }
        if key == CLICKED {
            self.clicked_until = None;
        }
    }

    /// A letter went down or came up. Returns whether to draw again.
    pub fn letter(&mut self, letter: Letter, down: bool) -> bool {
        // Typing a name plays nothing.
        if down && self.tree.takes_text() {
            return false;
        }
        match letter {
            Letter::Note(semitones) => {
                let key = LiveKey(LETTERS + u64::from(semitones));
                // It may have started in another octave.
                self.release(key);
                if down {
                    self.start(key, self.first.saturating_add(semitones), self.touch);
                }
            }
            _ if !down => return false,
            Letter::OctaveDown => self.first = self.first.saturating_sub(12),
            Letter::OctaveUp => self.first = (self.first + 12).min(LAST_LETTER),
            Letter::Softer => {
                self.touch = self.touch.saturating_sub(TOUCH_STEP).max(TOUCH_STEP);
            }
            Letter::Harder => self.touch = (self.touch + TOUCH_STEP).min(127),
        }
        self.show_lit();
        true
    }

    /// Lets every note go that a letter or the pointer holds, because its release may never
    /// be heard of.
    pub fn release_all(&mut self) -> bool {
        let held: Vec<_> = self.held.iter().map(|(key, ..)| *key).collect();
        for key in &held {
            self.release(*key);
        }
        self.show_lit();
        !held.is_empty()
    }

    fn remove(&mut self) -> bool {
        let Some(id) = self.chosen else { return false };
        let rows = self.instrument.rows();
        let at = rows.iter().position(|row| row.item.id == id);
        let gone = at.and_then(|at| rows.get(at));
        let Some(gone) = gone.map(|row| short(&row.item.name)) else {
            return false;
        };
        if !self.instrument.remove(id) {
            return false;
        }
        // The next one, so that several can be removed one after another.
        let rows = self.instrument.rows();
        let next = at.and_then(|at| rows.get(at).or(rows.last()));
        self.chosen = next.map(|row| row.item.id);
        self.changed();
        let undo = shortcut('z', false);
        self.news = format!("Removed “{gone}”. Press {undo} to put it back.");
        true
    }

    /// The recordings are others now. Always true, for [`choose`](Self::choose).
    fn changed(&mut self) -> bool {
        if self.chosen.and_then(|id| self.instrument.row(id)).is_none() {
            self.chosen = self.instrument.rows().first().map(|row| row.item.id);
        }
        self.release(CLICKED);
        self.news = self.summary();
        self.give_player();
        self.refresh();
        true
    }

    fn give_player(&mut self) {
        let song = self.instrument.song();
        self.player.set_instrument(song, self.instrument.sounds());
    }

    /// How the recordings are placed, in a sentence or two.
    fn summary(&self) -> String {
        let all = self.instrument.len();
        let unsure = self.instrument.rows().iter().filter(|row| !row.placed.sure);
        match unsure.count() {
            _ if all == 0 => String::new(),
            0 => "Every recording is placed. Play the keys: click low on a key for loud, high \
                  for soft."
                .into(),
            unsure => {
                let need = if unsure == 1 {
                    "One needs".into()
                } else {
                    format!("{unsure} need")
                };
                format!(
                    "{} of {all} recordings are placed. {need} a look: the note isn't certain.",
                    all - unsure
                )
            }
        }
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

    /// Reads these files and folders in the background.
    pub fn drop_files(&mut self, paths: &[PathBuf]) {
        self.hover_files(false);
        if !paths.is_empty() {
            let keep = self.project.as_ref().map(Project::sounds);
            let room = self.instrument.room();
            let first = self.saved.as_ref().map_or(1, |saved| saved.next_id);
            self.loader.read(paths.to_vec(), room, keep, first);
            self.news = "Reading…".into();
            self.refresh();
        }
    }

    /// Whether someone asked to choose files since the last call.
    pub fn take_wants_files(&mut self) -> bool {
        std::mem::take(&mut self.wants_files)
    }

    /// Takes in what was read. Returns whether anything came.
    fn follow_loader(&mut self) -> bool {
        let mut any = false;
        while let Some(news) = self.loader.next() {
            any = true;
            match news {
                News::Found(total) => self.batch.total = total,
                News::Read(item) => self.batch.items.push(item),
                News::Refused { name, why } => self.batch.refused.push((name, why)),
                News::Restored(item, kept) => self.batch.restored.push((item, kept)),
                News::Lost(kept, why) => {
                    self.batch.refused.push((kept.name.clone(), why));
                    self.batch.lost.push(kept);
                }
                News::NotKept(name) => self.batch.not_kept.push(name),
                News::Done => {
                    self.take_in();
                    continue;
                }
            }
            let done = self.batch.items.len() + self.batch.refused.len();
            let done = done + self.batch.restored.len();
            let next = (done + 1).min(self.batch.total);
            self.news = format!("Reading {next} of {}…", self.batch.total);
        }
        if any {
            self.refresh();
        }
        any
    }

    /// Adds what one drop gave, as one step.
    fn take_in(&mut self) {
        let Batch {
            total,
            items,
            mut refused,
            restored,
            lost,
            not_kept,
        } = std::mem::take(&mut self.batch);
        if !restored.is_empty() || !lost.is_empty() {
            self.put_back(restored, lost);
            if !refused.is_empty() {
                self.news = refusal(&refused);
            }
            return;
        }
        // Whatever was kept has been read by now.
        self.restoring = false;
        // Another drop may have taken the room meanwhile.
        let new: Vec<_> = items.iter().map(|item| item.id).collect();
        let added = items.len();
        let left_out = self.instrument.add(items);
        let any = added > left_out.len();
        for name in left_out {
            refused.push((name, crate::loader::NO_ROOM.into()));
        }
        if any {
            // The first of these that needs a look, if any does.
            let rows = self.instrument.rows().iter();
            let unsure = rows
                .filter(|row| !row.placed.sure && new.contains(&row.item.id))
                .map(|row| row.item.id)
                .next();
            self.chosen = unsure.or(self.chosen);
            self.changed();
        }
        if total == 0 {
            self.news = "There are no sound files in that.".into();
        } else if !refused.is_empty() {
            self.news = refusal(&refused);
        } else if let Some(name) = not_kept.first() {
            self.news = format!(
                "“{}” could not be copied, so it will be gone when the app closes.",
                short(name)
            );
        }
    }

    /// Opens an instrument that is kept, in place of this one.
    fn open(&mut self, project: Project) {
        self.instrument = Instrument::default();
        self.batch = Batch::default();
        self.chosen = None;
        (self.lost, self.saved, self.save_at) = (Vec::new(), None, None);
        (self.name, self.group) = (String::new(), GROUPS[0].into());
        self.publishing = None;
        let loaded = project.load();
        match loaded {
            Ok(Some(saved)) => {
                self.name.clone_from(&saved.name);
                self.group.clone_from(&saved.group);
                // Before anything can be dropped, so that a new copy is not taken for an old one.
                project.clear_unused(&saved);
                self.restoring = !saved.recordings.is_empty();
                if self.restoring {
                    let kept = saved.recordings.clone();
                    self.loader.restore(project.sounds(), kept);
                    self.news = "Reading…".into();
                }
                self.saved = Some(saved);
                self.project = Some(project);
            }
            Ok(None) => self.project = Some(project),
            Err(error) => {
                // Left as it is, to be looked at. What is made now goes beside it.
                self.news = format!("Your last instrument could not be opened: {error}.");
                self.project = self.folder.as_deref().map(Project::new);
            }
        }
        if let Some(project) = &self.project {
            // If this fails, saving will say so.
            let _ = project.make_current();
        }
        self.name_changed = true;
        let group = GROUPS.iter().position(|group| *group == self.group);
        if let Some(menu) = self.tree.get_mut::<MenuButton>(self.ids.group) {
            menu.set_chosen(group.or(Some(0)));
        }
        self.look_for_others();
        self.look_at_library();
        self.give_player();
    }

    fn look_for_others(&mut self) {
        let (Some(folder), Some(project)) = (&self.folder, &self.project) else {
            return;
        };
        // One that was added stays listed with nothing in it, or it could not be taken out.
        let library = self.library.as_deref();
        let added = |id: &str| library.is_some_and(|library| library.join(id).is_dir());
        self.others = Project::all(folder, added);
        self.others.retain(|(id, _)| *id != project.id);
    }

    /// The recordings that were kept have been read.
    fn put_back(&mut self, restored: Vec<(Arc<Item>, Kept)>, lost: Vec<Kept>) {
        let entries = restored
            .into_iter()
            .map(|(item, kept)| Entry::kept(item, kept.edit(), (kept.start, kept.end)));
        self.instrument.restore(entries.collect());
        (self.lost, self.restoring) = (lost, false);
        self.changed();
    }

    /// The instrument as it would be saved now.
    fn to_save(&self) -> Saved {
        let entries = self.instrument.entries().iter();
        let mut recordings: Vec<_> = entries.filter_map(Kept::of).collect();
        recordings.extend(self.lost.iter().cloned());
        let next = self.saved.as_ref().map_or(1, |saved| saved.next_id);
        Saved {
            name: self.name.clone(),
            group: self.group.clone(),
            next_id: next.max(self.loader.next_id()),
            recordings,
        }
    }

    /// Whether the disk has something older than the window shows.
    fn unsaved(&self) -> bool {
        self.project.is_some()
            && !self.restoring
            && match &self.saved {
                Some(saved) => *saved != self.to_save(),
                None => !self.instrument.is_empty(),
            }
    }

    fn save(&mut self) {
        self.save_at = None;
        if !self.unsaved() {
            return;
        }
        let saved = self.to_save();
        let Some(project) = &self.project else { return };
        match project.save(&saved) {
            Ok(()) => self.saved = Some(saved),
            Err(error) => self.news = format!("Your changes could not be saved: {error}."),
        }
    }

    /// Does whatever is due: reading, sound, keyboards and help. Returns whether to draw
    /// again.
    pub fn update(&mut self, now: Instant) -> bool {
        let mut redraw = self.follow_loader();
        redraw |= self.follow_publishing();
        if self.clicked_until.is_some_and(|until| now >= until) {
            self.release(CLICKED);
            redraw = true;
        }
        let shown = self.keyboards.message().map(str::to_owned);
        while let Some(change) = self.keyboards.next_change() {
            match change {
                midi::Change::Connected => self.player.stay_ready(),
                midi::Change::Disconnected(id) => self.player.end_midi(midi::keys_of(id)),
            }
        }
        redraw |= shown.as_deref() != self.keyboards.message();
        self.player.update();
        if self.save_at.is_some_and(|at| now >= at) {
            self.save();
        } else if self.save_at.is_none() && self.unsaved() {
            self.save_at = Some(now + SAVE_AFTER);
        }
        redraw |= self.show_lit();
        redraw |= self.show_status();
        redraw | self.tree.update_help(now)
    }

    /// How long until [`update`](Self::update) has something to do.
    pub fn due(&self, now: Instant) -> Option<Duration> {
        let busy = self.loader.is_busy() || self.publishing.is_some();
        let reading = busy.then_some(READING);
        let clicked = self.clicked_until;
        let clicked = clicked.map(|until| until.saturating_duration_since(now));
        let keyboards = self.keyboards.wake(!self.instrument.is_empty());
        let player = self.player.wake(self.keyboards.any_connected());
        let save = self.save_at.map(|at| at.saturating_duration_since(now));
        let all = [
            reading,
            clicked,
            keyboards,
            player,
            self.tree.help_due(now),
            save,
        ];
        all.into_iter().flatten().min()
    }

    /// What the MIDI thread should call. `None` after the first time.
    pub fn take_midi_sender(&mut self) -> Option<LiveSender> {
        self.player.take_midi_sender()
    }

    /// MIDI input has started, or could not.
    pub fn midi_started(&mut self, input: Result<Box<dyn MidiInput>, MidiError>) {
        self.keyboards.started(input);
    }

    /// Stops listening and playing.
    pub fn shutdown(&mut self) {
        self.save();
        self.keyboards.stop();
        self.player.shutdown();
    }

    /// What the status line says.
    fn status(&self) -> String {
        let urgent = self.player.message().or_else(|| self.keyboards.message());
        urgent.map_or_else(|| self.news.clone(), str::to_owned)
    }

    fn show_status(&mut self) -> bool {
        let status = self.status();
        let root = self.tree.root();
        let layout = self.tree.get_mut::<Layout>(root);
        layout.is_some_and(|layout| {
            let changed = layout.status != status;
            layout.status = status;
            changed
        })
    }

    /// Lights the keys that are down and the recordings that they play.
    fn show_lit(&mut self) -> bool {
        let held = self
            .held
            .iter()
            .map(|&(_, pitch, velocity)| (pitch, velocity));
        let notes: Vec<_> = held.chain(self.player.midi_notes()).collect();
        let lit = notes
            .iter()
            .fold(0, |lit, (pitch, _)| lit | 1 << (pitch & 127));
        let playing = self.instrument.played_by(&notes);
        let keys = self.tree.get_mut::<Keys>(self.ids.keys);
        let mut changed = keys.is_some_and(|keys| keys.light(lit));
        if let Some(map) = self.tree.get_mut::<Map>(self.ids.map) {
            let mut blocks = map.blocks().to_vec();
            for block in &mut blocks {
                block.lit = playing.contains(&block.id);
            }
            if blocks != map.blocks() {
                let range = Range::with(self.instrument.rows().iter().map(|r| r.placed.key));
                map.show(range, blocks, self.chosen);
                changed = true;
            }
        }
        changed
    }

    /// Brings every part of the window up to date.
    fn refresh(&mut self) {
        let rows = self.instrument.rows();
        let range = Range::with(rows.iter().map(|row| row.placed.key));
        // As found, so that every line moves with its own loudness, the loudest one too.
        let loudest = rows.iter().map(|row| row.cut.loudness_db);
        let loudest = loudest.fold(f32::NEG_INFINITY, f32::max);
        let lines: Vec<_> = rows
            .iter()
            .map(|row| Line {
                id: row.item.id,
                note: name(row.placed.key),
                soft: row.placed.soft,
                ask: !row.placed.sure,
            })
            .collect();
        let spans = self.instrument.spans();
        let blocks = rows.iter().zip(spans).filter_map(|(row, span)| {
            let span = span?;
            Some(Block {
                id: row.item.id,
                note: name(row.placed.key),
                low: span.low,
                high: span.high,
                share: span.share,
                soft: span.soft,
                ask: !row.placed.sure,
                level: (0.6 + (row.loudness_db() - loudest) / 30.0).clamp(0.0, 1.0),
                lit: false,
            })
        });
        let blocks: Vec<_> = blocks.collect();
        let recorded = rows
            .iter()
            .fold(0, |all, row| all | 1 << (row.placed.key & 127));
        let chosen = self.chosen.and_then(|id| self.instrument.row(id));
        let facts = chosen.map_or_else(Facts::default, facts);
        if let Some(list) = self.tree.get_mut::<List>(self.ids.list) {
            list.show(lines, self.chosen);
        }
        if let Some(map) = self.tree.get_mut::<Map>(self.ids.map) {
            map.show(range, blocks, self.chosen);
        }
        if let Some(keys) = self.tree.get_mut::<Keys>(self.ids.keys) {
            keys.show(range, recorded);
        }
        self.show_controls(&facts);
        if let Some(detail) = self.tree.get_mut::<Detail>(self.ids.detail) {
            detail.show(facts);
        }
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.empty = self.instrument.is_empty();
        }
        let ready = self.library.is_some()
            && !self.instrument.is_empty()
            && !self.restoring
            && self.publishing.is_none();
        if let Some(button) = self.tree.get_mut::<Button>(self.ids.add) {
            button.set_disabled(!ready);
            button.set_primary(ready);
        }
        self.show_lit();
        self.show_status();
        self.show_choices();
    }

    /// Brings the controls of the chosen recording up to date.
    fn show_controls(&mut self, facts: &Facts) {
        if let Some(wave) = self.tree.get_mut::<Wave>(self.ids.wave) {
            wave.show(facts);
        }
        for (id, on) in [(self.ids.soft, facts.soft), (self.ids.loud, !facts.soft)] {
            if let Some(button) = self.tree.get_mut::<Button>(id) {
                button.set_primary(on);
            }
        }
        for (id, value) in [
            (self.ids.tuning, facts.tuning),
            (self.ids.loudness, facts.gain_db),
        ] {
            if let Some(slider) = self.tree.get_mut::<Slider>(id) {
                slider.set_value(value.into());
            }
        }
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.ask = facts.ask;
        }
    }

    /// Whether a press here should move the window, as a press of a title bar does.
    pub fn moves_window(&self, point: [f32; 2]) -> bool {
        point[1] < BAR_HEIGHT
            && self.tree.popup().is_none()
            && self.tree.hit_test(point) == Some(self.tree.root())
    }

    #[cfg(test)]
    fn rect_of_name(&self) -> Rect {
        self.tree.rect(self.ids.title)
    }

    #[cfg(test)]
    fn drop_box(&self) -> Rect {
        self.tree.rect(self.ids.drop_box)
    }

    pub fn pointer_shape(&self) -> PointerShape {
        self.tree.pointer_shape()
    }

    /// Whether something is moving, so that another frame is needed after the one at
    /// this time.
    pub fn is_moving(&self, now: Instant) -> bool {
        self.tree.is_moving(now)
    }
}

/// For where nothing is copied or pasted.
struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read(&mut self) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn write(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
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

/// A name that fits in the status line.
fn short(name: &str) -> String {
    if name.chars().count() <= SHORT {
        return name.into();
    }
    let start: String = name.chars().take(SHORT - 1).collect();
    format!("{start}…")
}

/// What the status line says about files that were refused.
fn refusal(refused: &[(String, String)]) -> String {
    if let [(name, why)] = refused {
        return format!("Couldn't read “{}”: {why}", short(name));
    }
    let named: Vec<_> = refused
        .iter()
        .take(3)
        .map(|(name, _)| short(name))
        .collect();
    let more = match refused.len() - named.len() {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!("Couldn't read {}{more}.", named.join(", "))
}

fn tuning_range() -> std::ops::RangeInclusive<f64> {
    f64::from(-MOST_TUNING)..=f64::from(MOST_TUNING)
}

fn gain_range() -> std::ops::RangeInclusive<f64> {
    f64::from(-MOST_GAIN)..=f64::from(MOST_GAIN)
}

/// The change that puts one edge of a recording at this sample.
fn trim(row: &Row, edge: usize, place: f64) -> Change {
    let place = place.max(0.0).round() as u64;
    match edge {
        0 => Change::Trim(place, row.cut.end),
        _ => Change::Trim(row.cut.start, place),
    }
}

/// What is shown about the chosen recording.
fn facts(row: &Row) -> Facts {
    let Row {
        item,
        edit,
        cut,
        placed,
    } = row;
    let unsure = if placed.sure { "" } else { ", not certain" };
    let signed = |value: f32| if value < 0.0 { "−" } else { "+" };
    let tuning = if edit.tuning == 0.0 {
        "In tune".into()
    } else {
        format!("{}{} cents", signed(edit.tuning), edit.tuning.abs())
    };
    let loudness = format!("{}{:.1} dB", signed(edit.gain_db), edit.gain_db.abs());
    let seconds = cut.frames() as f64 / f64::from(item.sample_rate.max(1));
    let part = |place: u64| (place as f64 / item.frames.max(1) as f64) as f32;
    let note = name(placed.key);
    Facts {
        file: item.name.clone(),
        values: [
            format!("{note}{unsure}"),
            if placed.soft { "Soft" } else { "Loud" }.into(),
            tuning,
            loudness,
        ],
        note,
        ask: !placed.sure,
        soft: placed.soft,
        tuning: edit.tuning,
        gain_db: edit.gain_db,
        length: format!("{seconds:.1} s"),
        picture: item.picture.clone(),
        edges: [part(cut.start), part(cut.end)],
    }
}

/// Places everything, and draws the areas, the lines and the status line.
#[derive(Default)]
struct Layout {
    /// Width that the system's buttons cover in the top left corner.
    window_buttons: f32,
    /// There is no recording yet.
    empty: bool,
    /// The chosen note is not certain.
    ask: bool,
    status: String,
    status_text: Option<(String, TextLayout)>,
}

impl Widget for Layout {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [
            name,
            group,
            menu,
            add,
            drop_box,
            list,
            map,
            keys,
            detail,
            even,
            wave,
            down,
            up,
            yes,
            soft,
            loud,
            tuning,
            loudness,
        ] = ctx.children()[..]
        else {
            return max;
        };
        let left = BAR_MARGIN.max(self.window_buttons);
        // Lays one out in the bar, and places it from the left of where `x` says for its width.
        let mut place_in_bar = |id, width: f32, x: &dyn Fn(f32) -> f32| {
            let size = ctx.layout_child(id, Size::new(width, BAR_HEIGHT));
            ctx.place_child(id, x(size.w), (BAR_HEIGHT - size.h) / 2.0);
            size.w
        };
        let name_width = place_in_bar(name, NAME_WIDTH, &|_| left);
        place_in_bar(group, max.w / 4.0, &|_| left + name_width + BAR_GAP);
        let end = max.w - BAR_MARGIN;
        let add_width = place_in_bar(add, max.w / 4.0, &|width| end - width);
        place_in_bar(menu, max.w / 4.0, &|width| {
            end - add_width - BAR_GAP - width
        });
        let room = (max.h - BAR_HEIGHT - STATUS_HEIGHT).max(0.0);
        if self.empty {
            let size = ctx.layout_child(drop_box, Size::new(max.w, room));
            ctx.place_child(
                drop_box,
                ((max.w - size.w) / 2.0).round(),
                (BAR_HEIGHT + (room - size.h) / 2.0).round(),
            );
        } else {
            let width = (max.w - LIST_WIDTH).max(0.0);
            let below = KEYS_HEIGHT + KEYS_GAP + DETAIL_HEIGHT;
            let tall = (room - below - TOOLS_HEIGHT).max(0.0);
            ctx.layout_child(list, Size::new(LIST_WIDTH, room));
            ctx.place_child(list, 0.0, BAR_HEIGHT);
            let button = ctx.layout_child(even, Size::new(width, TOOLS_HEIGHT));
            ctx.place_child(
                even,
                max.w - TOOLS_MARGIN - button.w,
                BAR_HEIGHT + (TOOLS_HEIGHT - button.h) / 2.0,
            );
            let top = BAR_HEIGHT + TOOLS_HEIGHT;
            ctx.layout_child(map, Size::new(width, tall));
            ctx.place_child(map, LIST_WIDTH, top);
            let keys_width = (width - KEYS_LEFT - KEYS_RIGHT).max(0.0);
            ctx.layout_child(keys, Size::new(keys_width, KEYS_HEIGHT));
            ctx.place_child(keys, LIST_WIDTH + KEYS_LEFT, top + tall);
            let size = Size::new(width, DETAIL_HEIGHT);
            let y = top + tall + KEYS_HEIGHT + KEYS_GAP;
            ctx.layout_child(detail, size);
            ctx.place_child(detail, LIST_WIDTH, y);
            let at = detail::places(size);
            let mut controls = vec![
                (wave, at.wave),
                (down, at.down),
                (up, at.up),
                (soft, at.soft),
                (loud, at.loud),
                (tuning, at.tuning),
                (loudness, at.loudness),
            ];
            // It only asks while the note is not certain.
            if self.ask {
                controls.insert(3, (yes, at.yes));
            }
            for (id, rect) in controls {
                ctx.layout_child(id, Size::new(rect.w, rect.h));
                ctx.place_child(id, LIST_WIDTH + rect.x, y + rect.y);
            }
        }
        if self.status_text.as_ref().map(|(words, _)| words) != Some(&self.status) {
            let shaped = ctx.text.layout(&self.status, look::SMALL_TEXT, None);
            self.status_text = Some((self.status.clone(), shaped));
        }
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let window = ctx.rect();
        let room = (window.h - BAR_HEIGHT - STATUS_HEIGHT).max(0.0);
        let middle = Rect::new(window.x, window.y + BAR_HEIGHT, window.w, room);
        scene.fill(middle, 0.0, theme.panel());
        if !self.empty {
            let width = (window.w - LIST_WIDTH).max(0.0);
            let tools = Rect::new(window.x + LIST_WIDTH, middle.y, width, TOOLS_HEIGHT);
            scene.fill(tools, 0.0, theme.window());
            let line = Rect::new(tools.x, tools.y + tools.h - LINE, tools.w, LINE);
            scene.fill(line, 0.0, theme.field_edge());
        }
        for top in [BAR_HEIGHT - LINE, BAR_HEIGHT + room] {
            let line = Rect::new(window.x, window.y + top, window.w, LINE);
            scene.fill(line, 0.0, theme.field_edge());
        }
        if let Some((words, shaped)) = &self.status_text
            && !words.is_empty()
        {
            let y = window.y + window.h - (STATUS_HEIGHT + shaped.height()) / 2.0;
            scene.push(Primitive::Text {
                layout: shaped.clone(),
                origin: [window.x + STATUS_MARGIN, y],
                color: theme.faint_text(),
            });
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// The dashed box with the words about what to do.
#[derive(Default)]
struct DropBox {
    /// Files are held over the window.
    over: bool,
    heading: Option<TextLayout>,
    /// The explanation, a line at a time, so that each can be centred.
    lines: Vec<TextLayout>,
}

impl Widget for DropBox {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.heading.is_none() {
            self.heading = Some(ctx.text.layout(HEADING, HEADING_TEXT, None));
            self.lines = wrap(EXPLANATION, EXPLANATION_WIDTH, ctx.text);
        }
        let heading = self.heading.as_ref();
        let words = self.lines.iter().chain(heading);
        let width = words.clone().map(TextLayout::width).fold(0.0, f32::max);
        let height = words.map(TextLayout::height).sum::<f32>() + HEADING_GAP;
        Size::new(
            (width + 2.0 * BOX_PADDING[0]).ceil().min(max.w),
            (height + 2.0 * BOX_PADDING[1]).ceil().min(max.h),
        )
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let (edge, width) = if self.over {
            (theme.accent(), 2.0)
        } else {
            (theme.field_edge(), 1.0)
        };
        dashed(area, edge, width, scene);
        let Some(heading) = &self.heading else { return };
        let mut y = area.y + BOX_PADDING[1];
        let mut line = |words: &TextLayout, color, gap| {
            let x = area.x + (area.w - words.width()) / 2.0;
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [x, y],
                color,
            });
            y += words.height() + gap;
        };
        line(heading, theme.text(), HEADING_GAP);
        for words in &self.lines {
            line(words, theme.faint_text(), 0.0);
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        node.set_label(HEADING);
    }
}

/// Breaks text into lines no wider than this, between words.
fn wrap(words: &str, width: f32, text: &mut TextSystem) -> Vec<TextLayout> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut shaped = None;
    for word in words.split(' ') {
        let longer = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        let layout = text.layout(&longer, look::TEXT, None);
        if layout.width() <= width || line.is_empty() {
            (line, shaped) = (longer, Some(layout));
        } else {
            lines.extend(shaped.take());
            line = word.to_owned();
            shaped = Some(text.layout(word, look::TEXT, None));
        }
    }
    lines.extend(shaped);
    lines
}

/// A dashed line around a rounded box.
fn dashed(area: Rect, color: Color, width: f32, scene: &mut Scene) {
    let [dash, gap] = DASH;
    let along = |length: f32| {
        let count = ((length + gap) / (dash + gap)).floor().max(0.0) as usize;
        (0..count).map(move |i| i as f32 * (dash + gap))
    };
    let straight = [area.w, area.h].map(|side| (side - 2.0 * BOX_RADIUS).max(0.0));
    for offset in along(straight[0]) {
        for y in [area.y, area.y + area.h - width] {
            let x = area.x + BOX_RADIUS + offset;
            scene.fill(Rect::new(x, y, dash, width), 0.0, color);
        }
    }
    for offset in along(straight[1]) {
        for x in [area.x, area.x + area.w - width] {
            let y = area.y + BOX_RADIUS + offset;
            scene.fill(Rect::new(x, y, width, dash), 0.0, color);
        }
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    let inner = BOX_RADIUS - width / 2.0;
    let (left, top) = (area.x + BOX_RADIUS, area.y + BOX_RADIUS);
    let (right, bottom) = (area.x + area.w - BOX_RADIUS, area.y + area.h - BOX_RADIUS);
    for (center, start) in [
        ([right, bottom], 0.0),
        ([left, bottom], quarter),
        ([left, top], 2.0 * quarter),
        ([right, top], 3.0 * quarter),
    ] {
        scene.push(Primitive::Arc {
            center,
            radius: inner,
            width,
            start,
            sweep: quarter,
            color,
        });
    }
}
