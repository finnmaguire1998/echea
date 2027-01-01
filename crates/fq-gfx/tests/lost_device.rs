//! Alone in its file, because some software drivers crash when devices are
//! created and destroyed while other tests draw.

mod common;

use common::{Canvas, WHITE, block_on};
use fq_gfx::{Gpu, Primitive, Scene, TextStyle, TextSystem};

/// As `WindowRenderer` does, but for any window.
fn connect() -> Gpu {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default()))
        .expect("this test needs a graphics device or a software one");
    Gpu::connect(&adapter, false).unwrap()
}

#[test]
fn text_looks_the_same_after_the_device_is_lost() {
    let style = TextStyle {
        size: 20.0,
        weight: 400.0,
    };
    // The app keeps both of these when the device is lost.
    let layout = TextSystem::default().layout("Kick", style, None);
    let mut scene = Scene::default();
    scene.push(Primitive::Text {
        layout,
        origin: [4.0, 4.0],
        color: WHITE,
    });

    let gpu = connect();
    let mut canvas = Canvas::on(&gpu.device, &gpu.queue);
    let before = canvas.draw(&scene, 200, 60, 1.0);
    assert!(before.stats.new_glyphs > 0);
    assert!(before.count(0..200, 0..60, |p| p[0] > 200) > 0);
    assert!(!gpu.is_lost());
    gpu.device.destroy();
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    assert!(gpu.is_lost());

    let gpu = connect();
    let mut canvas = Canvas::on(&gpu.device, &gpu.queue);
    let after = canvas.draw(&scene, 200, 60, 1.0);
    assert_eq!(after.stats.new_glyphs, before.stats.new_glyphs);
    assert!(after.pixels == before.pixels, "the picture changed");
}
