//! "Pitch from keys": the chosen notes take the pitch of the key that is played.

use fq_model::{Command, Key as SongKey, NoteId, Scale};
use fq_ui::tree::Modifiers;

use fq_time::TICKS_PER_SIXTEENTH as S;

use super::{tests::Test, *};
use crate::piano_roll::NoteAction;

const ON: &str = "Keys now change the chosen notes";
const OPTION_SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: true,
    control: false,
};

impl Test {
    /// With the keys showing, these notes, the first `chosen` of them chosen, and the switch on.
    fn pitching(notes: &[(u8, i64, i64)], chosen: usize) -> Self {
        let mut t = Self::with_steps_of(notes);
        t.command_shift_k();
        t.choose_by_time(0..chosen);
        t.switch_pitching();
        t
    }

    /// Notes as pitch, first step and the step after it.
    fn with_steps_of(notes: &[(u8, i64, i64)]) -> Self {
        let ticks = notes
            .iter()
            .map(|&(pitch, start, end)| (pitch, start * S, end * S));
        Self::with_notes(&ticks.collect::<Vec<_>>())
    }

    /// Chooses the notes at these places in order of time.
    fn choose_by_time(&mut self, places: std::ops::Range<usize>) {
        let ids = self.ids_by_time();
        assert!(self.studio.roll().choose_these(&ids[places]));
        self.studio.refresh();
    }

    fn ids_by_time(&self) -> Vec<NoteId> {
        let mut notes: Vec<_> = self.studio.song().notes().collect();
        notes.sort_by_key(|(_, note)| (note.start, note.pitch));
        notes.into_iter().map(|(id, _)| id).collect()
    }

    fn switch_pitching(&mut self) {
        let action = ActionId::Note(NoteAction::PitchFromKeys);
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// The pitches in order of time.
    fn pitches_in_order(&self) -> Vec<u8> {
        let mut notes: Vec<_> = self.studio.song().notes().map(|(_, note)| note).collect();
        notes.sort_by_key(|note| (note.start, note.pitch));
        notes.into_iter().map(|note| note.pitch).collect()
    }

    fn strike(&mut self, letter: char) {
        self.play(letter);
        self.lift(letter);
    }
}

#[test]
fn a_chosen_note_takes_the_pitch_of_the_key_and_nothing_else_changes() {
    let mut t = Test::pitching(&[(48, 0, 2), (50, 4, 5)], 1);
    assert_eq!(t.status(), ON);
    let before = t.all_notes();
    t.strike('d');
    assert_eq!(t.pitches_in_order(), [52, 50]);
    let after = t.all_notes();
    let rest = |notes: &[fq_model::Note]| {
        let rest = notes.iter().map(|n| (n.start, n.length, n.velocity));
        rest.collect::<Vec<_>>()
    };
    assert_eq!(rest(&after), rest(&before));
}

#[test]
fn one_undo_takes_back_every_key_that_was_tried() {
    let mut t = Test::pitching(&[(48, 0, 1)], 1);
    for letter in ['a', 'd', 'g'] {
        t.strike(letter);
    }
    assert_eq!(t.pitches_in_order(), [55]);
    t.undo();
    assert_eq!(t.pitches_in_order(), [48]);
}

#[test]
fn choosing_something_else_starts_another_undo_step() {
    let mut t = Test::pitching(&[(48, 0, 1), (50, 4, 5)], 1);
    t.strike('d');
    t.choose_by_time(1..2);
    t.strike('g');
    assert_eq!(t.pitches_in_order(), [52, 55]);
    t.undo();
    assert_eq!(t.pitches_in_order(), [52, 50]);
}

#[test]
fn the_earliest_takes_the_key_and_the_others_move_as_far() {
    let mut t = Test::pitching(&[(50, 0, 1), (53, 1, 2), (57, 2, 3)], 3);
    t.strike('d');
    assert_eq!(t.pitches_in_order(), [52, 55, 59]);
    // Another key goes by where they began, so that the tune stays.
    t.strike('a');
    assert_eq!(t.pitches_in_order(), [48, 51, 55]);
}

#[test]
fn with_shift_every_chosen_note_takes_the_same_pitch() {
    let mut t = Test::pitching(&[(48, 0, 1), (51, 1, 2), (55, 2, 3)], 3);
    t.studio.set_shift(true);
    t.strike('d');
    assert_eq!(t.pitches_in_order(), [52, 52, 52]);
}

#[test]
fn no_note_of_a_chord_is_lost_with_shift() {
    let mut t = Test::pitching(&[(48, 0, 1), (52, 0, 1), (55, 0, 1)], 3);
    t.studio.set_shift(true);
    t.strike('h');
    let pitches = t.pitches_in_order();
    assert_eq!(pitches.len(), 3);
    assert!(pitches.contains(&57), "{pitches:?}");
}

#[test]
fn a_note_that_would_be_out_of_range_moves_by_octaves() {
    let mut t = Test::pitching(&[(36, 0, 1), (122, 1, 2)], 2);
    // Two octaves up, which the upper note cannot go.
    t.strike('k');
    assert_eq!(t.pitches_in_order(), [60, 122]);
}

#[test]
fn with_keep_in_key_the_notes_land_on_the_key() {
    let mut t = Test::with_steps_of(&[(48, 0, 1), (52, 1, 2)]);
    t.command_shift_k();
    t.studio
        .apply(Command::SetKey(Some(SongKey::new(0, Scale::Major))));
    t.studio.roll().set_keep_in_key(true);
    t.choose_by_time(0..2);
    t.switch_pitching();
    // D, which would take the E to F♯, and that is not in C major.
    t.strike('s');
    let pitches = t.pitches_in_order();
    assert_eq!(pitches[0], 50);
    assert!(
        pitches
            .iter()
            .all(|p| SongKey::new(0, Scale::Major).contains(*p)),
        "{pitches:?}"
    );
}

#[test]
fn shift_option_and_the_right_arrow_choose_the_next_note() {
    let mut t = Test::pitching(&[(48, 0, 1), (50, 4, 5), (52, 8, 9)], 1);
    t.strike('d');
    for letter in ['g', 'j'] {
        t.focus(t.studio.ids.roll);
        t.send(Event::KeyDown {
            key: Key::Right,
            modifiers: OPTION_SHIFT,
            repeat: false,
        });
        t.strike(letter);
    }
    assert_eq!(t.pitches_in_order(), [52, 55, 59]);
}

#[test]
fn escape_switches_it_off_and_keys_only_play() {
    let mut t = Test::pitching(&[(48, 0, 1)], 1);
    t.key(Key::Escape);
    assert_ne!(t.status(), ON);
    t.strike('d');
    assert_eq!(t.pitches_in_order(), [48]);
}

#[test]
fn a_recording_switches_it_off_and_says_so() {
    let mut t = Test::pitching(&[(48, 0, 1)], 1);
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.refresh();
    assert_eq!(
        t.status(),
        "Keys stopped changing notes, because you are recording."
    );
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.strike('d');
    assert_eq!(t.pitches_in_order()[0], 48);
}

#[test]
fn drum_tracks_have_no_pitch_from_keys() {
    let mut t = Test::with_drums();
    t.switch_pitching();
    assert_ne!(t.status(), ON);
}

#[test]
fn a_chord_name_does_not_cover_what_the_keys_do_now() {
    let mut t = Test::pitching(&[(48, 0, 1)], 1);
    t.play('a');
    t.play('d');
    let later = Instant::now() + std::time::Duration::from_millis(200);
    t.studio.follow_played_name(later);
    t.studio.refresh();
    assert_eq!(t.status(), ON);
}

#[test]
fn it_cannot_be_switched_on_while_recording() {
    let mut t = Test::with_steps_of(&[(48, 0, 1)]);
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.refresh();
    let action = ActionId::Note(NoteAction::PitchFromKeys);
    assert_eq!(t.studio.refusal(action), Some("Stop recording first."));
    t.switch_pitching();
    assert!(!t.studio.roll().pitches_from_keys());
}

#[test]
fn escape_during_a_drag_leaves_it_on() {
    let mut t = Test::pitching(&[(48, 0, 2)], 1);
    let (from, to) = (t.point(48, 0, 0.5), t.point(50, 2, 0.5));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.key(Key::Escape);
    assert!(t.studio.roll().pitches_from_keys());
}

#[test]
fn a_click_on_an_on_screen_key_gives_its_pitch_too() {
    let mut t = Test::pitching(&[(48, 0, 1)], 1);
    let keys = t.studio.tree.rect(t.studio.ids.keys);
    // The third white key, E3. The arrows and their gaps take 28 points at each end.
    let point = [
        keys.x + 28.0 + (keys.w - 56.0) * 2.5 / 14.0,
        keys.y + keys.h - 5.0,
    ];
    t.drag(point, point);
    assert_eq!(t.pitches_in_order(), [52]);
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let mut t = Test::with_steps_of(&[(48, 0, 1)]);
    t.resize((640.0, 420.0));
    t.switch_pitching();
    let status = t.studio.tree.rect(t.studio.ids.status);
    let width = t.text.layout(ON, fq_ui::look::SMALL_TEXT, None).width();
    assert!(status.x + width <= 640.0, "{status:?} {width}");
    t.click_on(t.studio.ids.note_menu);
    let (_, menu) = t.studio.tree.popup().expect("More is open");
    assert!(menu.x >= 0.0 && menu.x + menu.w <= 640.0, "{menu:?}");
    assert!(menu.y >= 0.0 && menu.y + menu.h <= 420.0, "{menu:?}");
}

#[test]
fn holding_a_note_in_the_view_gives_its_pitch_to_no_note() {
    let mut t = Test::pitching(&[(60, 0, 2), (64, 4, 6)], 2);
    let cell = t.cell(64, 4);
    let point = [cell.x + cell.w / 2.0, cell.y + cell.h / 2.0];
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers: Modifiers::default(),
    });
    assert_eq!(t.pitches_in_order(), [60, 64]);
    t.send(Event::PointerUp { point });
    assert_eq!(t.pitches_in_order(), [60, 64]);
}
