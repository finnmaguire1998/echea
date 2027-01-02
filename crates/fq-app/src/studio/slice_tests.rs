//! Slices a loop onto pads as a person would.

use fq_devices::sampler;
use fq_model::Track;
use fq_ui::tree::{Key, Modifiers};

use super::{drop_tests::write, file_tests::Folder, tests::Test, *};
use crate::{pads::Choice, slicing::Method, track_list::Landing};

const RATE: usize = 48_000;

/// A bar at 120 beats per minute: a thump on each beat.
fn beat() -> Vec<f32> {
    (0..2 * RATE)
        .map(|i| {
            let t = (i % (RATE / 2)) as f32 / RATE as f32;
            0.5 * (-t * 25.0).exp() * (std::f32::consts::TAU * 180.0 * t).cos()
        })
        .collect()
}

/// A song with the loop dropped on it, which makes a sampler track.
fn dropped(folder: &Folder) -> Test {
    let mut t = folder.start();
    let file = write(&folder.join("Beat.wav"), &beat());
    t.drop_and_wait(&[file]);
    t
}

impl Test {
    fn tracks_now(&self) -> usize {
        self.studio.song().tracks().count()
    }

    fn rack(&self) -> &Track {
        self.studio.song().tracks().last().unwrap().1
    }

    fn open_slices(&mut self) {
        assert!(self.choose_in_box(ActionId::SliceToPads));
        assert!(self.studio.shell().is_slice_open());
    }

    fn slice_words(&self) -> String {
        self.studio
            .slice_window()
            .words(&self.studio.tree)
            .to_owned()
    }

    fn choose_cuts(&mut self, method: Method) {
        let place = Method::ALL.iter().position(|other| *other == method);
        self.click_on(self.studio.slice_window().method);
        self.key(Key::Home);
        (0..place.unwrap()).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    fn shift(&mut self, key: Key) {
        self.send(Event::KeyDown {
            key,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            repeat: false,
        });
    }

    /// A point of the picture of the loop, at this share of its width.
    fn over_cuts(&self, share: f32) -> [f32; 2] {
        let area = self.studio.tree.rect(self.studio.slice_window().picture);
        [area.x + area.w * share, area.y + area.h / 2.0]
    }
}

#[test]
fn a_loop_is_cut_at_its_hits_onto_a_new_rack_that_one_undo_takes_away() {
    let folder = Folder::new();
    let mut t = dropped(&folder);
    let before = t.studio.song().clone();
    t.open_slices();
    assert_eq!(t.slice_words(), "4 pieces");
    t.click_on(t.studio.slice_window().slice);
    assert!(!t.studio.shell().is_slice_open());
    assert_eq!(t.tracks_now(), before.tracks().count() + 1);
    let rack = t.rack();
    assert_eq!(rack.kind(), Track::RACK);
    // The loop's own track has the name already.
    assert_eq!(rack.info().name, "Beat 2");
    assert_eq!(rack.pads().count(), 4);
    assert!(rack.pads().all(|(_, pad)| pad.kind() == sampler::ID));
    assert!(rack.pads().all(|(_, pad)| pad.info().cut_by.is_empty()));
    assert_eq!(rack.clips().next().unwrap().1.notes().count(), 4);
    // The loop is not heard twice.
    let old = t.studio.song().tracks().nth(t.tracks_now() - 2).unwrap().1;
    assert!(old.info().muted);
    assert_eq!(t.status(), "“Beat” is muted, so that you hear the pads.");
    assert!(t.undo());
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn the_way_of_cutting_can_be_chosen() {
    let folder = Folder::new();
    let mut t = dropped(&folder);
    t.open_slices();
    for (method, words) in [
        (Method::Equal(8), "8 pieces"),
        (Method::QuarterBeat, "16 pieces"),
        (Method::HalfBeat, "8 pieces"),
        (Method::Beat, "4 pieces"),
        (Method::Hits, "4 pieces"),
    ] {
        t.choose_cuts(method);
        assert_eq!(t.slice_words(), words, "{method:?}");
    }
}

#[test]
fn cuts_are_added_moved_and_removed_by_mouse() {
    let folder = Folder::new();
    let mut t = dropped(&folder);
    t.open_slices();
    // Add one halfway into the first beat.
    let point = t.over_cuts(0.125);
    t.drag(point, point);
    assert_eq!(t.slice_words(), "5 pieces");
    // Drag it on.
    t.drag(t.over_cuts(0.125), t.over_cuts(0.15));
    assert_eq!(t.slice_words(), "5 pieces");
    let at = t.over_cuts(0.15);
    t.send(Event::SecondaryDown {
        point: at,
        modifiers: Modifiers::default(),
    });
    assert_eq!(t.slice_words(), "4 pieces");
    // One that was found can be taken away too, and stays away.
    let at = t.over_cuts(0.5);
    t.send(Event::SecondaryDown {
        point: at,
        modifiers: Modifiers::default(),
    });
    assert_eq!(t.slice_words(), "3 pieces");
}

#[test]
fn cuts_are_added_moved_and_removed_by_keyboard() {
    let folder = Folder::new();
    let mut t = dropped(&folder);
    t.open_slices();
    let picture = t.studio.slice_window().picture;
    while t.focused() != Some(picture) {
        t.key(Key::Tab);
    }
    t.key(Key::Right);
    // A new one halfway to the next.
    t.key(Key::Enter);
    assert_eq!(t.slice_words(), "5 pieces");
    let before = t.studio.slicing.as_ref().unwrap().cuts();
    t.shift(Key::Right);
    assert_eq!(t.slice_words(), "5 pieces");
    assert_ne!(t.studio.slicing.as_ref().unwrap().cuts(), before);
    t.key(Key::Delete);
    assert_eq!(t.slice_words(), "4 pieces");
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_slice_open());
}

#[test]
fn a_piece_can_be_told_to_play_on_and_to_stop() {
    let folder = Folder::new();
    let mut t = dropped(&folder);
    t.open_slices();
    t.click_on(t.studio.slice_window().slice);
    let (id, pad) = t.rack().pads().next().unwrap();
    let own = pad.zone().unwrap().end;
    let frames = pad.zone().unwrap().sound.frames;
    assert!(own < frames);
    t.studio.do_to_pad(id, Choice::PlayOn, &mut t.text);
    let end = |t: &Test| t.studio.song().pad(id).unwrap().zone().unwrap().end;
    assert_eq!(end(&t), frames);
    // It stops where another piece of the loop begins.
    let cut_by = |t: &Test| t.studio.song().pad(id).unwrap().info().cut_by.len();
    assert_eq!(cut_by(&t), 3);
    t.studio.do_to_pad(id, Choice::PlayOn, &mut t.text);
    assert_eq!(end(&t), own);
    assert_eq!(cut_by(&t), 0);
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let folder = Folder::new();
    let mut t = dropped(&folder);
    t.resize(crate::SMALLEST_WINDOW);
    t.open_slices();
    let window = t.studio.slice_window();
    for id in [
        window.method,
        window.ending,
        window.sensitivity,
        window.picture,
        window.close,
        window.slice,
    ] {
        let rect = t.studio.tree.rect(id);
        assert!(t.is_visible(id));
        assert!(rect.x >= 0.0 && rect.x + rect.w <= t.size.w);
        assert!(rect.y >= 0.0 && rect.y + rect.h <= t.size.h);
    }
}

#[test]
fn a_clip_of_sound_is_sliced_where_it_is_on_the_timeline() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Beat.wav"), &beat());
    // Dropped on the empty timeline, it makes a track of sound.
    let below = t
        .studio
        .tracks
        .list
        .landing_area(&t.studio.tree, Landing::New);
    let after = t
        .studio
        .tracks
        .list
        .clip_area(&t.studio.tree, 0, 0..fq_time::bar_start(1));
    let point = [after.unwrap().x + 20.0, below.y + below.h / 2.0];
    t.drop_at(&[file], Some(point));
    t.wait_for_sounds();
    assert!(t.rack().is_sound(), "{}", t.rack().kind());
    let (_, clip) = t.rack().sound_clips().next().unwrap();
    let at = clip.times.start;
    t.open_slices();
    t.click_on(t.studio.slice_window().slice);
    assert_eq!(t.rack().kind(), Track::RACK);
    assert_eq!(t.rack().pads().count(), 4);
    let (_, notes) = t.rack().clips().next().unwrap();
    assert_eq!(notes.times().start, at);
}

#[test]
fn a_track_with_more_on_it_than_the_loop_is_not_muted() {
    let folder = Folder::new();
    let mut t = dropped(&folder);
    let id = t.studio.song().tracks().last().unwrap().0;
    let end = (t.studio.song().track(id).unwrap().clips())
        .map(|(_, clip)| clip.times().end())
        .max()
        .unwrap_or(0);
    // A second clip with something to play, after the first.
    let start = end + fq_time::bar_start(4);
    let clip = t.studio.song().new_clip_id();
    let times = fq_model::ClipTimes::new(start, fq_time::bar_start(1));
    let add = Command::AddClip(id, clip, Box::new(fq_model::Clip::new(times)));
    assert!(t.studio.one_step(vec![add]));
    let note = fq_model::Note {
        pitch: 48,
        start: 0,
        length: 480,
        velocity: 100,
    };
    let note_id = t.studio.song().new_note_id();
    assert!(
        t.studio
            .one_step(vec![Command::AddNote(clip, note_id, note)])
    );
    t.open_slices();
    t.click_on(t.studio.slice_window().slice);
    assert!(!t.studio.song().track(id).unwrap().info().muted);
    assert!(t.status().ends_with("Mute it to hear the pads alone."));
}
