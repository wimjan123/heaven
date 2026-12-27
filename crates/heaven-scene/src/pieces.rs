//! The wardrobe library: what a piece of `BuildData/Pieces` can be worn as, what goes together, and which cloth and colour each
//! part of it has. `BuildData/Heaven/wear.json` holds the rules and the words. heaven-bake/src/wear does the wearing.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use anyhow::{Context, Result, bail, ensure};
use heaven_asset::raw;
use heaven_bake::wear::{
    Stuff, Wears,
    art::{self, Side},
    edge::{POINT, Place, WIDE},
};
use serde::Deserialize;
use serde_json::Value;

/// What a piece can be worn as.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kind {
    /// From the skin outwards, and for one whose hem hangs out.
    layer: u32,
    out: Option<u32>,
    /// Two pieces in one place never go together.
    takes: Vec<String>,
    /// What a player calls it.
    word: String,
    #[serde(default)]
    close: bool,
    /// Kinds that have to be narrow for it.
    #[serde(default)]
    wants_narrow: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct Cloth {
    rough: f32,
    #[serde(default)]
    metal: f32,
    stretch: f32,
    thick_mm: f32,
    /// One can count them, so they go on over the seams.
    #[serde(default)]
    stitches: bool,
    /// One sees through it.
    #[serde(default)]
    open: bool,
    /// The surface under /Heaven/Cloth, when that has another name.
    drawn: Option<String>,
    /// How thick its thread is when nobody says a number, for the knit of tights.
    denier: Option<f32>,
}

#[derive(Clone, Debug, Deserialize)]
struct Print {
    print: f32,
    size: [f32; 2],
}

/// `BuildData/Heaven/wear.json`.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Rules {
    /// Without these somebody keeps the underwear that she came with.
    pub underwear: Option<[f32; 3]>,
    pub bare: Option<String>,
    pub bare_face: Option<String>,
    kinds: BTreeMap<String, Kind>,
    cloths: BTreeMap<String, Cloth>,
    colours: BTreeMap<String, String>,
    prints: BTreeMap<String, Print>,
    /// Where artwork goes on any piece when nobody says more.
    places: BTreeMap<String, Value>,
    /// The folder with what is drawn. See [`Rules::drawing`].
    #[serde(skip)]
    pub drawings: PathBuf,
}

/// A place for artwork, in centimetres. A piece may change some of it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Spot {
    on: Side,
    /// From the neck to its upper edge, or from the hem to its lower edge. On a sleeve they are the shoulder and the cuff.
    #[serde(default)]
    neck: Option<f32>,
    #[serde(default)]
    hem: Option<f32>,
    /// From the middle to her left.
    #[serde(default)]
    aside: f32,
    wide: f32,
    high: f32,
    #[serde(default)]
    turn: f32,
    /// What the years took of it, 0 to 1.
    #[serde(default = "usual_wear")]
    worn: f32,
    /// The words for what is there.
    #[serde(default)]
    show: String,
}

fn usual_wear() -> f32 {
    0.28
}

/// `BuildData/Drawings/<Name>.json`, with its lines in assets/drawings/<Name>.svg.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Drawing {
    /// Centimetres, for how wide it is against how high.
    size: [f32; 2],
    /// The colours that it was drawn for, one for each layer.
    inks: Vec<String>,
    /// As a patch: how round its corners are, 0 to 1, and how much cloth there is around the drawing, in its centimetres.
    #[serde(default)]
    round: f32,
    #[serde(default = "usual_margin")]
    margin: f32,
}

fn usual_margin() -> f32 {
    1.5
}

/// Artwork as somebody chose it.
#[derive(Clone, Debug, PartialEq)]
struct Show {
    name: String,
    drawing: Drawing,
    inks: Vec<[f32; 3]>,
    /// 0 for a screen print, 1 for one that was washed out, 2 for embroidery. looks/art.slang has the same.
    way: f32,
    /// The cloth of a patch and its edge.
    patch: Option<[[f32; 3]; 2]>,
}

/// Ways to put a drawing on cloth.
const WAYS: [&str; 3] = ["screen", "washed", "stitched"];

/// Colours that are metal by themselves, so `brass` says enough about a button.
const METALS: [&str; 6] = ["steel", "silver", "brass", "gold", "gunmetal", "copper"];

/// How one part of a piece looks.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    color: [f32; 3],
    rough: f32,
    cloth: String,
    print: Option<(String, [f32; 3])>,
    /// The print lies on its side.
    level: bool,
    denier: Option<f32>,
}

/// A piece with everything that decides about wearing it.
#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub name: String,
    kind: String,
    out: bool,
    wide: bool,
    over: bool,
    /// It lies around the legs like a skin.
    hose: bool,
    /// How high the heel of a shoe is, and how much of that the toes stand on as well, in centimetres.
    heel: Option<[f32; 2]>,
    /// Every part with its look when nobody chooses another.
    parts: Vec<(String, Look)>,
    /// Places for artwork by name, and what is there.
    art: Vec<(String, Spot, Option<Show>)>,
    knit: Knit,
    /// Lace along its openings.
    edges: Vec<(Place, Look)>,
}

/// The words for an opening that can have lace. A part that was sewn goes before one with the same name.
fn opening(word: &str) -> Option<Place> {
    serde_json::from_value(Value::String(word.to_lowercase())).ok()
}

/// Cables in a thick knit: how far from the middle of each panel, on both sides of it, and how wide, in centimetres. `cross` are the
/// millimetres until the two strands of a cable cross again, and `purl` is how much purl there is beside each of them.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Knit {
    front: Vec<f32>,
    back: Vec<f32>,
    sleeve: Vec<f32>,
    wide: f32,
    cross: f32,
    purl: f32,
}

impl Default for Knit {
    fn default() -> Self {
        Self { front: Vec::new(), back: Vec::new(), sleeve: Vec::new(), wide: 4.4, cross: 62.0, purl: 1.4 }
    }
}

/// Two files as one, the second on top. As `over` in tools/characters/profile.py.
fn over(below: &mut Value, above: Value) {
    match (below, above) {
        (Value::Object(below), Value::Object(above)) => {
            for (key, value) in above {
                if value.is_null() {
                    below.remove(&key);
                } else if let Some(known) = below.get_mut(&key).filter(|it| it.is_object() && value.is_object()) {
                    over(known, value);
                } else {
                    below.insert(key, value);
                }
            }
        }
        (below, above) => *below = above,
    }
}

/// Linear, out of `#5a1424`.
fn linear(hex: &str) -> Result<[f32; 3]> {
    let number = hex
        .strip_prefix('#')
        .filter(|it| it.len() == 6)
        .and_then(|it| u32::from_str_radix(it, 16).ok())
        .with_context(|| format!("{hex} is no colour like #5a1424"))?;
    Ok([number >> 16, number >> 8, number].map(|it| {
        let it = (it & 255) as f32 / 255.0;
        if it <= 0.04045 { it / 12.92 } else { ((it + 0.055) / 1.055).powf(2.4) }
    }))
}

fn told(names: impl Iterator<Item = String>) -> String {
    let all: Vec<String> = names.collect();
    match all.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => all.concat(),
    }
}

/// `Shirt` as a player reads it.
pub fn spoken(name: &str) -> String {
    let mut out = String::new();
    for (index, letter) in name.char_indices() {
        if index > 0 && letter.is_uppercase() {
            out.push(' ');
        }
        out.extend(if index > 0 { letter.to_lowercase().collect::<Vec<_>>() } else { vec![letter] });
    }
    out
}

impl Look {
    fn choose(&self, words: &str, rules: &Rules) -> Result<Self> {
        let mut out = self.clone();
        let mut colours = 0;
        let mut printed = None;
        let mut second = None;
        let mut denier = None;
        let known = |word: &str| rules.colours.contains_key(word) || rules.cloths.contains_key(word) || rules.prints.contains_key(word);
        let said: Vec<String> = words.split([' ', '+']).filter(|it| !it.is_empty()).map(str::to_lowercase).collect();
        let mut rest = said.as_slice();
        while let Some((first, more)) = rest.split_first() {
            // "wide fishnet" is one cloth.
            let two = more.first().map(|second| format!("{first}_{second}")).filter(|it| known(it));
            rest = &more[usize::from(two.is_some())..];
            let word = two.unwrap_or_else(|| first.clone());
            if let Some(color) = rules.colour(&word)? {
                if colours == 0 {
                    out.color = color
                } else {
                    second = Some(color)
                }
                colours += 1;
                if METALS.contains(&word.as_str()) && ["metal", "solid"].contains(&self.cloth.as_str()) {
                    (out.cloth, out.rough) = ("metal".into(), rules.cloths["metal"].rough);
                }
            } else if let Some(cloth) = rules.cloths.get(&word) {
                (out.rough, out.denier) = (cloth.rough, cloth.denier);
                out.cloth = word;
            } else if let Ok(number) = word.trim_end_matches("den").parse::<f32>() {
                denier = Some(number);
            } else if rules.prints.contains_key(&word) {
                printed = Some(word);
            } else if word == "level" || word == "upright" {
                out.level = word == "level";
            } else {
                bail!("{word} is no colour, cloth or print. BuildData/Heaven/wear.json lists them");
            }
        }
        if let Some(number) = denier {
            ensure!(out.denier.is_some(), "{number} is a number of denier, and only sheer has one");
            ensure!((5.0..=120.0).contains(&number), "tights are between 5 and 120 denier, not {number}");
            out.denier = Some(number);
        }
        // A new cloth that is plain has no print any more, and new colours keep the one that was there.
        if let Some(print) = printed.or_else(|| self.print.as_ref().filter(|_| second.is_some()).map(|it| it.0.clone())) {
            // Without a colour of its own a print is a shade lighter or darker than the cloth.
            let light = out.color.iter().sum::<f32>() / 3.0;
            out.print = Some((print, second.unwrap_or(out.color.map(|it| if light < 0.18 { it * 1.2 + 0.09 } else { it * 0.3 }))));
        } else {
            ensure!(second.is_none(), "{words} has two colours and no print to use the second");
            ensure!(!words.contains("level"), "{words} has no print that could lie level");
        }
        Ok(out)
    }
}

impl Show {
    /// Chosen in words, such as `LanternMoth bone wine washed` or `RedThread stitched patch on black edge wine`. `none` takes it away.
    /// Without the name of a drawing the one that was there stays.
    fn choose(was: Option<&Self>, words: &str, rules: &Rules) -> Result<Option<Self>> {
        let all: Vec<&str> = words.split([' ', '+']).filter(|it| !it.is_empty()).collect();
        if all == ["none"] {
            return Ok(None);
        }
        let mut named = None;
        for word in &all {
            if let Some(drawing) = rules.drawing(word)? {
                ensure!(named.replace((*word, drawing)).is_none(), "{words} names two drawings, and there is room for one");
            }
        }
        let mut out = match (named, was) {
            (Some((name, drawing)), was) => {
                let inks = drawing
                    .inks
                    .iter()
                    .map(|it| rules.colour(it)?.with_context(|| format!("{it} in BuildData/Drawings/{name}.json is no colour")))
                    .collect::<Result<_>>()?;
                Self { name: name.into(), drawing, inks, way: was.map_or(0.0, |it| it.way), patch: was.and_then(|it| it.patch) }
            }
            (None, Some(was)) => was.clone(),
            (None, None) => bail!("{words} names no drawing. BuildData/Heaven/wear.json lists them"),
        };
        let (mut ink, mut next) = (0, None);
        for word in all {
            let low = word.to_lowercase();
            if let Some(color) = rules.colour(&low)? {
                match next.take() {
                    Some(k) => {
                        let patch: &mut [[f32; 3]; 2] = out.patch.get_or_insert(PATCH);
                        patch[k] = color;
                        if k == 0 {
                            patch[1] = color
                        }
                    }
                    None => {
                        *out.inks.get_mut(ink).with_context(|| format!("{} has {} colours, and {words} names more", out.name, ink))? = color;
                        ink += 1;
                    }
                }
            } else if let Some(way) = WAYS.iter().position(|it| *it == low) {
                out.way = way as f32;
            } else if low == "patch" {
                out.patch.get_or_insert(PATCH);
            } else if low == "on" || low == "edge" {
                next = Some(usize::from(low == "edge"));
            } else if word != out.name {
                bail!("{word} is no drawing, colour or way to print. BuildData/Heaven/wear.json lists them");
            }
        }
        ensure!(next.is_none(), "{words} ends before its last colour");
        Ok(Some(out))
    }
}

/// Black twill with a black edge.
const PATCH: [[f32; 3]; 2] = [[0.012, 0.011, 0.013], [0.008, 0.008, 0.009]];

impl Spot {
    fn place(&self) -> art::Place {
        let cm = |it: f32| it * 0.01;
        art::Place {
            side: self.on,
            away: cm(self.hem.or(self.neck).unwrap_or(8.0)),
            hem: self.hem.is_some(),
            aside: cm(self.aside),
            size: [cm(self.wide), cm(self.high)],
            turn: self.turn,
        }
    }

    /// The numbers that looks/art.slang reads.
    fn draw(&self, show: &Show, out: &mut raw::Material) {
        let ([w, h], margin) = (show.drawing.size, if show.patch.is_some() { show.drawing.margin } else { 0.0 });
        let scale = (self.wide / (w + 2.0 * margin)).min(self.high / (h + 2.0 * margin)) * 0.01;
        let half = [(w / 2.0 + margin) * scale, (h / 2.0 + margin) * scale];
        // What is not as high as the place hangs from its upper edge, or stands on the lower one.
        let up = (self.high * 0.005 - half[1]) * if self.hem.is_some() { -1.0 } else { 1.0 };
        let ink = |k: usize| show.inks.get(k).copied().unwrap_or_default();
        let mut set = |name: &str, [a, b, c]: [f32; 3]| {
            out.vectors.insert(format!("set art_{name}"), [a, b, c, 0.0]);
        };
        // A patch lies in the middle of its place, because its shape is worked out from there.
        set("at", [0.0, if show.patch.is_some() { 0.0 } else { up }, 0.0]);
        set("size", [w * scale, h * scale, 0.0]);
        set("one", ink(0));
        set("two", ink(1));
        set("three", ink(2));
        if let Some([ground, edge]) = show.patch {
            set("patch", [half[0], half[1], 0.0]);
            set("ground", ground);
            set("edge", edge);
            out.scalars.insert("set art_round".into(), half[0].min(half[1]) * show.drawing.round.clamp(0.05, 1.0));
        }
        out.scalars.extend([("set art_inks".to_owned(), show.inks.len() as f32), ("set art_way".into(), show.way), ("set art_worn".into(), self.worn)]);
        out.textures.insert("set art".into(), format!("/Game/Drawings/T_{}", show.name));
    }
}

impl Rules {
    fn colour(&self, word: &str) -> Result<Option<[f32; 3]>> {
        if word.starts_with('#') { linear(word).map(Some) } else { self.colours.get(word).map(|it| linear(it)).transpose() }
    }

    /// What is drawn under this name, when there is such a thing.
    fn drawing(&self, name: &str) -> Result<Option<Drawing>> {
        let file = self.drawings.join(format!("{name}.json"));
        // `NightMoth` and never `night` or `../moth`.
        if !name.starts_with(char::is_uppercase) || !name.chars().all(char::is_alphanumeric) || !heaven_asset::trail::exists(file.clone()) {
            return Ok(None);
        }
        let out: Drawing = serde_json::from_str(&heaven_asset::trail::text(&file)?).with_context(|| format!("{}", file.display()))?;
        ensure!((1..=3).contains(&out.inks.len()) && out.size.iter().all(|it| *it > 0.0), "{name} needs one to three inks and a size");
        Ok(Some(out))
    }

    pub fn read(text: &str) -> Result<Self> {
        serde_json::from_str(text).context("BuildData/Heaven/wear.json")
    }

    fn kind(&self, piece: &Piece) -> &Kind {
        &self.kinds[&piece.kind]
    }

    pub fn takes(&self, piece: &Piece) -> BTreeSet<String> {
        self.kind(piece).takes.iter().cloned().collect()
    }

    pub fn word(&self, piece: &Piece) -> String {
        self.kind(piece).word.clone()
    }

    fn layer(&self, piece: &Piece) -> u32 {
        let kind = self.kind(piece);
        kind.out.filter(|_| piece.out).unwrap_or(kind.layer)
    }

    /// Why two pieces cannot be worn together, in words for a player.
    pub fn against(&self, one: &Piece, other: &Piece) -> Option<String> {
        let (a, b) = (self.kind(one), self.kind(other));
        let (name, second) = (spoken(&one.name), spoken(&other.name));
        if let Some(place) = a.takes.iter().find(|it| b.takes.contains(it)) {
            if a.word == b.word {
                return Some(format!(
                    "Two {} at once do not work. Take {second} off before you put on {name}.",
                    if a.word.ends_with('s') { format!("pairs of {}", a.word) } else { format!("{}s", a.word) }
                ));
            }
            let place = match place.as_str() {
                "legs" => "around the hips",
                "top" => "on the shoulders",
                "shoes" | "socks" => "on the feet",
                _ => "there",
            };
            return Some(format!("{name} and {second} both belong {place}, so only one of them fits."));
        }
        for (boots, wide) in [(one, other), (other, one)] {
            if self.kind(boots).wants_narrow.contains(&wide.kind) && wide.wide && !wide.over {
                return Some(format!("{} is too wide to go into {}. Try narrow trousers, or lower shoes.", spoken(&wide.name), spoken(&boots.name)));
            }
        }
        None
    }

    /// Refuses clothes that cannot be worn together.
    pub fn check(&self, pieces: &[Piece]) -> Result<()> {
        let wrong = pieces
            .iter()
            .enumerate()
            .flat_map(|(index, one)| pieces[..index].iter().map(move |other| (one, other)))
            .find_map(|(one, other)| self.against(one, other));
        wrong.map_or(Ok(()), |why| Err(anyhow::anyhow!(why)))
    }

    /// Lace in the colour of the cloth that it is sewn on.
    fn lace(&self, on: &Look) -> Look {
        Look { color: on.color, rough: self.cloths.get("lace").map_or(0.75, |it| it.rough), cloth: "lace".into(), print: None, denier: None, level: false }
    }

    /// `raw` is the file of the piece on top of the garment that it is cut like.
    pub fn piece(&self, name: &str, raw: &Value) -> Result<Piece> {
        let wear = &raw["wear"];
        let kind = wear["as"].as_str().with_context(|| format!("{name} does not say what it is worn as"))?;
        ensure!(self.kinds.contains_key(kind), "{name} is worn as {kind}, and BuildData/Heaven/wear.json does not know that");
        let mut parts = Vec::new();
        for (part, finish) in raw["finishes"].as_object().into_iter().flatten() {
            let color = finish[0]
                .as_array()
                .map(|it| std::array::from_fn(|k| it.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32))
                .with_context(|| format!("{part} of {name} has no colour"))?;
            let metal = finish[2].as_f64().unwrap_or(0.0) > 0.5;
            let cloth = raw["surfaces"][part].as_str().map_or_else(|| if metal { "metal".into() } else { "solid".into() }, |it| it.replace(' ', "_"));
            let own = Look {
                color,
                rough: finish[1].as_f64().unwrap_or(0.85) as f32,
                denier: self.cloths.get(&cloth).and_then(|it| it.denier),
                cloth,
                print: None,
                level: false,
            };
            let chosen = raw["parts"].as_object().into_iter().flatten().find(|(key, _)| key.eq_ignore_ascii_case(part)).and_then(|it| it.1.as_str());
            parts.push((part.clone(), chosen.map_or_else(|| Ok(own.clone()), |words| own.choose(words, self)).with_context(|| format!("{part} of {name}"))?));
        }
        ensure!(!parts.is_empty(), "{name} has no parts");
        // What most of it is made of comes first, and is what somebody means who only names the piece.
        parts.sort_by_key(|(part, _)| ["Cloth", "Leather"].iter().position(|it| it == part).unwrap_or(9));
        let mut art = Vec::new();
        for (at, told) in raw["prints"].as_object().into_iter().flatten() {
            let mut spot = self.places.get(at).cloned().unwrap_or_else(|| Value::Object(Default::default()));
            // Only the words, or some numbers of the place as well.
            over(&mut spot, if told.is_string() { serde_json::json!({ "show": told }) } else { told.clone() });
            // Whoever measures from the hem does not measure from the neck.
            if told["hem"].is_number() {
                spot["neck"] = Value::Null;
            }
            let spot: Spot = serde_json::from_value(spot).with_context(|| format!("the print {at} of {name}"))?;
            let show = if spot.show.is_empty() { None } else { Show::choose(None, &spot.show, self).with_context(|| format!("the print {at} of {name}"))? };
            art.push((at.clone(), spot, show));
        }
        let knit =
            if raw["knit"].is_object() { serde_json::from_value(raw["knit"].clone()).with_context(|| format!("the knit of {name}"))? } else { Knit::default() };
        ensure!(
            knit.front.len() <= 3 && knit.back.len() <= 3 && knit.sleeve.len() <= 2,
            "{name} has room for three cables from the middle to the side, and two on a sleeve"
        );
        let mut edges = Vec::new();
        for (key, words) in raw["parts"].as_object().into_iter().flatten().filter(|(key, _)| !parts.iter().any(|(part, _)| part.eq_ignore_ascii_case(key))) {
            let known = || {
                format!("{name} has no part {key}. It has {}, and lace can go along its hem, neck or cuffs", told(parts.iter().map(|it| it.0.to_lowercase())))
            };
            let place = opening(key).with_context(known)?;
            edges.push((place, self.lace(&parts[0].1).choose(words.as_str().unwrap_or_default(), self).with_context(|| format!("{key} of {name}"))?));
        }
        let block = &raw["block"];
        let heel = (block["kind"] == "shoe").then(|| {
            let lift = block["lift"].as_f64().unwrap_or(2.0) as f32;
            [lift, block["platform"].as_f64().map_or(lift.min(1.2), |it| it as f32)]
        });
        Ok(Piece {
            hose: block["kind"] == "hose",
            heel,
            name: name.into(),
            kind: kind.into(),
            out: wear["hem"] == "out",
            wide: wear["wide"] == true,
            over: wear["over"] == true,
            parts,
            art,
            knit,
            edges,
        })
    }
}

/// The piece with the garment that it is cut like below it. `file` reads a folder of BuildData by name.
pub(crate) fn cut(file: &impl Fn(&str, &str) -> Result<Value>, name: &str) -> Result<Value> {
    fn garment(file: &impl Fn(&str, &str) -> Result<Value>, name: &str, deep: u32) -> Result<Value> {
        ensure!(deep < 8, "{name} is cut like itself");
        let Ok(mut own) = file("Garments", name) else { return whole(file, name, deep + 1) };
        let Some(like) = own["like"].as_str().map(str::to_owned) else { return Ok(own) };
        own.as_object_mut().context("a garment is a list of names")?.remove("like");
        let mut below = garment(file, &like, deep + 1)?;
        over(&mut below, own);
        Ok(below)
    }
    fn whole(file: &impl Fn(&str, &str) -> Result<Value>, name: &str, deep: u32) -> Result<Value> {
        let own = file("Pieces", name)?;
        let Some(like) = own["cut"].as_str() else { return Ok(own) };
        let mut below = garment(file, like, deep + 1)?;
        over(&mut below, own.clone());
        Ok(below)
    }
    whole(file, name, 0)
}

impl Piece {
    /// The names of its parts, for whoever chooses colours.
    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|it| it.0.as_str())
    }

    /// The same with other cloths and colours. `chosen` says `Name.part` or only `Name` for the first part.
    pub fn dyed(mut self, chosen: &BTreeMap<String, String>, rules: &Rules) -> Result<Self> {
        for (key, words) in chosen {
            let (name, part) = key.split_once('.').map_or((key.as_str(), None), |(name, part)| (name, Some(part)));
            if name != self.name {
                continue;
            }
            if let Some(place) = part.filter(|part| !self.parts().any(|it| it.eq_ignore_ascii_case(part))).and_then(opening) {
                match self.edges.iter_mut().find(|it| it.0 == place) {
                    Some((_, look)) => *look = look.choose(words, rules)?,
                    None => self.edges.push((place, rules.lace(&self.parts[0].1).choose(words, rules)?)),
                }
                continue;
            }
            let at = part.map_or(Some(0), |part| self.parts.iter().position(|it| it.0.eq_ignore_ascii_case(part)));
            // What is no part of it can be a place for artwork.
            if let Some(place) = part.filter(|_| at.is_none()).map(str::to_lowercase) {
                if let Some(known) = self.art.iter_mut().find(|it| it.0 == place) {
                    known.2 = Show::choose(known.2.as_ref(), words, rules)?;
                    continue;
                }
                if let Some(spot) = rules.places.get(&place) {
                    self.art.push((
                        place,
                        serde_json::from_value(spot.clone()).context("a place in BuildData/Heaven/wear.json")?,
                        Show::choose(None, words, rules)?,
                    ));
                    continue;
                }
            }
            let known = told(self.parts().map(str::to_lowercase));
            let at = at.with_context(|| format!("{} has no {}. It has {known}", spoken(name), part.unwrap_or_default()))?;
            self.parts[at].1 = self.parts[at].1.choose(words, rules)?;
        }
        Ok(self)
    }

    pub fn wears(&self, rules: &Rules) -> Wears {
        let stuff = self
            .parts
            .iter()
            .map(|(part, look)| {
                let cloth = rules.cloths.get(&look.cloth);
                Stuff {
                    part: part.clone(),
                    stretch: cloth.map_or(0.2, |it| it.stretch),
                    thick: cloth.map_or(1.0, |it| it.thick_mm) * 1e-3,
                    clear: cloth.is_some_and(|it| it.open),
                }
            })
            .collect();
        Wears {
            piece: self.name.clone(),
            layer: rules.layer(self),
            close: rules.kind(self).close,
            heel: self.heel,
            stuff,
            art: self.shown().map(|(_, spot, _)| spot.place()).collect(),
            edges: self.edges.iter().map(|it| it.0).collect(),
            along: self.parts.iter().any(|(_, look)| look.level || rules.cloths.get(&look.cloth).is_some_and(|it| it.stitches)),
        }
    }

    fn shown(&self) -> impl Iterator<Item = (&str, &Spot, &Show)> {
        self.art.iter().filter_map(|(at, spot, show)| Some((at.as_str(), spot, show.as_ref()?)))
    }

    /// The materials of the places with artwork, in the order of [`Wears::art`]: the cloth there, and what lies on it.
    pub fn artwork(&self, rules: &Rules, sheet: impl Fn(&str) -> bool, source: &str) -> Result<Vec<raw::Material>> {
        let (part, look) = &self.parts[0];
        self.shown()
            .map(|(at, spot, show)| {
                ensure!(
                    !(self.hose && rules.cloths.get(&look.cloth).is_some_and(|it| it.open)),
                    "nothing can be printed on {} that one sees through",
                    spoken(&self.name)
                );
                ensure!(!["metal", "solid"].contains(&look.cloth.as_str()), "nothing can be printed on the {} of {}", look.cloth, spoken(&self.name));
                let mut out = self.material(rules, part, sheet(part), source)?;
                out.source = format!("{}_{at}", out.source);
                out.parents[0] = out.source.clone();
                spot.draw(show, &mut out);
                Ok(out)
            })
            .collect()
    }

    /// The material of one part. `sheet` when it lies on the sheets of the piece. `anew` when a player chose it.
    pub fn material(&self, rules: &Rules, part: &str, sheet: bool, source: &str) -> Result<raw::Material> {
        let edge = self.edges.iter().find(|it| format!("{:?}", it.0) == part).map(|it| &it.1);
        let look = edge
            .or_else(|| self.parts.iter().find(|it| it.0 == part).map(|it| &it.1))
            .with_context(|| format!("{} was sewn with {part}, and its file does not name that any more", self.name))?;
        let own = format!("{source}.MID_{}_{part}", self.name);
        let cloth = rules.cloths.get(&look.cloth);
        let mut out = raw::Material {
            source: own.clone(),
            parents: vec![
                own,
                format!(
                    "/Heaven/Cloth/{}",
                    if edge.is_some() && look.cloth == "lace" { "lace_edge" } else { cloth.and_then(|it| it.drawn.as_ref()).unwrap_or(&look.cloth) }
                ),
            ],
            two_sided: true,
            ..Default::default()
        };
        let [r, g, b] = look.color;
        out.vectors.insert("Color".into(), [r, g, b, 1.0]);
        out.scalars.insert("Roughness".into(), look.rough);
        out.scalars.insert("Metallic".into(), cloth.map_or(0.0, |it| it.metal));
        out.scalars.extend(look.denier.map(|it| ("Denier".to_owned(), it)));
        if edge.is_some() {
            out.scalars.extend([("Point".to_owned(), POINT), ("Wide".into(), WIDE)]);
        } else if self.hose {
            out.scalars.insert("Around".into(), heaven_bake::wear::around::TURN);
        }
        if let Some((name, [r, g, b])) = &look.print {
            let print = &rules.prints[name];
            out.scalars.extend([("Print".to_owned(), print.print), ("PrintWide".into(), print.size[0] * 1e-3), ("PrintHigh".into(), print.size[1] * 1e-3)]);
            out.vectors.insert("PrintColor".into(), [*r, *g, *b, 1.0]);
            if look.level {
                out.scalars.insert("set print_level".into(), 1.0);
            }
        }
        if cloth.is_some_and(|it| it.stitches) {
            // What has no cable there is far outside of the panel.
            let row = |all: &[f32]| std::array::from_fn(|k| all.get(k).map_or(9.0, |it| it * 0.01));
            for (name, all) in [("front", &self.knit.front), ("back", &self.knit.back), ("sleeve", &self.knit.sleeve)] {
                out.vectors.insert(format!("set cable_{name}"), row(all));
            }
            out.vectors.insert("set cable_size".into(), [self.knit.wide * 0.01, self.knit.cross * 0.001, self.knit.purl * 0.01, 0.0]);
        }
        if sheet {
            for (kind, name) in [("Normal", "Normal"), ("Sheet", "Surface")] {
                out.textures.insert(kind.into(), format!("/Game/Pieces/{0}/T_{0}_{name}", self.name));
            }
        }
        Ok(out)
    }
}
