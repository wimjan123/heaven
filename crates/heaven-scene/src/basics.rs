//! Shapes that come with Unreal itself, so nobody exported them, and that BuildData uses for small goods.

use std::{f32::consts::TAU, path::Path};

use anyhow::Result;
use heaven_asset::{blob::Writer, raw};

const CYLINDER: &str = "/Engine/BasicShapes/Cylinder";
const CUBE: &str = "/Engine/BasicShapes/Cube";
/// What they are made of when nobody says otherwise.
const GREY: &str = "/Engine/EngineMaterials/WorldGridMaterial";
/// As round as a can of soda looks from close by.
const SIDES: u32 = 48;

/// Writes them to the folder of this checkout when they are nowhere. `own` is the one that the room builder writes to.
pub fn bring(store: &heaven_bake::Store, own: &Path) -> Result<()> {
    // A packed game has those that it uses, and may not write into its folder.
    if store.is_sealed() {
        return Ok(());
    }
    if !store.raw_path(CUBE).exists() {
        cube(own)?;
    }
    if !store.raw_path(GREY).exists() {
        let about = raw::Material { source: GREY.into(), parents: vec![GREY.into()], ..Default::default() };
        Writer::default().save(&own.join(format!("raw{GREY}.heav")), "material", &about)?;
    }
    if store.raw_path(CYLINDER).exists() { Ok(()) } else { cylinder(own) }
}

/// One metre along each side, with its middle at the origin.
fn cube(own: &Path) -> Result<()> {
    let (mut points, mut normals, mut uv, mut indices) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for axis in 0..3 {
        for side in [-0.5f32, 0.5] {
            let first = points.len() as u32;
            for (u, v) in [(-0.5f32, -0.5f32), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                let mut at = [0.0; 3];
                (at[axis], at[(axis + 1) % 3], at[(axis + 2) % 3]) = (side, u, v);
                points.push(at);
                uv.push([u + 0.5, 0.5 - v]);
                let mut normal = [0.0; 3];
                normal[axis] = 2.0 * side;
                normals.push(normal);
            }
            // Counter-clockwise from outside.
            let order: [u32; 6] = if side > 0.0 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
            indices.extend(order.map(|it| first + it));
        }
    }
    save(CUBE, own, &points, &normals, &uv, &indices)
}

fn save(name: &str, own: &Path, points: &[[f32; 3]], normals: &[[f32; 3]], uv: &[[f32; 2]], indices: &[u32]) -> Result<()> {
    let material = GREY;
    let about = raw::Skin {
        source: name.into(),
        axes: "engine".into(),
        bounds: [[-0.5; 3], [0.5; 3]],
        sections: vec![raw::Section { slot: "Side".into(), material: material.into(), count: indices.len() as u32, casts_shadow: true, ..Default::default() }],
        slots: vec![raw::Slot { name: "Side".into(), material: material.into() }],
        ..Default::default()
    };
    let mut out = Writer::default();
    out.put("points", "f32x3", points).put("normals", "f32x3", normals).put("uv0", "f32x2", uv).put("indices", "u32", indices);
    out.save(&own.join(format!("raw{name}.heav")), "mesh", &about)
}

fn cylinder(own: &Path) -> Result<()> {
    let (mut points, mut normals, mut uv, mut indices) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let round = |side: u32| {
        let angle = TAU * side as f32 / SIDES as f32;
        [angle.cos() / 2.0, angle.sin() / 2.0]
    };
    // The side, with a seam where its picture begins.
    for side in 0..=SIDES {
        let [x, y] = round(side);
        for z in [-0.5, 0.5] {
            points.push([x, y, z]);
            normals.push([2.0 * x, 2.0 * y, 0.0]);
            uv.push([side as f32 / SIDES as f32, 0.5 - z]);
        }
        if side < SIDES {
            let at = 2 * side;
            // Counter-clockwise from outside, as every file on our own axes has it.
            indices.extend([at, at + 2, at + 1, at + 1, at + 2, at + 3]);
        }
    }
    for z in [-0.5f32, 0.5] {
        let middle = points.len() as u32;
        points.push([0.0, 0.0, z]);
        uv.push([0.5, 0.5]);
        for side in 0..SIDES {
            let [x, y] = round(side);
            points.push([x, y, z]);
            uv.push([x + 0.5, y + 0.5]);
            let (a, b) = (middle + 1 + side, middle + 1 + (side + 1) % SIDES);
            indices.extend(if z > 0.0 { [middle, a, b] } else { [middle, b, a] });
        }
        normals.resize(points.len(), [0.0, 0.0, z.signum()]);
    }
    save(CYLINDER, own, &points, &normals, &uv, &indices)
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use heaven_asset::blob::Blobs;

    use super::*;

    #[test]
    fn a_can_and_a_box_are_seen_from_outside() {
        let folder = std::env::temp_dir().join(format!("heaven-basics-{}", std::process::id()));
        bring(&heaven_bake::Store::new(&folder), &folder).unwrap();
        for name in [CYLINDER, CUBE] {
            let file = Blobs::open(&folder.join(format!("raw{name}.heav"))).unwrap();
            let points: Vec<Vec3> = file.get::<[f32; 3]>("points").unwrap().iter().map(|it| Vec3::from_array(*it)).collect();
            for t in file.get::<u32>("indices").unwrap().chunks(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|it| points[it as usize]);
                assert!((b - a).cross(c - a).dot(a + b + c) > 0.0);
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
