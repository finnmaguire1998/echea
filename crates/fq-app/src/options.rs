//! What the app was asked to do when it was started.

use std::{
    ffi::{OsStr, OsString},
    path::PathBuf,
};

/// Closes the app after the first frame, so scripts can check that it starts.
const SMOKE_TEST: &str = "--smoke-test";
/// Reports how punctual the sound was when the app closes.
const SOUND_STATS: &str = "--sound-stats";
/// Keeps the app's own files in the folder that follows, so that trying the app
/// never touches the user's songs.
const DATA_FOLDER: &str = "--data-folder";
/// Loses the graphics device every few seconds, to try recovering from it by hand.
/// Only debug builds have it.
const LOSE_GRAPHICS: &str = "--lose-graphics";

/// How the app was started.
#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    /// Closes the app after the first frame.
    pub smoke_test: bool,
    /// Reports how punctual the sound was when the app closes.
    pub sound_stats: bool,
    /// Loses the graphics device every few seconds.
    pub lose_graphics: bool,
    /// Where the app keeps its own files, if it may.
    pub folder: Option<PathBuf>,
}

impl Options {
    /// `args` leaves out the program's own name. `real` finds the user's folder, and
    /// is called only if nothing else decides.
    pub fn read(
        args: impl IntoIterator<Item = OsString>,
        real: impl FnOnce() -> Option<PathBuf>,
    ) -> Result<Self, String> {
        let (mut smoke_test, mut sound_stats, mut trial) = (false, false, None);
        let mut lose_graphics = false;
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == SMOKE_TEST {
                smoke_test = true;
            } else if arg == SOUND_STATS {
                sound_stats = true;
            } else if cfg!(debug_assertions) && arg == LOSE_GRAPHICS {
                lose_graphics = true;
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
            sound_stats,
            lose_graphics,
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
        Options::read(args.iter().map(OsString::from), real)
    }

    #[test]
    fn a_trial_run_never_looks_for_the_real_folder() {
        assert_eq!(read(&["--smoke-test"]).unwrap().folder, None);
        for args in [
            &["--data-folder", "Trial"][..],
            &["--smoke-test", "--data-folder", "Trial"],
            &["--data-folder", "Trial", "--smoke-test"],
        ] {
            assert_eq!(read(args).unwrap().folder, Some("Trial".into()));
        }
        for wrong in [
            &["--data-folder"][..],
            &["--data-folder", ""],
            &["--data-folder", "--smoke-test"],
            &["--data-foler", "Trial"],
            &["--data-folder=Trial"],
        ] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn otherwise_the_app_uses_the_real_folder() {
        // macOS adds arguments of its own, such as the second.
        for args in [&[][..], &["-psn_0_1234"], &["--sound-stats"]] {
            let args = args.iter().map(OsString::from);
            let options = Options::read(args, || Some("Real".into())).unwrap();
            assert_eq!(options.folder, Some("Real".into()));
            assert!(!options.smoke_test);
        }
    }

    #[test]
    fn flags_are_found_in_any_order() {
        let options = read(&["--sound-stats", "--smoke-test"]).unwrap();
        assert!(options.smoke_test && options.sound_stats);
        assert!(!read(&["--smoke-test"]).unwrap().sound_stats);
    }

    #[test]
    fn only_debug_builds_can_lose_the_graphics() {
        let args = ["--smoke-test", "--lose-graphics"];
        let lose_graphics = read(&args).map(|options| options.lose_graphics);
        assert_eq!(lose_graphics.ok(), cfg!(debug_assertions).then_some(true));
        assert!(!read(&["--smoke-test"]).unwrap().lose_graphics);
    }
}
