use std::io::Cursor;

use super::*;

/// A disk in memory that can be full.
struct Disk {
    bytes: Cursor<Vec<u8>>,
    room: usize,
    syncs: usize,
}

impl Disk {
    fn new(room: usize) -> Self {
        Self {
            bytes: Cursor::default(),
            room,
            syncs: 0,
        }
    }
}

impl Read for Disk {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.bytes.read(buffer)
    }
}

impl Write for Disk {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let at = self.bytes.position() as usize;
        let fits = self.room.saturating_sub(at).min(buffer.len());
        if fits == 0 && !buffer.is_empty() {
            return Err(ErrorKind::StorageFull.into());
        }
        self.bytes.write(&buffer[..fits])
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Disk {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.bytes.seek(to)
    }
}

impl Store for Disk {
    fn resize(&mut self, length: u64) -> io::Result<()> {
        self.bytes.get_mut().resize(length as usize, 0);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        self.syncs += 1;
        Ok(())
    }
}

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(*bytes[at..].first_chunk().unwrap())
}

#[test]
fn a_finished_file_is_an_ordinary_wav() {
    let mut file = RecordingFile::on(Disk::new(9_999), 48_000, 1).unwrap();
    file.append(&[0.5, -0.5, 1.0]).unwrap();
    assert_eq!(file.frames(), 3);
    let bytes = file.finish().unwrap().bytes.into_inner();
    // Nine bytes of sound, and a spare one because that is odd.
    assert_eq!(bytes.len(), 80 + 10);
    assert_eq!((&bytes[..4], number(&bytes, 4)), (&b"RIFF"[..], 82));
    assert_eq!(&bytes[8..16], b"WAVEJUNK");
    assert_eq!(number(&bytes, 16), 28);
    assert_eq!(&bytes[48..52], b"fmt ");
    #[rustfmt::skip]
    // One channel, 48,000 frames and 144,000 bytes a second, 3 bytes in each frame.
    assert_eq!(bytes[52..72], [
        16, 0, 0, 0, 1, 0, 1, 0, 0x80, 0xBB, 0, 0, 0x80, 0x32, 2, 0, 3, 0, 24, 0,
    ]);
    assert_eq!((&bytes[72..76], number(&bytes, 76)), (&b"data"[..], 9));
    assert_eq!(bytes[80..], [0, 0, 0x40, 0, 0, 0xC0, 0xFF, 0xFF, 0x7F, 0]);
}

#[test]
fn saving_the_length_makes_the_file_whole_up_to_there() {
    let mut file = RecordingFile::on(Disk::new(9_999), 44_100, 2).unwrap();
    file.append(&[0.1; 20]).unwrap();
    file.save_length().unwrap();
    assert!(file.store.syncs >= 2);
    file.append(&[0.1; 6]).unwrap();
    let bytes = file.store.bytes.get_ref();
    assert_eq!(number(bytes, 76), 60);
    assert_eq!(number(bytes, 4), 72 + 60);
    assert_eq!(bytes.len(), 80 + 78);
}

#[test]
fn a_full_disk_keeps_every_whole_frame_before_it() {
    for room in 80..120 {
        let mut file = RecordingFile::on(Disk::new(room), 48_000, 2).unwrap();
        let mut kept = 0;
        let error = loop {
            match file.append(&[0.25; 4]) {
                Ok(()) => kept += 2,
                Err(error) => break error,
            }
        };
        assert_eq!(error.kind(), ErrorKind::StorageFull);
        assert_eq!(file.frames(), kept);
        let bytes = file.finish().unwrap().bytes.into_inner();
        assert_eq!(bytes.len() as u64, 80 + kept * 6);
        assert_eq!(u64::from(number(&bytes, 76)), kept * 6);
    }
}

/// A file in a folder of its own, which is deleted afterwards.
struct Place(std::path::PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("fq-rec-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder.join("take.wav"))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn a_file_that_was_cut_off_is_repaired() {
    let place = Place::new("repair");
    let whole = |extra: &[u8], said: u32| {
        let mut file = RecordingFile::on(Disk::new(9_999), 48_000, 1).unwrap();
        file.append(&[0.5; 10]).unwrap();
        file.save_length().unwrap();
        let mut bytes = file.store.bytes.into_inner();
        bytes.extend(extra);
        bytes[76..80].copy_from_slice(&said.to_le_bytes());
        bytes
    };
    for (extra, said, frames) in [
        // It grew since the length was saved, by two samples and a part of one.
        (&[0, 0, 0x40, 0, 0, 0x40, 7][..], 30, 12),
        // The length reached the disk, but the sound did not.
        (&[][..], 3_000, 10),
        // Nothing was saved after the start.
        (&[][..], 0, 10),
    ] {
        std::fs::write(&place.0, whole(extra, said)).unwrap();
        let repaired = repair(&place.0).unwrap();
        let expected = Repaired {
            sample_rate: 48_000,
            channels: 1,
            frames,
            was_damaged: true,
        };
        assert_eq!(repaired, expected);
        let bytes = std::fs::read(&place.0).unwrap();
        assert_eq!(u64::from(number(&bytes, 76)), frames * 3);
        assert_eq!(read(&place.0, 0..99).unwrap(), vec![0.5; frames as usize]);
        // The second time there is nothing to do.
        let again = repair(&place.0).unwrap();
        assert_eq!((again.frames, again.was_damaged), (frames, false));
        assert_eq!(std::fs::read(&place.0).unwrap(), bytes);
    }
}

#[test]
fn a_finished_file_is_left_alone() {
    let place = Place::new("finished");
    for samples in [0, 1, 2, 3] {
        let _ = std::fs::remove_file(&place.0);
        let mut file = RecordingFile::create(&place.0, 48_000, 1).unwrap();
        file.append(&vec![0.5; samples]).unwrap();
        file.finish().unwrap();
        let before = std::fs::read(&place.0).unwrap();
        assert!(!repair(&place.0).unwrap().was_damaged, "{samples}");
        assert_eq!(std::fs::read(&place.0).unwrap(), before);
    }
}

#[test]
fn only_our_own_recordings_are_changed() {
    let place = Place::new("other");
    let mut other = Vec::new();
    crate::wav::write_stereo(&mut other, 48_000, &[0.5; 30], &[0.5; 30]).unwrap();
    for bytes in [&other[..], b"", b"RIFF", &[0; 200]] {
        std::fs::write(&place.0, bytes).unwrap();
        let error = repair(&place.0).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&place.0).unwrap(), bytes);
    }
}

#[test]
fn an_existing_file_is_never_overwritten() {
    let place = Place::new("existing");
    std::fs::write(&place.0, "precious").unwrap();
    assert!(RecordingFile::create(&place.0, 48_000, 1).is_err());
    assert_eq!(std::fs::read(&place.0).unwrap(), b"precious");
}

#[test]
fn part_of_a_file_can_be_read() {
    let place = Place::new("part");
    let mut file = RecordingFile::create(&place.0, 48_000, 2).unwrap();
    let samples: Vec<f32> = (0..20).map(|i| i as f32 / 64.0).collect();
    file.append(&samples).unwrap();
    // Also while it is still being written.
    assert_eq!(read(&place.0, 2..4).unwrap(), samples[4..8]);
    file.finish().unwrap();
    assert_eq!(read(&place.0, 8..99).unwrap(), samples[16..]);
    assert!(read(&place.0, 50..60).unwrap().is_empty());
}

/// Needs a file with holes, which take no room on the disk.
#[cfg(unix)]
#[test]
fn a_recording_can_pass_four_gigabytes() {
    let place = Place::new("long");
    let mut file = RecordingFile::create(&place.0, 48_000, 2).unwrap();
    let just_under = (u64::from(u32::MAX) - 80) / 6;
    file.frames = just_under;
    file.save_length().unwrap();
    let head = |place: &Place| {
        let mut head = [0; 80];
        File::open(&place.0).unwrap().read_exact(&mut head).unwrap();
        head
    };
    assert_eq!(&head(&place)[..4], b"RIFF");
    file.append(&[0.5; 2_000]).unwrap();
    file.save_length().unwrap();
    let frames = just_under + 1_000;
    let check = |head: [u8; 80]| {
        let long = |at: usize| u64::from_le_bytes(*head[at..].first_chunk().unwrap());
        assert_eq!((&head[..4], number(&head, 4)), (&b"RF64"[..], u32::MAX));
        assert_eq!((&head[12..16], number(&head, 16)), (&b"ds64"[..], 28));
        assert_eq!((long(20), long(28)), (72 + frames * 6, frames * 6));
        assert_eq!(long(36), frames);
        assert_eq!(number(&head, 76), u32::MAX);
    };
    check(head(&place));
    // It is killed here, after a little more.
    file.append(&[0.25; 3]).unwrap();
    drop(file);
    let repaired = repair(&place.0).unwrap();
    assert_eq!((repaired.frames, repaired.was_damaged), (frames + 1, true));
    let end = read(&place.0, frames - 1..frames + 5).unwrap();
    assert_eq!(end, [0.5, 0.5, 0.25, 0.25]);
    assert!(!repair(&place.0).unwrap().was_damaged);
}
