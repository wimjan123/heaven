//! Puts the answers beside the face the player looks at, never over it, and leaves them there. One rule for every scene.

use glam::{Vec2, vec2};
use heaven_asset::Rect;

/// What the player sees at the moment he can answer. All in pixels.
#[derive(Clone, Debug, Default)]
pub struct Sight {
    pub picture: Vec2,
    /// Where the highest subtitle would begin. Answers stay above it.
    pub foot: f32,
    /// The size of all answers together.
    pub block: Vec2,
    /// The head of everybody in the picture.
    pub faces: Vec<Rect>,
}

/// Where the answers stand, and how large, as a share of their normal size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub at: Vec2,
    pub scale: f32,
}

// Shares of the height of the picture.
const EDGE: f32 = 0.05;
const GAP: f32 = 0.025;
/// The answers get smaller before they cover somebody, but stay readable.
const SIZES: [f32; 3] = [1.0, 0.9, 0.8];
/// This much of a face may pass behind them, for this many seconds. Then they glide away.
const TOUCH: f32 = 0.08;
const PATIENCE: f64 = 0.4;
const GLIDE: f64 = 0.3;

fn shared(a: &Rect, b: &Rect) -> f32 {
    let size = (a.high.min(b.high) - a.low.max(b.low)).max(Vec2::ZERO);
    size.x * size.y
}

impl Sight {
    /// The share of a face, as far as it is in the picture, behind this box.
    fn behind(&self, face: &Rect, block: &Rect) -> f32 {
        let seen = shared(face, &Rect::new(Vec2::ZERO, self.picture));
        if seen > 0.0 { shared(face, block) / seen } else { 0.0 }
    }

    /// The face he looks at: large and near the middle. A large one a little beside it counts more than somebody far behind her.
    pub fn watched(&self) -> Option<&Rect> {
        let away = |face: &Rect| face.middle().distance(self.picture / 2.0) - face.size().y;
        self.faces.iter().min_by(|a, b| away(a).total_cmp(&away(b)))
    }

    pub fn block(&self, spot: &Spot) -> Rect {
        Rect::new(spot.at, spot.at + self.block * spot.scale)
    }

    /// How much of the most covered face is behind them, 0 to 1.
    pub fn covered(&self, spot: &Spot) -> f32 {
        let block = self.block(spot);
        self.faces.iter().map(|face| self.behind(face, &block)).fold(0.0, f32::max)
    }

    fn cost(&self, block: &Rect, last: f32) -> f32 {
        let (high, middle, watched) = (self.picture.y, block.middle(), self.watched());
        let mut cost = 0.0;
        for face in &self.faces {
            let main = watched.is_some_and(|it| std::ptr::eq(it, face));
            cost += if main { 1000.0 } else { 50.0 } * self.behind(face, block);
            if shared(&face.grow(Vec2::splat(0.9 * GAP * high)), block) > 0.0 {
                cost += 0.2;
            }
        }
        let Some(face) = watched else {
            // Nobody to look at. Low in the middle, just above the subtitles.
            return cost + ((middle.x - self.picture.x / 2.0).abs() + last - block.low.y) / high;
        };
        let apart = (face.low - block.high).max(block.low - face.high).max(Vec2::ZERO).length();
        cost += (apart + (middle.y - face.middle().y).abs()) / high;
        // The side with more room. Somebody in the middle has them on her right, so they do not change sides all the time.
        cost + 0.3 * (middle.x - self.picture.x / 2.0).abs() / high - if middle.x > face.middle().x { 0.06 } else { 0.0 }
    }

    pub fn place(&self) -> Spot {
        let high = self.picture.y;
        let (space, low) = (GAP * high, Vec2::splat(EDGE * high));
        let room = vec2(self.picture.x - EDGE * high, self.foot - space);
        let mut first = None;
        for scale in SIZES {
            let block = self.block * scale;
            let last = low.max(room - block);
            // The best place touches a side of the picture or of a face, or is level with the face. So only those are tried.
            let (mut across, mut down) = (vec![(self.picture.x - block.x) / 2.0, last.x, low.x], vec![last.y, low.y]);
            for face in &self.faces {
                // With some air between them, or close against her when it is crowded.
                for air in [space, 0.0] {
                    across.extend([face.high.x + air, face.low.x - air - block.x]);
                    down.extend([face.high.y + air, face.low.y - air - block.y]);
                }
                down.push(face.middle().y - block.y / 2.0);
            }
            let (mut best, mut least) = (Spot { at: low, scale }, f32::INFINITY);
            for x in &across {
                for y in &down {
                    let at = vec2(*x, *y).clamp(low, last);
                    let cost = self.cost(&Rect::new(at, at + block), last.y);
                    if cost < least {
                        (best.at, least) = (at, cost);
                    }
                }
            }
            if self.covered(&best) <= 0.0 {
                return best;
            }
            first.get_or_insert(best);
        }
        first.unwrap_or(Spot { at: low, scale: 1.0 })
    }
}

/// Answers that stay where they are, until somebody stays behind them.
#[derive(Clone, Debug)]
pub struct Stay {
    picture: Vec2,
    block: Vec2,
    from: Spot,
    to: Spot,
    moved: f64,
    /// When no face was behind them for the last time.
    clear: f64,
}

impl Stay {
    pub fn new(sight: &Sight, now: f64) -> Self {
        let spot = sight.place();
        Self { picture: sight.picture, block: sight.block, from: spot, to: spot, moved: now, clear: now }
    }

    /// Whether they were made for this picture and these answers.
    pub fn fits(&self, sight: &Sight) -> bool {
        self.picture == sight.picture && self.block.abs_diff_eq(sight.block, 0.5)
    }

    /// The place at this second.
    pub fn follow(&mut self, sight: &Sight, now: f64) -> Spot {
        let hidden = sight.covered(&self.to);
        if hidden <= TOUCH {
            self.clear = now;
        }
        let way = crate::ink::soft(((now - self.moved) / GLIDE) as f32);
        let here = Spot { at: self.from.at + (self.to.at - self.from.at) * way, scale: self.from.scale + (self.to.scale - self.from.scale) * way };
        if now - self.clear > PATIENCE {
            self.clear = now;
            let next = sight.place();
            // Only when it helps. Somebody can fill the whole picture.
            if sight.covered(&next) < hidden - TOUCH {
                (self.from, self.to, self.moved) = (here, next, now);
            }
        }
        here
    }
}
