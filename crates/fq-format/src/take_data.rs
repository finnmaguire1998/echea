//! The takes and comps of a clip of sound, as they are saved.
//!
//! Each is one list on one line, within the object of its clip. So whatever else is damaged, a
//! line that is whole can still be used.

use std::sync::Arc;

use fq_model::{
    Captured, Comp, CompId, Gap, Heard, Region, SoundFile, Take, TakeId, TakeInfo, Takes,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// One line. Its first item is an id.
type Line = Vec<Value>;

/// Part of the object of a clip. All of it is left out for a clip without takes.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct TakesData {
    /// The sample rate of the time that the takes share. The places in the clip are in this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content_rate: Option<u32>,
    /// What plays: one of these is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hears_take: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hears_comp: Option<u64>,
    /// Each has an id, a file in `media/`, its name, its sample rate, how many samples it has,
    /// where the file starts in the content, the first of its samples that belong to the take,
    /// how many do, a number of stars, and a remark.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    takes: Vec<Line>,
    /// How those takes were recorded, for each where that is known: the take, its place in the
    /// file, the correction, how many gaps there are, three numbers for each gap, and then every
    /// sample that is too loud.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    captured: Vec<Line>,
    /// Each has an id and a name. Then come five numbers for each region: its start, its take,
    /// its shift, its volume in decibels, and its fade.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    comps: Vec<Line>,
}

/// Everything that could be read from some lines.
#[derive(Default)]
struct Found {
    takes: Vec<(TakeId, Take)>,
    captured: Vec<(TakeId, Captured)>,
    comps: Vec<(CompId, Comp)>,
    /// How many could not be.
    lost: usize,
}

impl Found {
    /// The lines differ in the types of their second and third item, so nothing else needs to
    /// say what they are.
    fn read(lines: impl Iterator<Item = Option<Line>>) -> Self {
        let mut found = Self::default();
        for line in lines {
            let line = line.unwrap_or_default();
            let is_text = |place: usize| line.get(place).is_some_and(Value::is_string);
            let is_good = match (is_text(1), is_text(2)) {
                (true, true) => take(&line).map(|take| found.takes.push(take)),
                (true, false) => comp(&line).map(|comp| found.comps.push(comp)),
                _ => captured(&line).map(|captured| found.captured.push(captured)),
            };
            found.lost += usize::from(is_good.is_none());
        }
        for (id, captured) in std::mem::take(&mut found.captured) {
            match found.takes.iter_mut().find(|(take, _)| *take == id) {
                Some((_, take)) => take.captured = Some(Arc::new(captured)),
                None => found.lost += 1,
            }
        }
        found
    }
}

impl TakesData {
    pub fn new(takes: Option<&Takes>) -> Self {
        let Some(takes) = takes else {
            return Self::default();
        };
        let (hears_take, hears_comp) = match takes.heard() {
            Heard::Take(id) => (Some(id.number()), None),
            Heard::Comp(id) => (None, Some(id.number())),
        };
        let captured = takes.all().filter_map(|(id, take)| {
            let captured = take.captured.as_ref()?;
            let mut line = vec![
                json!(id.number()),
                json!(captured.place),
                json!(captured.correction),
                json!(captured.gaps.len()),
            ];
            for gap in &captured.gaps {
                line.extend([gap.at, gap.silent, gap.cut].map(Value::from));
            }
            line.extend(captured.too_loud.iter().map(|at| json!(at)));
            Some(line)
        });
        Self {
            content_rate: Some(takes.sample_rate()),
            hears_take,
            hears_comp,
            takes: takes.all().map(|(id, take)| take_line(id, take)).collect(),
            captured: captured.collect(),
            comps: takes
                .comps()
                .map(|(id, comp)| comp_line(id, comp))
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        // Something that is left of them means that the rest is damaged.
        let has_what = self.hears_take.is_some() || self.hears_comp.is_some();
        self.takes.is_empty() && self.content_rate.is_none() && !has_what
    }

    /// `None` if any of it cannot be read. The rest is checked when it joins a song.
    pub fn takes(self) -> Option<Takes> {
        let heard = heard(self.hears_take, self.hears_comp)?;
        let lines = self.takes.into_iter().chain(self.captured);
        let found = Found::read(lines.chain(self.comps).map(Some));
        if found.lost > 0 {
            return None;
        }
        let mut all = found.takes.into_iter();
        let (id, first) = all.next()?;
        let takes = Takes::new(self.content_rate?, id, first);
        let takes = all.fold(takes, |takes, (id, take)| takes.with_saved(id, take));
        let mut comps = found.comps.into_iter();
        let takes = comps.try_fold(takes, |takes, (id, comp)| {
            let is_new = takes.comp(id).is_none();
            is_new.then(|| takes.with_comp(id, comp))
        })?;
        Some(takes.with_heard(heard))
    }
}

/// As many of the takes as can be used, from the object of a damaged clip. `None` if there are
/// none.
pub fn mended(clip: &Value) -> Option<Takes> {
    let lists = clip.as_object()?.values().filter_map(Value::as_array);
    let lines = lists.flatten().map(|line| line.as_array().cloned());
    let mut found = Found::read(lines);
    found.takes.sort_by_key(|(id, _)| *id);
    found.comps.sort_by_key(|(id, _)| *id);
    let number = |name| clip.get(name).and_then(Value::as_u64);
    let rate = number("content_rate").and_then(|rate| u32::try_from(rate).ok());
    let rate = rate.filter(|rate| *rate > 0);
    let rate = rate.or(found.takes.first().map(|(_, take)| take.sound.sample_rate))?;
    let heard = heard(number("hears_take"), number("hears_comp"));
    Takes::mended(rate, found.takes, found.comps, heard)
}

/// Every line of the object of a clip that is whole, where the object itself is not. Each line
/// that is not leaves a `null`. An object without takes is empty.
pub fn rescued(object: &str) -> Value {
    let mut fields = Map::new();
    let mut lists: Vec<Value> = Vec::new();
    for line in object.lines() {
        let line = line.trim();
        let line = line.strip_suffix(',').unwrap_or(line);
        let field: Option<Map<String, Value>> = serde_json::from_str(&format!("{{{line}}}")).ok();
        if let Some(field) = field {
            fields.extend(field);
        } else if line.starts_with('[') || line.matches(", ").count() > 2 {
            lists.push(serde_json::from_str(line).unwrap_or_default());
        }
    }
    if lists.is_empty() {
        return Value::default();
    }
    fields.insert("takes".into(), lists.into());
    fields.into()
}

fn heard(take: Option<u64>, comp: Option<u64>) -> Option<Heard> {
    match (take, comp) {
        (Some(id), None) => Some(Heard::Take(TakeId::new(id))),
        (None, Some(id)) => Some(Heard::Comp(CompId::new(id))),
        _ => None,
    }
}

fn take_line(id: TakeId, take: &Take) -> Line {
    vec![
        json!(id.number()),
        json!(take.sound.file),
        json!(take.sound.name),
        json!(take.sound.sample_rate),
        json!(take.sound.frames),
        json!(take.at),
        json!(take.from),
        json!(take.length),
        json!(take.info.stars),
        json!(take.info.remark),
    ]
}

fn take(line: &[Value]) -> Option<(TakeId, Take)> {
    let [
        id,
        file,
        name,
        sample_rate,
        frames,
        at,
        from,
        length,
        stars,
        remark,
    ] = line
    else {
        return None;
    };
    let take = Take {
        sound: SoundFile {
            file: file.as_str()?.into(),
            name: name.as_str()?.into(),
            sample_rate: sample_rate.as_u64()?.try_into().ok()?,
            frames: frames.as_u64()?,
        },
        at: at.as_i64()?,
        from: from.as_u64()?,
        length: length.as_u64()?,
        captured: None,
        info: TakeInfo {
            stars: stars.as_u64()?.try_into().ok()?,
            remark: remark.as_str()?.into(),
        },
    };
    Some((TakeId::new(id.as_u64()?), take))
}

fn captured(line: &[Value]) -> Option<(TakeId, Captured)> {
    let [id, place, correction, gaps, places @ ..] = line else {
        return None;
    };
    let places: Option<Vec<u64>> = places.iter().map(Value::as_u64).collect();
    let places = places?;
    let end = usize::try_from(gaps.as_u64()?).ok()?.checked_mul(3)?;
    let (gaps, too_loud) = places.split_at_checked(end)?;
    let (gaps, _) = gaps.as_chunks::<3>();
    let gap = |[at, silent, cut]: &[u64; 3]| Gap {
        at: *at,
        silent: *silent,
        cut: *cut,
    };
    let captured = Captured {
        place: place.as_i64()?,
        correction: correction.as_i64()?,
        gaps: gaps.iter().map(gap).collect(),
        too_loud: too_loud.to_vec(),
    };
    Some((TakeId::new(id.as_u64()?), captured))
}

pub fn comp_line(id: CompId, comp: &Comp) -> Line {
    let mut line = vec![json!(id.number()), json!(comp.name)];
    for region in &comp.regions {
        // The shortest text that is this number and no other. The next larger type of number
        // would show what it cannot hold exactly.
        let gain: f64 = region.gain_db.to_string().parse().unwrap_or_default();
        line.extend([
            json!(region.start),
            json!(region.take.number()),
            json!(region.shift),
            json!(gain),
            json!(region.fade),
        ]);
    }
    line
}

/// The comp that [`comp_line`] wrote.
pub fn comp(line: &[Value]) -> Option<(CompId, Comp)> {
    let [id, name, regions @ ..] = line else {
        return None;
    };
    let (regions, []) = regions.as_chunks::<5>() else {
        return None;
    };
    let region = |[start, take, shift, gain, fade]: &[Value; 5]| {
        Some(Region {
            start: start.as_u64()?,
            take: TakeId::new(take.as_u64()?),
            shift: shift.as_i64()?,
            gain_db: gain.as_f64()? as f32,
            fade: fade.as_u64()?,
        })
    };
    let regions: Option<Vec<_>> = regions.iter().map(region).collect();
    let comp = Comp {
        name: name.as_str()?.into(),
        regions: regions?,
    };
    Some((CompId::new(id.as_u64()?), comp))
}
