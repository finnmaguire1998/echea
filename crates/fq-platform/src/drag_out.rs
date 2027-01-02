//! Dragging a file out of the window, to a folder or another app. The file is only made once
//! someone has taken it, so nothing is worked out until then. Only macOS does it so far.

use std::{ffi::c_void, fmt, path::PathBuf, ptr::NonNull};

/// What happens to a file that is being dragged out.
#[derive(Debug)]
pub enum News {
    /// The pointer has moved over the window.
    Moved,
    /// It was let go over the window.
    LetGo,
    /// It went somewhere else, or Escape was pressed.
    Gone,
    /// Someone wants the file written here.
    Wanted(PathBuf, Promise),
}

/// Someone waiting for a file. Dropping this says that it could not be written.
pub struct Promise(Option<Box<dyn FnOnce(bool) + Send>>);

impl Promise {
    /// `tell` is told once whether the file was written.
    pub fn new(tell: impl FnOnce(bool) + Send + 'static) -> Self {
        Self(Some(Box::new(tell)))
    }

    /// The whole file is there.
    pub fn kept(mut self) {
        if let Some(tell) = self.0.take() {
            tell(true);
        }
    }
}

impl Drop for Promise {
    fn drop(&mut self) {
        if let Some(tell) = self.0.take() {
            tell(false);
        }
    }
}

impl fmt::Debug for Promise {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Promise")
    }
}

/// Starts to drag a WAV file that will be called `name` out of the window, with a block of
/// `colour` following the pointer. Call it while a press of the pointer is being dragged.
/// Returns false if it could not start. `news` is called on the main thread.
///
/// # Safety
///
/// `view` must be the live `NSView` of a window.
#[cfg(target_os = "macos")]
pub unsafe fn start(
    view: NonNull<c_void>,
    name: &str,
    colour: [u8; 3],
    news: impl Fn(News) + 'static,
) -> bool {
    // SAFETY: The caller promises that this is a live view.
    unsafe { macos::start(view, name, colour, Box::new(news)) }
}

/// Starts nothing, as only macOS can so far.
///
/// # Safety
///
/// None. It is `unsafe` only to match the Mac's.
#[cfg(not(target_os = "macos"))]
pub unsafe fn start(_: NonNull<c_void>, _: &str, _: [u8; 3], _: impl Fn(News) + 'static) -> bool {
    false
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{cell::RefCell, ffi::c_void, path::PathBuf, ptr, ptr::NonNull};

    use block2::{Block, RcBlock};
    use objc2::{
        ClassType, DeclaredClass, declare_class, msg_send_id,
        mutability::MainThreadOnly,
        rc::Retained,
        runtime::{NSObject, NSObjectProtocol, ProtocolObject},
    };
    use objc2_app_kit::{
        NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession,
        NSDraggingSource, NSEvent, NSFilePromiseProvider, NSFilePromiseProviderDelegate, NSImage,
        NSView,
    };
    use objc2_foundation::{
        MainThreadMarker, NSArray, NSError, NSOperationQueue, NSPoint, NSRect, NSSize, NSString,
        NSURL, ns_string,
    };

    use super::{News, Promise};
    use crate::drag::pointer;

    /// How big the block that follows the pointer is, in points.
    const BLOCK: [u32; 2] = [120, 28];

    struct Ivars {
        view: Retained<NSView>,
        name: String,
        news: Box<dyn Fn(News)>,
    }

    /// The system's block that says how the writing went.
    struct Done(RcBlock<dyn Fn(*mut NSError)>);

    // SAFETY: AppKit allows the completion handler of a file promise to be called on any
    // thread, and this is only ever called once.
    unsafe impl Send for Done {}

    impl Done {
        fn tell(self, written: bool) {
            if written {
                self.0.call((ptr::null_mut(),));
            } else {
                let error = NSError::new(1, ns_string!("Echea"));
                self.0.call((Retained::as_ptr(&error).cast_mut(),));
            }
        }
    }

    declare_class!(
        /// Says what may be done with the file, what it is called and when to write it.
        struct DragOut;

        // SAFETY: `NSObject` has no rules for its subclasses, this is only used on the main
        // thread, and it does not implement `Drop`.
        unsafe impl ClassType for DragOut {
            type Super = NSObject;
            type Mutability = MainThreadOnly;
            const NAME: &'static str = "EcheaDragOut";
        }

        impl DeclaredClass for DragOut {
            type Ivars = Ivars;
        }

        unsafe impl NSObjectProtocol for DragOut {}

        // SAFETY: The signatures are the ones that AppKit documents.
        unsafe impl NSDraggingSource for DragOut {
            #[method(draggingSession:sourceOperationMaskForDraggingContext:)]
            fn allowed(
                &self,
                _: &NSDraggingSession,
                context: NSDraggingContext,
            ) -> NSDragOperation {
                // The window itself takes nothing, so that letting go there is told apart.
                if context == NSDraggingContext::OutsideApplication {
                    NSDragOperation::Copy
                } else {
                    NSDragOperation::None
                }
            }

            #[method(ignoreModifierKeysForDraggingSession:)]
            fn ignores_keys(&self, _: &NSDraggingSession) -> bool {
                // Command and Option are held, and would change what may be done.
                true
            }

            #[method(draggingSession:movedToPoint:)]
            fn moved(&self, _: &NSDraggingSession, _: NSPoint) {
                if self.is_over() {
                    (self.ivars().news)(News::Moved);
                }
            }

            #[method(draggingSession:endedAtPoint:operation:)]
            fn ended(&self, _: &NSDraggingSession, _: NSPoint, operation: NSDragOperation) {
                // Escape ends a drag with the button still down.
                // SAFETY: Asking which buttons are down has no conditions.
                let let_go = unsafe { NSEvent::pressedMouseButtons() } & 1 == 0;
                let here = let_go && operation == NSDragOperation::None && self.is_over();
                (self.ivars().news)(if here { News::LetGo } else { News::Gone });
            }
        }

        // SAFETY: The signatures are the ones that AppKit documents.
        unsafe impl NSFilePromiseProviderDelegate for DragOut {
            #[method_id(filePromiseProvider:fileNameForType:)]
            fn file_name(&self, _: &NSFilePromiseProvider, _: &NSString) -> Retained<NSString> {
                NSString::from_str(&self.ivars().name)
            }

            #[method(filePromiseProvider:writePromiseToURL:completionHandler:)]
            fn write(
                &self,
                _: &NSFilePromiseProvider,
                url: &NSURL,
                done: &Block<dyn Fn(*mut NSError)>,
            ) {
                let done = Done(done.copy());
                let promise = Promise::new(move |written| done.tell(written));
                // SAFETY: Reading the path of a URL has no conditions. Without one the
                // promise is dropped, which says that nothing was written.
                if let Some(path) = unsafe { url.path() } {
                    let path = PathBuf::from(path.to_string());
                    (self.ivars().news)(News::Wanted(path, promise));
                }
            }

            #[method_id(operationQueueForFilePromiseProvider:)]
            fn queue(&self, _: &NSFilePromiseProvider) -> Retained<NSOperationQueue> {
                // SAFETY: The main queue is always there.
                unsafe { NSOperationQueue::mainQueue() }
            }
        }
    );

    impl DragOut {
        /// Whether the pointer is over the window's view.
        fn is_over(&self) -> bool {
            let view = NonNull::from(&*self.ivars().view);
            // SAFETY: This keeps the view alive.
            unsafe { pointer(view.cast()) }.is_some()
        }
    }

    thread_local! {
        /// The one from the last drag. The system does not keep its source alive.
        static LAST: RefCell<Option<Retained<DragOut>>> = const { RefCell::new(None) };
    }

    /// A plain block of one colour, with a darker edge.
    fn block(colour: [u8; 3]) -> Option<Retained<NSImage>> {
        let [width, height] = BLOCK;
        let bitmap = crate::picture::bitmap(width, height)?;
        let mut dots = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let edge = x == 0 || y == 0 || x + 1 == width || y + 1 == height;
                let shade = |c: u8| if edge { c / 2 } else { c };
                let [red, green, blue] = colour.map(shade);
                dots.extend([red, green, blue, 255]);
            }
        }
        // SAFETY: The bitmap has four bytes for each dot, in one plane, as `dots` does.
        unsafe { ptr::copy_nonoverlapping(dots.as_ptr(), bitmap.bitmapData(), dots.len()) };
        let size = NSSize::new(width.into(), height.into());
        // SAFETY: Making an empty picture of a size has no conditions.
        let image = unsafe { NSImage::initWithSize(NSImage::alloc(), size) };
        // SAFETY: The bitmap is complete.
        unsafe { image.addRepresentation(&bitmap) };
        Some(image)
    }

    pub(super) unsafe fn start(
        view: NonNull<c_void>,
        name: &str,
        colour: [u8; 3],
        news: Box<dyn Fn(News)>,
    ) -> bool {
        let Some(main) = MainThreadMarker::new() else {
            return false;
        };
        // SAFETY: The caller promises that this is a live view.
        let Some(view) = (unsafe { Retained::retain(view.cast::<NSView>().as_ptr()) }) else {
            return false;
        };
        // The drag starts from the press that the system is handling now.
        let Some(event) = NSApplication::sharedApplication(main).currentEvent() else {
            return false;
        };
        // SAFETY: Reading whether a button is down has no conditions.
        if unsafe { NSEvent::pressedMouseButtons() } & 1 == 0 {
            return false;
        }
        let Some(image) = block(colour) else {
            return false;
        };
        let delegate = main.alloc::<DragOut>().set_ivars(Ivars {
            view: view.clone(),
            name: name.to_owned(),
            news,
        });
        // SAFETY: This is how `NSObject` is made.
        let delegate: Retained<DragOut> = unsafe { msg_send_id![super(delegate), init] };
        // SAFETY: The type is the system's name for WAV, and the delegate is kept alive by
        // the provider, below.
        let provider = unsafe {
            NSFilePromiseProvider::initWithFileType_delegate(
                NSFilePromiseProvider::alloc(),
                ns_string!("com.microsoft.waveform-audio"),
                ProtocolObject::from_ref(&*delegate),
            )
        };
        // SAFETY: The provider keeps the delegate, which keeps nothing of the provider.
        unsafe { provider.setUserInfo(Some(&delegate)) };
        // SAFETY: A file promise provider is something a pasteboard can carry.
        let item = unsafe {
            NSDraggingItem::initWithPasteboardWriter(
                NSDraggingItem::alloc(),
                ProtocolObject::from_ref(&*provider),
            )
        };
        // SAFETY: Reading where an event was has no conditions.
        let at = view.convertPoint_fromView(unsafe { event.locationInWindow() }, None);
        let [width, height] = BLOCK.map(f64::from);
        let frame = NSRect::new(
            NSPoint::new(at.x - width / 2.0, at.y - height / 2.0),
            NSSize::new(width, height),
        );
        // SAFETY: An image is something that a dragged item can show.
        unsafe { item.setDraggingFrame_contents(frame, Some(&image)) };
        let items = NSArray::from_vec(vec![item]);
        // SAFETY: The view is live, the event is the one being handled, and the source is
        // kept in `LAST`.
        let session = unsafe {
            view.beginDraggingSessionWithItems_event_source(
                &items,
                &event,
                ProtocolObject::from_ref(&*delegate),
            )
        };
        // SAFETY: Setting how the session looks has no conditions.
        unsafe { session.setAnimatesToStartingPositionsOnCancelOrFail(false) };
        LAST.with(|last| *last.borrow_mut() = Some(delegate));
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn a_promise_is_answered_once_however_it_ends() {
        let told = Arc::new(Mutex::new(Vec::new()));
        let promise = || {
            let told = Arc::clone(&told);
            Promise::new(move |written| told.lock().unwrap().push(written))
        };
        promise().kept();
        drop(promise());
        assert_eq!(*told.lock().unwrap(), [true, false]);
    }
}
