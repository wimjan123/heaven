//! Map ARKit face shapes to MetaHuman controls using a supplied JSON table.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use super::Source;

const PREFIX: &str = "CTRL_expressions_";

/// What each shape of a face moves, by its name in small letters.
#[derive(Clone, Debug, Default)]
pub struct Controls(HashMap<String, Vec<(String, f32)>>);

#[derive(Deserialize)]
struct File {
    shapes: BTreeMap<String, BTreeMap<String, f32>>,
}

/// `EyeBlinkLeft`, `eyeBlinkLeft` and `eyeBlink_L` are the same shape.
fn plain(name: &str) -> String {
    let small = name.to_ascii_lowercase();
    match small.strip_suffix("_l").map(|it| (it, "left")).or_else(|| small.strip_suffix("_r").map(|it| (it, "right"))) {
        Some((stem, side)) => format!("{stem}{side}"),
        None => small,
    }
}

impl Controls {
    pub fn read(path: &Path) -> Result<Self> {
        let file: File = serde_json::from_slice(&crate::inputs::bytes(path).with_context(|| format!("opening {}", path.display()))?)
            .with_context(|| format!("reading {}", path.display()))?;
        Ok(Self(
            file.shapes
                .into_iter()
                .map(|(shape, moves)| (plain(&shape), moves.into_iter().map(|(name, much)| (format!("{PREFIX}{name}"), much)).collect()))
                .collect(),
        ))
    }

    /// Puts one value of a shape into the curves it moves. A control of a MetaHuman goes through as it is.
    pub fn add(&self, shape: &str, value: f32, frame: usize, count: usize, curves: &mut BTreeMap<String, Vec<f32>>) {
        let mut put = |name: &str, much: f32| {
            let row = curves.entry(name.to_owned()).or_insert_with(|| vec![0.0; count]);
            row[frame] = (row[frame] + value * much).clamp(0.0, 1.0);
        };
        if shape.starts_with(PREFIX) {
            put(shape, 1.0);
        } else {
            for (name, much) in self.0.get(&plain(shape)).into_iter().flatten() {
                put(name, *much);
            }
        }
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.values().flatten().map(|(name, _)| name.as_str())
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }
}

/// `10:32:07:14.512` as seconds. The last part counts pictures.
fn clock(text: &str, fps: f64) -> Option<f64> {
    let parts: Vec<f64> = text.split(':').map(|it| it.trim().parse().ok()).collect::<Option<_>>()?;
    let [hours, minutes, seconds, frames] = parts[..] else { return None };
    Some((hours * 60.0 + minutes) * 60.0 + seconds + frames / fps)
}

/// The table that Live Link Face writes beside its video, one column for each shape and one row for each picture.
pub fn phone(text: &str, controls: &Controls) -> Result<Source> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let names: Vec<&str> = lines.next().context("an empty table")?.split(',').map(str::trim).collect();
    let rows: Vec<Vec<&str>> = lines.map(|line| line.split(',').map(str::trim).collect()).collect();
    ensure!(rows.len() > 1, "a table without pictures");
    let time = names.iter().position(|name| name.eq_ignore_ascii_case("timecode"));
    let span = time.and_then(|at| Some(clock(rows.last()?.get(at)?, 60.0)? - clock(rows[0].get(at)?, 60.0)?)).filter(|span| *span > 0.0);
    // A phone films 60 pictures a second and leaves some out when it gets warm.
    let fps = span.map_or(60.0, |span| ((rows.len() - 1) as f64 / span).round() as f32);
    let mut curves = BTreeMap::new();
    let mut head = Vec::new();
    let column = |wanted: &str| names.iter().position(|name| name.eq_ignore_ascii_case(wanted));
    let turns = [column("HeadPitch"), column("HeadRoll"), column("HeadYaw")];
    for (frame, row) in rows.iter().enumerate() {
        let number = |at: usize| row.get(at).and_then(|it| it.parse::<f32>().ok()).unwrap_or(0.0);
        for (at, name) in names.iter().enumerate() {
            controls.add(name, number(at), frame, rows.len(), &mut curves);
        }
        if let [Some(pitch), Some(roll), Some(yaw)] = turns {
            head.push(glam::Quat::from_euler(glam::EulerRot::ZXY, number(yaw), -number(pitch), number(roll)));
        }
    }
    ensure!(!curves.is_empty(), "no column of it is a shape of a face");
    Ok(Source::Face { fps, curves, head })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ours() -> Controls {
        Controls::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/Motion/arkit.json")).unwrap()
    }

    #[test]
    fn every_shape_of_a_phone_is_there() {
        assert_eq!(ours().count(), 52);
    }

    #[test]
    fn a_table_of_a_phone_becomes_curves() {
        let table = "Timecode,BlendshapeCount,EyeBlinkLeft,JawOpen,HeadYaw,HeadPitch,HeadRoll\n10:00:00:00.0,61,0,0.2,0,0,0\n10:00:00:01.0,61,1,0.4,0.1,0,0\n10:00:00:02.0,61,0.5,0.6,0.1,0,0\n";
        let Source::Face { fps, curves, head } = phone(table, &ours()).unwrap() else { panic!("a face") };
        assert_eq!((fps, head.len()), (60.0, 3));
        assert_eq!(curves["CTRL_expressions_eyeBlinkL"], [0.0, 1.0, 0.5]);
        assert_eq!(curves["CTRL_expressions_jawOpen"], [0.2, 0.4, 0.6]);
    }
}
