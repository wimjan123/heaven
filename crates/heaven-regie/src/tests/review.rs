use super::*;

#[test]
fn changing_quality_and_cancelling_a_capture_keep_a_failed_save_visible() {
    let (dir, mut rt) = open_app("review-quality");
    rt.update(|s, tx| s.add_note(0, 0, None, tx));
    fs::create_dir(dir.join("Take.tmp")).unwrap();
    rt.state.editor.text = "Unsaved change".into();
    rt.frame(0.032);
    let error = rt.state.status.clone();
    assert!(error.starts_with("Opslaan mislukt"));

    rt.state.set_quality(Preview::High);
    assert!(rt.state.view.is_none());
    rt.frame(0.048);
    assert!(rt.state.is_ready());
    assert_eq!(rt.state.status, error);
    assert!(rt.state.dirty);

    rt.update(|s, tx| s.add_note(10, 10, None, tx));
    assert!(rt.state.pending_note.is_some());
    assert_eq!(rt.state.status, error);
    rt.state.seek(20, true);
    assert!(rt.state.pending_note.is_none());
    assert_eq!(rt.state.status, error);
    assert!(rt.state.dirty);
    assert_eq!(rt.state.entries()[0].text, "Unsaved change");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn undo_restores_the_last_edit_before_single_and_bulk_deletion() {
    let (dir, mut rt) = open_app("review-delete");
    rt.update(|s, tx| s.add_note(0, 0, None, tx));
    rt.state.editor.text = "Before delete".into();
    rt.state.delete_active_note();
    rt.state.restore_deleted_note();
    assert_eq!(rt.state.editor.text, "Before delete");

    rt.update(|s, tx| s.add_note(0, 0, None, tx));
    rt.state.toggle_select_all_notes();
    assert_eq!(rt.state.selected_notes.len(), 2);
    rt.state.editor.text = "Before bulk delete".into();
    rt.state.delete_selected_notes();
    assert!(rt.state.entries().is_empty());
    rt.state.restore_deleted_note();
    let saved = model::read_notes(&dir.join("Take.json")).unwrap();
    assert_eq!(saved[0].text, "Before delete");
    assert_eq!(saved[1].text, "Before bulk delete");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reload_keeps_unsaved_edits_and_renders_despite_a_failed_save() {
    let (dir, mut rt) = open_app("review-reload");
    rt.update(|s, tx| s.add_note(0, 0, None, tx));
    fs::create_dir(dir.join("Take.tmp")).unwrap();
    rt.state.editor.text = "Edit before reload".into();
    let generation = rt.state.generation;
    rt.state.reload_current_scene();
    assert_eq!(rt.state.generation, generation + 1);
    rt.frame(0.032);
    rt.frame(0.048);
    assert!(rt.state.is_ready());
    assert!(rt.state.dirty);
    assert!(rt.state.status.starts_with("Opslaan mislukt"));
    assert_eq!(rt.state.entries()[0].text, "Edit before reload");

    fs::remove_dir(dir.join("Take.tmp")).unwrap();
    assert!(rt.state.flush_notes());
    assert_eq!(model::read_notes(&dir.join("Take.json")).unwrap()[0].text, "Edit before reload");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn queued_reply_still_draws_the_fix_when_a_save_fails_during_loading() {
    let (dir, mut rt) = open_app("review-loading");
    rt.state.scenes.push(SceneInfo { name: "Second".into(), lines: BTreeMap::new() });
    rt.update(|s, tx| s.add_note(0, 0, None, tx));
    let note = Note { id: "other".into(), scene: "Second".into(), ..rt.state.active_note().unwrap().clone() };
    rt.state.book.insert("Second".into(), vec![note]);
    rt.state.import_pasted_fixes("Regie-Fix: Second | door +10f | Camera");
    let id = rt.state.fixes[0].id.clone();
    rt.update(|s, tx| s.reply_to_fix(&id, tx));
    assert!(rt.state.pending_fix_jump.as_ref().unwrap().reply);

    // The target book is editable before the render worker sends Ready.
    fs::create_dir(dir.join("Second.tmp")).unwrap();
    rt.state.selected_notes.insert("other".into());
    rt.state.delete_selected_notes();
    assert!(rt.state.dirty);
    rt.frame(0.032);
    rt.frame(0.048);
    assert_eq!(rt.state.view.as_ref().map(|shot| shot.frame), Some(42));
    assert!(rt.state.is_ready());
    assert!(rt.state.loading_message.is_empty());
    assert!(rt.state.status.starts_with("Opslaan mislukt"));
    assert!(rt.state.entries().is_empty());
    assert_eq!(rt.state.fix_status(&id), None);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selecting_and_seeking_keep_edits_made_since_the_last_poll() {
    let (dir, mut rt) = open_app("review-selection");
    rt.update(|s, tx| s.add_note(0, 0, None, tx));
    let first = rt.state.active_note().unwrap().clone();
    rt.update(|s, tx| s.add_note(0, 0, None, tx));
    rt.state.editor.text = "Before selection".into();
    rt.state.select_note(&first);
    rt.state.editor.text = "Before seek".into();
    rt.state.seek(10, true);
    assert!(rt.state.active_note().is_none());
    let saved = model::read_notes(&dir.join("Take.json")).unwrap();
    assert_eq!(saved[0].text, "Before seek");
    assert_eq!(saved[1].text, "Before selection");
    assert_eq!(rt.state.entries(), saved);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_note_save_blocks_fix_jumps_and_replies_until_retry() {
    let (dir, mut rt) = open_app("review-retry");
    rt.state.scenes.push(SceneInfo { name: "Second".into(), lines: BTreeMap::new() });
    rt.state.book.insert("Second".into(), Vec::new());
    rt.state.import_pasted_fixes("Regie-Fix: Second | door +10f | Camera");
    let id = rt.state.fixes[0].id.clone();
    rt.update(|s, tx| s.add_note(0, 0, None, tx));
    let note_id = rt.state.active_note_id.clone().unwrap();
    // A directory at the temporary file path reliably blocks saves even when running as root.
    fs::create_dir(dir.join("Take.tmp")).unwrap();
    rt.state.editor.text = "Unsaved change".into();
    // The switch may arrive before the next poll copies the edit into the book.
    let generation = rt.state.generation;
    for reply in [false, true] {
        if reply {
            rt.update(|s, tx| s.reply_to_fix(&id, tx));
        } else {
            rt.state.jump_to_fix(&id);
        }
        assert!(rt.state.dirty);
        assert!(rt.state.status.starts_with("Opslaan mislukt"));
        assert_eq!(rt.state.scene_name(), "Take");
        assert_eq!(rt.state.generation, generation);
        assert!(rt.state.pending_fix_jump.is_none());
        assert!(rt.state.active_fix_id.is_none());
        assert_eq!(rt.state.active_note_id.as_ref(), Some(&note_id));
        assert_eq!(rt.state.editor.text, "Unsaved change");
    }

    fs::remove_dir(dir.join("Take.tmp")).unwrap();
    rt.update(|s, tx| s.reply_to_fix(&id, tx));
    assert_eq!(model::read_notes(&dir.join("Take.json")).unwrap()[0].text, "Unsaved change");
    assert_eq!(rt.state.scene_name(), "Second");
    assert!(rt.state.pending_fix_jump.as_ref().unwrap().reply);
    rt.frame(0.048);
    rt.frame(0.064);
    assert_eq!(rt.state.active_note().unwrap().start, 42);
    assert_eq!(rt.state.fix_status(&id), Some(fixes::FixStatus::Replied));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pasted_fixes_keep_first_occurrence_and_rollback_on_write_error() {
    let (dir, mut rt) = open_app("review-paste");
    let app = &mut rt.state;
    assert_eq!(app.import_pasted_fixes("Regie-Fix: Take | A"), 1);
    let batch = "Regie-Fix: Take | B\nRegie-Fix: Take | A\nRegie-Fix: Take | B\nRegie-Fix: Take | C";
    let tmp = dir.join(fixes::FIX_STORE_FILE).with_extension("tmp");
    fs::create_dir(&tmp).unwrap();
    assert_eq!(app.import_pasted_fixes(batch), 0);
    assert_eq!(app.fixes.len(), 1);
    assert_eq!(app.fix_store.pasted, app.fixes);
    fs::remove_dir(&tmp).unwrap();
    assert_eq!(app.import_pasted_fixes(batch), 2);
    assert_eq!(app.import_pasted_fixes(batch), 0);
    assert_eq!(app.fixes.iter().map(|f| f.summary.as_str()).collect::<Vec<_>>(), ["B", "C", "A"]);
    assert_eq!(fixes::read_fix_store(&dir.join(fixes::FIX_STORE_FILE)).unwrap().pasted, app.fixes);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_status_writes_preserve_previous_reviews_and_saved_reply() {
    let (dir, mut rt) = open_app("review-status");
    rt.state.import_pasted_fixes("Regie-Fix: Take | A\nRegie-Fix: Take | B");
    let first = rt.state.fixes[0].id.clone();
    let second = rt.state.fixes[1].id.clone();
    rt.state.accept_fix(&first);
    let path = dir.join(fixes::FIX_STORE_FILE);
    let saved = fixes::read_fix_store(&path).unwrap();
    fs::create_dir(path.with_extension("tmp")).unwrap();
    rt.state.reopen_fix(&first);
    assert_eq!(rt.state.fix_store, saved);
    rt.state.accept_fix(&second);
    assert_eq!(rt.state.fix_store, saved);
    rt.state.accept_all_open_fixes();
    assert_eq!(rt.state.fix_store, saved);
    rt.update(|s, tx| s.reply_to_fix(&first, tx));
    assert!(rt.state.status.starts_with("Fix-status niet opgeslagen"));
    assert_eq!(rt.state.fix_store, saved);
    assert_eq!(fixes::read_fix_store(&path).unwrap(), saved);
    let notes = model::read_notes(&dir.join("Take.json")).unwrap();
    assert_eq!(notes[0].reply_to.as_ref().unwrap().fix_id, first);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stepping_wraps_around_open_fixes_in_scope() {
    let (dir, mut rt) = open_app("review-step");
    let app = &mut rt.state;
    app.import_pasted_fixes("Regie-Fix: Take | hello +2f | A\nRegie-Fix: Other | B\nRegie-Fix: Take | C\nRegie-Fix: Take | door +4f | D");
    let handled = app.fixes[2].id.clone();
    app.accept_fix(&handled);
    app.fixes_scope = app::FixesScope::Scene;
    for (delta, frame) in [(-1, 36), (1, 2), (1, 36), (1, 2), (-1, 36)] {
        app.step_fix(delta);
        assert_eq!(app.frame, frame);
    }
    app.accept_all_open_fixes();
    assert_eq!(app.open_fix_count(), 1);
    app.step_fix(1);
    assert_eq!(app.frame, 36);
    fs::remove_dir_all(dir).unwrap();
}
