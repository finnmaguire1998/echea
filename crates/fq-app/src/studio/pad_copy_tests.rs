//! Copying a drum pad's sound to another, used as a person would.

use fq_devices::{echo, sampler};
use fq_model::{Chain, ControlId, Effect, Pad, PadId};
use fq_ui::tree::Modifiers;

use super::{
    drop_tests::{kick, write},
    file_tests::Folder,
    tests::Test,
    *,
};
use crate::{effect_row, pads::Choice};

const DRUMS: usize = 1;
const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLOSED: u8 = 42;
const OPEN: u8 = 46;
/// A note with no pad on a new drum track.
const EMPTY: u8 = 48;
const PITCH: ControlId = ControlId(1);

fn rack() -> Test {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.add_with(DRUMS);
    t.show_sound_tab();
    t
}

impl Test {
    fn model_pad(&self, note: u8) -> (PadId, Pad) {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        let mut pads = track.unwrap().pads();
        let (id, pad) = pads.find(|(_, pad)| pad.info().note == note).unwrap();
        (id, pad.clone())
    }

    fn pitch_of(&self, note: u8) -> Option<f32> {
        self.model_pad(note).1.instrument().1.control(PITCH)
    }

    fn tune(&mut self, note: u8, semitones: f32) {
        let device = self.model_pad(note).1.instrument().0;
        let set = Command::SetControl(device, PITCH, Some(semitones));
        self.studio.apply(set);
    }

    fn echo_on(&mut self, note: u8) {
        let id = self.model_pad(note).0;
        let device = self.studio.song().new_device_id();
        let echo = Box::new(Effect::new(echo::ID));
        self.studio
            .apply(Command::AddEffect(Chain::Pad(id), device, 0, echo));
    }

    fn paste_on_empty(&mut self, note: u8) {
        let point = self.middle(self.pad(note));
        self.send(Event::SecondaryDown {
            point,
            modifiers: Modifiers::default(),
        });
        // "Paste" is the last one.
        self.key(Key::End);
        self.key(Key::Enter);
    }
}

#[test]
fn copy_says_so_and_paste_on_an_empty_pad_makes_the_same_pad() {
    let mut t = rack();
    t.tune(SNARE, 5.0);
    t.echo_on(SNARE);
    let (id, snare) = t.model_pad(SNARE);
    let mut info = snare.info().clone();
    (info.volume_db, info.pan, info.color) = (-6.0, 0.5, info.color + 1);
    t.studio.apply(Command::ChangePad(id, info));
    t.pad_menu(SNARE, Choice::Copy);
    assert_eq!(t.status(), "“Snare” copied.");
    let before = t.studio.song().clone();
    t.paste_on_empty(EMPTY);

    let (old, new) = (t.model_pad(SNARE).1, t.model_pad(EMPTY).1);
    assert_eq!(new.info().name, "Snare 2");
    assert_eq!(new.kind(), old.kind());
    assert_eq!(new.instrument().1, old.instrument().1);
    assert_ne!(new.instrument().0, old.instrument().0);
    let effects = |pad: &Pad| pad.effects().map(|(_, e)| e.clone()).collect::<Vec<_>>();
    assert_eq!(effects(&new), effects(&old));
    let mix = |pad: &Pad| (pad.info().volume_db, pad.info().pan, pad.info().color);
    assert_eq!(mix(&new), mix(&old));
    assert_eq!(t.chosen_note(), Some(EMPTY));
    t.is_one_step(&before);
    // Each has settings of its own.
    t.tune(EMPTY, -3.0);
    assert_eq!(t.pitch_of(SNARE), Some(5.0));
}

#[test]
fn paste_on_a_pad_with_a_sound_keeps_its_name_colour_and_notes() {
    let mut t = rack();
    t.tune(SNARE, 5.0);
    t.put(KICK, 0, TICKS_PER_SIXTEENTH);
    t.pad_menu(SNARE, Choice::Copy);
    let (id, kick) = t.model_pad(KICK);
    let before = t.studio.song().clone();
    t.pad_menu(KICK, Choice::Paste);
    let (new_id, new) = t.model_pad(KICK);
    assert_eq!(new_id, id);
    assert_eq!(new.info(), kick.info());
    assert_eq!(new.kind(), t.model_pad(SNARE).1.kind());
    assert_eq!(t.pitch_of(KICK), Some(5.0));
    assert_eq!(t.notes().len(), 1);
    t.is_one_step(&before);
}

#[test]
fn command_c_and_v_copy_and_paste_the_pad_with_the_keyboard() {
    let mut t = rack();
    t.tap_pad(SNARE);
    t.shortcut('c');
    assert_eq!(t.status(), "“Snare” copied.");
    t.focus_by_key(t.pad(EMPTY));
    t.shortcut('v');
    assert_eq!(t.model_pad(EMPTY).1.info().name, "Snare 2");
}

#[test]
fn command_c_still_copies_the_pad_after_a_dial_of_its_card_is_turned() {
    let mut t = rack();
    t.tap_pad(SNARE);
    let volume = t.studio.sound_panel.pad_card().volume;
    t.turn(volume, 40.0);
    t.shortcut('c');
    assert_eq!(t.status(), "“Snare” copied.");
}

#[test]
fn command_c_on_a_pad_dial_reached_by_keyboard_copies_its_value() {
    let mut t = rack();
    t.tap_pad(SNARE);
    let volume = t.studio.sound_panel.pad_card().volume;
    t.focus_by_key(volume);
    t.shortcut('c');
    assert_eq!(t.status(), "0.0 dB copied.");
}

#[test]
fn option_and_a_drag_copies_the_pad_in_one_movement() {
    let mut t = rack();
    let before = t.studio.song().clone();
    let (from, to) = (t.middle(t.pad(SNARE)), t.middle(t.pad(EMPTY)));
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: Modifiers {
            word: true,
            ..Modifiers::default()
        },
    });
    t.send(Event::PointerMove { point: to });
    assert_eq!(t.status(), "Let go to copy the pad to C3.");
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.model_pad(EMPTY).1.info().name, "Snare 2");
    assert_eq!(t.model_pad(SNARE).1.info().name, "Snare");
    t.is_one_step(&before);
}

#[test]
fn what_cuts_a_pad_off_is_copied_only_within_its_track() {
    let mut t = rack();
    let closed = t.model_pad(CLOSED).0;
    t.pad_menu(OPEN, Choice::Copy);
    t.paste_on_empty(EMPTY);
    assert!(t.model_pad(EMPTY).1.info().cut_by.contains(&closed));
    t.add_with(DRUMS);
    t.show_sound_tab();
    t.paste_on_empty(EMPTY);
    assert!(t.model_pad(EMPTY).1.info().cut_by.is_empty());
    // The name is free there.
    assert_eq!(t.model_pad(EMPTY).1.info().name, "Open hat 2");
}

#[test]
fn a_limit_is_checked_first_and_said() {
    let mut t = rack();
    t.echo_on(SNARE);
    t.pad_menu(SNARE, Choice::Copy);
    // Fill the song's echoes, on the chains of the pads of new drum tracks.
    while t.studio.song().echoes_and_reverbs() < Song::MOST_ECHOES_AND_REVERBS {
        t.add_with(DRUMS);
        let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
        let pads: Vec<_> = track.pads().map(|(id, _)| id).collect();
        for pad in pads {
            loop {
                if t.studio.song().echoes_and_reverbs() >= Song::MOST_ECHOES_AND_REVERBS {
                    break;
                }
                let device = t.studio.song().new_device_id();
                let echo = Box::new(Effect::new(echo::ID));
                let add = Command::AddEffect(Chain::Pad(pad), device, 0, echo);
                if t.studio.history.apply(add).is_err() {
                    break;
                }
            }
        }
    }
    let before = t.studio.song().clone();
    let copied = t.studio.copied_pad.clone().unwrap();
    t.studio.paste_pad(&copied, EMPTY);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some(effect_row::SONG_FULL)
    );
}

#[test]
fn a_sound_file_goes_with_its_pad_into_another_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.add_with(DRUMS);
    t.show_sound_tab();
    let file = write(&folder.join("Thump.wav"), &kick());
    let point = t.middle(t.pad(EMPTY));
    t.drop_at(&[file], Some(point));
    t.wait_for_sounds();
    let (_, thump) = t.model_pad(EMPTY);
    assert_eq!(thump.kind(), sampler::ID);
    let sound = thump.zone().unwrap().sound.file.clone();
    t.pad_menu(EMPTY, Choice::Copy);

    t.shortcut('n');
    t.add_with(DRUMS);
    t.show_sound_tab();
    t.paste_on_empty(EMPTY);
    let pasted = t.model_pad(EMPTY).1;
    assert_eq!(pasted.zone(), thump.zone());
    let media = t.studio.files.media().unwrap();
    assert!(media.has(&sound));
}
