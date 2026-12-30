//! The outside of somebody as she is dressed, so that the arms and hands of somebody else, who is thinner or has no coat on, stay out of her.
//!
//! [`Shell::of`] measures her at rest: rings around her trunk and her head, and a pill for each thigh. They go along with her bones. What
//! [`Shell::clear`] does is small and has no memory, so it is the same while somebody performs and when a recording plays.

use std::f32::consts::TAU;

use glam::{Quat, Vec2, Vec3};

use crate::{Human, LEFT, Pose, Posed, RIGHT};

/// Metres between two rings, and into how many ways each is measured.
const STEP: f32 = 0.03;
const WAYS: usize = 24;
/// Half of how thick an elbow, a lower arm, a wrist, a palm and the tip of a finger are, in metres. A sleeve gives way by what is missing.
const ELBOW: f32 = 0.04;
const ARM: f32 = 0.036;
const WRIST: f32 = 0.028;
const PALM: f32 = 0.016;
const TIP: f32 = 0.008;

#[derive(Clone, Debug, PartialEq)]
struct Ring {
    bone: u16,
    /// Its middle at rest.
    at: Vec3,
    /// How far she goes each way, from X around Z.
    far: [f32; WAYS],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shell {
    rings: Vec<Ring>,
    /// How thick each thigh is.
    thighs: [f32; 2],
}

/// How deep a point is in something, and which way is out.
type Deep = (f32, Vec3);

impl Shell {
    /// `points` are those of all that she has on and of her skin, at rest, each with the bone that it goes along with the most.
    pub fn of(human: &Human, points: impl IntoIterator<Item = (u16, Vec3)>) -> Self {
        let trunk: Vec<u16> = std::iter::once(human.pelvis).chain(human.spine.iter().copied()).collect();
        let (mut body, mut head, mut thighs) = (Vec::new(), Vec::new(), [Vec::new(), Vec::new()]);
        for (bone, at) in points {
            if trunk.contains(&bone) {
                body.push(at);
            } else if bone == human.head() {
                head.push(at);
            } else if let Some(side) = [LEFT, RIGHT].into_iter().find(|side| human.leg[*side].root == bone) {
                let [from, to, _] = human.leg[side].joints(&human.still);
                let share = (at - from).dot(to - from) / from.distance_squared(to);
                // Where the thigh is free of the hips.
                if (0.25..0.9).contains(&share) {
                    thighs[side].push(at.distance(from.lerp(to, share)));
                }
            }
        }
        let high = |bone: u16| human.still.bone(bone).at.z;
        // Each ring goes along with the bone that is below it.
        let carries = |z: f32| *trunk.iter().rev().find(|it| high(**it) <= z).unwrap_or(&human.pelvis);
        let mut rings = around(&body, &carries);
        rings.extend(around(&head, &|_| human.head()));
        let thick = |mut it: Vec<f32>| {
            it.sort_by(f32::total_cmp);
            it.get(it.len() * 9 / 10).copied().unwrap_or(0.0)
        };
        Self { rings, thighs: thighs.map(thick) }
    }

    pub fn is_empty(&self) -> bool {
        self.rings.is_empty()
    }

    /// The ring that a point is beside, with the turn of that one and the point against its middle.
    fn beside(&self, human: &Human, posed: &Posed, at: Vec3) -> Option<(&Ring, Quat, Vec3)> {
        // The rings of her head and of her hips do not know of each other, so the nearest one says it.
        let all = self.rings.iter().map(|ring| {
            let turn = human.turned(posed, ring.bone);
            let middle = posed.bone(ring.bone).at + turn * (ring.at - human.still.bone(ring.bone).at);
            (ring, turn, turn.conjugate() * (at - middle))
        });
        all.filter(|it| it.2.z.abs() <= STEP).min_by(|a, b| a.2.z.abs().total_cmp(&b.2.z.abs()))
    }

    /// How deep a point with this much around it is in her, where it is the deepest. `leans` is where the hand of that arm is: before her or
    /// behind her, on her own axes, and nothing for a hand at her side.
    fn deep(&self, human: &Human, posed: &Posed, at: Vec3, thick: f32, leans: Vec2) -> Option<Deep> {
        let ring = self.beside(human, posed, at).map(|(ring, turn, local)| {
            let flat = local.truncate();
            let way = (flat.normalize_or(Vec2::NEG_Y) * 0.35 + leans).normalize_or(Vec2::NEG_Y);
            // Along that way until it is out.
            let mut goes = 0.0;
            for _ in 0..12 {
                let there = flat + way * goes;
                let missing = ring.far(there.normalize_or(way)) + thick - there.length();
                if missing <= 0.0 {
                    break;
                }
                goes += missing.max(0.002);
            }
            (goes, turn * way.extend(0.0))
        });
        let thighs = [LEFT, RIGHT].into_iter().filter(|side| self.thighs[*side] > 0.0).map(|side| {
            let [from, to, _] = human.leg[side].joints(posed);
            let share = ((at - from).dot(to - from) / from.distance_squared(to)).clamp(0.2, 1.0);
            let off = at - from.lerp(to, share);
            (self.thighs[side] + thick - off.length(), off.normalize_or(Vec3::NEG_Y))
        });
        ring.into_iter().chain(thighs).filter(|it| it.0 > 0.0).max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// An arm that lies across her goes out to the front with its hand, or to the back, and not around her side.
    fn leans(&self, human: &Human, posed: &Posed, side: usize) -> Vec2 {
        let hand = human.fingers[side][2].first().map_or(posed.bone(human.arm[side].end).at, |it| posed.bone(*it).at);
        let Some((ring, _, local)) = self.beside(human, posed, hand) else { return Vec2::ZERO };
        let wide = ring.far(Vec2::new(local.x, 0.0).normalize_or(Vec2::X)).max(0.01);
        let across = 1.0 - ((local.x.abs() / wide - 0.75) / 0.4).clamp(0.0, 1.0);
        Vec2::Y * if local.y > 0.03 { across } else { -across }
    }

    /// Brings both arms out of her. A hand that lay on somebody's belly lies on hers.
    pub fn clear(&self, human: &Human, pose: &mut Pose, posed: &mut Posed) {
        if self.is_empty() {
            return;
        }
        for side in [LEFT, RIGHT] {
            let limb = human.arm[side];
            let leans = self.leans(human, posed, side);
            for _ in 0..6 {
                let [shoulder, elbow, wrist] = limb.joints(posed);
                if let Some((deep, out)) = self.deep(human, posed, elbow, ELBOW, Vec2::ZERO).filter(|it| it.0 > 1e-3) {
                    let turn = Quat::from_rotation_arc((elbow - shoulder).normalize_or(Vec3::NEG_Z), (elbow + out * deep - shoulder).normalize_or(Vec3::NEG_Z));
                    let hand = posed.bone(limb.end).turn;
                    human.stand(pose, posed, limb.root, turn * posed.bone(limb.root).turn);
                    pose.place(&human.skeleton, posed);
                    human.stand(pose, posed, limb.end, hand);
                    pose.place(&human.skeleton, posed);
                    continue;
                }
                let tips = human.fingers[side].iter().filter_map(|it| it.last()).map(|bone| (posed.bone(*bone).at, TIP, 1.0));
                let knuckles = human.fingers[side].iter().filter_map(|it| it.iter().rev().nth(2)).map(|bone| (posed.bone(*bone).at, PALM, 1.0));
                // The nearer to the elbow, the further the wrist has to go to bring a point out.
                let arm = [(0.35, ARM), (0.7, ARM), (1.0, WRIST)].map(|(share, thick)| (elbow.lerp(wrist, share), thick, share.max(0.5)));
                let deepest = arm
                    .into_iter()
                    .chain(knuckles)
                    .chain(tips)
                    .filter_map(|(at, thick, share)| self.deep(human, posed, at, thick, leans).map(|(deep, out)| (deep, out / share)))
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                let Some((deep, out)) = deepest.filter(|it| it.0 > 1e-3) else { break };
                let turn = posed.bone(limb.end).turn;
                limb.reach(&human.skeleton, pose, posed, wrist + out * deep, turn);
            }
        }
    }
}

impl Ring {
    fn far(&self, way: Vec2) -> f32 {
        let at = way.y.atan2(way.x).rem_euclid(TAU) / TAU * WAYS as f32;
        let (from, share) = (at.floor(), at.fract());
        let from = from as usize % WAYS;
        self.far[from] + (self.far[(from + 1) % WAYS] - self.far[from]) * share
    }
}

fn around(points: &[Vec3], bone: &dyn Fn(f32) -> u16) -> Vec<Ring> {
    let (low, high) = points.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), it| (low.min(it.z), high.max(it.z)));
    if points.is_empty() {
        return Vec::new();
    }
    let count = ((high - low) / STEP).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let z = low + (index as f32 + 0.5) * STEP;
        let near: Vec<Vec2> = points.iter().filter(|it| (it.z - z).abs() <= STEP * 0.75).map(|it| it.truncate()).collect();
        if near.len() < 8 {
            continue;
        }
        let (min, max) = near.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(min, max), it| (min.min(*it), max.max(*it)));
        let middle = (min + max) / 2.0;
        let mut far = [0.0_f32; WAYS];
        for at in near {
            let off = at - middle;
            let way = (off.y.atan2(off.x).rem_euclid(TAU) / TAU * WAYS as f32).round() as usize % WAYS;
            far[way] = far[way].max(off.length());
        }
        // A way in which nothing was goes by those beside it.
        for way in 0..WAYS {
            if far[way] == 0.0 {
                let find = |by: usize| (1..WAYS).map(|it| (it, far[(way + it * by) % WAYS])).find(|it| it.1 > 0.0);
                if let (Some((ahead, a)), Some((back, b))) = (find(1), find(WAYS - 1)) {
                    far[way] = (a * back as f32 + b * ahead as f32) / (ahead + back) as f32;
                }
            }
        }
        out.push(Ring { bone: bone(z), at: middle.extend(z), far });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AHEAD, mannequin};

    /// A trunk that is 0.36 m wide and 0.3 m deep and sticks out more in front, with thighs and a head.
    fn dressed(human: &Human) -> Shell {
        let high = |bone: u16| human.still.bone(bone).at;
        let (low, top) = (high(human.pelvis).z - 0.12, high(human.chest()).z + 0.12);
        let mut points = Vec::new();
        for step in 0..60 {
            for way in 0..90 {
                let (sin, cos) = (way as f32 / 90.0 * TAU).sin_cos();
                let z = low + (top - low) * step as f32 / 59.0;
                points.push((human.pelvis, Vec3::new(cos * 0.18, high(human.pelvis).y - 0.03 + sin * 0.15, z)));
                points.push((human.head(), high(human.head()) + Vec3::new(cos * 0.08, sin * 0.1, step as f32 / 59.0 * 0.2)));
                for leg in human.leg {
                    let [from, to, _] = leg.joints(&human.still);
                    points.push((leg.root, from.lerp(to, step as f32 / 59.0) + Vec3::new(cos, sin, 0.0) * 0.09));
                }
            }
        }
        Shell::of(human, points)
    }

    fn deepest(shell: &Shell, human: &Human, posed: &Posed, side: usize) -> f32 {
        let [_, elbow, wrist] = human.arm[side].joints(posed);
        let points = (0..=4).map(|it| elbow.lerp(wrist, it as f32 / 4.0)).chain(human.fingers[side].iter().flatten().map(|it| posed.bone(*it).at));
        points.filter_map(|at| shell.deep(human, posed, at, 0.0, Vec2::ZERO)).map(|it| it.0).fold(0.0, f32::max)
    }

    #[test]
    fn hands_and_arms_come_out_of_her_the_near_way() {
        for human in [mannequin::human(), mannequin::human_turned(mannequin::odd)] {
            let shell = dressed(&human);
            let belly = human.still.bone(human.spine[1]).at;
            // On a belly that is thinner than hers, at the side of a hip, before a cheek and on a thigh.
            let goals = [
                belly + AHEAD * 0.05 + Vec3::X * 0.02,
                belly + Vec3::X * 0.12 - Vec3::Z * 0.1,
                human.still.bone(human.head()).at + AHEAD * 0.06 + Vec3::Z * 0.08,
            ];
            for (index, goal) in goals.into_iter().enumerate() {
                for turn in [Quat::IDENTITY, Quat::from_rotation_z(0.8) * Quat::from_rotation_x(0.3)] {
                    let mut pose = human.skeleton.rest();
                    let mut posed = human.place(&pose);
                    let (hand, limb) = (posed.bone(human.arm[LEFT].end).turn, human.arm[LEFT]);
                    limb.reach(&human.skeleton, &mut pose, &mut posed, goal, hand);
                    let root = pose.bone(human.root);
                    root.turn = turn * root.turn;
                    pose.place(&human.skeleton, &mut posed);
                    let (was, before) = (deepest(&shell, &human, &posed, LEFT), posed.bone(limb.end).at);
                    assert!(was > 0.02, "goal {index} is in her: {was}");
                    let right = posed.bone(human.arm[RIGHT].end).at;
                    shell.clear(&human, &mut pose, &mut posed);
                    let after = deepest(&shell, &human, &posed, LEFT);
                    assert!(after < 0.006, "goal {index}: still {after} m in her");
                    assert!(posed.bone(limb.end).at.distance(before) < was * 3.0 + 0.09, "goal {index}: no further than it has to");
                    if index == 0 {
                        let out = turn.conjugate() * (posed.bone(limb.end).at - before);
                        assert!(out.dot(AHEAD) > out.x.abs(), "a hand on a belly comes out before it: {out}");
                    }
                    assert!(posed.bone(human.arm[RIGHT].end).at.distance(right) < 0.05, "the other arm hangs beside her");
                }
            }
        }
    }

    #[test]
    fn who_is_nowhere_in_herself_stays_as_she_is() {
        let human = mannequin::human();
        let shell = dressed(&human);
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        for side in [LEFT, RIGHT] {
            let (at, turn) = (posed.bone(human.arm[side].root).at, posed.bone(human.arm[side].end).turn);
            let out = if side == LEFT { Vec3::X } else { -Vec3::X };
            human.arm[side].reach(&human.skeleton, &mut pose, &mut posed, at + (out + AHEAD) * 0.35, turn);
        }
        let before = pose.clone();
        shell.clear(&human, &mut pose, &mut posed);
        assert_eq!(pose, before);
        Shell::default().clear(&human, &mut pose, &mut posed);
        assert_eq!(pose, before);
    }
}
