//! Offline cloth on a rectangular grid. Work on the local axes of the support,
//! with gravity down Z. Bind a more detailed surface to the simulated grid.
use anyhow::{Result, ensure};
use glam::{Mat3, Quat, Vec3};
use heaven_asset::blob::Writer;
use heaven_tumble::Capsule;
use std::path::Path;

struct Link {
    a: usize,
    b: usize,
    length: f32,
    stiffness: f32,
}

struct Contact {
    a: Vec3,
    axis: Vec3,
    factor: Vec3,
    reach: f32,
    low: Vec3,
    high: Vec3,
}

impl Contact {
    fn new(cap: &Capsule, thickness: f32) -> Self {
        let axis = cap.b - cap.a;
        let reach = cap.radius + thickness;
        Self { a: cap.a, axis, factor: axis / axis.length_squared().max(1e-20), reach, low: cap.a.min(cap.b) - reach, high: cap.a.max(cap.b) + reach }
    }

    fn offset(&self, p: Vec3) -> Vec3 {
        p - self.a - self.axis * (p - self.a).dot(self.factor).clamp(0., 1.)
    }

    // Check the whole displacement after each constraint pass. A grip can pull
    // a previously distant point all the way through a thin rail in one pass.
    fn project(&self, start: Vec3, end: &mut Vec3) -> Option<(f32, Vec3)> {
        if start.max(*end).cmplt(self.low).any() || start.min(*end).cmpgt(self.high).any() {
            return None;
        }
        let r = self.reach;
        let delta = *end - start;
        let old = self.offset(start);
        if old.length_squared() <= r * r {
            let normal = old.normalize_or(Vec3::Z);
            let depth = r - old.length() - delta.dot(normal);
            if depth > 0. {
                *end += normal * depth;
                return Some((0., normal));
            }
            return None;
        }
        if old.dot(delta) >= 0. || old.length() - r > delta.length() {
            return None;
        }
        // Earliest entry into the cylindrical section or one of its two end caps.
        let entry = |p: Vec3, v: Vec3| {
            let a = v.length_squared();
            let b = p.dot(v);
            let c = p.length_squared() - r * r;
            let disc = b * b - a * c;
            if disc < 0. || b >= 0. || c < 0. {
                return f32::INFINITY;
            }
            c / (disc.sqrt() - b)
        };
        let p = start - self.a;
        let mut t = entry(p, delta).min(entry(p - self.axis, delta));
        let along = p.dot(self.factor);
        let speed = delta.dot(self.factor);
        let side = entry(p - self.axis * along, delta - self.axis * speed);
        if (0.0..=1.0).contains(&(along + side * speed)) {
            t = t.min(side);
        }
        if t <= 1. {
            let hit = start + t * delta;
            let normal = self.offset(hit).normalize_or(Vec3::Z);
            *end -= normal * (*end - hit).dot(normal);
            return Some((t, normal));
        }
        None
    }
}

// Follow the remaining tangential displacement from the first surface hit.
// Only the part of the path above the floor can reach a solid.
fn collide(mut start: Vec3, end: &mut Vec3, solids: &[Contact], floor: f32) -> Option<Vec3> {
    let mut normal = None;
    for _ in 0..4 {
        let below = end.z < floor;
        let mut time = if below && start.z > floor {
            (start.z - floor) / (start.z - end.z)
        } else if below {
            0.
        } else {
            f32::INFINITY
        };
        let mut next = *end;
        next.z = next.z.max(floor);
        let mut surface = Vec3::Z;
        for solid in solids {
            let mut projected = *end;
            if let Some((t, n)) = solid.project(start, &mut projected)
                && t < time
                && projected.distance_squared(*end) > 1e-14
            {
                time = t;
                surface = n;
                next = projected;
            }
        }
        if !time.is_finite() {
            break;
        }
        normal = Some(surface);
        start = start.lerp(*end, time);
        if time == 0. {
            start += surface * (next - start).dot(surface);
        }
        *end = next;
    }
    end.z = end.z.max(floor);
    normal
}

// Sweep and prune on the swept bounds after the grip and distance constraints.
// A fold can close and cross in one step even when neither endpoint overlaps.
fn folds(old: &[Vec3], p: &mut [Vec3], rest: &[Vec3], fixed: &[bool], r: f32) {
    let point = Contact::new(&Capsule { name: String::new(), a: Vec3::ZERO, b: Vec3::ZERO, radius: r }, r);
    let mut bounds: Vec<_> = p.iter().enumerate().map(|(i, &to)| (to.min(old[i]) - r, to.max(old[i]) + r, i)).collect();
    bounds.sort_unstable_by(|a, b| a.0.y.total_cmp(&b.0.y));
    for (at, &(low, high, i)) in bounds.iter().enumerate() {
        for &(lo, hi, j) in &bounds[at + 1..] {
            if lo.y > high.y {
                break;
            }
            if lo.x > high.x || lo.z > high.z || hi.x < low.x || hi.z < low.z || rest[i].distance_squared(rest[j]) <= (3. * r).powi(2) {
                continue;
            }
            let delta = p[i] - p[j];
            let mut end = delta;
            if point.project(old[i] - old[j], &mut end).is_some() {
                let push = end - delta;
                let share = match (fixed[i], fixed[j]) {
                    (true, false) => 0.,
                    (false, true) => 1.,
                    _ => 0.5,
                };
                p[i] += push * share;
                p[j] -= push * (1. - share);
            }
        }
    }
}

pub struct Sheet {
    cols: usize,
    rest: Vec<Vec3>,
    points: Vec<Vec3>,
    velocity: Vec<Vec3>,
    links: Vec<Link>,
    radius: f32,
    area_per_mass: f32,
    pins: Vec<(usize, Vec3)>,
    floor: f32,
    poses: Vec<[f32; 7]>,
}

fn axes(p: &[Vec3], cols: usize, i: usize) -> Quat {
    let x = p[if i % cols + 1 < cols { i + 1 } else { i }] - p[if i.is_multiple_of(cols) { i } else { i - 1 }];
    let y = p[(i + cols).min(p.len() - cols + i % cols)] - p[i.saturating_sub(cols).max(i % cols)];
    let Some(x) = x.try_normalize() else { return Quat::IDENTITY };
    let Some(z) = x.cross(y).try_normalize() else { return Quat::IDENTITY };
    Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z)).normalize()
}

impl Sheet {
    /// Each row runs across the material. Distances are measured on the fitted surface.
    pub fn new(rest: Vec<Vec3>, cols: usize, mass: f32, radius: f32, floor: f32) -> Result<Self> {
        ensure!(cols >= 2 && rest.len().is_multiple_of(cols) && rest.len() / cols >= 2 && rest.len() <= u16::MAX as usize, "invalid sheet grid");
        ensure!(
            rest.iter().all(|p| p.is_finite()) && mass.is_finite() && mass > 0. && radius.is_finite() && radius > 0. && floor.is_finite(),
            "invalid sheet dimensions"
        );
        let mut area = 0.;
        let mut links = vec![];
        for a in 0..rest.len() {
            let x = a % cols;
            let mut add = |b: usize, stiffness| {
                if b < rest.len() {
                    links.push(Link { a, b, length: rest[a].distance(rest[b]), stiffness });
                }
            };
            if x + 1 < cols {
                if a + cols + 1 < rest.len() {
                    let across = rest[a + cols + 1] - rest[a];
                    area += 0.5 * across.cross(rest[a + cols] - rest[a + 1]).length();
                }
                add(a + 1, 0.96);
                add(a + cols + 1, 0.52);
            }
            if x > 0 {
                add(a + cols - 1, 0.52);
            }
            add(a + cols, 0.96);
            if x + 2 < cols {
                add(a + 2, 0.13);
            }
            add(a + 2 * cols, 0.13);
        }
        ensure!(area.is_finite() && area > 0., "degenerate sheet");
        Ok(Self {
            cols,
            points: rest.clone(),
            velocity: vec![Vec3::ZERO; rest.len()],
            rest,
            links,
            radius,
            area_per_mass: area / mass,
            floor,
            pins: vec![],
            poses: vec![],
        })
    }

    pub fn points(&self) -> &[Vec3] {
        &self.points
    }

    /// Resolve overlap at rest without turning an initial contact correction into launch velocity.
    /// Do this before recording the first frame or attaching hands.
    pub fn fit(&mut self, solids: &[Capsule]) -> Result<()> {
        ensure!(self.poses.is_empty() && self.pins.is_empty(), "fit before recording or gripping");
        for _ in 0..32 {
            self.step(1. / 240., &[], solids, Vec3::ZERO)?;
            self.velocity.fill(Vec3::ZERO);
        }
        Ok(())
    }

    /// Attach the nearest patch at its actual offset, without moving it at contact.
    pub fn grip(&mut self, hands: &[Vec3], reach: f32) -> Result<()> {
        let mut pins = Vec::new();
        for &hand in hands {
            let (i, p) = self.points.iter().enumerate().min_by(|a, b| a.1.distance_squared(hand).total_cmp(&b.1.distance_squared(hand))).unwrap();
            ensure!(p.distance(hand) <= reach, "hand is {:.3} m from cloth at {:?}", p.distance(hand), hand);
            ensure!(!pins.iter().any(|&(j, _)| i == j), "two hands on the same cloth point");
            pins.push((i, *p - hand));
        }
        self.pins = pins;
        Ok(())
    }

    pub fn release(&mut self) {
        self.pins.clear();
    }

    /// Solve stretching, shear, bending, self-contact and friction together. At release
    /// the constraint goes away but the momentum of the held points stays.
    pub fn step(&mut self, dt: f32, hands: &[Vec3], solids: &[Capsule], wind: Vec3) -> Result<()> {
        ensure!(wind.is_finite() && hands.iter().all(|p| p.is_finite()), "invalid sheet motion");
        ensure!(hands.len() == self.pins.len() && dt > 0. && dt <= 1. / 60., "invalid sheet step or missing grip");
        let old = self.points.clone();
        let r = self.radius;
        let mut contact = vec![Vec3::ZERO; old.len()];
        let mut fixed = vec![false; old.len()];
        for &(i, _) in &self.pins {
            fixed[i] = true;
        }
        for (i, p) in self.points.iter_mut().enumerate() {
            let v = self.velocity[i];
            let air = wind - v;
            // Drag normal to the exposed patch. Each node represents the same fraction of surface area and mass.
            let normal = axes(&old, self.cols, i) * Vec3::Z;
            let speed = air.dot(normal);
            let acceleration = normal * (0.6 * self.area_per_mass * speed * speed.abs()) - Vec3::Z * 9.81;
            *p += dt * (v * (1. - 0.65 * dt) + dt * acceleration);
        }
        let hits: Vec<_> = solids.iter().filter(|c| c.a.z.max(c.b.z) + c.radius > self.floor).map(|cap| Contact::new(cap, r)).collect();
        let p = &mut self.points;
        // The fabric can only pull on the reachable grip. Re-applying an unreachable
        // hand target on every pass would transmit motion through an obstacle.
        let mut resolved = old.clone();
        for (&(i, off), &hand) in self.pins.iter().zip(hands) {
            p[i] = hand + off;
            if let Some(n) = collide(old[i], &mut p[i], &hits, self.floor + r) {
                contact[i] = n;
            }
            resolved[i] = p[i];
        }
        for pass in 0..7 {
            let mut solve = |a: usize, b: usize, length: f32, stiffness: f32| {
                let delta = p[b] - p[a];
                let d = delta.length();
                if d < 1e-7 {
                    return;
                }
                let push = delta * (stiffness * (1. - length / d));
                if !fixed[a] {
                    p[a] += push * if fixed[b] { 1. } else { 0.5 };
                }
                if !fixed[b] {
                    p[b] -= push * if fixed[a] { 1. } else { 0.5 };
                }
            };
            for j in 0..self.links.len() {
                let link = &self.links[if pass % 2 == 0 { j } else { self.links.len() - 1 - j }];
                solve(link.a, link.b, link.length, link.stiffness);
            }
            folds(if pass == 0 { &old } else { &resolved }, p, &self.rest, &fixed, r);
            // Each pass sweeps only the correction since the last contact. A straight
            // line from the start would cut across a path that slid along a surface.
            for (i, point) in p.iter_mut().enumerate() {
                if let Some(n) = collide(resolved[i], point, &hits, self.floor + r) {
                    contact[i] = n;
                }
                resolved[i] = *point;
            }
        }
        for i in 0..old.len() {
            let v = (p[i] - old[i]) / dt;
            let n = contact[i];
            let normal = v.dot(n);
            let slide = v - n * normal;
            let loss = 0.56 * ((self.velocity[i].dot(n) - normal).abs() + 9.81 * dt) * n.length_squared();
            self.velocity[i] = slide * (1. - loss / slide.length().max(1e-6)).max(0.) + n * normal.max(0.);
            ensure!(p[i].is_finite() && v.is_finite(), "unstable cloth at point {i}");
        }
        Ok(())
    }

    /// The caller records the returned centre displacement in the prop track.
    /// The rest of the deformation is carried by the local skin.
    pub fn record(&mut self) -> Vec3 {
        let shift = self.points.iter().zip(&self.rest).map(|(p, r)| *p - *r).sum::<Vec3>() / self.rest.len() as f32;
        for (i, p) in self.points.iter().enumerate() {
            let turn = (axes(&self.points, self.cols, i) * axes(&self.rest, self.cols, i).inverse()).normalize();
            let at = *p - shift;
            self.poses.push([at.x, at.y, at.z, turn.x, turn.y, turn.z, turn.w]);
        }
        shift
    }

    /// Four nearby grid points carry each visible vertex, including seams and trim.
    pub fn save(&self, path: &Path, first: usize, vertices: &[Vec3]) -> Result<()> {
        ensure!(!self.poses.is_empty() && !vertices.is_empty(), "empty cloth bake");
        let mut joints = vec![];
        let mut weights = vec![];
        for &at in vertices {
            let mut near = [(f32::INFINITY, 0u16); 4];
            for (i, p) in self.rest.iter().enumerate() {
                let d = p.distance_squared(at);
                if d < near[3].0 {
                    near[3] = (d, i as u16);
                    near.sort_by(|a, b| a.0.total_cmp(&b.0));
                }
            }
            let w = near.map(|(d, _)| 1. / d.max(1e-8));
            let sum = w.iter().sum::<f32>();
            let mut values = w.map(|x| (x / sum * 65535.) as u16);
            values[0] += 65535 - values.iter().sum::<u16>();
            joints.push(near.map(|(_, i)| i));
            weights.push(values);
        }
        let mut out = Writer::default();
        out.put("rest", "f32x3", &self.rest).put("joints", "u16x4", &joints).put("weights", "u16x4", &weights).put("poses", "f32x7", &self.poses);
        out.save(path, "flex", &serde_json::json!({"first":first,"nodes":self.rest.len()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec3;

    fn patch() -> Sheet {
        let grid = (0..25).map(|i| vec3((i % 5) as f32 * 0.1, (i / 5) as f32 * 0.1, 0.65)).collect();
        Sheet::new(grid, 5, 0.15, 0.02, 0.).unwrap()
    }

    #[test]
    fn only_the_grip_is_fixed_and_release_keeps_its_motion() -> Result<()> {
        let throw = |speed: f32| -> Result<f32> {
            let mut s = patch();
            let start = [s.points()[0], s.points()[4]];
            s.grip(&start, 0.01)?;
            let dt = 1. / 240.;
            for step in 1..=48 {
                let hands = start.map(|p| p + Vec3::X * (step as f32 * dt * speed));
                s.step(dt, &hands, &[], Vec3::ZERO)?;
                assert_eq!(s.points()[0], hands[0]);
                assert_eq!(s.points()[4], hands[1]);
            }
            assert!(s.points()[24].z < start[1].z - 0.05);
            let held = s.points()[0];
            s.release();
            assert_eq!(s.points()[0], held);
            for _ in 0..240 {
                s.step(dt, &[], &[], Vec3::ZERO)?;
                assert!(s.points().iter().all(|p| p.z >= 0.02));
            }
            assert!(s.points().iter().all(|p| p.z < 0.04));
            Ok(s.record().x - held.x)
        };
        assert!(throw(1.5)? > throw(0.)? + 0.1);
        Ok(())
    }

    #[test]
    fn the_position_of_a_rail_changes_which_edge_is_supported() -> Result<()> {
        let drape = |x| -> Result<f32> {
            let mut s = patch();
            let bar = Capsule { name: "rail".into(), a: vec3(x, -1., 0.52), b: vec3(x, 1., 0.52), radius: 0.12 };
            let rail = &[bar];
            s.fit(rail)?;
            s.record();
            for _ in 0..48 {
                s.step(1. / 240., &[], rail, Vec3::ZERO)?;
            }
            Ok(s.points()[0].z - s.points()[4].z)
        };
        assert!(drape(0.)? > 0.05);
        assert!(drape(0.4)? < -0.05);
        Ok(())
    }

    #[test]
    fn fast_constraints_cannot_skip_a_thin_obstacle() {
        let rail = Capsule { name: "rail".into(), a: -Vec3::Y, b: Vec3::Y, radius: 0.04 };
        let contact = Contact::new(&rail, 0.01);
        for y in [0., 1.03] {
            let mut end = vec3(0.5, y, 0.);
            let start = vec3(-0.5, y, 0.);
            assert!(contact.project(start, &mut end).is_some());
            assert!(end.x < 0.5);
            for i in 0..=100 {
                assert!(contact.offset(start.lerp(end, i as f32 / 100.)).length() >= 0.04999);
            }
        }
    }

    #[test]
    fn crossing_layers_keep_their_order_even_on_a_single_step() {
        let start = [Vec3::X, -Vec3::X];
        let mut end = [-Vec3::X, Vec3::X];
        folds(&start, &mut end, &start, &[true, false], 0.02);
        assert!(end[0].x - end[1].x >= 0.039);
    }

    #[test]
    fn contact_limits_a_grip_that_would_go_through_a_rail_or_floor() -> Result<()> {
        let mut s = patch();
        let rail = Capsule { name: "rail".into(), a: vec3(0., -1., 0.4), b: vec3(0., 1., 0.4), radius: 0.06 };
        let start = [s.points()[0], s.points()[4]];
        s.grip(&start, 0.01)?;
        let obstacles = &[rail];
        s.step(1. / 240., &start.map(|p| p - Vec3::Z), obstacles, Vec3::ZERO)?;
        assert!(s.points()[0].z >= 0.4799);
        assert!(s.points()[4].z >= 0.02);
        let mut blocked = patch();
        blocked.grip(&start, 0.01)?;
        blocked.step(1. / 240., &[vec3(0., 0., 0.48), vec3(0.4, 0., 0.02)], obstacles, Vec3::ZERO)?;
        for (a, b) in s.points().iter().zip(blocked.points()) {
            assert!(a.distance(*b) < 0.0001, "{a:?} differs from {b:?}");
        }
        Ok(())
    }

    #[test]
    fn a_buried_obstacle_cannot_pull_the_grip_sideways() -> Result<()> {
        let at = vec3(0.15, 0., -0.10);
        let buried = Capsule { name: "buried".into(), a: at, b: at, radius: 0.03 };
        let pull = |solids: &[Capsule]| -> Result<Vec<Vec3>> {
            let mut s = patch();
            s.grip(&[vec3(0., 0., 0.65)], 0.01)?;
            s.step(1. / 240., &[vec3(0.2, 0., -0.35)], solids, Vec3::ZERO)?;
            Ok(s.points)
        };
        assert_eq!(pull(&[])?, pull(&[buried])?);
        Ok(())
    }

    #[test]
    fn sliding_does_not_retrace_a_shortcut_through_an_obstacle() -> Result<()> {
        let start = vec3(0., 0., 1.);
        let mut s = Sheet::new(vec![start, start + Vec3::Y, start - Vec3::X, start + Vec3::Y - Vec3::X], 2, 1., 0.02, 0.)?;
        let at = vec3(1., 0., 0.5);
        let above = Capsule { name: "above".into(), a: at, b: at, radius: 0.03 };
        s.grip(&[start], 0.01)?;
        s.step(1. / 240., &[vec3(2., 0., -1.)], &[above], Vec3::ZERO)?;
        assert_eq!(s.points()[0], vec3(2., 0., 0.02));
        Ok(())
    }
}
