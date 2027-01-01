//! Kills a real process while it edits and saves, then recovers its song.

mod common;

use std::{
    fs,
    io::{BufRead, BufReader},
    process::{Command as Process, Stdio},
    thread,
    time::Duration,
};

use common::{Folder, Random, create, set_sound};
use fq_format::Project;
use fq_model::{History, Song};

const PATH: &str = "FQ_CRASH_TEST_PATH";
const SOUNDS_PATH: &str = "FQ_CRASH_TEST_SOUNDS_PATH";
const SEED: &str = "FQ_CRASH_TEST_SEED";
const SAVE_EVERY: usize = 7;

/// Makes the same edits for the same seed, up to five at a time. Tells `edited` how many
/// times it has done so, which stops them by returning `false`.
fn edits(seed: u64, mut edited: impl FnMut(usize, &mut History) -> bool) {
    let mut random = Random(seed);
    let mut history = History::default();
    let mut count = 0;
    while edited(count, &mut history) {
        let together = 1 + random.below(5) as usize;
        random.edit(&mut history, together);
        count += 1;
    }
}

/// Not a test of its own. The other test runs it as the process to kill.
#[test]
fn edit_until_killed() {
    let Some(path) = std::env::var_os(PATH) else {
        return;
    };
    let seed = std::env::var(SEED).unwrap().parse().unwrap();
    let mut project = create(path.as_ref(), &Song::default()).unwrap();
    edits(seed, |count, history| {
        project.record(&history.take_changes()).unwrap();
        if count % SAVE_EVERY == SAVE_EVERY - 1 {
            project.save(history.song()).unwrap();
        }
        // Whatever has been announced must survive.
        eprintln!("made {count}");
        true
    });
}

#[test]
fn a_killed_process_loses_nothing_it_had_recorded() {
    let folder = Folder::new();
    let mut unsaved = 0;
    for round in 0..40_u64 {
        let path = folder.join(&format!("{round}.echea"));
        let seed = 0x9E37_79B9 + round;
        let mut child = Process::new(std::env::current_exe().unwrap())
            .args(["edit_until_killed", "--exact", "--nocapture"])
            .env(PATH, &path)
            .env(SEED, seed.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        lines.next().unwrap().unwrap();
        thread::sleep(Duration::from_micros(round * 1_700));
        child.kill().unwrap();
        child.wait().unwrap();
        let made = |line: String| line.strip_prefix("made ")?.parse::<usize>().ok();
        let announced = lines.map_while(Result::ok).filter_map(made).last();
        let announced = announced.unwrap_or(0);

        // Every earlier save that was finished can be read.
        for version in fq_format::versions(&path) {
            let earlier = Project::open_version(&path, version).unwrap();
            assert_eq!(earlier.problems, [""; 0], "round {round}");
        }
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.problems, [""; 0], "round {round}");
        unsaved += usize::from(opened.unsaved.is_some());
        let found = opened.unsaved.unwrap_or(opened.song);
        // It may have made more edits without having time to say so, but never only some of
        // those that belong together.
        let mut matches = false;
        edits(seed, |count, history| {
            let near = (announced..=announced + 1).contains(&count);
            matches |= near && *history.song() == found;
            count <= announced
        });
        assert!(matches, "round {round} lost an edit after {announced}");
        let _ = fs::remove_dir_all(&path);
    }
    assert!(unsaved > 5, "only {unsaved} had unsaved edits");
}

/// Not a test of its own. The other test runs it as the process to kill.
#[test]
fn add_sounds_until_killed() {
    let Some(path) = std::env::var_os(SOUNDS_PATH) else {
        return;
    };
    let mut song = Song::default();
    let mut project = create(path.as_ref(), &song).unwrap();
    for count in 0..=u32::MAX {
        let sound = count.to_le_bytes().repeat(100_000);
        let file = project.media().add(&sound, "wav").unwrap();
        let edit = set_sound(&file);
        song.apply(edit.clone()).unwrap();
        project.record(&[edit]).unwrap();
        if count as usize % SAVE_EVERY == SAVE_EVERY - 1 {
            project.save(&song).unwrap();
        }
        eprintln!("made {count}");
    }
}

#[test]
fn a_killed_process_leaves_only_whole_sounds() {
    let folder = Folder::new();
    let mut with_sound = 0;
    for round in 0..40_u64 {
        let path = folder.join(&format!("{round}.echea"));
        let mut child = Process::new(std::env::current_exe().unwrap())
            .args(["add_sounds_until_killed", "--exact", "--nocapture"])
            .env(SOUNDS_PATH, &path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        lines.next().unwrap().unwrap();
        thread::sleep(Duration::from_micros(round * 1_700));
        child.kill().unwrap();
        child.wait().unwrap();

        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.problems, [""; 0], "round {round}");
        for song in [Some(&opened.song), opened.unsaved.as_ref()] {
            for sound in song.into_iter().flat_map(Song::sound_files) {
                opened.media.read(&sound.file).unwrap();
                with_sound += 1;
            }
        }
        // Even those that no edit used yet are whole.
        for file in fs::read_dir(path.join("media")).unwrap() {
            let name = file.unwrap().file_name().into_string().unwrap();
            if !name.ends_with(".new") {
                opened.media.read(&name).unwrap();
            }
        }
        // What was left behind is in nobody's way.
        let mut project = opened.project.unwrap();
        project.keep_unsaved().unwrap();
        let first = 0_u32.to_le_bytes().repeat(100_000);
        project.media().add(&first, "wav").unwrap();
        drop(project);
        let _ = fs::remove_dir_all(&path);
    }
    assert!(with_sound >= 40, "only {with_sound} had a sound");
}
