//! What stands in the window while something is made that takes long, such as another scene or the shaders of the first start. That work
//! goes on in a thread of its own, so the window keeps answering and never looks as if it hangs.

use std::{
    ops::{Deref, DerefMut},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::Result;
use glam::vec2;
use heaven_gpu::Swapchain;
use heaven_render::{Fonts, Hand, Still};

/// Between two pictures of it.
const BEAT: Duration = Duration::from_millis(66);
/// Seconds before it says anything, seconds in which its words come up, and seconds after which it says that this can last.
const QUIET: f32 = 1.2;
const RISES: f32 = 1.5;
const LONG: f32 = 12.0;
const LASTS: &str = "The first time this can take a few minutes. After that it is quick.";

/// Something that another thread has for a while. Whoever asks for it then is wrong, because the window does nothing else meanwhile.
pub struct Lent<T>(Option<T>);

impl<T> Lent<T> {
    pub fn new(it: T) -> Self {
        Self(Some(it))
    }

    pub fn lend(&mut self) -> T {
        self.0.take().expect("it is here")
    }

    pub fn back(&mut self, it: T) {
        self.0 = Some(it);
    }

    /// Nothing while somebody still has it.
    pub fn here(&mut self) -> Option<&mut T> {
        self.0.as_mut()
    }

    /// Waits for whoever has it, and does without when that work broke or never began.
    pub fn after<W>(&mut self, work: Option<JoinHandle<(T, W)>>) -> Option<&mut T> {
        if let Some((it, _)) = work.and_then(|it| it.join().ok()) {
            self.back(it);
        }
        self.here()
    }
}

impl<T> Deref for Lent<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0.as_ref().expect("it is here")
    }
}

impl<T> DerefMut for Lent<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0.as_mut().expect("it is here")
    }
}

/// Work in a thread of its own, with as much room as the first thread of a program has.
pub fn beside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<JoinHandle<T>> {
    Ok(std::thread::Builder::new().name("beside the window".into()).stack_size(16 << 20).spawn(work)?)
}

/// What such a thread made. When it broke, this one does too.
pub fn made<T>(work: JoinHandle<T>) -> T {
    work.join().unwrap_or_else(|why| std::panic::resume_unwind(why))
}

/// A line in the window: its words, which hand, how large and how high in parts of the height, and how much of it one sees.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    text: String,
    hand: Hand,
    em: f32,
    at: f32,
    much: f32,
}

pub struct Waits {
    still: Still,
    since: Instant,
    painted: Option<Instant>,
    /// The name of the game, when this is how it begins.
    title: Option<String>,
    says: String,
}

impl Waits {
    pub fn new(fonts: Fonts, title: Option<String>, says: &str) -> Self {
        Self { still: Still::new(fonts), since: Instant::now(), painted: None, title, says: says.into() }
    }

    pub fn says(&mut self, says: &str) {
        self.says = says.into();
    }

    /// The seconds that he has been looking at it, and what it says.
    pub fn told(&self) -> (f32, Vec<String>) {
        let seconds = self.since.elapsed().as_secs_f32();
        (seconds, self.lines(seconds).into_iter().filter(|it| it.much > 0.2).map(|it| it.text).collect())
    }

    fn lines(&self, seconds: f32) -> Vec<Line> {
        let rises = |from: f32| ((seconds - from) / RISES).clamp(0.0, 1.0);
        // It breathes, so that somebody sees that nothing hangs.
        let breathes = 0.6 + 0.25 * (std::f32::consts::TAU * seconds / 3.0).cos();
        let title = self.title.iter().map(|it| Line { text: it.clone(), hand: Hand::Black, em: 0.075, at: 0.48, much: 1.0 });
        let small = |text: &str, at, much| Line { text: text.into(), hand: Hand::Reading, em: 0.024, at, much };
        title.chain([small(&self.says, 0.88, rises(QUIET) * breathes), small(LASTS, 0.925, rises(LONG) * 0.45)]).filter(|it| it.much > 0.0).collect()
    }

    /// Paints it when it is time for that.
    pub fn shows(&mut self, chain: &mut Swapchain, size: [u32; 2]) -> Result<()> {
        if size.contains(&0) || self.painted.is_some_and(|it| it.elapsed() < BEAT) {
            return Ok(());
        }
        self.painted = Some(Instant::now());
        let lines = self.lines(self.since.elapsed().as_secs_f32());
        let still = &mut self.still;
        chain.still(size, |size| {
            let [wide, high] = size.map(|it| it as f32);
            still.begin(size, if self.title.is_some() { [12, 13, 16] } else { [0; 3] });
            for it in &lines {
                still.line(&it.text, it.hand, it.em * high, vec2(wide / 2.0, it.at * high), [226, 226, 222], it.much);
            }
            still.pixels().to_vec()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_leaves_meanwhile_waits_for_what_he_lent() {
        let mut lent = Lent::new(1);
        let it = lent.lend();
        assert_eq!(lent.here(), None);
        let work = beside(move || (it + 1, ())).unwrap();
        assert_eq!(lent.after(Some(work)), Some(&mut 2));
        let _ = lent.lend();
        assert_eq!(lent.after(Some(beside(|| -> (i32, ()) { std::panic::resume_unwind(Box::new(())) }).unwrap())), None, "it is lost, and he still leaves");
    }

    #[test]
    fn it_says_soon_what_is_going_on_and_later_that_it_can_last() {
        let texts = |waits: &Waits, seconds| waits.lines(seconds).into_iter().map(|it| it.text).collect::<Vec<_>>();
        let start = Waits::new(Fonts::empty(), Some("A game".into()), "Getting ready");
        assert_eq!(texts(&start, 0.0), ["A game"]);
        assert_eq!(texts(&start, 3.0), ["A game", "Getting ready"]);
        assert_eq!(texts(&start, 20.0), ["A game", "Getting ready", LASTS]);
        // Between two scenes a short wait is only black, as the end of the one before.
        let between = Waits::new(Fonts::empty(), None, "Getting ready");
        assert_eq!(texts(&between, 1.0), [""; 0]);
        assert_eq!(texts(&between, 3.0), ["Getting ready"]);
    }

    #[test]
    fn what_was_lent_comes_back_from_its_thread() {
        let mut lent = Lent::new(vec![1]);
        let mut it = lent.lend();
        let work = beside(move || {
            it.push(2);
            it
        });
        lent.back(made(work.unwrap()));
        assert_eq!(*lent, [1, 2]);
    }
}
