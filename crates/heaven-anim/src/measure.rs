//! Numbers that say whether motion could be a person: feet that stand still, joints within their reach, no jump and nothing that only a
//! ghost could lift.

use glam::Vec3;

use crate::{
    human::{Human, LEFT, RIGHT},
    mass::{BodyMass, GRAVITY},
    repair::runs,
    take::{Take, Touch},
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Report {
    /// How far a sole that stands wanders from the middle of its place, in millimetres: in the middle of all contacts, and at worst.
    pub slide: [f32; 2],
    /// The second of the worst.
    pub slid: f32,
    /// The deepest any foot, knee or hand goes into the ground, in millimetres.
    pub below: f32,
    /// The most a joint is beyond its reach, in degrees, and which one.
    pub beyond: (f32, &'static str),
    /// The largest change of speed from one picture to the next at 30 a second, in centimetres, and where.
    pub jump: (f32, &'static str, f32),
    /// The force that has to pull at the hips because no ground gives it, in newtons: the median of all pictures, and the worst.
    /// Somebody who hangs still in the air needs the whole weight of the body. See [`crate::mass`].
    pub ghost_force: [f32; 2],
    /// The second of the worst.
    pub ghost_at: f32,
    /// The largest torque about the hips that no ground gives, in newton metres.
    pub ghost_torque: f32,
    /// The furthest that the point where the ground has to press lies outside what stands on it, in millimetres. 0 is in balance.
    pub zmp_out: f32,
}

impl std::fmt::Display for Report {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "feet slide {:.1} mm (worst {:.1} at {:.2} s), {:.0} mm in the ground", self.slide[0], self.slide[1], self.slid, self.below)?;
        match self.beyond {
            (much, joint) if much > 0.0 => write!(out, ", {joint} {much:.0} degrees too far")?,
            _ => write!(out, ", joints within reach")?,
        }
        write!(out, ", largest jolt {:.1} cm ({} at {:.2} s)", self.jump.0, self.jump.1, self.jump.2)?;
        write!(out, ", ghost force {:.0} N (worst {:.0} at {:.2} s)", self.ghost_force[0], self.ghost_force[1], self.ghost_at)?;
        write!(out, " and torque {:.0} Nm, {:.0} mm out of balance", self.ghost_torque, self.zmp_out)
    }
}

/// How far each joint goes for somebody who is not hurt, a little beyond what doctors write down.
const REACH: [(&str, f32); 6] = [("a knee", 160.0), ("an elbow", 158.0), ("a wrist", 95.0), ("a hip", 135.0), ("a neck", 95.0), ("an ankle", 75.0)];

/// Somebody of ordinary build. [`measure_with_mass`] takes any other.
#[must_use]
pub fn measure(take: &Take, human: &Human) -> Report {
    measure_with_mass(take, human, &BodyMass::standard(human))
}

#[must_use]
pub fn measure_with_mass(take: &Take, human: &Human, body: &BodyMass) -> Report {
    let mut out = Report::default();
    let posed: Vec<_> = take.poses.iter().map(|pose| human.place(pose)).collect();
    let mut slides = Vec::new();
    for side in [LEFT, RIGHT] {
        for what in [Touch::HEEL[side], Touch::BALL[side]] {
            let point =
                |frame: usize| if what == Touch::HEEL[side] { human.sole(&posed[frame], side)[0] } else { posed[frame].bone(human.ball[side]).at }.truncate();
            for (from, until) in runs(take.touches.iter().map(|touch| touch.has(what))) {
                let middle = (from..until).map(point).sum::<glam::Vec2>() / (until - from) as f32;
                slides.extend((from..until).map(|frame| (1000.0 * point(frame).distance(middle), frame)).max_by(|a, b| a.0.total_cmp(&b.0)));
            }
        }
    }
    slides.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let Some(last) = slides.last() {
        out.slide = [slides[slides.len() / 2].0, last.0];
        out.slid = last.1 as f32 / take.fps;
    }
    for posed in &posed {
        for side in [LEFT, RIGHT] {
            let low = human.sole(posed, side).iter().map(|at| at.z).fold(f32::MAX, f32::min);
            let low = low
                .min(posed.bone(human.leg[side].middle).at.z)
                .min(human.fingers[side].iter().flatten().map(|bone| posed.bone(*bone).at.z).fold(f32::MAX, f32::min));
            out.below = out.below.max(-1000.0 * low);
            let between = |bone: u16, on: u16| (human.turned(posed, on).conjugate() * human.turned(posed, bone)).to_axis_angle().1.to_degrees();
            let bends = [
                human.leg[side].bend(posed),
                human.arm[side].bend(posed),
                between(human.arm[side].end, human.arm[side].middle),
                between(human.leg[side].root, human.pelvis),
                between(human.head(), human.chest()),
                between(human.leg[side].end, human.leg[side].middle),
            ];
            for (bend, (joint, most)) in bends.into_iter().zip(REACH) {
                let bend = if bend > 180.0 { 360.0 - bend } else { bend };
                if bend - most > out.beyond.0 {
                    out.beyond = (bend - most, joint);
                }
            }
        }
    }
    let step = ((take.fps / 30.0).round() as usize).max(1);
    let joints = [
        ("the hips", human.pelvis),
        ("the head", human.head()),
        ("the left hand", human.arm[LEFT].end),
        ("the right hand", human.arm[RIGHT].end),
        ("the left foot", human.leg[LEFT].end),
        ("the right foot", human.leg[RIGHT].end),
        ("the left knee", human.leg[LEFT].middle),
        ("the right knee", human.leg[RIGHT].middle),
    ];
    for (name, bone) in joints {
        let at = |frame: usize| -> Vec3 { posed[frame].bone(bone).at };
        for frame in step..posed.len().saturating_sub(step) {
            let jolt = 100.0 * (at(frame + step) - 2.0 * at(frame) + at(frame - step)).length();
            if jolt > out.jump.0 {
                out.jump = (jolt, name, frame as f32 / take.fps);
            }
        }
    }
    let looked = take.touches.is_empty().then(|| {
        let mut copy = take.clone();
        crate::repair::find_touches(&mut copy, human);
        copy.touches
    });
    let touches = looked.as_ref().unwrap_or(&take.touches);
    let ghosts = body.inverse_dynamics_on_posed(human, &posed, touches, take.fps, GRAVITY).frames;
    let mut forces: Vec<(f32, usize)> = ghosts.iter().enumerate().map(|(frame, ghost)| (ghost.force.length(), frame)).collect();
    forces.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let Some(last) = forces.last() {
        out.ghost_force = [forces[forces.len() / 2].0, last.0];
        out.ghost_at = last.1 as f32 / take.fps;
    }
    out.ghost_torque = ghosts.iter().map(|ghost| ghost.torque.length()).fold(0.0, f32::max);
    out.zmp_out = 1000.0 * ghosts.iter().filter_map(|ghost| ghost.zmp).map(|zmp| zmp.outside).fold(0.0, f32::max);
    out
}
