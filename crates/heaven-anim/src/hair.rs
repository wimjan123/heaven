//! Hair. A few hundred strands are simulated as chains, and every drawn strand follows the three beside it.
//!
//! A hairstyle was grown the way it hangs, with its weight in it. So the shape a strand goes back to is the one that gravity
//! would pull into the hairstyle, which [`lift`] works out once. At rest nothing moves, and nothing sags. The strand goes back
//! to that shape as the head turns it. Where hair hangs down that is weak and its weight decides. Where it stands out from the
//! head it is as strong as it takes to stand there.
//!
//! What carries hair is mostly the hair below it, and that only pushes back. So when a head bends over, [`Hair::carried`] lets go
//! of what no longer rests on anything. A lift that turned along with the head would push the locks off the crown.
//!
//! Guides that were grown side by side stay side by side, so a lock stays a lock and a braid a braid.
//!
//! Along a strand goes a turn: how much the hair there has turned since it was grown. Each link turns it on by as little as
//! possible, so the curls of the drawn strands stay curls while the whole lock swings, without storing a twist.

use glam::{Affine3A, Mat4, Quat, Vec3, Vec4};
use heaven_asset::pack::{Guides, HairFeel};

use crate::swing::{Air, Body, Rope, Wall, Wide, Wide3, between, fade, steps, taut};

/// The strongest pull that still moves in small steps, in 1/s².
const STIFFEST: f32 = 60_000.0;
/// Hair stands up by itself this close to its root, in metres, and not at all from the second number on.
const STANDS: [f32; 2] = [0.15, 0.40];
/// Close to its root hair keeps its direction whichever way its weight pulls: all of it up to the first number and nothing from the
/// second on, in metres along the strand.
const ROOTS: [f32; 2] = [0.15, 0.28];
/// What is left of `HairFeel::shape` 30 centimetres from the root. Long hair keeps its waves there, but not its way. With less than
/// this the locks behind a shoulder tangle and fray when leaning over.
const LOOSE: f32 = 0.45;
/// How far a link there gives way under all that hangs from it, as a share of its length.
const GIVES: f32 = 0.12;
/// Guides that lie closer together than about this belong to one lock, in metres.
const LOCK: f32 = 0.04;
/// The share of the way back to its place in the lock that a point goes between two looks.
const HOLDS: f32 = 0.7;
/// How many of its closest neighbours hold it there.
const BESIDE: usize = 2;
/// Hair that lies this close over a shoulder or a back leans on it, in metres.
const LEANS: f32 = 0.03;
/// Steps between two looks at where the body is and what the neighbours do.
const LOOK: usize = 6;
/// Where hair that touches the skin lies, in metres from it.
const GAP: f32 = 0.005;
/// How close the skin has to be to count, in metres.
const SIGHT: f32 = 0.04;
/// Longest step in seconds. The links of a strand are solved together, so hair can take larger ones than cloth.
const STEP: f32 = 1.0 / 360.0;
/// Steps in a picture at 60 a second.
const PICTURE: usize = 6;
/// How long hair takes after a cut that nobody announced, in seconds.
const CUT: f32 = 0.7;

/// Where one point of a guide is and how the hair has turned there since it was grown, both in the world. A drawn point `p`
/// goes to `at + turn * (p - grown)`, with `grown` the same point in `Guides::points`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GuidePoint {
    pub at: [f32; 4],
    /// A quaternion, x y z w.
    pub turn: [f32; 4],
}

#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Turn {
    v: Wide3,
    w: Wide,
}

impl Turn {
    fn get(&self, i: usize) -> Quat {
        Quat::from_vec4(self.v.get(i).extend(self.w.0[i]))
    }

    #[inline(always)]
    fn apply(self, p: Wide3) -> Wide3 {
        let t = self.v.cross(p) * Wide::all(2.0);
        p + t * self.w + self.v.cross(t)
    }

    /// First `self`, and then the smallest turn that brings the direction `from` to `to`.
    #[inline(always)]
    fn on(self, from: Wide3, to: Wide3) -> Self {
        let (v, w) = (from.cross(to), Wide::all(1.0) + from.dot(to) + Wide::all(1e-6));
        let out = Self { v: self.v * w + v * self.w + v.cross(self.v), w: w * self.w - v.dot(self.v) };
        let size = Wide::all(1.0).over((out.v.dot(out.v) + out.w * out.w).sqrt());
        Self { v: out.v * size, w: out.w * size }
    }
}

struct Bone {
    joint: u16,
    share: f32,
}

pub struct Hair {
    feel: HairFeel,
    names: Vec<String>,
    each: usize,
    guides: usize,
    /// From the space of the hair to the bind pose.
    place: Affine3A,
    grown: Vec<Vec3>,
    /// The bones of root `i` are `bones[first[i]..first[i + 1]]`.
    bones: Vec<Bone>,
    first: Vec<u32>,
    near: Vec<[u16; 4]>,
    body: Body,
    /// Eight guides at a time, all points of the first eight first. Everything below lies like that. The link of a point is
    /// the one that ends there.
    links: Vec<Wide3>,
    length: Vec<Wide>,
    /// How much further than its own shape a link reaches for, against its weight.
    lift: Vec<Wide3>,
    /// How strongly it does, in 1/s².
    pull: Vec<Wide>,
    /// Which way the hair or the skin below pushes, as long as it counts by how much the weight pressed on it when it was grown.
    /// The weight in the space of the hair times this says how much of `lift` is there.
    rests: Vec<Wide3>,
    /// `lift` as it is in this pose.
    held: Vec<Wide3>,
    /// [`BESIDE`] for every point: how firmly it goes along with the same point of each neighbour, and where it lies from there.
    lock: Vec<(Wide, Wide3)>,
    gap: Vec<Wide>,
    /// Counts from here, in whole metres.
    origin: Vec3,
    at: Vec<Wide3>,
    old: Vec<Wide3>,
    speed: Vec<Wide3>,
    turn: Vec<Turn>,
    walls: Vec<Wall>,
    /// Where the head has the hair, stiffly: at the last picture and now.
    was: Vec<Wide3>,
    now: Vec<Wide3>,
    turn_was: Vec<Turn>,
    turn_now: Vec<Turn>,
    mean: Vec<Wide3>,
    rope: Rope,
    points: Vec<GuidePoint>,
    ready: bool,
}

fn discontinuity(distance: f32, seconds: f32, speed: f32) -> bool {
    distance > 0.2 + speed * seconds
}

#[test]
fn continuous_motion_is_independent_of_display_rate() {
    for fps in [15.0, 24.0, 30.0, 60.0, 120.0] {
        assert!(!discontinuity(18.0 / fps, 1.0 / fps, 26.0));
        assert!(discontinuity(4.0, 1.0 / fps, 26.0));
    }
    assert!(discontinuity(18.0 / 30.0, 1.0 / 30.0, 8.0));
}

impl Hair {
    /// Nothing for hair without guides or without a wearer. That goes along with the head stiffly.
    pub fn new(guides: &Guides, feel: HairFeel) -> Option<Self> {
        let count = guides.joints.len();
        if count == 0 || guides.each < 3 {
            return None;
        }
        let each = guides.each;
        let rows = count.div_ceil(8);
        let grown: Vec<Vec3> = guides.points.iter().map(|p| (*p).into()).collect();
        // The last eight are filled up with the last guide.
        let guide = |row: usize, lane: usize| (row * 8 + lane).min(count - 1);
        let wide = |value: &dyn Fn(usize, usize) -> f32| -> Vec<Wide> { (0..rows * each).map(|i| Wide::of(|k| value(guide(i / each, k), i % each))).collect() };
        let link = |g: usize, j: usize| if j == 0 { Vec3::ZERO } else { grown[g * each + j] - grown[g * each + j - 1] };
        let wide3 =
            |value: &dyn Fn(usize, usize) -> Vec3| -> Vec<Wide3> { (0..rows * each).map(|i| Wide3::of(|k| value(guide(i / each, k), i % each))).collect() };
        let place = Affine3A::from_mat4(Mat4::from_cols(guides.place[0].into(), guides.place[1].into(), guides.place[2].into(), Vec4::W).transpose());
        let down = place.inverse().transform_vector3(Air::default().gravity * feel.weight);
        let (mut bones, mut first) = (vec![], vec![0]);
        for (joints, weights) in guides.joints.iter().zip(&guides.weights) {
            bones.extend(joints.iter().zip(weights).filter(|(_, w)| **w > 0.0).map(|(j, w)| Bone { joint: *j, share: *w }));
            first.push(bones.len() as u32);
        }
        let mut body = Body::new(&guides.limbs);
        body.pose(&vec![Affine3A::IDENTITY; guides.bones.len()], Vec3::ZERO, Vec3::ZERO, 0.0, true);
        body.at(1.0);
        let back = place.inverse();
        let leans = |p: &Vec3| {
            let (out, clear) = body.skin(place.transform_point3(*p));
            back.transform_vector3(out) * (1.0 - (clear - GAP) / LEANS).clamp(0.0, 1.0)
        };
        let lifted: Vec<(Vec3, f32, Vec3)> =
            grown.chunks_exact(each).flat_map(|guide| lift(guide, &guide.iter().map(leans).collect::<Vec<_>>(), down, feel.shape)).collect();
        // Hair that was grown closer to the skin than usual may stay there.
        let gap = |g: usize, j: usize| guides.gap[g * each + j].min(body.skin(place.transform_point3(grown[g * each + j])).1);
        let empty = vec![Wide3::default(); rows * each];
        let beside = |g: usize, j: usize, n: usize| grown[g * each + j] - grown[usize::from(guides.near[g][n]) * each + j];
        let firm = |g: usize, j: usize, n: usize| {
            if usize::from(guides.near[g][n]) == g { 0.0 } else { (-(beside(g, j, n).length() / LOCK).powi(2)).exp() * HOLDS / BESIDE as f32 }
        };
        let lock = (0..rows * each * BESIDE)
            .map(|i| {
                let (row, j, n) = (i / BESIDE / each, i / BESIDE % each, i % BESIDE);
                (Wide::of(|k| firm(guide(row, k), j, n)), Wide3::of(|k| beside(guide(row, k), j, n)))
            })
            .collect();
        Some(Self {
            feel,
            names: guides.bones.clone(),
            each,
            guides: count,
            place,
            bones,
            first,
            near: guides.near.clone(),
            links: wide3(&link),
            length: wide(&|g, j| link(g, j).length()),
            lift: wide3(&|g, j| lifted[g * each + j].0),
            pull: wide(&|g, j| lifted[g * each + j].1),
            rests: wide3(&|g, j| lifted[g * each + j].2),
            held: empty.clone(),
            lock,
            gap: wide(&gap),
            body,
            grown,
            origin: Vec3::ZERO,
            at: empty.clone(),
            old: empty.clone(),
            speed: empty.clone(),
            turn: vec![Turn::default(); rows * each],
            walls: vec![Wall::NONE; rows * each],
            was: empty.clone(),
            now: empty.clone(),
            turn_was: vec![Turn::default(); rows],
            turn_now: vec![Turn::default(); rows],
            mean: empty,
            rope: Rope::default(),
            points: vec![GuidePoint::default(); count * each],
            ready: false,
        })
    }

    /// The bones it wants to hear about, in the order of `joints`.
    pub fn bones(&self) -> &[String] {
        &self.names
    }

    /// The next picture, `seconds` after the last one. `joints` bring the bind pose of each bone to the world.
    /// A head that suddenly is somewhere else was cut, and the hair settles there.
    pub fn step(&mut self, joints: &[Affine3A], air: &Air, seconds: f32) {
        self.go(joints, air, seconds, false, 8.0);
    }

    /// Step the hair with a custom maximum continuous root speed in metres per
    /// second, for fast-moving subjects such as people on a vehicle.
    pub fn step_moving(&mut self, joints: &[Affine3A], air: &Air, seconds: f32, speed: f32) {
        self.go(joints, air, seconds, false, speed);
    }

    /// The first picture after [`Hair::carry`]. It begins with the speed of the head, as hair that was there all the time.
    pub fn join(&mut self, joints: &[Affine3A], air: &Air, seconds: f32) {
        self.go(joints, air, seconds, true, 8.0);
    }

    /// The hair came to rest while the head went on, so it goes there as it hangs: without speed, and not as a movement.
    pub fn carry(&mut self, joints: &[Affine3A]) {
        if !self.ready {
            return;
        }
        self.pose(joints, 0.0, false);
        for i in 0..self.at.len() {
            self.at[i] = self.along(i);
        }
        self.speed.fill(Wide3::default());
        self.pose(joints, 0.0, true);
    }

    /// Everything is somewhere else from now on, such as higher on other shoes. That is no movement either.
    pub fn shift(&mut self, by: Vec3) {
        self.origin += by;
    }

    /// Where a point would be if its strand had gone from the last pose to this one as stiffly as its root.
    fn along(&self, i: usize) -> Wide3 {
        let (row, first) = (i / self.each, i / self.each * self.each);
        let was = self.turn_was[row];
        let back = Turn { v: was.v * Wide::all(-1.0), w: was.w };
        self.now[first] + self.turn_now[row].apply(back.apply(self.at[i] - self.was[first]))
    }

    fn go(&mut self, joints: &[Affine3A], air: &Air, seconds: f32, joins: bool, speed: f32) {
        if !self.ready || discontinuity(self.pose(joints, seconds, false), seconds, speed) {
            return self.settle(joints, air, CUT);
        }
        if joins && seconds > 0.0 {
            for i in 0..self.at.len() {
                self.speed[i] = (self.along(i) - self.at[i]) * Wide::all(1.0 / seconds);
            }
        }
        let (count, step) = steps(seconds, STEP);
        if step > 0.0 {
            self.run(air, count, step);
        }
        self.show();
    }

    /// Hang still in this pose, as if it stood like this for `seconds`. For a cut or a jump in time. The body first stands as
    /// the hair was grown on it, so a head that hangs over ends with the hair on the right side of the shoulders. One second
    /// is enough for somebody who stands or sits, and two for somebody who bends over.
    pub fn settle(&mut self, joints: &[Affine3A], air: &Air, seconds: f32) {
        let trunk = joints[0];
        let count = ((seconds / STEP / PICTURE as f32).ceil() as usize).max(3);
        let moving = count / 3;
        let mut lively = vec![Wide::all(0.0); self.turn_now.len()];
        self.pose(&vec![trunk; joints.len()], 0.0, true);
        self.at.copy_from_slice(&self.now);
        self.speed.fill(Wide3::default());
        self.ready = true;
        for i in 1..=count {
            if i <= moving {
                let t = i as f32 / moving as f32;
                let on_the_way: Vec<Affine3A> = joints.iter().map(|joint| between(&trunk, joint, t)).collect();
                self.pose(&on_the_way, PICTURE as f32 * STEP, false);
            } else if i == moving + 1 {
                self.pose(joints, 0.0, true);
                self.speed.fill(Wide3::default());
            }
            self.run(air, PICTURE, STEP);
            if i > moving {
                self.rest(&mut lively);
            }
        }
        self.show();
    }

    /// All points of guide 0 first, in the order of `Guides::points`.
    pub fn points(&self) -> &[GuidePoint] {
        &self.points
    }

    /// Bring the roots to the pose and return the largest root displacement.
    fn pose(&mut self, joints: &[Affine3A], seconds: f32, cut: bool) -> f32 {
        assert_eq!(joints.len(), self.names.len(), "one matrix for each of the bones of the hair");
        std::mem::swap(&mut self.was, &mut self.now);
        std::mem::swap(&mut self.turn_was, &mut self.turn_now);
        let origin = joints[0].transform_point3(self.place.transform_point3(self.grown[0])).round();
        let moved = self.origin - origin;
        self.origin = origin;
        let mut far = 0.0f32;
        for g in 0..self.near.len().next_multiple_of(8) {
            let guide = g.min(self.guides - 1);
            let mut whole = Affine3A::ZERO;
            for bone in &self.bones[self.first[guide] as usize..self.first[guide + 1] as usize] {
                let joint = &joints[bone.joint as usize];
                whole.matrix3 += joint.matrix3 * bone.share;
                whole.translation += joint.translation * bone.share;
            }
            whole *= self.place;
            let turn = Quat::from_mat3a(&whole.matrix3).normalize();
            self.turn_now[g / 8].v.set(g % 8, turn.xyz());
            self.turn_now[g / 8].w.0[g % 8] = turn.w;
            let root = whole.transform_point3(self.grown[guide * self.each]) - origin;
            for j in 0..self.each {
                let at = root + turn * (self.grown[guide * self.each + j] - self.grown[guide * self.each]);
                self.now[g / 8 * self.each + j].set(g % 8, at);
            }
            far = far.max(root.distance(self.was[g / 8 * self.each].get(g % 8) + moved));
        }
        if cut {
            self.was.copy_from_slice(&self.now);
            self.turn_was.copy_from_slice(&self.turn_now);
        } else {
            for v in [&mut self.was, &mut self.at] {
                v.iter_mut().for_each(|p| *p += Wide3::all(moved));
            }
        }
        self.body.pose(joints, origin, moved, seconds, cut);
        if cut { 0.0 } else { far }
    }

    /// Stop every strand that is past the lowest point of its swing. Long hair is a slow pendulum, and this is the quickest way
    /// to where it hangs still. `lively` is how fast each one went before.
    fn rest(&mut self, lively: &mut [Wide]) {
        for (speed, was) in self.speed.chunks_exact_mut(self.each).zip(lively) {
            let now = speed.iter().fold(Wide::all(0.0), |sum, v| sum + v.dot(*v));
            let go = now.below(*was, Wide::all(0.0), Wide::all(1.0));
            speed.iter_mut().for_each(|v| *v = *v * go);
            *was = now * go;
        }
    }

    fn run(&mut self, air: &Air, count: usize, step: f32) {
        let feel = self.feel;
        let one = Wide::all(1.0);
        let (h, per) = (Wide::all(step), Wide::all(1.0 / step));
        let (drag, calm) = (Wide::all(fade(feel.drag, step)), Wide::all(fade(feel.calm, step)));
        let cling = Wide::all(fade(feel.cling, step * LOOK as f32));
        let friction = Wide::all(feel.friction);
        let (wind, fall) = (Wide3::all(air.wind), Wide3::all(air.gravity * feel.weight * step));
        self.carried(air);
        self.turn.iter_mut().step_by(self.each).zip(&self.turn_was).for_each(|(turn, was)| *turn = *was);
        for i in 1..=count {
            let t = Wide::all(i as f32 / count as f32);
            if (i - 1) % LOOK == 0 {
                self.body.at((i - 1) as f32 / count as f32);
                for ((walls, at), gap) in self.walls.chunks_exact_mut(self.each).zip(self.at.chunks_exact(self.each)).zip(self.gap.chunks_exact(self.each)) {
                    // The first two points of a strand go with the head.
                    for j in 2..at.len() {
                        walls[j] = self.body.wall(at[j], at[j], gap[j], SIGHT);
                    }
                }
                self.gather_speed(cling);
                self.stay_together(1.0 / (step * LOOK as f32));
            }
            for (row, (at, (speed, old))) in
                self.at.chunks_exact_mut(self.each).zip(self.speed.chunks_exact_mut(self.each).zip(self.old.chunks_exact_mut(self.each))).enumerate()
            {
                let first = row * self.each;
                let here = first..first + self.each;
                let (was, now) = (&self.was[here.clone()], &self.now[here.clone()]);
                let (links, lift, pull, length) = (&self.links[here.clone()], &self.held[here.clone()], &self.pull[here.clone()], &self.length[here.clone()]);
                let walls = &mut self.walls[here];
                old.copy_from_slice(at);
                // The turn of the scalp, straight between two pictures.
                let (a, b) = (self.turn_was[row], self.turn_now[row]);
                let same = (a.v.dot(b.v) + a.w * b.w).below(Wide::all(0.0), -one, one);
                let mixed = Turn { v: a.v * same + (b.v - a.v * same) * t, w: a.w * same + (b.w - a.w * same) * t };
                let size = one.over((mixed.v.dot(mixed.v) + mixed.w * mixed.w).sqrt());
                let head = Turn { v: mixed.v * size, w: mixed.w * size };
                self.turn[first] = head;
                // What each link reaches for pulls its end there, and its beginning back.
                let mut back = Wide3::default();
                for j in (2..at.len()).rev() {
                    let reach = head.apply(links[j] + lift[j]) - (old[j] - old[j - 1]);
                    let force = reach * (pull[j] * h);
                    let stiff = (now[j] - was[j]) * per * Wide::all(1.0 / count as f32);
                    let mut v = speed[j] + fall + force - back;
                    back = force;
                    v += (wind - v) * drag;
                    v += (stiff - v) * calm;
                    at[j] = old[j] + v * h;
                }
                at[0] = was[0].lerp(now[0], t);
                at[1] = at[0] + head.apply(links[1]);
                for j in 2..at.len() {
                    walls[j].follow(h);
                    walls[j].rub(&mut at[j], old[j], one, friction, h);
                }
                taut(&mut at[1..], &length[2..], &mut self.rope);
                for j in 2..at.len() {
                    // Out of the skin, but never further than the link is long. That puts the hair in its place without giving
                    // it a push. Otherwise the tip would crack like a whip.
                    speed[j] = (at[j] - old[j]) * per;
                    walls[j].stop(at[j], &mut speed[j]);
                    walls[j].push(&mut at[j]);
                    let way = at[j] - at[j - 1];
                    at[j] = at[j - 1] + way * length[j].over(way.length());
                }
            }
        }
    }

    /// Hair that lies together moves together.
    fn gather_speed(&mut self, share: Wide) {
        self.mean.copy_from_slice(&self.speed);
        let all: &[f32] = bytemuck::cast_slice(&self.mean);
        for row in 0..self.at.len() / self.each {
            let near: [[usize; 8]; 4] = std::array::from_fn(|n| self.beside::<Wide3>(row, n));
            for j in 2..self.each {
                let sum = near.iter().fold(Wide3::default(), |sum, near| sum + theirs(all, near, j));
                let i = row * self.each + j;
                self.speed[i] = self.mean[i].lerp(sum * Wide::all(0.25), share);
            }
        }
    }

    /// Where the numbers of neighbour `n` of each of the eight begin, in a list of `T`.
    fn beside<T>(&self, row: usize, n: usize) -> [usize; 8] {
        std::array::from_fn(|k| {
            let near = usize::from(self.near[(row * 8 + k).min(self.guides - 1)][n]);
            near / 8 * self.each * (size_of::<T>() / 4) + near % 8
        })
    }

    /// How much of what carried each link still does so, now that its weight pulls another way.
    fn carried(&mut self, air: &Air) {
        let down = Wide3::all(air.gravity * self.feel.weight);
        for (row, turn) in self.turn_now.iter().enumerate() {
            let here = Turn { v: turn.v * Wide::all(-1.0), w: turn.w }.apply(down);
            for i in row * self.each..(row + 1) * self.each {
                self.held[i] = self.lift[i] * here.dot(self.rests[i]).max(Wide::all(0.0)).min(Wide::all(1.0));
            }
        }
    }

    /// Bring every point back to where it lies in its lock, seen from its neighbours. `per` is one over the time until the next look.
    fn stay_together(&mut self, per: f32) {
        self.twist();
        // The turn takes four numbers for each lane where a place takes three.
        let turns: &[f32] = bytemuck::cast_slice(&self.turn);
        let all: &[f32] = bytemuck::cast_slice(&self.at);
        for row in 0..self.at.len() / self.each {
            let near: [[usize; 8]; BESIDE] = std::array::from_fn(|n| self.beside::<Wide3>(row, n));
            let turned: [[usize; 8]; BESIDE] = std::array::from_fn(|n| self.beside::<Turn>(row, n));
            for j in 2..self.each {
                let i = row * self.each + j;
                let mut sum = Wide3::default();
                for ((near, turned), (firm, beside)) in near.iter().zip(&turned).zip(&self.lock[i * BESIDE..(i + 1) * BESIDE]) {
                    if firm.0.iter().all(|it| *it < 1e-3) {
                        continue;
                    }
                    let mut turn = Turn::default();
                    for (k, at) in turned.iter().enumerate() {
                        let it = &turns[at + j * (size_of::<Turn>() / 4)..][..25];
                        (turn.v.x.0[k], turn.v.y.0[k], turn.v.z.0[k], turn.w.0[k]) = (it[0], it[8], it[16], it[24]);
                    }
                    sum += (theirs(all, near, j) + turn.apply(*beside) - self.at[i]) * *firm;
                }
                self.speed[i] += sum * Wide::all(per);
            }
        }
    }

    /// How the hair has turned at every point.
    fn twist(&mut self) {
        for first in (0..self.at.len()).step_by(self.each) {
            // The first link always looks the way it was grown.
            self.turn[first + 1] = self.turn[first];
            for i in first + 2..first + self.each {
                let (from, to) = (self.turn[i - 1].apply(self.links[i]), self.at[i] - self.at[i - 1]);
                self.turn[i] = self.turn[i - 1].on(from * Wide::all(1.0).over(self.length[i]), to * Wide::all(1.0).over(to.length()));
            }
        }
    }

    fn show(&mut self) {
        self.twist();
        for (i, point) in self.points.iter_mut().enumerate() {
            let (guide, j) = (i / self.each, i % self.each);
            let k = guide / 8 * self.each + j;
            // A point lies between two links and turns with both.
            let next = self.turn[if j + 1 < self.each { k + 1 } else { k }].get(guide % 8);
            let turn = self.turn[k].get(guide % 8).lerp(next, 0.5);
            *point = GuidePoint { at: (self.at[k].get(guide % 8) + self.origin).extend(0.0).into(), turn: turn.into() };
        }
    }
}

/// Point `j` of the guides that begin at `near` in `all`, one of each for every lane. Number by number, because the eight of a row
/// each have their neighbours elsewhere.
#[inline(always)]
fn theirs(all: &[f32], near: &[usize; 8], j: usize) -> Wide3 {
    const SIZE: usize = size_of::<Wide3>() / 4;
    let mut out = Wide3::default();
    for (k, at) in near.iter().enumerate() {
        let it = &all[at + j * SIZE..][..17];
        (out.x.0[k], out.y.0[k], out.z.0[k]) = (it[0], it[8], it[16]);
    }
    out
}

/// What the end of each link has to reach beyond its own shape so that its weight pulls it exactly into that shape, how strongly
/// it does, and what that rests on (see `Hair::rests`). `leans` is which way the skin next to each point pushes, up to 1 long for
/// hair that lies on it. From the tip up, each link carries what hangs below it. The part along the link hangs from the thread,
/// and the part across it has to come from the bend.
fn lift(points: &[Vec3], leans: &[Vec3], down: Vec3, shape: f32) -> Vec<(Vec3, f32, Vec3)> {
    let mut out = vec![(Vec3::ZERO, 0.0, Vec3::ZERO); points.len()];
    let mut load = Vec3::ZERO;
    let mut far = vec![0.0; points.len()];
    (1..points.len()).for_each(|j| far[j] = far[j - 1] + points[j].distance(points[j - 1]));
    let fades = |far: f32, [from, to]: [f32; 2]| (1.0 - (far - from) / (to - from)).clamp(0.0, 1.0);
    for j in (1..points.len()).rev() {
        let link = points[j] - points[j - 1];
        let way = link.normalize_or(Vec3::NEG_Z);
        // The skin only pushes, so it carries the part of the weight that presses the hair against it.
        load += down + leans[j] * (-down.dot(leans[j])).max(0.0);
        let across = load.reject_from_normalized(way);
        // Loose at the tip. Where hair stands out from the head it is as stiff as it takes to stand there.
        let along = j as f32 / (points.len() - 1) as f32;
        let long = link.length().max(1e-6);
        let stands = fades(far[j], STANDS) * across.length() / (0.5 * long);
        let whole = down.length() * (points.len() - j) as f32;
        let roots = fades(far[j], ROOTS) * whole / (GIVES * long);
        let loose = LOOSE + (1.0 - LOOSE) * fades(far[j], [ROOTS[0], 0.3]);
        let pull = (shape * loose * (1.0 - along * 2.0 / 3.0)).max(stands).max(roots).min(STIFFEST);
        // Where the bend is too weak for that, the hair leans on something or hangs a little straighter than it was grown.
        let lift = -across.clamp_length_max(pull * link.length()) / pull;
        let way = lift.normalize_or_zero();
        out[j] = (lift, pull, way / down.dot(way).min(-1e-3 * down.length()));
        // The bend pushes back on the point above, so that one feels the whole load.
    }
    out
}

/// Where a drawn point goes, given the points of a guide beside it. The card does the same. `along` goes from 0 at the root to
/// 1 at the tip.
pub fn carry(points: &[GuidePoint], grown: &[[f32; 3]], along: f32, p: Vec3) -> Vec3 {
    let at = along * (points.len() - 1) as f32;
    let low = (at as usize).min(points.len() - 2);
    let t = at - low as f32;
    let (a, b) = (points[low], points[low + 1]);
    let turn = Quat::from_array(a.turn).lerp(Quat::from_array(b.turn), t);
    let place = Vec4::from(a.at).lerp(b.at.into(), t).truncate();
    place + turn * (p - Vec3::from(grown[low]).lerp(grown[low + 1].into(), t))
}
