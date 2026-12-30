//! The outside of somebody as she is dressed, so that the arms and hands of somebody else, who is thinner or has no coat on, stay out of her.
//!
//! [`Shell::of`] measures her at rest: rings around her trunk and her head, and a pill for each thigh. They go along with her bones. What
//! [`Shell::clear`] does is small and has no memory, so it is the same while somebody performs and when a recording plays.

use std::f32::consts::TAU;

use glam::{Mat3, Quat, Vec2, Vec3};

use crate::{Human, LEFT, Pose, Posed, RIGHT, grasp};

/// Metres between two rings, and into how many ways each is measured.
const STEP: f32 = 0.03;
const WAYS: usize = 24;
/// How near the middle of an elbow, a lower arm, a wrist, a palm and the tip of a finger come to her, in metres. Sleeves and a coat give way
/// where an arm lies on them, so for an arm it is less than half of how thick it is. A hand would not get to where it lies otherwise.
const ELBOW: f32 = 0.02;
const ARM: f32 = 0.015;
const WRIST: f32 = 0.012;
pub(crate) const PALM: f32 = 0.016;
pub(crate) const TIP: f32 = 0.008;
/// Radians that a hand turns at most to stay on her with its fingers when its wrist goes aside.
const KEEPS: f32 = 0.7;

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
    /// Her head, with what she has on it.
    head: Option<Round>,
}

/// So many ways from the middle of a head.
const SIDES: usize = 160;

#[derive(Clone, Debug, PartialEq)]
struct Round {
    /// The middle at rest.
    at: Vec3,
    /// How far it goes each of [`side`].
    far: [f32; SIDES],
    /// The furthest of those.
    most: f32,
}

/// Ways that are spread evenly over a ball.
fn side(index: usize) -> Vec3 {
    let high = 1.0 - (index as f32 + 0.5) * 2.0 / SIDES as f32;
    let around = index as f32 * 2.399_963;
    let wide = (1.0 - high * high).sqrt();
    Vec3::new(around.cos() * wide, around.sin() * wide, high)
}

impl Round {
    fn of(points: &[Vec3]) -> Option<Self> {
        if points.len() < 20 {
            return None;
        }
        // A bobble or a peak does not move the middle.
        let half = |axis: usize| {
            let mut all: Vec<f32> = points.iter().map(|it| it[axis]).collect();
            all.sort_by(f32::total_cmp);
            (all[all.len() / 20] + all[all.len() - 1 - all.len() / 20]) / 2.0
        };
        let at = Vec3::new(half(0), half(1), half(2));
        let mut far = [0.0_f32; SIDES];
        for point in points {
            let off = *point - at;
            let long = off.length();
            for (index, far) in far.iter_mut().enumerate() {
                if side(index).dot(off) > 0.98 * long {
                    *far = far.max(long);
                }
            }
        }
        // Nothing is there where her neck is.
        let least = far.iter().copied().filter(|it| *it > 0.0).fold(f32::INFINITY, f32::min);
        if !least.is_finite() {
            return None;
        }
        Some(Self { at, far: far.map(|it| if it > 0.0 { it } else { least }), most: far.into_iter().fold(0.0, f32::max) })
    }

    fn far(&self, way: Vec3) -> f32 {
        let (sum, total) = self.far.iter().enumerate().fold((0.0, 0.0), |(sum, total), (index, far)| {
            let weight = ((side(index).dot(way) - 1.0) * 75.0).exp();
            (sum + far * weight, total + weight)
        });
        sum / total
    }
}

/// Where on somebody a point of a hand is: which way from the middle, as if that body were round, and how far it is off the skin, in metres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    /// How high on the trunk, from 0 at the hips to 1 at the shoulders, the way to the left and ahead, and how far off.
    pub trunk: Option<(f32, Vec2, f32)>,
    /// The way from the middle of the head, on the axes of a head at rest, and how far off.
    pub head: Option<(Vec3, f32)>,
}

/// Where a lower arm is looked at, from the elbow to the wrist.
pub(crate) const SHARES: [f32; 4] = [0.0, 0.35, 0.7, 1.0];

/// How a hand and its arm are against somebody.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rests {
    /// Where the middle of its knuckles is.
    pub palm: Spot,
    /// Where the tips of its fingers are, and how sure that is.
    pub tips: Option<(Spot, f32)>,
    /// Which way each of [`SHARES`] of the lower arm is from each thigh, as [`along`] has it, and how far off.
    pub thighs: [[Option<(Vec3, f32)>; 2]; SHARES.len()],
}

/// The axes of a thigh: X along it and Y to her left.
pub(crate) fn along(from: Vec3, to: Vec3, left: Vec3) -> Option<Quat> {
    let x = (to - from).try_normalize()?;
    let z = x.cross(left).try_normalize()?;
    Some(Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z)))
}

/// The ways out of her for an arm: out of her trunk or her head on her own axes at rest, and out of each thigh on those of [`along`].
#[derive(Clone, Copy, Default)]
struct Leans {
    body: Vec3,
    thighs: [Vec3; 2],
    /// Not out of her head. Hands on it bring the lower arms close beside it, and would go up for those.
    beside: bool,
}

impl Rests {
    /// How much this hand lies on somebody, or its arm on a thigh.
    pub(crate) fn touches(&self) -> f32 {
        let thighs = self.thighs.iter().flatten().flatten().map(|it| touches(it.1)).fold(0.0, f32::max);
        touches(self.palm.off()).max(self.tips.map_or(0.0, |(tips, sure)| touches(tips.off()) * sure)).max(thighs)
    }

    /// For the palm, and for the fingers, which come out the way of the hand where they go on past her.
    fn hand(&self) -> [Leans; 2] {
        let palm = self.palm.leans();
        let ends = self.tips.map_or(palm, |(tips, sure)| palm.lerp(tips.leans(), sure));
        [palm, ends].map(|it| self.leans(it, SHARES.len() - 1))
    }

    /// For one of [`SHARES`]. The hand goes with the last one.
    fn leans(&self, body: Vec3, share: usize) -> Leans {
        Leans { beside: share + 1 < SHARES.len(), body, thighs: self.thighs[share].map(|it| it.map_or(Vec3::ZERO, |(way, off)| way * belongs(off))) }
    }
}

/// Above the shoulders and below the hips there is no trunk to lie on.
fn fits(high: f32) -> f32 {
    ((high + 0.3) / 0.15).clamp(0.0, 1.0) * ((1.12 - high) / 0.15).clamp(0.0, 1.0)
}

/// How much a hand so far off somebody belongs to that spot.
pub(crate) fn belongs(off: f32) -> f32 {
    let far = ((off - 0.03) / 0.16).clamp(0.0, 1.0);
    1.0 - far * far * (3.0 - 2.0 * far)
}

/// How much a point that is so far off lies on him, and not only beside him.
fn touches(off: f32) -> f32 {
    let far = ((off - 0.015) / 0.05).clamp(0.0, 1.0);
    1.0 - far * far * (3.0 - 2.0 * far)
}

/// How far a point is off her that was so far off whoever performs. How thick he is nobody measured, so a hand that nearly touches him does.
fn settles(off: f32) -> f32 {
    off * off / (off + 0.05)
}

impl Spot {
    /// How far off her it is, where that is the least.
    pub(crate) fn off(&self) -> f32 {
        let trunk = self.trunk.filter(|it| fits(it.0) > 0.0).map(|it| it.2);
        trunk.into_iter().chain(self.head.map(|it| it.1)).fold(1.0, f32::min)
    }

    /// The way out of her for an arm whose hand is there, on her own axes at rest, and nothing for one that is nowhere near.
    fn leans(&self) -> Vec3 {
        let trunk = self.trunk.map_or(Vec3::ZERO, |(high, way, off)| Vec3::new(way.x, -way.y, 0.0) * belongs(off) * fits(high));
        let head = self.head.map_or(Vec3::ZERO, |(way, off)| way * belongs(off));
        if head.length() > trunk.length() { head } else { trunk }
    }
}

/// How deep a point is in something, and which way is out.
type Deep = (f32, Vec3);

impl Shell {
    /// `points` are those of all that she has on and of her skin, at rest, each with the bone that it goes along with the most.
    pub fn of(human: &Human, points: impl IntoIterator<Item = (u16, Vec3)>) -> Self {
        let trunk: Vec<u16> = std::iter::once(human.pelvis).chain(human.spine.iter().copied()).collect();
        let (mut body, mut head, mut thighs) = (Vec::new(), Vec::new(), [Vec::new(), Vec::new()]);
        for (bone, at) in points.into_iter().filter(|it| it.1.is_finite()) {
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
        let rings = around(&body, &carries);
        let thick = |mut it: Vec<f32>| {
            it.sort_by(f32::total_cmp);
            it.get(it.len() * 9 / 10).copied().unwrap_or(0.0)
        };
        Self { rings, thighs: thighs.map(thick), head: Round::of(&head) }
    }

    pub fn is_empty(&self) -> bool {
        self.rings.is_empty() && self.head.is_none()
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

    /// How deep a point with this much around it is in her, where it is the deepest. `leans` has the ways out for that arm.
    fn deep(&self, human: &Human, posed: &Posed, at: Vec3, thick: f32, leans: Leans) -> Option<Deep> {
        let Leans { body: leans, thighs: ways, beside } = leans;
        let ring = self.beside(human, posed, at).map(|(ring, turn, local)| {
            let flat = local.truncate();
            let way = (flat.normalize_or(Vec2::NEG_Y) * (1.1 - leans.truncate().length()).max(0.1) + leans.truncate()).normalize_or(Vec2::NEG_Y);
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
        let left = human.leg.map(|it| posed.bone(it.root).at);
        let thighs = [LEFT, RIGHT].into_iter().filter(|side| self.thighs[*side] > 0.0).map(|side| {
            let [from, to, _] = human.leg[side].joints(posed);
            let share = ((at - from).dot(to - from) / from.distance_squared(to)).clamp(0.2, 1.0);
            let off = at - from.lerp(to, share);
            // On the side of it where that arm was on whoever performs, also when hers is just past the middle.
            // Before her knee it goes beside it, and only beyond it ahead of it, or something that lies on a thigh would glide off.
            let leans = along(from, to, left[LEFT] - left[RIGHT]).map_or(Vec3::ZERO, |it| it * if share < 1.0 { ways[side].with_x(0.0) } else { ways[side] });
            let way = (off.normalize_or(Vec3::NEG_Y) * (1.1 - leans.length()).max(0.1) + leans).normalize_or(Vec3::NEG_Y);
            let (wide, goes) = (self.thighs[side] + thick, way.dot(off));
            let room = wide * wide - off.length_squared();
            (if room > 0.0 { (goes * goes + room).sqrt() - goes } else { 0.0 }, way)
        });
        let head = self.head.as_ref().filter(|_| !beside).and_then(|head| {
            let turn = human.turned(posed, human.head());
            let local = turn.conjugate() * (at - self.head_at(human, posed, head.at));
            if local.length() > head.most + thick {
                return None;
            }
            let way = (local.normalize_or(Vec3::NEG_Y) * (1.1 - leans.length()).max(0.1) + leans).normalize_or(Vec3::NEG_Y);
            let mut goes = 0.0;
            for _ in 0..12 {
                let there = local + way * goes;
                let missing = head.far(there.normalize_or(way)) + thick - there.length();
                if missing <= 0.0 {
                    break;
                }
                goes += missing.max(0.002);
            }
            Some((goes, turn * way))
        });
        ring.into_iter().chain(thighs).chain(head).filter(|it| it.0 > 0.0).max_by(|a, b| a.0.total_cmp(&b.0))
    }

    fn head_at(&self, human: &Human, posed: &Posed, middle: Vec3) -> Vec3 {
        let bone = human.head();
        posed.bone(bone).at + human.turned(posed, bone) * (middle - human.still.bone(bone).at)
    }

    /// Where a point of a hand that is this thick has to be to lie on the same spot of her, and how much it belongs there.
    /// `from` is where that point is now. One that is only beside her stays as high as her own arm has it, and only goes as far off her as his.
    pub(crate) fn find(&self, human: &Human, posed: &Posed, spot: &Spot, thick: f32, from: Vec3) -> Option<(Vec3, f32)> {
        let slides = |to: Vec3, out: Vec3, off: f32| (from + out * (to - from).dot(out)).lerp(to, touches(off));
        let trunk = spot.trunk.and_then(|(high, way, off)| {
            let shoulders = (posed.bone(human.arm[LEFT].root).at + posed.bone(human.arm[RIGHT].root).at) / 2.0;
            let (ring, turn, local) = self.beside(human, posed, human.hips(posed).lerp(shoulders, high))?;
            let middle = human.hips(posed).lerp(shoulders, high) - turn * local.truncate().extend(0.0);
            // As wide and as deep as she is there, and exactly on her.
            let (wide, deep) = (ring.far(Vec2::X * way.x.signum()), ring.far(Vec2::NEG_Y * way.y.signum()));
            let out = Vec2::new(way.x * wide, -way.y * deep).normalize_or(Vec2::NEG_Y);
            let to = middle + turn * (out * (ring.far(out) + thick + settles(off))).extend(0.0);
            Some((slides(to, turn * out.extend(0.0), off), belongs(off) * fits(high)))
        });
        let head = spot.head.zip(self.head.as_ref()).map(|((way, off), head)| {
            let out = human.turned(posed, human.head()) * way;
            (slides(self.head_at(human, posed, head.at) + out * (head.far(way) + thick + settles(off)), out, off), belongs(off))
        });
        match (trunk, head) {
            (Some(a), Some(b)) if a.1 + b.1 > 1e-4 => Some(((a.0 * a.1 + b.0 * b.1) / (a.1 + b.1), a.1.max(b.1))),
            (a, b) => a.or(b),
        }
        .filter(|it| it.1 > 1e-4)
    }

    /// Brings both arms out of her. A hand that lay on somebody's belly lies on hers.
    pub fn clear(&self, human: &Human, pose: &mut Pose, posed: &mut Posed, rests: &[Rests; 2]) {
        for side in [LEFT, RIGHT] {
            let tips = on_chest(human, posed, side);
            self.aside(human, pose, posed, side, &rests[side]).apply(human, pose, posed, side);
            let hand = self.keeps(human, pose, posed, side, &rests[side], tips);
            Aside { hand, ..Aside::default() }.apply(human, pose, posed, side);
            for finger in 0..5 {
                for _ in 0..2 {
                    let turn = self.finger(human, posed, side, finger, &rests[side]);
                    turn_finger(human, pose, posed, side, finger, turn);
                }
            }
        }
    }

    /// The rings where they are in a pose, for whoever asks a lot about it.
    fn stand(&self, human: &Human, posed: &Posed) -> Vec<(Vec3, Quat, &Ring)> {
        self.rings
            .iter()
            .map(|ring| {
                let turn = human.turned(posed, ring.bone);
                (posed.bone(ring.bone).at + turn * (ring.at - human.still.bone(ring.bone).at), turn.conjugate(), ring)
            })
            .collect()
    }

    /// What it costs to turn an elbow by each of [`turns`] around the line from the shoulder to the wrist, by how deep that arm is in her then.
    pub(crate) fn costs(&self, human: &Human, posed: &Posed, side: usize) -> [f32; TURNS] {
        let rings = self.stand(human, posed);
        let thighs = [LEFT, RIGHT].map(|side| human.leg[side].joints(posed));
        let deep = |at: Vec3, thick: f32| {
            let beside = rings.iter().map(|(middle, back, ring)| (*ring, *back * (at - *middle))).filter(|it| it.1.z.abs() <= STEP);
            let nearest = beside.min_by(|a, b| a.1.z.abs().total_cmp(&b.1.z.abs()));
            let ring = nearest.map_or(0.0, |(ring, local)| ring.far(local.truncate().normalize_or(Vec2::NEG_Y)) + thick - local.truncate().length());
            let leg = |side: usize| {
                let [from, to, _] = thighs[side];
                let share = ((at - from).dot(to - from) / from.distance_squared(to)).clamp(0.2, 1.0);
                if self.thighs[side] > 0.0 { self.thighs[side] + thick - at.distance(from.lerp(to, share)) } else { 0.0 }
            };
            ring.max(leg(LEFT)).max(leg(RIGHT)).max(0.0)
        };
        let [shoulder, elbow, wrist] = human.arm[side].joints(posed);
        let line = (wrist - shoulder).normalize_or(Vec3::NEG_Z);
        std::array::from_fn(|index| {
            let turn = turns(index);
            let elbow = shoulder + Quat::from_axis_angle(line, turn) * (elbow - shoulder);
            let points = [(shoulder.lerp(elbow, 0.75), ELBOW), (elbow, ELBOW), (elbow.lerp(wrist, 0.35), ARM), (elbow.lerp(wrist, 0.7), ARM)];
            let inside: f32 = points.into_iter().map(|(at, thick)| (deep(at, thick) / 0.01).powi(2)).sum();
            inside + (turn / LEAVES).powi(2)
        })
    }

    /// How far a wrist has to go to bring what is the deepest in her of its arm and its hand out, on the axes of her chest. `rests` is how that
    /// arm is on whoever performs, which says the way.
    pub(crate) fn push(&self, human: &Human, posed: &Posed, side: usize, rests: &Rests) -> Vec3 {
        let [_, elbow, wrist] = human.arm[side].joints(posed);
        let [way, last] = rests.hand();
        // The hand as a whole. A finger that is deeper than the others gets out of her on its own, see `finger`, and does not lift the hand.
        let hand = [(knuckles(human, posed, side), PALM, 1.0, way), (ends(human, posed, side), TIP, 1.0, last)];
        // But no knuckle of it, which has no way out of its own.
        let roots = human.fingers[side][1..].iter().filter_map(|it| it.iter().rev().nth(2)).map(|it| (posed.bone(*it).at, 0.0, 1.0, way));
        // The nearer to the elbow, the further the wrist has to go to bring a point out. An arm that is too short to go around her comes out where
        // the elbow is, and its hand less far around.
        let arm = [(ELBOW, 0.5), (ARM, 0.65), (ARM, 0.7), (WRIST, 1.0)].into_iter().enumerate().map(|(index, (thick, share))| {
            let body = if index < 2 { Vec3::ZERO } else { way.body };
            (elbow.lerp(wrist, SHARES[index]), thick, share, rests.leans(body, index))
        });
        let deepest = arm
            .chain(hand)
            .chain(roots)
            .filter_map(|(at, thick, share, way)| self.deep(human, posed, at, thick, way).map(|(deep, out)| (deep, out / share)))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        deepest.filter(|it| it.0 > 1e-3).map_or(Vec3::ZERO, |(deep, out)| human.turned(posed, human.chest()).conjugate() * out * deep)
    }

    /// The same push for an arm that hangs or swings beside her: it goes aside from the shoulder and stays as bent as it was, with its wrist so
    /// `far` from there. A hand that lies on her goes where it has to, and the arm bends or stretches for it.
    pub(crate) fn swings(&self, human: &Human, posed: &Posed, side: usize, rests: &Rests, far: f32, push: Vec3) -> Vec3 {
        if push == Vec3::ZERO {
            return push;
        }
        let [shoulder, _, wrist] = human.arm[side].joints(posed);
        let from = human.turned(posed, human.chest()).conjugate() * (wrist - shoulder);
        let to = from + push;
        let back = to * (far / to.length().max(0.05) - 1.0);
        // But never back into what it has to get out of, such as a hand that hangs straight down on a thigh.
        let way = push.normalize_or_zero();
        push + (back - way * back.dot(way).min(0.0)) * (1.0 - rests.touches())
    }

    /// How far a finger has to turn at its root to come out of her, as an axis with an angle on the axes of the hand.
    pub(crate) fn finger(&self, human: &Human, posed: &Posed, side: usize, finger: usize, rests: &Rests) -> Vec3 {
        let Some([root, middle, last]) = human.fingers[side][finger].last_chunk().copied() else { return Vec3::ZERO };
        let (from, [_, ends]) = (posed.bone(root).at, rests.hand());
        let points = [posed.bone(middle).at, posed.bone(last).at, grasp::tips(human, posed, side)[finger]];
        let deepest =
            points.into_iter().filter_map(|at| self.deep(human, posed, at, TIP, ends).map(|it| (at - from, it))).max_by(|a, b| a.1.0.total_cmp(&b.1.0));
        deepest.filter(|it| it.1.0 > 1e-3).map_or(Vec3::ZERO, |(arm, (deep, out))| {
            let across = arm.cross(out);
            let turn = across.normalize_or_zero() * (deep / across.length().max(0.02)).min(0.5);
            human.turned(posed, human.arm[side].end).conjugate() * turn
        })
    }

    /// How a hand turns whose wrist had to go aside, so that the fingers that touched her still do. `tips` is where those were, on the axes of
    /// her chest, and so is what comes out.
    pub(crate) fn keeps(&self, human: &Human, pose: &Pose, posed: &Posed, side: usize, rests: &Rests, tips: Vec3) -> Vec3 {
        let Some((spot, sure)) = rests.tips else { return Vec3::ZERO };
        let back = human.turned(posed, human.chest()).conjugate();
        let wrist = posed.bone(human.arm[side].end).at;
        let (now, wanted) = (back * (ends(human, posed, side) - wrist), tips - back * (wrist - posed.bone(human.chest()).at));
        let Some((now, wanted)) = now.try_normalize().zip(wanted.try_normalize()) else { return Vec3::ZERO };
        let turn = Quat::from_rotation_arc(now, wanted).to_scaled_axis().clamp_length_max(KEEPS) * sure * (-spot.off() / 0.04).exp();
        // As far as nothing of the hand gets into her by it.
        let before = self.push(human, posed, side, rests).length();
        let fits = [1.0, 0.75, 0.5, 0.25].into_iter().map(|share| turn * share).find(|hand| {
            let (mut pose, mut posed) = (pose.clone(), posed.clone());
            Aside { hand: *hand, ..Aside::default() }.apply(human, &mut pose, &mut posed, side);
            self.push(human, &posed, side, rests).length() < before + 0.004
        });
        fits.unwrap_or_default()
    }

    /// How an arm of this one moment goes out of her.
    fn aside(&self, human: &Human, pose: &Pose, posed: &Posed, side: usize, rests: &Rests) -> Aside {
        let mut out = Aside::default();
        if self.is_empty() {
            return out;
        }
        let [shoulder, _, wrist] = human.arm[side].joints(posed);
        let from = human.turned(posed, human.chest()).conjugate() * (wrist - shoulder);
        for _ in 0..4 {
            let (mut pose, mut posed) = (pose.clone(), posed.clone());
            Aside { elbow: 0.0, ..out }.apply(human, &mut pose, &mut posed, side);
            // All of the good ways together and not the best one, so that it never leaps from one to another.
            let costs = self.costs(human, &posed, side);
            let least = costs.iter().copied().fold(f32::INFINITY, f32::min);
            let weights = costs.map(|it| (least - it).exp());
            out.elbow = weights.iter().enumerate().map(|(index, it)| turns(index) * it).sum::<f32>() / weights.iter().sum::<f32>();
            Aside { elbow: out.elbow, ..Aside::default() }.apply(human, &mut pose, &mut posed, side);
            let push = self.swings(human, &posed, side, rests, from.length(), self.push(human, &posed, side, rests));
            if push == Vec3::ZERO {
                break;
            }
            out.wrist = reached(human, side, from, out.wrist + push);
        }
        out
    }
}

/// The middle of the tips of the three longest fingers.
pub(crate) fn ends(human: &Human, posed: &Posed, side: usize) -> Vec3 {
    grasp::tips(human, posed, side)[1..4].iter().sum::<Vec3>() / 3.0
}

/// The same on the axes of her chest.
pub(crate) fn on_chest(human: &Human, posed: &Posed, side: usize) -> Vec3 {
    human.turned(posed, human.chest()).conjugate() * (ends(human, posed, side) - posed.bone(human.chest()).at)
}

/// The middle of the knuckles of the index finger and the little one.
pub(crate) fn knuckles(human: &Human, posed: &Posed, side: usize) -> Vec3 {
    let root = |finger: usize| human.fingers[side][finger].iter().rev().nth(2).map(|it| posed.bone(*it).at);
    root(1).zip(root(4)).map_or(posed.bone(human.arm[side].end).at, |(index, pinky)| (index + pinky) / 2.0)
}

/// Turns a finger at its root as [`Shell::finger`] says.
pub(crate) fn turn_finger(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, finger: usize, turn: Vec3) {
    if let Some([root, ..]) = human.fingers[side][finger].last_chunk::<3>().copied().filter(|_| turn.length() > 1e-4) {
        let turn = Quat::from_scaled_axis(human.turned(posed, human.arm[side].end) * turn);
        human.stand(pose, posed, root, turn * posed.bone(root).turn);
        pose.place(&human.skeleton, posed);
    }
}

/// How much of its length an arm stretches at most to get out of her.
const STRETCHES: f32 = 0.96;

/// A wrist that is so far `from` its shoulder goes no further `aside` than her arm is long. One that is asked for more only gets straight, and
/// nothing takes it around her any more.
pub(crate) fn reached(human: &Human, side: usize, from: Vec3, aside: Vec3) -> Vec3 {
    (from + aside).clamp_length_max((human.arm[side].length(&human.still) * STRETCHES).max(from.length())) - from
}

/// By how many radians an elbow turns as easily as it goes a centimetre into her. One that leans on a knee stays on it, and does not swing off.
const LEAVES: f32 = 0.2;

/// So many ways in which an elbow can turn, and by how many radians each is.
pub(crate) const TURNS: usize = 33;
pub(crate) fn turns(index: usize) -> f32 {
    (index as f32 - (TURNS / 2) as f32) * 0.125
}

/// How an arm goes aside: where its wrist goes and by how much its hand turns around which axis, both on the axes of her chest, and by how many
/// radians its elbow goes around the line from the shoulder to the wrist.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Aside {
    pub(crate) wrist: Vec3,
    pub(crate) hand: Vec3,
    pub(crate) elbow: f32,
}

impl Aside {
    pub fn apply(&self, human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize) {
        if self.size() < 1e-5 {
            return;
        }
        let limb = human.arm[side];
        let (mut hand, chest) = (*posed.bone(limb.end), human.turned(posed, human.chest()));
        hand.turn = Quat::from_scaled_axis(chest * self.hand) * hand.turn;
        limb.reach(&human.skeleton, pose, posed, hand.at + chest * self.wrist, hand.turn);
        if self.elbow.abs() > 1e-5 {
            let [shoulder, _, wrist] = limb.joints(posed);
            let turn = Quat::from_axis_angle((wrist - shoulder).normalize_or(Vec3::NEG_Z), self.elbow);
            let turns = [turn * posed.bone(limb.root).turn, turn * posed.bone(limb.middle).turn, hand.turn];
            for (bone, turn) in [limb.root, limb.middle, limb.end].into_iter().zip(turns) {
                human.stand(pose, posed, bone, turn);
                pose.place(&human.skeleton, posed);
            }
        }
    }

    /// Metres, about.
    pub fn size(&self) -> f32 {
        self.wrist.length() + self.elbow.abs() * 0.25 + self.hand.length() * 0.1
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
        // Nothing lies in a hollow of hers, such as between her legs or between a coat and her back.
        let hollow = far;
        for (way, far) in far.iter_mut().enumerate() {
            for before in 1..WAYS / 2 {
                for after in 1..WAYS / 2 - before {
                    let (a, b) = (hollow[(way + WAYS - before) % WAYS], hollow[(way + after) % WAYS]);
                    let turn = |many: usize| (many as f32 / WAYS as f32 * TAU).sin();
                    let below = a * turn(before) + b * turn(after);
                    if below > 1e-6 {
                        *far = far.max(a * b * turn(before + after) / below);
                    }
                }
            }
        }
        out.push(Ring { bone: bone(z), at: middle.extend(z), far });
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{AHEAD, mannequin};

    /// A trunk that is 0.36 m wide and 0.3 m deep and sticks out more in front, with thighs and a head.
    pub(crate) fn dressed(human: &Human) -> Shell {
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

    pub(crate) fn deepest(shell: &Shell, human: &Human, posed: &Posed, side: usize) -> f32 {
        let [_, elbow, wrist] = human.arm[side].joints(posed);
        let points = (0..=4).map(|it| elbow.lerp(wrist, it as f32 / 4.0)).chain(human.fingers[side].iter().flatten().map(|it| posed.bone(*it).at));
        points.filter_map(|at| shell.deep(human, posed, at, 0.0, Leans::default())).map(|it| it.0).fold(0.0, f32::max)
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
            let on = |palm: Spot| Rests { palm, ..Rests::default() };
            let trunk = |x: f32, y: f32| on(Spot { trunk: Some((0.4, Vec2::new(x, y), 0.0)), head: None });
            let spots = [trunk(0.0, 1.0), trunk(1.0, 0.0), on(Spot { head: Some((AHEAD, 0.0)), trunk: None })];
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
                    shell.clear(&human, &mut pose, &mut posed, &[spots[index], Rests::default()]);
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
    fn an_arm_that_hangs_goes_up_out_of_what_is_below_it() {
        let human = mannequin::human();
        let (shell, posed) = (dressed(&human), human.place(&human.skeleton.rest()));
        let [shoulder, _, wrist] = human.arm[LEFT].joints(&posed);
        let (from, far) = (wrist - shoulder, shoulder.distance(wrist));
        let goes = |push: Vec3| shell.swings(&human, &posed, LEFT, &Rests::default(), far, push);
        // Against the arm nothing is lost, and beside it the wrist stays as far from the shoulder.
        assert!(goes(-from.normalize() * 0.08).dot(-from.normalize()) > 0.079);
        let aside = from.cross(AHEAD).normalize() * 0.08;
        assert!(((from + goes(aside)).length() - far).abs() < 0.004 && goes(aside).dot(aside) > 0.0063, "{}", goes(aside));
    }

    #[test]
    fn an_elbow_that_leans_on_a_thigh_stays_on_it_and_no_wrist_goes_further_than_her_arm() {
        let human = mannequin::human();
        let shell = dressed(&human);
        let mut pose = human.skeleton.rest();
        for (bone, by) in [(human.leg[LEFT].root, -1.8), (human.leg[LEFT].middle, 0.2)] {
            let posed = human.place(&pose);
            human.stand(&mut pose, &posed, bone, Quat::from_rotation_x(by) * human.still.bone(bone).turn);
        }
        let mut posed = human.place(&pose);
        // His hand is before his chest, and his elbow a little lower than the top of her thicker thigh.
        let ([hip, knee, _], limb) = (human.leg[LEFT].joints(&posed), human.arm[LEFT]);
        let turn = posed.bone(limb.end).turn;
        limb.reach(&human.skeleton, &mut pose, &mut posed, hip.lerp(knee, 0.7) + Vec3::Z * 0.25, turn);
        let costs = shell.costs(&human, &posed, LEFT);
        let best = (0..TURNS).min_by(|a, b| costs[*a].total_cmp(&costs[*b])).unwrap();
        assert!(turns(best).abs() < 0.6, "it swings off by {}", turns(best));
        let from = Vec3::new(0.1, -0.2, -0.3);
        let long = limb.length(&human.still);
        assert!((from + reached(&human, LEFT, from, AHEAD)).length() < long * 0.961);
        assert_eq!(reached(&human, LEFT, from, Vec3::ZERO), Vec3::ZERO);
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
        shell.clear(&human, &mut pose, &mut posed, &[Rests::default(); 2]);
        assert_eq!(pose, before);
        Shell::default().clear(&human, &mut pose, &mut posed, &[Rests::default(); 2]);
        assert_eq!(pose, before);
    }
}
