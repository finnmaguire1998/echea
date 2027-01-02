//! Writes a file beside its name first, so that a file with the chosen name is always whole.
//! Echea and the apps beside it write their files with it.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

/// Whether anything has this name, even a link that leads nowhere.
pub fn exists(place: &Path) -> bool {
    place.symlink_metadata().is_ok()
}

/// Writes a small file, such that one with the chosen name is always whole. A file that is
/// there is replaced, because the system's window has asked about it.
pub fn write_whole(place: &Path, bytes: &[u8]) -> io::Result<()> {
    let (part, mut file) = Part::new(place)?;
    file.write_all(bytes)?;
    flushed(file.sync_all())?;
    // Closed before it is renamed, which Windows requires.
    drop(file);
    part.rename(place)
}

/// Some drives, such as shared folders, cannot promise that a file has reached the disk. The
/// file is whole all the same, so only other errors count.
pub fn flushed(result: io::Result<()>) -> io::Result<()> {
    // What macOS says for some of them: this kind of drive does not know the request.
    const NOT_KNOWN: i32 = 25;
    result.or_else(|error| {
        let not_known = cfg!(target_os = "macos") && error.raw_os_error() == Some(NOT_KNOWN);
        if not_known || error.kind() == io::ErrorKind::Unsupported {
            Ok(())
        } else {
            Err(error)
        }
    })
}

/// An unfinished file. Dropping this removes it.
pub struct Part(PathBuf);

impl Part {
    /// Makes the unfinished file for `place`, beside it.
    pub fn new(place: &Path) -> io::Result<(Self, File)> {
        let mut name = OsString::from(".");
        name.push(place.file_name().unwrap_or_default());
        name.push(format!(".{}.part", std::process::id()));
        let path = place.with_file_name(name);
        // Never someone else's file.
        let file = File::create_new(&path)?;
        Ok((Self(path), file))
    }

    /// Gives the finished file its name.
    pub fn rename(self, place: &Path) -> io::Result<()> {
        // Afterwards there is nothing left for `drop` to remove.
        fs::rename(&self.0, place)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_renamed_leaves_nothing() {
        let folder = std::env::temp_dir().join(format!("fq-whole-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let place = folder.join("file");
        let (part, mut file) = Part::new(&place).unwrap();
        file.write_all(b"half").unwrap();
        drop((file, part));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        write_whole(&place, b"all").unwrap();
        assert_eq!(fs::read(&place).unwrap(), b"all");
        assert!(exists(&place));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }
}
