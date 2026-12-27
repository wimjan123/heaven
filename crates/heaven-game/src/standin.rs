//! Somebody who gives the answers of a route, for films and for tests.

use std::collections::VecDeque;

use anyhow::{Result, bail};
use glam::{Quat, Vec2, Vec3};
use heaven_asset::Camera;
use heaven_scene::plan::Plan;

use crate::{
    play::{Event, Play},
    scene::Answer,
};

#[derive(Clone, Debug, Default)]
pub struct StandIn {
    /// The answers that are still to come, each as its number, its name or words from its text.
    pub answers: VecDeque<String>,
    /// The number he gives when those run out. Without one he leaves the choice to somebody else.
    pub otherwise: Option<usize>,
    /// Seconds he thinks about each. Without it he answers where the loop of the choice begins, as every answer was staged.
    pub think: Option<f64>,
    /// What he said already. Where he may choose again he takes something else, as anybody would.
    pub given: Vec<String>,
    /// He is still on his way to what he wants to look at, so he does not say so yet.
    pub walks: bool,
    /// Where he looks while something carries him: radians to the left and up from straight ahead.
    pub looks: Option<Vec2>,
    /// He watches himself from here instead of through his own eyes: metres to the right, ahead and up from them.
    pub beside: Option<Vec3>,
    /// He steers from one side to the other and back in so many seconds, instead of where he has to go.
    pub weaves: Option<f32>,
}

impl StandIn {
    /// `route` is what stands behind --route, such as `1,1,truth`.
    pub fn new(route: &str) -> Self {
        Self { answers: route.split(',').map(str::trim).filter(|it| !it.is_empty()).map(str::to_owned).collect(), ..Self::default() }
    }

    /// What a film shows of somebody who drives, from the view that he would have.
    pub fn sees(&self, own: Camera) -> Camera {
        let ahead = own.turn * Vec3::Y;
        let level = Quat::from_rotation_z((-ahead.x).atan2(ahead.y));
        if let Some(beside) = self.beside {
            let eye = own.eye + level * beside;
            let way = own.eye - Vec3::Z * 0.65 - eye;
            let turn = Quat::from_rotation_z((-way.x).atan2(way.y)) * Quat::from_rotation_x(way.z.atan2(way.truncate().length()));
            return Camera { eye, turn, width: 0.9, lens: None };
        }
        self.looks.map_or(own, |it| Camera { turn: own.turn * Quat::from_rotation_z(it.x) * Quat::from_rotation_x(it.y), ..own })
    }

    /// Lets the scene play until this second of the clock and answers on the way.
    pub fn until(&mut self, play: &mut Play, plan: &Plan, now: f64, out: &mut Vec<Event>) -> Result<()> {
        loop {
            let answer = self.next(play, plan)?.filter(|(at, _)| *at <= now && !self.walks);
            let turn = play.turns(plan).filter(|at| *at <= now);
            match (answer, turn) {
                (Some((at, answer)), _) => {
                    let at = at.max(play.now());
                    play.until(plan, at, out);
                    play.answer(plan, &answer, out);
                    self.answers.pop_front();
                    self.given.push(answer);
                }
                (None, Some(at)) => {
                    // He was asked to freeze, and now he did.
                    if play.story.late(&play.scene).is_some() {
                        self.answers.pop_front();
                    }
                    play.until(plan, at, out);
                }
                (None, None) => {
                    play.until(plan, now, out);
                    return Ok(());
                }
            }
        }
    }

    /// The answer that he is going to give, by its name, when it stands on a thing. Then somebody who walks goes there first.
    pub fn heads_for(&self, play: &Play, plan: &Plan) -> Option<String> {
        let (_, id) = self.next(play, plan).ok()??;
        play.story.open(&play.scene).into_iter().find(|it| it.id == id && it.look.is_some()).map(|it| it.id.clone())
    }

    /// When he gives which answer, if he is asked something now and does not mean to freeze.
    fn next(&self, play: &Play, plan: &Plan) -> Result<Option<(f64, String)>> {
        let open = play.story.open(&play.scene);
        let Some(moment) = play.story.now.as_ref().filter(|_| !open.is_empty()) else { return Ok(None) };
        let answer = match (self.answers.front(), self.otherwise) {
            (Some(wanted), _) if play.story.late(&play.scene).is_some_and(|late| fits(late, wanted)) => return Ok(None),
            (Some(wanted), _) => {
                let number = wanted.parse::<usize>().ok().and_then(|it| open.get(it.wrapping_sub(1)));
                let Some(found) = number.or_else(|| open.iter().find(|it| fits(it, wanted))) else {
                    let offers: Vec<_> = open.iter().enumerate().map(|(index, it)| format!("{} {} ({})", index + 1, it.text, it.id)).collect();
                    bail!("{} has no answer {wanted}. It offers {}", moment.at, offers.join(", "));
                };
                found
            }
            (None, Some(number)) => {
                let fresh: Vec<_> = open.iter().filter(|it| !self.given.contains(&it.id)).collect();
                if fresh.is_empty() { &open[number.clamp(1, open.len()) - 1] } else { fresh[number.clamp(1, fresh.len()) - 1] }
            }
            (None, None) => return Ok(None),
        };
        let at = self.think.map(|it| moment.since + it).or_else(|| play.settles(plan)).unwrap_or(moment.since);
        Ok(Some((at.max(play.now()), answer.id.clone())))
    }
}

/// Whether somebody means this answer with a name, the end of a name or some of its words.
fn fits(answer: &Answer, wanted: &str) -> bool {
    answer.id == wanted || answer.id.rsplit('_').next() == Some(wanted) || answer.text.to_lowercase().contains(&wanted.to_lowercase())
}
