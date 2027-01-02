//! Takes: what was recorded for one stretch of a song, time after time, and the best parts
//! chosen from them.
//!
//! A clip of sound can have takes. It is still one clip, which moves and is trimmed like any
//! other. Its **content** is the time that all of its takes share, in samples at one rate, and
//! the clip is a window onto that. Each take says where the start of its file is in the
//! content, which can be before it, because one file can hold many passes of a loop.
//!
//! What is heard is one take, or a **comp**: a list of regions, each of which says which take
//! plays from there on. A region ends where the next one starts, so there is never a gap. A
//! comp only refers to takes. It never cuts or copies them.

use std::ops::Range;
use std::sync::Arc;

use crate::{ClipId, Command, EditError, Song, SoundClip, SoundFile, SoundTimes, track};

/// Identifies a take among those of its clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TakeId(pub(crate) u64);

/// Identifies a comp among those of its clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompId(pub(crate) u64);

impl TakeId {
    /// The id with this number, for reading a saved song.
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn number(self) -> u64 {
        self.0
    }
}

impl CompId {
    /// The id with this number, for reading a saved song.
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn number(self) -> u64 {
        self.0
    }
}

/// Input that was lost while recording. Places are samples of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub at: u64,
    /// How many samples are silent in its place.
    pub silent: u64,
    /// How many were left out here, because the output lost as many.
    pub cut: u64,
}

/// What is known about how a take was recorded. With this, a wrong correction can be put right
/// without recording again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captured {
    /// The sample of the file that arrived while the song played the start of the take. Below
    /// 0 if that was before the file begins.
    pub place: i64,
    /// By how many samples the take was then moved to an earlier time, because the devices are
    /// late.
    pub correction: i64,
    pub gaps: Vec<Gap>,
    /// Samples of the file where the input reached full level.
    pub too_loud: Vec<u64>,
}

impl Captured {
    /// The most gaps, and the most places that are too loud.
    pub const MOST_PLACES: usize = 1_000;
}

/// What people say about a take.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TakeInfo {
    /// From 0 to [`MOST_STARS`](Self::MOST_STARS).
    pub stars: u8,
    /// Can be empty.
    pub remark: String,
}

impl TakeInfo {
    pub const MOST_STARS: u8 = 5;

    fn is_good(&self) -> bool {
        self.stars <= Self::MOST_STARS
            && (self.remark.is_empty() || SoundFile::is_good_name(&self.remark))
    }
}

/// One of the takes of a clip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Take {
    /// Takes can share one.
    pub sound: SoundFile,
    /// Where the first sample of its file is in the content.
    pub at: i64,
    /// The first sample of the file that belongs to this take. What is before it was recorded
    /// too, and can be shown.
    pub from: u64,
    /// How many samples of the file belong to it.
    pub length: u64,
    /// `None` if it was not recorded here.
    pub captured: Option<Arc<Captured>>,
    pub info: TakeInfo,
}

/// From where on a comp plays a take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    /// In the content. The first region of a comp starts at 0, and each goes on until the next.
    pub start: u64,
    pub take: TakeId,
    /// How much later than it was recorded it plays, in samples of the content. Below 0 is
    /// earlier.
    pub shift: i64,
    /// Added to the volume of the track, in decibels.
    pub gain_db: f32,
    /// Over how many samples it takes over from the region before it. They are half before
    /// its start and half after.
    pub fade: u64,
}

impl Region {
    /// The furthest that a region can be shifted, in seconds.
    pub const MOST_SHIFT_SECONDS: u32 = 2;
    /// The longest fade, in seconds.
    pub const LONGEST_FADE_SECONDS: u32 = 2;
    /// No region is shorter, in samples of the content.
    pub const SHORTEST: u64 = 64;

    fn sounds_like(&self, other: &Self) -> bool {
        (self.take, self.shift, self.gain_db) == (other.take, other.shift, other.gain_db)
    }
}

/// The best parts of some takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Comp {
    pub name: String,
    pub regions: Vec<Region>,
}

impl Comp {
    pub const MOST_REGIONS: usize = 1_000;

    /// All of one take.
    pub fn of(name: impl Into<String>, take: TakeId) -> Self {
        let region = Region {
            start: 0,
            take,
            shift: 0,
            gain_db: 0.0,
            fade: 0,
        };
        Self {
            name: name.into(),
            regions: vec![region],
        }
    }

    /// Which region is at this place in the content.
    pub fn region_at(&self, place: u64) -> usize {
        let after = self.regions.partition_point(|region| region.start <= place);
        after.saturating_sub(1)
    }

    /// Where a region is in the content. The last one has no end.
    pub fn range_of(&self, region: usize) -> Option<Range<u64>> {
        let start = self.regions.get(region)?.start;
        let end = self.regions.get(region + 1).map_or(u64::MAX, |r| r.start);
        Some(start..end)
    }

    /// The same, but with this take in this part of the content. Everything else stays as it
    /// is. `fade` is for the new boundaries.
    pub fn with_choice(&self, range: Range<u64>, take: TakeId, fade: u64) -> Self {
        if range.start >= range.end {
            return self.clone();
        }
        // So that none is too short, a neighbour that would be joins this one.
        let near = |a: u64, b: u64| a.abs_diff(b) < Region::SHORTEST;
        let starts = || self.regions.iter().map(|region| region.start);
        let snap = |place| starts().find(|start| near(*start, place)).unwrap_or(place);
        let (start, mut end) = (snap(range.start), snap(range.end));
        if end < start.saturating_add(Region::SHORTEST) {
            end = start.saturating_add(Region::SHORTEST);
            end = starts()
                .find(|s| *s > start && near(*s, end))
                .unwrap_or(end);
        }
        let new = Region {
            start,
            fade: if start == 0 { 0 } else { fade },
            ..Self::of("", take).regions[0]
        };
        let mut regions: Vec<_> = self.regions.clone();
        let after = self.regions.get(self.region_at(end)).copied();
        regions.retain(|region| !(start..=end).contains(&region.start));
        regions.push(new);
        if let Some(after) = after.filter(|_| end < u64::MAX) {
            let is_old = after.start == end;
            regions.push(Region {
                start: end,
                fade: if is_old { after.fade } else { fade },
                ..after
            });
        }
        regions.sort_by_key(|region| region.start);
        self.with_regions(regions)
    }

    /// The same with the start of a region somewhere else, as far as its neighbours let it. The
    /// region before it ends there. The first region cannot move.
    pub fn with_boundary(&self, region: usize, to: u64) -> Self {
        let mut regions = self.regions.clone();
        if region == 0 || region >= regions.len() {
            return self.clone();
        }
        let least = regions[region - 1].start + Region::SHORTEST;
        let next = regions.get(region + 1).map_or(u64::MAX, |next| next.start);
        let most = next.saturating_sub(Region::SHORTEST).max(least);
        regions[region].start = to.clamp(least, most);
        self.with_regions(regions)
    }

    /// The same with another take in a region, which keeps its edges.
    pub fn with_take(&self, region: usize, take: TakeId) -> Self {
        let mut regions = self.regions.clone();
        if let Some(region) = regions.get_mut(region) {
            (region.take, region.shift) = (take, 0);
        }
        self.with_regions(regions)
    }

    /// The same with the sound of a region this much later, beneath edges that stay.
    pub fn with_shift(&self, region: usize, shift: i64) -> Self {
        let mut regions = self.regions.clone();
        if let Some(region) = regions.get_mut(region) {
            region.shift = shift;
        }
        self.with_regions(regions)
    }

    /// Regions that sound as if they were one become one.
    fn with_regions(&self, regions: Vec<Region>) -> Self {
        let mut joined: Vec<Region> = Vec::with_capacity(regions.len());
        for region in regions {
            if !joined.last().is_some_and(|last| last.sounds_like(&region)) {
                joined.push(region);
            }
        }
        Self {
            name: self.name.clone(),
            regions: joined,
        }
    }

    /// Everything this much later in the content. What is then before it starts at 0.
    fn moved(&self, by: u64) -> Self {
        let later = |region: &Region| Region {
            start: region.start.saturating_add(by),
            ..*region
        };
        let mut regions: Vec<_> = self.regions.iter().map(later).collect();
        if let Some(first) = regions.first_mut() {
            first.start = 0;
        }
        Self {
            name: self.name.clone(),
            regions,
        }
    }
}

/// What a clip with takes plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Take(TakeId),
    Comp(CompId),
}

/// The takes of a clip, and what was made of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Takes {
    /// Of the content.
    pub(crate) sample_rate: u32,
    /// From the oldest to the newest. Never empty.
    pub(crate) all: Vec<(TakeId, Take)>,
    pub(crate) comps: Vec<(CompId, Comp)>,
    pub(crate) heard: Heard,
}

/// A stretch of one file that a clip plays.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundPart<'a> {
    /// `None` if the clip has no takes.
    pub take: Option<TakeId>,
    pub sound: &'a SoundFile,
    /// Where it is in the content of the clip. Parts are in order, and never overlap. Between
    /// two that do not touch, there is silence.
    pub content: Range<u64>,
    /// The sample of the file that plays at the start of `content`.
    pub from: u64,
    /// Added to the volume of the track, in decibels.
    pub gain_db: f32,
    /// Over how many samples of the content it takes over from the part before it, which it
    /// touches. They are half before its start and half after. 0 if it does not.
    pub fade: u64,
}

impl Takes {
    /// In one clip.
    pub const MOST: usize = 256;
    pub const MOST_COMPS: usize = 32;
    /// How long the fade between two regions is, unless someone changes it.
    pub const FADE_SECONDS: f64 = 0.01;
    /// How far from the start of the content a file can begin, in samples. This is over a month.
    const FURTHEST: i64 = 1 << 37;

    /// A first take, which is heard.
    pub fn new(sample_rate: u32, id: TakeId, take: Take) -> Self {
        Self {
            sample_rate,
            all: vec![(id, take)],
            comps: Vec::new(),
            heard: Heard::Take(id),
        }
    }

    /// Adds a take after the others. For reading a saved song. Checked when the clip joins a
    /// song.
    pub fn with_saved(mut self, id: TakeId, take: Take) -> Self {
        self.all.push((id, take));
        self
    }

    /// Adds a comp after the others, or replaces the one with this id. Checked when the clip
    /// joins a song.
    pub fn with_comp(mut self, id: CompId, comp: Comp) -> Self {
        match self.comps.iter_mut().find(|(other, _)| *other == id) {
            Some((_, old)) => *old = comp,
            None => self.comps.push((id, comp)),
        }
        self
    }

    /// Plays this instead. Checked when the clip joins a song.
    pub fn with_heard(mut self, heard: Heard) -> Self {
        self.heard = heard;
        self
    }

    /// The sample rate of the content. Its files can have others.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// From the oldest to the newest. There is always one.
    pub fn all(&self) -> impl Iterator<Item = (TakeId, &Take)> + '_ {
        self.all.iter().map(|(id, take)| (*id, take))
    }

    pub fn count(&self) -> usize {
        self.all.len()
    }

    pub fn take(&self, id: TakeId) -> Option<&Take> {
        self.all().find(|(other, _)| *other == id).map(|(_, t)| t)
    }

    /// In the order they were made.
    pub fn comps(&self) -> impl Iterator<Item = (CompId, &Comp)> + '_ {
        self.comps.iter().map(|(id, comp)| (*id, comp))
    }

    pub fn comp(&self, id: CompId) -> Option<&Comp> {
        self.comps().find(|(other, _)| *other == id).map(|(_, c)| c)
    }

    pub fn heard(&self) -> Heard {
        self.heard
    }

    /// An id that no take of this clip has.
    pub fn new_take_id(&self) -> TakeId {
        let last = self.all().map(|(id, _)| id.0).max();
        TakeId(last.map_or(0, |last| last.saturating_add(1)))
    }

    /// An id that no comp of this clip has.
    pub fn new_comp_id(&self) -> CompId {
        let last = self.comps().map(|(id, _)| id.0).max();
        CompId(last.map_or(0, |last| last.saturating_add(1)))
    }

    /// A name that no comp of this clip has.
    pub fn new_comp_name(&self) -> String {
        let is_free = |name: &String| self.comps().all(|(_, comp)| comp.name != *name);
        let mut names = (self.comps.len() + 1..).map(|n| format!("Best parts {n}"));
        names.find(is_free).unwrap_or_default()
    }

    /// The usual fade between two regions, in samples of the content.
    pub fn usual_fade(&self) -> u64 {
        (f64::from(self.sample_rate) * Self::FADE_SECONDS).round() as u64
    }

    /// How long the content is: until the last sample of any file.
    pub fn frames(&self) -> u64 {
        let ends = self.all.iter().map(|(_, take)| self.file_of(take).end);
        ends.max().unwrap_or(0).max(0) as u64
    }

    /// How many samples of the content one of this file's stands for.
    fn scale(&self, sound: &SoundFile) -> f64 {
        f64::from(self.sample_rate) / f64::from(sound.sample_rate.max(1))
    }

    /// So many samples of a file, in samples of the content.
    fn in_content(&self, sound: &SoundFile, frames: u64) -> i64 {
        if sound.sample_rate == self.sample_rate {
            return frames.min(i64::MAX as u64) as i64;
        }
        (frames as f64 * self.scale(sound)).round() as i64
    }

    /// Where the whole file of a take is in the content.
    fn file_of(&self, take: &Take) -> Range<i64> {
        let end = self.in_content(&take.sound, take.sound.frames);
        take.at..take.at.saturating_add(end)
    }

    /// Where a take itself is in the content. It can begin before it.
    pub fn place_of(&self, take: &Take) -> Range<i64> {
        let to = |frame| take.at.saturating_add(self.in_content(&take.sound, frame));
        to(take.from)..to(take.from.saturating_add(take.length))
    }

    /// Where a take can be heard by itself. What was recorded before and after it counts too if
    /// no other take reaches further, so that an edge of the clip can be drawn out over it.
    fn reach_of(&self, take: &Take) -> Range<i64> {
        // Passes of one loop can be a sample apart, because each place is rounded.
        let near = i64::from(self.sample_rate / 100);
        let (own, file) = (self.place_of(take), self.file_of(take));
        let places = || self.all.iter().map(|(_, take)| self.place_of(take));
        let first = places().map(|place| place.start).min().unwrap_or(0);
        let last = places().map(|place| place.end).max().unwrap_or(0);
        let is_first = own.start <= first.saturating_add(near);
        let is_last = own.end.saturating_add(near) >= last;
        let start = if is_first { file.start } else { own.start };
        let end = if is_last { file.end } else { own.end };
        start..end
    }

    /// A part of the file of a take, in this part of the content. `None` if there is none.
    fn part<'a>(
        &'a self,
        id: TakeId,
        take: &'a Take,
        region: &Region,
        within: Range<i64>,
    ) -> Option<SoundPart<'a>> {
        let file = self.file_of(take);
        let start = within.start.max(file.start.saturating_add(region.shift));
        let end = within.end.min(file.end.saturating_add(region.shift));
        if start >= end || start < 0 {
            return None;
        }
        let into = start - region.shift - take.at;
        let from = if take.sound.sample_rate == self.sample_rate {
            into as u64
        } else {
            (into as f64 / self.scale(&take.sound)).round() as u64
        };
        Some(SoundPart {
            take: Some(id),
            sound: &take.sound,
            content: start as u64..end as u64,
            from: from.min(take.sound.frames),
            gain_db: region.gain_db,
            fade: if start == within.start {
                region.fade
            } else {
                0
            },
        })
    }

    /// What one take plays in this part of the content.
    fn parts_of_take(&self, id: TakeId, window: &Range<u64>) -> Vec<SoundPart<'_>> {
        let Some(take) = self.take(id) else {
            return Vec::new();
        };
        let reach = self.reach_of(take);
        let start = reach.start.max(window.start as i64);
        let within = start..reach.end.min(window.end as i64);
        let whole = Comp::of("", id).regions[0];
        self.part(id, take, &whole, within).into_iter().collect()
    }

    fn parts_of_comp(&self, comp: &Comp, window: &Range<u64>) -> Vec<SoundPart<'_>> {
        let mut parts: Vec<SoundPart<'_>> = Vec::new();
        for (place, region) in comp.regions.iter().enumerate() {
            let (Some(range), Some(take)) = (comp.range_of(place), self.take(region.take)) else {
                continue;
            };
            let start = range.start.max(window.start) as i64;
            let within = start..range.end.min(window.end) as i64;
            let Some(mut part) = self.part(region.take, take, region, within) else {
                continue;
            };
            let touches = |before: &SoundPart<'_>| before.content.end == part.content.start;
            if !parts.last().is_some_and(touches) {
                part.fade = 0;
            }
            parts.push(part);
        }
        // The fades at both ends of a part must not run into each other.
        let lengths = parts.iter().map(|p| p.content.end - p.content.start);
        let lengths: Vec<_> = lengths.collect();
        for (place, part) in parts.iter_mut().enumerate().skip(1) {
            part.fade = part.fade.min(lengths[place - 1]).min(lengths[place]);
        }
        parts
    }

    /// The same, with this take after the others. Returns its id too. It is not heard yet.
    pub fn with_new(&self, take: Take) -> (Self, TakeId) {
        let id = self.new_take_id();
        (self.clone().with_saved(id, take), id)
    }

    /// The same with everything this much later in the content.
    pub(crate) fn moved(&self, by: u64) -> Self {
        let mut new = self.clone();
        for (_, take) in &mut new.all {
            take.at = take.at.saturating_add(by.min(i64::MAX as u64) as i64);
        }
        for (_, comp) in &mut new.comps {
            *comp = comp.moved(by);
        }
        new
    }

    /// Plays this take in this part of the content, and everything else as before. The part is
    /// cut down to where the take is, so that this never leaves a gap. If a comp is heard, this
    /// changes it, and otherwise it makes a new one. `None` if the take is not there.
    pub fn choose(&self, range: Range<u64>, take: TakeId) -> Option<(CompId, Comp)> {
        let place = self.place_of(self.take(take)?);
        let start = range.start.max(place.start.max(0) as u64);
        let end = range.end.min(place.end.max(0) as u64);
        if start >= end {
            return None;
        }
        let (id, comp) = match self.heard {
            Heard::Comp(id) => (id, self.comp(id)?.clone()),
            Heard::Take(heard) => {
                let comp = Comp::of(self.new_comp_name(), heard);
                (self.new_comp_id(), comp)
            }
        };
        Some((id, comp.with_choice(start..end, take, self.usual_fade())))
    }

    /// Hears a take that was just added: all of it if it fills this part of the content, and
    /// otherwise a comp that has it where it is.
    pub(crate) fn hearing_new(self, id: TakeId, window: &Range<u64>) -> Self {
        let Some(take) = self.take(id) else {
            return self;
        };
        let near = i64::from(self.sample_rate / 100);
        let place = self.place_of(take);
        let fills = place.start <= (window.start as i64).saturating_add(near)
            && place.end.saturating_add(near) >= window.end as i64;
        if fills {
            return self.with_heard(Heard::Take(id));
        }
        match self.choose(window.clone(), id) {
            Some((comp, chosen)) => self.with_comp(comp, chosen).with_heard(Heard::Comp(comp)),
            None => self,
        }
    }

    /// Whether something that can be heard needs this take: a comp, or the clip itself.
    pub fn is_used(&self, id: TakeId) -> bool {
        let in_comp = |(_, comp): &(CompId, Comp)| comp.regions.iter().any(|r| r.take == id);
        self.heard == Heard::Take(id) || self.comps.iter().any(in_comp)
    }

    /// The same without this take. Where a comp had it, a neighbour goes on instead. `None` if
    /// it is the only one, or is not there.
    pub fn without(&self, id: TakeId) -> Option<Self> {
        if self.count() < 2 || self.take(id).is_none() {
            return None;
        }
        let mut new = self.clone();
        new.all.retain(|(other, _)| *other != id);
        let newest = new.all.last()?.0;
        for (_, comp) in &mut new.comps {
            let mut regions = comp.regions.clone();
            regions.retain(|region| region.take != id);
            match regions.first_mut() {
                Some(first) => (first.start, first.fade) = (0, 0),
                None => regions = Comp::of("", newest).regions,
            }
            *comp = comp.with_regions(regions);
        }
        if new.heard == Heard::Take(id) {
            new.heard = Heard::Take(newest);
        }
        Some(new)
    }

    /// The same without the takes that nothing needs and that have no star, and which those
    /// are. Nothing that is heard changes, and the files stay where they are.
    pub fn tidied(&self) -> (Self, Vec<TakeId>) {
        let is_spare = |(id, take): &(TakeId, Take)| take.info.stars == 0 && !self.is_used(*id);
        let spare: Vec<_> = self
            .all
            .iter()
            .filter(|t| is_spare(t))
            .map(|t| t.0)
            .collect();
        let mut new = self.clone();
        new.all.retain(|(id, _)| !spare.contains(id));
        (new, spare)
    }

    /// How many numbers a saved song needs for these, beside the takes themselves.
    pub(crate) fn details(&self) -> usize {
        let captured = self
            .all
            .iter()
            .filter_map(|(_, take)| take.captured.as_ref());
        let places = captured.map(|captured| captured.gaps.len() + captured.too_loud.len());
        let regions = self.comps.iter().map(|(_, comp)| comp.regions.len());
        places.chain(regions).sum()
    }

    /// As much of these as a clip may have, for reading a damaged song. Something else is heard
    /// if that is not there. `None` if no take is left.
    pub fn mended(
        sample_rate: u32,
        takes: Vec<(TakeId, Take)>,
        comps: Vec<(CompId, Comp)>,
        heard: Option<Heard>,
    ) -> Option<Self> {
        let mut made: Option<Self> = None;
        for (id, take) in takes {
            let new = match &made {
                Some(made) => made.clone().with_saved(id, take),
                None => Self::new(sample_rate, id, take),
            };
            if new.check().is_ok() {
                made = Some(new);
            }
        }
        let mut made = made?;
        made.heard = Heard::Take(made.all.last()?.0);
        for (id, comp) in comps {
            let has = |region: &Region| made.take(region.take).is_some();
            let mut regions: Vec<_> = comp.regions.iter().copied().filter(has).collect();
            if let Some(first) = regions.first_mut() {
                (first.start, first.fade) = (0, 0);
            }
            let is_new = made.comps.iter().all(|(other, _)| *other < id);
            let new = made.clone().with_comp(id, comp.with_regions(regions));
            if is_new && new.check().is_ok() {
                made = new;
            }
        }
        if let Some(heard) = heard {
            let new = made.clone().with_heard(heard);
            if new.check().is_ok() {
                made = new;
            }
        }
        Some(made)
    }

    /// Whether a clip may have these.
    fn check(&self) -> Result<(), EditError> {
        let bad = Err(EditError::BadTakes);
        if self.all.len() > Self::MOST || self.comps.len() > Self::MOST_COMPS {
            return Err(EditError::TooManyTakes);
        }
        let is_there = match self.heard {
            Heard::Take(id) => self.take(id).is_some(),
            Heard::Comp(id) => self.comp(id).is_some(),
        };
        // Each new one gets a higher number.
        let has_twins = self.all.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || self.comps.windows(2).any(|pair| pair[0].0 >= pair[1].0);
        // The next one needs an id too.
        let is_last = self.all.iter().any(|(id, _)| id.0 == u64::MAX)
            || self.comps.iter().any(|(id, _)| id.0 == u64::MAX);
        if self.all.is_empty() || self.sample_rate == 0 || !is_there || has_twins || is_last {
            return bad;
        }
        for (_, take) in &self.all {
            if take.sound.frames > Song::LONGEST_SOUND {
                return Err(EditError::SoundTooLong);
            }
            let captured = take.captured.as_deref();
            if captured.is_some_and(|c| c.gaps.len().max(c.too_loud.len()) > Captured::MOST_PLACES)
            {
                return bad;
            }
            let end = take.from.checked_add(take.length);
            let good = take.sound.is_good()
                && take.length > 0
                && end.is_some_and(|end| end <= take.sound.frames)
                && (-Self::FURTHEST..=Self::FURTHEST).contains(&take.at)
                && take.info.is_good();
            if !good {
                return bad;
            }
        }
        let good = |(_, comp): &(CompId, Comp)| self.allows(comp);
        if !self.comps.iter().all(good) {
            return bad;
        }
        Ok(())
    }

    /// Whether this could be one of its comps.
    fn allows(&self, comp: &Comp) -> bool {
        let seconds = |count: u32| u64::from(self.sample_rate) * u64::from(count);
        let starts_at_0 = comp.regions.first().is_some_and(|first| first.start == 0);
        let in_order = |pair: &[Region]| {
            let least = pair[0].start.checked_add(Region::SHORTEST);
            least.is_some_and(|least| least <= pair[1].start)
        };
        SoundFile::is_good_name(&comp.name)
            && starts_at_0
            && comp.regions.len() <= Comp::MOST_REGIONS
            && comp.regions.windows(2).all(in_order)
            && comp.regions.iter().all(|region| {
                self.take(region.take).is_some()
                    && region.start <= Self::FURTHEST as u64
                    && region.shift.unsigned_abs() <= seconds(Region::MOST_SHIFT_SECONDS)
                    && region.fade <= seconds(Region::LONGEST_FADE_SECONDS)
                    && track::checked_volume(region.gain_db).is_some()
            })
    }
}

impl SoundClip {
    /// Part of one file.
    pub fn new(sound: SoundFile, times: SoundTimes) -> Self {
        Self {
            sound,
            times,
            takes: None,
        }
    }

    /// A window onto these takes. Its `sound` is that of the first one.
    pub fn with_takes(takes: Takes, times: SoundTimes) -> Option<Self> {
        let (_, first) = takes.all.first()?;
        Some(Self {
            sound: first.sound.clone(),
            times,
            takes: Some(Arc::new(takes)),
        })
    }

    /// The sample rate of its content, in which its [`times`](Self::times) are.
    pub fn sample_rate(&self) -> u32 {
        let takes = self.takes.as_ref();
        takes.map_or(self.sound.sample_rate, |takes| takes.sample_rate)
    }

    /// How long its content is. No window onto it goes further.
    pub fn content_frames(&self) -> u64 {
        let takes = self.takes.as_ref();
        takes.map_or(self.sound.frames, |takes| takes.frames())
    }

    /// Every file that it can play. Some can be there more than once.
    pub fn files(&self) -> impl Iterator<Item = &SoundFile> + '_ {
        let takes = self.takes.iter().flat_map(|takes| &takes.all);
        let own = self.takes.is_none().then_some(&self.sound);
        own.into_iter().chain(takes.map(|(_, take)| &take.sound))
    }

    /// The files that can be heard now. Some can be there more than once.
    pub fn heard(&self) -> Vec<&SoundFile> {
        let parts = self.parts(None).into_iter();
        parts.map(|part| part.sound).collect()
    }

    /// The first file that is heard, and its sample that would play where the clip starts. This
    /// is enough to draw a clip that plays one file.
    pub fn drawn(&self) -> (&SoundFile, u64) {
        let parts = self.parts(None);
        let first = parts.into_iter().next();
        first.map_or((&self.sound, self.times.from), |part| {
            let before = part.content.start - self.times.from;
            (part.sound, part.from.saturating_sub(before))
        })
    }

    /// What it plays, in order: the take or the comp that is chosen, or this take `alone`.
    pub fn parts(&self, alone: Option<TakeId>) -> Vec<SoundPart<'_>> {
        let SoundTimes { from, length, .. } = self.times;
        let window = from..from.saturating_add(length);
        let Some(takes) = &self.takes else {
            return vec![SoundPart {
                take: None,
                sound: &self.sound,
                content: window,
                from,
                gain_db: 0.0,
                fade: 0,
            }];
        };
        match (alone, takes.heard) {
            (Some(id), _) | (None, Heard::Take(id)) => takes.parts_of_take(id, &window),
            (None, Heard::Comp(id)) => {
                let comp = takes.comp(id);
                comp.map_or_else(Vec::new, |comp| takes.parts_of_comp(comp, &window))
            }
        }
    }

    /// The same clip with takes, if it has none yet: what it plays now becomes the first.
    pub fn as_takes(&self) -> Takes {
        if let Some(takes) = &self.takes {
            return Takes::clone(takes);
        }
        let take = Take {
            sound: self.sound.clone(),
            at: 0,
            from: self.times.from,
            length: self.times.length,
            captured: None,
            info: TakeInfo::default(),
        };
        Takes::new(self.sound.sample_rate, TakeId(0), take)
    }

    /// A clip at the same place with only this take, such as for a track of its own.
    pub fn with_only(&self, id: TakeId) -> Option<Self> {
        let takes = self.takes.as_ref()?;
        let take = takes.take(id)?;
        let only = Takes::new(takes.sample_rate, id, take.clone());
        let (from, end) = (self.times.from, self.times.from + self.times.length);
        // The window must end within what is left.
        let length = end.min(only.frames()).checked_sub(from)?;
        Self::with_takes(
            only,
            SoundTimes {
                length,
                ..self.times
            },
        )
    }

    /// The same clip with another file in place of this one, wherever it has it. `None` if it
    /// does not, or if the new one is too short.
    pub fn with_file(&self, old: &str, new: &SoundFile) -> Option<Self> {
        let mut clip = self.clone();
        if let Some(takes) = &mut clip.takes {
            let takes = Arc::make_mut(takes);
            let its = takes.all.iter_mut().map(|(_, take)| take);
            its.filter(|take| take.sound.file == old)
                .for_each(|take| take.sound = new.clone());
            clip.sound = takes.all.first()?.1.sound.clone();
        } else if clip.sound.file == old {
            clip.sound = new.clone();
        }
        (clip != *self && clip.check().is_ok()).then_some(clip)
    }

    pub(crate) fn check_takes(&self) -> Result<(), EditError> {
        let Some(takes) = &self.takes else {
            return Ok(());
        };
        takes.check()?;
        let is_first = takes
            .all
            .first()
            .is_some_and(|(_, t)| t.sound == self.sound);
        is_first.then_some(()).ok_or(EditError::BadTakes)
    }

    fn takes_mut(&mut self) -> Result<&mut Takes, EditError> {
        let takes = self.takes.as_mut().ok_or(EditError::MissingTake)?;
        Ok(Arc::make_mut(takes))
    }
}

impl Song {
    /// In all of the clips together.
    pub const MOST_TAKES: usize = 4_096;
    /// The regions, gaps and places that are too loud of all those takes together. This keeps
    /// the file small enough to be read again.
    pub const MOST_TAKE_DETAILS: usize = 100_000;

    fn sound_clip_mut(&mut self, id: ClipId) -> Result<&mut SoundClip, EditError> {
        let (track, place) = self.find_sound_clip(id).ok_or(EditError::MissingClip)?;
        Ok(&mut self.tracks[track].1.sound_clips[place].1)
    }

    pub(crate) fn set_sound_clip(
        &mut self,
        id: ClipId,
        clip: SoundClip,
    ) -> Result<Command, EditError> {
        let (track, _) = self.find_sound_clip(id).ok_or(EditError::MissingClip)?;
        let new = [(id, clip)];
        self.check_sound_clips(new.iter(), Some(id))?;
        let [(id, clip)] = new;
        self.check_start(track, clip.times.start, Some(id))?;
        let clips = &mut self.tracks[track].1.sound_clips;
        let place = clips.iter().position(|(other, _)| *other == id);
        let (_, old) = clips.remove(place.ok_or(EditError::MissingClip)?);
        self.tracks[track].1.insert_sound_clip(id, clip);
        Ok(Command::SetSoundClip(id, Box::new(old)))
    }

    pub(crate) fn set_comp(
        &mut self,
        clip: ClipId,
        id: CompId,
        comp: Option<Comp>,
    ) -> Result<Command, EditError> {
        let clips = self.all_sound_clips();
        let takes = clips.filter_map(|(_, clip)| clip.takes.as_ref());
        let details: usize = takes.map(|takes| takes.details()).sum();
        let takes = self.sound_clip_mut(clip)?.takes_mut()?;
        let now = takes.comp(id).map_or(0, |comp| comp.regions.len());
        let new = comp.as_ref().map_or(0, |comp| comp.regions.len());
        let place = takes.comps.iter().position(|(other, _)| *other == id);
        let old = match (place, comp) {
            (_, Some(comp)) if !takes.allows(&comp) || id.0 == u64::MAX => {
                return Err(EditError::BadTakes);
            }
            (_, Some(_)) if new > now && details - now + new > Self::MOST_TAKE_DETAILS => {
                return Err(EditError::TooManyTakes);
            }
            (None, Some(_)) if takes.comps.len() >= Takes::MOST_COMPS => {
                return Err(EditError::TooManyTakes);
            }
            (Some(place), Some(comp)) => Some(std::mem::replace(&mut takes.comps[place].1, comp)),
            (None, Some(comp)) => {
                // In order of their ids, so that one that comes back is where it was.
                let at = takes.comps.partition_point(|(other, _)| *other < id);
                takes.comps.insert(at, (id, comp));
                None
            }
            (Some(_), None) if takes.heard == Heard::Comp(id) => return Err(EditError::BadTakes),
            (Some(place), None) => Some(takes.comps.remove(place).1),
            (None, None) => return Err(EditError::MissingTake),
        };
        Ok(Command::SetComp(clip, id, old.map(Box::new)))
    }

    pub(crate) fn hear(&mut self, clip: ClipId, heard: Heard) -> Result<Command, EditError> {
        let takes = self.sound_clip_mut(clip)?.takes_mut()?;
        let is_there = match heard {
            Heard::Take(id) => takes.take(id).is_some(),
            Heard::Comp(id) => takes.comp(id).is_some(),
        };
        if !is_there {
            return Err(EditError::MissingTake);
        }
        Ok(Command::Hear(
            clip,
            std::mem::replace(&mut takes.heard, heard),
        ))
    }

    pub(crate) fn change_take(
        &mut self,
        clip: ClipId,
        id: TakeId,
        info: TakeInfo,
    ) -> Result<Command, EditError> {
        let takes = self.sound_clip_mut(clip)?.takes_mut()?;
        let take = takes.all.iter_mut().find(|(other, _)| *other == id);
        let (_, take) = take.ok_or(EditError::MissingTake)?;
        if !info.is_good() {
            return Err(EditError::BadTakes);
        }
        let old = std::mem::replace(&mut take.info, info);
        Ok(Command::ChangeTake(clip, id, old))
    }

    /// The commands that play this take in this part of a clip's content, and everything else
    /// as before: see [`Takes::choose`].
    pub fn choose_take(
        &self,
        clip: ClipId,
        range: Range<u64>,
        take: TakeId,
    ) -> Result<Vec<Command>, EditError> {
        let takes = self.sound_clip(clip).ok_or(EditError::MissingClip)?;
        let takes = takes.takes.as_ref().ok_or(EditError::MissingTake)?;
        let chosen = takes.choose(range, take).ok_or(EditError::MissingTake)?;
        let (id, comp) = chosen;
        let mut commands = vec![Command::SetComp(clip, id, Some(Box::new(comp)))];
        if takes.heard != Heard::Comp(id) {
            commands.push(Command::Hear(clip, Heard::Comp(id)));
        }
        Ok(commands)
    }
}

#[cfg(test)]
pub(crate) mod tests;
