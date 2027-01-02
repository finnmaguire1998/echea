//! What the app was asked to do when it was started.

use std::{ffi::OsString, path::PathBuf};

use fq_shell::options;

/// Reports how punctual the sound was when the app closes.
const SOUND_STATS: &str = "--sound-stats";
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
        let own: &[_] = if cfg!(debug_assertions) {
            &[SOUND_STATS, LOSE_GRAPHICS]
        } else {
            &[SOUND_STATS]
        };
        let read = options::Options::read(args, own, real)?;
        Ok(Self {
            smoke_test: read.smoke_test,
            sound_stats: read.flags.contains(&SOUND_STATS),
            lose_graphics: read.flags.contains(&LOSE_GRAPHICS),
            folder: read.folder,
        })
    }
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
