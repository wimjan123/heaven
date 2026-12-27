//! Classify visible clothing intersections and stretching during motion:
//!
//! * `through`: what lies under a piece at rest comes out of it, such as a knee through an apron.
//! * `into`: what is outside at rest goes in, such as a hand into a skirt.
//! * `off`: something that is sewn on leaves what it lies on.
//! * `torn`: the cloth gets longer than it was.
//! * `pulled`: it already stands far longer than it was sewn when she stands still, as where something juts out.
//!
//! Only what somebody could see counts, and `patch` says how much of it shows at the worst moment.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use rayon::prelude::*;
use serde::Serialize;

use super::near::{Hit, Near, ways};

/// Metres. Further than this nothing belongs together, and this close to an edge nothing is covered.
const FAR: f32 = 0.14;
const EDGE: f32 = 0.008;
/// Cloth between two legs gets longer with every step and nobody sees that. From so many times its length on it looks like a rag.
const STRETCHED: f32 = 2.2;
/// Under one piece at most so many points are looked at. Skin has many more than cloth, and a part of them says the same.
const MANY: usize = 6000;

/// Centimetres that nobody minds.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub struct Limits {
    pub through: f32,
    pub into: f32,
    pub off: f32,
    pub torn: f32,
    pub pulled: f32,
}

/// Skin or a piece, as it lies at rest. The skin comes first, and then everything from there outwards.
pub struct Layer {
    pub name: String,
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// 0 for the cloth itself, and more for what is sewn on.
    pub sewn_on: Vec<u8>,
    /// Where the points were when it was sewn, on another body. Nothing for skin.
    pub sewn: Vec<Vec3>,
    /// The joint that each point follows the most, and whether that is a forearm or a hand.
    pub joints: Vec<String>,
    pub hand: Vec<bool>,
    pub covers_fingers: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Fault {
    pub kind: &'static str,
    pub piece: String,
    pub other: String,
    pub cm: f32,
    /// Square centimetres that show at the worst moment.
    pub patch: f32,
    pub at: String,
    #[serde(rename = "where")]
    pub place: String,
    pub moments: u32,
}

/// One point for each spot of the cloth, with its surface.
struct Shell {
    /// The points of the layer that stand for a spot.
    points: Vec<u32>,
    area: Vec<f32>,
    /// Triangles between spots, as places in `points`.
    triangles: Vec<[u32; 3]>,
    /// Whether each side of a triangle is an end of the cloth, and the spots there.
    rim: Vec<[bool; 3]>,
    ends: Vec<u32>,
    sides: Vec<[u32; 2]>,
    long: Vec<f32>,
    middles: Vec<Vec3>,
    /// What is sewn on: points of the layer.
    extra: Vec<u32>,
}

impl Shell {
    fn of(it: &Layer) -> Self {
        let mut spots: HashMap<[i32; 3], u32> = HashMap::new();
        let (mut points, mut triangles) = (Vec::new(), Vec::new());
        for t in it.triangles.iter().filter(|t| t.iter().all(|i| it.sewn_on[*i as usize] == 0)) {
            let mut own = t.map(|i| {
                *spots.entry((it.points[i as usize] * 1e5).round().as_ivec3().to_array()).or_insert_with(|| {
                    points.push(i);
                    points.len() as u32 - 1
                })
            });
            let [a, b, c] = t.map(|i| it.points[i as usize]);
            if (b - a).cross(c - a).dot(t.iter().map(|i| it.normals[*i as usize]).sum()) < 0.0 {
                own.swap(1, 2);
            }
            if own[0] != own[1] && own[1] != own[2] && own[2] != own[0] {
                triangles.push(own);
            }
        }
        let at = |k: u32| it.points[points[k as usize] as usize];
        let mut uses: HashMap<[u32; 2], u32> = HashMap::new();
        let side = |t: &[u32; 3], k: usize| {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            [a.min(b), a.max(b)]
        };
        triangles.iter().for_each(|t| (0..3).for_each(|k| *uses.entry(side(t, k)).or_default() += 1));
        let rim: Vec<[bool; 3]> = triangles.iter().map(|t| std::array::from_fn(|k| uses[&side(t, k)] == 1)).collect();
        let mut ends: Vec<u32> =
            triangles.iter().zip(&rim).flat_map(|(t, rim)| (0..3).filter(|k| rim[*k]).flat_map(|k| side(t, k)).collect::<Vec<_>>()).collect();
        ends.sort_unstable();
        ends.dedup();
        let mut area = vec![0.0; points.len()];
        for t in &triangles {
            let [a, b, c] = t.map(at);
            t.iter().for_each(|k| area[*k as usize] += (b - a).cross(c - a).length() / 6.0 * 1e4);
        }
        let mut sides: Vec<[u32; 2]> = uses.into_keys().collect();
        sides.sort_unstable();
        let used: HashSet<u32> = it.triangles.iter().flatten().copied().filter(|i| it.sewn_on[*i as usize] > 0).collect();
        let mut extra: Vec<u32> = used.into_iter().collect();
        extra.sort_unstable();
        Self {
            long: sides.iter().map(|[a, b]| at(*a).distance(at(*b))).collect(),
            middles: triangles.iter().map(|t| t.map(at).iter().sum::<Vec3>() / 3.0).collect(),
            points,
            area,
            triangles,
            rim,
            ends,
            sides,
            extra,
        }
    }

    fn now(&self, points: &[Vec3]) -> Vec<Vec3> {
        self.points.iter().map(|k| points[*k as usize]).collect()
    }

    /// Whether the closest spot lies at an end of the cloth.
    fn at_end(&self, hit: &Hit) -> bool {
        let rim = self.rim[hit.triangle as usize];
        let gone = hit.share.to_array().map(|it| it < 1e-4);
        (0..3).any(|k| rim[k] && gone[(k + 2) % 3])
    }
}

/// Where points are, to ask how far the closest is.
struct Spots {
    size: f32,
    boxes: HashMap<[i32; 3], Vec<Vec3>>,
}

impl Spots {
    fn new(points: impl Iterator<Item = Vec3>, size: f32) -> Self {
        let mut boxes: HashMap<[i32; 3], Vec<Vec3>> = HashMap::new();
        points.for_each(|at| boxes.entry((at / size).floor().as_ivec3().to_array()).or_default().push(at));
        Self { size, boxes }
    }

    /// The distance to the closest, or `most` when that is less.
    fn far(&self, at: Vec3, most: f32) -> f32 {
        let middle = (at / self.size).floor().as_ivec3();
        let reach = (most / self.size).ceil() as i32;
        let mut best = most;
        for ring in 0..=reach {
            if (ring - 1) as f32 * self.size > best {
                break;
            }
            for x in -ring..=ring {
                for y in -ring..=ring {
                    for z in -ring..=ring {
                        if x.abs().max(y.abs()).max(z.abs()) == ring {
                            self.boxes.get(&[middle.x + x, middle.y + y, middle.z + z]).into_iter().flatten().for_each(|it| best = best.min(it.distance(at)));
                        }
                    }
                }
            }
        }
        best
    }
}

/// Points of one layer that belong on one side of another.
struct Pair {
    under: usize,
    over: usize,
    /// Places in the shell, with where on the other one they lay and how far that may shift.
    pick: Vec<(u32, Vec3, f32)>,
    covered: bool,
    /// Sides between those, for a hand that goes into something.
    sides: Vec<[u32; 2]>,
    thin: f32,
}

fn pairs(layers: &[Layer], shells: &[Shell], still: &[Vec<Vec3>], nears: &[Near]) -> Vec<Pair> {
    let mut out = Vec::new();
    for over in 1..layers.len() {
        let end = || shells[over].ends.iter().map(|k| still[over][*k as usize]);
        let (ends, inner) = (Spots::new(end(), EDGE), Spots::new(end(), 0.016));
        for under in 0..over {
            let (shell, points) = (&shells[under], &still[under]);
            let seen: Vec<(Option<Hit>, bool)> = points.par_iter().map(|at| (nears[over].closest(*at, 0.3), ends.far(*at, EDGE * 1.01) > EDGE)).collect();
            let row = |k: usize, hit: &Hit| (k as u32, shells[over].middles[hit.triangle as usize], 0.06 + (-hit.front).max(0.0));
            // What stands a little out of it already at rest, and faces the same way, was meant to be under it as well.
            let facing = ways(points, &shell.triangles);
            let belongs = |k: usize, hit: &Hit| {
                // A long cuff can be carried by a wrist or hand. It still ends before the fingers.
                // Keep outside contacts in the separate hand-crossing test below.
                let joint = &layers[under].joints[shell.points[k] as usize];
                if under == 0 && !layers[over].covers_fingers && ["thumb", "index_", "middle_", "ring_", "pinky"].iter().any(|name| joint.starts_with(name)) {
                    return false;
                }
                hit.front < 0.0005 || hit.front < 0.03 && facing[k].dot(hit.way) > 0.5 && inner.far(points[k], 0.031) > 0.03
            };
            let below: Vec<_> = seen
                .iter()
                .enumerate()
                .filter_map(|(k, (hit, clear))| {
                    hit.as_ref().filter(|hit| *clear && belongs(k, hit) && hit.far < FAR && !shells[over].at_end(hit)).map(|hit| row(k, hit))
                })
                .collect();
            if !below.is_empty() {
                let thin = 1 + below.len() / MANY;
                out.push(Pair { under, over, pick: below.into_iter().step_by(thin).collect(), covered: true, sides: Vec::new(), thin: thin as f32 });
            }
            let hand = |k: usize| layers[under].hand[shell.points[k] as usize];
            let outside: Vec<_> = seen
                .iter()
                .enumerate()
                .filter(|(k, (hit, _))| hand(*k) && hit.as_ref().is_none_or(|hit| hit.front > 0.002 || hit.far > FAR))
                .map(|(k, (hit, _))| hit.as_ref().map_or((k as u32, Vec3::ZERO, 0.06), |hit| row(k, hit)))
                .collect();
            if !outside.is_empty() {
                let place: HashMap<u32, u32> = outside.iter().enumerate().map(|(at, it)| (it.0, at as u32)).collect();
                let sides = shell.sides.iter().filter_map(|[a, b]| Some([*place.get(a)?, *place.get(b)?])).collect();
                out.push(Pair { under, over, pick: outside, covered: false, sides, thin: 1.0 });
            }
        }
    }
    out
}

/// A visible breakthrough has cloth behind it from the same view. Below a moving hem the leg
/// is visible but the fold lies beside it. Check straight on and from at least one side.
fn shows(all: &Near, cloth: &Near, at: Vec3, way: Vec3, depth: f32) -> bool {
    // Start just past the triangle itself. Even the inside of a tight fold can hide skin.
    const START: f32 = 1e-5;
    // Twice the depth allows up to sixty degrees between the view and a flat panel.
    let open = |eye: Vec3| !all.blocks(at, eye, START, f32::INFINITY) && cloth.blocks(at, -eye, START, depth * 2.0);
    if !open(way) {
        return false;
    }
    let a = way.cross(Vec3::new(0.31, 0.2, 0.93)).normalize_or_zero();
    let b = way.cross(a);
    [a, -a, b, -b].into_iter().any(|side| open(way * 0.72 + side * 0.69))
}

/// Everything that is wrong. `moments` has a label and the points of every layer at each moment that counts.
pub fn faults(layers: &[Layer], moments: &[(String, Vec<Vec<Vec3>>)], limits: Limits) -> Vec<Fault> {
    let shells: Vec<Shell> = layers.par_iter().map(Shell::of).collect();
    let nears = |now: &[Vec<Vec3>]| -> Vec<Near> {
        shells.par_iter().zip(now).map(|(shell, now)| Near::new(now, &ways(now, &shell.triangles), &shell.triangles)).collect()
    };
    let rest: Vec<Vec<Vec3>> = shells.iter().zip(layers).map(|(shell, it)| shell.now(&it.points)).collect();
    let pairs = pairs(layers, &shells, &rest, &nears(&rest));
    let lies = |now: &[Vec<Vec3>], whole: &[Vec<Vec3>], k: usize| -> Vec<f32> {
        let below = Spots::new(now[..=k].iter().flatten().copied(), 0.012);
        shells[k].extra.par_iter().map(|i| below.far(whole[k][*i as usize], 0.06)).collect()
    };
    let whole: Vec<Vec<Vec3>> = layers.iter().map(|it| it.points.clone()).collect();
    let still: Vec<Vec<f32>> = (0..layers.len()).map(|k| if shells[k].extra.is_empty() { Vec::new() } else { lies(&rest, &whole, k) }).collect();

    // The same against the surface of its own cloth, or nothing for what never lay on that, such as a strap that goes over her back.
    let sewn = |near: &[Near], whole: &[Vec<Vec3>], k: usize| -> Vec<Option<f32>> {
        shells[k].extra.par_iter().map(|i| near[k].closest(whole[k][*i as usize], 0.2).map(|hit| hit.far)).collect()
    };
    let first = nears(&rest);
    let held: Vec<Vec<Option<f32>>> = (0..layers.len()).map(|k| sewn(&first, &whole, k).into_iter().map(|it| it.filter(|far| *far < 0.06)).collect()).collect();

    let one = |label: &String, whole: &Vec<Vec<Vec3>>, moves: bool| {
        let now: Vec<Vec<Vec3>> = shells.iter().zip(whole).map(|(shell, it)| shell.now(it)).collect();
        let near = nears(&now);
        let facing: Vec<Vec<Vec3>> = now.iter().zip(&shells).map(|(now, shell)| ways(now, &shell.triangles)).collect();
        // Everything together, for whoever looks at it.
        let (mut points, mut out, mut triangles) = (Vec::new(), Vec::new(), Vec::new());
        // Seams and trims can hide a hole too, even though we never measure them as cloth.
        for (now, layer) in whole.iter().zip(layers) {
            let first = points.len() as u32;
            points.extend(now);
            out.extend(&layer.normals);
            triangles.extend(layer.triangles.iter().map(|t| t.map(|k| k + first)));
        }
        let all = Near::new(&points, &out, &triangles);
        // Her body without its arms. Somebody whose arm goes into her own side would do that in any clothes.
        let trunk: Vec<[u32; 3]> = shells[0]
            .triangles
            .iter()
            .filter(|t| {
                !t.iter()
                    .any(|k| layers[0].joints[shells[0].points[*k as usize] as usize].contains("arm") || layers[0].hand[shells[0].points[*k as usize] as usize])
            })
            .copied()
            .collect();
        let trunk = Near::new(&now[0], &facing[0], &trunk);
        let mut found = Vec::new();
        let mut note = |kind, piece: usize, other: &str, on: usize, bad: &[(u32, f32, f32)]| {
            // Each is a point of the layer `on`, how deep, and how much of it that is.
            let Some(worst) = bad.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else { return };
            let patch = bad.iter().map(|it| it.2).sum::<f32>();
            found.push(Fault {
                kind,
                piece: layers[piece].name.clone(),
                other: other.into(),
                cm: (worst.1 * 1e4).round() / 100.0,
                patch: (patch * 10.0).round() / 10.0,
                at: label.clone(),
                place: layers[on].joints[worst.0 as usize].clone(),
                moments: 1,
            });
        };
        for pair in &pairs {
            let (shell, over) = (&shells[pair.under], &shells[pair.over]);
            let hits: Vec<Option<Hit>> = pair.pick.par_iter().map(|(k, _, _)| near[pair.over].closest(now[pair.under][*k as usize], FAR + 0.05)).collect();
            if pair.covered {
                let ends = Spots::new(over.ends.iter().map(|k| now[pair.over][*k as usize]), 0.01);
                let bad: Vec<_> = pair
                    .pick
                    .par_iter()
                    .zip(&hits)
                    .filter_map(|((k, home, reach), hit)| {
                        let hit = hit.as_ref()?;
                        let at = now[pair.under][*k as usize];
                        // What went around the edge of an open piece did not go through it.
                        // A sleeve slides past the side of a waistcoat, and nothing comes through there.
                        let arm = |layer: usize, k: u32| {
                            layers[layer].joints[shells[layer].points[k as usize] as usize].starts_with("upperarm")
                                || layers[layer].hand[shells[layer].points[k as usize] as usize]
                        };
                        // Even right against her side a strip of arm can show through a sleeve.
                        // Let the same sight lines decide here as at the inside of a thigh.
                        if arm(pair.under, *k) && !over.triangles[hit.triangle as usize].iter().any(|k| arm(pair.over, *k)) {
                            return None;
                        }
                        if hit.front <= limits.through / 100.0
                            || hit.far >= *reach
                            || over.at_end(hit)
                            || over.middles[hit.triangle as usize].distance(*home) >= *reach
                        {
                            return None;
                        }
                        // Measure to the edge in space. A folded hem can turn its normal away from the leg.
                        if !over.ends.is_empty() && ends.far(at, hit.far * 2.0) < hit.far * 2.0 {
                            return None;
                        }
                        shows(&all, &near[pair.over], at, facing[pair.under][*k as usize], hit.front)
                            .then(|| (shell.points[*k as usize], hit.front, shell.area[*k as usize] * pair.thin))
                    })
                    .collect();
                note("through", pair.over, &layers[pair.under].name, pair.under, &bad);
            } else if moves {
                // A hand may hang behind an apron. It goes into it when the skin of the arm is on both sides of the cloth there.
                let inside = |at: u32| hits[at as usize].as_ref().filter(|hit| hit.far < 0.05 && !over.at_end(hit));
                let crossed: Vec<Vec3> = pair
                    .sides
                    .iter()
                    .filter(|[a, b]| inside(*a).zip(inside(*b)).is_some_and(|(a, b)| a.front * b.front < 0.0))
                    .flatten()
                    .map(|at| now[pair.under][pair.pick[*at as usize].0 as usize])
                    .collect();
                if !crossed.is_empty() {
                    let crossed = Spots::new(crossed.into_iter(), 0.02);
                    let bad: Vec<_> = pair
                        .pick
                        .iter()
                        .enumerate()
                        .filter_map(|(at, (k, _, _))| {
                            let hit = inside(at as u32)?;
                            if trunk.closest(now[pair.under][*k as usize], 0.4).is_some_and(|hit| hit.front < 0.012) {
                                return None;
                            }
                            (-hit.front > limits.into / 100.0 && crossed.far(now[pair.under][*k as usize], 0.051) < 0.05)
                                .then(|| (shell.points[*k as usize], -hit.front, shell.area[*k as usize]))
                        })
                        .collect();
                    note("into", pair.over, &layers[pair.under].name, pair.under, &bad);
                }
            }
        }
        for (k, shell) in shells.iter().enumerate().skip(1) {
            if moves && !shell.extra.is_empty() {
                // Lace below a hem lies close to her legs while she stands, and further from everything but the hem when she walks. So
                // something only leaves when it is also further from the cloth that it is sewn on.
                let from_it = sewn(&near, whole, k);
                let more = lies(&now, whole, k).into_iter().zip(&still[k]).map(|(far, was)| far - was);
                let bad: Vec<_> = more
                    .zip(from_it.iter().zip(&held[k]))
                    .zip(&shell.extra)
                    .map(|((more, (now, was)), i)| (*i, was.map_or(more, |was| more.min(now.unwrap_or(0.2) - was)), 0.1))
                    .filter(|it| it.1 > limits.off / 100.0)
                    .collect();
                note("off", k, "what it lies on", k, &bad);
            }
            let bad: Vec<_> = shell
                .sides
                .iter()
                .zip(&shell.long)
                .filter_map(|([a, b], long)| {
                    let now = now[k][*a as usize].distance(now[k][*b as usize]);
                    (now - long > limits.torn / 100.0 && now > STRETCHED * long).then(|| (shell.points[*a as usize], now - long, 1.0))
                })
                .collect();
            note("torn", k, "itself", k, &bad);
        }
        found
    };
    let mut worst: HashMap<(&'static str, String, String), Fault> = HashMap::new();
    let mut first = one(&"rest".to_owned(), &whole, false);
    for (shell, it) in shells.iter().zip(layers).filter(|(_, it)| !it.sewn.is_empty()) {
        // A larger body has more of everything, so only what is far out of that counts.
        let was: Vec<f32> = shell
            .sides
            .iter()
            .map(|side| {
                let [a, b] = side.map(|k| it.sewn[shell.points[k as usize] as usize]);
                a.distance(b)
            })
            .collect();
        let mut shares: Vec<f32> = shell.long.iter().zip(&was).map(|(now, was)| now / was.max(1e-4)).collect();
        shares.sort_by(f32::total_cmp);
        let usual = shares.get(shares.len() / 2).copied().unwrap_or(1.0).max(1.0);
        // A pulled point stretches neighbouring threads. Unrelated threads across a whole shirt don't form one tear.
        let mut edges = HashMap::<u32, Vec<(u32, f32)>>::new();
        for (([a, b], now), was) in shell.sides.iter().zip(&shell.long).zip(&was) {
            let more = now - was * usual;
            if more > limits.pulled / 100.0 && *now > 1.7 * usual * was {
                edges.entry(*a).or_default().push((*b, more));
                edges.entry(*b).or_default().push((*a, more));
            }
        }
        let mut patches = Vec::new();
        for start in 0..shell.points.len() as u32 {
            if !edges.contains_key(&start) {
                continue;
            }
            let (mut todo, mut count, mut worst) = (vec![start], 0, (start, 0.0));
            while let Some(a) = todo.pop() {
                for (b, more) in edges.remove(&a).into_iter().flatten() {
                    count += 1;
                    if more > worst.1 {
                        worst = (a, more);
                    }
                    todo.push(b);
                }
            }
            patches.push((count / 2, worst));
        }
        if let Some((count, (at, more))) = patches.into_iter().max_by(|a, b| a.0.cmp(&b.0).then(a.1.1.total_cmp(&b.1.1))) {
            first.push(Fault {
                kind: "pulled",
                piece: it.name.clone(),
                other: "itself".into(),
                cm: (more * 1e4).round() / 100.0,
                patch: count as f32,
                at: "rest".into(),
                place: it.joints[shell.points[at as usize] as usize].clone(),
                moments: 1,
            });
        }
    }
    let rest: Vec<Vec<Fault>> = moments.par_iter().map(|(label, points)| one(label, points, true)).collect();
    for it in first.into_iter().chain(rest.into_iter().flatten()) {
        // The worst moment is where the most of it shows.
        let bad = |it: &Fault| it.cm * it.patch.sqrt();
        match worst.get_mut(&(it.kind, it.piece.clone(), it.other.clone())) {
            Some(known) => {
                let moments = known.moments + 1;
                if bad(&it) > bad(known) {
                    *known = it;
                }
                known.moments = moments;
            }
            None => {
                worst.insert((it.kind, it.piece.clone(), it.other.clone()), it);
            }
        }
    }
    let mut out: Vec<Fault> = worst.into_values().collect();
    out.sort_by(|a, b| (b.cm * b.patch).total_cmp(&(a.cm * a.patch)).then(a.piece.cmp(&b.piece)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of cloth or skin at some height.
    fn sheet(name: &str, high: f32) -> Layer {
        const SIDE: u32 = 21;
        let points: Vec<Vec3> = (0..SIDE * SIDE).map(|i| Vec3::new((i % SIDE) as f32 * 0.01, (i / SIDE) as f32 * 0.01, high)).collect();
        let triangles = (0..(SIDE - 1) * (SIDE - 1))
            .flat_map(|i| {
                let a = i / (SIDE - 1) * SIDE + i % (SIDE - 1);
                [[a, a + 1, a + SIDE], [a + 1, a + SIDE + 1, a + SIDE]]
            })
            .collect();
        let many = points.len();
        Layer {
            name: name.into(),
            covers_fingers: false,
            normals: vec![Vec3::Z; many],
            sewn_on: vec![0; many],
            joints: vec!["thigh_l".into(); many],
            hand: vec![false; many],
            sewn: Vec::new(),
            points,
            triangles,
        }
    }

    const LIMITS: Limits = Limits { through: 0.25, into: 0.6, off: 1.0, torn: 2.0, pulled: 1.5 };

    #[test]
    fn a_finger_beside_a_cuff_is_only_covered_by_a_glove() {
        let mut layers = [sheet("skin", 0.02), sheet("cuff", 0.01)];
        for layer in &mut layers {
            layer.hand.fill(true);
            layer.joints.fill("hand_r".into());
        }
        layers[0].joints.fill("pinky_02_r".into());
        assert!(faults(&layers, &[], LIMITS).is_empty());
        layers[1].covers_fingers = true;
        assert_eq!(faults(&layers, &[], LIMITS)[0].kind, "through");
    }

    #[test]
    fn skin_close_to_the_side_can_still_show_through_a_sleeve() {
        let mut skin = sheet("skin", 0.0);
        let side = skin.points.len() as u32;
        let arm = sheet("arm", 0.02);
        skin.points.extend(arm.points);
        skin.normals.extend(arm.normals);
        skin.triangles.extend(arm.triangles.iter().map(|t| t.map(|k| k + side)));
        skin.joints.resize(skin.points.len(), "upperarm_l".into());
        skin.hand.resize(skin.points.len(), false);
        skin.sewn_on.resize(skin.points.len(), 0);
        let mut layers = [skin, sheet("cloth", 0.01)];
        // A sleeveless front beside the arm does not cover it.
        assert!(faults(&layers, &[], LIMITS).is_empty());
        layers[1].joints.fill("upperarm_l".into());
        let shown = faults(&layers, &[], LIMITS);
        assert_eq!(shown[0].kind, "through");
        assert_eq!(shown[0].place, "upperarm_l");
    }

    #[test]
    fn even_a_thin_outer_fold_hides_a_breakthrough() {
        let layers = [sheet("skin", 0.02), sheet("inside", 0.01), sheet("outside", 0.0206)];
        assert!(faults(&layers, &[], LIMITS).is_empty());
        let shown = faults(&layers[..2], &[], LIMITS);
        assert_eq!(shown[0].kind, "through");
        assert_eq!(shown[0].cm, 1.0);
    }

    #[test]
    fn two_separate_pulled_points_do_not_make_one_larger_tear() {
        let mut layers = [sheet("skin", 0.0), sheet("shirt", 0.01)];
        let shirt = &mut layers[1];
        shirt.sewn = shirt.points.clone();
        shirt.points[110].z += 0.06;
        shirt.points[330].z += 0.07;
        let found = faults(&layers, &[], LIMITS);
        let pulled = found.iter().find(|it| it.kind == "pulled").unwrap();
        assert_eq!(pulled.patch, 6.0);
        assert!(pulled.cm > 5.0);
    }

    #[test]
    fn lace_below_a_hem_may_leave_her_legs_but_not_the_hem() {
        // It hangs 2.8 cm out of the cloth, over skin that goes on there.
        let mut layers = [sheet("skin", 0.0), sheet("skirt", 0.01)];
        layers[0].points.iter_mut().for_each(|it| it.x += 0.1);
        let (cloth, skirt) = (layers[1].points.len(), &mut layers[1]);
        skirt.points.extend([Vec3::new(0.2, 0.10, 0.01), Vec3::new(0.2, 0.11, 0.01), Vec3::new(0.228, 0.10, 0.01)]);
        skirt.triangles.push([cloth as u32, cloth as u32 + 2, cloth as u32 + 1]);
        skirt.normals.extend([Vec3::Z; 3]);
        skirt.sewn_on.extend([1; 3]);
        skirt.joints.extend(["thigh_l".into(), "thigh_l".into(), "thigh_l".into()]);
        skirt.hand.extend([false; 3]);
        let mut swings = vec![layers[0].points.clone(), layers[1].points.clone()];
        swings[1].iter_mut().for_each(|it| it.z += 0.1);
        assert!(faults(&layers, &[("walk 1.0".into(), swings.clone())], LIMITS).is_empty());
        swings[1][cloth + 2].x += 0.03;
        let found = faults(&layers, &[("walk 1.0".into(), swings)], LIMITS);
        assert_eq!(found.iter().map(|it| it.kind).collect::<Vec<_>>(), ["off"]);
        assert!((found[0].cm - 3.0).abs() < 0.05, "{found:?}");
    }

    #[test]
    fn a_knee_through_an_apron_is_found_and_a_bent_apron_is_not() {
        let layers = [sheet("skin", 0.0), sheet("Apron", 0.01)];
        let still = |_: usize| [layers[0].points.clone(), layers[1].points.clone()].to_vec();
        // The middle of the skin comes up by three centimetres, through the cloth.
        let mut knee = still(0);
        knee[0].iter_mut().filter(|it| it.truncate().distance(glam::Vec2::splat(0.1)) < 0.03).for_each(|it| it.z += 0.03);
        let found = faults(&layers, &[("walk 1.0".into(), knee)], LIMITS);
        assert_eq!(found.iter().map(|it| (it.kind, it.piece.as_str(), it.other.as_str())).collect::<Vec<_>>(), [("through", "Apron", "skin")]);
        assert!((found[0].cm - 2.0).abs() < 0.05 && found[0].patch > 10.0 && found[0].place == "thigh_l", "{found:?}");
        // Both go up together.
        let mut both = still(0);
        both.iter_mut().flatten().for_each(|it| it.z += it.x);
        assert!(faults(&layers, &[("walk 1.0".into(), both)], LIMITS).is_empty());
    }
}
