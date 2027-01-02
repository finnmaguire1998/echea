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

/// Space above and below the clips in a strip.
pub const STRIP_INSET: f32 = 6.0;
/// The opacity of a muted track's clips.
pub const MUTED: f32 = 0.5;
/// Between the menu and the clips in a strip.
const GAP: f32 = 8.0;
/// The height of the button above the list. The rest is for the ring around it.
const CORNER: f32 = RULER - 2.0 * 2.0;
/// The width of "Automation" in the corner.
const SHOW_LINES: f32 = 96.0;
/// A strip's menu of tracks.
const MENU_WIDTH: f32 = LEFT - GAP - MARGIN;

/// What a [`SongArea`] arranges.
#[derive(Clone, Copy)]
pub struct Parts {
    /// In the corner above the list.
    pub turn_loop: WidgetId,
    pub ruler: WidgetId,
    /// The list of tracks.
    pub list: WidgetId,
    /// In a strip, these take the place of all of those.
    pub menu: WidgetId,
    pub clips: WidgetId,
    /// Shows and hides the lines below the tracks. It is beside the first.
    pub show_lines: WidgetId,
    pub lines: WidgetId,
}

/// Shows either the list of tracks or a strip, depending on its height.
pub struct SongArea {
    timeline: Shared,
    pub parts: Option<Parts>,
    /// How tall the lines below the tracks would like to be. 0 hides them.
    pub lines: f32,
    /// How tall they are.
    below: f32,
}

impl SongArea {
    pub fn new(timeline: Shared) -> Self {
        Self {
            timeline,
            parts: None,
            lines: 0.0,
            below: 0.0,
        }
    }
}

impl Widget for SongArea {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let Some(parts) = self.parts else {
            return max;
        };
        let across = (max.w - LEFT - MARGIN).max(0.0);
        self.below = 0.0;
        if max.h > STRIP {
            if self.lines > 0.0 {
                // The tracks keep half of the room.
                self.below = self.lines.min((max.h / 2.0).floor());
                ctx.layout_child(parts.lines, Size::new(max.w, self.below));
                ctx.place_child(parts.lines, 0.0, max.h - self.below);
            }
            let width = (LEFT - 3.0 * MARGIN - ICON_BUTTON_WIDTH).min(SHOW_LINES);
            ctx.layout_child(parts.show_lines, Size::new(width, CORNER));
            let left = MARGIN + ICON_BUTTON_WIDTH + GAP;
            ctx.place_child(parts.show_lines, left, (RULER - CORNER) / 2.0);
            let size = Size::new(ICON_BUTTON_WIDTH, CORNER);
            ctx.layout_child(parts.turn_loop, size);
            ctx.place_child(parts.turn_loop, MARGIN, (RULER - CORNER) / 2.0);
            ctx.layout_child(parts.ruler, Size::new(across, RULER));
            ctx.place_child(parts.ruler, LEFT, 0.0);
            let list = Size::new(max.w, max.h - RULER - self.below);
            // The timeline goes all the way down, however few tracks there are.
            self.timeline.borrow_mut().height = list.h;
            ctx.layout_child(parts.list, list);
            ctx.place_child(parts.list, 0.0, RULER);
            return max;
        }
        let width = MENU_WIDTH.min(max.w);
        let size = ctx.layout_child(parts.menu, Size::new(width, max.h));
        ctx.place_child(parts.menu, MARGIN, (max.h - size.h) / 2.0);
        ctx.layout_child(parts.clips, Size::new(across, max.h));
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
            for top in [area.y + RULER, area.y + area.h - self.below - room] {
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
    chosen: usize,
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
            chosen: 0,
            stale: false,
        }
    }

    pub fn show(&mut self, names: Vec<String>, chosen: usize) {
        if self.names != names {
            self.names = names;
            self.stale = true;
        }
        self.chosen = chosen;
        if !self.stale && self.menu.chosen() != Some(chosen) {
            self.menu.set_chosen(Some(chosen));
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
            self.menu.set_chosen(Some(self.chosen));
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
