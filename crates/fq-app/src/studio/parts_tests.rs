//! Keeping a part with its sound, and using it in any song.

use std::{
    fs, io,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use fq_model::{Chain, Clip, ClipId, ClipTimes, Effect, Note, TrackId};
use fq_time::bar_start;
use fq_ui::tree::{Key, Modifiers};

use super::{drop_tests, file_tests::Folder, tests::Test, *};
use crate::files::Reply;
use crate::{
    part_box::PartBox,
    part_list::{Part, PartList},
    parts_folder::{self, DAMAGED},
    sound::instrument,
    track_list::Landing,
};

const WIDE: (f32, f32) = (1280.0, 800.0);

/// Stands in for the Bin, which a test cannot use: it renames the folder instead.
fn pretend_bin(path: &Path) -> io::Result<()> {
    fs::rename(path, path.with_extension("binned"))
}

fn start(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.resize(WIDE);
    t.studio.set_parts_folder(&folder.join("Parts"));
    t.studio.set_bin(pretend_bin);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t
}

impl Test {
    fn redraw(&mut self) {
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn run_command(&mut self, command: Command) {
        self.studio.apply(command);
        self.redraw();
    }

    fn top_track(&self) -> TrackId {
        self.studio.song().tracks().next().unwrap().0
    }

    fn a_clip(&self) -> ClipId {
        let mut tracks = self.studio.song().tracks();
        tracks
            .find_map(|(_, track)| track.clips().next())
            .unwrap()
            .0
    }

    fn add_note_to(&mut self, clip: ClipId, pitch: u8, start: i64) {
        let note = Note {
            pitch,
            velocity: 100,
            start,
            length: 960,
        };
        let id = self.studio.song().new_note_id();
        self.run_command(Command::AddNote(clip, id, note));
    }

    /// A synth with two notes and an echo, turned down.
    fn a_synth_beat(&mut self) {
        let clip = self.a_clip();
        self.add_note_to(clip, 48, 0);
        self.add_note_to(clip, 55, 1920);
        let track = self.top_track();
        let device = self.studio.song().new_device_id();
        let echo = Box::new(Effect::new("freequency.echo"));
        self.run_command(Command::AddEffect(Chain::Track(track), device, 0, echo));
        let mut info = self.studio.song().track(track).unwrap().info().clone();
        info.volume_db = -6.0;
        info.name = "Beat".into();
        self.run_command(Command::ChangeTrack(track, info));
    }

    fn choose_clip(&mut self, clip: ClipId) {
        let track = self.studio.song().track_of(clip).unwrap();
        self.studio.set_chosen(track);
        self.studio.tracks.clip = Some(clip);
        self.redraw();
    }

    fn box_is_open(&mut self) -> bool {
        self.studio.shell().is_part_box_open()
    }

    /// Keeps the chosen clip under this name, by the keyboard.
    fn keep_as(&mut self, name: &str) {
        self.do_it(ActionId::KeepPart);
        assert!(self.box_is_open(), "{:?}", self.studio.note_message);
        self.send(Event::Text(name.into()));
        self.key(Key::Enter);
        self.redraw();
    }

    fn part_names(&self) -> Vec<String> {
        let id = self.studio.instruments.part_list();
        let list = self.studio.tree.get::<PartList>(id).unwrap();
        list.parts().iter().map(|part| part.name.clone()).collect()
    }

    fn part_point(&mut self, place: usize, part: Part) -> [f32; 2] {
        let id = self.studio.instruments.part_list();
        self.reach(id);
        let area = self.studio.tree.rect(id);
        let [x, y] = PartList::point_of(place, part, area.w);
        [area.x + x, area.y + y]
    }

    /// Starts an empty song, without saving what there was.
    fn empty_song(&mut self) {
        self.do_it(ActionId::New);
        if self.studio.next_request().is_some() {
            self.reply(Reply::Button(2));
        }
        self.resize(WIDE);
    }

    fn press_part(&mut self, place: usize) {
        let point = self.part_point(place, Part::Name);
        self.click_point(point);
    }

    fn drag_part_to(&mut self, place: usize, to: [f32; 2]) -> Option<String> {
        let from = self.part_point(place, Part::Name);
        self.down(from);
        self.send(Event::PointerMove { point: to });
        let label = self.studio.note_message.clone();
        self.send(Event::PointerUp { point: to });
        self.redraw();
        label
    }

    /// A point on a row of the timeline, or below them all, at this bar.
    fn at_bar(&self, landing: Landing, bar: i64) -> [f32; 2] {
        let list = &self.studio.tracks.list;
        let area = list.landing_area(&self.studio.tree, landing);
        let mut x = area.x;
        while x < area.x + area.w && list.tick_under(&self.studio.tree, x) < bar_start(bar) {
            x += 1.0;
        }
        [x + 2.0, area.y + area.h / 2.0]
    }

    fn choose_for_part(&mut self, place: usize, name: &str) {
        let point = self.part_point(place, Part::More);
        self.click_point(point);
        let id = self.studio.instruments.part_menu();
        let menu = self.studio.tree.get::<MenuButton>(id).unwrap();
        assert!(menu.is_open(), "the menu is closed");
        let usable = menu.items().iter().filter(|item| !item.is_disabled());
        let index = usable.clone().position(|item| item.label() == name);
        let index = index.unwrap_or_else(|| panic!("{name} cannot be chosen"));
        self.key(Key::Home);
        (0..index).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
        self.redraw();
    }

    /// The whole song as it would be bounced.
    fn bounced(&mut self) -> (Vec<f32>, Vec<f32>) {
        self.wait_for_sounds();
        let sound = fq_compiler::render_to_end(
            self.studio.song(),
            self.studio.loader.sounds(),
            instrument,
            48_000,
            &mut |_| true,
        );
        sound.unwrap().unwrap()
    }

    fn tracks_now(&self) -> usize {
        self.studio.song().tracks().count()
    }
}

#[test]
fn keeping_a_part_asks_for_a_name() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.do_it(ActionId::KeepPart);
    assert!(t.box_is_open());
    t.key(Key::Escape);
    t.redraw();
    assert!(!t.box_is_open());
    assert_eq!(t.part_names(), Vec::<String>::new());
    assert!(parts_folder::list(&folder.join("Parts")).is_empty());

    // The track's name is offered, and selected.
    t.do_it(ActionId::KeepPart);
    t.key(Key::Enter);
    t.redraw();
    assert_eq!(t.part_names(), ["Beat"]);
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("Kept “Beat” in Your parts.")
    );

    t.keep_as("Bass line");
    assert_eq!(t.part_names(), ["Bass line", "Beat"]);
    assert!(folder.join("Parts/Bass line.echea/project.json").is_file());
}

/// Keeps the part of the only clip, deletes the first song, drags the part below the tracks
/// of an empty one and compares the exports.
fn same_in_an_empty_song(folder: &Folder, mut t: Test) {
    t.choose_clip(t.a_clip());
    let original = t.bounced();
    assert!(original.0.iter().any(|sample| *sample != 0.0));
    t.keep_as("Beat");
    // The first song, its sounds and all that the app had in memory are gone for good.
    folder.crash(t);
    fs::remove_dir_all(folder.join("Data")).unwrap();
    let _ = fs::remove_dir_all(folder.join("First.echea"));
    let mut t = start(folder);
    assert!(t.studio.song().sound_files().next().is_none());
    let to = t.at_bar(Landing::New, 0);
    t.drag_part_to(0, to);
    assert_eq!(t.tracks_now(), 2, "{:?}", t.studio.note_message);
    let copy = t.bounced();
    assert_eq!(copy.0.len(), original.0.len());
    assert!(copy == original, "it does not sound the same");

    t.undo();
    t.redraw();
    assert_eq!(t.tracks_now(), 1, "one step");
}

#[test]
fn a_synth_part_sounds_the_same_in_an_empty_song() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    same_in_an_empty_song(&folder, t);
}

#[test]
fn a_drum_part_sounds_the_same_in_an_empty_song() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.add_track(drum_kit::ID, &mut t.text);
    t.redraw();
    let first = t.top_track();
    t.run_command(Command::RemoveTrack(first));
    let add = t.studio.song().new_clip_id();
    let drums = t.top_track();
    if t.studio
        .song()
        .track(drums)
        .unwrap()
        .clips()
        .next()
        .is_none()
    {
        let clip = Clip::new(ClipTimes::new(0, bar_start(1)));
        t.run_command(Command::AddClip(drums, add, Box::new(clip)));
    }
    let clip = t.a_clip();
    t.add_note_to(clip, 36, 0);
    t.add_note_to(clip, 38, 960);
    same_in_an_empty_song(&folder, t);
}

#[test]
fn a_part_with_a_sound_file_works_after_its_song_is_deleted() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let kick = drop_tests::write(&folder.join("Kick.wav"), &drop_tests::kick());
    t.drop_files(&[kick]);
    t.wait_for_sounds();
    assert_eq!(t.tracks_now(), 2, "{:?}", t.studio.note_message);
    let first = t.top_track();
    t.run_command(Command::RemoveTrack(first));
    let clip = t.a_clip();
    t.add_note_to(clip, 60, 0);
    t.save_as(folder.join("First.echea"));
    fs::remove_file(folder.join("Kick.wav")).unwrap();
    same_in_an_empty_song(&folder, t);
    let part = folder.join("Parts/Beat.echea/media");
    assert_eq!(fs::read_dir(part).unwrap().count(), 1);
}

#[test]
fn a_track_of_the_same_kind_takes_only_the_notes() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");
    t.empty_song();
    t.redraw();
    let sound = t.studio.song().track(t.top_track()).unwrap().clone();

    let to = t.at_bar(Landing::Track(0), 4);
    let label = t.drag_part_to(0, to).unwrap();
    assert_eq!(
        label,
        "Let go to add only the notes of Beat to Track 1, at bar 5."
    );
    assert_eq!(t.tracks_now(), 1);
    let track = t.studio.song().track(t.top_track()).unwrap();
    assert_eq!(track.instrument(), sound.instrument(), "its own sound");
    assert_eq!(track.effects().count(), 0);
    let added = track
        .clips()
        .find(|(_, clip)| clip.times().start == bar_start(4));
    assert_eq!(added.unwrap().1.notes().count(), 2);
    t.undo();
    t.redraw();
    assert_eq!(t.studio.song().track(t.top_track()).unwrap(), &sound);

    // A drum track is of another kind, so it makes a new track.
    t.empty_song();
    t.redraw();
    t.studio.add_track(drum_kit::ID, &mut t.text);
    t.redraw();
    let to = t.at_bar(Landing::Track(1), 0);
    let label = t.drag_part_to(0, to).unwrap();
    assert_eq!(label, "Let go for a new track with Beat, at bar 1.");
    assert_eq!(t.tracks_now(), 3);
}

#[test]
fn the_menu_and_the_keyboard_do_everything() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");

    t.choose_for_part(0, "Add as a new track");
    assert_eq!(t.tracks_now(), 2);
    let (_, new) = t.studio.song().tracks().last().unwrap();
    assert_eq!(new.info().name, "Beat 2");
    t.undo();
    t.redraw();
    assert_eq!(t.tracks_now(), 1);

    // Enter on the row, then Shift and Enter for its menu.
    t.press_part(0);
    t.key(Key::Enter);
    t.redraw();
    assert_eq!(t.tracks_now(), 2);

    t.choose_for_part(0, "Rename…");
    assert!(t.box_is_open());
    t.send(Event::Text("Fill".into()));
    t.key(Key::Enter);
    t.redraw();
    assert_eq!(t.part_names(), ["Fill"]);

    t.press_part(0);
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    t.redraw();
    let id = t.studio.instruments.part_menu();
    assert!(t.studio.tree.get::<MenuButton>(id).unwrap().is_open());
    t.key(Key::Escape);

    t.choose_for_part(0, "Move to the Bin");
    assert_eq!(t.part_names(), Vec::<String>::new());
    assert!(folder.join("Parts/Fill.binned/project.json").is_file());
}

#[test]
fn the_button_plays_a_part_and_stops_it() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");
    let point = t.part_point(0, Part::Play);
    t.click_point(point);
    let heard = folder.join("Parts/Beat.echea");
    assert_eq!(t.studio.part_heard(), Some(heard.as_path()));
    let started = Instant::now();
    while t.studio.part_is_coming() {
        assert!(started.elapsed().as_secs() < 60, "it never comes");
        thread::sleep(Duration::from_millis(2));
        t.studio.update();
    }
    assert!(t.studio.sound.is_playing_file());
    assert_eq!(t.tracks_now(), 1, "the song is as it was");
    t.click_point(point);
    assert_eq!(t.studio.part_heard(), None::<&Path>);
    assert!(!t.studio.sound.is_playing_file());
}

#[test]
fn a_damaged_part_is_named_and_left_alone() {
    let folder = Folder::new();
    let file = folder.join("Parts/Broken.echea/project.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"not a song").unwrap();
    let mut t = start(&folder);
    assert_eq!(t.part_names(), ["Broken"]);
    t.press_part(0);
    t.key(Key::Enter);
    t.redraw();
    assert_eq!(t.tracks_now(), 1);
    assert_eq!(
        t.studio.note_message,
        Some(format!("“Broken” cannot be used: {DAMAGED}."))
    );
    assert_eq!(fs::read(&file).unwrap(), b"not a song");
}

#[test]
fn the_search_box_finds_parts() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");
    t.look_for("zzz");
    assert_eq!(t.part_names(), Vec::<String>::new());
    t.look_for("bea");
    assert_eq!(t.part_names(), ["Beat"]);
}

#[test]
fn the_box_for_a_name_fits_the_smallest_window() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.resize((640.0, 420.0));
    t.do_it(ActionId::KeepPart);
    assert!(t.box_is_open());
    let [card, field, confirm, cancel] = t.studio.ids.part_box;
    assert!(t.studio.tree.get::<PartBox>(card).is_some());
    for id in [field, confirm, cancel] {
        let area = t.studio.tree.rect(id);
        assert!(area.w > 0.0 && area.h > 0.0);
        assert!(area.x >= 0.0 && area.x + area.w <= 640.0, "{area:?}");
        assert!(area.y >= 0.0 && area.y + area.h <= 420.0, "{area:?}");
    }
    // A press elsewhere does nothing behind it, and Cancel closes it.
    t.click_point([5.0, 5.0]);
    assert!(t.box_is_open());
    t.click_on(cancel);
    t.redraw();
    assert!(!t.box_is_open());
}

#[test]
fn a_clip_has_keep_this_part_in_its_menu() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    let row = t.row(0)[4];
    let area = t.studio.tree.rect(row);
    let point = [area.x + 20.0, area.y + area.h / 2.0];
    t.secondary(point);
    t.redraw();
    t.choose_context("Keep this part…");
    t.redraw();
    assert!(t.box_is_open());
}

#[test]
fn nothing_is_offered_with_nowhere_to_keep_parts() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.choose_clip(t.a_clip());
    t.do_it(ActionId::KeepPart);
    assert!(!t.box_is_open());
}

#[test]
fn a_part_uses_the_tempo_of_the_song_it_goes_into() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");
    t.empty_song();
    t.run_command(Command::SetTempo(Tempo::new(90.0).unwrap()));
    t.press_part(0);
    t.key(Key::Enter);
    t.redraw();
    assert_eq!(t.tracks_now(), 2, "{:?}", t.studio.note_message);
    assert_eq!(t.studio.song().tempo(), Tempo::new(90.0).unwrap());
}

#[test]
fn a_part_on_its_way_never_plays_after_escape_or_in_another_song() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");
    let play = t.part_point(0, Part::Play);
    t.click_point(play);
    assert!(t.studio.part_is_coming());
    t.key(Key::Escape);
    assert_eq!(t.studio.part_heard(), None::<&Path>);
    assert!(!t.studio.part_is_coming());

    let play = t.part_point(0, Part::Play);
    t.click_point(play);
    t.empty_song();
    assert_eq!(t.studio.part_heard(), None::<&Path>);
    assert!(!t.studio.part_is_coming());
}

#[test]
fn hiding_the_panel_stops_a_part() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");
    let play = t.part_point(0, Part::Play);
    t.click_point(play);
    t.do_it(ActionId::Instruments);
    t.redraw();
    assert_eq!(t.studio.part_heard(), None::<&Path>);
}

#[test]
fn a_window_too_narrow_for_the_panel_stops_a_part() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");
    let play = t.part_point(0, Part::Play);
    t.click_point(play);
    t.resize((640.0, 420.0));
    t.redraw();
    assert_eq!(t.studio.part_heard(), None::<&Path>);
}

#[test]
fn emptying_the_search_box_brings_every_part_back() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.a_synth_beat();
    t.choose_clip(t.a_clip());
    t.keep_as("Beat");
    t.look_for("zzz");
    assert_eq!(t.part_names(), Vec::<String>::new());
    t.key(Key::Escape);
    t.redraw();
    assert_eq!(t.part_names(), ["Beat"]);
}
