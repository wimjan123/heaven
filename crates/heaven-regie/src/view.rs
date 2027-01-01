//! GPU-rendered Rune UI for the Heaven Engine Regie director workspace.

mod camera;
mod feedback;
mod mocap;
mod timeline;

use rune::{Color, Cursor, Cx, El, PointerButton, ScrollSpec, SurfaceFit, TextStyle, Tx, canvas, col, el, row, text};

use crate::{
    app::{FeedbackView, MocapView, OpenMenu, PLAYBACK_RATES, RegieApp, SidebarTab, fit_16_9},
    model::{Preview, timecode},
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
        .child(timeline::tracks_bar(s, cx));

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
        let shape = timeline::draw_hatch_box(rx + area[0] * rw, ry + area[1] * rh, area[2] * rw, area[3] * rh, GOLD);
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
        viewport = mocap::mocap_monitor(s, viewport, mon_size);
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
        SidebarTab::Mocap => mocap::mocap_panel(s),
        SidebarTab::Feedback => feedback::feedback_panel(s),
        SidebarTab::Camera => camera::camera_panel(s),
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
