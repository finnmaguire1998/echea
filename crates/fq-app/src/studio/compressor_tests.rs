//! Uses the compressor's card as a person would.

use std::time::Duration;

use fq_devices::{
    compressor::{ATTACK, KEEP_BASS_OUT, KEEP_HIGHS_OUT, LEVEL, LISTEN, RELEASE, STARTS_AT},
    drum_kit,
    effect_presets::effect_presets,
};
use fq_model::{Chain, Clip, ClipTimes, ControlId, DeviceId, Effect, Note, NoteId, Track, TrackId};
use fq_ui::{menu::MenuButton, tree::Key};

use super::{file_tests::Folder, tests::Test, *};
use crate::{actions::ActionId, compressor_panel::Parts, sound_history::HistoryPicture};

const FRAME_SAMPLES: usize = 800;

/// A song with a compressor on the chosen track, with the Sound tab open and time that only
/// passes when a test says so.
struct With {
    t: Test,
    id: DeviceId,
    now: Instant,
}

impl With {
    fn new() -> Self {
        Self::in_app(Test::new())
    }

    fn in_app(mut t: Test) -> Self {
        t.size = Size::new(1280.0, 800.0);
        t.show_sound_tab();
        let now = Instant::now();
        t.studio.pretend_time = Some(now);
        let id = t.studio.song().new_device_id();
        let chain = t.studio.sound_panel.row_chain();
        let effect = Box::new(Effect::new(fq_devices::compressor::ID));
        t.studio.apply(Command::AddEffect(chain, id, 0, effect));
        t.studio.history.end_step();
        let mut with = Self { t, id, now };
        with.look();
        with
    }

    fn look(&mut self) {
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    fn parts(&self) -> Parts {
        self.t.studio.sound_panel.compressor(0)
    }

    fn picture(&self) -> &HistoryPicture {
        let id = self.parts().picture;
        self.t.studio.tree.get::<HistoryPicture>(id).unwrap()
    }

    /// Lets this many frames of 1/60 s go by.
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.t.listen(FRAME_SAMPLES);
            self.now += Duration::from_secs_f64(1.0 / 60.0);
            self.t.studio.pretend_time = Some(self.now);
            self.t.studio.update();
            self.look();
        }
    }

    /// Holds a key of the on-screen keyboard for a while.
    fn hold_a_note(&mut self) {
        self.t.command_shift_k();
        self.t.play('a');
        self.frames(60);
    }

    fn value(&self, control: fq_engine::device::ParameterId) -> Option<f32> {
        let effect = self.t.studio.song().effect(self.id).unwrap();
        effect.sound().control(ControlId(control.0))
    }

    fn set(&mut self, control: fq_engine::device::ParameterId, value: f32) {
        let set = Command::SetControl(self.id, ControlId(control.0), Some(value));
        self.t.studio.history.end_step();
        self.t.studio.apply(set);
        self.t.studio.history.end_step();
        self.t.studio.show_sound();
        self.look();
    }

    fn press(&mut self, id: WidgetId) {
        self.t.click_on(id);
        self.look();
    }

    /// Chooses the ready-made setting at this place.
    fn choose_setting(&mut self, place: usize) {
        let list = self.t.studio.sound_panel.settings(0);
        self.t.click_on(list);
        self.t.key(Key::Home);
        (0..place).for_each(|_| self.t.key(Key::Down));
        self.t.key(Key::Enter);
        self.look();
    }

    fn middle(&self, id: WidgetId) -> [f32; 2] {
        let area = self.t.studio.tree.rect(id);
        [area.x + area.w / 2.0, area.y + area.h / 2.0]
    }

    /// Drags on the picture, up by this much of its height.
    fn drag_line(&mut self, part: f32, shift: bool) {
        let picture = self.parts().picture;
        self.t.reach(picture);
        let from = self.middle(picture);
        let height = self.t.studio.tree.rect(picture).h;
        let to = [from[0], from[1] - part * height];
        let modifiers = Modifiers {
            shift,
            ..Modifiers::default()
        };
        self.t.send(Event::PointerDown {
            point: from,
            clicks: 1,
            modifiers,
        });
        self.t.send(Event::PointerMove { point: to });
        self.t.send(Event::PointerUp { point: to });
        self.look();
    }

    fn starts_at(&self) -> f32 {
        self.value(STARTS_AT).unwrap_or(-20.0)
    }
}

/// The effect that is listened to.
fn listened(c: &With) -> Option<DeviceId> {
    c.t.studio.sound.listening().map(|listen| listen.effect)
}

#[test]
fn a_drag_anywhere_on_the_picture_moves_the_line_and_is_one_step() {
    let mut c = With::new();
    c.drag_line(0.25, false);
    assert!((c.starts_at() - -5.0).abs() <= 0.1, "{}", c.starts_at());
    assert!(c.t.undo());
    assert_eq!(c.starts_at(), -20.0);
    c.look();
    // Ten times finer with Shift.
    c.drag_line(0.25, true);
    assert!((c.starts_at() - -18.5).abs() <= 0.1, "{}", c.starts_at());
    // Both ends of the range.
    c.drag_line(2.0, false);
    assert_eq!(c.starts_at(), 0.0);
    c.drag_line(-2.0, false);
    assert_eq!(c.starts_at(), -60.0);
}

#[test]
fn a_double_click_puts_the_line_where_the_ready_made_setting_has_it() {
    let mut c = With::new();
    let up_close = effect_presets(fq_devices::compressor::ID);
    let up_close = up_close.iter().position(|p| p.name == "Up close").unwrap();
    c.choose_setting(up_close);
    assert_eq!(c.starts_at(), -26.0);
    c.set(STARTS_AT, -10.0);
    c.t.reach(c.parts().picture);
    let point = c.middle(c.parts().picture);
    c.t.send(Event::PointerDown {
        point,
        clicks: 2,
        modifiers: Modifiers::default(),
    });
    c.t.send(Event::PointerUp { point });
    assert_eq!(c.starts_at(), -26.0);
}

#[test]
fn the_arrows_move_the_line_by_one_dial_step() {
    let mut c = With::new();
    c.t.focus(c.parts().picture);
    c.t.key(Key::Up);
    let step = c.starts_at() - -20.0;
    assert!(step > 0.0 && step < 2.0, "{step}");
    c.t.key(Key::Down);
    assert_eq!(c.starts_at(), -20.0);
    c.set(STARTS_AT, 0.0);
    c.t.key(Key::Up);
    assert_eq!(c.starts_at(), 0.0);
    c.set(STARTS_AT, -60.0);
    c.t.key(Key::Down);
    assert_eq!(c.starts_at(), -60.0);
}

#[test]
fn the_picture_follows_the_sound_and_stands_still_once_it_has_died() {
    let mut c = With::new();
    assert!(!c.picture().has_sound());
    c.frames(30);
    assert_eq!(c.picture().history.len(), 0, "nothing was played");
    c.hold_a_note();
    assert!(c.picture().has_sound());
    let heard = c.picture().history.len();
    assert!(heard >= 50, "{heard}");
    c.t.lift('a');
    c.frames(400);
    let still = c.picture().history.len();
    assert_ne!(c.t.studio.wake(), Wake::NextFrame);
    c.frames(60);
    assert_eq!(c.picture().history.len(), still);
}

#[test]
fn a_loud_sound_is_said_to_be_held_back() {
    let mut c = With::new();
    c.set(STARTS_AT, -50.0);
    c.hold_a_note();
    assert!(
        c.picture().held().starts_with("Up to "),
        "{}",
        c.picture().held()
    );
    assert!(c.picture().held().ends_with(" dB held back"));
}

#[test]
fn another_track_another_effect_and_a_closed_tab_empty_the_picture() {
    // Another tab.
    let mut c = With::new();
    c.hold_a_note();
    c.t.studio.run(ActionId::ShowNotes, false, &mut c.t.text);
    c.frames(1);
    c.t.show_sound_tab();
    assert!(!c.picture().has_sound());
    // Another track.
    let mut c = With::new();
    c.hold_a_note();
    let first = c.t.studio.tracks.chosen;
    c.t.studio
        .run(ActionId::AddTrack(drum_kit::ID), false, &mut c.t.text);
    c.t.studio
        .run(ActionId::ChooseTrack(first), false, &mut c.t.text);
    c.look();
    assert!(!c.picture().has_sound());
    // Another effect gets the card.
    let mut c = With::new();
    c.hold_a_note();
    c.t.studio.apply(Command::RemoveEffect(c.id));
    let id = c.t.studio.song().new_device_id();
    let chain = Chain::Track(c.t.studio.tracks.chosen);
    let effect = Box::new(Effect::new(fq_devices::compressor::ID));
    c.t.studio.apply(Command::AddEffect(chain, id, 0, effect));
    c.t.studio.show_sound();
    c.look();
    assert!(!c.picture().has_sound());
}

#[test]
fn match_loudness_sets_level_once_and_is_one_step() {
    let mut c = With::new();
    c.set(STARTS_AT, -50.0);
    // Faint and of no use while the picture is empty.
    c.press(c.parts().matching);
    assert_eq!(c.value(LEVEL), None);
    c.hold_a_note();
    c.press(c.parts().matching);
    let level = c.value(LEVEL).expect("Level was set");
    assert!(level > 0.0 && level <= 12.0, "{level}");
    c.press(c.parts().matching);
    assert_eq!(c.value(LEVEL), Some(level));
    assert!(c.t.undo());
    assert_eq!(c.value(LEVEL), None);
}

#[test]
fn listen_changes_what_is_heard_and_nothing_else() {
    let folder = Folder::new();
    let mut c = With::in_app(folder.start());
    // Turned far down, so that what sets it off is much louder than what comes out.
    c.set(STARTS_AT, -60.0);
    c.set(ATTACK, 0.1);
    let journal = folder.join("Data/Unsaved/1/Untitled.echea/journal.log");
    c.hold_a_note();
    let quiet = c.t.listen(4_800);
    let song = c.t.studio.song().clone();
    let written = std::fs::read(&journal).unwrap();
    let can_undo = c.t.studio.history.can_undo();
    c.press(c.parts().listen);
    assert_eq!(listened(&c), Some(c.id));
    c.frames(10);
    let loud = c.t.listen(4_800);
    assert!(loud > 2.0 * quiet, "{loud} and {quiet}");
    assert_eq!(*c.t.studio.song(), song);
    assert_eq!(c.value(LISTEN), None);
    assert_eq!(std::fs::read(&journal).unwrap(), written);
    assert_eq!(c.t.studio.history.can_undo(), can_undo);
    // Pressed again, it stops.
    c.press(c.parts().listen);
    assert_eq!(listened(&c), None);
    c.frames(10);
    assert!(c.t.listen(4_800) < 1.5 * quiet);
}

#[test]
fn hear_what_sets_it_off_plays_only_that() {
    let folder = Folder::new();
    let mut c = With::in_app(folder.start());
    // Another track plays a long note. The compressor's own track is silent.
    let song = c.t.studio.song();
    let id = song.new_track_id();
    let note = Note {
        pitch: 60,
        velocity: 127,
        start: 0,
        length: song.loop_length(),
    };
    let clip = Clip::new(ClipTimes::new(0, song.loop_length()))
        .with_notes([(NoteId::new(song.new_note_id().number()), note)]);
    let track = Track::new(song.new_track_info(), song.new_device_id());
    let track = Box::new(track.with_clip(song.new_clip_id(), clip));
    c.t.studio.apply(Command::AddTrack(id, 1, track));
    c.t.studio.history.end_step();
    c.t.studio.show_sound();
    c.look();
    c.t.key(Key::Space);
    c.frames(10);
    assert!(c.t.listen(4_800) > 0.01);
    c.press(c.parts().listen);
    assert_eq!(listened(&c), Some(c.id));
    c.frames(10);
    // The other track fades out.
    c.t.listen(4_800);
    let heard = c.t.listen(4_800);
    assert!(heard < 0.001, "{heard}");
    c.press(c.parts().listen);
    c.frames(10);
    assert!(c.t.listen(4_800) > 0.01);
}

#[test]
fn hear_what_sets_it_off_leaves_out_the_other_pads() {
    let folder = Folder::new();
    let mut t = folder.start();
    // Drum pads are the second kind of track in the menu.
    t.add_with(1);
    t.show_sound_tab();
    let mut c = With::in_app(t);
    // The compressor is on the first pad, which is silent. The second plays all the time.
    let song = c.t.studio.song();
    let track = song.tracks().last().unwrap().1;
    let pitch = track.pads().nth(1).unwrap().1.info().note;
    let (clip, _) = track.clips().next().unwrap();
    let step = fq_time::TICKS_PER_SIXTEENTH;
    for i in 0..16 {
        let note = Note {
            pitch,
            velocity: 127,
            start: i * step,
            length: step,
        };
        let id = c.t.studio.song().new_note_id();
        c.t.studio.apply(Command::AddNote(clip, id, note));
    }
    c.t.studio.history.end_step();
    c.t.studio.show_sound();
    // Wide enough to show the card, to the right of the pad's sound.
    c.t.size = Size::new(2400.0, 800.0);
    c.look();
    c.t.key(Key::Space);
    c.frames(10);
    assert!(c.t.listen(9_600) > 0.01);
    c.press(c.parts().listen);
    assert_eq!(listened(&c), Some(c.id));
    c.frames(10);
    // What was already sounding dies away.
    c.t.listen(9_600);
    let heard = c.t.listen(9_600);
    assert!(heard < 0.001, "{heard}");
    c.press(c.parts().listen);
    c.frames(10);
    assert!(c.t.listen(9_600) > 0.01);
}

#[test]
fn listen_stops_with_another_track_the_effect_off_or_gone_and_another_song() {
    let listening = || {
        let mut c = With::new();
        c.press(c.parts().listen);
        assert_eq!(listened(&c), Some(c.id));
        c
    };
    let mut c = listening();
    c.t.studio
        .run(ActionId::AddTrack(drum_kit::ID), false, &mut c.t.text);
    c.frames(1);
    assert_eq!(listened(&c), None);
    let mut c = listening();
    c.t.studio.apply(Command::SwitchEffect(c.id, false));
    c.t.studio.sound.song_changed(c.t.studio.history.song());
    assert_eq!(listened(&c), None);
    let mut c = listening();
    c.t.studio.apply(Command::RemoveEffect(c.id));
    c.t.studio.sound.song_changed(c.t.studio.history.song());
    assert_eq!(listened(&c), None);
    let folder = Folder::new();
    let mut c = With::in_app(folder.start());
    c.t.save_as(folder.join("One.echea"));
    c.look();
    c.press(c.parts().listen);
    c.t.command('n', false);
    assert_eq!(listened(&c), None);
}

#[test]
fn the_ready_made_settings_clear_what_they_do_not_list() {
    let mut c = With::new();
    c.set(KEEP_BASS_OUT, 300.0);
    c.choose_setting(1);
    assert_eq!(c.value(KEEP_BASS_OUT), None);
}

#[test]
fn on_a_drum_pad_the_picture_shows_the_pads_sound() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    // Drum pads are the second kind of track in the menu.
    t.add_with(1);
    t.show_sound_tab();
    assert!(t.studio.sound_panel.pad().is_some());
    let mut c = With::in_app(t);
    // The first of the sixteen pads is the chosen one, which a press also plays.
    let kick = c.t.studio.sound_panel.board.pads[0];
    c.press(kick);
    c.frames(30);
    assert!(c.picture().has_sound());
}

#[test]
fn in_the_smallest_window_the_whole_card_shows_without_scrolling_up_or_down() {
    let mut c = With::new();
    c.t.resize(crate::SMALLEST_WINDOW);
    let parts = c.parts();
    c.t.reach(parts.picture);
    let panel = c.t.studio.tree.rect(c.t.studio.ids.sound.id);
    let ids = parts.cells.iter().map(|(_, id)| *id);
    for id in ids.chain([parts.words, parts.picture, parts.listen, parts.matching]) {
        let area = c.t.studio.tree.rect(id);
        assert!(area.w > 0.0 && area.h > 0.0, "{area:?}");
        assert!(
            area.y >= panel.y && area.y + area.h <= panel.y + panel.h,
            "{area:?} {panel:?}"
        );
    }
}

#[test]
fn another_song_empties_the_picture_even_with_the_same_effect_in_it() {
    let mut c = With::new();
    c.hold_a_note();
    assert!(c.picture().has_sound());
    let song = c.t.studio.song().clone();
    assert!(c.t.studio.replace_song(Some(song), &mut c.t.text));
    c.look();
    assert_eq!(c.picture().history.len(), 0);
}

#[test]
fn listen_never_reaches_an_export() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio
        .apply(Command::SetTempo(fq_time::Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    let mut c = With::in_app(t);
    c.set(STARTS_AT, -60.0);
    let export = |c: &mut With, name: &str| {
        c.t.export();
        c.t.export_to(folder.join(name));
        c.t.finish();
        c.look();
        std::fs::read(folder.join(name)).unwrap()
    };
    let without = export(&mut c, "Without.wav");
    c.press(c.parts().listen);
    assert_eq!(listened(&c), Some(c.id));
    assert!(export(&mut c, "With.wav") == without);
}

/// The words painted inside a widget, each with its width and colour.
fn painted_words(c: &With, id: WidgetId) -> Vec<(f32, fq_gfx::Color)> {
    let area = c.t.studio.tree.rect(id);
    let mut scene = Scene::default();
    c.t.studio.paint(&mut scene);
    let words = scene.items().filter_map(|(item, _)| match item {
        fq_gfx::Primitive::Text {
            layout,
            origin,
            color,
        } if area.contains(*origin) => Some((layout.width(), *color)),
        _ => None,
    });
    words.collect()
}

fn colors(c: &With, id: WidgetId) -> Vec<fq_gfx::Color> {
    painted_words(c, id)
        .into_iter()
        .map(|word| word.1)
        .collect()
}

fn help_over(c: &mut With, id: WidgetId) -> Option<String> {
    c.t.reach(id);
    let point = c.middle(id);
    c.t.send(Event::PointerLeave);
    c.t.move_to(point);
    c.t.rest();
    // The box starts with the button's name.
    let help = c.t.help()?;
    let name = ["Listen ", "Match loudness "];
    let words = name.iter().find_map(|name| help.strip_prefix(name));
    Some(words.unwrap_or(&help).to_owned())
}

#[test]
fn the_buttons_say_what_they_do_and_match_loudness_is_faint_until_there_is_sound() {
    let mut c = With::new();
    let parts = c.parts();
    assert_eq!(
        help_over(&mut c, parts.listen).as_deref(),
        Some("Hear what sets it off Hear only the sound that sets it off")
    );
    assert_eq!(
        help_over(&mut c, parts.matching).as_deref(),
        Some("Play the song first")
    );
    c.t.leave();
    let faint = colors(&c, parts.matching);
    c.hold_a_note();
    c.t.leave();
    assert_ne!(colors(&c, parts.matching), faint);
    assert_eq!(
        help_over(&mut c, parts.matching).as_deref(),
        Some("Set Level so that it is as loud as without the compressor")
    );
}

#[test]
fn an_empty_picture_says_to_play() {
    let mut c = With::new();
    let picture = c.parts().picture;
    c.t.reach(picture);
    let words = "Play to see the sound here";
    let width =
        c.t.text
            .layout(words, fq_ui::look::SMALL_TEXT, None)
            .width();
    let says_it = |c: &With| painted_words(c, picture).iter().any(|word| word.0 == width);
    assert!(says_it(&c));
    c.hold_a_note();
    assert!(!says_it(&c));
}

#[test]
fn release_is_faint_only_while_auto_release_is_on_and_turns_all_the_same() {
    let mut c = With::new();
    let release = c.parts().cells[3].1;
    c.t.reach(release);
    c.t.leave();
    let faint = colors(&c, release);
    let from = c.middle(release);
    c.t.drag(from, [from[0], from[1] - 40.0]);
    assert!(c.value(RELEASE).is_some_and(|value| value > 120.0));
    c.set(RELEASE, 120.0);
    c.t.reach(release);
    c.t.leave();
    c.set(fq_devices::compressor::AUTO_RELEASE, 0.0);
    assert_ne!(colors(&c, release), faint);
}

#[test]
fn listen_is_blue_only_while_it_is_on() {
    let mut c = With::new();
    let listen = c.parts().listen;
    c.t.reach(listen);
    let blue = |c: &With| {
        let button = c.t.studio.tree.rect(listen);
        let accent = fq_ui::look::Theme::Charcoal.accent();
        super::tests::drawn(&c.t, accent).contains(&button)
    };
    assert!(!blue(&c));
    // So that the colour changes at once.
    c.t.studio.tree.set_motion(fq_ui::tree::Motion::Off);
    c.press(listen);
    c.t.leave();
    assert!(blue(&c));
    c.press(listen);
    c.t.leave();
    assert!(!blue(&c));
}

#[test]
fn the_picture_drifts_while_the_song_plays_and_stands_still_after_stop() {
    let mut c = With::new();
    c.t.studio.run(ActionId::Play, false, &mut c.t.text);
    c.frames(30);
    // Nothing is in the song, and it drifts all the same.
    let playing = c.picture().history.len();
    assert!(playing >= 20, "{playing}");
    c.t.studio.run(ActionId::Play, false, &mut c.t.text);
    c.frames(5);
    let stopped = c.picture().history.len();
    c.frames(30);
    assert_eq!(c.picture().history.len(), stopped);
    assert_ne!(c.t.studio.wake(), Wake::NextFrame);
}

#[test]
fn the_picture_stands_still_once_the_effect_is_off() {
    let mut c = With::new();
    c.hold_a_note();
    c.t.studio.apply(Command::SwitchEffect(c.id, false));
    c.t.studio.show_sound();
    c.look();
    let still = c.picture().history.len();
    c.frames(30);
    assert_eq!(c.picture().history.len(), still);
}

#[test]
fn pressing_a_button_of_the_card_leaves_it_where_it_is() {
    let mut c = With::new();
    let parts = c.parts();
    c.hold_a_note();
    for button in [parts.listen, parts.matching] {
        c.t.reach(button);
        let before = c.t.studio.tree.rect(button);
        c.press(button);
        assert_eq!(c.t.studio.tree.rect(button), before);
    }
}

#[test]
fn space_still_plays_after_a_press_of_listen() {
    let mut c = With::new();
    c.press(c.parts().listen);
    c.t.key(Key::Space);
    assert!(c.t.studio.sound.is_playing());
    assert_eq!(listened(&c), Some(c.id));
}

/// A second track with this name.
fn add_track(c: &mut With, name: &str) -> TrackId {
    let song = c.t.studio.song();
    let mut info = song.new_track_info();
    info.name = name.into();
    let track = Track::new(info, song.new_device_id());
    let id = song.new_track_id();
    c.t.studio.apply(Command::AddTrack(id, 1, Box::new(track)));
    c.t.studio.history.end_step();
    c.t.studio.show_sound();
    c.look();
    id
}

fn source_list(c: &With) -> &MenuButton {
    c.t.studio.tree.get(c.parts().source).unwrap()
}

fn choose_source(c: &mut With, place: usize) {
    let list = c.parts().source;
    c.t.click_on(list);
    c.t.key(Key::Home);
    (0..place).for_each(|_| c.t.key(Key::Down));
    c.t.key(Key::Enter);
    c.look();
}

#[test]
fn it_can_be_told_to_listen_to_another_track_by_keyboard() {
    let mut c = With::new();
    assert_eq!(source_list(&c).face(), Some("Listens to this track"));
    let own = c.t.studio.tracks.chosen;
    let kick = add_track(&mut c, "Kick");
    let labels: Vec<_> = source_list(&c).items().iter().map(|i| i.label()).collect();
    assert_eq!(labels, ["This track", "Kick"]);
    choose_source(&mut c, 1);
    assert_eq!(source_list(&c).face(), Some("Listens to Kick"));
    assert_eq!(
        c.t.studio.song().links().get(&c.id),
        Some(&Chain::Track(kick))
    );
    // Deleting the track puts it back, and undo restores both.
    c.t.studio.history.end_step();
    c.t.studio.apply(Command::RemoveTrack(kick));
    c.t.studio.history.end_step();
    c.t.studio.show_sound();
    assert_eq!(source_list(&c).face(), Some("Listens to this track"));
    assert!(c.t.undo());
    // Undo goes to the track that came back.
    c.t.studio.tracks.chosen = own;
    c.t.studio.show_sound();
    c.look();
    assert_eq!(source_list(&c).face(), Some("Listens to Kick"));
    choose_source(&mut c, 0);
    assert!(c.t.studio.song().links().is_empty());
}

#[test]
fn duck_to_the_kick_listens_to_the_kick_in_one_step() {
    let mut c = With::new();
    let kick = add_track(&mut c, "Big kick");
    let place = effect_presets(fq_devices::compressor::ID)
        .iter()
        .position(|preset| preset.name == "Duck to the kick")
        .unwrap();
    c.choose_setting(place);
    assert_eq!(
        c.t.studio.song().links().get(&c.id),
        Some(&Chain::Track(kick))
    );
    assert_eq!(c.value(KEEP_HIGHS_OUT), Some(200.0));
    assert!(c.t.undo());
    assert!(c.t.studio.song().links().is_empty());
    assert_eq!(c.value(KEEP_HIGHS_OUT), None);
}

#[test]
fn the_card_fits_a_small_window() {
    let mut c = With::new();
    c.t.size = Size::new(640.0, 420.0);
    c.look();
    let parts = c.parts();
    let mut widgets = vec![
        parts.words,
        parts.picture,
        parts.listen,
        parts.source,
        parts.matching,
    ];
    widgets.extend(parts.cells.iter().map(|(_, id)| *id));
    for id in widgets {
        c.t.reach(id);
        let area = c.t.studio.tree.rect(id);
        assert!(area.w > 0.0 && area.h > 0.0, "{area:?}");
        assert!(area.x >= 0.0 && area.x + area.w <= 640.0, "{area:?}");
        assert!(area.y >= 0.0 && area.y + area.h <= 420.0, "{area:?}");
    }
    println!("picture {:?}", c.t.studio.tree.rect(parts.picture));
}
