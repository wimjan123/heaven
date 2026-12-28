//! Material kicked up by a moving contact. Sample at regular time intervals along the
//! path so the density of a trail is independent of the frame rate.
use glam::{Vec2, Vec3};
use heaven_asset::Puff;

/// One source in world space. A dry contact has zero density.
#[derive(Clone, Copy, Debug, Default)]
pub struct Jet {
    pub at: Vec3,
    pub velocity: Vec3,
    /// Initial radius in metres and optical density per metre.
    pub radius: f32,
    pub density: f32,
    /// 0 stays airborne, 1 falls under full gravity.
    pub weight: f32,
}

impl Jet {
    fn between(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            at: self.at.lerp(to.at, t),
            velocity: self.velocity.lerp(to.velocity, t),
            radius: mix(self.radius, to.radius),
            density: mix(self.density, to.density),
            weight: mix(self.weight, to.weight),
        }
    }
}

struct Sample {
    id: u64,
    jet: Jet,
    age: f64,
    settled: bool,
    ticks: u32,
}

/// One stream. Use a distinct source number for each moving contact, and
/// start a fresh stream when loading a saved position.
#[derive(Default)]
pub struct Spray {
    samples: Vec<Sample>,
    last: Option<Jet>,
    part: f64,
    serial: u32,
}

const RATE: f32 = 30.0;
const LIFE: f32 = 0.6;
/// Give launch, collision and expiry the same microsecond of clock tolerance.
/// Frame durations arrive rounded to f32 even when accumulated in f64.
const CLOCK_EPSILON: f32 = 1e-6;
/// Collision probes are measured from launch, independent of render boundaries.
const PROBES: f32 = 240.0;

impl Spray {
    /// Advance the stream, even after the contact leaves the surface. The wind
    /// and the speed of the jet are in metres per second. Impacts settle on the ground.
    pub fn step(&mut self, seconds: f32, source: u16, jet: Option<Jet>, wind: Vec3, floor: impl Fn(Vec2) -> f32) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let jet = jet.filter(|j| {
            j.density.is_finite()
                && j.density > 0.0
                && j.radius.is_finite()
                && j.radius > 0.0
                && j.at.is_finite()
                && j.velocity.is_finite()
                && j.weight.is_finite()
        });
        let last = self.last;
        self.last = jet;
        if last.is_some() && jet.is_none() {
            // Never stretch the last plume across a break in contact.
            self.serial = self.serial.wrapping_add(13) / 7 * 7;
        }
        if seconds > LIFE {
            self.samples.clear();
            self.part = 0.0;
            return;
        }
        let span = f64::from(seconds) * f64::from(RATE);
        self.part += span;
        while self.part >= 1.0 - f64::from(CLOCK_EPSILON * RATE) {
            self.part = (self.part - 1.0).max(0.0);
            if let Some(now) = jet {
                let jet = last.unwrap_or(now).between(now, (1.0 - self.part / span).clamp(0.0, 1.0) as f32);
                // Seven new points plus the previous endpoint fit a volume of eight.
                let n = u64::from(self.serial);
                let id = (u64::from(source) << 42) | ((n / 7) << 10) | (n % 7 + 1);
                self.serial = self.serial.wrapping_add(1);
                self.samples.push(Sample { id, jet, age: self.part / f64::from(RATE) - f64::from(seconds), settled: false, ticks: 0 });
            }
        }
        self.samples.retain_mut(|sample| {
            sample.age += f64::from(seconds);
            if sample.age >= f64::from(LIFE - CLOCK_EPSILON) {
                return false;
            }
            // The analytic advance combines whole probes until one of them
            // touches the floor. Never restart the probe clock at a frame boundary.
            let ticks = ((sample.age + f64::from(CLOCK_EPSILON)) * f64::from(PROBES)) as u32;
            let steps = ticks - sample.ticks;
            if steps == 0 {
                return true;
            }
            sample.ticks = ticks;
            let dt = steps as f32 / PROBES;
            let p = &mut sample.jet;
            if sample.settled {
                p.density *= (-dt * 22.0).exp();
                return true;
            }
            let weight = p.weight.clamp(0.0, 1.0);
            let drag = 5.0 - 4.0 * weight;
            let terminal = wind - Vec3::Z * (9.81 * weight / drag);
            let start = p.at;
            let relative = p.velocity - terminal;
            let travel = |t: f32| -(-t * drag).exp_m1() / drag;
            let position = |t: f32| start + terminal * t + relative * travel(t);
            p.at = position(dt);
            p.velocity -= relative * (travel(dt) * drag);
            // Fast grains can cross a small ridge between two rendered frames.
            let under = |i: u32| {
                let at = position(i as f32 / PROBES);
                at.z < floor(at.truncate())
            };
            if let Some(hit) = (1..=steps).find(|&i| under(i)) {
                let (mut lo, mut hi) = ((hit - 1) as f32 / steps as f32, hit as f32 / steps as f32);
                for _ in 0..10 {
                    let u = (lo + hi) / 2.0;
                    let at = position(dt * u);
                    if at.z < floor(at.truncate()) {
                        hi = u;
                    } else {
                        lo = u;
                    }
                }
                p.at = position(dt * lo);
                p.at.z = floor(p.at.truncate());
                sample.settled = true;
                p.density *= (-dt * (1.0 - lo) * 22.0).exp();
            }
            true
        });
    }

    pub fn puffs(&self) -> impl Iterator<Item = Puff> + '_ {
        self.samples
            .iter()
            .map(|sample| {
                let jet = sample.jet;
                let gone = sample.age as f32;
                let age = gone / LIFE;
                let radius = jet.radius + gone * (0.6 - 0.35 * jet.weight.clamp(0.0, 1.0));
                let thick = jet.density * ((1.0 - age) * jet.radius / radius).powi(2);
                Puff { id: sample.id, at: jet.at, radius, thick, gone, age }
            })
            .scan(None::<Puff>, |previous, now| {
                let from = previous
                    .replace(now)
                    .filter(|p| {
                        // Slots 1..=7 contain new samples. Only consecutive groups
                        // of an unbroken stream share an endpoint in slot zero.
                        p.id & 1023 == 7 && now.id & 1023 == 1 && (p.id >> 10) + 1 == now.id >> 10
                    })
                    .map(|p| Puff { id: now.id - 1, ..p });
                Some(from.into_iter().chain([now]))
            })
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ridge_between_pictures_catches_the_stream() {
        let run = |hz: u32| {
            let mut s = Spray::default();
            let jet = Jet { at: Vec3::Z * 0.025, velocity: Vec3::X * 12.0, density: 4.0, weight: 1.0, radius: 0.1 };
            let floor = |p: Vec2| (0.03 - (0.25 - p.x).abs() * 0.25).max(0.0);
            s.step(1.0 / RATE, 7, Some(jet), Vec3::ZERO, floor);
            for _ in 0..hz / 6 {
                s.step(1.0 / hz as f32, 7, None, Vec3::ZERO, floor);
            }
            s.puffs().next().unwrap().at.x
        };
        assert!((0.22..0.23).contains(&run(30)));
        assert!((run(30) - run(144)).abs() < 0.001);
    }

    #[test]
    fn zero_density_breaks_the_trail() {
        let mut s = Spray::default();
        for density in [4.0, 0.0, 4.0] {
            s.step(1.0 / RATE, 7, Some(Jet { density, radius: 0.1, ..Jet::default() }), Vec3::ZERO, |_| 0.0);
        }
        let groups = s.puffs().map(|p| p.id >> 10).collect::<Vec<_>>();
        assert_eq!(groups.len(), 2);
        assert_ne!(groups[0], groups[1]);
    }

    #[test]
    fn a_short_hop_uses_the_arc_and_a_new_contact_starts_a_new_plume() {
        let run = |hz: u32| {
            let mut s = Spray::default();
            let jet = Jet { velocity: Vec3::new(12.0, 0.0, 0.1), density: 4.0, weight: 1.0, radius: 0.1, ..Jet::default() };
            s.step(1.0 / RATE, 7, Some(jet), Vec3::ZERO, |_| 0.0);
            for _ in 0..hz / 15 {
                s.step(1.0 / hz as f32, 7, None, Vec3::ZERO, |_| 0.0);
            }
            s.step(1.0 / RATE, 7, Some(jet), Vec3::ZERO, |_| 0.0);
            let trail = s.puffs().collect::<Vec<_>>();
            assert_ne!(trail[0].id >> 10, trail[1].id >> 10);
            assert!((0.23..0.25).contains(&trail[0].at.x));
            trail[0].at.x
        };
        assert!((run(30) - run(120)).abs() < 0.001);
    }

    #[test]
    fn emission_and_joined_endpoints_agree_after_ten_seconds() {
        let run = |hz: u32| {
            let mut s = Spray::default();
            let jet = Jet { at: Vec3::Z * 5.0, velocity: Vec3::X * 12.0, density: 4.0, weight: 1.0, radius: 0.1 };
            for _ in 0..10 * hz {
                s.step(1.0 / hz as f32, 3, Some(jet), Vec3::ZERO, |_| 0.0);
            }
            assert_eq!(s.serial, 300);
            let trail = s.puffs().collect::<Vec<_>>();
            assert!(trail.chunk_by(|a, b| a.id >> 10 == b.id >> 10).all(|p| p.len() <= 8));
            for pair in trail.windows(2).filter(|p| p[0].id >> 10 != p[1].id >> 10) {
                assert_eq!(pair[0].at, pair[1].at);
            }
            trail
        };
        let slow = run(30);
        for hz in 20..=360 {
            let fast = run(hz);
            assert_eq!(fast.len(), slow.len(), "{hz} Hz");
            for (p, q) in slow.iter().zip(fast) {
                assert_eq!(p.id, q.id);
                assert!(p.at.distance(q.at) < 0.001, "at {hz} Hz: {p:?} {q:?}");
            }
        }
    }

    #[test]
    fn moving_contact_leaves_a_trail_that_falls_and_disperses() {
        let run = |hz: u32| {
            let mut s = Spray::default();
            for i in 1..=hz {
                let jet = Jet { at: Vec3::X * (i as f32 / hz as f32), velocity: Vec3::Z, density: 4.0, weight: 1.0, radius: 0.1 };
                s.step(1.0 / hz as f32, 3, Some(jet), Vec3::Y, |_| 0.0);
            }
            let trail = s.puffs().collect::<Vec<_>>();
            assert_eq!(trail.iter().filter(|p| p.id & 1023 != 0).count(), 18);
            assert!(trail.iter().all(|p| p.at.z >= 0.0 && p.age < 1.0));
            assert!(trail.iter().any(|p| p.at.y > 0.005 && p.at.z > 0.01));
            assert!(trail.first().unwrap().thick < 0.01);
            assert!(trail.last().unwrap().thick > 1.0);
            s.step(0.7, 3, None, Vec3::ZERO, |_| 0.0);
            assert!(s.puffs().next().is_none());
            trail
        };
        let slow = run(30);
        for p in run(144) {
            if let Some(other) = slow.iter().find(|it| it.id == p.id) {
                assert!(other.at.distance(p.at) < 0.003, "{other:?} {p:?}");
            }
        }
    }
}
