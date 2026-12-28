//! Where somebody treads on the strip, for whoever lets her wait there: a strip that stops in the middle of a step leaves a foot in the air,
//! and one that stops while both feet are down leaves somebody who stands.

use std::ops::Range;

use glam::Vec3;
use heaven_anim::Place;

use super::{Plan, file};
use crate::Lies;

/// Slower than this both feet stand, and faster than this the slowest moment of a step is still a step. Metres a second.
const STANDS: f32 = 0.1;
const STEPS: f32 = 0.8;
/// Frames before and after a moment in which no other one may have the feet slower.
const AROUND: usize = 5;
/// Somebody else who walks, and a thing that flies or swings, cannot stand still in the middle of it. Metres a second.
const WALKS: f32 = 0.3;
const FLIES: f32 = 0.6;
/// No line is this long, in seconds. It is a scene that was mixed as one recording, and voices may be in it.
const WHOLE: f64 = 45.0;

/// Somebody in one frame of the strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tread {
    /// On the axes of the place where the strip begins, as [`Plan::stands`] has it.
    pub lies: Lies,
    /// A hand of hers is at something, or on its way there.
    pub busy: bool,
    /// The strip can stand still here, and she stands with both feet down.
    pub halts: bool,
}

/// What of a frame has a speed.
struct Shot {
    root: Place,
    /// Without legs the root says how fast she is.
    feet: [Vec3; 2],
    others: Vec<Option<Vec3>>,
    things: Vec<Option<Vec3>>,
    busy: bool,
}

impl Plan {
    /// Somebody in each of these frames. None for a name that is not in the cast, or whose body does not belong to this scene.
    pub fn treads(&self, name: &str, frames: Range<u32>) -> Option<Vec<Tread>> {
        let who = self.people.iter().position(|it| it.who.name == name && it.body.is_some())?;
        let shots: Vec<Shot> = frames.clone().map(|frame| self.shot(who, f64::from(frame))).collect::<Option<_>>()?;
        let fps = self.fps() as f32;
        // From the frame before to the one after, and at both ends only half of that.
        let speed = |index: usize, at: &dyn Fn(&Shot) -> Option<Vec3>| {
            let (from, to) = (index.saturating_sub(1), (index + 1).min(shots.len() - 1));
            at(&shots[to]).zip(at(&shots[from])).map(|(to, from)| to - from).unwrap_or_default() * fps / (to - from).max(1) as f32
        };
        let feet: Vec<f32> =
            (0..shots.len()).map(|it| [0, 1].map(|side| speed(it, &|shot| Some(shot.feet[side])).length()).into_iter().fold(0.0, f32::max)).collect();
        let still = |index: usize| {
            let own = speed(index, &|shot| Some(shot.root.at));
            let near = index.saturating_sub(AROUND)..(index + AROUND + 1).min(shots.len());
            let stands = feet[index] < STANDS || feet[index] < STEPS && feet[near].iter().all(|it| feet[index] <= *it);
            stands
                && (0..self.people.len()).all(|it| speed(index, &|shot| shot.others[it]).length() < WALKS)
                && (0..self.props.len()).all(|it| {
                    let goes = speed(index, &|shot| shot.things[it]);
                    // What she carries goes along with her.
                    goes.length() < FLIES || (goes - own).length() < FLIES
                })
                && !self.file.drops.iter().any(|it| (it.from_frame..it.until_frame).contains(&(f64::from(frames.start) + index as f64)))
        };
        let tread =
            |(index, shot): (usize, &Shot)| Tread { lies: Lies::new(shot.root.at, crate::gait::faces(shot.root.turn)), busy: shot.busy, halts: still(index) };
        Some(shots.iter().enumerate().map(tread).collect())
    }

    fn shot(&self, who: usize, frame: f64) -> Option<Shot> {
        let there = |it: usize| self.people[it].present.as_ref().is_none_or(|it| it.contains(&frame));
        let mut row = Vec::new();
        self.people[who].body.as_ref()?.fill(frame, &mut row);
        let root = row.first()?.within(&self.origin);
        let feet = self.people[who].body.as_ref()?.ankles(&row).map_or([root.at; 2], |it| it.map(|at| self.origin.point(at)));
        let mut others = Vec::with_capacity(self.people.len());
        for (index, person) in self.people.iter().enumerate() {
            // Whoever plays has no staged body here, and she herself has her feet.
            let body = person.body.as_ref().filter(|_| index != who && !person.who.viewer && there(index));
            others.push(body.and_then(|body| {
                body.fill(frame, &mut row);
                row.first().map(|it| it.at)
            }));
        }
        let things = self.props.iter().map(|prop| Some(self.thing(prop, frame)).filter(|it| it.visible).map(|it| it.place.at)).collect();
        Some(Shot { root, feet, others, things, busy: self.is_busy(who, frame) })
    }

    /// Where both ankles of somebody are at a frame, the left one first, as she was staged.
    pub(crate) fn ankles(&self, who: usize, frame: f64) -> Option<[Vec3; 2]> {
        let (body, mut row) = (self.people[who].body.as_ref()?, Vec::new());
        body.fill(frame, &mut row);
        body.ankles(&row).map(|it| it.map(|at| self.origin.point(at)))
    }

    /// Whether a hand of somebody is at something, reaches for it, or is held by somebody else.
    fn is_busy(&self, who: usize, frame: f64) -> bool {
        let name = &self.people[who].who.name;
        self.taken.iter().any(|it| it.who == who && it.much(frame, self.fps()) > 0.0)
            || self
                .file
                .reaches
                .iter()
                .filter(|it| (it.at..=it.until).contains(&frame))
                .any(|it| it.who == *name || matches!(&it.to, file::Target::Named(to) if to.split_once('.').is_some_and(|(whom, _)| whom == name)))
    }

    /// Whether anybody can be heard to speak between two seconds of the strip. Lips and voice go together there, so the strip may not slow down.
    pub fn speaks(&self, seconds: Range<f64>) -> bool {
        let sounds = &self.file.sounds;
        let begun = &sounds[..sounds.partition_point(|it| it.at < seconds.end)];
        // A step can have a source (`who`) as well. Only a spoken line has a speaker.
        begun.iter().any(|it| (!it.speaker.is_empty() || it.seconds > WHOLE) && it.at + it.seconds > seconds.start)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Somebody who walks along -Y of the files for three seconds: each foot in turn goes ahead for half a second. In the third second a thing
    /// falls beside her.
    fn plan() -> Plan {
        let folder = std::env::temp_dir().join(format!("heaven-tread-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&folder).unwrap();
        let bones = ["root", "pelvis", "thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r"];
        let offsets =
            [[0.0, 0.0, 0.0], [0.0, 0.0, 90.0], [0.0, 0.0, 0.0], [0.0, 0.0, -45.0], [0.0, 0.0, -45.0], [0.0, 0.0, 0.0], [0.0, 0.0, -45.0], [0.0, 0.0, -45.0]];
        // A foot stands for six tenths of a second and goes ahead in the other four, so twice in each second both are down.
        let rows = (0..=90).flat_map(|frame| {
            let swings = |late: f32| {
                let phase = (frame as f32 / 30.0 + late).fract();
                let before = if phase < 0.6 { 0.36 - 1.2 * phase } else { 0.72 * file::smooth(f64::from((phase - 0.6) / 0.4)) as f32 - 0.36 };
                -(before / 0.9).asin()
            };
            let turn = |angle: f32| [(angle / 2.0).sin(), 0.0, 0.0, (angle / 2.0).cos()];
            let own = |bone: &str| match bone {
                "thigh_l" => turn(swings(0.0)),
                "thigh_r" => turn(swings(0.5)),
                _ => turn(0.0),
            };
            let places = [0.0, -4.0 * frame as f32, 0.0, 0.0, 0.0, 90.0];
            places.into_iter().chain(bones.iter().flat_map(|it| own(it)).collect::<Vec<_>>()).collect::<Vec<f32>>()
        });
        std::fs::write(folder.join("Body.bin"), rows.flat_map(f32::to_le_bytes).collect::<Vec<_>>()).unwrap();
        let falls = (0..=90).flat_map(|frame| [100.0, 0.0, if frame < 60 { 300.0 } else { 300.0 - 10.0 * (frame - 60) as f32 }, 0.0, 0.0, 0.0, 1.0]);
        std::fs::write(folder.join("Prop.bin"), falls.flat_map(f32::to_le_bytes).collect::<Vec<_>>()).unwrap();
        let body = json!({"asset": "A", "part": "Body", "file": "Body.bin", "start": 0, "frames": 90, "fps": 30, "names": bones, "offsets": offsets});
        let plan = json!({
            "scene": "Path", "key": "", "fps": 30, "frames": 90, "place": "Path", "origin": [0, 0, 0], "yaw": 0, "beats": [], "lamps": [],
            "cast": [{"name": "Anna", "class": "Anna.Anna_C", "present": [0, 90], "viewer": false, "stays": false, "clips": [body]}],
            "props": [{"name": "Ball", "mesh": "Ball", "material": "", "size": [1, 1, 1], "file": "Prop.bin"}],
            "touches": [{"who": "Anna", "part": "hand_l", "at": 15, "until": 20}],
            "sounds": [{"asset": "Step", "at": 0.2, "seconds": 0.3, "who": "Anna"}, {"asset": "Voice", "at": 1.0, "seconds": 0.5, "speaker": "Anna"}]
        });
        std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
        let mut plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();
        plan.hang(|_| None).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        plan
    }

    #[test]
    fn she_can_wait_between_two_steps_and_not_in_one() {
        let plan = plan();
        assert!(plan.treads("Berta", 0..90).is_none());
        let treads = plan.treads("Anna", 0..90).unwrap();
        let halts: Vec<usize> = treads.iter().enumerate().filter(|it| it.1.halts).map(|it| it.0).collect();
        assert!((3..=8).contains(&halts.len()), "{halts:?}");
        assert!(halts.iter().all(|it| *it < 61), "nothing hangs in the air while she waits: {halts:?}");
        assert!(treads[30].lies.at.distance(Vec3::new(0.0, 1.2, 0.0)) < 1e-3, "{:?}", treads[30].lies);
        assert!(treads[17].busy && !treads[45].busy);
    }

    #[test]
    fn only_a_voice_keeps_the_strip_from_slowing_down() {
        let plan = plan();
        assert_eq!([0.0..0.6, 0.6..1.1, 1.4..1.45, 1.6..2.0].map(|it| plan.speaks(it)), [false, true, true, false]);
    }
}
