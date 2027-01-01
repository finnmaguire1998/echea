//! The box that explains what is under the pointer, or says what pressing it did.

use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

use fq_gfx::{Primitive, Rect, Scene, TextLayout, TextSystem};

use crate::{
    look::{self, Theme},
    menu, motion,
    tree::{Size, WidgetId},
};

/// How long the pointer rests on something before the box shows.
const REST: Duration = Duration::from_millis(500);
/// After leaving something with a box, how long there is to reach the next one and get its
/// box at once. There are gaps between buttons.
const NEXT: Duration = Duration::from_millis(300);
/// How long a result stays.
const RESULT: Duration = Duration::from_secs(3);

const WIDEST: f32 = 260.0;
const PADDING: [f32; 2] = [10.0, 8.0];
/// Between the name and the shortcut.
const SHORTCUT_GAP: f32 = 8.0;
/// Between the name and the explanation.
const LINE_GAP: f32 = 3.0;

/// What a widget says about itself while the pointer rests on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Help {
    pub name: String,
    /// The keys that do the same, such as "⌘Z". Can be empty.
    pub shortcut: String,
    /// Empty if the name says enough.
    pub about: Cow<'static, str>,
    /// The usual name, in a line of its own. Empty if there is none.
    pub also: Cow<'static, str>,
}

/// Something to say beside a widget for a while.
struct Said {
    id: WidgetId,
    text: String,
    until: Instant,
}

/// What a box says.
#[derive(Clone, PartialEq)]
enum Words {
    Help(Help),
    Result(String),
}

/// Words that were measured, and where they go.
struct Laid {
    words: Words,
    /// Each with its place in the box, and whether it is faint.
    lines: Vec<(TextLayout, [f32; 2], bool)>,
    size: Size,
    area: Rect,
}

/// Decides when the box shows, and draws it.
#[derive(Default)]
pub(crate) struct HelpBox {
    /// The widget under the pointer, if it has help.
    over: Option<WidgetId>,
    /// When help for that shows. `None` once it does, or if it must not.
    due: Option<Instant>,
    /// Help shows for the widget under the pointer.
    open: bool,
    /// When the pointer last left something whose help showed.
    left: Option<Instant>,
    /// Something was pressed or typed while the pointer was here, so there is no help until
    /// the pointer has been elsewhere.
    quiet: Option<WidgetId>,
    said: Option<Said>,
    laid: Option<Laid>,
}

impl HelpBox {
    /// Follows the pointer. `hovered` is the widget under it, and `has_help` whether that has
    /// something to say. Returns whether to draw again.
    pub fn follow(&mut self, hovered: Option<WidgetId>, has_help: bool, now: Instant) -> bool {
        if self.quiet != hovered {
            self.quiet = None;
        }
        let over = hovered.filter(|_| has_help && self.quiet.is_none());
        if self.over == over {
            return false;
        }
        let was_open = std::mem::take(&mut self.open);
        if was_open {
            self.left = Some(now);
        }
        (self.over, self.due) = (over, None);
        if over.is_some() {
            let soon = self
                .left
                .is_some_and(|left| now.saturating_duration_since(left) < NEXT);
            self.open = soon && self.said.is_none();
            self.due = (!self.open).then(|| now + REST);
        }
        was_open || self.open
    }

    /// Something else happened, such as a click. Returns whether to draw again.
    pub fn close(&mut self, hovered: Option<WidgetId>) -> bool {
        (self.over, self.due, self.left) = (None, None, None);
        self.quiet = hovered;
        std::mem::take(&mut self.open)
    }

    /// Removes a result. Returns whether there was one.
    pub fn forget_result(&mut self) -> bool {
        self.said.take().is_some()
    }

    pub fn say(&mut self, id: WidgetId, text: String, now: Instant) {
        self.open = false;
        let until = now + RESULT;
        self.said = Some(Said { id, text, until });
    }

    /// Shows or removes whatever is due. Returns whether to draw again.
    pub fn update(&mut self, now: Instant) -> bool {
        let ended = self.said.as_ref().is_some_and(|said| said.until <= now);
        if ended {
            self.said = None;
        }
        let opens = self.said.is_none() && self.due.is_some_and(|due| due <= now);
        if opens {
            (self.open, self.due) = (true, None);
        }
        ended || opens
    }

    /// How long until [`update`](Self::update) has something to do.
    pub fn due(&self, now: Instant) -> Option<Duration> {
        // Help waits until a result has gone.
        let next = self.said.as_ref().map(|said| said.until).or(self.due)?;
        Some(next.saturating_duration_since(now))
    }

    /// The widget with help to show now.
    pub fn open_for(&self) -> Option<WidgetId> {
        self.over.filter(|_| self.open && self.said.is_none())
    }

    /// The widget that a result is about.
    pub fn said_of(&self) -> Option<WidgetId> {
        self.said.as_ref().map(|said| said.id)
    }

    /// Measures what there is to say. `help` is that of [`open_for`](Self::open_for), and
    /// `place` finds the area for a box of some size.
    pub fn layout(
        &mut self,
        help: Option<Help>,
        text: &mut TextSystem,
        place: impl FnOnce(Size) -> Rect,
    ) {
        let said = self
            .said
            .as_ref()
            .map(|said| Words::Result(said.text.clone()));
        let Some(words) = said.or(help.map(Words::Help)) else {
            self.laid = None;
            return;
        };
        let mut laid = match self.laid.take() {
            Some(laid) if laid.words == words => laid,
            _ => Laid::new(words, text),
        };
        laid.area = place(laid.size);
        self.laid = Some(laid);
    }

    /// Whether a box shows or soon will, so that its opacity is worth keeping.
    pub fn is_active(&self) -> bool {
        self.laid.is_some() || self.due.is_some()
    }

    /// How visible the box should be, and how long it takes to get there.
    pub fn opacity(&self) -> (f32, Duration) {
        match &self.laid {
            None => (0.0, motion::AT_ONCE),
            Some(laid) if matches!(laid.words, Words::Result(_)) => (1.0, motion::AT_ONCE),
            Some(_) => (1.0, motion::hover(true)),
        }
    }

    pub fn paint(&self, theme: Theme, opacity: f32, scene: &mut Scene) {
        let Some(laid) = &self.laid else { return };
        let area = laid.area;
        scene.push_opacity(opacity);
        menu::raised(scene, theme, area);
        scene.push_clip(area);
        for (layout, [x, y], faint) in &laid.lines {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [area.x + x, area.y + y],
                color: if *faint {
                    theme.faint_text()
                } else {
                    theme.text()
                },
            });
        }
        scene.pop_clip();
        scene.pop_opacity();
    }

    /// Where the box is, if there is one.
    pub fn area(&self) -> Option<Rect> {
        self.laid.as_ref().map(|laid| laid.area)
    }

    /// Everything that the box says, with spaces between.
    pub fn text(&self) -> Option<String> {
        Some(match &self.laid.as_ref()?.words {
            Words::Result(text) => text.clone(),
            Words::Help(help) => {
                let parts = [help.name.as_str(), &help.shortcut, &help.about, &help.also];
                let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
                parts.join(" ")
            }
        })
    }
}

impl Laid {
    fn new(words: Words, text: &mut TextSystem) -> Self {
        let [across, down] = PADDING;
        let widest = WIDEST - 2.0 * across;
        let (mut lines, mut w, mut y) = (Vec::new(), 0.0_f32, down);
        match &words {
            Words::Result(result) => {
                let result = text.layout(result, look::TEXT, Some(widest));
                (w, y) = (result.width(), y + result.height());
                lines.push((result, [across, down], false));
            }
            Words::Help(help) => {
                let keys = (!help.shortcut.is_empty())
                    .then(|| text.layout(&help.shortcut, look::TEXT, None));
                let beside = keys
                    .as_ref()
                    .map_or(0.0, |keys| SHORTCUT_GAP + keys.width());
                let name = text.layout(&help.name, look::STRONG_TEXT, Some(widest - beside));
                let end = across + name.width();
                (w, y) = (w.max(name.width() + beside), y + name.height());
                lines.push((name, [across, down], false));
                if let Some(keys) = keys {
                    lines.push((keys, [end + SHORTCUT_GAP, down], true));
                }
                if !help.about.is_empty() {
                    let about = text.layout(&help.about, look::SMALL_TEXT, Some(widest));
                    y += LINE_GAP;
                    w = w.max(about.width());
                    let height = about.height();
                    lines.push((about, [across, y], false));
                    y += height;
                }
                if !help.also.is_empty() {
                    let also = text.layout(&help.also, look::SMALL_TEXT, Some(widest));
                    y += LINE_GAP;
                    w = w.max(also.width());
                    let height = also.height();
                    lines.push((also, [across, y], true));
                    y += height;
                }
            }
        }
        // Rounded up, so that the last letter is never cut off.
        let size = Size::new((w + 2.0 * across).ceil().min(WIDEST), (y + down).ceil());
        Self {
            words,
            lines,
            size,
            // Placed by the caller.
            area: Rect::new(0.0, 0.0, 0.0, 0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        button::Button,
        testing::{Fixture, NONE, Panel, actions},
        tree::{Action, Event, Key, Motion},
    };

    const A: Option<WidgetId> = Some(WidgetId(1));
    const B: Option<WidgetId> = Some(WidgetId(2));
    const LONG: &str = "Tidies timing. Moves each note to its nearest grid line: the chosen \
        notes, or all of them if none are chosen.";

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn it_opens_after_half_a_second_and_needs_no_more_time() {
        let (mut help, start) = (HelpBox::default(), Instant::now());
        assert_eq!(help.due(start), None);
        assert!(!help.follow(A, true, start));
        // Moving within the button does not start again.
        assert!(!help.follow(A, true, start + ms(300)));
        assert_eq!(help.due(start + ms(400)), Some(ms(100)));
        assert!(!help.update(start + ms(499)));
        assert_eq!(help.open_for(), None);
        assert!(help.update(start + ms(500)));
        assert_eq!(help.open_for(), A);
        assert_eq!(help.due(start + ms(500)), None);
        assert!(!help.update(start + ms(9_000)));
        assert!(help.follow(None, false, start + ms(9_000)));
        assert_eq!(help.open_for(), None);
    }

    #[test]
    fn the_next_button_gets_its_box_at_once() {
        for (gap, at_once) in [(0, true), (299, true), (300, false)] {
            let (mut help, start) = (HelpBox::default(), Instant::now());
            help.follow(A, true, start);
            help.update(start + REST);
            let left = start + ms(1_000);
            help.follow(None, false, left);
            help.follow(B, true, left + ms(gap));
            assert_eq!(help.open_for(), B.filter(|_| at_once), "{gap}");
        }
        // Not if none had opened yet.
        let (mut help, start) = (HelpBox::default(), Instant::now());
        help.follow(A, true, start);
        help.follow(B, true, start + ms(400));
        assert_eq!(help.open_for(), None);
        assert_eq!(help.due(start + ms(400)), Some(REST));
    }

    #[test]
    fn after_a_click_it_stays_away_until_the_pointer_has_left() {
        for wait in [ms(0), REST] {
            let (mut help, start) = (HelpBox::default(), Instant::now());
            help.follow(A, true, start);
            help.update(start + wait);
            assert_eq!(help.close(A), wait == REST);
            help.follow(A, true, start + ms(600));
            assert_eq!(help.due(start + ms(600)), None);
            help.follow(None, false, start + ms(700));
            help.follow(A, true, start + ms(750));
            assert_eq!(help.due(start + ms(750)), Some(REST));
        }
    }

    #[test]
    fn a_result_stays_for_three_seconds_and_help_waits_for_it() {
        let (mut help, start) = (HelpBox::default(), Instant::now());
        help.say(WidgetId(1), "Done.".into(), start);
        help.follow(B, true, start + ms(100));
        assert_eq!(help.due(start + ms(1_000)), Some(ms(2_000)));
        assert!(!help.update(start + ms(2_999)));
        assert_eq!((help.said_of(), help.open_for()), (A, None));
        assert!(help.update(start + RESULT));
        assert_eq!((help.said_of(), help.open_for()), (None, B));
        assert_eq!(help.due(start + RESULT), None);
    }

    /// A button with a long explanation in this window, with its help showing.
    fn helped(size: Size) -> (Fixture, WidgetId) {
        let mut f = Fixture::new();
        f.size = size;
        let id = f.add(Button::new("Tidy").shortcut("⌘U").about(LONG));
        f.move_to(f.at(id, 0.5, 0.5));
        assert_eq!(f.tree.help_area(), None);
        f.rest();
        assert!(f.tree.help_area().is_some());
        (f, id)
    }

    #[test]
    fn a_click_key_or_scroll_removes_it() {
        let events = |point| {
            let modifiers = NONE;
            [
                Event::PointerDown {
                    point,
                    clicks: 1,
                    modifiers,
                },
                Event::KeyDown {
                    key: Key::Left,
                    modifiers,
                    repeat: false,
                },
                Event::Scroll {
                    point,
                    delta: [0.0, 1.0],
                },
                Event::PointerLeave,
            ]
        };
        for i in 0..4 {
            let (mut f, id) = helped(Size::new(300.0, 600.0));
            let event = events(f.at(id, 0.5, 0.5))[i].clone();
            assert!(f.send(event).redraw);
            assert_eq!(f.help(), None);
            f.rest();
            assert_eq!(f.help(), None);
        }
    }

    #[test]
    fn a_drag_shows_none() {
        let mut f = Fixture::new();
        let ids = [(); 2].map(|()| f.add(Button::new("Tidy").about(LONG)));
        f.down(f.at(ids[0], 0.5, 0.5), 1, NONE);
        for id in ids {
            f.move_to(f.at(id, 0.5, 0.5));
            f.rest();
            assert_eq!(f.help(), None);
        }
        f.up(f.at(ids[1], 0.5, 0.5));
        f.rest();
        assert!(f.help().is_some(), "it rests on the other one now");
    }

    #[test]
    fn the_usual_name_has_a_line_of_its_own_below_the_rest() {
        let mut text = TextSystem::default();
        let help = |also: &'static str| {
            Words::Help(Help {
                name: "Repeats".into(),
                about: "How many times.".into(),
                also: also.into(),
                ..Help::default()
            })
        };
        let without = Laid::new(help(""), &mut text);
        let with = Laid::new(help("Also called feedback."), &mut text);
        assert_eq!(without.lines.len(), 2);
        assert_eq!(with.lines.len(), 3);
        let (_, [_, y], faint) = &with.lines[2];
        assert!(*faint);
        assert!(*y > without.lines[1].1[1]);
        assert!(with.size.h > without.size.h);
        assert!(with.size.w <= WIDEST);
    }

    #[test]
    fn a_faint_button_has_help_too() {
        let mut f = Fixture::new();
        let id = f.add(Button::new("Tidy").about("Tidies.").disabled());
        f.move_to(f.at(id, 0.5, 0.5));
        f.rest();
        assert_eq!(f.help().as_deref(), Some("Tidy Tidies."));
    }

    #[test]
    fn it_stays_in_the_window_beside_its_button_and_takes_no_clicks() {
        for size in [Size::new(300.0, 600.0), Size::new(120.0, 200.0)] {
            let (mut f, id) = helped(size);
            let area = f.tree.help_area().unwrap();
            assert!(area.x >= 0.0 && area.x + area.w <= size.w);
            assert!(area.y >= 0.0 && area.y + area.h <= size.h);
            assert!(area.w <= WIDEST);
            assert!(area.intersect(f.tree.rect(id)).is_empty());
            // Another button is behind it.
            let behind = f.add(Button::new("Behind"));
            f.rest();
            let point = f.at(behind, 0.1, 0.9);
            let area = f.tree.help_area().unwrap();
            assert!(!area.intersect(f.tree.rect(behind)).is_empty());
            f.down(point, 1, NONE);
            assert_eq!(actions(f.up(point)), [Action::Pressed]);
        }
        // Above a button at the bottom.
        let mut f = Fixture::new();
        f.add(Panel {
            height: Some(500.0),
            ..Panel::default()
        });
        let id = f.add(Button::new("Tidy").about(LONG));
        f.move_to(f.at(id, 0.5, 0.5));
        f.rest();
        let area = f.tree.help_area().unwrap();
        assert!(area.y + area.h <= f.tree.rect(id).y);
    }

    #[test]
    fn it_reads_the_help_again_while_it_shows() {
        let (mut f, id) = helped(Size::new(300.0, 600.0));
        *f.tree.get_mut::<Button>(id).unwrap() = Button::new("Mess").about("Undoes that.");
        f.layout();
        assert_eq!(f.help().as_deref(), Some("Mess Undoes that."));
    }

    #[test]
    fn help_fades_in_and_a_result_does_not() {
        let mut f = Fixture::new();
        f.tree.set_motion(Motion::Full);
        let id = f.add(Button::new("Tidy").about(LONG));
        let start = Instant::now();
        let frame = |f: &mut Fixture, at| {
            f.tree.set_time(start + at);
            f.layout();
            f.painted();
            f.tree.is_moving(start + at)
        };
        frame(&mut f, ms(0));
        f.move_to(f.at(id, 0.5, 0.5));
        frame(&mut f, ms(0));
        frame(&mut f, ms(400));
        f.rest();
        assert!(frame(&mut f, ms(500)));
        assert!(!frame(&mut f, ms(620)));
        f.key(Key::Left, NONE);
        frame(&mut f, ms(700));
        f.tree.say(id, "Done.", Instant::now());
        frame(&mut f, ms(1_000));
        assert!(!frame(&mut f, ms(1_001)));
        assert_eq!(f.help().as_deref(), Some("Done."));
    }

    #[test]
    fn a_result_ends_with_a_key_a_click_or_its_button_but_not_a_move() {
        let mut f = Fixture::new();
        let parent = f.add(Panel::default());
        let id = f.add_to(parent, Button::new("Tidy"));
        let say = |f: &mut Fixture| {
            f.tree.say(id, "Done.", Instant::now());
            f.layout();
            assert_eq!(f.help().as_deref(), Some("Done."));
        };
        say(&mut f);
        f.move_to([250.0, 500.0]);
        f.send(Event::PointerLeave);
        assert_eq!(f.help().as_deref(), Some("Done."));
        f.key(Key::Left, NONE);
        assert_eq!(f.help(), None);
        say(&mut f);
        f.down([250.0, 500.0], 1, NONE);
        assert_eq!(f.help(), None);
        say(&mut f);
        f.panel(parent).hidden.push(id);
        f.layout();
        assert_eq!(f.help(), None);
        assert_eq!(f.tree.help_due(Instant::now()), None);
    }
}
