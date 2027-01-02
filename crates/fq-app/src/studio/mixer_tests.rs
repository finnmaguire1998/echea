//! Uses the Mixer tab as a person would.

use std::time::{Duration, Instant};

use fq_model::TrackInfo;
use fq_ui::tree::Modifiers;

use super::file_tests::Folder;
use super::{tests::Test, *};
use crate::mixer::StripIds;

const STEP: usize = 6_000;

impl Test {
    pub fn show_mixer(&mut self) {
        self.shortcut('3');
        assert_eq!(
            self.studio.shell().panel().map(|p| p.id),
            Some(self.studio.mixer.area())
        );
    }

    pub fn strip(&self, place: usize) -> StripIds {
        self.studio.mixer.strip(place)
    }

    /// Three tracks called A, B and C, with B chosen, and the Mixer open.
    pub fn mixing() -> Self {
        let mut t = Self::with_three();
        t.show_mixer();
        t
    }

    /// Drags a control this far down, or up if negative.
    fn pull(&mut self, id: WidgetId, by: [f32; 2]) {
        let from = self.middle(id);
        self.drag(from, [from[0] + by[0], from[1] + by[1]]);
    }

    fn twice(&mut self, id: WidgetId) {
        let point = self.middle(id);
        for clicks in [1, 2] {
            self.send(Event::PointerDown {
                point,
                clicks,
                modifiers: Modifiers::default(),
            });
            self.send(Event::PointerUp { point });
        }
    }

    fn volumes(&self) -> Vec<f32> {
        self.infos().iter().map(|info| info.volume_db).collect()
    }

    fn pans(&self) -> Vec<f32> {
        self.infos().iter().map(|info| info.pan).collect()
    }

    fn mutes(&self) -> Vec<bool> {
        self.infos().iter().map(|info| info.muted).collect()
    }

    /// Whether each strip's name is faint, which the track list and timeline share.
    fn faint_strips(&self) -> Vec<bool> {
        let count = self.ids().len();
        (0..count)
            .map(|place| self.studio.mixer.is_faint(&self.studio.tree, place))
            .collect()
    }
}

#[test]
fn command_3_shows_a_strip_for_each_track_and_one_for_the_song() {
    let t = Test::mixing();
    for place in 0..3 {
        let strip = t.strip(place);
        for id in [
            strip.name,
            strip.pan,
            strip.mute,
            strip.solo,
            strip.fader,
            strip.meter,
        ] {
            assert!(t.is_visible(id), "{place}");
        }
    }
    assert!(!t.is_visible(t.strip(3).name), "there are only three");
    let main = t.studio.mixer.main();
    assert!(t.is_visible(main.fader) && t.is_visible(main.meter));
    assert_eq!(t.focused(), Some(t.strip(1).name), "the chosen one");
}

#[test]
fn dragging_a_volume_changes_it_as_one_step_and_chooses_nothing() {
    let mut t = Test::mixing();
    let fader = t.strip(0).fader;
    let from = t.middle(fader);
    t.down(from);
    assert_eq!(t.volumes(), [0.0; 3], "it never jumps");
    for y in [10.0, 20.0, 30.0] {
        t.send(Event::PointerMove {
            point: [from[0], from[1] + y],
        });
    }
    let volume = t.volumes()[0];
    assert!(volume < -3.0, "{volume}");
    assert_eq!(t.status(), format!("A: −{:.1} dB", -volume));
    t.send(Event::PointerUp { point: from });
    assert_eq!(t.chosen_track(), 1);
    t.undo();
    assert_eq!(t.volumes(), [0.0; 3]);
    t.redo();
    assert_eq!(t.volumes()[0], volume);
}

#[test]
fn a_double_click_puts_a_volume_back_to_0() {
    let mut t = Test::mixing();
    t.pull(t.strip(2).fader, [0.0, 40.0]);
    let volume = t.volumes()[2];
    t.twice(t.strip(2).fader);
    assert_eq!(t.volumes(), [0.0; 3]);
    t.undo();
    assert_eq!(t.volumes()[2], volume, "one step");
}

#[test]
fn pan_says_where_it_is_and_a_double_click_centres_it() {
    let mut t = Test::mixing();
    let pan = t.strip(1).pan;
    let rect = t.studio.tree.rect(pan);
    let y = rect.y + rect.h / 2.0;
    t.down([rect.x + rect.w / 2.0, y]);
    t.send(Event::PointerMove { point: [rect.x, y] });
    assert_eq!(t.pans(), [0.0, -1.0, 0.0]);
    assert_eq!(t.status(), "B: 100 left");
    t.send(Event::PointerMove {
        point: [rect.x + rect.w, y],
    });
    assert_eq!(t.status(), "B: 100 right");
    t.send(Event::PointerUp {
        point: [rect.x + rect.w, y],
    });
    t.undo();
    assert_eq!(t.pans(), [0.0; 3], "a whole drag is one step");
    t.redo();
    t.twice(pan);
    assert_eq!(t.pans(), [0.0; 3]);
    assert_eq!(t.status(), "B: Middle");
    t.undo();
    assert_eq!(t.pans()[1], 1.0);
}

#[test]
fn main_changes_the_volume_of_the_song() {
    let mut t = Test::mixing();
    let main = t.studio.mixer.main();
    t.pull(main.fader, [0.0, 30.0]);
    let volume = t.studio.song().main_volume_db();
    assert!(volume < -3.0, "{volume}");
    assert_eq!(t.status(), format!("Main: −{:.1} dB", -volume));
    t.undo();
    assert_eq!(t.studio.song().main_volume_db(), 0.0);
    t.redo();
    t.twice(main.fader);
    assert_eq!(t.studio.song().main_volume_db(), 0.0);
}

#[test]
fn mute_works_without_choosing_and_can_be_undone() {
    let mut t = Test::mixing();
    t.click_on(t.strip(0).mute);
    assert_eq!(t.mutes(), [true, false, false]);
    assert_eq!(t.faint_strips(), [true, false, false]);
    assert_eq!(t.chosen_track(), 1);
    t.undo();
    assert_eq!(t.mutes(), [false; 3]);
    assert_eq!(t.faint_strips(), [false; 3]);
}

#[test]
fn a_click_on_a_name_or_an_empty_part_chooses_and_the_mixer_stays() {
    let mut t = Test::mixing();
    t.click_on(t.strip(2).name);
    assert_eq!(t.chosen_track(), 2);
    let name = t.studio.tree.rect(t.strip(0).name);
    let fader = t.studio.tree.rect(t.strip(0).fader);
    // Below the value, where nothing is.
    let empty = [name.x + 4.0, fader.y + fader.h + 9.0];
    t.drag(empty, empty);
    assert_eq!(t.chosen_track(), 0);
    assert_eq!(
        t.studio.shell().panel().map(|p| p.id),
        Some(t.studio.mixer.area())
    );
}

#[test]
fn choosing_in_the_track_list_keeps_the_mixer_and_a_block_shows_notes() {
    let mut t = Test::mixing();
    t.click_on(t.row(2)[0]);
    assert_eq!(t.chosen_track(), 2);
    assert!(!t.studio.shows_notes());
    assert_eq!(
        t.studio.shell().panel().map(|p| p.id),
        Some(t.studio.mixer.area())
    );
    t.click_clip(0);
    assert!(t.studio.shows_notes());
}

#[test]
fn solo_says_what_is_heard_and_is_not_an_edit() {
    let mut t = Test::mixing();
    let undo = t.studio.history.can_undo();
    let song = t.studio.song().clone();
    t.click_on(t.strip(1).solo);
    assert_eq!(t.status(), "Only B is heard, because solo is on.");
    assert_eq!(t.faint_strips(), [true, false, true]);
    assert_eq!(t.chosen_track(), 1);
    t.click_on(t.strip(2).solo);
    assert_eq!(t.status(), "Only 2 tracks are heard, because solo is on.");
    assert_eq!(t.faint_strips(), [true, false, false]);
    assert!(t.studio.song() == &song);
    assert_eq!(t.studio.history.can_undo(), undo);
    t.click_on(t.strip(1).solo);
    t.click_on(t.strip(2).solo);
    assert_eq!(t.faint_strips(), [false; 3]);
    assert!(!t.status().contains("solo"));
}

#[test]
fn solo_wins_over_mute() {
    let mut t = Test::mixing();
    t.click_on(t.strip(0).mute);
    t.click_on(t.strip(0).solo);
    assert_eq!(t.faint_strips(), [false, true, true]);
}

#[test]
fn solo_ends_with_its_track_and_with_the_song() {
    let mut t = Test::mixing();
    t.click_on(t.strip(1).solo);
    t.use_menu(1, crate::track_list::Choice::Delete);
    assert!(!t.status().contains("solo"));
    assert_eq!(t.faint_strips(), [false; 2]);
    t.undo();
    assert_eq!(
        t.faint_strips(),
        [false; 3],
        "a track that comes back is not soloed"
    );
    t.click_on(t.strip(1).solo);
    // The list is too short to show its button.
    t.studio.add_track(Track::SYNTH, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.faint_strips(), [true, false, true, true]);
    // The first track, whose id the next song has too.
    t.click_on(t.strip(1).solo);
    t.click_on(t.strip(0).solo);
    assert!(!t.studio.solo.is_empty());
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.solo.is_empty());
    assert!(!t.status().contains("solo"));
}

#[test]
fn an_export_is_the_same_with_and_without_solo() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    t.studio.add_track(Track::SYNTH, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.export();
    t.export_to(folder.join("All.wav"));
    t.finish();
    // Only the new, empty track would be heard.
    t.studio.toggle_solo(1);
    t.export();
    t.export_to(folder.join("Solo.wav"));
    t.finish();
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    assert!(read("All.wav") == read("Solo.wav"));
}

#[test]
fn a_track_that_solo_leaves_out_is_silent() {
    let mut t = Test::mixing();
    let loud = |t: &mut Test| {
        t.key(Key::Space);
        let (left, _) = t.device.record(8 * STEP);
        t.studio.update();
        t.key(Key::Space);
        t.device.record(48_000);
        t.studio.update();
        left.iter()
            .fold(0.0f32, |most, sample| most.max(sample.abs()))
    };
    let all = loud(&mut t);
    assert!(all > 0.01, "{all}");
    // Only C, whose note comes later in the bar than any of this.
    t.click_on(t.strip(2).solo);
    let only_c = loud(&mut t);
    assert!(only_c < all, "{only_c} {all}");
}

#[test]
fn tab_goes_through_the_chosen_strip_and_then_main() {
    let mut t = Test::mixing();
    let strip = t.strip(1);
    let main = t.studio.mixer.main();
    let strip = [strip.pan, strip.mute, strip.solo, strip.fader, strip.output];
    for id in strip.into_iter().chain([main.fader]) {
        t.key(Key::Tab);
        assert_eq!(t.focused(), Some(id));
    }
}

#[test]
fn the_keys_choose_tracks_and_change_the_controls() {
    let mut t = Test::mixing();
    t.key(Key::Right);
    assert_eq!(t.chosen_track(), 2);
    assert_eq!(t.focused(), Some(t.strip(2).name));
    t.key(Key::Right);
    assert_eq!(t.chosen_track(), 2, "there is no more");
    t.key(Key::Left);
    t.key(Key::Left);
    assert_eq!(t.chosen_track(), 0);
    for _ in 0..4 {
        t.key(Key::Tab);
    }
    assert_eq!(t.focused(), Some(t.strip(0).fader));
    t.key(Key::Down);
    t.key(Key::PageDown);
    assert_eq!(t.volumes()[0], -3.5);
    t.undo();
    assert_eq!(t.volumes()[0], -0.5);
}

#[test]
fn find_shows_the_mixer_solos_and_clears_the_peak() {
    let mut t = Test::mixing();
    t.studio.run(ActionId::ShowNotes, false, &mut t.text);
    assert!(t.studio.shows_notes());
    t.studio.run(ActionId::Solo, false, &mut t.text);
    assert_eq!(t.studio.solo.len(), 1);
    assert_eq!(t.studio.name_of(ActionId::Solo), "Stop soloing the track");
    assert_eq!(
        t.studio.refusal(ActionId::ClearPeak),
        Some("There is no peak to clear.")
    );
}

#[test]
fn the_meters_and_the_peak_follow_the_song_and_stop() {
    let mut t = Test::mixing();
    let main = t.studio.mixer.main();
    t.key(Key::Space);
    t.wait(8 * STEP);
    let (levels, peak) = t.studio.mixer.heard(&t.studio.tree);
    assert!(levels.iter().any(|shown| shown[0] > 0.0), "{levels:?}");
    assert!(peak > 0.0);
    assert!(
        t.studio
            .mixer
            .peak_text(&t.studio.tree)
            .starts_with("Peak −"),
        "it is quiet"
    );
    assert!(t.is_visible(main.peak));
    t.key(Key::Space);
    t.wait(96_000);
    let later = Instant::now() + Duration::from_secs(5);
    t.studio.follow_levels(later);
    let (levels, kept) = t.studio.mixer.heard(&t.studio.tree);
    assert!(levels.iter().all(|shown| *shown == [0.0; 2]), "{levels:?}");
    assert_eq!(kept, peak, "the highest since Play");
    assert!(!t.studio.mixer.is_moving(&t.studio.tree));
    t.click_on(main.peak);
    assert_eq!(t.studio.mixer.peak_text(&t.studio.tree), "");
    t.key(Key::Space);
    t.wait(8 * STEP);
    t.key(Key::Space);
    t.wait(96_000);
    assert!(t.studio.mixer.heard(&t.studio.tree).1 > 0.0);
    t.key(Key::Space);
    let (_, peak) = t.studio.mixer.heard(&t.studio.tree);
    assert_eq!(peak, 0.0, "Play clears it");
}

#[test]
fn a_song_that_is_too_loud_shows_a_red_peak_that_main_can_fix() {
    let mut t = Test::mixing();
    // Every track as loud as it goes, with notes together.
    for place in 0..3 {
        t.studio.change_tracks(
            crate::track_list::Request::Volume(place, TrackInfo::LOUDEST_DB),
            None,
            &mut t.text,
        );
    }
    let main = t.studio.mixer.main();
    for _ in 0..3 {
        t.focus(main.fader);
        t.key(Key::End);
    }
    let play = |t: &mut Test| {
        t.key(Key::Space);
        t.wait(8 * STEP);
        t.key(Key::Space);
        t.wait(48_000);
    };
    play(&mut t);
    let peak = t.studio.mixer.heard(&t.studio.tree).1;
    assert!(peak > 1.0, "{peak}");
    assert!(
        t.studio
            .mixer
            .peak_text(&t.studio.tree)
            .starts_with("Peak +")
    );
    t.focus(main.fader);
    t.key(Key::Home);
    play(&mut t);
    assert!(t.studio.mixer.heard(&t.studio.tree).1 < 1.0);
}

#[test]
fn every_track_can_be_reached_and_main_is_always_whole() {
    let names = "A very long name for a track, far too long";
    for size in [(640.0, 420.0), (1280.0, 800.0), (900.0, 700.0)] {
        for count in [1, 5, Song::MOST_TRACKS] {
            let mut t = Test::new();
            t.resize(size);
            for _ in 1..count {
                t.studio.add_track(Track::SYNTH, &mut t.text);
            }
            t.studio.layout(t.size, &mut t.text);
            let mut info = t.infos()[0].clone();
            info.name = names.into();
            let id = t.ids()[0];
            t.studio.apply(Command::ChangeTrack(id, info));
            t.studio.layout(t.size, &mut t.text);
            t.show_mixer();
            let main = t.studio.mixer.main();
            let area = t.studio.tree.rect(t.studio.mixer.area());
            for place in (0..count).rev().chain(0..count) {
                t.studio.choose_place(place, &mut t.text);
                t.studio.layout(t.size, &mut t.text);
                let strip = t.strip(place);
                let ids = [
                    strip.name,
                    strip.pan,
                    strip.mute,
                    strip.solo,
                    strip.fader,
                    strip.meter,
                ];
                for id in ids {
                    assert!(t.is_visible(id), "{size:?} {count} {place}");
                }
                let rects: Vec<_> = ids
                    .into_iter()
                    .chain([main.fader, main.meter])
                    .map(|id| t.studio.tree.rect(id))
                    .collect();
                for (i, a) in rects.iter().enumerate() {
                    assert!(a.x >= area.x && a.x + a.w <= area.x + area.w, "{a:?}");
                    assert!(
                        a.y >= area.y && a.y + a.h <= area.y + area.h,
                        "{a:?} {area:?}"
                    );
                    for b in &rects[i + 1..] {
                        let apart = a.x + a.w <= b.x
                            || b.x + b.w <= a.x
                            || a.y + a.h <= b.y
                            || b.y + b.h <= a.y;
                        assert!(apart, "{a:?} {b:?}");
                    }
                }
                assert!(rects[4].h >= 40.0, "a volume of {} at {size:?}", rects[4].h);
            }
        }
    }
}

#[test]
fn the_keys_reach_the_last_of_64_strips_in_the_smallest_window() {
    let mut t = Test::new();
    t.resize(crate::SMALLEST_WINDOW);
    for _ in 1..Song::MOST_TRACKS {
        t.studio.add_track(Track::SYNTH, &mut t.text);
    }
    t.studio.choose_place(0, &mut t.text);
    t.show_mixer();
    let main = t.studio.tree.rect(t.studio.mixer.main().fader);
    for place in 1..Song::MOST_TRACKS {
        t.key(Key::Right);
        assert_eq!(t.chosen_track(), place);
        assert!(t.is_visible(t.strip(place).fader), "{place}");
        let now = t.studio.tree.rect(t.studio.mixer.main().fader);
        assert_eq!(now, main, "{place}");
    }
}

#[test]
fn the_wheel_scrolls_the_strips_and_not_main() {
    let mut t = Test::new();
    t.resize((640.0, 420.0));
    for _ in 1..Song::MOST_TRACKS {
        t.studio.add_track(Track::SYNTH, &mut t.text);
    }
    t.show_mixer();
    t.studio.choose_place(0, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let main = t.studio.tree.rect(t.studio.mixer.main().fader);
    let before = t.studio.tree.rect(t.strip(0).fader);
    let point = [before.x + 2.0, before.y + 2.0];
    t.send(Event::Scroll {
        point,
        delta: [50.0, 0.0],
    });
    assert_eq!(t.studio.tree.rect(t.strip(0).fader).x, before.x - 50.0);
    t.send(Event::Scroll {
        point,
        delta: [0.0, 100_000.0],
    });
    assert!(t.is_visible(t.strip(Song::MOST_TRACKS - 1).fader));
    assert_eq!(t.studio.tree.rect(t.studio.mixer.main().fader), main);
}
