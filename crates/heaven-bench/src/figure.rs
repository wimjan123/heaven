//! Somebody to look at: a smooth body with real fingers, nails, a face and simple clothes, out of nothing but the bones of a [`Human`]. The
//! skin of her fingers lies where [`HandShape`] says, so a picture and the numbers of a grip agree.

use anyhow::Result;
use glam::{Affine3A, Vec3, Vec4};
use heaven_anim::{AHEAD, Human, LEFT, Posed, RIGHT, clear::HandShape, grasp, hold::Finger, prop::Marks};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack,
};

use crate::field::{Body, Limb, Lump, Net};

/// What a part of her is made of. In the order of the parts of the mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stuff {
    Skin,
    Lips,
    Nail,
    NailEdge,
    Eye,
    Iris,
    Hair,
    Cloth,
    Trousers,
    Boot,
}

impl Stuff {
    pub const ALL: [Self; 10] =
        [Self::Skin, Self::Lips, Self::Nail, Self::NailEdge, Self::Eye, Self::Iris, Self::Hair, Self::Cloth, Self::Trousers, Self::Boot];
}

/// One mesh on all bones of somebody, at rest.
pub struct Figure {
    pub net: Vec<(Stuff, Net)>,
    /// Bones and shares of every point, in the order of the nets.
    shares: Vec<[(u16, f32); 4]>,
}

/// Metres from one point of the net to the next.
const HAND_CELL: f32 = 0.0016;
const FACE_CELL: f32 = 0.0032;
const CLOTH_CELL: f32 = 0.008;
/// Metres over which a joint bends softly: of a finger, of a wrist, and of everything else.
const FINGER_BENDS: f32 = 0.005;
const WRIST_BENDS: f32 = 0.016;
const LIMB_BENDS: f32 = 0.035;
/// The height of the bone of a head for which the sizes of a face are written.
const HEAD: f32 = 1.59;

impl Figure {
    pub fn of(human: &Human, marks: Marks) -> Self {
        let mut out = Self { net: Stuff::ALL.map(|it| (it, Net::default())).to_vec(), shares: Vec::new() };
        let mut shares: Vec<Vec<[(u16, f32); 4]>> = vec![Vec::new(); Stuff::ALL.len()];
        let mut add = |stuff: Stuff, net: &Net, on: &dyn Fn(Vec3) -> [(u16, f32); 4]| {
            shares[stuff as usize].extend(net.points.iter().map(|it| on(*it)));
            out.net[stuff as usize].1.add(net);
        };
        for side in [LEFT, RIGHT] {
            let hand = hand(human, side);
            let soft = |bone: u16| match bone {
                it if it == human.arm[side].middle => WRIST_BENDS,
                it if it == human.arm[side].end => WRIST_BENDS / 2.0,
                _ => FINGER_BENDS,
            };
            add(Stuff::Skin, &hand.net(HAND_CELL), &|at| carried(human, &hand, at, &soft));
            for finger in Finger::ALL {
                if let Some(([plate, edge], bone)) = nail(human, &hand, side, finger) {
                    add(Stuff::Nail, &plate, &|_| whole(bone));
                    add(Stuff::NailEdge, &edge, &|_| whole(bone));
                }
            }
        }
        let head = human.head();
        for (stuff, body) in face(human, marks) {
            add(stuff, &body.net(if stuff == Stuff::Skin { FACE_CELL } else { FACE_CELL * 0.6 }), &|at| {
                if stuff == Stuff::Skin { carried(human, &body, at, &|_| 0.05) } else { whole(head) }
            });
        }
        for (stuff, body) in clothes(human) {
            add(stuff, &body.net(CLOTH_CELL), &|at| carried(human, &body, at, &|_| LIMB_BENDS));
        }
        out.shares = shares.into_iter().flatten().collect();
        out
    }

    /// One part for each [`Stuff`], in its order.
    pub fn blobs(&self, human: &Human) -> Result<Blobs> {
        let mut all = Net::default();
        let mut parts = Vec::new();
        for (stuff, net) in &self.net {
            let first = all.triangles.len() as u32 * 3;
            all.add(net);
            let count = net.triangles.len() as u32 * 3;
            parts.push(pack::MeshPart { slot: format!("{stuff:?}"), first, count, casts_shadow: true, ..Default::default() });
        }
        let (joints, weights): (Vec<[u16; 4]>, Vec<[u16; 4]>) = self.shares.iter().map(rows).unzip();
        let bones = human.skeleton.names().to_vec();
        mesh(&all, parts, Some((&joints, &weights, bones)))
    }

    /// What brings the mesh into a pose, one for each bone.
    pub fn matrices(human: &Human, posed: &Posed) -> Vec<Affine3A> {
        posed.bones().iter().zip(human.still.bones()).map(|(now, still)| now.matrix() * still.matrix().inverse()).collect()
    }
}

/// A mesh for the renderer, with a simple pattern on it for looks that need one.
pub fn mesh(net: &Net, parts: Vec<pack::MeshPart>, bones: Option<(&[[u16; 4]], &[[u16; 4]], Vec<String>)>) -> Result<Blobs> {
    let frames: Vec<[u32; 2]> = net.normals.iter().map(|it| pack::frame(*it, along(*it))).collect();
    let uv: Vec<[f32; 2]> = net.points.iter().map(|it| [it.x + it.y, it.z]).collect();
    let points: Vec<[f32; 3]> = net.points.iter().map(|it| it.to_array()).collect();
    let (min, max) = net.points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(*it), high.max(*it)));
    let mut out = Writer::default();
    out.put("points", "f32x3", &points).put("frames", "u32x2", &frames).put("uv", "f32x2", &uv).put("indices", "u32", net.triangles.as_flattened());
    let mut about = pack::Mesh { stamp: String::new(), parts, min: min.into(), max: max.into(), influences: 0, bones: Vec::new() };
    if let Some((joints, weights, names)) = bones {
        out.put("joints", "u16x4", joints).put("weights", "u16x4", weights);
        (about.influences, about.bones) = (4, names);
    }
    out.memory("mesh", &about)
}

fn along(normal: Vec3) -> Vec4 {
    normal.any_orthonormal_vector().extend(1.0)
}

fn whole(bone: u16) -> [(u16, f32); 4] {
    [(bone, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)]
}

/// Shares as the card wants them: together exactly one, and the largest first, because it stops at the first that is nothing.
fn rows(shares: &[(u16, f32); 4]) -> ([u16; 4], [u16; 4]) {
    let mut rows = shares.map(|it| ((it.1 * 65535.0).round() as i32, it.0));
    rows.sort_by_key(|it| -it.0);
    rows[0].0 += 65535 - rows.iter().map(|it| it.0).sum::<i32>();
    (rows.map(|it| it.1), rows.map(|it| it.0.clamp(0, 65535) as u16))
}

/// Which bones a point of the skin goes along with: the one whose lump is nearest, and near a joint also the one beyond it.
fn carried(human: &Human, body: &Body, at: Vec3, soft: &dyn Fn(u16) -> f32) -> [(u16, f32); 4] {
    let mut near: Vec<(u16, f32)> = Vec::new();
    for lump in body.lumps() {
        let off = lump.off(at);
        match near.iter_mut().find(|it| it.0 == lump.bone) {
            Some(it) => it.1 = it.1.min(off),
            None => near.push((lump.bone, off)),
        }
    }
    near.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (first, least) = near[0];
    // Two fingers beside each other hang on one hand, and still nothing of one goes along with the other.
    let up = |bone: u16| human.skeleton.parent(bone);
    let kin = |bone: u16| {
        let (over, under) = (up(first), up(bone));
        bone == first || over == Some(bone) || under == Some(first) || over.and_then(up) == Some(bone) || under.and_then(up) == Some(first)
    };
    let mut out = [(0u16, 0.0f32); 4];
    let mut many = 0;
    for (bone, off) in near.into_iter().filter(|it| kin(it.0)) {
        let share = (1.0 - (off - least) / soft(bone)).max(0.0);
        if many < 4 && share > 0.0 {
            out[many] = (bone, share * share);
            many += 1;
        }
    }
    let sum: f32 = out.iter().map(|it| it.1).sum();
    out.map(|it| (it.0, it.1 / sum))
}

/// Everything beyond the sleeve: the end of a forearm, a palm with its mounds, and five fingers.
fn hand(human: &Human, side: usize) -> Body {
    let shape = HandShape::of(human, &human.still, side);
    let [along, thumb, palm] = grasp::ways(human, side);
    let still = |bone: u16| human.still.bone(bone).at;
    let [_, elbow, wrist] = human.arm[side].joints(&human.still);
    let (fore, bone) = (human.arm[side].middle, human.arm[side].end);
    let size = still(human.fingers[side][2][human.fingers[side][2].len() - 3]).distance(wrist) / 0.088;
    let on = |a: f32, b: f32, c: f32| wrist + (along * a + thumb * b + palm * c) * size;

    // Real palms are thick at the thumb and at the little finger, and thin in the middle and at the back.
    let mut lumps = Vec::new();
    for pill in &shape.palm()[..shape.palm().len().min(4)] {
        lumps.push(Lump::new(pill.from, pill.to, [pill.radius * 1.02, pill.radius * 0.92], bone));
    }
    lumps.push(Lump::new(on(0.018, -0.016, 0.006), on(0.058, -0.026, 0.006), [0.0125 * size, 0.0115 * size], bone));
    lumps.push(Lump::new(on(-0.004, 0.0, 0.001), on(0.020, 0.002, 0.003), [0.0165 * size, 0.0165 * size], bone).flat(thumb, 1.38));
    // The mound that a thumb stands on goes along with it.
    if let [.., root, next, _] = human.fingers[side][0][..] {
        lumps.push(Lump::new(on(0.018, 0.010, 0.009), still(root).lerp(still(next), 0.40), [0.0150 * size, 0.0118 * size], root));
    }
    let way = (wrist - elbow).normalize_or(along);
    let across = (thumb - way * thumb.dot(way)).normalize_or(thumb);
    let long = wrist.distance(elbow);
    lumps.push(Lump::new(elbow.lerp(wrist, 0.35), elbow.lerp(wrist, 0.72), [0.118 * long, 0.088 * long], fore).flat(across, 1.12));
    lumps.push(Lump::new(elbow.lerp(wrist, 0.72), wrist - way * 0.004, [0.088 * long, 0.0172 * size], fore).flat(across, 1.34));

    let mut limbs = Vec::new();
    for finger in Finger::ALL {
        let bones = &human.fingers[side][finger.index()];
        let pills = shape.finger(finger);
        if pills.len() < 3 {
            continue;
        }
        let bones = &bones[bones.len() - 3..];
        let pad = grasp::pad(human, &human.still, side, finger);
        let mut lumps = Vec::new();
        for (index, (pill, bone)) in pills.iter().zip(bones).enumerate() {
            let last = index == 2;
            let next = pills.get(index + 1).map_or(pill.radius * 0.84, |it| it.radius);
            // A finger is a little thinner between its joints than on them.
            let waist = if last { pill.radius } else { pill.radius * 0.965 };
            if last {
                // The skin of a pad lies where the meters say, and the side with the nail is flatter.
                let slim = pill.radius * 0.17;
                let way = (pill.to - pill.from).normalize_or(along);
                let pad_out = (pad.out - way * pad.out.dot(way)).normalize_or(palm);
                let on = |at: Vec3, radius: f32| at + pad_out * (pill.radius - radius);
                let (root, end) = (pill.radius, next);
                let middle = pill.from.lerp(pill.to, 0.8);
                lumps.push(Lump::new(on(pill.from, root), on(middle, pill.radius - slim), [root, pill.radius - slim], *bone));
                lumps.push(Lump::new(on(middle, pill.radius - slim), on(pill.to, end), [pill.radius - slim, end], *bone));
            } else {
                let middle = pill.from.lerp(pill.to, 0.55);
                lumps.push(Lump::new(pill.from, middle, [pill.radius, waist], *bone));
                lumps.push(Lump::new(middle, pill.to, [waist, next.max(waist * 0.98)], *bone));
            }
        }
        limbs.push(Limb::new(0.0012 * size, lumps));
    }
    let mut trunk = Limb::new(0.014 * size, lumps);
    let sleeve = elbow.lerp(wrist, 0.40);
    trunk.cuts.push((sleeve, -way));
    Body { trunk, limbs, soft: 0.009 * size }
}

/// A thin plate on the back of the end of a finger, its pale free edge, and the bone they are on.
fn nail(human: &Human, hand: &Body, side: usize, finger: Finger) -> Option<([Net; 2], u16)> {
    const STEPS: i32 = 20;
    /// Rings that belong to the edge.
    const EDGE: usize = 4;
    let bone = *human.fingers[side][finger.index()].last()?;
    let shape = HandShape::of(human, &human.still, side);
    let pill = shape.finger(finger).last()?;
    let pad = grasp::pad(human, &human.still, side, finger);
    let way = (pill.to - pill.from).normalize_or(Vec3::X);
    let back = -(pad.out - way * pad.out.dot(way)).normalize_or(Vec3::Z);
    let aside = way.cross(back);
    let tip = pill.to + way * pill.radius * 0.84;
    let wide = pill.radius * if finger == Finger::Thumb { 0.80 } else { 0.72 };
    let long = pill.radius * 1.72;
    let middle = tip - way * long * 0.52;
    // A square with round corners, further round at its root.
    let spot = |a: i32, b: i32| {
        let [u, v] = [a, b].map(|it| it as f32 / STEPS as f32 * 2.0 - 1.0);
        let round = (1.0 - 0.32 * v * v * if v < 0.0 { 1.0 } else { 0.55 }).max(0.0);
        let end = 1.0 - 0.16 * u * u;
        (u * round, v * end, u.abs().max(v.abs()))
    };
    let mut rings = Vec::new();
    for b in 0..=STEPS {
        let mut ring = Vec::new();
        for a in 0..=STEPS {
            let (u, v, edge) = spot(a, b);
            let over = middle + aside * u * wide + way * v * long * 0.5 + back * 0.02;
            let on = hand.meet(over, -back, 0.03).unwrap_or(over - back * 0.02);
            let skin = hand.out(on);
            // It stands a little over the skin, and goes into it at its edge.
            let up = 0.00045 * (1.0 - edge.powi(6)) - 0.00025 * edge.powi(12);
            let free = (v - 0.75).max(0.0) * 0.0022;
            ring.push((on + skin * up + way * free, (skin * 0.75 + back * 0.25).normalize_or(back)));
        }
        rings.push(ring);
    }
    let [mut plate, mut edge] = [&rings[..=rings.len() - EDGE], &rings[rings.len() - EDGE..]].map(|it| Net::rings(it, false));
    turn_out(&mut plate);
    turn_out(&mut edge);
    Some(([plate, edge], bone))
}

/// Turns triangles around whose corners go the wrong way for their normals.
pub fn turn_out(net: &mut Net) {
    for corners in &mut net.triangles {
        let [a, b, c] = corners.map(|it| net.points[it as usize]);
        if (b - a).cross(c - a).dot(net.normals[corners[0] as usize]) < 0.0 {
            corners.swap(1, 2);
        }
    }
}

/// Where a point on the axes of the body lies, sized for a head.
struct Face {
    head: Vec3,
    mouth: Vec3,
    size: f32,
    bone: u16,
}

impl Face {
    fn skull(&self, x: f32, y: f32, z: f32) -> Vec3 {
        self.head + Vec3::new(x, y, z) * self.size
    }

    /// From between her lips: to her left, back into her head, and up.
    fn face(&self, x: f32, y: f32, z: f32) -> Vec3 {
        self.mouth + Vec3::new(x, y, z) * self.size
    }

    fn ball(&self, at: Vec3, radius: f32) -> Lump {
        Lump::ball(at, radius * self.size, self.bone)
    }

    fn rod(&self, from: Vec3, to: Vec3, radii: [f32; 2]) -> Lump {
        Lump::new(from, to, radii.map(|it| it * self.size), self.bone)
    }
}

/// A head with a nose and eyes, so that one sees where she looks, and a mouth where her mark is.
fn face(human: &Human, marks: Marks) -> Vec<(Stuff, Body)> {
    let still = |bone: u16| human.still.bone(bone).at;
    let bone = human.head();
    let it = Face { head: still(bone), mouth: still(bone) + marks.mouth, size: still(bone).z / HEAD, bone };
    let one = |soft: f32, lumps: Vec<Lump>| Limb::new(soft * it.size, lumps);
    // Eyes stand between the mouth and the top of the skull, wherever the mark of the mouth is.
    let top = (it.skull(0.0, 0.0, 0.168).z - it.mouth.z) / it.size;
    let eyes = 0.36 * top;
    let nose = 0.175 * top;

    let mut skin = one(
        0.026,
        vec![
            it.rod(it.skull(0.0, -0.020, 0.090), it.skull(0.0, 0.012, 0.088), [0.077, 0.079]),
            it.rod(it.face(-0.012, 0.055, 0.010), it.face(0.012, 0.055, 0.010), [0.043, 0.043]),
            it.ball(it.face(0.0, 0.020, -0.026), 0.0155),
            it.ball(it.face(0.033, 0.045, nose), 0.027),
            it.ball(it.face(-0.033, 0.045, nose), 0.027),
            it.rod(it.face(-0.030, 0.034, eyes + 0.020), it.face(0.030, 0.034, eyes + 0.020), [0.021, 0.021]),
        ],
    );
    for x in [-1.0, 1.0] {
        skin.holes.push((it.ball(it.face(0.031 * x, 0.004, eyes), 0.0125), 0.016 * it.size));
    }
    skin.holes.push((it.rod(it.face(-0.013, -0.0035, 0.0), it.face(0.013, -0.0035, 0.0), [0.0035, 0.0035]), 0.006 * it.size));
    let features = one(
        0.008,
        vec![
            it.rod(it.face(0.0, 0.012, eyes + 0.004), it.face(0.0, -0.007, nose + 0.004), [0.0065, 0.0088]),
            it.ball(it.face(0.0105, 0.004, nose - 0.002), 0.0062),
            it.ball(it.face(-0.0105, 0.004, nose - 0.002), 0.0062),
        ],
    );
    let mut limbs = vec![features];
    for x in [-1.0, 1.0] {
        let ear = it.rod(it.skull(0.077 * x, 0.008, 0.050), it.skull(0.083 * x, 0.018, 0.078), [0.011, 0.016]).flat(Vec3::X, 0.42);
        limbs.push(one(0.006, vec![ear]));
        // Lids over and under each eye.
        for (up, on) in [(1.0, 0.0008), (-1.0, -0.0052)] {
            let mut lid = one(0.0, vec![it.ball(it.face(0.031 * x, 0.0225, eyes), 0.0131)]);
            lid.cuts.push((it.face(0.0, 0.0225, eyes + on), Vec3::new(0.0, -0.25, -up).normalize()));
            limbs.push(lid);
        }
    }
    let neck = human.neck[0];
    let base = still(neck);
    let collar = Vec3::new(0.0, base.y + 0.004, base.z - 0.055 * it.size);
    let long = Lump::new(collar, base.lerp(it.head, 0.35), [0.054 * it.size, 0.047 * it.size], neck);
    limbs.push(one(0.03, vec![long, Lump::new(base.lerp(it.head, 0.3), it.skull(0.0, 0.006, 0.030), [0.046 * it.size, 0.047 * it.size], bone)]));

    let lip = |z: f32, bow: f32, thick: f32| {
        let corner = |x: f32| it.face(0.0235 * x, 0.0125, 0.0);
        let half = |x: f32| {
            [
                it.rod(corner(x), it.face(0.009 * x, 0.0045, z), [0.0018, thick]),
                it.rod(it.face(0.009 * x, 0.0045, z), it.face(0.0, 0.0035, bow), [thick, thick]),
            ]
        };
        one(0.003, [half(-1.0), half(1.0)].concat())
    };
    let pair = |radius: f32, y: f32| -> Vec<Limb> { [-1.0, 1.0].map(|x| one(0.0, vec![it.ball(it.face(0.031 * x, y, eyes), radius)])).to_vec() };
    let body = |mut limbs: Vec<Limb>| Body { trunk: limbs.remove(0), limbs, soft: 0.0 };

    let mut hair =
        one(0.02, vec![it.rod(it.skull(0.0, -0.012, 0.096), it.skull(0.0, 0.018, 0.086), [0.084, 0.087]), it.ball(it.skull(0.0, 0.070, 0.045), 0.045)]);
    // Behind a line from over her forehead to behind her ears.
    hair.cuts.push((it.skull(0.0, -0.062, 0.140), Vec3::new(0.0, -0.80, -0.60).normalize()));
    let skin = Body { trunk: skin, limbs, soft: 0.010 * it.size };
    // Brows lie on the skin, wherever that is.
    let on = |x: f32, z: f32| {
        let before = it.face(x, -0.10, z);
        skin.meet(before, Vec3::Y, 0.25).unwrap_or(before)
    };
    let brow = |x: f32| {
        let spots = [(0.013, 0.0185), (0.026, 0.0235), (0.040, 0.0205)].map(|(aside, up)| on(aside * x, eyes + up));
        one(0.002, vec![it.rod(spots[0], spots[1], [0.0024, 0.0024]), it.rod(spots[1], spots[2], [0.0024, 0.0012])])
    };
    let brows = [brow(-1.0), brow(1.0)];
    vec![
        (Stuff::Skin, skin),
        (Stuff::Lips, body(vec![lip(0.0046, 0.0040, 0.0040), lip(-0.0050, -0.0056, 0.0050)])),
        (Stuff::Eye, body(pair(0.0121, 0.0225))),
        (Stuff::Iris, body(pair(0.0062, 0.0157))),
        (Stuff::Hair, body([vec![hair], brows.to_vec()].concat())),
    ]
}

/// A jumper, trousers and boots.
fn clothes(human: &Human) -> Vec<(Stuff, Body)> {
    let still = |bone: u16| human.still.bone(bone).at;
    let hips = [LEFT, RIGHT].map(|side| still(human.leg[side].root));
    let half = hips[0].distance(hips[1]) * 0.5;
    let low = (hips[0].z + hips[1].z) * 0.5;
    let high = (still(human.arm[LEFT].root).z + still(human.arm[RIGHT].root).z) * 0.5;
    let size = still(human.head()).z / HEAD;

    // How wide and how deep she is on the way from her hips to her shoulders, and how far that is behind her spine, against half of the
    // distance between her hips. Measured on scanned bodies.
    const SECTIONS: [[f32; 4]; 6] = [
        [-0.10, 1.70, 1.06, 0.06],
        [0.08, 1.76, 1.08, 0.02],
        [0.40, 1.32, 0.86, 0.06],
        [0.62, 1.40, 0.90, 0.06],
        [0.84, 1.50, 0.94, 0.06],
        [0.97, 1.30, 0.70, 0.10],
    ];
    let spine: Vec<u16> = std::iter::once(human.pelvis).chain(human.spine.iter().copied()).collect();
    let nearest = |z: f32| spine.iter().copied().min_by(|a, b| (still(*a).z - z).abs().total_cmp(&(still(*b).z - z).abs())).unwrap_or(human.pelvis);
    let backbone = |z: f32| {
        let next = spine.iter().position(|it| still(*it).z > z).unwrap_or(spine.len() - 1).max(1);
        let (a, b) = (still(spine[next - 1]), still(spine[next]));
        a.y + (b.y - a.y) * ((z - a.z) / (b.z - a.z).max(1e-4)).clamp(0.0, 1.0)
    };
    let section = |up: f32| {
        let next = SECTIONS.iter().position(|it| it[0] >= up).unwrap_or(SECTIONS.len() - 1).max(1);
        let (a, b) = (SECTIONS[next - 1], SECTIONS[next]);
        let share = ((up - a[0]) / (b[0] - a[0])).clamp(0.0, 1.0);
        let share = share * share * (3.0 - 2.0 * share);
        let [_, wide, deep, behind]: [f32; 4] = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * share);
        let z = low + (high - low) * up;
        (Vec3::new(0.0, backbone(z) + behind * half, z), wide * half, deep * half)
    };
    let mut lumps = Vec::new();
    const STEPS: usize = 11;
    for step in 0..STEPS {
        let [from, to] = [step, step + 1].map(|it| section(0.02 + 0.95 * it as f32 / STEPS as f32));
        let bone = nearest((from.0.z + to.0.z) * 0.5);
        lumps.push(Lump::new(from.0, to.0, [from.2, to.2], bone).flat(Vec3::X, (from.1 + to.1) / (from.2 + to.2)));
    }
    let chest = human.chest();
    for x in [-1.0, 1.0] {
        let (at, _, deep) = section(0.70);
        lumps.push(Lump::ball(at + Vec3::new(0.80 * half * x, -deep * 0.62, 0.0), 0.56 * half, nearest(at.z)));
    }
    let base = still(human.neck[0]);
    let mut limbs = Vec::new();
    for side in [LEFT, RIGHT] {
        let [shoulder, elbow, wrist] = human.arm[side].joints(&human.still);
        lumps.push(Lump::new(base + Vec3::new(0.0, 0.012, -0.045) * size, shoulder + Vec3::Z * 0.004, [0.052 * size, 0.049 * size], chest));
        let arm = human.arm[side];
        let (upper, fore) = (shoulder.distance(elbow), elbow.distance(wrist));
        let way = (wrist - elbow).normalize_or(Vec3::NEG_Z);
        let end = elbow.lerp(wrist, 0.47);
        let mut sleeve = Limb::new(
            0.003,
            vec![
                Lump::new(shoulder, elbow, [0.185 * upper, 0.152 * upper], arm.root),
                Lump::new(elbow, end + way * 0.02, [0.165 * fore, 0.135 * fore], arm.middle),
                // A cuff.
                Lump::new(end - way * 0.010, end + way * 0.02, [0.142 * fore, 0.142 * fore], arm.middle),
            ],
        );
        sleeve.cuts.push((end, way));
        limbs.push(sleeve);
    }
    let mut top = Limb::new(0.014, lumps);
    top.holes.push((Lump::new(base + Vec3::new(0.0, -0.01, -0.030), base + Vec3::Z * 0.2, [0.055 * size, 0.09 * size], chest), 0.012));
    top.cuts.push((section(0.06).0, Vec3::NEG_Z));
    let mut legs = Vec::new();
    let mut boots = Vec::new();
    for side in [LEFT, RIGHT] {
        let leg = human.leg[side];
        let [hip, knee, ankle] = leg.joints(&human.still);
        let (thigh, shin) = (hip.distance(knee), knee.distance(ankle));
        let back = |at: Vec3, by: f32| at + Vec3::Y * by;
        legs.push(Limb::new(
            0.003,
            vec![
                Lump::new(back(hip.lerp(knee, 0.02), -0.004), back(hip.lerp(knee, 0.5), -0.012), [0.218 * thigh, 0.188 * thigh], leg.root),
                Lump::new(back(hip.lerp(knee, 0.5), -0.012), knee, [0.188 * thigh, 0.142 * thigh], leg.root),
                Lump::new(knee, back(knee.lerp(ankle, 0.35), 0.016), [0.150 * shin, 0.142 * shin], leg.middle),
                Lump::new(back(knee.lerp(ankle, 0.35), 0.016), back(knee.lerp(ankle, 0.92), 0.006), [0.142 * shin, 0.108 * shin], leg.middle),
            ],
        ));
        let ball = still(human.ball[side]);
        let foot = ball.with_z(0.0).distance(ankle.with_z(0.0));
        let ahead = (ball - ankle).with_z(0.0).normalize_or(AHEAD);
        let on = |at: Vec3, z: f32| at.with_z(z * foot);
        let aside = ahead.cross(Vec3::Z);
        let mut boot = Limb::new(
            0.02,
            vec![
                Lump::new(back(knee.lerp(ankle, 0.72), 0.008), ankle, [0.30 * foot, 0.30 * foot], leg.middle),
                Lump::new(ankle, on(ankle - ahead * 0.10 * foot, 0.20), [0.30 * foot, 0.27 * foot], leg.end),
                Lump::new(on(ankle, 0.36), on(ball, 0.16), [0.30 * foot, 0.25 * foot], leg.end).flat(aside, 1.08),
                Lump::new(on(ball, 0.15), on(ball + ahead * 0.30 * foot, 0.13), [0.26 * foot, 0.22 * foot], human.ball[side]).flat(aside, 1.18),
            ],
        );
        boot.cuts.push((Vec3::ZERO, Vec3::NEG_Z));
        boots.push(boot);
    }
    let [seat, waist] = [section(-0.03), section(0.16)];
    let wide = |it: (Vec3, f32, f32)| it.1 / it.2;
    let seat = Lump::new(seat.0, waist.0, [seat.2 * 0.98, waist.2 * 0.95], human.pelvis).flat(Vec3::X, (wide(seat) + wide(waist)) * 0.5);
    let first = boots.remove(0);
    vec![
        (Stuff::Cloth, Body { trunk: top, limbs, soft: 0.03 }),
        (Stuff::Trousers, Body { trunk: Limb::new(0.0, vec![seat]), limbs: legs, soft: 0.03 }),
        (Stuff::Boot, Body { trunk: first, limbs: boots, soft: 0.0 }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use heaven_anim::{clear, mannequin};

    #[test]
    fn the_skin_of_a_pad_is_where_the_meters_say_it_is() {
        let human = mannequin::human();
        for side in [LEFT, RIGHT] {
            let hand = hand(&human, side);
            for finger in Finger::ALL {
                let pad = grasp::pad(&human, &human.still, side, finger);
                let off = hand.off(pad.at);
                assert!(off.abs() < 4e-4, "{side} {finger:?}: {:.2} mm", off * 1000.0);
            }
        }
    }

    #[test]
    fn every_point_goes_along_with_bones_that_belong_together() {
        let human = mannequin::human();
        let figure = Figure::of(&human, Marks::default());
        let points: usize = figure.net.iter().map(|it| it.1.points.len()).sum();
        assert_eq!(points, figure.shares.len());
        assert!((20_000..400_000).contains(&points), "{points}");
        for shares in &figure.shares {
            assert!((shares.iter().map(|it| it.1).sum::<f32>() - 1.0).abs() < 1e-4);
            assert_eq!(rows(shares).1.iter().map(|it| u32::from(*it)).sum::<u32>(), 65535);
        }
        assert!(figure.net.iter().all(|it| !it.1.triangles.is_empty()), "she has all her parts");
        figure.blobs(&human).unwrap();
    }

    /// Metres of the longest edge of each part, in the mesh as `at` places its points.
    fn longest(figure: &Figure, at: &dyn Fn(usize, Vec3) -> Vec3) -> Vec<(Stuff, f32)> {
        let mut first = 0;
        let mut out = Vec::new();
        for (stuff, net) in &figure.net {
            let points: Vec<Vec3> = net.points.iter().enumerate().map(|(index, it)| at(first + index, *it)).collect();
            let edges = net.triangles.iter().flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)]);
            out.push((*stuff, edges.map(|(a, b)| points[*a as usize].distance(points[*b as usize])).fold(0.0, f32::max)));
            first += net.points.len();
        }
        out
    }

    #[test]
    fn no_point_is_left_behind_when_she_moves() {
        let case = crate::case::Case::open("pinch_from_box").unwrap();
        let moment = case.played.at(1.2);
        for (person, posed) in case.played.people.iter().zip(&moment.people) {
            let figure = Figure::of(&person.human, person.marks);
            let matrices = Figure::matrices(&person.human, posed);
            // As shaders/deform.slang does it.
            let moved = |index: usize, at: Vec3| {
                let (bones, shares) = rows(&figure.shares[index]);
                let some = bones.into_iter().zip(shares).take_while(|it| it.1 > 0);
                some.map(|(bone, share)| matrices[usize::from(bone)].transform_point3(at) * (f32::from(share) / 65535.0)).sum()
            };
            for ((stuff, still), (_, now)) in longest(&figure, &|_, at| at).into_iter().zip(longest(&figure, &moved)) {
                assert!(still < 0.03, "{stuff:?} has an edge of {:.0} mm at rest", still * 1000.0);
                assert!(now < 0.05, "{stuff:?} has an edge of {:.0} mm in {}", now * 1000.0, person.name);
            }
        }
    }

    #[test]
    fn her_skin_lies_around_her_hand_shape() {
        let human = mannequin::human();
        let hand = hand(&human, LEFT);
        let shape = HandShape::of(&human, &human.still, LEFT);
        let mut off: Vec<f32> = hand
            .net(0.003)
            .points
            .iter()
            .map(|at| {
                let point = clear::Pill::new(*at, *at, 0.0);
                Finger::ALL.into_iter().flat_map(|it| shape.finger(it)).chain(shape.palm()).map(|pill| clear::pills(&point, pill)).fold(f32::MAX, f32::min)
            })
            .collect();
        off.sort_by(f32::total_cmp);
        // Nothing of the drawn hand lies deep in the measured one.
        assert!(off[off.len() / 100] > -0.0035, "{}", off[off.len() / 100]);
    }
}
