//! Opens files in a project folder, which may have come from a stranger.
//!
//! A link in the folder could lead to any of the user's own files, and a named
//! pipe could make the app wait for ever. So only ordinary files are used.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read},
    path::Path,
};

/// Makes the system itself refuse links, and never wait. These are fixed parts
/// of each system's interface. Where they are not known, [`open`] still looks
/// before and after.
#[cfg(target_vendor = "apple")]
const FLAGS: i32 = 0x0100 | 0x0004;
#[cfg(all(target_os = "linux", any(target_arch = "x86", target_arch = "x86_64")))]
const FLAGS: i32 = 0x2_0000 | 0x0800;
#[cfg(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64")))]
const FLAGS: i32 = 0x8000 | 0x0800;
#[cfg(all(
    unix,
    not(target_vendor = "apple"),
    not(all(
        target_os = "linux",
        any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "arm",
            target_arch = "aarch64"
        )
    ))
))]
const FLAGS: i32 = 0;

fn refuse_links(options: &mut OpenOptions) {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(options, FLAGS);
    // This opens the link itself, which is then not an ordinary file.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(options, 0x0020_0000);
    #[cfg(not(any(unix, windows)))]
    let _ = options;
}

/// Opens an ordinary file. Links and everything else are refused.
pub fn open(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    check(path)?;
    refuse_links(options);
    // Someone may have swapped the file since, so ask again about this one.
    let file = options.open(path).map_err(|error| match check(path) {
        Err(reason) if reason.kind() == ErrorKind::InvalidInput => reason,
        _ => error,
    })?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(not_ordinary(path))
    }
}

/// Fails if this file has another name somewhere, because writing to it would
/// change that one too. Windows cannot say so yet.
pub fn check_only_name(file: &File, path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&file.metadata()?) > 1 {
        let reason = format!(
            "“{}” is linked to another file, which would be changed too",
            name(path)
        );
        return Err(io::Error::new(ErrorKind::InvalidInput, reason));
    }
    let _ = (file, path);
    Ok(())
}

/// Fails if something other than an ordinary file is there. A missing file is
/// fine.
pub fn check(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(found) if !found.is_file() => Err(not_ordinary(path)),
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Makes a new file, in place of whatever has this name. If that is a link, what
/// it leads to is not touched.
pub fn replace(path: &Path) -> io::Result<File> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    File::create_new(path)
}

/// Reads a whole file, unless it is larger than this many bytes.
pub fn read(file: &mut File, most: u64, path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // The length is not checked first, because it could still be growing.
    file.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        let reason = format!("“{}” is far too big", name(path));
        return Err(io::Error::new(ErrorKind::InvalidData, reason));
    }
    Ok(bytes)
}

fn name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

fn not_ordinary(path: &Path) -> io::Error {
    let reason = format!(
        "“{}” is not an ordinary file, and could lead to something outside the project",
        name(path)
    );
    io::Error::new(ErrorKind::InvalidInput, reason)
}

/// The checks in `open` would hide a wrong number in `FLAGS`.
#[cfg(any(
    target_vendor = "apple",
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
#[test]
fn the_system_refuses_links_itself() {
    let folder = std::env::temp_dir().join(format!("fq-links-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let (file, link) = (folder.join("file"), folder.join("link"));
    fs::write(&file, "text").unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let mut options = OpenOptions::new();
    options.read(true);
    refuse_links(&mut options);
    let results = (options.open(&file).is_ok(), options.open(&link).is_err());
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(results, (true, true));
}
