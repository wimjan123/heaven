use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use super::MeshPart;

/// `kind: "blocks"`. Something that never bends, cut into blocks of at most 65,535 points. Each block holds itself at every
/// level of detail, as clusters of at most 128 triangles. Two blocks that touch keep the same points along their border at
/// every level, so nothing opens between them.
///
/// Blobs, those of all blocks behind each other: `points` [`BlockPoint`], `clusters` [`Cluster`], `groups` [`Group`], `refs`
/// u16 (the points of each cluster), `triangles` u8x4 (three numbers in the points of its cluster, and the part of the block),
/// and `rays` u16 (three points for each triangle that rays meet). In a block the coarsest things come first. So the first
/// rows of each blob are the block without its fine levels.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Blocks {
    pub stamp: String,
    pub parts: Vec<MeshPart>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Block {
    /// A point lies at `origin` plus its three numbers times `step`, in metres.
    pub origin: [f32; 3],
    pub step: f32,
    pub uv_at: [f32; 2],
    pub uv_step: [f32; 2],
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Which parts of the mesh it has.
    pub parts: Vec<u32>,
    /// Where its rows begin in each blob.
    pub first: Rows,
    /// From the finest to the coarsest.
    pub levels: Vec<Level>,
    pub cuts: Vec<Cut>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rows {
    pub points: u32,
    pub clusters: u32,
    pub groups: u32,
    pub refs: u32,
    pub triangles: u32,
    pub rays: u32,
}

/// What has to be there to show a block down to this level.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Level {
    /// Everything is there whose simpler form would be off by more than this, in metres.
    pub error: f32,
    pub rows: Rows,
}

/// The triangles that rays meet, all at one distance from the finest shape.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cut {
    pub error: f32,
    /// The coarsest level that still has its points.
    pub level: u32,
    /// First row in the `rays` of the block and how many, for each part of the block.
    pub parts: Vec<[u32; 2]>,
}

/// 20 bytes for a point: 21 bits for each axis, the normal, the place on the texture, and where that runs.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct BlockPoint {
    pub at: [u32; 2],
    pub normal: u32,
    pub uv: u32,
    /// The tangent as an angle around the normal in the upper 15 bits of the low half, the hand in its lowest bit.
    pub tangent: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Cluster {
    pub middle: [f32; 3],
    pub radius: f32,
    pub refs: u32,
    pub triangles: u32,
    /// Points and triangles, a byte each.
    pub counts: [u8; 4],
    /// The group it was simplified with, and the group it came from or [`Cluster::ORIGINAL`].
    pub group: u16,
    pub from: u16,
}

impl Cluster {
    pub const ORIGINAL: u16 = u16::MAX;
}

/// Clusters that become simpler together. A cluster is shown when simplifying its group would show, and the step it came from
/// does not.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Group {
    pub middle: [f32; 3],
    pub radius: f32,
    pub error: f32,
}
