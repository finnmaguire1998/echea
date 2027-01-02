//! Saves, opens and recovers drum racks.

mod common;

use std::{collections::BTreeSet, fs, time::Instant};

use common::{Folder, Random, create, open_text, saved, text_of};
use fq_format::Project;
use fq_model::{
    Chain, Clip, ClipTimes, Command, ControlId, DeviceId, Effect, History, Note, Pad, PadId,
    PadInfo, PresetId, Song, Sound, Track, TrackId, Zone,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};

fn info(note: u8, name: &str) -> PadInfo {
    PadInfo {
        note,
        name: name.into(),
        color: 2,
        volume_db: -3.5,
        pan: 0.25,
        muted: false,
        cut_by: BTreeSet::new(),
    }
}

fn hit(pitch: u8, start: i64) -> Note {
    Note {
        pitch,
        start: start * STEP,
        length: STEP,
        velocity: 100,
    }
}

/// Adds a rack with a clip that hits each of these notes once. Each pad has a control set
/// and an effect, and the second stops the first.
fn add_rack(song: &mut Song, notes: &[(u8, &str)]) -> (TrackId, Vec<PadId>) {
    let (track, clip) = (song.new_track_id(), song.new_clip_id());
    let rack = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(Track::RACK)
        .with_clip(clip, Clip::new(ClipTimes::new(0, bar_start(2))));
    song.apply(Command::AddTrack(track, usize::MAX, Box::new(rack)))
        .unwrap();
    let ids: Vec<_> = notes
        .iter()
        .enumerate()
        .map(|(i, (note, name))| {
            let id = song.new_pad_id();
            let instrument = song.new_device_id();
            let mut sound = Sound::default();
            sound.set_preset(Some(PresetId(1)));
            sound.set_control(ControlId(7), Some(*note as f32)).unwrap();
            let effect = DeviceId::new(instrument.number() + 1);
            let pad = Pad::new(info(*note, name), instrument)
                .with_sound(sound)
                .with_effect(effect, Effect::new("freequency.echo").with_on(i % 2 == 0));
            song.apply(Command::AddPad(track, id, Box::new(pad)))
                .unwrap();
            let note = Command::AddNote(clip, song.new_note_id(), hit(*note, i as i64));
            song.apply(note).unwrap();
            id
        })
        .collect();
    if let [first, second, ..] = ids[..] {
        let mut cut = song.pad(first).unwrap().info().clone();
        cut.cut_by = [second].into();
        song.apply(Command::ChangePad(first, cut)).unwrap();
    }
    (track, ids)
}

fn kit() -> Song {
    let mut song = Song::default();
    add_rack(&mut song, &[(36, "Kick"), (38, "Snare"), (42, "Hat")]);
    song
}

fn rack_of(song: &Song) -> &Track {
    let mut tracks = song.tracks().map(|(_, track)| track);
    tracks.find(|track| track.kind() == Track::RACK).unwrap()
}

fn names(song: &Song) -> Vec<&str> {
    let pads = rack_of(song).pads();
    pads.map(|(_, pad)| pad.info().name.as_str()).collect()
}

#[test]
fn racks_come_back_exactly_from_the_file_and_the_journal() {
    let mut random = Random(0x0BAD_CAFE_1234_5678);
    let folder = Folder::new();
    let (mut pads, mut effects) = (0, 0);
    for i in 0..120 {
        let song = random.rack_song();
        for (_, track) in song.tracks() {
            pads += track.pads().count();
            effects += track
                .pads()
                .map(|(_, pad)| pad.effects().count())
                .sum::<usize>();
        }
        let path = folder.join(&format!("{i}.echea"));
        create(&path, &song).unwrap().close().unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        assert_eq!(opened.song, song);
        assert_eq!(opened.song.new_pad_id(), song.new_pad_id());
        assert_eq!(opened.song.new_device_id(), song.new_device_id());

        // More edits, which only the journal has.
        let mut project = opened.project.unwrap();
        let mut history = History::new(song.clone());
        random.edit(&mut history, 100);
        let edits = history.take_changes();
        for group in edits.chunks(3) {
            project.record(group).unwrap();
        }
        drop(project);
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        let recovered = opened.unsaved.unwrap_or(opened.song);
        assert_eq!(&recovered, history.song(), "{i}");
        assert_eq!(recovered.new_pad_id(), history.song().new_pad_id());
    }
    assert!(pads > 100 && effects > 20, "{pads} pads, {effects} effects");
}

#[test]
fn pads_are_written_in_a_form_that_people_can_read() {
    let folder = Folder::new();
    let mut song = Song::default();
    let (track, ids) = add_rack(&mut song, &[(36, "Kick")]);
    let text = text_of(&song);
    let expected = r#"
      "pads": [
        {
          "id": 0,
          "note": 36,
          "name": "Kick",
          "color": 2,
          "volume_db": -3.5,
          "pan": 0.25,
          "muted": false,
          "cut_by": [],
          "instrument": {
            "id": 2,
            "type": "freequency.synth",
"#;
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    assert!(squeeze(&text).contains(&squeeze(expected)), "{text}");
    assert!(text.contains("\"version\": 21"), "{text}");
    assert!(text.contains("\"next_pad_id\": 1"), "{text}");

    let path = saved(&folder, &song);
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let pad = song.pad(ids[0]).unwrap().clone();
    let effect = Box::new(Effect::new("a.b"));
    let new = song.new_device_id();
    project
        .record(&[
            Command::ChangePad(ids[0], info(37, "Kick")),
            Command::AddEffect(Chain::Pad(ids[0]), new, 0, effect),
            Command::RemovePad(ids[0]),
            Command::AddPad(track, ids[0], Box::new(pad.with_cuts([PadId::new(5)]))),
        ])
        .unwrap();
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    assert!(journal.starts_with("{\"journal\":22,"), "{journal}");
    for part in [
        r#"{"change_pad":{"id":0,"note":37,"name":"Kick","#,
        r#"{"add_effect":{"pad":0,"at":0,"effect":{"#,
        r#"{"remove_pad":0}"#,
        r#"{"add_pad":{"track":1,"pad":{"id":0,"note":36,"#,
        r#""cuts":[5]}}"#,
    ] {
        assert!(journal.contains(part), "{part} in {journal}");
    }
}

#[test]
fn a_song_without_pads_is_saved_as_before() {
    let song = Song::default();
    let text = text_of(&song);
    assert!(!text.contains("pad"), "{text}");
}

/// Opens a file with one thing changed, and returns the song and what was wrong.
fn damaged(song: &Song, from: &str, to: &str) -> (Song, Vec<String>) {
    let text = text_of(song);
    assert!(text.contains(from), "{from} in {text}");
    let opened = open_text(&text.replacen(from, to, 1)).unwrap();
    (opened.song, opened.problems)
}

/// Nothing else is lost: the tracks, their clips and their notes.
fn keeps_tracks_and_notes(before: &Song, after: &Song) {
    let notes = |song: &Song| song.notes().collect::<Vec<_>>();
    assert_eq!(notes(after), notes(before));
    assert_eq!(after.tracks().count(), before.tracks().count());
}

#[test]
fn a_pad_that_cannot_be_read_is_skipped_and_explained() {
    let song = kit();
    for (from, to) in [
        ("\"note\": 38", "\"note\": 200"),
        ("\"note\": 38", "\"mote\": 38"),
        (
            "\"note\": 38,\n          \"name\": \"Snare\"",
            "\"note\": 38,\n          \"name\": \"Snare\",\n          \"instrument\": 5,\n          \"x\": 1",
        ),
    ] {
        let (read, problems) = damaged(&song, from, to);
        keeps_tracks_and_notes(&song, &read);
        if to.contains("\"instrument\": 5") {
            // The real instrument comes after, so the pad is still whole.
            continue;
        }
        assert_eq!(names(&read), ["Kick", "Hat"], "{to}: {problems:?}");
        assert!(
            problems.iter().any(|p| p.contains("skipped")),
            "{to}: {problems:?}"
        );
    }
}

#[test]
fn a_pad_whose_instrument_is_unreadable_is_skipped() {
    let song = kit();
    let text = text_of(&song);
    // The second pad's instrument type, after the first track's and the first pad's.
    let place = text.match_indices("freequency.synth").nth(2).unwrap().0;
    let bad = format!(
        "{}{}",
        &text[..place],
        text[place..].replacen("freequency.synth", "", 1)
    );
    let opened = open_text(&bad).unwrap();
    keeps_tracks_and_notes(&song, &opened.song);
    assert_eq!(
        names(&opened.song),
        ["Kick", "Hat"],
        "{:?}",
        opened.problems
    );
}

#[test]
fn a_pad_whose_note_is_taken_is_skipped_and_explained() {
    let song = kit();
    let (read, problems) = damaged(&song, "\"note\": 38", "\"note\": 36");
    keeps_tracks_and_notes(&song, &read);
    assert_eq!(names(&read), ["Kick", "Hat"]);
    assert!(
        problems.iter().any(|p| p.contains("same note")),
        "{problems:?}"
    );
    // The link to the pad that went is gone too.
    let kick = rack_of(&read).pads().next().unwrap().1;
    assert!(kick.info().cut_by.is_empty());
}

#[test]
fn a_link_to_a_pad_that_is_not_there_is_dropped() {
    let song = kit();
    for to in [
        "\"cut_by\": [\n            99",
        "\"cut_by\": [\n            0",
    ] {
        // The first pad is cut by the second, whose id is 1.
        let (read, problems) = damaged(&song, "\"cut_by\": [\n            1", to);
        keeps_tracks_and_notes(&song, &read);
        assert_eq!(names(&read), ["Kick", "Snare", "Hat"]);
        let kick = rack_of(&read).pads().next().unwrap().1;
        assert!(kick.info().cut_by.is_empty(), "{to}");
        assert_eq!(problems.len(), 1, "{to}: {problems:?}");
    }
}

#[test]
fn damage_to_a_part_of_a_pad_loses_only_that_part() {
    let song = kit();
    for (from, to, problem) in [
        ("\"name\": \"Snare\"", "\"name\": 5", "name"),
        ("\"volume_db\": -3.5", "\"volume_db\": 99.0", "volume"),
        (
            "\"muted\": false,\n          \"cut_by\"",
            "\"cut_by\"",
            "mute",
        ),
        ("\"7\": 36.0", "\"7\": \"x\"", "control"),
        ("\"type\": \"freequency.echo\"", "\"type\": \"\"", "Effect"),
        ("\"id\": 0,\n          \"note\"", "\"note\"", "number"),
    ] {
        let (read, problems) = damaged(&song, from, to);
        keeps_tracks_and_notes(&song, &read);
        assert_eq!(rack_of(&read).pads().count(), 3, "{to}: {problems:?}");
        assert!(
            problems.iter().any(|p| p.contains(problem)),
            "{to}: {problems:?}"
        );
    }
}

#[test]
fn a_damaged_list_of_pads_or_rack_is_explained() {
    let song = kit();
    let (read, problems) = damaged(&song, "\"pads\": [", "\"pads\": 5, \"other\": [");
    keeps_tracks_and_notes(&song, &read);
    assert_eq!(rack_of(&read).pads().count(), 0);
    assert!(problems.iter().any(|p| p.contains("pads")), "{problems:?}");

    // A rack whose own type cannot be read is still a rack, so its pads are kept.
    let (read, problems) = damaged(&song, "\"freequency.drum-rack\"", "5");
    keeps_tracks_and_notes(&song, &read);
    assert_eq!(names(&read), ["Kick", "Snare", "Hat"], "{problems:?}");
    assert!(!problems.is_empty());

    // But pads on another kind of track are left out.
    let (read, problems) = damaged(&song, "freequency.drum-rack", "freequency.drum-kit");
    keeps_tracks_and_notes(&song, &read);
    let pads: usize = read.tracks().map(|(_, t)| t.pads().count()).sum();
    assert_eq!(pads, 0);
    assert!(problems.iter().any(|p| p.contains("pads")), "{problems:?}");
}

#[test]
fn too_many_pads_keep_the_first_ones() {
    let song = kit();
    let text = text_of(&song);
    let start = text.find("\"pads\": [").unwrap() + "\"pads\": [".len();
    let extra: String = (0..100)
        .map(|i| {
            format!(
                "{{\"id\": {}, \"note\": {}, \"name\": \"x\", \"color\": 0, \
                 \"volume_db\": 0.0, \"pan\": 0.0, \"muted\": false, \"cut_by\": [], \
                 \"instrument\": {{\"id\": {}, \"type\": \"a.b\", \"preset\": null, \
                 \"controls\": {{}}}}, \"effects\": []}},",
                100 + i,
                i,
                1000 + i
            )
        })
        .collect();
    let bad = format!("{}{extra}{}", &text[..start], &text[start..]);
    let opened = open_text(&bad).unwrap();
    keeps_tracks_and_notes(&song, &opened.song);
    assert_eq!(rack_of(&opened.song).pads().count(), Track::MOST_PADS);
    assert!(
        opened.problems.iter().any(|p| p.contains("too many pads")),
        "{:?}",
        opened.problems
    );
}

#[test]
fn a_song_cut_short_keeps_its_notes_and_the_pads_that_are_whole() {
    let song = kit();
    let text = text_of(&song);
    let mut most = 0;
    for cut in 0..text.trim_end().len() {
        let Ok(opened) = open_text(&text[..cut]) else {
            continue;
        };
        // Notes in the right place, or not at all.
        for (id, note) in opened.song.notes() {
            if let Some(original) = song.note(id) {
                assert_eq!(note, original, "cut at {cut}");
            }
        }
        for (_, track) in opened.song.tracks() {
            for (_, pad) in track.pads() {
                most = most.max(track.pads().count());
                let original = rack_of(&song)
                    .pads()
                    .find(|(_, o)| o.info().note == pad.info().note);
                assert!(original.is_some(), "cut at {cut}: {:?}", pad.info());
                assert_eq!(track.kind(), Track::RACK, "cut at {cut}");
            }
        }
    }
    assert_eq!(most, 3);
}

#[test]
fn damage_to_a_bracket_never_breaks_anything() {
    let song = kit();
    let text = text_of(&song);
    for (at, c) in text.char_indices().filter(|(_, c)| "{}[]\"".contains(*c)) {
        let bad = format!("{}{}", &text[..at], &text[at + c.len_utf8()..]);
        if let Ok(opened) = open_text(&bad) {
            assert!(opened.song.notes().count() <= 3, "at {at}");
        }
    }
}

#[test]
fn a_song_with_256_pads_saves_opens_and_recovers() {
    let mut song = Song::default();
    for _ in 0..4 {
        let notes: Vec<_> = (0..64).map(|note| (note, "Pad")).collect();
        add_rack(&mut song, &notes);
    }
    let total: usize = song.tracks().map(|(_, t)| t.pads().count()).sum();
    assert_eq!(total, Song::MOST_PADS);

    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let start = Instant::now();
    create(&path, &song).unwrap().close().unwrap();
    let save = start.elapsed();
    let start = Instant::now();
    let opened = Project::open(&path).unwrap();
    let open = start.elapsed();
    assert_eq!(opened.song, song);
    assert_eq!(opened.problems, [""; 0]);

    // Every pad is changed, and only the journal has it.
    let mut project = opened.project.unwrap();
    let mut changed = song.clone();
    let ids: Vec<_> = (song.tracks())
        .flat_map(|(_, track)| track.pads().map(|(id, _)| id))
        .collect();
    for id in ids {
        let mut new = changed.pad(id).unwrap().info().clone();
        new.volume_db = -12.0;
        let edit = Command::ChangePad(id, new);
        changed.apply(edit.clone()).unwrap();
        project.record(&[edit]).unwrap();
    }
    drop(project);
    let start = Instant::now();
    let opened = Project::open(&path).unwrap();
    let recover = start.elapsed();
    assert_eq!(opened.unsaved.as_ref(), Some(&changed));
    println!("256 pads: saved in {save:?}, opened in {open:?}, recovered in {recover:?}");
}

#[test]
fn a_damaged_file_that_is_not_json_still_gives_every_pad() {
    let mut song = kit();
    add_rack(&mut song, &[(50, "Tom")]);
    let text = text_of(&song);
    // A lost comma, so that it has to be read piece by piece.
    let bad = text.replacen(
        "\"format\": \"freequency\",",
        "\"format\": \"freequency\"",
        1,
    );
    let opened = open_text(&bad).unwrap();
    keeps_tracks_and_notes(&song, &opened.song);
    assert_eq!(opened.song, song, "{:?}", opened.problems);
}

#[test]
fn a_song_with_very_high_pad_ids_opens_as_a_copy_with_the_same_pads() {
    let song = kit();
    let text = text_of(&song).replacen(
        "\"next_pad_id\": 3",
        &format!("\"next_pad_id\": {}", 1_u64 << 52),
        1,
    );
    let opened = open_text(&text).unwrap();
    let pads = |song: &Song| {
        let pads = rack_of(song).pads();
        pads.map(|(_, pad)| (pad.info().name.clone(), pad.info().cut_by.len()))
            .collect::<Vec<_>>()
    };
    assert_eq!(pads(&opened.song), pads(&song));
    assert!(opened.song.new_pad_id() < PadId::new(10));
}

/// The kit, where every pad has a sound file of its own.
fn sounds() -> Song {
    let mut song = kit();
    let pads: Vec<_> = rack_of(&song)
        .pads()
        .map(|(_, p)| p.instrument().0)
        .collect();
    for (number, device) in (1..).zip(pads) {
        let sound = common::sound(&format!("{number:016x}.wav"), 1_000 * number);
        let set = Command::SetZone(device, Some(Box::new(Zone::whole(sound))));
        song.apply(set).unwrap();
    }
    song
}

fn zones(song: &Song) -> Vec<Option<&Zone>> {
    rack_of(song).pads().map(|(_, pad)| pad.zone()).collect()
}

#[test]
fn the_sound_files_of_pads_come_back_from_the_file_and_the_journal() {
    let song = sounds();
    let folder = Folder::new();
    let path = saved(&folder, &song);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);

    let mut history = History::new(song.clone());
    let (id, pad) = rack_of(&song).pads().next().unwrap();
    let track = song.tracks().last().unwrap().0;
    let part = Zone {
        start: 10,
        ..pad.zone().unwrap().clone()
    };
    for edit in [
        Command::SetZone(pad.instrument().0, None),
        Command::RemovePad(id),
        Command::AddPad(track, id, Box::new(pad.clone().with_zone(Some(part)))),
    ] {
        history.apply(edit).unwrap();
    }
    let mut project = opened.project.unwrap();
    project.record(&history.take_changes()).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved.as_ref(), Some(history.song()));

    // New numbers keep them too.
    let mut high = song.clone();
    high.start_pad_ids_at(PadId::new(1 << 52));
    let opened = open_text(&text_of(&high)).unwrap();
    assert!(opened.project.is_none());
    assert_eq!(zones(&opened.song), zones(&song));
}

#[test]
fn a_file_from_before_pads_had_sound_files_still_opens() {
    let song = kit();
    let folder = Folder::new();
    let path = saved(&folder, &song);
    let file = path.join("project.json");
    let text = fs::read_to_string(&file).unwrap();
    let older = text.replacen("\"version\": 21", "\"version\": 11", 1);
    assert_ne!(older, text);
    let opened = open_text(&older).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);

    let mut history = History::new(song);
    let (id, pad) = rack_of(history.song()).pads().next().unwrap();
    let info = PadInfo {
        name: "Thud".into(),
        ..pad.info().clone()
    };
    history.apply(Command::ChangePad(id, info)).unwrap();
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project.record(&history.take_changes()).unwrap();
    drop(project);
    let journal = path.join("journal.log");
    let whole = fs::read_to_string(&journal).unwrap();
    let older = whole.replacen("{\"journal\":22,", "{\"journal\":12,", 1);
    assert_ne!(older, whole);
    fs::write(&journal, older).unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.unsaved.as_ref(), Some(history.song()));
}

#[test]
fn damage_to_the_sound_file_of_a_pad_loses_only_that() {
    let song = sounds();
    let text = text_of(&song);
    let whole = zones(&song);
    let second = text.match_indices("\"zones\": [\n").nth(1).unwrap().0;
    let (before, after) = text.split_at(second);
    for (good, bad) in [
        ("0000000000000002.wav", "../../secret.wav"),
        ("\"file\"", "\"fil\""),
        ("\"loop_end\"", "\"loop\""),
        ("\"start\": 0", "\"start\": -1"),
        ("\"zones\": [", "\"zones\": 5, \"x\": ["),
        // This is no longer valid JSON.
        ("\"start\": 0", "\"start\": #"),
    ] {
        let bad = before.to_owned() + &after.replacen(good, bad, 1);
        assert_ne!(bad, text, "{good}");
        let opened = open_text(&bad).unwrap();
        let last = opened.problems.last().unwrap();
        assert!(
            last.contains("sound file of the pad “Snare”"),
            "{:?}",
            opened.problems
        );
        assert!(opened.project.is_none(), "it must not be saved over");
        assert_eq!(zones(&opened.song), [whole[0], None, whole[2]], "{bad}");
        assert_eq!(names(&opened.song), ["Kick", "Snare", "Hat"]);
        keeps_tracks_and_notes(&song, &opened.song);
    }
    // Damage somewhere else keeps them all.
    let opened = open_text(&text.replacen("\"scenes\": []", "\"scenes\": #", 1)).unwrap();
    assert_eq!(zones(&opened.song), whole, "{:?}", opened.problems);
}

#[test]
fn only_the_first_of_several_sound_files_of_a_pad_is_kept() {
    let song = sounds();
    let text = text_of(&song);
    let start = text.find("\"zones\": [\n").unwrap() + 10;
    let end = start + text[start..].find("}\n").unwrap() + 1;
    let two = format!("{0},{1}", &text[..end], &text[start..]);
    for (text, count) in [
        (two.clone(), 1),
        (two.replacen("\"scenes\": []", "\"scenes\": #", 1), 2),
    ] {
        let opened = open_text(&text).unwrap();
        assert_eq!(opened.problems.len(), count, "{:?}", opened.problems);
        let last = opened.problems.last().unwrap();
        assert!(last.contains("several sound files"), "{last}");
        assert_eq!(opened.song, song);
    }
}

#[test]
fn a_rack_with_too_much_sound_keeps_its_pads() {
    let song = sounds();
    let mut text = text_of(&song);
    for frames in [1_000, 2_000] {
        text = text.replace(&format!("\"frames\": {frames},"), "\"frames\": 30000000,");
    }
    let opened = open_text(&text).unwrap();
    let problems = &opened.problems;
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("“Snare”"), "{problems:?}");
    assert!(problems[0].contains("too much sound"), "{problems:?}");
    let there: Vec<_> = zones(&opened.song).iter().map(Option::is_some).collect();
    assert_eq!(there, [true, false, true]);
    assert_eq!(names(&opened.song), ["Kick", "Snare", "Hat"]);
    keeps_tracks_and_notes(&song, &opened.song);
}

#[test]
fn a_rack_cut_short_anywhere_never_mixes_up_its_sounds() {
    let song = sounds();
    let text = text_of(&song);
    let whole: Vec<_> = rack_of(&song)
        .pads()
        .map(|(_, pad)| (pad.info().name.clone(), pad.zone().cloned()))
        .collect();
    let mut most = 0;
    for (cut, _) in text.trim_end().char_indices() {
        let Ok(opened) = open_text(&text[..cut]) else {
            continue;
        };
        let pads = opened.song.tracks().flat_map(|(_, track)| track.pads());
        let mut count = 0;
        for (_, pad) in pads.filter(|(_, pad)| pad.zone().is_some()) {
            let found = whole.iter().find(|(name, _)| *name == pad.info().name);
            assert_eq!(found.unwrap().1.as_ref(), pad.zone(), "cut at {cut}");
            count += 1;
        }
        assert!(count >= most, "cut at {cut}");
        most = count;
        let own = opened.song.tracks().filter(|(_, t)| t.zone().is_some());
        assert_eq!(own.count(), 0, "cut at {cut}");
    }
    assert_eq!(most, 3);
}
