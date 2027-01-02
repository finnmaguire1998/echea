//! The Files tab of the panel: the user's folders of sounds, and what is found in them.
//!
//! It never touches a file. It shows the rows that it is given, and keeps what was asked of
//! it until [`FileList::take_asked`].

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle, TextSystem};
use fq_ui::{
    accesskit,
    button::Button,
    help::Help,
    look::{self, Theme},
    menu::MenuButton,
    scroll::STRIP,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Widget, WidgetId,
    },
};

use crate::{
    file_index::File,
    file_scan::{Lost, Row},
    instruments::{BUTTON, INSET, Pull, ROW, ROW_INSET},
    instruments::{MARKS_IN, paint_marks},
    marks::{self, Marked},
    song_area::draw_text,
    track_list::shorten,
};

/// A file that was searched for, with its folders below its name.
pub const FOUND_ROW: f32 = 40.0;
/// How much further in each level is.
const LEVEL: f32 = 12.0;
/// The room for the triangle of a folder.
const ARROW: f32 = 14.0;
const RIGHT: f32 = 12.0;
/// How many rows beyond those in view are measured, so that a scroll finds them ready.
const AHEAD: usize = 8;
pub const NO_FOLDERS: &str = "Add the folders where you keep sounds. They stay where they are.";
const NOT_CONNECTED: &str = "Not connected";
const NO_ACCESS: &str = "No access";
const HOW_TO_ALLOW: &str =
    "Allow Echea in System Settings, under Privacy & Security, Files and Folders.";
const ADD_FOLDER: &str = "Add folder";

/// What someone asked of the list.
#[derive(Clone, Debug)]
pub enum Asked {
    /// Open or close a folder.
    Toggle(PathBuf),
    /// Return, or a double click.
    Use(Arc<File>),
    /// ＋ beside a file.
    Add(Arc<File>),
    /// A file is being dragged, and is at this point of the window.
    Dragged(Arc<File>, [f32; 2]),
    /// The drag ended. `false` if it was given up.
    Dropped(bool),
    AddFolder,
    /// Something else is chosen.
    Chose,
    /// A file was clicked or reached with a key, or ▸ was clicked.
    Hear(Arc<File>),
    /// ■ was clicked.
    Silence,
    /// The other button, on one of the user's folders.
    Menu(PathBuf),
    /// The other button, or Shift and Enter, on a file.
    FileMenu(Arc<File>),
}

/// What the list shows.
#[derive(Default)]
pub struct Shows {
    /// The user's star, lists and tags, to show on files.
    pub marks: Arc<marks::Library>,
    pub rows: Vec<Row>,
    /// The words that the rows are for. Empty lists the folders.
    pub typed: String,
    /// The answer for the typed words has not come yet.
    pub waiting: bool,
    /// The user has folders.
    pub has_folders: bool,
    pub lost: BTreeMap<PathBuf, Lost>,
    /// Files that could not be read.
    pub failed: BTreeSet<PathBuf>,
}

impl Shows {
    pub fn searches(&self) -> bool {
        !self.typed.trim().is_empty()
    }

    /// How high each row is.
    pub fn row_height(&self) -> f32 {
        if self.searches() { FOUND_ROW } else { ROW }
    }

    /// "Add folder" is below the folders.
    fn has_last_row(&self) -> bool {
        !self.searches() && self.has_folders
    }

    /// How many rows there are, with "Add folder".
    pub fn count(&self) -> usize {
        self.rows.len() + usize::from(self.has_last_row())
    }

    /// Where the row with this path is.
    pub fn place_of(&self, path: &Path) -> Option<usize> {
        let name = path.file_name();
        self.rows.iter().position(|row| match row.file() {
            // Without making a path for every other row.
            Some(file) => Some(file.name().as_ref()) == name && file.full_path() == path,
            None => row.path() == path,
        })
    }

    /// The name that the file or folder of a row is shown with: a file's without its ending,
    /// unless another file beside it differs only in that. Search results come from many
    /// folders, so they keep theirs.
    pub fn name(&self, place: usize) -> &str {
        let file = |place: usize| match self.rows.get(place)? {
            Row::File { file, depth } => Some((file.name(), *depth)),
            _ => None,
        };
        match self.rows.get(place) {
            Some(Row::Folder { name, .. }) => name,
            Some(Row::Found(found)) => found.name(),
            Some(Row::File { .. }) => {
                let (name, depth) = file(place).expect("this row is a file");
                let Some(stem) = stem(name) else {
                    return name;
                };
                // Files are in order, so one with the same name is next to this one.
                let beside = [place.checked_sub(1), Some(place + 1)];
                let twin = beside.into_iter().flatten().filter_map(file).any(|other| {
                    other.1 == depth
                        && self::stem(other.0).is_some_and(|other| other.eq_ignore_ascii_case(stem))
                });
                if twin { name } else { stem }
            }
            None => "",
        }
    }

    /// The paths of the folder that has no files to show, and why.
    fn lost(&self, row: &Row) -> Option<Lost> {
        match row {
            Row::Folder { path, depth: 0, .. } => self.lost.get(path).copied(),
            _ => None,
        }
    }
}

/// What of a row is pressed or under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    /// ＋.
    Add,
    /// ▸ on the chosen file, and ■ on the one that plays.
    Hear,
}

struct Press {
    place: usize,
    part: Part,
    pull: Pull,
    clicks: u32,
    /// The row and its file, which new rows may move while the button is down.
    row: Option<PathBuf>,
    file: Option<Arc<File>>,
}

/// What is chosen: a row of [`Shows::rows`], or "Add folder".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chosen {
    Row(PathBuf),
    AddFolder,
}

/// The words of one row, as measured.
struct Measured {
    name: TextLayout,
    /// Whether the name lost its middle.
    cut: bool,
    #[cfg(test)]
    shown: String,
    /// The folders below it, or why the folder cannot be looked through.
    other: Option<TextLayout>,
}

/// The rows. It measures and draws only those in view.
///
/// Its children are the button of an empty list and the menu of a folder.
pub struct FileList {
    shows: Shows,
    chosen: Option<Chosen>,
    /// Where the chosen row is, if it is listed.
    place: Option<usize>,
    /// The file that is being heard, or will be.
    playing: Option<PathBuf>,
    /// It has not started yet.
    waits: bool,
    /// How far the list is scrolled, and how much of it shows.
    window: (f32, f32),
    width: f32,
    measured: HashMap<usize, Measured>,
    /// The words of an empty list.
    message: Option<TextLayout>,
    last: Option<TextLayout>,
    pointer: Option<[f32; 2]>,
    press: Option<Press>,
    /// Where the menu of a folder was asked for.
    menu_at: [f32; 2],
    asked: Vec<Asked>,
}

impl Default for FileList {
    fn default() -> Self {
        Self {
            shows: Shows::default(),
            chosen: None,
            place: None,
            playing: None,
            waits: false,
            window: (0.0, 0.0),
            width: 0.0,
            measured: HashMap::new(),
            message: None,
            last: None,
            pointer: None,
            press: None,
            menu_at: [0.0; 2],
            asked: Vec::new(),
        }
    }
}

impl FileList {
    /// Shows other rows. The chosen row stays chosen. Returns how much further down the
    /// list must be scrolled for the row at its top to stay there.
    pub fn show(&mut self, shows: Shows) -> f32 {
        let same_words = shows.typed == self.shows.typed;
        let (scroll, _) = self.window;
        let height = self.shows.row_height();
        let top = (scroll / height).floor() as usize;
        let at_top = self.shows.rows.get(top).map(Row::path);
        let moved = at_top
            .filter(|_| same_words && scroll > 0.0)
            .and_then(|path| shows.place_of(&path))
            .map_or(0.0, |place| (place as f32 - top as f32) * height);
        if !same_words {
            self.chosen = None;
        }
        self.shows = shows;
        self.place = match &self.chosen {
            Some(Chosen::Row(path)) => self.shows.place_of(path),
            Some(Chosen::AddFolder) => self.shows.has_last_row().then_some(self.shows.rows.len()),
            None => None,
        };
        self.measured.clear();
        self.message = None;
        if let Some(press) = &mut self.press {
            let place = match &press.row {
                Some(path) => self.shows.place_of(path),
                None => self.shows.has_last_row().then_some(self.shows.rows.len()),
            };
            // A row that has gone can still be dragged, but not clicked.
            press.place = place.unwrap_or(usize::MAX);
        }
        moved
    }

    /// Which file has ■, or "…" while it `waits` for its beat. Returns whether that changed.
    pub fn set_playing(&mut self, playing: Option<PathBuf>, waits: bool) -> bool {
        let changed = self.playing != playing || self.waits != waits;
        (self.playing, self.waits) = (playing, waits);
        changed
    }

    /// Where the playing file's row is.
    fn playing_place(&self) -> Option<usize> {
        self.shows.place_of(self.playing.as_deref()?)
    }

    /// Whether this row has ▸ or ■.
    fn can_hear(&self, place: usize) -> bool {
        let is_file = |row: &Row| row.file().is_some();
        self.shows.rows.get(place).is_some_and(is_file)
            && (self.place == Some(place) || self.playing_place() == Some(place))
    }

    /// Where ＋ or ▸ begins, from the left of a row this wide. ▸ and ■ stay at the right, so
    /// that they do not move when the pointer arrives.
    fn button_left(&self, place: usize, part: Part, width: f32) -> f32 {
        let right = width - RIGHT - BUTTON;
        if part == Part::Add && self.can_hear(place) {
            right - BUTTON
        } else {
            right
        }
    }

    pub fn shows(&self) -> &Shows {
        &self.shows
    }

    /// Where the list is scrolled to, and how much of it shows.
    pub fn set_window(&mut self, window: (f32, f32)) {
        self.window = window;
    }

    /// The chosen file.
    pub fn chosen_file(&self) -> Option<&Arc<File>> {
        self.shows.rows.get(self.place?)?.file()
    }

    /// The name of the chosen file, as its row shows it.
    pub fn chosen_name(&self) -> String {
        self.place
            .map_or_else(String::new, |place| self.shows.name(place).to_owned())
    }

    /// The file that is being heard, or will be.
    pub fn playing(&self) -> Option<&Path> {
        self.playing.as_deref()
    }

    pub fn window(&self) -> (f32, f32) {
        self.window
    }

    /// The name of a row as it is drawn, after any cut.
    #[cfg(test)]
    pub fn drawn_name(&self, place: usize) -> &str {
        &self.measured[&place].shown
    }

    /// Whether "…" shows.
    #[cfg(test)]
    pub fn waits(&self) -> bool {
        self.playing.is_some() && self.waits
    }

    #[cfg(test)]
    pub fn chosen(&self) -> Option<Chosen> {
        self.chosen.clone()
    }

    pub fn take_asked(&mut self) -> Vec<Asked> {
        std::mem::take(&mut self.asked)
    }

    /// Chooses the first row, if there is one.
    pub fn choose_first(&mut self) {
        if self.shows.count() > 0 {
            self.place = Some(0);
            self.chosen = self.chosen_at(0);
        }
    }

    fn chosen_at(&self, place: usize) -> Option<Chosen> {
        match self.shows.rows.get(place) {
            Some(row) => Some(Chosen::Row(row.path())),
            None => (place < self.shows.count()).then_some(Chosen::AddFolder),
        }
    }

    fn choose(&mut self, place: usize, ctx: &mut EventCtx) {
        let height = self.shows.row_height();
        ctx.show_area(Rect::new(0.0, place as f32 * height, ctx.size().w, height));
        if self.place != Some(place) {
            self.place = Some(place);
            self.chosen = self.chosen_at(place);
            self.ask(Asked::Chose, ctx);
        }
        ctx.redraw();
    }

    /// Chooses a row with a key, and plays it if it is a file that was not chosen.
    fn reach(&mut self, place: usize, ctx: &mut EventCtx) {
        let moved = self.place != Some(place);
        self.choose(place, ctx);
        if let Some(file) = self.chosen_file().filter(|_| moved).cloned() {
            self.ask(Asked::Hear(file), ctx);
        }
    }

    fn ask(&mut self, asked: Asked, ctx: &mut EventCtx) {
        self.asked.push(asked);
        ctx.emit(Action::Pressed);
    }

    /// The row at a point, and what of it is there.
    fn at(&self, [x, y]: [f32; 2], width: f32) -> Option<(usize, Part)> {
        let height = self.shows.row_height();
        let place = (y >= 0.0).then_some((y / height) as usize)?;
        if place >= self.shows.count() {
            return None;
        }
        let is_file = self
            .shows
            .rows
            .get(place)
            .is_some_and(|row| row.file().is_some());
        let on = |part| {
            let left = self.button_left(place, part, width);
            (left..left + BUTTON).contains(&x)
        };
        let part = if self.can_hear(place) && on(Part::Hear) {
            Part::Hear
        } else if is_file && on(Part::Add) {
            Part::Add
        } else {
            Part::Name
        };
        Some((place, part))
    }

    fn open_row(&mut self, place: usize, ctx: &mut EventCtx) {
        match self.shows.rows.get(place) {
            Some(Row::Folder { path, .. }) => {
                let path = path.clone();
                self.ask(Asked::Toggle(path), ctx);
            }
            Some(row) => {
                if let Some(file) = row.file().cloned() {
                    self.ask(Asked::Use(file), ctx);
                }
            }
            None => self.ask(Asked::AddFolder, ctx),
        }
    }

    fn key(&mut self, key: Key, ctx: &mut EventCtx) -> Handled {
        let Some(last) = self.shows.count().checked_sub(1) else {
            return Handled::No;
        };
        match key {
            Key::Up => self.reach(self.place.map_or(0, |place| place.saturating_sub(1)), ctx),
            Key::Down => self.reach(self.place.map_or(0, |place| (place + 1).min(last)), ctx),
            Key::Enter => match self.place {
                Some(place) => self.open_row(place, ctx),
                None => return Handled::No,
            },
            Key::Right | Key::Left => {
                let Some(place) = self.place else {
                    return Handled::No;
                };
                let right = key == Key::Right;
                match self.shows.rows.get(place) {
                    Some(Row::Folder { open, .. }) if *open != right => self.open_row(place, ctx),
                    // Left goes to the folder that it is in.
                    Some(row) if !right => {
                        let depth = depth(row);
                        let outer = |other: &Row| depth_of(other) < Some(depth);
                        if let Some(outer) = self.shows.rows[..place].iter().rposition(outer) {
                            self.choose(outer, ctx);
                        }
                    }
                    _ => {}
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    /// The width of a row, in a list this wide.
    fn full(width: f32) -> f32 {
        width + look::RING_REACH + STRIP
    }

    /// The whole width of the scroll area, which keeps some at the right for its bar.
    fn across(rect: Rect) -> Rect {
        Rect::new(
            rect.x - look::RING_REACH,
            rect.y,
            Self::full(rect.w),
            rect.h,
        )
    }

    /// The first row in view, and the one after the last.
    fn in_view(&self) -> (usize, usize) {
        let (scroll, view) = self.window;
        let height = self.shows.row_height();
        let first = (scroll / height) as usize;
        let after = ((scroll + view) / height) as usize + 1;
        (
            first.saturating_sub(AHEAD),
            (after + AHEAD).min(self.shows.rows.len()),
        )
    }

    fn measure(&self, place: usize, width: f32, text: &mut TextSystem) -> Measured {
        let row = &self.shows.rows[place];
        let room = width - INSET - RIGHT - 2.0 * BUTTON;
        let lost = self.shows.lost(row);
        let other = lost.map(|lost| text.layout(why(lost), look::SMALL_TEXT, None));
        let (name, room) = match row {
            Row::Folder { name, depth, .. } => {
                let beside = other.as_ref().map_or(0.0, |other| other.width() + RIGHT);
                let room = width - INSET - RIGHT - indent(*depth) - ARROW - beside;
                (name.as_str(), room)
            }
            Row::File { depth, .. } => (self.shows.name(place), room - indent(*depth) - ARROW),
            Row::Found(_) => (self.shows.name(place), room),
        };
        let (shown, layout) = shorten_middle(name, look::TEXT, room, text);
        let cut = shown != name;
        let other = match row {
            Row::Found(file) => Some(shorten(&file.folders(), look::SMALL_TEXT, room, text).1),
            _ => other,
        };
        Measured {
            name: layout,
            cut,
            #[cfg(test)]
            shown,
            other,
        }
    }

    /// Why an empty list is empty.
    pub fn empty_words(&self) -> String {
        if self.shows.waiting {
            String::new()
        } else if self.shows.searches() {
            format!("Nothing called “{}”.", self.shows.typed.trim())
        } else {
            NO_FOLDERS.into()
        }
    }

    /// Where a row is, from the top of the list.
    fn top(&self, place: usize) -> f32 {
        place as f32 * self.shows.row_height()
    }
}

/// What is written beside a folder that cannot be looked through.
pub fn why(lost: Lost) -> &'static str {
    match lost {
        Lost::NotConnected => NOT_CONNECTED,
        Lost::NoAccess => NO_ACCESS,
    }
}

/// A sound file's name without its ending. `None` if it has no ending of a sound file.
fn stem(name: &str) -> Option<&str> {
    let (stem, ending) = name.rsplit_once('.')?;
    let known = fq_media::EXTENSIONS;
    let known = known.iter().any(|known| ending.eq_ignore_ascii_case(known));
    (known && !stem.is_empty()).then_some(stem)
}

fn indent(depth: u8) -> f32 {
    f32::from(depth) * LEVEL
}

fn depth(row: &Row) -> u8 {
    match row {
        Row::Folder { depth, .. } | Row::File { depth, .. } => *depth,
        Row::Found(_) => 0,
    }
}

fn depth_of(row: &Row) -> Option<u8> {
    matches!(row, Row::Folder { .. }).then(|| depth(row))
}

/// A name that loses its middle if it is too long, because its end often tells two files
/// apart. Returns what is shown.
pub fn shorten_middle(
    text: &str,
    style: TextStyle,
    width: f32,
    system: &mut TextSystem,
) -> (String, TextLayout) {
    let whole = system.layout(text, style, None);
    if whole.width() <= width {
        return (text.to_owned(), whole);
    }
    let letters: Vec<_> = text.chars().collect();
    let mut cut = |kept: usize| {
        // With little room, the end gets most of it.
        let end = if kept >= 16 {
            8
        } else {
            (kept - (kept / 2).min(3)).min(8)
        };
        let start: String = letters[..kept - end].iter().collect();
        let end: String = letters[letters.len() - end..].iter().collect();
        let shown = format!("{}…{end}", start.trim_end());
        let layout = system.layout(&shown, style, None);
        (shown, layout)
    };
    // The most letters that fit. "…" alone is shown even if it does not.
    let (mut fits, mut too_many) = (0, letters.len());
    while too_many - fits > 1 {
        let middle = (fits + too_many) / 2;
        if cut(middle).1.width() <= width {
            fits = middle;
        } else {
            too_many = middle;
        }
    }
    cut(fits)
}

impl Widget for FileList {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let width = Self::full(max.w);
        if self.width != width {
            self.width = width;
            self.measured.clear();
            self.message = None;
        }
        let (first, after) = self.in_view();
        self.measured
            .retain(|place, _| (first..after).contains(place));
        for place in first..after {
            if !self.measured.contains_key(&place) {
                let measured = self.measure(place, width, ctx.text);
                self.measured.insert(place, measured);
            }
        }
        if self.last.is_none() {
            self.last = Some(ctx.text.layout(ADD_FOLDER, look::TEXT, None));
        }
        let [button, menu] = ctx.children()[..] else {
            return Size::new(max.w, 0.0);
        };
        ctx.layout_child(menu, Size::new(0.0, 0.0));
        ctx.place_child(menu, self.menu_at[0], self.menu_at[1]);
        if self.shows.count() > 0 {
            return Size::new(max.w, self.top(self.shows.count()));
        }
        let words = self.empty_words();
        let room = width - 2.0 * INSET;
        let message = self
            .message
            .get_or_insert_with(|| ctx.text.layout(&words, look::TEXT, Some(room)));
        let mut height = message.height() + 2.0 * RIGHT;
        if !self.shows.searches() {
            let x = INSET - look::RING_REACH;
            let size = ctx.layout_child(button, Size::new(room, look::CONTROL_HEIGHT));
            ctx.place_child(button, x, height);
            height += size.h + RIGHT;
        }
        Size::new(max.w, height)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let width = Self::full(ctx.size().w);
        let inside = |[x, y]: [f32; 2]| [x + look::RING_REACH, y];
        match *event {
            Event::PointerDown { point, clicks, .. } => {
                ctx.request_focus();
                let at = self.at(inside(point), width);
                self.press = at.map(|(place, part)| {
                    let row = self.shows.rows.get(place);
                    Press {
                        place,
                        part,
                        pull: Pull::new(point),
                        clicks,
                        row: row.map(Row::path),
                        file: row.and_then(Row::file).cloned(),
                    }
                });
                ctx.redraw();
            }
            Event::PointerMove { point } => {
                if self.pointer.replace(point) != Some(point) {
                    ctx.redraw();
                }
                let Some(press) = &mut self.press else {
                    return Handled::Yes;
                };
                if press.pull.moved(point, press.part == Part::Name)
                    && let Some(file) = press.file.clone()
                {
                    self.ask(Asked::Dragged(file, point), ctx);
                }
            }
            Event::PointerUp { point } => {
                let Some(press) = self.press.take() else {
                    return Handled::No;
                };
                ctx.redraw();
                let file = press.file;
                if press.pull.dragging {
                    if let Some(file) = file {
                        self.ask(Asked::Dragged(file, point), ctx);
                        self.ask(Asked::Dropped(true), ctx);
                    }
                    return Handled::Yes;
                }
                let under = self.at(inside(point), width);
                if under != Some((press.place, press.part)) {
                    return Handled::Yes;
                }
                let silences = self.playing_place() == Some(press.place);
                self.choose(press.place, ctx);
                match file {
                    Some(file) if press.part == Part::Add => self.ask(Asked::Add(file), ctx),
                    Some(_) if press.part == Part::Hear && silences => {
                        self.ask(Asked::Silence, ctx);
                    }
                    Some(file) if press.clicks % 2 == 0 && press.part == Part::Name => {
                        self.ask(Asked::Use(file), ctx);
                    }
                    Some(file) => self.ask(Asked::Hear(file), ctx),
                    None => self.open_row(press.place, ctx),
                }
            }
            Event::SecondaryDown { point, .. } => {
                let Some((place, _)) = self.at(inside(point), width) else {
                    return Handled::No;
                };
                let asked = match self.shows.rows.get(place) {
                    Some(Row::Folder { path, depth: 0, .. }) => Asked::Menu(path.clone()),
                    Some(row) => match row.file() {
                        Some(file) => Asked::FileMenu(file.clone()),
                        None => return Handled::No,
                    },
                    None => return Handled::No,
                };
                self.menu_at = point;
                self.choose(place, ctx);
                self.ask(asked, ctx);
            }
            Event::PointerCancel => {
                if self.press.take().is_some_and(|press| press.pull.dragging) {
                    self.ask(Asked::Dropped(false), ctx);
                }
                ctx.redraw();
            }
            Event::KeyDown {
                key: Key::Escape, ..
            } if self.press.is_some() => {
                if self.press.take().is_some_and(|press| press.pull.dragging) {
                    self.ask(Asked::Dropped(false), ctx);
                }
                ctx.redraw();
            }
            // The menu of a file, as the other button opens it.
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                ..
            } if modifiers
                == Modifiers {
                    shift: true,
                    ..Modifiers::default()
                } =>
            {
                let Some(place) = self.place else {
                    return Handled::No;
                };
                let file = self.shows.rows.get(place).and_then(|row| row.file());
                let Some(file) = file.cloned() else {
                    return Handled::No;
                };
                self.menu_at = [INSET, self.top(place) + self.shows.row_height()];
                self.ask(Asked::FileMenu(file), ctx);
            }
            Event::KeyDown { key, modifiers, .. } if modifiers == Modifiers::default() => {
                return self.key(key, ctx);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let area = Self::across(rect);
        if self.shows.count() == 0 {
            if let Some(message) = &self.message {
                let line = Rect::new(
                    area.x + INSET,
                    rect.y + RIGHT,
                    area.w - 2.0 * INSET,
                    message.height(),
                );
                draw_text(scene, message, line, theme.faint_text());
            }
            return;
        }
        let height = self.shows.row_height();
        let hovered = self.pointer.filter(|_| ctx.hovered());
        let hovered = hovered.and_then(|[x, y]| self.at([x + look::RING_REACH, y], area.w));
        let back = |place: usize, scene: &mut Scene| {
            let width = area.w - 2.0 * ROW_INSET;
            let row = Rect::new(area.x + ROW_INSET, rect.y + self.top(place), width, height);
            if self.place == Some(place) || hovered.is_some_and(|(under, _)| under == place) {
                scene.fill(row, look::RADIUS, theme.chosen_row());
            }
        };
        for (&place, measured) in &self.measured {
            let Some(row) = self.shows.rows.get(place) else {
                continue;
            };
            back(place, scene);
            let under = hovered.is_some_and(|(under, _)| under == place);
            let line = Rect::new(area.x, rect.y + self.top(place), area.w, height);
            paint_row(scene, theme, line, row, measured, self.is_faint(row));
            if row.file().is_some()
                && let Some(own) = self.shows.marks.get(&Marked::File(row.path()))
            {
                let at = [line.x + line.w - MARKS_IN, line.y];
                paint_marks(scene, theme, at, own);
            }
            let middle = line.y + line.h / 2.0;
            let centre = |part| area.x + self.button_left(place, part, area.w) + BUTTON / 2.0;
            if self.playing_place() == Some(place) {
                let sign = if self.waits { dots } else { square };
                sign(scene, [centre(Part::Hear), middle], theme.text());
            } else if self.can_hear(place) {
                triangle(scene, [centre(Part::Hear), middle], theme.text());
            }
            if under && row.file().is_some() {
                plus(scene, [centre(Part::Add), middle], theme.text());
            }
        }
        if self.shows.has_last_row()
            && let Some(last) = &self.last
        {
            let place = self.shows.rows.len();
            back(place, scene);
            let y = rect.y + self.top(place);
            plus(
                scene,
                [area.x + INSET + 4.0, y + ROW / 2.0],
                theme.faint_text(),
            );
            let line = Rect::new(
                area.x + INSET + ARROW + 4.0,
                y + (ROW - last.height()) / 2.0,
                area.w - INSET - ARROW,
                last.height(),
            );
            draw_text(scene, last, line, theme.faint_text());
        }
        if ctx.shows_ring()
            && let Some(place) = self.place
        {
            let reach = look::RING_REACH;
            let inside = Rect::new(
                area.x + reach,
                rect.y + self.top(place) + reach,
                area.w - 2.0 * reach,
                height - 2.0 * reach,
            );
            look::ring(scene, theme, inside, look::NOTE_RADIUS);
        }
    }

    fn help(&self) -> Option<Help> {
        let [x, y] = self.pointer?;
        let (place, _) = self.at([x + look::RING_REACH, y], self.width)?;
        let row = self.shows.rows.get(place)?;
        let about = match self.shows.lost(row) {
            Some(Lost::NoAccess) => HOW_TO_ALLOW,
            _ if row.file().is_some()
                || self
                    .measured
                    .get(&place)
                    .is_some_and(|measured| measured.cut) =>
            {
                ""
            }
            _ => return None,
        };
        Some(Help {
            name: row.path().display().to_string(),
            about: about.into(),
            ..Help::default()
        })
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.press.as_ref().is_some_and(|press| press.pull.dragging) {
            return PointerShape::Grabbing;
        }
        let [x, y] = at.point;
        let under = self.at([x + look::RING_REACH, y], Self::full(at.size.w));
        if under.is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
        node.set_label("Your sound files");
    }
}

impl FileList {
    pub(crate) fn is_faint(&self, row: &Row) -> bool {
        self.shows.lost(row).is_some()
            || row
                .file()
                .is_some_and(|_| self.shows.failed.contains(&row.path()))
    }
}

fn paint_row(
    scene: &mut Scene,
    theme: Theme,
    area: Rect,
    row: &Row,
    measured: &Measured,
    faint: bool,
) {
    let color = if faint {
        theme.faint_text()
    } else {
        theme.text()
    };
    let write = |x: f32, y: f32, layout: &TextLayout, color: Color, scene: &mut Scene| {
        let line = Rect::new(x, y, (area.x + area.w - x).max(0.0), layout.height());
        draw_text(scene, layout, line, color);
    };
    let middle = area.y + (area.h - measured.name.height()) / 2.0;
    match row {
        Row::Folder { depth, open, .. } => {
            let x = area.x + INSET + indent(*depth);
            arrow(
                scene,
                [x + 4.0, area.y + area.h / 2.0],
                *open,
                theme.faint_text(),
            );
            write(x + ARROW, middle, &measured.name, color, scene);
            if let Some(why) = &measured.other {
                let x = area.x + area.w - RIGHT - why.width();
                let y = area.y + (area.h - why.height()) / 2.0;
                write(x, y, why, theme.faint_text(), scene);
            }
        }
        Row::File { depth, .. } => {
            let x = area.x + INSET + indent(*depth) + ARROW;
            write(x, middle, &measured.name, color, scene);
        }
        Row::Found(_) => {
            let other = measured.other.as_ref();
            let both = measured.name.height() + other.map_or(0.0, TextLayout::height);
            let top = area.y + (area.h - both) / 2.0;
            write(area.x + INSET, top, &measured.name, color, scene);
            if let Some(folders) = other {
                let y = top + measured.name.height();
                write(area.x + INSET, y, folders, theme.faint_text(), scene);
            }
        }
    }
}

/// ■.
fn square(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    scene.fill(Rect::new(x - 4.0, y - 4.0, 8.0, 8.0), 0.0, color);
}

/// "…", in the place of ■.
pub fn dots(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    for across in [-5.0, 0.0, 5.0] {
        let dot = Rect::new(x + across - 1.25, y - 1.25, 2.5, 2.5);
        scene.fill(dot, 1.25, color);
    }
}

/// ▸, filled in lines.
fn triangle(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    for step in 0..8 {
        let left = x - 3.0 + step as f32;
        let reach = 4.5 * (1.0 - step as f32 / 8.0);
        scene.fill(Rect::new(left, y - reach, 1.0, 2.0 * reach), 0.0, color);
    }
}

/// ▸ for a closed folder, and ▾ for an open one.
fn arrow(scene: &mut Scene, [x, y]: [f32; 2], open: bool, color: Color) {
    const REACH: f32 = 3.5;
    let points = if open {
        [[x - REACH, y - 2.0], [x, y + 2.0], [x + REACH, y - 2.0]]
    } else {
        [[x - 2.0, y - REACH], [x + 2.0, y], [x - 2.0, y + REACH]]
    };
    for ends in points.windows(2) {
        scene.push(Primitive::Line {
            from: ends[0],
            to: ends[1],
            width: 1.5,
            color,
        });
    }
}

fn plus(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    const REACH: f32 = 4.5;
    for (from, to) in [
        ([x - REACH, y], [x + REACH, y]),
        ([x, y - REACH], [x, y + REACH]),
    ] {
        scene.push(Primitive::Line {
            from,
            to,
            width: 1.25,
            color,
        });
    }
}

/// What can be done with one of the user's folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    LookAgain,
    Remove,
}

/// The list and what it holds.
pub fn add(tree: &mut fq_ui::tree::Tree, parent: WidgetId) -> [WidgetId; 3] {
    let list = tree.add(parent, FileList::default());
    let button = tree.add(list, Button::new("Add folder…"));
    let menu = tree.add(list, MenuButton::at_pointer("Folder"));
    [list, button, menu]
}

#[cfg(test)]
impl FileList {
    /// Where a row is, from the top left of the list: its name, or its ＋.
    pub fn point_of(&self, place: usize, part: Part, width: f32) -> [f32; 2] {
        let x = match part {
            Part::Name => INSET + ARROW + 4.0,
            _ => self.button_left(place, part, Self::full(width)) + BUTTON / 2.0,
        };
        [
            x - look::RING_REACH,
            self.top(place) + self.shows.row_height() / 2.0,
        ]
    }

    pub fn measured_count(&self) -> usize {
        self.measured.len()
    }

    /// Each name in view as it is written, which may be cut.
    pub fn cut(&self, place: usize) -> bool {
        self.measured
            .get(&place)
            .is_some_and(|measured| measured.cut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_loses_its_middle_and_keeps_its_end() {
        let mut text = TextSystem::default();
        let name = "Dusty kick layered and resampled twice_04.wav";
        let whole = text.layout(name, look::TEXT, None).width();
        let (shown, short) = shorten_middle(name, look::TEXT, whole, &mut text);
        assert!(shown == name && short.width() == whole);
        for room in [160.0, 100.0, 60.0, 0.0] {
            let (shown, short) = shorten_middle(name, look::TEXT, room, &mut text);
            assert!(shown != name);
            assert!(short.width() <= room.max(14.0), "{room}");
        }
    }
}
