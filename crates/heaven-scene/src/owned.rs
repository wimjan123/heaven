//! Who holds what on the card, by name. A place, somebody in her clothes and a thing of a scene each hold on to a list, and what
//! stands on no list any more may go. It never touches the card itself.

use std::{
    collections::BTreeSet,
    sync::{Arc, Weak},
};

/// Names of shapes, hairstyles, materials and textures that somebody needs. A material stands for its textures. They stay on the card
/// as long as a copy of the list is there, and leave with [`crate::Library::tidy`].
pub type Uses = Arc<BTreeSet<String>>;

#[derive(Default)]
pub(crate) struct Owned {
    lists: Vec<Weak<BTreeSet<String>>>,
    /// Everything that came to the card for somebody and may go again.
    brought: BTreeSet<String>,
}

/// Something on the card whose name goes to a newer one from now on. Whoever fetched it by then may still draw it.
pub(crate) struct Left<T> {
    holders: Vec<Weak<BTreeSet<String>>>,
    pub what: T,
}

impl<T> Left<T> {
    /// Whether everybody who could have it is gone, or has fetched the newer one.
    pub fn is_free(&self) -> bool {
        self.holders.iter().all(|it| it.strong_count() == 0)
    }
}

impl Owned {
    pub fn leaves<T>(&self, what: T) -> Left<T> {
        Left { holders: self.lists.iter().filter(|it| it.strong_count() > 0).cloned().collect(), what }
    }

    /// These names are on the card from now on, for whoever holds a list with them.
    pub fn brings(&mut self, names: impl IntoIterator<Item = String>) {
        self.brought.extend(names);
    }

    pub fn holds(&mut self, names: BTreeSet<String>) -> Uses {
        let uses = Arc::new(names);
        self.lists.push(Arc::downgrade(&uses));
        uses
    }

    /// Whether a name stands on a list that somebody still has.
    pub fn is_held(&self, name: &str) -> bool {
        self.lists.iter().filter_map(Weak::upgrade).any(|it| it.contains(name))
    }

    /// What nobody needs any more since the last time. `of` gives the textures of a material by its name, and nothing for anything else.
    /// As long as everybody keeps their lists it does nothing.
    pub fn gone<'a, T: IntoIterator<Item = &'a String>>(&mut self, of: impl Fn(&str) -> T) -> Vec<String> {
        let before = self.lists.len();
        self.lists.retain(|it| it.strong_count() > 0);
        if self.lists.len() == before {
            return Vec::new();
        }
        let lists: Vec<Uses> = self.lists.iter().filter_map(Weak::upgrade).collect();
        let mut held: BTreeSet<&str> = lists.iter().flat_map(|it| it.iter()).map(String::as_str).collect();
        let textures: Vec<&str> = held.iter().flat_map(|it| of(it)).map(String::as_str).collect();
        held.extend(textures);
        let gone: Vec<String> = self.brought.iter().filter(|it| !held.contains(it.as_str())).cloned().collect();
        self.brought.retain(|it| gone.binary_search(it).is_err());
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(of: &[&str]) -> BTreeSet<String> {
        of.iter().map(|it| it.to_string()).collect()
    }

    /// Paint is on the walls of both places, and only one has a lamp.
    fn paints(name: &str) -> &'static [String] {
        static PAINT: std::sync::LazyLock<[String; 2]> = std::sync::LazyLock::new(|| ["paint color".into(), "paint bumps".into()]);
        static GLASS: std::sync::LazyLock<[String; 1]> = std::sync::LazyLock::new(|| ["glass color".into()]);
        match name {
            "paint" => &*PAINT,
            "glass" => &*GLASS,
            _ => &[],
        }
    }

    #[test]
    fn what_got_a_newer_one_stays_until_the_last_who_had_it_is_gone() {
        let mut owned = Owned::default();
        let [hall, cook] = [owned.holds(names(&["wall"])), owned.holds(names(&["apron"]))];
        let old = owned.leaves(7);
        assert!(!old.is_free());
        // The hall stands there anew, and that does not hold on to the old wall.
        let _again = owned.holds(names(&["wall"]));
        drop(hall);
        assert!(!old.is_free(), "the cook may still wear it");
        drop(cook);
        assert!(old.is_free());
        assert_eq!(old.what, 7);
    }

    #[test]
    fn what_only_the_last_place_had_leaves_with_it() {
        let mut owned = Owned::default();
        owned.brings(names(&["wall", "lamp", "paint color", "paint bumps", "glass color"]));
        let first = owned.holds(names(&["wall", "lamp", "paint", "glass"]));
        assert!(owned.gone(paints).is_empty());
        // The next one comes while the last one is still there.
        owned.brings(names(&["wall", "floor", "paint color", "paint bumps"]));
        let second = owned.holds(names(&["wall", "floor", "paint"]));
        assert!(owned.gone(paints).is_empty());
        drop(first);
        assert_eq!(owned.gone(paints), ["glass color", "lamp"]);
        assert!(owned.gone(paints).is_empty(), "nothing goes twice");
        assert!(owned.is_held("wall") && !owned.is_held("lamp"));
        drop(second);
        assert_eq!(owned.gone(paints), ["floor", "paint bumps", "paint color", "wall"]);
    }

    #[test]
    fn what_somebody_wears_stays_when_a_place_goes_that_had_it_too() {
        let mut owned = Owned::default();
        owned.brings(names(&["wall", "paint color", "coat"]));
        let place = owned.holds(names(&["wall", "paint"]));
        // Whoever wears something names its textures and not its materials.
        let person = owned.holds(names(&["coat", "paint color"]));
        drop(place);
        assert_eq!(owned.gone(paints), ["wall"]);
        drop(person);
        assert_eq!(owned.gone(paints), ["coat", "paint color"]);
    }

    #[test]
    fn what_goes_by_itself_is_nobodys_to_let_go() {
        let mut owned = Owned::default();
        drop(owned.holds(names(&["sky of the game"])));
        assert!(owned.gone(paints).is_empty());
    }
}
