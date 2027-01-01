//! Per-shot camera proposals, lens focus measurement, free-fly movement, and studio orbit for [`RegieApp`].

use glam::Vec3;
use heaven_scene::Studio;
use rune::{Drag, Phase, Tx};

use super::{BACKDROPS, Measuring, MocapView, RegieApp, SidebarTab, StudioView, Waiting};
use crate::{
    engine::DrawRequest,
    model::{Adjustment, CameraPose, Stand, world_up},
};

impl RegieApp {
    pub fn active_camera(&self) -> Adjustment {
        self.camera_at(self.frame)
    }

    /// The camera that a frame is shown with.
    pub(super) fn camera_at(&self, frame: u32) -> Adjustment {
        if self.show_original { Adjustment::default() } else { self.proposal_at(frame) }
    }

    pub(super) fn proposal_at(&self, frame: u32) -> Adjustment {
        self.cameras.get(&self.shot_start(frame)).copied().unwrap_or_default()
    }

    /// What was changed about the camera of this shot, also while the original is shown.
    pub fn camera(&self) -> Adjustment {
        self.proposal_at(self.frame)
    }

    /// Another camera for this shot. The others keep theirs.
    pub fn set_camera(&mut self, camera: Adjustment) {
        let shot = self.shot_start(self.frame);
        if camera.is_empty() {
            self.cameras.remove(&shot);
        } else {
            self.cameras.insert(shot, camera);
        }
    }

    pub(super) fn shot_start(&self, frame: u32) -> u32 {
        self.plan.as_ref().map_or(0, |plan| plan.shot_start(frame))
    }

    pub fn stop_flight(&mut self) {
        self.held_keys.clear();
        self.flight_last_clock = None;
    }

    /// What the camera of this shot counts from in this frame. None while the picture that tells is on its way.
    fn base(&self) -> Option<CameraPose> {
        if let Some(stand) = self.camera().still {
            return Some(stand.pose);
        }
        self.view.as_ref().filter(|it| it.frame == self.frame && self.displayed_camera.still.is_none()).map(|it| it.original)
    }

    /// Do what was asked before this picture was there.
    pub(super) fn catch_up(&mut self) {
        if self.waiting.is_empty() || self.base().is_none() {
            return;
        }
        for asked in std::mem::take(&mut self.waiting) {
            match asked {
                Waiting::Step(step) => {
                    self.step_camera(step);
                }
                Waiting::Still => self.stand_still(),
                Waiting::Focus(at) => self.measuring = Some(Measuring { frame: self.frame, camera: self.camera(), at }),
            }
        }
        if !self.playing {
            self.set_frame(self.frame, true);
        }
    }

    /// Keep this for when the picture is there, and see to it that one comes.
    fn wait_with(&mut self, asked: Waiting) {
        self.waiting.push(asked);
        if !self.playing && !self.in_flight {
            self.send_draw(self.frame, false);
        }
    }

    fn stand_still(&mut self) {
        match self.base() {
            Some(pose) => {
                let camera = self.camera();
                self.set_camera(Adjustment { still: camera.still.or(Some(Stand { frame: self.frame, pose })), ..camera });
            }
            None => self.wait_with(Waiting::Still),
        }
    }

    /// Change something about the camera of this shot, and say whether that made a difference by now.
    fn step_camera(&mut self, step: Adjustment) -> bool {
        // A note that waits for its picture is about the camera as it was.
        if self.pending_note.is_some() {
            return false;
        }
        self.measuring = None;
        let Some(base) = self.base() else {
            self.wait_with(Waiting::Step(step));
            return false;
        };
        let before = self.camera();
        let mut to = before.moved(&step, &base);
        // Taken out of somebody's eyes, it would swing around with every turn of her head.
        let shot = self.shot_start(self.frame);
        let eyes = self.plan.as_ref().is_some_and(|plan| plan.cuts.iter().any(|it| it.frame == shot && it.eyes));
        if eyes && before.offset() == Vec3::ZERO && to.offset() != Vec3::ZERO && to.still.is_none() {
            to.still = Some(Stand { frame: self.frame, pose: base });
        }
        self.set_camera(to);
        let was_original = std::mem::take(&mut self.show_original);
        was_original || to != before
    }

    pub fn nudge_camera(&mut self, step: Adjustment, tx: Option<&mut Tx>) -> bool {
        let changed = self.step_camera(step);
        if changed && !self.playing {
            self.schedule_refine(tx);
            self.send_draw(self.frame, false);
        }
        changed
    }

    /// Everything stops for a change that is made at once, and the picture is drawn well.
    fn change_camera(&mut self, change: impl FnOnce(&mut Self)) {
        if self.pending_note.is_some() {
            return;
        }
        self.stop_flight();
        self.stop_settle();
        self.measuring = None;
        change(self);
        if self.plan.is_some() {
            self.pause(false);
            self.set_frame(self.frame, true);
        }
    }

    pub fn step_camera_field(&mut self, step: Adjustment) {
        self.change_camera(|s| {
            s.step_camera(step);
        });
    }

    /// Field of view, focus and aperture are those of the shot again.
    pub fn lens_follows_shot(&mut self) {
        self.change_camera(|s| {
            s.waiting.retain(|it| !matches!(it, Waiting::Focus(_)));
            for asked in &mut s.waiting {
                if let Waiting::Step(step) = asked {
                    *step = Adjustment { fov: 0.0, focus: 0.0, fstop: 0.0, ..*step };
                }
            }
            s.set_camera(Adjustment { fov: 0.0, focus: 0.0, fstop: 0.0, ..s.camera() });
            s.show_original = false;
        });
    }

    /// Let the camera stand where it is now, or move along with the shot again.
    pub fn set_still(&mut self, still: bool) {
        self.change_camera(|s| {
            if still {
                s.stand_still();
            } else {
                s.waiting.retain(|it| *it != Waiting::Still);
                s.set_camera(Adjustment { still: None, ..s.camera() });
            }
            s.show_original = false;
        });
    }

    pub fn toggle_original(&mut self) {
        self.change_camera(|s| s.show_original = !s.show_original);
    }

    pub fn reset_camera(&mut self) {
        self.change_camera(|s| {
            s.waiting.clear();
            s.set_camera(Adjustment::default());
            s.show_original = false;
        });
    }

    /// Make the lens sharp at a point in the picture, in shares of it from the top left.
    pub fn focus_on(&mut self, at: [f32; 2]) {
        if self.show_original && !self.camera().is_empty() {
            self.status = "Zet Origineel uit om scherp te stellen".into();
            return;
        }
        self.change_camera(|s| {
            s.show_original = false;
            if s.waiting.is_empty() {
                s.measuring = Some(Measuring { frame: s.frame, camera: s.camera(), at });
            } else {
                // After the steps that were asked before it.
                s.waiting.push(Waiting::Focus(at));
            }
        });
    }

    pub(super) fn focus_at(&mut self, request: &DrawRequest, distance: f32) {
        let asked = Measuring { frame: request.frame, camera: request.camera, at: request.measure.unwrap_or_default() };
        if self.measuring.take_if(|it| *it == asked).is_none() || self.frame != asked.frame || self.active_camera() != asked.camera {
            return;
        }
        let mut camera = Adjustment { focus: distance, ..asked.camera };
        camera.clamp();
        let camera = Adjustment { focus: camera.rounded().focus, ..camera };
        self.set_camera(camera);
        self.status = format!("Scherp op {:.2} m", camera.focus);
        self.set_frame(self.frame, true);
    }

    pub(super) fn step_flight(&mut self, dt: f32) -> bool {
        let right = (self.held_keys.contains(&'d') as i32 - self.held_keys.contains(&'a') as i32) as f32;
        let forward = (self.held_keys.contains(&'w') as i32 - self.held_keys.contains(&'s') as i32) as f32;
        let vertical = (self.held_keys.contains(&'e') as i32 - self.held_keys.contains(&'q') as i32) as f32;
        let dir = Vec3::new(right, forward, vertical);
        if dir.length_squared() == 0.0 {
            return false;
        }
        // Without the picture that this shot counts from there is nothing to fly through yet.
        let Some(base) = self.base() else { return false };
        let dir = dir.normalize();
        let boost = if self.live_mods.ctrl || self.live_mods.cmd {
            0.2
        } else if self.live_mods.shift {
            4.0
        } else {
            1.0
        };
        let mut step = self.camera().local_motion(dir.x, dir.y, 0.0);
        if dir.z != 0.0 {
            step += world_up(&base) * dir.z;
        }
        let dist = self.speed_mps() * boost * dt;
        let move_vec = step * dist;
        self.nudge_camera(Adjustment { right: move_vec.x, forward: move_vec.y, up: move_vec.z, ..Adjustment::default() }, None)
    }

    /// The studio, when that is what the big picture shows.
    pub fn studio_now(&self) -> Option<Studio> {
        if self.tab != SidebarTab::Mocap || self.mocap_view != MocapView::Studio {
            return None;
        }
        let StudioView { color, around, above, away } = self.studio;
        let shown = BACKDROPS[color.min(BACKDROPS.len() - 1)].1.map(|it| (f32::from(it) / 255.0).powf(2.2));
        Some(Studio { who: self.performer.clone()?, color: shown.into(), around, above, away })
    }

    /// Goes around her with the mouse.
    pub(super) fn turn_around(&mut self, drag: &Drag) {
        match drag.phase {
            Phase::Down => {
                self.open_menu = None;
                self.around_drag = Some([drag.x, drag.y]);
            }
            Phase::Move => {
                let Some([x, y]) = self.around_drag.replace([drag.x, drag.y]) else { return };
                self.studio.around = (self.studio.around - (drag.x - x) * 0.008).rem_euclid(std::f32::consts::TAU);
                self.studio.above = (self.studio.above + (drag.y - y) * 0.006).clamp(-0.1, 1.4);
                self.show_studio();
            }
            Phase::Up => self.around_drag = None,
        }
    }

    /// Draws again after something about the studio changed.
    pub fn show_studio(&mut self) {
        if self.is_ready() && !self.playing {
            self.send_draw(self.frame, true);
        }
    }
}
