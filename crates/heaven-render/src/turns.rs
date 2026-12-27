//! Rays may meet somebody further away as she was a few pictures ago. This says who is on turn in which picture, so that no picture
//! has to do much more than the next.

/// Up to so many metres away rays meet somebody as she is in every picture, in every second one, and in every fourth one. Beyond that
/// it is one in [`ROUND`]. With twenty people who are dressed this is what rays cost the most.
const FOLLOWS: [(f32, u64); 3] = [(4.0, 1), (8.0, 2), (16.0, 4)];
/// After so many pictures everybody had a turn. Every number in [`FOLLOWS`] goes into it.
const ROUND: usize = 8;
/// After so many pictures a shape for rays is built from nothing again, because one that only follows gets slower to search.
pub const REBUILT: u64 = 90;

/// In how many pictures somebody so many metres away gets one turn.
pub fn every(metres: f32) -> u64 {
    FOLLOWS.iter().find(|it| metres < it.0).map_or(ROUND as u64, |it| it.1)
}

/// What rays had to do in one picture for shapes that move.
#[derive(Clone, Copy, Default, Debug)]
pub struct Followed {
    /// Shapes that they followed, and all that there are for them.
    pub shapes: u64,
    pub all: u64,
    /// In how many pictures the shape that waited the longest came around.
    pub waited: u64,
    /// Triangles of those shapes, and of the ones among them that were built from nothing.
    pub triangles: u64,
    pub built: u64,
}

/// The turns of one round, given out again in every picture. As long as nobody comes, goes or gets much nearer, they stay the same.
#[derive(Default)]
pub struct Turns {
    /// Triangles that every picture of the round has to follow so far.
    load: [u64; ROUND],
}

impl Turns {
    /// The first picture of the round in which somebody with so many triangles is on turn: the one with the least to do.
    pub fn take(&mut self, every: u64, triangles: u64) -> u64 {
        let every = every as usize;
        let most = |first: &usize| (*first..ROUND).step_by(every).map(|it| self.load[it]).max();
        let first = (0..every).min_by_key(most).unwrap_or(0);
        for it in (first..ROUND).step_by(every) {
            self.load[it] += triangles;
        }
        first as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_picture_has_much_more_to_follow_than_the_next() {
        // Somebody in a coat is ten times as much as somebody in little, and by counting they could all end up in the same pictures.
        let people: Vec<(u64, u64)> = (0..20).map(|k| ([1, 2, 2, 4, 8][k % 5], if k % 2 == 0 { 100 } else { 10 })).collect();
        let mut turns = Turns::default();
        let firsts: Vec<_> = people.iter().map(|&(every, triangles)| (every, triangles, turns.take(every, triangles))).collect();
        let load = |number: u64| firsts.iter().filter(|(every, _, first)| number % every == *first).map(|it| it.1).sum::<u64>();
        let loads: Vec<_> = (0..ROUND as u64).map(load).collect();
        assert_eq!(loads, turns.load);
        assert!(loads.iter().max().unwrap() - loads.iter().min().unwrap() <= 100, "{loads:?}");
        // Asked again, everybody keeps her turn.
        let mut again = Turns::default();
        assert!(firsts.iter().all(|&(every, triangles, first)| again.take(every, triangles) == first));
    }

    #[test]
    fn everybody_close_by_is_followed_in_every_picture() {
        assert_eq!([0.5, 3.9, 5.0, 12.0, 40.0].map(every), [1, 1, 2, 4, 8]);
        assert!(FOLLOWS.iter().all(|it| ROUND as u64 % it.1 == 0));
    }
}
