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
use crate::edge_scroll;
use crate::glides::{Drawn, Glides, Offset};
use crate::movement;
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
pub use fq_ui::piano::{is_black, name};
use fq_ui::{
    Glide, accesskit,
    look::{self, Theme},
    timeline::{Axis, AxisGlide, crop},
    tree::{
        Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, Motion, PaintCtx, PointerShape,
        Pointing, Size, Widget,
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

mod actions;
mod chances;
mod chords;
mod crowding;
mod edits;
mod from_keys;
mod grow;
mod in_key;
mod keyboard;
mod lane_keys;
mod lower_lane;
mod note_drag;
mod others;
mod paint;
mod part_end;
mod row_edit;
mod row_length;
mod rows;
mod run;
mod step_drag;
mod stretch;
#[cfg(test)]
mod tests;
mod tidy;
mod used;
mod values;
mod widget;

pub use chords::ChordChange;
pub use edits::Cause;
use grow::Growth;
use keyboard::is_edit;
use lower_lane::{bend_control, loudness_text};
use note_drag::{Taken, beneath, earliest, keep_apart};
use paint::Look;
pub use paint::{grid_lines, shape_numbers};
pub use row_edit::RowChoice;
use rows::{Rows, near_pitch};
use run::Run;
pub use values::Value;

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
/// How a note that is off is drawn: how strong its inside and edge are, and how wide the edge.
pub(crate) const OFF_FILL: f32 = 0.12;
pub(crate) const OFF_BORDER: f32 = 0.6;
pub(crate) const OFF_EDGE: f32 = 1.5;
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
const LONGER: &str = "This note is longer than a step. Turn steps off to change it.";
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
    /// Chosen notes are no longer heard, or are again if all of them are off.
    SwitchOff,
    OctaveUp,
    OctaveDown,
    /// The keyboard goes to the pedal or a wheel, in the lane below the notes.
    EditLane,
    /// Chosen notes with different starts take up a step of the grid more, or less.
    StretchLonger,
    StretchShorter,
    /// Chosen notes, or all of them, move on to the key.
    ToKey,
    /// Switches "Pitch from keys" on or off.
    PitchFromKeys,
    Fit,
    /// Only in the menu while its button does not fit.
    Quantise,
    /// Opens or closes the panel. Only in the menu while its button does not fit.
    Reshape,
    /// Opens or closes the panel that chooses notes by what they are.
    Choose,
    /// Chooses every note on the keyboard's row.
    ChooseRow,
    /// The same, as well as those chosen already.
    AddRow,
    /// Plays the chosen notes and nothing else.
    PlayChosen,
    /// Shows or hides the notes of other tracks behind this part.
    ShowOthers,
    /// Goes to the part of a faint note.
    SwitchPart,
    /// The upper of two low notes that crowd each other goes up an octave.
    OpenUp,
    /// Shows or hides the marks under crowded low notes.
    MarkCrowded,
    /// Finds doubled and very short notes, to mend them if asked.
    Tidy,
    /// Something to do with the drum row that the keyboard is on.
    Row(RowChoice),
    /// Whether a click places a whole chord.
    Chords,
    /// Three, four or five notes in the next chord.
    ChordSize,
    /// Turns the next chord upside down, by one note more each time.
    ChordTurn,
    /// Whether the next chord is spread out.
    ChordSpread,
    /// Hears the next chord of the key, which the next click places.
    ChordTry,
    /// Opens the menu of the chosen chord.
    ChangeChord,
}

impl NoteAction {
    /// What is always in the menu, in its order.
    pub const ALL: [Self; 32] = [
        Self::ChooseAll,
        Self::Choose,
        Self::ChooseRow,
        Self::AddRow,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Duplicate,
        Self::Delete,
        Self::SwitchOff,
        Self::Join,
        Self::ClearMoves,
        Self::OctaveUp,
        Self::OctaveDown,
        Self::StretchLonger,
        Self::StretchShorter,
        Self::EditLane,
        Self::ToKey,
        Self::PlayChosen,
        Self::ShowOthers,
        Self::SwitchPart,
        Self::PitchFromKeys,
        Self::OpenUp,
        Self::MarkCrowded,
        Self::Tidy,
        Self::Chords,
        Self::ChordSize,
        Self::ChordTurn,
        Self::ChordSpread,
        Self::ChordTry,
        Self::ChangeChord,
        Self::Fit,
    ];
}

/// Where one clip was last being looked at.
struct View {
    rows: Rows,
    steps: bool,
    kept_rows: u128,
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
    /// The last right-click on the name of a drum row, until it is taken.
    pointed_row: Option<u8>,
    track: TrackId,
    /// The track's place in the palette.
    color: u8,
    /// The places of clips that were shown before, until another song opens.
    views: BTreeMap<(TrackId, Option<ClipId>), View>,
    /// The drum tracks that show notes, not steps, whichever clip is chosen.
    without_steps: BTreeSet<TrackId>,
    /// The other tracks that show steps, not notes.
    with_steps: BTreeSet<TrackId>,
    /// The tracks that show only the rows in use. Drum tracks never do.
    used_tracks: BTreeSet<TrackId>,
    /// The rows that show while only those in use do. One bit for each pitch. It only grows
    /// until it is chosen again, so that no row goes while the part is written.
    kept_rows: u128,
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
    /// Time and pitch, each on its way to where it has been put.
    across_glide: Option<AxisGlide>,
    down_glide: Option<AxisGlide>,
    /// What the notes do after an edit. It also says what may move.
    glides: Glides<NoteId>,
    /// Notes that were removed, fading where they were, and how much of each shows.
    removed: Vec<(Note, Offset, Glide, f32)>,
    /// What made the change that the next [`show`](Self::show) brings.
    cause: Option<Cause>,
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
    /// Whether this track shows steps.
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
    /// The notes that are left out by chance on the pass that plays.
    silent: BTreeSet<NoteId>,
    /// The drum rows with their own length, by pitch.
    row_lengths: BTreeMap<u8, i64>,
    flag_drag: Option<row_length::FlagDrag>,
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
    /// Where the playhead was when the song stopped, where it fades away.
    left_at: Option<i64>,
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
    /// How the part can be made longer, if it can.
    growth: Option<Growth>,
    /// The part repeats, so notes cannot make it longer.
    repeats: bool,
    /// The view was scrolled or zoomed out past the end of a part that can grow.
    sees_past_end: bool,
    /// What was last said about a drag and the part's length.
    growth_label: Option<String>,
    /// How fast the view scrolls under a note or a hit that is held near a side, in points a
    /// second.
    side_speed: f32,
    side_scrolled_at: Option<Instant>,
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
    /// Notes that tidying would change, to outline.
    untidy: BTreeSet<NoteId>,
    /// Notes as they were before a change that is not kept yet, to draw faintly.
    ghosts: Vec<Note>,
    /// Which low notes are too close, as the song was when the studio last looked.
    crowding: Crowding,
    /// Whether to mark them.
    marks_crowded: bool,
    /// Whether other tracks' notes show behind the part.
    show_others: bool,
    /// What other tracks play while this part does.
    behind: Vec<others::Behind>,
    /// The part of the faint note that the pointer went down on, until it goes up.
    behind_press: Option<(TrackId, ClipId)>,
    asked_part: Option<(TrackId, ClipId)>,
    /// Each key that is played gives its pitch to the chosen notes.
    from_keys: bool,
    pitching: Option<from_keys::Pitching>,
    /// Loudness that is being changed with the pointer, and what to go back to.
    loudness: Option<(velocity::Drag, Before)>,
    /// What the pedal and each wheel do, in the order of [`MoveKind::ALL`].
    lane_moves: [move_lane::Points; 3],
    /// The same for one of them, being changed with the pointer.
    lane_drag: Option<LaneDrag>,
    /// Where the keyboard is in that lane, while it works there.
    lane_place: Option<i64>,
    /// The step of a wheel's movement that it is inside.
    lane_step: Option<i64>,
    /// How many ticks a point lasts when a line is drawn.
    move_step: i64,
    /// The instrument, and its control for how far it bends notes.
    kind: String,
    bend_control: Option<(ControlId, f32)>,
    /// How far that is now, in semitones.
    bend_range: f32,
    /// A click on an empty place adds a whole chord.
    chord_mode: bool,
    shape: chords::Shape,
    chord_labels: Vec<chords::Label>,
    /// The names in the row of chords to try, and the key and size that they are for.
    row_names: Vec<TextLayout>,
    row_of: Option<(SongKey, usize)>,
    /// The names have to be made again.
    chords_stale: bool,
    /// The chord whose menu was asked for, and where.
    asked_chord: Option<(Vec<NoteId>, [f32; 2])>,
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
    /// The run of notes that is being painted, for [`DragKind::Paint`].
    run: Option<Run>,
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
    /// Paints a run of new notes.
    Paint,
    /// Makes the whole group longer or shorter, from this end, which stays.
    Stretch(Edge),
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
            pointed_row: None,
            track,
            color: 0,
            views: BTreeMap::new(),
            without_steps: BTreeSet::new(),
            with_steps: BTreeSet::new(),
            used_tracks: BTreeSet::new(),
            kept_rows: 0,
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
            across_glide: None,
            down_glide: None,
            glides: Glides::default(),
            removed: Vec::new(),
            cause: None,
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
            steps: false,
            brightens: true,
            last: (GridSize::default().ticks(), VELOCITY),
            chosen: BTreeSet::new(),
            copied: Vec::new(),
            copied_moves: Vec::new(),
            moves: BTreeMap::new(),
            silent: BTreeSet::new(),
            row_lengths: BTreeMap::new(),
            flag_drag: None,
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
            left_at: None,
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
            growth: None,
            repeats: false,
            growth_label: None,
            side_speed: 0.0,
            side_scrolled_at: None,
            sees_past_end: false,
            numbers: Vec::new(),
            shows_lane: false,
            lane_fits: false,
            lane: Lane::default(),
            lane_names: Vec::new(),
            loudness: None,
            lane_moves: Default::default(),
            lane_drag: None,
            lane_place: None,
            lane_step: None,
            move_step: 1,
            kind: String::new(),
            bend_control: None,
            bend_range: 0.0,
            chord_mode: false,
            shape: chords::Shape::default(),
            chord_labels: Vec::new(),
            row_names: Vec::new(),
            row_of: None,
            chords_stale: true,
            asked_chord: None,
            ghosts: Vec::new(),
            untidy: BTreeSet::new(),
            crowding: Crowding::default(),
            marks_crowded: true,
            show_others: false,
            behind: Vec::new(),
            behind_press: None,
            asked_part: None,
            from_keys: false,
            pitching: None,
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
        self.land();
        self.glides.clear();
        self.removed.clear();
        // Another clip's notes are just there.
        self.cause = Some(Cause::Still);
        self.lane_place = None;
        self.sees_past_end = false;
        let new = View {
            rows: self.rows,
            steps: self.steps,
            kept_rows: 0,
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
            kept_rows: std::mem::replace(&mut self.kept_rows, new.kept_rows),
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
        let steps = self.wants_steps();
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
        let others = self.show_others;
        let motion = self.glides.motion();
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
        self.show_others = others;
        self.glides.set_motion(motion);
        self.set_grid(grid);
        self.auto = auto;
        (self.keep_in_key, self.only_key) = in_key;
        self.show(song);
    }

    /// Shows the song as it is now.
    pub fn show(&mut self, song: &Song) {
        self.chords_stale = true;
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
        // The instrument, and so the rows, may have changed.
        let steps = self.wants_steps();
        if steps != self.steps {
            self.steps = steps;
            if self.is_drums() {
                self.down = self.rows.axis(steps);
            }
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
        let row_lengths = clip.map_or_else(BTreeMap::new, |clip| clip.row_lengths().clone());
        let rows_changed = self.row_lengths != row_lengths;
        self.row_lengths = row_lengths;
        if (&self.notes, self.length, &self.lane_moves) != (&notes, length, &moves) || rows_changed {
            // What it would do may no longer be right.
            self.cancel_drag();
        }
        self.follow_edit(&notes);
        (self.notes, self.lane_moves) = (notes, moves);
        let moving = clip.into_iter().flat_map(Clip::moving_notes);
        self.moves = moving.map(|(id, moves)| (id, Arc::clone(moves))).collect();
        self.heard_starts.clear();
        if let Some(clip) = clip.filter(|clip| clip.timing().is_some()) {
            // Notes that are off are not among those that are heard.
            let played: BTreeMap<_, _> = self.notes.iter().copied().collect();
            let pairs = clip.heard_notes().into_iter();
            let starts = pairs.filter_map(|(id, heard)| {
                let note = played.get(&id)?;
                Some((id, (note.start, heard.start)))
            });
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
        // Rows in use are those of notes within the part, so its length is needed first.
        // `set_length` does the rest of the work for a new one, further down.
        let old_length = std::mem::replace(&mut self.length, length);
        self.show_pitched_rows();
        self.length = old_length;
        self.behind = match self.clip {
            Some(clip) if self.show_others => others::behind(song, self.track, clip, length),
            _ => Vec::new(),
        };
        let has_row = |(_, note): &&(NoteId, Note)| self.rows.row(note.pitch).is_some();
        self.hidden = self.notes.len() - self.notes.iter().filter(has_row).count();
        self.new_id = song.new_note_id();
        // Without a clip there is no room for notes.
        self.spare = self.clip.map_or(0, |id| song.room_in(id));
        self.resizable = clip.is_some_and(|clip| part_length::can_change(clip.times()));
        self.spare_moves = self.clip.map_or(0, |id| song.spare_note_moves(id));
        self.growth = self.clip.and_then(|id| Growth::of(song, self.track, id));
        self.repeats = clip.is_some_and(|clip| clip.times().length > clip.times().loop_length);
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

    /// Whether the track shows steps to click.
    pub fn shows_steps(&self) -> bool {
        self.steps
    }

    /// Drums start with steps, and the others with notes.
    fn wants_steps(&self) -> bool {
        if self.is_drums() {
            !self.without_steps.contains(&self.track)
        } else {
            self.with_steps.contains(&self.track)
        }
    }

    /// Shows steps on this track, or notes. Never changes the song.
    pub fn show_steps(&mut self, steps: bool) {
        if steps == self.steps {
            return;
        }
        self.cancel_drag();
        self.steps = steps;
        if self.is_drums() {
            if steps {
                self.without_steps.remove(&self.track);
            } else {
                self.without_steps.insert(self.track);
            }
            self.down = self.rows.axis(steps);
        } else if steps {
            self.with_steps.insert(self.track);
            // Or the boxes would be too narrow to click.
            let width = steps::FIRST_WIDTH / self.grid.ticks() as f64;
            if !self.across.visible().is_empty() && self.across.scale() < width {
                self.across.set_scale(width);
                self.moved(true, false);
            }
        } else {
            self.with_steps.remove(&self.track);
        }
    }

    /// How many notes on this track have no row.
    pub fn hidden(&self) -> usize {
        self.hidden
    }

    /// The commands that put these notes in the clip.
    fn place_notes(&self, placed: &[(NoteId, Note)]) -> Vec<Command> {
        let Some(clip) = self.clip else {
            return Vec::new();
        };
        // Only a note that is new there makes the part longer. One that already ran past
        // the end can change in other ways.
        let end = placed.iter().filter(|(id, note)| {
            let old = self.notes.iter().find(|(other, _)| other == id);
            old.is_none_or(|(_, old)| note.end() > old.end())
        });
        let end = end.map(|(_, note)| note.end()).max();
        let length = self.grown(end.unwrap_or(0));
        let mut commands = self.growth_to(length);
        commands.extend(note_edits::place(clip, &self.notes, length, placed));
        commands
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
        // The keyboard can be just past the end, to add a note there.
        self.tick = self.tick.min(self.last_add_line());
        if self.tick >= length || self.sees_past_end {
            self.see_past_end();
        }
    }

    /// The last line that a note can be added on.
    fn last_add_line(&self) -> i64 {
        self.grid.before(self.add_end() - 1).max(0)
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
        if self.is_drums() && self.lane.control().is_some() {
            Lane::Loudness
        } else {
            self.lane
        }
    }

    pub fn choose_lane(&mut self, lane: Lane) {
        if lane != self.lane {
            self.cancel_drag();
            self.lane_place = None;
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
        let held = self.end_drag.is_some() || self.drag.is_some() || self.step_drag.is_some();
        let first = self.first_middle.filter(|_| !held);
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
        self.reveal(self.pitch, self.tick..self.grid.after(self.tick));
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
        let mut zoomed = self.across.zoom(by, around);
        if !zoomed && by < 1.0 {
            self.see_past_end();
            zoomed = self.across.zoom(by, around);
        }
        self.moved(zoomed, false);
    }

    /// What may move by itself.
    pub fn set_motion(&mut self, motion: Motion) {
        self.glides.set_motion(motion);
        if motion != Motion::Full {
            self.land();
        }
        if motion == Motion::Off {
            self.removed.clear();
        }
    }

    /// Says what makes the change that the next [`show`](Self::show) brings, which decides
    /// how its notes move. Without this, removed notes fade and the rest is just there.
    pub fn expect(&mut self, cause: Cause) {
        self.cause = Some(cause);
    }

    /// Ends a glide of the view where it was going.
    fn land(&mut self) {
        if let Some(glide) = self.across_glide.take() {
            self.across = glide.goal().clone();
        }
        if let Some(glide) = self.down_glide.take() {
            self.down = glide.goal().clone();
        }
    }

    /// Takes the view on, unless something is held, which must not slide from under the
    /// pointer. Returns whether it moved.
    fn follow_view(&mut self, now: Instant) -> bool {
        if self.pressed || self.is_dragging() {
            (self.across_glide, self.down_glide) = (None, None);
        }
        let mut moved = false;
        for (glide, axis) in [
            (&mut self.across_glide, &mut self.across),
            (&mut self.down_glide, &mut self.down),
        ] {
            if let Some(going) = glide {
                moved = true;
                if going.follow(axis, now) {
                    *glide = None;
                }
            }
        }
        moved
    }

    /// Fits the clip across, with rows of the usual height.
    fn fit(&mut self) {
        let before = [self.across.clone(), self.down.clone()];
        self.sees_past_end = false;
        self.across.set_content(self.length as f64);
        let across = self.across.fit();
        let old = self.down.clone();
        let seen = self.down.visible();
        let middle = self.down.place((seen.start + seen.end) / 2.0) as f32;
        self.down.zoom((ROW / self.down.scale()) as f32, middle);
        // The zoom was rounded.
        self.down.set_scale(ROW);
        let down = self.down != old;
        self.moved(across, down);
        if self.glides.motion() == Motion::Full {
            self.across_glide = AxisGlide::new(&before[0], &mut self.across, movement::FIT);
            self.down_glide = AxisGlide::new(&before[1], &mut self.down, movement::FIT);
        }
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

    /// Whether notes are being dragged, or a box around them. Until that ends, the song does
    /// not change.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
            || self.end_drag.is_some()
            || self.step_drag.is_some()
            || self.choice_box.is_some()
            || self.loudness.is_some()
            || self.lane_drag.is_some()
            || self.flag_drag.is_some()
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
        self.behind_press = None;
        if self.flag_drag.take().is_some() {
            return true;
        }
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
            self.end_growth(true);
            self.go_back(step.before);
            return true;
        }
        let Some(drag) = self.drag.take() else {
            return false;
        };
        self.end_growth(true);
        self.go_back(drag.before);
        true
    }

    fn go_back(&mut self, before: Before) {
        (self.pitch, self.tick, self.chosen) = (before.pitch, before.tick, before.chosen);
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
        self.left_at = match position {
            Some(_) => None,
            None => old.or(self.left_at),
        };
        let aim = self.across_glide.as_ref().map(AxisGlide::goal);
        let mut aim = aim.unwrap_or(&self.across).clone();
        let turned =
            self.following && !self.pressed && position.is_some_and(|at| aim.turn_page(at as f64));
        if turned {
            self.first_middle = None;
            let before = std::mem::replace(&mut self.across, aim);
            if self.glides.motion() == Motion::Full {
                self.across_glide = AxisGlide::new(&before, &mut self.across, movement::TURN);
            }
        }
        let glided = self.follow_view(now) | self.follow_glides(now);
        turned || glided || faded || old != position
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

    #[cfg(test)]
    pub fn across(&self) -> &Axis {
        &self.across
    }

    /// Whether notes still fade.
    pub fn is_fading(&self) -> bool {
        self.playing.is_moving()
            || self.across_glide.is_some()
            || self.down_glide.is_some()
            || self.glides.is_moving()
            || !self.removed.is_empty()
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

    /// Plays a note of the clip, unless it is switched off.
    fn hear_of(&mut self, id: NoteId, note: Note) {
        if self.is_on(id) {
            self.hear(note);
        }
    }

    /// Whether a note is heard. A new one is.
    fn is_on(&self, id: NoteId) -> bool {
        self.moves.get(&id).is_none_or(|moves| moves.is_on())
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
        let end = self.grid.after(self.tick);
        let here = self.reachable().filter(|(_, note)| {
            let reaches = note.end() > self.tick;
            let starts = note.start >= self.tick;
            let belongs = if self.is_drums() { starts } else { reaches };
            note.pitch == self.pitch && note.start < end && belongs
        });
        here.min_by_key(|(_, note)| note.start).copied()
    }

    /// The row to name because the pointer is there. While a note is dragged, that is the row
    /// it would land on. Drums always have their names.
    fn pointed_row(&self, size: Size) -> Option<usize> {
        if self.is_drums() {
            return None;
        }
        let moved = self.drag.as_ref();
        if let Some(drag) = moved.filter(|drag| !matches!(drag.kind, DragKind::Stretch(_))) {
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
            let is_empty = is_empty && self.covering(pitch, step).is_none();
            let shows = is_empty && !self.pressed && self.spare > 0;
            return shows.then(|| self.new_hit(pitch, step));
        }
        let shows = self.draws && !self.pressed;
        let target = self.target(size, self.pointer, false).filter(|_| shows);
        let new = target.filter(|target| target.kind == DragKind::Draw);
        new.map(|target| target.note)
    }

    /// How loud a note would be, if a drag is changing that.
    fn new_velocity(&self, id: NoteId) -> Option<u8> {
        let step = self.step_drag.as_ref();
        if let Some(velocity) = step.and_then(|step| step.velocities.get(&id)) {
            return Some(*velocity);
        }
        let drag = &self.loudness.as_ref()?.0;
        let loudness = drag.scale == velocity::Scale::Loudness;
        loudness.then(|| drag.value(id)).flatten()
    }

    /// Presses a scroll bar, or beside one, if there is one here.
    fn press_bar(&mut self, roll: Rect, [x, y]: [f32; 2], keeps: bool) {
        let (grid, below) = (self.grid(roll), self.lane_area(roll).h);
        let (x, y) = (x - grid.x, y - grid.y);
        // Beside the bar, move by one view.
        let page = |axis: &mut Axis, at: f32, view: f32| match axis.bar() {
            Some((start, _)) if at < start => Err(axis.scroll_by(-view)),
            Some((start, length)) if at >= start + length => Err(axis.scroll_by(view)),
            Some((start, _)) => Ok(at - start),
            None => Err(false),
        };
        if x < 0.0 && (0.0..grid.h).contains(&y) {
            let row = self.down.at(y).floor();
            let pitch = self.rows.pitch(row.max(0.0) as usize);
            if let Some(pitch) = pitch {
                self.choose_row(pitch, keeps);
            }
        } else if y >= grid.h + below && (0.0..grid.w).contains(&x) {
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

    /// The pointer's shape while something in the roll is held.
    fn held_shape(&self) -> PointerShape {
        use move_lane::{Drag, Part};
        if self.end_drag.is_some() {
            PointerShape::Sideways
        } else if let Some(drag) = &self.drag {
            match drag.kind {
                DragKind::Start | DragKind::End | DragKind::Stretch(_) => PointerShape::Sideways,
                DragKind::Move => PointerShape::Grabbing,
                DragKind::Draw | DragKind::Paint => PointerShape::Cross,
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
}
