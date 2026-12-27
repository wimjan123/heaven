//! People and things on the card, under good light.

use std::{collections::BTreeMap, sync::Arc};

use anyhow::Result;
use glam::{Affine3A, Vec2, Vec3};
use heaven_anim::{Human, LEFT, Posed, RIGHT, bed::Bed, clear::HandShape, hold::Finger, prop::Marks};
use heaven_asset::{Grounds, Lamp, LampKind, pack};
use heaven_clip::scene::{Moment, Played};
use heaven_gpu::Gpu;
use heaven_render::{
    Bend, Curve, FIRM, Finish, Firm, Flesh, Frame, MaterialId, RenderConfig, Renderer, Settle, ShapeId, Soft, Thing, clod, cores, dust, engine_assets_dir,
    firm, scatter,
};

use crate::{
    figure::{Figure, Stuff, mesh},
    paint::Picture,
    thing::{self, Part},
    view::Shot,
};

pub struct Stage {
    gpu: Gpu,
    /// Only gone after [`Stage::close`].
    renderer: Renderer,
    size: [u32; 2],
    /// The shape of everybody, and what she is made of.
    people: Vec<(ShapeId, Vec<MaterialId>)>,
    props: Vec<Vec<(Part, ShapeId, MaterialId)>>,
    ground: (ShapeId, MaterialId),
    gives: Option<Gives>,
    /// Skin gives way to what somebody touches. Without that one sees where her bones alone put it.
    pub flesh: bool,
}

/// Ground that gives way, in small squares for a close picture and in larger ones for everybody.
struct Gives {
    near: Bed,
    far: Bed,
    clod: ShapeId,
    color: Vec3,
}

/// Metres of a square of both.
const SQUARES: [f32; 2] = [0.002, 0.008];

/// The number of the ground in every picture, and of the first of all people.
const GROUND: u64 = 1;
const PEOPLE_FROM: u64 = 100;

/// Metres from a joint of a hand, or from a mouth, within which something firm may touch the skin.
const REACH: f32 = 0.05;

/// Along which line each bone carries the flesh around it. A skull has none.
pub fn lines(human: &Human) -> Vec<Option<[Vec3; 2]>> {
    let at = |bone: usize| human.still.bones()[bone].at;
    let many = human.still.bones().len();
    let mut out: Vec<Option<[Vec3; 2]>> = (0..many)
        .map(|bone| {
            let next: Vec<Vec3> = (0..many).filter(|it| human.skeleton.parent(*it as u16) == Some(bone as u16)).map(at).collect();
            (!next.is_empty()).then(|| [at(bone), next.iter().sum::<Vec3>() / next.len() as f32])
        })
        .collect();
    for side in [LEFT, RIGHT] {
        let shape = HandShape::of(human, &human.still, side);
        for finger in Finger::ALL {
            for (pill, bone) in shape.finger(finger).iter().rev().zip(human.fingers[side][finger.index()].iter().rev()) {
                out[usize::from(*bone)] = Some([pill.from, pill.to]);
            }
        }
    }
    out[usize::from(human.head())] = None;
    out
}

/// Everything firm within reach of somebody's hands and lips.
pub fn touched(played: &Played, moment: &Moment, human: &Human, marks: Marks, posed: &Posed) -> Vec<Firm> {
    let at = |bone: u16| posed.bone(bone).at;
    let mut spots: Vec<Vec3> =
        [LEFT, RIGHT].iter().flat_map(|side| human.fingers[*side].iter().flatten().chain([&human.arm[*side].end])).map(|it| at(*it)).collect();
    spots.push(at(human.head()) + human.turned(posed, human.head()) * marks.mouth);
    let all = moment.props.iter().enumerate().flat_map(|(index, pose)| {
        let sheet = played.props.sheet(index);
        firm(sheet, move |joint, piece| match piece {
            Some(piece) => pose.pieces.get(piece).copied().unwrap_or(pose.place).matrix(),
            None => pose.part(sheet, joint).matrix(),
        })
    });
    // From a joint to the nearest place in a box around the hull.
    let near = |it: &Firm| {
        let (half, back) = (it.hull.half(), it.place.inverse());
        spots.iter().any(|spot| {
            let there = back.transform_point3(*spot);
            there.distance(there.clamp(-half, half)) < REACH
        })
    };
    all.filter(near).take(FIRM).collect()
}

fn look(kind: &str, values: &[(&str, &[f32])]) -> pack::Material {
    pack::Material { kind: kind.into(), values: values.iter().map(|(name, it)| ((*name).into(), it.to_vec())).collect(), ..Default::default() }
}

/// Skin, hair and clothes, so that two people are not the same one twice.
const PEOPLE: [[[f32; 3]; 4]; 3] = [
    [[0.560, 0.325, 0.235], [0.012, 0.009, 0.008], [0.060, 0.085, 0.120], [0.030, 0.030, 0.034]],
    [[0.640, 0.400, 0.300], [0.075, 0.030, 0.014], [0.210, 0.070, 0.055], [0.045, 0.030, 0.022]],
    [[0.300, 0.155, 0.100], [0.008, 0.008, 0.009], [0.180, 0.165, 0.120], [0.020, 0.020, 0.022]],
];

fn worn(who: usize, stuff: Stuff) -> pack::Material {
    let [skin, hair, cloth, boot] = &PEOPLE[who % PEOPLE.len()];
    let times = |by: [f32; 3]| [skin[0] * by[0], skin[1] * by[1], skin[2] * by[2]];
    match stuff {
        Stuff::Skin => look("flesh", &[("color", skin), ("rough", &[0.46]), ("specular", &[0.42]), ("scatter", &[1.3]), ("bumps", &[0.45])]),
        Stuff::Lips => look("flesh", &[("color", &times([0.86, 0.52, 0.56])), ("rough", &[0.34]), ("specular", &[0.45]), ("scatter", &[1.0])]),
        Stuff::Nail => look("flesh", &[("color", &times([1.10, 0.98, 1.00])), ("rough", &[0.20]), ("specular", &[0.60]), ("scatter", &[0.5])]),
        Stuff::NailEdge => look("flesh", &[("color", &[0.72, 0.64, 0.56]), ("rough", &[0.30]), ("specular", &[0.50]), ("scatter", &[0.4])]),
        Stuff::Eye => look("plain", &[("color", &[0.66, 0.64, 0.62]), ("rough", &[0.10])]),
        Stuff::Iris => look("plain", &[("color", &[0.030, 0.022, 0.016]), ("rough", &[0.06])]),
        Stuff::Hair => look("fabric", &[("color", hair), ("rough", &[0.7]), ("fuzz", &[0.35]), ("felt", &[0.9]), ("thread", &[0.4])]),
        Stuff::Cloth => look("fabric", &[("color", cloth), ("weave", &[4.0]), ("thread", &[1.5]), ("fuzz", &[0.3]), ("rough", &[0.9])]),
        Stuff::Trousers => look("fabric", &[("color", &[0.026, 0.028, 0.034]), ("weave", &[1.0]), ("thread", &[0.8]), ("fuzz", &[0.12]), ("rough", &[0.85])]),
        Stuff::Boot => look("plain", &[("color", boot), ("rough", &[0.42]), ("specular", &[0.45])]),
    }
}

/// Steel is heavy, cloth is limp, and everything else is painted, each thing in a colour of its own.
fn made_of(index: usize, prop: &heaven_asset::Prop) -> pack::Material {
    const PAINTS: [[f32; 3]; 4] = [[0.46, 0.035, 0.030], [0.74, 0.70, 0.60], [0.045, 0.200, 0.300], [0.560, 0.360, 0.060]];
    if prop.is_limp() {
        return look("fabric", &[("color", &PAINTS[(index + 2) % 4]), ("thread", &[0.6]), ("weave", &[1.0]), ("fuzz", &[0.2])]);
    }
    if prop.weight() / thing::volume(prop).max(1e-9) > 1800.0 {
        return look("metal", &[("color", &[0.70, 0.70, 0.71]), ("rough", &[0.26]), ("tarnish", &[0.12]), ("dents", &[0.02])]);
    }
    look("plain", &[("color", &PAINTS[index % 4]), ("rough", &[0.48]), ("specular", &[0.5])])
}

/// What ground looks like, by its name in `assets/grounds.json`, and the colour of its dust. One that nobody drew yet looks like dry earth.
fn earth(name: &str) -> (pack::Material, Vec3) {
    let (kind, values): (&str, &[(&str, &[f32])]) = match name {
        "powder_snow" | "packed_snow" => ("snow", &[]),
        "wet_sand" => ("earth", &[("wet", &[0.85]), ("uneven", &[0.06])]),
        "mud" => ("earth", &[("wet", &[0.9]), ("color", &[0.27, 0.185, 0.115]), ("clods", &[0.8]), ("uneven", &[0.2]), ("mixed", &[0.15])]),
        "soil" | "turf" => ("earth", &[("wet", &[0.25]), ("color", &[0.21, 0.145, 0.095]), ("clods", &[0.6]), ("uneven", &[0.2])]),
        "cushion" => ("fabric", &[("color", &[0.30, 0.32, 0.36]), ("fuzz", &[0.2])]),
        _ => ("earth", &[]),
    };
    let color = if kind == "snow" { Vec3::splat(0.85) } else { Vec3::new(0.45, 0.34, 0.22) };
    (look(kind, values), color)
}

impl Stage {
    /// `patience` is how many pictures lie on top of each other for each one, which takes the noise away.
    pub fn open(played: &Played, size: [u32; 2], patience: u32) -> Result<Self> {
        let mut gpu = Gpu::new(None)?;
        let mut renderer = Renderer::with_config(&mut gpu, RenderConfig::new(size, Settle::Patience(patience.max(1))))?;
        let mut people: Vec<(ShapeId, Vec<MaterialId>)> = Vec::new();
        for (who, it) in played.people.iter().enumerate() {
            let materials: Vec<MaterialId> = Stuff::ALL.iter().map(|stuff| renderer.material(worn(who, *stuff))).collect();
            // Two people of the same size share one shape.
            let same = |other: &usize| {
                let other = &played.people[*other];
                other.marks == it.marks && other.human.skeleton.names() == it.human.skeleton.names() && other.human.still.bones() == it.human.still.bones()
            };
            let shape = match (0..who).find(same) {
                Some(other) => people[other].0,
                None => {
                    let blobs = Figure::of(&it.human, it.marks).blobs(&it.human)?;
                    let shape = renderer.shape(&mut gpu, &it.name, &blobs, materials.clone())?;
                    renderer.flesh(&gpu, shape, &cores(&blobs, &lines(&it.human))?)?;
                    shape
                }
            };
            people.push((shape, materials));
        }
        let mut props = Vec::new();
        // The same sheet twice is one shape twice.
        let mut known: BTreeMap<usize, Vec<ShapeId>> = BTreeMap::new();
        for index in 0..played.props.len() {
            let sheet = played.props.sheet(index);
            let material = renderer.material(made_of(index, sheet));
            let same = (0..index).find(|it| played.props.sheet(*it) == sheet);
            let mut all = Vec::new();
            for (number, part) in thing::parts(sheet).into_iter().enumerate() {
                let shape = match same.and_then(|it| known.get(&it)) {
                    Some(shapes) => shapes[number],
                    None => {
                        let count = part.net.triangles.len() as u32 * 3;
                        let parts = vec![pack::MeshPart { slot: "all".into(), count, casts_shadow: true, ..Default::default() }];
                        renderer.shape(&mut gpu, &format!("{} {number}", played.names[index]), &mesh(&part.net, parts, None)?, vec![material])?
                    }
                };
                all.push((part, shape, material));
            }
            known.insert(index, all.iter().map(|it| it.1).collect());
            props.push(all);
        }
        let floor = thing::hull(&heaven_asset::prop::Hull::Box(Vec3::new(9.0, 9.0, 0.05)));
        let count = floor.triangles.len() as u32 * 3;
        let parts = vec![pack::MeshPart { slot: "all".into(), count, casts_shadow: true, ..Default::default() }];
        let (paint, color) = match &played.ground {
            Some(name) => earth(name),
            None => (look("plain", &[("color", &[0.052, 0.054, 0.060]), ("rough", &[0.62]), ("specular", &[0.35])]), Vec3::ZERO),
        };
        let dark = renderer.material(paint);
        let ground = (renderer.shape(&mut gpu, "ground", &mesh(&floor, parts, None)?, vec![dark])?, dark);
        let gives = match &played.ground {
            Some(name) => {
                let kind = Grounds::open(&engine_assets_dir().join("grounds.json"))?.find(name)?;
                let [near, far] = SQUARES.map(|cell| Bed::new(kind, cell).with(&played.contacts));
                Some(Gives { near, far, clod: renderer.shape(&mut gpu, "clod", &clod()?, vec![dark])?, color })
            }
            None => None,
        };
        Ok(Self { gpu, renderer, size, people, props, ground, gives, flesh: true })
    }

    pub fn draw(&mut self, played: &Played, moment: &Moment, shot: &Shot) -> Result<Picture> {
        let mut frame = Frame {
            camera: shot.camera(),
            lamps: lamps(shot),
            sky: Vec3::new(0.105, 0.120, 0.150),
            finish: Finish { curve: Curve::Agx, bloom: 0.02, vignette: 0.12, contrast: 1.04, ..Finish::default() },
            seconds: moment.second,
            cut: true,
            refit_each_frame: true,
            ..Frame::default()
        };
        let thing = |id: u64, shape: ShapeId, place: Affine3A, materials: Vec<MaterialId>| Thing {
            id,
            shape,
            place,
            materials,
            bend: None,
            seen: true,
            shadow: true,
            person: false,
        };
        frame.things.push(thing(GROUND, self.ground.0, Affine3A::from_translation(Vec3::Z * (played.height - 0.05)), vec![self.ground.1]));
        if let Some(gives) = &mut self.gives {
            let bed = if shot.near { &mut gives.near } else { &mut gives.far };
            let dents = Arc::new(bed.at(moment.second).clone());
            let place = Affine3A::from_translation(Vec3::Z * played.height);
            frame.soft.push(Soft { place, ..Soft::new(1 + u64::from(shot.near), dents, vec![GROUND]) });
            let (mut grains, mut puffs) = (Vec::new(), Vec::new());
            let level = |_: Vec2| played.height;
            bed.grains(moment.second, &level, Vec3::ZERO, &mut grains);
            bed.puffs(moment.second, Vec3::ZERO, &mut puffs);
            scatter(&mut frame, &grains, gives.clod, self.size[1]);
            dust(&mut frame, &puffs, gives.color);
        }
        for (who, (shape, materials)) in self.people.iter().enumerate() {
            let first = frame.bones.len() as u32;
            frame.bones.extend(Figure::matrices(&played.people[who].human, &moment.people[who]));
            let bend = Some(Bend { first, cage: None, wrinkles: None });
            let id = PEOPLE_FROM + who as u64;
            frame.things.push(Thing { bend, person: true, ..thing(id, *shape, Affine3A::IDENTITY, materials.clone()) });
            if self.flesh {
                let her = &played.people[who];
                frame.flesh.push(Flesh { on: id, firm: touched(played, moment, &her.human, her.marks, &moment.people[who]) });
            }
        }
        for (index, parts) in self.props.iter().enumerate() {
            for (number, (part, shape, material)) in parts.iter().enumerate() {
                let place = thing::place(played.props.sheet(index), &moment.props[index], part).matrix();
                frame.things.push(thing(1000 * (index as u64 + 1) + number as u64, *shape, place, vec![*material]));
            }
        }
        self.renderer.draw(&mut self.gpu, &frame)?;
        Ok(Picture::of(self.size, &self.renderer.read(&mut self.gpu)?))
    }

    /// Where the skin of somebody was in the last picture, in the order of [`Figure::net`].
    pub fn skin(&mut self, who: usize) -> Result<Vec<Vec3>> {
        self.renderer.read_points(&mut self.gpu, PEOPLE_FROM + who as u64)
    }

    /// Before the card closes.
    pub fn close(self) {
        self.renderer.close(&self.gpu);
    }
}

/// A large soft light from above on one side, a weak one from the other side, and one from behind that draws the edges.
fn lamps(shot: &Shot) -> Vec<Lamp> {
    let camera = shot.camera();
    let (right, up) = (camera.turn * Vec3::X, camera.turn * Vec3::Z);
    let size = shot.wide * if shot.near { 2.6 } else { 0.95 };
    let panel = |way: Vec3, half: f32, light: f32, color: [f32; 3], mirrored: f32| {
        let way = way.normalize();
        let at = shot.at + way * size;
        // Never in the ground.
        let at = at.with_z(at.z.max(0.35));
        let ahead = (shot.at - at).normalize();
        let across = ahead.cross(Vec3::Z).normalize_or(Vec3::X);
        Lamp {
            kind: LampKind::Panel { across: across * half * size, up: across.cross(ahead) * half * size },
            at,
            ahead,
            power: Vec3::from(color) * light * at.distance_squared(shot.at),
            radius: 0.02 * size,
            reach: 60.0,
            shadow: true,
            people_only: false,
            mirrored,
            housing: 0.02,
        }
    };
    vec![
        panel(shot.way * 0.55 - right * 0.70 + up * 0.80, 0.36, 5.6, [1.0, 0.955, 0.90], 1.0),
        panel(shot.way * 0.75 + right * 0.90 + up * 0.12, 0.50, 1.15, [0.86, 0.93, 1.0], 0.6),
        panel(-shot.way * 0.80 + right * 0.55 + up * 0.75, 0.24, 4.2, [0.90, 0.95, 1.0], 1.0),
    ]
}
