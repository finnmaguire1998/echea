//! Takes a pad out of a drum rack into a track of its own, as a person would.

use fq_devices::echo;
use fq_model::{Chain, Command, Effect, Track};
use fq_ui::{menu::MenuItem, tree::Modifiers};

use super::{drum_tests::render, file_tests::Folder, tests::Test, *};
use crate::{
    actions::ActionId,
    pads::{Choice, DrumPad},
};

const DRUMS: usize = 1;
const STEP: i64 = TICKS_PER_SIXTEENTH;
const LARGE: (f32, f32) = (1280.0, 800.0);
const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLOSED: u8 = 42;
const OPEN: u8 = 46;
const BOTH: [Choice; 2] = [Choice::MoveOut, Choice::CopyOut];

/// A drum track with a busy beat, and its pads in view.
fn beat_in(mut t: Test) -> Test {
    t.resize(LARGE);
    t.add_with(DRUMS);
    t.show_sound_tab();
    for (pitch, step) in [(KICK, 0), (SNARE, 2), (CLOSED, 3), (SNARE, 6), (KICK, 8)] {
        t.put(pitch, step * STEP, STEP);
    }
    t
}

fn beat() -> Test {
    beat_in(Test::new())
}

fn track_names(t: &Test) -> Vec<String> {
    let tracks = t.studio.song().tracks();
    tracks.map(|(_, track)| track.info().name.clone()).collect()
}

/// The notes of the track at this place, by pitch and step.
fn notes_of(t: &Test, place: usize) -> Vec<(u8, i64)> {
    let (_, track) = t.studio.song().tracks().nth(place).unwrap();
    let notes = track.clips().flat_map(|(_, clip)| clip.notes());
    let mut notes: Vec<_> = notes
        .map(|(_, note)| (note.pitch, note.start / STEP))
        .collect();
    notes.sort_unstable();
    notes
}

fn pads_of(t: &Test, place: usize) -> Vec<(u8, bool)> {
    let (_, track) = t.studio.song().tracks().nth(place).unwrap();
    let pads = track.pads();
    pads.map(|(_, pad)| (pad.info().note, pad.info().muted))
        .collect()
}

fn add_echo(t: &mut Test) {
    let effect = Box::new(Effect::new(echo::ID));
    let id = t.studio.song().new_device_id();
    let add = Command::AddEffect(Chain::Track(t.studio.tracks.chosen), id, 0, effect);
    t.studio.apply(add);
}

#[test]
fn a_pads_menu_moves_it_to_a_new_track_below_in_one_step() {
    let mut t = beat();
    let before = t.studio.song().clone();
    t.pad_menu(SNARE, Choice::MoveOut);
    assert_eq!(track_names(&t), ["Track 1", "Drums", "Snare"]);
    assert_eq!(t.chosen_track(), 2, "the new track shows");
    assert_eq!(t.chosen_note(), Some(SNARE));
    assert_eq!(pads_of(&t, 2), [(SNARE, false)]);
    assert_eq!(notes_of(&t, 2), [(SNARE, 2), (SNARE, 6)]);
    assert!(!pads_of(&t, 1).iter().any(|(note, _)| *note == SNARE));
    assert_eq!(notes_of(&t, 1), [(KICK, 0), (KICK, 8), (CLOSED, 3)]);
    assert!(!t.status().contains("cut-off") && !t.status().contains("effects"));
    t.is_one_step(&before);
}

#[test]
fn a_copy_leaves_the_old_pad_muted() {
    let mut t = beat();
    let old_notes = notes_of(&t, 1);
    let before = t.studio.song().clone();
    t.pad_menu(SNARE, Choice::CopyOut);
    assert_eq!(track_names(&t), ["Track 1", "Drums", "Snare"]);
    assert!(pads_of(&t, 1).contains(&(SNARE, true)));
    assert_eq!(notes_of(&t, 1), old_notes);
    assert_eq!(pads_of(&t, 2), [(SNARE, false)]);
    assert_eq!(notes_of(&t, 2), [(SNARE, 2), (SNARE, 6)]);
    t.is_one_step(&before);
}

#[test]
fn a_second_copy_gets_a_name_of_its_own() {
    let mut t = beat();
    t.pad_menu(SNARE, Choice::CopyOut);
    let drums = t.studio.song().tracks().nth(1).unwrap().0;
    t.studio.set_chosen(drums);
    t.studio.refresh();
    t.show_sound_tab();
    t.pad_menu(SNARE, Choice::CopyOut);
    assert_eq!(track_names(&t), ["Track 1", "Drums", "Snare 2", "Snare"]);
}

#[test]
fn the_song_sounds_the_same_after_either() {
    for choice in BOTH {
        let mut t = beat();
        // Settings of the pad and of the track, which both have to come along.
        let (id, mut info) = {
            let (_, track) = t.studio.song().tracks().nth(1).unwrap();
            let (id, pad) = track
                .pads()
                .find(|(_, pad)| pad.info().note == SNARE)
                .unwrap();
            (id, pad.info().clone())
        };
        (info.volume_db, info.pan) = (-4.0, 0.6);
        t.studio.apply(Command::ChangePad(id, info));
        let effect = t.studio.song().new_device_id();
        let new = Box::new(Effect::new(echo::ID));
        t.studio
            .apply(Command::AddEffect(Chain::Pad(id), effect, 0, new));
        let track = t.studio.tracks.chosen;
        let mut info = t.studio.song().track(track).unwrap().info().clone();
        (info.volume_db, info.pan) = (-5.0, -0.4);
        t.studio.apply(Command::ChangeTrack(track, info));
        t.studio.refresh();

        let before = render(t.studio.song(), 96_000);
        t.pad_menu(SNARE, choice);
        assert_eq!(track_names(&t).len(), 3);
        let after = render(t.studio.song(), 96_000);
        assert!(before.0.iter().any(|sample| sample.abs() > 0.05));
        let pairs = [(&before.0, &after.0), (&before.1, &after.1)];
        let most = pairs
            .into_iter()
            .flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b).abs()))
            .fold(0.0_f32, f32::max);
        // −90 dB.
        assert!(most < 3.2e-5, "{choice:?}: {most}");
    }
}

#[test]
fn the_message_says_which_links_are_gone_and_that_effects_were_copied() {
    const LINK: &str = "The new pad has no cut-off links.";
    const EFFECTS: &str = "Track effects were copied.";
    for choice in BOTH {
        // The open hat is cut off by the closed one.
        for pad in [CLOSED, OPEN] {
            let mut t = beat();
            t.pad_menu(pad, choice);
            assert_eq!(t.status(), LINK, "{choice:?} {pad}");
        }
        let mut t = beat();
        add_echo(&mut t);
        t.studio.refresh();
        t.pad_menu(SNARE, choice);
        assert_eq!(t.status(), EFFECTS);
        let (_, new) = t.studio.song().tracks().nth(2).unwrap();
        assert_eq!(new.effects().count(), 1);

        let mut t = beat();
        add_echo(&mut t);
        t.studio.refresh();
        t.pad_menu(OPEN, choice);
        assert_eq!(t.status(), format!("{LINK} {EFFECTS}"));
    }
}

#[test]
fn find_has_both() {
    for (choice, name) in [
        (Choice::MoveOut, "Move the pad to its own track"),
        (Choice::CopyOut, "Copy the pad to its own track"),
    ] {
        let mut t = beat();
        let action = ActionId::Pad(choice);
        assert_eq!(t.studio.name_of(action), name);
        let drums = t.studio.tracks.chosen;
        let synth = t.studio.song().tracks().next().unwrap().0;
        t.studio.set_chosen(synth);
        t.studio.show_song();
        assert!(
            t.studio.refusal(action).is_some(),
            "a synth track has no pads"
        );
        t.studio.set_chosen(drums);
        t.studio.show_song();
        t.show_sound_tab();
        t.tap_pad(SNARE);
        let before = t.studio.song().clone();
        assert!(t.choose_in_box(action));
        assert_eq!(track_names(&t), ["Track 1", "Drums", "Snare"]);
        t.is_one_step(&before);
    }
}

#[test]
fn a_solo_of_the_track_goes_with_the_pad() {
    let mut t = beat();
    t.studio.run(ActionId::Solo, false, &mut t.text);
    t.pad_menu(SNARE, Choice::MoveOut);
    let new = t.studio.tracks.chosen;
    assert!(t.studio.solo.contains(&new));
    assert_eq!(t.studio.solo.len(), 2);
}

#[test]
fn a_solo_of_the_pad_goes_with_its_copy() {
    let mut t = beat();
    t.pad_menu(SNARE, Choice::Solo);
    t.pad_menu(SNARE, Choice::CopyOut);
    let (_, new) = t.studio.song().tracks().nth(2).unwrap();
    let copy = new.pads().next().unwrap().0;
    // The muted pad that stays would otherwise be heard along with its copy.
    assert_eq!(t.studio.sound_panel.solo, [copy].into());
}

#[test]
fn with_16_tracks_both_are_faint_and_say_why() {
    let mut t = beat();
    let drums = t.studio.tracks.chosen;
    while t.studio.song().tracks().count() < Song::MOST_TRACKS {
        t.add_track();
    }
    t.studio.set_chosen(drums);
    t.studio.show_song();
    t.show_sound_tab();
    let pad = t.pad(SNARE);
    let items = t.studio.tree.get::<DrumPad>(pad).unwrap().listed();
    for name in ["Move to its own track", "Copy to its own track"] {
        let faint = MenuItem::new(name).shortcut("16 tracks").disabled();
        assert!(items.contains(&faint), "{name}: {items:?}");
    }
    t.tap_pad(SNARE);
    for choice in BOTH {
        let reason = t.studio.refusal(ActionId::Pad(choice));
        assert_eq!(reason, Some(crate::track_list::FULL));
    }
    let before = t.studio.song().clone();
    t.pad_menu(SNARE, Choice::MoveOut);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_whole_menu_fits_the_smallest_window() {
    let mut t = beat();
    t.resize(crate::SMALLEST_WINDOW);
    t.show_sound_tab();
    t.studio.layout(t.size, &mut t.text);
    let point = t.middle(t.pad(KICK));
    t.send(Event::SecondaryDown {
        point,
        modifiers: Modifiers::default(),
    });
    let (_, popup) = t.studio.tree.popup().expect("the menu is open");
    assert!(popup.x >= 0.0 && popup.y >= 0.0, "{popup:?}");
    assert!(popup.x + popup.w <= t.size.w, "{popup:?}");
    assert!(popup.y + popup.h <= t.size.h, "{popup:?}");
    // No row is squeezed or scrolled away.
    assert!(popup.h >= 8.0 * 26.0, "{popup:?}");
}

#[test]
fn both_are_the_same_after_saving_and_after_a_crash() {
    for choice in BOTH {
        let folder = Folder::new();
        let mut t = beat_in(folder.start());
        t.save_as(folder.join("Beat.echea"));
        t.pad_menu(SNARE, choice);
        let after = t.studio.song().clone();
        // Only the journal has the change.
        folder.crash(t);
        let mut t = folder.start();
        t.press("“Beat”", "Restore");
        assert_eq!(*t.studio.song(), after, "recovered after {choice:?}");
        t.command('s', false);
        t.quit();
        drop(t);
        let mut t = folder.start();
        t.open(folder.join("Beat.echea"));
        assert_eq!(*t.studio.song(), after, "saved after {choice:?}");
        let (_, new) = t.studio.song().tracks().nth(2).unwrap();
        assert_eq!(new.kind(), Track::RACK);
    }
}
