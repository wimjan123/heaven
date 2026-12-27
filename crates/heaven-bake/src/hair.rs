//! Raw hair to strands that a card can place from a few simulated guides.
//!
//! [`bake`] gives what is drawn, in the space of the hair itself. [`bake_on`] also finds the skin under every root and what
//! the hair falls on, which takes a wearer.

use std::f32::consts::FRAC_PI_2;

use anyhow::{Context, Result, ensure};
use glam::{Affine3A, IVec3, Vec3};
use heaven_asset::{
    blob::Blobs,
    pack::{Guides, Hair, HairFeel, Limb, Strand, StrandGroup, StrandPoint},
    raw,
};
use rayon::prelude::*;

use crate::{
    axes,
    cloth::{Body, needed, on_triangle},
    fit::Fit,
};

/// Points of a guide.
const EACH: usize = 12;
/// How far the drawn strand may lie from the one that was grown, in metres.
const FINE: f32 = 0.00015;
/// Bytes on the card for one hairstyle. A style that needs more is drawn a little less fine.
const MOST: usize = 16_000_000;
/// A strand that moves has at least this many points along the length of its guide, or it could not bend with it.
const BENDS: f32 = 9.0;
/// Hair stays this far from the skin, unless it was grown closer.
const GAP: f32 = 0.004;
/// Strands longer than this hang from the head instead of the skin, which is nowhere quite as stiff as the bone.
const SHORT: f32 = 0.03;
/// Hair shorter than this goes along with the head, in metres. It is too light to bend, and its guides would be links of a
/// millimetre that fold over into a tuft on the crown.
const STIFF: f32 = 0.05;
/// Hair that hangs is longer than this, in metres.
const HANGS: f32 = 0.1;
/// A lock may lie this far over nine tenths of the hair around it, in metres, and stands off the crown from the second number on.
const OVER: [f32; 2] = [0.004, 0.009];
/// Hair longer than this has been cut, in metres. No two hairs end at the same height, and each gets thin over its last part:
/// the most that is missing, as a share of the length and in metres, the share that gets thin, and what is left at the end.
const CUT: f32 = 0.05;
const RAGGED: [f32; 2] = [0.1, 0.012];
const THINS: f32 = 0.15;
const TIP: f32 = 0.25;
/// Where a strand is looked at to find the ones that lie beside it.
const LOOKS: usize = 5;

/// What pushes hair: a joint, the next one, and how the bones that carry its skin begin.
const PUSHES: [([&str; 2], &[&str]); 7] = [
    (["spine_04", "neck_01"], &["spine", "clavicle", "pelvis"]),
    (["neck_01", "head"], &["neck", "FACIAL", "head"]),
    (["head", "head"], &["head", "FACIAL", "neck"]),
    (["clavicle_l", "upperarm_l"], &["clavicle", "upperarm", "spine"]),
    (["clavicle_r", "upperarm_r"], &["clavicle", "upperarm", "spine"]),
    (["upperarm_l", "lowerarm_l"], &["upperarm", "lowerarm", "clavicle"]),
    (["upperarm_r", "lowerarm_r"], &["upperarm", "lowerarm", "clavicle"]),
];

/// Who wears it. Measured once, for all the hair on one head.
pub struct Wearer {
    face: Skin,
    whole: Skin,
    limbs: Vec<Limb>,
}

impl Wearer {
    /// `face` is the mesh the hair grows on, and `Strand::triangle` counts its triangles. `whole` is everything the hair can
    /// fall on: the body with the face, and what is worn over it.
    pub fn new(face: Body, whole: Body) -> Result<Self> {
        let crown = whole.points.iter().map(|p| p.z).fold(f32::MIN, f32::max);
        let limb = |([from, to], skin): &([&str; 2], &[&str])| {
            let (start, mut end) = (whole.at(from)?, whole.at(to)?);
            if end == start {
                // The head has no next joint. Its middle lies as deep under the crown as it is wide.
                end = Vec3::new(start.x, start.y, crown - 0.09);
            }
            Ok(whole.limb(whole.bone(from)?, start, end, skin))
        };
        let limbs = PUSHES.iter().map(limb).collect::<Result<_>>()?;
        // The eyes, the teeth and the lash cards are in the same mesh.
        let head = face.parts.iter().filter(|(slot, _)| slot.starts_with("head")).map(|(_, part)| part.clone()).collect::<Vec<_>>();
        Ok(Self {
            limbs,
            face: Skin::new(face, |triangle| head.is_empty() || head.iter().any(|part| part.contains(&triangle))),
            whole: Skin::new(whole, |_| true),
        })
    }
}

impl Body {
    /// Where something hangs in the bind pose: `place` against a joint, or against the whole body when `socket` is empty.
    pub fn socket(&self, socket: &str, place: &raw::Place) -> Result<Affine3A> {
        let bone = if socket.is_empty() { Affine3A::IDENTITY } else { self.places[self.bone(socket)?] };
        Ok(bone * axes::whole(place))
    }
}

/// One strand of the source.
struct Grown {
    points: Vec<Vec3>,
    /// Out of 1 of the width of its group.
    width: Vec<f32>,
    /// Metres from the root to each point.
    along: Vec<f32>,
    group: usize,
    uv: [f32; 2],
    /// Its number in the group.
    number: u32,
    moves: bool,
}

impl Grown {
    fn long(&self) -> f32 {
        *self.along.last().expect("a strand has points")
    }

    /// A blade that cuts all of them at once leaves a paper edge. `chance` is any number that stays with the strand.
    fn cut(&mut self, chance: u32) {
        let long = self.long();
        if long < CUT {
            return;
        }
        let chance = (chance >> 8) as f32 / (1u32 << 24) as f32;
        // Most of them miss little.
        let left = long - (long * RAGGED[0]).min(RAGGED[1]) * chance * chance;
        let end = self.at(left);
        let last = self.along.partition_point(|a| *a < left).clamp(1, self.points.len() - 1);
        self.points.truncate(last + 1);
        self.along.truncate(last + 1);
        self.width.truncate(last + 1);
        (self.points[last], self.along[last]) = (end, left);
        for (width, along) in self.width.iter_mut().zip(&self.along) {
            *width *= TIP + (1.0 - TIP) * ((left - along) / (left * THINS)).clamp(0.0, 1.0);
        }
    }

    fn at(&self, far: f32) -> Vec3 {
        let i = self.along.partition_point(|a| *a < far).clamp(1, self.points.len() - 1);
        let (a, b) = (self.along[i - 1], self.along[i]);
        self.points[i - 1].lerp(self.points[i], ((far - a) / (b - a).max(1e-9)).clamp(0.0, 1.0))
    }

    /// Where it is and how long, as numbers that lie close together for strands that lie beside each other. The root counts
    /// more than the tip, because two locks with roots on both sides of a parting never belong together.
    fn looks(&self) -> [Vec3; LOOKS + 1] {
        let long = self.long();
        std::array::from_fn(|k| match k {
            0 => self.points[0] * 2.0,
            LOOKS => Vec3::new(long, 0.0, 0.0),
            _ => self.at(long * k as f32 / (LOOKS - 1) as f32),
        })
    }
}

fn apart(a: &[Vec3; LOOKS + 1], b: &[Vec3; LOOKS + 1]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a.distance_squared(*b)).sum()
}

/// The hair in its own space, without skin under it. It can be drawn on a head that takes it along stiffly.
pub fn bake(raw: &Blobs) -> Result<Hair> {
    make(raw, None, None)
}

/// `place` brings it from its own space to the bind pose. See [`Body::socket`].
pub fn bake_on(raw: &Blobs, wearer: &Wearer, place: Affine3A) -> Result<Hair> {
    bake_fit(raw, wearer, place, None)
}

/// The same for hair that was grown on another head, and where it stood on that one.
pub(crate) fn bake_fit(raw: &Blobs, wearer: &Wearer, place: Affine3A, fit: Option<(&Fit, Affine3A)>) -> Result<Hair> {
    make(raw, Some((wearer, place)), fit)
}

fn make(file: &Blobs, wearer: Option<(&Wearer, Affine3A)>, fit: Option<(&Fit, Affine3A)>) -> Result<Hair> {
    ensure!(file.kind() == "hair", "it holds {}, not hair", file.kind());
    let head: raw::Hair = file.header()?;
    let mut strands = grown(file, &head)?;
    if let Some((fit, there)) = fit {
        // What hangs from a joint goes to the skin of the other head, over to hers, and back to her joint. The rest is in one space.
        let back = if there == Affine3A::IDENTITY { there } else { wearer.map_or(there, |(_, place)| place).inverse() };
        let over = |mut it: Grown| {
            it.points.iter_mut().for_each(|at| *at = there.transform_point3(*at));
            let grows = fit.strand(&mut it.points);
            it.points.iter_mut().for_each(|at| *at = back.transform_point3(*at));
            grows.then_some(it)
        };
        strands = strands.into_par_iter().filter_map(over).collect();
        ensure!(!strands.is_empty(), "none of it grows on the head it was made for");
    }
    comb(&mut strands);
    let looks: Vec<_> = strands.par_iter().map(Grown::looks).collect();
    let moving: Vec<usize> = (0..strands.len()).filter(|i| strands[*i].moves).collect();
    // A few hundred show every lock. More only cost time, because the strands between them follow three at once.
    let many = ((moving.len() as f32).sqrt() * 0.75).ceil() as usize;
    let chosen = spread(&moving, &looks, many.next_multiple_of(8).min(moving.len()));
    let guides = guides(&strands, &chosen, &looks, wearer)?;

    let follow: Vec<([u16; 3], [u8; 3], f32)> = (0..strands.len())
        .into_par_iter()
        .map(|i| if strands[i].moves { shares(&looks[i], &chosen, &looks, &strands) } else { ([0; 3], [0; 3], 1.0) })
        .collect();
    let fine = |fine: f32| -> Vec<Vec<usize>> {
        let kept = |(strand, (_, _, long)): (&Grown, &([u16; 3], [u8; 3], f32))| keep(strand, fine, if strand.moves { long / BENDS } else { f32::INFINITY });
        strands.par_iter().zip(&follow).map(kept).collect()
    };
    let mut kept = fine(FINE);
    for times in [1.5, 2.5, 4.0, 7.0] {
        if kept.iter().map(Vec::len).sum::<usize>() * size_of::<StrandPoint>() + strands.len() * size_of::<Strand>() <= MOST {
            break;
        }
        kept = fine(FINE * times);
    }

    let order = order(&strands);
    let under: Vec<(u32, [u16; 2])> = order
        .par_iter()
        .map(|i| {
            let strand = &strands[*i];
            let (Some((wearer, place)), true) = (wearer, strand.long() < SHORT) else { return (u32::MAX, [0; 2]) };
            let [root, tip] = [0, strand.points.len() - 1].map(|k| place.transform_point3(strand.points[k]));
            wearer.face.under(root, tip - root)
        })
        .collect();
    let mut out = Hair { feel: feel(&head), groups: vec![], strands: vec![], points: vec![], guides };
    for (number, group) in head.groups.iter().enumerate() {
        let first = out.strands.len() as u32;
        for (i, (triangle, place)) in order.iter().zip(&under).filter(|(i, _)| strands[**i].group == number) {
            let (strand, kept) = (&strands[*i], &kept[*i]);
            let root = strand.points[0];
            let span = kept.iter().map(|k| (strand.points[*k] - root).abs().max_element()).fold(1e-6, f32::max);
            let (guides, shares, long) = follow[*i];
            out.strands.push(Strand {
                root: root.into(),
                span,
                triangle: *triangle,
                place: *place,
                first: out.points.len() as u32,
                root_uv: strand.uv.map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16),
                guides,
                seed: scatter(strand.number, number as u32) as u16,
                shares,
                count: kept.len() as u8,
            });
            out.points.extend(kept.iter().map(|k| StrandPoint {
                step: ((strand.points[*k] - root) / span * 32767.0).round().to_array().map(|v| v as i16),
                along: (strand.along[*k] / long * 255.0).round().min(255.0) as u8,
                width: (strand.width[*k] * 255.0).round().clamp(0.0, 255.0) as u8,
            }));
        }
        out.groups.push(StrandGroup {
            name: group.name.clone(),
            material: group.material.clone(),
            first,
            count: out.strands.len() as u32 - first,
            width: group.width * axes::UNIT,
        });
    }
    Ok(out)
}

fn grown(file: &Blobs, head: &raw::Hair) -> Result<Vec<Grown>> {
    let mut out = vec![];
    for (number, group) in head.groups.iter().enumerate() {
        let name = |part: &str| format!("g{number}_{part}");
        let points: &[[f32; 3]] = file.get(&name("points"))?;
        let (first, radius): (&[u32], &[f32]) = (file.get(&name("first"))?, file.get(&name("radius"))?);
        let uv: &[[f32; 2]] = if file.has(&name("root_uv")) { file.get(&name("root_uv"))? } else { &[] };
        let begin = out.len();
        for (i, range) in first.windows(2).enumerate() {
            let range = range[0] as usize..range[1] as usize;
            let points: Vec<Vec3> = points[range.clone()].iter().map(|p| axes::point(*p)).collect();
            if points.len() < 2 {
                continue;
            }
            let mut along = vec![0.0];
            for pair in points.windows(2) {
                along.push(along[along.len() - 1] + pair[0].distance(pair[1]));
            }
            let long = along[along.len() - 1];
            if long < 1e-5 {
                continue;
            }
            // How it thins from root to tip comes later, because every person can change that.
            let width = radius[range].iter().map(|r| 2.0 * r / group.source_width.max(1e-9)).collect();
            let mut it = Grown { width, along, group: number, uv: uv.get(i).copied().unwrap_or_default(), number: i as u32, moves: false, points };
            it.cut(scatter(i as u32, number as u32 + 31));
            out.push(it);
        }
        // Whoever made a style says what of it swings. What hangs swings too, also when it was turned off for Unreal's solver:
        // half a head of hair that stays behind leaves holes when she bends over.
        let moves = group.physics["SolverSettings"]["EnableSimulation"].as_bool().unwrap_or(false) || hangs(&out[begin..]);
        out[begin..].iter_mut().for_each(|it| it.moves = moves && it.long() > STIFF);
    }
    ensure!(!out.is_empty(), "it has no strands");
    Ok(out)
}

/// Whether most of it is long and ends far below its root. Short hair, a bun and a braid around the head do not.
fn hangs(strands: &[Grown]) -> bool {
    let down = |it: &&Grown| it.long() > HANGS && it.points[0].z - it.points[it.points.len() - 1].z > it.long() * 0.55;
    strands.iter().filter(down).count() * 2 > strands.len()
}

/// Lay down what stands in a loop over the crown or sticks out beside a shoulder. The locks of a grown style go their way by
/// chance, and one in a hundred ends up centimetres beside all others. Someone who leans over a lens has that one right in the
/// middle of the picture. Only hair that hangs is combed, so what was meant to stand stays.
///
/// The hair is measured from a line that goes down from the middle of the head: over it by the angle, and beside it by the height.
fn comb(strands: &mut [Grown]) {
    const AROUND: usize = 72;
    /// Rows of 5 degrees over the middle of the head, and of 2 centimetres below it.
    const OVER_IT: usize = 18;
    const BELOW: usize = 32;
    const UP: usize = BELOW + OVER_IT;
    if !strands.iter().any(|it| it.moves) || !hangs(strands) {
        return;
    }
    let roots = strands.iter().map(|it| it.points[0]).sum::<Vec3>() / strands.len() as f32;
    let top = strands.iter().map(|it| it.points[0].z).fold(f32::MIN, f32::max);
    let middle = roots.with_z(top - 0.1);
    let part = |p: Vec3| {
        let from = middle.with_z(middle.z.min(p.z));
        let way = p - from;
        let around = (way.y.atan2(way.x) / std::f32::consts::TAU + 0.5) * AROUND as f32;
        let far = way.length().max(1e-6);
        let up = if p.z < middle.z {
            BELOW as f32 - (middle.z - p.z) / 0.02
        } else {
            BELOW as f32 + (way.z / far).clamp(0.0, 1.0).asin() / FRAC_PI_2 * OVER_IT as f32
        };
        (from, around, up.max(0.0), far)
    };
    let mut boxes = vec![vec![]; AROUND * UP];
    for p in strands.iter().step_by(strands.len().div_ceil(6000)).flat_map(|it| &it.points) {
        let (_, a, u, far) = part(*p);
        boxes[(u as usize).min(UP - 1) * AROUND + a as usize % AROUND].push(far);
    }
    // Over a shoulder lies little hair, so more of what is beside it has to say how far hair goes there.
    let wide = |u: usize| if u < BELOW - 4 { 8 } else { 2 };
    let high: Vec<f32> = (0..AROUND * UP)
        .into_par_iter()
        .map(|i| {
            let (a, u) = (i % AROUND, i / AROUND);
            let wide = wide(u);
            let rows = u.saturating_sub(2)..(u + 3).min(UP);
            let mut all: Vec<f32> =
                rows.flat_map(|u| (0..=2 * wide).map(move |k| u * AROUND + (a + AROUND + k - wide) % AROUND)).flat_map(|i| boxes[i].iter().copied()).collect();
            if all.len() < 100 {
                return f32::INFINITY;
            }
            let at = all.len() * 9 / 10;
            *all.select_nth_unstable_by(at, f32::total_cmp).1
        })
        .collect();
    let smooth = |a: f32, u: f32| {
        let (a, u) = (a - 0.5 + AROUND as f32, (u - 0.5).clamp(0.0, UP as f32 - 1.001));
        let at = |i: usize, k: usize| high[(u as usize + k) * AROUND + (a as usize + i) % AROUND];
        let row = |k: usize| at(0, k) + (at(1, k) - at(0, k)) * a.fract();
        row(0) + (row(1) - row(0)) * u.fract()
    };
    strands.par_iter_mut().for_each(|strand| {
        for p in &mut strand.points[1..] {
            let (from, a, u, far) = part(*p);
            // Waves need room where hair hangs free.
            let [free, most] = OVER.map(|it| it * (1.0 + 3.0 * ((BELOW as f32 + 4.0 - u) / 6.0).clamp(0.0, 1.0)));
            let over = far - smooth(a, u) - free;
            // No number where too little hair is around to say.
            if over > 0.0 {
                let room = most - free;
                *p = from + (*p - from) * ((far - over + room * (1.0 - (-over / room).exp())) / far);
            }
        }
        for i in 1..strand.points.len() {
            strand.along[i] = strand.along[i - 1] + strand.points[i].distance(strand.points[i - 1]);
        }
    });
}

/// Convert the unitless angular spring settings from Unreal. The factor keeps locks together during head motion.
/// Below 1500, even a walking step could lift a loosely held lock.
fn feel(head: &raw::Hair) -> HairFeel {
    let moving = |g: &&raw::HairGroup| g.physics["SolverSettings"]["EnableSimulation"].as_bool() == Some(true);
    let physics = head.groups.iter().find(moving).map(|g| &g.physics);
    let get = |path: [&str; 3], otherwise: f32| {
        let value = physics.and_then(|p| path.iter().filter(|key| !key.is_empty()).try_fold(p, |value, key| value.get(key)));
        value.and_then(serde_json::Value::as_f64).map_or(otherwise, |v| v as f32)
    };
    HairFeel {
        shape: 3000.0 + 1200.0 * get(["MaterialConstraints", "BendConstraint", "BendStiffness"], 0.01),
        calm: 16.0 + 20.0 * get(["MaterialConstraints", "BendConstraint", "BendDamping"], 0.01),
        drag: 0.5 + 3.0 * get(["ExternalForces", "AirDrag", ""], 0.1),
        cling: 12.0,
        friction: 0.3,
        // Some styles weigh less in Unreal, to keep its solver calm. Light hair floats beside a head that bends over.
        weight: 1.0,
    }
}

/// Numbers that look like chance but are the same on every computer.
fn scatter(a: u32, b: u32) -> u32 {
    let mut x = a.wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B) ^ 0x5BD1_E995;
    for _ in 0..2 {
        x = (x ^ (x >> 15)).wrapping_mul(0x2C1B_3C6D);
        x = (x ^ (x >> 12)).wrapping_mul(0x297A_2D39);
    }
    x ^ (x >> 15)
}

/// An order in which the first tenth is an even tenth of the whole head: neighbours on the scalp are numbered along a curve,
/// and every step jumps over the same large part of it.
fn order(strands: &[Grown]) -> Vec<usize> {
    let cell = |p: Vec3| {
        let [x, y, z] = ((p + 4.0) * 200.0).to_array().map(|v| v as u32);
        (0..11).map(|bit| ((x >> bit & 1) << (3 * bit) | (y >> bit & 1) << (3 * bit + 1)) as u64 | ((z >> bit & 1) as u64) << (3 * bit + 2)).sum::<u64>()
    };
    let mut along: Vec<usize> = (0..strands.len()).collect();
    along.sort_by_key(|i| (strands[*i].group, cell(strands[*i].points[0]), scatter(*i as u32, 7)));
    let mut out = Vec::with_capacity(along.len());
    for group in along.chunk_by(|a, b| strands[*a].group == strands[*b].group) {
        let many = group.len();
        let mut ranks: Vec<usize> = (0..many).collect();
        // Turned around bits spread evenly over a row of any length.
        ranks.sort_by_key(|i| (*i as u32).reverse_bits());
        out.extend(ranks.into_iter().map(|i| group[i]));
    }
    out
}

/// Choose `many` strands that differ most from each other, and move each to the middle of the strands around it.
fn spread(from: &[usize], looks: &[[Vec3; LOOKS + 1]], many: usize) -> Vec<usize> {
    if from.is_empty() || many == 0 {
        return vec![];
    }
    let mut chosen = vec![from[0]];
    let mut far = vec![f32::INFINITY; from.len()];
    while chosen.len() < many {
        let last = &looks[chosen[chosen.len() - 1]];
        far.par_iter_mut().zip(from).for_each(|(far, i)| *far = far.min(apart(&looks[*i], last)));
        // The very strangest strands are flyaways. One that stands for many is worth more than one that stands alone.
        let mut order: Vec<usize> = (0..from.len()).collect();
        let (_, at, _) = order.select_nth_unstable_by(from.len() - 1 - from.len() / 400, |a, b| far[*a].total_cmp(&far[*b]).then(a.cmp(b)));
        chosen.push(from[*at]);
    }
    for _ in 0..4 {
        let nearest = |i: &usize| {
            (0..chosen.len()).min_by(|a, b| apart(&looks[*i], &looks[chosen[*a]]).total_cmp(&apart(&looks[*i], &looks[chosen[*b]]))).expect("there are guides")
        };
        let of: Vec<usize> = from.par_iter().map(nearest).collect();
        let mut middles = vec![([Vec3::ZERO; LOOKS + 1], 0.0f32); chosen.len()];
        for (i, k) in from.iter().zip(&of) {
            middles[*k].0.iter_mut().zip(&looks[*i]).for_each(|(sum, look)| *sum += *look);
            middles[*k].1 += 1.0;
        }
        let middle = |k: usize| middles[k].0.map(|sum| sum / middles[k].1.max(1.0));
        let mut best = vec![(f32::INFINITY, 0usize); chosen.len()];
        for (i, k) in from.iter().zip(&of) {
            let far = apart(&looks[*i], &middle(*k));
            if far < best[*k].0 {
                best[*k] = (far, *i);
            }
        }
        chosen.iter_mut().zip(best).filter(|(_, (far, _))| far.is_finite()).for_each(|(chosen, (_, i))| *chosen = i);
    }
    chosen
}

/// The three closest guides, how much each one counts, and how long they are together.
fn shares(look: &[Vec3; LOOKS + 1], chosen: &[usize], looks: &[[Vec3; LOOKS + 1]], strands: &[Grown]) -> ([u16; 3], [u8; 3], f32) {
    let mut best = [(f32::INFINITY, 0u16); 3];
    for (k, i) in chosen.iter().enumerate() {
        let far = apart(look, &looks[*i]);
        if far < best[2].0 {
            best[2] = (far, k as u16);
            best.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
    }
    let raw = best.map(|(far, _)| if far.is_finite() { 1.0 / (far + 1e-6) } else { 0.0 });
    let sum: f32 = raw.iter().sum();
    let mut out = raw.map(|r| (r / sum * 255.0).round() as u8);
    out[0] = (255 - u32::from(out[1]) - u32::from(out[2])) as u8;
    let long = best.iter().zip(out).map(|((_, k), share)| strands[chosen[*k as usize]].long() * f32::from(share) / 255.0).sum();
    (best.map(|(_, k)| k), out, long)
}

/// The points of a strand that are worth drawing: no line between two of them is longer than `most`, and none of the points
/// that are left out lies further than `fine` from it.
fn keep(strand: &Grown, fine: f32, most: f32) -> Vec<usize> {
    let mut out = vec![0];
    let mut open = vec![(0, strand.points.len() - 1)];
    while let Some((a, b)) = open.pop() {
        let (from, to) = (strand.points[a], strand.points[b]);
        let off = |i: usize| {
            let t = ((strand.points[i] - from).dot(to - from) / from.distance_squared(to).max(1e-18)).clamp(0.0, 1.0);
            strand.points[i].distance(from.lerp(to, t))
        };
        let worst = (a + 1..b).max_by(|i, k| off(*i).total_cmp(&off(*k)));
        let split = match worst {
            Some(i) if off(i) > fine => Some(i),
            Some(_) if strand.along[b] - strand.along[a] > most => {
                let middle = (strand.along[a] + strand.along[b]) / 2.0;
                Some(strand.along.partition_point(|x| *x < middle).clamp(a + 1, b - 1))
            }
            _ => None,
        };
        match split {
            Some(i) => open.extend([(i, b), (a, i)]),
            None => out.push(b),
        }
    }
    // Where it begins to get thin, or it would do so from its last bend on.
    if strand.long() > CUT {
        let thins = strand.along.partition_point(|x| *x < strand.long() * (1.0 - THINS));
        if let Err(at) = out.binary_search(&thins) {
            out.insert(at, thins);
        }
    }
    out.truncate(255);
    out
}

/// The line a lock follows, without its waves. Those stay in the drawn strands, which turn along with the line.
fn line(strand: &Grown) -> [Vec3; EACH] {
    let mut out: [Vec3; EACH] = std::array::from_fn(|k| strand.at(strand.long() * k as f32 / (EACH - 1) as f32));
    for _ in 0..3 {
        let was = out;
        for k in 1..EACH - 1 {
            out[k] = was[k] * 0.5 + (was[k - 1] + was[k + 1]) * 0.25;
        }
    }
    out
}

fn guides(strands: &[Grown], chosen: &[usize], looks: &[[Vec3; LOOKS + 1]], wearer: Option<(&Wearer, Affine3A)>) -> Result<Guides> {
    let points: Vec<Vec3> = chosen.iter().flat_map(|i| line(&strands[*i])).collect();
    let near = (0..chosen.len())
        .map(|a| {
            let mut others: Vec<(f32, u16)> = (0..chosen.len()).filter(|b| *b != a).map(|b| (apart(&looks[chosen[a]], &looks[chosen[b]]), b as u16)).collect();
            others.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            std::array::from_fn(|k| others.get(k).map_or(a as u16, |(_, b)| *b))
        })
        .collect();
    let mut out = Guides { each: EACH, points: points.iter().map(|p| (*p).into()).collect(), near, ..Default::default() };
    let Some((Wearer { whole: skin, limbs, .. }, place)) = wearer.filter(|_| !chosen.is_empty()) else { return Ok(out) };
    let whole = &skin.body;
    let worn: Vec<Vec3> = points.iter().map(|p| place.transform_point3(*p)).collect();
    // The scalp moves with the head, but a hairline goes a little along with the brows.
    let roots: Vec<([u16; 8], [f32; 8])> = worn
        .iter()
        .step_by(EACH)
        .map(|root| {
            let found = skin.near(*root).with_context(|| format!("the root at {root} is not on the skin"))?;
            let strongest = (0..3).max_by(|a, b| found.share[*a].total_cmp(&found.share[*b])).expect("three corners");
            let corner = whole.triangles[found.triangle as usize][strongest] as usize;
            Ok((whole.joints[corner], whole.weights[corner]))
        })
        .collect::<Result<_>>()?;
    let (mut joints, weights): (Vec<_>, Vec<_>) = roots.into_iter().unzip();
    let also: Vec<usize> = PUSHES.iter().map(|([joint, _], _)| whole.bone(joint)).collect::<Result<_>>()?;
    let (bones, kept) = needed(&whole.bones, &mut joints, &weights, &also);
    out.limbs = limbs.iter().map(|limb| Limb { joint: kept[&(limb.joint as usize)] as u32, ..*limb }).collect();
    out.gap = worn.par_iter().map(|p| skin.near(*p).map_or(GAP, |found| found.clear.min(GAP))).collect();
    out.bones = bones;
    let rows = glam::Mat4::from(place).transpose();
    out.place = [rows.x_axis, rows.y_axis, rows.z_axis].map(Into::into);
    out.joints = joints;
    out.weights = weights;
    Ok(out)
}

/// The skin in small boxes, to find the triangle under each of a hundred thousand roots.
pub(crate) struct Skin {
    body: Body,
    boxes: std::collections::HashMap<IVec3, Vec<u32>>,
}

const BOX: f32 = 0.01;

impl Skin {
    /// Only of the triangles that are `wanted`.
    pub(crate) fn new(body: Body, wanted: impl Fn(u32) -> bool) -> Self {
        let mut boxes: std::collections::HashMap<IVec3, Vec<u32>> = Default::default();
        for (i, t) in body.triangles.iter().enumerate().filter(|(i, _)| wanted(*i as u32)) {
            let [a, b, c] = t.map(|k| body.points[k as usize]);
            let (low, high) = ((a.min(b).min(c) / BOX).floor().as_ivec3(), (a.max(b).max(c) / BOX).floor().as_ivec3());
            for x in low.x..=high.x {
                for y in low.y..=high.y {
                    for z in low.z..=high.z {
                        boxes.entry(IVec3::new(x, y, z)).or_default().push(i as u32);
                    }
                }
            }
        }
        Self { body, boxes }
    }

    /// The closest place on it within a few centimetres.
    pub(crate) fn closest(&self, p: Vec3) -> Option<Vec3> {
        let found = self.near(p)?;
        let [a, b, c] = self.body.triangles[found.triangle as usize].map(|k| self.body.points[k as usize]);
        Some(on_triangle(p, a, b, c).0)
    }

    /// The closest skin within a few centimetres.
    fn near(&self, p: Vec3) -> Option<Found> {
        self.near_facing(p, Vec3::ZERO)
    }

    /// The same, but skin that looks away from `way` seems four times as far.
    fn near_facing(&self, p: Vec3, way: Vec3) -> Option<Found> {
        let at = (p / BOX).floor().as_ivec3();
        let mut best: Option<Found> = None;
        for reach in 0..5i32 {
            for x in -reach..=reach {
                for y in -reach..=reach {
                    for z in -reach..=reach {
                        // Only the boxes that the last round did not have.
                        if x.abs().max(y.abs()).max(z.abs()) < reach {
                            continue;
                        }
                        for t in self.boxes.get(&(at + IVec3::new(x, y, z))).into_iter().flatten() {
                            let [a, b, c] = self.body.triangles[*t as usize].map(|k| self.body.points[k as usize]);
                            let (on, share) = on_triangle(p, a, b, c);
                            let out = (b - a).cross(c - a).normalize_or_zero();
                            let far = on.distance(p) * if out.dot(way) < 0.0 { 4.0 } else { 1.0 };
                            let facing = (p - on).dot(out);
                            // On a shared edge the triangle that looks at the point the most knows which side it is on.
                            if best.as_ref().is_none_or(|b| far < b.clear.abs() - 1e-6 || (far < b.clear.abs() + 1e-6 && facing.abs() > b.facing.abs())) {
                                best = Some(Found { triangle: *t, share, clear: far.copysign(facing), facing });
                            }
                        }
                    }
                }
            }
            if best.as_ref().is_some_and(|b| b.clear.abs() < reach as f32 * BOX) {
                break;
            }
        }
        best
    }

    /// The skin that hair grows on. The inside of a lid lies as close to a lash as the edge it grows on, and hair grows out of skin.
    fn under(&self, root: Vec3, way: Vec3) -> (u32, [u16; 2]) {
        // In the order of the baked mesh, see `Body::triangles`.
        self.near_facing(root, way).map_or((u32::MAX, [0; 2]), |found| (found.triangle, [found.share.z, found.share.y].map(|s| (s * 65535.0).round() as u16)))
    }
}

struct Found {
    triangle: u32,
    /// Shares of its corners.
    share: Vec3,
    /// How far the point is outside the skin. Below zero is inside.
    clear: f32,
    facing: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strand(points: Vec<Vec3>, moves: bool) -> Grown {
        let mut along = vec![0.0];
        for pair in points.windows(2) {
            along.push(along[along.len() - 1] + pair[0].distance(pair[1]));
        }
        Grown { width: vec![1.0; points.len()], along, group: 0, uv: [0.0; 2], number: 0, moves, points }
    }

    /// Long hair around a head of 10 cm, from the crown down over the sides.
    fn head_of_hair() -> Vec<Grown> {
        let one = |i: usize| {
            let around = i as f32 * 2.399;
            let at = |k: usize| {
                let down = k as f32 / 23.0 * 0.4;
                let angle = 0.3 + (down / 0.1).min(1.3);
                let over = 0.1 + 0.002 * (i % 5) as f32;
                let out = Vec3::new(around.cos() * angle.sin(), around.sin() * angle.sin(), angle.cos()) * over;
                out - Vec3::Z * (down - 0.13).max(0.0)
            };
            strand((0..24).map(at).collect(), true)
        };
        (0..2000).map(one).collect()
    }

    fn highest(hair: &[Grown]) -> f32 {
        hair.iter().flat_map(|it| &it.points).map(|p| p.z).fold(f32::MIN, f32::max)
    }

    #[test]
    fn a_comb_lays_down_the_lock_that_stands_and_nothing_else() {
        let (calm, mut wild) = (head_of_hair(), head_of_hair());
        for it in wild.iter_mut().take(8) {
            for p in &mut it.points[2..10] {
                *p *= 1.3;
            }
        }
        // The others lie 100 to 108 mm from the middle.
        assert!(wild[0].points[4].length() > 0.108 + OVER[1] + 0.01, "the test has a lock that stands");
        comb(&mut wild);
        assert!(wild[0].points[4].length() < 0.108 + OVER[1] + 0.001, "it still stands {:.0} mm over the others", (wild[0].points[4].length() - 0.108) * 1e3);
        let moved = wild.iter().zip(&calm).skip(8).flat_map(|(a, b)| a.points.iter().zip(&b.points)).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
        assert!(moved < 0.004, "hair that lay well moved {:.1} mm", moved * 1e3);
        assert!(highest(&wild) < highest(&calm) + 0.012);
    }

    #[test]
    fn what_stands_up_does_not_hang() {
        let up: Vec<Grown> = (0..50).map(|i| strand((0..10).map(|k| Vec3::new(i as f32 * 1e-3, 0.0, k as f32 * 0.02)).collect(), false)).collect();
        assert!(!hangs(&up) && hangs(&head_of_hair()));
    }

    #[test]
    fn a_cut_leaves_soft_ends_and_short_hair_alone() {
        let line = |long: f32| strand((0..11).map(|k| Vec3::NEG_Z * long * k as f32 / 10.0).collect(), true);
        let mut ends: Vec<f32> = (0..200)
            .map(|i| {
                let mut it = line(0.3);
                it.cut(scatter(i, 31));
                assert!(it.width.last().is_some_and(|w| *w < 0.3) && it.width[0] == 1.0);
                it.long()
            })
            .collect();
        ends.sort_by(f32::total_cmp);
        assert!(ends[0] > 0.3 - RAGGED[1] - 1e-4 && ends[199] - ends[0] > 0.005);
        let mut lash = line(0.01);
        lash.cut(5);
        assert!(lash.width.iter().all(|w| *w == 1.0) && (lash.long() - 0.01).abs() < 1e-6);
    }
}
