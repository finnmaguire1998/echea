//! The songs of a release, their settings, and the file that keeps them.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use fq_devices::{compressor, effect_presets::effect_presets, equaliser, limiter, utility};
use fq_engine::device::ParameterId;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};

/// The most songs that a release can have.
pub const MOST_SONGS: usize = 30;

/// The place of each effect in [`Song::effects`]. The sound goes through them in this order.
pub const EQUALISER: usize = 0;
pub const COMPRESSOR: usize = 1;
pub const UTILITY: usize = 2;
pub const LIMITER: usize = 3;

/// The type of the effect in each place.
pub const EFFECTS: [&str; 4] = [equaliser::ID, compressor::ID, utility::ID, limiter::ID];

/// Raise it when an older version could no longer read the file, or would get it wrong.
const VERSION: u64 = 1;

/// What a newer version of the app stored beside what this one knows. It is written back.
type Other = Map<String, Value>;

/// Songs that come out together, and should sound as if they belong together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub name: String,
    pub aim: Aim,
    /// At most [`MOST_SONGS`], each with its own id.
    pub songs: Vec<Song>,
    #[serde(flatten)]
    other: Other,
}

/// How loud the songs of a release should be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Aim {
    Gentle,
    #[default]
    Balanced,
    Loud,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Song {
    /// Names it in its release, wherever it is in the list.
    pub id: u64,
    pub name: String,
    pub from: Source,
    /// How much louder than the aim it should be, in dB, from -6 to 3.
    #[serde(serialize_with = "a_number")]
    pub beside_db: f32,
    /// One for each of [`EFFECTS`].
    pub effects: [EffectSettings; 4],
    #[serde(flatten)]
    other: Other,
}

/// Where the mix of a song comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    File(PathBuf),
    /// A song of Echea's: its folder, and the permanent id of the song in it.
    Echea {
        song: PathBuf,
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectSettings {
    /// The type of the effect. One that does not belong in its place was made by a newer
    /// version. It is kept, and the sound goes past it.
    pub kind: String,
    pub on: bool,
    /// By the permanent number of each control, as Echea's songs store them. A control that is
    /// not here is at its default.
    #[serde(serialize_with = "numbers")]
    pub values: BTreeMap<u32, f32>,
    #[serde(flatten)]
    other: Other,
}

/// Why the bytes are not a release that this version can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    Damaged,
    /// A newer version of the app made it.
    Newer,
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Damaged => "This release is damaged and cannot be opened.",
            Self::Newer => {
                "This release was made by a newer version of this app. \
                 Update the app to open it. The release has not been changed."
            }
        })
    }
}

impl std::error::Error for Unreadable {}

impl Aim {
    pub const ALL: [Self; 3] = [Self::Gentle, Self::Balanced, Self::Loud];

    /// In LUFS.
    pub fn loudness(self) -> f32 {
        match self {
            Self::Gentle => -16.0,
            Self::Balanced => -14.0,
            Self::Loud => -11.0,
        }
    }
}

impl Release {
    /// Without any songs.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            aim: Aim::default(),
            songs: Vec::new(),
            other: Other::new(),
        }
    }

    /// Opens what [`write`](Self::write) gave, perhaps long ago or in another version.
    pub fn read(bytes: &[u8]) -> Result<Self, Unreadable> {
        let Ok(Value::Object(mut all)) = serde_json::from_slice(bytes) else {
            return Err(Unreadable::Damaged);
        };
        // Before anything else, because the rest may look different in a newer one.
        match all.remove("version").as_ref().and_then(Value::as_u64) {
            None | Some(0) => return Err(Unreadable::Damaged),
            Some(version) if version > VERSION => return Err(Unreadable::Newer),
            Some(_) => {}
        }
        let release: Self =
            serde_json::from_value(Value::Object(all)).map_err(|_| Unreadable::Damaged)?;
        if release.makes_sense() {
            Ok(release)
        } else {
            Err(Unreadable::Damaged)
        }
    }

    fn makes_sense(&self) -> bool {
        let ids: BTreeSet<_> = self.songs.iter().map(|song| song.id).collect();
        // A number too big for an `f32` becomes infinite.
        let numbers = self.songs.iter().all(|song| {
            let mut values = song
                .effects
                .iter()
                .flat_map(|effect| effect.values.values());
            song.beside_db.is_finite() && values.all(|value| value.is_finite())
        });
        self.songs.len() <= MOST_SONGS && ids.len() == self.songs.len() && numbers
    }

    /// The file, as text that people can read. It leaves out values that are not finite.
    ///
    /// # Panics
    ///
    /// If the path of a song is not Unicode, which cannot happen on a Mac.
    pub fn write(&self) -> Vec<u8> {
        #[derive(Serialize)]
        struct File<'a> {
            version: u64,
            #[serde(flatten)]
            release: &'a Release,
        }
        let file = File {
            version: VERSION,
            release: self,
        };
        let mut bytes = serde_json::to_vec_pretty(&file).expect("every path is Unicode");
        bytes.push(b'\n');
        bytes
    }
}

impl Song {
    /// With settings that suit most songs: an equaliser that is ready to use but changes
    /// nothing yet, a compressor that glues the mix, and a limiter.
    pub fn new(id: u64, name: impl Into<String>, from: Source) -> Self {
        Self {
            id,
            name: name.into(),
            from,
            beside_db: 0.0,
            effects: [
                EffectSettings::new(equaliser::ID, points()),
                EffectSettings::new(compressor::ID, glue()),
                EffectSettings::new(utility::ID, [(utility::WIDTH, 100.0)]),
                EffectSettings::new(limiter::ID, [(limiter::CEILING, -1.0)]),
            ],
            other: Other::new(),
        }
    }

    /// The settings of the effect in this place, if it is on and this version has it.
    pub(crate) fn effect(&self, place: usize) -> Option<&EffectSettings> {
        let effect = self.effects.get(place)?;
        (effect.on && effect.kind == EFFECTS[place]).then_some(effect)
    }

    /// How loud it should be, in LUFS.
    pub(crate) fn wanted(&self, aim: Aim) -> f32 {
        let beside = if self.beside_db.is_finite() {
            self.beside_db.clamp(-6.0, 3.0)
        } else {
            0.0
        };
        aim.loudness() + beside
    }
}

impl EffectSettings {
    fn new(kind: &str, values: impl IntoIterator<Item = (ParameterId, f32)>) -> Self {
        Self {
            kind: kind.into(),
            on: true,
            values: values
                .into_iter()
                .map(|(id, value)| (id.0, value))
                .collect(),
            other: Other::new(),
        }
    }
}

/// The types are Bell, Low shelf and High shelf, from 0.
fn points() -> impl Iterator<Item = (ParameterId, f32)> {
    let points = [(1.0, 80.0), (0.0, 300.0), (0.0, 3_000.0), (2.0, 8_000.0)];
    points
        .into_iter()
        .enumerate()
        .flat_map(|(place, (shape, hertz))| {
            [
                (equaliser::on(place), 1.0),
                (equaliser::shape(place), shape),
                (equaliser::frequency(place), hertz),
                (equaliser::gain(place), 0.0),
            ]
        })
}

/// "Glue the mix", without the 1 dB that it adds. Here the limiter makes songs louder.
fn glue() -> impl Iterator<Item = (ParameterId, f32)> {
    let preset = effect_presets(compressor::ID)
        .iter()
        .find(|preset| preset.name == "Glue the mix");
    let values = preset.map_or(&[][..], |preset| preset.values);
    values.iter().copied().chain([(compressor::LEVEL, 0.0)])
}

/// A number that is not finite cannot be stored, and would spoil the file.
fn a_number<S: Serializer>(number: &f32, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_f32(if number.is_finite() { *number } else { 0.0 })
}

fn numbers<S: Serializer>(values: &BTreeMap<u32, f32>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_map(values.iter().filter(|(_, value)| value.is_finite()))
}
