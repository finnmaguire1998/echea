//! The list of tracks: a row for each one, with its name, mute, volume and menu, and its
//! clips on the timeline beside them.
//!
//! It never changes the song. It shows what the studio tells it to, and turns what people
//! do into [`Request`]s.

use std::{cell::RefMut, collections::BTreeSet, ops::Range};

use fq_devices::drum_kit;
use fq_format::SongId;
use fq_gfx::{Color, Rect, Scene, TextLayout, TextStyle, TextSystem};
use fq_model::{PresetId, Song, Track, TrackId, TrackInfo};
use fq_ui::{
    accesskit,
    button::Button,
    icon::Icon,
    look,
    menu::{MenuButton, MenuItem},
    scroll::ScrollArea,
    slider::Slider,
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Services, Size, Tree, Widget, WidgetId,
    },
    turn::Turn,
};

use crate::loudness::Line;
use crate::movement;
use crate::reflow::Reflow;
use crate::{
    clears::Clears,
    mixer::is_heard,
    row_height::{Height, Heights},
    shell::{MARGIN, STRIP},
    song_area::{Parts, STRIP_INSET, SongArea, TrackMenu, draw_text},
    sound_panel::sound_name,
    timeline::{RULER, RowView, Ruler, Shared, Timeline},
};

/// Everything to the left of the timeline.
pub const LEFT: f32 = 248.0;
const ROW: f32 = Height::Normal.points();
/// The row of "Add track", and the space that the field for a name needs.
const LOW_ROW: f32 = 36.0;
/// Above and below the field for a name, in its row.
const LOW_INSET: f32 = (LOW_ROW - look::CONTROL_HEIGHT) / 2.0;
/// The edge in the track's colour.
const EDGE: f32 = 2.0;
/// Where a row's name starts, clear of the arrow.
const NAME_START: f32 = 20.0;
/// The arrow that folds a row, after the edge.
const ARROW: f32 = 16.0;
/// How far down the arrow is in a row that also says what the track plays.
const ARROW_DOWN: f32 = 3.0;
/// How much of its colour that line keeps where the level does not reach.
const FAINT_EDGE: f32 = 0.3;
/// Above and below the clips in their row.
const CLIP_INSET: f32 = 2.0;
/// The lines under rows, and between the list and the timeline.
pub const LINE: f32 = 1.0;
/// Where the line between the list and the timeline is in the song. It is as far from the
/// clips as they are from the edges of their rows.
pub const DIVIDE: f32 = LEFT - CLIP_INSET - LINE;

// Where things are in a row, from the left of the song. The list itself starts this much
// further in.
const SHIFT: f32 = look::RING_REACH;
/// The room that a padlock takes after a name.
const PADLOCK: f32 = 18.0;
/// Between a name and the mute button.
const NAME_GAP: f32 = 8.0;
const MUTE: f32 = 102.0;
const VOLUME: f32 = 134.0;
const VOLUME_WIDTH: f32 = 72.0;
const MENU: f32 = 214.0;
/// The mute and menu buttons are square.
const SQUARE: f32 = look::CONTROL_HEIGHT;
/// Volume moves in steps of this many decibels.
const VOLUME_STEP: f64 = 0.5;

/// The most characters of a name in the status line.
const NAME_IN_STATUS: usize = 24;
pub const FULL: &str = "A song can have 16 tracks for now.";

/// What a row's menu has, in its order.
const CHOICES: [Choice; 8] = [
    Choice::Rename,
    Choice::Duplicate,
    Choice::DuplicateEmpty,
    Choice::Lock,
    Choice::Up,
    Choice::Down,
    Choice::Delete,
    Choice::PlayedBy,
];

/// What "Add track" has, in its order: the name and type of each instrument.
pub const INSTRUMENTS: [(&str, &str); 2] = [("Synth", Track::SYNTH), ("Drums", drum_kit::ID)];

/// What it has after those, which opens a window to choose files.
pub const SOUND_FILE: &str = "Sound file…";
pub const PLAYED_FILE: &str = "Sound file played by notes…";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Rename,
    Duplicate,
    /// A copy with the same sound and mix, and one empty clip.
    DuplicateEmpty,
    /// Locks the track, or unlocks it.
    Lock,
    Up,
    Down,
    Delete,
    /// Which keyboard plays the track.
    PlayedBy,
}

/// What someone asked for. Tracks are given by their place in the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    /// The name was clicked.
    Open(usize),
    /// The name is being dragged with Command and Option.
    DragOut(usize),
    /// The strip's menu.
    Choose(usize),
    /// Choose the track above or below.
    Step(isize),
    Rename(usize),
    /// Renaming ended. `keep` is false after Escape.
    Renamed {
        keep: bool,
    },
    Mute(usize),
    ClearSolo,
    ClearMutes,
    Volume(usize, f32),
    ResetVolume(usize),
    /// The row's arrow.
    NextHeight(usize),
    Menu(usize, Choice),
    /// With an instrument of this type.
    Add(&'static str),
    /// With sound files to choose, which go in the song.
    AddSound,
    /// With sound files to choose, which notes play.
    AddPlayed,
}

struct Row {
    name: WidgetId,
    arrow: WidgetId,
    mute: WidgetId,
    volume: WidgetId,
    menu: WidgetId,
    /// Its part of the timeline.
    clips: WidgetId,
}

/// The coloured line beside a track: whole, or faint with its level rising from the bottom.
fn paint_edge(edge: Rect, color: Color, line: Option<Line>, scene: &mut Scene) {
    let line = line.filter(|line| line.turned > 0.0);
    let Some(Line { turned, level }) = line else {
        scene.fill(edge, 0.0, color);
        return;
    };
    scene.fill(
        edge,
        0.0,
        color.with_opacity(1.0 - turned * (1.0 - FAINT_EDGE)),
    );
    let tall = level * edge.h;
    if tall > 0.0 {
        let level = Rect::new(edge.x, edge.y + edge.h - tall, edge.w, tall);
        scene.fill(level, 0.0, color.with_opacity(turned));
    }
}

/// The widgets. There are always enough rows for the most tracks, and those that are not
/// needed are hidden. A row belongs to a place in the list, not to a track.
pub struct TrackList {
    song: WidgetId,
    scroll: WidgetId,
    rows_area: WidgetId,
    rows: Vec<Row>,
    add: WidgetId,
    rename: WidgetId,
    field: WidgetId,
    strip_menu: WidgetId,
    strip_clips: WidgetId,
    turn_loop: WidgetId,
    ruler: WidgetId,
    clears: Clears,
    timeline: Shared,
    /// What is shown.
    infos: Vec<TrackInfo>,
    ids: Vec<TrackId>,
    reflow: Reflow<Option<TrackId>, SongId>,
    /// The tracks that are heard instead of all, if there are any.
    solo: BTreeSet<TrackId>,
    chosen: usize,
}

impl TrackList {
    /// Adds every widget below `parent`, in the order that Tab follows.
    /// `turn_loop` is the button in the corner above the tracks.
    pub fn new(tree: &mut Tree, parent: WidgetId, turn_loop: Button) -> Self {
        let timeline = Shared::new(Timeline::new().into());
        let song = tree.add(parent, SongArea::new(timeline.clone()));
        let turn_loop = tree.add(song, turn_loop);
        let clears = Clears::new(tree, song);
        let ruler = tree.add(song, Ruler(timeline.clone()));
        let scroll = tree.add(song, ScrollArea::new("Tracks"));
        let rows_area = tree.add(scroll, Rows::new(timeline.clone()));
        let mut rows: Vec<_> = (0..Song::MOST_TRACKS)
            .map(|_| Row {
                name: tree.add(rows_area, Name::default()),
                arrow: tree.add(rows_area, Arrow::new(Height::Normal)),
                mute: tree.add(rows_area, mute_button(false)),
                volume: tree.add(rows_area, Volume::new()),
                menu: tree.add(rows_area, row_menu()),
                clips: WidgetId(0),
            })
            .collect();
        let rename = tree.add(rows_area, Rename);
        let field = tree.add(rename, TextField::new("Name of the track", ""));
        let add = tree.add(rows_area, AddTrack::new());
        for (place, row) in rows.iter_mut().enumerate() {
            let clips = RowView::new(timeline.clone(), Some(place), CLIP_INSET);
            row.clips = tree.add(rows_area, clips);
        }
        let strip_menu = tree.add(song, TrackMenu::new());
        let strip_clips = tree.add(song, RowView::new(timeline.clone(), None, STRIP_INSET));
        let area = tree.get_mut::<SongArea>(song);
        area.expect("this widget is the song area").parts = Some(Parts {
            turn_loop,
            clears: [clears.solo, clears.mutes],
            ruler,
            list: scroll,
            menu: strip_menu,
            clips: strip_clips,
        });
        Self {
            song,
            scroll,
            rows_area,
            rows,
            add,
            rename,
            field,
            strip_menu,
            strip_clips,
            turn_loop,
            ruler,
            clears,
            timeline,
            infos: Vec::new(),
            ids: Vec::new(),
            reflow: Reflow::default(),
            solo: BTreeSet::new(),
            chosen: 0,
        }
    }

    /// The widget that holds all the others.
    pub fn id(&self) -> WidgetId {
        self.song
    }

    pub fn field(&self) -> WidgetId {
        self.field
    }

    pub fn turn_loop(&self) -> WidgetId {
        self.turn_loop
    }

    /// Where the last layout put the list with "+ Add track", the clips, and the loop in
    /// the ruler with its button. A song that is a strip has only its clips.
    pub fn areas(&self, tree: &Tree) -> [Option<Rect>; 3] {
        let song = tree.rect(self.song);
        if !self.is_shown(tree) {
            return [None, Some(tree.rect(self.strip_clips)), None];
        }
        let (ruler, button) = (tree.rect(self.ruler), tree.rect(self.turn_loop));
        let top = ruler.y + ruler.h;
        let height = song.y + song.h - top;
        let list = Rect::new(song.x, top, ruler.x - song.x, height);
        let clips = Rect::new(ruler.x, top, ruler.w, height);
        let across = ruler.x + ruler.w - button.x;
        let turns = Rect::new(button.x, ruler.y, across, ruler.h);
        [Some(list), Some(clips), Some(turns)]
    }

    /// Lights "Clear solo" and "Clear mutes" above the tracks.
    pub fn show_clears(&mut self, tree: &mut Tree, lit: [bool; 2]) {
        self.clears.show(tree, lit);
    }

    #[cfg(test)]
    pub fn clears(&self) -> [WidgetId; 2] {
        [self.clears.solo, self.clears.mutes]
    }

    #[cfg(test)]
    pub fn lit(&self) -> [bool; 2] {
        self.clears.lit()
    }

    /// What the ruler and the clips show. Do not keep this while the tree is used.
    pub fn timeline(&self) -> RefMut<'_, Timeline> {
        self.timeline.borrow_mut()
    }

    /// Whether the timeline is scrolling under a drag.
    pub fn timeline_scrolls(&self) -> bool {
        self.timeline.borrow().is_auto_scrolling()
    }

    pub fn timeline_is_fading(&self) -> bool {
        self.timeline.borrow().is_fading()
    }

    /// The part of the timeline that belongs to the chosen track, in the list or the strip.
    pub fn chosen_clips(&self, tree: &Tree) -> WidgetId {
        if self.is_shown(tree) {
            self.rows[self.chosen].clips
        } else {
            self.strip_clips
        }
    }

    /// Whether this is part of the timeline that the keyboard can reach.
    pub fn is_timeline(&self, id: WidgetId) -> bool {
        id == self.strip_clips || self.rows.iter().any(|row| row.clips == id)
    }

    /// Whether the list stays where it is, even if a track that gets the keyboard is out
    /// of sight.
    pub fn set_still(&self, tree: &mut Tree, still: bool) {
        let rows = tree.get_mut::<Rows>(self.rows_area);
        rows.expect("this widget holds the rows").still = still;
    }

    /// The volume of every track, with its place.
    pub fn knob_controls(&self) -> impl Iterator<Item = (WidgetId, usize)> {
        let rows = self.rows.iter().take(self.infos.len()).enumerate();
        rows.map(|(place, row)| (row.volume, place))
    }

    /// The name, mute, volume, menu and clips of the track at this place.
    pub fn controls(&self, place: usize) -> [WidgetId; 5] {
        let row = &self.rows[place];
        [row.name, row.mute, row.volume, row.menu, row.clips]
    }

    /// Which tracks are heard instead of all. It takes effect when the song is next shown.
    pub fn set_solo(&mut self, solo: &BTreeSet<TrackId>) {
        self.solo.clone_from(solo);
        self.timeline.borrow_mut().set_solo(solo);
    }

    /// Folds rows or makes them tall. The top of the row at `anchor` stays where it is
    /// in the window, if the list can scroll that far. Lay out afterwards.
    pub fn set_heights(&self, tree: &mut Tree, heights: Heights, anchor: usize) {
        let scroll = tree.get_mut::<ScrollArea>(self.scroll);
        let scroll = scroll.expect("this widget scrolls");
        let mut timeline = self.timeline.borrow_mut();
        let to = timeline.change_heights(heights, anchor, scroll.scroll());
        drop(timeline);
        scroll.set_scroll(to);
        self.show_arrows(tree);
    }

    /// Makes each arrow point the way that its row is.
    fn show_arrows(&self, tree: &mut Tree) {
        let timeline = self.timeline.borrow();
        for (place, row) in self.rows.iter().enumerate().take(self.infos.len()) {
            let arrow = tree.get_mut::<Arrow>(row.arrow);
            let arrow = arrow.expect("this widget is an arrow");
            let folded = timeline.span(place).1 < ROW;
            if arrow.folded != folded {
                *arrow = Arrow::new(if folded {
                    Height::Folded
                } else {
                    Height::Normal
                });
            }
        }
    }

    /// Whether Option was held for the latest press of this row's arrow.
    pub fn option_held(&self, tree: &Tree, place: usize) -> bool {
        let arrow = tree.get::<Arrow>(self.rows[place].arrow);
        arrow.is_some_and(|arrow| arrow.all)
    }

    /// Shows the song's tracks as they are now.
    pub fn show(&mut self, tree: &mut Tree, song: &Song, chosen: TrackId) {
        let old = std::mem::take(&mut self.infos);
        let tracks = song.tracks();
        self.infos = tracks.map(|(_, track)| track.info().clone()).collect();
        self.ids = song.tracks().map(|(id, _)| id).collect();
        self.chosen = place_of(song, chosen).unwrap_or(0);
        let count = self.infos.len();
        let rows = self.rows.iter().zip(song.tracks());
        for (place, (row, (id, track))) in rows.enumerate() {
            let info = track.info();
            let name = tree.get_mut::<Name>(row.name);
            let name = name.expect("this widget is a name");
            name.show(track, !is_heard(&self.solo, id, info));
            name.key = (id.number() % 256) as u8;
            if old.get(place).is_none_or(|old| old.muted != info.muted) {
                let button = tree.get_mut(row.mute);
                *button.expect("this widget is a button") = mute_button(info.muted);
            }
            let volume = tree.get_mut::<Volume>(row.volume);
            let volume = volume.expect("this widget is a volume");
            volume.0.set_value(info.volume_db.into());
            let items = menu_items(place, count, Copies::of(song, id), track.is_locked());
            let menu = tree.get_mut::<MenuButton>(row.menu);
            let menu = menu.expect("this widget is a menu");
            if menu.items() != items {
                menu.set_items(items);
            }
        }
        if (old.len() < Song::MOST_TRACKS) != (count < Song::MOST_TRACKS) {
            let add = tree.get_mut::<AddTrack>(self.add);
            let add = add.expect("this widget adds tracks");
            add.is_full = count >= Song::MOST_TRACKS;
        }
        let names = self.infos.iter().map(|info| info.name.clone()).collect();
        let menu = tree.get_mut::<TrackMenu>(self.strip_menu);
        let menu = menu.expect("this widget is a menu");
        let chosen = song.tracks().nth(self.chosen);
        menu.show(
            names,
            self.chosen,
            chosen.is_some_and(|(_, t)| t.is_locked()),
        );
        let rows = tree.get_mut::<Rows>(self.rows_area);
        let rows = rows.expect("this widget holds the rows");
        rows.colors = self.infos.iter().map(|info| info.color).collect();
        rows.chosen = self.chosen;
        self.show_arrows(tree);
    }

    /// Nothing slides from what was shown before, as for another song.
    pub fn forget_shown(&mut self) {
        self.reflow.forget();
    }

    /// Slides the rows whose tracks have changed places. Call it after each layout.
    pub fn follow(&mut self, tree: &mut Tree, song: SongId) {
        let is_shown = self.is_shown(tree);
        let rows = self.ids.iter().zip(&self.rows);
        let mut rows: Vec<_> = rows
            .map(|(id, row)| {
                let [name, mute, volume, menu, clips] =
                    [row.name, row.mute, row.volume, row.menu, row.clips];
                // The clips first, because they are as high as the row.
                (Some(*id), vec![clips, name, row.arrow, mute, volume, menu])
            })
            .collect();
        rows.push((None, vec![self.add]));
        self.reflow.follow(tree, is_shown.then_some(song), rows);
    }

    /// What an action asks for, if the widget is one of these.
    pub fn respond(&self, id: WidgetId, action: &Action) -> Option<Request> {
        let renamed = |keep| Some(Request::Renamed { keep });
        match action {
            Action::Pressed if id == self.clears.solo => return Some(Request::ClearSolo),
            Action::Pressed if id == self.clears.mutes => return Some(Request::ClearMutes),
            Action::Chosen(item) if id == self.add => {
                let kind = INSTRUMENTS.get(*item).map(|(_, kind)| Request::Add(kind));
                let files = match item.saturating_sub(INSTRUMENTS.len()) {
                    0 => Request::AddSound,
                    _ => Request::AddPlayed,
                };
                return Some(kind.unwrap_or(files));
            }
            Action::Submitted if id == self.field => return renamed(true),
            Action::Submitted if id == self.rename => return renamed(true),
            Action::Pressed if id == self.rename => return renamed(false),
            Action::ValueChanged(by) if id == self.rows_area => {
                return Some(Request::Step(*by as isize));
            }
            Action::Chosen(place) if id == self.strip_menu => {
                return Some(Request::Choose(*place));
            }
            _ => {}
        }
        let (place, row) = self.row_of(id)?;
        match action {
            Action::Selected(_) if id == row.name => Some(Request::Open(place)),
            Action::Lifted(_) if id == row.name => Some(Request::DragOut(place)),
            Action::Submitted if id == row.name => Some(Request::Rename(place)),
            Action::Pressed if id == row.mute => Some(Request::Mute(place)),
            Action::Pressed if id == row.arrow => Some(Request::NextHeight(place)),
            Action::ValueChanged(value) if id == row.volume => {
                Some(Request::Volume(place, *value as f32))
            }
            Action::Submitted if id == row.volume => Some(Request::ResetVolume(place)),
            Action::Chosen(item) if id == row.menu => Some(Request::Menu(place, CHOICES[*item])),
            _ => None,
        }
    }

    fn row_of(&self, id: WidgetId) -> Option<(usize, &Row)> {
        let mut rows = self.rows.iter().enumerate();
        rows.find(|(_, row)| row.ids().contains(&id))
    }

    /// What of the list a right-click on `hit` was about.
    pub fn pointed(&self, tree: &Tree, hit: WidgetId, [_, y]: [f32; 2]) -> Option<TrackPointed> {
        let mut rows = self.rows.iter().enumerate().take(self.infos.len());
        if let Some((place, _)) = rows.find(|(_, row)| row.name == hit) {
            return Some(TrackPointed::Track(place));
        }
        // The name of the chosen track, where there is no room for the list.
        if hit == self.strip_menu {
            return Some(TrackPointed::Track(self.chosen));
        }
        if hit != self.rows_area || !self.is_shown(tree) {
            return None;
        }
        let top = tree.rect(self.rows_area).y;
        // The ruler is above the rows.
        // Nor is any room that was left above the first row.
        if y < tree.rect(self.song).y + RULER || y < top + self.timeline.borrow().span(0).0 {
            return None;
        }
        let place = self.timeline.borrow().place_at(y - top);
        Some(if place < self.infos.len() {
            TrackPointed::Track(place)
        } else {
            TrackPointed::Below
        })
    }

    /// Whether Tab passes this by, because it belongs to a track that is not chosen.
    pub fn is_skipped(&self, id: WidgetId) -> bool {
        self.row_of(id)
            .is_some_and(|(place, _)| place != self.chosen)
    }

    /// The same control in another row, if this one is in a row.
    pub fn counterpart(&self, id: WidgetId, place: usize) -> Option<WidgetId> {
        let (_, row) = self.row_of(id)?;
        let which = row.ids().iter().position(|other| *other == id)?;
        Some(self.rows[place].ids()[which])
    }

    /// Puts a field with all of the name chosen in place of a track's name. It can take
    /// the keyboard after the next layout.
    pub fn start_renaming(&self, tree: &mut Tree, place: usize, services: &mut Services) {
        self.set_renaming(tree, Some(place));
        let name = &self.infos[place].name;
        tree.change::<TextField>(self.field, services, |field, ctx| {
            field.set_text(name, ctx);
            let all = Event::KeyDown {
                key: Key::Character('a'),
                modifiers: Modifiers {
                    command: true,
                    ..Modifiers::default()
                },
                repeat: false,
            };
            let _ = field.event(ctx, &all);
        });
    }

    /// Shows the name again. Returns what was typed.
    pub fn stop_renaming(&self, tree: &mut Tree) -> String {
        self.set_renaming(tree, None);
        let field = tree.get::<TextField>(self.field);
        field.expect("this widget is a field").text().to_owned()
    }

    fn set_renaming(&self, tree: &mut Tree, place: Option<usize>) {
        let rows = tree.get_mut::<Rows>(self.rows_area);
        rows.expect("this widget holds the rows").renaming = place;
    }

    /// Whether the last layout had the list, and not a strip.
    pub fn is_shown(&self, tree: &Tree) -> bool {
        tree.rect(self.song).h > STRIP
    }

    /// Whether any of a track's row is on screen. A strip shows only the chosen track.
    pub fn shows_row(&self, tree: &Tree, place: usize) -> bool {
        if !self.is_shown(tree) {
            return place == self.chosen;
        }
        let row = tree.rect(self.controls(place)[4]);
        let list = tree.rect(self.scroll);
        row.y < list.y + list.h && row.y + row.h > list.y
    }

    /// Scrolls just far enough to show the chosen track, and "Add track" if that is next
    /// and there is room. Lay out before and after.
    pub fn reveal(&self, tree: &mut Tree, services: &mut Services) {
        let (top, row) = self.timeline.borrow().span(self.chosen);
        let is_last = self.chosen + 1 == self.infos.len();
        let both = row + LOW_ROW;
        let has_room = tree.rect(self.song).h >= RULER + both + 2.0 * SHIFT;
        let height = if is_last && has_room { both } else { row };
        tree.change::<Rows>(self.rows_area, services, |_, ctx| {
            ctx.show_area(Rect::new(0.0, top, ctx.size().w, height));
        });
    }
}

impl Row {
    /// In the order that Tab follows.
    fn ids(&self) -> [WidgetId; 6] {
        let Self {
            name,
            arrow,
            mute,
            volume,
            menu,
            clips,
        } = *self;
        [name, arrow, mute, volume, menu, clips]
    }
}

impl TrackList {
    /// Where something dropped at this point of the window would land: on a track, or
    /// below them all, which is also the line and the tabs under the song.
    pub fn drop_at(&self, tree: &Tree, point: [f32; 2], below: &[WidgetId]) -> Option<Landing> {
        let song = tree.rect(self.song);
        if below.iter().any(|id| tree.rect(*id).contains(point)) {
            return Some(Landing::New);
        }
        if !song.contains(point) {
            return None;
        }
        if !self.is_shown(tree) {
            return Some(Landing::Track(self.chosen));
        }
        // The rows move as the list scrolls, but the ruler above them stays.
        let y = point[1];
        if y < song.y + RULER {
            return None;
        }
        let y = y - tree.rect(self.rows_area).y;
        let place = self.timeline.borrow().place_at(y);
        Some(if place < self.infos.len() {
            Landing::Track(place)
        } else {
            Landing::New
        })
    }

    /// The grid line at or before this point of the timeline, if the point is on it: on a
    /// row, on the ruler or below the tracks, and not on the names.
    pub fn tick_at(&self, tree: &Tree, [x, y]: [f32; 2]) -> Option<i64> {
        let song = tree.rect(self.song);
        if !self.is_shown(tree) || !song.contains([x, y]) {
            return None;
        }
        let left = tree.rect(self.rows_area).x - SHIFT + LEFT;
        (x >= left).then(|| self.timeline.borrow().line_before(x - left))
    }

    /// Where a clip over these ticks would be drawn in the row at this place, as far as it
    /// is in sight.
    pub fn clip_area(&self, tree: &Tree, place: usize, ticks: Range<i64>) -> Option<Rect> {
        if !self.is_shown(tree) {
            return None;
        }
        let song = tree.rect(self.song);
        let rows = tree.rect(self.rows_area);
        let left = rows.x - SHIFT + LEFT;
        let timeline = self.timeline.borrow();
        let (top, height) = timeline.span(place);
        let [from, to] = [ticks.start, ticks.end].map(|tick| left + timeline.place(tick));
        let (from, to) = (from.max(left), to.min(song.x + song.w));
        let (first, last) = (song.y + RULER, song.y + song.h - height);
        let top = (rows.y + top).min(last).max(first);
        Some(Rect::new(
            from,
            top + 3.0,
            (to - from).max(3.0),
            height - 6.0,
        ))
    }

    /// The part of the window that something would change if it landed there: a row, or the
    /// one that a new track would get. In a strip, all of it.
    pub fn landing_area(&self, tree: &Tree, landing: Landing) -> Rect {
        let song = tree.rect(self.song);
        if !self.is_shown(tree) {
            return song;
        }
        let timeline = self.timeline.borrow();
        let (top, height) = match landing {
            Landing::Track(place) => timeline.span(place),
            Landing::New => (timeline.span(self.infos.len()).0, LOW_ROW),
        };
        let top = tree.rect(self.rows_area).y + top;
        let (first, last) = (song.y + RULER, song.y + song.h - height);
        let width = song.w - MARGIN;
        Rect::new(song.x, top.min(last).max(first), width, height)
    }

    /// Marks where a drag would land, or nowhere.
    pub fn show_drop(&self, tree: &mut Tree, drop: Option<Landing>) {
        let rows = tree.get_mut::<Rows>(self.rows_area);
        rows.expect("this widget holds the rows").drop = drop;
    }
}

/// Where a sound that is dragged would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// The track at this place.
    Track(usize),
    /// A new track.
    New,
}

/// Where a track is in the list.
pub fn place_of(song: &Song, track: TrackId) -> Option<usize> {
    song.tracks().position(|(id, _)| id == track)
}

/// A name for the status line.
pub fn short_name(info: &TrackInfo) -> String {
    let name: String = info.name.chars().take(NAME_IN_STATUS).collect();
    if name.len() < info.name.len() {
        format!("{}…", name.trim_end())
    } else {
        name
    }
}

/// A volume for the status line, such as "Bass: −6.0 dB".
pub fn volume_text(info: &TrackInfo) -> String {
    let name = short_name(info);
    let volume = crate::control::shown(info.volume_db.into(), "dB", true);
    format!("{name}: {volume}")
}

/// The name that a track gets after this was typed, or `None` to keep the old one.
pub fn typed_name(text: &str) -> Option<String> {
    let name: String = text.trim().chars().take(TrackInfo::MOST_NAME).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Text that is no wider than this, which ends in "…" if some was left out.
pub fn shorten(
    text: &str,
    style: TextStyle,
    width: f32,
    system: &mut TextSystem,
) -> (String, TextLayout) {
    let whole = system.layout(text, style, None);
    if whole.width() <= width {
        return (text.to_owned(), whole);
    }
    let ends: Vec<_> = text.char_indices().map(|(end, _)| end).collect();
    let mut cut = |count: usize| {
        let text = format!("{}…", text[..ends[count]].trim_end());
        let layout = system.layout(&text, style, None);
        (text, layout)
    };
    // The most characters that fit. "…" alone is shown even if it does not.
    let (mut fits, mut too_many) = (0, ends.len());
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

/// Lit while the track is muted.
pub fn mute_button(muted: bool) -> Button {
    let button = Button::new("M").width(SQUARE).quiet();
    let button = button.about(
        "Silences this track. Press it again to hear it. Option-click mutes all the others.",
    );
    if muted {
        button.named("Unmute").primary()
    } else {
        button.named("Mute")
    }
}

/// The menu of what can be done with a track.
fn row_menu() -> MenuButton {
    let menu = MenuButton::new("Rename, duplicate, lock, move or delete", Vec::new());
    menu.icon_only(Icon::More).width(SQUARE)
}

/// Which copies of a track there is room for.
#[derive(Clone, Copy)]
pub struct Copies {
    /// With its clips.
    pub whole: bool,
    /// Without them.
    pub empty: bool,
}

impl Copies {
    pub fn of(song: &Song, track: TrackId) -> Self {
        Self {
            whole: song.room_to_copy(track).is_ok(),
            empty: song.room_to_copy_without_clips(track).is_ok(),
        }
    }
}

/// Whether this can be done with the track at this place, of so many.
pub fn can_choose(choice: Choice, place: usize, count: usize, can: Copies) -> bool {
    match choice {
        Choice::Rename | Choice::Lock => true,
        Choice::Duplicate => can.whole,
        Choice::DuplicateEmpty => can.empty,
        Choice::Up => place > 0,
        Choice::Down => place + 1 < count,
        Choice::Delete => count > 1,
        Choice::PlayedBy => true,
    }
}

/// Where a right-click was, apart from on a clip or an empty part of a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackPointed {
    /// On the name of the track at this place, or on its strip away from any control.
    Track(usize),
    /// Below the last track.
    Below,
}

/// One for each of [`CHOICES`]. Those that cannot be used now are faint.
fn menu_items(place: usize, count: usize, can_copy: Copies, locked: bool) -> Vec<MenuItem> {
    let items = CHOICES.map(|choice| {
        let name = match choice {
            Choice::Rename => "Rename",
            Choice::Duplicate => "Duplicate track",
            Choice::DuplicateEmpty => "Duplicate without clips",
            Choice::Lock if locked => "Unlock",
            Choice::Lock => "Lock",
            Choice::Up => "Move up",
            Choice::Down => "Move down",
            Choice::Delete => "Delete",
            Choice::PlayedBy => "Played by…",
        };
        let item = MenuItem::new(name);
        let can = can_choose(choice, place, count, can_copy);
        if can { item } else { item.disabled() }
    });
    items.into()
}

/// Arranges the rows, and draws what is behind their controls. Its children are the
/// controls of every row, then the field for a name, "Add track", and the clips of every
/// row. Behind those it draws the timeline, which goes on below the last track.
///
/// Up and Down send [`Action::ValueChanged`] with how far down the list to go, unless a
/// control has a use for them.
struct Rows {
    timeline: Shared,
    /// The part of the timeline of each row.
    clips: Vec<WidgetId>,
    /// See [`TrackList::set_still`].
    still: bool,
    /// The colour of each track.
    colors: Vec<u8>,
    chosen: usize,
    /// The row whose name is being typed.
    renaming: Option<usize>,
    /// See [`TrackList::show_drop`].
    drop: Option<Landing>,
}

impl Rows {
    fn new(timeline: Shared) -> Self {
        Self {
            timeline,
            clips: Vec::new(),
            still: false,
            colors: Vec::new(),
            chosen: 0,
            renaming: None,
            drop: None,
        }
    }
}

impl Widget for Rows {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let children = ctx.children();
        let (controls, rest) = children.split_at(Song::MOST_TRACKS * 5);
        let [rename, add, clips @ ..] = rest else {
            return Size::new(max.w, 0.0);
        };
        let mut put = |id, x, y, w, h| {
            ctx.layout_child(id, Size::new(w, h));
            ctx.place_child(id, x - SHIFT, y);
        };
        self.clips = clips.to_vec();
        let rows = controls
            .chunks(5)
            .zip(clips)
            .enumerate()
            .take(self.colors.len());
        // Each row's clips borrow the timeline as they are laid out.
        let timeline = self.timeline.borrow();
        let count = self.colors.len();
        let spans: Vec<_> = (0..=count).map(|place| timeline.span(place)).collect();
        let least = timeline.height - 2.0 * look::RING_REACH + timeline.below();
        drop(timeline);
        for (place, (row, clips)) in rows {
            let (top, height) = spans[place];
            // A tall row keeps its controls where a normal one has them.
            let middle = top + (height.min(ROW) - SQUARE) / 2.0;
            if self.renaming == Some(place) {
                // The ring around the field needs room on every side.
                let top = (top + (height.min(ROW) - LOW_ROW) / 2.0).max(0.0);
                let left = MARGIN - look::RING_REACH;
                put(*rename, left, top, MENU - left, LOW_ROW);
            } else {
                put(row[0], 0.0, top, MUTE, height);
                // Beside the name, and near the top at every height, so that it stays
                // under the pointer.
                let down = if height < ROW { 0.0 } else { ARROW_DOWN };
                put(row[1], EDGE, top + down, ARROW, SQUARE);
                put(row[2], MUTE, middle, SQUARE, SQUARE);
                if height >= ROW {
                    put(row[3], VOLUME, middle, VOLUME_WIDTH, SQUARE);
                }
            }
            put(row[4], MENU, middle, SQUARE, SQUARE);
            let width = (max.w + SHIFT - LEFT).max(0.0);
            put(*clips, LEFT, top, width, height);
        }
        let top = spans[count].0;
        put(*add, MARGIN, top + LOW_INSET, LEFT, SQUARE);
        Size::new(max.w, (top + LOW_ROW).max(least))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.still && matches!(event, Event::ShowArea { .. }) {
            return Handled::Yes;
        }
        if let Event::Scroll { delta, .. } = event
            && self.timeline.borrow_mut().close_room(delta[1])
        {
            let mut timeline = self.timeline.borrow_mut();
            // It may go across too.
            let _ = timeline.use_empty(event, LEFT - SHIFT, ctx);
            ctx.redraw();
            return Handled::Yes;
        }
        let Event::KeyDown { key, modifiers, .. } = event else {
            // Below the last track.
            let mut timeline = self.timeline.borrow_mut();
            return timeline.use_empty(event, LEFT - SHIFT, ctx);
        };
        let by = match key {
            _ if *modifiers != Modifiers::default() => return Handled::No,
            Key::Up => -1.0,
            Key::Down => 1.0,
            _ => return Handled::No,
        };
        ctx.emit(Action::ValueChanged(by));
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let Rect { x, y, w, h } = ctx.rect();
        // From the side of the window, but not over the scroll bar, which is drawn first.
        let (x, w) = (x - SHIFT, SHIFT + w);
        let timeline = self.timeline.borrow();
        // A track's row, in the window, which may still be on its way to its place.
        let span = |place| {
            let (top, height) = timeline.span(place);
            let clips = self.clips.get(place);
            let on_the_way = clips.map_or(0.0, |clips| ctx.offset_of(*clips)[1]);
            (y + top + on_the_way, height)
        };
        let (top, height) = span(self.chosen);
        let row = Rect::new(x, top, w, height);
        scene.fill(row, 0.0, theme.chosen_row());
        let across = Rect::new(x + LEFT, y, (w - LEFT).max(0.0), h);
        let leaving = timeline.playhead_strength(ctx);
        timeline.paint_empty(across, theme, leaving, scene);
        for (place, color) in self.colors.iter().enumerate() {
            let (top, height) = span(place);
            let under = Rect::new(x, top + height - LINE, w, LINE);
            scene.fill(under, 0.0, theme.beat_line());
            let line = timeline.line(place);
            paint_edge(
                Rect::new(x, top, EDGE, height),
                theme.track(*color),
                line,
                scene,
            );
        }
        // Around the track, or a line where a new one would go.
        let mark = |top: f32| Rect::new(x, top, w, 2.0);
        match self.drop {
            Some(Landing::Track(place)) => {
                let (top, height) = span(place);
                scene.fill(mark(top), 0.0, theme.accent());
                scene.fill(mark(top + height - 2.0), 0.0, theme.accent());
            }
            Some(Landing::New) => {
                let (top, _) = span(self.colors.len());
                scene.fill(mark(top), 0.0, theme.accent());
            }
            None => {}
        }
        // The song draws this line too, but the chosen row covers it.
        let line = Rect::new(x + DIVIDE, y, LINE, h);
        scene.fill(line, 0.0, theme.field_edge());
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// How far the pointer moves before a press on a name is a drag.
const DRAG_SLACK: f32 = 4.0;

/// A track's name, with what the track plays below it.
///
/// A click sends [`Action::Selected`]. A double click or Enter sends [`Action::Submitted`].
/// Dragging it with Command and Option held sends [`Action::Lifted`] once.
#[derive(Default)]
struct Name {
    /// Where it was pressed with Command and Option, until it has been dragged.
    pressed: Option<[f32; 2]>,
    name: String,
    /// It is not heard.
    faint: bool,
    /// Which track it names, so that another in its place does not fade from this one.
    key: u8,
    plays: String,
    locked: bool,
    /// The instrument and preset that `plays` was made for.
    sound: Option<(String, Option<PresetId>)>,
    #[cfg(test)]
    times_named: usize,
    /// What fits of both lines, and the width that they were made for.
    shaped: Option<([TextLayout; 2], f32)>,
}

impl Name {
    fn show(&mut self, track: &Track, faint: bool) {
        let info = track.info();
        if self.name != info.name {
            self.name.clone_from(&info.name);
            self.shaped = None;
        }
        self.faint = faint;
        if self.locked != track.is_locked() {
            self.locked = track.is_locked();
            self.shaped = None;
        }
        // Making an instrument to read its name is slow, and this runs after every edit.
        let (kind, preset) = (track.kind(), track.instrument().1.preset());
        let known = self.sound.as_ref();
        if known.is_none_or(|(old, other)| old != kind || *other != preset) {
            self.plays = sound_name(track);
            self.sound = Some((kind.to_owned(), preset));
            self.shaped = None;
            #[cfg(test)]
            {
                self.times_named += 1;
            }
        }
    }
}

impl Widget for Name {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let width = max.w - NAME_START - NAME_GAP;
        if self.shaped.as_ref().is_none_or(|(_, old)| *old != width) {
            let lines = [
                (&self.name, look::STRONG_TEXT),
                (&self.plays, look::SMALL_TEXT),
            ];
            let mut room = [width; 2];
            // The padlock is beside the name.
            if self.locked {
                room[0] -= PADLOCK;
            }
            let lines = [0, 1].map(|i| {
                let (line, style) = lines[i];
                shorten(line, style, room[i], ctx.text).1
            });
            self.shaped = Some((lines, width));
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                ctx.request_focus();
                if clicks == 1 && modifiers.command && modifiers.word {
                    // Choosing another track would put a stop to the drag, so it waits
                    // until the button is let go.
                    self.pressed = Some(point);
                } else {
                    ctx.emit(if clicks == 2 {
                        Action::Submitted
                    } else {
                        Action::Selected(0)
                    });
                }
            }
            Event::PointerMove { point } => {
                let far = |from: [f32; 2]| {
                    let [dx, dy] = [point[0] - from[0], point[1] - from[1]];
                    dx.abs().max(dy.abs()) >= DRAG_SLACK
                };
                if self.pressed.is_some_and(far) {
                    self.pressed = None;
                    ctx.emit(Action::Lifted(0.0));
                }
            }
            Event::PointerUp { .. } => {
                // Without a drag, it was a click.
                if self.pressed.take().is_some() {
                    ctx.emit(Action::Selected(0));
                }
            }
            Event::PointerCancel => self.pressed = None,
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                repeat,
            } if !modifiers.command => {
                if !repeat {
                    ctx.emit(Action::Submitted);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        if let Some(([name, plays], _)) = &self.shaped {
            let faint = ctx.ease(self.key, self.faint.into(), movement::MUTE);
            let color = theme.text().mix(theme.faint_text(), faint);
            let (first, second) = (name.height(), plays.height());
            let x = area.x + NAME_START;
            // A folded row has room for the name only.
            let folded = area.h < ROW;
            let lines = if folded { first } else { first + second };
            let y = area.y + (area.h.min(ROW) - lines) / 2.0;
            draw_text(scene, name, Rect::new(x, y, area.w, first), color);
            if self.locked {
                let middle = [x + name.width() + PADLOCK / 2.0, y + first / 2.0];
                Icon::Lock.paint(scene, middle, color);
            }
            if !folded {
                let below = Rect::new(x, y + first, area.w, second);
                draw_text(scene, plays, below, theme.faint_text());
            }
        }
        if ctx.shows_ring() {
            // The whole ring is inside the row, beside the arrow.
            let left = EDGE + ARROW;
            let inside = Rect::new(
                area.x + left,
                area.y + look::RING_REACH,
                area.w - left - look::RING_REACH,
                area.h - 2.0 * look::RING_REACH,
            );
            look::ring(scene, theme, inside, look::NOTE_RADIUS);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label(self.name.as_str());
    }
}

/// The small arrow that folds a row or makes it tall. With Option it is for every row.
struct Arrow {
    button: Button,
    folded: bool,
    /// Option was held for the latest press.
    all: bool,
}

impl Arrow {
    fn new(height: Height) -> Self {
        let folded = height == Height::Folded;
        let icon = if folded { Icon::Folded } else { Icon::Unfolded };
        let button = Button::new("Height of the track").icon_only(icon).quiet();
        let button = button.about("Folded, normal or tall. Hold Option to change every track.");
        Self {
            button: button.width(ARROW),
            folded,
            all: false,
        }
    }
}

impl Widget for Arrow {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        self.button.layout(ctx, max)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if let Event::PointerDown { modifiers, .. } | Event::KeyDown { modifiers, .. } = event {
            self.all = modifiers.word;
        }
        self.button.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.button.paint(ctx, scene);
    }

    fn paint_popup(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.button.paint_popup(ctx, scene);
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.button.pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}

/// A track's volume. A double click sends [`Action::Submitted`], to go back to 0.
struct Volume(Slider);

impl Volume {
    fn new() -> Self {
        let range = TrackInfo::SILENT_DB.into()..=TrackInfo::LOUDEST_DB.into();
        let slider = Slider::new("Volume", " dB", range, VOLUME_STEP, 0.0);
        Self(slider.bare().usual(0.0))
    }
}

impl Widget for Volume {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        self.0.layout(ctx, max)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if let Event::PointerDown { clicks: 2, .. } = event {
            ctx.request_focus();
            ctx.emit(Action::Submitted);
            return Handled::Yes;
        }
        self.0.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.0.paint(ctx, scene);
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.0.pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.0.access(node);
    }

    fn turn(&mut self) -> Option<&mut dyn Turn> {
        self.0.turn()
    }
}

/// The menu of instruments for a new track. Faint, and without the menu, while the song is
/// full.
struct AddTrack {
    menu: MenuButton,
    full: Button,
    is_full: bool,
}

impl AddTrack {
    fn new() -> Self {
        const NAME: &str = "+ Add track";
        let names = INSTRUMENTS.iter().map(|(name, _)| *name);
        let files = [SOUND_FILE, PLAYED_FILE];
        let items = names.chain(files).map(MenuItem::new).collect();
        Self {
            menu: MenuButton::new(NAME, items),
            full: Button::new(NAME).disabled(),
            is_full: false,
        }
    }

    fn shown(&self) -> &dyn Widget {
        if self.is_full { &self.full } else { &self.menu }
    }

    fn shown_mut(&mut self) -> &mut dyn Widget {
        if self.is_full {
            &mut self.full
        } else {
            &mut self.menu
        }
    }
}

impl Widget for AddTrack {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        self.shown_mut().layout(ctx, max)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        self.shown_mut().event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.shown().paint(ctx, scene);
    }

    fn paint_popup(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.shown().paint_popup(ctx, scene);
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.shown().pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.shown().access(node);
    }
}

/// Holds the field for a track's name, and hides the field's own label.
///
/// Tab sends [`Action::Submitted`] like Enter in the field, and Escape sends
/// [`Action::Pressed`].
struct Rename;

impl Widget for Rename {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.clip_children();
        if let [field] = ctx.children()[..] {
            let width = max.w - 2.0 * look::RING_REACH;
            let size = ctx.layout_child(field, Size::new(width, f32::INFINITY));
            // The label is above the part to type in, so it is cut off.
            ctx.place_child(field, look::RING_REACH, max.h - LOW_INSET - size.h);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::KeyDown {
                key: Key::Escape, ..
            } => ctx.emit(Action::Pressed),
            Event::KeyDown {
                key: Key::Tab,
                modifiers,
                ..
            } if !modifiers.command => ctx.emit(Action::Submitted),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

#[cfg(test)]
impl TrackList {
    pub fn arrow(&self, place: usize) -> WidgetId {
        self.rows[place].arrow
    }

    pub fn add(&self) -> WidgetId {
        self.add
    }

    /// Each row's menu, the strip's and that of "Add track", with how many items they have.
    pub fn menus(&self, tree: &Tree) -> Vec<(WidgetId, usize)> {
        let count = |id| {
            let row = tree.get::<MenuButton>(id);
            let strip = || tree.get::<TrackMenu>(id).map(TrackMenu::menu);
            let add = || tree.get::<AddTrack>(id).map(|add| &add.menu);
            let menu = row.or_else(strip).or_else(add);
            menu.expect("this widget is a menu").items().len()
        };
        let ids = self.rows.iter().map(|row| row.menu);
        let ids = ids.chain([self.strip_menu, self.add]);
        ids.map(|id| (id, count(id))).collect()
    }

    /// What the second line of a row says, before it is shortened.
    pub fn plays<'a>(&self, tree: &'a Tree, place: usize) -> &'a str {
        let name = tree.get::<Name>(self.rows[place].name);
        &name.expect("this widget is a name").plays
    }

    /// How often a second line has been worked out.
    pub fn times_named(&self, tree: &Tree) -> usize {
        let names = self.rows.iter().map(|row| tree.get::<Name>(row.name));
        names.map(|name| name.unwrap().times_named).sum()
    }

    /// The menu and clips of the strip.
    pub fn strip(&self) -> [WidgetId; 2] {
        [self.strip_menu, self.strip_clips]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_ends_in_dots_and_fits() {
        let mut text = TextSystem::default();
        let mut short = |name: &str, width| shorten(name, look::STRONG_TEXT, width, &mut text);
        assert_eq!(short("Bass", 80.0).0, "Bass");
        let long = "é long name ".repeat(8);
        let mut last = 0;
        for width in [20.0, 40.0, 80.0, 200.0] {
            let (name, layout) = short(&long, width);
            assert!(name.ends_with('…') && layout.width() <= width, "{name}");
            assert!(name.len() > last, "more fits in {width}");
            last = name.len();
        }
        assert_eq!(short(&long, 0.0).0, "…");
        assert_eq!(short("", 0.0).0, "");
    }

    #[test]
    fn a_typed_name_is_trimmed_cut_or_refused() {
        assert_eq!(typed_name("  Bass "), Some("Bass".into()));
        assert_eq!(typed_name(""), None);
        assert_eq!(typed_name("   "), None);
        let long = typed_name(&"é".repeat(150)).unwrap();
        assert_eq!(long.chars().count(), TrackInfo::MOST_NAME);
    }

    #[test]
    fn a_volume_has_the_tracks_name() {
        let mut info = Song::default().new_track_info();
        for (name, volume_db, text) in [
            ("Bass", -6.0, "Bass: −6.0 dB"),
            ("Bass", 0.0, "Bass: 0.0 dB"),
            ("Bass", -60.0, "Bass: Off"),
            (
                "A name that is far too long to show",
                1.5,
                "A name that is far too l…: 1.5 dB",
            ),
        ] {
            (info.name, info.volume_db) = (name.into(), volume_db);
            assert_eq!(volume_text(&info), text);
        }
    }
}
