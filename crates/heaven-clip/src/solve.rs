//! Translate a compiled score to the engine's contact and load timeline.

use anyhow::{Result, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{
    BodyMass, Human, LEFT, Posed, RIGHT, Report, Take, Touch,
    mass::GRAVITY,
    measure_with_mass, repair,
    spacetime::{self, ExternalLoad, FrameConstraint, SolveProfile, SpacetimePlan, Support},
    whole::{self, Goal, Part},
};

use crate::{
    CompiledScore, FramePlan, Score,
    score::{ContactPart, Side},
};

#[derive(Clone, Debug)]
pub struct Solved {
    pub take: Take,
    pub seed: Take,
    /// Both reports use the same body and the floor contacts of their own take.
    /// The reports know nothing about a prop in the hands or support from furniture.
    pub seed_report: Report,
    pub solved_report: Report,
    pub plan: CompiledScore,
    pub com_trajectory: Vec<Vec3>,
    /// Missed wrist locks in metres, per frame and side.
    pub hand_misses: Vec<[f32; 2]>,
}

fn frame_plan(frame: &FramePlan, human: &Human, posed: &Posed, touches: Touch) -> FrameConstraint {
    let mut goals = frame.targets.clone();
    // The seed has already eased into a partial cue, including the arc of the reaching hand.
    for goal in &mut goals {
        if goal.much < 1.0 {
            goal.at = whole::point(human, posed, goal.part);
        }
    }
    let mut supports = Vec::new();
    let shoes = repair::shoes(&human.still, human, 0.0);
    for s in &frame.contacts {
        let c = s.contact;
        let support = Support { at: c.at, normal: c.normal, friction: c.friction, weight: s.share };
        match c.part {
            ContactPart::LeftFoot | ContactPart::RightFoot => {
                let side = if c.part == ContactPart::LeftFoot { LEFT } else { RIGHT };
                let heel = human.sole(&human.still, side)[0];
                let turn = Quat::from_rotation_arc(Vec3::Z, c.normal);
                for corner in shoes[side] {
                    supports.push(Support { at: c.at + turn * (corner - heel), weight: s.share / shoes[side].len() as f32, ..support });
                }
            }
            part => {
                supports.push(support);
                let mut goal = match part {
                    ContactPart::LeftHand => Goal::new(Part::Hand(LEFT), c.at),
                    ContactPart::RightHand => Goal::new(Part::Hand(RIGHT), c.at),
                    ContactPart::Pelvis => Goal { against: Some(c.normal), ..Goal::new(Part::Hips, c.at + c.normal * 0.11) },
                    _ => continue,
                };
                goal.carries = true;
                goal.much = s.weight;
                goals.retain(|g| g.part != goal.part);
                goals.push(goal);
            }
        }
    }

    let load = (!frame.carry.is_empty()).then(|| {
        let mut moment = Vec3::ZERO;
        let mut mass = 0.0;
        let mut mismatch = Vec3::ZERO;
        for prop in &frame.carry {
            let at = prop
                .hands
                .iter()
                .map(|side| {
                    let part = Part::Hand(if *side == Side::Left { LEFT } else { RIGHT });
                    goals.iter().find(|g| g.part == part).map_or_else(|| whole::point(human, posed, part), |g| g.at)
                })
                .sum::<Vec3>()
                / prop.hands.len() as f32;
            if prop.lifted {
                moment += at * prop.actual_mass_kg;
                mass += prop.actual_mass_kg;
            }
            mismatch += prop.mismatch.unwrap_or_default();
        }
        // The score supplies a force error in newtons. The old motor command persists
        // for a reaction interval in seconds, independent of the playback frame rate.
        const REACTION: f32 = 0.215;
        ExternalLoad {
            point: if mass > 0.0 { moment / mass } else { Vec3::ZERO },
            expected_force: if mismatch == Vec3::ZERO { frame.expected_load } else { frame.external_load - mismatch },
            actual_force: frame.external_load,
            mismatch_impulse: mismatch * REACTION,
        }
    });
    FrameConstraint { supports, goals, load, com_hint: frame.com_hint, gaze: frame.gaze, energy: frame.energy, touches }
}

/// Compile, balance and measure an authored score on a body of standard build for these bones.
pub fn solve_score(score: &Score, human: &Human) -> Result<Solved> {
    let plan = score.compile()?;
    let seed = score.seed_take(human)?;
    let body = BodyMass::standard(human);
    ensure!(body.total().is_finite() && body.total() > 0.0, "the skeleton has no usable stature");
    let motion = motion(&plan, human, &seed);
    let result = spacetime::solve(&motion, &seed, human, &body);
    let take = if score.muscles { heaven_anim::physicalize(&result.take, human, &body, Default::default()) } else { result.take };
    ensure!(take.poses.iter().flat_map(|p| p.bones()).all(|b| b.at.is_finite() && b.turn.is_finite() && b.scale.is_finite()), "non-finite solved pose");
    let seed_report = measure_with_mass(&seed, human, &body);
    let solved_report = measure_with_mass(&take, human, &body);
    Ok(Solved { take, seed, seed_report, solved_report, plan, com_trajectory: result.com_trajectory, hand_misses: result.hand_misses })
}

pub(crate) fn motion(plan: &CompiledScore, human: &Human, seed: &Take) -> SpacetimePlan {
    let style = plan.style;
    let profile = SolveProfile {
        effort: style.effort,
        tension: style.tension,
        haste: style.haste,
        fatigue: style.fatigue,
        asymmetry: style.asymmetry,
        spine_lag: style.spine_lag,
        ..SolveProfile::default()
    };
    let frames = plan.frames.iter().enumerate().map(|(i, f)| frame_plan(f, human, &human.place(&seed.poses[i]), seed.touches[i])).collect();
    SpacetimePlan { fps: plan.fps, gravity: GRAVITY, profile, frames }
}
