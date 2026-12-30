//! Skirts and coats. A coarse cage of points moves through many small steps, each with one round over the constraints, and
//! carries the drawn cloth along.
//!
//! The fitted shape on the bones is what an outfit was tested and approved in. It already hangs under its own weight, so
//! gravity only counts as far as it turned against the body. Threads never give way: when the bones pull the fitted shape
//! apart, such as at the hem of a coat in a long stride, the cloth leaves that shape instead of stretching.

use glam::{Affine3A, Mat3, Quat, Vec3, Vec3A};
use heaven_asset::pack::{self, Link, Tie};

use crate::swing::{Air, Body, STEP, Wall, Wide, Wide3, between, fade, steps};

/// Steps between two looks at where the body is.
const LOOK: usize = 4;
/// Steps in a picture at 60 a second.
const PICTURE: usize = 8;
/// How close the body has to be to count, in metres. A leg moves less between two looks.
const SIGHT: f32 = 0.06;
/// How fast the cloth comes back within its reach and its thickness, in 1/s. The bones often ask for more cloth around the
/// legs than there is. Then a thread and the skin win, and everything else yields.
const YIELD: f32 = 20.0;
/// The part of the reach, from the fixed points down, in which threads stretch as the fitted shape does. The bones pull the
/// fixed points themselves apart there, as hips do with a waistband.
pub const HIPS: f32 = 0.3;
/// How far the bones may stretch a thread before the fitted shape counts for less there, and when it counts for nothing.
const TORN: [f32; 2] = [1.15, 1.6];
/// What is left of a layer of cloth that is pressed against the skin, in metres.
const THIN: f32 = 0.004;
/// Rounds over the threads and the skin in each step. With three, a pull at the hem reaches the waist in the same picture.
const ROUNDS: usize = 3;
const MOST_ROUNDS: usize = 24;
/// Each round pulls a thread this much further than asked, because the next one gives part of it back.
const EAGER: f32 = 1.5;
/// After this many the skin gives way to the threads.
const PINCHED: usize = 12;
/// The radius of the thinnest thing that has to stay inside.
const ANKLE: f32 = 0.035;
/// How long the cloth takes after a cut that nobody announced.
const CUT: f32 = 0.5;

/// What a point of the cage does to the drawn cloth: turn it around `from` and bring it to `to`. In the world, and ready
/// for the card.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Shift {
    pub from: [f32; 4],
    pub to: [f32; 4],
    pub turn: [f32; 4],
}

/// Eight links that share no point.
struct Batch {
    a: [u32; 8],
    b: [u32; 8],
    length: Wide,
    /// How much of the stretch of the fitted shape it takes over.
    follow: Wide,
    /// The length it has to be in this picture.
    now: Wide,
    /// 1 for a loose end, 0 for one that follows the bones.
    free_a: Wide,
    free_b: Wide,
}

/// Eight threads with the skin next to their middle.
struct Span {
    batch: Batch,
    gap: Wide,
    wall: Wall,
}

#[derive(Clone, Copy)]
enum When {
    Always,
    TooLong,
    TooShort,
}

/// Eight neighbours of the cage.
struct Eight {
    free: Wide,
    reach: Wide,
    backstop: [Wide; 2],
    gap: Wide,
    /// The same when it is pressed flat.
    pressed: Wide,
}

struct Bone {
    joint: u16,
    share: f32,
}

pub struct Cloth {
    pack: pack::Cloth,
    /// The bones of point `i` are `bones[first[i]..first[i + 1]]`.
    bones: Vec<Bone>,
    first: Vec<u32>,
    /// Two neighbours on both sides of each point, to see how it turned.
    beside: Vec<[u32; 2]>,
    eights: Vec<Eight>,
    threads: Vec<Batch>,
    folds: Vec<Batch>,
    tethers: Vec<Batch>,
    layers: Vec<Batch>,
    /// Threads around the body that are long enough for an ankle to slip between their ends, with the skin next to their
    /// middle.
    spans: Vec<Span>,
    body: Body,
    /// Everything below counts from here, in whole metres, so a person far from the middle of the world moves as smoothly.
    origin: Vec3,
    at: Vec<Wide3>,
    speed: Vec<Wide3>,
    /// The fitted shape on the bones, a picture ago and now, the way its outside looks, and the pull of gravity it still feels.
    was: Vec<Wide3>,
    now: Vec<Wide3>,
    out_was: Vec<Wide3>,
    out_now: Vec<Wide3>,
    weight: Vec<Wide3>,
    /// How the hips are turned, and how much further that is than in the last pose.
    hips: Quat,
    turned: Quat,
    /// How much the fitted shape says about each point: 1 where it is whole, 0 where the bones tear it apart.
    sure: Vec<Wide>,
    walls: Vec<Wall>,
    old: Vec<Wide3>,
    points: Vec<Vec3>,
    normals: Vec<Vec3>,
    shifts: Vec<Shift>,
    ready: bool,
}

impl Cloth {
    pub fn new(mut pack: pack::Cloth) -> Self {
        let count = pack.points.len();
        // The limbs are measured in steps of a few centimetres. Where that makes them thicker than the skin really is, the
        // approved fit would be pushed away.
        // The legs are inside the garment. A passing hand is outside it. A hard wall
        // around the hand would scoop up the front and wrap the hem around her fingers.
        let mut body = Body::new(&pack.limbs);
        body.pose(&vec![Affine3A::IDENTITY; pack.bones.len()], Vec3::ZERO, Vec3::ZERO, 0.0, true);
        body.at(1.0);
        for ((gap, p), reach) in pack.gap.iter_mut().zip(&pack.points).zip(&pack.reach) {
            if !pack.yields {
                *gap = gap.min(body.skin((*p).into()).1);
            }
            // The smoothed cage can be inside the trousers at rest. Carrying that negative
            // clearance into a stride lets the knee through. Leave room for both fabrics.
            if pack.coat_front.is_some() {
                *gap = gap.max((reach * 0.08).min(0.014));
            }
        }
        // The last two rows of eight belong to nobody. Batches that are not full tie them to each other.
        let eights = count.div_ceil(8) + 2;
        let spare = (eights - 2) * 8;
        let free = |i: u32| f32::from((i as usize) < count && pack.reach[i as usize] > 0.0);
        let slot = |i: usize| (i / 8 * 24 + i % 8) as u32;
        let most = pack.reach.iter().copied().fold(0.0, f32::max);
        let follow = |link: &Link| {
            let reach = link.ends.map(|i| pack.reach[i as usize]).into_iter().fold(most, f32::min);
            (1.0 - reach / (HIPS * most).max(1e-9)).max(0.0)
        };
        let batches = |links: &[Link]| -> Vec<Batch> {
            apart(links)
                .iter()
                .map(|links| {
                    let end = |k: usize, e: usize| links.get(k).map_or((spare + e * 8 + k) as u32, |l| l.ends[e]);
                    Batch {
                        a: std::array::from_fn(|k| slot(end(k, 0) as usize)),
                        b: std::array::from_fn(|k| slot(end(k, 1) as usize)),
                        length: Wide::of(|k| links.get(k).map_or(1.0, |l| l.length)),
                        follow: Wide::of(|k| links.get(k).map_or(0.0, follow)),
                        now: Wide::of(|k| links.get(k).map_or(1.0, |l| l.length)),
                        free_a: Wide::of(|k| free(end(k, 0))),
                        free_b: Wide::of(|k| free(end(k, 1))),
                    }
                })
                .collect()
        };
        let value = |of: &dyn Fn(usize) -> f32, e: usize| Wide::of(|k| if e * 8 + k < count { of(e * 8 + k) } else { 0.0 });
        let (mut bones, mut first) = (vec![], vec![0]);
        for (joints, weights) in pack.joints.iter().zip(&pack.weights) {
            bones.extend(joints.iter().zip(weights).filter(|(_, w)| **w > 0.0).map(|(j, w)| Bone { joint: *j, share: *w }));
            first.push(bones.len() as u32);
        }
        let across = |t: &Link| (pack.points[t.ends[0] as usize][2] - pack.points[t.ends[1] as usize][2]).abs() < t.length * 0.5;
        let long: Vec<Link> = pack.threads.iter().copied().filter(|t| t.length > ANKLE && across(t)).collect();
        let middle = |t: &Link| (Vec3::from(pack.points[t.ends[0] as usize]) + Vec3::from(pack.points[t.ends[1] as usize])) / 2.0;
        let spans = apart(&long)
            .iter()
            .zip(batches(&long))
            .map(|(links, batch)| Span {
                batch,
                gap: Wide::of(|k| links.get(k).map_or(0.0, |t| if pack.yields { THIN } else { body.skin(middle(t)).1.min(THIN) })),
                wall: Wall::NONE,
            })
            .collect();
        let pressed = pressed(&pack);
        let mut spares = vec![Wide3::default(); eights];
        for k in 0..8 {
            spares[eights - 1].set(k, Vec3::X);
        }
        Self {
            beside: beside(&pack),
            eights: (0..eights)
                .map(|e| Eight {
                    free: value(&|i| free(i as u32), e),
                    reach: value(&|i| pack.reach[i], e),
                    backstop: [value(&|i| pack.backstop[i][0], e), value(&|i| pack.backstop[i][1], e)],
                    gap: value(&|i| pack.gap[i], e),
                    pressed: value(&|i| pressed[i], e),
                })
                .collect(),
            threads: batches(&pack.threads),
            folds: batches(&pack.folds),
            tethers: batches(&pack.tethers),
            layers: batches(&pack.layers),
            spans,
            body,
            bones,
            first,
            origin: Vec3::ZERO,
            at: spares.clone(),
            speed: vec![Wide3::default(); eights],
            was: spares.clone(),
            now: spares.clone(),
            out_was: vec![Wide3::default(); eights],
            out_now: vec![Wide3::default(); eights],
            weight: vec![Wide3::default(); eights],
            hips: Quat::IDENTITY,
            turned: Quat::IDENTITY,
            sure: vec![Wide::all(1.0); eights],
            walls: vec![Wall::NONE; eights],
            old: spares,
            points: vec![Vec3::ZERO; count],
            normals: vec![Vec3::Z; count],
            shifts: vec![Shift::default(); count],
            ready: false,
            pack,
        }
    }

    /// The bones it wants to hear about, in the order of `joints`.
    pub fn bones(&self) -> &[String] {
        &self.pack.bones
    }

    /// The next picture, `seconds` after the last one. `joints` bring the bind pose of each bone to the world.
    /// A body that suddenly stands somewhere else was cut, and the cloth settles there.
    pub fn step(&mut self, joints: &[Affine3A], air: &Air, seconds: f32) {
        self.go(joints, air, seconds, false);
    }

    /// The first picture after [`Cloth::carry`]. It begins with the speed of the body, as cloth that was there all the time.
    pub fn join(&mut self, joints: &[Affine3A], air: &Air, seconds: f32) {
        self.go(joints, air, seconds, true);
    }

    /// The cloth came to rest while the body went on, so it goes there as it hangs: without speed, and not as a movement.
    pub fn carry(&mut self, joints: &[Affine3A], air: &Air) {
        if !self.ready {
            return;
        }
        self.pose(joints, air, 0.0, false);
        for e in 0..self.at.len() - 2 {
            self.at[e] = self.along(e);
        }
        self.speed.fill(Wide3::default());
        self.pose(joints, air, 0.0, true);
    }

    /// Everything is somewhere else from now on, such as higher on other shoes. That is no movement either.
    pub fn shift(&mut self, by: Vec3) {
        self.origin += by;
    }

    /// Where eight points would be if they had gone along with the fitted shape from the last pose to this one. What hangs beside
    /// that shape turns with the hips.
    fn along(&self, e: usize) -> Wide3 {
        let off = self.at[e] - self.was[e];
        self.now[e] + Wide3::of(|k| self.turned * off.get(k))
    }

    fn go(&mut self, joints: &[Affine3A], air: &Air, seconds: f32, joins: bool) {
        if !self.ready || self.pose(joints, air, seconds, false) {
            return self.settle(joints, air, CUT);
        }
        if joins && seconds > 0.0 {
            for e in 0..self.at.len() - 2 {
                self.speed[e] = (self.along(e) - self.at[e]) * Wide::all(1.0 / seconds);
            }
        }
        let (count, step) = steps(seconds, STEP);
        if step > 0.0 {
            self.run(air, count, step, 0.0, false);
        }
        self.show();
    }

    /// Hang still in this pose, as if it stood like this for `seconds`. For a cut or a jump in time.
    ///
    /// The body first stands as it was fitted and then takes on the pose, in a third of that time. In a stride the bones carry
    /// the fitted shape through the legs, and cloth that started there would stay hooked. One second is enough for any pose.
    pub fn settle(&mut self, joints: &[Affine3A], air: &Air, seconds: f32) {
        let hips = self.hips_of(joints);
        let count = ((seconds / STEP / PICTURE as f32).ceil() as usize).max(3);
        let moving = count / 3;
        // Exactly so much that the cloth reaches its place without swinging past it.
        let calmer = 2.0 * self.pack.feel.pull.sqrt();
        self.pose(&vec![hips; joints.len()], air, 0.0, true);
        self.at.copy_from_slice(&self.now);
        self.speed.fill(Wide3::default());
        self.ready = true;
        for i in 1..=count {
            if i <= moving {
                let t = i as f32 / moving as f32;
                let on_the_way: Vec<Affine3A> = joints.iter().map(|joint| between(&hips, joint, t)).collect();
                self.pose(&on_the_way, air, PICTURE as f32 * STEP, false);
            } else if i == moving + 1 {
                self.pose(joints, air, 0.0, true);
                self.speed.fill(Wide3::default());
            }
            self.run(air, PICTURE, STEP, if i + 2 < count { calmer } else { 0.0 }, i > moving);
        }
        self.show();
    }

    /// The points of the cage in the world, in the order of the pack.
    pub fn points(&self) -> &[Vec3] {
        &self.points
    }

    pub fn normals(&self) -> &[Vec3] {
        &self.normals
    }

    /// What the drawn cloth needs, one for each point of the cage. [`carry`] is what the card does with it.
    pub fn shifts(&self) -> &[Shift] {
        &self.shifts
    }

    pub fn pack(&self) -> &pack::Cloth {
        &self.pack
    }

    fn hips_of(&self, joints: &[Affine3A]) -> Affine3A {
        joints[self.pack.limbs.first().map_or(0, |hips| hips.joint as usize)]
    }

    /// Bring the fitted shape to the pose. True when it is so far away that this has to be a cut.
    fn pose(&mut self, joints: &[Affine3A], air: &Air, seconds: f32, cut: bool) -> bool {
        assert_eq!(joints.len(), self.pack.bones.len(), "one matrix for each of the bones of the pack");
        std::mem::swap(&mut self.was, &mut self.now);
        std::mem::swap(&mut self.out_was, &mut self.out_now);
        let origin = (joints[self.bones[0].joint as usize].transform_point3(self.pack.points[0].into())).round();
        let moved = self.origin - origin;
        self.origin = origin;
        let hips = Quat::from_mat3a(&self.hips_of(joints).matrix3).normalize();
        (self.turned, self.hips) = (hips * self.hips.inverse(), hips);
        let across = hips * Vec3::X;
        let hands = self.pack.palms.map(|pair| {
            pair.map(|(joint, palm)| {
                let out = across * palm[0].signum();
                (joints[usize::from(joint)].transform_point3(palm.into()) - origin, out)
            })
        });
        let mut far = 0.0f32;
        for (i, point) in self.pack.points.iter().enumerate() {
            let mine = &self.bones[self.first[i] as usize..self.first[i + 1] as usize];
            let mut turned = Affine3A::ZERO;
            for bone in mine {
                let joint = &joints[bone.joint as usize];
                turned.matrix3 += joint.matrix3 * bone.share;
                turned.translation += joint.translation * bone.share;
            }
            let at = Vec3::from(turned.transform_point3a(Vec3A::from(*point)) - Vec3A::from(origin));
            // What held the fitted shape up turns with the body. Only the difference pulls at the cloth.
            let mut weight = (air.gravity - Vec3::from(turned.matrix3 * Vec3A::from(air.gravity))) * self.pack.feel.weight;
            if let Some(hands) = hands {
                for (palm, out) in hands {
                    // A broad, soft push towards the hip, never outwards or upwards.
                    let away = palm - at;
                    let near = (1.0 - away.length_squared() / 0.22f32.powi(2)).max(0.0);
                    let press = (0.09 - away.dot(out)).clamp(0.0, 0.04);
                    weight -= out * (180.0 * press * near * near);
                }
            }
            far = far.max(at.distance_squared(self.was[i / 8].get(i % 8) + moved));
            self.now[i / 8].set(i % 8, at);
            self.weight[i / 8].set(i % 8, weight);
        }
        let real = self.eights.len() - 2;
        let mut out = vec![Vec3::ZERO; self.pack.points.len()];
        normals(&self.pack.triangles, &self.now, &mut out);
        for (i, n) in out.iter().enumerate() {
            self.out_now[i / 8].set(i % 8, *n);
        }
        if cut {
            self.was.copy_from_slice(&self.now);
            self.out_was.copy_from_slice(&self.out_now);
        } else {
            for v in [&mut self.was, &mut self.at] {
                v[..real].iter_mut().for_each(|p| *p += Wide3::all(moved));
            }
        }
        let fitted: &[f32] = bytemuck::cast_slice(&self.now);
        self.sure.fill(Wide::all(1.0));
        let sure: &mut [f32] = bytemuck::cast_slice_mut(&mut self.sure);
        for batch in &mut self.threads {
            let long = (gather(fitted, &batch.a) - gather(fitted, &batch.b)).length();
            batch.now = batch.length + (long - batch.length).max(Wide::all(0.0)) * batch.follow;
            let torn = long.over(batch.now);
            for k in 0..8 {
                let whole = ((TORN[1] - torn.0[k]) / (TORN[1] - TORN[0])).clamp(0.0, 1.0);
                for end in [batch.a[k], batch.b[k]] {
                    // Three rows of eight for each eight points here, one there.
                    let i = end as usize / 24 * 8 + end as usize % 24;
                    sure[i] = sure[i].min(whole);
                }
            }
        }
        self.body.pose(joints, origin, moved, seconds, cut);
        !cut && far.sqrt() > 0.3 + 10.0 * seconds
    }

    fn run(&mut self, air: &Air, count: usize, step: f32, calmer: f32, still: bool) {
        let feel = self.pack.feel;
        let zero = Wide::all(0.0);
        let (h, per) = (Wide::all(step), Wide::all(1.0 / step));
        let (pull, calm) = (Wide::all(feel.pull * step), Wide::all(fade(feel.calm + calmer, step)));
        let (drag, along) = (Wide::all(fade(feel.drag, step)), Wide::all(fade(feel.drag * 0.1, step)));
        let friction = Wide::all(feel.friction);
        let (one, eager) = (Wide::all(1.0), Wide::all(EAGER));
        let give = Wide::all(fade(YIELD, step));
        let soft = Wide::all(1.0 / (feel.fold * step * step).max(1e-9));
        // Next to a much stronger pull to the fitted shape, which has its folds in it already, a weak one changes nothing.
        let stiff = feel.fold > 0.1 * feel.pull;
        let (wind, fall) = (Wide3::all(air.wind), Wide3::all(air.gravity * feel.weight));
        for i in 1..=count {
            let (before, t) = if still { (1.0, 1.0) } else { ((i - 1) as f32 / count as f32, i as f32 / count as f32) };
            let (before, t) = (Wide::all(before), Wide::all(t));
            if (i - 1) % LOOK == 0 {
                let t = (i - 1) as f32 / count as f32;
                self.body.at(t);
                for (e, eight) in self.eights.iter().enumerate() {
                    self.walls[e] = self.body.wall(self.at[e], self.was[e].lerp(self.now[e], Wide::all(t)), eight.gap, SIGHT);
                }
                let at: &[f32] = bytemuck::cast_slice(&self.at);
                for Span { batch, gap, wall } in &mut self.spans {
                    let middle = (gather(at, &batch.a) + gather(at, &batch.b)) * Wide::all(0.5);
                    *wall = self.body.wall(middle, middle, *gap, SIGHT / 2.0);
                }
            }
            for (e, eight) in self.eights.iter().enumerate() {
                let goal = self.was[e].lerp(self.now[e], t);
                let goes = if still { Wide3::default() } else { (goal - self.was[e].lerp(self.now[e], before)) * per };
                let out = self.out_was[e].lerp(self.out_now[e], t);
                let trust = self.walls[e].trust * self.sure[e];
                let give_fit = give * trust;
                let at = self.at[e];
                let mut speed = self.speed[e] + fall.lerp(self.weight[e], trust) * h + (goal - at) * (pull * trust);
                // Cloth that lost its guide comes to rest against the skin next to it.
                speed += (self.walls[e].speed.lerp(goes, trust) - speed) * calm;
                let blown = wind - speed;
                speed += blown * along + out * (blown.dot(out) * drag);
                let mut new = at + speed * h;
                let off = new - goal;
                let far = off.length();
                new -= off * ((far - eight.reach).max(zero).over(far) * give_fit);
                let middle = goal - out * (eight.backstop[0] + eight.backstop[1]);
                let from = new - middle;
                let deep = from.length();
                new += from * ((eight.backstop[1] - deep).max(zero).over(deep) * give_fit);
                self.walls[e].follow(h);
                self.walls[e].rub(&mut new, at, give, friction, h);
                self.old[e] = at;
                self.at[e] = goal.lerp(new, eight.free);
            }
            // The fall of the two facings pulls them back to their cut width. Only across
            // the hips, so one leg can carry its front forward without dragging the other.
            let across = self.hips * Vec3::X;
            for ends in self.pack.coat_front.as_deref().unwrap_or_default() {
                let [a, b] = ends.map(|k| k as usize);
                let width = self.pack.points[a][0] - self.pack.points[b][0];
                let spring = step * step * feel.pull * 12.0;
                separate(&mut self.at, b, a, across, -width, spring / (1.0 + spring));
            }
            let flat: &mut [f32] = bytemuck::cast_slice_mut(&mut self.at);
            if stiff {
                solve(&self.folds, flat, soft, one, When::Always);
            }
            solve(&self.layers, flat, zero, one, When::TooShort);
            solve(&self.tethers, flat, zero, one, When::TooLong);
            for span in &mut self.spans {
                span.wall.follow(h);
            }
            // What is seen is the last step. It goes on for as long as a thread is still too long. That puts the cloth in its
            // place without giving it a push, or cloth in a tight pose would tremble.
            let rounds = if i == count { MOST_ROUNDS } else { ROUNDS };
            for round in 1..=rounds {
                if round == ROUNDS + 1 {
                    self.take_speed(per);
                }
                let flat: &mut [f32] = bytemuck::cast_slice_mut(&mut self.at);
                let worst = solve(&self.threads, flat, zero, eager, When::TooLong);
                if round > ROUNDS && worst < 0.03 {
                    break;
                }
                // A hem between two calves that brush past each other has no place to be. Then it goes into the skin there for
                // a moment, where nobody looks, instead of tearing out a spike.
                if round > PINCHED {
                    continue;
                }
                for Span { batch, wall, .. } in self.spans.iter().filter(|span| span.wall.near()) {
                    let (mut a, mut b) = (gather(flat, &batch.a), gather(flat, &batch.b));
                    let deep = wall.deep((a + b) * Wide::all(0.5));
                    a += wall.out * (deep * batch.free_a);
                    b += wall.out * (deep * batch.free_b);
                    scatter(flat, &batch.a, a);
                    scatter(flat, &batch.b, b);
                }
                for (e, eight) in self.eights.iter().enumerate() {
                    // The cloth and its lining may be pressed flat, but nothing goes into the skin.
                    let mut at = self.at[e];
                    let mut skin = self.walls[e];
                    skin.at = skin.at - eight.gap + eight.pressed;
                    skin.push(&mut at);
                    self.at[e] = self.at[e].lerp(at, eight.free);
                }
            }
            // Even the last pull on a thread may have moved a front across the other.
            for ends in self.pack.coat_front.as_deref().unwrap_or_default() {
                let [a, b] = ends.map(|k| k as usize);
                let gap = self.pack.points[a][0] - self.pack.points[b][0];
                separate(&mut self.at, a, b, across, gap.clamp(0.01, 0.045), 1.0);
            }
            for ends in &self.pack.slit {
                let [a, b] = ends.map(|k| k as usize);
                let rest = Vec3::from(self.pack.points[b]) - Vec3::from(self.pack.points[a]);
                let along = self.hips * rest.with_z(0.0).normalize_or_zero();
                let spring = step * step * feel.pull * 12.0;
                separate(&mut self.at, a, b, along, -rest.length(), spring / (1.0 + spring));
                separate(&mut self.at, b, a, along, 0.004, 1.0);
            }
            if i < count {
                self.take_speed(per);
            }
        }
    }

    fn take_speed(&mut self, per: Wide) {
        for (e, speed) in self.speed.iter_mut().enumerate() {
            *speed = (self.at[e] - self.old[e]) * per;
            self.walls[e].soften(self.at[e], speed);
        }
    }

    fn show(&mut self) {
        for (i, p) in self.points.iter_mut().enumerate() {
            *p = self.at[i / 8].get(i % 8) + self.origin;
        }
        normals(&self.pack.triangles, &self.at, &mut self.normals);
        for (i, shift) in self.shifts.iter_mut().enumerate() {
            let turned = |points: &[Wide3], out: Vec3| {
                let [a, b] = self.beside[i].map(|k| points[k as usize / 8].get(k as usize % 8));
                let along = (b - a).reject_from_normalized(out).normalize_or(out.any_orthonormal_vector());
                Mat3::from_cols(along, out.cross(along), out)
            };
            let turn = if self.pack.reach[i] > 0.0 {
                let fitted = turned(&self.now, self.out_now[i / 8].get(i % 8));
                Quat::from_mat3(&(turned(&self.at, self.normals[i]) * fitted.transpose())).normalize()
            } else {
                Quat::IDENTITY
            };
            let from = self.now[i / 8].get(i % 8) + self.origin;
            *shift = Shift { from: from.extend(0.0).into(), to: self.points[i].extend(0.0).into(), turn: turn.into() };
        }
    }
}

/// A distance spring cannot tell whether the two fronts have traded sides. Test their signed
/// separation across the hips, leaving them free to open and to move forward independently.
fn separate(at: &mut [Wide3], a: usize, b: usize, across: Vec3, gap: f32, share: f32) {
    let [left, right] = [a, b].map(|k| at[k / 8].get(k % 8));
    let missing = gap - (left - right).dot(across);
    if missing > 0.0 {
        let push = across * (0.5 * missing * share);
        at[a / 8].set(a % 8, left + push);
        at[b / 8].set(b % 8, right - push);
    }
}

#[test]
fn open_front_keeps_its_order_when_the_hips_turn() {
    let mut at = [Wide3::default(); 2];
    let (left, right) = (Vec3::new(0.1, -0.02, 0.4), Vec3::new(0.2, 0.02, 0.5));
    at[0].set(1, left);
    at[1].set(4, right);
    separate(&mut at, 1, 12, Vec3::NEG_Y, 0.02, 1.0);
    assert_eq!((at[0].get(1), at[1].get(4)), (left, right));
    separate(&mut at, 1, 12, Vec3::Y, 0.02, 1.0);
    assert!(at[0].get(1).distance(left.with_y(0.01)) < 1e-6);
    assert!(at[1].get(4).distance(right.with_y(-0.01)) < 1e-6);
    separate(&mut at, 12, 1, Vec3::Y, -0.01, 0.5);
    assert!(((at[0].get(1) - at[1].get(4)).y - 0.015).abs() < 1e-6);
}

/// Where a drawn point goes: `at` and `normal` as the bones have them, moved along with the cage.
pub fn carry(shifts: &[Shift], tie: &Tie, at: Vec3, normal: Vec3) -> (Vec3, Vec3) {
    let mut out = (Vec3::ZERO, Vec3::ZERO);
    let mut whole = 0;
    for (point, share) in tie.points.iter().zip(tie.shares) {
        let shift = &shifts[*point as usize];
        let turn = Quat::from_array(shift.turn);
        let part = f32::from(share) / 255.0;
        let [from, to] = [shift.from, shift.to].map(|v| Vec3::new(v[0], v[1], v[2]));
        out.0 += (to + turn * (at - from)) * part;
        out.1 += turn * normal * part;
        whole += u32::from(share);
    }
    let fitted = f32::from(tie.shares[3]) / 255.0;
    if whole == 0 { (at, normal) } else { (out.0.lerp(at, fitted), out.1.lerp(normal, fitted).normalize_or(normal)) }
}

#[test]
fn a_stitch_at_the_hip_can_follow_part_of_a_step() {
    let shifts = [Shift { from: [0.0; 4], to: [0.1, 0.0, 0.0, 0.0], turn: Quat::IDENTITY.into() }];
    for (fitted, want) in [(0, 0.1), (102, 0.06), (255, 0.0)] {
        let tie = Tie { points: [0; 3], shares: [120, 35, 100, fitted] };
        let (at, normal) = carry(&shifts, &tie, Vec3::Z, Vec3::Y);
        assert!(at.distance(Vec3::new(want, 0.0, 1.0)) < 1e-6);
        assert_eq!(normal, Vec3::Y);
    }
}

#[inline(always)]
fn gather(at: &[f32], ends: &[u32; 8]) -> Wide3 {
    let mut out = Wide3::default();
    for k in 0..8 {
        let i = ends[k] as usize;
        (out.x.0[k], out.y.0[k], out.z.0[k]) = (at[i], at[i + 8], at[i + 16]);
    }
    out
}

#[inline(always)]
fn scatter(at: &mut [f32], ends: &[u32; 8], v: Wide3) {
    for k in 0..8 {
        let i = ends[k] as usize;
        (at[i], at[i + 8], at[i + 16]) = (v.x.0[k], v.y.0[k], v.z.0[k]);
    }
}

/// One round over links. `soft` is how much each one gives, 0 for a thread. Tells how much the worst one was too long, as a
/// share of its length.
fn solve(batches: &[Batch], at: &mut [f32], soft: Wide, eager: Wide, when: When) -> f32 {
    let mut worst = Wide::all(0.0);
    for batch in batches {
        let (mut a, mut b) = (gather(at, &batch.a), gather(at, &batch.b));
        let way = b - a;
        let long = way.length();
        let off = match when {
            When::Always => long - batch.now,
            When::TooLong => (long - batch.now).max(Wide::all(0.0)),
            When::TooShort => (long - batch.now).min(Wide::all(0.0)),
        };
        worst = worst.max(off.over(batch.now));
        // Two fixed ends would divide by nothing, and a small number there moves them by nothing.
        let push = way * (off * eager).over(long * (batch.free_a + batch.free_b + soft + Wide::all(1e-12)));
        a += push * batch.free_a;
        b -= push * batch.free_b;
        scatter(at, &batch.a, a);
        scatter(at, &batch.b, b);
    }
    worst.0.into_iter().fold(0.0, f32::max)
}

fn normals(triangles: &[[u32; 3]], points: &[Wide3], out: &mut [Vec3]) {
    out.fill(Vec3::ZERO);
    for corners in triangles {
        let [a, b, c] = corners.map(|i| points[i as usize / 8].get(i as usize % 8));
        let normal = (b - a).cross(c - a);
        for i in corners {
            out[*i as usize] += normal;
        }
    }
    for normal in out {
        *normal = normal.normalize_or(Vec3::Z);
    }
}

/// Links in rows of at most eight that share no point, so a whole row goes at once and nobody waits for a lock.
fn apart(links: &[Link]) -> Vec<Vec<Link>> {
    let mut rows: Vec<Vec<Link>> = vec![];
    let mut open = 0;
    for link in links {
        let fits = |row: &Vec<Link>| row.len() < 8 && row.iter().all(|other| other.ends.iter().all(|end| !link.ends.contains(end)));
        match rows[open..].iter().position(fits) {
            Some(row) => rows[open + row].push(*link),
            None => rows.push(vec![*link]),
        }
        open += rows[open..].iter().take_while(|row| row.len() == 8).count();
    }
    rows
}

/// How close each point may be pressed to the skin. The straight thread to a neighbour has to pass a leg as well, or an
/// ankle slips through between two points of a hem.
fn pressed(pack: &pack::Cloth) -> Vec<f32> {
    let mut half = vec![0.0f32; pack.points.len()];
    for thread in &pack.threads {
        thread.ends.iter().for_each(|i| half[*i as usize] = half[*i as usize].max(thread.length / 2.0));
    }
    let room = |half: f32| THIN + (ANKLE * ANKLE + half * half).sqrt() - ANKLE;
    half.iter().zip(&pack.gap).map(|(half, gap)| room(*half).min(*gap)).collect()
}

/// For each point the two neighbours that lie most opposite each other.
fn beside(pack: &pack::Cloth) -> Vec<[u32; 2]> {
    let mut near = vec![vec![]; pack.points.len()];
    for [a, b] in pack.threads.iter().map(|t| t.ends) {
        near[a as usize].push(b);
        near[b as usize].push(a);
    }
    let point = |i: u32| Vec3::from(pack.points[i as usize]);
    near.iter()
        .enumerate()
        .map(|(i, near)| {
            let mut best = ([i as u32; 2], f32::INFINITY);
            for (k, a) in near.iter().enumerate() {
                for b in &near[k + 1..] {
                    let [to_a, to_b] = [a, b].map(|p| (point(*p) - point(i as u32)).normalize_or_zero());
                    if to_a.dot(to_b) < best.1 {
                        best = ([*a, *b], to_a.dot(to_b));
                    }
                }
            }
            best.0
        })
        .collect()
}
