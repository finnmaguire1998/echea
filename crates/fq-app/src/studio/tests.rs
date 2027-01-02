//! Uses the studio as a person would, with a pretend sound device and no window.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use fq_devices::synth::Synth;
use fq_gfx::Primitive;
use fq_model::{Command, Note};
use fq_platform::audio::{
    AudioError, AudioEvent, AudioOutput, RateChange, RenderFn, StreamConfig, StreamStats,
    frames_to_nanos,
};
use fq_platform::control;
use fq_platform::midi::{MidiError, MidiEvent, MidiFn, MidiInput, MidiNews};
use fq_platform::outputs::OutputId;
use fq_time::TICKS_PER_SIXTEENTH;
use fq_ui::{
    accesskit,
    tree::{Clipboard, Key, Modifiers},
};

use super::*;
use crate::sound::by_hand::ByHand;

const WINDOW: Size = Size {
    w: 1000.0,
    h: 700.0,
};

#[derive(Default)]
pub struct Device {
    /// The only rate it runs at, if it is fussy.
    pub rate: Option<u32>,
    broken: bool,
    /// It never accepts the rate it is asked for.
    contrary: bool,
    pub starts: Vec<StreamConfig>,
    render: Option<RenderFn>,
    /// When the next block will be heard. If this is 0, blocks have no time.
    pub time: u64,
    pub events: VecDeque<AudioEvent>,
    /// Every output that it was told to use.
    pub chosen: Vec<Option<OutputId>>,
}

impl Device {
    /// It will not start any more.
    pub fn break_it(&mut self) {
        self.broken = true;
    }
}

#[derive(Clone, Default)]
pub struct FakeOutput(pub Rc<RefCell<Device>>);

impl AudioOutput for FakeOutput {
    fn start(
        &mut self,
        config: StreamConfig,
        render: RenderFn,
    ) -> Result<StreamConfig, AudioError> {
        let mut device = self.0.borrow_mut();
        device.render = None;
        if device.broken {
            return Err(AudioError::NoDevice);
        }
        assert!(device.starts.len() < 100, "it keeps trying for ever");
        if device.contrary {
            device.rate = Some(if config.sample_rate == 48_000 {
                44_100
            } else {
                48_000
            });
        }
        let accepted = StreamConfig {
            sample_rate: device.rate.unwrap_or(config.sample_rate),
            ..config
        };
        device.starts.push(accepted);
        device.render = Some(render);
        Ok(accepted)
    }

    fn stop(&mut self) {
        self.0.borrow_mut().render = None;
    }

    fn stats(&self) -> StreamStats {
        StreamStats::default()
    }

    fn choose(&mut self, output: Option<OutputId>) {
        self.0.borrow_mut().chosen.push(output);
    }
}

impl FakeOutput {
    /// The next samples for the left and right, or silence if nothing plays.
    pub fn record(&self, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        let device = &mut *self.0.borrow_mut();
        if let Some(render) = &mut device.render {
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                render(left, right, device.time);
                if device.time > 0 {
                    device.time += frames_to_nanos(left.len() as u64, 48_000);
                }
            }
        }
        (left, right)
    }
}

impl control::Output for FakeOutput {
    fn next_event(&mut self) -> Option<AudioEvent> {
        self.0.borrow_mut().events.pop_front()
    }
}

/// MIDI input that only does what a test says.
#[derive(Clone, Default)]
pub struct FakeMidi(pub Rc<RefCell<MidiState>>);

#[derive(Default)]
pub struct MidiState {
    receive: Option<MidiFn>,
    news: VecDeque<MidiNews>,
}

impl MidiInput for FakeMidi {
    fn start(&mut self, receive: MidiFn) -> Result<(), MidiError> {
        self.0.borrow_mut().receive = Some(receive);
        Ok(())
    }

    fn stop(&mut self) {
        self.0.borrow_mut().receive = None;
    }

    fn next_news(&mut self) -> Option<MidiNews> {
        self.0.borrow_mut().news.pop_front()
    }
}

impl FakeMidi {
    /// What the system's MIDI thread does for each message.
    pub fn send(&self, event: MidiEvent) {
        let mut state = self.0.borrow_mut();
        state.receive.as_mut().expect("it is listening")(event);
    }

    /// The studio hears of this the next time that it looks.
    pub fn report(&self, news: MidiNews) {
        self.0.borrow_mut().news.push_back(news);
    }
}

/// What is on the clipboard that all apps share: how often something was copied, and the
/// files, if that is what was last copied.
#[derive(Clone, Default)]
pub struct Pasteboard(Rc<RefCell<Held>>);

/// How many copies there have been, and the files or text of the last.
type Held = (u64, Vec<PathBuf>, Option<String>);

impl Pasteboard {
    /// As when files are copied in the Finder, or text anywhere, with no files.
    pub fn copy(&self, files: &[PathBuf]) {
        let mut board = self.0.borrow_mut();
        *board = (board.0 + 1, files.to_vec(), None);
    }

    pub fn copy_text(&self, text: &str) {
        let mut board = self.0.borrow_mut();
        *board = (board.0 + 1, Vec::new(), Some(text.into()));
    }
}

struct FakeClipboard(Pasteboard);

impl Clipboard for FakeClipboard {
    fn files(&mut self) -> Vec<PathBuf> {
        (self.0).0.borrow().1.clone()
    }

    fn changes(&mut self) -> u64 {
        (self.0).0.borrow().0
    }

    fn read(&mut self) -> Result<Option<String>, String> {
        Ok((self.0).0.borrow().2.clone())
    }

    fn write(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

pub struct Test {
    pub studio: Studio<ByHand<FakeOutput>>,
    pub device: FakeOutput,
    pub text: TextSystem,
    pub pasteboard: Pasteboard,
    /// The window's size, as of the next layout.
    pub size: Size,
}

impl Test {
    pub fn new() -> Self {
        Self::with_folder(None)
    }

    /// With Draw on, so that one click adds a note.
    pub fn with_folder(folder: Option<&Path>) -> Self {
        let mut t = Self::as_opened(folder);
        t.studio.run(ActionId::Draw, false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t
    }

    /// As people first see it, with Draw off.
    pub fn as_opened(folder: Option<&Path>) -> Self {
        let device = FakeOutput::default();
        let mut text = TextSystem::default();
        let pasteboard = Pasteboard::default();
        let clipboard = FakeClipboard(pasteboard.clone());
        let mut studio = Studio::new(ByHand::new(device.clone()), clipboard, folder);
        // So that Record begins at once. The tests of the count-in turn it on.
        let clicks = Clicks {
            count_in: 0,
            ..studio.sound.clicks()
        };
        studio.sound.set_clicks(clicks, studio.history.song());
        studio.layout(WINDOW, &mut text);
        Self {
            studio,
            device,
            text,
            pasteboard,
            size: WINDOW,
        }
    }

    pub fn send(&mut self, event: Event) -> bool {
        let redraw = self.studio.event(&event, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
        redraw
    }

    /// A point in the middle of a step, or further along it.
    pub fn point(&self, pitch: u8, step: i64, along: f32) -> [f32; 2] {
        let cell = self.cell(pitch, step);
        [cell.x + cell.w * along, cell.y + cell.h / 2.0]
    }

    /// Where a step is, which can be out of sight.
    pub fn cell(&self, pitch: u8, step: i64) -> Rect {
        let id = self.studio.ids.roll;
        let roll = self.studio.tree.get::<PianoRoll>(id).unwrap();
        roll.cell(self.studio.tree.rect(id), pitch, step)
    }

    /// The part of the roll that shows notes.
    pub fn grid(&self) -> Rect {
        let roll = self.studio.tree.rect(self.studio.ids.roll);
        Rect::new(roll.x + 48.0, roll.y + 20.0, roll.w - 56.0, roll.h - 28.0)
    }

    /// Turns the wheel until a step can be seen.
    pub fn scroll_to(&mut self, pitch: u8, step: i64) {
        self.studio.layout(self.size, &mut self.text);
        let (grid, cell) = (self.grid(), self.cell(pitch, step));
        let by = |start: f32, end: f32, low: f32, high: f32| {
            if start < low {
                start - low
            } else {
                (end - high).max(0.0)
            }
        };
        let delta = [
            by(cell.x, cell.x + cell.w, grid.x, grid.x + grid.w),
            by(cell.y, cell.y + cell.h, grid.y, grid.y + grid.h),
        ];
        if delta != [0.0, 0.0] {
            self.scroll(delta);
        }
    }

    pub fn scroll(&mut self, delta: [f32; 2]) -> bool {
        let point = [self.grid().x + 50.0, self.grid().y + 50.0];
        self.send(Event::Scroll { point, delta })
    }

    pub fn shortcut(&mut self, letter: char) -> bool {
        self.send(Event::KeyDown {
            key: Key::Character(letter),
            modifiers: Modifiers {
                command: true,
                ..Modifiers::default()
            },
            repeat: false,
        })
    }

    pub fn down(&mut self, point: [f32; 2]) {
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
    }

    pub fn drag(&mut self, from: [f32; 2], to: [f32; 2]) {
        self.down(from);
        self.send(Event::PointerMove { point: to });
        self.send(Event::PointerUp { point: to });
    }

    pub fn click(&mut self, pitch: u8, step: i64) {
        self.scroll_to(pitch, step);
        let point = self.point(pitch, step, 0.5);
        self.drag(point, point);
    }

    pub fn click_on(&mut self, id: WidgetId) {
        self.reach(id);
        let rect = self.studio.tree.rect(id);
        let point = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
        self.drag(point, point);
    }

    pub fn key(&mut self, key: Key) {
        self.send(Event::KeyDown {
            key,
            modifiers: Modifiers::default(),
            repeat: false,
        });
    }

    /// Presses Command and Z, with Shift to redo.
    pub fn command_z(&mut self, shift: bool) -> bool {
        self.send(Event::KeyDown {
            key: Key::Character('z'),
            modifiers: Modifiers {
                command: true,
                shift,
                ..Modifiers::default()
            },
            repeat: false,
        })
    }

    /// Shows or hides the on-screen keys.
    pub fn command_shift_k(&mut self) -> bool {
        self.send(Event::KeyDown {
            key: Key::Character('k'),
            modifiers: Modifiers {
                command: true,
                shift: true,
                ..Modifiers::default()
            },
            repeat: false,
        })
    }

    pub fn undo(&mut self) -> bool {
        self.command_z(false)
    }

    pub fn redo(&mut self) -> bool {
        self.command_z(true)
    }

    /// The tempo in the top bar.
    pub fn shown_tempo(&self) -> f64 {
        let field = self.studio.tree.get::<NumberField>(self.studio.ids.tempo);
        field.unwrap().value().into()
    }

    /// Every note as pitch, first step and number of steps.
    pub fn notes(&self) -> Vec<(u8, i64, i64)> {
        let steps = |note: Note| {
            let step = TICKS_PER_SIXTEENTH;
            (note.pitch, note.start / step, note.length / step)
        };
        self.studio
            .song()
            .notes()
            .map(|(_, note)| steps(note))
            .collect()
    }

    /// How often the sound device was started.
    pub fn device_starts(&self) -> usize {
        self.device.0.borrow().starts.len()
    }

    /// How loud the next samples are.
    pub fn listen(&mut self, frames: usize) -> f32 {
        let (left, right) = self.device.record(frames);
        let samples = left.iter().chain(&right);
        samples.fold(0.0, |peak, s| peak.max(s.abs()))
    }

    /// Lets enough time go by for help to show, and any result to go.
    pub fn rest(&mut self) {
        let later = Instant::now() + Duration::from_secs(4);
        self.studio.tree.update_help(later);
        self.studio.layout(self.size, &mut self.text);
    }

    /// What the box beside a button says.
    pub fn help(&self) -> Option<String> {
        self.studio.tree.help_text()
    }

    pub fn status(&self) -> &str {
        self.studio.status()
    }

    /// What a screen reader says about the place where the keyboard is.
    pub fn described(&self) -> String {
        let mut node = accesskit::Node::default();
        let roll = self.studio.tree.widget(self.studio.ids.roll);
        roll.access(&mut node);
        node.value().unwrap().to_owned()
    }

    /// Passes on news from the sound device. Returns whether to draw again.
    pub fn news(&mut self, event: AudioEvent) -> bool {
        self.device.0.borrow_mut().events.push_back(event);
        self.studio.update()
    }
}

#[test]
fn a_click_adds_a_note() {
    let mut t = Test::new();
    t.click(60, 4);
    t.click(71, 31);
    t.click(48, 0);
    assert_eq!(t.notes(), [(60, 4, 1), (71, 31, 1), (48, 0, 1)]);
}

#[test]
fn clicks_beside_the_grid_do_nothing() {
    let mut t = Test::new();
    let grid = t.grid();
    let roll = t.studio.tree.rect(t.studio.ids.roll);
    let (right, bottom) = (grid.x + grid.w, grid.y + grid.h);
    let middle = [grid.x + grid.w / 2.0, grid.y + grid.h / 2.0];
    for point in [
        [grid.x - 5.0, middle[1]],
        [middle[0], grid.y - 5.0],
        [right + 1.0, grid.y + 1.0],
        [right + 1.0, middle[1]],
        [middle[0], bottom + 1.0],
        [roll.x + roll.w - 1.0, roll.y + roll.h - 1.0],
    ] {
        t.drag(point, point);
    }
    t.scroll([0.0, f32::INFINITY]);
    t.drag([middle[0], bottom + 1.0], [middle[0], bottom + 1.0]);
    assert_eq!(t.notes(), []);
}

#[test]
fn clicking_a_note_keeps_it() {
    let mut t = Test::new();
    t.click(60, 4);
    t.click(60, 4);
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn dragging_while_adding_makes_a_longer_note() {
    let mut t = Test::new();
    t.drag(t.point(60, 4, 0.5), t.point(60, 7, 0.5));
    assert_eq!(t.notes(), [(60, 4, 4)]);
}

#[test]
fn dragging_a_note_moves_it() {
    let mut t = Test::new();
    t.drag(t.point(60, 4, 0.5), t.point(60, 7, 0.5));
    // Held by its third step, so it moves without jumping.
    t.drag(t.point(60, 6, 0.5), t.point(64, 8, 0.5));
    assert_eq!(t.notes(), [(64, 6, 4)]);
    // It stops at the edges.
    t.drag(t.point(64, 6, 0.5), [-5000.0, -5000.0]);
    assert_eq!(t.notes(), [(127, 0, 4)]);
    t.drag(t.point(127, 0, 0.5), [5000.0, 5000.0]);
    assert_eq!(t.notes(), [(0, 28, 4)]);
}

#[test]
fn dragging_the_right_edge_changes_the_length() {
    let mut t = Test::new();
    t.click(60, 4);
    t.drag(t.point(60, 4, 0.95), t.point(60, 9, 0.5));
    assert_eq!(t.notes(), [(60, 4, 6)]);
    t.drag(t.point(60, 9, 0.95), t.point(60, 5, 0.5));
    assert_eq!(t.notes(), [(60, 4, 2)]);
    // Never shorter than one step, or longer than the loop.
    t.drag(t.point(60, 5, 0.95), t.point(60, 0, 0.5));
    assert_eq!(t.notes(), [(60, 4, 1)]);
    t.drag(t.point(60, 4, 0.95), [5000.0, 0.0]);
    assert_eq!(t.notes(), [(60, 4, 28)]);
}

#[test]
fn a_dragged_note_wins_but_a_stretched_one_stops_at_another() {
    let mut t = Test::new();
    t.click(60, 4);
    t.click(60, 8);
    t.drag(t.point(60, 4, 0.5), t.point(60, 8, 0.5));
    assert_eq!(t.notes(), [(60, 8, 1)]);
    t.undo();
    assert_eq!(t.notes(), [(60, 4, 1), (60, 8, 1)]);
    t.down(t.point(60, 4, 0.95));
    for step in 5..12 {
        let point = t.point(60, step, 0.5);
        t.send(Event::PointerMove { point });
    }
    let point = t.point(60, 11, 0.5);
    t.send(Event::PointerUp { point });
    assert_eq!(t.notes(), [(60, 4, 4), (60, 8, 1)]);
}

#[test]
fn a_quick_stretch_reaches_the_next_note() {
    let mut t = Test::new();
    for step in [0, 4, 8, 12] {
        t.click(60, step);
    }
    t.click(64, 6);
    // One movement jumps right over the neighbour.
    t.drag(t.point(60, 4, 0.95), t.point(60, 14, 0.5));
    let others = [(60, 8, 1), (60, 12, 1), (64, 6, 1)];
    assert_eq!(t.notes()[..2], [(60, 0, 1), (60, 4, 4)]);
    assert_eq!(t.notes()[2..], others);
    // The same goes for a note that is being added.
    t.drag(t.point(64, 2, 0.5), t.point(64, 20, 0.5));
    assert_eq!(t.notes().last(), Some(&(64, 2, 4)));
}

#[test]
fn the_keyboard_follows_a_dragged_note() {
    let mut t = Test::new();
    t.drag(t.point(60, 4, 0.5), t.point(60, 7, 0.5));
    // Held by its third step, which is where the keyboard stays.
    t.drag(t.point(60, 6, 0.5), t.point(64, 10, 0.5));
    assert_eq!(t.notes(), [(64, 8, 4)]);
    assert_eq!(t.described(), "E4, bar 1, step 11, note");
    t.key(Key::Enter);
    assert_eq!(t.notes(), []);
}

#[test]
fn the_keyboard_stays_with_a_note_that_cannot_move() {
    let mut t = Test::new();
    t.click(60, 31);
    t.drag(t.point(60, 31, 0.5), [5000.0, t.point(60, 31, 0.5)[1]]);
    assert_eq!(t.notes(), [(60, 31, 1)]);
    assert_eq!(t.described(), "C4, bar 2, step 16, note");
}

#[test]
fn the_keyboard_stays_on_a_note_that_is_shortened() {
    let mut t = Test::new();
    t.drag(t.point(60, 4, 0.5), t.point(60, 9, 0.5));
    t.drag(t.point(60, 9, 0.95), t.point(60, 5, 0.5));
    assert_eq!(t.notes(), [(60, 4, 2)]);
    assert_eq!(t.described(), "C4, bar 1, step 6, note");
}

#[test]
fn every_edit_is_undone_in_one_step() {
    let mut t = Test::new();
    assert!(!t.undo(), "there is nothing to undo");
    // Add and stretch, move, add with the keyboard, then delete.
    t.down(t.point(60, 4, 0.5));
    for step in 5..8 {
        let point = t.point(60, step, 0.5);
        t.send(Event::PointerMove { point });
    }
    let point = t.point(60, 7, 0.5);
    t.send(Event::PointerUp { point });
    t.down(t.point(60, 4, 0.5));
    for (pitch, step) in [(61, 5), (62, 6), (64, 8)] {
        let point = t.point(pitch, step, 0.5);
        t.send(Event::PointerMove { point });
    }
    t.send(Event::PointerUp { point });
    t.key(Key::Escape);
    t.key(Key::Up);
    t.key(Key::Enter);
    t.key(Key::Delete);
    let states = [
        vec![],
        vec![(60, 4, 4)],
        vec![(64, 8, 4)],
        // As long as the last one.
        vec![(64, 8, 4), (65, 8, 4)],
        vec![(64, 8, 4)],
    ];
    assert_eq!(t.notes(), states[4]);
    for state in states[..4].iter().rev() {
        assert!(t.undo());
        assert_eq!(&t.notes(), state);
    }
    assert!(!t.undo());
    for state in &states[1..] {
        assert!(t.redo());
        assert_eq!(&t.notes(), state);
    }
    assert!(!t.redo());
}

#[test]
fn a_tempo_change_is_undone_in_one_step() {
    let mut t = Test::new();
    let rect = t.studio.tree.rect(t.studio.ids.tempo);
    let at = |right: f32| [rect.x + right, rect.y + rect.h * 0.5];
    t.down(at(10.0));
    for right in [60.0, 120.0, 200.0] {
        t.send(Event::PointerMove { point: at(right) });
    }
    t.send(Event::PointerUp { point: at(200.0) });
    let fast = t.shown_tempo();
    assert!(fast > 200.0);
    // Holding an arrow key down is one step too.
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Left,
            modifiers: Modifiers::default(),
            repeat,
        });
    }
    assert_eq!(t.shown_tempo(), fast - 3.0);
    for bpm in [fast, 120.0] {
        assert!(t.undo());
        assert_eq!(t.shown_tempo(), bpm);
        assert_eq!(t.studio.song().tempo().bpm(), bpm);
    }
    assert!(!t.undo());
    assert!(t.redo());
    assert_eq!(t.shown_tempo(), fast);
}

#[test]
fn a_typed_tempo_and_the_click_that_ends_it_undo_separately() {
    let mut t = Test::new();
    t.click_on(t.studio.ids.tempo);
    for digit in ["9", "0"] {
        t.send(Event::Text(digit.into()));
    }
    t.click(60, 4);
    assert_eq!((t.shown_tempo(), t.notes()), (90.0, vec![(60, 4, 1)]));
    t.undo();
    assert_eq!((t.shown_tempo(), t.notes()), (90.0, vec![]));
    t.undo();
    assert_eq!(t.shown_tempo(), 120.0);
}

#[test]
fn a_typed_tempo_and_the_drag_that_ends_it_undo_separately() {
    let mut t = Test::new();
    t.click(60, 4);
    t.click_on(t.studio.ids.tempo);
    t.send(Event::Text("90".into()));
    t.drag(t.point(60, 4, 0.5), t.point(60, 8, 0.5));
    assert_eq!((t.shown_tempo(), t.notes()), (90.0, vec![(60, 8, 1)]));
    t.undo();
    assert_eq!((t.shown_tempo(), t.notes()), (90.0, vec![(60, 4, 1)]));
}

#[test]
fn the_buttons_undo_and_redo() {
    let mut t = Test::new();
    t.click(60, 4);
    t.click_on(t.studio.ids.undo);
    assert_eq!(t.notes(), []);
    t.click_on(t.studio.ids.redo);
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn scrolling_or_playing_during_a_drag_does_not_split_its_undo_step() {
    let mut t = Test::new();
    t.click(60, 4);
    t.down(t.point(60, 4, 0.5));
    let to = |t: &Test, step| Event::PointerMove {
        point: t.point(60, step, 0.5),
    };
    let event = to(&t, 6);
    t.send(event);
    let point = t.point(60, 6, 0.5);
    let delta = [0.0, 1.0];
    t.send(Event::Scroll { point, delta });
    let event = to(&t, 8);
    t.send(event);
    t.key(Key::Space);
    let event = to(&t, 10);
    t.send(event);
    let point = t.point(60, 10, 0.5);
    t.send(Event::PointerUp { point });
    assert_eq!(t.notes(), [(60, 10, 1)]);
    // The next edit is a step of its own.
    t.key(Key::Delete);
    assert_eq!(t.notes(), []);
    t.undo();
    assert_eq!(t.notes(), [(60, 10, 1)]);
    t.undo();
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn undoing_during_a_drag_ends_the_drag() {
    let mut t = Test::new();
    t.click(60, 4);
    t.down(t.point(60, 4, 0.5));
    let point = t.point(64, 8, 0.5);
    t.send(Event::PointerMove { point });
    t.undo();
    assert_eq!(t.notes(), [(60, 4, 1)]);
    let point = t.point(65, 9, 0.5);
    t.send(Event::PointerMove { point });
    t.send(Event::PointerUp { point });
    assert_eq!(t.notes(), [(60, 4, 1)]);
    assert!(!t.redo(), "nothing had been done yet");
    assert!(t.undo());
    assert_eq!(t.notes(), [], "only then is the note itself undone");
}

#[test]
fn a_song_sounds_the_same_without_a_sound_card() {
    let mut song = Song::default();
    let step = TICKS_PER_SIXTEENTH;
    // A chord, and a note that ends with the loop.
    for (pitch, start, length) in [(60, 0, 6), (64, 0, 4), (67, 2, 3), (60, 6, 1), (72, 29, 3)] {
        let note = Note {
            pitch,
            start: start * step,
            length: length * step,
            velocity: 100,
        };
        let id = song.new_note_id();
        let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
        song.apply(Command::AddNote(clip, id, note)).unwrap();
    }
    let device = FakeOutput::default();
    let mut sound = Sound::new(ByHand::new(device.clone()));
    sound.set_playing(Some(0), &song);
    // The loop lasts 192,000 samples.
    let frames = 200_000;
    let heard = device.record(frames);
    let synth = |_, _: &_| Box::new(Synth::new()) as _;
    let offline = fq_compiler::render_offline(
        &song,
        &fq_compiler::Sounds::default(),
        0,
        synth,
        48_000,
        256,
        frames,
    )
    .unwrap();
    assert!(heard.0.iter().any(|sample| *sample != 0.0));
    assert!(heard == offline);
}

#[test]
fn undo_is_heard_while_it_plays() {
    let mut t = Test::new();
    // A note that lasts for the whole loop.
    t.drag(t.point(60, 0, 0.5), t.point(60, 31, 0.5));
    t.key(Key::Space);
    t.listen(48_000);
    assert!(t.listen(4_800) > 0.02);
    t.undo();
    t.listen(20_000);
    assert_eq!(t.listen(4 * 48_000), 0.0, "the note is stuck");
    t.redo();
    t.listen(4 * 48_000);
    assert!(t.listen(4_800) > 0.02);
}

#[test]
fn a_cancelled_drag_stops_following_the_pointer() {
    let mut t = Test::new();
    t.click(60, 4);
    t.down(t.point(60, 4, 0.5));
    t.send(Event::PointerCancel);
    let point = t.point(60, 9, 0.5);
    t.send(Event::PointerMove { point });
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn delete_removes_the_chosen_note() {
    for key in [Key::Delete, Key::Backspace] {
        let mut t = Test::new();
        t.click(60, 4);
        t.click(64, 8);
        t.click(60, 4);
        t.key(key);
        assert_eq!(t.notes(), [(64, 8, 1)]);
        t.key(key);
        assert_eq!(t.notes(), [(64, 8, 1)], "nothing is chosen any more");
    }
}

#[test]
fn the_keyboard_can_write_a_melody() {
    let mut t = Test::new();
    // The grid has the keyboard from the start, at middle C on the first step.
    t.key(Key::Enter);
    t.key(Key::Right);
    t.key(Key::Right);
    t.key(Key::Up);
    t.key(Key::Enter);
    t.key(Key::Left);
    t.key(Key::Down);
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(t.notes(), [(60, 0, 1), (61, 2, 1), (59, 1, 1)]);
    // Enter takes a note away again, and Delete does the same.
    t.key(Key::Enter);
    t.key(Key::Left);
    t.key(Key::Up);
    t.key(Key::Delete);
    assert_eq!(t.notes(), [(61, 2, 1)]);
}

#[test]
fn holding_enter_adds_only_one_note() {
    let mut t = Test::new();
    t.key(Key::Enter);
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: Modifiers::default(),
        repeat: true,
    });
    assert_eq!(t.notes(), [(60, 0, 1)]);
}

#[test]
fn the_keyboard_stays_in_the_grid() {
    let mut t = Test::new();
    for key in [Key::Left, Key::Down] {
        (0..200).for_each(|_| t.key(key));
    }
    t.key(Key::Enter);
    for key in [Key::Right, Key::Up] {
        (0..200).for_each(|_| t.key(key));
    }
    t.key(Key::Enter);
    assert_eq!(t.notes(), [(0, 0, 1), (127, 31, 1)]);
}

#[test]
fn placing_a_note_plays_it_briefly() {
    let mut t = Test::new();
    assert!(
        t.device.0.borrow().starts.is_empty(),
        "no sound is needed yet"
    );
    t.click(60, 4);
    assert!(t.listen(4_800) > 0.05);
    t.listen(20_000);
    assert_eq!(t.listen(1_000), 0.0);
    // Moving it to another pitch plays that, but moving it in time does not.
    t.drag(t.point(60, 4, 0.5), t.point(60, 9, 0.5));
    assert_eq!(t.listen(1_000), 0.0);
    t.drag(t.point(60, 9, 0.5), t.point(64, 9, 0.5));
    assert!(t.listen(4_800) > 0.05);
}

#[test]
fn space_and_the_button_play_and_stop() {
    let mut t = Test::new();
    t.click(60, 0);
    t.listen(20_000);
    for how in 0..2 {
        let press = |t: &mut Test| match how {
            0 => t.key(Key::Space),
            _ => t.click_on(t.studio.ids.play),
        };
        press(&mut t);
        assert!(t.studio.is_playing());
        assert!(t.listen(4_800) > 0.05);
        press(&mut t);
        assert!(!t.studio.is_playing());
        t.listen(20_000);
        assert_eq!(t.listen(200_000), 0.0);
    }
    // After the click, the button has the keyboard. Space must act only once.
    t.key(Key::Space);
    assert!(t.studio.is_playing());
}

#[test]
fn holding_space_does_not_flicker() {
    let mut t = Test::new();
    t.key(Key::Space);
    t.send(Event::KeyDown {
        key: Key::Space,
        modifiers: Modifiers::default(),
        repeat: true,
    });
    assert!(t.studio.is_playing());
}

#[test]
fn edits_are_heard_while_it_plays() {
    let mut t = Test::new();
    t.key(Key::Space);
    // Two bars at 120 last 4 seconds.
    assert_eq!(t.listen(4 * 48_000), 0.0);
    t.click(60, 8);
    t.listen(20_000);
    // Past the preview, the note itself comes at 1 second.
    assert_eq!(t.listen(27_000), 0.0);
    assert!(t.listen(2_000) > 0.05);
}

#[test]
fn the_tempo_changes_the_speed() {
    let mut t = Test::new();
    t.click(60, 16);
    t.listen(20_000);
    let rect = t.studio.tree.rect(t.studio.ids.tempo);
    let y = rect.y + rect.h * 0.5;
    t.drag([rect.x + 10.0, y], [rect.x + 500.0, y]);
    assert_eq!(t.studio.song().tempo().bpm(), 300.0);
    t.key(Key::Space);
    // The second bar starts after 0.8 seconds rather than 2.
    assert_eq!(t.listen(38_400), 0.0);
    assert!(t.listen(2_000) > 0.05);
}

#[test]
fn the_playhead_follows_the_sound() {
    let mut t = Test::new();
    assert_eq!(t.studio.playhead(), None);
    t.key(Key::Space);
    t.listen(24_000);
    assert!(t.studio.update());
    assert_eq!(t.studio.playhead(), Some(4 * TICKS_PER_SIXTEENTH));
    t.key(Key::Space);
    t.listen(256);
    t.studio.update();
    assert_eq!(t.studio.playhead(), None);
}

#[test]
fn it_only_draws_when_something_moves() {
    let mut t = Test::new();
    assert_eq!(t.studio.wake(), Wake::Never);
    t.key(Key::Space);
    assert_eq!(t.studio.wake(), Wake::NextFrame);
    t.key(Key::Space);
    // The sound device is still open, so its news matters.
    assert!(matches!(t.studio.wake(), Wake::After(_)));
    t.listen(256);
    t.studio.update();
    assert!(!t.studio.update(), "nothing has changed");
}

/// Draws a frame at this time, as the window would.
pub fn draw_at(t: &mut Test, now: Instant) {
    t.studio.set_time(now);
    t.studio.layout(WINDOW, &mut t.text);
    t.studio.paint(&mut Scene::default());
}

/// Moves the pointer over Undo and draws that at this time.
pub fn point_at_undo(t: &mut Test, now: Instant) {
    t.studio.set_motion(Motion::Full);
    draw_at(t, now);
    let Rect { x, y, w, h } = t.studio.tree.rect(t.studio.ids.undo);
    let point = [x + w / 2.0, y + h / 2.0];
    t.send(Event::PointerMove { point });
    draw_at(t, now);
}

#[test]
fn it_draws_every_frame_only_until_a_button_has_changed_its_colour() {
    let mut t = Test::new();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    point_at_undo(&mut t, start);
    assert_eq!(t.studio.wake_at(start), Wake::NextFrame);
    assert_eq!(t.studio.wake_at(at(119)), Wake::NextFrame);
    // Even without another frame, as when the window is covered.
    // It only waits to show the button's help.
    assert!(matches!(t.studio.wake_at(at(160)), Wake::After(_)));
    // A frame just before the end is followed by one that shows the end.
    draw_at(&mut t, at(119));
    assert_eq!(t.studio.wake_at(at(119)), Wake::NextFrame);
    draw_at(&mut t, at(125));
    assert!(matches!(t.studio.wake_at(at(125)), Wake::After(_)));
    t.send(Event::PointerLeave);
    draw_at(&mut t, at(500));
    assert_eq!(t.studio.wake_at(at(659)), Wake::NextFrame);
    assert_eq!(t.studio.wake_at(at(660)), Wake::Never);
}

#[test]
fn nothing_moves_until_the_window_allows_it() {
    let mut t = Test::new();
    let start = Instant::now();
    point_at_undo(&mut t, start);
    t.studio.set_motion(Motion::Off);
    draw_at(&mut t, start);
    // Not for a movement, but later, to show the button's help.
    assert!(matches!(t.studio.wake_at(start), Wake::After(_)));
}

#[test]
fn an_unused_sound_device_is_released() {
    let mut t = Test::new();
    t.click(60, 0);
    t.studio.sound.forget_last_use();
    t.studio.update();
    assert!(t.device.0.borrow().render.is_none());
    assert_eq!(t.studio.wake(), Wake::Never);
    // It is not released while playing, and opens again when needed.
    t.key(Key::Space);
    t.studio.sound.forget_last_use();
    t.studio.update();
    assert!(t.listen(4_800) > 0.05);
}

#[test]
fn closing_stops_the_output() {
    // The device also stays open for a while after the loop stops.
    for still_playing in [true, false] {
        let mut t = Test::new();
        t.key(Key::Space);
        if !still_playing {
            t.key(Key::Space);
        }
        assert_eq!(t.studio.is_playing(), still_playing);
        assert!(t.device.0.borrow().render.is_some());
        t.studio.close(&mut t.text);
        assert!(t.device.0.borrow().render.is_none());
        assert!(!t.studio.is_playing());
    }
}

#[test]
fn a_device_with_another_rate_plays_at_the_right_speed() {
    let mut t = Test::new();
    t.device.0.borrow_mut().rate = Some(44_100);
    t.click(60, 8);
    t.key(Key::Space);
    t.listen(22_050);
    t.studio.update();
    assert_eq!(t.studio.playhead(), Some(4 * TICKS_PER_SIXTEENTH));
}

#[test]
fn a_device_that_changes_rate_carries_on() {
    let mut t = Test::new();
    t.click(60, 0);
    t.key(Key::Space);
    t.device.0.borrow_mut().rate = Some(44_100);
    let changed = AudioEvent::SampleRateChanged(44_100);
    t.device.0.borrow_mut().events.push_back(changed);
    t.studio.update();
    assert_eq!(
        t.device.0.borrow().starts.last().unwrap().sample_rate,
        44_100
    );
    assert!(t.studio.is_playing());
    assert!(t.listen(4_800) > 0.05);
}

#[test]
fn a_missing_device_is_explained_and_editing_still_works() {
    let mut t = Test::new();
    t.device.0.borrow_mut().broken = true;
    t.click(60, 0);
    assert_eq!(t.notes(), [(60, 0, 1)]);
    assert!(
        t.status().contains("no audio output device"),
        "{}",
        t.status()
    );
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    // The message goes once sound works.
    t.device.0.borrow_mut().broken = false;
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    assert!(!t.status().contains("device"), "{}", t.status());
}

#[test]
fn a_device_that_never_settles_on_a_rate_is_given_up() {
    let mut t = Test::new();
    t.device.0.borrow_mut().contrary = true;
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    assert!(t.device.0.borrow().render.is_none(), "it was left open");
    assert!(t.status().contains("No sound"), "{}", t.status());
}

#[test]
fn losing_the_device_is_explained_until_one_returns() {
    let mut t = Test::new();
    t.key(Key::Space);
    let send = |t: &mut Test, event| {
        t.device.0.borrow_mut().events.push_back(event);
        assert!(t.studio.update());
    };
    send(&mut t, AudioEvent::DeviceLost);
    assert!(t.status().contains("disconnected"), "{}", t.status());
    let config = t.device.0.borrow().starts[0];
    let rate_change = None;
    send(
        &mut t,
        AudioEvent::DeviceChanged {
            config,
            rate_change,
        },
    );
    assert!(!t.status().contains("disconnected"), "{}", t.status());
    send(&mut t, AudioEvent::RenderPanicked);
    assert!(!t.studio.is_playing());
    assert!(t.status().contains("Press Play"), "{}", t.status());
}

#[test]
fn a_released_device_leaves_no_message_behind() {
    for event in [AudioEvent::DeviceLost, AudioEvent::Stalled] {
        let mut t = Test::new();
        t.click(60, 0);
        let usual = t.status().to_owned();
        assert!(t.news(event.clone()));
        assert_ne!(t.status(), usual);
        // Nothing listens for the device's return once it is released.
        t.studio.sound.forget_last_use();
        assert!(t.studio.update());
        assert_eq!(t.studio.wake(), Wake::Never);
        assert_eq!(t.status(), usual);
        // Nor does news that was already on its way matter.
        t.news(event);
        assert_eq!(t.status(), usual);
    }
}

#[test]
fn a_problem_is_still_explained_after_nothing_has_played() {
    let mut t = Test::new();
    t.device.0.borrow_mut().broken = true;
    t.click(60, 0);
    t.studio.sound.forget_last_use();
    t.studio.update();
    assert!(t.status().contains("No sound"), "{}", t.status());
}

#[test]
fn switching_the_device_to_another_rate_is_explained_for_a_while() {
    let rate_change = RateChange {
        from: 44_100,
        to: 48_000,
    };
    let config = StreamConfig {
        sample_rate: 48_000,
        buffer_frames: 256,
    };
    let moved = AudioEvent::DeviceChanged {
        config,
        rate_change: Some(rate_change),
    };
    for event in [AudioEvent::DeviceRateSet(rate_change), moved] {
        let mut t = Test::new();
        t.click(60, 0);
        let usual = t.status().to_owned();
        assert!(t.news(event));
        let status = t.status().to_owned();
        assert!(status.contains("48 kHz, not 44.1 kHz"), "{status}");
        assert!(status.contains("other apps"), "{status}");
        t.studio.update();
        assert_eq!(t.status(), status, "it can be read");
        // A real problem matters more.
        t.news(AudioEvent::DeviceLost);
        assert!(t.status().contains("disconnected"), "{}", t.status());
        t.news(AudioEvent::DeviceChanged {
            config,
            rate_change: None,
        });
        assert_eq!(t.status(), status);
        t.studio.sound.finish_notice();
        assert!(t.studio.update());
        assert_eq!(t.status(), usual);
    }
}

#[test]
fn edits_made_while_the_device_is_away_are_not_lost() {
    let mut t = Test::new();
    t.key(Key::Space);
    // Nothing is rendered, so the player's queue fills up.
    for _ in 0..100 {
        t.click(60, 8);
        t.key(Key::Delete);
    }
    t.click(60, 0);
    for _ in 0..3 {
        t.listen(256);
        t.studio.update();
    }
    t.listen(20_000);
    // The next time round, only the last note is there.
    t.listen(4 * 48_000 - 20_000 - 3 * 256);
    assert!(t.listen(4_800) > 0.05);
    t.listen(20_000);
    assert_eq!(t.listen(100_000), 0.0);
}

/// Fails if any number in the scene is infinite or not a number. `fq-ui` has the
/// same check, but only its own tests can reach it.
fn assert_finite(scene: &Scene, size: Size) {
    let mut count = 0;
    for (primitive, clip) in scene.items() {
        let rect = |r: &Rect| [r.x, r.y, r.w, r.h];
        // Every field is named, so a new one does not compile until it is added.
        let (shape, color) = match primitive {
            Primitive::Quad {
                rect: area,
                radius,
                fill,
                border,
                border_color,
            } => (
                [&rect(area)[..], &[*radius, *border], &border_color.0].concat(),
                fill,
            ),
            Primitive::Line {
                from,
                to,
                width,
                color,
            } => ([&from[..], to, &[*width]].concat(), color),
            Primitive::Triangle {
                corners,
                rounding,
                color,
            } => ([corners.as_flattened(), &[*rounding]].concat(), color),
            Primitive::Arc {
                center,
                radius,
                width,
                start,
                sweep,
                color,
            } => (
                [&center[..], &[*radius, *width, *start, *sweep]].concat(),
                color,
            ),
            Primitive::Shadow {
                rect: area,
                radius,
                blur,
                color,
            } => ([&rect(area)[..], &[*radius, *blur]].concat(), color),
            Primitive::Text {
                layout,
                origin,
                color,
            } => (
                [&origin[..], &[layout.width(), layout.height()]].concat(),
                color,
            ),
        };
        let numbers = [&shape[..], &color.0, &rect(&clip)].concat();
        assert!(
            numbers.iter().all(|n| n.is_finite()),
            "{primitive:?}, clipped to {clip:?}, in a window of {size:?}"
        );
        count += 1;
    }
    assert!(count > 0, "nothing was drawn in a window of {size:?}");
}

#[test]
fn it_can_be_drawn_at_any_size() {
    let mut t = Test::new();
    t.click(60, 0);
    t.key(Key::Space);
    for size in [Size::new(1.0, 1.0), Size::new(300.0, 90.0), WINDOW] {
        t.studio.layout(size, &mut t.text);
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        assert_finite(&scene, size);
        let point = [size.w / 2.0, size.h - 0.5];
        t.studio.event(&Event::PointerMove { point }, &mut t.text);
    }
}

#[test]
fn the_grid_describes_itself() {
    let mut t = Test::new();
    let describe = |t: &Test| {
        let mut node = accesskit::Node::default();
        t.studio.tree.widget(t.studio.ids.roll).access(&mut node);
        (
            node.label().unwrap().to_owned(),
            node.value().unwrap().to_owned(),
        )
    };
    assert_eq!(
        describe(&t),
        ("Piano roll".into(), "C4, bar 1, step 1, empty".into())
    );
    t.key(Key::Enter);
    assert_eq!(describe(&t).1, "C4, bar 1, step 1, note");
    (0..17).for_each(|_| t.key(Key::Right));
    t.key(Key::Up);
    assert_eq!(describe(&t).1, "C♯4, bar 2, step 2, empty");
}

fn position(t: &Test) -> &str {
    let label = t.studio.tree.get::<Position>(t.studio.ids.position);
    label.map_or("", Position::text)
}

#[test]
fn the_position_counts_bars_beats_and_steps() {
    let mut t = Test::new();
    assert_eq!(position(&t), "1.1.1");
    t.key(Key::Space);
    // At 120, a step lasts 6,000 samples. This is the 23rd, counted from 1.
    t.listen(22 * 6_000);
    t.studio.update();
    assert_eq!(position(&t), "2.2.3");
    t.key(Key::Space);
    t.listen(256);
    t.studio.update();
    assert_eq!(position(&t), "1.1.1");
}

#[test]
fn nothing_moves_while_playing_or_changing_the_tempo() {
    let mut t = Test::new();
    let places = |t: &Test| {
        let Ids {
            play,
            position,
            tempo,
            roll,
            ..
        } = t.studio.ids;
        [play, position, tempo, roll].map(|id| t.studio.tree.rect(id))
    };
    let before = places(&t);
    t.key(Key::Space);
    t.listen(48_000);
    t.studio.update();
    t.studio.layout(WINDOW, &mut t.text);
    assert_eq!(places(&t), before);
}

#[test]
fn only_empty_parts_of_the_top_bar_move_the_window() {
    let mut t = Test::new();
    let middle = |t: &Test, id| {
        let rect = t.studio.tree.rect(id);
        [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
    };
    let Ids {
        play,
        record,
        show_keys,
        position,
        undo,
        redo,
        export,
        find,
        song_menu,
        tempo,
        roll,
        status,
        song,
        tabs,
        ..
    } = t.studio.ids;
    for id in [
        play, record, undo, redo, export, find, song_menu, tempo, song, tabs, roll, show_keys,
        status,
    ] {
        assert!(!t.studio.moves_window(middle(&t, id)), "{id:?}");
    }
    assert!(t.studio.moves_window(middle(&t, position)));
    assert!(t.studio.moves_window([WINDOW.w / 2.0, 4.0]));
    // Not beside the grid or below it.
    assert!(!t.studio.moves_window([2.0, WINDOW.h / 2.0]));
    // Not while a drag is still going on.
    t.down(t.point(60, 4, 0.5));
    assert!(!t.studio.moves_window([WINDOW.w / 2.0, 4.0]));
}

#[test]
fn the_top_bar_leaves_room_for_the_window_buttons() {
    let mut t = Test::new();
    let left = |t: &Test| t.studio.tree.rect(t.studio.ids.song_menu).x;
    let without = left(&t);
    t.studio.set_window_buttons(78.0);
    t.studio.layout(WINDOW, &mut t.text);
    assert!(left(&t) >= 78.0 && left(&t) > without);
    t.studio.set_window_buttons(0.0);
    t.studio.layout(WINDOW, &mut t.text);
    assert_eq!(left(&t), without);
}

/// The studio has no text field yet, so this stands in for one that failed.
#[test]
fn a_failed_copy_is_explained_until_the_next_key() {
    let mut t = Test::new();
    let usual = t.studio.status().to_owned();
    let copy = Event::KeyDown {
        key: Key::Character('c'),
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
        repeat: false,
    };
    let failed = Outcome {
        used: true,
        error: Some("could not copy".into()),
        ..Outcome::default()
    };
    assert!(t.studio.respond(&copy, failed, &mut t.text), "draw again");
    assert_eq!(t.studio.status(), "could not copy");
    t.send(Event::PointerMove { point: [0.0, 0.0] });
    assert_eq!(t.studio.status(), "could not copy", "time to read it");
    t.send(Event::KeyDown {
        key: Key::Escape,
        modifiers: Modifiers::default(),
        repeat: false,
    });
    assert_eq!(t.studio.status(), usual);
}

#[test]
fn a_request_to_reset_the_input_method_is_passed_on_once() {
    let mut t = Test::new();
    let outcome = Outcome {
        reset_input_method: true,
        ..Outcome::default()
    };
    t.studio
        .respond(&Event::PointerCancel, outcome, &mut t.text);
    assert!(t.studio.take_input_method_reset());
    assert!(!t.studio.take_input_method_reset());
}

// Scrolling and zooming the notes.

/// The first step in sight and the length of the view, in steps, and the same in rows.
/// Rows are counted from the top.
fn view(t: &Test) -> [f32; 4] {
    let (grid, cell) = (t.grid(), t.cell(127, 0));
    [
        (grid.x - cell.x) / cell.w,
        grid.w / cell.w,
        (grid.y - cell.y) / cell.h,
        grid.h / cell.h,
    ]
}

fn assert_view(t: &Test, expected: [f32; 4]) {
    let view = view(t);
    let near = view.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.01);
    assert!(near, "{view:?} is not {expected:?}");
}

/// Whether the whole of a step is in sight.
fn in_sight(t: &Test, pitch: u8, step: i64) -> bool {
    let (grid, cell) = (t.grid(), t.cell(pitch, step));
    let inside = |start: f32, length: f32, low: f32, size: f32| {
        start > low - 0.1 && start + length < low + size + 0.1
    };
    inside(cell.x, cell.w, grid.x, grid.w) && inside(cell.y, cell.h, grid.y, grid.h)
}

/// Zooms time so that a quarter of the loop fills the view, from the start.
fn zoomed() -> Test {
    let mut t = Test::new();
    let point = [t.grid().x, t.grid().y];
    let amount = [4.0, 1.0];
    t.send(Event::Zoom { point, amount });
    assert_eq!(view(&t)[1].round(), 8.0);
    t
}

/// The areas of everything drawn in this colour, as far as it shows.
pub fn drawn(t: &Test, color: fq_gfx::Color) -> Vec<Rect> {
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let quads = scene.items().filter_map(|(item, clip)| match item {
        fq_gfx::Primitive::Quad { rect, fill, .. } if *fill == color => Some(rect.intersect(clip)),
        _ => None,
    });
    quads.filter(|rect| !rect.is_empty()).collect()
}

/// The names and numbers in the roll.
fn labels(t: &Test, inside: Rect) -> usize {
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let texts = scene.items().filter(|(item, clip)| {
        matches!(item, fq_gfx::Primitive::Text { .. })
            && !clip.intersect(inside).is_empty()
            && clip.h <= inside.h
    });
    texts.count()
}

#[test]
fn every_pitch_can_be_written() {
    let mut t = Test::new();
    for pitch in [0, 36, 60, 127] {
        t.click(pitch, 4);
    }
    assert_eq!(t.notes(), [(0, 4, 1), (36, 4, 1), (60, 4, 1), (127, 4, 1)]);
}

#[test]
fn the_highest_and_lowest_notes_are_heard() {
    for pitch in [0, 127] {
        let mut t = Test::new();
        t.click(pitch, 4);
        assert!(t.listen(4_800) > 0.01, "{pitch}");
    }
}

#[test]
fn zooming_does_not_change_the_song() {
    let mut t = Test::new();
    t.click(60, 4);
    let before = t.point(60, 4, 0.5);
    t.send(Event::Zoom {
        point: before,
        amount: [2.0, 1.5],
    });
    let after = t.point(60, 4, 0.5);
    assert!((before[0] - after[0]).abs() < 0.5 && (before[1] - after[1]).abs() < 0.5);
    t.click(60, 4);
    assert_eq!(t.notes(), [(60, 4, 1)], "it is still the same note");
    assert!(t.undo());
    assert!(!t.undo(), "zooming is not an edit");
}

#[test]
fn the_first_view_has_the_loop_across_and_the_notes_in_the_middle() {
    let mut t = Test::new();
    let rows = t.grid().h / 18.0;
    // C4 is row 67.
    let first = [0.0, 32.0, 67.5 - rows / 2.0, rows];
    assert_view(&t, first);
    // It stays in the middle until something moves it.
    t.click(60, 4);
    t.size = Size::new(1000.0, 800.0);
    t.studio.layout(t.size, &mut t.text);
    let taller = t.grid().h / 18.0;
    assert_view(&t, [0.0, 32.0, 67.5 - taller / 2.0, taller]);
    // Another song starts again, in the middle of its own notes.
    t.scroll([0.0, 200.0]);
    let mut song = Song::default();
    let (id, _) = song
        .tracks()
        .flat_map(|(_, track)| track.clips())
        .next()
        .unwrap();
    for pitch in [30, 40] {
        let note = Note {
            pitch,
            start: 0,
            length: TICKS_PER_SIXTEENTH,
            velocity: 100,
        };
        let command = Command::AddNote(id, song.new_note_id(), note);
        song.apply(command).unwrap();
    }
    assert!(t.studio.replace_song(Some(song), &mut t.text));
    t.studio.layout(t.size, &mut t.text);
    assert_view(&t, [0.0, 32.0, 92.5 - taller / 2.0, taller]);
}

#[test]
fn two_fingers_scroll_both_ways_at_once() {
    let mut t = zoomed();
    let [x, _, y, _] = view(&t);
    let cell = t.cell(60, 0);
    assert!(t.scroll([cell.w * 2.0, cell.h * 3.0]));
    let [new_x, _, new_y, _] = view(&t);
    assert!((new_x - x - 2.0).abs() < 0.01 && (new_y - y - 3.0).abs() < 0.01);
    assert!(t.scroll([f32::INFINITY, f32::INFINITY]));
    assert!(in_sight(&t, 0, 31));
    assert!(
        !t.scroll([10.0, 10.0]),
        "nothing moved, so nothing is drawn"
    );
}

#[test]
fn keys_zoom_around_the_keyboards_place() {
    let mut t = Test::new();
    (0..20).for_each(|_| t.key(Key::Right));
    let before = t.point(60, 20, 0.0);
    for (key, steps) in [(']', 25.6), (']', 20.48), ('[', 25.6)] {
        assert!(t.shortcut(key));
        assert!((view(&t)[1] - steps).abs() < 0.01, "{key}");
        assert!((t.point(60, 20, 0.0)[0] - before[0]).abs() < 0.5);
    }
    // Once that is out of sight, the middle stays still.
    let mut t = zoomed();
    t.scroll([f32::INFINITY, 0.0]);
    assert_view(&t, [24.0, 8.0, view(&t)[2], view(&t)[3]]);
    t.shortcut(']');
    assert_view(&t, [24.8, 6.4, view(&t)[2], view(&t)[3]]);
    assert_eq!(t.notes(), []);
}

#[test]
fn zooming_in_has_a_limit() {
    let mut t = Test::new();
    for _ in 0..50 {
        t.shortcut(']');
    }
    assert!((t.cell(60, 0).w - 160.0).abs() < 0.01);
    let point = t.point(60, 0, 0.5);
    for (by, height) in [(100.0, 32.0), (0.001, 10.0)] {
        let amount = [1.0, by];
        t.send(Event::Zoom { point, amount });
        assert_eq!(t.cell(60, 0).h, height);
    }
}

#[test]
fn command_9_shows_the_whole_loop_again() {
    let mut t = zoomed();
    let point = t.point(60, 0, 0.5);
    let amount = [1.0, 0.7];
    t.send(Event::Zoom { point, amount });
    t.scroll([100.0, 0.0]);
    assert!(t.shortcut('9'));
    let [x, steps, _, _] = view(&t);
    assert!(x.abs() < 0.01 && (steps - 32.0).abs() < 0.01);
    assert_eq!(t.cell(60, 0).h, 18.0);
    assert!(in_sight(&t, 60, 0));
}

#[test]
fn the_view_keeps_up_with_the_arrow_keys() {
    let mut t = zoomed();
    for _ in 0..31 {
        t.key(Key::Right);
        t.key(Key::Up);
    }
    assert!(in_sight(&t, 91, 31));
    t.key(Key::Enter);
    assert_eq!(t.notes(), [(91, 31, 1)]);
    for _ in 0..31 {
        t.key(Key::Left);
        t.key(Key::Down);
        t.key(Key::Down);
    }
    assert!(in_sight(&t, 29, 0));
    assert_eq!(t.described(), "F1, bar 1, step 1, empty");
}

#[test]
fn home_and_end_go_to_the_ends_of_the_loop() {
    let mut t = zoomed();
    t.key(Key::End);
    assert_eq!(t.described(), "C4, bar 2, step 16, empty");
    assert!(in_sight(&t, 60, 31));
    t.key(Key::Home);
    assert_eq!(t.described(), "C4, bar 1, step 1, empty");
    assert!(in_sight(&t, 60, 0));
}

#[test]
fn page_up_and_down_move_an_octave_or_to_the_end() {
    let mut t = Test::new();
    t.key(Key::PageUp);
    assert_eq!(t.described(), "C5, bar 1, step 1, empty");
    assert!(in_sight(&t, 72, 0));
    (0..9).for_each(|_| t.key(Key::PageUp));
    assert_eq!(t.described(), "G9, bar 1, step 1, empty");
    (0..20).for_each(|_| t.key(Key::PageDown));
    assert_eq!(t.described(), "C-1, bar 1, step 1, empty");
    assert!(in_sight(&t, 0, 0));
}

#[test]
fn a_note_added_out_of_sight_is_shown() {
    let mut t = zoomed();
    t.scroll([f32::INFINITY, f32::INFINITY]);
    assert!(!in_sight(&t, 60, 0));
    t.key(Key::Enter);
    assert_eq!(t.notes(), [(60, 0, 1)]);
    assert!(in_sight(&t, 60, 0));
}

#[test]
fn dragging_past_an_edge_scrolls_to_show_the_note() {
    let mut t = zoomed();
    t.click(60, 4);
    t.down(t.point(60, 4, 0.5));
    let grid = t.grid();
    let y = t.point(60, 4, 0.5)[1];
    let outside = [grid.x + grid.w + 30.0, y];
    let mut last = 4;
    for _ in 0..200 {
        t.send(Event::PointerMove { point: outside });
        let (_, start, _) = t.on_screen()[0];
        let step = start / TICKS_PER_SIXTEENTH;
        assert!(step >= last && in_sight(&t, 60, step), "step {step}");
        last = step;
    }
    assert_eq!(last, 31);
    // Upwards too, and the view rests while the pointer is inside.
    let above = [grid.x + 50.0, grid.y - 30.0];
    for _ in 0..200 {
        t.send(Event::PointerMove { point: above });
    }
    let (pitch, start, _) = t.on_screen()[0];
    assert_eq!(pitch, 127);
    assert!(in_sight(&t, 127, start / TICKS_PER_SIXTEENTH));
    let before = view(&t);
    let point = [grid.x + 60.0, grid.y + 60.0];
    t.send(Event::PointerMove { point });
    assert_eq!(view(&t), before);
    t.send(Event::PointerUp { point });
}

#[test]
fn a_long_note_dragged_to_either_end_is_shown_whole() {
    let mut t = zoomed();
    t.drag(t.point(60, 1, 0.5), t.point(60, 4, 0.5));
    assert_eq!(t.notes(), [(60, 1, 4)]);
    let grid = t.grid();
    let y = t.point(60, 1, 0.5)[1];
    // Held by its first step to the right, then by its last to the left.
    for (held, x, start) in [(1, grid.x + grid.w + 30.0, 28), (31, grid.x - 30.0, 0)] {
        t.down(t.point(60, held, 0.3));
        for _ in 0..200 {
            t.send(Event::PointerMove { point: [x, y] });
        }
        t.send(Event::PointerUp { point: [x, y] });
        assert_eq!(t.notes(), [(60, start, 4)]);
        assert!(in_sight(&t, 60, start) && in_sight(&t, 60, start + 3));
    }
}

#[test]
fn slipping_off_the_grid_while_stretching_keeps_the_length() {
    let mut t = zoomed();
    t.drag(t.point(60, 0, 0.5), t.point(60, 4, 0.5));
    assert_eq!(t.notes(), [(60, 0, 5)]);
    let width = t.cell(60, 0).w;
    t.scroll([width * 2.0, 0.0]);
    let (grid, before) = (t.grid(), view(&t));
    let end = t.point(60, 4, 0.95);
    t.down(end);
    let point = [end[0], grid.y + grid.h + 20.0];
    for _ in 0..5 {
        t.send(Event::PointerMove { point });
    }
    t.send(Event::PointerUp { point });
    assert_eq!(t.notes(), [(60, 0, 5)]);
    assert_eq!(view(&t), before);
}

#[test]
fn a_note_whose_start_is_out_of_sight_does_not_run_away() {
    let mut t = zoomed();
    t.drag(t.point(60, 1, 0.5), t.point(60, 7, 0.5));
    let width = t.cell(60, 0).w;
    t.scroll([width * 4.0, 0.0]);
    t.down(t.point(60, 5, 0.5));
    for _ in 0..20 {
        let point = t.point(60, 5, 0.4);
        t.send(Event::PointerMove { point });
    }
    assert_eq!(t.notes(), [(60, 1, 7)]);
}

#[test]
fn undo_and_other_edits_keep_the_view() {
    let mut t = zoomed();
    t.click(60, 4);
    t.scroll([200.0, 100.0]);
    let before = view(&t);
    t.undo();
    assert_eq!(view(&t), before);
    t.redo();
    assert_eq!(view(&t), before);
    t.key(Key::Delete);
    assert_eq!(view(&t), before);
}

#[test]
fn unused_shortcuts_are_left_for_others() {
    let mut t = Test::new();
    t.click(60, 4);
    let before = view(&t);
    for letter in ['j', '7', '8'] {
        assert!(!t.shortcut(letter), "{letter}");
    }
    assert_eq!(view(&t), before);
    assert!(t.undo());
}

#[test]
fn scroll_bars_appear_when_something_is_out_of_sight() {
    let bars = |t: &Test| drawn(t, Theme::Charcoal.scroll_bar());
    let mut t = Test::new();
    t.close_instruments();
    let grid = t.grid();
    // At first the whole loop fits across, but not every pitch.
    let [upright] = bars(&t)[..] else { panic!() };
    assert!((upright.x, upright.w) == (grid.x + grid.w + 1.0, 6.0));
    t.shortcut(']');
    let [across, _] = bars(&t)[..] else { panic!() };
    assert_eq!((across.x, across.h), (grid.x, 6.0));
    assert_eq!(across.y, grid.y + grid.h + 1.0);
    // Drag each to its end, held by its middle.
    let held = [across.x + across.w / 2.0, across.y + 3.0];
    t.drag(held, [held[0] + 30.0, held[1]]);
    let moved = bars(&t)[0];
    assert!((moved.x - across.x - 30.0).abs() < 0.1);
    t.drag([moved.x + 5.0, held[1]], [9999.0, held[1]]);
    let upright = bars(&t)[1];
    let held = [upright.x + 3.0, upright.y + upright.h / 2.0];
    t.drag(held, [held[0], 9999.0]);
    assert!(in_sight(&t, 0, 31));
    assert_eq!(t.notes(), []);
}

#[test]
fn a_press_beside_a_scroll_bar_moves_by_one_view() {
    let mut t = zoomed();
    let grid = t.grid();
    let y = grid.y + grid.h + 4.0;
    let mut starts = Vec::new();
    for x in [grid.x + grid.w - 1.0, grid.x + grid.w - 1.0, grid.x + 1.0] {
        t.drag([x, y], [x, y]);
        starts.push(view(&t)[0].round());
    }
    assert_eq!(starts, [8.0, 16.0, 8.0]);
    let [_, _, row, rows] = view(&t);
    let point = [grid.x + grid.w + 4.0, grid.y + 1.0];
    t.drag(point, point);
    assert!((view(&t)[2] - (row - rows)).abs() < 0.01);
}

#[test]
fn only_some_rows_have_names() {
    let mut t = Test::new();
    let names = |t: &Test| {
        let grid = t.grid();
        labels(t, Rect::new(grid.x - 48.0, grid.y, 48.0, grid.h))
    };
    // How many rows in sight are one of these, counted from C.
    let seen = |t: &Test, named: &[i64]| {
        let [_, _, first, rows] = view(t);
        let seen = first.floor() as i64..(first + rows).ceil() as i64;
        seen.filter(|row| named.contains(&((127 - row) % 12)))
            .count()
    };
    assert_eq!(names(&t), seen(&t, &[0, 4, 7]), "C, E and G");
    t.key(Key::Up);
    assert_eq!(names(&t), seen(&t, &[0, 4, 7]) + 1, "and the keyboard's");
    let point = t.point(60, 0, 0.5);
    let amount = [1.0, 0.1];
    t.send(Event::Zoom { point, amount });
    assert_eq!(names(&t), seen(&t, &[0]) + 1, "only C in low rows");
}

/// The rows whose names are easy to read, by where the names are.
fn bright_names(t: &Test) -> Vec<u8> {
    let grid = t.grid();
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let text = Theme::Charcoal.text();
    let names = scene.items().filter_map(|(item, clip)| match item {
        fq_gfx::Primitive::Text {
            layout,
            origin,
            color,
        } if *color == text && clip.y == grid.y && clip.x + clip.w == grid.x => {
            Some(origin[1] + layout.height() / 2.0)
        }
        _ => None,
    });
    let row = |y: f32| {
        let mut pitches = 0..128;
        pitches.find(|pitch| (t.point(*pitch, 0, 0.5)[1] - y).abs() < 1.0)
    };
    // Every C is always bright.
    let pitches = names.filter_map(row).filter(|pitch| pitch % 12 != 0);
    pitches.collect()
}

#[test]
fn the_row_under_the_pointer_has_its_name() {
    let mut t = Test::new();
    assert!(bright_names(&t).is_empty());
    let point = t.point(62, 4, 0.2);
    assert!(t.send(Event::PointerMove { point }));
    assert_eq!(bright_names(&t), [62]);
    let nearby = [point[0] + 1.0, point[1] + 3.0];
    assert!(
        !t.send(Event::PointerMove { point: nearby }),
        "the same row"
    );
    // One that already has a fainter name.
    let point = t.point(64, 4, 0.2);
    t.send(Event::PointerMove { point });
    assert_eq!(bright_names(&t), [64]);
    let grid = t.grid();
    let point = t.point(62, 4, 0.2);
    t.send(Event::PointerMove { point });
    // The bar numbers are not a row, and neither is anything outside.
    for point in [[grid.x + 50.0, grid.y - 5.0], [grid.x + 50.0, 5.0]] {
        assert!(t.send(Event::PointerMove { point }));
        assert_eq!(bright_names(&t), [0; 0], "{point:?}");
        let point = t.point(62, 4, 0.2);
        t.send(Event::PointerMove { point });
        assert_eq!(bright_names(&t), [62]);
    }
    assert!(t.send(Event::PointerLeave));
    assert!(bright_names(&t).is_empty());
    // While a note is dragged, its own row counts, even once the pointer has left the grid.
    t.click(62, 0);
    t.down(t.point(62, 0, 0.5));
    let point = t.point(65, 0, 0.5);
    t.send(Event::PointerMove { point });
    assert_eq!(bright_names(&t), [65]);
    let point = [grid.x - 200.0, point[1]];
    t.send(Event::PointerMove { point });
    assert_eq!(bright_names(&t), [65]);
    t.send(Event::PointerCancel);
    assert!(bright_names(&t).is_empty());
    // Once a key is used, the row that it is on has its name.
    t.key(Key::Right);
    assert_eq!(bright_names(&t), [62]);
}

#[test]
fn a_line_lies_under_each_c() {
    let mut t = Test::new();
    let lines = |t: &Test| {
        let grid = t.grid();
        let lines = drawn(t, Theme::Charcoal.beat_line()).into_iter();
        let lines = lines.filter(|line| line.h <= 1.0 && line.w > 100.0);
        lines
            .filter(|line| line.y >= grid.y)
            .map(|line| line.y + line.h / 2.0)
            .collect::<Vec<_>>()
    };
    for amount in [[1.0, 1.0], [1.0, 0.1], [1.0, 9.0]] {
        let point = t.point(60, 0, 0.5);
        t.send(Event::Zoom { point, amount });
        let grid = t.grid();
        let under = (0..=10).rev().map(|octave| {
            let cell = t.cell(octave * 12, 0);
            cell.y + cell.h
        });
        let inside = grid.y + 0.5..grid.y + grid.h - 0.5;
        let under: Vec<_> = under.filter(|y| inside.contains(y)).collect();
        let lines = lines(&t);
        assert_eq!(lines.len(), under.len(), "{amount:?}");
        assert!(!lines.is_empty());
        for (line, under) in lines.iter().zip(under) {
            assert!((line - under).abs() < 0.01, "{line} {under}");
        }
    }
    let mut t = Test::with_drums();
    t.resize((1280.0, 800.0));
    assert!(lines(&t).is_empty());
}

#[test]
fn thin_lines_divide_the_names_and_numbers_from_the_grid() {
    let t = Test::new();
    let roll = t.studio.tree.rect(t.studio.ids.roll);
    let grid = t.grid();
    let [panel] = drawn(&t, Theme::Charcoal.panel())
        .into_iter()
        .filter(|area| roll.intersect(*area) == *area)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one area is behind the grid")
    };
    assert_eq!([panel.x, panel.y], [grid.x, grid.y]);
    assert_eq!(
        [panel.x + panel.w, panel.y + panel.h],
        [roll.x + roll.w, roll.y + roll.h]
    );
    let lines = drawn(&t, Theme::Charcoal.field_edge());
    for line in [
        Rect::new(grid.x - 1.0, grid.y - 1.0, 1.0, panel.h + 1.0),
        Rect::new(grid.x - 1.0, grid.y - 1.0, panel.w + 1.0, 1.0),
    ] {
        assert!(lines.contains(&line), "{line:?} in {lines:?}");
    }
}

#[test]
fn only_notes_in_sight_are_drawn() {
    let mut t = zoomed();
    t.click(60, 0);
    t.click(60, 4);
    t.key(Key::Home);
    let notes = |t: &Test| {
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        let colors = [
            Theme::Charcoal.track_note(0, 100),
            Theme::Charcoal.chosen_note_at(100),
        ];
        let quads = scene.items().filter(|(item, clip)| {
            matches!(item, fq_gfx::Primitive::Quad { fill, .. } if colors.contains(fill))
                && clip.y >= t.grid().y
        });
        quads.count()
    };
    assert_eq!(notes(&t), 2);
    t.scroll([t.cell(60, 0).w * 2.0, 0.0]);
    assert_eq!(notes(&t), 1);
    t.scroll([0.0, f32::INFINITY]);
    assert_eq!(notes(&t), 0);
}

/// Plays on by this many steps at 120, and lets the screen follow.
fn play_on(t: &mut Test, steps: usize) {
    t.listen(steps * 6_000);
    t.studio.update();
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn the_view_turns_a_page_when_the_playhead_leaves_it() {
    let mut t = zoomed();
    t.key(Key::Space);
    play_on(&mut t, 7);
    assert_eq!(view(&t)[0].round(), 0.0);
    play_on(&mut t, 2);
    assert_eq!(view(&t)[0].round(), 9.0);
    play_on(&mut t, 20);
    assert_eq!(view(&t)[0].round(), 24.0, "no further than the end");
    // The loop starts again.
    play_on(&mut t, 4);
    assert_eq!(view(&t)[0].round(), 1.0);
}

#[test]
fn moving_time_by_hand_stops_following_until_the_next_play() {
    let mut t = zoomed();
    t.key(Key::Space);
    play_on(&mut t, 1);
    // Going up and down does not count.
    t.scroll([0.0, 30.0]);
    play_on(&mut t, 9);
    assert_eq!(view(&t)[0].round(), 10.0);
    t.scroll([-9999.0, 0.0]);
    play_on(&mut t, 2);
    assert_eq!(view(&t)[0].round(), 0.0);
    t.key(Key::Space);
    play_on(&mut t, 1);
    t.scroll([9999.0, 0.0]);
    t.key(Key::Space);
    play_on(&mut t, 1);
    assert!(view(&t)[0] < 2.0, "it follows again");
    let point = t.point(60, 4, 0.5);
    let amount = [1.1, 1.0];
    t.send(Event::Zoom { point, amount });
    let before = view(&t);
    play_on(&mut t, 14);
    assert_eq!(view(&t), before, "zooming stops it too");
}

#[test]
fn a_device_that_reopens_does_not_start_following_again() {
    let mut t = zoomed();
    t.key(Key::Space);
    play_on(&mut t, 10);
    t.scroll([-9999.0, 0.0]);
    t.device.0.borrow_mut().rate = Some(44_100);
    t.news(AudioEvent::SampleRateChanged(44_100));
    assert_eq!(t.studio.playhead(), None);
    play_on(&mut t, 10);
    assert!(t.studio.playhead().is_some());
    assert_eq!(view(&t)[0].round(), 0.0);
}

#[test]
fn the_view_does_not_turn_during_a_drag() {
    let mut t = zoomed();
    t.click(60, 4);
    t.key(Key::Space);
    play_on(&mut t, 1);
    let point = t.point(60, 4, 0.5);
    t.down(point);
    play_on(&mut t, 10);
    assert_eq!(view(&t)[0].round(), 0.0);
    t.send(Event::PointerUp { point });
    play_on(&mut t, 1);
    assert!(view(&t)[0] > 10.5, "it follows again");
}

#[test]
fn the_view_can_be_moved_at_any_size() {
    for size in [(1.0, 1.0), (60.0, 230.0), (300.0, 90.0), (5000.0, 4000.0)] {
        let mut t = zoomed();
        t.click(60, 0);
        t.size = Size::new(size.0, size.1);
        t.key(Key::Space);
        let rect = t.studio.tree.rect(t.studio.ids.roll);
        for at in [0.0, 0.5, 0.99] {
            let point = [rect.x + rect.w * at, rect.y + rect.h * at];
            let amount = [3.0, 0.5];
            t.send(Event::Zoom { point, amount });
            let delta = [40.0, -40.0];
            t.send(Event::Scroll { point, delta });
            t.drag(point, [point[0] + 500.0, point[1] - 500.0]);
            t.key(Key::PageDown);
            t.key(Key::End);
            t.shortcut('[');
            play_on(&mut t, 3);
            let mut scene = Scene::default();
            t.studio.paint(&mut scene);
            assert_finite(&scene, t.size);
        }
        t.shortcut('9');
    }
}

/// Run with `cargo test --release -p fq-app -- --ignored --nocapture time_of`.
#[test]
#[ignore = "it measures time"]
fn time_of_4096_notes() {
    let mut song = Song::default();
    let (id, _) = song
        .tracks()
        .flat_map(|(_, track)| track.clips())
        .next()
        .unwrap();
    for i in 0..4096 {
        let note = Note {
            pitch: (i / 32) as u8,
            start: i % 32 * TICKS_PER_SIXTEENTH,
            length: TICKS_PER_SIXTEENTH,
            velocity: 100,
        };
        let command = Command::AddNote(id, song.new_note_id(), note);
        song.apply(command).unwrap();
    }
    let mut t = Test::new();
    // High enough for every row to be in sight.
    t.size = Size::new(1728.0, 1700.0);
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let point = t.point(60, 4, 0.5);
    let amount = [1.0, 0.1];
    t.send(Event::Zoom { point, amount });
    assert!(in_sight(&t, 0, 0) && in_sight(&t, 127, 31));
    // Then with the bars for loudness.
    for expanded in [false, true] {
        t.studio.set_expanded(expanded);
        let mut scene = Scene::default();
        let mut times: Vec<_> = (0..1000)
            .map(|_| {
                let start = std::time::Instant::now();
                t.studio.layout(t.size, &mut t.text);
                scene.clear();
                t.studio.paint(&mut scene);
                start.elapsed()
            })
            .collect();
        times.sort();
        let (median, slowest) = (times[500], times[990]);
        println!("expanded {expanded}: median {median:?}, slowest 1% {slowest:?}");
    }
}

/// Run in the same way.
#[test]
#[ignore = "it measures time"]
fn time_of_pasting_1000_notes_into_3000() {
    let mut song = Song::default();
    let id = song.tracks().next().unwrap().1.clips().next().unwrap().0;
    // 125 pitches, of which each has 24 notes. The first 1,000 are copied.
    for i in 0..3000 {
        let note = Note {
            pitch: (i % 125) as u8,
            start: i / 125 * TICKS_PER_SIXTEENTH,
            length: TICKS_PER_SIXTEENTH / 2,
            velocity: 100,
        };
        let command = Command::AddNote(id, song.new_note_id(), note);
        song.apply(command).unwrap();
    }
    let mut t = Test::new();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    t.scroll([0.0, -90_000.0]);
    t.send(Event::PointerDown {
        point: [t.grid().x + 1.0, t.grid().y + 1.0],
        clicks: 1,
        modifiers: shift,
    });
    // Every row and the first eight steps.
    let to = [t.point(60, 7, 0.5)[0], 90_000.0];
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    t.shortcut('c');
    let mut times: Vec<_> = (0..50)
        .map(|_| {
            // Each paste moves the keyboard on.
            t.key(Key::Home);
            (0..24).for_each(|_| t.key(Key::Right));
            let start = std::time::Instant::now();
            t.shortcut('v');
            let time = start.elapsed();
            assert_eq!(t.studio.song().notes().count(), 4000);
            t.undo();
            time
        })
        .collect();
    times.sort();
    println!("median {:?}, slowest {:?}", times[25], times[49]);
}

impl Test {
    /// Whether the device takes its time over whatever it is asked from now on.
    pub fn set_slow(&mut self, slow: bool) {
        self.studio.sound.output_mut().slow = slow;
    }
}

#[test]
fn opening_a_slow_device_is_explained_after_a_moment() {
    let mut t = Test::new();
    t.click(60, 0);
    t.studio.sound.forget_last_use();
    t.studio.update();
    let usual = t.status().to_owned();
    t.set_slow(true);
    // Showing the keys opens the device, though nothing plays.
    t.click_on(t.studio.ids.show_keys);
    let hint = t.status().to_owned();
    assert!(!hint.contains("Opening"), "it would flash: {hint}");
    match t.studio.wake() {
        Wake::After(time) => assert!(time <= Duration::from_millis(300), "{time:?}"),
        other => panic!("{other:?}"),
    }
    t.studio
        .sound
        .pretend_opening_for(Duration::from_millis(300));
    assert!(t.studio.update());
    assert_eq!(t.status(), "Opening the sound device…");
    // Otherwise the next thing to do is to show the button's help.
    t.rest();
    assert_eq!(t.studio.wake(), Wake::After(CHECK_SOUND));
    t.set_slow(false);
    assert!(t.studio.update());
    assert_eq!(t.status(), hint);
    assert_ne!(hint, usual);
}

#[test]
fn pressing_play_on_a_slow_device_shows_stop_and_then_plays() {
    let mut t = Test::new();
    t.click(60, 0);
    t.studio.sound.forget_last_use();
    t.studio.update();
    t.set_slow(true);
    t.key(Key::Space);
    assert!(t.studio.is_playing() && t.studio.shows_playing);
    assert_eq!(t.studio.playhead(), None);
    // The loop can change meanwhile.
    t.undo();
    t.click(72, 0);
    t.set_slow(false);
    t.studio.update();
    assert!(t.listen(4_800) > 0.05);
    t.studio.update();
    assert!(t.studio.playhead().is_some());
}

#[test]
fn a_slow_device_that_fails_stops_play_and_recording() {
    let mut t = Test::new();
    t.device.0.borrow_mut().broken = true;
    t.set_slow(true);
    t.click_on(t.studio.ids.record);
    assert!(t.studio.is_playing() && t.studio.live.is_recording());
    t.set_slow(false);
    assert!(t.studio.update());
    assert!(!t.studio.is_playing() && !t.studio.live.is_recording());
    assert!(t.status().contains("No sound"), "{}", t.status());
}
