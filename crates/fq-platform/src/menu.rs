//! The Mac's menu bar.
//!
//! What the menus have is plain data, so that it can be made and tested on any
//! system. Only a Mac can show it.

#[cfg(target_os = "macos")]
pub use macos::MenuBar;

/// One menu of the bar. The first always shows the program's name, whatever its
/// title is.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Line,
    /// `id` comes back when someone chooses it.
    Choice {
        id: usize,
        name: String,
        /// Only shown. The program itself must act on them.
        keys: Option<MenuKeys>,
        ticked: bool,
        enabled: bool,
    },
    /// A menu inside a menu.
    Submenu {
        name: String,
        enabled: bool,
        items: Vec<Item>,
    },
    /// Done by macOS itself.
    System(SystemItem),
}

/// Held with Command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuKeys {
    /// A small letter, a symbol, or the character that macOS has for a key without one.
    pub key: char,
    pub shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemItem {
    About,
    Hide,
    /// Closes the window, as its close button does. Otherwise the program would stop at
    /// once, without a chance to ask about unsaved work.
    Quit,
    /// `keys` is whether Command M does it too.
    Minimise {
        keys: bool,
    },
    Zoom,
    /// `on` is whether the window fills the screen now, so that this ends it.
    FullScreen {
        on: bool,
        enabled: bool,
    },
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{cell::OnceCell, ffi::c_void, ptr::NonNull};

    use objc2::{
        ClassType, DeclaredClass, declare_class, msg_send_id,
        mutability::MainThreadOnly,
        rc::Retained,
        runtime::{AnyObject, NSObject, Sel},
        sel,
    };
    use objc2_app_kit::{
        NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSEvent,
        NSEventModifierFlags, NSMenu, NSMenuItem, NSView, NSWindow,
    };
    use objc2_foundation::{
        MainThreadMarker, NSDictionary, NSInteger, NSNumber, NSString, NSUserDefaults, ns_string,
    };

    use super::{Item, Menu, MenuKeys, SystemItem};
    use crate::about_window::About;

    struct Chosen {
        /// Gets the id of a choice.
        choice: Box<dyn Fn(usize)>,
        /// What the app says about itself, if that is more than macOS knows.
        about: OnceCell<About>,
    }

    declare_class!(
        /// Hears which item was chosen.
        struct Chooser;

        // SAFETY: `NSObject` has no rules for its subclasses, this may only be used on the
        // main thread, and it does not implement `Drop`.
        unsafe impl ClassType for Chooser {
            type Super = NSObject;
            type Mutability = MainThreadOnly;
            const NAME: &'static str = "EcheaMenuChooser";
        }

        impl DeclaredClass for Chooser {
            type Ivars = Chosen;
        }

        // SAFETY: The signatures are the ones that AppKit uses for actions.
        unsafe impl Chooser {
            #[method(choose:)]
            fn choose(&self, item: &NSMenuItem) {
                // SAFETY: Reading a number on the main thread has no conditions.
                let id = unsafe { item.tag() };
                if let Ok(id) = usize::try_from(id) {
                    (self.ivars().choice)(id);
                }
            }

            #[method(showAbout:)]
            fn show_about(&self, _: &NSMenuItem) {
                if let Some(about) = self.ivars().about.get() {
                    about.show(MainThreadMarker::from(self));
                }
            }
        }
    );

    declare_class!(
        /// A menu that shows keys but never acts on them. An ordinary one would take them
        /// before the window could see them, so Copy would never reach a text field. A
        /// delegate that says it has no keys does not stop that.
        struct QuietMenu;

        // SAFETY: `NSMenu` may have subclasses, this may only be used on the main thread,
        // as `NSMenu` itself, and it does not implement `Drop`.
        unsafe impl ClassType for QuietMenu {
            type Super = NSMenu;
            type Mutability = MainThreadOnly;
            const NAME: &'static str = "EcheaQuietMenu";
        }

        impl DeclaredClass for QuietMenu {}

        // SAFETY: The signature is the one that AppKit documents.
        unsafe impl QuietMenu {
            #[method(performKeyEquivalent:)]
            fn take_key(&self, _: &NSEvent) -> bool {
                false
            }
        }
    );

    impl QuietMenu {
        fn with_title(main: MainThreadMarker, title: &NSString) -> Retained<NSMenu> {
            let made = main.alloc::<Self>().set_ivars(());
            // SAFETY: This is how `NSMenu` is made.
            let made: Retained<Self> = unsafe { msg_send_id![super(made), initWithTitle: title] };
            Retained::into_super(made)
        }
    }

    /// The menu bar, for as long as this is kept.
    pub struct MenuBar {
        window: Retained<NSWindow>,
        /// The app's name, for the items that say it.
        app: &'static str,
        /// Items do not keep this alive.
        chooser: Retained<Chooser>,
        /// What the bar has now, and the system's menu for each.
        shown: Vec<(Menu, Retained<NSMenu>)>,
        main: MainThreadMarker,
    }

    impl MenuBar {
        /// `chosen` gets the id of each choice that someone makes, on the main thread. The
        /// bar stays as it was until [`show`](Self::show) is called. `None` if the view
        /// has no window.
        ///
        /// # Safety
        ///
        /// `view` must be the live `NSView` of a window.
        pub unsafe fn new(
            view: NonNull<c_void>,
            app: &'static str,
            chosen: impl Fn(usize) + 'static,
        ) -> Option<Self> {
            let main = MainThreadMarker::new().expect("menus are only used on the main thread");
            // SAFETY: The caller promises that this is a live view.
            let view: &NSView = unsafe { view.cast().as_ref() };
            let window = view.window()?;
            let chooser = main.alloc::<Chooser>().set_ivars(Chosen {
                choice: Box::new(chosen),
                about: OnceCell::new(),
            });
            // SAFETY: This is how `NSObject` is made.
            let chooser = unsafe { msg_send_id![super(chooser), init] };
            leave_out_extras(main);
            Some(Self {
                window,
                app,
                chooser,
                shown: Vec::new(),
                main,
            })
        }

        /// Has the About window say this. Otherwise it says what macOS knows about the app.
        /// Only the first time counts, and only before [`show`](Self::show).
        pub fn set_about(&mut self, about: About) {
            let _ = self.chooser.ivars().about.set(about);
        }

        /// Shows these menus. It only touches the items that changed, so it is cheap to
        /// call often.
        pub fn show(&mut self, menus: Vec<Menu>) {
            let same = self.shown.len() == menus.len()
                && self.shown.iter().zip(&menus).all(|((old, _), new)| {
                    old.title == new.title && old.items.len() == new.items.len()
                });
            if !same {
                return self.start_again(menus);
            }
            for ((old, menu), new) in self.shown.iter().zip(&menus) {
                for (place, (old, new)) in old.items.iter().zip(&new.items).enumerate() {
                    if old != new {
                        let place = place as NSInteger;
                        // SAFETY: We are on the main thread, and the menu has an item here,
                        // because it was given one for each of `old.items`.
                        unsafe {
                            menu.removeItemAtIndex(place);
                            menu.insertItem_atIndex(&self.item(new), place);
                        }
                    }
                }
            }
            for ((old, _), new) in self.shown.iter_mut().zip(menus) {
                *old = new;
            }
        }

        fn start_again(&mut self, menus: Vec<Menu>) {
            let bar = NSMenu::new(self.main);
            self.shown.clear();
            for menu in menus {
                let made = self.menu(&menu.title, &menu.items);
                let holder = NSMenuItem::new(self.main);
                holder.setSubmenu(Some(&made));
                bar.addItem(&holder);
                self.shown.push((menu, made));
            }
            let app = NSApplication::sharedApplication(self.main);
            // SAFETY: We are on the main thread. macOS puts its box for searching the menus
            // in this one, which nobody sees. The app has its own search.
            unsafe { app.setHelpMenu(Some(&NSMenu::new(self.main))) };
            app.setMainMenu(Some(&bar));
        }

        fn menu(&self, title: &str, items: &[Item]) -> Retained<NSMenu> {
            let title = NSString::from_str(title);
            let is_ours = |item: &Item| matches!(item, Item::Choice { .. } | Item::Submenu { .. });
            let made = if items.iter().any(is_ours) {
                let made = QuietMenu::with_title(self.main, &title);
                // We say what is faint. In the other menus, macOS does.
                // SAFETY: Setting up a new menu on the main thread has no conditions.
                unsafe { made.setAutoenablesItems(false) };
                made
            } else {
                // SAFETY: As above.
                unsafe { NSMenu::initWithTitle(self.main.alloc(), &title) }
            };
            for item in items {
                made.addItem(&self.item(item));
            }
            made
        }

        fn item(&self, item: &Item) -> Retained<NSMenuItem> {
            match item {
                Item::Line => NSMenuItem::separatorItem(self.main),
                Item::Choice {
                    id,
                    name,
                    keys,
                    ticked,
                    enabled,
                } => {
                    let made = self.named(name, sel!(choose:), *keys);
                    let state = if *ticked {
                        NSControlStateValueOn
                    } else {
                        NSControlStateValueOff
                    };
                    // SAFETY: We are on the main thread, the target has this action, and an
                    // item forgets its target when the target goes away.
                    unsafe {
                        made.setTarget(Some(&self.chooser));
                        made.setTag(*id as NSInteger);
                        made.setState(state);
                        made.setEnabled(*enabled);
                    }
                    made
                }
                Item::Submenu {
                    name,
                    enabled,
                    items,
                } => {
                    let made = NSMenuItem::new(self.main);
                    // SAFETY: Changing a new item on the main thread has no conditions.
                    unsafe {
                        made.setTitle(&NSString::from_str(name));
                        made.setEnabled(*enabled);
                    }
                    made.setSubmenu(Some(&self.menu(name, items)));
                    made
                }
                Item::System(item) => self.system_item(*item),
            }
        }

        /// Each goes to whatever answers to its action, which for Quit is always the window.
        fn system_item(&self, item: SystemItem) -> Retained<NSMenuItem> {
            let key = |key| Some(MenuKeys { key, shift: false });
            match item {
                SystemItem::About => {
                    let name = format!("About {}", self.app);
                    if self.chooser.ivars().about.get().is_none() {
                        return self.named(&name, sel!(orderFrontStandardAboutPanel:), None);
                    }
                    let made = self.named(&name, sel!(showAbout:), None);
                    // SAFETY: We are on the main thread, the target has this action, and an
                    // item forgets its target when the target goes away.
                    unsafe { made.setTarget(Some(&self.chooser)) };
                    made
                }
                SystemItem::Hide => {
                    self.named(&format!("Hide {}", self.app), sel!(hide:), key('h'))
                }
                SystemItem::Quit => {
                    let name = format!("Quit {}", self.app);
                    let made = self.named(&name, sel!(performClose:), key('q'));
                    // SAFETY: Every window has this action, and an item forgets its target
                    // when the target goes away.
                    unsafe { made.setTarget(Some(&self.window)) };
                    made
                }
                SystemItem::Minimise { keys } => {
                    let keys = keys.then_some('m').and_then(key);
                    self.named("Minimise", sel!(performMiniaturize:), keys)
                }
                SystemItem::Zoom => self.named("Zoom", sel!(performZoom:), None),
                SystemItem::FullScreen { on, enabled } => {
                    let name = if on {
                        "Exit full screen"
                    } else {
                        "Enter full screen"
                    };
                    let made = self.named(name, sel!(toggleFullScreen:), None);
                    // SAFETY: Changing an item on the main thread has no conditions.
                    unsafe { made.setEnabled(enabled) };
                    made
                }
            }
        }

        fn named(&self, name: &str, action: Sel, keys: Option<MenuKeys>) -> Retained<NSMenuItem> {
            let key = keys.map_or(String::new(), |keys| keys.key.to_string());
            // SAFETY: We are on the main thread, and AppKit has or we made every action.
            let made = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    self.main.alloc(),
                    &NSString::from_str(name),
                    Some(action),
                    &NSString::from_str(&key),
                )
            };
            let mut held = NSEventModifierFlags::NSEventModifierFlagCommand;
            if keys.is_some_and(|keys| keys.shift) {
                held |= NSEventModifierFlags::NSEventModifierFlagShift;
            }
            made.setKeyEquivalentModifierMask(held);
            made
        }
    }

    /// macOS adds items of its own to Edit and View, for dictation, symbols and tabs. The
    /// app has none of these.
    fn leave_out_extras(main: MainThreadMarker) {
        NSWindow::setAllowsAutomaticWindowTabbing(false, main);
        let yes = || Retained::into_super(Retained::into_super(NSNumber::new_bool(true)));
        let settings = NSDictionary::from_vec(
            &[
                ns_string!("NSDisabledDictationMenuItem"),
                ns_string!("NSDisabledCharacterPaletteMenuItem"),
            ],
            vec![yes(), yes()],
        );
        // SAFETY: Both settings are true or false. This lasts until the program ends, and
        // is not saved.
        unsafe {
            NSUserDefaults::standardUserDefaults().registerDefaults(&Retained::cast::<
                NSDictionary<NSString, AnyObject>,
            >(settings));
        }
    }
}
