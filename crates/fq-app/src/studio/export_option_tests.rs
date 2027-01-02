//! Exporting part of a song, and "Export again", as a person would.

use std::{fs, path::PathBuf};

use fq_ui::tree::Key;

use crate::{export::HELD, export_choice::Which, files::Request};

use super::{
    export_options::{NOT_BARS, NOTHING_IN_BARS},
    file_tests::Folder,
    tests::Test,
    *,
};

const WHOLE: usize = 0;
const THE_LOOP: usize = 1;
const BARS: usize = 2;
const FADE: usize = 3;

/// The app with one note, at 120 beats a minute.
fn start(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.click(60, 0);
    wide(&mut t);
    t
}

/// A window with room for the menu beside Export.
fn wide(t: &mut Test) {
    t.size = Size::new(1280.0, 800.0);
    t.studio.layout(t.size, &mut t.text);
}

/// The length of a WAV file of ours, in samples of one side.
fn samples(path: PathBuf) -> usize {
    (fs::read(path).unwrap().len() - 44) / 6
}

impl Test {
    fn choose_part(&mut self, item: usize) {
        self.studio.layout(self.size, &mut self.text);
        self.click_on(self.studio.ids.export_menu);
        self.key(Key::Home);
        (0..item).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
        self.studio.layout(self.size, &mut self.text);
    }

    fn type_bar(&mut self, field: usize, bar: &str) {
        let id = self.studio.ids.bars_fields[field];
        self.click_on(id);
        self.command('a', false);
        self.send(Event::Text(bar.into()));
    }

    fn choose_bars(&mut self, first: &str, last: &str) {
        self.choose_part(BARS);
        self.type_bar(0, first);
        self.type_bar(1, last);
        self.key(Key::Enter);
    }

    /// Exports to here, waits, and returns the name that was offered.
    fn export_part(&mut self, place: PathBuf) -> String {
        self.export();
        let name = self.export_to(place);
        self.finish();
        name
    }

    fn again(&mut self) {
        HELD.set(true);
        self.studio
            .run(ActionId::ExportAgain, false, &mut self.text);
        HELD.set(false);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn part_ticked(&mut self) -> Vec<usize> {
        self.studio.layout(self.size, &mut self.text);
        let menu = self
            .studio
            .tree
            .get::<MenuButton>(self.studio.ids.export_menu);
        let items = menu.unwrap().items().iter().enumerate();
        items
            .filter(|(_, item)| item.is_ticked())
            .map(|(i, _)| i)
            .collect()
    }
}

#[test]
fn export_anyway_still_exports_the_chosen_part() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.change_info(0, |info| info.muted = true);
    t.studio.refresh();
    t.choose_part(THE_LOOP);
    t.export();
    let [export, ..] = t.studio.check_window.buttons();
    t.click_on(export);
    let Some(Request::ChoosePlace { name, .. }) = t.studio.next_request() else {
        panic!("it asks where to save");
    };
    assert_eq!(name, "Untitled bars 1 to 2.wav");
}

#[test]
fn the_loop_is_exported_exactly_and_rings_out_when_ticked() {
    let folder = Folder::new();
    let mut t = start(&folder);
    assert_eq!(t.part_ticked(), [WHOLE, FADE]);
    t.choose_part(THE_LOOP);
    assert_eq!(t.part_ticked(), [THE_LOOP]);
    // Two bars at 120 beats a minute last 4 seconds.
    let name = t.export_part(folder.join("Loop.wav"));
    assert_eq!(name, "Untitled bars 1 to 2.wav");
    assert_eq!(samples(folder.join("Loop.wav")), 192_000);
    let said = t.status();
    assert!(
        said.starts_with("Exported. The sound lasts 4 seconds."),
        "{said}"
    );
    t.choose_part(FADE);
    assert_eq!(t.part_ticked(), [THE_LOOP, FADE]);
    t.export_part(folder.join("Faded.wav"));
    assert!(samples(folder.join("Faded.wav")) > 192_000);
}

#[test]
fn bars_are_typed_and_start_at_the_songs_first_and_last() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.choose_part(BARS);
    let typed = t.studio.ids.bars_fields.map(|id| {
        let field = t.studio.tree.get::<TextField>(id);
        field.unwrap().text().to_owned()
    });
    assert_eq!(typed, ["1", "2"]);
    t.type_bar(1, "1");
    t.key(Key::Enter);
    assert_eq!(t.part_ticked(), [BARS, FADE]);
    t.choose_part(FADE);
    let name = t.export_part(folder.join("One.wav"));
    assert_eq!(name, "Untitled bar 1.wav");
    assert_eq!(samples(folder.join("One.wav")), 96_000);
}

#[test]
fn escape_and_nonsense_keep_what_was_chosen_before() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.choose_part(BARS);
    t.type_bar(0, "2");
    t.key(Key::Escape);
    assert_eq!(t.part_ticked(), [WHOLE, FADE]);
    assert_eq!(t.studio.export_options.choice.bars, None);
    for (first, last) in [("2", "1"), ("0", "1"), ("one", "2"), ("1", "1001")] {
        t.choose_bars(first, last);
        assert_eq!(t.status(), NOT_BARS, "{first} {last}");
        assert_eq!(t.studio.export_options.choice.bars, Some((1, 2)));
    }
}

#[test]
fn the_boxes_work_by_tab_and_keep_what_was_typed_when_left() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.choose_part(BARS);
    t.send(Event::Text("2".into()));
    t.key(Key::Tab);
    t.send(Event::Text("3".into()));
    // A click on the Export button keeps it, and exports.
    t.click_on(t.studio.ids.export);
    assert_eq!(t.studio.export_options.choice.bars, Some((2, 3)));
    let name = t.choose_place(None);
    assert_eq!(name, "Untitled bars 2 to 3.wav");
}

#[test]
fn silent_bars_make_no_file() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.choose_bars("9", "10");
    t.export();
    t.choose_place(Some(folder.join("Quiet.wav")));
    t.finish();
    let detail = t.press("nothing to export", "OK");
    assert_eq!(detail, NOTHING_IN_BARS);
    assert!(!folder.join("Quiet.wav").exists());
}

#[test]
fn the_choice_lasts_until_the_song_is_closed() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.save_as(folder.join("Tune.echea"));
    t.choose_part(THE_LOOP);
    t.command('n', false);
    assert_eq!(t.studio.export_options.choice.which, Which::Whole);
}

#[test]
fn the_choices_are_in_the_songs_menu_in_the_smallest_window() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.size = Size::new(640.0, 420.0);
    t.studio.layout(t.size, &mut t.text);
    // There is no room for the small menu, so the song's menu has its choices.
    assert!(t.studio.shell().is_export_menu_folded());
    let actions = super::actions::song_actions(false).len();
    // "Earlier saves" is faint, so the keyboard passes over it.
    t.choose_song(actions - 1 + BARS);
    let ids = &t.studio.ids;
    let shown = [ids.export, ids.find, ids.bars_box];
    let [first, last] = ids.bars_fields;
    for id in shown.into_iter().chain([first, last]) {
        let area = t.studio.tree.rect(id);
        assert!(area.w > 0.0 && area.h > 0.0, "{area:?}");
        assert!(area.x >= 0.0 && area.x + area.w <= 640.0, "{area:?}");
        assert!(area.y >= 0.0 && area.y + area.h <= 420.0, "{area:?}");
    }
    t.key(Key::Enter);
    assert_eq!(t.studio.export_options.choice.which, Which::Bars);
}

#[test]
fn export_again_is_faint_until_the_song_has_been_exported() {
    let folder = Folder::new();
    let mut t = start(&folder);
    assert!(!t.can(ActionId::ExportAgain));
    t.export_part(folder.join("Low tide.wav"));
    assert!(t.can(ActionId::ExportAgain));
}

#[test]
fn export_again_counts_up_and_replaces_nothing() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.export_part(folder.join("Low tide.wav"));
    t.again();
    assert!(t.studio.next_request().is_none(), "it asked");
    assert!(
        t.status().starts_with("Exporting “Low tide 2.wav”"),
        "{}",
        t.status()
    );
    t.finish();
    fs::write(folder.join("Low tide 3.wav"), "theirs").unwrap();
    t.again();
    t.finish();
    assert_eq!(fs::read(folder.join("Low tide 3.wav")).unwrap(), b"theirs");
    assert!(folder.join("Low tide 4.wav").exists());
}

#[test]
fn a_file_that_appears_during_export_again_is_left_alone() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.export_part(folder.join("Tune.wav"));
    t.again();
    fs::write(folder.join("Tune 2.wav"), "theirs").unwrap();
    t.finish();
    t.press("already exists", "OK");
    assert_eq!(fs::read(folder.join("Tune 2.wav")).unwrap(), b"theirs");
}

#[test]
fn export_again_repeats_the_choice_after_the_app_is_opened_again() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.save_as(folder.join("Tune.echea"));
    t.choose_bars("1", "1");
    t.choose_part(FADE);
    t.export_part(folder.join("Mix 7.wav"));
    // Nothing about the place goes in the song.
    assert!(t.title().1);
    t.quit();
    t.studio.close(&mut t.text);
    drop(t);
    let mut t = folder.launch();
    wide(&mut t);
    assert_eq!(t.studio.export_options.choice.which, Which::Whole);
    t.again();
    t.finish();
    assert_eq!(samples(folder.join("Mix 8.wav")), 96_000);
}

#[test]
fn export_again_asks_when_the_folder_is_gone() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let gone = folder.join("Gone");
    fs::create_dir(&gone).unwrap();
    t.export_part(gone.join("Tune.wav"));
    fs::remove_dir_all(&gone).unwrap();
    t.again();
    let Some(Request::ChoosePlace { name, message, .. }) = t.studio.next_request() else {
        panic!("it did not ask");
    };
    assert_eq!(name, "Tune 2.wav");
    assert!(message.unwrap().contains("folder"));
    t.reply(Reply::Path(None));
    assert!(!t.studio.is_exporting());
}
