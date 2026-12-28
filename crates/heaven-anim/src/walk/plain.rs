//! A walk for somebody of whom nobody has a recording: rounds that a few waves make on any body. [`super::Walker`] plans where the feet
//! stand, so these only say how a foot rolls and flies, and what hips, back and arms do meanwhile.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec2, Vec3};

use super::{Eyes, Moves, Round, Swing, round::ROWS, smooth};
use crate::{
    Pose, Posed,
    human::{AHEAD, Human, LEFT, RIGHT},
    retarget::{RELAXED, close, steady},
    take::Take,
};

/// Pictures a second of somebody who waits, and the seconds of a breath.
const FPS: f32 = 10.0;
const BREATH: f32 = 4.0;

/// How somebody goes.
#[derive(Clone, Copy)]
struct Pace {
    /// Metres a second, the seconds of a round, and the part of it for which a foot stands.
    speed: f32,
    seconds: f32,
    stands: f32,
    /// Radians that an arm swings to either side, and that its elbow is bent.
    arms: f32,
    elbows: f32,
    /// Metres that the hips go up and down, and radians that the chest leans.
    bobs: f32,
    leans: f32,
    /// Metres that a foot comes off the ground.
    lifts: f32,
}

const WALK: Pace = Pace { speed: 1.35, seconds: 1.08, stands: 0.61, arms: 0.36, elbows: 0.28, bobs: 0.014, leans: 0.02, lifts: 0.045 };
const RUN: Pace = Pace { speed: 3.2, seconds: 0.72, stands: 0.37, arms: 0.62, elbows: 1.35, bobs: 0.028, leans: 0.1, lifts: 0.11 };

/// Turns a bone against a body at rest, and what hangs on it goes along.
fn set(human: &Human, pose: &mut Pose, posed: &mut Posed, bone: u16, turn: Quat) {
    human.stand(pose, posed, bone, turn * human.still.bone(bone).turn);
    pose.place(&human.skeleton, posed);
}

/// Hips, back and neck, from how the hips are turned to how the chest is, with a head that stays level.
fn trunk(human: &Human, pose: &mut Pose, posed: &mut Posed, hips: Quat, chest: Quat) {
    set(human, pose, posed, human.pelvis, hips);
    for (row, from, to) in [(&human.spine, hips, chest), (&human.neck, chest, Quat::IDENTITY)] {
        for (index, bone) in row.iter().enumerate() {
            set(human, pose, posed, *bone, from.slerp(to, (index + 1) as f32 / row.len() as f32));
        }
    }
}

/// An arm that hangs from the chest, `swing` radians ahead and with its elbow bent by `bend`.
fn arm(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, chest: Quat, swing: f32, bend: f32) {
    let limb = human.arm[side];
    let [a, b, c] = limb.joints(&human.still);
    let down = Vec3::new(if side == LEFT { 0.16 } else { -0.16 }, 0.0, -1.0).normalize();
    let upper = chest * Quat::from_rotation_x(-swing) * Quat::from_rotation_arc((b - a).normalize_or(down), down);
    let way = chest * Quat::from_rotation_x(-swing - bend) * down;
    let lower = Quat::from_rotation_arc((upper * (c - b)).normalize_or(way), way) * upper;
    for (bone, turn) in [(limb.root, upper), (limb.middle, lower), (limb.end, lower)] {
        set(human, pose, posed, bone, turn);
    }
}

fn base(human: &Human) -> Pose {
    let mut pose = human.skeleton.rest();
    [LEFT, RIGHT].iter().for_each(|side| close(human, *side, RELAXED, &mut pose));
    pose
}

/// One round that way, a unit on the axes of the body.
fn round(human: &Human, way: Vec2, pace: Pace) -> Round {
    // 1 ahead, -1 back and 0 to a side.
    let ahead = way.dot(AHEAD.truncate());
    let runs = pace.stands < 0.5;
    let poses = (0..ROWS)
        .map(|row| {
            let phase = row as f32 / ROWS as f32;
            // 1 when all of the weight is on the left foot, and -1 on the right one.
            let over = (TAU * (phase - pace.stands / 2.0)).cos();
            let twice = (2.0 * TAU * (phase - pace.stands / 2.0)).cos();
            // 1 when the left foot is furthest ahead.
            let left = (TAU * phase).cos() * ahead;
            let mut pose = base(human);
            let mut posed = human.place(&pose);
            let lean = Quat::from_rotation_x(pace.leans * ahead);
            let hips = Quat::from_rotation_z(-0.09 * left) * Quat::from_rotation_y(-0.035 * over) * Quat::IDENTITY.slerp(lean, 0.5);
            let chest = Quat::from_rotation_z(0.06 * left) * lean;
            trunk(human, &mut pose, &mut posed, hips, chest);
            for side in [LEFT, RIGHT] {
                // Each arm goes with the other foot.
                let swing = left * if side == LEFT { -pace.arms } else { pace.arms };
                arm(human, &mut pose, &mut posed, side, chest, swing, pace.elbows + 0.35 * swing.max(0.0));
            }
            // A walk is highest over the leg that stands and a run between both of them.
            human.shift(&mut pose, Vec3::new(0.018 * over, 0.0, pace.bobs * if runs { -twice } else { twice } - 1.5 * pace.bobs));
            pose
        })
        .collect::<Vec<_>>();
    let mut poses = poses;
    steady(&mut poses);
    let rows = |of: &dyn Fn(f32) -> f32| (0..ROWS).map(|row| of(row as f32 / (ROWS - 1) as f32)).collect::<Vec<_>>();
    // On the heel first and off the toes. Back it is the other way around, and aside a foot stays nearly flat.
    let (lands, leaves) = if ahead > 0.5 {
        (if runs { -0.08 } else { -0.3 }, 0.75)
    } else if ahead < -0.5 {
        (0.45, -0.12)
    } else {
        (0.08, 0.2)
    };
    let rolls = rows(&|share| lands * (1.0 - smooth(share / 0.18)) + leaves * smooth((share - 0.6) / 0.4));
    let swing: Vec<Swing> = rows(&|share| share)
        .into_iter()
        .map(|share| Swing {
            along: smooth(share),
            aside: 0.0,
            clear: pace.lifts * (PI * share).sin().max(0.0),
            pitch: leaves + (lands - leaves) * smooth(share / 0.75),
        })
        .collect();
    let hips = human.hips(&human.still);
    let rests = [LEFT, RIGHT].map(|side| (human.still.bone(human.ball[side]).at - hips).truncate());
    let much = 0.72 + 0.28 * ahead.max(0.0);
    Round {
        speed: way * pace.speed * much,
        seconds: pace.seconds,
        poses,
        stands: pace.stands,
        roll: [rolls.clone(), rolls],
        rests,
        swing: [swing.clone(), swing],
    }
}

impl Moves {
    /// How anybody walks and runs without a single recording. It is a body that goes, and nobody in particular.
    pub fn plain(human: Human) -> Self {
        let ways = [AHEAD.truncate(), Vec2::X, -AHEAD.truncate(), -Vec2::X];
        let [walk, run] = [WALK, RUN].map(|pace| ways.map(|way| round(&human, way, pace)));
        let count = (BREATH * FPS) as usize;
        let idle = (0..=count)
            .map(|frame| {
                let breath = (TAU * frame as f32 / count as f32).sin();
                let mut pose = base(&human);
                let mut posed = human.place(&pose);
                let chest = Quat::from_rotation_x(0.008 * breath);
                trunk(&human, &mut pose, &mut posed, Quat::IDENTITY, chest);
                for side in [LEFT, RIGHT] {
                    arm(&human, &mut pose, &mut posed, side, chest, 0.04, 0.2 + 0.01 * breath);
                }
                pose
            })
            .collect();
        let idle = Take::new(human.skeleton.clone(), FPS, idle);
        Self::new(human, idle, walk, run, Eyes::default())
    }
}
