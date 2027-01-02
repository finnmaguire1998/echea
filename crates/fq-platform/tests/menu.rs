//! Makes the real menu bar, which is never shown, and checks that its menus leave every
//! key to the program.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::menus_show_keys_but_leave_them_to_the_app();
    println!("the menus show keys, and leave them to the app");
    macos::about_says_what_the_app_gave_it();
    println!("About says what the app gave it, in one window");
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{cell::RefCell, ptr::NonNull, rc::Rc};

    use fq_platform::{
        about_window::About,
        menu::{Item, Menu, MenuBar, MenuKeys, SystemItem},
    };
    use objc2::{ClassType, rc::Retained};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSEvent, NSEventModifierFlags, NSEventType,
        NSLinkAttributeName, NSMenu, NSMenuItem, NSTextField, NSTextView, NSView, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{
        MainThreadMarker, NSCopying, NSDate, NSObjectProtocol, NSPoint, NSRect, NSRunLoop, NSSize,
        NSString, NSURL,
    };

    fn window(main: MainThreadMarker) -> Retained<NSWindow> {
        let content = NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(900.0, 600.0));
        // SAFETY: The arguments are valid, and turning off this setting leaves
        // `Retained` as the window's only owner.
        unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                main.alloc(),
                content,
                NSWindowStyleMask::Titled | NSWindowStyleMask::Resizable,
                NSBackingStoreType::NSBackingStoreBuffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        }
    }

    /// What macOS sends when someone presses Command and a letter.
    fn press(letter: &str) -> Retained<NSEvent> {
        let letter = NSString::from_str(letter);
        // SAFETY: These are what a key press has.
        let event = unsafe {
            NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown,
                NSPoint::new(0.0, 0.0),
                NSEventModifierFlags::NSEventModifierFlagCommand,
                0.0,
                0,
                None,
                &letter,
                &letter,
                false,
                8,
            )
        };
        event.expect("a key press")
    }

    fn choice(id: usize, name: &str, key: char, enabled: bool) -> Item {
        Item::Choice {
            id,
            name: name.into(),
            keys: Some(MenuKeys { key, shift: false }),
            ticked: false,
            enabled,
        }
    }

    fn menus(can_paste: bool) -> Vec<Menu> {
        let menu = |title: &str, items| Menu {
            title: title.into(),
            items,
        };
        vec![
            menu("Echea", vec![Item::System(SystemItem::About)]),
            menu(
                "Edit",
                vec![
                    choice(5, "Cut", 'x', true),
                    choice(6, "Copy", 'c', true),
                    choice(7, "Paste", 'v', can_paste),
                    choice(8, "Select all", 'a', true),
                ],
            ),
            menu(
                "View",
                vec![
                    Item::Choice {
                        id: 10,
                        name: "Theme: Black".into(),
                        keys: None,
                        ticked: true,
                        enabled: true,
                    },
                    Item::System(SystemItem::FullScreen {
                        on: false,
                        enabled: true,
                    }),
                ],
            ),
            menu(
                "Window",
                vec![
                    Item::System(SystemItem::Minimise { keys: true }),
                    Item::System(SystemItem::Zoom),
                ],
            ),
            menu("Help", vec![choice(9, "Find anything…", 'k', true)]),
            menu(
                "Songs",
                vec![
                    choice(11, "Open…", 'o', true),
                    Item::Submenu {
                        name: "Open Recent".into(),
                        enabled: true,
                        items: vec![
                            Item::Choice {
                                id: 12,
                                name: "Beat".into(),
                                keys: None,
                                ticked: false,
                                enabled: true,
                            },
                            Item::Line,
                            choice(13, "Clear this list", 'j', true),
                        ],
                    },
                ],
            ),
        ]
    }

    /// The names of a menu's items, and whether each can be chosen.
    fn names(menu: &NSMenu) -> Vec<(String, bool)> {
        // SAFETY: Reading a menu on the main thread has no conditions.
        unsafe {
            let items = menu.itemArray();
            let items = items.iter();
            items
                .map(|item| (item.title().to_string(), item.isEnabled()))
                .collect()
        }
    }

    pub fn menus_show_keys_but_leave_them_to_the_app() {
        let main = MainThreadMarker::new().expect("this test runs on the main thread");
        let app = NSApplication::sharedApplication(main);
        let window = window(main);
        let view = window.contentView().expect("a view");
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let heard = chosen.clone();
        // SAFETY: The view and its window are alive.
        let bar = unsafe {
            MenuBar::new(NonNull::from(&*view).cast(), "Echea", move |id| {
                heard.borrow_mut().push(id);
            })
        };
        let mut bar = bar.expect("the view has a window");
        bar.show(menus(false));
        // SAFETY: We are on the main thread. macOS may add to the menus by now.
        unsafe {
            app.finishLaunching();
            let soon = NSDate::dateWithTimeIntervalSinceNow(0.5);
            NSRunLoop::currentRunLoop().runUntilDate(&soon);
        }

        // SAFETY: As above, for everything that reads or uses the menus below.
        let all = unsafe {
            let bar = app.mainMenu().expect("a menu bar");
            let items = bar.itemArray();
            let menus: Vec<_> = items.iter().filter_map(|item| item.submenu()).collect();
            for menu in &menus {
                menu.update();
            }
            menus
        };
        for menu in &all {
            // SAFETY: As above.
            println!("{}: {:?}", unsafe { menu.title() }, names(menu));
        }
        let edit = &all[1];
        let expected = ["Cut", "Copy", "Paste", "Select all"];
        let expected = expected.map(|name| (name.to_owned(), name != "Paste"));
        assert_eq!(names(edit), expected);
        let expected = ["Theme: Black", "Enter full screen"].map(|name| (name.into(), true));
        assert_eq!(names(&all[2]), expected);
        assert_eq!(names(&all[4]), [("Find anything…".into(), true)]);

        // A menu inside a menu reports its choices, and takes no keys either.
        // SAFETY: As above.
        unsafe {
            let songs = &all[5];
            let expected = ["Open…", "Open Recent"].map(|name| (name.to_owned(), true));
            assert_eq!(names(songs), expected);
            let recent = songs.itemAtIndex(1).expect("Open Recent");
            let recent = recent.submenu().expect("a menu inside");
            recent.update();
            assert_eq!(names(&recent)[0], ("Beat".to_owned(), true));
            let bar = app.mainMenu().expect("a menu bar");
            assert!(!bar.performKeyEquivalent(&press("j")));
            assert_eq!(*chosen.borrow(), []);
            recent.performActionForItemAtIndex(0);
            assert_eq!(*chosen.borrow(), [12]);
            chosen.borrow_mut().clear();
        }

        // The keys show, but the bar leaves them to whatever comes next.
        // SAFETY: As above.
        unsafe {
            let copy = edit.itemAtIndex(1).expect("Copy");
            assert_eq!(copy.keyEquivalent().to_string(), "c");
            let bar = app.mainMenu().expect("a menu bar");
            assert!(!bar.performKeyEquivalent(&press("c")));
            assert!(!bar.performKeyEquivalent(&press("k")));
            assert_eq!(*chosen.borrow(), []);
            edit.performActionForItemAtIndex(1);
            assert_eq!(*chosen.borrow(), [6], "a click still works");
            // The same item in an ordinary menu takes the key, so the presses are real.
            let ordinary = NSMenu::new(main);
            ordinary.setAutoenablesItems(false);
            let copy: Retained<NSMenuItem> = copy.copy();
            ordinary.addItem(&copy);
            assert!(ordinary.performKeyEquivalent(&press("c")));
            assert_eq!(*chosen.borrow(), [6, 6]);
        }

        // Only what changed is replaced.
        // SAFETY: As above.
        unsafe {
            let [copy, paste] = [1, 2].map(|place| edit.itemAtIndex(place).expect("an item"));
            bar.show(menus(true));
            assert_eq!(edit.itemAtIndex(1).as_ref(), Some(&copy));
            assert_ne!(edit.itemAtIndex(2).as_ref(), Some(&paste));
            assert!(edit.itemAtIndex(2).expect("Paste").isEnabled());
        }
    }

    /// All the text in a view, and the address of each link.
    fn read(view: &NSView, text: &mut String, links: &mut Vec<String>) {
        // SAFETY: We are on the main thread, and each cast follows a check of the class.
        unsafe {
            if view.is_kind_of::<NSTextField>() {
                let field: Retained<NSTextField> = Retained::cast(view.retain());
                text.push_str(&field.stringValue().to_string());
                text.push('\n');
            } else if view.is_kind_of::<NSTextView>() {
                let words: Retained<NSTextView> = Retained::cast(view.retain());
                text.push_str(&words.string().to_string());
                text.push('\n');
                let storage = words.textStorage().expect("the text");
                for place in 0..storage.length() {
                    let link = storage.attribute_atIndex_effectiveRange(
                        NSLinkAttributeName,
                        place,
                        std::ptr::null_mut(),
                    );
                    let Some(link) = link else { continue };
                    let link: Retained<NSURL> = Retained::cast(link);
                    let link = link.absoluteString().expect("an address").to_string();
                    if links.last() != Some(&link) {
                        links.push(link);
                    }
                }
            }
            for inside in &view.subviews() {
                read(inside, text, links);
            }
        }
    }

    pub fn about_says_what_the_app_gave_it() {
        let main = MainThreadMarker::new().expect("this test runs on the main thread");
        let app = NSApplication::sharedApplication(main);
        let window = window(main);
        let view = window.contentView().expect("a view");
        // SAFETY: The view and its window are alive.
        let bar = unsafe { MenuBar::new(NonNull::from(&*view).cast(), "Echea", |_| {}) };
        let mut bar = bar.expect("the view has a window");
        let link = |name: &str, to: &str| (name.to_owned(), to.to_owned());
        bar.set_about(About {
            name: "Echea".into(),
            version: "1.2.3".into(),
            build: "abc1234".into(),
            line: "What the app is.".into(),
            links: vec![
                link("One", "https://example.com/one"),
                link("Two", "https://example.com/two"),
            ],
            small_print: "The small print.".into(),
        });
        bar.show(menus(true));
        // SAFETY: We are on the main thread, for everything here.
        let panels = unsafe {
            let bar = app.mainMenu().expect("a menu bar");
            let menu = bar.itemAtIndex(0).and_then(|item| item.submenu());
            let menu = menu.expect("the app's own menu");
            menu.update();
            assert_eq!(names(&menu), [("About Echea".to_owned(), true)]);
            // The second time brings the same window to the front.
            menu.performActionForItemAtIndex(0);
            menu.performActionForItemAtIndex(0);
            let windows = app.windows();
            let panels = windows.iter().filter(|window| window.isVisible());
            panels.map(|panel| panel.retain()).collect::<Vec<_>>()
        };
        assert_eq!(panels.len(), 1);
        let (mut text, mut links) = (String::new(), Vec::new());
        read(
            &panels[0].contentView().expect("a view"),
            &mut text,
            &mut links,
        );
        println!("About: {text:?} {links:?}");
        for part in [
            "Echea",
            "1.2.3 (abc1234)",
            "What the app is.",
            "One\u{2003}Two",
            "The small print.",
        ] {
            assert!(text.contains(part), "{part}");
        }
        assert_eq!(
            links,
            ["https://example.com/one", "https://example.com/two"]
        );
        panels[0].close();
    }
}
