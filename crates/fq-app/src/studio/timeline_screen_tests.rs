//! What a person does with sound files on the timeline, one test for each row of echea #106.

use std::{fs, slice::from_ref, time::Instant};

use fq_gfx::{Primitive, Rect, Scene};

use fq_model::{Clip, ClipTimes, LoopRange, Note, SoundClip, SoundFile, SoundTimes, Track};
use fq_time::{TICKS_PER_QUARTER, Tempo, bar_start};
use fq_ui::{
    look::Theme,
    tabs::Tabs,
    tree::{Key, Modifiers},
};

use super::{
    drop_tests::{kick, wav, write},
    file_tests::{Folder, create},
    tests::Test,
    *,
};
use crate::{loader::Trouble, timeline::FileState, wave_view};

const BAR: i64 = 4 * TICKS_PER_QUARTER;

/// A folder, and the app saved in it, so that there is somewhere to keep sounds.
fn start() -> (Folder, Test) {
    let folder = Folder::new();
    let t = folder.start();
    (folder, t)
}

impl Test {
    /// A point of the timeline: in the row at this place, over this tick.
    fn over(&self, place: usize, tick: i64) -> [f32; 2] {
        let list = &self.studio.tracks.list;
        let area = list.clip_area(&self.studio.tree, place, tick..tick + BAR);
        let area = area.expect("the tracks are in view");
        [area.x + 0.5, area.y + area.h / 2.0]
    }

    /// Below the last track, on the timeline.
    fn under_all(&self, tick: i64) -> [f32; 2] {
        let [x, _] = self.over(0, tick);
        let [_, y] = self.below_tracks();
        [x, y]
    }

    /// What the label says once the files have been read.
    fn sign_once_read(&mut self, files: &[PathBuf], point: [f32; 2]) -> String {
        self.sign_at(files, point);
        self.wait_for_sounds();
        self.sign_at(files, point)
    }

    fn drop_sound(&mut self, file: &PathBuf, point: [f32; 2]) {
        self.drop_at(from_ref(file), Some(point));
        self.wait_for_sounds();
    }

    /// Each sound track's name, and where its clips start and end.
    fn sounds(&self) -> Vec<(String, Vec<(i64, i64)>)> {
        let song = self.studio.song();
        let tracks = song.tracks().filter(|(_, track)| track.is_sound());
        tracks
            .map(|(_, track)| {
                let places = track.sound_places(song.tempo());
                let places = places.map(|(_, _, ticks)| (ticks.start, ticks.end));
                let mut places: Vec<_> = places.collect();
                places.sort_unstable();
                (track.info().name.clone(), places)
            })
            .collect()
    }

    fn clip_starts(&self) -> Vec<(String, Vec<i64>)> {
        let sounds = self.sounds().into_iter();
        let starts = |places: Vec<(i64, i64)>| places.into_iter().map(|(start, _)| start);
        sounds
            .map(|(name, places)| (name, starts(places).collect()))
            .collect()
    }

    fn sound_clip_count(&self) -> usize {
        self.sounds().iter().map(|(_, places)| places.len()).sum()
    }

    fn tab_names(&mut self) -> Vec<String> {
        let tabs = self.studio.tree.get::<Tabs>(self.studio.ids.tabs);
        tabs.expect("this widget is the tabs").names().to_vec()
    }

    /// Puts a file on a new sound track at bar 1 and shows its clip.
    pub(super) fn with_clip(folder: &Folder, seconds: usize) -> Self {
        let mut t = folder.start();
        let file = write(&folder.join("Vocal.wav"), &long(seconds));
        let point = t.under_all(0);
        t.drop_sound(&file, point);
        t
    }

    fn chosen_clip_start(&self) -> i64 {
        let clip = self.studio.tracks.clip.expect("a clip is chosen");
        let song = self.studio.song();
        super::tracks::place_of_clip(song, clip).unwrap().start
    }
}

/// A quiet tone of this many seconds.
fn long(seconds: usize) -> Vec<f32> {
    let frames = seconds * 48_000;
    (0..frames).map(|i| 0.2 * (i as f32 * 0.02).sin()).collect()
}

fn named(expected: &[(&str, &[i64])]) -> Vec<(String, Vec<i64>)> {
    let own = |(name, starts): &(&str, &[i64])| ((*name).to_owned(), starts.to_vec());
    expected.iter().map(own).collect()
}

#[test]
fn a_file_dragged_over_the_timeline_says_where_it_lands_and_lands_there() {
    let (folder, mut t) = start();
    let file = write(&folder.join("Vocal.wav"), &long(1));
    // A little after the grid line, which it starts on.
    let point = t.under_all(4 * BAR + 100);
    let label = t.sign_once_read(from_ref(&file), point);
    assert_eq!(label, "New track: “Vocal” at bar 5");
    assert!(t.sounds().is_empty(), "nothing changes until it is let go");
    t.drop_sound(&file, point);
    assert_eq!(t.clip_starts(), named(&[("Vocal", &[4 * BAR])]));
    assert_eq!(t.studio.song().tracks().count(), 2);
    assert!(t.undo());
    assert!(t.sounds().is_empty());
    assert_eq!(t.studio.song().tracks().count(), 1);
    assert!(!t.undo(), "one drop is one step");
}

#[test]
fn a_file_dropped_on_a_sound_track_makes_a_clip_there_and_cuts_what_it_covers() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 10);
    let before = t.sounds();
    let [(_, places)] = &before[..] else {
        panic!("one sound track, not {before:?}");
    };
    let [(_, end)] = places[..] else { panic!() };
    let file = write(&folder.join("Shout.wav"), &long(1));
    let point = t.over(1, BAR);
    let label = t.sign_once_read(from_ref(&file), point);
    assert_eq!(label, "“Shout” on Vocal at bar 2");
    t.drop_sound(&file, point);
    let [(name, places)] = &t.sounds()[..] else {
        panic!("still one sound track");
    };
    assert_eq!(name, "Vocal");
    // The old clip is on both sides of the new one.
    assert_eq!(places.len(), 3, "{places:?}");
    assert_eq!(places[0], (0, BAR));
    assert_eq!(places[1].0, BAR);
    assert_eq!(places[2].0, places[1].1);
    assert_eq!(places[2].1, end);
    assert!(t.undo());
    assert_eq!(t.sounds(), before);
}

#[test]
fn a_file_dropped_on_a_notes_track_or_below_makes_a_sound_track_there() {
    let (folder, mut t) = start();
    t.add_track();
    let first = write(&folder.join("First.wav"), &long(1));
    let point = t.over(0, 2 * BAR);
    assert_eq!(
        t.sign_once_read(from_ref(&first), point),
        "New track: “First” at bar 3"
    );
    t.drop_sound(&first, point);
    let second = write(&folder.join("Second.wav"), &long(1));
    let point = t.under_all(0);
    t.drop_sound(&second, point);
    let order: Vec<_> = t.names();
    assert_eq!(order, ["Track 1", "First", "Track 2", "Second"]);
}

#[test]
fn several_files_make_a_sound_track_each_from_one_start_as_one_step() {
    let (folder, mut t) = start();
    let files = [
        write(&folder.join("Bass.wav"), &long(1)),
        write(&folder.join("Drums.wav"), &long(2)),
    ];
    let point = t.under_all(BAR);
    assert_eq!(t.sign_once_read(&files, point), "2 new tracks at bar 2");
    t.drop_at(&files, Some(point));
    t.wait_for_sounds();
    let expected = named(&[("Bass", &[BAR]), ("Drums", &[BAR])]);
    assert_eq!(t.clip_starts(), expected);
    assert!(t.undo());
    assert!(t.sounds().is_empty());
    assert!(!t.undo());
}

#[test]
fn a_file_dropped_on_a_track_name_is_still_played_by_notes() {
    let (folder, mut t) = start();
    let file = write(&folder.join("Kick.wav"), &kick());
    let point = t.below_tracks();
    let label = t.sign_at(from_ref(&file), point);
    assert_eq!(label, "New track: play “Kick” as notes");
    t.drop_sound(&file, point);
    assert!(t.sounds().is_empty());
    assert_eq!(t.studio.song().tracks().count(), 2);
}

#[test]
fn the_add_track_menu_puts_a_file_in_the_song_at_the_cursor() {
    let (folder, mut t) = start();
    let file = write(&folder.join("Vocal.wav"), &long(1));
    t.studio.tracks.list.timeline().set_cursor(2 * BAR);
    t.add_with(2);
    let request = t.studio.next_request();
    assert!(request.is_some(), "it asks for files");
    t.reply(Reply::Paths(vec![file]));
    t.wait_for_sounds();
    assert_eq!(t.clip_starts(), named(&[("Vocal", &[2 * BAR])]));
}

#[test]
fn the_loop_grows_in_whole_bars_to_fit_the_first_sound_of_an_empty_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    let clips: Vec<_> = t
        .studio
        .song()
        .tracks()
        .flat_map(|(_, t)| t.clips())
        .map(|c| c.0)
        .collect();
    for clip in clips {
        t.studio.apply(Command::RemoveClip(clip));
    }
    t.studio.history.end_step();
    t.studio.refresh();
    let old = t.studio.song().loop_range();
    let file = write(&folder.join("Vocal.wav"), &long(20));
    let point = t.under_all(0);
    t.drop_sound(&file, point);
    let new = t.studio.song().loop_range();
    let [(_, places)] = &t.sounds()[..] else {
        panic!()
    };
    let end = places[0].1;
    let loop_end = new.start + new.length;
    assert!(loop_end >= end && loop_end - BAR < end, "{new:?} {end}");
    assert_eq!(loop_end % BAR, 0);
    assert!(t.undo());
    assert_eq!(t.studio.song().loop_range(), old);
}

#[test]
fn a_clip_moves_copies_and_goes_with_the_keys_and_each_is_one_step() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    let first = t.sounds();
    t.focus(t.row(1)[4]);
    // Option and an arrow, as for a clip of notes.
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    t.key_with(Key::Right, option);
    assert!(t.chosen_clip_start() > 0);
    assert!(t.undo());
    assert_eq!(t.sounds(), first);

    t.do_it(ActionId::Note(NoteAction::Duplicate));
    assert_eq!(t.sound_clip_count(), 2);
    assert!(t.undo());
    assert_eq!(t.sounds(), first);

    t.do_it(ActionId::Note(NoteAction::Copy));
    t.studio.tracks.list.timeline().set_cursor(8 * BAR);
    t.do_it(ActionId::Note(NoteAction::Paste));
    assert_eq!(t.clip_starts(), named(&[("Vocal", &[0, 8 * BAR])]));
    assert!(t.undo());

    t.do_it(ActionId::DeleteClip);
    assert_eq!(t.sound_clip_count(), 0);
    assert!(t.undo());
    assert_eq!(t.sounds(), first);

    // Cut takes it away as one step, and Paste brings it back.
    t.do_it(ActionId::Note(NoteAction::Cut));
    assert_eq!(t.sound_clip_count(), 0);
    assert!(t.undo());
    assert_eq!(t.sounds(), first);
    t.do_it(ActionId::Note(NoteAction::Cut));
    t.studio.tracks.list.timeline().set_cursor(4 * BAR);
    t.do_it(ActionId::Note(NoteAction::Paste));
    assert_eq!(t.clip_starts(), named(&[("Vocal", &[4 * BAR])]));
}

#[test]
fn a_clip_is_dragged_to_another_sound_track_but_not_onto_notes() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    let file = write(&folder.join("Other.wav"), &long(1));
    let point = t.under_all(8 * BAR);
    t.drop_sound(&file, point);
    let before = t.sounds();
    // From the first sound track to the second, held by its middle rather than an edge.
    let from = t.over(1, BAR / 2);
    let to = t.over(2, 2 * BAR + BAR / 2);
    t.drag(from, to);
    assert_eq!(t.clip_starts()[1].1.len(), 2, "{:?}", t.sounds());
    assert!(t.clip_starts()[0].1.is_empty());
    assert!(t.undo());
    assert_eq!(t.sounds(), before);
    // Over the synth, it stays on a sound track.
    let from = t.over(1, BAR / 2);
    let to = t.over(0, 2 * BAR + BAR / 2);
    t.drag(from, to);
    assert_eq!(t.sound_clip_count(), 2);
    let song = t.studio.song();
    let (_, synth) = song.tracks().next().unwrap();
    assert_eq!(synth.sound_clips().count(), 0);
}

#[test]
fn a_clip_moves_to_another_sound_track_with_the_arrow_keys() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    let file = write(&folder.join("Other.wav"), &long(1));
    let point = t.under_all(8 * BAR);
    t.drop_sound(&file, point);
    let before = t.sounds();
    let at = t.over(1, 0);
    t.studio.choose_place(1, &mut t.text);
    t.click_at(at);
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    t.key_with(Key::Down, option);
    assert!(t.clip_starts()[0].1.is_empty(), "{:?}", t.sounds());
    assert_eq!(t.clip_starts()[1].1.len(), 2);
    assert!(t.undo());
    assert_eq!(t.sounds(), before);
}

#[test]
fn a_chosen_clip_of_sound_has_a_wave_tab_and_no_instrument() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 10);
    assert_eq!(t.tab_names(), ["Wave", "Sound", "Mixer"]);
    assert_eq!(t.status(), "Drag a clip to move it. Press Space to play.");
    t.studio.show_panel(0, true);
    t.studio.layout(t.size, &mut t.text);
    let view = t.studio.tree.get::<wave_view::WaveView>(t.studio.ids.wave);
    let shown = view.unwrap().shown().expect("the clip is shown").clone();
    assert_eq!(shown.name, "Vocal.wav");
    assert_eq!(shown.rate, 48_000);
    assert!((shown.seconds - 10.0).abs() < 0.01);
    assert!(matches!(shown.state, FileState::Ready(_)));
    // A click in the shape moves the cursor, and changes nothing.
    let area = t.studio.tree.rect(t.studio.ids.wave);
    let point = [area.x + area.w / 2.0, area.y + area.h * 0.7];
    t.drag(point, point);
    let cursor = t.studio.tracks.list.timeline().cursor();
    let end = t.sounds()[0].1[0].1;
    assert!(
        cursor > end / 3 && cursor < 2 * end / 3,
        "{cursor} of {end}"
    );

    t.studio.show_panel(1, true);
    t.studio.layout(t.size, &mut t.text);
    assert!(!t.studio.sound_panel.has_instrument());
    // On a track with notes, the first tab is the notes again.
    t.studio.choose_place(0, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.tab_names(), ["Notes", "Sound", "Mixer"]);
}

#[test]
fn record_and_the_keys_say_that_a_sound_track_takes_no_notes() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 1);
    let song = t.studio.song().clone();
    t.command_shift_k();
    t.do_it(ActionId::Record);
    assert_eq!(t.status(), super::live::NO_NOTES_HERE);
    t.play('a');
    t.lift('a');
    assert_eq!(t.status(), super::live::NO_NOTES_HERE);
    assert_eq!(*t.studio.song(), song);
}

#[test]
fn an_instrument_chosen_on_a_sound_track_goes_on_a_new_track() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 1);
    t.studio.choose_place(1, &mut t.text);
    t.studio.toggle_instruments();
    t.studio.open_tab(crate::instruments::INSTRUMENTS_TAB);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let words = t.studio.instruments.sounds_words_now(&t.studio.tree);
    assert_eq!(words, super::panel::NEW_TRACK);
    let item = crate::instruments::items(&[])
        .into_iter()
        .find(|item| item.kind == Track::SYNTH)
        .unwrap();
    t.studio.use_sound(item, &mut t.text);
    assert_eq!(t.studio.song().tracks().count(), 3);
    assert_eq!(t.sound_clip_count(), 1);
}

#[test]
fn a_clip_is_as_long_as_its_sound_at_any_tempo_and_zoom() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 10);
    for bpm in [40.0, 120.0, 131.7, 300.0] {
        t.studio.apply(Command::SetTempo(Tempo::new(bpm).unwrap()));
        t.studio.history.end_step();
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        let seconds = 10.0;
        let ticks = (seconds * bpm / 60.0 * TICKS_PER_QUARTER as f64).round() as i64;
        let end = t.sounds()[0].1[0].1;
        assert!((end - ticks).abs() <= 1, "{bpm}: {end} and {ticks}");
        for zoom in [0.2, 1.0, 8.0] {
            let point = t.over(1, 0);
            let amount = [zoom, 1.0];
            t.send(Event::Zoom { point, amount });
            t.studio.layout(t.size, &mut t.text);
            let list = &t.studio.tracks.list;
            let area = list.clip_area(&t.studio.tree, 1, 0..ticks);
            let area = area.expect("the clip is in view");
            let mut scene = Scene::default();
            t.studio.paint(&mut scene);
            // The clip's box, as it is drawn: a point short of its end, to leave a gap. The
            // timeline stops 12 points short at its right edge, where a long one is cut off.
            let strip = t.studio.tree.rect(t.studio.ids.song);
            let cut_off = area.x + area.w > strip.x + strip.w - 13.0;
            let allowed = if cut_off { -1.0..=13.0 } else { 0.0..=2.0 };
            let is_box = |r: Rect| {
                let short = area.x + area.w - (r.x + r.w);
                r.h >= 30.0 && (r.x - area.x).abs() <= 1.0 && allowed.contains(&short)
            };
            let quads: Vec<_> = scene
                .items()
                .filter_map(|(item, clip)| match item {
                    Primitive::Quad { rect, .. } => Some(rect.intersect(clip)),
                    _ => None,
                })
                .collect();
            assert!(
                quads.iter().any(|r| is_box(*r)),
                "{bpm} {zoom}: nothing drawn at {area:?}"
            );
        }
    }
}

/// A saved song with this file on a sound track at two places.
fn saved(folder: &Folder, bytes: &[u8]) -> (PathBuf, String) {
    let audio = fq_media::read(bytes).unwrap();
    let other = create(&folder.join("Other.echea"), &Song::default()).unwrap();
    let file = other.media().add(bytes, "wav").unwrap();
    other.close().unwrap();
    let sound = SoundFile {
        file: file.clone(),
        name: "Guitar.wav".into(),
        sample_rate: audio.sample_rate,
        frames: audio.left.len() as u64,
    };
    let mut song = Song::default();
    let mut info = song.new_track_info();
    info.name = "Guitars".into();
    let clip = |start| SoundClip {
        times: SoundTimes::whole(start, &sound),
        sound: sound.clone(),
    };
    let first = song.new_clip_id();
    let track = Track::new(info, song.new_device_id())
        .with_kind(Track::SOUND)
        .with_sound_clip(first, clip(0))
        .with_sound_clip(ClipId::new(9), clip(bar_start(4)));
    let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
    song.apply(add).unwrap();
    let place = folder.join("Tune.echea");
    let project = create(&place, &song).unwrap();
    assert_eq!(project.media().add(bytes, "wav").unwrap(), file);
    project.close().unwrap();
    (place, file)
}

impl Test {
    fn wave(&mut self) -> wave_view::Shown {
        self.studio.choose_place(1, &mut self.text);
        self.studio.show_panel(0, true);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
        let view = self
            .studio
            .tree
            .get::<wave_view::WaveView>(self.studio.ids.wave);
        view.unwrap().shown().expect("a clip is chosen").clone()
    }

    fn find_the_file(&mut self, file: PathBuf) {
        self.do_it(ActionId::FindSound);
        assert!(self.studio.next_request().is_some(), "it asks for a file");
        self.reply(Reply::Paths(vec![file]));
        self.wait_for_sounds();
    }
}

#[test]
fn a_file_being_read_is_said_to_be() {
    let folder = Folder::new();
    let (project, _) = saved(&folder, &wav(48_000, &long(5)));
    let mut t = folder.start();
    t.open(project);
    // Nothing has been taken from the thread that reads, so this cannot have arrived.
    assert!(matches!(t.wave().state, FileState::Reading));
    t.wait_for_sounds();
    assert!(matches!(t.wave().state, FileState::Ready(_)));
}

#[test]
fn a_missing_file_keeps_its_place_until_it_is_found() {
    let folder = Folder::new();
    let bytes = wav(48_000, &long(2));
    let (project, file) = saved(&folder, &bytes);
    fs::remove_file(project.join("media").join(&file)).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    assert_eq!(t.studio.loader.trouble(&file), Some(Trouble::Missing));
    assert!(matches!(t.wave().state, FileState::Missing));
    assert_eq!(t.sound_clip_count(), 2);

    let again = folder.join("Guitar.wav");
    fs::write(&again, &bytes).unwrap();
    t.find_the_file(again);
    assert!(matches!(t.wave().state, FileState::Ready(_)));
    assert_eq!(t.studio.loader.trouble(&file), None);
    assert_eq!(t.sound_clip_count(), 2);
    assert!(t.status().contains("back in 2 clips"), "{}", t.status());
}

#[test]
fn another_file_takes_the_place_of_a_missing_one_in_every_clip_as_one_step() {
    let folder = Folder::new();
    let (project, file) = saved(&folder, &wav(48_000, &long(2)));
    fs::remove_file(project.join("media").join(&file)).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    t.wave();
    let other = write(&folder.join("Take 2.wav"), &long(3));
    t.find_the_file(other);
    let names = |t: &Test| -> Vec<String> {
        let clips = t.studio.song().tracks().flat_map(|(_, t)| t.sound_clips());
        clips.map(|(_, clip)| clip.sound.name.clone()).collect()
    };
    assert_eq!(names(&t), ["Take 2.wav", "Take 2.wav"]);
    let line = "“Take 2.wav” now plays in 2 clips instead of “Guitar.wav”.";
    assert_eq!(t.status(), line);
    assert!(t.undo());
    assert_eq!(names(&t), ["Guitar.wav", "Guitar.wav"]);
    assert!(!t.undo());
}

#[test]
fn a_clip_is_copied_with_option_and_ignores_the_grid_with_command() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    let first = t.sounds();
    let from = t.over(1, 0);
    let from = [from[0] + 20.0, from[1]];
    let to = t.over(1, 4 * BAR);
    let to = [to[0] + 20.0, to[1]];
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.send(Event::ModifiersChanged(option));
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.clip_starts(), named(&[("Vocal", &[0, 4 * BAR])]));
    assert!(t.undo());
    assert_eq!(t.sounds(), first);

    let command = Modifiers {
        command: true,
        ..Modifiers::default()
    };
    t.down(from);
    let to = [to[0] + 3.0, to[1]];
    t.send(Event::PointerMove { point: to });
    t.send(Event::ModifiersChanged(command));
    t.send(Event::PointerUp { point: to });
    let [(_, places)] = &t.sounds()[..] else {
        panic!("one sound track");
    };
    let start = places[0].0;
    assert!(start > 4 * BAR && start % TICKS_PER_QUARTER != 0, "{start}");
}

#[test]
fn nothing_is_drawn_again_while_the_song_is_stopped() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    // Whatever was still on its way arrives.
    for _ in 0..3 {
        t.studio.update();
    }
    for _ in 0..10 {
        assert!(!t.studio.update());
    }
}

#[test]
fn a_damaged_file_is_said_to_be() {
    let folder = Folder::new();
    let (project, file) = saved(&folder, &wav(48_000, &long(2)));
    fs::write(project.join("media").join(&file), b"not a sound").unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    assert!(matches!(t.wave().state, FileState::Damaged));
    assert_eq!(t.sound_clip_count(), 2);
}

#[test]
fn a_song_past_thirty_minutes_of_sound_is_refused_with_the_limit() {
    let (folder, mut t) = start();
    for number in 0..4 {
        let file = folder.join(&format!("{number}.wav"));
        // Each one is a little under ten minutes, and no two are the same file.
        fs::write(&file, silence(599 * 48_000 + number)).unwrap();
        let point = t.under_all(0);
        t.drop_sound(&file, point);
    }
    assert_eq!(t.sound_clip_count(), 3);
    assert!(t.status().contains("30 minutes"), "{}", t.status());
}

/// A WAV of one byte a sample, all silent, so that a very long one stays small.
fn silence(frames: u32) -> Vec<u8> {
    let mut file = wav(48_000, &[]);
    file[4..8].copy_from_slice(&(36 + frames).to_le_bytes());
    // Whole numbers of 8 bits, at 48,000 bytes a second.
    file[20..22].copy_from_slice(&1_u16.to_le_bytes());
    file[28..32].copy_from_slice(&48_000_u32.to_le_bytes());
    file[32..34].copy_from_slice(&1_u16.to_le_bytes());
    file[34..36].copy_from_slice(&8_u16.to_le_bytes());
    file[40..44].copy_from_slice(&frames.to_le_bytes());
    file.resize(44 + frames as usize, 128);
    file
}

#[test]
fn a_file_over_ten_minutes_is_refused_with_the_limit() {
    let (folder, mut t) = start();
    let file = folder.join("Concert.wav");
    fs::write(&file, silence(601 * 48_000)).unwrap();
    let point = t.under_all(0);
    t.drop_sound(&file, point);
    assert!(t.sounds().is_empty());
    assert_eq!(t.studio.song().tracks().count(), 1);
    assert!(
        t.status().contains("longest that fits is 10 minutes"),
        "{}",
        t.status()
    );
}

#[test]
fn nothing_of_the_wave_tab_is_cut_off_in_the_smallest_window() {
    let folder = Folder::new();
    let (project, file) = saved(&folder, &wav(48_000, &long(2)));
    fs::remove_file(project.join("media").join(&file)).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    t.resize(crate::SMALLEST_WINDOW);
    t.wave();
    let window = (t.size.w, t.size.h);
    for id in [t.studio.ids.wave, t.studio.ids.find_file] {
        let rect = t.studio.tree.rect(id);
        assert!(rect.w > 0.0 && rect.h > 0.0, "{rect:?}");
        assert!(rect.x >= 0.0 && rect.y >= 0.0, "{rect:?}");
        assert!(rect.x + rect.w <= window.0, "{rect:?}");
        assert!(rect.y + rect.h <= window.1, "{rect:?}");
    }
}

/// The median and the worst time, in milliseconds, to lay out and paint the screen.
fn drawing(t: &mut Test) -> (f64, f64) {
    // All of the loop across, which is all of the song.
    let range = LoopRange {
        start: 0,
        length: 300 * BAR,
        on: true,
    };
    t.studio.apply(Command::SetLoop(range));
    t.studio.history.end_step();
    t.studio.refresh();
    t.shortcut('9');
    t.studio.layout(t.size, &mut t.text);
    let end = t.studio.tracks.list.timeline().place(300 * BAR);
    assert!(end < t.size.w, "all of it is in view: {end}");
    let mut scene = Scene::default();
    let mut times: Vec<_> = (0..500)
        .map(|_| {
            let began = Instant::now();
            t.studio.layout(t.size, &mut t.text);
            scene.clear();
            t.studio.paint(&mut scene);
            began.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], times[times.len() - 1])
}

/// Run with `cargo test --release -p fq-app -- --ignored --nocapture time_of_sixteen`.
#[test]
#[ignore = "a measurement, which needs a release build"]
fn time_of_sixteen_ten_minute_sound_tracks_beside_as_many_notes() {
    let folder = Folder::new();
    let bytes = silence_with_a_shape(600 * 48_000);
    let (project, _) = saved_on_sixteen_tracks(&folder, &bytes);
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    show_all_sixteen(&mut t);
    let (middle, worst) = drawing(&mut t);
    println!("sound: median {middle:.3} ms, worst {worst:.3} ms");

    // The most notes that a song can have, and then the most that it can play, with each
    // clip's notes repeating eight times.
    for repeats in [1, 8] {
        let mut t = Test::new();
        t.resize((1_728.0, 1_700.0));
        t.studio
            .replace_song(Some(most_notes(repeats)), &mut t.text);
        t.studio.layout(t.size, &mut t.text);
        show_all_sixteen(&mut t);
        let (middle, worst) = drawing(&mut t);
        println!("notes played {repeats} times: median {middle:.3} ms, worst {worst:.3} ms");
    }
}

/// Makes the window and the timeline tall enough that every track is drawn, whole.
fn show_all_sixteen(t: &mut Test) {
    t.resize((1_728.0, 1_700.0));
    t.studio.shell().move_divider(2_000.0);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.song().tracks().count(), Song::MOST_TRACKS);
    for place in 0..Song::MOST_TRACKS {
        let list = &t.studio.tracks.list;
        let row = list.clip_area(&t.studio.tree, place, 0..BAR);
        assert!(row.is_some_and(|row| row.h >= 40.0), "row {place}: {row:?}");
    }
}

/// Sixteen tracks of a thousand notes over ten minutes at 120 beats a minute, which is 300
/// bars.
fn most_notes(repeats: i64) -> Song {
    let mut song = Song::default();
    // The song that it starts from has one track, with a clip that goes.
    for (_, track) in song
        .tracks()
        .map(|(id, t)| (id, t.clone()))
        .collect::<Vec<_>>()
    {
        for (clip, _) in track.clips() {
            song.apply(Command::RemoveClip(clip)).unwrap();
        }
    }
    while song.tracks().count() < Song::MOST_TRACKS {
        let track = Track::new(song.new_track_info(), song.new_device_id());
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
    }
    let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    for id in ids {
        let clip = song.new_clip_id();
        let mut times = ClipTimes::new(0, 300 * BAR);
        times.loop_length = 300 * BAR / repeats;
        let add = Command::AddClip(id, clip, Box::new(Clip::new(times)));
        song.apply(add).unwrap();
        for i in 0..1_000_i64 {
            let note = Note {
                pitch: 24 + (i * 5 % 60) as u8,
                start: i * times.loop_length / 1_000,
                length: BAR / 16,
                velocity: 100,
            };
            let command = Command::AddNote(clip, song.new_note_id(), note);
            song.apply(command).unwrap();
        }
    }
    song
}

/// [`silence`], but for a wave that is not flat, as a recording is not.
fn silence_with_a_shape(frames: u32) -> Vec<u8> {
    let mut file = silence(frames);
    for (i, sample) in file[44..].iter_mut().enumerate() {
        *sample = 128 + ((i % 97) as u8) - 48 + ((i / 48_000 % 30) as u8);
    }
    file
}

/// A saved song with this file on sixteen sound tracks, over all of each.
fn saved_on_sixteen_tracks(folder: &Folder, bytes: &[u8]) -> (PathBuf, String) {
    let other = create(&folder.join("Other.echea"), &Song::default()).unwrap();
    let file = other.media().add(bytes, "wav").unwrap();
    other.close().unwrap();
    let sound = SoundFile {
        file: file.clone(),
        name: "Long.wav".into(),
        sample_rate: 48_000,
        frames: bytes.len() as u64 - 44,
    };
    let mut song = Song::default();
    let first = song.tracks().next().unwrap().0;
    for _ in 0..Song::MOST_TRACKS {
        let info = song.new_track_info();
        let clip = SoundClip {
            times: SoundTimes::whole(0, &sound),
            sound: sound.clone(),
        };
        let track = Track::new(info, song.new_device_id())
            .with_kind(Track::SOUND)
            .with_sound_clip(song.new_clip_id(), clip);
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        if song.tracks().count() == Song::MOST_TRACKS {
            song.apply(Command::RemoveTrack(first)).unwrap();
        }
        song.apply(add).unwrap();
    }
    let place = folder.join("Tune.echea");
    let project = create(&place, &song).unwrap();
    assert_eq!(project.media().add(bytes, "wav").unwrap(), file);
    project.close().unwrap();
    (place, file)
}

#[test]
fn a_clip_pasted_into_another_song_brings_its_file() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    t.do_it(ActionId::Note(NoteAction::Copy));
    let other = create(&folder.join("Next.echea"), &Song::default()).unwrap();
    other.close().unwrap();
    // The song has a file, and was never saved, so the app asks about it.
    t.command('o', false);
    t.press("“Untitled”", "Don’t Save");
    t.choose_project(Some(folder.join("Next.echea")));
    t.wait_for_sounds();
    assert!(t.sounds().is_empty());
    let song_track = t.studio.song().clone();
    let track =
        Track::new(song_track.new_track_info(), song_track.new_device_id()).with_kind(Track::SOUND);
    let add = Command::AddTrack(song_track.new_track_id(), usize::MAX, Box::new(track));
    t.studio.apply(add);
    t.studio.history.end_step();
    t.studio.refresh();
    t.studio.choose_place(1, &mut t.text);
    t.do_it(ActionId::Note(NoteAction::Paste));
    t.wait_for_sounds();
    assert_eq!(t.sound_clip_count(), 1);
    let song = t.studio.song();
    let file = song.timeline_files().next().unwrap().file.clone();
    assert_eq!(t.studio.loader.trouble(&file), None);
    assert!(t.studio.loader.overview(&file).is_some());
}

#[test]
fn a_preset_from_find_goes_on_a_new_track_when_sound_is_chosen() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 1);
    // A synth's card has been shown before.
    t.studio.choose_place(0, &mut t.text);
    t.studio.show_panel(1, true);
    t.studio.layout(t.size, &mut t.text);
    t.studio.choose_place(1, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let preset = crate::instruments::items(&[])
        .into_iter()
        .find(|item| item.kind == Track::SYNTH)
        .unwrap()
        .id;
    assert_eq!(t.reason(ActionId::Preset(preset)), None);
    t.do_it(ActionId::Preset(preset));
    assert_eq!(t.studio.song().tracks().count(), 3);
}

#[test]
fn a_file_being_read_shows_a_clip_that_says_so() {
    let (folder, mut t) = start();
    let file = write(&folder.join("Vocal.wav"), &long(30));
    let point = t.under_all(BAR);
    t.drop_at(from_ref(&file), Some(point));
    assert!(
        t.studio.loader.is_busy(),
        "thirty seconds take a moment to read"
    );
    let labels: Vec<_> = t.studio.reading_clips.iter().map(|s| &s.label).collect();
    assert_eq!(labels, ["Vocal.wav · Reading…"]);
    t.wait_for_sounds();
    assert!(t.studio.reading_clips.is_empty());
}

#[test]
fn a_low_rate_file_over_ten_minutes_is_refused_before_it_is_dropped() {
    let (folder, mut t) = start();
    let file = folder.join("Lecture.wav");
    let rate = 8_000;
    fs::write(&file, wav(rate, &vec![0.0; 601 * rate as usize])).unwrap();
    t.studio.loader.length(&file);
    t.wait_for_sounds();
    let point = t.under_all(0);
    let label = t.sign_at(from_ref(&file), point);
    assert!(label.contains("longest that fits is 10 minutes"), "{label}");
    t.drop_sound(&file, point);
    assert!(t.sounds().is_empty());
    assert!(
        t.status().contains("longest that fits is 10 minutes"),
        "{}",
        t.status()
    );
}

#[test]
fn low_rate_files_past_thirty_minutes_together_are_refused() {
    let (folder, mut t) = start();
    let rate = 8_000;
    // Thirty-six minutes, which is far fewer samples than the song file's own limit.
    let files: Vec<_> = (1..=4)
        .map(|part| {
            let file = folder.join(&format!("Part {part}.wav"));
            let samples = vec![part as f32 / 10.0; 540 * rate as usize];
            fs::write(&file, wav(rate, &samples)).unwrap();
            file
        })
        .collect();
    for file in &files[..3] {
        let point = t.under_all(0);
        t.drop_sound(file, point);
    }
    assert_eq!(t.sound_clip_count(), 3, "{}", t.status());
    let point = t.under_all(0);
    t.drop_sound(&files[3], point);
    assert_eq!(t.sound_clip_count(), 3);
    assert!(t.status().contains("30 minutes"), "{}", t.status());
}

/// The quads drawn inside this area, as far as they show.
fn quads_in(t: &Test, area: Rect) -> Vec<Rect> {
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let quads = scene.items().filter_map(|(item, clip)| match item {
        Primitive::Quad { rect, .. } => Some(rect.intersect(clip)),
        _ => None,
    });
    let inside = |rect: &Rect| {
        !rect.is_empty()
            && rect.x >= area.x - 1.0
            && rect.y >= area.y - 1.0
            && rect.x + rect.w <= area.x + area.w + 1.0
            && rect.y + rect.h <= area.y + area.h + 1.0
    };
    quads.filter(inside).collect()
}

/// How many pieces of a waveform, and of a dashed edge, are drawn over the first clip.
fn wave_and_dashes(t: &Test) -> (usize, usize) {
    let end = t.sounds()[0].1[0].1;
    let area = t.studio.tracks.list.clip_area(&t.studio.tree, 1, 0..end);
    let area = area.expect("the clip is in view");
    let quads = quads_in(t, area);
    // A dash is a line one point thick. Neither the shape nor the clip behind it is.
    let is_dash = |r: &&Rect| r.w.min(r.h) <= 1.0 && r.w.max(r.h) <= 4.0;
    let dashes = quads.iter().filter(is_dash).count();
    let shape = quads.iter().filter(|r| !is_dash(r) && r.h < area.h - 1.0);
    (shape.count(), dashes)
}

/// A sound whose loudness keeps changing.
fn uneven(seconds: usize) -> Vec<f32> {
    let frames = long(seconds).into_iter().enumerate();
    frames
        .map(|(i, sample)| sample * (1 + i / 3_000 % 7) as f32 / 2.0)
        .collect()
}

#[test]
fn a_clip_draws_its_waveform_in_every_theme_and_in_the_smallest_window() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Vocal.wav"), &uneven(4));
    let point = t.under_all(0);
    t.drop_sound(&file, point);
    for theme in [Theme::Charcoal, Theme::Black, Theme::Light] {
        t.do_it(ActionId::Theme(theme));
        let (shape, _) = wave_and_dashes(&t);
        assert!(shape > 20, "{theme:?}: {shape}");
    }
    t.resize(crate::SMALLEST_WINDOW);
    let file = write(&folder.join("Other.wav"), &long(1));
    let strip = t.studio.tree.rect(t.studio.ids.song);
    let point = [strip.x + strip.w - 5.0, strip.y + strip.h / 2.0];
    t.studio.hover_file(file.clone());
    t.studio.move_files(Some(point));
    t.studio.layout(t.size, &mut t.text);
    let sign = t.studio.sign().expect("a file is over it").area();
    assert!(sign.x >= 0.0 && sign.x + sign.w <= t.size.w, "{sign:?}");
    assert!(sign.y >= 0.0 && sign.y + sign.h <= t.size.h, "{sign:?}");
}

#[test]
fn a_missing_clip_has_a_dashed_edge_and_no_waveform() {
    let folder = Folder::new();
    let (project, file) = saved(&folder, &wav(48_000, &long(4)));
    fs::remove_file(project.join("media").join(&file)).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    t.studio.choose_place(0, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let (shape, dashes) = wave_and_dashes(&t);
    assert_eq!(shape, 0);
    assert!(dashes > 20, "{dashes}");
}

/// A saved song with a sound track for each part, which is a file of this many seconds.
fn saved_parts(folder: &Path, parts: &[usize]) -> (PathBuf, Vec<String>) {
    saved_parts_at(folder, 8_000, parts)
}

fn saved_parts_at(folder: &Path, rate: u32, parts: &[usize]) -> (PathBuf, Vec<String>) {
    let other = create(&folder.join("Parts.echea"), &Song::default()).unwrap();
    let mut song = Song::default();
    let mut files = Vec::new();
    for (part, seconds) in parts.iter().enumerate() {
        let bytes = part_file(part, *seconds);
        let file = other.media().add(&bytes, "wav").unwrap();
        files.push(file.clone());
        let sound = SoundFile {
            file,
            name: format!("Part {part}.wav"),
            sample_rate: rate,
            frames: u64::try_from(seconds * rate as usize).unwrap(),
        };
        let info = song.new_track_info();
        let clip = SoundClip {
            times: SoundTimes::whole(0, &sound),
            sound,
        };
        let track = Track::new(info, song.new_device_id())
            .with_kind(Track::SOUND)
            .with_sound_clip(song.new_clip_id(), clip);
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
    }
    other.close().unwrap();
    let project = folder.join("Long.echea");
    create(&project, &song).unwrap().close().unwrap();
    let media = project.join("media");
    fs::create_dir_all(&media).unwrap();
    for file in &files {
        fs::copy(
            folder.join("Parts.echea/media").join(file),
            media.join(file),
        )
        .unwrap();
    }
    (project, files)
}

/// What [`saved_parts`] keeps for a part. Each is different.
fn part_file(part: usize, seconds: usize) -> Vec<u8> {
    wav(8_000, &vec![(part + 1) as f32 / 10.0; seconds * 8_000])
}

#[test]
fn a_file_the_song_has_already_is_not_said_to_be_too_much() {
    let folder = Folder::new();
    let (project, _) = saved_parts(&folder.join(""), &[540, 540, 540]);
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    let again = folder.join("Again.wav");
    fs::write(&again, part_file(0, 540)).unwrap();
    t.studio.loader.length(&again);
    t.wait_for_sounds();
    let point = t.over(1, 0);
    let label = t.sign_at(from_ref(&again), point);
    assert!(label.starts_with("“Again” on "), "{label}");
    t.drop_sound(&again, point);
    assert!(t.undo(), "it was put in: {}", t.status());
}

#[test]
fn a_longer_file_found_for_a_missing_one_cannot_pass_thirty_minutes() {
    let folder = Folder::new();
    let (project, files) = saved_parts(&folder.join(""), &[540, 540, 540, 1]);
    fs::remove_file(project.join("media").join(&files[3])).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    let longer = folder.join("Longer.wav");
    fs::write(&longer, part_file(8, 500)).unwrap();
    // The fifth track, after the synth and three others, has the missing file.
    t.studio.choose_place(4, &mut t.text);
    t.studio.refresh();
    t.find_the_file(longer);
    assert!(t.status().contains("30 minutes"), "{}", t.status());
    assert_eq!(t.studio.loader.trouble(&files[3]), Some(Trouble::Missing));
}

#[test]
fn a_paste_cannot_pass_thirty_minutes() {
    let folder = Folder::new();
    let first = Folder::new();
    let (other, _) = saved_parts(&first.join(""), &[200]);
    let (full, _) = saved_parts(&folder.join(""), &[540, 540, 540]);
    let mut t = folder.start();
    t.open(other);
    t.wait_for_sounds();
    t.studio.choose_place(1, &mut t.text);
    t.studio.refresh();
    let point = t.over(1, 0);
    t.click_at(point);
    t.do_it(ActionId::Note(NoteAction::Copy));
    t.command('o', false);
    t.choose_project(Some(full));
    t.wait_for_sounds();
    assert_eq!(t.sound_clip_count(), 3);
    t.studio.choose_place(1, &mut t.text);
    t.studio.refresh();
    t.do_it(ActionId::Note(NoteAction::Paste));
    t.wait_for_sounds();
    assert_eq!(t.sound_clip_count(), 3);
    assert!(t.status().contains("30 minutes"), "{}", t.status());
}

#[test]
fn the_outline_is_where_the_clip_is_drawn_once_it_is_dropped() {
    let (folder, mut t) = start();
    let file = write(&folder.join("Vocal.wav"), &long(4));
    t.studio.loader.length(&file);
    t.wait_for_sounds();
    let point = t.under_all(4 * BAR);
    t.studio.hover_file(file.clone());
    t.studio.move_files(Some(point));
    t.studio.layout(t.size, &mut t.text);
    let outline = t.studio.sign().expect("a file is over it").also.clone();
    assert_eq!(outline.len(), 1);
    t.drop_sound(&file, point);
    let ticks = t.sounds()[0].1[0];
    let list = &t.studio.tracks.list;
    let drawn = list.clip_area(&t.studio.tree, 1, ticks.0..ticks.1).unwrap();
    assert!(
        (outline[0].x - drawn.x).abs() <= 1.0,
        "{outline:?} {drawn:?}"
    );
    assert!(
        (outline[0].w - drawn.w).abs() <= 1.0,
        "{outline:?} {drawn:?}"
    );
}

#[test]
fn a_sound_track_in_a_list_too_short_for_a_timeline_takes_a_file_at_the_cursor() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 1);
    t.studio.set_expanded(true);
    t.studio.layout(t.size, &mut t.text);
    assert!(!t.studio.tracks.list.is_shown(&t.studio.tree));
    t.studio.tracks.list.timeline().set_cursor(4 * BAR);
    let file = write(&folder.join("Other.wav"), &long(1));
    let strip = t.middle(t.studio.tracks.list.id());
    let label = t.sign_at(from_ref(&file), strip);
    assert!(label.contains("at bar 5"), "{label}");
    t.drop_sound(&file, strip);
    assert_eq!(t.clip_starts(), named(&[("Vocal", &[0, 4 * BAR])]));
}

#[test]
fn find_file_works_from_the_wave_tab_and_from_the_menu_of_a_clip() {
    let folder = Folder::new();
    let bytes = wav(48_000, &long(2));
    let (project, file) = saved(&folder, &bytes);
    fs::remove_file(project.join("media").join(&file)).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    t.wave();
    t.click_on(t.studio.ids.find_file);
    assert!(t.studio.next_request().is_some(), "the button asks");
    t.reply(Reply::Paths(Vec::new()));
    let point = t.over(1, 0);
    t.secondary(point);
    t.choose_context("Find file…");
    assert!(t.studio.next_request().is_some(), "the menu asks");
}

#[test]
fn the_wave_tab_draws_the_waveform() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Vocal.wav"), &uneven(4));
    let point = t.under_all(0);
    t.drop_sound(&file, point);
    t.wave();
    let area = t.studio.tree.rect(t.studio.ids.wave);
    let shape = quads_in(&t, area)
        .into_iter()
        .filter(|r| r.w <= 4.0 && r.w > 1.0);
    assert!(shape.count() > 20);
}

#[test]
fn a_long_name_leaves_room_for_the_rest_of_the_wave_tab() {
    let folder = Folder::new();
    let mut t = folder.start();
    let name =
        "A very long name for a loop that was taken in the spring of that year, then cut.wav";
    let file = write(&folder.join(name), &long(1));
    let point = t.under_all(0);
    t.drop_sound(&file, point);
    t.resize(crate::SMALLEST_WINDOW);
    t.wave();
    let area = t.studio.tree.rect(t.studio.ids.wave);
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    // The name, then the length, the rate and the bar, on one line.
    let row = scene.items().filter_map(|(item, clip)| match item {
        Primitive::Text { layout, origin, .. } if clip.h > 0.0 => {
            let [x, y] = *origin;
            let inside = y >= area.y && y < area.y + 24.0 && x >= area.x;
            inside.then(|| (x, layout.width().min(clip.x + clip.w - x), layout.width()))
        }
        _ => None,
    });
    let row: Vec<_> = row.collect();
    assert!(row.len() >= 3, "{row:?}");
    let (name, after) = row.split_first().unwrap();
    assert!(name.1 < name.2, "the name is cut off: {name:?}");
    for (x, _, width) in after {
        assert!(x + width <= area.x + area.w, "{row:?}");
    }
}

#[test]
fn files_above_48_khz_are_refused_when_their_samples_fill_the_timeline() {
    let folder = Folder::new();
    // Under 15 minutes, which at 96,000 a second is nearly all the samples there are.
    let (project, _) = saved_parts_at(&folder.join(""), 96_000, &[290, 290, 290]);
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    let file = folder.join("High.wav");
    fs::write(&file, wav(96_000, &vec![0.0; 40 * 96_000])).unwrap();
    t.studio.loader.length(&file);
    t.wait_for_sounds();
    let point = t.under_all(0);
    let label = t.sign_at(from_ref(&file), point);
    assert!(
        label.contains("files above 48 kHz count for more"),
        "{label}"
    );
    t.drop_sound(&file, point);
    assert_eq!(t.sound_clip_count(), 3);
    assert!(t.status().contains("30 minutes"), "{}", t.status());
}

#[test]
fn a_drop_does_what_its_label_says_when_one_file_of_several_is_too_long() {
    let (folder, mut t) = start();
    let good = write(&folder.join("Vocal.wav"), &long(1));
    let bad = folder.join("Lecture.wav");
    fs::write(&bad, wav(8_000, &vec![0.0; 601 * 8_000])).unwrap();
    t.studio.loader.length(&good);
    t.studio.loader.length(&bad);
    t.wait_for_sounds();
    let files = [good, bad];
    let point = t.under_all(0);
    let label = t.sign_at(&files, point);
    assert!(label.contains("longest that fits is 10 minutes"), "{label}");
    t.drop_at(&files, Some(point));
    t.wait_for_sounds();
    assert!(t.sounds().is_empty(), "{:?}", t.sounds());
    assert_eq!(t.status(), label);
}

#[test]
fn the_name_is_drawn_on_a_missing_clip() {
    let folder = Folder::new();
    let (project, file) = saved(&folder, &wav(48_000, &long(4)));
    fs::remove_file(project.join("media").join(&file)).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    let end = t.sounds()[0].1[0].1;
    let area = t.studio.tracks.list.clip_area(&t.studio.tree, 1, 0..end);
    let area = area.expect("the clip is in view");
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let words = scene.items().filter(
        |(item, _)| matches!(item, Primitive::Text { origin, .. } if area.contains(*origin)),
    );
    assert_eq!(words.count(), 1);
}

#[test]
fn a_midi_file_beside_a_sound_does_not_change_what_the_label_says() {
    let (folder, mut t) = start();
    let sound = write(&folder.join("Vocal.wav"), &long(1));
    let midi = folder.join("Tune.mid");
    fs::write(&midi, b"MThd").unwrap();
    let point = t.under_all(0);
    let label = t.sign_once_read(&[sound, midi], point);
    assert_eq!(label, "New track: “Vocal” at bar 1");
}

#[test]
fn a_refused_file_that_has_been_mended_is_taken() {
    let (folder, mut t) = start();
    let file = folder.join("Vocal.wav");
    fs::write(&file, b"half written").unwrap();
    t.studio.loader.length(&file);
    t.wait_for_sounds();
    assert!(t.studio.loader.why_not(&file).is_some());
    write(&file, &long(1));
    let point = t.under_all(0);
    let label = t.sign_at(from_ref(&file), point);
    t.wait_for_sounds();
    let label = format!("{label} / {}", t.sign_at(from_ref(&file), point));
    t.drop_sound(&file, point);
    assert_eq!(t.sound_clip_count(), 1, "{label} {}", t.status());
}

#[test]
fn the_label_says_when_a_file_is_still_being_read() {
    let (folder, mut t) = start();
    let file = write(&folder.join("Vocal.wav"), &long(1));
    let point = t.under_all(0);
    let label = t.sign_at(from_ref(&file), point);
    assert!(label.ends_with(", if it fits · Reading…"), "{label}");
    t.wait_for_sounds();
    let label = t.sign_at(from_ref(&file), point);
    assert!(!label.contains("Reading"), "{label}");
}

#[test]
fn files_not_yet_read_when_they_are_let_go_are_refused_as_read_ones_are() {
    let (folder, mut t) = start();
    let good = write(&folder.join("Vocal.wav"), &long(1));
    let bad = folder.join("Lecture.wav");
    fs::write(&bad, wav(8_000, &vec![0.0; 601 * 8_000])).unwrap();
    let point = t.under_all(0);
    t.drop_at(&[good, bad], Some(point));
    t.wait_for_sounds();
    assert!(t.sounds().is_empty(), "{:?}", t.sounds());
    assert!(
        t.status().contains("longest that fits is 10 minutes"),
        "{}",
        t.status()
    );
}

#[test]
fn a_file_below_48_khz_is_never_said_to_fit_longer_than_ten_minutes() {
    let (folder, mut t) = start();
    let file = folder.join("Concert.wav");
    let rate = 44_100;
    fs::write(&file, wav(rate, &vec![0.0; 660 * rate as usize])).unwrap();
    t.studio.loader.length(&file);
    t.wait_for_sounds();
    let point = t.under_all(0);
    let label = t.sign_at(from_ref(&file), point);
    assert!(
        label.ends_with("longest that fits is 10 minutes."),
        "{label}"
    );
}

impl Test {
    /// Where the only sound clip is in the song, in ticks, and which part of its file it plays.
    fn only_clip(&self) -> (i64, i64, u64, u64) {
        let song = self.studio.song();
        let track = song.tracks().find(|(_, track)| track.is_sound()).unwrap().1;
        let [(_, clip, place)] = &track.sound_places(song.tempo()).collect::<Vec<_>>()[..] else {
            panic!("one clip, not {:?}", self.sounds());
        };
        (place.start, place.end, clip.times.from, clip.times.length)
    }

    /// Drags the edge of the clip on the sound track from one tick to another.
    fn drag_clip_edge(&mut self, from: i64, inside: f32, to: i64) {
        let mut at = self.over(1, from);
        at[0] += inside;
        let to = self.over(1, to);
        self.drag(at, to);
    }
}

/// A clip of 4 seconds, which is two bars.
const TWO_BARS: u64 = 4 * 48_000;

#[test]
fn an_edge_of_a_sound_is_dragged_to_trim_it_or_repeat_it() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 4);
    assert_eq!(t.only_clip(), (0, 2 * BAR, 0, TWO_BARS));
    t.drag_clip_edge(2 * BAR, -2.0, BAR);
    assert_eq!(t.only_clip(), (0, BAR, 0, TWO_BARS / 2));
    assert!(t.undo());
    // Past the end of the file, it plays again.
    t.drag_clip_edge(2 * BAR, -2.0, 4 * BAR);
    assert_eq!(t.only_clip(), (0, 4 * BAR, 0, 2 * TWO_BARS));
    assert!(t.undo());
    // The sound stays where it is when the start moves.
    t.drag_clip_edge(0, 1.0, BAR);
    assert_eq!(t.only_clip(), (BAR, 2 * BAR, TWO_BARS / 2, TWO_BARS / 2));
    assert!(t.undo());
    assert_eq!(t.only_clip(), (0, 2 * BAR, 0, TWO_BARS));
}

#[test]
fn option_shift_and_an_arrow_move_the_end_of_a_sound() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 4);
    t.focus(t.row(1)[4]);
    let option_shift = Modifiers {
        word: true,
        shift: true,
        ..Modifiers::default()
    };
    t.key_with(Key::Left, option_shift);
    let (start, end, from, _) = t.only_clip();
    assert_eq!((start, from), (0, 0));
    assert!(end < 2 * BAR);
    assert!(t.undo());
    assert_eq!(t.only_clip(), (0, 2 * BAR, 0, TWO_BARS));
}

#[test]
fn a_sound_is_split_at_the_cursor_and_the_halves_play_straight_on() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 4);
    t.studio.tracks.list.timeline().set_cursor(BAR);
    t.do_it(ActionId::SplitClips);
    let places = &t.sounds()[0].1;
    assert_eq!(places, &[(0, BAR), (BAR, 2 * BAR)]);
    let song = t.studio.song();
    let track = song.tracks().find(|(_, track)| track.is_sound()).unwrap().1;
    let played: Vec<_> = track
        .sound_clips()
        .map(|(_, clip)| (clip.times.from, clip.times.length))
        .collect();
    assert_eq!(played, [(0, TWO_BARS / 2), (TWO_BARS / 2, TWO_BARS / 2)]);
    assert!(t.undo());
    assert_eq!(t.sound_clip_count(), 1);
}

#[test]
fn the_sound_slides_inside_its_clip_in_the_wave_tab() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 4);
    t.drag_clip_edge(2 * BAR, -2.0, BAR);
    let before = t.only_clip();
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    t.focus(t.studio.ids.wave);
    t.key_with(Key::Right, option);
    // There is nothing before the start of the file to bring in.
    assert_eq!(t.only_clip(), before);
    t.key_with(Key::Left, option);
    let (start, end, from, length) = t.only_clip();
    assert_eq!((start, end, length), (before.0, before.1, before.3));
    assert_eq!(from, 48_000 / 8);
    assert!(t.undo());
    assert_eq!(t.only_clip(), before);

    let area = t.studio.tree.rect(t.studio.ids.wave);
    let middle = [area.x + area.w / 2.0, area.y + area.h / 2.0];
    t.drag(middle, [middle[0] - 100.0, middle[1]]);
    let (start, _, from, length) = t.only_clip();
    assert_eq!((start, length), (before.0, before.3));
    assert!(from > 0, "{from}");
    assert!(t.undo());
    assert_eq!(t.only_clip(), before);
}

impl Test {
    fn press_widget(&mut self, id: WidgetId) {
        self.studio.layout(self.size, &mut self.text);
        let area = self.studio.tree.rect(id);
        self.click_at([area.x + area.w / 2.0, area.y + area.h / 2.0]);
    }

    fn only_level(&self) -> i16 {
        let mut all = self.studio.song().tracks();
        let track = all.find(|(_, track)| track.is_sound()).unwrap().1;
        track.sound_clips().next().unwrap().1.times.level
    }
}

#[test]
fn a_level_is_set_normalised_and_remembered_for_its_file() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    // The song's own copy of the file, byte for byte.
    t.wait_for_sounds();
    let clips = t.studio.song().tracks();
    let name = clips
        .flat_map(|(_, track)| track.sound_clips())
        .map(|(_, clip)| clip.sound.file.clone())
        .next()
        .unwrap();
    let kept = t.studio.files.media().unwrap();
    let before = kept.read(&name).unwrap();
    t.studio.set_level(-6.0);
    t.studio.history.end_step();
    assert_eq!(t.only_level(), -60);
    assert!(t.undo());
    assert_eq!(t.only_level(), 0);

    // The tone's loudest sample is 0.2, which is 14 dB down, so 12 dB more stops 2 dB down.
    t.press_widget(t.studio.ids.normalise);
    assert_eq!(t.only_level(), 119);
    assert_eq!(kept.read(&name).unwrap(), before);

    // The same file has it again.
    let file = folder.join("Vocal.wav");
    let point = t.under_all(8 * BAR);
    t.drop_sound(&file, point);
    let song = t.studio.song();
    let levels: Vec<_> = (song.tracks())
        .flat_map(|(_, track)| track.sound_clips())
        .map(|(_, clip)| clip.times.level)
        .collect();
    assert_eq!(levels, [119, 119]);
}

#[test]
fn a_taller_wave_changes_no_sound_and_every_control_fits_a_small_window() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    let before = t.studio.song().clone();
    t.size = Size::new(640.0, 420.0);
    t.studio.show_panel(0, true);
    t.studio.layout(t.size, &mut t.text);
    let view = t.studio.tree.rect(t.studio.ids.wave);
    let ids = &t.studio.ids;
    for id in [ids.level, ids.normalise, ids.taller] {
        let area = t.studio.tree.rect(id);
        assert!(area.w > 0.0 && area.h > 0.0, "{area:?}");
        assert!(
            area.x >= view.x && area.x + area.w <= view.x + view.w,
            "{area:?} in {view:?}"
        );
        assert!(area.y + area.h <= view.y + view.h, "{area:?} in {view:?}");
    }
    t.press_widget(t.studio.ids.taller);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_swell_is_added_before_a_sound_as_one_step_and_says_when_there_is_no_room() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    let before = t.studio.song().clone();
    // At the start of the song there is nowhere to put it.
    t.do_it(ActionId::Swell(2));
    assert_eq!(*t.studio.song(), before);
    assert!(t.status().contains("no room before"), "{}", t.status());

    t.studio.tracks.list.timeline().set_cursor(4 * BAR);
    t.do_it(ActionId::Note(NoteAction::Cut));
    t.do_it(ActionId::Note(NoteAction::Paste));
    let moved = t.studio.song().clone();
    t.do_it(ActionId::Swell(2));
    t.wait_for_sounds();
    let sounds = t.sounds();
    assert_eq!(sounds.len(), 2, "{sounds:?}");
    assert_eq!(sounds[1].0, "Swell");
    assert_eq!(sounds[1].1, [(3 * BAR, 4 * BAR)]);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), moved);

    // The menu asks how long it is to be.
    t.do_it(ActionId::AddSwell);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(*t.studio.song(), moved);
    assert_eq!(
        crate::studio::context_tests::names(&t),
        ["Quarter bar", "Half a bar", "One bar", "Two bars"]
    );
    t.choose_context("One bar");
    t.wait_for_sounds();
    assert_eq!(t.sounds()[1].1, [(3 * BAR, 4 * BAR)]);
}

#[test]
fn both_halves_of_a_split_sound_keep_its_level() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 4);
    t.studio.set_level(-6.0);
    t.studio.history.end_step();
    t.studio.tracks.list.timeline().set_cursor(BAR);
    t.do_it(ActionId::SplitClips);
    let song = t.studio.song();
    let levels: Vec<_> = (song.tracks())
        .flat_map(|(_, track)| track.sound_clips())
        .map(|(_, clip)| clip.times.level)
        .collect();
    assert_eq!(levels, [-60, -60]);
}

#[test]
fn splitting_or_trimming_the_start_leaves_the_next_clip_alone() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 2);
    let point = t.over(1, BAR);
    t.drop_sound(&folder.join("Vocal.wav"), point);
    assert_eq!(t.sounds()[0].1, [(0, BAR), (BAR, 2 * BAR)]);
    // At a faster tempo the first clip goes on behind the second.
    let faster = Tempo::new(180.0).unwrap();
    t.studio.apply(Command::SetTempo(faster));
    t.studio.history.end_step();
    t.studio.layout(t.size, &mut t.text);
    let before = t.sounds()[0].1.clone();
    let next = (BAR, before[1].1);

    t.drag_clip_edge(0, 1.0, BAR / 2);
    assert_eq!(t.sounds()[0].1, [(BAR / 2, BAR), next]);
    assert!(t.undo());

    // The first clip is the one chosen again.
    let on_first = t.over(1, BAR / 4);
    t.drag(on_first, on_first);
    t.studio.tracks.list.timeline().set_cursor(BAR / 2);
    t.do_it(ActionId::SplitClips);
    assert_eq!(t.sounds()[0].1, [(0, BAR / 2), (BAR / 2, BAR), next]);
}

#[test]
fn another_file_takes_the_place_trim_and_level_of_a_clips_sound() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 4);
    t.drag_clip_edge(2 * BAR, -2.0, BAR);
    t.studio.set_level(-6.0);
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    let other = write(&folder.join("Take 2.wav"), &long(6));
    assert!(t.choose_in_box(ActionId::ReplaceSound));
    t.reply(Reply::Paths(vec![other]));
    t.wait_for_sounds();
    assert_eq!(t.only_clip(), (0, BAR, 0, TWO_BARS / 2));
    assert_eq!(t.only_level(), -60);
    let song = t.studio.song();
    let clips = song.tracks().flat_map(|(_, track)| track.sound_clips());
    let names: Vec<_> = clips.map(|(_, clip)| clip.sound.name.clone()).collect();
    assert_eq!(names, ["Take 2.wav"]);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}
