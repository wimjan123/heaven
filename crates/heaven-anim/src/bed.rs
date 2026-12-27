//! Ground that gives way under what presses on it, and what flies up. How it lies follows from the time alone, so a scene can go back.

mod scatter;
mod surface;

use std::cmp::Ordering;

use glam::Vec2;
use heaven_asset::{Contact, Dents, Ground};

// A vertical stroke from the untouched surface already tells us the displacement.
// A slip along the surface, even on a slope, leaves it to the pressure law.
fn stroke(c: &Contact) -> bool {
    c.slip.z < 0.0 && c.slip.truncate() == Vec2::ZERO && c.normal.z > 0.5
}

// A foot loads over the first part of the stance. The rest holds the surface
// there against recovery. An initial standing pose already carries its weight.
pub(crate) fn loading(c: &Contact) -> f32 {
    if c.from == 0.0 && c.comes == Some(0.0) { 0.0 } else { c.seconds.min(0.23) }
}

// Even a load too light to make a print keeps a neighbouring rim from growing through it.
fn rests(ground: &Ground, c: &Contact) -> bool {
    c.comes == Some(0.0) && c.slip == glam::Vec3::ZERO && c.presses() > 0.0 && sinks(ground, c) == 0.0
}

/// How deep one contact goes into fresh ground, in metres. A purely downward
/// `slip` gives the measured stroke from the surface, as in [`crate::sink`].
pub fn sinks(ground: &Ground, contact: &Contact) -> f32 {
    if stroke(contact) {
        return (-contact.slip.z).min(ground.loose);
    }
    let impulse = contact.presses() / contact.print.area();
    if impulse <= 0.0 {
        return 0.0;
    }
    // For a blow that stops at the surface the incoming energy is half the normal impulse times
    // approach speed. Without that speed, use the mass of the column beneath the print.
    // Work per square metre = bears * depth + stiffens * depth² / 2. Use the stable root even for zero stiffness.
    let blow = |speed: f32| {
        let work = 0.5 * impulse * speed;
        let depth = 2.0 * work / (ground.bears + (ground.bears * ground.bears + 2.0 * ground.stiffens * work).sqrt());
        depth.min(ground.loose)
    };
    let load = |seconds: f32| {
        if seconds == 0.0 {
            return 0.0;
        }
        let pressure = impulse / seconds;
        if pressure <= ground.bears {
            0.0
        } else if ground.stiffens == 0.0 {
            ground.loose
        } else {
            ((pressure - ground.bears) / ground.stiffens).min(ground.loose)
        }
    };
    match contact.comes {
        Some(0.0) => load(contact.seconds),
        Some(speed) => blow(speed),
        None => {
            // Only an unknown approach needs a guess between impact and support.
            let speed = impulse / (ground.density * ground.loose);
            let sustained = (contact.seconds * 120.0 - 1.0).clamp(0.0, 1.0);
            blow(speed) * (1.0 - sustained) + load(contact.seconds.max(1.0 / 60.0)) * sustained
        }
    }
}

// Keep simultaneous contacts in the same order even when they came from different lists.
fn key(c: &Contact) -> [u32; 20] {
    [
        c.source,
        c.from.to_bits(),
        c.seconds.to_bits(),
        c.at.x.to_bits(),
        c.at.y.to_bits(),
        c.at.z.to_bits(),
        c.print.half.x.to_bits(),
        c.print.half.y.to_bits(),
        c.print.yaw.to_bits(),
        u32::from(c.print.oval),
        c.normal.x.to_bits(),
        c.normal.y.to_bits(),
        c.normal.z.to_bits(),
        c.impulse.x.to_bits(),
        c.impulse.y.to_bits(),
        c.impulse.z.to_bits(),
        c.slip.x.to_bits(),
        c.slip.y.to_bits(),
        c.slip.z.to_bits(),
        c.comes.map_or(u32::MAX, f32::to_bits),
    ]
}

fn order(a: &Contact, b: &Contact) -> Ordering {
    a.until().total_cmp(&b.until()).then_with(|| a.from.total_cmp(&b.from)).then_with(|| key(a).cmp(&key(b)))
}

const INTERVAL: usize = 16;

/// How long what flew up stays on the ground, for a game that goes on for hours. A [`Bed`] has none by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    /// Seconds after a contact at which its grains begin to sink into the ground, and seconds in which that takes them away.
    pub lies: f32,
    pub sinks: f32,
    /// The most grains that lie there at once. From three quarters of that on the oldest ones already sink, so none of them is gone at once.
    pub most: usize,
}

impl Default for Limit {
    /// Three minutes, then half a minute to sink, and 4096 grains.
    fn default() -> Self {
        Self { lies: 180.0, sinks: 30.0, most: 4096 }
    }
}

/// Ground around the places where something touched it. Unchanged tiles are shared with older snapshots.
///
/// By default it keeps everything: a scene can go back to any second, and three in ten grains lie there for ever. That grows with every
/// contact. So a game gives it a [`Limit`] with [`Self::limited`], and calls [`Self::forget`] as it goes on. Only the ground that was pressed
/// stays then, which is 32 kB for each [`Tile`](heaven_asset::Tile) that anything ever touched.
#[derive(Clone)]
pub struct Bed {
    ground: Ground,
    // By release time. Completed prints are always a prefix, even when two things press at once.
    contacts: Vec<Contact>,
    // So many of them are forgotten. They are in the first snapshot, and only here for what flew up from them.
    base: usize,
    // When the last of those was over.
    since: f32,
    // The ground after `base` contacts, and after every INTERVAL more.
    snapshots: Vec<Dents>,
    settled: Dents,
    // So many contacts are in `settled`, with the forgotten ones.
    count: usize,
    shown: Dents,
    sampled: Option<f32>,
    valid: Option<(f32, f32)>,
    limit: Option<Limit>,
}

impl Bed {
    /// `cell` is metres of one square. Use 0.004 for a close-up and 0.02 for tracks.
    pub fn new(ground: Ground, cell: f32) -> Self {
        assert!(cell.is_finite() && cell > 0.0 && ground.check().is_ok());
        Self::after(ground, Dents { cell, tiles: Vec::new() }, f32::NEG_INFINITY, Vec::new())
    }

    /// Ground that lies like this since a second, and what presses on it after that, in order.
    fn after(ground: Ground, lies: Dents, since: f32, contacts: Vec<Contact>) -> Self {
        let shown = Dents { cell: lies.cell, tiles: Vec::new() };
        Self { ground, contacts, base: 0, since, snapshots: vec![lies.clone()], settled: lies, count: 0, shown, sampled: None, valid: None, limit: None }
    }

    /// Everything that will press on it, in any order.
    pub fn with(mut self, contacts: &[Contact]) -> Self {
        assert!(contacts.iter().all(Contact::is_sane));
        let (late, new): (Vec<Contact>, Vec<Contact>) = contacts.iter().partition(|it| it.until() < self.since);
        self.contacts.extend(new);
        self.contacts[self.base..].sort_by(order);
        self.invalidate(self.base);
        late.into_iter().for_each(|it| self.press(it));
        self
    }

    /// Lets grains sink away after a while, instead of keeping them for ever. See [`Limit::default`].
    pub fn limited(mut self, limit: Limit) -> Self {
        assert!(limit.lies >= 0.0 && limit.sinks >= 0.0);
        self.limit = Some(limit);
        self
    }

    /// One more contact as it happens. A shorter one may finish before one already in progress. One that was over before what is forgotten
    /// still leaves its print, as if it came just before that.
    pub fn press(&mut self, contact: Contact) {
        assert!(contact.is_sane());
        let index = self.contacts.partition_point(|other| !order(other, &contact).is_gt());
        self.contacts.insert(index, contact);
        if index < self.base || contact.until() < self.since {
            self.base += 1;
            surface::press(&mut self.snapshots[0], &self.ground, &contact, 1.0);
            self.count = self.base + 1;
        }
        self.invalidate(index.max(self.base));
    }

    /// Nobody will ask any more how it was before this second. The ground stays as it lies, and what led to that goes away. With a
    /// [`Limit`], or when it has no grains, so does whatever flew up and is gone. Without one its grains lie for ever, and each of its
    /// contacts still takes about a hundred bytes. It is cheap enough to call for every picture.
    ///
    /// Whoever asks for an earlier second after this gets about the earliest that it still knows.
    pub fn forget(&mut self, before: f32) {
        let over = self.contacts[self.base..].partition_point(|it| it.until() <= before) / INTERVAL;
        if over == 0 {
            return;
        }
        let until = self.base + over * INTERVAL;
        if self.snapshots.len() <= over {
            self.settle(until);
        }
        self.since = self.pressed(until);
        self.snapshots.drain(..over);
        self.base = until;
        if self.count < until {
            self.restore(until);
        }
        let mut spent = self.spent(before);
        // Two that are the same are only told apart by their order.
        while spent > 0 && self.contacts.get(spent) == Some(&self.contacts[spent - 1]) {
            spent -= 1;
        }
        self.contacts.drain(..spent);
        self.base -= spent;
        self.count -= spent;
    }

    fn invalidate(&mut self, index: usize) {
        self.valid = None;
        self.sampled = None;
        self.snapshots.truncate((index - self.base) / INTERVAL + 1);
        if self.count > index {
            self.restore(index);
        }
    }

    fn restore(&mut self, count: usize) {
        let saved = self.saved(count);
        self.settled.clone_from(&self.snapshots[saved]);
        self.count = self.base + saved * INTERVAL;
    }

    /// The last snapshot with no more than so many contacts in it.
    fn saved(&self, count: usize) -> usize {
        ((count - self.base) / INTERVAL).min(self.snapshots.len() - 1)
    }

    /// When the last of the first so many contacts was over.
    fn pressed(&self, count: usize) -> f32 {
        if count > self.base { self.contacts[count - 1].until() } else { self.since }
    }

    /// How many contacts are over at a second.
    fn done(&self, second: f32) -> usize {
        self.base + self.contacts[self.base..].partition_point(|c| c.until() <= second)
    }

    /// Brings `settled` to right after so many contacts.
    fn settle(&mut self, done: usize) {
        if done < self.count || self.base + self.saved(done) * INTERVAL > self.count {
            self.restore(done);
        }
        while self.count < done {
            let c = self.contacts[self.count];
            let gone = c.until() - self.pressed(self.count);
            surface::recover(&mut self.settled, self.ground.returns, gone);
            surface::press(&mut self.settled, &self.ground, &c, 1.0);
            self.count += 1;
            if (self.count - self.base).is_multiple_of(INTERVAL) {
                self.snapshots.push(self.settled.clone());
            }
        }
    }

    fn shows(&self, second: f32) -> bool {
        self.sampled == Some(second) || self.valid.is_some_and(|(from, until)| second >= from && second < until)
    }

    /// How it lies at a second. Going back gives the same as going on.
    pub fn at(&mut self, second: f32) -> &Dents {
        if self.shows(second) {
            return &self.shown;
        }
        self.sampled = Some(second);
        let done = self.done(second);
        self.settle(done);
        let last = self.pressed(done);
        self.shown.clone_from(&self.settled);
        surface::recover(&mut self.shown, self.ground.returns, second - last);
        let mut from = last;
        let mut next = f32::INFINITY;
        for c in &self.contacts[done..] {
            let duration = if stroke(c) {
                loading(c)
            } else if rests(&self.ground, c) {
                0.0
            } else {
                c.seconds
            };
            if second >= c.from + duration {
                surface::press(&mut self.shown, &self.ground, c, 1.0);
                from = from.max(c.from + duration);
                next = next.min(c.until());
            } else {
                next = next.min(c.from);
                if c.from < second {
                    surface::press(&mut self.shown, &self.ground, c, (second - c.from) / duration);
                }
            }
        }
        let still = self.ground.returns.is_none() || self.settled.tiles.is_empty();
        self.valid = (next > second && second >= from && still).then_some((from, next));
        &self.shown
    }

    /// The same at a second that nobody looked at, with only the contacts that this takes.
    fn replay(&self, second: f32) -> Self {
        let saved = self.saved(self.done(second));
        let from = self.base + saved * INTERVAL;
        let mut made = Self::after(self.ground, self.snapshots[saved].clone(), self.pressed(from), self.contacts[from..].to_vec());
        made.at(second);
        made
    }

    // Try a full stroke on the current surface. Copy only the affected
    // tiles and leave the contact history and snapshots alone.
    pub(crate) fn high_after(&self, contact: &Contact, points: [Vec2; 2]) -> [f32; 2] {
        let mut trial = self.shown.clone();
        surface::press(&mut trial, &self.ground, contact, 1.);
        points.map(|p| surface::high(&trial, p))
    }

    /// How many contacts and how many snapshots it keeps, to see that it stays small.
    pub fn keeps(&self) -> [usize; 2] {
        [self.contacts.len(), self.snapshots.len()]
    }

    /// Metres over untouched ground at one place, at the last second asked for.
    pub fn high(&self, at: Vec2) -> f32 {
        surface::high(&self.shown, at)
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use heaven_asset::{Grounds, Print};

    use super::*;

    #[test]
    fn a_bed_that_forgets_stays_as_large_as_it_was() {
        let grounds = Grounds::read(include_str!("../../../assets/grounds.json")).unwrap();
        let snow = grounds.find("powder_snow").unwrap();
        // Two steps a second in a small place, with a second in which a game may still go back.
        let walk = |mut bed: Bed, forgets: bool| {
            let mut most = [[0; 2]; 2];
            for i in 0..4000 {
                let at = Vec3::new((i as f32 * 0.7).sin(), (i as f32 * 0.31).cos(), 0.0);
                let print = Print { half: Vec2::new(0.045, 0.135), yaw: 0.0, oval: false };
                let from = i as f32 * 0.5;
                let impulse = Vec3::NEG_Z * 147.0;
                bed.press(Contact { from, seconds: 0.25, at, normal: Vec3::Z, impulse, print, slip: Vec3::ZERO, comes: None, source: 1 });
                bed.at(from + 0.3);
                if forgets {
                    bed.forget(from - 1.0);
                }
                let half = &mut most[usize::from(i >= 2000)];
                *half = [half[0].max(bed.contacts.len()), half[1].max(bed.snapshots.len())];
            }
            most
        };
        let keeps = walk(Bed::new(snow, 0.02), false);
        assert_eq!(keeps[1], [4000, 251]);
        for ground in [snow, Ground { throws: 0.0, ..snow }, Ground { dust: 1.0, ..snow }] {
            let bed = Bed::new(ground, 0.02);
            let [first, second] = walk(if ground == snow { bed.limited(Limit::default()) } else { bed }, true);
            // Not every step throws up as many grains, so the number of steps that have some left goes up and down a little.
            let few = if ground == snow { 480 } else { 40 };
            assert!(second[0] <= first[0] + INTERVAL && second[0] < few && second[1] <= 3, "{first:?} {second:?}");
        }
    }
}
