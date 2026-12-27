//! Which region of a thing presses on the ground, when, and how hard, out of the points that the solver worked with.

use std::f32::consts::{FRAC_PI_2, PI};

use glam::{Quat, Vec2, Vec3, vec2};
use heaven_asset::{Contact, Print};
use rapier3d::parry::{
    query::{PointQuery, ShapeCastOptions, cast_shapes},
    shape::Triangle,
};

use crate::{
    About, Lay,
    hull::{Form, pose, vector},
    run::{LOOK, Load, Touch},
    solid::Solids,
};

/// Whatever is less than this from the ground touches it, in metres.
const SKIN: f32 = 0.0015;
/// Two points nearer than this are one region.
const NEXT: f32 = 0.03;
/// Two ways out of the ground that differ less than about 11 degrees are the same side.
const SAME: f32 = 0.98;
/// Looks in one contact, together a sixtieth of a second.
const LOOKS: usize = 4;
/// Slower than this, in metres a second, a part lies down and gives no blow.
const BLOW: f32 = 0.05;
/// Half of the size of the smallest print, in metres.
const LEAST: f32 = 0.0005;

/// A region that presses in one look.
struct Region {
    body: usize,
    form: usize,
    normal: Vec3,
    at: Vec3,
    print: Print,
    impulse: Vec3,
    comes: f32,
    /// Metres a second over the ground.
    way: Vec3,
}

/// The part of a form under a plane, as points in the world around it.
fn under(form: &Form, lay: &Lay, normal: Vec3, limit: f32) -> Vec<Vec3> {
    match form {
        Form::Corners(points, edges) => {
            let points: Vec<Vec3> = points.iter().map(|it| lay.point(*it)).collect();
            let high = |it: Vec3| it.dot(normal) - limit;
            let mut made: Vec<Vec3> = points.iter().copied().filter(|it| high(*it) <= 0.0).collect();
            for [a, b] in edges {
                let (a, b) = (points[*a as usize], points[*b as usize]);
                let (over, below) = (high(a), high(b));
                if (over <= 0.0) != (below <= 0.0) {
                    made.push(a.lerp(b, over / (over - below)));
                }
            }
            made
        }
        Form::Pill(a, b, radius) => {
            let (x, y) = normal.any_orthonormal_pair();
            let ends = if a == b { vec![*a] } else { vec![*a, *b] };
            let round = |end: Vec3| {
                let end = lay.point(end);
                let high = (end.dot(normal) - limit).max(0.0);
                let wide = (high <= *radius).then(|| (radius * radius - high * high).sqrt());
                wide.into_iter().flat_map(move |wide| (0..16).map(move |it| end + (x * (it as f32 * PI / 8.0).cos() + y * (it as f32 * PI / 8.0).sin()) * wide))
            };
            ends.into_iter().flat_map(round).collect()
        }
    }
}

/// The corners around flat points, against the clock.
fn around(mut points: Vec<Vec2>) -> Vec<Vec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup_by(|a, b| a.distance_squared(*b) < 1e-10);
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = Vec2>| {
        let mut made: Vec<Vec2> = Vec::new();
        for it in points {
            while made.len() > 1 && (made[made.len() - 1] - made[made.len() - 2]).perp_dot(it - made[made.len() - 1]) <= 0.0 {
                made.pop();
            }
            made.push(it);
        }
        made.pop();
        made
    };
    let mut made = half(&mut points.iter().copied());
    made.extend(half(&mut points.iter().rev().copied()));
    made
}

/// The part of a shape on the side of a line that `out` points away from.
fn cut(shape: &[Vec2], at: Vec2, out: Vec2) -> Vec<Vec2> {
    let mut made = Vec::new();
    for (index, a) in shape.iter().enumerate() {
        let b = shape[(index + 1) % shape.len()];
        let (over, below) = ((*a - at).dot(out), (b - at).dot(out));
        if over <= 0.0 {
            made.push(*a);
        }
        if (over <= 0.0) != (below <= 0.0) {
            made.push(a.lerp(b, over / (over - below)));
        }
    }
    made
}

/// The smallest print around flat points, with its middle.
fn print(shape: &[Vec2]) -> (Vec2, Print) {
    let area = shape.iter().enumerate().map(|(index, it)| it.perp_dot(shape[(index + 1) % shape.len()])).sum::<f32>().abs() / 2.0;
    let mut best: Option<(f32, Vec2, Print)> = None;
    for (index, it) in shape.iter().enumerate() {
        let Some(along) = (shape[(index + 1) % shape.len()] - *it).try_normalize() else { continue };
        let across = vec2(along.y, -along.x);
        let (low, high) =
            shape.iter().map(|it| vec2(it.dot(across), it.dot(along))).fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(a, b), it| (a.min(it), b.max(it)));
        let (half, middle) = ((high - low) / 2.0, (high + low) / 2.0);
        let size = half.x.max(LEAST) * half.y.max(LEAST);
        if best.is_none_or(|it| size < it.0 * 0.999) {
            let (half, long) = if half.x > half.y { (vec2(half.y, half.x), across) } else { (half, along) };
            let mut yaw = (-long.x).atan2(long.y);
            // A print has no front, so half a turn is no turn.
            if yaw > FRAC_PI_2 {
                yaw -= PI;
            } else if yaw <= -FRAC_PI_2 {
                yaw += PI;
            }
            let full = 4.0 * half.x * half.y;
            let print = Print { half: half.max(Vec2::splat(LEAST)), yaw, oval: full > 1e-9 && area < 0.9 * full };
            best = Some((size, across * middle.x + along * middle.y, print));
        }
    }
    let point = Print { half: Vec2::splat(LEAST), yaw: 0.0, oval: false };
    best.map_or((shape.first().copied().unwrap_or_default(), point), |it| (it.1, it.2))
}

/// Which of its parts a point belongs to.
fn part(about: &About, on: Vec3) -> usize {
    let Some(parts) = about.shape.as_compound() else { return 0 };
    let own = vector(about.sits().inverse().point(on));
    let far = parts.shapes().iter().map(|(at, it)| it.distance_to_point(at, own, true));
    far.enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |it| it.0)
}

/// Whether the ground is straight between two points of it, so that whatever lies on both lies on all of it.
fn joined(a: Vec3, b: Vec3, normal: Vec3, solids: &Solids) -> bool {
    a.distance(b) < NEXT
        || [0.25, 0.5, 0.75].into_iter().all(|share| {
            let at = a.lerp(b, share);
            solids.ray(at + normal * SKIN, at - normal * SKIN).is_some()
        })
}

/// What presses in one look, region by region. `lays` is where it is at the end of that look, and `before` at its beginning.
fn regions(load: &Load, before: &[Lay], lays: &[Lay], touches: &[Touch], solids: &Solids, speeds: &[f32]) -> Vec<Region> {
    let known: Vec<(usize, Vec3)> = touches.iter().map(|it| (part(&load.bodies[it.body], it.on), lays[it.body].point(it.on))).collect();
    let ground = |it: usize| known[it].1 - touches[it].normal * touches[it].over;
    let mut group: Vec<usize> = (0..touches.len()).collect();
    for a in 0..touches.len() {
        for b in 0..a {
            let (one, two) = (&touches[a], &touches[b]);
            let alike = one.body == two.body && known[a].0 == known[b].0 && one.normal.dot(two.normal) > SAME;
            if alike && (speeds[a] > 0.0) == (speeds[b] > 0.0) && group[a] != group[b] && joined(ground(a), ground(b), one.normal, solids) {
                let (from, to) = (group[a].max(group[b]), group[a].min(group[b]));
                group.iter_mut().filter(|it| **it == from).for_each(|it| *it = to);
            }
        }
    }
    let members = |it: usize| (0..touches.len()).filter(|other| group[*other] == it).collect::<Vec<_>>();
    let groups: Vec<Vec<usize>> = (0..touches.len()).filter(|it| group[*it] == *it).map(members).collect();
    let middle = |own: &[usize]| own.iter().map(|it| known[*it].1).sum::<Vec3>() / own.len() as f32;
    let middles: Vec<Vec3> = groups.iter().map(|it| middle(it)).collect();
    let mut made = Vec::new();
    for (index, own) in groups.iter().enumerate() {
        let (body, form) = (touches[own[0]].body, known[own[0]].0);
        let normal = own.iter().map(|it| touches[*it].normal * touches[*it].impulse.length().max(1e-9)).sum::<Vec3>().normalize_or(touches[own[0]].normal);
        // Seen from out of the ground, with Y up.
        let ahead = if normal.y.abs() < 0.9 { Vec3::Y } else { Vec3::Z };
        let y = ahead.reject_from_normalized(normal).normalize();
        let x = y.cross(normal);
        let flat = |it: Vec3| vec2(it.dot(x), it.dot(y));
        let limit = own.iter().map(|it| known[*it].1.dot(normal)).fold(f32::NEG_INFINITY, f32::max) + SKIN;
        let points = under(&load.bodies[body].forms[form], &lays[body], normal, limit);
        // The ground is only as flat as it is. Where it bends away, nothing presses.
        let middle_on = own.iter().map(|it| ground(*it)).sum::<Vec3>() / own.len() as f32;
        let pulled = |it: Vec3| {
            let on = it + normal * (middle_on - it).dot(normal);
            let share = [1.0, 0.75, 0.5, 0.25, 0.1].into_iter().find(|share| joined(middle_on, middle_on.lerp(on, *share), normal, solids));
            flat(middle_on.lerp(on, share.unwrap_or(0.0)))
        };
        // Include the points that actually took the impulse, even if the body has already rocked back.
        let mut shape = around(points.into_iter().map(pulled).chain(own.iter().map(|it| flat(ground(*it)))).collect());
        // Another region of the same part has its own half.
        for (other, it) in groups.iter().enumerate().filter(|(other, it)| *other != index && touches[it[0]].body == body && known[it[0]].0 == form) {
            if let Some(out) = flat(middles[other] - middles[index]).try_normalize()
                && touches[it[0]].normal.dot(normal) > 0.5
            {
                shape = cut(&shape, flat((middles[index] + middles[other]) / 2.0), out);
            }
        }
        if shape.is_empty() {
            shape = around(own.iter().map(|it| flat(known[*it].1)).collect());
        }
        let (at, print) = print(&shape);
        let high = own.iter().map(|it| known[*it].1.dot(normal) - touches[*it].over).sum::<f32>() / own.len() as f32;
        let at = x * at.x + y * at.y + normal * high;
        let on = lays[body].inverse().point(at);
        let way = ((at - before[body].point(on)) / LOOK).reject_from_normalized(normal);
        // Preserve the sum of the work of the individual blows when drawing them as one.
        let weight = |i: &usize| (-touches[*i].impulse.dot(normal)).max(0.0);
        let comes = own.iter().map(|i| weight(i) * speeds[*i]).sum::<f32>() / own.iter().map(weight).sum::<f32>().max(1e-9);
        made.push(Region { body, form, normal, at, print, comes, impulse: own.iter().map(|it| touches[*it].impulse).sum(), way });
    }
    made
}

/// A contact that is still being added to.
struct Open {
    body: usize,
    form: usize,
    first: usize,
    looks: usize,
    /// The hardest look, and how hard.
    hardest: f32,
    /// The middle at its beginning, weighed by how hard each look presses, and the sum of those weights.
    at: Vec3,
    weight: f32,
    normal: Vec3,
    slip: Vec3,
    impulse: Vec3,
    print: Print,
    /// Metres a second straight in, for a part that was in the air just before, and otherwise 0.
    comes: f32,
}

impl Open {
    fn takes(&self, it: &Region) -> bool {
        let (own, other) = (self.print.area(), it.print.area());
        self.body == it.body
            && self.form == it.form
            && it.comes == 0.0
            && self.looks < LOOKS
            && self.normal.dot(it.normal) > SAME
            && own.max(other) < 2.0 * own.min(other)
            && (self.at / self.weight + self.slip).distance(it.at) < 0.01 + 0.25 * self.print.half.y
    }

    fn add(&mut self, it: &Region) {
        let hard = it.impulse.length().max(1e-9);
        self.at += (it.at - self.slip) * hard;
        self.weight += hard;
        self.normal = (self.normal * self.impulse.length() + it.normal * hard).normalize_or(self.normal);
        if hard > self.hardest {
            (self.hardest, self.print) = (hard, it.print);
        }
        self.impulse += it.impulse;
        self.slip += it.way * LOOK;
        self.looks += 1;
    }
}

/// Everything that presses in a whole fall, in the order in which it begins. `second` is when the fall begins.
pub(crate) fn contacts(load: &Load, lays: &[Vec<Lay>], touches: &[Vec<Touch>], solids: &Solids, second: f32, source: u32) -> Vec<Contact> {
    let (mut open, mut done): (Vec<Open>, Vec<Open>) = Default::default();
    for (look, points) in touches.iter().enumerate() {
        let mut goes = Vec::new();
        // Compare the places on the body, before grouping points into prints. A board can keep
        // pressing on one edge while its far edge strikes the very same plane.
        let speed = |it: &Touch| {
            let Some(before) = look.checked_sub(1) else { return 0.0 };
            let (was, is) = (&lays[before][it.body], &lays[look][it.body]);
            let fast = (was.point(it.on) - is.point(it.on)).dot(it.normal) / LOOK;
            let body = &load.bodies[it.body];
            let nearby = |old: &Touch| {
                old.body == it.body && old.normal.dot(it.normal) > SAME && old.on.distance(it.on) < NEXT && part(body, old.on) == part(body, it.on)
            };
            if fast > BLOW && !touches[before].iter().any(nearby) { fast } else { 0.0 }
        };
        let speeds: Vec<_> = points.iter().map(speed).collect();
        for it in regions(load, &lays[look], &lays[look + 1], points, solids, &speeds) {
            let far = |own: &Open| (own.at / own.weight + own.slip).distance(it.at);
            let known = open.iter().enumerate().filter(|own| own.1.takes(&it)).min_by(|a, b| far(a.1).total_cmp(&far(b.1))).map(|it| it.0);
            let mut own = known.map(|it| open.swap_remove(it)).unwrap_or_else(|| Open {
                body: it.body,
                form: it.form,
                first: look,
                looks: 0,
                hardest: 0.0,
                at: Vec3::ZERO,
                weight: 0.0,
                normal: it.normal,
                slip: Vec3::ZERO,
                impulse: Vec3::ZERO,
                print: it.print,
                comes: it.comes,
            });
            own.add(&it);
            goes.push(own);
        }
        // Whatever did not press now is over.
        done.append(&mut open);
        open = goes;
    }
    done.append(&mut open);
    done.sort_by_key(|it| (it.first, it.body, it.form));
    let close = |it: Open| Contact {
        from: second + it.first as f32 * LOOK,
        seconds: it.looks as f32 * LOOK,
        at: it.at / it.weight,
        normal: it.normal,
        impulse: it.impulse,
        print: it.print,
        slip: it.slip,
        comes: Some(it.comes),
        source,
    };
    done.into_iter().map(close).collect()
}

/// How far a thing is over the ground, straight down, or less than nothing when it is in it, but no less than `-far`. None when nothing is
/// within `far` under it. In metres.
pub(crate) fn gap(load: &Load, lays: &[Lay], solids: &Solids, far: f32) -> Option<f32> {
    let mut least: Option<f32> = None;
    for (it, lay) in load.bodies.iter().zip(lays) {
        let (low, high) = it.bounds(lay);
        let from = pose(&it.sits().within(&Lay::new(lay.at + Vec3::Z * far, lay.turn)));
        let (heart, middle) = (lay.point(it.middle).truncate(), lay.point(it.middle).z);
        // Seen from above, the ways across its edges, and how far the box around it reaches each way.
        let axes = [Vec3::X * it.half.x, Vec3::Y * it.half.y, Vec3::Z * it.half.z].map(|own| (lay.turn * own).truncate());
        let sides = axes.map(|own| own.perp().normalize_or_zero()).map(|way| (way, axes.iter().map(|own| own.dot(way).abs()).sum::<f32>()));
        let beside = |ground: &[Vec3; 3]| {
            sides.iter().any(|(way, reach)| {
                let far = ground.map(|at| (at.truncate() - heart).dot(*way));
                *way != Vec2::ZERO && (far.iter().all(|it| *it > *reach) || far.iter().all(|it| *it < -*reach))
            })
        };
        solids.triangles(low - Vec3::Z * far, high.with_z(middle), |[a, b, c]| {
            let way = (b - a).cross(c - a);
            // Nothing gets out of a wall by going up.
            if way.z.abs() < 0.3 * way.length() || a.z.min(b.z).min(c.z) > middle || beside(&[a, b, c]) {
                return;
            }
            let ground = Triangle::new(vector(a), vector(b), vector(c));
            let options = ShapeCastOptions { max_time_of_impact: 2.0 * far, ..Default::default() };
            let still = rapier3d::math::Pose::IDENTITY;
            if let Ok(Some(hit)) = cast_shapes(&from, vector(Vec3::NEG_Z), &*it.shape, &still, vector(Vec3::ZERO), &ground, options) {
                least = Some(least.map_or(hit.time_of_impact - far, |it| it.min(hit.time_of_impact - far)));
            }
        });
    }
    least
}

/// The way out of the ground at a point, on the side of `like`. Where two sides of it meet that is the one that is most like that. None when
/// there is no ground this near.
fn out(solids: &Solids, at: Vec3, like: Vec3) -> Option<Vec3> {
    let mut best: Option<(f32, Vec3)> = None;
    solids.triangles(at - NEXT, at + NEXT, |[a, b, c]| {
        let Some(own) = (b - a).cross(c - a).try_normalize() else { return };
        let own = if own.dot(like) < 0.0 { -own } else { own };
        let far = Triangle::new(vector(a), vector(b), vector(c)).distance_to_local_point(vector(at), true);
        let cost = far + SKIN * (1.0 - own.dot(like));
        if far < NEXT && best.is_none_or(|it| cost < it.0) {
            best = Some((cost, own));
        }
    });
    best.map(|it| it.1)
}

/// For a run whose bodies somebody moved from `before` to `after`, look by look: the ground is another one there, and so is the way out of it.
pub(crate) fn moved(touches: &mut [Vec<Touch>], before: &[Vec<Lay>], after: &[Vec<Lay>], solids: &Solids) {
    for (touches, (was, is)) in touches.iter_mut().zip(before[1..].iter().zip(&after[1..])) {
        for it in touches {
            let ground = |lays: &[Lay]| out(solids, lays[it.body].point(it.on) - it.normal * it.over, it.normal);
            if let (Some(was), Some(is)) = (ground(was), ground(is)) {
                it.normal = (Quat::from_rotation_arc(was, is) * it.normal).normalize();
            }
        }
    }
}

/// Turned around the way up, for a run that somebody turned as a whole.
pub(crate) fn turned(touches: &mut [Vec<Touch>], by: Quat) {
    touches.iter_mut().flatten().for_each(|it| (it.normal, it.impulse) = (by * it.normal, by * it.impulse));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_print_is_as_small_as_it_can_be_and_knows_its_way() {
        let turn = Vec2::from_angle(0.4);
        let (at, made) =
            print(&around([(-0.1, -0.4), (0.1, -0.4), (0.1, 0.4), (-0.1, 0.4), (0.0, 0.0)].map(|it| turn.rotate(it.into()) + vec2(2.0, 1.0)).to_vec()));
        assert!(at.distance(vec2(2.0, 1.0)) < 1e-5 && made.half.distance(vec2(0.1, 0.4)) < 1e-5);
        // From +Y towards -X.
        assert!((made.yaw - 0.4).abs() < 1e-5 && !made.oval, "{made:?}");
        let round = (0..16).map(|it| Vec2::from_angle(it as f32 * PI / 8.0) * 0.05).collect();
        assert!(print(&around(round)).1.oval);
        assert!(print(&[vec2(1.0, 1.0)]).1.half.min_element() > 0.0 && print(&around(vec![Vec2::ZERO, Vec2::X])).1.half.y > 0.49);
    }
}
