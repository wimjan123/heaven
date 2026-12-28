//! Kinds of surfaces. Each one is a file in shaders/looks with a struct that names what it reads:
//!
//! ```text
//! struct Stone : ILook
//! {
//!     Tex color_map;
//!     float3 tint; // 1 1 1
//!     ...
//!     Surface look(Spot spot) { ... }
//! }
//! ```
//!
//! The engine reads those fields, fills them by name from a [`Material`] and writes the switch that calls the right one. So a
//! new kind of surface is one file, and nothing here or in Rust knows its name.

use std::{
    collections::BTreeMap,
    fmt::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use heaven_asset::pack::Material;

pub const BYTES: usize = 320;
const HEAD: usize = 32;
const NONE: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq)]
enum What {
    Texture,
    /// As many numbers as it needs, and what they are when nobody says.
    Numbers(Vec<f32>),
}

#[derive(Clone, Debug, PartialEq)]
struct Field {
    name: String,
    what: What,
}

#[derive(Clone, Debug)]
struct Kind {
    /// The file, which is also the name materials use.
    file: String,
    name: String,
    fields: Vec<Field>,
}

#[derive(Clone, Debug, Default)]
pub struct Looks {
    kinds: Vec<Kind>,
}

fn parse(file: &str, text: &str) -> Result<Kind> {
    let mut lines = text.lines().map(str::trim);
    let name = lines
        .find_map(|line| line.strip_prefix("struct ")?.split_once(':').filter(|(_, rest)| rest.contains("ILook")).map(|(name, _)| name.trim().to_owned()))
        .context("it has no struct with ILook")?;
    let mut fields = Vec::new();
    for line in lines {
        if line.starts_with("Surface look(") {
            break;
        }
        let (code, note) = line.split_once("//").unwrap_or((line, ""));
        let Some(code) = code.trim().strip_suffix(';') else { continue };
        let Some((kind, name)) = code.split_once(' ') else { continue };
        let many = match kind {
            "Tex" => {
                fields.push(Field { name: name.into(), what: What::Texture });
                continue;
            }
            "float" => 1,
            "float2" => 2,
            "float3" => 3,
            "float4" => 4,
            other => bail!("{name} is a {other}. A look reads Tex, float, float2, float3 or float4"),
        };
        let given: Vec<f32> = note.split_whitespace().map_while(|word| word.trim_end_matches(',').parse().ok()).collect();
        ensure!(given.len() == many, "{name} needs {many} numbers behind //, for when nobody gives them");
        fields.push(Field { name: name.into(), what: What::Numbers(given) });
    }
    let size: usize = fields
        .iter()
        .map(|field| match &field.what {
            What::Texture => 4,
            What::Numbers(many) => many.len() * 4,
        })
        .sum();
    ensure!(size + HEAD <= BYTES, "it reads {size} bytes, and there is room for {}", BYTES - HEAD);
    Ok(Kind { file: file.into(), name, fields })
}

impl Looks {
    pub fn read(shaders: &Path) -> Result<Self> {
        Self::read_all(&[shaders.to_path_buf()])
    }

    /// Read look definitions across multiple shader directories in priority order (first directory wins on stem conflicts).
    pub fn read_all(dirs: &[PathBuf]) -> Result<Self> {
        let mut by_name = BTreeMap::new();
        for shaders in dirs.iter().rev() {
            let Ok(entries) = std::fs::read_dir(shaders.join("looks")) else { continue };
            let mut files: Vec<_> = entries.flatten().map(|it| it.path()).filter(|it| it.extension().is_some_and(|it| it == "slang")).collect();
            files.sort();
            for file in files {
                let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let text = heaven_asset::trail::text(&file)?;
                if text.contains(": ILook") {
                    by_name.insert(name.clone(), parse(&name, &text).with_context(|| format!("{} (looks/{name}.slang)", shaders.display()))?);
                }
            }
        }
        ensure!(!by_name.is_empty(), "there are no looks in the configured shader directories");
        Ok(Self { kinds: by_name.into_values().collect() })
    }

    /// The shader that calls the right look for a material.
    /// Without `PRUNE_KINDS` every look is compiled in (for packed games and `own`). With `PRUNE_KINDS` only looks whose
    /// `KIND_<file>` macro is defined are imported and switched on, keeping stable case indices and avoiding recompiling unused looks.
    pub fn switch(&self) -> String {
        let mut out = String::from("// Written by the engine from the files in looks/.\nimport frame;\nimport look;\nimport corner;\nimport surface;\n");
        for kind in &self.kinds {
            let _ = writeln!(out, "#if !defined(PRUNE_KINDS) || defined(KIND_{})\nimport looks.{};\n#endif", kind.file, kind.file);
        }
        out += "\nSurface look_at(Material *material, Spot spot)\n{\n    switch (material.kind)\n    {\n";
        for (index, kind) in self.kinds.iter().enumerate() {
            let _ = writeln!(out, "#if !defined(PRUNE_KINDS) || defined(KIND_{})", kind.file);
            // The compiler (2026.24.2) crashes when it reads a struct without fields.
            let _ = if kind.fields.is_empty() {
                writeln!(out, "    case {index}: {{ {} it; return it.look(spot); }}", kind.name)
            } else {
                writeln!(out, "    case {index}: return (*({} *)(material + 1)).look(spot);", kind.name)
            };
            out += "#endif\n";
        }
        out += "    default: return Surface.of(spot);\n    }\n}\n\n";
        out + "Surface surface_at(Material *material, Spot spot)\n{\n    Surface surface = look_at(material, spot);\n    // A bent normal that looks away from the viewer would reflect the inside of the wall.\n    float facing = dot(surface.normal, spot.view);\n    if (facing < 0.02) surface.normal = normalize(surface.normal + spot.view * (0.02 - facing));\n    surface.rough = clamp(surface.rough, 0.03, 1.0);\n    return surface;\n}\n\nSurface surface_of(Frame *frame, Hit hit, Spot spot) { return surface_at(material_of(frame, hit), spot); }\n"
    }

    pub fn has(&self, kind: &str) -> bool {
        self.kinds.iter().any(|it| it.file == kind)
    }

    /// The bytes of a material on the card. `texture` gives the number of a picture, or none while it is missing.
    /// The second value names what the look does not know, which is nearly always a typing mistake.
    pub fn bytes(&self, material: &Material, mut texture: impl FnMut(&str) -> Option<u32>) -> Result<([u8; BYTES], Vec<String>)> {
        let index = self.kinds.iter().position(|it| it.file == material.kind).with_context(|| format!("there is no look called {:?}", material.kind))?;
        let kind = &self.kinds[index];
        let alpha = material.textures.get("alpha").and_then(|name| texture(name)).unwrap_or(NONE);
        let mut out = [0u8; BYTES];
        let mut at = 0;
        let mut put = |bytes: [u8; 4]| {
            out[at..at + 4].copy_from_slice(&bytes);
            at += 4;
        };
        put((index as u32).to_le_bytes());
        put((u32::from(material.two_sided)
            | u32::from(material.film) << 1
            | u32::from(material.clear) << 2
            | u32::from(material.kind == "hidden") << 3
            | u32::from(material.kind == "veil") << 4)
            .to_le_bytes());
        put(material.clip.to_le_bytes());
        put(alpha.to_le_bytes());
        // The holes may repeat, and may sit in another channel than alpha.
        let hole = |name: &str, index: usize, usual: f32| material.values.get(name).and_then(|it| it.get(index)).copied().unwrap_or(usual);
        put(hole("alpha_scale", 0, 1.0).to_le_bytes());
        put(hole("alpha_scale", 1, 1.0).to_le_bytes());
        put((hole("alpha_channel", 0, 3.0) as u32).to_le_bytes());
        put(0u32.to_le_bytes());
        let mut known = BTreeMap::from([("alpha", ()), ("alpha_scale", ()), ("alpha_channel", ())]);
        for field in &kind.fields {
            known.insert(&field.name, ());
            match &field.what {
                What::Texture => put(material.textures.get(&field.name).and_then(|name| texture(name)).unwrap_or(NONE).to_le_bytes()),
                What::Numbers(fallback) => {
                    let given = material.values.get(&field.name);
                    if let Some(given) = given {
                        ensure!(given.len() >= fallback.len(), "{} needs {} numbers and got {}", field.name, fallback.len(), given.len());
                    }
                    for index in 0..fallback.len() {
                        put(given.map_or(fallback[index], |it| it[index]).to_le_bytes());
                    }
                }
            }
        }
        let strange = material.textures.keys().chain(material.values.keys()).filter(|name| !known.contains_key(name.as_str())).cloned().collect();
        Ok((out, strange))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STONE: &str = "import look;\n// Blocks.\nstruct Stone : ILook\n{\n    Tex color_map;\n    // How often it repeats.\n    float2 scale; // 2 3\n    float rough; // 0.7, a dry wall\n    Surface look(Spot spot) { float inside; return Surface(); }\n}";

    #[test]
    fn fields_are_found_by_name() {
        let looks = Looks { kinds: vec![parse("stone", STONE).unwrap()] };
        let material = Material {
            kind: "stone".into(),
            textures: BTreeMap::from([("color_map".into(), "/Game/Wall".into())]),
            values: BTreeMap::from([("rough".into(), vec![0.25]), ("ruogh".into(), vec![1.0])]),
            ..Default::default()
        };
        let (bytes, strange) = looks.bytes(&material, |name| (name == "/Game/Wall").then_some(9)).unwrap();
        let word = |index: usize| [bytes[index * 4], bytes[index * 4 + 1], bytes[index * 4 + 2], bytes[index * 4 + 3]];
        assert_eq!(u32::from_le_bytes(word(8)), 9, "the texture comes first");
        assert_eq!([9, 10, 11].map(|index| f32::from_le_bytes(word(index))), [2.0, 3.0, 0.25], "a missing number takes the one in the file");
        assert_eq!(strange, ["ruogh"], "a typing mistake is named");
    }

    #[test]
    fn a_number_without_a_fallback_is_refused() {
        assert!(parse("stone", &STONE.replace("// 2 3", "// 2")).is_err());
    }

    #[test]
    fn extra_shader_directories_add_and_override_looks() {
        let root = std::env::temp_dir().join(format!("heaven-looks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let base = root.join("base");
        let extra = root.join("extra");
        std::fs::create_dir_all(base.join("looks")).unwrap();
        std::fs::create_dir_all(extra.join("looks")).unwrap();
        std::fs::write(base.join("looks/stone.slang"), STONE).unwrap();
        std::fs::write(extra.join("looks/stone.slang"), STONE.replace("0.7", "0.25")).unwrap();
        std::fs::write(extra.join("looks/stripe.slang"), STONE.replace("Stone", "Stripe")).unwrap();

        let looks = Looks::read_all(&[extra.clone(), base.clone()]).unwrap();
        assert!(looks.has("stone") && looks.has("stripe"));
        let (bytes, _) = looks.bytes(&Material { kind: "stone".into(), ..Default::default() }, |_| None).unwrap();
        let rough = f32::from_le_bytes(bytes[44..48].try_into().unwrap());
        assert_eq!(rough, 0.25, "higher-priority overlay replaces base look defaults");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
