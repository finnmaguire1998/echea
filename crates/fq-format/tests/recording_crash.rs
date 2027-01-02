//! Kills a real process while it records, then repairs its file.

use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use fq_format::recording_file::{RecordingFile, read, repair};

const PATH: &str = "FQ_RECORDING_CRASH_TEST_PATH";
/// 10 ms.
const BLOCK: u64 = 480;

fn sample(frame: u64) -> f32 {
    (frame % 8_388_608) as f32 / 8_388_608.0
}

/// Not a test of its own. The other test runs it as the process to kill.
#[test]
fn record_until_killed() {
    let Some(path) = std::env::var_os(PATH) else {
        return;
    };
    let mut file = RecordingFile::create(path.as_ref(), 48_000, 1).unwrap();
    for block in 0..u64::MAX {
        let first = block * BLOCK;
        let samples: Vec<_> = (first..first + BLOCK).map(sample).collect();
        file.append(&samples).unwrap();
        if block % 100 == 99 {
            file.save_length().unwrap();
        }
        eprintln!("wrote {}", file.frames());
    }
}

#[test]
fn a_killed_process_loses_nothing_that_it_had_written() {
    let folder = std::env::temp_dir().join(format!("fq-rec-crash-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut damaged = 0;
    for round in 0..25_u64 {
        let path = folder.join(format!("{round}.wav"));
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["record_until_killed", "--exact", "--nocapture"])
            .env(PATH, &path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let wrote = |line: String| line.strip_prefix("wrote ")?.parse::<u64>().ok();
        let first = lines.by_ref().map_while(Result::ok).find_map(wrote);
        thread::sleep(Duration::from_micros(round * 2_300));
        child.kill().unwrap();
        child.wait().unwrap();
        let last = lines.map_while(Result::ok).filter_map(wrote).last();
        let last = last.or(first).unwrap();

        let repaired = repair(&path).unwrap();
        damaged += u32::from(repaired.was_damaged);
        assert!(repaired.frames >= last, "round {round} lost some");
        let samples = read(&path, 0..repaired.frames).unwrap();
        assert_eq!(samples.len() as u64, repaired.frames);
        let is_right = |(frame, found): (u64, &f32)| *found == sample(frame);
        assert!((0..).zip(&samples).all(is_right), "round {round}");
        std::fs::remove_file(&path).unwrap();
    }
    let _ = std::fs::remove_dir_all(&folder);
    assert!(damaged > 5, "only {damaged} needed a repair");
}
