//! GPU-rendered Rune UI for the Heaven Engine Regie director workspace.

use rune::{Color, Cursor, Cx, El, LineCap, PointerButton, ScrollSpec, Shape, SurfaceFit, TextStyle, Tx, canvas, col, el, row, text, text_input};

use crate::{
    app::{BACKDROPS, FeedbackView, FixesScope, MocapView, OpenMenu, PLAYBACK_RATES, RegieApp, SidebarTab, StudioView, fit_16_9},
    fixes::{FixEntry, FixSource, FixStatus},
    mocap::{
        phone::Link,
        web::{Address, Seen},
    },
    model::{Adjustment, Preview, span, timecode},
};

const BG_MAIN: Color = rgb(0x14, 0x17, 0x1c);
const BG_MONITOR: Color = rgb(0x09, 0x0b, 0x0e);
const BG_BAR: Color = rgb(0x1b, 0x1f, 0x26);
const BG_TRACKS: Color = rgb(0x17, 0x1b, 0x21);
const BG_CTRL: Color = rgb(0x25, 0x2b, 0x34);
const BG_CTRL_HOVER: Color = rgb(0x30, 0x38, 0x44);
const BG_ACTIVE: Color = rgb(0x2a, 0x48, 0x48);
const BG_INPUT: Color = rgb(0x15, 0x19, 0x1f);
const BORDER: Color = rgb(0x39, 0x41, 0x4d);
const BORDER_SUBTLE: Color = rgb(0x30, 0x37, 0x41);
const BORDER_ACTIVE: Color = rgb(0x42, 0x70, 0x6a);
const TEXT: Color = rgb(0xe7, 0xec, 0xf2);
const TEXT_DIM: Color = rgb(0xa7, 0xb0, 0xbe);
const TEXT_DARK: Color = rgb(0x11, 0x27, 0x25);
const MINT: Color = rgb(0x80, 0xe3, 0xce);
const MINT_HOVER: Color = rgb(0xa1, 0xf2, 0xe3);
const MINT_TEXT: Color = rgb(0x98, 0xef, 0xdf);
const GOLD: Color = rgb(0xff, 0xbc, 0x70);
const PURPLE: Color = rgb(0xc4, 0xab, 0xff);
const RED: Color = rgb(0xff, 0x6b, 0x5e);
const KEY_BG: Color = rgb(0x29, 0x33, 0x3c);

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

fn body_style() -> TextStyle {
    TextStyle::new(13.0, 400.0)
}

fn dim_style() -> TextStyle {
    TextStyle::new(12.0, 500.0)
}

fn heading_style() -> TextStyle {
    TextStyle::new(13.0, 600.0)
}

fn brand_style() -> TextStyle {
    TextStyle::new(18.0, 700.0)
}

fn time_style() -> TextStyle {
    TextStyle::new(15.0, 700.0).mono()
}

fn key_style() -> TextStyle {
    TextStyle::new(11.0, 700.0).mono()
}

fn btn(key: impl Into<String>, label: impl Into<String>, active: bool, primary: bool, enabled: bool) -> El {
    let (bg, hover_bg, border_c, fg) = if !enabled {
        (rgb(0x27, 0x2d, 0x34), rgb(0x27, 0x2d, 0x34), rgb(0x35, 0x3c, 0x47), rgb(0x8d, 0x98, 0xa3))
    } else if primary {
        (MINT, MINT_HOVER, MINT, TEXT_DARK)
    } else if active {
        (BG_ACTIVE, rgb(0x32, 0x56, 0x56), BORDER_ACTIVE, MINT_TEXT)
    } else {
        (BG_CTRL, BG_CTRL_HOVER, BORDER, TEXT)
    };
    let style = TextStyle::new(13.0, if primary { 650.0 } else { 550.0 });
    let mut b = el().key(key.into()).h(30.0).px(10.0).center().radius(6.0).fill(bg).border(1.0, border_c).child(text(label.into()).font(style).color(fg));
    if enabled {
        b = b.hover(hover_bg).cursor(Cursor::Pointer);
    }
    b
}

fn key_chip(label: &'static str) -> El {
    el().px(6.0).py(3.0).radius(4.0).fill(KEY_BG).child(text(label).font(key_style()).color(rgb(0xa4, 0xef, 0xdf)))
}

pub fn view(s: &RegieApp, cx: &mut Cx<RegieApp>) -> El {
    cx.keyboard_focus_only();

    let mut root = col()
        .key("regie-root")
        .w_full()
        .h_full()
        .fill(BG_MAIN)
        .on_key_up(|s: &mut RegieApp, ev, _| s.on_key_up(ev))
        .child(header_bar(s))
        .child(row().key("center").w_full().grow(1.0).min_h(0.0).child(monitor_column(s, cx)).child(sidebar(s)))
        .child(tracks_bar(s, cx));

    if let Some(menu) = s.open_menu {
        root = root.child(menu_overlay(s, menu));
    }
    root
}

fn header_bar(s: &RegieApp) -> El {
    let free = !s.mocap.is_busy();
    let has_prev = free && s.scene_index > 0;
    let has_next = free && s.scene_index + 1 < s.scenes.len();
    let has_entries = !s.entries().is_empty();

    let mut prev = btn("prev-scene", "<", false, false, has_prev).w(32.0).px(0.0);
    if has_prev {
        let target = s.scene_index - 1;
        prev = prev.on_press(move |s: &mut RegieApp| s.open_scene(target));
    }
    let mut next = btn("next-scene", ">", false, false, has_next).w(32.0).px(0.0);
    if has_next {
        let target = s.scene_index + 1;
        next = next.on_press(move |s: &mut RegieApp| s.open_scene(target));
    }

    let mut scene_btn = btn("scene-picker", format!("{}  ▾", s.scene_name()), s.open_menu == Some(OpenMenu::Scene), false, free).min_w(156.0);
    let mut reload_btn = btn("reload-scene", "↻", false, false, free).w(32.0).px(0.0);
    let mut quality_btn = btn("quality-picker", format!("{}  ▾", s.quality.label()), s.open_menu == Some(OpenMenu::Quality), false, free).min_w(136.0);
    if free {
        scene_btn = scene_btn.on_press(|s: &mut RegieApp| {
            s.open_menu = if s.open_menu == Some(OpenMenu::Scene) { None } else { Some(OpenMenu::Scene) };
        });
        reload_btn = reload_btn.on_press(|s: &mut RegieApp| s.reload_current_scene());
        quality_btn = quality_btn.on_press(|s: &mut RegieApp| {
            s.open_menu = if s.open_menu == Some(OpenMenu::Quality) { None } else { Some(OpenMenu::Quality) };
        });
    }

    let mut copy_all = btn("copy-all", "Kopieer alles", false, true, has_entries);
    if has_entries {
        copy_all = copy_all.on_press(|s: &mut RegieApp, tx: &mut Tx| s.copy_feedback(tx));
    }

    let open_fixes = s.open_fix_count();
    let mut bar = row()
        .key("header")
        .w_full()
        .h(52.0)
        .px(16.0)
        .gap(8.0)
        .items_center()
        .fill(BG_BAR)
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER_SUBTLE)
        .child(text("Regie").font(brand_style()).color(MINT))
        .child(el().w(6.0))
        .child(prev)
        .child(scene_btn)
        .child(next)
        .child(reload_btn)
        .child(el().w(6.0))
        .child(text("Kwaliteit").font(dim_style()).color(TEXT_DIM))
        .child(quality_btn)
        .child(el().grow(1.0));
    if open_fixes > 0 {
        let label = if open_fixes == 1 { "1 fix".to_string() } else { format!("{open_fixes} fixes") };
        let active = s.tab == SidebarTab::Feedback && s.feedback_view == FeedbackView::Fixes;
        let mut fixes_pill = btn("header-fixes", label, active, false, free);
        if free {
            fixes_pill = fixes_pill.on_press(|s: &mut RegieApp| s.open_fixes_view());
        }
        bar = bar.child(fixes_pill);
    }
    bar.child(text(s.status.clone()).key("status").font(dim_style()).color(TEXT_DIM)).child(copy_all)
}

fn monitor_column(s: &RegieApp, cx: &mut Cx<RegieApp>) -> El {
    let mon_size = cx.layout_size("monitor").unwrap_or([900.0, 520.0]);
    let has_proposal = !s.active_camera().is_empty();

    let mut viewport = el()
        .key("monitor")
        .w_full()
        .grow(1.0)
        .fill(BG_MONITOR)
        .cursor(if s.tab == SidebarTab::Camera { Cursor::Grab } else { Cursor::Crosshair })
        .pointer_buttons([PointerButton::Secondary, PointerButton::Middle])
        .on_drag(|s: &mut RegieApp, drag, tx| s.handle_monitor_drag(drag, tx))
        .on_wheel(|s: &mut RegieApp, ev, tx| s.handle_monitor_wheel(ev, tx));

    let films = s.tab == SidebarTab::Mocap && s.mocap_view == MocapView::Camera;
    if s.view.is_some() && !films {
        viewport = viewport.child(el().key("monitor-surface").w_full().h_full().native_surface(&s.surface, SurfaceFit::Fit));
    }

    // GPU-composited hatched area box overlay: 0 CPU image rescaling!
    if let Some(area) = s.active_area.filter(|_| s.tab != SidebarTab::Mocap)
        && let Some((rx, ry, rw, rh)) = fit_16_9(mon_size[0], mon_size[1])
    {
        let shape = draw_hatch_box(rx + area[0] * rw, ry + area[1] * rh, area[2] * rw, area[3] * rh, GOLD);
        viewport = viewport.child(canvas(shape).key("monitor-hatch").absolute(0.0, 0.0).w(mon_size[0]).h(mon_size[1]));
    }

    if has_proposal
        && !films
        && let Some((rx, ry, _, _)) = fit_16_9(mon_size[0], mon_size[1])
    {
        viewport = viewport.child(
            el().key("camera-badge")
                .absolute(rx + 14.0, ry + 14.0)
                .px(10.0)
                .h(26.0)
                .center()
                .radius(5.0)
                .fill(rgba(16, 16, 24, 0.85))
                .border(1.0, rgba(196, 171, 255, 0.35))
                .child(text("Cameravoorstel").font(dim_style()).color(PURPLE)),
        );
    }

    if s.tab == SidebarTab::Mocap {
        viewport = mocap_monitor(s, viewport, mon_size);
    }

    if !s.loading_message.is_empty() && !films {
        viewport = viewport.child(
            el().key("monitor-msg")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .center()
                .px(40.0)
                .child(text(s.loading_message.clone()).font(body_style()).color(TEXT_DIM).wrap()),
        );
    }

    col().key("screen-col").grow(1.0).h_full().child(viewport).child(transport_bar(s))
}

fn transport_bar(s: &RegieApp) -> El {
    let ready = s.is_free();
    let fps = s.plan.as_ref().map_or(30, |p| p.fps);
    let total_frames = s.plan.as_ref().map_or(0, |p| p.frames);
    let last = total_frames.saturating_sub(1);

    let mut prev = btn("step-prev", "⏮", false, false, ready).w(34.0).px(0.0);
    if ready {
        prev = prev.on_press(|s: &mut RegieApp| s.seek(s.frame.saturating_sub(1), true));
    }
    let mut play = btn("play-toggle", if s.playing { "⏸" } else { "▶" }, false, true, ready).w(40.0).px(0.0);
    if ready {
        play = play.on_press(|s: &mut RegieApp, tx: &mut Tx| s.toggle_play(tx));
    }
    let mut next = btn("step-next", "⏭", false, false, ready).w(34.0).px(0.0);
    if ready {
        next = next.on_press(move |s: &mut RegieApp| s.seek((s.frame + 1).min(last), true));
    }
    let mut loop_btn = btn("loop-btn", "↻ Lus", s.looping, false, ready);
    if ready {
        loop_btn = loop_btn.on_press(|s: &mut RegieApp| s.looping = !s.looping);
    }
    let mut mute_btn = btn("mute-btn", if s.muted { "Stil" } else { "Geluid" }, s.muted, false, ready && s.audio_available);
    if ready && s.audio_available {
        mute_btn = mute_btn.on_press(|s: &mut RegieApp| s.toggle_mute());
    }
    let mut rate_btn = btn("rate-picker", format!("{}×  ▾", s.playback_rate()), s.open_menu == Some(OpenMenu::Rate), false, ready).min_w(68.0);
    if ready {
        rate_btn = rate_btn.on_press(|s: &mut RegieApp| {
            s.open_menu = if s.open_menu == Some(OpenMenu::Rate) { None } else { Some(OpenMenu::Rate) };
        });
    }

    row()
        .key("transport")
        .w_full()
        .h(50.0)
        .px(14.0)
        .gap(9.0)
        .items_center()
        .fill(BG_BAR)
        .border_sides([1.0, 0.0, 0.0, 0.0], BORDER_SUBTLE)
        .child(prev)
        .child(play)
        .child(next)
        .child(text(timecode(s.frame, fps)).key("clock").font(time_style()).color(MINT))
        .child(text(format!("/  {}", timecode(total_frames, fps))).font(dim_style()).color(TEXT_DIM))
        .child(el().grow(1.0))
        .child(loop_btn)
        .child(mute_btn)
        .child(rate_btn)
}

fn sidebar(s: &RegieApp) -> El {
    let ready = s.is_free();
    let fb_tab =
        btn("tab-feedback", "Feedback", s.tab == SidebarTab::Feedback, false, true).grow(1.0).on_press(|s: &mut RegieApp| s.set_tab(SidebarTab::Feedback));
    let mut cam_tab = btn("tab-camera", "Camera", s.tab == SidebarTab::Camera, false, ready).grow(1.0);
    if ready {
        cam_tab = cam_tab.on_press(|s: &mut RegieApp| s.set_tab(SidebarTab::Camera));
    }

    let mocap_tab = btn("tab-mocap", "Mocap", s.tab == SidebarTab::Mocap, false, true).grow(1.0).on_press(|s: &mut RegieApp| s.set_tab(SidebarTab::Mocap));

    let body = match s.tab {
        SidebarTab::Mocap => mocap_panel(s),
        SidebarTab::Feedback => feedback_panel(s),
        SidebarTab::Camera => camera_panel(s),
    };

    col()
        .key("sidebar")
        .w(340.0)
        .h_full()
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .fill(BG_BAR)
        .border_sides([0.0, 0.0, 0.0, 1.0], BORDER_SUBTLE)
        .child(row().w_full().gap(6.0).child(fb_tab).child(cam_tab).child(mocap_tab))
        .child(body)
}

fn feedback_panel(s: &RegieApp) -> El {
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

fn camera_panel(s: &RegieApp) -> El {
    let ready = s.is_ready();
    let speed_str = format!("{} m/s", s.speed_mps()).replace('.', ",");
    let speed_ratio = ((s.speed_exp + 2) as f32 / 6.0).clamp(0.0, 1.0);
    let speed_slider = el()
        .key("speed-slider")
        .grow(1.0)
        .h(20.0)
        .center()
        .cursor(Cursor::Pointer)
        .on_drag(|s: &mut RegieApp, drag, _| {
            let ratio = (drag.x / drag.w.max(1.0)).clamp(0.0, 1.0);
            s.speed_exp = (ratio * 6.0).round() as i32 - 2;
        })
        .child(el().w_full().h(4.0).radius(2.0).fill(BORDER).child(el().w(speed_ratio * 150.0).h(4.0).radius(2.0).fill(MINT)));

    let cam = s.camera().rounded();
    let follows = |value: f32, label: String| if value == 0.0 { "Volg shot".into() } else { label };
    let mut lens_btn = btn("lens-auto", "Lens volgt shot", cam.fov == 0.0 && cam.focus == 0.0 && cam.fstop == 0.0, false, ready).grow(1.0);
    if ready {
        lens_btn = lens_btn.on_press(|s: &mut RegieApp| s.lens_follows_shot());
    }
    let shot = s.current_cut_index().map_or(1, |it| it + 1);
    let mut along_btn = btn("cam-along", "Beweegt mee", cam.still.is_none(), false, ready).grow(1.0);
    let mut still_btn = btn("cam-still", "Staat stil", cam.still.is_some(), false, ready).grow(1.0);
    if ready {
        along_btn = along_btn.on_press(|s: &mut RegieApp| s.set_still(false));
        still_btn = still_btn.on_press(|s: &mut RegieApp| s.set_still(true));
    }

    let mut orig_btn = btn("cam-orig", "Origineel (O)", s.show_original, false, ready).grow(1.0);
    if ready {
        orig_btn = orig_btn.on_press(|s: &mut RegieApp| s.toggle_original());
    }
    let mut reset_btn = btn("cam-reset", "Herstel (R)", false, false, ready).grow(1.0);
    if ready {
        reset_btn = reset_btn.on_press(|s: &mut RegieApp| s.reset_camera());
    }
    let mut cap_btn = btn("cam-capture", "Standpunt vastleggen (M)", false, false, ready).w_full();
    if ready {
        cap_btn = cap_btn.on_press(|s: &mut RegieApp, tx: &mut Tx| s.add_note(s.frame, s.frame, None, tx));
    }

    let fields = col()
        .key("camera-fields")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(5.5)
        .scroll(ScrollSpec::default())
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .child(key_chip("W A S D"))
                .child(text("Bewegen").font(dim_style()).color(TEXT_DIM))
                .child(el().grow(1.0))
                .child(key_chip("Q E"))
                .child(text("Hoogte").font(dim_style()).color(TEXT_DIM)),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .child(key_chip("Shift"))
                .child(text("Sneller").font(dim_style()).color(TEXT_DIM))
                .child(el().grow(1.0))
                .child(key_chip("Ctrl"))
                .child(text("Precies").font(dim_style()).color(TEXT_DIM)),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(text("Snelheid").font(dim_style()).color(TEXT_DIM))
                .child(speed_slider)
                .child(text(speed_str).font(heading_style()).color(TEXT)),
        )
        .child(
            text("Klik om scherp te stellen, sleep om te kijken. Middelste knop schuift, scrol rijdt, Ctrl + scrol zoomt.")
                .font(dim_style())
                .color(TEXT_DIM)
                .wrap(),
        )
        .child(text(format!("Geldt alleen voor shot {shot}")).key("camera-shot").font(heading_style()).color(PURPLE))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(stepper(
                    ready,
                    "focus",
                    "Scherp op",
                    follows(cam.focus, format!("{:.2} m", cam.focus)),
                    Adjustment { focus: -1.0, ..Default::default() },
                    Adjustment { focus: 1.0, ..Default::default() },
                ))
                .child(stepper(
                    ready,
                    "fstop",
                    "Diafragma",
                    follows(cam.fstop, format!("f/{:.1}", cam.fstop)),
                    Adjustment { fstop: -1.0, ..Default::default() },
                    Adjustment { fstop: 1.0, ..Default::default() },
                )),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_end()
                .child(stepper(
                    ready,
                    "fov",
                    "Beeldhoek",
                    follows(cam.fov, format!("{:.0}°", cam.fov)),
                    Adjustment { fov: -2.0, ..Default::default() },
                    Adjustment { fov: 2.0, ..Default::default() },
                ))
                .child(lens_btn),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(stepper(
                    ready,
                    "right",
                    "Rechts",
                    format!("{:.3} m", cam.right),
                    Adjustment { right: -0.05, ..Default::default() },
                    Adjustment { right: 0.05, ..Default::default() },
                ))
                .child(stepper(
                    ready,
                    "pan",
                    "Draai rechts",
                    format!("{:.1}°", cam.pan),
                    Adjustment { pan: -1.0, ..Default::default() },
                    Adjustment { pan: 1.0, ..Default::default() },
                )),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(stepper(
                    ready,
                    "forward",
                    "Vooruit",
                    format!("{:.3} m", cam.forward),
                    Adjustment { forward: -0.05, ..Default::default() },
                    Adjustment { forward: 0.05, ..Default::default() },
                ))
                .child(stepper(
                    ready,
                    "tilt",
                    "Kantel op",
                    format!("{:.1}°", cam.tilt),
                    Adjustment { tilt: -1.0, ..Default::default() },
                    Adjustment { tilt: 1.0, ..Default::default() },
                )),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(stepper(
                    ready,
                    "up",
                    "Omhoog",
                    format!("{:.3} m", cam.up),
                    Adjustment { up: -0.05, ..Default::default() },
                    Adjustment { up: 0.05, ..Default::default() },
                ))
                .child(stepper(
                    ready,
                    "roll",
                    "Rol",
                    format!("{:.1}°", cam.roll),
                    Adjustment { roll: -1.0, ..Default::default() },
                    Adjustment { roll: 1.0, ..Default::default() },
                )),
        )
        .child(row().w_full().gap(6.0).child(along_btn).child(still_btn));

    // What one always needs stays in sight in a low window, and the rest scrolls.
    col()
        .key("camera-panel")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(fields)
        .child(row().w_full().gap(6.0).child(orig_btn).child(reset_btn))
        .child(cap_btn)
}

/// What somebody who performs has to see: himself, the character, the count and that it records.
fn mocap_monitor(s: &RegieApp, mut viewport: El, size: [f32; 2]) -> El {
    let camera = s.mocap.web().and_then(|web| Some((web, web.size()?)));
    let films = s.mocap_view == MocapView::Camera;
    let looks = |key: &'static str, name: &'static str, to: MocapView| {
        btn(key, name, s.mocap_view == to, false, true).on_press(move |s: &mut RegieApp| {
            s.mocap_view = to;
            s.show_studio();
        })
    };
    if let Some((web, own)) = camera {
        let share = own[0].max(1) as f32 / own[1].max(1) as f32;
        let place = if films {
            let wide = size[0].min(size[1] * share);
            [(size[0] - wide) / 2.0, (size[1] - wide / share) / 2.0, wide, wide / share]
        } else {
            let wide = (size[0] * 0.24).min(size[1] * 0.4 * share);
            [size[0] - wide - 14.0, size[1] - wide / share - 14.0, wide, wide / share]
        };
        viewport = viewport.child(
            el().key("camera-surface")
                .absolute(place[0], place[1])
                .w(place[2])
                .h(place[3])
                .radius(if films { 0.0 } else { 6.0 })
                .native_surface(web.surface(), SurfaceFit::Fit),
        );
        if let Some(seen) = web.pose() {
            viewport = viewport.child(canvas(draw_body(&seen, place[2], place[3])).key("camera-body").absolute(place[0], place[1]).w(place[2]).h(place[3]));
        }
    } else if films {
        let text_ = "Nog geen camera. Kopieer rechts het adres en open het in de browser van je laptop.";
        viewport = viewport
            .child(el().key("camera-none").absolute(0.0, 0.0).w_full().h_full().center().px(40.0).child(text(text_).font(body_style()).color(TEXT_DIM).wrap()));
    }
    viewport = viewport.child(
        row()
            .key("mocap-view")
            .absolute(14.0, 14.0)
            .gap(6.0)
            .child(looks("view-studio", "Studio", MocapView::Studio))
            .child(looks("view-scene", "Scène", MocapView::Scene))
            .child(looks("view-camera", "Camera", MocapView::Camera)),
    );
    if s.studio_now().is_some() {
        let mut swatches = row().key("studio-colors").absolute(14.0, size[1] - 46.0).gap(6.0).items_center();
        for (index, (name, [r, g, b])) in BACKDROPS.into_iter().enumerate() {
            swatches = swatches.child(
                btn(format!("studio-{index}"), name, s.studio.color == index, false, true)
                    .gap(6.0)
                    .child(el().w(10.0).h(10.0).radius(5.0).fill(rgb(r, g, b)).border(1.0, BORDER))
                    .on_press(move |s: &mut RegieApp| {
                        s.studio.color = index;
                        s.show_studio();
                    }),
            );
        }
        let front = btn("studio-front", "Voorkant", false, false, true).on_press(|s: &mut RegieApp| {
            s.studio = StudioView { color: s.studio.color, ..StudioView::default() };
            s.show_studio();
        });
        viewport = viewport.child(swatches.child(front));
    }
    if let Some(count) = s.mocap.counts() {
        viewport = viewport.child(
            col()
                .key("mocap-count")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .center()
                .gap(8.0)
                .fill(rgba(9, 11, 14, 0.55))
                .child(text(count.to_string()).font(TextStyle::new(120.0, 700.0)).color(Color::WHITE))
                .child(text("Kijk recht vooruit").font(TextStyle::new(18.0, 600.0)).color(TEXT)),
        );
    }
    if let Some(seconds) = s.mocap.rolling() {
        viewport = viewport.child(el().key("mocap-edge").absolute(0.0, 0.0).w_full().h_full().border(3.0, RED)).child(
            row()
                .key("mocap-rolls")
                .absolute(size[0] - 118.0, 14.0)
                .w(104.0)
                .h(30.0)
                .center()
                .gap(7.0)
                .radius(6.0)
                .fill(rgba(16, 16, 24, 0.85))
                .child(el().w(9.0).h(9.0).radius(4.5).fill(RED))
                .child(text(format!("{:02}:{:04.1}", (seconds / 60.0) as u32, seconds % 60.0)).font(TextStyle::new(14.0, 700.0).mono()).color(TEXT)),
        );
    }
    viewport
}

/// Which points of a body hang together.
const BONES: [[usize; 2]; 18] = [
    [11, 12],
    [11, 13],
    [13, 15],
    [12, 14],
    [14, 16],
    [15, 19],
    [16, 20],
    [11, 23],
    [12, 24],
    [23, 24],
    [23, 25],
    [25, 27],
    [24, 26],
    [26, 28],
    [27, 31],
    [28, 32],
    [27, 29],
    [28, 30],
];

fn draw_body(seen: &Seen, w: f32, h: f32) -> Shape {
    let mut shape = Shape::new();
    let wide = (w / 180.0).clamp(1.5, 5.0);
    for [from, to] in BONES {
        let (Some(a), Some(b)) = (seen.image.get(from), seen.image.get(to)) else { continue };
        if a[2].min(b[2]) > 0.5 {
            shape = shape.line([a[0] * w, a[1] * h], [b[0] * w, b[1] * h], wide, LineCap::Round, MINT);
        }
    }
    for hand in seen.hands.iter().flatten() {
        // Four parts for each finger, the first of them from the wrist.
        for point in 1..hand.image.len() {
            let (a, b) = (hand.image[if point % 4 == 1 { 0 } else { point - 1 }], hand.image[point]);
            shape = shape.line([a[0] * w, a[1] * h], [b[0] * w, b[1] * h], wide * 0.6, LineCap::Round, MINT);
        }
    }
    shape
}

/// A plain face that does what the phone sees, so that one knows at once whether it works. It is a mirror.
fn draw_face(face: Option<(&[String], &[f32], [f32; 3])>, w: f32, h: f32) -> Shape {
    let color = if face.is_some() { MINT } else { BORDER };
    let of = |metahuman: &str, arkit: &str| {
        let find = |(names, values, _): (&[String], &[f32], _)| {
            let index = names.iter().position(|it| it.strip_prefix("CTRL_expressions_") == Some(metahuman) || it == arkit)?;
            values.get(index).copied()
        };
        face.and_then(find).unwrap_or(0.0)
    };
    let head = face.map_or([0.0; 3], |it| it.2);
    let (r, middle) = (h * 0.44, [w / 2.0, h / 2.0]);
    let slides = [-head[0].clamp(-0.8, 0.8) * r * 0.55, -head[1].clamp(-0.8, 0.8) * r * 0.55];
    let (sin, cos) = (-head[2].clamp(-0.8, 0.8)).sin_cos();
    // From shares of the head to the canvas. What is on the face slides over it when the head turns.
    let at = |x: f32, y: f32, slides_: bool| {
        let (x, y) = (x * r + if slides_ { slides[0] } else { 0.0 }, y * r + if slides_ { slides[1] } else { 0.0 });
        [middle[0] + x * cos - y * sin, middle[1] + x * sin + y * cos]
    };
    let ring = |x: f32, y: f32, rx: f32, ry: f32, slides: bool| -> Vec<[f32; 2]> {
        (0..=32)
            .map(|it| {
                let (sin, cos) = (it as f32 / 32.0 * std::f32::consts::TAU).sin_cos();
                at(x + rx * cos, y + ry * sin, slides)
            })
            .collect()
    };
    let mut shape = Shape::new().stroke(ring(0.0, 0.0, 0.8, 1.0, false), 2.0, color);
    for (side, x, (l, name)) in [(0, -0.34, ("L", "Left")), (1, 0.34, ("R", "Right"))] {
        let own = |metahuman: &str, arkit: &str| of(&format!("{metahuman}{l}"), &format!("{arkit}{name}"));
        let open = (1.0 - own("eyeBlink", "EyeBlink") + 0.4 * own("eyeWiden", "EyeWide")).clamp(0.06, 1.4);
        shape = shape.stroke(ring(x, -0.12, 0.17, 0.1 * open, true), 2.0, color);
        if open > 0.3 {
            // Its left is on the left of a mirror.
            let (inside, outside) = (own("", "EyeLookIn"), own("", "EyeLookOut"));
            let (left, right) = (of(&format!("eyeLookLeft{l}"), ""), of(&format!("eyeLookRight{l}"), ""));
            let aside = if side == 0 { inside - outside } else { outside - inside } + right - left;
            let up = own("eyeLookUp", "EyeLookUp") - own("eyeLookDown", "EyeLookDown");
            // Somebody rarely looks further than a third of the way, and that has to show in a face this small.
            let (aside, up) = ((aside * 0.3).clamp(-0.12, 0.12), (up * 0.16).clamp(-0.06, 0.06) * open.min(1.0));
            shape = shape.fill(ring(x + aside, -0.12 - up, 0.055, 0.055, true), color);
        }
        let inner = of(&format!("browRaiseIn{l}"), "BrowInnerUp") - own("browDown", "BrowDown");
        let outer = own("browRaiseOuter", "BrowOuterUp") - 0.6 * own("browDown", "BrowDown");
        let sign = x.signum();
        shape = shape.line(at(x - sign * 0.17, -0.36 - inner * 0.13, true), at(x + sign * 0.17, -0.36 - outer * 0.13, true), 3.0, LineCap::Round, color);
    }
    let open = of("jawOpen", "JawOpen");
    let tight = 0.5 * (of("mouthFunnelUL", "MouthFunnel") + of("mouthLipsPurseUL", "MouthPucker")).min(1.0);
    let corner = |smile: [&str; 2], frown: [&str; 2]| of(smile[0], smile[1]) - of(frown[0], frown[1]);
    let left = corner(["mouthCornerPullL", "MouthSmileLeft"], ["mouthCornerDepressL", "MouthFrownLeft"]);
    let right = corner(["mouthCornerPullR", "MouthSmileRight"], ["mouthCornerDepressR", "MouthFrownRight"]);
    let half = 0.3 * (1.0 - tight);
    // Through the corners, and as far down as the jaw is open.
    let lip = |down: f32| -> Vec<[f32; 2]> {
        (0..=16)
            .map(|it| {
                let x = it as f32 / 8.0 - 1.0;
                let corner = if x < 0.0 { left } else { right };
                let bend = 1.0 - x * x;
                at(x * half, 0.46 - corner * 0.16 * x * x + bend * down, true)
            })
            .collect()
    };
    let mut mouth = lip(-0.02 - 0.04 * open);
    mouth.extend(lip(0.02 + 0.42 * open).into_iter().rev());
    mouth.push(mouth[0]);
    shape.stroke(mouth, 2.5, color)
}

/// A light, a name and how it goes.
fn source(on: bool, tries: bool, name: &'static str, says: String) -> El {
    let light = if on {
        MINT
    } else if tries {
        GOLD
    } else {
        BORDER
    };
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(el().w(9.0).h(9.0).radius(4.5).fill(light))
        .child(text(name).font(heading_style()).color(TEXT))
        .child(el().grow(1.0))
        .child(text(says).font(dim_style()).color(TEXT_DIM))
}

fn field(edit: &rune::TextEdit, key: &'static str, hint: &'static str) -> El {
    text_input(edit, body_style())
        .key(key)
        .padding(7.0)
        .radius(6.0)
        .fill(BG_INPUT)
        .border(1.0, if edit.focused { MINT } else { BORDER_SUBTLE })
        .color(TEXT)
        .placeholder(hint, TEXT_DIM)
}

fn mocap_panel(s: &RegieApp) -> El {
    let busy = s.mocap.is_busy();
    let (status, sample) = (s.mocap.status(), s.mocap.face());

    // The phone.
    let has_face = sample.is_some();
    let has_body = s.mocap.body().is_some();
    let says = match (&status.link, has_face) {
        (_, true) => {
            let battery = status.battery.map_or_else(String::new, |it| format!("  ·  {:.0}%", it * 100.0));
            format!("{} beelden/s{battery}", s.mocap.rate())
        }
        (Link::On, false) => "Geen gezicht in beeld".into(),
        (Link::Seeks, _) => "Zoeken…".into(),
        (Link::Fails(_), _) => "Niet verbonden".into(),
        (Link::Off, _) => "Vul het adres in".into(),
    };
    let calibrate = || {
        btn("mocap-calibrate", "Kalibreer", false, false, (has_face || has_body) && !busy).on_press(|s: &mut RegieApp| {
            // All of a recording counts from one rest.
            if !s.mocap.is_busy() && s.mocap.calibrate() {
                s.status = "Gekalibreerd op hoe je nu staat en kijkt".into();
            }
        })
    };
    let mut phone = col().key("mocap-phone").w_full().gap(6.0).child(source(has_face, s.mocap.address.is_some(), "iPhone", says));
    if status.hot {
        phone = phone.child(text("De iPhone is te warm en slaat beelden over. Laat hem even afkoelen.").font(dim_style()).color(GOLD).wrap());
    }
    if status.link == Link::On || has_face {
        let own = sample.as_ref().map(|it| (it.face.names.clone(), s.mocap.off(&it.face)));
        let turned = own.as_ref().map(|(names, (values, head))| (&names[..], &values[..], *head));
        phone = phone.child(
            row().w_full().items_center().gap(12.0).child(canvas(draw_face(turned, 88.0, 88.0)).key("mocap-face").w(88.0).h(88.0)).child(
                col()
                    .grow(1.0)
                    .gap(6.0)
                    .child(text("Sta en kijk recht vooruit, met een ontspannen gezicht:").font(dim_style()).color(TEXT_DIM).wrap())
                    .child(calibrate()),
            ),
        );
    } else {
        if let Link::Fails(why) = &status.link {
            phone = phone.child(text(why.clone()).font(dim_style()).color(GOLD).wrap());
        }
        phone = phone.child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    field(&s.phone_editor, "phone-editor", "Adres van de iPhone")
                        .grow(1.0)
                        .h(32.0)
                        .single_line()
                        .on_edit(|s: &mut RegieApp| &mut s.phone_editor),
                )
                .child(btn("mocap-connect", "Verbind", false, false, !busy).on_press(|s: &mut RegieApp| s.connect_phone())),
        );
    }

    // The camera.
    let size = s.mocap.web().and_then(|it| it.size());
    let mut camera = col().key("mocap-camera").w_full().gap(6.0).child(source(
        size.is_some(),
        false,
        "Laptopcamera",
        size.map_or_else(
            || "Niet verbonden".into(),
            |_| if s.mocap.web().is_some_and(|it| it.pose().is_some()) { "Lichaam in beeld".into() } else { "Verbonden".into() },
        ),
    ));
    if size.is_none() {
        let address = s.mocap.web().map(|it| it.address()).unwrap_or_default();
        let (says, color) = match (&s.mocap.no_camera, &address) {
            (Some(why), _) => (format!("Geen camerapagina: {why}"), GOLD),
            (_, Address::Here(_, why)) if !why.is_empty() => (format!("Werkt nu alleen op deze computer. {why}"), GOLD),
            (_, Address::Seeks) => ("Het adres wordt klaargezet…".into(), TEXT_DIM),
            _ => ("Open dit adres op je laptop en zet de camera aan. Het blijft hetzelfde, dus een bladwijzer werkt.".into(), TEXT_DIM),
        };
        camera = camera.child(text(says).font(dim_style()).color(color).wrap());
        let there = address.url().is_some();
        let mut copy = btn("mocap-address", "Kopieer adres voor je laptop", false, false, there).w_full();
        if there {
            copy = copy.on_press(|s: &mut RegieApp, tx: &mut Tx| s.copy_address(tx));
        }
        camera = camera.child(copy);
    }

    if has_body && status.link != Link::On && !has_face {
        camera = camera.child(calibrate().w_full());
    }

    // What is recorded, and for whom.
    let has_people = s.plan.as_ref().is_some_and(|it| !it.people.is_empty());
    let mut who =
        btn("mocap-who", format!("{}  ▾", s.performer.as_deref().unwrap_or("Kies")), s.open_menu == Some(OpenMenu::Performer), false, has_people && !busy)
            .grow(1.0);
    if has_people && !busy {
        who = who.on_press(|s: &mut RegieApp| s.open_menu = if s.open_menu == Some(OpenMenu::Performer) { None } else { Some(OpenMenu::Performer) });
    }
    // One toggle for each part of her that follows whoever performs.
    let part = |key: &'static str, name: &'static str, on: bool, of: fn(&mut RegieApp) -> &mut bool| {
        btn(key, name, on, false, true).grow(1.0).on_press(move |s: &mut RegieApp| {
            let on = of(s);
            *on = !*on;
            if !*on && s.is_ready() && !s.playing {
                s.send_draw(s.frame, true);
            }
        })
    };
    let live = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .child(text("Live").font(dim_style()).color(TEXT_DIM))
        .child(part("mocap-live", "Gezicht", s.live, |s| &mut s.live))
        .child(part("mocap-body", "Lichaam", s.live_body, |s| &mut s.live_body))
        .child(part("mocap-steps", "Lopen", s.live_steps, |s| &mut s.live_steps));
    let mut along = btn("mocap-along", "Scène speelt mee", s.along, false, !busy).grow(1.0);
    let mut films = btn("mocap-films", "Ook op iPhone", s.mocap.phone_films, false, !busy).grow(1.0);
    if !busy {
        along = along.on_press(|s: &mut RegieApp| s.along = !s.along);
        films = films.on_press(|s: &mut RegieApp| s.mocap.phone_films = !s.mocap.phone_films);
    }
    let can = busy || s.mocap.can_record();
    let mut record = btn("mocap-record", if busy { "Stop opname (R)" } else { "Neem op (R)" }, false, !busy, can).w_full().h(38.0);
    if busy {
        record = record.fill(RED).border(1.0, RED).hover(rgb(0xff, 0x86, 0x7b));
    }
    if can {
        record = record.on_press(|s: &mut RegieApp| s.toggle_record());
    }

    let mut heading = row().w_full().items_center().child(text(format!("Opnames   {}", s.takes.len())).font(heading_style()).color(TEXT)).child(el().grow(1.0));
    if let Some(share) = status.fetched {
        heading = heading.child(text(format!("iPhone ophalen {:.0}%", share * 100.0)).font(dim_style()).color(GOLD));
    } else if s.mocap.is_saving() {
        heading = heading.child(text("Bewaren…").font(dim_style()).color(GOLD));
    }
    let mut list = col().key("takes-list").w_full().gap(4.0);
    for take in &s.takes {
        let selected = s.active_take.as_ref() == Some(&take.id);
        let id = take.id.clone();
        let parts = if take.parts().is_empty() { "leeg".into() } else { take.parts() };
        // 2026-12-30 11:15:02, of which the day and the time are enough.
        let when = match (take.recorded.get(8..10), take.recorded.get(5..7), take.recorded.get(11..16)) {
            (Some(day), Some(month), Some(time)) => format!("{day}-{month} {time}"),
            _ => take.id.clone(),
        };
        let name = format!("{when}  ·  {:.0} s{}", take.seconds, take.who.as_ref().map_or_else(String::new, |it| format!("  ·  {it}")));
        list = list.child(
            col()
                .key(format!("take-{}", take.id))
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(2.0)
                .radius(5.0)
                .fill(if selected { rgb(0x26, 0x3b, 0x40) } else { BG_INPUT })
                .hover(rgb(0x2d, 0x34, 0x3d))
                .border(1.0, if selected { BORDER_ACTIVE } else { BORDER_SUBTLE })
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut RegieApp| s.select_take(Some(id.clone())))
                .child(text(name).font(dim_style()).color(if take.problems.is_empty() { MINT_TEXT } else { GOLD }).max_lines(1).ellipsis("…"))
                .child(text(if take.note.trim().is_empty() { parts } else { take.note.clone() }).font(body_style()).color(TEXT).max_lines(1).ellipsis("…")),
        );
        if selected {
            list = list.child(take_details(s, take, busy));
        }
    }

    // What one needs for the next recording stays in sight, and the rest scrolls.
    col()
        .key("mocap-panel")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(
            col()
                .key("mocap-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .scroll(ScrollSpec::default())
                .child(phone)
                .child(camera)
                .child(row().w_full().child(who))
                .child(live)
                .child(row().w_full().gap(6.0).child(along).child(films))
                .child(heading)
                .child(list),
        )
        .child(record)
}

fn take_details(s: &RegieApp, take: &crate::mocap::store::Take, busy: bool) -> El {
    let playing = s.replay.as_ref().is_some_and(|it| it.id == take.id);
    let solved = take.solved(s.mocap.home()).is_some();
    let can_play = (take.face.is_some() || take.pose.is_some() || solved) && s.is_ready() && !busy;
    let mut play = btn("take-play", if playing { "Stop" } else { "Bekijk" }, playing, false, can_play).grow(1.0);
    if can_play {
        play = play.on_press(|s: &mut RegieApp, tx: &mut Tx| s.play_take(tx));
    }
    let mut buttons =
        row().w_full().gap(6.0).child(play).child(btn("take-folder", "Map", false, false, true).grow(1.0).on_press(|s: &mut RegieApp| s.show_take()));
    if solved && !playing {
        buttons = buttons.child(btn("take-solved", "Uitgewerkt", !s.rough, false, true).grow(1.0).on_press(|s: &mut RegieApp| s.rough = !s.rough));
    }
    if take.phone.as_ref().is_some_and(|it| it.folder.is_empty() && !it.name.is_empty()) && !s.mocap.fetches(take) {
        let there = s.mocap.status().link == Link::On;
        let mut fetch = btn("take-fetch", "Haal iPhone op", false, false, there).grow(1.0);
        if there {
            fetch = fetch.on_press(|s: &mut RegieApp| s.fetch_take());
        }
        buttons = buttons.child(fetch);
    }
    let mut out = col().key("take-details").w_full().gap(6.0).py(4.0);
    for problem in &take.problems {
        out = out.child(text(problem.clone()).font(dim_style()).color(GOLD).wrap());
    }
    out.child(field(&s.take_editor, "take-editor", "Wat moet de agent hiermee doen?").w_full().h(64.0).on_edit(|s: &mut RegieApp| &mut s.take_editor))
        .child(btn("take-copy", "Kopieer voor agent", false, true, true).w_full().on_press(|s: &mut RegieApp, tx: &mut Tx| s.copy_take(tx)))
        .child(buttons)
}

fn stepper(ready: bool, id: &'static str, title: &'static str, value: String, minus: Adjustment, plus: Adjustment) -> El {
    let step = |name: &str, sign: &'static str, step: Adjustment| {
        let press = el().key(format!("{id}-{name}")).w(24.0).h_full().center();
        let press = if ready { press.hover(BG_CTRL_HOVER).cursor(Cursor::Pointer).on_press(move |s: &mut RegieApp| s.step_camera_field(step)) } else { press };
        press.child(text(sign).font(heading_style()).color(if ready { TEXT } else { TEXT_DIM }))
    };
    col().grow(1.0).gap(3.0).child(text(title).font(dim_style()).color(TEXT_DIM)).child(
        row()
            .w_full()
            .h(28.0)
            .items_center()
            .radius(6.0)
            .fill(BG_CTRL)
            .border(1.0, BORDER)
            .child(step("minus", "-", minus))
            .child(el().grow(1.0).center().child(text(value).font(dim_style()).color(TEXT)))
            .child(step("plus", "+", plus)),
    )
}

fn tracks_bar(s: &RegieApp, cx: &mut Cx<RegieApp>) -> El {
    let ready = s.is_free();
    let fps = s.plan.as_ref().map_or(30, |p| p.fps);
    let beat_label = match (s.plan.as_ref(), s.current_beat_index()) {
        (Some(plan), Some(i)) => format!("{}  {}  ▾", timecode(plan.beats[i].start, fps), plan.beats[i].id),
        _ => "Fragmenten  ▾".into(),
    };
    let mut beat_btn = btn("beat-picker", beat_label, s.open_menu == Some(OpenMenu::Beat), false, ready).w(210.0);
    if ready {
        beat_btn = beat_btn.on_press(|s: &mut RegieApp| {
            s.open_menu = if s.open_menu == Some(OpenMenu::Beat) { None } else { Some(OpenMenu::Beat) };
        });
    }

    let mut cont_btn = btn("continuous-btn", "Doorspelen", s.continuous, false, ready);
    if ready {
        cont_btn = cont_btn.on_press(|s: &mut RegieApp| s.continuous = !s.continuous);
    }
    let cut_count = s.plan.as_ref().map_or(0, |p| p.cuts.len());
    let cut_label = match s.current_cut_index() {
        Some(i) => format!("Cut {}/{cut_count}", i + 1),
        None => format!("Cuts {cut_count}"),
    };
    let mut prev_cut = btn("prev-cut", "⟨ Cut", false, false, ready && cut_count > 1);
    if ready && cut_count > 1 {
        prev_cut = prev_cut.on_press(|s: &mut RegieApp| s.prev_cut());
    }
    let mut next_cut = btn("next-cut", "Cut ⟩", false, false, ready && cut_count > 1);
    if ready && cut_count > 1 {
        next_cut = next_cut.on_press(|s: &mut RegieApp| s.next_cut());
    }
    let mut zoom_out = btn("zoom-out", "−", false, false, ready).w(30.0).px(0.0);
    if ready {
        zoom_out = zoom_out.on_press(|s: &mut RegieApp| s.zoom_timeline(2.0, None));
    }
    let mut zoom_in = btn("zoom-in", "+", false, false, ready).w(30.0).px(0.0);
    if ready {
        zoom_in = zoom_in.on_press(|s: &mut RegieApp| s.zoom_timeline(0.5, None));
    }
    let mut fit_btn = btn("zoom-fit", "Overzicht", false, false, ready);
    if ready {
        fit_btn = fit_btn.on_press(|s: &mut RegieApp| {
            if let Some(plan) = &s.plan {
                s.zoom_timeline(plan.frames as f32, None);
            }
        });
    }

    let tl_size = cx.layout_size("timeline").unwrap_or([1240.0, 144.0]);
    let tl_shape = draw_timeline(s, tl_size[0], tl_size[1]);
    let mut timeline = el()
        .key("timeline")
        .w_full()
        .h(144.0)
        .cursor(if s.ranging_armed { Cursor::Crosshair } else { Cursor::Pointer })
        .on_drag(|s: &mut RegieApp, drag, tx| s.handle_timeline_drag(drag, tx))
        .on_wheel(move |s: &mut RegieApp, ev, _| s.handle_timeline_wheel(ev, tl_size[0]))
        .child(canvas(tl_shape).w_full().h_full());

    // Crisp time labels along the ruler.
    if let Some(plan) = &s.plan {
        let fps_f = plan.fps.max(1) as f32;
        let step_secs = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 3600]
            .into_iter()
            .find(|&sec| s.timeline_x(sec as f32 * fps_f, tl_size[0]) - s.timeline_x(0.0, tl_size[0]) >= 74.0)
            .unwrap_or(3600);
        let start_sec = ((s.timeline_left / fps_f).floor() as i32).max(0);
        let first_tick = (start_sec / step_secs) * step_secs;
        let end_sec = ((s.timeline_left + s.timeline_length) / fps_f).ceil() as i32;
        let mut sec = first_tick;
        while sec <= end_sec {
            let x = s.timeline_x(sec as f32 * fps_f, tl_size[0]);
            if x >= 10.0 && x < tl_size[0] - 44.0 {
                timeline =
                    timeline.child(text(format!("{:02}:{:02}", sec / 60, sec % 60)).absolute(x, 2.0).font(TextStyle::new(10.0, 400.0).mono()).color(TEXT_DIM));
            }
            sec += step_secs;
        }
        for beat in &plan.beats {
            let x0 = s.timeline_x(beat.start as f32, tl_size[0]).max(12.0);
            let x1 = s.timeline_x(beat.end as f32, tl_size[0]).min(tl_size[0] - 12.0);
            let bw = x1 - x0 - 2.0;
            if bw > 48.0 {
                timeline = timeline.child(
                    el().absolute(x0 + 5.0, 72.0)
                        .w((bw - 10.0).max(1.0))
                        .clip_x()
                        .child(text(beat.id.replace('_', " ")).font(TextStyle::new(11.0, 500.0)).color(rgb(0xdc, 0xf0, 0xee)).max_lines(1).ellipsis("…")),
                );
            }
        }
        for (i, cut) in plan.cuts.iter().enumerate() {
            let next_frame = plan.cuts.get(i + 1).map_or(plan.frames, |c| c.frame);
            let x0 = s.timeline_x(cut.frame as f32, tl_size[0]).max(12.0);
            let x1 = s.timeline_x(next_frame as f32, tl_size[0]).min(tl_size[0] - 12.0);
            let cw = x1 - x0 - 2.0;
            if cw > 30.0 {
                let tag = if cw > 82.0 && cut.fov > 0.0 {
                    if cut.directed { format!("C{} · {:.0}°", i + 1, cut.fov) } else { format!("C{} FP · {:.0}°", i + 1, cut.fov) }
                } else if cut.directed {
                    format!("C{}", i + 1)
                } else {
                    format!("C{} FP", i + 1)
                };
                timeline = timeline.child(
                    el().absolute(x0 + 5.0, 102.0).w((cw - 8.0).max(1.0)).clip_x().child(
                        text(tag)
                            .font(TextStyle::new(10.0, 600.0).mono())
                            .color(if s.cameras.contains_key(&cut.frame) {
                                PURPLE
                            } else if cut.directed {
                                rgb(0xff, 0xd8, 0xb8)
                            } else {
                                rgb(0xbe, 0xdd, 0xf2)
                            })
                            .max_lines(1)
                            .ellipsis("…"),
                    ),
                );
            }
        }
    }

    col()
        .key("tracks")
        .w_full()
        .px(14.0)
        .py(6.0)
        .gap(4.0)
        .fill(BG_TRACKS)
        .border_sides([1.0, 0.0, 0.0, 0.0], BORDER)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(9.0)
                .child(beat_btn)
                .child(el().max_w(300.0).child(text(s.current_line_text()).font(heading_style()).color(TEXT).max_lines(1).ellipsis("…")))
                .child(el().grow(1.0))
                .child(prev_cut)
                .child(text(cut_label).font(dim_style()).color(rgb(0xf4, 0x9d, 0x6e)))
                .child(next_cut)
                .child(text(format!("Beeld {}  ·  {fps} fps", s.frame)).font(dim_style()).color(TEXT_DIM))
                .child(cont_btn)
                .child(zoom_out)
                .child(zoom_in)
                .child(fit_btn),
        )
        .child(timeline)
}

fn draw_timeline(s: &RegieApp, w: f32, _h: f32) -> Shape {
    let mut shape = Shape::new();
    let Some(plan) = &s.plan else { return shape };
    let fps = plan.fps.max(1) as f32;
    let usable = (w - 24.0).max(1.0);

    // Marker lane background.
    shape = shape.rect([12.0, 31.0, usable, 31.0], rgb(0x20, 0x25, 0x2d));

    // Time ruler ticks.
    let step_secs = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 3600]
        .into_iter()
        .find(|&sec| s.timeline_x(sec as f32 * fps, w) - s.timeline_x(0.0, w) >= 74.0)
        .unwrap_or(3600);
    let start_sec = ((s.timeline_left / fps).floor() as i32).max(0);
    let first_tick = (start_sec / step_secs) * step_secs;
    let end_sec = ((s.timeline_left + s.timeline_length) / fps).ceil() as i32;
    let mut sec = first_tick;
    while sec <= end_sec {
        let x = s.timeline_x(sec as f32 * fps, w);
        if x >= 12.0 && x <= w - 12.0 {
            shape = shape.line([x, 22.0], [x, 62.0], 1.0, LineCap::Butt, rgb(0x46, 0x4e, 0x59));
        }
        for part in 1..5 {
            let tx = s.timeline_x((sec as f32 + step_secs as f32 * part as f32 / 5.0) * fps, w);
            if tx >= 12.0 && tx <= w - 12.0 {
                shape = shape.line([tx, 26.0], [tx, 30.0], 1.0, LineCap::Butt, rgb(0x46, 0x4e, 0x59));
            }
        }
        sec += step_secs;
    }

    // Beat blocks.
    for beat in &plan.beats {
        let x0 = s.timeline_x(beat.start as f32, w);
        let x1 = s.timeline_x(beat.end as f32, w);
        if x1 < 12.0 || x0 > w - 12.0 || x0 == x1 {
            continue;
        }
        let color = match beat.kind.as_str() {
            "Line" => rgb(0x30, 0x4d, 0x61),
            "Choice" => rgb(0x56, 0x42, 0x69),
            _ => rgb(0x29, 0x49, 0x45),
        };
        let cx0 = x0.max(12.0);
        let cx1 = x1.min(w - 12.0);
        let bw = (cx1 - cx0 - 1.6).max(1.0);
        shape = shape.rounded_rect([cx0, 66.0, bw, 29.0], 3.0, color);
    }

    // Note ranges and markers.
    for note in s.entries() {
        let x0 = s.timeline_x(note.start as f32, w);
        let x1 = s.timeline_x(note.end as f32, w);
        let color = if !note.camera.is_empty() { PURPLE } else { GOLD };
        if x1 > x0 {
            let cx0 = x0.max(12.0);
            let cx1 = x1.min(w - 12.0);
            if cx1 > cx0 {
                shape = append_hatch_box(shape, cx0, 34.0, (cx1 - cx0).max(2.0), 24.0, color);
            }
        }
        if x0 >= 10.0 && x0 <= w - 10.0 {
            let active = s.active_note_id.as_deref() == Some(note.id.as_str());
            let poly = vec![[x0 - 6.0, 33.0], [x0 + 6.0, 33.0], [x0 + 6.0, 46.0], [x0, 52.0], [x0 - 6.0, 46.0]];
            shape = shape.fill(poly.clone(), color);
            if active {
                let mut ring = poly;
                ring.push([x0 - 6.0, 33.0]);
                shape = shape.stroke(ring, 1.5, Color::WHITE);
            }
        }
    }

    // Open fix markers for the current scene (mint diamonds).
    for fix in s.fixes.iter().filter(|f| f.scene == s.scene_name() && s.is_fix_open(f)) {
        let x0 = s.timeline_x(fix.anchor.resolve(plan) as f32, w);
        if x0 >= 10.0 && x0 <= w - 10.0 {
            let active = s.active_fix_id.as_deref() == Some(fix.id.as_str());
            let diamond = vec![[x0, 35.0], [x0 + 6.0, 44.0], [x0, 53.0], [x0 - 6.0, 44.0]];
            shape = shape.fill(diamond.clone(), MINT);
            if active {
                let mut ring = diamond;
                ring.push([x0, 35.0]);
                shape = shape.stroke(ring, 1.5, Color::WHITE);
            }
        }
    }

    // Active drag range preview.
    if let Some(drag) = s.timeline_drag
        && drag.ranging
    {
        let a = s.timeline_x(drag.first_frame as f32, w);
        let b = s.timeline_x(s.frame as f32, w);
        let (x0, x1) = if a <= b { (a, b) } else { (b, a) };
        shape = append_hatch_box(shape, x0.max(12.0), 33.0, (x1.min(w - 12.0) - x0.max(12.0)).max(2.0), 26.0, GOLD);
    }

    // Camera cut track (directed shots in warm amber-coral, first-person segments in slate-blue).
    for (i, cut) in plan.cuts.iter().enumerate() {
        let next_frame = plan.cuts.get(i + 1).map_or(plan.frames, |c| c.frame);
        let x0 = s.timeline_x(cut.frame as f32, w);
        let x1 = s.timeline_x(next_frame as f32, w);
        if x1 < 12.0 || x0 > w - 12.0 || x0 >= x1 {
            continue;
        }
        let cx0 = x0.max(12.0);
        let cx1 = x1.min(w - 12.0);
        let bw = (cx1 - cx0 - 1.6).max(1.0);
        let changed = s.cameras.contains_key(&cut.frame);
        let color = if changed {
            rgb(0x46, 0x3a, 0x66)
        } else if cut.directed {
            if i % 2 == 0 { rgb(0x5c, 0x3b, 0x2e) } else { rgb(0x4b, 0x33, 0x2d) }
        } else {
            rgb(0x27, 0x3a, 0x4b)
        };
        shape = shape.rounded_rect([cx0, 99.0, bw, 22.0], 3.0, color);
        if i > 0 && x0 >= 12.0 && x0 <= w - 12.0 {
            // Crisp vertical cut line spanning the camera & beat lanes.
            shape = shape.line([x0, 64.0], [x0, 122.0], 1.6, LineCap::Butt, rgb(0xf4, 0x9d, 0x6e));
        }
    }

    // Playhead.
    let px = s.timeline_x(s.frame as f32, w).clamp(12.0, w - 12.0);
    shape = shape.line([px, 25.0], [px, 124.0], 2.0, LineCap::Butt, MINT).fill(vec![[px - 5.0, 20.0], [px + 5.0, 20.0], [px, 27.0]], MINT);

    // Zoom scrollbar.
    let total = plan.frames.max(1) as f32;
    let scale = usable / total;
    shape = shape.rounded_rect([12.0, 131.0, usable, 4.0], 2.0, rgb(0x30, 0x36, 0x41)).rounded_rect(
        [12.0 + s.timeline_left * scale, 131.0, (s.timeline_length * scale).max(16.0), 4.0],
        2.0,
        rgb(0x77, 0x82, 0x90),
    );

    shape
}

fn draw_hatch_box(x: f32, y: f32, w: f32, h: f32, color: Color) -> Shape {
    append_hatch_box(Shape::new(), x, y, w, h, color)
}

fn append_hatch_box(mut shape: Shape, x: f32, y: f32, w: f32, h: f32, color: Color) -> Shape {
    if w <= 1.0 || h <= 1.0 {
        return shape;
    }
    let fill = Color { a: 0.18, ..color };
    let stripe = Color { a: 0.65, ..color };
    shape = shape.rect([x, y, w, h], fill);
    let step = 12.0_f32;
    let mut d = step * 0.5;
    while d < w + h {
        let x0 = x + (d - h).max(0.0);
        let y0 = y + d.min(h);
        let x1 = x + d.min(w);
        let y1 = y + (d - w).max(0.0);
        shape = shape.line([x0, y0], [x1, y1], 1.2, LineCap::Butt, stripe);
        d += step;
    }
    shape.stroke(vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]], 2.0, color)
}

fn menu_overlay(s: &RegieApp, menu: OpenMenu) -> El {
    let (left, top, width, items): (f32, f32, f32, Vec<El>) = match menu {
        OpenMenu::Scene => (
            124.0,
            48.0,
            230.0,
            s.scenes
                .iter()
                .enumerate()
                .map(|(i, sc)| {
                    let count = s.open_fix_count_for_scene(&sc.name);
                    let label = match count {
                        0 => sc.name.clone(),
                        1 => format!("{}  ·  1 fix", sc.name),
                        n => format!("{}  ·  {n} fixes", sc.name),
                    };
                    menu_item(format!("pick-scene-{i}"), label, i == s.scene_index).on_press(move |s: &mut RegieApp| {
                        s.open_menu = None;
                        s.open_scene(i);
                    })
                })
                .collect(),
        ),
        OpenMenu::Quality => (
            420.0,
            48.0,
            176.0,
            Preview::ALL
                .into_iter()
                .map(|q| menu_item(format!("pick-q-{q:?}"), q.label().to_string(), q == s.quality).on_press(move |s: &mut RegieApp| s.set_quality(q)))
                .collect(),
        ),
        OpenMenu::Rate => (
            860.0,
            510.0,
            96.0,
            PLAYBACK_RATES
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    menu_item(format!("pick-rate-{i}"), format!("{r}×"), i == s.rate_index).on_press(move |s: &mut RegieApp, tx: &mut Tx| s.set_rate(i, tx))
                })
                .collect(),
        ),
        OpenMenu::Performer => (
            990.0,
            300.0,
            300.0,
            s.plan
                .iter()
                .flat_map(|it| &it.people)
                .enumerate()
                .map(|(i, who)| {
                    let picked = who.clone();
                    menu_item(format!("pick-who-{i}"), who.clone(), s.performer.as_ref() == Some(who)).on_press(move |s: &mut RegieApp| {
                        s.open_menu = None;
                        s.performer = Some(picked.clone());
                        s.show_studio();
                    })
                })
                .collect(),
        ),
        OpenMenu::Beat => {
            let fps = s.plan.as_ref().map_or(30, |p| p.fps);
            let list =
                s.plan
                    .as_ref()
                    .map(|p| {
                        p.beats
                            .iter()
                            .enumerate()
                            .map(|(i, b)| {
                                let start = b.start;
                                menu_item(format!("pick-beat-{i}"), format!("{}   {}", timecode(b.start, fps), b.id), s.current_beat_index() == Some(i))
                                    .on_press(move |s: &mut RegieApp| {
                                        s.open_menu = None;
                                        s.seek(start, true);
                                    })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            (14.0, 420.0, 260.0, list)
        }
    };

    let mut popup = col()
        .key("popup-menu")
        .absolute(left, top)
        .w(width)
        .max_h(280.0)
        .padding(4.0)
        .gap(2.0)
        .radius(8.0)
        .fill(BG_BAR)
        .border(1.0, BORDER)
        .scroll(ScrollSpec::default());
    for item in items {
        popup = popup.child(item);
    }

    el().key("menu-backdrop").absolute(0.0, 0.0).w_full().h_full().on_press(|s: &mut RegieApp| s.open_menu = None).child(popup)
}

fn menu_item(key: String, label: String, selected: bool) -> El {
    el().key(key)
        .w_full()
        .h(28.0)
        .px(8.0)
        .items_center()
        .radius(5.0)
        .fill(if selected { BG_ACTIVE } else { Color::TRANSPARENT })
        .hover(BG_CTRL_HOVER)
        .cursor(Cursor::Pointer)
        .child(text(label).font(body_style()).color(if selected { MINT_TEXT } else { TEXT }).max_lines(1).ellipsis("…"))
}
