//! "Keep what you just heard", through the studio.

use std::thread;

use fq_ui::tree::Key;

use super::{browser_tests::Sounds, tests::Test, *};
use crate::studio::heard::NOTHING_HEARD;

impl Test {
    fn run_heard(&mut self) {
        self.studio.run(ActionId::KeepHeard, false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
    }

    /// Plays a few notes for four seconds, and stops.
    fn shift_key(&mut self, key: Key) {
        let modifiers = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
        self.studio.layout(self.size, &mut self.text);
    }

    fn play_something(&mut self) -> Vec<f32> {
        self.click(60, 0);
        self.click(64, 4);
        self.click(67, 8);
        self.studio.run(ActionId::Play, false, &mut self.text);
        let mut sent = Vec::new();
        for _ in 0..4 * 48_000 / 512 {
            self.studio.update();
            sent.extend(self.device.record(512).0);
        }
        self.studio.run(ActionId::Play, false, &mut self.text);
        for _ in 0..4 * 48_000 / 512 {
            self.studio.update();
            sent.extend(self.device.record(512).0);
        }
        sent
    }

    fn is_looking(&self) -> bool {
        self.studio.looking.is_some()
    }

    fn part(&self) -> std::ops::Range<u64> {
        self.studio.looking.as_ref().unwrap().heard.part()
    }

    fn sound_tracks(&self) -> usize {
        let tracks = self.studio.song().tracks();
        tracks.filter(|(_, track)| track.is_sound()).count()
    }

    fn load(&mut self) {
        let started = Instant::now();
        while self.studio.loader.is_busy() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(1));
            self.studio.update();
        }
        self.studio.update();
        self.studio.layout(self.size, &mut self.text);
    }
}

#[test]
fn before_anything_has_sounded_it_says_so() {
    let mut t = Test::new();
    t.run_heard();
    assert!(!t.is_looking());
    assert_eq!(t.studio.note_message.as_deref(), Some(NOTHING_HEARD));
}

#[test]
fn the_strip_shows_the_bars_that_were_played_and_keys_move_the_part() {
    let mut t = Test::new();
    t.play_something();
    t.run_heard();
    assert!(t.is_looking());
    assert_eq!(t.studio.tree.focused(), Some(t.studio.heard_strip.id()));
    let view = t.studio.heard_strip.view(&t.studio.tree).clone();
    // Four seconds at 120 beats a minute are two bars.
    assert_eq!(view.words, "1 bar · 0:02");
    assert_eq!(view.bars.len(), 2);
    let part = t.part();
    assert_eq!(part.end - part.start, 96_000);
    // With Shift, Left and Right move the end. Without, they move the start.
    t.shift_key(Key::Right);
    let longer = t.part();
    assert!(longer.end > part.end);
    assert_eq!(longer.start, part.start);
    t.key(Key::Right);
    assert_eq!(t.part(), part.end..longer.end);
    t.key(Key::Left);
    assert_eq!(t.part(), longer);
    t.shift_key(Key::Left);
    assert_eq!(t.part(), part);
    t.key(Key::Escape);
    assert!(!t.is_looking());
}

#[test]
fn listening_plays_the_chosen_part_exactly() {
    let mut t = Test::new();
    let sent = t.play_something();
    t.run_heard();
    let part = t.part();
    t.key(Key::Space);
    assert!(!t.studio.sound.is_playing(), "the song does not start");
    let mut again = Vec::new();
    while again.len() < 96_000 {
        t.studio.update();
        again.extend(t.device.record(512).0);
    }
    let start = part.start as usize;
    // All but the fades of 3 ms at each end.
    assert!(again[144..95_000] == sent[start + 144..start + 95_000]);
}

#[test]
fn playing_the_song_closes_it_and_carries_on_keeping() {
    let mut t = Test::new();
    t.play_something();
    t.run_heard();
    let before = t.part();
    t.studio.run(ActionId::Play, false, &mut t.text);
    for _ in 0..200 {
        t.studio.update();
        t.device.record(512);
    }
    assert!(!t.is_looking());
    t.studio.run(ActionId::Play, false, &mut t.text);
    t.studio.update();
    t.run_heard();
    assert!(t.part().end > before.end);
}

#[test]
fn return_puts_the_part_on_a_new_sound_track() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.play_something();
    t.run_heard();
    assert_eq!(t.sound_tracks(), 0);
    t.key(Key::Enter);
    assert!(!t.is_looking(), "{:?}", t.studio.note_message);
    t.load();
    assert_eq!(t.sound_tracks(), 1);
    let song = t.studio.song();
    let clip = song.timeline_files().next().expect("there is a clip");
    // The kept sound is a bar of 96,000 samples.
    assert_eq!(clip.frames, 96_000);
}

#[test]
fn dragging_the_part_onto_the_timeline_puts_it_there() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.play_something();
    t.run_heard();
    let strip = t.studio.tree.rect(t.studio.heard_strip.id());
    let view = t.studio.heard_strip.view(&t.studio.tree).clone();
    let middle = (view.part[0] + view.part[1]) / 2.0;
    let from = [strip.x + 12.0 + middle * (strip.w - 24.0), strip.y + 65.0];
    let song = t.studio.tree.rect(t.studio.ids.song);
    let to = [song.x + song.w / 2.0, song.y + song.h - 4.0];
    t.drag(from, to);
    assert!(!t.is_looking(), "{:?}", t.studio.note_message);
    t.load();
    assert_eq!(t.sound_tracks(), 1);
}

#[test]
fn the_buttons_work_by_mouse() {
    let mut t = Test::new();
    t.play_something();
    t.run_heard();
    let [listen, _, close] = t.studio.heard_strip.buttons();
    t.click_on(listen);
    assert!(t.studio.sound.is_hearing_again());
    t.click_on(listen);
    for _ in 0..4 {
        t.studio.update();
        t.device.record(512);
    }
    assert!(!t.studio.sound.is_hearing_again());
    t.click_on(close);
    assert!(!t.is_looking());
}

#[test]
fn the_strip_fits_the_smallest_window() {
    let mut t = Test::new();
    t.play_something();
    t.resize(crate::SMALLEST_WINDOW);
    t.run_heard();
    let strip = t.studio.tree.rect(t.studio.heard_strip.id());
    let [listen, add, close] = t.studio.heard_strip.buttons();
    for button in [listen, add, close] {
        let button = t.studio.tree.rect(button);
        assert!(button.x >= strip.x && button.x + button.w <= strip.x + strip.w);
    }
    let song = t.studio.tree.rect(t.studio.ids.song);
    assert!(song.y >= strip.y + strip.h, "the song is below it");
    t.key(Key::Escape);
    let song_alone = t.studio.tree.rect(t.studio.ids.song);
    assert!(song_alone.y < song.y);
}

#[test]
fn dragging_the_part_onto_a_pad_fills_it() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.do_it(ActionId::AddTrack(Track::RACK));
    t.play_something();
    t.do_it(ActionId::ShowSound);
    t.run_heard();
    let strip = t.studio.tree.rect(t.studio.heard_strip.id());
    let view = t.studio.heard_strip.view(&t.studio.tree).clone();
    let middle = (view.part[0] + view.part[1]) / 2.0;
    let from = [strip.x + 12.0 + middle * (strip.w - 24.0), strip.y + 65.0];
    let pad = t.studio.tree.rect(t.studio.sound_panel.board.pads[0]);
    t.drag(from, [pad.x + pad.w / 2.0, pad.y + pad.h / 2.0]);
    assert!(!t.is_looking(), "{:?}", t.studio.note_message);
    t.load();
    let track = t.studio.tracks.chosen;
    let track = t.studio.song().track(track).unwrap();
    assert_eq!(track.pads().count(), 1);
    assert_eq!(t.sound_tracks(), 0);
}

#[test]
fn return_with_a_sampler_chosen_gives_it_the_part() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.do_it(ActionId::AddTrack(sampler::ID));
    t.play_something();
    t.run_heard();
    t.key(Key::Enter);
    assert!(!t.is_looking(), "{:?}", t.studio.note_message);
    t.load();
    let track = t.studio.tracks.chosen;
    let track = t.studio.song().track(track).unwrap();
    assert_eq!(track.zone().unwrap().sound.frames, 96_000);
}
