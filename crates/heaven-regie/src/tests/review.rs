use super::*;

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
