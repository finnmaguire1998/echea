//! Files that are dragged onto a window.

use std::path::PathBuf;

/// Gathers the files that were dropped together. The window hears of each by itself.
#[derive(Default)]
pub struct Drops {
    paths: Vec<PathBuf>,
    /// Where they were dropped, if the system says.
    at: Option<[f32; 2]>,
}

impl Drops {
    /// Adds a dropped file. `at` says where the pointer is, and is only asked for the first.
    pub fn add(&mut self, path: PathBuf, at: impl FnOnce() -> Option<[f32; 2]>) {
        if self.paths.is_empty() {
            self.at = at();
        }
        self.paths.push(path);
    }

    /// The files dropped since the last call, and where. `None` if there are none.
    pub fn take(&mut self) -> Option<(Vec<PathBuf>, Option<[f32; 2]>)> {
        (!self.paths.is_empty()).then(|| (std::mem::take(&mut self.paths), self.at.take()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_dropped_together_come_out_once_with_the_first_place() {
        let mut drops = Drops::default();
        assert_eq!(drops.take(), None);
        drops.add("a.wav".into(), || Some([1.0, 2.0]));
        drops.add("b.wav".into(), || panic!("only the first file is placed"));
        let paths = vec![PathBuf::from("a.wav"), PathBuf::from("b.wav")];
        assert_eq!(drops.take(), Some((paths, Some([1.0, 2.0]))));
        assert_eq!(drops.take(), None);
        drops.add("c.wav".into(), || None);
        assert_eq!(drops.take(), Some((vec!["c.wav".into()], None)));
    }
}
