//! Sends the click and tracks to other outputs of a sound interface, as a person would.

use fq_platform::outputs::{OutputDevice, OutputId, OutputList};

use super::file_tests::Folder;
use super::{tests::Test, *};

const STEP: usize = 6_000;
const DESK: &str = "Desk";
const SPEAKERS: &str = "Speakers";

fn device(name: &str, channels: u32) -> OutputDevice {
    OutputDevice {
        id: OutputId(name.into()),
        name: name.into(),
        channels,
    }
}

impl Test {
    /// Sound plays on an output with this many channels, and nothing else is plugged in.
    fn plug_only(&mut self, name: &str, channels: u32) {
        self.device.0.borrow_mut().more = channels as usize / 2 - 1;
        self.studio.outputs_changed(OutputList {
            devices: vec![device(name, channels)],
            default: Some(OutputId(name.into())),
        });
        self.studio.layout(self.size, &mut self.text);
    }

    /// Three tracks and the Mixer, with a desk of eight channels.
    fn with_desk() -> Self {
        let mut t = Self::mixing();
        t.plug_only(DESK, 8);
        t
    }

    fn items_of(&self, id: WidgetId) -> Vec<MenuItem> {
        let menu = self.studio.tree.get::<MenuButton>(id).unwrap();
        menu.items().to_vec()
    }

    fn face_of(&self, place: usize) -> String {
        let menu = self.strip(place).output;
        let menu = self.studio.tree.get::<MenuButton>(menu).unwrap();
        menu.face_text().into()
    }

    /// Opens this menu with the keyboard and chooses the item in this place, counting only
    /// those that can be chosen.
    fn choose_by_key(&mut self, menu: WidgetId, item: usize) {
        self.focus(menu);
        self.key(Key::Enter);
        self.key(Key::Home);
        for _ in 0..item {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
        assert!(self.studio.tree.popup().is_none());
    }

    /// Whether anything is heard on Main and on each further pair.
    fn heard_on(&mut self) -> Vec<bool> {
        // What was there before has faded by then. The loop is 32 steps long.
        self.listen_for(2 * STEP);
        let (main, _, others) = self.listen_for(34 * STEP);
        let sounds = |sound: &Vec<f32>| sound.iter().any(|sample| sample.abs() > 0.001);
        [&main].into_iter().chain(&others).map(sounds).collect()
    }

    fn listen_for(&mut self, frames: usize) -> (Vec<f32>, Vec<f32>, Vec<Vec<f32>>) {
        let mut all = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..frames / 512 {
            let (left, right, others) = self.device.record_all(512);
            all.0.extend(left);
            all.1.extend(right);
            all.2.resize(others.len(), Vec::new());
            for (all, other) in all.2.iter_mut().zip(others) {
                all.extend(other);
            }
            self.studio.update();
        }
        all
    }
}

#[test]
fn a_track_is_sent_to_other_outputs_by_mouse_and_keyboard() {
    let mut t = Test::with_desk();
    let menu = t.strip(1).output;
    let item = |name: &str| MenuItem::new(name);
    let expected = [
        item("Main").ticked(true),
        item("3 and 4"),
        item("5 and 6"),
        item("7 and 8"),
    ];
    assert_eq!(t.items_of(menu), expected);
    t.studio.toggle_playing();
    assert_eq!(t.heard_on(), [true, false, false, false]);

    t.click_on(menu);
    let (_, list) = t.studio.tree.popup().expect("the list is open");
    // The third of four rows.
    let point = [list.x + list.w / 2.0, list.y + list.h * 2.5 / 4.0];
    t.drag(point, point);
    assert_eq!(t.infos()[1].output, 2);
    assert_eq!((t.face_of(1).as_str(), t.status()), ("5–6", "B: 5 and 6"));
    assert_eq!(t.heard_on(), [true, false, true, false]);

    // Its own controls still work.
    t.click_on(t.strip(1).mute);
    assert_eq!(t.heard_on(), [true, false, false, false]);
    t.click_on(t.strip(1).mute);
    t.click_on(t.strip(1).solo);
    assert_eq!(t.heard_on(), [false, false, true, false]);
    t.click_on(t.strip(1).solo);

    for place in [0, 2] {
        t.choose_by_key(t.strip(place).output, 1);
    }
    assert_eq!(t.infos().map_outputs(), [1, 2, 1]);
    assert_eq!(t.heard_on(), [false, true, true, false]);
    assert!(t.undo());
    assert_eq!(t.infos().map_outputs(), [1, 2, 0]);
    assert!(t.undo());
    assert!(t.redo());
    assert!(t.redo());
    assert_eq!(t.infos().map_outputs(), [1, 2, 1]);
}

trait Outputs {
    fn map_outputs(&self) -> Vec<u8>;
}

impl Outputs for Vec<fq_model::TrackInfo> {
    fn map_outputs(&self) -> Vec<u8> {
        self.iter().map(|info| info.output).collect()
    }
}

#[test]
fn the_clicks_are_sent_to_other_outputs_and_that_is_remembered() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.plug_only(DESK, 4);
    let menu = t.studio.ids.click_menu;
    let item = |name: &str| MenuItem::new(name);
    let expected = [
        item("Click goes to Main").ticked(true).line_above(),
        item("Click goes to 3 and 4"),
    ];
    assert_eq!(t.items_of(menu)[CLICK_OUTPUTS..], expected);
    let song = t.studio.song().clone();
    t.choose_by_key(menu, CLICK_OUTPUTS + 1);
    assert_eq!(t.studio.sound.clicks().output, 1);
    assert!(*t.studio.song() == song);
    t.click_on(t.studio.ids.click);
    t.studio.toggle_playing();
    assert_eq!(t.heard_on(), [false, true], "the song is empty");
    // It changes while the song plays too.
    t.choose_by_key(menu, CLICK_OUTPUTS);
    assert_eq!(t.heard_on(), [true, false]);
    t.choose_by_key(menu, CLICK_OUTPUTS + 1);
    drop(t);

    let mut t = folder.start();
    t.plug_only(DESK, 4);
    let item = t.items_of(menu)[CLICK_OUTPUTS + 1].clone();
    assert_eq!(item, MenuItem::new("Click goes to 3 and 4").ticked(true));
}

#[test]
fn an_output_with_two_channels_has_only_main_and_says_why() {
    let mut t = Test::mixing();
    t.plug_only(SPEAKERS, 2);
    let why = || MenuItem::new("This sound output has no others").disabled();
    let main = |name: &str| MenuItem::new(name).ticked(true);
    assert_eq!(t.items_of(t.strip(0).output), [main("Main"), why()]);
    let click = t.items_of(t.studio.ids.click_menu);
    let main = main("Click goes to Main").line_above();
    assert_eq!(click[CLICK_OUTPUTS..], [main, why()]);
}

#[test]
fn everything_is_on_main_while_the_desk_is_away_and_it_says_so_once() {
    for playing in [false, true] {
        let mut t = Test::with_desk();
        t.choose_by_key(t.strip(1).output, 3);
        if playing {
            t.studio.toggle_playing();
            t.listen_for(STEP);
        }
        t.studio.outputs.choose(1);
        t.plug_only(SPEAKERS, 2);
        let message = if playing {
            "Desk was disconnected. Press Play to hear everything on Main."
        } else {
            "Desk was disconnected. Everything plays on Main for now."
        };
        assert_eq!(t.status(), message);
        t.studio.outputs.finish_message();
        t.plug_only(SPEAKERS, 2);
        assert_ne!(t.status(), message, "once is enough");

        // The choice is kept, in the song and in the list.
        assert_eq!(t.infos()[1].output, 3);
        assert_eq!(t.face_of(1), "7–8");
        let items = t.items_of(t.strip(1).output);
        let missing = MenuItem::new("7 and 8 (not connected)");
        assert!(
            items.contains(&missing.ticked(true).disabled()),
            "{items:?}"
        );
        for place in [0, 2] {
            t.studio.toggle_solo(place);
            t.studio.toggle_solo(place);
        }
        t.studio.toggle_solo(1);
        t.studio.toggle_playing();
        assert_eq!(t.heard_on(), [true]);
        t.studio.toggle_playing();

        t.plug_only(DESK, 8);
        if !t.studio.sound.is_playing() {
            t.studio.toggle_playing();
        }
        assert_eq!(t.heard_on(), [false, false, false, true]);
    }
}

#[test]
fn it_says_so_when_the_macs_own_output_is_unplugged_while_nothing_plays() {
    let mut t = Test::with_desk();
    t.plug_only(SPEAKERS, 2);
    assert!(!t.status().contains("disconnected"), "nothing needed it");
    t.plug_only(DESK, 8);
    t.choose_by_key(t.strip(1).output, 1);
    t.plug_only(SPEAKERS, 2);
    let message = "Desk was disconnected. Everything plays on Main for now.";
    assert_eq!(t.status(), message);
    t.studio.outputs.finish_message();
    t.plug_only("Headphones", 2);
    assert_ne!(t.status(), message, "once is enough");
}

#[test]
fn everything_is_on_main_of_the_next_output_even_if_it_has_others() {
    for chosen in [false, true] {
        for playing in [false, true] {
            let mut t = Test::with_desk();
            t.choose_by_key(t.strip(1).output, 1);
            t.studio.toggle_solo(1);
            if chosen {
                t.studio.outputs.choose(1);
            }
            if playing {
                t.studio.toggle_playing();
                t.listen_for(STEP);
            }
            t.plug_only("Box", 4);
            if playing {
                let message = "Desk was disconnected. Press Play to hear everything on Main.";
                assert_eq!(t.status(), message);
            }
            let missing = MenuItem::new("3 and 4 (not connected)");
            let items = [
                MenuItem::new("Main"),
                missing.ticked(true).disabled(),
                MenuItem::new("Choose this sound output to use its others").disabled(),
            ];
            assert_eq!(t.items_of(t.strip(1).output), items);
            t.studio.toggle_playing();
            assert_eq!(t.heard_on(), [true, false], "{chosen} {playing}");

            // The desk has its own outputs again.
            t.studio.toggle_playing();
            t.plug_only(DESK, 8);
            t.studio.toggle_playing();
            assert_eq!(t.heard_on(), [false, true, false, false]);
            t.studio.toggle_playing();

            // So has the other one, for someone who chooses it.
            t.plug_only("Box", 4);
            t.choose_by_key(t.studio.ids.output, 1);
            assert_eq!(t.items_of(t.strip(1).output).len(), 2);
            t.studio.toggle_playing();
            assert_eq!(t.heard_on(), [false, true]);
        }
    }
}

#[test]
fn pan_works_on_other_outputs() {
    let mut t = Test::with_desk();
    t.choose_by_key(t.strip(1).output, 1);
    t.studio.toggle_solo(1);
    t.studio.toggle_playing();
    // The pretend device keeps the left side of each further pair.
    for (pan, heard) in [(-1.0, true), (1.0, false)] {
        let id = t.studio.song().tracks().nth(1).unwrap().0;
        let mut info = t.infos()[1].clone();
        info.pan = pan;
        t.studio.apply(Command::ChangeTrack(id, info));
        assert_eq!(t.heard_on(), [false, heard, false, false], "{pan}");
    }
}

#[test]
fn an_export_is_the_same_wherever_the_tracks_play() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.plug_only(DESK, 8);
    t.click(60, 0);
    let mut files = Vec::new();
    for output in [0, 2] {
        let id = t.studio.song().tracks().next().unwrap().0;
        let mut info = t.infos()[0].clone();
        info.output = output;
        t.studio.apply(Command::ChangeTrack(id, info));
        t.export();
        let file = folder.join(&format!("{output}.wav"));
        t.export_to(file.clone());
        t.finish();
        files.push(std::fs::read(file).unwrap());
    }
    assert!(files[0].len() > 10_000);
    assert!(files[0] == files[1]);
}

#[test]
fn a_tracks_outputs_are_saved_with_the_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.show_mixer();
    t.plug_only(DESK, 8);
    t.choose_by_key(t.strip(0).output, 3);
    t.save_as(folder.join("Desk.echea"));
    t.finish();
    drop(t);
    let opened = fq_format::Project::open(&folder.join("Desk.echea")).unwrap();
    let (_, track) = opened.song.tracks().next().unwrap();
    assert_eq!(track.info().output, 3);
}

#[test]
fn the_outputs_fit_in_the_smallest_window() {
    for size in [(640.0, 420.0), (1280.0, 800.0)] {
        let mut t = Test::with_desk();
        t.resize(size);
        t.choose_by_key(t.strip(0).output, 3);
        let strip = t.strip(0);
        // So does the ring around it, and the longest name.
        let rings = t.rings_drawn();
        assert!(rings.len() == 1 && rings[0].0 == rings[0].1, "{rings:?}");
        let longest = crate::more_outputs::short_name(fq_model::TrackInfo::OUTPUTS - 1);
        let wide = t.text.layout(&longest, fq_ui::look::TEXT, None).width();
        let menu = t.studio.tree.get_mut::<MenuButton>(strip.output).unwrap();
        menu.set_shows(Some(longest));
        t.studio.layout(t.size, &mut t.text);
        let width = t.studio.tree.rect(strip.output).w;
        let menu = t.studio.tree.get_mut::<MenuButton>(strip.output).unwrap();
        let room = menu.label_room(width, &mut t.text);
        assert!(wide <= room + 0.1, "{wide} {room}");
        t.click_on(strip.output);
        let (_, list) = t.studio.tree.popup().expect("the list is open");
        assert!(list.x >= 0.0 && list.y >= 0.0, "{list:?}");
        assert!(list.x + list.w <= size.0 && list.y + list.h <= size.1);
        t.key(Key::Escape);
        let button = t.studio.tree.rect(strip.output);
        assert!(button.y + button.h <= size.1, "{button:?}");
        for other in [strip.fader, strip.meter] {
            let other = t.studio.tree.rect(other);
            assert!(other.y + other.h <= button.y, "{other:?} {button:?}");
        }
        // The click's list is longer.
        t.click_on(t.studio.ids.click_menu);
        let (_, list) = t.studio.tree.popup().unwrap();
        assert!(list.y >= 0.0 && list.y + list.h <= size.1, "{list:?}");
    }
}
