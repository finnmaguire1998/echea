//! The user's own sounds: saving, using, renaming and deleting them, and how new instruments
//! and effects start.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use fq_model::{Chain, Command, ControlId, DeviceId, Effect, Track};
use fq_ui::tree::{Key, Modifiers};

use super::{drop_tests, tests::Test, *};
use crate::{
    instruments::Request,
    instruments::{items, search},
    own_sounds::{self, heard_as},
};

const SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: false,
    control: false,
};
const CUTOFF: ControlId = ControlId(30);

/// A folder of its own, which is empty.
fn folder(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("fq-own-{name}-{}-{number}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// A studio whose sounds are kept in `sounds` and whose other files are in `data`.
fn studio(data: &Path, sounds: &Path) -> Test {
    let mut t = Test::with_folder(Some(data));
    t.studio.set_own_sounds_folder(sounds);
    t.resize((1280.0, 800.0));
    t
}

impl Test {
    fn run_action(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn device(&self) -> DeviceId {
        self.current().instrument().0
    }

    /// Changes the sound of the chosen track, and adds an effect.
    fn change_sound_and_add_echo(&mut self) {
        let device = self.device();
        let track = self.studio.tracks.chosen;
        let echo = self.studio.song().new_device_id();
        for command in [
            Command::SetControl(device, CUTOFF, Some(700.0)),
            Command::AddEffect(
                Chain::Track(track),
                echo,
                0,
                Box::new(Effect::new("freequency.echo")),
            ),
        ] {
            self.studio.history.apply(command).unwrap();
        }
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn own_names(&self) -> Vec<&'static str> {
        let items = self.studio.own_items().into_iter();
        items.map(|item| item.name).collect()
    }

    /// Types a name in the field that shows after a save, and presses Return.
    fn name_it(&mut self, name: &str) {
        let field = self.studio.instruments.own_name();
        assert_eq!(self.studio.tree.focused(), Some(field), "the field has it");
        for letter in name.chars() {
            self.send(Event::Text(letter.to_string()));
        }
        self.key(Key::Enter);
    }
}

#[test]
fn a_saved_sound_is_listed_named_and_found_and_can_be_renamed() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.change_sound_and_add_echo();
    t.run_action(ActionId::SaveSoundAsNew);
    t.name_it("Glass Harbour");
    assert_eq!(t.own_names(), ["Glass Harbour"]);
    assert!(sounds.join("Glass Harbour.echea").is_dir());
    let items = t.studio.own_items();
    assert_eq!(crate::sound_panel::sound_name(t.current()), "Glass Harbour");
    let found = search("glass", &items);
    assert_eq!(found.first().map(|item| item.id), Some(items[0].id));
    let entries = t.studio.entries();
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == ActionId::Preset(items[0].id)),
        "Find lists it"
    );
}

#[test]
fn a_saved_sound_gives_another_song_the_same_sound_and_its_effects() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.change_sound_and_add_echo();
    t.run_action(ActionId::SaveTrackAsNew);
    t.key(Key::Enter);
    let saved = heard_as(t.current());
    let id = t.studio.own_items()[0].id;

    let mut other = studio(&folder("data"), &sounds);
    assert_ne!(heard_as(other.current()), saved);
    other.run_action(ActionId::Preset(id));
    assert_eq!(heard_as(other.current()), saved);
    assert_eq!(
        other.current().instrument().1.preset().map(|p| p.0),
        Some(id.0)
    );
    // Saving changes neither song, and one Undo takes the whole sound away.
    assert!(other.undo());
    assert_ne!(heard_as(other.current()), saved);
}

#[test]
fn an_instrument_sound_leaves_the_effects_of_the_track_it_goes_on() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.change_sound_and_add_echo();
    t.run_action(ActionId::SaveSoundAsNew);
    t.key(Key::Enter);
    let id = t.studio.own_items()[0].id;
    let mut other = studio(&folder("data"), &sounds);
    other.run_action(ActionId::Preset(id));
    assert_eq!(other.current().effects().count(), 0);
    assert_eq!(other.current().instrument().1.control(CUTOFF), Some(700.0));
}

#[test]
fn saving_again_replaces_it_and_changing_or_deleting_leaves_songs_alone() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.change_sound_and_add_echo();
    t.run_action(ActionId::SaveSoundAsNew);
    t.key(Key::Enter);
    let id = t.studio.own_items()[0].id;
    let mut user = studio(&folder("data"), &sounds);
    user.run_action(ActionId::Preset(id));
    let used = user.studio.song().clone();

    let device = t.device();
    let change = Command::SetControl(device, CUTOFF, Some(200.0));
    t.studio.history.apply(change).unwrap();
    t.run_action(ActionId::SaveSound);
    assert_eq!(t.own_names().len(), 1);
    user.studio.look_for_own_sounds();
    assert_eq!(*user.studio.song(), used);

    t.studio.delete_own(id);
    t.studio.refresh();
    assert!(t.own_names().is_empty());
    assert!(t.status().contains("keep their sound"), "{}", t.status());
    user.studio.look_for_own_sounds();
    assert_eq!(*user.studio.song(), used);
}

#[test]
fn a_sound_with_a_sound_file_brings_its_own_copy() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let files = folder("files");
    let file = drop_tests::write(&files.join("knock.wav"), &[0.1; 4_800]);
    let mut t = studio(&data, &sounds);
    t.drop_and_wait(&[file]);
    let zone = t.current().zone().expect("a sampler has its file").clone();
    t.run_action(ActionId::SaveSoundAsNew);
    t.key(Key::Enter);
    let id = t.studio.own_items()[0].id;
    fs::remove_dir_all(&files).unwrap();

    let kept = own_sounds::list(&sounds);
    let held = kept[0].held.as_ref().ok().unwrap();
    assert!(held.media.has(&zone.sound.file));

    let mut other = studio(&folder("data"), &sounds);
    other.run_action(ActionId::Preset(id));
    other.wait_for_sounds();
    assert_eq!(other.current().zone(), Some(&zone));
    let media = other.studio.files.media().expect("the song has sounds");
    assert!(media.has(&zone.sound.file), "it has its own copy");
    fs::remove_dir_all(&sounds).unwrap();
    assert!(
        media.has(&zone.sound.file),
        "which outlasts the saved sound"
    );
}

#[test]
fn a_damaged_sound_is_named_and_the_others_still_work() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.change_sound_and_add_echo();
    t.run_action(ActionId::SaveSoundAsNew);
    t.name_it("Good");
    t.run_action(ActionId::SaveSoundAsNew);
    t.name_it("Bad");
    fs::write(sounds.join("Bad.echea/project.json"), "{ not a song").unwrap();

    let mut other = studio(&folder("data"), &sounds);
    assert_eq!(other.own_names(), ["Good"]);
    other.studio.refresh();
    assert!(other.status().contains("“Bad”"), "{}", other.status());
    let id = other.studio.own_items()[0].id;
    other.run_action(ActionId::Preset(id));
    assert_eq!(other.current().instrument().1.control(CUTOFF), Some(700.0));
}

#[test]
fn new_effects_and_tracks_start_as_the_user_said_until_the_usual_is_put_back() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    let mut usual = heard_as(t.current());
    usual.1 = super::usual_sound();
    usual.1.set_preset(None);
    t.change_sound_and_add_echo();
    let echo = t.current().effects().next().unwrap().0;
    let mix = Command::SetControl(echo, ControlId(3), Some(0.9));
    t.studio.history.apply(mix).unwrap();
    let chosen = t.current().effects().next().unwrap().1.clone();
    t.studio.start_effect_like_this(echo);
    t.run_action(ActionId::StartLikeThis);

    // Another song, and the app opened again.
    let mut other = studio(&data, &sounds);
    other.run_action(ActionId::AddTrack(Track::SYNTH));
    assert_eq!(other.current().instrument().1.control(CUTOFF), Some(700.0));
    other.run_action(ActionId::AddEffect("freequency.echo"));
    let added = other.current().effects().next().unwrap().1.clone();
    assert_eq!(added, chosen);

    other.run_action(ActionId::UsualStart);
    other.studio.usual_start("freequency.echo");
    other.run_action(ActionId::AddTrack(Track::SYNTH));
    assert_eq!(heard_as(other.current()), usual);
    other.run_action(ActionId::AddEffect("freequency.echo"));
    let added = other.current().effects().next().unwrap().1;
    assert_eq!(*added, Effect::new("freequency.echo"));
}

#[test]
fn the_menu_of_an_own_sound_renames_it_and_asks_before_deleting_by_keyboard() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.run_action(ActionId::SaveSoundAsNew);
    t.name_it("Mine");
    t.studio.tracks.to_focus = Some(t.studio.instruments.sound_list());
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    // The keyboard goes to the first row, which is the user's own.
    t.key(Key::Home);
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: SHIFT,
        repeat: false,
    });
    t.choose_context("Delete…");
    assert_eq!(t.own_names(), ["Mine"], "it asks first");
    t.choose_context("Keep it");
    assert_eq!(t.own_names(), ["Mine"]);
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: SHIFT,
        repeat: false,
    });
    t.choose_context("Delete…");
    t.choose_context("Delete “Mine” for good");
    assert!(t.own_names().is_empty());
}

/// Each pad's note and sound, and the notes of the pads that cut it.
fn pads(track: &Track) -> Vec<(u8, fq_model::Sound, Vec<u8>)> {
    let note_of = |id| track.pads().find(|(other, _)| *other == id);
    let notes = |ids: &std::collections::BTreeSet<fq_model::PadId>| {
        let found = ids.iter().filter_map(|id| note_of(*id));
        found.map(|(_, pad)| pad.info().note).collect()
    };
    let pads = track.pads().map(|(_, pad)| {
        let (_, sound) = pad.instrument();
        (pad.info().note, sound.clone(), notes(&pad.info().cut_by))
    });
    pads.collect()
}

#[test]
fn a_drum_sound_brings_its_pads_and_what_cuts_what() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.run_action(ActionId::AddTrack(fq_devices::drum_kit::ID));
    let device = t.current().pads().next().unwrap().1.instrument().0;
    let change = Command::SetControl(device, ControlId(2), Some(0.8));
    t.studio.history.apply(change).unwrap();
    assert!(pads(t.current()).iter().any(|pad| !pad.2.is_empty()));
    let saved = pads(t.current());
    t.run_action(ActionId::SaveSoundAsNew);
    t.key(Key::Enter);
    let id = t.studio.own_items()[0].id;

    let mut other = studio(&folder("data"), &sounds);
    other.run_action(ActionId::AddTrack(fq_devices::drum_kit::ID));
    assert_ne!(pads(other.current()), saved);
    other.run_action(ActionId::Preset(id));
    assert_eq!(pads(other.current()), saved);
}

/// Opens the menu of the user's first sound in the list, by keyboard.
fn open_sound_menu(t: &mut Test) {
    t.studio.tracks.to_focus = Some(t.studio.instruments.sound_list());
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.key(Key::Home);
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: SHIFT,
        repeat: false,
    });
}

#[test]
fn an_own_sound_can_be_the_one_that_new_tracks_take() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.change_sound_and_add_echo();
    t.run_action(ActionId::SaveSoundAsNew);
    t.key(Key::Enter);
    open_sound_menu(&mut t);
    t.choose_context("Use for new tracks");
    let mut other = studio(&data, &sounds);
    other.run_action(ActionId::AddTrack(Track::SYNTH));
    assert_eq!(other.studio.song().tracks().count(), 2);
    assert_eq!(other.current().instrument().1.control(CUTOFF), Some(700.0));
}

#[test]
fn a_drum_sound_of_your_own_is_not_offered_for_new_synth_tracks() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.run_action(ActionId::AddTrack(fq_devices::drum_kit::ID));
    t.run_action(ActionId::SaveSoundAsNew);
    t.key(Key::Enter);
    open_sound_menu(&mut t);
    let items = t.context();
    let labels: Vec<_> = items.iter().map(|item| item.label()).collect();
    assert!(labels.contains(&"Use on this track"), "{labels:?}");
    assert!(!labels.contains(&"Use for new tracks"), "{labels:?}");
}

#[test]
fn the_latest_choice_of_how_new_synth_tracks_sound_wins() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    let lit = super::panel::lit_sound(t.current()).unwrap();
    let chosen = items(&[]).into_iter().find(|item| item.id == lit);
    assert!(chosen.is_some());
    t.studio.choose_new_sound(chosen);
    t.change_sound_and_add_echo();
    t.run_action(ActionId::StartLikeThis);
    t.run_action(ActionId::AddTrack(Track::SYNTH));
    assert_eq!(t.current().instrument().1.control(CUTOFF), Some(700.0));
}

#[test]
fn every_damaged_file_is_named_also_those_of_how_new_ones_start() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.run_action(ActionId::SaveSoundAsNew);
    t.name_it("First");
    t.run_action(ActionId::SaveSoundAsNew);
    t.name_it("Second");
    for name in ["First", "Second"] {
        let file = sounds.join(format!("{name}.echea/project.json"));
        fs::write(file, "{ not a song").unwrap();
    }
    let mut other = studio(&folder("data"), &sounds);
    other.studio.refresh();
    let status = other.status();
    assert!(
        status.contains("“First”") && status.contains("“Second”"),
        "{status}"
    );

    t.run_action(ActionId::StartLikeThis);
    let start = data.join("Starts/freequency.synth.echea/project.json");
    assert!(start.is_file(), "{start:?}");
    fs::write(start, "{ not a song").unwrap();
    let mut again = studio(&data, &folder("sounds"));
    again.studio.refresh();
    let status = again.status();
    assert!(status.contains("start"), "{status}");
}

#[test]
fn trying_a_sound_that_plays_a_file_says_why_it_is_silent() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let file = drop_tests::write(&folder("files").join("knock.wav"), &[0.1; 4_800]);
    let mut t = studio(&data, &sounds);
    t.drop_and_wait(&[file]);
    t.run_action(ActionId::SaveSoundAsNew);
    t.key(Key::Enter);
    let mut other = studio(&folder("data"), &sounds);
    let item = other.studio.own_items()[0];
    other
        .studio
        .use_instruments(Request::Again(item), &mut other.text);
    other.studio.refresh();
    let status = other.status();
    assert!(status.contains("sound file"), "{status}");
}

/// What a track alone sounds like, playing a few notes.
fn rendered(track: &Track, files: Option<&fq_format::Media>) -> [Vec<f32>; 2] {
    use fq_model::{Clip, ClipId, ClipTimes, Note, NoteId, Song, TrackId};
    let mut song = Song::default();
    let note = Note {
        pitch: 60,
        start: 0,
        length: 960,
        velocity: 100,
    };
    // The first track goes before, as its devices may have the same numbers. A song cannot
    // be empty, so another takes its place for a moment.
    let spare = song.new_track_id();
    let device = DeviceId::new(8_000);
    let empty = Track::new(song.new_track_info(), device);
    song.apply(Command::AddTrack(spare, 1, Box::new(empty)))
        .unwrap();
    song.apply(Command::RemoveTrack(TrackId::new(0))).unwrap();
    let id = song.new_track_id();
    song.apply(Command::AddTrack(id, 0, Box::new(track.clone())))
        .unwrap();
    song.apply(Command::RemoveTrack(spare)).unwrap();
    let old: Vec<_> = track.clips().map(|(clip, _)| clip).collect();
    for clip in old {
        song.apply(Command::RemoveClip(clip)).unwrap();
    }
    let clip = ClipId::new(9_000);
    let times = ClipTimes::new(0, fq_time::bar_start(1));
    let add = Command::AddClip(id, clip, Box::new(Clip::new(times)));
    song.apply(add).unwrap();
    let add = Command::AddNote(clip, NoteId::new(9_000), note);
    song.apply(add).unwrap();
    assert!(files.is_none(), "this one plays no file");
    let sound = fq_compiler::render_to_end(
        &song,
        &fq_compiler::Sounds::default(),
        crate::sound::instrument,
        48_000,
        &mut |_| true,
    );
    let (left, right) = sound.unwrap().expect("nothing cancels it");
    [left, right]
}

#[test]
fn a_saved_sound_gives_the_same_samples_in_another_song() {
    let (data, sounds) = (folder("data"), folder("sounds"));
    let mut t = studio(&data, &sounds);
    t.change_sound_and_add_echo();
    let made = rendered(t.current(), None);
    assert!(made[0].iter().any(|sample| sample.abs() > 0.01));
    t.run_action(ActionId::SaveTrackAsNew);
    t.key(Key::Enter);
    let id = t.studio.own_items()[0].id;

    // One with more tracks, so that every number in it is another.
    let mut other = studio(&folder("data"), &sounds);
    other.run_action(ActionId::AddTrack(fq_devices::drum_kit::ID));
    other.run_action(ActionId::AddTrack(Track::SYNTH));
    other.run_action(ActionId::Preset(id));
    assert!(rendered(other.current(), None) == made);
}
