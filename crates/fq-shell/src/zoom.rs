//! How large everything in the window is, remembered in a small file of its own.

use std::{fs, path::Path};

use fq_ui::tree::Size;

/// Holds the chosen size, as a percentage.
const FILE: &str = "zoom.txt";

/// The sizes that can be chosen, where 1.0 is the screen's own.
const STEPS: [f32; 8] = [0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

/// The chosen size, and the window that it has to fit.
pub struct Zoom {
    chosen: f32,
    /// The largest size that leaves the window room for the smallest layout.
    most: f32,
    /// The app's smallest layout, which is also its smallest window.
    smallest: (f32, f32),
}

impl Zoom {
    /// The screen's own size if there is no file, or if it cannot be read or understood.
    pub fn load(folder: Option<&Path>, smallest: (f32, f32)) -> Self {
        let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
        let percent = text.and_then(|text| text.trim().parse::<u32>().ok());
        let chosen = STEPS
            .into_iter()
            .find(|step| Some(percent_of(*step)) == percent);
        Self {
            chosen: chosen.unwrap_or(1.0),
            most: STEPS[STEPS.len() - 1],
            smallest,
        }
    }

    /// If this fails, the size still changes, but is not remembered.
    pub fn save(&self, folder: Option<&Path>) {
        let Some(folder) = folder else { return };
        let file = folder.join(FILE);
        // A crash leaves the old size or the new one, and never half of one.
        let new = file.with_extension("txt.new");
        let _ = fs::create_dir_all(folder)
            .and_then(|()| fs::write(&new, percent_of(self.chosen).to_string()))
            .and_then(|()| fs::rename(&new, &file));
    }

    /// The size to draw at in a window of this many of the system's points. A choice that
    /// does not fit is kept for when the window is bigger.
    pub fn fit(&mut self, window: Size) -> f32 {
        let (width, height) = self.smallest;
        // A window below the smallest is shown as it always was.
        self.most = (window.w / width).min(window.h / height).max(1.0);
        self.now()
    }

    /// The same for another window, whose smallest layout is this. It has its own largest
    /// size, which changes nothing about the main one.
    pub fn fit_another(&self, window: Size, smallest: (f32, f32)) -> f32 {
        let most = (window.w / smallest.0).min(window.h / smallest.1);
        self.chosen.min(most.max(1.0))
    }

    /// The size to draw at.
    pub fn now(&self) -> f32 {
        self.chosen.min(self.most)
    }

    /// The step above what shows, if the window has room for anything bigger.
    fn above(&self) -> Option<f32> {
        let now = self.now();
        let bigger = STEPS.into_iter().find(|step| *step > now);
        bigger.filter(|_| now < self.most)
    }

    /// The step below what shows.
    fn below(&self) -> Option<f32> {
        let now = self.now();
        STEPS.into_iter().rev().find(|step| *step < now)
    }

    /// One step bigger. Returns whether anything changed.
    pub fn closer(&mut self) -> bool {
        let step = self.above();
        self.choose(step)
    }

    /// One step smaller. Returns whether anything changed.
    pub fn further(&mut self) -> bool {
        let step = self.below();
        self.choose(step)
    }

    /// Back to the screen's own size. Returns whether anything changed.
    pub fn reset(&mut self) -> bool {
        let step = (!self.is_usual()).then_some(1.0);
        self.choose(step)
    }

    fn choose(&mut self, step: Option<f32>) -> bool {
        self.chosen = step.unwrap_or(self.chosen);
        step.is_some()
    }

    /// Whether [`closer`](Self::closer) would change anything.
    pub fn can_go_closer(&self) -> bool {
        self.above().is_some()
    }

    pub fn can_go_further(&self) -> bool {
        self.below().is_some()
    }

    pub fn is_usual(&self) -> bool {
        self.chosen == 1.0
    }

    /// Why it cannot go closer.
    pub fn why_not_closer(&self) -> &'static str {
        if self.now() < STEPS[STEPS.len() - 1] {
            "Make the window bigger to zoom in further."
        } else {
            "This is as far in as it goes."
        }
    }
}

// The system counts in its own points, the screen in pixels, and the studio in points that
// grow with the zoom. These are the only ways between them.

/// The pixels in one of the studio's points, for drawing and for the pointer alike.
pub fn scale(screen: f64, zoom: f32) -> f64 {
    screen * f64::from(zoom)
}

/// A place or size in the system's points, as the studio's.
pub fn to_studio(system: [f32; 2], zoom: f32) -> [f32; 2] {
    system.map(|side| side / zoom)
}

/// A length in the studio's points, as the system's.
pub fn to_system(studio: f32, zoom: f32) -> f32 {
    studio * zoom
}

fn percent_of(step: f32) -> u32 {
    (step * 100.0).round() as u32
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::Instant};

    use fq_ui::tree::Event;
    use fq_window::Input;
    use winit::{
        dpi::PhysicalPosition,
        event::{DeviceId, WindowEvent},
    };

    use super::*;

    /// Echea's smallest window.
    const SMALLEST: (f32, f32) = (640.0, 420.0);

    fn load(folder: Option<&Path>) -> Zoom {
        Zoom::load(folder, SMALLEST)
    }

    const LARGE: Size = Size {
        w: 1600.0,
        h: 1000.0,
    };

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-zoom-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn at_every_step_a_click_lands_on_what_is_under_the_pointer() {
        for screen in [1.0, 2.0] {
            for zoom in STEPS {
                let pixel = PhysicalPosition::new(300.0, 210.0);
                let moved = WindowEvent::CursorMoved {
                    device_id: DeviceId::dummy(),
                    position: pixel,
                };
                let mut input = Input::default();
                let events = input.translate(&moved, scale(screen, zoom), Instant::now());
                let [Event::PointerMove { point }] = events[..] else {
                    panic!("{events:?}");
                };
                // What is drawn there is under the pointer.
                let drawn = point.map(|side| f64::from(side) * scale(screen, zoom));
                assert!((drawn[0] - pixel.x).abs() < 0.001, "{zoom} {drawn:?}");
                assert!((drawn[1] - pixel.y).abs() < 0.001, "{zoom} {drawn:?}");
                // Dropped files are asked for in the system's points, and agree.
                let system = [(pixel.x / screen) as f32, (pixel.y / screen) as f32];
                let dropped = to_studio(system, zoom);
                assert!((dropped[0] - point[0]).abs() < 0.001, "{zoom}");
                assert!((dropped[1] - point[1]).abs() < 0.001, "{zoom}");
                assert!((to_system(dropped[0], zoom) - system[0]).abs() < 0.001);
            }
        }
    }

    /// Zooms in until it stops, and returns every size on the way.
    fn climb(zoom: &mut Zoom, window: Size) -> Vec<f32> {
        let mut sizes = vec![zoom.fit(window)];
        while zoom.closer() {
            sizes.push(zoom.now());
            assert!(sizes.len() < 20, "{sizes:?}");
        }
        sizes
    }

    #[test]
    fn it_steps_up_and_down_between_its_ends() {
        let mut zoom = load(None);
        assert_eq!(climb(&mut zoom, LARGE), [1.0, 1.1, 1.25, 1.5, 1.75, 2.0]);
        assert!(!zoom.can_go_closer());
        let mut sizes = Vec::new();
        while zoom.further() {
            sizes.push(zoom.now());
        }
        assert_eq!(sizes, [1.75, 1.5, 1.25, 1.1, 1.0, 0.9, 0.75]);
        assert!(!zoom.can_go_further() && !zoom.is_usual());
        assert!(zoom.reset());
        assert!(zoom.is_usual() && !zoom.reset());
        assert_eq!(zoom.now(), 1.0);
    }

    #[test]
    fn the_smallest_layout_always_fits() {
        let (w, h) = SMALLEST;
        for width in (0..60).map(|step| w + 40.0 * step as f32) {
            for height in [h, 600.0, 800.0, 1200.0] {
                let mut zoom = load(None);
                for size in climb(&mut zoom, Size::new(width, height)) {
                    assert!(width / size >= w - 0.5, "{width} at {size}");
                    assert!(height / size >= h - 0.5, "{height} at {size}");
                }
            }
        }
        // 800 points of height hold the smallest layout 1.9 times over.
        let mut zoom = load(None);
        let sizes = climb(&mut zoom, Size::new(1280.0, 800.0));
        assert!((sizes[sizes.len() - 1] - 1.904).abs() < 0.001, "{sizes:?}");
    }

    #[test]
    fn a_small_window_shows_less_and_keeps_the_choice() {
        let mut zoom = load(None);
        climb(&mut zoom, LARGE);
        let small = Size::new(SMALLEST.0, SMALLEST.1);
        assert_eq!(zoom.fit(small), 1.0);
        assert!(!zoom.can_go_closer() && !zoom.closer());
        assert_eq!(zoom.fit(LARGE), 2.0);
        // Stepping down starts from what shows.
        zoom.fit(small);
        assert!(zoom.further());
        assert_eq!(zoom.fit(LARGE), 0.9);
        // A window below the smallest, as tiling can make one, changes nothing.
        let mut usual = load(None);
        assert_eq!(usual.fit(Size::new(500.0, 400.0)), 1.0);
    }

    #[test]
    fn the_choice_comes_back() {
        let folder = folder("saved");
        let mut zoom = load(Some(&folder));
        zoom.fit(LARGE);
        for _ in 0..2 {
            zoom.closer();
        }
        zoom.save(Some(&folder));
        assert_eq!(load(Some(&folder)).fit(LARGE), 1.25);
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        for bytes in [&b""[..], b"\xFF\xFE", b"big", b"1000", b"-75", b"NaN"] {
            fs::write(folder.join(FILE), bytes).unwrap();
            assert_eq!(load(Some(&folder)).fit(LARGE), 1.0, "{bytes:?}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn each_app_has_its_own_smallest_layout() {
        let mut zoom = Zoom::load(None, (900.0, 620.0));
        let sizes = climb(&mut zoom, Size::new(900.0, 620.0));
        assert_eq!(sizes, [1.0]);
        // 1.5 times the smallest layout.
        assert_eq!(
            climb(&mut zoom, Size::new(1350.0, 930.0)).last(),
            Some(&1.5)
        );
    }
}
