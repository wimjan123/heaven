//! Camera proposal sidebar panel and numeric stepper controls.

use rune::{Cursor, El, ScrollSpec, Tx, col, el, row, text};

use super::{BG_CTRL, BG_CTRL_HOVER, BORDER, MINT, PURPLE, TEXT, TEXT_DIM, btn, dim_style, heading_style, key_chip};
use crate::{app::RegieApp, model::Adjustment};

pub(super) fn camera_panel(s: &RegieApp) -> El {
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
