//! Says in a few words how an earlier version of a song differs from the song now.

use fq_model::{Jot, Song};

/// The most differences that are named. The rest are only counted.
const MOST: usize = 3;

/// What `then` has that `now` does not, and the other way round.
pub fn since(then: &Song, now: &Song) -> String {
    if then == now {
        return "Same as now".into();
    }
    let mut all = Vec::new();
    for (id, track) in now.tracks() {
        if then.track(id).is_none() {
            all.push(format!("no “{}”", track.info().name));
        }
    }
    for (id, track) in then.tracks() {
        match now.track(id) {
            None => all.push(format!("has “{}”", track.info().name)),
            Some(other) if other != track => all.push(format!("“{}” differs", other.info().name)),
            Some(_) => {}
        }
    }
    if then.tempo() != now.tempo() {
        all.push(format!("tempo {}", then.tempo().bpm()));
    }
    if then.key() != now.key() {
        all.push("another key".into());
    }
    if then.words() != now.words() {
        all.push("other words".into());
    }
    let written = |song: &Song| -> Vec<(Jot, String)> {
        let all = song.jottings();
        all.map(|(of, text)| (of, text.to_owned())).collect()
    };
    if written(then) != written(now) {
        all.push("other notes".into());
    }
    if all.is_empty() {
        all.push("other settings".into());
    }
    let more = all.len().saturating_sub(MOST);
    all.truncate(MOST);
    let mut text = all.join(", ");
    if more > 0 {
        text += &format!(" and {more} more");
    }
    text
}

#[cfg(test)]
mod tests {
    use fq_model::{Command, Retype};
    use fq_time::Tempo;

    use super::*;

    #[test]
    fn it_names_what_differs() {
        let now = Song::default();
        assert_eq!(since(&now, &now), "Same as now");
        let mut then = now.clone();
        then.apply(Command::SetTempo(Tempo::new(90.0).unwrap()))
            .unwrap();
        assert_eq!(since(&then, &now), "tempo 90");
        let change = Retype::between(Jot::Notes, "", "x").unwrap();
        then.apply(Command::Jot(change)).unwrap();
        assert_eq!(since(&then, &now), "tempo 90, other notes");
        let copy = now.bring_track(&now, now.tracks().next().unwrap().0);
        let mut more = then.clone();
        for command in copy.unwrap() {
            more.apply(command).unwrap();
        }
        assert_eq!(since(&more, &now), "has “Track 1 2”, tempo 90, other notes");
        assert_eq!(since(&now, &more), "no “Track 1 2”, tempo 120, other notes");
    }
}
