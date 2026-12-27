//! Puts motion of any skeleton on a MetaHuman, whatever the proportions of the two.
//!
//! Every bone takes over how the bone with the same task turned from its rest pose, after both rest poses were laid over each
//! other: one stands with arms wide, the other lets them hang. Turns alone put hands and feet somewhere else on a body with other
//! proportions, so arms and legs are then brought to where they were on the source, measured in lengths of the limb.

use std::collections::BTreeMap;

use glam::{Mat3, Quat, Vec3};

use crate::{
    Place, Pose, Posed, Skeleton,
    human::{Human, LEFT, RIGHT},
    limb::Limb,
    roles::{Part, Roles},
    take::Take,
};

/// How far a hand that nobody recorded is closed.
pub const RELAXED: f32 = 0.25;
/// Closer than this, in metres, two hands belong to each other and keep the space between them.
const TOGETHER: f32 = 0.25;

/// A hand lower than this, in metres, belongs to the ground.
const LOW: f32 = 0.35;

/// What the retarget needs to know of the source, worked out once.
struct Source<'a> {
    roles: &'a Roles,
    still: Posed,
}

impl Source<'_> {
    fn limb(&self, side: usize, parts: [Part; 3]) -> Limb {
        let [root, middle, end] = parts.map(|part| self.roles.get(side, part).expect("roles were checked"));
        Limb { root, middle, end, pole: Vec3::ZERO, hinge: false }
    }

    fn turned(&self, posed: &Posed, bone: u16) -> Quat {
        posed.bone(bone).turn * self.still.bone(bone).turn.conjugate()
    }

    /// The height of the ground on the source, from the lowest ankles of the whole take, and where that comes on `human`.
    fn floor(&self, take: &Take, human: &Human, scale: f32) -> [f32; 2] {
        let low = |posed: &Posed| [LEFT, RIGHT].map(|side| posed.bone(self.limb(side, LEG).end).at.z).into_iter().fold(f32::MAX, f32::min);
        let mut all: Vec<f32> = take.poses.iter().map(|pose| low(&pose.placed(&take.skeleton))).collect();
        all.sort_by(f32::total_cmp);
        let (ankle, own) = (all[all.len() / 10], human.still.bone(human.leg[LEFT].end).at.z);
        [ankle - own / scale, scale * (ankle - self.still.bone(self.limb(LEFT, LEG).end).at.z)]
    }

    fn hips(&self, posed: &Posed) -> Vec3 {
        let hip = |side| posed.bone(self.roles.get(side, Part::Thigh).expect("roles were checked")).at;
        (hip(LEFT) + hip(RIGHT)) / 2.0
    }
}

const ARM: [Part; 3] = [Part::UpperArm, Part::Forearm, Part::Hand];
const LEG: [Part; 3] = [Part::Thigh, Part::Shin, Part::Foot];

/// Left, ahead and up of a body, from its hips and its back.
fn frame(left: Vec3, up: Vec3) -> Mat3 {
    // Somebody who stands is only turned about the vertical. A rest pose that lies down has to get up.
    let up = if up.normalize_or(Vec3::Z).z >= 0.5 { Vec3::Z } else { up.normalize() };
    let left = (left - up * left.dot(up)).normalize_or(Vec3::X);
    Mat3::from_cols(left, up.cross(left), up)
}

/// The turn that takes one direction to another. Half a circle goes around the hips, because the shortest way has no axis then.
fn aim(from: Vec3, to: Vec3, left: Vec3) -> Quat {
    if from.dot(to) > -0.95 {
        return Quat::from_rotation_arc(from, to);
    }
    let half = Quat::from_axis_angle(left, std::f32::consts::PI);
    Quat::from_rotation_arc((half * from).normalize(), to) * half
}

/// A direction along the hand and one across it.
fn hand(along: Vec3, across: Vec3) -> Quat {
    let along = along.normalize_or(Vec3::X);
    let out = along.cross(across).normalize_or(Vec3::Z);
    Quat::from_mat3(&Mat3::from_cols(along, out.cross(along), out))
}

struct Aligned {
    middle: Quat,
    sides: [BTreeMap<Part, Quat>; 2],
}

/// Turns each bone of the target from its own rest pose into that of the source.
fn align(source: &Source, human: &Human) -> Aligned {
    let (theirs, mine) = (&source.still, &human.still);
    let hip = |side| theirs.bone(source.roles.get(side, Part::Thigh).expect("roles were checked")).at;
    let top = *source.roles.neck.last().or(source.roles.spine.last()).unwrap_or(&source.roles.pelvis);
    let body = frame(hip(LEFT) - hip(RIGHT), theirs.bone(top).at - source.hips(theirs));
    let own = frame(mine.bone(human.leg[LEFT].root).at - mine.bone(human.leg[RIGHT].root).at, Vec3::Z);
    let middle = Quat::from_mat3(&(body * own.transpose())).normalize();
    let sides = [LEFT, RIGHT].map(|side| {
        let mut out = BTreeMap::new();
        for (limb, own) in [(source.limb(side, ARM), human.arm[side]), (source.limb(side, LEG), human.leg[side])] {
            let (their, my) = (limb.joints(theirs), own.joints(mine));
            let parts = if own == human.arm[side] { ARM } else { LEG };
            let mut up = middle;
            for index in 0..2 {
                let (to, from) = ((their[index + 1] - their[index]).normalize_or(Vec3::NEG_Z), up * (my[index + 1] - my[index]).normalize_or(Vec3::NEG_Z));
                up = aim(from, to, body.x_axis) * up;
                out.insert(parts[index], up);
            }
        }
        out.insert(Part::Clavicle, middle);
        let finger = |finger, count| {
            Some((theirs.bone(source.roles.get(side, Part::Finger(finger, count))?).at, mine.bone(bone_of(human, side, Part::Finger(finger, count))?).at))
        };
        let wrist = [theirs.bone(source.roles.get(side, Part::Hand).expect("roles were checked")).at, mine.bone(human.arm[side].end).at];
        let mut palm = out[&Part::Forearm];
        if let (Some(index), Some(middle), Some(pinky)) = (finger(1, 1), finger(2, 1), finger(4, 1)) {
            palm = hand(middle.0 - wrist[0], index.0 - pinky.0) * hand(middle.1 - wrist[1], index.1 - pinky.1).conjugate();
        } else if let Some(middle) = finger(2, 1).or_else(|| finger(1, 1)) {
            palm = Quat::from_rotation_arc((palm * (middle.1 - wrist[1])).normalize(), (middle.0 - wrist[0]).normalize_or(Vec3::X)) * palm;
        }
        out.insert(Part::Hand, palm);
        for name in 0..5 {
            let mut up = palm;
            for count in 0..4 {
                if let (Some(here), Some(next)) = (finger(name, count), finger(name, count + 1)) {
                    up = Quat::from_rotation_arc((up * (next.1 - here.1)).normalize_or(Vec3::X), (next.0 - here.0).normalize_or(Vec3::X)) * up;
                }
                out.insert(Part::Finger(name, count), up);
            }
        }
        // A foot stands flat in both rest poses, however high its ankle is. Only where it points can differ.
        let (foot, ball) = (human.leg[side].end, human.ball[side]);
        let ahead = middle * (mine.bone(ball).at - mine.bone(foot).at);
        let theirs = source.roles.get(side, Part::Toe).map(|toe| theirs.bone(toe).at - theirs.bone(source.limb(side, LEG).end).at);
        let flat = |way: Vec3| Vec3::new(way.x, way.y, 0.0);
        let turn = match theirs {
            Some(way) if way.normalize_or_zero().z > -0.87 => {
                Quat::from_rotation_arc(flat(ahead).normalize_or(Vec3::Y), flat(way).normalize_or(Vec3::Y)) * middle
            }
            Some(way) => aim(ahead.normalize(), way.normalize_or(Vec3::NEG_Z), body.x_axis) * middle,
            None => middle,
        };
        out.insert(Part::Foot, turn);
        out.insert(Part::Toe, turn);
        out
    });
    Aligned { middle, sides }
}

fn bone_of(human: &Human, side: usize, part: Part) -> Option<u16> {
    Some(match part {
        Part::Clavicle => human.clavicle[side],
        Part::UpperArm => human.arm[side].root,
        Part::Forearm => human.arm[side].middle,
        Part::Hand => human.arm[side].end,
        Part::Thigh => human.leg[side].root,
        Part::Shin => human.leg[side].middle,
        Part::Foot => human.leg[side].end,
        Part::Toe => human.ball[side],
        Part::Finger(finger, count) => {
            // A thumb has no bone inside the palm.
            let count = if finger == 0 { count.checked_sub(1)? } else { count };
            *human.fingers[side][usize::from(finger)].get(usize::from(count))?
        }
    })
}

/// The turns along a back or a neck, however many bones each of the two has. The first one hangs on `base`.
fn spread(base: Quat, turns: &[Quat], count: usize) -> Vec<Quat> {
    let at = |index: usize| if index == 0 { base } else { turns[index - 1] };
    (1..=count)
        .map(|bone| {
            let along = bone as f32 / count as f32 * turns.len() as f32;
            let first = (along as usize).min(turns.len().saturating_sub(1));
            if turns.is_empty() { base } else { at(first).slerp(at(first + 1), along - first as f32) }
        })
        .collect()
}

/// Closes the fingers of a hand the way it hangs when nobody thinks of it. 1 is a fist.
pub fn close(human: &Human, side: usize, grip: f32, pose: &mut Pose) {
    let still = |bone: u16| human.still.bone(bone);
    let fingers = &human.fingers[side];
    // Counted from the tip, because not every skeleton has the bones inside the palm.
    let knuckle = |finger: usize| fingers[finger].len().checked_sub(3).map(|at| still(fingers[finger][at]).at);
    let (Some(index), Some(middle), Some(pinky)) = (knuckle(1), knuckle(2), knuckle(4)) else { return };
    let out = (middle - still(human.arm[side].end).at).cross(index - pinky).normalize_or(Vec3::X);
    // The palms face the thighs at rest.
    let palm = if (out.x < 0.0) == (side == LEFT) { out } else { -out };
    for (finger, share) in fingers.iter().zip([1.0f32, 0.82, 0.98, 1.08, 1.16]) {
        let thumb = share == 1.0;
        let first = finger.len().saturating_sub(3);
        for (index, bone) in finger.iter().enumerate().skip(first) {
            let next = finger.get(index + 1);
            let way = next.map_or_else(|| still(*bone).at - still(finger[index - 1]).at, |next| still(*next).at - still(*bone).at);
            let bend = grip * share * if thumb { 38.0 * f32::from(u8::from(next.is_some())) } else { 78.0 * [0.85, 1.12, 0.9][index - first] };
            let turn = Quat::from_axis_angle(way.cross(palm).normalize_or(Vec3::X), bend.to_radians());
            let parent = human.skeleton.parent(*bone).map_or(Quat::IDENTITY, |parent| still(parent).turn);
            pose.bone(*bone).turn = (parent.conjugate() * turn * still(*bone).turn).normalize();
        }
    }
}

/// Where the hands go: as far from their shoulders as on the source, and as far from each other when they are close.
/// With each comes how much it belongs to the ground, from 0 to 1.
///
/// A hand on the ground stays there. `ground` is its height on the source and here, and `leg` how much longer the legs are.
fn hands(source: &Source, human: &Human, theirs: &Posed, mine: &Posed, ground: [f32; 2], leg: f32) -> [(Vec3, f32); 2] {
    let limbs = [LEFT, RIGHT].map(|side| source.limb(side, ARM));
    let scale = [LEFT, RIGHT].map(|side| human.arm[side].length(&human.still) / limbs[side].length(&source.still));
    let at = [LEFT, RIGHT].map(|side| theirs.bone(limbs[side].end).at);
    let mut goals = [LEFT, RIGHT].map(|side| mine.bone(human.arm[side].root).at + (at[side] - theirs.bone(limbs[side].root).at) * scale[side]);
    let apart = at[LEFT] - at[RIGHT];
    let near = 1.0 - (apart.length() / TOGETHER).min(1.0);
    let share = near * near * (3.0 - 2.0 * near);
    let short = (apart * (scale[LEFT] + scale[RIGHT]) / 2.0 - (goals[LEFT] - goals[RIGHT])) * share / 2.0;
    goals[LEFT] += short;
    goals[RIGHT] -= short;
    [LEFT, RIGHT].map(|side| {
        let high = (at[side].z - ground[0]) * leg;
        let near = (1.0 - high / LOW).clamp(0.0, 1.0);
        let held = near * near * (3.0 - 2.0 * near);
        let goal = goals[side];
        (goal.with_z(goal.z + (ground[1] + high - goal.z) * held), held)
    })
}

/// Gives a skeleton a rest pose in which somebody stands, when its own is only a drawing of bones: legs that point apart, or a
/// back that lies in line with them. The most upright frame of the take becomes the rest pose, with its feet laid flat.
pub fn stand_up(take: &mut Take, roles: &Roles) -> anyhow::Result<()> {
    let bone = |side: usize, part: Part| roles.get(side, part).expect("roles were checked");
    let top = *roles.neck.last().or(roles.spine.last()).unwrap_or(&roles.pelvis);
    let ways = |posed: &Posed| {
        let leg = |side: usize| (posed.bone(bone(side, Part::Foot)).at - posed.bone(bone(side, Part::Thigh)).at).normalize_or_zero();
        let hips = (posed.bone(bone(LEFT, Part::Thigh)).at + posed.bone(bone(RIGHT, Part::Thigh)).at) / 2.0;
        (leg(LEFT), leg(RIGHT), (posed.bone(top).at - hips).normalize_or_zero())
    };
    let (left, right, back) = ways(&take.skeleton.rest().placed(&take.skeleton));
    if left.dot(right) > 0.5 && (left + right).normalize_or_zero().dot(back) < -0.5 {
        return Ok(());
    }
    let posed: Vec<Posed> = take.poses.iter().map(|pose| pose.placed(&take.skeleton)).collect();
    let across = |posed: &Posed, part: Part| (posed.bone(bone(LEFT, part)).at - posed.bone(bone(RIGHT, part)).at).truncate().normalize_or_zero();
    let upright = |posed: &Posed| {
        let (left, right, back) = ways(posed);
        back.z * 2.0 - left.z - right.z + across(posed, Part::Thigh).dot(across(posed, Part::UpperArm))
    };
    let best = (0..posed.len()).max_by(|a, b| upright(&posed[*a]).total_cmp(&upright(&posed[*b]))).unwrap_or(0);
    let mut rest = take.poses[best].clone();
    for side in [LEFT, RIGHT] {
        let Some(toe) = roles.get(side, Part::Toe) else { continue };
        let foot = bone(side, Part::Foot);
        // How much lower the toes are than the ankle when both are down.
        let low = |bone: u16| {
            let mut all: Vec<f32> = posed.iter().map(|posed| posed.bone(bone).at.z).collect();
            all.sort_by(f32::total_cmp);
            all[all.len() / 20]
        };
        let now = rest.placed(&take.skeleton);
        let way = now.bone(toe).at - now.bone(foot).at;
        let down = (low(toe) - low(foot)).clamp(-0.95 * way.length(), 0.0);
        let flat = way.truncate().normalize_or(glam::Vec2::NEG_Y) * (way.length_squared() - down * down).sqrt();
        let turn = Quat::from_rotation_arc(way.normalize_or(Vec3::NEG_Y), flat.extend(down).normalize());
        let parent = take.skeleton.parent(foot).map_or(Quat::IDENTITY, |parent| now.bone(parent).turn);
        rest.bone(foot).turn = (parent.conjugate() * turn * now.bone(foot).turn).normalize();
    }
    let parents = (0..take.skeleton.len() as u16).map(|bone| take.skeleton.parent(bone)).collect();
    take.skeleton = std::sync::Arc::new(Skeleton::new(take.skeleton.names().to_vec(), parents, rest.bones().to_vec())?);
    Ok(())
}

/// `take` on the bones of `human`, at its own rate. The ground is wherever the source has it.
pub fn retarget(take: &Take, roles: &Roles, human: &Human) -> Take {
    let source = Source { roles, still: take.skeleton.rest().placed(&take.skeleton) };
    let aligned = align(&source, human);
    let legs = [LEFT, RIGHT].map(|side| source.limb(side, LEG));
    let scale = human.leg_length() / legs[LEFT].length(&source.still);
    let ankle = human.still.bone(human.leg[LEFT].end).at.z - scale * source.still.bone(legs[LEFT].end).at.z;
    let floor = source.floor(take, human, scale);
    let mut base = human.skeleton.rest();
    for side in [LEFT, RIGHT] {
        if !roles.has_fingers(side) {
            close(human, side, RELAXED, &mut base);
        }
    }
    let mut theirs = Posed::default();
    let mut out = Take::new(human.skeleton.clone(), take.fps, Vec::with_capacity(take.poses.len()));
    let mut moved = vec![false; human.skeleton.len()];
    let known = |bone: u16| take.moved[usize::from(bone)];
    for bone in human.spine.iter().chain([&human.root, &human.pelvis]) {
        moved[usize::from(*bone)] = known(roles.pelvis);
    }
    for bone in &human.neck {
        moved[usize::from(*bone)] = roles.neck.last().is_some_and(|head| known(*head));
    }
    for side in [LEFT, RIGHT] {
        for (part, bone) in &roles.sides[side] {
            if let Some(to) = bone_of(human, side, *part).filter(|_| !matches!(part, Part::Finger(..)) || roles.has_fingers(side)) {
                moved[usize::from(to)] = known(*bone);
            }
        }
    }
    for pose in &take.poses {
        pose.place(&take.skeleton, &mut theirs);
        let turned = |bone: u16| source.turned(&theirs, bone);
        let mut mine = base.clone();
        let mut turns: Vec<Option<Quat>> = vec![None; human.skeleton.len()];
        let mut give = |bone: u16, turn: Quat| turns[usize::from(bone)] = Some(turn * human.still.bone(bone).turn);
        let hips = turned(roles.pelvis);
        give(human.pelvis, hips * aligned.middle);
        let back = spread(hips, &roles.spine.iter().map(|bone| turned(*bone)).collect::<Vec<_>>(), human.spine.len());
        for (bone, turn) in human.spine.iter().zip(&back) {
            give(*bone, *turn * aligned.middle);
        }
        let chest = back.last().copied().unwrap_or(hips);
        for (bone, turn) in human.neck.iter().zip(spread(chest, &roles.neck.iter().map(|bone| turned(*bone)).collect::<Vec<_>>(), human.neck.len())) {
            give(*bone, turn * aligned.middle);
        }
        for side in [LEFT, RIGHT] {
            for (part, bone) in &roles.sides[side] {
                if matches!(part, Part::Finger(..)) && !roles.has_fingers(side) {
                    continue;
                }
                if let (Some(to), Some(align)) = (bone_of(human, side, *part), aligned.sides[side].get(part)) {
                    give(to, turned(*bone) * *align);
                }
            }
        }
        // From the root outwards, so that every bone already knows how its parent stands.
        let mut world: Vec<Place> = Vec::with_capacity(turns.len());
        for (bone, turn) in turns.iter().enumerate() {
            let parent = human.skeleton.parent(bone as u16).map_or(Place::HERE, |parent| world[usize::from(parent)]);
            let own = mine.bone(bone as u16);
            if let Some(turn) = turn {
                own.turn = (parent.turn.conjugate() * *turn).normalize();
            }
            world.push(own.within(&parent));
        }
        let mut posed = human.place(&mine);
        let goal = source.hips(&theirs) * scale + Vec3::Z * ankle;
        human.shift(&mut mine, goal - human.hips(&posed));
        mine.place(&human.skeleton, &mut posed);
        let feet = legs.map(|leg| goal + (theirs.bone(leg.end).at - source.hips(&theirs)) * scale);
        // Hips of another width can put a foot just out of reach. Then they come along by those few millimetres.
        for _ in 0..3 {
            // Somebody who stands on her hands comes down to them when her arms are short.
            for (side, (goal, held)) in hands(&source, human, &theirs, &posed, floor, scale).into_iter().enumerate() {
                let way = goal - posed.bone(human.arm[side].root).at;
                let short = way.length() - human.arm[side].longest(&posed);
                if held > 0.0 && short > 0.0 {
                    human.shift(&mut mine, way.normalize() * short * held);
                    mine.place(&human.skeleton, &mut posed);
                }
            }
            for side in [LEFT, RIGHT] {
                let way = feet[side] - posed.bone(human.leg[side].root).at;
                let short = way.length() - human.leg[side].longest(&posed);
                if short > 0.0 {
                    human.shift(&mut mine, way.normalize() * short);
                    mine.place(&human.skeleton, &mut posed);
                }
            }
        }
        for side in [LEFT, RIGHT] {
            let foot = posed.bone(human.leg[side].end).turn;
            human.leg[side].reach(&human.skeleton, &mut mine, &mut posed, feet[side], foot);
        }
        for (side, (goal, _)) in hands(&source, human, &theirs, &posed, floor, scale).into_iter().enumerate() {
            let hand = posed.bone(human.arm[side].end).turn;
            human.arm[side].reach(&human.skeleton, &mut mine, &mut posed, goal, hand);
        }
        out.poses.push(mine);
    }
    out.moved = moved;
    out.curves.clone_from(&take.curves);
    out.touches.clone_from(&take.touches);
    steady(&mut out.poses);
    out
}

/// How far each hand and foot is from where it was on the source, in metres and in lengths of its own limb: the worst of all
/// frames for the left hand, the right hand, the left foot and the right foot. A limb that cannot reach that far counts too.
pub fn error(take: &Take, roles: &Roles, human: &Human, made: &Take) -> [f32; 4] {
    let source = Source { roles, still: take.skeleton.rest().placed(&take.skeleton) };
    let scale = human.leg_length() / source.limb(LEFT, LEG).length(&source.still);
    let ground = Vec3::Z * (human.still.bone(human.leg[LEFT].end).at.z - scale * source.still.bone(source.limb(LEFT, LEG).end).at.z);
    let floor = source.floor(take, human, scale);
    let mut worst = [0.0f32; 4];
    for (pose, own) in take.poses.iter().zip(&made.poses) {
        let (theirs, mine) = (pose.placed(&take.skeleton), human.place(own));
        for (side, (goal, _)) in hands(&source, human, &theirs, &mine, floor, scale).into_iter().enumerate() {
            let foot = source.hips(&theirs) * scale + ground + (theirs.bone(source.limb(side, LEG).end).at - source.hips(&theirs)) * scale;
            worst[side] = worst[side].max(goal.distance(mine.bone(human.arm[side].end).at));
            worst[side + 2] = worst[side + 2].max(foot.distance(mine.bone(human.leg[side].end).at));
        }
    }
    worst
}

/// Keeps every turn on the side of the one before it. The same turn can be written in two ways, and a blend between them would go
/// the long way around.
pub fn steady(poses: &mut [Pose]) {
    for index in 1..poses.len() {
        let (before, now) = poses.split_at_mut(index);
        let before = &before[index - 1];
        for bone in 0..before.bones().len() {
            let own = now[0].bone(bone as u16);
            if own.turn.dot(before.bones()[bone].turn) < 0.0 {
                own.turn = -own.turn;
            }
        }
    }
}

/// Retarget a clip onto another skeleton with the same bone names.
pub fn onto(take: &Take, human: &Human) -> anyhow::Result<Take> {
    let mut out = if same(&take.skeleton, &human.skeleton) { take.clone() } else { retarget(take, &Roles::of(&take.skeleton)?, human) };
    for side in [LEFT, RIGHT] {
        if human.fingers[side][1].iter().all(|bone| !out.moved[usize::from(*bone)]) {
            out.poses.iter_mut().for_each(|pose| close(human, side, RELAXED, pose));
        }
    }
    Ok(out)
}

fn same(a: &Skeleton, b: &Skeleton) -> bool {
    a.names() == b.names() && a.rest().bones().iter().zip(b.rest().bones()).all(|(a, b)| a.at.distance(b.at) < 1e-5 && a.turn.angle_between(b.turn) < 1e-3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_back_of_two_bones_bends_one_of_five() {
        let turns = [0.4, 0.8].map(Quat::from_rotation_x);
        let bent: Vec<f32> = spread(Quat::IDENTITY, &turns, 5).iter().map(|turn| turn.to_axis_angle().1).collect();
        for (bend, wanted) in bent.iter().zip([0.16, 0.32, 0.48, 0.64, 0.8]) {
            assert!((bend - wanted).abs() < 1e-3, "{bent:?}");
        }
    }

    #[test]
    fn a_leg_folded_up_along_the_back_turns_about_the_hips() {
        let turn = aim(Vec3::NEG_Z, Vec3::new(0.0, 0.05, 1.0).normalize(), Vec3::X);
        assert!((turn * Vec3::NEG_Z).distance(Vec3::new(0.0, 0.05, 1.0).normalize()) < 1e-3);
        assert!((turn * Vec3::X).distance(Vec3::X) < 1e-3, "the knee keeps pointing to the front or the back");
    }
}
