//! The game around scenes: the story, the player who walks and answers, what stands on the screen, what he hears and what he keeps.
//! It needs neither a window nor a card, so a test can play all of it.

pub mod about;
pub mod answers;
pub mod captions;
pub mod clock;
pub mod companion;
pub mod facts;
pub mod game;
mod glance;
pub mod guide;
pub mod handles;
pub mod ink;
pub mod keys;
pub mod leap;
pub mod menu;
pub mod pad;
pub mod play;
pub mod ride;
pub mod roam;
pub mod routes;
pub mod saves;
pub mod scene;
pub mod screen;
pub mod settings;
pub mod sound;
pub mod staging;
pub mod standin;
pub mod story;
pub mod traces;
pub mod trouble;
pub mod walker;
pub mod way;
mod yarn;

pub use about::About;
pub use companion::Companion;
pub use game::{Game, Key, Wish};
pub use handles::Handles;
pub use play::{Event, Play, Rules, Stretch, Trail, What};
pub use ride::Ride;
pub use roam::{Held, Roam};
pub use scene::Scene;
pub use standin::StandIn;
pub use story::Story;
pub use traces::Traces;
pub use yarn::Problem;
