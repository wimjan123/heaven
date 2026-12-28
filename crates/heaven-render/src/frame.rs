//! Everything a picture needs, as plain data. The renderer keeps nothing of the game between two of these except how things
//! stood last time, and it finds that back by [`Thing::id`].

use std::{collections::HashMap, sync::Arc};

use glam::{Affine3A, Mat4, Vec3};
pub use heaven_asset::camera::{Camera, Lamp, LampKind, Lens};

use crate::{Blending, Canvas, Eyes, Flesh, Hair, ImageId, Ink, Outside, Ripples, Smoke, Soft, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MaterialId(pub u32);

/// What lies under the strokes. Only a trace advances the camera and lighting history.
#[derive(Clone, Debug, Default)]
pub enum Base {
    #[default]
    Trace,
    /// The last trace after the finish and eyes, or opaque black before a trace or after a resize.
    Keep,
    /// RGBA in screen space.
    Clear(Ink),
    Unlit(Scene),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShaderId(pub u32);

/// An unlit picture. Depth runs from zero at the horizon to one at the eye.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub camera: Mat4,
    /// Premultiplied linear RGBA, like the result of the fragment shader.
    pub clear: [f32; 4],
    pub draws: Vec<Unlit>,
}

/// One indexed triangle list, or three procedural vertices for a backdrop.
#[derive(Clone, Debug)]
pub struct Unlit {
    pub shader: ShaderId,
    pub mesh: Option<MeshId>,
    pub data: Arc<[u8]>,
    pub images: [Option<ImageId>; 4],
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub base: Base,
    /// Optional unlit bases for jobs in `canvases`, by target. Jobs still run in list order.
    pub canvas_scenes: HashMap<ImageId, Scene>,
    /// Finished pictures to return through the renderer's readback ring, in order. None means the screen.
    pub readbacks: Vec<Option<ImageId>>,
    pub camera: Camera,
    pub lamps: Vec<Lamp>,
    pub things: Vec<Thing>,
    pub hair: Vec<Hair>,
    /// Things and hair with these numbers, from one up to another, and how much of them is gone, from 0 to 1. Whoever comes too near the
    /// eye goes softly. Her shadow stays.
    pub fades: Vec<(std::ops::Range<u64>, f32)>,
    /// Things with these numbers, from one up to another, are on somebody one looks through. What of them stands around the head is not
    /// drawn, see [`heaven_asset::pack::MeshPart::around`]. Shadows and mirrors keep all of it.
    pub viewers: Vec<std::ops::Range<u64>>,
    /// Things with these numbers leave the view of the camera, and how much of them is gone, from 0 to 1. Let it glide over half a second.
    /// They get lighter as a whole and without a grain, while their shadow and the light that they throw back stay as they are. Of 1,
    /// nothing is drawn. DLSS only, and the others show them like `fades`.
    pub leaving: Vec<(std::ops::Range<u64>, f32)>,
    /// Bone matrices of everybody behind each other. A [`Bend`] points into it.
    pub bones: Vec<Affine3A>,
    /// How much of each wrinkle every face shows, [`WRINKLES`] numbers for each of them. A [`Bend`] points into it.
    pub wrinkles: Vec<f32>,
    pub hazes: Vec<Haze>,
    /// Steam, smoke and breath.
    pub smoke: Vec<Smoke>,
    pub dust: Vec<Dust>,
    /// The spots among `lamps` whose beam is seen in smoke, by number.
    pub beams: Vec<u32>,
    /// What the cages of swinging cloth do, everybody behind each other: from, to and a turn, as heaven-anim makes them.
    pub shifts: Vec<[[f32; 4]; 3]>,
    /// Light from outside, where no surface is. With a `dome` it makes that brighter or darker.
    pub sky: Vec3,
    /// A texture with the whole sky around. Its middle looks along Y and its right half along X.
    pub dome: Option<std::sync::Arc<str>>,
    pub fog: Option<Fog>,
    /// Another number than in the last picture means that the hour or the weather is suddenly another one, so nothing of the old light
    /// may stay.
    pub jumps: u32,
    /// Time and weather. With `None`, the renderer uses `sky` and `dome`.
    pub outside: Option<Outside>,
    /// What blows at the clothes and the hair of whoever is stood in the picture next, in metres a second.
    pub wind: Vec3,
    pub rain: Option<Rain>,
    /// Snow in the air, each field by itself.
    pub flakes: Vec<crate::Flakes>,
    /// How much snow lies on people who stand under the open sky: on their hair, brows, shoulders and sleeves. 0 is none and 1 is minutes
    /// in a storm. It stays where it lies when they move.
    pub powder: f32,
    /// What somebody who goes by does to the water.
    pub ripples: Option<Ripples>,
    /// Ground that gives way: snow outside, and a cushion inside.
    pub soft: Vec<Soft>,
    /// Skin that gives way to what is firm around it.
    pub flesh: Vec<Flesh>,
    pub finish: Finish,
    pub eyes: Eyes,
    /// What stands over the picture, the first one at the bottom.
    pub words: Vec<Stroke>,
    /// How those lie over each other and over the picture.
    pub blending: Blending,
    /// Pictures of their own that are drawn first, in this order, so that a material or a later one can show them.
    pub canvases: Vec<Canvas>,
    /// For what moves by itself, such as water and a flame.
    pub seconds: f32,
    /// This picture does not follow the last one, so nothing of it may shine through.
    pub cut: bool,
    /// The shot that a cut goes to soon. Say it in every picture from about a second before, and leave it out when no cut comes.
    pub next: Option<Next>,
    /// The camera, geometry and lighting are fixed apart from [`crate::Renderer::repaint`].
    /// Lets Own accumulate subpixel detail for longer. Leave false during animation or lighting changes.
    pub stationary: bool,
    /// Refit moving ray geometry every frame, even in wide shots. For small casts,
    /// stale self-shadows cost more in image quality than staggered refits save.
    pub refit_each_frame: bool,
    /// Somebody who is loaded and not in the picture is at least this many metres away. 0 when nobody can say.
    pub hides: f32,
}

/// A shot that is not on the screen yet. The renderer builds up its history behind the picture. The first picture with this camera and with
/// [`Frame::cut`] then begins with that history, and keeps the light that bounces in the room.
///
/// Everything else in the frame counts for both shots, so what changes at the cut itself still has to settle. Only DLSS does this. Without
/// it, or with [`Frame::outside`] or [`Frame::soft`], a cut begins anew as if nobody said what comes.
///
/// The first one makes a second history on the card, which takes tens of milliseconds. Say one while the program starts.
#[derive(Clone, Debug, Default)]
pub struct Next {
    /// Where the camera will stand at the cut. It may move, as long as it does not leap.
    pub camera: Camera,
    /// [`Frame::fades`] for this camera. What has left its view by then is in here with 1.
    pub fades: Vec<(std::ops::Range<u64>, f32)>,
}

/// How much of a thing is gone, as a share of 255.
pub(crate) fn gone(fades: &[(std::ops::Range<u64>, f32)], id: u64) -> u32 {
    fades.iter().find(|it| it.0.contains(&id)).map_or(0, |it| share(it.1))
}

pub(crate) fn share(gone: f32) -> u32 {
    (gone.clamp(0.0, 1.0) * 255.0) as u32
}

impl Frame {
    /// Takes over whoever stands in another frame, so that several people can be worked out at the same time, each in a frame of her own.
    pub fn take_people(&mut self, from: &mut Self) {
        let (bones, shifts, wrinkles) = (self.bones.len() as u32, self.shifts.len() as u32, self.wrinkles.len() as u32);
        self.things.extend(from.things.drain(..).map(|mut it| {
            if let Some(bend) = &mut it.bend {
                bend.first += bones;
                bend.cage = bend.cage.map(|it| it + shifts);
                bend.wrinkles = bend.wrinkles.map(|it| it + wrinkles);
            }
            it
        }));
        self.hair.append(&mut from.hair);
        self.bones.append(&mut from.bones);
        self.shifts.append(&mut from.shifts);
        self.wrinkles.append(&mut from.wrinkles);
        self.flesh.append(&mut from.flesh);
        self.viewers.append(&mut from.viewers);
    }

    pub fn clear_people(&mut self) {
        (self.things.clear(), self.hair.clear(), self.bones.clear(), self.shifts.clear(), self.wrinkles.clear(), self.flesh.clear(), self.viewers.clear());
    }
}

/// Specks that hang in the air of a room and are seen where a lamp shines on them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dust {
    pub middle: Vec3,
    pub half: Vec3,
    /// Radians around Z.
    pub yaw: f32,
    /// How many in a cubic metre, and how far across each is in metres.
    pub many: f32,
    pub size: f32,
    /// How far all of them went by now.
    pub drift: Vec3,
    pub bright: f32,
    pub color: Vec3,
}

/// It falls wherever the sky is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rain {
    /// Metres a second, the wind included.
    pub fall: Vec3,
    /// How far all of it went through [`Rain::BOX`] so far, the box around the eye that it repeats in.
    pub went: Vec3,
    /// Streaks in a cubic metre.
    pub many: f32,
    /// Drops that burst on a square metre in a second.
    pub landing: f32,
}

impl Rain {
    /// Metres. shaders/rain.slang has the same.
    pub const BOX: Vec3 = Vec3::new(40.0, 40.0, 18.0);
}

/// Haze that far things sink into. It has a light of its own and needs no lamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    pub color: Vec3,
    /// How fast light dies in it, for each metre at `height`.
    pub thick: f32,
    /// How fast it thins out for each metre up.
    pub fall: f32,
    pub height: f32,
    /// Metres before it begins.
    pub start: f32,
    /// It never hides more than this share.
    pub most: f32,
    /// Optional elevation range `[low, high]` (in `dir.z`) across which a static sky dome fades out of fog when `outside` is `None`.
    pub dome_horizon: Option<[f32; 2]>,
}

impl Default for Fog {
    fn default() -> Self {
        Self { color: Vec3::ZERO, thick: 0.0, fall: 0.0, height: 0.0, start: 0.0, most: 1.0, dome_horizon: None }
    }
}

/// An upright column of mist that lamps shine through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Haze {
    /// The middle of its foot.
    pub at: Vec3,
    pub radius: f32,
    pub height: f32,
    /// How much light it catches in a metre.
    pub density: f32,
    pub color: Vec3,
}

#[derive(Clone, Debug)]
pub struct Thing {
    /// The same number for the same thing in every picture.
    pub id: u64,
    pub shape: ShapeId,
    pub place: Affine3A,
    /// One for each part of the shape.
    pub materials: Vec<MaterialId>,
    pub bend: Option<Bend>,
    /// The person we look through sees no own head, but it still throws a shadow.
    pub seen: bool,
    pub shadow: bool,
    /// Part of a performer, or something one carries. Some lamps only shine on these.
    pub person: bool,
}

/// How something on bones stands: where its matrices begin in [`Frame::bones`], one for each bone of the shape.
#[derive(Clone, Copy, Debug)]
pub struct Bend {
    pub first: u32,
    /// For cloth that swings, where its cage begins in [`Frame::shifts`].
    pub cage: Option<u32>,
    /// Where the wrinkles of this face begin in [`Frame::wrinkles`]. A body or a coat has none.
    pub wrinkles: Option<u32>,
}

pub use heaven_asset::WRINKLES;

/// Colour curve applied at the end of the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Curve {
    /// Blender AgX with medium high contrast in `assets/agx.heav`.
    #[default]
    Agx,
    /// ACES 1.3 film curve in `assets/film.heav`.
    Film,
}

/// From light to a picture on a screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    pub curve: Curve,
    /// Multiplies all light. 1 shows a white wall in 1 candela a square metre as white.
    pub exposure: f32,
    pub bloom: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub vignette: f32,
    pub tint: Vec3,
    pub grain: f32,
}

impl Default for Finish {
    fn default() -> Self {
        Self { curve: Curve::Agx, exposure: 1.0, bloom: 0.04, contrast: 1.0, saturation: 1.0, vignette: 0.0, tint: Vec3::ONE, grain: 0.0 }
    }
}
