//! Feedback sidebar views (notes list, bulk selection, editor, and fix review cards).

use rune::{Cursor, El, ScrollSpec, TextStyle, Tx, col, el, row, text, text_input};

use super::{
    BG_ACTIVE, BG_CTRL, BG_INPUT, BORDER, BORDER_ACTIVE, BORDER_SUBTLE, GOLD, MINT, MINT_TEXT, PURPLE, RED, TEXT, TEXT_DARK, TEXT_DIM, body_style, btn,
    dim_style, heading_style, rgb, rgba,
};
use crate::{
    app::{FeedbackView, FixesScope, RegieApp},
    fixes::{FixEntry, FixSource, FixStatus},
    model::span,
};

pub(super) fn feedback_panel(s: &RegieApp) -> El {
    let open_fixes = s.open_fix_count();
    let notes_label = format!("Notities ({})", s.entries().len());
    let fixes_label = if open_fixes > 0 { format!("Fixes ({open_fixes})") } else { "Fixes".into() };
    let switcher = row()
        .key("feedback-switch")
        .w_full()
        .gap(6.0)
        .child(
            btn("subtab-notes", notes_label, s.feedback_view == FeedbackView::Notes, false, true)
                .h(26.0)
                .grow(1.0)
                .on_press(|s: &mut RegieApp| s.feedback_view = FeedbackView::Notes),
        )
        .child(
            btn("subtab-fixes", fixes_label, s.feedback_view == FeedbackView::Fixes, false, true)
                .h(26.0)
                .grow(1.0)
                .on_press(|s: &mut RegieApp| s.feedback_view = FeedbackView::Fixes),
        );

    let body = match s.feedback_view {
        FeedbackView::Notes => notes_subpanel(s),
        FeedbackView::Fixes => fixes_subpanel(s),
    };

    col().key("feedback-panel").w_full().h_full().grow(1.0).min_h(0.0).gap(10.0).child(switcher).child(body)
}

fn notes_subpanel(s: &RegieApp) -> El {
    let ready = s.is_ready();
    let mut mark_btn = btn("btn-marker", "Marker (M)", false, false, ready).grow(1.0);
    if ready {
        mark_btn = mark_btn.on_press(|s: &mut RegieApp, tx: &mut Tx| s.add_note(s.frame, s.frame, None, tx));
    }
    let mut range_btn = btn("btn-range", "Arceren", s.ranging_armed, false, ready).grow(1.0);
    if ready {
        range_btn = range_btn.on_press(|s: &mut RegieApp| s.ranging_armed = !s.ranging_armed);
    }

    let hint = if s.ranging_armed {
        "Sleep van begin tot eind op de tijdlijn hieronder."
    } else if s.is_selecting() {
        "Klik notities aan om te selecteren. Shift + klik selecteert een bereik."
    } else {
        "Sleep in beeld om een gebied te arceren. Shift + sleep op de tijdlijn voor een tijdvak."
    };

    let entries = s.entries();
    let selecting = s.is_selecting();
    let fixed_ids = s.fixed_note_ids_in_scene();

    let mut header =
        row().w_full().items_center().gap(6.0).child(text(format!("Notities   {}", entries.len())).font(heading_style()).color(TEXT)).child(el().grow(1.0));
    if !s.deleted.is_empty() {
        header = header.child(btn("btn-undo", "Herstel", false, false, true).h(24.0).on_press(|s: &mut RegieApp| s.restore_deleted_note()));
    }
    if !entries.is_empty() {
        header = header.child(
            btn("btn-select-mode", if selecting { "Klaar" } else { "Selecteer" }, selecting, false, true)
                .h(24.0)
                .on_press(|s: &mut RegieApp| s.toggle_select_mode()),
        );
    }

    let mut bulk_bar: Option<El> = None;
    if selecting && !entries.is_empty() {
        let selected_count = entries.iter().filter(|n| s.selected_notes.contains(&n.id)).count();
        let all_selected = selected_count == entries.len();
        let mut bar = row().key("bulk-bar").w_full().items_center().gap(6.0).child(
            btn("btn-select-all", if all_selected { "Geen" } else { "Alles" }, false, false, true)
                .h(26.0)
                .px(8.0)
                .on_press(|s: &mut RegieApp| s.toggle_select_all_notes()),
        );
        if !fixed_ids.is_empty() {
            bar = bar.child(
                btn("btn-select-fixed", format!("Gefixte ({})", fixed_ids.len()), false, false, true)
                    .h(26.0)
                    .px(8.0)
                    .on_press(|s: &mut RegieApp| s.select_fixed_notes()),
            );
        }
        let can_delete = selected_count > 0;
        let mut del_btn = btn("btn-delete-selected", format!("Verwijder ({selected_count})"), false, false, can_delete).h(26.0).px(8.0);
        if can_delete {
            del_btn = del_btn.fill(rgba(255, 107, 94, 0.22)).hover(rgba(255, 107, 94, 0.34)).border(1.0, RED).on_press(|s: &mut RegieApp| {
                s.delete_selected_notes();
            });
        }
        bulk_bar = Some(bar.child(el().grow(1.0)).child(del_btn));
    }

    let mut list = col().key("notes-list").w_full().grow(1.0).min_h(80.0).gap(4.0).scroll(ScrollSpec::default());
    for note in entries {
        let selected = s.active_note_id.as_deref() == Some(note.id.as_str());
        let checked = s.selected_notes.contains(&note.id);
        let is_fixed = fixed_ids.contains(&note.id);
        let accent = if note.reply_to.is_some() {
            MINT_TEXT
        } else if !note.camera.is_empty() {
            PURPLE
        } else {
            GOLD
        };
        let kind = if note.reply_to.is_some() {
            "Reactie"
        } else if !note.camera.is_empty() {
            "Camera"
        } else if note.area.is_some() {
            "Gebied"
        } else if note.end > note.start {
            "Tijdvak"
        } else {
            "Marker"
        };
        let preview = {
            let trimmed = note.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if trimmed.is_empty() { note.at.clone() } else { trimmed }
        };
        let cloned = note.clone();

        let mut meta = row().w_full().items_center().gap(6.0).child(text(format!("{}  ·  {kind}", span(note))).font(dim_style()).color(accent));
        if is_fixed {
            meta = meta.child(el().grow(1.0)).child(
                el().px(5.0)
                    .py(1.0)
                    .radius(4.0)
                    .fill(BG_ACTIVE)
                    .border(1.0, BORDER_ACTIVE)
                    .child(text("Gefixed").font(TextStyle::new(10.0, 650.0)).color(MINT_TEXT)),
            );
        }

        let content = col().grow(1.0).min_w(0.0).gap(2.0).child(meta).child(text(preview).font(body_style()).color(TEXT).max_lines(1).ellipsis("…"));

        let mut card = row()
            .key(format!("note-{}", note.id))
            .w_full()
            .px(8.0)
            .py(7.0)
            .gap(8.0)
            .items_center()
            .radius(5.0)
            .fill(if checked {
                rgb(0x23, 0x3b, 0x3a)
            } else if selected {
                rgb(0x26, 0x3b, 0x40)
            } else {
                BG_INPUT
            })
            .hover(rgb(0x2d, 0x34, 0x3d))
            .border(1.0, if checked || selected { BORDER_ACTIVE } else { BORDER_SUBTLE })
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut RegieApp, tx: &mut Tx| s.click_note(&cloned, tx.mods()));

        if selecting {
            let box_el = el()
                .w(16.0)
                .h(16.0)
                .radius(4.0)
                .center()
                .fill(if checked { MINT } else { BG_CTRL })
                .border(1.0, if checked { MINT } else { BORDER })
                .child(text(if checked { "✓" } else { "" }).font(TextStyle::new(11.0, 700.0)).color(TEXT_DARK));
            card = card.child(box_el);
        }
        list = list.child(card.child(content));
    }

    let active = s.active_note();
    let edit_title = active.map_or_else(|| "Nieuwe notitie".to_string(), span);
    let mut edit_head = row().w_full().items_center().child(text(edit_title).font(heading_style()).color(TEXT)).child(el().grow(1.0));
    if active.is_some() {
        edit_head = edit_head.child(btn("btn-delete", "Verwijder", false, false, true).h(26.0).on_press(|s: &mut RegieApp| s.delete_active_note()));
    }

    let placeholder = if active.is_some() { "Wat wil je hier veranderen?" } else { "Plaats een marker om te schrijven." };
    let mut editor_box = text_input(&s.editor, body_style())
        .key("note-editor")
        .w_full()
        .h(96.0)
        .padding(8.0)
        .radius(6.0)
        .fill(BG_INPUT)
        .border(1.0, if s.editor.focused { MINT } else { BORDER_SUBTLE })
        .color(TEXT)
        .placeholder(placeholder, TEXT_DIM);
    if active.is_some() {
        editor_box = editor_box.on_edit(|s: &mut RegieApp| &mut s.editor);
    }

    let mut out = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(row().w_full().gap(6.0).child(mark_btn).child(range_btn))
        .child(text(hint).font(dim_style()).color(TEXT_DIM).wrap())
        .child(header);
    if let Some(bar) = bulk_bar {
        out = out.child(bar);
    }
    out = out.child(list).child(edit_head);
    if let Some(reply) = active.and_then(|n| n.reply_to.as_ref()) {
        out = out.child(
            el().key("reply-context")
                .w_full()
                .px(8.0)
                .py(5.0)
                .radius(5.0)
                .fill(BG_ACTIVE)
                .border(1.0, BORDER_ACTIVE)
                .child(text(format!("Reactie op fix: {}", reply.summary)).font(dim_style()).color(MINT_TEXT).max_lines(2).ellipsis("…")),
        );
    }
    out.child(editor_box)
}

fn fixes_subpanel(s: &RegieApp) -> El {
    let free = !s.mocap.is_busy();
    let open = s.visible_fixes(true);
    let handled = s.visible_fixes(false);
    let has_open = !open.is_empty();

    let scope_row = row()
        .w_full()
        .gap(6.0)
        .child(
            btn("btn-fixes-all", "Alle scènes", s.fixes_scope == FixesScope::All, false, true)
                .h(26.0)
                .px(8.0)
                .grow(1.0)
                .on_press(|s: &mut RegieApp| s.fixes_scope = FixesScope::All),
        )
        .child(
            btn("btn-fixes-scene", "Deze scène", s.fixes_scope == FixesScope::Scene, false, true)
                .h(26.0)
                .px(8.0)
                .grow(1.0)
                .on_press(|s: &mut RegieApp| s.fixes_scope = FixesScope::Scene),
        )
        .child(btn("btn-paste-fixes", "Plak", false, false, true).h(26.0).px(9.0).on_press(|s: &mut RegieApp, tx: &mut Tx| s.paste_fixes(tx)));

    let mut prev_btn = btn("btn-prev-fix", "⟨ Vorige", false, false, free && has_open).h(26.0).px(8.0);
    let mut next_btn = btn("btn-next-fix", "Volgende ⟩", false, false, free && has_open).h(26.0).px(8.0);
    if free && has_open {
        prev_btn = prev_btn.on_press(|s: &mut RegieApp| s.step_fix(-1));
        next_btn = next_btn.on_press(|s: &mut RegieApp| s.step_fix(1));
    }
    let mut nav_row = row().w_full().items_center().gap(6.0).child(prev_btn).child(next_btn).child(el().grow(1.0));
    if has_open {
        nav_row = nav_row.child(btn("btn-accept-all", "Alles akkoord", false, false, true).h(26.0).px(8.0).on_press(|s: &mut RegieApp| {
            s.accept_all_open_fixes();
        }));
    }

    let mut list = col().key("fixes-list").w_full().grow(1.0).min_h(80.0).gap(6.0).scroll(ScrollSpec::default());
    if open.is_empty() && handled.is_empty() {
        list = list.child(
            text("Nog geen fixes in deze build. Gebruik Regie-Fix: in een commitbericht of plak fixes met de knop Plak hierboven.")
                .font(dim_style())
                .color(TEXT_DIM)
                .wrap(),
        );
    } else if open.is_empty() {
        list = list.child(text("Alle fixes in deze weergave zijn afgehandeld.").font(dim_style()).color(MINT_TEXT).wrap());
    }

    for fix in &open {
        list = list.child(fix_card(s, fix, None, free));
    }

    if !handled.is_empty() {
        let arrow = if s.show_handled_fixes { "▾" } else { "▸" };
        list = list.child(
            btn("btn-toggle-handled", format!("{arrow} Afgehandeld ({})", handled.len()), false, false, true)
                .w_full()
                .h(26.0)
                .on_press(|s: &mut RegieApp| s.show_handled_fixes = !s.show_handled_fixes),
        );
        if s.show_handled_fixes {
            for fix in &handled {
                let status = s.fix_status(&fix.id);
                list = list.child(fix_card(s, fix, status, free));
            }
        }
    }

    col().key("fixes-subpanel").w_full().grow(1.0).min_h(0.0).gap(8.0).child(scope_row).child(nav_row).child(list)
}

fn fix_card(s: &RegieApp, fix: &FixEntry, status: Option<FixStatus>, free: bool) -> El {
    let selected = s.active_fix_id.as_deref() == Some(fix.id.as_str());
    let plan = (fix.scene == s.scene_name()).then_some(s.plan.as_ref()).flatten();
    let where_str = fix.anchor.display(plan);
    let mut head_parts = Vec::new();
    if s.fixes_scope == FixesScope::All || fix.scene != s.scene_name() {
        head_parts.push(fix.scene.clone());
    }
    head_parts.push(where_str);
    let head = head_parts.join("  ·  ");

    let mut stamp_parts = Vec::new();
    if let Some(sha) = fix.short_commit() {
        stamp_parts.push(sha.to_string());
    }
    if let Some(date) = fix.short_date() {
        stamp_parts.push(date);
    }
    let meta_color = if status.is_some() {
        TEXT_DIM
    } else if fix.source == FixSource::GitDiff {
        GOLD
    } else {
        MINT_TEXT
    };

    let jump_id = fix.id.clone();
    let mut top = col().w_full().gap(3.0).child(
        row()
            .w_full()
            .items_center()
            .gap(6.0)
            .child(el().grow(1.0).min_w(0.0).clip_x().child(text(head).font(dim_style()).color(meta_color).max_lines(1).ellipsis("…")))
            .child(text(fix.source.label()).font(TextStyle::new(10.5, 600.0)).color(TEXT_DIM)),
    );
    top = top.child(text(fix.summary.clone()).font(body_style()).color(if status.is_some() { TEXT_DIM } else { TEXT }).wrap());
    if let Some(orig) = fix.note_id.as_deref().and_then(|nid| s.note_by_id(nid)).map(|n| n.text.trim()).filter(|t| !t.is_empty()) {
        top = top.child(text(format!("Notitie: {orig}")).font(dim_style()).color(TEXT_DIM).max_lines(2).ellipsis("…"));
    }
    if free {
        top = top.cursor(Cursor::Pointer).on_press(move |s: &mut RegieApp| s.jump_to_fix(&jump_id));
    }

    let mut actions = row().w_full().items_center().gap(6.0);
    if let Some(st) = status {
        let reopen_id = fix.id.clone();
        actions = actions.child(text(st.label()).font(TextStyle::new(11.0, 650.0)).color(TEXT_DIM)).child(
            btn(format!("fix-reopen-{}", fix.id), "Heropen", false, false, true).h(24.0).px(8.0).on_press(move |s: &mut RegieApp| s.reopen_fix(&reopen_id)),
        );
    } else {
        let accept_id = fix.id.clone();
        actions = actions.child(
            btn(format!("fix-accept-{}", fix.id), "Akkoord", false, false, true).h(24.0).px(8.0).on_press(move |s: &mut RegieApp| s.accept_fix(&accept_id)),
        );
    }
    let reply_id = fix.id.clone();
    let mut reply_btn = btn(format!("fix-reply-{}", fix.id), "Reageer", false, false, free).h(24.0).px(8.0);
    if free {
        reply_btn = reply_btn.on_press(move |s: &mut RegieApp, tx: &mut Tx| s.reply_to_fix(&reply_id, tx));
    }
    actions = actions.child(reply_btn);
    if !stamp_parts.is_empty() {
        actions = actions.child(el().grow(1.0)).child(text(stamp_parts.join(" · ")).font(TextStyle::new(10.5, 500.0)).color(TEXT_DIM));
    }

    col()
        .key(format!("fix-{}", fix.id))
        .w_full()
        .px(8.0)
        .py(7.0)
        .gap(6.0)
        .radius(5.0)
        .fill(if selected { rgb(0x20, 0x38, 0x36) } else { BG_INPUT })
        .border(1.0, if selected { BORDER_ACTIVE } else { BORDER_SUBTLE })
        .child(top)
        .child(actions)
}
