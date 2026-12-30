//! What comes out of Unreal and out of Blender. One file for each asset, in Unreal's own units: centimetres, left-handed, X
//! forward, Z up. A mesh out of Blender says `"axes": "engine"` and is in metres, right-handed, Z up.
//! Only `heaven-bake` reads these. See [`crate::blob`] for the container format.
//!
//! `/Game/Cast/BP_Actor` becomes `raw/Game/Cast/BP_Actor.heav`, and another mount keeps its own name, such as
//! `raw/MetaHumanCharacter/...`. A reference to another asset is its package path as text, and an empty text is nothing.
//! Two assets in one package get the object name behind a dot, such as `raw/Game/A/B.C.heav`, unless they share the name.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// In the header of every file, next to its own fields.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    pub kind: String,
    pub source: String,
    /// One value for the exporter and the contents of `depends`. The same in every checkout.
    pub stamp: String,
    /// The packages whose contents decided about this file.
    pub depends: Vec<String>,
    /// Everything it names that has a file of its own, with the object in Unreal. That object is an empty text for what
    /// has no package, such as a material that is made while somebody gets dressed, or a graph.
    pub refs: BTreeMap<String, String>,
}

/// Position, rotation as a quaternion (x, y, z, w) and scale.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub at: [f32; 3],
    pub turn: [f32; 4],
    pub scale: [f32; 3],
}

/// A run of triangles with one material. `first` and `count` count indices.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Section {
    pub slot: String,
    pub material: String,
    pub first: u32,
    pub count: u32,
    pub casts_shadow: bool,
    /// Place of `slot` in `slots`. The materials of a [`Part`] count the same way.
    pub slot_index: u32,
    /// For cloth: the pattern this part follows, or -1 when it only follows the bones.
    pub pattern: i32,
}

/// A material slot. An asset can have more slots than sections.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Slot {
    pub name: String,
    pub material: String,
}

/// Lowest and highest corner.
pub type Bounds = [[f32; 3]; 2];

/// `kind: "mesh"`. The finest shape, never Nanite's fallback.
/// Blobs: `points` f32x3, `normals` f32x3, `tangents` f32x4 (w is the sign of the bitangent), `uv0` to `uv7` f32x2 as far as
/// they exist, `colors` u8x4 in linear RGBA when it has them, `indices` u32.
/// `colors` are what a material gets: the byte through 255, without decoding sRGB. White everywhere is left out.
/// Normals and tangents are already computed where the asset asks Unreal for that. The bitangent is
/// `cross(normal, tangent) * w`. Triangles keep the order of Unreal.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mesh {
    pub source: String,
    pub sections: Vec<Section>,
    pub sockets: Vec<Socket>,
    pub slots: Vec<Slot>,
    pub bounds: Bounds,
    /// Every other property that differs from the default, such as Nanite, the build settings and the shapes to bump into.
    pub settings: serde_json::Value,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Socket {
    pub name: String,
    pub bone: String,
    pub place: Place,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Bone {
    pub name: String,
    /// -1 for the root.
    pub parent: i32,
    /// At rest, against its parent.
    pub rest: Place,
}

/// `kind: "skin"`. A mesh on bones, LOD 0. The blobs of [`Mesh`], and `joints` u16xN with `weights` u16xN, N being
/// `influences`. Joints count in `bones`. Weights of a point add up to 65535.
/// `dna` u8 holds the MetaHuman DNA of a face or a body when the mesh carries one.
/// `imported` u32 is the vertex of the source shape each point came from. Points that were split over a seam share one.
/// The DNA of a face counts its vertices in that order, mesh after mesh, from the first mesh with as many. Bodies are fitted
/// to clothes and no longer match the shapes in their DNA, only the joints.
/// The DNA keeps the axes of MetaHuman, in centimetres and degrees: its vertices are Unreal's as (x, z, y), and the offset of
/// a joint from its parent is Unreal's as (x, -y, z). `morph_points` u32, `morph_moves` f32x3 and `morph_normals`
/// f32x3 are the rows of all `morphs`, one after the other.
/// LOD 0 is the finest one the asset has. The faces of our cast begin at LOD 1 of the MetaHuman, as their slots say.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Skin {
    pub source: String,
    /// `engine` for a mesh in engine coordinates. Empty for Unreal coordinates.
    pub axes: String,
    pub sections: Vec<Section>,
    pub bones: Vec<Bone>,
    pub sockets: Vec<Socket>,
    pub influences: u32,
    pub slots: Vec<Slot>,
    pub bounds: Bounds,
    pub morphs: Vec<Morph>,
    /// Of kind `skeleton`.
    pub skeleton: String,
    /// What cloth and hair bump into. Of kind `object`, a `PhysicsAsset`.
    pub physics: String,
    /// How Unreal reads the DNA: its axes, rotation order and rig settings.
    pub dna: serde_json::Value,
    pub settings: serde_json::Value,
}

/// A shape to blend in. `first` and `count` count the rows of `morph_points`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Morph {
    pub name: String,
    pub first: u32,
    pub count: u32,
}

/// `kind: "skeleton"`. The bones that several meshes and clips share, and the sockets that belong to all of them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Skeleton {
    pub source: String,
    pub bones: Vec<Bone>,
    pub sockets: Vec<Socket>,
    pub settings: serde_json::Value,
}

/// `kind: "texture"`. Blob `texels`: the finest mip, rows from the top, at most 4096 wide.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Texture {
    pub source: String,
    pub width: u32,
    pub height: u32,
    /// `r8`, `rgba8`, `r16`, `rgba16`, `rgba16f`, `r16f`, `rgba32f` or `r32f`. Always RGBA order, never BGRA.
    pub format: String,
    pub srgb: bool,
    /// Unreal's compression setting, such as `TC_Normalmap`.
    pub compression: String,
    pub wrap: [bool; 2],
    /// Unreal turns the green channel of some normal maps around while it compresses.
    pub flip_green: bool,
    /// Pictures behind each other in `texels`, such as the 6 sides of a cube.
    pub slices: u32,
    /// Only for a texture of several tiles (UDIM). Tile 0 is `texels`, tile N is `texelsN`.
    pub tiles: Vec<Tile>,
    /// Such as `Texture2D`, `TextureCube` or `TextureLightProfile` (IES).
    pub class: String,
    /// Every other property that differs from the default, such as brightness and mip settings.
    pub settings: serde_json::Value,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Tile {
    /// UDIM 1001 is 0, 0 and 1012 is 1, 1.
    pub at: [u32; 2],
    pub width: u32,
    pub height: u32,
}

/// `kind: "material"`. All values an instance ends up with, those of its parents included.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Material {
    pub source: String,
    /// From itself up to the base material.
    pub parents: Vec<String>,
    /// `Opaque`, `Masked`, `Translucent`, `Additive`, ...
    pub blend: String,
    pub shading: Vec<String>,
    pub two_sided: bool,
    pub clip: f32,
    pub scalars: BTreeMap<String, f32>,
    pub vectors: BTreeMap<String, [f32; 4]>,
    pub textures: BTreeMap<String, String>,
    pub switches: BTreeMap<String, bool>,
    /// Every texture the base material samples, parameter or not.
    pub samples: Vec<String>,
    /// Static masks: which of R, G, B and A a value uses.
    pub masks: BTreeMap<String, [bool; 4]>,
    /// Parameters of another type, such as a font, by the asset they name.
    pub others: BTreeMap<String, String>,
    /// The subsurface profile of skin, eyes and teeth. Of kind `object`.
    pub profile: String,
    /// Every other property that differs from the default.
    pub settings: serde_json::Value,
}

/// `kind: "graph"`. The nodes of a base material `/Game/M_X` are in `/Game/M_X.graph`. A material function has only this file,
/// under its own name. A function that only changes values of another one has a `parent` and no nodes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Graph {
    pub source: String,
    pub parent: String,
    pub nodes: Vec<Node>,
    /// What feeds each output of the material or the function.
    pub outputs: Vec<Wire>,
    /// Only the output `MaterialAttributes` counts. The others are left over.
    pub uses_attributes: bool,
    /// The remarks Epic wrote around the nodes.
    pub notes: Vec<Note>,
    pub settings: serde_json::Value,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Node {
    /// Without `MaterialExpression` in front, such as `Multiply` or `Custom`.
    pub class: String,
    pub name: String,
    pub inputs: Vec<Wire>,
    pub outputs: Vec<Port>,
    /// The graph of a `MaterialFunctionCall`.
    pub function: String,
    /// What differs from the default of the class, by Unreal's names. `node:12` is another node of this graph, such as the
    /// `Declaration` of a `NamedRerouteUsage`. The code of a `Custom` node is in here.
    pub properties: serde_json::Value,
    pub at: [f32; 2],
}

/// One output of a node. `mask` such as `r` or `rgb` says which channels it gives, and an empty one gives all.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Port {
    pub name: String,
    pub mask: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Wire {
    /// The input this wire goes into.
    pub name: String,
    /// The node it comes from, or -1 when nothing is connected. The value is then in the properties of the node.
    pub node: i32,
    pub output: u32,
    pub output_name: String,
    pub mask: String,
    /// A value typed in at an output of the material, as Unreal writes it.
    pub constant: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub text: String,
    pub at: [f32; 2],
    pub size: [f32; 2],
}

/// One group of strands. Blobs, with `gN_` in front for group N: `points` f32x3, `radius` f32 for each point in centimetres,
/// `first` u32 for each curve with one more at the end, `root_uv` f32x2 for each curve, `clump` u32 for each curve when it has
/// them. The guides of the simulation are `gN_guide_points` and `gN_guide_first`.
/// Only when the source has them: `gN_color` f32x4, `gN_roughness` and `gN_ao` f32 for each point, `gN_strand` i32 and
/// `gN_closest` i32x3 with `gN_closest_weights` f32x3 (precomputed guides) and `gN_clumps` i32x3 for each curve.
/// `radius` is that of the source. Unreal draws `radius * width / source_width`, times a scale that goes from `root_scale`
/// at the root to `tip_scale` at the tip.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HairGroup {
    pub name: String,
    pub material: String,
    pub curves: u32,
    /// Thickness as Unreal draws it, after its overrides.
    pub width: f32,
    pub root_scale: f32,
    pub tip_scale: f32,
    pub density: f32,
    /// The settings of its simulation, as Unreal names them.
    pub physics: serde_json::Value,
    /// Twice the largest radius in the source.
    pub source_width: f32,
    pub guides: u32,
    /// Guides the source brought along. With 0 Unreal picked them from the strands.
    pub source_guides: u32,
    pub rendering: serde_json::Value,
    pub interpolation: serde_json::Value,
}

/// `kind: "hair"`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hair {
    pub source: String,
    pub groups: Vec<HairGroup>,
    pub slots: Vec<Slot>,
    pub bounds: Bounds,
    pub settings: serde_json::Value,
}

/// One pattern of simulated cloth. Blobs with `pN_` in front: `rest_points` f32x3, `rest_normals` f32x3, `indices` u32,
/// `pattern` f32x2 (flat, in centimetres), `joints` u16xM, `weights` f32xM. Weight maps are `pN_map_<Name>` f32, one a point.
/// A seam has one rest point and several flat ones: `flat_points` u32 gives the rest point of each row of `pattern`, and
/// `flat_indices` u32 are the same triangles in `pattern`. `pN_set_<Name>` u32 are chosen points or faces. With tethers
/// `tether_first` u32 (one more than there are points), `tether_points` u32 and `tether_lengths` f32.
/// A piece that does not swing has a pattern without points, so that pattern N stays piece N.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClothPattern {
    pub joint_count: u32,
    pub maps: Vec<String>,
    pub name: String,
    pub points: u32,
    /// The kind of thing each set counts, such as `SimVertices3D`.
    pub sets: BTreeMap<String, String>,
    /// The bodies that push it. Of kind `object`, a `PhysicsAsset`.
    pub physics: String,
}

/// A part of the wearer that pushes this cloth: a joint, and the line in it from which its skin is measured, all around. The skin is in the blobs
/// `push0_points` f32x3 and `push0_indices`, and so on for the next.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Push {
    pub joint: String,
    pub from: [f32; 3],
    pub to: [f32; 3],
}

/// `kind: "cloth"`. What is drawn has the blobs of [`Skin`]. `proxy_points` u32x4 and `proxy_weights` f32x4 say how a drawn
/// point follows the simulated ones, when the asset has them.
/// `proxy_points` are three rest points and the number of their pattern. `proxy_weights` are the barycentric weights of
/// those three and the distance along the blended normal. `proxy_normals` and `proxy_tangents` f32x4 give in the same way
/// the end of the normal and of the tangent, one long, seen from the point itself. There are `proxies` rows for each drawn
/// point, and `proxy_shares` f32 says how much each counts. `proxy_blend` f32 for each drawn point goes from 0 (follows the
/// cloth) to 1 (follows only the bones).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cloth {
    pub source: String,
    pub sections: Vec<Section>,
    pub bones: Vec<Bone>,
    pub influences: u32,
    pub patterns: Vec<ClothPattern>,
    /// Every property of the simulation config, as Unreal names them. A list with an object for each pattern. `low` and `high`
    /// are the values at 0 and 1 of the weight map `map`, and the first number counts for a single value. `low_int` is the
    /// same value for a property that is a whole number, such as `NumSubsteps`.
    pub config: serde_json::Value,
    pub slots: Vec<Slot>,
    pub proxies: u32,
    /// What pushes it, such as a chin in a collar. Without any it is a skirt or a coat, and hips and legs do. The cloth settles and turns with the
    /// joint of the first, so that is one near where it is sewn on.
    pub pushes: Vec<Push>,
    pub bounds: Bounds,
    pub settings: serde_json::Value,
}

/// `kind: "clip"`. The keys of the source, at its own rate. An additive clip, such as the head motion of a spoken line, still holds
/// whole poses: take off the first pose or the pose at rest, as `AdditiveAnimType` and `RefPoseType` in `settings` say.
/// Blobs: `turns` f32x4, `places` f32x3 and `scales` f32x3, all frames of bone 0 first, and `curves` f32, all
/// frames of curve 0 first.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    pub source: String,
    pub skeleton: String,
    pub fps: f32,
    pub frames: u32,
    pub bones: Vec<String>,
    pub curves: Vec<String>,
    /// Every other property that differs from the default, such as additive or root motion.
    pub settings: serde_json::Value,
}

/// `kind: "sound"`. Blob `samples` i16xC, C being `channels`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub source: String,
    pub rate: u32,
    pub channels: u32,
    pub settings: serde_json::Value,
}

/// `kind: "object"`. Something without arrays, such as a physics asset, a subsurface profile, the binding of hair, or values
/// that several materials share. All of its properties, by Unreal's names.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Object {
    pub source: String,
    pub class: String,
    pub properties: serde_json::Value,
}

/// One component of a person or a place, with where it hangs and everything it overrides.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    /// The actor it belongs to, for a place.
    pub actor: String,
    pub name: String,
    /// The class of the component without its prefix, such as `StaticMeshComponent` or `GroomComponent`.
    pub class: String,
    pub asset: String,
    /// Material for each slot after overrides.
    pub materials: Vec<String>,
    pub parent: String,
    pub socket: String,
    /// Against its parent and socket for a person, in the world for a place.
    pub place: Place,
    pub visible: bool,
    pub casts_shadow: bool,
    /// One place for each instance of an instanced mesh, in the world.
    pub instances: Vec<Place>,
    /// Every other property that differs from the default of its class, by name. A lamp, fog, sky, a decal and the settings of
    /// the picture come with all of theirs.
    pub properties: serde_json::Value,
    /// The material that is drawn over all others, such as the ink on a stocking.
    pub overlay: String,
    /// The part whose pose this one copies.
    pub leader: String,
    /// How hair is fastened to its mesh. Of kind `object`, a `GroomBindingAsset`.
    pub binding: String,
    /// For hair: how each group is drawn here, after what the component changes.
    pub hair: Vec<HairLook>,
    /// For a person: the state each switch must have to wear this, such as `gloveLeft: on`. Empty for what is always worn.
    pub when: BTreeMap<String, String>,
    /// Numbers of each instance for its material, one instance after the other.
    pub instance_values: Vec<f32>,
    /// What Unreal gives its shader for a lamp, after the unit, the cone and the IES profile. For a lamp with a place that is
    /// candela times 10000, because it divides by square centimetres. For the sun it is lux.
    pub brightness: f32,
    /// In the world, for a place.
    pub bounds: Bounds,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HairLook {
    /// 0 keeps the width of the source.
    pub width: f32,
    pub root_scale: f32,
    pub tip_scale: f32,
    /// Of its shadow.
    pub density: f32,
    pub length_scale: f32,
    /// Which of the materials of the part it uses.
    pub slot_index: u32,
}

/// `kind: "person"`. A dressed character as it stands after its dress put everything on.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    pub source: String,
    pub parts: Vec<Part>,
    /// The properties of `UHeavenDress`.
    pub dress: serde_json::Value,
}

/// `kind: "place"`. Every component of every actor in a map, lamps and settings of the picture included.
/// A part without a `name` is the actor itself, with its own class and properties. That is where a `PostProcessVolume` keeps its
/// settings. A `Blueprint` names its file in `asset`. When that is a person, the parts are in the file of the person.
/// Residents are only spawned when the game starts. Their actor names the person in the property `Appearance`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Map {
    pub source: String,
    pub parts: Vec<Part>,
    /// The maps that come in while somebody walks.
    pub levels: Vec<Level>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Level {
    pub map: String,
    pub place: Place,
    pub loaded: bool,
    pub visible: bool,
}
