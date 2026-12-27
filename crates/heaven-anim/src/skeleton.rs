use std::collections::HashMap;

use anyhow::{Result, ensure};
use glam::{Affine3A, Vec4};

use crate::Place;

/// The bones of a body, a face or a garment. Parents always come before their children.
#[derive(Clone, Debug)]
pub struct Skeleton {
    names: Vec<String>,
    parents: Vec<Option<u16>>,
    rest: Vec<Place>,
    /// From the space of the body into that of each bone at rest.
    unbind: Vec<Affine3A>,
    by_name: HashMap<String, u16>,
}

/// Bones of one skeleton, in the order of a list of names. A name the skeleton does not have stays empty.
#[derive(Clone, Debug)]
pub struct Binding(Vec<Option<u16>>);

/// Something that hangs on a bone.
#[derive(Clone, Copy, Debug)]
pub struct Socket {
    pub bone: u16,
    pub place: Place,
}

impl Skeleton {
    pub fn new(names: Vec<String>, parents: Vec<Option<u16>>, rest: Vec<Place>) -> Result<Self> {
        ensure!(names.len() == parents.len() && names.len() == rest.len(), "a skeleton needs a parent and a rest pose for every bone");
        for (bone, parent) in parents.iter().enumerate() {
            ensure!(parent.is_none_or(|parent| usize::from(parent) < bone), "{} comes before its parent", names[bone]);
        }
        let by_name = names.iter().enumerate().map(|(bone, name)| (name.clone(), bone as u16)).collect();
        let mut made = Self { names, parents, rest, unbind: Vec::new(), by_name };
        made.unbind = made.rest().placed(&made).0.iter().map(|bone| bone.matrix().inverse()).collect();
        Ok(made)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn parent(&self, bone: u16) -> Option<u16> {
        self.parents[usize::from(bone)]
    }

    pub fn find(&self, name: &str) -> Option<u16> {
        self.by_name.get(name).copied()
    }

    /// Looks names up once, so a frame never compares text.
    pub fn bind<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Binding {
        Binding(names.into_iter().map(|name| self.find(name)).collect())
    }

    /// How everything hangs when nobody moves it.
    pub fn rest(&self) -> Pose {
        Pose(self.rest.clone())
    }
}

/// Every bone against its parent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose(Vec<Place>);

impl Pose {
    pub fn new(bones: Vec<Place>) -> Self {
        Self(bones)
    }

    pub fn bones(&self) -> &[Place] {
        &self.0
    }

    pub fn bone(&mut self, bone: u16) -> &mut Place {
        &mut self.0[usize::from(bone)]
    }

    /// Takes over the bones of a list. The others keep what they have.
    pub fn put(&mut self, binding: &Binding, places: &[Place]) {
        for (bone, place) in binding.0.iter().zip(places) {
            if let Some(bone) = bone {
                self.0[usize::from(*bone)] = *place;
            }
        }
    }

    /// Goes some of the way to another pose of the same skeleton.
    pub fn blend(&mut self, to: &Self, share: f32) {
        for (mine, other) in self.0.iter_mut().zip(&to.0) {
            *mine = mine.blend(other, share);
        }
    }

    /// Every bone in the space of the body.
    pub fn placed(&self, skeleton: &Skeleton) -> Posed {
        let mut out = Posed(Vec::with_capacity(self.0.len()));
        self.place(skeleton, &mut out);
        out
    }

    /// The same without making a new list.
    pub fn place(&self, skeleton: &Skeleton, out: &mut Posed) {
        out.0.clear();
        for (bone, parent) in self.0.iter().zip(&skeleton.parents) {
            let bone = parent.map_or(*bone, |parent| bone.within(&out.0[usize::from(parent)]));
            out.0.push(bone);
        }
    }
}

/// Every bone in the space of the body. A type of its own, so nobody stacks a pose twice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Posed(Vec<Place>);

impl Posed {
    pub fn bones(&self) -> &[Place] {
        &self.0
    }

    pub fn bone(&self, bone: u16) -> &Place {
        &self.0[usize::from(bone)]
    }

    pub fn socket(&self, socket: &Socket) -> Place {
        socket.place.within(&self.0[usize::from(socket.bone)])
    }

    /// What moves a point of the skin from its rest pose: the upper three rows of a matrix for each bone, as the card reads them.
    pub fn palette(&self, skeleton: &Skeleton, out: &mut Vec<[Vec4; 3]>) {
        out.clear();
        out.extend(self.0.iter().zip(&skeleton.unbind).map(|(bone, unbind)| {
            let moved = bone.matrix() * *unbind;
            let (rows, at) = (moved.matrix3.transpose(), moved.translation);
            [rows.x_axis.extend(at.x), rows.y_axis.extend(at.y), rows.z_axis.extend(at.z)]
        }));
    }
}

/// Takes the pose of one skeleton over to another by the names of the bones, as a garment follows the body under it.
#[derive(Clone, Debug)]
pub struct Follow {
    /// For each bone the one it copies, or none for a bone that only the follower has.
    from: Vec<Option<u16>>,
}

impl Follow {
    pub fn new(leader: &Skeleton, follower: &Skeleton) -> Self {
        Self { from: follower.names.iter().map(|name| leader.find(name)).collect() }
    }

    /// A bone the leader does not have hangs on its parent as `own` says.
    pub fn place(&self, leader: &Posed, follower: &Skeleton, own: &Pose, out: &mut Posed) {
        out.0.clear();
        for (bone, from) in self.from.iter().enumerate() {
            let place = match (from, follower.parents[bone]) {
                (Some(from), _) => leader.0[usize::from(*from)],
                (None, Some(parent)) => own.0[bone].within(&out.0[usize::from(parent)]),
                (None, None) => own.0[bone],
            };
            out.0.push(place);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};

    fn arm() -> Skeleton {
        let bend = Place::new(Vec3::X, Quat::from_rotation_z(0.3));
        Skeleton::new(vec!["shoulder".into(), "elbow".into(), "hand".into()], vec![None, Some(0), Some(1)], vec![bend; 3]).unwrap()
    }

    #[test]
    fn a_resting_body_leaves_the_skin_alone() {
        let (arm, mut palette) = (arm(), Vec::new());
        arm.rest().placed(&arm).palette(&arm, &mut palette);
        for [x, y, z] in palette {
            assert!(x.distance(Vec4::X) < 1e-6 && y.distance(Vec4::Y) < 1e-6 && z.distance(Vec4::Z) < 1e-6);
        }
    }

    #[test]
    fn the_palette_moves_a_point_with_its_bone() {
        let (arm, mut palette) = (arm(), Vec::new());
        let rest = arm.rest().placed(&arm);
        let mut pose = arm.rest();
        pose.bone(1).turn = Quat::from_rotation_x(1.0);
        let posed = pose.placed(&arm);
        posed.palette(&arm, &mut palette);
        let hangs = Vec3::new(0.1, 0.2, 0.3);
        let skin = rest.bones()[2].point(hangs).extend(1.0);
        let moved = Vec3::from(palette[2].map(|row| row.dot(skin)));
        assert!(moved.distance(posed.bones()[2].point(hangs)) < 1e-6);
    }

    #[test]
    fn a_place_goes_in_and_out_of_another() {
        let a = Place { at: Vec3::new(1.0, 2.0, 3.0), turn: Quat::from_rotation_y(0.7), scale: Vec3::splat(1.5) };
        let b = Place { at: Vec3::new(-1.0, 0.5, 0.0), turn: Quat::from_rotation_x(-1.1), scale: Vec3::splat(0.5) };
        let back = a.within(&b).against(&b);
        assert!(back.at.distance(a.at) < 1e-5 && back.turn.dot(a.turn).abs() > 0.99999);
    }

    #[test]
    fn a_follower_copies_by_name_and_keeps_its_own_bones() {
        let leader = arm();
        let glove = Skeleton::new(vec!["elbow".into(), "cuff".into()], vec![None, Some(0)], vec![Place::new(Vec3::Y, Quat::IDENTITY); 2]).unwrap();
        let (mut out, led) = (Posed::default(), leader.rest().placed(&leader));
        Follow::new(&leader, &glove).place(&led, &glove, &glove.rest(), &mut out);
        assert_eq!(out.bones()[0], led.bones()[1]);
        assert!(out.bones()[1].at.distance(led.bones()[1].point(Vec3::Y)) < 1e-6);
    }

    #[test]
    fn a_child_before_its_parent_is_refused() {
        assert!(Skeleton::new(vec!["a".into(), "b".into()], vec![Some(1), None], vec![Place::HERE; 2]).is_err());
    }
}
