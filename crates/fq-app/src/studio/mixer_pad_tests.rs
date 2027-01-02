//! The strips of a drum track's pads in the Mixer, used as a person would.

use fq_model::{Command, PadId, PadInfo};

use super::{tests::Test, *};
use crate::mixer::PadIds;

const DRUMS: usize = 1;
const KICK: u8 = 36;
const SNARE: u8 = 38;
const LARGE: (f32, f32) = (1280.0, 800.0);
const SMALL: (f32, f32) = (640.0, 420.0);

impl Test {
    /// A synth track and a drum track, which is chosen, with the Mixer open.
    fn drum_mixing() -> Self {
        let mut t = Self::new();
        t.resize(LARGE);
        t.add_with(DRUMS);
        t.show_mixer();
        t
    }

    fn open_pads(&mut self) {
        self.click_on(self.studio.mixer.strip(1).fold);
    }

    fn pad_infos(&self) -> Vec<(PadId, PadInfo)> {
        let (_, track) = self.studio.song().tracks().nth(1).unwrap();
        let mut pads: Vec<_> = track
            .pads()
            .map(|(id, pad)| (id, pad.info().clone()))
            .collect();
        pads.sort_by_key(|(_, info)| info.note);
        pads
    }

    fn drum(&self, note: u8) -> PadId {
        let mut pads = self.pad_infos().into_iter();
        pads.find(|(_, info)| info.note == note).unwrap().0
    }

    fn pad_info(&self, note: u8) -> PadInfo {
        self.studio
            .song()
            .pad(self.drum(note))
            .unwrap()
            .info()
            .clone()
    }

    fn strip_for(&self, note: u8) -> PadIds {
        let strip = self.studio.mixer.pad_strip(self.drum(note));
        strip.expect("the pad has a strip")
    }

    fn pad_strips_shown(&self) -> usize {
        self.studio.mixer.pads_at(1).count()
    }
}

#[test]
fn the_arrow_of_a_drum_track_opens_a_strip_for_each_pad_in_the_order_of_the_notes() {
    let mut t = Test::drum_mixing();
    assert!(t.is_visible(t.studio.mixer.strip(1).fold));
    assert!(
        !t.is_visible(t.studio.mixer.strip(0).fold),
        "only drum tracks have pads"
    );
    assert_eq!(t.pad_strips_shown(), 0);
    let before = t.studio.tree.rect(t.studio.mixer.strip(1).fader);
    t.open_pads();
    assert_eq!(t.pad_strips_shown(), t.pad_infos().len());
    let track = t.studio.tree.rect(t.studio.mixer.strip(1).fader);
    assert_eq!(track, before, "the strip of the track stays as it was");
    let mut last = track.x;
    for (id, _) in t.pad_infos() {
        let strip = t.studio.mixer.pad_strip(id).unwrap();
        for widget in [
            strip.name,
            strip.pan,
            strip.mute,
            strip.solo,
            strip.fader,
            strip.meter,
        ] {
            assert!(t.is_visible(widget));
        }
        let fader = t.studio.tree.rect(strip.fader);
        assert!(fader.x > last);
        assert_eq!((fader.y, fader.h), (track.y, track.h));
        last = fader.x;
    }
    // Narrower than those of tracks.
    let name = t.studio.tree.rect(t.strip_for(KICK).name);
    assert!(name.w < 84.0, "{}", name.w);
    t.open_pads();
    assert_eq!(t.pad_strips_shown(), 0);
}

#[test]
fn a_pads_strip_makes_the_same_edits_as_its_card() {
    let mut t = Test::drum_mixing();
    t.open_pads();
    let before = t.studio.song().clone();
    let fader = t.strip_for(SNARE).fader;
    let from = t.middle(fader);
    t.drag(from, [from[0], from[1] + 40.0]);
    assert!(t.pad_info(SNARE).volume_db < before.pad(t.drum(SNARE)).unwrap().info().volume_db);
    assert_eq!(t.studio.song().pad(t.drum(KICK)), before.pad(t.drum(KICK)));
    t.undo();
    assert_eq!(t.studio.song(), &before, "one step for one drag");

    t.click_on(t.strip_for(SNARE).mute);
    assert!(t.pad_info(SNARE).muted);
    t.undo();
    assert_eq!(t.studio.song(), &before);

    t.click_on(t.strip_for(SNARE).solo);
    assert!(t.studio.sound_panel.solo.contains(&t.drum(SNARE)));
    assert_eq!(t.studio.song(), &before, "solo is not part of the song");
    t.click_on(t.strip_for(SNARE).solo);
    assert!(t.studio.sound_panel.solo.is_empty());

    let pan = t.strip_for(SNARE).pan;
    t.focus_by_key(pan);
    t.key(Key::Right);
    assert!(t.pad_info(SNARE).pan > 0.0);
}

#[test]
fn a_click_on_a_pads_name_chooses_it_on_the_sound_tab_too() {
    let mut t = Test::drum_mixing();
    t.open_pads();
    t.click_on(t.strip_for(SNARE).name);
    assert_eq!(t.studio.sound_panel.pad(), Some(t.drum(SNARE)));
    assert_eq!(t.chosen_track(), 1);
    assert_eq!(t.studio.shell().shown_panel(), MIXER, "the Mixer stays");
}

#[test]
fn the_strips_follow_pads_that_are_renamed_moved_and_removed() {
    let mut t = Test::drum_mixing();
    t.open_pads();
    let count = t.pad_strips_shown();
    let kick = t.drum(KICK);
    let mut info = t.pad_info(KICK);
    info.note = 70;
    info.name = "Thud".into();
    t.studio.apply(Command::ChangePad(kick, info));
    t.studio.layout(t.size, &mut t.text);
    let last = t.studio.mixer.pads_at(1).last().unwrap();
    assert_eq!(last, kick, "in the order of the notes");
    assert_eq!(t.studio.mixer.pad_text(&t.studio.tree, kick), "Thud");
    assert!(count > 1);
    t.studio.apply(Command::RemovePad(kick));
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.pad_strips_shown(), count - 1);
    assert!(t.studio.mixer.pad_strip(kick).is_none());
}

#[test]
fn left_and_right_go_along_the_pads_and_on_to_the_next_track() {
    let mut t = Test::drum_mixing();
    t.studio.change_tracks(
        crate::track_list::Request::Add(Track::SYNTH),
        None,
        &mut t.text,
    );
    t.studio.choose_place(1, &mut t.text);
    t.show_mixer();
    t.open_pads();
    let pads: Vec<_> = t.studio.mixer.pads_at(1).collect();
    let name = |t: &Test, pad| t.studio.mixer.pad_strip(pad).unwrap().name;
    t.focus_by_key(t.studio.mixer.name(1));
    t.key(Key::Right);
    assert_eq!(t.focused(), Some(name(&t, pads[0])));
    t.key(Key::Right);
    assert_eq!(t.focused(), Some(name(&t, pads[1])));
    t.key(Key::Left);
    t.key(Key::Left);
    assert_eq!(t.focused(), Some(t.studio.mixer.name(1)));
    for _ in 0..=pads.len() {
        t.key(Key::Right);
    }
    assert_eq!(t.chosen_track(), 2, "past the last pad");
    assert_eq!(t.focused(), Some(t.studio.mixer.name(2)));
}

#[test]
fn another_song_has_its_drum_strips_closed() {
    let mut t = Test::drum_mixing();
    t.open_pads();
    let song = t.studio.song().clone();
    assert!(t.studio.replace_song(Some(song), &mut t.text));
    assert!(t.studio.mixer.open_pads().is_empty());
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.pad_strips_shown(), 0);
}

#[test]
fn pads_are_measured_only_while_their_strips_show() {
    let mut t = Test::drum_mixing();
    t.studio.update();
    assert!(t.studio.sound.metered_pads().is_empty());
    t.open_pads();
    t.studio.update();
    assert_eq!(t.studio.sound.metered_pads().len(), 1);
    t.shortcut('2');
    t.studio.update();
    assert!(
        t.studio.sound.metered_pads().is_empty(),
        "the Mixer is away"
    );
}

#[test]
fn everything_of_a_pads_strip_fits_in_the_smallest_window() {
    let mut t = Test::drum_mixing();
    t.resize(SMALL);
    t.open_pads();
    let main = t.studio.tree.rect(t.studio.mixer.main().fader);
    let strip = t.strip_for(KICK);
    t.focus_by_key(t.studio.mixer.name(1));
    t.key(Key::Right);
    assert_eq!(t.focused(), Some(strip.name), "and it is brought into view");
    for widget in [
        strip.name,
        strip.pan,
        strip.mute,
        strip.solo,
        strip.fader,
        strip.meter,
    ] {
        assert!(t.is_visible(widget));
        let rect = t.studio.tree.rect(widget);
        assert!(rect.x >= 0.0 && rect.x + rect.w <= main.x, "{rect:?}");
        assert!(rect.y + rect.h <= SMALL.1, "{rect:?}");
    }
    let track = t.studio.tree.rect(t.studio.mixer.strip(1).fader);
    assert_eq!(t.studio.tree.rect(strip.fader).h, track.h.max(main.h));
}

/// How long one frame of scrolling takes on the processor, with 16 tracks and 64 pads open.
/// Run in a release build with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn measure_scrolling_past_64_open_pads() {
    use std::time::Instant;

    let mut t = Test::drum_mixing();
    let (track, _) = t.studio.song().tracks().nth(1).unwrap();
    for note in 0..=127 {
        let song = t.studio.song();
        let pads = song.track(track).unwrap().pads();
        let (count, taken): (usize, Vec<u8>) = {
            let taken: Vec<_> = pads.map(|(_, pad)| pad.info().note).collect();
            (taken.len(), taken)
        };
        if count == 64 {
            break;
        }
        if !taken.contains(&note) {
            let device = song.new_device_id().number();
            let pad = crate::rack::drum_pad(song, 0, note, 0, device);
            let id = song.new_pad_id();
            t.studio.apply(Command::AddPad(track, id, Box::new(pad)));
        }
    }
    for _ in 0..14 {
        t.studio.change_tracks(
            crate::track_list::Request::Add(Track::SYNTH),
            None,
            &mut t.text,
        );
    }
    t.studio.choose_place(1, &mut t.text);
    t.show_mixer();
    t.open_pads();
    assert_eq!(t.pad_strips_shown(), 64);
    assert_eq!(t.studio.song().tracks().count(), 16);
    let point = t.middle(t.studio.mixer.strip(1).fader);
    let mut times = Vec::new();
    for turn in 0..600 {
        let by = if turn / 150 % 2 == 0 { 40.0 } else { -40.0 };
        let start = Instant::now();
        t.send(Event::Scroll {
            point,
            delta: [by, 0.0],
        });
        t.studio.layout(t.size, &mut t.text);
        let mut scene = fq_gfx::Scene::default();
        t.studio.paint(&mut scene);
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "a frame of scrolling: median {:.3} ms, 99th {:.3} ms, worst {:.3} ms",
        times[300], times[594], times[599]
    );
}
