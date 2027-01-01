//! Records when each frame really reaches the screen.
//!
//! `wgpu` does not offer this, so the window gets a drawing layer of our own.
//! It behaves like the usual one, and also asks macOS when each frame appeared.

use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicU32, Ordering},
};

#[derive(Default)]
pub struct Recorder {
    /// The frame about to be drawn, or 0 if it should not be measured.
    frame: AtomicU32,
    shown: Mutex<Vec<(u32, f64)>>,
}

impl Recorder {
    /// Call before drawing each frame.
    pub fn begin(&self, frame: u32) {
        self.frame.store(frame, Ordering::Relaxed);
    }

    /// Frame numbers and the time in seconds each appeared, or 0 if it never
    /// did. The last few frames may be missing.
    pub fn shown(&self) -> Vec<(u32, f64)> {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(u32, f64)>> {
        self.shown.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(not(target_os = "macos"))]
pub fn watch(
    _window: &winit::window::Window,
    _recorder: &std::sync::Arc<Recorder>,
) -> Result<(), String> {
    Err("measuring when frames appear needs macOS".into())
}

#[cfg(target_os = "macos")]
pub use macos::watch;

#[cfg(target_os = "macos")]
mod macos {
    use std::{ptr::NonNull, sync::Arc, sync::atomic::Ordering};

    use block2::RcBlock;
    use objc2::{
        AnyThread, DefinedClass, define_class, msg_send,
        rc::Retained,
        runtime::{AnyObject, ProtocolObject},
    };
    use objc2_metal::MTLDrawable;
    use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
    use winit::{
        raw_window_handle::{HasWindowHandle, RawWindowHandle},
        window::Window,
    };

    use super::Recorder;

    define_class!(
        // SAFETY: CAMetalLayer has no subclassing requirements, and this class
        // does not implement Drop.
        #[unsafe(super(CAMetalLayer))]
        #[name = "FreequencyStressLayer"]
        #[ivars = Arc<Recorder>]
        pub struct WatchedLayer;

        impl WatchedLayer {
            // SAFETY: the signature matches -[CAMetalLayer nextDrawable].
            #[unsafe(method_id(nextDrawable))]
            fn next_drawable(&self) -> Option<Retained<ProtocolObject<dyn CAMetalDrawable>>> {
                // SAFETY: as above.
                let drawable: Option<Retained<ProtocolObject<dyn CAMetalDrawable>>> =
                    unsafe { msg_send![super(self), nextDrawable] };
                if let Some(drawable) = &drawable {
                    self.watch(drawable);
                }
                drawable
            }
        }
    );

    impl WatchedLayer {
        pub fn new(recorder: Arc<Recorder>) -> Retained<Self> {
            let this = Self::alloc().set_ivars(recorder);
            // SAFETY: init is the designated initialiser of CAMetalLayer.
            unsafe { msg_send![super(this), init] }
        }

        fn watch(&self, drawable: &ProtocolObject<dyn CAMetalDrawable>) {
            let recorder = self.ivars().clone();
            let frame = recorder.frame.load(Ordering::Relaxed);
            let handler = RcBlock::new(move |shown: NonNull<ProtocolObject<dyn MTLDrawable>>| {
                // SAFETY: Metal passes a drawable that is valid during the call.
                let time = unsafe { shown.as_ref() }.presentedTime();
                recorder.lock().push((frame, time));
            });
            // SAFETY: the block is valid, and Metal keeps its own copy. Metal may
            // call it from another thread, which is sound because it only holds
            // a number and an Arc of a type that can be shared between threads.
            unsafe { drawable.addPresentedHandler(RcBlock::as_ptr(&handler)) };
        }
    }

    /// Gives the window a layer that records into `recorder`. Call it before
    /// connecting the window to the GPU, which then uses this layer.
    pub fn watch(window: &Window, recorder: &Arc<Recorder>) -> Result<(), String> {
        let handle = window.window_handle().map_err(|e| e.to_string())?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return Err("this is not a macOS window".into());
        };
        let layer = WatchedLayer::new(recorder.clone());
        layer.setContentsScale(window.scale_factor());
        // SAFETY: the pointer is the window's NSView, which outlives this call.
        // winit creates windows, and so runs this, on the main thread only.
        let view = unsafe { handle.ns_view.cast::<AnyObject>().as_ref() };
        // SAFETY: both signatures match NSView, and the view retains the layer.
        // Setting the layer first makes the view use it instead of its own.
        unsafe {
            let _: () = msg_send![view, setLayer: &*layer];
            let _: () = msg_send![view, setWantsLayer: true];
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use objc2_metal::MTLCreateSystemDefaultDevice;

        use super::*;

        #[test]
        fn a_watched_layer_still_provides_drawables() {
            let recorder = Arc::new(Recorder::default());
            let layer = WatchedLayer::new(recorder.clone());
            layer.setDevice(Some(&MTLCreateSystemDefaultDevice().unwrap()));
            layer.setDrawableSize(objc2_core_foundation::CGSize {
                width: 64.0,
                height: 64.0,
            });
            recorder.begin(7);
            assert!(layer.nextDrawable().is_some());
            // The recorder is shared with the layer and with the frame's handler.
            assert!(
                Arc::strong_count(&recorder) >= 3,
                "the frame is not watched"
            );
        }
    }
}
