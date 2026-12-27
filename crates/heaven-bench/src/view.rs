//! Where the camera stands: far enough for everybody, or so close that a hand fills the picture. It knows the whole scene beforehand, so it
//! goes along smoothly without lagging behind, stays on one side as long as nothing is in the way there, and cuts instead of floating past
//! somebody's back.

use glam::{Quat, Vec3};
use heaven_anim::{
    AHEAD, LEFT, Place, RIGHT,
    clear::{self, BodyPart, BodyShape, HandShape, Pill},
    grasp,
    hold::{Finger, Grip},
    prop::Parent,
    walk::smooth,
};
use heaven_asset::{Camera, Lens, Prop, prop::Hull};
use heaven_clip::scene::{Moment, Played};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// Everybody from head to foot.
    Whole,
    /// The hand and the thing where something happens.
    Hands,
    /// The same, square to that.
    Side,
    /// One of the holds, by its number in [`holds`].
    Grasp(usize),
}

impl View {
    pub fn name(self) -> String {
        match self {
            Self::Whole => "whole".into(),
            Self::Hands => "hands".into(),
            Self::Side => "side".into(),
            Self::Grasp(index) => format!("grasp{index}"),
        }
    }

    pub fn is_near(self) -> bool {
        self != Self::Whole
    }
}

/// What a hand has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    /// By its number in [`Played::grasps`].
    Thing(usize),
    /// By its number in [`Played::clasps`].
    Somebody(usize),
}

/// A hand that has a thing or somebody.
#[derive(Clone, Copy, Debug)]
pub struct Hold {
    pub who: usize,
    pub side: usize,
    pub grip: Grip,
    pub from: f32,
    pub until: f32,
    pub on: On,
}

impl Hold {
    pub fn is_on(&self, second: f32) -> bool {
        (self.from..=self.until).contains(&second)
    }
}

/// Every hold of a scene: first those of things, then those of people.
pub fn holds(played: &Played) -> Vec<Hold> {
    let things = played.grasps.iter().enumerate();
    let things = things.map(|(at, it)| Hold { who: it.who, side: it.side, grip: it.grip, from: it.from, until: it.until, on: On::Thing(at) });
    let people = played.clasps.iter().enumerate();
    let people = people.map(|(at, it)| Hold { who: it.who, side: it.side, grip: it.grip, from: it.from, until: it.until, on: On::Somebody(at) });
    things.chain(people).collect()
}

/// How the camera looks at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub at: Vec3,
    /// From there to the eye.
    pub way: Vec3,
    /// Metres from the left to the right edge of the picture, where it is sharp.
    pub wide: f32,
    pub near: bool,
    /// It does not go on from the moment before.
    pub cut: bool,
}

/// Metres of picture around a hand, and around one that is still on its way.
const CLOSE: f32 = 0.25;
const WIDE: f32 = 0.70;
/// Metres of the way of a hand that are in the picture.
const REACHES: f32 = 0.34;
/// Metres to the lens, at least, and for each metre of picture.
const LENS: f32 = 0.62;
const LONG: f32 = 1.5;
/// Radians from the left to the right edge of a picture of everybody.
const WHOLE: f32 = 0.42;

/// Metres to the lens for a close picture this wide, without a corner between both.
fn lens(wide: f32) -> f32 {
    (LENS.powi(4) + (wide * LONG).powi(4)).sqrt().sqrt()
}

impl Shot {
    pub fn far(&self) -> f32 {
        if self.near { lens(self.wide) } else { self.wide / 2.0 / (WHOLE / 2.0).tan() }
    }

    pub fn camera(&self) -> Camera {
        let far = self.far();
        let lens = self.near.then_some(Lens { fstop: 13.0, focus: far });
        Camera { lens, ..Camera::looking(self.at + self.way * far, self.at, 2.0 * (self.wide / 2.0 / far).atan()) }
    }

    /// Where a point of the world is in the picture, from 0 to 1 to the right and down.
    pub fn see(&self, at: Vec3, [width, height]: [u32; 2]) -> Option<[f32; 2]> {
        let camera = self.camera();
        let local = camera.turn.conjugate() * (at - camera.eye);
        let half = (camera.width / 2.0).tan();
        let high = half * height as f32 / width as f32;
        if local.y > 0.01 { Some([0.5 + local.x / local.y / half / 2.0, 0.5 - local.z / local.y / high / 2.0]) } else { None }
    }
}

/// How the camera goes through a whole scene.
pub struct Way {
    fps: f32,
    shots: Vec<Shot>,
}

/// Shots that are worked out in a second, and the seconds over which they flow into each other.
const FPS: f32 = 30.0;
const SOFT: f32 = 0.20;
/// Seconds before a hand takes something in which one already sees it come.
const EARLY: f32 = 0.6;
/// A hand that let go has gone when it is this many metres away, or after so many seconds.
const GONE: f32 = 0.17;
const LATE: f32 = 1.0;
/// Frames for which one way to look is judged.
const STEP: usize = 6;
/// The camera glides to a place that is nearer than this, in metres, and to a way that is turned less than this, in radians. Else it cuts.
const GLIDES: f32 = 0.30;
const TURNS: f32 = 0.65;
/// What it costs to glide to another way and to cut to one, against a step in which one sees nothing.
const COSTS: [f32; 2] = [1.2, 2.4];

impl Way {
    pub fn of(played: &Played, view: View, [width, height]: [u32; 2]) -> Self {
        let frames = (played.seconds * FPS).ceil() as usize + 1;
        let moments: Vec<Moment> = (0..frames).map(|it| played.at((it as f32 / FPS).min(played.seconds))).collect();
        let shots = if view == View::Whole { whole(played, &moments, width as f32 / height as f32) } else { near(played, &moments, view) };
        Self { fps: FPS, shots: soften(&shots) }
    }

    pub fn at(&self, second: f32) -> Shot {
        let frame = (second * self.fps).clamp(0.0, (self.shots.len() - 1) as f32);
        let (first, share) = (frame as usize, frame.fract());
        let (a, b) = (self.shots[first], self.shots[(first + 1).min(self.shots.len() - 1)]);
        if b.cut {
            return a;
        }
        Shot { at: a.at.lerp(b.at, share), way: a.way.lerp(b.way, share).normalize_or(a.way), wide: a.wide + (b.wide - a.wide) * share, ..a }
    }

    /// The seconds at which it cuts.
    pub fn cuts(&self) -> impl Iterator<Item = f32> {
        self.shots.iter().enumerate().filter(|it| it.1.cut).map(|it| it.0 as f32 / self.fps)
    }
}

/// The mean of what comes before and after, with what is near counting most. Nothing flows over a cut.
fn soften(shots: &[Shot]) -> Vec<Shot> {
    let reach = (SOFT * 3.0 * FPS) as usize;
    let mut out = Vec::with_capacity(shots.len());
    let mut first = 0;
    while first < shots.len() {
        let last = (first + 1..shots.len()).find(|it| shots[*it].cut).unwrap_or(shots.len()) - 1;
        for frame in first..=last {
            let (mut at, mut way, mut wide, mut sum) = (Vec3::ZERO, Vec3::ZERO, 0.0, 0.0);
            for off in 0..=2 * reach {
                let it = shots[(frame + off).saturating_sub(reach).clamp(first, last)];
                let share = (-0.5 * ((off as f32 - reach as f32) / FPS / SOFT).powi(2)).exp();
                (at, way, wide, sum) = (at + it.at * share, way + it.way * share, wide + it.wide * share, sum + share);
            }
            let here = shots[frame];
            out.push(Shot { at: at / sum, way: way.normalize_or(here.way), wide: wide / sum, ..here });
        }
        first = last + 1;
    }
    out
}

/// Which way she faces, on the ground.
fn faces(played: &Played, moment: &Moment, who: usize) -> Vec3 {
    let human = &played.people[who].human;
    (human.turned(&moment.people[who], human.pelvis) * AHEAD).with_z(0.0).normalize_or(AHEAD)
}

fn whole(played: &Played, moments: &[Moment], aspect: f32) -> Vec<Shot> {
    let first = &moments[0];
    let hips = |moment: &Moment, who: usize| played.people[who].human.hips(&moment.people[who]);
    let mean = (0..played.people.len()).map(|who| faces(played, first, who)).sum::<Vec3>();
    let mut ways: Vec<Vec3> = if played.people.len() > 1 {
        // Square to the line between them, on the side to which they face.
        let line = (hips(first, 1) - hips(first, 0)).with_z(0.0).normalize_or(Vec3::X);
        let side = line.cross(Vec3::Z);
        let side = side * if side.dot(mean) < 0.0 { -1.0 } else { 1.0 };
        vec![side, -side]
    } else {
        [0.75, -0.75, 1.5, -1.5, 2.3, -2.3].map(|turn| Quat::from_rotation_z(turn) * mean).to_vec()
    };
    ways.iter_mut().for_each(|way| *way = (way.with_z(0.0).normalize_or(AHEAD) + Vec3::Z * 0.10).normalize());
    // Somebody goes behind a door as well, so the first way from which one sees nearly the most of everybody.
    let some: Vec<(&Moment, Vec<(Hull, Place)>)> = moments.iter().step_by(10).map(|moment| (moment, large(played, moment))).collect();
    let seen = |way: Vec3| {
        let spots = some.iter().flat_map(|(moment, things)| {
            let bones = |who: usize| {
                let (human, posed) = (&played.people[who].human, &moment.people[who]);
                [human.head(), human.chest(), human.arm[LEFT].end, human.arm[RIGHT].end, human.leg[LEFT].middle, human.leg[RIGHT].middle]
                    .map(|bone| posed.bone(bone).at)
            };
            (0..played.people.len()).flat_map(bones).map(move |at| free(Pill::new(at, at + way * 6.0, 0.02), &[], things))
        });
        spots.filter(|it| *it).count()
    };
    let most = ways.iter().map(|way| seen(*way)).max().unwrap_or(0);
    let way = ways.iter().copied().find(|way| seen(*way) as f32 >= most as f32 * 0.95).unwrap_or(ways[0]);
    let across = Vec3::Z.cross(way).normalize_or(Vec3::X);
    moments
        .iter()
        .map(|moment| {
            let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            for posed in &moment.people {
                for bone in posed.bones().iter().skip(1) {
                    (low, high) = (low.min(bone.at), high.max(bone.at));
                }
            }
            (low, high) = ((low - 0.08).with_z(low.z.min(0.0) - 0.04), high + Vec3::new(0.08, 0.08, 0.24));
            let size = high - low;
            let wide = (size.dot(across.abs()) + 0.2).max(size.z * aspect * 1.04);
            Shot { at: (low + high) * 0.5, way, wide, near: false, cut: false }
        })
        .collect()
}

/// What the camera looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    /// By its number in [`holds`].
    Grasp(usize),
    /// A thing by itself.
    Thing(usize),
    /// The foot of somebody that is nearest to a thing.
    Foot(usize, usize),
}

/// The middle of the knuckles of the hand that has a hold.
fn knuckles(played: &Played, moment: &Moment, grasp: usize) -> Vec3 {
    let it = holds(played)[grasp];
    let hand = HandShape::of(&played.people[it.who].human, &moment.people[it.who], it.side);
    hand.palm().iter().take(4).map(|it| it.to).sum::<Vec3>() / 4.0
}

/// The place that is held.
fn held(played: &Played, moment: &Moment, grasp: usize) -> Vec3 {
    match holds(played)[grasp].on {
        On::Thing(at) => {
            let it = &played.grasps[at];
            moment.props[it.prop].site(played.props.sheet(it.prop), it.anchor).place.at
        }
        On::Somebody(at) => {
            let it = &played.clasps[at];
            it.spot.site(&played.people[it.whose].human, &moment.people[it.whose]).at
        }
    }
}

/// The second at which the hand of a hold has gone after it let go. Whoever drops something is less worth a look than what falls.
fn gone(played: &Played, moments: &[Moment], grasp: usize) -> f32 {
    let it = holds(played)[grasp];
    if let On::Thing(at) = it.on {
        let prop = played.grasps[at].prop;
        if played.props.track(prop).parent(it.until + 0.02) == Parent::World && speed(played, prop, it.until + 0.1) > 0.3 {
            return it.until + 0.1;
        }
    }
    let after = moments.iter().filter(|moment| moment.second > it.until && moment.second < it.until + LATE);
    let far = |moment: &&Moment| knuckles(played, moment, grasp).distance(held(played, moment, grasp)) > GONE;
    after.into_iter().find(far).map_or(it.until + LATE, |moment| moment.second)
}

/// How fast something moves by itself, in metres a second.
fn speed(played: &Played, prop: usize, second: f32) -> f32 {
    let track = played.props.track(prop);
    if track.parent(second) != Parent::World {
        return 0.0;
    }
    track.local(second + 0.02).at.distance(track.local((second - 0.02).max(0.0)).at) / 0.04
}

/// What to look at in every frame: the hold that began last or is about to begin, until its hand has gone, and else what moves by itself.
fn focuses(played: &Played, moments: &[Moment], view: View) -> Vec<Focus> {
    let holds = holds(played);
    if let View::Grasp(only) = view
        && only < holds.len()
    {
        return vec![Focus::Grasp(only); moments.len()];
    }
    let gone: Vec<f32> = (0..holds.len()).map(|it| gone(played, moments, it)).collect();
    let steps = steps(played, moments);
    let mut last: Option<Focus> = None;
    // Where hands go to somebody nobody looks at a foot meanwhile.
    let quiet = |played: &Played, moment: &Moment| {
        let far = |it: &usize| (holds[*it].from - moment.second).max(moment.second - holds[*it].until).max(0.0);
        let near = (played.grasps.len()..holds.len()).min_by(|a, b| far(a).total_cmp(&far(b)));
        near.map_or_else(|| foot(played, moment), Focus::Grasp)
    };
    moments
        .iter()
        .enumerate()
        .map(|(frame, moment)| {
            let now = moment.second;
            let grasp = (0..holds.len())
                .filter(|it| holds[*it].from - EARLY <= now && now <= gone[*it])
                .max_by(|a, b| holds[*a].from.total_cmp(&holds[*b].from).then(b.cmp(a)));
            let loose = (0..played.props.len()).map(|it| (it, speed(played, it, now))).filter(|it| it.1 > 0.05).max_by(|a, b| a.1.total_cmp(&b.1));
            let focus = match (grasp, loose) {
                (Some(grasp), _) => Focus::Grasp(grasp),
                (None, Some((prop, _))) => Focus::Thing(prop),
                (None, None) if steps[frame].is_some() && played.clasps.is_empty() => steps[frame].unwrap_or_else(|| quiet(played, moment)),
                // Something that lies now, or a hand that is not back yet, stays in the picture.
                (None, None) => last.filter(|it| !matches!(it, Focus::Grasp(_))).unwrap_or_else(|| quiet(played, moment)),
            };
            last = Some(focus);
            focus
        })
        .collect()
}

/// The foot that goes to a thing or moves on it, in every frame in which one does, from a little before.
fn steps(played: &Played, moments: &[Moment]) -> Vec<Option<Focus>> {
    let ball = |frame: usize, who: usize, side: usize| moments[frame].people[who].bone(played.people[who].human.ball[side]).at;
    // How near the sole comes to the nearest thing, seen from above.
    let near = |frame: usize, at: Vec3| {
        let reaches = |(prop, pose): (usize, &heaven_anim::prop::PropPose)| {
            let local = pose.place.turn.conjugate() * (at - pose.place.at);
            let solids = played.props.sheet(prop).solids().iter();
            solids.map(|(it, _)| ((local - it.at).abs() - it.hull.half()).max(Vec3::ZERO).length()).fold(f32::MAX, f32::min)
        };
        moments[frame].props.iter().enumerate().map(reaches).fold(f32::MAX, f32::min)
    };
    let mut out = vec![None; moments.len()];
    for who in 0..played.people.len() {
        for side in [LEFT, RIGHT] {
            for frame in 1..moments.len() {
                let speed = ball(frame, who, side).distance(ball(frame - 1, who, side)) * FPS;
                if speed > 0.08 && near(frame, ball(frame, who, side)) < 0.12 {
                    let early = (EARLY * FPS) as usize;
                    out[frame.saturating_sub(early)..=frame].iter_mut().for_each(|it| *it = it.or(Some(Focus::Foot(who, side))));
                }
            }
        }
    }
    out
}

fn foot(played: &Played, moment: &Moment) -> Focus {
    let feet = (0..played.people.len()).flat_map(|who| [LEFT, RIGHT].map(|side| (who, side)));
    let far = |(who, side): &(usize, usize)| {
        let at = moment.people[*who].bone(played.people[*who].human.ball[*side]).at;
        moment.props.iter().map(|it| it.place.at.distance(at)).fold(f32::MAX, f32::min)
    };
    let (who, side) = feet.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or_default();
    Focus::Foot(who, side)
}

/// How far a thing reaches from its own zero, in metres.
fn reach(prop: &Prop) -> f32 {
    let solids = prop.solids().iter().map(|(it, _)| it.at.length() + it.hull.half().length());
    solids.chain(prop.pieces().iter().map(|it| it.middle.length() + it.hull.half().length())).fold(0.0, f32::max)
}

/// Where something happens, whatever else is in the picture with it.
fn place(played: &Played, moment: &Moment, focus: Focus) -> Vec3 {
    match focus {
        Focus::Grasp(grasp) => held(played, moment, grasp),
        Focus::Thing(prop) => moment.props[prop].place.at,
        Focus::Foot(who, side) => moment.people[who].bone(played.people[who].human.ball[side]).at,
    }
}

/// The middle of the picture and how much there is around it.
fn frames(played: &Played, moment: &Moment, focus: Focus) -> (Vec3, f32) {
    match focus {
        Focus::Grasp(grasp) => {
            let (site, hand) = (held(played, moment, grasp), knuckles(played, moment, grasp));
            // A hand that is still on its way, or goes, is in the picture with what it goes to.
            let away = smooth((site.distance(hand) - 0.11) / 0.16);
            // Until she has it, whoever holds it out to her is in the picture as well.
            let all = holds(played);
            let still = smooth((all[grasp].from + 0.3 - moment.second) / 0.6);
            let others = (0..all.len()).filter(|it| *it != grasp && all[*it].is_on(moment.second));
            let other =
                others.map(|it| held(played, moment, it)).filter(|it| it.distance(site) < GLIDES).min_by(|a, b| a.distance(site).total_cmp(&b.distance(site)));
            // One that is far away does not matter, and comes in slowly.
            let still_other = still * other.map_or(0.0, |it| smooth((GLIDES - it.distance(site)) / 0.12));
            // Of a hand that is very far only the way there is in the picture.
            let hand = site + (hand - site).clamp_length_max(REACHES);
            let near = site.lerp(hand, 0.36);
            let shown = away.max(still);
            let all = [near, near.lerp(site, shown), near.lerp(hand, shown), near.lerp(other.unwrap_or(near), still_other)];
            let (low, high) = all.iter().fold((near, near), |(low, high), it| (low.min(*it), high.max(*it)));
            let middle = (low + high) * 0.5;
            let far = all.iter().map(|it| it.distance(middle)).fold(0.0, f32::max);
            // A picture is three quarters as high as it is wide.
            (middle, (far * 2.0 / 0.75 + 0.09).clamp(CLOSE, WIDE))
        }
        Focus::Thing(prop) => (moment.props[prop].place.at, (reach(played.props.sheet(prop)) * 1.7).clamp(CLOSE, 1.6)),
        Focus::Foot(who, side) => (moment.people[who].bone(played.people[who].human.ball[side]).at + Vec3::Z * 0.06, 0.5),
    }
}

/// Half of how long a part of a thing is, in metres, before one cannot look past it. A door is, and a box in a hand is not.
const LARGE: f32 = 0.15;

/// The parts of things that are so large that somebody disappears behind them.
fn large(played: &Played, moment: &Moment) -> Vec<(Hull, Place)> {
    let mut out = Vec::new();
    for (prop, pose) in moment.props.iter().enumerate() {
        let sheet = played.props.sheet(prop);
        for (solid, part) in sheet.solids().iter().filter(|it| it.0.hull.half().max_element() > LARGE) {
            out.push((solid.hull.clone(), Place::new(solid.at, solid.turn).within(&pose.part(sheet, *part))));
        }
    }
    out
}

fn free(ray: Pill, pills: &[Pill], things: &[(Hull, Place)]) -> bool {
    pills.iter().all(|it| clear::pills(&ray, it) > 0.0) && things.iter().all(|(hull, place)| clear::between(&ray, hull, place).meters > 0.0)
}

/// Everything that may stand in the way at one moment, with what belongs to the hold itself first.
struct Before {
    hand: Vec<Pill>,
    others: Vec<Pill>,
    things: Vec<(Hull, Place)>,
    /// What one wants to see.
    spots: Vec<(Vec3, Option<Vec3>)>,
    at: Vec3,
    wide: f32,
    faces: Vec3,
}

impl Before {
    fn of(played: &Played, moment: &Moment, focus: Focus) -> Self {
        let own = match focus {
            Focus::Grasp(it) => Some(holds(played)[it]).map(|it| (it.who, it.side)),
            _ => None,
        };
        let (mut hand, mut others) = (Vec::new(), Vec::new());
        for (who, person) in played.people.iter().enumerate() {
            for (part, pill) in BodyShape::of(&person.human, &moment.people[who], person.marks).pills() {
                match (*part, own) {
                    (BodyPart::Forearm(side), Some(own)) if own == (who, side) => hand.push(*pill),
                    // A foot is in its own picture.
                    (BodyPart::Foot(side) | BodyPart::Shin(side), None) if focus == Focus::Foot(who, side) => hand.push(*pill),
                    (BodyPart::Head | BodyPart::Neck, _) => others.push(*pill),
                    // Clothes are wider than she is.
                    _ => others.push(Pill { radius: pill.radius + 0.02, ..*pill }),
                }
            }
            for side in [LEFT, RIGHT] {
                let shape = HandShape::of(&person.human, &moment.people[who], side);
                let pills = shape.palm().iter().chain(Finger::ALL.into_iter().flat_map(|it| shape.finger(it)));
                if own == Some((who, side)) { hand.extend(pills) } else { others.extend(pills) }
            }
        }
        let (at, wide) = frames(played, moment, focus);
        let (mut spots, mut who) = (vec![(at, None)], 0);
        if let Focus::Grasp(grasp) = focus {
            let it = holds(played)[grasp];
            who = it.who;
            let wide = match it.on {
                On::Thing(at) => moment.props[played.grasps[at].prop].site(played.props.sheet(played.grasps[at].prop), played.grasps[at].anchor).wide,
                // The hand lies on that place, so one looks past its edge.
                On::Somebody(_) => 0.08,
            };
            spots = vec![(held(played, moment, grasp), Some(Vec3::splat(wide * 0.5 + 0.002)))];
            spots.extend(it.grip.fingers().iter().map(|finger| {
                let pad = grasp::pad(&played.people[it.who].human, &moment.people[it.who], it.side, finger);
                (pad.at - pad.out * 0.002, Some(pad.out * (pad.deep + 0.001)))
            }));
        }
        let faces = if played.people.is_empty() { AHEAD } else { faces(played, moment, who) };
        Self { hand, others, things: large(played, moment), spots, at, wide, faces }
    }

    /// How little one sees from there, from 0 to about 1.
    fn hidden(&self, way: Vec3) -> f32 {
        let far = lens(self.wide);
        let eye = self.at + way * far;
        // Beside a pad, where the finger ends and the thing begins, and on the near side of the thing.
        let seen = |(index, (at, off)): (usize, &(Vec3, Option<Vec3>))| {
            let from = match off {
                None => return free(Pill::new(*at + way * 0.03, eye, 0.001), &self.others, &self.things),
                Some(off) if index == 0 => *at + way * off.x,
                Some(off) => {
                    let out = off.normalize_or(way);
                    *at + (way - out * way.dot(out)).normalize_or(way) * off.length()
                }
            };
            let ray = Pill::new(from, eye, 0.0005);
            free(ray, &self.hand, &[]) && free(ray, &self.others, &self.things)
        };
        let seen = self.spots.iter().enumerate().filter(|it| seen(*it)).count() as f32 / self.spots.len() as f32;
        // How much of the rest of the picture somebody else stands in, between the lens and the hand.
        let across = way.cross(Vec3::Z).normalize_or(Vec3::X);
        let up = across.cross(way);
        let grid = (0..12).map(|it| ((it % 4) as f32 - 1.5, (it / 4) as f32 - 1.0));
        let blocked = grid.filter(|(x, y)| {
            let to = self.at + (across * *x / 4.0 + up * *y / 4.0) * self.wide + way * 0.10;
            !free(Pill::new(to, eye, 0.002), &self.others, &self.things)
        });
        // From the front and a little above is how one looks at somebody.
        let odd = 0.05 * (1.0 - way.dot(self.faces)) + 0.12 * (way.z - 0.3).abs();
        0.65 * (1.0 - seen) + 0.6 * blocked.count() as f32 / 12.0 + odd
    }
}

fn near(played: &Played, moments: &[Moment], view: View) -> Vec<Shot> {
    let focuses = focuses(played, moments, view);
    let mut shots: Vec<Shot> = moments
        .iter()
        .zip(&focuses)
        .map(|(moment, focus)| {
            let (at, wide) = frames(played, moment, *focus);
            Shot { at, way: AHEAD, wide, near: true, cut: false }
        })
        .collect();
    for frame in 1..shots.len() {
        let [now, last] = [focuses[frame], focuses[frame - 1]];
        shots[frame].cut = now != last && place(played, &moments[frame], now).distance(place(played, &moments[frame], last)) > GLIDES;
    }
    // What is in the way in each step. A step never lies over a cut.
    let mut steps: Vec<usize> = vec![0];
    for frame in 1..shots.len() {
        if shots[frame].cut || frame - steps[steps.len() - 1] >= STEP {
            steps.push(frame);
        }
    }
    let before: Vec<Before> = steps
        .iter()
        .enumerate()
        .map(|(index, first)| {
            let middle = (first + steps.get(index + 1).copied().unwrap_or(moments.len()) - 1) / 2;
            Before::of(played, &moments[middle], focuses[middle])
        })
        .collect();
    let ways: Vec<Vec3> = ways().collect();
    let hidden: Vec<Vec<f32>> = before.iter().map(|it| ways.iter().map(|way| it.hidden(*way)).collect()).collect();
    let fresh: Vec<bool> = steps.iter().map(|it| shots[*it].cut).collect();
    let front = path(&hidden, &ways, &fresh);
    let taken = if view == View::Side {
        let square = |way: Vec3, front: Vec3| if way.dot(front).abs() < 0.40 && way.z < 0.75 { 0.0 } else { 4.0 };
        let side: Vec<Vec<f32>> =
            hidden.iter().zip(&front).map(|(row, front)| row.iter().zip(&ways).map(|(it, way)| it + square(*way, ways[*front])).collect()).collect();
        path(&side, &ways, &fresh)
    } else {
        front
    };
    for (index, first) in steps.iter().enumerate() {
        let until = steps.get(index + 1).copied().unwrap_or(shots.len());
        shots[*first..until].iter_mut().for_each(|it| it.way = ways[taken[index]]);
        if index > 0 && ways[taken[index]].angle_between(ways[taken[index - 1]]) > TURNS {
            shots[*first].cut = true;
        }
    }
    shots
}

/// The way for each step that hides least over the whole scene, when it also costs something to change it. After a cut it is free.
fn path(hidden: &[Vec<f32>], ways: &[Vec3], fresh: &[bool]) -> Vec<usize> {
    let least = |row: &[f32]| (0..row.len()).min_by(|a, b| row[*a].total_cmp(&row[*b])).unwrap_or(0);
    let mut sums: Vec<f32> = hidden[0].clone();
    let mut from: Vec<Vec<usize>> = Vec::new();
    for (row, fresh) in hidden.iter().zip(fresh).skip(1) {
        let mut came = Vec::with_capacity(ways.len());
        let mut next = Vec::with_capacity(ways.len());
        for (way, own) in ways.iter().zip(row) {
            let cost = |other: usize| {
                let turned = ways[other].angle_between(*way);
                sums[other] + if *fresh || turned < 1e-3 { 0.0 } else { COSTS[usize::from(turned > TURNS)] }
            };
            let best = (0..ways.len()).min_by(|a, b| cost(*a).total_cmp(&cost(*b))).unwrap_or(0);
            next.push(cost(best) + own);
            came.push(best);
        }
        sums = next;
        from.push(came);
    }
    let mut out = vec![least(&sums)];
    for came in from.iter().rev() {
        out.push(came[out[out.len() - 1]]);
    }
    out.reverse();
    out
}

/// All around, from a little below to well above.
fn ways() -> impl Iterator<Item = Vec3> {
    [-0.15f32, 0.15, 0.45, 0.80]
        .into_iter()
        .flat_map(|up| (0..20).map(move |step| Quat::from_rotation_z(step as f32 * 0.314_159) * Vec3::Y * up.cos() + Vec3::Z * up.sin()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::Case;

    /// Whether one of these holds is in the picture, with nothing of anybody before the place that is held.
    fn shows(played: &Played, shot: &Shot, second: f32, grasps: &[usize], size: [u32; 2]) -> Option<bool> {
        let moment = played.at(second);
        let inside =
            |grasp: &&usize| shot.see(held(played, &moment, **grasp), size).is_some_and(|[x, y]| (0.05..0.95).contains(&x) && (0.05..0.95).contains(&y));
        let eye = shot.at + shot.way * shot.far();
        let open = |grasp: &usize| {
            // From the near side of the thing, since its middle may lie in something large.
            let from = held(played, &moment, *grasp) + shot.way * 0.02;
            let before = Before::of(played, &moment, Focus::Grasp(*grasp));
            free(Pill::new(from, eye, 0.0005), &before.others, &before.things)
        };
        let all: Vec<&usize> = grasps.iter().filter(inside).collect();
        (!all.is_empty()).then(|| all.into_iter().any(open))
    }

    /// A hand that lets go still belongs to its hold until it has gone, and the camera already looks at what somebody is about to take.
    fn now(played: &Played, view: View, second: f32) -> Vec<usize> {
        let frames = (played.seconds * FPS) as usize;
        let moments: Vec<Moment> = (0..=frames).map(|it| played.at(it as f32 / FPS)).collect();
        (0..played.grasps.len())
            .filter(|it| played.grasps[*it].from - EARLY <= second && second <= gone(played, &moments, *it) + 1e-3)
            .filter(|it| !matches!(view, View::Grasp(only) if only != *it))
            .collect()
    }

    #[test]
    fn the_camera_goes_along_smoothly_and_keeps_the_hold_in_the_picture() {
        let case = Case::open("pinch_from_box").unwrap();
        let size = [960, 720];
        for view in [View::Whole, View::Hands, View::Side, View::Grasp(0), View::Grasp(1)] {
            let way = Way::of(&case.played, view, size);
            let cuts: Vec<f32> = way.cuts().collect();
            let cut = |second: f32| cuts.iter().any(|it| (it - second).abs() < 0.5 / FPS);
            let mut eyes: Vec<Vec3> = Vec::new();
            let mut covered = Vec::new();
            for step in 0..=(case.played.seconds * FPS) as usize {
                let second = step as f32 / FPS;
                let shot = way.at(second);
                let holds = now(&case.played, view, second);
                if !holds.is_empty() {
                    let shown = shows(&case.played, &shot, second, &holds, size);
                    assert!(shown.is_some(), "{view:?} shows no hold at {second}");
                    if shown == Some(false) {
                        covered.push(second);
                    }
                }
                if cut(second) {
                    eyes.clear();
                }
                eyes.push(shot.at + shot.way * shot.far());
                if let [.., two, one, eye] = eyes[..] {
                    assert!(
                        (eye - 2.0 * one + two).length() < 0.012 * shot.far(),
                        "{view:?} jerks at {second}: {:.1} mm",
                        (eye - 2.0 * one + two).length() * 1000.0
                    );
                }
            }
            // A camera that stays at one hold does not move away for a hand that goes by. The others look at what happens.
            let brief = if matches!(view, View::Grasp(_)) { 0.5 } else { 0.0 };
            if view.is_near() {
                assert!(covered.len() as f32 / FPS <= brief, "somebody stands before the hold in {view:?} at {covered:?}");
            }
            // It never cuts to and fro.
            assert!(cuts.len() <= 3 && cuts.windows(2).all(|it| it[1] - it[0] > 0.8), "{view:?} cuts at {cuts:?}");
        }
    }

    #[test]
    fn no_camera_looks_at_the_back_of_a_door() {
        let case = Case::open("open_door").unwrap();
        let (played, size) = (&case.played, [960, 720]);
        for view in [View::Whole, View::Hands, View::Side] {
            let way = Way::of(played, view, size);
            let frames = (played.seconds * FPS) as usize;
            let seen = (0..=frames).filter(|frame| {
                let second = *frame as f32 / FPS;
                let (moment, shot) = (played.at(second), way.at(second));
                let human = &played.people[0].human;
                let what = if view == View::Whole { moment.people[0].bone(human.head()).at } else { shot.at + shot.way * 0.02 };
                free(Pill::new(what, shot.at + shot.way * shot.far(), 0.001), &[], &large(played, &moment))
            });
            let share = seen.count() as f32 / (frames + 1) as f32;
            assert!(share > 0.9, "{view:?} sees her for {share:.2} of the time");
        }
    }

    #[test]
    fn one_sees_the_foot_that_steps_into_something() {
        let case = Case::open("step_in").unwrap();
        let way = Way::of(&case.played, View::Hands, [960, 720]);
        for second in [1.5, 2.0, 2.4, 2.8] {
            let ball = case.played.at(second).people[0].bone(case.played.people[0].human.ball[RIGHT]).at;
            let [x, y] = way.at(second).see(ball, [960, 720]).unwrap();
            assert!((0.1..0.9).contains(&x) && (0.1..0.9).contains(&y), "at {second}: {x} {y}");
        }
    }

    #[test]
    fn one_sees_a_hand_come_and_go() {
        let case = Case::open("pinch_from_box").unwrap();
        let played = &case.played;
        let size = [960, 720];
        let grasp = &played.grasps[1];
        for view in [View::Hands, View::Side] {
            let way = Way::of(played, view, size);
            for second in [grasp.from - 0.5, grasp.from - 0.25, grasp.from, grasp.until, grasp.until + 0.15] {
                let (moment, shot) = (played.at(second), way.at(second));
                for (what, at) in [("the hand", knuckles(played, &moment, 1)), ("the thing", held(played, &moment, 1))] {
                    let [x, y] = shot.see(at, size).unwrap();
                    assert!((0.0..1.0).contains(&x) && (0.0..1.0).contains(&y), "{view:?} misses {what} at {second}: {x} {y}");
                }
            }
        }
    }

    #[test]
    fn a_way_changes_only_when_something_is_in_the_way_for_long() {
        let ways = [Vec3::X, Vec3::Y];
        let run = |rows: &[[f32; 2]]| path(&rows.iter().map(|it| it.to_vec()).collect::<Vec<_>>(), &ways, &vec![false; rows.len()]);
        assert_eq!(run(&[[0.0, 0.3], [0.0, 0.3], [1.0, 0.3], [0.0, 0.3]]), [0, 0, 0, 0]);
        assert_eq!(run(&[[0.0, 1.0], [0.0, 1.0], [0.0, 1.0], [1.0, 0.0], [1.0, 0.0], [1.0, 0.0]]), [0, 0, 0, 1, 1, 1]);
    }

    #[test]
    fn the_side_is_square_to_the_front() {
        let case = Case::open("pinch_from_box").unwrap();
        let [front, side] = [View::Hands, View::Side].map(|it| Way::of(&case.played, it, [960, 720]).at(0.7));
        assert!(front.way.dot(side.way).abs() < 0.45 && (front.at - side.at).length() < 1e-5);
        assert_eq!(front.wide, CLOSE);
    }
}
