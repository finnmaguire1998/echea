//! Describes the widgets to screen readers, and passes on what they ask for.
//!
//! Keep one [`Access`] beside each [`Tree`]. After every layout, give the
//! update it returns to the system. When a screen reader asks for something,
//! call [`Tree::access_request`] and act on the outcome as after an event.

use std::collections::HashMap;

use accesskit::{
    Action, ActionData, ActionRequest, Affine, Node, NodeId, Role, TextPosition, TreeId, TreeInfo,
    TreeUpdate,
};
use fq_gfx::Rect;

use crate::tree::{Event, Handled, Outcome, Services, Tree, WidgetId};

/// Something a screen reader asked a widget to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Press the widget, as a click would.
    Press,
    /// Press one part of the widget, such as a row in a list.
    PressPart(u32),
    /// Scroll until a part can be seen.
    ShowPart(u32),
    Increment,
    Decrement,
    SetNumber(f64),
    /// Replace all of the text.
    SetText(String),
    /// Select text. Each end is a part and a character within it.
    SelectText {
        anchor: (u32, usize),
        caret: (u32, usize),
    },
}

/// The node for a widget. Its parts use the upper half of the number.
pub fn node_id(widget: WidgetId) -> NodeId {
    NodeId(widget.0)
}

fn part_id(widget: WidgetId, part: u32) -> NodeId {
    NodeId(widget.0 | (u64::from(part) + 1) << 32)
}

fn split(id: NodeId) -> (WidgetId, Option<u32>) {
    let part = (id.0 >> 32).checked_sub(1).map(|part| part as u32);
    (WidgetId(id.0 & u64::from(u32::MAX)), part)
}

/// Lets a widget describe its parts.
pub struct AccessCtx<'a> {
    id: WidgetId,
    rect: Rect,
    node: &'a mut Node,
    parts: Vec<(NodeId, Node)>,
}

impl AccessCtx<'_> {
    /// The widget's area in the window.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// The widget's own node, for referring to its parts.
    pub fn node(&mut self) -> &mut Node {
        self.node
    }

    /// The node for a part. The widget chooses the number.
    pub fn part_id(&self, part: u32) -> NodeId {
        part_id(self.id, part)
    }

    /// Adds a part covering an area of the window, after any others.
    pub fn add(&mut self, part: u32, area: Rect, mut node: Node) {
        node.set_bounds(bounds(area));
        self.parts.push((self.part_id(part), node));
    }
}

fn bounds(rect: Rect) -> accesskit::Rect {
    let [x, y, w, h] = [rect.x, rect.y, rect.w, rect.h].map(f64::from);
    accesskit::Rect::new(x, y, x + w, y + h)
}

/// Remembers what screen readers know, so that only changes are sent.
#[derive(Default)]
pub struct Access {
    sent: HashMap<NodeId, Node>,
}

impl Access {
    /// Everything that changed since the last update, or the whole tree the
    /// first time. `scale` is how many pixels there are to a point.
    ///
    /// Each update must reach the screen reader, or later ones will not make
    /// sense. If one is lost, or a screen reader starts afresh, call
    /// [`Access::reset`].
    pub fn update(&mut self, tree: &Tree, scale: f64) -> TreeUpdate {
        let mut nodes = Vec::new();
        describe(tree, tree.root(), scale, &mut nodes);
        let first = self.sent.is_empty();
        let changed = nodes
            .iter()
            .filter(|(id, node)| self.sent.get(id) != Some(node))
            .cloned()
            .collect();
        self.sent = nodes.into_iter().collect();
        TreeUpdate {
            nodes: changed,
            tree: first.then(|| TreeInfo::new(node_id(tree.root()))),
            tree_id: TreeId::ROOT,
            focus: node_id(tree.focused().unwrap_or(tree.root())),
        }
    }

    /// Forgets what was sent, so that the next update holds everything.
    pub fn reset(&mut self) {
        self.sent.clear();
    }
}

fn describe(tree: &Tree, id: WidgetId, scale: f64, nodes: &mut Vec<(NodeId, Node)>) {
    let widget = tree.widget(id);
    let mut node = Node::default();
    widget.access(&mut node);
    node.set_bounds(bounds(tree.rect(id)));
    let mut ctx = AccessCtx {
        id,
        rect: tree.rect(id),
        node: &mut node,
        parts: Vec::new(),
    };
    widget.access_parts(&mut ctx);
    let parts = ctx.parts;
    let ids = parts.iter().map(|(id, _)| *id);
    node.set_children(
        ids.chain(tree.shown_children(id).map(node_id))
            .collect::<Vec<_>>(),
    );
    if tree.clips_children(id) {
        node.set_clips_children();
    }
    if id == tree.root() {
        node.set_role(Role::Window);
        // Applies to every node, so the rest can be measured in points.
        node.set_transform(Affine::scale(scale));
    }
    nodes.push((node_id(id), node));
    nodes.extend(parts);
    for child in tree.shown_children(id) {
        describe(tree, child, scale, nodes);
    }
}

impl Tree {
    /// Does what a screen reader asked for. Act on the outcome as after an
    /// event. Ignores requests for things that are hidden or no longer exist.
    pub fn access_request(&mut self, request: ActionRequest, services: &mut Services) -> Outcome {
        let mut outcome = Outcome::default();
        let (id, part) = split(request.target_node);
        if request.target_tree != TreeId::ROOT || !self.is_shown(id) {
            return outcome;
        }
        if request.action == Action::Focus {
            return self.focus(id, services);
        }
        if let Some(request) = translate(id, part, request.action, request.data) {
            let handled = self.send_to(id, &Event::Access(request), services, &mut outcome);
            outcome.used = handled == Handled::Yes;
        }
        outcome
    }
}

fn translate(
    id: WidgetId,
    part: Option<u32>,
    action: Action,
    data: Option<ActionData>,
) -> Option<Request> {
    // Text can only be selected within one widget.
    let place = |position: TextPosition| match split(position.node) {
        (widget, Some(part)) if widget == id => Some((part, position.character_index)),
        _ => None,
    };
    Some(match (action, part, data) {
        (Action::Click, None, _) => Request::Press,
        (Action::Click, Some(part), _) => Request::PressPart(part),
        (Action::ScrollIntoView, Some(part), _) => Request::ShowPart(part),
        (Action::Increment, None, _) => Request::Increment,
        (Action::Decrement, None, _) => Request::Decrement,
        (Action::SetValue, None, Some(ActionData::NumericValue(value))) => {
            Request::SetNumber(value)
        }
        (Action::SetValue, None, Some(ActionData::Value(text))) => Request::SetText(text.into()),
        (Action::SetTextSelection, None, Some(ActionData::SetTextSelection(selection))) => {
            Request::SelectText {
                anchor: place(selection.anchor)?,
                caret: place(selection.focus)?,
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use accesskit::TextSelection;

    use super::*;
    use crate::{
        button::Button,
        list::List,
        slider::Slider,
        testing::{Fixture, NONE, Panel, actions},
        text_field::TextField,
        tree::{self, Key},
    };

    /// Follows updates by the rules that `accesskit` sets for them.
    #[derive(Default)]
    struct Reader {
        access: Access,
        nodes: HashMap<NodeId, Node>,
        focus: Option<NodeId>,
    }

    impl Reader {
        /// Takes in an update, and returns which nodes it held.
        fn read(&mut self, f: &Fixture) -> Vec<NodeId> {
            let update = self.access.update(&f.tree, 2.0);
            assert_eq!(update.tree.is_some(), self.nodes.is_empty());
            let sent: Vec<_> = update.nodes.iter().map(|(id, _)| *id).collect();
            self.nodes.extend(update.nodes);
            let mut reached = vec![NodeId(0)];
            let mut next = 0;
            while let Some(id) = reached.get(next) {
                let node = self.nodes.get(id).expect("every child was sent");
                reached.extend(node.children());
                next += 1;
            }
            for id in &sent {
                assert!(reached.contains(id), "{id:?} has no parent");
            }
            self.nodes.retain(|id, _| reached.contains(id));
            assert_eq!(self.nodes.len(), reached.len(), "a node has two parents");
            assert!(self.nodes.contains_key(&update.focus));
            self.focus = Some(update.focus);
            sent
        }

        fn node(&self, id: WidgetId) -> &Node {
            &self.nodes[&node_id(id)]
        }

        fn parts(&self, id: WidgetId) -> Vec<(NodeId, &Node)> {
            let children = self.node(id).children().iter();
            children.map(|id| (*id, &self.nodes[id])).collect()
        }
    }

    struct Window {
        f: Fixture,
        reader: Reader,
        button: WidgetId,
        slider: WidgetId,
        list: WidgetId,
        field: WidgetId,
    }

    fn window() -> Window {
        let mut f = Fixture::new();
        let tracks = (1..=10).map(|i| format!("Track {i}")).collect();
        let mut window = Window {
            button: f.add(Button::new("Play")),
            slider: f.add(Slider::new("Volume", " dB", -60.0..=6.0, 0.5, 0.0)),
            list: f.add(List::new("Tracks", tracks, 4)),
            field: f.add(TextField::new("Name", "Untitled")),
            reader: Reader::default(),
            f,
        };
        window.reader.read(&window.f);
        window
    }

    #[test]
    fn every_widget_is_described_in_order() {
        let w = window();
        let root = &w.reader.nodes[&NodeId(0)];
        assert_eq!(root.role(), Role::Window);
        let ids = [w.button, w.slider, w.list, w.field].map(node_id);
        assert_eq!(root.children(), ids);
        // Screen readers measure in pixels, and this display has two per point.
        assert_eq!(root.transform(), Some(&Affine::scale(2.0)));

        let button = w.reader.node(w.button);
        assert_eq!(button.role(), Role::Button);
        assert_eq!(button.label(), Some("Play"));
        assert_eq!(button.bounds(), Some(bounds(w.f.tree.rect(w.button))));

        let slider = w.reader.node(w.slider);
        assert_eq!(slider.role(), Role::Slider);
        assert_eq!(slider.numeric_value(), Some(0.0));
        assert_eq!(slider.min_numeric_value(), Some(-60.0));
        assert_eq!(slider.max_numeric_value(), Some(6.0));
        assert_eq!(slider.numeric_value_step(), Some(0.5));
    }

    #[test]
    fn only_changes_are_sent() {
        let mut w = window();
        assert_eq!(w.reader.read(&w.f), []);
        w.f.focus(w.slider);
        assert_eq!(w.reader.read(&w.f), []);
        w.f.key(Key::Right, NONE);
        assert_eq!(w.reader.read(&w.f), [node_id(w.slider)]);
        w.reader.access.reset();
        w.reader.nodes.clear();
        assert!(w.reader.read(&w.f).len() > 5, "everything is sent again");
    }

    #[test]
    fn both_kinds_of_focus_always_match() {
        let mut w = window();
        assert_eq!(w.reader.focus, Some(NodeId(0)), "nothing has the keyboard");
        for id in [w.button, w.slider, w.list, w.field, w.button] {
            w.f.key(Key::Tab, NONE);
            w.reader.read(&w.f);
            assert_eq!(w.f.tree.focused(), Some(id));
            assert_eq!(w.reader.focus, Some(node_id(id)));
        }
        for id in [w.field, w.list, w.slider] {
            w.f.request(node_id(id), Action::Focus, None);
            w.reader.read(&w.f);
            assert_eq!(w.f.tree.focused(), Some(id));
            assert_eq!(w.reader.focus, Some(node_id(id)));
        }
        w.f.clear_focus();
        w.reader.read(&w.f);
        assert_eq!(w.reader.focus, Some(NodeId(0)));
    }

    #[test]
    fn the_button_can_be_pressed() {
        let mut w = window();
        let outcome = w.f.request(node_id(w.button), Action::Click, None);
        assert_eq!(outcome.actions, [(w.button, tree::Action::Pressed)]);
    }

    #[test]
    fn the_slider_can_be_moved() {
        let mut w = window();
        let id = node_id(w.slider);
        let mut moved = |action, data| actions(w.f.request(id, action, data));
        let changed = |value| vec![tree::Action::ValueChanged(value)];
        assert_eq!(moved(Action::Increment, None), changed(0.5));
        assert_eq!(moved(Action::Decrement, None), changed(0.0));
        let number = ActionData::NumericValue(-12.1);
        assert_eq!(moved(Action::SetValue, Some(number)), changed(-12.0));
        for (text, value) in [("-6 dB", -6.0), ("3", 3.0)] {
            let text = ActionData::Value(text.into());
            assert_eq!(moved(Action::SetValue, Some(text)), changed(value));
        }
        let nonsense = ActionData::Value("loud".into());
        assert_eq!(moved(Action::SetValue, Some(nonsense)), []);
        assert_eq!(moved(Action::SetValue, None), []);
        w.reader.read(&w.f);
        assert_eq!(w.reader.node(w.slider).value(), Some("3.0 dB"));
    }

    #[test]
    fn the_list_describes_its_visible_rows() {
        let mut w = window();
        let list = w.reader.node(w.list);
        assert_eq!(list.role(), Role::ListBox);
        assert_eq!(list.size_of_set(), Some(10));
        assert_eq!(list.active_descendant(), None);
        let rows = w.reader.parts(w.list);
        // One more than fits, so that a screen reader can move on to it.
        let labels: Vec<_> = rows.iter().map(|(_, row)| row.label().unwrap()).collect();
        let expected = ["Track 1", "Track 2", "Track 3", "Track 4", "Track 5"];
        assert_eq!(labels, expected);
        for (i, (_, row)) in rows.iter().enumerate() {
            assert_eq!(row.role(), Role::ListBoxOption);
            assert_eq!(row.position_in_set(), Some(i));
            assert_eq!(row.is_selected(), Some(false));
        }
        let [first, second] = [0, 1].map(|i| rows[i].1.bounds().unwrap());
        assert_eq!(first.y1, second.y0);
        assert!(first.y0 >= list.bounds().unwrap().y0);

        w.f.focus(w.list);
        w.f.key(Key::End, NONE);
        w.reader.read(&w.f);
        let rows = w.reader.parts(w.list);
        let (id, last) = *rows.last().unwrap();
        assert_eq!((rows.len(), last.label()), (5, Some("Track 10")));
        assert_eq!(last.is_selected(), Some(true));
        let list = w.reader.node(w.list);
        assert_eq!(list.active_descendant(), Some(id));
        assert_eq!(list.value(), Some("Track 10"));
        assert!(last.bounds().unwrap().y1 <= list.bounds().unwrap().y1);
    }

    #[test]
    fn the_selected_row_is_described_even_when_scrolled_away() {
        let mut w = window();
        w.f.focus(w.list);
        w.f.key(Key::Home, NONE);
        w.f.send(Event::Scroll {
            point: w.f.at(w.list, 0.5, 0.5),
            delta: [0.0, 999.0],
        });
        w.reader.read(&w.f);
        let rows = w.reader.parts(w.list);
        let labels: Vec<_> = rows.iter().map(|(_, row)| row.label().unwrap()).collect();
        let expected = [
            "Track 1", "Track 6", "Track 7", "Track 8", "Track 9", "Track 10",
        ];
        assert_eq!(labels, expected);
    }

    #[test]
    fn a_row_can_be_picked_or_scrolled_into_view() {
        let mut w = window();
        let (fifth, _) = w.reader.parts(w.list)[4];
        let shown = w.f.request(fifth, Action::ScrollIntoView, None);
        assert_eq!((shown.redraw, shown.actions), (true, vec![]));
        w.reader.read(&w.f);
        let area = w.reader.nodes[&fifth].bounds().unwrap();
        assert!(area.y1 <= w.reader.node(w.list).bounds().unwrap().y1);

        let picked = w.f.request(fifth, Action::Click, None);
        assert_eq!(picked.actions, [(w.list, tree::Action::Selected(4))]);
        // Clicking gives a list the keyboard, but a screen reader decides that
        // for itself.
        assert_eq!(w.f.tree.focused(), None);
        w.f.request(fifth, Action::Focus, None);
        assert_eq!(w.f.tree.focused(), Some(w.list));
    }

    #[test]
    fn requests_for_what_is_gone_do_nothing() {
        let mut w = window();
        let (fifth, _) = w.reader.parts(w.list)[4];
        w.f.tree.get_mut::<List>(w.list).unwrap().set_items(vec![]);
        w.f.layout();
        for id in [fifth, NodeId(99), NodeId(u64::MAX)] {
            for action in [Action::Click, Action::ScrollIntoView, Action::Focus] {
                let outcome = w.f.request(id, action, None);
                assert_eq!(outcome.actions, []);
            }
        }
        w.reader.read(&w.f);
        assert_eq!(w.reader.parts(w.list).len(), 0);
    }

    /// What a screen reader takes the text and the selection to be.
    fn selection(w: &Window) -> (String, String) {
        let runs = w.reader.parts(w.field);
        let (mut text, mut starts) = (String::new(), HashMap::new());
        for (id, run) in runs {
            assert_eq!(run.role(), Role::TextRun);
            let value = run.value().unwrap();
            let lengths = run.character_lengths();
            let total: usize = lengths.iter().map(|l| usize::from(*l)).sum();
            assert_eq!(total, value.len());
            assert_eq!(run.character_positions().unwrap().len(), lengths.len());
            assert_eq!(run.character_widths().unwrap().len(), lengths.len());
            starts.insert(id, (text.len(), lengths));
            text += value;
        }
        let TextSelection { anchor, focus } = *w.reader.node(w.field).text_selection().unwrap();
        let [a, b] = [anchor, focus].map(
            |TextPosition {
                 node,
                 character_index,
             }| {
                let (start, lengths) = starts[&node];
                let before = lengths[..character_index].iter();
                start + before.map(|l| usize::from(*l)).sum::<usize>()
            },
        );
        let selected = text[a.min(b)..a.max(b)].to_owned();
        (text, selected)
    }

    #[test]
    fn the_field_describes_its_text_and_selection() {
        let mut w = window();
        assert_eq!(selection(&w), (String::new(), String::new()));
        w.f.focus(w.field);
        w.f.send(Event::Text("one 🎸 café".into()));
        w.f.key(Key::Left, crate::testing::SHIFT);
        w.f.key(Key::Left, crate::testing::SHIFT);
        w.reader.read(&w.f);
        assert_eq!(selection(&w), ("one 🎸 café".into(), "fé".into()));
        assert_eq!(w.reader.node(w.field).value(), Some("one 🎸 café"));
        let (_, run) = w.reader.parts(w.field)[0];
        assert_eq!(run.word_starts(), [0, 4, 6]);
        assert_eq!(run.character_lengths(), [1, 1, 1, 1, 4, 1, 1, 1, 1, 2]);
        let positions = run.character_positions().unwrap();
        assert!(positions.is_sorted());
        let field = w.reader.node(w.field).bounds().unwrap();
        let area = run.bounds().unwrap();
        assert!(area.x0 >= field.x0 && area.y0 >= field.y0 && area.y1 <= field.y1);
        assert!(area.x1 > area.x0);
    }

    #[test]
    fn long_text_is_split_into_runs_that_know_their_neighbours() {
        let mut w = window();
        w.f.focus(w.field);
        // One visible character can be longer than a run's lengths can hold.
        let text = format!(
            "{}{}",
            "ab ".repeat(100),
            "e\u{301}".repeat(3) + &"\u{301}".repeat(200)
        );
        w.f.send(Event::Text(text.clone()));
        w.f.key(Key::Character('a'), crate::testing::COMMAND);
        w.reader.read(&w.f);
        assert_eq!(selection(&w), (text.clone(), text));
        let runs = w.reader.parts(w.field);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].1.next_on_line(), Some(runs[1].0));
        assert_eq!(runs[1].1.previous_on_line(), Some(runs[0].0));
        assert_eq!(runs[1].1.next_on_line(), None);
    }

    #[test]
    fn a_screen_reader_can_select_text() {
        let mut w = window();
        w.f.focus(w.field);
        w.f.send(Event::Text("one café".into()));
        w.reader.read(&w.f);
        let (run, _) = w.reader.parts(w.field)[0];
        let at = |character_index| TextPosition {
            node: run,
            character_index,
        };
        let data = ActionData::SetTextSelection(TextSelection {
            anchor: at(4),
            focus: at(8),
        });
        assert!(
            w.f.request(node_id(w.field), Action::SetTextSelection, Some(data))
                .redraw
        );
        w.reader.read(&w.f);
        assert_eq!(selection(&w).1, "café");
        // The text may have changed since the screen reader last looked.
        let data = ActionData::SetTextSelection(TextSelection {
            anchor: at(99),
            focus: at(99),
        });
        w.f.request(node_id(w.field), Action::SetTextSelection, Some(data));
        w.reader.read(&w.f);
        assert_eq!(selection(&w).1, "");
    }

    #[test]
    fn a_screen_reader_can_replace_the_text() {
        let mut w = window();
        w.f.focus(w.field);
        w.f.send(Event::Composition {
            text: "に".into(),
            cursor: Some((3, 3)),
        });
        w.reader.read(&w.f);
        assert_eq!(selection(&w).0, "に");
        let mut set = |text: &str| {
            let data = Some(ActionData::Value(text.into()));
            w.f.request(node_id(w.field), Action::SetValue, data)
        };
        let outcome = set("Kick\ndrum");
        assert!(outcome.reset_input_method, "it still holds the composition");
        assert_eq!(actions(outcome), [tree::Action::TextChanged]);
        assert_eq!(actions(set("Kick drum")), []);
        w.reader.read(&w.f);
        assert_eq!(selection(&w).0, "Kick drum");
    }

    /// Needs a Hebrew font.
    #[cfg(target_os = "macos")]
    #[test]
    fn mixed_directions_become_separate_runs() {
        let mut w = window();
        w.f.focus(w.field);
        w.f.send(Event::Text("abc שלום".into()));
        w.f.key(Key::Character('a'), crate::testing::COMMAND);
        w.reader.read(&w.f);
        assert_eq!(selection(&w).1, "abc שלום");
        let runs = w.reader.parts(w.field);
        let directions: Vec<_> = runs.iter().map(|(_, run)| run.text_direction()).collect();
        use accesskit::TextDirection::{LeftToRight, RightToLeft};
        assert_eq!(directions, [Some(LeftToRight), Some(RightToLeft)]);
        let positions = runs[1].1.character_positions().unwrap();
        assert_eq!(positions[0], 0.0);
        assert!(positions.is_sorted());
    }

    #[test]
    fn a_removed_widget_is_forgotten() {
        let mut w = window();
        let (row, _) = w.reader.parts(w.list)[0];
        w.f.focus(w.list);
        w.reader.read(&w.f);
        let _ = w.f.remove(w.list);
        w.reader.read(&w.f);
        assert_eq!(w.reader.focus, Some(NodeId(0)));
        // The reader may not have caught up yet when it asks for something.
        for id in [node_id(w.list), row] {
            assert!(!w.reader.nodes.contains_key(&id));
            for action in [Action::Click, Action::ScrollIntoView, Action::Focus] {
                assert_eq!(w.f.request(id, action, None), Outcome::default());
            }
        }
        // Whatever comes next must not be mistaken for it.
        let new = w.f.add(Button::new("New"));
        w.reader.read(&w.f);
        assert_ne!(new, w.list);
        assert_eq!(w.reader.node(new).label(), Some("New"));
    }

    #[test]
    fn moving_a_child_sends_only_its_parent() {
        let mut w = window();
        let panel = w.f.add(Panel::default());
        let [a, b, c] = [(); 3].map(|()| w.f.add_to(panel, Panel::default()));
        w.reader.read(&w.f);
        w.f.tree.move_child(c, 0);
        assert_eq!(w.reader.read(&w.f), [node_id(panel)]);
        assert_eq!(w.reader.node(panel).children(), [c, a, b].map(node_id));
    }

    #[test]
    fn a_hidden_widget_is_not_described() {
        let mut w = window();
        let outer = w.f.add(Panel::default());
        let child = w.f.add_to(outer, Panel::default());
        let button = w.f.add_to(child, Button::new("Inside"));
        w.f.focus(button);
        w.reader.read(&w.f);
        assert_eq!(w.reader.focus, Some(node_id(button)));

        w.f.panel(outer).hidden = vec![child];
        w.f.layout();
        w.reader.read(&w.f);
        assert_eq!(w.reader.focus, Some(NodeId(0)));
        assert_eq!(w.reader.node(outer).children(), []);
        for id in [child, button].map(node_id) {
            assert!(!w.reader.nodes.contains_key(&id));
            for action in [Action::Click, Action::Focus] {
                assert_eq!(w.f.request(id, action, None), Outcome::default());
            }
        }

        w.f.panel(outer).hidden.clear();
        w.f.layout();
        w.reader.read(&w.f);
        assert_eq!(w.reader.node(button).label(), Some("Inside"));
        let pressed = w.f.request(node_id(button), Action::Click, None);
        assert_eq!(pressed.actions, [(button, tree::Action::Pressed)]);
    }

    #[test]
    fn screen_readers_know_which_widgets_clip_their_children() {
        let mut w = window();
        let panel = w.f.add(Panel::default());
        for clips in [false, true, false] {
            w.f.panel(panel).clips = clips;
            w.f.layout();
            w.reader.read(&w.f);
            assert_eq!(w.reader.node(panel).clips_children(), clips);
        }
    }
}
