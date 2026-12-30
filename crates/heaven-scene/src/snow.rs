//! Runners on the snow that one sees. A runner is long and narrow, lies under a foot and glides. A staging and the numbers of a ride both know
//! a smoother ground than the one that is drawn, so whatever glides is laid on the real triangles here: along the highest points under it, and
//! pressed in a little.

use std::{collections::BTreeMap, ops::Deref, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3, vec3};
use heaven_anim::Place as Stands;
use heaven_asset::trail;
use serde::Deserialize;

use crate::{Ground, prints::Gives, solid::Solids, tracks::LONG};

/// The part of a shape that lies on the snow, on its own axes: +Y is ahead, and its base lies at Z 0.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Runner {
    pub from: f32,
    pub until: f32,
    pub half: f32,
}

/// A small round part of a shape that goes into the snow and does not glide, such as the tip of a pole or the basket over it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Point {
    pub at: Vec3,
    pub half: f32,
}

/// All of them that a shape has.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Points {
    pub points: Vec<Point>,
}

/// What a shape has on the snow.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub(crate) enum Under {
    Runner(Runner),
    Points(Points),
}

impl Runner {
    pub fn middle(&self) -> f32 {
        (self.from + self.until) / 2.0
    }
}

/// What every shape has on the snow, by its name in BuildData/Runners.json.
pub(crate) fn shapes(data: &Path) -> Result<BTreeMap<String, Under>> {
    let path = data.join("Runners.json");
    if !trail::exists(&path) {
        return Ok(BTreeMap::new());
    }
    let shapes: BTreeMap<String, Under> = serde_json::from_slice(&trail::read(&path)?).with_context(|| path.display().to_string())?;
    for (shape, under) in &shapes {
        // A mark knows its size in whole millimetres, and no more than this.
        let half = |it: f32| (0.001..=LONG).contains(&it);
        let sane = match under {
            Under::Runner(it) => half(it.half) && it.until - it.from >= 0.002 && it.from.is_finite() && it.until.is_finite(),
            Under::Points(Points { points }) => !points.is_empty() && points.iter().all(|it| half(it.half) && it.at.is_finite()),
        };
        ensure!(sane, "{shape} in {} has nothing that can lie on the ground", path.display());
    }
    Ok(shapes)
}

/// So many spots along a runner, on both of its sides.
const SPOTS: usize = 15;
/// A runner further over the snow than the first is lifted or falls, and from the second on nothing brings it down.
const LIFTED: [f32; 2] = [0.03, 0.09];
/// A runner that leans over more than this against the snow stands on its edge, and stays so.
const EDGED: f32 = 0.12;
/// No snow is steeper than this under one runner, against how it lay.
const STEEP: f32 = 0.15;

pub enum SnowGround {
    Owned(Box<Ground>),
    Shared(Arc<Ground>),
}

impl Deref for SnowGround {
    type Target = Ground;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Owned(g) => g,
            Self::Shared(g) => g,
        }
    }
}

impl SnowGround {
    pub(crate) fn as_mut(&mut self) -> Option<&mut Ground> {
        match self {
            Self::Owned(g) => Some(g),
            Self::Shared(_) => None,
        }
    }
}

pub struct Snow {
    /// The place whose snow this is.
    pub place: String,
    pub ground: SnowGround,
    /// How each piece of it that is snow gives way.
    snow: Vec<Option<Gives>>,
    shapes: BTreeMap<String, Under>,
}

/// The name of a shape without its folders.
pub(crate) fn shape(mesh: &str) -> &str {
    mesh.rsplit('/').next().unwrap_or_default().split('.').next().unwrap_or_default()
}

fn eased([from, to]: [f32; 2], x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Snow {
    pub fn new(data: &Path, kinds: &[Gives], ground: Ground) -> Result<Self> {
        Self::from_ground(data, kinds, SnowGround::Owned(Box::new(ground)))
    }

    pub fn new_shared(data: &Path, kinds: &[Gives], ground: Arc<Ground>) -> Result<Self> {
        Self::from_ground(data, kinds, SnowGround::Shared(ground))
    }

    fn from_ground(data: &Path, kinds: &[Gives], ground: SnowGround) -> Result<Self> {
        let gives = |name: &str| kinds.iter().find(|it| it.has(name)).cloned();
        let snow = (0..ground.solids.len()).map(|it| gives(shape(ground.solids.name(it)))).collect();
        Ok(Self { place: ground.name.clone(), ground, snow, shapes: shapes(data)? })
    }

    pub(crate) fn under(&self, mesh: &str) -> Option<&Under> {
        self.shapes.get(shape(mesh))
    }

    fn runner(&self, mesh: &str) -> Option<Runner> {
        self.under(mesh).and_then(|it| if let Under::Runner(it) = it { Some(*it) } else { None })
    }

    pub fn is_runner(&self, mesh: &str) -> bool {
        self.runner(mesh).is_some()
    }

    /// How high the snow is over or under a point that nobody touched yet, and how far somebody sinks into it. None where something else lies on
    /// top of it.
    pub(crate) fn gives(&self, at: Vec3) -> Option<(f32, f32)> {
        let (high, piece) = crate::prints::high(&self.ground.solids, at)?;
        Some((high, self.snow[piece].as_ref()?.sinks))
    }

    /// Whether a point is right over a runner that lies flat, no more than `beside` metres past its edge, such as a foot in its binding.
    pub(crate) fn carries(&self, mesh: &str, place: &Stands, at: Vec3, beside: f32) -> bool {
        self.runner(mesh).is_some_and(|it| {
            let own = Stands::new(at, Quat::IDENTITY).against(place).at;
            (place.turn * Vec3::Z).z > 0.7 && own.x.abs() < it.half + beside && (it.from..it.until).contains(&own.y) && (-0.05..0.3).contains(&own.z)
        })
    }

    /// The runner that a point is right over, and the nearest one when that goes for two beside each other. Each has its mesh, and where it was
    /// before something laid it on the snow and after.
    pub(crate) fn carrier<'a>(&self, runners: &'a [(&str, Stands, Stands)], at: Vec3, beside: f32) -> Option<&'a (&'a str, Stands, Stands)> {
        let off = |place: &Stands| Stands::new(at, Quat::IDENTITY).against(place).at.x.abs();
        runners.iter().filter(|it| self.carries(it.0, &it.1, at, beside)).min_by(|a, b| off(&a.1).total_cmp(&off(&b.1)))
    }

    /// Where a runner lies when it rests on this snow. None when it does not lie there at all, such as a runner in a hand.
    pub fn lay(&self, mesh: &str, place: Stands) -> Option<Stands> {
        let deep = |piece: usize| self.snow[piece].as_ref().map(|it| it.runners);
        rests(&self.ground.solids, &deep, &self.runner(mesh)?, place).map(|it| it.0)
    }
}

/// Where a runner lies on snow, and how many metres that still is over where it would rest: a runner that lifts comes off bit by bit. `deep` says how far it is pressed into a piece, and none for one that is
/// no snow. None when it does not lie there at all.
pub(crate) fn rests(solids: &Solids, deep: &dyn Fn(usize) -> Option<f32>, runner: &Runner, place: Stands) -> Option<(Stands, f32)> {
    if (place.turn * Vec3::Z).z < 0.7 {
        return None;
    }
    solids.fetch(place.at, 2.0);
    // How high a runner lies on the snow over or under a point.
    let high = |at: Vec3| {
        let (up, down) = (0.5, 0.7);
        let hit = solids.ray(at + Vec3::Z * up, at - Vec3::Z * down, &|it| deep(it).is_none())?;
        Some(at.z + up - hit.share * (up + down) - deep(hit.piece).unwrap_or_default())
    };
    let middle = runner.middle();
    let spots: Vec<Vec3> = (0..SPOTS)
        .flat_map(|it| {
            let along = runner.from + (runner.until - runner.from) * it as f32 / (SPOTS - 1) as f32;
            [-runner.half, runner.half].map(|across| vec3(across, along, 0.0))
        })
        .collect();
    // How far the snow is above each spot of the base.
    let over = |place: &Stands| -> Vec<(Vec3, f32)> {
        spots.iter().filter_map(|spot| Some((*spot, place.point(*spot))).and_then(|(spot, at)| Some((spot, high(at)? - at.z)))).collect()
    };
    let found = over(&place);
    if found.len() < spots.len() * 2 / 3 {
        return None;
    }
    let slope = |of: &dyn Fn(Vec3) -> f32| {
        let mean = found.iter().map(|it| it.1).sum::<f32>() / found.len() as f32;
        found.iter().map(|it| of(it.0) * (it.1 - mean)).sum::<f32>() / found.iter().map(|it| of(it.0).powi(2)).sum::<f32>().max(1e-6)
    };
    let pitch = slope(&|it| it.y - middle).clamp(-STEEP, STEEP);
    let roll = Some(slope(&|it| it.x)).filter(|it| it.abs() < EDGED).unwrap_or(0.0);
    let mut lies = Stands { turn: (place.turn * Quat::from_rotation_x(pitch.atan()) * Quat::from_rotation_y(-roll.atan())).normalize(), ..place };
    let up = over(&lies).iter().map(|it| it.1).fold(f32::NEG_INFINITY, f32::max);
    lies.at.z += up;
    let off = eased(LIFTED, -up);
    (off < 1.0).then(|| (place.blend(&lies, 1.0 - off), (-up).max(0.0) * off))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use glam::Affine3A;

    use super::*;

    /// Snow with a height for each spot, and a branch that hangs over it.
    pub(crate) fn snow(high: impl Fn(f32, f32) -> f32 + Send + Sync + 'static) -> Snow {
        let step = 0.05;
        let bed = move |mesh: &str| -> Option<Vec<[Vec3; 3]>> {
            if mesh.ends_with("Branch") {
                return Some(vec![[vec3(-2.0, -2.0, 0.2), vec3(2.0, -2.0, 0.2), vec3(0.0, 2.0, 0.2)]]);
            }
            let at = |i: i32, j: i32| vec3(i as f32 * step, j as f32 * step, high(i as f32 * step, j as f32 * step));
            Some(
                (-30..30)
                    .flat_map(|i| (-30..30).flat_map(move |j| [[(i, j), (i + 1, j), (i + 1, j + 1)], [(i, j), (i + 1, j + 1), (i, j + 1)]]))
                    .map(|it| it.map(|(i, j)| at(i, j)))
                    .collect(),
            )
        };
        let mut solids = Solids::new(Arc::new(bed));
        for name in ["/Game/Hill/Meshes/Ground", "/Game/Hill/Meshes/Branch"] {
            solids.stand(name, Affine3A::IDENTITY, (Vec3::splat(-2.0), Vec3::splat(2.0)), false);
        }
        solids.ready();
        let ground = Ground { name: "Hill".into(), solids, controls: Vec::new(), loose: Vec::new(), arranged: Vec::new(), start: None };
        let gives = serde_json::from_str(r#"{"ground": "packed_snow", "on": [], "sinks": 0.01, "deepest": 0.02, "runners": 0.004}"#).unwrap();
        Snow {
            place: "Hill".into(),
            snow: vec![Some(gives), None],
            ground: SnowGround::Owned(Box::new(ground)),
            shapes: BTreeMap::from([("Runner".into(), Under::Runner(Runner { from: -0.6, until: 0.7, half: 0.04 }))]),
        }
    }

    const RUNNER: &str = "/Game/Gear/Meshes/Runner";

    #[test]
    fn a_runner_lies_along_the_slope_that_one_sees() {
        let snow = snow(|x, y| 0.03 + 0.05 * y + 0.04 * x);
        let lies = snow.lay(RUNNER, Stands::HERE).unwrap();
        let up = lies.turn * Vec3::Z;
        assert!(up.distance(vec3(-0.04, -0.05, 1.0).normalize()) < 0.003, "{up}");
        assert!((lies.at.z - 0.026).abs() < 0.002, "{}", lies.at);
        let again = snow.lay(RUNNER, lies).unwrap();
        assert!(again.at.distance(lies.at) < 1e-3, "it stays where it lies");
    }

    #[test]
    fn a_runner_rests_on_the_highest_bumps() {
        let snow = snow(|_, y| if (y - 0.3).abs() < 0.06 || (y + 0.4).abs() < 0.06 { 0.02 } else { 0.0 });
        let lies = snow.lay(RUNNER, Stands::HERE).unwrap();
        for y in [0.3, -0.4] {
            let deep = 0.02 - lies.point(vec3(0.0, y, 0.0)).z;
            assert!((-0.012..0.006).contains(&deep), "{deep} m at {y}");
        }
    }

    #[test]
    fn a_foot_is_on_a_runner_only_when_it_is_right_over_one_that_lies_flat() {
        let snow = snow(|_, _| 0.0);
        let on = |place: Stands, foot: Vec3| snow.carries(RUNNER, &place, foot, 0.03);
        assert!(on(Stands::HERE, vec3(0.01, -0.1, 0.12)), "in its binding");
        assert!(!on(Stands::HERE, vec3(0.08, -0.1, 0.09)), "beside it");
        assert!(!on(Stands::HERE, vec3(0.0, 1.1, 0.09)), "before it");
        // Held upright in a hand beside her leg, and on its edge.
        let upright = Stands::new(vec3(0.0, -0.12, 0.7), Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
        assert!(!on(upright, vec3(0.0, 0.0, 0.09)));
        assert!(!on(Stands::new(vec3(0.1, 0.0, 0.1), Quat::from_rotation_y(1.5)), vec3(0.0, 0.0, 0.1)));
        assert!(!snow.carries("/Game/Gear/Meshes/Rod", &Stands::HERE, Vec3::Z * 0.1, 0.03), "no runner at all");
    }

    #[test]
    fn what_is_fixed_on_one_of_two_runners_goes_with_that_one() {
        let snow = snow(|_, _| 0.0);
        let lies = |x: f32, z: f32| Stands::new(vec3(x, 0.0, z), Quat::IDENTITY);
        let both = [(RUNNER, lies(-0.045, 0.02), lies(-0.045, 0.0)), (RUNNER, lies(0.045, 0.02), lies(0.045, 0.01))];
        let on = |at: Vec3| snow.carrier(&both, at, 0.06).map(|it| it.2.at.z);
        assert_eq!([on(vec3(-0.045, -0.1, 0.05)), on(vec3(0.045, -0.1, 0.05)), on(vec3(0.045, 1.2, 0.05))], [Some(0.0), Some(0.01), None]);
    }

    #[test]
    fn a_mistake_in_the_data_is_told_and_not_drawn() {
        let folder = std::env::temp_dir().join(format!("heaven-shapes-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(shapes(&folder).unwrap().is_empty(), "a game without any runners has none");
        let read = |text: &str| {
            std::fs::write(folder.join("Runners.json"), text).unwrap();
            shapes(&folder)
        };
        let good = r#"{"Runner": {"from": -0.6, "until": 0.7, "half": 0.04}, "Pole": {"points": [{"at": [0, 1, 0], "half": 0.03}]}}"#;
        assert_eq!(read(good).unwrap()["Pole"], Under::Points(Points { points: vec![Point { at: Vec3::Y, half: 0.03 }] }));
        for bad in [
            r#"{"Runner": {"from": 0.7, "until": 0.7, "half": 0.04}}"#,
            r#"{"Runner": {"from": 0, "until": 0.7, "half": 9}}"#,
            r#"{"Pole": {"points": [{"at": [0, 1, 0], "half": 0.0004}]}}"#,
            r#"{"Pole": {"points": [{"at": [0, 1, 0], "half": 0.03}], "half": 1}}"#,
            r#"{"Pole": {"points": []}}"#,
            r#"{"Pole": {}}"#,
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        let soft = |runners: f32| format!(r#"{{"Hill": {{"ground": "packed_snow", "on": ["Snow"], "sinks": 0.01, "deepest": 0.02, "runners": {runners}}}}}"#);
        for (runners, sane) in [(0.02, true), (0.03, false), (-0.01, false)] {
            std::fs::write(folder.join("Soft.json"), soft(runners)).unwrap();
            assert_eq!(Gives::open(&folder, "Hill").is_ok(), sane, "{runners}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_runner_in_the_air_or_in_a_hand_stays_there() {
        let snow = snow(|_, _| 0.0);
        assert!(snow.lay(RUNNER, Stands::new(Vec3::Z * 0.14, Quat::IDENTITY)).is_none(), "it still falls");
        assert!(snow.lay(RUNNER, Stands::new(Vec3::ZERO, Quat::from_rotation_x(1.4))).is_none(), "it stands upright");
        assert!(snow.lay("/Game/Gear/Meshes/Rod", Stands::HERE).is_none(), "a pole does not glide");
        // Somebody who edges keeps the runner on its edge.
        let edged = Quat::from_rotation_y(0.4);
        let lies = snow.lay(RUNNER, Stands::new(Vec3::Z * 0.01, edged)).unwrap();
        assert!(lies.turn.angle_between(edged) < 0.01);
    }
}
