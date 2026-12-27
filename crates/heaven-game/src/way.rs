//! A way over the floor, around whatever stands on it and through the doors that open. Somebody who plays by himself goes that way.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
};

use glam::{IVec3, Vec2, Vec3, Vec3Swizzles, ivec3, vec2};
use heaven_scene::solid::{Body, Solids};

use crate::walker::BODY;

/// Metres between two spots that it looks at, and between two floors that are not the same one.
const GRID: f32 = 0.15;
const FLOORS: f32 = 0.5;
/// Nobody looks further than this many spots, or goes this many times as far as the straight line and so many metres more.
const MOST: usize = 150_000;
const DETOUR: (f32, f32) = (3.0, 30.0);
/// He keeps this much more room than he needs where there is, and otherwise a spot counts for so many metres more.
const ROOM: Body = [(BODY[0].0, BODY[0].1, 0.34), (BODY[1].0, BODY[1].1, 0.44), (BODY[2].0, BODY[2].1, 0.34)];
const TIGHT: f32 = 0.3;
/// Where he already stands there was room for him, also when the spots of the grid there are a finger too narrow. So this near to it, in
/// metres, a spot may be a little tighter.
const SLIM: Body = [(BODY[0].0, BODY[0].1, BODY[0].2 - 0.05), (BODY[1].0, BODY[1].1, BODY[1].2 - 0.05), (BODY[2].0, BODY[2].1, BODY[2].2 - 0.05)];
const BESIDE: f32 = 0.7;
/// Metres between him and somebody he walks past, a little more than what pushes him aside.
const APART: f32 = 0.5;

fn spot(at: Vec3) -> IVec3 {
    ivec3((at.x / GRID).round() as i32, (at.y / GRID).round() as i32, (at.z / FLOORS).round() as i32)
}

/// Looks for a way a little at a time, so that no picture has to wait for it.
pub struct Search {
    from: Vec3,
    to: Vec3,
    within: f32,
    /// Whoever stands there. Nobody walks through them.
    people: Vec<Vec3>,
    known: HashMap<IVec3, (f32, Vec3, IVec3)>,
    open: BinaryHeap<(Reverse<u64>, [i32; 3])>,
    done: HashSet<IVec3>,
}

impl Search {
    /// `to` is a place on the floor, and he wants to be no further than `within` from it, over the ground.
    pub fn new(from: Vec3, to: Vec3, within: f32, people: &[Vec3]) -> Self {
        // Whom he already stands against does not keep him where he is.
        let people = people.iter().copied().filter(|it| (*it - from).xy().length() > APART).collect();
        let mut made = Self { from, to, within, people, known: HashMap::new(), open: BinaryHeap::new(), done: HashSet::new() };
        made.known.insert(spot(from), (0.0, from, spot(from)));
        made.open.push((Reverse((made.left(from) * 1000.0) as u64), spot(from).to_array()));
        made
    }

    fn left(&self, at: Vec3) -> f32 {
        ((at - self.to).xy().length() - self.within).max(0.0) + (at.z - self.to.z).abs() * 0.5
    }

    /// How many spots it looked at.
    pub fn seen(&self) -> usize {
        self.done.len()
    }

    /// The spot nearest to where he wants to be, of all that he can come to.
    pub fn nearest(&self) -> Option<Vec3> {
        let reached = self.done.iter().filter_map(|it| self.known.get(it)).map(|it| it.1);
        reached.min_by(|a, b| self.left(*a).total_cmp(&self.left(*b)))
    }

    fn is_taken(&self, at: Vec3) -> bool {
        self.people.iter().any(|it| (*it - at).xy().length() < APART && (it.z - at.z).abs() < 1.2)
    }

    fn arrives(&self, at: Vec3) -> bool {
        (at - self.to).xy().length() <= self.within.max(GRID) && (at.z - self.to.z).abs() < 1.2
    }

    /// Looks at so many spots more. None while it is not done, and then the way with its corners, or none when there is no way. `opens`
    /// says which pieces make way for him, such as a door.
    pub fn goes(&mut self, solids: &Solids, spots: usize, opens: &dyn Fn(usize) -> bool) -> Option<Option<Vec<Vec3>>> {
        for _ in 0..spots {
            let Some((_, here)) = self.open.pop() else { return Some(None) };
            let here = IVec3::from(here);
            if !self.done.insert(here) {
                continue;
            }
            let (gone, at, _) = self.known[&here];
            if self.arrives(at) {
                let (mut out, mut name) = (vec![at], here);
                while self.known[&name].2 != name {
                    name = self.known[&name].2;
                    out.push(self.known[&name].1);
                }
                out.reverse();
                return Some(Some(straight(solids, out, &|it| self.is_taken(it), opens)));
            }
            if self.done.len() > MOST || gone + self.left(at) > self.left(self.from) * DETOUR.0 + DETOUR.1 {
                return Some(None);
            }
            for (x, y) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                let next = vec2((here.x + x) as f32, (here.y + y) as f32) * GRID;
                let body = if next.distance(self.from.xy()) < BESIDE { &SLIM } else { &BODY };
                let Some(there) = steps(solids, at, next, body, opens).filter(|it| !self.is_taken(*it)) else { continue };
                let name = spot(there);
                if self.done.contains(&name) {
                    continue;
                }
                let tight = if solids.push(there, &ROOM, opens).is_some() { TIGHT } else { 0.0 };
                let cost = gone + at.distance(there) + tight * GRID;
                if self.known.get(&name).is_none_or(|it| cost < it.0) {
                    self.known.insert(name, (cost, there, here));
                    self.open.push((Reverse(((cost + self.left(there)) * 1000.0) as u64), name.to_array()));
                }
            }
        }
        None
    }
}

/// The spots between two places on the floor where he turns, all at once. None when there is no such way.
pub fn way(solids: &Solids, from: Vec3, to: Vec3, within: f32, people: &[Vec3], opens: &dyn Fn(usize) -> bool) -> Option<Vec<Vec3>> {
    solids.fetch((from + to) / 2.0, from.distance(to) / 2.0 + 8.0);
    Search::new(from, to, within, people).goes(solids, usize::MAX, opens).flatten()
}

/// Where he stands after one step, or none when something is in the way.
fn steps(solids: &Solids, from: Vec3, to: Vec2, body: &Body, opens: &dyn Fn(usize) -> bool) -> Option<Vec3> {
    let knee = Vec3::Z * 0.32;
    let level = to.extend(from.z);
    if !solids.clear(from + knee, level + knee, opens) {
        return None;
    }
    let floor = solids.floor(level, 0.3, 0.45, 0.0).or_else(|| solids.floor(level, 0.3, 0.45, 0.05))?;
    let there = level.with_z(floor.high);
    solids.push(there, body, opens).is_none().then_some(there)
}

/// The same way with only the spots where it turns.
fn straight(solids: &Solids, way: Vec<Vec3>, taken: &dyn Fn(Vec3) -> bool, opens: &dyn Fn(usize) -> bool) -> Vec<Vec3> {
    let free = |from: Vec3, to: Vec3| {
        let far = (to - from).xy();
        let parts = (far.length() / GRID).ceil().max(1.0) as usize;
        let mut here = from;
        (1..=parts).all(|part| match steps(solids, here, from.xy() + far * part as f32 / parts as f32, &BODY, opens) {
            Some(next) => {
                here = next;
                !taken(next) && solids.push(next, &ROOM, opens).is_none()
            }
            None => false,
        }) && (here.z - to.z).abs() < 0.2
    };
    let (mut out, mut at) = (vec![way[0]], 0);
    while at + 1 < way.len() {
        // No further than a few metres in one go, because floors are not flat.
        let last = (way.len() - 1).min(at + 40);
        at = (at + 2..=last).rev().step_by(3).find(|it| free(way[at], way[*it])).unwrap_or(at + 1);
        out.push(way[at]);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::Affine3A;
    use heaven_scene::solid::Shape;

    use super::*;

    /// A room of eight metres with a wall across it that leaves a gap of a metre at one side, and a door in the middle of the wall.
    fn room() -> (Solids, usize) {
        let mut solids = Solids::new(Arc::new(|name: &str| {
            let size: Vec<f32> = name.split(' ').map(|it| it.parse().unwrap()).collect();
            Some(Shape::block(Vec3::ZERO, Vec3::new(size[0], size[1], size[2])))
        }));
        let mut stand = |size: Vec3, at: Vec3, moves: bool| {
            solids.stand(&format!("{} {} {}", size.x, size.y, size.z), Affine3A::from_translation(at), (-size / 2.0, size / 2.0), moves)
        };
        stand(Vec3::new(8.0, 8.0, 0.2), Vec3::Z * -0.1, false);
        stand(Vec3::new(3.0, 0.1, 2.5), Vec3::new(-2.5, 0.0, 1.25), false);
        let door = stand(Vec3::new(1.0, 0.1, 2.5), Vec3::new(-0.5, 0.0, 1.25), true);
        stand(Vec3::new(3.0, 0.1, 2.5), Vec3::new(1.5, 0.0, 1.25), false);
        solids.ready();
        (solids, door)
    }

    #[test]
    fn he_goes_around_a_wall_and_through_a_door_that_opens() {
        let (solids, door) = room();
        let (from, to) = (Vec3::new(-0.5, -2.0, 0.0), Vec3::new(-0.5, 2.0, 0.0));
        let long = |way: &[Vec3]| way.windows(2).map(|it| it[0].distance(it[1])).sum::<f32>();
        let around = way(&solids, from, to, 0.2, &[], &|_| false).expect("there is a gap at the side");
        assert!(around.iter().any(|it| it.x > 3.2) && long(&around) > 8.0, "{around:?}");
        let through = way(&solids, from, to, 0.2, &[], &|it| it == door).expect("the door opens");
        assert!(long(&through) < 4.6, "{through:?}");
        let past = way(&solids, from, to, 0.2, &[Vec3::new(-0.5, -0.6, 0.0)], &|it| it == door).expect("there is room beside her");
        assert!(past.iter().all(|it| it.distance(Vec3::new(-0.5, -0.6, 0.0)) >= APART), "{past:?} goes through her");
        // He slid into a gap that is as wide as he is, and no spot of the grid lies in the middle of it.
        let mut narrow = room().0;
        let gap = 2.0 * BODY[1].2 + 0.02;
        for (x, y) in [(-1.0 - gap / 2.0, -2.0), (gap / 2.0 - 0.0, -2.0)] {
            let block = Affine3A::from_translation(Vec3::new(x + 0.06, y, 1.25));
            narrow.stand("1 1 2.5", block, (Vec3::new(-0.5, -0.5, -1.25), Vec3::new(0.5, 0.5, 1.25)), true);
        }
        let inside = Vec3::new(-0.44, -2.0, 0.0);
        assert!(narrow.push(inside, &BODY, &|_| false).is_none(), "he fits there");
        assert!(way(&narrow, inside, to, 0.2, &[], &|it| it == door).is_some(), "he comes out as he came in");
        assert!(way(&solids, from, Vec3::new(0.0, 9.0, 0.0), 0.2, &[], &|_| false).is_none(), "nobody walks out of the room");
    }
}
