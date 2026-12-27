//! Find the palm contact before solving the arm. Search on the unloaded hand,
//! then keep the closed fingers and the place of the palm on the moving object.

use glam::{Quat, Vec3};
use heaven_anim::prop::PropPose;
use heaven_anim::{
    Human, LEFT, Place, Pose, Posed,
    anatomy::{self, Limits},
    clear::{self, HandShape, Pill},
    grasp,
    hold::{Finger, Fingers, Grip, Hold, Missed, Why},
};
use heaven_asset::{
    AnchorId, Prop,
    prop::{Hull, facing},
};

// The two outer hinges curl together in a wrapping grasp.
const FOLLOWS: f32 = 0.64;

/// Ranges of turns in radians from this hand's rest pose. The root of
/// a thumb swings in a cone, so the limit there applies to the whole turn.
pub(super) fn turns(h: &Human, side: usize, f: Finger, limits: &Limits) -> [[f32; 2]; 4] {
    let rest = anatomy::finger(h, &h.still, side, f).unwrap_or_default();
    let mut bounds = limits.of(f);
    for (range, bias) in bounds.iter_mut().zip([rest.bends, rest.leans, rest.middle, rest.last]) {
        *range = range.map(|value| (value - bias).to_radians());
    }
    bounds
}

/// On a flat object the anchor can be in the middle of the two faces or on
/// the face itself. Work out the available rectangle in the frame of the hand.
#[derive(Clone, Copy)]
pub(super) struct Faces {
    centre: Vec3,
    across: Vec3,
    up: Vec3,
    out: Vec3,
    half: Vec3,
    round: bool,
}
impl Faces {
    pub fn of(sheet: &Prop, pp: &PropPose, hold: &mut Hold, side: usize) -> Option<Self> {
        Self::envelope(sheet, pp, hold, side, None)
    }

    // An authored hand spans the fixed body. For an inferred grip in an
    // opening use only the opposite walls straddling this particular anchor.
    fn envelope(sheet: &Prop, pp: &PropPose, hold: &mut Hold, side: usize, anchor: Option<AnchorId>) -> Option<Self> {
        if !matches!(hold.grip, Grip::Palm(_)) || hold.site.wide <= 0.0 {
            return None;
        }
        let site = hold.site;
        let up = site.along() * if hold.flips { -1.0 } else { 1.0 };
        let out = site.out();
        let across = up.cross(-out) * if side == LEFT { 1.0 } else { -1.0 };
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        let mut walls = [false; 2];
        let probe = Pill::new(site.place.at, site.place.at, 0.);
        for (solid, id) in sheet.solids() {
            let half = solid.hull.half();
            if *id != anchor.and_then(|a| sheet.part_of(a)) {
                continue;
            }
            let shape = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
            if anchor.is_some() {
                let gap = clear::between(&probe, &solid.hull, &shape);
                let dot = gap.out.dot(out);
                if dot.abs() < 0.85 || gap.meters > site.wide * 0.5 + 0.005 {
                    continue;
                }
                walls[usize::from(dot > 0.)] = true;
            }
            let d = shape.at - site.place.at;
            let at = Vec3::new(d.dot(across), d.dot(up), d.dot(out));
            let bound = |axis: Vec3| half.dot((shape.turn.conjugate() * axis).abs());
            let size = match solid.hull {
                Hull::Round(r, length) if site.round => Vec3::new(r, length, r),
                _ => Vec3::new(bound(across), bound(up), bound(out)),
            };
            min = min.min(at - size);
            max = max.max(at + size);
        }
        let half = (max - min) * 0.5;
        if !half.is_finite() || (anchor.is_some() && !walls.into_iter().all(|w| w)) {
            return None;
        }
        let mid = (min + max) * 0.5;
        let centre = site.place.at + across * mid.x + up * mid.y + out * mid.z;
        hold.site.place.at = centre + out * half.z;
        Some(Self { centre, across, up, out, half, round: site.round })
    }

    fn solid(&self) -> (Hull, Place) {
        let half = self.half;
        let hull = if self.round { Hull::Round(half.x, half.y) } else { Hull::Box(Vec3::new(half.x, half.z, half.y)) };
        (hull, Place::new(self.centre, facing(self.across, self.up)))
    }

    /// Find the part directly under the requested place. Use its own axes
    /// so a slight error in the anchor does not broaden a thin handle.
    fn at(sheet: &Prop, pp: &PropPose, id: AnchorId, hold: &mut Hold, side: usize) -> Option<(Self, Hull, Place, Option<usize>)> {
        let site = hold.site;
        let probe = Pill::new(site.place.at, site.place.at, 0.);
        let (hull, world, gap, index) = sheet
            .solids()
            .iter()
            .enumerate()
            .filter(|(_, (_, part))| *part == sheet.part_of(id))
            .map(|(index, (solid, part))| {
                let world = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *part));
                (&solid.hull, world, clear::between(&probe, &solid.hull, &world).meters, index)
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        // A hollow box has an anchor between the two facing walls.
        if gap > 0.0001
            && sheet.solids().len() > 1
            && let Some(faces) = Self::envelope(sheet, pp, hold, side, Some(id))
        {
            let (hull, place) = faces.solid();
            return Some((faces, hull, place, None));
        }
        let nearest = |way: Vec3| {
            let axis =
                [Vec3::X, Vec3::Y, Vec3::Z].map(|a| world.turn * a).into_iter().max_by(|a, b| a.dot(way).abs().total_cmp(&b.dot(way).abs())).unwrap_or(way);
            axis * axis.dot(way).signum()
        };
        let along = site.along() * if hold.flips { -1. } else { 1. };
        let axis = world.turn * Vec3::Z;
        let round = match hull {
            Hull::Box(_) => false,
            Hull::Tight(pts) => pts.len() > 8,
            _ => true,
        };
        let up = match hull {
            Hull::Box(_) => nearest(along),
            Hull::Ball(_) => along,
            _ => axis * axis.dot(along).signum(),
        };
        let normal = if matches!(hull, Hull::Box(_)) { nearest(site.out()) } else { site.out() };
        let out = if normal.dot(up).abs() < 0.000001 { normal } else { normal.reject_from_normalized(up).normalize_or(up.any_orthonormal_vector()) };
        let across = up.cross(-out) * if side == LEFT { 1. } else { -1. };
        let bound = |axis: Vec3| hull.half().dot((world.turn.conjugate() * axis).abs());
        let half = if round {
            let half = hull.half();
            Vec3::new(half.x, half.z, half.x)
        } else {
            Vec3::new(bound(across), bound(up), bound(out))
        };
        let faces = Self { centre: world.at, across, up, out, half, round };
        let (shape, place) = if matches!(hull, Hull::Box(_)) { faces.solid() } else { (hull.clone(), world) };
        Some((faces, shape, place, Some(index)))
    }

    /// A hand already placed by the author. Keep the two distal bends coupled
    /// here. The finger working a moving part needs space beside this grip.
    pub fn wrap(&self, h: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, sheet: &Prop, pp: &PropPose, grip: Grip, bounds: &Limits) {
        let [along, across, palm] = grasp::ways(h, side);
        let hand = h.turned(posed, h.arm[side].end);
        let across_axis = along.cross(palm).normalize();
        let still = HandShape::of(h, &h.still, side);
        let mut done = Vec::new();
        for f in [Finger::Index, Finger::Middle, Finger::Ring, Finger::Little, Finger::Thumb].into_iter().filter(|f| grip.fingers().iter().any(|a| a == *f)) {
            let [.., a, b, c] = h.fingers[side][f.index()][..] else { continue };
            if f == Finger::Thumb {
                self.thumb(h, pose, posed, side, sheet, pp, bounds, &still, &done);
                continue;
            }
            let [root, aside, middle, last] = turns(h, side, f, bounds);
            let normal = -self.out;
            let edge = self.centre + normal * self.half.z;
            let spread = along.cross(across).normalize();
            let set = |pose: &mut Pose, posed: &mut Posed, q: [f32; 3]| {
                let base = Quat::from_axis_angle(spread, q[0]);
                let mut parent = h.skeleton.parent(a).map_or(Quat::IDENTITY, |bone| posed.bone(bone).turn);
                let mut bend = 0.0;
                for (bone, angle) in [a, b, c].into_iter().zip([q[1], q[2], q[2] * FOLLOWS]) {
                    bend += angle;
                    let turn = hand * base * Quat::from_axis_angle(across_axis, bend) * h.still.bone(bone).turn;
                    pose.bone(bone).turn = (parent.conjugate() * turn).normalize();
                    parent = turn;
                }
                pose.place(&h.skeleton, posed);
            };
            let mut cost = |q: [f32; 3], settle: bool| {
                set(pose, posed, q);
                let pad = grasp::pad(h, posed, side, f);
                let off = pad.at - edge;
                let x = (off.dot(self.across).abs() - self.half.x + 0.002).max(0.0);
                let y = (off.dot(self.up).abs() - self.half.y + 0.002).max(0.0);
                let shape = HandShape::of(h, posed, side);
                let mut inside = 0.0f32;
                for (i, (pill, pill0)) in shape.finger(f).iter().zip(still.finger(f)).enumerate() {
                    if i > 0 {
                        for (it, it0) in shape.palm().iter().zip(still.palm()).take(4) {
                            inside = inside.max(clear::pills(pill0, it0).min(0.0) - clear::pills(pill, it));
                        }
                    }
                    for &other in &done {
                        for (it, it0) in shape.finger(other).iter().zip(still.finger(other)) {
                            inside = inside.max(clear::pills(pill0, it0).min(0.0) - clear::pills(pill, it));
                        }
                    }
                    for (solid, id) in sheet.solids() {
                        let world = Place::new(solid.at, solid.turn).within(&pp.part(sheet, *id));
                        inside = inside.max(-clear::between(pill, &solid.hull, &world).meters - if settle { 0.0012 } else { 0.001 });
                    }
                }
                (if settle { 4.0 * (off.dot(normal) / pad.out.dot(normal).abs().max(0.1) - 0.00005).powi(2) } else { (off.dot(normal) - 0.00015).powi(2) })
                    + x * x
                    + y * y
                    + inside * inside * 20.0
                    + 0.000001 * (1.0 + pad.out.dot(normal))
                    + 1e-6 * q[0].powi(2)
            };
            let curl = [middle[0].max(last[0] / FOLLOWS), middle[1].min(last[1] / FOLLOWS)];
            let limits = [aside, root, curl];
            let mut best = [0.0_f32, 1.3, 1.13];
            for (value, [low, high]) in best.iter_mut().zip(limits) {
                *value = value.clamp(low, high);
            }
            let mut score = cost(best, false);
            let mut step = 0.4;
            // Settle the pads with small turns after finding a bend that clears the edge.
            for i in 0..18 {
                let settle = i >= 12;
                if i == 12 {
                    step = 0.01;
                    score = cost(best, true);
                }
                for _ in 0..3 {
                    for j in 0..3 {
                        if limits[j][0] == limits[j][1] {
                            continue;
                        }
                        for sign in [-1.0, 1.0] {
                            let mut trial = best;
                            trial[j] = (trial[j] + step * sign).clamp(limits[j][0], limits[j][1]);
                            let value = cost(trial, settle);
                            if value < score {
                                best = trial;
                                score = value;
                            }
                        }
                    }
                }
                step *= 0.5;
            }
            set(pose, posed, best);
            done.push(f);
        }
    }

    /// The authored wrist may point across an edge. Let the thumb find the
    /// nearest fixed face while keeping clear of the parts that can move.
    fn thumb(
        &self,
        h: &Human,
        pose: &mut Pose,
        posed: &mut Posed,
        side: usize,
        sheet: &Prop,
        pp: &PropPose,
        bounds: &Limits,
        still: &HandShape,
        done: &[Finger],
    ) {
        let f = Finger::Thumb;
        let [.., a, b, c] = h.fingers[side][f.index()][..] else { return };
        let Some(d) = Digit::new(h, side, f, bounds, still) else { return };
        let wrist = h.arm[side].end;
        let hand = h.turned(posed, wrist);
        let edge = self.centre + self.out * self.half.z;
        let carrier = Place::new(posed.bone(wrist).at - hand * h.still.bone(wrist).at, hand);
        let mut solids = sheet
            .solids()
            .iter()
            .map(|(solid, part)| (&solid.hull, Place::new(solid.at, solid.turn).within(&pp.part(sheet, *part)).against(&carrier)))
            .collect::<Vec<_>>();
        let local = |v: Vec3| hand.conjugate() * (v - carrier.at);
        let p = local(edge);
        let tip = Pill::new(p, p, 0.);
        let Some((index, _)) = solids
            .iter()
            .enumerate()
            .filter(|(index, _)| sheet.solids()[*index].1.is_none())
            .min_by(|(_, (a, pa)), (_, (b, pb))| clear::between(&tip, a, pa).meters.total_cmp(&clear::between(&tip, b, pb).meters))
        else {
            return;
        };
        let (hull, place) = solids.remove(index);
        let surface = Surface { hull, place, others: solids, planes: planes(hull, place), slots: vec![] };
        let shape = HandShape::of(h, posed, side);
        let mut neighbors = Vec::new();
        for (pill, rest) in shape.palm().iter().zip(still.palm()).take(4).chain(done.iter().flat_map(|&f| shape.finger(f).iter().zip(still.finger(f)))) {
            let mut slack = std::array::from_fn(|i| (-clear::pills(&still.finger(f)[i], rest)).max(0.));
            if neighbors.len() < still.palm().len().min(4) {
                slack[0] = f32::INFINITY;
            }
            neighbors.push((Pill::new(local(pill.from), local(pill.to), pill.radius), slack));
        }
        let bent = close(&d, &surface, &neighbors, Contact::Fixed);
        let mut parent = h.skeleton.parent(a).map_or(Quat::IDENTITY, |bone| posed.bone(bone).turn);
        for (bone, rotation) in [a, b, c].into_iter().zip(bent.turns) {
            let turn = hand * rotation * h.still.bone(bone).turn;
            pose.bone(bone).turn = (parent.conjugate() * turn).normalize();
            parent = turn;
        }
        pose.place(&h.skeleton, posed);
    }
}

pub(super) fn restore(h: &Human, pose: &mut Pose, side: usize, grip: Grip, closed: &Pose) {
    for f in grip.fingers().iter() {
        for &b in &h.fingers[side][f.index()] {
            *pose.bone(b) = closed.bones()[b as usize];
        }
    }
}

/// Work on the hand at rest, so testing another bend moves three pills, never
/// the whole body. A thumb swings within a cone and twists about its first bone.
pub(super) struct Digit {
    root: Vec3,
    bones: [Vec3; 3],
    pad: grasp::Pad,
    flex: Vec3,
    palm: Vec3,
    up: Vec3,
    along: Vec3,
    first: Vec3,
    radii: [f32; 3],
    pub(super) bounds: [[f32; 2]; 5],
    pub(super) thumb: bool,
}

pub(super) struct Bent {
    angles: [f32; 5],
    pub(super) bones: [Pill; 3],
    pub(super) turns: [Quat; 3],
    pub(super) at: Vec3,
    pub(super) out: Vec3,
}

impl Digit {
    pub(super) fn new(h: &Human, side: usize, f: Finger, limits: &Limits, rest: &HandShape) -> Option<Self> {
        let [a, b, c] = *rest.finger(f) else { return None };
        let [_, up, palm] = grasp::ways(h, side);
        let mut pad = grasp::pad(h, &h.still, side, f);
        pad.at -= c.from;
        let first = (a.to - a.from).normalize();
        let flex = first.cross(pad.out).normalize();
        let thumb = f == Finger::Thumb;
        let [root, aside, middle, last] = turns(h, side, f, limits);
        let bounds = if thumb {
            [root, middle, last, [-std::f32::consts::PI, std::f32::consts::PI], [-std::f32::consts::PI, std::f32::consts::PI]]
        } else {
            [root, middle, last, aside, [0., 0.]]
        };
        Some(Self {
            root: a.from,
            bones: [a.to - a.from, b.to - b.from, c.to - c.from],
            pad,
            flex,
            palm,
            up,
            along: grasp::ways(h, side)[0],
            first,
            radii: [a.radius, b.radius, c.radius],
            bounds,
            thumb,
        })
    }

    pub(super) fn bend(&self, [base, mid, end, side, twist]: [f32; 5]) -> Bent {
        // Spread shortens the forward projection used to measure flexion.
        // Undo that projection at the limit so the measured joint stays in range.
        let mut base_angle = base;
        let hinge = |r| Quat::from_axis_angle(self.flex, r);
        let base = if self.thumb {
            let axis = Quat::from_axis_angle(self.first, side) * self.flex;
            Quat::from_axis_angle(axis, base) * Quat::from_axis_angle(self.first, twist)
        } else {
            let spread = Quat::from_axis_angle(self.palm, side);
            let root = spread * hinge(base);
            let [lo, hi] = self.bounds[0];
            if side != 0. && (base < lo + side.abs() || base > hi - side.abs()) {
                let ahead = self.first.reject_from_normalized(self.palm).normalize_or(self.along);
                let rest = self.first.dot(self.palm).atan2(self.first.dot(ahead));
                let now = root * self.first;
                let measured = now.dot(self.palm).atan2(now.dot(ahead)) - rest;
                if measured < lo || measured > hi {
                    let (s, c) = (measured.clamp(lo, hi) + rest).sin_cos();
                    let normal = spread.conjugate() * (self.palm * c - ahead * s);
                    base_angle = (-normal.dot(self.first)).atan2(normal.dot(self.flex.cross(self.first)));
                }
            }
            if base_angle == base { root } else { spread * hinge(base_angle) }
        };
        let turns = [base, base * hinge(mid), base * hinge(mid + end)];
        let mut tip = self.root;
        let bones = std::array::from_fn(|i| {
            let from = tip;
            tip += turns[i] * self.bones[i];
            Pill::new(from, tip, self.radii[i])
        });
        Bent { angles: [base_angle, mid, end, side, twist], bones, turns, at: bones[2].from + turns[2] * self.pad.at, out: turns[2] * self.pad.out }
    }
}

/// The outside of a solid or a set of walls, seen from the hand at rest.
/// The spaces above slot mouths must remain free for the contents.
struct Surface<'a> {
    hull: &'a Hull,
    place: Place,
    slots: Vec<Pill>,
    others: Vec<(&'a Hull, Place)>,
    planes: Vec<(Vec3, f32)>,
}

impl Surface<'_> {
    fn gap(&self, pill: &Pill) -> clear::Gap {
        if self.planes.is_empty() {
            return clear::between(pill, self.hull, &self.place);
        }
        // The largest signed distance to the supporting planes is exact
        // over each face. Check edges against the convex hull after fitting.
        let mut depth = f32::NEG_INFINITY;
        let mut normal = Vec3::Z;
        for &(axis, offset) in &self.planes {
            let d = axis.dot(pill.from).min(axis.dot(pill.to)) - offset;
            if d > depth {
                depth = d;
                normal = axis;
            }
        }
        if pill.radius > 0.
            && depth < pill.radius + 0.001
            && self.planes.iter().filter(|(axis, offset)| axis.dot(pill.from).max(axis.dot(pill.to)) > offset - 0.001).take(2).count() >= 2
        {
            return clear::between(pill, self.hull, &self.place);
        }
        clear::Gap { meters: depth - pill.radius, out: normal, on: pill.from - normal * depth }
    }

    fn clearance(&self, pill: &Pill) -> f32 {
        let mut gap = self.gap(pill).meters;
        for (hull, place) in &self.others {
            gap = gap.min(clear::between(pill, hull, place).meters);
        }
        gap
    }
}

/// Supporting planes for a convex grip, built once in the hand frame.
fn planes(hull: &Hull, place: Place) -> Vec<(Vec3, f32)> {
    let Hull::Tight(points) = hull else { return vec![] };
    // For dense hulls, direct support queries are cheaper than listing the faces.
    if points.len() > 48 {
        return vec![];
    }
    let mut result: Vec<(Vec3, f32)> = vec![];
    for (i, &a) in points.iter().enumerate() {
        for (j, &b) in points.iter().enumerate().skip(i + 1) {
            for &c in &points[j + 1..] {
                let Some(mut n) = (b - a).cross(c - a).try_normalize() else { continue };
                let mut low = 0f32;
                let mut high = 0f32;
                for &p in points {
                    let d = (p - a).dot(n);
                    low = low.min(d);
                    high = high.max(d);
                }
                if low < -0.000001 && high > 0.000001 {
                    continue;
                }
                if high > 0.000001 {
                    n = -n;
                }
                let normal = place.turn * n;
                if !result.iter().any(|&(axis, _)| axis.dot(normal) > 0.999999) {
                    result.push((normal, normal.dot(place.point(a))));
                }
            }
        }
    }
    result
}

// Leave a small margin below 60 degrees for the final posed skeleton.
const FACING: f32 = 0.505;

/// A handle seen from the unloaded hand. Height is measured along the
/// shaft from the index pad, and angle from the middle of the palm.
#[derive(Clone, Copy)]
struct Shaft {
    at: Vec3,
    axis: Vec3,
    palm: Vec3,
    width: f32,
}

impl Shaft {
    fn new(place: Place, up: Vec3, center: Vec3, width: f32) -> Self {
        let axis = place.turn * Vec3::Z;
        let axis = axis * axis.dot(up).signum();
        let palm = (center - place.at).reject_from_normalized(axis).normalize_or_zero();
        Self { at: place.at, axis, palm, width }
    }

    fn contact(self, index: Vec3, thumb: Vec3) -> (f32, f32) {
        let radial = (thumb - self.at).reject_from_normalized(self.axis).normalize_or_zero();
        ((thumb - index).dot(self.axis), self.palm.dot(radial))
    }

    // Prefer the opposite side, half a finger above the index. The last
    // two terms steer away from the top rim and the near side of the shaft.
    fn cost(self, index: Vec3, thumb: Vec3) -> f32 {
        let (height, cosine) = self.contact(index, thumb);
        0.025 * (height - 0.45 * self.width).powi(2)
            + 0.000035 * (cosine + 0.95).powi(2)
            + 1.3 * (height - self.width * 0.80).max(0.).powi(2)
            + 0.0005 * (cosine + 0.32).max(0.).powi(2)
    }

    fn shortfall(self, h: &Human, pose: &Pose, side: usize) -> f32 {
        let posed = h.place(pose);
        let pad = |f| grasp::pad(h, &posed, side, f).at;
        let (height, cosine) = self.contact(pad(Finger::Index), pad(Finger::Thumb));
        (height.abs() - 0.99 * self.width).max(0.) + self.width * (cosine + 0.02).max(0.)
    }
}

#[derive(Clone, Copy)]
enum Contact {
    Shaft(Shaft, Vec3),
    Wrap,
    // Keep an already well seated pad. Only search again for a finger that
    // turned away from the surface, including when a projected bend crossed a rim.
    Align([f32; 5]),
    // With an authored wrist the thumb can press on any side of the solid.
    Fixed,
}

/// Prefer the middle of the pad. When a bone runs into an edge, trade some
/// of that alignment for a shallower bend that stays outside the solid.
fn close(d: &Digit, surface: &Surface, neighbors: &[(Pill, [f32; 3])], contact: Contact) -> Bent {
    let (hull, place) = (surface.hull, surface.place);
    let error = |q: [f32; 5], beaten: f32, settle: bool| {
        let bent = d.bend(q);
        let gap = surface.gap(&Pill::new(bent.at, bent.at, 0.));
        let faces = -gap.out.dot(bent.out);
        let off = (gap.meters - 0.00010) / faces.max(0.25);
        let mut cost = off * off + 0.000003 * (1. - faces).powi(2);
        // Keep clear of the open ends and favour opposing faces of the grip.
        let above = (bent.at - d.root).dot(d.up);
        if !matches!(hull, Hull::Ball(..)) {
            cost += 0.000008 * gap.out.dot(d.up).powi(2);
        }
        if d.thumb {
            cost += 0.0002 * (above.abs() - 0.016).max(0.).powi(2) + 0.0000006 * (1. + d.palm.dot(gap.out)).powi(2);
        }

        if !d.thumb {
            cost += 0.0000006 * ((q[2] - FOLLOWS * q[1]).powi(2) + q[3].powi(2));
        } else {
            cost += 0.00000004 * (q[4].powi(2) + q[0].powi(2));
        }
        if settle {
            cost = cost * 0.02 + off * off * 4.;
        }
        let rim = ((bent.at - place.at).dot(place.turn * Vec3::Z).abs() - hull.half().z + if d.thumb { 0.0001 } else { 0.0015 }).max(0.);
        cost += rim * rim * 2.;
        if d.thumb && matches!(hull, Hull::Box(_)) && !matches!(contact, Contact::Fixed | Contact::Shaft(..)) {
            let normal = (place.turn * Vec3::Y) * (place.turn * Vec3::Y).dot(d.palm).signum();
            let at = (bent.at - place.at).dot(normal) + hull.half().y;
            let edge = ((bent.at - place.at).dot(place.turn * Vec3::X).abs() - hull.half().x + 0.0015).max(0.);
            cost += at * at + edge * edge * 0.5 + (1. - d.palm.dot(bent.out)).powi(2) * 0.000004;
            let bent_back = (d.palm.dot(bent.bones[0].to - d.root) + 0.004).max(0.);
            let snug = (1. - (hull.half().z / d.radii[2] - 4.).max(0.) * 0.5).max(0.);
            cost += snug * (bent_back * bent_back * 0.03 + (q[1] - 0.36).powi(2) * 0.00006 + q[0].powi(2) * 0.000015);
        }

        if !matches!(hull, Hull::Box(..) | Hull::Ball(..) | Hull::Tight(_)) && hull.half().x > 0.003 && !matches!(contact, Contact::Shaft(..)) {
            if d.thumb {
                let desired = (-d.along + d.palm * 0.35).normalize();
                cost += (if settle { 0.02 } else { 1. }) * (0.00015 * (1. - gap.out.dot(desired)) + 0.006 * above.powi(2));
            } else {
                cost += 0.000012 * (1. - gap.out.dot(d.palm)).powi(2);
            }
        }
        if !matches!(contact, Contact::Wrap) {
            let aim = if matches!(contact, Contact::Fixed) { 0.86 } else { 0.67 };
            cost += (0.02 * (aim - faces).max(0.)).powi(2);
        }
        if let Contact::Shaft(shaft, index) = contact {
            cost += shaft.cost(index, bent.at) * if settle { 0.045 } else { 1. };
        }
        if cost >= beaten {
            return cost;
        }
        let mut through = 0.0f32;
        for (i, pill) in bent.bones.iter().enumerate() {
            through = through.max(-surface.clearance(pill) - if settle { 0.00145 } else { 0.0011 });
            for slot in &surface.slots {
                through = through.max(-clear::pills(pill, slot));
            }
            if cost + through * through * 16. >= beaten {
                return f32::INFINITY;
            }
            for (other, slack) in neighbors {
                through = through.max(-clear::pills(pill, other) - slack[i]);
            }
        }
        cost + through * through * 16.
    };
    let mut best = [0.; 5];
    let mut score = f32::INFINITY;
    let mirror = if d.first.cross(d.up).dot(d.palm) > 0. { -1.0 } else { 1.0 };
    let try_it = |mut q: [f32; 5], best: &mut [f32; 5], score: &mut f32, settle: bool| {
        for (r, [lo, hi]) in q.iter_mut().zip(d.bounds) {
            *r = r.clamp(lo, hi);
        }
        let cost = error(q, *score, settle);
        if cost < *score {
            *score = cost;
            *best = q;
        }
    };
    if let Contact::Align(q) = contact {
        try_it(q, &mut best, &mut score, false);
    }
    seeds(d, hull, place, contact, |q| try_it(q, &mut best, &mut score, false));
    // At first bend two joints together to go around the edge. Once there,
    // small changes in one joint seat the pad without moving the knuckle.
    let mut step = 0.24;
    for iter in 0..16 {
        if iter == 9 {
            score = error(best, f32::INFINITY, true);
            step = 0.012;
        }
        for _ in 0..2 {
            for i in 0..if d.thumb { 5 } else { 4 } {
                let dir = if i >= 3 { mirror } else { 1. };
                for sign in [-dir, dir] {
                    let mut q = best;
                    q[i] += sign * step;
                    try_it(q, &mut best, &mut score, iter >= 9);
                    if (2..=8).contains(&iter) && score > 1e-8 {
                        let bent = d.bend(q);
                        let gap = surface.gap(&Pill::new(bent.at, bent.at, 0.));
                        let axis = bent.turns[0] * d.flex;
                        let mut slope = 0.0f32;
                        let mut index = 0;
                        for j in (if d.thumb { 1 } else { 0 })..3 {
                            if j == i {
                                continue;
                            }
                            let speed = axis.cross(bent.at - bent.bones[j].from).dot(gap.out);
                            if speed.abs() > slope.abs() {
                                slope = speed;
                                index = j;
                            }
                        }
                        if slope.abs() > 0.002 {
                            q[index] -= ((gap.meters - 0.00010) / slope).clamp(-0.2, 0.2);
                            try_it(q, &mut best, &mut score, iter >= 9);
                        }
                    }
                }
            }
        }
        step *= 0.5;
    }
    d.bend(best)
}

/// Start at several points on the near face. For each thumb bend, solve
/// the reach by bisection and swing the result about the root-to-pad line.
/// On the other fingers try the closing arc and an inward lean near a rim.
fn seeds(d: &Digit, hull: &Hull, place: Place, contact: Contact, mut sample: impl FnMut([f32; 5])) {
    if d.thumb {
        let mut targets = vec![];
        if let Contact::Shaft(shaft, index) = contact {
            // Aim around the far half of the section, then close against
            // the actual solid. A taper can be narrower than these seeds.
            let Shaft { axis, palm, width, .. } = shaft;
            let centre = place.at + axis * axis.dot(index - place.at);
            for k in [-5, -3, -1, 0, 1, 3, 5] {
                let r = Quat::from_axis_angle(axis, 0.245 * k as f32) * -palm;
                let half = hull.half();
                let radius = if matches!(hull, Hull::Box(_) | Hull::Tight(_)) {
                    (half.x / r.dot(place.turn * Vec3::X).abs()).min(half.y / r.dot(place.turn * Vec3::Y).abs())
                } else {
                    half.x
                };
                for step in [0., 0.4, 0.7] {
                    targets.push(centre + r * radius + axis * step * width);
                }
            }
        } else if let Hull::Round(radius, height) = hull {
            let at = (d.root - place.at).dot(d.up);
            let scale = d.radii[2] / 0.0095;
            for arc in [0.8f32, 1.2, 1.5, 1.75, 2.1] {
                let edge = place.at - (d.palm * arc.cos() + d.along * arc.sin()) * *radius;
                for high in [0.005, 0.025, 0.045, 0.065] {
                    targets.push(edge + d.up * (at + high * scale).min(height - 0.002));
                }
            }
        }
        if let Hull::Box(half) = hull {
            let axis = (place.turn * Vec3::X).normalize();
            let normal = (place.turn * Vec3::Y) * (place.turn * Vec3::Y).dot(d.palm).signum();
            let z = place.at - normal * half.y;
            let at = (d.root - z).dot(d.up);
            let scale = d.radii[2] / 0.0095;
            for step in [0.0005, 0.003, 0.014] {
                let top = half.z - 0.0001;
                for high in [top, at + scale * 0.063, at + scale * 0.018] {
                    if high > top {
                        continue;
                    }
                    let target = z + axis * (half.x - step) + d.up * high;
                    targets.push(target);
                }
            }
        }
        if let Hull::Ball(r) = hull {
            for angle in [-0.75f32, 0., 0.8] {
                for t in [0.4f32, 0.75, 1.0, 1.32] {
                    let n = d.up * t.sin() - (d.along * angle.cos() + d.palm * angle.sin()) * t.cos();
                    targets.push(place.at + n * *r);
                }
            }
        }
        for target in targets {
            let link = target - d.root;
            let way = link.normalize_or(d.first);
            for mid in [-0.2, 0.0, 0.32, 0.40, 0.48, 0.72, 1.12] {
                let (mut lo, mut hi) = (d.bounds[2][0], d.bounds[2][1]);
                for _ in 0..10 {
                    let end = 0.5 * (lo + hi);
                    let length = d.bend([0., mid, end, 0., 0.]).at.distance(d.root);
                    if length > link.length() {
                        lo = end;
                    } else {
                        hi = end;
                    }
                }
                let end = 0.5 * (lo + hi);
                let before = d.bend([0., mid, end, 0., 0.]).at - d.root;
                if (before.length() - link.length()).abs() > 0.004 {
                    continue;
                }
                let aim = Quat::from_rotation_arc(before.normalize(), way);
                for j in -18..18 {
                    let root = Quat::from_axis_angle(way, std::f32::consts::PI * j as f32 / 18.) * aim;
                    let forward = root * d.first;
                    let axis = d.first.cross(forward).normalize_or(d.flex);
                    let side = d.first.dot(d.flex.cross(axis)).atan2(d.flex.dot(axis));
                    let base = d.first.angle_between(forward);
                    if base > d.bounds[0][1] + 0.03 {
                        continue;
                    }
                    let normal = Quat::from_axis_angle(axis, base) * d.pad.out;
                    let out = root * d.pad.out;
                    let twist = forward.dot(normal.cross(out)).atan2(normal.dot(out));
                    sample([base, mid, end, side, twist]);
                }
            }
        }
        for base in [0.26, 0.55, 0.83] {
            for side in -5..5 {
                for twist in -3..=3 {
                    for mid in [-0.12, 0.48, 1.05] {
                        for end in [-0.1, 0.63, 1.35] {
                            sample([base, mid, end, side as f32 * 0.628, twist as f32 * 0.8]);
                        }
                    }
                }
            }
        }
    } else {
        let axis = place.turn * Vec3::Z;
        let delta = (d.root - place.at).dot(axis);
        let lean = if matches!(hull, Hull::Ball(..)) || delta.abs() > hull.half().z - 0.007 {
            -delta.signum() * 0.22 * d.palm.cross(d.first).dot(axis).signum()
        } else {
            0.
        };
        for base in 0..=10 {
            for mid in 0..=10 {
                for end in [0.0, 0.45, 0.9, 1.35] {
                    sample([base as f32 * 0.157, mid as f32 * 0.2, end, 0., 0.]);
                    if hull.half().z < 0.04 && hull.half().x < 0.015 && matches!(hull, Hull::Box(_)) {
                        for spread in [-0.38, 0.38] {
                            sample([base as f32 * 0.157, mid as f32 * 0.2, end, spread, 0.]);
                        }
                    }
                    if lean != 0.0 {
                        sample([base as f32 * 0.157, mid as f32 * 0.2, end, lean, 0.]);
                    }
                }
            }
        }
    }
}

/// Rest unassigned fingers beside the grip. They have no contact allowance.
fn spare(d: &Digit, surface: &Surface, neighbors: &[(Pill, [f32; 3])]) -> Bent {
    let mut best = f32::INFINITY;
    let mut chosen = [0.; 5];
    let mut try_bend = |mut q: [f32; 5]| {
        for (x, [lo, hi]) in q.iter_mut().zip(d.bounds) {
            *x = x.clamp(lo, hi);
        }
        let bent = d.bend(q);
        let mut depth = 0.0f32;
        for (i, pill) in bent.bones.iter().enumerate() {
            depth = depth.max(0.001 - surface.clearance(pill));
            for slot in &surface.slots {
                depth = depth.max(-clear::pills(pill, slot));
            }
            for (p, slack) in neighbors {
                depth = depth.max(-clear::pills(pill, p) - slack[i]);
            }
        }
        let cost = depth * depth + 0.00000004 * ((q[0] - 0.18).powi(2) + (q[1] - 0.28).powi(2) + (q[2] - 0.18).powi(2) + 0.4 * q[3] * q[3]);
        if cost < best {
            best = cost;
            chosen = q;
        }
    };
    if d.thumb {
        for azimuth in -6..=6 {
            for bend in [0.2, 0.5, 0.85] {
                for twist in [-1., 0., 1.] {
                    try_bend([bend, 0.22, 0.14, azimuth as f32 * 0.5, twist]);
                }
            }
        }
    }
    for base in [-0.38, 0., 0.22, 0.55, 0.9, 1.3, 1.55] {
        for side in [-0.4, 0., 0.4] {
            for curl in [0., 0.26, 0.75, 1.3] {
                try_bend([base, curl, curl * FOLLOWS, side, 0.]);
            }
        }
    }
    d.bend(chosen)
}

// Adjust a familiar grip to the exact size with small joint movements.
// The first pass picks a bend. This pass only closes the remaining gap.
fn seat(d: &Digit, surface: &Surface, neighbors: &[(Pill, [f32; 3])], home: [f32; 5]) -> Bent {
    let mut q = home;
    let residual = |q| {
        let b = d.bend(q);
        let gap = surface.gap(&Pill::new(b.at, b.at, 0.));
        let mut r = [0.; 7];
        r[0] = (gap.meters - 0.0001) / (-gap.out.dot(b.out)).max(0.3);
        for (i, p) in b.bones.iter().enumerate() {
            r[i + 1] = (-surface.clearance(p) - 0.00155).max(0.);
            for (other, slack) in neighbors {
                r[i + 4] = r[i + 4].max(-clear::pills(p, other) - slack[i]);
            }
        }
        r
    };
    for _ in 0..8 {
        let r = residual(q);
        if r.iter().all(|v| v.abs() < 0.00004) {
            break;
        }
        let j: [[f32; 7]; 5] = std::array::from_fn(|i| {
            let mut p = q;
            p[i] += 0.001;
            let other = residual(p);
            std::array::from_fn(|k| (other[k] - r[k]) * 1000.)
        });
        let start = q;
        for i in 0..7 {
            if r[i].abs() < 0.000001 {
                continue;
            }
            let amount = r[i] + (0..5).map(|k| j[k][i] * (q[k] - start[k])).sum::<f32>();
            let step = j.map(|col| col[i]);
            let denom = 0.000004 + (0..5).map(|k| j[k][i] * step[k]).sum::<f32>();
            for k in 0..5 {
                q[k] = (q[k] - (step[k] * amount / denom).clamp(-0.09, 0.09)).clamp(d.bounds[k][0], d.bounds[k][1]);
            }
        }
    }
    d.bend(q)
}

enum Pass {
    // Keep the other fingers as they are and curl only the thumb.
    Shaft(Shaft),
    Close(Option<Shaft>),
    Seat,
    Align(Fingers),
}

fn solve(h: &Human, side: usize, grip: Grip, bounds: &Limits, surface: &Surface, pose: &mut Pose, angles: &mut [[f32; 5]; 5], pass: Pass) -> bool {
    let rest = HandShape::of(h, &h.still, side);
    let mut done = Vec::new();
    let order = [Finger::Index, Finger::Middle, Finger::Ring, Finger::Little, Finger::Thumb];
    let mut index = Vec3::ZERO;
    for f in order.into_iter().filter(|f| grip.fingers().has(*f)).chain(order.into_iter().filter(|f| !grip.fingers().has(*f))) {
        let Some(d) = Digit::new(h, side, f, bounds, &rest) else { return false };
        let [.., a, b, c] = h.fingers[side][f.index()][..] else { return false };
        let mut neighbors = Vec::new();
        for (pill, still) in rest.palm().iter().take(4).map(|p| (*p, *p)).chain(done.iter().copied()) {
            let mut slack = std::array::from_fn(|i| (-clear::pills(&rest.finger(f)[i], &still)).max(0.));
            if neighbors.len() < rest.palm().len().min(4) {
                slack[0] = f32::INFINITY;
            }
            neighbors.push((pill, slack));
        }
        let bent = match pass {
            _ if !grip.fingers().has(f) => spare(&d, surface, &neighbors),
            Pass::Shaft(shaft) | Pass::Close(Some(shaft)) if f == Finger::Thumb => close(&d, surface, &neighbors, Contact::Shaft(shaft, index)),
            Pass::Close(_) => close(&d, surface, &neighbors, Contact::Wrap),
            Pass::Seat => seat(&d, surface, &neighbors, angles[f.index()]),
            Pass::Align(fingers) if fingers.has(f) => close(&d, surface, &neighbors, Contact::Align(angles[f.index()])),
            Pass::Align(_) | Pass::Shaft(_) => d.bend(angles[f.index()]),
        };
        if f == Finger::Index {
            index = bent.at;
        }
        angles[f.index()] = bent.angles;
        let mut parent = h.skeleton.parent(a).map_or(Quat::IDENTITY, |b| h.still.bone(b).turn);
        for (bone, rotation) in [a, b, c].into_iter().zip(bent.turns) {
            let world = rotation * h.still.bone(bone).turn;
            pose.bone(bone).turn = (parent.conjugate() * world).normalize();
            parent = world;
        }
        done.extend(bent.bones.into_iter().zip(rest.finger(f).iter().copied()));
    }
    true
}

/// A box needs the full span of the longest finger to cross its edge.
/// On a cylinder the pads meet along an arc. Subtract the depth of the
/// palm at both roots before measuring how far the two digits wrap.
fn span(h: &Human, side: usize, grip: Grip, rest: &HandShape, round: bool) -> f32 {
    let (middle, palm) = grasp::palm(h, &h.still, side);
    let reach = |f: Finger| {
        let [a, b, c] = *rest.finger(f) else { return 0. };
        let length = a.from.distance(a.to) + b.from.distance(b.to) + c.from.distance(grasp::pad(h, &h.still, side, f).at);
        if round { length - (middle - a.from).dot(palm) } else { length }
    };
    let finger = grip.fingers().iter().filter(|&f| f != Finger::Thumb).map(reach).fold(0., f32::max);
    let thumb = if grip.fingers().has(Finger::Thumb) { reach(Finger::Thumb) } else { 0. };
    if round { (finger + thumb) * 3. / std::f32::consts::PI } else { finger.max(thumb) }
}

struct Check {
    score: f32,
    open: f32,
    facing_error: f32,
    turned: Fingers,
}

/// Check the final bones on the real surfaces, including an open box with
/// several walls. Express each error relative to a two millimetre pad gap.
fn miss(h: &Human, side: usize, grip: Grip, pose: &Pose, rest: &HandShape, sheet: &Prop, actual: &PropPose, id: AnchorId, slots: &[Pill]) -> Check {
    let mut turned = Fingers::default();
    let mut facing_error = 0f32;
    let posed = h.place(pose);
    let shape = HandShape::of(h, &posed, side);
    let solids =
        sheet.solids().iter().map(|(solid, part)| (&solid.hull, Place::new(solid.at, solid.turn).within(&actual.part(sheet, *part)))).collect::<Vec<_>>();
    // A crossbar or lid beyond the anchor must not supply the normal.
    let site = actual.site(sheet, id);
    let point = Pill::new(site.place.at, site.place.at, 0.);
    let mut contact: Vec<_> = solids.iter().zip(sheet.solids()).filter(|(_, (_, part))| *part == sheet.part_of(id)).map(|(solid, _)| *solid).collect();
    let near = |(hull, place): &(&Hull, Place)| clear::between(&point, hull, place).meters <= site.wide * 0.5 + 0.005;
    if contact.iter().any(near) {
        contact.retain(near);
    }
    let gap = |p: &Pill| solids.iter().map(|(hull, place)| clear::between(p, hull, place).meters).fold(f32::INFINITY, f32::min);
    let palm = shape.palm().iter().map(gap).fold(f32::INFINITY, f32::min);
    let open = if grip.fingers().is_empty() { 0. } else { heaven_anim::handling::open_grip(&shape, grip.fingers(), sheet, actual).to_degrees() };
    let mut score = (palm - 0.001).max(-palm - 0.0005).max(0.);
    for f in Finger::ALL {
        if grip.fingers().has(f) {
            let pad = grasp::pad(h, &posed, side, f);
            let off = heaven_anim::handling::pad_gap(&pad, sheet, actual, id);
            // At a rim, the bone can be over the top while the skin is
            // against the side. Check both normals on the exact solid.
            for at in [pad.at, pad.at - pad.deep * pad.out] {
                let p = Pill::new(at, at, 0.);
                if let Some(gap) = contact.iter().map(|(hull, place)| clear::between(&p, hull, place)).min_by(|a, b| a.meters.total_cmp(&b.meters)) {
                    let faces = -gap.out.dot(pad.out);
                    if faces < FACING {
                        facing_error = facing_error.max(0.002 + pad.deep * (FACING - faces));
                        turned = turned.with(f);
                    }
                }
            }
            score = score.max(off.abs());
        }
        for (i, (a, r)) in shape.finger(f).iter().zip(rest.finger(f)).enumerate() {
            score = score.max(-gap(a) + if grip.fingers().has(f) { -0.0005 } else { 0.0011 });
            for slot in slots {
                score = score.max(0.002 - clear::pills(a, slot));
            }
            let mut check = |b: &Pill, t: &Pill| {
                score = score.max(4. * (clear::pills(r, t).min(0.) - clear::pills(a, b)));
            };
            for g in Finger::ALL.into_iter().filter(|g| g.index() > f.index()) {
                for (b, t) in shape.finger(g).iter().zip(rest.finger(g)) {
                    check(b, t);
                }
            }
            if i > 0 {
                for (b, t) in shape.palm().iter().zip(rest.palm()).take(4) {
                    check(b, t);
                }
            }
        }
    }
    Check { score, open, facing_error, turned }
}

#[derive(Clone, Copy)]
struct Trial {
    x: f32,
    slide: f32,
    yaw: Quat,
    pressure: f32,
    follows_size: bool,
}

/// Candidate palm placements, from the most neutral bend to a full roll
/// over the edge. Each has a crease position, slant, slide and tilt.
fn trials(faces: &Faces, hull: &Hull, hold: &Hold, little: f32, offset: f32, sign: f32, scale: f32, compound: bool, moving: bool) -> Vec<Trial> {
    let active = hold.grip.fingers();
    let handle = !faces.round && compound && faces.half.x < 0.015 * scale && faces.half.y < 0.045 && !active.has(Finger::Thumb);
    let low = !active.has(Finger::Index) && !active.has(Finger::Middle) && active.has(Finger::Little) && faces.half.y < 0.034 * scale;

    let heel = (2. * faces.half.x / scale - 0.060).max(0.);
    let ease = if faces.round { 0. } else { (heel / 0.025).min(1.) };

    let shift = (little + 0.0015 - faces.half.y).max(0.002 * scale).min(0.006);
    let room = (faces.half.y - 0.034 * scale).max(0.);
    // A small error in the middle of a bar need not move the fingers.
    // Respect a marked surface and leave room for the outer fingers at an end.
    let half = hold.site.long * 0.5;
    let centreline = (hold.site.place.at - faces.centre).dot(faces.out).abs() < 0.5 * faces.half.z;
    let along = if !compound && centreline { (shift - offset.clamp(-shift, shift)).min(half) } else { shift.min(half) };
    let slide = if room > 0. { (offset + along).clamp(-room, room) - offset } else { shift.min(half) - offset };

    // A face extending as far as the wrist needs room for the heel
    // of the hand. Start at the flexion crease. On a short grip try
    // the hand slantwise to bring both outside fingers onto the face.
    let first = if faces.round { 0. } else { 0.011 - 0.005 * ease };

    let mut candidates = [(0.018, -0.15, 0.), (0.018, 0.15, 0.006), (0.024, 0.25, 0.003), (0.003, -0.15, -0.006), (0.004, 0., slide), (0.009, -0.3, -0.003)];
    // On a very narrow object move to its edge before trying a slant.
    if faces.half.x < first * scale && !faces.round {
        candidates.rotate_right(2);
    }
    // On a thick object let the heel of the hand bear on the edge.
    // Roll the knuckles over the corner while keeping the thumb on
    // the broad face and the fingers reaching for the opposite side.
    let mut trials = vec![(first, 0., slide, 0.)];
    if faces.round {
        if faces.half.x > scale * 0.046 {
            trials.insert(0, (-0.009, 0., slide, 0.));
        }
        for across in [-0.008, 0.008, -0.016, 0.016, -0.025, 0.025] {
            trials.push((across, 0., slide, 0.));
        }
    } else {
        if faces.half.z > 0.024 * scale {
            for tilt in [0.35, 0.55, 0.8, 1.05, 1.3] {
                trials.push((-0.005, 0., slide, tilt));
            }
        }
        trials.extend(candidates.iter().map(|&(x, a, s)| (x, a, s, 0.)));
    }
    if matches!(hull, Hull::Tight(_)) && !faces.round {
        trials.insert(0, (faces.half.x / scale, 0., slide, 0.));
        for x in [-0.008, 0.008, -0.014, 0.014] {
            trials.push((faces.half.x / scale + x, 0., slide, 0.));
        }
    }
    if matches!(hull, Hull::Ball(..)) {
        for x in [0., -0.01, 0.01, -0.02] {
            for dy in [0.005, 0.011, -0.005, -0.012] {
                trials.push((x, 0., dy, 0.));
            }
        }
        // Shift the ball towards the shorter outer fingers before giving up.
        for x in [0.01, 0.015, 0.02] {
            for dy in [0.003, 0.004, 0.010] {
                trials.push((x, 0., dy, 0.));
            }
        }
    }
    if compound && faces.round {
        for dy in [0.008, 0.014, 0.019, -0.008] {
            for x in [0., -0.008, 0.008] {
                trials.push((x, 0., dy, 0.));
            }
        }
    }
    if !faces.round && compound {
        for dy in [-0.006, -0.010, -0.014, 0.006] {
            for x in [0.01, 0.016, 0.005] {
                trials.push((x, 0., dy, 0.));
            }
        }
    }
    if faces.round && compound && faces.half.y < 0.06 && !moving {
        let free = (little + 0.013 * scale - faces.half.y).max(0.002 * scale);
        for dy in [0.014, 0.008, free].into_iter() {
            trials.insert(0, (-0.008, 0., dy, 0.));
        }
    }
    if faces.round && faces.half.x < 0.003 {
        for x in [-0.003, 0.003, -0.01, 0.01, -0.02] {
            trials.push((x, 0., slide, 0.));
        }
    }
    let skew = faces.up.cross(hold.site.along() * if hold.flips { -1. } else { 1. }).dot(faces.out).clamp(-1., 1.).asin();
    if !faces.round && skew.abs() > 0.05 {
        trials.insert(0, (first, skew * sign, slide, 0.));
        trials.insert(1, (first, skew * 0.5 * sign, slide, 0.));
    }
    // The fingers must pass through the opening, past the crossbars.
    if handle && active.has(Finger::Index) {
        if active.has(Finger::Ring) {
            trials.insert(0, (0.017, -0.06, -0.005, -0.14));
            trials.insert(1, (0.018, 0.38, 0., 0.1));
        } else {
            trials.insert(0, (0.005, 0., -0.008, 0.));
        }
    }

    if low {
        // Place the short face under the lower two fingers.
        let dy = 0.017 * scale - offset;
        trials.insert(0, (0.005, 0., 0.015 * scale - offset, 0.));
        trials.insert(1, (0.008, -0.08, 0.018 * scale - offset, 0.));
        trials.insert(2, (0.016, 0., 0.014 * scale - offset, 0.));
        trials.insert(3, (0.008, -0.08, 0.021 - offset, -0.2));
        trials.insert(4, (0.005, -0.18, dy, 0.));
        trials.insert(5, (0.005, -0.18, dy + 0.004, 0.));
        trials.insert(6, (0.011, -0.18, dy, 0.));
    }
    let cant = hold.site.out().dot(faces.across).clamp(-1., 1.).asin();
    if !faces.round && cant.abs() > 0.05 && hold.site.out().dot(faces.out) > 0.8 {
        trials.insert(0, (first, 0., slide, cant * 0.5));
    }
    let mut placed: Vec<_> = trials
        .into_iter()
        .map(|(crease, angle, slide, tilt)| {
            let yaw = Quat::from_axis_angle(faces.out, if faces.round { 0. } else { angle * sign });
            let yaw = if handle { Quat::from_axis_angle(faces.across, tilt * sign) } else { Quat::from_axis_angle(faces.out.cross(faces.across), tilt) } * yaw;

            let x = if faces.round { crease * scale } else { faces.half.x - crease * scale };
            let overhang = (2. * faces.half.x / scale - 0.090).clamp(0., 0.010);
            let contact = if handle && tilt != 0. {
                0.0002
            } else if low && tilt == 0. {
                0.0007
            } else if faces.round && faces.half.x < 0.003 {
                -0.0028
            } else {
                0.0013
            };

            let pressure = contact - (0.0023 + overhang * 0.18) * ease * if tilt > 0. { 0. } else { 1. };
            Trial { x, slide, yaw, pressure, follows_size: angle == 0. }
        })
        .collect();
    if faces.round && faces.half.x >= 0.003 {
        // Try a lighter touch before shifting the palm sideways.
        let index = 1 + usize::from(faces.half.x > scale * 0.046);
        placed.insert(index, Trial { x: 0., slide, yaw: Quat::IDENTITY, pressure: 0.0004, follows_size: false });
    } else if low && !faces.round {
        placed.insert(0, Trial { x: faces.half.x - 0.005 * scale, slide: faces.half.y - offset, yaw: Quat::IDENTITY, pressure: 0.0013, follows_size: true });
    }
    placed
}

/// The palm and fingers stay fixed on the object throughout a hold.
#[derive(Default)]
pub(super) struct Wrap {
    at: Option<Place>,
    wide: f32,
    round: bool,
    closed: Option<Pose>,
    missed: Option<Missed>,
}

impl Wrap {
    pub fn fit(&mut self, h: &Human, side: usize, sheet: &Prop, pp: &PropPose, id: AnchorId, hold: &mut Hold, limits: &Limits) {
        if !matches!(hold.grip, Grip::Palm(_)) {
            return;
        }
        let anchor_place = hold.site.place;
        let may_turn = hold.site.round;
        if let Some(at) = self.at {
            hold.site.place = at.within(&anchor_place);
            hold.site.wide = self.wide;
            hold.site.round = self.round;
        } else {
            let anchor = hold.site.place.at;

            let Some((mut faces, mut hull, mut world, primary)) = Faces::at(sheet, pp, id, hold, side) else {
                return;
            };
            // The chosen edge has to be on the side of the anchor. A flat hand goes around none, and stays on the face that it was given.
            if !faces.round && hold.grip.holds() && (anchor - faces.centre).dot(faces.across) < -0.5 * faces.half.x {
                faces.across = -faces.across;
                faces.out = -faces.out;
                if matches!(hull, Hull::Box(_)) {
                    (hull, world) = faces.solid();
                }
            }
            let [_, up, palm] = grasp::ways(h, side);
            let scale = grasp::size(h, side);
            let wrist = h.still.bone(h.arm[side].end).at;
            let turn = facing(faces.up, faces.out) * facing(up, -palm).conjugate();
            let center = wrist + grasp::middle(h, side);
            let rest = HandShape::of(h, &h.still, side);
            let orientation = facing(if hold.flips { -faces.up } else { faces.up }, faces.out);
            let capacity = span(h, side, hold.grip, &rest, faces.round);
            if capacity > 0. && 2. * faces.half.z > capacity {
                self.missed = Some(Missed { side, why: Why::Wide, by: capacity });
                self.at = Some(hold.site.place.against(&anchor_place));
                self.wide = hold.site.wide;
                self.round = hold.site.round;
                hold.grip = Grip::Palm(Fingers::default());
                return;
            }
            let little = rest.finger(Finger::Little).first().map_or(0., |p| (wrist - p.from).dot(up));
            let offset = (anchor - faces.centre).dot(faces.up);
            let sign = if side == LEFT { -1. } else { 1. };
            let mut trials = trials(&faces, &hull, hold, little, offset, sign, scale, sheet.solids().len() > 1, sheet.part_of(id).is_some());
            let edge = matches!(hull, Hull::Box(_))
                && sheet.solids().len() == 1
                && hold.grip.fingers() == Fingers::ALL
                && faces.half.y > 0.06
                && faces.half.x > 0.016 * scale
                && (anchor - faces.centre).dot(faces.out).abs() < 0.5 * faces.half.z
                && hold.site.out().dot(faces.out) > 0.999
                && hold.site.along().dot(faces.up).abs() > 0.999;
            // The hand starts on the broad face and rolls toward the
            // narrow one as it runs out of finger length. Move the crease
            // with the turn so the palm never drops off the corner.
            let around_edge = |r: f32, slide: f32, across_axis: Vec3, normal: Vec3| {
                let t = ((r / scale - 0.005) / 0.026).clamp(0., 1.4);
                let mut across = 0.011 - 0.005 * t;
                let mut tilt = 0.22 * t;
                let mut pressure = 0.0013 + 0.0002 * t;
                let w = ((r / scale - 0.018) / 0.017).clamp(0., 1.);
                across += (0.016 - across) * w;
                tilt += (0.90 - tilt) * w;
                pressure += (0.0013 - pressure) * w;
                let x = faces.half.x - across * scale;
                let yaw = Quat::from_axis_angle(normal.cross(across_axis), tilt);
                Trial { x, slide, yaw, pressure, follows_size: true }
            };
            if edge {
                let slide = trials[0].slide;
                trials.insert(0, around_edge(faces.half.z, slide, faces.across, faces.out));
            }
            // On a tapered handle use the section at the anchor. Leave
            // broad objects, short grips and the end of a bar alone.
            let half = hull.half();
            let breadth = if matches!(hull, Hull::Tight(_)) && faces.round && hold.site.wide > 0. { hold.site.wide } else { 2. * half.x.max(half.y) };
            let handle = hold.grip.fingers().has(Finger::Thumb)
                && hold.grip.fingers().has(Finger::Index)
                && !matches!(hull, Hull::Ball(..))
                && (0.010..=0.055).contains(&breadth)
                && half.z >= 0.04
                && faces.half.y - offset > 0.03 * scale;
            let shaft = |place| Shaft::new(place, up, center, 2. * rest.finger(Finger::Index)[0].radius);
            let mut best = f32::INFINITY;
            let mut merit = (2, f32::INFINITY);
            let mut opposed = false;
            for (index, trial) in trials.into_iter().enumerate() {
                let place = |trial: &Trial, hull: &Hull, mut z: f32| {
                    let turn = trial.yaw * turn;
                    let start = faces.centre + faces.across * trial.x + faces.up * (trial.slide - (faces.centre - anchor).dot(faces.up));
                    // Solve the edge in its own frame. Tiny round-off in
                    // rotated world coordinates can change a fingertip seed.
                    let (origin, at, normal, rotation) = if edge && index == 0 {
                        let across = Vec3::X * -sign;
                        let yaw = around_edge(z, trial.slide, across, Vec3::Y).yaw;
                        let rotation = yaw * (facing(Vec3::Z, Vec3::Y) * facing(up, -palm).conjugate());
                        let object = Place::new(Vec3::ZERO, facing(across, Vec3::Z));
                        (object, across * trial.x + Vec3::Z * (trial.slide + offset), Vec3::Y, rotation)
                    } else {
                        (world, start, faces.out, turn)
                    };
                    let local = |z| origin.against(&Place::new(at + normal * z - rotation * center, rotation));
                    for _ in 0..4 {
                        let place = local(z);
                        let gap = rest.palm().iter().map(|p| clear::between(p, hull, &place).meters).fold(f32::INFINITY, f32::min);
                        z -= gap + trial.pressure;
                    }
                    (local(z), z, start, turn)
                };
                let (local, z, start, turn) = place(&trial, &hull, faces.half.z);
                let Trial { x, slide, yaw, pressure: _, follows_size } = trial;
                let mut pose = h.skeleton.rest();
                let carrier = Place::new(start + faces.out * z - turn * center, turn);
                let mut actual = pp.clone();
                actual.place = pp.place.against(&carrier);
                let slots = sheet
                    .sheet()
                    .slots
                    .values()
                    .filter(|slot| slot.part.is_none())
                    .map(|slot| {
                        let at = actual.place.point(slot.at);
                        Pill::new(at, at + actual.place.turn * slot.out * 0.06, slot.size.max_element() * 0.5)
                    })
                    .collect();
                let others = sheet
                    .solids()
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, (solid, part))| {
                        let place = Place::new(solid.at, solid.turn).within(&actual.part(sheet, *part));
                        let near = place.at.distance(center) < solid.hull.half().length() + 0.13 * scale;
                        (near && Some(idx) != primary).then_some((&solid.hull, place))
                    })
                    .collect();
                let surface = Surface { hull: &hull, place: local, slots, others, planes: planes(&hull, local) };
                let mut angles = [[0.; 5]; 5];
                let fit = |pose: &mut Pose, angles: &mut [[f32; 5]; 5], project: bool| {
                    if !solve(h, side, hold.grip, limits, &surface, pose, angles, if project { Pass::Seat } else { Pass::Close(None) }) {
                        return (f32::INFINITY, 180., 0.);
                    }
                    let measure = |pose: &Pose| miss(h, side, hold.grip, pose, &rest, sheet, &actual, id, &surface.slots);
                    // Only revisit a finger if this placement otherwise works.
                    // In particular, keep the same bends across nearby sizes.
                    let mut check = measure(pose);
                    if check.score <= 0.002
                        && check.open <= 59.9
                        && !check.turned.is_empty()
                        && solve(h, side, hold.grip, limits, &surface, pose, angles, Pass::Align(check.turned))
                    {
                        check = measure(pose);
                    }
                    let mut shortfall = 0.;
                    if handle && check.score.max(check.facing_error) <= 0.002 && check.open <= 59.9 {
                        // Keep a believable hold as it is. Try moving only the
                        // thumb before asking the palm to move on the shaft.
                        let shaft = shaft(local);
                        shortfall = shaft.shortfall(h, pose, side);
                        if shortfall > 0. {
                            let mut trial = pose.clone();
                            let mut trial_angles = *angles;
                            if solve(h, side, hold.grip, limits, &surface, &mut trial, &mut trial_angles, Pass::Shaft(shaft)) {
                                let after = measure(&trial);
                                let extra = shaft.shortfall(h, &trial, side);
                                if after.score.max(after.facing_error) <= 0.002 && after.open <= 59.9 && extra < shortfall {
                                    *pose = trial;
                                    check = after;
                                    shortfall = extra;
                                }
                            }
                        }
                    }
                    (check.score.max(check.facing_error), check.open, shortfall)
                };
                let mut result = (f32::INFINITY, 180., 0.);
                if sheet.solids().len() == 1
                    && hold.grip.fingers() == Fingers::ALL
                    && follows_size
                    && faces.half.y > 0.06
                    && faces.half.z > 0.004 * scale
                    && matches!(hull, Hull::Box(_) | Hull::Round(..))
                    && (anchor - faces.centre).dot(faces.out).abs() < 0.5 * faces.half.z
                {
                    // A tiny change in diameter can switch between two equally
                    // good curls. Start from one curl per hand and shape,
                    // then move the surface to its real size in steps of
                    // at most 2 mm. Keep the same joint solution at each step.
                    let nominal = if faces.round {
                        0.024
                    } else if edge && index == 0 {
                        0.018
                    } else {
                        0.031
                    } * scale;
                    let mut reference = hull.clone();
                    let mut r = nominal;
                    for pass in 0..20 {
                        match &mut reference {
                            Hull::Box(half) => half.y = r,
                            Hull::Round(radius, _) => *radius = r,
                            _ => break,
                        }
                        let step_trial = if edge && index == 0 { around_edge(r, slide, faces.across, faces.out) } else { trial };
                        let reference_surface =
                            Surface { hull: &reference, place: place(&step_trial, &reference, r).0, slots: vec![], others: vec![], planes: vec![] };
                        let stage = if pass > 0 {
                            Pass::Seat
                        } else {
                            // Carry the thumb round with the same curl as a
                            // cylinder changes diameter, just like the fingers.
                            Pass::Close((handle && faces.round).then(|| shaft(reference_surface.place)))
                        };
                        if !solve(h, side, hold.grip, limits, &reference_surface, &mut pose, &mut angles, stage) {
                            break;
                        }
                        // As the pads meet on a thin edge the remaining
                        // clearance changes faster than the hinge angles.
                        let step = if edge && r < 0.011 * scale { 0.0008 } else { 0.002 } * scale;
                        let delta = faces.half.z - r;
                        if delta.abs() <= step {
                            result = fit(&mut pose, &mut angles, true);
                            break;
                        }
                        r += step * delta.signum();
                    }
                }
                if result.0 > 0.0019 || result.1 > 59.9 {
                    result = fit(&mut pose, &mut angles, false);
                }
                let (score, open, shortfall) = result;
                // A verified grasp always beats a miss, even if the handle
                // leaves no space to bring the thumb round the far side.
                let priority = if open > 59.9 || score > 0.002 {
                    2
                } else if shortfall > 0. {
                    1
                } else {
                    0
                };
                let rank = (priority, score + open * 0.00001 + shortfall);
                if rank < merit {
                    merit = rank;
                    opposed = open <= 59.9;
                    best = score;
                    hold.site.place.turn = yaw * orientation;
                    self.closed = Some(pose);
                    hold.site.round =
                        may_turn && faces.round && x == 0. && !matches!(hull, Hull::Tight(_)) && (sheet.solids().len() == 1 || sheet.part_of(id).is_some());
                    if hold.site.round {
                        hold.site.wide = z * 2.;
                        hold.site.place.at = start;
                    } else {
                        hold.site.place.at = start + faces.out * z;
                    }
                }
                if opposed && best < 0.00196 && open < 55. && merit.0 == 0 {
                    break;
                }
            }
            if best > 0.002 || !opposed {
                self.missed = Some(Missed { side, why: Why::Fingers, by: best });
            }
            self.at = Some(hold.site.place.against(&anchor_place));
            self.wide = hold.site.wide;
            self.round = hold.site.round;
        }
        hold.grip = Grip::Palm(Fingers::default());
    }

    pub fn put(&self, h: &Human, pose: &mut Pose, posed: &mut Posed, side: usize, grip: Grip) -> Result<(), Missed> {
        if let Some(closed) = &self.closed {
            restore(h, pose, side, grip, closed);
            pose.place(&h.skeleton, posed);
        }
        self.missed.map_or(Ok(()), Err)
    }
}
