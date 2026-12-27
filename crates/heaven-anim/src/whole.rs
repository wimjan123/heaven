//! The whole body at once: hips, back, shoulders and limbs move together until every goal is met as well as this body can. A hand on
//! a counter, a hip against its edge and feet that stay are solved in one go, so none of them undoes another.
//!
//! What moves is small: the hips go and turn, the back bends and each shoulder gives. Everything costs something, so the motion that
//! was there stays as it is wherever no goal asks for more. Arms and legs follow exactly.

use glam::{Quat, Vec3};

use crate::{
    Human, LEFT, Pose, Posed, RIGHT,
    grasp::{self, Shape},
    walk::smooth,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The middle of the palm.
    Hand(usize),
    Elbow(usize),
    Shoulder(usize),
    Chest,
    Hips,
    Head,
}

/// One thing that a body has to do, on the axes of the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Goal {
    pub part: Part,
    /// Where it comes. For the back and the hips that is the point of the bone itself.
    pub at: Vec3,
    /// Only how far it is along this way counts, as with a wall or the edge of a counter that somebody leans against.
    pub against: Option<Vec3>,
    /// Which way the fingers point and the palm looks. Without it the hand stays as it is.
    pub hand: Option<[Vec3; 2]>,
    pub shape: Shape,
    /// How far it is on its way, from 0 to 1.
    pub much: f32,
    /// How much of her body she uses for it, from 0 to 1. With 0 only the arm goes.
    pub gives: f32,
    /// Metres that a hand comes up on its way, so that it goes over an edge.
    pub lifts: f32,
    /// It carries some of her weight, so she may hang over it.
    pub carries: bool,
}

impl Goal {
    pub fn new(part: Part, at: Vec3) -> Self {
        Self { part, at, against: None, hand: None, shape: Shape::default(), much: 1.0, gives: 1.0, lifts: 0.0, carries: false }
    }
}

/// What moves, on the axes of how she faces: the hips go aside, ahead and up (3) and tip ahead, tip aside and turn (3), the back does the
/// same (3), and each shoulder goes up and ahead (2 each).
const FREE: usize = 13;
type Row = [f32; FREE];
/// How far each of them goes for what a metre or a goal costs, and where it ends. Metres and radians.
const EASE: Row = [0.09, 0.09, 0.045, 0.16, 0.1, 0.2, 0.45, SIDE, 0.42, 0.22, 0.22, 0.22, 0.22];
const MOST: Row = [0.26, 0.26, DOWN, 0.45, 0.25, 0.5, 0.9, 0.5, 0.75, 0.4, 0.4, 0.4, 0.4];
/// A back goes aside less easily than ahead, and hips go this many metres down.
const SIDE: f32 = 0.22;
const DOWN: f32 = 0.5;
/// How easily her hips go down for something low.
const CROUCH: f32 = 0.12;
/// Her hips come up less than they go down.
const RISES: f32 = 0.05;
/// A shoulder begins to give when this much of an arm is used, and the whole body does when this much is.
const EASY: f32 = 0.92;
const FULL: f32 = 0.985;
/// Metres that count as much as going as far as [`EASE`] says: for the first, for the second, for a leg that gets straight, for a
/// point of the body and for her weight that leaves her feet.
const SOFT: f32 = 0.09;
const FIRM: f32 = 0.004;
/// Metres that a knee stays above her ankles.
const KNEELS: f32 = 0.02;
const LEG: f32 = 0.015;
const POINT: f32 = 0.008;
const TOPPLES: f32 = 0.09;
/// The furthest that a hand bends against its forearm, in radians.
const WRIST: f32 = 1.25;
/// How far a neck turns back so that somebody goes on looking where she looked, in radians.
const NECK: f32 = 0.7;
/// How much of a lean a loose arm does not follow.
const HANGS: f32 = 0.8;
/// And how far it goes aside then, in radians.
const ASIDE: f32 = 0.4;
/// And ahead, for somebody who is deep down.
const FORTH: f32 = 0.42;
const STEPS: usize = 24;
/// Somebody who gives less than this for it also ends sooner.
const HALF: f32 = 1.0;
/// Metres that a goal lies beyond the arm at most. Further away nobody bends any more for it.
const BEYOND: f32 = 0.9;
/// Metres that a knee stands out before it keeps its own way. Legs hardly move here, so nothing may change about them at first.
const KNEE: f32 = 0.004;
/// Metres that a hand goes before the shoulder gives as much as it will. An arm that hangs loose is nearly straight.
const GOES: f32 = 0.18;
/// A leg bends a little before it is used up, in shares of its length.
const LOOSE: f32 = 0.985;

/// The points that matter, after the hips, the back and the shoulders moved.
struct Frame {
    hips: Vec3,
    thighs: [Vec3; 2],
    chest: Vec3,
    head: Vec3,
    shoulders: [Vec3; 2],
    /// How the trunk stands, for the turns that go with it.
    pelvis: Quat,
    back: Quat,
}

struct Bones {
    hips: Vec3,
    thighs: [Vec3; 2],
    /// From the waist up to the chest.
    spine: Vec<Vec3>,
    head: Vec3,
    clavicles: [Vec3; 2],
    shoulders: [Vec3; 2],
    /// The way she faces, for shoulders that go ahead.
    ahead: Vec3,
}

/// The turn of a clavicle that goes up and ahead by so many radians.
fn shoulder(side: usize, up: f32, ahead: f32, faces: Vec3) -> Quat {
    let out = if side == LEFT { 1.0 } else { -1.0 };
    Quat::from_scaled_axis(faces * up * out - Vec3::Z * ahead * out)
}

impl Bones {
    fn of(human: &Human, posed: &Posed) -> Self {
        let at = |bone: u16| posed.bone(bone).at;
        let ahead = (human.turned(posed, human.chest()) * crate::AHEAD).with_z(0.0).normalize_or(crate::AHEAD);
        Self {
            hips: at(human.pelvis),
            thighs: human.leg.map(|leg| at(leg.root)),
            spine: human.spine.iter().map(|bone| at(*bone)).collect(),
            head: at(human.head()),
            clavicles: human.clavicle.map(at),
            shoulders: human.arm.map(|arm| at(arm.root)),
            ahead,
        }
    }

    /// An answer on the axes of the world.
    fn turned(&self, x: &Row) -> Row {
        let faces = Quat::from_rotation_z(crate::heading(self.ahead));
        let mut out = *x;
        for at in [0, 3, 6] {
            out[at..at + 3].copy_from_slice(&(faces * Vec3::from_slice(&x[at..at + 3])).to_array());
        }
        out
    }

    fn moved(&self, x: &Row) -> Frame {
        let pelvis = Quat::from_scaled_axis(Vec3::new(x[3], x[4], x[5]));
        let hips = self.hips + Vec3::new(x[0], x[1], x[2]);
        let bend = Vec3::new(x[6], x[7], x[8]);
        let count = self.spine.len().max(1) as f32;
        let mut here = hips + pelvis * (self.spine.first().copied().unwrap_or(self.hips) - self.hips);
        let mut back = pelvis;
        for (index, bone) in self.spine.iter().enumerate() {
            back = Quat::from_scaled_axis(bend * (index + 1) as f32 / count) * pelvis;
            if let Some(next) = self.spine.get(index + 1) {
                here += back * (*next - *bone);
            }
        }
        let last = self.spine.last().copied().unwrap_or(self.hips);
        let on = |at: Vec3| here + back * (at - last);
        let shoulders = [LEFT, RIGHT].map(|side| {
            let root = on(self.clavicles[side]);
            root + shoulder(side, x[9 + 2 * side], x[10 + 2 * side], back * self.ahead) * back * (self.shoulders[side] - self.clavicles[side])
        });
        Frame { hips, thighs: self.thighs.map(|at| hips + pelvis * (at - self.hips)), chest: here, head: on(self.head), shoulders, pelvis, back }
    }
}

/// What still pulls, in the order of the goals. Each is 1 for as much as [`EASE`] says.
struct Pulls<'a> {
    bones: &'a Bones,
    /// For each arm where its wrist goes, from which length on the shoulder gives and the body does, and how much of them goes along.
    arms: [Option<(Vec3, [f32; 2], f32)>; 2],
    /// Points of the trunk that go somewhere, and along which way that counts.
    points: Vec<(Part, Vec3, Option<Vec3>, f32)>,
    /// Ankles that stay, and from which length on a leg pulls a little and with all its might.
    legs: [(Vec3, f32, f32); 2],
    /// How long a thigh and a shin are. A knee stays off the ground that her feet stand on.
    bends: [[f32; 2]; 2],
    /// How freely she hangs over her feet.
    hangs: f32,
}

impl Pulls<'_> {
    fn of(&self, x: &Row, out: &mut Vec<f32>) {
        out.clear();
        let now = self.bones.moved(&self.bones.turned(x));
        for (side, arm) in self.arms.iter().enumerate() {
            if let Some((at, [easy, full], gives)) = arm {
                let far = now.shoulders[side].distance(*at);
                out.push((far - easy).max(0.0) / SOFT * gives);
                out.push((far - full).max(0.0) / FIRM * gives);
            }
        }
        for (part, at, against, gives) in &self.points {
            let here = match part {
                Part::Hips => now.hips,
                Part::Chest => now.chest,
                Part::Head => now.head,
                Part::Shoulder(side) => now.shoulders[*side],
                Part::Hand(_) | Part::Elbow(_) => continue,
            };
            let off = (here - *at) / POINT * *gives;
            match against {
                Some(way) => out.push(off.dot(*way)),
                None => out.extend(off.to_array()),
            }
        }
        for (hip, (ankle, loose, long)) in now.thighs.iter().zip(&self.legs) {
            let far = hip.distance(*ankle);
            out.push((far - loose).max(0.0) / LEG);
            out.push((far - long).max(0.0) / FIRM);
        }
        for ((hip, (ankle, ..)), [thigh, shin]) in now.thighs.iter().zip(&self.legs).zip(&self.bends) {
            let far = hip.distance(*ankle).max(1e-3);
            let down = (*ankle - *hip) / far;
            let along = (thigh * thigh - shin * shin + far * far) / (2.0 * far);
            let ahead = (self.bones.ahead - down * self.bones.ahead.dot(down)).normalize_or_zero();
            let knee = *hip + down * along + ahead * (thigh * thigh - along * along).max(0.0).sqrt();
            out.push((ankle.z + KNEELS - knee.z).max(0.0) / LEG);
        }
        // Whoever leans ahead brings her hips back, or she would fall.
        let before = self.bones.moved(&[0.0; FREE]);
        let weight = |it: &Frame| it.hips * 0.55 + it.chest * 0.35 + it.head * 0.1;
        let off = (weight(&now) - weight(&before)).truncate() / (TOPPLES * self.hangs);
        out.extend(off.to_array());
    }
}

/// Solves a small system with as many rows as columns, which is never flat because everything costs something.
fn solved(mut a: [[f32; FREE]; FREE], mut b: Row) -> Row {
    for i in 0..FREE {
        let lead = a[i][i].max(1e-9);
        for row in i + 1..FREE {
            let share = a[row][i] / lead;
            if share != 0.0 {
                let from = a[i];
                a[row].iter_mut().zip(from).skip(i).for_each(|(to, from)| *to -= share * from);
                b[row] -= share * b[i];
            }
        }
    }
    for i in (0..FREE).rev() {
        let rest: f32 = (i + 1..FREE).map(|k| a[i][k] * b[k]).sum();
        b[i] = (b[i] - rest) / a[i][i].max(1e-9);
    }
    b
}

/// The least motion that meets the goals.
fn search(pulls: &Pulls, ease: &Row, gives: f32) -> Row {
    let mut x = [0.0f32; FREE];
    let (mut now, mut other) = (Vec::new(), Vec::new());
    let cost = |pull: &[f32], x: &Row| pull.iter().map(|it| it * it).sum::<f32>() + x.iter().zip(ease).map(|(x, ease)| (x / ease).powi(2)).sum::<f32>();
    pulls.of(&x, &mut now);
    if now.iter().all(|it| *it == 0.0) {
        return x;
    }
    let most: Row = std::array::from_fn(|i| MOST[i] * (gives / HALF).min(1.0));
    let ends = |i: usize| (-most[i], if i == 2 { RISES } else { most[i] });
    let mut slopes: Vec<Row> = vec![[0.0; FREE]; now.len()];
    // The further off a guess was, the more careful the next step is.
    let mut care = 1e-3f32;
    for _ in 0..STEPS {
        for i in 0..FREE {
            const STEP: f32 = 1e-3;
            let mut there = x;
            there[i] += STEP;
            pulls.of(&there, &mut other);
            slopes.iter_mut().zip(other.iter().zip(&now)).for_each(|(row, (b, a))| row[i] = (b - a) / STEP);
        }
        let mut a = [[0.0f32; FREE]; FREE];
        let mut b: Row = std::array::from_fn(|i| -x[i] * ease[i].powi(-2));
        for (row, pull) in slopes.iter().zip(&now).filter(|(_, pull)| **pull != 0.0) {
            for i in 0..FREE {
                (0..FREE).for_each(|k| a[i][k] += row[i] * row[k]);
                b[i] -= row[i] * pull;
            }
        }
        // What is at its end and would go on stays there, and the others do its part.
        let held: [bool; FREE] = std::array::from_fn(|i| (x[i] <= ends(i).0 && b[i] < 0.0) || (x[i] >= ends(i).1 && b[i] > 0.0));
        for i in 0..FREE {
            a[i][i] += ease[i].powi(-2);
            if held[i] {
                (0..FREE).for_each(|k| (a[i][k], a[k][i]) = (0.0, 0.0));
                (a[i][i], b[i]) = (1.0, 0.0);
            }
        }
        let before = cost(&now, &x);
        let mut after = before;
        for _ in 0..16 {
            let mut damped = a;
            (0..FREE).for_each(|i| damped[i][i] *= 1.0 + care);
            let way = solved(damped, b);
            let there: Row = std::array::from_fn(|i| (x[i] + way[i]).clamp(ends(i).0, ends(i).1));
            pulls.of(&there, &mut other);
            after = cost(&other, &there);
            if after < before {
                x = there;
                std::mem::swap(&mut now, &mut other);
                care = (care * 0.2).max(1e-5);
                break;
            }
            care = care.max(1e-3) * 8.0;
        }
        if before - after < 1e-6 * before {
            break;
        }
    }
    x
}

/// Where a part of somebody is.
pub fn point(human: &Human, posed: &Posed, part: Part) -> Vec3 {
    match part {
        Part::Hips => posed.bone(human.pelvis).at,
        Part::Chest => posed.bone(human.chest()).at,
        Part::Head => posed.bone(human.head()).at,
        Part::Shoulder(side) => posed.bone(human.arm[side].root).at,
        Part::Elbow(side) => posed.bone(human.arm[side].middle).at,
        Part::Hand(side) => grasp::palm(human, posed, side).0,
    }
}

/// Meets the goals, with both feet where they are. `posed` is `pose` before and after. Gives for each goal by how many metres it is
/// missed.
pub fn meet(human: &Human, pose: &mut Pose, posed: &mut Posed, goals: &[Goal]) -> Vec<f32> {
    if goals.iter().all(|goal| goal.much <= 0.0) {
        return vec![0.0; goals.len()];
    }
    let before = pose.clone();
    let (missed, turns) = attempt(human, pose, posed, goals, [None; 2]);
    if turns == [None; 2] {
        return missed;
    }
    // A wrist that ended up at its limit puts the palm elsewhere, so the body reaches again for a hand that stands like that.
    pose.clone_from(&before);
    pose.place(&human.skeleton, posed);
    attempt(human, pose, posed, goals, turns).0
}

/// One answer, for hands that end up turned as `known` says. Gives what is missed, and how a hand stands whose wrist goes no further.
fn attempt(human: &Human, pose: &mut Pose, posed: &mut Posed, goals: &[Goal], known: [Option<Quat>; 2]) -> (Vec<f32>, [Option<Quat>; 2]) {
    let skeleton = human.skeleton.clone();
    let bones = Bones::of(human, posed);
    let ankles = human.leg.map(|leg| *posed.bone(leg.end));
    // A finger that points goes there itself, and not the palm behind it.
    let place = |posed: &Posed, goal: &Goal| match goal.part {
        Part::Hand(side) if goal.shape.points => {
            posed.bone(human.arm[side].end).at + human.turned(posed, human.arm[side].end) * grasp::meets(human, side, &goal.shape)
        }
        part => point(human, posed, part),
    };
    // Every goal begins where that part is now, so nothing jumps while it comes in.
    let ways: Vec<Vec3> = goals
        .iter()
        .map(|goal| {
            let much = goal.much.clamp(0.0, 1.0);
            place(posed, goal).lerp(goal.at, much) + Vec3::Z * goal.lifts * (std::f32::consts::PI * much).sin()
        })
        .collect();
    let hands: Vec<Option<(Vec3, Quat)>> = goals
        .iter()
        .zip(&ways)
        .map(|(goal, way)| match goal.part {
            Part::Hand(side) if goal.much > 0.0 => {
                let own = human.turned(posed, human.arm[side].end);
                let wished = || {
                    goal.hand.map_or(own, |[fingers, palm]| {
                        let to = grasp::turned(human, side, fingers, palm);
                        own.slerp(if own.dot(to) < 0.0 { -to } else { to }, goal.much.clamp(0.0, 1.0))
                    })
                };
                let turn = known[side].unwrap_or_else(wished);
                Some((*way - turn * grasp::meets(human, side, &goal.shape), turn))
            }
            _ => None,
        })
        .collect();
    // Whoever stands on straight legs may go on doing that.
    let far = [LEFT, RIGHT].map(|side| posed.bone(human.leg[side].root).at.distance(ankles[side].at));
    let longest = [LEFT, RIGHT].map(|side| human.leg[side].longest(posed).max(far[side]));
    let mut pulls = Pulls {
        bones: &bones,
        arms: [None; 2],
        points: Vec::new(),
        legs: std::array::from_fn(|side| (ankles[side].at, far[side].max(LOOSE * human.leg[side].length(posed)), longest[side])),
        bends: human.leg.map(|leg| {
            let [hip, knee, ankle] = leg.joints(posed);
            [hip.distance(knee), knee.distance(ankle)]
        }),
        hangs: 1.0,
    };
    for ((goal, hand), at) in goals.iter().zip(&hands).zip(&ways).filter(|((goal, _), _)| goal.much > 0.0) {
        if goal.carries {
            pulls.hangs = pulls.hangs.max(1.0 + 3.0 * goal.much);
        }
        match goal.part {
            Part::Hand(side) => {
                pulls.arms[side] = hand.map(|(at, _)| {
                    let (from, long) = (posed.bone(human.arm[side].root).at, human.arm[side].length(posed));
                    let wrist = posed.bone(human.arm[side].end).at;
                    let own = from.distance(wrist);
                    let goes = smooth(wrist.distance(at) / GOES);
                    let ends = [EASY, FULL].map(|share| if own > share * long { own + (share * long - own) * goes } else { share * long });
                    (from + (at - from).clamp_length_max(long + BEYOND), ends, goal.gives.clamp(0.0, 1.0))
                })
            }
            Part::Elbow(_) => {}
            part => {
                let way = goal.against.map(|way| way.normalize_or(Vec3::Z));
                pulls.points.push((part, *at, way, goal.gives.clamp(0.0, 1.0)));
            }
        }
    }
    // Somebody who hardly uses her back for it moves the rest of her body just as little.
    let gives = goals.iter().filter(|goal| goal.much > 0.0).map(|goal| goal.gives).fold(0.0, f32::max).clamp(0.02, 1.0);
    let mut ease = EASE.map(|it| it * gives);
    // For something low people go through their knees, and their back does the rest.
    let low = goals
        .iter()
        .zip(&ways)
        .filter(|(goal, _)| goal.much > 0.0 && matches!(goal.part, Part::Hand(_)))
        .map(|(_, at)| smooth((bones.hips.z - at.z - 0.12) / 0.35))
        .fold(0.0, f32::max);
    ease[2] += (CROUCH - EASE[2]) * low * gives;
    (3..5).chain(6..8).for_each(|i| ease[i] *= 1.0 - 0.3 * low);
    let x = bones.turned(&search(&pulls, &ease, gives));
    if x != [0.0; FREE] {
        bend(human, pose, posed, &bones, &x);
        for ((leg, ankle), longest) in human.leg.iter().zip(ankles).zip(longest) {
            leg.reach_within(&skeleton, pose, posed, ankle.at, ankle.turn, longest, KNEE);
        }
    }
    let mut ends = [None; 2];
    for side in [LEFT, RIGHT].into_iter().filter(|side| pulls.arms[*side].is_none()) {
        hang(human, pose, posed, side, bones.moved(&x).back, bones.ahead);
    }
    for (goal, hand) in goals.iter().zip(&hands) {
        let (Part::Hand(side), Some((at, turn))) = (goal.part, hand) else { continue };
        let arm = human.arm[side];
        let still = human.still.bone(arm.end).turn;
        // An elbow with a place of its own goes there about the line from the shoulder to the hand.
        if let Some((elbow, to)) = goals.iter().zip(&ways).find(|(it, _)| it.part == Part::Elbow(side) && it.much > 0.0) {
            lead(human, pose, posed, side, *at, *to, elbow.much);
        }
        arm.reach(&skeleton, pose, posed, *at, *turn * still);
        // Nobody bends a wrist further than it goes. Then the hand turns as far as it can and the palm still comes to its place, with
        // another forearm each time.
        let own = grasp::meets(human, side, &goal.shape);
        let palm = *at + *turn * own;
        for _ in 0..4 {
            let forearm = human.turned(posed, arm.middle);
            let bent = forearm.conjugate() * *turn;
            let bent = if bent.w < 0.0 { -bent } else { bent };
            let far = Quat::IDENTITY.angle_between(bent);
            if far < WRIST {
                break;
            }
            let kept = forearm * Quat::IDENTITY.slerp(bent, WRIST / far);
            arm.reach(&skeleton, pose, posed, palm - kept * own, kept * still);
            ends[side] = Some(kept);
        }
        grasp::close(human, pose, posed, side, &goal.shape, goal.much);
    }
    let missed = goals.iter().map(|goal| {
        let off = goal.at - place(posed, goal);
        goal.against.map_or(off.length(), |way| off.dot(way.normalize_or(Vec3::Z)).abs())
    });
    (missed.collect(), ends)
}

/// Lays the answer over the pose.
fn bend(human: &Human, pose: &mut Pose, posed: &mut Posed, bones: &Bones, x: &Row) {
    let skeleton = &human.skeleton;
    let after = bones.moved(x);
    let looks = posed.bone(human.head()).turn;
    let old = posed.clone();
    let stand = |pose: &mut Pose, posed: &mut Posed, bone: u16, turn: Quat| {
        human.stand(pose, posed, bone, turn * old.bone(bone).turn);
        pose.place(skeleton, posed);
    };
    human.shift(pose, Vec3::new(x[0], x[1], x[2]));
    pose.place(skeleton, posed);
    stand(pose, posed, human.pelvis, after.pelvis);
    let count = human.spine.len().max(1) as f32;
    for (index, bone) in human.spine.iter().enumerate() {
        stand(pose, posed, *bone, Quat::from_scaled_axis(Vec3::new(x[6], x[7], x[8]) * (index + 1) as f32 / count) * after.pelvis);
    }
    for side in [LEFT, RIGHT] {
        let gives = shoulder(side, x[9 + 2 * side], x[10 + 2 * side], after.back * bones.ahead);
        stand(pose, posed, human.clavicle[side], gives * after.back);
    }
    // She goes on looking where she looked.
    let off = looks * posed.bone(human.head()).turn.conjugate();
    let off = if off.w < 0.0 { -off } else { off };
    let far = Quat::IDENTITY.angle_between(off);
    let back = Quat::IDENTITY.slerp(off, (NECK / far.max(1e-6)).min(1.0));
    for (index, bone) in human.neck.iter().enumerate() {
        let turn = Quat::IDENTITY.slerp(back, (index + 1) as f32 / human.neck.len() as f32) * after.back * old.bone(*bone).turn;
        human.stand(pose, posed, *bone, turn);
        pose.place(skeleton, posed);
    }
}

/// An arm that does nothing hangs down from a back that bent this far, and does not swing out behind it. `faces` is where she faced before.
fn hang(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, back: Quat, faces: Vec3) {
    // Weight does nothing about a twist, only about a lean.
    let lean = Quat::from_rotation_arc(back * Vec3::Z, Vec3::Z);
    let upper = human.arm[side].root;
    // Out of the way of a thigh that comes up under it.
    let far = (back * Vec3::Z).angle_between(Vec3::Z);
    let ahead = (back * faces).with_z(0.0).normalize_or(faces);
    let aside = Quat::from_axis_angle(ahead, if side == LEFT { ASIDE } else { -ASIDE } * smooth(far / 0.7));
    // Deep down it hangs ahead of her hips, where her weight is, and not into what she wears behind them.
    let forth = Quat::from_axis_angle(Vec3::NEG_Z.cross(ahead).normalize_or(Vec3::X), FORTH * smooth((far - 0.35) / 0.8));
    human.stand(pose, posed, upper, aside * forth * Quat::IDENTITY.slerp(lean, HANGS) * posed.bone(upper).turn);
    pose.place(&human.skeleton, posed);
}

/// Swings an arm about the line from the shoulder to where the hand goes, until its elbow is on the side of `to`.
fn lead(human: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, hand: Vec3, to: Vec3, much: f32) {
    let arm = human.arm[side];
    let root = *posed.bone(arm.root);
    let end = *posed.bone(arm.end);
    arm.reach(&human.skeleton, pose, posed, hand, end.turn);
    let way = (posed.bone(arm.end).at - root.at).normalize_or_zero();
    let across = |at: Vec3| (at - root.at) - way * (at - root.at).dot(way);
    let (from, to) = (across(posed.bone(arm.middle).at), across(to));
    if from.length() < 1e-4 || to.length() < 1e-4 {
        return;
    }
    let angle = from.cross(to).dot(way).atan2(from.dot(to));
    let turn = Quat::from_axis_angle(way, angle * smooth(much)) * posed.bone(arm.root).turn;
    human.stand(pose, posed, arm.root, turn);
    pose.place(&human.skeleton, posed);
}
