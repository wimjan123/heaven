//! What nobody can walk or look through: the triangles of everything that stands in a place, in boxes inside boxes.
//!
//! Every shape is read when somebody first comes near it. A city has ten million triangles, and nobody ever touches most of them.

use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU32, Ordering},
};

use glam::{Affine3A, Vec2, Vec3, Vec3Swizzles, vec2, vec3};
use rayon::prelude::*;

/// Steeper than this, about 45 degrees, is a wall and no floor.
const FLOOR: f32 = 0.707;
/// Things in the last box.
const FEW: usize = 4;

pub type Triangle = [Vec3; 3];

#[derive(Clone, Copy, Debug)]
struct Node {
    low: Vec3,
    /// The first of its things, or of its two boxes.
    first: u32,
    high: Vec3,
    /// 0 for a box with two boxes in it.
    count: u32,
}

/// Boxes inside boxes over a list of things.
#[derive(Clone, Debug, Default)]
struct Tree {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

fn around(boxes: &[(Vec3, Vec3)], order: &[u32]) -> (Vec3, Vec3) {
    order.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(boxes[*it as usize].0), high.max(boxes[*it as usize].1)))
}

impl Tree {
    fn new(boxes: &[(Vec3, Vec3)]) -> Self {
        let mut made = Self { nodes: Vec::with_capacity(boxes.len()), order: (0..boxes.len() as u32).collect() };
        if boxes.is_empty() {
            return made;
        }
        let empty = Node { low: Vec3::ZERO, first: 0, high: Vec3::ZERO, count: 0 };
        made.nodes.push(empty);
        let mut left = vec![(0, 0, boxes.len())];
        while let Some((node, from, until)) = left.pop() {
            let own = &mut made.order[from..until];
            let (low, high) = around(boxes, own);
            if own.len() <= FEW {
                made.nodes[node] = Node { low, high, first: from as u32, count: own.len() as u32 };
                continue;
            }
            let size = high - low;
            let axis = if size.x >= size.y && size.x >= size.z {
                0
            } else if size.y >= size.z {
                1
            } else {
                2
            };
            let middle = |it: u32| boxes[it as usize].0[axis] + boxes[it as usize].1[axis];
            let half = own.len() / 2;
            own.select_nth_unstable_by(half, |a, b| middle(*a).total_cmp(&middle(*b)));
            let first = made.nodes.len();
            made.nodes[node] = Node { low, high, first: first as u32, count: 0 };
            made.nodes.extend([empty; 2]);
            left.push((first, from, from + half));
            left.push((first + 1, from + half, until));
        }
        made
    }

    /// Everything whose box may touch this one.
    fn near(&self, low: Vec3, high: Vec3, mut each: impl FnMut(usize)) {
        let mut left = [0u32; 64];
        let mut count = usize::from(!self.nodes.is_empty());
        while count > 0 {
            count -= 1;
            let node = &self.nodes[left[count] as usize];
            if node.low.cmpgt(high).any() || node.high.cmplt(low).any() {
                continue;
            }
            if node.count == 0 {
                (left[count], left[count + 1]) = (node.first, node.first + 1);
                count += 2;
            } else {
                self.order[node.first as usize..(node.first + node.count) as usize].iter().for_each(|it| each(*it as usize));
            }
        }
    }

    /// Everything a straight way may touch before `most`, which gets nearer with everything that `each` finds.
    fn along(&self, from: Vec3, way: Vec3, most: &mut f32, mut each: impl FnMut(usize, &mut f32)) {
        let back = way.map(|it| if it.abs() < 1e-9 { 1e9_f32.copysign(it) } else { it.recip() });
        let enters = |node: &Node, most: f32| {
            let (a, b) = ((node.low - from) * back, (node.high - from) * back);
            let (near, far) = (a.min(b).max_element().max(0.0), a.max(b).min_element().min(most));
            (near <= far).then_some(near)
        };
        let mut left = [0u32; 64];
        let mut count = usize::from(!self.nodes.is_empty());
        while count > 0 {
            count -= 1;
            let node = &self.nodes[left[count] as usize];
            if enters(node, *most).is_none() {
                continue;
            }
            if node.count > 0 {
                self.order[node.first as usize..(node.first + node.count) as usize].iter().for_each(|it| each(*it as usize, most));
                continue;
            }
            // The nearer one first, so that the other can often be left alone.
            let two = [node.first, node.first + 1].map(|it| (enters(&self.nodes[it as usize], *most), it));
            let turned = matches!((two[0].0, two[1].0), (Some(a), Some(b)) if a < b);
            for (enters, node) in if turned { [two[1], two[0]] } else { two } {
                if enters.is_some() {
                    left[count] = node;
                    count += 1;
                }
            }
        }
    }
}

/// The triangles of one mesh, on its own axes.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    tree: Tree,
    triangles: Vec<Triangle>,
    pub low: Vec3,
    pub high: Vec3,
}

impl Shape {
    pub fn new(mut triangles: Vec<Triangle>) -> Self {
        triangles.retain(|it| it.iter().all(|at| at.is_finite()));
        let boxes: Vec<_> = triangles.iter().map(|[a, b, c]| (a.min(*b).min(*c), a.max(*b).max(*c))).collect();
        let tree = Tree::new(&boxes);
        let (low, high) = tree.nodes.first().map_or((Vec3::ZERO, Vec3::ZERO), |it| (it.low, it.high));
        // Neighbours lie next to each other, so that a look at a box reads one stretch of memory.
        let triangles = tree.order.iter().map(|it| triangles[*it as usize]).collect();
        Self { tree: Tree { order: (0..boxes.len() as u32).collect(), ..tree }, triangles, low, high }
    }

    /// A box by its middle and its whole size.
    pub fn block(at: Vec3, size: Vec3) -> Vec<Triangle> {
        let corner = |index: usize| {
            at + size / 2.0 * vec3(if index & 1 > 0 { 1.0 } else { -1.0 }, if index & 2 > 0 { 1.0 } else { -1.0 }, if index & 4 > 0 { 1.0 } else { -1.0 })
        };
        [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]
            .iter()
            .flat_map(|[a, b, c, d]| [[corner(*a), corner(*b), corner(*c)], [corner(*a), corner(*c), corner(*d)]])
            .collect()
    }
}

/// Reads the triangles of a mesh by its name.
pub type Fetch = Arc<dyn Fn(&str) -> Option<Vec<Triangle>> + Send + Sync>;

struct Mesh {
    name: String,
    shape: OnceLock<Shape>,
}

/// One mesh where it stands.
#[derive(Clone, Copy, Debug)]
struct Piece {
    mesh: u32,
    place: Affine3A,
    back: Affine3A,
    low: Vec3,
    high: Vec3,
    /// It stops nobody for now, such as a pane that broke.
    away: bool,
    /// Nobody sees it. It keeps people out of the water, and lets things through.
    unseen: bool,
}

/// How wide somebody is at which height above the ground: from, until and radius. Narrower at both ends, so that he comes over
/// a stair and under a vault.
pub type Body = [(f32, f32, f32); 3];

/// What a look or a step met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The part of the way that was free.
    pub share: f32,
    pub piece: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floor {
    pub high: f32,
    pub piece: usize,
}

/// Everything solid in a place.
pub struct Solids {
    meshes: Vec<Arc<Mesh>>,
    pieces: Vec<Piece>,
    tree: Tree,
    /// Pieces that move, so they are in no tree.
    moving: Vec<usize>,
    /// No two places have the same, also when one was read again.
    pub id: u32,
    /// Goes up when something is there no more, or again.
    pub changed: u32,
    fetch: Fetch,
}

fn spread(low: Vec3, high: Vec3, place: &Affine3A) -> (Vec3, Vec3) {
    let (middle, half) = (place.transform_point3((low + high) / 2.0), (high - low) / 2.0);
    let by = Vec3::from(place.x_axis.abs() * half.x + place.y_axis.abs() * half.y + place.z_axis.abs() * half.z);
    (middle - by, middle + by)
}

impl Solids {
    pub fn new(fetch: Fetch) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), meshes: Vec::new(), pieces: Vec::new(), tree: Tree::default(), moving: Vec::new(), changed: 0, fetch }
    }

    /// Puts a mesh somewhere. `bounds` is how large it is on its own axes, and `moves` is for something that will not stay there.
    pub fn stand(&mut self, mesh: &str, place: Affine3A, bounds: (Vec3, Vec3), moves: bool) -> usize {
        let known = self.meshes.iter().position(|it| it.name == mesh).unwrap_or_else(|| {
            self.meshes.push(Arc::new(Mesh { name: mesh.into(), shape: OnceLock::new() }));
            self.meshes.len() - 1
        });
        let (low, high) = spread(bounds.0, bounds.1, &place);
        self.pieces.push(Piece { mesh: known as u32, place, back: place.inverse(), low, high, away: false, unseen: false });
        if moves {
            self.moving.push(self.pieces.len() - 1);
        }
        self.pieces.len() - 1
    }

    /// Call this once after everything stands.
    pub fn ready(&mut self) {
        let still: Vec<usize> = (0..self.pieces.len()).filter(|index| !self.moving.contains(index)).collect();
        self.tree = Tree::new(&still.iter().map(|index| (self.pieces[*index].low, self.pieces[*index].high)).collect::<Vec<_>>());
        self.tree.order.iter_mut().for_each(|it| *it = still[*it as usize] as u32);
    }

    /// Takes the shapes over that somebody already read for the place as it was. `changed` says which meshes are others now.
    pub fn share(&mut self, before: &Self, changed: impl Fn(&str) -> bool) {
        let known: std::collections::HashMap<&str, &Arc<Mesh>> = before.meshes.iter().map(|it| (it.name.as_str(), it)).collect();
        for mesh in &mut self.meshes {
            if let Some(before) = known.get(mesh.name.as_str()).filter(|it| it.shape.get().is_some() && !changed(&it.name)) {
                *mesh = (*before).clone();
            }
        }
    }

    /// Moves a piece that was put down as one that moves.
    pub fn shift(&mut self, piece: usize, place: Affine3A) {
        let shape = self.shape(piece);
        let (low, high) = spread(shape.low, shape.high, &place);
        let it = &mut self.pieces[piece];
        (it.place, it.back, it.low, it.high) = (place, place.inverse(), low, high);
    }

    /// This piece only keeps people out, and a thing flies through it.
    pub fn unsee(&mut self, piece: usize) {
        self.pieces[piece].unseen = true;
    }

    pub fn is_unseen(&self, piece: usize) -> bool {
        self.pieces[piece].unseen
    }

    /// Lets somebody walk and look through it, or not any more.
    pub fn hide(&mut self, piece: usize, away: bool) {
        self.changed += u32::from(self.pieces[piece].away != away);
        self.pieces[piece].away = away;
    }

    pub fn is_away(&self, piece: usize) -> bool {
        self.pieces[piece].away
    }

    pub fn place(&self, piece: usize) -> Affine3A {
        self.pieces[piece].place
    }

    pub fn name(&self, piece: usize) -> &str {
        &self.meshes[self.pieces[piece].mesh as usize].name
    }

    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// How large a piece is where it stands.
    pub fn bounds(&self, piece: usize) -> (Vec3, Vec3) {
        (self.pieces[piece].low, self.pieces[piece].high)
    }

    fn shape(&self, piece: usize) -> &Shape {
        let mesh = &self.meshes[self.pieces[piece].mesh as usize];
        mesh.shape.get_or_init(|| Shape::new((self.fetch)(&mesh.name).unwrap_or_default()))
    }

    /// Reads everything this near on all cores, before somebody bumps into it.
    pub fn fetch(&self, at: Vec3, reach: f32) {
        let mut near = Vec::new();
        self.near(at - Vec3::splat(reach), at + Vec3::splat(reach), &|_| false, |piece| {
            if self.meshes[self.pieces[piece].mesh as usize].shape.get().is_none() {
                near.push(piece);
            }
        });
        near.into_par_iter().for_each(|piece| {
            self.shape(piece);
        });
    }

    /// The same beside the game, the nearest first, for what somebody may come near later.
    pub fn fetch_ahead(&self, at: Vec3, reach: f32) {
        let mut near: Vec<(f32, Arc<Mesh>)> = Vec::new();
        self.near(at - Vec3::splat(reach), at + Vec3::splat(reach), &|_| false, |piece| {
            let it = &self.pieces[piece];
            let mesh = &self.meshes[it.mesh as usize];
            if mesh.shape.get().is_none() && !near.iter().any(|other| Arc::ptr_eq(&other.1, mesh)) {
                near.push((at.clamp(it.low, it.high).distance(at), mesh.clone()));
            }
        });
        if near.is_empty() {
            return;
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let fetch = self.fetch.clone();
        std::thread::spawn(move || {
            near.into_iter().for_each(|(_, mesh)| {
                mesh.shape.get_or_init(|| Shape::new(fetch(&mesh.name).unwrap_or_default()));
            })
        });
    }

    /// Whether the triangles of a piece are here already. Whoever only listens does not wait for them.
    pub fn is_here(&self, piece: usize) -> bool {
        self.meshes[self.pieces[piece].mesh as usize].shape.get().is_some()
    }

    fn near(&self, low: Vec3, high: Vec3, skip: &dyn Fn(usize) -> bool, mut each: impl FnMut(usize)) {
        let mut look = |index: usize| {
            let it = &self.pieces[index];
            if !it.away && !it.low.cmpgt(high).any() && !it.high.cmplt(low).any() && !skip(index) {
                each(index);
            }
        };
        self.tree.near(low, high, &mut look);
        self.moving.iter().for_each(|index| look(*index));
    }

    /// Every triangle near a box, where it stands.
    fn triangles(&self, low: Vec3, high: Vec3, skip: &dyn Fn(usize) -> bool, mut each: impl FnMut(usize, Triangle)) {
        self.near(low, high, skip, |index| {
            let (shape, piece) = (self.shape(index), &self.pieces[index]);
            let (inner, outer) = spread(low, high, &piece.back);
            shape.tree.near(inner, outer, |it| {
                let triangle = shape.triangles[it].map(|at| piece.place.transform_point3(at));
                let least = triangle[0].min(triangle[1]).min(triangle[2]);
                let most = triangle[0].max(triangle[1]).max(triangle[2]);
                if !least.cmpgt(high).any() && !most.cmplt(low).any() {
                    each(index, triangle);
                }
            });
        });
    }

    /// Every triangle near a box, of what never moves.
    pub fn still(&self, low: Vec3, high: Vec3, mut each: impl FnMut(Triangle)) {
        self.tree.near(low, high, |index| {
            let it = &self.pieces[index];
            if !it.away && !it.unseen && !it.low.cmpgt(high).any() && !it.high.cmplt(low).any() {
                self.of(index, &it.place, low, high, &mut each);
            }
        });
    }

    /// The pieces that move and are near a box now.
    pub fn moving(&self, low: Vec3, high: Vec3) -> impl Iterator<Item = usize> + '_ {
        self.moving.iter().copied().filter(move |index| {
            let it = &self.pieces[*index];
            !it.away && !it.low.cmpgt(high).any() && !it.high.cmplt(low).any()
        })
    }

    /// The corners of a mesh on its own axes, also of one that stands nowhere.
    pub fn points(&self, mesh: &str) -> Vec<Vec3> {
        (self.fetch)(mesh).unwrap_or_default().into_iter().flatten().collect()
    }

    pub fn moves(&self, piece: usize) -> bool {
        self.moving.contains(&piece)
    }

    /// Every triangle of one piece near a box. Both are on its own axes, in metres of the world.
    pub fn own(&self, piece: usize, low: Vec3, high: Vec3, mut each: impl FnMut(Triangle)) {
        let (scale, ..) = self.pieces[piece].place.to_scale_rotation_translation();
        self.of(piece, &Affine3A::from_scale(scale), low, high, &mut each);
    }

    fn of(&self, piece: usize, place: &Affine3A, low: Vec3, high: Vec3, each: &mut impl FnMut(Triangle)) {
        let shape = self.shape(piece);
        let (inner, outer) = spread(low, high, &place.inverse());
        shape.tree.near(inner, outer, |it| {
            let triangle = shape.triangles[it].map(|at| place.transform_point3(at));
            let least = triangle[0].min(triangle[1]).min(triangle[2]);
            let most = triangle[0].max(triangle[1]).max(triangle[2]);
            if !least.cmpgt(high).any() && !most.cmplt(low).any() {
                each(triangle);
            }
        });
    }

    /// The first thing on a straight way.
    pub fn ray(&self, from: Vec3, to: Vec3, skip: &dyn Fn(usize) -> bool) -> Option<Hit> {
        let mut best = Hit { share: 1.0, piece: usize::MAX };
        // The box around the whole way. Pieces share a box in the tree, and one across the city would be read for nothing.
        let (low, high) = (from.min(to), from.max(to));
        let mut look = |index: usize, most: &mut f32| {
            let piece = &self.pieces[index];
            if piece.away || piece.low.cmpgt(high).any() || piece.high.cmplt(low).any() || skip(index) {
                return;
            }
            let shape = self.shape(index);
            let (own, way) = (piece.back.transform_point3(from), piece.back.transform_vector3(to - from));
            let before = *most;
            shape.tree.along(own, way, most, |it, most| {
                if let Some(share) = meets(own, way, &shape.triangles[it]).filter(|it| *it < *most) {
                    *most = share;
                }
            });
            if *most < before {
                best = Hit { share: *most, piece: index };
            }
        };
        let mut most = 1.0;
        self.tree.along(from, to - from, &mut most, &mut look);
        for index in &self.moving {
            look(*index, &mut most);
        }
        (best.piece != usize::MAX).then_some(best)
    }

    /// Whether nothing stands between two points.
    pub fn clear(&self, from: Vec3, to: Vec3, skip: &dyn Fn(usize) -> bool) -> bool {
        self.ray(from, to, skip).is_none()
    }

    /// The highest ground within `radius` of a point, from `up` above it to `down` below it.
    pub fn floor(&self, at: Vec3, up: f32, down: f32, radius: f32) -> Option<Floor> {
        let (low, high) = (at - vec3(radius, radius, down), at + vec3(radius, radius, up));
        let mut best: Option<Floor> = None;
        self.triangles(low, high, &|_| false, |piece, triangle| {
            let normal = (triangle[1] - triangle[0]).cross(triangle[2] - triangle[0]);
            if normal.z.abs() < FLOOR * normal.length() || normal.z == 0.0 {
                return;
            }
            let flat = triangle.map(Vec3::xy);
            let nearest = nearest(&flat, at.xy());
            if nearest.distance_squared(at.xy()) > radius * radius + 1e-8 {
                return;
            }
            let high = triangle[0].z - ((nearest - flat[0]).dot(normal.xy())) / normal.z;
            if high <= at.z + up && high >= at.z - down && best.is_none_or(|it| high > it.high) {
                best = Some(Floor { high, piece });
            }
        });
        best
    }

    /// How far somebody who stands at `feet` has to go aside, away from the wall he is deepest in. None when he stands free.
    pub fn push(&self, feet: Vec3, body: &Body, skip: &dyn Fn(usize) -> bool) -> Option<Vec2> {
        self.against(feet, body, skip).map(|it| it.1)
    }

    /// The same with the piece that he stands in the deepest.
    pub fn against(&self, feet: Vec3, body: &Body, skip: &dyn Fn(usize) -> bool) -> Option<(usize, Vec2)> {
        let widest = body.iter().map(|it| it.2).fold(0.0, f32::max);
        let (low, high) = (feet + vec3(-widest, -widest, body[0].0), feet + vec3(widest, widest, body[2].1));
        let mut worst: Option<(f32, usize, Vec2)> = None;
        self.triangles(low, high, skip, |piece, triangle| {
            let normal = (triangle[1] - triangle[0]).cross(triangle[2] - triangle[0]);
            let long = normal.length();
            let slope = if long > 0.0 && normal.z.abs() > FLOOR * long { normal.xy().length() / normal.z.abs() } else { 0.0 };
            for (from, until, radius) in body {
                // A slope he can walk up is no wall, although it rises in front of his feet.
                let (from, until) = (feet.z + from + slope * radius, feet.z + until);
                let mut corners = [Vec2::ZERO; 8];
                let count = cut(&triangle, from, until, &mut corners);
                if count == 0 {
                    continue;
                }
                let nearest = nearest(&corners[..count], feet.xy());
                let away = feet.xy() - nearest;
                let far = away.length();
                let deep = radius - far;
                if deep > 0.0 && worst.is_none_or(|(most, ..)| deep > most) {
                    let way = if far > 1e-4 { away / far } else { normal.xy().normalize_or(vec2(0.0, 1.0)) };
                    worst = Some((deep, piece, way * deep));
                }
            }
        });
        worst.map(|(_, piece, way)| (piece, way))
    }
}

/// Where a way from `from` meets a triangle, as a share of the way.
fn meets(from: Vec3, way: Vec3, [a, b, c]: &Triangle) -> Option<f32> {
    let (one, two) = (*b - *a, *c - *a);
    let across = way.cross(two);
    let flat = one.dot(across);
    if flat.abs() < 1e-12 {
        return None;
    }
    let to = from - *a;
    let u = to.dot(across) / flat;
    let turned = to.cross(one);
    let v = way.dot(turned) / flat;
    let share = two.dot(turned) / flat;
    (u >= -1e-6 && v >= -1e-6 && u + v <= 1.0 + 1e-6 && share > 0.0).then_some(share)
}

/// The nearest point of a flat shape without dents, or the point itself inside it.
fn nearest(corners: &[Vec2], at: Vec2) -> Vec2 {
    let (mut best, mut least) = (corners[0], f32::INFINITY);
    let (mut left, mut right) = (false, false);
    for (index, a) in corners.iter().enumerate() {
        let side = corners[(index + 1) % corners.len()] - *a;
        let turn = side.perp_dot(at - *a);
        left |= turn > 0.0;
        right |= turn < 0.0;
        let share = if side.length_squared() > 0.0 { ((at - *a).dot(side) / side.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        let there = *a + side * share;
        let far = there.distance_squared(at);
        if far < least {
            (best, least) = (there, far);
        }
    }
    if left != right && corners.len() > 2 { at } else { best }
}

/// The part of a triangle between two heights, seen from above. Returns its number of corners.
fn cut(triangle: &Triangle, low: f32, high: f32, out: &mut [Vec2; 8]) -> usize {
    let mut from = [Vec3::ZERO; 8];
    from[..3].copy_from_slice(triangle);
    let mut count = 3;
    for (edge, sign) in [(low, 1.0), (high, -1.0)] {
        let mut kept = [Vec3::ZERO; 8];
        let mut many = 0;
        for index in 0..count {
            let (a, b) = (from[index], from[(index + 1) % count]);
            let (over, under) = (sign * (a.z - edge), sign * (b.z - edge));
            if over >= 0.0 {
                kept[many] = a;
                many += 1;
            }
            if (over >= 0.0) != (under >= 0.0) {
                kept[many] = a.lerp(b, over / (over - under));
                many += 1;
            }
        }
        (from, count) = (kept, many);
        if count == 0 {
            return 0;
        }
    }
    for (to, from) in out.iter_mut().zip(&from[..count]) {
        *to = from.xy();
    }
    count
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;

    /// A floor of ten metres with a wall two metres to the north, that is turned a little.
    fn room() -> Solids {
        let fetch: Fetch = Arc::new(|name| {
            Some(if name == "floor" { Shape::block(vec3(0.0, 0.0, -0.1), vec3(10.0, 10.0, 0.2)) } else { Shape::block(Vec3::Z, vec3(4.0, 0.2, 2.0)) })
        });
        let mut made = Solids::new(fetch);
        made.stand("floor", Affine3A::IDENTITY, (vec3(-5.0, -5.0, -0.2), vec3(5.0, 5.0, 0.0)), false);
        made.stand(
            "wall",
            Affine3A::from_rotation_translation(Quat::from_rotation_z(0.3), vec3(0.0, 2.0, 0.0)),
            (vec3(-2.0, -0.1, 0.0), vec3(2.0, 0.1, 2.0)),
            false,
        );
        made.stand("wall", Affine3A::from_translation(vec3(4.0, 0.0, 0.0)), (vec3(-2.0, -0.1, 0.0), vec3(2.0, 0.1, 2.0)), true);
        made.ready();
        made
    }

    #[test]
    fn a_look_ends_at_the_wall_and_not_behind_it() {
        let room = room();
        let hit = room.ray(Vec3::Z, vec3(0.0, 4.0, 1.0), &|_| false).unwrap();
        assert!((hit.share * 4.0 - (2.0 - 0.1 / 0.3_f32.cos())).abs() < 1e-3 && hit.piece == 1, "{hit:?}");
        assert!(room.clear(Vec3::Z, vec3(0.0, 4.0, 1.0), &|piece| piece == 1));
        assert!(room.clear(Vec3::Z, vec3(0.0, 1.0, 1.0), &|_| false) && room.clear(vec3(0.0, 0.0, 2.5), vec3(0.0, 4.0, 2.5), &|_| false));
    }

    #[test]
    fn a_body_is_pushed_out_of_a_wall_and_walks_on_a_floor() {
        let room = room();
        let body: Body = [(0.28, 0.6, 0.22), (0.6, 1.25, 0.32), (1.25, 1.52, 0.22)];
        let feet = vec3(0.0, 1.75, 0.0);
        let way = room.push(feet, &body, &|_| false).unwrap();
        assert!(room.push(feet + (way * 1.001).extend(0.0), &body, &|_| false).is_none(), "{way}");
        assert!(way.y < 0.0 && room.push(Vec3::ZERO, &body, &|_| false).is_none());
        assert_eq!(room.floor(vec3(0.0, 0.0, 0.1), 0.3, 0.3, 0.1).unwrap(), Floor { high: 0.0, piece: 0 });
        assert!(room.floor(vec3(-5.2, 0.0, 0.0), 0.3, 0.3, 0.1).is_none() && room.floor(vec3(-5.05, 0.0, 0.0), 0.3, 0.3, 0.1).is_some());
    }

    #[test]
    fn what_moves_is_solid_where_it_is_now() {
        let mut room = room();
        let (from, to) = (vec3(4.0, -1.0, 1.0), vec3(4.0, 1.0, 1.0));
        assert!(!room.clear(from, to, &|_| false));
        room.shift(2, Affine3A::from_translation(vec3(4.0, 3.0, 0.0)));
        assert!(room.clear(from, to, &|_| false) && !room.clear(from, vec3(4.0, 4.0, 1.0), &|_| false));
        room.hide(2, true);
        assert!(room.clear(from, vec3(4.0, 4.0, 1.0), &|_| false));
    }

    #[test]
    fn a_slope_is_a_floor_and_a_steep_one_a_wall() {
        for (degrees, walks) in [(30.0_f32, true), (60.0, false)] {
            let fetch: Fetch = Arc::new(|_| Some(Shape::block(vec3(0.0, 0.0, -0.1), vec3(8.0, 8.0, 0.2))));
            let mut made = Solids::new(fetch);
            made.stand("ramp", Affine3A::from_rotation_x(degrees.to_radians()), (vec3(-4.0, -4.0, -0.2), vec3(4.0, 4.0, 0.0)), false);
            made.ready();
            let body: Body = [(0.28, 0.6, 0.22), (0.6, 1.25, 0.32), (1.25, 1.52, 0.22)];
            assert_eq!(made.floor(Vec3::ZERO, 0.28, 0.28, 0.0).is_some(), walks);
            assert_eq!(made.push(Vec3::ZERO, &body, &|_| false).is_none(), walks, "{degrees}");
        }
    }
}
