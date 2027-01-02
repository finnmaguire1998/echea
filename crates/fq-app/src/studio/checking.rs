//! Checks the song before it is exported, and shows what may be wrong.

use std::time::{Duration, Instant};

use fq_time::bar_start;

use super::*;
use crate::{
    check_window::{Asked, MOST, View},
    muted_file,
    song_check::{self, Finding, Go, Known, Lost},
};

/// How long the strips of muted tracks stay marked.
pub(super) const MARK_TIME: Duration = Duration::from_secs(2);

/// The window is open.
pub struct Checking {
    findings: Vec<Finding>,
    exporting: bool,
}

impl<O: Output> Studio<O> {
    /// Everything that is wrong with the song, from what is known now.
    fn findings(&self) -> Vec<Finding> {
        let song = self.song();
        let silent = dropping::silent_tracks(song, |file| self.loader.trouble(file));
        let lost = silent.iter().map(|one| {
            let (sound, trouble) = one.said();
            Lost {
                sound: sound.to_owned(),
                trouble,
                track: one.track,
                pad: one.pad,
            }
        });
        let known = Known {
            lost: lost.collect(),
            over: self.over_at,
            solo: self.solo.clone(),
        };
        song_check::check(song, &known)
    }

    fn is_quiet_about_muted(&self) -> bool {
        let song = self.files.song_id().to_string();
        self.unmentioned.contains(&song)
    }

    /// Opens the list before an export, if there is something to say. Returns whether it did.
    pub(super) fn check_before_export(&mut self, text: &mut TextSystem) -> bool {
        let quiet = self.is_quiet_about_muted();
        let findings = self.findings();
        if findings.iter().all(|finding| quiet && finding.muted) {
            return false;
        }
        self.open_check(true, text);
        true
    }

    pub(super) fn open_check(&mut self, exporting: bool, text: &mut TextSystem) {
        self.cancel_drag(text);
        self.finish_renaming(true);
        self.finish_typing_length(true);
        self.bring_main();
        self.checking = Some(Checking {
            findings: Vec::new(),
            exporting,
        });
        self.shell().set_check_open(true);
        let view = self.show_check(text);
        self.tracks.to_focus = view.map(|view| self.check_window.first(&view));
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    /// Looks again and shows what there is.
    fn show_check(&mut self, text: &mut TextSystem) -> Option<View> {
        let quiet = self.is_quiet_about_muted();
        let all = self.findings();
        let has_muted = all.iter().any(|finding| finding.muted);
        let findings: Vec<_> = all
            .into_iter()
            .filter(|finding| !(quiet && finding.muted))
            .collect();
        let checking = self.checking.as_mut()?;
        checking.findings = findings;
        let view = View {
            lines: checking.findings.iter().map(|f| f.words.clone()).collect(),
            quiet_about_muted: has_muted.then_some(quiet),
            exporting: checking.exporting,
        };
        self.check_window.show(&mut self.tree, view.clone(), text);
        Some(view)
    }

    pub(super) fn close_check(&mut self) {
        self.checking = None;
        self.shell().set_check_open(false);
    }

    pub(super) fn follow_check_window(&mut self, asked: Asked, text: &mut TextSystem) {
        match asked {
            Asked::Close => self.close_check(),
            Asked::Export => {
                self.close_check();
                self.files.ask_where_to_export();
            }
            Asked::Muted => {
                let song = self.files.song_id().to_string();
                let quiet = !self.is_quiet_about_muted();
                muted_file::set(&mut self.unmentioned, &song, quiet);
                muted_file::save(self.folder.as_deref(), &self.unmentioned);
                self.show_check(text);
            }
            Asked::Line(place) => {
                let checking = self.checking.as_ref().filter(|_| place < MOST);
                let finding = checking.and_then(|checking| checking.findings.get(place));
                if let Some(go) = finding.map(|finding| finding.go.clone()) {
                    self.close_check();
                    self.go_and_show(go, text);
                }
            }
        }
    }

    fn go_and_show(&mut self, go: Go, text: &mut TextSystem) {
        let place_of = |studio: &Self, id| studio.song().tracks().position(|(t, _)| t == id);
        match go {
            Go::Tracks(tracks) => {
                let place = tracks.first().and_then(|id| place_of(self, *id));
                if let Some(place) = place {
                    self.set_expanded(false);
                    self.choose_place(place, text);
                }
            }
            Go::Muted(tracks) => {
                let place = tracks.first().and_then(|id| place_of(self, *id));
                if let Some(place) = place {
                    self.set_expanded(false);
                    self.choose_place(place, text);
                    self.show_mixer();
                    let until = Instant::now() + MARK_TIME;
                    self.mixer.mark(&mut self.tree, tracks, until);
                    self.tracks.to_focus = Some(self.mixer.name(place));
                }
            }
            Go::Pad(track, pad) => {
                if let Some(place) = place_of(self, track) {
                    self.choose_place(place, text);
                    self.sound_panel.choose_pad(Some(pad));
                    self.reveal_panel(SOUND, false);
                    self.show_sound();
                }
            }
            Go::Effect(track, effect) => {
                let Some(place) = place_of(self, track) else {
                    return;
                };
                self.choose_place(place, text);
                let pad = self.song().track(track).and_then(|track| {
                    let mut pads = track.pads();
                    let has = pads.find(|(_, pad)| pad.effects().any(|(id, _)| id == effect));
                    has.map(|(id, _)| id)
                });
                if pad.is_some() || self.on_pad() {
                    self.sound_panel.choose_pad(pad);
                }
                self.reveal_panel(SOUND, false);
                self.show_device(Some(effect));
            }
            Go::Place(at) => {
                self.set_expanded(false);
                self.move_cursor(at);
                self.tracks.list.timeline().reveal(at..at + bar_start(1));
            }
        }
    }

    /// Notes where the song first goes over full level, each time that it is played.
    pub(super) fn note_level(&mut self, peak: [f32; 2]) {
        if self.over_at.is_none() && peak[0].max(peak[1]) > 1.0 {
            self.over_at = self.sound.position();
        }
    }
}
