//! The bones of a MetaHuman that somebody animates. Its other bones follow from these by the rules in its [`crate::Rig`].

use std::sync::Arc;

use anyhow::{Context, Result};
use glam::{Quat, Vec3};

use crate::{Place, Pose, Posed, Skeleton, limb::Limb};

pub const LEFT: usize = 0;
pub const RIGHT: usize = 1;
pub const FINGERS: [&str; 5] = ["thumb", "index", "middle", "ring", "pinky"];
/// People in Unreal face along Y, so in the engine they look along minus Y, with their left at X.
pub const AHEAD: Vec3 = Vec3::NEG_Y;

/// A skeleton of only the bones that somebody animates, with the ones that matter by name.
#[derive(Clone, Debug)]
pub struct Human {
    pub skeleton: Arc<Skeleton>,
    pub root: u16,
    pub pelvis: u16,
    /// From the waist up to the bone that carries the shoulders.
    pub spine: Vec<u16>,
    /// From the first bone of the neck up to the head.
    pub neck: Vec<u16>,
    pub clavicle: [u16; 2],
    pub arm: [Limb; 2],
    pub leg: [Limb; 2],
    pub ball: [u16; 2],
    /// Each finger from the palm outwards, thumb first.
    pub fingers: [[Vec<u16>; 5]; 2],
    /// Every bone in the space of the body, at rest.
    pub still: Posed,
    /// The other side of each bone, or itself in the middle.
    pub mirror: Vec<u16>,
}

/// Whether somebody animates this bone of a MetaHuman.
fn animated(name: &str) -> bool {
    let stem = name.strip_suffix("_l").or_else(|| name.strip_suffix("_r")).unwrap_or(name);
    let numbered = |of: &str| stem.strip_prefix(of).is_some_and(|rest| rest.len() == 2 && rest.bytes().all(|it| it.is_ascii_digit()));
    ["root", "pelvis", "head", "clavicle", "upperarm", "lowerarm", "hand", "thigh", "calf", "foot", "ball"].contains(&stem)
        || numbered("spine_")
        || numbered("neck_")
        || FINGERS.iter().any(|finger| stem.strip_prefix(finger).is_some_and(|rest| rest == "_metacarpal" || ["_01", "_02", "_03"].contains(&rest)))
}

impl Human {
    /// Out of a whole skeleton of a MetaHuman, or out of one that is already cut down.
    pub fn of(whole: &Skeleton) -> Result<Self> {
        let rest = whole.rest();
        let kept: Vec<u16> = (0..whole.len() as u16).filter(|bone| animated(&whole.names()[usize::from(*bone)])).collect();
        let parent = |bone: u16| whole.parent(bone).and_then(|parent| kept.iter().position(|it| *it == parent)).map(|parent| parent as u16);
        let names = kept.iter().map(|bone| whole.names()[usize::from(*bone)].clone()).collect();
        let skeleton =
            Skeleton::new(names, kept.iter().map(|bone| parent(*bone)).collect(), kept.iter().map(|bone| rest.bones()[usize::from(*bone)]).collect())?;
        Self::from(Arc::new(skeleton))
    }

    fn from(skeleton: Arc<Skeleton>) -> Result<Self> {
        let find = |name: &str| skeleton.find(name).with_context(|| format!("this is no MetaHuman: it has no {name}"));
        let sided = |name: &str| -> Result<[u16; 2]> { Ok([find(&format!("{name}_l"))?, find(&format!("{name}_r"))?]) };
        let still = skeleton.rest().placed(&skeleton);
        let limbs = |names: [&str; 3], points: Vec3| -> Result<[Limb; 2]> {
            let [a, b, c] = [sided(names[0])?, sided(names[1])?, sided(names[2])?];
            Ok([LEFT, RIGHT].map(|side| Limb {
                root: a[side],
                middle: b[side],
                end: c[side],
                pole: still.bone(a[side]).turn.conjugate() * points,
                hinge: points == AHEAD,
            }))
        };
        let row = |of: &str| (1..=9).map_while(|index| skeleton.find(&format!("{of}_{index:02}"))).collect::<Vec<_>>();
        let mut neck = row("neck");
        neck.push(find("head")?);
        let fingers = ["l", "r"].map(|side| {
            FINGERS
                .map(|finger| ["metacarpal", "01", "02", "03"].iter().filter_map(|part| skeleton.find(&format!("{finger}_{part}_{side}"))).collect::<Vec<_>>())
        });
        let other = |name: &str| match (name.strip_suffix("_l"), name.strip_suffix("_r")) {
            (Some(stem), _) => format!("{stem}_r"),
            (_, Some(stem)) => format!("{stem}_l"),
            _ => name.to_owned(),
        };
        let mirror = skeleton.names().iter().map(|name| find(&other(name))).collect::<Result<_>>()?;
        Ok(Self {
            root: find("root")?,
            pelvis: find("pelvis")?,
            spine: row("spine"),
            neck,
            clavicle: sided("clavicle")?,
            arm: limbs(["upperarm", "lowerarm", "hand"], -AHEAD)?,
            leg: limbs(["thigh", "calf", "foot"], AHEAD)?,
            ball: sided("ball")?,
            fingers,
            still,
            mirror,
            skeleton,
        })
    }

    pub fn head(&self) -> u16 {
        *self.neck.last().expect("it has a head")
    }

    /// The bone that carries the shoulders.
    pub fn chest(&self) -> u16 {
        *self.spine.last().unwrap_or(&self.pelvis)
    }

    pub fn place(&self, pose: &Pose) -> Posed {
        pose.placed(&self.skeleton)
    }

    /// How far a bone turned from its rest pose, on the axes of the body.
    pub fn turned(&self, posed: &Posed, bone: u16) -> Quat {
        posed.bone(bone).turn * self.still.bone(bone).turn.conjugate()
    }

    /// The middle between both hips.
    pub fn hips(&self, posed: &Posed) -> Vec3 {
        (posed.bone(self.leg[LEFT].root).at + posed.bone(self.leg[RIGHT].root).at) / 2.0
    }

    /// Thigh and shin at rest.
    pub fn leg_length(&self) -> f32 {
        self.leg[LEFT].length(&self.still)
    }

    /// Turns a bone so that it stands on the axes of the body as `turn` says, whatever it hangs on.
    pub fn stand(&self, pose: &mut Pose, posed: &Posed, bone: u16, turn: Quat) {
        let parent = self.skeleton.parent(bone).map_or(Quat::IDENTITY, |parent| posed.bone(parent).turn);
        pose.bone(bone).turn = (parent.conjugate() * turn).normalize();
    }

    /// Moves the hips on the axes of the body.
    pub fn shift(&self, pose: &mut Pose, by: Vec3) {
        let root = pose.bones()[usize::from(self.root)].turn;
        pose.bone(self.pelvis).at += root.conjugate() * by;
    }

    /// The heel and the ball of a foot on the ground below it, wherever the foot is now.
    pub fn sole(&self, posed: &Posed, side: usize) -> [Vec3; 2] {
        [self.leg[side].end, self.ball[side]].map(|bone| self.under(posed, bone))
    }

    /// The point on the ground below a bone at rest, as it moves with that bone.
    fn under(&self, posed: &Posed, bone: u16) -> Vec3 {
        let (still, now) = (self.still.bone(bone), posed.bone(bone));
        now.at + self.turned(posed, bone) * Vec3::new(0.0, 0.0, -still.at.z)
    }

    /// Where she stands and which way she faces, on the ground below her hips.
    pub fn footing(&self, posed: &Posed) -> Place {
        let hips = self.hips(posed);
        Place::new(Vec3::new(hips.x, hips.y, 0.0), Quat::from_rotation_z(heading(self.turned(posed, self.pelvis) * AHEAD)))
    }
}

/// How far somebody who faces along `way` has turned from [`AHEAD`], to her left, in radians.
pub fn heading(way: Vec3) -> f32 {
    way.x.atan2(-way.y)
}
