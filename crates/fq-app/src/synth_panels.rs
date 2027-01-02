//! The synth's panels: which of them show for a sound, and what each thing that people do with
//! them changes.
//!
//! Nothing here knows about widgets. Every change is made to a copy of the sound, and
//! [`commands`] finds the edits that lead to it.
//!
//! Brightness, the Movement dial and Softness change what other controls do. The first two
//! have no widgets any more, so the widgets show a [`view`] of the sound, in which Cutoff,
//! Vibrato and the filter's sweep are as they are heard. [`turn`] takes a value from that view.

use std::{
    array,
    sync::{Arc, LazyLock},
};

use fq_devices::{
    controls::*,
    synth::{BRIGHTNESS_OCTAVES, Synth, heard},
};
use fq_engine::device::{Device, DeviceDescriptor, ParameterDescriptor, ParameterId};
use fq_model::{Command, ControlId, DeviceId, Sound};

static SYNTH: LazyLock<Arc<DeviceDescriptor>> = LazyLock::new(|| Synth::new().descriptor());

/// Something for each wave.
pub type Waves = [bool; MOST_WAVES];

/// Wave, Tuning, Fine tuning, Level and Width of each wave: every setting that belongs to it.
/// What says whether it is there, and what it is connected to, are not among them.
pub const WAVE_CONTROLS: [[ParameterId; 5]; MOST_WAVES] = [
    [WAVE_1, TUNING_1, FINE_1, LEVEL_1, PULSE_WIDTH_1],
    [WAVE_2, TUNING_2, FINE_2, LEVEL_2, PULSE_WIDTH_2],
    [WAVE_3, TUNING_3, FINE_3, LEVEL_3, PULSE_WIDTH_3],
    [WAVE_4, TUNING_4, FINE_4, LEVEL_4, PULSE_WIDTH_4],
];

/// The settings of a wave, to give to another one, in this synth or any other. In the order of
/// [`WAVE_CONTROLS`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaveCopy([f32; 5]);

pub fn copy_wave(sound: &Sound, wave: usize) -> WaveCopy {
    WaveCopy(WAVE_CONTROLS[wave].map(|id| value(sound, id)))
}

/// Gives a wave that is there the copied settings.
pub fn paste_wave(sound: &mut Sound, wave: usize, copy: WaveCopy) {
    if wave_state(wave, sound) == State::Hidden {
        return;
    }
    for (id, value) in WAVE_CONTROLS[wave].into_iter().zip(copy.0) {
        set(sound, id, value);
    }
}

/// Two waves change places. Each stays on or off, and connected to what it was.
pub fn swap_waves(sound: &mut Sound, first: usize, second: usize) {
    let (a, b) = (copy_wave(sound, first), copy_wave(sound, second));
    if [first, second]
        .iter()
        .all(|wave| wave_state(*wave, sound) != State::Hidden)
    {
        paste_wave(sound, first, b);
        paste_wave(sound, second, a);
    }
}
pub const WAVE_NAMES: [&str; MOST_WAVES] = ["Wave 1", "Wave 2", "Wave 3", "Wave 4"];
/// What says whether each wave is on. Wave 1 always is, so its place has nothing of use.
const WAVE_SWITCHES: [ParameterId; MOST_WAVES] = [WAVE_1, WAVE_2_ON, WAVE_3_STATE, WAVE_4_STATE];

/// How far the filter sweeps when a sweep is chosen while there is none, in octaves.
const FIRST_SWEEP: f32 = 1.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Movement,
    Filter,
    Spread,
    Slide,
}

/// Whether a panel shows, and whether it is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Hidden,
    Off,
    On,
}

impl Panel {
    /// In the order that they always have.
    pub const ALL: [Self; 4] = [Self::Movement, Self::Filter, Self::Spread, Self::Slide];

    pub fn name(self) -> &'static str {
        match self {
            Self::Movement => "Movement",
            Self::Filter => "Filter",
            Self::Spread => "Spread",
            Self::Slide => "Slide",
        }
    }

    /// The control that says whether it is there.
    pub fn choice(self) -> ParameterId {
        match self {
            Self::Movement => MOVEMENT_PANEL,
            Self::Filter => FILTER_PANEL,
            Self::Spread => SPREAD_PANEL,
            Self::Slide => SLIDE_PANEL,
        }
    }

    /// The control that says which waves it is for. Two of them always need both.
    pub fn waves(self) -> Option<ParameterId> {
        match self {
            Self::Movement => Some(MOVEMENT_WAVES),
            Self::Filter => Some(FILTER_WAVES),
            Self::Spread | Self::Slide => None,
        }
    }

    /// What goes back to its default when the panel goes. Of the two with a part in an old
    /// simple dial, [`remove`] sees to that part.
    pub(crate) fn controls(self) -> &'static [ParameterId] {
        match self {
            Self::Movement => &[
                VIBRATO,
                LFO_SPEED,
                LFO_WAVE,
                PULSE_SWEEP,
                SWOOP,
                SWOOP_TIME,
                VIBRATO_AFTER,
                MOVEMENT_WAVES,
            ],
            Self::Filter => &[
                BRIGHTNESS,
                CUTOFF,
                RESONANCE,
                FOLLOW_PITCH,
                SHAPE_AMOUNT,
                TOUCH_BRIGHTNESS,
                FILTER_ATTACK,
                FILTER_DECAY,
                FILTER_SUSTAIN,
                FILTER_RELEASE,
                SWEEP_WAVE,
                SWEEP_SPEED,
                WOBBLE,
                FILTER_WAVES,
            ],
            Self::Spread => &[THICKNESS, WIDTH, SPREAD, COPIES, APART],
            Self::Slide => &[ONE_NOTE, GLIDE, ALWAYS_GLIDE],
        }
    }
}

/// Every control of the synth, in the order of its own list.
pub fn parameters() -> &'static [ParameterDescriptor] {
    &SYNTH.parameters
}

pub fn parameter(id: ParameterId) -> &'static ParameterDescriptor {
    let found = parameters().iter().find(|p| p.id == id);
    found.expect("the synth has this control")
}

/// The value that the synth uses.
pub fn value(sound: &Sound, id: ParameterId) -> f32 {
    let parameter = parameter(id);
    let value = sound.control(ControlId(id.0));
    let value = value.and_then(|value| parameter.limit(value));
    value.unwrap_or(parameter.default_value())
}

fn is_default(sound: &Sound, id: ParameterId) -> bool {
    value(sound, id) == parameter(id).default_value()
}

/// Gives a control this value, or the nearest that it can have. The default is stored as
/// nothing, so that equal sounds are equal.
fn set(sound: &mut Sound, id: ParameterId, value: f32) {
    let parameter = parameter(id);
    let value = parameter.limit(value);
    let value = value.filter(|value| *value != parameter.default_value());
    // A song that is full of unknown controls refuses this, and then refuses the edit too.
    let _ = sound.set_control(ControlId(id.0), value);
}

fn reset(sound: &mut Sound, ids: &[ParameterId]) {
    for id in ids {
        set(sound, *id, parameter(*id).default_value());
    }
}

fn listen(sound: &Sound) -> fq_devices::synth::Heard {
    heard(|id| sound.control(ControlId(id.0)))
}

pub fn state(panel: Panel, sound: &Sound) -> State {
    let choice = value(sound, panel.choice());
    if choice == PANEL_REMOVED {
        return State::Hidden;
    }
    let shows = choice != PANEL_AS_CONTROLS
        || match panel {
            Panel::Filter => true,
            // The speed and the wave may be there only for a sweep of the filter.
            Panel::Movement => {
                let others = [PULSE_SWEEP, SWOOP, VIBRATO_AFTER];
                listen(sound).vibrato > 0.0 || others.iter().any(|id| !is_default(sound, *id))
            }
            Panel::Spread | Panel::Slide => {
                let mut controls = panel.controls().iter();
                controls.any(|id| !is_default(sound, *id))
            }
        };
    let is_off = choice == PANEL_OFF || panel == Panel::Slide && value(sound, ONE_NOTE) == 0.0;
    match (shows, is_off) {
        (false, _) => State::Hidden,
        (true, true) => State::Off,
        (true, false) => State::On,
    }
}

/// Whether a wave is part of the sound, and whether it is heard.
pub fn wave_state(wave: usize, sound: &Sound) -> State {
    let on = |on| if on { State::On } else { State::Off };
    match wave {
        0 => State::On,
        1 => on(value(sound, WAVE_2_ON) != 0.0),
        _ => match value(
            sound,
            if wave == 2 {
                WAVE_3_STATE
            } else {
                WAVE_4_STATE
            },
        ) {
            WAVE_NOT_ADDED => State::Hidden,
            state => on(state == WAVE_ON),
        },
    }
}

/// Which waves are part of the sound, on or off.
pub fn waves_there(sound: &Sound) -> Waves {
    array::from_fn(|wave| wave_state(wave, sound) != State::Hidden)
}

/// Whether the sound has more than the two waves that every sound has.
pub fn has_more_waves(sound: &Sound) -> bool {
    waves_there(sound)[2..].contains(&true)
}

/// The waves that a panel changes, or `None` for every wave. With only two, Wave 2 does not count
/// while it is off, and every panel changes Wave 1.
pub fn chosen_waves(panel: Panel, sound: &Sound) -> Option<Waves> {
    if !has_more_waves(sound) && wave_state(1, sound) == State::Off {
        return None;
    }
    let choice = value(sound, panel.waves()?) as usize;
    let there = waves_there(sound);
    let chosen: Waves = array::from_fn(|wave| there[wave] && choice & (1 << wave) != 0);
    (chosen != there && chosen.contains(&true)).then_some(chosen)
}

/// The place of the only wave that a panel changes, if it is only one.
pub fn only_wave(panel: Panel, sound: &Sound) -> Option<usize> {
    let chosen = chosen_waves(panel, sound)?;
    let mut waves = (0..MOST_WAVES).filter(|wave| chosen[*wave]);
    waves.next().filter(|_| waves.next().is_none())
}

/// Makes a panel change these waves. All of them are stored as every wave, which are then also
/// those that are added later. So is none.
fn choose_waves(sound: &mut Sound, panel: Panel, chosen: Waves) {
    let Some(id) = panel.waves() else { return };
    let there = waves_there(sound);
    let places = (0..MOST_WAVES).filter(|wave| chosen[*wave] && there[*wave]);
    let sum: usize = places.map(|wave| 1 << wave).sum();
    let is_every = (0..MOST_WAVES).all(|wave| chosen[wave] || !there[wave]);
    let choice = if is_every { EVERY_WAVE } else { sum as f32 };
    set(sound, id, choice);
}

/// What a press on a panel's button for a wave does, or on the one for every wave. With only
/// two waves, it chooses that one. With more, a wave joins the others or leaves them.
pub fn press_wave(sound: &mut Sound, panel: Panel, wave: Option<usize>) {
    let Some(wave) = wave else {
        return choose_waves(sound, panel, [true; MOST_WAVES]);
    };
    let only = array::from_fn(|other| other == wave);
    let chosen = match chosen_waves(panel, sound) {
        Some(mut chosen) if has_more_waves(sound) => {
            chosen[wave] = !chosen[wave];
            // The last one stays.
            if chosen.contains(&true) { chosen } else { only }
        }
        _ => only,
    };
    choose_waves(sound, panel, chosen);
}

/// The first wave that is missing, which [`add_wave`] adds.
pub fn next_wave(sound: &Sound) -> Option<usize> {
    waves_there(sound).iter().position(|there| !there)
}

/// Adds the first wave that is missing, which is heard at once.
pub fn add_wave(sound: &mut Sound) {
    if let Some(wave) = next_wave(sound) {
        reset(sound, &WAVE_CONTROLS[wave]);
        set(sound, WAVE_SWITCHES[wave], WAVE_ON);
    }
}

/// Turns any wave but the first off, or on again. It keeps its settings.
pub fn switch_wave(sound: &mut Sound, wave: usize) {
    let to = match (wave_state(wave, sound), wave) {
        (State::Hidden, _) | (_, 0) => return,
        (State::On, 1) => 0.0,
        (State::Off, 1) => 1.0,
        (State::On, _) => WAVE_OFF,
        (State::Off, _) => WAVE_ON,
    };
    set(sound, WAVE_SWITCHES[wave], to);
}

/// Takes Wave 3 or 4 away, and out of the choices of the panels. The others keep their places.
pub fn remove_wave(sound: &mut Sound, wave: usize) {
    if wave < 2 || wave_state(wave, sound) == State::Hidden {
        return;
    }
    let choosers = [Panel::Movement, Panel::Filter];
    let chosen = choosers.map(|panel| chosen_waves(panel, sound));
    reset(sound, &WAVE_CONTROLS[wave]);
    reset(sound, &[WAVE_SWITCHES[wave]]);
    for (panel, chosen) in choosers.into_iter().zip(chosen) {
        let mut chosen = chosen.unwrap_or([true; MOST_WAVES]);
        chosen[wave] = false;
        if !chosen.contains(&true) {
            chosen = [true; MOST_WAVES];
        }
        choose_waves(sound, panel, chosen);
    }
}

/// The sound with Cutoff, Vibrato and the filter's sweep as they are heard, for the widgets to
/// show. What they no longer show is at its default.
pub fn view(sound: &Sound) -> Sound {
    let mut view = sound.clone();
    if !(is_default(sound, BRIGHTNESS) && is_default(sound, SOFTNESS)) {
        set(&mut view, CUTOFF, listen(sound).cutoff_hertz);
        reset(&mut view, &[BRIGHTNESS]);
    }
    take_over_movement(&mut view);
    own_sweep(&mut view);
    view
}

/// Stores the vibrato and the sweep as they are heard, and puts the old Movement dial back.
fn take_over_movement(sound: &mut Sound) {
    if !is_default(sound, MOVEMENT) {
        let heard = listen(sound);
        set(sound, VIBRATO, heard.vibrato);
        set(sound, WOBBLE, heard.sweep);
        reset(sound, &[MOVEMENT]);
    }
}

/// Gives the filter a sweep of its own, which goes as the one of Movement does now.
fn own_sweep(sound: &mut Sound) {
    if value(sound, SWEEP_WAVE) == 0.0 {
        let [wave, speed] = [LFO_WAVE, LFO_SPEED].map(|id| value(sound, id));
        set(sound, SWEEP_WAVE, wave + 1.0);
        set(sound, SWEEP_SPEED, speed);
    }
}

/// Gives a control a value that a widget shows, which is one of the [`view`].
pub fn turn(sound: &mut Sound, id: ParameterId, to: f32) {
    match id {
        CUTOFF => {
            // Softness closes the filter by up to an octave.
            let cutoff = to * (value(sound, SOFTNESS) / 100.0).exp2();
            set(sound, CUTOFF, cutoff);
            // The old Brightness dial keeps what does not fit, such as 40 kHz.
            let rest = (cutoff / value(sound, CUTOFF)).log2();
            let rest = if rest.abs() < 1e-4 { 0.0 } else { rest };
            set(sound, BRIGHTNESS, 100.0 * rest / BRIGHTNESS_OCTAVES);
        }
        VIBRATO | WOBBLE => {
            take_over_movement(sound);
            set(sound, id, to);
        }
        SWEEP_SPEED => {
            own_sweep(sound);
            set(sound, id, to);
        }
        SWEEP_WAVE => {
            own_sweep(sound);
            set(sound, id, to);
            if listen(sound).sweep == 0.0 {
                turn(sound, WOBBLE, FIRST_SWEEP);
            }
        }
        _ => set(sound, id, to),
    }
}

/// Puts a control back, where `usual` is the value that the ready-made sound has for each.
pub fn put_back(sound: &mut Sound, id: ParameterId, usual: impl Fn(ParameterId) -> f32) {
    match id {
        CUTOFF => {
            reset(sound, &[BRIGHTNESS]);
            set(sound, CUTOFF, usual(CUTOFF));
        }
        SWEEP_SPEED if usual(SWEEP_WAVE) == 0.0 => {
            turn(sound, SWEEP_SPEED, usual(LFO_SPEED));
            let same = value(sound, SWEEP_WAVE) == value(sound, LFO_WAVE) + 1.0
                && value(sound, SWEEP_SPEED) == value(sound, LFO_SPEED);
            if same {
                // It goes with Movement again.
                reset(sound, &[SWEEP_WAVE, SWEEP_SPEED]);
            }
        }
        _ => turn(sound, id, usual(id)),
    }
}

/// Makes a panel show that does not, with something to hear.
pub fn add(sound: &mut Sound, panel: Panel) {
    if state(panel, sound) != State::Hidden {
        return;
    }
    clear(sound, panel);
    set(sound, panel.choice(), PANEL_AS_CONTROLS);
    match panel {
        Panel::Movement => turn(sound, VIBRATO, 15.0),
        Panel::Filter => {}
        Panel::Spread => set(sound, SPREAD, 60.0),
        Panel::Slide => set(sound, ONE_NOTE, 1.0),
    }
}

/// Turns a panel off, or on again. It keeps its settings.
pub fn switch(sound: &mut Sound, panel: Panel) {
    let before = sound.clone();
    let choice = panel.choice();
    let turns_on = state(panel, sound) != State::On;
    if turns_on {
        set(sound, choice, PANEL_AS_CONTROLS);
    }
    if panel == Panel::Slide {
        set(sound, ONE_NOTE, f32::from(turns_on));
    } else if !turns_on {
        set(sound, choice, PANEL_OFF);
    }
    keep(&before, sound);
}

/// Takes a panel away. What it does goes too, and nothing else changes.
pub fn remove(sound: &mut Sound, panel: Panel) {
    clear(sound, panel);
    // Only the Filter shows by itself. Without the others, the synth is as it is without
    // their choice.
    let removed = match panel {
        Panel::Filter => PANEL_REMOVED,
        _ => PANEL_AS_CONTROLS,
    };
    set(sound, panel.choice(), removed);
}

/// Puts the controls of a panel back. Those that another panel uses stay.
fn clear(sound: &mut Sound, panel: Panel) {
    let filter = value(sound, FILTER_PANEL) != PANEL_REMOVED;
    match panel {
        Panel::Movement => {
            take_over_movement(sound);
            let is_usual = is_default(sound, LFO_SPEED) && is_default(sound, LFO_WAVE);
            if filter && value(sound, WOBBLE) > 0.0 && !is_usual {
                own_sweep(sound);
            }
        }
        Panel::Filter => {
            take_over_movement(sound);
            if state(Panel::Movement, sound) == State::Hidden {
                // They were only for the sweep.
                reset(sound, &[LFO_SPEED, LFO_WAVE]);
            }
        }
        Panel::Spread | Panel::Slide => {}
    }
    reset(sound, panel.controls());
}

/// A panel that showed still does, even if nothing in it is different from the default now.
pub fn keep(before: &Sound, after: &mut Sound) {
    for panel in Panel::ALL {
        if state(panel, before) != State::Hidden && state(panel, after) == State::Hidden {
            set(after, panel.choice(), PANEL_ON);
        }
    }
}

/// The edits that lead from one sound to another. What goes back to its default comes first,
/// so that a song full of values has room for the rest.
pub fn commands(before: &Sound, after: &Sound, synth: DeviceId) -> Vec<Command> {
    let ids = || parameters().iter().map(|p| ControlId(p.id.0));
    let differs = |id: &ControlId| before.control(*id) != after.control(*id);
    let edit = |id| Command::SetControl(synth, id, after.control(id));
    let clears = ids().filter(|id| after.control(*id).is_none());
    let sets = ids().filter(|id| after.control(*id).is_some());
    clears.chain(sets).filter(differs).map(edit).collect()
}

/// A choice of the filter's "Each note".
pub struct NoteShape {
    pub name: &'static str,
    /// Amount, attack, decay, sustain and release. `None` only turns the amount off.
    values: Option<[f32; 5]>,
}

const SHAPED: [ParameterId; 5] = [
    SHAPE_AMOUNT,
    FILTER_ATTACK,
    FILTER_DECAY,
    FILTER_SUSTAIN,
    FILTER_RELEASE,
];

const fn note_shape(name: &'static str, values: [f32; 5]) -> NoteShape {
    NoteShape {
        name,
        values: Some(values),
    }
}

pub const NOTE_SHAPES: [NoteShape; 5] = [
    NoteShape {
        name: "None",
        values: None,
    },
    note_shape("Pluck", [3.0, 2.0, 300.0, 0.0, 160.0]),
    note_shape("Bite", [2.4, 2.0, 63.0, 45.0, 100.0]),
    note_shape("Swell", [2.6, 760.0, 630.0, 80.0, 630.0]),
    note_shape("Dip", [-2.4, 16.0, 400.0, 0.0, 100.0]),
];

/// Which of [`NOTE_SHAPES`] the filter has now, if it is one of them.
pub fn note_shape_of(sound: &Sound) -> Option<usize> {
    if value(sound, SHAPE_AMOUNT) == 0.0 {
        return Some(0);
    }
    let now = SHAPED.map(|id| value(sound, id));
    NOTE_SHAPES
        .iter()
        .position(|shape| shape.values == Some(now))
}

pub fn choose_note_shape(sound: &mut Sound, place: usize) {
    match NOTE_SHAPES.get(place).map(|shape| shape.values) {
        Some(Some(values)) => {
            for (id, value) in SHAPED.into_iter().zip(values) {
                set(sound, id, value);
            }
        }
        Some(None) => set(sound, SHAPE_AMOUNT, 0.0),
        None => {}
    }
}

/// Whether there is more than one copy of each wave, which Stereo spread can move apart.
pub fn has_copies(sound: &Sound) -> bool {
    value(sound, COPIES) > 0.0
}

/// Whether two waves are heard that Spread can move apart: Waves 1 and 2, or Waves 3 and 4.
pub fn hears_pair(sound: &Sound) -> bool {
    let waves = listen(sound).waves;
    waves
        .chunks(2)
        .any(|pair| pair.iter().all(|level| *level > 0.0))
}

#[cfg(test)]
mod tests {
    use fq_devices::presets::PRESETS;
    use fq_engine::{
        device::{
            DeviceEvent, EventBuffer, NoteKey, ParameterKind, ProcessConfig, ProcessContext,
            TimedEvent, Transport,
        },
        plan::StereoMut,
    };

    use super::*;

    fn sound(values: &[(ParameterId, f32)]) -> Sound {
        let mut sound = Sound::default();
        for (id, value) in values {
            sound.set_control(ControlId(id.0), Some(*value)).unwrap();
        }
        sound
    }

    fn states(sound: &Sound) -> [State; 4] {
        Panel::ALL.map(|panel| state(panel, sound))
    }

    /// Numbers that look random but are the same each time, from 0 to 1.
    struct Numbers(u32);

    impl Numbers {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / 16_777_216.0
        }
    }

    use State::{Hidden, Off, On};

    /// Goes through every control of the synth, so that one added to a wave later cannot be
    /// left out of Paste.
    #[test]
    fn a_pasted_wave_is_equal_in_every_setting() {
        let of_wave = |wave: usize| -> Vec<_> {
            let states = [WAVE_2_ON, WAVE_3_STATE, WAVE_4_STATE];
            let mine = parameters()
                .into_iter()
                .filter(|p| p.group == WAVE_NAMES[wave] && !states.contains(&p.id));
            mine.collect()
        };
        for from in 0..MOST_WAVES {
            for to in (0..MOST_WAVES).filter(|to| *to != from) {
                let mut sound = sound(&[(WAVE_3_STATE, WAVE_ON), (WAVE_4_STATE, WAVE_ON)]);
                for parameter in of_wave(from) {
                    let value = match &parameter.kind {
                        ParameterKind::Number { min, max, .. } => {
                            if *min == parameter.default_value() {
                                *max
                            } else {
                                *min
                            }
                        }
                        _ => 1.0,
                    };
                    set(&mut sound, parameter.id, value);
                }
                let copy = copy_wave(&sound, from);
                paste_wave(&mut sound, to, copy);
                let (from, to) = (of_wave(from), of_wave(to));
                assert_eq!(from.len(), to.len());
                for (a, b) in from.iter().zip(&to) {
                    assert_eq!(a.name, b.name);
                    assert_eq!(value(&sound, a.id), value(&sound, b.id), "{}", a.name);
                }
            }
        }
    }

    #[test]
    fn a_new_sound_has_only_the_filter() {
        assert_eq!(states(&Sound::default()), [Hidden, On, Hidden, Hidden]);
    }

    #[test]
    fn a_ready_made_sound_shows_what_it_uses() {
        for preset in PRESETS {
            let sound = sound(preset.values);
            let heard = listen(&sound);
            let spreads = value(&sound, SPREAD) != 0.0;
            let slides = [GLIDE, ALWAYS_GLIDE, ONE_NOTE].map(|id| !is_default(&sound, id));
            let when = |shows| if shows { On } else { Hidden };
            let slide = match slides {
                [.., true] => On,
                [false, false, _] => Hidden,
                _ => Off,
            };
            let filter = when(preset.name != "Plain waves");
            // Some move in other ways than vibrato.
            let moves = [PULSE_SWEEP, SWOOP, VIBRATO_AFTER].map(|id| !is_default(&sound, id));
            let movement = when(heard.vibrato > 0.0 || moves.contains(&true));
            let expected = [movement, filter, when(spreads), slide];
            assert_eq!(states(&sound), expected, "{}", preset.name);
        }
    }

    #[test]
    fn a_control_that_differs_shows_its_panel() {
        for parameter in parameters() {
            let id = parameter.id;
            let other = match parameter.kind {
                ParameterKind::Number { max, default, .. } if max != default => max,
                ParameterKind::Number { min, .. } => min,
                _ => 1.0 - parameter.default_value().min(1.0),
            };
            let found = states(&sound(&[(id, other)]));
            let mut expected = [Hidden, On, Hidden, Hidden];
            match id {
                MOVEMENT | VIBRATO | MOVEMENT_PANEL | PULSE_SWEEP | SWOOP | VIBRATO_AFTER => {
                    expected[0] = On;
                }
                THICKNESS | WIDTH | SPREAD | SPREAD_PANEL | COPIES | APART => expected[2] = On,
                ONE_NOTE => expected[3] = On,
                // It was never heard, so it is off.
                GLIDE | ALWAYS_GLIDE | SLIDE_PANEL => expected[3] = Off,
                _ => {}
            }
            assert_eq!(found, expected, "{}", parameter.name);
        }
        let sweep = sound(&[(WOBBLE, 2.0), (LFO_SPEED, 0.2)]);
        assert_eq!(state(Panel::Movement, &sweep), Hidden);
    }

    #[test]
    fn a_panel_can_be_added_turned_off_and_removed() {
        for panel in Panel::ALL {
            let mut now = Sound::default();
            remove(&mut now, panel);
            let without = now.clone();
            assert_eq!(state(panel, &now), Hidden);
            add(&mut now, panel);
            let added = now.clone();
            assert_eq!(state(panel, &now), On);
            add(&mut now, panel);
            assert_eq!(now, added, "it is there already");
            switch(&mut now, panel);
            assert_eq!(state(panel, &now), Off);
            switch(&mut now, panel);
            assert_eq!(now, added);
            switch(&mut now, panel);
            remove(&mut now, panel);
            assert_eq!(now, without);
        }
        let mut now = sound(&[(FILTER_PANEL, PANEL_REMOVED)]);
        for (panel, id, expected) in [
            (Panel::Movement, VIBRATO, 15.0),
            (Panel::Filter, CUTOFF, 2_500.0),
            (Panel::Spread, SPREAD, 60.0),
            (Panel::Slide, ONE_NOTE, 1.0),
        ] {
            add(&mut now, panel);
            assert_eq!(value(&now, id), expected);
        }
        assert_eq!(states(&now), [On; 4]);
    }

    #[test]
    fn a_new_panel_is_for_both_waves() {
        for (panel, id) in [
            (Panel::Movement, MOVEMENT_WAVES),
            (Panel::Filter, FILTER_WAVES),
        ] {
            let mut now = Sound::default();
            add(&mut now, panel);
            assert_eq!(only_wave(panel, &now), None);
            for (choice, wave) in [(ONLY_WAVE_1, 0), (ONLY_WAVE_2, 1)] {
                turn(&mut now, id, choice);
                assert_eq!(only_wave(panel, &now), Some(wave));
                let chosen = now.clone();
                turn(&mut now, WAVE_2_ON, 0.0);
                assert_eq!(only_wave(panel, &now), None);
                turn(&mut now, WAVE_2_ON, 1.0);
                assert_eq!(now, chosen, "the choice waited");
            }
            remove(&mut now, panel);
            add(&mut now, panel);
            assert_eq!(only_wave(panel, &now), None);
        }
    }

    fn choices(sound: &Sound) -> [f32; 2] {
        [MOVEMENT_WAVES, FILTER_WAVES].map(|id| value(sound, id))
    }

    #[test]
    fn waves_are_added_in_order_and_others_keep_their_places() {
        let start = sound(&[(WAVE_1, 1.0), (LEVEL_2, -9.0)]);
        let mut now = start.clone();
        add_wave(&mut now);
        assert_eq!(waves_there(&now), [true, true, true, false]);
        assert_eq!(now.controls().count(), start.controls().count() + 1);
        let three = now.clone();
        turn(&mut now, LEVEL_3, -20.0);
        add_wave(&mut now);
        assert_eq!(waves_there(&now), [true; 4]);
        turn(&mut now, WAVE_4, 3.0);
        let four = now.clone();
        add_wave(&mut now);
        assert_eq!(now, four, "there is no room for a fifth");
        // Waves 1, 2 and 4.
        remove_wave(&mut now, 2);
        assert_eq!(waves_there(&now), [true, true, false, true]);
        assert_eq!(value(&now, WAVE_4), 3.0);
        assert!(is_default(&now, LEVEL_3));
        add_wave(&mut now);
        assert_eq!(waves_there(&now), [true; 4]);
        assert!(is_default(&now, LEVEL_3), "it starts again");
        remove_wave(&mut now, 3);
        assert_eq!(now, three);
        remove_wave(&mut now, 2);
        assert_eq!(now, start);
        for wave in [0, 1, 2] {
            remove_wave(&mut now, wave);
        }
        assert_eq!(now, start, "the first two stay");
    }

    #[test]
    fn any_wave_but_the_first_can_be_off() {
        let mut now = sound(&[]);
        add_wave(&mut now);
        add_wave(&mut now);
        turn(&mut now, LEVEL_4, -3.0);
        let all_on = now.clone();
        for wave in 0..MOST_WAVES {
            switch_wave(&mut now, wave);
            let off = if wave == 0 { On } else { Off };
            assert_eq!(wave_state(wave, &now), off);
            assert_eq!(listen(&now).waves[wave] > 0.0, wave == 0);
            switch_wave(&mut now, wave);
            assert_eq!(now, all_on);
        }
        let mut now = Sound::default();
        switch_wave(&mut now, 2);
        assert_eq!(now, Sound::default(), "it is not there");
    }

    #[test]
    fn a_panel_is_for_any_of_more_than_two_waves() {
        let panel = Panel::Filter;
        let mut now = Sound::default();
        add_wave(&mut now);
        add_wave(&mut now);
        // Each press, and the choice after it. Each wave has a number that is twice the last.
        for (wave, expected) in [
            (Some(1), 2.0),
            (Some(2), 6.0),
            (Some(2), 2.0),
            (Some(1), 2.0),
            (Some(3), 10.0),
            (Some(1), 8.0),
            (Some(0), 9.0),
            (Some(1), 11.0),
            (Some(2), 0.0),
            (Some(0), 1.0),
            (None, 0.0),
        ] {
            press_wave(&mut now, panel, wave);
            assert_eq!(value(&now, FILTER_WAVES), expected, "{wave:?}");
        }
        // One that is off still counts.
        switch_wave(&mut now, 1);
        press_wave(&mut now, panel, Some(1));
        assert_eq!(chosen_waves(panel, &now), Some([false, true, false, false]));
    }

    #[test]
    fn every_wave_that_is_there_is_every_wave() {
        let mut now = Sound::default();
        add_wave(&mut now);
        for wave in [0, 1, 2] {
            press_wave(&mut now, Panel::Movement, Some(wave));
        }
        assert_eq!(choices(&now), [EVERY_WAVE; 2]);
        add_wave(&mut now);
        assert_eq!(
            chosen_waves(Panel::Movement, &now),
            None,
            "also a later one"
        );
    }

    #[test]
    fn a_wave_that_goes_leaves_both_choices() {
        for (before, wave, after) in [
            // Only that wave, so nothing would be left.
            (4.0, 2, 0.0),
            (8.0, 2, 8.0),
            (14.0, 2, 10.0),
            // The others are every wave that is left.
            (7.0, 3, 0.0),
            (11.0, 2, 0.0),
            (0.0, 2, 0.0),
            (3.0, 3, 3.0),
        ] {
            let mut now = sound(&[
                (WAVE_3_STATE, WAVE_ON),
                (WAVE_4_STATE, WAVE_OFF),
                (MOVEMENT_WAVES, before),
                (FILTER_WAVES, before),
            ]);
            remove_wave(&mut now, wave);
            assert_eq!(choices(&now), [after; 2], "{before} without {wave}");
        }
    }

    #[test]
    fn spread_needs_a_pair() {
        for (values, expected) in [
            (&[][..], true),
            (&[(WAVE_2_ON, 0.0)], false),
            (&[(WAVE_2_ON, 0.0), (WAVE_3_STATE, WAVE_ON)], false),
            (
                &[
                    (WAVE_2_ON, 0.0),
                    (WAVE_3_STATE, WAVE_ON),
                    (WAVE_4_STATE, WAVE_ON),
                ],
                true,
            ),
        ] {
            assert_eq!(hears_pair(&sound(values)), expected, "{values:?}");
        }
    }

    #[test]
    fn a_panel_stays_while_it_is_used() {
        for (id, panel) in [
            (VIBRATO, Panel::Movement),
            (SPREAD, Panel::Spread),
            (GLIDE, Panel::Slide),
        ] {
            let before = sound(&[(id, 20.0)]);
            let mut after = before.clone();
            turn(&mut after, id, parameter(id).default_value());
            assert_eq!(state(panel, &after), Hidden);
            keep(&before, &mut after);
            assert_ne!(state(panel, &after), Hidden);
        }
        // Slide has nothing but its own switch.
        let mut now = sound(&[(ONE_NOTE, 1.0)]);
        switch(&mut now, Panel::Slide);
        assert_eq!(state(Panel::Slide, &now), Off);
    }

    #[test]
    fn a_sweep_goes_on_without_movement() {
        for dial in [0.0, 40.0] {
            let mut now = sound(&[
                (VIBRATO, 20.0),
                (WOBBLE, 1.0),
                (LFO_SPEED, 0.5),
                (LFO_WAVE, 2.0),
                (MOVEMENT, dial),
            ]);
            let before = listen(&now).sweep;
            remove(&mut now, Panel::Movement);
            assert_eq!(listen(&now).sweep, before);
            assert_eq!(listen(&now).vibrato, 0.0);
            assert_eq!(value(&now, SWEEP_WAVE), 3.0);
            assert_eq!(value(&now, SWEEP_SPEED), 0.5);
            assert_eq!(states(&now), [Hidden, On, Hidden, Hidden]);
        }
    }

    #[test]
    fn removing_the_filter_leaves_the_vibrato() {
        let mut now = sound(&[(VIBRATO, 20.0), (LFO_SPEED, 2.0), (MOVEMENT, 50.0)]);
        let before = listen(&now).vibrato;
        remove(&mut now, Panel::Filter);
        assert_eq!(listen(&now).vibrato, before);
        assert_eq!(value(&now, LFO_SPEED), 2.0);
        assert_eq!(states(&now), [On, Hidden, Hidden, Hidden]);
        let mut now = sound(&[(WOBBLE, 1.0), (LFO_SPEED, 2.0)]);
        remove(&mut now, Panel::Filter);
        assert_eq!(now, sound(&[(FILTER_PANEL, PANEL_REMOVED)]));
    }

    #[test]
    fn choosing_a_sweep_makes_it_heard() {
        let mut now = Sound::default();
        turn(&mut now, SWEEP_WAVE, 2.0);
        assert_eq!(listen(&now).sweep, 1.2);
        turn(&mut now, WOBBLE, 2.0);
        turn(&mut now, SWEEP_WAVE, 4.0);
        assert_eq!(listen(&now).sweep, 2.0);
    }

    #[test]
    fn a_choice_of_each_note_is_found_again() {
        for place in (0..NOTE_SHAPES.len()).rev() {
            let mut now = Sound::default();
            assert_eq!(note_shape_of(&now), None);
            choose_note_shape(&mut now, place);
            assert_eq!(note_shape_of(&now), Some(place));
        }
        let mut now = sound(&[(FILTER_DECAY, 90.0)]);
        choose_note_shape(&mut now, 0);
        assert_eq!(value(&now, FILTER_DECAY), 90.0);
    }

    /// A held chord.
    fn samples(sound: &Sound) -> Vec<f32> {
        let mut synth = Synth::new();
        synth.prepare(&ProcessConfig {
            sample_rate: 48_000.0,
            max_frames: 256,
        });
        let controls = sound
            .controls()
            .map(|(id, value)| DeviceEvent::SetParameter {
                id: ParameterId(id.0),
                value,
            });
        let notes = [48, 64].map(|pitch| DeviceEvent::NoteOn {
            key: NoteKey(pitch.into()),
            pitch,
            velocity: 90,
        });
        let events = controls.chain(notes);
        let events: Vec<_> = events.map(|event| TimedEvent { frame: 0, event }).collect();
        let mut all = Vec::new();
        for block in 0..24 {
            let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
            synth.process(ProcessContext {
                inputs: &[],
                output: StereoMut {
                    left: &mut left,
                    right: &mut right,
                },
                events: if block == 0 { &events } else { &[] },
                sent: &mut EventBuffer::new(16),
                transport: Transport {
                    playing: false,
                    bpm: 120.0,
                    position: 0.0,
                },
            });
            all.extend(left.into_iter().chain(right));
        }
        all
    }

    fn close(a: &Sound, b: &Sound) -> bool {
        let pairs = samples(a).into_iter().zip(samples(b));
        pairs.fold(0.0_f32, |most, (a, b)| most.max((a - b).abs())) < 2e-4
    }

    #[test]
    fn a_new_widget_takes_over_from_the_old_dials() {
        let mut numbers = Numbers(7);
        for round in 0..40 {
            let mut random = |from: f32, to: f32| from + (to - from) * numbers.next();
            let old = sound(&[
                (BRIGHTNESS, random(-60.0, 60.0)),
                (SOFTNESS, random(-60.0, 60.0)),
                (MOVEMENT, random(-100.0, 100.0)),
                (VIBRATO, random(0.0, 100.0)),
                (WOBBLE, random(0.0, 2.0)),
                (CUTOFF, random(300.0, 1_500.0)),
                (LFO_SPEED, random(0.2, 9.0)),
                (LFO_WAVE, (round % 4) as f32),
            ]);
            let shown = view(&old);
            for id in [CUTOFF, VIBRATO, WOBBLE, SWEEP_SPEED, SWEEP_WAVE] {
                // To what it shows already, so nothing may change.
                let mut now = old.clone();
                turn(&mut now, id, value(&shown, id));
                assert!(close(&old, &now), "{id:?} in round {round}");
                // The widgets then show the same.
                for other in parameters() {
                    let [a, b] = [&shown, &view(&now)].map(|s| value(s, other.id));
                    assert!((a - b).abs() <= 1e-4 * a.abs(), "{}", other.name);
                }
                // To something else, which changes only that.
                let mut now = old.clone();
                turn(&mut now, id, value(&shown, id) * 0.5 + 0.1);
                for other in parameters().iter().filter(|p| p.id != id) {
                    let [a, b] = [&shown, &view(&now)].map(|s| value(s, other.id));
                    assert!((a - b).abs() <= 1e-4 * a.abs(), "{}", other.name);
                }
            }
        }
    }

    #[test]
    fn softness_leaves_the_whole_range_of_the_cutoff() {
        for softness in [-100.0, -30.0, 0.0, 30.0, 100.0] {
            let old = sound(&[(CUTOFF, 10_000.0), (BRIGHTNESS, 50.0), (SOFTNESS, softness)]);
            for to in [20.0, 30.0, 1_000.0, 15_000.0, 20_000.0] {
                let mut now = old.clone();
                turn(&mut now, CUTOFF, to);
                let shown = value(&view(&now), CUTOFF);
                assert!((shown - to).abs() < 1e-3 * to, "{softness}: {to}, {shown}");
            }
        }
    }

    #[test]
    fn the_view_of_a_ready_made_sound_is_the_sound() {
        for preset in PRESETS {
            let sound = sound(preset.values);
            let view = view(&sound);
            for (id, expected) in preset.values.iter().filter(|(id, _)| *id != SWEEP_WAVE) {
                assert_eq!(value(&view, *id), *expected, "{}", preset.name);
            }
            assert!(close(&sound, &view), "{}", preset.name);
        }
    }

    #[test]
    fn a_control_goes_back_to_the_ready_made_sound() {
        for preset in PRESETS {
            let start = sound(preset.values);
            for id in [CUTOFF, WOBBLE, SWEEP_SPEED, VIBRATO, RESONANCE] {
                let mut now = start.clone();
                turn(&mut now, id, 3.0);
                put_back(&mut now, id, |id| value(&start, id));
                assert!(
                    commands(&now, &start, DeviceId::new(0)).is_empty(),
                    "{}, {id:?}",
                    preset.name
                );
            }
        }
    }
}
