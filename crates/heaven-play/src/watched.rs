//! Somebody else than a person at the keys: a program that has the window, sends it real keys and a real mouse, and hears here what is on
//! the screen, so that it needs no eyes. It listens at a port of this computer, and gets one line of JSON for every picture. What it asks
//! back is a way over the floor, or a button of a controller that is only made up.

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    sync::mpsc::{Receiver, Sender, channel},
    time::Instant,
};

use anyhow::{Context, Result};
use glam::Vec3;
use heaven_game::way::Search;
use serde_json::{Value, json};

use crate::{pads::Pads, table::Table, waits::Waits};

pub struct Watched {
    out: Sender<String>,
    asks: Receiver<Value>,
    /// The way that he asked for, where it goes, and how long it takes so far.
    /// The place where it looks for a way as well, because its numbers mean nothing in another one.
    looks: Option<(Search, Vec3, Instant, String)>,
}

/// Spots of a way that it looks at for one picture, so that the game goes on meanwhile.
const SPOTS: usize = 1500;

/// Doors this far away are worth a word, in metres.
const DOORS: f32 = 5.0;

fn list(at: Vec3) -> Value {
    json!(at.to_array().map(|it| (it * 1000.0).round() / 1000.0))
}

fn point(from: &Value) -> Option<Vec3> {
    let it: Vec<f32> = from.as_array()?.iter().filter_map(|it| it.as_f64().map(|it| it as f32)).collect();
    Some(Vec3::new(*it.first()?, *it.get(1)?, *it.get(2)?))
}

/// What only the window knows.
pub struct Window {
    pub second: f64,
    pub focus: bool,
    pub grabbed: bool,
    pub ms: f64,
}

impl Watched {
    /// Nothing is drawn now but that he has to wait, and why.
    pub fn waits(&self, waits: &Waits) {
        let (seconds, says) = waits.told();
        // Nobody is left to hear it when the other program is gone.
        let _ = self.out.send(format!("{}\n", json!({ "opens": seconds, "says": says })));
    }

    /// `at` is where the other program listens, such as `127.0.0.1:4000`.
    pub fn new(at: &str) -> Result<Self> {
        let stream = TcpStream::connect(at).with_context(|| format!("nobody listens at {at}"))?;
        stream.set_nodelay(true)?;
        let (mut writes, reads) = (stream.try_clone()?, BufReader::new(stream));
        let (out, lines) = channel::<String>();
        std::thread::spawn(move || lines.into_iter().try_for_each(|line| writes.write_all(line.as_bytes())));
        let (heard, asks) = channel();
        std::thread::spawn(move || {
            for line in reads.lines().map_while(Result::ok) {
                let sent = serde_json::from_str(&line).map(|it| heard.send(it));
                if !matches!(sent, Ok(Ok(()))) {
                    eprintln!("nobody understands {line}");
                }
            }
        });
        Ok(Self { out, asks, looks: None })
    }

    fn says(&self, what: &Value) {
        // The other one can be gone, and the game goes on.
        let _ = self.out.send(format!("{what}\n"));
    }

    /// Does what the other program asked since the last picture.
    pub fn answers(&mut self, table: &Table, pads: Option<&mut Pads>) {
        let asks: Vec<Value> = self.asks.try_iter().collect();
        if let Some(pads) = pads {
            asks.iter().filter_map(|it| it.get("pad")).for_each(|it| pads.plays(it));
        }
        for ask in asks.iter().filter_map(|it| it.get("way")) {
            let (Some(roam), Some(to)) = (&table.game.roam, point(&ask["to"])) else {
                self.says(&json!({"way": null}));
                continue;
            };
            let solids = &roam.ground.solids;
            solids.fetch(to, 4.0);
            // What he wants stands on something, or somebody has it at the height of the eyes.
            let to = solids.floor(to, 0.1, 3.0, 0.1).map_or(to, |it| to.with_z(it.high));
            let people: Vec<Vec3> = table.around().people.iter().map(|it| it.1).collect();
            solids.fetch((roam.walker.feet + to) / 2.0, roam.walker.feet.distance(to) / 2.0 + 8.0);
            self.looks =
                Some((Search::new(roam.walker.feet, to, ask["within"].as_f64().unwrap_or(0.4) as f32, &people), to, Instant::now(), roam.ground.name.clone()));
        }
        let (Some((search, to, began, place)), Some(roam)) = (&mut self.looks, &table.game.roam) else { return };
        if *place != roam.ground.name {
            self.looks = None;
            self.says(&json!({"way": null}));
            return;
        }
        let doors = roam.opens(false);
        let Some(found) = search.goes(&roam.ground.solids, SPOTS, &|it| doors.contains(&it)) else { return };
        let found = found.map(|it| it.into_iter().map(list).collect::<Vec<_>>());
        let said = json!({"way": found, "to": list(*to), "ms": began.elapsed().as_secs_f64() * 1000.0});
        self.looks = None;
        self.says(&said);
    }

    /// Says what is on the screen now.
    pub fn tells(&self, table: &mut Table, window: &Window) -> Result<()> {
        let name = table.scene().to_owned();
        let around = table.around().clone();
        let plan = &table.session.stage(&name)?.stage.plan;
        let game = &table.game;
        let second = game.play.second(plan);
        let moment = game.play.story.now.as_ref();
        let (roam, ahead) = (game.roam.as_ref(), table.frame.camera.turn * Vec3::Y);
        let goal = game.waits_at(&around);
        let vehicle = moment.and_then(|it| game.staging.vehicles.get(&it.at));
        let feet = roam.map_or(Vec3::ZERO, |it| it.walker.feet);
        let doors = roam.iter().flat_map(|roam| roam.ground.controls.iter().enumerate().map(move |(index, it)| (index, it, *roam)));
        let doors = doors.filter(|(_, it, _)| it.middle.distance(feet) < DOORS).map(|(index, it, roam)| {
            json!({"index": index, "name": it.name, "at": list(it.middle), "open": roam.door(index).1, "locked": it.locked, "staged": roam.held_open(index)})
        });
        let offers = game.offers().into_iter().map(
            |(id, text, number, thing)| json!({"id": id, "text": text, "number": number, "at": thing.map(|it| list(it.0)), "within": thing.map(|it| it.1)}),
        );
        let page = game
            .debug_reads(plan)
            .or_else(|| game.menu.reads())
            .map(|(title, rows, chosen, says)| json!({"title": title, "rows": rows, "chosen": chosen, "says": says}));
        let ride = game.ride.as_ref().map(|it| {
            json!({
                "stands": it.stands().map(|it| json!({"at": list(it.at), "yaw": it.yaw})),
                "prompt": it.prompt(feet),
                "steers": goal.and_then(|goal| it.steers(goal.0)).map(|it| it.to_array()),
            })
        });
        self.says(&json!({
            "clock": window.second, "focus": window.focus, "grabbed": window.grabbed, "ms": window.ms,
            "scene": name, "second": second, "cue": moment.map(|it| &it.at), "past": moment.map_or(0, |it| it.past.len()),
            "over": game.play.is_over(), "directed": game.is_directed(plan), "still": game.stands_still(), "speed": game.speed,
            "debug": game.is_debug_open(), "flying": game.is_flying(), "frozen": game.frozen,
            "page": page, "notice": game.menu.notice(), "says": game.says(plan), "prompt": game.prompt(), "offers": offers.collect::<Vec<_>>(),
            "dark": plan.dark(second), "titles": plan.titles(second).count(), "stuck": game.stuck, "wrong": table.wrong,
            "waits": moment.is_some_and(|it| game.staging.waits.contains_key(&it.at)),
            "goal": goal.map(|(at, within, faces)| json!({"at": list(at), "within": within, "faces": faces.map(list)})),
            "event": vehicle.and_then(|it| it.1.as_ref()).map(|it| &it.event),
            "ride": ride, "doors": doors.collect::<Vec<_>>(),
            "eye": list(table.frame.camera.eye), "course": heaven_game::walker::course(ahead), "pitch": ahead.z.clamp(-1.0, 1.0).asin(),
            "place": roam.map(|it| &it.ground.name), "feet": list(feet), "stands": roam.is_some_and(|it| it.walker.on.is_some()),
            "low": roam.is_some_and(|it| it.walker.low), "against": roam.and_then(|it| it.against(ahead)),
        }));
        Ok(())
    }
}
