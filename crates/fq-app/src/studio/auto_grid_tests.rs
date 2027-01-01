//! The grid that follows the zoom, in the window.

use fq_time::{TICKS_PER_QUARTER, grid::GridSize};
use fq_ui::{
    menu::MenuButton,
    tree::{Event, Key, Modifiers},
};

use super::tests::Test;
use crate::{actions::ActionId, auto_grid::Auto};

/// Zooms time by this much, as two fingers would.
fn zoom(t: &mut Test, by: f32) {
    let grid = t.grid();
    t.send(Event::Zoom {
        point: [grid.x + 2.0, grid.y + 50.0],
        amount: [by, 1.0],
    });
}

fn run(t: &mut Test, action: ActionId) {
    t.studio.run(action, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
}

fn size(t: &mut Test) -> GridSize {
    t.studio.roll().grid_size()
}

/// What the grid's button shows.
fn face(t: &Test) -> String {
    let menu = t.studio.tree.get::<MenuButton>(t.studio.ids.grid);
    let menu = menu.expect("this widget is a menu");
    menu.face_text().to_string()
}

/// How far apart the lines of the size in use are.
fn apart(t: &mut Test) -> f32 {
    let quarter = t.cell(60, 4).x - t.cell(60, 0).x;
    quarter * size(t).ticks() as f32 / TICKS_PER_QUARTER as f32
}

#[test]
fn it_is_off_until_chosen_and_the_button_says_what_is_in_use() {
    let mut t = Test::new();
    assert_eq!(face(&t), "1/16");
    run(&mut t, ActionId::AutoGrid(Auto::Straight));
    let name = size(&mut t).name();
    assert_eq!(face(&t), format!("Auto {name}"));
    let menu = t.studio.tree.get::<MenuButton>(t.studio.ids.grid);
    let menu = menu.expect("this widget is a menu");
    let chosen = menu.chosen().expect("one is chosen");
    assert_eq!(chosen, GridSize::ALL.len(), "Automatic is ticked");
    assert!(apart(&mut t) >= 16.0);
}

#[test]
fn choosing_from_the_menu_turns_it_on_and_off() {
    let mut t = Test::new();
    let choose = |t: &mut Test, item: usize| {
        t.click_on(t.studio.ids.grid);
        t.key(Key::Home);
        (0..item).for_each(|_| t.key(Key::Down));
        t.key(Key::Enter);
    };
    choose(&mut t, 10);
    assert!(face(&t).starts_with("Auto 1/"), "{}", face(&t));
    assert!(face(&t).ends_with('T'), "{}", face(&t));
    choose(&mut t, 2);
    zoom(&mut t, 4.0);
    assert_eq!(
        (face(&t), size(&mut t)),
        ("1/4".to_string(), GridSize::Quarter)
    );
}

#[test]
fn zooming_keeps_the_lines_between_12_and_40_points() {
    let mut t = Test::new();
    run(&mut t, ActionId::AutoGrid(Auto::Straight));
    let mut seen = Vec::new();
    for by in [1.3; 12].into_iter().chain([1.0 / 1.3; 20]) {
        zoom(&mut t, by);
        let (size, apart) = (size(&mut t), apart(&mut t));
        assert!(
            size == GridSize::ThirtySecond || apart <= 40.01,
            "{size:?} {apart}"
        );
        assert!(size == GridSize::Bar || apart >= 11.99, "{size:?} {apart}");
        seen.push(size);
    }
    seen.dedup();
    assert!(seen.len() > 2, "{seen:?}");
}

#[test]
fn the_size_waits_for_a_drag_to_end() {
    let mut t = Test::new();
    run(&mut t, ActionId::AutoGrid(Auto::Straight));
    let before = size(&mut t);
    let from = t.point(60, 0, 0.5);
    let to = [from[0] + 60.0, from[1]];
    t.send(Event::PointerDown {
        point: from,
        clicks: 2,
        modifiers: Modifiers::default(),
    });
    t.send(Event::PointerMove { point: to });
    assert!(t.studio.roll().is_dragging());
    zoom(&mut t, 8.0);
    assert_eq!(size(&mut t), before);
    t.send(Event::PointerUp { point: to });
    assert_ne!(size(&mut t), before);
}

#[test]
fn finer_and_coarser_step_from_the_size_in_use_and_turn_it_off() {
    let mut t = Test::new();
    run(&mut t, ActionId::AutoGrid(Auto::Straight));
    // Long enough that zooming out leaves room for finer lines.
    run(&mut t, ActionId::PartLength(8));
    zoom(&mut t, 0.01);
    let used = size(&mut t);
    run(&mut t, ActionId::FinerGrid);
    let finer = crate::auto_grid::finer(used).expect("there is a finer one");
    assert_eq!((size(&mut t), face(&t)), (finer, finer.name().to_string()));
    run(&mut t, ActionId::CoarserGrid);
    assert_eq!(size(&mut t), used);
    zoom(&mut t, 4.0);
    assert_eq!(size(&mut t), used);
}

#[test]
fn there_is_nothing_finer_than_the_finest() {
    let mut t = Test::new();
    run(&mut t, ActionId::Grid(GridSize::ThirtySecond));
    assert!(t.studio.refusal(ActionId::FinerGrid).is_some());
    assert!(t.studio.refusal(ActionId::CoarserGrid).is_none());
    run(&mut t, ActionId::Grid(GridSize::Bar));
    assert!(t.studio.refusal(ActionId::CoarserGrid).is_some());
}

#[test]
fn steps_are_sixteenths_however_far_the_zoom() {
    let mut t = Test::new();
    run(&mut t, ActionId::AddTrack(fq_devices::drum_kit::ID));
    assert!(t.studio.roll().shows_steps());
    run(&mut t, ActionId::AutoGrid(Auto::Straight));
    for by in [4.0, 0.05] {
        zoom(&mut t, by);
        assert_eq!(size(&mut t), GridSize::Sixteenth);
    }
    run(&mut t, ActionId::AutoGrid(Auto::Triplets));
    assert_eq!(size(&mut t), GridSize::SixteenthTriplet);
}
