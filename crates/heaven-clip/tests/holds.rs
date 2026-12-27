//! A hand that has the hand of somebody else.
use std::{collections::BTreeMap, sync::OnceLock};

use glam::{Quat, Vec3};
use heaven_anim::{Human, Take, mannequin};
use heaven_clip::scene::{Bodies, Budget, Played, Scene, play};

fn scene() -> Scene {
    serde_json::from_str(include_str!("../../heaven-bench/scenes/hold_hands.json")).unwrap()
}

/// Bodies with bones that are turned at random, and motions that are ready for some of them.
#[derive(Default)]
struct Cast {
    odd: bool,
    ready: BTreeMap<String, Take>,
}

impl Bodies for Cast {
    fn human(&self, _: &str) -> anyhow::Result<Human> {
        let turn = |i: usize| Quat::from_scaled_axis(Vec3::new((i as f32 * 1.75).sin(), (i as f32 * 0.9).cos(), (i as f32 * 0.52).sin()));
        Ok(if self.odd { mannequin::human_turned(turn) } else { mannequin::human() })
    }
    fn take(&self, who: &str) -> Option<Take> {
        self.ready.get(who).cloned()
    }
}

/// The same scene for all tests that only look at it.
fn held() -> &'static Played {
    static PLAYED: OnceLock<Played> = OnceLock::new();
    PLAYED.get_or_init(|| play(&scene(), &Cast::default(), &Budget::default()).unwrap())
}

/// Where the wrist of the hand that holds is, on the axes of the hand that is held.
fn between(played: &Played, frame: usize) -> Vec3 {
    let hold = played.clasps[0];
    let [mine, hers] = [hold.who, hold.whose].map(|who| {
        let person = &played.people[who];
        (&person.human, person.human.place(&person.take.poses[frame]))
    });
    let carrier = hold.spot.carrier(hers.0, &hers.1);
    carrier.turn.conjugate() * (mine.1.bone(mine.0.arm[hold.side].end).at - carrier.at)
}

#[test]
fn a_hand_that_has_a_hand_stays_where_it_lies_on_it() {
    let played = held();
    let hold = played.clasps[0];
    let [first, last] = [hold.from, hold.until].map(|it| (it * played.fps).round() as usize);
    let begin = between(played, first + 1);
    for frame in first + 1..last {
        assert!(between(played, frame).distance(begin) < 0.0005, "frame {frame}");
    }
    assert!(between(played, 0).distance(begin) > 0.1, "it comes from somewhere");
    assert!(between(played, played.people[0].take.poses.len() - 1).distance(begin) > 0.1, "and it lets go");
}

#[test]
fn bones_that_are_turned_another_way_hold_as_well() {
    play(&scene(), &Cast { odd: true, ..Default::default() }, &Budget::default()).unwrap();
}

#[test]
fn a_motion_that_is_ready_only_changes_in_the_arms() {
    let mut alone = scene();
    alone.acts.clear();
    let before = play(&alone, &Cast::default(), &Budget::draft()).unwrap();
    let ready = before.people.iter().map(|it| (it.name.clone(), it.take.clone())).collect();
    let after = play(&scene(), &Cast { ready, ..Default::default() }, &Budget::draft()).unwrap();
    for (a, b) in before.people.iter().zip(&after.people) {
        let h = &a.human;
        let bones: Vec<u16> = h.leg.iter().flat_map(|it| [it.root, it.middle, it.end]).chain([h.pelvis, h.chest(), h.head()]).collect();
        for (a, b) in a.take.poses.iter().zip(&b.take.poses) {
            let (a, b) = (h.place(a), h.place(b));
            for bone in &bones {
                assert!(a.bone(*bone).at.distance(b.bone(*bone).at) < 1e-4);
            }
        }
    }
    let hold = after.clasps[0];
    let begin = between(&after, (hold.from * after.fps) as usize + 2);
    assert!(between(&before_with(&before, &after), (hold.from * after.fps) as usize + 2).distance(begin) > 0.05, "her arm went there");
}

/// The first motion with the hold of the second one, to compare both.
fn before_with(before: &Played, after: &Played) -> Played {
    Played { clasps: after.clasps.clone(), ..before.clone() }
}

#[test]
fn two_holds_right_after_each_other_leave_everybody_somewhere() {
    let text = include_str!("../../heaven-bench/scenes/hold_hands.json");
    let act = text.split_once(r#""acts": ["#).unwrap().1.rsplit_once(']').unwrap().0.trim().to_owned();
    let [first, second] = [(r#""until": 3.5"#, r#""until": 2.5"#), (r#""from": 1.5"#, r#""from": 2.5"#)].map(|(from, to)| act.replace(from, to));
    let twice: Scene = serde_json::from_str(&text.replace(&act, &format!("{first}, {second}"))).unwrap();
    assert_eq!(twice.acts.len(), 2);
    let played = play(&twice, &Cast::default(), &Budget::draft()).unwrap();
    for person in &played.people {
        for (frame, pose) in person.take.poses.iter().enumerate() {
            assert!(pose.bones().iter().all(|it| it.at.is_finite() && it.turn.is_finite()), "{} at frame {frame}", person.name);
        }
    }
}

#[test]
fn a_ready_motion_that_is_too_short_holds_its_last_pose() {
    let mut ready: BTreeMap<_, _> = held().people.iter().map(|it| (it.name.clone(), it.take.clone())).collect();
    ready.values_mut().for_each(|it| it.poses.truncate(120));
    let played = play(&scene(), &Cast { ready, ..Default::default() }, &Budget::draft()).unwrap();
    assert!(played.people.iter().all(|it| it.take.poses.len() == held().people[0].take.poses.len()));
}

#[test]
fn a_hand_that_does_not_get_there_says_who_and_when() {
    let mut far = scene();
    far.people.get_mut("two").unwrap().at.x = 2.4;
    let played = play(&far, &Cast::default(), &Budget::draft()).unwrap();
    let says = |it: &String| it.contains("one on the right palm of two at") && it.contains(" s: ");
    assert!(played.faults.iter().any(says), "{:?}", played.faults);
    assert!(play(&far, &Cast::default(), &Budget::default()).is_err());
}

#[test]
fn a_hold_says_what_is_wrong_with_it() {
    let text = include_str!("../../heaven-bench/scenes/hold_hands.json");
    for (from, to, says) in [
        (r#""whose": "two""#, r#""whose": "nobody""#, "nobody called nobody"),
        (r#""whose": "two", "part": {"palm": "right"}"#, r#""whose": "one", "part": {"palm": "left"}"#, "its own arm"),
        (r#""gives": 0.05"#, r#""gives": 0.9"#, "gives way"),
    ] {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ").replace("{ ", "{").replace(" }", "}");
        assert!(text.contains(from), "{from}");
        let why = serde_json::from_str::<Scene>(&text.replacen(from, to, 1)).unwrap().check().unwrap_err();
        assert!(format!("{why:#}").contains(says), "{why:#}");
    }
}
