//! What bodies do together on top of their motion: a hand on a counter, a hip against its edge, a hand in somebody else's. The staging
//! says so under `reaches`, and [`heaven_anim::whole`] moves the whole body for it. A plan without them never comes here.

use std::path::Path;

use anyhow::{Context, Result, bail};
use glam::Vec3;
use heaven_anim::{
    Binding, Human, Place, Pose, Posed,
    whole::{self, Goal, Part},
};
use heaven_clip::{Grips, People};

use super::{Moment, Plan, Who, file, hang::Hang};

pub(super) struct Reaches {
    rows: Vec<Row>,
    /// In the order of the cast. Only whoever reaches or is reached for has one.
    bodies: Vec<Option<Built>>,
    /// Whether somebody reaches for somebody who reaches as well, so that both have to be asked twice.
    mutual: bool,
}

pub(crate) struct Built {
    pub human: Human,
    /// Where the bones of the plan are in it, and the other way around.
    bones: Binding,
    back: Vec<Option<usize>>,
}

impl Built {
    pub fn of(who: &Who, people: &dyn People) -> Result<Self> {
        let human = Human::of(&heaven_clip::skeleton(&people.bones(who.character.rsplit("BP_").next().unwrap_or_default())?)?)?;
        let bones = human.skeleton.bind(who.bones.iter().map(String::as_str));
        let back = human.skeleton.names().iter().map(|name| who.bones.iter().position(|it| it == name)).collect();
        Ok(Self { human, bones, back })
    }

    /// How somebody stands in a moment.
    pub fn pose(&self, body: &[Place]) -> Pose {
        let mut pose = self.human.skeleton.rest();
        pose.put(&self.bones, body);
        pose
    }

    /// Back into the moment. What nobody moved since `before` keeps every number it had.
    pub fn put(&self, pose: &Pose, before: &Pose, body: &mut [Place]) {
        for ((now, was), back) in pose.bones().iter().zip(before.bones()).zip(&self.back) {
            if let Some(bone) = back.filter(|_| now != was).and_then(|it| body.get_mut(it)) {
                *bone = *now;
            }
        }
    }
}

struct Row {
    who: usize,
    goal: Goal,
    to: To,
    off: Vec3,
    at: f64,
    until: f64,
    take: f64,
    leave: f64,
}

enum To {
    Point(Vec3),
    Thing(usize),
    Part(usize, Part),
}

impl Reaches {
    pub fn open(rows: &[file::Reach], plan: &Plan, people: &dyn People, data: &Path) -> Result<Self> {
        let grips = Grips::open(data)?;
        let find = |name: &str| plan.cast().position(|it| it.name == name).with_context(|| format!("{name} is not in the cast"));
        let mut out = Vec::new();
        for row in rows {
            let reach = heaven_clip::Reach {
                part: row.part.clone(),
                at: Vec3::ZERO,
                grip: row.grip.clone(),
                fingers: row.fingers,
                palm: row.palm,
                against: row.against,
                gives: row.gives,
            };
            let to = match &row.to {
                file::Target::Point(at) => To::Point(*at),
                file::Target::Named(name) => match name.split_once('.') {
                    Some((whom, part)) => To::Part(find(whom)?, heaven_clip::part(part)?),
                    None => To::Thing(plan.things().position(|it| it.0 == name).with_context(|| format!("there is no {name} in the plan"))?),
                },
            };
            out.push(Row { who: find(&row.who)?, goal: reach.goal(&grips)?, to, off: row.off, at: row.at, until: row.until, take: row.take, leave: row.leave });
        }
        let used = |who: usize| out.iter().any(|row| row.who == who || matches!(row.to, To::Part(whom, _) if whom == who));
        let mut bodies = Vec::new();
        for (index, who) in plan.cast().enumerate() {
            if !used(index) {
                bodies.push(None);
                continue;
            }
            if who.stays {
                bail!("{} only speaks in this scene, so her body belongs to nobody here", who.name);
            }
            bodies.push(Some(Built::of(who, people)?));
        }
        let mutual = out.iter().any(|row| matches!(row.to, To::Part(whom, _) if out.iter().any(|other| other.who == whom)));
        Ok(Self { rows: out, bodies, mutual })
    }

    /// Changes the bodies of a moment, whose roots already stand in their place. What hangs on them goes with them.
    pub fn lay(&self, frame: f64, origin: &Place, hangs: &[Hang], out: &mut Moment) {
        let much = |row: &Row| {
            let ends = |far: f64, take: f64| if take > 0.0 { far / take } else { f64::from(u8::from(far >= 0.0)) };
            let much = ends(frame - row.at, row.take).min(ends(row.until - frame, row.leave)).clamp(0.0, 1.0) as f32;
            much * much * (3.0 - 2.0 * much)
        };
        if self.rows.iter().all(|row| much(row) <= 0.0) {
            return;
        }
        for row in &self.rows {
            // A hand that somebody else takes is as busy as the one that takes it.
            let theirs = if let To::Part(whom, part) = row.to { Some((whom, part)) } else { None };
            for (who, part) in std::iter::once((row.who, row.goal.part)).chain(theirs) {
                if let Part::Hand(side) | Part::Elbow(side) = part {
                    let busy = &mut out.people[who].busy[side];
                    *busy = busy.max(much(row));
                }
            }
        }
        let first: Vec<Option<Pose>> = self
            .bodies
            .iter()
            .zip(&out.people)
            .map(|(built, person)| {
                let built = built.as_ref().filter(|_| person.present && !person.body.is_empty())?;
                Some(built.pose(&person.body))
            })
            .collect();
        let mut stands: Vec<Option<Posed>> = first.iter().zip(&self.bodies).map(|(pose, built)| Some(built.as_ref()?.human.place(pose.as_ref()?))).collect();
        let (stood, mut poses) = (stands.clone(), first.clone());
        for _ in 0..if self.mutual { 3 } else { 1 } {
            for who in 0..self.bodies.len() {
                let (Some(built), Some(before)) = (&self.bodies[who], &first[who]) else { continue };
                let goals: Vec<Goal> = self
                    .rows
                    .iter()
                    .filter(|row| row.who == who)
                    .filter_map(|row| {
                        let much = much(row);
                        let turned = |way: Vec3| origin.turn * way;
                        let at = match &row.to {
                            _ if much <= 0.0 => return None,
                            To::Point(at) => origin.point(*at + row.off),
                            To::Thing(thing) => out.things.get(*thing).filter(|it| it.visible).map(|it| it.place.at + it.place.turn * row.off)?,
                            To::Part(whom, part) => whole::point(&self.bodies[*whom].as_ref()?.human, stands[*whom].as_ref()?, *part) + turned(row.off),
                        };
                        Some(Goal { at, much, against: row.goal.against.map(turned), hand: row.goal.hand.map(|it| it.map(turned)), ..row.goal })
                    })
                    .collect();
                if goals.is_empty() {
                    continue;
                }
                let mut pose = before.clone();
                let mut posed = built.human.place(&pose);
                whole::meet(&built.human, &mut pose, &mut posed, &goals);
                (poses[who], stands[who]) = (Some(pose), Some(posed));
            }
        }
        for (((pose, before), built), person) in poses.iter().zip(&first).zip(&self.bodies).zip(&mut out.people) {
            let (Some(pose), Some(before), Some(built)) = (pose, before, built) else { continue };
            built.put(pose, before, &mut person.body);
        }
        for hang in hangs {
            let (Some(built), Some(was), Some(now)) = (&self.bodies[hang.who], &stood[hang.who], &stands[hang.who]) else { continue };
            let Some(bone) = built.human.skeleton.find(&hang.bone) else { continue };
            let (was, now, thing) = (was.bone(bone), now.bone(bone), &mut out.things[hang.thing]);
            if thing.visible && was != now {
                thing.place = thing.place.against(was).within(now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Quat;
    use heaven_anim::{LEFT, RIGHT, mannequin};

    use super::*;
    use crate::{
        body::aside,
        plan::{Person, Thing},
    };

    /// Somebody in a thick coat, with a pen in her right hand and her arms down. Her left hand has nothing to do.
    #[test]
    fn a_pen_stays_in_the_hand_beside_a_coat_and_on_its_way() {
        let human = mannequin::human();
        let bones = human.skeleton.clone();
        let mut pose = bones.rest();
        let still = human.place(&pose);
        for side in [LEFT, RIGHT] {
            let arm = human.arm[side];
            let (shoulder, parent) = (still.bone(arm.root), still.bone(bones.parent(arm.root).unwrap()));
            let down = Quat::from_rotation_arc((still.bone(arm.end).at - shoulder.at).normalize(), Vec3::NEG_Z);
            pose.bone(arm.root).turn = parent.turn.conjugate() * down * shoulder.turn;
        }
        let stands = human.place(&pose);
        let hand = human.arm[RIGHT].end;
        let grip = Place::new(Vec3::new(0.02, -0.09, -0.04), Quat::from_rotation_x(0.4));
        let pen = grip.within(stands.bone(hand));
        let moment = || Moment {
            people: vec![Person { present: true, body: pose.bones().to_vec(), ..Person::default() }],
            things: vec![Thing { place: pen, visible: true }],
            ..Moment::default()
        };
        let built = || Built { bones: bones.bind(bones.names().iter().map(String::as_str)), back: (0..bones.len()).map(Some).collect(), human: human.clone() };
        let to = whole::point(&human, &stands, Part::Hand(RIGHT)) + Vec3::new(0.0, -0.05, 0.04);
        let goal = Goal::new(Part::Hand(RIGHT), Vec3::ZERO);
        let row = Row { who: 0, goal, to: To::Point(to), off: Vec3::ZERO, at: 0.0, until: 60.0, take: 10.0, leave: 10.0 };
        let reaches = Reaches { rows: vec![row], bodies: vec![Some(built())], mutual: false };
        let hangs = [Hang { thing: 0, who: 0, bone: "hand_r".into() }];

        let mut out = moment();
        reaches.lay(30.0, &Place::HERE, &hangs, &mut out);
        let mut reached = bones.rest();
        reached.put(&built().bones, &out.people[0].body);
        let mut posed = human.place(&reached);
        assert!(whole::point(&human, &posed, Part::Hand(RIGHT)).distance(to) < 0.005, "the hand is at its target");
        assert_eq!(out.people[0].busy, [0.0, 1.0]);

        // The coat asks for room on both sides. Only the arm that has nothing to do gives it.
        let coat = |busy| aside(&bones, &posed, Vec3::X, 0.25, busy);
        assert_eq!(coat([0.0; 2]).len(), 2, "both arms hang beside it");
        let turns = coat(out.people[0].busy);
        for (arm, turn) in turns {
            reached.bone(arm).turn = turn;
        }
        let before = posed.clone();
        reached.place(&bones, &mut posed);
        let went = |side: usize| before.bone(human.arm[side].end).at.distance(posed.bone(human.arm[side].end).at);
        assert!(went(LEFT) > 0.03 && went(RIGHT) == 0.0, "{} and {}", went(LEFT), went(RIGHT));
        let lies = out.things[0].place.against(posed.bone(hand));
        assert!(lies.at.distance(grip.at) < 1e-4 && lies.turn.angle_between(grip.turn) < 2e-3, "{lies:?} is not {grip:?}");
    }
}
