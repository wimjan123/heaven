//! Play a score for each person. Solve on the axes of the score, then lock the
//! contacts on the world clock, including any motion added by the muscles.

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec2, Vec3};
use heaven_anim::{
    BodyMass, Human, Place, Pose, Take, Touch,
    anatomy::{self, Limits},
    clear::{self, BodyPart, BodyShape, HandShape},
    contact::footfalls,
    grasp::{self, Shape},
    handling::HandlingLimits,
    hold::{Grip, Missed, Stand, stand_on},
    mass::GRAVITY,
    measure_with_mass, physicalize,
    prop::{Marks, Parent},
    repair, sink,
    spacetime::{self, SpacetimePlan, Support},
    whole::{Goal, Part},
};

use super::{
    Acted, Played, Scene, clasps, hands,
    motion::{COMES, Motion},
    script::{Script, ease},
};
use crate::solve;

/// Bodies and ground supplied by the player. Distances are in metres.
pub trait Bodies {
    fn human(&self, who: &str) -> Result<Human>;
    fn marks(&self, _who: &str) -> Marks {
        Marks::default()
    }
    /// The material named by a scene. Games can supply their own catalogue.
    fn material(&self, name: &str) -> Result<heaven_asset::Ground> {
        heaven_asset::Grounds::read(include_str!("../../../../assets/grounds.json"))?.find(name)
    }
    /// A motion of somebody that is ready, in the world and on the clock of the scene. Then only her arms and hands change, for what the acts say.
    fn take(&self, _who: &str) -> Option<Take> {
        None
    }
    /// World height in metres. By default the ground lies at zero.
    fn ground(&self) -> Option<&dyn Fn(Vec2) -> f32> {
        None
    }
}

/// A draft keeps the same measurements, and returns their faults with the motion.
#[derive(Clone, Debug)]
pub struct Budget {
    pub limits: HandlingLimits,
    /// Maximum millimetres that a sole wanders from its place while it stands.
    pub slides: f32,
    /// Maximum number of whole-body solves.
    pub rounds: usize,
    pub draft: bool,
}
impl Default for Budget {
    fn default() -> Self {
        Self { limits: HandlingLimits::default(), slides: 10.0, rounds: 3, draft: false }
    }
}
impl Budget {
    pub fn draft() -> Self {
        Self { draft: true, ..Self::default() }
    }
}

struct Body {
    seed: Take,
    plan: SpacetimePlan,
    mass: BodyMass,
    place: Place,
    muscles: bool,
    /// Nobody balances this one any more: it was given, or she lies.
    ready: Option<Take>,
}

fn world(take: &mut Take, human: &Human, place: &Place) {
    for pose in &mut take.poses {
        let root = pose.bone(human.root);
        *root = root.within(place);
    }
}

/// Lays somebody who stands on her back, on the place where she stood. The lowest part of her body lies on that.
fn lie(take: &mut Take, human: &Human, marks: Marks, place: &Place) {
    let back = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let mut flat = Place::new(place.at, place.turn * back);
    let posed = human.place(&take.poses[0]);
    let body = BodyShape::of(human, &posed, marks);
    let low = body.pills().iter().flat_map(|(_, it)| [it.from, it.to].map(|at| (flat.turn * at).z - it.radius)).fold(f32::INFINITY, f32::min);
    flat.at.z -= low;
    world(take, human, &flat);
    take.touches.fill(Touch::NONE);
    // Her arms lie beside her with the palms down, and they stay there while she breathes.
    let posed = human.place(&take.poses[0]);
    let [feet, aside] = [flat.turn * Vec3::NEG_Z, flat.turn * Vec3::X];
    for side in 0..2 {
        let arm = human.arm[side];
        let sign = if side == 0 { 1.0 } else { -1.0 };
        let turn = grasp::turned(human, side, (feet + aside * sign * 0.12).normalize(), Vec3::NEG_Z);
        let shoulder = posed.bone(arm.root).at;
        let mut wrist = shoulder + (feet * 0.955 + aside * sign * 0.24) * arm.length(&posed) * 0.97;
        wrist.z = place.at.z;
        let put = |pose: &mut Pose, wrist: Vec3, up: f32| {
            let mut posed = human.place(pose);
            // An elbow at rest lies beside her, and not in what she lies on.
            let ask = heaven_anim::hold::Ask { elbow: Some(aside * sign + Vec3::Z * up), ..Default::default() };
            let _ = heaven_anim::hold::wrist_to(human, pose, &mut posed, side, Place::new(wrist, turn), &ask);
            posed
        };
        let mut up = 0.3;
        for _ in 0..8 {
            let mut pose = take.poses[0].clone();
            let posed = put(&mut pose, wrist, up);
            let body = BodyShape::of(human, &posed, marks);
            let hand = HandShape::of(human, &posed, side);
            let low = |part: BodyPart| {
                let all = body.pills().iter().filter(move |it| it.0 == part).map(|it| &it.1);
                all.map(|it| it.from.z.min(it.to.z) - it.radius).fold(f32::INFINITY, f32::min)
            };
            let palm = hand.all_pills().map(|it| it.from.z.min(it.to.z) - it.radius).fold(low(BodyPart::Forearm(side)), f32::min);
            wrist.z += place.at.z + 0.0005 - palm;
            up += (4.0 * (place.at.z - low(BodyPart::UpperArm(side)))).clamp(-0.2, 0.2);
        }
        for pose in &mut take.poses {
            put(pose, wrist, up);
        }
    }
}

fn prepare(scene: &Scene, bodies: &dyn Bodies, s: &Script) -> Result<(Vec<Body>, Vec<Acted>)> {
    let mut plans = Vec::new();
    let mut people = Vec::new();
    for (name, person) in &scene.people {
        let human = bodies.human(name).with_context(|| format!("the body of {name}"))?;
        let mass = BodyMass::standard(&human);
        ensure!(mass.total() > 0.0 && mass.total().is_finite(), "the stature of {name}");
        // Keep the balance horizon and the muscle response independent of
        // the display rate. Hands, foot contacts and hinges use the scene clock.
        let mut score = person.score.clone();
        score.fps = 60.0;
        let mut seed = score.seed_take(&human).with_context(|| format!("the score of {name}"))?;
        let fps = seed.fps;
        let score = score.compile()?;
        // A quiet arm hangs near the flank, with some flexion in the elbow.
        for (i, pose) in seed.poses.iter_mut().enumerate() {
            let frame = &score.frames[i];
            let torso = human.chest();
            let breath = 0.009 * (frame.time * 1.65).sin();
            let posed = human.place(pose);
            human.stand(pose, &posed, torso, Quat::from_rotation_x(breath) * posed.bone(torso).turn);
            for side in 0..2 {
                if frame.targets.iter().any(|g| g.part == Part::Hand(side)) {
                    continue;
                }
                let arm = human.arm[side];
                let sign = if side == 0 { 1.0 } else { -1.0 };
                let turn = human.turned(&posed, torso);
                let [a, b, c] = arm.joints(&human.still);
                let upper = turn * Quat::from_rotation_arc((b - a).normalize(), Vec3::new(0.16 * sign, 0.07, -1.0).normalize());
                let lower = turn * Quat::from_rotation_arc((c - b).normalize(), Vec3::new(0.08 * sign, -0.36, -1.0).normalize());
                let mut posed = human.place(pose);
                for (bone, delta) in [(arm.root, upper), (arm.middle, lower), (arm.end, lower)] {
                    human.stand(pose, &posed, bone, delta * human.still.bone(bone).turn);
                    pose.place(&human.skeleton, &mut posed);
                }
                grasp::close(&human, pose, &mut posed, side, &Shape { grip: 0.38, curl: [-0.18, 0.0, 0.04, 0.10, 0.15], ..Default::default() }, 1.0);
            }
        }
        let mut plan = solve::motion(&score, &human, &seed);
        if plan.frames.iter().all(|f| f.supports.is_empty()) {
            for frame in &mut plan.frames {
                for side in 0..2 {
                    for at in human.sole(&human.still, side) {
                        frame.supports.push(Support { at, normal: Vec3::Z, friction: 0.75, weight: 0.25 });
                    }
                    frame.touches = frame.touches.with(Touch::HEEL[side]).with(Touch::BALL[side]);
                }
            }
        }
        let place = Place::new(person.at, Quat::from_rotation_z(person.faces.to_radians()));
        let ready = if let Some(take) = bodies.take(name) {
            let same = take.poses.iter().all(|it| it.bones().len() == human.skeleton.len());
            ensure!(!take.poses.is_empty() && same && take.fps > 0.0, "the ready motion of {name} is of another body");
            Some(on_clock(s, take))
        } else if person.lies {
            let mut take = on_clock(s, seed.clone());
            lie(&mut take, &human, bodies.marks(name), &place);
            Some(take)
        } else {
            None
        };
        let take = ready.clone().unwrap_or_else(|| {
            let mut take = on_clock(s, seed.clone());
            world(&mut take, &human, &place);
            take
        });
        let mut limits = Limits::default();
        if let Some([front, back, side]) = person.boots {
            limits = limits.in_boots(front, back, side);
        }
        plans.push(Body { seed, plan, mass, place, muscles: person.score.muscles, ready });
        people.push(Acted { name: name.clone(), human, take, limits, marks: bodies.marks(name), report: Default::default() });
        ensure!(fps > 0.0, "the clock of {name}");
    }
    Ok((plans, people))
}

fn on_clock(s: &Script, take: Take) -> Take {
    // A motion that is shorter than the scene holds its last pose.
    if s.fps == take.fps && take.poses.len() >= s.frames {
        return take;
    }
    let times: Vec<_> = (0..s.frames).map(|i| s.time(i)).collect();
    take.at_times(&times, s.fps)
}

fn balance(s: &Script, m: &Motion, body: &Body, person: &mut Acted, who: usize, feedback: &[Vec<Goal>]) {
    if let Some(take) = &body.ready {
        person.take = take.clone();
        return;
    }
    let h = &person.human;
    let back = Place::HERE.against(&body.place);
    let mut plan = body.plan.clone();
    let mut seed = body.seed.clone();
    for (i, frame) in plan.frames.iter_mut().enumerate() {
        let t = (i as f32 / plan.fps).min(s.seconds);
        let mut given = [false; 2];
        // Meet the object a little way out. Blend the anticipation into the
        // seed before balance, so the load and planted feet still count.
        for item in &s.items {
            for path in &item.paths {
                if !matches!(path.to,super::script::Target::Mark(w,heaven_anim::prop::Mark::Mouth,_) if w==who) {
                    continue;
                }
                let pitch = 0.075 * ease((t - path.until + 0.65) / 0.6) * ease((path.until + 0.95 - t) / 0.72);
                if pitch > 0.0 {
                    let pose = &mut seed.poses[i];
                    let mut posed = h.place(pose);
                    for &bone in &h.spine {
                        let turn = Quat::from_rotation_x(pitch / h.spine.len() as f32) * posed.bone(bone).turn;
                        h.stand(pose, &posed, bone, turn);
                        pose.place(&h.skeleton, &mut posed);
                    }
                }
            }
        }
        for r in &s.reaches {
            let g = r.grasp;
            if g.who != who || given[g.side] {
                continue;
            }
            let look = (g.from - r.comes - 0.18).max(0.0);
            if t < look || t > g.until + r.goes {
                continue;
            }
            let at = s.frame(t.clamp(g.from, g.until));
            let site = m.props[at][g.prop].site(s.items[g.prop].sheet, g.anchor);
            let here = back.point(site.place.at);
            if t <= g.from + 0.12 && g.from > 0.0 {
                let w = ease((t - look) / 0.15) * ease((g.from + 0.12 - t) / 0.12);
                frame.gaze = Some(frame.gaze.unwrap_or(here).lerp(here, w));
            }
            if t < g.from - r.comes {
                continue;
            }
            given[g.side] = true;
            let share = if t < g.from {
                ease(1.0 - (g.from - t) / r.comes)
            } else if t > g.until {
                ease(1.0 - (t - g.until) / r.goes)
            } else {
                1.0
            };
            let sign = if g.side == 0 { 1.0 } else { -1.0 };
            let palm = back.turn * -site.out();
            let along = back.turn * site.along() * if r.flips { -1.0 } else { 1.0 };
            let (fingers, normal) = match g.grip {
                Grip::Palm(_) => (sign * along.cross(palm), palm),
                Grip::Pinch(..) if site.round => {
                    ((here - h.still.bone(h.arm[g.side].root).at).normalize_or(Vec3::NEG_Y), Vec3::new(-sign, 0.0, -0.4).normalize())
                }
                _ => ((here - h.still.bone(h.arm[g.side].root).at).normalize_or(Vec3::NEG_Y), palm),
            };
            let mut shape = Shape { grip: 0.22, ..Default::default() };
            for f in g.grip.fingers().iter() {
                shape.curl[f.index()] = if matches!(g.grip, Grip::Tip(_)) { -0.22 } else { 0.48 };
            }
            frame.goals.retain(|a| a.part != Part::Hand(g.side));
            let at = if matches!(g.grip, Grip::Palm(_)) { here } else { here - fingers * 0.045 };
            frame.goals.push(Goal { hand: Some([fingers, normal]), shape, much: share, lifts: 0.08, ..Goal::new(Part::Hand(g.side), at) });
        }
        let i = s.frame(t);
        for g in &feedback[i] {
            let mut goal = *g;
            goal.at = back.point(goal.at);
            goal.hand = goal.hand.map(|axes| axes.map(|v| back.turn * v));
            frame.goals.retain(|a| a.part != goal.part);
            frame.goals.push(goal);
        }
        for (p, item) in s.items.iter().enumerate() {
            let mut parent = m.parent(i, p);
            for _ in 0..s.items.len() {
                let Parent::Prop(on, _) = parent else { break };
                parent = m.parent(i, on);
            }
            if matches!(parent,Parent::Hand(holder,_) if holder==who) {
                let force = GRAVITY * item.sheet.weight();
                let load = frame.load.get_or_insert_default();
                let at = back.point(m.props[i][p].place.point(item.sheet.middle()));
                load.point = load.point.lerp(at, force.z / (force.z + load.actual_force.z));
                load.actual_force += force;
                load.expected_force += force;
            }
        }
    }
    let solved = spacetime::solve(&plan, &seed, h, &body.mass);
    let mut take = if body.muscles { physicalize(&solved.take, h, &body.mass, Default::default()) } else { solved.take };
    if body.muscles || walking(&take) && s.steps.iter().all(|step| step.who != who) {
        repair::plant(&mut take, h);
    }
    world(&mut take, h, &body.place);
    repair::clear_trunk(&mut take.poses, h, &[[0.15, 0.105], [0.12, 0.09], [0.155, 0.105]]);
    person.take = on_clock(s, take);
}

/// Metres that a foot may be from the place on a thing that it steps on.
const STANDS: f32 = 0.004;

/// Metres a second at which a thing that nobody holds still falls or slides.
const FALLS: f32 = 0.10;

/// One pelvis cannot always please both feet. So the last word is where each foot is that stepped on something.
fn off_steps(s: &Script, m: &Motion, people: &[Acted], faults: &mut Vec<String>) {
    for step in &s.steps {
        let person = &people[step.who];
        let next = s.steps.iter().filter(|it| (it.who, it.side) == (step.who, step.side) && it.from > step.from).map(|it| it.from - COMES);
        let until = next.fold(s.seconds, f32::min);
        let name = s.items[step.prop].name;
        // A frame just before the step still has the foot in the air.
        let frames = s.since(step.from)..=((until * s.fps + 1e-3).floor() as usize).min(s.frames - 1);
        let falls = |i: usize| {
            i > 0 && m.parent(i, step.prop) == Parent::World && m.props[i][step.prop].place.at.distance(m.props[i - 1][step.prop].place.at) * s.fps > FALLS
        };
        if let Some(i) = frames.clone().find(|i| falls(*i)) {
            faults.push(format!("{} steps on {name} at {:.2} s, while it still falls", person.name, s.time(i)));
        }
        let off = frames.map(|i| {
            let site = m.props[i][step.prop].site(s.items[step.prop].sheet, step.anchor);
            let posed = person.human.place(&person.take.poses[i]);
            (step.pivot.point(&person.human, &posed, step.side).distance(site.place.at), s.time(i))
        });
        let (off, t) = off.fold((0.0, step.from), |a, b| if b.0 > a.0 { b } else { a });
        if off > STANDS {
            let side = ["left", "right"][step.side];
            faults.push(format!("{} at {t:.3} s: the {side} foot is {:.1} mm from where it steps on {}", person.name, off * 1000.0, name));
        }
    }
}

fn walking(take: &Take) -> bool {
    (0..2).any(|side| take.touches.windows(2).any(|p| !p[0].has(Touch::BALL[side]) && p[1].has(Touch::BALL[side])))
}

fn feet(s: &Script, m: &Motion, people: &mut [Acted], faults: &mut Vec<String>, refit: Option<&[usize]>) {
    for (who, person) in people.iter_mut().enumerate() {
        let since = refit.map_or(0, |frames| frames[who]);
        if since >= s.frames {
            continue;
        }
        let h = &person.human;
        let steps: Vec<_> = s
            .steps
            .iter()
            .filter(|step| step.who == who)
            .map(|step| {
                let side = step.side;
                let last = s.since(step.from);
                let start = (s.frame(step.from - 0.65)..last)
                    .rev()
                    .find(|&j| person.take.touches[j].has(Touch::BALL[side]))
                    .unwrap_or_else(|| s.frame(step.from - 0.4));
                (step, start)
            })
            .collect();
        let walking = steps.is_empty() && walking(&person.take);
        // Leave room for the small change in tilt between two poses of a stiff boot.
        let mut support_limits = person.limits;
        if !steps.is_empty() {
            for range in [&mut support_limits.ankle_bends, &mut support_limits.ankle_tilts] {
                let margin = ((range[1] - range[0]) * 0.5).clamp(0., 0.08);
                *range = [range[0] + margin, range[1] - margin];
            }
        }
        // Of each foot only the worst moment, for each thing that can be wrong with it.
        let mut worst: Vec<(Missed, f32)> = Vec::new();
        for (i, pose) in person.take.poses.iter_mut().enumerate().skip(since) {
            let t = s.time(i);
            let mut posed = h.place(pose);
            let initial = posed.clone();
            let mut wishes: [Stand; 2] = std::array::from_fn(|side| Stand {
                at: h.sole(&initial, side)[1],
                flat: h.turned(&initial, h.leg[side].end),
                // An authored swing already has a target in the air. When the
                // ankle needs correcting, preserve that target on the way down.
                planted: walking || person.take.touches[i].has(Touch::BALL[side]),
                ..Default::default()
            });
            let mut adjust = !steps.is_empty();
            for side in 0..2 {
                let step = steps.iter().rev().find(|(step, _)| step.side == side && i >= s.since(step.from));
                let stand = if let Some(&(step, _)) = step {
                    let site = m.props[i][step.prop].site(s.items[step.prop].sheet, step.anchor);
                    let u = ease((t - step.from) / (step.until - step.from));
                    let touch = &mut person.take.touches[i];
                    let flags = Touch::HEEL[side].0 | Touch::BALL[side].0;
                    let pivot = if step.pivot == heaven_anim::hold::Pivot::Heel { Touch::HEEL[side] } else { Touch::BALL[side] };
                    touch.0 = (touch.0 & !flags) | if u < 1.0 { pivot.0 } else { flags };
                    Stand {
                        at: site.place.at,
                        flat: site.place.turn * Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
                        lifts: step.lifts * (1.0 - u),
                        pivot: step.pivot,
                        ..Default::default()
                    }
                } else {
                    if !adjust && person.limits.beyond_ankle(&anatomy::ankle(h, &posed, side)) <= 0.0 {
                        continue;
                    }
                    wishes[side]
                };
                wishes[side] = stand;
                adjust = true;
            }
            if !adjust {
                continue;
            }
            for side in 0..2 {
                let other = 1 - side;
                if wishes[side].lifts > 0.35 && wishes[other].lifts == 0.0 && wishes[other].planted {
                    let pivot = heaven_anim::hold::Pivot::Toe;
                    wishes[other].pivot = pivot;
                    wishes[other].at = pivot.point(h, &initial, other);
                    wishes[other].lifts = (wishes[side].lifts - 0.35) * 0.46;
                    person.take.touches[i].0 &= !Touch::HEEL[other].0;
                    break;
                }
            }
            // Both boots constrain the same pelvis. Close the other leg again
            // after each shift until its sole no longer moves under load.
            'solve: for _ in 0..30 {
                let mut moved = false;
                for (side, wish) in wishes.iter().enumerate() {
                    match stand_on(h, pose, &mut posed, side, wish, &support_limits) {
                        Err(miss) => {
                            match worst.iter_mut().find(|it| (it.0.side, it.0.why) == (miss.side, miss.why)) {
                                Some(it) if miss.by > it.0.by => *it = (miss, t),
                                Some(_) => {}
                                None => worst.push((miss, t)),
                            }
                            break 'solve;
                        }
                        Ok(shift) => moved |= shift.length_squared() > 1e-10,
                    }
                }
                if !moved {
                    break;
                }
            }
        }
        faults.extend(worst.iter().map(|(miss, t)| format!("{} at {t:.3} s: {miss}", person.name)));
        for &(step, first) in &steps {
            if s.since(step.from) >= since {
                swing_foot(s, m, person, step, first);
            }
        }
        if !steps.is_empty() && refit.is_none() {
            support(person, &steps);
        }
    }
}

fn swing_foot(s: &Script, m: &Motion, person: &mut Acted, step: &super::script::Step, first: usize) {
    let h = &person.human;
    let last = s.since(step.from);
    let side = step.side;
    let other = 1 - side;
    let pivot = heaven_anim::hold::Pivot::Toe;
    let begin = person.take.poses[first].clone();
    let end = person.take.poses[last].clone();
    let from = pivot.point(h, &h.place(&begin), other);
    let to = pivot.point(h, &h.place(&end), other);
    // Search whole swings, so avoiding the side of a holder never
    // puts a kink in the descending toe or the weight transfer.
    let swing = |j: usize, pose: &mut heaven_anim::Pose, lift: f32, back: f32| {
        let t = ease((j - first) as f32 / (last - first) as f32);
        for b in [h.root, h.pelvis].into_iter().chain((0..2).flat_map(|k| {
            let leg = h.leg[k];
            [leg.root, leg.middle, leg.end, h.ball[k]]
        })) {
            *pose.bone(b) = begin.bones()[b as usize].blend(&end.bones()[b as usize], t);
        }
        let posed = h.place(pose);
        let leg = h.leg[side];
        let axis = h.turned(&posed, h.pelvis) * Vec3::X;
        let turn = |angle: f32| Quat::from_axis_angle(axis, angle * t * (1.0 - t));
        h.stand(pose, &posed, leg.root, turn(back - lift) * posed.bone(leg.root).turn);
        let posed = h.place(pose);
        h.stand(pose, &posed, leg.middle, turn(lift) * posed.bone(leg.middle).turn);
        let posed = h.place(pose);
        h.shift(pose, from.lerp(to, t) - pivot.point(h, &posed, other));
    };
    // Bend the knee further to lift the boot, or hold the thigh back
    // to bring the toes in later. Keep the least obstructed path on a miss.
    let mut best = (f32::NEG_INFINITY, 0.8, 0.);
    // Between two pictures of a slow take a foot goes centimetres, so look there as well.
    let between = (60.0 / s.fps - 1e-3).ceil().max(1.0) as usize;
    'search: for delay in [0., 0.14, 0.28, 0.42, -0.14] {
        for lift in [0.8, 1.0, 1.2, 1.4, 1.6, 1.8, 2.] {
            let mut gap = f32::INFINITY;
            let mut before = begin.clone();
            for (j, part) in (first + 1..=last).flat_map(|j| (1..=between).map(move |part| (j, part))) {
                if part == 1 && j > first + 1 {
                    before = person.take.poses[j - 1].clone();
                    swing(j - 1, &mut before, lift, delay);
                }
                // Where the foot stands in the end is not for this to choose.
                if j == last && part == between {
                    break;
                }
                let mut test = if j == last { end.clone() } else { person.take.poses[j].clone() };
                if j < last {
                    swing(j, &mut test, lift, delay);
                }
                if part < between {
                    let mut middle = before.clone();
                    middle.blend(&test, part as f32 / between as f32);
                    test = middle;
                }
                let body = BodyShape::of(h, &h.place(&test), person.marks);
                for (p, item) in s.items.iter().enumerate() {
                    for (solid, id) in item.sheet.solids() {
                        let place = Place::new(solid.at, solid.turn).within(&m.props[j][p].part(item.sheet, *id));
                        for (part, pill) in body.pills() {
                            if matches!(part, BodyPart::Foot(k) | BodyPart::Shin(k) if *k == side) {
                                gap = gap.min(clear::between(pill, &solid.hull, &place).meters);
                            }
                        }
                    }
                }
                if gap <= best.0 {
                    break;
                }
            }
            if gap > best.0 {
                best = (gap, lift, delay)
            }
            if gap >= 0.001 {
                break 'search;
            }
        }
    }
    for j in first + 1..last {
        swing(j, &mut person.take.poses[j], best.1, best.2);
        let free = Touch::HEEL[side].0 | Touch::BALL[side].0 | if person.take.touches[last].has(Touch::HEEL[other]) { 0 } else { Touch::HEEL[other].0 };
        person.take.touches[j].0 &= !free;
    }
}

// A stiff boot can move the pelvis a long way after the main balance pass.
// Move the upper body over the planted sole in advance. Invert the horizontal
// pressure equation x - height/g * x'' = pressure over the whole take.
fn support(person: &mut Acted, steps: &[(&super::script::Step, usize)]) {
    let h = &person.human;
    let Some(&spine) = h.spine.first() else { return };
    let body = BodyMass::standard(h);
    let take = &mut person.take;
    let fps = take.fps;
    let n = take.poses.len();
    let mut lower = vec![0.0; n];
    let mut shift = vec![Vec3::ZERO; n];
    let k = 1.3 * fps * fps / GRAVITY.length();
    for _ in 0..5 {
        let residual = body.inverse_dynamics_residual(h, take, GRAVITY);
        for i in 1..n - 1 {
            let mut delta = Vec3::ZERO;
            if let Some((step, _)) = steps.iter().find(|(step, first)| i > *first && (i as f32) < step.from * fps)
                && let Some(z) = residual.frames[i].zmp
            {
                let b = h.place(&take.poses[i]);
                let [heel, ball] = h.sole(&b, 1 - step.side);
                let along = ball - heel;
                let centre = heel + along * ((z.at - heel).dot(along) / along.length_squared()).clamp(0.0, 1.0);
                delta = (centre - z.at).with_z(0.).clamp_length_max(0.16);
            } else if let Some(z) = residual.frames[i].zmp
                && z.outside > 0.0
                && steps.iter().any(|(step, first)| i as f32 + 0.5 * fps >= *first as f32 && i as f32 <= (step.until + 0.5) * fps)
            {
                let b = h.place(&take.poses[i]);
                let centre = (0..2).flat_map(|side| h.sole(&b, side)).sum::<Vec3>() * 0.25;
                delta = (centre - z.at).with_z(0.).clamp_length_max((1.25 * z.outside).min(0.16));
            }
            let d = 1.0 + 2.0 * k - k * lower[i - 1];
            lower[i] = k / d;
            shift[i] = (delta + k * shift[i - 1]) / d;
        }
        for i in (1..n - 1).rev() {
            shift[i] = shift[i] + lower[i] * shift[i + 1];
            let pose = &mut take.poses[i];
            let b = h.place(pose);
            let arm = (body.com(&b).z - b.bone(spine).at.z).abs().max(0.2);
            let rot = Vec3::Z.cross(shift[i]) * (0.6 / arm);
            let turn = Quat::from_scaled_axis(rot) * b.bone(spine).turn;
            h.stand(pose, &b, spine, turn);
        }
    }
}

// Everyone must be standing on the same history of prints, including
// steps that came from a different score.
fn sink_feet(s: &Script, people: &mut [Acted], plans: &[Body], ground: &heaven_asset::Ground, under: &dyn Fn(Vec2) -> f32) -> Vec<sink::Sunk> {
    let floor = |who, side, second, at| {
        let on_prop = s.steps.iter().any(|step| step.who == who && step.side == side && second >= step.from);
        (!on_prop).then(|| under(at))
    };
    let mut group: Vec<_> = people
        .iter_mut()
        .enumerate()
        .map(|(who, a)| sink::Footing { take: &mut a.take, human: &a.human, body: &plans[who].mass, limits: &a.limits, source: (s.items.len() + who) as u32 })
        .collect();
    sink::feet_together(&mut group, ground, &floor)
}

/// Work out a scene, and reject any missed holds or limits exceeded on the final motion.
pub fn play(scene: &Scene, bodies: &dyn Bodies, budget: &Budget) -> Result<Played> {
    ensure!(budget.rounds > 0, "playing needs at least one round");
    let s = Script::read(scene)?;
    let gives = scene.ground.as_deref().map(|name| bodies.material(name)).transpose()?;
    let under = bodies.ground().unwrap_or(&|_| 0.0);
    let mut prints = Vec::new();
    // A landing normally only needs solving when baking the tracks. A foot can
    // need the resting place earlier. Only read the world span after release.
    let dropped: Vec<_> = s.steps.iter().filter_map(|step| s.items[step.prop].drops.map(|(from, _)| (step.prop, from))).collect();
    let supports = |motion: &mut Motion, props: &heaven_anim::prop::Props| {
        for &(prop, from) in &dropped {
            for i in s.frame(from)..s.frames {
                motion.props[i][prop].place = props.track(prop).local(s.time(i));
            }
        }
    };
    let (plans, mut people) = prepare(scene, bodies, &s)?;
    let mut feedback = vec![vec![vec![]; s.frames]; people.len()];
    let worn: Vec<_> = scene.people.values().map(|it| it.worn).collect();
    let mut motion = Motion::new(&s, &people)?;
    if !s.clasps.is_empty() {
        // Where everybody goes by herself, before anybody has anybody.
        for (who, person) in people.iter_mut().enumerate() {
            balance(&s, &motion, &plans[who], person, who, &feedback[who]);
        }
    }
    let mut clasps = clasps::Clasps::new(&s, &people, &worn, &mut feedback);
    let mut faults = Vec::new();
    // Whoever leans to somebody finds out in each round how far that really brings her.
    let rounds = budget.rounds + if s.clasps.is_empty() { 0 } else { 2 };
    for round in 0..rounds {
        faults.clone_from(&s.faults);
        for (who, person) in people.iter_mut().enumerate() {
            balance(&s, &motion, &plans[who], person, who, &feedback[who]);
        }
        motion = Motion::new(&s, &people)?;
        let settled = if dropped.is_empty() {
            None
        } else {
            let (mut props, mut contacts) = motion.tracks(&s, &people, bodies.ground())?;
            if let Some(ground) = &gives {
                // Carry the shared prints from the preceding balance round.
                contacts.extend_from_slice(&prints);
                props = sink::things(&props, &mut contacts, ground, under)?;
            }
            supports(&mut motion, &props);
            Some(props)
        };
        feet(&s, &motion, &mut people, &mut faults, None);
        if let Some(ground) = &gives {
            prints.clear();
            let sunk = sink_feet(&s, &mut people, &plans, ground, under);
            for (a, sunk) in people.iter().zip(sunk) {
                prints.extend(sunk.contacts);
                for it in sunk.limited {
                    let side = ["left", "right"][it.side];
                    let short = 1000.0 * it.short;
                    faults.push(format!("{} at {:.3} s: the {side} foot would go {short:.1} mm deeper than her leg comes out of", a.name, it.second));
                }
            }
        }
        if !s.steps.is_empty() {
            motion = Motion::new(&s, &people)?;
            if let Some(props) = &settled {
                supports(&mut motion, props);
            }
        }
        free_arms(&s, &mut people);
        let again = hands::fit(&s, &mut motion, &mut people, &mut feedback, &mut faults)?;
        // Her body only knows where the hand of somebody else is once that body moved as well, so this takes a second round at least.
        let closer = clasps.fit(&s, &motion, &mut people, &mut feedback, &mut faults);
        if !again && !(closer || round == 0 && !s.clasps.is_empty()) {
            break;
        }
    }
    let (props, mut contacts) = motion.tracks(&s, &people, bodies.ground())?;
    // What falls into a footprint lies on its floor.
    contacts.extend(prints);
    let props = if let Some(ground) = &gives { sink::things(&props, &mut contacts, ground, under)? } else { props };
    // The final hand fit can change the release speed and the depth of a
    // landing. Close the step on that same support, keeping the solved arms
    // and the prints that were made before the release.
    let mut refit = vec![s.frames; people.len()];
    for step in s.steps.iter().filter(|step| gives.is_some() && s.items[step.prop].drops.is_some()) {
        let i = s.since(step.from);
        let before = motion.props[i][step.prop].place;
        let after = props.track(step.prop).local(s.time(i));
        if before.at.distance(after.at) > 0.0001 || before.turn.angle_between(after.turn) > 0.001 {
            refit[step.who] = refit[step.who].min(i);
        }
    }
    supports(&mut motion, &props);
    if refit.iter().any(|&i| i < s.frames) {
        feet(&s, &motion, &mut people, &mut faults, Some(&refit));
    }
    off_steps(&s, &motion, &people, &mut faults);
    for (who, person) in people.iter_mut().enumerate() {
        person.report = measure_with_mass(&person.take, &person.human, &plans[who].mass);
        if gives.is_none() {
            contacts.extend(footfalls(&person.take, &person.human, &plans[who].mass, (s.items.len() + who) as u32));
        }
    }
    contacts.sort_by(|a, b| a.from.total_cmp(&b.from));
    let mut played = Played {
        about: scene.about.clone(),
        fps: s.fps,
        seconds: s.seconds,
        people,
        props,
        contacts,
        names: s.items.iter().map(|it| it.name.to_owned()).collect(),
        grasps: s.reaches.iter().map(|r| r.grasp).collect(),
        clasps: s.clasps.iter().map(|it| it.hold).collect(),
        worn,
        sheathed: motion.sheathed,
        snaps: s.snaps,
        ground: scene.ground.clone(),
        height: bodies.ground().map_or(0.0, |height| height(Vec2::ZERO)),
        faults,
    };
    played.check()?;
    let slides = played
        .people
        .iter()
        .filter(|it| it.report.slide[1] > budget.slides)
        .map(|it| format!("{} slides {:.1} mm at {:.2} s while she stands (limit {:.1} mm)", it.name, it.report.slide[1], it.report.slid, budget.slides));
    let slides: Vec<_> = slides.collect();
    played.faults.extend(slides);
    for fault in played.measure_on(gives, bodies.ground()).faults(&budget.limits) {
        let mut message = fault.message;
        for (i, person) in played.people.iter().enumerate().rev() {
            message = message.replace(&format!("person {i}"), &person.name);
        }
        for (i, name) in played.names.iter().enumerate().rev() {
            message = message.replace(&format!("prop {i}"), name);
        }
        played.faults.push(message);
    }
    ensure!(budget.draft || played.faults.is_empty(), "{}", played.faults.join("\n"));
    Ok(played)
}

/// Swing a quiet arm out only as much as it takes to clear the body. Filter
/// the correction forward and backward to avoid a hitch as a thigh comes past.
fn free_arms(s: &Script, people: &mut [Acted]) {
    use heaven_anim::clear::{self, BodyPart, BodyShape, HandShape};
    use heaven_anim::hold::Finger;
    // Build the obstacles once per frame. Both arms and every other
    // person see the same body, before any of the corrections are applied.
    let mut turns = vec![vec![[None; 2]; s.frames]; people.len()];
    for i in 0..s.frames {
        let bodies: Vec<_> = people
            .iter()
            .map(|a| {
                let posed = a.human.place(&a.take.poses[i]);
                let body = BodyShape::of(&a.human, &posed, a.marks);
                (posed, body)
            })
            .collect();
        for (who, actor) in people.iter().enumerate() {
            let h = &actor.human;
            for (side, slot) in turns[who][i].iter_mut().enumerate() {
                let root = h.arm[side].root;
                if s.reaches
                    .iter()
                    .any(|r| r.grasp.who == who && r.grasp.side == side && i > s.frame(r.grasp.from - r.comes) && i < s.frame(r.grasp.until + r.goes))
                    || s.clasps.iter().any(|c| {
                        let [from, until] = c.span();
                        c.hold.who == who && c.hold.side == side && i > s.frame(from) && i < s.frame(until)
                    })
                {
                    continue;
                }
                let angle = slot.get_or_insert(0.0);
                let mut pose = actor.take.poses[i].clone();
                let mut posed = bodies[who].0.clone();
                let mut obstacles = Vec::new();
                for (other, (_, body)) in bodies.iter().enumerate() {
                    // An arm that comes for this one is no reason to go out of its way.
                    let comes = |part: BodyPart| {
                        s.clasps.iter().any(|c| {
                            let [from, until] = c.span();
                            (c.hold.whose, c.hold.spot.arm(), c.hold.who) == (who, Some(side), other)
                                && matches!(part, BodyPart::UpperArm(s) | BodyPart::Forearm(s) if s == c.hold.side)
                                && (s.frame(from)..=s.frame(until)).contains(&i)
                        })
                    };
                    obstacles.extend(body.pills().iter().filter_map(|(part, pill)| {
                        (!comes(*part) && !(other == who && matches!(*part,BodyPart::UpperArm(s)|BodyPart::Forearm(s) if side==s))).then_some(*pill)
                    }));
                }
                let axis = h.turned(&posed, h.chest()) * Vec3::Y * if side == 0 { -1.0 } else { 1.0 };
                let start = posed.bone(root).turn;
                for _ in 0..10 {
                    let hand = HandShape::of(h, &posed, side);
                    let [_, e, w] = h.arm[side].joints(&posed);
                    let lower = clear::Pill::new(e, w, 0.028);
                    let mut gap = f32::INFINITY;
                    for p in &obstacles {
                        for q in hand.palm().iter().chain(Finger::ALL.into_iter().flat_map(|f| hand.finger(f))).chain([&lower]) {
                            gap = gap.min(clear::pills(p, q));
                        }
                    }
                    if gap >= 0.002 {
                        break;
                    }
                    *angle += ((0.003 - gap) / 0.38).clamp(0.005, 0.12);
                    h.stand(&mut pose, &posed, root, Quat::from_axis_angle(axis, *angle) * start);
                    pose.place(&h.skeleton, &mut posed);
                }
            }
        }
    }
    for (a, angles) in people.iter_mut().zip(&mut turns) {
        let h = &a.human;
        for side in 0..2 {
            let root = h.arm[side].root;
            for _ in 0..2 {
                let mut before = 0.0_f32;
                for frame in angles.iter_mut() {
                    if let Some(angle) = &mut frame[side] {
                        *angle = angle.max(before - 0.38 / s.fps);
                    }
                    before = frame[side].unwrap_or_default();
                }
                angles.reverse();
            }
            for (pose, frame) in a.take.poses.iter_mut().zip(angles.iter()) {
                let angle = frame[side].unwrap_or_default();
                if angle == 0.0 {
                    continue;
                }
                let posed = h.place(pose);
                let axis = h.turned(&posed, h.chest()) * Vec3::Y * if side == 0 { -1.0 } else { 1.0 };
                h.stand(pose, &posed, root, Quat::from_axis_angle(axis, angle) * posed.bone(root).turn);
            }
        }
    }
}
