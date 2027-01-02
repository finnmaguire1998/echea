//! Remembers where the windows were, and which sections had their own, in a small file of its
//! own. This is kept for each Mac, and never in a song.

use std::{fs, path::Path};

use crate::windows::Place;

/// One line for each window that has been somewhere: its name, its left, top, width and
/// height, and "open" if the section had the window when the app closed.
const FILE: &str = "windows.txt";
const OPEN: &str = "open";
const NAMES: [(&str, Place); 4] = [
    ("main", Place::Main),
    ("notes", Place::Notes),
    ("sound", Place::Sound),
    ("mixer", Place::Mixer),
];
/// How high a window's title bar is, and how much of it must be on a screen, so that it can
/// be moved back.
const TITLE_BAR: f64 = 28.0;
const ENOUGH: f64 = 80.0;

/// A window's or a screen's place, in the system's points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// What is remembered.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Saved {
    /// In the order of [`Place`].
    spots: [Option<Spot>; 4],
    open: [bool; 4],
}

impl Saved {
    /// Where the window was last, if it has been anywhere.
    pub fn spot(&self, place: Place) -> Option<Spot> {
        self.spots[place as usize]
    }

    pub fn set_spot(&mut self, place: Place, spot: Spot) {
        self.spots[place as usize] = Some(spot);
    }

    /// Whether the section had a window of its own.
    pub fn is_open(&self, place: Place) -> bool {
        self.open[place as usize]
    }

    pub fn set_open(&mut self, place: Place, open: bool) {
        self.open[place as usize] = open;
    }
}

/// Nothing if there is no file, or if it cannot be read. A line that cannot be understood is
/// left out.
pub fn load(folder: Option<&Path>) -> Saved {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    let mut saved = Saved::default();
    for line in text.iter().flat_map(|text| text.lines()) {
        if let Some((place, spot, open)) = parse(line) {
            saved.set_spot(place, spot);
            saved.set_open(place, open && place != Place::Main);
        }
    }
    saved
}

fn parse(line: &str) -> Option<(Place, Spot, bool)> {
    let mut words = line.split_whitespace();
    let name = words.next()?;
    let (_, place) = NAMES.into_iter().find(|(known, _)| *known == name)?;
    let mut number = || {
        let number = words.next()?.parse::<f64>().ok()?;
        // Far more than any screens there are, and small enough to add up.
        (number.abs() <= 1e6).then_some(number)
    };
    let [x, y, w, h] = [number()?, number()?, number()?, number()?];
    let spot = Spot { x, y, w, h };
    let open = match words.next() {
        None => false,
        Some(OPEN) => true,
        Some(_) => return None,
    };
    (w >= 1.0 && h >= 1.0 && words.next().is_none()).then_some((place, spot, open))
}

/// If this fails, the windows are where they are, but that is not remembered.
pub fn save(folder: Option<&Path>, saved: &Saved) {
    let Some(folder) = folder else { return };
    let mut text = String::new();
    for (name, place) in NAMES {
        if let Some(Spot { x, y, w, h }) = saved.spot(place) {
            let open = if saved.is_open(place) { " open" } else { "" };
            text.push_str(&format!("{name} {x} {y} {w} {h}{open}\n"));
        }
    }
    let file = folder.join(FILE);
    // A crash leaves the old places or the new ones, and never half of them.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, &file));
}

/// Where to open a window that was last at `was`: there again, if enough of its title bar is
/// on a screen to move it by, and otherwise all of it on `fallback`. Either way it is no larger
/// than the screen that it opens on.
pub fn choose(was: Spot, screens: &[Spot], fallback: Spot) -> Spot {
    let holds_bar = |screen: &Spot| {
        let across = (was.x + was.w).min(screen.x + screen.w) - was.x.max(screen.x);
        let down = was.y >= screen.y && was.y + TITLE_BAR <= screen.y + screen.h;
        down && across >= ENOUGH.min(was.w)
    };
    let found = screens.iter().find(|screen| holds_bar(screen));
    let screen = found.unwrap_or(&fallback);
    let (w, h) = (was.w.min(screen.w), was.h.min(screen.h));
    let (x, y) = match found {
        Some(_) => (was.x, was.y),
        None => (
            was.x.min(screen.x + screen.w - w).max(screen.x),
            was.y.min(screen.y + screen.h - h).max(screen.y),
        ),
    };
    Spot { x, y, w, h }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A new folder that does not exist yet.
    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-windows-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    const fn spot(x: f64, y: f64, w: f64, h: f64) -> Spot {
        Spot { x, y, w, h }
    }

    #[test]
    fn windows_come_back_as_they_were_left() {
        let folder = folder("saved");
        assert_eq!(load(Some(&folder)), Saved::default());
        let mut saved = Saved::default();
        saved.set_spot(Place::Main, spot(-1440.5, 25.0, 1280.0, 800.0));
        saved.set_spot(Place::Mixer, spot(40.0, 60.0, 820.0, 360.0));
        saved.set_open(Place::Mixer, true);
        saved.set_spot(Place::Notes, spot(1.0, 2.0, 616.0, 328.0));
        save(Some(&folder), &saved);
        assert_eq!(load(Some(&folder)), saved);
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        save(None, &saved);
        assert_eq!(load(None), Saved::default());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn damaged_lines_are_left_out() {
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        for bytes in [
            &b""[..],
            b"\xFF\xFE",
            b"main 1 2 3",
            b"main 1 2 3 4 shut",
            b"main 1 2 3 4 open open",
            b"main 1 2 0 4",
            b"main NaN 2 3 4",
            b"main 1e300 2 3 4",
            b"tuner 1 2 3 4",
        ] {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)), Saved::default(), "{bytes:?}");
        }
        fs::write(folder.join(FILE), "nonsense\nsound 1 2 3 4 open\n").unwrap();
        let saved = load(Some(&folder));
        assert_eq!(saved.spot(Place::Sound), Some(spot(1.0, 2.0, 3.0, 4.0)));
        assert!(saved.is_open(Place::Sound));
        // The main window is always there.
        fs::write(folder.join(FILE), "main 1 2 3 4 open\n").unwrap();
        assert!(!load(Some(&folder)).is_open(Place::Main));
        fs::remove_dir_all(&folder).unwrap();
    }

    const LAPTOP: Spot = spot(0.0, 0.0, 1440.0, 900.0);
    const BESIDE: Spot = spot(1440.0, -200.0, 2560.0, 1440.0);

    #[test]
    fn a_window_opens_where_it_was_while_its_title_bar_is_on_a_screen() {
        let choose = |was| choose(was, &[LAPTOP, BESIDE], LAPTOP);
        for was in [
            spot(100.0, 50.0, 820.0, 360.0),
            spot(1500.0, -150.0, 820.0, 360.0),
            // Mostly off the side, with enough left to hold.
            spot(-700.0, 50.0, 820.0, 360.0),
            // Across both.
            spot(1200.0, 50.0, 820.0, 360.0),
            // Its bottom is off, which does no harm.
            spot(100.0, 800.0, 820.0, 360.0),
        ] {
            assert_eq!(choose(was), was);
        }
    }

    #[test]
    fn without_its_screen_it_opens_on_the_main_windows_one() {
        let choose = |was| choose(was, &[LAPTOP], LAPTOP);
        // Its screen has gone.
        assert_eq!(
            choose(spot(1500.0, -150.0, 820.0, 360.0)),
            spot(620.0, 0.0, 820.0, 360.0)
        );
        // Too large for the screen that is left.
        assert_eq!(
            choose(spot(1500.0, 40.0, 2000.0, 1200.0)),
            spot(0.0, 0.0, 1440.0, 900.0)
        );
        // The title bar is above the screen, or hardly on it.
        assert_eq!(choose(spot(50.0, -10.0, 820.0, 360.0)).y, 0.0);
        assert_eq!(choose(spot(-790.0, 50.0, 820.0, 360.0)).x, 0.0);
    }

    #[test]
    fn a_smaller_screen_makes_it_smaller() {
        let small = spot(0.0, 0.0, 1024.0, 640.0);
        assert_eq!(
            choose(spot(0.0, 25.0, 1280.0, 800.0), &[small], small),
            spot(0.0, 25.0, 1024.0, 640.0)
        );
    }
}
