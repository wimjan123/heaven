//! Bottom tracks bar, timeline canvas rendering, and hatched box overlays.

use rune::{Color, Cursor, Cx, El, LineCap, Shape, TextStyle, canvas, col, el, row, text};

use super::{BG_TRACKS, BORDER, GOLD, MINT, PURPLE, TEXT, TEXT_DIM, btn, dim_style, heading_style, rgb};
use crate::{
    app::{OpenMenu, RegieApp},
    model::timecode,
};

/// Shared ruler spacing `(step_secs, first_tick, end_sec)` so labels and tick lines stay aligned.
fn timeline_ticks(s: &RegieApp, fps: f32, width: f32) -> (i32, i32, i32) {
    let step_secs = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 3600]
        .into_iter()
        .find(|&sec| s.timeline_x(sec as f32 * fps, width) - s.timeline_x(0.0, width) >= 74.0)
        .unwrap_or(3600);
    let start_sec = ((s.timeline_left / fps).floor() as i32).max(0);
    let first_tick = (start_sec / step_secs) * step_secs;
    let end_sec = ((s.timeline_left + s.timeline_length) / fps).ceil() as i32;
    (step_secs, first_tick, end_sec)
}

pub(super) fn tracks_bar(s: &RegieApp, cx: &mut Cx<RegieApp>) -> El {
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
        let (step_secs, first_tick, end_sec) = timeline_ticks(s, fps_f, tl_size[0]);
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
    let (step_secs, first_tick, end_sec) = timeline_ticks(s, fps, w);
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

pub(super) fn draw_hatch_box(x: f32, y: f32, w: f32, h: f32, color: Color) -> Shape {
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
