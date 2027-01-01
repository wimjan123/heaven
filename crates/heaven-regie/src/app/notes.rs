//! Note editing, selection, deletion, undo, persistence, and feedback export for [`RegieApp`].

use std::collections::HashSet;

use rune::{ClipboardContent, Mods, Tx};

use super::{FeedbackView, PendingNote, RegieApp, SidebarTab};
use crate::{
    fixes::FixStatus,
    model::{FixReply, Note, export_bundle, make_note, save_annotated_png, save_notes},
};

impl RegieApp {
    // A click can replace the editor or close the window before the next poll sees the last edit.
    pub(super) fn sync_note_editor(&mut self) -> bool {
        if self.editor.text == self.last_editor_text {
            return false;
        }
        self.last_editor_text.clone_from(&self.editor.text);
        let Some(id) = &self.active_note_id else { return false };
        let name = self.scene_name().to_owned();
        let Some(note) = self.book.get_mut(&name).and_then(|notes| notes.iter_mut().find(|n| &n.id == id)) else { return false };
        if note.text == self.editor.text {
            return false;
        }
        note.text.clone_from(&self.editor.text);
        self.dirty = true;
        true
    }

    pub(crate) fn flush_notes(&mut self) -> bool {
        self.sync_note_editor();
        !self.dirty || self.persist()
    }

    pub fn add_note(&mut self, start: u32, end: u32, area: Option<[f32; 4]>, tx: &mut Tx) {
        self.add_note_with_reply(start, end, area, None, tx);
    }

    pub fn add_note_with_reply(&mut self, start: u32, end: u32, area: Option<[f32; 4]>, reply_to: Option<FixReply>, tx: &mut Tx) {
        // A note is about the scene as it was staged, and not about a face that somebody tries.
        self.leave_mocap();
        self.stop_flight();
        self.stop_settle();
        self.autoplay = false;
        self.monitor_drag = None;
        self.timeline_drag = None;
        self.around_drag = None;
        self.pause(false);
        self.ranging_armed = false;
        self.measuring = None;
        self.waiting.clear();
        self.clear_selection();
        let cam = self.camera_at(start);
        self.pending_note = Some(PendingNote { start, end, camera: cam, area, reply_to });
        if self.displayed_settled
            && let Some(view) = &self.view
            && view.frame == start
            && self.displayed_camera == cam
            && !self.displayed_face
            && self.last_pixels.is_some()
        {
            if self.frame != start {
                self.set_frame(start, true);
            }
            self.commit_pending_note(tx);
        } else {
            if !self.dirty {
                self.status = "Beeld vastleggen…".into();
            }
            self.set_frame(start, true);
        }
    }

    pub(super) fn commit_pending_note(&mut self, tx: &mut Tx) {
        let Some(pending) = self.pending_note.take() else { return };
        let Some(plan) = &self.plan else { return };
        let Some(shot) = &self.view else { return };
        let Some(pixels) = &self.last_pixels else { return };
        let mut note = make_note(plan, pending.start, pending.end, shot.clone(), pending.camera, pending.area);
        let reply_fix_id = pending.reply_to.as_ref().map(|r| r.fix_id.clone());
        note.reply_to = pending.reply_to;
        let png_path = self.folder.join(format!("{}.png", note.id));
        if let Err(err) = save_annotated_png(&png_path, shot.size, pixels, pending.area) {
            self.status = format!("Beeld niet opgeslagen: {err}");
            return;
        }
        let id = note.id.clone();
        let name = self.scene_name().to_string();
        if let Some(entries) = self.book.get_mut(&name) {
            entries.push(note);
            entries.sort_by_key(|n| n.start);
        }
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Notes;
        self.set_active_note(Some(id));
        let saved = self.persist();
        if saved && let Some(fix_id) = reply_fix_id {
            self.mark_fix(&fix_id, FixStatus::Replied);
        }
        tx.focus("note-editor", false);
    }

    pub(super) fn cancel_pending_note(&mut self) {
        if self.pending_note.take().is_some() && self.status == "Beeld vastleggen…" {
            self.status = if !self.entries().is_empty() { "Lokaal opgeslagen".into() } else { "Klaar".into() };
        }
    }

    pub fn select_note(&mut self, note: &Note) {
        if self.plan.is_none() {
            return;
        }
        self.cancel_pending_note();
        self.autoplay = false;
        self.leave_mocap();
        self.stop_flight();
        self.stop_settle();
        self.measuring = None;
        self.waiting.clear();
        self.pause(false);
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Notes;
        self.active_fix_id = None;
        self.show_original = false;
        self.set_active_note(Some(note.id.clone()));
        self.show_time(note.start);
        self.set_camera(note.camera);
        self.send_draw(self.frame, true);
        if let Some(plan) = &self.plan
            && note.plan != plan.key
        {
            self.status = "Let op, dit plan is gewijzigd".into();
        } else if !self.dirty {
            self.status = "Lokaal opgeslagen".into();
        }
    }

    pub fn set_active_note(&mut self, id: Option<String>) {
        if self.sync_note_editor() {
            self.persist();
        }
        self.active_note_id = id;
        let (text, area) = match self.active_note() {
            Some(note) => (note.text.clone(), note.area),
            None => (String::new(), None),
        };
        self.active_area = area;
        self.editor.text = text.clone();
        self.editor.anchor = text.len();
        self.editor.focus = text.len();
        self.last_editor_text = text;
    }

    pub fn is_selecting(&self) -> bool {
        self.select_mode || !self.selected_notes.is_empty()
    }

    pub fn toggle_select_mode(&mut self) {
        if self.is_selecting() {
            self.clear_selection();
        } else {
            self.select_mode = true;
        }
    }

    pub fn clear_selection(&mut self) {
        self.select_mode = false;
        self.selected_notes.clear();
        self.selection_anchor = None;
    }

    pub fn click_note(&mut self, note: &Note, mods: Mods) {
        if mods.shift {
            self.select_mode = true;
            let ids: Vec<String> = self.entries().iter().map(|n| n.id.clone()).collect();
            let target = ids.iter().position(|id| id == &note.id);
            let anchor = self.selection_anchor.as_deref().or(self.active_note_id.as_deref()).and_then(|aid| ids.iter().position(|id| id == aid)).or(target);
            if let (Some(a), Some(b)) = (anchor, target) {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                for id in &ids[lo..=hi] {
                    self.selected_notes.insert(id.clone());
                }
            }
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(note.id.clone());
            }
            return;
        }
        if mods.ctrl || mods.cmd || self.select_mode {
            self.select_mode = true;
            if !self.selected_notes.remove(&note.id) {
                self.selected_notes.insert(note.id.clone());
            }
            self.selection_anchor = Some(note.id.clone());
            return;
        }
        self.selection_anchor = Some(note.id.clone());
        self.select_note(note);
    }

    pub fn toggle_select_all_notes(&mut self) {
        let all_ids: Vec<String> = self.entries().iter().map(|n| n.id.clone()).collect();
        if all_ids.is_empty() {
            return;
        }
        self.select_mode = true;
        if all_ids.iter().all(|id| self.selected_notes.contains(id)) {
            self.selected_notes.clear();
        } else {
            self.selected_notes.extend(all_ids);
        }
    }

    pub fn fixed_note_ids_in_scene(&self) -> HashSet<String> {
        let referenced: HashSet<&str> = self.fixes.iter().filter_map(|f| f.note_id.as_deref()).collect();
        self.entries().iter().filter(|n| referenced.contains(n.id.as_str())).map(|n| n.id.clone()).collect()
    }

    pub fn select_fixed_notes(&mut self) {
        let fixed = self.fixed_note_ids_in_scene();
        if fixed.is_empty() {
            return;
        }
        self.select_mode = true;
        self.selected_notes = fixed;
    }

    pub fn delete_selected_notes(&mut self) {
        if self.selected_notes.is_empty() {
            return;
        }
        let name = self.scene_name().to_string();
        let selected = std::mem::take(&mut self.selected_notes);
        let deleting_active = self.active_note_id.as_ref().is_some_and(|id| selected.contains(id));
        if deleting_active {
            self.sync_note_editor();
        }
        let mut removed = Vec::new();
        if let Some(entries) = self.book.get_mut(&name) {
            let mut kept = Vec::with_capacity(entries.len());
            for (idx, note) in entries.drain(..).enumerate() {
                if selected.contains(&note.id) {
                    removed.push((idx, note));
                } else {
                    kept.push(note);
                }
            }
            *entries = kept;
        }
        if removed.is_empty() {
            return;
        }
        let count = removed.len();
        if deleting_active {
            self.set_active_note(None);
        }
        self.deleted.push(removed);
        self.select_mode = false;
        self.selection_anchor = None;
        if self.persist() {
            self.status = if count == 1 { "1 notitie verwijderd".into() } else { format!("{count} notities verwijderd") };
        }
    }

    pub fn delete_active_note(&mut self) {
        let Some(id) = self.active_note_id.clone() else { return };
        self.sync_note_editor();
        let name = self.scene_name().to_string();
        if let Some(entries) = self.book.get_mut(&name)
            && let Some(pos) = entries.iter().position(|n| n.id == id)
        {
            let removed = entries.remove(pos);
            self.selected_notes.remove(&id);
            self.deleted.push(vec![(pos, removed)]);
            self.set_active_note(None);
            self.persist();
        }
    }

    pub fn restore_deleted_note(&mut self) {
        let Some(mut batch) = self.deleted.pop() else { return };
        if batch.is_empty() {
            return;
        }
        batch.sort_by_key(|(idx, _)| *idx);
        let count = batch.len();
        let first = batch[0].1.clone();
        let name = self.scene_name().to_string();
        if let Some(entries) = self.book.get_mut(&name) {
            for (idx, note) in batch {
                let at = idx.min(entries.len());
                entries.insert(at, note);
            }
            // Stable sort preserves equal-frame relative order while keeping chronological order
            // if another note was added at an earlier frame before undo.
            entries.sort_by_key(|n| n.start);
        }
        self.select_note(&first);
        if self.persist() && count > 1 {
            self.status = format!("{count} notities hersteld");
        }
    }

    pub fn persist(&mut self) -> bool {
        let name = self.scene_name().to_string();
        let path = self.folder.join(format!("{name}.json"));
        let notes = self.book.get(&name).map_or(&[][..], Vec::as_slice);
        match save_notes(&path, notes) {
            Ok(()) => {
                self.dirty = false;
                self.status = "Lokaal opgeslagen".into();
                true
            }
            Err(err) => {
                self.dirty = true;
                self.status = format!("Opslaan mislukt: {err}");
                false
            }
        }
    }

    /// Copy the feedback on the open scene as files (instructions and pictures) for apps that take attachments, and as
    /// text that says where those files are for everything else.
    pub fn copy_feedback(&mut self, tx: &mut Tx) {
        let bundle = match export_bundle(&self.folder, self.entries(), &self.game, &self.film_command) {
            Ok(bundle) => bundle,
            Err(err) => {
                self.status = format!("Kopiëren mislukt: {err:#}");
                return;
            }
        };
        let text = format!("{}\n\nDeze tekst en de beelden staan in {}", bundle.text, bundle.dir.display());
        self.last_clipboard = Some(text.clone());
        let pictures = bundle.files.len() - 1;
        let copied = match (pictures, bundle.missing) {
            (1, 0) => "Gekopieerd met 1 beeld".into(),
            (_, 0) => format!("Gekopieerd met {pictures} beelden"),
            (_, 1) => format!("Gekopieerd, 1 van {} beelden ontbreekt", pictures + 1),
            (_, missing) => format!("Gekopieerd, {missing} van {} beelden ontbreken", pictures + missing),
        };
        self.status = "Kopiëren…".into();
        tx.copy_rich_then(ClipboardContent::new(text).with_files(bundle.files), |s: &mut Self, result, _| {
            s.status = match result {
                Ok(()) => copied,
                Err(err) => format!("Kopiëren mislukt: {err}"),
            };
        });
    }
}
