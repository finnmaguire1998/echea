//! Drops sounds that need making ready, as a person would.

use std::{f32::consts::TAU, path::PathBuf, slice::from_ref};

use fq_model::{ControlId, Zone};
use fq_ui::tree::Key;

use super::{drop_tests::write, file_tests::Folder, tests::Test, *};
use crate::label::Label;

const RATE: usize = 48_000;
/// Half a second of silence, which is to be skipped.
const LEAD: usize = RATE / 2;

/// A quiet A2 after some silence, 20 cents flat.
fn note() -> Vec<f32> {
    let hertz = 110.0 * (-0.2_f32 / 12.0).exp2();
    let mut samples = vec![0.0; LEAD];
    samples.extend((0..RATE).map(|i| {
        let turns = hertz * i as f32 / RATE as f32;
        let sum: f32 = (1..=8)
            .map(|n| (TAU * n as f32 * turns).sin() / n as f32)
            .sum();
        0.05 * (i as f32 / 480.0).min(1.0) * sum
    }));
    samples
}

/// The trimmed start and end, and the volume, own pitch and fine tune of the chosen sampler.
fn sampler(t: &Test) -> (Zone, [Option<f32>; 3]) {
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let sound = track.instrument().1;
    let set = [1, 6, 5].map(|id| sound.control(ControlId(id)));
    (track.zone().unwrap().clone(), set)
}

fn about(t: &Test) -> String {
    let [_, about] = t.studio.sound_panel.file().unwrap();
    t.studio.tree.get::<Label>(about).unwrap().text().to_owned()
}

#[test]
fn a_dropped_note_is_ready_and_can_be_had_as_it_was() {
    let folder = Folder::new();
    let mut t = folder.start();
    let before = t.studio.song().clone();
    let file = write(&folder.join("Aah.wav"), &note());
    t.drop_files(&[file]);
    t.wait_for_sounds();
    let (zone, [volume, own, fine]) = sampler(&t);
    assert!(
        (LEAD - 240..=LEAD).contains(&(zone.start as usize)),
        "{}",
        zone.start
    );
    assert_eq!((zone.loop_start, zone.loop_end), (zone.start, zone.end));
    assert!(volume.unwrap() > 3.0, "{volume:?}");
    assert_eq!(own, Some(45.0));
    assert!((19.0..=21.0).contains(&fine.unwrap()), "{fine:?}");
    assert_eq!(about(&t), "Trimmed, and tuned from A2");

    // The drop and what was done to it are one step.
    let made = t.studio.song().clone();
    t.undo();
    assert_eq!(*t.studio.song(), before);
    t.redo();
    assert_eq!(*t.studio.song(), made);
    assert_eq!(about(&t), "Trimmed, and tuned from A2");

    // By keyboard: the untouched file and its own settings.
    let button = t.studio.sound_panel.as_it_was().unwrap();
    // Tab reaches it.
    for _ in 0..200 {
        if t.focused() == Some(button) {
            break;
        }
        t.key(Key::Tab);
    }
    assert_eq!(t.focused(), Some(button));
    t.key(Key::Enter);
    let (whole, set) = sampler(&t);
    assert_eq!(whole, Zone::whole(whole.sound.clone()));
    assert_eq!(set, [None; 3]);
    assert_eq!(t.studio.sound_panel.as_it_was(), None);
    assert_eq!(about(&t), "1.5 s mono");
    t.undo();
    assert_eq!(*t.studio.song(), made);
    assert!(t.studio.sound_panel.as_it_was().is_some());
}

#[test]
fn a_replaced_sound_goes_back_to_the_settings_that_the_track_had() {
    let folder = Folder::new();
    let mut t = folder.start();
    let first = write(&folder.join("Aah.wav"), &note());
    t.drop_files(&[first]);
    t.wait_for_sounds();
    t.as_it_was();
    let device = t
        .studio
        .song()
        .track(t.studio.tracks.chosen)
        .unwrap()
        .instrument()
        .0;
    for (id, value) in [(1, -3.0), (6, 60.0)] {
        t.studio
            .apply(Command::SetControl(device, ControlId(id), Some(value)));
    }
    t.studio.history.end_step();
    t.studio.refresh();
    let second = write(&folder.join("Ooh.wav"), &note());
    let point = t.middle(t.studio.sound_panel.cards()[0]);
    t.drop_at(from_ref(&second), Some(point));
    t.wait_for_sounds();
    assert_eq!(sampler(&t).1[1], Some(45.0));
    t.as_it_was();
    assert_eq!(sampler(&t).1, [Some(-3.0), Some(60.0), None]);
}

#[test]
fn a_change_by_hand_keeps_the_offer() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Aah.wav"), &note());
    t.drop_files(&[file]);
    t.wait_for_sounds();
    let device = t
        .studio
        .song()
        .track(t.studio.tracks.chosen)
        .unwrap()
        .instrument()
        .0;
    t.studio
        .apply(Command::SetControl(device, ControlId(6), Some(50.0)));
    t.studio.history.end_step();
    t.studio.refresh();
    t.as_it_was();
    let (whole, set) = sampler(&t);
    assert_eq!(whole, Zone::whole(whole.sound.clone()));
    assert_eq!(set, [None; 3]);
}

/// A burst of noise, which has no pitch.
fn burst(seed: u32) -> Vec<f32> {
    let mut x = seed;
    (0..RATE / 4)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as f32 / u32::MAX as f32 - 0.5) * 0.3
        })
        .collect()
}

fn drop_on_card(t: &mut Test, file: PathBuf) {
    let point = t.middle(t.studio.sound_panel.cards()[0]);
    t.drop_at(&[file], Some(point));
    t.wait_for_sounds();
}

#[test]
fn undoing_a_replacement_brings_back_what_was_known_of_the_sound_before() {
    let folder = Folder::new();
    let mut t = folder.start();
    let first = write(&folder.join("Aah.wav"), &note());
    t.drop_files(&[first]);
    t.wait_for_sounds();
    drop_on_card(&mut t, write(&folder.join("Hiss.wav"), &burst(1)));
    t.undo();
    assert_eq!(about(&t), "Trimmed, and tuned from A2");
    assert!(t.studio.sound_panel.as_it_was().is_some());
    drop_on_card(&mut t, write(&folder.join("Hush.wav"), &burst(7)));
    assert_eq!(about(&t), "Trimmed. No single note found");
    let [_, own, fine] = sampler(&t).1;
    assert_eq!((own, fine), (None, None));
}

#[test]
fn a_clear_note_on_a_pad_keeps_the_pitch_of_the_pad() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let file = write(&folder.join("Aah.wav"), &note());
    t.drop_on_pad(&[file], 38);
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let mut pads = track.pads();
    let (_, pad) = pads.find(|(_, pad)| pad.info().note == 38).unwrap();
    let sound = pad.instrument().1;
    assert_eq!(sound.control(ControlId(6)), Some(38.0));
    assert_eq!(sound.control(ControlId(5)), None);
    assert!(pad.zone().unwrap().start > 0);
}

#[test]
fn a_replaced_sound_does_not_keep_the_tuning_of_the_one_before() {
    let folder = Folder::new();
    let mut t = folder.start();
    let first = write(&folder.join("Aah.wav"), &note());
    t.drop_files(&[first]);
    t.wait_for_sounds();
    drop_on_card(&mut t, write(&folder.join("Hiss.wav"), &burst(1)));
    assert_eq!(about(&t), "Trimmed. No single note found");
    let [_, own, fine] = sampler(&t).1;
    assert_eq!((own, fine), (None, None));
}

#[test]
fn a_duplicated_track_knows_what_was_done_to_its_sound() {
    let folder = Folder::new();
    let mut t = folder.start();
    let first = write(&folder.join("Aah.wav"), &note());
    t.drop_files(&[first]);
    t.wait_for_sounds();
    // Turned by hand before the copy is made, which the copy keeps too.
    let device = t
        .studio
        .song()
        .track(t.studio.tracks.chosen)
        .unwrap()
        .instrument()
        .0;
    t.studio
        .apply(Command::SetControl(device, ControlId(1), Some(-5.0)));
    t.studio.history.end_step();
    t.studio.refresh();
    t.do_it(ActionId::Track(crate::track_list::Choice::Duplicate));
    assert_eq!(about(&t), "Trimmed, and tuned from A2");
    assert!(t.studio.sound_panel.as_it_was().is_some());
    drop_on_card(&mut t, write(&folder.join("Hiss.wav"), &burst(1)));
    let [_, own, fine] = sampler(&t).1;
    assert_eq!((own, fine), (None, None));
}
