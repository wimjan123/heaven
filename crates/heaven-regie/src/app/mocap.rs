//! Live motion capture controls, recording lifecycle, and take replay for [`RegieApp`].

use std::{sync::Arc, time::Duration};

use heaven_scene::{Acted, Watched};
use rune::Tx;

use super::{MocapView, PLAYBACK_RATES, RegieApp, Replay, SidebarTab};
use crate::{
    engine::{Live, LiveFace},
    mocap::{
        News, Piece, Sample,
        body::Moves,
        store::{self, Take, Track},
    },
};

impl RegieApp {
    /// Looks for the phone and the camera from now on, and shows what was recorded for this scene.
    pub(super) fn open_mocap(&mut self) {
        if !self.mocap.is_open() {
            self.mocap.open();
            self.fill_phone();
        }
        self.read_takes();
    }

    fn fill_phone(&mut self) {
        let address = self.mocap.address.clone().unwrap_or_default();
        (self.phone_editor.anchor, self.phone_editor.focus) = (address.len(), address.len());
        self.phone_editor.text = address;
    }

    pub fn connect_phone(&mut self) {
        if self.mocap.is_busy() {
            return;
        }
        let address = self.phone_editor.text.trim().to_owned();
        self.status = match self.mocap.connect(&address) {
            Ok(()) => "Verbinden met de iPhone".into(),
            Err(why) => format!("Adres niet bewaard: {why:#}"),
        };
    }

    /// Reads the recordings of this scene, as long as somebody looks at them.
    pub(super) fn read_takes(&mut self) {
        self.takes = if self.mocap.is_open() { store::takes(self.mocap.home(), self.scene_name()) } else { Vec::new() };
    }

    pub fn take(&self) -> Option<&Take> {
        let id = self.active_take.as_deref()?;
        self.takes.iter().find(|it| it.id == id)
    }

    pub fn select_take(&mut self, id: Option<String>) {
        self.picked = id.is_some();
        self.active_take = id;
        let text = self.take().map(|it| it.note.clone()).unwrap_or_default();
        (self.take_editor.anchor, self.take_editor.focus) = (text.len(), text.len());
        self.take_editor.text = text;
    }

    /// The face that somebody of the cast has in this frame, when it is not her own.
    pub(crate) fn live_at(&self, frame: u32) -> Option<Live> {
        if self.tab != SidebarTab::Mocap {
            return None;
        }
        let who = self.performer.clone()?;
        let (face, body) = if let Some(replay) = &self.replay {
            let second = f64::from(frame.saturating_sub(replay.begin)) / f64::from(self.plan.as_ref()?.fps.max(1));
            let row = (second * f64::from(store::RATE)).round() as usize;
            let face = replay.track.as_ref().and_then(|track| {
                let (values, head) = track.rows.get(row).or(track.rows.last())?;
                Some(LiveFace { names: track.names.clone(), values: values.clone(), head: *head })
            });
            (face, replay.moves.as_ref().and_then(|it| it.at(second)))
        } else {
            let face = self.mocap.face().filter(|_| self.live).map(|Sample { face, .. }| {
                let (values, head) = self.mocap.off(&face);
                LiveFace { names: face.names, values, head }
            });
            (face, self.mocap.body().filter(|_| self.live_body))
        };
        let body = body.map(|it| Arc::new(Watched { at: it.at.filter(|_| self.live_steps), ..it }));
        // A recording goes on from where she was when it began.
        let from = self.replay.as_ref().and_then(|it| Some(f64::from(it.begin) / f64::from(self.plan.as_ref()?.fps.max(1))));
        let acted = self.replay.as_ref().and_then(|it| {
            let second = f64::from(frame.saturating_sub(it.begin)) / f64::from(self.plan.as_ref()?.fps.max(1));
            Some(Acted { seen: it.solved.clone()?, second, walks: self.live_steps })
        });
        (face.is_some() || body.is_some() || acted.is_some()).then_some(Live { who, face, body, from, acted })
    }

    pub(super) fn poll_mocap(&mut self, tx: &mut Tx) -> bool {
        if !self.mocap.is_open() {
            return false;
        }
        // Something new of whoever performs, or numbers that go on. Every other look at this would draw the same window again, and with that
        // ask for the next one.
        let (newest, now) = (self.mocap.newest(), self.clock_now);
        let steps = if self.mocap.is_busy() { 0.03 } else { 0.25 };
        let (last, shown) = self.shown_mocap;
        let mut changed = self.tab == SidebarTab::Mocap && (newest != last || !(0.0..steps).contains(&(now - shown)));
        if changed {
            self.shown_mocap = (newest, now);
        }
        for news in self.mocap.poll() {
            changed = true;
            if news == News::Begins && self.records_along() && !self.playing {
                self.toggle_play(tx);
            }
            self.hear(news);
        }
        if self.mocap.rolling().is_some() && self.records_along() {
            let (_, end) = self.recorded;
            if !self.playing || self.frame >= end {
                self.finish_recording();
            }
        }
        if let Some(id) = &self.active_take
            && let Some(take) = self.takes.iter_mut().find(|it| it.id == *id)
            && take.note != self.take_editor.text
        {
            take.note.clone_from(&self.take_editor.text);
            self.status = match take.save() {
                Ok(()) => "Lokaal opgeslagen".into(),
                Err(why) => format!("Opslaan mislukt: {why:#}"),
            };
        }
        if std::mem::take(&mut self.picked) {
            tx.scroll_into_view_in("mocap-scroll", "take-details");
            changed = true;
        }
        if self.tab == SidebarTab::Mocap {
            // A picture with the newest face, as soon as the one before is there, and one as staged when nobody is there any more.
            let newest = self.mocap.newest();
            if newest != self.drawn_face
                && (self.live || self.live_body)
                && self.replay.is_none()
                && self.is_ready()
                && !self.playing
                && !self.in_flight
                && self.timeline_drag.is_none()
            {
                self.drawn_face = newest;
                self.send_draw(self.frame, false);
            }
            // The numbers go on counting, and a phone or a camera that is gone has to disappear.
            tx.wake_after(Duration::from_millis(if self.mocap.is_busy() { 30 } else { 250 }));
        }
        changed
    }

    fn records_along(&self) -> bool {
        self.recorded.0
    }

    /// Records from here on, or in the range of the selected note. Again stops it.
    pub fn toggle_record(&mut self) {
        if self.mocap.is_busy() {
            self.finish_recording();
            return;
        }
        if !self.mocap.can_record() {
            self.status = "Verbind eerst de iPhone of een camera".into();
            return;
        }
        let last = self.plan.as_ref().map_or(0, |it| it.frames.saturating_sub(1));
        // A note from an older version of the scene can lie behind its end.
        let note = self.active_note().map(|it| (it.start, it.end.min(last))).filter(|it| it.1 > it.0);
        let (begin, end) = note.unwrap_or((self.frame, last));
        let along = self.along && self.is_ready() && begin < end;
        self.open_menu = None;
        self.replay = None;
        self.pause(false);
        if self.plan.is_some() {
            self.set_frame(begin, true);
        }
        // Whoever performs does so at the speed of life.
        self.rate_index = PLAYBACK_RATES.iter().position(|it| *it == 1.0).unwrap_or(self.rate_index);
        self.recorded = (along, end);
        let plan = self.plan.as_ref();
        self.mocap.record(Piece {
            game: self.game.clone(),
            scene: self.scene_name().to_owned(),
            plan: plan.map(|it| it.key.clone()).unwrap_or_default(),
            fps: plan.map_or(30, |it| it.fps),
            begin,
            end: along.then_some(end),
            along,
            who: self.performer.clone(),
        });
        self.status = "Kijk recht vooruit".into();
    }

    pub fn finish_recording(&mut self) {
        if !self.mocap.is_busy() {
            return;
        }
        self.status = "Opname bewaren…".into();
        let seconds = self.mocap.rolling().unwrap_or(0.0);
        let fps = self.plan.as_ref().map_or(30, |it| it.fps);
        let end = if self.records_along() { self.frame } else { self.frame + (seconds * f64::from(fps)).round() as u32 };
        self.pause(true);
        // The new one is what somebody wants to see and say something about.
        self.select_take(None);
        for news in self.mocap.stop(end) {
            self.hear(news);
        }
    }

    fn hear(&mut self, news: News) {
        match news {
            News::Begins => {}
            News::Takes => {
                self.read_takes();
                if self.take().is_none() {
                    self.select_take(self.takes.first().map(|it| it.id.clone()));
                }
            }
            News::Phone => self.fill_phone(),
            News::Says(text) => self.status = text,
        }
    }

    /// Plays a recording on its character, or stops that.
    pub fn play_take(&mut self, tx: &mut Tx) {
        if self.replay.take().is_some() {
            self.pause(true);
            return;
        }
        let Some(take) = self.take().cloned() else { return };
        if !self.is_free() {
            return;
        }
        let track = take.face.as_ref().map(|it| Track::read(&take.path(&it.file))).transpose();
        let solved = take.solved(self.mocap.home()).filter(|_| !self.rough);
        let moves = take.pose.as_ref().filter(|_| solved.is_none()).map(|it| Moves::read(&take.path(&it.file), it.stance())).transpose();
        let solved = solved.map(|it| crate::mocap::body::solved(&it)).transpose();
        match track.and_then(|track| Ok((track, moves?, solved?))) {
            Ok((track, moves, solved)) => {
                let frames = (take.seconds * f64::from(take.fps)).round() as u32;
                self.seek(take.begin, false);
                if let Some(who) = take.who.filter(|who| self.plan.as_ref().is_some_and(|it| it.people.contains(who))) {
                    self.performer = Some(who);
                }
                if self.mocap_view == MocapView::Camera {
                    self.mocap_view = MocapView::Studio;
                }
                self.replay = Some(Replay { id: take.id, begin: take.begin, end: take.begin + frames, track, moves, solved });
                self.toggle_play(tx);
            }
            Err(why) => self.status = format!("De opname is niet te lezen: {why:#}"),
        }
    }

    pub fn copy_take(&mut self, tx: &mut Tx) {
        let Some(take) = self.take() else { return };
        let text = take.brief(self.mocap.home());
        self.last_clipboard = Some(text.clone());
        tx.copy_then(text, |s: &mut Self, result, _| {
            s.status = match result {
                Ok(()) => "Gekopieerd. Plak het bij je agent".into(),
                Err(err) => format!("Kopiëren mislukt: {err}"),
            };
        });
    }

    pub fn copy_address(&mut self, tx: &mut Tx) {
        let Some(url) = self.mocap.web().and_then(|it| it.address().url().map(str::to_owned)) else { return };
        tx.copy_then(url, |s: &mut Self, result, _| {
            s.status = match result {
                Ok(()) => "Adres gekopieerd. Open het in de browser van je laptop".into(),
                Err(err) => format!("Kopiëren mislukt: {err}"),
            };
        });
    }

    /// Shows the files of a recording in the file manager.
    pub fn show_take(&mut self) {
        let Some(folder) = self.take().map(|it| it.folder.clone()) else { return };
        let opens = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let made = std::process::Command::new(opens)
            .arg(&folder)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match made {
            // Somebody has to wait for it, or it stays behind as a dead process.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(why) => self.status = format!("De map opent niet: {why}"),
        }
    }

    pub fn fetch_take(&mut self) {
        if let Some(take) = self.take().cloned() {
            self.mocap.fetch(&take);
            self.status = "De opname van de iPhone ophalen…".into();
        }
    }
}
