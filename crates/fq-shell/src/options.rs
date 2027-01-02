//! What an app was asked to do when it was started.

use std::{
    ffi::{OsStr, OsString},
    path::PathBuf,
};

/// Closes the app after the first frame, so scripts can check that it starts.
const SMOKE_TEST: &str = "--smoke-test";
/// Keeps the app's own files in the folder that follows, so that trying the app
/// never touches the user's work.
const DATA_FOLDER: &str = "--data-folder";

/// The choices that every app has, and which of its own were given.
#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    /// Closes the app after the first frame.
    pub smoke_test: bool,
    /// The flags of the app's own that were given.
    pub flags: Vec<&'static str>,
    /// Where the app keeps its own files, if it may.
    pub folder: Option<PathBuf>,
}

impl Options {
    /// `args` leaves out the program's own name, and `own` are the app's own flags. `real`
    /// finds the user's folder, and is called only if nothing else decides.
    pub fn read(
        args: impl IntoIterator<Item = OsString>,
        own: &[&'static str],
        real: impl FnOnce() -> Option<PathBuf>,
    ) -> Result<Self, String> {
        let (mut smoke_test, mut flags, mut trial) = (false, Vec::new(), None);
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == SMOKE_TEST {
                smoke_test = true;
            } else if let Some(flag) = own.iter().find(|flag| arg == **flag) {
                flags.push(*flag);
            } else if arg == DATA_FOLDER {
                let path = args
                    .next()
                    .filter(|path| !path.is_empty() && !is_flag(path));
                let path = path.ok_or(format!("{DATA_FOLDER} needs a folder after it"))?;
                trial = Some(PathBuf::from(path));
            } else if is_flag(&arg) {
                // A spelling mistake must not end in the user's own folder.
                return Err(format!("there is no option {}", arg.display()));
            }
            // macOS adds others of its own, such as `-psn_0_1234`.
        }
        let folder = match trial {
            None if smoke_test => None,
            None => real(),
            trial => trial,
        };
        Ok(Self {
            smoke_test,
            flags,
            folder,
        })
    }
}

fn is_flag(arg: &OsStr) -> bool {
    arg.as_encoded_bytes().starts_with(b"--")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Result<Options, String> {
        let real = || panic!("this must not look for the real folder");
        Options::read(args.iter().map(OsString::from), &["--mine"], real)
    }

    #[test]
    fn a_trial_run_keeps_to_its_own_folder_and_flags() {
        assert_eq!(read(&["--smoke-test"]).unwrap().folder, None);
        let options = read(&["--mine", "--data-folder", "Trial"]).unwrap();
        assert_eq!(options.flags, ["--mine"]);
        assert_eq!(options.folder, Some("Trial".into()));
        assert!(!options.smoke_test);
        for wrong in [&["--data-folder"][..], &["--theirs"]] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }
}
