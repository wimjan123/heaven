//! The photo of a saved game comes out of the pictures that are drawn anyway. On a machine without a graphics card set
//! HEAVEN_NO_CARD=1.

use std::path::Path;

use glam::Vec3;
use heaven_gpu::Gpu;
use heaven_render::{Camera, Frame, Renderer, Settle};

/// Somebody drags the edge of the window between asking for it and the next picture. It used to wait for ever then.
#[test]
fn a_photo_comes_also_when_the_window_changes_meanwhile() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut gpu = Gpu::new(None).unwrap();
    let mut renderer = Renderer::new(&mut gpu, &shaders, [256, 144], Settle::Patience(1)).unwrap();
    let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 1.0), Vec3::ZERO, 0.4), ..Default::default() };
    renderer.draw(&mut gpu, &frame).unwrap();
    for size in [[256, 144], [320, 200]] {
        renderer.keep_next(&gpu).unwrap();
        gpu.idle();
        renderer.resize(&mut gpu, size).unwrap();
        let photo = (0..8).find_map(|_| {
            renderer.draw(&mut gpu, &frame).unwrap();
            renderer.kept(&gpu)
        });
        assert_eq!(photo.map(|it| (it.size, it.pixels.len())), Some((size, (size[0] * size[1] * 4) as usize)));
    }
    assert!(renderer.kept(&gpu).is_none(), "one photo for each time that somebody asks");
    renderer.close(&gpu);
}
