//! The pause screen and everything behind it: how the picture and the sound are, and which key does what. It stands in front of
//! a scene and of the world alike, and needs neither a window nor a card. What only the program can do goes back as a [`Wish`].

use std::{
    cmp::Reverse,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
};

use glam::{Vec2, vec2};
use heaven_asset::{Hand, Part, Photo, Rect, Stroke};

use crate::{
    game::{Key, Wish},
    ink::{BONE, INK, Pen, ROSE, SILVER, stand, with},
    keys::{Does, Signs},
    pad::{Button, Make},
    saves::{self, Kept, Lies, SLOTS, Shelf, Slot},
    screen::wrap,
    settings::{Captions, LEAST, Levels, Looks, Picture, STEPS, Settings, Smooth, Turns},
    sound,
};

/// A page behind the pause screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaf {
    Pause,
    Picture,
    Sizes,
    Sound,
    Controls,
    Keys,
    Pad,
    Games,
    /// What he can do with this one.
    Game(Slot),
    /// Whether he is sure.
    Sure(Sure),
}

/// Something that cannot be taken back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sure {
    Over(Slot),
    Away(Slot),
    Load(Slot),
    New,
}

impl Leaf {
    fn title(self) -> &'static str {
        match self {
            Self::Pause => &heaven_asset::app().name,
            Self::Picture => "Picture",
            Self::Sizes => "Resolution",
            Self::Sound => "Sound",
            Self::Controls => "Controls",
            Self::Keys => "Keys",
            Self::Pad => "Controller",
            Self::Games => "Saved games",
            Self::Game(slot) => named(slot),
            Self::Sure(_) => "Are you sure?",
        }
    }
}

/// What the card and the screen can do. The program says so.
#[derive(Clone, Debug, PartialEq)]
pub struct Can {
    /// The card has the network of NVIDIA.
    pub network: bool,
    /// The screen that the window is on, in pixels.
    pub screen: [u32; 2],
    /// How large the picture is now.
    pub now: [u32; 2],
    /// The controller that is there.
    pub pad: Option<Make>,
}

impl Default for Can {
    fn default() -> Self {
        Self { network: true, screen: [1920, 1080], now: [1920, 1080], pad: None }
    }
}

/// Seconds that a new picture stays when he does not say that it is good.
pub const TRIES: f32 = 10.0;
/// One that F11 made is good after so many of them, because he does not have to look for the way back.
const QUIET: f32 = 2.0;
/// Until the first new picture is on the screen each moment counts for no more than this, in seconds. Then a card that builds
/// something for ten seconds is not mistaken for one that shows nothing.
const HITCH: f32 = 1.0;

/// What a row does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Resume,
    Captions,
    Alone,
    Open(Leaf),
    Quit,
    Quality,
    Smooth,
    Full,
    Steady,
    Size([u32; 2]),
    Inside(u32),
    Loud(sound::Part, bool),
    Speed(Turner),
    Over(Turner),
    Key(Does),
    /// Only something to read.
    Reads,
    Slot(Slot),
    Save(Slot),
    /// Does it, or asks first when he would lose something.
    Load(Slot),
    New,
    Sure(Sure),
    No,
    /// Everything on this page as it was made.
    Standard,
    /// The new picture is good, or not.
    Good,
    Bad,
}

/// How a slot is called.
fn named(slot: Slot) -> &'static str {
    match slot {
        Slot::Auto(_) => "Autosave",
        Slot::Own(number) => ["Slot 1", "Slot 2", "Slot 3", "Slot 4", "Slot 5", "Slot 6"][(number.max(1) - 1) % SLOTS],
    }
}

/// What turns his view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Turner {
    Mouse,
    Stick,
}

/// What stands behind the name of a row.
enum Value {
    None,
    Words(String),
    /// One of a few, which left and right change.
    One(String),
    Level(u8),
    Key(String),
}

struct Row {
    text: String,
    value: Value,
    /// One or two sentences for whoever stands on it.
    help: String,
    act: Act,
    /// Something is not right here.
    wrong: bool,
    /// There is nothing here yet.
    faint: bool,
}

impl Row {
    fn new(text: impl Into<String>, value: Value, act: Act, help: impl Into<String>) -> Self {
        Self { text: text.into(), value, help: help.into(), act, wrong: false, faint: false }
    }
}

/// What a key did to the pages.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Turned {
    Stays,
    /// The game goes on.
    Shut,
    Wish(Wish),
}

/// A new picture that is only kept when he says that it is good.
struct Trial {
    before: Looks,
    left: f32,
    /// Seconds without a new picture. None since there was one.
    waits: Option<f32>,
    /// He is not asked, and it only goes back when it does not work.
    quiet: bool,
    /// Keep it, or go back.
    chosen: usize,
}

/// Where a row was in the last picture.
struct Spot {
    rect: Rect,
    row: usize,
    /// From where to where its steps stand.
    steps: Option<[f32; 2]>,
}

pub struct Menu {
    pub settings: Settings,
    pub can: Can,
    home: PathBuf,
    /// The pages that are open, each with the row that is chosen. Nothing when the game goes on.
    open: Vec<(Leaf, usize)>,
    trial: Option<Trial>,
    /// The program makes that picture ready, which can take seconds the first time.
    pub busy: bool,
    /// The next key that he presses is for this.
    waits: Option<Does>,
    /// What went wrong, until he does something else.
    says: String,
    spots: Vec<Spot>,
    /// He changed how loud this is, and wants to hear it.
    pub heard: Option<sound::Part>,
    /// The controller he played with last. None when that was a key or the mouse.
    pub pad: Option<Make>,
    /// The answers, stops or things that a controller goes through.
    pub list: List,
    pub shelf: Shelf,
    /// What lay in every slot when he looked.
    games: Vec<(Slot, Lies)>,
    /// Seconds that he played this game, since it was last written down, and since he saved or loaded it himself.
    pub played: f64,
    pub since: f64,
    loose: f64,
    /// When this game was new, as in [`Kept::began`].
    pub began: u64,
    disk: Disk,
    /// The program just began with the game that he played last, and this says which one. None once he plays.
    comes: Option<(String, String)>,
    /// Why the next scene does not open. The one that is over stays on until it does.
    stopped: Option<String>,
    /// What went wrong, for the log.
    pub notes: Vec<String>,
}

/// What there is of this game on the disk, and so when it has to keep itself again.
enum Disk {
    /// He opened it, and nothing came of it yet that is worth an autosave.
    Opened,
    /// Another scene began, and the game keeps itself in the picture that is so many further.
    Comes(u32),
    /// It is there or on its way.
    Kept,
    /// It could not keep itself. `left` seconds that still stands over the picture. `told` when he knows that he loses it by quitting.
    Lost { why: String, left: f32, told: bool },
}

/// Seconds that he reads over the picture that the game could not keep itself.
const TOLD: f32 = 12.0;
/// Pictures of a new scene before the game keeps itself, so that the one beside it shows that scene, and not its first grain.
const SETTLES: u32 = 10;

/// Whoever played longer than this since his own last save is asked before he loses it, in seconds.
const LOOSE: f64 = 60.0;
/// Seconds of play after which the game keeps itself when he quits, after which it does so in a game that he only opened, and after which
/// it does when he pauses.
const SHORT: f64 = 5.0;
const OPENED: f64 = 60.0;
const PAUSES: f64 = 60.0;

/// Which of the numbers on the screen a controller stands on.
#[derive(Clone, Debug, Default)]
pub struct List {
    name: String,
    count: usize,
    at: usize,
    /// Seconds that it has been there.
    age: f32,
    /// Somebody goes through it with a controller.
    used: bool,
    /// Or with the arrows or the wheel, because there are more things than numbers.
    moves: bool,
}

/// Nobody picks something from a list that he cannot have read, for instance because he wanted to go past a line. In seconds.
const READS: f32 = 0.35;

impl List {
    /// What there is to pick in this picture, by a name that only it has.
    pub fn show(&mut self, name: &str, count: usize, seconds: f32) {
        if self.name != name || count == 0 {
            (self.name, self.at, self.age, self.moves) = (name.into(), 0, 0.0, false);
        }
        (self.count, self.at) = (count, self.at.min(count.saturating_sub(1)));
        self.age += seconds;
    }

    pub fn step(&mut self, by: i64) {
        if self.count == 0 {
            return;
        }
        // With keys nothing is chosen yet, so the first step lands on an end and passes nothing.
        let from = if self.used || self.moves { self.at as i64 } else { i64::from(by < 0) - 1 };
        self.moves = !self.used;
        self.at = (from + by).rem_euclid(self.count as i64) as usize;
    }

    /// The number that is chosen, from 1, or 0 when it is too early to pick. None when there is nothing, or he only uses his numbers.
    pub fn picks(&self) -> Option<usize> {
        (self.stands() > 0).then(|| if self.age < READS { 0 } else { self.at + 1 })
    }

    /// The number that he stands on, from 1, and 0 for nobody.
    fn stands(&self) -> usize {
        if (self.used || self.moves) && self.count > 0 { self.at + 1 } else { 0 }
    }
}

const SIZES: [[u32; 2]; 9] = [[1280, 720], [1600, 900], [1920, 1080], [2560, 1080], [2560, 1440], [3440, 1440], [3840, 1600], [3840, 2160], [5120, 1440]];
const SHARES: [(u32, &str); 4] = [
    (100, "The full resolution of your screen."),
    (75, "75% of the width of your screen. Softer and faster."),
    (67, "67% of the width of your screen. Softer and faster."),
    (50, "50% of the width of your screen. The softest and the fastest."),
];

fn size_of([width, height]: [u32; 2]) -> String {
    format!("{width} x {height}")
}

fn on(yes: bool) -> Value {
    Value::One(if yes { "On" } else { "Off" }.into())
}

fn quality(picture: Picture) -> &'static str {
    match picture {
        Picture::Low => "Low",
        Picture::Normal => "Medium",
        Picture::High => "High",
    }
}

/// One further or one back in a list, and around at its ends.
fn next<T: Copy + PartialEq>(all: &[T], now: T, by: i64) -> T {
    let at = all.iter().position(|it| *it == now).unwrap_or(0) as i64;
    all[(at + by).rem_euclid(all.len() as i64) as usize]
}

impl Menu {
    pub fn new(home: &Path) -> Self {
        Self {
            settings: Settings::open(home),
            can: Can::default(),
            home: home.into(),
            open: Vec::new(),
            trial: None,
            busy: false,
            waits: None,
            says: String::new(),
            spots: Vec::new(),
            heard: None,
            pad: None,
            list: List::default(),
            shelf: Shelf::new(home),
            games: Vec::new(),
            played: 0.0,
            since: 0.0,
            loose: 0.0,
            began: saves::stamp(),
            disk: Disk::Opened,
            comes: None,
            stopped: None,
            notes: Vec::new(),
        }
    }

    /// He takes this controller in his hands, or puts it away for the keys and the mouse.
    pub fn holds(&mut self, pad: Option<Make>) {
        (self.pad, self.list.used) = (pad, pad.is_some());
    }

    /// How everything to press is called now.
    pub fn signs(&self) -> Signs<'_> {
        Signs { keys: &self.settings.keys, pad: self.pad, picked: self.list.stands() }
    }

    pub fn is_open(&self) -> bool {
        !self.open.is_empty()
    }

    pub fn show(&mut self, leaf: Leaf) {
        self.open = if leaf == Leaf::Pause { vec![(leaf, 0)] } else { vec![(Leaf::Pause, 0), (leaf, 0)] };
        if leaf == Leaf::Games {
            self.browse();
        }
        self.says = self.lost().unwrap_or_default();
    }

    fn shut(&mut self) {
        self.open.clear();
        self.waits = None;
        self.comes = None;
    }

    /// Looks what is kept on this computer.
    fn browse(&mut self) {
        self.shelf.wait();
        let own = (1..=SLOTS).map(Slot::Own);
        let mut autos: Vec<_> = Slot::autos().map(|it| (it, self.shelf.look(it))).filter(|it| it.1 != Lies::Nothing).collect();
        // What is wrong comes first, for whoever is told so when the game opens, and then the newest.
        autos.sort_by_key(|it| if let Lies::Game(kept) = &it.1 { (1, Reverse(kept.at)) } else { (0, Reverse(0)) });
        if autos.is_empty() {
            autos.push((Slot::Auto(1), Lies::Nothing));
        }
        self.games = autos.into_iter().chain(own.map(|it| (it, self.shelf.look(it)))).collect();
    }

    /// Whether there is anything to go on with.
    pub fn has_games(&self) -> bool {
        Slot::autos().chain((1..=SLOTS).map(Slot::Own)).any(|it| matches!(self.shelf.look(it), Lies::Game(_)))
    }

    fn lies(&self, slot: Slot) -> &Lies {
        self.games.iter().find(|it| it.0 == slot).map_or(&Lies::Nothing, |it| &it.1)
    }

    /// Seconds of play went by.
    pub fn plays(&mut self, seconds: f64) {
        if let Disk::Lost { told, .. } = &mut self.disk {
            *told = false;
        }
        (self.played, self.since, self.loose) = (self.played + seconds, self.since + seconds, self.loose + seconds);
    }

    /// The game was kept in this slot because he asked for it, or could not be.
    pub fn saved(&mut self, slot: Slot, went: anyhow::Result<()>) {
        self.browse();
        self.open.retain(|it| matches!(it.0, Leaf::Pause | Leaf::Games));
        self.says = match went {
            Ok(()) => {
                (self.since, self.loose, self.disk) = (0.0, 0.0, Disk::Kept);
                "Saved.".into()
            }
            Err(why) => format!("This could not be saved, and what was there is still there. {why:#}"),
        };
        let at = self.games.iter().position(|it| it.0 == slot).map(|it| it + self.first());
        if let (Some(at), Some((_, chosen))) = (at, self.open.last_mut()) {
            *chosen = at;
        }
    }

    /// He plays another game from here on, which has [`Kept::played`] and [`Kept::began`].
    pub fn begins(&mut self, played: f64, began: u64) {
        // What still goes wrong is about the game that he leaves.
        self.listens();
        (self.played, self.began, self.since, self.loose) = (played, began, 0.0, 0.0);
        (self.disk, self.stopped) = (Disk::Opened, None);
        self.shut();
    }

    /// The next scene of the same game began.
    pub fn goes_on(&mut self) {
        self.listens();
        (self.disk, self.stopped) = (Disk::Comes(SETTLES), None);
    }

    /// Another picture comes. True when the game has to keep itself before it, because the scene that began looks as it should now.
    pub fn settles(&mut self) -> bool {
        let Disk::Comes(left) = &mut self.disk else { return false };
        *left = left.saturating_sub(1);
        *left == 0
    }

    /// The next scene does not open. The page says why, and he can try again or quit. Whatever brings him back to the game tries again too.
    pub fn stops(&mut self, why: &str) {
        let why = format!("The next part of the game does not open. {why}");
        self.show(Leaf::Games);
        self.says.clone_from(&why);
        self.stopped = Some(why);
    }

    /// Whether the next scene does not open, and he reads why. It begins when he has seen that and not before.
    pub fn holds_back(&self) -> bool {
        self.is_open() && self.stopped.is_some()
    }

    /// So many rows on the page of the games come before the first game.
    fn first(&self) -> usize {
        if self.stopped.is_some() { 2 } else { 0 }
    }

    /// The game keeps itself while it goes on, and [`Self::hears`] says later how that went.
    pub fn keeps_itself(&mut self, kept: Kept, picture: Option<Photo>) {
        self.listens();
        self.shelf.keeps_itself(kept, picture);
        self.kept();
    }

    /// The game kept itself, or will have soon. Once that went wrong it first has to go well again.
    pub fn kept(&mut self) {
        self.since = 0.0;
        if !matches!(self.disk, Disk::Lost { .. }) {
            self.disk = Disk::Kept;
        }
    }

    /// Whether the game is still on its way to the disk.
    pub fn is_keeping(&self) -> bool {
        self.shelf.is_busy()
    }

    /// Listens how the game kept itself, and he reads why when it could not. Call it for every picture.
    pub fn hears(&mut self) {
        let Some(went) = self.shelf.hears() else { return };
        let was = self.lost();
        match went {
            Ok(()) if was.is_some() => {
                self.disk = Disk::Kept;
                // What he read is not so any more.
                if was.as_ref() == Some(&self.says) {
                    self.says.clear();
                }
            }
            Ok(()) => {}
            Err(why) => {
                let (why, told) = (format!("The game could not save itself. {why:#}"), matches!(self.disk, Disk::Lost { told: true, .. }));
                self.notes.push(why.clone());
                self.disk = Disk::Lost { why, left: TOLD, told };
                if self.is_open() {
                    self.says = self.lost().unwrap_or_default();
                }
            }
        }
    }

    /// The same, and waits until it is known.
    pub fn listens(&mut self) {
        self.shelf.wait();
        self.hears();
    }

    /// What he reads on a page when the game could not keep itself.
    fn lost(&self) -> Option<String> {
        let Disk::Lost { why, told, .. } = &self.disk else { return None };
        Some(if *told { format!("{}. Quit again to leave without saving.", why.trim_end_matches('.')) } else { why.clone() })
    }

    /// What stands over the picture while no page is open.
    pub fn notice(&self) -> Option<&str> {
        match &self.disk {
            Disk::Lost { why, left, .. } if *left > 0.0 && !self.is_open() => Some(why),
            _ => None,
        }
    }

    /// He quits, and the game just began to keep itself. False when that fails and he does not know yet. Then a page tells him, and he can
    /// quit again.
    pub fn leaves(&mut self) -> bool {
        self.listens();
        let Disk::Lost { told: told @ false, .. } = &mut self.disk else { return true };
        *told = true;
        self.show(Leaf::Pause);
        false
    }

    /// Whether the game keeps itself when he quits. Somebody who only opened it to look keeps what he had.
    pub fn is_new(&self) -> bool {
        match self.disk {
            Disk::Opened => self.since > OPENED,
            Disk::Kept => self.since > SHORT,
            Disk::Comes(_) | Disk::Lost { .. } => true,
        }
    }

    /// Whether it does when he pauses. While he reads why he cannot go on or what he loses, nothing else comes in its place.
    pub fn is_due(&self) -> bool {
        match self.disk {
            _ if self.holds_back() => false,
            Disk::Lost { told, .. } => !told,
            _ => self.since > PAUSES,
        }
    }

    /// He comes back to this game, which waits behind the first page until he goes on.
    pub fn welcomes(&mut self, kept: &Kept) {
        self.begins(kept.played, kept.began);
        self.show(Leaf::Pause);
        self.comes = Some((kept.place.clone(), about(kept).replace("   ", ". ")));
    }

    /// A game does not open, and the one that was on goes on.
    pub fn refuses(&mut self, why: &str) {
        self.open.retain(|it| matches!(it.0, Leaf::Pause | Leaf::Games));
        self.says = why.into();
    }

    pub fn leaf(&self) -> Option<Leaf> {
        self.open.last().map(|it| it.0)
    }

    /// Whether the next key is one that he puts something on. It goes to [`Self::caught`] and nowhere else.
    pub fn waits(&self) -> bool {
        self.waits.is_some()
    }

    /// The key he pressed for it. Escape leaves everything as it was.
    pub fn caught(&mut self, code: &str) {
        let Some(does) = self.waits.take() else { return };
        self.says.clear();
        if code != "Escape" {
            if let Err(why) = self.settings.keys.set(does, code) {
                self.says = why.into();
                self.waits = Some(does);
            }
        }
        self.keep();
    }

    /// Writes down what he chose. A picture that he still tries is not in it, so after a crash the old one is back.
    pub fn keep(&mut self) {
        let mut settings = self.settings.clone();
        if let Some(trial) = &self.trial {
            settings.looks = trial.before;
        }
        if let Err(why) = settings.keep(&self.home) {
            self.says = format!("Your settings could not be saved: {why:#}");
        }
    }

    /// Something else about the picture. It is there at once, and asks whether it is good.
    fn looks(&mut self, looks: Looks) -> Turned {
        if looks == self.settings.looks {
            return Turned::Stays;
        }
        let before = self.trial.take().map_or(self.settings.looks, |it| it.before);
        self.settings.looks = looks;
        self.trial = Some(Trial { before, left: TRIES, waits: Some(0.0), quiet: false, chosen: 0 });
        Turned::Wish(Wish::Picture)
    }

    /// F11 fills the screen, and brings the window back. It asks nothing, because F11 is the way back as well, but it is only
    /// remembered once it has worked.
    pub fn fill(&mut self) -> Wish {
        let (before, quiet) = self.trial.take().map_or((self.settings.looks, true), |it| (it.before, it.quiet));
        self.settings.looks.full ^= true;
        self.trial = Some(Trial { before, left: TRIES, waits: Some(0.0), quiet, chosen: 0 });
        Wish::Picture
    }

    /// The picture that he is asked about.
    fn asked(&self) -> Option<&Trial> {
        self.trial.as_ref().filter(|it| !it.quiet)
    }

    /// Whether he tries a new picture now.
    pub fn tries(&self) -> bool {
        self.asked().is_some()
    }

    /// The first picture as he wants it is on the screen, so from here on his seconds count.
    pub fn shown(&mut self) {
        if let Some(trial) = &mut self.trial {
            if trial.waits.take().is_some() {
                // Making it took no time of his, and that is in the seconds that come next.
                trial.left = f32::INFINITY;
            }
        }
    }

    /// Seconds of the wall went by. A picture that nobody called good goes back, and then the program has to know.
    pub fn pass(&mut self, seconds: f32) -> Option<Wish> {
        if let (Disk::Lost { left, .. }, true) = (&mut self.disk, self.open.is_empty()) {
            *left -= seconds.min(HITCH);
        }
        let trial = self.trial.as_mut()?;
        if let Some(waits) = &mut trial.waits {
            *waits += seconds.min(HITCH);
            return (*waits >= TRIES).then(|| self.back());
        }
        trial.left = if trial.left.is_finite() { trial.left - seconds } else { TRIES };
        if trial.quiet && trial.left <= TRIES - QUIET {
            self.trial = None;
            self.keep();
            return None;
        }
        (trial.left <= 0.0).then(|| self.back())
    }

    /// He dragged the edge of the window, or his desktop gave it another size. From there a choice begins and to there it goes back.
    pub fn sized(&mut self, window: [u32; 2]) {
        if !self.settings.looks.full {
            self.settings.looks.window = window;
        }
    }

    /// A number for what is in front of him now, so that whoever holds something down can see that it changed.
    pub fn page(&self) -> u64 {
        let mut sum = DefaultHasher::new();
        (self.open.iter().map(|it| format!("{:?}", it.0)).collect::<Vec<_>>(), self.tries(), self.busy, self.waits(), &self.list.name).hash(&mut sum);
        sum.finish()
    }

    /// The new picture does not work here. True when the old one is back, and false when there was no new one.
    pub fn fails(&mut self, why: &str) -> bool {
        let tried = self.trial.is_some();
        if tried {
            self.back();
            self.says = format!("This does not work on your computer, so the old settings are back. {why}");
        }
        tried
    }

    fn back(&mut self) -> Wish {
        if let Some(trial) = self.trial.take() {
            self.settings.looks = trial.before;
        }
        self.keep();
        Wish::Picture
    }

    fn rows(&self) -> Vec<Row> {
        let settings = &self.settings;
        let looks = &settings.looks;
        if self.asked().is_some() && self.busy {
            return vec![Row::new("One moment", Value::None, Act::Reads, "Your graphics card gets this ready. The first time can take a few seconds.")];
        }
        if let Some(trial) = self.asked() {
            let left = trial.left.clamp(0.0, TRIES).ceil();
            let help = format!("Reverting in {left} second{}.", if left == 1.0 { "" } else { "s" });
            return vec![Row::new("Keep changes", Value::None, Act::Good, help.clone()), Row::new("Revert", Value::None, Act::Bad, help)];
        }
        let Some(leaf) = self.leaf() else { return Vec::new() };
        let words = |it: &str| Value::Words(it.into());
        match leaf {
            Leaf::Pause => {
                let mut rows = vec![
                    match &self.comes {
                        Some((place, about)) => Row::new("Continue", words(place), Act::Resume, about.clone()),
                        None => Row::new("Resume", Value::None, Act::Resume, ""),
                    },
                    Row::new("Subtitles", Value::Words(format!("{:?}", settings.captions)), Act::Captions, ""),
                    Row::new("Hints", on(!settings.alone), Act::Alone, "Thoughts and glances when you do not know where to go."),
                    Row::new("Picture", Value::Words(quality(looks.picture).into()), Act::Open(Leaf::Picture), ""),
                    Row::new(
                        "Sound",
                        Value::Words(if settings.sound.whole == 0 { "Off".into() } else { percent(settings.sound.whole) }),
                        Act::Open(Leaf::Sound),
                        "",
                    ),
                    Row::new("Controls", Value::None, Act::Open(Leaf::Controls), ""),
                    Row::new("Saved games", Value::None, Act::Open(Leaf::Games), ""),
                    Row::new("Quit", Value::None, Act::Quit, ""),
                ];
                if self.comes.is_some() {
                    rows.insert(1, Row::new("New game", Value::None, Act::New, "Start from the beginning."));
                }
                rows
            }
            Leaf::Picture => {
                let says = match looks.picture {
                    Picture::Low => "Renders a quarter of the pixels and upscales the rest. For slower graphics cards.",
                    Picture::Normal => "Renders almost half of the pixels and upscales the rest.",
                    Picture::High => "Renders every pixel. The finest cloth and leather, for fast graphics cards.",
                };
                let mut rows = vec![
                    Row::new("Full screen", on(looks.full), Act::Full, "F11 switches at any moment."),
                    Row::new(
                        "Resolution",
                        Value::Words(size_of(self.can.now)),
                        Act::Open(Leaf::Sizes),
                        if looks.full { "Lower is faster and less sharp." } else { "The size of the window. You can also drag its edge." },
                    ),
                    Row::new("Quality", Value::One(quality(looks.picture).into()), Act::Quality, says),
                ];
                // Only what this card can do.
                if self.can.network {
                    let (name, help) = match looks.smooth {
                        Smooth::Best => ("NVIDIA DLSS", "Upscaling by your NVIDIA card. The sharpest and calmest picture."),
                        Smooth::Own => ("Built in", "Upscaling by the game itself. Try it when DLSS gives you trouble."),
                    };
                    rows.push(Row::new("Upscaling", Value::One(name.into()), Act::Smooth, help));
                }
                rows.push(Row::new("V-Sync", on(looks.steady), Act::Steady, "Prevents tearing. Turn it off for the lowest delay."));
                rows.push(Row::new("Reset to default", Value::None, Act::Standard, "Resets everything on this page."));
                rows
            }
            Leaf::Sizes => self
                .sizes()
                .into_iter()
                .map(|(size, act, help)| Row::new(size_of(size), if size == self.can.now { words("Current") } else { Value::None }, act, help))
                .collect(),
            Leaf::Sound => {
                let row = |text: &str, level: u8, part, whole, help: &str| Row::new(text, Value::Level(level), Act::Loud(part, whole), help);
                let sound = &settings.sound;
                vec![
                    row("Master volume", sound.whole, sound::Part::Voices, true, "How loud the whole game is."),
                    row(
                        "Voices",
                        sound.voices,
                        sound::Part::Voices,
                        false,
                        "Whoever speaks. The Opening is one recording, so it only follows the master volume.",
                    ),
                    row("Music", sound.music, sound::Part::Music, false, "Records and speakers in the shops."),
                    row("Effects", sound.effects, sound::Part::Effects, false, "Rain, rooms, steps, doors and chains."),
                    Row::new("Reset to default", Value::None, Act::Standard, "Sets every volume to 100%."),
                ]
            }
            Leaf::Controls => vec![
                Row::new(
                    "Key bindings",
                    Value::Words(if settings.keys.is_standard() { "Default" } else { "Custom" }.into()),
                    Act::Open(Leaf::Keys),
                    "Choose which key does what.",
                ),
                match self.can.pad.or(self.pad) {
                    Some(make) => Row::new("Controller", Value::Words(make.name().into()), Act::Open(Leaf::Pad), "What each of its buttons does."),
                    None => Row::new("Controller", words("Not connected"), Act::Reads, "Plug one in and press a button. The words in the game follow it."),
                },
                Row::new("Mouse sensitivity", Value::Level(settings.mouse.speed), Act::Speed(Turner::Mouse), "How far you turn when you move the mouse."),
                Row::new("Invert mouse", on(settings.mouse.over), Act::Over(Turner::Mouse), "Up looks down and down looks up, as in a plane."),
                Row::new("Stick sensitivity", Value::Level(settings.stick.speed), Act::Speed(Turner::Stick), "How fast you turn with the right stick."),
                Row::new("Invert stick", on(settings.stick.over), Act::Over(Turner::Stick), "Up looks down and down looks up, as in a plane."),
                Row::new("Reset to default", Value::None, Act::Standard, "Resets the mouse and the sticks. Your key bindings stay."),
            ],
            Leaf::Pad => {
                let make = self.can.pad.or(self.pad).unwrap_or(Make::Xbox);
                let row = |text: &str, key: &str| Row::new(text, Value::Key(key.into()), Act::Reads, "");
                let button = |text: &str, it: Button| row(text, make.label(it));
                vec![
                    row("Move", "Left stick"),
                    row("Look", "Right stick"),
                    button("Interact, select", Button::Yes),
                    button("Close, back", Button::No),
                    row("Choose an answer", "D-pad"),
                    button("Run", Button::LeftTrigger),
                    button("Jump", Button::RightShoulder),
                    button("Crouch", Button::LeftShoulder),
                    button("Pause", Button::Start),
                ]
            }
            Leaf::Games => {
                let mut rows: Vec<Row> = self
                    .games
                    .iter()
                    .map(|(slot, lies)| {
                        let (says, help) = match lies {
                            Lies::Nothing if matches!(slot, Slot::Auto(_)) => {
                                ("Empty", "The game saves itself here after a scene, in a new place, when you pause and when you quit.")
                            }
                            Lies::Nothing => ("Empty", "Save your game here."),
                            Lies::Game(kept) => (kept.place.as_str(), ""),
                            Lies::Wrong(wrong) => (
                                match wrong {
                                    saves::Wrong::Newer => "Newer version",
                                    saves::Wrong::Broken => "Damaged",
                                    saves::Wrong::Denied => "No permission",
                                },
                                wrong.says(),
                            ),
                        };
                        let act = match (slot, lies) {
                            (Slot::Auto(_), Lies::Nothing) | (_, Lies::Wrong(saves::Wrong::Denied)) => Act::Reads,
                            (_, Lies::Nothing) => Act::Save(*slot),
                            _ => Act::Slot(*slot),
                        };
                        Row { faint: *lies == Lies::Nothing, ..Row::new(named(*slot), words(says), act, help) }
                    })
                    .collect();
                rows.push(Row::new("New game", Value::None, Act::New, "Start from the beginning. Your saved games stay."));
                if let Some(why) = &self.stopped {
                    let first = [Row::new("Try again", Value::None, Act::Resume, why.clone()), Row::new("Quit", Value::None, Act::Quit, "")];
                    rows.splice(0..0, first);
                }
                rows
            }
            Leaf::Game(slot) => {
                let mut rows = Vec::new();
                let mut wrong = "";
                match self.lies(slot) {
                    Lies::Game(_) => rows.push(Row::new("Load", Value::None, Act::Load(slot), "")),
                    Lies::Wrong(it) => wrong = it.says(),
                    Lies::Nothing => {}
                }
                if let Slot::Own(_) = slot {
                    rows.push(Row::new("Overwrite", Value::None, Act::Sure(Sure::Over(slot)), wrong));
                }
                {
                    rows.push(Row::new("Delete", Value::None, Act::Sure(Sure::Away(slot)), wrong));
                }
                rows
            }
            Leaf::Sure(sure) => {
                let lost = format!("You played {} since your last save. You lose that progress.", saves::lasted(self.loose));
                let (yes, act, help) = match sure {
                    Sure::Over(slot) => ("Overwrite", Act::Save(slot), "The save in this slot is replaced for good.".into()),
                    Sure::Away(slot) => (
                        "Delete",
                        Act::Sure(sure),
                        if matches!(slot, Slot::Auto(_)) { "The game makes a new one at the next autosave.".into() } else { "This cannot be undone.".into() },
                    ),
                    Sure::Load(_) => ("Load", Act::Sure(sure), lost),
                    Sure::New if self.comes.is_some() => {
                        ("New game", Act::Sure(sure), "The next autosaves are of the new game. What you saved in a slot yourself stays.".into())
                    }
                    Sure::New => ("New game", Act::Sure(sure), lost),
                };
                vec![Row::new("Cancel", Value::None, Act::No, help.clone()), Row::new(yes, Value::None, act, help)]
            }
            Leaf::Keys => {
                let keys = &settings.keys;
                let mut rows: Vec<Row> = Does::ALL
                    .into_iter()
                    .map(|does| {
                        let clashes = keys.clashes(does);
                        let key = if self.waits == Some(does) { "...".into() } else { keys.name(keys.key(does)) };
                        let help = if self.waits == Some(does) {
                            "Press the new key. Esc cancels.".into()
                        } else if let [other, ..] = clashes[..] {
                            format!("{} is already used for {:?}. Both happen when you press it, so change one of them.", key, other.says())
                        } else {
                            "Select it, then press the new key or mouse button.".to_owned()
                        };
                        Row { wrong: !clashes.is_empty(), ..Row::new(does.says(), Value::Key(key), Act::Key(does), help) }
                    })
                    .collect();
                rows.push(Row::new(
                    "Reset to default",
                    Value::None,
                    Act::Standard,
                    "Resets every key. The arrow keys also move you, 1 to 9 answer, and Esc pauses.",
                ));
                rows
            }
        }
    }

    /// What stands on the page now: its title, every row with its words and its value, the one that is chosen, and the line below them.
    pub fn reads(&self) -> Option<(String, Vec<(String, String)>, usize, String)> {
        let value = |it: Value| match it {
            Value::None => String::new(),
            Value::Words(it) | Value::One(it) | Value::Key(it) => it,
            Value::Level(it) => it.to_string(),
        };
        let title = if self.tries() { "Keep changes?" } else { self.leaf()?.title() };
        let at = self.asked().map(|it| it.chosen).or(self.open.last().map(|it| it.1)).unwrap_or(0);
        let rows = self.rows();
        let help = rows.get(at).map(|it| it.help.clone()).unwrap_or_default();
        let says = if self.says.is_empty() { help } else { self.says.clone() };
        Some((title.into(), rows.into_iter().map(|it| (it.text, value(it.value))).collect(), at, says))
    }

    /// The sizes that he can choose here, with what each of them means.
    fn sizes(&self) -> Vec<([u32; 2], Act, String)> {
        let (looks, screen) = (&self.settings.looks, self.can.screen);
        if looks.full {
            let inside = |share: u32| Looks { inside: share, ..*looks }.inside(screen);
            let mut all: Vec<_> = SHARES.into_iter().map(|(share, help)| (inside(share), Act::Inside(share), help.to_owned())).collect();
            all.dedup_by_key(|it| it.0);
            return all;
        }
        let fits = |it: &[u32; 2]| it[0] <= screen[0] && it[1] <= screen[1];
        let mut all: Vec<[u32; 2]> = SIZES.into_iter().filter(fits).collect();
        if all.is_empty() {
            all.push(LEAST);
        }
        all.into_iter()
            .map(|it| (it, Act::Size(it), if it == screen { "The resolution of your screen." } else { "The size of the window." }.to_owned()))
            .collect()
    }

    /// The row that is chosen, on the page or in the question that is on.
    fn cursor(&mut self) -> Option<&mut usize> {
        let question = self.trial.as_mut().filter(|it| !it.quiet).map(|it| &mut it.chosen);
        question.or(self.open.last_mut().map(|it| &mut it.1))
    }

    /// Up or down, and around at the ends.
    fn step(&mut self, by: i64) {
        let count = self.rows().len().max(1) as i64;
        if let Some(chosen) = self.cursor() {
            *chosen = (*chosen as i64 + by).rem_euclid(count) as usize;
        }
        self.says.clear();
    }

    /// Somebody pressed a key while this stands in front.
    pub fn key(&mut self, key: Key) -> Turned {
        if self.busy {
            return Turned::Stays;
        }
        if self.waits.is_some() {
            if key == Key::Escape {
                self.caught("Escape");
            }
            return Turned::Stays;
        }
        match key {
            Key::Shut => {
                let tried = self.tries().then(|| self.back());
                self.shut();
                return tried.map_or(Turned::Shut, Turned::Wish);
            }
            Key::Escape if self.tries() => return Turned::Wish(self.back()),
            Key::Escape => {
                self.open.pop();
                self.says.clear();
                if self.is_open() {
                    return Turned::Stays;
                }
                self.shut();
                return Turned::Shut;
            }
            Key::Up | Key::Letter('w' | 'W') => self.step(-1),
            Key::Down | Key::Letter('s' | 'S') => self.step(1),
            Key::Left | Key::Letter('a' | 'A') => return self.turn(-1),
            Key::Right | Key::Letter('d' | 'D') => return self.turn(1),
            Key::Enter => return self.pick(),
            _ => {}
        }
        Turned::Stays
    }

    fn chosen(&mut self) -> Option<Act> {
        let at = *self.cursor()?;
        self.rows().get(at).map(|it| it.act)
    }

    /// One step to the left or to the right on the row that is chosen.
    fn turn(&mut self, by: i64) -> Turned {
        let Some(act) = self.chosen() else { return Turned::Stays };
        self.says.clear();
        let looks = self.settings.looks;
        let step = |level: u8| (i64::from(level) + by).clamp(0, i64::from(STEPS)) as u8;
        match act {
            Act::Captions => self.settings.captions = next(&[Captions::Off, Captions::Small, Captions::Normal, Captions::Large], self.settings.captions, by),
            Act::Alone => self.settings.alone = !self.settings.alone,
            Act::Quality => return self.looks(Looks { picture: next(&[Picture::Low, Picture::Normal, Picture::High], looks.picture, by), ..looks }),
            Act::Smooth => return self.looks(Looks { smooth: next(&[Smooth::Best, Smooth::Own], looks.smooth, by), ..looks }),
            Act::Full => return self.looks(Looks { full: !looks.full, ..looks }),
            Act::Steady => return self.looks(Looks { steady: !looks.steady, ..looks }),
            Act::Loud(part, whole) => {
                let level = self.level(part, whole);
                *level = step(*level);
                self.heard = Some(part);
            }
            Act::Speed(with) => self.turner(with).speed = step(self.turner(with).speed),
            Act::Over(with) => self.turner(with).over ^= true,
            // Everything else has nothing to the left and the right of it.
            _ => return Turned::Stays,
        }
        self.keep();
        Turned::Stays
    }

    fn turner(&mut self, with: Turner) -> &mut Turns {
        match with {
            Turner::Mouse => &mut self.settings.mouse,
            Turner::Stick => &mut self.settings.stick,
        }
    }

    fn level(&mut self, part: sound::Part, whole: bool) -> &mut u8 {
        let sound = &mut self.settings.sound;
        match part {
            _ if whole => &mut sound.whole,
            sound::Part::Music => &mut sound.music,
            sound::Part::Voices => &mut sound.voices,
            _ => &mut sound.effects,
        }
    }

    /// Does what the row that is chosen says.
    fn pick(&mut self) -> Turned {
        let Some(act) = self.chosen() else { return Turned::Stays };
        self.says.clear();
        let looks = self.settings.looks;
        match act {
            Act::Resume => {
                self.shut();
                return Turned::Shut;
            }
            Act::Quit => {
                self.shut();
                return Turned::Wish(Wish::Quit);
            }
            Act::Open(leaf) => {
                self.open.push((leaf, 0));
                if leaf == Leaf::Games {
                    self.browse();
                }
            }
            Act::Slot(slot) => self.open.push((Leaf::Game(slot), 0)),
            Act::Save(slot) => return Turned::Wish(Wish::Save(slot)),
            Act::Load(slot) if self.loose > LOOSE => self.open.push((Leaf::Sure(Sure::Load(slot)), 0)),
            Act::Load(slot) => return Turned::Wish(Wish::Load(slot)),
            Act::New if self.loose > LOOSE || self.comes.is_some() => self.open.push((Leaf::Sure(Sure::New), 0)),
            Act::New => return Turned::Wish(Wish::New),
            // The question itself comes back here with its answer.
            Act::Sure(sure) if self.leaf() == Some(Leaf::Sure(sure)) => match sure {
                Sure::Load(slot) => return Turned::Wish(Wish::Load(slot)),
                Sure::New => return Turned::Wish(Wish::New),
                Sure::Over(slot) => return Turned::Wish(Wish::Save(slot)),
                Sure::Away(slot) => {
                    let gone = self.shelf.drop(slot);
                    self.browse();
                    self.open.retain(|it| matches!(it.0, Leaf::Pause | Leaf::Games));
                    if let Err(why) = gone {
                        self.says = format!("It could not be deleted. {why:#}");
                    }
                }
            },
            Act::Sure(sure) => self.open.push((Leaf::Sure(sure), 0)),
            Act::No => drop(self.open.pop()),
            Act::Reads => {}
            Act::Size(window) => {
                self.open.pop();
                // It can have another size than he chose last.
                self.sized(self.can.now);
                let looks = self.settings.looks;
                return self.looks(Looks { window, ..looks });
            }
            Act::Inside(inside) => {
                self.open.pop();
                return self.looks(Looks { inside, ..looks });
            }
            Act::Key(does) => self.waits = Some(does),
            Act::Good => {
                self.trial = None;
                self.keep();
            }
            Act::Bad => return Turned::Wish(self.back()),
            Act::Standard => {
                match self.leaf() {
                    Some(Leaf::Picture) => return self.looks(Looks::default()),
                    Some(Leaf::Sound) => self.settings.sound = Levels::default(),
                    Some(Leaf::Controls) => (self.settings.mouse, self.settings.stick) = Default::default(),
                    Some(Leaf::Keys) => self.settings.keys.reset(),
                    _ => {}
                }
                self.keep();
            }
            // The highest step goes on at the lowest one.
            Act::Loud(part, whole) if *self.level(part, whole) == STEPS => {
                *self.level(part, whole) = 0;
                self.keep();
            }
            Act::Speed(with) if self.turner(with).speed == STEPS => {
                self.turner(with).speed = 0;
                self.keep();
            }
            _ => return self.turn(1),
        }
        Turned::Stays
    }

    /// The mouse is here now. Chooses the row under it.
    pub fn point(&mut self, at: Vec2) {
        if self.waits.is_some() {
            return;
        }
        let row = self.spots.iter().find(|it| it.rect.holds(at)).map(|it| it.row);
        if let (Some(row), Some(chosen)) = (row, self.cursor()) {
            *chosen = row;
        }
    }

    pub fn click(&mut self, at: Vec2) -> Turned {
        let Some(spot) = self.spots.iter().find(|it| it.rect.holds(at)).filter(|_| self.waits.is_none() && !self.busy) else { return Turned::Stays };
        let steps = spot.steps;
        self.point(at);
        // On the steps themselves the mouse says which one.
        if let (Some([low, high]), Some(act)) = (steps.filter(|it| at.x >= it[0] - 0.5 * (it[1] - it[0]) / f32::from(STEPS)), self.chosen()) {
            let step = ((at.x - low) / (high - low) * f32::from(STEPS)).ceil().clamp(0.0, f32::from(STEPS)) as u8;
            match act {
                Act::Loud(part, whole) => {
                    *self.level(part, whole) = step;
                    self.heard = Some(part);
                }
                Act::Speed(with) => self.turner(with).speed = step,
                _ => {}
            }
            self.keep();
            return Turned::Stays;
        }
        self.pick()
    }

    /// That the game could not keep itself, small at the top of the picture, where nobody speaks. The game goes on meanwhile.
    fn tells(&self, size: Vec2, line: f32, pen: &mut Pen) {
        let Some(text) = self.notice() else { return };
        let em = SMALL * 0.85 * line * size.y;
        let rows = wrap(text, 0.6 * size.x, |text| pen.wide(text, Hand::Reading, em));
        let wide = rows.iter().map(|it| pen.wide(it, Hand::Reading, em)).fold(0.0, f32::max);
        let low = Vec2::splat(0.05 * size.y);
        pen.shade(Rect::new(low, low + vec2(wide, 1.25 * em * rows.len() as f32)).grow(Vec2::splat(1.2 * em)), 1.2 * em, 0.8);
        for (index, row) in rows.iter().enumerate() {
            pen.write(row, Hand::Reading, em, low + vec2(0.0, (index as f32 + 0.9) * 1.25 * em), BONE);
        }
    }

    /// `line` is the height of a caption as a share of the height of the picture.
    pub fn draw(&mut self, size: Vec2, line: f32, pen: &mut Pen) {
        self.spots.clear();
        let rows = self.rows();
        let Some(leaf) = self.leaf() else { return self.tells(size, line, pen) };
        let Some(chosen) = self.cursor() else { return };
        *chosen = (*chosen).min(rows.len().saturating_sub(1));
        let (chosen, tries) = (*chosen, self.tries());
        let high = size.y;
        // On a very wide screen it stays near the middle, where he looks.
        let left = (0.13 * high).max((size.x - 2.4 * high) / 2.0);
        let (above, below) = pen.fonts.reach(Hand::Black);
        let name = if tries && self.busy {
            "A new picture"
        } else if tries {
            "Is this picture good?"
        } else {
            leaf.title()
        };
        let title = if leaf == Leaf::Pause && !tries { 0.13 } else { 0.1 } * high;
        // A long name gets smaller letters, so that all of it is there.
        let title = title * ((size.x - 1.6 * left) / pen.wide(name, Hand::Black, title).max(1.0)).min(1.0);
        let small = vec2((0.026 * high).round(), (0.037 * high).round());
        // The coffin has room around it for a shadow that nobody sees here.
        let room = (0.3 * small.y).ceil();
        let full = 0.85 * line * high;
        let mut em = full;
        let mut pitch = (small.y + 2.0 * room).max(1.35 * em + 0.012 * high);
        let helps = rows.iter().any(|it| !it.help.is_empty());
        let whole =
            |em: f32, pitch: f32| (above + below) * title + 0.05 * high + pitch * rows.len() as f32 + if helps { 3.4 * SMALL * em + 0.02 * high } else { 0.0 };
        // On a long page the rows come closer first, and only then the letters get smaller.
        while whole(em, pitch) > 0.88 * high && em > 0.01 * high {
            if pitch > 1.45 * em { pitch = (pitch - 0.05 * em).max(1.45 * em) } else { (em, pitch) = (0.97 * em, 0.97 * pitch) }
        }
        if tries {
            // He has to see the picture that he judges, so only the words have dark behind them.
            pen.out.push(Stroke::Fade { rect: Rect::new(Vec2::ZERO, vec2(left + 24.0 * em, high)), shares: [0.9, 0.75, 0.3, 0.0], ink: INK });
        } else {
            // The world stays there in the dark, on the side without words.
            // A page with more to read reaches further into it.
            let shares = if leaf == Leaf::Pause { [0.96, 0.9, 0.6, 0.45] } else { [0.96, 0.93, 0.84, 0.6] };
            pen.out.push(Stroke::Fade { rect: Rect::new(Vec2::ZERO, size), shares, ink: INK });
        }
        let top = ((high - whole(em, pitch)) / 2.0).min(0.91 * high - whole(em, pitch));
        pen.write(name, Hand::Black, title, vec2(left, top + above * title), BONE);
        let words = left + small.x + 2.0 * room + 0.006 * high;
        let column =
            rows.iter().filter(|it| !matches!(it.value, Value::None)).map(|it| pen.wide(&it.text, Hand::Reading, em)).fold(5.3 * em, f32::max) + 1.2 * em;
        let first = top + (above + below) * title + 0.05 * high;
        let mut widest = 0.0f32;
        for (index, row) in rows.iter().enumerate() {
            let y = first + pitch * index as f32;
            let on = index == chosen;
            if on {
                let at = vec2(left + room, (y + (pitch - small.y) / 2.0).round());
                for (part, ink) in [(Part::Body(1.0), ROSE), (Part::Edge, BONE)] {
                    pen.out.push(Stroke::Coffin { rect: Rect::new(at, at + small), part, ink });
                }
            }
            let ink = if on { BONE } else { with(SILVER, 0.75) };
            let behind = if row.faint { with(SILVER, 0.45) } else { ink };
            let (middle, base) = (y + pitch / 2.0, stand(y + pitch / 2.0, em));
            pen.write(&row.text, Hand::Reading, em, vec2(words, base), if row.wrong { ROSE } else { ink });
            let at = words + column;
            let mut steps = None;
            let end = at
                + match &row.value {
                    Value::None => 0.0,
                    Value::Words(text) => {
                        pen.write(text, Hand::Reading, em, vec2(at, base), behind);
                        pen.wide(text, Hand::Reading, em)
                    }
                    Value::One(text) => {
                        let wide = pen.wide(text, Hand::Reading, em);
                        pen.write(text, Hand::Reading, em, vec2(at, base), ink);
                        if on {
                            let arrow = pen.wide("\u{2039}", Hand::Reading, em);
                            pen.write("\u{2039}", Hand::Reading, em, vec2(at - 0.35 * em - arrow, base), SILVER);
                            pen.write("\u{203a}", Hand::Reading, em, vec2(at + wide + 0.35 * em, base), SILVER);
                        }
                        wide
                    }
                    Value::Level(level) => {
                        // As many small coffins as there are steps, and blood in the ones that count.
                        let one = vec2(0.5 * em, 0.78 * em).round();
                        let apart = (0.68 * em).round();
                        for step in 0..STEPS {
                            let low = vec2(at + apart * f32::from(step), middle - one.y / 2.0).round();
                            let rect = Rect::new(low, low + one);
                            if step < *level {
                                pen.out.push(Stroke::Coffin { rect, part: Part::Body(1.0), ink: with(ROSE, if on { 1.0 } else { 0.75 }) });
                            }
                            pen.out.push(Stroke::Coffin { rect, part: Part::Edge, ink: with(ink, if step < *level { 1.0 } else { 0.45 }) });
                        }
                        let wide = apart * f32::from(STEPS);
                        steps = Some([at, at + wide]);
                        if matches!(row.act, Act::Loud(..)) {
                            let text = if *level == 0 { "Off".into() } else { percent(*level) };
                            pen.write(&text, Hand::Reading, SMALL * em, vec2(at + wide + 0.5 * em, stand(middle, SMALL * em)), ink);
                        }
                        wide + 2.4 * em
                    }
                    Value::Key(key) => {
                        let tall = 1.25 * em;
                        pen.key(key, vec2(at, middle), tall, if row.wrong { ROSE } else { ink }, 1.0);
                        pen.key_wide(key, tall)
                    }
                };
            widest = widest.max(end);
            self.spots.push(Spot { rect: Rect::new(vec2(left, y), vec2(end.max(words + 10.0 * em) + 0.5 * em, y + pitch)), row: index, steps });
        }
        let help = if self.says.is_empty() { rows.get(chosen).map_or("", |it| it.help.as_str()) } else { &self.says };
        let ink = if self.says.is_empty() && rows.get(chosen).is_none_or(|it| !it.wrong) { with(SILVER, 0.9) } else { BONE };
        let (em, y) = (SMALL * em, first + pitch * rows.len() as f32 + 0.02 * high);
        let shown = match leaf {
            Leaf::Games => chosen.checked_sub(self.first()).and_then(|it| self.games.get(it)).map(|it| it.0),
            Leaf::Game(slot) | Leaf::Sure(Sure::Over(slot) | Sure::Away(slot) | Sure::Load(slot)) => Some(slot),
            _ => None,
        };
        // The photo of a game stands beside the title and the rows, and the explanation stays on this side of it.
        let beside = (words + 15.0 * full).max(widest + 1.2 * full).max(left + pen.wide(name, Hand::Black, title) + 1.2 * full);
        let most = if shown.is_some_and(|it| matches!(self.lies(it), Lies::Game(_))) && size.x - left - beside > 9.0 * full {
            beside - words - 0.6 * full
        } else {
            (size.x - words - left).min(1.15 * high)
        };
        for (index, row) in wrap(help, most, |text| pen.wide(text, Hand::Reading, em)).into_iter().take(3).enumerate() {
            pen.write(&row, Hand::Reading, em, vec2(words, y + (index as f32 + 1.0) * 1.25 * em), ink);
        }
        if let Some(Lies::Game(kept)) = shown.map(|it| self.lies(it).clone()) {
            let photo = self.shelf.photo(&kept);
            let fits = self::photo(size, beside, left, full, &kept, photo, pen);
            if !fits && help.is_empty() {
                pen.write(&about(&kept), Hand::Reading, em, vec2(words, y + 1.25 * em), with(SILVER, 0.9));
            }
        }
        if self.busy {
            return;
        }
        // Low in the corner, what goes through the pages. Whoever has keys knows it on the first one.
        if leaf == Leaf::Pause && self.pad.is_none() && !tries {
            return;
        }
        let turns =
            matches!(rows.get(chosen).map(|it| &it.value), Some(Value::One(_) | Value::Level(_))) || rows.get(chosen).is_some_and(|it| it.act == Act::Captions);
        let (pick, back) = self.pad.map_or(("Enter", "Esc"), |it| (it.label(Button::Yes), it.label(Button::No)));
        let mut hints = vec![(pick, "Select"), (back, "Back")];
        if turns {
            hints[0] = (if self.pad.is_some() { "Left / Right" } else { "\u{2190} \u{2192}" }, "Change");
        }
        if rows.get(chosen).is_some_and(|it| it.act == Act::Reads) {
            hints.remove(0);
        }
        let (em, y) = (0.026 * high, 0.955 * high);
        let mut x = left;
        for (key, does) in hints {
            pen.key(key, vec2(x, y), 1.45 * em, with(SILVER, 0.75), 1.0);
            x += pen.key_wide(key, 1.45 * em).round() + 0.45 * em;
            pen.write(does, Hand::Reading, em, vec2(x, stand(y, em)), with(SILVER, 0.75));
            x += pen.wide(does, Hand::Reading, em) + 1.4 * em;
        }
    }
}

/// The picture of a game at the right side, or false in a window that has no room for it. And under it where that was, how long he had played, and when it was.
fn photo(size: Vec2, from: f32, margin: f32, em: f32, kept: &Kept, photo: Option<Arc<Photo>>, pen: &mut Pen) -> bool {
    let shape = photo.as_ref().map_or(16.0 / 9.0, |it| it.size[0] as f32 / it.size[1].max(1) as f32);
    let wide = (size.x - margin - from).min(0.95 * size.y).min(0.52 * size.y * shape);
    if wide < 9.0 * em {
        return false;
    }
    let whole = vec2(wide, wide / shape).round();
    let low = vec2((size.x - margin - whole.x).round(), ((size.y - whole.y - 4.2 * em) / 2.0).round());
    let rect = Rect::new(low, low + whole);
    let line = (0.0014 * size.y).round().max(1.0);
    pen.shade(rect.grow(Vec2::splat(1.4 * em)), 1.8 * em, 0.8);
    pen.out.push(Stroke::Plain { rect: rect.grow(Vec2::splat(line)), ink: with(SILVER, 0.6) });
    match photo {
        Some(photo) => pen.out.push(Stroke::Photo { rect, photo, much: 1.0 }),
        None => {
            // An empty frame with a coffin in it, for a game that lost its picture or never had one.
            pen.out.push(Stroke::Plain { rect, ink: INK });
            let half = vec2(0.2, 0.3) * whole.y;
            pen.out.push(Stroke::Coffin { rect: Rect::new(rect.middle() - half, rect.middle() + half), part: Part::Edge, ink: with(SILVER, 0.35) });
        }
    }
    let mut y = rect.high.y + 1.5 * em;
    pen.write(&kept.place, Hand::Reading, em, vec2(low.x, y), BONE);
    y += 1.2 * em;
    pen.write(&about(kept), Hand::Reading, SMALL * em, vec2(low.x, y), SILVER);
    true
}

/// How long he had played, and when that was.
fn about(kept: &Kept) -> String {
    let played = (kept.played > 0.0).then(|| format!("Played {}", saves::lasted(kept.played)));
    played.into_iter().chain([saves::date(kept.at, saves::now())]).collect::<Vec<_>>().join("   ")
}

/// Letters of an explanation as a share of those of a row.
const SMALL: f32 = 0.78;

fn percent(level: u8) -> String {
    format!("{}%", u32::from(level) * 100 / u32::from(STEPS))
}
