//! The Mac's own window that says what an app is.

/// What the window says, from top to bottom, below the app's icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub name: String,
    pub version: String,
    /// In brackets after the version.
    pub build: String,
    /// What the app is.
    pub line: String,
    /// The name and the address of each, in one row. They open in the browser.
    pub links: Vec<(String, String)>,
    pub small_print: String,
}

#[cfg(target_os = "macos")]
impl About {
    /// Shows the window, or brings it to the front if it is open.
    pub fn show(&self, main: objc2_foundation::MainThreadMarker) {
        macos::show(self, main);
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::{rc::Retained, runtime::AnyObject};
    use objc2_app_kit::{
        NSAboutPanelOptionApplicationName, NSAboutPanelOptionApplicationVersion,
        NSAboutPanelOptionCredits, NSAboutPanelOptionVersion, NSApplication, NSColor, NSFont,
        NSFontAttributeName, NSForegroundColorAttributeName, NSLinkAttributeName,
        NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSTextAlignment,
    };
    use objc2_foundation::{
        MainThreadMarker, NSAttributedString, NSDictionary, NSMutableAttributedString, NSString,
        NSURL, ns_string,
    };

    use super::About;

    /// As tall as the text of a dialog.
    const TEXT_SIZE: f64 = 13.0;
    /// Between the line and the links, in points.
    const GAP: f64 = 8.0;

    pub fn show(about: &About, main: MainThreadMarker) {
        let text =
            |text: &str| Retained::into_super(Retained::into_super(NSString::from_str(text)));
        let credits =
            Retained::into_super(Retained::into_super(Retained::into_super(words(about))));
        // SAFETY: AppKit has these names from the start to the end of the program.
        let keys = unsafe {
            [
                NSAboutPanelOptionApplicationName,
                NSAboutPanelOptionApplicationVersion,
                NSAboutPanelOptionVersion,
                NSAboutPanelOptionCredits,
                // AppKit documents this one, but has no constant for it.
                ns_string!("Copyright"),
            ]
        };
        let values: Vec<Retained<AnyObject>> = vec![
            text(&about.name),
            text(&about.version),
            text(&about.build),
            credits,
            text(&about.small_print),
        ];
        let options = NSDictionary::from_vec(&keys, values);
        // SAFETY: Each value is of the kind that AppKit documents for its key.
        unsafe {
            NSApplication::sharedApplication(main)
                .orderFrontStandardAboutPanelWithOptions(&options);
        }
    }

    /// The line, and the links below it.
    fn words(about: &About) -> Retained<NSMutableAttributedString> {
        let mut all = NSMutableAttributedString::from_nsstring(ns_string!(""));
        let mut add = |text: &str, address: Option<&str>| {
            // SAFETY: The piece is a whole text of its own, which this copies.
            unsafe { all.appendAttributedString(&piece(text, address)) };
        };
        add(&about.line, None);
        add("\n", None);
        for (place, (name, address)) in about.links.iter().enumerate() {
            if place > 0 {
                add("\u{2003}", None);
            }
            add(name, Some(address));
        }
        all
    }

    fn piece(text: &str, address: Option<&str>) -> Retained<NSAttributedString> {
        // SAFETY: Making and setting up new objects has no conditions. The names are there for
        // as long as the program runs, and each value is of the kind that its name asks for.
        unsafe {
            let style = NSMutableParagraphStyle::new();
            style.setAlignment(NSTextAlignment::Center);
            style.setParagraphSpacing(GAP);
            let font = NSFont::systemFontOfSize(TEXT_SIZE);
            // Follows light and dark. Without it, text is black in both.
            let color = NSColor::labelColor();
            let mut keys = vec![
                NSParagraphStyleAttributeName,
                NSFontAttributeName,
                NSForegroundColorAttributeName,
            ];
            let mut values: Vec<Retained<AnyObject>> = vec![
                Retained::cast(style),
                Retained::cast(font),
                Retained::cast(color),
            ];
            if let Some(url) = address.and_then(|to| NSURL::URLWithString(&NSString::from_str(to)))
            {
                keys.push(NSLinkAttributeName);
                values.push(Retained::cast(url));
            }
            NSAttributedString::new_with_attributes(
                &NSString::from_str(text),
                &NSDictionary::from_vec(&keys, values),
            )
        }
    }
}
