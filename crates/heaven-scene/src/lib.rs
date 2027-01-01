//! Says what stands where at a second of a scene, and brings the files for it to the card.

pub mod air;
pub mod atlas;
pub mod basics;
mod before;
mod body;
mod cast;
mod change;
pub mod climate;
mod collar;
pub mod companion;
mod cushions;
pub mod dress;
pub mod gait;
pub mod ground;
pub mod hours;
mod library;
mod lips;
mod location;
pub mod mood;
mod own;
mod owned;
pub mod performed;
mod pieces;
pub mod place;
pub mod plan;
mod prints;
pub mod shelter;
mod snow;
pub mod solid;
mod stage;
pub mod studio;
mod surface;
pub mod tracks;
mod weather;

pub use atlas::{Atlas, Lies};
pub use body::Body;
pub use cast::Cast;
pub use change::Change;
pub use climate::Climate;
pub use companion::Reacts;
pub use dress::{Dresser, Wish};
pub use gait::Gait;
pub use ground::Ground;
/// Somebody whom a vehicle carries.
pub use heaven_anim::{
    Fingers, Place as Stands, Watched,
    grasp::Shape as FingerShape,
    mount::{Fist, Holds, Mount},
};
/// The player who walks himself, for the body that goes with him.
pub use heaven_anim::{
    own::{Beat, Goes},
    walk::{Air, Haul},
};
pub use heaven_asset::wrinkles;
/// Where files lie, for whoever only reads them.
pub use heaven_bake::{Store, Translate, plain};
/// Everybody's bones and clips.
pub use heaven_clip::People;
pub use library::{Grown, Library, Person, Worn, own};
pub use mood::{Mood, Moods};
pub use owned::Uses;
pub use performed::{Acted, Performed};
pub use prints::Gives;
pub use shelter::Shelter;
pub use stage::{Around, Carry, Stage};
pub use studio::Studio;

/// Whether on-disk derived scene caches (prints, cushions, solid BVHs) may be read and written.
/// Disabled in packed builds, while `trail` is collecting packaging dependencies, while `live`
/// hot-reload is tracking opened files, or when explicitly opted out via `HEAVEN_NO_SCENE_CACHE`.
pub(crate) fn derived_cache_enabled() -> bool {
    heaven_asset::packed().is_none() && !heaven_asset::trail::is_on() && !heaven_asset::live::is_on() && std::env::var_os("HEAVEN_NO_SCENE_CACHE").is_none()
}

#[cfg(test)]
thread_local! {
    static TEST_CACHE_ROOT: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn derived_cache_root() -> std::path::PathBuf {
    #[cfg(test)]
    if let Some(root) = TEST_CACHE_ROOT.with(|cell| cell.borrow().clone()) {
        return root;
    }
    heaven_asset::home().join("cache")
}

pub(crate) fn prune_derived_cache() {
    let _ = heaven_asset::disk_cache::prune(&derived_cache_root(), heaven_asset::disk_cache::MAX_BYTES);
}

#[cfg(test)]
pub(crate) mod tests;
