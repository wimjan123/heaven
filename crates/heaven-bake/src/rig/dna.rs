//! Reads Epic's DNA files, versions 2.2 to 2.8. Big endian. A list begins with how many it has, and a layer is found through
//! the index at the front. Only what the engine uses is kept. Networks are refused, because none of our people has one.

use anyhow::{Context, Result, bail, ensure};

/// Which way an axis of the file points, as Epic numbers them.
const LEFT: u16 = 0;
const RIGHT: u16 = 1;
const UP: u16 = 2;
const DOWN: u16 = 3;
const FRONT: u16 = 4;
const BACK: u16 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Axes(pub [u16; 3]);

impl Axes {
    pub const UNREAL: Self = Self([LEFT, FRONT, UP]);
    /// What Unreal used before 5.9, and still uses for faces that were made then.
    pub const UNREAL_BEFORE: Self = Self([LEFT, DOWN, FRONT]);

    /// The three axes as rows, on axes of Epic's own that go right, up and to the front.
    pub fn rows(self) -> Result<[[f32; 3]; 3]> {
        let row = |axis| {
            Ok(match axis {
                RIGHT => [1.0, 0.0, 0.0],
                LEFT => [-1.0, 0.0, 0.0],
                UP => [0.0, 1.0, 0.0],
                DOWN => [0.0, -1.0, 0.0],
                FRONT => [0.0, 0.0, 1.0],
                BACK => [0.0, 0.0, -1.0],
                other => bail!("the DNA has an axis {other}"),
            })
        };
        Ok([row(self.0[0])?, row(self.0[1])?, row(self.0[2])?])
    }
}

#[derive(Default)]
pub struct Dna {
    pub axes: Axes,
    /// The sense in which each angle turns.
    pub signs: [f32; 3],
    /// Times this an angle of the file is in radians.
    pub angle: f32,
    pub controls: Vec<String>,
    pub joints: Vec<String>,
    /// Against its parent, in centimetres and in angles.
    pub at: Vec<[f32; 3]>,
    pub turn: Vec<[f32; 3]>,
    pub quaternions: Vec<bool>,
    pub shape_names: Vec<String>,
    pub map_names: Vec<String>,
    pub psd_count: usize,
    pub psd: Psd,
    pub groups: Vec<Group>,
    pub shapes: Vec<(u16, u16)>,
    pub maps: Table,
    pub meshes: Vec<Mesh>,
    pub solvers: Vec<Solver>,
    pub poses: Vec<Pose>,
    pub twists: Vec<Spread>,
    pub swings: Vec<Spread>,
}

#[derive(Default)]
pub struct Psd {
    pub rows: Vec<u16>,
    pub columns: Vec<u16>,
    pub values: Vec<f32>,
}

/// A piece of the matrix from controls to bones. A row is nine times the joint, and one of its nine numbers.
pub struct Group {
    pub inputs: Vec<u16>,
    pub outputs: Vec<u16>,
    pub values: Vec<f32>,
}

#[derive(Default)]
pub struct Table {
    pub inputs: Vec<u16>,
    pub outputs: Vec<u16>,
    pub from: Vec<f32>,
    pub to: Vec<f32>,
    pub slope: Vec<f32>,
    pub cut: Vec<f32>,
}

pub struct Mesh {
    pub points: Vec<[f32; 3]>,
    pub shapes: Vec<Target>,
}

/// How far a shape moves each of its points.
pub struct Target {
    pub channel: u16,
    pub points: Vec<u32>,
    pub moves: Vec<[f32; 3]>,
}

pub struct Solver {
    pub inputs: Vec<u16>,
    pub poses: Vec<u16>,
    pub values: Vec<f32>,
    pub radius: f32,
    pub threshold: f32,
    pub additive: bool,
    pub automatic: bool,
    pub distance: u16,
    pub always_whole: bool,
    pub function: u16,
    pub axis: u16,
}

pub struct Pose {
    pub scale: f32,
    pub inputs: Vec<u16>,
    pub outputs: Vec<u16>,
    pub weights: Vec<f32>,
}

pub struct Spread {
    pub weights: Vec<f32>,
    pub joints: Vec<u16>,
    pub inputs: Vec<u16>,
    pub axis: u16,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(count).filter(|end| *end <= self.bytes.len()).context("the DNA is cut off")?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }

    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn u16s(&mut self) -> Result<Vec<u16>> {
        let count = self.u32()? as usize;
        Ok(self.take(count * 2)?.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect())
    }

    fn u32s(&mut self) -> Result<Vec<u32>> {
        let count = self.u32()? as usize;
        Ok(self.take(count * 4)?.chunks_exact(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).collect())
    }

    fn f32s(&mut self) -> Result<Vec<f32>> {
        Ok(self.u32s()?.into_iter().map(f32::from_bits).collect())
    }

    fn text(&mut self) -> Result<String> {
        let count = self.u32()? as usize;
        Ok(String::from_utf8(self.take(count)?.to_vec())?)
    }

    fn many<T>(&mut self, mut read: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        (0..self.u32()?).map(|_| read(self)).collect()
    }

    fn points(&mut self) -> Result<Vec<[f32; 3]>> {
        let (x, y, z) = (self.f32s()?, self.f32s()?, self.f32s()?);
        ensure!(x.len() == y.len() && x.len() == z.len(), "points of the DNA miss a coordinate");
        Ok(x.into_iter().zip(y).zip(z).map(|((x, y), z)| [x, y, z]).collect())
    }

    /// For each level of detail a row, and the lists those rows point at.
    fn levels(&mut self) -> Result<()> {
        self.u16s()?;
        self.many(Self::u16s)?;
        Ok(())
    }

    fn table(&mut self) -> Result<Table> {
        Ok(Table { inputs: self.u16s()?, outputs: self.u16s()?, from: self.f32s()?, to: self.f32s()?, slope: self.f32s()?, cut: self.f32s()? })
    }

    fn spread(&mut self) -> Result<Spread> {
        Ok(Spread { weights: self.f32s()?, joints: self.u16s()?, inputs: self.u16s()?, axis: self.u16()? })
    }
}

impl Dna {
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let mut head = Reader { bytes, at: 0 };
        ensure!(head.take(3)? == b"DNA", "these bytes are no DNA");
        let (generation, version) = (head.u16()?, head.u16()?);
        ensure!(generation == 2 && (2..=8).contains(&version), "DNA {generation}.{version} is unknown");
        let index = head.many(|r| Ok((<[u8; 4]>::try_from(r.take(4)?)?, r.u32()?, r.u32()? as usize, r.u32()?)))?;
        let layer = |name: &[u8; 4]| index.iter().find(|row| row.0 == *name).map(|row| Reader { bytes, at: row.2 });
        let needs = |name: &[u8; 4]| layer(name).with_context(|| format!("the DNA has no {}", String::from_utf8_lossy(name)));

        let mut r = needs(b"desc")?;
        r.text()?;
        (r.u16()?, r.u16()?, r.u16()?);
        r.many(|r| Ok((r.text()?, r.text()?)))?;
        ensure!(r.u16()? == 0, "the DNA is not in centimetres");
        let angle = if r.u16()? == 0 { std::f32::consts::PI / 180.0 } else { 1.0 };
        let axes = Axes([r.u16()?, r.u16()?, r.u16()?]);

        let mut r = needs(b"defn")?;
        for _ in 0..4 {
            r.levels()?;
        }
        r.many(Reader::text)?;
        let controls = r.many(Reader::text)?;
        let joints = r.many(Reader::text)?;
        let shape_names = r.many(Reader::text)?;
        let map_names = r.many(Reader::text)?;
        r.many(Reader::text)?;
        (r.u16s()?, r.u16s()?);
        r.u16s()?;
        let (at, turn) = (r.points()?, r.points()?);
        ensure!(at.len() == joints.len() && turn.len() == joints.len(), "joints of the DNA have no rest pose");

        let mut r = needs(b"bhvr")?;
        let psd_count = usize::from(r.u16()?);
        r.table()?;
        let psd = Psd { rows: r.u16s()?, columns: r.u16s()?, values: r.f32s()? };
        (r.u16()?, r.u16()?);
        let groups = r.many(|r| {
            r.u16s()?;
            let group = Group { inputs: r.u16s()?, outputs: r.u16s()?, values: r.f32s()? };
            r.u16s()?;
            ensure!(group.values.len() == group.inputs.len() * group.outputs.len(), "a group of the DNA misses numbers");
            Ok(group)
        })?;
        r.u16s()?;
        let shapes = r.u16s()?.into_iter().zip(r.u16s()?).collect();
        r.u16s()?;
        let maps = r.table()?;

        let meshes = match layer(b"geom") {
            None => Vec::new(),
            Some(mut r) => r.many(|r| {
                r.u32()?;
                let points = r.points()?;
                (r.f32s()?, r.f32s()?);
                r.points()?;
                (r.u32s()?, r.u32s()?, r.u32s()?);
                r.many(Reader::u32s)?;
                r.u16()?;
                r.many(|r| Ok((r.f32s()?, r.u16s()?)))?;
                let shapes = r.many(|r| {
                    let (moves, points) = (r.points()?, r.u32s()?);
                    Ok(Target { channel: r.u16()?, points, moves })
                })?;
                Ok(Mesh { points, shapes })
            })?,
        };

        if let Some(mut r) = layer(b"mlbh") {
            ensure!(r.many(Reader::text)?.is_empty(), "the DNA has a network, which the engine cannot run");
        }
        let (mut solvers, mut scales) = (Vec::new(), Vec::new());
        if let Some(mut r) = layer(b"rbfb") {
            r.levels()?;
            solvers = r.many(|r| {
                (r.u32()?, r.text()?);
                let (inputs, poses, values) = (r.u16s()?, r.u16s()?, r.f32s()?);
                let (radius, threshold) = (r.f32()?, r.f32()?);
                let [kind, automatic, distance, whole, function, axis] = [r.u16()?, r.u16()?, r.u16()?, r.u16()?, r.u16()?, r.u16()?];
                Ok(Solver {
                    inputs,
                    poses,
                    values,
                    radius,
                    threshold,
                    additive: kind == 0,
                    automatic: automatic == 0,
                    distance,
                    always_whole: whole == 1,
                    function,
                    axis,
                })
            })?;
            scales = r.many(|r| {
                r.text()?;
                r.f32()
            })?;
        }
        let mut poses = Vec::new();
        if let Some(mut r) = layer(b"rbfe") {
            r.many(Reader::text)?;
            let rows = r.many(|r| Ok((r.u16s()?, r.u16s()?, r.f32s()?)))?;
            ensure!(rows.len() == scales.len(), "the DNA has poses without a control");
            poses = rows.into_iter().zip(&scales).map(|((inputs, outputs, weights), &scale)| Pose { scale, inputs, outputs, weights }).collect();
        }
        ensure!(poses.len() == scales.len(), "poses of an old DNA have no controls of their own");

        let quaternions = match layer(b"jbmd") {
            None => vec![false; joints.len()],
            Some(mut r) => r.many(|r| {
                let [_, turns, _] = [r.u16()?, r.u16()?, r.u16()?];
                Ok(turns == 1)
            })?,
        };
        ensure!(quaternions.len() == joints.len(), "the DNA does not say how its joints turn");
        let (twists, swings) = match layer(b"twsw") {
            None => (Vec::new(), Vec::new()),
            Some(mut r) => (r.many(Reader::spread)?, r.many(Reader::spread)?),
        };
        let mut signs = [1.0; 3];
        if let Some(mut r) = layer(b"dsce") {
            ensure!(r.u32()? == 0, "the DNA turns in another order than X, Y and Z");
            for sign in &mut signs {
                *sign = r.u32()?.cast_signed() as f32;
            }
        }
        Ok(Self {
            axes,
            signs,
            angle,
            controls,
            joints,
            at,
            turn,
            quaternions,
            shape_names,
            map_names,
            psd_count,
            psd,
            groups,
            shapes,
            maps,
            meshes,
            solvers,
            poses,
            twists,
            swings,
        })
    }
}
