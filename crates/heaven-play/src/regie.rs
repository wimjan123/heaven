//! Interactive, read-only view of the same strip as `film`. A desktop workspace keeps this process
//! open while scrubbing and moving the camera. Each JSON reply names which pre-sized shared RGBA
//! slot holds the rendered pixels.
use std::{
    fs::File,
    io::{self, BufRead, Seek, Write},
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use glam::{Quat, Vec3};
use heaven_game::sound;
use heaven_gpu::Gpu;
use heaven_render::{Camera, Frame, Quality, Readbacks, Settle};
use heaven_scene::Atlas;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Host, Session, Shot, Words};

const SLOTS: usize = 2;
const MAX_SIZE: [u32; 2] = [1920, 1080];
const MAX_BYTES: u64 = (MAX_SIZE[0] as u64) * (MAX_SIZE[1] as u64) * 4;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Adjustment {
    right: f32,
    forward: f32,
    up: f32,
    pan: f32,
    tilt: f32,
    roll: f32,
    fov: f32,
}

impl Adjustment {
    fn offset(&self) -> Vec3 {
        Vec3::new(self.right, self.forward, self.up)
    }

    fn apply(&self, original: Camera) -> Camera {
        // Translation stays relative to the original shot, even after turning the lens.
        Camera {
            eye: original.eye + original.turn * self.offset(),
            turn: original.turn
                * Quat::from_rotation_z(-self.pan.to_radians())
                * Quat::from_rotation_x(self.tilt.to_radians())
                * Quat::from_rotation_y(self.roll.to_radians()),
            width: if self.fov == 0.0 { original.width } else { self.fov.clamp(10.0, 130.0).to_radians() },
            ..original
        }
    }
}

fn camera_jumped(before: Option<Camera>, after: Camera) -> bool {
    before.is_none_or(|before| {
        before.eye.distance_squared(after.eye) > 9.0
            || before.turn.angle_between(after.turn) > 35.0_f32.to_radians()
            || (before.width - after.width).abs() > 10.0_f32.to_radians()
    })
}

fn describe(camera: Camera) -> Value {
    json!({"eye": camera.eye, "forward": camera.turn * Vec3::Y, "up": camera.turn * Vec3::Z, "fov": camera.width.to_degrees()})
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Preview {
    Fast,
    Normal,
    High,
    Ultra,
}

impl Preview {
    fn settings(self) -> ([u32; 2], Settle) {
        match self {
            Self::Fast => ([960, 540], Settle::Network(Quality::Balanced)),
            Self::Normal => ([1280, 720], Settle::Network(Quality::Balanced)),
            Self::High => ([1920, 1080], Settle::Network(Quality::Quality)),
            Self::Ultra => ([1920, 1080], Settle::Network(Quality::Whole)),
        }
    }
}

#[derive(Deserialize)]
struct Request {
    frame: u32,
    camera: Adjustment,
    still: bool,
    quality: Preview,
    #[serde(default)]
    slot: usize,
}

fn create_slots(folder: &Path) -> Result<[File; SLOTS]> {
    let mut files = Vec::with_capacity(SLOTS);
    for i in 0..SLOTS {
        let file = File::create_new(folder.join(format!("picture-{i}.rgba")))?;
        file.set_len(MAX_BYTES)?;
        files.push(file);
    }
    files.try_into().map_err(|_| anyhow::anyhow!("expected {SLOTS} slot files"))
}

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let Some(scene) = words.next() else { bail!("regie-view needs a scene and a folder") };
    let Some(folder) = words.next() else { bail!("regie-view needs a folder") };
    words.done()?;
    run_scene(host, &scene, Path::new(&folder))
}

pub fn run_scene(host: &Host, scene: &str, folder: &Path) -> Result<()> {
    let mut slots = create_slots(folder)?;
    let (size, settle) = Preview::Fast.settings();
    let shot = Shot { size, settle, asked: true, sized: true, times: false, out: None };
    let mut session = Session::new_with_sharpest(host, Gpu::new(None)?, &shot, 1024)?;
    let mut open = session.stage(scene)?;
    open.renderer.readbacks = Readbacks::new(open.gpu, MAX_SIZE, SLOTS)?;
    let plan = &open.stage.plan;
    let (fps, frames) = (plan.fps(), plan.frames());
    let mix = sound::film(plan, 0.0..f64::from(frames) / fps).and_then(|samples| sound::write(&folder.join("strip.wav"), &samples));
    let ready = json!({"key": plan.key(), "audioError": mix.err().map(|why| format!("{why:#}")), "slots": SLOTS});
    println!("REGIE {ready}");
    let atlas = Atlas::open(&host.root.join("BuildData"))?;
    let mut frame = Frame::default();
    let mut previous = None;
    let mut last_camera = None;
    for line in io::stdin().lock().lines() {
        let request: Request = serde_json::from_str(&line?)?;
        ensure!(request.frame < frames, "frame {} outside {scene}", request.frame);
        ensure!(request.slot < SLOTS, "slot {} outside 0..{SLOTS}", request.slot);
        let (size, settle) = request.quality.settings();
        let resized = size != open.renderer.size();
        let changed = resized || settle != open.renderer.settle;
        if resized {
            open.gpu.idle();
            open.renderer.resize(open.gpu, size)?;
        }
        open.renderer.settle = settle;
        let at = f64::from(request.frame) / fps;
        let delta = previous.map_or(0.0, |before| at - before);
        let first = previous.is_none();
        previous = Some(at);
        let plan = &open.stage.plan;
        open.stage.alone = !plan.directs(at);
        // Decide first-person head visibility with the proposed eye, including in joined places.
        open.stage.lens = if !open.stage.alone && request.camera.offset() != Vec3::ZERO {
            plan.at(at).view.map(|view| {
                let turn = view.turn * Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2);
                let eye = view.at + turn * request.camera.offset();
                atlas.across(plan.place_at(at), plan.place_at(0.0)).map_or(eye, |axes| axes.point(eye))
            })
        } else {
            None
        };
        open.stage.frame(at, &mut frame);
        frame.words.clear();
        let original = frame.camera;
        frame.camera = request.camera.apply(original);
        // Keep temporal history while smoothly moving the camera on a paused frame.
        let jumped = camera_jumped(last_camera, frame.camera);
        let cut = first || changed || !(0.0..=0.15).contains(&delta) || jumped;
        frame.cut |= cut;
        last_camera = Some(frame.camera);
        open.weather(at, if cut { 0.0 } else { delta as f32 }, &mut frame)?;
        // Let the temporal filter settle on a paused image without advancing the simulation.
        let draws = if request.still { if frame.cut { 8 } else { 4 } } else { 1 };
        for draw_index in 0..draws {
            frame.readbacks.clear();
            if draw_index + 1 == draws {
                frame.readbacks.push(None);
            }
            open.renderer.draw(open.gpu, &frame)?;
            frame.cut = false;
        }
        frame.readbacks.clear();
        let readback = open.renderer.readbacks.take_wait(open.gpu)?.context("missing regie readback")?;
        let pixels = readback.pixels();
        let expected = (size[0] as usize) * (size[1] as usize) * 4;
        ensure!(pixels.len() == expected, "readback size mismatch: got {}, expected {expected}", pixels.len());
        let slot = &mut slots[request.slot];
        slot.rewind()?;
        slot.write_all(pixels)?;
        open.renderer.readbacks.recycle(readback);
        let reply = json!({
            "frame": request.frame,
            "size": size,
            "slot": request.slot,
            "place": open.stage.plan.place_at(at),
            "original": describe(original),
            "view": describe(frame.camera),
        });
        println!("REGIE {reply}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_sizes_and_native_sampling() {
        for (name, size, quality) in [
            ("fast", [960, 540], Quality::Balanced),
            ("normal", [1280, 720], Quality::Balanced),
            ("high", [1920, 1080], Quality::Quality),
            ("ultra", [1920, 1080], Quality::Whole),
        ] {
            let request: Request = serde_json::from_value(json!({
                "frame": 42, "camera": {}, "still": true, "quality": name
            }))
            .unwrap();
            assert_eq!(request.slot, 0);
            assert_eq!(request.quality.settings(), (size, Settle::Network(quality)));
        }
    }

    #[test]
    fn smooth_camera_motion_keeps_temporal_history_but_jumps_cut() {
        let base = Camera { eye: Vec3::ZERO, turn: Quat::IDENTITY, width: 75.0_f32.to_radians(), ..Camera::default() };
        assert!(camera_jumped(None, base));
        let nudged = Adjustment { right: 0.2, forward: 0.2, pan: 5.0, ..Adjustment::default() }.apply(base);
        assert!(!camera_jumped(Some(base), nudged));
        let far = Adjustment { forward: 4.0, ..Adjustment::default() }.apply(base);
        assert!(camera_jumped(Some(base), far));
        let spun = Adjustment { pan: 45.0, ..Adjustment::default() }.apply(base);
        assert!(camera_jumped(Some(base), spun));
        let zoomed = Adjustment { fov: 50.0, ..Adjustment::default() }.apply(base);
        assert!(camera_jumped(Some(base), zoomed));
    }

    #[test]
    fn offsets_follow_the_shot_and_do_not_move_with_pan() {
        let base = Camera { eye: Vec3::Z, turn: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), ..Camera::default() };
        assert_eq!(describe(Adjustment::default().apply(base)), describe(base));
        let changed = Adjustment { right: 2.0, up: 1.0, forward: 3.0, pan: 90.0, fov: 50.0, ..Adjustment::default() }.apply(base);
        assert!(changed.eye.abs_diff_eq(Vec3::new(-3.0, 2.0, 2.0), 0.00001));
        assert!((changed.turn * Vec3::Y).abs_diff_eq(Vec3::Y, 0.00001));
        assert!((changed.width.to_degrees() - 50.0).abs() < 0.001);
    }
}
