//! Regie review actions. Parsing Git and clipboard data lives in [`crate::fixes`].

use std::collections::HashSet;

use rune::Tx;

use super::{FeedbackView, FixesScope, PendingFixJump, RegieApp, SidebarTab};
use crate::{
    fixes::{FIX_STORE_FILE, FixEntry, FixStatus, load_git_fixes, parse_pasted_fixes, save_fix_store},
    model::{FixReply, Note},
};

impl RegieApp {
    /// Refresh the fix list from Git (`Regie-Fix:` trailers + story diff fallback) merged with pasted fixes.
    pub fn reload_fixes(&mut self) {
        let known_scenes: Vec<String> = self.scenes.iter().map(|s| s.name.clone()).collect();
        let git_fixes = load_git_fixes(&self.root, &known_scenes);
        let mut seen = HashSet::new();
        let mut merged = Vec::new();
        for fix in self.fix_store.pasted.iter().cloned().chain(git_fixes) {
            if seen.insert(fix.id.clone()) {
                merged.push(fix);
            }
        }
        self.fixes = merged;
    }

    pub fn persist_fix_store(&mut self) -> bool {
        let path = self.folder.join(FIX_STORE_FILE);
        match save_fix_store(&path, &self.fix_store) {
            Ok(()) => true,
            Err(err) => {
                self.status = format!("Fix-status niet opgeslagen: {err}");
                false
            }
        }
    }

    pub fn fix_status(&self, id: &str) -> Option<FixStatus> {
        self.fix_store.statuses.get(id).copied()
    }

    pub fn is_fix_open(&self, fix: &FixEntry) -> bool {
        self.fix_status(&fix.id).is_none()
    }

    pub fn open_fix_count(&self) -> usize {
        self.fixes.iter().filter(|f| self.is_fix_open(f)).count()
    }

    pub fn open_fix_count_for_scene(&self, scene: &str) -> usize {
        self.fixes.iter().filter(|f| f.scene == scene && self.is_fix_open(f)).count()
    }

    pub fn visible_fixes(&self, open: bool) -> Vec<&FixEntry> {
        self.fixes
            .iter()
            .filter(|f| {
                let scope_ok = match self.fixes_scope {
                    FixesScope::All => true,
                    FixesScope::Scene => f.scene == self.scene_name(),
                };
                scope_ok && self.is_fix_open(f) == open
            })
            .collect()
    }

    pub fn note_by_id(&self, id: &str) -> Option<&Note> {
        self.book.values().flatten().find(|n| n.id == id)
    }

    pub fn open_fixes_view(&mut self) {
        self.open_menu = None;
        self.set_tab(SidebarTab::Feedback);
        self.feedback_view = FeedbackView::Fixes;
    }

    pub(super) fn cancel_pending_fix_jump(&mut self) {
        if self.pending_fix_jump.take().is_some() {
            self.active_fix_id = None;
        }
    }

    // Resolve only against the requested scene. A failed save must leave the current editor
    // and selection intact, without scheduling a jump for a scene we never opened.
    fn prepare_fix(&mut self, id: &str, reply: bool) -> Option<(FixEntry, u32)> {
        let fix = self.fixes.iter().find(|f| f.id == id)?.clone();
        if self.mocap.is_busy() {
            return None;
        }
        let switch = if fix.scene == self.scene_name() {
            None
        } else {
            let Some(index) = self.scenes.iter().position(|s| s.name == fix.scene) else {
                self.cancel_pending_fix_jump();
                self.status = format!("Scène {} niet gevonden", fix.scene);
                return None;
            };
            Some(index)
        };

        if !self.flush_notes() {
            return None;
        }
        self.cancel_pending_note();
        self.autoplay = false;
        if switch.is_none()
            && let Some(plan) = &self.plan
        {
            self.pending_fix_jump = None;
            let target = fix.anchor.resolve(plan);
            return Some((fix, target));
        }

        // A later click replaces the request even if this scene is already loading.
        self.leave_mocap();
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Fixes;
        self.active_fix_id = Some(fix.id.clone());
        self.pending_fix_jump = Some(PendingFixJump { fix_id: fix.id, reply });
        if let Some(index) = switch {
            self.scene_index = index;
            self.open_current_scene();
        }
        None
    }

    pub(super) fn draw_fix_or_start(&mut self, tx: Option<&mut Tx>) {
        if let Some(jump) = self.pending_fix_jump.take()
            && let Some(fix) = self.fixes.iter().find(|f| f.id == jump.fix_id && f.scene == self.scene_name())
            && let Some(plan) = &self.plan
        {
            let target = fix.anchor.resolve(plan);
            self.active_fix_id = Some(jump.fix_id.clone());
            self.show_time(target);
            if jump.reply
                && let Some(tx) = tx
            {
                self.reply_to_fix(&jump.fix_id, tx);
                // A capture requests its own frame. If saving prevented it, still show the fix.
                if self.pending_note.is_some() {
                    return;
                }
            }
            self.send_draw(target, true);
        } else {
            self.active_fix_id = None;
            self.send_draw(0, true);
        }
    }

    /// Show the build's own camera at the fix, without applying an old note's proposal.
    pub fn jump_to_fix(&mut self, id: &str) {
        let Some((fix, target)) = self.prepare_fix(id, false) else { return };
        self.leave_mocap();
        self.stop_flight();
        self.stop_settle();
        self.measuring = None;
        self.waiting.clear();
        self.pause(false);
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Fixes;
        self.active_fix_id = Some(fix.id);
        self.set_active_note(None);
        self.show_original = !self.proposal_at(target).is_empty();
        self.replay = None;
        self.set_frame(target, true);
        if !self.dirty {
            self.status = format!("Fix in {}", fix.scene);
        }
    }

    pub fn step_fix(&mut self, delta: isize) {
        let fixes = self.visible_fixes(true);
        let len = fixes.len();
        if len == 0 {
            return;
        }
        let next = match fixes.iter().position(|f| Some(&f.id) == self.active_fix_id.as_ref()) {
            Some(pos) => (pos + delta.rem_euclid(len as isize) as usize) % len,
            None if delta < 0 => len - 1,
            None => 0,
        };
        let id = fixes[next].id.clone();
        self.jump_to_fix(&id);
    }

    pub(super) fn mark_fix(&mut self, id: &str, status: FixStatus) -> bool {
        let previous = self.fix_store.statuses.insert(id.to_owned(), status);
        if self.persist_fix_store() {
            return true;
        }
        if let Some(previous) = previous {
            self.fix_store.statuses.insert(id.to_owned(), previous);
        } else {
            self.fix_store.statuses.remove(id);
        }
        false
    }

    pub fn accept_fix(&mut self, id: &str) {
        if self.mark_fix(id, FixStatus::Accepted) {
            self.status = "Fix afgevinkt".into();
        }
    }

    pub fn accept_all_open_fixes(&mut self) {
        let ids: Vec<String> = self.visible_fixes(true).into_iter().map(|f| f.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let prev = self.fix_store.statuses.clone();
        for id in ids {
            self.fix_store.statuses.insert(id, FixStatus::Accepted);
        }
        if self.persist_fix_store() {
            self.status = if count == 1 { "1 fix afgevinkt".into() } else { format!("{count} fixes afgevinkt") };
        } else {
            self.fix_store.statuses = prev;
        }
    }

    pub fn reopen_fix(&mut self, id: &str) {
        let prev = self.fix_store.statuses.remove(id);
        if self.persist_fix_store() {
            self.status = "Fix heropend".into();
        } else if let Some(st) = prev {
            self.fix_store.statuses.insert(id.to_string(), st);
        }
    }

    /// Create a follow-up note replying directly to `id`, preserving the prior fix context for `Kopieer alles`.
    /// Review status (`Replied`) is persisted only after the screenshot and note are saved.
    pub fn reply_to_fix(&mut self, id: &str, tx: &mut Tx) {
        let Some((fix, anchor)) = self.prepare_fix(id, true) else { return };
        let already_landed = self.active_fix_id.as_deref() == Some(id) && self.active_note_id.is_none();
        let target = if already_landed { self.frame } else { anchor };
        if !already_landed {
            // Never inherit a previous note's area highlight or camera override when replying directly to a fix.
            self.set_active_note(None);
            self.active_area = None;
            self.show_original = !self.proposal_at(target).is_empty();
        }
        let area = if already_landed { self.active_area } else { None };
        let original_note = fix.note_id.as_deref().and_then(|nid| self.note_by_id(nid)).map(|n| n.text.clone()).filter(|t| !t.trim().is_empty());
        let reply = FixReply { fix_id: fix.id.clone(), commit: fix.commit, summary: fix.summary, original_note };
        self.active_fix_id = Some(fix.id);
        self.add_note_with_reply(target, target, area, Some(reply), tx);
    }

    pub fn paste_fixes(&mut self, tx: &mut Tx) {
        self.status = "Klembord lezen…".into();
        tx.read_clipboard(|s: &mut Self, content, _| {
            s.import_pasted_fixes(content.text());
        });
    }

    pub fn import_pasted_fixes(&mut self, text: &str) -> usize {
        let parsed = parse_pasted_fixes(text, self.scene_name());
        if parsed.is_empty() {
            self.status = "Geen Regie-Fix regels op het klembord".into();
            return 0;
        }
        let mut seen: HashSet<_> = self.fixes.iter().map(|f| f.id.clone()).collect();
        let mut added: Vec<_> = parsed.into_iter().filter(|entry| seen.insert(entry.id.clone())).collect();
        let count = added.len();
        if count == 0 {
            self.status = "Deze fixes staan er al in".into();
            return 0;
        }
        // Newest pasted items appear first; roll back on persistence failure.
        added.append(&mut self.fix_store.pasted);
        self.fix_store.pasted = added;
        if !self.persist_fix_store() {
            self.fix_store.pasted.drain(..count);
            return 0;
        }
        self.reload_fixes();
        self.tab = SidebarTab::Feedback;
        self.feedback_view = FeedbackView::Fixes;
        self.status = if count == 1 { "1 fix geplakt".into() } else { format!("{count} fixes geplakt") };
        count
    }
}
