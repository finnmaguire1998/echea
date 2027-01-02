//! Moves and colours drum pads from the keyboard, as a person would.

use fq_devices::echo;
use fq_model::{Chain, Command, Effect, Pad};
use fq_ui::tree::{Event, Key, Modifiers};

use super::{tests::Test, *};
use crate::{
    actions::ActionId,
    pads::{Choice, Way},
};

const DRUMS: usize = 1;
const STEP: i64 = TICKS_PER_SIXTEENTH;
const KICK: u8 = 36;
/// Right of the kick, and empty.
const RIGHT_OF_KICK: u8 = 37;
const SNARE: u8 = 38;
/// Above the kick.
const ABOVE_KICK: u8 = 40;

/// A drum track with a few notes, and its pads in view.
fn beat() -> Test {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.add_with(DRUMS);
    t.show_sound_tab();
    for (pitch, step) in [(KICK, 0), (SNARE, 2), (KICK, 8)] {
        t.put(pitch, step * STEP, STEP);
    }
    t
}

/// Presses an arrow with Option while the keyboard is on the pad of this note.
fn option(t: &mut Test, note: u8, key: Key) {
    let pad = t.pad(note);
    t.focus(pad);
    t.send(Event::KeyDown {
        key,
        modifiers: Modifiers {
            word: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
}

fn pad_on(t: &Test, note: u8) -> Option<Pad> {
    let track = t.studio.song().track(t.studio.tracks.chosen)?;
    let mut pads = track.pads();
    let found = pads.find(|(_, pad)| pad.info().note == note);
    found.map(|(_, pad)| pad.clone())
}

fn name_on(t: &Test, note: u8) -> Option<String> {
    pad_on(t, note).map(|pad| pad.info().name.clone())
}

/// The notes of the drum track, by pitch and step.
fn notes(t: &Test) -> Vec<(u8, i64)> {
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let notes = track.clips().flat_map(|(_, clip)| clip.notes());
    let mut notes: Vec<_> = notes
        .map(|(_, note)| (note.pitch, note.start / STEP))
        .collect();
    notes.sort_unstable();
    notes
}

fn sorted(mut notes: [(u8, i64); 3]) -> [(u8, i64); 3] {
    notes.sort_unstable();
    notes
}

#[test]
fn option_and_an_arrow_move_a_pad_with_its_notes_in_one_step() {
    for size in [(640.0, 420.0), (1280.0, 800.0)] {
        for (key, to) in [(Key::Right, RIGHT_OF_KICK), (Key::Up, ABOVE_KICK)] {
            let mut t = beat();
            t.resize(size);
            let before = t.studio.song().clone();
            option(&mut t, KICK, key);
            assert_eq!(name_on(&t, to).as_deref(), Some("Kick"), "{key:?} {size:?}");
            assert_eq!(name_on(&t, KICK), None);
            assert_eq!(notes(&t), sorted([(to, 0), (SNARE, 2), (to, 8)]));
            assert_eq!(
                t.studio.tree.focused(),
                Some(t.pad(to)),
                "the keyboard goes too"
            );
            assert_eq!(t.chosen_note(), Some(to));
            t.is_one_step(&before);
        }
    }
}

#[test]
fn a_pad_swaps_with_one_that_is_there_and_both_keep_what_they_are() {
    let mut t = beat();
    let (kick, snare) = (pad_on(&t, KICK).unwrap(), pad_on(&t, SNARE).unwrap());
    let effect = t.studio.song().new_device_id();
    let add = Box::new(Effect::new(echo::ID));
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let id = track
        .pads()
        .find(|(_, pad)| pad.info().note == KICK)
        .unwrap()
        .0;
    t.studio
        .apply(Command::AddEffect(Chain::Pad(id), effect, 0, add));
    t.studio.refresh();
    let before = t.studio.song().clone();

    // The snare is two to the right of the kick.
    option(&mut t, KICK, Key::Right);
    option(&mut t, RIGHT_OF_KICK, Key::Right);
    assert_eq!(name_on(&t, SNARE).as_deref(), Some("Kick"));
    assert_eq!(name_on(&t, RIGHT_OF_KICK).as_deref(), Some("Snare"));
    assert_eq!(
        notes(&t),
        sorted([(RIGHT_OF_KICK, 2), (SNARE, 0), (SNARE, 8)])
    );
    let moved = pad_on(&t, SNARE).unwrap();
    assert_eq!(moved.instrument(), kick.instrument());
    assert_eq!(moved.effects().count(), 1);
    assert_eq!(
        pad_on(&t, RIGHT_OF_KICK).unwrap().instrument(),
        snare.instrument()
    );
    assert!(t.undo() && t.undo());
    assert_eq!(*t.studio.song(), before, "one step each");
}

#[test]
fn nothing_moves_past_the_edge_or_from_an_empty_pad() {
    let mut t = beat();
    let before = t.studio.song().clone();
    // The kick is in the bottom left corner.
    option(&mut t, KICK, Key::Left);
    option(&mut t, KICK, Key::Down);
    option(&mut t, RIGHT_OF_KICK, Key::Up);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.studio.tree.focused(), Some(t.pad(RIGHT_OF_KICK)));
}

#[test]
fn an_arrow_alone_still_only_moves_the_keyboard() {
    let mut t = beat();
    let before = t.studio.song().clone();
    let pad = t.pad(KICK);
    t.focus(pad);
    t.key(Key::Right);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.studio.tree.focused(), Some(t.pad(RIGHT_OF_KICK)));
}

#[test]
fn find_moves_the_chosen_pad() {
    for (way, name, note, to) in [
        (Way::Right, "Move the pad right", KICK, RIGHT_OF_KICK),
        (Way::Left, "Move the pad left", SNARE, RIGHT_OF_KICK),
        (Way::Up, "Move the pad up", KICK, ABOVE_KICK),
        (Way::Down, "Move the pad down", ABOVE_KICK + 2, SNARE),
    ] {
        let mut t = beat();
        // Something to move down.
        if way == Way::Down {
            option(&mut t, KICK, Key::Up);
            option(&mut t, ABOVE_KICK, Key::Right);
            option(&mut t, ABOVE_KICK + 1, Key::Right);
        }
        let action = ActionId::MovePad(way);
        assert_eq!(t.studio.name_of(action), name);
        t.tap_pad(note);
        let moved = name_on(&t, note);
        let before = t.studio.song().clone();
        assert!(t.choose_in_box(action));
        assert_eq!(name_on(&t, to), moved, "{way:?}");
        assert_eq!(t.studio.tree.focused(), Some(t.pad(to)));
        t.is_one_step(&before);
    }
}

#[test]
fn find_shows_where_a_pad_goes_when_its_pads_are_out_of_view() {
    let mut t = beat();
    t.tap_pad(KICK);
    let after = t.studio.sound_panel.board.after;
    t.click_on(after);
    assert_eq!(t.studio.sound_panel.bank(), 52);
    assert!(t.choose_in_box(ActionId::MovePad(Way::Right)));
    assert_eq!(t.studio.sound_panel.bank(), 36);
    assert_eq!(name_on(&t, RIGHT_OF_KICK).as_deref(), Some("Kick"));
}

#[test]
fn find_says_why_a_pad_cannot_move() {
    let mut t = beat();
    let action = ActionId::MovePad(Way::Left);
    let drums = t.studio.tracks.chosen;
    let synth = t.studio.song().tracks().next().unwrap().0;
    t.studio.set_chosen(synth);
    t.studio.show_song();
    assert_eq!(t.studio.refusal(action), Some("Choose a pad first."));
    t.studio.set_chosen(drums);
    t.studio.show_song();
    t.show_sound_tab();
    t.tap_pad(KICK);
    assert_eq!(t.studio.refusal(action), Some("The pad is at the edge."));
    assert_eq!(t.studio.refusal(ActionId::MovePad(Way::Right)), None);
}

#[test]
fn find_changes_the_colour_of_the_chosen_pad_in_one_step() {
    let mut t = beat();
    let action = ActionId::Pad(Choice::Color);
    assert_eq!(t.studio.name_of(action), "Change the pad's colour");
    t.tap_pad(KICK);
    let old = pad_on(&t, KICK).unwrap().info().color;
    let before = t.studio.song().clone();
    assert!(t.choose_in_box(action));
    let new = pad_on(&t, KICK).unwrap().info().color;
    assert_eq!(new, (old + 1) % fq_model::TrackInfo::COLORS);
    t.is_one_step(&before);
}
