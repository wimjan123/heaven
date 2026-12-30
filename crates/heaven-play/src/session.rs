//! An open engine that keeps what it loaded: the card, everything on it, and the scenes and places that somebody drew.

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Context, Result};
use heaven_asset::{
    live::{self, Watch},
    seen::Seen,
};
use heaven_gpu::Gpu;
use heaven_render::{Frame, Renderer, Settle};
use heaven_scene::{Library, Stage, place::Place, tracks::Settles};

use crate::{Host, Now, Shot, Weathers};

/// Something that is open, and what happened when somebody opened it again. In a game that goes on the last one that worked stays.
struct Opened<T> {
    it: T,
    /// It has to be opened again before the next picture.
    stale: bool,
    /// Why that did not work, and who notices when it is worth another try.
    fails: Option<(String, Watch)>,
    /// Monotonic tick of the most recent access, for LRU VRAM eviction.
    last_used: u64,
}

impl<T> Opened<T> {
    fn is_due(&self) -> bool {
        self.stale || self.fails.as_ref().is_some_and(|it| it.1.changed())
    }
}

pub struct Session {
    // In the order in which they have to go.
    renderer: Option<Renderer>,
    pub library: Library,
    root: PathBuf,
    /// Each with the last attempted plan stamp (for reload tracking) and the stamp of the currently loaded stage.
    stages: BTreeMap<String, (Opened<Stage>, Seen, Seen)>,
    places: BTreeMap<String, Opened<Place>>,
    /// The place or the scene that somebody drew last.
    drawn: String,
    /// How many times shapes were let go and people were dressed otherwise when somebody last asked.
    known: (u32, u32),
    /// Goes up when what is on the card has to be fetched again, for whoever keeps something of it outside a stage or a place.
    pub renewed: u32,
    weather: Option<Box<dyn Weathers>>,
    lazy_places: bool,
    use_tick: u64,
    pub gpu: Gpu,
}

/// What draws a stage, all at once.
pub struct Open<'a> {
    pub gpu: &'a mut Gpu,
    pub renderer: &'a mut Renderer,
    pub stage: &'a mut Stage,
    pub library: &'a mut Library,
    /// File revision of `plan.json` captured before `stage` was opened.
    pub plan_seen: &'a Seen,
    weather: Option<&'a mut Box<dyn Weathers>>,
}

impl Open<'_> {
    /// What the weather of the last picture does to soft ground, when the game says so.
    pub fn settles(&self) -> Option<Settles> {
        self.weather.as_ref()?.settles(self.stage.climate.as_ref())
    }

    /// The weather over a frame that is ready but for its words.
    pub fn weather(&mut self, seconds: f64, passed: f32, frame: &mut Frame) -> Result<()> {
        let Some(weather) = &mut self.weather else { return Ok(()) };
        let stage = &*self.stage;
        let now = Now {
            climate: stage.climate.as_ref(),
            has_sky: frame.outside.is_some(),
            open: stage.open_above(frame.camera.eye),
            lee: stage.climate.as_ref().map_or(1.0, |it| stage.lee(frame.camera.eye, it.wind())),
            wears: &|switch| stage.viewer_wears(switch),
            seconds,
            passed,
            cut: frame.cut,
        };
        weather.fill(&now, self.gpu, self.renderer, frame)
    }
}

impl Session {
    /// On a card that is open already, such as the one of a window.
    pub fn new(host: &Host, gpu: Gpu, shot: &Shot) -> Result<Self> {
        Self::new_with_sharpest(host, gpu, shot, 4096)
    }

    pub fn new_with_sharpest(host: &Host, mut gpu: Gpu, shot: &Shot, sharpest: u32) -> Result<Self> {
        let _span = heaven_asset::trace::span("session", "session.new");
        let mut renderer = {
            let _s = heaven_asset::trace::span("session", "session.renderer_new");
            Renderer::with_config(&mut gpu, host.render(shot.size, shot.settle)?)?
        };
        renderer.sharpest = sharpest;
        let library = {
            let _s = heaven_asset::trace::span("session", "session.library_new");
            Library::new(&host.home, &host.root, &host.rules())?
        };
        let weather = {
            let _s = heaven_asset::trace::span("session", "session.weathers_open");
            host.weathers.map(|it| it(&host.root)).transpose()?
        };
        Ok(Self {
            library,
            renderer: Some(renderer),
            root: host.root.clone(),
            stages: BTreeMap::new(),
            places: BTreeMap::new(),
            drawn: String::new(),
            known: (0, 0),
            renewed: 0,
            weather,
            lazy_places: false,
            use_tick: 0,
            gpu,
        })
    }

    /// Defer loading secondary places of multi-place scenes until a frame enters them (interactive editors).
    pub fn set_lazy_places(&mut self, lazy: bool) {
        self.lazy_places = lazy;
    }

    fn plan(&self, scene: &str) -> PathBuf {
        self.root.join(format!("Saved/Scenes/{scene}/plan.json"))
    }

    pub fn has_plan(&self, scene: &str) -> bool {
        self.plan(scene).exists()
    }

    /// Takes over the size, and everything that changed on disk since the last time.
    pub fn ready(&mut self, shot: &Shot) -> Result<()> {
        self.resize(shot.size)?;
        let renderer = self.renderer.as_mut().context("a closed engine")?;
        renderer.settle = shot.settle;
        renderer.refresh(&self.gpu)?;
        let again = self.library.refresh(&mut self.gpu, renderer);
        // Also when something is wrong, because what was let go before that is gone.
        let (known, now) = (self.known, (self.library.round, self.library.dressed));
        self.known = now;
        if matches!(again, Ok(true)) || now != known {
            // Something that was hidden shows now, or the other way around, and that is decided while loading.
            self.places.values_mut().for_each(|it| it.it.is_stale());
            self.stages.values_mut().for_each(|it| it.0.stale = true);
            self.renewed += 1;
        }
        let root = &self.root;
        for (scene, (stage, was, _)) in &mut self.stages {
            stage.stale |= !was.is_still(&root.join(format!("Saved/Scenes/{scene}/plan.json")));
        }
        again.map(|_| ())
    }

    pub fn resize(&mut self, size: [u32; 2]) -> Result<()> {
        let renderer = self.renderer.as_mut().context("a closed engine")?;
        if renderer.size() != size {
            self.gpu.idle();
            renderer.resize(&mut self.gpu, size)?;
        }
        Ok(())
    }

    pub fn has_network(&self) -> bool {
        self.renderer.as_ref().is_some_and(Renderer::has_network)
    }

    /// Mark the cached stage for `scene` stale if its `plan.json` changed on disk.
    pub fn check_plan(&mut self, scene: &str) {
        let file = self.plan(scene);
        if let Some((opened, was, _)) = self.stages.get_mut(scene)
            && !was.is_still(&file)
        {
            opened.stale = true;
        }
    }

    pub fn stage(&mut self, scene: &str) -> Result<Open<'_>> {
        let file = self.plan(scene);
        let renderer = self.renderer.as_mut().context("a closed engine")?;
        scene.clone_into(&mut self.drawn);
        self.use_tick += 1;
        let tick = self.use_tick;
        if self.stages.get(scene).is_none_or(|it| it.0.is_due()) {
            let _s = heaven_asset::trace::span_detail("session", "session.stage_open", || scene.to_owned());
            let seen = Seen::of(&file);
            let lazy = self.lazy_places;
            let (made, watch) = Watch::over(|| {
                if lazy {
                    Stage::open_lazy(&mut self.gpu, renderer, &mut self.library, &self.root, scene)
                } else {
                    Stage::open(&mut self.gpu, renderer, &mut self.library, &self.root, scene)
                }
            });
            match (made, self.stages.get_mut(scene)) {
                (Ok(it), _) => drop(self.stages.insert(scene.into(), (Opened { it, stale: false, fails: None, last_used: tick }, seen.clone(), seen))),
                (Err(why), Some((known, was, _))) if live::is_on() => (known.stale, known.fails, *was) = (false, Some((format!("{why:#}"), watch)), seen),
                (Err(why), _) => return Err(why),
            }
        }
        let entry = self.stages.get_mut(scene).context("just opened")?;
        entry.0.last_used = tick;
        let stage = &mut entry.0.it;
        let plan_seen = &entry.2;
        {
            let _s = heaven_asset::trace::span_detail("session", "session.stage_refresh", || scene.to_owned());
            stage.refresh(&mut self.gpu, renderer, &mut self.library)?;
        }
        Ok(Open { gpu: &mut self.gpu, renderer, stage, library: &mut self.library, plan_seen, weather: self.weather.as_mut() })
    }

    /// Clears interactive play overrides on every cached stage before switching back to staged film capture.
    pub fn reset_play_states(&mut self) {
        self.stages.values_mut().for_each(|(stage, _, _)| stage.it.reset_play_state());
    }

    /// Lets go of every scene but this one, so that a long game fits on the card.
    pub fn only(&mut self, scene: &str) {
        self.gpu.idle();
        self.stages.retain(|name, _| name == scene);
        if let Some(renderer) = &mut self.renderer {
            self.library.tidy(renderer);
        }
    }

    /// Evict the least-recently-used cached stages (never evicting `keep`) whenever GPU memory
    /// exceeds `budget_bytes`. No-op with zero synchronization while usage stays within budget.
    pub fn evict_lru_over(&mut self, keep: &str, budget_bytes: u64) -> usize {
        if self.gpu.memory() <= budget_bytes || self.stages.is_empty() {
            return 0;
        }
        let mut evicted = 0usize;
        while self.gpu.memory() > budget_bytes {
            let oldest =
                self.stages.iter().filter(|(name, _)| name.as_str() != keep).min_by_key(|(_, (opened, _, _))| opened.last_used).map(|(name, _)| name.clone());
            let Some(victim) = oldest else { break };
            self.gpu.idle();
            self.stages.remove(&victim);
            if let Some(renderer) = &mut self.renderer {
                self.library.tidy(renderer);
            }
            self.gpu.idle();
            evicted += 1;
        }
        evicted
    }

    /// A place by itself.
    pub fn place(&mut self, name: &str) -> Result<(&mut Gpu, &mut Renderer, &Place)> {
        let renderer = self.renderer.as_mut().context("a closed engine")?;
        let (data, map) = (self.root.join("BuildData"), format!("/Game/{name}/{name}"));
        name.clone_into(&mut self.drawn);
        if self.places.get(name).is_none_or(Opened::is_due) {
            let it = Place::open(&mut self.gpu, renderer, &mut self.library, &map, &data)?;
            self.places.insert(name.into(), Opened { it, stale: false, fails: None, last_used: 0 });
        }
        let place = &mut self.places.get_mut(name).context("just opened")?.it;
        place.refresh(&mut self.gpu, renderer, &mut self.library)?;
        Ok((&mut self.gpu, renderer, place))
    }

    /// What is wrong with the files of what is drawn now, and what could not be loaded.
    pub fn wrong(&self) -> Vec<String> {
        let stage = self.stages.get(&self.drawn).into_iter().flat_map(|(it, _, _)| it.it.wrong().chain(it.fails.as_ref().map(|it| &it.0)));
        stage.chain(&self.library.notes).cloned().collect()
    }

    pub fn renderer(&mut self) -> Result<(&mut Gpu, &mut Renderer)> {
        Ok((&mut self.gpu, self.renderer.as_mut().context("a closed engine")?))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(renderer) = self.renderer.take() {
            self.gpu.idle();
            renderer.close(&self.gpu);
        }
    }
}

/// How many pictures go before one that is kept, so that light and the network have settled.
pub fn early(settle: Settle) -> u32 {
    if matches!(settle, Settle::Patience(_)) { 0 } else { 40 }
}
