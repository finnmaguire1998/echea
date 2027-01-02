//! Sends window events through [`Input`], on to a real text field.

use fq_gfx::TextSystem;
use fq_ui::{
    column::Column,
    text_field::TextField,
    tree::{Clipboard, Services, Size, Tree, WidgetId},
};
use winit::{
    dpi::PhysicalPosition,
    event::{DeviceId, TouchPhase},
    keyboard::SmolStr,
};

use fq_ui::wheel::ScrollKind;

use super::*;

const NONE: ModifiersState = ModifiersState::empty();
const COMMAND: ModifiersState = if cfg!(target_os = "macos") {
    ModifiersState::SUPER
} else {
    ModifiersState::CONTROL
};

fn hold(input: &mut Input, held: ModifiersState) {
    let event = WindowEvent::ModifiersChanged(held.into());
    let events = input.translate(&event, 1.0, Instant::now());
    assert_eq!(events, [Event::ModifiersChanged(modifiers(held))]);
}

fn move_to(input: &mut Input, x: f64, y: f64, scale: f64) -> Vec<Event> {
    let event = WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    };
    input.translate(&event, scale, Instant::now())
}

/// Presses the button, and returns how many clicks that makes.
fn click(input: &mut Input, now: Instant) -> u32 {
    let event = WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Pressed,
        button: MouseButton::Left,
    };
    match input.translate(&event, 1.0, now)[..] {
        [Event::PointerDown { clicks, .. }] => clicks,
        ref other => panic!("not a click: {other:?}"),
    }
}

/// What a key that types this character sends.
fn press(input: &Input, character: &str, place: KeyCode) -> Vec<Event> {
    Press {
        logical: &keyboard::Key::Character(SmolStr::new(character)),
        physical: PhysicalKey::Code(place),
        text: Some(character),
        repeat: false,
    }
    .events(input.held)
}

fn key_down(letter: char, held: ModifiersState) -> Event {
    Event::KeyDown {
        key: Key::Character(letter),
        modifiers: modifiers(held),
        repeat: false,
    }
}

#[test]
fn quick_clicks_in_one_place_are_counted() {
    let (mut input, start) = (Input::default(), Instant::now());
    let after = |ms| start + Duration::from_millis(ms);
    assert_eq!(click(&mut input, after(0)), 1);
    assert_eq!(click(&mut input, after(200)), 2);
    assert_eq!(click(&mut input, after(400)), 3);
}

#[test]
fn a_slow_or_distant_second_click_starts_again() {
    let (mut input, start) = (Input::default(), Instant::now());
    let after = |ms| start + Duration::from_millis(ms);
    assert_eq!(click(&mut input, after(0)), 1);
    assert_eq!(click(&mut input, after(500)), 1, "too slow");
    move_to(&mut input, 10.0, 0.0, 1.0);
    assert_eq!(click(&mut input, after(600)), 1, "too far away");
}

#[test]
fn held_modifiers_come_with_clicks_and_keys() {
    let mut input = Input::default();
    hold(&mut input, ModifiersState::SHIFT);
    let event = WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Pressed,
        button: MouseButton::Left,
    };
    let events = input.translate(&event, 1.0, Instant::now());
    assert!(matches!(events[..], [Event::PointerDown { modifiers, .. }]
            if modifiers.shift && !modifiers.command));
    hold(&mut input, COMMAND | ModifiersState::SHIFT);
    let events = press(&input, "z", KeyCode::KeyZ);
    assert!(matches!(events[..], [Event::KeyDown { modifiers, .. }]
            if modifiers.shift && modifiers.command));
    hold(&mut input, NONE);
    assert_eq!(press(&input, "z", KeyCode::KeyZ)[0], key_down('z', NONE));
}

#[test]
fn the_other_button_is_a_secondary_press() {
    let mut input = Input::default();
    move_to(&mut input, 20.0, 40.0, 2.0);
    hold(&mut input, ModifiersState::SHIFT);
    let mut send = |state, button| {
        let event = WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button,
        };
        input.translate(&event, 2.0, Instant::now())
    };
    let expected = Event::SecondaryDown {
        point: [10.0, 20.0],
        modifiers: modifiers(ModifiersState::SHIFT),
    };
    assert_eq!(send(ElementState::Pressed, MouseButton::Right), [expected]);
    assert_eq!(send(ElementState::Released, MouseButton::Right), []);
    assert_eq!(send(ElementState::Pressed, MouseButton::Middle), []);
}

#[test]
fn on_a_mac_a_click_with_control_is_a_right_click() {
    let mac = cfg!(target_os = "macos");
    let mut input = Input::default();
    move_to(&mut input, 10.0, 20.0, 1.0);
    let send = |input: &mut Input, state, button| {
        let event = WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button,
        };
        input.translate(&event, 1.0, Instant::now())
    };
    let left = |input: &mut Input, state| send(input, state, MouseButton::Left);
    hold(&mut input, ModifiersState::CONTROL);
    let right = send(&mut input, ElementState::Pressed, MouseButton::Right);
    let control = left(&mut input, ElementState::Pressed);
    let release = left(&mut input, ElementState::Released);
    if mac {
        let expected = Event::SecondaryDown {
            point: [10.0, 20.0],
            modifiers: Modifiers {
                control: false,
                ..modifiers(ModifiersState::CONTROL)
            },
        };
        assert_eq!(control, [expected]);
        assert!(matches!(right[..], [Event::SecondaryDown { .. }]));
        assert_eq!(release, []);
    } else {
        // There it stays a normal click.
        assert!(matches!(control[..], [Event::PointerDown { .. }]));
        assert!(matches!(release[..], [Event::PointerUp { .. }]));
    }
    // A drag that began without Control ends as usual, even if Control is then pressed.
    hold(&mut input, ModifiersState::empty());
    left(&mut input, ElementState::Pressed);
    hold(&mut input, ModifiersState::CONTROL);
    let release = left(&mut input, ElementState::Released);
    assert!(matches!(release[..], [Event::PointerUp { .. }]));
}

#[test]
fn scrolling_reveals_what_the_wheel_moves_towards() {
    let mut input = Input::default();
    move_to(&mut input, 20.0, 40.0, 2.0);
    let mut scroll = |delta| {
        let event = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta,
            phase: TouchPhase::Moved,
        };
        input.translate(&event, 2.0, Instant::now())
    };
    let expected = |delta| {
        [Event::Scroll {
            point: [10.0, 20.0],
            delta,
        }]
    };
    // The system's numbers say how far the content moves, so they are negated.
    let pixels = MouseScrollDelta::PixelDelta(PhysicalPosition::new(6.0, -8.0));
    assert_eq!(scroll(pixels), expected([-3.0, 4.0]));
    let notch = MouseScrollDelta::LineDelta(0.0, -1.0);
    assert_eq!(scroll(notch), expected([0.0, LINE]));
}

#[test]
fn a_pinch_zooms_time_around_the_pointer() {
    let mut input = Input::default();
    move_to(&mut input, 20.0, 40.0, 2.0);
    let mut pinch = |delta| {
        let event = WindowEvent::PinchGesture {
            device_id: DeviceId::dummy(),
            delta,
            phase: TouchPhase::Moved,
        };
        input.translate(&event, 2.0, Instant::now())
    };
    for (delta, by) in [(0.25, 1.25), (-0.25, 0.75), (50.0, 2.0), (-3.0, 0.5)] {
        let expected = Event::Zoom {
            point: [10.0, 20.0],
            amount: [by, 1.0],
        };
        assert_eq!(pinch(delta), [expected]);
    }
    assert_eq!(pinch(f64::NAN), []);
}

#[test]
fn scrolling_with_a_key_held_zooms_instead() {
    let mut input = Input::default();
    move_to(&mut input, 10.0, 20.0, 1.0);
    let mut scroll = |held| {
        hold(&mut input, held);
        let event = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(3.0, 40.0)),
            phase: TouchPhase::Moved,
        };
        input.translate(&event, 1.0, Instant::now())
    };
    let point = [10.0, 20.0];
    let by = 0.2_f32.exp();
    let zoom = |amount| [Event::Zoom { point, amount }];
    assert_eq!(scroll(COMMAND), zoom([by, 1.0]), "scrolling up zooms in");
    assert_eq!(scroll(COMMAND | ModifiersState::ALT), zoom([by, 1.0]));
    if cfg!(target_os = "macos") {
        assert_eq!(scroll(ModifiersState::ALT), zoom([1.0, by]));
    }
    let delta = [-3.0, -40.0];
    for held in [NONE, ModifiersState::SHIFT] {
        assert_eq!(scroll(held), [Event::Scroll { point, delta }]);
    }
}

#[test]
fn a_letter_is_a_key_and_then_text() {
    let events = press(&Input::default(), "A", KeyCode::KeyA);
    assert_eq!(events, [key_down('a', NONE), Event::Text("A".into())]);
}

#[test]
fn shortcuts_type_nothing() {
    let mut input = Input::default();
    for held in [COMMAND, ModifiersState::CONTROL] {
        hold(&mut input, held);
        let events = press(&input, "s", KeyCode::KeyS);
        assert_eq!(events, [key_down('s', held)]);
    }
}

#[test]
fn keys_such_as_enter_type_nothing() {
    let enter = Press {
        logical: &keyboard::Key::Named(NamedKey::Enter),
        physical: PhysicalKey::Code(KeyCode::Enter),
        text: Some("\r"),
        repeat: true,
    };
    let expected = Event::KeyDown {
        key: Key::Enter,
        modifiers: modifiers(NONE),
        repeat: true,
    };
    assert_eq!(enter.events(NONE), [expected]);
}

/// Both programs had their own list of these, so check the whole of it.
#[test]
fn shortcuts_go_by_place_on_other_alphabets() {
    for (typed, place, letter) in [
        ("ф", KeyCode::KeyA, 'a'),
        ("с", KeyCode::KeyC, 'c'),
        ("в", KeyCode::KeyD, 'd'),
        ("т", KeyCode::KeyN, 'n'),
        ("щ", KeyCode::KeyO, 'o'),
        ("ы", KeyCode::KeyS, 's'),
        ("м", KeyCode::KeyV, 'v'),
        ("ч", KeyCode::KeyX, 'x'),
        ("я", KeyCode::KeyZ, 'z'),
    ] {
        let mut input = Input::default();
        hold(&mut input, COMMAND);
        assert_eq!(press(&input, typed, place), [key_down(letter, COMMAND)]);
    }
}

#[derive(Default)]
struct FakeClipboard(Option<String>);

impl Clipboard for FakeClipboard {
    fn read(&mut self) -> Result<Option<String>, String> {
        Ok(self.0.clone())
    }

    fn write(&mut self, text: &str) -> Result<(), String> {
        self.0 = Some(text.into());
        Ok(())
    }
}

/// A text field that has the keyboard, and the layer in front of it.
struct Field {
    input: Input,
    tree: Tree,
    field: WidgetId,
    text: TextSystem,
    clipboard: FakeClipboard,
}

impl Field {
    fn new() -> Self {
        let mut tree = Tree::new(Column);
        let field = tree.add(tree.root(), TextField::new("Name", ""));
        let mut this = Self {
            input: Input::default(),
            tree,
            field,
            text: TextSystem::default(),
            clipboard: FakeClipboard::default(),
        };
        this.tree.layout(Size::new(300.0, 100.0), &mut this.text);
        let mut services = Services {
            text: &mut this.text,
            clipboard: &mut this.clipboard,
        };
        this.tree.focus(field, &mut services);
        this
    }

    fn send(&mut self, events: Vec<Event>) {
        for event in events {
            let mut services = Services {
                text: &mut self.text,
                clipboard: &mut self.clipboard,
            };
            self.tree.event(&event, &mut services);
        }
    }

    fn press(&mut self, character: &str, place: KeyCode, held: ModifiersState) {
        hold(&mut self.input, held);
        self.send(press(&self.input, character, place));
    }

    fn contents(&self) -> &str {
        self.tree.get::<TextField>(self.field).unwrap().text()
    }
}

#[test]
fn typing_copying_and_pasting_reach_a_text_field() {
    let mut f = Field::new();
    f.press("1", KeyCode::Digit1, NONE);
    f.press("2", KeyCode::Digit2, NONE);
    assert_eq!(f.contents(), "12");

    f.press("a", KeyCode::KeyA, COMMAND);
    f.press("c", KeyCode::KeyC, COMMAND);
    assert_eq!(f.clipboard.0.as_deref(), Some("12"));
    assert_eq!(f.contents(), "12", "copying changes nothing");

    f.clipboard.0 = Some("Bass".into());
    f.press("v", KeyCode::KeyV, COMMAND);
    assert_eq!(f.contents(), "Bass", "pasting replaces what was selected");
}

#[test]
fn text_that_the_system_commits_reaches_a_text_field() {
    let mut f = Field::new();
    let event = WindowEvent::Ime(Ime::Commit("Drums".into()));
    let events = f.input.translate(&event, 1.0, Instant::now());
    f.send(events);
    assert_eq!(f.contents(), "Drums");
}

#[test]
fn the_pointer_stays_put_when_the_window_zooms() {
    let mut input = Input::default();
    // Twice the screen's size, on a screen with two pixels to the point.
    move_to(&mut input, 120.0, 240.0, 4.0);
    // Back to the screen's size, so each point is half as large.
    input.rescale(2.0);
    let event = WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Pressed,
        button: MouseButton::Left,
    };
    match input.translate(&event, 2.0, Instant::now())[..] {
        [Event::PointerDown { point, .. }] => assert_eq!(point, [60.0, 120.0]),
        ref other => panic!("not a click: {other:?}"),
    }
}

#[test]
fn scrolling_says_whether_it_is_a_wheel_or_fingers_and_whether_shift_is_held() {
    let mut input = Input::default();
    let mut source = |held, delta| {
        hold(&mut input, held);
        let event = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta,
            phase: TouchPhase::Moved,
        };
        input.translate(&event, 1.0, Instant::now());
        input.scroll_source()
    };
    let wheel = source(NONE, MouseScrollDelta::LineDelta(0.0, 1.0));
    assert_eq!((wheel.kind, wheel.fine), (ScrollKind::Wheel, false));
    let pixels = MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, 4.0));
    let fingers = source(ModifiersState::SHIFT, pixels);
    assert_eq!((fingers.kind, fingers.fine), (ScrollKind::Fingers, true));
}

#[test]
fn only_the_command_key_counts_as_one() {
    let (command, other) = if cfg!(target_os = "macos") {
        (KeyCode::SuperLeft, KeyCode::ControlLeft)
    } else {
        (KeyCode::ControlRight, KeyCode::SuperLeft)
    };
    assert!(is_command_key(command));
    for key in [other, KeyCode::ShiftLeft, KeyCode::AltLeft, KeyCode::KeyD] {
        assert!(!is_command_key(key), "{key:?}");
    }
    assert!(command_alone(modifiers(COMMAND)));
    assert!(!command_alone(modifiers(COMMAND | ModifiersState::SHIFT)));
    assert!(!command_alone(modifiers(NONE)));
}
