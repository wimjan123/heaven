//! Somebody walks and we look through his eyes. His body goes after the camera, and what is down stays down.

use std::f32::consts::PI;

use super::*;
use crate::mannequin;

const DT: f32 = 1.0 / 60.0;
/// How high a game has the eyes of whoever stands and crouches.
const HIGH: [f32; 2] = [1.51, 1.02];
/// Radians from the middle of a wide picture to its lower edge, and to its side.
const EDGES: [f32; 2] = [0.476, 0.742];

/// What a player does for a while: metres a second to the left and ahead of where he looks, how fast he turns, and how far down he looks.
#[derive(Clone, Copy, Default)]
struct Leg {
    seconds: f32,
    goes: Vec2,
    turns: f32,
    down: f32,
    leans: bool,
    low: bool,
}

/// One picture of it.
struct Seen {
    to: Goes,
    posed: Posed,
    stands: [bool; 2],
    beat: Option<Beat>,
}

/// A game around him: he sets off and stops as a player does, and his eyes come softly over a tread.
struct Game {
    own: Own,
    at: Vec2,
    speed: Vec2,
    faces: f32,
    down: f32,
    high: Option<f32>,
    eyes: f32,
}

impl Game {
    fn new() -> Self {
        // Not where the world begins, because nobody plays there.
        let own = Own::new(Arc::new(Moves::plain(mannequin::human())));
        Self { own, at: Vec2::new(5.0, -3.0), speed: Vec2::ZERO, faces: 0.4, down: 0.0, high: None, eyes: HIGH[0] }
    }

    fn goes(&mut self, leg: Leg, ground: &dyn Fn(Vec2) -> f32) -> Goes {
        self.faces += leg.turns * DT;
        self.down += (leg.down - self.down) * (6.0 * DT);
        let wish = Vec2::from_angle(self.faces).rotate(Vec2::new(leg.goes.x, -leg.goes.y));
        self.speed += (wish - self.speed).clamp_length_max(6.2 * DT);
        self.at += self.speed * DT;
        let under = ground(self.at);
        let high = self.high.get_or_insert(under);
        *high += (under - *high) * (10.0 * DT);
        self.eyes += (HIGH[usize::from(leg.low)] - self.eyes) * (9.0 * DT);
        let bow = if leg.leans { smooth((self.down - 0.8) / 0.75) } else { 0.0 };
        let lean = Quat::from_rotation_z(self.faces) * AHEAD * Goes::LEAN - Vec3::Z * 0.06;
        Goes {
            feet: self.at.extend(under),
            speed: self.speed,
            faces: self.faces,
            eyes: self.at.extend(*high + self.eyes) + lean * bow,
            looks: Quat::from_rotation_z(self.faces) * Quat::from_rotation_x(self.down),
            low: leg.low,
            air: Air { high: under, ..Air::default() },
            rode: None,
        }
    }

    fn picture(&mut self, to: Goes, ground: &dyn Fn(Vec2) -> f32) -> Seen {
        self.own.step(&to, ground, 0.0, Some(DT));
        let mut pose = self.own.pose().expect("he is on his feet").clone();
        self.own.shows(Has::Feet, &mut pose, 0.0, Some(DT));
        Seen { to, posed: self.own.human().place(&pose), stands: self.own.stands(), beat: self.own.beat() }
    }

    fn walks(&mut self, legs: &[Leg], ground: &dyn Fn(Vec2) -> f32) -> Vec<Seen> {
        let mut out = Vec::new();
        for leg in legs {
            for _ in 0..(leg.seconds / DT).round() as usize {
                let to = self.goes(*leg, ground);
                out.push(self.picture(to, ground));
            }
        }
        out
    }
}

fn flat(_: Vec2) -> f32 {
    0.0
}

/// Treads of 17 by 29 cm, which begin a metre ahead of him.
fn stair(at: Vec2) -> f32 {
    let way = Vec2::from_angle(0.4).rotate(AHEAD.truncate());
    (((at - Vec2::new(5.0, -3.0)).dot(way) - 1.0) / 0.29).ceil().clamp(0.0, 10.0) * 0.17
}

fn cellar(at: Vec2) -> f32 {
    -stair(at)
}

const STANDS: Leg = Leg { seconds: 1.2, goes: Vec2::ZERO, turns: 0.0, down: 0.0, leans: false, low: false };

fn goes(left: f32, ahead: f32) -> Leg {
    Leg { seconds: 3.0, goes: Vec2::new(left, ahead), ..STANDS }
}

type Ground = fn(Vec2) -> f32;

/// Everything that somebody does on his feet.
fn courses() -> Vec<(&'static str, Vec<Leg>, Ground)> {
    let one = |leg: Leg| vec![STANDS, leg, STANDS];
    let bent = |speed| {
        let still = Leg { down: 1.55, leans: true, ..STANDS };
        vec![still, Leg { goes: Vec2::new(0.0, speed), seconds: 3.0, ..still }, still]
    };
    vec![
        ("bent forward", bent(1.4), flat),
        ("running", bent(3.0), flat),
        ("up a stair", bent(1.4), stair),
        ("down a stair", bent(1.4), cellar),
        ("ahead", one(goes(0.0, 1.4)), flat),
        ("looking down", one(Leg { down: 1.5, ..goes(0.0, 1.4) }), flat),
        ("looking up", one(Leg { down: -1.5, ..goes(0.0, 1.4) }), flat),
        ("running", one(Leg { down: 1.5, ..goes(0.0, 3.0) }), flat),
        ("back", one(goes(0.0, -1.4)), flat),
        ("aside", one(goes(1.4, 0.0)), flat),
        ("aslant", one(goes(-1.0, 1.0)), flat),
        ("around", one(Leg { turns: 2.0, ..goes(0.0, 0.0) }), flat),
        ("in a curve", one(Leg { turns: 1.2, ..goes(0.0, 1.4) }), flat),
        ("crouching", vec![STANDS, Leg { low: true, ..STANDS }, Leg { low: true, ..goes(0.0, 0.9) }, STANDS], flat),
        ("up a stair", one(goes(0.0, 1.4)), stair),
        ("down a stair", one(goes(0.0, 1.4)), cellar),
    ]
}

/// Between his eyes, as his head has them.
fn eyes(human: &Human, posed: &Posed) -> Vec3 {
    posed.bone(human.head()).at + human.turned(posed, human.head()) * EYES
}

#[test]
fn a_foot_that_stands_stays_there_and_above_the_ground() {
    for (name, legs, ground) in courses() {
        let mut game = Game::new();
        let all = game.walks(&legs, &ground);
        let human = game.own.human();
        let mut steps = 0;
        for (index, pair) in all.windows(2).enumerate() {
            for side in [LEFT, RIGHT] {
                if !pair[1].stands[side] {
                    continue;
                }
                let [was, now] = [&pair[0], &pair[1]].map(|it| human.sole(&it.posed, side));
                for at in now {
                    assert!(at.z > ground(at.truncate()) - 0.006, "{name} {index}: foot {side} is {} under {}", at.z, ground(at.truncate()));
                }
                if !pair[0].stands[side] {
                    steps += 1;
                    continue;
                }
                // It rolls over its heel or the joint of its toes, and that one does not move. In one picture it goes from the first to the other.
                let [before, after] = [&pair[0], &pair[1]].map(|it| it.posed.bone(human.ball[side]).at);
                let slid = was[0].distance(now[0]).min(was[1].distance(now[1])).min(before.distance(after));
                assert!(slid < if ["running", "down a stair"].contains(&name) { 0.014 } else { 0.01 }, "{name} {index}: foot {side} slides {slid} m");
            }
        }
        assert!(steps >= 4, "{name}: he took {steps} steps");
    }
}

#[test]
fn his_body_stays_below_the_camera_without_a_jump() {
    for (name, legs, ground) in courses() {
        let mut game = Game::new();
        let all = game.walks(&legs, &ground);
        let human = game.own.human();
        for (index, it) in all.iter().enumerate() {
            let off = eyes(human, &it.posed) - it.to.eyes;
            assert!(off.truncate().length() < 1e-3, "{name} {index}: his head is {off} beside the camera");
            for bone in 0..human.skeleton.len() as u16 {
                assert!(it.posed.bone(bone).at.is_finite() && it.posed.bone(bone).turn.is_normalized(), "{name} {index}");
            }
        }
        let trunk: Vec<u16> = [human.pelvis].iter().chain(&human.spine).chain(&human.clavicle).copied().collect();
        for (index, pair) in all.windows(2).enumerate() {
            for bone in &trunk {
                let [was, now] = [&pair[0], &pair[1]].map(|it| it.posed.bone(*bone).at - it.to.eyes);
                assert!(was.distance(now) < 0.04, "{name} {index}: {} jumps {} m", human.skeleton.names()[usize::from(*bone)], was.distance(now));
                let turn = pair[0].posed.bone(*bone).turn.angle_between(pair[1].posed.bone(*bone).turn);
                assert!(turn < 0.12, "{name} {index}: {} turns {turn} at once", human.skeleton.names()[usize::from(*bone)]);
            }
        }
    }
}

#[test]
fn whoever_looks_down_sees_his_feet_and_never_his_neck() {
    let mut game = Game::new();
    let all = game.walks(&[STANDS, Leg { down: 1.55, ..goes(0.0, 1.4) }, Leg { down: 1.55, ..STANDS }], &flat);
    let human = game.own.human().clone();
    // Where a point is in the picture: radians down from its middle and to a side.
    let seen = |it: &Seen, at: Vec3| {
        let own = it.to.looks.conjugate() * (at - it.to.eyes);
        ((-own.z).atan2(-own.y), own.x.atan2(-own.y))
    };
    let mut feet = [0; 2];
    for (index, it) in all.iter().enumerate() {
        // Its skin is five centimetres ahead of the bone.
        let throat = human.turned(&it.posed, human.chest()) * AHEAD * 0.05;
        for bone in human.neck.split_last().unwrap().1 {
            let (down, _) = seen(it, it.posed.bone(*bone).at + throat);
            assert!(down.abs() > EDGES[0], "{index}: {} is in the picture", human.skeleton.names()[usize::from(*bone)]);
        }
        // And nothing of his trunk comes so near that he looks into it.
        let near = human.spine.iter().map(|bone| it.posed.bone(*bone).at.distance(it.to.eyes)).fold(f32::INFINITY, f32::min);
        assert!(near > 0.16, "{index}: his chest is {near} m before his eyes");
        for side in [LEFT, RIGHT] {
            let (down, aside) = seen(it, it.posed.bone(human.ball[side]).at);
            feet[side] += usize::from(down.abs() < EDGES[0] && aside.abs() < EDGES[1]);
        }
    }
    assert!(feet.iter().all(|it| *it > all.len() / 3), "{feet:?} of {}", all.len());
}

#[test]
fn a_look_moves_no_foot() {
    let walk = |down: f32| {
        let mut game = Game::new();
        let all = game.walks(&[STANDS, Leg { down, ..goes(0.0, 1.4) }], &flat);
        let human = game.own.human();
        all.iter().map(|it| [LEFT, RIGHT].map(|side| if it.stands[side] { human.sole(&it.posed, side)[1] } else { Vec3::ZERO })).collect::<Vec<_>>()
    };
    for (index, (ahead, down)) in walk(0.0).iter().zip(walk(1.5)).enumerate() {
        for side in [LEFT, RIGHT] {
            assert!(ahead[side].distance(down[side]) < 0.002, "{index}: foot {side} is at {} and at {}", ahead[side], down[side]);
        }
    }
}

#[test]
fn his_weight_goes_over_the_foot_that_stands() {
    let mut game = Game::new();
    let all = game.walks(&[STANDS, Leg { seconds: 6.0, ..goes(0.0, 1.4) }], &flat);
    let human = game.own.human();
    let left = Quat::from_rotation_z(0.4) * Vec3::X;
    let (mut over, mut count) = ([0.0; 2], [0.0f32; 2]);
    // His hips against his eyes, while only that foot carries him.
    for it in &all[150..] {
        let side = match it.stands {
            [true, false] => LEFT,
            [false, true] => RIGHT,
            _ => continue,
        };
        over[side] += (human.hips(&it.posed) - it.to.eyes).dot(left);
        count[side] += 1.0;
    }
    let [l, r] = [LEFT, RIGHT].map(|side| over[side] / count[side]);
    assert!(count.iter().all(|it| *it > 40.0) && l - r > 0.01, "{l} on his left foot and {r} on his right one");
}

#[test]
fn a_step_counts_when_that_foot_comes_down() {
    let mut game = Game::new();
    let all = game.walks(&[STANDS, Leg { seconds: 5.0, ..goes(0.0, 1.4) }, STANDS], &flat);
    assert!(all[0].beat.is_none() && all.last().unwrap().beat.is_none(), "whoever stands takes no steps");
    assert_eq!(all.iter().filter(|it| it.beat.is_some_and(|it| it.begins)).count(), 1);
    let mut landed = 0;
    for pair in all[80..350].windows(2) {
        for side in [LEFT, RIGHT] {
            if !pair[0].stands[side] && pair[1].stands[side] {
                let beat = pair[1].beat.unwrap();
                let off = (beat.phase - 0.5 * side as f32 + 0.5).rem_euclid(1.0) - 0.5;
                assert!(off.abs() < 0.12 && (0.6..1.4).contains(&beat.rate), "foot {side} lands at {beat:?}");
                landed += 1;
            }
        }
    }
    assert!(landed >= 7, "{landed}");
}

#[test]
fn whoever_crouches_bends_his_knees_and_his_back() {
    let mut game = Game::new();
    let all = game.walks(&[STANDS, Leg { low: true, seconds: 2.0, ..STANDS }], &flat);
    let human = game.own.human();
    let ahead = Quat::from_rotation_z(0.4) * AHEAD;
    let [up, low] = [&all[60], all.last().unwrap()];
    let bend = |it: &Seen, side: usize| human.leg[side].bend(&it.posed);
    let lean = |it: &Seen| (it.posed.bone(human.chest()).at - it.posed.bone(human.pelvis).at).normalize().dot(ahead);
    assert!(human.hips(&up.posed).z - human.hips(&low.posed).z > 0.25);
    for side in [LEFT, RIGHT] {
        assert!(bend(low, side) > bend(up, side) + 40.0, "{} and {}", bend(low, side), bend(up, side));
        let [hip, knee, ankle] = human.leg[side].joints(&low.posed);
        assert!((knee - (hip + ankle) / 2.0).dot(ahead) > 0.15, "a knee goes ahead");
    }
    assert!(lean(low) > lean(up) + 0.25 && (eyes(human, &low.posed).z - HIGH[1]).abs() < 0.02);
}

#[test]
fn a_sudden_look_up_does_not_straighten_the_back_in_one_picture() {
    let mut game = Game::new();
    let down = Leg { down: 1.55, leans: true, ..STANDS };
    let before = game.walks(&[down], &flat).pop().unwrap();
    let after = game.picture(Goes { looks: Quat::from_rotation_z(before.to.faces), ..before.to }, &flat);
    let human = game.own.human();
    let tilt = |it: &Seen| human.turned(&it.posed, human.chest()) * AHEAD;
    assert!(tilt(&before).z < -0.3);
    assert!(tilt(&before).angle_between(tilt(&after)) < 0.1);
}

#[test]
fn a_flick_of_the_mouse_never_leaves_his_body_behind() {
    let mut game = Game::new();
    let mut all = game.walks(&[STANDS], &flat);
    all.extend(game.walks(&[Leg { seconds: 0.2, turns: PI / 0.2, ..STANDS }, STANDS], &flat));
    let human = game.own.human();
    let off = |it: &Seen, bone: u16| around(heading(human.turned(&it.posed, bone) * AHEAD) - it.to.faces).abs();
    assert!(all.iter().all(|it| off(it, human.chest()) < LAGS + 0.35), "{}", all.iter().map(|it| off(it, human.chest())).fold(0.0, f32::max));
    assert!(off(all.last().unwrap(), human.pelvis) < 0.5, "and in the end he stands that way");
}

#[test]
fn in_the_air_his_legs_come_along_and_find_the_ground_again() {
    let mut game = Game::new();
    game.walks(&[STANDS, Leg { seconds: 1.0, ..goes(0.0, 1.4) }], &flat);
    // Half a metre up, as a game has it that knows when he lands.
    let (springs, falls) = ((2.0f32 * 9.8 * 0.5).sqrt(), 9.8);
    let long = 2.0 * springs / falls;
    let mut all = Vec::new();
    for frame in 0..60 {
        let since = frame as f32 * DT;
        let mut to = game.goes(goes(0.0, 1.4), &flat);
        if since < long {
            let high = springs * since - falls * since * since / 2.0;
            to.feet.z = high;
            to.eyes.z = high + HIGH[0];
            to.air = Air { flies: Some(since), jumped: true, high, up: springs - falls * since, lands: Some(long - since), ..Air::default() };
        }
        all.push((since < long, game.picture(to, &flat)));
    }
    let human = game.own.human();
    let high = |it: &Seen, side: usize| human.sole(&it.posed, side)[1].z;
    let top = &all[(springs / falls / DT) as usize].1;
    assert!([LEFT, RIGHT].iter().all(|side| high(top, *side) > 0.45) && top.stands == [false; 2], "{} {}", high(top, LEFT), high(top, RIGHT));
    for (flies, it) in &all {
        assert!(!flies || it.beat.is_none(), "nobody hears a step in the air");
        assert!([LEFT, RIGHT].iter().all(|side| high(it, *side) > -0.01));
        assert!((eyes(human, &it.posed) - it.to.eyes).truncate().length() < 0.05);
    }
    for (index, pair) in all.windows(2).enumerate() {
        for bone in [human.leg[LEFT], human.leg[RIGHT]].iter().flat_map(|it| [it.root, it.middle, it.end]) {
            let far = pair[0].1.posed.bone(bone).at.distance(pair[1].1.posed.bone(bone).at);
            assert!(far < 0.13, "{index}: {} goes {far} m at once", human.skeleton.names()[usize::from(bone)]);
        }
    }
    assert!(all.last().unwrap().1.stands.contains(&true), "he walks on");
}

#[test]
fn what_he_stands_on_takes_his_feet_along() {
    let mut game = Game::new();
    game.walks(&[STANDS], &flat);
    let human = game.own.human().clone();
    let by = Affine3A::from_rotation_translation(Quat::from_rotation_z(0.01), Vec3::new(0.02, 0.0, 0.01));
    let mut lies = Affine3A::IDENTITY;
    let to = game.goes(STANDS, &flat);
    let before = game.picture(to, &flat);
    for index in 1..90 {
        lies = by * lies;
        let own = to.feet;
        let goes = Goes {
            feet: lies.transform_point3(own),
            eyes: lies.transform_point3(to.eyes),
            faces: to.faces + 0.01 * index as f32,
            looks: Quat::from_rotation_z(0.01 * index as f32) * to.looks,
            rode: Some(by),
            ..to
        };
        let high = 0.01 * index as f32;
        let now = game.picture(goes, &|_| high);
        for side in [LEFT, RIGHT] {
            let (was, is) = (lies.transform_point3(human.sole(&before.posed, side)[1]), human.sole(&now.posed, side)[1]);
            assert!(now.stands[side] && was.distance(is) < 0.004, "{index}: foot {side} is {} m from where it stood", was.distance(is));
        }
    }
}

#[test]
fn what_took_him_along_while_something_else_had_him_is_over() {
    let mut game = Game::new();
    game.walks(&[STANDS], &flat);
    let human = game.own.human().clone();
    let before = human.place(game.own.pose().unwrap());
    game.own.rests();
    let to = game.goes(STANDS, &flat);
    let now = game.picture(Goes { rode: Some(Affine3A::from_translation(Vec3::X * 0.4)), ..to }, &flat);
    for side in [LEFT, RIGHT] {
        assert!(human.sole(&before, side)[1].distance(human.sole(&now.posed, side)[1]) < 0.01, "foot {side} stays where one saw it");
    }
}

/// Somebody in another stance, as a staging has him: his root elsewhere, a hand up and his feet apart.
fn staged(human: &Human, eyes: Vec3, faces: f32) -> Pose {
    let mut pose = human.skeleton.rest();
    let turn = Quat::from_rotation_z(faces);
    let still = human.still.bone(human.head()).at + EYES;
    let hips = turn * human.still.bone(human.pelvis).at + eyes - turn * still;
    // A clip may have its root anywhere, and even turned.
    let root = Place::new(Vec3::new(1.0, 2.0, 0.0), Quat::from_rotation_z(2.0));
    *pose.bone(human.root) = root;
    *pose.bone(human.pelvis) = Place::new(hips, turn * human.still.bone(human.pelvis).turn).against(&root);
    let mut posed = human.place(&pose);
    let hand = eyes + turn * Vec3::new(-0.1, -0.3, -0.2);
    human.arm[RIGHT].reach(&human.skeleton, &mut pose, &mut posed, hand, turn);
    for (side, off) in [(LEFT, Vec3::new(0.2, -0.05, 0.0)), (RIGHT, Vec3::new(-0.16, 0.12, 0.0))] {
        let end = human.leg[side].end;
        let at = eyes.with_z(human.still.bone(end).at.z) + turn * (off + Vec3::Y * 0.1);
        human.leg[side].reach(&human.skeleton, &mut pose, &mut posed, at, turn * human.still.bone(end).turn);
    }
    pose
}

#[test]
fn between_a_staging_and_his_own_feet_nothing_jumps_and_a_cut_is_at_once() {
    let soft = |human: &Human, was: &Pose, now: &Pose, most: f32| {
        let [was, now] = [was, now].map(|it| human.place(it));
        (0..human.skeleton.len() as u16).map(|bone| was.bone(bone).at.distance(now.bone(bone).at)).enumerate().skip(1).for_each(|(bone, far)| {
            assert!(far < most, "{} jumps {far} m", human.skeleton.names()[bone]);
        });
    };
    for melts in [0.4, 0.0] {
        let mut game = Game::new();
        let human = game.own.human().clone();
        let to = game.goes(STANDS, &flat);
        let staging = staged(&human, to.eyes, to.faces);
        let mut last = staging.clone();
        for _ in 0..5 {
            let mut pose = staging.clone();
            assert!(!game.own.shows(Has::Staging, &mut pose, melts, Some(DT)) && pose == staging, "the staging has all of him");
        }
        let feet = [LEFT, RIGHT].map(|side| human.sole(&human.place(&staging), side)[1]);
        let mut changed = 0;
        for frame in 0..60 {
            let to = game.goes(STANDS, &flat);
            game.own.step(&to, &flat, 0.0, Some(DT));
            let own = game.own.pose().unwrap().clone();
            if frame == 0 {
                let posed = human.place(&own);
                assert!([LEFT, RIGHT].iter().all(|it| human.sole(&posed, *it)[1].distance(feet[*it]) < 0.03), "his feet begin where the staging had them");
            }
            let mut pose = own.clone();
            changed += usize::from(game.own.shows(Has::Feet, &mut pose, melts, Some(DT)));
            if melts > 0.0 {
                soft(&human, &last, &pose, 0.06);
            } else {
                assert_eq!(pose, own);
            }
            last = pose;
        }
        assert_eq!(changed > 0, melts > 0.0);
        // And back again.
        game.own.rests();
        assert!(game.own.pose().is_none());
        for frame in 0..60 {
            let mut pose = staging.clone();
            game.own.shows(Has::Staging, &mut pose, melts, Some(DT));
            if melts > 0.0 {
                soft(&human, &last, &pose, 0.06);
            }
            assert!(melts > 0.0 && frame < 30 || pose == staging, "{frame}: the staging has all of him again");
            last = pose;
        }
    }
}

#[test]
fn legs_go_on_below_staged_hands() {
    let mut game = Game::new();
    let human = game.own.human().clone();
    game.walks(&[STANDS, goes(0.0, 1.4)], &flat);
    let to = game.goes(goes(0.0, 1.4), &flat);
    let now = game.picture(to, &flat);
    let before = staged(&human, to.eyes, to.faces);
    let mut pose = before.clone();
    game.own.steps_under(&mut pose);
    let [was, is] = [&before, &pose].map(|it| human.place(it));
    for bone in [human.arm[LEFT].end, human.arm[RIGHT].end, human.head(), human.pelvis] {
        assert_eq!(was.bone(bone), is.bone(bone), "the staging keeps {}", human.skeleton.names()[usize::from(bone)]);
    }
    for side in [LEFT, RIGHT] {
        let far = is.bone(human.leg[side].end).at.distance(now.posed.bone(human.leg[side].end).at);
        assert!(far < 0.05, "foot {side} is {far} m from where he walks");
    }
    // Whoever sits keeps his legs.
    let mut sits = before.clone();
    human.shift(&mut sits, Vec3::NEG_Z * 0.45);
    let was = sits.clone();
    game.own.steps_under(&mut sits);
    assert_eq!(sits, was);
}

#[test]
fn nobody_is_drawn_who_lies_on_the_ground_or_is_nowhere() {
    let mut game = Game::new();
    game.walks(&[STANDS], &flat);
    let to = game.goes(STANDS, &flat);
    for eyes in [to.eyes.with_z(0.3), Vec3::NAN] {
        game.own.step(&Goes { eyes, ..to }, &flat, 0.0, Some(DT));
        assert!(game.own.pose().is_none());
    }
    game.own.step(&to, &|_| f32::NAN, 0.0, Some(DT));
    assert!(game.own.pose().is_some_and(|it| it.bones().iter().all(|it| it.at.is_finite())));
}

#[test]
fn the_same_way_gives_the_same_body() {
    let walk = || {
        let one = |(_, legs, ground): (&str, Vec<Leg>, Ground)| {
            let mut game = Game::new();
            game.walks(&legs, &ground);
            game.own.pose().unwrap().clone()
        };
        courses().into_iter().map(one).collect::<Vec<_>>()
    };
    assert_eq!(walk(), walk());
}
