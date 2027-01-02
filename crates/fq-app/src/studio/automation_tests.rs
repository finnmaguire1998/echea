//! Draws lines that move controls, and takes controls over by hand, as a person would.

use fq_model::{
    LoopRange,
    automation::{Owner, PAN, Point, Target, VOLUME},
};
use fq_ui::{dial::Dial, fader::Fader, tree::Modifiers, turn::Moves};

use super::{tests::Test, *};
use crate::{
    automation::{
        Do,
        area::{Edit, View},
        edits::{Cycle, Shape},
        lanes::LANE,
    },
    track_list::LEFT,
};

const SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: false,
    control: false,
};
const OPTION: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: true,
    control: false,
};
const BEAT: i64 = TICKS_PER_QUARTER;

impl Test {
    /// A song with a note, a tall window, and the lines below the tracks.
    fn with_lines() -> Self {
        let mut t = Self::new();
        t.size = Size::new(1280.0, 1000.0);
        t.click(60, 0);
        t.show_sound_tab();
        let show = t.studio.tracks.list.lines.parts()[0];
        t.click_on(show);
        t
    }

    fn automate(&mut self, what: Do) {
        self.studio
            .run(ActionId::Automation(what), false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn lines(&self) -> WidgetId {
        self.studio.tracks.list.lines.lanes
    }

    /// What the lines that show belong to.
    fn shown_lines(&mut self) -> Vec<Target> {
        let lanes = self.studio.tracks.list.lines.lanes(&mut self.studio.tree);
        lanes.lanes().iter().map(|lane| lane.target).collect()
    }

    fn track_target(&self, control: ControlId) -> Target {
        Target::new(Owner::Track(self.studio.tracks.chosen), control)
    }

    /// The control of the instrument that this dial or list turns.
    fn target_of(&self, id: WidgetId) -> Target {
        self.studio.automation_target(id).expect("it has one")
    }

    fn points(&self, target: Target) -> Vec<Point> {
        let line = self.studio.song().line(target);
        line.map_or(Vec::new(), |line| line.points().to_vec())
    }

    fn places(&self, target: Target) -> Vec<(i64, f32)> {
        let points = self.points(target).into_iter();
        points.map(|point| (point.tick, point.value)).collect()
    }

    /// Gives a control a line without the mouse.
    fn give_line(&mut self, target: Target, points: &[(i64, f32)]) {
        let end = points.last().map_or(1, |(tick, _)| tick + 1);
        let points = points.iter().map(|(tick, value)| Point::new(*tick, *value));
        let command = Command::SetPoints(target, 0..end, points.collect());
        self.studio.history.end_step();
        self.studio.history.apply(command).unwrap();
        self.studio.history.end_step();
        self.studio.show_song();
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Where a place in the first line is on the screen. `up` is from 0 to 1.
    fn line_point(&self, tick: i64, up: f32) -> [f32; 2] {
        let lanes = self.studio.tree.rect(self.lines());
        let x = self.studio.tracks.list.timeline().place(tick);
        let inset = 9.0;
        let y = LANE - inset - up * (LANE - 2.0 * inset);
        [lanes.x + LEFT + x, lanes.y + y]
    }

    fn double_press(&mut self, point: [f32; 2]) {
        self.drag(point, point);
        self.send(Event::PointerDown {
            point,
            clicks: 2,
            modifiers: Modifiers::default(),
        });
        self.send(Event::PointerUp { point });
    }

    fn focus_lines(&mut self) {
        let lines = self.lines();
        self.focus(lines);
    }

    /// Plays from the cursor for so many frames.
    fn play_for(&mut self, frames: usize) {
        self.listen(frames);
        self.studio.update();
        self.studio.layout(self.size, &mut self.text);
    }

    fn dial_value(&self, id: WidgetId) -> f64 {
        self.studio.tree.get::<Dial>(id).unwrap().value()
    }

    /// The cutoff of the first track's synth, with a line from 200 Hz to 8 kHz over a bar.
    fn with_sweep() -> (Self, WidgetId, Target) {
        let mut t = Self::with_lines();
        let dial = t.dial(ControlId(fq_devices::controls::CUTOFF.0));
        let target = t.target_of(dial);
        t.give_line(target, &[(0, 200.0), (4 * BEAT, 8_000.0)]);
        (t, dial, target)
    }

    /// A list of an effect, which it adds.
    fn add_list(&mut self) -> WidgetId {
        let add = ActionId::AddEffect(fq_devices::echo::ID);
        self.studio.run(add, false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
        let controls = self.studio.automation_controls();
        let mut lists = controls.into_iter().filter(|(id, _)| {
            let list = self.studio.tree.get::<MenuButton>(*id);
            list.is_some() && self.studio.tree.rect(*id).w > 0.0
        });
        lists.next().expect("it has a list").0
    }

    fn paused(&mut self) -> Vec<String> {
        let menu = self.studio.ids.resume[0];
        let menu = self.studio.tree.get::<MenuButton>(menu).unwrap();
        let count = menu.items().len() - 1;
        menu.items()[..count]
            .iter()
            .map(|item| item.label().to_owned())
            .collect()
    }
}

#[test]
fn the_lane_follows_the_control_that_was_touched_last() {
    let mut t = Test::with_lines();
    let volume = t.track_target(VOLUME);
    assert_eq!(t.shown_lines(), [volume], "there is always one to draw on");
    let dials: Vec<_> = t.controls().into_iter().filter(|(_, dial)| *dial).collect();
    for (dial, _) in &dials[..3] {
        t.turn(*dial, 10.0);
        assert_eq!(t.shown_lines(), [t.target_of(*dial)]);
    }
    // A pinned line stays.
    let pinned = t.shown_lines()[0];
    t.automate(Do::Pin);
    t.turn(dials[0].0, 10.0);
    assert_eq!(t.shown_lines(), [t.target_of(dials[0].0), pinned]);
    t.turn(dials[2].0, 10.0);
    assert_eq!(t.shown_lines(), [pinned], "it is not there twice");
    t.automate(Do::Pin);
    t.turn(dials[1].0, 10.0);
    assert_eq!(t.shown_lines(), [t.target_of(dials[1].0)]);
}

#[test]
fn points_are_added_moved_bent_and_taken_out_with_the_mouse() {
    let mut t = Test::with_lines();
    let volume = t.track_target(VOLUME);
    t.double_press(t.line_point(0, 0.5));
    t.double_press(t.line_point(4 * BEAT, 1.0));
    let places = t.places(volume);
    assert_eq!(places.len(), 2, "{places:?}");
    assert_eq!((places[0].0, places[1]), (0, (4 * BEAT, 6.0)));
    assert!((places[0].1 - -27.0).abs() < 1.0, "{places:?}");

    t.drag(t.line_point(4 * BEAT, 1.0), t.line_point(8 * BEAT, 0.0));
    assert_eq!(t.places(volume)[1], (8 * BEAT, -60.0));
    assert_eq!(t.places(volume)[0], places[0]);
    t.undo();
    assert_eq!(t.places(volume), places, "a drag is one step");

    // Option bends the part of the line under the pointer.
    let at = t.line_point(BEAT, 0.3);
    t.send(Event::PointerDown {
        point: at,
        clicks: 1,
        modifiers: OPTION,
    });
    let to = [at[0], at[1] + 30.0];
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    let bend = t.points(volume)[0].bend;
    assert!((0.3..=0.7).contains(&bend), "{bend}");

    t.double_press(t.line_point(4 * BEAT, 1.0));
    assert_eq!(t.places(volume), places[..1]);
}

#[test]
fn escape_ends_a_drag_without_a_change() {
    let mut t = Test::with_lines();
    let volume = t.track_target(VOLUME);
    t.double_press(t.line_point(BEAT, 0.5));
    let before = t.places(volume);
    t.down(t.line_point(BEAT, 0.5));
    let to = t.line_point(5 * BEAT, 1.0);
    t.send(Event::PointerMove { point: to });
    t.key(Key::Escape);
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.places(volume), before);
}

#[test]
fn every_point_is_reached_and_changed_by_keyboard() {
    let mut t = Test::with_lines();
    let volume = t.track_target(VOLUME);
    t.focus_lines();
    // At the cursor, which is at the start.
    t.key(Key::Enter);
    t.studio.move_cursor(4 * BEAT);
    t.key(Key::Enter);
    t.studio.move_cursor(8 * BEAT);
    t.key(Key::Enter);
    let ticks = |t: &Test| -> Vec<i64> { t.places(volume).iter().map(|(at, _)| *at).collect() };
    assert_eq!(ticks(&t), [0, 4 * BEAT, 8 * BEAT]);
    // Each in turn goes up by its own number of steps.
    t.key(Key::Home);
    for times in 1..=3 {
        (0..times).for_each(|_| t.key(Key::Down));
        t.key(Key::Right);
    }
    let values: Vec<f32> = t.places(volume).iter().map(|(_, value)| *value).collect();
    assert!(
        values[0] > values[1] && values[1] > values[2] && values[0] < 0.0,
        "{values:?}"
    );
    // The last one goes later, and the line to it bends.
    t.key_with(Key::Right, OPTION);
    let moved = ticks(&t)[2];
    assert!(moved > 8 * BEAT);
    t.key(Key::Left);
    t.key_with(Key::Up, OPTION);
    assert_ne!(t.points(volume)[1].bend, 0.0);
    // All of them, and then only the one in the middle.
    t.shortcut('a');
    t.key_with(Key::Up, SHIFT);
    t.key(Key::Home);
    t.key(Key::Right);
    t.key(Key::Delete);
    assert_eq!(ticks(&t), [0, moved]);
    t.undo();
    assert_eq!(ticks(&t), [0, 4 * BEAT, moved]);
}

#[test]
fn a_hand_pauses_only_its_own_line_and_one_click_resumes_it() {
    let (mut t, dial, cutoff) = Test::with_sweep();
    let pan = t.track_target(PAN);
    t.give_line(pan, &[(0, -1.0), (4 * BEAT, 1.0)]);
    let song = t.studio.song().clone();
    t.key(Key::Space);
    t.play_for(24_000);
    assert!(t.studio.is_playing());
    let moving = t.dial_value(dial);
    assert!(moving > 300.0, "the dial follows its line, not {moving}");

    t.turn(dial, 20.0);
    let by_hand = t.dial_value(dial);
    assert!(by_hand > moving);
    t.play_for(24_000);
    assert_eq!(
        t.dial_value(dial),
        by_hand,
        "it stays where the hand left it"
    );
    assert_eq!(*t.studio.song(), song, "nothing in the song changed");
    assert_eq!(t.studio.automation.moves(cutoff), Moves::Paused);
    assert_eq!(t.studio.automation.moves(pan), Moves::Line);
    let name = t.paused();
    assert_eq!(name.len(), 1);
    assert!(name[0].starts_with("Cutoff on "), "{name:?}");
    assert_eq!(t.status(), format!("Paused by hand: {}.", name[0]));

    let resume = t.studio.ids.resume[1];
    t.click_on(resume);
    assert_eq!(t.studio.automation.moves(cutoff), Moves::Line);
    t.play_for(4_800);
    assert!(t.dial_value(dial) != by_hand);
    assert!(!t.status().contains("Paused"));
}

#[test]
fn what_was_set_by_hand_is_heard() {
    let volume_of = |by_hand: bool| {
        let mut t = Test::with_lines();
        let volume = t.track_target(VOLUME);
        t.give_line(volume, &[(0, 0.0)]);
        if by_hand {
            assert!(t.studio.grab(volume, -60.0));
        }
        t.key(Key::Space);
        t.listen(9_600)
    };
    assert!(volume_of(false) > 0.01);
    assert!(volume_of(true) < 0.001);
}

#[test]
fn paused_controls_are_listed_and_resume_one_by_one() {
    let (mut t, dial, _) = Test::with_sweep();
    let volume = t.track_target(VOLUME);
    t.give_line(volume, &[(0, -6.0)]);
    t.turn(dial, 20.0);
    let slider = t.studio.tracks.list.controls(0)[2];
    let [x, y] = t.middle(slider);
    t.drag([x, y], [x - 20.0, y]);
    let names = t.paused();
    assert_eq!(names.len(), 2);
    assert!(t.status().ends_with("and 1 more."), "{}", t.status());
    assert_eq!(
        t.studio.song().tracks().next().unwrap().1.info().volume_db,
        0.0
    );

    let menu = t.studio.ids.resume[0];
    t.click_on(menu);
    t.key(Key::Home);
    t.key(Key::Enter);
    assert_eq!(t.paused(), names[1..]);
}

#[test]
fn another_song_starts_with_every_line_active() {
    let (mut t, dial, cutoff) = Test::with_sweep();
    t.turn(dial, 20.0);
    assert_eq!(t.studio.automation.moves(cutoff), Moves::Paused);
    let song = t.studio.song().clone();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.refresh();
    assert_eq!(t.studio.automation.moves(cutoff), Moves::Line);
    assert_eq!(t.paused(), [""; 0]);
}

#[test]
fn a_line_still_waits_after_stop_and_after_the_loop() {
    let (mut t, dial, cutoff) = Test::with_sweep();
    let all = LoopRange {
        start: 0,
        length: BEAT,
        on: true,
    };
    t.studio.apply(Command::SetLoop(all));
    t.key(Key::Space);
    t.play_for(4_800);
    t.turn(dial, 20.0);
    let by_hand = t.dial_value(dial);
    (0..5).for_each(|_| t.play_for(24_000));
    assert!(t.studio.is_playing());
    assert_eq!(t.dial_value(dial), by_hand);
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    assert_eq!(t.studio.automation.moves(cutoff), Moves::Paused);
    assert_eq!(t.dial_value(dial), by_hand);
}

#[test]
fn a_control_can_resume_when_it_is_let_go() {
    let (mut t, dial, cutoff) = Test::with_sweep();
    t.automate(Do::LetGo);
    let now = Instant::now();
    t.studio.pretend_time = Some(now);
    let [x, y] = t.middle(dial);
    t.down([x, y]);
    t.send(Event::PointerMove {
        point: [x, y - 20.0],
    });
    t.studio.pretend_time = Some(now + Duration::from_secs(9));
    t.studio.update();
    assert_eq!(
        t.studio.automation.moves(cutoff),
        Moves::Paused,
        "it is held"
    );
    t.send(Event::PointerUp {
        point: [x, y - 20.0],
    });
    t.studio.update();
    assert_eq!(t.studio.automation.moves(cutoff), Moves::Line);
}

#[test]
fn a_control_without_a_line_still_changes_the_song() {
    let mut t = Test::with_lines();
    let dial = t.dial(ControlId(fq_devices::controls::CUTOFF.0));
    let before = t.studio.song().clone();
    t.turn(dial, 20.0);
    assert_ne!(*t.studio.song(), before);
    assert!(t.paused().is_empty());
}

#[test]
fn a_line_is_filled_stretched_and_held() {
    let mut t = Test::with_lines();
    let volume = t.track_target(VOLUME);
    t.automate(Do::Cycle(Cycle::Beat));
    for shape in Shape::ALL {
        t.automate(Do::Shape(shape));
        let points = t.places(volume);
        assert!(points.len() >= 2, "{shape:?}: {points:?}");
        assert!(points.iter().all(|(_, db)| *db <= 0.01), "{points:?}");
        t.undo();
        assert_eq!(t.places(volume), [], "{shape:?} is one step");
    }
    t.give_line(volume, &[(0, -12.0), (BEAT, 0.0)]);
    t.automate(Do::Edit(Edit::Longer));
    assert_eq!(t.places(volume).len(), 2);
    let last = t.places(volume)[1].0;
    assert!((last - 2 * BEAT).abs() <= 2, "{last}");
    t.automate(Do::Edit(Edit::Hold));
    assert!(t.points(volume).iter().all(|point| point.hold));
    t.automate(Do::Edit(Edit::Clear));
    assert_eq!(t.places(volume), []);
}

#[test]
fn a_line_is_copied_to_another_control() {
    let (mut t, dial, cutoff) = Test::with_sweep();
    t.turn(dial, 20.0);
    t.studio.resume(None);
    t.focus_lines();
    t.shortcut('c');
    let pan = t.track_target(PAN);
    t.studio.touch(pan);
    t.studio.refresh();
    assert_eq!(t.shown_lines(), [pan]);
    t.shortcut('v');
    let pasted = t.places(pan);
    assert_eq!(pasted.len(), 2);
    assert_eq!((pasted[0].0, pasted[1].0), (0, 4 * BEAT));
    assert!(-1.0 < pasted[0].1 && pasted[0].1 < pasted[1].1 && pasted[1].1 < 1.0);
    assert_eq!(t.places(cutoff), [(0, 200.0), (4 * BEAT, 8_000.0)]);
}

#[test]
fn only_the_lines_that_change_something_can_show() {
    let (mut t, _, cutoff) = Test::with_sweep();
    let volume = t.track_target(VOLUME);
    t.give_line(volume, &[(0, -6.0), (BEAT, -6.0)]);
    t.automate(Do::View(View::All));
    assert_eq!(t.shown_lines().len(), 2);
    t.automate(Do::View(View::Moving));
    assert_eq!(t.shown_lines(), [cutoff]);
}

#[test]
fn the_menu_of_every_control_shows_its_automation() {
    let mut t = Test::new();
    t.size = Size::new(1280.0, 1000.0);
    t.show_sound_tab();
    let dial = t.controls()[0].0;
    let list = t.add_list();
    for id in [dial, list] {
        let target = t.target_of(id);
        t.reach(id);
        t.right_click(t.middle(id));
        let menu = t.studio.tree.get::<MenuButton>(t.studio.ids.context);
        let names = menu.unwrap().items().iter().map(MenuItem::label);
        let place = names.into_iter().position(|name| name == "Show automation");
        let place = place.expect("it is in the menu");
        t.key(Key::Home);
        (0..place).for_each(|_| t.key(Key::Down));
        t.key(Key::Enter);
        assert_eq!(t.shown_lines(), [target]);
        assert_eq!(t.focused(), Some(t.lines()), "the keys act on it");
    }
}

#[test]
fn faders_and_lists_show_what_their_lines_give() {
    let mut t = Test::with_lines();
    let list = t.add_list();
    let target = t.target_of(list);
    let chosen = |t: &Test| t.studio.tree.get::<MenuButton>(list).unwrap().chosen();
    let other = if chosen(&t) == Some(1) { 0.0 } else { 1.0 };
    t.give_line(target, &[(0, other)]);
    assert_eq!(chosen(&t), Some(other as usize));
    let volume = t.track_target(VOLUME);
    t.give_line(volume, &[(0, -12.0)]);
    let controls = t.studio.automation_controls();
    let mut faders = controls.iter().filter(|(_, target)| *target == volume);
    let fader = faders.find_map(|(id, _)| t.studio.tree.get::<Fader>(*id));
    assert_eq!(fader.unwrap().value(), -12.0);
    // And what the song stores once the line has gone.
    t.studio.touch(volume);
    t.studio.refresh();
    t.automate(Do::Edit(Edit::Clear));
    let mut faders = controls.iter().filter(|(_, target)| *target == volume);
    let fader = faders.find_map(|(id, _)| t.studio.tree.get::<Fader>(*id));
    assert_eq!(fader.unwrap().value(), 0.0);
}

/// Every control of every effect, so that one that is added later is found here too.
#[test]
fn every_control_of_every_effect_has_a_lane() {
    let mut t = Test::with_lines();
    let track = t.studio.tracks.chosen;
    for (_, kind) in crate::effect_row::EFFECTS {
        let id = t.studio.song().new_device_id();
        let effect = fq_model::Effect::new(kind);
        let add = Command::AddEffect(fq_model::Chain::Track(track), id, 0, Box::new(effect));
        t.studio.history.apply(add).unwrap();
        t.studio.history.end_step();
        let about = fq_devices::create(kind).unwrap().descriptor();
        for parameter in &about.parameters {
            let target = Target::device(id, ControlId(parameter.id.0));
            let found = t.studio.about(target).expect("it is known");
            assert_eq!(found.name, parameter.name);
            assert!(!(found.read)(found.rest).is_empty(), "{}", found.name);
        }
        t.studio.history.undo();
    }
}

#[test]
fn after_stop_controls_go_to_where_play_starts_once_the_sound_rang_out() {
    let (mut t, dial, _) = Test::with_sweep();
    let now = Instant::now();
    t.studio.pretend_time = Some(now);
    t.key(Key::Space);
    t.play_for(24_000);
    t.key(Key::Space);
    t.studio.update();
    let stopped = t.dial_value(dial);
    assert!(stopped > 300.0, "{stopped}");
    assert!(
        t.studio.controls_move_in().is_some(),
        "the window wakes for it"
    );
    t.studio.pretend_time = Some(now + Duration::from_secs(3));
    t.studio.update();
    assert!((t.dial_value(dial) - 200.0).abs() < 0.1);
    assert_eq!(t.studio.controls_move_in(), None);
}
