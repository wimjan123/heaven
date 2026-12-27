use glam::{Quat, Vec3};
use heaven_asset::prop::{Anchor, Slot};

use crate::Place;

/// How something comes out of a slot: only along it until its tail is over the mouth, and then free.
///
/// Its carrier may move and turn all the time. A slot in a drawer has that part as its carrier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    /// The middle of the mouth, the way out and how deep it is, against the carrier.
    at: Vec3,
    out: Vec3,
    bottom: f32,
    tail: Vec3,
    /// Where it is against its carrier with its tail in the mouth.
    mouth: Place,
    clear: f32,
    over: f32,
}

impl Slide {
    /// Something in the middle of a slot. `tail` is the end that comes out last, and its `along` goes from there into the thing.
    pub fn new(slot: &Slot, tail: &Anchor) -> Self {
        let turn = Quat::from_rotation_arc(tail.along, slot.out);
        let mouth = Place::new(slot.at - turn * tail.at, turn);
        Self { at: slot.at, out: slot.out, bottom: slot.deep, tail: tail.at, mouth, clear: 0.0, over: 0.5 * slot.deep }
    }

    /// Begins to come free when its tail is `clear` metres over the mouth, and is free `over` metres later. Without this that is at the
    /// mouth, and over half of the depth of the slot.
    ///
    /// A track goes straight from one frame to the next. So give it a `clear` of at least the way that it goes in one frame, when it also
    /// has to stay on the line between the last frame inside and the first one outside.
    pub fn eased(self, clear: f32, over: f32) -> Self {
        Self { clear: clear.max(0.0), over: over.max(1e-4), ..self }
    }

    /// Where it is in the world with its tail this many metres under the mouth, straight in the slot.
    pub fn sunk(&self, deep: f32, carrier: &Place) -> Place {
        Place { at: self.mouth.at - self.out * deep, ..self.mouth }.within(carrier)
    }

    /// Metres that its tail is still under the mouth. Below 0 when it is over it.
    pub fn deep(&self, thing: &Place, carrier: &Place) -> f32 {
        (self.at - thing.against(carrier).point(self.tail)).dot(self.out)
    }

    /// The nearest place to `wish` that a thing in this slot can have. Straight along the slot while it is in there, and no deeper than its
    /// bottom. Its way out has no corner in its speed or its spin. How far out it is comes from its own zero, so a wish that only turns
    /// does not push it out.
    pub fn allow(&self, wish: &Place, carrier: &Place) -> Place {
        let wish_in = wish.against(carrier);
        let up = (wish_in.at - self.mouth.at).dot(self.out).max(-self.bottom);
        let share = ((up - self.clear) / self.over).clamp(0.0, 1.0);
        if share >= 1.0 {
            return *wish;
        }
        let share = share * share * share * (share * (share * 6.0 - 15.0) + 10.0);
        let line = self.mouth.at + self.out * up;
        let turn = if share > 0.0 { self.mouth.turn.slerp(wish_in.turn, share).normalize() } else { self.mouth.turn };
        Place { at: line.lerp(wish_in.at, share), turn, scale: self.mouth.scale }.within(carrier)
    }
}
