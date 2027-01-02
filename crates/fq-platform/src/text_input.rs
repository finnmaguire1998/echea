//! Fills gaps between `winit` and text input on macOS.
//!
//! macOS gives text to a view by calling `insertText:replacementRange:`.
//! `winit` 0.30 ignores that call unless a composition is in progress, because
//! ordinary typing also arrives as key presses. That loses text in three cases:
//!
//! - The emoji picker and dictation press no keys.
//! - An input method can insert something other than the key's own character,
//!   such as a full-width space.
//! - A choice from the menu of accents replaces the letter already typed.

#![cfg(target_os = "macos")]

use std::{
    cell::{OnceCell, RefCell},
    ffi::c_void,
    ptr::NonNull,
    rc::Rc,
};

use objc2::{
    ClassType, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSView};
use objc2_foundation::{MainThreadMarker, NSAttributedString, NSNotFound, NSRange, NSString};

/// Text that `winit` does not report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inserted {
    pub text: String,
    /// How much text just before the caret this replaces, in UTF-16 units.
    /// Usually zero.
    pub replaces: usize,
}

type Handler = Rc<dyn Fn(Inserted)>;

/// The key press that macOS is turning into text.
struct KeyPress {
    /// What `winit` will report for this key.
    characters: String,
    /// Command or Control is held, so the key types nothing.
    shortcut: bool,
}

/// Who should deal with inserted text.
#[derive(Debug, PartialEq, Eq)]
enum Route {
    /// `winit` reports it already, as a key press or a finished composition.
    Winit,
    /// `winit` would report the key instead, so make it report the text.
    Commit,
    /// Only the handler can be told.
    Handler { replaces: usize },
}

thread_local! {
    // Views only exist on the main thread, so this needs no locks.
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
    static KEY_PRESS: RefCell<Option<KeyPress>> = const { RefCell::new(None) };
    /// Our class, and the `winit` class it extends.
    static CLASSES: OnceCell<(&'static AnyClass, &'static AnyClass)> = const { OnceCell::new() };
}

/// Calls `handler` with text that `winit` does not report.
///
/// `handler` can run in the middle of a `winit` event, so it should only store
/// the text and wake the program. Deal with stored text before the next event,
/// or a key pressed straight afterwards can overtake it.
///
/// Call it once for each window. The last `handler` gets the text of all of them.
///
/// # Safety
///
/// `view` must be the live `NSView` of a `winit` window.
pub unsafe fn watch(view: NonNull<c_void>, handler: impl Fn(Inserted) + 'static) {
    MainThreadMarker::new().expect("text input is set up on the main thread");
    HANDLER.set(Some(Rc::new(handler)));
    // SAFETY: The caller promises that this is a live view.
    let view: &AnyObject = unsafe { view.cast().as_ref() };
    let (ours, _) = CLASSES.with(|classes| *classes.get_or_init(|| extend(view.class())));
    // SAFETY: Our class extends the class of the first view that was watched. A later
    // window's view has that class, or one that it inherits from (the first view may
    // already have had its class changed, by `title_bar`). Neither that change nor ours
    // adds storage, so everything that was true of the view still is. Key-value
    // observing, part of macOS, changes the class of objects in the same way.
    unsafe { AnyObject::set_class(view, ours) };
}

/// Makes a class that watches two methods and passes them on to `winit`.
fn extend(original: &'static AnyClass) -> (&'static AnyClass, &'static AnyClass) {
    let mut class =
        ClassBuilder::new("EcheaTextInputView", original).expect("text input is only set up once");
    // SAFETY: Both functions have the parameters and results that AppKit
    // documents for these methods.
    unsafe {
        class.add_method(sel!(keyDown:), key_down as unsafe extern "C" fn(_, _, _));
        class.add_method(
            sel!(insertText:replacementRange:),
            insert_text as unsafe extern "C" fn(_, _, _, _),
        );
    }
    (class.register(), original)
}

fn original_class() -> &'static AnyClass {
    CLASSES.with(|classes| classes.get().expect("the class exists").1)
}

unsafe extern "C" fn key_down(view: &NSView, _: Sel, event: &NSEvent) {
    // SAFETY: `keyDown:` always receives a key event, which has characters.
    let (characters, held) = unsafe { (event.characters(), event.modifierFlags()) };
    let shortcuts = NSEventModifierFlags::NSEventModifierFlagCommand
        | NSEventModifierFlags::NSEventModifierFlagControl;
    KEY_PRESS.set(Some(KeyPress {
        characters: characters.map(|c| c.to_string()).unwrap_or_default(),
        shortcut: held.intersects(shortcuts),
    }));
    // SAFETY: Passes the call on unchanged to the class we extended.
    let () = unsafe { msg_send![super(view, original_class()), keyDown: event] };
    KEY_PRESS.set(None);
}

unsafe extern "C" fn insert_text(view: &NSView, _: Sel, text: &AnyObject, range: NSRange) {
    // SAFETY: `winit` views implement this method, which takes nothing and
    // returns a Boolean.
    let composing: bool = unsafe { msg_send![view, hasMarkedText] };
    let Some(string) = string_from(text) else {
        return;
    };
    let (route, in_key_press) = KEY_PRESS.with_borrow(|key| {
        (
            route(&string, key.as_ref(), composing, range),
            key.is_some(),
        )
    });
    match route {
        // SAFETY: Passes the call on unchanged to the class we extended.
        Route::Winit => unsafe {
            msg_send![super(view, original_class()), insertText: text, replacementRange: range]
        },
        Route::Commit => commit(view, &string),
        Route::Handler { replaces } => {
            if in_key_press {
                // The key chose this text, so it must not also be typed.
                swallow_key(view);
            }
            let handler = HANDLER.with_borrow(|handler| handler.clone());
            if let Some(handler) = handler {
                handler(Inserted {
                    text: string,
                    replaces,
                });
            }
        }
    }
}

fn route(text: &str, key: Option<&KeyPress>, composing: bool, range: NSRange) -> Route {
    if composing {
        return Route::Winit;
    }
    if let Some(key) = key
        && (key.shortcut || text.starts_with(char::is_control))
    {
        return Route::Winit;
    }
    // Without a range, the location is `NSNotFound`.
    if range.location != NSNotFound as usize && range.length > 0 {
        return Route::Handler {
            replaces: range.length,
        };
    }
    match key {
        None => Route::Handler { replaces: 0 },
        Some(key) if text.is_empty() || key.characters == text => Route::Winit,
        Some(_) => Route::Commit,
    }
}

/// Makes `winit` report text in place of the current key press. It does so
/// when a composition finishes, so this starts one and finishes it at once.
fn commit(view: &NSView, text: &str) {
    compose_and_finish(view, text, text);
}

/// Makes `winit` ignore the current key press, by finishing a composition as
/// nothing.
fn swallow_key(view: &NSView) {
    compose_and_finish(view, " ", "");
}

fn compose_and_finish(view: &NSView, composition: &str, result: &str) {
    let composition = NSString::from_str(composition);
    let result = NSString::from_str(result);
    let end = NSRange::new(composition.length(), 0);
    let nowhere = NSRange::new(NSNotFound as usize, 0);
    // SAFETY: The class we extended has both methods. They take a string and
    // ranges, as here, and return nothing.
    unsafe {
        let () = msg_send![
            super(view, original_class()),
            setMarkedText: &*composition,
            selectedRange: end,
            replacementRange: nowhere
        ];
        let () = msg_send![
            super(view, original_class()),
            insertText: &*result,
            replacementRange: nowhere
        ];
    }
}

/// macOS sends either plain or formatted text.
fn string_from(text: &AnyObject) -> Option<String> {
    // SAFETY: Every object that can be passed as text answers this question.
    let is_a = |class: &AnyClass| -> bool { unsafe { msg_send![text, isKindOfClass: class] } };
    let pointer: *const AnyObject = text;
    if is_a(NSAttributedString::class()) {
        // SAFETY: The object's class was just checked.
        let text = unsafe { &*pointer.cast::<NSAttributedString>() };
        Some(text.string().to_string())
    } else if is_a(NSString::class()) {
        // SAFETY: The object's class was just checked.
        Some(unsafe { &*pointer.cast::<NSString>() }.to_string())
    } else {
        None
    }
}

/// Makes the input method forget its composition, after a field has kept or
/// dropped it. `winit` then reports an empty composition.
///
/// # Safety
///
/// `view` must be the live `NSView` of a `winit` window.
pub unsafe fn forget_composition(view: NonNull<c_void>) {
    // SAFETY: The caller promises that this is a live `winit` view, which has
    // this method. It takes and returns nothing.
    unsafe {
        let view: &AnyObject = view.cast().as_ref();
        let () = msg_send![view, unmarkText];
    }
}

/// Opens the emoji and symbol picker. Its choice arrives through [`watch`].
pub fn show_emoji_picker() {
    let main_thread = MainThreadMarker::new().expect("the picker opens on the main thread");
    let app: Retained<NSApplication> = NSApplication::sharedApplication(main_thread);
    app.orderFrontCharacterPalette(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOWHERE: NSRange = NSRange {
        location: NSNotFound as usize,
        length: 0,
    };

    fn key(characters: &str) -> KeyPress {
        KeyPress {
            characters: characters.into(),
            shortcut: false,
        }
    }

    #[test]
    fn ordinary_typing_and_compositions_are_left_to_winit() {
        assert_eq!(route("e", Some(&key("e")), false, NOWHERE), Route::Winit);
        assert_eq!(route("©", Some(&key("©")), false, NOWHERE), Route::Winit);
        assert_eq!(route("é", Some(&key("e")), true, NOWHERE), Route::Winit);
        assert_eq!(route("日本", None, true, NOWHERE), Route::Winit);
    }

    #[test]
    fn text_without_a_key_press_goes_to_the_handler() {
        let handler = Route::Handler { replaces: 0 };
        assert_eq!(route("🎸", None, false, NOWHERE), handler);
    }

    #[test]
    fn text_that_differs_from_its_key_is_committed() {
        assert_eq!(
            route("\u{3000}", Some(&key(" ")), false, NOWHERE),
            Route::Commit
        );
        assert_eq!(route("，", Some(&key(",")), false, NOWHERE), Route::Commit);
    }

    #[test]
    fn a_choice_from_the_accent_menu_replaces_the_letter() {
        let range = NSRange::new(0, 1);
        let handler = Route::Handler { replaces: 1 };
        assert_eq!(route("é", None, false, range), handler, "clicked");
        assert_eq!(route("é", Some(&key("2")), false, range), handler, "typed");
    }

    #[test]
    fn shortcuts_and_control_characters_insert_nothing() {
        let shortcut = KeyPress {
            shortcut: true,
            ..key("c")
        };
        assert_eq!(route("с", Some(&shortcut), false, NOWHERE), Route::Winit);
        assert_eq!(
            route("\u{3}", Some(&key("\r")), false, NOWHERE),
            Route::Winit
        );
    }
}
