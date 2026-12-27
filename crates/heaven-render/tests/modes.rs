//! Headless frame composition, depth, streaming and readback. Set HEAVEN_NO_CARD=1 on machines without a GPU.

use std::{path::Path, sync::Mutex};

use glam::{Mat4, Vec2, Vec3, vec2};
use heaven_gpu::Gpu;
use heaven_render::{
    Base, Canvas, FontId, Fonts, Frame, ImageId, Ink, MeshId, Plane, Quality, ReadbackFormat, Readbacks, Rect, RenderConfig, Renderer, Scene, Settle, Stroke,
    Unlit,
};

const SIZE: [u32; 2] = [256, 144];
const HD: [u32; 2] = [1920, 1080];
const BLUE: Ink = [0.0, 0.0, 1.0, 1.0];
const GREEN: Ink = [0.0, 1.0, 0.0, 1.0];
static TURN: Mutex<()> = Mutex::new(());

fn run(size: [u32; 2], settle: Settle, test: impl FnOnce(&mut Gpu, &mut Renderer, FontId)) {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut gpu = Gpu::new(None).unwrap();
    let mut fonts = Fonts::empty();
    let font = fonts.add(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/..", "/heaven-asset/tests/fixtures/book.ttf")).to_vec()).unwrap();
    let config = RenderConfig::new(size, settle).with_fonts(fonts).with_extra_shaders(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/shaders"));
    let mut renderer = Renderer::with_config(&mut gpu, config).unwrap();
    test(&mut gpu, &mut renderer, font);
    renderer.close(&gpu);
    gpu.mistake().unwrap();
}

fn text(font: FontId, x: f32) -> Stroke {
    Stroke::Write { text: "Hello".into(), font, em: 22.0, at: vec2(x, 42.0), apart: 0.0, ink: [1.0; 4] }
}

fn patch(ink: Ink) -> Stroke {
    Stroke::Plain { rect: Rect::new(Vec2::ZERO, Vec2::splat(4.0)), ink }
}

fn show(gpu: &mut Gpu, renderer: &mut Renderer, frame: &Frame) -> Vec<u8> {
    renderer.draw(gpu, frame).unwrap();
    renderer.read(gpu).unwrap()
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    rgba[((y * width + x) * 4) as usize..][..4].try_into().unwrap()
}

#[test]
fn packing_after_a_trace_includes_unpruned_material_passes() {
    run(SIZE, Settle::Patience(1), |gpu, renderer, _| {
        show(gpu, renderer, &Frame { sky: Vec3::ONE, ..Default::default() });
        let dir = std::env::temp_dir().join(format!("heaven-pack-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        renderer.pack(gpu, &dir).unwrap();
        let missing: Vec<_> = ["gather-gather", "shade-shade", "veils-veils", "cluster-mesh-GLASS=1"]
            .into_iter()
            .filter(|pass| !dir.join("compiled").join(format!("{pass}.spv")).is_file())
            .collect();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(missing.is_empty(), "missing packed passes {missing:?}");
    });
}

#[test]
fn keep_has_a_defined_start_and_resize_and_clear_uses_screen_values() {
    run(SIZE, Settle::Network(Quality::Quality), |gpu, renderer, _| {
        let keep = Frame { base: Base::Keep, ..Default::default() };
        let clear = Frame { base: Base::Clear([0.2, 0.4, 0.6, 1.0]), words: vec![patch(GREEN)], ..Default::default() };
        let picture = show(gpu, renderer, &clear);
        assert_eq!(pixel(&picture, SIZE[0], 1, 1), [0, 255, 0, 255]);
        assert_eq!(pixel(&picture, SIZE[0], 5, 5), [51, 102, 153, 255]);
        assert!(show(gpu, renderer, &keep).chunks_exact(4).all(|p| p == [0, 0, 0, 255]));
        assert_eq!(renderer.dlss_memory(), 0);
        assert!(renderer.read_light(gpu).is_err());
        renderer.settle = Settle::Patience(1);
        let trace = Frame { sky: Vec3::ONE, ..Default::default() };
        let first = show(gpu, renderer, &trace);
        assert!(first[0] > 0);
        renderer.draw(gpu, &clear).unwrap();
        assert_eq!(show(gpu, renderer, &keep), first);
        renderer.resize(gpu, [128, 72]).unwrap();
        assert!(show(gpu, renderer, &keep).chunks_exact(4).all(|p| p == [0, 0, 0, 255]));
        assert!(show(gpu, renderer, &trace)[0] > 0);
    });
}

#[test]
fn moving_text_never_enters_the_trace_or_its_history() {
    for settle in [Settle::Own(Quality::Whole), Settle::Network(Quality::Quality)] {
        run(SIZE, settle, |gpu, renderer, font| {
            let mut trace = Frame { sky: Vec3::new(0.06, 0.19, 0.52), ..Default::default() };
            trace.finish.grain = 0.12;
            for _ in 0..10 {
                renderer.draw(gpu, &trace).unwrap();
            }
            // Ask separately for the pre-overlay trace. The very first text must also be absent on reuse.
            renderer.keep_next(gpu).unwrap();
            trace.words.push(text(font, 8.0));
            let original = show(gpu, renderer, &trace);
            let base = renderer.kept(gpu).unwrap().pixels;
            assert_ne!(base, original);
            let mut keep = Frame { base: Base::Keep, cut: true, seconds: 100.0, jumps: 5, ..Default::default() };
            keep.camera.width = f32::NAN; // never consulted for composition
            for x in [144, 8, 144, 8] {
                keep.words = vec![text(font, x as f32)];
                let now = show(gpu, renderer, &keep);
                let mut letters = 0;
                for (i, (a, b)) in now.chunks_exact(4).zip(base.chunks_exact(4)).enumerate() {
                    if a != b {
                        assert!((x..x + 90).contains(&(i % 256)) && (15..49).contains(&(i / 256)), "trail at {i}");
                        letters += 1;
                    }
                }
                assert!(letters > 50);
                if x == 8 {
                    assert_eq!(now, original);
                }
            }
            keep.words.clear();
            assert_eq!(show(gpu, renderer, &keep), base);
            trace.words.clear();
            let next = show(gpu, renderer, &trace);
            let delta = next.iter().zip(&base).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(delta <= 3, "unexpected flash or trail ({settle:?}, delta {delta})");
            trace.seconds = 1.0;
            let changed = show(gpu, renderer, &trace);
            assert_ne!(changed, base);
            assert_eq!(show(gpu, renderer, &keep), changed);
        });
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Point {
    world: [f32; 3],
    area: u32,
}

fn panel(gpu: &Gpu, renderer: &mut Renderer, mesh: MeshId) -> Unlit {
    let shader = renderer.shader(gpu, "panel.slang").unwrap();
    let data = bytemuck::cast_slice(&[BLUE, GREEN]).into();
    Unlit { mesh: Some(mesh), shader, data, images: [None; 4] }
}

fn planes(gpu: &Gpu, renderer: &mut Renderer, [w, h]: [u32; 2]) -> [ImageId; 3] {
    [
        renderer.plane(gpu, [w, h], Plane::R8).unwrap(),
        renderer.plane(gpu, [w / 2, h / 2], Plane::Rg8).unwrap(),
        renderer.plane(gpu, [2, 1], Plane::R16Uint).unwrap(),
    ]
}

fn backdrop(gpu: &Gpu, renderer: &mut Renderer, [y, uv, z]: [ImageId; 3]) -> Unlit {
    let shader = renderer.shader(gpu, "backdrop.slang").unwrap();
    Unlit { mesh: None, shader, data: Default::default(), images: [Some(y), Some(uv), Some(z), None] }
}

#[test]
fn a_depth_writing_backdrop_and_a_mesh_share_each_target() {
    run(SIZE, Settle::Network(Quality::Quality), |gpu, renderer, _| {
        let [y, uv, z] = planes(gpu, renderer, [2, 2]);
        renderer.update_texture(y, &[255; 4]).unwrap();
        renderer.update_texture(uv, &[0, 0]).unwrap();
        renderer.update_texture(z, bytemuck::cast_slice(&[49152u16, 16384])).unwrap();
        let back = backdrop(gpu, renderer, [y, uv, z]);
        let points = [[-1.0, -1.0, 0.5], [1.0, -1.0, 0.5], [1.0, 1.0, 0.5], [-1.0, 1.0, 0.5]].map(|world| Point { world, area: 1 });
        assert!(renderer.mesh(gpu, &points, &[0, 1, 4]).is_err());
        let mesh = renderer.mesh(gpu, &points, &[0, 1, 2, 0, 2, 3]).unwrap();
        let front = panel(gpu, renderer, mesh);
        let camera = Mat4::from_scale(Vec3::new(0.75, 0.5, 1.0));
        let scene = Scene { camera, draws: vec![back, front.clone()], ..Default::default() };
        let a = renderer.canvas(gpu, [64, 48]).unwrap();
        let b = renderer.canvas(gpu, [128, 80]).unwrap();
        let mut frame = Frame {
            base: Base::Unlit(scene.clone()),
            canvases: vec![Canvas { image: a, strokes: vec![patch(BLUE)] }, Canvas { image: b, strokes: vec![patch(BLUE)] }],
            canvas_scenes: [(a, scene.clone()), (b, scene)].into(),
            words: vec![patch(BLUE)],
            ..Default::default()
        };
        // At every size the backdrop occludes exactly the left half of the centred panel.
        for _ in 0..2 {
            let screen = show(gpu, renderer, &frame);
            for ([w, h], rgba) in [(SIZE, screen), ([64, 48], renderer.read_image(gpu, a).unwrap()), ([128, 80], renderer.read_image(gpu, b).unwrap())] {
                for y in 0..h {
                    for x in 0..w {
                        let wanted = if x < 4 && y < 4 {
                            [0, 0, 255, 255]
                        } else if (w / 2..w * 7 / 8).contains(&x) && (h / 4..h * 3 / 4).contains(&y) {
                            [0, 255, 0, 255]
                        } else {
                            [255, 0, 0, 255]
                        };
                        assert_eq!(pixel(&rgba, w, x, y), wanted, "{w}x{h} at {x},{y}");
                    }
                }
            }
        }
        // Move the right edge to x=224.5. Two of four samples land in the mesh.
        frame.base = Base::Unlit(Scene { camera: Mat4::from_translation(Vec3::X / 256.0) * camera, draws: vec![front.clone()], ..Default::default() });
        let rgba = show(gpu, renderer, &frame);
        assert_eq!(pixel(&rgba, 256, 223, 72)[3], 255);
        assert!(pixel(&rgba, 256, 224, 72)[3].abs_diff(128) <= 1);
        assert_eq!(pixel(&rgba, 256, 225, 72)[3], 0);
        assert_eq!(renderer.dlss_memory(), 0);
        assert!(!renderer.has_network());
        assert!(gpu.holds().iter().all(|(name, _, _)| !matches!(name.as_str(), "cells" | "clusters" | "frame surface/clean" | "wishes" | "sum")));
        frame.canvas_scenes.get_mut(&a).unwrap().draws[0].images[0] = Some(a);
        assert!(renderer.draw(gpu, &frame).is_err());
        frame.canvases.clear();
        renderer.drop_mesh(mesh);
        assert!(renderer.draw(gpu, &frame).is_err());
    });
}

#[test]
fn finished_pictures_return_in_order_across_wraps_cuts_and_resize() {
    run(SIZE, Settle::Patience(3), |gpu, renderer, _| {
        let a = renderer.canvas(gpu, [8, 8]).unwrap();
        let b = renderer.canvas(gpu, [12, 6]).unwrap();
        let mut frame = Frame {
            base: Base::Clear(BLUE),
            canvases: vec![Canvas { image: a, strokes: vec![patch(GREEN)] }, Canvas { image: b, strokes: vec![patch(BLUE)] }],
            words: vec![patch([1.0; 4])],
            readbacks: vec![Some(b), None, Some(a)],
            ..Default::default()
        };
        // Disabled by default. An oversized batch must fail before recording even the first copy.
        assert!(renderer.draw(gpu, &frame).is_err());
        renderer.readbacks = Readbacks::new(gpu, SIZE, 7).unwrap();
        let mut memory = None;
        for round in 0..5 {
            for i in [round * 2, round * 2 + 1] {
                frame.base = Base::Clear([i as f32 / 255.0, 0.0, 0.0, 1.0]);
                renderer.draw(gpu, &frame).unwrap();
            }
            assert!(renderer.draw(gpu, &frame).is_err());
            assert_eq!(renderer.readbacks.available(), 1);
            // Recycle both command slots without requesting further copies.
            let plain = Frame { base: Base::Clear(BLUE), ..Default::default() };
            for _ in 0..2 {
                let (_, times) = renderer.draw(gpu, &plain).unwrap();
                assert!(times.iter().any(|t| t.name == "readback"));
            }
            for i in [round * 2, round * 2 + 1] {
                for (id, size, colour) in [(Some(b), [12, 6], [0, 0, 255, 255]), (None, SIZE, [255; 4]), (Some(a), [8, 8], [0, 255, 0, 255])] {
                    let picture = renderer.readbacks.poll(gpu).expect("finished slot");
                    assert_eq!((picture.image, picture.size), (id, size));
                    assert_eq!(picture.pixels.len(), (size[0] * size[1] * 4) as usize);
                    assert_eq!(pixel(picture.pixels, size[0], 0, 0), colour);
                    let under = if id.is_none() { [i, 0, 0, 255] } else { [0; 4] };
                    assert_eq!(pixel(picture.pixels, size[0], 5, 5), under);
                }
            }
            assert!(renderer.readbacks.poll(gpu).is_none());
            assert_eq!(renderer.readbacks.available(), 7);
            let (_, times) = renderer.draw(gpu, &plain).unwrap();
            assert!(times.iter().all(|t| t.name != "readback"));
            if round > 0 {
                assert_eq!(*memory.get_or_insert_with(|| gpu.holding()), gpu.holding());
            }
        }
        frame.cut = true;
        frame.base = Base::Trace;
        frame.sky = Vec3::splat(0.3);
        renderer.draw(gpu, &frame).unwrap();
        let shown = renderer.read(gpu).unwrap();
        renderer.drop_image(b);
        renderer.resize(gpu, [512, 288]).unwrap();
        assert_eq!(renderer.readbacks.poll(gpu).unwrap().image, Some(b));
        assert_eq!(renderer.readbacks.poll(gpu).unwrap().pixels, shown);
        assert_eq!(renderer.readbacks.poll(gpu).unwrap().image, Some(a));
        assert!(renderer.readbacks.poll(gpu).is_none());
        frame.readbacks = vec![Some(a), None];
        assert!(renderer.draw(gpu, &frame).is_err());
        assert_eq!(renderer.readbacks.available(), 7);
    });
}

fn srgb(byte: u8) -> u8 {
    let v = f32::from(byte) / 255.0;
    let encoded = if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (encoded * 255.0).round() as u8
}

#[test]
fn video_planes_are_filled_a_hundred_times_in_place() {
    run([64, 36], Settle::Network(Quality::Quality), |gpu, renderer, _| {
        let [y, uv, z] = planes(gpu, renderer, HD);
        let back = backdrop(gpu, renderer, [y, uv, z]);
        let frame = Frame { base: Base::Unlit(Scene { draws: vec![back], ..Default::default() }), readbacks: vec![None], ..Default::default() };
        renderer.readbacks = Readbacks::new(gpu, [64, 36], 3).unwrap();
        assert!(renderer.update_texture(uv, &[0; 2]).is_err());
        let mut luma = vec![0u8; (HD[0] * HD[1]) as usize];
        let mut chroma = vec![0u8; luma.len() / 2];
        let mut fill = |renderer: &mut Renderer, i: u8| {
            luma.fill(i);
            for pair in chroma.chunks_exact_mut(2) {
                pair.copy_from_slice(&[200 - i, 128]);
            }
            renderer.update_texture(y, &luma).unwrap();
            renderer.update_texture(uv, &chroma).unwrap();
            renderer.update_texture(z, bytemuck::cast_slice(&[i as u16, 0])).unwrap();
        };
        for _ in 0..3 {
            fill(renderer, 0);
            renderer.draw(gpu, &frame).unwrap();
        }
        gpu.idle();
        while renderer.readbacks.poll(gpu).is_some() {}
        let before = (gpu.holding(), gpu.holds());
        let bytes = gpu.memory();
        let check = |renderer: &mut Renderer, gpu: &Gpu, i| {
            let rgba = renderer.readbacks.poll(gpu).expect("video picture").pixels;
            let wanted = [srgb(i), srgb(200 - i), srgb(128), 255];
            assert!(rgba.chunks_exact(4).all(|p| p.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 1)), "video frame {i}");
        };
        for i in 1..=100 {
            fill(renderer, i);
            renderer.draw(gpu, &frame).unwrap();
            if i >= 3 {
                check(renderer, gpu, i - 2);
            }
            assert_eq!((gpu.holding(), gpu.holds()), before);
        }
        gpu.idle();
        check(renderer, gpu, 99);
        check(renderer, gpu, 100);
        assert!(renderer.readbacks.poll(gpu).is_none());
        let after = gpu.memory();
        println!(
            "100 NV12 fills: {:?} handles/dedicated, {} live allocation bytes, Vulkan heap {bytes} -> {after} bytes",
            before.0,
            before.1.iter().map(|it| it.2).sum::<u64>()
        );
        renderer.drop_image(y);
        assert!(renderer.update_texture(y, &luma).is_err());
    });
}

#[test]
fn nv12_readback_matches_bt709_and_recycles_without_allocating() {
    const SIZE: [u32; 2] = [64, 36];
    run(SIZE, Settle::Patience(1), |gpu, renderer, _| {
        assert!(Readbacks::new_nv12(gpu, [62, 36], 2).is_err());
        assert!(Readbacks::new_nv12(gpu, [64, 35], 2).is_err());
        renderer.readbacks = Readbacks::new_nv12(gpu, SIZE, 3).unwrap();
        assert_eq!(renderer.readbacks.format(), ReadbackFormat::Nv12);

        // Expected BT.709 limited-range (Y, U, V) for display RGB primaries and neutrals.
        let cases: [([f32; 4], [u8; 3]); 5] = [
            ([0.0, 0.0, 0.0, 1.0], [16, 128, 128]),
            ([1.0, 1.0, 1.0, 1.0], [235, 128, 128]),
            ([1.0, 0.0, 0.0, 1.0], [63, 102, 240]),
            ([0.0, 1.0, 0.0, 1.0], [173, 42, 26]),
            ([0.0, 0.0, 1.0, 1.0], [32, 240, 118]),
        ];
        let y_len = (SIZE[0] * SIZE[1]) as usize;
        let total = y_len * 3 / 2;

        // Warm up once so lazy shader compilation is excluded from the steady-state allocation check.
        let warm = Frame { base: Base::Clear([0.0, 0.0, 0.0, 1.0]), readbacks: vec![None], ..Default::default() };
        renderer.draw(gpu, &warm).unwrap();
        let buf = renderer.readbacks.take_wait(gpu).unwrap().expect("warm frame");
        renderer.readbacks.recycle(buf);
        let before = gpu.holding();

        for round in 0..4 {
            for (color, [ey, eu, ev]) in cases {
                if renderer.readbacks.available() == 0 {
                    let done = renderer.readbacks.take_wait(gpu).unwrap().expect("in-flight slot");
                    renderer.readbacks.recycle(done);
                }
                let frame = Frame { base: Base::Clear(color), readbacks: vec![None], ..Default::default() };
                renderer.draw(gpu, &frame).unwrap();
                let done = renderer.readbacks.take_wait(gpu).unwrap().expect("completed NV12");
                assert_eq!(done.format, ReadbackFormat::Nv12);
                assert_eq!(done.size, SIZE);
                assert_eq!(done.pixels().len(), total);
                let (y_plane, uv_plane) = done.pixels().split_at(y_len);
                assert!(y_plane.iter().all(|&v| v.abs_diff(ey) <= 1), "round {round} color {color:?} Y expected {ey}, got {}", y_plane[0]);
                assert!(
                    uv_plane.chunks_exact(2).all(|uv| uv[0].abs_diff(eu) <= 1 && uv[1].abs_diff(ev) <= 1),
                    "round {round} color {color:?} UV expected ({eu},{ev}), got ({},{})",
                    uv_plane[0],
                    uv_plane[1]
                );
                renderer.readbacks.recycle(done);
            }
        }
        assert_eq!(renderer.readbacks.available(), 3);
        assert_eq!(renderer.readbacks.pending(), 0);
        assert_eq!(gpu.holding(), before);
    });
}

/// 500 by 300 quads sharing vertices. The height bands come from one per-draw table.
fn landscape(gpu: &Gpu, renderer: &mut Renderer) -> Scene {
    let mut points = Vec::new();
    let mut indices = Vec::new();
    for row in 0..=300 {
        for col in 0..=500 {
            let x = col as f32 / 250.0 - 1.0;
            // Keep each boundary on mesh edges so coverage is determined by the rasterizer.
            let v = row as f32 / 150.0 - 1.0;
            let ridge = 0.21 * (x * 4.0 + v * 3.0).cos() + 0.07 * (x * 13.0 - v * 2.0).sin() + 0.025 * (x * 28.0 + v).cos();
            let y = v + (1.0 - v * v) * ridge;
            points.push(Point { world: [x, y, 0.5 + 0.4 * v], area: row / 38 });
            if col < 500 && row < 300 {
                let i = row * 501 + col;
                indices.extend([i, i + 1, i + 501, i + 1, i + 502, i + 501]);
            }
        }
    }
    assert_eq!(indices.len(), 900_000);
    let mesh = renderer.mesh(gpu, &points, &indices).unwrap();
    let mut draw = panel(gpu, renderer, mesh);
    let palette: [Ink; 8] = [
        [0.008, 0.022, 0.055, 1.0],
        [0.012, 0.052, 0.105, 1.0],
        [0.015, 0.105, 0.165, 1.0],
        [0.015, 0.185, 0.225, 1.0],
        [0.03, 0.30, 0.27, 1.0],
        [0.17, 0.48, 0.35, 1.0],
        [0.50, 0.72, 0.48, 1.0],
        [0.96, 0.84, 0.51, 1.0],
    ];
    draw.data = bytemuck::cast_slice(&palette).into();
    Scene { draws: vec![draw], ..Default::default() }
}

fn measure(gpu: &mut Gpu, renderer: &mut Renderer, font: FontId, name: &str, base: Base) {
    use heaven_render::{Fill, Place};
    let label = |text: &str, em, y, ink| Stroke::Write { text: text.into(), font, em, at: vec2(108.0, y), apart: 0.0, ink };
    let strokes = vec![
        Stroke::Card { rect: Rect::new(vec2(64.0, 816.0), vec2(760.0, 1016.0)), radii: [16.0; 4], fill: Fill::Ink([0.025, 0.07, 0.13, 0.92]), border: None },
        label("CONTOUR STUDY", 27.0, 884.0, [0.65, 0.92, 0.76, 1.0]),
        label("Northern ridge", 70.0, 964.0, [1.0; 4]),
    ];
    let mut frame = Frame { base, words: vec![Stroke::Group { place: Place::default(), strokes }], ..Default::default() };
    for round in 1..=3 {
        let mut times = Vec::with_capacity(300);
        for i in 0..360 {
            if let Stroke::Group { place, .. } = &mut frame.words[0] {
                *place = Place::moved(vec2((i % 120) as f32 * 0.5, 0.0));
            }
            let (_, passes) = renderer.draw(gpu, &frame).unwrap();
            if i >= 60 {
                assert!(passes.iter().any(|t| t.name == name));
                assert!(passes.iter().any(|t| t.name == "words"));
                times.push(passes.iter().map(|t| t.ms).sum::<f32>());
            }
        }
        times.sort_by(f32::total_cmp);
        gpu.idle();
        let memory = gpu.memory_report();
        let live = memory.entries.iter().filter(|e| e.device_local).map(|e| e.size).sum::<u64>();
        println!(
            "{name} round {round}: n={} GPU p50={:.4} p99={:.4} max={:.4} ms, live device={live} bytes, heap={} baseline={} bytes",
            times.len(),
            times[149],
            times[296],
            times[299],
            memory.vk_device_usage,
            memory.baseline_device
        );
    }
    if let Some(dir) = std::env::var_os("HEAVEN_CAPTURE") {
        std::fs::write(Path::new(&dir).join(format!("{name}.rgba")), renderer.read(gpu).unwrap()).unwrap();
    }
}

#[test]
#[ignore = "1080p GPU benchmark, run on an idle card with --ignored --nocapture"]
fn time_composition_and_unlit() {
    run(HD, Settle::Network(Quality::Quality), |gpu, renderer, font| {
        measure(gpu, renderer, font, "clear", Base::Clear([0.12, 0.34, 0.40, 1.0]));
        let scene = landscape(gpu, renderer);
        measure(gpu, renderer, font, "unlit", Base::Unlit(scene));
        assert_eq!(renderer.dlss_memory(), 0);
    });
    run(HD, Settle::Network(Quality::Quality), |gpu, renderer, font| {
        let mut frame = Frame { sky: Vec3::new(0.06, 0.19, 0.52), ..Default::default() };
        frame.finish.vignette = 0.7;
        for _ in 0..24 {
            renderer.draw(gpu, &frame).unwrap();
        }
        println!("{}", renderer.settles());
        measure(gpu, renderer, font, "keep", Base::Keep);
    });
}
