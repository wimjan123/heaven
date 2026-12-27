//! What a mistake in a shader does. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use std::{fs, path::Path};

use glam::Vec3;
use heaven_gpu::{Gpu, Mistake};
use heaven_render::{Camera, Frame, Renderer, Settle};

/// Some shaders compile when a picture draws with them for the first time. A mistake in one of those used to end the program
/// inside the driver.
#[test]
fn a_mistake_in_a_shader_that_was_never_used_is_told_and_can_be_repaired() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let own = std::env::temp_dir().join(format!("heaven-mistake-{}", std::process::id()));
    let _ = fs::remove_dir_all(&own);
    let shaders = own.join("shaders");
    copy(&engine.join("shaders"), &shaders);
    let whole = fs::read_to_string(shaders.join("add.slang")).unwrap();
    fs::write(shaders.join("add.slang"), format!("{whole}\nthis is no shader")).unwrap();

    let mut gpu = Gpu::new(None).unwrap();
    let mut renderer = Renderer::new(&mut gpu, &shaders, [256, 144], Settle::Patience(2)).unwrap();
    let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 1.0), Vec3::ZERO, 0.4), ..Default::default() };
    for _ in 0..3 {
        let error = renderer.draw(&mut gpu, &frame).err().expect("a picture without one of its parts is no picture");
        assert!(error.is::<Mistake>(), "{error:#}");
    }
    fs::write(shaders.join("add.slang"), whole).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    renderer.refresh(&gpu).unwrap();
    renderer.draw(&mut gpu, &frame).unwrap();
    renderer.close(&gpu);
    fs::remove_dir_all(own).unwrap();
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for it in fs::read_dir(from).unwrap().map(Result::unwrap) {
        if it.path().is_dir() { copy(&it.path(), &to.join(it.file_name())) } else { fs::copy(it.path(), to.join(it.file_name())).map(drop).unwrap() }
    }
}

#[test]
fn own_skips_the_unsplit_pair_until_the_way_changes() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::temp_dir().join(format!("heaven-split-{}", std::process::id()));
    let shaders = dir.join("shaders");
    copy(&engine.join("shaders"), &shaders);
    for file in ["gather.slang", "shade.slang"] {
        let path = shaders.join(file);
        let source = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{source}\n#ifndef SPLIT\n#error unexpected_unsplit_pass\n#endif\n")).unwrap();
    }
    let mut gpu = Gpu::new(None).unwrap();
    let mut renderer = Renderer::new(&mut gpu, &shaders, [256, 144], Settle::Own(heaven_render::Quality::Whole)).unwrap();
    let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 1.0), Vec3::ZERO, 0.4), ..Default::default() };
    renderer.draw(&mut gpu, &frame).unwrap();
    renderer.settle = Settle::Patience(1);
    let error = renderer.draw(&mut gpu, &frame).err().expect("stacking needs the unsplit pair");
    assert!(format!("{error:#}").contains("unexpected_unsplit_pass"), "{error:#}");
    renderer.close(&gpu);
    fs::remove_dir_all(dir).unwrap();
}
