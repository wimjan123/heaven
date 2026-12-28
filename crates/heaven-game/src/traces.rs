//! What the world remembers of him: in every place the ground that he trod and rode on, and the doors and things that he left elsewhere than
//! the map has them. It goes along from scene to scene and into a kept game, and a new game begins without any of it.

use std::{collections::BTreeMap, path::Path};

use glam::{Affine3A, Vec3};
use heaven_scene::{
    solid::Solids,
    tracks::{Footfall, Marks, Settles, Sky, Tracks},
};
use serde::{Deserialize, Serialize};

/// So many marks in all places together, and so many places. Those where he was the longest ago go first.
pub const MARKS: usize = 16_000;
pub const PLACES: usize = 64;
/// So many doors and things of one place.
pub const THINGS: usize = 256;
/// Something is the same thing as before when its map has it no further from there than this, in metres.
const SAME: f32 = 0.3;

/// How a door stands that he used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ajar {
    /// How far it is open, from 0 to 1, and further when he pushed it.
    pub open: f32,
    /// He opened it last, and did not shut it.
    pub wants: bool,
    /// It opens to the other side than its place says.
    pub other: bool,
    /// He walked against it, so it stays where he left it.
    pub pushed: bool,
}

/// A piece of a place that stands elsewhere than its map has it, because of him.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Moved {
    /// Its actor, and where the map has that, because two can have the same name.
    pub name: String,
    pub from: [f32; 3],
    /// The columns of where it stands now.
    pub to: [f32; 12],
    /// Only for a door.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door: Option<Ajar>,
}

impl Moved {
    pub fn new(name: &str, from: Affine3A, to: Affine3A, door: Option<Ajar>) -> Self {
        Self { name: name.into(), from: from.translation.into(), to: to.to_cols_array(), door }
    }

    pub fn is(&self, name: &str, from: Affine3A) -> bool {
        self.name == name && Vec3::from(self.from).distance(from.translation.into()) < SAME
    }

    pub fn place(&self) -> Affine3A {
        Affine3A::from_cols_array(&self.to)
    }

    fn is_sound(&self) -> bool {
        is_sound(&self.place()) && self.door.is_none_or(|it| (0.0..=20.0).contains(&it.open))
    }
}

/// Whether something can stand like this.
pub(crate) fn is_sound(place: &Affine3A) -> bool {
    place.is_finite() && place.matrix3.determinant().abs() > 1e-6
}

/// What he left in one place.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trace {
    /// The number of his last visit, counted over all places.
    pub visit: u64,
    #[serde(skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<Moved>,
}

impl Trace {
    fn is_empty(&self) -> bool {
        self.marks.is_empty() && self.moved.is_empty()
    }
}

/// All of it, as a kept game has it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct World {
    /// What the weather did to the ground.
    #[serde(skip_serializing_if = "is_dry")]
    pub sky: Sky,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, Trace>,
}

fn is_dry(sky: &Sky) -> bool {
    *sky == Sky::default()
}

impl World {
    /// Nothing is other than in a new game.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty() && is_dry(&self.sky)
    }

    /// Takes over what stands elsewhere in a place now.
    pub fn stands(&mut self, place: &str, moved: Vec<Moved>) {
        if !moved.is_empty() || self.places.contains_key(place) {
            let visit = self.next();
            let trace = self.places.entry(place.into()).or_insert_with(|| Trace { visit, ..Trace::default() });
            trace.moved = moved;
            trace.moved.truncate(THINGS);
        }
        self.tidy();
    }

    fn next(&self) -> u64 {
        self.places.values().map(|it| it.visit).max().unwrap_or(0).saturating_add(1)
    }

    /// Lets go of what is broken or too much.
    fn tidy(&mut self) {
        if !self.sky.is_sound() {
            self.sky = Sky::default();
        }
        for trace in self.places.values_mut() {
            trace.moved.retain(Moved::is_sound);
            trace.moved.truncate(THINGS);
        }
        self.places.retain(|_, it| !it.is_empty());
        let mut old: Vec<(u64, String)> = self.places.iter().map(|(name, it)| (it.visit, name.clone())).collect();
        old.sort();
        let mut over = self.places.values().map(|it| it.marks.len()).sum::<usize>().saturating_sub(MARKS);
        let places = old.len();
        for (index, (_, name)) in old.into_iter().enumerate() {
            let Some(trace) = self.places.get_mut(&name) else { continue };
            let goes = over.min(trace.marks.len());
            trace.marks.only(trace.marks.len() - goes);
            over -= goes;
            if index + PLACES < places || trace.is_empty() {
                self.places.remove(&name);
            }
        }
    }
}

/// The same while somebody plays, with the ground of the place where he is.
#[derive(Default)]
pub struct Traces {
    /// The picture supplies the actual soles after posing the legs. Otherwise the game uses the walker's steps.
    pub drawn_feet: bool,
    /// What the weather does to soft ground now. Nothing, until a game says otherwise.
    pub weather: Settles,
    world: World,
    /// The ground of the place that is on. Whoever draws it borrows it for a picture and puts it back.
    pub tracks: Option<Tracks>,
    /// The place that is on and whose ground did not open, so that nobody tries it again for every picture.
    fails: Option<String>,
}

impl Traces {
    /// He goes on in a place. `data` is the folder BuildData. What he left there before is there again.
    pub fn goes_to(&mut self, data: &Path, place: &str) {
        if self.tracks.as_ref().is_some_and(|it| it.place == place) || self.fails.as_deref() == Some(place) {
            return;
        }
        self.shelve();
        let nothing = Marks::default();
        let marks = self.world.places.get(place).map_or(&nothing, |it| &it.marks);
        let open = |marks| Tracks::open(data, place, marks, self.world.sky);
        // A mistake in a file leaves him without tracks and not without a game.
        self.tracks = open(marks).inspect_err(|why| eprintln!("nothing gives way under him in {place}: {why:#}")).ok();
        self.fails = self.tracks.is_none().then(|| place.into());
        let visit = self.world.next();
        if let Some(trace) = self.world.places.get_mut(place) {
            trace.visit = visit;
        }
    }

    /// Writes down the ground of the place that is on.
    fn note(&self, world: &mut World) {
        let Some(tracks) = self.tracks.as_ref().filter(|it| it.is_soft()) else { return };
        if !tracks.is_empty() || world.places.contains_key(&tracks.place) {
            let visit = world.next();
            world.places.entry(tracks.place.clone()).or_insert_with(|| Trace { visit, ..Trace::default() }).marks = tracks.marks();
        }
    }

    fn shelve(&mut self) {
        let mut world = std::mem::take(&mut self.world);
        self.note(&mut world);
        world.tidy();
        (self.world, self.tracks) = (world, None);
    }

    /// Everything there is to keep.
    pub fn world(&self) -> World {
        let mut world = self.world.clone();
        self.note(&mut world);
        world.tidy();
        world
    }

    /// The world is as this one from now on, and nothing of the one before is left.
    pub fn begins(&mut self, world: World) {
        (self.world, self.tracks, self.fails) = (world, None, None);
        self.world.tidy();
    }

    /// Another game begins.
    pub fn forgets(&mut self) {
        *self = Self::default();
    }

    /// Lets time pass, for the weather and for ground that comes back by itself.
    pub fn pass(&mut self, seconds: f32) {
        self.world.sky.pass(&self.weather, seconds);
        // Without anything in the ground no clock runs, so a game in which nothing happened is kept as it was.
        let any = self.tracks.as_ref().is_some_and(|it| !it.is_empty()) || self.world.places.values().any(|it| !it.marks.is_empty());
        if any && seconds > 0.0 {
            self.world.sky.second += f64::from(seconds);
        }
        if let Some(tracks) = &mut self.tracks {
            tracks.weathers(&self.world.sky);
        }
    }

    /// Feet that come down on the ground of the place that is on.
    pub fn steps(&mut self, solids: &Solids, feet: &[Footfall]) {
        if let Some(tracks) = &mut self.tracks {
            feet.iter().for_each(|it| tracks.steps(solids, it));
        }
    }

    /// See [`Tracks::glides`].
    pub fn glides(&mut self, solids: &Solids, parts: &[(String, Affine3A)], seconds: f32) {
        if let Some(tracks) = &mut self.tracks {
            tracks.glides(solids, parts.iter().map(|it| (it.0.as_str(), it.1)), seconds);
        }
    }

    /// See [`Tracks::lifts`].
    pub fn lifts(&mut self) {
        self.tracks.iter_mut().for_each(Tracks::lifts);
    }

    /// What he left elsewhere in a place.
    pub fn moved(&self, place: &str) -> &[Moved] {
        self.world.places.get(place).map_or(&[], |it| &it.moved)
    }

    /// Takes over what stands elsewhere in a place now.
    pub fn stands(&mut self, place: &str, moved: Vec<Moved>) {
        self.world.stands(place, moved);
    }

    /// Metres of fresh snow under the open sky.
    pub fn fresh(&self) -> f32 {
        self.world.sky.fresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(count: usize) -> Marks {
        Marks::from((0..count).map(|it| format!("0 1 {it} 0 0 0 0 0 500 0 0")).collect::<Vec<_>>().join(";"))
    }

    fn crate_at(x: f32) -> Moved {
        Moved::new("Crate", Affine3A::IDENTITY, Affine3A::from_translation(Vec3::X * x), None)
    }

    #[test]
    fn the_world_stays_small_and_forgets_the_oldest_places_first() {
        let mut world = World::default();
        for (visit, name) in ["Ridge", "Valley", "Hut", "Lake"].into_iter().enumerate() {
            world.places.insert(name.into(), Trace { visit: visit as u64, marks: marks(6000), moved: Vec::new() });
        }
        world.places.get_mut("Ridge").unwrap().moved.push(crate_at(1.0));
        world.stands("Hut", vec![crate_at(2.0); THINGS + 9]);
        let count = |world: &World| world.places.values().map(|it| it.marks.len()).collect::<Vec<_>>();
        assert_eq!(count(&world), [6000, 6000, 0, 4000], "by name: the hut, the lake, the ridge and the valley");
        assert_eq!((world.places["Hut"].moved.len(), world.places["Ridge"].moved.len()), (THINGS, 1), "a crate takes no room of the marks");
        for it in 0..PLACES + 20 {
            world.places.insert(format!("Room{it}"), Trace { visit: 100 + it as u64, marks: Marks::default(), moved: vec![crate_at(1.0)] });
        }
        world.tidy();
        assert!(world.places.len() == PLACES && !world.places.contains_key("Room19") && world.places.contains_key("Room20"));
        assert!(
            serde_json::to_vec(&World { places: [("Hut".into(), Trace { marks: marks(6000), ..Default::default() })].into(), ..world }).unwrap().len()
                < 400_000
        );
    }

    #[test]
    fn what_cannot_stand_anywhere_is_left_out() {
        let mut world = World::default();
        let flat = Moved { to: [0.0; 12], ..crate_at(1.0) };
        let wide = Moved { door: Some(Ajar { open: 1e9, ..Default::default() }), ..crate_at(1.0) };
        world.sky.fresh = -1.0;
        world.stands("Hut", vec![flat, wide, crate_at(3.0)]);
        assert_eq!((world.places["Hut"].moved.len(), world.sky), (1, Sky::default()));
        world.stands("Hut", Vec::new());
        assert!(world.is_empty(), "and a place in which nothing is other takes no room");
    }

    #[test]
    fn a_mistake_in_the_ground_costs_nobody_the_marks_that_were_there() {
        let folder = std::env::temp_dir().join(format!("heaven-traces-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let soft = |text: &str| std::fs::write(folder.join("Soft.json"), text).unwrap();
        let powder = r#"{"Hill": {"ground": "powder_snow", "on": ["Snow"], "sinks": 0.05, "deepest": 0.12}}"#;
        let world = World { places: [("Hill".into(), Trace { visit: 1, marks: marks(3), moved: Vec::new() })].into(), ..World::default() };
        let mut traces = Traces::default();
        traces.begins(world.clone());
        soft("half");
        traces.goes_to(&folder, "Hill");
        assert!(traces.tracks.is_none());
        // Somebody repairs it, and he comes back.
        soft(powder);
        traces.goes_to(&folder, "Hill");
        assert!(traces.tracks.is_none(), "nobody reads it for every picture");
        for place in ["Hut", "Hill"] {
            traces.goes_to(&folder, place);
        }
        assert_eq!(traces.tracks.as_ref().map(Tracks::len), Some(3));
        assert_eq!(traces.world().places["Hill"].marks, world.places["Hill"].marks);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn time_changes_nothing_in_a_world_without_a_mark() {
        let mut traces = Traces::default();
        traces.pass(100.0);
        assert!(traces.world().is_empty());
        traces.weather.snow = 0.036;
        traces.pass(100.0);
        assert!((traces.fresh() - 0.001).abs() < 1e-6 && !traces.world().is_empty(), "snow that fell lies there wherever he goes next");
        traces.forgets();
        assert!(traces.world().is_empty() && traces.weather.is_dry());
    }
}
