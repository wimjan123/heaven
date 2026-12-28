//! Indexed raster draws share one depth test and one multisample resolve per picture.

use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, Result, ensure};
use ash::vk;
use heaven_gpu::{Blend, Buffer, Cmd, Gpu, Image, Multisample, Raster, RasterState};

use crate::{Base, Frame, MeshId, Renderer, Scene, ShaderId, shape::Truck, words::Writer};

const SAMPLES: vk::SampleCountFlags = vk::SampleCountFlags::TYPE_4;

struct Mesh {
    vertices: Arc<Buffer>,
    indices: Arc<Buffer>,
    count: u32,
}

/// shaders/unlit.slang
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Push {
    vertices: u64,
    data: u64,
    pictures: [u32; 4],
    size: [f32; 2],
    camera: [[f32; 4]; 4],
}

#[derive(Default)]
pub(super) struct Scenes {
    shaders: Vec<(String, Arc<Raster>)>,
    meshes: HashMap<MeshId, Mesh>,
    next: u32,
    pub truck: Truck,
    scratch: Option<Multisample>,
    pushes: Vec<Push>,
}

impl Scenes {
    pub fn clear(&mut self) {
        self.meshes.clear();
        self.next = 0;
        self.truck = Truck::default();
        self.scratch = None;
        self.pushes.clear();
    }
}

impl Renderer {
    /// A vertex and fragment pair for an unlit draw. See `shaders/unlit.slang`.
    pub fn shader(&mut self, gpu: &Gpu, file: &str) -> Result<ShaderId> {
        let shaders = &mut self.unlit.shaders;
        if let Some(index) = shaders.iter().position(|(name, _)| name == file) {
            return Ok(ShaderId(index as u32));
        }
        let state = RasterState {
            colours: vec![vk::Format::R8G8B8A8_SRGB],
            depth: Some(vk::Format::D32_SFLOAT),
            samples: SAMPLES,
            blend: Blend::Over,
            ..Default::default()
        };
        let raster = self.shaders.raster(gpu, file, &[], state)?;
        let id = ShaderId(shaders.len().try_into()?);
        shaders.push((file.into(), raster));
        Ok(id)
    }

    /// The vertex shader defines the layout of T. Indices name vertices, three per triangle.
    pub fn mesh<T: bytemuck::NoUninit>(&mut self, gpu: &Gpu, vertices: &[T], indices: &[u32]) -> Result<MeshId> {
        ensure!(size_of::<T>() > 0 && !indices.is_empty() && indices.len().is_multiple_of(3), "expected indexed triangles");
        ensure!(indices.iter().all(|&i| (i as usize) < vertices.len()), "index outside mesh");
        let count = indices.len().try_into()?;
        let id = MeshId(self.unlit.next);
        self.unlit.next = id.0.checked_add(1).context("out of mesh ids")?;
        let vertices = self.unlit.truck.bytes(gpu, "unlit vertices", bytemuck::cast_slice(vertices))?;
        let indices = self.unlit.truck.bytes(gpu, "unlit indices", bytemuck::cast_slice(indices))?;
        self.unlit.meshes.insert(id, Mesh { vertices, indices, count });
        Ok(id)
    }

    pub fn drop_mesh(&mut self, mesh: MeshId) {
        self.unlit.meshes.remove(&mesh);
    }
}

impl Scenes {
    /// One pair of attachments suffices for all targets, including the first frame at a new size.
    pub fn prepare(&mut self, cmd: &mut Cmd, frame: &Frame, size: [u32; 2], images: &Writer) -> Result<()> {
        let mut needed = if matches!(frame.base, Base::Unlit(_)) { size } else { [0, 0] };
        for job in &frame.canvases {
            if frame.canvas_scenes.contains_key(&job.image) {
                let image = images.canvas_image(job.image)?;
                needed = [needed[0].max(image.width()), needed[1].max(image.height())];
            }
        }
        if needed == [0, 0] {
            return Ok(());
        }
        self.truck.ride(cmd);
        let [w, h] = self.scratch.as_ref().map_or([0; 2], Multisample::size);
        if needed[0] > w || needed[1] > h {
            self.scratch = Some(cmd.multisample([w.max(needed[0]), h.max(needed[1])], SAMPLES)?);
        }
        Ok(())
    }

    pub fn draw(&mut self, cmd: &mut Cmd, out: &Image, scene: &Scene, images: &Writer) -> Result<()> {
        ensure!(scene.camera.is_finite(), "non-finite unlit camera");
        let (w, h) = (out.width(), out.height());
        let scratch = self.scratch.as_ref().context("missing multisample target")?;
        self.pushes.clear();
        for draw in &scene.draws {
            ensure!((draw.shader.0 as usize) < self.shaders.len(), "unknown unlit shader");
            let vertices = match draw.mesh {
                Some(id) => self.meshes.get(&id).context("unknown unlit mesh")?.vertices.address,
                None => 0,
            };
            let mut pictures = [u32::MAX; 4];
            for (slot, id) in pictures.iter_mut().zip(draw.images) {
                if let Some(id) = id {
                    *slot = images.found(id).context("unknown unlit picture")?.sampled;
                    ensure!(*slot != out.sampled, "a canvas cannot sample itself");
                }
            }
            let data = if draw.data.is_empty() { 0 } else { cmd.give(&draw.data)? };
            self.pushes.push(Push { vertices, data, pictures, size: [w as f32, h as f32], camera: scene.camera.to_cols_array_2d() });
        }
        cmd.resolve(scratch, out, scene.clear, |drawing| {
            for (draw, push) in scene.draws.iter().zip(&self.pushes) {
                drawing.with(&self.shaders[draw.shader.0 as usize].1, push);
                if let Some(id) = draw.mesh {
                    let mesh = &self.meshes[&id];
                    drawing.indices(&mesh.indices, 0).indexed(0, mesh.count, 1, 0);
                } else {
                    drawing.vertices(3, 1, 0);
                }
            }
        });
        cmd.after();
        Ok(())
    }
}
