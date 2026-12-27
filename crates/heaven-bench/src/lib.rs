//! Close-ups with numbers of hands, props and ground, for whoever works on the engine. No other crate may depend on this one.
//!
//! [`show`] draws a scene and writes its numbers beside it. [`gate`] says whether any scene got worse. See `docs/handling.md`.

#![forbid(unsafe_code)]

pub mod case;
pub mod field;
pub mod figure;
pub mod gate;
pub mod paint;
pub mod png;
pub mod show;
pub mod stage;
pub mod thing;
pub mod view;
