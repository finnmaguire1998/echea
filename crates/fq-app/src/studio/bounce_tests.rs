//! Bounces and freezes tracks as a person would, with real files.

use std::thread;

use fq_devices::sampler;
use fq_model::{ClipId, ClipTimes, Track, TrackId};
use fq_ui::tree::Key;

use crate::export::HELD;

use super::{file_tests::Folder, tests::Test, *};

/// The app with one note, at the highest tempo so that the tests are quick.
fn start(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    t
}

impl Test {
    fn bounce_act(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Waits until the render is over, and every sound that the song plays is read.
    fn wait_for_render(&mut self) {
        let started = Instant::now();
        while self.studio.render.is_some() || self.studio.loader.is_busy() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(5));
            self.studio.update();
        }
        self.studio.update();
        self.studio.layout(self.size, &mut self.text);
    }

    fn do_and_settle(&mut self, action: ActionId) {
        self.bounce_act(action);
        self.wait_for_render();
    }

    fn track_ids(&self) -> Vec<TrackId> {
        self.studio.song().tracks().map(|(id, _)| id).collect()
    }

    fn the_track(&self, place: usize) -> &Track {
        let (_, track) = self.studio.song().tracks().nth(place).unwrap();
        track
    }
}

/// Whether the loader has the sound of every file on the timeline.
fn are_read(t: &Test) -> bool {
    let mut files = t.studio.song().timeline_files();
    files.all(|file| t.studio.loader.sounds().long(&file.file).is_some())
}

#[test]
fn bouncing_makes_a_track_of_sound_and_mutes_the_source_as_one_step() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let before = t.studio.song().clone();
    t.do_and_settle(ActionId::Bounce);
    assert_eq!(t.track_ids().len(), 2);
    assert!(t.the_track(0).info().muted);
    let made = t.the_track(1);
    assert!(made.is_sound() && !made.info().muted);
    assert_eq!(made.info().name, "Track 1 bounce");
    assert_eq!(made.sound_clips().count(), 1);
    assert_eq!(
        made.info().volume_db,
        before.tracks().next().unwrap().1.info().volume_db
    );
    assert!(are_read(&t));
    t.bounce_act(ActionId::Undo);
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn a_frozen_track_can_be_unfrozen_exactly_and_shows_when_it_is_out_of_date() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let id = t.track_ids()[0];
    let before = t.studio.song().clone();
    t.do_and_settle(ActionId::Freeze);
    assert!(t.the_track(0).frozen().is_some());
    assert!(!t.studio.song().is_stale(id));
    assert!(are_read(&t));
    assert!(t.studio.song().playable().track(id).unwrap().is_sound());

    // A change to the notes leaves the frozen sound in place, and out of date.
    t.click(64, 4);
    assert!(t.studio.song().is_stale(id));
    t.do_and_settle(ActionId::FreezeAgain);
    assert!(!t.studio.song().is_stale(id));

    t.do_and_settle(ActionId::Freeze);
    assert!(t.the_track(0).frozen().is_none());
    assert_eq!(t.track_ids(), [id]);
    // The added note is still there, and taking it back gives the song as it was.
    t.bounce_act(ActionId::Undo);
    t.bounce_act(ActionId::Undo);
    t.bounce_act(ActionId::Undo);
    t.bounce_act(ActionId::Undo);
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn escape_cancels_a_render_and_changes_nothing() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let before = t.studio.song().clone();
    HELD.set(true);
    t.bounce_act(ActionId::Bounce);
    HELD.set(false);
    assert!(
        t.status().starts_with("Bouncing “Track 1”: "),
        "{}",
        t.status()
    );
    t.bounce_act(ActionId::Freeze);
    assert!(t.status().contains("press Escape"), "one at a time");
    t.key(Key::Escape);
    assert!(t.studio.render.is_none());
    assert_eq!(t.status(), "Cancelled.");
    t.wait_for_render();
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn a_render_can_be_cancelled_by_mouse() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let before = t.studio.song().clone();
    for by_button in [true, false] {
        HELD.set(true);
        t.bounce_act(ActionId::Bounce);
        HELD.set(false);
        if by_button {
            t.click_on(t.studio.ids.share);
        } else {
            t.bounce_act(ActionId::Export);
        }
        assert!(t.studio.render.is_none(), "by button: {by_button}");
        assert_eq!(t.status(), "Cancelled.");
    }
    t.wait_for_render();
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn the_file_of_an_instrument_can_become_a_drum_pad() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.do_and_settle(ActionId::MakeInstrument);
    t.do_and_settle(ActionId::MakeDrumPad);
    let (_, pad) = t.the_track(2).pads().next().expect("it has a pad");
    assert_eq!(
        pad.zone().map(|zone| &zone.sound),
        t.the_track(1).zone().map(|zone| &zone.sound)
    );
}

#[test]
fn a_track_becomes_an_instrument_and_one_file_becomes_a_drum_pad() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.do_and_settle(ActionId::MakeInstrument);
    assert_eq!(t.track_ids().len(), 2);
    assert_eq!(t.the_track(1).kind(), sampler::ID);
    assert!(t.the_track(1).zone().is_some());
    t.bounce_act(ActionId::Undo);

    t.do_and_settle(ActionId::Bounce);
    t.do_and_settle(ActionId::MakeDrumPad);
    let drums = t.the_track(2);
    assert_eq!(drums.kind(), Track::RACK);
    let (_, pad) = drums.pads().next().unwrap();
    assert_eq!(pad.info().note, 36);
    assert!(pad.zone().is_some());
    assert!(t.the_track(1).info().muted);
}

#[test]
fn copied_clips_are_pasted_as_what_they_sounded_like() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let clip = t.studio.tracks.clip.unwrap();
    t.studio.select_clips(Some(clip), vec![clip], &mut t.text);
    t.studio.clip_action(NoteAction::Copy, &mut t.text);
    t.do_and_settle(ActionId::PasteAsSound);
    assert_eq!(t.track_ids().len(), 2);
    let made = t.the_track(1);
    assert!(made.is_sound());
    assert_eq!(made.sound_clips().count(), 1);
    assert!(are_read(&t));
    assert_eq!(
        t.the_track(0).clips().count(),
        1,
        "the source is left alone"
    );
}

fn clips_of(t: &Test, place: usize) -> Vec<ClipId> {
    let track = t.the_track(place);
    (track.clips().map(|(id, _)| id))
        .chain(track.sound_clips().map(|(id, _)| id))
        .collect()
}

#[test]
fn clips_of_notes_and_of_sound_join_into_one() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let bar = fq_time::bar_start(1);
    let first = clips_of(&t, 0)[0];
    let later = Clip::new(ClipTimes::new(4 * bar, bar));
    let id = t.studio.song().new_clip_id();
    let track = t.track_ids()[0];
    t.studio.apply(Command::AddClip(track, id, Box::new(later)));
    t.studio
        .select_clips(Some(first), vec![first, id], &mut t.text);
    t.bounce_act(ActionId::JoinClips);
    assert_eq!(clips_of(&t, 0).len(), 1);
    assert_eq!(
        t.the_track(0).clips().next().unwrap().1.times().length,
        5 * bar
    );

    // Two clips of sound become one, in a new file.
    t.do_and_settle(ActionId::Bounce);
    let sound = clips_of(&t, 1)[0];
    let (_, clip) = t.the_track(1).sound_clips().next().unwrap();
    let mut again = clip.clone();
    again.times.start = 16 * bar;
    let second = t.studio.song().new_clip_id();
    let track = t.track_ids()[1];
    t.studio
        .apply(Command::AddSoundClip(track, second, Box::new(again)));
    t.wait_for_render();
    let old_file = t
        .the_track(1)
        .sound_clips()
        .next()
        .unwrap()
        .1
        .sound
        .file
        .clone();
    t.studio
        .select_clips(Some(sound), vec![sound, second], &mut t.text);
    t.do_and_settle(ActionId::JoinClips);
    let clips: Vec<_> = t.the_track(1).sound_clips().collect();
    assert_eq!(clips.len(), 1);
    assert_ne!(clips[0].1.sound.file, old_file);
    assert!(are_read(&t));
}

#[test]
fn a_track_of_sound_cannot_be_frozen() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.do_and_settle(ActionId::Bounce);
    t.bounce_act(ActionId::Freeze);
    assert!(t.the_track(1).frozen().is_none());
    assert!(t.studio.render.is_none());
}

/// A second track with nothing on it, and one note held on the first.
fn two_tracks(folder: &Folder) -> Test {
    let mut t = start(folder);
    t.bounce_act(ActionId::AddTrack(Track::SYNTH));
    t.studio.update();
    t
}

/// The sound has had this many gaps in all, and this is what happens next.
fn overload(t: &mut Test, gaps: u64, now: Instant) {
    t.device.0.borrow_mut().stats.late_callbacks = gaps;
    t.studio.sound.output_mut().catch_up();
    t.studio.follow_overload(now);
}

#[test]
fn an_overload_names_the_heaviest_track_and_offers_to_freeze_it() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    let heavy = t.track_ids()[0];
    t.bounce_act(ActionId::Play);
    t.studio.update();
    t.device.record(4_800);
    t.studio.update();
    let start = Instant::now();
    overload(&mut t, 1, start);
    t.device.record(48_000);
    overload(&mut t, 2, start + Duration::from_millis(600));
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.status(), "Overloaded. “Track 1” is the heaviest track.");
    t.click_on(t.studio.ids.share);
    t.wait_for_render();
    assert!(t.studio.song().track(heavy).unwrap().frozen().is_some());
}

#[test]
fn one_gap_alone_names_no_track() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    t.bounce_act(ActionId::Play);
    t.studio.update();
    t.device.record(4_800);
    t.studio.update();
    let start = Instant::now();
    overload(&mut t, 1, start);
    t.device.record(48_000);
    overload(&mut t, 1, start + Duration::from_millis(600));
    t.studio.refresh();
    assert!(!t.status().starts_with("Overloaded."));
}

#[test]
fn a_second_gap_that_comes_late_still_names_a_track() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    t.bounce_act(ActionId::Play);
    t.studio.update();
    t.device.record(4_800);
    t.studio.update();
    let start = Instant::now();
    overload(&mut t, 1, start);
    t.device.record(48_000);
    overload(&mut t, 1, start + Duration::from_millis(600));
    overload(&mut t, 2, start + Duration::from_millis(1500));
    t.studio.refresh();
    assert!(t.status().starts_with("Overloaded."), "{}", t.status());
}

#[test]
fn gaps_that_are_far_apart_still_name_a_track() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    t.bounce_act(ActionId::Play);
    t.studio.update();
    t.device.record(4_800);
    t.studio.update();
    let start = Instant::now();
    overload(&mut t, 1, start);
    t.device.record(48_000);
    overload(&mut t, 1, start + Duration::from_millis(1600));
    let second = start + Duration::from_secs(4);
    overload(&mut t, 2, second);
    t.device.record(48_000);
    overload(&mut t, 2, second + Duration::from_millis(600));
    t.studio.refresh();
    assert!(t.status().starts_with("Overloaded."), "{}", t.status());
}

#[test]
fn clips_copied_in_another_song_are_not_pasted_as_sound() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let clip = t.studio.tracks.clip.unwrap();
    t.studio.select_clips(Some(clip), vec![clip], &mut t.text);
    t.studio.clip_action(NoteAction::Copy, &mut t.text);
    assert!(t.studio.copied_track().is_some());
    let other = t.studio.song().clone();
    assert!(t.studio.replace_song(Some(other), &mut t.text));
    assert_eq!(t.studio.copied_track(), None);
}

#[test]
fn clips_that_change_while_they_are_joined_are_left_alone() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.do_and_settle(ActionId::Bounce);
    let (track, first) = (t.track_ids()[1], clips_of(&t, 1)[0]);
    let mut second = t.studio.song().sound_clip(first).unwrap().clone();
    second.times.start += 64 * TICKS_PER_QUARTER;
    let id = t.studio.song().new_clip_id();
    t.studio
        .apply(Command::AddSoundClip(track, id, Box::new(second.clone())));
    t.studio
        .select_clips(Some(first), vec![first, id], &mut t.text);
    HELD.set(true);
    t.bounce_act(ActionId::JoinClips);
    HELD.set(false);
    second.times.start += TICKS_PER_QUARTER;
    t.studio.apply(Command::RemoveClip(id));
    t.studio
        .apply(Command::AddSoundClip(track, id, Box::new(second.clone())));
    let changed = t.studio.song().clone();
    t.studio.release_render();
    t.wait_for_render();
    assert_eq!(t.studio.song(), &changed);
}
