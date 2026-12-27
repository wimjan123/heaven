//! BVH, the oldest and plainest file of motion: a tree of joints and a table of angles.

use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use glam::{Quat, Vec3};
use heaven_anim::{Place, Pose, Take};

use super::{sorted, upright, upright_turn};

#[derive(Clone, Copy)]
enum Channel {
    Move(usize),
    Turn(Vec3),
}

pub fn read(text: &str) -> Result<Take> {
    let (tree, table) = text.split_once("MOTION").context("no MOTION in it")?;
    let (mut names, mut parents, mut offsets, mut channels) = (Vec::new(), Vec::new(), Vec::new(), Vec::<Vec<Channel>>::new());
    // What each open bracket belongs to. An end site has no joint of its own.
    let (mut open, mut last) = (Vec::<Option<usize>>::new(), None);
    let mut words = tree.split_whitespace();
    while let Some(word) = words.next() {
        match word {
            "ROOT" | "JOINT" => {
                last = Some(names.len());
                names.push(words.next().context("a joint without a name")?.to_owned());
                parents.push(open.last().copied().flatten());
                offsets.push(Vec3::ZERO);
                channels.push(Vec::new());
            }
            "End" => last = None,
            "{" => open.push(last),
            "}" => last = open.pop().flatten(),
            "OFFSET" => {
                let mut number = || words.next().and_then(|it| it.parse().ok()).context("an OFFSET has three numbers");
                let at = Vec3::new(number()?, number()?, number()?);
                if let Some(joint) = open.last().copied().flatten() {
                    offsets[joint] = at;
                }
            }
            "CHANNELS" => {
                let joint = open.last().copied().flatten().context("CHANNELS outside of a joint")?;
                let count: usize = words.next().context("how many channels?")?.parse()?;
                for _ in 0..count {
                    let name = words.next().context("a channel without a name")?;
                    let axis = "XYZ".find(&name[..1]).with_context(|| format!("{name} is no channel"))?;
                    channels[joint].push(if name.ends_with("position") { Channel::Move(axis) } else { Channel::Turn(Vec3::AXES[axis]) });
                }
            }
            _ => {}
        }
    }
    ensure!(!names.is_empty(), "no joints in it");
    let mut rows = table.trim_start().lines();
    let mut number = |name: &str| -> Result<f32> {
        rows.next()
            .and_then(|line| line.trim().strip_prefix(name))
            .with_context(|| format!("no {name}"))?
            .trim()
            .parse()
            .with_context(|| format!("{name} is a number"))
    };
    let (frames, step) = (number("Frames:")? as usize, number("Frame Time:")?);
    let values: Vec<f32> = rows.flat_map(str::split_whitespace).map(str::parse).collect::<Result<_, _>>().context("a value is a number")?;
    let wide: usize = channels.iter().map(Vec::len).sum();
    ensure!(step > 0.0 && wide > 0 && values.len() >= wide, "no frames in it");
    let frames = frames.min(values.len() / wide);

    // Nobody is taller than ten metres or smaller than ten centimetres, so the size of the skeleton tells its unit.
    let mut whole: Vec<Vec3> = Vec::new();
    for (joint, offset) in offsets.iter().enumerate() {
        whole.push(*offset + parents[joint].map_or(Vec3::ZERO, |parent| whole[parent]));
    }
    let (low, high) = whole.iter().fold((Vec3::MAX, Vec3::MIN), |(low, high), at| (low.min(*at), high.max(*at)));
    let tall = (high - low).max_element();
    // CMU counts in units of 1/0.45 inch.
    let unit = match tall {
        _ if names.iter().any(|name| name == "LHipJoint") && tall < 60.0 => 0.0254 / 0.45,
        tall if tall > 500.0 => 0.001,
        tall if tall > 10.0 => 0.01,
        tall if tall > 0.3 => 1.0,
        _ => bail!("a skeleton of {tall} is nobody"),
    };
    let rest: Vec<Place> = offsets.iter().map(|at| Place::new(upright(*at * unit), Quat::IDENTITY)).collect();
    let (skeleton, order) = sorted(&names, &parents, &rest)?;
    let mut starts = Vec::with_capacity(channels.len());
    channels.iter().fold(0, |at, row| {
        starts.push(at);
        at + row.len()
    });
    let poses = values
        .chunks_exact(wide)
        .take(frames)
        .map(|row| {
            let place = |joint: &usize| {
                let (mut moved, mut turn) = (None::<Vec3>, Quat::IDENTITY);
                for (channel, value) in channels[*joint].iter().zip(&row[starts[*joint]..]) {
                    match channel {
                        Channel::Move(axis) => moved.get_or_insert_default()[*axis] = *value,
                        Channel::Turn(axis) => turn *= Quat::from_axis_angle(*axis, value.to_radians()),
                    }
                }
                Place::new(upright(moved.unwrap_or(offsets[*joint]) * unit), upright_turn(turn).normalize())
            };
            Pose::new(order.iter().map(place).collect())
        })
        .collect();
    Ok(Take::new(Arc::new(skeleton), 1.0 / step, poses))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "HIERARCHY\nROOT Hips\n{\n OFFSET 0 90 0\n CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation\n JOINT Head\n {\n  OFFSET 0 80 0\n  CHANNELS 3 Zrotation Xrotation Yrotation\n  End Site\n  {\n   OFFSET 0 10 0\n  }\n }\n}\nMOTION\nFrames: 2\nFrame Time: 0.05\n0 90 0 0 0 0 0 0 0\n10 90 20 0 90 0 0 0 0\n";

    #[test]
    fn a_file_stands_up_on_our_axes() {
        let take = read(FILE).unwrap();
        assert_eq!((take.fps.round(), take.poses.len()), (20.0, 2));
        let posed = take.poses[1].placed(&take.skeleton);
        // 20 ahead is minus Y, and a turn about X bows the head forward.
        assert!(posed.bone(0).at.distance(Vec3::new(0.1, -0.2, 0.9)) < 1e-5);
        assert!(posed.bone(1).at.distance(Vec3::new(0.1, -1.0, 0.9)) < 1e-5, "{}", posed.bone(1).at);
    }
}
