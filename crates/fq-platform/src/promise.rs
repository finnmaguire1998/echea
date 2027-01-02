//! Files that are dragged as a promise: Voice Memos and some other apps make the file only once
//! it is let go. `winit` hears nothing of these, so a view of our own takes them, above the
//! window's contents. It is not seen, and clicks go through it.

use std::{
    ffi::c_void,
    path::PathBuf,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use objc2::{
    ClassType, DeclaredClass, declare_class, msg_send_id,
    mutability::MainThreadOnly,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, ProtocolObject},
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSDragOperation, NSDraggingDestination, NSDraggingInfo,
    NSFilePromiseReceiver, NSPasteboard, NSPasteboardTypeFileURL, NSView,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDictionary, NSError, NSObjectProtocol, NSOperationQueue, NSPoint,
    NSString, NSURL,
};

/// What a drag that may be promised does.
#[derive(Debug)]
pub enum Drag {
    /// Files are held over the window. If `promised`, these are only their names.
    Over {
        paths: Vec<PathBuf>,
        promised: bool,
    },
    /// The pointer has moved.
    Moved,
    Left,
    /// Files that exist already were let go.
    Files(Vec<PathBuf>),
    /// Promised files were let go, and are being fetched into `folder`. A [`Drag::Fetched`]
    /// follows for each name, and one may arrive before this.
    Promised {
        id: u64,
        names: Vec<String>,
        folder: PathBuf,
    },
    /// One of them is there, or could not be fetched.
    Fetched {
        id: u64,
        file: Option<PathBuf>,
    },
}

/// Hears what is dragged. It is called on the main thread, but [`Drag::Fetched`] is not.
type Hear = Arc<dyn Fn(Drag) + Send + Sync>;

/// The items say their names in one of these.
const NAMES: [&str; 2] = [
    "com.apple.pasteboard.promised-suggested-file-name",
    "public.url-name",
];
/// What a recording is called until its name is known.
const NO_NAME: &str = "Recording";

/// Fetches made so far, which names each one and its folder.
static FETCHES: AtomicU64 = AtomicU64::new(0);

struct Ivars {
    hear: Hear,
    /// Where macOS calls us back as each file arrives.
    queue: Retained<NSOperationQueue>,
}

declare_class!(
    /// Takes promised files for the view that it covers.
    struct Catcher;

    // SAFETY: `NSView` may have subclasses, this is only used on the main thread, and it does
    // not implement `Drop`.
    unsafe impl ClassType for Catcher {
        type Super = NSView;
        type Mutability = MainThreadOnly;
        const NAME: &'static str = "EcheaPromiseCatcher";
    }

    impl DeclaredClass for Catcher {
        type Ivars = Ivars;
    }

    unsafe impl NSObjectProtocol for Catcher {}

    // SAFETY: The signatures are the ones that AppKit documents.
    unsafe impl Catcher {
        /// Never under the pointer, so that every click goes to the window. Dragging does not
        /// ask this.
        #[method_id(hitTest:)]
        fn hit_test(&self, _: NSPoint) -> Option<Retained<NSView>> {
            None
        }
    }

    // SAFETY: The signatures are the ones that AppKit documents.
    unsafe impl NSDraggingDestination for Catcher {
        #[method(draggingEntered:)]
        fn entered(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            // SAFETY: AppKit gives a live drag.
            let board = unsafe { sender.draggingPasteboard() };
            let files = real_files(&board);
            let (paths, promised) = if files.is_empty() {
                (names(&board).into_iter().map(PathBuf::from).collect(), true)
            } else {
                (files, false)
            };
            (self.ivars().hear)(Drag::Over { paths, promised });
            NSDragOperation::Copy
        }

        #[method(draggingUpdated:)]
        fn updated(&self, _: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            (self.ivars().hear)(Drag::Moved);
            NSDragOperation::Copy
        }

        #[method(draggingExited:)]
        fn exited(&self, _: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            (self.ivars().hear)(Drag::Left);
        }

        #[method(performDragOperation:)]
        fn perform(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> Bool {
            // SAFETY: AppKit gives a live drag.
            let board = unsafe { sender.draggingPasteboard() };
            let files = real_files(&board);
            if !files.is_empty() {
                (self.ivars().hear)(Drag::Files(files));
                return Bool::YES;
            }
            Bool::new(self.fetch(&board))
        }
    }
);

impl Catcher {
    /// Asks for each promised file. Returns whether there was one.
    fn fetch(&self, board: &NSPasteboard) -> bool {
        let receivers = receivers(board);
        if receivers.is_empty() {
            (self.ivars().hear)(Drag::Left);
            return false;
        }
        let id = FETCHES.fetch_add(1, Ordering::Relaxed);
        let process = std::process::id();
        let folder = std::env::temp_dir().join(format!("echea-promised-{process}-{id}"));
        let made = std::fs::create_dir_all(&folder);
        let suggested = names(board);
        // SAFETY: Reads a path into an address.
        let address = unsafe {
            NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&folder.to_string_lossy()), true)
        };
        let options = NSDictionary::new();
        let mut names = Vec::new();
        for receiver in &receivers {
            let hear = Arc::clone(&self.ivars().hear);
            let reader =
                block2::StackBlock::new(move |url: NonNull<NSURL>, error: *mut NSError| {
                    // SAFETY: macOS gives a live address for each file.
                    let path = unsafe { url.as_ref().path() };
                    let file = path.map(|path| PathBuf::from(path.to_string()));
                    let file = file.filter(|_| error.is_null());
                    hear(Drag::Fetched { id, file });
                })
                .copy();
            if made.is_ok() {
                // SAFETY: The folder exists, there are no options, and the block may be called
                // on any thread, as it only holds what may be shared.
                unsafe {
                    receiver.receivePromisedFilesAtDestination_options_operationQueue_reader(
                        &address,
                        &options,
                        &self.ivars().queue,
                        &reader,
                    );
                }
            }
            // SAFETY: Only reads what the receiver knows.
            let own = unsafe { receiver.fileNames() };
            if own.is_empty() {
                let next = suggested.get(names.len()).cloned();
                names.push(next.unwrap_or_else(|| NO_NAME.into()));
            } else {
                names.extend(own.iter().map(|name| name.to_string()));
            }
        }
        let count = names.len();
        (self.ivars().hear)(Drag::Promised { id, names, folder });
        if made.is_err() {
            for _ in 0..count {
                (self.ivars().hear)(Drag::Fetched { id, file: None });
            }
        }
        true
    }
}

/// The files that the drag names which exist already, as a drag from the Finder does.
fn real_files(board: &NSPasteboard) -> Vec<PathBuf> {
    // SAFETY: The pasteboard is valid, and gives its items or nothing.
    let Some(items) = (unsafe { board.pasteboardItems() }) else {
        return Vec::new();
    };
    let paths = items.iter().filter_map(|item| {
        // SAFETY: The item is valid, and the type is a constant of AppKit.
        let address = unsafe { item.stringForType(NSPasteboardTypeFileURL) }?;
        // SAFETY: Reads the text as an address, and gives nothing if it is not one.
        let url = unsafe { NSURL::URLWithString(&address) }?;
        // SAFETY: Only reads the address.
        let path = unsafe { url.filePathURL()?.path() }?;
        Some(PathBuf::from(path.to_string()))
    });
    paths.filter(|path| path.exists()).collect()
}

/// What the promised files are called, as far as is known before they are fetched.
fn names(board: &NSPasteboard) -> Vec<String> {
    // SAFETY: As in `real_files`.
    let Some(items) = (unsafe { board.pasteboardItems() }) else {
        return vec![NO_NAME.into()];
    };
    let names = items.iter().map(|item| {
        let name = NAMES.iter().find_map(|kind| {
            // SAFETY: The item is valid, and gives the text or nothing.
            unsafe { item.stringForType(&NSString::from_str(kind)) }
        });
        name.map_or_else(|| NO_NAME.into(), |name| name.to_string())
    });
    let names: Vec<String> = names.collect();
    if names.is_empty() {
        vec![NO_NAME.into()]
    } else {
        names
    }
}

/// One for each promise on the pasteboard.
fn receivers(board: &NSPasteboard) -> Vec<Retained<NSFilePromiseReceiver>> {
    let class: *const AnyClass = NSFilePromiseReceiver::class();
    // SAFETY: A class is an object, and an array may hold it.
    let class: &AnyObject = unsafe { &*class.cast() };
    // SAFETY: Makes an array that holds the one class.
    let classes: Retained<NSArray> =
        unsafe { msg_send_id![NSArray::<AnyObject>::class(), arrayWithObject: class] };
    let none: Option<&NSDictionary> = None;
    // SAFETY: The classes can read from a pasteboard, and there are no options.
    let found: Option<Retained<NSArray>> =
        unsafe { msg_send_id![board, readObjectsForClasses: &*classes, options: none] };
    let Some(found) = found else {
        return Vec::new();
    };
    found
        .iter()
        .filter_map(|object| {
            let object: *const AnyObject = object;
            // SAFETY: Only objects of the classes that were asked for are given, and it is
            // live, so it can be held on to.
            unsafe { Retained::retain(object.cast_mut().cast::<NSFilePromiseReceiver>()) }
        })
        .collect()
}

/// Takes promised files that are dragged over `view`. Returns whether it could.
///
/// # Safety
///
/// `view` must be the live `NSView` of a window.
pub unsafe fn watch(view: NonNull<c_void>, hear: impl Fn(Drag) + Send + Sync + 'static) -> bool {
    let Some(main) = MainThreadMarker::new() else {
        return false;
    };
    // SAFETY: The caller promises that this is a live view.
    let view: &NSView = unsafe { view.cast().as_ref() };
    // SAFETY: Makes a queue.
    let queue = unsafe { NSOperationQueue::new() };
    let catcher = main.alloc::<Catcher>().set_ivars(Ivars {
        hear: Arc::new(hear),
        queue,
    });
    let frame = view.bounds();
    // SAFETY: This is how `NSView` is made.
    let catcher: Retained<Catcher> = unsafe { msg_send_id![super(catcher), initWithFrame: frame] };
    // SAFETY: Only sets how it follows the size of the view that it is in.
    unsafe {
        catcher.setAutoresizingMask(
            NSAutoresizingMaskOptions::NSViewWidthSizable
                | NSAutoresizingMaskOptions::NSViewHeightSizable,
        );
        // SAFETY: Gives the types that the receiver reads.
        let types = NSFilePromiseReceiver::readableDraggedTypes();
        catcher.registerForDraggedTypes(&types);
        // The view keeps it for as long as it lives.
        view.addSubview(&catcher);
    }
    true
}
