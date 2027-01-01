//! A grid for writing a melody: pitch runs upwards and time runs across. It scrolls
//! and zooms both ways. It shows one clip, which the studio chooses.
//!
//! The roll never changes the song. It shows a copy, and collects commands that
//! the studio applies. During a drag it draws the result itself, and only asks for
//! it once the button is released.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::{Range, RangeInclusive},
    sync::Arc,
    time::Instant,
};

use crate::auto_grid::Auto;
use crate::crowded::Crowding;
use crate::playing::{Head, Playing};
use crate::track_list::shorten;
use fq_devices::drum_kit::{self, PLACES};
use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_model::Key as SongKey;
use fq_model::{
    Clip, ClipId, Command, ControlId, MIDI_MAX, MoveKind, Note, NoteId, NoteMoveKind, NoteMoves,
    Song, Track, TrackId, quantised, quantised_among,
};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, bar_at, bar_start, grid::GridSize};
use fq_ui::{
    accesskit,
    look::{self, Theme},
    timeline::{Axis, crop},
    tree::{
        Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape, Pointing,
        Size, Widget,
    },
};

use crate::{
    move_lane::{self, Lane},
    note_edits::{self, Copies, Edge, Moving},
    part_length,
    reshape::patterns,
    steps::{self, Change},
    velocity,
};

const MIDDLE_C: u8 = 60;
const OCTAVE: usize = 12;
const VELOCITY: u8 = 100;

/// How much of its colour a note keeps while the song plays and it is not heard.
const RESTING_NOTE: f32 = 0.7;

/// The width of the note names on the left, and of the names of drums. The longest start
/// about as far from the side of the window as everything else.
const NAMES: f32 = 48.0;
const DRUM_NAMES: f32 = 80.0;
/// The height of the bar numbers along the top.
const NUMBERS: f32 = 20.0;
/// Room for the scroll bars at the right and bottom.
const INSET: f32 = 8.0;
const BAR: f32 = 6.0;
/// How close to an edge of a note its edge can be held, in points. Less in a short note.
const EDGE: f64 = 8.0;
/// Where there is room beside a note, an edge can be held this far across in all.
const LEAST_EDGE: f64 = 6.0;
/// How far the pointer moves before it draws a box, or sideways before it changes any time,
/// in points.
const SLACK: f64 = 4.0;
/// The flag at the end of the part, and how far from it a press still takes hold.
const END_FLAG: f32 = 8.0;
const END_POLE: f32 = 2.0;
const END_GRAB: f32 = 4.0;
/// How far inside and outside the part's side of the grid a press takes hold of its end. The
/// scroll bar is further out.
const SIDE_INSIDE: f32 = 8.0;
const SIDE_OUTSIDE: f32 = 1.0;
/// The view scrolls when the end is dragged this close to a side, faster the closer it is.
const SCROLL_ZONE: f32 = 24.0;
const SCROLL_SPEED: f32 = 12.0;
const SCROLL_FASTEST: f32 = 2_400.0;
/// The longest that one step of scrolling counts, after a pause.
const SCROLL_STEP: f32 = 0.05;
/// The longest that a hit on a drum is made. It sounds the same however long it is.
pub const HIT: i64 = TICKS_PER_SIXTEENTH;
/// The shortest that a note can be made without the grid, which is 1/128.
const SHORTEST: i64 = TICKS_PER_SIXTEENTH / 8;

/// Around a note, inside its row and time.
/// The line that shows how the pitch of a note moves, and the dot for the other kinds.
const MOVE_LINE: f32 = 1.5;
/// How wide the line is that shows where a note is heard.
const HEARD_LINE: f32 = 2.0;
/// The mark under a note that crowds another.
const CROWDED_LINE: f32 = 1.0;
const MARK_STEP: f32 = 2.0;
const DOT: f32 = 4.0;
const NOTE_GAP: f32 = 1.5;
/// The corners of a note, which are less in a small one.
const CORNER: f32 = 2.5;
/// The thickness of the lines beside and above the grid, and under each C.
const LINE: f32 = 1.0;
const ROW: f64 = 18.0;
const LOWEST_ROW: f64 = 10.0;
const HIGHEST_ROW: f64 = 32.0;
/// Rows this high have names at C, E and G. Lower ones only have them at C.
const NAMED_ROW: f64 = 14.0;
/// The shortest that a quarter note is at first.
const FIRST_QUARTER: f64 = 24.0;
const LONGEST_QUARTER: f64 = 640.0;
/// Far enough out for the longest song to fit.
const SMALLEST_TICK: f64 = 1e-9;
/// The bars for loudness are only shown if this many rows of the grid are left, or every drum.
const LEAST_ROWS: usize = 4;
/// Grid lines and bar numbers any closer than this are left out.
const LINE_GAP: f64 = 6.0;
const NUMBER_GAP: f64 = 40.0;
/// How much one press of a key changes loudness.
const LOUDER: i32 = 5;
/// What is drawn for a wheel gets a point at most this far apart, in seconds.
const MOVE_TIME: f64 = 0.005;
/// The pedal goes down this long after a note starts, so that it does not catch the ones before.
const AFTER_NOTE: i64 = TICKS_PER_SIXTEENTH / 2;
/// How far one press of a key zooms.
pub const KEY_ZOOM: f32 = 1.25;
const NO_CLIP: &str = "Choose a clip to see its notes.";
pub const FULL: &str = "The song has no room for more notes.";
const TOO_SHORT_TO_CUT: &str = "This note is too short to cut.";
/// Copies of notes that move by themselves can be too much for the song.
pub const FULL_OF_MOVES: &str = "The song has no room for more notes that change by themselves.";
pub const ON_GRID: &str = "Already on the grid. Nothing to move.";
/// Some notes are off the grid, but only because others are on their lines.
pub const NONE_CAN_MOVE: &str = "No other notes can move to the grid.";

/// What Quantise did.
fn moved_text(count: usize, size: GridSize) -> String {
    let notes = if count == 1 { "note" } else { "notes" };
    format!("Moved {count} {notes} to the {} grid.", size.name())
}

/// Which row shows each pitch, counted from the top. Everything that draws or clicks goes
/// through this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rows {
    /// All 128.
    Pitches,
    /// Only the pitches whose bits are set, while the others are of no use.
    Some(u128),
    /// One for each of [`PLACES`], with the first at the bottom.
    Drums,
    /// One for each pad of a rack, with the highest note at the top. One bit for each pitch
    /// that a pad has.
    Pads(u128),
}

/// The pitch of the pad in this row, counted from the top.
fn pad_pitch(mut pads: u128, row: usize) -> Option<u8> {
    for _ in 0..row {
        pads &= !(1 << (127 - pads.leading_zeros().min(127)));
    }
    (pads != 0).then(|| 127 - pads.leading_zeros() as u8)
}

impl Rows {
    /// What an instrument needs.
    fn of(track: &Track) -> Self {
        if track.kind() == drum_kit::ID {
            Self::Drums
        } else if track.kind() == Track::RACK {
            let pads = track.pads().map(|(_, pad)| pad.info().note);
            Self::Pads(pads.fold(0, |bits, note| bits | 1 << (note & 127)))
        } else {
            Self::Pitches
        }
    }

    fn len(self) -> usize {
        match self {
            Self::Pitches => usize::from(MIDI_MAX) + 1,
            Self::Some(shown) => shown.count_ones() as usize,
            Self::Drums => PLACES.len(),
            // Never none, so that there is always a row to measure with.
            Self::Pads(pads) => pads.count_ones().max(1) as usize,
        }
    }

    fn row(self, pitch: u8) -> Option<usize> {
        match self {
            Self::Pitches => MIDI_MAX.checked_sub(pitch).map(usize::from),
            Self::Some(shown) => (pitch <= MIDI_MAX && shown >> pitch & 1 == 1)
                .then(|| (shown >> pitch >> 1).count_ones() as usize),
            Self::Drums => PLACES.iter().rev().position(|place| place.pitch == pitch),
            Self::Pads(pads) => (pitch < 128 && pads & (1 << pitch) != 0).then(|| {
                pads.checked_shr(u32::from(pitch) + 1)
                    .unwrap_or(0)
                    .count_ones() as usize
            }),
        }
    }

    fn pitch(self, row: usize) -> Option<u8> {
        match self {
            Self::Pitches => MIDI_MAX.checked_sub(u8::try_from(row).ok()?),
            Self::Some(shown) => (0..=MIDI_MAX)
                .rev()
                .filter(|pitch| shown >> pitch & 1 == 1)
                .nth(row),
            Self::Drums => PLACES.iter().rev().nth(row).map(|place| place.pitch),
            Self::Pads(pads) => pad_pitch(pads, row),
        }
    }

    fn name(self, row: usize) -> String {
        match self {
            Self::Pitches | Self::Some(_) => self.pitch(row).map(name).unwrap_or_default(),
            Self::Drums => {
                let place = PLACES.iter().rev().nth(row);
                place.map_or("", |place| place.name).into()
            }
            // The roll knows what its pads are called.
            Self::Pads(_) => String::new(),
        }
    }

    /// Drawn darker, like the black keys of a piano. Every other drum is, to tell them apart.
    fn is_dark(self, row: usize) -> bool {
        match self {
            Self::Pitches | Self::Some(_) => self.pitch(row).is_some_and(is_black),
            Self::Drums | Self::Pads(_) => row % 2 == 1,
        }
    }

    /// The width of the names.
    fn names(self) -> f32 {
        match self {
            Self::Pitches | Self::Some(_) => NAMES,
            Self::Drums | Self::Pads(_) => DRUM_NAMES,
        }
    }

    fn are_drums(self) -> bool {
        matches!(self, Self::Drums | Self::Pads(_))
    }

    fn is_c(self, row: usize) -> bool {
        !self.are_drums() && self.pitch(row).is_some_and(|pitch| pitch % 12 == 0)
    }

    /// Whether a row of this height always shows its name.
    fn is_named(self, row: usize, height: f64) -> bool {
        match self {
            Self::Pitches | Self::Some(_) => {
                let is_e_or_g = self.pitch(row).is_some_and(|p| matches!(p % 12, 4 | 7));
                self.is_c(row) || is_e_or_g && height >= NAMED_ROW
            }
            Self::Drums | Self::Pads(_) => true,
        }
    }

    /// Where the keyboard starts.
    fn first(self) -> u8 {
        match self {
            Self::Pitches | Self::Some(_) => MIDDLE_C,
            Self::Drums => PLACES[0].pitch,
            Self::Pads(pads) => pads.trailing_zeros().min(127) as u8,
        }
    }

    /// The drums share the height, so that all of them show. `steps` is whether that is where
    /// drums are shown, which gives them more of it.
    fn axis(self, steps: bool) -> Axis {
        let limits = match self {
            Self::Pitches | Self::Some(_) => LOWEST_ROW..=HIGHEST_ROW,
            Self::Drums | Self::Pads(_) if steps => ROW..=steps::HIGHEST_ROW,
            Self::Drums | Self::Pads(_) => ROW..=HIGHEST_ROW,
        };
        Axis::new(self.len() as f64, limits)
    }
}

/// The part of a roll that shows notes, and how loud they are if that is shown too.
fn grid(roll: Rect, names: f32) -> Rect {
    Rect::new(
        roll.x + names,
        roll.y + NUMBERS,
        (roll.w - names - INSET).max(0.0),
        (roll.h - NUMBERS - INSET).max(0.0),
    )
}

/// A note or hit that was right-clicked, with every one that the menu is about.
pub struct Pointed {
    pub ids: Vec<NoteId>,
    pub under: NoteId,
    pub tick: i64,
    /// It is in the step grid.
    pub steps: bool,
}

/// Something to do with the chosen notes, or with the view, by a shortcut or from a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteAction {
    ChooseAll,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    /// Chosen notes of one pitch become one.
    Join,
    /// Takes off how notes bend and change by themselves.
    ClearMoves,
    OctaveUp,
    OctaveDown,
    /// Chosen notes, or all of them, move on to the key.
    ToKey,
    Fit,
    /// Only in the menu while its button does not fit.
    Quantise,
    /// Opens or closes the panel. Only in the menu while its button does not fit.
    Reshape,
    /// The upper of two low notes that crowd each other goes up an octave.
    OpenUp,
    /// Shows or hides the marks under crowded low notes.
    MarkCrowded,
}

impl NoteAction {
    /// What is always in the menu, in its order.
    pub const ALL: [Self; 14] = [
        Self::ChooseAll,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Duplicate,
        Self::Delete,
        Self::Join,
        Self::ClearMoves,
        Self::OctaveUp,
        Self::OctaveDown,
        Self::ToKey,
        Self::OpenUp,
        Self::MarkCrowded,
        Self::Fit,
    ];
}

/// Where one clip was last being looked at.
struct View {
    rows: Rows,
    steps: bool,
    across: Axis,
    down: Axis,
    first_middle: Option<f64>,
    keeps_whole: bool,
    pitch: u8,
    tick: i64,
}

/// A drag of the end of the part.
struct EndDrag {
    /// The length that it would have now.
    now: i64,
    /// Where the pointer went down, and where it is, across the roll.
    from: f32,
    point: f32,
    /// The width of the grid.
    width: f32,
    scale: f64,
    /// Ignore the grid.
    free: bool,
    moved: bool,
    scrolled_at: Option<Instant>,
}

pub struct PianoRoll {
    /// The last right-click on a note or hit, until it is taken.
    pointed: Option<Pointed>,
    track: TrackId,
    /// The track's place in the palette.
    color: u8,
    /// The places of clips that were shown before, until another song opens.
    views: BTreeMap<(TrackId, Option<ClipId>), View>,
    /// The drum tracks that show notes, not steps, whichever clip is chosen.
    without_steps: BTreeSet<TrackId>,
    /// The clip being shown, if there is one.
    clip: Option<ClipId>,
    /// Says so without one.
    no_clip: Option<TextLayout>,
    notes: Vec<(NoteId, Note)>,
    /// How much there is to show, in ticks.
    length: i64,
    /// Time, in ticks.
    across: Axis,
    /// Pitch, in rows.
    down: Axis,
    rows: Rows,
    /// The row to put in the middle, until something first moves the view.
    first_middle: Option<f64>,
    /// The part was wholly in view when its length changed, so it stays so, even if that
    /// is further out than the zoom that a view starts at.
    keeps_whole: bool,
    /// Whether the view keeps up with the playhead.
    following: bool,
    /// The id for the next note to be added.
    new_id: NoteId,
    /// How many more notes the clip can have. 0 if there is no clip.
    spare: usize,
    /// How many more points the song has room for in this clip's notes.
    spare_moves: usize,
    grid: GridSize,
    /// Set while the grid's size goes by the zoom.
    auto: Option<Auto>,
    /// The key of the clip shown.
    scale_key: Option<SongKey>,
    /// Whether new and dragged notes land on the key's notes.
    keep_in_key: bool,
    /// Whether only the key's rows show.
    only_key: bool,
    /// How tall the grid was when last laid out.
    grid_height: f32,
    /// Whether the pointer keeps to the grid.
    snap: bool,
    /// Whether one click adds a note. Otherwise it takes two, and a drag draws a box.
    draws: bool,
    /// Whether the instrument can change the brightness of one note.
    brightens: bool,
    /// Whether this track shows steps, if it is for drums.
    steps: bool,
    /// The length and velocity for the next note to be added.
    last: (i64, u8),
    chosen: BTreeSet<NoteId>,
    /// Notes to paste, which stay when another song is shown.
    copied: Vec<Note>,
    /// How some of those move by themselves.
    copied_moves: Moving,
    /// How some of `notes` do.
    moves: BTreeMap<NoteId, Arc<NoteMoves>>,
    /// Where some of `notes` start and are heard, if the clip's timing moves them.
    heard_starts: BTreeMap<NoteId, (i64, i64)>,
    /// Where the keyboard is. The tick is always on the grid.
    pitch: u8,
    tick: i64,
    /// A key put the keyboard there, so edits with nothing chosen mean the note there.
    key_place: bool,
    /// Where the keyboard was when Shift and the arrows began to choose notes.
    anchor: Option<(u8, i64)>,
    /// Where the pointer last was, for the outline.
    pointer: [f32; 2],
    /// The note that the last press was on, if any. Not with Shift.
    pressed_note: Option<NoteId>,
    /// The button is down, even if there is nothing to drag.
    pressed: bool,
    /// The notes being played, one bit for each pitch.
    lit: u128,
    drag: Option<Drag>,
    step_drag: Option<StepDrag>,
    choice_box: Option<ChoiceBox>,
    held_bar: Option<HeldBar>,
    playhead: Option<i64>,
    /// Which notes are heard, and how far the others have stepped back.
    playing: Playing<NoteId>,
    head: Head,
    commands: Vec<Command>,
    /// How many notes no row shows.
    hidden: usize,
    heard: Vec<(u8, u8)>,
    /// Why the last edit did not do all that was asked.
    message: Option<String>,
    /// What Quantise last did, until the studio says so.
    quantised: Option<String>,
    /// What was pasted reaches the end of the clip, so pasting again has nowhere to go. This
    /// lasts until the keyboard's place changes.
    pasted_to_end: bool,
    /// The name of each row.
    names: Vec<TextLayout>,
    /// What the pads of a rack are called, from the top row.
    pad_names: Vec<String>,
    /// Whether the length of the part can be dragged.
    resizable: bool,
    end_drag: Option<EndDrag>,
    /// The length that the part was dragged to.
    new_length: Option<i64>,
    /// The numbers of the bars in sight, with each bar counted from 0.
    numbers: Vec<(i64, TextLayout)>,
    /// Whether to show a lane below the grid, if there is room.
    shows_lane: bool,
    /// The last layout had room for it.
    lane_fits: bool,
    /// The lane that was chosen. Drums only have loudness.
    lane: Lane,
    /// The name of each lane.
    lane_names: Vec<TextLayout>,
    /// Notes as they were before a change that is not kept yet, to draw faintly.
    ghosts: Vec<Note>,
    /// Which low notes are too close, as the song was when the studio last looked.
    crowding: Crowding,
    /// Whether to mark them.
    marks_crowded: bool,
    /// Loudness that is being changed with the pointer, and what to go back to.
    loudness: Option<(velocity::Drag, Before)>,
    /// What the pedal and each wheel do, in the order of [`MoveKind::ALL`].
    lane_moves: [move_lane::Points; 3],
    /// The same for one of them, being changed with the pointer.
    lane_drag: Option<LaneDrag>,
    /// How many ticks a point lasts when a line is drawn.
    move_step: i64,
    /// The instrument, and its control for how far it bends notes.
    kind: String,
    bend_control: Option<(ControlId, f32)>,
    /// How far that is now, in semitones.
    bend_range: f32,
}

/// A scroll bar that is being dragged, and how far from its start it is held.
#[derive(Clone, Copy)]
enum HeldBar {
    Across(f32),
    Down(f32),
}

/// One or more notes that are being dragged. The song has not changed yet.
struct Drag {
    /// The note that is held.
    id: NoteId,
    /// The held note when the drag began.
    note: Note,
    /// The held note if the button were released now.
    now: Note,
    /// Every note that is dragged, as it was when the drag began. A new note is not here.
    group: Vec<(NoteId, Note)>,
    /// Every note that is dragged, as it would be now.
    placed: Vec<(NoteId, Note)>,
    /// What would then change.
    commands: Vec<Command>,
    /// The other notes that would change, and what each would become, if anything.
    beneath: BTreeMap<NoteId, Option<Note>>,
    kind: DragKind,
    /// Where it was held.
    row: i64,
    tick: f64,
    /// Where the pointer is, in the roll.
    point: [f32; 2],
    /// The pointer has left the grid, so the view keeps up with the note.
    outside: bool,
    /// The pointer has gone far enough sideways to change times.
    moved: bool,
    /// Something was about to change at some point, so this is not only a click.
    changed: bool,
    /// This is the second press of a double click on a note, which goes if nothing changes.
    removes: bool,
    /// Command is held.
    free: bool,
    /// Option is held, so the notes stay and copies move.
    copy: bool,
    before: Before,
}

/// The pedal or a wheel being changed with the pointer. The song has not changed yet.
struct LaneDrag {
    drag: move_lane::Drag,
    /// Where the pointer went down, and where it is, in the roll.
    from: [f32; 2],
    point: [f32; 2],
    /// The pointer has gone far enough, so this is not only a click.
    moved: bool,
    /// Command is held.
    free: bool,
}

/// A drag across steps, or up or down on one. The song has not changed yet.
struct StepDrag {
    drag: steps::Drag,
    pitch: u8,
    /// The hits that would be added.
    added: Vec<(NoteId, Note)>,
    /// What else would change, and what each would become, if anything.
    beneath: BTreeMap<NoteId, Option<Note>>,
    /// How loud each hit would be, if that is what changes.
    velocities: BTreeMap<NoteId, u8>,
    commands: Vec<Command>,
    before: Before,
}

/// Where the keyboard was and what was chosen, in case of Escape.
struct Before {
    pitch: u8,
    tick: i64,
    chosen: BTreeSet<NoteId>,
}

/// A box that the pointer draws to choose the notes that it touches. Its corners are rows
/// and ticks, so they stay in place when the view moves.
struct ChoiceBox {
    from: (f64, f64),
    to: (f64, f64),
    /// Where the pointer went down, in the roll.
    point: [f32; 2],
    /// The pointer has gone far enough to be drawing it, so this is not only a click.
    drawn: bool,
    /// What was chosen already and stays so, because Shift was held.
    kept: BTreeSet<NoteId>,
    before: Before,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DragKind {
    /// Moves the whole note.
    Move,
    /// Moves where it starts.
    Start,
    /// Moves where it ends.
    End,
    /// Sets the length of a new note.
    Draw,
}

/// What a press would take hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Target {
    /// For a new note, the id it would have.
    id: NoteId,
    note: Note,
    kind: DragKind,
}

impl PianoRoll {
    pub fn new(song: &Song, track: TrackId, clip: Option<ClipId>) -> Self {
        let rows = Rows::Pitches;
        let mut roll = Self {
            pointed: None,
            track,
            color: 0,
            views: BTreeMap::new(),
            without_steps: BTreeSet::new(),
            clip,
            no_clip: None,
            notes: Vec::new(),
            length: 0,
            across: Axis::new(
                0.0,
                SMALLEST_TICK..=LONGEST_QUARTER / TICKS_PER_QUARTER as f64,
            ),
            down: rows.axis(true),
            rows,
            first_middle: None,
            keeps_whole: false,
            following: false,
            new_id: song.new_note_id(),
            spare: 0,
            spare_moves: 0,
            grid: GridSize::default(),
            auto: None,
            scale_key: None,
            keep_in_key: false,
            only_key: false,
            grid_height: 0.0,
            snap: true,
            draws: false,
            steps: true,
            brightens: true,
            last: (GridSize::default().ticks(), VELOCITY),
            chosen: BTreeSet::new(),
            copied: Vec::new(),
            copied_moves: Vec::new(),
            moves: BTreeMap::new(),
            heard_starts: BTreeMap::new(),
            pitch: rows.first(),
            tick: 0,
            key_place: false,
            anchor: None,
            pointer: [0.0; 2],
            pressed_note: None,
            pressed: false,
            lit: 0,
            drag: None,
            step_drag: None,
            choice_box: None,
            held_bar: None,
            playhead: None,
            playing: Playing::default(),
            head: Head::default(),
            commands: Vec::new(),
            hidden: 0,
            heard: Vec::new(),
            message: None,
            quantised: None,
            pasted_to_end: false,
            names: Vec::new(),
            pad_names: Vec::new(),
            resizable: false,
            end_drag: None,
            new_length: None,
            numbers: Vec::new(),
            shows_lane: false,
            lane_fits: false,
            lane: Lane::default(),
            lane_names: Vec::new(),
            loudness: None,
            lane_moves: Default::default(),
            lane_drag: None,
            move_step: 1,
            kind: String::new(),
            bend_control: None,
            bend_range: 0.0,
            ghosts: Vec::new(),
            crowding: Crowding::default(),
            marks_crowded: true,
        };
        roll.show(song);
        roll.first_middle = Some(roll.middle_of_notes());
        roll
    }

    /// The row to put in the middle, so that the notes are in sight.
    fn middle_of_notes(&self) -> f64 {
        let shown = self.notes.iter();
        let shown = shown.filter_map(|(_, note)| self.rows.row(note.pitch));
        let (top, bottom) = (shown.clone().min(), shown.max());
        let middle_c = self.rows.row(MIDDLE_C).unwrap_or(0);
        let ends = top.unwrap_or(middle_c) + bottom.unwrap_or(middle_c);
        (ends + 1) as f64 / 2.0
    }

    /// Shows another clip, or a track without one, at the place where it was last shown.
    pub fn choose_clip(&mut self, song: &Song, track: TrackId, clip: Option<ClipId>) {
        if (track, clip) == (self.track, self.clip) {
            return;
        }
        self.cancel_drag();
        let new = View {
            rows: self.rows,
            steps: true,
            across: self.across.clone(),
            down: self.down.clone(),
            first_middle: None,
            keeps_whole: false,
            pitch: self.rows.first(),
            tick: 0,
        };
        let known = self.views.remove(&(track, clip));
        let is_new = known.is_none();
        let new = known.unwrap_or(new);
        if self.rows != new.rows {
            self.names.clear();
        }
        let old = View {
            rows: std::mem::replace(&mut self.rows, new.rows),
            steps: std::mem::replace(&mut self.steps, new.steps),
            across: std::mem::replace(&mut self.across, new.across),
            down: std::mem::replace(&mut self.down, new.down),
            first_middle: std::mem::replace(&mut self.first_middle, new.first_middle),
            keeps_whole: std::mem::replace(&mut self.keeps_whole, new.keeps_whole),
            pitch: std::mem::replace(&mut self.pitch, new.pitch),
            tick: std::mem::replace(&mut self.tick, self.grid.before(new.tick)),
        };
        self.views.insert((self.track, self.clip), old);
        (self.track, self.clip) = (track, clip);
        // It may have changed while another clip of this track was chosen.
        let steps = !self.without_steps.contains(&track);
        if self.is_drums() && (is_new || steps != self.steps) {
            self.down = self.rows.axis(steps);
        }
        self.steps = steps;
        self.chosen.clear();
        self.anchor = None;
        self.key_place = false;
        self.pasted_to_end = false;
        self.show(song);
        if is_new {
            self.first_middle = Some(self.middle_of_notes());
        }
    }

    /// Starts again with another song, but keeps the grid and what was copied.
    pub fn restart(&mut self, song: &Song, track: TrackId, clip: Option<ClipId>) {
        let (grid, auto) = (self.grid, self.auto);
        let in_key = (self.keep_in_key, self.only_key);
        let (snap, draws) = (self.snap, self.draws);
        let (shows_lane, lane) = (self.shows_lane, self.lane);
        let marks = self.marks_crowded;
        let copied = std::mem::take(&mut self.copied);
        let copied_moves = std::mem::take(&mut self.copied_moves);
        let mut playing = std::mem::take(&mut self.playing);
        playing.forget();
        *self = Self::new(song, track, clip);
        self.playing = playing;
        (self.snap, self.draws) = (snap, draws);
        (self.copied, self.shows_lane, self.lane) = (copied, shows_lane, lane);
        self.copied_moves = copied_moves;
        self.marks_crowded = marks;
        self.set_grid(grid);
        self.auto = auto;
        (self.keep_in_key, self.only_key) = in_key;
        self.show(song);
    }

    /// Shows the song as it is now.
    pub fn show(&mut self, song: &Song) {
        let rows = self.rows;
        if let Some(track) = song.track(self.track) {
            // The key decides which pitches show, further down.
            let of_track = Rows::of(track);
            if of_track != Rows::Pitches || self.is_drums() {
                self.set_rows(of_track);
            }
            let pads = matches!(self.rows, Rows::Pads(_));
            let mut names: Vec<_> = track.pads().filter(|_| pads).collect();
            names.sort_by_key(|(_, pad)| std::cmp::Reverse(pad.info().note));
            let names: Vec<_> = names
                .iter()
                .map(|(_, pad)| pad.info().name.clone())
                .collect();
            if names != self.pad_names {
                self.pad_names = names;
                self.names.clear();
            }
            // Only the synth has a filter for each note.
            self.brightens = track.kind() == Track::SYNTH;
            self.color = track.info().color;
            if self.kind != track.kind() {
                self.kind = track.kind().into();
                self.bend_control = bend_control(track.kind());
            }
            let (_, sound) = track.instrument();
            let range = self
                .bend_control
                .map(|(id, usual)| sound.control(id).unwrap_or(usual));
            // As the instrument does.
            self.bend_range = range.unwrap_or_default().round();
        }
        let per_second = song.tempo().samples_per_tick(1.0).recip();
        self.move_step = ((per_second * MOVE_TIME) as i64).max(1);
        let clip = self.clip.and_then(|id| song.clip(id));
        let notes = clip.into_iter().flat_map(Clip::notes).collect::<Vec<_>>();
        let length = clip.map_or(0, |clip| clip.times().content_end());
        let moves = MoveKind::ALL.map(|kind| {
            let moves = clip.into_iter().flat_map(|clip| clip.moves(kind));
            moves.collect::<Vec<_>>()
        });
        if (&self.notes, self.length, &self.lane_moves) != (&notes, length, &moves) {
            // What it would do may no longer be right.
            self.cancel_drag();
        }
        (self.notes, self.lane_moves) = (notes, moves);
        let moving = clip.into_iter().flat_map(Clip::moving_notes);
        self.moves = moving.map(|(id, moves)| (id, Arc::clone(moves))).collect();
        self.heard_starts.clear();
        if let Some(clip) = clip.filter(|clip| clip.timing().is_some()) {
            let pairs = self.notes.iter().zip(clip.heard_notes());
            let starts = pairs.map(|((id, note), (_, heard))| (*id, (note.start, heard.start)));
            self.heard_starts
                .extend(starts.filter(|(_, (start, heard))| start != heard));
        }
        let clip_id = self.clip.filter(|id| song.clip(*id).is_some());
        let scale_key = clip_id.map_or(song.key(), |id| song.key_of(id));
        if self.scale_key != scale_key {
            self.scale_key = scale_key;
            self.names.clear();
        }
        // Other rows are somewhere else, so go to where the notes are.
        if rows != self.rows && (self.is_drums() || rows.are_drums()) {
            self.first_middle = Some(self.middle_of_notes());
        }
        self.show_key_rows();
        let has_row = |(_, note): &&(NoteId, Note)| self.rows.row(note.pitch).is_some();
        self.hidden = self.notes.len() - self.notes.iter().filter(has_row).count();
        self.new_id = song.new_note_id();
        // Without a clip there is no room for notes.
        self.spare = self.clip.map_or(0, |id| song.room_in(id));
        self.resizable = clip.is_some_and(|clip| part_length::can_change(clip.times()));
        self.spare_moves = self.clip.map_or(0, |id| song.spare_note_moves(id));
        self.set_length(length);
        if !self.chosen.is_empty() {
            // One that is hidden now must not be changed with the others.
            let ids: BTreeSet<_> = self.reachable().map(|(id, _)| *id).collect();
            self.chosen.retain(|id| ids.contains(id));
        }
    }

    /// Shows other rows, if the instrument has them, from where they begin.
    fn set_rows(&mut self, rows: Rows) {
        if rows == self.rows {
            return;
        }
        self.cancel_drag();
        self.rows = rows;
        self.down = rows.axis(self.steps);
        self.names.clear();
        (self.pitch, self.anchor) = (rows.first(), None);
        self.chosen.clear();
    }

    /// Whether the instrument can change the brightness of one note.
    pub fn brightens(&self) -> bool {
        self.brightens
    }

    /// Whether the rows are drums. They ring to their end, so nobody can stretch a hit.
    pub fn is_drums(&self) -> bool {
        self.rows.are_drums()
    }

    /// Whether the track shows steps to click. Only drums have them.
    pub fn shows_steps(&self) -> bool {
        self.steps && self.is_drums()
    }

    /// Shows steps on this track, or notes. Never changes the song.
    pub fn show_steps(&mut self, steps: bool) {
        if steps == self.steps || !self.is_drums() {
            return;
        }
        self.cancel_drag();
        self.steps = steps;
        if steps {
            self.without_steps.remove(&self.track);
        } else {
            self.without_steps.insert(self.track);
        }
        self.down = self.rows.axis(steps);
    }

    /// How many notes on this track have no row.
    pub fn hidden(&self) -> usize {
        self.hidden
    }

    /// The commands that put these notes in the clip.
    fn place_notes(&self, placed: &[(NoteId, Note)]) -> Vec<Command> {
        let place = |clip| note_edits::place(clip, &self.notes, self.length, placed);
        self.clip.map_or(Vec::new(), place)
    }

    pub fn has_clip(&self) -> bool {
        self.clip.is_some()
    }

    fn set_length(&mut self, length: i64) {
        let whole = !self.across.visible().is_empty() && self.across.bar().is_none();
        let before = self.across.clone();
        self.length = length;
        self.across.set_content(length as f64);
        if whole && self.across != before {
            self.across.fit();
            self.keeps_whole = true;
        }
        self.tick = self.tick.min(self.last_line());
    }

    /// The last line that a note can start on.
    fn last_line(&self) -> i64 {
        self.grid.before(self.length - 1).max(0)
    }

    /// Changes the grid. The next note is as long as one step of it.
    pub fn set_grid(&mut self, grid: GridSize) {
        self.auto = None;
        self.use_size(grid);
    }

    /// Sets the grid's size to go by the zoom.
    pub fn set_auto_grid(&mut self, auto: Auto) {
        if self.step_drag.is_some() {
            self.cancel_drag();
        }
        self.auto = Some(auto);
        // Not from whatever size was chosen by hand.
        if !self.is_dragging() && !self.across.visible().is_empty() {
            let size = self.automatic_size(auto, auto.first(self.across.scale()));
            self.use_size(size);
        }
    }

    pub fn auto_grid(&self) -> Option<Auto> {
        self.auto
    }

    /// Changes an automatic grid's size to suit the zoom. During a drag it holds still.
    pub fn follow_zoom(&mut self) {
        let Some(auto) = self.auto else {
            return;
        };
        if self.is_dragging() || self.across.visible().is_empty() {
            return;
        }
        let scale = self.across.scale();
        // A view that the user has not moved is still being shown for the first time.
        let size = if self.first_middle.is_some() {
            auto.first(scale)
        } else {
            auto.follow(self.grid, scale)
        };
        let size = self.automatic_size(auto, size);
        if size != self.grid {
            self.use_size(size);
        }
    }

    /// The boxes of the steps stay the same size at any zoom.
    fn automatic_size(&self, auto: Auto, by_zoom: GridSize) -> GridSize {
        if self.shows_steps() {
            auto.steps()
        } else {
            by_zoom
        }
    }

    fn use_size(&mut self, grid: GridSize) {
        if self.step_drag.is_some() {
            // It counts in the old steps.
            self.cancel_drag();
        }
        self.grid = grid;
        self.last.0 = grid.ticks();
        self.tick = grid.before(self.tick);
    }

    /// Whether the pointer keeps to the grid.
    pub fn snap(&self) -> bool {
        self.snap
    }

    pub fn set_snap(&mut self, snap: bool) {
        self.snap = snap;
    }

    /// Whether one click adds a note.
    pub fn draws(&self) -> bool {
        self.draws
    }

    pub fn set_draws(&mut self, draws: bool) {
        self.draws = draws;
    }

    /// Shows a lane below the grid, if there is room.
    pub fn show_lane(&mut self, shown: bool) {
        self.shows_lane = shown;
    }

    /// The lane that shows, or would if there were room.
    pub fn lane(&self) -> Lane {
        if self.is_drums() {
            Lane::Loudness
        } else {
            self.lane
        }
    }

    pub fn choose_lane(&mut self, lane: Lane) {
        if lane != self.lane {
            self.cancel_drag();
            self.lane = lane;
        }
    }

    /// The lane that Louder and Quieter work on, which is loudness while none shows.
    pub fn lane_for_keys(&self) -> Lane {
        if self.shows_lane && self.lane_fits {
            self.lane()
        } else {
            Lane::Loudness
        }
    }

    /// Whether the pedal or a wheel does anything in the clip.
    pub fn is_in_use(&self, lane: Lane) -> bool {
        let points = lane.control().map_or(&[][..], |kind| self.points(kind));
        points.first().is_some_and(|(at, _)| *at < self.length)
    }

    fn points(&self, kind: MoveKind) -> &[(i64, i16)] {
        let place = MoveKind::ALL.iter().position(|other| *other == kind);
        place.map_or(&[], |place| &self.lane_moves[place])
    }

    /// The part of a roll that shows notes.
    fn grid(&self, roll: Rect) -> Rect {
        let grid = grid(roll, self.rows.names());
        Rect::new(grid.x, grid.y, grid.w, grid.h - self.lane_height(grid))
    }

    /// The part of a roll that shows the lane. It has no height if that is hidden.
    fn lane_area(&self, roll: Rect) -> Rect {
        let grid = grid(roll, self.rows.names());
        let height = self.lane_height(grid);
        Rect::new(grid.x, grid.y + grid.h - height, grid.w, height)
    }

    fn lane_height(&self, both: Rect) -> f32 {
        let rows = match self.rows {
            Rows::Pitches | Rows::Some(_) => LEAST_ROWS,
            Rows::Drums | Rows::Pads(_) => self.rows.len().min(PLACES.len()),
        };
        let least = rows as f32 * ROW as f32;
        if self.shows_lane && both.h - velocity::HEIGHT >= least {
            velocity::HEIGHT
        } else {
            0.0
        }
    }

    /// The area of one sixteenth, which can be out of sight. `roll` is the area of the whole
    /// roll.
    #[cfg(test)]
    pub fn cell(&self, roll: Rect, pitch: u8, step: i64) -> Rect {
        let start = step * TICKS_PER_SIXTEENTH;
        self.area(roll, pitch, start..start + TICKS_PER_SIXTEENTH)
    }

    /// The area of some time at one pitch, which can be out of sight.
    fn area(&self, roll: Rect, pitch: u8, time: Range<i64>) -> Rect {
        let grid = self.grid(roll);
        let Some(row) = self.rows.row(pitch) else {
            return Rect::new(grid.x, grid.y, 0.0, 0.0);
        };
        Rect::new(
            self.x(grid, time.start),
            self.y(grid, row),
            ((time.end - time.start) as f64 * self.across.scale()) as f32,
            self.down.scale() as f32,
        )
    }

    /// Where a tick is in the window. Only exact near the view.
    fn x(&self, grid: Rect, tick: i64) -> f32 {
        (f64::from(grid.x) + self.across.place(tick as f64)) as f32
    }

    /// The top of a row in the window.
    fn y(&self, grid: Rect, row: usize) -> f32 {
        (f64::from(grid.y) + self.down.place(row as f64)) as f32
    }

    /// The row and tick at a point, which can be outside the grid.
    fn place(&self, size: Size, [x, y]: [f32; 2]) -> (i64, f64) {
        let grid = self.grid(size.area());
        let row = self.down.at(y - grid.y);
        (row.floor() as i64, self.across.at(x - grid.x))
    }

    /// Fits the view to a new size.
    fn set_size(&mut self, size: Size) {
        let grid = self.grid(size.area());
        self.lane_fits = !self.lane_area(size.area()).is_empty();
        self.across.set_view(grid.w);
        self.down.set_view(grid.h);
        self.grid_height = grid.h;
        // While the end of the part is dragged, the scale holds still, or it could not be taken
        // past the side.
        let first = self.first_middle.filter(|_| self.end_drag.is_none());
        if let Some(middle) = first {
            self.across.fit();
            let first = if self.shows_steps() {
                let size = self.auto.map_or(self.grid, Auto::steps);
                steps::FIRST_WIDTH / size.ticks() as f64
            } else {
                FIRST_QUARTER / TICKS_PER_QUARTER as f64
            };
            if self.across.scale() < first && !self.keeps_whole {
                self.across.set_scale(first);
            }
            self.down.set_scale(ROW);
            self.down.scroll_by(f32::NEG_INFINITY);
            let top = middle * self.down.scale() - f64::from(grid.h) / 2.0;
            self.down.scroll_by(top as f32);
        }
    }

    /// Notes that the user moved the view. Returns whether it changed.
    fn moved(&mut self, across: bool, down: bool) -> bool {
        if across {
            // Or the next frame would take the view straight back.
            self.following = false;
        }
        if across || down {
            self.first_middle = None;
        }
        if across {
            self.keeps_whole = false;
        }
        across || down
    }

    /// Scrolls just far enough to show some time at one pitch.
    fn reveal(&mut self, pitch: u8, time: Range<i64>) {
        let across = self.across.show(time.start as f64..time.end as f64);
        let row = self.rows.row(pitch).map(|row| row as f64);
        let down = row.is_some_and(|row| self.down.show(row..row + 1.0));
        self.moved(across, down);
    }

    /// Lights the rows of the notes being played, one bit for each pitch. Returns
    /// whether it changed.
    pub fn light(&mut self, pitches: u128) -> bool {
        std::mem::replace(&mut self.lit, pitches) != pitches
    }

    /// Drums have their pads to show what is played.
    fn is_lit(&self, row: usize) -> bool {
        let pitch = self.rows.pitch(row).filter(|_| !self.is_drums());
        pitch.is_some_and(|pitch| self.lit & (1 << pitch) != 0)
    }

    /// Scrolls just far enough to show the row of a note that is played, or that was
    /// recorded. Not during a drag, because that would move what is under the pointer.
    pub fn show_pitch(&mut self, pitch: u8) {
        let Some(row) = self.rows.row(pitch).filter(|_| !self.pressed) else {
            return;
        };
        let row = row as f64;
        if self.down.visible().is_empty() {
            // It has not been laid out yet, so begin there.
            self.first_middle = Some(row + 0.5);
            return;
        }
        let down = self.down.show(row..row + 1.0);
        self.moved(false, down);
    }

    /// Scrolls just far enough to show these notes, or the first and highest of them.
    fn reveal_notes(&mut self, notes: &[(NoteId, Note)]) {
        let start = notes.iter().map(|(_, note)| note.start).min();
        let end = notes.iter().map(|(_, note)| note.end()).max();
        let rows = notes
            .iter()
            .filter_map(|(_, note)| self.rows.row(note.pitch));
        let (top, bottom) = (rows.clone().min(), rows.max());
        if let (Some(start), Some(end), Some(top), Some(bottom)) = (start, end, top, bottom) {
            let across = self.across.show(start as f64..end as f64);
            let down = self.down.show(top as f64..bottom as f64 + 1.0);
            self.moved(across, down);
        }
    }

    /// Scrolls to the keyboard's place.
    fn reveal_keyboard(&mut self) {
        self.reveal(self.pitch, self.tick..self.tick + self.grid.ticks());
    }

    /// Zooms time around the keyboard's place, or the middle if that is out of sight.
    fn zoom_time(&mut self, by: f32) {
        let here = self.tick as f64;
        let seen = self.across.visible();
        let around = if seen.contains(&here) {
            here
        } else {
            (seen.start + seen.end) / 2.0
        };
        let around = self.across.place(around) as f32;
        let zoomed = self.across.zoom(by, around);
        self.moved(zoomed, false);
    }

    /// Fits the clip across, with rows of the usual height.
    fn fit(&mut self) {
        let across = self.across.fit();
        let old = self.down.clone();
        let seen = self.down.visible();
        let middle = self.down.place((seen.start + seen.end) / 2.0) as f32;
        self.down.zoom((ROW / self.down.scale()) as f32, middle);
        // The zoom was rounded.
        self.down.set_scale(ROW);
        let down = self.down != old;
        self.moved(across, down);
    }

    /// Zooms time one step, around the keyboard's place.
    pub fn zoom(&mut self, closer: bool) {
        if self.clip.is_none() {
            return;
        }
        self.zoom_time(if closer { KEY_ZOOM } else { 1.0 / KEY_ZOOM });
    }

    /// Whether any notes are chosen.
    pub fn has_chosen(&self) -> bool {
        !self.chosen.is_empty()
    }

    /// Whether an action would do anything now.
    pub fn can(&self, action: NoteAction) -> bool {
        let pitches = || note_edits::pitch_to_move(&self.group());
        let can_move_octave = !self.is_drums();
        match action {
            _ if self.clip.is_none() => false,
            NoteAction::Fit => true,
            _ if self.is_dragging() => false,
            NoteAction::ChooseAll | NoteAction::Quantise => self.reachable().next().is_some(),
            // A synth part with no notes can be given a melody.
            NoteAction::Reshape => !self.is_drums() || self.reachable().next().is_some(),
            NoteAction::Paste => !self.copied.is_empty(),
            NoteAction::Cut | NoteAction::Copy | NoteAction::Duplicate | NoteAction::Delete => {
                self.has_target()
            }
            NoteAction::ClearMoves => !self.target_moves().is_empty(),
            NoteAction::ToKey => self.outside_key().next().is_some(),
            NoteAction::MarkCrowded => true,
            NoteAction::OpenUp => {
                !self.crowding.marked().is_empty() && self.crowding.can_open(&self.open_targets())
            }
            _ if self.chosen.is_empty() => false,
            NoteAction::Join => !self.is_drums() && !self.joined().is_empty(),
            NoteAction::OctaveUp => can_move_octave && *pitches().end() > 0,
            NoteAction::OctaveDown => can_move_octave && *pitches().start() < 0,
        }
    }

    pub fn act(&mut self, action: NoteAction) {
        if !self.can(action) {
            return;
        }
        if !matches!(
            action,
            NoteAction::Fit | NoteAction::Reshape | NoteAction::MarkCrowded
        ) {
            self.anchor = None;
        }
        match action {
            NoteAction::ChooseAll => {
                self.chosen = self.reachable().map(|(id, _)| *id).collect();
            }
            NoteAction::Copy => self.copy(),
            NoteAction::Cut => {
                self.copy();
                self.remove_targets();
            }
            NoteAction::Paste => {
                // After undo, nothing that was pasted is left, so its place is free again.
                let at = if self.pasted_to_end && !self.chosen.is_empty() {
                    self.length
                } else {
                    self.tick
                };
                let copied = self.copied.iter().copied();
                let mut copied: Vec<_> = copied
                    .filter(|note| self.rows.row(note.pitch).is_some())
                    .collect();
                // The keyboard goes past what is pasted, which no key asked for.
                self.key_place = false;
                if self.is_drums() {
                    for note in &mut copied {
                        note.length = note.length.min(HIT);
                    }
                }
                let mut copies = note_edits::paste(&copied, at, self.length, self.new_id);
                copies.left_out += self.copied.len() - copied.len();
                let end = copies.notes.iter().map(|(_, note)| note.end()).max();
                let moving = self.copied_moves.clone();
                if self.add_copies(copies, &moving)
                    && let Some(end) = end
                {
                    // The first line where nothing that was pasted still sounds.
                    let line = self.grid.before(end - 1) + self.grid.ticks();
                    self.tick = line.min(self.last_line());
                    self.pasted_to_end = line >= self.length;
                }
            }
            NoteAction::Duplicate => {
                let copies = note_edits::duplicate(&self.target_notes(), self.length, self.new_id);
                let first = earliest(&copies.notes);
                if self.add_copies(copies, &self.target_moves())
                    && let Some((_, first)) = first
                {
                    (self.pitch, self.tick) = (first.pitch, self.grid.before(first.start));
                    self.pasted_to_end = false;
                }
            }
            NoteAction::Delete => self.remove_targets(),
            NoteAction::Join => self.commands.extend(self.joined()),
            NoteAction::ToKey => {
                let placed = self.moved_to_key();
                self.commands.extend(self.place_notes(&placed));
            }
            NoteAction::ClearMoves => {
                for (id, _) in self.targets() {
                    let Some(moves) = self.moves.get(&id) else {
                        continue;
                    };
                    let kinds = NoteMoveKind::ALL.into_iter();
                    let kinds = kinds.filter(|kind| !moves.points(*kind).is_empty());
                    let clear = |kind| Command::SetNoteMoves(id, kind, Vec::new());
                    self.commands.extend(kinds.map(clear));
                }
            }
            NoteAction::OctaveUp => self.nudge_octave(true),
            NoteAction::OctaveDown => self.nudge_octave(false),
            NoteAction::Fit => self.fit(),
            NoteAction::Quantise => self.quantise(),
            NoteAction::OpenUp => self.open_up(),
            NoteAction::MarkCrowded => self.marks_crowded = !self.marks_crowded,
            // The studio does this.
            NoteAction::Reshape => {}
        }
    }

    /// How the notes that move by themselves do so.
    pub fn moving(&self) -> &BTreeMap<NoteId, Arc<NoteMoves>> {
        &self.moves
    }

    /// The notes that start in what repeats and have a row. A clip can have others after
    /// that, which are not heard and mostly out of sight, and hits that no drum plays.
    /// Nothing that people do may change those.
    fn reachable(&self) -> impl Iterator<Item = &(NoteId, Note)> {
        self.notes
            .iter()
            .filter(|(_, note)| note.start < self.length && self.rows.row(note.pitch).is_some())
    }

    /// Remembers a right-click, for the menu.
    fn point_out(&mut self, under: NoteId, tick: i64, steps: bool) {
        self.pointed = Some(Pointed {
            ids: self.chosen.iter().copied().collect(),
            under,
            tick,
            steps,
        });
    }

    /// The right-click since the last call.
    pub fn take_pointed(&mut self) -> Option<Pointed> {
        self.pointed.take()
    }

    /// Chooses those of these notes that are still there. Returns whether any are.
    pub fn choose_these(&mut self, ids: &[NoteId]) -> bool {
        let left: BTreeSet<_> = self
            .reachable()
            .map(|(id, _)| *id)
            .filter(|id| ids.contains(id))
            .collect();
        if left.is_empty() {
            return false;
        }
        self.chosen = left;
        true
    }

    /// Whether the note can be cut in two at all.
    pub fn can_cut(&self, id: NoteId) -> bool {
        let note = self.reachable().find(|(other, _)| *other == id);
        !self.is_drums()
            && note.is_some_and(|(_, note)| {
                note.start + SHORTEST <= (note.end() - SHORTEST).min(self.length - 1)
            })
    }

    /// Cuts the note in two at the grid line nearest this tick, as Option and a right-click
    /// there do.
    pub fn cut_at(&mut self, id: NoteId, tick: i64) {
        let note = self.reachable().find(|(other, _)| *other == id).copied();
        if let Some((id, note)) = note {
            self.cut_here(id, note, tick, false);
        }
    }

    /// Cuts a note in two at the grid line nearest the pointer, or where the pointer is if
    /// there is no line inside it, Snap is off or Command is held. A hit has no length to cut.
    fn cut_here(&mut self, id: NoteId, note: Note, tick: i64, free: bool) {
        if self.is_drums() || !self.reachable().any(|(other, _)| *other == id) {
            return;
        }
        // Neither half is shorter than 1/128, and the second is heard.
        let first = note.start + SHORTEST;
        let last = (note.end() - SHORTEST).min(self.length - 1);
        if first > last {
            self.message = Some(TOO_SHORT_TO_CUT.into());
            return;
        }
        // The first and last grid lines inside the note, if any are.
        let lowest = self.grid.before(first + self.grid.ticks() - 1);
        let highest = self.grid.before(last);
        let free = free || !self.snap;
        let at = if !free && lowest <= highest {
            self.grid.nearest(tick).clamp(lowest, highest)
        } else {
            tick.clamp(first, last)
        };
        let before = Note {
            length: at - note.start,
            ..note
        };
        let after = Note {
            start: at,
            length: note.end() - at,
            ..note
        };
        let clip = self.clip.expect("there is a note");
        let mut commands = vec![
            Command::ChangeNote(id, before),
            Command::AddNote(clip, self.new_id, after),
        ];
        if !self.has_room(&commands) {
            return;
        }
        // Each half moves as the note did there.
        if let Some(moves) = self.moves.get(&id) {
            let (first_half, second_half) = moves.split(at - note.start);
            let gained = (first_half.count() + second_half.count()).saturating_sub(moves.count());
            if gained > self.spare_moves {
                self.message = Some(FULL_OF_MOVES.into());
                return;
            }
            let kinds = NoteMoveKind::ALL.into_iter();
            let kinds = kinds.filter(|kind| !moves.points(*kind).is_empty());
            let change = |kind| {
                let points = first_half.points(kind).to_vec();
                Command::SetNoteMoves(id, kind, points)
            };
            // The first half is shortened before there is a second, which leaves room for it.
            let mut changed: Vec<_> = kinds.map(change).collect();
            changed.append(&mut commands);
            commands = changed;
            note_edits::add_moves(&mut commands, |_, _| Some(second_half.clone()));
        }
        if self.chosen.contains(&id) {
            self.chosen.insert(self.new_id);
        }
        self.commands.extend(commands);
    }

    /// What would join the chosen notes.
    fn joined(&self) -> Vec<Command> {
        let notes: Vec<_> = self.reachable().copied().collect();
        patterns::join(&notes, &self.chosen)
    }

    /// Moves the chosen notes to the nearest lines, or every note if none is chosen.
    fn quantise(&mut self) {
        let notes: Vec<_> = self.reachable().copied().collect();
        let (notes, size, end) = (&notes, self.grid, self.length);
        let changes = if self.chosen.is_empty() {
            quantised(notes, size, end)
        } else {
            quantised_among(notes, &self.chosen, size, end)
        };
        if changes.is_empty() {
            let mut asked = notes
                .iter()
                .filter(|(id, _)| self.chosen.is_empty() || self.chosen.contains(id));
            let on_lines = asked.all(|(_, note)| size.nearest(note.start) == note.start);
            let message = if on_lines { ON_GRID } else { NONE_CAN_MOVE };
            self.quantised = Some(message.into());
            return;
        }
        // Others were only shortened, to make room.
        let start = |id| {
            notes
                .iter()
                .find(|(other, _)| *other == id)
                .map(|(_, note)| note.start)
        };
        let moved = changes
            .iter()
            .filter(|(id, note)| start(*id) != Some(note.start));
        self.quantised = Some(moved_text(moved.count(), size));
        // The keyboard stays on the note that it means.
        let here = self.note_here().map(|(id, _)| id);
        if let Some((_, note)) = changes.iter().find(|(id, _)| Some(*id) == here) {
            self.tick = self.grid.before(note.start);
        }
        self.pasted_to_end = false;
        let commands = self.place_notes(&changes);
        self.commands.extend(commands);
    }

    /// Does what Louder and Quieter mean in the lane that shows. Not during a drag.
    pub fn change_lane(&mut self, up: bool, heard: bool) {
        match self.lane_for_keys().control() {
            None => self.change_loudness(up, heard),
            Some(_) if self.is_dragging() => {}
            Some(MoveKind::Pedal) => self.hold_pedal(up),
            Some(kind) => self.move_wheel(kind, up),
        }
    }

    /// Asks for a change to the pedal or a wheel, unless it would do nothing.
    fn change_moves(&mut self, kind: MoveKind, change: move_lane::Change) {
        let Some(clip) = self.clip else { return };
        let old = self.points(kind);
        let mut new = change.applied(old);
        // A value that repeats the one before it is no movement.
        let mut last = 0;
        new.retain(|(_, value)| std::mem::replace(&mut last, *value) != *value);
        if new != old {
            let move_lane::Change { range, points } = change;
            let command = Command::SetMoves(clip, kind, range, points);
            self.commands.push(command);
        }
    }

    /// Holds the pedal under the chosen notes, or lifts it.
    fn hold_pedal(&mut self, down: bool) {
        let group = self.targets();
        let Some((_, first)) = earliest(&group) else {
            return;
        };
        let end = group.iter().map(|(_, note)| note.end()).max();
        let end = end.unwrap_or_default().min(self.length);
        let start = if !down {
            first.start
        } else if first.length > AFTER_NOTE {
            first.start + AFTER_NOTE
        } else {
            first.start + first.length / 2
        };
        if start < end {
            let points = vec![(start, down.into())];
            let range = start..end;
            self.change_moves(MoveKind::Pedal, move_lane::Change { range, points });
        }
    }

    /// Moves a wheel under the chosen notes by one step, as far as it can go at each point.
    fn move_wheel(&mut self, kind: MoveKind, up: bool) {
        let group = self.targets();
        let mut times: Vec<_> = group
            .iter()
            .map(|(_, note)| note.start..note.end().min(self.length))
            .collect();
        times.sort_by_key(|time| time.start);
        let mut first = None;
        for range in move_lane::joined(times) {
            let old = self.points(kind);
            let mut points = vec![(range.start, move_lane::value_at(old, range.start))];
            let inside = |(at, _): &&(i64, i16)| range.start < *at && *at < range.end;
            points.extend(old.iter().filter(inside));
            for (_, value) in &mut points {
                *value = move_lane::moved(kind, *value, up);
            }
            first = first.or(points.first().map(|(_, value)| *value));
            self.change_moves(kind, move_lane::Change { range, points });
        }
        let text = first.map(|value| move_lane::text(kind, value, self.bend_range));
        self.message = text.or(self.message.take());
    }

    /// Makes the chosen notes louder or softer by one step, each as far as it can go. Not
    /// during a drag.
    fn change_loudness(&mut self, louder: bool, heard: bool) {
        if self.is_dragging() {
            return;
        }
        let by = if louder { LOUDER } else { -LOUDER };
        let group = self.targets();
        let Some((_, first)) = earliest(&group) else {
            return;
        };
        self.anchor = None;
        let louder = |note: Note| Note {
            velocity: velocity::louder(note.velocity, by),
            ..note
        };
        let changes = group.iter().map(|(id, note)| (*id, *note, louder(*note)));
        let changes = changes.filter(|(_, old, new)| old != new);
        let commands: Vec<_> = changes
            .map(|(id, _, new)| Command::ChangeNote(id, new))
            .collect();
        let first = louder(first);
        self.message = Some(loudness_text(first.velocity));
        self.last.1 = first.velocity;
        if heard && !commands.is_empty() {
            self.hear(first);
        }
        self.commands.extend(commands);
    }

    /// The chosen notes.
    fn group(&self) -> Vec<(NoteId, Note)> {
        let notes = self.notes.iter();
        let chosen = notes.filter(|(id, _)| self.chosen.contains(id));
        chosen.copied().collect()
    }

    /// What Delete, Copy, Louder and the like act on: the chosen notes, or with none chosen,
    /// what is at the keyboard's place if a key put it there.
    fn targets(&self) -> Vec<(NoteId, Note)> {
        if !self.chosen.is_empty() || !self.key_place {
            return self.group();
        }
        if self.shows_steps() {
            let step = self.tick / self.grid.ticks();
            return self.hits_in(self.pitch, step).collect();
        }
        self.note_here().into_iter().collect()
    }

    /// Whether there is anything to make louder or softer.
    pub fn has_target(&self) -> bool {
        !self.targets().is_empty()
    }

    fn target_notes(&self) -> Vec<Note> {
        self.targets().into_iter().map(|(_, note)| note).collect()
    }

    /// How those move by themselves, for those that do.
    fn target_moves(&self) -> Moving {
        let moves = |(id, note)| Some((note, Arc::clone(self.moves.get(&id)?)));
        self.targets().into_iter().filter_map(moves).collect()
    }

    fn copy(&mut self) {
        self.copied = self.target_notes();
        self.copied_moves = self.target_moves();
    }

    fn remove_targets(&mut self) {
        let targets = self.targets().into_iter();
        self.commands
            .extend(targets.map(|(id, _)| Command::RemoveNote(id)));
    }

    /// Adds and chooses these notes, if the song has room. `moving` is how the notes move that
    /// they are copies of. Returns whether any were added.
    fn add_copies(&mut self, copies: Copies, moving: &Moving) -> bool {
        let mut commands = self.place_notes(&copies.notes);
        note_edits::copy_moves(&mut commands, &copies, moving);
        let Copies {
            notes, left_out, ..
        } = copies;
        if !self.has_room(&commands) {
            return false;
        }
        if left_out > 0 {
            let notes = if left_out == 1 { "note" } else { "notes" };
            self.message = Some(format!("{left_out} {notes} did not fit."));
        }
        if notes.is_empty() {
            return false;
        }
        self.commands.extend(commands);
        self.chosen = notes.iter().map(|(id, _)| *id).collect();
        self.reveal_notes(&notes);
        true
    }

    /// Whether the song could have all the notes after these commands. If not, says so.
    fn has_room(&mut self, commands: &[Command]) -> bool {
        let count = |adds: bool| {
            let commands = commands.iter().filter(|command| match command {
                Command::AddNote(..) | Command::AddMovingNote(..) => adds,
                Command::RemoveNote(_) => !adds,
                _ => false,
            });
            commands.count()
        };
        if count(true) > self.spare + count(false) {
            self.message = Some(FULL.into());
            return false;
        }
        // A note that is only made shorter is removed and added again.
        let mut removed = BTreeSet::new();
        let mut added = 0;
        for command in commands {
            match command {
                Command::RemoveNote(id) => _ = removed.insert(*id),
                Command::AddNote(_, id, _) => _ = removed.remove(id),
                Command::AddMovingNote(_, _, _, moves) => added += moves.count(),
                _ => {}
            }
        }
        let gone = removed.iter().filter_map(|id| self.moves.get(id));
        let gone: usize = gone.map(|moves| moves.count()).sum();
        if added > self.spare_moves + gone {
            self.message = Some(FULL_OF_MOVES.into());
            return false;
        }
        true
    }

    /// Keeps the keyboard on the part of the note that is being dragged, and the view with
    /// it if the pointer has left the grid.
    fn follow_drag(&mut self) {
        let Some(drag) = &self.drag else { return };
        let (now, kind, outside) = (drag.now, drag.kind, drag.outside);
        let held = drag.tick as i64;
        let held = match kind {
            DragKind::Move => held - drag.note.start + now.start,
            _ => held,
        };
        let held = held.clamp(now.start, now.end() - 1);
        self.pitch = now.pitch;
        self.tick = self.grid.before(held);
        if !outside {
            return;
        }
        // The part that the pointer holds, because the whole note may not fit.
        // Then the note stays under the pointer rather than running away.
        let part = self.grid.ticks().min(TICKS_PER_SIXTEENTH).min(now.length);
        let start = match kind {
            DragKind::Move => now.start + (held - now.start) / part * part,
            DragKind::Start => now.start,
            DragKind::End | DragKind::Draw => now.end() - part,
        };
        self.reveal(now.pitch, start..(start + part).min(now.end()));
        // At either end a moved note can go no further, so the rest of it can show too.
        // Not while stretching: the pointer would then be over another place.
        let at_end = now.start == 0 || now.end() == self.length;
        let seen = self.across.visible();
        if kind == DragKind::Move && at_end && now.length as f64 <= seen.end - seen.start {
            let moved = self.across.show(now.start as f64..now.end() as f64);
            self.moved(moved, false);
        }
    }

    /// Every note in the clip.
    pub fn notes(&self) -> &[(NoteId, Note)] {
        &self.notes
    }

    /// The end of what repeats, in ticks.
    pub fn part_end(&self) -> i64 {
        self.length
    }

    pub fn grid_size(&self) -> GridSize {
        self.grid
    }

    /// The notes that may be changed.
    pub fn reachable_ids(&self) -> BTreeSet<NoteId> {
        self.reachable().map(|(id, _)| *id).collect()
    }

    pub fn chosen_ids(&self) -> &BTreeSet<NoteId> {
        &self.chosen
    }

    /// Chooses those of these that can be changed.
    pub fn set_chosen(&mut self, ids: &BTreeSet<NoteId>) {
        let mut reachable = self.reachable_ids();
        reachable.retain(|id| ids.contains(id));
        self.chosen = reachable;
    }

    pub fn set_ghosts(&mut self, notes: Vec<Note>) {
        self.ghosts = notes;
    }

    fn paint_ghosts(&self, grid: Rect, theme: Theme, scene: &mut Scene) {
        let color = theme.faint_text().with_opacity(0.35);
        for &note in &self.ghosts {
            if self.rows.row(note.pitch).is_some() {
                self.paint_note(grid, note, color, scene);
            }
        }
    }

    /// Whether notes are being dragged, or a box around them. Until that ends, the song does
    /// not change.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
            || self.end_drag.is_some()
            || self.step_drag.is_some()
            || self.choice_box.is_some()
            || self.loudness.is_some()
            || self.lane_drag.is_some()
    }

    /// Chooses none. Returns whether any were chosen.
    pub fn choose_none(&mut self) -> bool {
        let any = !self.chosen.is_empty();
        self.chosen.clear();
        self.anchor = None;
        any
    }

    fn before(&self) -> Before {
        Before {
            pitch: self.pitch,
            tick: self.tick,
            chosen: self.chosen.clone(),
        }
    }

    /// Puts everything back as it was before the drag. Returns whether there was one.
    fn cancel_drag(&mut self) -> bool {
        if self.end_drag.take().is_some() {
            self.fit_content();
            return true;
        }
        if let Some(choice) = self.choice_box.take() {
            self.go_back(choice.before);
            return true;
        }
        if self.lane_drag.take().is_some() {
            return true;
        }
        if let Some((_, before)) = self.loudness.take() {
            self.go_back(before);
            return true;
        }
        if let Some(step) = self.step_drag.take() {
            self.go_back(step.before);
            return true;
        }
        let Some(drag) = self.drag.take() else {
            return false;
        };
        self.go_back(drag.before);
        true
    }

    fn go_back(&mut self, before: Before) {
        (self.pitch, self.tick, self.chosen) = (before.pitch, before.tick, before.chosen);
    }

    /// Asks for what the drag has shown.
    fn finish_drag(&mut self) {
        if let Some(drag) = self.end_drag.take() {
            self.fit_content();
            if drag.now != self.length {
                self.new_length = Some(drag.now);
            }
            return;
        }
        if let Some(choice) = self.choice_box.take() {
            self.finish_box(&choice);
        }
        self.finish_loudness();
        self.finish_lane();
        self.finish_steps();
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !self.has_room(&drag.commands) {
            return self.go_back(drag.before);
        }
        if drag.removes && !drag.changed {
            return self.commands.push(Command::RemoveNote(drag.id));
        }
        self.commands.extend(drag.commands);
        // A click means only this one, even if others were chosen with it.
        self.choose(drag.id, drag.now);
        if drag.changed {
            self.chosen = drag.placed.iter().map(|(id, _)| *id).collect();
        }
    }

    /// A click on empty space moves the keyboard there, so that this is where Paste goes.
    fn finish_box(&mut self, choice: &ChoiceBox) {
        let (row, tick) = choice.from;
        if choice.drawn || !(0.0..self.length as f64).contains(&tick) {
            return;
        }
        if let Some(pitch) = self.rows.pitch(row as usize) {
            (self.pitch, self.tick) = (pitch, self.grid.before(tick as i64));
            self.pasted_to_end = false;
        }
    }

    /// Chooses only this note.
    fn choose(&mut self, id: NoteId, note: Note) {
        self.chosen = BTreeSet::from([id]);
        self.remember(note);
    }

    /// Makes the next note to be added like this one.
    fn remember(&mut self, note: Note) {
        self.last.1 = note.velocity;
        if !self.is_drums() {
            self.last.0 = note.length;
        }
    }

    /// Every note as it looks now, and how to draw it. Dragged notes come last, on top.
    fn shown(&self) -> impl Iterator<Item = (NoteId, Note, Look)> + '_ {
        let drag = self.drag.as_ref();
        let step = self.step_drag.as_ref();
        let beneath = drag.map(|drag| &drag.beneath);
        let beneath = beneath.or(step.map(|step| &step.beneath));
        let added = step.map_or(&[][..], |step| &step.added);
        let placed = drag.map_or(&[][..], |drag| &drag.placed);
        let ids: BTreeSet<_> = placed.iter().map(|(id, _)| *id).collect();
        let notes = self.notes.iter().filter(move |(id, _)| !ids.contains(id));
        let others = notes.map(move |(id, note)| {
            let mut note = *note;
            if let Some(velocity) = self.new_velocity(*id) {
                note.velocity = velocity;
            }
            let look = match beneath.and_then(|beneath| beneath.get(id)) {
                Some(None) => Look::Removed,
                Some(Some(new)) => {
                    note = *new;
                    Look::Shortened
                }
                // While a copy is dragged, the copy is what is chosen.
                None if drag.is_none() && self.chosen.contains(id) => Look::Chosen,
                None => Look::Usual,
            };
            (*id, note, look)
        });
        let added = added.iter().map(|(id, note)| (*id, *note, Look::Usual));
        let placed = placed.iter().map(|(id, note)| (*id, *note, Look::Chosen));
        others.chain(added).chain(placed)
    }

    /// Every note as it would be if the button were released now.
    #[cfg(test)]
    pub fn result(&self) -> Vec<Note> {
        let shown = self.shown().filter(|(.., look)| *look != Look::Removed);
        shown.map(|(_, note, _)| note).collect()
    }

    /// The parts that show the notes and how loud they are.
    #[cfg(test)]
    pub fn areas(&self, roll: Rect) -> [Rect; 2] {
        [self.grid(roll), self.lane_area(roll)]
    }

    #[cfg(test)]
    pub fn ghosts(&self) -> &[Note] {
        &self.ghosts
    }

    /// Where the bar of each note is, by when the notes start.
    #[cfg(test)]
    pub fn bars(&self, roll: Rect) -> Vec<Rect> {
        let area = self.lane_area(roll);
        let mut bars = self.loudness_bars(area);
        bars.sort_by(|a, b| a.x.total_cmp(&b.x));
        bars.into_iter().map(|bar| bar.rect(area)).collect()
    }

    /// The chosen notes.
    #[cfg(test)]
    pub fn chosen(&self) -> Vec<Note> {
        self.group().into_iter().map(|(_, note)| note).collect()
    }

    #[cfg(test)]
    pub fn playhead(&self) -> Option<i64> {
        self.playhead
    }

    /// Keeps the playhead in sight from now on, until the user moves the view.
    pub fn follow(&mut self) {
        self.following = true;
    }

    /// Moves the playhead to a position in ticks, and the view with it. `quiet` has a bit
    /// for each pitch that is not heard, and is `None` while nothing of this track is.
    /// Returns whether anything changed.
    pub fn set_playhead(
        &mut self,
        position: Option<i64>,
        quiet: Option<u128>,
        now: Instant,
    ) -> bool {
        let faded = self.follow_heard(position, quiet, now);
        let old = std::mem::replace(&mut self.playhead, position);
        let turned = self.following
            && !self.pressed
            && position.is_some_and(|at| self.across.turn_page(at as f64));
        if turned {
            self.first_middle = None;
        }
        turned || faded || old != position
    }

    /// Fades the notes by which of them are heard here. Returns whether anything changed.
    fn follow_heard(&mut self, position: Option<i64>, quiet: Option<u128>, now: Instant) -> bool {
        let reach = self.head.advance(position.filter(|_| quiet.is_some()));
        let heard = quiet.map(|quiet| {
            let Some(reach) = reach else {
                return BTreeSet::new();
            };
            let heard = self.notes.iter().filter(|(id, note)| {
                // As far before or after where it is drawn as the clip's timing puts it.
                let late = self.heard_starts.get(id);
                let late = late.map_or(0, |(start, heard)| heard - start);
                quiet & (1 << note.pitch) == 0 && reach.hears(note.start + late, note.end() + late)
            });
            heard.map(|(id, _)| *id).collect()
        });
        self.playing.follow(heard.as_ref(), now)
    }

    /// Whether to change colours at once, without fading.
    pub fn set_at_once(&mut self, at_once: bool) {
        self.playing.set_at_once(at_once);
    }

    /// Whether notes still fade.
    pub fn is_fading(&self) -> bool {
        self.playing.is_moving()
    }

    /// The part of its normal strength that this note shows. One that is being changed
    /// keeps all of it.
    fn strength(&self, id: NoteId) -> f32 {
        let added = self.step_drag.as_ref().map(|step| &step.added);
        let added = added.is_some_and(|added| added.iter().any(|(other, _)| *other == id));
        if added || self.new_velocity(id).is_some() {
            1.0
        } else {
            self.playing.strength(id, RESTING_NOTE)
        }
    }

    /// Takes the changes that the user has asked for since the last call.
    pub fn take_length(&mut self) -> Option<i64> {
        self.new_length.take()
    }

    /// Where the end of the part is drawn.
    fn end_shown(&self) -> i64 {
        self.end_drag.as_ref().map_or(self.length, |drag| drag.now)
    }

    /// Whether a press here would take hold of the end of the part.
    fn is_on_end(&self, roll: Rect, [x, y]: [f32; 2]) -> bool {
        let grid = self.grid(roll);
        let end = self.x(grid, self.length);
        self.resizable
            && (roll.y..grid.y).contains(&y)
            && (grid.x..=grid.x + grid.w + END_GRAB).contains(&x)
            && (end - END_GRAB - END_FLAG..=end + END_GRAB).contains(&x)
    }

    /// Whether a point of the grid is at the side where the part ends.
    fn is_by_side(&self, roll: Rect, [x, y]: [f32; 2]) -> bool {
        let grid = self.grid(roll);
        let end = self.x(grid, self.length);
        self.resizable
            && (grid.y..grid.y + grid.h).contains(&y)
            && (grid.x..=grid.x + grid.w).contains(&end)
            && (end - SIDE_INSIDE..=end + SIDE_OUTSIDE).contains(&x)
    }

    /// Whether a press here would take hold of the end of the part by the side of the grid.
    /// Notes and hits there come first.
    fn is_on_side(&self, size: Size, point: [f32; 2]) -> bool {
        if !self.is_by_side(size.area(), point) {
            return false;
        }
        if !self.shows_steps() {
            return self.target(size, point, false).is_none();
        }
        let step = self.step_at(size, point);
        step.is_none_or(|(pitch, step)| self.hits_in(pitch, step).next().is_none())
    }

    /// Follows the pointer with the end of the part, to a bar line unless `free`.
    fn drag_end(&mut self, size: Size, point: [f32; 2]) {
        let grid = self.grid(size.area());
        let at = self.across.at(point[0] - grid.x);
        let length = self.length;
        let Some(drag) = &mut self.end_drag else {
            return;
        };
        drag.point = point[0];
        drag.moved |= f64::from((point[0] - drag.from).abs()) >= SLACK;
        if !drag.moved {
            return;
        }
        let unit = if drag.free {
            TICKS_PER_SIXTEENTH
        } else {
            bar_start(1)
        };
        let units = (at / unit as f64).round() as i64;
        drag.now = units.clamp(1, Song::LONGEST / unit) * unit;
        // Room for one more bar, so that there is somewhere to scroll to.
        let content = drag.now.max(length) + bar_start(1);
        let scale = drag.scale;
        self.across.set_content(content as f64);
        self.across.set_scale(scale);
    }

    /// How fast the view scrolls under the end of the part, in points a second.
    fn end_speed(&self) -> f32 {
        let Some(drag) = self.end_drag.as_ref().filter(|drag| drag.moved) else {
            return 0.0;
        };
        let x = drag.point - self.rows.names();
        let left = SCROLL_ZONE - x;
        let right = x - (drag.width - SCROLL_ZONE);
        // Only towards where it is being taken. The end is often already near a side when it
        // is picked up.
        if left > 0.0 && drag.point < drag.from && self.across.visible().start > 0.0 {
            -(left * SCROLL_SPEED).min(SCROLL_FASTEST)
        } else if right > 0.0 && drag.point > drag.from {
            (right * SCROLL_SPEED).min(SCROLL_FASTEST)
        } else {
            0.0
        }
    }

    /// Whether the view is scrolling under a drag, so another frame must follow.
    pub fn is_auto_scrolling(&self) -> bool {
        self.end_speed() != 0.0
    }

    /// Scrolls for a drag of the end near a side. Returns whether the view moved.
    pub fn auto_scroll(&mut self, size: Size, now: Instant) -> bool {
        let speed = self.end_speed();
        let Some(drag) = &mut self.end_drag else {
            return false;
        };
        if speed == 0.0 {
            drag.scrolled_at = None;
            return false;
        }
        let since = drag.scrolled_at.replace(now);
        let seconds = since.map_or(0.0, |then| {
            now.saturating_duration_since(then)
                .as_secs_f32()
                .min(SCROLL_STEP)
        });
        let x = drag.point;
        if !self.across.scroll_by(speed * seconds) {
            return false;
        }
        // Or the next frame would take the view back to the playhead.
        self.following = false;
        self.drag_end(size, [x, 0.0]);
        true
    }

    /// Sets how much there is to see back to the part.
    fn fit_content(&mut self) {
        self.set_length(self.length);
    }

    #[cfg(test)]
    pub fn number_point(&self, roll: Rect, tick: i64) -> [f32; 2] {
        let grid = self.grid(roll);
        [self.x(grid, tick), roll.y + NUMBERS / 2.0]
    }

    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    /// What Quantise did since the last call.
    pub fn take_quantised(&mut self) -> Option<String> {
        self.quantised.take()
    }

    /// What to tell the user since the last call.
    pub fn take_message(&mut self) -> Option<String> {
        self.message.take()
    }

    /// Notes to play briefly since the last call, as pitch and velocity.
    pub fn take_heard(&mut self) -> Vec<(u8, u8)> {
        std::mem::take(&mut self.heard)
    }

    fn hear(&mut self, note: Note) {
        self.heard.push((note.pitch, note.velocity));
    }

    fn note_at(&self, pitch: u8, tick: i64) -> Option<(NoteId, Note)> {
        let at = |(_, note): &&(NoteId, Note)| {
            note.pitch == pitch && (note.start..note.end()).contains(&tick)
        };
        self.reachable().find(at).copied()
    }

    /// The note at the keyboard's place. If several touch its step, the one that starts first.
    /// A hit belongs only to the step that it starts in, however late it was played.
    fn note_here(&self) -> Option<(NoteId, Note)> {
        let end = self.tick + self.grid.ticks();
        let here = self.reachable().filter(|(_, note)| {
            let reaches = note.end() > self.tick;
            let starts = note.start >= self.tick;
            let belongs = if self.is_drums() { starts } else { reaches };
            note.pitch == self.pitch && note.start < end && belongs
        });
        here.min_by_key(|(_, note)| note.start).copied()
    }

    /// The room between the notes before and after a tick, not counting one that covers it.
    fn room(&self, pitch: u8, tick: i64) -> Range<i64> {
        let mut room = 0..self.length;
        for (_, note) in self.notes.iter().filter(|(_, note)| note.pitch == pitch) {
            if note.start > tick {
                room.end = room.end.min(note.start);
            } else if note.end() <= tick {
                room.start = room.start.max(note.end());
            }
        }
        room
    }

    /// The note that would be added at an empty place, with its id. Add it with
    /// [`note_edits::place`], because a hit can start before the last one ends.
    fn new_note(&self, pitch: u8, tick: i64) -> Option<(NoteId, Note)> {
        if self.spare == 0 {
            return None;
        }
        let room = self.room(pitch, tick);
        let line = if self.snap {
            self.grid.before(tick)
        } else {
            tick
        };
        let (length, velocity) = self.last;
        let (start, length) = if self.is_drums() {
            let in_step = |(_, note): &(NoteId, Note)| {
                note.pitch == pitch && (line..=tick).contains(&note.start)
            };
            if self.notes.iter().any(in_step) {
                return None;
            }
            // One that was played late in the step before can cover the line. It is shortened.
            (line, self.grid.ticks().min(HIT))
        } else {
            // A shorter note can cover the line.
            (line.max(room.start), length)
        };
        let note = Note {
            pitch,
            start,
            length: length.min(room.end - start),
            velocity,
        };
        Some((self.new_id, note))
    }

    /// What a press at a point would hold: a note, an edge or a new note.
    fn target(&self, size: Size, point: [f32; 2], free: bool) -> Option<Target> {
        if !self.grid(size.area()).contains(point) {
            return None;
        }
        let (row, at) = self.place(size, point);
        let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
        // The view can be larger than what there is to see.
        if !(0.0..self.length as f64).contains(&at) {
            return None;
        }
        // How far across the edges of a note can be held inside it, in ticks.
        let scale = self.across.scale();
        let edge = |note: Note| (EDGE / scale).min(note.length as f64 / 3.0);
        let tick = at as i64;
        if let Some((id, note)) = self.note_at(pitch, tick) {
            let kind = if self.is_drums() {
                DragKind::Move
            } else if note.end() as f64 - at <= edge(note) {
                DragKind::End
            } else if at - note.start as f64 <= edge(note) {
                DragKind::Start
            } else {
                DragKind::Move
            };
            return Some(Target { id, note, kind });
        }
        // Beside a note, its edge can still be held, but a hit has none.
        let notes = self.reachable().filter(|_| !self.is_drums());
        let on_pitch = notes.filter(|(_, note)| note.pitch == pitch);
        let beside = on_pitch.filter_map(|(id, note)| {
            let (away, kind) = if note.start > tick {
                (note.start as f64 - at, DragKind::Start)
            } else {
                (at - note.end() as f64, DragKind::End)
            };
            let (id, note) = (*id, *note);
            (away < LEAST_EDGE / scale - edge(note)).then_some((away, Target { id, note, kind }))
        });
        if let Some((_, target)) = beside.min_by(|(a, _), (b, _)| a.total_cmp(b)) {
            return Some(target);
        }
        if self.is_by_side(size.area(), point) {
            return None;
        }
        let kept = if free { pitch } else { self.kept(pitch) };
        if kept != pitch && self.note_at(kept, tick).is_some() {
            return None;
        }
        let (id, note) = self.new_note(kept, tick)?;
        let kind = DragKind::Draw;
        Some(Target { id, note, kind })
    }

    /// The row to name because the pointer is there. While a note is dragged, that is the row
    /// it would land on. Drums always have their names.
    fn pointed_row(&self, size: Size) -> Option<usize> {
        if self.is_drums() {
            return None;
        }
        if let Some(drag) = &self.drag {
            return self.rows.row(drag.now.pitch);
        }
        let inside = self.grid(size.area()).contains(self.pointer);
        let (row, _) = self.place(size, self.pointer);
        let row = usize::try_from(row).ok().filter(|_| inside);
        row.filter(|row| *row < self.rows.len())
    }

    /// The note that a click here would add.
    fn outline(&self, size: Size) -> Option<Note> {
        if self.shows_steps() {
            let (pitch, step) = self.step_at(size, self.pointer)?;
            let is_empty = self.hits_in(pitch, step).next().is_none();
            let shows = is_empty && !self.pressed && self.spare > 0;
            return shows.then(|| self.new_hit(pitch, step));
        }
        let shows = self.draws && !self.pressed;
        let target = self.target(size, self.pointer, false).filter(|_| shows);
        let new = target.filter(|target| target.kind == DragKind::Draw);
        new.map(|target| target.note)
    }

    fn press(&mut self, size: Size, point: [f32; 2], clicks: u32, held: Modifiers) {
        let grid = self.grid(size.area());
        if self.lane_area(size.area()).contains(point) {
            match self.lane().control() {
                Some(kind) => self.press_lane(kind, size, point, held.command),
                None => self.press_loudness(size, point),
            }
            return;
        }
        let by_side = !held.shift && self.is_on_side(size, point);
        if by_side || self.is_on_end(size.area(), point) {
            self.end_drag = Some(EndDrag {
                now: self.length,
                from: point[0],
                point: point[0],
                width: grid.w,
                scale: self.across.scale(),
                free: held.command,
                moved: false,
                scrolled_at: None,
            });
            return;
        }
        if !grid.contains(point) {
            self.press_bar(size.area(), point);
            return;
        }
        self.anchor = None;
        self.key_place = false;
        if self.shows_steps() {
            return self.press_step(size, point, held);
        }
        let target = self.target(size, point, held.command);
        let old = target.filter(|target| target.kind != DragKind::Draw);
        // Beside a note its edge can be held, but that is not a click on it.
        let tick = self.place(size, point).1;
        let on = old.filter(|Target { note, .. }| {
            !held.shift && (note.start as f64..note.end() as f64).contains(&tick)
        });
        let on = on.map(|target| target.id);
        // Two quick clicks can be on different things, which is not a double click.
        let is_double = clicks == 2 && self.pressed_note == on;
        self.pressed_note = on;
        let adds = self.draws || is_double;
        match old {
            Some(target) if held.shift => {
                self.pasted_to_end = false;
                return self.toggle(target.id, target.note);
            }
            None if held.shift || !adds => {
                return self.press_box(size, point, held.shift);
            }
            _ => {}
        }
        self.pasted_to_end = false;
        let Some(Target { id, note, mut kind }) = target else {
            return;
        };
        let (row, tick) = self.place(size, point);
        let removes = !self.draws && is_double && on.is_some();
        let before = self.before();
        let mut commands = Vec::new();
        let mut group = Vec::new();
        if kind == DragKind::Draw {
            self.hear(note);
            commands = self.place_notes(&[(id, note)]);
            self.chosen.clear();
        } else {
            if !self.chosen.contains(&id) {
                self.chosen = BTreeSet::from([id]);
            }
            group = self.group();
            if held.word {
                // A short note is mostly edges, and copies are moved, not stretched.
                kind = DragKind::Move;
            }
        }
        let placed = if group.is_empty() {
            vec![(id, note)]
        } else {
            group.clone()
        };
        self.drag = Some(Drag {
            id,
            note,
            now: note,
            group,
            beneath: beneath(&commands, &placed),
            placed,
            commands,
            kind,
            row,
            tick,
            point,
            outside: false,
            moved: false,
            changed: false,
            removes,
            free: held.command,
            copy: held.word,
            before,
        });
        self.follow_drag();
    }

    /// Begins a box to choose notes. `keeps` is whether those that are chosen stay so.
    fn press_box(&mut self, size: Size, point: [f32; 2], keeps: bool) {
        let grid = self.grid(size.area());
        let from = (self.down.at(point[1] - grid.y), self.place(size, point).1);
        let before = self.before();
        if !keeps {
            self.chosen.clear();
        }
        self.choice_box = Some(ChoiceBox {
            from,
            to: from,
            point,
            drawn: keeps,
            kept: self.chosen.clone(),
            before,
        });
    }

    /// The hits that start in a step, which is counted from the start of the loop.
    fn hits_in(&self, pitch: u8, step: i64) -> impl Iterator<Item = (NoteId, Note)> + '_ {
        let ticks = self.grid.ticks();
        let time = step * ticks..(step + 1) * ticks;
        let hits = self.reachable();
        let hits = hits.filter(move |(_, note)| note.pitch == pitch && time.contains(&note.start));
        hits.copied()
    }

    /// The hit to add to an empty step.
    fn new_hit(&self, pitch: u8, step: i64) -> Note {
        let start = step * self.grid.ticks();
        Note {
            pitch,
            start,
            length: self.grid.ticks().min(HIT).min(self.length - start),
            velocity: self.last.1,
        }
    }

    /// The pitch and the step at a point in the grid, if there is one.
    fn step_at(&self, size: Size, point: [f32; 2]) -> Option<(u8, i64)> {
        let (row, at) = self.place(size, point);
        let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
        let inside =
            self.grid(size.area()).contains(point) && (0.0..self.length as f64).contains(&at);
        inside.then(|| (pitch, at as i64 / self.grid.ticks()))
    }

    fn press_step(&mut self, size: Size, point: [f32; 2], held: Modifiers) {
        self.pressed_note = None;
        let place = self.step_at(size, point);
        let hits: Vec<_> = place.map_or(Vec::new(), |(pitch, step)| {
            self.hits_in(pitch, step).collect()
        });
        if held.shift && hits.is_empty() {
            return self.press_box(size, point, true);
        }
        self.pasted_to_end = false;
        let Some((pitch, step)) = place else { return };
        if held.shift {
            let are_chosen = hits.iter().all(|(id, _)| self.chosen.contains(id));
            for (id, note) in hits {
                if self.chosen.contains(&id) == are_chosen {
                    self.toggle(id, note);
                }
            }
            return;
        }
        if hits.is_empty() {
            if self.spare == 0 {
                self.message = Some(FULL.into());
                return;
            }
            self.hear(self.new_hit(pitch, step));
        }
        self.step_drag = Some(StepDrag {
            drag: steps::Drag::new(step, !hits.is_empty(), point),
            pitch,
            added: Vec::new(),
            beneath: BTreeMap::new(),
            velocities: BTreeMap::new(),
            commands: Vec::new(),
            before: self.before(),
        });
        self.show_step_drag();
    }

    /// Follows the pointer along the row where the drag began, whatever row it is on now.
    fn drag_steps(&mut self, size: Size, point: [f32; 2]) {
        let grid = self.grid(size.area());
        let at = self.across.at(point[0] - grid.x) as i64;
        let ticks = self.grid.ticks();
        let step = at.clamp(0, self.length - 1) / ticks;
        let Some(held) = &mut self.step_drag else {
            return;
        };
        held.drag.move_to(step, point);
        if !matches!(held.drag.change(), Change::Louder(_))
            && !(grid.x..grid.x + grid.w).contains(&point[0])
        {
            let end = ((step + 1) * ticks).min(self.length);
            let moved = self.across.show((step * ticks) as f64..end as f64);
            self.moved(moved, false);
        }
        self.show_step_drag();
    }

    /// Works out what a drag across steps would do now.
    fn show_step_drag(&mut self) {
        let Some(mut held) = self.step_drag.take() else {
            return;
        };
        let pitch = held.pitch;
        (self.pitch, self.tick) = (pitch, held.drag.step() * self.grid.ticks());
        held.added.clear();
        held.velocities.clear();
        held.commands.clear();
        match held.drag.change() {
            Change::Nothing => {}
            Change::Add(steps) => {
                let empty = steps
                    .iter()
                    .filter(|step| self.hits_in(pitch, **step).next().is_none());
                let hits = empty.map(|step| self.new_hit(pitch, *step));
                let ids = (self.new_id.number()..).map(NoteId::new);
                held.added = ids.zip(hits).collect();
                if held.added.len() > self.spare {
                    held.added.truncate(self.spare);
                    self.message = Some(FULL.into());
                }
                self.chosen.clear();
                held.commands = self.place_notes(&held.added);
            }
            Change::Clear(steps) => {
                let hits = steps.iter().flat_map(|step| self.hits_in(pitch, *step));
                held.commands = hits.map(|(id, _)| Command::RemoveNote(id)).collect();
            }
            Change::Louder(by) => {
                let mut hits: Vec<_> = self.hits_in(pitch, held.drag.step()).collect();
                let loudest = hits.iter().map(|(_, note)| note.velocity).max();
                if hits.iter().any(|(id, _)| self.chosen.contains(id)) {
                    hits.extend(self.group());
                } else {
                    self.chosen.clear();
                }
                let new = hits
                    .into_iter()
                    .map(|(id, note)| (id, velocity::louder(note.velocity, by)));
                held.velocities = new.collect();
                if let Some(loudest) = loudest {
                    self.message = Some(loudness_text(velocity::louder(loudest, by)));
                }
            }
        }
        held.beneath = beneath(&held.commands, &held.added);
        self.step_drag = Some(held);
    }

    /// Asks for what a drag across steps has shown.
    fn finish_steps(&mut self) {
        let Some(held) = &mut self.step_drag else {
            return;
        };
        held.drag.release();
        self.show_step_drag();
        let Some(held) = self.step_drag.take() else {
            return;
        };
        self.commands.extend(held.commands);
        if held.velocities.is_empty() {
            self.chosen.clear();
            return;
        }
        for (id, note) in &self.notes {
            let new = held.velocities.get(id);
            if let Some(velocity) = new.filter(|velocity| **velocity != note.velocity) {
                let note = Note {
                    velocity: *velocity,
                    ..*note
                };
                self.commands.push(Command::ChangeNote(*id, note));
            }
        }
        let hits = self.hits_in(held.pitch, held.drag.step());
        let loudest = hits.max_by_key(|(_, note)| note.velocity);
        if let Some((id, note)) = loudest {
            let velocity = held.velocities.get(&id).copied();
            let velocity = velocity.unwrap_or(note.velocity);
            self.last.1 = velocity;
            self.hear(Note { velocity, ..note });
        }
    }

    /// Draws a box for each step, and what is in it.
    fn paint_steps(&self, grid: Rect, outline: Option<Note>, theme: Theme, scene: &mut Scene) {
        let ticks = self.grid.ticks();
        let seen = self.across.visible();
        let first = self.grid.before(seen.start as i64);
        let end = seen.end.min(self.length as f64).ceil() as i64;
        let hits = self
            .shown()
            .filter(|(_, note, look)| *look != Look::Removed && (first..end).contains(&note.start));
        // A step shows as strongly as the strongest of its hits.
        let mut strengths = BTreeMap::new();
        let hits = hits.map(|(id, note, look)| {
            let step = (note.pitch, self.grid.before(note.start));
            let strength = strengths.entry(step).or_insert(0.0_f32);
            *strength = strength.max(self.strength(id));
            (note, look == Look::Chosen)
        });
        let lit = steps::lit(hits, self.grid);
        let step = |row: usize, start: i64| {
            let x = self.x(grid, start);
            let end = self.x(grid, (start + ticks).min(self.length));
            Rect::new(x, self.y(grid, row), end - x, self.down.scale() as f32)
        };
        let width = (ticks as f64 * self.across.scale()) as f32;
        if width >= steps::LEAST_WIDTH {
            for start in (first..end).step_by(ticks as usize) {
                let is_between = steps::is_between(start, self.grid);
                for row in self.rows_seen() {
                    let pitch = self.rows.pitch(row);
                    if !pitch.is_some_and(|pitch| lit.contains_key(&(pitch, start))) {
                        steps::paint_empty(step(row, start), is_between, theme, scene);
                    }
                }
            }
        }
        for ((pitch, start), lit) in &lit {
            let Some(row) = self.rows.row(*pitch) else {
                continue;
            };
            let off: Vec<_> = lit.off.iter().map(|tick| self.x(grid, *tick)).collect();
            let strength = strengths.get(&(*pitch, *start)).copied();
            let strength = strength.unwrap_or(1.0);
            let place = step(row, *start);
            steps::paint_lit(place, lit, &off, self.color, strength, theme, scene);
        }
        let pointed = outline.and_then(|note| Some((self.rows.row(note.pitch)?, note.start)));
        if let Some((row, start)) = pointed {
            steps::paint_pointed(step(row, start), self.color, theme, scene);
        }
    }

    /// How loud each note in sight is, in the order to draw them.
    fn loudness_bars(&self, area: Rect) -> Vec<velocity::Bar> {
        let shown = self.shown().filter(|(.., look)| *look != Look::Removed);
        // As in `reachable`.
        let shown = shown
            .filter(|(_, note, _)| note.start < self.length && self.rows.row(note.pitch).is_some());
        let bars = shown.map(|(id, note, look)| velocity::Bar {
            id,
            velocity: note.velocity,
            chosen: look == Look::Chosen,
            // Where the note itself is drawn.
            x: self.x(area, note.start) + NOTE_GAP,
        });
        let in_sight = |bar: &velocity::Bar| {
            let bar = bar.rect(area);
            bar.x + bar.w > area.x && bar.x < area.x + area.w
        };
        let mut bars: Vec<_> = bars.filter(in_sight).collect();
        velocity::sort(&mut bars);
        bars
    }

    /// Holds a bar, or begins to set each one that the pointer passes.
    fn press_loudness(&mut self, size: Size, point: [f32; 2]) {
        let area = self.lane_area(size.area());
        let before = self.before();
        let held = velocity::held(area, &self.loudness_bars(area), point);
        let held = held.and_then(|bar| self.notes.iter().find(|(id, _)| *id == bar.id));
        let drag = if let Some((id, note)) = held.copied() {
            self.anchor = None;
            self.pasted_to_end = false;
            (self.pitch, self.tick) = (note.pitch, self.grid.before(note.start));
            if !self.chosen.contains(&id) {
                self.chosen = BTreeSet::from([id]);
            }
            let group = self.group().into_iter();
            let group = group.map(|(id, note)| (id, note.velocity)).collect();
            velocity::Drag::hold(id, group, point[1])
        } else {
            velocity::Drag::sweep(point)
        };
        self.loudness = Some((drag, before));
        self.drag_loudness(size, point);
    }

    fn drag_loudness(&mut self, size: Size, point: [f32; 2]) {
        let area = self.lane_area(size.area());
        let bars = self.loudness_bars(area);
        let Some((drag, _)) = &mut self.loudness else {
            return;
        };
        drag.move_to(area, &bars, point);
        let shown = drag.last().and_then(|id| drag.velocity(id));
        if let Some(velocity) = shown {
            self.message = Some(loudness_text(velocity));
        }
    }

    /// Asks for the loudness that the drag has shown, and plays the last note once.
    fn finish_loudness(&mut self) {
        let Some((drag, _)) = self.loudness.take() else {
            return;
        };
        let last = self.notes.iter().find(|(id, _)| Some(*id) == drag.last());
        let last = last.copied();
        for (id, note) in &self.notes {
            let new = drag.velocity(*id);
            if let Some(velocity) = new.filter(|velocity| *velocity != note.velocity) {
                let note = Note { velocity, ..*note };
                self.commands.push(Command::ChangeNote(*id, note));
            }
        }
        let Some((id, note)) = last else { return };
        if let Some(velocity) = drag.velocity(id) {
            self.last.1 = velocity;
            self.hear(Note { velocity, ..note });
        } else {
            // A click means only this one, as it does in the grid.
            self.choose(id, note);
        }
    }

    /// Where the pedal is down, in what repeats.
    fn presses(&self) -> Vec<Range<i64>> {
        move_lane::away(self.points(MoveKind::Pedal), self.length)
    }

    /// The press of the pedal that would be held here, and by which part.
    fn held_press(&self, at: f64) -> Option<(Range<i64>, move_lane::Part)> {
        let scale = self.across.scale();
        move_lane::held(&self.presses(), at, EDGE / scale, LEAST_EDGE / 2.0 / scale)
    }

    fn press_lane(&mut self, kind: MoveKind, size: Size, point: [f32; 2], free: bool) {
        let area = self.lane_area(size.area());
        let at = self.across.at(point[0] - area.x);
        if at >= self.length as f64 {
            return;
        }
        let drag = if kind == MoveKind::Pedal {
            let held = self.held_press(at);
            let press = move_lane::Press::new(self.presses(), held, at, self.length);
            move_lane::Drag::Press(press)
        } else {
            let value = move_lane::value(area, kind, point[1]);
            let line = move_lane::Line::new(at, value, self.move_step, self.length);
            move_lane::Drag::Line(line)
        };
        self.lane_drag = Some(LaneDrag {
            drag,
            from: point,
            point,
            moved: false,
            free,
        });
    }

    fn drag_lane(&mut self, size: Size, point: [f32; 2]) {
        let area = self.lane_area(size.area());
        let Some(kind) = self.lane().control() else {
            return;
        };
        // Only what can be seen changes.
        let x = point[0].clamp(area.x, area.x + area.w);
        let at = self.across.at(x - area.x);
        let unit = self.grid.ticks();
        let snap = self.snap;
        let Some(held) = &mut self.lane_drag else {
            return;
        };
        held.point = point;
        let [across, down] = [0, 1].map(|i| f64::from(point[i] - held.from[i]));
        let down = if kind == MoveKind::Pedal { 0.0 } else { down };
        held.moved |= across.hypot(down) >= SLACK;
        if !held.moved {
            return;
        }
        match &mut held.drag {
            move_lane::Drag::Press(press) => {
                press.move_to(at, if held.free || !snap { 1 } else { unit });
            }
            move_lane::Drag::Line(line) => {
                line.move_to(at, move_lane::value(area, kind, point[1]));
                let text = move_lane::text(kind, line.value(), self.bend_range);
                self.message = Some(text);
            }
        }
    }

    /// Asks for what the drag in the lane has shown.
    fn finish_lane(&mut self) {
        let drag = self.lane_drag.take().filter(|held| held.moved);
        let change = drag.and_then(|held| held.drag.change());
        if let (Some(kind), Some(change)) = (self.lane().control(), change) {
            self.change_moves(kind, change);
        }
    }

    /// Puts the pedal or a wheel at rest where it is away from it. Returns whether it was.
    fn clear_lane(&mut self, kind: MoveKind, size: Size, point: [f32; 2]) -> bool {
        let area = self.lane_area(size.area());
        let at = self.across.at(point[0] - area.x).floor() as i64;
        let change = move_lane::remove(self.points(kind), self.length, at);
        let found = change.is_some();
        if let Some(change) = change {
            self.change_moves(kind, change);
        }
        found
    }

    /// How loud a note would be, if a drag is changing that.
    fn new_velocity(&self, id: NoteId) -> Option<u8> {
        let step = self.step_drag.as_ref();
        if let Some(velocity) = step.and_then(|step| step.velocities.get(&id)) {
            return Some(*velocity);
        }
        self.loudness.as_ref()?.0.velocity(id)
    }

    /// Adds a note to the chosen ones, or takes it out.
    fn toggle(&mut self, id: NoteId, note: Note) {
        if !self.chosen.remove(&id) {
            self.chosen.insert(id);
            self.remember(note);
        }
        (self.pitch, self.tick) = (note.pitch, self.grid.before(note.start));
    }

    /// Chooses what is in the box, with the pointer here.
    fn drag_box(&mut self, size: Size, point: [f32; 2]) {
        let grid = self.grid(size.area());
        let row = self.down.at(point[1] - grid.y);
        let row = row.clamp(0.0, self.rows.len() as f64);
        let tick = self.place(size, point).1.clamp(0.0, self.length as f64);
        let Some(choice) = &mut self.choice_box else {
            return;
        };
        let [across, down] = [0, 1].map(|i| f64::from(point[i] - choice.point[i]));
        choice.drawn |= across.hypot(down) >= SLACK;
        if !choice.drawn {
            return;
        }
        choice.to = (row, tick);
        let rows = choice.rows();
        let time = choice.time();
        let mut chosen = choice.kept.clone();
        chosen.extend(self.touched(rows, time));
        self.chosen = chosen;
        if !grid.contains(point) {
            // The box carries on past what is in sight.
            let across = self.across.show(tick..tick);
            let down = self.down.show(row..row);
            self.moved(across, down);
        }
    }

    /// The notes that are even partly in these rows and this time. A hit in a step fills it.
    fn touched(&self, rows: RangeInclusive<usize>, time: Range<f64>) -> Vec<NoteId> {
        let fills = |note: &Note| {
            let start = self.grid.before(note.start);
            if self.shows_steps() {
                start..start + self.grid.ticks()
            } else {
                note.start..note.end()
            }
        };
        let notes = self.reachable().filter(|(_, note)| {
            let row = self.rows.row(note.pitch);
            row.is_some_and(|row| rows.contains(&row))
                && (fills(note).start as f64) < time.end
                && fills(note).end as f64 > time.start
        });
        notes.map(|(id, _)| *id).collect()
    }

    /// Presses a scroll bar, or beside one, if there is one here.
    fn press_bar(&mut self, roll: Rect, [x, y]: [f32; 2]) {
        let (grid, below) = (self.grid(roll), self.lane_area(roll).h);
        let (x, y) = (x - grid.x, y - grid.y);
        // Beside the bar, move by one view.
        let page = |axis: &mut Axis, at: f32, view: f32| match axis.bar() {
            Some((start, _)) if at < start => Err(axis.scroll_by(-view)),
            Some((start, length)) if at >= start + length => Err(axis.scroll_by(view)),
            Some((start, _)) => Ok(at - start),
            None => Err(false),
        };
        if y >= grid.h + below && (0.0..grid.w).contains(&x) {
            match page(&mut self.across, x, grid.w) {
                Ok(held) => self.held_bar = Some(HeldBar::Across(held)),
                Err(moved) => drop(self.moved(moved, false)),
            }
        } else if x >= grid.w && (0.0..grid.h).contains(&y) {
            match page(&mut self.down, y, grid.h) {
                Ok(held) => self.held_bar = Some(HeldBar::Down(held)),
                Err(moved) => drop(self.moved(false, moved)),
            }
        }
    }

    fn drag_bar(&mut self, bar: HeldBar, size: Size, [x, y]: [f32; 2]) {
        let grid = self.grid(size.area());
        let (across, down) = match bar {
            HeldBar::Across(held) => (self.across.drag_bar(x - grid.x - held), false),
            HeldBar::Down(held) => (false, self.down.drag_bar(y - grid.y - held)),
        };
        self.moved(across, down);
    }

    /// Works out what the drag does with the pointer here.
    fn drag_to(&mut self, size: Size, point: [f32; 2]) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        let (row, at) = self.place(size, point);
        drag.point = point;
        drag.outside = !self.grid(size.area()).contains(point);
        let by = at - drag.tick;
        let far = (by * self.across.scale()).abs() >= SLACK;
        drag.moved |= far;
        let (note, kind) = (drag.note, drag.kind);
        let free = drag.free || !self.snap;
        // Near where it was held, a note keeps its times. Only without the grid can it come
        // back by less than that.
        let changes_time = far || drag.moved && (free || kind == DragKind::Draw);
        let by = if changes_time { by.round() as i64 } else { 0 };
        let placed = match kind {
            DragKind::Draw => {
                let mut now = note;
                if changes_time && !self.is_drums() {
                    let at = (at as i64).clamp(note.start, self.length - 1);
                    // The step under the pointer belongs to it.
                    let step = self.grid.before(at) + self.grid.ticks();
                    now = self.end_at(note, if free { at } else { step }, free);
                }
                vec![(drag.id, now)]
            }
            DragKind::Move => {
                let rows = (row - drag.row) as isize;
                let ticks = if changes_time {
                    self.ticks_to_move(&drag.group, note, by, free)
                } else {
                    0
                };
                let mut placed = self.shift(&drag.group, note.pitch, rows, ticks);
                if rows != 0 && !drag.free {
                    for (_, note) in &mut placed {
                        note.pitch = self.kept(note.pitch);
                    }
                    if let Some(key) = self.keeping()
                        && !keep_apart(&mut placed, &drag.group, key, rows < 0)
                    {
                        // There is no room, so it stays where it was.
                        placed.clone_from(&drag.group);
                    }
                }
                placed
            }
            DragKind::Start if changes_time => {
                self.stretch(&drag.group, (drag.id, note), Edge::Start, by, free)
            }
            DragKind::End if changes_time => {
                self.stretch(&drag.group, (drag.id, note), Edge::End, by, free)
            }
            DragKind::Start | DragKind::End => drag.group.clone(),
        };
        let held = placed.iter().find(|(id, _)| *id == drag.id);
        let now = held.map_or(note, |(_, note)| *note);
        if now.pitch != drag.now.pitch {
            self.hear(now);
        }
        drag.now = now;
        // A copy that has not moved would only take the place of the note itself.
        let copies = drag.copy && kind == DragKind::Move && now != note;
        let placed = if copies {
            let ids = (self.new_id.number()..).map(NoteId::new);
            ids.zip(placed.into_iter().map(|(_, note)| note)).collect()
        } else {
            placed
        };
        if placed != drag.placed {
            drag.commands = self.place_notes(&placed);
            drag.beneath = beneath(&drag.commands, &placed);
            if copies {
                let ids = drag.group.iter().map(|(id, _)| id).zip(&placed);
                let moves = ids.filter_map(|(old, (new, _))| Some((*new, self.moves.get(old)?)));
                let moves: BTreeMap<_, _> = moves.collect();
                note_edits::add_moves(&mut drag.commands, |id, _| {
                    moves.get(&id).map(|moves| NoteMoves::clone(moves))
                });
            }
            drag.placed = placed;
            drag.changed = true;
        }
        drag.changed |= drag.moved;
        self.drag = Some(drag);
        self.follow_drag();
    }

    /// Moves a group this many rows down and this much later, as far as they can all go.
    /// `held` is the pitch of the one that is moved.
    fn shift(
        &self,
        group: &[(NoteId, Note)],
        held: u8,
        rows: isize,
        ticks: i64,
    ) -> Vec<(NoteId, Note)> {
        if !self.is_drums() {
            let semitones = self.semitones(held, rows);
            return note_edits::shift(group, semitones, ticks, self.length);
        }
        // Drums are not evenly spaced, so they move by rows.
        let places = || {
            group
                .iter()
                .filter_map(|(_, note)| self.rows.row(note.pitch))
        };
        let up = places().min().unwrap_or(0) as isize;
        let down = (self.rows.len() - 1 - places().max().unwrap_or(0)) as isize;
        let rows = rows.clamp(-up, down);
        let mut placed = note_edits::shift(group, 0, ticks, self.length);
        for (_, note) in &mut placed {
            let row = self.rows.row(note.pitch);
            let row = row.and_then(|row| row.checked_add_signed(rows));
            let pitch = row.and_then(|row| self.rows.pitch(row));
            note.pitch = pitch.unwrap_or(note.pitch);
        }
        placed
    }

    /// How many semitones up a pitch is from this many rows further down.
    fn semitones(&self, pitch: u8, rows: isize) -> i16 {
        let new = self.rows.pitch(self.row_from(pitch, rows));
        i16::from(new.unwrap_or(pitch)) - i16::from(pitch)
    }

    /// How far to move a group so that `held`, which is one of them, lands on the line
    /// nearest to where it is asked to go, or goes exactly there if `free`.
    fn ticks_to_move(&self, group: &[(NoteId, Note)], held: Note, by: i64, free: bool) -> i64 {
        let limits = note_edits::time_to_move(group, self.length);
        let (first, last) = (held.start + limits.start(), held.start + limits.end());
        let start = held.start.saturating_add(by).clamp(first, last);
        if free {
            return start - held.start;
        }
        let first_line = self.grid.before(first + self.grid.ticks() - 1);
        let last_line = self.grid.before(last);
        if first_line > last_line {
            // There is no line that it can reach.
            return 0;
        }
        self.grid.nearest(start).clamp(first_line, last_line) - held.start
    }

    /// Moves one edge of every note in a group by the same amount. `held` is one of them,
    /// and its edge lands on a line unless `free`.
    fn stretch(
        &self,
        group: &[(NoteId, Note)],
        held: (NoteId, Note),
        edge: Edge,
        by: i64,
        free: bool,
    ) -> Vec<(NoteId, Note)> {
        let (id, note) = held;
        let old = match edge {
            Edge::Start => note.start,
            Edge::End => note.end(),
        };
        let asked = old.saturating_add(by);
        // This can be past the end of the loop, which stops each note separately.
        let line = if free {
            asked
        } else {
            let far = self.length;
            self.grid.nearest(asked.clamp(-far, 2 * far))
        };
        let shortest = self.shortest(free);
        let (all, length) = (&self.notes, self.length);
        let mut placed = note_edits::stretch(all, group, edge, line - old, shortest, length);
        // This one also stops on a line.
        let now = match edge {
            Edge::Start => self.start_at(note, asked, free),
            Edge::End => self.end_at(note, asked, free),
        };
        if let Some((_, placed)) = placed.iter_mut().find(|(other, _)| *other == id) {
            *placed = now;
        }
        placed
    }

    /// The least that stretching leaves of a note. One that is shorter already stays so.
    fn shortest(&self, free: bool) -> i64 {
        if free { SHORTEST } else { self.grid.ticks() }
    }

    /// The note with another start, but the same end. It stops at the note before.
    fn start_at(&self, note: Note, start: i64, free: bool) -> Note {
        let last = note.end() - self.shortest(free);
        let start = if free {
            start.min(last.max(note.start))
        } else {
            let start = start.clamp(0, self.length);
            let last = self.grid.before(last).max(note.start);
            self.grid.nearest(start).min(last)
        };
        let start = start.max(self.room(note.pitch, note.start).start);
        Note {
            start,
            length: note.end() - start,
            ..note
        }
    }

    /// The note with another end. It stops at the note after.
    fn end_at(&self, note: Note, end: i64, free: bool) -> Note {
        let first = note.start + self.shortest(free);
        let end = if free {
            end.max(first.min(note.end()))
        } else {
            let end = end.clamp(0, self.length);
            // The first line that leaves enough.
            let first = self.grid.before(first - 1) + self.grid.ticks();
            self.grid.nearest(end).max(first.min(note.end()))
        };
        let end = end.min(self.room(note.pitch, note.start).end);
        Note {
            length: end - note.start,
            ..note
        }
    }

    /// Moves the chosen notes by a step of the grid, or their ends if `stretch`. With `fine`,
    /// by 1/128 instead, except in steps.
    fn nudge_time(&mut self, direction: i64, stretch: bool, fine: bool) {
        if stretch && self.is_drums() {
            return;
        }
        let group = self.group();
        // The others keep their distance from this one.
        let Some((id, note)) = earliest(&group) else {
            return;
        };
        let fine = fine && !self.shows_steps();
        let free = fine || !self.snap && !self.shows_steps();
        let by = direction * if fine { SHORTEST } else { self.grid.ticks() };
        let placed = if stretch {
            self.stretch(&group, (id, note), Edge::End, by, free)
        } else {
            let ticks = self.ticks_to_move(&group, note, by, free);
            // Staying within the limits must not take them the other way.
            if ticks * direction <= 0 {
                return;
            }
            note_edits::shift(&group, 0, ticks, self.length)
        };
        self.put(&placed, id, stretch);
    }

    /// Changes the chosen notes as an arrow or page key asks. Shift means their length,
    /// or an octave.
    fn edit_chosen(&mut self, key: Key, shift: bool, fine: bool) {
        self.anchor = None;
        self.key_place = true;
        match key {
            Key::Left => self.nudge_time(-1, shift, fine),
            Key::Right => self.nudge_time(1, shift, fine),
            // An octave means nothing on drums.
            Key::PageUp | Key::PageDown if self.is_drums() => {}
            Key::Up | Key::Down if shift && self.is_drums() => {}
            Key::Up if shift => self.nudge_octave(true),
            Key::Down if shift => self.nudge_octave(false),
            Key::PageUp => self.nudge_octave(true),
            Key::PageDown => self.nudge_octave(false),
            _ => self.nudge_pitch(rows_moved(key)),
        }
    }

    /// Command with Left or Right, when no shortcut of one's own has those keys. Returns
    /// whether it means anything here.
    pub fn command_arrow(&mut self, key: Key, shift: bool) -> bool {
        let is_sideways = matches!(key, Key::Left | Key::Right);
        if !is_sideways || self.chosen.is_empty() || self.is_dragging() {
            return false;
        }
        self.edit_chosen(key, shift, true);
        true
    }

    /// Chooses the nearest note that starts earlier or later, or the next higher or lower
    /// one that sounds at the same time. It looks from the chosen notes, or from the
    /// keyboard's place.
    fn choose_near(&mut self, key: Key) {
        let steps = self.shows_steps();
        let span = |note: &Note| {
            if steps {
                let start = self.grid.before(note.start);
                start..start + self.grid.ticks()
            } else {
                note.start..note.end()
            }
        };
        let row_of = |note: &Note| self.rows.row(note.pitch).unwrap_or(0);
        let group = self.group();
        let from = match key {
            Key::Left => earliest(&group),
            Key::Right => {
                let last = group
                    .iter()
                    .max_by_key(|(_, note)| (note.start, note.pitch));
                last.copied()
            }
            // The highest row is the least.
            Key::Up => group.iter().min_by_key(|(_, note)| row_of(note)).copied(),
            _ => group.iter().max_by_key(|(_, note)| row_of(note)).copied(),
        };
        let place = self.rows.row(self.pitch).unwrap_or(0);
        let (row, start, time) = match &from {
            Some((_, note)) => (row_of(note), note.start, span(note)),
            None => {
                let time = self.tick..self.tick + self.grid.ticks();
                // A note that starts here counts as later.
                (place, self.tick, time)
            }
        };
        let from_note = from.is_some();
        let notes = self.reachable();
        let found = match key {
            Key::Left => notes
                .filter(|(_, note)| note.start < start)
                .max_by_key(|(_, note)| (note.start, usize::MAX - row_of(note).abs_diff(row))),
            Key::Right => notes
                .filter(|(_, note)| note.start > start || !from_note && note.start == start)
                .min_by_key(|(_, note)| (note.start, row_of(note).abs_diff(row))),
            _ => notes
                .filter(|(_, note)| {
                    let other = span(note);
                    let above = row_of(note) < row;
                    let beyond = if key == Key::Up {
                        above
                    } else {
                        row_of(note) > row
                    };
                    beyond && other.start < time.end && other.end > time.start
                })
                .min_by_key(|(_, note)| (row_of(note).abs_diff(row), note.start.abs_diff(start))),
        };
        let Some((id, note)) = found.copied() else {
            return;
        };
        self.choose(id, note);
        (self.pitch, self.tick) = (note.pitch, self.grid.before(note.start));
        self.key_place = true;
        self.pasted_to_end = false;
        self.reveal_keyboard();
    }

    /// Moves the chosen notes by this many rows down, as far as they can all go.
    fn nudge_pitch(&mut self, rows: isize) {
        let group = self.group();
        let Some((id, note)) = earliest(&group) else {
            return;
        };
        let placed = match self.keeping() {
            // One step of the key, for every note or for none.
            Some(key) if rows.abs() == 1 => {
                let step = |(id, note): &(NoteId, Note)| {
                    let pitch = key.step(note.pitch, rows < 0)?;
                    Some((*id, Note { pitch, ..*note }))
                };
                let stepped: Option<Vec<_>> = group.iter().map(step).collect();
                let Some(mut placed) = stepped else {
                    return;
                };
                if !keep_apart(&mut placed, &group, key, rows < 0) {
                    return;
                }
                placed
            }
            _ => self.shift(&group, note.pitch, rows, 0),
        };
        let placed: Vec<(NoteId, Note)> = placed;
        self.put_and_hear(&placed, id, note.pitch);
    }

    /// Moves the chosen notes an octave, which need not be twelve rows.
    fn nudge_octave(&mut self, up: bool) {
        let group = self.group();
        let Some((id, note)) = earliest(&group) else {
            return;
        };
        let octave = if up { OCTAVE as i16 } else { -(OCTAVE as i16) };
        let placed = note_edits::shift(&group, octave, 0, self.length);
        self.put_and_hear(&placed, id, note.pitch);
    }

    /// Puts the chosen notes here, and the keyboard on one of them. Plays that one if it no
    /// longer has its old pitch.
    fn put_and_hear(&mut self, placed: &[(NoteId, Note)], id: NoteId, old: u8) {
        self.put(placed, id, false);
        let now = placed.iter().find(|(other, _)| *other == id);
        if let Some((_, now)) = now.filter(|(_, now)| now.pitch != old) {
            self.hear(*now);
        }
    }

    /// Puts the chosen notes here, and the keyboard on one of them, or on its end.
    fn put(&mut self, placed: &[(NoteId, Note)], id: NoteId, at_end: bool) {
        let commands = self.place_notes(placed);
        let now = placed.iter().find(|(other, _)| *other == id);
        let Some((_, now)) = now.filter(|_| !commands.is_empty()) else {
            return;
        };
        self.commands.extend(commands);
        self.remember(*now);
        let here = if at_end { now.end() - 1 } else { now.start };
        (self.pitch, self.tick) = (now.pitch, self.grid.before(here));
        self.pasted_to_end = false;
        self.reveal_keyboard();
    }

    /// The row this many further down than a pitch, or as far as there are.
    fn row_from(&self, pitch: u8, by: isize) -> usize {
        let row = self.rows.row(pitch).unwrap_or(0);
        row.saturating_add_signed(by).min(self.rows.len() - 1)
    }

    /// Moves the keyboard by this many rows, or as far as there are.
    fn move_by_rows(&mut self, by: isize) {
        let row = self.row_from(self.pitch, by);
        self.pitch = self.rows.pitch(row).unwrap_or(self.pitch);
    }

    /// Handles a key. Returns whether it means anything here.
    fn key(&mut self, key: Key, shift: bool) -> bool {
        let step = self.grid.ticks();
        let old = (self.pitch, self.tick);
        let is_end = matches!(key, Key::Home | Key::End);
        match key {
            Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::PageUp
            | Key::PageDown
            | Key::Home
            | Key::End => {}
            Key::Enter => {
                (self.anchor, self.pasted_to_end, self.key_place) = (None, false, true);
                let step = self.tick / self.grid.ticks();
                let hits = self.hits_in(self.pitch, step).map(|(id, _)| id);
                let hits: Vec<_> = hits.filter(|_| self.shows_steps()).collect();
                if !hits.is_empty() {
                    self.commands
                        .extend(hits.into_iter().map(Command::RemoveNote));
                } else if let Some((id, _)) = self.note_here() {
                    self.commands.push(Command::RemoveNote(id));
                } else if let Some((id, note)) = self.new_note(self.kept(self.pitch), self.tick) {
                    self.pitch = note.pitch;
                    let commands = self.place_notes(&[(id, note)]);
                    self.commands.extend(commands);
                    // Not chosen, so the arrows carry on along the grid.
                    self.chosen.clear();
                    self.remember(note);
                    self.hear(note);
                }
                // It may have been scrolled away since the last key.
                self.reveal_keyboard();
                return true;
            }
            Key::Delete | Key::Backspace => {
                self.pasted_to_end = false;
                self.act(NoteAction::Delete);
                return true;
            }
            _ => return false,
        }
        // Shift goes on choosing, or begins to if there is nothing to change.
        let chooses = shift && (self.anchor.is_some() || self.chosen.is_empty() || is_end);
        if !chooses && !is_end && !self.chosen.is_empty() {
            self.edit_chosen(key, shift, false);
            return true;
        }
        (self.pasted_to_end, self.key_place) = (false, true);
        match key {
            Key::Left => self.tick = (self.tick - step).max(0),
            Key::Right => self.tick = (self.tick + step).min(self.last_line()),
            Key::Home => self.tick = 0,
            Key::End => self.tick = self.last_line(),
            _ => self.move_by_rows(rows_moved(key)),
        }
        if chooses {
            let from = *self.anchor.get_or_insert(old);
            self.choose_between(from, (self.pitch, self.tick));
        } else {
            self.anchor = None;
            self.chosen.clear();
        }
        self.reveal_keyboard();
        true
    }

    /// Chooses every note between two of the keyboard's places, and in both.
    fn choose_between(&mut self, (pitch, tick): (u8, i64), (other, to): (u8, i64)) {
        if let (Some(a), Some(b)) = (self.rows.row(pitch), self.rows.row(other)) {
            let end = tick.max(to) + self.grid.ticks();
            let time = tick.min(to) as f64..end as f64;
            self.chosen = self
                .touched(a.min(b)..=a.max(b), time)
                .into_iter()
                .collect();
        }
    }

    /// The lines of the grid in sight, each with its tick and colour.
    fn lines(&self, theme: Theme) -> Vec<(i64, Color)> {
        grid_lines(&self.across, self.grid.ticks(), LINE_GAP, theme)
    }

    /// Names the rows that always have names, and these others.
    fn paint_names(&self, roll: Rect, others: [Option<usize>; 2], theme: Theme, scene: &mut Scene) {
        let grid = self.grid(roll);
        let names = self.names.iter().enumerate();
        let seen = names
            .take(self.rows_seen().end)
            .skip(self.rows_seen().start);
        let (lit, unlit): (Vec<_>, Vec<_>) = seen.partition(|(row, _)| self.is_lit(*row));
        scene.push_clip(Rect::new(roll.x, grid.y, self.rows.names(), grid.h));
        for (row, name) in unlit {
            let here = others.contains(&Some(row));
            if !here && !self.is_named_row(row) {
                continue;
            }
            let height = self.down.scale() as f32;
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [
                    grid.x - name.width() - 10.0,
                    self.y(grid, row) + (height - name.height()) / 2.0,
                ],
                color: if here || self.is_root_row(row) {
                    theme.text()
                } else {
                    theme.faint_text()
                },
            });
        }
        // On top, because they can be higher than the lowest rows.
        for (row, name) in lit {
            let row_height = self.down.scale() as f32;
            let height = row_height.max(name.height());
            let [x, y] = [
                grid.x - name.width() - 10.0,
                self.y(grid, row) + (row_height - height) / 2.0,
            ];
            let behind = Rect::new(x - 4.0, y, name.width() + 8.0, height);
            scene.fill(behind, look::NOTE_RADIUS, theme.accent());
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [x, y + (height - name.height()) / 2.0],
                color: theme.on_accent(),
            });
        }
        scene.pop_clip();
    }

    fn paint_numbers(&self, roll: Rect, theme: Theme, scene: &mut Scene) {
        let grid = self.grid(roll);
        scene.push_clip(Rect::new(grid.x, roll.y, grid.w, NUMBERS));
        for (bar, number) in &self.numbers {
            scene.push(Primitive::Text {
                layout: number.clone(),
                origin: [
                    self.x(grid, bar_start(*bar)) + 4.0,
                    roll.y + (NUMBERS - number.height()) / 2.0,
                ],
                color: theme.faint_text(),
            });
        }
        scene.pop_clip();
    }

    /// The end of the part: a flag in the bar numbers, and a line down the grid while it is
    /// dragged or the pointer is where it could be.
    fn paint_end(&self, roll: Rect, hovered: bool, theme: Theme, scene: &mut Scene) {
        if !self.resizable {
            return;
        }
        let grid = self.grid(roll);
        let x = self.x(grid, self.end_shown());
        scene.push_clip(Rect::new(grid.x, roll.y, grid.w + END_GRAB, roll.h));
        let pole = Rect::new(x - END_POLE, roll.y + 3.0, END_POLE, NUMBERS - 3.0);
        scene.fill(pole, 0.0, theme.accent());
        let flag = Rect::new(x - END_FLAG, roll.y + 3.0, END_FLAG, END_FLAG - END_POLE);
        scene.fill(flag, 1.0, theme.accent());
        let size = Size::new(roll.w, roll.h);
        let pointed = hovered && !self.pressed && self.is_on_side(size, self.pointer);
        if self.end_drag.is_some() || pointed {
            let line = Rect::new(x - END_POLE, grid.y, END_POLE, grid.h);
            scene.fill(line, 0.0, theme.accent());
        }
        scene.pop_clip();
    }

    /// A thin line under each marked note. Steps have none.
    fn crowded_lines(&self, grid: Rect) -> Vec<Rect> {
        let marked = self.crowding.marked();
        if !self.marks_crowded || self.shows_steps() || marked.is_empty() {
            return Vec::new();
        }
        let shown = self.shown();
        let shown = shown.filter(|(id, _, look)| *look != Look::Removed && marked.contains(id));
        let lines = shown.filter_map(|(_, note, _)| {
            let area = self.note_area(grid, note)?;
            let line = Rect::new(area.x, area.y + area.h, area.w, CROWDED_LINE);
            (!line.intersect(grid).is_empty()).then_some(line)
        });
        lines.collect()
    }

    fn paint_notes(&self, grid: Rect, outline: Option<Note>, theme: Theme, scene: &mut Scene) {
        let faint = theme.faint_track_note(self.color);
        for (id, note, look) in self.shown() {
            let fill = match look {
                Look::Usual => {
                    let color = theme.track_note(self.color, note.velocity);
                    theme.resting(color, self.strength(id))
                }
                Look::Chosen => theme.chosen_note_at(note.velocity),
                Look::Shortened | Look::Removed => faint,
            };
            self.paint_note(grid, note, fill, scene);
        }
        for line in self.crowded_lines(grid) {
            scene.fill(line, 0.0, theme.faint_text());
        }
        for line in self.heard_lines(grid) {
            scene.fill(line, 0.0, theme.text());
        }
        let [line, dots] = self.marks(grid);
        for mark in line {
            scene.fill(mark, 0.0, theme.text());
        }
        for mark in dots {
            scene.fill(mark, mark.w / 2.0, theme.text());
        }
        if let Some(note) = outline {
            self.paint_note(grid, note, faint, scene);
        }
    }

    fn paint_lane(&self, area: Rect, right: f32, theme: Theme, scene: &mut Scene) {
        if area.is_empty() {
            return;
        }
        let place = Lane::ALL.iter().position(|lane| *lane == self.lane());
        if let Some(name) = place.and_then(|place| self.lane_names.get(place)) {
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [
                    area.x - name.width() - 10.0,
                    area.y + (area.h - name.height()) / 2.0,
                ],
                color: theme.faint_text(),
            });
        }
        let bottom = area.y + area.h;
        for (tick, color) in self.lines(theme) {
            let line = Rect::new(self.x(area, tick) - 0.5, area.y, 1.0, area.h);
            scene.fill(line, 0.0, color);
        }
        let edge = Rect::new(area.x, area.y - 0.5, right - area.x, 1.0);
        scene.fill(edge, 0.0, theme.bar_line());
        // The last bar can be wider than what is left of the clip.
        scene.push_clip(Rect::new(area.x, area.y, area.w, bottom - area.y));
        if let Some(kind) = self.lane().control() {
            self.paint_moves(area, kind, right, theme, scene);
        } else {
            velocity::paint(area, &self.loudness_bars(area), self.color, theme, scene);
        }
        scene.pop_clip();
    }

    /// The pointer's shape over the lane below the notes, for a pointer that holds nothing.
    fn lane_shape(&self, roll: Rect, point: [f32; 2]) -> PointerShape {
        use move_lane::Part;
        let area = self.lane_area(roll);
        let Some(kind) = self.lane().control() else {
            let bar = velocity::held(area, &self.loudness_bars(area), point);
            return if bar.is_some() {
                PointerShape::UpDown
            } else {
                PointerShape::Usual
            };
        };
        let at = self.across.at(point[0] - area.x);
        if at >= self.length as f64 {
            return PointerShape::Usual;
        }
        let part = (kind == MoveKind::Pedal).then(|| self.held_press(at));
        match part.flatten() {
            Some((_, Part::Start | Part::End)) => PointerShape::Sideways,
            _ => PointerShape::Cross,
        }
    }

    /// The pointer's shape while something in the roll is held.
    fn held_shape(&self) -> PointerShape {
        use move_lane::{Drag, Part};
        if self.end_drag.is_some() {
            PointerShape::Sideways
        } else if let Some(drag) = &self.drag {
            match drag.kind {
                DragKind::Start | DragKind::End => PointerShape::Sideways,
                DragKind::Move => PointerShape::Grabbing,
                DragKind::Draw => PointerShape::Cross,
            }
        } else if self.step_drag.is_some() {
            PointerShape::Hand
        } else if self.loudness.is_some() {
            PointerShape::UpDown
        } else if let Some(held) = &self.lane_drag {
            let part = match &held.drag {
                Drag::Press(press) => press.part(),
                Drag::Line(_) => None,
            };
            match part {
                Some(Part::Start | Part::End) => PointerShape::Sideways,
                _ => PointerShape::Cross,
            }
        } else {
            PointerShape::Usual
        }
    }

    /// Draws what is in sight of what the pedal or a wheel does.
    fn paint_moves(&self, area: Rect, kind: MoveKind, right: f32, theme: Theme, scene: &mut Scene) {
        let mut points = Cow::Borrowed(self.points(kind));
        let drag = self.lane_drag.as_ref().filter(|held| held.moved);
        if let Some(change) = drag.and_then(|held| held.drag.change()) {
            points = Cow::Owned(change.applied(&points));
        }
        let seen = self.across.visible();
        // The one before says where it is at the left edge.
        let first = points.partition_point(|(at, _)| (*at as f64) < seen.start);
        let points = points[first.saturating_sub(1)..].iter();
        let points = points.take_while(|(at, _)| (*at as f64) <= seen.end);
        let points = points.map(|(at, value)| (self.x(area, *at), *value));
        move_lane::paint(area, kind, points, right, self.color, theme, scene);
    }

    fn paint_box(&self, grid: Rect, choice: &ChoiceBox, theme: Theme, scene: &mut Scene) {
        let edge = |from: f32, view: f32, axis: &Axis, a: f64, b: f64| {
            let place = |at| f64::from(from) + axis.place(at);
            crop(place(a.min(b))..place(a.max(b)), from..from + view)
        };
        let x = edge(grid.x, grid.w, &self.across, choice.from.1, choice.to.1);
        let y = edge(grid.y, grid.h, &self.down, choice.from.0, choice.to.0);
        scene.push(Primitive::Quad {
            rect: Rect::new(x.start, y.start, x.end - x.start, y.end - y.start),
            radius: 0.0,
            fill: theme.accent().with_opacity(0.15),
            border: 1.0,
            border_color: theme.accent(),
        });
    }

    fn paint_note(&self, grid: Rect, note: Note, fill: Color, scene: &mut Scene) {
        if let Some(area) = self.note_area(grid, note) {
            scene.fill(area, CORNER.min(area.w / 2.0).min(area.h / 2.0), fill);
        }
    }

    /// Where a note is drawn, if any of it is in sight.
    fn note_area(&self, grid: Rect, note: Note) -> Option<Rect> {
        let seen = self.across.visible();
        let in_time = (note.start as f64) < seen.end && note.end() as f64 > seen.start;
        let row = self.rows.row(note.pitch);
        let row = row.filter(|row| self.rows_seen().contains(row));
        let (Some(row), true) = (row, in_time) else {
            return None;
        };
        let left = f64::from(grid.x);
        let start = left + self.across.place(note.start as f64) + f64::from(NOTE_GAP);
        let end = left + self.across.place(note.end() as f64) - f64::from(NOTE_GAP);
        let edges = crop(start..end, grid.x..grid.x + grid.w);
        Some(Rect::new(
            edges.start,
            self.y(grid, row) + NOTE_GAP,
            (edges.end - edges.start).max(1.0),
            self.down.scale() as f32 - 2.0 * NOTE_GAP,
        ))
    }

    /// What shows that notes move by themselves: the pieces of a thin line across each note
    /// for pitch, and a small dot for the other kinds.
    fn marks(&self, grid: Rect) -> [Vec<Rect>; 2] {
        let (mut line, mut dots) = (Vec::new(), Vec::new());
        if self.moves.is_empty() {
            return [line, dots];
        }
        for (id, note, look) in self.shown() {
            let Some(moves) = self.moves.get(&id).filter(|_| look != Look::Removed) else {
                continue;
            };
            let Some(area) = self.note_area(grid, note) else {
                continue;
            };
            let pitch = moves.points(NoteMoveKind::Pitch);
            if !pitch.is_empty() {
                // A semitone, or the furthest that it goes, reaches the edge of the note.
                let furthest = pitch.iter().map(|(_, cents)| cents.unsigned_abs()).max();
                let furthest = f64::from(furthest.unwrap_or(0).max(100));
                let left = f64::from(grid.x) + self.across.place(note.start as f64);
                let y = |x: f32| {
                    let ticks = (f64::from(x) - left) / self.across.scale();
                    let cents = moves.at(NoteMoveKind::Pitch, ticks as i64);
                    let up = (cents / furthest) as f32 * (area.h - MOVE_LINE) / 2.0;
                    area.y + (area.h - MOVE_LINE) / 2.0 - up
                };
                let mut x = area.x;
                while x < area.x + area.w {
                    let wide = MARK_STEP.min(area.x + area.w - x);
                    let (from, to) = (y(x), y(x + wide));
                    let top = from.min(to);
                    line.push(Rect::new(x, top, wide, (from - to).abs() + MOVE_LINE));
                    x += MARK_STEP;
                }
            }
            if moves.count() > pitch.len() {
                let size = DOT.min(area.w).min(area.h);
                dots.push(Rect::new(area.x + 1.0, area.y + 1.0, size, size));
            }
        }
        [line, dots]
    }

    /// A thin upright line where each note is heard, if the clip's timing puts that far enough
    /// from its start to see. A note that is being dragged has none.
    fn heard_lines(&self, grid: Rect) -> Vec<Rect> {
        if self.heard_starts.is_empty() {
            return Vec::new();
        }
        let placed = self.drag.as_ref().map_or(&[][..], |drag| &drag.placed);
        let dragged: BTreeSet<_> = placed.iter().map(|(id, _)| *id).collect();
        let lines = self.shown().filter_map(|(id, note, look)| {
            let (start, heard) = *self.heard_starts.get(&id)?;
            let away = (heard - start) as f64 * self.across.scale();
            // One that would change beneath a drag no longer starts where it was played.
            let still = note.start == start && look != Look::Removed && !dragged.contains(&id);
            let row = self.rows.row(note.pitch)?;
            if !still || away.abs() < 1.0 || !self.rows_seen().contains(&row) {
                return None;
            }
            let line = Rect::new(
                self.x(grid, heard) - HEARD_LINE / 2.0,
                self.y(grid, row) + NOTE_GAP,
                HEARD_LINE,
                self.down.scale() as f32 - 2.0 * NOTE_GAP,
            );
            (!line.intersect(grid).is_empty()).then_some(line)
        });
        lines.collect()
    }

    /// The lines that are drawn. Steps have none.
    #[cfg(test)]
    pub fn heard_lines_in(&self, roll: Rect) -> Vec<Rect> {
        if self.shows_steps() {
            return Vec::new();
        }
        self.heard_lines(self.grid(roll))
    }

    #[cfg(test)]
    pub fn marks_in(&self, roll: Rect) -> [Vec<Rect>; 2] {
        self.marks(self.grid(roll))
    }

    /// The rows in sight, even if only in part.
    fn rows_seen(&self) -> Range<usize> {
        let seen = self.down.visible();
        seen.start as usize..seen.end.ceil() as usize
    }
}

/// The time that notes take up on each pitch: the end, by the pitch and the start. No two of
/// one pitch overlap.
#[derive(Default)]
struct Taken(BTreeMap<(u8, i64), i64>);

impl Taken {
    fn add(&mut self, note: &Note) {
        self.0.insert((note.pitch, note.start), note.end());
    }

    fn is_free(&self, note: &Note) -> bool {
        // The last that starts before the end of the note is the only one that can reach it.
        let mut before = self
            .0
            .range((note.pitch, i64::MIN)..(note.pitch, note.end()));
        before.next_back().is_none_or(|(_, end)| *end <= note.start)
    }
}

/// Notes that the key has brought on to one pitch at one time go on to the next note of the
/// key, up or down, so that they stay as many and in the same order. `from` is where they were,
/// in the same order. Returns whether there is room for all.
fn keep_apart(
    placed: &mut [(NoteId, Note)],
    from: &[(NoteId, Note)],
    key: SongKey,
    up: bool,
) -> bool {
    let mut order: Vec<_> = (0..placed.len()).collect();
    order.sort_by_key(|i| from.get(*i).map(|(_, note)| note.pitch));
    if !up {
        order.reverse();
    }
    let mut taken = Taken::default();
    for i in order {
        let note = &mut placed[i].1;
        while !taken.is_free(note) {
            let Some(pitch) = key.step(note.pitch, up) else {
                return false;
            };
            note.pitch = pitch;
        }
        taken.add(note);
    }
    true
}

impl ChoiceBox {
    fn rows(&self) -> RangeInclusive<usize> {
        let (a, b) = (self.from.0, self.to.0);
        a.min(b) as usize..=a.max(b) as usize
    }

    fn time(&self) -> Range<f64> {
        let (a, b) = (self.from.1, self.to.1);
        a.min(b)..a.max(b)
    }
}

/// The control for how many semitones the pitch wheel bends this kind of instrument, and its
/// usual value.
fn bend_control(kind: &str) -> Option<(ControlId, f32)> {
    let device = fq_devices::create(kind)?.descriptor();
    let mut controls = device.parameters.iter();
    let range = controls.find(|control| control.name == "Bend range")?;
    Some((ControlId(range.id.0), range.default_value()))
}

fn loudness_text(velocity: u8) -> String {
    format!("Loudness {velocity}")
}

/// How many rows further down a key goes.
fn rows_moved(key: Key) -> isize {
    match key {
        Key::Up => -1,
        Key::Down => 1,
        Key::PageUp => -(OCTAVE as isize),
        Key::PageDown => OCTAVE as isize,
        _ => 0,
    }
}

/// The notes that these commands change, apart from the placed ones, and what each becomes,
/// if anything.
fn beneath(commands: &[Command], placed: &[(NoteId, Note)]) -> BTreeMap<NoteId, Option<Note>> {
    let changes = commands.iter().filter_map(|command| match command {
        Command::RemoveNote(id) => Some((*id, None)),
        Command::ChangeNote(id, note) => Some((*id, Some(*note))),
        _ => None,
    });
    let placed: BTreeSet<_> = placed.iter().map(|(id, _)| *id).collect();
    changes.filter(|(id, _)| !placed.contains(id)).collect()
}

fn earliest(notes: &[(NoteId, Note)]) -> Option<(NoteId, Note)> {
    let first = notes
        .iter()
        .min_by_key(|(_, note)| (note.start, note.pitch));
    first.copied()
}

/// How a note is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Usual,
    Chosen,
    /// A dragged note would shorten it to this.
    Shortened,
    /// A dragged note would remove it.
    Removed,
}

/// Keeps the numbers of the bars in sight, with each bar counted from 0.
pub fn shape_numbers(across: &Axis, numbers: &mut Vec<(i64, TextLayout)>, text: &mut TextSystem) {
    let every = spread(1, NUMBER_GAP / across.scale(), 2);
    let seen = across.visible();
    let first = bar_at(seen.start as i64).div_euclid(every) * every;
    let bars = (first..).step_by(every as usize);
    let bars = bars.take_while(|bar| (bar_start(*bar) as f64) < seen.end);
    let old = std::mem::take(numbers);
    *numbers = bars
        .map(|bar| {
            let shaped = old.iter().find(|(other, _)| *other == bar).cloned();
            shaped.unwrap_or_else(|| {
                let number = (bar + 1).to_string();
                (bar, text.layout(&number, look::TINY_TEXT, None))
            })
        })
        .collect();
}

/// The lines of a grid in sight, each with its tick and colour. Those of bars and beats show
/// even if the finest are closer than this.
pub fn grid_lines(across: &Axis, finest: i64, least_gap: f64, theme: Theme) -> Vec<(i64, Color)> {
    let seen = across.visible();
    let gap = least_gap / across.scale();
    // Beats can still show when the chosen lines are too close. A bar has its own.
    let step = [finest, finest.max(TICKS_PER_QUARTER)]
        .into_iter()
        .find(|ticks| *ticks as f64 >= gap);
    let every = spread(1, gap, 4);
    let first = bar_at(seen.start as i64).div_euclid(every) * every;
    let mut lines = Vec::new();
    for bar in (first..).step_by(every as usize) {
        let start = bar_start(bar);
        if start as f64 > seen.end {
            break;
        }
        lines.push((start, theme.bar_line()));
        let Some(step) = step else { continue };
        for tick in (start..bar_start(bar + 1)).step_by(step as usize).skip(1) {
            let color = if (tick - start) % TICKS_PER_QUARTER == 0 {
                theme.beat_line()
            } else {
                theme.step_line()
            };
            lines.push((tick, color));
        }
    }
    lines.retain(|(tick, _)| (seen.start..=seen.end).contains(&(*tick as f64)));
    lines
}

/// Multiplies `count` bars by `by` until they last at least `ticks`.
fn spread(mut count: i64, ticks: f64, by: i64) -> i64 {
    while (bar_start(count) as f64) < ticks {
        count *= by;
    }
    count
}

/// Whether a key without Command moves the keyboard's place or changes a note.
fn is_edit(key: Key) -> bool {
    !matches!(key, Key::Tab | Key::Space | Key::Escape | Key::Character(_))
}

/// Whether a pitch is a black key of a piano.
pub fn is_black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// A pitch's name, where C4 is middle C.
pub fn name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
    ];
    let octave = i32::from(pitch / 12) - 1;
    format!("{}{octave}", NAMES[usize::from(pitch % 12)])
}

impl Widget for PianoRoll {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.names.is_empty() {
            let shape = |row| {
                let name = self.row_name(row);
                shorten(&name, look::TINY_TEXT, self.rows.names() - 8.0, ctx.text).1
            };
            self.names = (0..self.rows.len()).map(shape).collect();
        }
        if self.lane_names.is_empty() {
            let names = Lane::ALL.map(|lane| match lane {
                // The whole word does not fit.
                Lane::Loudness => "Loud",
                _ => lane.name(),
            });
            let names = names.map(|name| ctx.text.layout(name, look::TINY_TEXT, None));
            self.lane_names = names.into();
        }
        self.set_size(max);
        shape_numbers(&self.across, &mut self.numbers, ctx.text);
        self.no_clip
            .get_or_insert_with(|| ctx.text.layout(NO_CLIP, look::TEXT, None));
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.clip.is_none() {
            // There is nothing to change, but the keyboard may still be here.
            return if let Event::PointerDown { .. } = event {
                ctx.request_focus();
                Handled::Yes
            } else {
                Handled::No
            };
        }
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                ctx.request_focus();
                (self.pointer, self.pressed) = (point, true);
                self.press(ctx.size(), point, clicks, modifiers);
            }
            Event::PointerMove { point } => {
                let shown = |roll: &Self| (roll.outline(ctx.size()), roll.pointed_row(ctx.size()));
                let old = shown(self);
                self.pointer = point;
                if self.drag.is_some() {
                    self.drag_to(ctx.size(), point);
                } else if self.end_drag.is_some() {
                    self.drag_end(ctx.size(), point);
                } else if self.step_drag.is_some() {
                    self.drag_steps(ctx.size(), point);
                } else if self.choice_box.is_some() {
                    self.drag_box(ctx.size(), point);
                } else if self.loudness.is_some() {
                    self.drag_loudness(ctx.size(), point);
                } else if self.lane_drag.is_some() {
                    self.drag_lane(ctx.size(), point);
                } else if let Some(bar) = self.held_bar {
                    self.drag_bar(bar, ctx.size(), point);
                } else if shown(self) == old {
                    return Handled::No;
                }
            }
            Event::ModifiersChanged(modifiers) if self.end_drag.is_some() => {
                let Some(drag) = &mut self.end_drag else {
                    return Handled::No;
                };
                drag.free = modifiers.command;
                let point = [drag.point, 0.0];
                self.drag_end(ctx.size(), point);
            }
            Event::ModifiersChanged(modifiers) if self.lane_drag.is_some() => {
                let Some(held) = &mut self.lane_drag else {
                    return Handled::No;
                };
                held.free = modifiers.command;
                let point = held.point;
                self.drag_lane(ctx.size(), point);
            }
            Event::ModifiersChanged(modifiers) => {
                let Some(drag) = &mut self.drag else {
                    return Handled::No;
                };
                (drag.free, drag.copy) = (modifiers.command, modifiers.word);
                let point = drag.point;
                self.drag_to(ctx.size(), point);
            }
            Event::PointerUp { .. } => {
                self.finish_drag();
                (self.pressed, self.held_bar) = (false, None);
            }
            Event::PointerCancel => {
                self.cancel_drag();
                (self.pressed, self.held_bar) = (false, None);
            }
            // Not during a drag, which would then be about something else.
            Event::SecondaryDown { point, .. }
                if self.lane_area(ctx.size().area()).contains(point) =>
            {
                let kind = self.lane().control().filter(|_| !self.is_dragging());
                if !kind.is_some_and(|kind| self.clear_lane(kind, ctx.size(), point)) {
                    return Handled::No;
                }
            }
            Event::SecondaryDown { point, .. } if self.shows_steps() => {
                let step = self.step_at(ctx.size(), point);
                let hits: Vec<_> = step.map_or(Vec::new(), |(pitch, step)| {
                    self.hits_in(pitch, step).map(|(id, _)| id).collect()
                });
                let Some(&under) = hits.first() else {
                    return Handled::No;
                };
                if !hits.iter().any(|id| self.chosen.contains(id)) {
                    self.chosen = hits.into_iter().collect();
                    self.anchor = None;
                }
                let tick = self.place(ctx.size(), point).1.floor() as i64;
                self.point_out(under, tick, true);
            }
            Event::SecondaryDown { point, modifiers } => {
                let (row, tick) = self.place(ctx.size(), point);
                let pitch = usize::try_from(row).ok();
                let pitch = pitch.and_then(|row| self.rows.pitch(row));
                let inside = self.grid(ctx.size().area()).contains(point);
                let note = pitch.and_then(|pitch| self.note_at(pitch, tick.floor() as i64));
                let Some((id, note)) = note.filter(|_| inside) else {
                    return Handled::No;
                };
                if modifiers.word {
                    self.cut_here(id, note, tick.floor() as i64, modifiers.command);
                } else {
                    if !self.chosen.contains(&id) {
                        self.chosen = BTreeSet::from([id]);
                        self.anchor = None;
                    }
                    self.point_out(id, tick.floor() as i64, false);
                }
            }
            Event::Scroll { delta: [x, y], .. } => {
                let (across, down) = (self.across.scroll_by(x), self.down.scroll_by(y));
                if !self.moved(across, down) {
                    return Handled::No;
                }
            }
            Event::Zoom {
                point: [x, y],
                amount: [wider, higher],
            } => {
                let across = self.across.zoom(wider, x - self.rows.names());
                // The drums always share the height.
                let down = !self.is_drums() && self.down.zoom(higher, y - NUMBERS);
                if !self.moved(across, down) {
                    return Handled::No;
                }
            }
            Event::KeyDown {
                key: Key::Escape, ..
            } => {
                if !self.cancel_drag() {
                    return Handled::No;
                }
            }
            // Edits wait until the drag has ended. Other keys still work, such as Space.
            Event::KeyDown { key, .. } if self.is_dragging() && is_edit(key) => {}
            // Where one key is both Option and Command, arrows go by the first.
            Event::KeyDown {
                key:
                    key @ (Key::Left | Key::Right | Key::Up | Key::Down | Key::PageUp | Key::PageDown),
                modifiers: Modifiers {
                    word: true, shift, ..
                },
                ..
            } => {
                self.anchor = None;
                match key {
                    Key::Left | Key::Right if shift => {
                        if !self.chosen.is_empty() {
                            self.key_place = true;
                            self.nudge_time(if key == Key::Left { -1 } else { 1 }, true, false);
                        }
                    }
                    Key::Left | Key::Right | Key::Up | Key::Down if !shift => {
                        self.choose_near(key);
                    }
                    _ => return Handled::No,
                }
            }
            // Holding the key down must not add and remove a note repeatedly.
            Event::KeyDown {
                key: Key::Enter,
                repeat: true,
                ..
            } => {}
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                if !self.key(key, modifiers.shift) {
                    return Handled::No;
                }
            }
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let roll = ctx.rect();
        let grid = self.grid(roll);
        if grid.is_empty() {
            return;
        }
        if self.clip.is_none() {
            if let Some(text) = &self.no_clip {
                let x = roll.x + (roll.w - text.width()) / 2.0;
                let y = roll.y + (roll.h - text.height()) / 2.0;
                scene.push(Primitive::Text {
                    layout: text.clone(),
                    origin: [x, y],
                    color: theme.faint_text(),
                });
                if ctx.shows_ring() {
                    let around =
                        Rect::new(x - 8.0, y - 4.0, text.width() + 16.0, text.height() + 8.0);
                    look::ring(scene, theme, around, look::NOTE_RADIUS);
                }
            }
            return;
        }
        let [right, bottom] = [roll.x + roll.w, roll.y + roll.h];
        let panel = Rect::new(grid.x, grid.y, right - grid.x, bottom - grid.y);
        scene.fill(panel, 0.0, theme.panel());
        let size = Size::new(roll.w, roll.h);
        let keyboard = self.rows.row(self.pitch).filter(|_| ctx.shows_ring());
        let pointer = self
            .pointed_row(size)
            .filter(|_| ctx.hovered() || self.drag.is_some());
        self.paint_names(roll, [keyboard, pointer], theme, scene);
        self.paint_numbers(roll, theme, scene);
        self.paint_end(roll, ctx.hovered(), theme, scene);
        // What there is to see can end before the grid does.
        let right = self.x(grid, self.length).min(grid.x + grid.w);
        let last = self.y(grid, self.rows.len());
        let bottom = last.min(grid.y + grid.h);
        // Lines at either end are half outside.
        scene.push_clip(Rect::new(grid.x - 1.0, grid.y, grid.w + 2.0, grid.h));
        for row in self.rows_seen() {
            let color = if self.is_lit(row) {
                theme.lit_row()
            } else if self.is_dark_row(row) && !self.shows_steps() {
                theme.black_keys()
            } else {
                continue;
            };
            let height = self.down.scale() as f32;
            let row = Rect::new(grid.x, self.y(grid, row), right - grid.x, height);
            scene.fill(row, 0.0, color);
        }
        for row in self.rows_seen().filter(|row| self.is_root_row(*row)) {
            let y = self.y(grid, row + 1) - LINE / 2.0;
            let line = Rect::new(grid.x, y, right - grid.x, LINE);
            scene.fill(line, 0.0, theme.beat_line());
        }
        for (tick, color) in self.lines(theme) {
            // The boxes show the rest.
            if self.shows_steps() && tick != bar_start(bar_at(tick)) {
                continue;
            }
            let line = Rect::new(self.x(grid, tick) - 0.5, grid.y, 1.0, bottom - grid.y);
            scene.fill(line, 0.0, color);
        }
        let lane = self.lane_area(roll);
        let outline = self.outline(size);
        let outline = outline.filter(|_| ctx.hovered());
        self.paint_ghosts(grid, theme, scene);
        if self.shows_steps() {
            self.paint_steps(grid, outline, theme, scene);
        } else {
            self.paint_notes(grid, outline, theme, scene);
        }
        if let Some(choice) = self.choice_box.as_ref().filter(|choice| choice.drawn) {
            self.paint_box(grid, choice, theme, scene);
        }
        scene.pop_clip();
        self.paint_lane(lane, right, theme, scene);
        let [left, top] = [grid.x - LINE, grid.y - LINE];
        for edge in [
            Rect::new(left, top, LINE, panel.h + LINE),
            Rect::new(left, top, panel.w + LINE, LINE),
        ] {
            scene.fill(edge, 0.0, theme.field_edge());
        }
        if ctx.shows_ring() {
            let step = self.tick..self.tick + self.grid.ticks();
            let here = self.area(roll, self.pitch, step);
            // Room for the whole ring at the edges, but only if the step shows.
            let shown = !here.intersect(grid).is_empty();
            let around = Rect::new(grid.x - 5.0, grid.y - 5.0, grid.w + 10.0, grid.h + 10.0);
            scene.push_clip(if shown { around } else { grid.intersect(here) });
            // The edges, in the window's colour, keep the ring visible on top of a note.
            for (border, color) in [(4.5, theme.window()), (1.5, theme.focus_ring())] {
                let outside = (border - 1.5) / 2.0;
                scene.push(Primitive::Quad {
                    rect: Rect::new(
                        here.x - outside,
                        here.y - outside,
                        here.w + 2.0 * outside,
                        here.h + 2.0 * outside,
                    ),
                    radius: look::NOTE_RADIUS + 1.5 + outside,
                    fill: Color::TRANSPARENT,
                    border,
                    border_color: color,
                });
            }
            scene.pop_clip();
        }
        let seen = self.across.visible();
        let playhead = self
            .playhead
            .filter(|at| (seen.start..=seen.end).contains(&(*at as f64)));
        if let Some(position) = playhead {
            let x = self.x(grid, position);
            for (top, bottom) in [(grid.y, bottom), (lane.y, lane.y + lane.h)] {
                let line = Rect::new(x - 0.75, top, 1.5, bottom - top);
                scene.fill(line, 0.0, theme.playhead());
            }
        }
        let gap = (INSET - BAR) / 2.0;
        if let Some((start, length)) = self.across.bar() {
            let bar = Rect::new(grid.x + start, lane.y + lane.h + gap, length, BAR);
            scene.fill(bar, BAR / 2.0, theme.scroll_bar());
        }
        if let Some((start, length)) = self.down.bar() {
            let bar = Rect::new(grid.x + grid.w + gap, grid.y + start, BAR, length);
            scene.fill(bar, BAR / 2.0, theme.scroll_bar());
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let Pointing { size, point, .. } = at;
        if self.clip.is_none() {
            return PointerShape::Usual;
        }
        if self.pressed || self.is_dragging() {
            return self.held_shape();
        }
        let roll = size.area();
        if self.is_on_end(roll, point) || self.is_on_side(size, point) {
            PointerShape::Sideways
        } else if self.lane_area(roll).contains(point) {
            self.lane_shape(roll, point)
        } else if self.shows_steps() {
            match self.step_at(size, point) {
                Some(_) => PointerShape::Hand,
                None => PointerShape::Usual,
            }
        } else {
            match self.target(size, point, false).map(|target| target.kind) {
                Some(DragKind::Start | DragKind::End) => PointerShape::Sideways,
                Some(DragKind::Move) => PointerShape::Grab,
                Some(DragKind::Draw) if self.draws => PointerShape::Cross,
                Some(DragKind::Draw) | None => PointerShape::Usual,
            }
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        let bar = bar_at(self.tick);
        node.set_role(accesskit::Role::Grid);
        node.set_label("Piano roll");
        node.set_description(
            "Arrow keys move around the grid. Enter adds or removes a note. Space plays and stops.",
        );
        node.set_value(format!(
            "{}, bar {}, step {}, {}",
            self.rows
                .row(self.pitch)
                .map_or(String::new(), |row| self.row_name(row)),
            bar + 1,
            (self.tick - bar_start(bar)) / self.grid.ticks() + 1,
            if self.note_here().is_some() {
                "note"
            } else {
                "empty"
            }
        ));
        node.add_action(accesskit::Action::Focus);
    }
}

/// Low notes that crowd each other.
impl PianoRoll {
    pub fn set_crowding(&mut self, crowding: Crowding) {
        self.crowding = crowding;
    }

    pub fn set_marks_crowded(&mut self, marks: bool) {
        self.marks_crowded = marks;
    }

    pub fn marks_crowded(&self) -> bool {
        self.marks_crowded
    }

    /// The chosen notes, or all if none are.
    fn open_targets(&self) -> BTreeSet<NoteId> {
        if self.chosen.is_empty() {
            self.reachable_ids()
        } else {
            self.chosen.clone()
        }
    }

    fn open_up(&mut self) {
        let opened = self.crowding.open_up(&self.notes, &self.open_targets());
        let stayed = match opened.stayed {
            0 => None,
            1 => Some("1 note stayed, because the place an octave up is taken.".to_owned()),
            n => Some(format!(
                "{n} notes stayed, because the places an octave up are taken."
            )),
        };
        let elsewhere = opened.elsewhere.and_then(|track| self.crowding.name(track));
        let elsewhere = elsewhere
            .map(|name| format!("The higher note is on {name}. Open that part to move it."));
        let said: Vec<_> = stayed.into_iter().chain(elsewhere).collect();
        if !said.is_empty() {
            self.message = Some(said.join(" "));
        }
        let commands = self.place_notes(&opened.moved);
        self.commands.extend(commands);
    }

    /// Why the marked note at this point of the roll is marked.
    pub fn crowded_note_at(&self, size: Size, point: [f32; 2]) -> Option<String> {
        let shows = self.marks_crowded && !self.shows_steps() && !self.is_dragging();
        if !shows || !self.grid(size.area()).contains(point) {
            return None;
        }
        let (row, tick) = self.place(size, point);
        let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
        let (id, _) = self.note_at(pitch, tick.floor() as i64)?;
        let (other, track, below) = self.crowding.neighbour(id)?;
        let other = other.clamp(0, i16::from(MIDI_MAX)) as u8;
        let octave = i32::from(other / 12) - 1;
        let other = self.scale_key.map_or_else(
            || name(other),
            |key| format!("{}{octave}", key.note_name(other)),
        );
        Some(match track {
            Some(track) => format!("Close to {other} on {track}."),
            None => {
                let side = if below { "below" } else { "above" };
                format!("Close to {other} {side}. Low notes this near can sound muddy.")
            }
        })
    }

    /// The notes that are too close to another, whether or not that shows.
    pub fn marked(&self) -> &BTreeSet<NoteId> {
        self.crowding.marked()
    }

    #[cfg(test)]
    pub fn crowding_lines(&self, roll: Rect) -> Vec<Rect> {
        self.crowded_lines(self.grid(roll))
    }
}

/// The key.
impl PianoRoll {
    pub fn set_keep_in_key(&mut self, keep: bool) {
        self.keep_in_key = keep;
    }

    pub fn keeps_in_key(&self) -> bool {
        self.keep_in_key
    }

    pub fn shows_only_key(&self) -> bool {
        self.only_key
    }

    /// Takes effect at the next [`PianoRoll::show`].
    pub fn set_only_key(&mut self, only: bool) {
        self.only_key = only;
    }

    /// The key that notes are kept in, if they are.
    fn keeping(&self) -> Option<SongKey> {
        let pitched = !self.is_drums();
        self.scale_key.filter(|_| self.keep_in_key && pitched)
    }

    /// The pitch that a note asked for here gets.
    fn kept(&self, pitch: u8) -> u8 {
        self.keeping().map_or(pitch, |key| key.nearest(pitch))
    }

    /// The notes outside the key among those chosen, or all if none are.
    fn outside_key(&self) -> impl Iterator<Item = &(NoteId, Note)> {
        let key = self.scale_key.filter(|_| !self.is_drums());
        let chosen = |id: &NoteId| self.chosen.is_empty() || self.chosen.contains(id);
        self.reachable().filter(move |(id, note)| {
            key.is_some_and(|key| !key.contains(note.pitch)) && chosen(id)
        })
    }

    /// What [`outside_key`](Self::outside_key) finds, on the nearest note of the key where no
    /// other is in the way. So no note is lost.
    fn moved_to_key(&self) -> Vec<(NoteId, Note)> {
        let Some(key) = self.scale_key else {
            return Vec::new();
        };
        let outside: Vec<_> = self.outside_key().copied().collect();
        let moving: BTreeSet<_> = outside.iter().map(|(id, _)| *id).collect();
        let mut taken = Taken::default();
        for (id, note) in &self.notes {
            if !moving.contains(id) {
                taken.add(note);
            }
        }
        let moved = outside.into_iter().map(|(id, note)| {
            let mut near = key.by_distance(note.pitch);
            let free = near.find(|pitch| {
                let pitch = *pitch;
                taken.is_free(&Note { pitch, ..note })
            });
            let pitch = free.unwrap_or(note.pitch);
            let note = Note { pitch, ..note };
            taken.add(&note);
            (id, note)
        });
        moved.filter(|(_, note)| key.contains(note.pitch)).collect()
    }

    /// What a row is called.
    fn row_name(&self, row: usize) -> String {
        match (self.scale_key, self.rows.pitch(row)) {
            (Some(key), Some(pitch)) if !self.is_drums() => {
                let octave = i32::from(pitch / 12) - 1;
                format!("{}{octave}", key.note_name(pitch))
            }
            _ if matches!(self.rows, Rows::Pads(_)) => {
                self.pad_names.get(row).cloned().unwrap_or_default()
            }
            _ => self.rows.name(row),
        }
    }

    /// Drawn darker: outside the key, or else as [`Rows::is_dark`] has it.
    fn is_dark_row(&self, row: usize) -> bool {
        match self.scale_key {
            Some(key) if !self.is_drums() => self
                .rows
                .pitch(row)
                .is_some_and(|pitch| !key.contains(pitch)),
            _ => self.rows.is_dark(row),
        }
    }

    /// Named more strongly: the key's first note, or else C.
    fn is_root_row(&self, row: usize) -> bool {
        match self.scale_key {
            Some(key) if !self.is_drums() => self
                .rows
                .pitch(row)
                .is_some_and(|pitch| pitch % 12 == key.root()),
            _ => self.rows.is_c(row),
        }
    }

    fn is_named_row(&self, row: usize) -> bool {
        let height = self.down.scale();
        match self.scale_key {
            Some(key) if !self.is_drums() => {
                let above = |pitch: u8| (pitch % 12 + 12 - key.root()) % 12;
                let third_or_fifth = self
                    .rows
                    .pitch(row)
                    .is_some_and(|pitch| key.contains(pitch) && matches!(above(pitch), 3 | 4 | 7));
                self.is_root_row(row) || third_or_fifth && height >= NAMED_ROW
            }
            _ => self.rows.is_named(row, height),
        }
    }

    /// Hides the rows outside the key, or shows them again, around what was in the middle.
    /// A row with a note on it always shows.
    fn show_key_rows(&mut self) {
        if self.is_drums() {
            return;
        }
        let rows = match self.scale_key {
            Some(key) if self.only_key => {
                let mut shown = 0;
                let of_key = (0..=MIDI_MAX).filter(|pitch| key.contains(*pitch));
                for pitch in of_key.chain(self.notes.iter().map(|(_, note)| note.pitch)) {
                    shown |= 1_u128 << pitch.min(MIDI_MAX);
                }
                Rows::Some(shown)
            }
            _ => Rows::Pitches,
        };
        if rows == self.rows {
            return;
        }
        self.cancel_drag();
        let seen = self.down.visible();
        let middle = (seen.start + seen.end) / 2.0;
        let pitch = self.rows.pitch(middle as usize).unwrap_or(MIDDLE_C);
        let (height, scale) = (self.grid_height, self.down.scale());
        self.rows = rows;
        self.down = rows.axis(self.steps);
        self.names.clear();
        if height > 0.0 {
            self.down.set_view(height);
            self.down.set_scale(scale);
            let near = (0..=MIDI_MAX)
                .rev()
                .find(|p| *p <= pitch && rows.row(*p).is_some());
            let row = near.and_then(|pitch| rows.row(pitch)).unwrap_or(0);
            let top = (row as f64 + 0.5) * self.down.scale() - f64::from(height) / 2.0;
            self.down.scroll_by(f32::NEG_INFINITY);
            self.down.scroll_by(top as f32);
            if self.first_middle.is_some() {
                self.first_middle = Some(row as f64 + 0.5);
            }
        }
        if rows.row(self.pitch).is_none() {
            self.pitch = near_pitch(rows, self.pitch);
        }
        self.anchor = None;
    }
}

/// The closest pitch that has a row, the lower of two.
fn near_pitch(rows: Rows, pitch: u8) -> u8 {
    let below = (0..=pitch).rev().find(|p| rows.row(*p).is_some());
    let above = || (pitch..=MIDI_MAX).find(|p| rows.row(*p).is_some());
    below.or_else(above).unwrap_or(pitch)
}

#[cfg(test)]
mod tests {
    use fq_gfx::TextSystem;
    use fq_ui::tree::{Services, Tree};

    use super::*;
    use crate::keys::tests::NoClipboard;

    const BARS: i64 = 64;
    const WINDOW: Size = Size { w: 800.0, h: 400.0 };

    /// A roll that is 64 bars long, which no song can be yet.
    struct Long {
        tree: Tree,
        text: TextSystem,
    }

    impl Long {
        /// The one note is given in steps.
        fn new(start: i64, length: i64) -> Self {
            let mut roll = PianoRoll::new(&Song::default(), TrackId::new(0), Some(ClipId::new(0)));
            roll.set_length(bar_start(BARS));
            let note = Note {
                pitch: 60,
                start: start * TICKS_PER_SIXTEENTH,
                length: length * TICKS_PER_SIXTEENTH,
                velocity: VELOCITY,
            };
            roll.notes.push((NoteId::new(7), note));
            let mut long = Self {
                tree: Tree::new(roll),
                text: TextSystem::default(),
            };
            long.tree.layout(WINDOW, &mut long.text);
            let mut services = Services {
                text: &mut long.text,
                clipboard: &mut NoClipboard,
            };
            let _ = long.tree.focus(long.tree.root(), &mut services);
            long
        }

        fn roll(&mut self) -> &mut PianoRoll {
            self.tree.get_mut(self.tree.root()).unwrap()
        }

        fn send(&mut self, event: Event) {
            let mut services = Services {
                text: &mut self.text,
                clipboard: &mut NoClipboard,
            };
            let _ = self.tree.event(&event, &mut services);
            let roll = self.roll();
            for command in roll.take_commands() {
                if let Command::AddNote(_, _, note) = command {
                    roll.notes[0].1 = note;
                }
            }
            self.tree.layout(WINDOW, &mut self.text);
        }

        fn point(&mut self, step: i64, along: f32) -> [f32; 2] {
            let cell = self.roll().cell(WINDOW.area(), 60, step);
            [cell.x + cell.w * along, cell.y + cell.h / 2.0]
        }

        fn down(&mut self, step: i64, along: f32) {
            let point = self.point(step, along);
            self.send(Event::PointerDown {
                point,
                clicks: 1,
                modifiers: Modifiers::default(),
            });
        }

        fn end(&mut self) {
            self.send(Event::KeyDown {
                key: Key::End,
                modifiers: Modifiers::default(),
                repeat: false,
            });
        }

        /// The note's first step and length.
        fn note(&mut self) -> (i64, i64) {
            let note = self.roll().result()[0];
            let steps = |ticks| ticks / TICKS_PER_SIXTEENTH;
            (steps(note.start), steps(note.length))
        }

        fn notes_drawn(&self) -> Vec<Rect> {
            let mut scene = Scene::default();
            self.tree.paint(&mut scene);
            let quads = scene.items().filter_map(|(item, _)| match item {
                Primitive::Quad { rect, fill, .. }
                    if [
                        Theme::Charcoal.track_note(0, VELOCITY),
                        Theme::Charcoal.chosen_note_at(VELOCITY),
                    ]
                    .contains(fill) =>
                {
                    Some(*rect)
                }
                _ => None,
            });
            quads.collect()
        }
    }

    #[test]
    fn every_drum_has_a_named_row() {
        let rows = Rows::Drums;
        let names: Vec<_> = (0..rows.len()).map(|row| rows.name(row)).collect();
        assert_eq!(
            names,
            ["Tom", "Open hat", "Closed hat", "Clap", "Snare", "Kick"]
        );
        for place in PLACES {
            let row = rows.row(place.pitch).unwrap();
            assert_eq!(rows.pitch(row), Some(place.pitch));
            assert_eq!(rows.name(row), place.name);
        }
        assert_eq!(rows.row(60), None);
        assert_eq!((rows.pitch(6), rows.name(6)), (None, String::new()));
        let mut text = TextSystem::default();
        for name in names {
            let width = text.layout(&name, look::TINY_TEXT, None).width();
            // There are 10 points between a name and the grid.
            assert!(width + 10.0 + 12.0 <= DRUM_NAMES, "{name} is {width} wide");
        }
    }

    /// The lit rows, and what is behind the lit names.
    fn lit(long: &Long) -> [Vec<Rect>; 2] {
        let mut scene = Scene::default();
        long.tree.paint(&mut scene);
        [Theme::Charcoal.lit_row(), Theme::Charcoal.accent()].map(|color| {
            let quads = scene.items().filter_map(|(item, clip)| match item {
                Primitive::Quad { rect, fill, .. } if *fill == color => Some(rect.intersect(clip)),
                _ => None,
            });
            quads.filter(|rect| !rect.is_empty()).collect()
        })
    }

    #[test]
    fn a_played_note_lights_its_row_and_name() {
        let mut long = Long::new(0, 1);
        // The highest and lowest rows too, at the usual height and the least.
        for lowest in [false, true] {
            if lowest {
                long.send(Event::Zoom {
                    point: [400.0, 200.0],
                    amount: [1.0, 0.01],
                });
                assert_eq!(long.roll().down.scale(), LOWEST_ROW);
            }
            for pitch in [127, 0, 61, 60] {
                assert_eq!(lit(&long), [vec![], vec![]]);
                long.roll().show_pitch(pitch);
                assert!(long.roll().light(1 << pitch));
                assert!(!long.roll().light(1 << pitch), "nothing new");
                long.tree.layout(WINDOW, &mut long.text);
                let cell = long.roll().cell(WINDOW.area(), pitch, 0);
                let [rows, names] = lit(&long);
                let ([row], [name]) = (&rows[..], &names[..]) else {
                    panic!("{pitch}: {rows:?} {names:?}")
                };
                assert!((row.y - cell.y).abs() < 0.01 && (row.h - cell.h).abs() < 0.01);
                assert_eq!((row.x, row.x + row.w), (NAMES, WINDOW.w - 8.0));
                assert!(name.x >= 0.0 && name.x + name.w <= NAMES);
                // At the edge of the grid, only part of it fits beside such a low row.
                let middle = cell.y + cell.h / 2.0;
                assert!(name.y < middle && middle < name.y + name.h);
                assert!(long.roll().light(0));
            }
        }
        // Its text is on top of everything else, so that no neighbour's name covers it.
        long.roll().light(1 << 59);
        let mut scene = Scene::default();
        long.tree.paint(&mut scene);
        let items: Vec<_> = scene.items().map(|(item, _)| item).collect();
        let behind = items.iter().position(
            |item| matches!(item, Primitive::Quad { fill, .. } if *fill == Theme::Charcoal.accent()),
        );
        let behind = behind.unwrap();
        assert!(matches!(
            items[behind + 1],
            Primitive::Text { color, .. } if *color == Theme::Charcoal.on_accent()
        ));
        let names_after = items[behind + 2..].iter().filter(|item| {
            matches!(item, Primitive::Text { origin, .. } if origin[0] < NAMES && origin[1] > NUMBERS)
        });
        assert_eq!(names_after.count(), 0);
    }

    #[test]
    fn a_long_loop_starts_at_a_readable_size() {
        let mut long = Long::new(0, 1);
        let cell = long.roll().cell(WINDOW.area(), 60, 0);
        assert_eq!((cell.x, cell.w), (NAMES, 6.0));
    }

    #[test]
    fn notes_show_and_move_at_the_end_of_a_long_loop() {
        let last = BARS * 16 - 1;
        let mut long = Long::new(last, 1);
        assert_eq!(long.notes_drawn(), []);
        long.end();
        assert_eq!(long.notes_drawn().len(), 1);
        long.down(last, 0.5);
        let point = long.point(last - 20, 0.5);
        long.send(Event::PointerMove { point });
        assert_eq!(long.note(), (last - 20, 1));
        let point = long.point(last + 50, 0.5);
        long.send(Event::PointerMove { point });
        assert_eq!(long.note(), (last, 1));
    }

    #[test]
    fn a_note_longer_than_the_view_can_be_moved_and_stretched() {
        let mut long = Long::new(0, 640);
        let [drawn] = long.notes_drawn()[..] else {
            panic!("it is drawn once")
        };
        assert!(drawn.w < 1000.0, "its far end is cropped");
        long.down(10, 0.5);
        let point = long.point(30, 0.5);
        long.send(Event::PointerMove { point });
        assert_eq!(long.note(), (20, 640));
        // Past the end of the loop, one movement after another.
        for _ in 0..500 {
            let point = [5000.0, point[1]];
            long.send(Event::PointerMove { point });
        }
        assert_eq!(long.note(), (384, 640));
        long.send(Event::PointerUp { point });
        long.end();
        long.down(BARS * 16 - 1, 0.95);
        let point = long.point(BARS * 16 - 40, 0.5);
        long.send(Event::PointerMove { point });
        assert_eq!(long.note(), (384, 601));
    }

    #[test]
    fn a_note_longer_than_the_loop_does_not_crash() {
        let mut long = Long::new(0, 2000);
        long.down(3, 0.5);
        let point = long.point(9, 0.5);
        long.send(Event::PointerMove { point });
        assert_eq!(long.note(), (0, 2000));
    }

    #[test]
    fn close_lines_and_numbers_are_left_out() {
        // How many ticks apart neighbours must be, for each width of a quarter note.
        let bar = bar_start(1);
        let quarter = TICKS_PER_QUARTER;
        for (width, lines, numbers) in [
            (24.0, quarter / 4, 1),
            (23.0, quarter, 1),
            (6.0, quarter, 2),
            (5.0, bar, 2),
            (1.4, 4 * bar, 8),
            (0.3, 16 * bar, 64),
        ] {
            let mut long = Long::new(0, 1);
            let roll = long.roll();
            roll.set_length(bar_start(4096));
            roll.first_middle = None;
            roll.across.set_scale(width / quarter as f64);
            long.tree.layout(WINDOW, &mut long.text);
            let roll = long.roll();
            let shown = roll.lines(Theme::Charcoal);
            assert_eq!((shown[0].0, shown[1].0), (0, lines), "{width}");
            let bars = &roll.numbers;
            assert_eq!((bars[0].0, bars[1].0), (0, numbers), "{width}");
        }
    }
}
