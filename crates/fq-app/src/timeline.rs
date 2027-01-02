//! The song along a line of time: a ruler, the clips of each track, the cursor and the loop.
//!
//! The ruler and every row look at one [`Timeline`], so that they scroll and zoom together.
//! It never changes the song. It shows what the studio tells it to, and collects what people
//! ask for.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use fq_gfx::{Color, Rect, Scene, TextLayout, TextSystem};
use fq_media::Overview;
use fq_model::{Clip, ClipId, ClipTimes, LoopRange, Song, Track, TrackId};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, Tempo, bar_start, grid::GridSize};
use fq_ui::{
    accesskit,
    lanes::{self, Lane, Look, Mark, Shade},
    look::{self, Theme},
    timeline::{Axis, AxisGlide},
    tree::{
        Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, Motion, PaintCtx, PointerShape,
        Pointing, Size, Widget,
    },
};

use crate::edge_scroll;
use crate::loudness::{Line, Loudness, STEP};
use crate::playing::{Head, Playing};
use crate::{
    clip_drag::{self, Part},
    mixer::is_heard,
    movement,
    piano_roll::{KEY_ZOOM, grid_lines, shape_numbers},
    row_height::{Height, Heights},
    song_area::MUTED,
};

/// The height of the ruler.
pub const RULER: f32 = 24.0;
/// The part of the ruler for the numbers. The loop is below them.
const NUMBERS: f32 = 14.0;
/// How wide a mark's flag is.
const FLAG: f32 = 7.0;
const LOOP: f32 = 7.0;
const LOOP_RADIUS: f32 = 2.0;
/// How strong the loop's colour is while it is off.
const LOOP_OFF: f32 = 0.35;
/// The least that shows when a song opens.
const LEAST_BARS: i64 = 8;
/// How far past the end of the song or the loop people can scroll.
const BARS_AFTER: i64 = 8;
/// Far enough out for the longest song to fit.
const SMALLEST_TICK: f64 = 1e-9;
/// How wide a sixteenth can be.
const WIDEST_SIXTEENTH: f64 = 64.0;
/// Lines of the grid are at least this far apart.
const LINE_GAP: f64 = 12.0;
/// How far inside an end of the loop that end can be held, and how far across in all.
const EDGE: f64 = 8.0;
const LEAST_EDGE: f64 = 6.0;
/// How far the pointer moves before it drags. Less is a click.
const SLACK: f32 = 4.0;
/// How much of a clip that would be trimmed shows through.
const COVERED: f32 = 0.65;
/// How much of its colour a clip keeps while the song plays and it is not playing.
const RESTING_CLIP: f32 = 0.8;
// What moves by itself.
const LEAVING: u8 = 0;
const LOOPING: u8 = 1;
/// The first of the numbers for muted tracks.
const HUSH: u8 = 2;
/// The thickness of the cursor, the playhead and the edge of the chosen clip.
const CURSOR: f32 = 1.0;
const PLAYHEAD: f32 = 1.5;
const CHOSEN_EDGE: f32 = 1.5;
/// A clip of sound that is narrower than this has no name on it.
const LEAST_NAMED: f32 = 50.0;
/// Between the name of a clip of sound and its edges.
const NAME_LEFT: f32 = 6.0;
const NAME_TOP: f32 = 2.0;
/// The dashes around a clip whose sound cannot be played.
const DASH: f32 = 4.0;
/// Notes that are close in pitch are not spread over the whole height of a clip.
const LEAST_PITCHES: u8 = 12;

/// What someone asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    /// Move the cursor here. With `choose`, also choose the clip there.
    Cursor {
        at: i64,
        choose: bool,
    },
    /// Choose a clip. With `open`, also give its notes the room and the keyboard.
    Clip {
        id: ClipId,
        open: bool,
    },
    /// Do that with the chosen one.
    Open,
    /// Go to the track this many places down, at the same time.
    Step(isize),
    Loop(LoopRange),
    /// Put a clip here, and trim what is beneath. Without an id, a new empty one.
    Place {
        id: Option<ClipId>,
        track: TrackId,
        times: ClipTimes,
    },
    Remove(Vec<ClipId>),
    /// Choose these clips. The first is the one whose notes show.
    Select {
        primary: Option<ClipId>,
        others: Vec<ClipId>,
    },
    /// Move clips together, or with `copy` leave them and put copies there.
    Group {
        moves: Vec<(ClipId, TrackId, ClipTimes)>,
        copy: bool,
    },
    /// Give the timeline the keyboard.
    Focus,
    /// The flag of the mark at this place was pressed.
    Mark(usize),
    /// A right-click on a clip of a track, or on an empty part of it.
    MenuOn {
        clip: Option<ClipId>,
        track: TrackId,
        at: i64,
    },
}

pub type Shared = Rc<RefCell<Timeline>>;

/// Further up or down than any row can be from another.
const ANY_ROW: f32 = 10_000.0;

mod clip_movement;
pub use clip_movement::Origin;

/// What the ruler and the rows show.
pub struct Timeline {
    across: Axis,
    /// The width that the view was last fitted to.
    width: f32,
    /// The whole song shows, until the user moves the view.
    whole: bool,
    /// Whether the view keeps up with the playhead.
    following: bool,
    /// The cursor was moved while the song plays. Until the playhead gets there, the view
    /// stays with the cursor.
    jumping: bool,
    rows: Vec<Row>,
    /// The place of the chosen track.
    row: usize,
    chosen: Option<ClipId>,
    /// Where the song ends.
    end: i64,
    loop_range: LoopRange,
    cursor: i64,
    /// Where the cursor was last put, which can be far past the end of the song. The view
    /// reaches there until the song gets shorter.
    reach: i64,
    playhead: Option<i64>,
    /// Where the playhead was when the song stopped, where it fades away.
    left_at: Option<i64>,
    /// Which clips are heard, and how far the others have stepped back.
    playing: Playing<ClipId>,
    /// The view on its way to where it has been put.
    view_glide: Option<AxisGlide>,
    /// What may move by itself. Nothing, until the window says.
    motion: Motion,
    /// What clips do after an edit.
    clips: clip_movement::Clips,
    head: Head,
    /// How loud each track is, and was.
    loudness: Loudness,
    drag: Option<Drag>,
    clip_drag: Option<ClipDrag>,
    /// The last press was on an empty place, or a key left the cursor there, so keys act there
    /// and not on the chosen clip.
    pointed_empty: bool,
    /// When the view last scrolled during a drag.
    scrolled_at: Option<Instant>,
    /// The tracks that are soloed.
    solo: BTreeSet<TrackId>,
    /// Where each mark is, and whether it is ticked off.
    marks: Vec<(i64, bool)>,
    /// The tracks that are left out of the list.
    hidden: BTreeSet<TrackId>,
    /// Clips that are chosen besides the one whose notes show.
    others: BTreeSet<ClipId>,
    /// Where Shift and the arrows started, and where they are now, as a place and a row.
    range: Option<[(i64, usize); 2]>,
    /// A box that is being drawn to choose clips.
    box_drag: Option<BoxDrag>,
    asked: Vec<Asked>,
    /// The numbers of the bars in sight, with each bar counted from 0.
    numbers: Vec<(i64, TextLayout)>,
    /// What is known of each sound file in the song, by its name in `media/`.
    files: BTreeMap<String, FileState>,
    /// The names that are drawn on clips of sound, by what they say.
    names: BTreeMap<String, TextLayout>,
    /// The height that the rows have to fill.
    pub height: f32,
    /// The tracks whose rows are folded or tall.
    heights: Heights,
    /// Room above the first row and below the last, which is left when rows change height
    /// so that the one that was clicked does not move.
    above: f32,
    below: f32,
}

/// What is known of a sound file on the timeline.
#[derive(Clone, Debug)]
pub enum FileState {
    /// It is still being read.
    Reading,
    Ready(Arc<Overview>),
    Missing,
    Damaged,
}

impl FileState {
    /// What a clip says after its name.
    fn word(&self) -> Option<&'static str> {
        match self {
            Self::Reading => Some("Reading…"),
            Self::Ready(_) => None,
            Self::Missing => Some("Missing"),
            Self::Damaged => Some("Damaged"),
        }
    }
}

/// What a clip of sound plays.
struct Sounded {
    file: String,
    name: String,
    /// The first sample that it plays, and how many of the file's samples pass in a tick.
    from: u64,
    per_tick: f64,
}

/// The clips of one track.
struct Row {
    track: TrackId,
    lane: Lane,
    /// One for each clip in the lane.
    ids: Vec<ClipId>,
    /// One for each clip of a track of sound, and none for a track of notes.
    sounds: Vec<Sounded>,
    /// Whether it holds sound.
    is_sound: bool,
    times: Vec<ClipTimes>,
    color: u8,
    muted: bool,
    /// How tall it is, in points.
    height: f32,
}

/// The loop, while someone drags it. The song has not changed yet.
struct Drag {
    part: Part,
    /// The loop when the drag began, and if the button were released now.
    old: LoopRange,
    now: LoopRange,
    /// Where it was held.
    tick: f64,
    x: f32,
    /// Where the pointer is.
    point: f32,
    /// The pointer has moved far enough that this is not a click.
    moved: bool,
    /// Command is held.
    free: bool,
}

/// A clip, or a new one, while someone drags it. The song has not changed yet.
struct ClipDrag {
    /// `None` while a new clip is drawn.
    id: Option<ClipId>,
    part: Part,
    /// The rows where it began, and where it is now.
    from: usize,
    row: usize,
    /// Its times when the drag began, and if the button were released now.
    old: ClipTimes,
    now: ClipTimes,
    /// Where it was held.
    tick: f64,
    at: [f32; 2],
    /// Where the pointer is, measured from the row that was pressed.
    point: [f32; 2],
    moved: bool,
    free: bool,
    /// The other chosen clips, which move along, with their rows.
    with: Vec<(ClipId, usize, ClipTimes)>,
    /// Option is held, so copies are moved.
    copy: bool,
    /// Without a move, only this one stays chosen.
    alone_on_click: bool,
}

/// The corners of a box, as a place in ticks and a row.
struct BoxDrag {
    from: (i64, usize),
    to: (i64, usize),
    /// What was chosen before a box that starts again, for Escape. `None` for one that adds
    /// to the choice.
    before: Option<(BTreeSet<ClipId>, bool)>,
}

impl Timeline {
    pub fn new() -> Self {
        let widest = WIDEST_SIXTEENTH / TICKS_PER_SIXTEENTH as f64;
        let mut timeline = Self {
            across: Axis::new(0.0, SMALLEST_TICK..=widest),
            width: 0.0,
            whole: true,
            following: false,
            jumping: false,
            rows: Vec::new(),
            row: 0,
            chosen: None,
            end: 0,
            loop_range: Song::default().loop_range(),
            cursor: 0,
            reach: 0,
            playhead: None,
            left_at: None,
            playing: Playing::default(),
            view_glide: None,
            motion: Motion::Off,
            clips: clip_movement::Clips::default(),
            head: Head::default(),
            loudness: Loudness::default(),
            drag: None,
            clip_drag: None,
            pointed_empty: false,
            scrolled_at: None,
            others: BTreeSet::new(),
            solo: BTreeSet::new(),
            hidden: BTreeSet::new(),
            marks: Vec::new(),
            range: None,
            box_drag: None,
            asked: Vec::new(),
            numbers: Vec::new(),
            files: BTreeMap::new(),
            names: BTreeMap::new(),
            height: 0.0,
            heights: Heights::new(),
            above: 0.0,
            below: 0.0,
        };
        timeline.set_content();
        timeline
    }

    /// The tracks that are heard instead of all. It takes effect at the next
    /// [`show`](Self::show).
    pub fn set_solo(&mut self, solo: &BTreeSet<TrackId>) {
        self.solo.clone_from(solo);
    }

    /// The tracks whose rows are left out. Their height is nothing.
    pub fn set_hidden(&mut self, hidden: &BTreeSet<TrackId>) {
        if self.hidden == *hidden {
            return;
        }
        self.hidden.clone_from(hidden);
        (self.above, self.below) = (0.0, 0.0);
        let heights = std::mem::take(&mut self.heights);
        self.set_heights(heights);
    }

    /// The places of the rows that are not left out, from the top.
    fn shown(&self) -> Vec<usize> {
        let rows = self.rows.iter().enumerate();
        let shown = rows.filter(|(_, row)| row.height > 0.0);
        shown.map(|(place, _)| place).collect()
    }

    /// How many rows below `from` the row `to` is, counting only those that show.
    fn rows_between(&self, from: usize, to: usize) -> isize {
        let shown = self.shown();
        let rank = |place: usize| shown.partition_point(|other| *other < place) as isize;
        rank(to) - rank(from)
    }

    /// The row this many shown rows below one, or the furthest that there is that way.
    fn row_from(&self, place: usize, by: isize) -> usize {
        let shown = self.shown();
        let rank = shown.partition_point(|other| *other < place);
        let rank = rank
            .saturating_add_signed(by)
            .min(shown.len().saturating_sub(1));
        shown.get(rank).copied().unwrap_or(place)
    }

    pub fn heights(&self) -> &Heights {
        &self.heights
    }

    /// Which rows are folded or tall, from now on.
    pub fn set_heights(&mut self, heights: Heights) {
        self.heights = heights;
        for row in &mut self.rows {
            let height = self.heights.get(&row.track).copied();
            row.height = height.unwrap_or_default().points();
            if self.hidden.contains(&row.track) {
                row.height = 0.0;
            }
        }
    }

    /// Which rows are folded or tall, keeping the top of the row at `anchor` where it is
    /// in a list that is scrolled this far. Returns how far to scroll it.
    pub fn change_heights(&mut self, heights: Heights, anchor: usize, scroll: f32) -> f32 {
        let seen = self.span(anchor).0 - scroll;
        self.above = 0.0;
        self.set_heights(heights);
        let scroll = self.span(anchor).0 - seen;
        self.above = (-scroll).max(0.0);
        self.below = scroll.max(0.0);
        self.below
    }

    /// The room below the last row, if any was left.
    pub fn below(&self) -> f32 {
        self.below
    }

    /// Gives up room that was left, as the list is scrolled this far down. Returns whether
    /// scrolling down closed some above the first row, which has then used the scroll.
    pub fn close_room(&mut self, down: f32) -> bool {
        self.below = (self.below + down.min(0.0)).max(0.0);
        let closed = down.clamp(0.0, self.above);
        self.above -= closed;
        closed > 0.0
    }

    /// The top of a track's row, measured from where the first one usually is, and its height. Past
    /// the last track is where a new one would go.
    pub fn span(&self, place: usize) -> (f32, f32) {
        let above = self.rows.iter().take(place);
        let top = self.above + above.map(|row| row.height).sum::<f32>();
        let row = self.rows.get(place);
        (top, row.map_or(Height::Normal.points(), |row| row.height))
    }

    /// The place of the row at this height, measured from the top of the first, or the
    /// number of tracks below them all.
    pub fn place_at(&self, y: f32) -> usize {
        let mut bottom = self.above;
        let place = self.rows.iter().position(|row| {
            bottom += row.height;
            row.height > 0.0 && y < bottom
        });
        place.unwrap_or(self.rows.len())
    }

    /// Shows the song as it is now.
    pub fn show(&mut self, song: &Song, track: TrackId, clip: Option<ClipId>) {
        if self.rows.len() != song.tracks().count() {
            (self.above, self.below) = (0.0, 0.0);
        }
        self.loudness.show(song);
        if self.loop_range != song.loop_range() {
            // What a drag would do may no longer be right.
            self.drag = None;
        }
        self.rows = song
            .tracks()
            .map(|(id, track)| {
                let faint = !is_heard(&self.solo, id, track.info());
                Row::new(id, track, faint, song.tempo())
            })
            .collect();
        let heights = std::mem::take(&mut self.heights);
        self.set_heights(heights);
        self.row = song.tracks().position(|(id, _)| id == track).unwrap_or(0);
        if self.chosen != clip {
            self.pointed_empty = false;
            // Something else chose it, so it is chosen alone.
            self.others.clear();
            self.range = None;
        }
        self.chosen = clip;
        let rows = &self.rows;
        self.others.retain(|id| {
            let mut shown = rows.iter().filter(|row| row.height > 0.0);
            Some(*id) != clip && shown.any(|row| row.ids.contains(id))
        });
        if self
            .clip_drag
            .as_ref()
            .is_some_and(|drag| !self.still_holds(drag))
        {
            self.clip_drag = None;
        }
        // Undo can make the song much shorter, and the cursor must not be left far out.
        if song.end() < self.end {
            self.reach = 0;
        }
        self.marks = song.marks().iter().map(|m| (m.at, m.done)).collect();
        self.end = song.end();
        self.loop_range = song.loop_range();
        self.set_content();
        self.cursor = self.cursor.min(self.content());
        self.bring_out_copies();
    }

    /// What is known of each sound file in the song. Call it before [`show`](Self::show).
    pub fn set_files(&mut self, files: BTreeMap<String, FileState>) {
        self.files = files;
    }

    /// The grid line at or before a point this far into the timeline.
    pub fn line_before(&self, x: f32) -> i64 {
        let tick = self.across.at(x).floor() as i64;
        let tick = tick.clamp(0, Song::LONGEST - ClipTimes::SHORTEST);
        self.grid().before(tick)
    }

    /// How far into the timeline a tick is drawn.
    pub fn place(&self, tick: i64) -> f32 {
        self.across.place(tick as f64) as f32
    }

    /// Starts again at the beginning of another song. Show it afterwards.
    pub fn restart(&mut self) {
        self.loudness.clear();
        (self.above, self.below) = (0.0, 0.0);
        self.cursor = 0;
        self.reach = 0;
        self.drag = None;
        self.clip_drag = None;
        self.pointed_empty = false;
        self.others.clear();
        self.range = None;
        self.box_drag = None;
        self.asked.clear();
        self.following = false;
        self.jumping = false;
        self.whole = true;
        self.left_at = None;
        self.view_glide = None;
        self.clips.clear();
        // This fits it in the next layout, when its length is known.
        self.width = 0.0;
    }

    /// Takes what people have asked for since the last call.
    pub fn take_asked(&mut self) -> Vec<Asked> {
        std::mem::take(&mut self.asked)
    }

    pub fn cursor(&self) -> i64 {
        self.cursor
    }

    /// Moves the cursor, and scrolls just far enough to show it.
    pub fn set_cursor(&mut self, at: i64) {
        self.cursor = at;
        self.reach = at;
        self.set_content();
        self.jumping = self.playhead.is_some();
        let at = at as f64;
        if self.across.show(at..at) {
            self.whole = false;
        }
    }

    /// Scrolls just far enough to show this.
    pub fn reveal(&mut self, ticks: std::ops::Range<i64>) {
        if self.across.show(ticks.start as f64..ticks.end as f64) {
            self.whole = false;
        }
    }

    /// Keeps the playhead in sight from now on, until the user moves the view.
    pub fn follow(&mut self) {
        self.following = true;
        self.jumping = false;
    }

    /// What may move by itself.
    pub fn set_motion(&mut self, motion: Motion) {
        self.motion = motion;
        self.clips.set_motion(motion);
        if motion != Motion::Full {
            self.land();
        }
    }

    /// Ends a glide of the view where it was going.
    fn land(&mut self) {
        if let Some(glide) = self.view_glide.take() {
            self.across = glide.goal().clone();
        }
    }

    /// Where the view is going, or where it is.
    fn aim(&self) -> &Axis {
        self.view_glide
            .as_ref()
            .map_or(&self.across, AxisGlide::goal)
    }

    /// Takes the view on, unless something is held, which must not slide from under the
    /// pointer. Returns whether it moved.
    fn follow_view(&mut self, now: Instant) -> bool {
        if self.is_dragging() {
            self.view_glide = None;
        }
        let Some(glide) = &mut self.view_glide else {
            return false;
        };
        if glide.follow(&mut self.across, now) {
            self.view_glide = None;
        }
        true
    }

    /// Moves the playhead to a position in ticks, and the view with it. Returns whether
    /// anything changed.
    pub fn set_playhead(&mut self, position: Option<i64>, now: Instant) -> bool {
        let faded = self.follow_heard(position, now);
        let old = std::mem::replace(&mut self.playhead, position);
        self.left_at = match position {
            Some(_) => None,
            None => old.or(self.left_at),
        };
        if position.is_some_and(|at| at > self.end) {
            self.set_content();
        }
        let seen = self.across.visible();
        // For a moment after a jump, this is still where the song was before it. The cursor can
        // be at the very edge, so the song may be out of sight again by the time it is there.
        let landed = self.cursor..self.cursor + TICKS_PER_QUARTER;
        let arrived = |at| seen.contains(&(at as f64)) || landed.contains(&at);
        self.jumping &= position.is_some_and(|at| !arrived(at));
        let mut aim = self.aim().clone();
        let turned = self.following
            && !self.jumping
            && self.drag.is_none()
            && position.is_some_and(|at| aim.turn_page(at as f64));
        self.whole &= !turned;
        if turned {
            let before = std::mem::replace(&mut self.across, aim);
            if self.motion == Motion::Full {
                self.view_glide = AxisGlide::new(&before, &mut self.across, movement::TURN);
            }
        }
        let glided = self.follow_view(now) | self.follow_clips(now);
        turned || glided || faded || old != position
    }

    /// Fades the clips by which of them the playhead is in. Returns whether anything changed.
    fn follow_heard(&mut self, position: Option<i64>, now: Instant) -> bool {
        let reach = self.head.advance(position);
        let heard = position.map(|_| {
            let Some(reach) = reach else {
                return BTreeSet::new();
            };
            let rows = self.rows.iter().filter(|row| self.is_heard(row));
            let clips = rows.flat_map(|row| row.ids.iter().zip(&row.times));
            let heard = clips.filter(|(_, times)| reach.hears(times.start, times.end()));
            heard.map(|(id, _)| *id).collect()
        });
        self.playing.follow(heard.as_ref(), now)
    }

    /// Whether this track can be heard, with the mutes and solos as they are.
    fn is_heard(&self, row: &Row) -> bool {
        if self.solo.is_empty() {
            !row.muted
        } else {
            self.solo.contains(&row.track)
        }
    }

    /// Takes in how loud each track has been since the last call. See
    /// [`Loudness::follow`].
    pub fn follow_loudness(
        &mut self,
        song: &Song,
        levels: &[(TrackId, f32)],
        heard: impl Fn(TrackId) -> bool,
        position: Option<i64>,
        now: Instant,
    ) -> bool {
        self.loudness.follow(song, levels, heard, position, now)
    }

    /// Says that recording has just changed this clip. Call it before the next
    /// [`show`](Self::show).
    pub fn recorded(&mut self, song: &Song, clip: ClipId) {
        self.loudness.recorded(song, clip);
    }

    /// The shape of a clip as it is drawn now, if it has one that still fits.
    #[cfg(test)]
    pub fn shape_of(&self, clip: ClipId) -> Option<Vec<u8>> {
        self.loudness
            .fits(clip)
            .map(|shape| shape.levels().to_vec())
    }

    /// How the line beside the track at this place looks.
    pub fn line(&self, place: usize) -> Option<Line> {
        self.rows
            .get(place)
            .map(|row| self.loudness.line(row.track))
    }

    /// The shape of loudness to draw behind a clip's notes.
    fn shade(&self, theme: Theme, row: &Row, id: ClipId, hush: f32) -> Option<Shade<'_>> {
        let (shape, left) = self.loudness.shape(id)?;
        // It fades with its clip, when that is not playing or its track is not heard.
        let rests = if self.is_heard(row) {
            self.playing.strength(id, look::RESTING_LOUDNESS)
        } else {
            1.0
        };
        let muted = 1.0 - (1.0 - MUTED) * hush;
        Some(Shade {
            levels: shape.levels(),
            step: STEP,
            color: theme.loudness(row.color).with_opacity(rests * left * muted),
        })
    }

    /// Whether to change colours at once, without fading.
    pub fn set_at_once(&mut self, at_once: bool) {
        self.playing.set_at_once(at_once);
        self.loudness.set_at_once(at_once);
    }

    /// Whether clips still fade, or a line still falls.
    pub fn is_fading(&self) -> bool {
        self.playing.is_moving()
            || self.loudness.is_moving()
            || self.view_glide.is_some()
            || self.clips.is_moving()
    }

    #[cfg(test)]
    pub fn playhead(&self) -> Option<i64> {
        self.playhead
    }

    #[cfg(test)]
    pub fn across(&self) -> &Axis {
        &self.across
    }

    /// The loop as it looks now, which can be the result of a drag.
    pub fn shown_loop(&self) -> LoopRange {
        self.drag.as_ref().map_or(self.loop_range, |drag| drag.now)
    }

    /// Whether the loop or a clip is being dragged. Until that ends, the song does not change.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some() || self.clip_drag.is_some() || self.box_drag.is_some()
    }

    /// Every chosen clip. None after a press on an empty place.
    pub fn selection(&self) -> Vec<ClipId> {
        if self.pointed_empty {
            return Vec::new();
        }
        let chosen = self.chosen.into_iter();
        chosen.chain(self.others.iter().copied()).collect()
    }

    /// Chooses these besides the one that shows. Call it after [`show`](Self::show).
    pub fn set_others(&mut self, others: impl IntoIterator<Item = ClipId>) {
        let chosen = self.chosen;
        self.others = others
            .into_iter()
            .filter(|id| Some(*id) != chosen)
            .collect();
        self.pointed_empty = false;
    }

    fn is_chosen(&self, id: ClipId) -> bool {
        self.chosen == Some(id) || self.others.contains(&id)
    }

    /// A clip's row and times.
    fn find(&self, id: ClipId) -> Option<(usize, ClipTimes)> {
        self.rows.iter().enumerate().find_map(|(place, row)| {
            let at = row.ids.iter().position(|other| *other == id)?;
            Some((place, row.times[at]))
        })
    }

    /// Asks for these to be chosen, with `primary` showing if it is one of them.
    fn choose(&mut self, primary: Option<ClipId>, all: Vec<ClipId>) {
        let primary = primary
            .filter(|id| all.contains(id))
            .or_else(|| all.first().copied());
        let others = all.into_iter().filter(|id| Some(*id) != primary).collect();
        self.pointed_empty = false;
        self.asked.push(Asked::Select { primary, others });
    }

    /// Every clip that a box with these corners touches.
    fn touched(&self, a: (i64, usize), b: (i64, usize)) -> Vec<ClipId> {
        let (from, to) = (a.0.min(b.0), a.0.max(b.0));
        let rows = a.1.min(b.1)..=a.1.max(b.1);
        let rows = self
            .rows
            .iter()
            .enumerate()
            .filter(|(place, row)| rows.contains(place) && row.height > 0.0);
        rows.flat_map(|(_, row)| {
            let clips = row.ids.iter().zip(&row.times);
            clips
                .filter(|(_, times)| times.start <= to && times.end() > from)
                .map(|(id, _)| *id)
        })
        .collect()
    }

    /// How far a group can go: in ticks, and in rows.
    fn group_limits(&self, all: &[(usize, ClipTimes)]) -> (i64, i64, isize, isize) {
        let first = all.iter().map(|(_, t)| t.start).min().unwrap_or(0);
        let last = all.iter().map(|(_, t)| t.end()).max().unwrap_or(0);
        let top = all.iter().map(|(row, _)| *row).min().unwrap_or(0);
        let bottom = all.iter().map(|(row, _)| *row).max().unwrap_or(0);
        let rows = self.shown();
        let lowest = rows.last().copied().unwrap_or(0);
        (
            -first,
            Song::LONGEST - last,
            -self.rows_between(rows.first().copied().unwrap_or(0), top),
            self.rows_between(bottom, lowest),
        )
    }

    /// Where everything that is dragged would land: each clip, its new row and times.
    fn landings(&self, drag: &ClipDrag) -> Vec<(Option<ClipId>, usize, ClipTimes)> {
        let shift = drag.now.start - drag.old.start;
        let down = self.rows_between(drag.from, drag.row);
        let held = std::iter::once((drag.id, drag.row, drag.now));
        let others = drag.with.iter().map(|(id, row, times)| {
            let start = times.start + shift;
            let row = self.row_from(*row, down);
            (Some(*id), row, ClipTimes { start, ..*times })
        });
        held.chain(others).collect()
    }

    /// The row and times that a dragged clip would have, once it has moved.
    #[cfg(test)]
    pub fn landing(&self) -> Option<(usize, ClipTimes)> {
        let drag = self.clip_drag.as_ref().filter(|drag| drag.moved)?;
        Some((drag.row, drag.now))
    }

    /// Whether the song still has what this drag holds, where it was.
    fn still_holds(&self, drag: &ClipDrag) -> bool {
        let Some(row) = self.rows.get(drag.from) else {
            return false;
        };
        let rest = drag.with.iter();
        rest.into_iter()
            .all(|(id, row, times)| self.find(*id) == Some((*row, *times)))
            && drag.row < self.rows.len()
            && drag.id.is_none_or(|id| {
                let place = row.ids.iter().position(|other| *other == id);
                place.is_some_and(|place| row.times[place] == drag.old)
            })
    }

    /// Zooms one step, around the cursor, or around the middle if that is out of sight.
    pub fn zoom_step(&mut self, closer: bool) {
        let here = self.cursor as f64;
        let seen = self.across.visible();
        let around = if (seen.start..=seen.end).contains(&here) {
            here
        } else {
            (seen.start + seen.end) / 2.0
        };
        let around = self.across.place(around) as f32;
        self.zoom(if closer { KEY_ZOOM } else { 1.0 / KEY_ZOOM }, around);
    }

    /// Shows the whole song, because someone asked for that.
    pub fn fit(&mut self) {
        self.following = false;
        let before = self.across.clone();
        self.fit_song();
        if self.motion == Motion::Full {
            self.view_glide = AxisGlide::new(&before, &mut self.across, movement::FIT);
        }
    }

    /// The song from its start to its end, and at least 8 bars.
    fn fit_song(&mut self) {
        self.whole = true;
        self.across.scroll_by(f32::NEG_INFINITY);
        let all = self.end.max(bar_start(LEAST_BARS));
        self.across.set_scale(f64::from(self.width) / all as f64);
    }

    /// How far people can scroll.
    fn content(&self) -> i64 {
        let LoopRange { start, length, .. } = self.shown_loop();
        let dragged = self.clip_drag.as_ref().map_or(0, |drag| drag.now.end());
        // Recording can take the song past everything in it.
        let playing = self.playhead.unwrap_or(0);
        let end = self.end.max(start + length).max(dragged).max(playing);
        let mut content = end + bar_start(BARS_AFTER);
        if self.reach > content {
            content = self.reach + bar_start(BARS_AFTER);
        }
        content.min(Song::LONGEST)
    }

    fn set_content(&mut self) {
        // The scale stays, even if everything showed.
        let scale = self.across.scale();
        self.across.set_content(self.content() as f64);
        self.across.set_scale(scale);
    }

    /// Fits the view to a new width.
    fn set_width(&mut self, width: f32) {
        if self.width == width {
            return;
        }
        self.width = width;
        self.across.set_view(width);
        if self.whole {
            self.fit_song();
        }
    }

    /// Returns whether the view changed.
    fn scroll(&mut self, points: f32) -> bool {
        let moved = self.across.scroll_by(points);
        self.moved(moved)
    }

    fn zoom(&mut self, by: f32, around: f32) -> bool {
        let moved = self.across.zoom(by, around);
        self.moved(moved)
    }

    /// Notes that the user moved the view, if they did.
    fn moved(&mut self, moved: bool) -> bool {
        if moved {
            // Or the next frame would take the view straight back.
            self.following = false;
            self.whole = false;
        }
        moved
    }

    /// The finest lines that are far enough apart.
    pub fn grid(&self) -> GridSize {
        let sizes = [GridSize::Sixteenth, GridSize::Quarter];
        let mut sizes = sizes.into_iter();
        let fits = |size: &GridSize| size.ticks() as f64 * self.across.scale() >= LINE_GAP;
        sizes.find(fits).unwrap_or(GridSize::Bar)
    }

    /// Asks for the cursor at this point, on the nearest line unless `free`.
    fn press_empty(&mut self, x: f32, free: bool) {
        let tick = self.across.at(x).round() as i64;
        let at = if free {
            tick
        } else {
            self.grid().nearest(tick)
        };
        let at = at.clamp(0, self.content());
        self.asked.push(Asked::Cursor { at, choose: false });
    }

    /// Handles scrolling and zooming, and a press where there is no clip. `x` is where the
    /// timeline starts.
    pub fn use_empty(&mut self, event: &Event, x: f32, ctx: &mut EventCtx) -> Handled {
        match *event {
            Event::PointerDown {
                point, modifiers, ..
            } if point[0] >= x => {
                self.press_empty(point[0] - x, modifiers.command);
                self.asked.push(Asked::Focus);
                ctx.redraw();
                Handled::Yes
            }
            Event::Scroll { point, delta } if point[0] >= x => {
                if self.scroll(delta[0]) {
                    ctx.redraw();
                }
                // Whatever holds the tracks scrolls the other way.
                Handled::No
            }
            Event::Zoom { point, amount } if point[0] >= x => {
                if self.zoom(amount[0], point[0] - x) {
                    ctx.redraw();
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    /// The clip on the chosen track that keys act on, with its place in the row.
    fn acted_on(&self) -> Option<(ClipId, ClipTimes)> {
        let id = self.chosen.filter(|_| !self.pointed_empty)?;
        let row = self.rows.get(self.row).filter(|row| row.height > 0.0)?;
        let place = row.ids.iter().position(|other| *other == id)?;
        Some((id, row.times[place]))
    }

    /// Enter opens the clip that keys act on, or the one at the cursor. On an empty place it
    /// adds one, a bar long.
    fn enter(&mut self) {
        if self.acted_on().is_some() {
            self.asked.push(Asked::Open);
            return;
        }
        let Some(row) = self.rows.get(self.row) else {
            return;
        };
        if let Some(place) = row.lane.at(self.cursor) {
            let id = row.ids[place];
            self.asked.push(Asked::Clip { id, open: true });
            return;
        }
        if row.is_sound {
            return;
        }
        let times = new_clip(row, self.grid().before(self.cursor), bar_start(1));
        self.asked.push(Asked::Place {
            id: None,
            track: row.track,
            times,
        });
    }

    /// Moves the chosen clip, or its right edge, for Option and an arrow.
    fn nudge(&mut self, key: Key, edge: bool) {
        let Some((id, old)) = self.acted_on() else {
            return;
        };
        if !edge && !self.others.is_empty() {
            self.nudge_group(key, id, old);
            return;
        }
        let grid = self.grid();
        let later = matches!(key, Key::Right | Key::Down);
        let is_sound = self.rows.get(self.row).is_some_and(|row| row.is_sound);
        let (row, times) = match key {
            Key::Left | Key::Right if edge && is_sound => return,
            Key::Left | Key::Right if edge => match clip_drag::resized(old, later, grid) {
                Some(times) => (self.row, times),
                None => return,
            },
            Key::Left | Key::Right => (self.row, clip_drag::nudged(old, later, grid)),
            _ if edge => return,
            _ => {
                // The next track that holds the same kind of thing.
                let mut rows = self.rows.iter().enumerate();
                let same = |(place, row): (usize, &Row)| {
                    (row.is_sound == is_sound && row.height > 0.0).then_some(place)
                };
                let next = if later {
                    rows.skip(self.row + 1).find_map(same)
                } else {
                    rows.by_ref().take(self.row).filter_map(same).last()
                };
                (next.unwrap_or(self.row), old)
            }
        };
        if (row, times) == (self.row, old) {
            return;
        }
        let at = times.start as f64;
        if self.across.show(at..at) {
            self.whole = false;
        }
        self.asked.push(Asked::Place {
            id: Some(id),
            track: self.rows[row].track,
            times,
        });
    }

    /// Moves every chosen clip together.
    fn nudge_group(&mut self, key: Key, id: ClipId, old: ClipTimes) {
        let grid = self.grid();
        let all: Vec<_> = self
            .selection()
            .into_iter()
            .filter_map(|id| Some((id, self.find(id)?)))
            .collect();
        let places: Vec<_> = all.iter().map(|(_, place)| *place).collect();
        let (back, on, up, down) = self.group_limits(&places);
        let (shift, rows) = match key {
            Key::Left => (clip_drag::nudged(old, false, grid).start - old.start, 0),
            Key::Right => (clip_drag::nudged(old, true, grid).start - old.start, 0),
            Key::Up => (0, -1),
            _ => (0, 1),
        };
        let (shift, mut rows) = (shift.clamp(back, on), rows.clamp(up, down));
        let holds = |row: usize| self.rows.get(row).map(|row| row.is_sound);
        if places
            .iter()
            .any(|(row, _)| holds(self.row_from(*row, rows)) != holds(*row))
        {
            rows = 0;
        }
        if (shift, rows) == (0, 0) {
            return;
        }
        let moves = all.iter().map(|(other, (row, times))| {
            let start = times.start + shift;
            let row = self.row_from(*row, rows);
            (*other, self.rows[row].track, ClipTimes { start, ..*times })
        });
        let moves = moves.collect();
        let at = (old.start + shift) as f64;
        debug_assert!(places.len() > 1 || id == all[0].0);
        if self.across.show(at..at) {
            self.whole = false;
        }
        self.asked.push(Asked::Group { moves, copy: false });
    }

    /// Chooses more clips from the cursor, for Shift and an arrow.
    fn extend(&mut self, key: Key) {
        let grid = self.grid();
        let [from, mut to] = self.range.unwrap_or([(self.cursor, self.row); 2]);
        match key {
            Key::Left => to.0 = grid.before(to.0 - 1).max(0),
            Key::Right => to.0 = (grid.before(to.0) + grid.ticks()).min(self.content()),
            Key::Up => to.1 = self.row_from(to.1, -1),
            _ => to.1 = self.row_from(to.1, 1),
        }
        self.range = Some([from, to]);
        let at = to.0 as f64;
        if self.across.show(at..at) {
            self.whole = false;
        }
        let all = self.touched(from, to);
        self.choose(self.chosen, all);
    }

    /// Handles a key in the timeline. Returns whether it means anything here.
    fn key(&mut self, key: Key, modifiers: Modifiers, repeat: bool) -> bool {
        if key == Key::Escape {
            if self.cancel_drag() {
                return true;
            }
            if self.others.is_empty() {
                return false;
            }
            self.choose(self.chosen, self.chosen.into_iter().collect());
            return true;
        }
        let shift_only = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        if modifiers == shift_only && matches!(key, Key::Left | Key::Right | Key::Up | Key::Down) {
            self.extend(key);
            return true;
        }
        let option = modifiers.word && !modifiers.command && !modifiers.control;
        if option && matches!(key, Key::Left | Key::Right | Key::Up | Key::Down) {
            self.nudge(key, modifiers.shift);
            return true;
        }
        if modifiers != Modifiers::default() {
            return false;
        }
        match key {
            Key::Enter => {
                if !repeat {
                    self.enter();
                }
                return true;
            }
            // Always used here, so that they never remove notes that are out of mind. A held
            // key would go on to the next clip.
            Key::Delete | Key::Backspace => {
                let chosen = self.selection();
                if !repeat && !chosen.is_empty() {
                    self.asked.push(Asked::Remove(chosen));
                }
                return true;
            }
            _ => {}
        }
        let grid = self.grid();
        let (at, choose) = match key {
            Key::Up | Key::Down => {
                let by = if key == Key::Up { -1 } else { 1 };
                self.asked.push(Asked::Step(by));
                return true;
            }
            Key::Left => (grid.before(self.cursor - 1).max(0), true),
            Key::Right => (grid.before(self.cursor) + grid.ticks(), true),
            Key::Home => (0, true),
            Key::End => (self.end, true),
            _ => return false,
        };
        let at = at.min(self.content());
        self.range = None;
        self.others.clear();
        self.pointed_empty = !choose;
        self.asked.push(Asked::Cursor { at, choose });
        true
    }

    /// What a press here would hold of a stretch of time, such as the loop or a clip. Its
    /// edges are at least 6 points wide, partly outside it if it is short.
    fn part_of(&self, x: f32, start: i64, length: i64) -> Option<Part> {
        let [start, end] = [start, start + length].map(|tick| self.across.place(tick as f64));
        let x = f64::from(x);
        let inside = EDGE.min((end - start) / 3.0);
        let outside = (LEAST_EDGE - inside).max(0.0);
        if (start - outside..=start + inside).contains(&x) {
            Some(Part::Start)
        } else if (end - inside..=end + outside).contains(&x) {
            Some(Part::End)
        } else {
            (start..end).contains(&x).then_some(Part::Body)
        }
    }

    /// The mark whose flag is at this point of the ruler.
    fn flag_at(&self, x: f32, y: f32) -> Option<usize> {
        if y >= NUMBERS {
            return None;
        }
        let near = self.marks.iter().enumerate().map(|(index, (at, _))| {
            let from = f64::from(x) - self.across.place(*at as f64);
            (index, from)
        });
        let near = near.filter(|(_, from)| (-2.0..=f64::from(FLAG) + 2.0).contains(from));
        near.min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|(index, _)| index)
    }

    /// A small flag where each mark is, faint once it is ticked off.
    fn paint_marks(&self, area: Rect, theme: Theme, scene: &mut Scene) {
        for (at, done) in &self.marks {
            let x = area.x + self.across.place(*at as f64) as f32;
            if x < area.x - FLAG || x > area.x + area.w {
                continue;
            }
            let color = if *done {
                theme.faint_text()
            } else {
                theme.text()
            };
            scene.fill(Rect::new(x, area.y + 1.0, 1.0, NUMBERS), 0.0, color);
            scene.fill(Rect::new(x, area.y + 1.0, FLAG, FLAG - 2.0), 1.0, color);
        }
    }

    /// The part of the loop that a press here would hold.
    fn part_at(&self, x: f32) -> Option<Part> {
        let LoopRange { start, length, .. } = self.loop_range;
        self.part_of(x, start, length)
    }

    /// The clip of a row that a press here would hold, and which part of it. A clip under the
    /// pointer comes before one whose edge reaches this far.
    fn clip_at(&self, row: usize, x: f32) -> Option<(usize, Part)> {
        let row = self.rows.get(row)?;
        let tick = self.across.at(x).floor() as i64;
        let under = row.lane.at(tick);
        let next = row.times.partition_point(|times| times.start <= tick);
        let beside = [next.checked_sub(1), Some(next)];
        let mut places = under.into_iter().chain(beside.into_iter().flatten());
        places.find_map(|place| {
            let times = row.times.get(place)?;
            let mut part = self.part_of(x, times.start, times.length)?;
            if row.is_sound {
                // Its edges do not move yet, and only what is under the pointer is held.
                part = Part::Body;
                let [start, end] = [times.start, times.end()];
                let [start, end] = [start, end].map(|tick| self.across.place(tick as f64));
                if !(start..end).contains(&f64::from(x)) {
                    return None;
                }
            }
            Some((place, part))
        })
    }

    /// The track at this place, and where a new clip of this length would go if it started
    /// at the grid line nearest this tick, clear of the clip before it.
    pub fn new_clip_at(&self, place: usize, at: i64, length: i64) -> Option<(TrackId, ClipTimes)> {
        let row = self.rows.get(place)?;
        let line = self.grid().nearest(at);
        let line = if row.lane.at(line).is_some() {
            self.grid().before(at)
        } else {
            line
        };
        let ends = row.times.iter().map(|times| times.end());
        let after = ends.filter(|end| *end <= at).max().unwrap_or(0);
        Some((row.track, new_clip(row, line.max(after), length)))
    }

    /// Starts to drag a clip, or to draw one.
    fn press_clip(
        &mut self,
        row: usize,
        clip: Option<(usize, Part)>,
        point: [f32; 2],
        modifiers: Modifiers,
    ) {
        let tick = self.across.at(point[0]);
        let held = clip.and_then(|(place, part)| {
            let row = &self.rows[row];
            Some((*row.ids.get(place)?, part, *row.times.get(place)?))
        });
        let (id, part, old) = match held {
            Some((id, part, old)) => (Some(id), part, old),
            None if self.rows.get(row).is_some_and(|row| row.is_sound) => return,
            None => {
                let at = (tick.floor() as i64).clamp(0, Song::LONGEST - ClipTimes::SHORTEST);
                (None, Part::End, ClipTimes::new(at, ClipTimes::SHORTEST))
            }
        };
        // Only a body takes the other chosen ones along.
        let among = id.filter(|id| part == Part::Body && self.is_chosen(*id));
        let with = among.map_or(Vec::new(), |held| {
            let chosen = self.chosen.into_iter();
            let all = chosen.chain(self.others.iter().copied());
            all.filter(|other| *other != held)
                .filter_map(|other| {
                    let (row, times) = self.find(other)?;
                    Some((other, row, times))
                })
                .collect()
        });
        self.clip_drag = Some(ClipDrag {
            alone_on_click: !with.is_empty(),
            with,
            copy: modifiers.word,
            id,
            part,
            from: row,
            row,
            old,
            now: old,
            tick,
            at: point,
            point,
            moved: false,
            free: modifiers.command,
        });
        self.scrolled_at = None;
    }

    /// Asks for an empty clip of one bar at this place of a row.
    fn ask_new(&mut self, row: usize, tick: f64, free: bool) {
        let Some(row) = self.rows.get(row).filter(|row| !row.is_sound) else {
            return;
        };
        let at = tick.floor() as i64;
        let start = if free { at } else { self.grid().before(at) };
        let times = new_clip(row, start, bar_start(1));
        self.asked.push(Asked::Place {
            id: None,
            track: row.track,
            times,
        });
    }

    /// Works out where the dragged clip would land with the pointer here.
    fn drag_clip_to(&mut self, point: [f32; 2], in_strip: bool) {
        let grid = self.grid();
        let at = self.across.at(point[0]);
        let last = self.shown().last().copied().unwrap_or(0);
        // The pointer is measured from the top of the row that was pressed.
        let from = self.clip_drag.as_ref().map_or(0, |drag| drag.from);
        let under = self.place_at(self.span(from).0 + point[1]).min(last);
        let Some(drag) = &mut self.clip_drag else {
            return;
        };
        drag.point = point;
        let [dx, dy] = [point[0] - drag.at[0], point[1] - drag.at[1]];
        drag.moved |= dx.abs().max(dy.abs()) >= SLACK;
        if !drag.moved {
            return;
        }
        drag.now = match drag.id {
            None => {
                let from = drag.tick.floor() as i64;
                let from = if drag.free { from } else { grid.before(from) };
                let to = (at.round() as i64).max(from);
                clip_drag::drawn(from, to, grid, drag.free)
            }
            Some(_) => {
                // Only up or down leaves it where it is in time.
                let by = if dx.abs() < SLACK {
                    0
                } else {
                    (at - drag.tick).round() as i64
                };
                clip_drag::dragged(drag.old, drag.part, by, grid, drag.free)
            }
        };
        if drag.id.is_some() && drag.part == Part::Body && !in_strip {
            let holds = |row: usize| self.rows.get(row).map(|row| row.is_sound);
            // Notes stay on tracks of notes, and sound on tracks of sound.
            if holds(under) == holds(drag.from) {
                drag.row = under;
            }
        }
        let (from, row) = (drag.from, drag.row);
        let down = self.rows_between(from, row);
        if let Some(drag) = self.clip_drag.as_ref().filter(|drag| !drag.with.is_empty()) {
            // The whole group stops where one of them would leave.
            let held = (drag.from, drag.old);
            let all = drag.with.iter().map(|(_, row, times)| (*row, *times));
            let all: Vec<_> = all.chain([held]).collect();
            let shift = drag.now.start - drag.old.start;
            let from = drag.from;
            let old = drag.old;
            let (back, on, up, under) = self.group_limits(&all);
            let row = self.row_from(from, down.clamp(up, under));
            if let Some(drag) = &mut self.clip_drag {
                drag.now.start = old.start + shift.clamp(back, on);
                drag.row = row;
            }
            // If one of them would land on the other kind of track, none changes tracks.
            let fits = self.clip_drag.as_ref().is_some_and(|drag| {
                let down = self.rows_between(drag.from, drag.row);
                let held = std::iter::once(drag.from);
                let mut rows = held.chain(drag.with.iter().map(|(_, row, _)| *row));
                rows.all(|row| {
                    let holds = |row: usize| self.rows.get(row).map(|row| row.is_sound);
                    holds(self.row_from(row, down)) == holds(row)
                })
            });
            if let Some(drag) = self.clip_drag.as_mut().filter(|_| !fits) {
                drag.row = drag.from;
            }
        }
        self.set_content();
    }

    /// How fast to scroll because a dragged clip is near a side, in points a second.
    fn scroll_speed(&self) -> f32 {
        let Some(drag) = self.clip_drag.as_ref().filter(|drag| drag.moved) else {
            return 0.0;
        };
        let x = drag.point[0];
        let seen = self.across.visible();
        let [left, right] = edge_scroll::speeds(x, self.width);
        if left > 0.0 && seen.start > 0.0 {
            -left
        } else if right > 0.0 && seen.end < self.content() as f64 {
            right
        } else {
            0.0
        }
    }

    /// Whether the view is scrolling under a drag, so another frame must follow.
    pub fn is_auto_scrolling(&self) -> bool {
        self.scroll_speed() != 0.0
    }

    /// Scrolls for a drag near a side. Returns whether the view moved.
    pub fn auto_scroll(&mut self, now: Instant) -> bool {
        let speed = self.scroll_speed();
        if speed == 0.0 {
            self.scrolled_at = None;
            return false;
        }
        let seconds = edge_scroll::step(&mut self.scrolled_at, now);
        if !self.scroll(speed * seconds) {
            return false;
        }
        if let Some(point) = self.clip_drag.as_ref().map(|drag| drag.point) {
            // Along time only, so it does not matter whether this is the strip.
            let row = self.clip_drag.as_ref().map(|drag| drag.row);
            self.drag_clip_to(point, true);
            if let (Some(drag), Some(row)) = (&mut self.clip_drag, row) {
                drag.row = row;
            }
        }
        true
    }

    /// Asks for what the drag of a clip has shown.
    fn finish_clip_drag(&mut self) {
        let Some(drag) = self.clip_drag.take() else {
            return;
        };
        self.set_content();
        if drag.moved && !drag.copy {
            let others = drag.with.iter().map(|(id, ..)| *id);
            self.clips.settle(drag.id.into_iter().chain(others));
        }
        if !drag.moved {
            // The second press of a double click was let go where it was.
            if drag.id.is_none() {
                self.ask_new(drag.row, drag.tick, drag.free);
            } else if drag.alone_on_click {
                self.choose(drag.id, drag.id.into_iter().collect());
            }
            return;
        }
        if drag.id.is_some() && (drag.row, drag.now) == (drag.from, drag.old) {
            return;
        }
        if drag.id.is_some() && (drag.copy || !drag.with.is_empty()) {
            let moves = self.landings(&drag).into_iter();
            let moves =
                moves.filter_map(|(id, row, times)| Some((id?, self.rows.get(row)?.track, times)));
            let moves = moves.collect();
            self.asked.push(Asked::Group {
                moves,
                copy: drag.copy,
            });
            return;
        }
        let Some(row) = self.rows.get(drag.row) else {
            return;
        };
        self.asked.push(Asked::Place {
            id: drag.id,
            track: row.track,
            times: drag.now,
        });
    }

    /// Works out what the drag does with the pointer here.
    fn drag_to(&mut self, x: f32) {
        let grid = self.grid();
        let at = self.across.at(x);
        let Some(drag) = &mut self.drag else { return };
        drag.point = x;
        drag.moved |= (x - drag.x).abs() >= SLACK;
        if !drag.moved {
            return;
        }
        let by = (at - drag.tick).round() as i64;
        drag.now = moved_loop(drag.old, drag.part, by, grid, drag.free);
        self.set_content();
        if !(0.0..=self.width).contains(&x) {
            // Whatever is held stays under the pointer.
            let at = at.clamp(0.0, self.content() as f64);
            let moved = self.across.show(at..at);
            self.moved(moved);
        }
    }

    /// Puts back whatever is being dragged.
    fn cancel_drag(&mut self) -> bool {
        let choice = self.box_drag.take();
        let cancelled =
            self.drag.take().is_some() | self.clip_drag.take().is_some() | choice.is_some();
        if let Some((others, pointed_empty)) = choice.and_then(|drag| drag.before) {
            (self.others, self.pointed_empty) = (others, pointed_empty);
        }
        if cancelled {
            self.set_content();
        }
        cancelled
    }

    /// Asks for what the drag has shown. A click on the loop moves the cursor instead.
    fn finish_drag(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved {
            self.press_empty(drag.x, drag.free);
        } else if drag.now != drag.old {
            // The view stays as it is, because this will show very soon.
            self.asked.push(Asked::Loop(drag.now));
        }
    }

    /// Where a tick is in an area as wide as the timeline, if it is in sight.
    fn x(&self, area: Rect, tick: i64) -> Option<f32> {
        let place = self.across.place(tick as f64);
        let is_seen = (0.0..=f64::from(self.width)).contains(&place);
        is_seen.then_some(area.x + place as f32)
    }

    fn view(&self, area: Rect) -> lanes::View {
        lanes::View {
            area,
            start: self.across.at(0.0),
            scale: self.across.scale(),
        }
    }

    /// Draws the lines of the grid, the cursor and the playhead, behind the clips.
    pub fn paint_empty(&self, area: Rect, theme: Theme, leaving: f32, scene: &mut Scene) {
        for (tick, color) in grid_lines(&self.across, self.grid().ticks(), LINE_GAP, theme) {
            if let Some(x) = self.x(area, tick) {
                scene.fill(Rect::new(x - 0.5, area.y, 1.0, area.h), 0.0, color);
            }
        }
        self.paint_place(area, theme, leaving, scene);
    }

    /// How strong the playhead shows, as it comes at once and leaves gently. Ask in every
    /// frame.
    pub fn playhead_strength(&self, ctx: &PaintCtx) -> f32 {
        let (strength, time) = movement::playhead(self.playhead.is_some());
        ctx.ease(LEAVING, strength, time)
    }

    /// Draws the cursor and the playhead, the latter this strong.
    fn paint_place(&self, area: Rect, theme: Theme, strength: f32, scene: &mut Scene) {
        let cursor = (Some(self.cursor), CURSOR, theme.faint_text());
        let at = self.playhead.or(self.left_at).filter(|_| strength > 0.0);
        let color = theme.playhead().with_opacity(strength);
        let playhead = (at, PLAYHEAD, color);
        for (tick, width, color) in [cursor, playhead] {
            if let Some(x) = tick.and_then(|tick| self.x(area, tick)) {
                // Not outside, even at the very ends.
                let left = (x - width / 2.0).min(area.x + area.w - width).max(area.x);
                scene.fill(Rect::new(left, area.y, width, area.h), 0.0, color);
            }
        }
    }

    /// `hush` is how far the row has sunk back, from 0 to 1 when muted.
    fn clip_look(theme: Theme, row: &Row, chosen: bool, hush: f32) -> Look {
        let color = theme.track(row.color);
        let strength = 1.0 - (1.0 - MUTED) * hush;
        let muted_edge = theme.muted_clip_edge(row.color).filter(|_| hush > 0.0);
        let muted_edge = muted_edge.map(|edge| edge.with_opacity(hush));
        let chosen = chosen.then(|| (CHOSEN_EDGE, theme.chosen_note()));
        Look {
            fill: theme.clip(row.color).with_opacity(strength),
            edge: chosen.or(muted_edge.map(|color| (1.0, color))),
            marks: color.with_opacity(strength),
            repeats: color.with_opacity(strength * 0.6),
        }
    }

    /// Draws the clips of a row, and what a drag would do to them.
    fn paint_row(&self, place: usize, area: Rect, theme: Theme, hush: f32, scene: &mut Scene) {
        let Some(row) = self.rows.get(place) else {
            return;
        };
        let view = self.view(area);
        let drag = self.clip_drag.as_ref().filter(|drag| drag.moved);
        let landings = drag.map_or(Vec::new(), |drag| self.landings(drag));
        // What is moved does not show where it was, but a copy leaves it.
        let gone: BTreeSet<ClipId> = match drag {
            Some(drag) if !drag.copy => landings.iter().filter_map(|(id, ..)| *id).collect(),
            _ => BTreeSet::new(),
        };
        // Those on their way are drawn over the rows, by `paint_moving`.
        let away: BTreeSet<ClipId> = row
            .ids
            .iter()
            .copied()
            .filter(|id| self.is_away(*id))
            .collect();
        let gone: BTreeSet<ClipId> = gone.union(&away).copied().collect();
        let look = |at: usize| {
            let id = row.ids[at];
            let mut look = Self::clip_look(theme, row, self.is_chosen(id), hush);
            if self.is_heard(row) {
                let strength = self.playing.strength(id, RESTING_CLIP);
                let rest = |color| theme.resting(color, strength);
                (look.fill, look.marks) = (rest(look.fill), rest(look.marks));
                look.repeats = rest(look.repeats);
            }
            if gone.contains(&id) {
                look.fill = Color::TRANSPARENT;
                look.edge = None;
                look.marks = Color::TRANSPARENT;
                look.repeats = Color::TRANSPARENT;
            }
            look
        };
        let shade = |at: usize| {
            let id = row.ids[at];
            self.shade(theme, row, id, hush)
                .filter(|_| !gone.contains(&id))
        };
        row.lane.paint(&view, look, shade, scene);
        for (at, sound) in row.sounds.iter().enumerate() {
            if !gone.contains(&row.ids[at]) {
                let chosen = self.is_chosen(row.ids[at]);
                let drawn = self.drawn_sound(row, sound, row.times[at], chosen, theme, hush);
                drawn.paint(&view, row.lane.area(at, &view), scene);
            }
        }
        for (id, _, times) in landings.iter().filter(|(_, at, _)| *at == place) {
            for (at, under) in row.times.iter().enumerate() {
                let from = under.start.max(times.start);
                let to = under.end().min(times.end());
                if from < to && !gone.contains(&row.ids[at]) {
                    let covered = lanes::Times {
                        start: from,
                        length: to - from,
                        offset: 0,
                        repeat: (0, to - from),
                    };
                    let color = theme.panel().with_opacity(COVERED);
                    scene.fill(Lane::area_of(covered, &view), look::NOTE_RADIUS, color);
                }
            }
            let view = self.lifted(*times, view, self.clips.risen(), scene);
            // What is held looks like itself, in the colours of where it would land.
            let looks = Self::clip_look(theme, row, true, hush);
            let source = id.and_then(|id| {
                self.rows.iter().find_map(|row| {
                    let at = row.ids.iter().position(|other| *other == id)?;
                    Some((row, at))
                })
            });
            match source {
                Some((from, at)) => {
                    let lane = &from.lane;
                    let shade = id.and_then(|id| self.shade(theme, row, id, hush));
                    lane.paint_moved(at, lane_times(*times), &view, looks, shade, scene);
                    if let Some(sound) = from.sounds.get(at) {
                        let drawn = self.drawn_sound(row, sound, *times, true, theme, hush);
                        drawn.paint(&view, Lane::area_of(lane_times(*times), &view), scene);
                    }
                }
                None => {
                    let new = lanes::Clip::new(lane_times(*times), Vec::new());
                    Lane::new(vec![new]).paint(&view, |_| looks, |_| None, scene);
                }
            }
        }
        self.paint_box(place, area, theme, scene);
    }

    /// Dims what is before and after the loop, as far as it is on.
    fn paint_outside_loop(&self, area: Rect, theme: Theme, on: f32, scene: &mut Scene) {
        if on <= 0.0 {
            return;
        }
        let LoopRange { start, length, .. } = self.shown_loop();
        let view = self.view(area);
        let right = area.x + area.w;
        let edges = [start, start + length].map(|at| {
            let x = view.x(at).clamp(area.x.into(), right.into());
            x as f32
        });
        let color = theme.panel().with_opacity(movement::OUTSIDE_LOOP * on);
        for [from, to] in [[area.x, edges[0]], [edges[1], right]] {
            if to > from {
                scene.fill(Rect::new(from, area.y, to - from, area.h), 0.0, color);
            }
        }
    }

    /// A clip of sound, ready to draw over its box.
    fn drawn_sound<'a>(
        &'a self,
        row: &Row,
        sound: &'a Sounded,
        times: ClipTimes,
        chosen: bool,
        theme: Theme,
        hush: f32,
    ) -> DrawnSound<'a> {
        let state = self.files.get(&sound.file).unwrap_or(&FileState::Reading);
        let strength = 1.0 - (1.0 - MUTED) * hush;
        let name = self.names.get(&name_of(&sound.name, state));
        DrawnSound {
            sound,
            times: lane_times(times),
            state,
            name,
            wave: theme.track(row.color).with_opacity(strength),
            words: theme.text().with_opacity(strength),
            edge: (!chosen).then(|| theme.track(row.color)),
        }
    }

    /// Shapes the names of the clips of sound in a row.
    fn shape_names(&mut self, place: usize, text: &mut TextSystem) {
        let Some(row) = self.rows.get(place) else {
            return;
        };
        for sound in &row.sounds {
            let state = self.files.get(&sound.file).unwrap_or(&FileState::Reading);
            let words = name_of(&sound.name, state);
            self.names
                .entry(words)
                .or_insert_with_key(|words| text.layout(words, look::TINY_TEXT, None));
        }
    }

    /// Draws the part of the choosing box that is in a row.
    fn paint_box(&self, place: usize, area: Rect, theme: Theme, scene: &mut Scene) {
        let Some(drag) = &self.box_drag else {
            return;
        };
        let (top, bottom) = (drag.from.1.min(drag.to.1), drag.from.1.max(drag.to.1));
        if !(top..=bottom).contains(&place) {
            return;
        }
        let (from, to) = (drag.from.0.min(drag.to.0), drag.from.0.max(drag.to.0));
        // A press is not yet a box.
        if from == to && top == bottom {
            return;
        }
        let [x, right] = [from, to].map(|at| {
            let place = self.across.place(at as f64).clamp(0.0, f64::from(area.w));
            area.x + place as f32
        });
        let color = theme.accent().with_opacity(0.2);
        scene.fill(
            Rect::new(x, area.y, (right - x).max(1.0), area.h),
            0.0,
            color,
        );
    }

    /// The part of a row to put a ring around: the chosen clip, or the cursor without one.
    fn ring(&self, row: &Row, area: Rect) -> Rect {
        let chosen = self.chosen.filter(|_| !self.pointed_empty);
        let place = row.ids.iter().position(|id| Some(*id) == chosen);
        if let Some(place) = place {
            return row.lane.area(place, &self.view(area));
        }
        let step = (self.grid().ticks() as f64 * self.across.scale()) as f32;
        match self.x(area, self.cursor) {
            Some(x) => {
                let width = step.min(area.w);
                Rect::new(
                    x.min(area.x + area.w - width).max(area.x),
                    area.y,
                    width,
                    area.h,
                )
            }
            None => area,
        }
    }
}

/// The loop after one part of it moved by this many ticks. It lands on the grid unless `free`,
/// and is never shorter than a sixteenth.
fn moved_loop(old: LoopRange, part: Part, by: i64, grid: GridSize, free: bool) -> LoopRange {
    let (start, length) = clip_drag::moved(part, (old.start, old.length), by, grid, free);
    LoopRange {
        start,
        length,
        ..old
    }
}

fn lane_times(times: ClipTimes) -> lanes::Times {
    lanes::Times {
        start: times.start,
        length: times.length,
        offset: times.offset,
        repeat: (times.loop_start, times.loop_length),
    }
}

/// The name on a clip of sound.
fn name_of(name: &str, state: &FileState) -> String {
    match state.word() {
        Some(word) => format!("{name} · {word}"),
        None => name.to_owned(),
    }
}

/// A clip of sound, ready to draw over its box.
struct DrawnSound<'a> {
    sound: &'a Sounded,
    times: lanes::Times,
    state: &'a FileState,
    name: Option<&'a TextLayout>,
    wave: Color,
    words: Color,
    /// The colour of the dashes around it if it cannot be played. `None` for a chosen one,
    /// which has its own edge.
    edge: Option<Color>,
}

impl DrawnSound<'_> {
    fn paint(&self, view: &lanes::View, area: Rect, scene: &mut Scene) {
        if area.is_empty() {
            return;
        }
        match self.state {
            FileState::Ready(overview) => {
                let sample = |tick: i64| {
                    let passed = (tick as f64 * self.sound.per_tick).max(0.0) as u64;
                    usize::try_from(self.sound.from + passed).unwrap_or(usize::MAX)
                };
                let edges = |ticks: Range<i64>| {
                    let (from, to) = (sample(ticks.start), sample(ticks.end));
                    overview.edges(from..to.max(from + 1))
                };
                lanes::paint_wave(self.times, view, area, edges, self.wave, scene);
            }
            FileState::Missing | FileState::Damaged => {
                if let Some(color) = self.edge {
                    paint_dashes(area, color, scene);
                }
            }
            FileState::Reading => {}
        }
        if let Some(name) = self.name.filter(|_| area.w >= LEAST_NAMED) {
            scene.push_clip(area);
            scene.push(fq_gfx::Primitive::Text {
                layout: name.clone(),
                origin: [area.x + NAME_LEFT, area.y + NAME_TOP],
                color: self.words,
            });
            scene.pop_clip();
        }
    }
}

/// A dashed line just inside the sides of an area.
fn paint_dashes(area: Rect, color: Color, scene: &mut Scene) {
    let (right, bottom) = (area.x + area.w, area.y + area.h);
    let mut x = area.x;
    while x < right {
        let width = DASH.min(right - x);
        scene.fill(Rect::new(x, area.y, width, 1.0), 0.0, color);
        scene.fill(Rect::new(x, bottom - 1.0, width, 1.0), 0.0, color);
        x += 2.0 * DASH;
    }
    let mut y = area.y;
    while y < bottom {
        let height = DASH.min(bottom - y);
        scene.fill(Rect::new(area.x, y, 1.0, height), 0.0, color);
        scene.fill(Rect::new(right - 1.0, y, 1.0, height), 0.0, color);
        y += 2.0 * DASH;
    }
}

impl Row {
    fn new(id: TrackId, track: &Track, muted: bool, tempo: Tempo) -> Self {
        let info = track.info();
        let is_sound = track.is_sound();
        let mut lanes: Vec<_> = track.clips().map(|(_, clip)| drawn(clip)).collect();
        let mut ids: Vec<_> = track.clips().map(|(id, _)| id).collect();
        let mut times: Vec<_> = track.clips().map(|(_, clip)| clip.times()).collect();
        let mut sounds = Vec::new();
        for (id, clip, place) in track.sound_places(tempo) {
            let at = ClipTimes::new(place.start, place.end - place.start);
            lanes.push(lanes::Clip::new(lane_times(at), Vec::new()));
            ids.push(id);
            times.push(at);
            sounds.push(Sounded {
                file: clip.sound.file.clone(),
                name: clip.sound.name.clone(),
                from: clip.times.from,
                per_tick: tempo.samples_per_tick(clip.sound.sample_rate.into()),
            });
        }
        Self {
            track: id,
            lane: Lane::new(lanes),
            ids,
            times,
            sounds,
            is_sound,
            color: info.color,
            muted,
            height: Height::Normal.points(),
        }
    }
}

/// An empty clip from `start`, this long or as far as the next clip of the row.
fn new_clip(row: &Row, start: i64, length: i64) -> ClipTimes {
    let start = start.clamp(0, Song::LONGEST - length);
    let next = row.times.iter().map(|times| times.start);
    let next = next.filter(|next| *next > start).min();
    let length = next.map_or(length, |next| length.min(next - start));
    ClipTimes::new(start, length.max(ClipTimes::SHORTEST))
}

/// A clip as plain numbers.
fn drawn(clip: &Clip) -> lanes::Clip {
    let times = clip.times();
    let heard = || {
        let notes = clip.notes().map(|(_, note)| note);
        notes.filter(|note| note.start < times.content_end())
    };
    let pitches = || heard().map(|note| note.pitch);
    let (low, high) = (pitches().min().unwrap_or(0), pitches().max().unwrap_or(0));
    let spread = f32::from((high - low).max(LEAST_PITCHES));
    // What does not fill the height is in the middle of it.
    let below = (spread - f32::from(high - low)) / 2.0;
    let marks = heard().map(|note| Mark {
        start: note.start,
        length: note.length,
        height: (f32::from(note.pitch - low) + below) / spread,
    });
    lanes::Clip::new(lane_times(times), marks.collect())
}

/// Bar numbers and the loop, along the top.
pub struct Ruler(pub Shared);

/// The pointer's shape over a part of a clip or of the loop.
fn over_shape(part: Part) -> PointerShape {
    match part {
        Part::Start | Part::End => PointerShape::Sideways,
        Part::Body => PointerShape::Grab,
    }
}

/// The same while the part is held.
fn held_shape(part: Part) -> PointerShape {
    match part {
        Part::Start | Part::End => PointerShape::Sideways,
        Part::Body => PointerShape::Grabbing,
    }
}

impl Widget for Ruler {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let timeline = &mut *self.0.borrow_mut();
        timeline.set_width(max.w);
        shape_numbers(&timeline.across, &mut timeline.numbers, ctx.text);
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let timeline = &mut *self.0.borrow_mut();
        match *event {
            Event::PointerDown {
                point: [x, y],
                modifiers,
                ..
            } => {
                if let Some(mark) = timeline.flag_at(x, y) {
                    timeline.asked.push(Asked::Mark(mark));
                    ctx.redraw();
                    return Handled::Yes;
                }
                let Some(part) = timeline.part_at(x) else {
                    return timeline.use_empty(event, 0.0, ctx);
                };
                timeline.drag = Some(Drag {
                    part,
                    old: timeline.loop_range,
                    now: timeline.loop_range,
                    tick: timeline.across.at(x),
                    x,
                    point: x,
                    moved: false,
                    free: modifiers.command,
                });
                timeline.asked.push(Asked::Focus);
            }
            Event::PointerMove { point } if timeline.drag.is_some() => timeline.drag_to(point[0]),
            Event::ModifiersChanged(modifiers) => {
                let Some(drag) = &mut timeline.drag else {
                    return Handled::No;
                };
                drag.free = modifiers.command;
                let point = drag.point;
                timeline.drag_to(point);
            }
            Event::PointerUp { .. } if timeline.drag.is_some() => timeline.finish_drag(),
            Event::PointerCancel if timeline.cancel_drag() => {}
            _ => return timeline.use_empty(event, 0.0, ctx),
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let (theme, area) = (ctx.theme(), ctx.rect());
        let timeline = &*self.0.borrow();
        scene.push_clip(area);
        for (bar, number) in &timeline.numbers {
            let x = timeline.across.place(bar_start(*bar) as f64) as f32;
            scene.push(fq_gfx::Primitive::Text {
                layout: number.clone(),
                origin: [
                    area.x + x + 4.0,
                    area.y + (NUMBERS - number.height()) / 2.0 + 1.0,
                ],
                color: theme.faint_text(),
            });
        }
        let LoopRange { start, length, on } = timeline.shown_loop();
        let view = timeline.view(area);
        let ends = view.x(start)..view.x(start + length);
        let edges = fq_ui::timeline::crop(ends, area.x..area.x + area.w);
        let bar = Rect::new(
            edges.start,
            area.y + NUMBERS + 1.0,
            (edges.end - edges.start).max(1.0),
            LOOP,
        );
        let strength = if on { 1.0 } else { LOOP_OFF };
        let color = theme.accent().with_opacity(strength);
        scene.fill(bar, LOOP_RADIUS.min(bar.w / 2.0), color);
        let leaving = timeline.playhead_strength(ctx);
        timeline.paint_marks(area, theme, scene);
        timeline.paint_place(area, theme, leaving, scene);
        scene.pop_clip();
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let timeline = self.0.borrow();
        if let Some(drag) = &timeline.drag {
            return held_shape(drag.part);
        }
        let part = timeline.part_at(at.point[0]);
        part.map_or(PointerShape::Usual, over_shape)
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Ruler");
    }
}

/// The clips of one track.
pub struct RowView {
    timeline: Shared,
    /// The track's place in the list. `None` for a strip, which shows the chosen track.
    place: Option<usize>,
    /// Space above and below the clips.
    inset: f32,
}

impl RowView {
    pub fn new(timeline: Shared, place: Option<usize>, inset: f32) -> Self {
        Self {
            timeline,
            place,
            inset,
        }
    }
}

impl Widget for RowView {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let mut timeline = self.timeline.borrow_mut();
        timeline.set_width(max.w);
        let place = self.place.unwrap_or(timeline.row);
        timeline.shape_names(place, ctx.text);
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let timeline = &mut *self.timeline.borrow_mut();
        let row = self.place.unwrap_or(timeline.row);
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                let clip = timeline.clip_at(row, point[0]);
                timeline.range = None;
                let Some((place, part)) = clip else {
                    if row >= timeline.rows.len() {
                        return Handled::No;
                    }
                    if modifiers.shift {
                        let at = timeline.across.at(point[0]).round() as i64;
                        timeline.box_drag = Some(BoxDrag {
                            from: (at, row),
                            to: (at, row),
                            before: None,
                        });
                        timeline.asked.push(Asked::Focus);
                        ctx.redraw();
                        return Handled::Yes;
                    }
                    let before = (timeline.others.clone(), timeline.pointed_empty);
                    let used = timeline.use_empty(event, 0.0, ctx);
                    if used == Handled::Yes {
                        timeline.pointed_empty = true;
                        timeline.others.clear();
                        if clicks == 2 {
                            timeline.press_clip(row, None, point, modifiers);
                        } else {
                            let at = timeline.across.at(point[0]).round() as i64;
                            timeline.box_drag = Some(BoxDrag {
                                from: (at, row),
                                to: (at, row),
                                before: Some(before),
                            });
                        }
                    }
                    return used;
                };
                let id = timeline.rows[row].ids[place];
                if modifiers.shift {
                    let mut all = timeline.selection();
                    let had = all.contains(&id);
                    all.retain(|other| *other != id);
                    if !had {
                        all.push(id);
                    }
                    let primary = if had { timeline.chosen } else { Some(id) };
                    timeline.choose(primary, all);
                    timeline.asked.push(Asked::Focus);
                } else {
                    let open = clicks == 2;
                    let among = timeline.selection().contains(&id);
                    if !open && !among {
                        timeline.others.clear();
                    }
                    timeline.pointed_empty = false;
                    timeline.asked.push(Asked::Clip { id, open });
                    if !open {
                        timeline.asked.push(Asked::Focus);
                        timeline.press_clip(row, Some((place, part)), point, modifiers);
                    }
                }
            }
            Event::PointerMove { point } if timeline.box_drag.is_some() => {
                let at = timeline.across.at(point[0]).round() as i64;
                let last = timeline.rows.len().saturating_sub(1);
                let under = match self.place {
                    Some(_) => timeline.place_at(timeline.span(row).0 + point[1]),
                    None => row,
                };
                if let Some(drag) = &mut timeline.box_drag {
                    drag.to = (at, under.min(last));
                }
            }
            Event::PointerUp { .. } if timeline.box_drag.is_some() => {
                if let Some(drag) = timeline.box_drag.take() {
                    let mut all = timeline.touched(drag.from, drag.to);
                    if drag.before.is_none() {
                        let touched = all;
                        all = timeline.selection();
                        for id in touched {
                            if !all.contains(&id) {
                                all.push(id);
                            }
                        }
                    }
                    if !all.is_empty() {
                        timeline.choose(timeline.chosen, all);
                    }
                }
            }
            Event::PointerMove { point } if timeline.clip_drag.is_some() => {
                let in_strip = self.place.is_none();
                timeline.drag_clip_to(point, in_strip);
                let drag = timeline.clip_drag.as_ref();
                if let Some(drag) = drag.filter(|drag| drag.moved && !in_strip) {
                    // Brings tracks that are out of sight into it.
                    let (top, height) = timeline.span(drag.row);
                    let top = top - timeline.span(drag.from).0;
                    ctx.show_area(Rect::new(point[0].max(0.0), top, 1.0, height));
                }
            }
            Event::ModifiersChanged(modifiers) => {
                let Some(drag) = &mut timeline.clip_drag else {
                    return Handled::No;
                };
                (drag.free, drag.copy) = (modifiers.command, modifiers.word);
                let point = drag.point;
                timeline.drag_clip_to(point, self.place.is_none());
            }
            Event::PointerUp { .. } if timeline.clip_drag.is_some() => timeline.finish_clip_drag(),
            Event::PointerCancel if timeline.cancel_drag() => {}
            Event::SecondaryDown { point, .. } => {
                if row >= timeline.rows.len() {
                    return Handled::No;
                }
                let clip = timeline.clip_at(row, point[0]);
                let clip = clip.map(|(place, _)| timeline.rows[row].ids[place]);
                let track = timeline.rows[row].track;
                let at = timeline.across.at(point[0]).round() as i64;
                timeline.asked.push(Asked::MenuOn { clip, track, at });
            }
            Event::KeyDown {
                key,
                modifiers,
                repeat,
            } => {
                if !timeline.key(key, modifiers, repeat) {
                    return Handled::No;
                }
            }
            // Whatever holds the rows does this, or it would happen twice.
            Event::Scroll { .. } if self.place.is_some() => return Handled::No,
            _ => return timeline.use_empty(event, 0.0, ctx),
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let (theme, area) = (ctx.theme(), ctx.rect());
        let timeline = &*self.timeline.borrow();
        let Some(row) = timeline.rows.get(self.place.unwrap_or(timeline.row)) else {
            return;
        };
        let inside = Rect::new(
            area.x,
            area.y + self.inset,
            area.w,
            (area.h - 2.0 * self.inset).max(0.0),
        );
        let leaving = timeline.playhead_strength(ctx);
        // Another track in this row starts where it is, without a movement.
        let part = HUSH + (row.track.number() % u64::from(u8::MAX - HUSH)) as u8;
        let hush = ctx.ease(part, row.muted.into(), movement::MUTE);
        let on = timeline.shown_loop().on;
        let on = ctx.ease(LOOPING, on.into(), movement::LOOP);
        scene.push_clip(area);
        if self.place.is_none() {
            timeline.paint_empty(area, theme, leaving, scene);
        }
        let place = self.place.unwrap_or(timeline.row);
        timeline.paint_row(place, inside, theme, hush, scene);
        timeline.paint_outside_loop(area, theme, on, scene);
        // As high as the row, so that it is one line through every track.
        timeline.paint_place(area, theme, leaving, scene);
        scene.pop_clip();
        // A clip on its way can be partly outside its row, but not past the timeline's sides.
        let sides = Rect::new(
            inside.x,
            inside.y - ANY_ROW,
            inside.w,
            inside.h + 2.0 * ANY_ROW,
        );
        scene.push_clip(sides);
        timeline.paint_moving(place, inside, theme, [hush, on], scene);
        scene.pop_clip();
        if ctx.shows_ring() {
            let reach = look::RING_REACH;
            scene.push_clip(Rect::new(
                area.x - reach,
                area.y - reach,
                area.w + 2.0 * reach,
                area.h + 2.0 * reach,
            ));
            look::ring(scene, theme, timeline.ring(row, inside), look::NOTE_RADIUS);
            scene.pop_clip();
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let timeline = self.timeline.borrow();
        if let Some(drag) = &timeline.clip_drag {
            return held_shape(drag.part);
        }
        if timeline.box_drag.is_some() {
            return PointerShape::Usual;
        }
        let row = self.place.unwrap_or(timeline.row);
        let clip = timeline.clip_at(row, at.point[0]);
        clip.map_or(PointerShape::Usual, |(_, part)| over_shape(part))
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Timeline");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: i64 = TICKS_PER_SIXTEENTH;

    fn range(start: i64, end: i64) -> LoopRange {
        LoopRange {
            start,
            length: end - start,
            on: false,
        }
    }

    #[test]
    fn the_loop_lands_on_the_grid_and_stays_in_the_song() {
        let old = range(bar_start(2), bar_start(4));
        let bar = bar_start(1);
        let moved = |part, by| moved_loop(old, part, by, GridSize::Bar, false);
        let bars = |start, end| range(bar_start(start), bar_start(end));
        assert_eq!(moved(Part::Body, bar + 5), bars(3, 5));
        assert_eq!(moved(Part::Body, -9 * bar), bars(0, 2));
        assert_eq!(moved(Part::Body, i64::MAX), bars(998, 1_000));
        assert_eq!(moved(Part::Start, bar - 5), bars(3, 4));
        assert_eq!(moved(Part::Start, 9 * bar), bars(3, 4));
        assert_eq!(moved(Part::Start, -9 * bar), bars(0, 4));
        assert_eq!(moved(Part::End, -9 * bar), bars(2, 3));
        assert_eq!(moved(Part::End, i64::MAX), bars(2, 1_000));
    }

    #[test]
    fn without_the_grid_the_loop_stops_at_a_sixteenth() {
        let old = range(1_000, 1_000 + 4 * STEP);
        let moved = |part, by| moved_loop(old, part, by, GridSize::Bar, true);
        assert_eq!(moved(Part::Body, 7), range(1_007, 1_007 + 4 * STEP));
        let end = 1_000 + 4 * STEP;
        assert_eq!(moved(Part::Start, 9 * STEP), range(end - STEP, end));
        assert_eq!(moved(Part::End, -9 * STEP), range(1_000, 1_000 + STEP));
        assert_eq!(moved(Part::End, 7), range(1_000, end + 7));
    }

    #[test]
    fn a_short_loop_off_the_grid_still_lands_on_it() {
        let old = range(STEP / 2, STEP / 2 + STEP);
        for grid in [GridSize::Bar, GridSize::Quarter, GridSize::Sixteenth] {
            for by in [-STEP, 0, STEP, 40 * STEP] {
                for part in [Part::Start, Part::End, Part::Body] {
                    let new = moved_loop(old, part, by, grid, false);
                    assert!(new.start >= 0 && new.length >= STEP, "{part:?} {by}");
                }
            }
        }
    }
}

#[cfg(test)]
mod sound_name_tests {
    use super::{FileState, name_of};

    #[test]
    fn a_clip_that_cannot_be_played_says_why_after_its_name() {
        let words = |state| name_of("Vocal", &state);
        assert_eq!(words(FileState::Reading), "Vocal · Reading…");
        assert_eq!(words(FileState::Missing), "Vocal · Missing");
        assert_eq!(words(FileState::Damaged), "Vocal · Damaged");
    }
}
