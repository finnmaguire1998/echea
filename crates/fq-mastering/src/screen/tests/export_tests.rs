use super::*;

/// A release of two songs, both worked out.
fn two_songs(folder: &Folder) -> App {
    let mut app = App::new(None);
    app.add(&[
        folder.song("Paper lanterns.wav", 220.0, 0.3),
        folder.song("Low tide.wav", 330.0, 0.3),
    ]);
    app
}

impl App {
    fn panel(&self) -> &Panel {
        self.screen
            .tree
            .get::<Panel>(self.screen.ids.panel)
            .unwrap()
    }

    fn export_label(&self) -> String {
        let button = self.screen.tree.get::<ExportButton>(self.screen.ids.export);
        button.unwrap().label()
    }

    fn finish_export(&mut self) {
        for _ in 0..6_000 {
            self.draw();
            if self.screen.export.is_none() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("it never finished");
    }
}

fn files(folder: &Path) -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

#[test]
fn there_is_nothing_to_export_before_there_is_a_song() {
    let mut app = App::new(None);

    assert!(!app.screen.can(Choice::Export));
    app.click_middle(app.screen.ids.export);
    app.key(Key::Character('e'), COMMAND);

    assert!(!app.screen.asking);
    let button = app.screen.tree.get::<ExportButton>(app.screen.ids.export);
    assert!(button.unwrap().faint);
}

#[test]
fn the_button_and_command_e_open_the_panel_with_every_song_ticked() {
    let folder = Folder::new("export-ticks-a");
    let mut app = two_songs(&folder);

    app.click_middle(app.screen.ids.export);

    assert!(app.screen.asking);
    let ticked: Vec<_> = app
        .panel()
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.ticked))
        .collect();
    assert_eq!(ticked, [("Paper lanterns", true), ("Low tide", true)]);
    app.key(Key::Escape, Modifiers::default());
    assert!(!app.screen.asking);

    app.key(Key::Character('e'), COMMAND);
    assert!(app.screen.asking);
    let [cancel, _] = app.panel().buttons();
    app.click([cancel.x + cancel.w / 2.0, cancel.y + cancel.h / 2.0]);
    assert!(!app.screen.asking);
}

#[test]
fn nothing_behind_the_panel_can_be_changed() {
    let folder = Folder::new("export-keys");
    let mut app = two_songs(&folder);
    app.key(Key::Character('e'), COMMAND);

    app.key(Key::Delete, Modifiers::default());
    app.key(Key::Character('o'), COMMAND);
    app.click(app.row(1));
    // As from the Mac's menu bar, and a drop on the window.
    assert!(!app.screen.choose(Choice::Remove));
    app.screen
        .drop_files(&[folder.song("Third.wav", 440.0, 0.3)]);
    app.key(Key::Tab, Modifiers::default());

    assert!(app.screen.asking);
    assert_eq!(app.names(), ["Paper lanterns", "Low tide"]);
    assert_eq!(app.chosen(), "Paper lanterns");
    assert_eq!(app.screen.tree.focused(), Some(app.screen.ids.panel));
    assert!(!app.screen.take_wants_files());
    assert!(!app.screen.player.playing());
}

#[test]
fn ticks_are_set_by_mouse_and_by_keyboard() {
    let folder = Folder::new("export-ticked");
    let mut app = two_songs(&folder);
    app.key(Key::Character('e'), COMMAND);

    app.click(app.panel().middle_of_row(1));
    assert!(!app.panel().rows[1].ticked);
    app.key(Key::Up, Modifiers::default());
    app.key(Key::Space, Modifiers::default());
    assert!(!app.panel().rows[0].ticked);

    // With nothing ticked, there is no folder to ask for.
    app.key(Key::Enter, Modifiers::default());
    assert!(!app.screen.take_wants_folder());

    app.key(Key::Down, Modifiers::default());
    app.key(Key::Space, Modifiers::default());
    app.key(Key::Enter, Modifiers::default());
    assert!(app.screen.take_wants_folder());
}

#[test]
fn the_ticked_songs_are_written_with_their_numbers_and_the_end_is_said() {
    let folder = Folder::new("export-reveal");
    let mut app = two_songs(&folder);
    app.key(Key::Character('e'), COMMAND);
    app.click(app.panel().middle_of_row(0));
    let [_, choose] = app.panel().buttons();
    app.click([choose.x + choose.w / 2.0, choose.y + choose.h / 2.0]);
    assert!(app.screen.take_wants_folder());

    let out = folder.path().join("out");
    fs::create_dir(&out).unwrap();
    app.screen.export_to(Some(out.clone()));
    assert!(!app.screen.asking);
    app.finish_export();

    let written = out.join("New release");
    assert_eq!(files(&written), ["2 Low tide.wav"]);
    assert_eq!(
        app.status(),
        "Exported 1 song. It is within 0.2 LU of its aim."
    );
    assert_eq!(app.export_label(), "Export…");
    app.click_middle(app.screen.ids.reveal);
    assert_eq!(app.screen.take_wants_reveal(), Some(written));
}

#[test]
fn the_button_to_show_the_folder_goes_when_something_else_is_said() {
    let folder = Folder::new("export-none");
    let mut app = two_songs(&folder);
    app.key(Key::Character('e'), COMMAND);
    app.screen.export_to(Some(folder.path()));
    app.finish_export();
    let shown = |app: &App| {
        let root = app.screen.tree.root();
        app.screen
            .tree
            .get::<Layout>(root)
            .unwrap()
            .reveal
            .is_some()
    };
    assert!(shown(&app));

    app.key(Key::Delete, Modifiers::default());

    assert!(!shown(&app));
}

#[test]
fn choosing_no_folder_leaves_the_panel_open() {
    let folder = Folder::new("export-cancel");
    let mut app = two_songs(&folder);
    app.key(Key::Character('e'), COMMAND);

    app.screen.export_to(None);

    assert!(app.screen.asking);
    assert!(app.screen.export.is_none());
}

#[test]
fn a_press_while_it_runs_cancels_and_changes_do_not_count() {
    let folder = Folder::new("export-gone");
    let mut app = App::new(None);
    app.add(&[folder.write("Long.wav", &wav(&song(220.0, 0.3, 30.0), 48_000))]);
    app.key(Key::Character('e'), COMMAND);
    let out = folder.path().join("out");
    fs::create_dir(&out).unwrap();
    app.screen.export_to(Some(out.clone()));
    app.draw();
    assert!(app.export_label().starts_with("Exporting "));
    assert!(!app.screen.can(Choice::Export));

    app.click_middle(app.screen.ids.export);
    app.finish_export();

    assert_eq!(app.status(), "Export cancelled.");
    assert_eq!(files(&out), [""; 0]);
}

#[test]
fn the_panel_says_which_song_cannot_be_found() {
    let folder = Folder::new("export-extra");
    let mut app = App::new(None);
    let file = folder.song("Gone.wav", 220.0, 0.3);
    fs::remove_file(&file).ok();
    app.add(&[file]);

    app.key(Key::Character('e'), COMMAND);

    assert_eq!(app.panel().notes, ["“Gone” can't be found."]);
}
