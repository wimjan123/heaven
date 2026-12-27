//! Things that hang from a hook, and the ground they share with cloth and hair: the air, the body that pushes, and numbers
//! that go eight at a time.

use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

use glam::{Affine3A, Quat, Vec3};
use heaven_asset::pack::Limb;

/// Longest step of a solver in seconds, unless it says otherwise. A slower picture takes more of them, so 20 and 144 pictures
/// a second move the same.
pub(crate) const STEP: f32 = 1.0 / 480.0;
/// How far two parts of a body that lie in each other push together, in metres.
const BLEND: f32 = 0.006;
/// A picture never counts for more than this. The game stood still, and nobody should see it catch up.
const LONGEST: f32 = 0.1;

/// How many steps of at most `longest` a picture takes, and how long each is.
pub(crate) fn steps(seconds: f32, longest: f32) -> (usize, f32) {
    let seconds = seconds.clamp(0.0, LONGEST);
    let count = ((seconds / longest).ceil() as usize).max(1);
    (count, seconds / count as f32)
}

/// The share that is left to do of something that fades with `rate`, after `seconds`.
pub(crate) fn fade(rate: f32, seconds: f32) -> f32 {
    1.0 - (-rate * seconds).exp()
}

/// A joint on its way from one pose to another.
pub(crate) fn between(from: &Affine3A, to: &Affine3A, t: f32) -> Affine3A {
    let ((sa, ra, ta), (sb, rb, tb)) = (from.to_scale_rotation_translation(), to.to_scale_rotation_translation());
    Affine3A::from_scale_rotation_translation(sa.lerp(sb, t), ra.slerp(rb, t), ta.lerp(tb, t))
}

/// What blows and pulls at everything loose.
#[derive(Clone, Copy, Debug)]
pub struct Air {
    /// In m/s.
    pub wind: Vec3,
    /// In m/s².
    pub gravity: Vec3,
}

impl Default for Air {
    fn default() -> Self {
        Self { wind: Vec3::ZERO, gravity: Vec3::new(0.0, 0.0, -9.81) }
    }
}

/// Eight numbers. The loops are short and fixed, so the compiler turns each one into a single instruction.
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C, align(32))]
pub(crate) struct Wide(pub [f32; 8]);

impl Wide {
    #[inline(always)]
    pub fn all(value: f32) -> Self {
        Self([value; 8])
    }

    #[inline(always)]
    pub fn of(value: impl Fn(usize) -> f32) -> Self {
        let mut out = [0.0; 8];
        for (i, out) in out.iter_mut().enumerate() {
            *out = value(i);
        }
        Self(out)
    }

    #[inline(always)]
    fn zip(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        let mut out = [0.0; 8];
        for i in 0..8 {
            out[i] = f(self.0[i], other.0[i]);
        }
        Self(out)
    }

    #[inline(always)]
    pub fn max(self, other: Self) -> Self {
        self.zip(other, |a, b| if a > b { a } else { b })
    }

    #[inline(always)]
    pub fn min(self, other: Self) -> Self {
        self.zip(other, |a, b| if a < b { a } else { b })
    }

    #[inline(always)]
    pub fn sqrt(self) -> Self {
        Self::of(|i| self.0[i].sqrt())
    }

    #[inline(always)]
    pub fn over(self, other: Self) -> Self {
        self.zip(other, |a, b| a / b)
    }

    /// `self` times `by` plus `plus`.
    #[inline(always)]
    pub fn mul_add(self, by: Self, plus: Self) -> Self {
        Self::of(|i| self.0[i].mul_add(by.0[i], plus.0[i]))
    }

    /// `yes` where `self` is below `other`, `no` elsewhere.
    #[inline(always)]
    pub fn below(self, other: Self, yes: Self, no: Self) -> Self {
        Self::of(|i| if self.0[i] < other.0[i] { yes.0[i] } else { no.0[i] })
    }

    #[inline(always)]
    pub fn smallest(self) -> f32 {
        self.0.iter().copied().fold(f32::INFINITY, f32::min)
    }
}

macro_rules! wide {
    ($($name:ident $call:ident $sign:tt),*) => {$(
        impl $name for Wide {
            type Output = Self;
            #[inline(always)]
            fn $call(self, other: Self) -> Self {
                self.zip(other, |a, b| a $sign b)
            }
        }
    )*};
}
wide!(Add add +, Sub sub -, Mul mul *);

impl Neg for Wide {
    type Output = Self;
    #[inline(always)]
    fn neg(self) -> Self {
        Self::of(|i| -self.0[i])
    }
}

/// Eight points or directions.
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct Wide3 {
    pub x: Wide,
    pub y: Wide,
    pub z: Wide,
}

impl Wide3 {
    #[inline(always)]
    pub fn all(v: Vec3) -> Self {
        Self { x: Wide::all(v.x), y: Wide::all(v.y), z: Wide::all(v.z) }
    }

    #[inline(always)]
    pub fn of(value: impl Fn(usize) -> Vec3) -> Self {
        let mut out = Self::default();
        for i in 0..8 {
            out.set(i, value(i));
        }
        out
    }

    #[inline(always)]
    pub fn get(&self, i: usize) -> Vec3 {
        Vec3::new(self.x.0[i], self.y.0[i], self.z.0[i])
    }

    #[inline(always)]
    pub fn set(&mut self, i: usize, v: Vec3) {
        (self.x.0[i], self.y.0[i], self.z.0[i]) = (v.x, v.y, v.z);
    }

    #[inline(always)]
    pub fn dot(self, o: Self) -> Wide {
        self.x.mul_add(o.x, self.y.mul_add(o.y, self.z * o.z))
    }

    #[inline(always)]
    pub fn cross(self, o: Self) -> Self {
        Self { x: self.y * o.z - self.z * o.y, y: self.z * o.x - self.x * o.z, z: self.x * o.y - self.y * o.x }
    }

    #[inline(always)]
    pub fn length(self) -> Wide {
        // Never zero, so nothing has to ask before it divides.
        (self.dot(self) + Wide::all(1e-18)).sqrt()
    }

    #[inline(always)]
    pub fn lerp(self, to: Self, t: Wide) -> Self {
        self + (to - self) * t
    }
}

impl Add for Wide3 {
    type Output = Self;
    #[inline(always)]
    fn add(self, o: Self) -> Self {
        Self { x: self.x + o.x, y: self.y + o.y, z: self.z + o.z }
    }
}

impl Sub for Wide3 {
    type Output = Self;
    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        Self { x: self.x - o.x, y: self.y - o.y, z: self.z - o.z }
    }
}

impl Mul<Wide> for Wide3 {
    type Output = Self;
    #[inline(always)]
    fn mul(self, by: Wide) -> Self {
        Self { x: self.x * by, y: self.y * by, z: self.z * by }
    }
}

impl AddAssign for Wide3 {
    #[inline(always)]
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}

impl SubAssign for Wide3 {
    #[inline(always)]
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}

/// Room for [`taut`] to work in.
#[derive(Default)]
pub(crate) struct Rope {
    way: Vec<Wide3>,
    ratio: Vec<Wide>,
    pull: Vec<Wide>,
}

/// Bring eight chains back to the length of their links. The first point stays. All links of a chain are solved together,
/// so the upper ones feel the weight of everything below them at once, however long the chain is.
#[inline]
pub(crate) fn taut(at: &mut [Wide3], length: &[Wide], rope: &mut Rope) {
    let links = at.len() - 1;
    let zero = Wide::all(0.0);
    rope.way.resize(links, Wide3::default());
    rope.ratio.resize(links, zero);
    rope.pull.resize(links, zero);
    // The first link has one loose end and the others two.
    for i in 0..links {
        let way = at[i + 1] - at[i];
        let long = way.length();
        let way = way * Wide::all(1.0).over(long);
        rope.way[i] = way;
        let too_long = long - length[i];
        if i == 0 {
            rope.ratio[0] = Wide::all(1.0);
            rope.pull[0] = too_long;
            continue;
        }
        let beside = -rope.way[i - 1].dot(way);
        let above = beside.over(rope.ratio[i - 1]);
        rope.ratio[i] = Wide::all(2.0) - above * beside;
        rope.pull[i] = too_long - above * rope.pull[i - 1];
    }
    for i in (0..links).rev() {
        let mut pull = rope.pull[i];
        if i + 1 < links {
            pull = pull + rope.way[i].dot(rope.way[i + 1]) * rope.pull[i + 1];
        }
        rope.pull[i] = pull.over(rope.ratio[i]);
    }
    for i in 0..links {
        at[i + 1] -= rope.way[i] * rope.pull[i];
        if i > 0 {
            at[i] += rope.way[i] * rope.pull[i];
        }
    }
    // What is left after one round comes from the turn of a link within the step.
    for i in 0..links {
        let way = at[i + 1] - at[i];
        at[i + 1] = at[i] + way * length[i].over(way.length());
    }
}

/// A limb where it is now.
#[derive(Clone, Copy)]
struct Placed {
    from: Vec3,
    to: Vec3,
    side: Vec3,
}

impl Placed {
    fn new(limb: &Limb, joints: &[Affine3A], origin: Vec3) -> Self {
        let joint = &joints[limb.joint as usize];
        let at = |p: [f32; 3]| joint.transform_point3(p.into()) - origin;
        Self { from: at(limb.from), to: at(limb.to), side: joint.transform_vector3(limb.side.into()) }
    }

    fn lerp(self, to: Self, t: f32) -> Self {
        Self { from: self.from.lerp(to.from, t), to: self.to.lerp(to.to, t), side: self.side.lerp(to.side, t) }
    }

    fn shift(self, by: Vec3) -> Self {
        Self { from: self.from + by, to: self.to + by, side: self.side }
    }
}

/// The skin next to eight points: they have to stay on the side `out` points to. It is flat, because a point only slides a
/// few millimetres before the next look, and it goes along with the body until then.
#[derive(Clone, Copy)]
pub(crate) struct Wall {
    pub out: Wide3,
    pub at: Wide,
    /// How fast the skin itself moves there.
    pub speed: Wide3,
    /// Whether the place a point is pulled to lies on its own side of the limb: 1 on the same side, 0 across it. The bones
    /// can carry the fitted shape of a hem straight through a knee, and cloth that followed it would hook around the leg.
    pub trust: Wide,
}

impl Wall {
    /// Whether any of the eight has skin close to it.
    pub fn near(&self) -> bool {
        self.at.0.iter().any(|at| *at > Self::NONE.at.0[0])
    }

    pub const NONE: Self = Self {
        out: Wide3 { x: Wide([0.0; 8]), y: Wide([0.0; 8]), z: Wide([0.0; 8]) },
        at: Wide([-1e9; 8]),
        speed: Wide3 { x: Wide([0.0; 8]), y: Wide([0.0; 8]), z: Wide([0.0; 8]) },
        trust: Wide([1.0; 8]),
    };

    /// Go along with the body for a step.
    #[inline(always)]
    pub fn follow(&mut self, step: Wide) {
        self.at = self.at + self.speed.dot(self.out) * step;
    }

    /// How deep points are in the skin, and 0 outside it.
    #[inline(always)]
    pub fn deep(&self, at: Wide3) -> Wide {
        (self.at - at.dot(self.out)).max(Wide::all(0.0))
    }

    /// Pushes points out of the skin.
    #[inline(always)]
    pub fn push(&self, at: &mut Wide3) {
        *at += self.out * self.deep(*at);
    }

    /// What was pushed out of the skin does not bounce off it: it leaves no faster than the skin itself goes there.
    #[inline(always)]
    pub fn soften(&self, at: Wide3, speed: &mut Wide3) {
        let zero = Wide::all(0.0);
        let bounce = (speed.dot(self.out) - self.speed.dot(self.out).max(zero)).max(zero);
        *speed -= self.out * at.dot(self.out).below(self.at + Wide::all(0.001), bounce, zero);
    }

    /// What lies against the skin moves along with it, neither into it nor off it by itself.
    #[inline(always)]
    pub fn stop(&self, at: Wide3, speed: &mut Wide3) {
        let zero = Wide::all(0.0);
        let into = (self.speed.dot(self.out) - speed.dot(self.out)).max(zero);
        *speed += self.out * at.dot(self.out).below(self.at, into, zero);
        self.soften(at, speed);
    }

    /// Pushes them the share `give` of the way out, and takes away a share of what they slid along the skin since `was`.
    #[inline(always)]
    pub fn rub(&self, at: &mut Wide3, was: Wide3, give: Wide, friction: Wide, step: Wide) {
        let zero = Wide::all(0.0);
        let deep = self.deep(*at);
        *at += self.out * (deep * give);
        let slid = *at - was - self.speed * step;
        let slid = slid - self.out * slid.dot(self.out);
        *at -= slid * zero.below(deep, friction, zero);
    }
}

/// The parts of a body that push.
pub(crate) struct Body {
    limbs: Vec<Limb>,
    widest: Vec<f32>,
    was: Vec<Placed>,
    now: Vec<Placed>,
    placed: Vec<Placed>,
    speed: Vec<[Vec3; 2]>,
}

impl Body {
    pub fn new(limbs: &[Limb]) -> Self {
        let still = Placed { from: Vec3::ZERO, to: Vec3::ZERO, side: Vec3::ZERO };
        Self {
            limbs: limbs.to_vec(),
            widest: limbs.iter().map(|l| l.radius.iter().copied().fold(0.0, f32::max)).collect(),
            was: vec![still; limbs.len()],
            now: vec![still; limbs.len()],
            placed: vec![still; limbs.len()],
            speed: vec![[Vec3::ZERO; 2]; limbs.len()],
        }
    }

    /// The next picture. `cut` forgets where the body came from.
    pub fn pose(&mut self, joints: &[Affine3A], origin: Vec3, moved: Vec3, seconds: f32, cut: bool) {
        for i in 0..self.limbs.len() {
            let now = Placed::new(&self.limbs[i], joints, origin);
            self.was[i] = if cut { now } else { self.now[i].shift(moved) };
            self.now[i] = now;
            let per = if seconds > 0.0 { 1.0 / seconds } else { 0.0 };
            self.speed[i] = [(now.from - self.was[i].from) * per, (now.to - self.was[i].to) * per];
        }
    }

    /// Put the limbs where they are a share `t` into the picture.
    pub fn at(&mut self, t: f32) {
        for (placed, (was, now)) in self.placed.iter_mut().zip(self.was.iter().zip(&self.now)) {
            *placed = was.lerp(*now, t);
        }
    }

    /// The skin that eight points are deepest in or closest to, as far as it is within `sight`. They
    /// are pulled to `goal`.
    #[inline]
    pub fn wall(&self, p: Wide3, goal: Wide3, gap: Wide, sight: f32) -> Wall {
        let mut best = Wide::all(sight);
        let (mut out, mut speed, mut trust, mut whole) = (Wide3::default(), Wide3::default(), Wide::all(1.0), Wide::all(1e-9));
        for i in 0..self.limbs.len() {
            let (limb, at) = (&self.limbs[i], &self.placed[i]);
            let axis = at.to - at.from;
            let long = axis.length().max(1e-6);
            let axis = axis / long;
            let (from, along) = (Wide3::all(at.from), Wide3::all(axis));
            let q = p - from;
            let up = q.dot(along).max(Wide::all(0.0)).min(Wide::all(long));
            let away = q - along * up;
            let far = away.length();
            if (far - best.max(Wide::all(0.0))).smallest() > self.widest[i] + BLEND {
                continue;
            }
            let way = away * Wide::all(1.0).over(far);
            let clear = far - self.radius(limb, way, along, Wide3::all(at.side), up, long);
            let there = goal - from;
            let there = there - along * there.dot(along).max(Wide::all(0.0)).min(Wide::all(long));
            let same = (there.dot(way).over(there.length()) * Wide::all(2.0)).max(Wide::all(0.0)).min(Wide::all(1.0));
            trust = clear.below(best, same, trust);
            best = clear.min(best);
            // On a shoulder the chest, the collarbone and the arm lie in each other. Taking the closest one alone would push the
            // other way as soon as another came closer, so all that are close push together. This falls to an e-th for every
            // `BLEND`, or close to it.
            let near = (Wide::all(1.0) - clear * Wide::all(1.0 / (8.0 * BLEND))).max(Wide::all(0.0));
            let near = near * near;
            let near = near * near;
            let near = near * near;
            let share = up * Wide::all(1.0 / long);
            out += way * near;
            speed += Wide3::all(self.speed[i][0]).lerp(Wide3::all(self.speed[i][1]), share) * near;
            whole = whole + near;
        }
        let none = Wide::all(sight);
        let out = out * Wide::all(1.0).over(out.length());
        let at = best.below(none, p.dot(out) - best + gap, Wall::NONE.at);
        Wall { out, at, speed: speed * Wide::all(1.0).over(whole), trust }
    }

    /// The other way around of [`Limb::look`]: the measured distance in the direction `out`.
    #[inline(always)]
    fn radius(&self, limb: &Limb, out: Wide3, axis: Wide3, side: Wide3, up: Wide, long: f32) -> Wide {
        let one = Wide::all(1.0);
        let lean = out.dot(axis);
        let along = (Wide::all(limb.thick) * (one + lean) + up) * Wide::all((Limb::ALONG - 1) as f32 / (2.0 * limb.thick + long));
        let (x, y) = (out.dot(side), out.dot(axis.cross(side)));
        let size = x.max(-x) + y.max(-y) + Wide::all(1e-9);
        let turn = x.over(size);
        let around = y.below(Wide::all(0.0), Wide::all(3.0) + turn, one - turn) * Wide::all(Limb::AROUND as f32 / 4.0);
        Wide::of(|i| {
            let (a, b) = (along.0[i].clamp(0.0, (Limb::ALONG - 1) as f32 - 1e-3), around.0[i]);
            let (row, col) = (a as usize, b as usize);
            let (fa, fb) = (a - row as f32, b - col as f32);
            let at = |r: usize, c: usize| limb.radius[(r * Limb::AROUND + c % Limb::AROUND).min(Limb::AROUND * Limb::ALONG - 1)];
            let low = at(row, col) * (1.0 - fb) + at(row, col + 1) * fb;
            let high = at(row + 1, col) * (1.0 - fb) + at(row + 1, col + 1) * fb;
            low * (1.0 - fa) + high * fa
        })
    }

    /// The skin next to a point where the limbs were last put: which way it looks, and how far the point is outside it. Below
    /// zero is inside.
    pub fn skin(&self, p: Vec3) -> (Vec3, f32) {
        let wall = self.wall(Wide3::all(p), Wide3::all(p), Wide::all(0.0), 1e3);
        let out = wall.out.get(0);
        (out, p.dot(out) - wall.at.0[0])
    }
}

/// Something on a hook, such as a drop earring or a chain: links that are each as long as given, one below the other.
/// The first hangs from the hook.
pub struct Swing {
    links: Vec<Wide>,
    /// How fast the swing dies out, in 1/s.
    calm: f32,
    /// The hook and the lower end of each link. All eight lanes hold the same.
    at: Vec<Wide3>,
    old: Vec<Wide3>,
    speed: Vec<Wide3>,
    rope: Rope,
    turn: Option<Quat>,
}

impl Swing {
    /// A drop earring settles with a `calm` of 3.5.
    pub fn new(links: &[f32], calm: f32) -> Self {
        assert!(!links.is_empty() && links.iter().all(|l| *l > 0.0), "every link needs a length");
        let empty = vec![Wide3::default(); links.len() + 1];
        Self {
            links: links.iter().map(|l| Wide::all(*l)).collect(),
            calm,
            at: empty.clone(),
            old: empty.clone(),
            speed: empty,
            rope: Rope::default(),
            turn: None,
        }
    }

    /// Hang still from here. For a cut or a jump in time.
    pub fn settle(&mut self, hook: Vec3, turn: Quat, air: &Air) {
        let down = Wide3::all(air.gravity.normalize_or(Vec3::NEG_Z));
        self.at[0] = Wide3::all(hook);
        for (i, long) in self.links.iter().enumerate() {
            self.at[i + 1] = self.at[i] + down * *long;
        }
        self.speed.fill(Wide3::default());
        self.turn = Some(turn);
    }

    /// The hook goes to a new place within `seconds`. It turns the thing along, as an ear does with an earring.
    pub fn step(&mut self, hook: Vec3, turn: Quat, air: &Air, seconds: f32) {
        let (was, long) = (self.at[0].get(0), self.links.iter().map(|l| l.0[0]).sum::<f32>());
        // No head goes faster than this. That was a cut.
        if self.turn.is_none() || was.distance(hook) > long + 0.2 + 8.0 * seconds {
            return self.settle(hook, turn, air);
        }
        self.turn = Some(turn);
        let (count, step) = steps(seconds, STEP);
        if step <= 0.0 {
            return;
        }
        let (h, per, stay) = (Wide::all(step), Wide::all(1.0 / step), Wide::all((-self.calm * step).exp()));
        let (wind, fall) = (Wide3::all(air.wind), Wide3::all(air.gravity * step));
        for i in 1..=count {
            self.old.copy_from_slice(&self.at);
            self.at[0] = Wide3::all(was.lerp(hook, i as f32 / count as f32));
            for k in 1..self.at.len() {
                let speed = wind + (self.speed[k] + fall - wind) * stay;
                self.at[k] += speed * h;
            }
            taut(&mut self.at, &self.links, &mut self.rope);
            for k in 1..self.at.len() {
                self.speed[k] = (self.at[k] - self.old[k]) * per;
            }
        }
    }

    /// Everything is somewhere else from now on, such as higher on other shoes. That is no movement.
    pub fn shift(&mut self, by: Vec3) {
        self.at.iter_mut().for_each(|p| *p += Wide3::all(by));
    }

    /// The hook, and then the lower end of each link.
    pub fn points(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.at.iter().map(|p| p.get(0))
    }

    /// Where each link hangs from and how it is turned. At rest a link points down along -Z of the hook.
    pub fn places(&self) -> impl Iterator<Item = (Vec3, Quat)> + '_ {
        let turn = self.turn.unwrap_or_default();
        self.at.windows(2).map(move |link| {
            let down = (link[1].get(0) - link[0].get(0)).normalize_or(Vec3::NEG_Z);
            (link[0].get(0), Quat::from_rotation_arc(turn * Vec3::NEG_Z, down) * turn)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swung(pictures: f32) -> Vec<Vec3> {
        let mut swing = Swing::new(&[0.03], 3.5);
        let hook = |t: f32| Vec3::new(1.2 * t.min(0.5), 0.0, 1.6);
        swing.settle(hook(0.0), Quat::IDENTITY, &Air::default());
        let count = (1.5 * pictures) as usize;
        let mut seen = vec![];
        for i in 1..=count {
            let t = i as f32 / pictures;
            swing.step(hook(t), Quat::IDENTITY, &Air::default(), 1.0 / pictures);
            if i % (pictures as usize / 4) == 0 {
                seen.push(swing.points().last().unwrap() - hook(t));
            }
        }
        seen
    }

    #[test]
    fn an_earring_also_swings_at_5_pictures() {
        let mut swing = Swing::new(&[0.03], 3.5);
        swing.settle(Vec3::ZERO, Quat::IDENTITY, &Air::default());
        // Walking on, and standing still from then on.
        for i in 1..=4 {
            swing.step(Vec3::X * 0.24 * (i.min(3)) as f32, Quat::IDENTITY, &Air::default(), 0.2);
        }
        let low = swing.points().last().unwrap() - Vec3::X * 0.72;
        assert!(low.x.abs() > 0.003, "{low}");
    }

    #[test]
    fn an_earring_swings_the_same_at_20_and_at_144_pictures() {
        let (slow, fast) = (swung(20.0), swung(144.0));
        for (a, b) in slow.iter().zip(&fast) {
            assert!(a.distance(*b) < 0.003, "{a} and {b}");
        }
        assert!(fast.iter().any(|p| p.x.abs() > 0.003), "it swings when a head starts to walk");
        assert!(fast.last().unwrap().x.abs() < 0.005, "and comes to rest");
    }

    #[test]
    fn a_chain_keeps_its_length_and_comes_to_rest() {
        let mut chain = Swing::new(&[0.01; 12], 3.5);
        chain.settle(Vec3::Z, Quat::IDENTITY, &Air::default());
        for i in 0..1200 {
            let t = i as f32 / 60.0;
            let hook = Vec3::new((t * 9.0).sin() * 0.05 * f32::from(t < 10.0), 0.0, 1.0);
            chain.step(hook, Quat::IDENTITY, &Air::default(), 1.0 / 60.0);
            let points: Vec<Vec3> = chain.points().collect();
            assert!(points.windows(2).all(|link| (link[0].distance(link[1]) - 0.01).abs() < 1e-5));
        }
        let end = chain.points().last().unwrap();
        assert!(end.distance(Vec3::new(0.0, 0.0, 0.88)) < 1e-3, "{end}");
    }

    #[test]
    fn a_cut_leaves_an_earring_hanging_still() {
        let mut swing = Swing::new(&[0.03], 3.5);
        swing.step(Vec3::ZERO, Quat::IDENTITY, &Air::default(), 1.0 / 60.0);
        swing.step(Vec3::new(5.0, 0.0, 0.0), Quat::IDENTITY, &Air::default(), 1.0 / 60.0);
        assert_eq!(swing.points().last().unwrap(), Vec3::new(5.0, 0.0, -0.03));
    }
}
