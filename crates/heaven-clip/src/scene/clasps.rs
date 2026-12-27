//! A hand that has somebody. Which way it lies on her, and how its fingers close, is found once on her skin. After that it stays exactly there
//! while both of them move, so nothing slides. Only the arm behind it is worked out in every picture.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec3};
use heaven_anim::{
    Human, Place, Pose, Posed, anatomy,
    clasp::{Spot, Worn},
    clear::{self, BodyPart, BodyShape, HandShape, Pill},
    grasp,
    hold::{self, Ask, Finger, Fingers, Held, Why},
    whole::{Goal, Part},
};
use heaven_asset::prop::Hull;

use super::{
    Acted,
    fingers::{Bent, Digit},
    hands::{Around, clear_way},
    motion::Motion,
    script::{Clasp, Script, ease},
};

/// Metres that skin stays off skin where two people touch. Far less than anybody sees, and enough for what happens between two pictures.
const TOUCHES: f32 = 0.0002;
/// Metres that a hand is off somebody when its fingers begin to close.
const OFF: f32 = 0.075;
/// The share of the length of an arm at which whoever is held begins to give way.
const EASY: f32 = 0.80;
/// Metres of giving way at which she turns her hand as freely as she likes, and the share of it that she brings her hand to meet the other.
const FREELY: f32 = 0.06;
const MEETS: f32 = 0.6;
/// Places for each turn of a hand of which it tries how the fingers close.
const LIES: usize = 3;
/// The share of an arm that she uses before the rest of her body comes along.
const LEANS: f32 = 0.90;
/// The most metres that a shoulder is asked to come nearer.
const FURTHEST: f32 = 0.7;
/// Radians that the outer fingers go aside while they close.
const FANS: f32 = 0.04;
/// Metres that a hand on its way stays off her, and the pictures over which it gets out of the way of something.
const PASSES: f32 = 0.0006;
const SPREADS: usize = 5;
/// Rounds in which a hand may still choose another place.
const CHOOSES: usize = 2;
/// How far the outer joint of a finger bends with the middle one.
const FOLLOWS: f32 = 0.64;

type Bends = [[f32; 5]; 5];

/// How a hand has somebody, on the part of her that it has.
#[derive(Clone)]
struct Fit {
    /// Its wrist, and how it is turned from rest, on [`Spot::carrier`].
    at: Place,
    shut: Bends,
    /// Her own fingers, when she has the other hand as well.
    hers: Option<Bends>,
    /// Which way its elbow goes, on the axes of its chest.
    pole: Option<Vec3>,
    meets: Meets,
}

/// How whoever is held brings her arm to the hand that comes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Meets {
    /// Where her wrist goes, on the axes of her chest, as a share of how far she gives way.
    by: Vec3,
    /// Radians that her hand turns around her forearm.
    twist: f32,
}

impl Meets {
    /// Everything that somebody who gives way that much may do.
    fn all(c: &Clasp) -> Vec<Self> {
        let Some(side) = c.hold.spot.arm().filter(|_| c.gives > 0.0) else { return vec![Self::default()] };
        let out = if side == 0 { Vec3::X } else { Vec3::NEG_X };
        let most = (c.gives / FREELY).min(1.0);
        let ways = [Vec3::ZERO, out, Vec3::NEG_Y, (out + Vec3::NEG_Y).normalize(), (Vec3::Z + Vec3::NEG_Y).normalize()];
        ways.iter().flat_map(|by| [0.0, 0.5, -0.5, 1.0, -1.0, 1.5, -1.5].map(|it| Self { by: *by * MEETS, twist: it * most })).collect()
    }

    /// `much` of it, and drawn `along` by so many metres in the world.
    #[allow(clippy::too_many_arguments)]
    fn put(&self, h: &Human, limits: &anatomy::Limits, side: usize, pose: &mut Pose, far: f32, much: f32, along: Vec3) {
        let limb = h.arm[side];
        let mut full = pose.clone();
        let mut posed = h.place(&full);
        let wrist = *posed.bone(limb.end);
        let local = full.bone(limb.end).turn;
        let to = wrist.at + h.turned(&posed, h.chest()) * self.by * far + along;
        limb.reach(&h.skeleton, &mut full, &mut posed, to, wrist.turn);
        // Her hand goes along with her forearm, and turns around it as far as it can.
        let [_, elbow, end] = limb.joints(&posed);
        let fore = posed.bone(limb.middle).turn.conjugate() * (end - elbow).normalize_or(Vec3::Z);
        let mut twist = |by: f32| {
            full.bone(limb.end).turn = (Quat::from_axis_angle(fore, by) * local).normalize();
            full.place(&h.skeleton, &mut posed);
            anatomy::twist_when_bent(h, &posed, side)
        };
        if let Some(now) = twist(self.twist) {
            let short = now.clamp(limits.wrist_twists[0], limits.wrist_twists[1]) - now;
            if short != 0.0 {
                // Palm up is more on both sides, so the way around differs between them.
                let sign = if side == 0 { -1.0 } else { 1.0 };
                twist(self.twist + sign * short.to_radians());
            }
        }
        for bone in [limb.root, limb.middle, limb.end] {
            let to = full.bones()[usize::from(bone)];
            *pose.bone(bone) = near(&pose.bones()[usize::from(bone)], &to).blend(&to, much);
        }
    }
}

pub(super) struct Clasps {
    worn: Vec<Worn>,
    fits: Vec<Option<Fit>>,
    /// Every way in which a hand lies well on her. That has nothing to do with where both stand.
    laid: Vec<Option<Vec<Laid>>>,
    /// Where the shoulder behind each hand is in every frame when she does not lean to anybody.
    shoulders: Vec<Vec<Vec3>>,
    /// Metres that each of those shoulders is asked to come nearer in every frame.
    nearer: Vec<Vec<f32>>,
    round: usize,
}

/// A hand at rest, for trying other bends without moving anybody.
struct Hand<'a> {
    h: &'a Human,
    side: usize,
    rest: HandShape,
    wrist: Vec3,
    digits: [Option<Digit>; 5],
}

impl<'a> Hand<'a> {
    fn new(person: &'a Acted, side: usize) -> Self {
        let h = &person.human;
        let rest = HandShape::of(h, &h.still, side);
        let digits = Finger::ALL.map(|f| Digit::new(h, side, f, &person.limits, &rest));
        Self { h, side, wrist: h.still.bone(h.arm[side].end).at, rest, digits }
    }

    /// Seen from this hand at rest, when it is at a place.
    fn seen(&self, pills: &[Pill], at: &Place) -> Vec<Pill> {
        let back = |v: Vec3| at.turn.conjugate() * (v - at.at) + self.wrist;
        pills.iter().map(|it| Pill::new(back(it.from), back(it.to), it.radius)).collect()
    }

    fn bent(&self, finger: usize, bends: &Bends) -> Option<Bent> {
        self.digits[finger].as_ref().map(|it| it.bend(bends[finger]))
    }

    /// All its skin at a place, with bent fingers: the palm first.
    fn skin(&self, bends: &Bends, at: &Place) -> Vec<Pill> {
        let mut all = self.rest.palm().to_vec();
        for finger in 0..5 {
            all.extend(self.bent(finger, bends).into_iter().flat_map(|it| it.bones));
        }
        let to = |v: Vec3| at.point(v - self.wrist);
        all.into_iter().map(|it| Pill::new(to(it.from), to(it.to), it.radius)).collect()
    }

    fn palm_at(&self, at: &Place) -> Vec<Pill> {
        self.rest.palm().iter().map(|it| Pill::new(at.point(it.from - self.wrist), at.point(it.to - self.wrist), it.radius)).collect()
    }

    /// What is still wrong with each finger after the skin under it moved a little.
    fn judge(&self, bends: &Bends, skin: &[Pill], holds: Fingers) -> [f32; 5] {
        std::array::from_fn(|index| {
            let Some(bent) = self.bent(index, bends) else { return 0.0 };
            let holds = Finger::ALL.into_iter().any(|it| it.index() == index && holds.has(it));
            let far = if holds { off(bent.at, skin).0 - TOUCHES } else { 0.0 };
            let deep = (-room(&bent.bones, skin)).max(0.0);
            // Up to this far nobody sees that a pad is off.
            let seen = 1.2e-5 * ((far - 0.0014) / 0.001).clamp(0.0, 4.0);
            far * far / (1.0 + far * far / 0.0009) + seen + 40.0 * deep * deep
        })
    }

    /// Fingers on the way from open to closed: first at the knuckle and then further on, as they go around an edge.
    fn closing(&self, shut: &Bends, u: f32) -> Bends {
        let open = self.open();
        let g = (u - 0.52) / 0.48;
        let t = [ease(g / 0.80), ease((g - 0.10) / 0.90), ease((g - 0.16) / 0.84), ease(g / 0.80), 1.0];
        std::array::from_fn(|finger| {
            let mut bends = Self::toward(finger, &open[finger], &shut[finger], if finger == 0 { [ease(g); 5] } else { t });
            // They fan out a little meanwhile, so that none of them goes through the next one.
            bends[3] += [0.0, FANS, 0.3 * FANS, -0.4 * FANS, -FANS][finger] * 4.0 * t[0] * (1.0 - t[0]);
            bends
        })
    }

    /// One finger between two ways in which it can be bent.
    fn toward(finger: usize, a: &[f32; 5], b: &[f32; 5], t: [f32; 5]) -> [f32; 5] {
        let mut out: [f32; 5] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t[i]);
        if finger == 0 {
            // The first bone of a thumb goes straight over its cone.
            let on = |q: &[f32; 5]| [q[0] * q[3].cos(), q[0] * q[3].sin()];
            let (one, two) = (on(a), on(b));
            let [x, y] = [0, 1].map(|i| one[i] + (two[i] - one[i]) * t[0]);
            (out[0], out[3]) = (x.hypot(y), y.atan2(x));
        }
        out
    }

    /// Fingers that are a little further open than at rest, and a thumb that is out of the way of what comes into the palm.
    fn open(&self) -> Bends {
        std::array::from_fn(|finger| if finger == 0 { [0.45, 0.0, 0.0, PI, 0.0] } else { [-0.10, 0.10, 0.06, 0.0, 0.0] })
    }

    fn put(&self, pose: &mut Pose, posed: &mut Posed, bends: &Bends) {
        let hand = self.h.turned(posed, self.h.arm[self.side].end);
        for finger in 0..5 {
            let ([.., a, b, c], Some(bent)) = (&self.h.fingers[self.side][finger][..], self.bent(finger, bends)) else { continue };
            let mut parent = self.h.skeleton.parent(*a).map_or(Quat::IDENTITY, |bone| posed.bone(bone).turn);
            for (bone, turn) in [*a, *b, *c].into_iter().zip(bent.turns) {
                let world = hand * turn * self.h.still.bone(bone).turn;
                pose.bone(bone).turn = (parent.conjugate() * world).normalize();
                parent = world;
            }
        }
        pose.place(&self.h.skeleton, posed);
    }

    /// Its own palm and other fingers beside one of them, and how far each bone is in those at rest already. More than that is too much.
    fn near(&self, f: Finger, others: &[Finger], bends: &Bends) -> Vec<(Pill, [f32; 3])> {
        let own = self.rest.finger(f);
        let slack = |other: &Pill| std::array::from_fn(|i| own.get(i).map_or(0.0, |it| (-clear::pills(it, other)).max(0.0)));
        let mut near = Vec::new();
        for it in self.rest.palm().iter().take(4) {
            let mut slack: [f32; 3] = slack(it);
            slack[0] = f32::INFINITY;
            near.push((*it, slack));
        }
        for other in others {
            if let Some(bent) = self.bent(other.index(), bends) {
                near.extend(bent.bones.into_iter().zip(self.rest.finger(*other)).map(|(it, rest)| (it, slack(rest))));
            }
        }
        near
    }

    /// Closes the fingers on skin that is seen from this hand. Those that hold have to touch it with their pads. The others come as near as
    /// they like. Returns the bends, and how badly it went for each finger.
    fn close(&self, skin: &[Pill], things: &[Pill], holds: Fingers, wants: f32) -> (Bends, [f32; 5]) {
        let mut bends = self.open();
        let mut costs = [0.0; 5];
        let mut done: Vec<Finger> = Vec::new();
        for f in [Finger::Index, Finger::Middle, Finger::Ring, Finger::Little, Finger::Thumb] {
            let index = f.index();
            let Some(digit) = &self.digits[index] else { continue };
            let near = self.near(f, &done, &bends);
            let beside = done.last().filter(|_| f != Finger::Thumb).map(|it| bends[it.index()]);
            let wants = if holds.has(f) { 1.0 } else { wants };
            let (best, cost) = finger(digit, f == Finger::Thumb, skin, things, &near, beside, wants);
            bends[index] = best;
            costs[index] = cost;
            done.push(f);
        }
        (bends, costs)
    }
}

/// Metres from a point to skin, and the way out of that.
fn off(at: Vec3, skin: &[Pill]) -> (f32, Vec3) {
    let mut best = (f32::INFINITY, Vec3::Z);
    for it in skin {
        let line = it.to - it.from;
        let share = ((at - it.from).dot(line) / line.length_squared().max(1e-12)).clamp(0.0, 1.0);
        let way = at - (it.from + line * share);
        let far = way.length();
        if far - it.radius < best.0 {
            best = (far - it.radius, way / far.max(1e-6));
        }
    }
    best
}

fn room(pills: &[Pill], others: &[Pill]) -> f32 {
    pills.iter().flat_map(|a| others.iter().map(move |b| clear::pills(a, b))).fold(f32::INFINITY, f32::min)
}

/// The bends with which the pad of one finger lies on skin, while nothing of it goes into anything and it still looks like a finger.
fn finger(digit: &Digit, thumb: bool, skin: &[Pill], things: &[Pill], near: &[(Pill, [f32; 3])], beside: Option<[f32; 5]>, wants: f32) -> ([f32; 5], f32) {
    let cost = |q: [f32; 5], most: f32| {
        let bent = digit.bend(q);
        let (gap, out) = off(bent.at, skin);
        let faces = -bent.out.dot(out);
        let far = (gap - TOUCHES) / faces.max(0.35);
        // A finger that cannot get there hangs, and does not stretch for it.
        let mut cost = wants * (far * far / (1.0 + far * far / 0.0009) + 4e-5 * (0.75 - faces).max(0.0).powi(2));
        cost += if thumb {
            4e-7 * q[0].powi(2) + 5e-7 * q[4].powi(2) + 4e-7 * (q[1] - 0.25).powi(2) + 4e-7 * (q[2] - 0.25).powi(2)
        } else {
            8e-7 * (q[2] - FOLLOWS * q[1]).powi(2) + 1.5e-6 * q[3].powi(2) + 1e-7 * (q[0] - 0.4).powi(2)
        };
        if let Some(beside) = beside {
            // Fingers side by side bend about alike, and lie against each other.
            cost += (0..3).map(|i| 2.5e-7 * (q[i] - beside[i]).powi(2)).sum::<f32>() + 1.5e-6 * (q[3] - beside[3]).powi(2);
        }
        if cost >= most {
            return cost;
        }
        let mut deep = 0.0;
        for (i, bone) in bent.bones.iter().enumerate() {
            let gap = skin.iter().map(|it| clear::pills(bone, it)).fold(f32::INFINITY, f32::min);
            deep += (TOUCHES * 0.5 - gap).max(0.0).powi(2);
            // The whole finger lies on her, and not only its end like a claw.
            if i < 2 {
                cost += wants * 0.02 * gap.clamp(0.0, 0.02).powi(2);
            }
            for it in things {
                deep += (0.0015 - clear::pills(bone, it)).max(0.0).powi(2);
            }
            for (it, slack) in near {
                deep += 3.0 * (0.0001 - clear::pills(bone, it) - slack[i]).max(0.0).powi(2);
            }
            if cost + deep * 40.0 >= most {
                return f32::INFINITY;
            }
        }
        cost + deep * 40.0
    };
    let starts: Vec<[f32; 5]> = if thumb {
        (0..8).map(|i| [0.45, 0.2, 0.2, TAU * i as f32 / 8.0 - PI, 0.0]).chain([[0.0, 0.1, 0.1, 0.0, 0.0]]).collect()
    } else {
        [0.0, 0.3, 0.6, 0.9, 1.2].into_iter().map(|c| [c * 0.9, c, c * FOLLOWS, 0.0, 0.0]).chain([[0.2, 1.3, 0.8, 0.0, 0.0]]).collect()
    };
    let many = if thumb { 5 } else { 4 };
    let clamped = |mut q: [f32; 5]| {
        for i in 0..5 {
            q[i] = q[i].clamp(digit.bounds[i][0], digit.bounds[i][1]);
        }
        if thumb {
            q[4] = q[4].clamp(-0.5, 0.5);
        }
        q
    };
    let mut best = (starts[0], f32::INFINITY);
    let descend = |mut q: [f32; 5], mut score: f32, steps: &[f32]| {
        for step in steps {
            for _ in 0..4 {
                let before = score;
                for i in 0..many {
                    for sign in [-1.0, 1.0] {
                        let mut trial = q;
                        trial[i] += sign * step;
                        let trial = clamped(trial);
                        let value = cost(trial, score);
                        if value < score {
                            (q, score) = (trial, value);
                        }
                    }
                }
                // Both ends of a finger trade: the knuckle goes down as the middle opens.
                for sign in [-1.0, 1.0] {
                    let mut trial = q;
                    trial[0] += sign * step;
                    trial[1] -= sign * step;
                    let trial = clamped(trial);
                    let value = cost(trial, score);
                    if value < score {
                        (q, score) = (trial, value);
                    }
                }
                if score >= before {
                    break;
                }
            }
        }
        (q, score)
    };
    for start in starts {
        let start = clamped(start);
        let found = descend(start, cost(start, f32::INFINITY), &[0.24, 0.12, 0.06, 0.03]);
        if found.1 < best.1 {
            best = found;
        }
    }
    descend(best.0, best.1, &[0.03, 0.015, 0.007, 0.0035, 0.0017, 0.0008])
}

/// What a hand may not go into at one moment, in the world.
struct Moment<'a> {
    frame: usize,
    posed: Posed,
    pills: Vec<Pill>,
    hulls: Vec<(&'a Hull, Place)>,
}

impl Moment<'_> {
    /// Only what is within so many metres of a line.
    fn near(&self, line: &Pill) -> Self {
        let near = |(hull, place): &&(&Hull, Place)| clear::pills(&Pill::new(place.at, place.at, hull.half().length()), line) < 0.0;
        Self {
            frame: self.frame,
            posed: self.posed.clone(),
            pills: self.pills.iter().filter(|it| clear::pills(it, line) < 0.0).copied().collect(),
            hulls: self.hulls.iter().filter(near).copied().collect(),
        }
    }

    fn room(&self, pills: &[Pill]) -> f32 {
        let hulls = self.hulls.iter().flat_map(|(hull, place)| pills.iter().map(move |it| clear::between(it, hull, place).meters));
        hulls.fold(room(pills, &self.pills), f32::min)
    }
}

fn all_skin<'a>(s: &'a Script, m: &Motion, people: &[Acted], worn: &[Worn], c: &Clasp, frame: usize) -> (Vec<Pill>, Vec<(&'a Hull, Place)>) {
    let g = c.hold;
    let cover = worn[g.who].hands[g.side];
    let mut pills = Vec::new();
    for (who, person) in people.iter().enumerate() {
        let h = &person.human;
        let posed = h.place(&person.take.poses[frame]);
        let thick = |over: f32| if who == g.who { 0.0 } else { over + cover };
        for (part, pill) in BodyShape::of(h, &posed, person.marks).pills() {
            let own = who == g.who && matches!(part, BodyPart::UpperArm(side) | BodyPart::Forearm(side) if *side == g.side);
            if !own && !(who == g.whose && g.spot.is(*part)) {
                pills.push(pill.thicker(thick(worn[who].on(*part))));
            }
        }
        for side in [0, 1] {
            if (who, side) != (g.who, g.side) && !(who == g.whose && g.spot.hand() == Some(side)) {
                pills.extend(HandShape::of(h, &posed, side).all_pills().map(|it| it.thicker(thick(worn[who].hands[side]))));
            }
        }
    }
    let mut hulls = Vec::new();
    for (index, item) in s.items.iter().enumerate() {
        if item.drops.is_some_and(|(at, _)| at < s.time(frame)) {
            continue;
        }
        for (solid, id) in item.sheet.solids() {
            hulls.push((&solid.hull, Place::new(solid.at, solid.turn).within(&m.props[frame][index].part(item.sheet, *id))));
        }
    }
    (pills, hulls)
}

/// Where a hand lies on her: turned around the way out of her skin, moved along and across it, and tilted.
#[derive(Clone, Copy, Debug)]
struct Lie {
    turn: f32,
    aside: [f32; 2],
    tilt: [f32; 2],
}

/// A hand that has closed there.
#[derive(Clone)]
struct Laid {
    lie: Lie,
    at: Place,
    /// Metres that most of the palm is off.
    snug: f32,
    shut: Bends,
    hers: Option<Bends>,
    cost: f32,
}

/// Both sides of a hold before anybody thinks of arms, on the axes of the part that is held.
struct Touch<'a> {
    hand: Hand<'a>,
    /// Her own hand, when it closes as well.
    hers: Option<Hand<'a>>,
    held: &'a Human,
    spot: Spot,
    fingers: Fingers,
    site: Place,
    /// Her skin with everything that both wear, and that without what comes out of the way.
    skin: Vec<Pill>,
    firm: Vec<Pill>,
    /// How thick the cover of the hand is, and that with hers.
    thick: [f32; 2],
}

impl Touch<'_> {
    fn lay(&self, lie: Lie) -> (Place, f32) {
        self.hand.lies(&self.site, self.spot, self.held, lie, &self.firm)
    }

    /// Lays it flat, and closes it.
    fn settle(&self, mut lie: Lie) -> Laid {
        let mut flat = self.lay(lie);
        for step in [0.20, 0.10, 0.05] {
            for axis in 0..2 {
                for sign in [-1.0, 1.0] {
                    let mut trial = lie;
                    trial.tilt[axis] = (lie.tilt[axis] + sign * step).clamp(-0.45, 0.45);
                    let found = self.lay(trial);
                    if found.1 + 0.004 * trial.tilt[axis].powi(2) < flat.1 + 0.004 * lie.tilt[axis].powi(2) {
                        (lie, flat) = (trial, found);
                    }
                }
            }
        }
        self.close(lie, flat.0, flat.1, &[])
    }

    /// `things` is what is always beside her there, such as what she lies on.
    fn close(&self, lie: Lie, at: Place, snug: f32, things: &[Pill]) -> Laid {
        let hand = &self.hand;
        let things = hand.seen(things, &at);
        let mut mine = self.firm.clone();
        let (mut shut, mut costs) = hand.close(&hand.seen(&mine, &at), &things, self.fingers, 0.12);
        let mut theirs = None;
        if let Some(hers) = &self.hers {
            // Both hands close at the same time, so each of them is where the other one ends up.
            let rest = Place::new(Vec3::ZERO, Quat::IDENTITY);
            let thick = |pills: Vec<Pill>| -> Vec<Pill> { pills.iter().map(|it| it.thicker(self.thick[1])).collect() };
            let mut least = f32::INFINITY;
            let mut now = shut;
            for _ in 0..4 {
                let (bends, _) = hers.close(&hers.seen(&thick(hand.skin(&now, &at)), &rest), &[], Fingers::default(), 0.25);
                let mut skin = thick(hers.skin(&bends, &rest));
                skin.extend_from_slice(&self.skin[skin.len()..]);
                let seen = hand.seen(&skin, &at);
                let own = hand.judge(&now, &seen, self.fingers);
                if own.iter().sum::<f32>() < least {
                    least = own.iter().sum();
                    (shut, costs, mine, theirs) = (now, own, skin, Some(bends));
                }
                now = hand.close(&seen, &things, self.fingers, 0.12).0;
            }
        }
        let mut cost = snug / 0.003 + costs.iter().sum::<f32>() * 2.5e5 + 0.2 * lie.aside.map(|it| (it / 0.02).powi(2)).iter().sum::<f32>();
        if self.fingers.has(Finger::Thumb) && self.spot.goes_round() {
            cost += 6.0 * (opposed(&hand.skin(&shut, &at), &mine) - 0.6).max(0.0);
        }
        if let Some(bends) = &theirs {
            // Fingers that are bent out of the way look worse than fingers that go around.
            cost += bends.iter().skip(1).map(|it| (0.35 - it[0]).max(0.0)).sum::<f32>();
        }
        Laid { lie, at, snug, shut, hers: theirs, cost }
    }
}

impl Clasps {
    /// Before anybody was balanced her body only knows where the part is that it wants to take.
    pub fn new(s: &Script, people: &[Acted], worn: &[Worn], feedback: &mut [Vec<Vec<Goal>>]) -> Self {
        let shoulder = |c: &Clasp| {
            let person = &people[c.hold.who];
            person.take.poses.iter().map(|it| person.human.place(it).bone(person.human.arm[c.hold.side].root).at).collect()
        };
        let shoulders: Vec<Vec<Vec3>> = s.clasps.iter().map(shoulder).collect();
        let mut nearer: Vec<Vec<f32>> = vec![vec![0.0; s.frames]; s.clasps.len()];
        for ((c, shoulders), nearer) in s.clasps.iter().zip(&shoulders).zip(&mut nearer) {
            let long = people[c.hold.who].human.arm[c.hold.side].length(&people[c.hold.who].human.still);
            for frame in s.frame(c.span()[0].max(0.0))..=s.frame(c.span()[1]) {
                let held = &people[c.hold.whose];
                let site = c.hold.spot.site(&held.human, &held.human.place(&held.take.poses[frame]));
                nearer[frame] = (shoulders[frame].distance(site.at) - c.gives - LEANS * long).max(0.0);
                lean(s, c, frame, shoulders[frame], site.at, nearer[frame], feedback);
            }
        }
        Self { shoulders, nearer, worn: worn.to_vec(), fits: vec![None; s.clasps.len()], laid: vec![None; s.clasps.len()], round: 0 }
    }

    /// Puts every hand on whom it has. Says whether another round of the bodies may bring somebody nearer.
    pub fn fit(&mut self, s: &Script, m: &Motion, people: &mut [Acted], feedback: &mut [Vec<Vec<Goal>>], faults: &mut Vec<String>) -> bool {
        let mut retry = false;
        for index in order(s) {
            let c = &s.clasps[index];
            if self.round < CHOOSES || self.fits[index].is_none() {
                self.fits[index] = Some(self.choose(s, m, people, index));
            }
            let Some(fit) = self.fits[index].clone() else { continue };
            give(s, people, c, &fit, &self.shoulders[index]);
            if let Some((second, miss)) = self.put(s, m, people, index, &fit, feedback) {
                retry |= matches!(miss.why, Why::Far | Why::Wrist);
                let g = c.hold;
                faults.push(format!("{} on the {} of {} at {second:.3} s: {miss}", people[g.who].name, g.spot.name(), people[g.whose].name));
            }
        }
        self.round += 1;
        retry
    }

    fn choose(&mut self, s: &Script, m: &Motion, people: &[Acted], index: usize) -> Fit {
        let c = &s.clasps[index];
        let g = c.hold;
        let (person, held) = (&people[g.who], &people[g.whose]);
        let hand = Hand::new(person, g.side);
        let first = s.frame(g.from);
        let last = s.frame(g.until);
        let cover = self.worn[g.who].hands[g.side];
        // Her skin on the axes of the part that is held. Her fingers are open there when they close around the hand themselves.
        let mutual = matches!(g.spot, Spot::Palm(_)) && g.grip.holds();
        let mut pose = held.take.poses[first].clone();
        let mut posed = held.human.place(&pose);
        let hers = g.spot.hand().filter(|_| mutual).map(|side| Hand::new(held, side));
        if let Some(hers) = &hers {
            hers.put(&mut pose, &mut posed, &hers.open());
        }
        let carrier = g.spot.carrier(&held.human, &posed);
        let local = |v: Vec3| carrier.turn.conjugate() * (v - carrier.at);
        let skin: Vec<Pill> = g
            .spot
            .skin(&held.human, &posed, held.marks, &self.worn[g.whose])
            .into_iter()
            .map(|it| Pill::new(local(it.from), local(it.to), it.radius + cover))
            .collect();
        let site = g.spot.site(&held.human, &posed).against(&carrier);
        // Her own fingers come out of the way, so only what cannot do that counts for the palm.
        let firm = skin_for(&skin, hers.is_some(), held, g.spot);

        let touch = Touch {
            hand,
            hers,
            held: &held.human,
            spot: g.spot,
            fingers: g.grip.fingers(),
            site,
            skin,
            firm,
            thick: [cover, cover + g.spot.hand().map_or(0.0, |side| self.worn[g.whose].hands[side])],
        };
        let hand = &touch.hand;

        let moments: Vec<Moment> = (0..5)
            .map(|i| first + (last - first) * i / 4)
            .map(|frame| {
                let (pills, hulls) = all_skin(s, m, people, &self.worn, c, frame);
                Moment { frame, posed: person.human.place(&person.take.poses[frame]), pills, hulls }
            })
            .collect();
        // Where the part is in each of those, for each way in which she may bring it, and how much her own hand gets in the way then.
        let meets: Vec<(Meets, Vec<Place>, f32)> = Meets::all(c)
            .into_iter()
            .map(|it| {
                let mut cost = 0.8 * it.by.length() + 0.5 * it.twist.abs();
                let theirs = easy(held.limits);
                let carriers = moments
                    .iter()
                    .map(|moment| {
                        let mut pose = held.take.poses[moment.frame].clone();
                        if let Some(side) = g.spot.arm() {
                            it.put(&held.human, &theirs, side, &mut pose, c.gives, 1.0, Vec3::ZERO);
                        }
                        let posed = held.human.place(&pose);
                        if let Some(side) = g.spot.hand() {
                            let mut hers: Vec<Pill> = HandShape::of(&held.human, &posed, side).all_pills().copied().collect();
                            if let Some(hand) = &touch.hers {
                                hers.extend(hand.skin(&hand.open(), &g.spot.carrier(&held.human, &posed)));
                            }
                            cost += (0.004 - moment.room(&hers)).max(0.0) * 900.0 / moments.len() as f32;
                        }
                        g.spot.carrier(&held.human, &posed)
                    })
                    .collect();
                (it, carriers, cost)
            })
            .collect();
        let ask = Ask { limits: easy(person.limits), elbow: c.elbow, seconds: 1.0, ..Default::default() };

        let laid = self.laid[index].get_or_insert_with(|| {
            let turns: Vec<f32> = match c.across {
                Some(turn) => [-0.2, -0.1, 0.0, 0.1, 0.2].into_iter().map(|it| turn + it).collect(),
                None => (0..24).map(|it| TAU * it as f32 / 24.0).collect(),
            };
            let mut lies = Vec::new();
            for turn in turns {
                let mut some: Vec<(Lie, Place, f32)> = Vec::new();
                for along in [-0.02, 0.0, 0.02] {
                    for across in [-0.02, 0.0, 0.02] {
                        let lie = Lie { turn, aside: [along, across], tilt: [0.0; 2] };
                        let (at, snug) = touch.lay(lie);
                        some.push((lie, at, snug + 0.0005 * lie.aside.map(|it| (it / 0.02).powi(2)).iter().sum::<f32>()));
                    }
                }
                some.sort_by(|a, b| a.2.total_cmp(&b.2));
                lies.extend(some.into_iter().take(LIES).map(|it| it.0));
            }
            // Each of them by itself, so all at the same time.
            let threads = std::thread::available_parallelism().map_or(1, |it| it.get().min(4));
            let touch = &touch;
            std::thread::scope(|scope| {
                let all: Vec<_> = lies
                    .chunks(lies.len().div_ceil(threads))
                    .map(|some| scope.spawn(move || some.iter().map(|it| touch.settle(*it)).collect::<Vec<_>>()))
                    .collect();
                all.into_iter().flat_map(|it| it.join().unwrap_or_else(|why| std::panic::resume_unwind(why))).collect()
            })
        });
        let middle = moments.len() / 2;
        let shoulders = &self.shoulders[index];
        let long = person.human.arm[g.side].length(&person.human.still);
        let mut all: Vec<(usize, usize, f32)> = Vec::new();
        for (number, it) in laid.iter().enumerate() {
            let palm = hand.palm_at(&it.at);
            for (index, (_, carriers, fee)) in meets.iter().enumerate() {
                let mut arm = 0.0;
                for (moment, carrier) in moments.iter().zip(carriers) {
                    // Nobody leans further than she has to when the other one can bring her hand.
                    let leans = shoulders[moment.frame].distance(it.at.within(carrier).at) - LEANS * long;
                    arm += 25.0 * leans.max(0.0);
                    let [comfort, far, excess] = hold::wrist_cost(&person.human, &moment.posed, g.side, it.at.within(carrier), &ask);
                    arm += comfort.min(30.0) * 0.2 + far * 60.0 + excess * 0.4;
                }
                let there: Vec<Pill> = palm.iter().map(|it| it.within(&carriers[middle])).collect();
                let tight = (0.004 - moments[middle].room(&there)).max(0.0) * 400.0;
                all.push((number, index, it.cost + arm / moments.len() as f32 + tight + fee));
            }
        }
        all.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut some: Vec<(usize, usize, f32)> = Vec::new();
        for it in all {
            if some.len() < 72 && some.iter().filter(|other| other.0 == it.0).count() < 9 {
                some.push(it);
            }
        }
        let sign = if g.side == 0 { 1.0 } else { -1.0 };
        let poles = [
            None,
            Some(Vec3::new(0.9 * sign, 0.2, -0.6)),
            Some(Vec3::new(0.15 * sign, 0.3, -1.0)),
            Some(Vec3::new(1.0 * sign, 0.4, 0.1)),
            Some(Vec3::new(0.6 * sign, 0.9, -0.2)),
        ];
        // With the whole arm there, in what does it go? Its elbow may help.
        let whole = |it: &Laid, carriers: &[Place], most: f32| {
            let mut arm = (f32::INFINITY, None);
            for pole in if c.elbow.is_some() { &poles[..1] } else { &poles[..] } {
                let mut total = pole.map_or(0.0, |_| 0.5);
                for (moment, carrier) in moments.iter().zip(carriers) {
                    if total >= arm.0.min(most) {
                        break;
                    }
                    let mut posed = moment.posed.clone();
                    let mut pose = person.take.poses[moment.frame].clone();
                    let chest = person.human.turned(&posed, person.human.chest());
                    let ask = Ask { elbow: c.elbow.or(pole.map(|it| chest * it)), ..ask };
                    let to = it.at.within(carrier);
                    let missed = hold::wrist_to(&person.human, &mut pose, &mut posed, g.side, to, &ask).err();
                    total += missed.map_or(0.0, |it| if it.why == Why::Far { 5.0 + it.by * 100.0 } else { 2.0 + it.by * 0.4 });
                    let mut mine: Vec<Pill> = hand.skin(&it.shut, &to);
                    mine.extend(forearm(&person.human, &posed, g.side, self.worn[g.who].sleeves));
                    total += (0.003 - moment.room(&mine)).max(0.0) * 400.0;
                }
                if total < arm.0 {
                    arm = (total, *pole);
                }
            }
            arm
        };
        let share = 2.0 / moments.len() as f32;
        let mut some: Vec<(usize, usize, f32, f32)> =
            some.into_iter().map(|(number, meet, rough)| (number, meet, rough, rough + share * whole(&laid[number], &meets[meet].1, 200.0).0)).collect();
        some.sort_by(|a, b| a.3.total_cmp(&b.3));
        some.truncate(14);

        let mut best: Option<(f32, Fit)> = None;
        // What is good enough by itself, and then the best of those once more around what is beside her.
        let mut again = true;
        let mut last_best: Option<(Laid, usize, f32, f32)> = None;
        let mut queue: Vec<(Laid, usize, f32)> = some.into_iter().map(|it| (laid[it.0].clone(), it.1, it.2)).collect();
        while let Some((it, meet, rough)) = queue.pop() {
            let (meets_, carriers, _) = &meets[meet];
            let mut cost = rough;
            let arm = whole(&it, carriers, f32::INFINITY);
            // It also has to get there, and away again.
            for end in [0, moments.len() - 1] {
                let moment = &moments[end];
                let own = &person.take.poses[moment.frame];
                let mut full = own.clone();
                let mut posed = moment.posed.clone();
                let to = it.at.within(&carriers[end]);
                let elbow = c.elbow.or(arm.1.map(|it| person.human.turned(&posed, person.human.chest()) * it));
                let _ = hold::wrist_to(&person.human, &mut full, &mut posed, g.side, to, &Ask { elbow, ..ask });
                let mut around = moment.near(&Pill::new(moment.posed.bone(person.human.arm[g.side].end).at, to.at, 0.26));
                around.pills.extend(touch.skin.iter().map(|it| it.within(&carriers[end])));
                let around = &around;
                let steps = [0.62, 0.50, 0.40, 0.30, 0.72].map(|u| Step { u, around, way: Way::new(person, g.side, u, own, &full, carriers[end], to) });
                cost += 60.0 * hand.route(&steps, site.turn * Vec3::Z, &hand.open(), self.worn[g.who].sleeves, false).1.max(0.0);
            }
            cost += arm.0 * share;
            if best.as_ref().is_none_or(|old| cost < old.0) {
                best = Some((cost, Fit { at: it.at, shut: it.shut, hers: it.hers, pole: arm.1, meets: *meets_ }));
                last_best = Some((it, meet, rough, arm.0));
            }
            if queue.is_empty()
                && again
                && let Some((it, meet, rough, _)) = last_best.take().filter(|it| it.3 > 0.5)
            {
                again = false;
                let carriers = &meets[meet].1;
                let near = |p: &Pill| clear::pills(p, &Pill::new(it.at.at, it.at.at, 0.0)) < 0.25;
                let things: Vec<Pill> = moments[middle].pills.iter().map(|p| on(p, &carriers[middle])).filter(near).collect();
                let round = touch.close(it.lie, it.at, it.snug, &things);
                let rough = rough - it.cost + round.cost;
                queue.push((round, meet, rough));
            }
        }
        best.map(|it| it.1).unwrap_or_else(|| Fit { at: site, shut: hand.open(), hers: None, pole: None, meets: Meets::default() })
    }

    /// The whole stretch: the hand comes, has her, and goes. Returns the worst moment of an arm that does not get there.
    fn put(&mut self, s: &Script, m: &Motion, people: &mut [Acted], index: usize, fit: &Fit, feedback: &mut [Vec<Vec<Goal>>]) -> Option<(f32, hold::Missed)> {
        let c = &s.clasps[index];
        let g = c.hold;
        let [comes, goes] = c.span();
        let shut = [(g.from * s.fps + 1e-3).floor() as usize, s.since(g.until)].map(|it| it.min(s.frames - 1));
        let (first, last) = (s.frame(comes.max(0.0)).min(shut[0]), s.frame(goes).max(shut[1]));
        if let (Some(bends), Some(side)) = (&fit.hers, g.spot.hand()) {
            let held = &people[g.whose];
            let hers = Hand::new(held, side);
            let mut poses = Vec::new();
            for frame in first..=last {
                let mut pose = held.take.poses[frame].clone();
                let mut posed = held.human.place(&pose);
                fingers(&hers, &mut pose, &mut posed, bends, along(s, c, frame));
                poses.push(pose);
            }
            people[g.whose].take.poses.splice(first..=last, poses);
        }
        let held = &people[g.whose];
        let carriers: Vec<Place> = (first..=last).map(|frame| g.spot.carrier(&held.human, &held.human.place(&held.take.poses[frame]))).collect();
        let person = &people[g.who];
        let hand = Hand::new(person, g.side);
        let h = &person.human;
        let arm = h.arm[g.side];
        let limits = easy(person.limits);
        let mut done: Vec<Pose> = person.take.poses[first..=last].to_vec();
        let mut worst: Option<(f32, hold::Missed)> = None;
        let mut reach = |frame: usize, before: Option<&Held>| {
            let mut pose = person.take.poses[frame].clone();
            let mut posed = h.place(&pose);
            let elbow = c.elbow.or(fit.pole.map(|it| h.turned(&posed, h.chest()) * it));
            let ask = Ask { limits, elbow, before, seconds: 1.0 / s.fps, room: None };
            let to = fit.at.within(&carriers[frame - first]);
            let missed = hold::wrist_to(h, &mut pose, &mut posed, g.side, to, &ask).err();
            let own = Held { much: 1.0, elbow: Some(posed.bone(arm.middle).at), ..Held::default() };
            if let Some(miss) = missed
                && worst.is_none_or(|old| miss.by > old.1.by)
            {
                worst = Some((s.time(frame), miss));
            }
            (pose, own)
        };
        let mut before = None;
        for frame in shut[0]..=shut[1] {
            let (pose, own) = reach(frame, before.as_ref());
            before = Some(own);
            done[frame - first] = pose;
        }
        let frozen = [&person.take.poses[first], &person.take.poses[last]].map(Clone::clone);
        let closed = [&done[shut[0] - first], &done[shut[1] - first]].map(Clone::clone);
        let way = |frame: usize, u: f32| {
            let after = usize::from(frame > shut[1]);
            // It leaves from where it was, whatever its own arm does after that.
            let mut own = person.take.poses[frame].clone();
            for bone in [h.clavicle[g.side], arm.root, arm.middle, arm.end] {
                *own.bone(bone) = frozen[after].bones()[usize::from(bone)];
            }
            let carrier = carriers[frame - first];
            Way::new(person, g.side, u, &own, &closed[after], carrier, fit.at.within(&carrier))
        };
        // How it comes, and how it goes, past everybody as they move meanwhile.
        let site = g.spot.site(&held.human, &held.human.place(&held.take.poses[shut[0]])).against(&carriers[shut[0] - first]);
        let routes = [first..shut[0], shut[1] + 1..last + 1].map(|frames| {
            let after = frames.start > first;
            let begin = h.place(&frozen[usize::from(after)]).bone(arm.end).at;
            let moments: Vec<(f32, Moment)> = [0.57, 0.41, 0.73, 0.49, 0.33, 0.65, 0.81, 0.25, 0.90, 0.16]
                .into_iter()
                .filter_map(|u| frames.clone().min_by(|a, b| (along(s, c, *a) - u).abs().total_cmp(&(along(s, c, *b) - u).abs())))
                .map(|frame| {
                    let (mut pills, hulls) = all_skin(s, m, people, &self.worn, c, frame);
                    let posed = held.human.place(&held.take.poses[frame]);
                    let cover = self.worn[g.who].hands[g.side];
                    pills.extend(g.spot.skin(&held.human, &posed, held.marks, &self.worn[g.whose]).into_iter().map(|it| it.thicker(cover)));
                    let line = Pill::new(begin, fit.at.within(&carriers[frame - first]).at, 0.28);
                    (along(s, c, frame), Moment { frame, posed, pills, hulls }.near(&line))
                })
                .collect();
            let steps: Vec<Step> = moments.iter().map(|(u, around)| Step { u: *u, around, way: way(around.frame, *u) }).collect();
            let found = hand.route(&steps, site.turn * Vec3::Z, &fit.shut, self.worn[g.who].sleeves, true);
            found.0
        });
        for frame in first..=last {
            let u = along(s, c, frame);
            if u >= 1.0 {
                let pose = &mut done[frame - first];
                let mut posed = h.place(pose);
                hand.put(pose, &mut posed, &fit.shut);
                continue;
            }
            let (mut pose, _) = way(frame, u).put(h, g.side, u, &routes[usize::from(frame > shut[1])]);
            let mut posed = h.place(&pose);
            fingers(&hand, &mut pose, &mut posed, &fit.shut, u);
            done[frame - first] = pose;
        }

        // Her body says how near that shoulder really came. What still misses is asked for on top of it.
        let long = arm.length(&h.still);
        let nearer = &mut self.nearer[index];
        for frame in shut[0]..=shut[1] {
            let shoulder = h.place(&person.take.poses[frame]).bone(arm.root).at;
            let misses = shoulder.distance(fit.at.within(&carriers[frame - first]).at) - LEANS * long;
            nearer[frame] = (nearer[frame] + misses).clamp(0.0, FURTHEST);
        }
        let ends = shut.map(|it| nearer[it]);
        nearer[..shut[0]].fill(ends[0]);
        nearer[shut[1]..].fill(ends[1]);
        for frame in first..=last {
            lean(s, c, frame, self.shoulders[index][frame], fit.at.within(&carriers[frame - first]).at, self.nearer[index][frame], feedback);
        }
        people[g.who].take.poses.splice(first..=last, done);
        for [a, b] in [[first, shut[0]], [last, shut[1]]] {
            let (low, high) = (a.min(b), a.max(b));
            if high <= low + 1 {
                continue;
            }
            let frames: Vec<Around> = (low + 1..high)
                .map(|frame| {
                    let (pills, things) = all_skin(s, m, people, &self.worn, c, frame);
                    let held = &people[g.whose];
                    let cover = self.worn[g.who].hands[g.side];
                    let skin = g.spot.skin(&held.human, &held.human.place(&held.take.poses[frame]), held.marks, &self.worn[g.whose]);
                    let u = (frame - low) as f32 / (high - low) as f32;
                    Around::skin(frame, u, pills, things, skin.into_iter().map(|it| it.thicker(cover)).collect())
                })
                .collect();
            clear_way(&mut people[g.who], g.side, &frames, 12);
            // From the hold outwards.
            let mut frames: Vec<usize> = (low + 1..high).collect();
            if b == high {
                frames.reverse();
            }
            let around: Vec<Passes> = frames
                .iter()
                .map(|&frame| {
                    let held = &people[g.whose];
                    let posed = held.human.place(&held.take.poses[frame]);
                    let cover = self.worn[g.who].hands[g.side];
                    let skin = g.spot.skin(&held.human, &posed, held.marks, &self.worn[g.whose]);
                    Passes { u: along(s, c, frame), lifts: true, skin: skin.into_iter().map(|it| it.thicker(cover)).collect() }
                })
                .collect();
            pass(&mut people[g.who], g.side, &fit.shut, &frames, &around);
            if let (Some(bends), Some(side)) = (&fit.hers, g.spot.hand()) {
                let thick = self.worn[g.who].hands[g.side] + self.worn[g.whose].hands[side];
                let around: Vec<Passes> = frames
                    .iter()
                    .map(|&frame| {
                        let h = &people[g.who].human;
                        let hand = HandShape::of(h, &h.place(&people[g.who].take.poses[frame]), g.side);
                        Passes { u: along(s, c, frame), lifts: false, skin: hand.all_pills().map(|it| it.thicker(thick)).collect() }
                    })
                    .collect();
                pass(&mut people[g.whose], side, bends, &frames, &around);
            }
        }
        worst
    }
}

/// What a hand passes in one picture.
struct Passes {
    u: f32,
    /// Its palm comes up from that as well, and not only its fingers.
    lifts: bool,
    skin: Vec<Pill>,
}

impl Passes {
    /// Metres that it stays off that. At the end it touches.
    fn room(&self) -> f32 {
        PASSES * (3.0 - 2.0 * ease((self.u - 0.50) / 0.25) - 1.8 * ease((self.u - 0.80) / 0.20))
    }
}

/// The last few millimetres on the way: a palm comes up a little, and each finger goes around what it would go through. The pictures begin
/// at the one beside the hold, so every finger finds its way from where it lay.
fn pass(person: &mut Acted, side: usize, shut: &Bends, frames: &[usize], around: &[Passes]) {
    let (h, arm) = (&person.human, person.human.arm[side]);
    let hand = Hand::new(person, side);
    let count = around.len();
    let mut places = Vec::new();
    let mut hands: Vec<Vec<Pill>> = Vec::new();
    for (&frame, it) in frames.iter().zip(around) {
        let posed = h.place(&person.take.poses[frame]);
        let at = Place::new(posed.bone(arm.end).at, h.turned(&posed, arm.end));
        // Early on its fingers hang, and only the hand as a whole can get out of the way.
        let mine = if it.u > 0.5 { hand.palm_at(&at) } else { HandShape::of(h, &posed, side).all_pills().copied().collect() };
        hands.push(mine);
        places.push(at);
    }
    // Each picture says how it gets clear, and the ones beside it begin and end that.
    let mut lifts = vec![Vec3::ZERO; count];
    for _ in 0..6 {
        let up: Vec<Vec3> = around
            .iter()
            .enumerate()
            .map(|(index, it)| {
                if !it.lifts {
                    return Vec3::ZERO;
                }
                let mut worst = (it.room(), Vec3::ZERO);
                for mine in &hands[index] {
                    let mine = Pill::new(mine.from + lifts[index], mine.to + lifts[index], mine.radius);
                    for skin in &around[index].skin {
                        let gap = clear::pills(&mine, skin);
                        if gap < worst.0 {
                            let (hull, place) = skin.hull();
                            worst = (gap, clear::between(&mine, &hull, &place).out);
                        }
                    }
                }
                worst.1 * (it.room() - worst.0)
            })
            .collect();
        if up.iter().all(|it| *it == Vec3::ZERO) {
            break;
        }
        for index in 0..count {
            let (mut by, mut all) = (Vec3::ZERO, 0.0);
            for (other, up) in up.iter().enumerate().filter(|it| *it.1 != Vec3::ZERO) {
                let share = ease(1.0 - index.abs_diff(other) as f32 / (2 * SPREADS) as f32);
                (by, all) = (by + *up * share, all + share);
            }
            lifts[index] += by / f32::max(all, 1.0) * ((1.0 - around[index].u) / 0.05).min(1.0);
        }
    }
    let mut last = (*shut, *shut);
    let mut before: Option<Vec<Pill>> = None;
    let mut poses = Vec::new();
    for (index, it) in around.iter().enumerate() {
        let mut pose = person.take.poses[frames[index]].clone();
        let mut posed = h.place(&pose);
        let mut at = places[index];
        if lifts[index] != Vec3::ZERO {
            at.at += lifts[index];
            let wrist = *posed.bone(arm.end);
            arm.reach(&h.skeleton, &mut pose, &mut posed, wrist.at + lifts[index], wrist.turn);
        }
        if it.u > 0.5 {
            let wants = hand.closing(shut, it.u);
            let mut bends: Bends = std::array::from_fn(|f| std::array::from_fn(|i| last.1[f][i] + wants[f][i] - last.0[f][i]));
            let seen = hand.seen(&it.skin, &at);
            // Between two pictures as well.
            let half: Vec<Pill> =
                before.iter().flat_map(|old| old.iter().zip(&seen)).map(|(a, b)| Pill::new((a.from + b.from) * 0.5, (a.to + b.to) * 0.5, b.radius)).collect();
            let old = last.1;
            let mut done: Vec<Finger> = Vec::new();
            for f in [Finger::Index, Finger::Middle, Finger::Ring, Finger::Little, Finger::Thumb] {
                let Some(digit) = &hand.digits[f.index()] else { continue };
                let near = hand.near(f, &done, &bends);
                bends[f.index()] = around_it(digit, wants[f.index()], bends[f.index()], &seen, (&old[f.index()], &half), &near, it.room());
                done.push(f);
            }
            before = Some(seen);
            hand.put(&mut pose, &mut posed, &bends);
            last = (wants, bends);
        }
        poses.push(pose);
    }
    for (&frame, pose) in frames.iter().zip(poses) {
        person.take.poses[frame] = pose;
    }
}

/// The bends nearest to what a finger wants with which it goes through nothing, found from where it is.
fn around_it(
    digit: &Digit,
    wants: [f32; 5],
    from: [f32; 5],
    skin: &[Pill],
    (old, half): (&[f32; 5], &[Pill]),
    near: &[(Pill, [f32; 3])],
    space: f32,
) -> [f32; 5] {
    // A thumb that turns around its cone goes far only when it is bent.
    let on = |q: &[f32; 5]| if digit.thumb { [q[0] * q[3].cos(), q[0] * q[3].sin(), q[1], q[2], q[4]] } else { [q[0], q[3], q[1], q[2], q[4]] };
    let goal = on(&wants);
    let cost = |q: &[f32; 5]| {
        let mut deep = 0.0;
        for (i, bone) in digit.bend(*q).bones.iter().enumerate() {
            for it in skin {
                deep += (space - clear::pills(bone, it)).max(0.0).powi(2);
            }
            for (it, slack) in near {
                deep += (0.0001 - clear::pills(bone, it) - slack[i]).max(0.0).powi(2);
            }
        }
        if !half.is_empty() {
            for bone in digit.bend(Hand::toward(if digit.thumb { 0 } else { 1 }, old, q, [0.5; 5])).bones {
                for it in half {
                    deep += (space.min(0.0) - clear::pills(&bone, it)).max(0.0).powi(2);
                }
            }
        }
        on(q).iter().zip(goal).map(|(a, b)| (a - b).powi(2)).sum::<f32>() * 1e-6 + 40.0 * deep
    };
    let mut q = from;
    let mut least = cost(&q);
    for step in [0.05, 0.02, 0.008, 0.003, 0.0012] {
        for _ in 0..6 {
            let before = least;
            for i in 0..5 {
                for sign in [-1.0, 1.0] {
                    let mut trial = q;
                    trial[i] = (trial[i] + sign * step).clamp(digit.bounds[i][0], digit.bounds[i][1]);
                    let value = cost(&trial);
                    if value < least {
                        (q, least) = (trial, value);
                    }
                }
            }
            if least >= before {
                break;
            }
        }
    }
    q
}

/// Pills of a palm in the skin of a hand, which come first there.
fn hand_palm(h: &Human, spot: Spot) -> usize {
    spot.hand().map_or(0, |side| HandShape::of(h, &h.still, side).palm().len())
}

/// Her skin without the fingers that close around the other hand later. Their knuckles stay.
fn skin_for(skin: &[Pill], mutual: bool, held: &Acted, spot: Spot) -> Vec<Pill> {
    if !mutual {
        return skin.to_vec();
    }
    let palm = hand_palm(&held.human, spot);
    // The first bones of four fingers, and the wrist after all fingers.
    skin.iter().enumerate().filter(|(i, _)| *i < palm || *i >= palm + 15 || (*i >= palm + 3 && (*i - palm) % 3 == 0)).map(|it| *it.1).collect()
}

fn on(pill: &Pill, carrier: &Place) -> Pill {
    let back = |v: Vec3| carrier.turn.conjugate() * (v - carrier.at);
    Pill::new(back(pill.from), back(pill.to), pill.radius)
}

/// The same turn as `to`, on the side of `from`.
fn near(from: &Place, to: &Place) -> Place {
    if from.turn.dot(to.turn) < 0.0 { Place { turn: -from.turn, ..*from } } else { *from }
}

/// A wrist passes its limit between two pictures sooner than in them.
fn easy(mut limits: anatomy::Limits) -> anatomy::Limits {
    for range in [&mut limits.wrist_twists, &mut limits.wrist_leans, &mut limits.wrist_bends] {
        range[0] += 0.4;
        range[1] -= 0.4;
    }
    limits
}

fn forearm(h: &Human, posed: &Posed, side: usize, sleeve: f32) -> Vec<Pill> {
    let body = BodyShape::of(h, posed, Default::default());
    body.pills().iter().filter(|it| it.0 == BodyPart::Forearm(side)).map(|it| it.1.thicker(sleeve)).collect()
}

/// How far the two most opposite contacts between some skin are from being opposite, in radians.
fn opposed(mine: &[Pill], skin: &[Pill]) -> f32 {
    let mut ways: Vec<Vec3> = Vec::new();
    for a in mine {
        for b in skin {
            if clear::pills(a, b) < 0.0015 {
                let (hull, place) = b.hull();
                ways.push(clear::between(a, &hull, &place).out);
            }
        }
    }
    let mut least = PI;
    for (i, a) in ways.iter().enumerate() {
        for b in &ways[i + 1..] {
            least = least.min((-a.dot(*b)).clamp(-1.0, 1.0).acos());
        }
    }
    least
}

/// How an open hand comes to somebody, and goes from her, on the axes of the part that is held.
#[derive(Clone, Copy, Debug)]
struct Route {
    /// The side from which it comes down on her.
    from: Vec3,
    /// Metres that it goes round, in the middle of the way before that.
    over: Vec3,
}

/// One moment on the way of a hand.
struct Step<'a> {
    u: f32,
    /// Everything there, with the part that it goes to.
    around: &'a Moment<'a>,
    way: Way,
}

/// What an arm does in between, whatever route it takes.
struct Way {
    pose: Pose,
    posed: Posed,
    carrier: Place,
    /// Where the wrist is before, and where it goes.
    begin: Vec3,
    there: Place,
    /// How the hand is turned on its forearm.
    local: Quat,
    limits: anatomy::Limits,
}

impl Way {
    /// Between its own pose and the one in which it closes.
    fn new(person: &Acted, side: usize, u: f32, own: &Pose, closed: &Pose, carrier: Place, there: Place) -> Self {
        let h = &person.human;
        let arm = h.arm[side];
        let w = Route::over_there(u);
        let mut pose = own.clone();
        for bone in [h.clavicle[side], arm.root, arm.middle] {
            let to = closed.bones()[usize::from(bone)];
            *pose.bone(bone) = near(&own.bones()[usize::from(bone)], &to).blend(&to, w);
        }
        let end = usize::from(arm.end);
        let local = own.bones()[end].turn.slerp(closed.bones()[end].turn, w);
        let posed = h.place(&pose);
        Self { pose, posed, carrier, begin: h.place(own).bone(arm.end).at, there, local, limits: easy(person.limits) }
    }

    fn put(&self, h: &Human, side: usize, u: f32, route: &Route) -> (Pose, Posed) {
        let arm = h.arm[side];
        let (mut pose, mut posed) = (self.pose.clone(), self.posed.clone());
        let goal = self.there.turn * h.still.bone(arm.end).turn;
        arm.reach(&h.skeleton, &mut pose, &mut posed, route.at(u, self.begin, self.there.at, &self.carrier), goal);
        // The hand goes with the forearm, and lies as it has to at the end. A hand that has not come yet does not aim at one that has not
        // turned yet.
        let goal = pose.bone(arm.end).turn;
        let mut fits = |share: f32| {
            pose.bone(arm.end).turn = self.local.slerp(goal, share);
            pose.place(&h.skeleton, &mut posed);
            self.limits.beyond_wrist(&anatomy::wrist(h, &posed, side)) == 0.0
        };
        let most = ease((u - 0.60) / 0.30);
        if !fits(most) {
            let [mut low, mut high] = [0.0, most];
            for _ in 0..8 {
                let middle = (low + high) * 0.5;
                if fits(middle) { low = middle } else { high = middle }
            }
            fits(low);
        }
        (pose, posed)
    }
}

impl Route {
    /// How far it is on the way to the place beside her.
    fn over_there(u: f32) -> f32 {
        ease(u / 0.66)
    }

    /// Where the wrist is when it is that far on its way from `begin` to `there`: beside her first, and then down on her.
    fn at(&self, u: f32, begin: Vec3, there: Vec3, carrier: &Place) -> Vec3 {
        let w = Self::over_there(u);
        let beside = there + carrier.turn * self.from * (OFF * (1.0 - ease((u - 0.50) / 0.36)));
        begin.lerp(beside, w) + carrier.turn * self.over * (4.0 * w * (1.0 - w))
    }
}

impl Hand<'_> {
    /// The way of a hand from where it is to the place that it will have on somebody, and how badly it goes through anything there. `out` is the
    /// way out of the skin, on the axes of the part that is held.
    fn route(&self, steps: &[Step], out: Vec3, shut: &Bends, sleeve: f32, fine: bool) -> (Route, f32) {
        let bends: Vec<Bends> = steps.iter().map(|it| self.closing(shut, it.u)).collect();
        let straight = steps.first().map_or(out, |it| it.way.carrier.turn.conjugate() * (it.way.begin - it.way.there.at).normalize_or_zero());
        let judge = |route: &Route, fee: f32, most: f32| {
            let mut cost = fee;
            for (it, bends) in steps.iter().zip(&bends) {
                let (_, posed) = it.way.put(self.h, self.side, it.u, route);
                let arm = self.h.arm[self.side];
                cost += 0.002 * it.way.limits.beyond_wrist(&anatomy::wrist(self.h, &posed, self.side)).min(20.0);
                let mut skin = self.skin(bends, &Place::new(posed.bone(arm.end).at, self.h.turned(&posed, arm.end)));
                skin.extend(forearm(self.h, &posed, self.side, sleeve));
                // It may come nearer at the end, where it touches.
                let room = 0.004 * (1.0 - ease((it.u - 0.55) / 0.30)) + 0.0002;
                cost += (room - it.around.room(&skin)).max(0.0);
                if cost >= most {
                    break;
                }
            }
            cost
        };
        let (one, other) = out.any_orthonormal_pair();
        let mut all = Vec::new();
        for lean in [0.0f32, 0.5, 0.95, 1.35] {
            for step in 0..if lean == 0.0 { 1 } else { 12 } {
                let (sin, cos) = (TAU * step as f32 / 12.0).sin_cos();
                let way = out * lean.cos() + (one * cos + other * sin) * lean.sin();
                let fee = 0.002 * lean - 0.002 * way.dot(straight);
                let route = Route { from: way, over: Vec3::ZERO };
                all.push((judge(&route, fee, f32::INFINITY), route, fee));
            }
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best = (all[0].1, all[0].0);
        for (_, route, fee) in all.into_iter().take(if fine { 8 } else { 0 }) {
            if best.1 < 0.002 {
                break;
            }
            for far in [0.05, 0.10, 0.16, 0.24] {
                for it in 0..26 {
                    let it = if it < 13 { it } else { it + 1 };
                    let way = Vec3::new((it % 3) as f32 - 1.0, (it / 3 % 3) as f32 - 1.0, (it / 9) as f32 - 1.0).normalize();
                    let trial = Route { over: way * far, ..route };
                    let cost = judge(&trial, fee + 0.01 * far, best.1);
                    if cost < best.1 {
                        best = (trial, cost);
                    }
                }
            }
        }
        best
    }

    /// Comes down on skin that way until it touches. Returns its place, and how far most of the palm is still off, in metres.
    fn lies(&self, site: &Place, spot: Spot, held: &Human, lie: Lie, skin: &[Pill]) -> (Place, f32) {
        let out = site.turn * Vec3::Z;
        let ahead = site.turn * Vec3::X;
        // Towards her thumb, when it is a hand.
        let aside = spot.hand().map_or_else(|| out.cross(ahead), |side| grasp::ways(held, side)[1]);
        let fingers = ahead * lie.turn.cos() + aside * lie.turn.sin();
        let tilt = Quat::from_axis_angle(fingers, lie.tilt[0]) * Quat::from_axis_angle(fingers.cross(out), lie.tilt[1]);
        let turn = tilt * grasp::turned(self.h, self.side, fingers, -out);
        let middle = turn * grasp::middle(self.h, self.side);
        let above = site.at + ahead * lie.aside[0] + aside * lie.aside[1] - middle;
        let palm: Vec<Pill> = self.rest.palm().iter().map(|it| Pill::new(turn * (it.from - self.wrist), turn * (it.to - self.wrist), it.radius)).collect();
        let gaps = |up: f32| {
            palm.iter().map(move |it| {
                let by = above + out * up;
                room(&[Pill::new(it.from + by, it.to + by, it.radius)], skin)
            })
        };
        // It is at least this far from touching, so it may always come that much nearer.
        let mut up = 0.09;
        for _ in 0..40 {
            let gap = gaps(up).fold(f32::INFINITY, f32::min) - TOUCHES;
            up -= gap;
            if gap.abs() < 2e-5 {
                break;
            }
        }
        let snug = gaps(up).map(|it| it.clamp(0.0, 0.03)).sum::<f32>() / palm.len() as f32;
        (Place::new(above + out * up, turn), snug)
    }
}

/// How far a hand is on its way to her: 0 when it leaves its own place, and 1 as long as it has her.
fn along(s: &Script, c: &Clasp, frame: usize) -> f32 {
    let t = s.time(frame);
    let g = c.hold;
    if t < g.from {
        if g.from <= 0.0 { 1.0 } else { (1.0 - (g.from - t) / c.comes).clamp(0.0, 1.0) }
    } else if t > g.until {
        (1.0 - (t - g.until) / c.goes).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// Her body brings the shoulder so many metres nearer when an arm is too short.
fn lean(s: &Script, c: &Clasp, frame: usize, shoulder: Vec3, wrist: Vec3, nearer: f32, feedback: &mut [Vec<Vec<Goal>>]) {
    let part = Part::Shoulder(c.hold.side);
    let goals = &mut feedback[c.hold.who][frame];
    goals.retain(|it| it.part != part);
    let by = (wrist - shoulder).normalize_or_zero() * nearer;
    goals.push(Goal { much: share(s, c, frame), ..Goal::new(part, shoulder + by) });
}

/// How much her body leans to it.
fn share(s: &Script, c: &Clasp, frame: usize) -> f32 {
    ease(along(s, c, frame))
}

/// Fingers open on the way there, and close at the end.
fn fingers(hand: &Hand, pose: &mut Pose, posed: &mut Posed, shut: &Bends, u: f32) {
    let bends = hand.closing(shut, u);
    let own = pose.clone();
    hand.put(pose, posed, &bends);
    let w = ease(u / 0.50);
    if w < 1.0 {
        for &bone in hand.h.fingers[hand.side].iter().flatten() {
            let there = pose.bones()[usize::from(bone)];
            *pose.bone(bone) = near(&own.bones()[usize::from(bone)], &there).blend(&there, w);
        }
        pose.place(&hand.h.skeleton, posed);
    }
}

/// Whoever is held brings her hand to the one that comes, and gives way towards one that is too far from its shoulder: no further than she says.
fn give(s: &Script, people: &mut [Acted], c: &Clasp, fit: &Fit, shoulders: &[Vec3]) {
    let g = c.hold;
    let Some(side) = g.spot.arm().filter(|_| c.gives > 0.0) else { return };
    let early = c.comes * 0.75;
    let left = c.gives * (1.0 - fit.meets.by.length());
    for frame in s.frame((g.from - early).max(0.0))..=s.frame(g.until + c.goes) {
        let t = s.time(frame);
        // One hold right after the other leaves no time to come or to go.
        let part = |passed: f32, whole: f32| if whole > 0.0 { passed / whole } else { 1.0 };
        let back = if t > g.until { ease(1.0 - part(t - g.until, c.goes)) } else { 1.0 };
        let [comes, drawn] = if g.from <= 0.0 { [1.0; 2] } else { [ease(part(t - g.from + early, early)), ease((t - g.from) / 0.5)] };
        let held = &people[g.whose];
        let bring = |along: Vec3, much: f32| {
            let mut pose = held.take.poses[frame].clone();
            fit.meets.put(&held.human, &easy(held.limits), side, &mut pose, c.gives, much, along);
            pose
        };
        let to = fit.at.within(&g.spot.carrier(&held.human, &held.human.place(&bring(Vec3::ZERO, 1.0))));
        let holder = &people[g.who].human;
        let way = shoulders[frame] - to.at;
        let beyond = (way.length() - EASY * holder.arm[g.side].length(&holder.still)).max(0.0);
        let by = left * (beyond * beyond / (beyond + 0.02) / left.max(1e-6)).tanh() * drawn;
        let pose = bring(way.normalize_or_zero() * by, comes * back);
        people[g.whose].take.poses[frame] = pose;
    }
}

/// Whoever is held moves first, so somebody who is held and holds comes between both.
fn order(s: &Script) -> Vec<usize> {
    let mut left: Vec<usize> = (0..s.clasps.len()).collect();
    let mut out = Vec::new();
    while !left.is_empty() {
        let waits = |index: usize| {
            let c = &s.clasps[index].hold;
            left.iter().any(|other| {
                let it = &s.clasps[*other].hold;
                *other != index && it.who == c.whose && Some(it.side) == c.spot.arm() && it.from < c.until && it.until > c.from
            })
        };
        let next = left.iter().position(|it| !waits(*it)).unwrap_or(0);
        out.push(left.remove(next));
    }
    out
}
