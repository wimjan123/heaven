//! A whole recording of somebody, put on somebody else. Knowing what comes, it can do better than [`Watched`] does for one moment: a foot that
//! stands stays on its spot, and an arm that has to go around her body goes there in time instead of jumping.

use std::sync::Arc;

use glam::{Quat, Vec3};

use crate::{
    Human, LEFT, Pose, Posed, RIGHT, Shell, Take, Touch, Watched, repair,
    shell::{Aside, Rests, TURNS, on_chest, turn_finger, turns},
};

/// Seconds over which an arm goes aside for a body, and back again.
const EASES: f32 = 0.09;
/// How often what is left is taken away again.
const ROUNDS: usize = 12;
/// How much of the way that an arm went aside is left for the next round.
const STAYS: f32 = 0.7;
/// Metres that a wrist goes past her before it is somewhere else.
const PASSES: f32 = 0.08;
/// How much of its length an arm stretches at most to get out of her.
const STRETCHES: f32 = 0.96;
/// And how often once the hands have turned back to where they touched.
const AFTER: usize = 3;

/// Seconds over which her hips may get higher or lower than his.
const RIDES: f32 = 0.25;

/// What somebody has on her feet that is hard, such as the shell of a hard boot: the points of its sole at rest, left and right, each with the
/// bone that it hangs from.
pub type Boots = [Vec<(u16, Vec3)>; 2];

/// `rows` are even in time. She begins where the axes do and looks along [`crate::AHEAD`], on a ground at zero, in shoes whose soles are
/// `lift` under her own.
pub fn act(human: &Human, rows: &[(Watched, Touch)], fps: f32, lift: f32, shell: &Shell, boots: &Boots) -> Take {
    if rows.is_empty() {
        return Take::new(Arc::clone(&human.skeleton), fps, vec![human.skeleton.rest()]);
    }
    let mut posed = Posed::default();
    let near = shell.is_empty();
    let mut lay = |body: &Watched, shell: &Shell| {
        let mut pose = human.skeleton.rest();
        body.lay_as(human, &mut pose, None, shell, near);
        body.tread(human, &mut pose, &mut posed, 0.0, &|_| 0.0);
        pose
    };
    let poses: Vec<Pose> = rows.iter().map(|it| lay(&it.0, &Shell::default())).collect();
    // Where each hand is on her instead of on whoever performs, which comes and goes gently as well.
    let mut on_her: Vec<Pose> = if shell.is_empty() { Vec::new() } else { rows.iter().map(|it| lay(&it.0, shell)).collect() };
    let mut out = Take::new(Arc::clone(&human.skeleton), fps, poses);
    ride(human, rows, &mut out);
    calm(human, &mut out.poses);
    calm(human, &mut on_her);
    for side in [LEFT, RIGHT] {
        let hand = |pose: &Pose| {
            let posed = human.place(pose);
            let (back, hand) = (human.turned(&posed, human.chest()).conjugate(), posed.bone(human.arm[side].end));
            (back * (hand.at - posed.bone(human.chest()).at), back * hand.turn)
        };
        let goes = on_her.iter().zip(&out.poses).map(|(to, from)| {
            let ((to, now), (from, was)) = (hand(to), hand(from));
            let turn = now * was.conjugate();
            (to - from, (if turn.w < 0.0 { -turn } else { turn }).to_scaled_axis())
        });
        let (goes, turns): (Vec<Vec3>, Vec<Vec3>) = goes.unzip();
        let eased = |goes: &[Vec3]| ease(goes, EASES * fps, |it| it, |it| it);
        for ((wrist, hand), pose) in eased(&goes).into_iter().zip(eased(&turns)).zip(&mut out.poses) {
            pose.place(&human.skeleton, &mut posed);
            Aside { wrist, hand, elbow: 0.0 }.apply(human, pose, &mut posed, side);
        }
    }
    out.touches = rows.iter().map(|it| it.1).collect();
    if out.touches.iter().any(|it| *it != Touch::NONE) {
        repair::plant(&mut out, human);
    }
    let about: Vec<_> = rows.iter().map(|it| (it.0.rests(), it.0.together())).collect();
    aside(&mut out.poses, human, shell, fps, &about);
    for limb in human.arm.iter().filter(|_| !shell.is_empty()) {
        still(&mut out.poses, [limb.root, limb.middle, limb.end].into_iter());
    }
    for pose in &mut out.poses {
        if lift > 0.0 {
            repair::on_shoes(pose, &mut posed, human, lift, 0.0);
        }
        pose.place(&human.skeleton, &mut posed);
        // A hard sole does not bend with the foot, so a heel that comes up lifts all of it over its tip.
        for side in [LEFT, RIGHT] {
            let point = |(bone, at): &(u16, Vec3)| (posed.bone(*bone).at + human.turned(&posed, *bone) * (*at - human.still.bone(*bone).at)).z;
            let low = boots[side].iter().map(point).fold(f32::INFINITY, f32::min);
            if low < 0.0 {
                let foot = *posed.bone(human.leg[side].end);
                human.leg[side].reach(&human.skeleton, pose, &mut posed, foot.at - Vec3::Z * low, foot.turn);
            }
        }
    }
    out
}

/// Her hips go up and down as his do. So far they go by the lowest point below them, and that is another one on her shoes than on his feet
/// whenever a foot rolls, which would show in all of her. Only what they differ by for a while stays, such as in a squat.
fn ride(human: &Human, rows: &[(Watched, Touch)], take: &mut Take) {
    // Without a foot that stands nothing brings one out of the ground afterwards.
    let Some(high) = rows.iter().map(|it| it.0.high()).collect::<Option<Vec<f32>>>().filter(|_| rows.iter().any(|it| it.1 != Touch::NONE)) else { return };
    let differs = high.iter().zip(&take.poses).map(|(high, pose)| Vec3::Z * (human.hips(&human.place(pose)).z - high * human.leg_length()));
    let differs: Vec<Vec3> = differs.collect();
    for ((pose, now), soon) in take.poses.iter_mut().zip(&differs).zip(repair::blur(&differs, RIDES * take.fps)) {
        human.shift(pose, soon - *now);
    }
}

/// Takes the tremble of single pictures out of her hands and fingers, whose points are the smallest that a camera sees.
fn calm(human: &Human, poses: &mut [Pose]) {
    for side in [LEFT, RIGHT] {
        still(poses, human.fingers[side].iter().flatten().copied().chain([human.arm[side].end]));
    }
}

/// Each of these bones turns as it does on average in a picture and the two beside it.
fn still(poses: &mut [Pose], bones: impl Iterator<Item = u16>) {
    for bone in bones {
        let turns: Vec<Quat> = poses.iter().map(|it| it.bones()[usize::from(bone)].turn).collect();
        for (at, pose) in poses.iter_mut().enumerate() {
            let near = [turns[at.saturating_sub(1)], turns[(at + 1).min(turns.len() - 1)]];
            let sum = near.into_iter().fold(turns[at] * 2.0, |sum, it| sum + if it.dot(turns[at]) < 0.0 { -it } else { it });
            pose.bone(bone).turn = sum.normalize();
        }
    }
}

/// Brings the arms out of her without a jolt.
fn aside(poses: &mut [Pose], human: &Human, shell: &Shell, fps: f32, about: &[([Rests; 2], f32)]) {
    if shell.is_empty() || poses.is_empty() {
        return;
    }
    let mut posed = Posed::default();
    let mut goes = [LEFT, RIGHT].map(|_| vec![Aside::default(); poses.len()]);
    let tips: Vec<[Vec3; 2]> = poses
        .iter_mut()
        .map(|pose| {
            pose.place(&human.skeleton, &mut posed);
            [LEFT, RIGHT].map(|side| on_chest(human, &posed, side))
        })
        .collect();
    // Where each wrist is from its shoulder before that, on the axes of her chest.
    let arms = [LEFT, RIGHT].map(|side| {
        let from = poses.iter().map(|pose| {
            let posed = human.place(pose);
            let [shoulder, _, wrist] = human.arm[side].joints(&posed);
            human.turned(&posed, human.chest()).conjugate() * (wrist - shoulder)
        });
        from.collect::<Vec<Vec3>>()
    });
    let long = [LEFT, RIGHT].map(|side| human.arm[side].length(&human.still) * STRETCHES);
    for round in 0..ROUNDS + AFTER {
        // Only once the arms are out of her, because a hand that turns while its wrist still goes aside sends that ever further away.
        for side in [LEFT, RIGHT].into_iter().filter(|_| round == ROUNDS) {
            let hands = goes[side].iter().zip(poses.iter()).zip(about.iter().zip(&tips)).map(|((goes, pose), ((rests, _), tips))| {
                let mut pose = pose.clone();
                pose.place(&human.skeleton, &mut posed);
                goes.apply(human, &mut pose, &mut posed, side);
                shell.keeps(human, &pose, &posed, side, &rests[side], tips[side])
            });
            let hands = ease(&hands.collect::<Vec<Vec3>>(), EASES * fps, |it| it, |it| it);
            goes[side].iter_mut().zip(hands).for_each(|(goes, hand)| goes.hand = hand);
        }
        for side in [LEFT, RIGHT] {
            let costs: Vec<_> = goes[side]
                .iter()
                .zip(poses.iter())
                .map(|(goes, pose)| {
                    let mut pose = pose.clone();
                    pose.place(&human.skeleton, &mut posed);
                    Aside { elbow: 0.0, ..*goes }.apply(human, &mut pose, &mut posed, side);
                    shell.costs(human, &posed, side)
                })
                .collect();
            for (goes, elbow) in goes[side].iter_mut().zip(ease(&calmest(&costs, fps), EASES * fps, |it| Vec3::X * it, |it| it.x)) {
                goes.elbow = elbow;
            }
        }
        let mut pushes = [LEFT, RIGHT].map(|side| {
            let push = goes[side].iter().zip(poses.iter()).zip(about.iter().zip(&arms[side])).map(|((goes, pose), ((rests, _), from))| {
                let mut pose = pose.clone();
                pose.place(&human.skeleton, &mut posed);
                goes.apply(human, &mut pose, &mut posed, side);
                shell.swings(human, &posed, side, &rests[side], from.length(), shell.push(human, &posed, side, &rests[side]))
            });
            push.collect::<Vec<Vec3>>()
        });
        // Hands that hold each other go together, as far as the one that has to go further.
        for (frame, (_, together)) in about.iter().enumerate() {
            let [left, right] = [LEFT, RIGHT].map(|side| pushes[side][frame]);
            let both = if left.length() > right.length() { left } else { right };
            pushes[LEFT][frame] = left.lerp(both, *together);
            pushes[RIGHT][frame] = right.lerp(both, *together);
        }
        for side in [LEFT, RIGHT] {
            // Easing takes an arm further than it has to, so it comes back a little each time, but for the last ones.
            let stays = if round < ROUNDS - 2 { STAYS } else { 1.0 };
            let wrists: Vec<Vec3> = goes[side].iter().zip(&pushes[side]).map(|(goes, push)| goes.wrist * stays + *push).collect();
            for ((goes, wrist), from) in goes[side].iter_mut().zip(ease_by(&wrists, EASES * fps, &arms[side], |it| it, |it| it)).zip(&arms[side]) {
                // No further than her arm is long. One that is asked for more only gets straight, and nothing takes it aside any more.
                goes.wrist = (*from + wrist).clamp_length_max(long[side].max(from.length())) - *from;
            }
        }
    }
    for side in [LEFT, RIGHT] {
        for (goes, pose) in goes[side].iter().zip(poses.iter_mut()) {
            pose.place(&human.skeleton, &mut posed);
            goes.apply(human, pose, &mut posed, side);
        }
        for finger in (0..5).flat_map(|it| [it; 3]) {
            let turns = poses.iter_mut().zip(about).map(|(pose, (rests, _))| {
                pose.place(&human.skeleton, &mut posed);
                shell.finger(human, &posed, side, finger, &rests[side])
            });
            let turns = ease(&turns.collect::<Vec<Vec3>>(), EASES * fps * 0.5, |it| it, |it| it);
            for (pose, turn) in poses.iter_mut().zip(turns) {
                pose.place(&human.skeleton, &mut posed);
                turn_finger(human, pose, &mut posed, side, finger, turn);
            }
        }
    }
}

/// The way of an elbow through all of its costs that turns the least on the whole.
fn calmest(costs: &[[f32; TURNS]], fps: f32) -> Vec<f32> {
    // An elbow turns so many radians in a picture without looking hasty.
    let quick = 1.0 / fps;
    let mut best = vec![costs[0]];
    let mut from = Vec::with_capacity(costs.len());
    for costs in &costs[1..] {
        let last = best.last().expect("there is one");
        let mut came = [0; TURNS];
        let next = std::array::from_fn(|to| {
            let (least, way) =
                (0..TURNS).map(|it| (last[it] + ((turns(it) - turns(to)) / quick).powi(2), it)).min_by(|a, b| a.0.total_cmp(&b.0)).expect("there are some");
            came[to] = way;
            least + costs[to]
        });
        best.push(next);
        from.push(came);
    }
    let mut at = (0..TURNS).min_by(|a, b| best[best.len() - 1][*a].total_cmp(&best[best.len() - 1][*b])).expect("there are some");
    let mut out = vec![turns(at)];
    for came in from.iter().rev() {
        at = came[at];
        out.push(turns(at));
    }
    out.reverse();
    out
}

/// Goes as far as the furthest near it, and gently there and back.
fn ease<T: Copy>(goes: &[T], wide: f32, open: impl Fn(T) -> Vec3, close: impl Fn(Vec3) -> T) -> Vec<T> {
    ease_by(goes, wide, &[], open, close)
}

/// The same for something that is at a place at each moment. What went aside at one place says little about another, so for an arm that swings
/// past her quickly it lasts shorter, and there nobody sees it start and stop.
fn ease_by<T: Copy>(goes: &[T], wide: f32, places: &[Vec3], open: impl Fn(T) -> Vec3, close: impl Fn(Vec3) -> T) -> Vec<T> {
    let reach = (wide * 2.5).ceil() as isize;
    let weights: Vec<f32> = (-reach..=reach).map(|it| (-0.5 * (it as f32 / wide.max(0.1)).powi(2)).exp()).collect();
    let goes: Vec<Vec3> = goes.iter().map(|it| open(*it)).collect();
    let far = |a: usize, b: usize| places.get(a).zip(places.get(b)).map_or(0.0, |(a, b)| a.distance_squared(*b));
    (0..goes.len() as isize)
        .map(|at| {
            let near = || {
                (-reach..=reach).zip(&weights).filter_map(|(by, weight)| {
                    let one = usize::try_from(at + by).ok()?;
                    Some((goes.get(one)?, *weight * (-0.5 * far(at as usize, one) / (PASSES * PASSES)).exp()))
                })
            };
            // What goes far counts for more, so that the way out does not shrink to its average with moments in which nothing was in the way.
            let most = near().map(|(it, weight)| it.length() * weight.min(0.2) * 5.0).fold(1e-6, f32::max);
            let share = |it: &Vec3| 0.15 + (it.length() / most).min(1.0);
            let total: f32 = near().map(|(it, weight)| weight * share(it)).sum();
            close(near().map(|(it, weight)| *it * (weight * share(it))).sum::<Vec3>() / total)
        })
        .collect()
}

/// Brings somebody who was worked out for a flat ground at `low` over one that is not. Her hips go with the lower foot.
pub fn over(human: &Human, pose: &mut Pose, posed: &mut Posed, low: f32, ground: &dyn Fn(Vec3) -> f32) {
    let up = [LEFT, RIGHT].map(|side| ground(human.sole(posed, side).iter().sum::<Vec3>() / 2.0) - low);
    if up.iter().all(|it| it.abs() < 1e-3) {
        return;
    }
    let hips = up[LEFT].min(up[RIGHT]);
    let feet = [LEFT, RIGHT].map(|side| *posed.bone(human.leg[side].end));
    human.shift(pose, Vec3::Z * hips);
    pose.place(&human.skeleton, posed);
    for side in [LEFT, RIGHT] {
        human.leg[side].reach(&human.skeleton, pose, posed, feet[side].at + Vec3::Z * up[side], feet[side].turn);
    }
}

/// The pose of a take that begins here and faces so many radians to her left, on her own root.
pub fn placed(human: &Human, pose: &Pose, at: Vec3, faces: f32) -> Pose {
    let mut out = pose.clone();
    let turn = Quat::from_rotation_z(faces);
    let root = out.bone(human.root);
    (root.at, root.turn) = (at + turn * root.at, turn * root.turn);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AHEAD, mannequin};

    /// Somebody thinner who lets a hand glide over his belly from one side to the other and back, and then puts it behind his back.
    fn recording(human: &Human) -> Vec<(Watched, Touch)> {
        let belly = human.still.bone(human.spine[1]).at;
        (0..150)
            .map(|frame| {
                let at = frame as f32 / 30.0;
                let mut pose = human.skeleton.rest();
                let mut posed = human.place(&pose);
                let limb = human.arm[LEFT];
                let turn = posed.bone(limb.end).turn;
                let goal = if at < 3.0 {
                    belly + AHEAD * 0.06 + Vec3::X * (0.16 * (at * 2.5).cos())
                } else {
                    belly + Vec3::X * 0.22 - AHEAD * (0.05 * (at - 3.0) - 0.06)
                };
                limb.reach(&human.skeleton, &mut pose, &mut posed, goal, turn);
                (crate::watched::perfect(human, &pose), Touch::HEEL[LEFT].with(Touch::BALL[LEFT]).with(Touch::HEEL[RIGHT]).with(Touch::BALL[RIGHT]))
            })
            .collect()
    }

    #[test]
    fn an_arm_goes_around_her_without_a_jolt() {
        let human = mannequin::human();
        let shell = crate::shell::tests::dressed(&human);
        let rows = recording(&human);
        let wrists = |take: &Take| take.poses.iter().map(|it| human.place(it).bone(human.arm[LEFT].end).at).collect::<Vec<_>>();
        let raw = act(&human, &rows, 30.0, 0.0, &Shell::default(), &Boots::default());
        let take = act(&human, &rows, 30.0, 0.0, &shell, &Boots::default());
        let step = |at: &[Vec3]| at.windows(2).map(|it| it[0].distance(it[1])).fold(0.0, f32::max);
        let (before, after) = (step(&wrists(&raw)), step(&wrists(&take)));
        assert!(after < before + 0.03, "the wrist goes {after} m in a picture, and {before} m before");
        let inside = |take: &Take| {
            let deep = take.poses.iter().map(|it| crate::shell::tests::deepest(&shell, &human, &human.place(it), LEFT));
            (deep.clone().filter(|it| *it > 0.01).count(), deep.fold(0.0, f32::max))
        };
        assert!(inside(&raw).0 > 60, "it is in her for a while: {:?}", inside(&raw));
        assert!(inside(&take).0 < 4 && inside(&take).1 < 0.02, "and nearly never afterwards: {:?}", inside(&take));
    }

    #[test]
    fn an_arm_beside_a_knee_stays_on_that_side_of_it() {
        let human = mannequin::human();
        let shell = crate::shell::tests::dressed(&human);
        // Down on her heels, with an arm that hangs just outside of her left knee.
        let mut pose = human.skeleton.rest();
        for side in [LEFT, RIGHT] {
            for (bone, by) in [(human.leg[side].root, -1.7), (human.leg[side].middle, 0.4)] {
                let posed = human.place(&pose);
                human.stand(&mut pose, &posed, bone, Quat::from_rotation_x(by) * human.still.bone(bone).turn);
            }
        }
        let mut posed = human.place(&pose);
        let [hip, knee, _] = human.leg[LEFT].joints(&posed);
        let (limb, middle) = (human.arm[LEFT], hip.lerp(knee, 0.7));
        let turn = posed.bone(limb.end).turn;
        for outside in [0.03, -0.03] {
            limb.reach(&human.skeleton, &mut pose, &mut posed, middle + Vec3::new(outside, 0.0, -0.02), turn);
            let rows = vec![(crate::watched::perfect(&human, &pose), Touch::NONE); 30];
            let take = act(&human, &rows, 30.0, 0.0, &shell, &Boots::default());
            let posed = human.place(&take.poses[15]);
            let [hip, knee, _] = human.leg[LEFT].joints(&posed);
            let wrist = posed.bone(limb.end).at;
            let share = (wrist - hip).dot(knee - hip) / hip.distance_squared(knee);
            let off = wrist - hip.lerp(knee, share.clamp(0.0, 1.0));
            assert!(off.x * outside > 0.0 && off.length() > 0.1, "{outside} aside: {off}");
        }
    }

    #[test]
    fn what_goes_aside_for_a_moment_does_not_last_for_an_arm_that_passes() {
        let mut goes = vec![Vec3::ZERO; 21];
        goes[10] = Vec3::X * 0.1;
        let stays = ease_by(&goes, 3.0, &[Vec3::ZERO; 21], |it| it, |it| it);
        let passes: Vec<Vec3> = (0..21).map(|it| Vec3::Z * 0.1 * it as f32).collect();
        let passes = ease_by(&goes, 3.0, &passes, |it| it, |it| it);
        assert!(passes[12].x < stays[12].x * 0.4, "{} and {}", passes[12].x, stays[12].x);
        assert!(passes[10].x > stays[10].x);
    }

    #[test]
    fn a_thumb_does_not_lift_a_hand_that_lies_on_a_head() {
        let human = mannequin::human();
        let shell = crate::shell::tests::dressed(&human);
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        let (limb, top) = (human.arm[LEFT], human.still.bone(human.head()).at + Vec3::Z * 0.2);
        // Flat above her head, with the thumb down into it.
        let flat = Quat::from_rotation_arc((posed.bone(limb.end).at - posed.bone(limb.middle).at).normalize(), Vec3::NEG_X) * posed.bone(limb.end).turn;
        limb.reach(&human.skeleton, &mut pose, &mut posed, top + Vec3::new(0.09, 0.0, 0.03), flat);
        let root = human.fingers[LEFT][0][0];
        let arm = crate::grasp::tips(&human, &posed, LEFT)[0] - posed.bone(root).at;
        let down = Quat::from_rotation_arc(arm.normalize(), Vec3::new(-0.5, 0.0, -0.9).normalize());
        let before = pose.clone();
        human.stand(&mut pose, &posed, root, down * posed.bone(root).turn);
        let thumb = |pose: &Pose| {
            let posed = human.place(pose);
            let at = crate::grasp::tips(&human, &posed, LEFT)[0];
            (at, posed.bone(limb.end).at.z)
        };
        let poses = [&before, &pose].map(|pose| {
            let mut poses = vec![pose.clone(); 20];
            let rests = crate::watched::perfect(&human, pose).rests();
            aside(&mut poses, &human, &shell, 30.0, &vec![(rests, 0.0); 20]);
            thumb(&poses[10])
        });
        assert!(poses[1].1 < poses[0].1 + 0.01, "it lifts the hand from {} to {}", poses[0].1, poses[1].1);
        assert!(poses[1].0.z > thumb(&pose).0.z + 0.01, "and comes out itself: {} from {}", poses[1].0, thumb(&pose).0);
    }

    #[test]
    fn an_arm_that_hangs_beside_a_coat_goes_aside_as_bent_as_it_was() {
        let human = mannequin::human();
        let shell = crate::shell::tests::dressed(&human);
        // Down beside somebody thin, a hand's breadth off him and a little bent.
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        let limb = human.arm[LEFT];
        let [shoulder, elbow, wrist] = limb.joints(&posed);
        let long = shoulder.distance(elbow) + elbow.distance(wrist);
        let turn = posed.bone(limb.end).turn;
        limb.reach(&human.skeleton, &mut pose, &mut posed, shoulder + Vec3::new(-0.04, 0.0, -0.95).normalize() * long * 0.96, turn);
        let inside = crate::shell::tests::deepest(&shell, &human, &posed, LEFT);
        assert!(inside > 0.02, "it hangs in her coat: {inside}");
        let take = act(&human, &vec![(crate::watched::perfect(&human, &pose), Touch::NONE); 20], 30.0, 0.0, &shell, &Boots::default());
        let after = human.place(&take.poses[10]);
        let far = |posed: &Posed| limb.joints(posed)[0].distance(limb.joints(posed)[2]) / long;
        assert!((far(&after) - far(&posed)).abs() < 0.03, "{} of its length, and {} before", far(&after), far(&posed));
        assert!(crate::shell::tests::deepest(&shell, &human, &after, LEFT) < 0.01);
    }

    #[test]
    fn hands_on_a_head_stay_on_it() {
        let human = mannequin::human();
        let shell = crate::shell::tests::dressed(&human);
        let mut pose = human.skeleton.rest();
        let mut posed = human.place(&pose);
        let top = human.still.bone(human.head()).at + Vec3::Z * 0.2;
        for (side, out) in [(LEFT, Vec3::X), (RIGHT, Vec3::NEG_X)] {
            let limb = human.arm[side];
            let along = (posed.bone(limb.end).at - posed.bone(limb.middle).at).normalize();
            let flat = Quat::from_rotation_arc(along, -out) * posed.bone(limb.end).turn;
            limb.reach(&human.skeleton, &mut pose, &mut posed, top + out * 0.13 + Vec3::Z * 0.01 - AHEAD * 0.04 * out.x, flat);
        }
        let rows = vec![(crate::watched::perfect(&human, &pose), Touch::NONE); 20];
        let take = act(&human, &rows, 30.0, 0.0, &shell, &Boots::default());
        let after = human.place(&take.poses[10]);
        for side in [LEFT, RIGHT] {
            let went = after.bone(human.arm[side].end).at - posed.bone(human.arm[side].end).at;
            let tips = crate::shell::ends(&human, &after, side) - crate::shell::ends(&human, &posed, side);
            assert!(went.length() < 0.06 && tips.length() < 0.06, "the wrist goes {went} and the fingers {tips}");
        }
    }

    #[test]
    fn she_does_not_bob_when_a_foot_rolls_in_a_long_boot() {
        let human = mannequin::human();
        // He stands on his left foot and rolls the right one up and down on its tip, with his hips where they are.
        let rows: Vec<_> = (0..60)
            .map(|frame| {
                let mut pose = human.skeleton.rest();
                let posed = human.place(&pose);
                let foot = human.leg[RIGHT].end;
                human.stand(&mut pose, &posed, foot, Quat::from_rotation_x(0.35 * (frame as f32 * 0.5).sin()) * posed.bone(foot).turn);
                let mut body = crate::watched::perfect(&human, &pose);
                let hips = human.hips(&posed).z;
                let points = &body.points;
                let low = points[29..33].iter().map(|it| it.z).fold(f32::INFINITY, f32::min) - (points[23].z + points[24].z) / 2.0;
                body.off = Some((hips + low) / body.leg());
                (body, Touch::HEEL[LEFT].with(Touch::BALL[LEFT]))
            })
            .collect();
        let take = act(&human, &rows, 30.0, 0.03, &Shell::default(), &Boots::default());
        let high: Vec<f32> = take.poses.iter().map(|it| human.hips(&human.place(it)).z).collect();
        let step = high.windows(2).map(|it| (it[1] - it[0]).abs()).fold(0.0, f32::max);
        assert!(step < 0.002, "her hips go {step} m in a picture");
    }

    #[test]
    fn a_hard_boot_rolls_over_its_tip() {
        let human = mannequin::human();
        // Up on her toes, in boots that reach 10 cm further than her toes and are 3 cm thick.
        let mut pose = human.skeleton.rest();
        for side in [LEFT, RIGHT] {
            let posed = human.place(&pose);
            let foot = human.leg[side].end;
            human.stand(&mut pose, &posed, foot, Quat::from_rotation_x(0.6) * posed.bone(foot).turn);
        }
        let rows = vec![(crate::watched::perfect(&human, &pose), Touch::NONE); 4];
        let boots: Boots = [LEFT, RIGHT].map(|side| {
            let [heel, ball] = human.sole(&human.still, side);
            [heel - AHEAD * 0.08, ball + AHEAD * 0.17].map(|at| (human.leg[side].end, at - Vec3::Z * 0.03)).to_vec()
        });
        let take = act(&human, &rows, 30.0, 0.03, &Shell::default(), &boots);
        let posed = human.place(&take.poses[2]);
        for (bone, at) in boots.iter().flatten() {
            let now = posed.bone(*bone).at + human.turned(&posed, *bone) * (*at - human.still.bone(*bone).at);
            assert!(now.z > -0.002, "{now}");
        }
    }

    #[test]
    fn a_take_begins_where_it_is_put() {
        let human = mannequin::human();
        let pose = placed(&human, &human.skeleton.rest(), Vec3::new(2.0, 1.0, 0.3), 1.2);
        let posed = human.place(&pose);
        assert!((human.turned(&posed, human.pelvis) * AHEAD).distance(Quat::from_rotation_z(1.2) * AHEAD) < 1e-4);
        assert!((human.sole(&posed, LEFT)[0].z - human.sole(&human.still, LEFT)[0].z - 0.3).abs() < 1e-4);
    }
}
