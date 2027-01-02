//! The whole song at a glance, above the panel: a ruler, and the list of tracks with the
//! timeline beside it. When there is little height, it is a strip that shows one track.

use fq_gfx::{Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_ui::{
    accesskit,
    look::{self, ICON_BUTTON_WIDTH},
    menu::{MenuButton, MenuItem},
    tree::{
        Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget,
        WidgetId,
    },
};

use crate::{
    shell::{MARGIN, STRIP},
    timeline::{RULER, Shared},
    track_list::{DIVIDE, LEFT, LINE, shorten},
};

/// The width of "Show all", which says how many tracks are left out.
pub const BACK_WIDTH: f32 = 150.0;
/// Between what is in the corner.
const CORNER_GAP: f32 = 4.0;
/// Space above and below the clips in a strip.
pub const STRIP_INSET: f32 = 6.0;
/// The opacity of a muted track's clips.
pub const MUTED: f32 = 0.5;
/// Between the menu and the clips in a strip.
const GAP: f32 = 8.0;
/// The height of the button above the list. The rest is for the ring around it.
const CORNER: f32 = RULER - 2.0 * 2.0;
/// A strip's menu of tracks.
const MENU_WIDTH: f32 = LEFT - GAP - MARGIN;

/// What a [`SongArea`] arranges.
#[derive(Clone, Copy)]
pub struct Parts {
    /// In the corner above the list.
    pub turn_loop: WidgetId,
    /// Shows every track again, while some are left out.
    pub back: WidgetId,
    /// Where part of a name is typed, to show only the tracks that have it.
    pub search: WidgetId,
    pub ruler: WidgetId,
    /// The list of tracks.
    pub list: WidgetId,
    /// In a strip, these take the place of all of those.
    pub menu: WidgetId,
    pub clips: WidgetId,
}

/// Shows either the list of tracks or a strip, depending on its height.
pub struct SongArea {
    timeline: Shared,
    pub parts: Option<Parts>,
    /// Some tracks are left out of the list.
    pub left_out: bool,
    /// Part of a name is being typed.
    pub searching: bool,
}

impl SongArea {
    pub fn new(timeline: Shared) -> Self {
        Self {
            timeline,
            parts: None,
            left_out: false,
            searching: false,
        }
    }
}

impl Widget for SongArea {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let Some(parts) = self.parts else {
            return max;
        };
        let across = (max.w - LEFT - MARGIN).max(0.0);
        if max.h > STRIP {
            let top = (RULER - CORNER) / 2.0;
            let mut left = MARGIN;
            if !self.searching {
                let size = Size::new(ICON_BUTTON_WIDTH, CORNER);
                ctx.layout_child(parts.turn_loop, size);
                ctx.place_child(parts.turn_loop, left, top);
                left += ICON_BUTTON_WIDTH + CORNER_GAP;
            }
            let right = LEFT - GAP - if self.left_out { BACK_WIDTH } else { 0.0 };
            if self.searching {
                let width = right - CORNER_GAP - left;
                ctx.layout_child(parts.search, Size::new(width, CORNER));
                ctx.place_child(parts.search, left, top);
            }
            if self.left_out {
                let size = Size::new(BACK_WIDTH, CORNER);
                ctx.layout_child(parts.back, size);
                ctx.place_child(parts.back, LEFT - GAP - BACK_WIDTH, top);
            }
            ctx.layout_child(parts.ruler, Size::new(across, RULER));
            ctx.place_child(parts.ruler, LEFT, 0.0);
            let list = Size::new(max.w, max.h - RULER);
            // The timeline goes all the way down, however few tracks there are.
            self.timeline.borrow_mut().height = list.h;
            ctx.layout_child(parts.list, list);
            ctx.place_child(parts.list, 0.0, RULER);
            return max;
        }
        let width = MENU_WIDTH.min(max.w);
        let first = if self.searching {
            parts.search
        } else {
            parts.menu
        };
        let size = ctx.layout_child(first, Size::new(width, max.h));
        ctx.place_child(first, MARGIN, (max.h - size.h) / 2.0);
        // The button comes after the clips, so that names keep their room.
        let clips = if self.left_out {
            let back = (across - BACK_WIDTH - GAP).max(0.0);
            let size = ctx.layout_child(parts.back, Size::new(BACK_WIDTH, max.h));
            ctx.place_child(parts.back, LEFT + back + GAP, (max.h - size.h) / 2.0);
            back
        } else {
            across
        };
        ctx.layout_child(parts.clips, Size::new(clips, max.h));
        ctx.place_child(parts.clips, LEFT, 0.0);
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        scene.fill(area, 0.0, theme.panel());
        if area.h > STRIP {
            let line = Rect::new(area.x + DIVIDE, area.y, LINE, area.h);
            scene.fill(line, 0.0, theme.field_edge());
            // Like the lines under the rows, it ends before the scroll bar.
            let width = area.w - MARGIN;
            let under = Rect::new(area.x, area.y + RULER - LINE, width, LINE);
            scene.fill(under, 0.0, theme.beat_line());
            // The list leaves room for a ring above and below. The lines go on there.
            let room = look::RING_REACH;
            let across = (area.w - LEFT - MARGIN).max(0.0);
            for top in [area.y + RULER, area.y + area.h - room] {
                let part = Rect::new(area.x + LEFT, top, across, room);
                let timeline = self.timeline.borrow();
                let leaving = timeline.playhead_strength(ctx);
                timeline.paint_empty(part, theme, leaving, scene);
            }
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Song");
    }
}

/// A strip's menu of track names. Sends [`Action::Chosen`] with the track's place.
pub struct TrackMenu {
    menu: MenuButton,
    names: Vec<String>,
    chosen: Option<usize>,
    /// The menu does not have these names yet.
    stale: bool,
}

/// The most room for a name, clear of the tick or the arrow, and of the padding.
const NAME_ROOM: f32 = MENU_WIDTH - 2.0 * look::PADDING - 20.0;

impl TrackMenu {
    pub fn new() -> Self {
        Self {
            menu: MenuButton::choice("Track", Vec::new(), None).width(MENU_WIDTH),
            names: Vec::new(),
            chosen: Some(0),
            stale: false,
        }
    }

    /// Nothing is ticked if the chosen track is left out.
    pub fn show(&mut self, names: Vec<String>, chosen: Option<usize>) {
        if self.names != names {
            self.names = names;
            self.stale = true;
        }
        self.chosen = chosen;
        if !self.stale && self.menu.chosen() != chosen {
            self.menu.set_chosen(chosen);
        }
    }

    #[cfg(test)]
    pub fn menu(&self) -> &MenuButton {
        &self.menu
    }

    fn shape(&mut self, text: &mut TextSystem) {
        if std::mem::take(&mut self.stale) {
            // The button's text is the wider of the two.
            let names = self.names.iter();
            let names = names.map(|name| shorten(name, look::STRONG_TEXT, NAME_ROOM, text).0);
            self.menu.set_items(names.map(MenuItem::new).collect());
            self.menu.set_chosen(self.chosen);
        }
    }
}

impl Widget for TrackMenu {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        self.shape(ctx.text);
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

/// Draws one line of text at the left of an area, in the middle of its height.
pub fn draw_text(scene: &mut Scene, text: &TextLayout, area: Rect, color: fq_gfx::Color) {
    scene.push(Primitive::Text {
        layout: text.clone(),
        origin: [area.x, area.y + (area.h - text.height()) / 2.0],
        color,
    });
}
