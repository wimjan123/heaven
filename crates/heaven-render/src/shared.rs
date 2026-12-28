//! The structs of shaders/frame.slang, byte for byte. A pointer there is an address here.

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct View {
    pub eye: [f32; 3],
    pub near: f32,
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub ahead: [f32; 3],
    pub jitter: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Part {
    pub first: u32,
    pub material: u32,
    /// The first of what rays meet of it.
    pub rays: u32,
    /// One-based slot of the old material in [`Frame::changed`], or zero when this part is unchanged. With [`EARLIER`].
    pub previous: u32,
}

/// The material changed in one of the last few pictures, and not in this one.
pub const EARLIER: u32 = 1 << 31;

pub const BENDS: u32 = 1;
pub const PERSON: u32 = 4;
pub const HAIR: u32 = 2;
pub const BLOCK: u32 = 8;
pub const HOLES: u32 = 16;
/// How much of a thing is gone stands above this, as a share of 255.
pub const GONE: u32 = 8;
/// And above that how much of a thing that leaves is gone.
pub const LEAVES: u32 = 24;
pub const PANES: u32 = 32;
pub const COARSE: u32 = 64;
/// See shaders/frame.slang for these three.
pub const PATCH: u32 = 128;
pub const UNDER: u32 = 1 << 16;
pub const GIVES: u32 = 1 << 17;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Thing {
    pub place: [[f32; 4]; 3],
    pub before: [[f32; 4]; 3],
    pub points: u64,
    pub old_points: u64,
    pub frames: u64,
    pub uv: u64,
    pub uv1: u64,
    pub colors: u64,
    pub rest: u64,
    pub rest_frames: u64,
    pub wrinkles: u64,
    pub indices: u64,
    pub parts: u64,
    pub hair: u64,
    pub flags: u32,
    pub id: u32,
    pub block: u64,
    pub loose: f32,
    /// Its place in the wishes for blocks.
    pub which: u32,
    /// The beds that lie on it, or its own.
    pub beds: u32,
    pub spare: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Lamp {
    pub at: [f32; 3],
    pub radius: f32,
    pub power: [f32; 3],
    pub reach: f32,
    pub ahead: [f32; 3],
    pub outer: f32,
    pub inner: f32,
    pub kind: u32,
    pub shadow: u32,
    pub people_only: u32,
    pub across: [f32; 3],
    pub up: [f32; 3],
    pub mirrored: f32,
    pub housing: f32,
}

/// Its beam is seen in smoke. In [`Lamp::shadow`].
pub const BEAM: u32 = 2;

pub const FRESH: u32 = 1;
pub const NO_BOUNCE: u32 = 2;
pub const LEAPS: u32 = 8;
/// Every pixel of a pane sends its ray, because nothing takes the noise out of glass afterwards.
pub const ALL_GLASS: u32 = 16;
pub const STATIONARY: u32 = 32;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Frame {
    pub now: View,
    pub before: View,
    pub size: [u32; 2],
    pub number: u32,
    pub seconds: f32,
    pub things: u64,
    pub materials: u64,
    pub lamps: u64,
    pub lamp_count: u32,
    pub exposure: f32,
    pub sky: [f32; 3],
    pub spread: f32,
    pub cell_keys: u64,
    pub cell_sums: u64,
    pub cell_means: u64,
    pub heads: u64,
    pub cell_mask: u32,
    pub flags: u32,
    pub visible: u32,
    pub depth: u32,
    pub surface: u32,
    pub surface_out: u32,
    pub color_out: u32,
    pub normal_out: u32,
    pub diffuse_out: u32,
    pub specular_out: u32,
    pub motion_out: u32,
    pub distance_out: u32,
    pub far: u32,
    pub far_out: u32,
    pub hazes: u64,
    pub haze_count: u32,
    pub head_count: u32,
    pub dome: u32,
    pub fog_color: [f32; 3],
    pub fog_thick: f32,
    pub fog_fall: f32,
    pub fog_height: f32,
    pub fog_start: f32,
    pub fog_least: f32,
    pub loose: f32,
    pub lamp_lists: u64,
    pub wishes: u64,
    /// Nothing when nobody asked for smoke, see smoke.rs.
    pub smoke: u64,
    /// Nothing in the approved night, see outside.rs.
    pub outside: u64,
    /// Nothing while all water is still, see ripples.rs.
    pub ripples: u64,
    pub matte_out: u32,
    pub shine_out: u32,
    pub air_out: u32,
    pub way_out: u32,
    pub gleam_out: u32,
    pub veil: u32,
    pub veil_out: u32,
    pub powder: f32,
    pub fog_dome_horizon: [f32; 2],
    /// Nothing while no ground gives way, see bed.rs.
    pub softs: u64,
    /// What repainted materials were before, and for every material its slot in there as in [`Part::previous`]. Nothing while none changed.
    pub changed: u64,
    pub slots: u64,
    /// Pictures since `before`. More than one only for a camera that is not drawn in every picture.
    pub pace: f32,
    pub spare: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Haze {
    pub at: [f32; 3],
    pub radius: f32,
    pub color: [f32; 3],
    pub height: f32,
    pub density: f32,
    pub edge: f32,
}

/// Bits of an instance that rays ask for.
pub const SEEN: u8 = 1;
pub const SHADOWS: u8 = 2;
/// Glass, which only rain asks for.
pub const ROOFS: u8 = 4;
/// Something that is cloth one sees through, at least in part.
pub const VEILS: u8 = 8;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_frame_layout_is_eight_byte_aligned() {
        assert_eq!(std::mem::size_of::<Frame>() % 8, 0);
        assert_eq!(std::mem::align_of::<Frame>(), 8);
    }
}
