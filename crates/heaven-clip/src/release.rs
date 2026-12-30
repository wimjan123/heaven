//! Bake the time between grips, including shared contact, catches and transfers.
//! Callers supply physical shapes, scene tracks and collision geometry.
use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{
    Human, Place, Posed,
    clear::{BodyPart, BodyShape},
    prop::Marks,
};
use heaven_tumble::{About, BodySpec, Capsule, Lay, Solids, Support, simulate, solve_toss};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

/// Target for an aimed ballistic toss (`"support": {"toss": ...}`).
#[derive(Clone, Debug)]
pub struct TossSpec {
    pub target: String,
    pub max_speed: f32,
}

/// How a staged prop is physically supported according to `montage.json`.
#[derive(Clone, Debug)]
pub struct StagedSupport {
    pub support: Support,
    pub toss: Option<TossSpec>,
}

/// Roam::staged moves this exact room actor to the staged part's
/// transform. Its triangles are the body itself, even if the room still
/// has its previous pose during a directed beat.
pub fn owns_actor(part: &str, actor: &str) -> bool {
    part == actor || part.strip_suffix("_0") == Some(actor)
}

/// Classifies a prop entry from `montage.json` into its explicit support state.
pub fn classify_staged(prop: &Value, fixed: bool) -> StagedSupport {
    if let Some(held) = prop.get("held").and_then(Value::as_str) {
        let support = if held.ends_with(".foot_l") || held.ends_with(".foot_r") { Support::Attached } else { Support::Held };
        return StagedSupport { support, toss: None };
    }
    if prop.get("on").is_some() || prop.get("repeat").is_some() || prop.get("carries").is_some() || fixed {
        return StagedSupport { support: Support::Attached, toss: None };
    }
    if let Some(sup) = prop.get("support") {
        if let Some(word) = sup.as_str() {
            let support = match word {
                "plant" => Support::Planted,
                "lean" => Support::Leaning,
                "attached" => Support::Attached,
                _ => Support::Rest,
            };
            return StagedSupport { support, toss: None };
        }
        if let Some(obj) = sup.as_object() {
            if obj.contains_key("hang") {
                return StagedSupport { support: Support::Attached, toss: None };
            }
            if let Some(toss) = obj.get("toss") {
                let (target, max_speed) = if let Some(s) = toss.as_str() {
                    (s.to_owned(), 18.0)
                } else {
                    (
                        toss.get("to").and_then(Value::as_str).unwrap_or_default().to_owned(),
                        toss.get("max_speed").and_then(Value::as_f64).unwrap_or(18.0) as f32,
                    )
                };
                return StagedSupport { support: Support::Rest, toss: Some(TossSpec { target, max_speed }) };
            }
        }
    }
    // Default for all loose props: Rest (never an implicit static escape hatch).
    StagedSupport { support: Support::Rest, toss: None }
}

/// Builds kinematic body capsules (trunk, head, thighs, shins) from `heaven_anim::clear::BodyShape`.
/// Hands and forearms are excluded here because millimeter hand contacts are resolved separately.
pub fn body_capsules(who: &str, human: &Human, posed: &Posed) -> Vec<Capsule> {
    let body = BodyShape::of(human, posed, Marks::default());
    let mut out = Vec::new();
    for (idx, (part, pill)) in body.pills().iter().enumerate() {
        let label = match part {
            BodyPart::Trunk => "trunk",
            BodyPart::Head => "head",
            BodyPart::Thigh(0) => "left thigh",
            BodyPart::Thigh(_) => "right thigh",
            BodyPart::Shin(0) => "left shin",
            BodyPart::Shin(_) => "right shin",
            _ => continue,
        };
        if pill.from.is_finite() && pill.to.is_finite() && pill.radius.is_finite() && pill.radius > 0.0 {
            out.push(Capsule { name: format!("{who} {label} #{idx}"), a: pill.from, b: pill.to, radius: pill.radius });
        }
    }
    out
}

/// Keep the grip open while the arms can still deflect a loose body.
pub fn obstacles(who: &str, human: &Human, posed: &Posed) -> Vec<Capsule> {
    let mut caps = body_capsules(who, human, posed);
    for (side, arm) in human.arm.iter().enumerate() {
        let shoulder = posed.bone(arm.root).at;
        let elbow = posed.bone(arm.middle).at;
        let wrist = posed.bone(arm.end).at;
        // Keep the grip open. The fingers catch the prop at the handover.
        caps.push(Capsule { name: format!("{who} arm {side}"), a: shoulder, b: elbow, radius: 0.055 });
        caps.push(Capsule { name: format!("{who} forearm {side}"), a: elbow, b: elbow.lerp(wrist, 0.65), radius: 0.045 });
    }

    caps
}

#[derive(Deserialize)]
struct Pickup {
    name: String,
    at: usize,
    until: usize,
}

#[derive(Deserialize)]
struct Release {
    name: String,
    first: usize,
    last: usize, // exclusive
    place: Option<String>,
    source: Option<String>,
    continues: Option<String>,
    handover: Option<String>,
    pickup: Option<Pickup>,
    catch: Option<String>,
    speed: Option<[f32; 3]>,
    spin: Option<[f32; 3]>,
}

struct Flight {
    release: Release,
    body: BodySpec,
    catch: Option<Lay>,
    parts: Vec<(usize, Lay)>,
    next: Vec<usize>,
    path: Vec<Lay>,
}

fn world(row: [f32; 7], origin: Place) -> Lay {
    let [x, y, z, a, b, c, d] = row;
    let local = Place::new(Vec3::new(x, -y, z) / 100., Quat::from_xyzw(-a, b, -c, d).normalize());
    let place = local.within(&origin);
    Lay::new(place.at, place.turn)
}

fn local(lay: Lay, origin: Place) -> [f32; 7] {
    let place = Place::new(lay.at, lay.turn).against(&origin);
    let p = place.at * 100.;
    let q = place.turn.normalize();
    [p.x, -p.y, p.z, -q.x, q.y, -q.z, q.w]
}

fn between(frames: &[Vec<Capsule>], frame: f32) -> Vec<Capsule> {
    let i = (frame as usize).min(frames.len() - 1);
    let Some(next) = frames.get(i + 1) else { return frames[i].clone() };
    let w = frame.fract();
    let mut out = frames[i].clone();
    for (j, cap) in out.iter_mut().enumerate() {
        if let Some(to) = next.get(j).filter(|x| x.name == cap.name).or_else(|| next.iter().find(|x| x.name == cap.name)) {
            cap.a = cap.a.lerp(to.a, w);
            cap.b = cap.b.lerp(to.b, w);
        }
    }
    out
}

// Only skip through sleep while no moving limb can touch the object.
// Bound a capsule's whole sweep between pictures in the resting prop's axes.
fn can_touch(body: &BodySpec, lay: Lay, before: &[Capsule], now: &[Capsule]) -> bool {
    let local = |point: Vec3| lay.turn.inverse() * (point - lay.at) - body.about.middle;
    now.iter().enumerate().any(|(i, cap)| {
        let old = before.get(i).filter(|c| c.name == cap.name).or_else(|| before.iter().find(|c| c.name == cap.name)).unwrap_or(cap);
        let half = body.about.half + Vec3::splat(cap.radius.max(old.radius) + 0.002);
        let points = [old.a, old.b, cap.a, cap.b].map(local);
        let lo = points.into_iter().fold(Vec3::INFINITY, Vec3::min);
        let hi = points.into_iter().fold(Vec3::NEG_INFINITY, Vec3::max);
        !lo.cmpgt(half).any() && !hi.cmplt(-half).any()
    })
}

// Only once contact is made does the hand raise the prop. Carry the change of
// grip through BOTH meshes of the handover, in world space, about the prop.
fn follow(rows: &mut [[f32; 7]], origin: Place, visible: Range<usize>, blend: Range<usize>, staged: Lay, actual: Lay) -> Result<()> {
    let displacement = actual.at - staged.at;
    ensure!(displacement.length() <= 0.65, "pickup out of reach by {:.2} m", displacement.length());
    let rotation = actual.turn * staged.turn.inverse();
    for (frame, row) in rows.iter_mut().enumerate().take(visible.end).skip(visible.start) {
        let w = ((frame - blend.start) as f32 / blend.len().max(1) as f32).min(1.);
        let remaining = 1. - w * w * (3. - 2. * w);
        let turn = Quat::IDENTITY.slerp(rotation, remaining);
        let old = world(*row, origin);
        let at = staged.at + displacement * remaining + turn * (old.at - staged.at);
        *row = local(Lay::new(at, turn * old.turn), origin);
    }
    Ok(())
}

/// A branch transition is stored after the last story beat. A motionless
/// object at both ends of that transition must keep the original contact
/// pose, even if somebody knocks it over later in the story.
fn resting_bridges(plan: &Value, rows: &mut [[f32; 7]]) -> Result<()> {
    let count = rows.len();
    let frame = |value: &Value| -> Result<usize> {
        let i = value.as_u64().context("missing bridge frame")? as usize;
        ensure!(i < count, "bridge frame out of bounds");
        Ok(i)
    };
    for bridge in plan["bridges"].as_array().into_iter().flatten() {
        let beat = |name: &str| -> Result<&Value> {
            let at = bridge[name].as_u64().context("invalid bridge beat")? as usize;
            plan["beats"].get(at).context("missing bridge beat")
        };
        let a = frame(&beat("from")?["out"])?;
        let b = frame(&beat("to")?["in"])?;
        let start = frame(&bridge["in"])?;
        let end = frame(&bridge["out"])?;
        ensure!(start <= end, "reversed bridge");
        let pose = rows[a];
        // The conversion to and from scene axes may round a resting
        // coordinate to the adjacent float on the first frame.
        let still = rows[start..=end].iter().all(|row| row.iter().zip(rows[start]).all(|(&x, y)| x >= y.next_down() && x <= y.next_up()));
        if still && rows[b] == pose && a > 0 && rows[a - 1] == pose && rows.get(b + 1) == Some(&pose) {
            rows[start..=end].fill(pose);
        }
    }
    Ok(())
}

/// Physical shape and the offset of the first visible part from its origin.
pub struct Shape {
    pub about: About,
    pub first_offset: Vec3,
    pub fixed: bool,
}

pub type Track = Vec<[f32; 7]>;
type Groups = BTreeMap<usize, Vec<Flight>>;

/// All releases in a plan share one copy of each affected track.
pub struct Bake<'a> {
    plan: &'a Value,
    origin: Place,
    fps: f32,
    places: BTreeMap<String, Groups>,
    baked: BTreeMap<usize, Track>,
    settling: bool,
}

/// Identify pieces to exclude from the static world during a simulation interval.
pub struct Moving<'a> {
    tracks: &'a [Value],
    active: &'a [Flight],
}

impl Moving<'_> {
    pub fn contains(&self, matches: impl Fn(&Value, Vec3) -> bool) -> bool {
        self.active.iter().any(|flight| {
            let original = flight.path.first().unwrap_or(&flight.body.from);
            flight.parts.iter().any(|(idx, offset)| matches(&self.tracks[*idx], offset.within(original).at))
        })
    }
}

impl<'a> Bake<'a> {
    /// Read the original staging, even on a repeated bake.
    pub fn prepare(
        json: &'a Value,
        props: &Value,
        origin: Place,
        fps: f32,
        frames: usize,
        shape: &mut dyn FnMut(&str) -> Result<Shape>,
        track: &dyn Fn(&Value) -> Result<Track>,
    ) -> Result<Self> {
        ensure!(fps.is_finite() && fps >= 1., "invalid frame rate");
        let releases: Vec<Release> = serde_json::from_value(json["releases"].clone())?;
        let tracks = json["props"].as_array().context("missing props")?;
        let index = |name: &str| {
            let key = format!("{name}_0");
            tracks.iter().position(|row| row["name"] == key).with_context(|| format!("missing {key}"))
        };
        let sample = |idx: usize, frame: usize| -> Result<Lay> {
            let rows = track(&tracks[idx])?;
            ensure!(!rows.is_empty(), "empty prop track");
            let row = rows[frame.min(rows.len() - 1)];
            ensure!(row[2] >= json["below"].as_f64().unwrap_or(-2500.) as f32, "{} absent at {frame}", tracks[idx]["name"]);
            Ok(world(row, origin))
        };
        let initial = json["place"].as_str().context("missing place")?.to_owned();
        let mut places: BTreeMap<String, BTreeMap<usize, Vec<Flight>>> = BTreeMap::new();
        for release in releases {
            let Release { ref name, first, last, .. } = release;
            ensure!(last > first && last <= frames + 1, "invalid release window for {name}");
            let spec = &props[name];
            let meta = shape(spec["shape"].as_str().context("missing shape")?)?;
            let class = classify_staged(spec, meta.fixed);
            ensure!(class.support == Support::Rest, "{name} cannot be attached and free");
            let primary = index(name)?;
            let at = |idx, frame| -> Result<Lay> {
                let part = sample(idx, frame)?;
                Ok(Lay::new(part.point(-meta.first_offset), part.turn))
            };
            let base = at(primary, first)?;
            let parts = tracks
                .iter()
                .enumerate()
                .filter(|(_, row)| row["name"].as_str().and_then(|n| n.rsplit_once('_')).is_some_and(|(key, _)| key == name))
                .map(|(i, _)| Ok((i, sample(i, first)?.within(&base.inverse()))))
                .collect::<Result<_>>()?;
            let mut from = base;
            let mut speed = origin.turn * Vec3::from(release.speed.unwrap_or_default());
            let mut spin = origin.turn * Vec3::from(release.spin.unwrap_or_default());
            let mut catch = None;
            if let Some(toss) = class.toss {
                let giver = release.source.as_deref().context("toss needs a source")?;
                let receiver = release.catch.as_deref().context("toss needs a catch")?;
                ensure!(props[receiver]["held"] == toss.target && first > 0, "invalid handover for {name}");
                from = at(index(giver)?, first)?;
                let target = at(index(receiver)?, last)?;
                let time = (last - first) as f32 / fps;
                speed = solve_toss(from.point(meta.about.heart), target.point(meta.about.heart), time, toss.max_speed)?;
                spin = (target.turn * from.turn.inverse()).to_scaled_axis() / time;
                catch = Some(target);
            } else if let Some(giver) = &release.source {
                let idx = index(giver)?;
                from = at(idx, first)?;
                if first > 0 && (release.speed.is_none() || release.spin.is_none()) {
                    let previous = at(idx, first - 1)?;
                    if release.speed.is_none() {
                        speed = (from.point(meta.about.heart) - previous.point(meta.about.heart)) * fps;
                    }
                    if release.spin.is_none() {
                        spin = (from.turn * previous.turn.inverse()).to_scaled_axis() * fps;
                    }
                }
            }
            let mut next = Vec::new();
            if let Some(pickup) = &release.pickup {
                ensure!(pickup.at >= last && pickup.at <= pickup.until && pickup.at < usize::MAX, "invalid pickup for {name}");
                index(&pickup.name)?;
                for (i, row) in tracks.iter().enumerate() {
                    if row["name"].as_str().and_then(|n| n.rsplit_once('_')).is_some_and(|(key, _)| key == pickup.name) {
                        next.push(i);
                    }
                }
            }
            let body = BodySpec { about: meta.about, from, speed, spin };
            let groups = places.entry(release.place.clone().unwrap_or_else(|| initial.clone())).or_default();
            groups.entry(first).or_default().push(Flight { release, body, catch, parts, next, path: Vec::new() });
        }
        // A track may be released, picked up and released again in the same scene.
        // Apply all windows to one copy of the original before publishing it.
        let mut baked = BTreeMap::new();
        for flight in places.values().flat_map(|groups| groups.values().flatten()) {
            for &idx in flight.parts.iter().map(|(i, _)| i).chain(&flight.next) {
                if let std::collections::btree_map::Entry::Vacant(slot) = baked.entry(idx) {
                    let mut rows = track(&tracks[idx])?;
                    ensure!(!rows.is_empty(), "empty prop track");
                    if rows.len() == 1 {
                        rows.resize(frames + 1, rows[0]);
                    }
                    slot.insert(rows);
                }
            }
        }

        Ok(Self { plan: json, origin, fps, places, baked, settling: false })
    }

    pub fn places(&self) -> Vec<String> {
        self.places.keys().cloned().collect()
    }

    /// Each change starts a new interval. The terrain callback receives the interval's
    /// first frame so it can include the obstacles present at that time.
    pub fn settle(
        &mut self,
        place: &str,
        changes: impl IntoIterator<Item = usize>,
        people_at: impl Fn(usize) -> Vec<Capsule>,
        terrain: impl Fn(usize, Vec3, Vec3, &Moving, &mut Vec<[Vec3; 3]>) -> Result<()>,
    ) -> Result<()> {
        ensure!(!self.settling, "previous simulation failed");
        let mut groups = self.places.remove(place).context("unknown or already settled place")?;
        self.settling = true;
        let changes: BTreeSet<_> = changes.into_iter().collect();
        let (json, origin, fps, baked) = (self.plan, self.origin, self.fps, &mut self.baked);
        let tracks = json["props"].as_array().context("missing props")?;
        let mut continuations = BTreeMap::new();
        // Start and stop bodies on their own frames. An object already on the
        // table is still a movable obstacle when a second object lands on it.
        let mut active: Vec<Flight> = Vec::new();
        while let Some((start, mut group)) = groups.pop_first() {
            for flight in &mut group {
                if let Some(old) = &flight.release.continues {
                    let (lay, speed, spin) = continuations.remove(&flight.release.name).with_context(|| format!("no end state for {old} at {start}"))?;
                    flight.body.from = lay;
                    flight.body.speed = speed;
                    flight.body.spin = spin;
                }
            }
            active.append(&mut group);
            if active.is_empty() {
                continue;
            }
            let until = active.iter().map(|f| f.release.last).chain(groups.keys().next().copied()).min().unwrap();
            let until = changes.range(start + 1..until).next().copied().unwrap_or(until);
            let frames = (until - start).min((fps * 4.) as usize);
            let bodies: Vec<_> = active.iter().map(|f| f.body.clone()).collect();
            let obstacles: Vec<_> = (start..=start + frames).map(&people_at).collect();
            let seconds = frames as f32 / fps;
            let mut tris = Vec::new();
            let mut low = Vec3::INFINITY;
            let mut high = Vec3::NEG_INFINITY;
            for body in &bodies {
                let at = body.from.at;
                let end = at + body.speed * seconds;
                let pad = Vec3::splat(body.about.half.length() + 0.5);
                low = low.min(at.min(end) - pad - Vec3::Z * 3.);
                high = high.max(at.max(end) + pad);
            }

            terrain(start, low, high, &Moving { tracks, active: &active }, &mut tris)?;
            let result = simulate(&bodies, &Solids::from_triangles(tris), seconds, fps, &|t| between(&obstacles, t * fps))?;
            // An unsteady object gets another simulation interval. Only
            // extend a still pose through time once every body has support.
            let mut resume = start + frames;
            if result.settled.iter().all(|&rest| rest) && resume < until {
                let mut previous = obstacles.last().unwrap().clone();
                while resume < until {
                    let next = people_at(resume + 1);
                    if bodies.iter().zip(&result.lays).any(|(body, path)| can_touch(body, path[frames], &previous, &next)) {
                        break;
                    }
                    previous = next;
                    resume += 1;
                }
            }
            let until = resume;
            for (i, flight) in active.iter_mut().enumerate() {
                let Release { ref name, first, last, .. } = flight.release;
                let path = &result.lays[i];
                let end = path[frames];
                let prior = path[frames - 1];
                let heart = flight.body.about.heart;
                let (speed, spin) = if result.settled[i] {
                    (Vec3::ZERO, Vec3::ZERO)
                } else {
                    ensure!(end.at.z >= low.z, "{name} fell below the collision world at {:?}", end.at);
                    ((end.point(heart) - prior.point(heart)) * fps, (end.turn * prior.turn.inverse()).to_scaled_axis() * fps)
                };
                flight.path.extend_from_slice(&path[..frames]);
                flight.path.resize(until - first, end);
                if until < last {
                    flight.body.from = end;
                    flight.body.speed = speed;
                    flight.body.spin = spin;
                    continue;
                }
                flight.path.push(end);
                let path = &flight.path;
                if let Some(target) = flight.catch {
                    let miss = end.at.distance(target.at);
                    ensure!(miss <= 0.035, "{name} misses the catch by {:.1} cm", miss * 100.);
                }
                if let Some(next) = &flight.release.handover {
                    continuations.insert(next.clone(), (end, speed, spin));
                }
                for &(idx, offset) in &flight.parts {
                    let rows = baked.get_mut(&idx).unwrap();
                    let stop = last + usize::from(flight.catch.is_some() || flight.release.handover.is_some());
                    ensure!(rows.len() >= stop, "{name} incomplete track");
                    for frame in first..stop {
                        let lay = offset.within(&path[frame - first]);
                        rows[frame] = local(lay, origin);
                    }
                    if let Some(pickup) = &flight.release.pickup {
                        if pickup.name != *name {
                            follow(rows, origin, last..pickup.at + 1, last..pickup.until, path[0], end)?;
                        }
                    } else if flight.catch.is_none() && flight.release.handover.is_none() {
                        // The planner pads a visible interval for interpolation. Keep
                        // its last physical pose right up to the first hidden sample.
                        let below = json["below"].as_f64().unwrap_or(-2500.) as f32;
                        for row in rows.iter_mut().skip(stop).take_while(|r| r[2] >= below) {
                            *row = local(offset.within(&end), origin);
                        }
                    }
                }
                if let Some(pickup) = &flight.release.pickup {
                    for &idx in &flight.next {
                        let rows = baked.get_mut(&idx).unwrap();
                        follow(rows, origin, pickup.at..pickup.until, last..pickup.until, path[0], end)?;
                    }
                }
            }
            active.retain(|f| f.release.last > until);
            if !active.is_empty() {
                groups.entry(until).or_default();
            }
        }

        self.settling = false;
        Ok(())
    }

    /// Only publish tracks after every location has been simulated.
    pub fn finish(mut self) -> Result<BTreeMap<usize, Track>> {
        ensure!(!self.settling && self.places.is_empty(), "unsettled locations");
        for rows in self.baked.values_mut() {
            resting_bridges(self.plan, rows)?;
        }
        Ok(self.baked)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec3;
    use heaven_asset::prop::Hull;
    use heaven_tumble::Material;

    #[test]
    fn tracks_use_the_mark_and_centimetres_on_mirrored_axes() {
        let origin = Place::new(vec3(11., 4., 1.), Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        let raw = [100., 200., 30., 0.6, 0., 0., 0.8];
        let lay = world(raw, origin);
        assert!(lay.at.distance(vec3(13., 5., 1.3)) < 1e-5);
        for (a, b) in local(lay, origin).into_iter().zip(raw) {
            assert!((a - b).abs() < 1e-4);
        }
    }

    #[test]
    fn moving_the_floor_or_changing_release_speed_changes_the_landing() {
        let drop = |height, speed| {
            let at = |x, y| vec3(x, y, height);
            let floor = Solids::from_triangles([[at(-5., -4.), at(5., -4.), at(0., 5.)]]);
            let about = About::from_hulls(&[(&Hull::Box(Vec3::splat(0.05)), Lay::default())], 1., Material::Wood.feel(), None).unwrap();
            let body = BodySpec { about, from: Lay::new(Vec3::Z, Quat::IDENTITY), speed: Vec3::X * speed, spin: Vec3::ZERO };
            let result = simulate(&[body], &floor, 1.5, 30., &|_| vec![]).unwrap();
            assert!(result.settled[0]);
            result.lays[0].last().unwrap().at
        };
        let low = drop(0., 0.);
        assert!((low.z - 0.05).abs() < 0.005);
        assert!((drop(0.4, 0.).z - low.z - 0.4).abs() < 0.005);
        assert!(drop(0., 1.).x > low.x + 0.3);
    }

    #[test]
    fn a_limb_crossing_a_resting_prop_between_frames_wakes_it() {
        let about = About::from_hulls(&[(&Hull::Box(vec3(0.5, 0.05, 0.02)), Lay::default())], 1., Material::Wood.feel(), None).unwrap();
        let body = BodySpec { about, from: Lay::default(), speed: Vec3::ZERO, spin: Vec3::ZERO };
        let lay = Lay::new(Vec3::X, Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        let arm = |x| Capsule { name: "arm".into(), a: vec3(x, 0.4, 0.), b: vec3(x, 0.4, 0.3), radius: 0.05 };
        assert!(!can_touch(&body, lay, &[arm(0.)], &[arm(0.8)]));
        assert!(can_touch(&body, lay, &[arm(0.8)], &[arm(1.2)]));
    }

    #[test]
    fn a_choice_keeps_resting_props_from_its_own_time() {
        let plan = serde_json::json!({
            "beats": [{"in": 0, "out": 3}, {"in": 5, "out": 8}],
            "bridges": [{"from": 1, "to": 0, "in": 15, "out": 18}]
        });
        let mut rows = [[1.; 7]; 19];
        rows[10..].fill([2.; 7]);
        rows[15][2] = 2_f32.next_up();
        let mut crosses = rows;
        crosses[16] = [3.; 7];
        resting_bridges(&plan, &mut crosses).unwrap();
        assert_eq!(crosses[16], [3.; 7]);
        let mut moving = rows;
        moving[7] = [3.; 7];
        resting_bridges(&plan, &mut rows).unwrap();
        assert_eq!(rows[11], [2.; 7]);
        assert_eq!(rows[15..], [[1.; 7]; 4]);
        let before = moving;
        resting_bridges(&plan, &mut moving).unwrap();
        assert_eq!(moving, before);
    }

    #[test]
    fn pickup_carries_the_actual_landing_into_the_grip() {
        let origin = Place::new(Vec3::ZERO, Quat::IDENTITY);
        let mut rows = [[0., 0., 0., 0., 0., 0., 1.]; 6];
        let landed = Lay::new(Vec3::X * 0.2, Quat::IDENTITY);
        follow(&mut rows, origin, 2..5, 2..4, Lay::default(), landed).unwrap();
        assert_eq!(rows.map(|r| r[0]), [0., 0., 20., 10., 0., 0.]);
    }

    #[test]
    fn a_transfer_inherits_the_previous_velocity_and_pose() -> Result<()> {
        let plan = serde_json::json!({
            "place":"room", "props":[{"name":"a_0"},{"name":"b_0"}],
            "releases":[{"name":"a","first":0,"last":3,"speed":[1,0,0],"handover":"b"},
                        {"name":"b","first":3,"last":7,"continues":"a"}]
        });
        let props = serde_json::json!({"a":{"shape":"box"},"b":{"shape":"box"}});
        let prepare = || {
            Bake::prepare(
                &plan,
                &props,
                Place::new(Vec3::ZERO, Quat::IDENTITY),
                30.,
                7,
                &mut |_| {
                    Ok(Shape {
                        about: About::from_hulls(&[(&Hull::Box(Vec3::splat(0.05)), Lay::default())], 1., Material::Wood.feel(), None)?,
                        fixed: false,
                        first_offset: Vec3::ZERO,
                    })
                },
                &|_| Ok(vec![[0., 0., 100., 0., 0., 0., 1.]]),
            )
        };
        let mut bake = prepare()?;
        let intervals = std::cell::RefCell::new(Vec::new());
        bake.settle(
            "room",
            [5],
            |_| vec![],
            |frame, _, _, moving, _| {
                let name = if frame < 3 { "a_0" } else { "b_0" };
                assert!(moving.contains(|row, _| row["name"] == name));
                intervals.borrow_mut().push(frame);
                Ok(())
            },
        )?;
        assert_eq!(intervals.into_inner(), [0, 3, 5]);
        let rows = bake.finish()?;
        assert_eq!(rows[&0][3], rows[&1][3]);
        assert!(rows[&1][6][0] > rows[&1][3][0] + 8.);
        assert!(rows[&1][6][2] < rows[&1][3][2]);
        let mut failed = prepare()?;
        assert!(failed.settle("room", [], |_| vec![], |_, _, _, _, _| anyhow::bail!("missing geometry")).is_err());
        assert!(failed.finish().is_err());
        Ok(())
    }
}
