//! A panel that scrolls up and down when it holds more than fits.

use fq_gfx::{Rect, Scene};

use crate::{
    look,
    tree::{Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, Size, Widget},
};

/// How far an arrow key scrolls. The same as one notch of a mouse wheel.
const LINE: f32 = 26.0;
/// Kept free on the right, so that nothing moves when the scroll bar appears.
pub const STRIP: f32 = 12.0;
const BAR: f32 = 6.0;
const SHORTEST_BAR: f32 = 24.0;

/// Holds more controls than fit, and scrolls up and down.
///
/// Its children go from top to bottom, each as wide as the panel and as tall
/// as it asks to be. To arrange them another way, put them all in one child.
/// A child must choose its own height, because it is offered no limit.
pub struct ScrollArea {
    label: String,
    gap: f32,
    scroll: f32,
    /// How far it was scrolled at the last layout, which placed the children.
    laid_out: f32,
    /// The heights of everything inside and of the panel, as of the last layout.
    content: f32,
    view: f32,
    /// While the scroll bar is dragged, how far below its top it is held.
    held: Option<f32>,
}

impl ScrollArea {
    /// `label` names the panel, for the description every widget must give.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            gap: 0.0,
            scroll: 0.0,
            laid_out: 0.0,
            content: 0.0,
            view: 0.0,
            held: None,
        }
    }

    /// Space between children, in points. The default is 0.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    /// How far down it is scrolled, in points.
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// Scrolls to this far down, at the next layout, which keeps it within what there is.
    /// Unlike [`scroll_to`](Self::scroll_to), this works before the content has grown.
    pub fn set_scroll(&mut self, scroll: f32) {
        self.scroll = scroll.max(0.0);
    }

    /// The furthest it can scroll.
    pub(crate) fn furthest(&self) -> f32 {
        (self.content - self.view).max(0.0)
    }

    /// Returns whether it moved.
    fn scroll_to(&mut self, scroll: f32) -> bool {
        let scroll = scroll.clamp(0.0, self.furthest());
        let moved = scroll != self.scroll;
        self.scroll = scroll;
        moved
    }

    /// At either end this does not use the event, so that whatever contains
    /// the panel can scroll instead.
    fn scroll_by(&mut self, distance: f32, ctx: &mut EventCtx) -> Handled {
        if !self.scroll_to(self.scroll + distance) {
            return Handled::No;
        }
        ctx.redraw();
        Handled::Yes
    }

    /// The height of the view less one line, which stays in sight. If that
    /// would leave nothing, the whole view.
    fn page(&self) -> f32 {
        if self.view > LINE {
            self.view - LINE
        } else {
            self.view
        }
    }

    /// The top and length of the scroll bar where it was last drawn, or `None`
    /// if everything fits.
    fn bar(&self) -> Option<(f32, f32)> {
        let furthest = self.furthest();
        if furthest <= 0.0 || self.view <= 0.0 {
            return None;
        }
        let length = self.view * self.view / self.content;
        let length = length.max(SHORTEST_BAR).min(self.view);
        Some(((self.view - length) * self.laid_out / furthest, length))
    }

    /// Moves the scroll bar's top to `top`.
    fn drag_to(&mut self, top: f32, ctx: &mut EventCtx) {
        let Some((_, length)) = self.bar() else {
            return;
        };
        let travel = self.view - length;
        if travel > 0.0 && self.scroll_to(top / travel * self.furthest()) {
            ctx.redraw();
        }
    }

    /// Scrolls just far enough to show an area and any focus ring around it.
    /// `area` is measured from where things were at the last layout.
    fn show(&mut self, area: Rect, ctx: &mut EventCtx) {
        let top = area.y + self.laid_out;
        let bottom = top + area.h;
        let (first, last) = (top - look::RING_REACH, bottom + look::RING_REACH);
        let scroll = if last - first <= self.view {
            self.scroll.min(first).max(last - self.view)
        } else if top <= self.scroll && bottom >= self.scroll + self.view {
            // It fills the view already.
            self.scroll
        } else {
            first
        };
        if self.scroll_to(scroll) {
            ctx.redraw();
        }
        // Another panel may contain this one. It needs the part that will show.
        let y = top - self.scroll;
        let view = Rect::new(0.0, 0.0, ctx.size().w, self.view);
        ctx.show_area(Rect { y, ..area }.intersect(view));
    }

    fn press(&mut self, [x, y]: [f32; 2], ctx: &mut EventCtx) -> Handled {
        let Some((top, length)) = self.bar().filter(|_| x >= ctx.size().w - STRIP) else {
            return Handled::No;
        };
        if y < top {
            let _ = self.scroll_by(-self.page(), ctx);
        } else if y >= top + length {
            let _ = self.scroll_by(self.page(), ctx);
        } else {
            self.held = Some(y - top);
        }
        Handled::Yes
    }
}

impl Widget for ScrollArea {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.clip_children();
        let width = (max.w - look::RING_REACH - STRIP).max(0.0);
        // Focus rings need this much room above the first and below the last.
        let mut y = look::RING_REACH;
        let mut places = Vec::new();
        for child in ctx.children() {
            if !places.is_empty() {
                y += self.gap;
            }
            let mut size = ctx.layout_child(child, Size::new(width, f32::INFINITY));
            debug_assert!(
                size.h.is_finite(),
                "a child of a ScrollArea must choose its own height"
            );
            if !size.h.is_finite() {
                size = ctx.layout_child(child, Size::new(width, 0.0));
            }
            places.push((child, y));
            y += size.h;
        }
        self.content = y + look::RING_REACH;
        self.view = self.content.min(max.h).max(0.0);
        self.scroll_to(self.scroll);
        self.laid_out = self.scroll;
        // The limit depends on every child, so none could be placed before.
        for (child, y) in places {
            ctx.place_child(child, look::RING_REACH, y - self.scroll);
        }
        Size::new(max.w, self.view)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::Scroll { delta, .. } => self.scroll_by(delta[1], ctx),
            Event::KeyDown { key, modifiers, .. } if modifiers == Modifiers::default() => {
                let distance = match key {
                    Key::Up => -LINE,
                    Key::Down => LINE,
                    Key::PageUp => -self.page(),
                    Key::PageDown => self.page(),
                    Key::Home => f32::NEG_INFINITY,
                    Key::End => f32::INFINITY,
                    _ => return Handled::No,
                };
                self.scroll_by(distance, ctx)
            }
            Event::PointerDown { point, .. } => self.press(point, ctx),
            Event::PointerMove { point } => {
                let Some(held) = self.held else {
                    return Handled::No;
                };
                self.drag_to(point[1] - held, ctx);
                Handled::Yes
            }
            Event::PointerUp { .. } | Event::PointerCancel if self.held.is_some() => {
                self.held = None;
                Handled::Yes
            }
            Event::ShowArea { area } => {
                self.show(area, ctx);
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn paint_over(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let Some((top, length)) = self.bar() else {
            return;
        };
        let rect = ctx.rect();
        // Clear of the edge, and of a focus ring on the other side.
        let x = rect.x + rect.w - (STRIP - look::RING_REACH + BAR) / 2.0;
        // The panel can be narrower than its bar.
        scene.push_clip(rect);
        let bar = Rect::new(x, rect.y + top, BAR, length);
        scene.fill(bar, BAR / 2.0, theme.scroll_bar());
        scene.pop_clip();
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ScrollView);
        node.set_label(self.label.as_str());
    }
}

#[cfg(test)]
mod tests {
    use fq_gfx::Primitive;

    use super::*;
    use crate::{
        button::Button,
        column::Column,
        list::List,
        look::{self, Theme},
        menu::{MenuButton, MenuItem},
        slider::Slider,
        testing::{COMMAND, CONTROL, Fixture, NONE, Panel, SHIFT, WORD, actions, assert_finite},
        tree::{Action, Outcome, Tree, WidgetId},
    };

    /// Space around the contents.
    const REACH: f32 = look::RING_REACH;

    /// A scrolling panel that fills a window this high, with nothing around it.
    fn panel(height: f32) -> (Fixture, WidgetId) {
        let mut f = Fixture::new();
        f.size.h = height;
        f.tree = Tree::new(ScrollArea::new("Tracks"));
        f.layout();
        let id = f.tree.root();
        (f, id)
    }

    /// Something this high, which takes no part in anything.
    fn block(height: f32) -> Panel {
        Panel {
            height: Some(height),
            width: Some(100.0),
            disabled: true,
            ..Panel::default()
        }
    }

    /// A panel 200 points high, holding this many buttons of 28 points.
    fn buttons(count: usize) -> (Fixture, Vec<WidgetId>) {
        let (mut f, id) = panel(200.0);
        let add = |i| f.tree.add(id, Button::new(format!("Track {i}")));
        let ids = (0..count).map(add).collect();
        f.layout();
        (f, ids)
    }

    fn scroll(f: &Fixture, id: WidgetId) -> f32 {
        f.tree.get::<ScrollArea>(id).unwrap().scroll()
    }

    /// Scrolls the panel that fills the window, from its bottom left corner.
    fn wheel(f: &mut Fixture, y: f32) -> Outcome {
        f.wheel([1.0, f.size.h - 1.0], [0.0, y])
    }

    /// The scroll bar's area and clip, if there is one.
    fn bar(f: &Fixture) -> Option<Rect> {
        let mut scene = Scene::default();
        f.tree.paint(&mut scene);
        assert_finite(&scene);
        let mut bars = scene.items().filter_map(|(item, clip)| match item {
            Primitive::Quad { rect, fill, .. } if *fill == Theme::Charcoal.scroll_bar() => {
                Some(rect.intersect(clip))
            }
            _ => None,
        });
        let bar = bars.next();
        assert_eq!(bars.next(), None, "there is one bar at most");
        bar
    }

    /// Whether a whole control and its focus ring are inside a panel.
    fn in_view(f: &Fixture, panel: WidgetId, id: WidgetId) -> bool {
        let (view, area) = (f.tree.rect(panel), f.tree.rect(id));
        area.y - REACH >= view.y && area.y + area.h + REACH <= view.y + view.h
    }

    // Layout and drawing.

    #[test]
    fn it_is_as_high_as_its_content_or_the_room() {
        for (blocks, height) in [
            (vec![], 2.0 * REACH),
            (vec![50.0], 50.0 + 2.0 * REACH),
            (vec![50.0, 60.0], 120.0 + 2.0 * REACH),
            (vec![192.0], 200.0),
            (vec![193.0], 200.0),
            (vec![150.0, 150.0], 200.0),
        ] {
            let (mut f, id) = panel(200.0);
            f.tree = Tree::new(ScrollArea::new("Tracks").gap(10.0));
            for height in &blocks {
                f.add(block(*height));
            }
            f.layout();
            assert_eq!(f.tree.rect(id), Rect::new(0.0, 0.0, 300.0, height));
            let whole: f32 = blocks.iter().sum::<f32>() + 10.0 * (blocks.len() as f32 - 1.0);
            let more = whole + 2.0 * REACH > 200.0;
            assert_eq!(bar(&f).is_some(), more, "{blocks:?}");
            assert_eq!(wheel(&mut f, 1.0).used, more, "{blocks:?}");
        }
    }

    #[test]
    fn children_go_from_top_to_bottom_and_leave_room_for_the_bar() {
        let (mut f, _) = panel(200.0);
        f.tree = Tree::new(ScrollArea::new("Tracks").gap(10.0));
        let slider = || Slider::new("Volume", "", 0.0..=1.0, 0.1, 0.0).one_line();
        let ids = [f.add(slider()), f.add(slider())];
        let width = 300.0 - REACH - STRIP;
        let rects = |f: &Fixture| ids.map(|id| f.tree.rect(id));
        let expected = [
            Rect::new(REACH, REACH, width, 24.0),
            Rect::new(REACH, REACH + 34.0, width, 24.0),
        ];
        assert_eq!(rects(&f), expected);
        // Nothing moves sideways when the bar appears.
        f.add(block(500.0));
        assert!(bar(&f).is_some());
        assert_eq!(rects(&f), expected);
    }

    #[test]
    fn children_are_cut_off_at_its_edges() {
        let mut f = Fixture::new();
        f.size.h = 248.0;
        let id = f.add(ScrollArea::new("Tracks"));
        for _ in 0..3 {
            f.add_to(id, block(100.0));
        }
        let view = Rect::new(24.0, 24.0, 252.0, 200.0);
        assert_eq!(f.tree.rect(id), view);
        for y in [0.0, 50.0, 999.0] {
            f.wheel([30.0, 30.0], [0.0, y]);
            let drawn = f.drawn();
            let blocks: Vec<_> = drawn.iter().filter(|(rect, _)| rect.h == 100.0).collect();
            assert_eq!(blocks.len(), 3);
            assert!(blocks.iter().all(|(_, clip)| *clip == view));
        }
    }

    #[test]
    fn it_can_have_no_room_at_all() {
        for (w, h) in [(300.0, 0.0), (0.0, 200.0), (5.0, 5.0), (0.0, 0.0)] {
            let (mut f, ids) = buttons(10);
            wheel(&mut f, 50.0);
            f.size = Size::new(w, h);
            f.layout();
            f.focus(ids[5]);
            f.layout();
            f.key(Key::PageDown, NONE);
            f.key(Key::End, NONE);
            f.down([w - 1.0, h / 2.0], 1, NONE);
            f.send(Event::PointerMove { point: [w, 99.0] });
            f.up([w, 99.0]);
            bar(&f);
            let limit = 248.0 - h;
            let scroll = scroll(&f, f.tree.root());
            assert!((0.0..=limit).contains(&scroll), "{scroll} in {w} x {h}");
        }
    }

    #[test]
    fn the_position_stays_within_the_content_and_window() {
        let (mut f, ids) = buttons(20);
        let id = f.tree.root();
        wheel(&mut f, 9999.0);
        assert_eq!(scroll(&f, id), 488.0 - 200.0);
        f.size.h = 300.0;
        f.layout();
        assert_eq!(scroll(&f, id), 188.0);
        for button in &ids[10..] {
            let _ = f.remove(*button);
        }
        assert_eq!(scroll(&f, id), 0.0);
        assert!(in_view(&f, id, ids[0]) && in_view(&f, id, ids[9]));
    }

    #[test]
    #[cfg_attr(
        debug_assertions,
        should_panic(expected = "must choose its own height")
    )]
    fn a_child_without_a_height_of_its_own_is_a_mistake() {
        let (mut f, id) = panel(200.0);
        f.add(Column);
        let after = f.add(block(50.0));
        assert_eq!(f.tree.rect(after).y, REACH);
        assert_eq!(f.tree.rect(id).h, 50.0 + 2.0 * REACH);
        bar(&f);
    }

    #[test]
    fn it_describes_itself() {
        let (f, id) = panel(200.0);
        let node = f.access(id);
        assert_eq!(node.role(), accesskit::Role::ScrollView);
        assert_eq!(node.label(), Some("Tracks"));
    }

    // Wheel and keys.

    #[test]
    fn the_wheel_moves_it_and_stops_at_the_ends() {
        // 288 points of content in 200.
        let (mut f, _) = buttons(10);
        let id = f.tree.root();
        for (delta, position, used) in [
            ([0.0, -10.0], 0.0, false),
            ([0.0, 0.0], 0.0, false),
            ([30.0, 0.0], 0.0, false),
            ([0.0, 0.5], 0.5, true),
            ([30.0, 26.0], 26.5, true),
            ([-30.0, 0.0], 26.5, false),
            ([0.0, 999.0], 48.0, true),
            ([0.0, 10.0], 48.0, false),
            ([5.0, 1.0], 48.0, false),
            ([0.0, -8.0], 40.0, true),
            ([0.0, -999.0], 0.0, true),
        ] {
            let outcome = f.wheel([10.0, 10.0], delta);
            assert_eq!(scroll(&f, id), position, "{delta:?}");
            assert_eq!((outcome.used, outcome.redraw), (used, used), "{delta:?}");
        }
    }

    #[test]
    fn keys_move_it_and_stop_at_the_ends() {
        // 488 points of content in 200.
        let (mut f, ids) = buttons(20);
        let id = f.tree.root();
        f.focus(ids[0]);
        for (key, position) in [
            (Key::Up, 0.0),
            (Key::PageUp, 0.0),
            (Key::Home, 0.0),
            (Key::Down, 26.0),
            (Key::PageDown, 200.0),
            (Key::Up, 174.0),
            (Key::PageUp, 0.0),
            (Key::End, 288.0),
            (Key::Down, 288.0),
            (Key::PageDown, 288.0),
            (Key::End, 288.0),
            (Key::Up, 262.0),
            (Key::Home, 0.0),
        ] {
            let before = scroll(&f, id);
            let outcome = f.key(key, NONE);
            assert_eq!(scroll(&f, id), position, "{key:?} from {before}");
            let moved = position != before;
            assert_eq!((outcome.used, outcome.redraw), (moved, moved), "{key:?}");
            assert_eq!(f.tree.focused(), Some(ids[0]));
        }
    }

    #[test]
    fn end_reaches_the_very_end_whatever_the_heights() {
        let (mut f, id) = panel(200.0);
        let button = f.add(Button::new("Play"));
        let inside = f.add(block(0.0));
        f.focus(button);
        for i in 0..1000 {
            f.panel(inside).height = Some(300.0 + i as f32 * 0.37);
            f.layout();
            wheel(&mut f, -9999.0);
            wheel(&mut f, i as f32 * 0.0123);
            f.key(Key::End, NONE);
            let area = f.tree.get::<ScrollArea>(id).unwrap();
            assert_eq!(area.scroll(), area.furthest());
            assert!(!f.key(Key::End, NONE).used);
        }
    }

    #[test]
    fn other_keys_and_held_modifiers_do_not_move_it() {
        let (mut f, ids) = buttons(20);
        wheel(&mut f, 100.0);
        let id = f.tree.root();
        let keys = [Key::Up, Key::Down, Key::PageUp, Key::PageDown];
        for key in keys.into_iter().chain([Key::Home, Key::End]) {
            // Nothing inside has the keyboard.
            assert!(!f.key(key, NONE).used);
        }
        f.focus(ids[5]);
        f.layout();
        let before = scroll(&f, id);
        for key in keys.into_iter().chain([Key::Home, Key::End]) {
            for modifiers in [SHIFT, COMMAND, CONTROL, WORD] {
                assert!(!f.key(key, modifiers).used, "{key:?} {modifiers:?}");
            }
        }
        for key in [Key::Left, Key::Right, Key::Escape, Key::Character('a')] {
            assert!(!f.key(key, NONE).used, "{key:?}");
        }
        f.key(Key::Space, NONE);
        assert_eq!(scroll(&f, id), before);
    }

    #[test]
    fn space_is_left_for_playing() {
        let (mut f, id) = panel(200.0);
        // A list uses many keys, but not Space.
        let list = f.add(List::new("Songs", vec!["One".into()], 1));
        f.add(block(500.0));
        f.focus(list);
        assert!(!f.key(Key::Space, NONE).used);
        assert_eq!(scroll(&f, id), 0.0);
    }

    #[test]
    fn a_page_is_never_nothing_in_a_low_panel() {
        for (height, page) in [(60.0, 34.0), (40.0, 14.0), (26.0, 26.0), (20.0, 20.0)] {
            let (mut f, ids) = buttons(10);
            f.size.h = height;
            f.focus(ids[0]);
            f.key(Key::Home, NONE);
            f.key(Key::PageDown, NONE);
            assert_eq!(scroll(&f, f.tree.root()), page, "{height}");
        }
    }

    // Clicks.

    #[test]
    fn clicks_reach_what_can_be_seen() {
        let mut f = Fixture::new();
        f.size.h = 248.0;
        let area = f.add(ScrollArea::new("Tracks"));
        let ids: Vec<_> = (0..20)
            .map(|i| f.add_to(area, Button::new(format!("Track {i}"))))
            .collect();
        let view = f.tree.rect(area);
        for y in [0.0, 1.0, 30.0, 100.0, 13.5, 999.0, -40.0] {
            f.wheel([30.0, 30.0], [0.0, y]);
            let (mut seen, mut hidden) = (0, 0);
            for id in &ids {
                let point = f.at(*id, 0.5, 0.5);
                f.down(point, 1, NONE);
                let pressed = f.up(point).actions;
                if view.contains(point) {
                    assert_eq!(pressed, [(*id, Action::Pressed)]);
                    seen += 1;
                } else {
                    assert_eq!(pressed, []);
                    hidden += 1;
                }
            }
            assert!(seen >= 6 && hidden >= 11, "{seen} {hidden}");
        }
    }

    #[test]
    fn a_half_hidden_button_stays_still_while_pressed() {
        let (mut f, ids) = buttons(20);
        let id = f.tree.root();
        // The first button's lower half is all that shows of it.
        wheel(&mut f, REACH + 12.0);
        let before = f.tree.rect(ids[0]);
        let point = [before.x + 10.0, 5.0];
        f.down(point, 1, NONE);
        assert_eq!(f.tree.focused(), Some(ids[0]));
        assert_eq!(f.tree.rect(ids[0]), before);
        assert_eq!(f.up(point).actions, [(ids[0], Action::Pressed)]);
        assert_eq!(scroll(&f, id), REACH + 12.0);
    }

    #[test]
    fn the_highlight_follows_what_is_under_a_still_pointer() {
        let (mut f, ids) = buttons(20);
        let point = f.at(ids[1], 0.5, 0.5);
        f.send(Event::PointerMove { point });
        let highlighted = |f: &Fixture| {
            let mut scene = Scene::default();
            f.tree.paint(&mut scene);
            let quads = scene.items().filter_map(|(item, _)| match item {
                Primitive::Quad { rect, fill, .. }
                    if *fill == Theme::Charcoal.control_hovered() =>
                {
                    Some(*rect)
                }
                _ => None,
            });
            quads.collect::<Vec<_>>()
        };
        assert_eq!(highlighted(&f), [f.tree.rect(ids[1])]);
        f.wheel(point, [0.0, 48.0]);
        assert_eq!(highlighted(&f), [f.tree.rect(ids[3])]);
    }

    #[test]
    fn a_dragged_control_keeps_its_drag_while_the_panel_scrolls() {
        let (mut f, id) = panel(200.0);
        let dragged = f.add(Panel::default());
        f.add(block(500.0));
        f.down(f.at(dragged, 0.5, 0.5), 1, NONE);
        wheel(&mut f, 50.0);
        assert_eq!(scroll(&f, id), 50.0);
        assert!(f.tree.is_dragging());
        let point = [14.0, 60.0];
        f.send(Event::PointerMove { point });
        // Its top left corner is now at 4, -46.
        let moved = Event::PointerMove {
            point: [10.0, 106.0],
        };
        assert!(f.panel(dragged).took(&moved));
    }

    #[test]
    fn a_control_out_of_view_keeps_the_keyboard() {
        let (mut f, ids) = buttons(20);
        f.focus(ids[0]);
        wheel(&mut f, 250.0);
        assert!(!in_view(&f, f.tree.root(), ids[0]));
        assert_eq!(f.tree.focused(), Some(ids[0]));
        let pressed = f.key(Key::Enter, NONE).actions;
        assert_eq!(pressed, [(ids[0], Action::Pressed)]);
        f.send(Event::Text("a".into()));
        assert_eq!(scroll(&f, f.tree.root()), 250.0);
    }

    #[test]
    fn an_open_menu_keeps_the_panel_still() {
        let (mut f, id) = panel(200.0);
        let items = (0..3).map(|_| MenuItem::new("Item")).collect();
        let menu = f.add(MenuButton::new("Add", items));
        f.add(block(500.0));
        let point = f.at(menu, 0.5, 0.5);
        f.down(point, 1, NONE);
        f.up(point);
        assert!(f.tree.popup().is_some());
        wheel(&mut f, 50.0);
        assert_eq!(scroll(&f, id), 0.0);
        f.key(Key::Escape, NONE);
        wheel(&mut f, 50.0);
        assert_eq!(scroll(&f, id), 50.0);
    }

    // The scroll bar.

    /// A panel 200 points high with four times as much in it.
    fn long() -> (Fixture, WidgetId) {
        let (mut f, id) = panel(200.0);
        f.add(block(800.0 - 2.0 * REACH));
        (f, id)
    }

    /// A child can draw as wide as it likes, such as a highlighted row.
    struct Wide;

    impl Widget for Wide {
        fn layout(&mut self, _: &mut LayoutCtx, max: Size) -> Size {
            Size::new(max.w, 800.0)
        }

        fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
            let rect = ctx.rect();
            let row = Rect::new(rect.x, rect.y, 300.0, 24.0);
            scene.fill(row, 0.0, fq_gfx::Color::TRANSPARENT);
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    #[test]
    fn the_bar_is_drawn_over_the_contents() {
        let (mut f, _) = panel(200.0);
        f.add(Wide);
        let mut scene = Scene::default();
        f.tree.paint(&mut scene);
        let widths: Vec<_> = scene
            .items()
            .filter_map(|(item, _)| match item {
                fq_gfx::Primitive::Quad { rect, .. } => Some(rect.w),
                _ => None,
            })
            .collect();
        assert_eq!(widths, [300.0, BAR]);
    }

    #[test]
    fn the_bar_shows_how_much_is_in_view_and_where() {
        let (mut f, _) = long();
        for (y, top) in [(0.0, 0.0), (300.0, 75.0), (999.0, 150.0)] {
            wheel(&mut f, y);
            let bar = bar(&f).expect("there is more than fits");
            assert_eq!((bar.y, bar.h), (top, 50.0));
            assert!(bar.x >= 300.0 - STRIP + REACH && bar.x + bar.w <= 300.0);
        }
        f.add(block(100_000.0));
        assert_eq!(bar(&f).unwrap().h, SHORTEST_BAR);
    }

    #[test]
    fn dragging_the_bar_moves_the_content_in_proportion() {
        let (mut f, id) = long();
        // Held 10 points below its top.
        assert!(f.down([295.0, 10.0], 1, NONE).used);
        assert_eq!(scroll(&f, id), 0.0);
        for (y, position) in [
            (10.0, 0.0),
            (85.0, 300.0),
            (160.0, 600.0),
            (900.0, 600.0),
            (85.0, 300.0),
            (-900.0, 0.0),
            (11.0, 4.0),
        ] {
            let before = scroll(&f, id);
            // The pointer can wander off the bar.
            let outcome = f.send(Event::PointerMove { point: [50.0, y] });
            assert_eq!(scroll(&f, id), position, "{y}");
            assert!(outcome.redraw || position == before, "{y}");
            let again = f.send(Event::PointerMove { point: [50.0, y] });
            assert!(!again.redraw, "nothing moved");
        }
        assert!(f.up([50.0, 11.0]).used);
        f.send(Event::PointerMove {
            point: [50.0, 90.0],
        });
        assert_eq!(scroll(&f, id), 4.0);
        assert_eq!(f.tree.focused(), None);
    }

    #[test]
    fn pressing_beside_the_bar_moves_one_page() {
        let (mut f, ids) = buttons(40);
        let id = f.tree.root();
        f.focus(ids[0]);
        for (y, position) in [(199.0, 174.0), (199.0, 348.0), (1.0, 174.0), (1.0, 0.0)] {
            assert!(f.down([295.0, y], 1, NONE).redraw);
            assert_eq!(scroll(&f, id), position);
            // This is not a drag.
            f.send(Event::PointerMove {
                point: [295.0, 100.0],
            });
            f.up([295.0, 100.0]);
            assert_eq!(scroll(&f, id), position);
            assert_eq!(f.tree.focused(), None, "it is a click elsewhere");
        }
    }

    #[test]
    fn presses_elsewhere_are_left_alone() {
        let (mut f, id) = long();
        // To the right of the block, but not on the strip.
        assert!(!f.down([250.0, 150.0], 1, NONE).used);
        assert_eq!(scroll(&f, id), 0.0);
        // On the strip, when everything fits.
        let (mut f, _) = buttons(2);
        assert!(!f.down([295.0, 10.0], 1, NONE).used);
    }

    #[test]
    fn a_cancelled_drag_leaves_the_panel_where_it_is() {
        let (mut f, id) = long();
        f.down([295.0, 10.0], 1, NONE);
        f.send(Event::PointerMove {
            point: [295.0, 85.0],
        });
        f.send(Event::PointerCancel);
        assert!(!f.tree.is_dragging());
        f.send(Event::PointerMove {
            point: [295.0, 20.0],
        });
        assert_eq!(scroll(&f, id), 300.0);
    }

    #[test]
    fn a_bar_shorter_than_its_least_length_fills_the_view() {
        let (mut f, id) = long();
        f.size.h = 20.0;
        f.layout();
        assert_eq!(bar(&f).map(|bar| (bar.y, bar.h)), Some((0.0, 20.0)));
        // There is nowhere to drag it.
        f.down([295.0, 10.0], 1, NONE);
        f.send(Event::PointerMove {
            point: [295.0, 15.0],
        });
        f.up([295.0, 15.0]);
        assert_eq!(scroll(&f, id), 0.0);
        wheel(&mut f, 999.0);
        assert_eq!(scroll(&f, id), 780.0);
        assert_eq!(bar(&f).map(|bar| (bar.y, bar.h)), Some((0.0, 20.0)));
    }

    // Into view.

    #[test]
    fn tab_brings_every_control_into_view() {
        let (mut f, ids) = buttons(50);
        let id = f.tree.root();
        for (modifiers, order) in [
            (NONE, ids.iter().chain(&ids[..1]).collect::<Vec<_>>()),
            (SHIFT, ids.iter().rev().chain(&ids[49..]).collect()),
        ] {
            for button in order {
                let before = scroll(&f, id);
                f.key(Key::Tab, modifiers);
                assert_eq!(f.tree.focused(), Some(*button));
                assert!(in_view(&f, id, *button), "{:?}", f.tree.rect(*button));
                let moved = (scroll(&f, id) - before).abs();
                let wrapped = *button == ids[0] || *button == ids[49];
                assert!(moved <= 24.0 || wrapped, "only just far enough");
            }
        }
    }

    #[test]
    fn the_program_can_bring_a_control_into_view() {
        let (mut f, ids) = buttons(50);
        let id = f.tree.root();
        for button in [ids[30], ids[2], ids[49], ids[0]] {
            assert!(f.focus(button).redraw);
            f.layout();
            assert!(in_view(&f, id, button));
        }
        // Even if it already has the keyboard.
        wheel(&mut f, 500.0);
        assert!(f.focus(ids[0]).redraw);
        f.layout();
        assert_eq!(scroll(&f, id), 0.0);
        assert_eq!(f.focus(ids[0]), Outcome::default(), "it is in view");
        // One that cannot have it leaves the panel alone.
        wheel(&mut f, 500.0);
        assert_eq!(f.focus(id), Outcome::default());
        assert_eq!(scroll(&f, id), 500.0);
    }

    #[test]
    fn two_requests_before_one_layout_end_in_the_right_place() {
        let tab = Event::KeyDown {
            key: Key::Tab,
            modifiers: NONE,
            repeat: false,
        };
        for (first, last) in [(30, 32), (30, 10), (49, 0)] {
            let (mut f, ids) = buttons(50);
            wheel(&mut f, 100.0);
            f.focus(ids[first]);
            f.focus(ids[last]);
            f.layout();
            assert!(in_view(&f, f.tree.root(), ids[last]), "{first} {last}");
        }
        let (mut f, ids) = buttons(50);
        for _ in 0..20 {
            f.send_early(&tab);
        }
        f.layout();
        assert!(in_view(&f, f.tree.root(), ids[19]));
        // The wheel moves on from there too.
        wheel(&mut f, 100.0);
        f.send_early(&Event::Scroll {
            point: [1.0, 1.0],
            delta: [0.0, 40.0],
        });
        f.focus(ids[0]);
        f.layout();
        assert_eq!(scroll(&f, f.tree.root()), 0.0);
    }

    #[test]
    fn a_control_higher_than_the_view_shows_its_top_unless_it_fills_it() {
        let (mut f, id) = panel(200.0);
        f.add(block(300.0));
        let tall = f.add(Panel {
            height: Some(500.0),
            ..Panel::default()
        });
        f.add(block(300.0));
        // The panel has its top at 304 and its bottom at 804.
        for (from, to) in [
            (0.0, 300.0),
            (303.0, 300.0),
            (304.0, 304.0),
            (450.0, 450.0),
            (604.0, 604.0),
            (605.0, 300.0),
            (900.0, 300.0),
        ] {
            wheel(&mut f, -9999.0);
            wheel(&mut f, from);
            f.focus(tall);
            f.layout();
            assert_eq!(scroll(&f, id), to, "from {from}");
        }
    }

    // A list inside.

    #[test]
    fn the_wheel_moves_a_list_first_and_then_the_panel() {
        let (mut f, id) = panel(200.0);
        let items = (0..10).map(|i| format!("Song {i}")).collect();
        let list = f.add(List::new("Songs", items, 4));
        f.add(block(500.0));
        let point = f.at(list, 0.5, 0.5);
        // There are six more rows of 26 points than fit.
        for (y, position) in [(100.0, 0.0), (56.0, 0.0), (30.0, 30.0), (-20.0, 30.0)] {
            assert!(f.wheel(point, [0.0, y]).used);
            assert_eq!(scroll(&f, id), position, "{y}");
        }
        // The list is back at its top after this, so the panel moves again.
        f.wheel(point, [0.0, -999.0]);
        assert_eq!(scroll(&f, id), 30.0);
        f.wheel(point, [0.0, -999.0]);
        assert_eq!(scroll(&f, id), 0.0);
    }

    /// Where the highlighted row of a list is drawn.
    fn chosen_row(f: &Fixture) -> Rect {
        let mut scene = Scene::default();
        f.tree.paint(&mut scene);
        let row = scene.items().find_map(|(item, _)| match item {
            Primitive::Quad { rect, fill, .. } if *fill == Theme::Charcoal.selection() => {
                Some(*rect)
            }
            _ => None,
        });
        row.expect("a row is highlighted")
    }

    #[test]
    fn a_row_chosen_with_keys_can_be_seen() {
        // Lower than the panel, and higher.
        for rows in [4, 15] {
            let (mut f, id) = panel(200.0);
            f.add(block(150.0));
            let items = (0..20).map(|i| format!("Song {i}")).collect();
            let list = f.add(List::new("Songs", items, rows));
            f.add(block(300.0));
            f.focus(list);
            f.layout();
            let down = [Key::Down; 20].into_iter();
            let up = [Key::Up; 20].into_iter();
            let pages = [Key::PageDown, Key::End, Key::PageUp, Key::Home];
            for key in down.chain(up).chain(pages) {
                assert!(f.key(key, NONE).used);
                let row = chosen_row(&f);
                assert!(
                    row.y >= REACH && row.y + row.h <= 200.0 - REACH,
                    "{row:?} after {key:?} with {rows} rows"
                );
            }
            // Choosing the same row again shows it again.
            wheel(&mut f, 9999.0);
            f.key(Key::Up, NONE);
            assert!(chosen_row(&f).y >= REACH);
            // The row is 158 points down, and just far enough leaves its ring.
            assert_eq!(scroll(&f, id), 158.0 - REACH);
        }
    }

    #[test]
    fn clicking_a_half_hidden_row_does_not_move_the_panel() {
        let (mut f, id) = panel(200.0);
        let items = (0..10).map(|i| format!("Song {i}")).collect();
        f.add(List::new("Songs", items, 10));
        f.add(block(300.0));
        wheel(&mut f, 20.0);
        let chosen = actions(f.down([50.0, 2.0], 1, NONE));
        assert_eq!(chosen, [Action::Selected(0)]);
        assert_eq!(scroll(&f, id), 20.0);
    }

    // A panel inside a panel.

    /// Allows its only child this much height.
    struct Shorten(f32);

    impl Widget for Shorten {
        fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
            let mut size = Size::default();
            for child in ctx.children() {
                size = ctx.layout_child(child, Size::new(max.w, self.0));
                ctx.place_child(child, 0.0, 0.0);
            }
            size
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    #[test]
    fn a_control_hidden_by_two_panels_comes_into_view() {
        // The inner panel is lower than the outer one, and higher.
        for height in [120.0, 350.0] {
            let (mut f, outer) = panel(200.0);
            f.add(block(300.0));
            let limit = f.add(Shorten(height));
            let inner = f.add_to(limit, ScrollArea::new("Inside"));
            let ids: Vec<_> = (0..30)
                .map(|i| f.add_to(inner, Button::new(format!("Track {i}"))))
                .collect();
            f.add(block(300.0));
            assert_eq!(f.tree.rect(inner).h, height);
            for i in [29, 15, 0, 16, 28] {
                for start in [0.0, 9999.0] {
                    wheel(&mut f, -9999.0);
                    f.wheel([1.0, 1.0], [0.0, start]);
                    // The second request comes before a layout.
                    f.focus(ids[3]);
                    f.focus(ids[i]);
                    f.layout();
                    let context = format!("{i} from {start} in {height}");
                    assert!(in_view(&f, inner, ids[i]), "{context}");
                    assert!(in_view(&f, outer, ids[i]), "{context}");
                }
            }
        }
    }

    #[test]
    fn a_panel_with_no_limit_leaves_the_scrolling_to_the_outer_one() {
        let (mut f, outer) = panel(200.0);
        let inner = f.add(ScrollArea::new("Inside"));
        let ids: Vec<_> = (0..20)
            .map(|i| f.add_to(inner, Button::new(format!("Track {i}"))))
            .collect();
        assert_eq!(f.tree.rect(inner).h, 488.0);
        f.focus(ids[19]);
        f.layout();
        assert!(in_view(&f, outer, ids[19]));
        assert_eq!(scroll(&f, inner), 0.0);
        f.key(Key::Home, NONE);
        assert_eq!(scroll(&f, outer), 0.0);
    }

    #[test]
    fn the_outer_panel_carries_on_when_the_inner_one_ends() {
        let (mut f, outer) = panel(200.0);
        let limit = f.add(Shorten(100.0));
        let inner = f.add_to(limit, ScrollArea::new("Inside"));
        f.add_to(inner, block(150.0));
        f.add(block(500.0));
        for (y, positions) in [
            (20.0, (20.0, 0.0)),
            (99.0, (58.0, 0.0)),
            (30.0, (58.0, 30.0)),
        ] {
            f.wheel([20.0, 40.0], [0.0, y]);
            assert_eq!((scroll(&f, inner), scroll(&f, outer)), positions);
        }
    }

    // Speed.

    /// Not a check, because there is no limit. To see the time, run
    /// `cargo test --release -p fq-ui time_of_200_rows -- --ignored --nocapture`.
    #[test]
    #[ignore = "it measures time"]
    fn time_of_200_rows() {
        let (mut f, id) = panel(800.0);
        f.size.w = 1200.0;
        for i in 0..200 {
            let row = f.tree.add(id, block(28.0));
            f.tree.add(row, Button::new(format!("Track {i}")));
            f.tree
                .add(row, MenuButton::new("Sound", vec![MenuItem::new("Piano")]));
            f.tree.add(row, Button::new("Mute").width(60.0));
            let volume = Slider::new("Volume", " dB", -60.0..=6.0, 0.5, 0.0);
            f.tree.add(row, volume.one_line());
        }
        f.layout();
        let mut scene = Scene::default();
        let mut times: Vec<_> = (0..1000)
            .map(|i| {
                let mut services = crate::tree::Services {
                    text: &mut f.text,
                    clipboard: &mut f.clipboard,
                };
                let delta = [0.0, if i % 200 < 100 { 26.0 } else { -26.0 }];
                let point = [1.0, 1.0];
                let _ = f.tree.event(&Event::Scroll { point, delta }, &mut services);
                let start = std::time::Instant::now();
                f.layout();
                scene.clear();
                f.tree.paint(&mut scene);
                start.elapsed()
            })
            .collect();
        times.sort();
        println!(
            "one layout and paint: median {:?}, 99 in 100 within {:?}, slowest of 1,000 {:?}, {} shapes",
            times[500],
            times[989],
            times[999],
            scene.items().count()
        );
    }
}
