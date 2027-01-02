//! Makes the sound of one drum.
//!
//! Every drum has the same parts, and a [`Recipe`] says how to set them. Up to two
//! falling tones are added to noise, which can include a metallic ring and goes
//! through filters. The sum can then be squashed a little, for warmth. A [`Shape`]
//! changes that recipe for one hit.
//!
//! Attack, Tone and Dirt change each drum differently, and could make cymbals and percussion
//! louder than the kick. A [`Ceiling`] holds those down.
//!
//! The recipes are original, and released under CC0 1.0.

use std::array;
use std::f32::consts::TAU;

use fq_dsp::envelope::{Envelope, EnvelopeSettings};
use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::noise::Noise;
use fq_dsp::oscillator::{Oscillator, Waveform};

use crate::level::from_db;
use crate::percussion::{Kind, Percussion, without_tiny};

/// How long an old sound takes to fade when the drum is hit again.
const HIT_FADE_SECONDS: f32 = 0.003;
const CUT_FADE_SECONDS: f32 = 0.005;

/// The lowest level, which is silent, and the highest, in dB.
pub(crate) const LEVEL: (f32, f32) = (-60.0, 6.0);
/// The lowest and highest pitch, in semitones.
pub(crate) const PITCH: (f32, f32) = (-12.0, 12.0);
/// The shortest and longest length. 1 is the drum's own.
pub(crate) const LENGTH: (f32, f32) = (0.25, 4.0);

/// The lowest and highest attack, tone and own control.
const BOTH_WAYS: (f32, f32) = (-1.0, 1.0);
const DIRT: (f32, f32) = (0.0, 1.0);

/// How much quieter the softest hit is, in dB.
const TOUCH_DB: f32 = 24.0;

/// How many times harder the most dirt squashes.
const MOST_DIRT: f32 = 8.0;
/// With the hardest attack, how much louder the start is than the rest, and how much
/// quieter that rest is than usual, in dB.
const HARD_DB: (f32, f32) = (9.0, 4.0);
/// How much quieter the softest attack starts, in dB.
const SOFT_DB: f32 = 30.0;
/// How far the brightest tone moves the high and the low part apart, each way, in dB.
const BRIGHT_DB: f32 = 6.0;
/// How much quieter the high part is with the darkest tone, in dB.
const DARK_DB: f32 = 24.0;
/// Kick and tom have little but their low tone, so Tone also changes their click by this
/// much each way, in dB.
const CLICK_DB: f32 = 12.0;
/// Tone never moves a high-pass filter above this, or nothing would be left.
const HIGHEST_PASS: f32 = 14_000.0;
/// How much quieter the drum or its wires get, and how much louder the other, in dB.
const WIRES_DB: (f32, f32) = (24.0, 3.0);
/// How many times further apart the hands of the widest clap are.
const MOST_SPREAD: f32 = 2.5;
/// How much louder the metal gets, to make up for the noise that goes, in dB.
const METAL_DB: f32 = 8.0;

/// A kick starts with a click, and its low tone is loudest later. So a [`Ceiling`] works out the
/// start exactly, for this many seconds. The low tone needs far fewer samples: this many, which
/// are its first 20 ms, at this rate. Few are best, because a hit has to wait for them.
const CLICK_SECONDS: f32 = 0.003;
const LOW_SAMPLES: usize = 240;
const LOW_RATE: f32 = 12_000.0;
/// At so low a rate, the tone can seem a tiny bit louder than it is. This makes up for that.
const LOW_MARGIN_DB: f32 = 0.1;
/// Rounding must not put a drum above the click either.
const CLICK_MARGIN_DB: f32 = 0.001;
/// How long a sound that was held down takes to come most of the way back up.
const LET_GO_SECONDS: f32 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrumKind {
    Kick,
    Snare,
    Clap,
    ClosedHat,
    OpenHat,
    Tom,
    Rim,
    Shaker,
    Cowbell,
    Crash,
    Ride,
    HandDrum,
}

/// Values that are not finite count as the default, and the rest are limited to what
/// the drum kit's controls allow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// From 0, which is silent, to 127.
    pub velocity: u8,
    pub level_db: f32,
    pub semitones: f32,
    /// 1 is the drum's own length.
    pub length: f32,
    pub shape: Shape,
}

/// How a hit differs from the drum's own sound. The default changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    /// From -1, which starts softly, to 1, which hits hard.
    pub attack: f32,
    /// From -1, which is dark, to 1, which is bright.
    pub tone: f32,
    /// From 0 to 1.
    pub dirt: f32,
    /// From -1 to 1. [`DrumKind::own_name`] says what it is.
    pub own: f32,
}

impl Shape {
    fn limited(self) -> Self {
        Self {
            attack: limited(self.attack, BOTH_WAYS, 0.0),
            tone: limited(self.tone, BOTH_WAYS, 0.0),
            dirt: limited(self.dirt, DIRT, 0.0),
            own: limited(self.own, BOTH_WAYS, 0.0),
        }
    }
}

/// A time in seconds.
#[derive(Clone, Copy)]
enum Time {
    /// Follows the Length control.
    Long(f32),
    Fixed(f32),
}

impl Time {
    fn seconds(self, length: f32) -> f32 {
        match self {
            Self::Long(seconds) => seconds * length,
            Self::Fixed(seconds) => seconds,
        }
    }
}

/// A sine that starts too high, and quickly falls to its own pitch.
#[derive(Clone, Copy)]
struct ToneRecipe {
    level: f32,
    hertz: f32,
    /// How many octaves higher it starts, and how many seconds it takes to come down.
    drop: (f32, f32),
    fall: Time,
}

/// The volume of the noise starts here, and falls to nothing.
#[derive(Clone, Copy)]
struct Burst {
    /// In seconds after the hit.
    start: f32,
    level: f32,
    fall: Time,
}

/// The control that only some drums have.
#[derive(Clone, Copy, PartialEq)]
enum Own {
    /// How far the pitch falls at the start.
    Drop,
    /// More of the drum, or more of the wires.
    Wires,
    /// How far apart the hands are.
    Spread,
    /// More noise, or more metal.
    Metal,
    /// Something that [`Percussion`] does, with its name and help.
    Other(&'static str, &'static str),
}

struct Recipe {
    own: Own,
    /// Makes the sound in place of the tones and the noise below.
    percussion: Option<Kind>,
    /// How many seconds the change that Attack makes takes to pass.
    attack: f32,
    /// Where Tone splits the sound, in hertz. Without this, Tone moves the filters.
    split: Option<f32>,
    /// How loud the sound is before it is squashed, about.
    peak: f32,
    /// How much quieter the most dirt makes it, in dB, because it also gets denser.
    back: f32,
    tones: &'static [ToneRecipe],
    noise: f32,
    /// How much metallic ring to mix with the noise.
    metal: f32,
    /// Each has a cutoff in hertz and a `q`.
    filters: &'static [(FilterMode, f32, f32)],
    /// The loudest one counts at each moment, and not their sum.
    bursts: &'static [Burst],
    /// How much to squash the sum. 0 leaves it alone.
    drive: f32,
    /// Sets how loud the drum is next to the others.
    gain: f32,
}

const FLAT: f32 = 0.707;

/// Notes with no simple relation to each other, which sound like metal together.
const METAL_HERTZ: [f32; 6] = [317.0, 431.0, 563.0, 689.0, 877.0, 1_123.0];

const HAT_FILTERS: &[(FilterMode, f32, f32)] = &[
    (FilterMode::HighPass, 6_000.0, FLAT),
    (FilterMode::HighPass, 6_000.0, FLAT),
    (FilterMode::LowPass, 10_000.0, FLAT),
];

static KICK: Recipe = Recipe {
    own: Own::Drop,
    percussion: None,
    attack: 0.03,
    split: Some(250.0),
    peak: 1.0,
    back: 4.0,
    tones: &[ToneRecipe {
        level: 1.0,
        hertz: 48.0,
        drop: (2.2, 0.075),
        fall: Time::Long(0.38),
    }],
    noise: 0.35,
    metal: 0.0,
    filters: &[(FilterMode::LowPass, 3_500.0, FLAT)],
    bursts: &[Burst {
        start: 0.0,
        level: 1.0,
        fall: Time::Fixed(0.006),
    }],
    drive: 1.6,
    gain: 0.322,
};

static SNARE: Recipe = Recipe {
    own: Own::Wires,
    percussion: None,
    attack: 0.025,
    split: Some(1_500.0),
    peak: 1.0,
    back: 5.0,
    tones: &[
        ToneRecipe {
            level: 0.6,
            hertz: 182.0,
            drop: (0.6, 0.03),
            fall: Time::Long(0.13),
        },
        ToneRecipe {
            level: 0.3,
            hertz: 331.0,
            drop: (0.4, 0.03),
            fall: Time::Long(0.08),
        },
    ],
    noise: 0.9,
    metal: 0.0,
    filters: &[
        (FilterMode::HighPass, 1_400.0, FLAT),
        (FilterMode::LowPass, 9_000.0, FLAT),
    ],
    bursts: &[Burst {
        start: 0.0,
        level: 1.0,
        fall: Time::Long(0.21),
    }],
    drive: 1.3,
    gain: 0.226,
};

/// Several hands, which never land together.
static CLAP: Recipe = Recipe {
    own: Own::Spread,
    percussion: None,
    attack: 0.045,
    split: None,
    peak: 0.5,
    back: 6.0,
    tones: &[],
    noise: 1.0,
    metal: 0.0,
    filters: &[
        (FilterMode::BandPass, 1_250.0, 1.4),
        (FilterMode::HighPass, 600.0, FLAT),
    ],
    bursts: &[
        Burst {
            start: 0.0,
            level: 1.0,
            fall: Time::Fixed(0.012),
        },
        Burst {
            start: 0.011,
            level: 1.0,
            fall: Time::Fixed(0.012),
        },
        Burst {
            start: 0.021,
            level: 1.0,
            fall: Time::Fixed(0.012),
        },
        Burst {
            start: 0.033,
            level: 0.85,
            fall: Time::Long(0.2),
        },
    ],
    drive: 0.0,
    gain: 0.445,
};

static CLOSED_HAT: Recipe = Recipe {
    own: Own::Metal,
    percussion: None,
    attack: 0.012,
    split: None,
    peak: 0.35,
    back: 6.0,
    tones: &[],
    noise: 0.5,
    metal: 0.75,
    filters: HAT_FILTERS,
    bursts: &[Burst {
        start: 0.0,
        level: 1.0,
        fall: Time::Long(0.055),
    }],
    drive: 0.0,
    gain: 0.358,
};

static OPEN_HAT: Recipe = Recipe {
    own: Own::Metal,
    percussion: None,
    attack: 0.012,
    split: None,
    peak: 0.35,
    back: 6.0,
    tones: &[],
    noise: 0.5,
    metal: 0.75,
    filters: HAT_FILTERS,
    bursts: &[Burst {
        start: 0.0,
        level: 1.0,
        fall: Time::Long(0.38),
    }],
    drive: 0.0,
    gain: 0.246,
};

static TOM: Recipe = Recipe {
    own: Own::Drop,
    percussion: None,
    attack: 0.035,
    split: Some(250.0),
    peak: 1.0,
    back: 4.0,
    tones: &[ToneRecipe {
        level: 1.0,
        hertz: 104.0,
        drop: (0.75, 0.11),
        fall: Time::Long(0.34),
    }],
    noise: 0.12,
    metal: 0.0,
    filters: &[(FilterMode::LowPass, 2_500.0, FLAT)],
    bursts: &[Burst {
        start: 0.0,
        level: 1.0,
        fall: Time::Fixed(0.03),
    }],
    drive: 1.2,
    gain: 0.251,
};

/// What every [`Percussion`] starts from.
const PERCUSSION: Recipe = Recipe {
    own: Own::Drop,
    percussion: None,
    attack: 0.03,
    split: None,
    peak: 1.0,
    back: 5.0,
    tones: &[],
    noise: 0.0,
    metal: 0.0,
    filters: &[],
    bursts: &[],
    drive: 0.0,
    gain: 1.0,
};

static RIM: Recipe = Recipe {
    own: Own::Other("Metal", "Wood, to metal."),
    percussion: Some(Kind::Rim),
    attack: 0.012,
    split: Some(1500.0),
    peak: 2.0,
    gain: 0.073,
    ..PERCUSSION
};

static SHAKER: Recipe = Recipe {
    own: Own::Other("Grains", "A tick of a few grains, to a long rattle."),
    percussion: Some(Kind::Shaker),
    attack: 0.02,
    split: Some(6000.0),
    peak: 0.35,
    gain: 0.24,
    ..PERCUSSION
};

static COWBELL: Recipe = Recipe {
    own: Own::Other("Apart", "Its two tones close together, to far apart."),
    percussion: Some(Kind::Cowbell),
    attack: 0.02,
    split: Some(1500.0),
    peak: 1.8,
    gain: 0.067,
    ..PERCUSSION
};

static CRASH: Recipe = Recipe {
    own: Own::Other("Metal", "A soft wash, to ringing metal."),
    percussion: Some(Kind::Crash),
    attack: 0.05,
    split: Some(4000.0),
    peak: 2.5,
    gain: 0.062,
    ..PERCUSSION
};

static RIDE: Recipe = Recipe {
    own: Own::Other("Bell", "Less of its bell, to more."),
    percussion: Some(Kind::Ride),
    attack: 0.03,
    split: Some(3500.0),
    peak: 1.8,
    gain: 0.061,
    ..PERCUSSION
};

static HAND_DRUM: Recipe = Recipe {
    own: Own::Other("Middle", "Hit at the edge, to hit in the middle."),
    percussion: Some(Kind::HandDrum),
    attack: 0.03,
    split: Some(450.0),
    peak: 1.8,
    gain: 0.1275,
    ..PERCUSSION
};

impl DrumKind {
    fn recipe(self) -> &'static Recipe {
        match self {
            Self::Kick => &KICK,
            Self::Snare => &SNARE,
            Self::Clap => &CLAP,
            Self::ClosedHat => &CLOSED_HAT,
            Self::OpenHat => &OPEN_HAT,
            Self::Tom => &TOM,
            Self::Rim => &RIM,
            Self::Shaker => &SHAKER,
            Self::Cowbell => &COWBELL,
            Self::Crash => &CRASH,
            Self::Ride => &RIDE,
            Self::HandDrum => &HAND_DRUM,
        }
    }

    /// What [`Shape::own`] is called for this drum.
    pub fn own_name(self) -> &'static str {
        match self.recipe().own {
            Own::Drop => "Drop",
            Own::Wires => "Wires",
            Own::Spread => "Spread",
            Own::Metal => "Metal",
            Own::Other(name, _) => name,
        }
    }

    /// What it does, for people.
    pub(crate) fn own_help(self) -> &'static str {
        match self.recipe().own {
            Own::Drop => "How far the pitch falls at the start.",
            Own::Wires => "More of the drum, to more of the wires.",
            Own::Spread => "Hands close together, to far apart.",
            Own::Metal => "Soft noise, to ringing metal.",
            Own::Other(_, help) => help,
        }
    }
}

/// Makes the sound of one drum. The drum rack will put one on each pad.
pub struct Drum {
    /// Room for the new sound, and an old one that fades out.
    sounds: [Sound; 2],
    /// Which of them is the new one.
    newest: usize,
    /// Only cymbals and percussion have one.
    ceiling: Option<Box<Ceiling>>,
    recipe: &'static Recipe,
    rate: f32,
}

impl Drum {
    /// May allocate.
    ///
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(kind: DrumKind, sample_rate: f32) -> Self {
        let recipe = kind.recipe();
        // Any numbers do, as long as they differ, so that drums do not share their noise.
        let seed = kind as u32 + 1;
        Self {
            sounds: array::from_fn(|_| Sound::new(recipe, seed, sample_rate)),
            newest: 0,
            ceiling: recipe
                .percussion
                .map(|_| Box::new(Ceiling::new(sample_rate))),
            recipe,
            rate: sample_rate,
        }
    }

    /// Starts the drum. If it is still ringing, the old sound fades out over 3 ms.
    pub fn hit(&mut self, hit: Hit) {
        let old = &mut self.sounds[self.newest];
        if old.has_sounded {
            old.fade_out(samples(HIT_FADE_SECONDS, self.rate));
            self.newest = 1 - self.newest;
        }
        let top = match &mut self.ceiling {
            Some(ceiling) => ceiling.over(hit) / self.recipe.gain,
            None => f32::INFINITY,
        };
        self.sounds[self.newest].start(self.recipe, hit, top);
    }

    /// Fades out over 5 ms.
    pub fn cut(&mut self) {
        let fade = samples(CUT_FADE_SECONDS, self.rate);
        self.sounds[self.newest].fade_out(fade);
    }

    /// Adds its sound to what is there. Real-time safe.
    pub fn add_to(&mut self, output: &mut [f32]) {
        for sound in &mut self.sounds {
            sound.add_to(self.recipe, output);
        }
    }

    /// Samples until it is silent. 0 if it is.
    pub fn remaining(&self) -> u64 {
        self.sounds[0].remaining.max(self.sounds[1].remaining)
    }

    pub fn reset(&mut self) {
        for sound in &mut self.sounds {
            sound.remaining = 0;
            sound.has_sounded = false;
        }
    }

    /// How many samples a hit lasts at this length, with this [`Shape::own`].
    pub(crate) fn lasts(&self, length: f32, own: f32) -> u64 {
        self.recipe
            .lasts(length, own, self.recipe.spread(own), self.rate)
    }
}

impl Recipe {
    /// How many times later each burst starts.
    fn spread(&self, own: f32) -> f32 {
        match self.own {
            Own::Spread => MOST_SPREAD.powf(own),
            _ => 1.0,
        }
    }

    fn lasts(&self, length: f32, own: f32, spread: f32, rate: f32) -> u64 {
        if let Some(kind) = self.percussion {
            return samples(kind.lasts(length, own), rate);
        }
        let tones = self.tones.iter();
        let tones = tones.map(|tone| samples(tone.fall.seconds(length), rate));
        let bursts = self.bursts.iter().map(|burst| {
            wait(burst.start * spread, rate) + samples(burst.fall.seconds(length), rate)
        });
        tones.chain(bursts).max().unwrap_or(0)
    }
}

/// Finds how loud a kick with the same dials would be, so that no other drum gets louder.
///
/// It works out the start of that kick without playing it, and only for the first hit after a
/// dial has moved. At 48 kHz that is less work than a hit and its first 128 samples.
struct Ceiling {
    /// As the kick that plays.
    click: Sound,
    click_samples: u64,
    /// The same at [`LOW_RATE`], without its click, which is noise and so different at each rate.
    low: Sound,
    /// The pitch, length and shape of the last kick, and its peak at full level.
    last: Option<((f32, f32, Shape), f32)>,
}

impl Ceiling {
    fn new(rate: f32) -> Self {
        let kick = |rate| Sound::new(&KICK, DrumKind::Kick as u32 + 1, rate);
        Self {
            click: kick(rate),
            click_samples: samples(CLICK_SECONDS, rate),
            low: kick(LOW_RATE),
            last: None,
        }
    }

    /// The loudest that a drum may be for this hit, at full level and velocity. There is no
    /// limit while Attack, Tone and Dirt are where they start, because no drum needs it then.
    fn over(&mut self, hit: Hit) -> f32 {
        // The kick's own control stays in the middle, whatever this drum's does.
        let shape = Shape {
            own: 0.0,
            ..hit.shape.limited()
        };
        if shape == Shape::default() {
            return f32::INFINITY;
        }
        let dials = (
            limited(hit.semitones, PITCH, 0.0),
            limited(hit.length, LENGTH, 1.0),
            shape,
        );
        if let Some((last, peak)) = self.last
            && last == dials
        {
            return peak;
        }
        let (semitones, length, shape) = dials;
        let kick = Hit {
            velocity: 127,
            level_db: 0.0,
            semitones,
            length,
            shape,
        };
        self.click.start(&KICK, kick, f32::INFINITY);
        self.low.start(&KICK, kick, f32::INFINITY);
        self.low.noise_remaining = 0;
        let click = (0..self.click_samples).fold(0.0, |peak: f32, _| {
            peak.max(self.click.next_sample(&KICK).abs())
        });
        let low = (0..LOW_SAMPLES).fold(0.0, |peak: f32, _| {
            peak.max(self.low.next_sample(&KICK).abs())
        });
        let peak = (click * from_db(-CLICK_MARGIN_DB)).max(low * from_db(-LOW_MARGIN_DB));
        self.last = Some((dials, peak));
        peak
    }
}

/// A sound that fades out before its end.
#[derive(Clone, Copy)]
struct Fade {
    /// How loud it was when the fade began.
    from: f32,
    left: u64,
    length: u64,
}

impl Fade {
    fn gain(&self) -> f32 {
        self.from * (self.left as f32 / self.length as f32)
    }
}

/// What the shape of a hit does to its recipe. Worked out once for each hit.
#[derive(Clone, Copy)]
struct Changes {
    /// These multiply the parts of the recipe.
    drop: f32,
    tones: f32,
    noise: f32,
    metal: f32,
    /// How much to squash the sum, and the gain after that. `None` leaves it alone.
    squash: Option<(f32, f32)>,
    attack: f32,
    /// How fast the low part follows the sound, and the gains of the low and high part.
    split: Option<(f32, [f32; 2])>,
}

impl Changes {
    /// `pitch` multiplies every frequency.
    fn new(recipe: &Recipe, shape: Shape, pitch: f32, rate: f32) -> Self {
        let Shape {
            attack,
            tone,
            dirt,
            own,
        } = shape;
        let (mut drop, mut tones, mut noise, mut metal) = (1.0, 1.0, 1.0, 1.0);
        match recipe.own {
            Own::Drop => (drop, noise) = (1.0 + own, from_db(CLICK_DB * tone)),
            Own::Wires => {
                let (quieter, louder) = (-WIRES_DB.0 * own.abs(), WIRES_DB.1 * own.abs());
                let (drum, wires) = if own > 0.0 {
                    (quieter, louder)
                } else {
                    (louder, quieter)
                };
                (tones, noise) = (from_db(drum), from_db(wires));
            }
            Own::Metal if own > 0.0 => (noise, metal) = (1.0 - own, from_db(METAL_DB * own)),
            Own::Metal => metal = 1.0 + own,
            // This changes when the bursts start.
            Own::Spread | Own::Other(..) => {}
        }
        let Recipe { drive, peak, .. } = *recipe;
        let squash = if dirt > 0.0 {
            let more = MOST_DIRT.powf(dirt);
            // Without any drive of its own, the least dirt must change next to nothing.
            let (squash, top) = if drive > 0.0 {
                (drive * more, (drive * peak).tanh())
            } else {
                ((more - 1.0) / (2.0 * peak), peak)
            };
            let gain = top / (squash * peak).tanh() * from_db(-recipe.back * dirt);
            // The least dirt of all can round to none.
            (squash > 0.0 && gain.is_finite()).then_some((squash, gain))
        } else {
            (drive > 0.0).then_some((drive, 1.0))
        };
        let split = recipe.split.filter(|_| tone != 0.0).map(|hertz| {
            let follow = 1.0 - (-TAU * hertz * pitch / rate).exp();
            let gains = if tone > 0.0 {
                [-BRIGHT_DB * tone, BRIGHT_DB * tone]
            } else {
                [0.0, DARK_DB * tone]
            };
            (follow, gains.map(from_db))
        });
        Self {
            drop,
            tones,
            noise,
            metal,
            squash,
            attack,
            split,
        }
    }

    /// The gain of the attack, where `left` falls from 1 to 0.
    fn attack_gain(&self, left: f32) -> f32 {
        from_db(if self.attack > 0.0 {
            self.attack * (HARD_DB.0 * left - HARD_DB.1)
        } else {
            self.attack * SOFT_DB * left
        })
    }
}

/// The most of each part that a recipe uses.
const TONES: usize = 2;
const FILTERS: usize = 3;
const BURSTS: usize = 4;

/// One hit.
struct Sound {
    rate: f32,
    /// 0 when it is silent.
    remaining: u64,
    /// Whether any of it has been heard.
    has_sounded: bool,
    fade: Option<Fade>,
    /// From the recipe, the level and the velocity.
    gain: f32,
    tones: [Tone; TONES],
    noise: Noise,
    /// Noise has the same power at any sample rate. At higher ones, more of it is too
    /// high to hear, so this makes up for that.
    noise_level: f32,
    metal: [Oscillator; METAL_HERTZ.len()],
    filters: [Filter; FILTERS],
    bursts: [(u64, Envelope); BURSTS],
    /// Samples until the noise ends.
    noise_remaining: u64,
    changes: Changes,
    /// Falls while the attack passes.
    attack: Envelope,
    /// The gain of the attack once it has passed.
    after_attack: f32,
    /// The part of the sound below the split.
    low: f32,
    /// The loudest it may be, before `gain`.
    top: f32,
    /// What holds it under `top`. This is 1 until it would be too loud.
    held: f32,
    /// How much of the way back up is left after each sample.
    let_go: f32,
    percussion: Option<Box<Percussion>>,
}

struct Tone {
    wave: Oscillator,
    /// At the end of its drop.
    hertz: f32,
    drop: Envelope,
    volume: Envelope,
}

impl Sound {
    fn new(recipe: &Recipe, seed: u32, rate: f32) -> Self {
        let mut filters = array::from_fn(|_| Filter::new(rate));
        for (filter, (mode, ..)) in filters.iter_mut().zip(recipe.filters) {
            filter.set_mode(*mode);
        }
        Self {
            rate,
            remaining: 0,
            has_sounded: false,
            fade: None,
            gain: 0.0,
            tones: array::from_fn(|_| Tone {
                wave: Oscillator::new(rate),
                hertz: 0.0,
                drop: Envelope::new(rate),
                volume: Envelope::new(rate),
            }),
            noise: Noise::new(seed),
            noise_level: recipe.noise * (rate / 48_000.0).sqrt(),
            metal: array::from_fn(|_| {
                let mut wave = Oscillator::new(rate);
                wave.set_waveform(Waveform::Square);
                wave
            }),
            filters,
            bursts: array::from_fn(|_| (0, Envelope::new(rate))),
            noise_remaining: 0,
            changes: Changes::new(recipe, Shape::default(), 1.0, rate),
            attack: Envelope::new(rate),
            after_attack: 1.0,
            low: 0.0,
            top: f32::INFINITY,
            held: 1.0,
            let_go: (-1.0 / (LET_GO_SECONDS * rate)).exp(),
            percussion: recipe
                .percussion
                .map(|kind| Box::new(Percussion::new(kind, seed, rate))),
        }
    }

    /// Everything starts from the beginning, so the same hit always sounds the same.
    /// `top` is the loudest it may be, before the gain of its recipe, level and velocity.
    fn start(&mut self, recipe: &Recipe, hit: Hit, top: f32) {
        let level = limited(hit.level_db, LEVEL, 0.0);
        let length = limited(hit.length, LENGTH, 1.0);
        let pitch = (limited(hit.semitones, PITCH, 0.0) / 12.0).exp2();
        let shape = hit.shape.limited();
        self.has_sounded = false;
        self.fade = None;
        if hit.velocity == 0 || level <= LEVEL.0 {
            self.remaining = 0;
            return;
        }
        let spread = recipe.spread(shape.own);
        self.remaining = recipe.lasts(length, shape.own, spread, self.rate);
        let softer = 1.0 - f32::from(hit.velocity.min(127)) / 127.0;
        self.gain = recipe.gain * from_db(level - TOUCH_DB * softer);

        for (tone, recipe) in self.tones.iter_mut().zip(recipe.tones) {
            tone.wave.reset(0.0);
            tone.hertz = recipe.hertz * pitch;
            fall(&mut tone.drop, recipe.drop.1);
            fall(&mut tone.volume, recipe.fall.seconds(length));
        }
        self.changes = Changes::new(recipe, shape, pitch, self.rate);
        fall(&mut self.attack, recipe.attack);
        self.after_attack = self.changes.attack_gain(0.0);
        self.low = 0.0;
        (self.top, self.held) = (top, 1.0);
        if let Some(percussion) = &mut self.percussion {
            percussion.start(pitch, length, shape.own, self.remaining);
            return;
        }
        self.noise.reset();
        for (wave, hertz) in self.metal.iter_mut().zip(METAL_HERTZ) {
            wave.reset(0.0);
            wave.set_frequency(hertz * pitch);
        }
        for (filter, (mode, hertz, q)) in self.filters.iter_mut().zip(recipe.filters) {
            let mut hertz = hertz * pitch;
            if recipe.split.is_none() {
                let moved = hertz * shape.tone.exp2();
                hertz = match mode {
                    FilterMode::HighPass => moved.min(HIGHEST_PASS.max(hertz)),
                    _ => moved,
                };
            }
            filter.reset();
            filter.set(hertz, *q);
        }
        self.noise_remaining = 0;
        for ((waiting, volume), burst) in self.bursts.iter_mut().zip(recipe.bursts) {
            let seconds = burst.fall.seconds(length);
            *waiting = wait(burst.start * spread, self.rate);
            fall(volume, seconds);
            let end = *waiting + samples(seconds, self.rate);
            self.noise_remaining = self.noise_remaining.max(end);
        }
    }

    /// Does nothing if the sound ends sooner anyway.
    fn fade_out(&mut self, length: u64) {
        if self.remaining > length {
            self.fade = Some(Fade {
                from: self.fade.map_or(1.0, |fade| fade.gain()),
                left: length,
                length,
            });
            self.remaining = length;
        }
    }

    fn add_to(&mut self, recipe: &Recipe, output: &mut [f32]) {
        // It may be longer than any `usize`, but never longer than the output.
        let frames = self.remaining.min(output.len() as u64) as usize;
        self.has_sounded |= frames > 0;
        self.remaining -= frames as u64;
        for output in &mut output[..frames] {
            let sample = self.next_sample(recipe);
            *output += match &mut self.fade {
                Some(fade) => {
                    let gain = fade.gain();
                    fade.left = fade.left.saturating_sub(1);
                    sample * gain
                }
                None => sample,
            };
        }
    }

    fn next_sample(&mut self, recipe: &Recipe) -> f32 {
        let mut sum = match &mut self.percussion {
            Some(percussion) => percussion.next_sample(),
            None => self.next_plain(recipe),
        };
        if let Some((squash, gain)) = self.changes.squash {
            sum = (squash * sum).tanh() * gain;
        }
        if self.changes.attack != 0.0 {
            sum *= if self.attack.is_active() {
                self.changes.attack_gain(self.attack.next_sample())
            } else {
                self.after_attack
            };
        }
        if let Some((follow, [low, high])) = self.changes.split {
            self.low += follow * (sum - self.low);
            // The older drums never fall silent before their end, and keep their exact samples.
            if self.percussion.is_some() {
                self.low = without_tiny(self.low);
            }
            sum = low * self.low + high * (sum - self.low);
        }
        if self.top < f32::INFINITY {
            sum *= self.hold(sum.abs());
        }
        sum * self.gain
    }

    /// The gain that keeps a sample as loud as this under the top. It drops at once, and then
    /// comes back slowly. A sound that is never too loud keeps its exact samples.
    fn hold(&mut self, size: f32) -> f32 {
        if self.held < 1.0 {
            self.held = 1.0 - (1.0 - self.held) * self.let_go;
        }
        if size * self.held > self.top {
            self.held = self.top / size;
        }
        self.held
    }

    /// The tones and the noise of a drum that has no [`Percussion`].
    fn next_plain(&mut self, recipe: &Recipe) -> f32 {
        let mut sum = 0.0;
        for (tone, recipe) in self.tones.iter_mut().zip(recipe.tones) {
            sum += tone.next_sample(recipe, self.changes.drop);
        }
        sum *= self.changes.tones;
        if self.noise_remaining > 0 {
            self.noise_remaining -= 1;
            sum += self.next_noise(recipe);
        }
        sum
    }

    fn next_noise(&mut self, recipe: &Recipe) -> f32 {
        let mut sound = self.noise.next_sample() * self.noise_level * self.changes.noise;
        if recipe.metal > 0.0 {
            let sum: f32 = self.metal.iter_mut().map(Oscillator::next_sample).sum();
            sound += self.changes.metal * recipe.metal * sum / METAL_HERTZ.len() as f32;
        }
        for (filter, _) in self.filters.iter_mut().zip(recipe.filters) {
            sound = filter.process(sound);
        }
        let mut loudest = 0.0_f32;
        for ((waiting, volume), burst) in self.bursts.iter_mut().zip(recipe.bursts) {
            if *waiting > 0 {
                *waiting -= 1;
            } else {
                loudest = loudest.max(volume.next_sample() * burst.level);
            }
        }
        sound * loudest
    }
}

impl Tone {
    /// `drop` multiplies how far the pitch falls.
    fn next_sample(&mut self, recipe: &ToneRecipe, drop: f32) -> f32 {
        // Once this reaches 0, the wave keeps its own pitch.
        if self.drop.is_active() {
            let octaves = drop * recipe.drop.0 * self.drop.next_sample();
            self.wave.set_frequency(self.hertz * octaves.exp2());
        }
        self.wave.next_sample() * self.volume.next_sample() * recipe.level
    }
}

/// Makes the envelope start at 1 and fall to 0 in this time. It goes on to give 0.
fn fall(envelope: &mut Envelope, seconds: f32) {
    envelope.set(EnvelopeSettings {
        attack: 0.0,
        decay: seconds,
        sustain: 0.0,
        release: 0.0,
    });
    envelope.press();
}

fn limited(value: f32, (low, high): (f32, f32), default: f32) -> f32 {
    if value.is_finite() {
        value.max(low).min(high)
    } else {
        default
    }
}

/// The same as `Envelope` uses for the length of a stage.
fn samples(seconds: f32, rate: f32) -> u64 {
    wait(seconds, rate).max(1)
}

/// Like [`samples`], but it can be 0.
fn wait(seconds: f32, rate: f32) -> u64 {
    (f64::from(seconds) * f64::from(rate)).round() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: [DrumKind; 6] = [
        DrumKind::Rim,
        DrumKind::Shaker,
        DrumKind::Cowbell,
        DrumKind::Crash,
        DrumKind::Ride,
        DrumKind::HandDrum,
    ];

    fn hit(attack: f32, tone: f32, own: f32) -> Hit {
        Hit {
            velocity: 127,
            level_db: 0.0,
            semitones: 0.0,
            length: 1.0,
            shape: Shape {
                attack,
                tone,
                dirt: 0.0,
                own,
            },
        }
    }

    /// The start of the sound, and how far it was held down.
    fn play(drum: &mut Drum, hit: Hit) -> (Vec<f32>, f32) {
        drum.reset();
        drum.hit(hit);
        let (mut sound, mut least) = (Vec::new(), 1.0_f32);
        for _ in 0..4_800 {
            let mut sample = [0.0];
            drum.add_to(&mut sample);
            sound.push(sample[0]);
            least = least.min(drum.sounds[drum.newest].held);
        }
        (sound, least)
    }

    #[test]
    fn nothing_holds_a_drum_down_at_its_usual_settings() {
        for kind in NEW {
            let mut drum = Drum::new(kind, 48_000.0);
            // Its own control, its pitch and its length need no ceiling either.
            for (own, semitones, length) in [(0.0, 0.0, 1.0), (1.0, -12.0, 4.0), (-1.0, 12.0, 0.25)]
            {
                drum.hit(Hit {
                    semitones,
                    length,
                    ..hit(0.0, 0.0, own)
                });
                assert_eq!(drum.sounds[drum.newest].top, f32::INFINITY, "{kind:?}");
            }
        }
        assert!(Drum::new(DrumKind::Kick, 48_000.0).ceiling.is_none());
    }

    #[test]
    fn only_a_sound_that_is_too_loud_is_held_down() {
        let mut crash = Drum::new(DrumKind::Crash, 48_000.0);
        assert!(play(&mut crash, hit(-1.0, 1.0, 0.0)).1 < 0.75);
        // A hard attack makes the kick far louder than the crash, so there is nothing to do.
        let (sound, least) = play(&mut crash, hit(1.0, 1.0, 0.0));
        assert_eq!(least, 1.0);
        crash.ceiling = None;
        assert!(sound == play(&mut crash, hit(1.0, 1.0, 0.0)).0);
    }

    #[test]
    fn the_ceiling_follows_the_dials_from_one_hit_to_the_next() {
        let fresh = |hit| play(&mut Drum::new(DrumKind::Crash, 48_000.0), hit).0;
        let mut crash = Drum::new(DrumKind::Crash, 48_000.0);
        let (soft, softer) = (hit(-0.5, 1.0, 0.0), hit(-1.0, 1.0, 0.0));
        let short = Hit {
            length: 0.25,
            ..softer
        };
        let low = Hit {
            semitones: -12.0,
            ..softer
        };
        for hit in [soft, softer, softer, short, low, soft] {
            assert!(play(&mut crash, hit).0 == fresh(hit), "{hit:?}");
        }
    }
}
