//! The ground that things fall on: its triangles, in boxes inside boxes.

use glam::{Vec2, Vec3, vec2};

/// Triangles in the last box.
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

/// Everything solid.
pub struct Solids {
    tree: Tree,
    triangles: Vec<Triangle>,
}

impl Solids {
    /// Arbitrary 3D triangles, such as rooms, furniture, slopes and multi-storey floors.
    pub fn from_triangles(triangles: impl IntoIterator<Item = Triangle>) -> Self {
        let triangles: Vec<Triangle> = triangles
            .into_iter()
            .filter(|[a, b, c]| a.is_finite() && b.is_finite() && c.is_finite() && (*b - *a).cross(*c - *a).length_squared() > 1e-12)
            .collect();
        let boxes: Vec<_> = triangles.iter().map(|[a, b, c]| (a.min(*b).min(*c), a.max(*b).max(*c))).collect();
        let tree = Tree::new(&boxes);
        let triangles = tree.order.iter().map(|it| triangles[*it as usize]).collect();
        Self { tree: Tree { order: (0..boxes.len() as u32).collect(), ..tree }, triangles }
    }

    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    pub fn len(&self) -> usize {
        self.triangles.len()
    }

    /// Ground out of a function that says how high it is, in squares of about `cell` metres that end exactly at `low` and `high`.
    /// Where the function gives no number there is a hole.
    pub fn field(low: Vec2, high: Vec2, cell: f32, height: &dyn Fn(Vec2) -> f32) -> Self {
        let many = ((high - low) / cell.max(1e-3)).ceil().max(Vec2::ONE);
        let step = (high - low) / many;
        let (wide, long) = (many.x as usize, many.y as usize);
        let point = |x: usize, y: usize| {
            let at = low + vec2(x as f32, y as f32) * step;
            at.extend(height(at))
        };
        let points: Vec<Vec3> = (0..=long).flat_map(|y| (0..=wide).map(move |x| (x, y))).map(|(x, y)| point(x, y)).collect();
        let corner = |x: usize, y: usize| points[y * (wide + 1) + x];
        let square = |(x, y): (usize, usize)| {
            let (a, b, c, d) = (corner(x, y), corner(x + 1, y), corner(x + 1, y + 1), corner(x, y + 1));
            // The way that every other square is cut turns, so that a slope has no grain.
            if (x + y) % 2 == 0 { [[a, b, c], [a, c, d]] } else { [[a, b, d], [b, c, d]] }
        };
        Self::from_triangles((0..long).flat_map(|y| (0..wide).map(move |x| (x, y))).flat_map(square))
    }

    /// Every triangle near a box.
    pub(crate) fn triangles(&self, low: Vec3, high: Vec3, mut each: impl FnMut(Triangle)) {
        self.tree.near(low, high, |it| {
            let triangle = self.triangles[it];
            let least = triangle[0].min(triangle[1]).min(triangle[2]);
            let most = triangle[0].max(triangle[1]).max(triangle[2]);
            if !least.cmpgt(high).any() && !most.cmplt(low).any() {
                each(triangle);
            }
        });
    }

    /// The part of a straight way that is free, when anything is on it.
    pub(crate) fn ray(&self, from: Vec3, to: Vec3) -> Option<f32> {
        self.ray_hit(from, to).map(|(share, _)| share)
    }

    /// The first triangle hit along `from..to`, as `(share, unit_normal)` facing back toward `from`.
    pub fn ray_hit(&self, from: Vec3, to: Vec3) -> Option<(f32, Vec3)> {
        let way = to - from;
        let mut most = 1.0;
        let mut hit = None;
        self.tree.along(from, way, &mut most, |it, most| {
            let tri = &self.triangles[it];
            if let Some(share) = meets(from, way, tri).filter(|share| *share < *most) {
                *most = share;
                let mut normal = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize_or(Vec3::Z);
                if normal.dot(way) > 0.0 {
                    normal = -normal;
                }
                hit = Some((share, normal));
            }
        });
        hit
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

#[cfg(test)]
mod tests {
    use glam::vec3;

    use super::*;

    #[test]
    fn a_field_is_as_high_as_its_function_and_ends_where_it_should() {
        let height = |at: Vec2| 0.2 * (3.0 * at.x).sin() + 0.1 * at.y;
        let made = Solids::field(vec2(-1.0, -2.0), vec2(1.5, 2.0), 0.03, &height);
        for (x, y) in [(0.0, 0.0), (-0.98, 1.97), (1.31, -0.4)] {
            let from = vec3(x, y, 2.0);
            let share = made.ray(from, from - Vec3::Z * 4.0).unwrap();
            assert!((2.0 - 4.0 * share - height(vec2(x, y))).abs() < 4e-4, "{x} {y}");
        }
        assert!(made.ray(vec3(1.6, 0.0, 2.0), vec3(1.6, 0.0, -2.0)).is_none());
        let hole = Solids::field(Vec2::ZERO, Vec2::ONE, 0.1, &|at| if at.x > 0.5 { f32::NAN } else { 0.0 });
        let down = |x: f32| hole.ray(vec3(x, 0.5, 0.1), vec3(x, 0.5, -0.1));
        assert!(down(0.2).is_some() && down(0.8).is_none());
    }
}
