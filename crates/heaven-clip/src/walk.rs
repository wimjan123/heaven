//! Read one recorded walk cycle for a given style.

use anyhow::{Result, ensure};
use glam::Vec3;
use heaven_anim::Stroll;
use serde::Deserialize;

#[derive(Deserialize)]
struct File {
    stride: f32,
    seconds: f32,
    hips: Vec<Vec3>,
    pelvis: Vec<Vec3>,
    chest: Vec<Vec3>,
    head: Vec<[f32; 1]>,
    upper_l: Vec<Vec3>,
    upper_r: Vec<Vec3>,
    lower_l: Vec<Vec3>,
    lower_r: Vec<Vec3>,
    foot_l: Vec<[f32; 4]>,
    foot_r: Vec<[f32; 4]>,
    leaves_l: f32,
    leaves_r: f32,
    width_l: f32,
    width_r: f32,
    toe_out_l: f32,
    toe_out_r: f32,
}

pub fn read(about: serde_json::Value) -> Result<Stroll> {
    let file: File = serde_json::from_value(about)?;
    let long = file.hips.len();
    ensure!(
        long > 1
            && [&file.pelvis, &file.chest, &file.upper_l, &file.upper_r, &file.lower_l, &file.lower_r].iter().all(|rows| rows.len() == long)
            && [&file.foot_l, &file.foot_r].iter().all(|rows| rows.len() == long)
            && file.head.len() == long,
        "the rows of this walk differ in length"
    );
    Ok(Stroll {
        stride: file.stride,
        seconds: file.seconds,
        hips: file.hips,
        pelvis: file.pelvis,
        chest: file.chest,
        head: file.head.into_iter().map(|[lean]| lean).collect(),
        upper: [file.upper_l, file.upper_r],
        lower: [file.lower_l, file.lower_r],
        foot: [file.foot_l, file.foot_r],
        leaves: [file.leaves_l, file.leaves_r],
        width: [file.width_l, file.width_r],
        toe_out: [file.toe_out_l, file.toe_out_r],
    })
}
