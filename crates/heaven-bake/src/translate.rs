//! Map exported materials to Heaven shader looks using JSON translation tables.
//!
//! * `parents` names a base material and maps its parameters to a look. The nearest matching parent wins.
//! * `materials` overrides or replaces a specific material by asset path. An entry without `look` extends its parent rule.
//!   Exported parameters `times <field>`, `plus <field>`, `set <field>`, and `anew` adjust or reset the resolved rule.
//! * `slots` assigns a look by mesh slot name regardless of material path.

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result};
use heaven_asset::{pack, raw};
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Rule {
    look: String,
    hide: bool,
    film: bool,
    textures: BTreeMap<String, String>,
    values: BTreeMap<String, Vec<Value>>,
    two_sided: Option<bool>,
    clear: bool,
    clip: f32,
    widest: BTreeMap<String, u32>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum Value {
    Number(f32),
    Name(String),
    Times(BTreeMap<String, f32>),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Translate {
    parents: BTreeMap<String, Rule>,
    materials: BTreeMap<String, Rule>,
    slots: BTreeMap<String, Rule>,
}

#[derive(Clone, Debug)]
pub enum Found {
    /// Resolved material and per-texture maximum resolution overrides.
    Look(pack::Material, BTreeMap<String, u32>),
    Hidden,
    /// No translation rule matched this material or any of its parents.
    Unknown(String),
}

impl Found {
    /// Layer an overlay material (such as skin ink or decals) on top of a base material.
    pub fn under(self, over: Self) -> Self {
        match (self, over) {
            (Self::Look(mut under, mut widest), Self::Look(over, more)) => {
                under.textures.extend(over.textures);
                under.values.extend(over.values);
                widest.extend(more);
                Self::Look(under, widest)
            }
            (_, Self::Unknown(parent)) => Self::Unknown(parent),
            (under, _) => under,
        }
    }
}

impl Rule {
    fn onto(&self, base: &Self) -> Self {
        let mut out = base.clone();
        out.textures.extend(self.textures.clone());
        out.values.extend(self.values.clone());
        out.widest.extend(self.widest.clone());
        out.two_sided = self.two_sided.or(base.two_sided);
        out
    }
}

impl Translate {
    pub fn read(path: &Path) -> Result<Self> {
        serde_json::from_str(&heaven_asset::trail::text(path)?).with_context(|| format!("{}", path.display()))
    }

    /// Merge another translation table on top of this one; later entries override earlier keys.
    pub fn extend(&mut self, other: Self) {
        self.parents.extend(other.parents);
        self.materials.extend(other.materials);
        self.slots.extend(other.slots);
    }

    /// Read and merge several translation tables in order, such as the engine base table followed by game rules.
    pub fn read_all(paths: &[&Path]) -> Result<Self> {
        let mut out = Self::default();
        for path in paths {
            out.extend(Self::read(path)?);
        }
        Ok(out)
    }

    fn parent(&self, path: &str) -> Option<&Rule> {
        let own = |path: &str| path.strip_prefix("/Game/").and_then(|it| it.split_once("/Materials/")).map(|it| it.1.to_owned());
        self.parents.get(path).or_else(|| {
            let name = own(path)?;
            self.parents.iter().find(|(other, _)| own(other).as_ref() == Some(&name)).map(|it| it.1)
        })
    }

    pub fn find(&self, from: &raw::Material) -> Result<Found> {
        let name = crate::plain(&from.source);
        let copy = || name.contains(".MID_Ink_").then(|| from.parents.iter().find_map(|parent| self.materials.get(crate::plain(parent)))).flatten();
        let (own, base) = (
            self.materials.get(name).filter(|_| !from.scalars.contains_key("anew")).or_else(copy),
            from.parents.iter().find_map(|parent| self.parent(crate::plain(parent))),
        );
        let both = own.zip(base).filter(|(own, _)| own.look.is_empty() && !own.hide).map(|(own, base)| own.onto(base));
        let Some(rule) = both.as_ref().or(own).or(base) else { return Ok(Found::Unknown(from.parents.last().cloned().unwrap_or_else(|| name.into()))) };
        if rule.hide {
            return Ok(Found::Hidden);
        }
        Ok(Self::fill(rule, from))
    }

    /// Look up a material rule assigned directly by mesh slot name.
    pub fn slot(&self, name: &str) -> Option<Found> {
        self.slots.get(name).map(|rule| Self::fill(rule, &raw::Material::default()))
    }

    fn fill(rule: &Rule, from: &raw::Material) -> Found {
        let mut out = pack::Material {
            kind: rule.look.clone(),
            two_sided: rule.two_sided.unwrap_or(from.two_sided),
            clip: rule.clip,
            film: rule.film,
            clear: rule.clear,
            ..Default::default()
        };
        for (slot, wanted) in &rule.textures {
            let texture = if wanted.starts_with('/') { Some(wanted.clone()) } else { from.textures.get(wanted).filter(|it| !it.is_empty()).cloned() };
            if let Some(texture) = texture {
                out.textures.insert(slot.clone(), crate::plain(&texture).into());
            }
        }
        for (slot, wanted) in &rule.values {
            let mut numbers = Vec::new();
            for value in wanted {
                match value {
                    Value::Number(number) => numbers.push(*number),
                    Value::Times(all) => numbers.extend(all.iter().filter_map(|(name, times)| Some(from.scalars.get(name)? * times))),
                    Value::Name(name) => {
                        if let Some(number) = from.scalars.get(name) {
                            numbers.push(*number);
                        } else if let Some(vector) = from.vectors.get(name) {
                            numbers.extend(&vector[..3]);
                        }
                    }
                }
            }
            if !numbers.is_empty() {
                out.values.insert(slot.clone(), numbers);
            }
        }
        for (name, more) in from.vectors.iter().filter_map(|(name, it)| Some((name.strip_prefix("times ")?, it))) {
            out.values.entry(name.into()).and_modify(|all| all.iter_mut().zip(more).for_each(|(it, more)| *it *= more));
        }
        for (name, more) in &from.scalars {
            if let Some(name) = name.strip_prefix("plus ") {
                out.values.entry(name.into()).and_modify(|all| all.iter_mut().for_each(|it| *it += more));
            } else if let Some(name) = name.strip_prefix("set ") {
                out.values.insert(name.into(), vec![*more]);
            }
        }
        out.values.extend(from.vectors.iter().filter_map(|(name, it)| Some((name.strip_prefix("set ")?.to_owned(), it.to_vec()))));
        out.textures.extend(from.textures.iter().filter_map(|(name, it)| Some((name.strip_prefix("set ")?.to_owned(), crate::plain(it).to_owned()))));
        let widest = rule.widest.iter().filter_map(|(slot, most)| Some((out.textures.get(slot)?.clone(), *most))).collect();
        Found::Look(out, widest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_without_a_look_adds_to_its_parent() {
        let rules: Translate = serde_json::from_str(
            r#"{"parents": {"/M/Skin": {"look": "skin", "textures": {"color_map": "Color"}, "values": {"scale": [2]}, "widest": {"color_map": 4096}}}, "materials": {"/M/Sample": {"widest": {"color_map": 1024}}}}"#,
        )
        .unwrap();
        let from = raw::Material {
            source: "/M/Sample".into(),
            parents: vec!["/M/Sample".into(), "/M/Skin".into()],
            textures: BTreeMap::from([("Color".into(), "/T/Face".into())]),
            ..Default::default()
        };
        let Found::Look(look, widest) = rules.find(&from).unwrap() else { panic!("it has a look") };
        assert_eq!((look.kind.as_str(), &look.values["scale"][..]), ("skin", &[2.0][..]));
        assert_eq!(widest["/T/Face"], 1024, "its own number wins");
    }

    #[test]
    fn a_changed_colour_goes_on_top_of_the_base_rule() {
        let rules: Translate = serde_json::from_str(
            r#"{"parents": {"/Heaven/Cloth/denim": {"look": "fabric", "values": {"color": ["Color"]}}}, "materials": {"/M/Hide": {"look": "leather", "values": {"color": [0.1, 0.2, 0.4], "rough": [0.5]}}}}"#,
        )
        .unwrap();
        let hide = |scalars: &[(&str, f32)], vectors: &[(&str, [f32; 4])]| {
            let named = |it: &str| it.to_owned();
            let from = raw::Material {
                source: "/M/Hide".into(),
                parents: vec!["/M/Hide".into(), "/Heaven/Cloth/denim".into()],
                scalars: scalars.iter().map(|it| (named(it.0), it.1)).collect(),
                vectors: vectors.iter().map(|it| (named(it.0), it.1)).collect(),
                ..Default::default()
            };
            let Found::Look(look, _) = rules.find(&from).unwrap() else { panic!("it has a look") };
            (look.kind.clone(), look.values["color"].clone(), look.values.get("rough").cloned())
        };
        assert_eq!(
            hide(&[("plus rough", -0.25), ("set wet", 1.0)], &[("times color", [2.0, 1.0, 0.5, 1.0])]),
            ("leather".into(), vec![0.2, 0.2, 0.2], Some(vec![0.25]))
        );
        assert_eq!(
            hide(&[("anew", 1.0)], &[("Color", [0.3, 0.3, 0.3, 1.0])]),
            ("fabric".into(), vec![0.3; 3], None),
            "another surface begins from its own rule"
        );
    }

    #[test]
    fn game_tables_extend_engine_base_rules() {
        let mut base: Translate = serde_json::from_str(r#"{"parents": {"/M/Base": {"look": "plain"}}}"#).unwrap();
        let game: Translate = serde_json::from_str(r#"{"materials": {"/Game/Custom": {"look": "snow"}}, "slots": {"ice": {"look": "clear"}}}"#).unwrap();
        base.extend(game);
        let found = base.find(&raw::Material { source: "/Game/Custom".into(), ..Default::default() }).unwrap();
        assert!(matches!(found, Found::Look(mat, _) if mat.kind == "snow"));
        assert!(matches!(base.slot("ice"), Some(Found::Look(mat, _)) if mat.kind == "clear"));
    }
}
