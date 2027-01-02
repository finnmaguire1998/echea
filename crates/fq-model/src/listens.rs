//! Which sound an effect listens to, when it is not its own. So a compressor on a bass can
//! turn it down when a kick plays.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Chain, DeviceId, Song};

impl Song {
    /// The effects that listen to another track or pad, and which. Only those that can are
    /// here. One whose track or pad is deleted listens to its own track, as it does when
    /// listening would make tracks listen to each other in a circle. The effect remembers
    /// what it was given, so that undo brings it back.
    pub fn links(&self) -> BTreeMap<DeviceId, Chain> {
        self.links_with(None)
    }

    /// Whether this effect can listen to this track or pad. It cannot if that would go in a
    /// circle, such as to its own track, or take another effect's link away.
    pub fn can_listen(&self, effect: DeviceId, to: Chain) -> bool {
        let before = self.links();
        let after = self.links_with(Some((effect, to)));
        let mut others = before.iter().filter(|(id, _)| **id != effect);
        after.get(&effect) == Some(&to) && others.all(|(id, to)| after.get(id) == Some(to))
    }

    /// As [`links`](Self::links), as if one effect had been given `change`.
    fn links_with(&self, change: Option<(DeviceId, Chain)>) -> BTreeMap<DeviceId, Chain> {
        let mut links = BTreeMap::new();
        // What each row of effects hears through the links that are already in.
        let mut heard: BTreeMap<Chain, Vec<Chain>> = BTreeMap::new();
        for (chain, row) in self.rows() {
            for (id, effect) in row {
                let changed = change.filter(|(other, _)| other == id);
                let Some(to) = changed.map(|(_, to)| to).or(effect.listens) else {
                    continue;
                };
                let there = match to {
                    Chain::Track(track) => self.track(track).is_some(),
                    Chain::Pad(pad) => self.pad(pad).is_some(),
                };
                if there && !self.hears(to, chain, &heard) {
                    links.insert(*id, to);
                    heard.entry(chain).or_default().push(to);
                }
            }
        }
        links
    }

    /// Whether the sound of `from` has `to` in it, or depends on it. A track has the sound
    /// of its pads in it.
    fn hears(&self, from: Chain, to: Chain, heard: &BTreeMap<Chain, Vec<Chain>>) -> bool {
        let mut seen = BTreeSet::new();
        let mut next = vec![from];
        while let Some(chain) = next.pop() {
            if chain == to {
                return true;
            }
            if !seen.insert(chain) {
                continue;
            }
            next.extend(heard.get(&chain).into_iter().flatten());
            if let Chain::Track(track) = chain {
                let pads = self.track(track).into_iter().flat_map(|track| track.pads());
                next.extend(pads.map(|(pad, _)| Chain::Pad(pad)));
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Effect, History, Pad, PadId, PadInfo, Track, TrackId};

    const COMPRESSOR: &str = "freequency.compressor";

    fn add_track(song: &mut Song, kind: &str) -> TrackId {
        let id = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(kind);
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        id
    }

    fn add_pad(song: &mut Song, rack: TrackId, note: u8) -> PadId {
        let id = song.new_pad_id();
        let info = PadInfo {
            note,
            name: "Kick".into(),
            color: 1,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
            cut_by: BTreeSet::new(),
        };
        let pad = Box::new(Pad::new(info, song.new_device_id()));
        song.apply(Command::AddPad(rack, id, pad)).unwrap();
        id
    }

    fn add_compressor(song: &mut Song, chain: Chain) -> DeviceId {
        let id = song.new_device_id();
        let effect = Box::new(Effect::new(COMPRESSOR));
        song.apply(Command::AddEffect(chain, id, usize::MAX, effect))
            .unwrap();
        id
    }

    fn listen(song: &mut Song, effect: DeviceId, to: Chain) {
        song.apply(Command::SetListens(effect, Some(to))).unwrap();
    }

    /// A bass with a compressor, and a drum rack with a kick.
    fn band() -> (Song, TrackId, DeviceId, TrackId, PadId) {
        let mut song = Song::default();
        let bass = song.tracks().next().unwrap().0;
        let drums = add_track(&mut song, Track::RACK);
        let kick = add_pad(&mut song, drums, 36);
        let compressor = add_compressor(&mut song, Chain::Track(bass));
        (song, bass, compressor, drums, kick)
    }

    #[test]
    fn a_link_is_set_and_taken_back() {
        let (mut song, _, compressor, drums, kick) = band();
        assert!(song.links().is_empty());
        let undo = song.apply(Command::SetListens(compressor, Some(Chain::Pad(kick))));
        assert_eq!(undo, Ok(Command::SetListens(compressor, None)));
        assert_eq!(song.links(), [(compressor, Chain::Pad(kick))].into());
        let undo = song.apply(Command::SetListens(compressor, Some(Chain::Track(drums))));
        assert_eq!(
            undo,
            Ok(Command::SetListens(compressor, Some(Chain::Pad(kick))))
        );
        assert_eq!(song.links(), [(compressor, Chain::Track(drums))].into());
        let missing = DeviceId::new(999);
        assert!(song.apply(Command::SetListens(missing, None)).is_err());
    }

    #[test]
    fn deleting_what_it_listens_to_puts_it_back_and_undo_restores_both() {
        for remove_the_pad in [true, false] {
            let (mut song, _, compressor, drums, kick) = band();
            listen(&mut song, compressor, Chain::Pad(kick));
            let mut history = History::new(song);
            let command = if remove_the_pad {
                Command::RemovePad(kick)
            } else {
                Command::RemoveTrack(drums)
            };
            history.apply(command).unwrap();
            assert!(history.song().links().is_empty());
            history.end_step();
            history.undo();
            assert_eq!(
                history.song().links(),
                [(compressor, Chain::Pad(kick))].into()
            );
            assert!(history.song().pad(kick).is_some());
        }
    }

    #[test]
    fn tracks_can_never_listen_to_each_other_in_a_circle() {
        let (mut song, bass, compressor, drums, kick) = band();
        let lead = add_track(&mut song, Track::SYNTH);
        let on_lead = add_compressor(&mut song, Chain::Track(lead));
        let on_drums = add_compressor(&mut song, Chain::Track(drums));
        let on_kick = add_compressor(&mut song, Chain::Pad(kick));
        // Its own, and what contains it.
        assert!(!song.can_listen(compressor, Chain::Track(bass)));
        assert!(!song.can_listen(on_kick, Chain::Pad(kick)));
        assert!(!song.can_listen(on_kick, Chain::Track(drums)));
        // A rack may listen to one of its own pads.
        assert!(song.can_listen(on_drums, Chain::Pad(kick)));

        assert!(song.can_listen(compressor, Chain::Track(lead)));
        listen(&mut song, compressor, Chain::Track(lead));
        assert!(!song.can_listen(on_lead, Chain::Track(bass)));
        // A longer way round.
        listen(&mut song, on_lead, Chain::Pad(kick));
        assert!(!song.can_listen(on_kick, Chain::Track(bass)));
        assert!(!song.can_listen(on_kick, Chain::Track(lead)));
        // Even if a command makes one, such as an effect that is copied to another track, it
        // is not heard.
        listen(&mut song, on_kick, Chain::Track(bass));
        let links = song.links();
        assert_eq!(links.len(), 2, "{links:?}");
        // Nor is a link to something that never was.
        listen(&mut song, on_drums, Chain::Track(TrackId::new(999)));
        assert!(!song.links().contains_key(&on_drums));
    }

    #[test]
    fn a_new_link_never_takes_another_one_away() {
        let (mut song, bass, compressor, _, _) = band();
        let lead = add_track(&mut song, Track::SYNTH);
        let on_lead = add_compressor(&mut song, Chain::Track(lead));
        listen(&mut song, on_lead, Chain::Track(bass));
        assert!(!song.can_listen(compressor, Chain::Track(lead)));
    }

    #[test]
    fn a_copied_rack_listens_to_its_own_pads() {
        let (mut song, _, _, drums, kick) = band();
        let on_drums = add_compressor(&mut song, Chain::Track(drums));
        listen(&mut song, on_drums, Chain::Pad(kick));
        let copy = song.copy_track(drums, "Drums 2".into()).unwrap();
        song.apply(copy).unwrap();
        let (_, copied) = song
            .tracks()
            .find(|(_, t)| t.info().name == "Drums 2")
            .unwrap();
        let (effect, _) = copied.effects().next().unwrap();
        let (pad, _) = copied.pads().next().unwrap();
        assert_ne!(pad, kick);
        assert_eq!(song.links().get(&effect), Some(&Chain::Pad(pad)));
        assert_eq!(song.links().get(&on_drums), Some(&Chain::Pad(kick)));
    }
}
