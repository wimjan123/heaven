//! Keyboard shortcuts, monitor pointer gestures, and timeline scrubbing/zoom for [`RegieApp`].

use std::time::Duration;

use rune::{Drag, Key, KeyEvent, Phase, PointerButton, Tx, WheelEvent};

use super::{FeedbackView, MonitorDrag, RegieApp, SidebarTab, TimelineDrag};
use crate::model::Adjustment;

impl RegieApp {
    pub fn on_key_down(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        self.live_mods = ev.mods;
        if ev.key == Key::Escape {
            self.cancel_pending_note();
            self.cancel_pending_fix_jump();
            self.stop_flight();
            self.finish_recording();
            self.monitor_drag = None;
            self.ranging_armed = false;
            self.open_menu = None;
            self.clear_selection();
            tx.blur();
            return true;
        }
        if matches!(tx.focused(), Some("note-editor" | "take-editor" | "phone-editor"))
            || self.editor.focused
            || self.take_editor.focused
            || self.phone_editor.focused
        {
            return false;
        }
        let no_mods = !ev.mods.shift && !ev.mods.ctrl && !ev.mods.cmd && !ev.mods.alt;
        // Somebody can record without a scene, and nothing else goes on meanwhile.
        if self.tab == SidebarTab::Mocap && no_mods && key_letter(&ev.key) == Some('r') && !tx.key_repeat() {
            self.toggle_record();
            return true;
        }
        if !self.is_ready() || self.mocap.is_busy() {
            return false;
        }
        if let Some(ch) = key_letter(&ev.key) {
            if no_mods && !tx.key_repeat() {
                match ch {
                    'v' => {
                        self.set_tab(if self.tab == SidebarTab::Mocap { SidebarTab::Feedback } else { SidebarTab::Mocap });
                        return true;
                    }
                    'c' => {
                        let next = if self.tab == SidebarTab::Camera { SidebarTab::Feedback } else { SidebarTab::Camera };
                        self.set_tab(next);
                        return true;
                    }
                    'r' if self.tab == SidebarTab::Camera => {
                        self.reset_camera();
                        return true;
                    }
                    'o' if self.tab == SidebarTab::Camera => {
                        self.toggle_original();
                        return true;
                    }
                    'm' => {
                        self.add_note(self.frame, self.frame, None, tx);
                        return true;
                    }
                    '[' => {
                        self.prev_cut();
                        return true;
                    }
                    ']' => {
                        self.next_cut();
                        return true;
                    }
                    ' ' => {
                        self.toggle_play(tx);
                        return true;
                    }
                    _ => {}
                }
            }
            if self.tab == SidebarTab::Camera && !ev.mods.alt && matches!(ch, 'w' | 'a' | 's' | 'd' | 'q' | 'e') {
                if !tx.key_repeat() {
                    let was_empty = self.held_keys.is_empty();
                    self.held_keys.insert(ch);
                    if was_empty {
                        self.flight_last_clock = Some(self.clock_now);
                        self.step_flight(0.016);
                        tx.wake_after(Duration::from_millis(16));
                    }
                }
                return true;
            }
        }
        if no_mods {
            let last = self.plan.as_ref().map_or(0, |p| p.frames.saturating_sub(1));
            match ev.key {
                Key::Left => {
                    self.seek(self.frame.saturating_sub(1), true);
                    return true;
                }
                Key::Right => {
                    self.seek((self.frame + 1).min(last), true);
                    return true;
                }
                Key::Home => {
                    self.seek(0, true);
                    return true;
                }
                Key::End => {
                    self.seek(last, true);
                    return true;
                }
                Key::Delete | Key::Backspace if !tx.key_repeat() && self.tab == SidebarTab::Feedback && self.feedback_view == FeedbackView::Notes => {
                    if !self.selected_notes.is_empty() {
                        self.delete_selected_notes();
                        return true;
                    }
                    if !self.select_mode && self.active_note_id.is_some() {
                        self.delete_active_note();
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    pub fn on_key_up(&mut self, ev: &KeyEvent) -> bool {
        self.live_mods = ev.mods;
        if let Some(ch) = key_letter(&ev.key)
            && self.held_keys.remove(&ch)
        {
            if let Some(prev) = self.flight_last_clock {
                let dt = (self.clock_now - prev).clamp(0.0, 0.05) as f32;
                if dt > 0.001 && self.tab == SidebarTab::Camera && self.is_ready() {
                    // Apply any remaining travel since the last poll before releasing.
                    self.held_keys.insert(ch);
                    self.step_flight(dt);
                    self.held_keys.remove(&ch);
                }
            }
            if self.held_keys.is_empty() {
                self.flight_last_clock = None;
            }
            return true;
        }
        false
    }

    pub fn handle_monitor_drag(&mut self, drag: &Drag, tx: &mut Tx) {
        if self.studio_now().is_some() {
            self.turn_around(drag);
            return;
        }
        // Whoever performs does not mark anything in the picture.
        if !self.is_ready() || self.tab == SidebarTab::Mocap {
            return;
        }
        let Some((rx, ry, rw, rh)) = fit_16_9(drag.w, drag.h) else { return };
        match drag.phase {
            Phase::Down => {
                self.open_menu = None;
                tx.blur();
                if drag.x < rx || drag.x > rx + rw || drag.y < ry || drag.y > ry + rh {
                    return;
                }
                let btn = tx.button();
                let cam = self.tab == SidebarTab::Camera;
                if btn != PointerButton::Primary && !(cam && matches!(btn, PointerButton::Secondary | PointerButton::Middle)) {
                    return;
                }
                let truck = btn == PointerButton::Middle || (btn == PointerButton::Primary && tx.mods().shift);
                self.monitor_drag = Some(MonitorDrag {
                    camera_mode: cam,
                    truck,
                    dragged: false,
                    start_x: drag.x,
                    start_y: drag.y,
                    focuses: cam && btn == PointerButton::Primary && !truck,
                    last_x: drag.x,
                    last_y: drag.y,
                    previous_area: self.active_area,
                });
            }
            Phase::Move => {
                let Some(mut state) = self.monitor_drag else { return };
                let dx = drag.x - state.last_x;
                let dy = drag.y - state.last_y;
                state.last_x = drag.x;
                state.last_y = drag.y;
                let travel = (drag.x - state.start_x).abs() + (drag.y - state.start_y).abs();
                if !state.dragged && travel >= 4.0 {
                    state.dragged = true;
                    if !state.camera_mode {
                        self.pause(false);
                    }
                }
                self.monitor_drag = Some(state);
                if !state.dragged {
                    return;
                }
                if state.camera_mode {
                    let scale = if tx.mods().ctrl || tx.mods().cmd { 0.2 } else { 1.0 };
                    if state.truck {
                        let move_vec = self.camera().local_motion(dx * 0.01 * scale, 0.0, -dy * 0.01 * scale);
                        self.nudge_camera(Adjustment { right: move_vec.x, forward: move_vec.y, up: move_vec.z, ..Adjustment::default() }, Some(tx));
                    } else {
                        self.nudge_camera(Adjustment { pan: dx * 0.15 * scale, tilt: -dy * 0.15 * scale, ..Adjustment::default() }, Some(tx));
                    }
                } else {
                    let x0 = state.start_x.min(drag.x).clamp(rx, rx + rw);
                    let y0 = state.start_y.min(drag.y).clamp(ry, ry + rh);
                    let x1 = state.start_x.max(drag.x).clamp(rx, rx + rw);
                    let y1 = state.start_y.max(drag.y).clamp(ry, ry + rh);
                    self.active_area = Some([(x0 - rx) / rw, (y0 - ry) / rh, (x1 - x0) / rw, (y1 - y0) / rh]);
                }
            }
            Phase::Up => {
                let Some(state) = self.monitor_drag.take() else { return };
                if state.camera_mode {
                    if state.dragged {
                        // The picture may have been due while the button was still down.
                        if !self.playing {
                            self.schedule_refine(Some(tx));
                        }
                    } else if state.focuses {
                        self.focus_on([(state.start_x - rx) / rw, (state.start_y - ry) / rh]);
                    }
                } else if !state.dragged {
                    self.active_area = state.previous_area;
                    self.toggle_play(tx);
                } else if let Some(area) = self.active_area
                    && area[2].min(area[3]) > 0.005
                {
                    self.add_note(self.frame, self.frame, Some(area), tx);
                } else {
                    self.active_area = state.previous_area;
                }
            }
        }
    }

    pub fn handle_monitor_wheel(&mut self, ev: WheelEvent, tx: &mut Tx) -> bool {
        if self.studio_now().is_some() && self.is_ready() {
            let steps = ev.ticks.unwrap_or(-ev.dy / 40.0);
            self.studio.away = (self.studio.away * (1.0 - steps * 0.08)).clamp(1.2, 9.0);
            self.show_studio();
            return steps != 0.0;
        }
        if self.tab != SidebarTab::Camera || !self.is_ready() {
            return false;
        }
        let steps = ev.ticks.unwrap_or(-ev.dy / 40.0);
        if steps == 0.0 {
            return false;
        }
        if ev.mods.ctrl || ev.mods.cmd {
            self.nudge_camera(Adjustment { fov: -steps * 3.0, ..Adjustment::default() }, Some(tx));
        } else {
            let mult = if ev.mods.shift { 0.5 } else { 0.1 };
            let move_vec = self.camera().local_motion(0.0, steps * mult, 0.0);
            self.nudge_camera(Adjustment { right: move_vec.x, forward: move_vec.y, up: move_vec.z, ..Adjustment::default() }, Some(tx));
        }
        true
    }

    pub fn timeline_x(&self, frame: f32, width: f32) -> f32 {
        let usable = (width - 24.0).max(1.0);
        12.0 + (frame - self.timeline_left) / self.timeline_length.max(1.0) * usable
    }

    pub fn timeline_frame_at(&self, x: f32, width: f32) -> u32 {
        let Some(plan) = &self.plan else { return 0 };
        let usable = (width - 24.0).max(1.0);
        let raw = ((x - 12.0) / usable * self.timeline_length + self.timeline_left).round();
        raw.clamp(0.0, plan.frames.saturating_sub(1) as f32) as u32
    }

    pub fn zoom_timeline(&mut self, factor: f32, center_frame: Option<f32>) {
        let Some(plan) = &self.plan else { return };
        let total = plan.frames.max(1) as f32;
        let min_len = (plan.fps.max(1) as f32).min(total);
        let center = center_frame.unwrap_or(self.frame as f32);
        let old = self.timeline_length.max(1.0);
        self.timeline_length = (old * factor).clamp(min_len, total);
        let left = center - (center - self.timeline_left) * self.timeline_length / old;
        self.timeline_left = left.clamp(0.0, (total - self.timeline_length).max(0.0));
    }

    pub fn handle_timeline_drag(&mut self, drag: &Drag, tx: &mut Tx) {
        if self.plan.is_none() || self.mocap.is_busy() || self.pending_note.is_some() || tx.button() != PointerButton::Primary {
            return;
        }
        match drag.phase {
            Phase::Down => {
                self.open_menu = None;
                tx.blur();
                let ranging = self.ranging_armed || tx.mods().shift;
                // Click an open fix marker or note marker in the marker band (y: 26..64).
                // Open fix diamonds are drawn on top of notes, so they take hit priority when overlapping.
                if !ranging && (26.0..=64.0).contains(&drag.y) {
                    if let Some(plan) = &self.plan {
                        let fix_hit = self
                            .fixes
                            .iter()
                            .filter(|f| f.scene == self.scene_name() && self.is_fix_open(f))
                            .find(|f| {
                                let x = self.timeline_x(f.anchor.resolve(plan) as f32, drag.w);
                                (drag.x - x).abs() <= 7.0
                            })
                            .map(|f| f.id.clone());
                        if let Some(fix_id) = fix_hit {
                            self.jump_to_fix(&fix_id);
                            return;
                        }
                    }
                    let hit = self.entries().iter().rev().find(|n| {
                        let x0 = self.timeline_x(n.start as f32, drag.w);
                        let x1 = self.timeline_x(n.end as f32, drag.w);
                        drag.x >= x0 - 7.0 && drag.x <= x1 + 7.0
                    });
                    if let Some(note) = hit.cloned() {
                        self.select_note(&note);
                        return;
                    }
                }
                let at = self.timeline_frame_at(drag.x, drag.w);
                self.timeline_drag = Some(TimelineDrag { first_frame: at, ranging });
                self.seek(at, false);
            }
            Phase::Move => {
                if self.timeline_drag.is_none() {
                    return;
                }
                let at = self.timeline_frame_at(drag.x, drag.w);
                if at != self.frame {
                    self.seek(at, false);
                }
            }
            Phase::Up => {
                let Some(state) = self.timeline_drag.take() else { return };
                let at = self.timeline_frame_at(drag.x, drag.w);
                if state.ranging {
                    let (start, end) = if state.first_frame <= at { (state.first_frame, at) } else { (at, state.first_frame) };
                    self.add_note(start, end, None, tx);
                } else {
                    self.seek(at, true);
                }
            }
        }
    }

    pub fn handle_timeline_wheel(&mut self, ev: WheelEvent, width: f32) -> bool {
        if self.plan.is_none() {
            return false;
        }
        let delta = ev.ticks.unwrap_or(-ev.dy / 40.0);
        if delta == 0.0 {
            return false;
        }
        let center = self.timeline_frame_at(ev.x, width) as f32;
        self.zoom_timeline(if delta > 0.0 { 0.65 } else { 1.5 }, Some(center));
        true
    }
}

pub fn key_letter(key: &Key) -> Option<char> {
    match key {
        Key::Text(s) if s.chars().count() == 1 => s.chars().next().map(|c| c.to_ascii_lowercase()),
        Key::Command(c) => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

/// 16:9 letterboxed viewport rectangle `(x, y, width, height)` inside `(w, h)`.
pub fn fit_16_9(w: f32, h: f32) -> Option<(f32, f32, f32, f32)> {
    if w <= 1.0 || h <= 1.0 {
        return None;
    }
    let scale = (w / 16.0).min(h / 9.0);
    let rw = 16.0 * scale;
    let rh = 9.0 * scale;
    Some(((w - rw) * 0.5, (h - rh) * 0.5, rw, rh))
}
