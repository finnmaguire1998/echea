//! "Surprise me" as a person uses it.

use std::time::Instant;

use fq_model::{ControlId, Sound};
use fq_ui::tree::Key;

use super::{tests::Test, *};

const CUTOFF: ControlId = ControlId(30);

impl Test {
    fn surprise(&mut self) {
        self.studio.run(ActionId::SurpriseMe, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
        assert!(self.studio.shell().is_surprise_open());
    }

    fn played(&self) -> Sound {
        self.current().instrument().1.clone()
    }

    fn version(&mut self, place: usize) {
        let id = self.studio.surprise_window.version(place);
        self.click_on(id);
    }

    fn versions(&self) -> usize {
        self.studio
            .surprise_window
            .shown(&self.studio.tree)
            .versions
    }
}

#[test]
fn eight_versions_are_heard_in_turn_and_keeping_one_is_one_undo_step() {
    let mut t = Test::wide();
    let (start, song) = (t.played(), t.studio.song().clone());
    let began = Instant::now();
    t.surprise();
    println!("eight versions took {:?}", began.elapsed());
    assert_eq!(t.versions(), 8);
    let mut heard = Vec::new();
    for place in 1..=8 {
        t.version(place);
        heard.push(t.played());
    }
    assert!(heard.iter().all(|sound| *sound != start));
    t.version(0);
    assert_eq!(t.played(), start);
    t.version(3);
    let keep = t.studio.surprise_window.keep_button();
    t.click_on(keep);
    assert!(!t.studio.shell().is_surprise_open());
    assert_eq!(t.played(), heard[2]);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), song);
}

#[test]
fn escape_puts_the_sound_back_and_leaves_nothing_to_undo() {
    let mut t = Test::wide();
    let song = t.studio.song().clone();
    t.surprise();
    t.version(2);
    assert_ne!(*t.studio.song(), song);
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_surprise_open());
    assert_eq!(*t.studio.song(), song);
    assert!(!t.undo());
}

#[test]
fn a_locked_group_stays_and_the_same_set_gives_the_same_versions() {
    let mut t = Test::wide();
    let cutoff = t.played().control(CUTOFF);
    t.surprise();
    let groups = t
        .studio
        .surprise_window
        .shown(&t.studio.tree)
        .groups
        .clone();
    let filter = groups
        .iter()
        .position(|(name, _)| name == "Filter")
        .unwrap();
    let lock = t.studio.surprise_window.group(filter);
    t.click_on(lock);
    for place in 1..=t.versions() {
        t.version(place);
        assert_eq!(t.played().control(CUTOFF), cutoff, "version {place}");
    }
    t.version(1);
    let first = t.played();
    t.studio
        .follow_surprise(crate::surprise_window::Asked::More);
    t.studio
        .follow_surprise(crate::surprise_window::Asked::Hear(1));
    assert_ne!(t.played(), first);
    t.studio
        .follow_surprise(crate::surprise_window::Asked::Back);
    t.studio
        .follow_surprise(crate::surprise_window::Asked::Hear(1));
    assert_eq!(t.played(), first);
}

#[test]
fn the_blend_goes_part_of_the_way() {
    let mut t = Test::wide();
    let start = t.played();
    t.surprise();
    t.version(1);
    let end = t.played();
    t.studio
        .follow_surprise(crate::surprise_window::Asked::Blend(0.0));
    assert_eq!(t.played(), start);
    t.studio
        .follow_surprise(crate::surprise_window::Asked::Blend(0.5));
    let half = t.played();
    assert!(half != start && half != end);
    t.studio
        .follow_surprise(crate::surprise_window::Asked::Keep);
    assert_eq!(t.played(), half);
    assert!(t.undo());
    assert_eq!(t.played(), start);
}

#[test]
fn nothing_of_the_window_is_cut_off_in_the_smallest_window() {
    let mut t = Test::new();
    t.resize(crate::SMALLEST_WINDOW);
    t.surprise();
    let (w, h) = crate::SMALLEST_WINDOW;
    let shown = t.studio.surprise_window.shown(&t.studio.tree).groups.len();
    let mut seen = 0;
    for id in t.studio.surprise_window.buttons() {
        let area = t.studio.tree.rect(id);
        if area.w == 0.0 || area.h == 0.0 {
            continue;
        }
        seen += 1;
        assert!(area.x >= 0.0 && area.x + area.w <= w, "{area:?}");
        assert!(area.y >= 0.0 && area.y + area.h <= h, "{area:?}");
    }
    // The groups, nine versions, four buttons and two sliders.
    assert!(seen >= shown + 9 + 4 + 2, "{seen}");
}

#[test]
fn every_version_of_a_synth_and_of_a_drum_pad_is_about_as_loud_as_the_start() {
    let mut t = Test::wide();
    for drums in [false, true] {
        if drums {
            let add = ActionId::AddTrack(fq_devices::drum_kit::ID);
            t.studio.run(add, false, &mut t.text);
            t.studio.refresh();
            t.studio.layout(t.size, &mut t.text);
        }
        let sound = |t: &Test| {
            let shown = t.studio.shown_instrument().expect("an instrument shows");
            let track = t.current();
            let pad = t.studio.sound_panel.pad();
            let pad = pad.and_then(|id| track.pads().find(|(other, _)| *other == id));
            let now = pad
                .map_or(track.instrument(), |(_, pad)| pad.instrument())
                .1;
            t.studio.measure(&shown, now)
        };
        let start = sound(&t);
        t.surprise();
        assert!(t.versions() > 0, "drums: {drums}");
        for place in 1..=t.versions() {
            t.version(place);
            let now = sound(&t);
            assert!(
                now.suits(start),
                "drums: {drums}, {place}: {now:?} {start:?}"
            );
        }
        t.key(Key::Escape);
    }
}

#[test]
fn tab_stays_inside_the_window() {
    let mut t = Test::wide();
    t.surprise();
    let inside: Vec<_> = t.studio.surprise_window.buttons().collect();
    for _ in 0..inside.len() + 4 {
        t.key(Key::Tab);
        let focused = t.studio.tree.focused().expect("something has the keyboard");
        assert!(inside.contains(&focused));
    }
}
