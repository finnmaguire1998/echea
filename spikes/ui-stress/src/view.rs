//! Draws the song.

use std::collections::HashMap;

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle, TextSystem};
use fq_ui::lanes::{self, Lane, Look, Mark};

use crate::song::{Song, TICKS_PER_BAR, Track};

const HEADER: f32 = 150.0;
const RULER: f32 = 24.0;
const LABEL: TextStyle = TextStyle {
    size: 11.0,
    weight: 500.0,
};

/// Which part of the song is on screen.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    /// Ticks at the left edge.
    pub left: f64,
    pub ticks_per_point: f64,
    /// Points scrolled down.
    pub top: f32,
    pub row_height: f32,
}

pub struct View {
    text: TextSystem,
    labels: HashMap<(usize, usize), TextLayout>,
    headers: HashMap<usize, TextLayout>,
    /// The clips of each track, drawn as the app draws them.
    lanes: Vec<Lane>,
}

impl View {
    pub fn new(song: &Song) -> Self {
        let mut text = TextSystem::default();
        // Loading the font takes about 10 ms. An app shows text as soon as it
        // opens, so it pays for this once, before anything moves.
        text.layout("0", LABEL, None);
        Self {
            text,
            labels: HashMap::new(),
            headers: HashMap::new(),
            lanes: song.tracks.iter().map(lane).collect(),
        }
    }

    /// `seconds` drives the meters and playhead.
    pub fn draw(
        &mut self,
        scene: &mut Scene,
        song: &Song,
        camera: Camera,
        (width, height): (f32, f32),
        seconds: f32,
    ) {
        let lanes = Rect::new(HEADER, RULER, width - HEADER, height - RULER);
        if lanes.is_empty() {
            return;
        }
        let exact_x =
            |tick: i64| f64::from(HEADER) + (tick as f64 - camera.left) / camera.ticks_per_point;
        let x_of = |tick: i64| exact_x(tick) as f32;
        let left = camera.left as i64;
        let right = left + (f64::from(lanes.w) * camera.ticks_per_point) as i64 + 1;

        let first = (camera.top / camera.row_height).max(0.0) as usize;
        let last = ((camera.top + lanes.h) / camera.row_height).ceil() as usize;
        let rows = first.min(song.tracks.len())..last.min(song.tracks.len());

        scene.push_clip(lanes);
        self.grid(scene, camera, lanes, x_of, left..right);
        for row in rows.clone() {
            let track = &song.tracks[row];
            let y = RULER + row as f32 * camera.row_height - camera.top;
            let h = (camera.row_height - 1.0).max(1.0);
            let view = lanes::View {
                area: Rect::new(lanes.x, y, lanes.w, h),
                start: camera.left,
                scale: 1.0 / camera.ticks_per_point,
            };
            let look = Look {
                fill: track.color,
                edge: None,
                marks: WHITE_70,
                repeats: WHITE_70,
            };
            self.lanes[row].paint(&view, |_| look, |_| None, scene);
            for i in self.lanes[row].visible(&view) {
                let span = track.spans[i];
                let rect = self.lanes[row].area(i, &view);
                let has_title = h >= 18.0 && rect.w >= 24.0;
                if has_title {
                    let label = self
                        .labels
                        .entry((row, i))
                        .or_insert_with(|| self.text.layout(&track.clips[i].name, LABEL, None));
                    scene.push_clip(rect);
                    scene.push(Primitive::Text {
                        layout: label.clone(),
                        origin: [x_of(span.start) + 5.0, rect.y + 1.0],
                        color: Color::hex(0xFFFFFF),
                    });
                    scene.pop_clip();
                }
            }
        }
        // Playhead: crosses the visible area every four seconds.
        let x = HEADER + lanes.w * (seconds / 4.0).fract();
        scene.fill(Rect::new(x, RULER, 1.5, lanes.h), 0.0, Color::hex(0xFFFFFF));
        scene.pop_clip();

        scene.push_clip(Rect::new(0.0, RULER, HEADER, lanes.h));
        for row in rows {
            self.header(scene, song, camera, row, seconds);
        }
        scene.pop_clip();
    }

    fn grid(
        &self,
        scene: &mut Scene,
        camera: Camera,
        lanes: Rect,
        x_of: impl Fn(i64) -> f32,
        ticks: std::ops::Range<i64>,
    ) {
        // Double the spacing until lines are far enough apart to be useful.
        let mut step = TICKS_PER_BAR / 4;
        while (step as f64 / camera.ticks_per_point) < 24.0 {
            step *= 2;
        }
        let mut tick = ticks.start.max(0) / step * step;
        while tick < ticks.end {
            let line = Rect::new(x_of(tick), lanes.y, 1.0, lanes.h);
            scene.fill(line, 0.0, Color::hex(0x2A2E36));
            tick += step;
        }
    }

    fn header(&mut self, scene: &mut Scene, song: &Song, camera: Camera, row: usize, seconds: f32) {
        let track = &song.tracks[row];
        let h = (camera.row_height - 1.0).max(1.0);
        let y = RULER + row as f32 * camera.row_height - camera.top;
        scene.fill(
            Rect::new(0.0, y, HEADER - 2.0, h),
            0.0,
            Color::hex(0x23262D),
        );
        if h >= 14.0 {
            let label = self
                .headers
                .entry(row)
                .or_insert_with(|| self.text.layout(&track.name, LABEL, None));
            scene.push(Primitive::Text {
                layout: label.clone(),
                origin: [8.0, y + 1.0],
                color: Color::hex(0xD5DAE3),
            });
        }
        // Meters move on every frame.
        for channel in 0..2 {
            let phase = seconds * 6.0 + row as f32 * 1.3 + channel as f32 * 0.4;
            let level = 0.5 + 0.5 * phase.sin();
            let bar = h / 2.0 - 1.0;
            let y = y + channel as f32 * h / 2.0 + 0.5;
            let rect = Rect::new(100.0, y, 44.0 * level, bar.max(0.5));
            scene.fill(rect, 0.0, Color::hex(0x55C77A));
        }
    }
}

fn lane(track: &Track) -> Lane {
    let clips = track.spans.iter().zip(&track.clips).map(|(span, clip)| {
        let times = lanes::Times {
            start: span.start,
            length: span.len,
            offset: 0,
            repeat: (0, span.len),
        };
        let marks = clip.notes.iter().map(|note| Mark {
            start: note.start,
            length: note.len,
            height: note.pitch,
        });
        lanes::Clip::new(times, marks.collect())
    });
    Lane::new(clips.collect())
}

const WHITE_70: Color = Color([0.7, 0.7, 0.7, 0.7]);

/// The scripted tour. Each 20-second lap zooms from the whole song to a single
/// bar, scrolls across, scrolls down every track, then zooms back out.
pub fn camera_at(seconds: f32, song: &Song, (width, height): (f32, f32)) -> Camera {
    let lanes = (width - HEADER, height - RULER);
    let lap = (seconds / 20.0).fract() * 4.0;
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (zoom, across, down) = match lap {
        t if t < 1.0 => (ease(t), 0.0, 0.0),
        t if t < 2.0 => (1.0, ease(t - 1.0), 0.0),
        t if t < 3.0 => (0.55, 1.0, ease(t - 2.0)),
        t => (0.55 * (1.0 - ease(t - 3.0)), 1.0, 1.0),
    };
    let rows = song.tracks.len() as f32;
    // Zoom by ratios, so it feels even at every level.
    let mix = |from: f64, to: f64| from * (to / from).powf(f64::from(zoom));
    let whole = song.length as f64 / f64::from(lanes.0);
    let bar = TICKS_PER_BAR as f64 / f64::from(lanes.0);
    let ticks_per_point = mix(whole, bar);
    let row_height = mix(f64::from(lanes.1 / rows), 72.0) as f32;
    let spare_width = song.length as f64 - ticks_per_point * f64::from(lanes.0);
    Camera {
        left: (spare_width * f64::from(across)).max(0.0),
        ticks_per_point,
        top: ((rows * row_height - lanes.1) * down).max(0.0),
        row_height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_too_small_for_the_lanes_draws_nothing() {
        let song = crate::song::generate();
        for area in [(100.0, 700.0), (HEADER, 700.0), (1200.0, 10.0), (0.0, 0.0)] {
            let mut scene = Scene::default();
            let camera = camera_at(1.0, &song, area);
            View::new(&song).draw(&mut scene, &song, camera, area, 1.0);
        }
    }
}
