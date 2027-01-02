//! Changes some notes all at once. This knows nothing about the screen.

use std::collections::{BTreeMap, BTreeSet};

use fq_model::{ClipId, Command, Key, MIDI_MAX, Note, NoteId, NoteMoveKind, quantised_among};
use fq_time::{TICKS_PER_SIXTEENTH, grid::GridSize};

use crate::note_edits;

pub mod curves;
pub mod intervals;
pub mod melody;
pub mod movements;
pub mod ornaments;
pub mod patterns;
pub mod rhythms;

use curves::{Bend, Shape, Strum};
use intervals::AddNotes;
use melody::Melody;
use movements::{Slide, Wobble};
use ornaments::{Fill, Grace, Swap};
use patterns::{Pattern, Split};
use rhythms::{DrumFill, Spread, Vary};

/// No tool makes a note shorter than 1/128, unless it was shorter already.
const SHORTEST: i64 = TICKS_PER_SIXTEENTH / 8;
/// Notes that a tool has yet to add are given ids from here up, until it is done.
const NOT_YET: u64 = u64::MAX - u32::MAX as u64;
/// How far loudness moves at 100% of Loosen.
const LOOSEST_LOUDNESS: i64 = 32;

/// Which tool, without its settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    LineUp,
    Lengths,
    Loosen,
    Speed,
    Backwards,
    UpsideDown,
    Strum,
    BendTime,
    ShapeLoudness,
    Pattern,
    Split,
    GraceNotes,
    FillGaps,
    SwapRound,
    Slide,
    Wobble,
    NewMelody,
    Spread,
    Vary,
    AddNotes,
    DrumFill,
    Chance,
}

impl ToolKind {
    pub const ALL: [Self; 22] = [
        Self::LineUp,
        Self::Lengths,
        Self::Loosen,
        Self::Speed,
        Self::Backwards,
        Self::UpsideDown,
        Self::Strum,
        Self::BendTime,
        Self::ShapeLoudness,
        Self::Pattern,
        Self::Split,
        Self::GraceNotes,
        Self::FillGaps,
        Self::SwapRound,
        Self::Slide,
        Self::Wobble,
        Self::NewMelody,
        Self::Spread,
        Self::Vary,
        Self::AddNotes,
        Self::DrumFill,
        Self::Chance,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::LineUp => "Line up",
            Self::Lengths => "Lengths",
            Self::Loosen => "Loosen",
            Self::Chance => "Randomise chance",
            Self::Speed => "Speed",
            Self::Backwards => "Backwards",
            Self::UpsideDown => "Upside down",
            Self::Strum => "Strum",
            Self::BendTime => "Bend time",
            Self::ShapeLoudness => "Shape loudness",
            Self::Pattern => "Pattern",
            Self::Split => "Split",
            Self::GraceNotes => "Grace notes",
            Self::FillGaps => "Fill gaps",
            Self::SwapRound => "Swap round",
            Self::Slide => "Slide",
            Self::Wobble => "Wobble",
            Self::NewMelody => "New melody",
            Self::Spread => "Spread",
            Self::Vary => "Vary",
            Self::AddNotes => "Add notes",
            Self::DrumFill => "Fill",
        }
    }

    /// The usual musical names, which also find it.
    pub fn other_names(self) -> &'static str {
        match self {
            Self::LineUp => "quantise quantize tighten",
            Self::Lengths => "legato staccato tenuto articulation",
            Self::Loosen => "humanise humanize",
            Self::Chance => "randomize probability",
            Self::Speed => "double time half time stretch",
            Self::Backwards => "reverse retrograde",
            Self::UpsideDown => "invert inversion",
            Self::Strum => "guitar roll a chord",
            Self::BendTime => "accelerando ritardando time warp",
            Self::ShapeLoudness => "crescendo fade velocity ramp",
            Self::Pattern => "arpeggio arpeggiate",
            Self::Split => "chop ratchet roll",
            Self::GraceNotes => "flam ornament trill drag",
            Self::FillGaps => "connect passing notes",
            Self::SwapRound => "recombine shuffle rotate permute",
            Self::Slide => "glissando portamento glide",
            Self::Wobble => "vibrato tremolo lfo",
            Self::NewMelody => "generate random riff tune idea",
            Self::Spread => "euclidean rhythm even hits",
            Self::Vary => "variation mutate beat",
            Self::AddNotes => "add interval octave harmony",
            Self::DrumFill => "drum fill roll break turnaround",
        }
    }

    /// Permanent, because people's own shortcuts are saved with it.
    pub fn id(self) -> &'static str {
        match self {
            Self::LineUp => "reshape.line_up",
            Self::Lengths => "reshape.lengths",
            Self::Loosen => "reshape.loosen",
            Self::Chance => "reshape.chance",
            Self::Speed => "reshape.speed",
            Self::Backwards => "reshape.backwards",
            Self::UpsideDown => "reshape.upside_down",
            Self::Strum => "reshape.strum",
            Self::BendTime => "reshape.bend_time",
            Self::ShapeLoudness => "reshape.shape_loudness",
            Self::Pattern => "reshape.pattern",
            Self::Split => "reshape.split",
            Self::GraceNotes => "reshape.grace_notes",
            Self::FillGaps => "reshape.fill_gaps",
            Self::SwapRound => "reshape.swap_round",
            Self::Slide => "reshape.slide",
            Self::Wobble => "reshape.wobble",
            Self::NewMelody => "reshape.new_melody",
            Self::Spread => "reshape.spread",
            Self::Vary => "reshape.vary",
            Self::AddNotes => "reshape.add_notes",
            Self::DrumFill => "reshape.drum_fill",
        }
    }

    /// A hit has no length to hear, and a drum has no opposite.
    pub fn works_on_drums(self) -> bool {
        !matches!(
            self,
            Self::Lengths
                | Self::UpsideDown
                | Self::Strum
                | Self::Pattern
                | Self::Slide
                | Self::Wobble
                | Self::NewMelody
                | Self::AddNotes
        )
    }

    /// Only drums have rows to spread hits over, and beats to vary.
    pub fn has_to_have_drums(self) -> bool {
        matches!(self, Self::Spread | Self::Vary | Self::DrumFill)
    }

    /// Why it could do nothing to these notes, if it could not. There must be some.
    pub fn refusal(self, notes: &[Note], drums: bool) -> Option<&'static str> {
        if drums && !self.works_on_drums() {
            return Some(match self {
                Self::Lengths => "Hits have no length to change.",
                Self::UpsideDown => "A drum has no opposite.",
                Self::Pattern => "Drums have no chords to play in turn.",
                Self::Slide => "Drums cannot slide.",
                Self::Wobble => "Drums cannot wobble.",
                Self::NewMelody => "Drums have no tune to write.",
                Self::AddNotes => "Drums have no intervals.",
                _ => "Drums have no chords to strum.",
            });
        }
        match self {
            Self::Spread if !drums => Some("Only drum tracks have rows to spread."),
            Self::Vary if !drums => Some("Only drum tracks have beats to vary."),
            Self::DrumFill if !drums => Some("Only drum tracks have fills."),
            Self::Strum if !curves::has_chord(notes) => Some("No chosen notes start together."),
            Self::Slide if !movements::has_next(notes) => {
                Some("Slide needs notes that come in turn.")
            }
            _ => None,
        }
    }

    /// The tool with its starting values.
    pub fn starting(self) -> Tool {
        match self {
            Self::LineUp => Tool::LineUp {
                what: What::Starts,
                percent: 50,
            },
            Self::Lengths => Tool::Lengths {
                kind: Kind::Joined,
                adjust: 0,
                vary: 0,
            },
            Self::Loosen => Tool::Loosen {
                time: 25,
                loudness: 25,
            },
            Self::Speed => Tool::Speed(Speed::TwiceAsFast),
            Self::Backwards => Tool::Backwards,
            Self::UpsideDown => Tool::UpsideDown,
            Self::Strum => Tool::Strum(Strum::default()),
            Self::BendTime => Tool::Bend(Bend::default()),
            Self::ShapeLoudness => Tool::Shape(Shape::default()),
            Self::Pattern => Tool::Pattern(Pattern::default()),
            Self::Split => Tool::Split(Split::default()),
            Self::GraceNotes => Tool::Grace(Grace::default()),
            Self::FillGaps => Tool::Fill(Fill::default()),
            Self::SwapRound => Tool::Swap(Swap::default()),
            Self::Slide => Tool::Slide(Slide::default()),
            Self::Wobble => Tool::Wobble(Wobble::default()),
            Self::NewMelody => Tool::Melody(Melody::default()),
            Self::Spread => Tool::Spread(Spread::default()),
            Self::Vary => Tool::Vary(Vary::default()),
            Self::AddNotes => Tool::AddNotes(AddNotes::default()),
            Self::DrumFill => Tool::DrumFill(DrumFill::default()),
            Self::Chance => Tool::Chance { amount: 50 },
        }
    }
}

/// What Line up moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Starts,
    Ends,
    Both,
}

impl What {
    pub const ALL: [Self; 3] = [Self::Starts, Self::Ends, Self::Both];

    pub fn name(self) -> &'static str {
        match self {
            Self::Starts => "Starts",
            Self::Ends => "Ends",
            Self::Both => "Both",
        }
    }
}

/// How long Lengths makes the notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Joined,
    AsPlayed,
    Short,
    OneStep,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Joined, Self::AsPlayed, Self::Short, Self::OneStep];

    pub fn name(self) -> &'static str {
        match self {
            Self::Joined => "Joined",
            Self::AsPlayed => "As played",
            Self::Short => "Short",
            Self::OneStep => "One step",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    FourTimesSlower,
    TwiceAsSlow,
    TwiceAsFast,
    FourTimesAsFast,
}

impl Speed {
    pub const ALL: [Self; 4] = [
        Self::FourTimesSlower,
        Self::TwiceAsSlow,
        Self::TwiceAsFast,
        Self::FourTimesAsFast,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::FourTimesSlower => "4 times slower",
            Self::TwiceAsSlow => "Twice as slow",
            Self::TwiceAsFast => "Twice as fast",
            Self::FourTimesAsFast => "4 times as fast",
        }
    }

    /// Times are multiplied by the first and divided by the second.
    fn ratio(self) -> (i64, i64) {
        match self {
            Self::FourTimesSlower => (4, 1),
            Self::TwiceAsSlow => (2, 1),
            Self::TwiceAsFast => (1, 2),
            Self::FourTimesAsFast => (1, 4),
        }
    }
}

/// A tool and its settings. Percentages are whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    LineUp {
        what: What,
        percent: u32,
    },
    /// `adjust` and `vary` are shares of a grid step.
    Lengths {
        kind: Kind,
        adjust: i32,
        vary: u32,
    },
    Loosen {
        time: u32,
        loudness: u32,
    },
    Speed(Speed),
    Backwards,
    UpsideDown,
    Strum(Strum),
    Bend(Bend),
    Shape(Shape),
    Pattern(Pattern),
    Split(Split),
    Grace(Grace),
    Fill(Fill),
    Swap(Swap),
    Slide(Slide),
    Wobble(Wobble),
    Melody(Melody),
    Spread(Spread),
    Vary(Vary),
    AddNotes(AddNotes),
    DrumFill(DrumFill),
    /// Gives each note a random chance of playing, no lower than 100% less `amount`.
    Chance {
        amount: u32,
    },
}

impl Tool {
    pub fn kind(self) -> ToolKind {
        match self {
            Self::LineUp { .. } => ToolKind::LineUp,
            Self::Lengths { .. } => ToolKind::Lengths,
            Self::Loosen { .. } => ToolKind::Loosen,
            Self::Chance { .. } => ToolKind::Chance,
            Self::Speed(_) => ToolKind::Speed,
            Self::Backwards => ToolKind::Backwards,
            Self::UpsideDown => ToolKind::UpsideDown,
            Self::Strum(_) => ToolKind::Strum,
            Self::Bend(_) => ToolKind::BendTime,
            Self::Shape(_) => ToolKind::ShapeLoudness,
            Self::Pattern(_) => ToolKind::Pattern,
            Self::Split(_) => ToolKind::Split,
            Self::Grace(_) => ToolKind::GraceNotes,
            Self::Fill(_) => ToolKind::FillGaps,
            Self::Swap(_) => ToolKind::SwapRound,
            Self::Slide(_) => ToolKind::Slide,
            Self::Wobble(_) => ToolKind::Wobble,
            Self::Melody(_) => ToolKind::NewMelody,
            Self::Spread(_) => ToolKind::Spread,
            Self::Vary(_) => ToolKind::Vary,
            Self::AddNotes(_) => ToolKind::AddNotes,
            Self::DrumFill(_) => ToolKind::DrumFill,
        }
    }

    /// Whether Dice would give another result.
    pub fn has_chance(self) -> bool {
        matches!(
            self,
            Self::Lengths { .. }
                | Self::Loosen { .. }
                | Self::Chance { .. }
                | Self::Shape(_)
                | Self::Pattern(_)
                | Self::Split(_)
                | Self::Fill(_)
                | Self::Melody(_)
                | Self::Vary(_)
                | Self::DrumFill(_)
                | Self::Swap(Swap { shuffle: true, .. })
                | Self::Wobble(Wobble {
                    shape: movements::Waveform::Random,
                    ..
                })
        )
    }

    /// Whether what was acted on is chosen after it, even if nothing was chosen before, so
    /// that the notes it added are not.
    pub fn keeps_main_notes(self) -> bool {
        matches!(self, Self::Grace(_) | Self::AddNotes(_))
    }

    /// Whether the notes that it adds are chosen after it, in place of those they came from.
    pub fn chooses_added(self) -> bool {
        matches!(
            self,
            Self::Pattern(_)
                | Self::Split(_)
                | Self::Melody(_)
                | Self::Spread(_)
                | Self::AddNotes(_)
        )
    }
}

/// The notes as they were when the tool was chosen, and what surrounds them.
pub struct Chosen<'a> {
    pub notes: &'a [(NoteId, Note)],
    /// The part's other notes. A note's end stops at them.
    pub others: &'a [(NoteId, Note)],
    /// Whether the notes were picked out, rather than being all of them.
    pub picked: bool,
    pub grid: GridSize,
    /// The end of the part, in ticks.
    pub end: i64,
    pub drums: bool,
    /// Decides every random choice.
    pub seed: u64,
    /// The speed of the song, in beats a minute.
    pub tempo: f64,
    /// The key of the part. Drums have none.
    pub key: Option<Key>,
}

/// What a tool makes of them. A note in none of these stays as it was.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub changed: Vec<(NoteId, Note)>,
    pub added: Vec<Note>,
    /// For Add notes, the note that each added one is a copy of, in the same order.
    pub copied_from: Vec<NoteId>,
    pub removed: Vec<NoteId>,
    /// New movements of one kind for a note, in place of those it had.
    pub moves: Vec<Moved>,
    /// New chances of playing, in percent.
    pub chances: Vec<(NoteId, u8)>,
    /// How many notes met another, and how many they became.
    pub met: (usize, usize),
    /// How many there was no place for.
    pub left_out: usize,
    /// Anything else to tell the user.
    pub notice: Option<&'static str>,
}

impl Outcome {
    /// What to tell the user, if there is anything.
    pub fn message(&self) -> Option<String> {
        let (met, became) = self.met;
        if self.left_out > 0 {
            let notes = if self.left_out == 1 { "note" } else { "notes" };
            return Some(format!("{} {notes} did not fit.", self.left_out));
        }
        if let Some(notice) = self.notice {
            return Some(notice.into());
        }
        (met > 0).then(|| format!("{met} notes met and became {became}."))
    }

    /// The commands that put this in the clip. `all` is every note in it, as it is now, and
    /// `chosen` those that the tool was given. Added notes count up from `new_id`.
    pub fn commands(
        &self,
        clip: ClipId,
        all: &[(NoteId, Note)],
        chosen: &[(NoteId, Note)],
        end: i64,
        new_id: NoteId,
    ) -> Vec<Command> {
        let removed: BTreeSet<_> = self.removed.iter().copied().collect();
        let changed: BTreeMap<_, _> = self.changed.iter().copied().collect();
        let added = (new_id.number()..).map(NoteId::new);
        let placed = chosen.iter().filter(|(id, _)| !removed.contains(id));
        let placed = placed.map(|(id, note)| (*id, *changed.get(id).unwrap_or(note)));
        // New melody also shortens a note that it was not given.
        let given: BTreeSet<_> = chosen.iter().map(|(id, _)| *id).collect();
        let beside = self.changed.iter().filter(|(id, _)| !given.contains(id));
        let placed: Vec<_> = placed
            .chain(beside.copied())
            .chain(added.zip(self.added.iter().copied()))
            .collect();
        let kept = all.iter().filter(|(id, _)| !removed.contains(id));
        let kept: Vec<_> = kept.copied().collect();
        let mut commands: Vec<_> = removed.into_iter().map(Command::RemoveNote).collect();
        commands.extend(note_edits::place(clip, &kept, end, &placed));
        let moves = self.moves.iter().cloned();
        commands.extend(moves.map(|(id, kind, points)| Command::SetNoteMoves(id, kind, points)));
        let chances = self.chances.iter();
        commands.extend(chances.map(|(id, percent)| Command::SetChance(*id, *percent)));
        commands
    }
}

/// This many steps of the key up or down from a pitch, if there is such a pitch. Without a key,
/// a step is a semitone.
pub fn steps_from(key: Option<Key>, pitch: u8, steps: i32) -> Option<u8> {
    if let Some(key) = key {
        let mut steps_left = 0..steps.unsigned_abs();
        return steps_left.try_fold(pitch, |pitch, _| key.step(pitch, steps > 0));
    }
    let pitch = u8::try_from(i32::from(pitch).checked_add(steps)?).ok()?;
    (pitch <= MIDI_MAX).then_some(pitch)
}

/// Numbers that look like chance, and are the same for the same seed. This is SplitMix64.
pub struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }

    /// From 0 up to a limit, which must not be 0.
    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    /// A share of `most`, from all of it downwards to all of it upwards.
    fn around(&mut self, most: i64) -> i64 {
        const WHOLE: i64 = 1 << 20;
        let share = (self.next() % (2 * WHOLE as u64 + 1)) as i64 - WHOLE;
        (most * share + share.signum() * WHOLE / 2) / WHOLE
    }
}

/// One kind of movement of a note.
pub type Moved = (NoteId, NoteMoveKind, Vec<(i64, i16)>);

/// A chosen note, and what a tool makes of it. `None` if it does not fit in the part.
type Made = (NoteId, Option<Note>);

/// What a tool has worked out, before notes that meet are dealt with.
#[derive(Default)]
struct Change {
    made: Vec<Made>,
    added: Vec<Note>,
    removed: Vec<NoteId>,
    moves: Vec<Moved>,
    chances: Vec<(NoteId, u8)>,
    notice: Option<&'static str>,
    /// New notes that there was no place for.
    left_out: usize,
    copied_from: Vec<NoteId>,
}

impl From<Vec<Made>> for Change {
    fn from(made: Vec<Made>) -> Self {
        Self {
            made,
            ..Self::default()
        }
    }
}

pub fn reshape(tool: &Tool, chosen: &Chosen) -> Outcome {
    // A melody or a rhythm can be written where there are no notes yet.
    let writes = matches!(tool.kind(), ToolKind::NewMelody | ToolKind::Spread);
    let nothing = chosen.notes.is_empty() && !writes;
    let kind = tool.kind();
    if nothing
        || chosen.drums && !kind.works_on_drums()
        || !chosen.drums && kind.has_to_have_drums()
    {
        return Outcome::default();
    }
    // Chance goes by this order, so that the same notes give the same result.
    let mut notes = chosen.notes.to_vec();
    notes.sort_by_key(|(_, note)| (note.start, note.pitch));
    let mut random = Random(chosen.seed);
    let change: Change = match *tool {
        Tool::LineUp { what, percent } => {
            let what = if chosen.drums { What::Starts } else { what };
            stopped(line_up(&notes, chosen, what, i64::from(percent)), chosen).into()
        }
        Tool::Lengths { kind, adjust, vary } => {
            let made = lengths(&notes, chosen, kind, adjust, vary, &mut random);
            stopped(made, chosen).into()
        }
        Tool::Chance { amount } => {
            let amount = u64::from(amount.min(100));
            let chance = |(id, _): &(NoteId, Note)| {
                let less = random.below(amount + 1) as u8;
                (*id, 100 - less)
            };
            Change {
                chances: notes.iter().map(chance).collect(),
                ..Change::default()
            }
        }
        Tool::Loosen { time, loudness } => {
            loosen(&notes, chosen, time, loudness, &mut random).into()
        }
        Tool::Speed(speed) => change_speed(&notes, chosen, speed).into(),
        Tool::Backwards => backwards(&notes, chosen).into(),
        Tool::UpsideDown => upside_down(&notes, chosen.key).into(),
        Tool::Strum(strum) => curves::strum(&notes, chosen, strum).into(),
        Tool::Bend(bend) => curves::bend(&notes, chosen, &bend).into(),
        Tool::Shape(shape) => curves::shape(&notes, chosen, &shape, &mut random).into(),
        Tool::Pattern(pattern) => patterns::pattern(&notes, chosen, pattern, &mut random),
        Tool::Split(split) => patterns::split(&notes, chosen, split, &mut random),
        Tool::Grace(grace) => ornaments::grace(&notes, chosen, grace),
        Tool::Fill(fill) => ornaments::fill(&notes, chosen, fill, &mut random),
        Tool::Swap(swap) => ornaments::swap(&notes, chosen, swap, &mut random),
        Tool::Slide(slide) => movements::slide(&notes, chosen, slide),
        Tool::Wobble(wobble) => movements::wobble(&notes, chosen, wobble),
        Tool::Melody(melody) => melody::melody(chosen, melody, &mut random),
        Tool::Spread(spread) => rhythms::spread(chosen, spread),
        Tool::Vary(vary) => rhythms::vary(&notes, chosen, vary, &mut random),
        Tool::AddNotes(add) => intervals::add_notes(&notes, chosen, add),
        Tool::DrumFill(fill) => rhythms::drum_fill(&notes, chosen, fill, &mut random),
    };
    settle(chosen.notes, change)
}

/// The note no longer than the part allows.
fn cut(note: Note, end: i64) -> Note {
    let length = note.length.min(end - note.start).max(1);
    Note { length, ..note }
}

/// A note that was made longer or moved stops at the next note of its pitch that was not
/// chosen, as a dragged edge does.
fn stopped(mut made: Vec<Made>, chosen: &Chosen) -> Vec<Made> {
    let old: BTreeMap<_, _> = chosen.notes.iter().copied().collect();
    let others: BTreeSet<_> = chosen
        .others
        .iter()
        .map(|(_, n)| (n.pitch, n.start))
        .collect();
    for (id, note) in &mut made {
        let Some(note) = note.as_mut().filter(|note| old.get(id) != Some(note)) else {
            continue;
        };
        let after = (note.pitch, note.start + 1)..=(note.pitch, i64::MAX);
        if let Some((_, start)) = others.range(after).next() {
            note.length = note.length.min(start - note.start);
        }
    }
    made
}

fn line_up(notes: &[(NoteId, Note)], chosen: &Chosen, what: What, percent: i64) -> Vec<Made> {
    let part = |from: i64, to: i64| from + (to - from) * percent / 100;
    // Where Quantise would put them.
    let lined: BTreeMap<_, _> = if what == What::Ends || percent == 0 {
        BTreeMap::new()
    } else {
        let all = [chosen.notes, chosen.others].concat();
        let ids = chosen.notes.iter().map(|(id, _)| *id).collect();
        let lined = quantised_among(&all, &ids, chosen.grid, chosen.end);
        lined.into_iter().collect()
    };
    let made = notes.iter().map(|(id, note)| {
        let mut note = *note;
        if let Some(line) = lined.get(id).filter(|line| line.start != note.start) {
            note.start = part(note.start, line.start);
            note = cut(note, chosen.end);
        }
        if what != What::Starts && percent > 0 {
            let line = chosen.grid.nearest(note.end());
            // A whole step at least. On a dotted grid the next line can be nearer than that.
            let grid = chosen.grid;
            let least = if grid.line(grid.index(note.start)) == note.start {
                grid.after(note.start)
            } else {
                note.start + grid.ticks()
            };
            let line = line.max(least).min(chosen.end);
            note.length = (part(note.end(), line) - note.start).max(1);
        }
        (*id, Some(note))
    });
    made.collect()
}

fn lengths(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    kind: Kind,
    adjust: i32,
    vary: u32,
    random: &mut Random,
) -> Vec<Made> {
    let step = chosen.grid.ticks();
    let starts: BTreeSet<_> = notes.iter().map(|(_, note)| note.start).collect();
    let made = notes.iter().map(|(id, note)| {
        let next = starts.range(note.start + 1..).next();
        let length = match kind {
            Kind::Joined => next.map_or(chosen.end, |next| *next) - note.start,
            Kind::Short => match next {
                Some(next) => (next - note.start) / 2,
                // As long as those before, if there are any.
                None => {
                    let before = starts.range(..note.start).next_back();
                    before.map_or(note.length, |before| note.start - before) / 2
                }
            },
            Kind::AsPlayed => note.length,
            Kind::OneStep => step,
        };
        let varied = random.around(step * i64::from(vary) / 100);
        let length = length + step * i64::from(adjust) / 100 + varied;
        let mut note = *note;
        if length != note.length {
            note.length = length.max(SHORTEST.min(note.length));
            note = cut(note, chosen.end);
        }
        (*id, Some(note))
    });
    made.collect()
}

fn loosen(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    time: u32,
    loudness: u32,
    random: &mut Random,
) -> Vec<Made> {
    let furthest = chosen.grid.ticks() / 4 * i64::from(time) / 100;
    let loudest = LOOSEST_LOUDNESS * i64::from(loudness) / 100;
    let made = notes.iter().map(|(id, note)| {
        let by = random.around(furthest);
        // A note that fits in the part stays in it.
        let last = (chosen.end - note.length).max(note.start);
        let start = (note.start + by).clamp(0, last);
        let velocity = i64::from(note.velocity) + random.around(loudest);
        let velocity = if loudest == 0 {
            note.velocity
        } else {
            velocity.clamp(1, 127) as u8
        };
        let note = Note {
            start,
            velocity,
            ..*note
        };
        (*id, Some(note))
    });
    made.collect()
}

fn change_speed(notes: &[(NoteId, Note)], chosen: &Chosen, speed: Speed) -> Vec<Made> {
    let (times, by) = speed.ratio();
    let scaled = |ticks: i64| (ticks * times + by / 2) / by;
    let first = notes.first().map_or(0, |(_, note)| note.start);
    let made = notes.iter().map(|(id, note)| {
        let start = first + scaled(note.start - first);
        let length = if chosen.drums {
            note.length
        } else {
            scaled(note.length).max(1)
        };
        let new = Note {
            start,
            length,
            ..*note
        };
        (*id, (start < chosen.end).then(|| cut(new, chosen.end)))
    });
    made.collect()
}

fn backwards(notes: &[(NoteId, Note)], chosen: &Chosen) -> Vec<Made> {
    let end_of = |note: &Note| note.end().min(chosen.end);
    let first = notes.first().map_or(0, |(_, note)| note.start);
    // A hit has no end to hear, so only the starts count.
    let last = notes.iter().map(|(_, note)| {
        if chosen.drums {
            note.start
        } else {
            end_of(note)
        }
    });
    let last = last.max().unwrap_or(first);
    let made = notes.iter().map(|(id, note)| {
        let mut new = *note;
        if chosen.drums {
            new.start = first + last - note.start;
        } else {
            new.start = first + last - end_of(note);
            new.length = end_of(note) - note.start;
        }
        (*id, Some(cut(new, chosen.end)))
    });
    made.collect()
}

fn upside_down(notes: &[(NoteId, Note)], key: Option<Key>) -> Vec<Made> {
    let pitches = || notes.iter().map(|(_, note)| note.pitch);
    let lowest = pitches().min().unwrap_or(0);
    let highest = pitches().max().unwrap_or(0);
    let made = notes.iter().map(|(id, note)| {
        let down = match key {
            Some(key) => key.steps_between(note.pitch, highest) as i32,
            None => i32::from(highest - note.pitch),
        };
        let pitch = steps_from(key, lowest, down);
        let note = Note {
            pitch: pitch.unwrap_or(note.pitch),
            ..*note
        };
        (*id, Some(note))
    });
    made.collect()
}

/// Makes sure that no two results of one pitch overlap, and says what changed. Two that
/// start together become one, and otherwise the later one wins the time.
fn settle(old: &[(NoteId, Note)], change: Change) -> Outcome {
    let Change {
        mut made,
        added,
        removed,
        moves,
        notice,
        left_out,
        copied_from,
        chances,
    } = change;
    let mut outcome = Outcome {
        removed,
        moves,
        notice,
        left_out,
        copied_from,
        chances,
        ..Outcome::default()
    };
    let ids = (NOT_YET..).map(NoteId::new);
    made.extend(ids.zip(added).map(|(id, note)| (id, Some(note))));
    let mut notes = Vec::with_capacity(made.len());
    for (id, note) in made {
        match note {
            Some(note) => notes.push((id, note)),
            None => {
                outcome.removed.push(id);
                outcome.left_out += 1;
            }
        }
    }
    // Stable, so of two that meet, the one that was earlier stays.
    notes.sort_by_key(|(_, note)| (note.pitch, note.start));
    let mut settled: Vec<(NoteId, Note)> = Vec::with_capacity(notes.len());
    // Whether the last one has met another yet.
    let mut has_met = false;
    for (id, note) in notes {
        match settled.last_mut() {
            Some((_, last)) if (last.pitch, last.start) == (note.pitch, note.start) => {
                last.length = last.length.max(note.length);
                last.velocity = last.velocity.max(note.velocity);
                // One that was never added does not have to be removed.
                if id.number() < NOT_YET {
                    outcome.removed.push(id);
                }
                outcome.met.0 += if has_met { 1 } else { 2 };
                outcome.met.1 += usize::from(!has_met);
                has_met = true;
            }
            last => {
                if let Some((_, last)) = last
                    && last.pitch == note.pitch
                {
                    last.length = last.length.min(note.start - last.start);
                }
                settled.push((id, note));
                has_met = false;
            }
        }
    }
    let old: BTreeMap<_, _> = old.iter().copied().collect();
    settled.retain(|(id, note)| old.get(id) != Some(note));
    let (mut added, changed): (Vec<_>, Vec<_>) = settled
        .into_iter()
        .partition(|(id, _)| id.number() >= NOT_YET);
    added.sort_by_key(|(id, _)| *id);
    outcome.added = added.into_iter().map(|(_, note)| note).collect();
    outcome.changed = changed;
    outcome
}

#[cfg(test)]
pub(super) mod tests {
    use fq_model::{History, Scale, Song};

    use super::*;

    /// A sixteenth, which is the grid in these tests.
    pub(crate) const S: i64 = TICKS_PER_SIXTEENTH;
    /// Two bars.
    pub(crate) const END: i64 = 32 * S;
    pub(crate) const CLIP: fn() -> ClipId = || ClipId::new(0);

    pub(crate) fn note(pitch: u8, start: i64, end: i64) -> Note {
        Note {
            pitch,
            start,
            length: end - start,
            velocity: 100,
        }
    }

    /// A note given in hundredths of a step.
    pub(crate) fn at(pitch: u8, start: i64, end: i64) -> Note {
        note(pitch, start * S / 100, end * S / 100)
    }

    pub(crate) struct Given {
        pub(crate) all: Vec<(NoteId, Note)>,
        pub(crate) chosen: BTreeSet<NoteId>,
        pub(crate) drums: bool,
        pub(crate) grid: GridSize,
        pub(crate) picked: bool,
        pub(crate) seed: u64,
        pub(crate) key: Option<Key>,
    }

    impl Given {
        /// Every note is chosen.
        pub(crate) fn new(notes: &[Note]) -> Self {
            let all: Vec<_> = (0..).map(NoteId::new).zip(notes.iter().copied()).collect();
            Self {
                chosen: all.iter().map(|(id, _)| *id).collect(),
                all,
                drums: false,
                picked: true,
                grid: GridSize::Sixteenth,
                seed: 1,
                key: None,
            }
        }

        pub(crate) fn only(mut self, ids: &[u64]) -> Self {
            self.chosen = ids.iter().map(|id| NoteId::new(*id)).collect();
            self
        }

        pub(crate) fn in_key(mut self, key: Key) -> Self {
            self.key = Some(key);
            self
        }

        /// None was picked out, so the tool is given them all.
        pub(crate) fn none_picked(mut self) -> Self {
            self.picked = false;
            self
        }

        pub(crate) fn drums(mut self) -> Self {
            self.drums = true;
            self
        }

        fn split(&self) -> [Vec<(NoteId, Note)>; 2] {
            let (chosen, others) = self
                .all
                .iter()
                .partition(|(id, _)| self.chosen.contains(id));
            [chosen, others]
        }

        pub(crate) fn outcome(&self, tool: Tool) -> Outcome {
            let [notes, others] = self.split();
            let chosen = Chosen {
                notes: &notes,
                others: &others,
                picked: self.picked,
                grid: self.grid,
                end: END,
                drums: self.drums,
                seed: self.seed,
                tempo: 120.0,
                key: self.key,
            };
            reshape(&tool, &chosen)
        }

        /// Makes the commands in a song with these notes, and returns every note after that.
        pub(crate) fn run(&self, tool: Tool) -> Vec<(NoteId, Note)> {
            let mut song = Song::default();
            for (id, note) in &self.all {
                assert_eq!(*id, song.new_note_id());
                song.apply(Command::AddNote(CLIP(), *id, *note)).unwrap();
            }
            let new_id = song.new_note_id();
            let [chosen, _] = self.split();
            let outcome = self.outcome(tool);
            let commands = outcome.commands(CLIP(), &self.all, &chosen, END, new_id);
            let mut history = History::new(song);
            history
                .apply_to(None, &commands)
                .expect("the song accepts them");
            history.song().notes().collect()
        }

        /// The notes after it, from left to right and then from low to high.
        pub(crate) fn notes(&self, tool: Tool) -> Vec<Note> {
            let mut notes: Vec<_> = self.run(tool).into_iter().map(|(_, note)| note).collect();
            notes.sort_by_key(|note| (note.start, note.pitch));
            notes
        }
    }

    fn line_up(what: What, percent: u32) -> Tool {
        Tool::LineUp { what, percent }
    }

    fn lengths(kind: Kind, adjust: i32, vary: u32) -> Tool {
        Tool::Lengths { kind, adjust, vary }
    }

    #[test]
    fn line_up_moves_starts_part_of_the_way() {
        let given = Given::new(&[at(60, 40, 240), at(62, 380, 480)]);
        let half = given.notes(line_up(What::Starts, 50));
        assert_eq!(half, [at(60, 20, 220), at(62, 390, 490)]);
        let whole = given.notes(line_up(What::Starts, 100));
        assert_eq!(whole, [at(60, 0, 200), at(62, 400, 500)]);
        // Rounded towards where the note was.
        let odd = Given::new(&[note(60, 3, S)]);
        assert_eq!(odd.notes(line_up(What::Starts, 50))[0].start, 2);
    }

    #[test]
    fn line_up_moves_ends_but_keeps_a_step() {
        let given = Given::new(&[at(60, 0, 240), at(62, 400, 420)]);
        let half = given.notes(line_up(What::Ends, 50));
        assert_eq!(half, [at(60, 0, 220), at(62, 400, 460)]);
        let whole = given.notes(line_up(What::Ends, 100));
        assert_eq!(whole, [at(60, 0, 200), at(62, 400, 500)]);
        let both = Given::new(&[at(60, 40, 240)]).notes(line_up(What::Both, 100));
        assert_eq!(both, [at(60, 0, 200)]);
    }

    #[test]
    fn line_up_ends_stay_on_a_dotted_grids_lines() {
        let size = GridSize::QuarterDotted;
        // The last line of the first bar, whose step is shorter than the others.
        let last = size.line(size.index(END / 2) - 1);
        let mut given = Given::new(&[note(60, last, last + 100)]);
        given.grid = size;
        let lined = given.notes(line_up(What::Ends, 100));
        assert_eq!(lined[0].end(), size.after(last));
    }

    #[test]
    fn line_up_at_100_is_quantise() {
        // Two that belong on one line, one that is not chosen, and one that runs into it.
        let notes = [
            at(60, 90, 140),
            at(60, 140, 190),
            at(62, 80, 320),
            at(62, 320, 400),
            at(64, 760, 900),
        ];
        let given = Given::new(&notes).only(&[0, 1, 2, 4]);
        let quantised = quantised_among(&given.all, &given.chosen, GridSize::Sixteenth, END);
        let mut expected = given.all.clone();
        for (id, note) in quantised {
            expected[id.number() as usize] = (id, note);
        }
        assert_eq!(given.run(line_up(What::Starts, 100)), expected);
    }

    #[test]
    fn joined_notes_end_where_the_next_start_is() {
        let given = Given::new(&[at(60, 0, 100), at(64, 0, 50), at(62, 400, 450)]);
        let joined = given.notes(lengths(Kind::Joined, 0, 0));
        assert_eq!(joined, [at(60, 0, 400), at(64, 0, 400), at(62, 400, 3200)]);
    }

    #[test]
    fn short_notes_last_half_the_way() {
        let given = Given::new(&[at(60, 0, 100), at(62, 400, 900), at(64, 1000, 1100)]);
        let short = given.notes(lengths(Kind::Short, 0, 0));
        // The last one has the same length as the one before.
        let expected = [at(60, 0, 200), at(62, 400, 700), at(64, 1000, 1300)];
        assert_eq!(short, expected);
        let alone = Given::new(&[at(60, 0, 400)]).notes(lengths(Kind::Short, 0, 0));
        assert_eq!(alone, [at(60, 0, 200)]);
    }

    #[test]
    fn one_step_and_adjust() {
        let given = Given::new(&[at(60, 0, 300), at(62, 400, 450)]);
        let one = given.notes(lengths(Kind::OneStep, 0, 0));
        assert_eq!(one, [at(60, 0, 100), at(62, 400, 500)]);
        let longer = given.notes(lengths(Kind::OneStep, 50, 0));
        assert_eq!(longer, [at(60, 0, 150), at(62, 400, 550)]);
        let played = given.notes(lengths(Kind::AsPlayed, -100, 0));
        // Never shorter than 1/128, unless it was already.
        assert_eq!(played, [at(60, 0, 200), note(62, 4 * S, 4 * S + SHORTEST)]);
        let tiny = Given::new(&[note(60, 0, 100)]).notes(lengths(Kind::AsPlayed, -100, 0));
        assert_eq!(tiny, [note(60, 0, 100)]);
        assert_eq!(
            given.notes(lengths(Kind::AsPlayed, 0, 0)),
            given.notes_as_they_are()
        );
    }

    #[test]
    fn vary_moves_each_end_by_up_to_that_much() {
        let notes: Vec<_> = (0..16).map(|i| at(60 + i, 0, 800)).collect();
        let given = Given::new(&notes);
        let varied = given.notes(lengths(Kind::AsPlayed, 0, 50));
        let ends = |notes: &[Note]| notes.iter().map(Note::end).collect::<Vec<_>>();
        assert!(ends(&varied).iter().all(|end| (end - 8 * S).abs() <= S / 2));
        assert!(ends(&varied).iter().any(|end| *end != 8 * S));
    }

    #[test]
    fn a_length_stops_at_a_note_that_was_not_chosen() {
        let notes = [at(60, 0, 100), at(60, 200, 300), at(62, 800, 900)];
        let given = Given::new(&notes).only(&[0, 2]);
        let joined = given.notes(lengths(Kind::Joined, 0, 0));
        assert_eq!(joined, [at(60, 0, 200), notes[1], at(62, 800, 3200)]);
    }

    #[test]
    fn loosen_stays_within_a_quarter_step_and_32() {
        let notes: Vec<_> = (0..64).map(|i| at(40 + i, 400, 500)).collect();
        let given = Given::new(&notes);
        let loose = given.notes(Tool::Loosen {
            time: 100,
            loudness: 100,
        });
        assert!(loose.iter().all(|note| (note.start - 4 * S).abs() <= S / 4));
        assert!(loose.iter().all(|note| note.length == S));
        assert!(loose.iter().all(|note| (68..=127).contains(&note.velocity)));
        assert!(loose.iter().any(|note| note.start < 4 * S));
        assert!(loose.iter().any(|note| note.start > 4 * S));
        assert!(loose.iter().any(|note| note.velocity != 100));
        let first = Given::new(&[at(60, 0, 100)]);
        for seed in 0..100 {
            let first = Given {
                seed,
                ..Given::new(&[at(60, 0, 100)])
            };
            let tool = Tool::Loosen {
                time: 100,
                loudness: 0,
            };
            assert!(first.notes(tool)[0].start >= 0);
        }
        let none = Tool::Loosen {
            time: 0,
            loudness: 0,
        };
        assert_eq!(first.outcome(none), Outcome::default());
    }

    #[test]
    fn speed_multiplies_from_the_first_start() {
        let given = Given::new(&[at(60, 400, 600), at(62, 800, 900)]);
        let speed = |speed| given.notes(Tool::Speed(speed));
        assert_eq!(
            speed(Speed::TwiceAsFast),
            [at(60, 400, 500), at(62, 600, 650)]
        );
        assert_eq!(
            speed(Speed::FourTimesAsFast),
            [at(60, 400, 450), at(62, 500, 525)]
        );
        assert_eq!(
            speed(Speed::TwiceAsSlow),
            [at(60, 400, 800), at(62, 1200, 1400)]
        );
        assert_eq!(
            speed(Speed::FourTimesSlower),
            [at(60, 400, 1200), at(62, 2000, 2400)]
        );
    }

    #[test]
    fn slowing_down_leaves_out_what_does_not_fit() {
        let given = Given::new(&[at(60, 0, 100), at(62, 2000, 2100), at(64, 1500, 1800)]);
        let outcome = given.outcome(Tool::Speed(Speed::TwiceAsSlow));
        assert_eq!(outcome.left_out, 1);
        assert_eq!(outcome.message().unwrap(), "1 note did not fit.");
        let notes = given.notes(Tool::Speed(Speed::TwiceAsSlow));
        assert_eq!(notes, [at(60, 0, 200), at(64, 3000, 3200)]);
    }

    #[test]
    fn hits_keep_their_length() {
        let given = Given::new(&[at(36, 0, 100), at(36, 400, 500)]).drums();
        let slow = given.notes(Tool::Speed(Speed::TwiceAsSlow));
        assert_eq!(slow, [at(36, 0, 100), at(36, 800, 900)]);
    }

    #[test]
    fn notes_that_meet_become_one() {
        let mut notes = [note(60, 0, 1), note(60, 1, 2 * S)];
        notes[0].velocity = 120;
        let given = Given::new(&notes);
        let tool = Tool::Speed(Speed::FourTimesAsFast);
        assert_eq!(
            given.outcome(tool).message().unwrap(),
            "2 notes met and became 1."
        );
        let merged = Note {
            velocity: 120,
            ..note(60, 0, (2 * S - 1 + 2) / 4)
        };
        assert_eq!(given.notes(tool), [merged]);
    }

    #[test]
    fn the_later_note_wins_the_time() {
        let given = Given::new(&[at(60, 0, 200), at(60, 400, 600)]);
        let longer = given.notes(lengths(Kind::AsPlayed, 100, 0));
        assert_eq!(longer, [at(60, 0, 300), at(60, 400, 700)]);
        let close = Given::new(&[at(60, 0, 200), at(60, 250, 600)]);
        let longer = close.notes(lengths(Kind::AsPlayed, 100, 0));
        assert_eq!(longer, [at(60, 0, 250), at(60, 250, 700)]);
    }

    #[test]
    fn backwards_mirrors_the_times() {
        let given = Given::new(&[at(60, 100, 200), at(62, 400, 800)]);
        let back = given.notes(Tool::Backwards);
        assert_eq!(back, [at(62, 100, 500), at(60, 700, 800)]);
        let hits = Given::new(&[at(36, 0, 100), at(38, 600, 700), at(42, 800, 900)]).drums();
        let back = hits.notes(Tool::Backwards);
        assert_eq!(back, [at(42, 0, 100), at(38, 200, 300), at(36, 800, 900)]);
    }

    #[test]
    fn with_a_key_a_step_is_one_of_its_notes() {
        let c = Key::new(0, Scale::Major);
        let from = |pitch, steps| steps_from(Some(c), pitch, steps);
        assert_eq!(
            [0, 1, 7, -1].map(|by| from(60, by)),
            [60, 62, 72, 59].map(Some)
        );
        // From outside the key, the first step is on to it.
        assert_eq!((from(61, 1), from(61, -1)), (Some(62), Some(60)));
        assert_eq!((from(127, 1), from(0, -1)), (None, None));
    }

    #[test]
    fn upside_down_counts_steps_of_the_key() {
        let c = Key::new(0, Scale::Major);
        // C, D, E and G, of which D is a tone from both beside it.
        let notes = [60, 62, 64, 67];
        let notes: Vec<_> = (0..)
            .zip(notes)
            .map(|(i, p)| note(p, i * S, (i + 1) * S))
            .collect();
        let given = Given::new(&notes).in_key(c);
        let pitches = |notes: Vec<(NoteId, Note)>| -> Vec<u8> {
            notes.iter().map(|(_, note)| note.pitch).collect()
        };
        assert_eq!(pitches(given.run(Tool::UpsideDown)), [67, 65, 64, 60]);
        assert_eq!(
            pitches(Given::new(&notes).run(Tool::UpsideDown)),
            [67, 65, 63, 60]
        );
    }

    #[test]
    fn upside_down_mirrors_the_pitches() {
        let given = Given::new(&[at(60, 0, 100), at(64, 100, 200), at(67, 200, 300)]);
        let turned = given.notes(Tool::UpsideDown);
        assert_eq!(turned, [at(67, 0, 100), at(63, 100, 200), at(60, 200, 300)]);
        assert_eq!(steps_from(None, 60, -3), Some(57));
        assert_eq!(steps_from(None, 0, -1), None);
        assert_eq!(steps_from(None, 127, 1), None);
    }

    #[test]
    fn drums_have_no_lengths_or_opposites() {
        let given = Given::new(&[at(36, 0, 100), at(38, 660, 710)]).drums();
        for tool in [lengths(Kind::Joined, 0, 0), Tool::UpsideDown] {
            assert_eq!(given.outcome(tool), Outcome::default());
        }
        let both = given.notes(line_up(What::Both, 100));
        assert_eq!(both, [at(36, 0, 100), at(38, 700, 750)]);
    }

    #[test]
    fn no_notes_make_nothing() {
        let given = Given::new(&[]);
        for kind in ToolKind::ALL {
            assert_eq!(given.outcome(kind.starting()), Outcome::default());
        }
    }

    impl Given {
        pub(super) fn notes_as_they_are(&self) -> Vec<Note> {
            let mut notes: Vec<_> = self.all.iter().map(|(_, note)| *note).collect();
            notes.sort_by_key(|note| (note.start, note.pitch));
            notes
        }
    }

    /// From 0 up to a limit.
    pub(super) fn below(random: &mut Random, limit: i64) -> i64 {
        (random.next() % limit as u64) as i64
    }

    pub(super) fn melody(random: &mut Random) -> Vec<Note> {
        let mut song = Song::default();
        for _ in 0..below(random, 24) + 1 {
            let start = below(random, END);
            let end = (start + 1 + below(random, 6 * S)).min(END);
            let new = Note {
                velocity: 1 + below(random, 127) as u8,
                ..note(60 + below(random, 5) as u8, start, end)
            };
            let id = song.new_note_id();
            // Refused if there is no room.
            let _ = song.apply(Command::AddNote(CLIP(), id, new));
        }
        song.notes().map(|(_, note)| note).collect()
    }

    fn any_tool(random: &mut Random) -> Tool {
        let percent = below(random, 101) as u32;
        match below(random, 6) {
            0 => line_up(What::ALL[below(random, 3) as usize], percent),
            1 => lengths(
                Kind::ALL[below(random, 4) as usize],
                below(random, 201) as i32 - 100,
                percent,
            ),
            2 => Tool::Loosen {
                time: percent,
                loudness: below(random, 101) as u32,
            },
            3 => Tool::Speed(Speed::ALL[below(random, 4) as usize]),
            4 => Tool::Backwards,
            _ => Tool::UpsideDown,
        }
    }

    #[test]
    fn random_melodies_stay_in_order() {
        let mut random = Random(7);
        for turn in 0..10_000 {
            let mut given = Given::new(&melody(&mut random));
            given.seed = random.next();
            given.drums = below(&mut random, 4) == 0;
            if below(&mut random, 2) == 0 {
                given.chosen.retain(|_| below(&mut random, 3) > 0);
            }
            let tool = any_tool(&mut random);
            // `run` fails if the song refuses anything, such as an overlap.
            let after = given.run(tool);
            for (_, note) in &after {
                assert!(note.start >= 0 && note.length > 0, "{turn} {tool:?}");
                assert!(note.end() <= END, "{turn} {tool:?} {note:?}");
                assert!((1..=127).contains(&note.velocity), "{turn} {tool:?}");
            }
            assert_eq!(given.outcome(tool), given.outcome(tool));
            let still = match tool {
                Tool::LineUp { what, .. } => line_up(what, 0),
                Tool::Loosen { .. } => Tool::Loosen {
                    time: 0,
                    loudness: 0,
                },
                _ => lengths(Kind::AsPlayed, 0, 0),
            };
            assert_eq!(given.outcome(still), Outcome::default(), "{turn} {still:?}");
        }
    }

    #[test]
    fn twice_gives_back_the_same() {
        let mut random = Random(11);
        let mut checked = 0;
        for _ in 0..10_000 {
            // Even times, one pitch each, so that none meet.
            let notes: Vec<_> = (0..8)
                .map(|pitch| {
                    let start = 2 * below(&mut random, END / 4);
                    note(60 + pitch, start, start + 2 + 2 * below(&mut random, S))
                })
                .collect();
            let given = Given::new(&notes);
            for tool in [Tool::Backwards, Tool::UpsideDown] {
                let once = given.run(tool);
                let after: Vec<_> = once.iter().map(|(_, note)| *note).collect();
                let again = Given::new(&after).run(tool);
                assert_eq!(again, given.all);
                checked += 1;
            }
            let fast = given.run(Tool::Speed(Speed::TwiceAsFast));
            let fast: Vec<_> = fast.iter().map(|(_, note)| *note).collect();
            let even = fast.iter().all(|note| note.start % 2 == 0);
            if even {
                let back = Given::new(&fast).run(Tool::Speed(Speed::TwiceAsSlow));
                assert_eq!(back, given.all);
            }
        }
        assert_eq!(checked, 20_000);
    }

    #[test]
    fn randomise_chance_goes_no_lower_than_the_amount_allows_and_goes_by_the_seed() {
        let notes: Vec<_> = (0..200)
            .map(|step| {
                let note = Note {
                    pitch: 60,
                    start: step * TICKS_PER_SIXTEENTH,
                    length: TICKS_PER_SIXTEENTH,
                    velocity: 100,
                };
                (NoteId::new(step as u64), note)
            })
            .collect();
        let chances = |amount, seed| {
            let chosen = Chosen {
                notes: &notes,
                others: &[],
                picked: false,
                grid: GridSize::Sixteenth,
                end: 200 * TICKS_PER_SIXTEENTH,
                drums: true,
                seed,
                tempo: 120.0,
                key: None,
            };
            let outcome = reshape(&Tool::Chance { amount }, &chosen);
            assert!(outcome.changed.is_empty() && outcome.added.is_empty());
            outcome.chances
        };
        let half = chances(50, 7);
        assert_eq!(half.len(), 200);
        assert!(half.iter().all(|(_, chance)| (50..=100).contains(chance)));
        assert!(half.iter().any(|(_, chance)| *chance < 60));
        assert!(half.iter().any(|(_, chance)| *chance > 90));
        assert_eq!(half, chances(50, 7));
        assert_ne!(half, chances(50, 8));
        assert!(chances(0, 7).iter().all(|(_, chance)| *chance == 100));
    }
}

