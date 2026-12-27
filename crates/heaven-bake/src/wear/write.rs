//! A piece on somebody as a raw garment, with what it needs to stay over her skin while she moves.

use std::collections::HashMap;

use anyhow::Result;
use glam::{Quat, Vec2, Vec3, Vec4};
use heaven_asset::{blob::Writer, raw};
use rayon::prelude::*;

use super::{
    around, art, edge,
    hide::Hidden,
    layers::Laid,
    near::{Hit, Near, ways},
    piece::{Cage as Cage_, Tied, frame},
    seams,
    skin::{Base, Wearer},
};
use crate::axes;

/// Metres. Cloth this close to a lower layer moves nearly as that does.
const TOGETHER: f32 = 0.022;
const SHARE: f32 = 0.6;
/// How far the skin around a point counts for where the surface of the skin is. shaders/keep.slang has the same.
pub const WIDE: f32 = 0.022;
/// What a point of cloth keeps is written as hundredths of a millimetre above this.
pub const LOWEST: f32 = -0.1;

type Row = Vec<(u16, f32)>;

fn mix(rows: &[(&[u16; 8], &[f32; 8], f32)]) -> Row {
    let mut out: Row = Vec::with_capacity(16);
    for (joints, weights, share) in rows {
        for (joint, weight) in joints.iter().zip(*weights).filter(|it| *it.1 > 0.0) {
            match out.iter_mut().find(|it| it.0 == *joint) {
                Some(known) => known.1 += weight * share,
                None => out.push((*joint, weight * share)),
            }
        }
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out.truncate(8);
    out
}

fn eight(row: &Row) -> ([u16; 8], [f32; 8]) {
    let sum: f32 = row.iter().map(|it| it.1).sum();
    (std::array::from_fn(|k| row.get(k).map_or(0, |it| it.0)), std::array::from_fn(|k| row.get(k).map_or(0.0, |it| it.1 / sum.max(1e-9))))
}

fn at(it: &Laid, hit: &Hit) -> ([u16; 8], [f32; 8]) {
    let t = it.piece.shell.triangles[hit.triangle as usize].map(|i| i as usize);
    let shell = &it.piece.shell;
    eight(&mix(&[0, 1, 2].map(|k| (&shell.joints[t[k]], &shell.weights[t[k]], hit.share[k]))))
}

/// Metres that something has to reach down over a skirt to swing with it. What is shorter holds the skirt instead.
const RIDES: f32 = 0.16;
/// How much more cloth a swinging skirt has around its hem than it was drawn with. At the hips it has none too much, or it stands
/// off there like a balloon.
const GIVES: f32 = 1.3;
/// So far below something that holds it a skirt is as free as it was.
const FREED: f32 = 0.14;

fn lowest(it: &Laid) -> f32 {
    it.points.iter().map(|it| it.z).fold(f32::MAX, f32::min)
}

fn swinging_top(it: &Laid) -> bool {
    it.piece.about.kind_of == "top" && it.piece.cage.is_some()
}

/// The piece whose cage carries this one.
fn ridden<'a>(base: &Base, wearer: &Wearer, laid: &'a [Laid], index: usize) -> Option<&'a Laid> {
    let it = &laid[index];
    let driver = if it.piece.cage.is_some() {
        it
    } else {
        if it.firm || !["apron", "top"].contains(&it.piece.about.kind_of.as_str()) {
            return None;
        }
        let low = lowest(it);
        if !laid.iter().filter_map(|skirt| Cage::on(base, wearer, skirt)).any(|cage| low < cage.line - RIDES) {
            return None;
        }
        laid.iter().filter(|other| other.wears.layer < it.wears.layer && other.piece.cage.is_some()).max_by_key(|it| it.wears.layer)?
    };
    // Two independent cages would sweep through each other. Use the longer one down to its hem,
    // keeping the separation that layers::sort measured and the weight of the outer garment.
    if laid.iter().any(swinging_top) {
        return laid.iter().filter(|other| other.piece.cage.is_some()).min_by(|a, b| lowest(a).total_cmp(&lowest(b)));
    }
    Some(driver)
}

struct Cage {
    points: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    near: Near,
    line: f32,
}

impl Cage {
    /// A closed skirt under an open coat connects the two sides. Let its cloth carry the
    /// points in the gap too, or adjacent stitches would follow opposite coat tails.
    fn lining(&mut self, width: usize) {
        if width < 3 {
            return;
        }
        let rows = self.points.len() / width;
        let split = self.points.len() % width;
        let mut bridge = |a: usize, b: usize, c: usize, d: usize| {
            if a != b {
                self.triangles.push([a as u32, d as u32, b as u32]);
            }
            self.triangles.push([a as u32, c as u32, d as u32]);
        };
        for row in 1..rows {
            // A coat with an open front has an extra column.
            if width % 2 == 1 {
                bridge(row * width - 1, (row - 1) * width, (row + 1) * width - 1, row * width);
            }
            if row + split >= rows {
                let c = row * width + width / 2;
                let d = rows * width + row + split - rows;
                bridge(c - width, if row + split == rows { c - width } else { d - 1 }, c, d);
            }
        }
        self.near = Near::new(&self.points, &ways(&self.points, &self.triangles), &self.triangles);
    }

    fn on(base: &Base, wearer: &Wearer, it: &Laid) -> Option<Self> {
        let (rest, carry) = it.piece.cage.as_ref()?;
        let mut points = carry.to(base, wearer, rest);
        wearer.beside_her_hands(base, &mut points, |_| false);
        let triangles = it.piece.file.get::<u32>("p0_indices").ok()?.as_chunks::<3>().0.to_vec();
        let free = it.piece.file.get::<f32>("p0_map_MaxDistance").ok()?;
        let line = points.iter().zip(free).filter(|it| *it.1 == 0.0).map(|it| it.0.z).fold(f32::MAX, f32::min);
        Some(Self { near: Near::new(&points, &ways(&points, &triangles), &triangles), points, triangles, line })
    }
}

#[test]
fn a_skirt_connects_both_fronts_and_both_tails_below_the_vent_tip() {
    // Two rows of five, then the duplicate of the centre back of the last row.
    let points = vec![
        Vec3::new(0.1, -0.2, 1.0),
        Vec3::X,
        Vec3::new(0.0, 0.2, 1.0),
        -Vec3::X,
        Vec3::new(-0.1, -0.2, 1.0),
        Vec3::new(0.1, -0.2, 0.0),
        Vec3::X,
        Vec3::new(0.01, 0.2, 0.0),
        -Vec3::X,
        Vec3::new(-0.1, -0.2, 0.0),
        Vec3::new(-0.01, 0.2, 0.0),
    ];
    let mut cage = Cage { points, triangles: Vec::new(), near: Near::new(&[], &[], &[]), line: 1.0 };
    cage.lining(5);
    for y in [-0.2, 0.2] {
        assert!(cage.near.closest(Vec3::new(0.0, y, 0.5), 1e-4).is_some());
    }
}

/// Where the skin is under a point, as the card works it out with every picture: how far the point is in front of it.
fn before(at: Vec3, skin: &[(Vec3, Vec3)]) -> f32 {
    let least = skin.iter().map(|it| it.0.distance_squared(at)).fold(f32::MAX, f32::min);
    let (mut middle, mut way, mut sum) = (Vec3::ZERO, Vec3::ZERO, 0.0);
    for (point, out) in skin {
        let weight = (-(point.distance_squared(at) - least) / (2.0 * WIDE * WIDE)).exp();
        (middle, way, sum) = (middle + *point * weight, way + *out * weight, sum + weight);
    }
    (at - middle / sum).dot(way.normalize_or_zero())
}

#[expect(clippy::too_many_arguments, reason = "each of them is another thing")]
pub fn write(
    base: &Base,
    wearer: &Wearer,
    flat: &Wearer,
    laid: &[Laid],
    index: usize,
    hidden: &Hidden,
    bones: &[raw::Bone],
    name: &str,
) -> Result<(Writer, raw::Cloth)> {
    let it = &laid[index];
    let (piece, shell, gone) = (&it.piece, &it.piece.shell, &hidden.cloth[index]);
    let lower: Vec<&Laid> = laid.iter().filter(|other| other.wears.layer < it.wears.layer).collect();
    let rides = ridden(base, wearer, laid, index);
    let mut cage = rides.and_then(|it| Cage::on(base, wearer, it));
    let own = piece.cage.is_some();
    let coat = laid.iter().filter(|it| swinging_top(it)).max_by_key(|it| it.wears.layer);
    // A longer skirt must not pull the fitted part of a coat off its wearer. The lower
    // of the two attachment lines holds both layers until the coat is free.
    let pinned = coat
        .filter(|outer| rides.is_some_and(|driver| !std::ptr::eq(driver, *outer)))
        .and_then(|outer| Cage::on(base, wearer, outer))
        .map_or(f32::MAX, |top| top.line);
    if let Some(cage) = &mut cage {
        cage.line = cage.line.min(pinned);
        if let Some(driver) = rides.filter(|it| swinging_top(it))
            && laid.iter().any(|it| it.piece.cage.is_some() && !swinging_top(it))
        {
            let flat = driver.piece.file.get::<[f32; 2]>("p0_pattern").unwrap_or_default();
            cage.lining(flat.iter().take_while(|p| p[1] == flat[0][1]).count());
        }
    }
    // At a slit the two raw edges can almost touch, and even trade sides by a hair when fitted.
    // Look a few stitches into the panel to tell which side each point belongs to.
    let mut panel = Vec::new();
    let vent = rides.filter(|driver| std::ptr::eq(*driver, it)).and_then(|_| super::fall::Vent::of(piece));
    let mut slit = Vec::new();
    let mut sides = Vec::new();
    if let Some(vent) = vent {
        sides = vent.sides(piece);
        let flat = piece.file.get::<[f32; 2]>("p0_pattern")?;
        let width = flat.iter().take_while(|p| p[1] == flat[0][1]).count();
        let end = flat.len() / width * width;
        // The extra points have exactly the pattern coordinates of their twins.
        for i in end..flat.len() {
            if let Some(k) = flat[..end].iter().position(|p| *p == flat[i]) {
                slit.push([k as u32, i as u32]);
            }
        }
    } else if swinging_top(it) {
        panel = shell.points.clone();
        for _ in 0..6 {
            shell.even(&mut panel, 0.8);
        }
    }
    let hips = bones.iter().position(|b| b.name == "pelvis").map(|i| i as u16);

    // Which joints each point of the shell follows, and how far from the skin it has to stay.
    let told: Vec<(([u16; 8], [f32; 8]), f32, Option<u32>)> = (0..it.points.len())
        .into_par_iter()
        .map(|k| {
            let mut row = mix(&[(&shell.joints[k], &shell.weights[k], 1.0)]);
            let spot = it.points[k];
            // What swings lands on her somewhere else every time, and there the skin may be rounder.
            let mut stack = if own { 0.0030 } else { 0.0008 } + it.thick / 2.0;
            // The skin that it may meet, as the card sees it.
            let skin = shell.meets[k].map(|it| (wearer.points[usize::from(it)], wearer.ways[usize::from(it)]));
            let free = swinging_top(it) && !shell.arm[k] && cage.as_ref().is_some_and(|c| spot.z < c.line);
            for under in &lower {
                let Some(hit) = under.near.closest(spot, 0.06) else { continue };
                if hit.front > -0.004 && !(under.at_rim(&hit) && hit.far > hit.front.abs() * 1.4 + 0.004) {
                    // As far out as that cloth really is there, and not only as thick. What swings does not keep to the skin.
                    let t = under.piece.shell.triangles[hit.triangle as usize].map(|k| under.points[k as usize]);
                    let there = before(t[0] * hit.share.x + t[1] * hit.share.y + t[2] * hit.share.z, &skin);
                    let gap = (under.thick + it.thick) / 2.0 + 0.0006;
                    stack = if under.piece.cage.is_some() { stack + under.thick } else { stack.max(there.min(0.05) + gap) };
                }
                // Both shoes and stockings go exactly with the leg already.
                // A free coat follows the cage. Taking leg weights here would move it twice in a stride.
                if !free && !it.firm && !under.firm && under.piece.about.kind_of != "hose" && hit.far < TOGETHER && !it.apart(k, under, hit.triangle) {
                    let share = SHARE * (1.0 - hit.far / TOGETHER);
                    let (joints, weights) = at(under, &hit);
                    let (mine, those) = eight(&row);
                    row = mix(&[(&mine, &those, 1.0 - share), (&joints, &weights, share)]);
                }
            }
            let mut tie = None;
            if let Some(cage) = cage.as_ref().filter(|cage| !shell.arm[k] && spot.z < cage.line + 0.03) {
                let close = own || rides.is_some_and(|skirt| skirt.near.closest(spot, 0.2).is_some());
                if close {
                    if rides.is_some_and(|driver| !std::ptr::eq(driver, it)) {
                        // It hangs from the hips, as the skirt below it does.
                        let share = ((cage.line + 0.03 - spot.z) / 0.05).clamp(0.0, 1.0);
                        if let Some((skirt, hit)) = rides.and_then(|skirt| Some((skirt, skirt.near.closest(spot, 0.2)?))) {
                            let (joints, weights) = at(skirt, &hit);
                            let (mine, those) = eight(&row);
                            row = mix(&[(&mine, &those, 1.0 - share), (&joints, &weights, share)]);
                        }
                    }
                    if spot.z < cage.line {
                        tie = cage
                            .near
                            .closest_of(spot, 1.0, |t| {
                                let face = cage.triangles[t as usize];
                                if let Some(vent) = vent {
                                    // A wrap may reach beyond the first column of the opposite facing.
                                    if vent.overlap > 0.0
                                        && spot.truncate().dot(vent.out) > 0.0
                                        && face.iter().all(|i| cage.points[*i as usize].truncate().dot(vent.out.perp()) * sides[k] < 0.0)
                                    {
                                        return false;
                                    }
                                    let other = usize::from(sides[k] < 0.0);
                                    return !slit.iter().any(|pair| face.contains(&pair[other]));
                                }
                                panel.is_empty() || face.iter().any(|i| cage.points[*i as usize].x * panel[k].x >= 0.0)
                            })
                            .map(|hit| hit.triangle);
                    }
                }
            }
            if swinging_top(it)
                && !shell.arm[k]
                && let (Some(cage), Some(hip)) = (&cage, hips)
            {
                // A stride must not pull a point with the thigh while its neighbour hangs from the pelvis.
                let share = ((cage.line + 0.11 - spot.z) / 0.10).clamp(0.0, 1.0);
                if share > 0.0 {
                    let (mine, those) = eight(&row);
                    let mut pelvis = [0.0; 8];
                    pelvis[0] = 1.0;
                    row = mix(&[(&mine, &those, 1.0 - share), (&[hip; 8], &pelvis, share)]);
                }
            }
            (eight(&row), stack, tie)
        })
        .collect();

    let heavy = |tied: &Tied| {
        let t = shell.triangles[tied.triangle as usize];
        t[tied.share.max_position()]
    };
    // The triangles that stay, and the points that they and the anchors use.
    let lost = |of: &Result<u32, Tied>| match of {
        Ok(k) => gone[*k as usize],
        Err(tied) if tied.small => hidden.small[index][heavy(tied) as usize],
        Err(tied) => shell.triangles[tied.triangle as usize].iter().all(|k| gone[*k as usize]),
    };
    // Where a drawn point is on each piece of artwork. What is sewn on goes along with the cloth below it, and a lining does not.
    let flats: Vec<art::Flat> = it.wears.art.iter().map(|place| art::lay(it, place)).collect::<Result<_>>()?;
    let on = |flat: &art::Flat, k: u32| match &piece.of[k as usize] {
        Ok(spot) => flat.at[*spot as usize],
        Err(tied) if tied.small || tied.away.z < 0.0 => None,
        Err(tied) => {
            let [a, b, c] = shell.triangles[tied.triangle as usize].map(|k| flat.at[k as usize]);
            Some(a? * tied.share.x + b? * tied.share.y + c? * tied.share.z)
        }
    };
    // The first is for cloth without artwork. A point that lies on two of them is there twice.
    let mut place: Vec<Vec<u32>> = vec![vec![u32::MAX; piece.points.len()]; 1 + flats.len()];
    let mut used: Vec<u32> = Vec::new();
    let mut arts: Vec<Vec2> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut take = |k: u32, art: usize, used: &mut Vec<u32>| {
        let known = &mut place[art][k as usize];
        if *known == u32::MAX {
            *known = used.len() as u32;
            used.push(k);
            arts.push(art.checked_sub(1).and_then(|art| on(&flats[art], k)).unwrap_or(Vec2::ZERO));
        }
        *known
    };
    let mut counts = Vec::new();
    let mut printed: Vec<Vec<[u32; 3]>> = vec![Vec::new(); flats.len()];
    for section in &piece.about.sections {
        let first = indices.len();
        let main = it.wears.stuff.first().is_some_and(|it| it.part == section.part);
        for t in &piece.triangles[section.first as usize / 3..(section.first + section.count) as usize / 3] {
            if t.iter().all(|k| lost(&piece.of[*k as usize])) {
                continue;
            }
            match flats.iter().position(|flat| main && flat.shows(t.map(|k| on(flat, k)))) {
                Some(art) => printed[art].push(*t),
                None => indices.extend(t.iter().map(|k| take(*k, 0, &mut used))),
            }
        }
        counts.push((first as u32, (indices.len() - first) as u32));
    }
    for (art, triangles) in printed.iter().enumerate() {
        let first = indices.len();
        indices.extend(triangles.iter().flatten().map(|k| take(*k, 1 + art, &mut used)));
        counts.push((first as u32, (indices.len() - first) as u32));
    }
    let strips: Vec<edge::Strip> = it.wears.edges.iter().map(|place| edge::strip(it, wearer, *place, gone)).collect();
    let mut drawn: Vec<u32> = vec![u32::MAX; shell.points.len()];
    for (k, of) in piece.of.iter().enumerate() {
        if let Ok(spot) = of {
            drawn[*spot as usize] = drawn[*spot as usize].min(k as u32);
        }
    }
    let mut sewn = HashMap::new();
    let anchors: Vec<u32> = used
        .clone()
        .iter()
        .enumerate()
        .map(|(own, k)| match &piece.of[*k as usize] {
            Ok(_) => own as u32,
            Err(tied) => {
                if swinging_top(it) && !tied.small && told[heavy(tied) as usize].2.is_some() {
                    let corners = shell.triangles[tied.triangle as usize].map(|i| take(drawn[i as usize], 0, &mut used));
                    sewn.insert(own, corners);
                }
                take(drawn[heavy(tied) as usize], 0, &mut used)
            }
        })
        .collect();
    // Lace goes along with the cloth that it is sewn on, and lies behind all other points.
    let held: Vec<u32> = strips.iter().flat_map(|it| &it.points).map(|it| take(drawn[it.spot as usize], 0, &mut used)).collect();
    // An anchor that nobody sees has itself.
    let anchors: Vec<u32> = (0..used.len()).map(|k| anchors.get(k).copied().unwrap_or(k as u32)).chain(held).collect();
    let mut before_it = used.len() as u32;
    for strip in &strips {
        let first = indices.len();
        indices.extend(strip.triangles.iter().flatten().map(|k| k + before_it));
        counts.push((first as u32, (indices.len() - first) as u32));
        before_it += strip.points.len() as u32;
    }

    struct Point {
        at: Vec3,
        normal: Vec3,
        tangent: Vec4,
        joints: [u16; 8],
        weights: [f32; 8],
        tie: Option<u32>,
        spot: usize,
    }
    let mut points: Vec<Point> = used
        .par_iter()
        .map(|k| {
            let k = *k as usize;
            let (normal, tangent) = (piece.normals[k], piece.tangents[k]);
            match &piece.of[k] {
                Ok(spot) => {
                    let spot = *spot as usize;
                    let turn = Quat::from_rotation_arc(shell.ways[spot].normalize_or(Vec3::Z), it.ways[spot].normalize_or(Vec3::Z));
                    let ((joints, weights), _, tie) = &told[spot];
                    Point {
                        at: it.points[spot],
                        normal: turn * normal,
                        tangent: (turn * tangent.truncate()).extend(tangent.w),
                        joints: *joints,
                        weights: *weights,
                        tie: *tie,
                        spot,
                    }
                }
                Err(tied) => {
                    let t = shell.triangles[tied.triangle as usize];
                    let (from, was) = frame(&shell.points, &shell.ways, t, tied.share);
                    let (to, now) = frame(&it.points, &it.ways, t, tied.share);
                    let _ = from;
                    let turn = now * was.transpose();
                    let (joints, weights) = eight(&mix(&[0, 1, 2].map(|k| {
                        let (row, _, _) = &told[t[k] as usize];
                        (&row.0, &row.1, tied.share[k])
                    })));
                    let spot = heavy(tied) as usize;
                    Point {
                        at: to + now * tied.away,
                        normal: turn * normal,
                        tangent: (turn * tangent.truncate()).extend(tangent.w),
                        joints,
                        weights,
                        tie: told[spot].2,
                        spot,
                    }
                }
            }
        })
        .collect();

    points.extend(strips.iter().flat_map(|it| &it.points).map(|it| {
        let ((joints, weights), _, tie) = &told[it.spot as usize];
        Point { at: it.at, normal: it.normal, tangent: it.along.extend(1.0), joints: *joints, weights: *weights, tie: *tie, spot: it.spot as usize }
    }));
    let laces = || strips.iter().flat_map(|it| &it.points);

    // The skin that the cloth may meet comes along as points that nobody draws, and moves with her like the rest.
    // At a free hem the eight points of bare skin can be on the wrong side of a moving
    // leg. Follow the actual surface underneath, with its bones and (for a skirt) its ties.
    let lining = lower
        .iter()
        .copied()
        .filter(|under| swinging_top(it) && (under.piece.cage.is_some() || under.piece.about.kind_of == "trousers"))
        .max_by_key(|under| under.wears.layer);
    let mut skin: Vec<Point> = Vec::new();
    let mut known: HashMap<(bool, usize), u16> = HashMap::new();
    let keeps: Vec<[u32; 6]> = points
        .iter()
        .zip(&anchors)
        .enumerate()
        .map(|(k, (point, anchor))| {
            // A seam can lie halfway between two stitches which the cage pulls in different
            // directions. Follow the actual moving triangle instead of only its closest corner.
            if let Some(&[a, b, c]) = sewn.get(&k) {
                let [p, q, r] = [a, b, c].map(|i| points[i as usize].at);
                let out = (q - p).cross(r - p);
                let area = out.length_squared();
                if area > 1e-14 {
                    let d = point.at - p;
                    let u = d.cross(r - p).dot(out) / area;
                    let v = (q - p).cross(d).dot(out) / area;
                    let h = d.dot(out) / area.sqrt();
                    if u.min(v).min(1.0 - u - v) > -0.2 {
                        return [a | 0x80000000, b, c, u.to_bits(), v.to_bits(), h.to_bits()];
                    }
                }
            }
            let spot = it.points[point.spot];
            let below = lining.filter(|_| point.tie.is_some()).and_then(|under| {
                let hit = under.near.closest(spot, 0.09)?;
                if hit.front < -0.003 || under.at_rim(&hit) {
                    return None;
                }
                let triangle = under.piece.shell.triangles[hit.triangle as usize];
                let centre = triangle[hit.share.max_position()];
                let around = under.piece.shell.around(centre as usize);
                let meets = std::array::from_fn(|i| around.get(i).copied().unwrap_or(centre) as usize);
                Some((under, meets))
            });
            let meets = below.map_or_else(|| shell.meets[point.spot].map(usize::from), |(_, meets)| meets);
            let probes = meets.map(|k| {
                *known.entry((below.is_some(), k)).or_insert_with(|| {
                    let (at, normal, joints, weights, tie) = if let Some((under, _)) = below {
                        let at = under.points[k];
                        let tie =
                            cage.as_ref().filter(|c| under.piece.cage.is_some() && at.z < c.line).and_then(|c| c.near.closest(at, 1.0)).map(|hit| hit.triangle);
                        (at, under.ways[k], under.piece.shell.joints[k], under.piece.shell.weights[k], tie)
                    } else {
                        (wearer.points[k], wearer.ways[k], base.joints[k], base.weights[k], None)
                    };
                    skin.push(Point { at, normal, joints, weights, tie, tangent: normal.any_orthonormal_vector().extend(1.0), spot: k });
                    skin.len() as u16 - 1
                })
            });
            let front = before(
                spot,
                &probes.map(|i| {
                    let p = &skin[usize::from(i)];
                    (p.at, p.normal)
                }),
            );
            let room = below.map_or(told[point.spot].1, |(under, _)| (under.thick + it.thick) / 2.0 + 0.003);
            let least = room.min(front - 0.0004);
            let least = ((least - LOWEST) * 1e5).round().clamp(0.0, 65535.0) as u32;
            let two = |k: usize| u32::from(probes[k]) | u32::from(probes[k + 1]) << 16;
            // The seat still follows the skin. Further down, its probes can belong to
            // the opposite leg in a turn. Fade to a fold's depth above the knee.
            let limit = match (&cage, point.tie) {
                (_, None) | (None, _) => 0,
                _ if coat.is_some() => 800,
                (Some(cage), _) => {
                    let below = cage.line - spot.z;
                    1500 + (3000.0 * ((0.35 - below) / 0.13).clamp(0.0, 1.0)) as u32
                }
            };
            [*anchor, two(0), two(2), two(4), two(6), least | limit << 16]
        })
        .collect();

    let back = |it: Vec3| (axes::way(it.into()) / axes::UNIT).to_array();
    let way = |it: Vec3| axes::way(it.into()).to_array();
    let shares = |it: &[f32; 8]| {
        let mut out = it.map(|it| (it * 65535.0).round() as i32);
        out[0] += 65535 - out.iter().sum::<i32>();
        out.map(|it| it.max(0) as u16)
    };
    let mut out = Writer::default();
    let all = points.iter().chain(&skin);
    out.put("points", "f32x3", &all.clone().map(|it| back(it.at)).collect::<Vec<_>>());
    out.put("normals", "f32x3", &points.iter().map(|it| way(it.normal.normalize_or(Vec3::Z))).chain(skin.iter().map(|it| way(it.normal))).collect::<Vec<_>>());
    out.put("tangents", "f32x4", &all.clone().map(|it| axes::tangent(it.tangent.to_array())).collect::<Vec<_>>());
    out.put(
        "uv0",
        "f32x2",
        &used
            .iter()
            .map(|k| piece.uv[*k as usize].to_array())
            .chain(laces().map(|it| it.uv.to_array()))
            .chain(skin.iter().map(|_| [0.0; 2]))
            .collect::<Vec<_>>(),
    );
    // A stocking that one looks through has its pattern around the leg.
    let around = (piece.about.kind_of == "hose" && it.wears.stuff.iter().any(|it| it.clear)).then(|| around::legs(shell));
    if let Some(lies) = &around {
        let pulled = around::pulled(shell, &it.points, lies);
        out.put(
            "colors",
            "u8x4",
            &points
                .iter()
                .map(|it| [(pulled[it.spot] * 127.5).round().clamp(0.0, 255.0) as u8, 255, 255, 255])
                .chain(skin.iter().map(|_| [255; 4]))
                .collect::<Vec<_>>(),
        );
    }
    // Where each point lies on its artwork, in the same four bytes.
    if around.is_none() && !flats.is_empty() {
        out.put(
            "colors",
            "u8x4",
            &arts.iter().map(|it| art::Flat::bytes(*it)).chain(laces().map(|_| [0; 4])).chain(skin.iter().map(|_| [0; 4])).collect::<Vec<_>>(),
        );
    }
    let matched = if it.wears.along { Some(seams::matched(piece)) } else { None };
    let grain = matched.as_ref().unwrap_or(&piece.grain);
    let lies = |at: usize| {
        around
            .as_ref()
            .map_or_else(
                || grain[used[at] as usize],
                |it| {
                    let it = it[points[at].spot];
                    glam::Vec2::new(it.x * around::TURN, it.y)
                },
            )
            .to_array()
    };
    out.put("uv1", "f32x2", &(0..used.len()).map(lies).chain(laces().map(|it| it.uv.to_array())).chain(skin.iter().map(|_| [0.0; 2])).collect::<Vec<_>>());
    out.put("indices", "u32", &indices);
    out.put("joints", "u16x8", &all.clone().map(|it| it.joints).collect::<Vec<_>>());
    out.put("weights", "u16x8", &all.clone().map(|it| shares(&it.weights)).collect::<Vec<_>>());
    out.put("keeps", "u32x6", &keeps);
    // For whoever measures it: how it was sewn, on the body that it was cut on.
    out.put(
        "sewn",
        "f32x3",
        &used.iter().map(|k| piece.points[*k as usize].to_array()).chain(laces().map(|it| shell.points[it.spot as usize].to_array())).collect::<Vec<_>>(),
    );
    // 0 is the cloth itself, 1 what is sewn on, and 2 something small of that.
    out.put(
        "sewn_on",
        "u8",
        &used.iter().map(|k| piece.of[*k as usize].as_ref().err().map_or(0, |it| 1 + u8::from(it.small))).chain(laces().map(|_| 1)).collect::<Vec<u8>>(),
    );
    let swings = points.iter().any(|it| it.tie.is_some());
    // Where a waistcoat or a short jacket ends over the skirt. Above that the skirt cannot go anywhere.
    let held = rides.map_or(f32::MAX, |skirt| {
        laid.iter()
            .enumerate()
            .filter(|(k, over)| {
                over.wears.layer > skirt.wears.layer && !over.firm && over.piece.about.kind_of == "top" && ridden(base, wearer, laid, *k).is_none()
            })
            .map(|(_, over)| lowest(over))
            .fold(f32::MAX, f32::min)
    });
    if let (Some(cage), Some(skirt)) = (&cage, rides) {
        if swings {
            let tie = |it: &Option<u32>| {
                it.map_or([0, 0, 0, 0], |t| {
                    let [a, b, c] = cage.triangles[t as usize];
                    [a, b, c, 0]
                })
            };
            out.put("proxy_points", "u32x4", &all.clone().map(|it| tie(&it.tie)).collect::<Vec<_>>());
            // A lower pin line can run through the middle of a row of the shared cage.
            // Ease into the swing instead of changing from fully fitted to fully free in one stitch.
            let follows = |p: &Point| {
                if p.tie.is_none() {
                    0.0
                } else if coat.is_some() {
                    ((cage.line - p.at.z) / FREED).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            };
            out.put("proxy_shares", "f32", &all.map(follows).collect::<Vec<_>>());
            let file = &skirt.piece.file;
            if !slit.is_empty() {
                out.put("slit", "u32x2", &slit);
            }
            if coat.is_some() {
                out.put("coat", "u8", &[1u8]);
                if let Some(legs) = laid.iter().find(|it| it.piece.about.kind_of == "trousers") {
                    out.put("trousers", "f32x3", &legs.points);
                    out.put("trouser_indices", "u32x3", &legs.piece.shell.triangles);
                }
            }
            let (was, now) = (ways(&skirt.piece.cage.as_ref().expect("it has one").0, &cage.triangles), ways(&cage.points, &cage.triangles));
            let given = file.get::<[f32; 3]>("p0_rest_normals").unwrap_or_default();
            let side = if was.iter().zip(given).map(|(a, b)| a.dot(axes::way(*b))).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
            for (entry, about) in file.names().filter(|(entry, _)| entry.starts_with("p0_")) {
                match entry {
                    "p0_indices" => {
                        out.put(entry, "u32", bytemuck::cast_slice::<[u32; 3], u32>(&cage.triangles));
                    }
                    "p0_map_Fullness" => {
                        // The cloth that it was cut from stays, so on slim hips it falls in deeper folds. A little more lets a leg out.
                        let around = |points: &[Vec3]| {
                            cage.triangles
                                .iter()
                                .map(|t| {
                                    let [a, b, c] = t.map(|k| points[k as usize]);
                                    [(a, b), (b, c), (c, a)].map(|(a, b)| (b - a).truncate().length()).iter().sum::<f32>()
                                })
                                .sum::<f32>()
                        };
                        let more = (around(&skirt.piece.cage.as_ref().expect("it has one").0) / around(&cage.points)).max(1.0) * GIVES;
                        let (low, high) = cage.points.iter().fold((f32::MAX, cage.line), |(low, high), at| (low.min(at.z), high));
                        out.put(
                            entry,
                            "f32",
                            &file
                                .get::<f32>(entry)
                                .unwrap_or_default()
                                .iter()
                                .zip(&cage.points)
                                .map(|(it, at)| 1.0 + (it * more - 1.0).max(0.0) * ((high - at.z) / (high - low)).clamp(0.0, 1.0))
                                .collect::<Vec<_>>(),
                        );
                    }
                    "p0_map_MaxDistance" => {
                        let free = file.get::<f32>(entry).unwrap_or_default();
                        out.put(
                            entry,
                            "f32",
                            &free.iter().zip(&cage.points).map(|(free, at)| free * ((held.min(pinned) - at.z) / FREED).clamp(0.0, 1.0)).collect::<Vec<_>>(),
                        );
                    }
                    "p0_rest_points" => {
                        out.put(entry, "f32x3", &cage.points.iter().map(|it| back(*it)).collect::<Vec<_>>());
                    }
                    "p0_rest_normals" => {
                        out.put(entry, "f32x3", &now.iter().map(|it| way(*it * side)).collect::<Vec<_>>());
                    }
                    _ => {
                        out.copy(entry, &about.kind, file.bytes(entry).unwrap_or_default());
                    }
                }
            }
        }
    }
    // One of them says for all which skin nobody sees.
    if index == 0 {
        let some = |of: &mut dyn Iterator<Item = Option<u32>>| {
            of.enumerate().filter(|(_, it)| it.is_some_and(|it| hidden.skin[it as usize])).map(|it| it.0 as u32).collect::<Vec<u32>>()
        };
        // Her foot as it stands in these shoes, by the points that everybody shares and by those of her raw body.
        let sloped = |k: usize| wearer.points[k] != flat.points[k];
        let foot: Vec<u32> = (0..wearer.points.len()).filter(|k| sloped(*k)).map(|k| k as u32).collect();
        if !foot.is_empty() {
            out.put("foot", "u32", &foot).put("foot_at", "f32x3", &foot.iter().map(|k| wearer.points[*k as usize]).collect::<Vec<_>>());
            let raw: Vec<u32> = (0..wearer.body.len() as u32).filter(|k| sloped(wearer.body[*k as usize] as usize)).collect();
            out.put("foot_raw", "u32", &raw).put(
                "foot_raw_at",
                "f32x3",
                &raw.iter().map(|k| back(wearer.points[wearer.body[*k as usize] as usize])).collect::<Vec<_>>(),
            );
        }
        out.put("covers", "u32", &some(&mut wearer.body.iter().map(|it| Some(*it))));
        out.put("covers_face", "u32", &some(&mut wearer.face.iter().copied()));
    }
    let mut pattern = rides.filter(|_| swings).and_then(|skirt| skirt.piece.about.cage.clone());
    if let (Some(pattern), Some(outer)) = (&mut pattern, coat.and_then(|it| it.piece.about.cage.as_ref())) {
        let reach = pattern.config["MaxDistance"].clone();
        pattern.config = outer.config.clone();
        pattern.config["MaxDistance"] = reach;
    }
    let about = header(it, pattern, &counts, bones, name);
    Ok((out, about))
}

fn header(it: &Laid, cage: Option<Cage_>, counts: &[(u32, u32)], bones: &[raw::Bone], name: &str) -> raw::Cloth {
    let main = it.wears.stuff.first().map_or("", |it| it.part.as_str());
    let parts: Vec<String> = it
        .piece
        .about
        .sections
        .iter()
        .map(|it| it.part.clone())
        .chain(it.wears.art.iter().map(|_| main.to_owned()))
        .chain(it.wears.edges.iter().map(|it| format!("{it:?}")))
        .collect();
    let sections = parts
        .iter()
        .zip(counts)
        .enumerate()
        .map(|(k, (part, (first, count)))| raw::Section {
            slot: format!("{}_{part}", it.piece.name),
            slot_index: k as u32,
            material: String::new(),
            first: *first,
            count: *count,
            casts_shadow: true,
            ..Default::default()
        })
        .collect();
    raw::Cloth {
        source: name.into(),
        sections,
        bones: bones.to_vec(),
        influences: 8,
        proxies: u32::from(cage.is_some()),
        config: serde_json::Value::Array(cage.iter().map(|it| it.config.clone()).collect()),
        patterns: vec![cage.map_or_else(Default::default, |it| it.pattern)],
        slots: parts.into_iter().map(|name| raw::Slot { name, ..Default::default() }).collect(),
        ..Default::default()
    }
}
