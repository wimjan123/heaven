//! Prepare a body for a change of clothes. Remove hidden skin inside shoes and match garment colours on painted layers.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use heaven_asset::{
    blob::{Blobs, Writer},
    raw, trail,
};
use rayon::prelude::*;

use crate::Store;

/// Which part of the skin is briefs (green) and which an undershirt (red).
const UNDERWEAR: &str = "/MetaHumanCharacter/Textures/Shared/1K/T_Underwear_M";
const COLOR: &str = "Basecolor Baked";
const OTHERS: [&str; 3] = ["SRMF Baked", "Normal Baked", "Scatter Baked"];
/// Raise this when the same clothes should give another body.
const VERSION: u32 = 5;

/// Where the face meets the body, and the material on either side of the join.
#[derive(Clone, Copy)]
pub struct Shoulders<'a> {
    pub donor: &'a str,
    pub face: &'a str,
    pub body: &'a str,
    pub material: &'a str,
    pub tint: Option<[f32; 3]>,
}

/// The two meshes share points, but the maps are unwrapped differently on each side.
fn neckline(face: &Blobs, body: &Blobs) -> Result<Vec<(Vec2, Vec2)>> {
    let place = |p: &Vec3| (*p * 1000.0).round().as_ivec3();
    let below: std::collections::HashMap<_, _> = body.get::<Vec3>("points")?.iter().map(place).zip(body.get::<Vec2>("uv0")?).collect();
    Ok(face.get::<Vec3>("points")?.iter().zip(face.get::<Vec2>("uv0")?).filter_map(|(p, uv)| Some((*uv, **below.get(&place(p))?))).collect())
}

/// Match the colour and shine locally along the bottom of the face map. The seam wraps around
/// the neck. Average a few adjacent samples to leave pores intact and taper off over about 3 cm.
fn blend(face: &mut Picture, body: &Picture, seam: &[(Vec2, Vec2)]) {
    if seam.is_empty() {
        return;
    }
    let sample = |picture: &Picture, uv: Vec2| {
        let (w, h) = picture.size();
        let uv = uv - uv.floor();
        picture.texels[(uv.y * h as f32) as usize * w + (uv.x * w as f32) as usize].map(f32::from)
    };
    let differences: Vec<_> = seam
        .iter()
        .map(|(a, b)| {
            let (mine, theirs) = (sample(face, *a), sample(body, *b));
            (a.x, Vec3::from_array(std::array::from_fn(|k| theirs[k] - mine[k])))
        })
        .collect();
    let (w, h) = face.size();
    let edge = seam.iter().map(|(uv, _)| uv.y).sum::<f32>() / seam.len() as f32;
    let delta: Vec<Vec3> = (0..w)
        .map(|i| {
            let x = (i as f32 + 0.5) / w as f32;
            let (mut sum, mut total) = (Vec3::ZERO, 0.0f32);
            for (u, difference) in &differences {
                let d = (x - u).abs();
                let weight = (1.0 - d.min(1.0 - d) / 0.04).max(0.0);
                sum += difference * weight;
                total += weight;
            }
            sum / total.max(1e-6)
        })
        .collect();
    for (y, row) in face.texels.chunks_exact_mut(w).enumerate() {
        let t = (1.0 - (edge - (y as f32 + 0.5) / h as f32) / 0.055).clamp(0.0, 1.0);
        if t == 0.0 {
            continue;
        }
        for (texel, change) in row.iter_mut().zip(&delta) {
            for k in 0..3 {
                texel[k] = (f32::from(texel[k]) + change[k] * t * t * (3.0 - 2.0 * t)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// What a body has to be for some clothes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Under {
    /// The whole body, and the exported one that knows how its helper joints move.
    pub whole: String,
    pub muscles: String,
    /// How the joints begin whose skin nobody sees.
    pub hides: Vec<String>,
    /// Linear, as the wardrobe has it.
    pub underwear: Option<[f32; 3]>,
    /// A body without an undershirt, for a neckline that shows the chest.
    pub bare: Option<String>,
    /// A material in the tone of the painted face.
    pub tone: Option<String>,
}

/// What it was made out of stands in every raw file that did not come out of Unreal.
#[derive(serde::Serialize)]
struct Made<'a, T: serde::Serialize> {
    made: &'a str,
    #[serde(flatten)]
    of: &'a T,
}

struct Picture {
    about: raw::Texture,
    texels: Vec<[u8; 4]>,
}

impl Picture {
    fn open(store: &Store, name: &str) -> Result<Self> {
        let file = store.raw(name)?;
        let about: raw::Texture = file.header()?;
        ensure!(about.format == "rgba8", "{name} holds {}", about.format);
        Ok(Self { texels: file.get::<[u8; 4]>("texels")?.to_vec(), about })
    }

    fn size(&self) -> (usize, usize) {
        (self.about.width as usize, self.about.height as usize)
    }

    fn save(&self, path: &Path, source: &str, made: &str) -> Result<()> {
        let mut out = Writer::default();
        out.put("texels", "u8x4", &self.texels);
        out.save(path, "texture", &Made { made, of: &raw::Texture { source: source.into(), ..self.about.clone() } })
    }
}

/// As `FLinearColor::ToFColor`.
fn display(linear: f32) -> u8 {
    let it = linear.clamp(0.0, 1.0);
    let it = if it <= 0.003_130_8 { it * 12.92 } else { 1.055 * it.powf(1.0 / 2.4) - 0.055 };
    (it * 255.999) as u8
}

/// The briefs, and the undershirt on somebody whose skin is grey there, in one colour.
fn paint_underwear(skin: &mut Picture, mask: &Picture, tone: [f32; 3]) {
    let ((wide, high), (across, down)) = (skin.size(), mask.size());
    let (mut grey, mut count) = (0i64, 0i64);
    for y in (0..down).step_by(4) {
        for x in (0..across).step_by(4).filter(|x| mask.texels[y * across + x][0] >= 250) {
            let it = skin.texels[y * high / down * wide + x * wide / across];
            let part = &it[..3];
            grey += i64::from(part.iter().max().copied().unwrap_or(0)) - i64::from(part.iter().min().copied().unwrap_or(0));
            count += 1;
        }
    }
    let shirt = count > 0 && grey < count * 15;
    paint(skin, mask, tone.map(display), |it| if shirt { it[0].max(it[1]) } else { it[1] });
}

/// One colour wherever `part` of the mask says so.
fn paint(skin: &mut Picture, mask: &Picture, paint: [u8; 3], part: impl Fn([u8; 4]) -> u8 + Sync) {
    let ((wide, high), (across, down)) = (skin.size(), mask.size());
    let at = |x: i64, y: i64| {
        let it = mask.texels[y.clamp(0, down as i64 - 1) as usize * across + x.clamp(0, across as i64 - 1) as usize];
        f32::from(part(it)) / 255.0
    };
    skin.texels.par_chunks_mut(wide).enumerate().for_each(|(y, row)| {
        let v = (y as f32 + 0.5) * down as f32 / high as f32 - 0.5;
        for (x, texel) in row.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) * across as f32 / wide as f32 - 0.5;
            let (i, j) = (u.floor() as i64, v.floor() as i64);
            let mut share = 0.0f32;
            // Between its pixels the edge is blended, and a few pixels are added against a grey rim.
            for dy in -1..=2 {
                for dx in -1..=2 {
                    let (a, b) = ((i + dx) as f32 - u, (j + dy) as f32 - v);
                    share = share.max(at(i + dx, j + dy) * (2.0 - (a * a + b * b).sqrt()).clamp(0.0, 1.0));
                }
            }
            if share > 0.0 {
                (0..3).for_each(|k| texel[k] = (f32::from(texel[k]) + share * (f32::from(paint[k]) - f32::from(texel[k]))) as u8);
            }
        }
    });
}

/// The straps of the undershirt on the skin of a face, which runs down to the chest: what is grey in its lowest tenth. None for
/// somebody without them.
fn straps(skin: &Picture, tint: Option<[f32; 3]>) -> Option<Picture> {
    let (wide, high) = skin.size();
    let first = wide * (high * 9 / 10);
    let mut texels = vec![[0u8; 4]; wide * high];
    // Body tinting can fade in from the throat down, over the straps too.
    // Undo that tint only for finding grey. Sample the finished skin for the repair.
    let tint = Vec3::from_array(tint.unwrap_or([1.0; 3]));
    for (y, row) in texels.chunks_exact_mut(wide).enumerate().skip(first / wide) {
        let down = (((y as f32 + 0.5) / high as f32 - 0.82) / 0.14).clamp(0.0, 1.0);
        let scale = Vec3::ONE.lerp(tint, down);
        for (to, &[r, g, b, _]) in row.iter_mut().zip(&skin.texels[y * wide..]) {
            let original = Vec3::from_array([r, g, b].map(f32::from)) / scale;
            if original.max_element() - original.min_element() < 10.0 {
                to[0] = 255;
            }
        }
    }
    let many = texels[first..].iter().filter(|it| it[0] > 0).count();
    (many * 50 > wide * high - first).then(|| Picture { about: skin.about.clone(), texels })
}

/// A strap ends on the shoulder, well before the seam between the meshes. Sample the colour
/// and shine of the surrounding skin on both maps. Keep the donor's fine detail, but match
/// the local difference and feather the edge over the same distance as at the neck.
fn shoulders(skin: &mut Picture, donor: &Picture, mask: &Picture, tone: bool) -> Result<()> {
    let (w, h) = skin.size();
    ensure!(donor.size() == (w, h), "two faces have skins of other sizes");
    let (mw, mh) = mask.size();
    // Work out the correction on a small grid. The straps are in the bottom tenth of the map.
    const N: usize = 256;
    const ROWS: usize = 48;
    const FADE: usize = 14; // 0.055 of the texture height, about 3 cm
    let mut covered = vec![false; N * ROWS];
    for y in mh * 9 / 10..mh {
        for x in 0..mw {
            if mask.texels[y * mw + x][0] != 0 {
                covered[(y * N / mh - (N - ROWS)) * N + x * N / mw] = true;
            }
        }
    }
    let distance: Vec<f32> = (0..covered.len())
        .into_par_iter()
        .map(|k| {
            let (x, y) = (k % N, k / N);
            let mut d = FADE * FADE;
            for v in y.saturating_sub(FADE)..=(y + FADE).min(ROWS - 1) {
                for u in x.saturating_sub(FADE)..=(x + FADE).min(N - 1) {
                    if covered[v * N + u] {
                        d = d.min(x.abs_diff(u).pow(2) + y.abs_diff(v).pow(2));
                    }
                }
            }
            (d as f32).sqrt()
        })
        .collect();
    let mut samples = Vec::new();
    if tone {
        for (k, d) in distance.iter().enumerate() {
            if !(3.0..=7.0).contains(d) {
                continue;
            }
            let (x, y) = (k % N, k / N);
            let at = (y + N - ROWS) * h / N * w + x * w / N;
            let value = |p: &Picture| glam::Vec4::from_array(p.texels[at].map(f32::from));
            samples.push((Vec2::new(x as f32, y as f32), value(skin) - value(donor)));
        }
    }
    let change: Vec<_> = distance
        .par_iter()
        .enumerate()
        .map(|(k, d)| {
            let t = ((FADE as f32 - d) / (FADE - 2) as f32).clamp(0.0, 1.0);
            let mut sum = glam::Vec4::ZERO;
            let mut total = 0.0f32;
            if t > 0.0 {
                let at = Vec2::new((k % N) as f32, (k / N) as f32);
                for (p, diff) in &samples {
                    let weight = (1.0 + at.distance_squared(*p) / 36.0).powi(-2);
                    sum += diff * weight;
                    total += weight;
                }
            }
            (sum / total.max(1e-8), t * t * (3.0 - 2.0 * t))
        })
        .collect();
    skin.texels.par_chunks_mut(w).enumerate().skip(h * (N - ROWS) / N).for_each(|(y, row)| {
        for (x, texel) in row.iter_mut().enumerate() {
            let u = ((x as f32 + 0.5) * N as f32 / w as f32 - 0.5).clamp(0.0, N as f32 - 1.001);
            let v = ((y as f32 + 0.5) * N as f32 / h as f32 - 0.5 - (N - ROWS) as f32).clamp(0.0, ROWS as f32 - 1.001);
            let k = v as usize * N + u as usize;
            let across = |i: usize| {
                let ((a, t), (b, s)) = (change[i], change[i + 1]);
                (a.lerp(b, u.fract()), t + (s - t) * u.fract())
            };
            let ((a, t), (b, s)) = (across(k), across(k + N));
            let amount = t + (s - t) * v.fract();
            if amount > 0.0 {
                let delta = a.lerp(b, v.fract());
                for (i, channel) in texel.iter_mut().enumerate() {
                    let target = f32::from(donor.texels[y * w + x][i]) + delta[i];
                    *channel = (f32::from(*channel) + amount * (target - f32::from(*channel))).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    });
    Ok(())
}

/// The skin of somebody without an undershirt where this one has hers. `tone` brings the two skins together, for the colour.
fn remove_undershirt(skin: &mut Picture, donor: &Picture, mask: &Picture, tone: bool) -> Result<()> {
    const REACH: i64 = 7;
    const FULL: f32 = 4.0;
    let ((wide, high), (across, down)) = (skin.size(), mask.size());
    ensure!(donor.size() == (wide, high), "two bodies have skins of other sizes");
    // The seam of the shirt runs a little past the mask, so that goes along and fades out after it.
    let mut share = vec![0.0f32; across * down];
    let shirt: Vec<bool> = mask.texels.iter().map(|it| it[0] >= 128).collect();
    share.par_chunks_mut(across).enumerate().for_each(|(y, row)| {
        for (x, cell) in row.iter_mut().enumerate() {
            for v in (y as i64 - REACH).max(0)..=(y as i64 + REACH).min(down as i64 - 1) {
                for u in (x as i64 - REACH).max(0)..=(x as i64 + REACH).min(across as i64 - 1) {
                    if shirt[v as usize * across + u as usize] {
                        let far = ((u - x as i64).pow(2) as f32 + (v - y as i64).pow(2) as f32).sqrt();
                        *cell = cell.max(((REACH as f32 - far) / (REACH as f32 - FULL)).clamp(0.0, 1.0));
                    }
                }
            }
        }
    });
    let (mut mine, mut theirs) = ([0.0f64; 3], [0.0f64; 3]);
    if tone {
        // The two skins compared just outside the shirt.
        for y in (24..down - 24).step_by(2) {
            for x in (24..across - 24).step_by(2) {
                let near =
                    [y * across + x - 20, y * across + x + 20, (y - 20) * across + x, (y + 20) * across + x].iter().map(|it| share[*it]).fold(0.0, f32::max);
                if share[y * across + x] > 0.0 || near <= 0.0 || mask.texels[y * across + x][1] > 0 {
                    continue;
                }
                let at = y * high / down * wide + x * wide / across;
                (0..3).for_each(|k| {
                    mine[k] += f64::from(skin.texels[at][k]);
                    theirs[k] += f64::from(donor.texels[at][k])
                });
            }
        }
    }
    let tone: [f64; 3] = std::array::from_fn(|k| if tone && theirs.iter().all(|it| *it > 0.0) { mine[k] / theirs[k] } else { 1.0 });
    skin.texels.par_chunks_mut(wide).enumerate().for_each(|(y, row)| {
        let v = ((y as f32 + 0.5) * down as f32 / high as f32 - 0.5).clamp(0.0, down as f32 - 1.001);
        for (x, texel) in row.iter_mut().enumerate() {
            let u = ((x as f32 + 0.5) * across as f32 / wide as f32 - 0.5).clamp(0.0, across as f32 - 1.001);
            let (i, j) = (u as usize, v as usize);
            let at = |i: usize, j: usize| share[j * across + i];
            let mix = |a: f32, b: f32, t: f32| a + t * (b - a);
            let part = mix(mix(at(i, j), at(i + 1, j), u - i as f32), mix(at(i, j + 1), at(i + 1, j + 1), u - i as f32), v - j as f32);
            if part > 0.0 {
                let from = donor.texels[y * wide + x];
                for k in 0..4 {
                    let to = f64::from(from[k]) * if k < 3 { tone[k] } else { 1.0 };
                    texel[k] = (f64::from(texel[k]) + f64::from(part) * (to - f64::from(texel[k])) + 0.5).floor().clamp(0.0, 255.0) as u8;
                }
            }
        }
    });
    Ok(())
}

/// The triangles that stay, with the runs of the sections counted again.
/// `covered` are points that lie under clothes at every moment.
fn without(file: &Blobs, about: &mut raw::Skin, hides: &[String], covered: &[u32]) -> Result<Vec<u32>> {
    let ours: Vec<bool> = about.bones.iter().map(|bone| hides.iter().any(|it| bone.name.starts_with(it.as_str()))).collect();
    let (joints, weights): (&[u16], &[u16]) = (bytemuck::cast_slice(file.bytes("joints")?), bytemuck::cast_slice(file.bytes("weights")?));
    let many = about.influences as usize;
    let mut gone: Vec<bool> = joints
        .par_chunks_exact(many)
        .zip(weights.par_chunks_exact(many))
        .map(|(joints, weights)| {
            joints.iter().zip(weights).filter(|(joint, _)| ours[usize::from(**joint)]).map(|(_, weight)| u32::from(*weight)).sum::<u32>() > 32767
        })
        .collect();
    for at in covered {
        *gone.get_mut(*at as usize).context("clothes that were made on another body")? = true;
    }
    let indices = file.get::<u32>("indices")?;
    let mut out = Vec::with_capacity(indices.len());
    for section in &mut about.sections {
        let first = out.len() as u32;
        let run = &indices[section.first as usize..(section.first + section.count) as usize];
        out.extend(run.chunks_exact(3).filter(|corners| !corners.iter().all(|it| gone[*it as usize])).flatten());
        (section.first, section.count) = (first, out.len() as u32 - first);
    }
    Ok(out)
}

impl Store {
    /// Every file with a colour that goes into the skin: the materials, and the pictures they name.
    fn skins(&self, wish: &Under) -> Result<Vec<String>> {
        let mut out: Vec<String> = wish.underwear.iter().map(|_| UNDERWEAR.to_owned()).collect();
        for body in [&wish.whole].into_iter().chain(&wish.bare) {
            let skin: raw::Skin = self.raw(body)?.header()?;
            out.extend([body.clone(), skin.slots.into_iter().next().context("a body without skin")?.material]);
        }
        out.extend(wish.tone.clone());
        for material in out.clone().iter().filter(|it| *it != UNDERWEAR) {
            let file = self.raw(material)?;
            if file.kind() == "material" {
                let about: raw::Material = file.header()?;
                out.extend([COLOR].iter().chain(&OTHERS).filter_map(|map| about.textures.get(*map)).filter(|it| !it.is_empty()).cloned());
            }
        }
        Ok(out)
    }

    /// The skin of a face with the straps of her undershirt in the colour of her underwear, or None when it has none. Unreal
    /// never painted those, because the approved clothes hide them. `bare` is the skin of a face without straps, for clothes that
    /// show the shoulders: then they go altogether.
    pub fn face_under(&self, who: &str, skin: &str, underwear: [f32; 3], bare: Option<Shoulders<'_>>) -> Result<Option<String>> {
        let mut about: raw::Material = self.raw(skin)?.header()?;
        let color = about.textures.get(COLOR).cloned().with_context(|| format!("{skin} has no {COLOR}"))?;
        let mut told = format!("{VERSION} {underwear:?} {} {}", self.stamp(skin)?, self.stamp(&color)?);
        if let Some(bare) = bare {
            told += &format!(" shoulders2 {} {} {} {}", self.stamp(bare.donor)?, self.stamp(bare.face)?, self.stamp(bare.body)?, bare.material);
            if let Some(tint) = bare.tint {
                told += &format!(" tint {tint:?}");
            }
        }
        let key = format!("{:016x}", crate::short(&told));
        let name = |kind: &str| format!("/Game/Cast/Bodies/{kind}_{who}_Face.{key}");
        if self.raw_path(&name("MI")).exists() {
            return Ok(Some(name("MI")));
        }
        // Without the pixels of her face it stays as it came, see `body_under`. Another machine can have one of these pictures whole and the
        // next one without its pixels, so all of them count.
        if self.sealed.is_some() {
            return Ok(None);
        }
        let mut needs = vec![color.clone()];
        if let Some(bare) = bare {
            let [donor, body]: [raw::Material; 2] = [self.raw(bare.donor)?.header()?, self.raw(bare.material)?.header()?];
            needs.extend([&about, &donor, &body].into_iter().flat_map(|it| [COLOR].into_iter().chain(OTHERS).filter_map(|map| it.textures.get(map))).cloned());
        }
        for name in &needs {
            if self.raw(name)?.header::<serde_json::Value>()?["lean"] == true {
                return Ok(None);
            }
        }
        let mut color = Picture::open(self, &color)?;
        let Some(mask) = straps(&color, bare.and_then(|it| it.tint)) else { return Ok(None) };
        let root = self.own.as_deref().unwrap_or(&self.shared).join("raw");
        let path = |name: &str| root.join(crate::file(name));
        if let Some(bare) = bare {
            let seam = neckline(&self.raw(bare.face)?, &self.raw(bare.body)?)?;
            let body: raw::Material = self.raw(bare.material)?.header()?;
            let bare = bare.donor;
            let donor: raw::Material = self.raw(bare)?.header()?;
            shoulders(&mut color, &Picture::open(self, donor.textures.get(COLOR).with_context(|| format!("{bare} has no {COLOR}"))?)?, &mask, true)?;
            blend(&mut color, &Picture::open(self, body.textures.get(COLOR).context("a body without colour")?)?, &seam);
            // Its hem and its weave are in the other maps too.
            for (map, short) in OTHERS.into_iter().zip(["TS", "TN", "TC"]) {
                let (Some(mine), Some(theirs)) = (about.textures.get(map), donor.textures.get(map)) else { continue };
                let (mut mine, theirs) = (Picture::open(self, mine)?, Picture::open(self, theirs)?);
                if mine.size() == theirs.size() {
                    shoulders(&mut mine, &theirs, &mask, map == OTHERS[0])?;
                    if map == OTHERS[0] {
                        blend(&mut mine, &Picture::open(self, body.textures.get(map).context("a body without a surface map")?)?, &seam);
                    }
                    mine.save(&path(&name(short)), &name(short), &key)?;
                    about.textures.insert(map.into(), name(short));
                }
            }
        } else {
            paint(&mut color, &mask, underwear.map(display), |it| it[0]);
        }
        color.save(&path(&name("T")), &name("T"), &key)?;
        about.textures.insert(COLOR.into(), name("T"));
        about.source = name("MI");
        Writer::default().save(&path(&name("MI")), "material", &Made { made: &key, of: &about })?;
        Ok(Some(name("MI")))
    }

    /// Whether a garment says itself which skin lies under it.
    pub fn covers(&self, cloth: &str) -> Result<bool> {
        Ok(self.raw(cloth)?.had("covers"))
    }

    /// A body of [`Store::body_under`] without the skin that these garments hide. It keeps the skin as it was painted there, and
    /// moves with the joints of that one, so this takes no longer than writing it down.
    pub fn body_cut(&self, who: &str, body: &str, cloths: &[String]) -> Result<String> {
        let mut told = format!("{VERSION} {body} {}", self.stamp(body)?);
        for name in cloths {
            told += &format!(" {name} {}", self.stamp(name)?);
        }
        let key = format!("{:016x}", crate::short(&told));
        let made = format!("/Game/Worn/{who}/SK_{who}.{key}");
        self.wears_now(who, &key);
        if self.raw_path(&made).exists() {
            return Ok(made);
        }
        trail::whole(&self.raw_path(body));
        let file = self.raw(body)?;
        let mut about: raw::Skin = file.header()?;
        let (mut covered, mut points) = (Vec::new(), file.get::<[f32; 3]>("points")?.to_vec());
        for name in cloths {
            let cloth = self.raw(name)?;
            covered.extend_from_slice(cloth.get::<u32>("covers")?);
            if cloth.has("foot_raw") {
                for (k, at) in cloth.get::<u32>("foot_raw")?.iter().zip(cloth.get::<[f32; 3]>("foot_raw_at")?) {
                    *points.get_mut(*k as usize).context("shoes that were put on another body")? = *at;
                }
            }
        }
        let indices = without(&file, &mut about, &[], &covered)?;
        about.source.clone_from(&made);
        about.dna = serde_json::Value::Null;
        let mut out = Writer::default();
        for (entry, of) in file.names().filter(|(entry, _)| !["points", "indices", "dna", "whole"].contains(entry)) {
            out.copy(entry, &of.kind, file.bytes(entry)?);
        }
        out.put("points", "f32x3", &points).put("indices", "u32", &indices);
        out.save(&self.worn_root().join(crate::file(&made)), "skin", &about)?;
        Ok(made)
    }

    /// The raw file of a body for some clothes, made when nobody needed it before. `who` only gives it a name, and `cloths` are
    /// garments that say which skin lies under them ([`Store::covers`]).
    pub fn body_under(&self, who: &str, wish: &Under, cloths: &[String]) -> Result<String> {
        let mut told = format!("{VERSION} {wish:?} {} {}", self.stamp(&wish.whole)?, self.stamp(&wish.muscles)?);
        let mut paint = format!("{VERSION} {:?} {:?} {:?}", wish.underwear, wish.bare, wish.tone);
        for name in self.skins(wish)? {
            let stamp = self.stamp(&name)?;
            told += &format!(" {stamp}");
            paint += &format!(" {stamp}");
        }
        let whole_paint = format!("/Game/Cast/Bodies/MI_{who}.{:016x}", crate::short(&told));
        for name in cloths {
            told += &format!(" {name} {}", self.stamp(name)?);
        }
        let key = format!("{:016x}", crate::short(&told));
        // Which skin lies under clothes changes with every garment, and how it is painted does not. So other clothes only ask for
        // another mesh, also on a machine that has pictures without their pixels.
        let paint = if cloths.is_empty() { key.clone() } else { format!("{:016x}", crate::short(&paint)) };
        let name = |kind: &str| format!("/Game/Cast/Bodies/{kind}_{who}.{}", if ["SK", "Painted"].contains(&kind) { &key } else { &paint });
        let made = name("SK");
        if self.sealed.is_some() || self.raw_path(&made).exists() {
            return Ok(made);
        }
        // A remote machine may lack raw skin pixels unless exported (`--raw`) or clean body textures were pre-baked.
        // There she keeps the skin she came with, under another name, so that the clean one counts as soon as it comes.
        // A new set of covers changes the mesh, but the shared whole body already has the right paint.
        let ready = [name("MI"), whole_paint].into_iter().find(|it| self.raw_path(it).exists());
        let lean = ready.is_none()
            && wish.underwear.is_some()
            && self.skins(wish)?.iter().any(|name| self.raw(name).and_then(|it| it.header::<serde_json::Value>()).is_ok_and(|it| it["lean"] == true));
        let made = if lean { name("Painted") } else { made };
        if lean {
            trail::lost(format!("the underwear of {who} stays as Unreal painted it, because the pixels of her skin are not here"));
            if self.raw_path(&made).exists() {
                return Ok(made);
            }
        }
        let root = self.own.as_deref().unwrap_or(&self.shared).join("raw");
        let path = |name: &str| root.join(crate::file(name));
        let (file, muscles) = (self.raw(&wish.whole)?, self.raw(&wish.muscles)?);
        let (mut about, moves): (raw::Skin, raw::Skin) = (file.header()?, muscles.header()?);
        let mut covered = Vec::new();
        for name in cloths {
            covered.extend_from_slice(self.raw(name)?.get::<u32>("covers")?);
        }
        let indices = without(&file, &mut about, &wish.hides, &covered)?;
        let slot = about.slots.first_mut().context("a body without skin")?;
        if let Some(tone) = &wish.tone {
            slot.material.clone_from(tone);
        }
        if let Some(material) = ready {
            slot.material = material;
        } else if let Some(underwear) = wish.underwear.filter(|_| !lean) {
            let mask = Picture::open(self, UNDERWEAR)?;
            let mut skin: raw::Material = self.raw(&slot.material)?.header()?;
            let texture = |of: &raw::Material, map: &str| of.textures.get(map).cloned().with_context(|| format!("{} has no {map}", of.source));
            let mut color = Picture::open(self, &texture(&skin, COLOR)?)?;
            if let Some(bare) = &wish.bare {
                let other: raw::Skin = self.raw(bare)?.header()?;
                let other: raw::Material = self.raw(&other.slots.first().context("a body without skin")?.material)?.header()?;
                remove_undershirt(&mut color, &Picture::open(self, &texture(&other, COLOR)?)?, &mask, true)?;
                for (map, short) in OTHERS.into_iter().zip(["TS", "TN", "TC"]) {
                    let mut own = Picture::open(self, &texture(&skin, map)?)?;
                    remove_undershirt(&mut own, &Picture::open(self, &texture(&other, map)?)?, &mask, false)?;
                    own.save(&path(&name(short)), &name(short), &paint)?;
                    skin.textures.insert(map.into(), name(short));
                }
            }
            paint_underwear(&mut color, &mask, underwear);
            color.save(&path(&name("T")), &name("T"), &paint)?;
            skin.textures.insert(COLOR.into(), name("T"));
            skin.source = name("MI");
            // It goes on being what it was a copy of, for the rules of translate.json.
            Writer::default().save(&path(&name("MI")), "material", &Made { made: &paint, of: &skin })?;
            slot.material = name("MI");
        }
        let material = slot.material.clone();
        about.sections.iter_mut().filter(|it| it.slot_index == 0).for_each(|it| it.material.clone_from(&material));
        about.source.clone_from(&made);
        about.dna = moves.dna;
        let mut out = Writer::default();
        let whole = |entry: &str| entry != "indices" && !entry.starts_with("morph");
        for (entry, of) in file.names().filter(|(entry, _)| whole(entry)) {
            out.copy(entry, &of.kind, file.bytes(entry)?);
        }
        if muscles.has("dna") {
            out.copy("dna", "u8", muscles.bytes("dna")?);
        }
        about.morphs.clear();
        out.put("indices", "u32", &indices);
        if !covered.is_empty() {
            // Cloth that swings is pushed by the whole leg, also where nobody sees its skin.
            out.put("whole", "u32", file.get::<u32>("indices")?);
        }
        // The mesh comes last, because its file says that everything is there.
        out.save(&path(&made), "skin", &Made { made: &key, of: &about })?;
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tinted_strap_is_still_grey_under_the_makeup() {
        let mut face = Picture { about: raw::Texture { width: 100, height: 100, ..Default::default() }, texels: vec![[161, 98, 76, 255]; 10_000] };
        let tint = [1.1, 1.2, 1.3];
        for y in 90..100 {
            let down = (((y as f32 + 0.5) / 100.0 - 0.82) / 0.14).min(1.0);
            let [r, g, b] = tint.map(|v| (160.0_f32 * (1.0 + down * (v - 1.0))).round() as u8);
            face.texels[y * 100 + 20..y * 100 + 40].fill([r, g, b, 255]);
        }
        assert!(straps(&face, None).is_none());
        let mask = straps(&face, Some(tint)).unwrap();
        assert_eq!(mask.texels.iter().filter(|it| it[0] > 0).count(), 200);
    }

    #[test]
    fn both_straps_take_the_local_colour_of_their_own_shoulder() {
        let picture = |texel| Picture { about: raw::Texture { width: 256, height: 256, ..Default::default() }, texels: vec![texel; 256 * 256] };
        let mut face = picture([165, 120, 110, 255]);
        let donor = picture([140, 110, 100, 255]);
        let mut mask = picture([0; 4]);
        for y in 225..256 {
            for x in 0..256 {
                let i = y * 256 + x;
                if x > 128 {
                    face.texels[i] = [125, 95, 85, 255];
                }
                if y >= 235 && ((54..74).contains(&x) || (182..202).contains(&x)) {
                    face.texels[i] = [192, 192, 192, 255];
                    mask.texels[i][0] = 255;
                }
            }
        }
        shoulders(&mut face, &donor, &mask, true).unwrap();
        for (x, expected) in [(64, 165), (192, 125)] {
            assert!(face.texels[245 * 256 + x][0].abs_diff(expected) <= 1);
        }
        assert_eq!(face.texels[128 * 256], [165, 120, 110, 255]);
    }

    #[test]
    fn shoulder_tone_meets_the_body_and_fades_before_the_face() {
        let picture = |texel| Picture { about: raw::Texture { width: 100, height: 100, ..Default::default() }, texels: vec![texel; 10_000] };
        let mut face = picture([180, 130, 120, 241]);
        let mut body = picture([100, 100, 100, 255]);
        body.texels[5050] = [164, 125, 110, 255];
        blend(&mut face, &body, &[(Vec2::new(0.505, 0.995), Vec2::new(1.505, 0.505))]);
        assert_eq!(face.texels[9950], [164, 125, 110, 241]);
        assert!((165..180).contains(&face.texels[9650][0]));
        assert_eq!(face.texels[9350], [180, 130, 120, 241]);
        assert_eq!(face.texels[9900], [180, 130, 120, 241]);
    }

    /// On a machine with partial raw textures (one skin map with pixels, the next header-only), keep the original face intact.
    #[test]
    fn a_face_of_which_some_pictures_have_no_pixels_stays_as_it_came() {
        let home = std::env::temp_dir().join(format!("heaven-half-a-face-{}", std::process::id()));
        let store = Store::new(&home);
        let path = |name: &str| home.join("raw").join(crate::file(name));
        for (name, normal) in [("Face", "Lean"), ("Donor", "Whole"), ("Skin", "Whole")] {
            let about = raw::Material {
                textures: [(COLOR.to_owned(), "/Game/Test/Whole".to_owned()), (OTHERS[1].to_owned(), format!("/Game/Test/{normal}"))].into(),
                ..Default::default()
            };
            Writer::default().save(&path(&format!("/Game/Test/{name}")), "material", &about).unwrap();
        }
        for (name, lean) in [("Whole", false), ("Lean", true), ("Mesh", false)] {
            Writer::default().save(&path(&format!("/Game/Test/{name}")), "texture", &serde_json::json!({"lean": lean})).unwrap();
        }
        let shoulders = Shoulders { donor: "/Game/Test/Donor", face: "/Game/Test/Mesh", body: "/Game/Test/Mesh", material: "/Game/Test/Skin", tint: None };
        assert_eq!(store.face_under("Sample", "/Game/Test/Face", [0.01; 3], Some(shoulders)).unwrap(), None);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn new_covers_reuse_the_clean_whole_body_without_source_pixels() {
        let home = std::env::temp_dir().join(format!("heaven-covered-{}", std::process::id()));
        let store = Store::new(&home);
        let path = |name: &str| home.join("raw").join(crate::file(name));
        let wish = Under { whole: "/Game/Test/Whole".into(), muscles: "/Game/Test/Body".into(), underwear: Some([0.01; 3]), ..Default::default() };
        let skin = raw::Skin {
            slots: vec![raw::Slot { material: "/Game/Test/Grey".into(), ..Default::default() }],
            sections: vec![raw::Section { count: 6, ..Default::default() }],
            bones: vec![raw::Bone::default()],
            influences: 1,
            ..Default::default()
        };
        let mut mesh = Writer::default();
        mesh.put("indices", "u32", &[0u32, 1, 2, 1, 2, 3]).put("joints", "u16", &[0u16; 4]).put("weights", "u16", &[65535u16; 4]);
        mesh.save(&path(&wish.whole), "skin", &skin).unwrap();
        mesh.save(&path(&wish.muscles), "skin", &skin).unwrap();
        Writer::default().save(&path(UNDERWEAR), "texture", &serde_json::json!({"lean": true})).unwrap();
        Writer::default().save(&path("/Game/Test/Grey"), "material", &raw::Material::default()).unwrap();
        let cloth = "/Game/Test/NewBoot";
        Writer::default().put("covers", "u32", &[0u32, 1, 2]).save(&path(cloth), "cloth", &serde_json::json!({})).unwrap();
        let first = store.body_under("Test", &wish, &[]).unwrap();
        assert!(first.contains("/Painted_"));
        let clean = first.replace("/Painted_", "/MI_");
        Writer::default().save(&path(&clean), "material", &raw::Material::default()).unwrap();
        let made = store.body_under("Test", &wish, &[cloth.into()]).unwrap();
        assert!(made.contains("/SK_"), "{made}");
        let raw = store.raw(&made).unwrap();
        assert_eq!(raw.header::<raw::Skin>().unwrap().slots[0].material, clean);
        assert_eq!(raw.get::<u32>("indices").unwrap(), &[1, 2, 3]);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    #[ignore = "requires reference body exports and source pixels under HEAVEN_TEST_EXPORTS"]
    fn a_body_under_the_approved_clothes_is_the_one_of_unreal() {
        let home = crate::comparison_exports();
        let own = std::env::temp_dir().join(format!("heaven-under-{}", std::process::id()));
        let store = Store::new(&home).with_own(&own);
        let feet = ["foot", "ball", "bigtoe", "indextoe", "middletoe", "ringtoe", "littletoe", "ankle"].map(String::from).to_vec();
        let fitting = |who: &str| format!("/Game/Reference/{who}/SK_Fitting");
        assert!(store.raw(UNDERWEAR).unwrap().has("texels"), "reference texture has no pixels");
        for (who, folder, bare) in [("A", "A", Some(fitting("B"))), ("B", "B", None)] {
            let muscles = format!("/Game/Reference/{who}/SK_Body");
            let made = store
                .body_under(
                    who,
                    &Under { whole: fitting(folder), muscles: muscles.clone(), hides: feet.clone(), underwear: Some([0.008, 0.007, 0.009]), bare, tone: None },
                    &[],
                )
                .unwrap();
            let (ours, theirs) = (store.raw(&made).unwrap(), store.raw(&muscles).unwrap());
            let middles = |file: &Blobs| {
                let points = file.get::<[f32; 3]>("points").unwrap();
                let mut all: Vec<[i32; 3]> = file
                    .get::<u32>("indices")
                    .unwrap()
                    .chunks_exact(3)
                    .map(|corners| std::array::from_fn(|k| (corners.iter().map(|it| points[*it as usize][k]).sum::<f32>() * 100.0).round() as i32))
                    .collect();
                all.sort_unstable();
                all
            };
            let (a, b) = (middles(&ours), middles(&theirs));
            assert_eq!(a.len(), b.len(), "{who} keeps other skin");
            assert!(a.iter().zip(&b).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| (a - b).abs() > 1)).count() * 1000 < a.len(), "{who} has other skin");
            let skins =
                [&ours, &theirs].map(|file| store.raw(&file.header::<raw::Skin>().unwrap().slots[0].material).unwrap().header::<raw::Material>().unwrap());
            for map in [COLOR].iter().chain(&OTHERS) {
                let [a, b] = [0, 1].map(|k| Picture::open(&store, &skins[k].textures[*map]).unwrap());
                let most = a.texels.par_iter().zip(&b.texels).map(|(a, b)| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap()).max().unwrap();
                assert!(most <= 1, "the {map} of {who} is {most} of 255 off");
            }
        }
        std::fs::remove_dir_all(own).unwrap();
    }

    #[test]
    #[ignore = "requires reference face exports and source pixels under HEAVEN_TEST_EXPORTS"]
    fn the_straps_have_the_colour_of_the_shirt() {
        let home = crate::comparison_exports();
        let own = std::env::temp_dir().join(format!("heaven-straps-{}", std::process::id()));
        let store = Store::new(&home).with_own(&own);
        let skin = |who: &str| format!("/Game/Reference/{who}/MI_Face_Skin");
        assert!(store.raw(UNDERWEAR).unwrap().has("texels"), "reference texture has no pixels");
        let black = [0.008, 0.007, 0.009];
        let made = store.face_under("A", &skin("A"), black, None).unwrap().expect("she has straps");
        let picture = |material: &str| Picture::open(&store, &store.raw(material).unwrap().header::<raw::Material>().unwrap().textures[COLOR]).unwrap();
        let (was, now) = (picture(&skin("A")), picture(&made));
        assert!(straps(&was, None).is_some());
        let first = was.texels.len() * 9 / 10;
        let light = now.texels[first..].iter().filter(|it| it[..3].iter().max().unwrap() - it[..3].iter().min().unwrap() < 10 && it[0] > 60).count();
        assert!(light * 1000 < was.texels.len() - first, "{light} texels of the straps are still light");
        assert!(was.texels[..first / 9 * 8] == now.texels[..first / 9 * 8], "the face itself stays as it is");
        assert_ne!(store.face_under("A", &skin("A"), [0.1; 3], None).unwrap().unwrap(), made, "another colour is another skin");
        assert_eq!(store.face_under("B", &skin("B"), black, None).unwrap(), None, "a skin without straps stays the approved one");
        std::fs::remove_dir_all(own).unwrap();
    }
}
