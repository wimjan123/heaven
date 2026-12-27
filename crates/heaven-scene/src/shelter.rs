//! Whether somebody stands in a room, where no wind blows and nobody sees her breath. The game and the scenes ask the same.

use std::path::Path;

use glam::{Affine3A, Vec2, Vec3};
use heaven_asset::trail;
use serde::Deserialize;

use crate::{Ground, solid::Solids};

/// Somebody looks for a roof this far up, and for walls this far around.
const ROOF: f32 = 7.0;
const WALLS: f32 = 4.5;
const RAYS: usize = 8;
/// More closed than this is a room, and not an arch over the street.
const ROOM: f32 = 0.6;
/// Whoever is this far above a door is on another floor, in metres.
const STOREY: f32 = 3.0;
/// Behind a wall the wind is back after this many metres.
const LEE: f32 = 9.0;

/// The rooms behind the doors of a place, out of BuildData/Walking.json. Some have a ceiling that is too high to find.
#[derive(Clone, Debug, Default)]
pub struct Shelter {
    /// From the map into each room, with how wide and how deep it is.
    rooms: Vec<(Affine3A, [f32; 2])>,
}

impl Shelter {
    pub fn open(data: &Path, ground: &Ground) -> Self {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct File {
            places: std::collections::BTreeMap<String, Here>,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Here {
            rooms: Vec<Room>,
        }
        #[derive(Deserialize)]
        struct Room {
            door: String,
            size: [f32; 2],
        }
        let file: File = trail::read(data.join("Walking.json")).ok().and_then(|it| serde_json::from_slice(&it).ok()).unwrap_or_default();
        let rooms = file
            .places
            .get(&ground.name)
            .into_iter()
            .flat_map(|it| &it.rooms)
            .filter_map(|room| Some((ground.controls.iter().find(|it| it.name == room.door)?.place.inverse(), room.size)))
            .collect();
        Self { rooms }
    }

    /// How closed it is around a head: 0 under the open sky, and more with every wall when there is a roof.
    pub fn walls(solids: &Solids, head: Vec3) -> f32 {
        let free = |to: Vec3| solids.ray(head, head + to, &|it| !solids.is_here(it)).is_none();
        if free(Vec3::Z * ROOF) {
            return 0.0;
        }
        let walls = (0..RAYS).filter(|it| !free((Vec2::from_angle(std::f32::consts::TAU * *it as f32 / RAYS as f32) * WALLS).extend(0.0))).count();
        0.2 + 0.65 * walls as f32 / RAYS as f32
    }

    /// How much of a wind gets to a head: 0.2 right behind a wall and 1 in the open.
    pub fn lee(solids: &Solids, head: Vec3, wind: Vec3) -> f32 {
        let Some(from) = (-wind.truncate()).try_normalize() else { return 1.0 };
        // It comes from a little to both sides as well, so nothing changes at one step.
        let open = [-0.55f32, -0.28, 0.0, 0.28, 0.55].map(|turn| {
            let way = (Vec2::from_angle(turn).rotate(from) * LEE).extend(0.0);
            let far = solids.ray(head, head + way, &|it| !solids.is_here(it)).map_or(1.0, |it| it.share);
            far * far * (3.0 - 2.0 * far)
        });
        0.2 + 0.8 * open.iter().sum::<f32>() / open.len() as f32
    }

    pub fn is_indoors(&self, solids: &Solids, head: Vec3) -> bool {
        let inside = |(room, size): &(Affine3A, [f32; 2])| {
            let own = room.transform_point3(head);
            own.x.abs() < size[0] / 2.0 && own.y > 0.0 && own.y < size[1] && own.z.abs() < STOREY
        };
        self.rooms.iter().any(inside) || Self::walls(solids, head) > ROOM
    }
}
