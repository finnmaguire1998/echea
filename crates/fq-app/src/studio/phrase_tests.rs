//! Hears the phrase of a sound in the Instruments panel, and pauses it.

use fq_devices::{
    phrases::phrase,
    presets::{Category, KITS, PRESETS, PresetId},
};
use fq_gfx::{Primitive, Scene};
use fq_ui::tree::Key;

use super::{tests::Test, *};
use crate::instruments::{FILES_TAB, INSTRUMENTS_TAB, items};

/// A sixteenth at 120 beats per minute, which every new song has.
const STEP: usize = 6_000;
/// A bass, which the first track of a new song does not have.
const BASS: &str = "Deep Water";
/// The sound of that track.
const OWN: &str = "Clear Morning";

type Action = fn(&mut Test);

impl Test {
    /// Clicks ▸ or ‖.
    fn hear_phrase_of(&mut self, name: &str) {
        let point = self.sound_at(name, 1);
        self.click_at(point);
    }

    /// Lets this many samples go by, with the studio looking as often as it asks to.
    fn pass(&mut self, samples: usize) -> f32 {
        let mut peak = 0.0_f32;
        for start in (0..samples).step_by(2_048) {
            let (left, _) = self.device.record(2_048.min(samples - start));
            peak = left.iter().fold(peak, |peak, s| peak.max(s.abs()));
            self.studio.update();
        }
        self.studio.layout(self.size, &mut self.text);
        peak
    }

    /// The sound whose row keeps its button, and whether that is ‖.
    fn phrase_button(&self) -> Option<(&'static str, bool)> {
        let (id, heard) = self.studio.instruments.phrase(&self.studio.tree)?;
        assert_eq!(self.studio.sound.phrase(), Some((id, heard)));
        Some((name(id), heard))
    }

    fn is_silent_soon(&mut self) -> bool {
        self.pass(60_000);
        self.pass(4_800) == 0.0
    }
}

fn name(id: PresetId) -> &'static str {
    let mut items = items(&[]).into_iter();
    items.find(|item| item.id == id).unwrap().name
}

#[test]
fn a_click_plays_the_phrase_once_and_the_button_goes_back_at_its_end() {
    for sound in [BASS, OWN, KITS[0].name] {
        let mut t = Test::wide();
        let before = t.studio.song().clone();
        assert_eq!(t.phrase_button(), None);
        t.hear_phrase_of(sound);
        assert_eq!(t.phrase_button(), Some((sound, true)));
        // Two bars at 120 beats per minute last four seconds.
        for step in [0, 8, 16, 24] {
            assert!(t.pass(8 * STEP - 4_096) > 0.01, "{sound}, step {step}");
            assert_eq!(
                t.phrase_button(),
                Some((sound, true)),
                "{sound}, step {step}"
            );
            t.pass(4_096 - 512);
        }
        t.pass(8_192);
        assert_eq!(t.phrase_button(), None, "{sound} has ended");
        assert!(t.is_silent_soon(), "it plays once");
        assert_eq!(t.studio.song(), &before);
        assert!(!t.undo());
    }
}

#[test]
fn a_pause_fades_what_is_held_and_a_click_carries_on_from_the_next_note() {
    for sound in [BASS, OWN] {
        let mut t = Test::wide();
        t.hear_phrase_of(sound);
        t.pass(5 * STEP);
        t.hear_phrase_of(sound);
        assert_eq!(t.phrase_button(), Some((sound, false)));
        assert!(t.is_silent_soon(), "nothing is held");
        assert_eq!(
            t.phrase_button(),
            Some((sound, false)),
            "it is still paused"
        );
        let category = items(&[]).into_iter().find(|item| item.name == sound);
        let notes = phrase(category.unwrap().category).notes();
        let next = notes.iter().find(|note| note.start > 5).unwrap();
        t.hear_phrase_of(sound);
        assert_eq!(t.phrase_button(), Some((sound, true)));
        assert!(t.pass(4_800) > 0.01, "at once");
        // What is left of it, and not the whole.
        let left = (32 - next.start) as usize * STEP;
        t.pass(left - 4_800 - 4_096);
        assert_eq!(t.phrase_button(), Some((sound, true)));
        t.pass(8_192);
        assert_eq!(t.phrase_button(), None, "{sound}");
    }
}

#[test]
fn a_paused_phrase_carries_on_after_the_device_has_closed() {
    let mut t = Test::wide();
    t.hear_phrase_of(BASS);
    t.pass(20 * STEP);
    t.hear_phrase_of(BASS);
    t.pass(4_800);
    t.studio.sound.forget_last_use();
    t.studio.update();
    assert!(!t.studio.sound.is_open());
    assert_eq!(t.phrase_button(), Some((BASS, false)));
    t.hear_phrase_of(BASS);
    t.pass(4_096);
    assert_eq!(t.phrase_button(), Some((BASS, true)));
    t.pass(14 * STEP);
    assert_eq!(t.phrase_button(), None, "it did not start again");
}

#[test]
fn after_its_last_note_a_paused_phrase_starts_again() {
    let mut t = Test::wide();
    t.hear_phrase_of(BASS);
    t.pass(31 * STEP);
    t.hear_phrase_of(BASS);
    t.pass(4_800);
    t.hear_phrase_of(BASS);
    t.pass(16 * STEP);
    assert_eq!(t.phrase_button(), Some((BASS, true)));
}

#[test]
fn another_sound_stops_the_first_and_starts_from_the_beginning() {
    for paused in [false, true] {
        let mut t = Test::wide();
        for [first, second] in [[BASS, OWN], [OWN, "Gravel Road"], ["Gravel Road", BASS]] {
            t.hear_phrase_of(first);
            t.pass(20 * STEP);
            if paused {
                t.hear_phrase_of(first);
            }
            t.hear_phrase_of(second);
            assert_eq!(t.phrase_button(), Some((second, true)));
            t.pass(20 * STEP);
            assert_eq!(
                t.phrase_button(),
                Some((second, true)),
                "from the beginning"
            );
            t.pass(14 * STEP);
            assert_eq!(t.phrase_button(), None);
            // The first has forgotten where it was.
            t.hear_phrase_of(first);
            t.pass(20 * STEP);
            assert_eq!(t.phrase_button(), Some((first, true)));
            t.hear_phrase_of(first);
            t.key(Key::Escape);
        }
    }
}

#[test]
fn a_name_or_the_arrow_keys_play_one_note_and_stop_the_phrase() {
    let ways: [Action; 3] = [
        |t| t.pick_sound("Loose Wire"),
        |t| t.key(Key::Down),
        |t| t.key(Key::Up),
    ];
    for paused in [false, true] {
        for (place, way) in ways.into_iter().enumerate() {
            let mut t = Test::wide();
            t.hear_phrase_of(BASS);
            t.pass(3 * STEP);
            if paused {
                t.hear_phrase_of(BASS);
            }
            let before = t.current().clone();
            way(&mut t);
            assert_ne!(t.current(), &before, "the track takes the sound");
            assert_eq!(t.phrase_button(), None, "way {place}");
            assert!(t.pass(4_800) > 0.01, "one note");
            assert!(t.is_silent_soon(), "and no more");
        }
    }
}

#[test]
fn these_stop_a_phrase_even_if_it_is_paused() {
    let ways: [(&str, Action); 6] = [
        ("Escape", |t| t.key(Key::Escape)),
        ("Escape in the search box", |t| {
            t.search_for("water");
            t.key(Key::Escape);
        }),
        ("Play", |t| t.click_on(t.studio.ids.play)),
        ("the other tab", |t| {
            t.studio.use_rail(FILES_TAB);
            t.studio.refresh();
        }),
        ("no panel", |t| {
            t.studio.use_rail(INSTRUMENTS_TAB);
            t.studio.refresh();
        }),
        ("another song", |t| {
            let song = Song::default();
            t.studio.replace_song(Some(song), &mut t.text);
            t.studio.refresh();
        }),
    ];
    for paused in [false, true] {
        for (what, way) in &ways {
            let mut t = Test::wide();
            t.hear_phrase_of(BASS);
            t.pass(3 * STEP);
            if paused {
                t.hear_phrase_of(BASS);
            }
            way(&mut t);
            assert_eq!(t.phrase_button(), None, "{what}, paused: {paused}");
            // The song is empty, so nothing else makes a sound.
            assert!(t.is_silent_soon(), "{what}, paused: {paused}");
            assert_eq!(t.phrase_button(), None);
        }
    }
}

#[test]
fn a_phrase_plays_over_the_song_and_stops_when_that_does() {
    let mut t = Test::wide();
    t.click_on(t.studio.ids.play);
    t.pass(5_000);
    t.hear_phrase_of(BASS);
    assert!(t.pass(4_800) > 0.01, "it starts at once");
    assert!(t.studio.is_playing());
    t.click_on(t.studio.ids.play);
    assert!(!t.studio.is_playing());
    assert_eq!(t.phrase_button(), None);
    assert!(t.is_silent_soon());
}

#[test]
fn escape_does_no_more_than_stop_the_phrase() {
    let mut t = Test::wide();
    t.click(60, 0);
    assert!(t.studio.roll().can(NoteAction::Reshape), "a note is chosen");
    t.hear_phrase_of(BASS);
    t.key(Key::Escape);
    assert_eq!(t.phrase_button(), None);
    assert!(t.studio.roll().can(NoteAction::Reshape), "it still is");
}

#[test]
fn a_phrase_lasts_two_bars_at_the_tempo_of_the_song() {
    let mut t = Test::wide();
    t.studio
        .apply(Command::SetTempo(Tempo::new(240.0).unwrap()));
    t.hear_phrase_of(BASS);
    t.pass(15 * STEP);
    assert_eq!(t.phrase_button(), Some((BASS, true)));
    t.pass(STEP + 4_096);
    assert_eq!(t.phrase_button(), None);
}

#[test]
fn the_dials_of_the_chosen_track_are_heard_during_its_phrase() {
    let mut t = Test::wide();
    t.hear_phrase_of(OWN);
    let before = t.pass(2 * STEP);
    let (device, _) = t.current().instrument();
    let level = fq_model::ControlId(fq_devices::controls::OUTPUT_LEVEL.0);
    t.studio
        .apply(Command::SetControl(device, level, Some(-24.0)));
    t.studio.refresh();
    t.pass(2 * STEP);
    let after = t.pass(2 * STEP);
    assert!(after < before / 4.0, "{before} and then {after}");
    assert_eq!(t.phrase_button(), Some((OWN, true)), "it goes on");
}

#[test]
fn a_phrase_goes_with_the_sound_of_its_track() {
    let mut t = Test::wide();
    t.pick_sound(BASS);
    t.hears_a_note();
    t.hear_phrase_of(BASS);
    t.pass(2 * STEP);
    assert!(t.undo());
    assert_eq!(t.phrase_button(), None, "the track has its old sound");
    assert!(t.is_silent_soon());
}

#[test]
fn a_recording_and_undo_know_nothing_of_a_phrase() {
    let mut t = Test::wide();
    let before = t.studio.song().clone();
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.pass(100_000);
    t.hear_phrase_of(OWN);
    assert!(t.pass(8 * STEP) > 0.01);
    t.hear_phrase_of(OWN);
    t.hear_phrase_of(OWN);
    t.pass(8 * STEP);
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.click_on(t.studio.ids.play);
    t.pass(4_800);
    assert_eq!(t.studio.song(), &before);
    assert!(!t.undo());
}

#[test]
fn a_phrase_waits_for_the_device_and_can_be_paused_before_it_opens() {
    let mut t = Test::wide();
    t.studio.sound.output_mut().slow = true;
    t.hear_phrase_of(BASS);
    assert!(t.studio.sound.is_opening());
    assert_eq!(t.phrase_button(), Some((BASS, true)));
    t.hear_phrase_of(BASS);
    assert!(!t.studio.sound.is_opening(), "nobody needs it");
    assert_eq!(t.phrase_button(), Some((BASS, false)));
    t.hear_phrase_of(BASS);
    t.studio.sound.output_mut().slow = false;
    t.studio.sound.output_mut().catch_up();
    t.studio.update();
    assert!(t.pass(4 * STEP) > 0.01);
    assert_eq!(t.phrase_button(), Some((BASS, true)));
}

/// How many triangles and upright bars are drawn where the button of [`BASS`] is.
fn signs(t: &Test) -> [usize; 2] {
    let [x, y] = t.studio.instruments.point(&t.studio.tree, BASS, 1);
    let near = |[a, b]: [f32; 2]| (a - x).abs() < 8.0 && (b - y).abs() < 8.0;
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let mut signs = [0; 2];
    for (item, _) in scene.items() {
        match item {
            Primitive::Triangle { corners, .. } if near(corners[0]) => signs[0] += 1,
            Primitive::Quad { rect, .. } if near([rect.x, rect.y]) && rect.w < 4.0 => signs[1] += 1,
            _ => {}
        }
    }
    signs
}

#[test]
fn the_row_keeps_its_button_and_the_help_says_what_it_does() {
    const NOTHING: [usize; 2] = [0, 0];
    const PLAY: [usize; 2] = [1, 0];
    const PAUSE: [usize; 2] = [0, 2];
    let mut t = Test::wide();
    let point = t.sound_at(BASS, 1);
    let away = t.middle(t.studio.ids.roll);
    t.move_to(away);
    assert_eq!(signs(&t), NOTHING);
    t.move_to(point);
    t.rest();
    assert_eq!(signs(&t), PLAY);
    assert_eq!(t.help().as_deref(), Some("Hear it"));
    t.hear_phrase_of(BASS);
    t.move_to(away);
    assert_eq!(signs(&t), PAUSE);
    t.move_to(point);
    t.rest();
    assert_eq!(signs(&t), PAUSE);
    assert_eq!(t.help().as_deref(), Some("Pause"));
    t.hear_phrase_of(BASS);
    t.move_to(away);
    assert_eq!(signs(&t), PLAY, "it can still carry on");
    t.move_to(point);
    t.rest();
    assert_eq!(t.help().as_deref(), Some("Hear it"));
    t.key(Key::Escape);
    t.move_to(away);
    assert_eq!(signs(&t), NOTHING);
}

#[test]
fn every_sound_has_the_phrase_of_its_kind_and_is_heard() {
    let categories = PRESETS.iter().map(|preset| preset.category);
    for category in categories.chain([Category::Drums]) {
        assert!(!phrase(category).notes().is_empty());
    }
    let mut t = Test::wide();
    t.resize((1280.0, 2_400.0));
    for item in items(&[]) {
        t.hear_phrase_of(item.name);
        assert!(t.pass(2 * STEP) > 0.005, "{}", item.name);
    }
}
