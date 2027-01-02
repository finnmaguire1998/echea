//! A row of tabs.

use fq_gfx::{Primitive, Rect, Scene, TextLayout};

use crate::{
    icon::{self, Icon},
    look, motion,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

/// Space between tabs.
const GAP: f32 = 4.0;
/// Space between a name and the mark after it.
const MARK_GAP: f32 = 6.0;
/// The line below the chosen tab.
const LINE: f32 = 1.0;
/// The dot after a name that has one, and the space before it.
const DOT: f32 = 4.0;
const DOT_GAP: f32 = 4.0;

// What moves by itself.
const LINE_X: u8 = 0;
const LINE_WIDTH: u8 = 1;
/// How bright the first name is. The other names follow.
const BRIGHT: u8 = 2;

/// A row of tabs, one of which is selected. Sends [`Action::Selected`].
pub struct Tabs {
    label: String,
    names: Vec<String>,
    /// Which names have a dot. Any that are missing have none.
    dotted: Vec<bool>,
    shaped: Vec<TextLayout>,
    selected: usize,
    height: f32,
    /// The room at each side of a name, which shrinks if the row is narrow.
    padding: f32,
    /// The one under the pointer. Left as it was when the pointer goes elsewhere.
    pointed: Option<usize>,
    /// See [`set_marks`](Self::set_marks).
    marks: Vec<usize>,
    mark: Icon,
}

impl Tabs {
    /// Selects the first. `label` names the whole row.
    pub fn new(label: impl Into<String>, tabs: &[&str]) -> Self {
        Self {
            label: label.into(),
            names: tabs.iter().map(|name| (*name).to_owned()).collect(),
            dotted: Vec::new(),
            shaped: Vec::new(),
            selected: 0,
            height: look::CONTROL_HEIGHT,
            padding: look::PADDING,
            pointed: None,
            marks: Vec::new(),
            mark: Icon::OwnWindow,
        }
    }

    /// Makes the row higher than its focus ring, with the line at its bottom.
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Selects one without reporting it. Ignores an index past the end.
    pub fn select(&mut self, index: usize) {
        if index < self.names.len() {
            self.selected = index;
        }
    }

    /// Puts these tabs in place of the others. The first is selected if the one that was
    /// is gone. Lay out again afterwards.
    pub fn set_tabs(&mut self, tabs: &[&str]) {
        if self.names != tabs {
            self.names = tabs.iter().map(|name| (*name).to_owned()).collect();
            self.shaped.clear();
            if self.selected >= self.names.len() {
                self.selected = 0;
            }
        }
    }

    /// Puts a small dot after the names of these tabs. Returns whether that is a change.
    pub fn set_dots(&mut self, dotted: &[bool]) -> bool {
        let changed = self.dotted != dotted;
        if changed {
            self.dotted = dotted.to_vec();
        }
        changed
    }

    /// Puts a small picture after the names of these tabs, whose contents are somewhere
    /// else. Choosing such a tab is reported each time, and the selected one stays as it is.
    /// If the selected one is marked itself, none looks chosen.
    pub fn set_marks(&mut self, marks: &[usize], icon: Icon) {
        self.marks = marks.to_vec();
        self.mark = icon;
    }

    fn is_marked(&self, index: usize) -> bool {
        self.marks.contains(&index)
    }

    /// The names, in order.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Changes the words on the tabs. There must be as many as before.
    pub fn set_names(&mut self, names: &[&str]) {
        debug_assert_eq!(names.len(), self.names.len());
        if self.names != names {
            self.names = names.iter().map(|name| (*name).to_owned()).collect();
            self.shaped.clear();
        }
    }

    /// The left edge and width of each tab, from the row's own left edge.
    fn places(&self) -> impl Iterator<Item = [f32; 2]> {
        let padding = self.padding;
        let names = self.shaped.iter().enumerate();
        names.scan(0.0, move |next, (index, name)| {
            let mark = self.is_marked(index);
            let mark = if mark { MARK_GAP + icon::SIZE } else { 0.0 };
            let (x, width) = (*next, name.width() + mark + 2.0 * padding);
            *next += width + GAP;
            Some([x, width])
        })
    }

    /// The tab at this distance from the row's left edge.
    fn at(&self, x: f32) -> Option<usize> {
        self.places()
            .position(|[left, width]| (left..left + width).contains(&x))
    }

    fn change(&mut self, index: usize, ctx: &mut EventCtx) {
        let marked = self.is_marked(index);
        if (marked || index != self.selected) && index < self.names.len() {
            if !marked {
                self.selected = index;
            }
            ctx.emit(Action::Selected(index));
        }
    }
}

impl Widget for Tabs {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.shaped.is_empty() {
            let shape = |name: &String| ctx.text.layout(name, look::STRONG_TEXT, None);
            self.shaped = self.names.iter().map(shape).collect();
        }
        let names: f32 = self.shaped.iter().map(TextLayout::width).sum();
        let names = names + self.marks.len() as f32 * (MARK_GAP + icon::SIZE);
        let count = self.shaped.len().max(1) as f32;
        let spare = (max.w - names - GAP * (count - 1.0)) / (2.0 * count);
        self.padding = spare.clamp(0.0, look::PADDING);
        let width = self.places().last().map_or(0.0, |[x, width]| x + width);
        Size::new(width.min(max.w), self.height.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                if let Some(index) = self.at(point[0]) {
                    self.change(index, ctx);
                }
            }
            Event::PointerMove { point } => {
                let pointed = self.at(point[0]);
                if self.pointed != pointed {
                    self.pointed = pointed;
                    ctx.redraw();
                }
                return Handled::No;
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let index = match key {
                    Key::Left => self.selected.saturating_sub(1),
                    Key::Right => self.selected + 1,
                    Key::Home => 0,
                    Key::End => self.names.len().saturating_sub(1),
                    _ => return Handled::No,
                };
                self.change(index, ctx);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let row = ctx.rect();
        let chosen = Some(self.selected).filter(|index| !self.is_marked(*index));
        if let Some(([x, width], name)) =
            chosen.and_then(|index| self.places().zip(&self.shaped).nth(index))
        {
            let place = |part, target| ctx.slide(part, target, motion::SLIDE);
            let line = Rect::new(
                row.x + place(LINE_X, x + self.padding),
                row.y + row.h - LINE,
                place(LINE_WIDTH, name.width()),
                LINE,
            );
            scene.fill(line, 0.0, theme.text());
            if ctx.shows_ring() {
                let h = row.h.min(look::CONTROL_HEIGHT);
                let y = row.y + (row.h - h) / 2.0;
                look::ring(
                    scene,
                    theme,
                    Rect::new(row.x + x, y, width, h),
                    look::RADIUS,
                );
            }
        }
        for (index, ([x, _], name)) in self.places().zip(&self.shaped).enumerate() {
            let bright = chosen == Some(index) || ctx.hovered() && self.pointed == Some(index);
            let bright = ctx.ease(BRIGHT + index as u8, bright.into(), motion::hover(bright));
            let color = theme.faint_text().mix(theme.text(), bright);
            let left = row.x + x + self.padding;
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [left, row.y + (row.h - name.height()) / 2.0],
                color,
            });
            if self.dotted.get(index) == Some(&true) {
                let x = row.x + x + self.padding + name.width() + DOT_GAP;
                let dot = Rect::new(x, row.y + (row.h - DOT) / 2.0, DOT, DOT);
                scene.fill(dot, DOT / 2.0, theme.accent());
            }
            if self.is_marked(index) {
                let middle = left + name.width() + MARK_GAP + icon::SIZE / 2.0;
                self.mark.paint(scene, [middle, row.y + row.h / 2.0], color);
            }
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.at(at.point[0]).is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::TabList);
        node.set_label(self.label.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        look::Theme,
        testing::{COMMAND, Fixture, NONE, actions},
        tree::{Motion, WidgetId},
    };
    use std::time::{Duration, Instant};

    #[test]
    fn the_chosen_tab_has_a_thin_line_and_no_tab_has_a_box() {
        for theme in Theme::ALL {
            let (mut f, id) = three();
            f.tree.set_theme(theme);
            f.clear_focus();
            let row = f.tree.rect(id);
            for index in [0, 2] {
                f.tree.get_mut::<Tabs>(id).unwrap().select(index);
                let mut inks = [theme.faint_text(); 3];
                inks[index] = theme.text();
                assert_eq!(f.inks(), inks);
                let tabs = f.tree.get::<Tabs>(id).unwrap();
                let [x, _] = tabs.places().nth(index).unwrap();
                let name = tabs.shaped[index].width();
                let line = Rect::new(row.x + x + look::PADDING, row.y + row.h - 1.0, name, 1.0);
                let mut quads = f.painted().into_iter().filter_map(|item| match item {
                    Primitive::Quad { rect, fill, .. } => Some((rect, fill)),
                    _ => None,
                });
                assert_eq!(quads.next(), Some((line, theme.text())));
                assert_eq!(quads.next(), None);
            }
        }
    }

    #[test]
    fn a_tab_is_brighter_under_the_pointer() {
        for theme in Theme::ALL {
            let (mut f, id) = three();
            f.tree.set_theme(theme);
            let (text, faint) = (theme.text(), theme.faint_text());
            let row = f.tree.rect(id);
            let places: Vec<_> = f.tree.get::<Tabs>(id).unwrap().places().collect();
            let at = |x| [row.x + x, row.y + 10.0];
            assert_eq!(f.inks(), [text, faint, faint]);
            for (x, inks, redraw) in [
                (places[1][0] + 5.0, [text, text, faint], true),
                (places[1][0] + 6.0, [text, text, faint], false),
                (places[2][0] + 5.0, [text, faint, text], true),
                // Between two tabs.
                (places[2][0] - GAP / 2.0, [text, faint, faint], true),
                (places[1][0] + 5.0, [text, text, faint], true),
            ] {
                assert_eq!(f.move_to(at(x)).redraw, redraw);
                assert_eq!(f.inks(), inks);
            }
            assert!(f.send(Event::PointerLeave).redraw);
            assert_eq!(f.inks(), [text, faint, faint]);
        }
    }

    #[test]
    fn a_higher_row_has_its_line_at_the_bottom_and_its_ring_around_the_name() {
        let tabs = Tabs::new("Panel", &["Notes", "Sound"]).height(40.0);
        let (mut f, id) = Fixture::with(tabs);
        f.key(Key::Home, NONE);
        let row = f.tree.rect(id);
        assert_eq!(row.h, 40.0);
        let quads = f.painted().into_iter().filter_map(|item| match item {
            Primitive::Quad { rect, .. } => Some(rect),
            _ => None,
        });
        let quads: Vec<_> = quads.collect();
        let [line, ring] = quads[..] else {
            panic!("{quads:?}");
        };
        assert_eq!((line.y, line.h), (row.y + 39.0, 1.0));
        let reach = look::RING_REACH;
        assert_eq!((ring.y, ring.h), (row.y + 8.0 - reach, 24.0 + 2.0 * reach));
        // All of its height can be clicked.
        let x = row.x + row.w - 5.0;
        assert_eq!(
            actions(f.down([x, row.y + 1.0], 1, NONE)),
            [Action::Selected(1)]
        );
    }

    #[test]
    fn a_tab_can_have_a_dot_after_its_name() {
        let (mut f, id) = three();
        f.clear_focus();
        let count = f.painted().len();
        let tabs = f.tree.get_mut::<Tabs>(id).unwrap();
        assert!(tabs.set_dots(&[false, true, false]));
        assert!(!tabs.set_dots(&[false, true, false]));
        let [x, width] = tabs.places().nth(1).unwrap();
        let row = f.tree.rect(id);
        let painted = f.painted();
        assert_eq!(painted.len(), count + 1);
        let dots = painted.into_iter().filter_map(|item| match item {
            Primitive::Quad { rect, fill, .. } if rect.w == DOT => Some((rect, fill)),
            _ => None,
        });
        let dots: Vec<_> = dots.collect();
        let [(dot, color)] = dots[..] else {
            panic!("{dots:?}");
        };
        assert_eq!(color, f.tree.theme().accent());
        let end = row.x + x + width;
        assert!(dot.x > end - look::PADDING && dot.x + dot.w < end);
    }

    #[test]
    fn a_marked_tab_shows_its_icon_and_says_so_when_chosen_but_is_never_the_chosen_one() {
        let (mut f, id) = three();
        let before = f.tree.rect(id);
        let tabs = |f: &mut Fixture, icon: Option<usize>| {
            let tabs = f.tree.get_mut::<Tabs>(id).unwrap();
            let marks: Vec<usize> = icon.into_iter().collect();
            tabs.set_marks(&marks, Icon::OwnWindow);
            f.layout();
        };
        tabs(&mut f, Some(2));
        let row = f.tree.rect(id);
        assert_eq!(row.w, before.w + MARK_GAP + icon::SIZE);
        let last = f.tree.get::<Tabs>(id).unwrap().places().nth(2).unwrap();
        // The arrow's lines are after the name, inside the tab.
        let lines = f.painted().into_iter().filter_map(|item| match item {
            Primitive::Line { from, to, .. } => Some([from, to]),
            _ => None,
        });
        let lines: Vec<_> = lines.flatten().collect();
        assert!(!lines.is_empty());
        for [x, y] in lines {
            let right = row.x + last[0] + last[1] - look::PADDING;
            assert!((right - icon::SIZE..right).contains(&x));
            assert!((row.y..row.y + row.h).contains(&y));
        }
        // Each click says so, and so does a key.
        let on_mark = [row.x + row.w - look::PADDING - 2.0, row.y + 10.0];
        for _ in 0..2 {
            assert_eq!(actions(f.down(on_mark, 1, NONE)), [Action::Selected(2)]);
            assert_eq!(actions(f.key(Key::End, NONE)), [Action::Selected(2)]);
            assert_eq!(selected(&f, id), 0);
        }
        // Nothing is left of it afterwards.
        tabs(&mut f, None);
        f.clear_focus();
        f.send(Event::PointerLeave);
        f.tree.hide_ring();
        let (mut fresh, _) = three();
        fresh.clear_focus();
        assert_eq!(f.tree.rect(id), before);
        assert_eq!(f.inks(), fresh.inks());
        assert_eq!(f.painted().len(), fresh.painted().len());
    }

    fn three() -> (Fixture, WidgetId) {
        Fixture::with(Tabs::new("Panel", &["Notes", "Sound", "Mixer"]))
    }

    fn selected(f: &Fixture, id: WidgetId) -> usize {
        f.tree.get::<Tabs>(id).unwrap().selected()
    }

    #[test]
    fn a_click_selects_a_tab_once() {
        let (mut f, id) = three();
        f.clear_focus();
        let places: Vec<_> = f.tree.get::<Tabs>(id).unwrap().places().collect();
        let row = f.tree.rect(id);
        for index in [2, 1, 0] {
            let [x, width] = places[index];
            for (at, first) in [(x + 1.0, true), (x + width - 1.0, false)] {
                let point = [row.x + at, row.y + 10.0];
                let outcome = f.down(point, 1, NONE);
                f.up(point);
                let expected = first.then_some(Action::Selected(index));
                assert_eq!(actions(outcome), Vec::from_iter(expected));
            }
            assert_eq!(selected(&f, id), index);
        }
        assert_eq!(f.tree.focused(), Some(id));
        // Between two tabs.
        let gap = [row.x + places[1][0] - GAP / 2.0, row.y + 10.0];
        assert_eq!(actions(f.down(gap, 1, NONE)), []);
    }

    #[test]
    fn keys_select_and_stop_at_both_ends() {
        let (mut f, id) = three();
        for (key, index) in [
            (Key::Right, 1),
            (Key::End, 2),
            (Key::Left, 1),
            (Key::Home, 0),
        ] {
            assert_eq!(actions(f.key(key, NONE)), [Action::Selected(index)]);
        }
        for key in [Key::Left, Key::Home] {
            let outcome = f.key(key, NONE);
            assert!(outcome.used);
            assert_eq!(actions(outcome), []);
        }
        f.key(Key::End, NONE);
        for key in [Key::Right, Key::End] {
            assert_eq!(actions(f.key(key, NONE)), []);
        }
        assert_eq!(f.tree.focused(), Some(id), "the keyboard stays");
    }

    #[test]
    fn other_keys_are_left_for_the_program() {
        let (mut f, _) = three();
        for key in [Key::Space, Key::Enter, Key::Escape, Key::Up, Key::Down] {
            assert!(!f.key(key, NONE).used, "{key:?}");
        }
        assert!(!f.key(Key::Right, COMMAND).used);
    }

    #[test]
    fn selecting_from_outside_is_not_reported() {
        let (mut f, id) = three();
        let tabs = f.tree.get_mut::<Tabs>(id).unwrap();
        tabs.select(1);
        tabs.select(3);
        assert_eq!(tabs.selected(), 1);
    }

    #[test]
    fn a_single_tab_stays_selected() {
        let (mut f, id) = Fixture::with(Tabs::new("Panel", &["Notes"]));
        for key in [Key::Right, Key::Left, Key::End] {
            assert_eq!(actions(f.key(key, NONE)), []);
        }
        assert_eq!(actions(f.down(f.at(id, 0.5, 0.5), 1, NONE)), []);
        assert_eq!(selected(&f, id), 0);
    }

    /// The left edge and width of the line, measured from the row's left edge.
    fn line(f: &mut Fixture, id: WidgetId, now: Instant) -> [f32; 2] {
        f.tree.set_time(now);
        let left = f.tree.rect(id).x;
        let line = f.painted().into_iter().find_map(|item| match item {
            Primitive::Quad {
                rect, border: 0.0, ..
            } => Some(rect),
            _ => None,
        });
        let line = line.expect("there is a line");
        [line.x - left, line.w]
    }

    /// Where the line belongs for each tab.
    fn ends(f: &Fixture, id: WidgetId) -> Vec<[f32; 2]> {
        let tabs = f.tree.get::<Tabs>(id).unwrap();
        let names = tabs.places().zip(&tabs.shaped);
        names
            .map(|([x, _], name)| [x + look::PADDING, name.width()])
            .collect()
    }

    fn assert_close(one: [f32; 2], other: [f32; 2]) {
        let mut parts = one.iter().zip(other);
        assert!(
            parts.all(|(one, other)| (one - other).abs() < 1e-2),
            "{one:?} is not {other:?}"
        );
    }

    fn part_way(from: [f32; 2], to: [f32; 2], part: f32) -> [f32; 2] {
        std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part)
    }

    #[test]
    fn the_line_slides_to_another_tab() {
        let (mut f, id) = three();
        f.clear_focus();
        f.tree.set_motion(Motion::Full);
        let (start, ends) = (Instant::now(), ends(&f, id));
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(line(&mut f, id, start), ends[0]);
        f.tree.get_mut::<Tabs>(id).unwrap().select(1);
        assert_eq!(line(&mut f, id, start), ends[0]);
        let halfway = line(&mut f, id, at(100));
        assert_close(halfway, part_way(ends[0], ends[1], 0.875));
        // It carries on from there to a third one, without a visit to the second.
        f.tree.get_mut::<Tabs>(id).unwrap().select(2);
        assert_close(line(&mut f, id, at(100)), halfway);
        let next = line(&mut f, id, at(200));
        assert_close(next, part_way(halfway, ends[2], 0.875));
        assert_close(line(&mut f, id, at(300)), ends[2]);
        assert!(!f.tree.is_moving(at(300)));
    }

    #[test]
    fn the_line_is_there_at_once_if_only_fades_are_allowed() {
        let (mut f, id) = three();
        f.clear_focus();
        f.tree.set_motion(Motion::FadesOnly);
        let (start, ends) = (Instant::now(), ends(&f, id));
        line(&mut f, id, start);
        f.tree.get_mut::<Tabs>(id).unwrap().select(1);
        assert_eq!(line(&mut f, id, start), ends[1]);
        let (text, faint) = (Theme::default().text(), Theme::default().faint_text());
        assert_eq!(f.inks(), [text, faint, faint], "the names still fade");
        f.tree.set_time(start + Duration::from_millis(160));
        assert_eq!(f.inks(), [faint, text, faint]);
    }

    #[test]
    fn a_name_fades_under_the_pointer() {
        let (mut f, id) = three();
        f.tree.set_motion(Motion::Full);
        let (start, theme) = (Instant::now(), Theme::default());
        f.tree.set_time(start);
        f.painted();
        let x = ends(&f, id)[1][0];
        let row = f.tree.rect(id);
        f.move_to([row.x + x, row.y + 10.0]);
        assert_eq!(f.inks()[1], theme.faint_text());
        f.tree.set_time(start + Duration::from_millis(60));
        let half = f.inks()[1];
        assert!(half != theme.faint_text() && half != theme.text());
        f.tree.set_time(start + Duration::from_millis(120));
        assert_eq!(f.inks()[1], theme.text());
    }

    #[test]
    fn names_move_closer_in_a_narrow_row_and_stay_whole() {
        let width = |room| {
            let (mut f, id) = Fixture::with(Tabs::new("Panel", &["Notes", "Sound", "Mixer"]));
            f.size = Size::new(room, 40.0);
            f.layout();
            f.tree.rect(id).w
        };
        let natural = width(1_000.0);
        assert!(width(natural - 30.0) <= natural - 30.0 + 0.01);
    }
}
