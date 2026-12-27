//! How much room there is between fingers and what is around them.
//!
//! All distances are signed and in metres: positive when shapes are separated, zero when touching, and negative when they overlap.
//! Distances between a [`Pill`] and [`Hull::Box`], [`Hull::Round`], [`Hull::Pill`] or [`Hull::Ball`] are exact; [`Hull::Tight`] uses
//! GJK and EPA in double precision with a stated error below 0.001 mm (well below 0.1 mm).

use glam::{DVec3, Quat, Vec3};
use heaven_asset::prop::{Hull, Prop};

use crate::{
    Human, LEFT, Place, Posed, RIGHT, grasp,
    hold::{Finger, Fingers},
    prop::{Marks, PropPose},
};

/// Pad center fraction along the distal bone, matching [`grasp`].
const PAD_SHARE: f32 = 0.55;
/// Radius multipliers for proximal, middle and distal phalanges relative to the pad radius.
const PHALANX_SCALE: [f32; 3] = [1.15, 1.07, 1.0];
/// Palm pill radius for a hand of [`grasp::size`] 1, and how far a pill lies from its bone towards the palm, in metres. Skin on scanned
/// hands lies 16 to 20 mm under these bones and 7 to 11 mm over them.
const PALM_RADIUS: f32 = 0.013;
const PALM_UNDER: f32 = 0.005;
/// Thenar mound pill radius for the same hand, in metres.
const THENAR_RADIUS: f32 = 0.0135;

/// A round rod with half a ball at each end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pill {
    pub from: Vec3,
    pub to: Vec3,
    pub radius: f32,
}

impl Pill {
    pub const fn new(from: Vec3, to: Vec3, radius: f32) -> Self {
        Self { from, to, radius }
    }

    /// The same with something this thick around it, in metres.
    #[must_use]
    pub fn thicker(self, by: f32) -> Self {
        Self { radius: self.radius + by, ..self }
    }

    /// Seen from outside, when it is known on something that is there.
    #[must_use]
    pub fn within(&self, place: &Place) -> Self {
        Self::new(place.point(self.from), place.point(self.to), self.radius)
    }

    /// The same shape as a hull, for whoever measures things and skin alike.
    #[must_use]
    pub fn hull(&self) -> (Hull, Place) {
        let line = self.to - self.from;
        let turn = line.try_normalize().map_or(Quat::IDENTITY, |way| Quat::from_rotation_arc(Vec3::Z, way));
        (Hull::Pill(self.radius, line.length() * 0.5), Place::new((self.from + self.to) * 0.5, turn))
    }

    /// Bounding sphere `(center, radius)` enclosing the pill.
    pub(crate) fn bounds(&self) -> (Vec3, f32) {
        let mid = (self.from + self.to) * 0.5;
        let half = self.from.distance(self.to) * 0.5;
        (mid, half + self.radius)
    }
}

/// Signed distance from a [`Pill`] to a [`Hull`], together with the surface point and outward normal on the hull.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// Metres between the surfaces; negative when they overlap.
    pub meters: f32,
    /// Point on the surface of the hull where they are nearest or deepest.
    pub on: Vec3,
    /// Unit outward normal of the hull at `on`.
    pub out: Vec3,
}

/// The shape of one hand: three pills for each finger and five for the palm, out of the bones.
///
/// Radii follow from the size of the hand; [`grasp::pad`] gives how deep the skin is at the pads.
#[derive(Clone, Debug, PartialEq)]
pub struct HandShape {
    fingers: [[Pill; 3]; 5],
    finger_lens: [usize; 5],
    palm: [Pill; 5],
    palm_len: usize,
    bound_center: Vec3,
    bound_radius: f32,
}

impl HandShape {
    pub fn of(human: &Human, posed: &Posed, side: usize) -> Self {
        let wrist = human.arm[side].end;
        let wrist_at = posed.bone(wrist).at;
        let scale = grasp::size(human, side).max(0.25);

        let zero = Pill::new(wrist_at, wrist_at, 0.0);
        let mut fingers = [[zero; 3]; 5];
        let mut finger_lens = [0usize; 5];

        for finger in Finger::ALL {
            let idx = finger.index();
            let bones = &human.fingers[side][idx];
            if bones.is_empty() {
                continue;
            }
            let pad = grasp::pad(human, posed, side, finger);
            let r_pad = pad.deep.max(0.002 * scale);
            let first = bones.len().saturating_sub(3);
            let slice = &bones[first..];
            let mut count = 0usize;

            for i in 0..slice.len().min(3) {
                let b = slice[i];
                let from = posed.bone(b).at;
                let (to, radius) = if i + 1 < slice.len() {
                    let next = slice[i + 1];
                    (posed.bone(next).at, r_pad * PHALANX_SCALE[i])
                } else {
                    // Distal phalanx: pull end back by r_pad so the hemisphere ends at `grasp::tips`
                    // while keeping `pad.at` on the cylindrical surface.
                    let still_end = grasp::end(human, side, finger);
                    let world_end = human.turned(posed, b) * still_end;
                    let end_len = world_end.length();
                    let reach = if end_len > 1e-6 { (end_len - r_pad).max(end_len * PAD_SHARE) / end_len } else { 0.0 };
                    (from + world_end * reach, r_pad)
                };
                fingers[idx][count] = Pill::new(from, to, radius);
                count += 1;
            }
            finger_lens[idx] = count;
        }

        // Palm: four metacarpal pills from wrist crease to behind knuckles, plus one thenar pill.
        let r_palm = PALM_RADIUS * scale;
        let under = human.turned(posed, wrist) * grasp::ways(human, side)[2] * PALM_UNDER * scale;
        let r_thenar = THENAR_RADIUS * scale;
        let mut palm = [zero; 5];
        let mut palm_len = 0usize;

        let knuckle_at = |f: usize| -> Option<Vec3> {
            let bones = &human.fingers[side][f];
            let first = bones.len().saturating_sub(3);
            bones.get(first).map(|&b| posed.bone(b).at)
        };

        let mut bases = [wrist_at; 4];
        for (slot, f) in (1..5).enumerate() {
            if let Some(knuckle) = knuckle_at(f) {
                let span = knuckle - wrist_at;
                let len = span.length();
                if len > 1e-4 {
                    let dir = span / len;
                    let start_t = (r_palm / len).min(0.35);
                    let end_t = ((len - r_palm) / len).max(start_t);
                    // Spread the carpal start slightly toward the metacarpal bone if present.
                    let bones = &human.fingers[side][f];
                    let base = if bones.len() >= 4 { posed.bone(bones[0]).at } else { wrist_at + dir * (len * start_t) };
                    bases[slot] = base;
                    let to = wrist_at + dir * (len * end_t);
                    palm[palm_len] = Pill::new(base + under, to + under, r_palm);
                    palm_len += 1;
                }
            }
        }

        // Thenar mound pill from index-side carpal base to the base of the thumb.
        if let Some(thumb_base) = knuckle_at(0) {
            let start = if palm_len > 0 { wrist_at.lerp(bases[0], 0.5) } else { wrist_at };
            palm[palm_len] = Pill::new(start, thumb_base, r_thenar);
            palm_len += 1;
        } else if palm_len == 0 {
            palm[0] = Pill::new(wrist_at, wrist_at, r_palm);
            palm_len = 1;
        }

        let mut min_p = Vec3::splat(f32::INFINITY);
        let mut max_p = Vec3::splat(f32::NEG_INFINITY);
        let mut grow = |p: &Pill| {
            let r = Vec3::splat(p.radius);
            min_p = min_p.min(p.from - r).min(p.to - r);
            max_p = max_p.max(p.from + r).max(p.to + r);
        };
        for p in &palm[..palm_len] {
            grow(p);
        }
        for f in 0..5 {
            for p in &fingers[f][..finger_lens[f]] {
                grow(p);
            }
        }
        let bound_center = (min_p + max_p) * 0.5;
        let mut bound_radius = 0.0f32;
        let mut grow_r = |p: &Pill| {
            bound_radius = bound_radius.max(p.from.distance(bound_center) + p.radius).max(p.to.distance(bound_center) + p.radius);
        };
        for p in &palm[..palm_len] {
            grow_r(p);
        }
        for f in 0..5 {
            for p in &fingers[f][..finger_lens[f]] {
                grow_r(p);
            }
        }

        Self { fingers, finger_lens, palm, palm_len, bound_center, bound_radius }
    }

    pub fn finger(&self, finger: Finger) -> &[Pill] {
        let i = finger.index();
        &self.fingers[i][..self.finger_lens[i]]
    }

    pub fn palm(&self) -> &[Pill] {
        &self.palm[..self.palm_len]
    }

    /// Bounding sphere `(center, radius)` enclosing the whole hand.
    pub(crate) fn bounds(&self) -> (Vec3, f32) {
        (self.bound_center, self.bound_radius)
    }

    /// Metres between any part of the hand and a pill.
    pub(crate) fn room_to(&self, pill: &Pill) -> f32 {
        self.all_pills().map(|it| pills(it, pill)).fold(f32::INFINITY, f32::min)
    }

    /// Every pill of it: the palm first, and then the fingers from the thumb on.
    pub fn all_pills(&self) -> impl Iterator<Item = &Pill> {
        self.palm().iter().chain(Finger::ALL.into_iter().flat_map(|f| self.finger(f).iter()))
    }
}

/// Which part of somebody a pill of a [`BodyShape`] is. Sides are [`LEFT`] and [`RIGHT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyPart {
    Head,
    Neck,
    Trunk,
    UpperArm(usize),
    Forearm(usize),
    Thigh(usize),
    Shin(usize),
    Foot(usize),
}

impl BodyPart {
    pub fn name(self) -> &'static str {
        let sided = |side: usize, names: [&'static str; 2]| names[side.min(1)];
        match self {
            Self::Head => "head",
            Self::Neck => "neck",
            Self::Trunk => "trunk",
            Self::UpperArm(side) => sided(side, ["left upper arm", "right upper arm"]),
            Self::Forearm(side) => sided(side, ["left forearm", "right forearm"]),
            Self::Thigh(side) => sided(side, ["left thigh", "right thigh"]),
            Self::Shin(side) => sided(side, ["left shin", "right shin"]),
            Self::Foot(side) => sided(side, ["left foot", "right foot"]),
        }
    }
}

/// Everything of somebody but her hands, as pills out of the bones. It is for finding things that go through a body, and no skin.
///
/// Bones do not say how somebody is built, so every size follows from the lengths of her bones, as measured on scanned bodies, and is
/// rather too slim than too wide. Against the skin of five scanned bodies half of it lies 2 to 24 mm inside, and 5 % of it stands out by up
/// to 10 mm (`body_shape_lies_just_inside_real_skin` in `tests/handling.rs`). A bust, a belly, hair and clothes are not in it, which is up
/// to 9 cm on a trunk.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyShape {
    pills: Vec<(BodyPart, Pill)>,
    mouth: Place,
    center: Vec3,
    radius: f32,
}

/// Half of how wide and how high the opening between lips is that a thing may go into, in metres, and how deep it may.
const LIPS_WIDE: f32 = 0.024;
const LIPS_HIGH: f32 = 0.010;
pub const LIPS_DEEP: f32 = 0.012;

/// Sections of a trunk: how far up from the hips to the shoulders, and half of its width, half of its depth and how far its middle is
/// behind the spine, against half of the distance between both hips.
const TRUNK: [[f32; 4]; 4] = [[0.06, 1.76, 1.10, -0.09], [0.40, 1.30, 0.88, 0.02], [0.62, 1.37, 0.88, 0.05], [0.84, 1.44, 0.88, 0.04]];
/// The height of the bone of a head for which the sizes in [`BodyShape::of`] are written.
const STANDARD_HEAD: f32 = 1.59;

impl BodyShape {
    pub fn of(human: &Human, posed: &Posed, marks: Marks) -> Self {
        let still = |bone: u16| human.still.bone(bone).at;
        // A point of the body at rest, as it moves with a bone.
        let on = |bone: u16, at: Vec3| posed.bone(bone).at + human.turned(posed, bone) * (at - still(bone));
        let mut pills = Vec::with_capacity(48);

        let hips = [LEFT, RIGHT].map(|side| still(human.leg[side].root));
        let half = hips[0].distance(hips[1]) * 0.5;
        let low = (hips[0].z + hips[1].z) * 0.5;
        let high = (still(human.arm[LEFT].root).z + still(human.arm[RIGHT].root).z) * 0.5;
        let spine: Vec<u16> = std::iter::once(human.pelvis).chain(human.spine.iter().copied()).collect();
        // Where the spine is at a height at rest, and the bone that carries that height.
        let backbone = |z: f32| -> (u16, f32) {
            let next = spine.iter().position(|bone| still(*bone).z > z).unwrap_or(spine.len());
            let (below, above) = (spine[next.saturating_sub(1)], spine[next.min(spine.len() - 1)]);
            let span = still(above).z - still(below).z;
            let share = if span > 1e-4 { ((z - still(below).z) / span).clamp(0.0, 1.0) } else { 0.0 };
            (if share > 0.5 { above } else { below }, still(below).y + (still(above).y - still(below).y) * share)
        };
        for pair in TRUNK.windows(2) {
            let radius = pair[0][2].min(pair[1][2]) * half;
            for aside in [-1.0, 0.0, 1.0] {
                let [from, to] = [pair[0], pair[1]].map(|[up, wide, _, behind]| {
                    let z = low + (high - low) * up;
                    let (bone, y) = backbone(z);
                    on(bone, Vec3::new(aside * (wide * half - radius), y + behind * half, z))
                });
                pills.push((BodyPart::Trunk, Pill::new(from, to, radius)));
            }
        }

        let head = human.head();
        let scale = still(head).z / STANDARD_HEAD;
        let collar = on(human.chest(), Vec3::new(0.0, still(human.neck[0]).y, high - 0.01 * scale));
        for side in [LEFT, RIGHT] {
            pills.push((BodyPart::Trunk, Pill::new(collar, posed.bone(human.arm[side].root).at, 0.046 * scale)));
        }
        let neck = human.neck[0];
        pills.push((BodyPart::Neck, Pill::new(posed.bone(neck).at, posed.bone(head).at, 0.044 * scale)));

        let turned = human.turned(posed, head);
        let mouth = Place::new(posed.bone(head).at + turned * marks.mouth, turned);
        let skull = |at: [f32; 3]| posed.bone(head).at + turned * (Vec3::from(at) * scale);
        let face = |at: [f32; 3]| mouth.point(Vec3::from(at) * scale);
        pills.push((BodyPart::Head, Pill::new(skull([0.0, -0.022, 0.085]), skull([0.0, 0.010, 0.085]), 0.074 * scale)));
        // The jaw begins a little behind the lips, and the cheeks go up from there.
        pills.push((BodyPart::Head, Pill::new(face([-0.010, 0.046, 0.006]), face([0.010, 0.046, 0.006]), 0.039 * scale)));
        pills.push((BodyPart::Head, Pill::new(face([0.0, 0.060, 0.006]), skull([0.0, -0.040, 0.085]), 0.050 * scale)));
        pills.push((BodyPart::Head, Pill::new(face([0.0, 0.012, 0.056]), face([0.0, 0.0, 0.035]), 0.009 * scale)));

        for side in [LEFT, RIGHT] {
            let [shoulder, elbow, wrist] = human.arm[side].joints(posed);
            let (upper, fore) = (shoulder.distance(elbow), elbow.distance(wrist));
            pills.push((BodyPart::UpperArm(side), Pill::new(shoulder.lerp(elbow, 0.1), elbow, 0.120 * upper)));
            pills.push((BodyPart::Forearm(side), Pill::new(elbow, elbow.lerp(wrist, 0.45), 0.130 * fore)));
            pills.push((BodyPart::Forearm(side), Pill::new(elbow.lerp(wrist, 0.45), elbow.lerp(wrist, 0.92), 0.098 * fore)));

            let leg = human.leg[side];
            let rest = leg.joints(&human.still);
            let (thigh, shin) = (rest[0].distance(rest[1]), rest[1].distance(rest[2]));
            let along = |bone: u16, [from, to]: [Vec3; 2], share: f32, behind: f32| on(bone, from.lerp(to, share) + Vec3::Y * behind);
            let bones = [[rest[0], rest[1]], [rest[1], rest[2]]];
            let on_thigh = |share: f32, behind: f32| along(leg.root, bones[0], share, behind * thigh);
            let on_shin = |share: f32, behind: f32| along(leg.middle, bones[1], share, behind * shin);
            pills.push((BodyPart::Thigh(side), Pill::new(on_thigh(0.05, 0.0), on_thigh(0.5, -0.03), 0.178 * thigh)));
            pills.push((BodyPart::Thigh(side), Pill::new(on_thigh(0.5, -0.03), on_thigh(1.0, 0.0), 0.125 * thigh)));
            pills.push((BodyPart::Shin(side), Pill::new(on_shin(0.02, 0.01), on_shin(0.45, 0.05), 0.112 * shin)));
            pills.push((BodyPart::Shin(side), Pill::new(on_shin(0.45, 0.04), on_shin(0.95, 0.01), 0.078 * shin)));

            let ball = still(human.ball[side]);
            let foot = rest[2].with_z(0.0).distance(ball.with_z(0.0));
            let sole = 0.165 * foot;
            let toes = ball + (ball - rest[2]).with_z(0.0).normalize_or(crate::AHEAD) * 0.33 * foot;
            let heel = on(leg.end, rest[2].with_z(sole) + Vec3::Y * 0.12 * foot);
            let step = on(human.ball[side], ball.with_z(sole));
            pills.push((BodyPart::Foot(side), Pill::new(posed.bone(leg.end).at, heel, sole)));
            pills.push((BodyPart::Foot(side), Pill::new(heel, step, sole)));
            pills.push((BodyPart::Foot(side), Pill::new(posed.bone(leg.end).at, step, sole)));
            pills.push((BodyPart::Foot(side), Pill::new(step, on(human.ball[side], toes.with_z(sole * 0.8)), sole * 0.8)));
        }

        let (low, high) = pills.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), (_, it)| {
            (low.min(it.from.min(it.to) - it.radius), high.max(it.from.max(it.to) + it.radius))
        });
        Self { pills, mouth, center: (low + high) * 0.5, radius: low.distance(high) * 0.5 }
    }

    pub fn pills(&self) -> &[(BodyPart, Pill)] {
        &self.pills
    }

    /// Between her lips, on the axes of [`crate::prop::Mark::Mouth`].
    pub fn mouth(&self) -> Place {
        self.mouth
    }

    /// Bounding sphere `(center, radius)` around all of it.
    pub(crate) fn bounds(&self) -> (Vec3, f32) {
        (self.center, self.radius)
    }

    /// Metres that a hull goes into her head. What is between her lips may touch them and be [`LIPS_DEEP`] in there, and the rest of the same
    /// thing may still not go through a cheek or a nose.
    pub fn into_head(&self, hull: &Hull, place: &Place) -> f32 {
        let head = || self.pills.iter().filter(|it| it.0 == BodyPart::Head).map(|it| &it.1);
        let deepest = head().map(|pill| -between(pill, hull, place).meters).fold(0.0, f32::max);
        if deepest <= 0.0 {
            return 0.0;
        }
        let spots = spots_on(hull);
        let at_lips = |at: Vec3| {
            let at = self.mouth.turn.conjugate() * (at - self.mouth.at);
            (at.x.abs() <= LIPS_WIDE && at.z.abs() <= LIPS_HIGH).then_some(at.y)
        };
        let world: Vec<Vec3> = spots.into_iter().map(|at| place.point(at)).collect();
        if !world.iter().any(|at| at_lips(*at).is_some_and(|deep| deep > -0.002)) {
            return deepest;
        }
        let inside = |at: Vec3| {
            head().map(move |pill| {
                pill.radius - closest_point_on_segment(pill.from.as_dvec3(), pill.to.as_dvec3(), at.as_dvec3()).0.distance(at.as_dvec3()) as f32
            })
        };
        world.into_iter().map(|at| at_lips(at).map_or_else(|| inside(at).fold(0.0, f32::max), |deep| (deep - LIPS_DEEP).max(0.0))).fold(0.0, f32::max)
    }
}

/// Points all over a hull and on its own axes, no more than a few millimetres apart on something as small as fits between lips.
pub(crate) fn spots_on(hull: &Hull) -> Vec<Vec3> {
    const ALONG: usize = 48;
    const AROUND: usize = 12;
    let ring = |radius: f32, z: f32| {
        (0..AROUND).map(move |step| {
            let (sin, cos) = (step as f32 / AROUND as f32 * std::f32::consts::TAU).sin_cos();
            Vec3::new(radius * cos, radius * sin, z)
        })
    };
    let share = |step: usize| step as f32 / ALONG as f32 * 2.0 - 1.0;
    match hull {
        Hull::Round(radius, half) => {
            let caps = [-*half, *half].into_iter().flat_map(|z| ring(radius * 0.5, z).chain([Vec3::Z * z]));
            (0..=ALONG).flat_map(|step| ring(*radius, half * share(step))).chain(caps).collect()
        }
        Hull::Pill(radius, half) => {
            let caps = [-1.0f32, 1.0].into_iter().flat_map(|end| {
                let cap = |up: f32| ring(radius * (1.0 - up * up).sqrt(), end * (half + radius * up));
                cap(0.5).chain(cap(0.85)).chain([Vec3::Z * end * (half + radius)])
            });
            (0..=ALONG).flat_map(|step| ring(*radius, half * share(step))).chain(caps).collect()
        }
        Hull::Ball(radius) => (0..=ALONG)
            .flat_map(|step| {
                let up = share(step);
                ring(radius * (1.0 - up * up).max(0.0).sqrt(), radius * up)
            })
            .collect(),
        Hull::Box(half) => (0..=ALONG)
            .flat_map(|a| (0..=ALONG).map(move |b| (share(a), share(b))))
            .flat_map(|(a, b)| [-1.0f32, 1.0].map(|c| [Vec3::new(a, b, c), Vec3::new(b, c, a), Vec3::new(c, a, b)]))
            .flatten()
            .map(|at| at * *half)
            .collect(),
        Hull::Tight(points) => {
            let middle = points.iter().sum::<Vec3>() / points.len().max(1) as f32;
            let steps = |from: Vec3, to: Vec3| (0..=8).map(move |step| from.lerp(to, step as f32 / 8.0));
            points.iter().enumerate().flat_map(|(index, from)| points[index..].iter().flat_map(move |to| steps(*from, *to))).chain([middle]).collect()
        }
    }
}

/// The lowest point of a hull in the world.
pub(crate) fn lowest(hull: &Hull, place: &Place) -> Vec3 {
    support_hull_world(hull, place, DVec3::NEG_Z).as_vec3()
}

/// How far two fingers of a hand go into each other, or a finger into the palm it hangs on, in metres, with their names. Neighbours that
/// touch at the root of their fingers do so in every hand, so only what is more than at rest counts there.
pub fn crossed(hand: &HandShape, still: &HandShape) -> Option<(f32, Finger, Option<Finger>)> {
    let mut worst: Option<(f32, Finger, Option<Finger>)> = None;
    let mut take = |deep: f32, one: Finger, other: Option<Finger>| {
        if deep > 0.0 && worst.is_none_or(|it| deep > it.0) {
            worst = Some((deep, one, other));
        }
    };
    let deep = |a: &Pill, b: &Pill, still_a: &Pill, still_b: &Pill| -pills(a, b) - (-pills(still_a, still_b)).max(0.0);
    for (index, one) in Finger::ALL.into_iter().enumerate() {
        for other in Finger::ALL.into_iter().skip(index + 1) {
            for (a, still_a) in hand.finger(one).iter().zip(still.finger(one)) {
                for (b, still_b) in hand.finger(other).iter().zip(still.finger(other)) {
                    take(deep(a, b, still_a, still_b), one, Some(other));
                }
            }
        }
        // The first bone of a finger comes out of the palm, and that of the thumb is part of it.
        for (a, still_a) in hand.finger(one).iter().zip(still.finger(one)).skip(1) {
            let bones = hand.palm().len().min(4);
            for (b, still_b) in hand.palm()[..bones].iter().zip(&still.palm()[..bones]) {
                take(deep(a, b, still_a, still_b), one, None);
            }
        }
    }
    worst
}

/// Signed distance between two pills, in metres (negative when overlapping).
pub fn pills(a: &Pill, b: &Pill) -> f32 {
    let (_, _, dist) = segment_segment_closest(a.from.as_dvec3(), a.to.as_dvec3(), b.from.as_dvec3(), b.to.as_dvec3());
    dist as f32 - (a.radius + b.radius)
}

fn is_uniform(scale: Vec3) -> bool {
    (scale.x - scale.y).abs() <= 1e-5 * scale.x.max(1.0) && (scale.y - scale.z).abs() <= 1e-5 * scale.x.max(1.0) && scale.x > 1e-9
}

/// Metres between a pill and a hull that stands at `place`, and the point and way out of the hull where that is.
pub fn between(pill: &Pill, hull: &Hull, place: &Place) -> Gap {
    let scale = place.scale.abs();
    let uniform = is_uniform(scale);
    let inv_turn = place.turn.conjugate();

    if !uniform {
        // Non-uniform scale: scale Box / Tight geometry directly in unscaled local space;
        // for round shapes use average scale as best approximation.
        let p0 = inv_turn * (pill.from - place.at);
        let p1 = inv_turn * (pill.to - place.at);
        let local_gap = match hull {
            Hull::Box(half) => pill_vs_box(p0, p1, pill.radius, *half * scale),
            Hull::Tight(pts) => {
                let scaled: Vec<Vec3> = pts.iter().map(|&pt| pt * scale).collect();
                pill_vs_tight(p0, p1, pill.radius, &scaled)
            }
            Hull::Ball(r) => {
                let s = (scale.x + scale.y + scale.z) / 3.0;
                pill_vs_ball(p0, p1, pill.radius, r * s)
            }
            Hull::Pill(r, h) => {
                let sr = (scale.x + scale.y) * 0.5;
                pill_vs_pill(p0, p1, pill.radius, r * sr, h * scale.z)
            }
            Hull::Round(r, h) => {
                let sr = (scale.x + scale.y) * 0.5;
                pill_vs_round(p0, p1, pill.radius, r * sr, h * scale.z)
            }
        };
        return Gap { meters: local_gap.meters, on: place.at + place.turn * local_gap.on, out: (place.turn * local_gap.out).normalize_or(Vec3::Z) };
    }

    let u = scale.x;
    let inv_u = 1.0 / u;
    let p0 = (inv_turn * (pill.from - place.at)) * inv_u;
    let p1 = (inv_turn * (pill.to - place.at)) * inv_u;
    let r = pill.radius * inv_u;

    let local = match hull {
        Hull::Ball(radius) => pill_vs_ball(p0, p1, r, *radius),
        Hull::Pill(radius, half) => pill_vs_pill(p0, p1, r, *radius, *half),
        Hull::Box(half) => pill_vs_box(p0, p1, r, *half),
        Hull::Round(radius, half) => pill_vs_round(p0, p1, r, *radius, *half),
        Hull::Tight(points) => pill_vs_tight(p0, p1, r, points),
    };

    Gap { meters: local.meters * u, on: place.at + place.turn * (local.on * u), out: (place.turn * local.out).normalize_or(Vec3::Z) }
}

/// Metres of room that a hand has to a prop in some pose, for all its solids and the parts on their joints.
/// `but` leaves out the fingers that are meant to touch it.
pub fn room(hand: &HandShape, prop: &Prop, pose: &PropPose, but: Fingers) -> f32 {
    let mut best = f32::INFINITY;
    for_each_prop_hull(prop, pose, |hull, place| {
        for p in hand.palm() {
            best = best.min(between(p, hull, &place).meters);
        }
        for finger in Finger::ALL {
            if !but.has(finger) {
                for p in hand.finger(finger) {
                    best = best.min(between(p, hull, &place).meters);
                }
            }
        }
    });
    best
}

/// Metres of room between two hands, also of two people.
pub fn hands(a: &HandShape, b: &HandShape) -> f32 {
    let mut best = f32::INFINITY;
    for pa in a.all_pills() {
        for pb in b.all_pills() {
            best = best.min(pills(pa, pb));
        }
    }
    best
}

/// Every hull of something limp, where it is in the world. A hull has the middle of its piece as its zero, and a piece has the axes of the
/// whole prop. Nothing for something stiff, or when nobody says where its pieces are.
pub(crate) fn limp_hulls<'a, 'b>(prop: &'a Prop, pose: &'b PropPose) -> Option<impl Iterator<Item = (&'a Hull, Place)> + use<'a, 'b>> {
    let known = prop.is_limp() && pose.pieces.len() == prop.pieces().len();
    known.then(|| prop.pieces().iter().zip(&pose.pieces).map(|(piece, place)| (&piece.hull, Place { at: place.point(piece.middle), ..*place })))
}

/// Iterates over every active `(hull, world_place)` of a prop (its live pieces when limp and populated, else its solids).
pub(crate) fn for_each_prop_hull(prop: &Prop, pose: &PropPose, mut visit: impl FnMut(&Hull, Place)) {
    if let Some(hulls) = limp_hulls(prop, pose) {
        hulls.for_each(|(hull, place)| visit(hull, place));
    } else {
        for (solid, part) in prop.solids() {
            let carrier = pose.part(prop, *part);
            let place = Place::new(solid.at, solid.turn).within(&carrier);
            visit(&solid.hull, place);
        }
    }
}

/// Bounding sphere `(center, radius)` of a hull standing at `place`.
pub(crate) fn hull_bounds(hull: &Hull, place: &Place) -> (Vec3, f32) {
    let half = hull.half() * place.scale.abs();
    let radius = match hull {
        Hull::Ball(_) => half.max_element(),
        _ => half.length(),
    };
    (place.at, radius)
}

/// Bounding sphere `(center, radius)` enclosing an entire posed prop.
pub(crate) fn prop_bounds(prop: &Prop, pose: &PropPose) -> (Vec3, f32) {
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for_each_prop_hull(prop, pose, |hull, place| {
        let (c, r) = hull_bounds(hull, &place);
        let rv = Vec3::splat(r);
        min_p = min_p.min(c - rv);
        max_p = max_p.max(c + rv);
    });
    if !min_p.is_finite() {
        return (pose.place.at, 0.0);
    }
    let center = (min_p + max_p) * 0.5;
    let radius = center.distance(max_p);
    (center, radius)
}

/// Signed distance between two hulls in the world, returning the point and outward normal on `b`.
pub(crate) fn hulls(a: &Hull, at_a: &Place, b: &Hull, at_b: &Place) -> Gap {
    // Fast exact dispatch when `a` is a Ball or Pill.
    if let Some(pill_a) = hull_as_pill(a, at_a) {
        return between(&pill_a, b, at_b);
    }
    if let Some(pill_b) = hull_as_pill(b, at_b) {
        let g = between(&pill_b, a, at_a);
        // Flip normal so `out` points out of `b` towards `a`.
        let on_b = g.on + g.out * g.meters;
        return Gap { meters: g.meters, on: on_b, out: -g.out };
    }
    gjk_epa_general(|d| support_hull_world(a, at_a, d), |d| support_hull_world(b, at_b, d), (at_a.at - at_b.at).as_dvec3())
}

fn hull_as_pill(hull: &Hull, place: &Place) -> Option<Pill> {
    let s = place.scale.abs();
    if !is_uniform(s) {
        return None;
    }
    let u = s.x;
    match hull {
        Hull::Ball(r) => Some(Pill::new(place.at, place.at, r * u)),
        Hull::Pill(r, h) => {
            let axis = place.turn * Vec3::Z * (h * u);
            Some(Pill::new(place.at - axis, place.at + axis, r * u))
        }
        _ => None,
    }
}

/// Exact ray-hull intersection interval `[s_enter, s_exit]` for `origin + s * dir` against `hull` at `place`.
/// Returns `None` if the infinite line misses the hull.
pub(crate) fn ray_hull(origin: Vec3, dir: Vec3, hull: &Hull, place: &Place) -> Option<[f32; 2]> {
    let scale = place.scale.abs();
    let inv_turn = place.turn.conjugate();
    let uniform = is_uniform(scale);

    if !uniform {
        let o = (inv_turn * (origin - place.at)).as_dvec3();
        let d = (inv_turn * dir).as_dvec3();
        let d_len = d.length();
        if d_len <= 1e-12 {
            return None;
        }
        let d_unit = d / d_len;
        let hit = match hull {
            Hull::Box(half) => ray_box(o, d_unit, (*half * scale).as_dvec3()),
            Hull::Tight(pts) => {
                let scaled: Vec<Vec3> = pts.iter().map(|&pt| pt * scale).collect();
                ray_tight(o, d_unit, &scaled)
            }
            Hull::Ball(r) => ray_ball(o, d_unit, DVec3::ZERO, f64::from(*r * (scale.x + scale.y + scale.z) / 3.0)),
            Hull::Round(r, h) => ray_round(o, d_unit, f64::from(*r * (scale.x + scale.y) * 0.5), f64::from(*h * scale.z)),
            Hull::Pill(r, h) => ray_pill(o, d_unit, f64::from(*r * (scale.x + scale.y) * 0.5), f64::from(*h * scale.z)),
        }?;
        return Some([(hit[0] / d_len) as f32, (hit[1] / d_len) as f32]);
    }

    let u = f64::from(scale.x);
    let o = (inv_turn * (origin - place.at)).as_dvec3() / u;
    let d = (inv_turn * dir).as_dvec3();
    let d_len = d.length();
    if d_len <= 1e-12 {
        return None;
    }
    let d_unit = d / d_len;
    let hit = match hull {
        Hull::Ball(r) => ray_ball(o, d_unit, DVec3::ZERO, f64::from(*r)),
        Hull::Box(half) => ray_box(o, d_unit, half.as_dvec3()),
        Hull::Round(r, h) => ray_round(o, d_unit, f64::from(*r), f64::from(*h)),
        Hull::Pill(r, h) => ray_pill(o, d_unit, f64::from(*r), f64::from(*h)),
        Hull::Tight(pts) => ray_tight(o, d_unit, pts),
    }?;
    let scale_s = u / d_len;
    Some([(hit[0] * scale_s) as f32, (hit[1] * scale_s) as f32])
}

fn any_perp(v: DVec3) -> DVec3 {
    let ref_v = if v.x.abs() < 0.8 { DVec3::X } else { DVec3::Y };
    v.cross(ref_v).normalize_or(DVec3::Z)
}

fn closest_point_on_segment(a: DVec3, b: DVec3, p: DVec3) -> (DVec3, f64) {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= 1e-24 {
        return (a, 0.0);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    (a + ab * t, t)
}

/// Exact closest points `(pa, pb, distance)` between two 3D segments `[a0, a1]` and `[b0, b1]`.
fn segment_segment_closest(a0: DVec3, a1: DVec3, b0: DVec3, b1: DVec3) -> (DVec3, DVec3, f64) {
    let d1 = a1 - a0;
    let d2 = b1 - b0;
    let r = a0 - b0;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    let eps = 1e-24;

    let (s, t) = if a <= eps && e <= eps {
        (0.0, 0.0)
    } else if a <= eps {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= eps {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom > 1e-18 * a * e { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    let pa = a0 + d1 * s;
    let pb = b0 + d2 * t;
    (pa, pb, pa.distance(pb))
}

fn pill_vs_ball(p0: Vec3, p1: Vec3, r: f32, ball_r: f32) -> Gap {
    let (a, b) = (p0.as_dvec3(), p1.as_dvec3());
    let (q, _) = closest_point_on_segment(a, b, DVec3::ZERO);
    let dist = q.length();
    let out = if dist > 1e-12 {
        q / dist
    } else {
        let ab = b - a;
        if ab.length_squared() > 1e-24 { any_perp(ab) } else { DVec3::Z }
    };
    let on = out * f64::from(ball_r);
    Gap { meters: (dist - f64::from(ball_r) - f64::from(r)) as f32, on: on.as_vec3(), out: out.as_vec3() }
}

fn pill_vs_pill(p0: Vec3, p1: Vec3, r: f32, hull_r: f32, half: f32) -> Gap {
    let (a0, a1) = (p0.as_dvec3(), p1.as_dvec3());
    let b0 = DVec3::new(0.0, 0.0, -f64::from(half));
    let b1 = DVec3::new(0.0, 0.0, f64::from(half));
    let (pa, pb, dist) = segment_segment_closest(a0, a1, b0, b1);
    let out = if dist > 1e-12 {
        (pa - pb) / dist
    } else {
        let da = a1 - a0;
        let perp = da.cross(DVec3::Z);
        if perp.length_squared() > 1e-18 {
            let n = perp.normalize();
            let mid = (a0 + a1) * 0.5 - pb;
            if mid.dot(n) < 0.0 { -n } else { n }
        } else {
            DVec3::X
        }
    };
    let on = pb + out * f64::from(hull_r);
    Gap { meters: (dist - f64::from(hull_r) - f64::from(r)) as f32, on: on.as_vec3(), out: out.as_vec3() }
}

fn pill_vs_box(p0: Vec3, p1: Vec3, r: f32, half: Vec3) -> Gap {
    let a = p0.as_dvec3();
    let b = p1.as_dvec3();
    let d = b - a;
    let h = half.as_dvec3();

    // Collect all breakpoints in [0, 1] where p(t) crosses ±h along any axis.
    let mut cuts = [0.0f64; 8];
    let mut n_cuts = 2usize;
    cuts[0] = 0.0;
    cuts[1] = 1.0;
    for axis in 0..3 {
        let da = d[axis];
        if da.abs() > 1e-15 {
            for sign in [-1.0, 1.0] {
                let t = (sign * h[axis] - a[axis]) / da;
                if t > 0.0 && t < 1.0 {
                    cuts[n_cuts] = t;
                    n_cuts += 1;
                }
            }
        }
    }
    cuts[..n_cuts].sort_by(f64::total_cmp);

    // Evaluate exact quadratic minimum on every sub-interval.
    let mut best_d2 = f64::INFINITY;
    let mut best_t = 0.0f64;
    let eval_d2 = |t: f64| -> f64 {
        let p = a + d * t;
        let q = p.clamp(-h, h);
        p.distance_squared(q)
    };

    for i in 0..n_cuts - 1 {
        let t0 = cuts[i];
        let t1 = cuts[i + 1];
        if t1 - t0 <= 1e-15 {
            continue;
        }
        let mid = a + d * (0.5 * (t0 + t1));
        let mut qa = 0.0f64;
        let mut qb = 0.0f64;
        for axis in 0..3 {
            if mid[axis] > h[axis] {
                let c = a[axis] - h[axis];
                qa += d[axis] * d[axis];
                qb += c * d[axis];
            } else if mid[axis] < -h[axis] {
                let c = a[axis] + h[axis];
                qa += d[axis] * d[axis];
                qb += c * d[axis];
            }
        }
        let t_star = if qa > 1e-24 { (-qb / qa).clamp(t0, t1) } else { t0 };
        for cand in [t0, t_star, t1] {
            let d2 = eval_d2(cand);
            if d2 < best_d2 {
                best_d2 = d2;
                best_t = cand;
            }
        }
    }
    // Also check t = 0 if degenerate segment (n_cuts == 2 and t0 == t1 never happens since t0=0, t1=1).
    let d2_0 = eval_d2(0.0);
    if d2_0 < best_d2 {
        best_d2 = d2_0;
        best_t = 0.0;
    }

    if best_d2 > 1e-22 {
        let p = a + d * best_t;
        let on = p.clamp(-h, h);
        let dist = best_d2.sqrt();
        let out = (p - on) / dist;
        return Gap { meters: (dist - f64::from(r)) as f32, on: on.as_vec3(), out: out.as_vec3() };
    }

    // Segment intersects the box: exact 12-axis SAT gives true minimum translation distance (MTD),
    // consistent with Hull::Tight of the 8 corners.
    let mut axes = [DVec3::ZERO; 12];
    let mut n_axes = 6usize;
    axes[0] = DVec3::X;
    axes[1] = DVec3::NEG_X;
    axes[2] = DVec3::Y;
    axes[3] = DVec3::NEG_Y;
    axes[4] = DVec3::Z;
    axes[5] = DVec3::NEG_Z;
    if d.length_squared() > 1e-24 {
        for edge in [DVec3::X, DVec3::Y, DVec3::Z] {
            let c = d.cross(edge);
            let len = c.length();
            if len > 1e-12 {
                let n = c / len;
                axes[n_axes] = n;
                axes[n_axes + 1] = -n;
                n_axes += 2;
            }
        }
    }

    let mut best_depth = f64::INFINITY;
    let mut best_n = DVec3::Z;
    for &n in &axes[..n_axes] {
        let h_box = h.x * n.x.abs() + h.y * n.y.abs() + h.z * n.z.abs();
        let s_min = a.dot(n).min(b.dot(n));
        let depth = h_box - s_min;
        if depth < best_depth {
            best_depth = depth;
            best_n = n;
        }
    }

    // Witness point on the box boundary supporting `best_n`.
    let deepest_pt = if a.dot(best_n) <= b.dot(best_n) { a } else { b };
    let on = DVec3::new(
        if best_n.x.abs() > 1e-9 { h.x * best_n.x.signum() } else { deepest_pt.x.clamp(-h.x, h.x) },
        if best_n.y.abs() > 1e-9 { h.y * best_n.y.signum() } else { deepest_pt.y.clamp(-h.y, h.y) },
        if best_n.z.abs() > 1e-9 { h.z * best_n.z.signum() } else { deepest_pt.z.clamp(-h.z, h.z) },
    );

    Gap { meters: -(best_depth + f64::from(r)) as f32, on: on.as_vec3(), out: best_n.as_vec3() }
}

fn pill_vs_round(p0: Vec3, p1: Vec3, r: f32, cyl_r: f32, half: f32) -> Gap {
    let a = p0.as_dvec3();
    let b = p1.as_dvec3();
    let d = b - a;
    let cr = f64::from(cyl_r);
    let ch = f64::from(half);

    // Partition [0, 1] by crossings of z = ±ch and x^2 + y^2 = cr^2 (at most 6 breakpoints -> 5 intervals).
    let mut cuts = [0.0f64; 6];
    let mut n_cuts = 2usize;
    cuts[0] = 0.0;
    cuts[1] = 1.0;

    if d.z.abs() > 1e-15 {
        for sign in [-1.0, 1.0] {
            let t = (sign * ch - a.z) / d.z;
            if t > 0.0 && t < 1.0 {
                cuts[n_cuts] = t;
                n_cuts += 1;
            }
        }
    }
    let qa = d.x * d.x + d.y * d.y;
    let qb = a.x * d.x + a.y * d.y;
    let qc = a.x * a.x + a.y * a.y - cr * cr;
    if qa > 1e-24 {
        let disc = qb * qb - qa * qc;
        if disc > 0.0 {
            let sd = disc.sqrt();
            for t in [(-qb - sd) / qa, (-qb + sd) / qa] {
                if t > 0.0 && t < 1.0 {
                    cuts[n_cuts] = t;
                    n_cuts += 1;
                }
            }
        }
    }
    cuts[..n_cuts].sort_by(f64::total_cmp);

    let cyl_dist2 = |t: f64| -> f64 {
        let p = a + d * t;
        let rho = p.x.hypot(p.y);
        let dr = (rho - cr).max(0.0);
        let dz = (p.z.abs() - ch).max(0.0);
        dr * dr + dz * dz
    };

    let mut best_d2 = f64::INFINITY;
    let mut best_t = 0.0f64;

    for i in 0..n_cuts - 1 {
        let t0 = cuts[i];
        let t1 = cuts[i + 1];
        if t1 - t0 <= 1e-15 {
            continue;
        }
        let mid_t = 0.5 * (t0 + t1);
        let mid = a + d * mid_t;
        let outside_r = mid.x.hypot(mid.y) > cr;
        let outside_z = mid.z.abs() > ch;

        let t_star = if !outside_r && !outside_z {
            mid_t
        } else if !outside_r && outside_z {
            t0
        } else if outside_r && !outside_z {
            if qa > 1e-24 { (-qb / qa).clamp(t0, t1) } else { t0 }
        } else {
            // Strictly convex 1D function: (rho(t) - cr)^2 + (s_z * z(t) - ch)^2.
            let sz = mid.z.signum();
            let deriv = |t: f64| -> f64 {
                let p = a + d * t;
                let rho = p.x.hypot(p.y).max(1e-15);
                let dr = rho - cr;
                let u = sz * p.z - ch;
                2.0 * dr * (p.x * d.x + p.y * d.y) / rho + 2.0 * u * (sz * d.z)
            };
            let g0 = deriv(t0);
            let g1 = deriv(t1);
            if g0 >= 0.0 {
                t0
            } else if g1 <= 0.0 {
                t1
            } else {
                // Safeguarded Newton-bisection converges to machine precision in ~6-10 steps.
                let (mut lo, mut hi) = (t0, t1);
                let mut x = 0.5 * (lo + hi);
                for _ in 0..32 {
                    let p = a + d * x;
                    let rho = p.x.hypot(p.y).max(1e-15);
                    let dot = p.x * d.x + p.y * d.y;
                    let dr = rho - cr;
                    let u = sz * p.z - ch;
                    let f1 = 2.0 * (dr * dot / rho + u * sz * d.z);
                    if f1.abs() < 1e-15 || (hi - lo) < 1e-14 {
                        break;
                    }
                    if f1 < 0.0 {
                        lo = x;
                    } else {
                        hi = x;
                    }
                    let cross = p.x * d.y - p.y * d.x;
                    let d2rho = (cross * cross) / (rho * rho * rho);
                    let f2 = 2.0 * ((dot * dot) / (rho * rho) + dr * d2rho + d.z * d.z);
                    let next = if f2 > 1e-18 { x - f1 / f2 } else { 0.5 * (lo + hi) };
                    x = if next > lo && next < hi { next } else { 0.5 * (lo + hi) };
                }
                x
            }
        };

        for cand in [t0, t_star, t1] {
            let d2 = cyl_dist2(cand);
            if d2 < best_d2 {
                best_d2 = d2;
                best_t = cand;
            }
        }
    }

    if best_d2 > 1e-22 {
        let p = a + d * best_t;
        let rho = p.x.hypot(p.y);
        let (ox, oy) = if rho > cr && rho > 1e-15 { (p.x * (cr / rho), p.y * (cr / rho)) } else { (p.x, p.y) };
        let on = DVec3::new(ox, oy, p.z.clamp(-ch, ch));
        let dist = best_d2.sqrt();
        let out = (p - on) / dist;
        return Gap { meters: (dist - f64::from(r)) as f32, on: on.as_vec3(), out: out.as_vec3() };
    }

    // Segment intersects cylinder: exact global minimum of support depth(n) over the unit sphere.
    // depth(n) = cr * n_xy + ch * |n_z| - m·n + |v·n| (then + pill radius r).
    let m = (a + b) * 0.5;
    let v = (b - a) * 0.5;
    let depth_of = |n: DVec3| -> f64 { cr * n.x.hypot(n.y) + ch * n.z.abs() - m.dot(n) + v.dot(n).abs() };

    let mut best_depth = f64::INFINITY;
    let mut best_n = DVec3::Z;
    let mut consider = |n: DVec3| {
        let len = n.length();
        if len > 1e-12 {
            let u = n / len;
            let dep = depth_of(u);
            if dep < best_depth {
                best_depth = dep;
                best_n = u;
            }
        }
    };

    // 1. Top and bottom caps.
    consider(DVec3::Z);
    consider(DVec3::NEG_Z);

    // 2. Equatorial candidates (n_z = 0): aligned with a_xy, b_xy, and perpendicular to v_xy.
    consider(DVec3::new(a.x, a.y, 0.0));
    consider(DVec3::new(-a.x, -a.y, 0.0));
    consider(DVec3::new(b.x, b.y, 0.0));
    consider(DVec3::new(-b.x, -b.y, 0.0));
    consider(DVec3::new(-v.y, v.x, 0.0));
    consider(DVec3::new(v.y, -v.x, 0.0));
    consider(DVec3::X);

    // 3. Rim circle v·n = 0 (when v is not purely vertical or zero).
    let v_len = v.length();
    if v_len > 1e-12 {
        let v_hat = v / v_len;
        let v_xy = v_hat.x.hypot(v_hat.y);
        if v_xy > 1e-10 {
            let u1 = DVec3::new(-v_hat.y / v_xy, v_hat.x / v_xy, 0.0);
            let mut u2 = v_hat.cross(u1).normalize();
            if u2.z < 0.0 {
                u2 = -u2;
            }
            // Refine over both smooth half-circles (0, pi) and (pi, 2*pi).
            let eval_phi = |phi: f64| -> (f64, DVec3) {
                let n = u1 * phi.cos() + u2 * phi.sin();
                (depth_of(n), n)
            };
            const SAMPLES: usize = 24;
            for half_idx in 0..2 {
                let start = half_idx as f64 * std::f64::consts::PI;
                let end = start + std::f64::consts::PI;
                let step = std::f64::consts::PI / SAMPLES as f64;
                let mut vals = [(0.0f64, 0.0f64); SAMPLES + 1];
                for k in 0..=SAMPLES {
                    let phi = start + step * k as f64;
                    vals[k] = (phi, eval_phi(phi).0);
                }
                for k in 1..SAMPLES {
                    if vals[k].1 <= vals[k - 1].1 && vals[k].1 <= vals[k + 1].1 {
                        let phi = golden_minimize(vals[k - 1].0.max(start), vals[k + 1].0.min(end), |p| eval_phi(p).0);
                        let (dep, n) = eval_phi(phi);
                        if dep < best_depth {
                            best_depth = dep;
                            best_n = n;
                        }
                    }
                }
            }
        }
    }

    // Witness point on the cylinder surface supporting `best_n`.
    let deepest_pt = if a.dot(best_n) <= b.dot(best_n) { a } else { b };
    let n_xy = best_n.x.hypot(best_n.y);
    let on = if n_xy <= 1e-9 {
        // Cap normal.
        let rho = deepest_pt.x.hypot(deepest_pt.y);
        let (ox, oy) = if rho > cr && rho > 1e-15 { (deepest_pt.x * (cr / rho), deepest_pt.y * (cr / rho)) } else { (deepest_pt.x, deepest_pt.y) };
        DVec3::new(ox, oy, ch * best_n.z.signum())
    } else if best_n.z.abs() <= 1e-9 {
        // Wall normal.
        DVec3::new(cr * best_n.x / n_xy, cr * best_n.y / n_xy, deepest_pt.z.clamp(-ch, ch))
    } else {
        // Rim normal.
        DVec3::new(cr * best_n.x / n_xy, cr * best_n.y / n_xy, ch * best_n.z.signum())
    };

    Gap { meters: -(best_depth + f64::from(r)) as f32, on: on.as_vec3(), out: best_n.as_vec3() }
}

fn golden_minimize(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> f64) -> f64 {
    const INV_PHI: f64 = 0.6180339887498949;
    let mut x1 = hi - INV_PHI * (hi - lo);
    let mut x2 = lo + INV_PHI * (hi - lo);
    let mut f1 = f(x1);
    let mut f2 = f(x2);
    for _ in 0..48 {
        if (hi - lo) < 1e-13 {
            break;
        }
        if f1 < f2 {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = hi - INV_PHI * (hi - lo);
            f1 = f(x1);
        } else {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + INV_PHI * (hi - lo);
            f2 = f(x2);
        }
    }
    0.5 * (lo + hi)
}

#[derive(Clone, Copy, Debug)]
struct SupportPt {
    /// Point on A minus point on B.
    w: DVec3,
    b: DVec3,
}

fn support_points(points: &[Vec3], dir: DVec3) -> DVec3 {
    let mut best = points[0].as_dvec3();
    let mut best_dot = best.dot(dir);
    for &p in &points[1..] {
        let dp = p.as_dvec3();
        let dot = dp.dot(dir);
        if dot > best_dot {
            best_dot = dot;
            best = dp;
        }
    }
    best
}

fn support_hull_local(hull: &Hull, dir: DVec3) -> DVec3 {
    let d = if dir.length_squared() > 1e-24 { dir.normalize() } else { DVec3::X };
    match hull {
        Hull::Ball(r) => d * f64::from(*r),
        Hull::Pill(r, h) => DVec3::new(0.0, 0.0, f64::from(*h) * if d.z >= 0.0 { 1.0 } else { -1.0 }) + d * f64::from(*r),
        Hull::Round(r, h) => {
            let xy = d.x.hypot(d.y);
            let (rx, ry) = if xy > 1e-12 { (d.x / xy * f64::from(*r), d.y / xy * f64::from(*r)) } else { (0.0, 0.0) };
            DVec3::new(rx, ry, f64::from(*h) * if d.z >= 0.0 { 1.0 } else { -1.0 })
        }
        Hull::Box(half) => DVec3::new(
            f64::from(half.x) * if d.x >= 0.0 { 1.0 } else { -1.0 },
            f64::from(half.y) * if d.y >= 0.0 { 1.0 } else { -1.0 },
            f64::from(half.z) * if d.z >= 0.0 { 1.0 } else { -1.0 },
        ),
        Hull::Tight(pts) => support_points(pts, d),
    }
}

fn support_hull_world(hull: &Hull, place: &Place, dir_world: DVec3) -> DVec3 {
    let q = place.turn.as_dquat();
    let s = place.scale.as_dvec3();
    let local_dir = (q.conjugate() * dir_world) * s;
    let local_pt = support_hull_local(hull, local_dir);
    place.at.as_dvec3() + q * (local_pt * s)
}

fn pill_vs_tight(p0: Vec3, p1: Vec3, r: f32, points: &[Vec3]) -> Gap {
    if points.is_empty() {
        return Gap { meters: f32::INFINITY, on: Vec3::ZERO, out: Vec3::Z };
    }
    let a0 = p0.as_dvec3();
    let a1 = p1.as_dvec3();
    let centroid = points.iter().fold(DVec3::ZERO, |acc, p| acc + p.as_dvec3()) / points.len() as f64;
    let seg_mid = (a0 + a1) * 0.5;

    let mut g = gjk_epa_general(|dir| if dir.dot(a1 - a0) >= 0.0 { a1 } else { a0 }, |dir| support_points(points, dir), seg_mid - centroid);
    g.meters -= r;
    g
}

fn gjk_epa_general(sup_a: impl Fn(DVec3) -> DVec3, sup_b: impl Fn(DVec3) -> DVec3, init_dir: DVec3) -> Gap {
    let support = |dir: DVec3| -> SupportPt {
        let d = if dir.length_squared() > 1e-24 { dir } else { DVec3::X };
        let a = sup_a(d);
        let b = sup_b(-d);
        SupportPt { w: a - b, b }
    };

    let d0 = if init_dir.length_squared() > 1e-18 { init_dir } else { DVec3::X };
    let mut simplex = [support(d0); 4];
    let mut len = 1usize;

    for _ in 0..64 {
        let (v, new_len, lambdas, keep) = closest_simplex_to_origin(&simplex, len);
        let mut compacted = [simplex[0]; 4];
        for i in 0..new_len {
            compacted[i] = simplex[keep[i]];
        }
        simplex = compacted;
        len = new_len;

        let dist2 = v.length_squared();
        if dist2 < 1e-20 {
            return epa(&simplex, len, &support);
        }

        let w = support(-v);
        let dist = dist2.sqrt();
        // Rigorous optimality gap: dist - (v / dist) · w <= 1e-8 m (0.00001 mm).
        let gap = dist - v.dot(w.w) / dist;
        // A corner that is there already would go round and round.
        if gap <= 1e-8 || len == 4 || simplex[..len].iter().any(|s| s.w.distance_squared(w.w) < 1e-24) {
            let mut on = DVec3::ZERO;
            for i in 0..len {
                on += simplex[i].b * lambdas[i];
            }
            return Gap { meters: dist as f32, on: on.as_vec3(), out: (v / dist).as_vec3() };
        }

        simplex[len] = w;
        len += 1;
    }

    let (v, new_len, new_lambdas, keep) = closest_simplex_to_origin(&simplex, len);
    let dist = v.length();
    if dist < 1e-10 {
        return epa(&simplex, len, &support);
    }
    let mut on = DVec3::ZERO;
    for i in 0..new_len {
        on += simplex[keep[i]].b * new_lambdas[i];
    }
    Gap { meters: dist as f32, on: on.as_vec3(), out: (v / dist).as_vec3() }
}

/// Closest point to origin on a 1-, 2-, 3- or 4-vertex simplex, returning `(v, active_len, lambdas, active_indices)`.
fn closest_simplex_to_origin(s: &[SupportPt; 4], len: usize) -> (DVec3, usize, [f64; 4], [usize; 4]) {
    match len {
        1 => (s[0].w, 1, [1.0, 0.0, 0.0, 0.0], [0, 0, 0, 0]),
        2 => closest_edge_to_origin(s[0].w, s[1].w, 0, 1),
        3 => closest_triangle_to_origin(s[0].w, s[1].w, s[2].w, 0, 1, 2),
        _ => closest_tetrahedron_to_origin(s[0].w, s[1].w, s[2].w, s[3].w),
    }
}

fn closest_edge_to_origin(a: DVec3, b: DVec3, ia: usize, ib: usize) -> (DVec3, usize, [f64; 4], [usize; 4]) {
    let ab = b - a;
    let ab2 = ab.length_squared();
    if ab2 <= 1e-24 {
        return (a, 1, [1.0, 0.0, 0.0, 0.0], [ia, 0, 0, 0]);
    }
    let t = (-a.dot(ab)) / ab2;
    if t <= 0.0 {
        (a, 1, [1.0, 0.0, 0.0, 0.0], [ia, 0, 0, 0])
    } else if t >= 1.0 {
        (b, 1, [1.0, 0.0, 0.0, 0.0], [ib, 0, 0, 0])
    } else {
        (a + ab * t, 2, [1.0 - t, t, 0.0, 0.0], [ia, ib, 0, 0])
    }
}

fn closest_triangle_to_origin(a: DVec3, b: DVec3, c: DVec3, ia: usize, ib: usize, ic: usize) -> (DVec3, usize, [f64; 4], [usize; 4]) {
    // Ericson's Voronoi region test for closest point on triangle to origin.
    let ab = b - a;
    let ac = c - a;
    let ap = -a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, 1, [1.0, 0.0, 0.0, 0.0], [ia, 0, 0, 0]);
    }

    let bp = -b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, 1, [1.0, 0.0, 0.0, 0.0], [ib, 0, 0, 0]);
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, 2, [1.0 - v, v, 0.0, 0.0], [ia, ib, 0, 0]);
    }

    let cp = -c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, 1, [1.0, 0.0, 0.0, 0.0], [ic, 0, 0, 0]);
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, 2, [1.0 - w, w, 0.0, 0.0], [ia, ic, 0, 0]);
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, 2, [1.0 - w, w, 0.0, 0.0], [ib, ic, 0, 0]);
    }

    let sum = va + vb + vc;
    if sum <= 1e-24 {
        // Degenerate triangle: check all three edges.
        let candidates = [closest_edge_to_origin(a, b, ia, ib), closest_edge_to_origin(b, c, ib, ic), closest_edge_to_origin(c, a, ic, ia)];
        return candidates.into_iter().min_by(|x, y| x.0.length_squared().total_cmp(&y.0.length_squared())).unwrap_or(candidates[0]);
    }
    let denom = 1.0 / sum;
    let u = va * denom;
    let v = vb * denom;
    let w = vc * denom;
    (a * u + b * v + c * w, 3, [u, v, w, 0.0], [ia, ib, ic, 0])
}

fn closest_tetrahedron_to_origin(a: DVec3, b: DVec3, c: DVec3, d: DVec3) -> (DVec3, usize, [f64; 4], [usize; 4]) {
    let faces = [(a, b, c, d, 0, 1, 2), (a, c, d, b, 0, 2, 3), (a, d, b, c, 0, 3, 1), (b, d, c, a, 1, 3, 2)];
    let mut best: Option<(DVec3, usize, [f64; 4], [usize; 4])> = None;
    let mut outside_any = false;

    for (p0, p1, p2, opp, i0, i1, i2) in faces {
        let n = (p1 - p0).cross(p2 - p0);
        let sign_opp = n.dot(opp - p0);
        let sign_orig = n.dot(-p0);
        // Origin is on the outside of this face if opposite to `opp` (or degenerate face).
        if sign_opp.abs() <= 1e-20 || sign_orig * sign_opp < 0.0 {
            outside_any = true;
            let cand = closest_triangle_to_origin(p0, p1, p2, i0, i1, i2);
            if best.as_ref().is_none_or(|b| cand.0.length_squared() < b.0.length_squared()) {
                best = Some(cand);
            }
        }
    }

    if !outside_any {
        // Origin is strictly inside the tetrahedron.
        (DVec3::ZERO, 4, [0.25; 4], [0, 1, 2, 3])
    } else {
        best.unwrap_or((DVec3::ZERO, 4, [0.25; 4], [0, 1, 2, 3]))
    }
}

#[derive(Clone, Copy)]
struct EpaFace {
    idx: [usize; 3],
    normal: DVec3,
    dist: f64,
}

fn make_epa_face(verts: &[SupportPt], i: usize, j: usize, k: usize) -> Option<EpaFace> {
    let a = verts[i].w;
    let b = verts[j].w;
    let c = verts[k].w;
    let cross = (b - a).cross(c - a);
    let len = cross.length();
    if len <= 1e-18 {
        return None;
    }
    let n = cross / len;
    let dist = n.dot(a);
    Some(EpaFace { idx: [i, j, k], normal: n, dist })
}

/// EPA computes exact penetration depth `-MTD` and witness point on `B` when origin is inside `M = A - B`.
fn epa(simplex: &[SupportPt; 4], len: usize, support: &impl Fn(DVec3) -> SupportPt) -> Gap {
    let mut verts: Vec<SupportPt> = Vec::with_capacity(64);
    verts.extend_from_slice(&simplex[..len]);

    // Expand simplex to a non-degenerate 3D tetrahedron enclosing the origin.
    let dirs = [
        DVec3::X,
        DVec3::NEG_X,
        DVec3::Y,
        DVec3::NEG_Y,
        DVec3::Z,
        DVec3::NEG_Z,
        DVec3::new(1.0, 1.0, 1.0).normalize(),
        DVec3::new(-1.0, 1.0, 1.0).normalize(),
        DVec3::new(1.0, -1.0, 1.0).normalize(),
        DVec3::new(1.0, 1.0, -1.0).normalize(),
    ];

    if verts.len() == 1 {
        for &d in &dirs {
            let p = support(d);
            if p.w.distance_squared(verts[0].w) > 1e-18 {
                verts.push(p);
                break;
            }
        }
    }
    if verts.len() == 2 {
        let ab = verts[1].w - verts[0].w;
        let perp = any_perp(ab);
        let cands = [perp, -perp, ab.cross(perp).normalize_or(DVec3::Z), -ab.cross(perp).normalize_or(DVec3::Z)];
        for d in cands.into_iter().chain(dirs) {
            let p = support(d);
            if (p.w - verts[0].w).cross(ab).length_squared() > 1e-18 {
                verts.push(p);
                break;
            }
        }
    }
    if verts.len() == 3 {
        let n = (verts[1].w - verts[0].w).cross(verts[2].w - verts[0].w);
        let n_unit = n.normalize_or(DVec3::Z);
        let mut added = false;
        for d in [n_unit, -n_unit].into_iter().chain(dirs) {
            let p = support(d);
            if n.dot(p.w - verts[0].w).abs() > 1e-16 {
                verts.push(p);
                added = true;
                break;
            }
        }
        if !added {
            // Completely flat Minkowski difference (touching on boundary): distance is 0.
            let out = if n_unit.dot(verts[0].w) >= 0.0 { -n_unit } else { n_unit };
            return Gap { meters: 0.0, on: verts[0].b.as_vec3(), out: out.as_vec3() };
        }
    }
    if verts.len() < 4 {
        return Gap { meters: 0.0, on: verts[0].b.as_vec3(), out: DVec3::Z.as_vec3() };
    }

    // Orient initial tetrahedron so all 4 faces point outward from its interior (and origin).
    let center = (verts[0].w + verts[1].w + verts[2].w + verts[3].w) * 0.25;
    let raw_faces = [[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]];
    let mut faces: Vec<EpaFace> = Vec::with_capacity(64);
    for [i, j, k] in raw_faces {
        let a = verts[i].w;
        let b = verts[j].w;
        let c = verts[k].w;
        let cross = (b - a).cross(c - a);
        let l = cross.length();
        if l <= 1e-18 {
            continue;
        }
        let mut n = cross / l;
        let mut idx = [i, j, k];
        if n.dot(a - center) < 0.0 {
            n = -n;
            idx.swap(1, 2);
        }
        let dist = n.dot(a);
        faces.push(EpaFace { idx, normal: n, dist });
    }
    if faces.is_empty() {
        return Gap { meters: 0.0, on: verts[0].b.as_vec3(), out: Vec3::Z };
    }

    // Always go on from the face that is nearest to the origin, or furthest inside of it. For hulls that only touch, rounding can leave the
    // origin next to nothing outside of a face. That face has to stay in: without it the next best way out is the side of a whole hull.
    let known = |faces: &[EpaFace], face: EpaFace| {
        let real = faces.iter().filter(|it| it.dist >= -1e-9).min_by(|a, b| a.dist.total_cmp(&b.dist));
        if face.dist >= -1e-9 { face } else { real.copied().unwrap_or(face) }
    };
    for _ in 0..112 {
        let Some(best) = faces.iter().copied().min_by(|a, b| a.dist.total_cmp(&b.dist)) else {
            break;
        };
        let w = support(best.normal);
        if best.normal.dot(w.w) - best.dist <= 1e-7 {
            return epa_witness(&verts, best);
        }
        if verts.iter().any(|v| v.w.distance_squared(w.w) < 1e-22) {
            return epa_witness(&verts, known(&faces, best));
        }
        let new_vi = verts.len();
        verts.push(w);
        if !expand_hull(&verts, &mut faces, new_vi) {
            return epa_witness(&verts, known(&faces, best));
        }
    }

    let best = faces.iter().copied().min_by(|a, b| a.dist.total_cmp(&b.dist)).unwrap_or(EpaFace { idx: [0, 1, 2], normal: DVec3::Z, dist: 0.0 });
    epa_witness(&verts, known(&faces, best))
}

fn expand_hull(verts: &[SupportPt], faces: &mut Vec<EpaFace>, new_vi: usize) -> bool {
    let w = verts[new_vi].w;
    let mut visible = vec![false; faces.len()];
    let mut any_visible = false;
    for (i, f) in faces.iter().enumerate() {
        if f.normal.dot(w - verts[f.idx[0]].w) > 1e-12 {
            visible[i] = true;
            any_visible = true;
        }
    }
    if !any_visible {
        return false;
    }

    let mut edges: Vec<(usize, usize)> = Vec::new();
    for (i, f) in faces.iter().enumerate() {
        if visible[i] {
            for e in [(f.idx[0], f.idx[1]), (f.idx[1], f.idx[2]), (f.idx[2], f.idx[0])] {
                if let Some(pos) = edges.iter().position(|&(u, v)| u == e.1 && v == e.0) {
                    edges.swap_remove(pos);
                } else {
                    edges.push(e);
                }
            }
        }
    }

    let mut kept = Vec::with_capacity(faces.len() + edges.len());
    for (i, f) in faces.iter().enumerate() {
        if !visible[i] {
            kept.push(*f);
        }
    }
    for (u, v) in edges {
        if let Some(face) = make_epa_face(verts, u, v, new_vi) {
            kept.push(face);
        }
    }
    if kept.len() < 4 {
        return false;
    }
    *faces = kept;
    true
}

fn epa_witness(verts: &[SupportPt], face: EpaFace) -> Gap {
    let [i0, i1, i2] = face.idx;
    let (_, active_len, lambdas, keep) = closest_triangle_to_origin(verts[i0].w, verts[i1].w, verts[i2].w, i0, i1, i2);
    let mut on = DVec3::ZERO;
    for k in 0..active_len {
        on += verts[keep[k]].b * lambdas[k];
    }
    // In M = A - B, outward normal of M is `face.normal`, so outward normal of B is `-face.normal`.
    Gap { meters: -face.dist as f32, on: on.as_vec3(), out: (-face.normal).as_vec3() }
}

fn ray_ball(o: DVec3, d: DVec3, center: DVec3, r: f64) -> Option<[f64; 2]> {
    let oc = o - center;
    let b = oc.dot(d);
    let c = oc.length_squared() - r * r;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sd = disc.sqrt();
    Some([-b - sd, -b + sd])
}

fn ray_box(o: DVec3, d: DVec3, half: DVec3) -> Option<[f64; 2]> {
    let mut tmin = f64::NEG_INFINITY;
    let mut tmax = f64::INFINITY;
    for axis in 0..3 {
        if d[axis].abs() < 1e-15 {
            if o[axis].abs() > half[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d[axis];
            let mut t0 = (-half[axis] - o[axis]) * inv;
            let mut t1 = (half[axis] - o[axis]) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            tmin = tmin.max(t0);
            tmax = tmax.min(t1);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some([tmin, tmax])
}

fn ray_round(o: DVec3, d: DVec3, r: f64, half: f64) -> Option<[f64; 2]> {
    // Z slab.
    let (mut tmin, mut tmax) = if d.z.abs() < 1e-15 {
        if o.z.abs() > half {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let mut t0 = (-half - o.z) / d.z;
        let mut t1 = (half - o.z) / d.z;
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        (t0, t1)
    };

    // Infinite cylinder x^2 + y^2 <= r^2.
    let a = d.x * d.x + d.y * d.y;
    let b = o.x * d.x + o.y * d.y;
    let c = o.x * o.x + o.y * o.y - r * r;
    if a < 1e-18 {
        if c > 0.0 {
            return None;
        }
    } else {
        let disc = b * b - a * c;
        if disc < 0.0 {
            return None;
        }
        let sd = disc.sqrt();
        tmin = tmin.max((-b - sd) / a);
        tmax = tmax.min((-b + sd) / a);
    }
    (tmin <= tmax).then_some([tmin, tmax])
}

fn ray_pill(o: DVec3, d: DVec3, r: f64, half: f64) -> Option<[f64; 2]> {
    let mut tmin = f64::INFINITY;
    let mut tmax = f64::NEG_INFINITY;
    for hit in [ray_round(o, d, r, half), ray_ball(o, d, DVec3::new(0.0, 0.0, -half), r), ray_ball(o, d, DVec3::new(0.0, 0.0, half), r)].into_iter().flatten() {
        tmin = tmin.min(hit[0]);
        tmax = tmax.max(hit[1]);
    }
    (tmin <= tmax).then_some([tmin, tmax])
}

fn ray_tight(o: DVec3, d: DVec3, points: &[Vec3]) -> Option<[f64; 2]> {
    if points.is_empty() {
        return None;
    }
    let mut s_lo = f64::INFINITY;
    let mut s_hi = f64::NEG_INFINITY;
    for &p in points {
        let s = (p.as_dvec3() - o).dot(d);
        s_lo = s_lo.min(s);
        s_hi = s_hi.max(s);
    }
    if s_hi < s_lo {
        return None;
    }
    let centroid = points.iter().fold(DVec3::ZERO, |acc, p| acc + p.as_dvec3()) / points.len() as f64;
    let point_dist = |s: f64| -> f64 {
        let pt = o + d * s;
        let g = gjk_epa_general(|_| pt, |dir| support_points(points, dir), pt - centroid);
        f64::from(g.meters)
    };
    let s_mid = golden_minimize(s_lo, s_hi, |s| point_dist(s).max(0.0));
    if point_dist(s_mid) > 1e-6 {
        return None;
    }

    // Bisect entry on [s_lo - 1e-4, s_mid] and exit on [s_mid, s_hi + 1e-4].
    let mut lo = s_lo - 1e-4;
    let mut hi = s_mid;
    for _ in 0..36 {
        let m = 0.5 * (lo + hi);
        if point_dist(m) <= 1e-7 {
            hi = m;
        } else {
            lo = m;
        }
    }
    let s_enter = 0.5 * (lo + hi);

    let mut lo = s_mid;
    let mut hi = s_hi + 1e-4;
    for _ in 0..36 {
        let m = 0.5 * (lo + hi);
        if point_dist(m) <= 1e-7 {
            lo = m;
        } else {
            hi = m;
        }
    }
    let s_exit = 0.5 * (lo + hi);
    Some([s_enter, s_exit])
}

/// Helper for 2D/fallback anchor geometry: ray against a flat surface `z = 0` with optional X half-length.
pub(crate) fn ray_flat_anchor(origin_local: Vec3, dir_local: Vec3, half_long: f32) -> (f32, Vec3) {
    let clamped_x = if half_long > 0.0 { origin_local.x.clamp(-half_long, half_long) } else { origin_local.x };
    if dir_local.z < -1e-4 {
        let s = -origin_local.z / dir_local.z;
        let hit = origin_local + dir_local * s;
        if half_long <= 0.0 || hit.x.abs() <= half_long + 1e-4 {
            return (s, Vec3::new(hit.x, hit.y, 0.0));
        }
    }
    let on = Vec3::new(clamped_x, origin_local.y, 0.0);
    let dist = origin_local.distance(on);
    let signed = if origin_local.z < 0.0 && (half_long <= 0.0 || origin_local.x.abs() <= half_long) { -dist } else { dist };
    (signed, on)
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;

    #[test]
    fn faces_that_touch_are_as_far_apart_as_they_look() {
        let block = Hull::Box(Vec3::new(0.10, 0.10, 0.5));
        let corners = [(-0.02, -0.02), (0.02, -0.02), (0.0, 0.02)].into_iter().flat_map(|(x, y)| [-0.12, 0.12].map(|z| Vec3::new(x, y, z)));
        let stands = [Hull::Round(0.007, 0.12), Hull::Round(0.025, 0.12), Hull::Box(Vec3::new(0.02, 0.03, 0.12)), Hull::Tight(corners.collect())];
        // Places that come out of a solver are never quite upright, nor is their turn quite one long. The first turn once gave 107 mm.
        let tilts = [0.0f32, 0.0, 1e-13, 1.4e-9, 4.2e-8, 3e-7];
        let turned = |k: usize| if k == 0 { Quat::from_xyzw(0.0, 0.0, -0.69187033, 0.7220218) } else { Quat::from_rotation_z(0.0137 * k as f32) };
        let (mut wrong, mut all) = (Vec::new(), 0);
        for thing in &stands {
            for off in [0.0f32, 1e-7, -1e-7, 1e-6, -1e-6, 1e-5, -1e-5, 2e-4, -2e-4, -0.003] {
                for k in 0..460 {
                    let tilt = tilts[k % 6];
                    let (x, y) = if k % 2 == 0 { (0.0, 0.0) } else { ((k % 7) as f32 * 0.011 - 0.033, (k % 5) as f32 * 0.013 - 0.026) };
                    let on = Place::new(Vec3::new(0.18, -0.38, 0.5), Quat::from_rotation_z(0.2 * (k % 3) as f32));
                    let turn = turned(k);
                    let at = Place::new(Vec3::new(0.18 + x, -0.38 + y, 1.12 + off), Quat::from_xyzw(tilt, -0.4 * tilt, turn.z, turn.w));
                    // The same on a slope, as a third of them are.
                    let slope =
                        Place::new(Vec3::ZERO, if k % 3 == 1 { Quat::from_scaled_axis(Vec3::new(0.3, -0.5, 0.2) * (k % 5) as f32) } else { Quat::IDENTITY });
                    let (at, on, up) = (at.within(&slope), on.within(&slope), slope.turn * Vec3::Z);
                    let real = along(thing, &at, &block, &on, up.as_dvec3().normalize());
                    for (gap, way) in [(hulls(thing, &at, &block, &on), 1.0), (hulls(&block, &on, thing, &at), -1.0)] {
                        all += 1;
                        if (f64::from(gap.meters) - real).abs() > 2e-6 || gap.out.dot(up) * way < 0.99 {
                            wrong.push(format!("{thing:?} {k} real {:.5} mm says {:.5} mm out {}", real * 1000.0, gap.meters * 1000.0, gap.out));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} of {all} wrong, such as {:#?}", wrong.len(), wrong.iter().step_by(wrong.len().div_ceil(8)).collect::<Vec<_>>());
    }

    /// Metres between two hulls along one way out of the second. The distance between them is that of the way with the most, also when they are
    /// in each other.
    fn along(a: &Hull, at_a: &Place, b: &Hull, at_b: &Place, way: DVec3) -> f64 {
        support_hull_world(a, at_a, -way).dot(way) - support_hull_world(b, at_b, way).dot(way)
    }

    /// The most that anybody finds without GJK, out of many ways and then ever closer around the best of them.
    fn widest(gap: impl Fn(DVec3) -> f64) -> f64 {
        let many = 800;
        let ways = (0..many).map(|i| {
            let (z, turn) = (1.0 - (2.0 * f64::from(i) + 1.0) / f64::from(many), f64::from(i) * 2.399_963_229_728_653);
            let flat = (1.0 - z * z).sqrt();
            DVec3::new(flat * turn.cos(), flat * turn.sin(), z)
        });
        let mut all: Vec<(f64, DVec3)> = ways.map(|way| (gap(way), way)).collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let follow = |&(mut best, mut way): &(f64, DVec3)| {
            let mut step = 0.08;
            while step > 1e-6 {
                let (u, v) = way.any_orthonormal_pair();
                let next = (0..8).map(|i| f64::from(i) * std::f64::consts::TAU / 8.0).map(|it| (way + (u * it.cos() + v * it.sin()) * step).normalize());
                match next.map(|way| (gap(way), way)).max_by(|a, b| a.0.total_cmp(&b.0)).filter(|it| it.0 > best) {
                    Some(better) => (best, way) = better,
                    None => step *= 0.5,
                }
            }
            best
        };
        all[..16].iter().map(follow).fold(f64::NEG_INFINITY, f64::max)
    }

    #[test]
    fn no_way_out_of_a_hull_is_shorter_than_the_one_that_is_given() {
        let odd = |seed: u32| f64::from(seed.wrapping_mul(2_654_435_761).rotate_left(13).wrapping_mul(1_597_334_677) >> 8) / f64::from(1u32 << 24) * 2.0 - 1.0;
        let vec = |seed: u32| DVec3::new(odd(seed), odd(seed + 7), odd(seed + 13)).as_vec3();
        let wedge = [[-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], [0.0, 1.0, -1.0], [-1.0, 0.0, 1.0], [1.0, 0.0, 1.0]].map(|it| Vec3::from(it) * 0.02);
        // As large as real things: a rod, a thin wall, a coin, a ball, a handle, something with corners and a board.
        let hulls = [
            Hull::Round(0.004, 0.042),
            Hull::Box(Vec3::new(0.028, 0.0005, 0.0385)),
            Hull::Round(0.012, 0.001),
            Hull::Ball(0.01),
            Hull::Pill(0.009, 0.05),
            Hull::Tight(wedge.to_vec()),
            Hull::Box(Vec3::new(0.045, 0.85, 0.007)),
        ];
        let mut inside = 0;
        for (i, a) in hulls.iter().enumerate() {
            for (j, b) in hulls.iter().enumerate() {
                for case in 0..3u32 {
                    let seed = (i * 7 + j) as u32 * 97 + case * 31 + 1;
                    let at_b = Place::new(vec(seed) * 0.5, Quat::from_scaled_axis(vec(seed + 1) * 3.0).normalize());
                    let off = vec(seed + 2) * [0.004, 0.012, 0.03][case as usize % 3];
                    let at_a = Place::new(at_b.at + off, Quat::from_scaled_axis(vec(seed + 3) * 3.0).normalize());
                    let is = super::hulls(a, &at_a, b, &at_b);
                    let gap = |way: DVec3| along(a, &at_a, b, &at_b, way);
                    let what = format!("{a:?} and {b:?}, case {case}: {:.4} mm", is.meters * 1000.0);
                    let given = gap(is.out.as_dvec3().normalize());
                    assert!((given - f64::from(is.meters)).abs() < 2e-5, "{what}, and along the way that it gives {:.4} mm", given * 1000.0);
                    let best = widest(gap);
                    assert!(best < f64::from(is.meters) + 2e-5, "{what}, and another way has {:.4} mm", best * 1000.0);
                    inside += usize::from(is.meters < 0.0);
                }
            }
        }
        assert!(inside > 60, "only {inside} of them are in each other");
    }
}
