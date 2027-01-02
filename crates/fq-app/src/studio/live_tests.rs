//! Playing with letters and the on-screen keys, and recording.

use fq_devices::synth::Synth;
use fq_model::{Clip, ClipId, ClipTimes, ControlId, LoopRange, Note, NoteId, Track};
use fq_platform::audio::AudioEvent;
use fq_time::bar_start;
use fq_ui::tree::Modifiers;
use winit::keyboard::KeyCode;

use super::{
    file_tests::{Folder, two_bars},
    live::KeyChange,
    tests::Test,
    *,
};
use crate::export::HELD;
use crate::keys::Letter;
use crate::sound::fragile::BROKEN;

/// A sixteenth note at 120 beats per minute, in samples.
pub const STEP: usize = 6_000;
pub const LOOP: usize = 32 * STEP;

const SOFTNESS: ControlId = ControlId(fq_devices::controls::SOFTNESS.0);

const PLAIN: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: false,
    control: false,
};
const COMMAND: Modifiers = Modifiers {
    command: true,
    ..PLAIN
};

fn place(letter: char) -> KeyCode {
    match letter {
        'a' => KeyCode::KeyA,
        's' => KeyCode::KeyS,
        'c' => KeyCode::KeyC,
        'e' => KeyCode::KeyE,
        'd' => KeyCode::KeyD,
        'q' => KeyCode::KeyQ,
        'r' => KeyCode::KeyR,
        'v' => KeyCode::KeyV,
        '5' => KeyCode::Digit5,
        '6' => KeyCode::Digit6,
        '1' => KeyCode::Digit1,
        '2' => KeyCode::Digit2,
        '3' => KeyCode::Digit3,
        '4' => KeyCode::Digit4,
        'f' => KeyCode::KeyF,
        'g' => KeyCode::KeyG,
        'h' => KeyCode::KeyH,
        'j' => KeyCode::KeyJ,
        'k' => KeyCode::KeyK,
        'u' => KeyCode::KeyU,
        'w' => KeyCode::KeyW,
        'x' => KeyCode::KeyX,
        'z' => KeyCode::KeyZ,
        ';' => KeyCode::Semicolon,
        _ => panic!("add {letter}"),
    }
}

impl Test {
    /// What the window does when a letter goes down.
    fn letter_down(&mut self, letter: char, modifiers: Modifiers, repeat: bool) {
        self.send(Event::KeyDown {
            key: Key::Character(letter),
            modifiers,
            repeat,
        });
        if !modifiers.command {
            self.send(Event::Text(letter.into()));
        }
        self.studio.key_changed(KeyChange {
            letter: Letter::at(place(letter)),
            down: true,
            repeat,
            modified: modifiers.command || modifiers.word || modifiers.control,
        });
    }

    pub fn play(&mut self, letter: char) {
        self.letter_down(letter, PLAIN, false);
    }

    pub fn lift(&mut self, letter: char) {
        self.studio.key_changed(KeyChange {
            letter: Letter::at(place(letter)),
            down: false,
            repeat: false,
            modified: false,
        });
    }

    /// With the keys showing.
    pub fn with_keys() -> Self {
        let mut t = Self::new();
        t.command_shift_k();
        t
    }

    /// Plays on for this many samples, and lets the studio follow.
    pub fn wait(&mut self, samples: usize) {
        // The studio follows about as often as this in the app.
        for left in (0..samples).step_by(4_096).map(|done| samples - done) {
            self.listen(left.min(4_096));
            self.studio.update();
        }
    }

    /// Plays a letter for one step, and waits for another.
    pub fn tap(&mut self, letter: char) {
        self.play(letter);
        self.wait(STEP);
        self.lift(letter);
        self.wait(STEP);
    }

    pub fn held(&self) -> Vec<u8> {
        let lit = self.studio.live.lit();
        (0..128).filter(|pitch| lit & (1 << pitch) != 0).collect()
    }

    /// Whether nothing sounds once every note has faded.
    pub fn is_silent(&mut self) -> bool {
        self.wait(20_000);
        self.listen(4_800) == 0.0
    }

    pub fn all_notes(&self) -> Vec<Note> {
        self.studio.song().notes().map(|(_, note)| note).collect()
    }

    pub fn is_recording(&self) -> bool {
        self.studio.live.is_recording()
    }

    /// The middle of a white key, counted from C3.
    pub(super) fn white_key(&self, index: usize) -> [f32; 2] {
        let keys = self.studio.tree.rect(self.studio.ids.keys);
        // The arrows and their gaps take 28 points at each end.
        let x = keys.x + 28.0 + (keys.w - 56.0) * (index as f32 + 0.5) / 14.0;
        [x, keys.y + keys.h - 5.0]
    }
}

#[test]
fn letters_play_only_while_the_keys_are_showing() {
    let mut t = Test::new();
    t.play('a');
    assert!(t.held().is_empty());
    assert_eq!(t.device_starts(), 0);
    t.lift('a');
    t.click_on(t.studio.ids.show_keys);
    assert_eq!(t.device_starts(), 1, "it is open before the first note");
    assert!(t.status().starts_with("Playing C3 to B4."));
    t.play('a');
    t.play('d');
    assert_eq!(t.held(), [48, 52]);
    assert!(t.listen(4_800) > 0.05);
    // They last for as long as they are held.
    t.wait(100_000);
    assert!(t.listen(4_800) > 0.05);
    t.lift('a');
    t.lift('d');
    assert!(t.is_silent());
    t.command_shift_k();
    t.play('a');
    assert!(t.held().is_empty());
    assert_eq!(t.notes(), [], "nothing was recorded");
}

/// With the keys showing and one note in the song, at the highest tempo so that exports
/// are quick.
fn ready_to_export(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    t.command_shift_k();
    t
}

#[test]
fn choosing_where_to_export_releases_held_notes() {
    let folder = Folder::new();
    let mut t = ready_to_export(&folder);
    let ask: [fn(&mut Test); 2] = [|t| t.click_on(t.studio.ids.export), |t| t.export()];
    for ask in ask {
        t.play('a');
        assert_eq!(t.held(), [48]);
        ask(&mut t);
        let request = t.studio.next_request();
        assert!(matches!(request, Some(Request::ChoosePlace { .. })));
        assert!(t.held().is_empty());
        assert!(t.is_silent());
        t.reply(Reply::Path(None));
        t.lift('a');
    }
}

#[test]
fn a_note_held_while_recording_is_in_the_export() {
    let folder = Folder::new();
    let mut t = ready_to_export(&folder);
    t.shortcut('r');
    t.wait(STEP);
    t.play('a');
    t.wait(STEP);
    t.export();
    let request = t.studio.next_request();
    assert!(matches!(request, Some(Request::ChoosePlace { .. })));
    // The sound carries on while the user chooses.
    t.wait(STEP);
    HELD.set(true);
    t.reply(Reply::Path(Some(folder.join("Recorded.wav"))));
    HELD.set(false);
    assert!(t.studio.export.is_some());
    assert_eq!(t.all_notes().len(), 2);
    // The file has what the song had when it started, and not what comes later.
    t.shortcut('r');
    t.wait(STEP);
    t.finish();
    t.key(Key::Space);
    t.export();
    t.export_to(folder.join("Stopped.wav"));
    t.finish();
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    assert!(read("Recorded.wav") == read("Stopped.wav"));
}

#[test]
fn an_export_is_the_same_while_keys_are_played_and_recorded() {
    let folder = Folder::new();
    let mut t = ready_to_export(&folder);
    t.export();
    t.export_to(folder.join("Quiet.wav"));
    t.finish();

    t.export();
    t.export_to(folder.join("Played.wav"));
    t.tap('a');
    t.finish();

    t.shortcut('r');
    t.wait(STEP);
    t.export();
    t.export_to(folder.join("While recording.wav"));
    t.tap('s');
    t.tap('d');
    t.finish();
    assert!(t.is_recording(), "exporting does not stop it");
    assert_eq!(t.all_notes().len(), 3);
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    assert!(read("Quiet.wav") == read("Played.wav"));
    assert!(read("Quiet.wav") == read("While recording.wav"));
}

#[test]
fn the_progress_of_an_export_comes_before_the_hints() {
    let folder = Folder::new();
    let mut t = ready_to_export(&folder);
    assert!(t.status().starts_with("Playing C3 to B4."));
    t.export();
    t.export_to(folder.join("Tune.wav"));
    assert!(t.status().starts_with("Exporting: "), "{}", t.status());
    t.finish();
    assert!(t.status().starts_with("Exported. "), "{}", t.status());
    t.studio.exported.as_mut().unwrap().1 = Instant::now();
    t.studio.update();
    assert!(t.status().starts_with("Playing C3 to B4."));
}

/// The keys play the instrument that the song has, not one of their own.
#[test]
fn a_letter_sounds_the_same_as_that_note_in_a_song() {
    let mut t = Test::with_keys();
    t.play('a');
    let live = t.device.record(STEP);

    let mut song = Song::default();
    let note = Note {
        pitch: 48,
        start: 0,
        length: song.loop_length(),
        velocity: 100,
    };
    let add = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
    song.apply(add).unwrap();
    let synth = |_, _: &_| Box::new(Synth::new()) as _;
    let offline = fq_compiler::render_offline(
        &song,
        &fq_compiler::Sounds::default(),
        0,
        synth,
        48_000,
        256,
        STEP,
    )
    .unwrap();
    assert!(live.0.iter().any(|sample| *sample != 0.0));
    assert!(live == offline);
}

/// The sound of the song's first second.
pub(super) fn offline(song: &Song) -> (Vec<f32>, Vec<f32>) {
    fq_compiler::render_offline(
        song,
        &fq_compiler::Sounds::default(),
        0,
        |_, _| Box::new(Synth::new()),
        48_000,
        256,
        48_000,
    )
    .unwrap()
}

/// Waits until nothing can be heard, such as the note that a changed sound plays.
fn hush(t: &mut Test) {
    while t.listen(4_800) > 0.0 {}
}

#[test]
fn letters_play_the_sound_that_the_song_has_been_given() {
    let mut t = Test::with_keys();
    t.show_sound_tab();
    let listen = |t: &mut Test| {
        hush(t);
        t.play('a');
        let live = t.device.record(48_000);
        t.lift('a');
        hush(t);
        let mut song = t.studio.song().clone();
        let note = Note {
            pitch: 48,
            start: 0,
            length: song.loop_length(),
            velocity: 100,
        };
        let add = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
        song.apply(add).unwrap();
        assert!(live == offline(&song));
        live
    };
    let plain = listen(&mut t);
    // The device is already open, so it must follow every change.
    t.choose_preset(1);
    let preset = listen(&mut t);
    assert!(preset != plain);
    t.turn(t.dial(SOFTNESS), 40.0);
    let bright = listen(&mut t);
    assert!(bright != preset);
    t.undo();
    assert!(listen(&mut t) == preset);
    t.undo();
    assert!(listen(&mut t) == plain);
    assert_eq!(t.device_starts(), 1);
}

#[test]
fn turning_a_dial_changes_a_note_that_is_held() {
    let play = |turn: bool| {
        let mut t = Test::with_keys();
        t.show_sound_tab();
        t.play('a');
        t.listen(4_800);
        if turn {
            t.turn(t.dial(SOFTNESS), 60.0);
        }
        assert_eq!(t.held(), [48]);
        t.device.record(4_800)
    };
    assert!(play(true) != play(false));
}

#[test]
fn recording_uses_and_keeps_the_songs_own_sound() {
    let record = |shaped: bool| {
        let mut t = Test::with_keys();
        t.show_sound_tab();
        if shaped {
            t.choose_preset(1);
            t.turn(t.dial(SOFTNESS), 40.0);
        }
        hush(&mut t);
        let sound = t.sound().clone();
        t.shortcut('r');
        t.wait(STEP);
        t.play('a');
        let live = t.device.record(STEP);
        t.lift('a');
        t.wait(STEP);
        t.shortcut('r');
        t.wait(STEP);
        assert_eq!(t.all_notes().len(), 1);
        assert_eq!(*t.sound(), sound, "recording changed the sound");
        // What was recorded plays back with the same sound.
        t.click_on(t.studio.ids.play);
        hush(&mut t);
        t.click_on(t.studio.ids.play);
        let again = t.device.record(48_000);
        assert!(again == offline(t.studio.song()));
        // One undo takes back the notes, and leaves the sound.
        assert!(t.undo());
        assert!(t.all_notes().is_empty());
        assert_eq!(*t.sound(), sound);
        (live, again)
    };
    let (shaped, plain) = (record(true), record(false));
    assert!(shaped.0 != plain.0 && shaped.1 != plain.1);
}

#[test]
fn z_and_x_change_the_octave() {
    let mut t = Test::with_keys();
    t.play('x');
    t.play('a');
    t.play(';');
    assert_eq!(t.held(), [60, 76]);
    // The notes still end after the octave has changed.
    t.play('z');
    t.lift('a');
    t.lift(';');
    assert!(t.held().is_empty());
    t.play(';');
    assert_eq!(t.held(), [64]);
}

/// Whether each arrow beside the keys is lit, by the colour of its triangle.
fn lit_arrows(t: &Test) -> [bool; 2] {
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let keys = t.studio.tree.rect(t.studio.ids.keys);
    let marks = scene.items().filter_map(|(item, _)| match item {
        fq_gfx::Primitive::Triangle { corners, color, .. }
            if corners[0][1] > keys.y && corners[0][1] < keys.y + keys.h =>
        {
            Some((
                corners[0][0] > keys.x + 100.0,
                *color == fq_ui::look::Theme::Charcoal.on_accent(),
            ))
        }
        _ => None,
    });
    let mut lit = [false; 2];
    marks.for_each(|(up, on)| lit[usize::from(up)] |= on);
    lit
}

const DOWN: [bool; 2] = [true, false];
const UP: [bool; 2] = [false, true];
const NEITHER: [bool; 2] = [false; 2];

#[test]
fn a_letter_that_changes_the_octave_lights_its_arrow() {
    let mut t = Test::with_keys();
    assert_eq!(t.status(), "Playing C3 to B4. Z and X change the octave.");
    t.play('x');
    assert_eq!(lit_arrows(&t), UP);
    let moved = "Playing C4 to B5. Z and X change the octave.";
    assert_eq!(t.status(), moved);
    // Holding it moves no further.
    t.letter_down('x', PLAIN, true);
    assert_eq!((lit_arrows(&t), t.status()), (UP, moved));
    t.lift('x');
    assert_eq!((lit_arrows(&t), t.status()), (NEITHER, moved));
    // With both down, each counts until it comes up.
    t.play('z');
    t.play('x');
    assert_eq!(lit_arrows(&t), UP);
    t.lift('z');
    assert_eq!(lit_arrows(&t), UP);
    t.play('z');
    t.lift('z');
    assert_eq!(lit_arrows(&t), UP);
    t.lift('x');
    assert_eq!(lit_arrows(&t), NEITHER);
    // The highest keys go to G9, and then X has nothing left to do.
    for _ in 0..12 {
        t.lift('x');
        t.play('x');
    }
    assert_eq!(lit_arrows(&t), NEITHER);
    assert!(t.status().starts_with("Playing C8 to G9."));
    // A letter that is typed somewhere changes nothing.
    t.click_on(t.studio.ids.tempo);
    t.play('z');
    assert_eq!(lit_arrows(&t), NEITHER);
    assert!(t.status().starts_with("Playing C8 to G9."));
}

#[test]
fn the_arrow_goes_out_when_letters_can_no_longer_be_heard() {
    let ways: [fn(&mut Test); 4] = [
        |t| t.studio.set_window_active(false),
        // This is what the window does when Command goes down.
        |t| assert!(t.studio.release_keys(), "it draws again"),
        |t| {
            t.command_shift_k();
            t.command_shift_k();
        },
        // This opens a dialog.
        |t| {
            t.shortcut('o');
            assert!(t.studio.next_request().is_some());
        },
    ];
    for (i, way) in ways.iter().enumerate() {
        let folder = Folder::new();
        let mut t = folder.start();
        t.command_shift_k();
        t.play('x');
        assert_eq!(lit_arrows(&t), UP);
        way(&mut t);
        assert_eq!(lit_arrows(&t), NEITHER, "{i}");
        t.lift('x');
        assert_eq!(lit_arrows(&t), NEITHER, "{i}");
        assert_eq!(t.studio.keys().range(), (60, 83), "{i}");
    }
}

#[test]
fn the_status_line_follows_the_arrows() {
    let mut t = Test::with_keys();
    let keys = t.studio.tree.rect(t.studio.ids.keys);
    let point = [keys.x + 12.0, keys.y + 40.0];
    t.down(point);
    assert_eq!(lit_arrows(&t), DOWN);
    assert!(t.status().starts_with("Playing C2 to B3."));
    t.send(Event::PointerUp { point });
    assert_eq!(lit_arrows(&t), NEITHER);
}

#[test]
fn the_letters_reach_the_lowest_and_highest_octaves() {
    let mut t = Test::with_keys();
    for (octave, first) in [('z', 0), ('x', 108)] {
        t.play('a');
        (0..12).for_each(|_| t.play(octave));
        // What was held before is still held, and ends when its key comes up.
        assert_eq!(t.held().len(), 1);
        t.lift('a');
        assert!(t.held().is_empty());
        t.play('a');
        t.play(';');
        assert_eq!(t.held(), [first, first + 16]);
        t.lift('a');
        t.lift(';');
    }
    // The pointer can play the last three pitches.
    t.down(t.white_key(11));
    assert_eq!(t.held(), [127]);
    let point = t.white_key(12);
    t.send(Event::PointerMove { point });
    assert!(t.held().is_empty(), "there is no such pitch");
    t.send(Event::PointerUp { point });
    assert!(t.is_silent());
}

#[test]
fn the_arrows_beside_the_keys_change_the_octave() {
    let mut t = Test::with_keys();
    let keys = t.studio.tree.rect(t.studio.ids.keys);
    let (left, right) = (keys.x + 12.0, keys.x + keys.w - 12.0);
    let y = keys.y + keys.h / 2.0;
    for (x, pitch) in [(right, 60), (right, 72), (left, 60), (left, 48), (left, 36)] {
        t.drag([x, y], [x, y]);
        assert!(t.held().is_empty(), "an arrow plays nothing");
        t.down(t.white_key(0));
        assert_eq!(t.held(), [pitch]);
        let point = t.white_key(0);
        t.send(Event::PointerUp { point });
    }
    // Holding an arrow and sliding onto the keys plays nothing either.
    t.down([left, y]);
    let point = t.white_key(3);
    t.send(Event::PointerMove { point });
    assert!(t.held().is_empty());
    t.send(Event::PointerUp { point });
}

/// Whether the whole row of a pitch is in sight.
fn row_shows(t: &Test, pitch: u8) -> bool {
    let roll = t.studio.tree.rect(t.studio.ids.roll);
    let cell = t.cell(pitch, 0);
    cell.y >= roll.y + 19.9 && cell.y + cell.h <= roll.y + roll.h - 7.9
}

#[test]
fn a_letter_that_is_out_of_sight_scrolls_the_grid() {
    let mut t = Test::with_keys();
    // The smallest window, where even the first letter was out of sight.
    t.size = Size::new(640.0, 420.0);
    t.studio.layout(t.size, &mut t.text);
    assert!(!row_shows(&t, 48));
    let across = t.cell(60, 0).x;
    t.play('a');
    t.studio.layout(t.size, &mut t.text);
    assert!(row_shows(&t, 48));
    t.lift('a');
    // One that shows already moves nothing.
    let before = t.cell(48, 0);
    t.play('s');
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.cell(48, 0), before);
    t.lift('s');
    for (octave, pitch) in [('z', 0), ('x', 108)] {
        (0..12).for_each(|_| t.play(octave));
        assert!(!row_shows(&t, pitch), "changing the octave is not a note");
        t.play('a');
        t.studio.layout(t.size, &mut t.text);
        assert!(row_shows(&t, pitch));
        t.lift('a');
    }
    assert_eq!(t.cell(60, 0).x, across, "time stays");
    // So does the pointer on the keys.
    t.scroll([0.0, 9_000.0]);
    t.down(t.white_key(0));
    assert!(row_shows(&t, 108));
}

/// The pitches whose rows are lit in the grid. Checks that their names are too.
fn lit_rows(t: &Test) -> Vec<u8> {
    let grid = t.grid();
    let rows = super::tests::drawn(t, fq_ui::look::Theme::Charcoal.lit_row());
    let names = super::tests::drawn(t, fq_ui::look::Theme::Charcoal.accent());
    let names = names
        .iter()
        .filter(|name| name.x < grid.x && name.y >= grid.y - 20.0 && name.y < grid.y + grid.h);
    assert_eq!(names.count(), rows.len());
    let middle = |y: f32, h: f32| y + h / 2.0;
    let mut pitches: Vec<u8> = rows
        .iter()
        .map(|row| {
            let same = |pitch: &u8| {
                let cell = t.cell(*pitch, 0);
                (middle(cell.y, cell.h) - middle(row.y, row.h)).abs() < 1.0
            };
            (0..128).find(same).expect("it is the row of a pitch")
        })
        .collect();
    pitches.sort_unstable();
    pitches
}

#[test]
fn a_played_note_lights_its_row_in_the_grid() {
    let mut t = Test::with_keys();
    assert_eq!(lit_rows(&t), [0u8; 0]);
    let song = t.studio.song().clone();
    t.play('a');
    assert_eq!(lit_rows(&t), [48]);
    t.play('d');
    assert_eq!(lit_rows(&t), [48, 52]);
    t.lift('a');
    assert_eq!(lit_rows(&t), [52]);
    t.lift('d');
    assert_eq!(lit_rows(&t), [0u8; 0]);
    // The pointer too, wherever it slides.
    t.down(t.white_key(0));
    assert_eq!(lit_rows(&t), [48]);
    let point = t.white_key(1);
    t.send(Event::PointerMove { point });
    assert_eq!(lit_rows(&t), [50]);
    t.send(Event::PointerUp { point });
    assert_eq!(lit_rows(&t), [0u8; 0]);
    // It is the same while playing, and nothing is added to the song.
    t.key(Key::Space);
    t.play('a');
    t.wait(STEP);
    assert_eq!(lit_rows(&t), [48]);
    t.lift('a');
    assert_eq!(*t.studio.song(), song);
    // Notes that the song plays light nothing.
    t.shortcut('r');
    t.play('s');
    assert_eq!(lit_rows(&t), [50]);
    t.wait(STEP);
    t.lift('s');
    t.wait(LOOP);
    assert_eq!((t.notes().len(), lit_rows(&t)), (1, vec![]));
}

#[test]
fn the_lowest_and_highest_letters_light_their_rows() {
    let mut t = Test::with_keys();
    for (octave, pitch) in [('z', 0), ('x', 108)] {
        (0..12).for_each(|_| t.play(octave));
        t.play('a');
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(lit_rows(&t), [pitch]);
        t.lift('a');
        t.down(t.white_key(4));
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(lit_rows(&t), [pitch + 7]);
        let point = t.white_key(4);
        t.send(Event::PointerUp { point });
    }
}

#[test]
fn rows_go_out_when_letters_can_no_longer_be_heard() {
    let ways: [fn(&mut Test); 3] = [
        |t| t.studio.set_window_active(false),
        |t| assert!(t.studio.release_keys(), "it draws again"),
        |t| _ = t.command_shift_k(),
    ];
    for (i, way) in ways.iter().enumerate() {
        let mut t = Test::with_keys();
        t.play('a');
        assert_eq!(lit_rows(&t), [48]);
        way(&mut t);
        assert_eq!(lit_rows(&t), [0u8; 0], "{i}");
    }
}

#[test]
fn a_letter_before_the_grid_is_first_shown_is_in_sight_there() {
    let mut t = Test::with_keys();
    t.show_sound_tab();
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    (0..3).for_each(|_| t.play('z'));
    t.play('a');
    t.lift('a');
    t.studio.show_panel(NOTES, true);
    t.studio.layout(t.size, &mut t.text);
    assert!(row_shows(&t, 12));
    assert_eq!(t.cell(12, 0).h, 18.0, "rows have their usual height");
}

#[test]
fn a_note_recorded_during_a_drag_is_shown_once_it_ends() {
    let mut t = Test::with_keys();
    t.size = Size::new(640.0, 420.0);
    t.studio.layout(t.size, &mut t.text);
    (0..2).for_each(|_| t.play('z'));
    let point = record_during_a_drag_of(&mut t, 24);
    assert!(!row_shows(&t, 24), "nothing moves under the pointer");
    t.send(Event::PointerUp { point });
    assert_eq!(t.notes(), [(60, 10, 1), (24, 2, 1)]);
    assert!(row_shows(&t, 24));
}

#[test]
fn a_recorded_note_that_was_scrolled_away_is_shown() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.wait(STEP);
    t.play('a');
    t.scroll([0.0, -9_000.0]);
    assert!(!row_shows(&t, 48));
    t.lift('a');
    t.wait(STEP);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.notes().len(), 1);
    assert!(row_shows(&t, 48));
}

#[test]
fn recording_goes_back_to_following_the_playhead() {
    let mut t = Test::with_keys();
    let point = t.point(60, 0, 0.5);
    t.send(Event::Zoom {
        point,
        amount: [6.0, 1.0],
    });
    t.key(Key::Space);
    t.wait(STEP);
    // Moved by hand, so it stops following.
    t.scroll([9_000.0, 0.0]);
    t.wait(STEP);
    let left = t.studio.tree.rect(t.studio.ids.roll).x + 48.0;
    assert!(t.cell(60, 2).x < left);
    t.shortcut('r');
    t.tap('a');
    t.studio.layout(t.size, &mut t.text);
    let step = t.notes()[0].1;
    let cell = t.cell(48, step);
    assert!(cell.x + cell.w > left, "the new note shows");
}

#[test]
fn some_presses_play_nothing() {
    let mut t = Test::with_keys();
    t.letter_down('a', PLAIN, true);
    for modifiers in [
        COMMAND,
        Modifiers {
            word: true,
            ..PLAIN
        },
        Modifiers {
            control: true,
            ..PLAIN
        },
    ] {
        t.letter_down('a', modifiers, false);
    }
    assert!(t.held().is_empty());
    // The tempo takes what is typed there.
    t.play('s');
    t.click_on(t.studio.ids.tempo);
    t.play('a');
    assert_eq!(t.held(), [50]);
    t.lift('s');
    assert!(t.held().is_empty(), "a release always counts");
    assert!(t.is_silent());
}

#[test]
fn the_pointer_plays_and_slides() {
    let mut t = Test::with_keys();
    t.down(t.white_key(0));
    assert_eq!(t.held(), [48]);
    let point = t.white_key(1);
    t.send(Event::PointerMove { point });
    assert_eq!(t.held(), [50]);
    t.send(Event::PointerMove { point: [0.0, 0.0] });
    assert!(t.held().is_empty());
    let point = t.white_key(13);
    t.send(Event::PointerMove { point });
    assert_eq!(t.held(), [71]);
    t.send(Event::PointerUp { point });
    assert!(t.held().is_empty());
    assert!(t.is_silent());
}

#[test]
fn held_notes_end_when_keys_can_no_longer_be_heard() {
    let folder = std::env::temp_dir().join(format!("fq-live-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let ways: [fn(&mut Test); 6] = [
        |t| t.studio.set_window_active(false),
        // This is what the window does when Command goes down.
        |t| _ = t.studio.release_keys(),
        |t| _ = t.command_shift_k(),
        // This opens a dialog.
        |t| {
            t.shortcut('o');
            assert!(t.studio.next_request().is_some());
        },
        |t| _ = t.shortcut('n'),
        |t| _ = t.news(AudioEvent::RenderPanicked),
    ];
    for (i, way) in ways.iter().enumerate() {
        let mut t = Test::with_folder(Some(&folder));
        t.command_shift_k();
        t.play('a');
        t.down(t.white_key(4));
        assert_eq!(t.held().len(), 2);
        t.wait(1_000);
        way(&mut t);
        assert!(t.held().is_empty(), "{i}");
        assert!(t.is_silent(), "{i}");
        // The release that comes later changes nothing.
        t.lift('a');
        assert!(t.is_silent(), "{i}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_held_note_and_showing_keys_keep_the_device_open() {
    let mut t = Test::with_keys();
    let forget = |t: &mut Test| {
        t.studio.sound.forget_last_use();
        t.studio.update();
        t.studio.sound.is_open()
    };
    assert!(forget(&mut t));
    assert_eq!(t.studio.wake(), Wake::After(CHECK_SOUND));
    t.play('a');
    assert_eq!(t.studio.wake(), Wake::After(FOLLOW_PLAYING));
    assert!(forget(&mut t));
    t.lift('a');
    // Another app is in front.
    t.studio.set_window_active(false);
    assert!(!forget(&mut t));
    assert_eq!(t.studio.wake(), Wake::Never);
    t.studio.set_window_active(true);
    assert!(t.studio.sound.is_open());
    t.command_shift_k();
    assert!(!forget(&mut t));
}

#[test]
fn passes_are_recorded_and_undone_one_at_a_time() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    assert!(t.is_recording() && t.studio.is_playing());
    assert!(t.status().contains("Recording"));
    t.wait(4 * STEP);
    t.tap('a');
    t.tap('s');
    let first = t.notes();
    assert_eq!(first, [(48, 4, 1), (50, 6, 1)]);
    // Into the second pass.
    t.wait(LOOP - 8 * STEP);
    assert!(t.listen(100) >= 0.0);
    t.wait(10 * STEP - 100);
    t.tap('d');
    t.tap('a');
    assert_eq!(t.notes().len(), 4);
    t.shortcut('r');
    assert!(!t.is_recording() && t.studio.is_playing(), "it plays on");
    t.tap('k');
    assert_eq!(t.notes().len(), 4, "this was only played");
    t.key(Key::Space);
    assert!(t.undo());
    assert_eq!(t.notes(), first);
    assert!(t.undo());
    assert_eq!(t.notes(), []);
    assert!(!t.undo());
    assert!(t.redo() && t.redo());
    assert_eq!(t.notes().len(), 4);
}

#[test]
fn recording_adds_to_the_track_that_is_shown() {
    let mut t = Test::with_keys();
    let song = t.studio.song();
    let clip = song.new_clip_id();
    let track = Track::new(song.new_track_info(), song.new_device_id());
    let track = Box::new(track.with_clip(clip, two_bars()));
    let add = Command::AddTrack(song.new_track_id(), 0, track);
    t.studio.history.apply(add).unwrap();
    // The hidden track is full of the pitch that is played.
    let hidden = Note {
        pitch: 48,
        start: 0,
        length: t.studio.song().loop_length(),
        velocity: 100,
    };
    let id = t.studio.song().new_note_id();
    let add = Command::AddNote(ClipId::new(0), id, hidden);
    t.studio.history.apply(add).unwrap();
    t.studio.history.end_step();
    t.studio.choose_place(0, &mut t.text);
    let before = t.studio.song().clone();

    t.shortcut('r');
    t.wait(4 * STEP);
    t.tap('a');
    t.key(Key::Space);
    let recorded = t.studio.song().clip(clip).unwrap().notes().count();
    assert_eq!(recorded, 1);
    assert_eq!(t.studio.song().note(id), Some(hidden));
    // It is heard, and undo takes away only that.
    t.wait(20_000);
    t.key(Key::Space);
    t.listen(4 * STEP);
    assert!(t.listen(STEP) > 0.05);
    t.key(Key::Space);
    assert!(t.undo());
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn shortcuts_for_keys_and_the_grid_work_together() {
    let mut t = Test::new();
    // The grid has the keyboard, so it hears about every shortcut first.
    t.click(60, 0);
    assert!(t.undo());
    let wide = |t: &Test| t.cell(60, 0).w;
    let before = wide(&t);
    t.command_shift_k();
    t.tap('d');
    assert!(t.is_silent());
    t.shortcut(']');
    assert!(wide(&t) > before);
    t.shortcut('r');
    assert!(t.is_recording());
    t.tap('a');
    t.shortcut('[');
    t.shortcut('9');
    assert!((wide(&t) - before).abs() < 0.01);
    t.tap('s');
    let recorded = t.notes();
    assert_eq!(recorded, [(48, 0, 1), (50, 2, 1)]);
    // The arrows and Return still write notes, and letters do not.
    t.key(Key::Enter);
    assert_eq!(t.notes().len(), 3);
    t.shortcut('r');
    t.command_shift_k();
    assert!(!t.is_recording());
    t.play('a');
    assert!(t.held().is_empty());
}

#[test]
fn scrolling_and_zooming_leave_held_and_recorded_notes_alone() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.wait(4 * STEP);
    t.play('a');
    let point = t.point(60, 4, 0.5);
    for i in 0..10 {
        let amount = [[2.0, 1.0], [1.0, 0.5], [0.5, 2.0]][i % 3];
        t.send(Event::Zoom { point, amount });
        t.scroll([9.0 * i as f32, -30.0]);
        t.wait(STEP / 5);
        assert_eq!(t.held(), [48]);
    }
    assert!(t.listen(4_800) > 0.02);
    t.wait(2 * STEP - 4_800);
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.notes(), [(48, 4, 4)]);
    assert!(t.undo());
    assert_eq!(t.notes(), []);
    assert!(!t.undo(), "looking around is not an edit");
}

#[test]
fn recording_again_in_the_same_pass_is_another_step() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.tap('a');
    t.click_on(t.studio.ids.record);
    t.tap('s');
    t.click_on(t.studio.ids.record);
    t.tap('d');
    let pitches = |t: &Test| t.notes().iter().map(|note| note.0).collect::<Vec<_>>();
    assert_eq!(pitches(&t), [48, 52]);
    t.undo();
    assert_eq!(pitches(&t), [48]);
    // Stop ends both, and finishes a note that is still held.
    t.play('k');
    t.wait(STEP);
    t.key(Key::Space);
    assert!(!t.is_recording() && !t.studio.is_playing());
    t.wait(1_000);
    assert_eq!(pitches(&t), [48, 60]);
    assert_eq!(t.held(), [60], "but it still sounds");
    // Starting again begins a new step, with the same pass number.
    t.shortcut('r');
    t.wait(8 * STEP);
    t.tap('s');
    assert_eq!(pitches(&t), [48, 60, 50]);
    t.undo();
    assert_eq!(pitches(&t), [48, 60]);
}

#[test]
fn space_plays_and_stops_after_a_click_on_keys_or_record() {
    let mut t = Test::new();
    t.click_on(t.studio.ids.show_keys);
    t.key(Key::Space);
    assert!(t.studio.is_playing() && t.status().starts_with("Playing C3 to B4."));
    t.click_on(t.studio.ids.record);
    assert!(t.is_recording());
    t.key(Key::Space);
    assert!(!t.is_recording() && !t.studio.is_playing());
}

#[test]
fn the_last_note_is_added_before_the_next_shortcut() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.tap('a');
    t.shortcut('r');
    t.shortcut('r');
    t.play('s');
    t.wait(STEP);
    t.key(Key::Space);
    assert_eq!(t.studio.wake(), Wake::After(FOLLOW_PLAYING));
    // The studio has not looked again since the loop stopped.
    t.listen(1_000);
    t.undo();
    assert_eq!(t.notes(), [(48, 0, 1)], "it takes back the last note");
    assert!(t.redo());
    assert_eq!(t.notes().len(), 2);
    // The note was held for the recorder. Now nothing is.
    t.lift('s');
    assert_eq!(t.studio.wake(), Wake::After(CHECK_SOUND));
}

#[test]
fn an_undone_pass_is_not_added_to() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.tap('a');
    t.tap('s');
    t.undo();
    assert_eq!(t.notes(), []);
    t.tap('d');
    t.tap('k');
    assert_eq!(t.notes().len(), 2);
    t.undo();
    assert_eq!(t.notes(), []);
    assert!(!t.undo());
}

#[test]
fn recorded_notes_have_the_time_at_which_they_were_played() {
    // Sounds are heard this long after they are made, which is two blocks and a bit.
    const LATER: u64 = 12_345_678;
    const BEGAN: u64 = 7_000_000_000_000;
    let mut t = Test::with_keys();
    t.device.0.borrow_mut().time = BEGAN;
    let samples = |samples: u64| BEGAN + samples * 1_000_000_000 / 48_000;
    t.studio.set_input_time(BEGAN - 1);
    t.shortcut('r');
    t.wait(20_224);
    // Heard a while ago, but noticed only now.
    t.studio.set_input_time(samples(20_000) - LATER);
    t.play('a');
    t.wait(5_120);
    t.studio.set_input_time(samples(25_001) - LATER);
    t.lift('a');
    t.wait(256);
    let sample = 80_640.0 / 24_000.0;
    let late = LATER as f64 * 48_000.0 / 1e9;
    let note = t.all_notes()[0];
    let start = (20_000.0 - late) * sample;
    assert!((note.start as f64 - start).abs() <= sample, "{note:?}");
    let length = 5_001.0 * sample;
    assert!((note.length as f64 - length).abs() <= sample, "{note:?}");
    assert_eq!((note.pitch, note.velocity), (48, 100));
}

#[test]
fn a_note_that_finishes_during_a_drag_waits_for_its_end() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.wait(2 * STEP);
    t.play('a');
    t.wait(STEP);
    let tempo = t.studio.tree.rect(t.studio.ids.tempo);
    let [x, y] = [tempo.x + 10.0, tempo.y + 10.0];
    t.down([x, y]);
    t.send(Event::PointerMove {
        point: [x + 10.0, y],
    });
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.notes(), []);
    t.send(Event::PointerMove {
        point: [x + 20.0, y],
    });
    let slower = t.shown_tempo();
    assert_ne!(slower, 120.0);
    t.send(Event::PointerUp {
        point: [x + 20.0, y],
    });
    assert_eq!(t.notes().len(), 1);
    t.undo();
    assert_eq!((t.notes().len(), t.shown_tempo()), (0, slower));
    t.undo();
    assert_eq!(t.shown_tempo(), 120.0);
    assert!(!t.undo());
    // Playing with the pointer is not a drag of that kind.
    t.down(t.white_key(0));
    t.wait(STEP);
    let point = t.white_key(1);
    t.send(Event::PointerMove { point });
    t.wait(STEP);
    assert_eq!(t.notes().len(), 1);
}

#[test]
fn another_song_gets_none_of_the_old_notes() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.command_shift_k();
    t.shortcut('r');
    t.tap('a');
    t.play('s');
    t.wait(STEP);
    t.shortcut('n');
    // It asks about the song, which has a note that is not saved.
    assert!(matches!(t.studio.next_request(), Some(Request::Ask { .. })));
    assert!(t.held().is_empty());
    // The held note was finished, and belongs to the old song.
    t.wait(1_000);
    assert_eq!(t.notes().len(), 2);
    t.play('d');
    t.wait(1_000);
    // Do not save.
    t.studio.reply(Reply::Button(2), &mut t.text);
    assert_eq!(t.notes(), []);
    assert!(!t.is_recording() && !t.studio.is_playing());
    t.lift('d');
    t.wait(2 * STEP);
    assert_eq!(t.notes(), []);
    assert!(!t.undo());
    t.shortcut('r');
    t.tap('a');
    assert_eq!(t.notes().len(), 1);
}

#[test]
fn a_new_rate_or_a_fault_finishes_what_was_held() {
    for (event, carries_on) in [
        (AudioEvent::SampleRateChanged(44_100), true),
        (AudioEvent::RenderPanicked, false),
    ] {
        let mut t = Test::with_keys();
        t.shortcut('r');
        t.tap('a');
        t.play('s');
        t.wait(STEP);
        t.play('d');
        t.lift('d');
        t.listen(256);
        t.news(event.clone());
        assert_eq!(t.notes().len(), 3, "{event:?}");
        assert!(t.held().is_empty());
        assert_eq!(
            (t.is_recording(), t.studio.is_playing()),
            (carries_on, carries_on)
        );
        // This was the last pass of the old engine, not the first of the new one.
        if carries_on {
            t.wait(16 * STEP);
            t.tap('k');
            assert_eq!(t.notes().len(), 4);
            t.undo();
            assert_eq!(t.notes().len(), 3);
        }
        t.undo();
        assert_eq!(t.notes(), []);
    }
}

#[test]
fn without_a_sound_device_nothing_is_recorded() {
    let mut t = Test::new();
    t.device.0.borrow_mut().break_it();
    t.command_shift_k();
    t.shortcut('r');
    assert!(!t.is_recording() && !t.studio.is_playing());
    assert!(t.status().contains("No sound"), "{}", t.status());
    t.play('a');
    assert!(t.held().is_empty());
}

/// A clip can repeat so much that the song has no room, even with few notes.
#[test]
fn recording_stops_if_the_clip_would_repeat_too_much() {
    let mut t = Test::with_keys();
    let song = t.studio.song();
    let track = song.tracks().next().unwrap().0;
    let notes = (0..131).map(|i| {
        let note = Note {
            pitch: 100,
            start: i as i64,
            length: 1,
            velocity: 1,
        };
        (NoteId::new(i), note)
    });
    let times = ClipTimes::new(0, TICKS_PER_SIXTEENTH);
    let times = times.with_edges(0, 1_000 * TICKS_PER_SIXTEENTH).unwrap();
    let clip = Clip::new(times).with_notes(notes);
    for command in [
        Command::RemoveClip(ClipId::new(0)),
        Command::AddClip(track, ClipId::new(1), Box::new(clip)),
    ] {
        t.studio.apply(command);
    }
    t.shortcut('r');
    t.wait(8 * STEP);
    t.tap('a');
    assert!(!t.is_recording());
    assert_eq!(t.status(), live::FULL);
    t.wait(STEP);
    assert_eq!(t.status(), live::FULL, "it stays");
    assert_eq!(t.notes().len(), 131);
}

#[test]
fn a_full_song_stops_recording() {
    let mut t = Test::with_keys();
    for i in 0..Song::MOST_NOTES as i64 {
        let note = Note {
            pitch: 72 + (i % 40) as u8,
            start: i / 40 * 10,
            length: 5,
            velocity: 1,
        };
        let id = t.studio.song().new_note_id();
        let add = Command::AddNote(ClipId::new(0), id, note);
        t.studio.history.apply(add).unwrap();
    }
    t.studio.show_song();
    t.shortcut('r');
    t.wait(8 * STEP);
    t.tap('a');
    assert!(!t.is_recording());
    assert_eq!(t.status(), live::FULL);
    assert_eq!(t.notes().len(), Song::MOST_NOTES);
    t.undo();
    assert_ne!(t.status(), live::FULL);
}

#[test]
fn recorded_notes_are_kept_safe_from_a_crash() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.command_shift_k();
    t.shortcut('r');
    t.tap('a');
    assert_eq!(t.notes().len(), 1);
    // Nothing but `update` has run since the note was added.
    assert_eq!(t.studio.history.take_changes(), []);
}

/// Records a note that ends so late that the studio first hears of it in the next event.
fn record_until_the_last_moment(t: &mut Test) {
    t.command_shift_k();
    t.shortcut('r');
    t.play('a');
    t.wait(STEP);
    t.lift('a');
    t.listen(STEP);
    assert_eq!(t.notes(), [], "the studio has not looked yet");
}

#[test]
fn a_note_that_arrives_with_save_loses_nothing_after_a_crash() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_as(folder.join("Tune.echea"));
    record_until_the_last_moment(&mut t);
    t.shortcut('s');
    assert_eq!(t.notes().len(), 1);
    assert_eq!(t.title(), ("Tune".into(), true), "the note was saved");
    t.key(Key::Space);
    t.click(64, 8);
    t.click(67, 12);
    let song = t.studio.song().clone();
    assert_eq!(t.notes().len(), 3);
    folder.crash(t);
    let mut t = folder.start();
    t.press("“Tune”", "Restore");
    t.nothing_asked();
    assert_eq!(*t.studio.song(), song);
}

#[test]
fn a_note_that_arrives_with_a_failed_save_survives_a_crash() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_as(folder.join("Tune.echea"));
    // A folder is where the new file should go.
    let in_the_way = folder.join("Tune.echea/project.json.new");
    std::fs::create_dir(&in_the_way).unwrap();
    record_until_the_last_moment(&mut t);
    t.shortcut('s');
    t.press("could not be saved", "OK");
    assert_eq!(t.title(), ("Tune".into(), false));
    t.key(Key::Space);
    t.click(64, 8);
    let song = t.studio.song().clone();
    assert_eq!(t.notes().len(), 2);
    folder.crash(t);
    std::fs::remove_dir(&in_the_way).unwrap();
    let mut t = folder.start();
    t.press("“Tune”", "Restore");
    t.nothing_asked();
    assert_eq!(*t.studio.song(), song);
}

#[test]
fn a_note_that_arrives_with_the_first_save_survives_a_crash() {
    for saves in [false, true] {
        let folder = Folder::new();
        let mut t = folder.start();
        record_until_the_last_moment(&mut t);
        t.shortcut('s');
        t.choose_place(saves.then(|| folder.join("Tune.echea")));
        t.nothing_asked();
        let name = if saves { "Tune" } else { "Untitled" };
        assert_eq!(t.title(), (name.into(), saves));
        t.key(Key::Space);
        t.click(64, 8);
        let song = t.studio.song().clone();
        assert_eq!(t.notes().len(), 2);
        folder.crash(t);
        let mut t = folder.start();
        t.press(if saves { "“Tune”" } else { "unsaved" }, "Restore");
        t.nothing_asked();
        assert_eq!(*t.studio.song(), song);
    }
}

#[test]
fn nothing_sticks_after_random_use() {
    let mut random = 0x2545_F491_4F6C_DD1D_u64;
    let mut below = |limit: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random % limit
    };
    let mut t = Test::with_keys();
    let letters = ['a', 's', 'd', 'k', ';'];
    let mut most = 0;
    for _ in 0..10_000 {
        let letter = letters[below(5) as usize];
        match below(42) {
            0..12 => t.play(letter),
            12..24 => t.lift(letter),
            24 => t.play(['x', 'z'][below(2) as usize]),
            25 => t.key(Key::Space),
            26 => drop(t.shortcut('r')),
            27 => drop(t.command_shift_k()),
            28 => {
                t.studio.set_window_active(false);
                t.studio.set_window_active(true);
            }
            29 | 30 => drop(t.undo()),
            31 => t.click(48 + below(24) as u8, below(32) as i64),
            32 => t.down(t.white_key(below(14) as usize)),
            33 | 34 => drop(t.send(Event::PointerUp { point: [0.0, 0.0] })),
            35 => drop(t.studio.release_keys()),
            36 => drop(t.scroll([below(99) as f32 - 49.0, below(99) as f32 - 49.0])),
            37 => {
                let amount = [[1.5, 1.0], [0.7, 1.0], [1.0, 1.3], [1.0, 0.8]][below(4) as usize];
                let point = t.point(60, 4, 0.5);
                t.send(Event::Zoom { point, amount });
            }
            // Sometimes nothing is rendered for so long that the queue fills up.
            _ => t.wait(below(3) as usize * 700),
        }
        most = most.max(t.notes().len());
    }
    assert!(most > 10, "{most}");
    for letter in letters {
        t.lift(letter);
    }
    t.send(Event::PointerUp { point: [0.0, 0.0] });
    if t.studio.is_playing() {
        t.key(Key::Space);
    }
    assert!(t.held().is_empty());
    assert!(t.is_silent());
}

/// Records one note while the pointer moves another two steps later, but before its release.
/// Returns the pointer's last place.
fn record_during_a_drag(t: &mut Test) -> [f32; 2] {
    record_during_a_drag_of(t, 48)
}

/// As above, where `A` plays this pitch.
fn record_during_a_drag_of(t: &mut Test, pitch: u8) -> [f32; 2] {
    t.click(60, 8);
    t.shortcut('r');
    t.wait(2 * STEP);
    t.down(t.point(60, 8, 0.5));
    let point = t.point(60, 10, 0.5);
    t.send(Event::PointerMove { point });
    t.play('a');
    assert_eq!(t.held(), [pitch], "letters still play");
    t.wait(STEP);
    t.lift('a');
    t.wait(STEP);
    assert!(t.studio.roll().is_dragging());
    assert_eq!(t.notes(), [(60, 8, 1)], "both wait for the release");
    point
}

#[test]
fn letters_are_recorded_while_a_note_is_moved() {
    let mut t = Test::with_keys();
    let point = record_during_a_drag(&mut t);
    t.send(Event::PointerUp { point });
    assert_eq!(t.notes(), [(60, 10, 1), (48, 2, 1)]);
    // Each is a step of its own.
    t.undo();
    assert_eq!(t.notes(), [(60, 10, 1)]);
    t.undo();
    assert_eq!(t.notes(), [(60, 8, 1)]);
}

#[test]
fn letters_are_recorded_while_a_note_is_drawn() {
    let mut t = Test::with_keys();
    // An octave up, where the grid shows them.
    t.play('x');
    t.shortcut('r');
    t.wait(2 * STEP);
    t.down(t.point(60, 1, 0.5));
    // The new note reaches over the one that is played.
    let point = t.point(60, 6, 0.5);
    t.send(Event::PointerMove { point });
    t.tap('a');
    t.tap('d');
    assert_eq!(t.notes(), []);
    t.send(Event::PointerUp { point });
    let notes = t.notes();
    assert!(notes.contains(&(64, 4, 1)), "{notes:?}");
    let mut same = t.all_notes();
    same.retain(|note| note.pitch == 60);
    same.sort_by_key(|note| note.start);
    assert!(same.windows(2).all(|pair| pair[0].end() <= pair[1].start));
    t.undo();
    assert_eq!(t.notes(), [(60, 1, 6)], "the drawn note is as it was");
    t.undo();
    assert_eq!(t.notes(), []);
}

#[test]
fn escape_during_a_recording_only_ends_the_drag() {
    let mut t = Test::with_keys();
    let point = record_during_a_drag(&mut t);
    t.key(Key::Escape);
    assert!(!t.studio.roll().is_dragging());
    assert!(t.is_recording());
    t.send(Event::PointerUp { point });
    assert_eq!(t.notes(), [(60, 8, 1), (48, 2, 1)]);
    // Without a drag, it leaves the recording alone.
    t.key(Key::Escape);
    assert!(t.is_recording() && t.studio.is_playing());
    t.tap('d');
    assert_eq!(t.notes().len(), 3);
    t.undo();
    assert_eq!(t.notes(), [(60, 8, 1)]);
}

#[test]
fn undo_during_a_recording_only_ends_the_drag() {
    let mut t = Test::with_keys();
    let point = record_during_a_drag(&mut t);
    assert!(t.undo());
    assert!(!t.studio.roll().is_dragging());
    assert!(t.is_recording());
    assert_eq!(
        t.notes(),
        [(60, 8, 1), (48, 2, 1)],
        "nothing was taken back"
    );
    t.send(Event::PointerUp { point });
    t.undo();
    assert_eq!(t.notes(), [(60, 8, 1)]);
    t.undo();
    assert_eq!(t.notes(), []);
}

#[test]
fn a_recorded_note_keeps_its_timing_when_only_its_pitch_is_dragged() {
    let mut t = Test::with_keys();
    t.play('x');
    t.shortcut('r');
    t.wait(4 * STEP + STEP / 3);
    t.play('a');
    t.wait(2 * STEP);
    t.lift('a');
    t.wait(STEP);
    t.key(Key::Space);
    let before = t.all_notes()[0];
    assert_ne!(before.start % TICKS_PER_SIXTEENTH, 0);
    let point = t.point(62, 5, 0.5);
    t.drag(t.point(60, 5, 0.5), point);
    assert_eq!(
        t.all_notes(),
        [Note {
            pitch: 62,
            ..before
        }]
    );
}

#[test]
fn a_melody_can_be_recorded_tidied_shaped_and_saved() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.command_shift_k();
    t.shortcut('r');
    for letter in ['a', 's', 'd'] {
        t.wait(4 * STEP + 700);
        t.tap(letter);
    }
    t.shortcut('r');
    t.key(Key::Space);
    t.wait(STEP);
    let starts = |t: &Test| {
        t.all_notes()
            .iter()
            .map(|note| note.start)
            .collect::<Vec<_>>()
    };
    let line = |start: &i64| GridSize::Sixteenth.nearest(*start);
    let played = starts(&t);
    assert_eq!(played.len(), 3);
    assert!(played.iter().any(|start| line(start) != *start));
    t.shortcut('u');
    let tidy: Vec<_> = played.iter().map(line).collect();
    assert_eq!(starts(&t), tidy);
    let mut t = t.expanded();
    t.drag(t.on_bar(1, 100), t.on_bar(1, 40));
    assert_eq!(t.velocities(), [100, 40, 100]);
    let before = offline(t.studio.song());
    t.save_as(folder.join("Tune.echea"));
    t.quit();
    drop(t);
    let mut t = folder.start();
    t.open(folder.join("Tune.echea"));
    assert_eq!((starts(&t), t.velocities()), (tidy, vec![100, 40, 100]));
    assert!(offline(t.studio.song()) == before, "it sounds the same");
}

#[test]
fn recorded_notes_wait_while_loudness_is_changed() {
    let mut t = Test::with_keys();
    t.click(60, 0);
    let mut t = t.expanded();
    t.shortcut('r');
    t.wait(4 * STEP);
    t.play('a');
    t.wait(STEP);
    t.down(t.on_bar(0, 100));
    t.send(Event::PointerMove {
        point: t.on_bar(0, 60),
    });
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.velocities(), [100], "neither has changed the song yet");
    t.send(Event::PointerUp {
        point: t.on_bar(0, 60),
    });
    t.wait(STEP);
    assert_eq!(t.velocities(), [60, 100]);
}

/// With the keys showing, and only this clip in the song. `repeat` is in bars.
fn with_clip(times: ClipTimes, repeat: Option<std::ops::Range<i64>>) -> Test {
    let mut song = Song::default();
    let (track, _) = song.tracks().next().unwrap();
    let mut range = LoopRange {
        on: repeat.is_some(),
        ..song.loop_range()
    };
    if let Some(repeat) = repeat {
        range.start = bar_start(repeat.start);
        range.length = bar_start(repeat.end - repeat.start);
    }
    for command in [
        Command::ChangeClip(ClipId::new(0), track, times),
        Command::SetLoop(range),
    ] {
        song.apply(command).unwrap();
    }
    let mut t = Test::with_keys();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    // The old song's track gives back the MIDI notes first, and Play would wait for that.
    t.wait(512);
    t
}

/// The nearest sixteenth at which each note starts.
fn steps(t: &Test) -> Vec<i64> {
    let notes = t.all_notes().into_iter();
    let nearest = |note: Note| (note.start + TICKS_PER_SIXTEENTH / 2) / TICKS_PER_SIXTEENTH;
    notes.map(nearest).collect()
}

const BAR: usize = 16 * STEP;

#[test]
fn recording_lands_in_a_clip_that_starts_at_bar_5() {
    let mut t = with_clip(ClipTimes::new(bar_start(4), bar_start(2)), None);
    t.shortcut('r');
    t.wait(STEP);
    // Where there is no clip, one is added.
    t.tap('a');
    assert_eq!(steps(&t), [1]);
    t.wait(4 * BAR + STEP);
    t.tap('s');
    assert_eq!(steps(&t), [1, 4]);
    // Past the end of the song, it plays on.
    t.play('d');
    t.wait(2 * BAR);
    assert!(t.is_recording() && t.studio.is_playing());
    t.lift('d');
    t.wait(STEP);
    // A note that began in a clip is cut at its end.
    assert_eq!(steps(&t), [1, 4, 6]);
    assert_eq!(t.all_notes()[2].end(), bar_start(2));
    // Turned off past the end, playing stops at the next bar line.
    t.shortcut('r');
    assert!(t.studio.is_playing());
    t.wait(2 * BAR);
    assert!(!t.studio.is_playing());
}

/// With the keys showing, the loop off, and no clip.
fn empty_without_a_loop() -> Test {
    let mut t = with_clip(ClipTimes::new(0, bar_start(2)), None);
    let id = t.studio.tracks.clip.unwrap();
    t.studio.apply(Command::RemoveClip(id));
    t.studio.tracks.clip = None;
    t.studio.history.end_step();
    t.studio.show_song();
    t.studio.layout(t.size, &mut t.text);
    t
}

#[test]
fn sixteen_bars_can_be_recorded_into_an_empty_track_and_undone_as_one() {
    let mut t = empty_without_a_loop();
    let before = t.studio.song().clone();
    t.shortcut('r');
    for _ in 0..16 {
        t.tap('a');
        t.wait(BAR - 2 * STEP);
    }
    t.tap('s');
    assert!(t.is_recording() && t.studio.is_playing());
    let id = t.studio.tracks.clip.expect("its notes show");
    let times = t.studio.song().clip(id).unwrap().times();
    assert_eq!(times, ClipTimes::new(0, bar_start(17)));
    assert_eq!(t.all_notes().len(), 17);
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    let recorded = t.studio.song().clone();
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
    assert!(t.redo());
    assert_eq!(*t.studio.song(), recorded);
    // What is played back is what was recorded, to the end of the song.
    t.key(Key::Space);
    t.wait(15 * BAR);
    assert!(t.studio.is_playing());
}

#[test]
fn record_alone_adds_no_clip() {
    let mut t = empty_without_a_loop();
    let before = t.studio.song().clone();
    t.shortcut('r');
    t.wait(2 * BAR);
    t.shortcut('r');
    t.wait(2 * BAR);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn each_time_round_is_undone_with_the_clip_that_it_added() {
    let mut t = with_clip(ClipTimes::new(bar_start(4), bar_start(1)), Some(0..2));
    let before = t.studio.song().clone();
    t.shortcut('r');
    t.wait(STEP);
    t.tap('a');
    let first = t.studio.song().clone();
    t.wait(2 * BAR);
    t.tap('s');
    assert_eq!(t.all_notes().len(), 2);
    t.key(Key::Space);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), first);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_new_clip_does_not_take_the_panel_from_a_clip_chosen_meanwhile() {
    let mut t = with_clip(ClipTimes::new(bar_start(4), bar_start(1)), None);
    let old = Some(ClipId::new(0));
    t.shortcut('r');
    t.wait(STEP);
    t.studio.tracks.clip = old;
    t.studio.show_song();
    t.tap('a');
    assert_eq!(t.studio.tracks.clip, old);
    assert_eq!(t.all_notes().len(), 1);
}

#[test]
fn recording_lands_in_the_second_repeat_of_a_clip() {
    let times = ClipTimes {
        length: bar_start(3),
        ..ClipTimes::new(0, bar_start(1))
    };
    let mut t = with_clip(times, None);
    t.shortcut('r');
    t.wait(BAR + 3 * STEP);
    t.tap('a');
    t.wait(9 * STEP);
    // This is held into the third repeat.
    t.play('d');
    t.wait(4 * STEP);
    t.lift('d');
    t.wait(STEP);
    t.key(Key::Space);
    assert_eq!(steps(&t), [3, 14]);
    assert_eq!(t.all_notes()[1].end(), bar_start(1));
}

#[test]
fn several_passes_of_a_loop_add_to_the_same_clip() {
    // Bars 3 and 4 repeat, and the clip starts at bar 2.
    let times = ClipTimes::new(bar_start(1), bar_start(4));
    let mut t = with_clip(times, Some(2..4));
    t.shortcut('r');
    t.wait(2 * BAR + STEP);
    for letter in ['a', 's', 'd'] {
        t.tap(letter);
        t.wait(2 * BAR - 2 * STEP + 4 * STEP);
    }
    t.key(Key::Space);
    assert_eq!(steps(&t), [17, 21, 25]);
    // Each pass is one step to undo.
    for left in [2, 1, 0] {
        assert!(t.undo());
        assert_eq!(t.all_notes().len(), left);
    }
}

#[test]
fn a_fault_while_recording_keeps_what_was_recorded() {
    let mut t = Test::with_keys();
    let bad = t.studio.song().tracks().next().unwrap().0;
    t.shortcut('r');
    t.tap('a');
    t.tap('s');
    t.play('d');
    t.wait(STEP);
    BROKEN.set(Some(bad));
    t.wait(STEP);
    // The note that was held ends with the fault.
    let recorded = t.notes();
    assert_eq!(recorded.len(), 3);
    let shortest = t.all_notes().iter().map(|note| note.length).min();
    assert!(shortest >= Some(TICKS_PER_SIXTEENTH / 2), "{recorded:?}");
    assert!(t.held().is_empty());
    assert!(t.is_recording() && t.studio.is_playing());
    assert!(
        t.status()
            .contains("stopped because of a fault. To bring it back, press Stop")
    );
    t.lift('d');
    // Nothing can be played on this track now.
    t.tap('f');
    assert_eq!(t.notes(), recorded);

    BROKEN.set(None);
    t.key(Key::Space);
    t.wait(STEP);
    assert_eq!((t.is_recording(), t.studio.is_playing()), (false, false));
    assert_eq!(t.notes(), recorded);
    assert!(t.status().contains("Press Play to bring it back."));
    // Recording again starts the sound afresh.
    t.shortcut('r');
    t.wait(8 * STEP);
    assert!(t.is_recording());
    t.tap('g');
    assert_eq!(t.notes().len(), 4);
    assert!(recorded.iter().all(|note| t.notes().contains(note)));
    assert!(!t.status().contains("fault"));
    assert_eq!(t.device_starts(), 2);
}

#[test]
fn a_fault_in_a_later_pass_ends_a_held_note_where_the_song_was() {
    // Bars 3 and 4 repeat.
    let mut t = with_clip(ClipTimes::new(0, bar_start(4)), Some(2..4));
    let bad = t.studio.song().tracks().next().unwrap().0;
    t.shortcut('r');
    t.wait(5 * BAR);
    t.play('a');
    t.wait(4 * STEP);
    BROKEN.set(Some(bad));
    // The note ends where the song is when the studio finds the fault, so it looks soon.
    t.wait(512);
    BROKEN.set(None);
    assert_eq!(steps(&t), [3 * 16]);
    let length = t.all_notes()[0].length;
    let error = (length - 4 * TICKS_PER_SIXTEENTH).abs();
    assert!(error < TICKS_PER_SIXTEENTH / 2, "{length}");
}

#[test]
fn recording_goes_on_with_another_track_after_a_fault() {
    let mut t = Test::with_keys();
    let bad = t.studio.song().tracks().next().unwrap().0;
    t.shortcut('r');
    t.tap('a');
    t.play('s');
    BROKEN.set(Some(bad));
    t.wait(STEP);
    t.lift('s');
    assert_eq!(t.all_notes().len(), 2);
    t.add_track();
    t.wait(STEP);
    t.tap('d');
    t.tap('f');
    assert!(t.is_recording());
    assert_eq!(t.all_notes().len(), 4);
    let (_, clip) = t.studio.song().first_clip(bad).unwrap();
    assert_eq!(clip.notes().count(), 2);
    assert_eq!(t.device_starts(), 1);
    BROKEN.set(None);
}

#[test]
fn a_song_full_of_clips_stops_recording_and_says_so() {
    let mut t = Test::with_keys();
    let track = t.studio.song().tracks().next().unwrap().0;
    for i in 1..Song::MOST_CLIPS as u64 {
        let start = bar_start(10) + i as i64 * ClipTimes::SHORTEST;
        let times = ClipTimes::new(start, ClipTimes::SHORTEST);
        let id = t.studio.song().new_clip_id();
        let add = Command::AddClip(track, id, Box::new(Clip::new(times)));
        t.studio.history.apply(add).unwrap();
    }
    t.studio.apply(Command::RemoveClip(ClipId::new(0)));
    let id = t.studio.song().new_clip_id();
    let far = ClipTimes::new(bar_start(9), ClipTimes::SHORTEST);
    t.studio
        .apply(Command::AddClip(track, id, Box::new(Clip::new(far))));
    t.shortcut('r');
    t.wait(8 * STEP);
    t.tap('a');
    t.wait(STEP);
    assert!(!t.is_recording());
    assert_eq!(
        t.status(),
        "The song has no room for more clips, so recording stopped."
    );
}

#[test]
fn recording_from_past_the_end_of_the_song_starts_at_the_cursor() {
    let mut t = Test::with_keys();
    let before = t.studio.song().clone();
    let end = t.studio.song().end();
    t.click_ruler(6);
    assert!(bar_start(6) > end);
    t.shortcut('r');
    t.wait(STEP);
    t.tap('a');
    t.wait(STEP);
    t.shortcut('r');
    t.wait(2 * BAR);
    assert!(!t.studio.is_playing(), "it stops at the next bar line");
    let notes = t.all_notes();
    assert_eq!(notes.len(), 1);
    let track = t.studio.tracks.chosen;
    let clips = t.studio.song().track(track).unwrap().clips();
    let new = clips.map(|(_, clip)| clip.times()).last().unwrap();
    assert_eq!(new, ClipTimes::new(bar_start(6), bar_start(1)));
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

/// How loud each note of a recording is, in the order they were played.
fn recorded_velocities(t: &Test) -> Vec<u8> {
    let mut notes = t.all_notes();
    notes.sort_by_key(|note| note.start);
    notes.iter().map(|note| note.velocity).collect()
}

/// Presses 5 or 6 as many times as there are letters.
fn touch(t: &mut Test, keys: &str) {
    for key in keys.chars() {
        t.play(key);
        t.lift(key);
    }
}

#[test]
fn five_and_six_change_how_hard_the_letters_play() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    for keys in ["", "5", "55555", "6", "66666", "66", "5"] {
        touch(&mut t, keys);
        t.tap('a');
    }
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(recorded_velocities(&t), [100, 80, 20, 40, 127, 127, 107]);
}

#[test]
fn a_held_note_keeps_its_loudness() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.play('a');
    t.wait(STEP);
    touch(&mut t, "5");
    t.play('s');
    t.wait(STEP);
    t.lift('a');
    t.lift('s');
    t.wait(STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(recorded_velocities(&t), [100, 80]);
}

#[test]
fn a_softer_note_is_quieter_when_played_back() {
    let loudest = |keys: &str| {
        let mut t = Test::with_keys();
        touch(&mut t, keys);
        t.shortcut('r');
        t.tap('a');
        t.shortcut('r');
        t.wait(STEP);
        let (left, right) = offline(t.studio.song());
        let samples = left.iter().chain(&right);
        samples.fold(0.0_f32, |peak, s| peak.max(s.abs()))
    };
    let (soft, plain) = (loudest("5"), loudest(""));
    assert!(soft > 0.0 && soft < plain, "{soft} {plain}");
}

#[test]
fn changing_the_touch_does_not_change_the_song() {
    let mut t = Test::with_keys();
    let before = t.studio.song().clone();
    touch(&mut t, "556");
    assert_eq!(*t.studio.song(), before);
    assert!(!t.undo());
}

#[test]
fn five_and_six_do_nothing_while_text_is_typed_or_the_keys_are_hidden() {
    let mut t = Test::new();
    touch(&mut t, "5");
    t.command_shift_k();
    t.click_on(t.studio.ids.tempo);
    touch(&mut t, "565");
    assert_eq!(t.studio.keys().velocity(), 100);
}

#[test]
fn the_pointer_and_the_pads_of_a_rack_play_at_the_same_touch() {
    let mut t = Test::with_keys();
    // A click goes by its height on the key, until that is switched off.
    t.studio.keys().go_by_place(false);
    touch(&mut t, "5");
    t.shortcut('r');
    t.down(t.white_key(0));
    t.wait(STEP);
    let point = t.white_key(0);
    t.send(Event::PointerUp { point });
    t.wait(STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(recorded_velocities(&t), [80]);

    let mut t = Test::with_keys();
    // A drum rack.
    t.add_with(1);
    touch(&mut t, "5");
    t.shortcut('r');
    t.tap('z');
    t.tap('c');
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(recorded_velocities(&t), [80, 80]);
}

#[test]
fn a_rack_goes_softer_and_harder_and_a_held_pad_keeps_its_loudness() {
    let mut t = Test::with_keys();
    // A drum rack.
    t.add_with(1);
    t.shortcut('r');
    t.play('z');
    t.wait(STEP);
    touch(&mut t, "6");
    t.play('c');
    t.wait(STEP);
    t.lift('z');
    t.lift('c');
    t.wait(STEP);
    touch(&mut t, "55");
    t.tap('v');
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(recorded_velocities(&t), [100, 120, 80]);
}
