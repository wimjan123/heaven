//! Plays scenes in a window: the keys, the mouse and the controller of the player, the sound, and the picture on the screen.

use std::{
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Sender, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use glam::{Vec2, Vec3, vec2};
use heaven_asset::live;
use heaven_game::{
    About, Held, Key, StandIn, Story, Wish,
    clock::Clock,
    keys::{Does, spaced},
    menu::{Can, Leaf, Menu},
    pad::{self, Pad},
    saves::{Kept, Lies, Shelf, Slot, Wrong},
    scene,
    settings::{self, Looks, Picture, Settings, Smooth},
    sound::{self, Order, Score, Speaker},
};
use heaven_gpu::{Gpu, Swapchain, Turn};
use heaven_render::{Photo, Quality, Settle};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, ModifiersState, NamedKey, PhysicalKey},
    platform::modifier_supplement::KeyEventExtModifierSupplement,
    raw_window_handle::{HasDisplayHandle, HasWindowHandle},
    window::{CursorGrabMode, Fullscreen, Window, WindowId},
};

use crate::{
    Host, Shot, Words, film,
    pads::{News, Pads},
    picture,
    table::{Table, Went},
    tell,
    waits::{Lent, Waits, beside, made},
    watched::{self, Watched},
};

#[derive(Clone)]
struct Wanted {
    host: Host,
    scene: String,
    from: f64,
    until: Option<f64>,
    every: Option<f64>,
    sits: StandIn,
    shot: Shot,
    full: bool,
    speed: f64,
    /// Where another program listens that plays instead of a person.
    tells: Option<String>,
    /// Nobody said where to begin, so whoever played before finds his last game.
    comes: bool,
}

pub fn run(host: &Host, mut words: Words) -> Result<()> {
    let film = words.option("--film").map(std::path::absolute).transpose()?;
    let (shot, film_options) = if film.is_some() {
        let (shot, opts) = Shot::read_film(&mut words)?;
        (shot, Some(opts))
    } else {
        (Shot::read(&mut words, false)?, None)
    };
    let (from, until) = (words.number("--from")?.unwrap_or(0.0), words.number("--until")?);
    let (every, think, fps) = (words.number("--shot-every")?, words.number("--think")?, words.number("--fps")?.unwrap_or(30.0));
    let speed = words.number("--speed")?.unwrap_or(1.0);
    let answer = words.number("--answer")?.map(|it| it as usize);
    // Nobody sits in front of a film, so there the first answer counts when none is given.
    let otherwise = answer.or(film.is_some().then_some(1));
    let mut sits = StandIn { otherwise, think, ..StandIn::new(&words.option("--route").unwrap_or_default()) };
    let numbers = |of: Option<String>, name: &str| -> Result<Option<Vec<f32>>> {
        of.map(|it| {
            it.split(',').map(|it| it.trim().parse::<f32>()).collect::<Result<_, _>>().with_context(|| format!("{name} wants numbers with a comma between"))
        })
        .transpose()
    };
    sits.looks = numbers(words.option("--looks"), "--looks")?.map(|it| Vec2::new(it[0], it.get(1).copied().unwrap_or(0.0)) * std::f32::consts::PI / 180.0);
    sits.beside =
        numbers(words.option("--beside"), "--beside")?.map(|it| Vec3::new(it[0], it.get(1).copied().unwrap_or(0.0), it.get(2).copied().unwrap_or(0.0)));
    sits.weaves = words.number("--weaves")?.map(|it| it as f32);
    let full = words.flag("--full");
    let tells = words.option("--tells");
    let named = words.next();
    let comes = named.is_none() && from == 0.0 && until.is_none();
    let scene = named.map_or_else(|| About::open(&host.root).map(|it| it.first), Ok)?;
    words.done()?;
    if let (Some(path), Some(opts)) = (film, film_options) {
        anyhow::ensure!(opts.jobs == 1, "--jobs is only supported on `film`, not `play --film`");
        return film::route(host, shot, opts, &scene, sits, &path, fps, from, until);
    }
    let events = EventLoop::new()?;
    let mut player = Player {
        wanted: Some(Wanted { host: host.clone(), scene, from, until, every, sits, shot, full, speed, tells, comes }),
        opening: None,
        open: None,
        wrong: None,
    };
    tell::listen();
    events.run_app(&mut player)?;
    if let Some(opening) = player.opening.take() {
        // He closed it before there was a game. The window is gone, and the card still finishes what it began.
        let _ = opening.closes().join();
    }
    player.wrong.map_or(Ok(()), |why| {
        tell::log(&format!("{why:#}"));
        Err(why)
    })
}

/// Between two looks at files that may have changed.
const LOOK: Duration = Duration::from_millis(300);
/// How far the sound knows the way ahead, and how often it hears it again when nothing happens. In seconds.
const AHEAD: f64 = 20.0;
const AGAIN: f64 = 5.0;
/// Radians that his view turns for each step of the mouse, at the usual speed.
const MOUSE: f32 = 0.0022;

struct Player {
    wanted: Option<Wanted>,
    opening: Option<Opening>,
    open: Option<Playing>,
    wrong: Option<anyhow::Error>,
}

/// A window of which the game is still being made.
struct Opening {
    chain: Option<Swapchain>,
    window: Arc<Window>,
    waits: Waits,
    work: JoinHandle<Result<Table>>,
    wanted: Wanted,
    looks: Looks,
    began: Instant,
    watched: Option<Watched>,
}

/// Another scene that he wants or that comes by itself.
enum Goes {
    On(String),
    /// A game that was kept, or a new one.
    Opens(Option<Slot>),
    /// A scene jump requested from the F10 debug screen.
    Debug {
        scene: String,
        at: Option<String>,
        story: Box<Story>,
    },
    /// A debug checkpoint restore requested from the F10 debug screen.
    Restore(Box<Kept>),
}

/// The table is with another thread, which opens something.
struct Aside {
    work: JoinHandle<(Table, Result<Went>)>,
    /// How long the game that opens was played already. None when the next scene comes by itself.
    played: Option<f64>,
    /// True when initiated from the F10 debug screen, so errors report there instead of Saved games.
    debug: bool,
    waits: Waits,
    /// Keys and buttons that went down or up meanwhile.
    keys: Vec<(String, bool)>,
    /// He closed the window.
    leaves: bool,
}

/// A window with a game in it. Everything on the card goes before the window does.
struct Playing {
    chain: Option<Swapchain>,
    table: Lent<Table>,
    /// What begins as soon as this event is over, and what is being opened now.
    goes: Option<Goes>,
    aside: Option<Aside>,
    window: Arc<Window>,
    clock: Clock,
    speaker: Speaker,
    /// On its way to the sound card.
    orders: Vec<Order>,
    /// Brings sound from the disk before anybody hears it.
    fetch: Sender<(Arc<Score>, Vec<Range<f64>>)>,
    told: f64,
    opened: Instant,
    drawn: Instant,
    looked: Instant,
    /// How long a picture takes lately, in seconds.
    lead: f64,
    /// The window has another size since then, and the pictures follow when it stands still.
    resized: Option<Instant>,
    stale: bool,
    mouse: Vec2,
    moved: Instant,
    held: Held,
    fly_up: bool,
    fly_down: bool,
    modifiers: ModifiersState,
    grabbed: bool,
    /// The controllers of this computer, and the one in his hands.
    pads: Option<Pads>,
    pad: Pad,
    /// The program that plays, when that is no person.
    watched: Option<Watched>,
    listened: Instant,
    /// The last key that went down, and what was in front of him then.
    from: Option<(String, u64)>,
    /// Somebody tries something, and that never becomes a saved game by itself.
    tries: bool,
    paused: bool,
    /// So many pictures until what he chose about them is made.
    shows: u32,
    until: Option<f64>,
    every: Option<f64>,
    shots: u32,
    /// The first picture that he sees is there.
    told_first: bool,
    count: u32,
    longest: (f64, f64),
    sum: f64,
}

impl Opening {
    fn new(events: &ActiveEventLoop, wanted: Wanted, looks: Looks) -> Result<Self> {
        let began = Instant::now();
        // The screen that he chose it for can be gone.
        let screen = events.available_monitors().map(|it| <[u32; 2]>::from(it.size())).max_by_key(|it| u64::from(it[0]) * u64::from(it[1]));
        let looks = Looks { window: looks.window_on(screen.unwrap_or_default()), ..looks };
        let [width, height] = if wanted.shot.sized { wanted.shot.size } else { looks.window };
        let mut about = Window::default_attributes().with_title(&heaven_asset::app().name).with_inner_size(PhysicalSize::new(width, height));
        if wanted.full || looks.full {
            about = about.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = Arc::new(events.create_window(about)?);
        let display = window.display_handle()?.as_raw();
        let gpu = Gpu::new(Some(display))?;
        // SAFETY: whoever has this holds the window too, and closes this before it lets go of it.
        let mut chain = unsafe { Swapchain::new(&gpu, display, window.window_handle()?.as_raw(), window.inner_size().into(), looks.steady)? };
        let mut waits = Waits::new(wanted.host.fonts()?, Some(heaven_asset::app().name.clone()), "Getting everything ready");
        waits.shows(&mut chain, window.inner_size().into())?;
        println!("{:.1} s until the window", began.elapsed().as_secs_f32());
        let mut shot = wanted.shot.clone();
        shot.size = looks.inside(chain.size);
        if !shot.asked {
            shot.settle = settle(&looks);
        }
        if heaven_asset::packed().is_none() {
            // From now on every file that this game reads is there soon after somebody saves it.
            live::begin();
        }
        let watched = wanted.tells.as_deref().map(Watched::new).transpose()?;
        let asked = wanted.clone();
        let work = beside(move || {
            let shelf = asked.comes.then(|| Shelf::new(&settings::home()));
            let last = shelf.as_ref().and_then(Shelf::newest);
            // A scene that the game does not have any more is no reason not to begin.
            let last = last.filter(|it| scene::file(&asked.host.root, &it.scene).exists());
            let scene = last.as_ref().map_or(&asked.scene, |it| &it.scene);
            let mut table = Table::new(&asked.host, gpu, shot, scene, asked.sits)?;
            if let Some(kept) = &last {
                table.returns(kept, &asked.scene)?;
            }
            let lost = |it: Shelf| Slot::autos().any(|slot| matches!(it.look(slot), Lies::Wrong(wrong) if wrong != Wrong::Newer || last.is_none()));
            // When it is open already it says why the last game does not open, and that has to stay.
            if table.game.menu.leaf() != Some(Leaf::Games) && shelf.is_some_and(lost) {
                // That page says on its first row what is wrong with it.
                table.game.menu.show(Leaf::Games);
            }
            table.game.speed = asked.speed;
            table.game.menu.settings.looks = Looks { full: looks.full || asked.full, ..looks };
            if asked.from > 0.0 {
                table.seek(asked.from)?;
            }
            table.first(0.0)?;
            Ok(table)
        })?;
        Ok(Self { chain: Some(chain), window, waits, work, wanted, looks, began, watched })
    }

    /// Lets go of the window. What it waited for goes on.
    fn closes(mut self) -> JoinHandle<Result<Table>> {
        self.chain = None;
        self.work
    }

    fn shows(&mut self) -> Result<()> {
        let Some(chain) = &mut self.chain else { return Ok(()) };
        self.waits.shows(chain, self.window.inner_size().into())?;
        self.watched.iter().for_each(|it| it.waits(&self.waits));
        Ok(())
    }
}

impl Playing {
    fn new(table: Table, opening: (Swapchain, Arc<Window>, Wanted, Option<Watched>), began: Instant) -> Result<Self> {
        let (chain, window, wanted, watched) = opening;
        let (fetch, orders) = channel::<(Arc<Score>, Vec<Range<f64>>)>();
        std::thread::spawn(move || orders.into_iter().for_each(|(score, strips)| strips.into_iter().for_each(|strip| score.fetch(strip))));
        let (speaker, now) = (Speaker::new(table.score.clone()), Instant::now());
        let mut made = Self {
            chain: Some(chain),
            table: Lent::new(table),
            goes: None,
            aside: None,
            window,
            clock: Clock::new(0.0),
            speaker,
            orders: Vec::new(),
            fetch,
            told: 0.0,
            opened: now,
            drawn: now,
            looked: now,
            lead: 0.0,
            resized: None,
            stale: false,
            mouse: Vec2::ZERO,
            moved: now,
            held: Held::default(),
            fly_up: false,
            fly_down: false,
            modifiers: ModifiersState::empty(),
            grabbed: false,
            pads: if wanted.tells.is_some() { Pads::made_up() } else { Pads::new() },
            pad: Pad::default(),
            watched,
            listened: now,
            from: None,
            tries: wanted.from > 0.0 || wanted.until.is_some(),
            paused: false,
            shows: 0,
            until: wanted.until,
            every: wanted.every,
            shots: 0,
            told_first: false,
            count: 0,
            longest: (0.0, 0.0),
            sum: 0.0,
        };
        made.picture()?;
        made.can();
        made.tell()?;
        // What came before the first picture took no time of the game.
        made.clock = Clock::new(0.0);
        println!("{:.1} s until the first picture", began.elapsed().as_secs_f32());
        println!("{}", made.table.session.renderer()?.1.settles());
        made.told_first = true;
        let now = Instant::now();
        (made.opened, made.drawn, made.count, made.sum, made.longest) = (now, now, 0, 0.0, (0.0, 0.0));
        Ok(made)
    }

    /// Tells the sound what is ahead, also after every answer he can give now.
    fn tell(&mut self) -> Result<()> {
        let name = self.table.scene().to_owned();
        let table = &mut *self.table;
        let plan = &table.session.stage(&name)?.stage.plan;
        let play = &table.game.play;
        let way = play.ahead(plan, play.now() + AHEAD);
        let mut strips: Vec<_> = way.iter().map(|it| it.strip.clone()).collect();
        for answer in play.story.open(&play.scene) {
            let mut other = play.clone();
            other.answer(plan, &answer.id, &mut Vec::new());
            strips.extend(other.ahead(plan, play.now() + AHEAD / 2.0).into_iter().map(|it| it.strip));
        }
        self.told = play.now();
        self.speaker.follow(way);
        // Nobody is left to fetch anything when the game ends.
        let _ = self.fetch.send((self.table.score.clone(), strips));
        Ok(())
    }

    /// The strip went on at another speed, so all that is ahead comes a little sooner or later. Nothing else has to come from the disk.
    fn drifts(&mut self) -> Result<()> {
        let name = self.table.scene().to_owned();
        let table = &mut *self.table;
        let plan = &table.session.stage(&name)?.stage.plan;
        self.speaker.follow(table.game.play.ahead(plan, table.game.play.now() + AHEAD));
        Ok(())
    }

    /// This game as it is written down, with a picture of now.
    fn kept(&mut self) -> (Kept, Option<Photo>) {
        let kept = self.table.keep();
        // A game without its picture is still a game.
        let photo = self.table.photo().inspect_err(|why| eprintln!("{why:#}")).ok().flatten();
        self.drawn = Instant::now();
        (kept, photo)
    }

    /// Writes this game down and waits until it is on the disk.
    fn keep(&mut self, slot: Slot) -> Result<()> {
        // When the game could not keep itself just before, that has nothing to do with this one.
        self.table.game.menu.listens();
        let (kept, photo) = self.kept();
        self.table.game.menu.shelf.keep(slot, kept, photo)
    }

    /// The game keeps itself, and nobody waits for the disk.
    fn keeps_itself(&mut self) {
        let (kept, photo) = self.kept();
        self.table.game.menu.keeps_itself(kept, photo);
    }

    /// Listens how the game kept itself, and writes down what went wrong with that.
    fn hears(&mut self) {
        let menu = &mut self.table.game.menu;
        menu.hears();
        menu.notes.drain(..).for_each(|it| tell::log(&it));
    }

    /// Whether automatic saves may write to the player's autosave slots. Debug mutations block autosaves until New game or Load.
    fn autosaves(&self) -> bool {
        !self.tries && !self.table.game.debugged
    }

    /// He quits, and finds this moment back. False when it cannot be kept and he did not know that yet, so a page tells him first.
    fn leaves(&mut self) -> bool {
        // One that is still on its way can fail, and then there is something to keep after all.
        self.table.game.menu.listens();
        let keeps = self.autosaves() && self.table.game.menu.is_new();
        if keeps {
            self.keeps_itself();
        }
        let goes = !keeps || self.table.game.menu.leaves() || !self.is_played();
        self.hears();
        if !goes {
            self.window.request_redraw();
        }
        goes
    }

    /// Lends the table to a thread that opens another scene or another game, when there is a reason for it.
    fn sets_off(&mut self) -> Result<()> {
        let Some(goes) = self.goes.take() else { return Ok(()) };
        let second = self.clock.second();
        let debug = matches!(goes, Goes::Debug { .. } | Goes::Restore(_));
        let (played, says) = match &goes {
            Goes::On(_) => (None, "Getting the next part ready".to_owned()),
            Goes::Opens(None) => (Some(0.0), "Getting a new game ready".to_owned()),
            Goes::Opens(Some(_)) => (Some(0.0), "Opening your game".to_owned()),
            Goes::Debug { scene, .. } => (Some(self.table.game.menu.played), format!("Opening {}", spaced(scene))),
            Goes::Restore(kept) => (Some(kept.played), format!("Restoring {}", kept.place)),
        };
        let first = self.table.game.about.first.clone();
        let (kept, played) = match goes {
            Goes::Opens(Some(slot)) => match self.table.game.menu.shelf.look(slot) {
                Lies::Game(kept) => (Some(Ok(kept.clone())), Some(kept.played)),
                Lies::Wrong(wrong) => (Some(Err(anyhow::anyhow!(wrong.says()))), played),
                Lies::Nothing => (Some(Err(anyhow::anyhow!("There is nothing here."))), played),
            },
            _ => (None, played),
        };
        let waits = Waits::new(self.table.host.fonts()?, None, &says);
        let mut table = self.table.lend();
        let work = beside(move || {
            let went = table.goes_or_stays(second, |table| match (goes, kept) {
                (_, Some(kept)) => kept.and_then(|kept| table.load(&kept, second)),
                (Goes::On(next), _) => table.goes_on(&next, second),
                (Goes::Opens(_), None) => table.enter(&first, Default::default(), second),
                (Goes::Debug { scene, at, story }, None) => table.enter_at(&scene, at.as_deref(), *story, second),
                (Goes::Restore(kept), None) => table.load(&kept, second),
            });
            (table, went)
        })?;
        self.aside = Some(Aside { work, played, debug, waits, keys: Vec::new(), leaves: false });
        Ok(())
    }

    /// The window while something opens. False when the game is over.
    fn aside(&mut self) -> Result<bool> {
        let (Some(aside), Some(chain)) = (&mut self.aside, &mut self.chain) else { return Ok(true) };
        if !aside.work.is_finished() {
            aside.waits.shows(chain, self.window.inner_size().into())?;
            self.watched.iter().for_each(|it| it.waits(&aside.waits));
            return Ok(true);
        }
        let Some(aside) = self.aside.take() else { return Ok(true) };
        let (table, went) = made(aside.work);
        self.table.back(table);
        // Loading took no time of the game, or it would begin some seconds in.
        self.clock.waited();
        self.drawn = Instant::now();
        // When not even the scene before came back there is nothing to go on with, and nothing that may take the place of a good game.
        match (aside.played, went?) {
            // The scene that is over stays on, and the page says why. Nobody would read that when a program plays, and it has to know.
            (None, Went::Stays(why)) if self.is_played() => {
                tell::log(&format!("the next scene does not open: {why:#}"));
                self.table.game.menu.stops(&format!("{why:#}"));
            }
            (None, Went::Stays(why)) => return Err(why),
            (None, Went::On) => {
                self.table.game.menu.goes_on();
                self.speaker.change(self.table.score.clone());
            }
            (Some(played), Went::On) => {
                if !aside.debug {
                    self.table.game.debugged = false;
                }
                self.speaker.change(self.table.score.clone());
                self.table.game.menu.begins(played);
            }
            // The page says why, and nothing changes.
            (Some(_), Went::Stays(why)) if aside.debug => {
                tell::log(&format!("debug jump failed: {why:#}"));
                self.table.game.debug_notice(format!("Could not open: {why:#}"));
            }
            (Some(_), Went::Stays(why)) => {
                tell::log(&format!("a game does not open: {why:#}"));
                self.table.game.menu.refuses(&format!("{why:#}"));
            }
        }
        // Whoever still holds a key goes on walking, and nothing else comes of what he pressed.
        for (code, down) in aside.keys {
            self.press(&code, down, true)?;
        }
        if !self.window.has_focus() {
            self.lets_go();
        }
        self.tell()?;
        self.window.request_redraw();
        Ok(!aside.leaves)
    }

    /// What somebody does while something opens.
    fn meanwhile(&mut self, event: &WindowEvent) {
        let Some(aside) = &mut self.aside else { return };
        match event {
            WindowEvent::CloseRequested => {
                aside.leaves = true;
                aside.waits.says("Closing as soon as this is done");
            }
            WindowEvent::Resized(_) => self.resized = Some(Instant::now()),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } if !event.repeat => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    aside.keys.push((format!("{code:?}"), event.state == ElementState::Pressed));
                }
            }
            WindowEvent::MouseInput { state, button, .. } => aside.keys.push((mouse(*button).into(), *state == ElementState::Pressed)),
            _ => {}
        }
    }

    /// Lets time pass, whether somebody can see the window or not. Gives the seconds of the game that went by.
    fn tick(&mut self) -> Result<f32> {
        let now = Instant::now();
        if !self.told_first {
            // The first pictures wait for the shaders, and the story waits for them.
            self.clock = Clock::new(0.0);
        }
        let real = self.clock.since(now);
        if self.told_first && !self.window.has_focus() && self.is_played() {
            // He would miss lines, and choices that wait only so long.
            self.table.game.rests();
        }
        let still = self.table.game.stands_still();
        let halted = still || self.table.game.frozen;
        let menu = &mut self.table.game.menu;
        if !halted {
            menu.plays(real.min(1.0));
        }
        self.speaker.gains(sound::Gains::from(menu.settings.sound));
        if menu.pass(real as f32).is_some() {
            self.show();
        }
        self.hears();
        let paused = self.table.game.menu.is_open();
        if paused && !std::mem::replace(&mut self.paused, paused) && self.autosaves() && self.table.game.menu.is_due() {
            self.keeps_itself();
        }
        self.paused = paused;
        (self.clock.paused, self.clock.speed) = (halted, self.table.game.speed);
        let before = self.clock.second();
        let expected = before + if halted { 0.0 } else { real * self.clock.speed };
        let heard = self.speaker.tick(now, (!halted && self.clock.speed == 1.0).then_some(expected));
        let second = self.clock.tick(now, heard);
        self.hold();
        if !still && self.table.game.is_flying() {
            self.table.game.step_fly(real.min(0.1) as f32);
        }
        // A picture is seen about one picture after it is drawn, so it shows what will sound then.
        let happened = !halted && self.table.until(second + self.lead)?;
        let active = !halted && !self.table.game.is_flying() && self.window.has_focus() && self.table.game.menu.pad.is_some() && self.walks();
        if let Some(pads) = &mut self.pads {
            let game = &self.table.game;
            pads.rumble(game.ride.as_ref().filter(|_| active).map(|it| it.rumble()).unwrap_or_default());
        }
        self.table.game.notes.drain(..).for_each(|it| tell::log(&it));
        if !self.table.game.menu.holds_back() && !self.table.game.frozen && !self.table.game.is_debug_open() {
            self.goes = self.goes.take().or(self.table.over(second)?.map(Goes::On));
        }
        self.table.sounds((second - before) as f32, &mut self.orders)?;
        if self.speaker.world(&mut self.orders, !halted, sound::PAUSE) {
            self.table.world.again();
        }
        if happened || second > self.told + AGAIN {
            self.tell()?;
        } else if !halted && self.table.game.play.drifted {
            self.drifts()?;
        }
        Ok((second - before) as f32)
    }

    /// Whether a person sits in front of it. A film, a try and a program that plays go on whatever happens around them.
    fn is_played(&self) -> bool {
        is_played(&self.table.sits, self.watched.is_some(), self.tries || self.every.is_some())
    }

    /// Hands what he holds down to the one who walks. Nobody tells a window without the keys that one came up again, so there it is
    /// nothing, also while no picture is drawn.
    fn hold(&mut self) {
        if !self.window.has_focus() {
            self.lets_go();
        }
        let pad = self.table.game.menu.pad.is_some().then_some(&self.pad);
        let held = self.held.with(pad);
        if self.table.game.is_flying() {
            self.table.game.fly_input(held, self.fly_up, self.fly_down);
            if let Some(roam) = &mut self.table.game.roam {
                roam.held = Held::default();
            }
        } else if self.table.game.frozen {
            if let Some(roam) = &mut self.table.game.roam {
                roam.held = Held::default();
            }
        } else if let Some(roam) = &mut self.table.game.roam {
            roam.held = held;
        }
    }

    /// Nothing is held down any more, on the keys and on the controller.
    fn lets_go(&mut self) {
        self.held = Held::default();
        (self.fly_up, self.fly_down) = (false, false);
        self.pad.rest();
    }

    /// Whether he walks now, so that the mouse turns his view.
    fn walks(&mut self) -> bool {
        let name = self.table.scene().to_owned();
        let table = &mut *self.table;
        let Ok(open) = table.session.stage(&name) else { return false };
        !table.game.stands_still() && (table.game.is_flying() || (!table.game.frozen && !table.game.is_directed(&open.stage.plan)))
    }

    fn look(&mut self) -> Result<()> {
        if self.looked.elapsed() < LOOK || heaven_asset::packed().is_some() {
            return Ok(());
        }
        self.looked = Instant::now();
        let name = self.table.scene().to_owned();
        let before = self.table.session.stage(&name)?.stage.plan.key().to_owned();
        self.table.look(self.opened.elapsed().as_secs_f64());
        let stage = &self.table.session.stage(&name)?.stage;
        if stage.plan.key() != before {
            println!("{name} has a new plan");
            // A recording can be missing, and then the old ones go on.
            match Score::open(&stage.plan) {
                Ok(score) => self.table.score = Arc::new(score),
                Err(why) => eprintln!("{why:#}"),
            }
            self.speaker.change(self.table.score.clone());
            self.tell()?;
        }
        Ok(())
    }

    /// The next picture. One that he only tries is no reason to stop, whatever goes wrong with it, because the old one worked.
    fn picture(&mut self) -> Result<()> {
        self.draws().or_else(|why| {
            let refused = self.refuses(&format!("{why:#}"));
            self.stale |= refused;
            if refused { Ok(()) } else { Err(why) }
        })
    }

    fn draws(&mut self) -> Result<()> {
        let size: [u32; 2] = self.window.inner_size().into();
        if size.contains(&0) {
            self.tick()?;
            return Ok(());
        }
        let Some(chain) = &mut self.chain else { return Ok(()) };
        if self.stale || chain.size != size {
            if !chain.resize(&self.table.session.gpu, size)? {
                std::thread::sleep(Duration::from_millis(30));
                self.tick()?;
                return Ok(());
            }
            self.stale = false;
        }
        if self.autosaves() && self.table.game.menu.settles() {
            // Before the next picture and not after it, because the photo has no words and nobody may see it. He plays already, so the
            // disk does not hold him up.
            self.keeps_itself();
        }
        // While somebody drags its edge the old size is stretched, because new pictures take a moment to make.
        if self.resized.is_some_and(|at| at.elapsed() > Duration::from_millis(120)) || self.count == 0 {
            if self.resized.take().is_some() && self.window.fullscreen().is_none() {
                self.table.game.menu.sized(size);
            }
            self.fit();
        }
        self.table.session.gpu.catch_up()?;
        self.look()?;
        let passed = self.tick()?;
        let real = self.drawn.elapsed().as_secs_f64();
        self.drawn = Instant::now();
        self.lead += (real.min(0.05) - self.lead) * 0.05;
        let note = if self.table.game.times || self.table.shot.times {
            let name = self.table.scene().to_owned();
            let vram_mb = self.table.session.gpu.memory() >> 20;
            let table = &mut *self.table;
            table.session.stage(&name).ok().map(|open| table.game.hud_note(&open.stage.plan, real * 1000.0, self.longest, vram_mb))
        } else {
            None
        };
        self.table.draw(passed, real as f32, note.as_deref())?;
        self.grab();
        let shown = self.opened.elapsed().as_secs_f64();
        if self.told_first && self.every.is_some_and(|every| shown >= every * f64::from(self.shots)) {
            let (size, pixels) = self.table.pixels()?;
            let path: PathBuf = self.table.shot.out(&self.table.host, &format!("{}-play-{shown:06.2}.png", self.table.scene()));
            picture::save(&path, size, &pixels)?;
            println!("{}", path.display());
            self.shots += 1;
            // Keeping a picture is no hitch of the game.
            self.drawn = Instant::now();
        } else if self.count > 0 {
            self.sum += real;
            if real > self.longest.0 {
                self.longest = (real, self.clock.second());
            }
        }
        self.count += 1;
        let Some(chain) = &mut self.chain else { return Ok(()) };
        let (gpu, renderer) = self.table.session.renderer()?;
        let next = match chain.next(gpu)? {
            Turn::Draw(next) => next,
            Turn::Hidden => return Ok(()),
            Turn::Changed => {
                self.stale = true;
                return Ok(());
            }
        };
        let (cmd, _) = gpu.begin()?;
        chain.put_fit(&cmd, &next, renderer.picture());
        gpu.submit(Some(next.given), Some(next.drawn))?;
        self.window.pre_present_notify();
        self.stale = !chain.show(gpu, &next)?;
        if self.shows > 0 {
            self.shows -= 1;
            if self.shows == 0 {
                self.show();
            }
        } else {
            self.table.game.menu.shown();
        }
        Ok(())
    }

    /// False when the game is over.
    fn wish(&mut self, wish: Option<Wish>) -> Result<bool> {
        match wish {
            Some(Wish::Quit) => return Ok(false),
            Some(Wish::Picture) => {
                // One picture says that it takes a moment, and then the work begins.
                self.shows = 2;
                self.table.game.menu.busy = true;
                return Ok(true);
            }
            Some(Wish::Save(slot)) => {
                let went = self.keep(slot);
                self.table.game.menu.saved(slot, went);
                return Ok(true);
            }
            Some(Wish::Load(slot)) => self.goes = Some(Goes::Opens(Some(slot))),
            Some(Wish::New) => self.goes = Some(Goes::Opens(None)),
            Some(Wish::Open { scene, at, story }) => self.goes = Some(Goes::Debug { scene, at, story }),
            Some(Wish::Seek(second)) => {
                if let Err(why) = self.table.seek_to(second) {
                    self.table.game.debug_notice(format!("{why:#}"));
                }
            }
            Some(Wish::Restore(kept)) => self.goes = Some(Goes::Restore(kept)),
            None => {}
        }
        self.tell()?;
        Ok(true)
    }

    /// The window and the picture as he chose them. What does not work here goes back at once.
    fn show(&mut self) {
        self.shows = 0;
        self.table.game.menu.busy = false;
        let looks = self.table.game.menu.settings.looks;
        if self.window.fullscreen().is_some() != looks.full {
            self.window.set_fullscreen(looks.full.then_some(Fullscreen::Borderless(None)));
        }
        let window = looks.window_on(self.window.current_monitor().map_or([0; 2], |it| it.size().into()));
        if !looks.full && self.window.inner_size() != PhysicalSize::new(window[0], window[1]) {
            let _ = self.window.request_inner_size(PhysicalSize::new(window[0], window[1]));
        }
        self.table.shot.settle = settle(&looks);
        if let Some(chain) = &mut self.chain {
            self.stale |= chain.steady != looks.steady;
            chain.steady = looks.steady;
        }
        self.fit();
    }

    /// Makes the pictures as large as they have to be now.
    fn fit(&mut self) {
        let (looks, Some(chain)) = (self.table.game.menu.settings.looks, &self.chain) else { return };
        self.table.shot.size = looks.inside(chain.size);
        let table = &mut *self.table;
        if let Err(why) = table.session.ready(&table.shot) {
            self.refuses(&format!("{why:#}"));
        }
        self.can();
    }

    /// The new picture does not work here, so the old one comes back. False when he tries none.
    fn refuses(&mut self, why: &str) -> bool {
        tell::log(why);
        let tried = self.table.game.menu.fails(why);
        if tried {
            self.show();
        }
        tried
    }

    /// Tells the pages what this card and this screen can do.
    fn can(&mut self) {
        let network = self.table.session.has_network();
        let screen: [u32; 2] = self.window.current_monitor().map_or([0; 2], |it| it.size().into());
        let now = self.table.shot.size;
        // Some screens do not say how large they are.
        let screen = if screen[0] == 0 { [now[0].max(1920), now[1].max(1080)] } else { screen };
        let menu = &mut self.table.game.menu;
        menu.can = Can { network, screen, now, pad: menu.can.pad };
    }

    fn key(&mut self, key: Key) -> Result<bool> {
        let name = self.table.scene().to_owned();
        let table = &mut *self.table;
        let wish = table.game.key(&table.session.stage(&name)?.stage.plan, key);
        self.wish(wish)
    }

    /// While he walks the mouse turns his view, and has no arrow and no edge.
    fn grab(&mut self) {
        let wanted = self.walks() && self.window.has_focus();
        if wanted != self.grabbed {
            let mode = if wanted { CursorGrabMode::Locked } else { CursorGrabMode::None };
            if self.window.set_cursor_grab(mode).or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined)).is_ok() || !wanted {
                self.grabbed = wanted;
            }
        }
        if self.table.game.stands_still() {
            self.held = Held::default();
            (self.fly_up, self.fly_down) = (false, false);
        }
        let pad = self.table.game.menu.pad.is_some();
        self.window.set_cursor_visible(!wanted && !pad && (self.table.game.stands_still() || self.moved.elapsed() < Duration::from_secs(2)));
    }

    /// A key or a button of the mouse goes down or up. False when the game is over.
    fn press(&mut self, code: &str, down: bool, again: bool) -> Result<bool> {
        let menu = &mut self.table.game.menu;
        if menu.waits() {
            if down && !again {
                menu.caught(code);
            }
            return Ok(true);
        }
        for does in menu.settings.keys.does(code) {
            match does {
                Does::Ahead => self.held.ahead = down,
                Does::Back => self.held.back = down,
                Does::Left => self.held.left = down,
                Does::Right => self.held.right = down,
                Does::Run => self.held.hurries = down,
                Does::Use | Does::Jump | Does::Crouch => {
                    if does == Does::Use {
                        self.held.uses = down;
                    } else if does == Does::Jump {
                        self.fly_up = down;
                    } else if does == Does::Crouch {
                        self.fly_down = down;
                    }
                    let key = match does {
                        Does::Use => Key::Use,
                        Does::Jump => Key::Jump,
                        _ => Key::Crouch,
                    };
                    if down && !again && !self.table.game.stands_still() && !self.table.game.is_flying() && !self.table.game.frozen && !self.key(key)? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// Everything that somebody does with a controller. False when the game is over.
    fn pads(&mut self) -> Result<bool> {
        let seconds = self.listened.elapsed().as_secs_f32().min(0.1);
        self.listened = Instant::now();
        let Some(pads) = &mut self.pads else { return Ok(true) };
        let before = pads.active();
        let (news, make) = (pads.listen(), pads.make());
        if pads.active() != before {
            // Held buttons and the stick/trigger takeover latch belonged to the old device.
            self.pad.rest();
        }
        [self.pad.left, self.pad.right] = pads.sticks();
        self.pad.triggers = pads.triggers();
        self.table.game.menu.can.pad = make;
        // Somebody who does something else on his computer does not play.
        if !self.window.has_focus() {
            self.pad.rest();
            return Ok(true);
        }
        let mut pressed = Vec::new();
        for it in news {
            match it {
                News::Press(button, down) => {
                    self.pad.press(button, down);
                    pressed.extend(down.then_some(button));
                }
                News::Gone => {
                    self.pad.rest();
                    // It fell out of his hands, so the game waits for him.
                    if self.table.game.menu.pad.is_some() && !self.table.game.stands_still() && !self.key(Key::Escape)? {
                        return Ok(false);
                    }
                    self.holds(None);
                }
            }
        }
        if self.pad.takes() || !pressed.is_empty() {
            self.holds(make);
        }
        let plays = self.table.game.menu.pad.is_some();
        // Where the left stick does not walk, it goes through what there is to choose.
        let walks = self.walks();
        let page = self.table.game.page();
        pressed.extend(self.pad.steps(seconds, plays && !walks, page));
        for button in pressed {
            let front = self.table.game.stands_still();
            if self.table.game.menu.waits() {
                // He is asked for a key, and this is none. It leaves everything as it was.
                self.key(Key::Escape)?;
                continue;
            }
            if let Some(key) = pad::key(button, front) {
                if !self.key(key)? {
                    return Ok(false);
                }
                // A button that opened something does not also choose something in it.
                if front != self.table.game.stands_still() {
                    break;
                }
            }
        }
        let look = self.pad.look(seconds, self.table.game.menu.settings.stick);
        if walks && plays {
            if self.table.game.is_flying() {
                self.table.game.fly_look(look);
            } else if !self.table.game.frozen {
                if let Some(roam) = &mut self.table.game.roam {
                    roam.look += look;
                }
            }
        }
        Ok(true)
    }

    /// The words on the screen show the buttons of this controller, or the keys again.
    fn holds(&mut self, make: Option<pad::Make>) {
        let menu = &mut self.table.game.menu;
        if menu.pad != make {
            menu.holds(make);
        }
    }

    /// Tells the program that plays what is on the screen, and does what it asked.
    fn watches(&mut self) -> Result<()> {
        let Some(watched) = &mut self.watched else { return Ok(()) };
        watched.answers(&self.table, self.pads.as_mut());
        let window = watched::Window { second: self.clock.second(), focus: self.window.has_focus(), grabbed: self.grabbed, ms: self.lead * 1000.0 };
        watched.tells(&mut self.table, &window)
    }

    fn event(&mut self, event: WindowEvent) -> Result<bool> {
        if self.aside.is_some() {
            self.meanwhile(&event);
            return Ok(true);
        }
        let goes = self.happens(event)?;
        if goes {
            self.sets_off()?;
        }
        Ok(goes)
    }

    fn happens(&mut self, event: WindowEvent) -> Result<bool> {
        match event {
            WindowEvent::CloseRequested => return Ok(false),
            WindowEvent::Resized(_) => self.resized = Some(Instant::now()),
            WindowEvent::RedrawRequested => {
                if !self.pads()? {
                    return Ok(false);
                }
                self.picture()?;
                self.watches()?;
                self.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => return self.typed(&event),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::Focused(false) => {
                self.lets_go();
                self.grab();
            }
            WindowEvent::CursorMoved { position, .. } => {
                // The mouse counts pixels of the window, and the picture can have others for a moment.
                let (window, size) = (self.window.inner_size(), self.table.shot.size);
                let was = self.mouse;
                self.mouse =
                    vec2(position.x as f32 * size[0] as f32 / window.width.max(1) as f32, position.y as f32 * size[1] as f32 / window.height.max(1) as f32);
                self.moved = Instant::now();
                // A desk that shakes is no hand on the mouse.
                if was.distance(self.mouse) > 2.0 {
                    self.holds(None);
                }
                self.table.game.point(self.mouse);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let (down, at) = (state == ElementState::Pressed, self.mouse);
                let (waits, still) = (self.table.game.menu.waits(), self.table.game.stands_still());
                if down {
                    self.holds(None);
                }
                if !self.press(mouse(button), down, false)? {
                    return Ok(false);
                }
                if down && button == MouseButton::Left && !waits && still == self.table.game.stands_still() {
                    let name = self.table.scene().to_owned();
                    let table = &mut *self.table;
                    let wish = table.game.click(&table.session.stage(&name)?.stage.plan, at);
                    return self.wish(wish);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(by) => by.y / 40.0,
                };
                if lines != 0.0 {
                    return self.key(if lines > 0.0 { Key::Up } else { Key::Down });
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn typed(&mut self, event: &KeyEvent) -> Result<bool> {
        let (down, still, types) = (event.state == ElementState::Pressed, self.table.game.stands_still(), self.table.game.types());
        let code = if let PhysicalKey::Code(code) = event.physical_key { format!("{code:?}") } else { "Unidentified".into() };
        let waits = self.table.game.menu.waits();
        // Whoever holds a key while a page comes did not mean that page.
        let page = self.table.game.page();
        if down && !event.repeat {
            self.from = Some((code.clone(), page));
            self.holds(None);
            // Without Shift, with which he runs, or another one that is down.
            if let winit::keyboard::Key::Character(printed) = event.key_without_modifiers() {
                let menu = &mut self.table.game.menu;
                if menu.settings.keys.learn(&code, &printed) {
                    menu.keep();
                }
            }
        } else if down && self.from.as_ref().is_none_or(|it| it.0 != code || it.1 != page) {
            return Ok(true);
        }
        // While typing in the debug search box, only key releases pass through so nothing gets stuck.
        if (!types || !down) && !self.press(&code, down, event.repeat)? {
            return Ok(false);
        }
        if waits || !down {
            return Ok(true);
        }
        if code == "F11" && !event.repeat {
            let wish = Menu::fill(&mut self.table.game.menu);
            return self.wish(Some(wish));
        }
        // A key that opened something does not also choose something in it.
        if still != self.table.game.stands_still() {
            return Ok(true);
        }
        let ctrl_or_alt = self.modifiers.control_key() || self.modifiers.alt_key() || self.modifiers.super_key();
        for key in keys(event, still, types, self.modifiers.shift_key(), ctrl_or_alt) {
            if !self.key(key)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn close(mut self) {
        if self.count > 1 {
            println!(
                "{} pictures, {:.1} ms on average, the longest {:.1} ms at {:.1} s{}",
                self.count,
                self.sum / f64::from(self.count - 1) * 1000.0,
                self.longest.0 * 1000.0,
                self.longest.1,
                if self.speaker.is_there() { "" } else { ", without a sound card" }
            );
        }
        // A scene can still be opening when the window breaks, and the card finishes that before anything of it goes.
        if let Some(table) = self.table.after(self.aside.take().map(|it| it.work)) {
            table.session.gpu.idle();
        }
        self.chain = None;
    }
}

impl Player {
    fn guard(&mut self, events: &ActiveEventLoop, result: Result<bool>) {
        match result {
            Ok(true) => return,
            Ok(false) => {
                if self.open.as_mut().is_some_and(|it| !it.leaves()) {
                    return;
                }
            }
            Err(why) => self.wrong = Some(why),
        }
        if let Some(open) = self.open.take() {
            open.close();
        }
        events.exit();
    }
}

impl Player {
    /// Opens the window with the picture that he chose.
    fn start(&mut self, events: &ActiveEventLoop, wanted: Wanted, looks: Looks) {
        match Opening::new(events, wanted.clone(), looks) {
            Ok(opening) => self.opening = Some(opening),
            Err(why) => self.again(events, wanted, looks, why),
        }
    }

    /// When that does not start it opens with the standard one.
    fn again(&mut self, events: &ActiveEventLoop, wanted: Wanted, looks: Looks, why: anyhow::Error) {
        let usual = Looks::default();
        if looks == usual {
            return self.guard(events, Err(why.context("the game does not open")));
        }
        tell::log(&format!("the picture that was chosen does not start: {why:#}"));
        self.start(events, wanted, usual);
    }

    /// The window while the game is being made.
    fn opens(&mut self, events: &ActiveEventLoop) {
        let Some(opening) = &mut self.opening else { return };
        if !opening.work.is_finished() {
            let shown = opening.shows();
            if shown.is_err() {
                self.guard(events, shown.map(|()| true));
            }
            return;
        }
        let Some(Opening { chain: Some(chain), window, work, wanted, looks, began, watched, .. }) = self.opening.take() else { return };
        match made(work).and_then(|table| Playing::new(table, (chain, window, wanted.clone(), watched), began)) {
            Ok(open) => {
                open.window.request_redraw();
                self.open = Some(open);
            }
            Err(why) => self.again(events, wanted, looks, why),
        }
    }
}

impl ApplicationHandler for Player {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if let Some(wanted) = self.wanted.take() {
            self.start(events, wanted, Settings::open(&settings::home()).looks);
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if self.opening.is_some() && matches!(event, WindowEvent::CloseRequested) {
            return events.exit();
        }
        let Some(open) = &mut self.open else { return };
        let result = open.event(event).map(|goes| goes && open.until.is_none_or(|until| open.clock.second() < until));
        self.guard(events, result);
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        let (DeviceEvent::MouseMotion { delta }, Some(open)) = (event, &mut self.open) else { return };
        if !open.grabbed || open.aside.is_some() {
            return;
        }
        let turns = open.table.game.menu.settings.mouse;
        let by = vec2(delta.0 as f32, delta.1 as f32);
        // The window counts down and he looks up.
        let look = turns.turn(vec2(by.x, -by.y)) * MOUSE * vec2(-1.0, 1.0);
        if open.table.game.is_flying() {
            open.table.game.fly_look(look);
        } else if !open.table.game.frozen {
            if let Some(roam) = &mut open.table.game.roam {
                roam.look += look;
            }
        }
        if by.length() > 2.0 {
            open.holds(None);
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        self.opens(events);
        let wait = if self.opening.is_some() || self.open.as_ref().is_some_and(|it| it.aside.is_some()) { 15 } else { 50 };
        events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(wait)));
        let Some(open) = &mut self.open else { return };
        if open.aside.is_some() {
            let result = open.aside();
            return self.guard(events, result);
        }
        // A window that nobody sees is not asked for pictures. What nobody plays goes on, with its sound.
        let result = if open.drawn.elapsed() > Duration::from_millis(200) {
            open.tick().and_then(|_| open.sets_off()).map(|()| open.until.is_none_or(|until| open.clock.second() < until))
        } else {
            Ok(true)
        };
        self.guard(events, result);
    }
}

/// How a picture settles that he chose. The network does nothing on a card without one.
fn settle(looks: &Looks) -> Settle {
    let quality = match looks.picture {
        Picture::Low => Quality::Performance,
        Picture::Normal => Quality::Quality,
        Picture::High => Quality::Whole,
    };
    if looks.smooth == Smooth::Own { Settle::Own(quality) } else { Settle::Network(quality) }
}

/// Whether nobody else plays: no answers that were given before, no `program`, and nothing that somebody `tries`.
fn is_played(sits: &StandIn, program: bool, tries: bool) -> bool {
    !program && !tries && sits.otherwise.is_none() && sits.answers.is_empty()
}

/// A button of the mouse as a key that somebody can put something on.
fn mouse(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "MouseLeft",
        MouseButton::Right => "MouseRight",
        MouseButton::Middle => "MouseMiddle",
        MouseButton::Back => "MouseBack",
        MouseButton::Forward => "MouseForward",
        MouseButton::Other(_) => "Unidentified",
    }
}

/// What a key on the keyboard always means, whatever he put on it. `still` is with something in front of the game, and `types` is while
/// typing into the debug search box.
fn keys(event: &KeyEvent, still: bool, types: bool, shift: bool, ctrl_or_alt: bool) -> Vec<Key> {
    map_key(&event.logical_key, event.physical_key, event.text.as_deref(), event.repeat, still, types, shift, ctrl_or_alt)
}

fn map_key(
    logical: &winit::keyboard::Key,
    physical: PhysicalKey,
    text: Option<&str>,
    repeat: bool,
    still: bool,
    types: bool,
    shift: bool,
    ctrl_or_alt: bool,
) -> Vec<Key> {
    if let winit::keyboard::Key::Named(named) = logical {
        let mapped = match named {
            NamedKey::Escape if !repeat => Some(Key::Escape),
            NamedKey::F10 if !repeat => Some(Key::Debug),
            NamedKey::ArrowUp => Some(Key::Up),
            NamedKey::ArrowDown => Some(Key::Down),
            NamedKey::ArrowLeft => Some(Key::Left),
            NamedKey::ArrowRight => Some(Key::Right),
            NamedKey::PageUp => Some(Key::Far(-1)),
            NamedKey::PageDown => Some(Key::Far(1)),
            NamedKey::Enter if !repeat => Some(Key::Enter),
            NamedKey::Tab if still && !repeat => Some(if shift { Key::Before } else { Key::Tab }),
            NamedKey::Backspace => Some(Key::Back),
            _ => None,
        };
        if let Some(key) = mapped {
            return vec![key];
        }
    }
    if !repeat && matches!(physical, PhysicalKey::Code(KeyCode::F10)) {
        return vec![Key::Debug];
    }
    if types {
        if ctrl_or_alt {
            return Vec::new();
        }
        return text.into_iter().flat_map(|text| text.chars()).filter(|it| !it.is_control()).map(Key::Letter).collect();
    }
    if repeat {
        return Vec::new();
    }
    // The place of a key counts and not what is printed on it, so numbers work on every keyboard.
    let PhysicalKey::Code(code) = physical else { return Vec::new() };
    let number = match code {
        KeyCode::Digit1 | KeyCode::Numpad1 => 1,
        KeyCode::Digit2 | KeyCode::Numpad2 => 2,
        KeyCode::Digit3 | KeyCode::Numpad3 => 3,
        KeyCode::Digit4 | KeyCode::Numpad4 => 4,
        KeyCode::Digit5 | KeyCode::Numpad5 => 5,
        KeyCode::Digit6 | KeyCode::Numpad6 => 6,
        KeyCode::Digit7 | KeyCode::Numpad7 => 7,
        KeyCode::Digit8 | KeyCode::Numpad8 => 8,
        KeyCode::Digit9 | KeyCode::Numpad9 => 9,
        _ => return text.filter(|_| still && !ctrl_or_alt).and_then(|it| it.chars().next()).map(Key::Letter).into_iter().collect(),
    };
    vec![Key::Number(number)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_person_who_goes_away_stops_the_game() {
        assert!(is_played(&StandIn::default(), false, false));
        assert!(!is_played(&StandIn::default(), true, false), "a program that plays");
        assert!(!is_played(&StandIn::default(), false, true), "a try");
        let film = StandIn { otherwise: Some(1), ..StandIn::default() };
        assert!(!is_played(&film, false, false) && !is_played(&StandIn::new("1,2"), false, false), "answers that were given before");
    }

    #[test]
    fn debug_key_mapping_handles_f10_tabs_and_search_typing() {
        let named = winit::keyboard::Key::Named;
        // F10 opens/closes debug, and repeats are ignored.
        assert_eq!(map_key(&named(NamedKey::F10), PhysicalKey::Code(KeyCode::F10), None, false, false, false, false, false), vec![Key::Debug]);
        assert!(map_key(&named(NamedKey::F10), PhysicalKey::Code(KeyCode::F10), None, true, true, true, false, false).is_empty());

        // Tab and Shift+Tab switch pages when an overlay is open.
        assert_eq!(map_key(&named(NamedKey::Tab), PhysicalKey::Code(KeyCode::Tab), None, false, true, true, false, false), vec![Key::Tab]);
        assert_eq!(map_key(&named(NamedKey::Tab), PhysicalKey::Code(KeyCode::Tab), None, false, true, true, true, false), vec![Key::Before]);

        // While typing in the debug search box, digits and spaces are letters, and Ctrl combos are ignored.
        let ch_one = winit::keyboard::Key::Character("1".into());
        assert_eq!(map_key(&ch_one, PhysicalKey::Code(KeyCode::Digit1), Some("1"), false, true, true, false, false), vec![Key::Letter('1')]);
        assert_eq!(map_key(&ch_one, PhysicalKey::Code(KeyCode::Digit1), Some("1"), false, false, false, false, false), vec![Key::Number(1)]);
        assert_eq!(map_key(&named(NamedKey::Space), PhysicalKey::Code(KeyCode::Space), Some(" "), false, true, true, false, false), vec![Key::Letter(' ')]);
        let ch_a = winit::keyboard::Key::Character("a".into());
        assert!(map_key(&ch_a, PhysicalKey::Code(KeyCode::KeyA), Some("a"), false, true, true, false, true).is_empty());
        assert!(map_key(&ch_a, PhysicalKey::Code(KeyCode::KeyA), Some("a"), false, false, false, false, false).is_empty());
    }
}
