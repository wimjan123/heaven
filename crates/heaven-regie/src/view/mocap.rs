//! Live mocap monitor overlays (camera feed, body/face previews, countdown) and sidebar panel.

use rune::{Color, Cursor, El, LineCap, ScrollSpec, Shape, SurfaceFit, TextStyle, Tx, canvas, col, el, row, text, text_input};

use super::{BG_INPUT, BORDER, BORDER_ACTIVE, BORDER_SUBTLE, GOLD, MINT, MINT_TEXT, RED, TEXT, TEXT_DIM, body_style, btn, dim_style, heading_style, rgb, rgba};
use crate::{
    app::{BACKDROPS, MocapView, OpenMenu, RegieApp, StudioView},
    mocap::{
        phone::Link,
        store::Take,
        web::{Address, Seen},
    },
};

/// What somebody who performs has to see: himself, the character, the count and that it records.
pub(super) fn mocap_monitor(s: &RegieApp, mut viewport: El, size: [f32; 2]) -> El {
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

pub(super) fn mocap_panel(s: &RegieApp) -> El {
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

fn take_details(s: &RegieApp, take: &Take, busy: bool) -> El {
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
