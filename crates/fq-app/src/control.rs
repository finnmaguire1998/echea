//! The dials and lists of a device, made from its own description.

use std::borrow::Cow;

use fq_devices::crush::FULL_HERTZ;
use fq_engine::device::{Curve, ParameterDescriptor, ParameterKind};
use fq_model::{Command, ControlId, DeviceId, Sound};
use fq_ui::{
    dial::{Dial, DialRange},
    look,
    menu::{MenuButton, MenuItem},
    slider::Slider,
    tree::{Action, LayoutCtx, Size, Tree, WidgetId},
};

use crate::{label::Label, piano_roll, usual_names::also_called};

/// Between lines of controls.
pub const ROW_GAP: f32 = 8.0;
/// Between controls in a block.
pub const CONTROL_GAP: f32 = 8.0;
/// A block's name, and the space below it.
pub const HEADING: f32 = 19.0;
/// The height of every detailed control, with its name.
pub const CELL: f32 = 84.0;
/// The height of a main dial, and of any line that could have one.
pub const MAIN_HEIGHT: f32 = 92.0;
const DIAL_WIDTH: f32 = 88.0;
/// The same for a dial whose name has more letters than most.
const WIDE_WIDTH: f32 = 128.0;
const LONG_NAME: usize = 20;
const MENU_WIDTH: f32 = 120.0;
const MAIN_WIDTH: f32 = 88.0;
/// How far down a cell its menu is, so that it lines up with the dials.
const MENU_TOP: f32 = (CELL - look::CONTROL_HEIGHT) / 2.0;
/// A level this low is silent, and says so.
pub const SILENT_DB: f32 = -60.0;
/// The unit of a number that stands for a key of the keyboard.
const KEY: &str = "";

pub struct Control {
    pub id: WidgetId,
    pub parameter: ParameterDescriptor,
}

impl Control {
    pub fn new(id: WidgetId, parameter: &ParameterDescriptor) -> Self {
        let parameter = parameter.clone();
        Self { id, parameter }
    }

    /// The value that the device uses. It does the same with one that it does not allow.
    pub fn value(&self, sound: &Sound) -> f32 {
        let value = sound.control(ControlId(self.parameter.id.0));
        let value = value.and_then(|value| self.parameter.limit(value));
        value.unwrap_or(self.parameter.default_value())
    }

    /// Makes it agree with the device. A dial turns to it bit by bit with `travel`. Returns
    /// its value, and whether that is a change.
    pub fn show(&self, tree: &mut Tree, sound: &Sound, travel: bool) -> (f32, bool) {
        let value = self.value(sound);
        // The types of a filter's panel show themselves.
        let changed = if let Some(dial) = tree.get_mut::<Dial>(self.id) {
            if travel {
                dial.travel_to(value.into())
            } else {
                dial.set_value(value.into())
            }
        } else if let Some(slider) = tree.get_mut::<Slider>(self.id) {
            slider.set_value(value.into())
        } else if let Some(menu) = tree.get_mut::<MenuButton>(self.id) {
            let item = Some(value as usize);
            let changed = menu.chosen() != item;
            if changed {
                menu.set_chosen(item);
            }
            changed
        } else {
            false
        };
        (value, changed)
    }

    /// Makes it look faint, because it does nothing at the moment. Returns whether that is a
    /// change.
    pub fn set_faint(&self, tree: &mut Tree, faint: bool) -> bool {
        if let Some(dial) = tree.get_mut::<Dial>(self.id) {
            return dial.set_faint(faint);
        }
        if let Some(slider) = tree.get_mut::<Slider>(self.id) {
            return slider.set_faint(faint);
        }
        let list = tree.get_mut::<MenuButton>(self.id);
        list.is_some_and(|list| list.set_faint(faint))
    }

    /// The edit that an action asks for.
    pub fn edit(&self, action: &Action, device: DeviceId) -> Option<Command> {
        let value = match *action {
            Action::ValueChanged(value) => value as f32,
            Action::Chosen(item) => item as f32,
            _ => return None,
        };
        Some(self.set(value, device))
    }

    /// The edit that gives it this value, or the nearest that it can have.
    pub fn set(&self, value: f32, device: DeviceId) -> Command {
        let value = match &self.parameter.kind {
            ParameterKind::Number { unit, .. } if is_whole(unit) => value.round(),
            _ => value,
        };
        // One form for the default, or an undo step could seem to do nothing.
        let value = self.parameter.limit(value);
        let value = value.filter(|value| *value != self.parameter.default_value());
        Command::SetControl(device, ControlId(self.parameter.id.0), value)
    }
}

pub enum Cell {
    /// A large dial.
    Main(WidgetId),
    Dial(WidgetId),
    /// The same, with a long name.
    Wide(WidgetId),
    Menu {
        name: WidgetId,
        id: WidgetId,
    },
    /// Two lists, one above the other, each with its name.
    Pair([[WidgetId; 2]; 2]),
}

impl Cell {
    /// Adds the widgets for a detailed control.
    pub fn new(
        tree: &mut Tree,
        parent: WidgetId,
        device: &str,
        parameter: &ParameterDescriptor,
    ) -> (Self, Control) {
        let also = also_called(device, parameter.id).unwrap_or_default();
        let (cell, id) = match small_dial(parameter) {
            Some(dial) => {
                let id = tree.add(parent, dial.also(also));
                let is_long = parameter.name.chars().count() > LONG_NAME;
                let cell = if is_long { Self::Wide } else { Self::Dial };
                (cell(id), id)
            }
            None => {
                let name = tree.add(parent, Label::new(parameter.name.clone()));
                let id = tree.add(parent, choice(parameter).also(also));
                (Self::Menu { name, id }, id)
            }
        };
        (cell, Control::new(id, parameter))
    }

    /// Adds a small dial with a name of its own, for a place that says what it belongs to.
    pub fn named(
        tree: &mut Tree,
        parent: WidgetId,
        device: &str,
        parameter: &ParameterDescriptor,
        name: &str,
    ) -> (Self, Control) {
        let Some(range) = dial_range(parameter) else {
            return Self::new(tree, parent, device, parameter);
        };
        let dial = match &parameter.kind {
            _ if parameter.main => Dial::new(name, range, signed, range.default),
            // The whole word is too wide for a narrow column.
            ParameterKind::Number { unit, .. } if unit == "semitones" => {
                Dial::new(name, range, |v| shown(v, "semi", false), range.default)
            }
            _ => Dial::new(name, range, with_unit(parameter), range.default),
        };
        let also = also_called(device, parameter.id).unwrap_or_default();
        let dial = dial.about(about(parameter)).also(also);
        let id = tree.add(parent, dial.small());
        (Self::Dial(id), Control::new(id, parameter))
    }

    /// Adds the large dial for a main control, with this name. A list, if it is not a number.
    pub fn main(
        tree: &mut Tree,
        parent: WidgetId,
        device: &str,
        parameter: &ParameterDescriptor,
        name: &str,
    ) -> (Self, Control) {
        let Some(dial) = main_control(parameter, name) else {
            return Self::new(tree, parent, device, parameter);
        };
        let also = also_called(device, parameter.id).unwrap_or_default();
        let id = tree.add(parent, dial.also(also));
        (Self::Main(id), Control::new(id, parameter))
    }

    /// Puts two lists that follow each other in the room of one. Anything else stays as it is.
    pub fn pair(cells: &mut Vec<Self>, first: usize) {
        if let Some(
            [
                Self::Menu { name, id },
                Self::Menu {
                    name: below,
                    id: last,
                },
            ],
        ) = cells.get(first..first + 2)
        {
            cells[first] = Self::Pair([[*name, *id], [*below, *last]]);
            cells.remove(first + 1);
        }
    }

    /// The widget that holds the value. The first, if there are two.
    pub fn id(&self) -> WidgetId {
        match *self {
            Self::Main(id)
            | Self::Dial(id)
            | Self::Wide(id)
            | Self::Menu { id, .. }
            | Self::Pair([[_, id], _]) => id,
        }
    }

    pub fn width(&self) -> f32 {
        match self {
            Self::Main(_) => MAIN_WIDTH,
            Self::Dial(_) => DIAL_WIDTH,
            Self::Wide(_) => WIDE_WIDTH,
            Self::Menu { .. } | Self::Pair(_) => MENU_WIDTH,
        }
    }

    pub fn lay_out(&self, ctx: &mut LayoutCtx, width: f32, x: f32, y: f32) {
        let max = Size::new(width, CELL);
        match *self {
            Self::Main(id) => drop_in(ctx, id, Size::new(width, MAIN_HEIGHT), x, y),
            Self::Dial(id) | Self::Wide(id) => {
                let size = ctx.layout_child(id, max);
                // In the middle of a column that something wider shares.
                ctx.place_child(id, x + (width - size.w) / 2.0, y);
            }
            Self::Menu { name, id } => {
                // Both are in the middle, as the words of a dial are.
                let all = Size::new(f32::INFINITY, CELL);
                for (id, max, y) in [(name, all, y), (id, max, y + MENU_TOP)] {
                    let size = ctx.layout_child(id, max);
                    ctx.place_child(id, x + (width - size.w) / 2.0, y);
                }
            }
            Self::Pair(both) => {
                let all = Size::new(f32::INFINITY, CELL);
                let half = CELL / 2.0;
                for (i, [name, id]) in both.into_iter().enumerate() {
                    let y = y + half * i as f32;
                    let button = y + half - look::CONTROL_HEIGHT;
                    for (id, max, y) in [(name, all, y), (id, max, button)] {
                        let size = ctx.layout_child(id, max);
                        ctx.place_child(id, x + (width - size.w) / 2.0, y);
                    }
                }
            }
        }
    }
}

/// Controls that belong together, below their name.
pub struct Block {
    pub name: WidgetId,
    pub cells: Vec<Cell>,
}

impl Block {
    fn lines(&self, space: f32) -> Vec<(f32, usize)> {
        wrap(self.cells.iter().map(Cell::width), CONTROL_GAP, space)
    }

    /// Its controls go on more lines only if it is wider than the panel.
    pub fn size(&self, space: f32) -> Size {
        let lines = self.lines(space);
        let ends = lines.iter().zip(&self.cells);
        let width = ends.map(|((x, _), cell)| x + cell.width());
        let last = lines.last().map_or(0, |(_, line)| *line);
        Size::new(
            width.fold(0.0, f32::max),
            HEADING + CELL + last as f32 * (CELL + ROW_GAP),
        )
    }

    pub fn lay_out(&self, ctx: &mut LayoutCtx, space: f32, x: f32, y: f32) {
        let name = Size::new(self.size(space).w, HEADING);
        drop_in(ctx, self.name, name, x, y);
        for (cell, (left, line)) in self.cells.iter().zip(self.lines(space)) {
            let down = HEADING + line as f32 * (CELL + ROW_GAP);
            cell.lay_out(ctx, cell.width(), x + left, y + down);
        }
    }
}

/// Where things of these widths go, from left to right and then on the next
/// line. Returns each one's left edge and line. One that is wider than the
/// space has a line to itself.
pub fn wrap(widths: impl Iterator<Item = f32>, gap: f32, space: f32) -> Vec<(f32, usize)> {
    let (mut x, mut line) = (0.0, 0);
    let places = widths.map(|width| {
        if x > 0.0 && x + width > space {
            (x, line) = (0.0, line + 1);
        }
        let place = (x, line);
        x += width + gap;
        place
    });
    places.collect()
}

pub fn drop_in(ctx: &mut LayoutCtx, id: WidgetId, max: Size, x: f32, y: f32) {
    ctx.layout_child(id, max);
    ctx.place_child(id, x, y);
}

/// A large dial with this name. `None` if it is not a number.
fn main_control(parameter: &ParameterDescriptor, name: &str) -> Option<Dial> {
    let range = dial_range(parameter)?;
    let unit = match &parameter.kind {
        ParameterKind::Number { unit, .. } => unit.as_ref(),
        _ => "",
    };
    let dial = match unit {
        "dB" | "ms" => Dial::new(name, range, with_unit(parameter), range.default),
        "semitones" => Dial::new(name, range, tuned, range.default),
        _ => Dial::new(name, range, signed, range.default),
    };
    Some(dial.about(about(parameter)))
}

/// `None` if the control is not a number.
fn small_dial(parameter: &ParameterDescriptor) -> Option<Dial> {
    let range = dial_range(parameter)?;
    let show = with_unit(parameter);
    let dial = Dial::new(&*parameter.name, range, show, range.default);
    Some(dial.about(about(parameter)).small())
}

/// A slider for a part of a hundred, for where a dial has no room. Its box says its name and
/// value.
pub fn small_slider(parameter: &ParameterDescriptor) -> Slider {
    let range = dial_range(parameter).expect("it is a number");
    let slider = Slider::new(
        &*parameter.name,
        " %",
        range.min..=range.max,
        1.0,
        range.default,
    );
    let slider = slider.bare().tells().about(about(parameter));
    slider.resets_to(range.default)
}

/// What it does to the sound, for the box that shows while the pointer rests on it.
fn about(parameter: &ParameterDescriptor) -> Cow<'static, str> {
    parameter.help.clone().unwrap_or_default()
}

/// Shows a number's values as people read them.
pub fn with_unit(parameter: &ParameterDescriptor) -> impl Fn(f64) -> String + use<> {
    let (unit, silent, full) = match &parameter.kind {
        ParameterKind::Number { unit, min, max, .. } => {
            let full = (unit == "Hz" && *max == FULL_HERTZ).then(|| f64::from(*max));
            (unit.to_string(), *min == SILENT_DB, full)
        }
        _ => (String::new(), false, None),
    };
    move |value| match full {
        Some(full) if value >= full => "Full".into(),
        _ => shown(value, &unit, silent),
    }
}

/// A list for a choice or a switch.
fn choice(parameter: &ParameterDescriptor) -> MenuButton {
    let names: Vec<String> = match &parameter.kind {
        ParameterKind::Choice { names, .. } => names.iter().map(ToString::to_string).collect(),
        _ => vec!["Off".into(), "On".into()],
    };
    let items = names.into_iter().map(MenuItem::new).collect();
    let chosen = Some(parameter.default_value() as usize);
    MenuButton::choice(&*parameter.name, items, chosen).about(about(parameter))
}

pub fn dial_range(parameter: &ParameterDescriptor) -> Option<DialRange> {
    let ParameterKind::Number {
        unit,
        min,
        max,
        default,
        curve,
        ..
    } = &parameter.kind
    else {
        return None;
    };
    Some(DialRange {
        min: (*min).into(),
        max: (*max).into(),
        default: (*default).into(),
        exponential: *curve == Curve::Exponential,
        whole: is_whole(unit),
    })
}

fn is_whole(unit: &str) -> bool {
    matches!(unit, "%" | "bits" | "cents" | "semitones" | KEY)
}

/// A value with its unit, as people read it. The lowest level can be `silent`.
pub fn shown(value: f64, unit: &str, silent: bool) -> String {
    match unit {
        "Hz" if value >= 999.5 => format!("{} kHz", number(value / 1_000.0, 1)),
        "Hz" if value < 19.995 => format!("{} Hz", number(value, 2)),
        "ms" if value >= 999.5 => format!("{} s", number(value / 1_000.0, 1)),
        "s" => format!("{} s", number(value, 1)),
        "dB" if silent && value <= f64::from(SILENT_DB) => "Off".into(),
        "dB" => format!("{} dB", number(value, 1)),
        "octaves" | "oct" => format!("{} oct", number(value, 1)),
        KEY => piano_roll::name(value.round() as u8),
        _ => format!("{} {unit}", number(value, 0)),
    }
}

/// How far a main dial is turned, such as "+20".
fn signed(value: f64) -> String {
    let plus = if value.round() > 0.0 { "+" } else { "" };
    format!("{plus}{}", number(value, 0))
}

/// The same with its unit, such as "+3 semitones".
fn tuned(value: f64) -> String {
    format!("{} semitones", signed(value))
}

/// Uses a real minus sign, and never on a zero.
fn number(value: f64, decimals: usize) -> String {
    let text = format!("{:.decimals$}", value.abs());
    let is_zero = text.bytes().all(|byte| matches!(byte, b'0' | b'.'));
    if value < 0.0 && !is_zero {
        format!("−{text}")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use fq_devices::{
        cloud::Cloud, drum_kit::DrumKit, echo::Echo, halo::Halo, sampler::Sampler, smear::Smear,
        synth::Synth,
    };
    use fq_engine::device::Device;
    use fq_gfx::TextSystem;

    use super::*;
    use crate::{effect_row::EFFECTS, track_list::INSTRUMENTS};

    #[test]
    fn every_name_and_value_fits_its_control() {
        let mut text = TextSystem::default();
        let devices = [
            Synth::new().descriptor(),
            DrumKit::new().descriptor(),
            Echo::new().descriptor(),
            Sampler::new().descriptor(),
            Cloud::new().descriptor(),
            Halo::new().descriptor(),
            Smear::new().descriptor(),
        ];
        let parameters: Vec<_> = devices.iter().flat_map(|d| d.parameters.clone()).collect();
        for parameter in &parameters {
            let style = fq_ui::look::SMALL_TEXT;
            let mut width = |words: &str| text.layout(words, style, None).width();
            let ParameterKind::Number { unit, min, max, .. } = &parameter.kind else {
                assert!(width(&parameter.name) <= MENU_WIDTH, "{}", parameter.name);
                continue;
            };
            let is_long = parameter.name.chars().count() > LONG_NAME;
            let room = if is_long { WIDE_WIDTH } else { DIAL_WIDTH };
            assert!(width(&parameter.name) <= room, "{}", parameter.name);
            for part in 0..=20 {
                let value = min + (max - min) * part as f32 / 20.0;
                let value = shown(value.into(), unit, false);
                assert!(width(&value) <= DIAL_WIDTH, "{value}");
            }
        }
    }

    #[test]
    fn values_read_well() {
        for (value, unit, expected) in [
            (800.0, "Hz", "800 Hz"),
            (2_500.0, "Hz", "2.5 kHz"),
            (999.7, "Hz", "1.0 kHz"),
            (1.24, "s", "1.2 s"),
            (20.0, "Hz", "20 Hz"),
            (19.999, "Hz", "20 Hz"),
            (0.3, "Hz", "0.30 Hz"),
            (150.0, "ms", "150 ms"),
            (1_500.0, "ms", "1.5 s"),
            (-6.0, "dB", "−6.0 dB"),
            (-0.01, "dB", "0.0 dB"),
            (-60.0, "dB", "−60.0 dB"),
            (1.5, "octaves", "1.5 oct"),
            (50.0, "%", "50 %"),
            (6.0, "cents", "6 cents"),
            (10.0, "bits", "10 bits"),
            (-12.0, "semitones", "−12 semitones"),
            (48.0, "", "C3"),
            (127.0, "", "G9"),
        ] {
            assert_eq!(shown(value, unit, false), expected);
        }
        assert_eq!(shown(-60.0, "dB", true), "Off");
        assert_eq!(shown(-59.0, "dB", true), "−59.0 dB");
        for (value, expected) in [(20.0, "+20"), (0.0, "0"), (-20.0, "−20")] {
            assert_eq!(signed(value), expected);
        }
        assert_eq!(tuned(3.0), "+3 semitones");
        assert_eq!(tuned(-24.0), "−24 semitones");
    }

    #[test]
    fn the_highest_rate_of_crush_says_full() {
        let device = fq_devices::crush::Crush::new().descriptor();
        let show = with_unit(&device.parameters[0]);
        for (value, expected) in [
            (500.0, "500 Hz"),
            (12_000.0, "12.0 kHz"),
            (47_000.0, "47.0 kHz"),
            (48_000.0, "Full"),
        ] {
            assert_eq!(show(value), expected);
        }
    }

    #[test]
    fn every_control_of_every_device_has_a_sentence() {
        let instruments = INSTRUMENTS.map(|(_, kind)| kind);
        let effects = EFFECTS.map(|(_, kind)| kind);
        let others = [fq_devices::sampler::ID];
        for kind in instruments.into_iter().chain(effects).chain(others) {
            let device = fq_devices::create(kind).expect("the app can make it");
            for parameter in &device.descriptor().parameters {
                let name = &parameter.name;
                let help = parameter.help.as_deref().unwrap_or("");
                assert!(help.ends_with('.'), "{kind} {name}: {help:?}");
                let said = help.trim_end_matches('.').to_lowercase();
                assert!(
                    !said.is_empty() && said != name.to_lowercase(),
                    "{kind} {name}: {help:?}"
                );
            }
        }
    }
}
