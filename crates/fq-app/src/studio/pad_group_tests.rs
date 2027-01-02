//! Several drum pads changed at once, used as a person would.

use fq_devices::sampler;
use fq_model::{ControlId, Pad, PadId, PadInfo};
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::{
    card::Name,
    pads::{Choice, DrumPad},
};

const DRUMS: usize = 1;
const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLAP: u8 = 39;
const CLOSED: u8 = 42;
/// The controls of a drum.
const LENGTH: u32 = 2;

const SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: false,
    control: false,
};
const COMMAND: Modifiers = Modifiers {
    shift: false,
    command: true,
    word: false,
    control: false,
};

fn rack() -> Test {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.add_with(DRUMS);
    t.show_sound_tab();
    t
}

impl Test {
    /// Clicks a pad with these keys held.
    fn click_pad_with(&mut self, note: u8, modifiers: Modifiers) {
        let point = self.middle(self.pad(note));
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers,
        });
        self.send(Event::PointerUp { point });
    }

    fn several(&mut self, notes: &[u8]) {
        self.tap_pad(notes[0]);
        for note in &notes[1..] {
            self.click_pad_with(*note, SHIFT);
        }
    }

    /// The notes of the pads that look chosen.
    fn outlined(&self) -> Vec<u8> {
        let face = |note: &u8| {
            let pad = self.studio.tree.get::<DrumPad>(self.pad(*note));
            pad.unwrap().face().chosen
        };
        (36..52).filter(face).collect()
    }

    fn card_title(&self) -> String {
        let title = self.studio.sound_panel.pad_card().title;
        self.studio.tree.get::<Name>(title).unwrap().text.clone()
    }

    fn pad_id(&self, note: u8) -> PadId {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        let mut pads = track.unwrap().pads();
        let found = pads.find(|(_, pad)| pad.info().note == note);
        found.unwrap().0
    }

    fn set_info(&mut self, note: u8, change: impl Fn(&mut PadInfo)) {
        let id = self.pad_id(note);
        let mut info = self.info(note).unwrap();
        change(&mut info);
        self.studio.apply(Command::ChangePad(id, info));
    }

    fn levels(&self, notes: &[u8]) -> Vec<f32> {
        let level = |note: &u8| self.info(*note).unwrap().volume_db;
        notes.iter().map(level).collect()
    }

    fn length_of(&self, note: u8) -> f32 {
        let pad = self.studio.song().pad(self.pad_id(note)).unwrap();
        pad.instrument()
            .1
            .control(ControlId(LENGTH))
            .unwrap_or(100.0)
    }

    /// The dials and lists of several pads that show, by their names.
    fn shared(&self) -> Vec<String> {
        let shown = self.studio.sound_panel.pad_card().shared_shown();
        shown.iter().map(|(name, _)| name.clone()).collect()
    }

    fn shared_dial(&self, name: &str) -> WidgetId {
        let shown = self.studio.sound_panel.pad_card().shared_shown();
        shown.iter().find(|(other, _)| other == name).unwrap().1
    }

    /// Drags a dial to these heights above where it was pressed, in one movement.
    fn drag_dial(&mut self, id: WidgetId, ups: &[f32]) {
        let [x, y] = self.middle(id);
        self.down([x, y]);
        let mut point = [x, y];
        for up in ups {
            point = [x, y - up];
            self.send(Event::PointerMove { point });
        }
        self.send(Event::PointerUp { point });
    }

    /// Drags a pad onto the place of another.
    fn drag_pad(&mut self, from: u8, to: u8) {
        let (from, to) = (self.middle(self.pad(from)), self.middle(self.pad(to)));
        self.drag(from, to);
    }
}

#[test]
fn shift_or_command_chooses_several_and_one_click_chooses_one() {
    let mut t = rack();
    t.tap_pad(KICK);
    t.click_pad_with(SNARE, SHIFT);
    t.click_pad_with(CLAP, COMMAND);
    assert_eq!(t.outlined(), [KICK, SNARE, CLAP]);
    assert_eq!(t.card_title(), "3 pads");
    // Again takes it out.
    t.click_pad_with(KICK, SHIFT);
    assert_eq!(t.outlined(), [SNARE, CLAP]);
    assert_eq!(t.card_title(), "2 pads");
    t.tap_pad(CLOSED);
    assert_eq!(t.outlined(), [CLOSED]);
    assert_eq!(t.card_title(), "Closed hat");
}

#[test]
fn shift_and_return_chooses_several() {
    let mut t = rack();
    t.tap_pad(KICK);
    t.focus_by_key(t.pad(SNARE));
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: SHIFT,
        repeat: false,
    });
    assert_eq!(t.outlined(), [KICK, SNARE]);
}

#[test]
fn only_one_card_shows_for_several_pads() {
    let mut t = rack();
    t.several(&[KICK, SNARE]);
    let card = t.studio.sound_panel.pad_card();
    let (name, cut_by, volume) = (card.name, card.cut_by, card.volume);
    assert!(!t.is_visible(name) && !t.is_visible(cut_by));
    assert!(t.is_visible(volume));
    // The sixth control of a kick is not one of a snare.
    assert_eq!(t.shared(), ["Pitch", "Length", "Attack", "Tone", "Dirt"]);
    t.tap_pad(KICK);
    assert!(t.is_visible(name));
    assert!(t.shared().is_empty());
}

#[test]
fn a_sampler_and_a_drum_share_no_sound_control() {
    let mut t = rack();
    let id = t.pad_id(SNARE);
    let mut pad = t.info(SNARE).unwrap();
    pad.note = 50;
    let device = t.studio.song().new_device_id();
    let new = Pad::new(pad, device).with_kind(sampler::ID);
    let track = t.studio.tracks.chosen;
    t.studio.apply(Command::RemovePad(id));
    let pad_id = t.studio.song().new_pad_id();
    t.studio
        .apply(Command::AddPad(track, pad_id, Box::new(new)));
    t.several(&[KICK, 50]);
    assert_eq!(t.card_title(), "2 pads");
    assert!(t.shared().is_empty(), "{:?}", t.shared());
}

#[test]
fn level_moves_each_by_the_same_amount_even_past_a_limit_and_back() {
    let mut t = rack();
    t.set_info(KICK, |info| info.volume_db = -2.0);
    t.set_info(SNARE, |info| info.volume_db = -12.0);
    t.several(&[SNARE, KICK]);
    let volume = t.studio.sound_panel.pad_card().volume;
    let before = t.studio.song().clone();
    t.drag_dial(volume, &[40.0]);
    let [kick, snare] = t.levels(&[KICK, SNARE])[..] else {
        panic!()
    };
    assert!(snare > -12.0);
    assert!(
        (kick - (snare + 10.0)).abs() < 1e-4 || kick == 6.0,
        "{kick} {snare}"
    );
    t.is_one_step(&before);
    // Far past the top, where the kick stops, and back to the same movement.
    assert!(t.undo());
    t.drag_dial(volume, &[400.0, 40.0]);
    assert_eq!(t.levels(&[KICK, SNARE]), [kick, snare]);
}

#[test]
fn a_dial_that_all_have_moves_each_by_the_same_share_of_its_range() {
    let mut t = rack();
    let id = t.pad_id(SNARE);
    let device = t.studio.song().pad(id).unwrap().instrument().0;
    t.studio
        .apply(Command::SetControl(device, ControlId(LENGTH), Some(200.0)));
    t.several(&[KICK, SNARE]);
    let before = t.studio.song().clone();
    t.drag_dial(t.shared_dial("Length"), &[30.0]);
    // Its range goes by shares, so both are multiplied by the same.
    let (kick, snare) = (t.length_of(KICK), t.length_of(SNARE));
    assert!(snare > 200.0);
    assert!((snare / kick - 2.0).abs() < 0.05, "{kick} {snare}");
    t.is_one_step(&before);
}

#[test]
fn a_drag_that_comes_back_leaves_no_step() {
    let mut t = rack();
    t.several(&[KICK, SNARE]);
    let volume = t.studio.sound_panel.pad_card().volume;
    let before = t.studio.song().clone();
    t.drag_dial(volume, &[40.0, 0.0]);
    assert_eq!(*t.studio.song(), before);
    // The step before it is adding the track.
    assert!(t.undo());
    assert_ne!(t.studio.song().tracks().count(), before.tracks().count());
}

#[test]
fn mute_colour_and_remove_change_all_of_them() {
    let mut t = rack();
    t.set_info(SNARE, |info| info.muted = true);
    t.several(&[SNARE, KICK]);
    let muted = |t: &Test| [KICK, SNARE].map(|note| t.info(note).unwrap().muted);

    let mute = t.studio.sound_panel.pad_card().mute[0];
    let before = t.studio.song().clone();
    t.click_on(mute);
    assert_eq!(muted(&t), [true, true]);
    t.is_one_step(&before);

    t.pad_menu(KICK, Choice::Mute);
    assert_eq!(muted(&t), [false, false]);

    let color = t.info(KICK).unwrap().color;
    let before = t.studio.song().clone();
    t.pad_menu(KICK, Choice::Color);
    let colors = [KICK, SNARE].map(|note| t.info(note).unwrap().color);
    assert_eq!(colors, [(color + 1) % fq_model::TrackInfo::COLORS; 2]);
    t.is_one_step(&before);

    let before = t.studio.song().clone();
    t.pad_menu(SNARE, Choice::Remove);
    assert_eq!(t.notes_with_pads(), [39, 42, 45, 46]);
    t.is_one_step(&before);
}

#[test]
fn the_menu_of_a_pad_that_is_not_chosen_acts_on_it_alone() {
    let mut t = rack();
    t.several(&[SNARE, KICK]);
    t.pad_menu(CLAP, Choice::Mute);
    let muted = [KICK, SNARE, CLAP].map(|note| t.info(note).unwrap().muted);
    assert_eq!(muted, [false, false, true]);
}

#[test]
fn dragging_one_of_them_moves_all_of_them_and_their_notes() {
    let mut t = rack();
    t.put(KICK, 0, TICKS_PER_SIXTEENTH);
    t.put(CLAP, 0, TICKS_PER_SIXTEENTH);
    let (kick, snare, clap) = (t.pad_id(KICK), t.pad_id(SNARE), t.pad_id(CLAP));
    t.several(&[KICK, SNARE]);
    let before = t.studio.song().clone();
    // One to the right, so the snare goes where the clap is.
    t.drag_pad(KICK, 37);
    let note = |t: &Test, id| t.studio.song().pad(id).unwrap().info().note;
    assert_eq!([note(&t, kick), note(&t, snare)], [37, 39]);
    // The clap takes a place that they left.
    assert_eq!(note(&t, clap), 38);
    let mut pitches: Vec<_> = t.notes().iter().map(|note| note.0).collect();
    pitches.sort_unstable();
    assert_eq!(pitches, [37, 38]);
    assert_eq!(t.outlined(), [37, 39]);
    t.is_one_step(&before);
}

#[test]
fn option_and_an_arrow_moves_all_of_them() {
    let mut t = rack();
    t.several(&[SNARE, KICK]);
    t.focus_by_key(t.pad(KICK));
    t.send(Event::KeyDown {
        key: Key::Up,
        modifiers: Modifiers {
            word: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    assert_eq!(t.outlined(), [40, 42]);
    assert_eq!(t.card_title(), "2 pads");
}

#[test]
fn everything_for_several_is_whole_in_the_smallest_window() {
    let mut t = rack();
    t.resize(crate::SMALLEST_WINDOW);
    t.several(&[KICK, SNARE]);
    let card = t.studio.sound_panel.pad_card();
    let (mute, volume, pan) = (card.mute[0], card.volume, card.pan);
    let window = crate::SMALLEST_WINDOW;
    for id in [mute, volume, pan] {
        let area = t.studio.tree.rect(id);
        assert!(area.w > 0.0 && area.h > 0.0);
        assert!(
            area.x + area.w <= window.0 && area.y + area.h <= window.1,
            "{area:?}"
        );
    }
}

#[test]
fn the_action_that_solos_several_is_named_for_all_of_them() {
    let mut t = rack();
    t.tap_pad(KICK);
    let kick = t.pad_id(KICK);
    t.studio.toggle_solo_of(&[kick]);
    t.click_pad_with(SNARE, SHIFT);
    let entries = t.studio.entries();
    let solo = ActionId::Pad(Choice::Solo);
    let name = &entries
        .iter()
        .find(|entry| entry.action == solo)
        .unwrap()
        .name;
    assert_eq!(name, "Solo the pad");
}

#[test]
fn mute_of_several_pads_forgets_what_option_had_silenced() {
    let mut t = rack();
    t.several(&[SNARE, KICK]);
    t.studio.before = Some(super::soloing::Before::Solo(
        t.studio.tracks.chosen,
        Default::default(),
    ));
    let mute = t.studio.sound_panel.pad_card().mute[0];
    t.click_on(mute);
    assert!(t.studio.before.is_none());
}

#[test]
fn a_shared_dial_of_several_pads_copies_and_pastes_its_value() {
    let mut t = rack();
    t.several(&[KICK, SNARE]);
    let length = t.shared_dial("Length");
    t.focus_by_key(length);
    t.shortcut('c');
    assert!(t.status().ends_with(" copied."), "{}", t.status());
    t.studio.clipboard.write("50").unwrap();
    t.shortcut('v');
    assert_eq!((t.length_of(KICK), t.length_of(SNARE)), (50.0, 50.0));
}
