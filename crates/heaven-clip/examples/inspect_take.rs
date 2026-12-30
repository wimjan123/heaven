//! Export posed bone trajectories, foot contacts, anthropometric CoM projection, inverse-dynamics
//! ghost-force/ZMP physics telemetry, and `measure_with_mass()` diagnostics from a motion clip
//! (`.heav`, `.bvh`, `.glb`, `.gltf`, `--demo`, `--score <file.json>`, `--score-crate`, or
//! `--score-chair`) to JSON.
//!
//! Usage:
//!   cargo run -p heaven-clip --example inspect_take -- --demo --output /tmp/trace.json
//!   cargo run -p heaven-clip --example inspect_take -- --input clip.heav --output /tmp/trace.json [--fps 30]
//!   cargo run -p heaven-clip --example inspect_take -- --score path/to/score.json --solve --output /tmp/score.json
//!   cargo run -p heaven-clip --example inspect_take -- --score-crate 12 20 --solve --output /tmp/crate.json
//!   cargo run -p heaven-clip --example inspect_take -- --score-chair tired --solve --output /tmp/chair.json

#![forbid(unsafe_code)]

use std::{
    f32::consts::PI,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{
    AHEAD, BodyMass, Human, LEFT, MuscleProfile, RIGHT, Report, Roles, Take, Touch, heading, mass::GRAVITY, measure_with_mass, physicalize, repair, retarget,
};
use heaven_asset::pack;
use heaven_clip::{
    Controls, Inputs, People, Score, Source, StyleProfile, read, skeleton, solve_score,
    studio::{self, Grade, GradeThresholds},
};
use serde::Serialize;

enum InputMode {
    Demo,
    File(PathBuf),
    ScoreFile(PathBuf),
    ScoreCrate { actual_kg: f32, expected_kg: f32 },
    ScoreChair { mood: String, style: StyleProfile },
}

struct Args {
    mode: InputMode,
    output: PathBuf,
    fps: Option<f32>,
    animation: Option<String>,
    solve: bool,
    physicalize: Option<(String, MuscleProfile)>,
    studio_grade: bool,
    grade_against: Option<PathBuf>,
}

fn usage() -> &'static str {
    "Usage: inspect_take (--demo | --input <clip.heav|bvh|glb|gltf> | --score <score.json> | --score-crate <actual_kg> <expected_kg> | --score-chair <neutral|hurried|tired|cautious|confident>) --output <trace.json> [--fps <f32>] [--animation <name>] [--solve] [--physicalize <neutral|heavy_tired|light_tense|athletic|yielding>] [--studio-grade] [--grade <other_clip>]"
}

fn parse_muscle_preset(name: &str) -> Result<(String, MuscleProfile)> {
    let key = name.to_ascii_lowercase();
    let profile = match key.as_str() {
        "neutral" => MuscleProfile::neutral(),
        "heavy_tired" => MuscleProfile::heavy_tired(),
        "light_tense" => MuscleProfile::light_tense(),
        "athletic" => MuscleProfile::athletic(),
        "yielding" => MuscleProfile::yielding(),
        other => bail!("unknown --physicalize preset `{other}` (expected neutral|heavy_tired|light_tense|athletic|yielding)"),
    };
    Ok((key, profile))
}

fn parse_chair_mood(mood: &str) -> Result<StyleProfile> {
    match mood.to_ascii_lowercase().as_str() {
        "neutral" => Ok(StyleProfile::neutral()),
        "hurried" => Ok(StyleProfile::hurried()),
        "tired" => Ok(StyleProfile::tired()),
        "cautious" => Ok(StyleProfile::cautious()),
        "confident" => Ok(StyleProfile::confident()),
        other => bail!("unknown --score-chair mood `{other}` (expected neutral|hurried|tired|cautious|confident)"),
    }
}

fn parse_args() -> Result<Args> {
    let mut mode: Option<InputMode> = None;
    let mut output = None;
    let mut fps = None;
    let mut animation = None;
    let mut solve = false;
    let mut physicalize_preset = None;
    let mut studio_grade = false;
    let mut grade_against = None;

    let set_mode = |slot: &mut Option<InputMode>, next: InputMode| -> Result<()> {
        ensure!(slot.is_none(), "specify only one input source (--demo, --input, --score, --score-crate, or --score-chair)\n{}", usage());
        *slot = Some(next);
        Ok(())
    };

    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "-h" | "--help" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            "--demo" => set_mode(&mut mode, InputMode::Demo)?,
            "--input" | "-i" => {
                let value = iter.next().context("missing path after --input")?;
                set_mode(&mut mode, InputMode::File(PathBuf::from(value)))?;
            }
            "--score" => {
                let value = iter.next().context("missing path after --score")?;
                set_mode(&mut mode, InputMode::ScoreFile(PathBuf::from(value)))?;
            }
            "--score-crate" => {
                let actual_s = iter.next().context("missing <actual_kg> after --score-crate")?;
                let expected_s = iter.next().context("missing <expected_kg> after --score-crate <actual_kg>")?;
                let actual_kg: f32 = actual_s.parse().with_context(|| format!("invalid actual_kg: {actual_s}"))?;
                let expected_kg: f32 = expected_s.parse().with_context(|| format!("invalid expected_kg: {expected_s}"))?;
                ensure!(actual_kg.is_finite() && actual_kg >= 0.0, "actual_kg must be finite and non-negative");
                ensure!(expected_kg.is_finite() && expected_kg >= 0.0, "expected_kg must be finite and non-negative");
                set_mode(&mut mode, InputMode::ScoreCrate { actual_kg, expected_kg })?;
            }
            "--score-chair" => {
                let mood = iter.next().context("missing mood after --score-chair")?;
                let style = parse_chair_mood(&mood)?;
                set_mode(&mut mode, InputMode::ScoreChair { mood: mood.to_ascii_lowercase(), style })?;
            }
            "--output" | "-o" => {
                let value = iter.next().context("missing path after --output")?;
                output = Some(PathBuf::from(value));
            }
            "--fps" => {
                let value = iter.next().context("missing number after --fps")?;
                let parsed: f32 = value.parse().with_context(|| format!("invalid --fps value: {value}"))?;
                ensure!(parsed.is_finite() && parsed > 0.0, "--fps must be positive and finite");
                fps = Some(parsed);
            }
            "--animation" => {
                let value = iter.next().context("missing name after --animation")?;
                animation = Some(value);
            }
            "--solve" => solve = true,
            "--physicalize" => {
                let value = iter.next().context("missing preset after --physicalize")?;
                physicalize_preset = Some(parse_muscle_preset(&value)?);
            }
            "--studio-grade" => studio_grade = true,
            "--grade" => {
                let value = iter.next().context("missing path after --grade")?;
                grade_against = Some(PathBuf::from(value));
            }
            other => bail!("unknown argument: {other}\n{}", usage()),
        }
    }

    let mode = mode.with_context(|| format!("specify one of --demo, --input, --score, --score-crate, or --score-chair\n{}", usage()))?;
    let output = output.with_context(|| format!("missing required --output <trace.json>\n{}", usage()))?;
    Ok(Args { mode, output, fps, animation, solve, physicalize: physicalize_preset, studio_grade, grade_against })
}

#[derive(Default)]
struct Standalone {
    inputs: Inputs,
}

impl People for Standalone {
    fn inputs(&self) -> &Inputs {
        &self.inputs
    }

    fn bones(&self, who: &str) -> Result<Vec<pack::Bone>> {
        bail!("external character skeleton `{who}` is unavailable in standalone inspect_take")
    }

    fn lift(&self, _: &str) -> f32 {
        0.0
    }

    fn eyes(&self, _: &str) -> heaven_anim::walk::Eyes {
        heaven_anim::walk::Eyes::default()
    }

    fn trunk(&self, _: &str) -> Option<heaven_anim::repair::Trunk> {
        None
    }

    fn unreal(&self, name: &str) -> Result<Take> {
        bail!("external Unreal clip `{name}` is unavailable in standalone inspect_take")
    }
}

/// Standard MetaHuman-shaped skeleton in metres (+X left, -Y ahead, +Z up, soles at Z = 0).
fn synthetic_bones() -> Vec<pack::Bone> {
    let mut out: Vec<pack::Bone> = Vec::new();
    let mut add = |name: String, parent: &str, at: [f32; 3]| {
        let parent = out.iter().position(|bone| bone.name == parent).map(|idx| idx as u16);
        out.push(pack::Bone { name, parent, rest: pack::Place { at, turn: Quat::IDENTITY.to_array(), scale: [1.0; 3] } });
    };
    add("root".into(), "", [0.0; 3]);
    add("pelvis".into(), "root", [0.0, 0.0, 0.95]);
    for index in 1..6 {
        let parent = if index > 1 { format!("spine_0{}", index - 1) } else { "pelvis".into() };
        add(format!("spine_0{index}"), &parent, [0.0, 0.0, 0.1]);
    }
    add("neck_01".into(), "spine_05", [0.0, 0.0, 0.08]);
    add("neck_02".into(), "neck_01", [0.0, 0.0, 0.05]);
    add("head".into(), "neck_02", [0.0, 0.0, 0.05]);
    for (s, x) in [("l", 1.0), ("r", -1.0)] {
        add(format!("clavicle_{s}"), "spine_05", [0.03 * x, 0.0, 0.03]);
        add(format!("upperarm_{s}"), &format!("clavicle_{s}"), [0.14 * x, 0.0, 0.0]);
        add(format!("lowerarm_{s}"), &format!("upperarm_{s}"), [0.0, 0.01, -0.27]);
        add(format!("hand_{s}"), &format!("lowerarm_{s}"), [0.0, -0.01, -0.25]);
        for (index, finger) in ["thumb", "index", "middle", "ring", "pinky"].iter().enumerate() {
            add(format!("{finger}_01_{s}"), &format!("hand_{s}"), [0.0, 0.01 * index as f32 - 0.03, -0.08]);
            add(format!("{finger}_02_{s}"), &format!("{finger}_01_{s}"), [0.0, 0.0, -0.04]);
            add(format!("{finger}_03_{s}"), &format!("{finger}_02_{s}"), [0.0, 0.0, -0.03]);
        }
        add(format!("thigh_{s}"), "pelvis", [0.09 * x, 0.0, -0.05]);
        add(format!("calf_{s}"), &format!("thigh_{s}"), [0.0, -0.01, -0.42]);
        add(format!("foot_{s}"), &format!("calf_{s}"), [0.0, 0.01, -0.40]);
        add(format!("ball_{s}"), &format!("foot_{s}"), [0.0, -0.13, -0.07]);
    }
    out
}

fn synthetic_human() -> Result<Human> {
    Human::of(&skeleton(&synthetic_bones())?)
}

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Synthesize a self-contained 2-second walk/sway clip with planted stance feet, clean swing arcs,
/// lateral CoM shift, counter-swinging arms, and explicit heel/ball `Touch` flags.
fn build_demo_take(fps: f32) -> Result<(Take, Human)> {
    let human = synthetic_human()?;
    let duration = 2.0f32;
    let frames = (duration * fps).round().max(2.0) as usize + 1;
    let period = 1.0f32;
    let stride = 0.72f32;
    let stance_frac = 0.60f32;
    let foot_half_width = 0.095f32;
    let swing_height = 0.085f32;
    let ankle_z = human.still.bone(human.leg[LEFT].end).at.z;

    let mut poses = Vec::with_capacity(frames);
    let mut touches = Vec::with_capacity(frames);

    for frame in 0..frames {
        let t = (frame as f32 / fps).min(duration);
        let phase = t / period;
        let tau = 2.0 * PI * phase;

        let mut pose = human.skeleton.rest();

        // Pelvis travel along -Y, natural lateral sway toward stance leg, double-frequency vertical bounce.
        let pelvis_y = -phase * stride;
        let pelvis_x = 0.032 * (tau - 0.1 * PI).sin();
        let pelvis_dz = -0.048 + 0.014 * (2.0 * tau - 0.35 * PI).sin();
        let pelvis_yaw = 0.07 * (tau - 0.25 * PI).sin();
        let pelvis_roll = -0.035 * (tau - 0.1 * PI).sin();

        let pelvis_rest = pose.bone(human.pelvis).at;
        pose.bone(human.pelvis).at = pelvis_rest + Vec3::new(pelvis_x, pelvis_y, pelvis_dz);
        pose.bone(human.pelvis).turn = Quat::from_rotation_z(pelvis_yaw) * Quat::from_rotation_y(pelvis_roll);

        // Counter-rotate the spine and slightly stabilize the head.
        let spine_count = human.spine.len().max(1) as f32;
        let spine_yaw = -1.35 * pelvis_yaw / spine_count;
        let spine_pitch = -0.04 / spine_count;
        for &bone in &human.spine {
            pose.bone(bone).turn = Quat::from_rotation_z(spine_yaw) * Quat::from_rotation_x(spine_pitch);
        }
        let head_yaw = 0.35 * pelvis_yaw;
        pose.bone(human.head()).turn = Quat::from_rotation_z(head_yaw);

        // Counter-swinging arms with natural elbow flexion (negative X rotation swings forward along -Y).
        for (side, sign) in [(LEFT, 1.0f32), (RIGHT, -1.0f32)] {
            let swing = (tau + if side == LEFT { 0.0 } else { PI }).sin();
            let shoulder_pitch = 0.34 * swing;
            let shoulder_abduct = 0.06 * sign;
            let elbow_flex = 0.32 + 0.18 * (-swing).max(0.0);
            pose.bone(human.arm[side].root).turn = Quat::from_rotation_x(shoulder_pitch) * Quat::from_rotation_y(shoulder_abduct);
            pose.bone(human.arm[side].middle).turn = Quat::from_rotation_x(-elbow_flex);
        }

        let mut posed = human.place(&pose);
        let mut touch = Touch::NONE;

        // Solve left and right legs with 2-bone IK so stance feet stay planted on Z = 0 with zero slip.
        for (side, x_sign, phase_offset, y_bias) in [(LEFT, 1.0f32, 0.0f32, 0.30f32), (RIGHT, -1.0f32, 0.5f32, -0.20f32)] {
            let p = phase + phase_offset;
            let cycle = p.floor();
            let frac = p - cycle;
            let y_curr = -(cycle + y_bias) * stride;
            let y_next = -(cycle + 1.0 + y_bias) * stride;

            let (foot_y, foot_z, foot_pitch) = if frac < stance_frac {
                if frac <= 0.48 {
                    touch = touch.with(Touch::HEEL[side]);
                }
                if frac >= 0.08 {
                    touch = touch.with(Touch::BALL[side]);
                }
                (y_curr, ankle_z, 0.0f32)
            } else {
                let s = (frac - stance_frac) / (1.0 - stance_frac);
                let progress = smoothstep(s);
                let lift = swing_height * (PI * s).sin().powf(1.25);
                let pitch = 0.14 * (2.0 * PI * s).sin();
                (y_curr + (y_next - y_curr) * progress, ankle_z + lift, pitch)
            };

            let goal = Vec3::new(x_sign * foot_half_width, foot_y, foot_z);
            let foot_turn = Quat::from_rotation_x(foot_pitch);
            human.leg[side].reach(&human.skeleton, &mut pose, &mut posed, goal, foot_turn);
        }

        poses.push(pose);
        touches.push(touch);
    }

    let mut take = Take::new(human.skeleton.clone(), fps, poses);
    take.touches = touches;
    Ok((take, human))
}

fn load_input_take(path: &Path, animation: Option<&str>) -> Result<(Take, Human)> {
    let people = Standalone::default();
    let source = read(path, animation, None, &Controls::default(), &people)?;
    let mut take = match source {
        Source::Body(take) | Source::Seen(take) => take,
        Source::Walk(_) => bail!("{} is a walk parameter file, not a body clip take", path.display()),
        Source::Face { .. } => bail!("{} is a face-only recording with no body skeleton", path.display()),
    };

    match Human::of(&take.skeleton) {
        Ok(human) => {
            if take.skeleton.len() == human.skeleton.len() && take.skeleton.names() == human.skeleton.names() {
                Ok((take, human))
            } else {
                let fitted = retarget::onto(&take, &human).context("retargeting clip onto animated MetaHuman bones")?;
                Ok((fitted, human))
            }
        }
        Err(_) => {
            let human = synthetic_human()?;
            let roles = Roles::of(&take.skeleton).context("mapping non-MetaHuman skeleton roles")?;
            retarget::stand_up(&mut take, &roles).context("standing up non-MetaHuman rest pose")?;
            let fitted = retarget::retarget(&take, &roles, &human);
            Ok((fitted, human))
        }
    }
}

fn round5(v: f32) -> f64 {
    (f64::from(v) * 100_000.0).round() / 100_000.0
}

fn vec3_rounded(v: Vec3) -> [f64; 3] {
    [round5(v.x), round5(v.y), round5(v.z)]
}

#[derive(Serialize)]
struct AxesSpec {
    left: &'static str,
    ahead: &'static str,
    up: &'static str,
}

#[derive(Serialize)]
struct KeyBones {
    root: u16,
    pelvis: u16,
    chest: u16,
    head: u16,
    foot_l: u16,
    ball_l: u16,
    foot_r: u16,
    ball_r: u16,
}

#[derive(Serialize)]
struct SkeletonSpec {
    names: Vec<String>,
    parents: Vec<Option<u16>>,
    key_bones: KeyBones,
}

#[derive(Serialize)]
struct MeasureSpec {
    slide_median_mm: f64,
    slide_worst_mm: f64,
    slide_worst_s: f64,
    ground_penetration_mm: f64,
    joint_limit_excess_deg: f64,
    joint_limit_bone: &'static str,
    jolt_max_cm: f64,
    jolt_bone: &'static str,
    jolt_at_s: f64,
    ghost_force: [f64; 2],
    ghost_at: f64,
    ghost_torque: f64,
    zmp_out: f64,
    summary: String,
}

impl From<Report> for MeasureSpec {
    fn from(r: Report) -> Self {
        Self {
            slide_median_mm: round5(r.slide[0]),
            slide_worst_mm: round5(r.slide[1]),
            slide_worst_s: round5(r.slid),
            ground_penetration_mm: round5(r.below),
            joint_limit_excess_deg: round5(r.beyond.0),
            joint_limit_bone: r.beyond.1,
            jolt_max_cm: round5(r.jump.0),
            jolt_bone: r.jump.1,
            jolt_at_s: round5(r.jump.2),
            ghost_force: [round5(r.ghost_force[0]), round5(r.ghost_force[1])],
            ghost_at: round5(r.ghost_at),
            ghost_torque: round5(r.ghost_torque),
            zmp_out: round5(r.zmp_out),
            summary: r.to_string(),
        }
    }
}

/// Summary inverse-dynamics telemetry matching `tools/motion_preview.py` HUD fields and `Report`.
#[derive(Serialize)]
struct PhysicsTrace {
    body_mass_kg: f64,
    body_weight_n: f64,
    ghost_force: [f64; 2],
    ghost_at: f64,
    ghost_torque: f64,
    zmp_out: f64,
    ghost_force_mean_n: Option<f64>,
    ghost_force_max_n: Option<f64>,
    zmp_margin_min_mm: Option<f64>,
    zmp_outside_pct: Option<f64>,
}

/// Per-frame inverse-dynamics residual and ZMP coordinates (read by `tools/motion_preview.py`).
#[derive(Serialize)]
struct FramePhysicsSpec {
    ghost_force_n: f64,
    ghost_force_share: f64,
    ghost_torque_nm: f64,
    ground_force_n: [f64; 3],
    zmp: Option<[f64; 3]>,
    zmp_outside_mm: Option<f64>,
}

#[derive(Serialize)]
struct SolesSpec {
    left_heel: [f64; 3],
    left_ball: [f64; 3],
    right_heel: [f64; 3],
    right_ball: [f64; 3],
}

#[derive(Serialize)]
struct TouchSpec {
    bits: u8,
    left_heel: bool,
    left_ball: bool,
    right_heel: bool,
    right_ball: bool,
}

#[derive(Serialize)]
struct FrameSpec {
    index: usize,
    time_s: f64,
    bones: Vec<[f64; 3]>,
    pelvis: [f64; 3],
    com: [f64; 3],
    com_ground: [f64; 3],
    heading_rad: f64,
    soles: SolesSpec,
    touch: TouchSpec,
    physics: FramePhysicsSpec,
}

#[derive(Serialize)]
struct TraceSpec {
    version: u32,
    source: String,
    fps: f64,
    frame_count: usize,
    duration_s: f64,
    ground_z: f64,
    axes: AxesSpec,
    touches_inferred: bool,
    skeleton: SkeletonSpec,
    measure: MeasureSpec,
    physics: Option<PhysicsTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grade: Option<Grade>,
    frames: Vec<FrameSpec>,
}

fn export_trace(take: &Take, human: &Human, body: &BodyMass, source: String, touches_inferred: bool, grade: Option<Grade>) -> TraceSpec {
    let ground_z = 0.0f32;
    let report = measure_with_mass(take, human, body);
    let residual_report = body.inverse_dynamics_residual(human, take, GRAVITY);

    let mut ghost_force_sum = 0.0f64;
    let mut ghost_force_max = 0.0f32;
    let mut zmp_count = 0usize;
    let mut zmp_outside_count = 0usize;
    let mut zmp_margin_min_mm = f32::INFINITY;

    for res in &residual_report.frames {
        let f_mag = res.force.length();
        ghost_force_sum += f64::from(f_mag);
        ghost_force_max = ghost_force_max.max(f_mag);
        if let Some(zmp) = res.zmp {
            zmp_count += 1;
            if zmp.outside > 0.0 {
                zmp_outside_count += 1;
            }
            // Positive margin = inside support polygon; negative margin = outside support polygon.
            let margin_mm = -zmp.outside * 1000.0;
            zmp_margin_min_mm = zmp_margin_min_mm.min(margin_mm);
        }
    }

    let n_frames = residual_report.frames.len();
    let physics_summary = PhysicsTrace {
        body_mass_kg: round5(body.total()),
        body_weight_n: round5(residual_report.weight),
        ghost_force: [round5(report.ghost_force[0]), round5(report.ghost_force[1])],
        ghost_at: round5(report.ghost_at),
        ghost_torque: round5(report.ghost_torque),
        zmp_out: round5(report.zmp_out),
        ghost_force_mean_n: (n_frames > 0).then(|| round5((ghost_force_sum / n_frames as f64) as f32)),
        ghost_force_max_n: (n_frames > 0).then(|| round5(ghost_force_max)),
        zmp_margin_min_mm: (zmp_count > 0).then(|| round5(zmp_margin_min_mm)),
        zmp_outside_pct: (zmp_count > 0).then(|| round5(100.0 * zmp_outside_count as f32 / zmp_count as f32)),
    };

    let mut frames = Vec::with_capacity(take.poses.len());
    for (index, pose) in take.poses.iter().enumerate() {
        let posed = human.place(pose);
        let bones: Vec<[f64; 3]> = posed.bones().iter().map(|place| vec3_rounded(place.at)).collect();
        let pelvis = posed.bone(human.pelvis).at;
        let com = body.com(&posed);
        let com_ground = Vec3::new(com.x, com.y, ground_z);
        let heading_rad = heading(human.turned(&posed, human.pelvis) * AHEAD);

        let left_sole = human.sole(&posed, LEFT);
        let right_sole = human.sole(&posed, RIGHT);
        let touch = take.touches.get(index).copied().unwrap_or(Touch::NONE);
        let res = residual_report.frames.get(index).copied().unwrap_or_default();

        frames.push(FrameSpec {
            index,
            time_s: round5(index as f32 / take.fps),
            bones,
            pelvis: vec3_rounded(pelvis),
            com: vec3_rounded(com),
            com_ground: vec3_rounded(com_ground),
            heading_rad: round5(heading_rad),
            soles: SolesSpec {
                left_heel: vec3_rounded(left_sole[0]),
                left_ball: vec3_rounded(posed.bone(human.ball[LEFT]).at),
                right_heel: vec3_rounded(right_sole[0]),
                right_ball: vec3_rounded(posed.bone(human.ball[RIGHT]).at),
            },
            touch: TouchSpec {
                bits: touch.0,
                left_heel: touch.has(Touch::HEEL[LEFT]),
                left_ball: touch.has(Touch::BALL[LEFT]),
                right_heel: touch.has(Touch::HEEL[RIGHT]),
                right_ball: touch.has(Touch::BALL[RIGHT]),
            },
            physics: FramePhysicsSpec {
                ghost_force_n: round5(res.force.length()),
                ghost_force_share: round5(res.share),
                ghost_torque_nm: round5(res.torque.length()),
                ground_force_n: vec3_rounded(res.ground),
                zmp: res.zmp.map(|z| vec3_rounded(z.at)),
                zmp_outside_mm: res.zmp.map(|z| round5(z.outside * 1000.0)),
            },
        });
    }

    let skeleton_spec = SkeletonSpec {
        names: human.skeleton.names().to_vec(),
        parents: (0..human.skeleton.len() as u16).map(|bone| human.skeleton.parent(bone)).collect(),
        key_bones: KeyBones {
            root: human.root,
            pelvis: human.pelvis,
            chest: human.chest(),
            head: human.head(),
            foot_l: human.leg[LEFT].end,
            ball_l: human.ball[LEFT],
            foot_r: human.leg[RIGHT].end,
            ball_r: human.ball[RIGHT],
        },
    };

    TraceSpec {
        version: 1,
        source,
        fps: round5(take.fps),
        frame_count: take.poses.len(),
        duration_s: round5(take.seconds()),
        ground_z: round5(ground_z),
        axes: AxesSpec { left: "+X", ahead: "-Y", up: "+Z" },
        touches_inferred,
        skeleton: skeleton_spec,
        measure: MeasureSpec::from(report),
        physics: Some(physics_summary),
        grade,
        frames,
    }
}

fn resample_if_requested(mut take: Take, target_fps: Option<f32>) -> Take {
    if let Some(target_fps) = target_fps {
        if (target_fps - take.fps).abs() > 1e-3 && take.poses.len() > 1 {
            take = take.cut(0.0, take.seconds(), 1.0, target_fps);
        }
    }
    take
}

fn main() -> Result<()> {
    let args = parse_args()?;
    let (mut take, human, source) = match args.mode {
        InputMode::Demo => {
            let fps = args.fps.unwrap_or(30.0);
            let (take, human) = build_demo_take(fps)?;
            (take, human, "demo:synthetic_walk_sway".to_owned())
        }
        InputMode::File(path) => {
            let (take, human) = load_input_take(&path, args.animation.as_deref())?;
            let take = resample_if_requested(take, args.fps);
            (take, human, path.display().to_string())
        }
        InputMode::ScoreFile(path) => {
            let human = synthetic_human()?;
            let text = std::fs::read_to_string(&path).with_context(|| format!("reading score {}", path.display()))?;
            let score: Score = serde_json::from_str(&text).with_context(|| format!("parsing score {}", path.display()))?;
            let raw = if args.solve { solve_score(&score, &human)?.take } else { score.seed_take(&human)? };
            let take = resample_if_requested(raw, args.fps);
            let tag = if args.solve { "solved" } else { "seed" };
            (take, human, format!("score:{}({tag})", path.display()))
        }
        InputMode::ScoreCrate { actual_kg, expected_kg } => {
            let human = synthetic_human()?;
            let score = Score::crate_lift(actual_kg, expected_kg);
            let raw = if args.solve { solve_score(&score, &human)?.take } else { score.seed_take(&human)? };
            let take = resample_if_requested(raw, args.fps);
            let tag = if args.solve { "solved" } else { "seed" };
            (take, human, format!("score:crate_lift({actual_kg:.1}kg_expected_{expected_kg:.1}kg,{tag})"))
        }
        InputMode::ScoreChair { mood, style } => {
            let human = synthetic_human()?;
            let score = Score::chair_rise(style);
            let raw = if args.solve { solve_score(&score, &human)?.take } else { score.seed_take(&human)? };
            let take = resample_if_requested(raw, args.fps);
            let tag = if args.solve { "solved" } else { "seed" };
            (take, human, format!("score:chair_rise({mood},{tag})"))
        }
    };

    let touches_inferred = if take.touches.is_empty() && take.poses.len() > 1 {
        repair::find_touches(&mut take, &human);
        true
    } else {
        false
    };

    let body = BodyMass::standard(&human);
    let source = if let Some((preset_name, profile)) = args.physicalize {
        take = physicalize(&take, &human, &body, profile);
        repair::plant(&mut take, &human);
        format!("{source}+muscle({preset_name})")
    } else {
        source
    };
    let thresholds = GradeThresholds::default();
    let grade = args.studio_grade.then(|| studio::grade_take(&take, &human, &body, &thresholds));

    let trace = export_trace(&take, &human, &body, source, touches_inferred, grade.clone());
    if let Some(parent) = args.output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let json = serde_json::to_string(&trace).context("serializing motion trace JSON")?;
    std::fs::write(&args.output, json).with_context(|| format!("writing {}", args.output.display()))?;

    eprintln!(
        "Exported {} frames ({:.2} s @ {:.1} fps, mass {:.1} kg) -> {}\nMeasure: {}",
        trace.frame_count,
        trace.duration_s,
        trace.fps,
        body.total(),
        args.output.display(),
        trace.measure.summary
    );

    if let Some(grade) = &grade {
        eprint!("{grade}");
    }

    if let Some(other_path) = &args.grade_against {
        let other = studio::import_clip(other_path, &human, false).with_context(|| format!("importing comparison clip {}", other_path.display()))?;
        let comparison = studio::compare_takes(&take, &other, &human, &body, &thresholds);
        eprint!("{comparison}");
    }

    Ok(())
}
