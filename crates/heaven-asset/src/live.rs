//! Whatever is made out of files knows which, and is made again beside the game as soon as one of them changes.
//!
//! [`crate::trail`] hears every file that is opened. [`Live::open`] makes something and listens meanwhile, so nobody writes down
//! what it needs. One thread looks at all those files together. The game asks [`Live::take`] with every picture and gets the new one
//! when it is whole. When a file has a mistake in it, there is no new one, and [`Live::wrong`] says why.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

use anyhow::Result;

use crate::seen::{About, Seen};

/// Between two looks at the files that somebody writes, and so many of those between two looks at what is baked.
const LOOK: Duration = Duration::from_millis(100);
const BAKED: u32 = 8;
/// A file that somebody is still writing has a mistake in it. After this long it is a real one.
const SETTLES: Duration = Duration::from_millis(60);
const TRIES: u32 = 5;

/// What a file was when somebody opened it. None when it was not there. A folder is the names in it.
#[derive(Clone, Debug)]
pub enum Print {
    File(Seen),
    Folder(u64),
}

fn print(path: &Path) -> Print {
    Print::File(Seen::of(path))
}

impl Print {
    fn is_still(&self, path: &Path) -> bool {
        match self {
            Self::File(seen) => seen.is_still(path),
            Self::Folder(was) => *was == names_print(&names(path)),
        }
    }

    fn again(&self, path: &Path) -> Self {
        if matches!(self, Self::Folder(_)) { Self::Folder(names_print(&names(path))) } else { print(path) }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a.same(b),
            (Self::Folder(a), Self::Folder(b)) => a == b,
            _ => false,
        }
    }
}

fn names(folder: &Path) -> Vec<PathBuf> {
    crate::trace::count(crate::trace::Metric::LiveFolder);
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|it| it.path()).collect();
    all.sort();
    all
}

fn names_print(all: &[PathBuf]) -> u64 {
    let bytes = all.iter().flat_map(|it| it.as_os_str().as_encoded_bytes().iter().copied().chain([0]));
    bytes.fold(0xcbf2_9ce4_8422_2325, |sum, it| (sum ^ u64::from(it)).wrapping_mul(0x100_0000_01b3))
}

/// The files that something was made of, as they were then.
type Basis = BTreeMap<PathBuf, Print>;

thread_local! {
    /// Everything that is being made on this thread, one within the other.
    static MAKING: RefCell<Vec<Basis>> = const { RefCell::new(Vec::new()) };
}

fn hear(path: &Path, print: impl FnOnce() -> Print) {
    MAKING.with_borrow_mut(|all| {
        if all.is_empty() || all.iter().all(|it| it.contains_key(path)) {
            return;
        }
        let print = print();
        // What it was the first time counts, so that a change while somebody reads is one.
        all.iter_mut().for_each(|it| {
            if !it.contains_key(path) {
                it.insert(path.into(), print.clone());
            }
        });
    });
}

/// Somebody opens this file. [`crate::trail`] says so, and whoever opens one that no pack may have says it himself.
pub fn opens(path: &Path) {
    hear(path, || print(path));
}

/// Everything in a folder, by name. A file that comes or goes there is a change.
pub fn folder(path: &Path) -> Vec<PathBuf> {
    let all = names(path);
    hear(path, || Print::Folder(names_print(&all)));
    all
}

struct Watched {
    basis: Basis,
    changed: AtomicBool,
}

static WATCHED: Mutex<Vec<Weak<Watched>>> = Mutex::new(Vec::new());
static BEGUN: AtomicBool = AtomicBool::new(false);

fn watched() -> MutexGuard<'static, Vec<Weak<Watched>>> {
    WATCHED.lock().unwrap_or_else(|it| it.into_inner())
}

/// From now on somebody looks at the files. Without this nothing is ever new, as in a test or a packed game.
pub fn begin() {
    if !BEGUN.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            let mut round = 0u32;
            loop {
                std::thread::sleep(LOOK);
                look_at(round.is_multiple_of(BAKED));
                round = round.wrapping_add(1);
            }
        });
    }
}

/// Whether somebody looks at the files.
pub fn is_on() -> bool {
    BEGUN.load(Ordering::Relaxed)
}

/// What somebody works out of a file, for as long as that file stays as it is.
pub struct Kept<T>(LazyLock<Mutex<Known<T>>>);

type Known<T> = HashMap<PathBuf, (Print, Arc<T>)>;

impl<T> Kept<T> {
    #[expect(clippy::new_without_default, reason = "it only makes sense as a static")]
    pub const fn new() -> Self {
        Self(LazyLock::new(Mutex::default))
    }

    pub fn of(&self, path: &Path, work: impl FnOnce() -> Result<T>) -> Result<Arc<T>> {
        crate::trail::note(path);
        let now = print(path);
        let all = || self.0.lock().unwrap_or_else(|it| it.into_inner());
        if let Some((_, known)) = all().get(path).filter(|it| it.0.same(&now)) {
            return Ok(known.clone());
        }
        let made = Arc::new(work()?);
        all().insert(path.into(), (now, made.clone()));
        Ok(made)
    }
}

/// Looks at every file now.
pub fn look() {
    look_at(true);
}

fn look_at(baked: bool) {
    let all: Vec<Arc<Watched>> = {
        let mut list = watched();
        list.retain(|it| it.strong_count() > 0);
        list.iter().filter_map(Weak::upgrade).filter(|it| !it.changed.load(Ordering::Relaxed)).collect()
    };
    // Many things come out of the same file, and the disk is asked about it once.
    let mut known: HashMap<&Path, Option<About>> = HashMap::new();
    let mut folders: HashMap<&Path, u64> = HashMap::new();
    for it in &all {
        for (path, was) in &it.basis {
            // There are thousands of those, and nobody writes them by hand.
            if !baked && path.extension().is_some_and(|it| it == "heav") {
                continue;
            }
            let still = match was {
                Print::File(seen) => seen.is(path, *known.entry(path).or_insert_with(|| About::of(path))),
                Print::Folder(was) => *folders.entry(path).or_insert_with(|| names_print(&names(path))) == *was,
            };
            if !still {
                it.changed.store(true, Ordering::Release);
                break;
            }
        }
    }
}

/// Every file that somebody would notice a change in.
pub fn files() -> BTreeSet<PathBuf> {
    watched().iter().filter_map(Weak::upgrade).flat_map(|it| it.basis.keys().cloned().collect::<Vec<_>>()).collect()
}

fn heard<T>(work: impl FnOnce() -> T) -> (T, Arc<Watched>) {
    MAKING.with_borrow_mut(|all| all.push(Basis::new()));
    let made = work();
    let basis = MAKING.with_borrow_mut(Vec::pop).unwrap_or_default();
    let it = Arc::new(Watched { basis, changed: AtomicBool::new(false) });
    watched().push(Arc::downgrade(&it));
    (made, it)
}

/// Notices a change in the files of something that did not work, for whoever wants to try it again then.
pub struct Watch(Arc<Watched>);

impl Watch {
    /// Does this, and remembers every file that it opens.
    pub fn over<T>(work: impl FnOnce() -> T) -> (T, Self) {
        let (it, watched) = heard(work);
        (it, Self(watched))
    }

    /// Whether one of them is another one now, as soon as somebody looked. It costs nothing.
    pub fn changed(&self) -> bool {
        self.0.changed.load(Ordering::Acquire)
    }
}

type Make<T> = Arc<dyn Fn() -> Result<T> + Send + Sync>;

/// Something that follows its files.
pub struct Live<T> {
    make: Make<T>,
    watched: Arc<Watched>,
    coming: Option<Receiver<(Result<T>, Arc<Watched>)>>,
    /// What is wrong with the files as they lie on the disk now.
    pub wrong: Option<String>,
    /// The files that were different for the newest one.
    pub changed: BTreeSet<PathBuf>,
}

/// Makes it, and once more while somebody is still writing one of its files.
fn made<T>(make: &Make<T>) -> (Result<T>, Arc<Watched>) {
    for _ in 1..TRIES {
        let (it, watched) = heard(|| make());
        if it.is_ok() {
            return (it, watched);
        }
        std::thread::sleep(SETTLES);
        if watched.basis.iter().all(|(path, was)| matches!(was, Print::Folder(_)) || was.is_still(path)) {
            return (it, watched);
        }
    }
    heard(|| make())
}

impl<T: Send + 'static> Live<T> {
    /// Makes it here and now. `make` is called again, on a thread of its own, whenever one of the files it opened changes.
    pub fn open(make: impl Fn() -> Result<T> + Send + Sync + 'static) -> Result<(T, Self)> {
        let make: Make<T> = Arc::new(make);
        let (it, watched) = heard(|| make());
        Ok((it?, Self { make, watched, coming: None, wrong: None, changed: BTreeSet::new() }))
    }

    /// The new one, once it is whole. It never waits.
    pub fn take(&mut self) -> Option<T> {
        if self.coming.is_none() {
            if !self.watched.changed.load(Ordering::Acquire) {
                return None;
            }
            let (send, comes) = channel();
            let make = self.make.clone();
            std::thread::spawn(move || send.send(made(&make)));
            self.coming = Some(comes);
        }
        let (it, watched) = match self.coming.as_ref()?.try_recv() {
            Ok(it) => it,
            Err(TryRecvError::Empty) => return None,
            // It panicked, and the one that is there goes on until the next change.
            Err(TryRecvError::Disconnected) => {
                self.coming = None;
                self.wrong = Some("something in the data stops the game from reading it".into());
                let basis = self.watched.basis.iter().map(|(path, was)| (path.clone(), was.again(path))).collect();
                self.watched = Arc::new(Watched { basis, changed: AtomicBool::new(false) });
                crate::live::watched().push(Arc::downgrade(&self.watched));
                return None;
            }
        };
        self.coming = None;
        // A failed one may have stopped before it came to some files, so what changed adds up until one works.
        self.changed.extend(watched.basis.iter().filter(|(path, now)| self.watched.basis.get(*path).is_none_or(|was| !was.same(now))).map(|it| it.0.clone()));
        self.watched = watched;
        match it {
            Ok(it) => {
                self.wrong = None;
                Some(it)
            }
            Err(why) => {
                self.wrong = Some(format!("{why:#}"));
                None
            }
        }
    }

    /// The new one, here and now, for whoever has nobody look at the files all the time.
    pub fn now(&mut self) -> Result<Option<T>> {
        if self.watched.basis.iter().all(|(path, was)| was.is_still(path)) {
            return Ok(None);
        }
        // What failed is tried again the next time, so a mistake is told every time.
        let (it, watched) = heard(|| (self.make)());
        let it = it?;
        self.watched = watched;
        Ok(Some(it))
    }

    /// Makes it again here and now, whether something changed or not. For tests.
    pub fn again(&mut self) -> Result<T> {
        let (it, watched) = heard(|| (self.make)());
        self.watched = watched;
        it
    }

    /// Whether a new one is on its way.
    pub fn comes(&self) -> bool {
        self.coming.is_some() || self.watched.changed.load(Ordering::Relaxed)
    }

    /// Looks at the files now, and waits for the new one when there is one. For tests.
    pub fn wait(&mut self) -> Option<T> {
        look();
        let start = Instant::now();
        while self.comes() && start.elapsed() < Duration::from_secs(60) {
            if let Some(it) = self.take() {
                return Some(it);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context;

    use super::*;
    use crate::trail;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let it = std::env::temp_dir().join(format!("heaven-live-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&it).unwrap();
            Self(it)
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The numbers in every file of a folder.
    fn numbers(folder: &Path) -> Result<Vec<i32>> {
        self::folder(folder).iter().map(|it| trail::text(it)?.trim().parse().with_context(|| it.display().to_string())).collect()
    }

    #[test]
    fn it_is_made_again_when_one_of_its_files_changes() {
        let folder = Folder::new("again");
        folder.write("a", "1");
        folder.write("b", "20");
        let here = folder.0.clone();
        let (now, mut live) = Live::open(move || numbers(&here)).unwrap();
        assert_eq!(now, [1, 20]);
        assert!(live.wait().is_none(), "nothing changed");
        folder.write("b", "300");
        assert_eq!(live.wait().unwrap(), [1, 300]);
        assert_eq!(live.changed.iter().map(|it| it.file_name().unwrap().to_owned()).collect::<Vec<_>>(), ["b"]);
        // Another file is a change too, and so is one that goes.
        folder.write("c", "4");
        assert_eq!(live.wait().unwrap(), [1, 300, 4]);
        std::fs::remove_file(folder.0.join("a")).unwrap();
        assert_eq!(live.wait().unwrap(), [300, 4]);
    }

    #[test]
    fn a_mistake_says_which_file_and_the_last_one_stays() {
        let folder = Folder::new("mistake");
        folder.write("a", "1");
        folder.write("b", "2");
        let here = folder.0.clone();
        let (_, mut live) = Live::open(move || numbers(&here)).unwrap();
        folder.write("a", "one");
        assert!(live.wait().is_none());
        assert!(live.wrong.as_ref().unwrap().contains("a: invalid"), "{:?}", live.wrong);
        // Something else that changes meanwhile is there as soon as the mistake is gone.
        folder.write("b", "22");
        folder.write("a", "11");
        assert_eq!(live.wait().unwrap(), [11, 22]);
        assert!(live.wrong.is_none());
    }

    #[test]
    fn whoever_makes_two_things_at_once_hears_the_files_of_both() {
        let folder = Folder::new("both");
        folder.write("a", "1");
        let path = folder.0.join("a");
        let (_, outer) = heard(|| {
            let (_, inner) = heard(|| trail::text(&path).unwrap());
            assert!(inner.basis.contains_key(&path));
        });
        assert!(outer.basis.contains_key(&path));
        assert!(files().contains(&path));
    }
}
