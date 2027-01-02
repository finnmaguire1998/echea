//! Tests of adding an instrument to Echea, and of opening one again.

use fq_format::pack;

use super::*;

struct App {
    shown: Shown,
    app: Folder,
    library: Folder,
    files: Folder,
}

impl App {
    fn new(name: &str) -> Self {
        let app = Folder::new(&format!("{name}-app"));
        let library = Folder::new(&format!("{name}-library"));
        let files = Folder::new(&format!("{name}-files"));
        let shown = open(&app, &library);
        Self {
            shown,
            app,
            library,
            files,
        }
    }

    fn add_a_recording(&mut self, name: &str, key: u8) {
        let path = self.files.write(name, &wav(&sine(key, 0.5)));
        self.shown.drop(&[path]);
    }

    fn type_name(&mut self, name: &str) {
        let field = self.shown.rect(|ids| ids.title);
        self.shown.click([field.x + 20.0, field.y + field.h / 2.0]);
        self.shown.key('a');
        self.shown.send(Event::Text(name.into()));
        // The keyboard goes back to the window.
        self.shown.press(Key::Escape);
    }

    fn press_add(&mut self) {
        let point = self.shown.middle(|ids| ids.add);
        self.shown.click(point);
        let started = Instant::now();
        while self.shown.screen.publishing.is_some() {
            assert!(started.elapsed() < Duration::from_secs(60), "it hangs");
            self.shown.screen.update(Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        self.shown.layout();
    }

    fn added(&self) -> Vec<(String, String, usize)> {
        let packs = pack::installed(&self.library.path());
        let instruments = packs.iter().flat_map(|pack| &pack.instruments);
        instruments
            .map(|one| (one.name.clone(), one.group.clone(), one.zones.len()))
            .collect()
    }

    fn menu(&mut self, choice: Choice) {
        assert!(self.shown.screen.choose(choice), "{choice:?}");
        self.shown.wait();
    }
}

fn open(app: &Folder, library: &Folder) -> Shown {
    let mut screen = Screen::new(Some(&app.path()), Box::new(Pretend::default()));
    screen.set_library(library.path());
    let mut shown = Shown {
        screen,
        text: TextSystem::default(),
        size: FIRST,
    };
    shown.wait();
    shown
}

#[test]
fn add_to_echea_adds_it_once_and_updates_it_after_a_change() {
    let mut app = App::new("add");
    app.add_a_recording("C4.wav", 60);
    app.press_add();
    assert_eq!(app.shown.screen.status(), "Give it a name first.");
    assert!(app.added().is_empty());

    app.type_name("Neat upright");
    assert_eq!(app.shown.screen.name, "Neat upright");
    app.shown.screen.choose_group(8);
    app.press_add();
    assert_eq!(app.added(), [("Neat upright".into(), "Pad".into(), 1)]);
    let status = app.shown.screen.status();
    assert!(
        status.contains("Neat upright") && status.contains("under Pad"),
        "{status}"
    );

    app.add_a_recording("E4.wav", 64);
    app.press_add();
    assert_eq!(app.added(), [("Neat upright".into(), "Pad".into(), 2)]);

    app.menu(Choice::RemoveFromEchea);
    assert!(app.added().is_empty());
    assert!(!app.shown.screen.can(Choice::RemoveFromEchea));
}

#[test]
fn the_button_waits_for_something_to_add() {
    let app = App::new("nothing");
    let mut shown = app.shown;
    let point = shown.middle(|ids| ids.add);
    shown.click(point);
    assert!(shown.screen.publishing.is_none());
}

#[test]
fn an_instrument_of_ones_own_can_be_opened_again_and_changed() {
    let mut app = App::new("again");
    app.add_a_recording("C4.wav", 60);
    app.type_name("First");
    app.press_add();
    app.menu(Choice::NewInstrument);
    assert!(app.shown.screen.instrument.is_empty() && app.shown.screen.name.is_empty());
    app.add_a_recording("E4.wav", 64);
    app.type_name("Second");
    app.press_add();
    assert_eq!(app.added().len(), 2);
    assert_eq!(app.shown.screen.others().collect::<Vec<_>>(), ["First"]);

    assert!(app.shown.screen.choose_item(Choice::ALL.len()));
    app.shown.wait();
    assert_eq!(app.shown.screen.name, "First");
    assert_eq!(app.shown.screen.instrument.rows()[0].item.name, "C4.wav");
    app.shown.screen.change(Change::Key(62));
    app.press_add();
    let added = app.added();
    assert_eq!(added.len(), 2, "{added:?}");

    // It is the one that opens next time.
    let shown = open(&app.app, &app.library);
    assert_eq!(shown.screen.name, "First");
    assert!(shown.screen.can(Choice::RemoveFromEchea));
}

#[test]
fn letters_typed_in_the_name_play_nothing() {
    let mut app = App::new("typing");
    app.add_a_recording("C4.wav", 60);
    let field = app.shown.rect(|ids| ids.title);
    app.shown.click([field.x + 20.0, field.y + field.h / 2.0]);
    assert!(!app.shown.screen.letter(Letter::Note(0), true));
    assert!(app.shown.screen.held.iter().all(|held| held.0 == CLICKED));
}

#[test]
fn another_instrument_waits_until_the_files_have_been_read() {
    let mut app = App::new("busy");
    app.add_a_recording("C4.wav", 60);
    let path = app.files.write("E4.wav", &wav(&sine(64, 0.5)));
    app.shown.screen.drop_files(&[path]);
    assert!(!app.shown.screen.can(Choice::NewInstrument));
    assert!(!app.shown.screen.choose(Choice::NewInstrument));
    app.shown.wait();
    assert_eq!(app.shown.screen.instrument.len(), 2);
    assert!(app.shown.screen.can(Choice::NewInstrument));
}

#[test]
fn of_two_takes_of_a_note_echea_gets_the_one_chosen_here_first() {
    let mut app = App::new("takes");
    let short = app.files.write("C4 a.wav", &wav(&sine(60, 0.5)));
    let mut long = sine(60, 0.5);
    long.extend_from_within(..);
    let long = app.files.write("C4 b.wav", &wav(&long));
    app.shown.drop(&[short, long]);
    let rows = app.shown.screen.instrument.rows();
    let takes: Vec<_> = rows
        .iter()
        .map(|row| (row.item.id, row.cut.frames()))
        .collect();
    assert_eq!(takes.len(), 2);
    let longer = *takes.iter().max_by_key(|take| take.1).unwrap();
    let shorter = *takes.iter().min_by_key(|take| take.1).unwrap();

    app.type_name("Takes");
    for (id, other) in [(longer.0, shorter.0), (shorter.0, longer.0)] {
        app.shown.screen.pick(other);
        app.shown.screen.pick(id);
        app.press_add();
        let song = app.shown.screen.instrument.song();
        let maker = song.recordings().next().unwrap().sound.frames;
        let added = pack::installed(&app.library.path());
        let echea = added[0].instruments[0].zones[0].frames;
        let chosen = if id == longer.0 { longer.1 } else { shorter.1 };
        assert_eq!((maker, echea), (chosen, chosen));
    }
}

#[test]
fn reopening_keeps_the_take_that_was_chosen() {
    let mut app = App::new("reopen-take");
    let short = app.files.write("C4 a.wav", &wav(&sine(60, 0.5)));
    let mut long = sine(60, 0.5);
    long.extend_from_within(..);
    let long = app.files.write("C4 b.wav", &wav(&long));
    app.shown.drop(&[short, long]);
    let playing = |shown: &Shown| {
        let song = shown.screen.instrument.song();
        song.recordings().next().unwrap().sound.frames
    };
    let second = app.shown.screen.instrument.rows()[1].item.id;
    app.shown.screen.pick(second);
    let chosen = playing(&app.shown);
    // Saved, as it is when the app closes.
    app.shown.screen.save();

    let again = open(&app.app, &app.library);
    assert_eq!(playing(&again), chosen);
}

#[test]
fn an_added_instrument_with_nothing_left_in_it_can_still_be_taken_out() {
    let mut app = App::new("emptied");
    app.add_a_recording("C4.wav", 60);
    app.type_name("Soon empty");
    app.press_add();
    app.menu(Choice::Remove);
    assert!(app.shown.screen.instrument.is_empty());
    app.menu(Choice::NewInstrument);
    let others: Vec<_> = app.shown.screen.others().map(str::to_owned).collect();
    assert_eq!(others, ["Soon empty"]);

    // And so when the app is opened again.
    app.add_a_recording("E4.wav", 64);
    app.shown.screen.save();
    let mut again = open(&app.app, &app.library);
    let others: Vec<_> = again.screen.others().map(str::to_owned).collect();
    assert_eq!(others, ["Soon empty"]);
    assert!(again.screen.choose_item(Choice::ALL.len()));
    again.wait();
    assert!(again.screen.choose(Choice::RemoveFromEchea));
    assert!(app.added().is_empty());
}
