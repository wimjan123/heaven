//! The body of a player who walks himself, laid over the one that the staging has for him. [`heaven_anim::own`] moves it. Here it gets into
//! the moment, and from one that somebody else has back to it.

use std::{path::Path, sync::Arc};

use glam::{Vec2, Vec3};
use heaven_anim::{
    Human, Place, Posed,
    mount::Holds,
    own::{Beat, Goes, Has, Own},
    walk::Moves,
};
use heaven_asset::trail;
use heaven_clip::People;

use crate::plan::{Person, Thing, Who, reach::Built};
use crate::tracks::Footfall;

/// Seconds in which his body goes from one that somebody else has to his own and back. Between a directed shot and his own eyes it takes no
/// longer than the glide of the view, so with a cut it is there at once.
const MELTS: f32 = 0.45;
/// What is this near to the middle of a hand is in it, in metres.
const HELD: f32 = 0.25;

/// The body of the one whose eyes the camera is, as he walks.
pub(crate) struct Walks {
    own: Own,
    lands: [bool; 2],
}

/// What of the staging has a hold on him in a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Held {
    /// The staging has the camera, and how many seconds the view glides between that and his eyes.
    pub directed: bool,
    pub glide: f32,
    /// His hands do what the staging has them do.
    pub staged: bool,
    /// Something carries him.
    pub rides: bool,
}

impl Walks {
    /// `data` is the folder BuildData. Without recordings of how somebody goes he walks like anybody.
    pub fn open(who: &Who, data: Option<&Path>, people: &dyn People, human: &Human) -> Self {
        let Some(data) = data else { return Self::new(Moves::plain(human.clone())) };
        let name = who.character.rsplit("BP_").next().unwrap_or_default();
        let moves = heaven_clip::moves(name, data, people).inspect(|_| packs(data, people)).unwrap_or_else(|why| {
            trail::lost(format!("{} walks like anybody: {why:#}", who.name));
            Moves::plain(human.clone())
        });
        Self::new(moves)
    }

    pub fn new(moves: Moves) -> Self {
        Self { own: Own::new(Arc::new(moves)), lands: [false; 2] }
    }

    /// One picture on, or none in which he does not go on his own feet.
    pub fn step(&mut self, to: Option<&Goes>, ground: &dyn Fn(Vec2) -> f32, lift: f32, seconds: Option<f32>) {
        let before = if self.is_on() && seconds.is_some() { self.own.stands() } else { [false; 2] };
        match to {
            Some(to) => self.own.step(to, ground, lift, seconds),
            None => self.own.rests(),
        }
        let now = self.own.stands();
        self.lands = std::array::from_fn(|side| self.is_on() && !before[side] && now[side]);
    }

    /// Only a landing makes a print. Looking around with a foot still planted makes none.
    pub fn footfalls(&self) -> impl Iterator<Item = Footfall> {
        self.lands.into_iter().enumerate().filter(|(_, down)| *down).map(|(side, _)| {
            let [heel, ball] = self.own.sole(side);
            let way = ball - heel;
            Footfall { at: heel.midpoint(ball), yaw: (-way.x).atan2(way.y) }
        })
    }

    /// Somebody else begins with the scene. How he goes is still known.
    pub fn cut(&mut self) {
        self.lands = [false; 2];
        self.own.cut();
    }

    pub fn beat(&self) -> Option<Beat> {
        self.own.beat()
    }

    /// Whether his feet have him now.
    pub fn is_on(&self) -> bool {
        self.own.pose().is_some()
    }

    /// Lays how he walks over how the staging has him. False when he does not walk.
    pub fn lay(&self, built: &Built, person: &mut Person) -> bool {
        let Some(pose) = self.own.pose().filter(|_| !person.body.is_empty()) else { return false };
        let before = built.pose(&person.body);
        built.put(pose, &before, &mut person.body);
        // His hands are at nothing, so that they find room beside a coat.
        person.busy = [0.0; 2];
        true
    }

    /// His hands do what the staging has them do, and his legs go on below that.
    pub fn steps_under(&self, built: &Built, person: &mut Person) {
        let before = built.pose(&person.body);
        let mut pose = before.clone();
        self.own.steps_under(&mut pose);
        built.put(&pose, &before, &mut person.body);
    }

    /// What everybody sees of him in the end. When somebody else has him than in the picture before, he goes there softly, and `held` goes
    /// along with the hand that it is in.
    pub fn shows<'a>(&mut self, held: Held, built: &Built, person: &mut Person, things: impl Iterator<Item = &'a mut Thing>, seconds: Option<f32>) {
        if !person.present || person.body.is_empty() {
            return self.own.cut();
        }
        let has = match held {
            Held { directed: true, .. } => Has::Staging,
            Held { rides: true, .. } => Has::Ride,
            Held { staged: true, .. } => Has::Hands,
            _ => Has::Feet,
        };
        let melts = match (has, self.own.had()) {
            // What carries him says itself how much it has him.
            (Has::Ride, _) => 0.0,
            (Has::Staging, _) | (_, Some(Has::Staging)) => held.glide.min(MELTS),
            _ => MELTS,
        };
        let before = built.pose(&person.body);
        let mut pose = before.clone();
        if !self.own.shows(has, &mut pose, melts, seconds) {
            return;
        }
        built.put(&pose, &before, &mut person.body);
        let human = &built.human;
        let (was, now) = (human.place(&before), human.place(&built.pose(&person.body)));
        for thing in things {
            let far = |side: usize| palm(human, &was, side).distance(thing.place.at);
            let side = usize::from(far(1) < far(0));
            if far(side) < HELD {
                let hand = human.arm[side].end;
                thing.place = Place { scale: thing.place.scale, ..thing.place.against(was.bone(hand)).within(now.bone(hand)) };
            }
        }
    }
}

/// Whoever packs the game takes along what says how he goes. Whoever reads a recording leaves that to others, because one of a real person stays
/// where it is.
fn packs(data: &Path, people: &dyn People) {
    if !trail::is_on() {
        return;
    }
    let walks = std::fs::read_dir(data.join("Motion/Walks")).into_iter().flatten().flatten().map(|it| it.path());
    let named = ["moves", "manners", "leaps"].map(|it| data.join(format!("Motion/{it}.json")));
    let read = people.inputs().files().into_keys().map(std::path::PathBuf::from).filter(|it| !people.inputs().private(it));
    named.into_iter().chain(walks).chain(read).filter(|it| it.is_file()).for_each(|it| trail::note(&it));
}

fn palm(human: &Human, posed: &Posed, side: usize) -> Vec3 {
    posed.bone(human.arm[side].end).at.midpoint(posed.bone(human.fingers[side][2][0]).at)
}

/// How far each hand is at what he lifts, for the room beside a coat.
pub(crate) fn busy(hands: &[Option<Holds>; 2]) -> [f32; 2] {
    hands.map(|it| it.map_or(0.0, |it| it.much.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use anyhow::{Result, ensure};
    use glam::Quat;
    use heaven_anim::{LEFT, RIGHT, Take, mannequin, repair::Trunk, walk::Air, walk::Eyes};
    use heaven_asset::pack;
    use heaven_clip::Inputs;

    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// Everybody has the bones of the mannequin, and nobody was ever recorded.
    #[derive(Default)]
    struct Anybody(Inputs);

    impl People for Anybody {
        fn inputs(&self) -> &Inputs {
            &self.0
        }
        fn bones(&self, _: &str) -> Result<Vec<pack::Bone>> {
            let skeleton = mannequin::human().skeleton;
            let rest = skeleton.rest();
            let place = |it: &Place| pack::Place { at: it.at.to_array(), turn: it.turn.to_array(), scale: it.scale.to_array() };
            let one =
                |(bone, name): (usize, &String)| pack::Bone { name: name.clone(), parent: skeleton.parent(bone as u16), rest: place(&rest.bones()[bone]) };
            Ok(skeleton.names().iter().enumerate().map(one).collect())
        }
        fn lift(&self, _: &str) -> f32 {
            0.0
        }
        fn eyes(&self, _: &str) -> Eyes {
            Eyes::default()
        }
        fn trunk(&self, _: &str) -> Option<Trunk> {
            None
        }
        fn unreal(&self, name: &str) -> Result<Take> {
            ensure!(false, "no {name} here");
            unreachable!()
        }
    }

    fn somebody() -> (Walks, Built, Person) {
        let human = mannequin::human();
        let who = Who { name: "One".into(), character: "/Game/Cast/BP_One".into(), viewer: true, stays: false, bones: human.skeleton.names().to_vec() };
        let built = Built::of(&who, &Anybody::default()).unwrap();
        let person = Person { present: true, body: human.skeleton.rest().bones().to_vec(), busy: [1.0; 2], ..Person::default() };
        (Walks::open(&who, Some(Path::new("nowhere")), &Anybody::default(), &built.human), built, person)
    }

    fn goes(at: Vec3) -> Goes {
        let turn = Quat::from_rotation_z(0.3);
        Goes { feet: at, speed: Vec2::ZERO, faces: 0.3, eyes: at + Vec3::Z * 1.51, looks: turn, low: false, air: Air::default(), rode: None }
    }

    const FREE: Held = Held { directed: false, glide: 1.0, staged: false, rides: false };

    #[test]
    fn only_a_shoe_that_lands_marks_the_ground_at_its_sole() {
        let (mut walks, built, mut person) = somebody();
        let mut to = goes(Vec3::new(8.0, 3.0, 0.2));
        let mut count = 0;
        for frame in 0..180 {
            if frame == 30 {
                to.speed = (Quat::from_rotation_z(to.faces) * Vec3::NEG_Y).truncate() * 1.4;
            }
            let by = (to.speed * DT).extend(0.0);
            to.feet += by;
            to.eyes += by;
            walks.step(Some(&to), &|_| 0.2, 0.03, Some(DT));
            assert!(walks.lay(&built, &mut person));
            let posed = built.human.place(&built.pose(&person.body));
            let feet: Vec<_> = walks.footfalls().collect();
            if frame < 30 {
                assert_eq!(feet.len(), if frame == 0 { 2 } else { 0 });
            }
            for foot in feet {
                let under = |side| {
                    let [heel, ball] = built.human.sole(&posed, side);
                    let along = Quat::from_rotation_z(foot.yaw) * Vec3::Y;
                    foot.at.distance(heel.midpoint(ball)) < 0.002 && along.dot(ball - heel) > 0.0
                };
                assert!(under(LEFT) || under(RIGHT));
                count += 1;
            }
        }
        assert!((5..=10).contains(&count), "{count} prints");
        walks.step(None, &|_| 0.2, 0.03, Some(DT));
        assert_eq!(walks.footfalls().count(), 0);
    }

    #[test]
    fn he_walks_like_anybody_without_a_recording_and_his_feet_carry_him() {
        let (mut walks, built, staged) = somebody();
        let mut person = staged.clone();
        assert!(!walks.lay(&built, &mut person) && person.body == staged.body, "nobody said where he is");
        let at = Vec3::new(8.0, 3.0, 0.2);
        walks.step(Some(&goes(at)), &|_| 0.2, 0.03, Some(DT));
        assert!(walks.is_on() && walks.lay(&built, &mut person));
        assert_eq!(person.busy, [0.0; 2], "his arms make room for a coat");
        let posed = built.human.place(&built.pose(&person.body));
        for side in [LEFT, RIGHT] {
            let sole = built.human.sole(&posed, side)[1];
            assert!((sole.z - 0.23).abs() < 0.005 && sole.truncate().distance(at.truncate()) < 0.35, "his shoe is on the ground: {sole}");
        }
        walks.step(None, &|_| 0.2, 0.03, Some(DT));
        assert!(!walks.is_on(), "something else has him");
    }

    #[test]
    fn a_shot_that_glides_melts_into_his_own_body_with_what_he_holds_and_a_cut_does_not() {
        for glide in [1.0, 0.0] {
            let (mut walks, built, staged) = somebody();
            let human = &built.human;
            let (directed, free) = (Held { directed: true, glide, ..FREE }, Held { glide, ..FREE });
            let hand = |person: &Person| *human.place(&built.pose(&person.body)).bone(human.arm[RIGHT].end);
            let show = |walks: &mut Walks, held: Held, person: &mut Person, seconds: Option<f32>| {
                let own = Place::new(Vec3::new(0.02, 0.0, -0.05), Quat::IDENTITY);
                let mut things =
                    [Thing { place: own.within(&hand(person)), visible: true }, Thing { place: Place::new(Vec3::splat(9.0), Quat::IDENTITY), visible: true }];
                walks.shows(held, &built, person, things.iter_mut(), seconds);
                assert!(things[0].place.against(&hand(person)).at.distance(own.at) < 1e-3, "it stays in his hand");
                assert_eq!(things[1].place.at, Vec3::splat(9.0), "and what lies elsewhere stays there");
            };
            let mut person = staged.clone();
            show(&mut walks, directed, &mut person, Some(DT));
            assert!(person.body == staged.body, "a staging has all of him");
            // His own feet, right where the staging had him.
            let to = goes(Vec3::ZERO);
            let mut own = staged.clone();
            walks.step(Some(&to), &|_| 0.0, 0.0, Some(DT));
            walks.lay(&built, &mut own);
            let mut first = own.clone();
            show(&mut walks, free, &mut first, Some(DT));
            let [was, now, is] = [&staged, &first, &own].map(|it| hand(it).at);
            if glide > 0.0 {
                assert!(now.distance(was) < 0.02 && is.distance(was) > 0.1, "it begins where he was: {was} {now} {is}");
                for _ in 0..40 {
                    first = own.clone();
                    show(&mut walks, free, &mut first, Some(DT));
                }
            }
            assert!(first.body == own.body);
            // A picture after a cut is what it is, whatever came before.
            let mut person = staged.clone();
            show(&mut walks, directed, &mut person, None);
            assert!(person.body == staged.body);
        }
    }

    #[test]
    fn a_vehicle_has_him_at_once_and_staged_hands_keep_their_place() {
        let (mut walks, built, staged) = somebody();
        let human = &built.human;
        let to = goes(Vec3::ZERO);
        let mut person = staged.clone();
        walks.step(Some(&to), &|_| 0.0, 0.0, Some(DT));
        walks.lay(&built, &mut person);
        walks.shows(FREE, &built, &mut person, std::iter::empty(), Some(DT));
        let mut rides = staged.clone();
        walks.shows(Held { rides: true, ..FREE }, &built, &mut rides, std::iter::empty(), Some(DT));
        assert!(rides.body == staged.body);
        // Only his legs go on below hands that the staging has.
        let mut under = staged.clone();
        under.body[usize::from(human.pelvis)].at.z -= 0.05;
        let before = human.place(&built.pose(&under.body));
        walks.steps_under(&built, &mut under);
        let after = human.place(&built.pose(&under.body));
        assert!([human.arm[LEFT].end, human.arm[RIGHT].end, human.head()].iter().all(|it| before.bone(*it) == after.bone(*it)));
        assert!([LEFT, RIGHT].iter().all(|it| before.bone(human.leg[*it].end).at.distance(after.bone(human.leg[*it].end).at) > 0.01));
    }

    #[test]
    fn a_hand_is_busy_as_far_as_it_is_at_something() {
        let holds = |much: f32| Some(Holds { wrist: Place::HERE, grip: 0.0, curl: [0.0; 5], much });
        assert_eq!(busy(&[None, holds(0.4)]), [0.0, 0.4]);
    }
}
