//! Something that the player drives, such as a sled. The game brings the vehicle itself, and this is all that the play
//! layer knows of it: what a cue asks for, what he holds down, where his eyes are, and what there is to draw and to hear.

use anyhow::Result;
use glam::{Affine3A, Vec2, Vec3};
use heaven_asset::{Camera, Lamp};
use heaven_scene::{Lies, Mount};
use serde_json::Value;

use crate::Held;

mod spray;
pub use spray::{Jet, Spray};

/// A short pulse, refreshed while the surface still vibrates. Unsupported motors stay silent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rumble {
    /// Strength of the low and high frequency motors from 0 to 1.
    pub motors: [f32; 2],
    /// Independent left and right trigger motors on controllers that have them.
    pub triggers: [f32; 2],
    pub millis: u32,
}

/// Where the named spots of a scene are, on the axes of the place that is drawn now.
pub type Spots<'a> = &'a dyn Fn(&str) -> Option<Lies>;

/// A sound that goes on, by its name in BuildData/Sounds.json, with how loud and how fast it plays against its recording, and where it
/// comes from. Without a place it is all around him.
/// For several sources of the same recording the order is their identity.
/// Leave a silent source in its slot (loud = 0) while a following one plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Hums {
    pub name: String,
    pub loud: f32,
    pub pitch: f32,
    pub at: Option<Vec3>,
}

/// A sound that plays once.
#[derive(Clone, Debug, PartialEq)]
pub struct Sounds {
    pub name: String,
    pub loud: f32,
    pub at: Option<Vec3>,
}

/// A mesh, such as `/Game/Vehicles/Meshes/Sled`, and where it stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub mesh: String,
    /// Another surface than its own, by a name in BuildData.
    pub material: Option<String>,
    pub place: Affine3A,
}

/// What a vehicle adds to a picture.
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    pub meshes: Vec<Part>,
    pub lamps: Vec<Lamp>,
}

/// Something that happened to it, by its name, such as `Catches`. A cue can wait for that.
pub type Happened = String;

pub trait Ride: Send {
    /// Another cue begins. `asks` is what stands under `vehicle` in it, and none for a cue without one. Give back whether the vehicle has
    /// him from now on.
    fn begins(&mut self, cue: &str, asks: Option<&Value>, spots: Spots) -> Result<()>;

    /// A cue that is behind him already, for somebody who comes in halfway: whatever it asked of him he did. `ends` is where it waited for
    /// him, so that is where he is after it. A vehicle that nobody has to get on needs no more than the cue itself.
    fn passes(&mut self, cue: &str, asks: &Value, _ends: Option<Lies>, spots: Spots) -> Result<()> {
        self.begins(cue, Some(asks), spots)
    }

    /// Lets time pass, and says what happened meanwhile. `feet` is where he stands while he is not on it.
    fn tick(&mut self, held: &Held, feet: Vec3, looks: Vec3, seconds: f32, spots: Spots) -> Vec<Happened>;

    /// What E does here, in words.
    fn prompt(&self, feet: Vec3) -> Option<String>;
    fn uses(&mut self);

    /// His view when he looks straight ahead, while he is on it.
    fn view(&self) -> Option<Camera>;
    /// Where he stands on the ground with it, for whoever looks at him and for when he gets off.
    fn stands(&self) -> Option<Lies>;
    /// Where somebody is that it moves along, by name, such as another driver.
    fn others(&self) -> Vec<(String, Lies)> {
        Vec::new()
    }

    /// How somebody who stands in for the player holds the stick to get there. None when it drives like anything else.
    fn steers(&self, _to: Vec3) -> Option<Vec2> {
        None
    }

    /// Whom it carries, by name, with where it has her hips, hands and feet. He sees his own body this way when he looks down.
    fn mounts(&self) -> Vec<(String, Mount)> {
        Vec::new()
    }

    /// While he walks with equipment in his hands, his mounted torso can follow a downward look.
    fn bends_on_foot(&self) -> bool {
        false
    }

    /// Material thrown up by moving parts, in world space, and its linear colour.
    fn dust(&self) -> Option<(&[heaven_asset::Puff], Vec3)> {
        None
    }

    /// Called while the staging has control and tick is suspended. Discard
    /// transient effects so they cannot reappear when control returns.
    fn clear_feedback(&mut self) {}

    fn rumble(&self) -> Rumble {
        Rumble::default()
    }

    fn drawn(&self) -> Drawn;
    /// What of it may lie on the ground now, for the tracks that it leaves in soft ground: meshes with where they are, always in the same order. Of
    /// these only the shapes in BuildData/Runners.json leave any, and only while they lie there. It is asked after every [`Ride::tick`], so
    /// whoever draws a lot says here only what glides.
    fn glides(&self) -> Vec<(String, Affine3A)> {
        self.drawn().meshes.into_iter().map(|it| (it.mesh, it.place)).collect()
    }
    /// It was put somewhere else since anybody last asked, so no track leads there. A jump that nothing could slide needs no word.
    fn was_put(&mut self) -> bool {
        false
    }
    fn hums(&self) -> Vec<Hums>;
    /// What sounded since somebody last asked.
    fn sounds(&mut self) -> Vec<Sounds> {
        Vec::new()
    }

    /// What a kept game has to know of it, or null for a vehicle that begins again at its cue.
    fn save(&self) -> Value;
    /// Puts it back as it was saved. Every scene has a vehicle of its own, and one that is loaded has heard the cues before the one
    /// that is on through [`Ride::passes`]. That one comes after this.
    fn load(&mut self, from: &Value) -> Result<()>;
}
