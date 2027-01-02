//! Which keyboard each track is played by, and remembering that for each song in a small
//! file of its own. It belongs to this computer, because another one has other keyboards,
//! so it is not part of the song.

use std::{collections::BTreeMap, fs, path::Path};

use fq_format::SongId;
use fq_model::TrackId;
use fq_platform::midi::{MidiSource, MidiSourceId};

use crate::{routing::EVERY_CHANNEL, sound::Route};

/// Holds a line for each track that has chosen a keyboard: the song's ID, the track's
/// number, the channel or `*`, the keyboard's number and its name, with a tab character
/// between them. The latest song is last.
const FILE: &str = "played-by.txt";
/// The most songs that are remembered.
const MOST_SONGS: usize = 200;

/// A keyboard, or one of its channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// The system's number for it, which stays the same each time it connects.
    pub source: MidiSourceId,
    pub name: String,
    /// From 0 to 15, or `None` for every channel.
    pub channel: Option<u8>,
}

/// The choices of one song. A track that is not here is played by any keyboard while it is
/// chosen.
pub type Choices = BTreeMap<TrackId, Choice>;

/// The keyboard that a choice means, if it is connected. It is found by its number, or
/// else by its name if only one has that name.
pub fn find<'a>(choice: &Choice, connected: &'a [MidiSource]) -> Option<&'a MidiSource> {
    let by_number = connected.iter().find(|source| source.id == choice.source);
    by_number.or_else(|| {
        let mut named = connected.iter().filter(|source| source.name == choice.name);
        named.next().filter(|_| named.next().is_none())
    })
}

/// What the sound is told. A keyboard that is not connected keeps its number.
pub fn routes(choices: &Choices, connected: &[MidiSource]) -> Vec<Route> {
    let route = |(track, choice): (&TrackId, &Choice)| Route {
        track: *track,
        source: find(choice, connected).map_or(choice.source, |source| source.id),
        channels: choice
            .channel
            .map_or(EVERY_CHANNEL, |channel| 1 << (channel & 15)),
    };
    choices.iter().map(route).collect()
}

fn lines(folder: &Path) -> Vec<String> {
    let text = fs::read_to_string(folder.join(FILE)).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

fn song_of(line: &str) -> &str {
    line.split('\t').next().unwrap_or_default()
}

fn parse(line: &str) -> Option<(TrackId, Choice)> {
    let mut fields = line.split('\t').skip(1);
    let track = TrackId::new(fields.next()?.parse().ok()?);
    let channel = match fields.next()? {
        "*" => None,
        number => Some(number.parse().ok().filter(|channel| *channel < 16)?),
    };
    let source = MidiSourceId(fields.next()?.parse().ok()?);
    let name = fields.next()?.to_owned();
    let choice = Choice {
        source,
        name,
        channel,
    };
    fields.next().is_none().then_some((track, choice))
}

/// Empty if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>, song: SongId) -> Choices {
    let song = song.to_string();
    let lines = folder.map(lines).unwrap_or_default();
    let own = lines.iter().filter(|line| song_of(line) == song);
    own.filter_map(|line| parse(line)).collect()
}

/// If this fails, the choices still count, but are not remembered.
pub fn save(folder: Option<&Path>, song: SongId, choices: &Choices) {
    let Some(folder) = folder else { return };
    let song = song.to_string();
    let mut kept = lines(folder);
    kept.retain(|line| song_of(line) != song);
    for (track, choice) in choices {
        let channel = choice.channel.map_or("*".into(), |c| c.to_string());
        let name = choice.name.replace(char::is_control, " ");
        let (track, source) = (track.number(), choice.source.0);
        kept.push(format!("{song}\t{track}\t{channel}\t{source}\t{name}"));
    }
    // The songs that were changed longest ago are forgotten.
    let mut songs: Vec<String> = Vec::new();
    for line in kept.iter().rev() {
        if !songs.iter().any(|other| other == song_of(line)) {
            songs.push(song_of(line).to_owned());
        }
    }
    songs.truncate(MOST_SONGS);
    kept.retain(|line| songs.iter().any(|song| song == song_of(line)));
    let text: String = kept.iter().map(|line| format!("{line}\n")).collect();
    let file = folder.join(FILE);
    // A crash leaves the old list or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use fq_format::Identity;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-played-by-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn choice(source: i32, name: &str, channel: Option<u8>) -> Choice {
        Choice {
            source: MidiSourceId(source),
            name: name.into(),
            channel,
        }
    }

    fn source(id: i32, name: &str) -> MidiSource {
        MidiSource {
            id: MidiSourceId(id),
            name: name.into(),
        }
    }

    #[test]
    fn choices_come_back_for_their_own_song() {
        let folder = folder("saved");
        let [one, two] = [
            Identity::new(std::time::SystemTime::now()).id,
            Identity::new(std::time::SystemTime::now()).id,
        ];
        let choices = Choices::from([
            (TrackId::new(0), choice(-5, "Stage piano", None)),
            (TrackId::new(3), choice(7, "Organ: two\tmanuals", Some(15))),
        ]);
        assert!(load(Some(&folder), one).is_empty());
        save(Some(&folder), one, &choices);
        save(Some(&folder), two, &Choices::new());
        let back = load(Some(&folder), one);
        assert_eq!(back[&TrackId::new(0)], choices[&TrackId::new(0)]);
        assert_eq!(back[&TrackId::new(3)].name, "Organ: two manuals");
        assert_eq!(back[&TrackId::new(3)].channel, Some(15));
        assert!(load(Some(&folder), two).is_empty());
        save(Some(&folder), one, &Choices::new());
        assert!(load(Some(&folder), one).is_empty());
        fs::remove_dir_all(&folder).unwrap();
        assert!(load(None, one).is_empty());
    }

    #[test]
    fn lines_that_cannot_be_understood_are_left_out() {
        let folder = folder("damaged");
        let song = Identity::new(std::time::SystemTime::now()).id;
        fs::create_dir_all(&folder).unwrap();
        let text = format!(
            "nonsense\n{song}\t1\t16\t7\ta\n{song}\tx\t*\t7\ta\n{song}\t1\t*\t7\n\
             {song}\t2\t0\t7\tPiano\n"
        );
        fs::write(folder.join(FILE), text).unwrap();
        let back = load(Some(&folder), song);
        assert_eq!(
            back,
            [(TrackId::new(2), choice(7, "Piano", Some(0)))].into()
        );
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_keyboard_is_found_by_its_number_or_else_its_name() {
        let chosen = choice(7, "Stage piano", None);
        let both = [source(1, "Stage piano"), source(7, "Renamed")];
        assert_eq!(find(&chosen, &both).unwrap().id, MidiSourceId(7));
        let again = [source(2, "Stage piano"), source(3, "Organ")];
        assert_eq!(find(&chosen, &again).unwrap().id, MidiSourceId(2));
        // Nobody can tell which of two alike it was.
        let alike = [source(1, "Stage piano"), source(2, "Stage piano")];
        assert_eq!(find(&chosen, &alike), None);
        let choices = Choices::from([(TrackId::new(1), choice(7, "Stage piano", Some(2)))]);
        let route = |connected: &[MidiSource]| routes(&choices, connected)[0];
        assert_eq!(route(&again).source, MidiSourceId(2));
        assert_eq!(route(&alike).source, MidiSourceId(7));
        assert_eq!(route(&alike).channels, 0b100);
    }
}
