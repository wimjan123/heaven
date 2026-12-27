//! What the staging has the player do right before his eyes, where he looks for himself. A camera sees that from outside. From his own eyes a
//! hand at his mouth and what is between his lips lie under the edge of the picture, so they come in from below.

use glam::{Quat, Vec3};
use heaven_anim::Place;

/// Metres that his staged body goes ahead of him, so that his hands work where he sees them.
pub const AHEAD: f32 = 0.09;
/// How far under his eyes a hand is at his mouth, and how far when it no longer goes along with his look.
const MOUTH: [f32; 2] = [0.17, 0.34];
/// What is this near to his eyes hangs at his lips.
const LIPS: f32 = 0.2;
/// What is further from his eyes than this is in his hands, and nothing that [`at_lips`] put there is.
pub const HANDS: f32 = 0.24;
/// Where that goes, on the axes of a view: from its place at the lips, and how far it tips up.
const COMES: Vec3 = Vec3::new(0.016, 0.125, -0.004);
const TIPS: f32 = 0.25;
const ASIDE: f32 = -0.2;

/// How a staged body moves so that its eyes are those of a player who stands and looks for himself: over the ground and around, and no more
/// down or up than his own eyes are. Without `faces` it keeps its own way.
pub fn brought(eyes: Place, own: Vec3, faces: Option<Quat>) -> Place {
    let yaw = |turn: Quat| heaven_anim::heading(turn * heaven_anim::AHEAD);
    let turn = faces.map_or(Quat::IDENTITY, |it| Quat::from_rotation_z(yaw(it) - yaw(eyes.turn)));
    Place::new(own - turn * eyes.at, turn)
}

/// The same body, whose hands go up and down with his look as far as they are at his mouth. `low` is how far the higher hand is under his eyes.
pub fn follows(moved: Place, own: Vec3, looks: Quat, low: f32) -> Place {
    let share = ((MOUTH[1] - low) / (MOUTH[1] - MOUTH[0])).clamp(0.0, 1.0);
    let share = share * share * (3.0 - 2.0 * share);
    let ahead = looks * Vec3::Y;
    let level = Vec3::new(ahead.x, ahead.y, 0.0).normalize_or(Vec3::Y);
    let turn = Quat::from_axis_angle(level.cross(Vec3::Z), ahead.z.clamp(-1.0, 1.0).asin() * share);
    let at = own + turn * (moved.at - own) + turn * level * AHEAD;
    Place::new(at, turn * moved.turn)
}

/// Where something hangs that is at his lips, on the axes of the scene, or none for what is not. `eyes` are those of the staged head, whose
/// view goes along its own Y, and `own` and `looks` the player's.
pub fn at_lips(thing: Place, eyes: Place, own: Vec3, looks: Quat) -> Option<Place> {
    let back = eyes.turn.conjugate();
    let (at, turn) = (back * (thing.at - eyes.at), back * thing.turn);
    (at.length() < LIPS).then(|| {
        let tips = Quat::from_rotation_z(ASIDE) * Quat::from_rotation_x(TIPS);
        Place { at: own + looks * (at + COMES), turn: looks * tips * turn, ..thing }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_staged_body_comes_to_the_eyes_of_the_player() {
        let eyes = Place::new(Vec3::new(1.0, 2.0, 1.6), Quat::from_rotation_z(0.4));
        let (own, faces) = (Vec3::new(1.3, 2.2, 1.7), Quat::from_rotation_z(2.0));
        let stays = brought(eyes, own, None);
        assert!((stays.turn.angle_between(Quat::IDENTITY) < 1e-4) && eyes.within(&stays).at.distance(own) < 1e-4, "{stays:?}");
        let turns = brought(eyes, own, Some(faces));
        assert!(eyes.within(&turns).at.distance(own) < 1e-4 && eyes.within(&turns).turn.angle_between(faces) < 1e-3, "{turns:?}");
    }

    #[test]
    fn hands_at_his_mouth_go_along_with_his_look_and_others_do_not() {
        let own = Vec3::new(0.0, 0.0, 1.6);
        let down = Quat::from_rotation_x(-0.5);
        let hand = |low: f32| Place::new(own + Vec3::new(0.0, 0.2, -low), Quat::IDENTITY).within(&follows(Place::default(), own, down, low));
        assert!((hand(0.5).at - own).distance(Vec3::new(0.0, 0.2 + AHEAD, -0.5)) < 1e-3, "{:?}", hand(0.5));
        let near = down.conjugate() * (hand(0.1).at - own);
        assert!(near.distance(Vec3::new(0.0, 0.2 + AHEAD, -0.1)) < 1e-3, "{near:?}");
    }

    #[test]
    fn what_is_at_his_lips_comes_in_low_wherever_he_looks() {
        // 83 mm long, from his lips away from him.
        let eyes = Place::new(Vec3::new(3.0, 1.0, 1.6), Quat::IDENTITY);
        let thing = Place::new(eyes.at + Vec3::new(0.0, 0.008, -0.094), Quat::IDENTITY);
        for looks in [Quat::IDENTITY, Quat::from_rotation_z(1.0) * Quat::from_rotation_x(-0.6)] {
            let hangs = at_lips(thing, eyes, Vec3::ZERO, looks).unwrap();
            let low = |along: f32| {
                let at = looks.conjugate() * (hangs.at + hangs.turn * Vec3::Y * along);
                (-at.z).atan2(at.y).to_degrees()
            };
            assert!((16.0..21.0).contains(&low(0.083)), "its tip is in the picture: {}", low(0.083));
            assert!(low(0.05) > 22.0, "and the rest of it is not: {}", low(0.05));
            assert!((hangs.at + hangs.turn * Vec3::Y * 0.083).length() < HANDS);
        }
        assert!(at_lips(Place::new(eyes.at + Vec3::Y * 0.4, Quat::IDENTITY), eyes, Vec3::ZERO, Quat::IDENTITY).is_none());
    }
}
