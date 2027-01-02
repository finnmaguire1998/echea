use std::time::{Duration, Instant};

use super::*;
use crate::testing::{Folder, sine, wav};

/// Everything that is said about these, once it is done.
fn all(paths: Vec<PathBuf>, room: (usize, u64)) -> (usize, Vec<Arc<Item>>, Vec<(String, String)>) {
    let mut loader = Loader::default();
    loader.read(paths, room, None, 1);
    let (mut total, mut items, mut refused) = (0, Vec::new(), Vec::new());
    let started = Instant::now();
    while loader.is_busy() {
        assert!(started.elapsed() < Duration::from_secs(60), "it hangs");
        match loader.next() {
            Some(News::Found(found)) => total = found,
            Some(News::Read(item)) => items.push(item),
            Some(News::Refused { name, why }) => refused.push((name, why)),
            Some(_) | None => thread::sleep(Duration::from_millis(1)),
        }
    }
    (total, items, refused)
}

const ROOM: (usize, u64) = (256, 10_000_000);

#[test]
fn a_folder_gives_its_sound_files_in_order_and_a_bad_file_is_named() {
    let folder = Folder::new("folder");
    folder.write("b.wav", &wav(&sine(62, 0.5)));
    folder.write("a/c.WAV", &wav(&sine(60, 0.5)));
    folder.write("notes.txt", b"not a sound");
    folder.write("._b.wav", b"from another system");
    folder.write("c.wav", b"not a sound either");
    let (total, items, refused) = all(vec![folder.path()], ROOM);
    assert_eq!(total, 3);
    let names: Vec<_> = items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["c.WAV", "b.wav"]);
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].0, "c.wav");
}

#[test]
fn a_file_that_was_dropped_by_itself_is_refused_with_its_name() {
    let folder = Folder::new("by-itself");
    let text = folder.write("notes.txt", b"not a sound");
    let missing = folder.path().join("gone.wav");
    let (total, items, refused) = all(vec![text, missing], ROOM);
    assert_eq!((total, items.len()), (2, 0));
    assert_eq!(refused[0].0, "notes.txt");
    assert_eq!(refused[1].0, "gone.wav");
}

#[test]
fn a_recording_is_heard_and_ready() {
    let folder = Folder::new("heard");
    let path = folder.write("tone soft.wav", &wav(&sine(69, 0.5)));
    let (_, items, _) = all(vec![path], ROOM);
    let item = &items[0];
    assert_eq!((item.heard.key, item.heard.clear), (69, true));
    assert_eq!(item.named.soft, Some(true));
    assert_eq!((item.sample_rate, item.frames), (48_000, 24_000));
    assert_eq!(item.picture.len(), PICTURE_PARTS);
    assert!(item.picture.contains(&1.0));
}

#[test]
fn what_does_not_fit_is_refused() {
    let folder = Folder::new("full");
    for name in ["a.wav", "b.wav", "c.wav"] {
        folder.write(name, &wav(&sine(60, 0.5)));
    }
    let (_, items, refused) = all(vec![folder.path()], (2, 10_000_000));
    assert_eq!((items.len(), refused.len()), (2, 1));
    assert_eq!(refused[0], ("c.wav".into(), NO_ROOM.into()));
    let (_, items, refused) = all(vec![folder.path()], (256, 30_000));
    assert_eq!((items.len(), refused.len()), (1, 2));
}

/// The room is in minutes, so a second at a high rate takes no more than one at 48,000.
#[test]
fn a_recording_at_a_high_rate_takes_no_more_room() {
    let folder = Folder::new("high rate");
    let mut bytes = wav(&sine(69, 1.0));
    bytes[24..28].copy_from_slice(&96_000_u32.to_le_bytes());
    bytes[28..32].copy_from_slice(&192_000_u32.to_le_bytes());
    let path = folder.write("tone.wav", &bytes);
    // Half a second of room at 48,000, which its 48,000 samples just fit.
    let (_, items, refused) = all(vec![path], (256, 24_000));
    assert_eq!((items.len(), refused.len()), (1, 0), "{refused:?}");
    assert_eq!((items[0].frames, items[0].counted()), (48_000, 24_000));
}

/// Nor does a second at a lower rate take less.
#[test]
fn a_recording_at_44_100_takes_as_much_room_for_each_second() {
    let folder = Folder::new("low rate");
    let mut bytes = wav(&sine(69, 1.0));
    bytes[24..28].copy_from_slice(&44_100_u32.to_le_bytes());
    bytes[28..32].copy_from_slice(&88_200_u32.to_le_bytes());
    let path = folder.write("tone.wav", &bytes);
    // Its 48,000 samples last longer than a second here.
    let (_, items, _) = all(vec![path], (256, 60_000));
    assert_eq!((items[0].frames, items[0].counted()), (48_000, 52_245));
}
