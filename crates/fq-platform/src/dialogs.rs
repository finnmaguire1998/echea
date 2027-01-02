//! The system's own windows for choosing files and asking questions.
//!
//! Each one is attached to the program's window and returns at once. The answer
//! comes later, on the main thread, so sound and drawing carry on meanwhile. Only
//! [`tell`] has no window, and waits.

#[cfg(target_os = "macos")]
pub use macos::{ask, choose_files, choose_folder, choose_new_file, tell};

#[cfg(target_os = "macos")]
mod macos {
    use std::{cell::Cell, ffi::c_void, path::PathBuf, ptr::NonNull};

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSAlert, NSAlertFirstButtonReturn, NSModalResponse, NSModalResponseOK, NSOpenPanel,
        NSSavePanel, NSView, NSWindow,
    };
    use objc2_foundation::{MainThreadMarker, NSArray, NSString};

    /// # Safety
    ///
    /// `view` must be the live `NSView` of a window.
    unsafe fn window(view: NonNull<c_void>) -> Option<(Retained<NSWindow>, MainThreadMarker)> {
        let main = MainThreadMarker::new().expect("dialogs are only used on the main thread");
        // SAFETY: The caller promises that this is a live view.
        let view: &NSView = unsafe { view.cast().as_ref() };
        Some((view.window()?, main))
    }

    /// Turns a function that can be called once into what AppKit asks for.
    fn once(done: impl FnOnce(NSModalResponse) + 'static) -> RcBlock<dyn Fn(NSModalResponse)> {
        let done = Cell::new(Some(done));
        RcBlock::new(move |response| {
            if let Some(done) = done.take() {
                done(response);
            }
        })
    }

    /// Asks for an existing folder. `done` gets `None` if the user cancels.
    ///
    /// # Safety
    ///
    /// `view` must be the live `NSView` of a window.
    pub unsafe fn choose_folder(
        view: NonNull<c_void>,
        button: &str,
        done: impl FnOnce(Option<PathBuf>) + 'static,
    ) {
        // SAFETY: The caller promises that this is a live view.
        let Some((window, main)) = (unsafe { window(view) }) else {
            return done(None);
        };
        // SAFETY: We are on the main thread, and these only set up a new panel.
        let panel = unsafe {
            let panel = NSOpenPanel::openPanel(main);
            panel.setCanChooseDirectories(true);
            panel.setCanChooseFiles(false);
            panel.setPrompt(Some(&NSString::from_str(button)));
            Retained::into_super(panel)
        };
        show(panel, &window, done);
    }

    /// Asks for existing files with one of these endings, or for only one unless `several`.
    /// `done` gets none if the user cancels.
    ///
    /// # Safety
    ///
    /// `view` must be the live `NSView` of a window.
    pub unsafe fn choose_files(
        view: NonNull<c_void>,
        endings: &[&str],
        several: bool,
        done: impl FnOnce(Vec<PathBuf>) + 'static,
    ) {
        // SAFETY: The caller promises that this is a live view.
        let Some((window, main)) = (unsafe { window(view) }) else {
            return done(Vec::new());
        };
        let endings = endings.iter().map(|ending| NSString::from_str(ending));
        let endings = NSArray::from_vec(endings.collect());
        // SAFETY: As in `choose_new_file`.
        #[allow(deprecated)]
        let panel = unsafe {
            let panel = NSOpenPanel::openPanel(main);
            panel.setCanChooseDirectories(false);
            panel.setCanChooseFiles(true);
            panel.setAllowsMultipleSelection(several);
            panel.setAllowedFileTypes(Some(&endings));
            panel
        };
        let chosen = panel.clone();
        let done = once(move |response| {
            if response != NSModalResponseOK {
                return done(Vec::new());
            }
            // SAFETY: The panel is kept alive by `chosen`, and AppKit calls this
            // on the main thread.
            let paths = unsafe {
                let urls = chosen.URLs();
                let paths = urls.iter().filter_map(|url| url.path());
                paths.map(|path| PathBuf::from(path.to_string())).collect()
            };
            done(paths);
        });
        // SAFETY: As in `show`.
        unsafe { panel.beginSheetModalForWindow_completionHandler(&window, &done) };
    }

    /// Asks where to save something new. The system asks before replacing what
    /// is already there. `done` gets `None` if the user cancels.
    ///
    /// # Safety
    ///
    /// `view` must be the live `NSView` of a window.
    pub unsafe fn choose_new_file(
        view: NonNull<c_void>,
        name: &str,
        extension: &str,
        message: Option<&str>,
        done: impl FnOnce(Option<PathBuf>) + 'static,
    ) {
        // SAFETY: The caller promises that this is a live view.
        let Some((window, main)) = (unsafe { window(view) }) else {
            return done(None);
        };
        let extensions = NSArray::from_vec(vec![NSString::from_str(extension)]);
        // SAFETY: As in `choose_folder`. The newer way to set the extension
        // only works for types that an installed app has registered.
        #[allow(deprecated)]
        let panel = unsafe {
            let panel = NSSavePanel::savePanel(main);
            panel.setAllowedFileTypes(Some(&extensions));
            panel.setNameFieldStringValue(&NSString::from_str(name));
            if let Some(message) = message {
                panel.setMessage(Some(&NSString::from_str(message)));
            }
            panel
        };
        show(panel, &window, done);
    }

    fn show(
        panel: Retained<NSSavePanel>,
        window: &NSWindow,
        done: impl FnOnce(Option<PathBuf>) + 'static,
    ) {
        let chosen = panel.clone();
        let done = once(move |response| {
            // SAFETY: The panel is kept alive by `chosen`, and AppKit calls this
            // on the main thread.
            let path = unsafe { chosen.URL().and_then(|url| url.path()) };
            let path = path.filter(|_| response == NSModalResponseOK);
            done(path.map(|path| PathBuf::from(path.to_string())));
        });
        // SAFETY: The window is live, and AppKit keeps its own copy of the
        // block and the panel until the panel closes.
        unsafe { panel.beginSheetModalForWindow_completionHandler(window, &done) };
    }

    /// Asks a question. `done` gets the number of the chosen button, counting
    /// from 0, or a number without a button if none was chosen. The first is the
    /// default, for the Return key. A button called "Cancel" also answers to
    /// Escape.
    ///
    /// # Safety
    ///
    /// `view` must be the live `NSView` of a window.
    pub unsafe fn ask(
        view: NonNull<c_void>,
        title: &str,
        detail: &str,
        buttons: &[&str],
        done: impl FnOnce(usize) + 'static,
    ) {
        // SAFETY: The caller promises that this is a live view.
        let Some((window, main)) = (unsafe { window(view) }) else {
            return done(usize::MAX);
        };
        let done = once(move |response| {
            let first = NSAlertFirstButtonReturn;
            done(usize::try_from(response - first).unwrap_or(usize::MAX));
        });
        // SAFETY: We are on the main thread and the window is live. AppKit
        // keeps its own copy of the block and the alert until it closes.
        unsafe {
            let alert = NSAlert::new(main);
            alert.setMessageText(&NSString::from_str(title));
            alert.setInformativeText(&NSString::from_str(detail));
            for button in buttons {
                alert.addButtonWithTitle(&NSString::from_str(button));
            }
            alert.beginSheetModalForWindow_completionHandler(&window, Some(&done));
        }
    }

    /// Shows a message in a window of its own, and waits until it is closed.
    pub fn tell(title: &str, detail: &str) {
        let main = MainThreadMarker::new().expect("dialogs are only used on the main thread");
        // SAFETY: We are on the main thread, and nothing else uses the alert.
        unsafe {
            let alert = NSAlert::new(main);
            alert.setMessageText(&NSString::from_str(title));
            alert.setInformativeText(&NSString::from_str(detail));
            alert.runModal();
        }
    }
}

/// The library that Echea and the apps beside it share, where people can see it: sound packs
/// are in its `Packs` folder. Nothing is made here.
pub fn library_folder() -> Option<std::path::PathBuf> {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var_os(home).filter(|value| !value.is_empty())?;
    Some(std::path::PathBuf::from(home).join("Music/Echea Library"))
}

/// Where this user's programs keep their own files.
pub fn data_folder() -> Option<std::path::PathBuf> {
    let variable = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = || variable("HOME").map(std::path::PathBuf::from);
    if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library/Application Support"))
    } else if cfg!(windows) {
        variable("APPDATA").map(Into::into)
    } else {
        let set = variable("XDG_DATA_HOME").map(Into::into);
        set.or_else(|| home().map(|home| home.join(".local/share")))
    }
}
