//! A controller: what its buttons mean, how they are called on the one he holds, and what its sticks do. Reading it is for the
//! program, which gives plain numbers.

use glam::{Vec2, vec2};

use crate::{game::Key, keys::Press, settings::Turns};

/// Who made it, for what stands on its buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Make {
    /// And everything that is like it.
    Xbox,
    PlayStation,
    Nintendo,
}

/// The buttons by what they mean here. On most controllers `Yes` is the lowest of the four and `No` the right one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Yes,
    No,
    /// The left one of the four, and the highest one.
    West,
    North,
    /// The small ones in the middle.
    Start,
    Select,
    LeftStick,
    RightStick,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    Up,
    Down,
    Left,
    Right,
}

/// Signs that are drawn, because no font of ours has them all.
pub const CROSS: &str = "\u{2715}";
pub const CIRCLE: &str = "\u{25cb}";
pub const SQUARE: &str = "\u{25a1}";
pub const TRIANGLE: &str = "\u{25b3}";

impl Make {
    pub fn name(self) -> &'static str {
        match self {
            Self::Xbox => "Xbox",
            Self::PlayStation => "PlayStation",
            Self::Nintendo => "Nintendo",
        }
    }

    /// What stands on a button.
    pub fn label(self, button: Button) -> &'static str {
        use Button as B;
        let [xbox, sony, nintendo] = match button {
            B::Yes => ["A", CROSS, "A"],
            B::No => ["B", CIRCLE, "B"],
            B::West => ["X", SQUARE, "Y"],
            B::North => ["Y", TRIANGLE, "X"],
            B::Start => ["Menu", "Options", "+"],
            B::Select => ["View", "Create", "-"],
            B::LeftStick => ["LS", "L3", "LS"],
            B::RightStick => ["RS", "R3", "RS"],
            B::LeftShoulder => ["LB", "L1", "L"],
            B::RightShoulder => ["RB", "R1", "R"],
            B::LeftTrigger => ["LT", "L2", "ZL"],
            B::RightTrigger => ["RT", "R2", "ZR"],
            B::Up => ["Up"; 3],
            B::Down => ["Down"; 3],
            B::Left => ["Left"; 3],
            B::Right => ["Right"; 3],
        };
        match self {
            Self::Xbox => xbox,
            Self::PlayStation => sony,
            Self::Nintendo => nintendo,
        }
    }

    /// The button for something to press. A number has the one that picks, when it is the one that is chosen.
    pub fn press(self, press: Press, picked: usize) -> &'static str {
        self.label(match press {
            Press::Use => Button::Yes,
            Press::Number(number) if number == picked => Button::Yes,
            Press::Number(_) => return "",
            Press::Shut => Button::No,
            Press::Menu => Button::Start,
        })
    }
}

/// What a button does while he plays, or in the pages in front of the game. Running and forcing a lock are held and not here.
pub fn key(button: Button, front: bool) -> Option<Key> {
    use Button as B;
    Some(match (button, front) {
        (B::Up, _) => Key::Up,
        (B::Down, _) => Key::Down,
        (B::Yes, true) => Key::Enter,
        (B::No, true) => Key::Escape,
        (B::Start, true) => Key::Shut,
        (B::Select, _) => Key::Debug,
        (B::Left, true) => Key::Left,
        (B::Right, true) => Key::Right,
        (B::LeftShoulder, true) => Key::Before,
        (B::RightShoulder, true) => Key::Tab,
        (B::LeftTrigger, true) => Key::Far(-1),
        (B::RightTrigger, true) => Key::Far(1),
        (B::Yes, false) => Key::Use,
        (B::No, false) => Key::Shut,
        (B::North, false) => Key::Tab,
        (B::RightShoulder, false) => Key::Jump,
        (B::LeftShoulder, false) => Key::Crouch,
        (B::Start, false) => Key::Escape,
        _ => return None,
    })
}

/// So far a stick can stand from its middle when nobody touches it, also one that is worn, and this far out it counts as all the way.
const DEAD: f32 = 0.27;
const FULL: f32 = 0.94;
/// Radians a second that a stick turns him at most, around and up.
const AROUND: f32 = 2.7;
const UP: f32 = 1.6;
/// Radians a second that this gets faster and slower in a second. His view sets off softly, and stops when he lets go.
const SETS_OFF: f32 = 13.0;
const STOPS: f32 = 40.0;
/// Seconds before a button that is held goes on by itself, and between two steps after that.
const WAITS: f32 = 0.42;
const AGAIN: f32 = 0.11;
/// This far a stick has to go to be a step in a list, and this near its middle before it can be the next one.
const TIPS: f32 = 0.6;
const RESTS: f32 = 0.35;
/// This far in a trigger is a button that is down.
pub const PULLED: f32 = 0.45;

/// A stick without the play in its middle: a length from 0 to 1, the same in every direction.
pub fn round(raw: Vec2) -> Vec2 {
    let far = raw.length();
    if far <= DEAD || !far.is_finite() { Vec2::ZERO } else { raw / far * ((far - DEAD) / (FULL - DEAD)).min(1.0) }
}

/// A controller in his hands.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pad {
    /// As it says so itself, to the right and up.
    pub left: Vec2,
    pub right: Vec2,
    /// Left and right trigger travel, zero to one. The menu still sees button presses.
    pub triggers: [f32; 2],
    /// He pulls the trigger to run, or pressed the stick and runs until he stands still.
    pub pulls: bool,
    pub runs: bool,
    /// He holds the button to force a lock.
    pub strains: bool,
    /// He holds the button of a prompt.
    pub uses: bool,
    turns: Vec2,
    /// The step in a list that is held, whether a stick does that, and seconds until the next one.
    held: Option<(Button, bool, f32)>,
    /// What he went through last, by a number of its own. Something else begins with a stick that was let go.
    page: u64,
    waits: bool,
    /// A stick is far out since he took this controller.
    out: bool,
}

impl Pad {
    /// Where he walks, to the right and ahead. A stick that is half way is a slow walk.
    pub fn way(&self) -> Vec2 {
        let way = round(self.left);
        way * way.length().powf(0.3)
    }

    pub fn hurries(&self) -> bool {
        self.pulls || self.runs
    }

    /// Radians to the right and up that he turns in so many seconds. Near the middle of the stick that is very little, to look at
    /// something small.
    pub fn look(&mut self, seconds: f32, turns: Turns) -> Vec2 {
        if round(self.left) == Vec2::ZERO {
            self.runs = false;
        }
        let stick = round(self.right);
        let goal = stick * stick.length() * vec2(AROUND, UP);
        let change = goal - self.turns;
        let most = if goal.length() < self.turns.length() { STOPS } else { SETS_OFF } * seconds;
        let was = self.turns;
        self.turns += change.clamp_length_max(most);
        turns.turn((was + self.turns) / 2.0 * seconds)
    }

    /// Steps in a list that go on while he holds them. A stick can do that where it has nothing else to do. `down` and `up` come
    /// from [`Self::press`]. `page` tells apart what he goes through. Whatever he held when that changed was not meant for it, so he
    /// lets go first.
    pub fn steps(&mut self, seconds: f32, stick: bool, page: u64) -> Option<Button> {
        if page != self.page {
            (self.page, self.held, self.waits) = (page, None, true);
        }
        self.waits &= self.left.length() > RESTS;
        if self.waits {
            return None;
        }
        let at = if stick { self.left } else { Vec2::ZERO };
        if let Some((button, true, _)) = self.held {
            let along = match button {
                Button::Up => at.y,
                Button::Down => -at.y,
                Button::Right => at.x,
                _ => -at.x,
            };
            if along < RESTS {
                self.held = None;
            }
        }
        match &mut self.held {
            None if at.abs().max_element() > TIPS => {
                let button = if at.y.abs() >= at.x.abs() {
                    if at.y > 0.0 { Button::Up } else { Button::Down }
                } else if at.x > 0.0 {
                    Button::Right
                } else {
                    Button::Left
                };
                self.held = Some((button, true, WAITS));
                Some(button)
            }
            Some((button, _, left)) => {
                *left -= seconds;
                (*left <= 0.0).then(|| {
                    *left = AGAIN;
                    *button
                })
            }
            None => None,
        }
    }

    /// A button goes down or up.
    pub fn press(&mut self, button: Button, down: bool) {
        match button {
            Button::LeftTrigger => self.pulls = down,
            Button::LeftStick if down => self.runs ^= true,
            Button::West => self.strains = down,
            Button::Yes => self.uses = down,
            Button::Up | Button::Down | Button::Left | Button::Right => {
                if down {
                    self.held = Some((button, false, WAITS));
                } else if self.held.is_some_and(|it| it.0 == button) {
                    self.held = None;
                }
            }
            _ => {}
        }
    }

    /// He pushes a stick far out, and so takes this controller in his hands. Once for each push: one that hangs, or lies on its stick,
    /// takes nothing over from the mouse.
    pub fn takes(&mut self) -> bool {
        let far = self.left.length().max(self.right.length());
        let pull = self.triggers[0].max(self.triggers[1]);
        let was = self.out;
        self.out = far > if was { RESTS } else { TIPS } || pull > if was { 0.1 } else { 0.2 };
        self.out && !was
    }

    /// Nobody holds anything any more.
    pub fn rest(&mut self) {
        *self = Self::default();
    }
}
