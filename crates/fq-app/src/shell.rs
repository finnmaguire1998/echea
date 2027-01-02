//! Where everything in the window goes: the top bar, the song, one panel below
//! it and the status line, with thin lines between them.

use fq_gfx::{Rect, Scene};
use fq_ui::look::ICON_BUTTON_WIDTH;
use fq_ui::{
    REFLOW, accesskit, look,
    menu::MenuButton,
    progress,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget, WidgetId,
    },
};

use std::time::Instant;

use crate::{instruments, rail, reshape_panel, studio::info_line, track_list::shorten};

/// Between the sides of the window and the text and controls nearest to them.
pub const MARGIN: f32 = 12.0;
/// Space between things that do not belong together.
pub const GAP: f32 = 16.0;
/// The top bar, which is also the window's title bar.
pub const BAR_HEIGHT: f32 = 52.0;
/// Between the groups in the top bar, when there is no more room than that.
const LEAST_GAP: f32 = 8.0;
/// The least of the top bar that stays empty after the key before the middle closes up.
const ROOM_TO_GRAB: f32 = 44.0;
/// The least room that the song's name keeps, before a button of the top bar gives way.
const LEAST_NAME: f32 = 80.0;
/// And how far left of the middle of the window playback is pushed at most, before it does.
const MOST_OFF_CENTRE: f32 = 24.0;
/// Between the position and its time.
const TIME_GAP: f32 = 8.0;
/// With less room than this for the song's name, a mark says that it was edited.
const WORD_ROOM: f32 = 160.0;
const STATUS_HEIGHT: f32 = 28.0;
/// Low enough for a whole focus ring above the bottom of the window.
const STATUS_CONTROL: f32 = STATUS_HEIGHT - 2.0 * look::RING_REACH;
pub const START_EMPTY_WIDTH: f32 = 88.0;
pub const SHARE_WIDTH: f32 = 52.0;
/// The button at the left of the status line.
pub const KEYS_WIDTH: f32 = 46.0;
/// The button that shows the sound output, in a window this wide or wider.
pub const OUTPUT_WIDTH: f32 = 216.0;
const WIDE_STATUS: f32 = 1120.0;
/// The same in a narrower one, where only its icon shows.
const OUTPUT_NARROW: f32 = 28.0;
/// Between the grid and the on-screen keys.
const KEYS_GAP: f32 = 8.0;
/// The lines that divide the window. Each is the last point of what is above it, apart
/// from the one below the song, which is the first point of the divider.
const LINE: f32 = 1.0;

const SONG_HEIGHT: f32 = 184.0;
const LEAST_SONG: f32 = 88.0;
/// The song's height as a strip.
pub const STRIP: f32 = 28.0;
/// The line below the song, and how far below it the divider can still be held.
const DIVIDER: f32 = 8.0;
/// The row of tabs.
pub const TABS: f32 = 40.0;
/// The row of tabs is never asked to be narrower than this.
const TABS_LEAST: f32 = 150.0;
/// The tabs move this close together before the second of [`Parts::folding_tools`] is folded.
const TABS_CLOSE: f32 = 200.0;
/// With less than this, the song becomes a strip.
const LEAST_PANEL: f32 = 280.0;
/// How far a key moves the divider.
const KEY_STEP: f64 = 10.0;

/// Something in the top bar, or in the row of tabs.
#[derive(Clone, Copy)]
pub struct BarItem {
    pub id: WidgetId,
    pub width: f32,
    /// Space before whatever comes next.
    pub gap: f32,
}

/// What one tab shows.
#[derive(Clone)]
pub struct Panel {
    /// Gets the whole area, and arranges whatever is inside it.
    pub id: WidgetId,
    /// Takes the keyboard when the panel should have it. Either the same
    /// widget, or a control inside it that is always shown.
    pub focus: WidgetId,
    /// Shown at the right of the row of tabs, before Expand, while this panel is.
    pub tools: Vec<BarItem>,
}

/// Everything the shell arranges. Add the widgets to the tree in this order,
/// because Tab follows it.
#[derive(Clone)]
pub struct Parts {
    /// The strip at the left edge, which chooses what the panel beside it shows.
    pub rail: WidgetId,
    /// The Instruments panel, beside the rail.
    pub instruments: WidgetId,
    /// Behind the window's own buttons. Takes the width that is left.
    pub song_menu: WidgetId,
    /// Centred in the window.
    pub middle: Vec<BarItem>,
    /// The one of `middle` that a menu has instead, where the bar is too narrow for it.
    pub bar_gives_way: WidgetId,
    /// The one of `middle` that only shows while the song plays slower.
    pub slow: WidgetId,
    /// Goes with `bar_gives_way`, and a menu has it too.
    pub speed_menu: WidgetId,
    /// Which of the middle shows where the song is.
    pub position: WidgetId,
    /// The time, after the position in the middle. The first thing to go.
    pub time: BarItem,
    /// After the middle where there is room for it, and else one icon before `right`.
    pub key: BarItem,
    pub right: Vec<BarItem>,
    pub song: WidgetId,
    pub divider: WidgetId,
    pub tabs: WidgetId,
    pub expand: WidgetId,
    /// What each tab shows, in the same order as the tabs.
    pub panels: Vec<Panel>,
    /// The tools that go first if they do not all fit, in this order, because they are in
    /// a menu then.
    /// Goes next, so that the tools after it stay. Find still has what it offers.
    pub gives_way: WidgetId,
    pub folding_tools: [WidgetId; 6],
    /// Gives the panel a window of its own. Left of its tools, where there is room after
    /// them, so that it takes none of theirs.
    pub own_window: BarItem,
    /// Shows and hides the on-screen keys.
    pub show_keys: WidgetId,
    pub status: WidgetId,
    /// The menu of what was right-clicked.
    pub context: WidgetId,
    /// At the right of the status line beside the news of an export.
    pub share: WidgetId,
    /// The menu of ways to share, which opens there.
    pub share_menu: WidgetId,
    /// At the right of the status line while the starter loop's note is shown.
    pub start_empty: WidgetId,
    /// Chooses the sound output, at the right end of the status line.
    pub output: WidgetId,
    /// The two boxes for the bars to export, below the top bar's buttons while open.
    pub bars_box: WidgetId,
    /// The one of `right` that goes where the top bar has no room for it.
    pub export_menu: WidgetId,
    /// Covers the whole window, while it is open.
    pub finder: WidgetId,
    /// The box of Send feedback, which covers everything too.
    pub feedback: WidgetId,
    /// The card of the tour, which is placed wherever it is told to be.
    pub guide: WidgetId,
    /// The window of sound packs, which also covers everything.
    pub packs: WidgetId,
    /// The window of the sounds in the song, which also covers everything.
    pub sounds: WidgetId,
    /// The box of Song details, which covers everything too.
    pub details: WidgetId,
    /// The window of connected knobs and buttons, which covers everything too.
    pub links: WidgetId,
    /// The list of what may be wrong before an export, which covers everything too.
    pub check: WidgetId,
    /// The words in the full window, which cover everything too.
    pub words_full: WidgetId,
}

/// The Instruments panel on its way.
struct Slide {
    /// How much of it showed when it set out.
    from: f32,
    /// `None` until the first layout after it was asked for.
    start: Option<Instant>,
}

/// Arranges the whole window.
pub struct Shell {
    parts: Option<Parts>,
    /// The song plays slower, so the top bar says so.
    slow: bool,
    /// Where the pointer was when the menu of what was right-clicked opened.
    pub context_at: [f32; 2],
    /// Width that the window's own buttons cover in the top left corner.
    window_buttons: f32,
    starter: bool,
    share: bool,
    panel: usize,
    expanded: bool,
    /// The height the user chose for the song. What is shown can be less.
    song_height: f32,
    /// The song's height in the last layout, and the most it could have had.
    /// `None` if it was a strip because of the window's height.
    both: Option<[f32; 2]>,
    /// Tools to leave out, because they mean nothing now.
    unused_tools: Vec<WidgetId>,
    /// The ones of `Parts::folding_tools` that stay with the others for now.
    pinned_tools: Vec<WidgetId>,
    /// The ones of `Parts::folding_tools` that the last layout had no room for.
    folded: Vec<WidgetId>,
    /// The last layout left `Parts::bar_gives_way` out of the top bar.
    bar_folded: bool,
    finder_open: bool,
    bars_open: bool,
    /// The last layout had no room for the menu beside Export.
    export_menu_folded: bool,
    packs_open: bool,
    sounds_open: bool,
    links_open: bool,
    check_open: bool,
    feedback_open: bool,
    details_open: bool,
    /// Where the card of the tour goes, while it shows.
    guide_at: Option<[f32; 2]>,
    words_full: bool,
    /// Whether people want the Instruments panel. It only shows if there is room.
    instruments_open: bool,
    /// The panel is on its way out or in.
    slide: Option<Slide>,
    /// The time that the next frame shows.
    now: Instant,
    /// The width the user chose for it. What is shown can be less.
    instruments_width: f32,
    /// Its width in the last layout, and the most it could have had.
    edge: [f32; 2],
    /// The last layout was wide enough for the panel and its rail.
    wide: bool,
    /// For each panel that has a window of its own, the area of the tree that shows there.
    elsewhere: [Option<Rect>; 3],
    /// The top of each line across the window, apart from the divider's, and where it
    /// starts.
    lines: Vec<(f32, f32)>,
}

impl Shell {
    pub fn new() -> Self {
        Self {
            slow: false,
            parts: None,
            context_at: [0.0; 2],
            window_buttons: 0.0,
            starter: false,
            share: false,
            panel: 0,
            expanded: false,
            song_height: SONG_HEIGHT,
            both: None,
            unused_tools: Vec::new(),
            pinned_tools: Vec::new(),
            folded: Vec::new(),
            bar_folded: false,
            finder_open: false,
            bars_open: false,
            export_menu_folded: false,
            packs_open: false,
            sounds_open: false,
            links_open: false,
            check_open: false,
            feedback_open: false,
            details_open: false,
            guide_at: None,
            words_full: false,
            instruments_open: true,
            slide: None,
            now: Instant::now(),
            instruments_width: instruments::WIDTH,
            edge: [instruments::WIDTH, instruments::MOST_WIDTH],
            wide: false,
            elsewhere: [None; 3],
            lines: Vec::new(),
        }
    }

    /// Call once, after adding the widgets. Until then nothing is shown.
    pub fn set_parts(&mut self, parts: Parts) {
        self.parts = Some(parts);
    }

    /// Leaves room for the window's own buttons in the top left corner.
    pub fn set_window_buttons(&mut self, width: f32) {
        self.window_buttons = width;
    }

    /// Shows the "Start empty" button in the status line.
    pub fn set_starter(&mut self, shown: bool) {
        self.starter = shown;
    }

    /// Whether `Parts::links` covers everything.
    pub fn is_links_open(&self) -> bool {
        self.links_open
    }

    pub fn set_links_open(&mut self, open: bool) {
        self.links_open = open;
    }

    /// Shows the "Share" button in the status line.
    pub fn set_share(&mut self, shown: bool) {
        self.share = shown;
    }

    /// Whether `Parts::packs` covers everything.
    pub fn is_packs_open(&self) -> bool {
        self.packs_open
    }

    pub fn set_packs_open(&mut self, open: bool) {
        self.packs_open = open;
    }

    /// Whether `Parts::check` covers everything.
    pub fn is_check_open(&self) -> bool {
        self.check_open
    }

    pub fn set_check_open(&mut self, open: bool) {
        self.check_open = open;
    }

    /// Whether `Parts::finder` covers everything.
    pub fn is_finder_open(&self) -> bool {
        self.finder_open
    }

    /// Whether the last layout left out `Parts::export_menu`, so the song's menu must
    /// have its choices.
    pub fn is_export_menu_folded(&self) -> bool {
        self.export_menu_folded
    }

    pub fn set_bars_open(&mut self, open: bool) {
        self.bars_open = open;
    }

    pub fn set_finder_open(&mut self, open: bool) {
        self.finder_open = open;
    }

    /// Whether `Parts::sounds` covers everything.
    pub fn is_sounds_open(&self) -> bool {
        self.sounds_open
    }

    pub fn set_sounds_open(&mut self, open: bool) {
        self.sounds_open = open;
    }

    /// Whether `Parts::details` covers everything.
    pub fn is_details_open(&self) -> bool {
        self.details_open
    }

    pub fn set_details_open(&mut self, open: bool) {
        self.details_open = open;
    }

    /// Whether `Parts::feedback` covers everything.
    pub fn is_feedback_open(&self) -> bool {
        self.feedback_open
    }

    pub fn set_feedback_open(&mut self, open: bool) {
        self.feedback_open = open;
    }

    /// Shows the card of the tour with its top left corner here, or not at all.
    pub fn set_guide_at(&mut self, at: Option<[f32; 2]>) {
        self.guide_at = at;
    }

    /// Whether `Parts::words_full` covers everything.
    pub fn is_words_full(&self) -> bool {
        self.words_full
    }

    pub fn set_words_full(&mut self, full: bool) {
        self.words_full = full;
    }

    /// Which panel to show.
    pub fn show_panel(&mut self, index: usize) {
        self.panel = index;
    }

    /// Which panel is being shown.
    pub fn shown_panel(&self) -> usize {
        self.panel
    }

    /// The panel being shown.
    pub fn panel(&self) -> Option<Panel> {
        self.parts.as_ref()?.panels.get(self.panel).cloned()
    }

    /// Lays each panel that has an area here out in a window of its own, and not below the
    /// song.
    pub fn set_elsewhere(&mut self, panels: [Option<Rect>; 3]) {
        self.elsewhere = panels;
    }

    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    pub fn set_expanded(&mut self, expanded: bool) {
        self.expanded = expanded;
    }

    /// Whether the last layout had room for both views, so Expand is shown.
    pub fn can_expand(&self) -> bool {
        self.both.is_some()
    }

    /// Whether the last layout left out this one of `Parts::folding_tools`, so a menu must
    /// have it.
    pub fn is_folded(&self, tool: WidgetId) -> bool {
        self.folded.contains(&tool)
    }

    /// The top bar has the button of a slower speed only while there is one.
    pub fn set_slow(&mut self, slow: bool) {
        self.slow = slow;
    }

    /// Whether the last layout left `Parts::bar_gives_way` out of the top bar.
    pub fn is_bar_folded(&self) -> bool {
        self.bar_folded
    }

    /// Whether the panel is open, and the window is wide enough to show it.
    pub fn instruments_shown(&self) -> bool {
        self.instruments_open && self.wide
    }

    pub fn instruments_open(&self) -> bool {
        self.instruments_open
    }

    pub fn set_instruments_open(&mut self, open: bool) {
        self.instruments_open = open;
        self.slide = None;
    }

    /// Opens or closes the panel, which slides from the side from the next layout on.
    pub fn slide_instruments(&mut self, open: bool) {
        let from = self.instruments_part();
        self.instruments_open = open;
        self.slide = Some(Slide { from, start: None });
    }

    pub fn set_time(&mut self, now: Instant) {
        self.now = now;
    }

    /// Whether the panel is still on its way at this time.
    pub fn is_sliding(&self, now: Instant) -> bool {
        let is_over = |start| now.saturating_duration_since(start) >= REFLOW;
        self.slide
            .as_ref()
            .is_some_and(|slide| !slide.start.is_some_and(is_over))
    }

    /// How much of the panel shows, from none of it to all.
    fn instruments_part(&self) -> f32 {
        let to = if self.instruments_open { 1.0 } else { 0.0 };
        self.slide.as_ref().map_or(to, |slide| {
            let done = slide
                .start
                .map_or(0.0, |start| progress(start, REFLOW, self.now));
            slide.from + (to - slide.from) * done
        })
    }

    pub fn instruments_width(&self) -> f32 {
        self.instruments_width
    }

    pub fn set_instruments_width(&mut self, width: f32) {
        self.instruments_width = width.clamp(instruments::LEAST_WIDTH, instruments::MOST_WIDTH);
    }

    /// Moves the panel's edge right from where it was last laid out, within its limits.
    /// Returns whether it was dragged so far left that the panel is to be put away. It
    /// then opens at its first width.
    pub fn move_instruments_edge(&mut self, by: f32) -> bool {
        let [shown, most] = self.edge;
        // Home asks for the least width by moving without end.
        if by.is_finite() && shown + by < instruments::CLOSE_BELOW {
            self.instruments_width = instruments::WIDTH;
            return true;
        }
        self.instruments_width = (shown + by).clamp(instruments::LEAST_WIDTH, most);
        false
    }

    /// Whether the last layout was wide enough for the Instruments panel.
    pub fn has_room_for_instruments(&self) -> bool {
        self.wide
    }

    /// Keeps these from being folded, and no others.
    pub fn pin(&mut self, tools: Vec<WidgetId>) {
        self.pinned_tools = tools;
    }

    /// Leaves out these tools of a panel, and no others.
    pub fn leave_out(&mut self, tools: Vec<WidgetId>) {
        self.unused_tools = tools;
    }

    /// Moves the divider down from where it was last laid out, within its limits.
    pub fn move_divider(&mut self, by: f32) {
        if let (Some([shown, most]), false) = (self.both, self.expanded) {
            self.song_height = (shown + by).clamp(LEAST_SONG, most);
        }
    }

    /// The middle of the top bar, without what has nothing to show.
    fn middle(&self, parts: &Parts) -> Vec<BarItem> {
        let mut items = parts.middle.clone();
        items.retain(|item| self.slow || item.id != parts.slow);
        items
    }

    fn lay_out_bar(&mut self, parts: &Parts, ctx: &mut LayoutCtx, width: f32) {
        let end = width - MARGIN;
        let mut place = |id, x: f32, wanted: f32| {
            // A very narrow window cuts off whatever does not fit.
            let room = (end - x).clamp(0.0, wanted.max(0.0));
            let size = ctx.layout_child(id, Size::new(room, BAR_HEIGHT));
            ctx.place_child(id, x, (BAR_HEIGHT - size.h) / 2.0);
        };
        let left = MARGIN.max(self.window_buttons);
        self.export_menu_folded = self.is_crowded(parts, width);
        let folded;
        let parts = if self.export_menu_folded {
            let mut right = parts.right.clone();
            right.retain(|item| item.id != parts.export_menu);
            folded = Parts {
                right,
                ..parts.clone()
            };
            &folded
        } else {
            parts
        };
        let right = (end - length(&parts.right)).max(left);
        let mut items = self.middle(parts);
        // With the gaps closed up and only the key's icon, would the name still have room?
        let closed = |items: &[BarItem]| {
            let last = items.len().saturating_sub(1);
            let gap = |(at, item): (usize, &BarItem)| match at == last {
                true => 0.0,
                false => item.gap.min(parts.key.gap),
            };
            let items = items.iter().enumerate();
            items.map(|item| item.1.width + gap(item)).sum::<f32>()
        };
        let icon = ICON_BUTTON_WIDTH + parts.key.gap;
        let whole = closed(&items);
        let most = right - icon - whole;
        let name = most - LEAST_GAP - left;
        let off_centre = ((width - whole) / 2.0).round() - most;
        // Whether the key can still follow these in full, with room to move the window by.
        let key_follows = |whole: f32, last: f32| {
            ((width - whole) / 2.0).round() + whole + last + parts.key.width <= right - ROOM_TO_GRAB
        };
        let gives_way =
            |item: &&BarItem| item.id == parts.bar_gives_way || item.id == parts.speed_menu;
        let spare = items.iter().filter(gives_way);
        let spare: f32 = spare.map(|item| item.width + parts.key.gap).sum();
        let last = items.last().map_or(0.0, |item| item.gap);
        let costs_the_key = !key_follows(whole, last) && key_follows(whole - spare, last);
        self.bar_folded = name < LEAST_NAME || off_centre > MOST_OFF_CENTRE || costs_the_key;
        if self.bar_folded {
            items.retain(|item| item.id != parts.bar_gives_way && item.id != parts.speed_menu);
            // The tempo is then the last of the middle, unless the speed follows it.
            if let Some(last) = items.last_mut().filter(|item| item.id != parts.slow) {
                last.gap = GAP;
            }
        } else if let Some(with_time) = self.with_time(parts, width) {
            items = with_time;
        }
        // Where the key would leave little of the bar to move the window by, the wider gaps of
        // the middle close up, apart from the last.
        let after = |items: &[BarItem]| {
            let whole = length(items);
            let last = items.last().map_or(0.0, |item| item.gap);
            ((width - whole) / 2.0).round() + whole + last
        };
        if after(&items) + parts.key.width > right - ROOM_TO_GRAB {
            for item in items.iter_mut().rev().skip(1) {
                item.gap = item.gap.min(parts.key.gap);
            }
        }
        // And the last one too, if the key would still leave next to nothing.
        if after(&items) + parts.key.width >= right - GAP
            && let Some(last) = items.last_mut()
        {
            last.gap = last.gap.min(parts.key.gap);
        }
        let whole = length(&items);
        let centred = ((width - whole) / 2.0).round();
        let mut middle = centred.min(right - LEAST_GAP - whole).max(left);
        // Where the key has no room after the middle, the middle leaves some for its icon.
        let after_middle = middle + whole + items.last().map_or(0.0, |item| item.gap);
        if after_middle + parts.key.width > right - LEAST_GAP {
            // The icon has room around it, so the tempo can come right up to it.
            let icon = ICON_BUTTON_WIDTH + parts.key.gap;
            middle = middle.min(right - icon - whole).max(left);
        }
        place(parts.song_menu, left, middle - LEAST_GAP - left);
        let mut after = middle;
        for item in &items {
            place(item.id, after, item.width);
            after += item.width + item.gap;
        }
        let mut x = right;
        for item in &parts.right {
            place(item.id, x, item.width);
            x += item.width + item.gap;
        }
        let key = &parts.key;
        if after + key.width <= right - LEAST_GAP {
            place(key.id, after, key.width);
        } else {
            let icon = right - ICON_BUTTON_WIDTH - key.gap;
            place(key.id, icon, ICON_BUTTON_WIDTH);
        }
    }

    /// Whether, even with the middle closed up, too little of the top bar would stay empty
    /// after the key to move the window by.
    fn is_crowded(&self, parts: &Parts, width: f32) -> bool {
        let mut items = parts.middle.clone();
        for item in items.iter_mut().rev().skip(1) {
            item.gap = item.gap.min(parts.key.gap);
        }
        let whole = length(&items);
        let last = items.last().map_or(0.0, |item| item.gap);
        let after_key = ((width - whole) / 2.0).round() + whole + last + parts.key.width;
        after_key > width - MARGIN - length(&parts.right) - ROOM_TO_GRAB
    }

    /// The middle of the top bar with the time in it, if there is room for that without
    /// anything else giving way.
    fn with_time(&self, parts: &Parts, width: f32) -> Option<Vec<BarItem>> {
        let mut items = self.middle(parts);
        let place = items.iter().position(|item| item.id == parts.position)?;
        items[place].gap = TIME_GAP;
        items.insert(place + 1, parts.time);
        let whole = length(&items);
        let centred = ((width - whole) / 2.0).round();
        let left = MARGIN.max(self.window_buttons);
        let right = width - MARGIN - length(&parts.right);
        let after = centred + whole + items.last().map_or(0.0, |item| item.gap);
        let keeps_key = after + parts.key.width <= right - ROOM_TO_GRAB;
        let keeps_name = centred - LEAST_GAP - left >= WORD_ROOM;
        (keeps_key && keeps_name).then_some(items)
    }

    /// Everything between the top bar and the status line.
    fn lay_out_middle(&mut self, parts: &Parts, ctx: &mut LayoutCtx, width: f32, height: f32) {
        // No window of the app is narrower, and the row of tools has enough to do there.
        let real = width >= crate::SMALLEST_WINDOW.0;
        let rail = if self.wide {
            ctx.layout_child(parts.rail, Size::new(rail::WIDTH, height));
            ctx.place_child(parts.rail, 0.0, BAR_HEIGHT);
            rail::WIDTH
        } else {
            0.0
        };
        if let Some(slide) = &mut self.slide {
            slide.start.get_or_insert(self.now);
        }
        if !self.is_sliding(self.now) {
            self.slide = None;
        }
        let shows = self.instruments_open || self.slide.is_some();
        let panel_width = if self.wide && shows {
            let most = (width - rail - instruments::LEAST_BESIDE)
                .clamp(instruments::LEAST_WIDTH, instruments::MOST_WIDTH);
            let shown = self.instruments_width.min(most);
            self.edge = [shown, most];
            ctx.layout_child(parts.instruments, Size::new(shown, height));
            let visible = shown * self.instruments_part();
            ctx.place_child(parts.instruments, rail + visible - shown, BAR_HEIGHT);
            if visible < shown {
                // It comes out from under the rail.
                let area = Rect::new(rail, BAR_HEIGHT, visible, height);
                ctx.cut_child(parts.instruments, area);
            }
            rail + visible
        } else {
            rail
        };
        // Everything else uses what is left.
        let width = (width - panel_width).max(0.0);
        // With every panel in a window of its own, only the row of tabs is below the song.
        // Score and the words have no window, and may still have to show.
        let has_window = self.panel < self.elsewhere.len();
        let all_out = has_window && self.elsewhere.iter().all(Option::is_some);
        let most = height - DIVIDER - TABS - LEAST_PANEL;
        let shown = self.song_height.min(most);
        self.both = (most >= LEAST_SONG && !all_out).then_some([shown, most]);
        let is_strip = !all_out && (self.expanded || self.both.is_none());

        let mut y = BAR_HEIGHT;
        let mut left = height;
        let mut take = |wanted: f32| {
            let (top, height) = (y, wanted.min(left).max(0.0));
            (y, left) = (y + height, left - height);
            (top, height)
        };
        let (top, h) = take(match (all_out, is_strip) {
            (true, _) => height - TABS,
            (false, true) => STRIP,
            (false, false) => shown,
        });
        ctx.layout_child(parts.song, Size::new(width, h));
        ctx.place_child(parts.song, panel_width, top);
        let (top, h) = take(if all_out { 0.0 } else { DIVIDER });
        if !is_strip && !all_out {
            ctx.layout_child(parts.divider, Size::new(width, h));
            ctx.place_child(parts.divider, panel_width, top);
        }
        // The divider draws its own line, so that it can brighten.
        self.lines = vec![(BAR_HEIGHT - LINE, 0.0)];
        self.lines
            .extend((is_strip || all_out).then_some((top, panel_width)));
        let (top, h) = take(TABS);
        self.lines.push((top + h - LINE, panel_width));
        let window = width;
        let width = (window - 2.0 * MARGIN).max(0.0);
        let margin = panel_width + MARGIN;
        let middle = |size: Size| top + (h - size.h) / 2.0;
        let mut room = width;
        if self.both.is_some() {
            let size = ctx.layout_child(parts.expand, Size::new(width, h));
            ctx.place_child(parts.expand, margin + width - size.w, middle(size));
            room = (width - size.w - GAP).max(0.0);
        }
        let panel = parts.panels.get(self.panel);
        let panel = panel.filter(|_| self.elsewhere.get(self.panel).is_none_or(Option::is_none));
        let mut tools = panel.map_or_else(Vec::new, |panel| panel.tools.clone());
        tools.retain(|tool| !self.unused_tools.contains(&tool.id));
        // The tabs move closer together before a tool that cannot be folded is lost.
        let mut folding_tools = parts.folding_tools.to_vec();
        folding_tools.retain(|tool| !self.pinned_tools.contains(tool));
        let stays = |tool: &&BarItem| !folding_tools.contains(&tool.id);
        let stay: Vec<_> = tools.iter().filter(stays).copied().collect();
        let spare = (room - GAP - length(&stay)).max(room.min(TABS_LEAST));
        let mut tabs = ctx.layout_child(parts.tabs, Size::new(spare, h));
        let but_first = |tool: &&BarItem| tool.id != parts.folding_tools[0];
        let most: Vec<_> = tools.iter().filter(but_first).copied().collect();
        let beside = room - GAP - length(&most);
        if (TABS_CLOSE..tabs.w).contains(&beside) {
            tabs = ctx.layout_child(parts.tabs, Size::new(beside, h));
        }
        ctx.place_child(parts.tabs, margin, top);
        self.folded.clear();
        // Tabs that closed up to what is left can come out a hair wider.
        self.fold(parts, &mut tools, room - tabs.w - GAP + 0.01);
        let mut x = margin + room - length(&tools);
        let button = parts.own_window;
        let gap = if tools.is_empty() { 0.0 } else { button.gap };
        if panel.is_some() && real && has_window {
            // The tabs move closer together for it, if that is all it takes. No tool moves.
            let beside = x - margin - GAP - button.width - gap;
            let narrowest = tabs.w > beside
                && ctx
                    .layout_child(parts.tabs, Size::new(beside.max(0.0), h))
                    .w
                    > beside;
            if narrowest {
                ctx.layout_child(parts.tabs, Size::new(spare, h));
            } else {
                let size = ctx.layout_child(button.id, Size::new(button.width, h));
                ctx.place_child(button.id, x - gap - size.w, middle(size));
            }
            // Laying them out again moved them.
            ctx.place_child(parts.tabs, margin, top);
        }
        for tool in tools {
            let size = ctx.layout_child(tool.id, Size::new(tool.width, h));
            ctx.place_child(tool.id, x, middle(size));
            x += tool.width + tool.gap;
        }
        let (top, h) = take(f32::INFINITY);
        if let Some(panel) = panel {
            ctx.layout_child(panel.id, Size::new(window, h));
            ctx.place_child(panel.id, panel_width, top);
        }
        // The line above the status line goes right across.
        self.lines.push((top + h, 0.0));
    }

    /// Leaves out tools until the rest fit in this room.
    fn fold(&mut self, parts: &Parts, tools: &mut Vec<BarItem>, room: f32) {
        let fit = |tools: &[BarItem]| length(tools) <= room;
        for folding in parts.folding_tools {
            if self.pinned_tools.contains(&folding) {
                continue;
            }
            if !fit(tools) && tools.iter().any(|tool| tool.id == folding) {
                tools.retain(|tool| tool.id != folding);
                self.folded.push(folding);
            }
        }
        if !fit(tools) {
            tools.retain(|tool| tool.id != parts.gives_way);
        }
        while !tools.is_empty() && !fit(tools) {
            tools.pop();
        }
    }

    /// Fills the window that a panel has to itself: its tools in a row at the top, if it has
    /// any, and the panel below them.
    fn lay_out_own_window(
        &mut self,
        parts: &Parts,
        ctx: &mut LayoutCtx,
        panel: &Panel,
        area: Rect,
    ) {
        // Below the line under the window's title bar.
        let mut top = area.y + LINE;
        let mut tools = panel.tools.clone();
        tools.retain(|tool| !self.unused_tools.contains(&tool.id));
        if !tools.is_empty() {
            self.fold(parts, &mut tools, (area.w - 2.0 * MARGIN).max(0.0));
            let mut x = area.x + MARGIN;
            for tool in tools {
                let size = ctx.layout_child(tool.id, Size::new(tool.width, TABS));
                ctx.place_child(tool.id, x, top + (TABS - size.h) / 2.0);
                x += tool.width + tool.gap;
            }
            top += TABS;
        }
        let size = Size::new(area.w, (area.y + area.h - top).max(0.0));
        ctx.layout_child(panel.id, size);
        ctx.place_child(panel.id, area.x, top);
    }

    fn lay_out_status(&self, parts: &Parts, ctx: &mut LayoutCtx, window: Size) {
        let place = |ctx: &mut LayoutCtx, id, x, width| {
            let size = ctx.layout_child(id, Size::new(width, STATUS_CONTROL));
            ctx.place_child(id, x, window.h - (STATUS_HEIGHT + size.h) / 2.0);
        };
        let width = (window.w - 2.0 * MARGIN).max(0.0);
        place(ctx, parts.show_keys, MARGIN, KEYS_WIDTH.min(width));
        let left = MARGIN + KEYS_WIDTH + GAP;
        let mut room = (width - KEYS_WIDTH - GAP).max(0.0);
        let (output, before) = if window.w >= WIDE_STATUS {
            (OUTPUT_WIDTH, GAP)
        } else {
            (OUTPUT_NARROW, LEAST_GAP)
        };
        let output = output.min(room);
        place(ctx, parts.output, MARGIN + width - output, output);
        room = (room - before - output).max(0.0);
        if self.starter {
            let button = START_EMPTY_WIDTH.min(room);
            place(ctx, parts.start_empty, left + room - button, button);
            room = (room - GAP - button).max(0.0);
        }
        // Where the button is, or would be, which is where its menu opens.
        let button = SHARE_WIDTH.min(room);
        let at = left + room - button;
        ctx.layout_child(parts.share_menu, Size::new(0.0, 0.0));
        ctx.place_child(parts.share_menu, at, window.h - STATUS_HEIGHT);
        if self.share {
            place(ctx, parts.share, at, button);
            // Close, so that the news of an export fits in the smallest window.
            room = (room - LEAST_GAP - button).max(0.0);
        }
        // A narrow window has no room to spare between "Keys" and that news.
        let closer = match self.share && window.w < WIDE_STATUS {
            true => GAP - LEAST_GAP,
            false => 0.0,
        };
        place(ctx, parts.status, left - closer, room + closer);
    }
}

/// From the start of the first item to the end of the last.
fn length(items: &[BarItem]) -> f32 {
    let gap_after_last = items.last().map_or(0.0, |item| item.gap);
    let lengths = items.iter().map(|item| item.width + item.gap);
    lengths.sum::<f32>() - gap_after_last
}

impl Widget for Shell {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        // Taken out for as long as `self` changes.
        if let Some(parts) = self.parts.take() {
            let height = (max.h - BAR_HEIGHT - STATUS_HEIGHT).max(0.0);
            self.wide = max.w >= instruments::LEAST_WINDOW;
            self.lay_out_bar(&parts, ctx, max.w);
            self.lay_out_middle(&parts, ctx, max.w, height);
            self.lay_out_status(&parts, ctx, max);
            for (panel, area) in parts.panels.iter().zip(self.elsewhere) {
                if let Some(area) = area {
                    self.lay_out_own_window(&parts, ctx, panel, area);
                }
            }
            ctx.layout_child(parts.context, Size::new(0.0, 0.0));
            let [x, y] = self.context_at;
            ctx.place_child(parts.context, x, y);
            if self.bars_open {
                let below = (max.h - BAR_HEIGHT).max(0.0);
                let size = ctx.layout_child(parts.bars_box, Size::new(max.w, below));
                ctx.place_child(parts.bars_box, max.w - MARGIN - size.w, BAR_HEIGHT);
            }
            if let Some([x, y]) = self.guide_at {
                ctx.layout_child(parts.guide, max);
                ctx.place_child(parts.guide, x, y);
            }
            if self.finder_open {
                ctx.layout_child(parts.finder, max);
                ctx.place_child(parts.finder, 0.0, 0.0);
            }
            if self.links_open {
                ctx.layout_child(parts.links, max);
                ctx.place_child(parts.links, 0.0, 0.0);
            }
            if self.packs_open {
                ctx.layout_child(parts.packs, max);
                ctx.place_child(parts.packs, 0.0, 0.0);
            }
            if self.sounds_open {
                ctx.layout_child(parts.sounds, max);
                ctx.place_child(parts.sounds, 0.0, 0.0);
            }
            if self.check_open {
                ctx.layout_child(parts.check, max);
                ctx.place_child(parts.check, 0.0, 0.0);
            }
            if self.feedback_open {
                ctx.layout_child(parts.feedback, max);
                ctx.place_child(parts.feedback, 0.0, 0.0);
            }
            if self.details_open {
                ctx.layout_child(parts.details, max);
                ctx.place_child(parts.details, 0.0, 0.0);
            }
            if self.words_full {
                ctx.layout_child(parts.words_full, max);
                ctx.place_child(parts.words_full, 0.0, 0.0);
            }
            self.parts = Some(parts);
        }
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let window = ctx.rect();
        for (top, left) in &self.lines {
            let line = Rect::new(window.x + left, window.y + top, window.w - left, LINE);
            scene.fill(line, 0.0, ctx.theme().field_edge());
        }
        for (tab, area) in self.elsewhere.into_iter().enumerate() {
            let Some(area) = area else { continue };
            let line = Rect { h: LINE, ..area };
            scene.fill(line, 0.0, ctx.theme().field_edge());
            // The notes have their tools above the grid.
            if tab == 0 {
                let line = Rect::new(area.x, area.y + TABS, area.w, LINE);
                scene.fill(line, 0.0, ctx.theme().field_edge());
            }
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// The song's name in the top bar, which opens a menu of what to do with the song. After a
/// change that is not saved, it says so. Sends [`Action::Chosen`].
pub struct SongMenu {
    pub menu: MenuButton,
    name: String,
    edited: bool,
    /// The width that the menu's texts were last made for.
    fitted: Option<f32>,
}

impl SongMenu {
    pub fn new() -> Self {
        Self {
            menu: MenuButton::new("", Vec::new()),
            name: String::new(),
            edited: false,
            fitted: None,
        }
    }

    /// Returns whether that is a change.
    pub fn show(&mut self, name: String, edited: bool) -> bool {
        let changed = self.name != name || self.edited != edited;
        if changed {
            (self.name, self.edited, self.fitted) = (name, edited, None);
        }
        changed
    }

    /// What the button says, as of the last layout.
    #[cfg(test)]
    pub fn shown(&self) -> String {
        let [name, note] = self.menu.shown();
        format!("{name} {note}").trim_end().into()
    }
}

impl Widget for SongMenu {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.fitted != Some(max.w) {
            self.fitted = Some(max.w);
            self.menu.set_note(match self.edited {
                false => "",
                true if max.w < WORD_ROOM => "•",
                true => "(edited)",
            });
            let room = self.menu.label_room(max.w, ctx.text);
            let (name, _) = shorten(&self.name, look::STRONG_TEXT, room, ctx.text);
            self.menu.set_label(name);
        }
        self.menu.layout(ctx, max)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        self.menu.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.menu.paint(ctx, scene);
    }

    fn paint_popup(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.menu.paint_popup(ctx, scene);
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.menu.pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.menu.access(node);
    }
}

/// The note grid, with the on-screen keys below it, the Reshape or Choose notes panel beside
/// it and a line about the chosen notes above it. Its five children are the grid, the keys,
/// the two panels and the line, in that order.
#[derive(Default)]
pub struct NotesPanel {
    pub show_keys: bool,
    pub show_reshape: bool,
    /// The Choose notes panel takes the same place, and only one of the two shows.
    pub show_choose: bool,
    /// The chosen track holds sound, so its shape takes the place of all of them.
    pub show_wave: bool,
}

impl Widget for NotesPanel {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [grid, keys, reshape, choose, info, wave] = ctx.children()[..] else {
            return max;
        };
        let mut height = max.h;
        if self.show_keys {
            let width = (max.w - 2.0 * MARGIN).max(0.0);
            let size = ctx.layout_child(keys, Size::new(width, max.h));
            height = (max.h - size.h - KEYS_GAP).max(0.0);
            ctx.place_child(keys, MARGIN, max.h - size.h);
        }
        if self.show_wave {
            ctx.layout_child(wave, Size::new(max.w, height));
            ctx.place_child(wave, 0.0, 0.0);
            return max;
        }
        let mut width = max.w;
        let beside_the_grid = if self.show_choose {
            Some(choose)
        } else {
            self.show_reshape.then_some(reshape)
        };
        let beside = reshape_panel::WIDTH.min(max.w);
        if beside_the_grid.is_some() {
            width = max.w - beside;
        }
        // The line takes its height from the grid, unless there is none to give. It goes by
        // the height of the whole panel, so that showing the keys does not move it. Over
        // the grid it keeps clear of the Reshape panel, and above it it has the whole width.
        let low = max.h < info_line::LOW;
        let space = if low { width } else { max.w };
        let line = ctx.layout_child(info, Size::new(space, max.h));
        let below = if low { 0.0 } else { line.h };
        ctx.place_child(info, space - line.w, 0.0);
        if let Some(panel) = beside_the_grid {
            ctx.layout_child(panel, Size::new(beside, height - below));
            ctx.place_child(panel, width, below);
        }
        ctx.layout_child(grid, Size::new(width, height - below));
        ctx.place_child(grid, 0.0, below);
        max
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// The line between the song and the panel, to drag or move with the keys.
///
/// Sends [`Action::ValueChanged`] with how far down to move from where it was
/// last laid out, for [`Shell::move_divider`].
#[derive(Default)]
pub struct Divider {
    /// How far down the divider it is held.
    held: Option<f32>,
}

impl Widget for Divider {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let by = match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                self.held = Some(point[1]);
                ctx.redraw();
                return Handled::Yes;
            }
            Event::PointerMove { point } => match self.held {
                Some(held) => f64::from(point[1] - held),
                None => return Handled::No,
            },
            Event::PointerUp { .. } | Event::PointerCancel => {
                self.held = None;
                ctx.redraw();
                return Handled::Yes;
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => match key {
                Key::Up => -KEY_STEP,
                Key::Down => KEY_STEP,
                Key::Home => f64::NEG_INFINITY,
                Key::End => f64::INFINITY,
                _ => return Handled::No,
            },
            _ => return Handled::No,
        };
        ctx.emit(Action::ValueChanged(by));
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let middle = area.y + LINE / 2.0;
        let line = |thickness| Rect::new(area.x, middle - thickness / 2.0, area.w, thickness);
        if self.held.is_some() || ctx.hovered() {
            scene.fill(line(3.0), 0.0, theme.faint_text());
        } else {
            scene.fill(line(LINE), 0.0, theme.field_edge());
        }
        if ctx.shows_ring() {
            // Inside the window, which the line goes right across.
            let Rect { x, y, w, h } = line(4.0);
            let reach = look::RING_REACH;
            let inside = Rect::new(x + reach, y, (w - 2.0 * reach).max(0.0), h);
            look::ring(scene, theme, inside, 2.0);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::UpDown
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Splitter);
        node.set_label("Height of the song");
    }
}
