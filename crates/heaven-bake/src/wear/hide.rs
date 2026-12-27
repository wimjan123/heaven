//! What nobody ever sees under the clothes: skin and cloth. What is not there cannot come through.

use glam::Vec3;
use rayon::prelude::*;

use super::{
    layers::Laid,
    near::Near,
    skin::{Base, Wearer},
};

/// Keep faces near an opening, measured in metres plus an allowance proportional to the gap below the cloth.
/// Wide openings need a larger margin when the wearer moves.
const UNDER_CLOTHES: [f32; 2] = [0.018, 1.5];
const UNDER_WIDE: [f32; 2] = [0.032, 2.5];
/// A skirt that swings shows what is under it far above its hem when she takes a long step: this share of its length.
const UNDER_SWINGING: [f32; 2] = [0.42, 0.5];
const CLOTH: [f32; 2] = [0.035, 1.3];
/// A shoe was made around a foot that nobody sees, so a foot may stand a little out of it, and toes never count. Metres into the foot and out of it.
const INTO: f32 = 0.030;
const OUT: f32 = 0.025;
const SLEEVE: [f32; 2] = [0.030, 0.8];
const MOTION: f32 = 0.008;
/// Cloth further away than this covers nothing.
const FAR: f32 = 0.12;

/// Metres beside cloth that one looks through where what lies under the rest of it still shows.
const BESIDE: f32 = 0.035;

/// Whether one looks through this triangle of the shell.
fn open(it: &Laid, triangle: u32) -> bool {
    let part = &it.piece.about.sections[usize::from(it.piece.shell.part[triangle as usize])].part;
    it.wears.stuff.iter().any(|it| it.clear && it.part == *part)
}

pub struct Hidden {
    pub skin: Vec<bool>,
    /// For each piece the points of its shell.
    pub cloth: Vec<Vec<bool>>,
    /// The same, for small things that are sewn on there. Those go as soon as something lies over them, because half a button
    /// would come through it.
    pub small: Vec<Vec<bool>>,
}

/// The points where a piece ends in sight, from the lowest up: those of its body, and those of its sleeves. Nobody looks at a hip
/// through the end of a sleeve that hangs beside it.
struct Openings([Ends; 2]);

struct Ends(Vec<Vec3>);

impl Openings {
    fn of(it: &Laid, above: &[&Laid]) -> Self {
        Self([false, true].map(|sleeve| Ends::of(it, above, sleeve)))
    }

    fn within(&self, at: Vec3, reach: f32, sleeve: bool) -> bool {
        self.0[usize::from(sleeve)].within(at, reach)
    }
}

impl Ends {
    fn of(it: &Laid, above: &[&Laid], sleeve: bool) -> Self {
        let ends = |it: &Laid, some: Option<bool>| {
            it.points
                .iter()
                .zip(&it.piece.shell.open)
                .zip(&it.piece.shell.arm)
                .filter(|((_, open), arm)| **open && some.is_none_or(|it| it == **arm))
                .map(|((at, _), _)| *at)
                .collect::<Vec<_>>()
        };
        let mut out = ends(it, Some(sleeve));
        for over in above {
            // What is tucked in under something else is no opening.
            let theirs = Self::sorted(ends(over, None));
            out.retain(|at| {
                !over
                    .near
                    .closest(*at, 0.05)
                    .is_some_and(|hit| hit.front < 0.003 && !open(over, hit.triangle) && !over.at_rim(&hit) && !theirs.within(*at, 0.012))
            });
        }
        Self::sorted(out)
    }

    fn sorted(mut all: Vec<Vec3>) -> Self {
        all.sort_by(|a, b| a.z.total_cmp(&b.z));
        Self(all)
    }

    fn within(&self, at: Vec3, reach: f32) -> bool {
        let first = self.0.partition_point(|it| it.z < at.z - reach);
        self.0[first..].iter().take_while(|it| it.z <= at.z + reach).any(|it| it.distance_squared(at) < reach * reach)
    }
}

/// Inside a trouser leg or where a sleeve joins the side, the nearest cloth can belong to
/// the other side of a crease. Keep the whole patch if any of it reaches an opening or bare skin.
fn enclose(points: &[Vec3], triangles: &[[u32; 3]], skin: &mut [bool], inside: &[bool]) {
    let visible = |i: &u32| !skin[*i as usize];
    let edges: Vec<u32> = triangles
        .iter()
        .filter_map(|t| {
            let first = t.iter().copied().find(visible)?;
            Some(t.map(|i| if visible(&i) { i } else { first }))
        })
        .flatten()
        .collect();
    let parts = crate::cloth::parts(points, &edges);
    let mut keep = vec![false; points.len()];
    for (i, part) in parts.iter().enumerate() {
        if !skin[i] && !inside[i] {
            keep[*part as usize] = true;
        }
    }
    for (hidden, part) in skin.iter_mut().zip(parts) {
        *hidden |= !keep[part as usize];
    }
}

/// A layer can itself have been cut away, for example tights inside shoes.
/// Only the opaque triangles still drawn can close an opening.
fn drawn(it: &Laid, gone: &[bool]) -> Option<Near> {
    if !gone.contains(&true) && !it.wears.stuff.iter().any(|part| part.clear) {
        return None;
    }
    let triangles: Vec<_> = it
        .piece
        .shell
        .triangles
        .iter()
        .enumerate()
        .filter(|(index, t)| !open(it, *index as u32) && !t.iter().all(|i| gone[*i as usize]))
        .map(|(_, t)| *t)
        .collect();
    Some(Near::new(&it.points, &it.ways, &triangles))
}

/// A fold may look closed from the nearest panel and still be open from the side.
/// Allow a millimetre where surfaces touch. Start a little off the surface itself.
fn shows(surface: &Near, cover: &[&Near], at: Vec3, normal: Vec3) -> bool {
    [normal, Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y]
        .into_iter()
        .any(|eye| !cover.iter().any(|it| it.blocks(at, eye, -0.001, f32::INFINITY)) && !surface.blocks(at, eye, 0.0005, f32::INFINITY))
}

fn keep_triangles(points: &[Vec3], triangles: &[[u32; 3]], surface: &Near, cover: &[&Near], gone: &mut [bool]) {
    let exposed: Vec<_> = triangles
        .par_iter()
        .filter(|t| {
            if !t.iter().all(|i| gone[*i as usize]) {
                return false;
            }
            let [a, b, c] = t.map(|i| points[i as usize]);
            shows(surface, cover, (a + b + c) / 3.0, (b - a).cross(c - a).normalize_or_zero())
        })
        .collect();
    for t in exposed {
        for i in t {
            gone[*i as usize] = false;
        }
    }
}

pub fn hide(base: &Base, wearer: &Wearer, laid: &[Laid]) -> Hidden {
    let mut order: Vec<usize> = (0..laid.len()).collect();
    order.sort_by_key(|i| laid[*i].wears.layer);
    let above = |place: usize| order[place + 1..].iter().map(|i| &laid[*i]).collect::<Vec<_>>();
    let openings: Vec<Openings> = (0..order.len()).into_par_iter().map(|place| Openings::of(&laid[order[place]], &above(place))).collect();
    let toe = |joint: u16| {
        let name = base.bones[usize::from(joint)].as_str();
        name.starts_with("ball") || name.contains("toe")
    };
    let covered = |at: Vec3, way: Vec3, toe: bool, sleeve: bool, from: usize, rule: &(dyn Fn(&Laid) -> [f32; 2] + Sync)| {
        let mut inside = false;
        let hidden = order[from..].iter().zip(&openings[from..]).any(|(over, ends)| {
            let over = &laid[*over];
            let some = over.wears.stuff.iter().any(|it| it.clear);
            if over.clear && (over.firm || over.wears.stuff.len() == 1) {
                return false;
            }
            if over.firm {
                // It covers whatever one meets it from, going straight out of the foot, and three centimetres above that as well, or one would look past the leg onto the lining.
                let from = at - way * INTO;
                return toe
                    || at.z < 0.45
                        && [Vec3::ZERO, Vec3::Z * if way.z < -0.4 { 0.0 } else { 0.03 }].iter().all(|up| over.near.blocks(from + *up, way, 0.0, INTO + OUT));
            }
            let Some(hit) = over.near.closest(at, FAR) else { return false };
            if some && (open(over, hit.triangle) || over.near.closest_of(at, hit.far + BESIDE, |it| open(over, it)).is_some()) {
                return false;
            }
            let [stays, more] = rule(over);
            let reach = stays + MOTION + more * (-hit.front).max(0.0);
            if over.at_rim(&hit) || ends.within(at, reach, sleeve) {
                return false;
            }
            if from == 0 {
                inside |= !ends.within(at, reach, !sleeve);
            }
            hit.front < 0.002
        });
        (hidden, inside)
    };
    let swings = |over: &Laid| over.piece.cage.is_some();
    // From the hips down, because a dress begins at her shoulders.
    let hips = wearer.points[..base.body].iter().zip(&base.limbs).filter(|(_, limb)| limb[2] + limb[3] > 0.5).map(|(at, _)| at.z).fold(0.0, f32::max);
    let far =
        laid.iter().filter(|it| swings(it)).map(|it| (hips - it.points.iter().map(|at| at.z).fold(f32::MAX, f32::min)) * UNDER_SWINGING[0]).fold(0.1, f32::max);
    let wide = |over: &Laid| over.piece.about.kind_of == "apron";
    let (mut skin, inside): (Vec<bool>, Vec<bool>) = wearer
        .points
        .par_iter()
        .zip(&wearer.ways)
        .zip(&base.limbs)
        .zip(&base.joints)
        .map(|(((at, way), limb), joints)| {
            covered(*at, *way, toe(joints[0]), limb[0] + limb[1] > 0.5, 0, &|over| {
                if swings(over) && limb[2] + limb[3] > 0.3 {
                    [far, UNDER_SWINGING[1]]
                } else if wide(over) {
                    UNDER_WIDE
                } else {
                    UNDER_CLOTHES
                }
            })
        })
        .unzip();
    if skin.iter().zip(&inside).any(|(hidden, here)| !hidden && *here) {
        enclose(&wearer.points, &base.triangles, &mut skin, &inside);
    }
    let (mut cloth, mut small) = (vec![Vec::new(); laid.len()], vec![Vec::new(); laid.len()]);
    // Work inwards so a missing piece of an outer layer cannot hide the next one.
    let mut surfaces: Vec<Option<Near>> = Vec::new();
    for (place, index) in order.iter().enumerate().rev() {
        let it = &laid[*index];
        let outer = above(place);
        let cover: Vec<_> = outer.iter().zip(surfaces.iter().rev()).map(|(over, surface)| surface.as_ref().unwrap_or(&over.near)).collect();
        cloth[*index] = it
            .points
            .par_iter()
            .zip(&it.ways)
            .zip(&it.piece.shell.arm)
            .zip(&it.piece.shell.joints)
            .map(|(((at, way), arm), joints)| {
                !it.firm
                    && covered(*at, *way, toe(joints[0]), *arm, place + 1, &|over| {
                        if *arm {
                            SLEEVE
                        } else if swings(over) && it.piece.about.kind_of == "hose" {
                            [far, UNDER_SWINGING[1]]
                        } else if wide(over) {
                            UNDER_WIDE
                        } else {
                            CLOTH
                        }
                    })
                    .0
            })
            .collect();
        let hidden = &mut cloth[*index];
        let sleeve = it.sleeves && outer.iter().any(|over| over.sleeves && !over.clear);
        if sleeve {
            // The shirt and the armhole can be on opposite sides of a crease.
            // Check the whole opening before letting the outer sleeve cover it.
            hidden.par_iter_mut().enumerate().for_each(|(i, gone)| {
                let p = it.points[i];
                let joint = &base.bones[it.piece.shell.joints[i][0] as usize];
                if !*gone
                    && (joint.starts_with("upperarm") || joint.starts_with("clavicle") || joint.starts_with("spine_05"))
                    && outer.iter().any(|over| over.sleeves && !over.clear && over.near.closest(p, FAR).is_some_and(|hit| !open(over, hit.triangle)))
                {
                    *gone = !shows(&it.near, &cover, p, it.ways[i]);
                }
            });
        }
        // Keep a stocking visible through the gaps between shoe straps.
        if sleeve || it.piece.about.kind_of == "hose" && outer.iter().any(|over| over.firm) {
            keep_triangles(&it.points, &it.piece.shell.triangles, &it.near, &cover, hidden);
        }
        surfaces.push(drawn(it, hidden));
        small[*index] = it
            .points
            .par_iter()
            .zip(&it.ways)
            .zip(&it.piece.shell.arm)
            .map(|((at, way), arm)| {
                // The middle of it, a little outside the cloth.
                let at = *at + *way * 0.001;
                order[place + 1..].iter().zip(&openings[place + 1..]).any(|(over, ends)| {
                    laid[*over].near.closest(at, FAR).is_some_and(|hit| hit.front < 0.002 && !open(&laid[*over], hit.triangle) && !laid[*over].at_rim(&hit))
                        || ends.within(at, 0.006, *arm)
                })
            })
            .collect();
    }
    let cover: Vec<_> = order.iter().zip(surfaces.iter().rev()).map(|(i, surface)| surface.as_ref().unwrap_or(&laid[*i].near)).collect();
    // The renderer moves individual points on the bust and cuts whole triangles on the body.
    skin.par_iter_mut().enumerate().skip(base.body).for_each(|(i, gone)| {
        if *gone && shows(&wearer.near, &cover, wearer.points[i], wearer.ways[i]) {
            *gone = false;
        }
    });
    keep_triangles(&wearer.points, &base.triangles, &wearer.near, &cover, &mut skin);
    Hidden { skin, cloth, small }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stocking_shows_only_in_the_opening() {
        let stocking = [Vec3::new(-0.2, -0.2, 0.0), Vec3::new(0.2, -0.2, 0.0), Vec3::new(0.0, 0.2, 0.0)];
        let patch = [[0, 1, 2]];
        let surface = Near::new(&stocking, &[Vec3::Z; 3], &patch);
        let shoe = [
            Vec3::new(-1., -1., -1.),
            Vec3::new(1., -1., -1.),
            Vec3::new(1., 1., -1.),
            Vec3::new(-1., 1., -1.),
            Vec3::new(-1., -1., 1.),
            Vec3::new(1., -1., 1.),
            Vec3::new(1., 1., 1.),
            Vec3::new(-1., 1., 1.),
        ];
        let sides = [[0, 1, 2], [0, 2, 3], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7], [4, 5, 6], [4, 6, 7]];
        for (triangles, closed) in [(&sides[..], true), (&sides[..10], false)] {
            let outer = Near::new(&shoe, &[Vec3::Z; 8], triangles);
            let mut hidden = [true; 3];
            keep_triangles(&stocking, &patch, &surface, &[&outer], &mut hidden);
            assert_eq!(hidden, [closed; 3]);
        }
    }

    #[test]
    fn only_a_patch_cut_off_from_every_opening_goes() {
        // Two creases separated by covered skin. The second runs over a UV seam to the cuff.
        let points = [0., 1., 2., 3., 4., 4., 5.].map(|x| Vec3::X * x);
        let mut skin = [false, false, true, false, false, false, false];
        let inside = [true, true, false, true, true, true, false];
        enclose(&points, &[[0, 1, 2], [2, 3, 4], [2, 5, 6]], &mut skin, &inside);
        assert_eq!(skin, [true, true, true, false, false, false, false]);
    }
}
