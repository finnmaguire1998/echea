//! Measures how often the right note is found in our own packs of recorded instruments, which
//! are too large to keep with the code.
//!
//! `cargo run --release -p fq-maker --example packs -- <folder>`
//!
//! The folder holds the unzipped packs, in folders of any depth: each instrument is a folder of
//! sounds and a `map.json` that says which note each one is. Only the sound counts here, not
//! the names of the files. It takes under a minute.
//!
//! It gives two results: every third recording of each instrument, which is what the limits
//! are for, and all others, which were used to choose the numbers in `src/pitch.rs`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

/// These were calculated, not recorded.
const LEFT_OUT: [&str; 3] = ["organ-mellow", "organ-gospel", "organ-knock"];
/// What share must be right, and what share of those that it is sure of.
const LIMITS: [f64; 2] = [0.89, 0.97];

struct Recording {
    file: PathBuf,
    key: i64,
    third: bool,
}

fn main() {
    let folder = std::env::args().nth(1).expect("give the folder of packs");
    let mut all = vec![];
    find(Path::new(&folder), &mut all);
    assert!(!all.is_empty(), "there are no instruments in {folder}");

    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![]);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |count| count.get()) {
            scope.spawn(|| {
                while let Some(recording) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let audio = fq_media::read(&fs::read(&recording.file).unwrap()).unwrap();
                    let heard = fq_maker::hear(&audio).ok();
                    results.lock().unwrap().push((recording, heard));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(recording, _)| &recording.file);

    for (recording, heard) in &results {
        let Some(heard) = heard else {
            println!("silent: {}", recording.file.display());
            continue;
        };
        if i64::from(heard.key) != recording.key {
            let sure = if heard.clear { "sure" } else { "not sure" };
            let file = recording.file.strip_prefix(&folder).unwrap().display();
            println!("{file}: heard {} {:+.0}, {sure}", heard.key, heard.cents);
        }
    }
    let mut missed = false;
    for (third, name) in [(false, "the others"), (true, "every third recording")] {
        let heard = results
            .iter()
            .filter(|(recording, _)| recording.third == third);
        let heard: Vec<_> = heard.collect();
        let right = |sure: bool| {
            let counted = heard
                .iter()
                .filter(|(_, heard)| !sure || heard.as_ref().is_some_and(|heard| heard.clear));
            let right = |(recording, heard): &&&(&Recording, Option<fq_maker::Heard>)| {
                heard
                    .as_ref()
                    .is_some_and(|heard| i64::from(heard.key) == recording.key)
            };
            (counted.clone().filter(right).count(), counted.count())
        };
        let [all, sure] = [right(false), right(true)];
        let share = |(right, all): (usize, usize)| right as f64 / all.max(1) as f64;
        println!(
            "{name}: {} of {} right ({:.1}%); sure of {}, {} right ({:.1}%)",
            all.0,
            all.1,
            100.0 * share(all),
            sure.1,
            sure.0,
            100.0 * share(sure),
        );
        missed |= third && (share(all) < LIMITS[0] || share(sure) < LIMITS[1]);
    }
    if missed {
        println!("Missed: at least 89% must be right, and 97% of those that it is sure of.");
        std::process::exit(1);
    }
}

fn find(folder: &Path, all: &mut Vec<Recording>) {
    let mut inside: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    inside.sort();
    for path in &inside {
        let left_out = LEFT_OUT.iter().any(|name| path.ends_with(name));
        if path.is_dir() && !left_out {
            find(path, all);
        }
    }
    let Ok(map) = fs::read(folder.join("map.json")) else {
        return;
    };
    let map: Value = serde_json::from_slice(&map).unwrap();
    for (i, zone) in map["zones"].as_array().unwrap().iter().enumerate() {
        all.push(Recording {
            file: folder.join(zone["file"].as_str().unwrap()),
            key: zone["key"].as_i64().unwrap(),
            third: i % 3 == 0,
        });
    }
}
