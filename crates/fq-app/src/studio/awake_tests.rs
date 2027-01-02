//! The Mac is kept awake while exporting and recording, and let go however that ends.

use crate::awake::{KEEPER, Work};

use super::{file_tests::Folder, tests::Test, *};

/// What was promised and given back since the last look.
fn log() -> Vec<(Work, bool)> {
    KEEPER.with(|keeper| std::mem::take(&mut *keeper.log.lock().unwrap()))
}

fn once(work: Work) -> Vec<(Work, bool)> {
    vec![(work, true), (work, false)]
}

fn start(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.click(60, 0);
    log();
    t
}

#[test]
fn an_export_is_kept_awake_however_it_ends() {
    let folder = Folder::new();
    let mut t = start(&folder);
    for (name, cancel) in [("Done.wav", false), ("Cancelled.wav", true)] {
        t.export();
        t.export_to(folder.join(name));
        if cancel {
            t.export();
        }
        t.finish();
        assert_eq!(log(), once(Work::Export), "{name}");
    }
    t.export();
    t.export_to(folder.join("Gone/Tune.wav"));
    t.finish();
    assert_eq!(log(), once(Work::Export));
}

#[test]
fn an_export_is_let_go_when_the_app_closes() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.export();
    t.export_to(folder.join("Tune.wav"));
    t.studio.close(&mut t.text);
    assert_eq!(log(), once(Work::Export));
}

#[test]
fn recording_is_kept_awake_from_start_to_stop() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.refresh();
    assert_eq!(log(), [(Work::Record, true)]);
    // It stays one promise, however long it goes on.
    t.studio.update();
    t.studio.refresh();
    assert_eq!(log(), []);
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.refresh();
    assert_eq!(log(), [(Work::Record, false)]);
}

#[test]
fn recording_is_let_go_when_another_song_is_opened() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.refresh();
    let song = fq_model::Song::default();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.refresh();
    assert_eq!(log(), once(Work::Record));
}
