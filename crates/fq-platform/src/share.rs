//! Helping someone share a file: a web page for uploading it, the file shown in Finder, and
//! the Mac's own sharing menu. Nothing is sent from here.

/// The only address that is ever opened. Nothing is added to it.
pub const UPLOAD_PAGE: &str = "https://soundcloud.com/upload";

#[cfg(target_os = "macos")]
pub use macos::{open_upload_page, show_in_finder, show_sharing_menu};

#[cfg(target_os = "macos")]
mod macos {
    use std::{cell::RefCell, ffi::c_void, path::Path, ptr::NonNull};

    use block2::RcBlock;
    use objc2::{rc::Retained, runtime::AnyObject};
    use objc2_app_kit::{NSSharingServicePicker, NSView, NSWorkspace};
    use objc2_foundation::{
        MainThreadMarker, NSArray, NSOperationQueue, NSPoint, NSRect, NSRectEdge, NSSize, NSString,
        NSURL,
    };

    use super::UPLOAD_PAGE;

    thread_local! {
        /// Kept while its menu may be open.
        static PICKER: RefCell<Option<Retained<NSSharingServicePicker>>> =
            const { RefCell::new(None) };
    }

    fn file_url(file: &Path) -> Retained<NSURL> {
        let path = NSString::from_str(&file.to_string_lossy());
        // SAFETY: Reads the string. Any path makes an address.
        unsafe { NSURL::fileURLWithPath(&path) }
    }

    /// Opens the page for uploading in the browser. Returns whether one took it.
    pub fn open_upload_page() -> bool {
        let address = NSString::from_str(UPLOAD_PAGE);
        // SAFETY: Reads the string, and gives nothing if it is not an address.
        let Some(url) = (unsafe { NSURL::URLWithString(&address) }) else {
            return false;
        };
        // SAFETY: Both are valid, and the call takes nothing else from us.
        unsafe { NSWorkspace::sharedWorkspace().openURL(&url) }
    }

    /// Opens a Finder window with this file chosen.
    pub fn show_in_finder(file: &Path) {
        let files = NSArray::from_vec(vec![file_url(file)]);
        // SAFETY: Both are valid, and the array holds only addresses.
        unsafe { NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&files) };
    }

    /// Opens the Mac's menu of ways to send this file, above a point of the view. It opens
    /// a moment later: the menu keeps the main thread until it closes, which must not happen
    /// while the program is still in the middle of handling an event.
    ///
    /// # Safety
    ///
    /// `view` must be the live `NSView` of a window.
    pub unsafe fn show_sharing_menu(view: NonNull<c_void>, point: [f64; 2], file: &Path) {
        MainThreadMarker::new().expect("menus are only used on the main thread");
        // SAFETY: The caller promises that this is a live view, which is then kept alive.
        let Some(view) = (unsafe { Retained::retain(view.cast::<NSView>().as_ptr()) }) else {
            return;
        };
        let url = file_url(file);
        let open = RcBlock::new(move || open_menu(&view, point, url.clone()));
        // SAFETY: The block is run once, on the main thread, where it was made.
        unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&open) };
    }

    fn open_menu(view: &NSView, point: [f64; 2], url: Retained<NSURL>) {
        let main = MainThreadMarker::new().expect("the main queue runs on the main thread");
        // An address is an object, which is all that the array must hold.
        let item: Retained<AnyObject> = Retained::into_super(Retained::into_super(url));
        let items = NSArray::from_vec(vec![item]);
        // SAFETY: We are on the main thread, and the items are valid.
        let picker = unsafe { NSSharingServicePicker::initWithItems(main.alloc(), &items) };
        let place = NSRect::new(NSPoint::new(point[0], point[1]), NSSize::new(1.0, 1.0));
        // SAFETY: The view is alive, and the place is in its own points.
        unsafe {
            picker.showRelativeToRect_ofView_preferredEdge(place, view, NSRectEdge::NSMinYEdge)
        };
        PICKER.with(|kept| *kept.borrow_mut() = Some(picker));
    }
}
