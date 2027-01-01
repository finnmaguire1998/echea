//! A scrolling list from which one item can be selected.

use fq_gfx::{Primitive, Rect, Scene, TextLayout};

use crate::{
    access::{AccessCtx, Request},
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

const ROW: f32 = 26.0;
/// Space above and below the rows, which keeps them clear of the border.
const INSET: f32 = 4.0;

pub struct List {
    label: String,
    items: Vec<String>,
    shaped: Vec<TextLayout>,
    selected: Option<usize>,
    visible_rows: usize,
    /// How far down the list is scrolled, in points.
    scroll: f32,
    /// The height available for rows, as of the last layout.
    height: f32,
}

impl List {
    /// `label` is for screen readers. The list is `visible_rows` tall.
    pub fn new(label: impl Into<String>, items: Vec<String>, visible_rows: usize) -> Self {
        Self {
            label: label.into(),
            items,
            shaped: Vec::new(),
            selected: None,
            visible_rows,
            scroll: 0.0,
            height: visible_rows as f32 * ROW,
        }
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Replaces every item, and selects none.
    pub fn set_items(&mut self, items: Vec<String>) {
        self.items = items;
        self.shaped.clear();
        self.selected = None;
    }

    /// Changes the selection without reporting it, and scrolls to it. An index
    /// past the end selects nothing.
    pub fn set_selected(&mut self, index: Option<usize>) {
        self.selected = index.filter(|index| *index < self.items.len());
        if let Some(index) = self.selected {
            self.scroll_to_row(index);
        }
    }

    fn scroll_to(&mut self, scroll: f32) -> bool {
        let furthest = (self.items.len() as f32 * ROW - self.height).max(0.0);
        let scroll = scroll.clamp(0.0, furthest);
        let moved = scroll != self.scroll;
        self.scroll = scroll;
        moved
    }

    /// The row at this distance from the list's top edge.
    fn row_at(&self, y: f32) -> Option<usize> {
        let y = y - INSET;
        let row = ((y + self.scroll) / ROW) as usize;
        ((0.0..self.height).contains(&y) && row < self.items.len()).then_some(row)
    }

    /// Scrolls just far enough to show a whole row.
    fn scroll_to_row(&mut self, index: usize) -> bool {
        let top = index as f32 * ROW;
        self.scroll_to(self.scroll.min(top).max(top + ROW - self.height))
    }

    fn select(&mut self, index: usize, ctx: &mut EventCtx) {
        if self.scroll_to_row(index) {
            ctx.redraw();
        }
        if self.selected != Some(index) {
            self.selected = Some(index);
            ctx.emit(Action::Selected(index));
        }
    }
}

impl Widget for List {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.shaped.len() != self.items.len() {
            let items = self.items.iter();
            self.shaped = items
                .map(|item| ctx.text.layout(item, look::TEXT, None))
                .collect();
        }
        let height = (self.visible_rows as f32 * ROW + 2.0 * INSET).min(max.h);
        self.height = (height - 2.0 * INSET).max(0.0);
        self.scroll_to(self.scroll);
        Size::new(max.w, height)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                if let Some(row) = self.row_at(point[1]) {
                    self.select(row, ctx);
                }
            }
            Event::Scroll { delta, .. } => {
                // At either end, let whatever contains the list scroll instead.
                if !self.scroll_to(self.scroll + delta[1]) {
                    return Handled::No;
                }
                ctx.redraw();
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let Some(last) = self.items.len().checked_sub(1) else {
                    return Handled::No;
                };
                let page = ((self.height / ROW) as usize).max(1);
                let index = match (key, self.selected) {
                    (Key::Home, _) => 0,
                    (Key::End, _) => last,
                    (Key::Down | Key::PageDown, None) => 0,
                    (Key::Up | Key::PageUp, None) => last,
                    (Key::Down, Some(i)) => (i + 1).min(last),
                    (Key::PageDown, Some(i)) => (i + page).min(last),
                    (Key::Up, Some(i)) => i.saturating_sub(1),
                    (Key::PageUp, Some(i)) => i.saturating_sub(page),
                    _ => return Handled::No,
                };
                self.select(index, ctx);
                let y = INSET + index as f32 * ROW - self.scroll;
                let width = ctx.size().w - 2.0 * INSET;
                ctx.show_area(Rect::new(INSET, y, width, ROW));
            }
            Event::Access(Request::PressPart(row)) if (row as usize) < self.items.len() => {
                self.select(row as usize, ctx);
            }
            Event::Access(Request::ShowPart(row)) if (row as usize) < self.items.len() => {
                if self.scroll_to_row(row as usize) {
                    ctx.redraw();
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        look::field(scene, theme, rect, ctx.shows_ring());
        let rows = Rect::new(rect.x, rect.y + INSET, rect.w, self.height);
        scene.push_clip(rows);
        let first = (self.scroll / ROW) as usize;
        let count = (self.height / ROW).ceil() as usize + 1;
        for (i, layout) in self.shaped.iter().enumerate().skip(first).take(count) {
            let y = rows.y + i as f32 * ROW - self.scroll;
            if self.selected == Some(i) {
                let row = Rect::new(rect.x + INSET, y, rect.w - 2.0 * INSET, ROW);
                let fill = if ctx.focused() {
                    theme.selection()
                } else {
                    theme.control()
                };
                scene.fill(row, 4.0, fill);
            }
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [rect.x + look::PADDING, y + (ROW - layout.height()) / 2.0],
                color: theme.text(),
            });
        }
        scene.pop_clip();
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.row_at(at.point[1]).is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
        node.set_label(self.label.as_str());
        node.set_size_of_set(self.items.len());
        if let Some(selected) = self.selected {
            node.set_value(self.items[selected].as_str());
        }
        node.set_clips_children();
        node.add_action(accesskit::Action::Focus);
    }

    /// Describes the rows in view, and one more at each end so that a screen
    /// reader can move on to it. A long list would be slow to describe whole.
    fn access_parts(&self, ctx: &mut AccessCtx) {
        let rect = ctx.rect();
        let first = (self.scroll / ROW) as usize;
        let end = ((self.scroll + self.height) / ROW).ceil() as usize;
        let near = first.saturating_sub(1)..(end + 1).min(self.items.len());
        let selected = self.selected;
        let before = selected.filter(|row| *row < near.start);
        let after = selected.filter(|row| *row >= near.end);
        for row in before.into_iter().chain(near).chain(after) {
            let mut node = accesskit::Node::new(accesskit::Role::ListBoxOption);
            node.set_label(self.items[row].as_str());
            node.set_position_in_set(row);
            node.set_selected(selected == Some(row));
            node.add_action(accesskit::Action::Click);
            node.add_action(accesskit::Action::ScrollIntoView);
            let y = rect.y + INSET + row as f32 * ROW - self.scroll;
            let area = Rect::new(rect.x + INSET, y, rect.w - 2.0 * INSET, ROW);
            ctx.add(row as u32, area, node);
        }
        if let Some(row) = selected {
            // The list has the keyboard, but this is what its keys act on.
            let id = ctx.part_id(row as u32);
            ctx.node().set_active_descendant(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Fixture, NONE, actions};

    fn tracks() -> List {
        let items = (1..=10).map(|i| format!("Track {i}")).collect();
        List::new("Tracks", items, 4)
    }

    #[test]
    fn keys_reach_every_item_and_stop_at_the_ends() {
        let (mut f, id) = Fixture::with(tracks());
        for (key, index) in [
            (Key::Down, 0),
            (Key::Down, 1),
            (Key::PageDown, 5),
            (Key::End, 9),
            (Key::Up, 8),
            (Key::PageUp, 4),
            (Key::Home, 0),
        ] {
            assert_eq!(actions(f.key(key, NONE)), [Action::Selected(index)]);
        }
        assert_eq!(actions(f.key(Key::Up, NONE)), []);
        assert_eq!(f.tree.get::<List>(id).unwrap().selected(), Some(0));
    }

    #[test]
    fn the_selected_item_is_scrolled_into_view() {
        let (mut f, id) = Fixture::with(tracks());
        f.key(Key::End, NONE);
        // The last item is now in the bottom row.
        assert_eq!(actions(f.down(f.at(id, 0.5, 0.95), 1, NONE)), []);
        let top = f.down(f.at(id, 0.5, 0.05), 1, NONE);
        assert_eq!(actions(top), [Action::Selected(6)]);
    }

    #[test]
    fn scrolling_stops_at_the_ends() {
        let (mut f, id) = Fixture::with(tracks());
        let point = f.at(id, 0.5, 0.05);
        f.send(Event::Scroll {
            point,
            delta: [0.0, 2.0 * ROW],
        });
        assert_eq!(actions(f.down(point, 1, NONE)), [Action::Selected(2)]);
        f.send(Event::Scroll {
            point,
            delta: [0.0, -999.0],
        });
        assert_eq!(actions(f.down(point, 1, NONE)), [Action::Selected(0)]);
    }

    #[test]
    fn clicks_on_the_border_never_select_a_hidden_row() {
        let (mut f, id) = Fixture::with(tracks());
        let [x, y] = f.at(id, 0.5, 1.0);
        assert_eq!(actions(f.down([x, y - 2.0], 1, NONE)), []);
        f.key(Key::End, NONE);
        let [x, y] = f.at(id, 0.5, 0.0);
        assert_eq!(actions(f.down([x, y + 2.0], 1, NONE)), []);
    }

    #[test]
    fn an_empty_list_ignores_everything() {
        let (mut f, id) = Fixture::with(List::new("Tracks", vec![], 4));
        for key in [Key::Down, Key::Up, Key::End] {
            assert_eq!(actions(f.key(key, NONE)), []);
        }
        assert_eq!(actions(f.down(f.at(id, 0.5, 0.5), 1, NONE)), []);
    }

    #[test]
    fn the_program_can_change_items_and_selection() {
        let (mut f, id) = Fixture::with(tracks());
        let list = f.tree.get_mut::<List>(id).unwrap();
        list.set_selected(Some(9));
        assert_eq!(list.selected(), Some(9));
        // The last item is now in the bottom row.
        assert_eq!(actions(f.down(f.at(id, 0.5, 0.95), 1, NONE)), []);

        let list = f.tree.get_mut::<List>(id).unwrap();
        list.set_items(vec!["Kick".into(), "Snare".into()]);
        assert_eq!(list.selected(), None);
        list.set_selected(Some(2));
        assert_eq!(list.selected(), None);
        f.layout();
        let clicked = f.down(f.at(id, 0.5, 0.05), 1, NONE);
        assert_eq!(actions(clicked), [Action::Selected(0)]);
        f.tree.get_mut::<List>(id).unwrap().set_selected(None);
        assert_eq!(f.tree.get::<List>(id).unwrap().selected(), None);
    }

    #[test]
    fn it_describes_itself() {
        let (mut f, id) = Fixture::with(tracks());
        f.key(Key::Down, NONE);
        let node = f.access(id);
        assert_eq!(node.role(), accesskit::Role::ListBox);
        assert_eq!(node.label(), Some("Tracks"));
        assert_eq!(node.size_of_set(), Some(10));
        assert_eq!(node.value(), Some("Track 1"));
    }
}
