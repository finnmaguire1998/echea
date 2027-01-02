//! The quiet panel of shortcuts that shows while Command is held.
//!
//! It is drawn over everything and is not a widget, so it takes no clicks and never gets the
//! keyboard. This decides when it shows and draws it. The studio says what it lists.

use std::time::{Duration, Instant};

use fq_gfx::{Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_ui::{
    look::{self, Theme},
    menu,
    tree::{Event, Modifiers, Size},
};
use winit::keyboard::KeyCode;

use crate::shell::{BAR_HEIGHT, MARGIN};

/// How long Command is held alone before the panel shows.
const WAIT: Duration = Duration::from_secs(1);
/// How long it takes to fade in.
pub const FADE: Duration = Duration::from_millis(120);
/// The most it lists.
pub const MOST: usize = 24;

const ROW: f32 = 22.0;
const PADDING: f32 = 12.0;
/// Between the keys and the name.
const NAME_GAP: f32 = 10.0;
const COLUMN_GAP: f32 = 24.0;
/// The status line, which stays in sight below it.
const BELOW: f32 = 36.0;
/// Narrower than this has one column, and narrower than the next has two.
const TWO_COLUMNS: f32 = 760.0;
const THREE_COLUMNS: f32 = 1040.0;

/// Whether this is the key that shortcuts are held with.
pub fn is_command_key(key: KeyCode) -> bool {
    if cfg!(target_os = "macos") {
        matches!(key, KeyCode::SuperLeft | KeyCode::SuperRight)
    } else {
        matches!(key, KeyCode::ControlLeft | KeyCode::ControlRight)
    }
}

/// Whether Command is down and nothing else is.
fn alone(modifiers: Modifiers) -> bool {
    // Elsewhere, Control is all of these.
    let mac = cfg!(target_os = "macos");
    modifiers.command && !modifiers.shift && !(mac && (modifiers.word || modifiers.control))
}

/// One line: the keys, and what they do.
struct Line {
    keys: TextLayout,
    name: TextLayout,
    /// Where they start in the panel.
    at: [f32; 2],
    name_at: f32,
    #[cfg(test)]
    words: (String, String),
}

struct Shown {
    since: Instant,
    /// The keys and names, most useful first.
    entries: Vec<(String, String)>,
    /// The window's size that the lines were placed for.
    window: Option<[f32; 2]>,
    lines: Vec<Line>,
    columns: usize,
    area: Rect,
    opacity: f32,
}

#[derive(Default)]
pub struct ShortcutPanel {
    /// When to show, while Command is held.
    due: Option<Instant>,
    shown: Option<Shown>,
}

impl ShortcutPanel {
    /// Command has just gone down in one of the app's windows.
    pub fn press(&mut self, now: Instant) {
        if self.shown.is_none() {
            self.due = Some(now + WAIT);
        }
    }

    /// Takes it away, and forgets a press. Returns whether it showed.
    pub fn dismiss(&mut self) -> bool {
        self.due = None;
        self.shown.take().is_some()
    }

    /// Goes away on anything but holding Command still. Returns whether it showed.
    pub fn follow(&mut self, event: &Event) -> bool {
        let keeps = match *event {
            Event::ModifiersChanged(modifiers) => alone(modifiers),
            Event::PointerDown { .. }
            | Event::SecondaryDown { .. }
            | Event::Scroll { .. }
            | Event::Zoom { .. }
            | Event::PointerCancel
            | Event::KeyDown { .. }
            | Event::Text(_)
            | Event::ReplaceBefore { .. }
            | Event::Composition { .. } => false,
            _ => true,
        };
        !keeps && self.dismiss()
    }

    /// Whether the time has come. Asks only once.
    pub fn is_due(&mut self, now: Instant) -> bool {
        self.due.take_if(|due| *due <= now).is_some()
    }

    /// Shows these keys and names, most useful first.
    pub fn show(&mut self, entries: Vec<(String, String)>, now: Instant) {
        if !entries.is_empty() {
            self.shown = Some(Shown {
                since: now,
                entries,
                window: None,
                lines: Vec::new(),
                columns: 0,
                area: Rect::new(0.0, 0.0, 0.0, 0.0),
                opacity: 1.0,
            });
        }
    }

    /// How long until there is something to do, before it shows.
    pub fn wake(&self, now: Instant) -> Option<Duration> {
        self.due.map(|due| due.saturating_duration_since(now))
    }

    /// Whether it is still fading in.
    pub fn is_fading(&self, now: Instant) -> bool {
        let shown = self.shown.as_ref();
        shown.is_some_and(|shown| now.saturating_duration_since(shown.since) < FADE)
    }

    /// Places it in the lower part of `window`, which is an area of the tree. With `fades`,
    /// it comes in bit by bit.
    pub fn layout(&mut self, window: Rect, now: Instant, fades: bool, text: &mut TextSystem) {
        let Some(shown) = &mut self.shown else { return };
        let gone = now.saturating_duration_since(shown.since);
        shown.opacity = if fades {
            (gone.as_secs_f32() / FADE.as_secs_f32()).min(1.0)
        } else {
            1.0
        };
        let size = Size::new(window.w, window.h);
        if shown.window != Some([size.w, size.h]) {
            shown.window = Some([size.w, size.h]);
            shown.place(size, text);
        }
        shown.area.x = window.x + ((window.w - shown.area.w) / 2.0).round();
        shown.area.y = window.y + window.h - BELOW - shown.area.h;
    }

    pub fn paint(&self, theme: Theme, scene: &mut Scene) {
        let Some(shown) = &self.shown else { return };
        let area = shown.area;
        if area.w <= 0.0 {
            return;
        }
        scene.push_opacity(shown.opacity);
        menu::raised(scene, theme, area);
        scene.push_clip(area);
        for line in &shown.lines {
            let [x, y] = line.at;
            for (layout, x, color) in [
                (&line.keys, x, theme.faint_text()),
                (&line.name, line.name_at, theme.text()),
            ] {
                scene.push(Primitive::Text {
                    layout: layout.clone(),
                    origin: [area.x + x, area.y + y],
                    color,
                });
            }
        }
        scene.pop_clip();
        scene.pop_opacity();
    }

    /// The keys and names that show.
    #[cfg(test)]
    pub fn rows(&self) -> Vec<(String, String)> {
        let lines = self.shown.iter().flat_map(|shown| &shown.lines);
        lines.map(|line| line.words.clone()).collect()
    }

    #[cfg(test)]
    pub fn area(&self) -> Option<Rect> {
        self.shown.as_ref().map(|shown| shown.area)
    }

    #[cfg(test)]
    pub fn columns(&self) -> usize {
        self.shown.as_ref().map_or(0, |shown| shown.columns)
    }

    #[cfg(test)]
    pub fn opacity(&self) -> f32 {
        self.shown.as_ref().map_or(0.0, |shown| shown.opacity)
    }
}

impl Shown {
    /// Puts as many lines as fit into columns, filling each from the top.
    fn place(&mut self, window: Size, text: &mut TextSystem) {
        let measured: Vec<_> = self
            .entries
            .iter()
            .take(MOST)
            .map(|(keys, name)| {
                let keys = text.layout(keys, look::TEXT, None);
                (keys, text.layout(name, look::TEXT, None))
            })
            .collect();
        let tall = window.h - BAR_HEIGHT - BELOW - 2.0 * PADDING;
        let most_rows = ((tall / ROW).floor() as usize).max(1);
        let mut columns = match window.w {
            w if w < TWO_COLUMNS => 1,
            w if w < THREE_COLUMNS => 2,
            _ => 3,
        };
        // Fewer columns, if these would be too wide.
        let (rows, widths) = loop {
            let rows = measured.len().div_ceil(columns).min(most_rows);
            let widths: Vec<[f32; 2]> = measured
                .chunks(rows)
                .take(columns)
                .map(|column| {
                    column.iter().fold([0.0, 0.0], |[k, n], (keys, name)| {
                        [keys.width().max(k), name.width().max(n)]
                    })
                })
                .collect();
            if columns == 1 || width_of(&widths) <= window.w - 2.0 * MARGIN {
                break (rows, widths);
            }
            columns -= 1;
        };
        self.columns = widths.len();
        self.lines.clear();
        let mut x = PADDING;
        let mut measured = measured.into_iter();
        #[cfg(test)]
        let mut words = self.entries.iter().cloned();
        for [keys_width, name_width] in &widths {
            let name_at = x + keys_width + NAME_GAP;
            for (row, (keys, name)) in measured.by_ref().take(rows).enumerate() {
                let y = PADDING + row as f32 * ROW + ((ROW - name.height()) / 2.0).round();
                self.lines.push(Line {
                    keys,
                    name,
                    at: [x, y],
                    name_at,
                    #[cfg(test)]
                    words: words.next().unwrap_or_default(),
                });
            }
            x = name_at + name_width + COLUMN_GAP;
        }
        self.area.w = width_of(&widths).ceil();
        self.area.h = 2.0 * PADDING + rows as f32 * ROW;
    }
}

/// How wide a panel with columns of these widths of keys and names is.
fn width_of(columns: &[[f32; 2]]) -> f32 {
    let columns_wide: f32 = columns
        .iter()
        .map(|[keys, name]| keys + NAME_GAP + name)
        .sum();
    let gaps = columns.len().saturating_sub(1) as f32 * COLUMN_GAP;
    columns_wide + gaps + 2.0 * PADDING
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_command_key_counts_as_one() {
        let (command, other) = if cfg!(target_os = "macos") {
            (KeyCode::SuperLeft, KeyCode::ControlLeft)
        } else {
            (KeyCode::ControlRight, KeyCode::SuperLeft)
        };
        assert!(is_command_key(command));
        for key in [other, KeyCode::ShiftLeft, KeyCode::AltLeft, KeyCode::KeyD] {
            assert!(!is_command_key(key), "{key:?}");
        }
    }
}
