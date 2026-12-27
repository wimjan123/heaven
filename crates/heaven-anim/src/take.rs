//! Motion of one body in memory: a pose for every frame, the numbers of a face, and what stands on the ground.

use std::{collections::BTreeMap, sync::Arc};

use glam::{Quat, Vec3};

use crate::{Place, Pose, Skeleton, between};

/// What of somebody rests on the ground in one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Touch(pub u8);

impl Touch {
    pub const HEEL: [Self; 2] = [Self(1), Self(2)];
    pub const BALL: [Self; 2] = [Self(4), Self(8)];
    pub const NONE: Self = Self(0);

    pub fn has(self, what: Self) -> bool {
        self.0 & what.0 != 0
    }

    pub fn with(self, what: Self) -> Self {
        Self(self.0 | what.0)
    }

    /// The same on the other side.
    fn mirrored(self) -> Self {
        Self((self.0 & 0b0101) << 1 | (self.0 & 0b1010) >> 1)
    }
}

#[derive(Clone, Debug)]
pub struct Take {
    pub skeleton: Arc<Skeleton>,
    pub fps: f32,
    /// At least one.
    pub poses: Vec<Pose>,
    /// Numbers of a face by the name of their control, one for each pose.
    pub curves: BTreeMap<String, Vec<f32>>,
    /// Empty as long as nobody looked, and otherwise one for each pose.
    pub touches: Vec<Touch>,
    /// Which bones somebody recorded. The others only have a pose so that a picture of it looks right.
    pub moved: Vec<bool>,
}

impl Take {
    pub fn new(skeleton: Arc<Skeleton>, fps: f32, poses: Vec<Pose>) -> Self {
        Self { moved: vec![true; skeleton.len()], skeleton, fps, poses, curves: BTreeMap::new(), touches: Vec::new() }
    }

    pub fn seconds(&self) -> f32 {
        self.poses.len().saturating_sub(1) as f32 / self.fps
    }

    /// The pose at a second. Before the beginning and behind the end it stands still.
    pub fn fill(&self, second: f32, out: &mut Pose) {
        let (first, next, share) = between(f64::from(second * self.fps), self.poses.len());
        out.clone_from(&self.poses[first]);
        if share > 0.0 {
            out.blend(&self.poses[next], share);
        }
    }

    pub fn curve(&self, name: &str, second: f32) -> Option<f32> {
        let values = self.curves.get(name)?;
        let (first, next, share) = between(f64::from(second * self.fps), values.len());
        Some(values[first] + (values[next] - values[first]) * share)
    }

    pub fn touch(&self, second: f32) -> Touch {
        self.touches.get((second * self.fps).round().max(0.0) as usize).or(self.touches.last()).copied().unwrap_or_default()
    }

    /// The same motion at other moments: one frame for each second in `at`, played at `fps`.
    pub fn at_times(&self, at: &[f32], fps: f32) -> Self {
        let mut out = Self::new(self.skeleton.clone(), fps, Vec::with_capacity(at.len()));
        for second in at {
            let mut pose = self.poses[0].clone();
            self.fill(*second, &mut pose);
            out.poses.push(pose);
        }
        out.curves = self.curves.keys().map(|name| (name.clone(), at.iter().filter_map(|second| self.curve(name, *second)).collect())).collect();
        out.moved.clone_from(&self.moved);
        if !self.touches.is_empty() {
            out.touches = at.iter().map(|second| self.touch(*second)).collect();
        }
        out
    }

    /// A stretch of it at another rate and speed. 2 is twice as fast.
    pub fn cut(&self, from: f32, until: f32, speed: f32, fps: f32) -> Self {
        let (from, until) = (from.clamp(0.0, self.seconds()), until.clamp(0.0, self.seconds()));
        let count = ((until - from).max(0.0) / speed * fps + 1e-3) as usize + 1;
        self.at_times(&(0..count).map(|frame| from + frame as f32 / fps * speed).collect::<Vec<_>>(), fps)
    }

    /// As it would look in a mirror. `other` names the bone on the other side, and `still` the rest pose on the axes of the body.
    pub fn mirrored(&self, other: &[u16], still: &[Place]) -> Self {
        let flip = |turn: Quat| Quat::from_xyzw(turn.x, -turn.y, -turn.z, turn.w);
        let mut out = self.clone();
        for (from, to) in self.poses.iter().zip(&mut out.poses) {
            let posed = from.placed(&self.skeleton);
            let mut world: Vec<Place> = Vec::with_capacity(still.len());
            for (bone, twin) in other.iter().enumerate() {
                let (twin, bone16) = (usize::from(*twin), bone as u16);
                let turn = flip(posed.bones()[twin].turn * still[twin].turn.conjugate()) * still[bone].turn;
                let parent = self.skeleton.parent(bone16).map_or(Place::HERE, |parent| world[usize::from(parent)]);
                let own = &mut to.bone(bone16);
                own.turn = (parent.turn.conjugate() * turn).normalize();
                // Only the root and the hips move. Everything else keeps the length it has on its own side.
                if self.skeleton.parent(bone16).is_none_or(|parent| self.skeleton.parent(parent).is_none()) {
                    let at = posed.bones()[twin].at * Vec3::new(-1.0, 1.0, 1.0);
                    own.at = parent.turn.conjugate() * (at - parent.at);
                }
                let place = to.bones()[bone].within(&parent);
                world.push(place);
            }
        }
        let twin = |name: &str| match name.char_indices().next_back() {
            Some((at, 'L')) => format!("{}R", &name[..at]),
            Some((at, 'R')) => format!("{}L", &name[..at]),
            // The jaw and the mouth move to a side as a whole, and an eye has its own side behind that.
            _ => name.replace("Left", "\0").replace("Right", "Left").replace('\0', "Right"),
        };
        let looks = |name: String| if name.contains("eyeLook") { name.replace("Left", "\0").replace("Right", "Left").replace('\0', "Right") } else { name };
        out.curves = self.curves.iter().map(|(name, values)| (looks(twin(name)), values.clone())).collect();
        out.touches = self.touches.iter().map(|touch| touch.mirrored()).collect();
        out.moved = other.iter().map(|twin| self.moved[usize::from(*twin)]).collect();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk() -> Take {
        let skeleton = Arc::new(Skeleton::new(vec!["root".into()], vec![None], vec![Place::HERE]).unwrap());
        let poses = (0..31).map(|frame| Pose::new(vec![Place::new(Vec3::new(frame as f32, 0.0, 0.0), Quat::IDENTITY)])).collect();
        Take { curves: BTreeMap::from([("CTRL_expressions_eyeLookLeftL".into(), (0..31).map(|it| it as f32).collect())]), ..Take::new(skeleton, 30.0, poses) }
    }

    #[test]
    fn a_stretch_begins_and_ends_where_it_was_asked() {
        let cut = walk().cut(0.2, 0.8, 2.0, 60.0);
        assert_eq!(cut.poses.len(), 19);
        assert!((cut.poses[0].bones()[0].at.x - 6.0).abs() < 1e-3 && (cut.poses[18].bones()[0].at.x - 24.0).abs() < 1e-3);
        assert!((cut.curves["CTRL_expressions_eyeLookLeftL"][18] - 24.0).abs() < 1e-3);
    }

    #[test]
    fn a_mirror_turns_sides_around() {
        let take = Take { touches: vec![Touch::HEEL[0].with(Touch::BALL[1]); 31], ..walk() };
        let mirrored = take.mirrored(&[0], &[Place::HERE]);
        assert_eq!(mirrored.poses[30].bones()[0].at.x, -30.0);
        assert!(mirrored.curves.contains_key("CTRL_expressions_eyeLookRightR"));
        assert_eq!(mirrored.touches[0], Touch::HEEL[1].with(Touch::BALL[0]));
    }
}
