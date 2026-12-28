//! What another thread packed for the card. The one who draws only hands it in, and it rides along with the next picture.

use std::sync::Arc;

use anyhow::{Result, ensure};
use heaven_asset::{blob::Blobs, pack};
use heaven_gpu::{Buffer, Gpu, Maker};

use crate::{
    HairId, Kind, MaterialId, Renderer, ShapeId, hair,
    shape::{Cargo, Shape, Truck, wide},
    sharpen::{BASE, FROM_FAR},
};

/// Packs for a card that somebody else draws with.
#[derive(Clone)]
pub struct Packer(Maker, u32);

pub struct ShapeParcel(Shape, Buffer);
pub struct HairParcel(hair::Shape, Buffer);
pub struct TextureParcel(Arc<Blobs>, Cargo, [u32; 2]);

impl Packer {
    pub fn new(gpu: &Gpu) -> Self {
        Self(gpu.maker(), BASE)
    }

    /// For somebody who is too far away to see much of. Her textures begin smaller, and grow as she comes near.
    pub fn from_far(gpu: &Gpu) -> Self {
        Self(gpu.maker(), FROM_FAR)
    }

    pub fn shape(&self, name: &str, blobs: &Blobs) -> Result<ShapeParcel> {
        Truck::pack(&self.0, name, blobs).map(|(shape, staging)| ShapeParcel(shape, staging))
    }

    pub fn hair(&self, name: &str, hair: &pack::Hair) -> Result<HairParcel> {
        let initial = if self.1 <= FROM_FAR { hair::Initial::Far } else { hair::Initial::Near };
        hair::Shape::pack(&self.0, name, hair, initial).map(|(shape, staging)| HairParcel(shape, staging))
    }

    /// As wide as it begins. `most` is what somebody may ask for later.
    pub fn texture(&self, name: &str, blobs: Blobs, most: u32) -> Result<TextureParcel> {
        ensure!(blobs.kind() == "texture", "{name} is no texture");
        let skip = wide(&blobs.header()?).iter().position(|(w, h)| *w.max(h) <= most.min(self.1)).unwrap_or(0);
        let mut cargo = Cargo::new(&self.0, name, &blobs, skip as u32)?;
        cargo.fill(&blobs)?;
        Ok(TextureParcel(Arc::new(blobs), cargo, [most, self.1]))
    }
}

impl Renderer {
    /// As [`Renderer::shape`].
    pub fn take_shape(&mut self, name: &str, parcel: ShapeParcel, materials: Vec<MaterialId>) -> Result<ShapeId> {
        let ShapeParcel(shape, staging) = parcel;
        ensure!(materials.len() == shape.parts.len(), "{name} has {} parts and got {} materials", shape.parts.len(), materials.len());
        self.truck.take(staging, shape.buffer.clone());
        Ok(self.stands(Kind::Shape(shape), materials))
    }

    pub fn take_hair(&mut self, parcel: HairParcel) -> HairId {
        self.hairs.shape(&mut self.truck, parcel.0, parcel.1)
    }

    pub fn take_texture(&mut self, name: &str, parcel: TextureParcel) -> Result<()> {
        if !self.textures.contains_key(name) {
            let TextureParcel(file, cargo, [most, least]) = parcel;
            self.sharpener.add(name, file, self.sharpest.min(most), least, self.number)?;
            self.textures.insert(name.into(), cargo.image.clone());
            self.truck.take_texture(cargo);
            self.stale_textures.insert(name.into());
        }
        Ok(())
    }
}
