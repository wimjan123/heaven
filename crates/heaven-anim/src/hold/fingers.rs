//! Work on the unloaded hand. Every offset here starts at the wrist, on the axes of the body at rest.

use std::f32::consts::PI;

use glam::{Mat3, Quat, Vec3};

use super::{
    Finger, Grip, HandPlan, Hold, Human, Pose, Posed,
    arm::project,
    search::{Pick, samples},
};
use crate::{
    Place,
    anatomy::{self, Limits},
    clear, grasp,
};
use heaven_asset::prop::Hull;

/// What the last joint of a finger bends for each radian of the middle one.
const FOLLOWS: f32 = 2.0 / 3.0;
/// Degrees.
const SPARE: f32 = 0.05;

#[derive(Clone, Copy)]
struct Digit {
    root: Vec3,
    bones: [Vec3; 3],
    normal: Vec3,
    deep: f32,
    across: Vec3,
    palm: Vec3,
    bank: f32,
    end: Vec3,
    follows: f32,
    flex: Vec3,
    spread: Vec3,
    roll: Vec3,
    thumb: bool,
    /// From where to where spread, bend and curl go, in radians from how the finger is at rest, and how far a thumb goes round.
    bounds: [[f32; 2]; 3],
    cone: f32,
}

#[derive(Clone, Copy)]
struct Shape {
    turns: [Quat; 3],
    at: Vec3,
    out: Vec3,
}

impl Digit {
    fn new(h: &Human, side: usize, finger: Finger, axes: [Vec3; 3], limits: &Limits) -> Self {
        let [along, across, palm] = axes;
        let thumb = finger == Finger::Thumb;
        let wrist = h.still.bone(h.arm[side].end).at;
        let pad = grasp::flat_pad(h, &h.still, side, finger);
        let [a, b, c] = match h.fingers[side][finger.index()][..] {
            [.., a, b, c] => [a, b, c].map(|bone| h.still.bone(bone).at),
            _ => [wrist; 3],
        };
        let way = (b - a).normalize_or(along);
        let [knuckle, aside, middle, last] = limits.of(finger);
        let rest = anatomy::finger(h, &h.still, side, finger).unwrap_or_default();
        // A little less than it may, so that rounding never brings a joint beyond.
        let goes = |[low, high]: [f32; 2], rest: f32| [low + SPARE - rest, high - SPARE - rest].map(f32::to_radians);
        let bounds = if thumb {
            [[-PI, PI], goes(middle, rest.middle), goes(last, rest.last)]
        } else {
            // The last joint does two thirds of what the middle one does, so the one that ends first ends both.
            let ([low, high], [from, to]) = (goes(middle, rest.middle), goes(last, rest.last).map(|it| it / FOLLOWS));
            [goes(aside, rest.leans), goes(knuckle, rest.bends), [low.max(from).min(0.0), high.min(to)]]
        };
        Self {
            bounds,
            cone: (knuckle[1] - SPARE).to_radians(),
            root: a - wrist,
            bones: [b - a, c - b, pad.at - c],
            normal: pad.out,
            deep: pad.deep,
            across,
            palm,
            bank: 0.0,
            end: grasp::end(h, side, finger),
            follows: FOLLOWS,
            thumb,
            flex: way.cross(if thumb { pad.out } else { palm }).normalize_or(across),
            spread: if thumb { along.cross(palm) } else { along.cross(across) },
            roll: across.cross(palm),
        }
    }

    /// Side contact keeps the bank fixed while the knuckle spreads and the two hinges bend.
    fn banked(mut self, bank: f32) -> Self {
        self.bank = bank;
        let way = (self.bones[2] - self.normal * self.deep).normalize_or(self.roll);
        let normal = grasp::bearing(self.normal, way, self.across, bank.sin() * self.flex.dot(self.across).abs());
        self.bones[2] += self.deep * (normal - self.normal);
        self.normal = normal;
        self
    }

    /// The thumb opposes at the saddle joint and bends at its two hinges.
    /// On the other fingers the distal hinge follows the middle one.
    fn shape(self, q: [f32; 4]) -> Shape {
        self.opposed(q, 0.0)
    }

    fn bounded(self, mut q: [f32; 4]) -> Shape {
        self.clamp(&mut q);
        self.shape(q)
    }

    fn opposed(self, [spread, bend, curl, roll]: [f32; 4], twist: f32) -> Shape {
        let hinge = |radians| Quat::from_axis_angle(self.flex, radians);
        let base = self.base(spread, roll);
        let turns = if self.thumb {
            let base = base * Quat::from_axis_angle(self.bones[0].normalize_or(self.roll), twist);
            [base, base * hinge(bend), base * hinge(bend + curl)]
        } else {
            [base * hinge(bend), base * hinge(bend + curl), base * hinge(bend + curl * (1.0 + self.follows))]
        };
        let [a, b, c] = self.bones;
        Shape { turns, at: self.root + turns[0] * a + turns[1] * b + turns[2] * c, out: turns[2] * self.normal }
    }

    // Spread, proximal and distal bends and thumb opposition, in radians. Other fingers
    // bank only for side contact, so there is no free twist to trade for extra reach.
    fn clamp(self, q: &mut [f32; 4]) {
        for (v, [low, high]) in q.iter_mut().zip(self.bounds) {
            *v = v.clamp(low, high);
        }
        if !self.thumb {
            q[3] = 0.0;
            // A spread shortens the forward projection. Limit the angle
            // seen in the palm plane, just as anatomy::finger measures it.
            let first = self.bones[0].normalize_or(self.roll);
            let ahead = first.reject_from_normalized(self.palm).normalize_or(self.roll);
            let rest = first.dot(self.palm).atan2(first.dot(ahead));
            let base = self.base(q[0], 0.);
            let now = base * (Quat::from_axis_angle(self.flex, q[1]) * first);
            let measured = now.dot(self.palm).atan2(now.dot(ahead)) - rest;
            let [lo, hi] = self.bounds[1];
            let angle = measured.clamp(lo, hi);
            if angle != measured {
                let (s, c) = (angle + rest).sin_cos();
                let normal = base.conjugate() * (self.palm * c - ahead * s);
                q[1] = (-normal.dot(first)).atan2(normal.dot(self.flex.cross(first)));
            }
            return;
        }
        // The first bone of a thumb goes round in a cone. One that is beyond it goes back the way it came.
        let first = self.bones[0];
        let round = |share: f32| (self.base(q[0] * share, q[3] * share) * first).angle_between(first);
        if round(1.0) > self.cone {
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..16 {
                let middle = (low + high) * 0.5;
                if round(middle) > self.cone { high = middle } else { low = middle }
            }
            (q[0], q[3]) = (q[0] * low, q[3] * low);
        }
    }

    /// How the first bone stands for a spread and a roll.
    fn base(self, spread: f32, roll: f32) -> Quat {
        Quat::from_axis_angle(self.spread, spread) * Quat::from_axis_angle(self.roll, roll + self.bank)
    }

    /// Derivatives of the pad position, in metres per radian.
    fn jacobian(self, q: [f32; 4], shape: Shape) -> [Vec3; 4] {
        let [a, b, _] = self.bones;
        let first = shape.turns[0] * a;
        let next = shape.turns[1] * b;
        let end = shape.at - self.root;
        let flex = shape.turns[0] * self.flex;
        let distal = flex.cross(end - first - next);
        let roll = Quat::from_axis_angle(self.spread, q[0]) * self.roll;
        let bends = if self.thumb { [flex.cross(end - first), distal] } else { [flex.cross(end), flex.cross(end - first) + distal * self.follows] };
        [self.spread.cross(end), bends[0], bends[1], if self.thumb { roll.cross(end) } else { Vec3::ZERO }]
    }

    /// Small turns towards the other pad. Position takes precedence when the two disagree.
    fn face(self, q: [f32; 4], shape: Shape, normal: Vec3) -> [f32; 4] {
        let flex = shape.turns[0] * self.flex;
        let roll = Quat::from_axis_angle(self.spread, q[0]) * self.roll;
        let torque = shape.out.cross(normal) * 0.15;
        let curl = torque.dot(flex);
        [torque.dot(self.spread), curl, if self.thumb { curl } else { curl * (1.0 + self.follows) }, if self.thumb { torque.dot(roll) } else { 0.0 }]
    }

    fn touch(self, start: [f32; 4], target: Vec3, normal: Vec3) -> Shape {
        let mut q = start;
        self.clamp(&mut q);
        let mut best = self.shape(q);
        let mut cost = f32::INFINITY;
        for i in 0..28 {
            let shape = self.shape(q);
            let error = target - shape.at;
            let score = error.length_squared() + 1e-6 * shape.out.distance_squared(normal);
            if score < cost {
                best = shape;
                cost = score;
            }
            if cost < 1e-12 || (!self.thumb && error.length_squared() < 1e-12) {
                break;
            }
            // Use the thumb's spare axis for pressure. Finish with position alone.
            let turn = if self.thumb && i < 18 { self.face(q, shape, normal) } else { [0.0; 4] };
            let j = self.jacobian(q, shape);
            let mut left = error;
            for k in 0..4 {
                left -= j[k] * turn[k];
            }
            let step = correction(j, left);
            for k in 0..4 {
                q[k] += (turn[k] + j[k].dot(step)).clamp(-0.28, 0.28);
            }
            self.clamp(&mut q);
        }
        best
    }

    /// Follow the closing arc back from a fist until the pad is on the far face.
    fn wrap(self, palm: Vec3, depth: f32) -> Shape {
        let arc = |t: f32| self.bounded(if self.thumb { [-0.48 + t * 0.94, 0.62, 0.38, 1.23] } else { [0.0, 1.42, 1.83 * t, 0.0] });
        let gap = |shape: Shape| shape.at.dot(palm) - depth;
        let mut best = arc(1.0);
        let mut last = best;
        for i in (0..32).rev() {
            let mut t = i as f32 / 32.0;
            let it = arc(t);
            if gap(it).abs() < gap(best).abs() {
                best = it;
            }
            if gap(it) * gap(last) <= 0.0 {
                let mut dt = 1.0 / 32.0;
                for _ in 0..12 {
                    dt *= 0.5;
                    best = arc(t + dt);
                    if gap(best) * gap(it) > 0.0 {
                        t += dt;
                    }
                }
                break;
            }
            last = it;
        }
        best
    }
}

// Damped least squares in the three coordinates of the contact, independent of the number of hinges.
fn correction(j: impl IntoIterator<Item = Vec3>, error: Vec3) -> Vec3 {
    let mut m = Mat3::IDENTITY * 0.000009;
    for v in j {
        m += Mat3::from_cols(v * v.x, v * v.y, v * v.z);
    }
    m.inverse() * error
}

fn start(finger: Finger) -> [f32; 4] {
    if finger == Finger::Thumb { [-0.2, 0.32, 0.25, 0.85] } else { [0.0, 0.3, 0.52, 0.0] }
}

// Position the centres of the two ends of the last pills. Their line gives the
// two inward contact normals, provided that both points are on the pulp.
fn rounded(mut a: Digit, mut b: Digit, wide: f32) -> Option<[Shape; 2]> {
    // The further the finger is across the palm, the further the thumb must come
    // around. The relaxed pose is in radians, with a shallower distal bend than
    // in a fist. Only flex the thumb slightly at the last two joints.
    let reach = (a.root - b.root).dot(a.across) / b.bones[0].length().max(1e-6);
    let across = reach.clamp(0.0, 0.5);
    let home = [0.35 * across, 0.0, 0.04 - 0.09 * across, 0.87 + 0.74 * across, -0.04, 0.86 + 0.07 * across, 0.73 + 0.15 * across];
    let mut angles = home;
    let twist = a.roll.dot(a.bones[0]).signum() * 0.87;
    b.follows = 0.43;
    for d in [&mut a, &mut b] {
        d.bones[2] = d.end - d.end.try_normalize()? * d.deep;
    }
    let distance = wide + a.deep + b.deep;
    let mut cost = f32::INFINITY;
    let mut best = None;
    for i in 0..28 {
        let [spread, mp, ip, roll, aside, bend, curl] = angles;
        let mut x = [spread, mp, ip, roll];
        let mut y = [aside, bend, curl, 0.0];
        if i == 0 {
            a.clamp(&mut x);
            b.clamp(&mut y);
        }
        let p = a.opposed(x, twist);
        let q = b.shape(y);
        let gap = q.at - p.at;
        let out = gap.try_normalize()?;
        let err = gap.length() - distance;
        let u = p.turns[2] * a.end.normalize();
        let v = q.turns[2] * b.end.normalize();
        // Sine of the angle from the belly of each pad towards its nail.
        let (ta, tb) = (u.dot(out), v.dot(-out));
        let facing = p.out.dot(out).min(q.out.dot(-out));
        let comfort: f32 = angles.iter().zip(home).map(|(x, y)| (x - y).powi(2)).sum();
        // Aim about 18 to 31 degrees forward. Establish separation before
        // correcting the angles, since the centre line can turn quickly at first.
        let excess = |t: f32| t - t.clamp(0.31, 0.51);
        let angle_weight = if i >= 5 && (excess(ta) != 0.0 || excess(tb) != 0.0) { 1.0 } else { 0.0 };
        let score = (err * 1000.0).powi(2) + excess(ta).powi(2) + excess(tb).powi(2) + 0.01 * (comfort + (1.0 - facing).powi(2));
        if i >= 5 && score < cost && facing > 0.71 && ta > 0.11 && tb > 0.11 {
            cost = score;
            best = Some([Shape { at: p.at + out * a.deep, out, ..p }, Shape { at: q.at - out * b.deep, out: -out, ..q }]);
        }
        // Differentiate the gap and both contact angles. Scale the last two by
        // the skin radii so all three residuals are lengths. Project a small step
        // towards comfort onto these constraints, then polish the contact alone.
        let ja = a.jacobian(x, p);
        let jb = b.jacobian(y, q);
        let movement = [-ja[0], -ja[1], -ja[2], -ja[3], jb[0], jb[1], jb[2]];
        let fa = p.turns[0] * a.flex;
        let fb = q.turns[0] * b.flex;
        let axes = [a.spread, fa, fa, Quat::from_axis_angle(a.spread, spread) * a.roll, b.spread, fb, fb * (1.0 + b.follows)];
        let mut delta = Vec3::new(err, excess(ta) * a.deep * angle_weight, excess(tb) * b.deep * angle_weight);
        let shift: [f32; 7] = if i < 20 { std::array::from_fn(|k| (home[k] - angles[k]) * 0.15) } else { [0.; 7] };
        let j: [Vec3; 7] = std::array::from_fn(|k| {
            let dn = movement[k].reject_from_normalized(out) / gap.length();
            let da = dn.dot(u) + if k < 4 { axes[k].cross(u).dot(out) } else { 0.0 };
            let db = -dn.dot(v) - if k >= 4 { axes[k].cross(v).dot(out) } else { 0.0 };
            let derivative = Vec3::new(movement[k].dot(out), da * a.deep * angle_weight, db * b.deep * angle_weight);
            delta += shift[k] * derivative;
            derivative
        });
        let step = correction(j, delta);
        for k in 0..7 {
            angles[k] += (shift[k] - j[k].dot(step)).clamp(-0.15, 0.15);
        }
        let mut x = [angles[0], angles[1], angles[2].clamp(-0.08, 0.34), angles[3]];
        let mut y = [angles[4], angles[5].clamp(0.72, 0.94), angles[6].clamp(0.63, 0.94), 0.0];
        a.clamp(&mut x);
        b.clamp(&mut y);
        angles[..4].copy_from_slice(&x);
        angles[4..].copy_from_slice(&y[..3]);
    }
    best
}

fn pinch(a: Digit, b: Digit, across: Vec3, wide: f32) -> [Shape; 2] {
    if b.thumb {
        let [b, a] = pinch(b, a, across, wide);
        return [a, b];
    }
    let sign = (a.root - b.root).dot(across).signum();
    let (a, b) = if a.thumb { (a, b) } else { (a.banked(sign * 0.26), b.banked(-sign * 0.26)) };
    let (mut x, mut y) = if a.thumb { ([0.0, 0.05, 0.0, 1.0], [-0.15, 1.1, 0.4, 0.0]) } else { ([0.0, 0.25, 0.50, 0.0], [0.0, 0.18, 0.75, 0.0]) };
    a.clamp(&mut x);
    b.clamp(&mut y);
    let mut best = [a.shape(x), b.shape(y)];
    let mut cost = f32::INFINITY;
    let mut twist = if a.thumb { a.roll.dot(a.bones[0]).signum() * 0.55 } else { 0.0 };
    for i in 0..170 {
        let (p, q) = (a.opposed(x, twist), b.shape(y));
        let direction = (q.out - p.out).normalize_or(across * sign);
        let error = direction * wide - (p.at - q.at);
        let score = error.length_squared() + 1e-6 * (p.out + q.out).length_squared();
        if score < cost {
            cost = score;
            best = [p, q];
        }
        if cost < 1e-12 {
            break;
        }
        let (ja, jb) = (a.jacobian(x, p), b.jacobian(y, q));
        let (dx, dy) = if i < 150 { (a.face(x, p, -direction), b.face(y, q, direction)) } else { ([0.0; 4], [0.0; 4]) };
        let axis = if a.thumb { p.turns[0] * a.bones[0].normalize_or(a.roll) } else { Vec3::ZERO };
        let j = axis.cross(p.at - a.root);
        let dt = if i < 150 { 0.15 * axis.dot(p.out.cross(-direction)) } else { 0.0 };
        let mut left = error - j * dt;
        for k in 0..4 {
            left -= ja[k] * dx[k] - jb[k] * dy[k];
        }
        let step = correction(ja.into_iter().chain(jb).chain([j]), left);
        twist = (twist + dt + j.dot(step)).clamp(-0.88, 0.88);
        for k in 0..4 {
            x[k] += (dx[k] + ja[k].dot(step)).clamp(-0.22, 0.22);
            y[k] += (dy[k] - jb[k].dot(step)).clamp(-0.22, 0.22);
        }
        a.clamp(&mut x);
        b.clamp(&mut y);
    }
    best
}

impl Hold {
    fn open(&self) -> f32 {
        self.opens * (1.0 - self.much.clamp(0.0, 1.0))
    }

    pub(super) fn goal(&self, turn: f32, slide: f32) -> (Vec3, Vec3) {
        let out = Quat::from_axis_angle(self.site.along(), turn) * self.site.out();
        let at = self.site.place.at + self.site.along() * slide;
        let radius = if self.site.round { self.site.wide * 0.5 } else { 0.0 };
        (if matches!(self.grip, Grip::Pinch(..)) { at } else { at + out * (radius + self.open()) }, out)
    }

    pub(super) fn gap(&self, h: &Human, posed: &Posed, side: usize, turn: f32, slide: f32) -> f32 {
        let (at, out) = self.goal(turn, slide);
        let pad = |finger| grasp::pad(h, posed, side, finger).at;
        match self.grip {
            Grip::Pinch(a, b) => {
                let d = out * (self.site.wide * 0.5 + self.open());
                pad(a).distance(at + d).max(pad(b).distance(at - d))
            }
            Grip::Tip(f) => pad(f).distance(at),
            Grip::Palm(fingers) => {
                let palm = grasp::palm(h, posed, side).0;
                fingers.iter().map(|f| ((pad(f) - palm).dot(out) + self.site.wide + 2.0 * self.open()).abs()).fold(palm.distance(at), f32::max)
            }
        }
    }
}

pub(super) struct Hand {
    digits: [Digit; 5],
    shapes: [Shape; 5],
    pub axes: [Vec3; 3],
    pub at: Vec3,
    pub out: Vec3,
}

impl Hand {
    /// For somebody whose fingers go as far as those of everybody.
    pub fn within(h: &Human, side: usize, lead: &Hold, limits: &Limits) -> Self {
        let axes = grasp::ways(h, side);
        let [_, across, palm] = axes;
        let digits = Finger::ALL.map(|f| Digit::new(h, side, f, axes, limits));
        let mut shapes = Finger::ALL.map(|f| digits[f.index()].bounded(if f == Finger::Thumb { [0.0, 0.1, 0.1, 0.16] } else { [0.0, 0.22, 0.27, 0.0] }));
        let (at, out) = match lead.grip {
            Grip::Palm(fingers) => {
                let at = grasp::middle(h, side);
                for f in fingers.iter() {
                    shapes[f.index()] = digits[f.index()].wrap(palm, at.dot(palm) + lead.site.wide + 2.0 * lead.open());
                }
                (at, -palm)
            }
            Grip::Tip(f) => {
                let pad = digits[f.index()].bounded(start(f));
                shapes[f.index()] = pad;
                (pad.at, -pad.out)
            }
            Grip::Pinch(a, b) => {
                let (one, two) = (digits[a.index()], digits[b.index()]);
                let wide = lead.site.wide + 2.0 * lead.open();
                let tips = if wide <= one.deep + two.deep {
                    use Finger::{Index, Middle, Thumb};
                    match (a, b) {
                        (Thumb, Index | Middle) => rounded(one, two, wide),
                        (Index | Middle, Thumb) => rounded(two, one, wide).map(|[p, q]| [q, p]),
                        _ => None,
                    }
                } else {
                    None
                };
                if tips.is_some() {
                    for f in [Finger::Middle, Finger::Ring, Finger::Little] {
                        let amount = 0.46 + 0.08 * (f.index() - 2) as f32;
                        let mut angles = [0.0, amount, amount * 1.18, 0.0];
                        digits[f.index()].clamp(&mut angles);
                        shapes[f.index()] = digits[f.index()].shape(angles);
                    }
                }
                let [p, q] = tips.unwrap_or_else(|| pinch(one, two, across, wide));
                shapes[a.index()] = p;
                shapes[b.index()] = q;
                ((p.at + q.at) * 0.5, (p.at - q.at).normalize_or(across))
            }
        };
        Self { digits, shapes, axes, at, out }
    }

    /// Extend the finger for a frontal press. A surface facing away takes a curled finger instead.
    pub fn press(&mut self, finger: Finger, facing: f32) {
        let q = if finger == Finger::Thumb {
            [-0.2, 0.2 - 0.32 * facing, 0.2 - 0.45 * facing, 0.85]
        } else {
            [0.0, 0.05 - 0.4 * facing, 0.75 * (-facing).max(0.0), 0.0]
        };
        let shape = self.digits[finger.index()].bounded(q);
        self.shapes[finger.index()] = shape;
        self.at = shape.at;
        self.out = -shape.out;
    }

    /// Turning around the line between pads leaves both contacts unchanged.
    pub fn orient(&self, lead: &Hold, out: Vec3, aim: Vec3) -> Quat {
        let (from, to) = match lead.grip {
            Grip::Palm(_) => (self.axes[1], lead.site.along() * if lead.flips { -1.0 } else { 1.0 }),
            _ => (project(self.at, self.out), project(aim, out)),
        };
        let frame = heaven_asset::prop::facing;
        (frame(to, out) * frame(from, self.out).conjugate()).normalize()
    }

    /// Fit a secondary hold with the wrist fixed. Keep the requested point whenever it is reachable.
    fn also(&self, shapes: &mut [Shape; 5], hold: &Hold, wrist: Vec3, turn: Quat, close: f32) -> Pick {
        let solve = |pick: Pick, shapes: &mut [Shape; 5]| {
            let (at, out) = hold.goal(pick.turn, pick.slide);
            let mut touch = |f: Finger, target: Vec3, normal: Vec3, bank: f32| {
                let digit = self.digits[f.index()].banked(bank);
                let local = turn.conjugate() * (target - wrist);
                let shape = digit.touch(start(f), local, turn.conjugate() * normal);
                shapes[f.index()] = shape;
                shape.at.distance(local)
            };
            match hold.grip {
                Grip::Tip(f) => touch(f, at, -out, 0.0),
                Grip::Pinch(a, b) => {
                    let d = out * (hold.site.wide * 0.5 + hold.open());
                    let bank = if a == Finger::Thumb || b == Finger::Thumb { 0.0 } else { out.dot(turn * self.axes[1]).signum() * 0.26 };
                    touch(a, at + d, -out, bank).max(touch(b, at - d, out, -bank))
                }
                Grip::Palm(_) => unreachable!("only the lead has a palm"),
            }
        };
        let mut best = Pick::default().limit(hold);
        let mut gap = solve(best, shapes);
        if gap > close {
            let mut trial = *shapes;
            for pick in samples(hold) {
                let distance = solve(pick, &mut trial);
                if distance < gap {
                    *shapes = trial;
                    best = pick;
                    gap = distance;
                }
            }
        }
        best
    }

    pub fn put(&self, h: &Human, pose: &mut Pose, side: usize, plan: &HandPlan, wrist: Vec3, turn: Quat, close: f32) -> [Pick; 5] {
        let mut shapes = self.shapes;
        // Every additional hold uses at least one of the five fingers.
        let mut others = [Pick::default(); 5];
        for (pick, hold) in others.iter_mut().zip(plan.also()) {
            *pick = self.also(&mut shapes, hold, wrist, turn, close);
        }
        for f in Finger::ALL {
            set_digit(h, pose, side, f, shapes[f.index()]);
        }
        others
    }

    /// Keep relaxed fingers clear of the rod for five centimetres on either side of the pinch.
    /// Other contacts keep their own fingers, even when there is very little room.
    pub fn clear_spare(
        &self,
        h: &Human,
        pose: &mut Pose,
        posed: &mut Posed,
        side: usize,
        plan: &HandPlan,
        pick: Pick,
        room: Option<&dyn Fn(&Posed) -> f32>,
    ) -> f32 {
        let lead = plan.leads();
        if !lead.site.round || !matches!(lead.grip, Grip::Pinch(..)) {
            return 0.0;
        }
        let place = Place::new(lead.goal(pick.turn, pick.slide).0, Quat::from_rotation_arc(Vec3::Z, lead.site.along()));
        let rod = Hull::Round(lead.site.wide * 0.5, 0.05);
        let hand = clear::HandShape::of(h, posed, side);
        let mut overlap = 0.0f32;
        for f in Finger::ALL {
            if plan.holds().any(|hold| hold.grip.fingers().has(f)) {
                continue;
            }
            let depth = |hand: &clear::HandShape| hand.finger(f).iter().map(|pill| -clear::between(pill, &rod, &place).meters).fold(0.0f32, f32::max);
            let blocked = |posed: &Posed| room.map_or(0.0, |room| (-room(posed)).max(0.0));
            let mut into = depth(&hand).max(blocked(posed));
            if into == 0.0 {
                continue;
            }
            let mut best = self.shapes[f.index()];
            let digit = self.digits[f.index()];
            for step in 1..=8 {
                let t = step as f32 / 8.0;
                for spread in [0.0, 0.35, -0.35] {
                    let q = if digit.thumb { [spread * t, 0.1, 0.1, 0.16 - 0.42 * t] } else { [spread * t, 0.22 + t, 0.27 + 1.1 * t, 0.0] };
                    let shape = digit.bounded(q);
                    set_digit(h, pose, side, f, shape);
                    pose.place(&h.skeleton, posed);
                    let penetration = depth(&clear::HandShape::of(h, posed, side)).max(blocked(posed));
                    if penetration < into {
                        best = shape;
                        into = penetration;
                    }
                    if into == 0.0 {
                        break;
                    }
                }
                if into == 0.0 {
                    break;
                }
            }
            set_digit(h, pose, side, f, best);
            pose.place(&h.skeleton, posed);
            overlap = overlap.max(depth(&clear::HandShape::of(h, posed, side)));
        }
        overlap
    }
}

fn set_digit(h: &Human, pose: &mut Pose, side: usize, f: Finger, shape: Shape) {
    let [ref rest @ .., a, b, c] = h.fingers[side][f.index()][..] else { return };
    let mut parent = h.still.bone(h.arm[side].end).turn;
    for bone in rest {
        let world = h.still.bone(*bone).turn;
        pose.bone(*bone).turn = (parent.conjugate() * world).normalize();
        parent = world;
    }
    for (bone, delta) in [a, b, c].into_iter().zip(shape.turns) {
        let world = delta * h.still.bone(bone).turn;
        pose.bone(bone).turn = (parent.conjugate() * world).normalize();
        parent = world;
    }
}
