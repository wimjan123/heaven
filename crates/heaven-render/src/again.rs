//! Letting go of what changed on disk, so that an open engine can load it again.

use heaven_gpu::Gpu;

use crate::{Entry, HairId, Kind, Renderer, ShapeId};

impl Renderer {
    /// Nothing may be drawn with these shapes any more. The next [`Renderer::shape`] and [`Renderer::texture`] bring the new ones.
    pub fn forget(&mut self, gpu: &Gpu, shapes: &[ShapeId], textures: &[String]) {
        if shapes.is_empty() && textures.is_empty() {
            return;
        }
        // The card may still be busy with the last picture.
        gpu.idle();
        for id in shapes {
            if let Some(Entry { kind: Kind::Blocks(index), .. }) = self.shapes[id.0 as usize].take() {
                self.blocks.let_go(index);
            }
        }
        for name in textures {
            self.textures.remove(name);
            self.sharpener.forget(name);
        }
        self.stale_textures.extend(textures.iter().cloned());
    }

    pub fn texture_names(&self) -> impl Iterator<Item = &str> {
        self.textures.keys().map(String::as_str)
    }

    pub fn has_texture(&self, name: &str) -> bool {
        self.textures.contains_key(name)
    }

    /// Clothes that somebody took off. Unlike [`Renderer::forget`] this waits for nothing: memory only goes back when the card
    /// is done with the picture that used it.
    pub fn let_go(&mut self, id: ShapeId) {
        match self.shapes[id.0 as usize].take() {
            None => return,
            Some(Entry { kind: Kind::Blocks(index), .. }) => self.blocks.let_go(index),
            Some(_) => {}
        }
        self.empty.push(id.0);
        self.bent.retain(|_, it| it.shape != id);
    }

    pub fn let_go_of_textures(&mut self, names: &[String]) {
        for name in names {
            self.textures.remove(name);
            self.sharpener.forget(name);
        }
        self.stale_textures.extend(names.iter().cloned());
    }

    pub fn forget_hair(&mut self, id: HairId) {
        self.hairs.forget(id);
    }
}
