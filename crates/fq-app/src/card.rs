//! One device as a card: a line at the top with its name, and its pictures and controls
//! below. Each card is as high as the panel allows, and as wide as it needs.

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    graph, look,
    tree::{
        Action, Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget, WidgetId,
    },
};

use crate::{
    compressor_panel,
    control::{Block, CELL, CONTROL_GAP, Cell, MAIN_HEIGHT, ROW_GAP, drop_in, wrap},
    filter_panel::{Parts, TAB_ROW},
    level, limiter_panel, soften_panel,
    song_area::draw_text,
    synth_cards::Core,
    track_list::shorten,
    wave_now,
};

pub const RADIUS: f32 = 8.0;
/// The line at the top, with the name.
pub const HEADER: f32 = 40.0;
/// How thick lines are.
const LINE: f32 = 1.0;
/// The edge of a card that is lit, which lines stop at.
const EDGE: f32 = 1.5;
/// The edge while only what the effect changes is heard.
const HEARS_EDGE: f32 = 3.0;
/// On each side of what a card holds.
pub const SIDE: f32 = 16.0;
const ABOVE: f32 = 10.0;
const BELOW: f32 = 8.0;
/// Between the pictures and the dials.
const BETWEEN: f32 = 10.0;
/// The least height of a picture, with the words below it.
const LEAST_PICTURE: f32 = 56.0 + graph::WORDS;
/// Two lines of dials are used from this height of a picture.
const GOOD_PICTURE: f32 = 100.0 + graph::WORDS;
/// Of a picture.
const PICTURE_WIDTH: f32 = 236.0;
/// The lowest a card can be. With less room, the panel scrolls.
pub const LEAST_HEIGHT: f32 = HEADER + ABOVE + LEAST_PICTURE + BETWEEN + MAIN_HEIGHT + BELOW;

/// On each side of an upright line.
const BESIDE_LINE: f32 = 16.0;
/// Above and below a line between groups of controls.
const ABOVE_LINE: f32 = 8.0;
/// The widest a group can be before its controls go on another line.
const GROUP_WIDTH: f32 = 440.0;

/// With room for two lines of dials, and for one.
const PAD_WIDTHS: [f32; 2] = [98.0, 82.0];
const PAD_GAP: f32 = 8.0;
const PADS_ACROSS: usize = 3;
/// In a low card, a drum with more controls than this has them all in one line. If that is too
/// wide for the panel, they make two lines in place of its picture, and the pads make fewer
/// columns. Each pad still shows its drum's shape.
const FEW_CONTROLS: usize = 3;
const CROWDED_PADS_ACROSS: usize = 2;
/// An effect with more controls than this does the same.
const MOST_IN_LINE: usize = 5;
/// The most that are in two lines when there is room for a third.
const MOST_IN_TWO_LINES: usize = 8;
/// The room that is left between those two lines.
const CROWDED_GAP: f32 = 2.0;
/// Of the part that has the chosen drum, in the same two cases.
const DRUM_WIDTHS: [f32; 2] = [320.0, 288.0];

/// For a drum's name, at the end of the top line.
const NAME_ROOM: f32 = 80.0;

/// How wide things in the top line are. Words are as wide as they need.
const SWITCH: f32 = 20.0;
const MENU: f32 = 24.0;
const STEP: f32 = 22.0;
const LIST: f32 = 190.0;
/// Of an effect's list, whose names are short.
const SHORT_LIST: f32 = 150.0;
const HEAR: f32 = 24.0;
/// The widest that the name of a file makes a card.
const FILE: f32 = 180.0;
const FILE_GAP: f32 = 12.0;
const TOOL_GAP: f32 = 4.0;
/// On each side of the wave that a synth makes now.
const WAVE_GAP: f32 = 16.0;
const NAME_PADDING: f32 = 8.0;
/// Between a name and what comes after it.
const WORD_GAP: f32 = 4.0;
const DOT: f32 = 10.0;
/// How far a press moves before it lifts the card.
const LIFT: f32 = 6.0;

/// What is in the line at the top.
#[derive(Default)]
pub struct Header {
    /// Turns it on or off.
    pub switch: Option<WidgetId>,
    pub name: Option<WidgetId>,
    /// The sound before, the list of sounds and the sound after.
    pub sounds: Option<[WidgetId; 3]>,
    /// The wave that a synth makes now, in the room that is left after the list of sounds.
    pub wave: Option<WidgetId>,
    /// The ready-made settings of an effect, left of its menu.
    pub list: Option<WidgetId>,
    /// The name of a sound file, and a few words about it.
    pub file: Option<[WidgetId; 2]>,
    /// At the right, as wide as their words.
    pub words: Vec<WidgetId>,
    pub menu: Option<WidgetId>,
    /// The tabs of a low panel, after its name.
    pub tabs: Option<WidgetId>,
}

/// What is below it.
#[derive(Default)]
pub enum Body {
    #[default]
    Empty,
    /// Why there is nothing to turn.
    Message(WidgetId),
    Controls {
        pictures: Vec<WidgetId>,
        cells: Vec<Cell>,
        /// More controls, in groups at the right.
        blocks: Vec<Block>,
        more: bool,
    },
    Drums(Box<Drums>),
    /// One picture with its types and dials.
    Panel(Box<Parts>),
    /// A compressor's picture with its buttons and dials.
    Compressor(Box<compressor_panel::Parts>),
    /// A limiter's picture with its dials.
    Limiter(Box<limiter_panel::Parts>),
    /// Soften S's picture with its button and dials.
    Soften(Box<soften_panel::Parts>),
    /// The waves of a synth, and how each note goes.
    Core(Box<Core>),
}

pub struct Drums {
    pub pads: Vec<WidgetId>,
    pub picture: WidgetId,
    /// Every drum's name, and its controls.
    pub names: Vec<WidgetId>,
    pub cells: Vec<Vec<Cell>>,
    /// Plays the chosen one.
    pub hear: WidgetId,
    pub chosen: usize,
}

#[derive(Default)]
pub struct Card {
    pub header: Header,
    pub body: Body,
    /// How loud the sound is after the device, down the right side.
    pub meter: Option<WidgetId>,
    /// It is the effect that was chosen last.
    pub lit: bool,
    /// Its picture is at least this wide, if the panel is. Its main dials make one line, so
    /// that the picture has the rest of the height.
    pub wide: Option<f32>,
    /// Only what the effect changes is heard.
    pub hears_change: bool,
    /// Measured from the card's top left corner.
    pub lines: Vec<Rect>,
}

/// How the height of a card is shared.
#[derive(Clone, Copy)]
struct Shares {
    /// Of everything below the top line.
    inside: f32,
    /// Lines of dials.
    rows: usize,
    picture: f32,
}

fn dials(rows: usize) -> f32 {
    rows as f32 * MAIN_HEIGHT + rows.saturating_sub(1) as f32 * ROW_GAP
}

impl Shares {
    fn new(height: f32) -> Self {
        let inside = height - HEADER - ABOVE - BELOW;
        let left = |rows| inside - BETWEEN - dials(rows);
        let rows = if left(2) >= GOOD_PICTURE { 2 } else { 1 };
        Self {
            inside,
            rows,
            picture: left(rows).max(0.0),
        }
    }
}

/// The columns that controls make in this many lines, and how wide each is.
fn columns(cells: &[Cell], rows: usize) -> Vec<f32> {
    let across = cells.len().div_ceil(rows).max(1);
    let column = |i| cells.iter().skip(i).step_by(across);
    let widths = (0..across).map(|i| column(i).map(Cell::width).fold(0.0, f32::max));
    widths.collect()
}

/// The least width of these columns.
fn width_of(columns: &[f32]) -> f32 {
    columns.iter().map(|width| width + CONTROL_GAP).sum()
}

/// Puts controls in columns, with equal room around each column.
fn lay_cells(ctx: &mut LayoutCtx, cells: &[Cell], columns: &[f32], area: Rect, row_gap: f32) {
    let gap = (area.w - columns.iter().sum::<f32>()) / columns.len() as f32;
    let mut y = area.y;
    for line in cells.chunks(columns.len()) {
        let mut x = area.x + gap / 2.0;
        for (cell, width) in line.iter().zip(columns) {
            let down = match cell {
                Cell::Main(_) => 0.0,
                _ => (MAIN_HEIGHT - CELL) / 2.0,
            };
            cell.lay_out(ctx, *width, x, y + down);
            x += width + gap;
        }
        y += MAIN_HEIGHT + row_gap;
    }
}

/// How much room there is below the top line of a card this high.
pub fn inside(height: f32) -> f32 {
    Shares::new(height).inside
}

impl Card {
    /// How thick the blue edge is, if it has one.
    fn edge(&self) -> f32 {
        if self.hears_change { HEARS_EDGE } else { EDGE }
    }

    /// Puts the top line in place, in a card this wide. Without a width, only returns how
    /// much it wants.
    fn lay_header(&self, ctx: &mut LayoutCtx, card: Option<f32>) -> f32 {
        let all = |w: f32| Size::new(w, look::CONTROL_HEIGHT);
        let top = (HEADER - look::CONTROL_HEIGHT) / 2.0;
        let Header {
            switch,
            name,
            sounds,
            wave,
            list,
            file,
            words,
            menu,
            tabs,
        } = &self.header;
        let start = if switch.is_some() {
            SIDE - (SWITCH - DOT) / 2.0
        } else {
            SIDE - NAME_PADDING
        };
        let mut right = 0.0;
        let word_widths: Vec<_> = words
            .iter()
            .map(|id| ctx.layout_child(*id, all(f32::INFINITY)).w)
            .collect();
        right += word_widths.iter().sum::<f32>();
        if list.is_some() {
            right += SHORT_LIST + TOOL_GAP;
        }
        if menu.is_some() {
            right += MENU;
        }
        let end = SIDE - NAME_PADDING;
        let mut x = start;
        if let Some(switch) = switch {
            drop_in(ctx, *switch, all(SWITCH), x, top);
            x += SWITCH;
        }
        let name_width = name.map_or(0.0, |name| ctx.layout_child(name, all(f32::INFINITY)).w);
        let tab_size = tabs.map(|tabs| ctx.layout_child(tabs, Size::new(f32::INFINITY, TAB_ROW)));
        let tabs_width = tab_size.map_or(0.0, |size| size.w + TOOL_GAP);
        let sounds_width = sounds.map_or(0.0, |_| 2.0 * STEP + LIST + TOOL_GAP);
        let any = Size::new(f32::INFINITY, look::CONTROL_HEIGHT);
        let file_sizes = file.map(|ids| ids.map(|id| ctx.layout_child(id, any)));
        let file_width = file_sizes.map_or(0.0, |[file, about]| {
            file.w.min(FILE) + FILE_GAP + about.w + FILE_GAP
        });
        let after = sounds_width + file_width + tabs_width;
        let wanted = x + name_width + after + TOOL_GAP + right + end;
        let Some(width) = card else { return wanted };
        if let Some(name) = name {
            // An effect can be dragged by all of its top line.
            let room = if sounds.is_none() && menu.is_some() && tabs.is_none() {
                width - end - right - x
            } else {
                name_width
            };
            drop_in(ctx, *name, all(room.max(0.0)), x, top);
            x += name_width;
        }
        if let (Some(tabs), Some(size)) = (tabs, tab_size) {
            drop_in(ctx, *tabs, size, x + TOOL_GAP, (HEADER - size.h) / 2.0);
        }
        if let Some([before, list, after]) = sounds {
            x += TOOL_GAP;
            drop_in(ctx, *before, all(STEP), x, top);
            drop_in(ctx, *list, all(LIST), x + STEP, top);
            drop_in(ctx, *after, all(STEP), x + STEP + LIST, top);
            let start = x + 2.0 * STEP + LIST + WAVE_GAP;
            let room = width - end - right - WAVE_GAP - start;
            // One that is not laid out is hidden.
            if let Some(wave) = wave.filter(|_| room >= wave_now::WIDTHS[0]) {
                let size = Size::new(room.min(wave_now::WIDTHS[1]), wave_now::HEIGHT);
                drop_in(ctx, wave, size, start, (HEADER - size.h) / 2.0);
            }
        }
        if let (Some([file, about]), Some([_, about_size])) = (file, file_sizes) {
            // The words after it always show. Only the name of the file is cut.
            let room = width - end - right - TOOL_GAP - 2.0 * FILE_GAP - about_size.w - x;
            let max = Size::new(room.max(0.0), look::CONTROL_HEIGHT);
            let size = ctx.layout_child(*file, max);
            let down = |size: Size| (HEADER - size.h) / 2.0;
            ctx.place_child(*file, x, down(size));
            x += size.w + FILE_GAP;
            ctx.layout_child(*about, about_size);
            ctx.place_child(*about, x, down(about_size));
        }
        let mut x = width - end - right;
        if let Some(list) = list {
            drop_in(ctx, *list, all(SHORT_LIST), x, top);
            x += SHORT_LIST + TOOL_GAP;
        }
        for (id, width) in words.iter().zip(word_widths) {
            let size = ctx.layout_child(*id, all(width));
            ctx.place_child(*id, x, (HEADER - size.h) / 2.0);
            x += width;
        }
        if let Some(menu) = menu {
            drop_in(ctx, *menu, all(MENU), x, top);
        }
        wanted
    }

    /// Puts everything below the top line in place. Returns the width of the card, and how
    /// much of it the top line uses.
    fn lay_body(&mut self, ctx: &mut LayoutCtx, max: Size, header: f32) -> [f32; 2] {
        let mut shares = Shares::new(max.h);
        if self.wide.is_some() {
            shares.rows = 1;
            shares.picture = (shares.inside - BETWEEN - dials(1)).max(0.0);
        }
        let top = HEADER + ABOVE;
        match &self.body {
            Body::Empty => [header; 2],
            Body::Message(message) => {
                let size = ctx.layout_child(*message, Size::new(f32::INFINITY, f32::INFINITY));
                ctx.place_child(*message, SIDE, top);
                [header.max(size.w + 2.0 * SIDE); 2]
            }
            Body::Controls {
                pictures,
                cells,
                blocks,
                more,
            } => {
                let room = max.w - 2.0 * SIDE;
                // A card with very many makes a third line, if its pictures stay a good size.
                let three = shares.inside - BETWEEN - dials(3);
                let has_three = cells.len() > MOST_IN_TWO_LINES && three >= GOOD_PICTURE;
                let (rows, picture) = if has_three && blocks.is_empty() {
                    (3, three)
                } else {
                    (shares.rows, shares.picture)
                };
                let mut columns = columns(cells, rows);
                // In a low card, controls that are too wide for the panel in one line make
                // two in place of the pictures. Those are not laid out, which hides them.
                let is_crowded = cells.len() > MOST_IN_LINE
                    && rows == 1
                    && blocks.is_empty()
                    && columns.iter().sum::<f32>() > room;
                let (pictures, row_gap) = if is_crowded {
                    columns = self::columns(cells, 2);
                    (&[][..], CROWDED_GAP)
                } else {
                    (&pictures[..], ROW_GAP)
                };
                let count = pictures.len() as f32;
                let beside = match self.wide {
                    Some(wide) => wide.min(room),
                    None => PICTURE_WIDTH * count + SIDE * (count - 1.0).max(0.0),
                };
                // One that is a little too wide for the panel loses the room between its
                // controls, so that all of it can be seen.
                let (spaced, tight) = (width_of(&columns), columns.iter().sum::<f32>());
                let dials = if spaced > room && tight <= room {
                    room
                } else {
                    spaced
                };
                let width = dials.max(beside).max(header - 2.0 * SIDE);
                let mut y = top;
                if count > 0.0 {
                    let each = (width - SIDE * (count - 1.0)) / count;
                    for (i, id) in pictures.iter().enumerate() {
                        let x = SIDE + i as f32 * (each + SIDE);
                        drop_in(ctx, *id, Size::new(each, picture), x, y);
                    }
                    y += picture + BETWEEN;
                }
                lay_cells(
                    ctx,
                    cells,
                    &columns,
                    Rect::new(SIDE, y, width, 0.0),
                    row_gap,
                );
                let end = SIDE + width;
                if *more && !blocks.is_empty() {
                    // The button that hides them stays where it was.
                    let last = lay_blocks(ctx, blocks, end, shares.inside, &mut self.lines);
                    [last + SIDE, end + SIDE]
                } else {
                    [end + SIDE; 2]
                }
            }
            Body::Panel(panel) => {
                let width = panel.lay_out(ctx, top, shares.inside);
                [width, width.max(header)]
            }
            Body::Compressor(compressor) => {
                let width = compressor.lay_out(ctx, top, shares.inside);
                [width, width.max(header)]
            }
            Body::Limiter(limiter) => {
                let width = limiter.lay_out(ctx, top, shares.inside);
                [width, width.max(header)]
            }
            Body::Soften(soften) => {
                let width = soften.lay_out(ctx, top, shares.inside);
                [width, width.max(header)]
            }
            Body::Core(core) => {
                let width = core.lay_out(ctx, top, shares.inside, &mut self.lines);
                [width.max(header); 2]
            }
            Body::Drums(drums) => {
                // A list of kits takes the top line past the pads, so the words stay next to
                // it, and the chosen drum's name goes to the other end.
                let taken = self.header.sounds.map_or(0.0, |_| header);
                let width = lay_drums(ctx, drums, shares, max.w, taken, &mut self.lines);
                [width, if taken > 0.0 { taken } else { width }]
            }
        }
    }
}

/// Puts groups of controls below each other, in as many columns as they need. Returns
/// where the last one ends.
fn lay_blocks(
    ctx: &mut LayoutCtx,
    blocks: &[Block],
    start: f32,
    height: f32,
    lines: &mut Vec<Rect>,
) -> f32 {
    let top = HEADER + ABOVE;
    let sizes: Vec<_> = blocks.iter().map(|block| block.size(GROUP_WIDTH)).collect();
    // The same as for a line across, but downwards.
    let gap = 2.0 * ABOVE_LINE + LINE;
    let places = wrap(sizes.iter().map(|size| size.h), gap, height);
    let mut x = start;
    let columns = places.last().map_or(0, |(_, column)| column + 1);
    for column in 0..columns {
        let here = || (0..blocks.len()).filter(|i| places[*i].1 == column);
        lines.push(Rect::new(x + BESIDE_LINE, top, LINE, height));
        x += 2.0 * BESIDE_LINE + LINE;
        let width = here().map(|i| sizes[i].w).fold(0.0, f32::max);
        for i in here() {
            let y = top + places[i].0;
            if places[i].0 > 0.0 {
                lines.push(Rect::new(x, y - ABOVE_LINE - LINE, width, LINE));
            }
            blocks[i].lay_out(ctx, GROUP_WIDTH, x, y);
        }
        x += width;
    }
    x
}

/// How far the pads go from the left of the card, and where the chosen drum starts.
fn after_pads(across: usize, pad: f32) -> (f32, f32) {
    let across = across as f32;
    let end = SIDE + across * pad + (across - 1.0) * PAD_GAP;
    (end, end + 2.0 * BESIDE_LINE + LINE)
}

/// Returns the width of the card. `room` is how much of it shows without scrolling, and
/// `taken` is how much of the top line the list of kits and its words use.
fn lay_drums(
    ctx: &mut LayoutCtx,
    drums: &Drums,
    shares: Shares,
    room: f32,
    taken: f32,
    lines: &mut Vec<Rect>,
) -> f32 {
    let top = HEADER + ABOVE;
    let is_low = usize::from(shares.rows == 1);
    let (pad, drum) = (PAD_WIDTHS[is_low], DRUM_WIDTHS[is_low]);
    // Every drum has as much room as the widest, so that nothing moves between them.
    let width_in = |rows| {
        let widths = drums.cells.iter().map(|c| width_of(&columns(c, rows)));
        widths.fold(drum, f32::max)
    };
    let is_crowded = shares.rows == 1
        && drums.cells.iter().any(|c| c.len() > FEW_CONTROLS)
        && after_pads(PADS_ACROSS, pad).1 + width_in(1) + SIDE > room;
    let across = if is_crowded {
        CROWDED_PADS_ACROSS
    } else {
        PADS_ACROSS
    };
    let rows = drums.pads.len().div_ceil(across).max(1);
    let high = (shares.inside - PAD_GAP * (rows - 1) as f32) / rows as f32;
    for (i, id) in drums.pads.iter().enumerate() {
        let x = SIDE + (i % across) as f32 * (pad + PAD_GAP);
        let y = top + (i / across) as f32 * (high + PAD_GAP);
        drop_in(ctx, *id, Size::new(pad, high), x, y);
    }
    let (end, x) = after_pads(across, pad);
    lines.push(Rect::new(
        end + BESIDE_LINE,
        HEADER,
        LINE,
        HEADER.max(shares.inside + ABOVE + BELOW),
    ));

    let cells = &drums.cells[drums.chosen];
    // A few of them look better in one line, however much room there is.
    let rows = if cells.len() <= FEW_CONTROLS {
        1
    } else if is_crowded {
        2
    } else {
        shares.rows
    };
    let width = width_in(rows).max(taken + NAME_ROOM + HEAR - x);
    let middle = (HEADER - look::CONTROL_HEIGHT) / 2.0;
    // Against the button, so that it stays put when a word shows beside the list.
    let any = Size::new(f32::INFINITY, look::CONTROL_HEIGHT);
    let name = ctx.layout_child(drums.names[drums.chosen], any);
    let at = x + width - HEAR - name.w;
    let at = if taken > 0.0 { at } else { x };
    ctx.place_child(drums.names[drums.chosen], at, (HEADER - name.h) / 2.0);
    let hear = Size::new(HEAR, look::CONTROL_HEIGHT);
    drop_in(ctx, drums.hear, hear, x + width - HEAR, middle);
    let columns = columns(cells, rows);
    if is_crowded {
        // The picture is not laid out, which hides it.
        let area = Rect::new(x, top, width, 0.0);
        lay_cells(ctx, cells, &columns, area, CROWDED_GAP);
    } else {
        let picture = (shares.inside - BETWEEN - dials(rows)).max(0.0);
        drop_in(ctx, drums.picture, Size::new(width, picture), x, top);
        let area = Rect::new(x, top + picture + BETWEEN, width, 0.0);
        lay_cells(ctx, cells, &columns, area, ROW_GAP);
    }
    x + width + SIDE
}

impl Widget for Card {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        self.lines.clear();
        if let Body::Panel(panel) = &self.body {
            let is_low = panel.is_low(Shares::new(max.h).inside);
            self.header.tabs = panel.tabs.filter(|_| is_low);
        }
        let header = self.lay_header(ctx, None);
        let [width, first] = self.lay_body(ctx, max, header);
        self.lay_header(ctx, Some(first));
        if let Some(meter) = self.meter {
            let top = HEADER + ABOVE;
            let size = Size::new(level::WIDTH, max.h - top - BELOW);
            let x = width - level::WIDTH - self.edge();
            drop_in(ctx, meter, size, x, top);
        }
        let edge = self.edge();
        self.lines
            .push(Rect::new(edge, HEADER - LINE, width - 2.0 * edge, LINE));
        Size::new(width, max.h)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let is_blue = self.lit || self.hears_change;
        scene.push(Primitive::Quad {
            rect: area,
            radius: RADIUS,
            fill: theme.card(),
            border: if is_blue { self.edge() } else { 1.0 },
            border_color: if is_blue {
                theme.accent()
            } else {
                theme.bar_line()
            },
        });
        for line in &self.lines {
            let line = Rect::new(area.x + line.x, area.y + line.y, line.w, line.h);
            scene.fill(line, 0.0, theme.bar_line());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// A device's name. A press chooses the device, and dragging an effect's name moves it.
pub struct Name {
    pub text: String,
    pub on: bool,
    /// The place of a track's colour, and which of a synth's waves it has the colour of.
    pub wave: Option<(u8, usize)>,
    /// A few words after it, in the colour of the track with this place.
    after: Option<(String, u8)>,
    after_shaped: Option<TextLayout>,
    moves: bool,
    /// Knows when it is pressed.
    button: Button,
    /// Where a press began, and whether it lifted the card.
    pressed: Option<([f32; 2], bool)>,
    shaped: Option<TextLayout>,
}

impl Name {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            on: true,
            wave: None,
            after: None,
            after_shaped: None,
            moves: false,
            button: Button::new(text),
            pressed: None,
            shaped: None,
        }
    }

    /// It can be dragged. Sends [`Action::Lifted`], and [`Action::Dropped`] at the end.
    pub fn that_moves(mut self) -> Self {
        self.moves = true;
        self
    }

    /// Returns whether that is a change.
    pub fn show(&mut self, text: &str, on: bool) -> bool {
        let changed = self.text != text || self.on != on;
        if self.text != text {
            self.text = text.into();
            self.button = Button::new(text);
            self.shaped = None;
        }
        self.on = on;
        changed
    }

    /// Returns whether that is a change.
    pub fn show_after(&mut self, after: Option<(String, u8)>) -> bool {
        let changed = self.after != after;
        if changed {
            (self.after, self.after_shaped) = (after, None);
        }
        changed
    }

    #[cfg(test)]
    pub fn after(&self) -> &str {
        self.after.as_ref().map_or("", |(words, _)| words)
    }
}

impl Widget for Name {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let text = self
            .shaped
            .get_or_insert_with(|| ctx.text.layout(&self.text, look::STRONG_TEXT, None));
        let after = self.after.as_ref().map_or(0.0, |(words, _)| {
            let shape = || ctx.text.layout(words, look::STRONG_TEXT, None);
            WORD_GAP + self.after_shaped.get_or_insert_with(shape).width()
        });
        // The card first asks how much it wants.
        let width = if max.w.is_finite() {
            max.w
        } else {
            text.width() + after + 2.0 * NAME_PADDING
        };
        Size::new(width, max.h)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match (event, self.pressed) {
            (Event::PointerDown { point, .. }, _) if self.moves => {
                self.pressed = Some((*point, false));
            }
            (Event::PointerMove { point }, Some((from, lifted))) => {
                let far = (point[0] - from[0]).abs() > LIFT || (point[1] - from[1]).abs() > LIFT;
                if lifted || far {
                    self.pressed = Some((from, true));
                    let _ = self.button.event(ctx, &Event::PointerCancel);
                    ctx.emit(Action::Lifted(point[0]));
                    return Handled::Yes;
                }
            }
            (Event::PointerUp { .. } | Event::PointerCancel, Some((_, lifted))) => {
                self.pressed = None;
                if lifted {
                    let done = matches!(event, Event::PointerUp { .. });
                    ctx.emit(Action::Dropped(done));
                    return Handled::Yes;
                }
            }
            _ => {}
        }
        self.button.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let pressed = self.button.pressed(ctx);
        if pressed > 0.0 {
            let fill = theme.card().mix(theme.control_pressed(), pressed);
            scene.fill(area, look::RADIUS, fill);
        }
        if let Some(text) = &self.shaped {
            let color = match self.wave {
                _ if !self.on => theme.faint_text(),
                Some((color, wave)) => theme.wave(color, wave),
                None => theme.text(),
            };
            let x = area.x + NAME_PADDING;
            scene.push_clip(area);
            draw_text(scene, text, Rect { x, ..area }, color);
            if let (Some(after), Some((_, track))) = (&self.after_shaped, &self.after) {
                let x = x + text.width() + WORD_GAP;
                let color = if self.on { theme.track(*track) } else { color };
                draw_text(scene, after, Rect { x, ..area }, color);
            }
            scene.pop_clip();
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.pressed.is_some_and(|(_, lifted)| lifted) {
            PointerShape::Grabbing
        } else {
            self.button.pointer_shape(at)
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}

/// The name of a file, which ends in "…" if there is no room for all of it.
#[derive(Default)]
pub struct FileName {
    text: String,
    /// The room it was cut for.
    shaped: Option<(f32, TextLayout)>,
}

impl FileName {
    /// Returns whether that is a change.
    pub fn show(&mut self, text: &str) -> bool {
        let changed = self.text != text;
        if changed {
            self.text = text.into();
            self.shaped = None;
        }
        changed
    }
}

impl Widget for FileName {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let text = match self.shaped.take() {
            Some((room, text)) if room == max.w => text,
            _ => shorten(&self.text, look::STRONG_TEXT, max.w, ctx.text).1,
        };
        let size = Size::new(text.width().min(max.w), text.height().min(max.h));
        self.shaped = Some((max.w, text));
        size
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        if let Some((_, text)) = &self.shaped {
            scene.push_clip(ctx.rect());
            draw_text(scene, text, ctx.rect(), ctx.theme().text());
            scene.pop_clip();
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        node.set_value(self.text.as_str());
    }
}

/// A dot that is filled while the effect is on, and hollow while it is off.
pub struct Switch {
    pub on: bool,
    button: Button,
}

impl Switch {
    pub fn new(on: bool) -> Self {
        let button = Button::new("On or off");
        Self { on, button }
    }
}

impl Widget for Switch {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        self.button.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let dot = Rect::new(
            area.x + (area.w - DOT) / 2.0,
            area.y + (area.h - DOT) / 2.0,
            DOT,
            DOT,
        );
        if ctx.hovered() {
            scene.fill(area, look::RADIUS, theme.control_hovered());
        }
        scene.push(Primitive::Quad {
            rect: dot,
            radius: DOT / 2.0,
            fill: if self.on {
                theme.accent()
            } else {
                Color::TRANSPARENT
            },
            border: if self.on { 0.0 } else { 1.5 },
            border_color: theme.faint_text(),
        });
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.button.pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}
