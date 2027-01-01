//! What the window shows and does: the top bar, the list of recordings, the map over a
//! piano, the chosen recording and the status line. None of it knows about the window, so all
//! of it can be tested anywhere.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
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
    tree::{
        Action, Clipboard, Event, Key, LayoutCtx, Modifiers, Motion, PaintCtx, PointerShape,
        Services, Size, Tree, Widget, WidgetId,
    },
};

use crate::{
    instrument::{Instrument, Item, LOUD, Row, SOFT},
    loader::{Loader, News},
    player::{Output, Player},
};
use choosing::Pick;
use detail::{Detail, Facts};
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
    AddRecordings,
    Undo,
    Redo,
    Remove,
    Theme(Theme),
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

impl Choice {
    pub const ALL: [Self; 10] = [
        Self::AddRecordings,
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
            Self::AddRecordings => "Add recordings…",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Remove => "Remove recording",
            Self::Theme(theme) => theme.name(),
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
            Self::ZoomReset => "Actual size",
        }
    }

    /// The key that does it with Command, and whether with Shift too.
    pub fn key(self) -> Option<(char, bool)> {
        match self {
            Self::AddRecordings => Some(('o', false)),
            Self::Undo => Some(('z', false)),
            Self::Redo => Some(('z', true)),
            Self::Remove | Self::Theme(_) => None,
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
}

struct Ids {
    name: WidgetId,
    drop_box: WidgetId,
    list: WidgetId,
    map: WidgetId,
    keys: WidgetId,
    detail: WidgetId,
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
}

impl Screen {
    /// `folder` is where the app keeps its own files, if it may.
    pub fn new(folder: Option<&Path>, output: Box<dyn Output>) -> Self {
        let mut tree = Tree::new(Layout::default());
        tree.set_theme(theme_file::load(folder));
        let root = tree.root();
        let name = tree.add(root, MenuButton::new("New instrument", Vec::new()));
        tree.add(
            root,
            // It becomes the main button once there is something to add.
            Button::new("Add to Echea")
                .disabled()
                .about("This version can't add instruments to Echea yet."),
        );
        let ids = Ids {
            name,
            drop_box: tree.add(root, DropBox::default()),
            list: tree.add(root, List::default()),
            map: tree.add(root, Map::default()),
            keys: tree.add(root, Keys::default()),
            detail: tree.add(root, Detail::default()),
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
            keyboards: Keyboards::default(),
            chosen: None,
            first: FIRST_LETTER,
            touch: LOUD,
            held: Vec::new(),
            clicked_until: None,
            wants_files: false,
            news: String::new(),
        };
        screen.refresh();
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
            self.show_choices();
        }
        now
    }

    /// Whether the choice would change anything now.
    pub fn can(&self, choice: Choice) -> bool {
        match choice {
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
        let items = items.collect();
        if let Some(menu) = self.tree.get_mut::<MenuButton>(self.ids.name) {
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
        let mut services = Services { text, clipboard };
        let outcome = self.tree.event(event, &mut services);
        let mut redraw = outcome.redraw;
        for (id, action) in outcome.actions {
            if let (true, Action::Chosen(item)) = (id == self.ids.name, action)
                && let Some(choice) = Choice::ALL.get(item)
            {
                redraw |= self.choose(*choice);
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
        // Of several at this key and strength, the engine then plays this one.
        self.give_player();
        let velocity = if row.placed.soft { SOFT } else { LOUD };
        self.start(CLICKED, row.placed.key, velocity);
        let seconds = row.item.frames as f64 / f64::from(row.item.sample_rate.max(1));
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
        let song = self.instrument.song(self.chosen);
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
            self.loader.read(paths.to_vec(), self.instrument.room());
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
                News::Done => {
                    self.take_in();
                    continue;
                }
            }
            let done = self.batch.items.len() + self.batch.refused.len();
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
        } = std::mem::take(&mut self.batch);
        // Another drop may have taken the room meanwhile.
        let names: Vec<_> = items.iter().map(|item| item.name.clone()).collect();
        let new: Vec<_> = items.iter().map(|item| item.id).collect();
        let added = items.len();
        let left_out = self.instrument.add(items);
        for name in names.into_iter().rev().take(left_out) {
            refused.push((name, crate::loader::NO_ROOM.into()));
        }
        if added > left_out {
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
        }
    }

    /// Does whatever is due: reading, sound, keyboards and help. Returns whether to draw
    /// again.
    pub fn update(&mut self, now: Instant) -> bool {
        let mut redraw = self.follow_loader();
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
        redraw |= self.show_lit();
        redraw |= self.show_status();
        redraw | self.tree.update_help(now)
    }

    /// How long until [`update`](Self::update) has something to do.
    pub fn due(&self, now: Instant) -> Option<Duration> {
        let reading = self.loader.is_busy().then_some(READING);
        let clicked = self.clicked_until;
        let clicked = clicked.map(|until| until.saturating_duration_since(now));
        let keyboards = self.keyboards.wake(!self.instrument.is_empty());
        let player = self.player.wake(self.keyboards.any_connected());
        let all = [reading, clicked, keyboards, player, self.tree.help_due(now)];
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
        let playing = self.instrument.played_by(&notes, self.chosen);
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
        let loudest = rows.iter().map(|row| row.item.heard.loudness_db);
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
                level: 1.0 + (row.item.heard.loudness_db - loudest) / 30.0,
                lit: false,
            })
        });
        let blocks: Vec<_> = blocks.collect();
        let recorded = rows
            .iter()
            .fold(0, |all, row| all | 1 << (row.placed.key & 127));
        let chosen = self.chosen.and_then(|id| self.instrument.row(id));
        let facts = chosen.map_or_else(Facts::default, |row| facts(row, loudest));
        if let Some(list) = self.tree.get_mut::<List>(self.ids.list) {
            list.show(lines, self.chosen);
        }
        if let Some(map) = self.tree.get_mut::<Map>(self.ids.map) {
            map.show(range, blocks, self.chosen);
        }
        if let Some(keys) = self.tree.get_mut::<Keys>(self.ids.keys) {
            keys.show(range, recorded);
        }
        if let Some(detail) = self.tree.get_mut::<Detail>(self.ids.detail) {
            detail.show(facts);
        }
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.empty = self.instrument.is_empty();
        }
        self.show_lit();
        self.show_status();
        self.show_choices();
    }

    /// Whether a press here should move the window, as a press of a title bar does.
    pub fn moves_window(&self, point: [f32; 2]) -> bool {
        point[1] < BAR_HEIGHT
            && self.tree.popup().is_none()
            && self.tree.hit_test(point) == Some(self.tree.root())
    }

    #[cfg(test)]
    fn rect_of_name(&self) -> Rect {
        self.tree.rect(self.ids.name)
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

/// What is shown about the chosen recording.
fn facts(row: &Row, loudest: f32) -> Facts {
    let Row { item, placed } = row;
    let unsure = if placed.sure { "" } else { ", not certain" };
    let cents = placed.cents.round();
    let tuning = if cents == 0.0 {
        "In tune".into()
    } else {
        let way = if cents > 0.0 { "high" } else { "low" };
        format!("{} cents {way}", cents.abs())
    };
    let quieter = (loudest - item.heard.loudness_db).round();
    let loudness = if quieter <= 0.0 {
        "The loudest".into()
    } else {
        format!("{quieter} dB quieter than the loudest")
    };
    let seconds = item.frames as f64 / f64::from(item.sample_rate.max(1));
    Facts {
        file: item.name.clone(),
        values: [
            format!("{}{unsure}", name(placed.key)),
            if placed.soft { "Soft" } else { "Loud" }.into(),
            tuning,
            loudness,
        ],
        length: format!("{seconds:.1} s"),
        picture: item.picture.clone(),
    }
}

/// Places everything, and draws the areas, the lines and the status line.
#[derive(Default)]
struct Layout {
    /// Width that the system's buttons cover in the top left corner.
    window_buttons: f32,
    /// There is no recording yet.
    empty: bool,
    status: String,
    status_text: Option<(String, TextLayout)>,
}

impl Widget for Layout {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [name, add, drop_box, list, map, keys, detail] = ctx.children()[..] else {
            return max;
        };
        let left = BAR_MARGIN.max(self.window_buttons);
        let mut place_in_bar = |id, x: Option<f32>| {
            let size = ctx.layout_child(id, Size::new(max.w / 2.0, BAR_HEIGHT));
            let x = x.unwrap_or(max.w - BAR_MARGIN - size.w);
            ctx.place_child(id, x, (BAR_HEIGHT - size.h) / 2.0);
        };
        place_in_bar(name, Some(left));
        place_in_bar(add, None);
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
            let tall = (room - below).max(0.0);
            ctx.layout_child(list, Size::new(LIST_WIDTH, room));
            ctx.place_child(list, 0.0, BAR_HEIGHT);
            ctx.layout_child(map, Size::new(width, tall));
            ctx.place_child(map, LIST_WIDTH, BAR_HEIGHT);
            let keys_width = (width - KEYS_LEFT - KEYS_RIGHT).max(0.0);
            ctx.layout_child(keys, Size::new(keys_width, KEYS_HEIGHT));
            ctx.place_child(keys, LIST_WIDTH + KEYS_LEFT, BAR_HEIGHT + tall);
            ctx.layout_child(detail, Size::new(width, DETAIL_HEIGHT));
            ctx.place_child(
                detail,
                LIST_WIDTH,
                BAR_HEIGHT + tall + KEYS_HEIGHT + KEYS_GAP,
            );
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
