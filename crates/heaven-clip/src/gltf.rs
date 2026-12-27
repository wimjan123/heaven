//! glTF, one file or a text with files beside it. Only the skeleton, its first animation and the numbers of a face are read.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use glam::{Mat4, Quat, Vec3};
use heaven_anim::{Place, Pose, Roles, Take};
use serde_json::Value;

use super::{Controls, Inputs, Source, sorted, upright, upright_turn};

struct File {
    about: Value,
    buffers: Vec<Vec<u8>>,
}

fn whole(value: &Value) -> Option<usize> {
    value.as_u64().map(|it| it as usize)
}

impl File {
    fn open(path: &Path, inputs: &Inputs) -> Result<Self> {
        let bytes = inputs.read(path)?;
        let (about, inside) = if bytes.starts_with(b"glTF") {
            let size = |at: usize| -> Result<usize> { Ok(u32::from_le_bytes(bytes.get(at..at + 4).context("the file is cut off")?.try_into()?) as usize) };
            let text = 20 + size(12)?;
            let rest = if bytes.len() > text + 8 { bytes[text + 8..].to_vec() } else { Vec::new() };
            (serde_json::from_slice(bytes.get(20..text).context("the file is cut off")?)?, Some(rest))
        } else {
            (serde_json::from_slice(&bytes)?, None)
        };
        let about: Value = about;
        let mut buffers = Vec::new();
        for buffer in about["buffers"].as_array().into_iter().flatten() {
            buffers.push(match buffer["uri"].as_str() {
                None => inside.clone().context("a buffer that lies nowhere")?,
                Some(uri) if uri.starts_with("data:") => base64(uri.split_once(',').context("data without data")?.1)?,
                Some(uri) => inputs.read(&path.with_file_name(uri)).with_context(|| format!("opening {uri} beside it"))?,
            });
        }
        Ok(Self { about, buffers })
    }

    /// The numbers behind an accessor, one after the other.
    fn numbers(&self, index: &Value) -> Result<Vec<f32>> {
        let accessor = &self.about["accessors"][whole(index).context("an accessor has a number")?];
        let wide = match accessor["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            other => anyhow::bail!("{other:?} is no motion"),
        };
        let count = whole(&accessor["count"]).context("an accessor without a count")?;
        let Some(view) = whole(&accessor["bufferView"]) else { return Ok(vec![0.0; count * wide]) };
        let view = &self.about["bufferViews"][view];
        let buffer = self.buffers.get(whole(&view["buffer"]).unwrap_or(0)).context("a view without a buffer")?;
        let (size, scale): (usize, f32) = match accessor["componentType"].as_u64() {
            Some(5126) => (4, 1.0),
            Some(5122) => (2, 32767.0),
            Some(5123) => (2, 65535.0),
            Some(5120) => (1, 127.0),
            Some(5121) => (1, 255.0),
            other => anyhow::bail!("{other:?} is no type of number"),
        };
        let step = whole(&view["byteStride"]).unwrap_or(size * wide);
        let from = whole(&view["byteOffset"]).unwrap_or(0) + whole(&accessor["byteOffset"]).unwrap_or(0);
        ensure!(count == 0 || from + step * (count - 1) + size * wide <= buffer.len(), "the file is cut off");
        let signed = accessor["componentType"].as_u64().is_some_and(|it| it == 5122 || it == 5120);
        let read = |at: usize| match (size, signed) {
            (4, _) => f32::from_le_bytes([buffer[at], buffer[at + 1], buffer[at + 2], buffer[at + 3]]),
            (2, true) => (f32::from(i16::from_le_bytes([buffer[at], buffer[at + 1]])) / scale).max(-1.0),
            (2, false) => f32::from(u16::from_le_bytes([buffer[at], buffer[at + 1]])) / scale,
            (_, true) => (f32::from(buffer[at] as i8) / scale).max(-1.0),
            _ => f32::from(buffer[at]) / scale,
        };
        Ok((0..count).flat_map(|row| (0..wide).map(move |part| from + row * step + part * size)).map(read).collect())
    }
}

fn base64(text: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut held, mut bits) = (0u32, 0);
    for letter in text.bytes().filter(|it| *it != b'=' && !it.is_ascii_whitespace()) {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => anyhow::bail!("this is not base64"),
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Ok(out)
}

fn floats(value: &Value) -> Vec<f32> {
    value.as_array().into_iter().flatten().filter_map(|it| Some(it.as_f64()? as f32)).collect()
}

fn local(node: &Value) -> Place {
    if let Ok(matrix) = <[f32; 16]>::try_from(floats(&node["matrix"])) {
        let (scale, turn, at) = Mat4::from_cols_array(&matrix).to_scale_rotation_translation();
        return Place { at, turn, scale };
    }
    let three = |name: &str, otherwise: Vec3| <[f32; 3]>::try_from(floats(&node[name])).map_or(otherwise, Vec3::from);
    let turn = <[f32; 4]>::try_from(floats(&node["rotation"])).map_or(Quat::IDENTITY, Quat::from_array);
    Place { at: three("translation", Vec3::ZERO), turn, scale: three("scale", Vec3::ONE) }
}

/// One row of an animation: when, what, and how to go from one to the next.
struct Keys {
    times: Vec<f32>,
    values: Vec<f32>,
    wide: usize,
    /// A curve keeps three values for each key, and the one in the middle counts.
    curved: bool,
    steps: bool,
}

impl Keys {
    fn at(&self, second: f32, out: &mut [f32], turn: bool) {
        let next = self.times.partition_point(|time| *time <= second);
        let first = next.saturating_sub(1);
        let next = next.min(self.times.len() - 1);
        let gap = self.times[next] - self.times[first];
        let share = if self.steps || gap <= 0.0 { 0.0 } else { ((second - self.times[first]) / gap).clamp(0.0, 1.0) };
        let row = |key: usize| {
            let key = if self.curved { 3 * key + 1 } else { key };
            &self.values[key * self.wide..][..self.wide]
        };
        let (a, b) = (row(first), row(next));
        if turn {
            let (a, b) = (Quat::from_slice(a), Quat::from_slice(b));
            out.copy_from_slice(&a.slerp(b, share).normalize().to_array());
        } else {
            for (index, value) in out.iter_mut().enumerate() {
                *value = a[index] + (b[index] - a[index]) * share;
            }
        }
    }
}

/// `wanted` names one of its animations. Without it the longest one counts.
pub fn read(path: &Path, wanted: Option<&str>, controls: &Controls, inputs: &Inputs) -> Result<Source> {
    let file = File::open(path, inputs)?;
    let about = &file.about;
    let packed = about["extensionsRequired"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|it| it.contains("meshopt"));
    ensure!(packed.is_none(), "it is packed for the web. Unpack it first: npx @gltf-transform/cli copy {} unpacked.glb", path.display());
    let nodes = about["nodes"].as_array().context("no nodes in it")?;
    let animations = about["animations"].as_array().map_or(&[] as &[Value], Vec::as_slice);
    // The longest one, because some tools leave a pose behind as an animation of its own.
    let long = |animation: &Value| {
        animation["samplers"].as_array().into_iter().flatten().filter_map(|it| about["accessors"][whole(&it["input"])?]["max"][0].as_f64()).fold(0.0, f64::max)
    };
    let names = || animations.iter().filter_map(|it| it["name"].as_str()).collect::<Vec<_>>().join(", ");
    let animation = match wanted {
        Some(name) => animations.iter().find(|it| it["name"].as_str() == Some(name)).with_context(|| format!("it has no animation {name}, but {}", names()))?,
        None => animations.iter().max_by(|a, b| long(a).total_cmp(&long(b))).context("no animation in it")?,
    };
    let mut rows: BTreeMap<(usize, &str), Keys> = BTreeMap::new();
    // Some tools write one animation for each thing that moves. Those that last as long and move something else belong to it.
    let beside = animations.iter().filter(|other| wanted.is_none() && !std::ptr::eq(*other, animation) && (long(other) - long(animation)).abs() < 0.05);
    for (animation, channel) in std::iter::once(animation)
        .chain(beside)
        .flat_map(|animation| animation["channels"].as_array().into_iter().flatten().map(move |channel| (animation, channel)))
    {
        let (Some(node), Some(what)) = (whole(&channel["target"]["node"]), channel["target"]["path"].as_str()) else { continue };
        if rows.contains_key(&(node, what)) {
            continue;
        }
        let sampler = &animation["samplers"][whole(&channel["sampler"]).context("a channel without a sampler")?];
        let (times, values) = (file.numbers(&sampler["input"])?, file.numbers(&sampler["output"])?);
        let how = sampler["interpolation"].as_str().unwrap_or("LINEAR");
        let curved = how == "CUBICSPLINE";
        ensure!(!times.is_empty(), "an animation without keys");
        let wide = values.len() / times.len() / if curved { 3 } else { 1 };
        rows.insert((node, what), Keys { times, values, wide, curved, steps: how == "STEP" });
    }
    ensure!(!rows.is_empty(), "nothing moves in it");
    let first = rows.values().map(|it| it.times[0]).fold(f32::MAX, f32::min);
    let last = rows.values().map(|it| it.times[it.times.len() - 1]).fold(0.0, f32::max);
    // The rate of its keys, when that is even, and otherwise 60.
    let keys = rows.values().map(|it| it.times.len()).max().unwrap_or(2);
    let own = (keys - 1) as f32 / (last - first).max(1e-3);
    let fps = if (24.0..=121.0).contains(&own) { own.round() } else { 60.0 };
    let count = ((last - first) * fps).round() as usize + 1;
    let second = |frame: usize| first + frame as f32 / fps;

    let mut curves = BTreeMap::<String, Vec<f32>>::new();
    for ((node, _), keys) in rows.iter().filter(|((_, what), _)| *what == "weights") {
        let mesh = &about["meshes"][whole(&nodes[*node]["mesh"]).context("weights without a mesh")?];
        let names = [&mesh["extras"]["targetNames"], &mesh["primitives"][0]["extras"]["targetNames"]]
            .into_iter()
            .find_map(|it| it.as_array())
            .context("the shapes of the face have no names")?;
        let mut values = vec![0.0; keys.wide];
        for frame in 0..count {
            keys.at(second(frame), &mut values, false);
            for (name, value) in names.iter().filter_map(Value::as_str).zip(&values) {
                controls.add(name, *value, frame, count, &mut curves);
            }
        }
    }

    let mut parents = vec![None; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        for child in node["children"].as_array().into_iter().flatten().filter_map(whole) {
            *parents.get_mut(child).context("a child that is not there")? = Some(index);
        }
    }
    let moves = rows.keys().any(|(node, what)| *what == "rotation" && parents[*node].is_some());
    if !moves {
        ensure!(!curves.is_empty(), "neither bones nor a face move in it");
        return Ok(Source::Face { fps, curves, head: Vec::new() });
    }
    let names: Vec<String> =
        nodes.iter().enumerate().map(|(index, node)| node["name"].as_str().map_or_else(|| format!("node {index}"), str::to_owned)).collect();
    let still: Vec<Place> = nodes.iter().map(local).collect();
    // A skeleton rests as its skin was bound, which can be another pose than the one its nodes stand in.
    let turned = |place: Place| Place {
        at: upright(place.at),
        turn: upright_turn(place.turn).normalize(),
        scale: Vec3::new(place.scale.x, place.scale.z, place.scale.y),
    };
    let (skeleton, order) = sorted(&names, &parents, &still.iter().map(|place| turned(*place)).collect::<Vec<_>>())?;
    let poses = (0..count)
        .map(|frame| {
            let place = |node: &usize| {
                let mut own = still[*node];
                let read = |what: &'static str, out: &mut [f32]| rows.get(&(*node, what)).map(|keys| keys.at(second(frame), out, what == "rotation")).is_some();
                let (mut at, mut turn, mut scale) = ([0.0; 3], [0.0; 4], [0.0; 3]);
                if read("translation", &mut at) {
                    own.at = at.into();
                }
                if read("rotation", &mut turn) {
                    own.turn = Quat::from_array(turn);
                }
                if read("scale", &mut scale) {
                    own.scale = scale.into();
                }
                turned(own)
            };
            Pose::new(order.iter().map(place).collect())
        })
        .collect();
    let mut take = Take::new(Arc::new(bound(&file, skeleton, &order)?), fps, poses);
    if !curves.is_empty() && Roles::of(&take.skeleton).is_err() {
        // A face on its own. What turns it is the first thing above it that turns.
        let face = rows.keys().find(|(_, what)| *what == "weights").map(|(node, _)| *node).context("a face without weights")?;
        let turning = std::iter::successors(Some(face), |node| parents[*node]).find(|node| rows.contains_key(&(*node, "rotation")));
        let bone = turning.and_then(|node| order.iter().position(|it| *it == node));
        let still = take.skeleton.rest().placed(&take.skeleton);
        let head =
            bone.map(|bone| take.poses.iter().map(|pose| pose.placed(&take.skeleton).bones()[bone].turn * still.bones()[bone].turn.conjugate()).collect());
        return Ok(Source::Face { fps, curves, head: head.unwrap_or_default() });
    }
    take.curves = curves;
    Ok(Source::Body(take))
}

/// The skeleton in the pose its skin was made in, when the file has a skin.
fn bound(file: &File, skeleton: heaven_anim::Skeleton, order: &[usize]) -> Result<heaven_anim::Skeleton> {
    let Some(skin) = file.about["skins"].as_array().and_then(|skins| skins.iter().max_by_key(|skin| skin["joints"].as_array().map_or(0, Vec::len))) else {
        return Ok(skeleton);
    };
    let Some(accessor) = whole(&skin["inverseBindMatrices"]) else { return Ok(skeleton) };
    let about = &file.about["accessors"][accessor];
    let from = &file.about["bufferViews"][whole(&about["bufferView"]).context("matrices without a view")?];
    let start = whole(&from["byteOffset"]).unwrap_or(0) + whole(&about["byteOffset"]).unwrap_or(0);
    let buffer = &file.buffers[whole(&from["buffer"]).unwrap_or(0)];
    let mut known: Vec<Option<Place>> = vec![None; order.len()];
    for (index, joint) in skin["joints"].as_array().into_iter().flatten().filter_map(whole).enumerate() {
        let bytes = buffer.get(start + 64 * index..start + 64 * (index + 1)).context("the matrices are cut off")?;
        let matrix: [f32; 16] = std::array::from_fn(|at| f32::from_le_bytes(bytes[4 * at..4 * at + 4].try_into().expect("four bytes")));
        let (scale, turn, at) = Mat4::from_cols_array(&matrix).inverse().to_scale_rotation_translation();
        let bone = order.iter().position(|node| *node == joint).context("a joint that is no node")?;
        known[bone] = Some(Place { at: upright(at), turn: upright_turn(turn).normalize(), scale });
    }
    // The matrices count from the skin. Some tools hang that in the world and others below the skeleton, often in centimetres
    // and lying down. Whoever stands on their feet is right.
    let stands = skeleton.rest().placed(&skeleton);
    let above = known.iter().position(Option::is_some).and_then(|top| skeleton.parent(top as u16)).map_or(Place::HERE, |parent| *stands.bone(parent));
    let upwards = |space: &Place| {
        let placed: Vec<Vec3> = known.iter().flatten().map(|bone| space.point(bone.at)).collect();
        let high = |axis: usize| placed.iter().map(|at| at[axis]).fold(f32::MIN, f32::max) - placed.iter().map(|at| at[axis]).fold(f32::MAX, f32::min);
        let head = known
            .iter()
            .enumerate()
            .filter(|(bone, _)| skeleton.names()[*bone].to_ascii_lowercase().contains("head"))
            .find_map(|(_, bone)| *bone)
            .map_or(0.0, |head| space.point(head.at).z);
        let middle = placed.iter().map(|at| at.z).sum::<f32>() / placed.len().max(1) as f32;
        if (0.4..4.0).contains(&high(2)) && head >= middle { high(2) / high(0).max(high(1)).max(1e-3) } else { 0.0 }
    };
    let spaces = [Place::HERE, above];
    let Some(space) = spaces.iter().filter(|space| upwards(space) > 0.0).max_by(|a, b| upwards(a).total_cmp(&upwards(b))) else { return Ok(skeleton) };
    let parents: Vec<Option<u16>> = (0..order.len()).map(|bone| skeleton.parent(bone as u16)).collect();
    let mut rest = skeleton.rest().bones().to_vec();
    let mut placed: Vec<Place> = Vec::with_capacity(order.len());
    for bone in 0..order.len() {
        let parent = parents[bone].map_or(Place::HERE, |parent| placed[usize::from(parent)]);
        if let Some(bound) = known[bone] {
            rest[bone] = bound.within(space).against(&parent);
        }
        placed.push(rest[bone].within(&parent));
    }
    heaven_anim::Skeleton::new(skeleton.names().to_vec(), parents, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_becomes_bytes() {
        assert_eq!(base64("SGVhdmVu").unwrap(), b"Heaven");
        assert_eq!(base64("SGk=").unwrap(), b"Hi");
    }

    #[test]
    fn keys_go_from_one_to_the_next() {
        let keys = Keys { times: vec![0.0, 1.0, 3.0], values: vec![0.0, 1.0, 5.0], wide: 1, curved: false, steps: false };
        let at = |second| {
            let mut out = [0.0];
            keys.at(second, &mut out, false);
            out[0]
        };
        assert_eq!([at(-1.0), at(0.5), at(2.0), at(9.0)], [0.0, 0.5, 3.0, 5.0]);
    }
}
