//! Replay an offline surface simulation through the same skinning as a body.
use anyhow::{Result, ensure};
use glam::{Affine3A, Quat, Vec3};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack,
};
use heaven_gpu::Gpu;
use heaven_render::{Bend, Frame, MaterialId, Renderer, ShapeId};
use serde::Deserialize;
use std::path::Path;

use crate::{Library, owned::Uses};

#[derive(Deserialize)]
struct Header {
    first: usize,
    nodes: usize,
}

pub(super) struct Flex {
    data: Blobs,
    header: Header,
    _uses: Uses,
}

fn skin(mesh: &Blobs, data: &Blobs, header: &Header) -> Result<Blobs> {
    let mut about: pack::Mesh = mesh.header()?;
    let count = mesh.get::<[f32; 3]>("points")?.len();
    let joints = data.get::<[u16; 4]>("joints")?;
    let weights = data.get::<[u16; 4]>("weights")?;
    let poses = data.get::<[f32; 7]>("poses")?;
    ensure!(
        data.kind() == "flex" && about.influences == 0 && header.nodes > 0 && header.nodes <= u16::MAX as usize,
        "expected a flexible surface on a static mesh"
    );
    let rest = data.get::<Vec3>("rest")?;
    ensure!(rest.len() == header.nodes && rest.iter().all(|p| p.is_finite()), "invalid rest grid");
    ensure!(joints.len() == count && weights.len() == count && joints.iter().flatten().all(|&j| (j as usize) < header.nodes), "invalid surface binding");
    ensure!(weights.iter().all(|row| row.iter().map(|&v| u32::from(v)).sum::<u32>() == 65535), "invalid surface weights");
    ensure!(
        !poses.is_empty()
            && poses.len().is_multiple_of(header.nodes)
            && poses.iter().all(|p| p.iter().all(|x| x.is_finite()) && Quat::from_xyzw(p[3], p[4], p[5], p[6]).is_normalized()),
        "invalid surface samples"
    );
    let mut out = Writer::default();
    for (name, entry) in mesh.names() {
        out.copy(name, &entry.kind, mesh.bytes(name)?);
    }
    out.put("joints", "u16x4", joints).put("weights", "u16x4", weights);
    about.influences = 4;
    about.bones = (0..header.nodes).map(|i| i.to_string()).collect();
    out.memory("mesh", &about)
}

impl Flex {
    pub(super) fn open(
        path: &Path,
        mesh: &str,
        materials: &[MaterialId],
        library: &mut Library,
        gpu: &mut Gpu,
        renderer: &mut Renderer,
    ) -> Result<(ShapeId, Self)> {
        let data = Blobs::open(path)?;
        let header = data.header::<Header>()?;
        let bound = skin(&library.store.mesh(mesh)?, &data, &header)?;
        let name = format!("{mesh}#{}", path.display());
        let id = if let Some(&known) = library.shapes.get(&name) {
            known
        } else {
            let id = renderer.shape(gpu, &name, &bound, materials.to_vec())?;
            library.shapes.insert(name.clone(), id);
            id
        };
        let uses = library.belongs([name].into());
        Ok((id, Self { data, header, _uses: uses }))
    }

    pub(super) fn pose(&self, at: f64, place: Affine3A, frame: &mut Frame) -> Bend {
        let n = self.header.nodes;
        let rows = self.data.get::<[f32; 7]>("poses").expect("checked surface samples");
        let rest = self.data.get::<Vec3>("rest").expect("checked surface grid");
        let last = rows.len() / n - 1;
        let t = (at - self.header.first as f64).clamp(0., last as f64);
        let a = t as usize;
        let b = (a + 1).min(last);
        let first = frame.bones.len() as u32;
        for (i, &pivot) in rest.iter().enumerate() {
            let read = |sample: usize| {
                let [x, y, z, q, r, s, w] = rows[sample * n + i];
                (Vec3::new(x, y, z), Quat::from_xyzw(q, r, s, w))
            };
            let (p, r) = read(a);
            let (q, s) = read(b);
            let w = t.fract() as f32;
            // Rotate around the moving node. Interpolating skin translations directly
            // would make tight folds swing away from the surface between samples.
            let turn = r.slerp(s, w);
            frame.bones.push(place * Affine3A::from_rotation_translation(turn, p.lerp(q, w) - turn * pivot));
        }
        Bend { first, cage: None, wrinkles: None }
    }
}
