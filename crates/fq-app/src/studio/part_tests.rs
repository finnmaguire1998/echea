//! A track or some parts of it as a sound file of their own: dragged out of the window, and
//! exported from their menu.

use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

use fq_model::{ClipTimes, Song, Track};
use fq_platform::drag_out::Promise;
use fq_time::{Tempo, bar_start};
use fq_ui::tree::Modifiers;

use super::{file_tests::Folder, tests::Test, *};
use crate::{export::HELD, part_export::Held};

const NONE: Modifiers = Modifiers {
    command: false,
    shift: false,
    word: false,
    control: false,
};
const OUT: Modifiers = Modifiers {
    command: true,
    word: true,
    ..NONE
};

/// Two tracks at a quick tempo. The first has a clip in bar 1 and one in bar 5.
fn two_tracks(folder: &Folder) -> Test {
    let mut t = folder.start();
    let tempo = Tempo::new(300.0).unwrap();
    t.studio.apply(Command::SetTempo(tempo));
    t.click(60, 0);
    t.add_clip(0, 4, 1, 72);
    t.studio.add_track(Track::SYNTH, &mut t.text);
    let second = t.studio.track_at(1).unwrap();
    if let Some((clip, _)) = t.studio.song().first_clip(second) {
        t.studio.apply(Command::RemoveClip(clip));
    }
    t.studio.history.end_step();
    t.add_clip(1, 0, 2, 40);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t
}

/// What the promise was told.
fn promise() -> (Promise, Arc<Mutex<Vec<bool>>>) {
    let told = Arc::new(Mutex::new(Vec::new()));
    let theirs = Arc::clone(&told);
    let promise = Promise::new(move |written| theirs.lock().unwrap().push(written));
    (promise, told)
}

/// The sound of a file, without what is said about the song.
fn sound(path: &Path) -> Vec<u8> {
    let file = fs::read(path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    let length = u32::from_le_bytes(file[40..44].try_into().unwrap()) as usize;
    file[44..44 + length].to_vec()
}

impl Test {
    /// The file that the whole of `song` exports as.
    fn whole(&mut self, song: Song, path: &Path) -> Vec<u8> {
        let mut export =
            Export::start(song, self.studio.loader.sounds().clone(), path.to_owned()).unwrap();
        while export.take_result().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        sound(path)
    }

    /// The song with only the track at this place, and of its clips those that start in
    /// these bars.
    fn only(&self, place: usize, bars: &[i64]) -> Song {
        let mut song = self.studio.song().clone();
        let keep = self.studio.track_at(place).unwrap();
        let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        for id in tracks.into_iter().filter(|id| *id != keep) {
            song.apply(Command::RemoveTrack(id)).unwrap();
        }
        let starts: Vec<_> = bars.iter().map(|bar| bar_start(*bar)).collect();
        let clips = song.track(keep).unwrap().clips();
        let out: Vec<_> = clips
            .filter(|(_, clip)| !starts.contains(&clip.times().start))
            .map(|(id, _)| id)
            .collect();
        for id in out {
            song.apply(Command::RemoveClip(id)).unwrap();
        }
        song
    }

    fn track_clip_starts(&self, place: usize) -> Vec<i64> {
        let track = self.studio.track_at(place).unwrap();
        let clips = self.studio.song().track(track).unwrap().clips();
        clips.map(|(_, clip)| clip.times().start).collect()
    }

    /// Presses with these keys, moves, and leaves the button down.
    fn take_hold(&mut self, from: [f32; 2], to: [f32; 2], modifiers: Modifiers) {
        self.send(Event::PointerDown {
            point: from,
            clicks: 1,
            modifiers,
        });
        self.send(Event::PointerMove { point: to });
    }

    /// What the window is asked to drag out.
    fn dragged(&mut self) -> (String, Held) {
        match self.studio.next_request() {
            Some(Request::DragOut { name, held, .. }) => (name, held),
            other => panic!("expected to drag a file out, not {other:?}"),
        }
    }
}

#[test]
fn a_part_dragged_out_is_written_as_the_song_would_be_with_only_it() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    let from = t.clip_point(0);
    t.take_hold(from, [from[0] + 30.0, from[1]], OUT);
    let (name, held) = t.dragged();
    assert!(
        matches!(&held, Held::Parts(ids) if ids.len() == 1),
        "{held:?}"
    );
    let track = t.studio.track_at(0).unwrap();
    let track = t.studio.song().track(track).unwrap().info().name.clone();
    assert_eq!(name, format!("{track}.wav"));
    // The window lets go of the drag, and then someone takes the file.
    t.send(Event::PointerCancel);
    let (promise, told) = promise();
    HELD.set(true);
    t.studio.write_dragged(&held, folder.join(&name), promise);
    HELD.set(false);
    t.studio.layout(t.size, &mut t.text);
    let stem = name.strip_suffix(".wav").unwrap();
    assert_eq!(t.status(), format!("Making “{stem}”: 0%"));
    assert!(told.lock().unwrap().is_empty());
    t.finish();
    assert_eq!(*told.lock().unwrap(), [true]);
    let expected = t.whole(t.only(0, &[0]), &folder.join("expected.wav"));
    assert!(sound(&folder.join(&name)) == expected);
    // Nothing moved.
    assert_eq!(t.track_clip_starts(0), [0, bar_start(4)]);

    // The same again gets a number, and leaves the first alone.
    let (promise, told) = self::promise();
    t.studio.write_dragged(&held, folder.join(&name), promise);
    t.finish();
    assert_eq!(*told.lock().unwrap(), [true]);
    assert!(sound(&folder.join(&format!("{stem} 2.wav"))) == expected);
}

#[test]
fn several_chosen_parts_make_one_file_with_what_lies_between() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    // Clips in bars 1, 3, 5 and 7, of which those in bars 3 and 5 or so are chosen.
    t.add_clip(0, 2, 1, 67);
    t.add_clip(0, 6, 1, 76);
    let track = t.studio.track_at(0).unwrap();
    let ids: Vec<_> = t
        .studio
        .song()
        .track(track)
        .unwrap()
        .clips()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids.len(), 4);
    let (promise, told) = promise();
    let place = folder.join("Some.wav");
    t.studio
        .write_dragged(&Held::Parts(vec![ids[0], ids[2]]), place.clone(), promise);
    t.finish();
    assert_eq!(*told.lock().unwrap(), [true]);
    let expected = t.whole(t.only(0, &[0, 2, 4]), &folder.join("expected.wav"));
    assert!(sound(&place) == expected);
}

#[test]
fn a_cancelled_drag_out_leaves_no_file_and_says_so() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    let held = Held::Track(t.studio.track_at(0).unwrap());
    let (promise, told) = promise();
    HELD.set(true);
    let place = folder.join("Bass.wav");
    t.studio.write_dragged(&held, place.clone(), promise);
    HELD.set(false);
    t.command('e', false);
    t.finish();
    assert_eq!(*told.lock().unwrap(), [false]);
    assert!(!place.exists());
    let left = fs::read_dir(folder.join("")).unwrap();
    let left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, ["Data"]);
}

#[test]
fn a_track_dragged_by_its_name_starts_at_bar_1() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    // The first track's later clip alone is left, so that bar 1 is empty.
    let first = t.studio.track_at(0).unwrap();
    let clip = t.studio.song().first_clip(first).unwrap().0;
    t.studio.apply(Command::RemoveClip(clip));
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let name = t.studio.tree.rect(t.row(0)[0]);
    let from = [name.x + name.w / 2.0, name.y + name.h / 2.0];
    t.take_hold(from, [from[0] + 30.0, from[1]], OUT);
    let (_, held) = t.dragged();
    assert_eq!(held, Held::Track(first));
    t.send(Event::PointerUp { point: from });
    let (promise, _) = promise();
    let place = folder.join("Track.wav");
    t.studio.write_dragged(&held, place.clone(), promise);
    t.finish();
    let from_first = t.whole(t.only(0, &[4]), &folder.join("expected.wav"));
    let written = sound(&place);
    let quiet = written.len() - from_first.len();
    // Four bars of 3.2 seconds, less the four beats a second, at 48,000 samples of 6 bytes.
    assert!(quiet > 48_000 * 6 * 3, "{quiet}");
    assert!(written[..quiet].iter().all(|byte| *byte == 0));
}

#[test]
fn let_go_inside_the_window_it_is_an_ordinary_move() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    let from = t.clip_point(0);
    let track = t.studio.track_at(0).unwrap();
    let times = t.studio.song().first_clip(track).unwrap().1.times();
    // Held in its middle, and moved to start at bar 3.
    let to = t.row_point(0, bar_start(2) + times.length / 2);
    t.take_hold(from, to, OUT);
    t.dragged();
    t.send(Event::ModifiersChanged(OUT));
    t.send(Event::PointerUp { point: to });
    // Moved, not copied, and on the grid.
    assert_eq!(t.track_clip_starts(0), [bar_start(2), bar_start(4)]);

    // Command or Option alone drag nothing out.
    for modifiers in [
        Modifiers {
            command: true,
            ..NONE
        },
        Modifiers { word: true, ..NONE },
    ] {
        let from = t.row_point(0, bar_start(4) + bar_start(1) / 2);
        let to = t.row_point(0, bar_start(6));
        t.take_hold(from, to, modifiers);
        assert_eq!(t.studio.next_request(), None);
        t.send(Event::PointerCancel);
    }
}

#[test]
fn parts_and_tracks_are_exported_from_their_menus() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    let point = t.clip_point(0);
    t.secondary(point);
    t.choose_context("Export as a sound file…");
    let name = t.choose_place(Some(folder.join("Part.wav")));
    assert!(name.ends_with(".wav"), "{name}");
    t.finish();
    assert!(t.status().starts_with("Exported."), "{}", t.status());
    let expected = t.whole(t.only(0, &[0]), &folder.join("expected.wav"));
    assert!(sound(&folder.join("Part.wav")) == expected);

    let name = t.studio.tree.rect(t.row(1)[0]);
    t.secondary([name.x + name.w / 2.0, name.y + name.h / 2.0]);
    t.choose_context("Export as a sound file…");
    t.choose_place(Some(folder.join("Track.wav")));
    t.finish();
    let expected = t.whole(t.only(1, &[0]), &folder.join("expected 2.wav"));
    assert!(sound(&folder.join("Track.wav")) == expected);
}

#[test]
fn a_silent_part_makes_no_file_and_says_why() {
    let folder = Folder::new();
    let mut t = two_tracks(&folder);
    let first = t.studio.track_at(0).unwrap();
    let id = t.studio.song().new_clip_id();
    let times = ClipTimes::new(bar_start(8), bar_start(1));
    let empty = fq_model::Clip::new(times);
    t.studio.apply(Command::AddClip(first, id, Box::new(empty)));
    let (promise, told) = promise();
    let place = folder.join("Nothing.wav");
    t.studio
        .write_dragged(&Held::Parts(vec![id]), place.clone(), promise);
    t.finish();
    t.press("nothing to export", "OK");
    assert_eq!(*told.lock().unwrap(), [false]);
    assert!(!place.exists());
}
