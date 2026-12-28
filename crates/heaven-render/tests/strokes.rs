//! Strokes, held against numbers that were worked out by hand. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use std::{
    collections::BTreeMap,
    f32::consts::{FRAC_PI_2, FRAC_PI_4},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use glam::{Affine2, Affine3A, Vec2, Vec3, Vec4, vec2};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack,
};
use heaven_gpu::Gpu;
use heaven_render::{
    Blending, Border, Camera, Canvas, Clip, Fill, FontId, Fonts, Frame, Gradient, ImageId, Ink, Mix, Picture, Place, Rect, RenderConfig, Renderer, Settle,
    Stroke, Thing,
};

const WHITE: Ink = [1.0; 4];
const RED: Ink = [1.0, 0.0, 0.0, 1.0];
const GREEN: Ink = [0.0, 1.0, 0.0, 1.0];
const BLUE: Ink = [0.0, 0.0, 1.0, 1.0];

type SharedDesk = (Gpu, Renderer, FontId, FontId, Fonts);

static DESK: Mutex<Option<SharedDesk>> = Mutex::new(None);

enum DeskState {
    Shared(MutexGuard<'static, Option<SharedDesk>>),
    Owned { owned: Box<(Gpu, Option<Renderer>)>, _turn: MutexGuard<'static, Option<SharedDesk>> },
}

struct Desk {
    state: DeskState,
    book: FontId,
    bold: FontId,
    fonts: Fonts,
}

impl Desk {
    fn new(extra: Option<&Path>) -> Option<Self> {
        if std::env::var_os("HEAVEN_NO_CARD").is_some() {
            return None;
        }
        let mut guard = DESK.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(extra) = extra {
            let mut gpu = Gpu::new(None).unwrap();
            let mut fonts = Fonts::empty();
            let book = fonts.add(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/..", "/heaven-asset/tests/fixtures/book.ttf")).to_vec()).unwrap();
            let bold = fonts.add(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/..", "/heaven-asset/tests/fixtures/bold.ttf")).to_vec()).unwrap();
            let config = RenderConfig::new([256, 144], Settle::Patience(1)).with_fonts(fonts.clone()).with_extra_shaders(extra);
            let renderer = Renderer::with_config(&mut gpu, config).unwrap();
            return Some(Self { book, bold, fonts, state: DeskState::Owned { owned: Box::new((gpu, Some(renderer))), _turn: guard } });
        }
        match guard.as_mut() {
            Some((gpu, renderer, _, _, fonts)) => {
                if renderer.size() != [256, 144] {
                    renderer.resize(gpu, [256, 144]).unwrap();
                }
                renderer.reset(gpu, Settle::Patience(1)).unwrap();
                renderer.wear_fonts(fonts.clone());
            }
            None => {
                let mut gpu = Gpu::new(None).unwrap();
                let mut fonts = Fonts::empty();
                let book = fonts.add(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/..", "/heaven-asset/tests/fixtures/book.ttf")).to_vec()).unwrap();
                let bold = fonts.add(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/..", "/heaven-asset/tests/fixtures/bold.ttf")).to_vec()).unwrap();
                let config = RenderConfig::new([256, 144], Settle::Patience(1)).with_fonts(fonts.clone());
                let renderer = Renderer::with_config(&mut gpu, config).unwrap();
                *guard = Some((gpu, renderer, book, bold, fonts));
            }
        }
        let (_, _, book, bold, fonts) = guard.as_ref().unwrap();
        let (book, bold, fonts) = (*book, *bold, fonts.clone());
        Some(Self { state: DeskState::Shared(guard), book, bold, fonts })
    }

    fn parts(&mut self) -> (&mut Gpu, &mut Renderer) {
        match &mut self.state {
            DeskState::Shared(guard) => {
                let (gpu, renderer, _, _, _) = guard.as_mut().unwrap();
                (gpu, renderer)
            }
            DeskState::Owned { owned, .. } => {
                let (gpu, renderer) = &mut **owned;
                (gpu, renderer.as_mut().unwrap())
            }
        }
    }

    fn gpu(&mut self) -> &mut Gpu {
        self.parts().0
    }

    fn renderer(&mut self) -> &mut Renderer {
        self.parts().1
    }

    fn image(&mut self, size: [u32; 2], pixels: &[u8]) -> ImageId {
        let (gpu, renderer) = self.parts();
        renderer.image(gpu, &Picture::new(size, pixels).unwrap()).unwrap()
    }

    /// What a canvas of this size shows.
    fn canvas(&mut self, size: [u32; 2], strokes: &[Stroke]) -> Shown {
        let (gpu, renderer) = self.parts();
        let id = renderer.canvas(gpu, size).unwrap();
        renderer.draw_canvas(gpu, id, strokes).unwrap();
        let pixels = renderer.read_image(gpu, id).unwrap();
        renderer.drop_image(id);
        Shown { size, pixels }
    }

    /// The same over a black picture.
    fn screen(&mut self, strokes: Vec<Stroke>, blending: Blending) -> Shown {
        let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 1.0), Vec3::ZERO, 0.4), words: strokes, blending, ..Default::default() };
        let (gpu, renderer) = self.parts();
        renderer.draw(gpu, &frame).unwrap();
        Shown { size: renderer.size(), pixels: renderer.read(gpu).unwrap() }
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        match &mut self.state {
            DeskState::Shared(guard) => {
                if let Some((gpu, _renderer, _, _, _)) = guard.as_mut() {
                    let wrong = gpu.mistake();
                    if !std::thread::panicking() {
                        wrong.unwrap();
                    }
                }
            }
            DeskState::Owned { owned, .. } => {
                let (gpu, renderer) = &mut **owned;
                let wrong = gpu.mistake();
                if let Some(renderer) = renderer.take() {
                    renderer.close(gpu);
                }
                if !std::thread::panicking() {
                    wrong.unwrap();
                }
            }
        }
    }
}

struct Shown {
    size: [u32; 2],
    pixels: Vec<u8>,
}

impl Shown {
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let from = ((y * self.size[0] + x) * 4) as usize;
        self.pixels[from..][..4].try_into().unwrap()
    }

    #[track_caller]
    fn is(&self, x: u32, y: u32, wanted: [u8; 4], by: u8) {
        let found = self.at(x, y);
        assert!(found.iter().zip(wanted).all(|(one, two)| one.abs_diff(two) <= by), "at {x}, {y} is {found:?} and not {wanted:?}");
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(vec2(x, y), vec2(x + w, y + h))
}

fn card(rect: Rect, fill: Fill) -> Stroke {
    Stroke::Card { rect, radii: [0.0; 4], fill, border: None }
}

fn group(place: Place, stroke: Stroke) -> Stroke {
    Stroke::Group { place, strokes: vec![stroke] }
}

#[test]
fn a_card_has_its_corners_its_border_and_sharp_edges() {
    let Some(mut desk) = Desk::new(None) else { return };
    let card =
        Stroke::Card { rect: rect(10.0, 10.0, 60.0, 40.0), radii: [20.0, 0.0, 10.0, 0.0], fill: Fill::Ink(RED), border: Some(Border { wide: 4.0, ink: BLUE }) };
    let shown = desk.canvas([80, 60], &[card]);
    let (none, red, blue) = ([0; 4], [255, 0, 0, 255], [0, 0, 255, 255]);
    // The large corner on the upper left and the smaller one on the lower right are cut, and the other two are not.
    for (x, y, wanted) in [(10, 10, none), (14, 14, none), (69, 10, blue), (10, 49, blue), (69, 49, none), (40, 30, red)] {
        shown.is(x, y, wanted, 0);
    }
    // Nothing leaks over an edge that lies on whole pixels, neither outside nor between border and fill.
    for (x, y, wanted) in [(9, 40, none), (10, 40, blue), (13, 40, blue), (14, 40, red), (65, 30, red), (66, 30, blue), (69, 30, blue), (70, 30, none)] {
        shown.is(x, y, wanted, 0);
    }
    // The middle of the round corner lies at 30, 30, so the edge passes at 20 from there.
    let far = |x: u32, y: u32| vec2(x as f32 + 0.5, y as f32 + 0.5).distance(vec2(30.0, 30.0));
    for (x, y) in (10..30).flat_map(|x| (10..30).map(move |y| (x, y))) {
        let wanted = (20.5 - far(x, y)).clamp(0.0, 1.0) * 255.0;
        assert!((f32::from(shown.at(x, y)[3]) - wanted).abs() < 3.0, "at {x}, {y} is {:?} and not {wanted}", shown.at(x, y));
    }
}

#[test]
fn the_fill_and_border_share_one_soft_edge_even_when_clipped_and_scaled() {
    let Some(mut desk) = Desk::new(None) else { return };
    let area = rect(1.125, 4.0, 10.0, 24.0);
    let place = Place { share: 0.5, turn: Affine2::from_scale(vec2(4.0, 0.5)), ..Place::clipped(area) };
    let border = Border { wide: 0.5, ink: [0.0, 0.0, 1.0, 0.5] };
    let stroke = Stroke::Card { rect: area, radii: [0.0; 4], fill: Fill::Ink(RED), border: Some(border) };
    let shown = desk.canvas([50, 16], &[group(place, group(Place::clipped(area), stroke))]);
    // The edge is at x=4.5 on screen. Half a pixel of half-opacity purple gives 1/8 red and blue.
    shown.is(3, 8, [0; 4], 0);
    shown.is(4, 8, [99, 0, 99, 64], 1);
    shown.is(5, 8, [137, 0, 137, 128], 1);
    shown.is(7, 8, [188, 0, 0, 128], 1);
    shown.is(20, 1, [0; 4], 0);

    // At (6.5, 8.5) the clip leaves half a pixel. The inner edge splits it evenly.
    let stroke = Stroke::Card { rect: rect(4.5, 0.0, 20.0, 20.0), radii: [0.0; 4], fill: Fill::Ink(RED), border: Some(Border { wide: 2.0, ink: BLUE }) };
    let shown = desk.canvas([30, 20], &[group(Place::clipped(rect(0.0, 8.5, 30.0, 10.0)), stroke)]);
    shown.is(6, 8, [137, 0, 137, 128], 1);
}

#[test]
fn inks_mix_as_light_or_as_the_screen_has_them() {
    let Some(mut desk) = Desk::new(None) else { return };
    let half = || vec![card(rect(0.0, 0.0, 100.0, 100.0), Fill::Ink([1.0, 1.0, 1.0, 0.5]))];
    desk.screen(half(), Blending::Screen).is(50, 50, [128, 128, 128, 255], 1);
    desk.screen(half(), Blending::Light).is(50, 50, [188, 188, 188, 255], 1);
    // An ink that hides everything is the same in both.
    for blending in [Blending::Screen, Blending::Light] {
        let shown = desk.screen(vec![card(rect(0.0, 0.0, 100.0, 100.0), Fill::Ink([0.2, 0.4, 0.6, 1.0]))], blending);
        shown.is(50, 50, [51, 102, 153, 255], 1);
        shown.is(150, 50, [0, 0, 0, 255], 0);
    }
    // One over the other: half red, and then half green over it.
    let two = [card(rect(0.0, 0.0, 8.0, 8.0), Fill::Ink([1.0, 0.0, 0.0, 0.5])), card(rect(0.0, 0.0, 8.0, 8.0), Fill::Ink([0.0, 1.0, 0.0, 0.5]))];
    desk.canvas([8, 8], &two).is(4, 4, [137, 188, 0, 191], 1);
}

#[test]
fn a_gradient_goes_from_corner_to_corner() {
    let Some(mut desk) = Desk::new(None) else { return };
    let gradient = |angle, mix, stops: &[(f32, Ink)]| [card(rect(0.0, 0.0, 200.0, 100.0), Fill::Gradient(Gradient { angle, stops: stops.into(), mix }))];
    let ends = [(0.0, RED), (1.0, BLUE)];
    let shown = desk.canvas([200, 100], &gradient(FRAC_PI_2, Mix::Screen, &ends));
    (shown.is(0, 50, [254, 0, 1, 255], 1), shown.is(100, 50, [127, 0, 128, 255], 1), shown.is(199, 50, [1, 0, 254, 255], 1));
    // Half of the light of each is 188 on a screen.
    desk.canvas([200, 100], &gradient(FRAC_PI_2, Mix::Light, &ends)).is(100, 50, [188, 0, 188, 255], 1);
    // CSS says color-mix(in oklab, red, blue) is #8c53a2.
    desk.canvas([200, 100], &gradient(FRAC_PI_2, Mix::Oklab, &ends)).is(100, 50, [140, 83, 162, 255], 2);
    // Upwards, and with two inks that change at once in the middle.
    let shown = desk.canvas([200, 100], &gradient(0.0, Mix::Screen, &[(0.0, RED), (0.5, RED), (0.5, GREEN), (0.75, GREEN), (1.0, BLUE)]));
    (shown.is(20, 95, [255, 0, 0, 255], 0), shown.is(20, 51, [255, 0, 0, 255], 0), shown.is(20, 48, [0, 255, 0, 255], 0));
    shown.is(20, 0, [0, 5, 250, 255], 2);
    // The line of a slanted one is long enough for the corners: 200 sin 45 + 100 cos 45.
    let shown = desk.canvas([200, 100], &gradient(3.0 * FRAC_PI_4, Mix::Screen, &ends));
    (shown.is(0, 0, [254, 0, 1, 255], 1), shown.is(199, 99, [1, 0, 254, 255], 1), shown.is(199, 0, [85, 0, 170, 255], 2));
}

#[test]
fn many_pictures_at_once_and_none_that_was_taken_away() {
    let Some(mut desk) = Desk::new(None) else { return };
    let ids: Vec<_> = (0..64u8).map(|it| desk.image([2, 2], &[it * 4, 255 - it * 4, 7, 255].repeat(4))).collect();
    let all: Vec<_> = ids.iter().enumerate().map(|(it, id)| card(rect(it as f32 * 4.0, 0.0, 4.0, 4.0), Fill::image(*id))).collect();
    let shown = desk.canvas([256, 4], &all);
    (0..64u8).for_each(|it| shown.is(u32::from(it) * 4 + 2, 2, [it * 4, 255 - it * 4, 7, 255], 0));

    // A green disc on clear red. Made four times smaller, no red comes along.
    let disc: Vec<u8> = (0..64 * 64)
        .flat_map(|it| if vec2((it % 64) as f32 - 31.5, (it / 64) as f32 - 31.5).length() < 24.0 { [0, 255, 0, 255] } else { [255, 0, 0, 0] })
        .collect();
    let disc = desk.image([64, 64], &disc);
    let shown = desk.canvas([16, 16], &[card(rect(0.0, 0.0, 16.0, 16.0), Fill::image(disc))]);
    assert!(shown.pixels.chunks_exact(4).all(|it| it[0] == 0), "red of what is clear");
    (shown.is(8, 8, [0, 255, 0, 255], 0), shown.is(0, 0, [0; 4], 0));
    // Only its middle, in half of the light.
    let part = Rect::new(Vec2::splat(0.4), Vec2::splat(0.6));
    let fill = Fill::Image { image: disc, part, ink: [1.0, 1.0, 1.0, 0.5] };
    desk.canvas([16, 16], &[card(rect(0.0, 0.0, 16.0, 16.0), fill)]).is(0, 0, [0, 188, 0, 128], 1);

    desk.renderer().drop_image(disc);
    desk.canvas([16, 16], &[card(rect(0.0, 0.0, 16.0, 16.0), Fill::image(disc))]).is(8, 8, [0; 4], 0);

    // More of them than there are numbers for textures, one after the other.
    let before = desk.gpu().holding();
    for _ in 0..36 {
        let some: Vec<_> = (0..256).map(|_| desk.image([4, 4], &[90; 64])).collect();
        desk.canvas([4, 4], &[card(rect(0.0, 0.0, 4.0, 4.0), Fill::image(some[255]))]).is(2, 2, [53, 53, 53, 90], 1);
        some.into_iter().for_each(|id| desk.renderer().drop_image(id));
    }
    desk.canvas([4, 4], &[]);
    desk.canvas([4, 4], &[]);
    desk.gpu().idle();
    let after = desk.gpu().holding();
    assert!(after.0 <= before.0 + 4 && after.1 <= before.1 + 4, "the card held {before:?} and now {after:?}");
}

#[test]
fn dropping_a_queued_picture_cancels_the_upload_and_releases_its_name() {
    let Some(mut desk) = Desk::new(None) else { return };
    desk.gpu().idle();
    let before = desk.gpu().holding();
    for _ in 0..64 {
        let id = desk.image([4, 4], &[255; 64]);
        desk.renderer().name_image("pending", id).unwrap();
        desk.renderer().drop_image(id);
        assert!(!desk.renderer().has_texture("pending"));
    }
    desk.gpu().idle();
    assert_eq!(desk.gpu().holding(), before);
}

#[test]
fn canvases_run_once_in_order_even_on_a_cut() {
    let Some(mut desk) = Desk::new(None) else { return };
    let (gpu, renderer) = desk.parts();
    assert!(renderer.canvas(gpu, [0, 8]).is_err());
    let a = renderer.canvas(gpu, [64, 64]).unwrap();
    let b = renderer.canvas(gpu, [8, 8]).unwrap();
    let show = |image, side| card(rect(0.0, 0.0, side, side), Fill::image(image));
    assert!(renderer.draw_canvas(gpu, a, &[show(a, 64.0)]).is_err());
    renderer.draw_canvas(gpu, a, &[card(rect(0.0, 0.0, 64.0, 64.0), Fill::Ink(GREEN))]).unwrap();
    // Read the old A into B at a smaller mip, then put B and a blue stripe back into A.
    // A second execution would copy the stripe to B as well.
    let frame = Frame {
        camera: Camera::looking(Vec3::new(0.0, -3.0, 1.0), Vec3::ZERO, 0.4),
        cut: true,
        canvases: vec![
            Canvas { image: b, strokes: vec![show(a, 8.0)] },
            Canvas { image: a, strokes: vec![show(b, 64.0), card(rect(0.0, 0.0, 32.0, 64.0), Fill::Ink(BLUE))] },
        ],
        words: vec![show(a, 16.0), group(Place::moved(vec2(20.0, 0.0)), show(b, 16.0))],
        ..Default::default()
    };
    renderer.draw(gpu, &frame).unwrap();
    let shown = Shown { size: renderer.size(), pixels: renderer.read(gpu).unwrap() };
    shown.is(2, 8, [0, 0, 255, 255], 0);
    shown.is(13, 8, [0, 255, 0, 255], 0);
    shown.is(22, 8, [0, 255, 0, 255], 0);
}

#[test]
fn groups_turn_fade_and_cut() {
    let Some(mut desk) = Desk::new(None) else { return };
    // A bar that lies, turned upright around its middle.
    let turned = |stroke| group(Place::turned(vec2(50.0, 50.0), FRAC_PI_2, Vec2::ONE), stroke);
    let shown = desk.canvas([100, 100], &[turned(card(rect(20.0, 45.0, 60.0, 10.0), Fill::Ink(RED)))]);
    let red = [255, 0, 0, 255];
    (shown.is(50, 21, red, 0), shown.is(50, 78, red, 0), shown.is(25, 50, [0; 4], 0), shown.is(45, 50, red, 0), shown.is(44, 50, [0; 4], 1));

    // The clip turns along with its group, and a group in it stays inside of both.
    let clip = Place { clip: Some(Clip { rect: rect(20.0, 45.0, 60.0, 10.0), radii: [0.0; 4] }), ..Place::default() };
    let all = card(rect(0.0, 0.0, 100.0, 100.0), Fill::Ink(RED));
    let shown = desk.canvas([100, 100], &[turned(group(clip, all.clone()))]);
    (shown.is(50, 21, red, 0), shown.is(50, 18, [0; 4], 0), shown.is(42, 50, [0; 4], 0));
    let shown = desk.canvas([100, 100], &[group(Place::clipped(rect(0.0, 0.0, 100.0, 40.0)), turned(group(clip, all.clone())))]);
    (shown.is(50, 39, red, 0), shown.is(50, 40, [0; 4], 0), shown.is(42, 30, [0; 4], 0));

    // Round, also for what is no card.
    let round = Place { clip: Some(Clip { rect: rect(0.0, 0.0, 40.0, 40.0), radii: [20.0; 4] }), ..Place::default() };
    let shown = desk.canvas([40, 40], &[group(round, Stroke::Plain { rect: rect(0.0, 0.0, 40.0, 40.0), ink: RED })]);
    (shown.is(1, 1, [0; 4], 0), shown.is(20, 1, red, 0), shown.is(20, 20, red, 0));

    // A half in a half is a quarter, and red with a quarter of the light is 137.
    let shown = desk.canvas([10, 10], &[group(Place::faded(0.5), group(Place::faded(0.5), all))]);
    shown.is(5, 5, [137, 0, 0, 64], 1);

    // Twice as large around a point, and flat as paper seen from the side.
    let small = card(rect(48.0, 48.0, 4.0, 4.0), Fill::Ink(RED));
    let shown = desk.canvas([100, 100], &[group(Place::turned(vec2(50.0, 50.0), 0.0, Vec2::splat(4.0)), small.clone())]);
    (shown.is(42, 42, red, 0), shown.is(57, 57, red, 0), shown.is(41, 50, [0; 4], 0));
    let flat = desk.canvas([100, 100], &[group(Place::turned(vec2(50.0, 50.0), 0.0, vec2(0.0, 1.0)), small)]);
    assert!(flat.pixels.iter().all(|it| *it == 0));

    let shown = desk.canvas([40, 40], &[Stroke::line(vec2(0.0, 0.0), vec2(40.0, 40.0), 6.0, RED)]);
    (shown.is(20, 20, red, 0), shown.is(24, 16, [0; 4], 0), shown.is(21, 19, red, 0));
}

/// How much of each pixel these letters cover, worked out without the card.
fn painted(fonts: &mut Fonts, text: &str, font: FontId, em: f32, at: [i32; 2], size: [u32; 2]) -> Vec<u8> {
    let mut out = vec![0u8; (size[0] * size[1]) as usize];
    fonts.paint(text, font, em, |x, y, much| {
        let (x, y) = (x + at[0], y + at[1]);
        if (0..size[0] as i32).contains(&x) && (0..size[1] as i32).contains(&y) {
            let to = &mut out[(y as u32 * size[0] + x as u32) as usize];
            *to = (*to).max((much * 255.0).round() as u8);
        }
    });
    out
}

fn write(text: &str, font: FontId, em: f32, at: Vec2, ink: Ink) -> Stroke {
    Stroke::Write { text: text.into(), font, em, at, apart: 0.0, ink }
}

#[test]
fn letters_of_every_font_stand_where_the_processor_puts_them() {
    let Some(mut desk) = Desk::new(None) else { return };
    let (book, bold, mut fonts) = (desk.book, desk.bold, desk.fonts.clone());
    // One letter at a time: a row of them begins on quarters of pixels, which `paint` does not know.
    for (font, em, letter) in [(book, 40.0, "R"), (bold, 40.0, "R"), (book, 15.0, "g"), (bold, 340.0, "8")] {
        let size = [300, 300];
        let shown = desk.canvas(size, &[write(letter, font, em, vec2(20.0, 270.0), WHITE)]);
        let wanted = painted(&mut fonts, letter, font, em, [20, 270], size);
        let worst = shown.pixels.chunks_exact(4).zip(&wanted).map(|(one, two)| one[3].abs_diff(*two)).max().unwrap();
        assert!(worst <= 1 && wanted.contains(&255), "{letter} of {em} pixels is {worst} off");
    }

    // A font that comes later, by way of whoever lays out the words.
    let extra = fonts.add(fonts.bytes(bold).to_vec()).unwrap();
    desk.renderer().wear_fonts(fonts.clone());
    let shown = desk.canvas([100, 100], &[write("H", extra, 80.0, vec2(10.0, 80.0), GREEN)]);
    assert!(shown.pixels.chunks_exact(4).any(|it| it == [0, 255, 0, 255]));

    // Half a pixel further by a group is read between pixels: every edge gets softer and nothing is lost.
    let sum = |shown: &Shown| shown.pixels.chunks_exact(4).map(|it| u32::from(it[3])).sum::<u32>() as f32;
    let still = desk.canvas([200, 100], &[write("Hello", book, 40.0, vec2(20.0, 60.0), WHITE)]);
    let moved = desk.canvas([200, 100], &[group(Place::moved(vec2(0.0, 0.5)), write("Hello", book, 40.0, vec2(20.0, 60.0), WHITE))]);
    let large = desk.canvas(
        [400, 200],
        &[group(Place { turn: Affine2::from_scale(Vec2::splat(2.0)), ..Place::default() }, write("Hello", book, 40.0, vec2(20.0, 60.0), WHITE))],
    );
    assert!(still.pixels != moved.pixels);
    assert!((sum(&moved) / sum(&still) - 1.0).abs() < 0.01, "{} and {}", sum(&moved), sum(&still));
    assert!((sum(&large) / sum(&still) - 4.0).abs() < 0.08, "{} and {}", sum(&large), sum(&still));
}

#[test]
fn moving_text_by_a_fraction_filters_the_same_glyphs() {
    let Some(mut desk) = Desk::new(None) else { return };
    let book = desk.book;
    let letters = |x| write("Hello", book, 37.0, vec2(x, 50.0), WHITE);
    let size = [144, 64];
    let still = desk.canvas(size, &[letters(10.0)]);
    for step in [0.125, 0.5, 0.875] {
        let moved = desk.canvas(size, &[group(Place::moved(vec2(step, 0.0)), letters(10.0))]);
        let direct = desk.canvas(size, &[letters(10.0 + step)]);
        for y in 1..size[1] {
            for x in 1..size[0] {
                let left = f32::from(still.at(x - 1, y)[3]);
                let right = f32::from(still.at(x, y)[3]);
                let want = left * step + right * (1.0 - step);
                for frame in [&moved, &direct] {
                    assert!((f32::from(frame.at(x, y)[3]) - want).abs() <= 2.0, "at {x},{y} with {step} pixel shift");
                }
            }
        }
    }
}

#[test]
fn atlas_pages_are_reused_only_after_the_previous_canvas_has_read_them() {
    let Some(mut desk) = Desk::new(None) else { return };
    let (book, bold, mut fonts) = (desk.book, desk.bold, desk.fonts.clone());
    let (gpu, renderer) = desk.parts();
    let size = [128, 128];
    let mut jobs = Vec::new();
    for index in 0..2 {
        // Each W is wider and taller than half a page. Eight unique sizes pin more than the six cached pages.
        let mut strokes = vec![write("R", book, 100.0, vec2(10.0, 100.0), WHITE)];
        for i in 0..8 {
            strokes.push(write("W", bold, (1600 + index * 100 + i * 10) as f32, vec2(200.0, 200.0), RED));
        }
        jobs.push(Canvas { image: renderer.canvas(gpu, size).unwrap(), strokes });
    }
    let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 1.0), Vec3::ZERO, 0.4), canvases: jobs, ..Default::default() };
    renderer.draw(gpu, &frame).unwrap();
    let wanted = painted(&mut fonts, "R", book, 100.0, [10, 100], size);
    for job in &frame.canvases {
        let rgba = renderer.read_image(gpu, job.image).unwrap();
        assert!(rgba.chunks_exact(4).zip(&wanted).all(|(pixel, alpha)| pixel[3].abs_diff(*alpha) <= 1));
    }
}

#[test]
fn no_letter_is_left_out_when_all_pictures_with_letters_are_full() {
    let Some(mut desk) = Desk::new(None) else { return };
    let (book, mut fonts) = (desk.book, desk.fonts.clone());
    let size = [200, 200];
    // Far more letters of 200 pixels than fit, all in one picture and on top of each other. Of the last one nothing may miss.
    let many = |from: usize| -> Vec<Stroke> {
        let letters = (0..500).map(|it| ((b'!' + (it % 90) as u8) as char, 180.0 + (from + it / 90) as f32));
        let mut out: Vec<_> = letters.map(|(letter, em)| write(&letter.to_string(), book, em, vec2(20.0, 170.0), RED)).collect();
        out.push(card(rect(0.0, 0.0, 200.0, 200.0), Fill::Ink(BLUE)));
        out.push(write("&", book, 171.0 + from as f32 / 8.0, vec2(20.0, 170.0), WHITE));
        out
    };
    for from in 0..4 {
        let shown = desk.canvas(size, &many(from * 10));
        let wanted = painted(&mut fonts, "&", book, 171.0 + (from * 10) as f32 / 8.0, [20, 170], size);
        for (at, (one, two)) in shown.pixels.chunks_exact(4).zip(&wanted).enumerate() {
            assert!(*two != 255 || one == [255; 4], "round {from}: at {at} is {one:?}");
            assert!(*two != 0 || one == [0, 0, 255, 255], "round {from}: at {at} is {one:?}");
        }
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("heaven-strokes-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const STRIPES: &str = r#"
import stroke;

struct Stripes { float4 ink; float many; }

[shader("vertex")]
Corner vertex(uint corner : SV_VertexID, uint mark : SV_InstanceID) { return corner_of(corner, mark); }

[shader("fragment")]
float4 fragment(Corner corner) : SV_Target
{
    Stripes *it = (Stripes *)push.data;
    float2 at = place_of(corner);
    if (at.y > 0.5) return over_light(textures[push.pictures.y].SampleLevel(samplers[CLAMP], at, 0).rgb, share_of(corner));
    return over(it.ink.rgb, frac(at.x * it.many) < 0.5 ? share_of(corner) : 0);
}
"#;

#[test]
fn a_pass_of_somebody_else_is_a_stroke_like_any_other() {
    let folder = Folder::new("pass");
    std::fs::write(folder.0.join("stripes.slang"), STRIPES).unwrap();
    let Some(mut desk) = Desk::new(Some(&folder.0)) else { return };
    let green = desk.image([1, 1], &[0, 255, 0, 255]);
    let pass = {
        let (gpu, renderer) = desk.parts();
        let pass = renderer.pass(gpu, "stripes.slang").unwrap();
        assert_eq!(renderer.pass(gpu, "stripes.slang").unwrap(), pass);
        pass
    };
    let data: Arc<[u8]> = bytemuck::cast_slice(&[1.0f32, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 0.0]).into();
    let own = |rect| Stroke::Own { rect, pass, data: data.clone(), images: [None, Some(green), None, None] };
    let empty = [(0.0, 10.0), (10.0, 0.0), (-0.25, 10.0), (10.0, -0.25)].map(|(w, h)| own(rect(3.5, 3.5, w, h)));
    assert!(desk.canvas([16, 16], &empty).pixels.iter().all(|&it| it == 0));
    let under = card(rect(0.0, 0.0, 80.0, 40.0), Fill::Ink(BLUE));
    let over = card(rect(0.0, 0.0, 10.0, 40.0), Fill::Ink(WHITE));
    let all = [under, own(rect(0.0, 0.0, 80.0, 40.0)), over];
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    let check = |shown: &Shown, on: [u8; 4], off: [u8; 4]| {
        // In the order of the list, with its data and its picture.
        (shown.is(5, 5, [255; 4], 0), shown.is(15, 5, on, 0), shown.is(30, 5, off, 0), shown.is(50, 5, on, 0), shown.is(50, 30, [0, 255, 0, 255], 0));
    };
    check(&desk.canvas([80, 40], &all), red, blue);
    check(&desk.screen(all.to_vec(), Blending::Screen), red, blue);
    // Its group turns, fades and cuts it too.
    let place = Place { share: 0.5, ..Place::clipped(rect(0.0, 0.0, 12.0, 40.0)) };
    let shown = desk.canvas([80, 40], &[group(place, own(rect(0.0, 0.0, 80.0, 40.0)))]);
    (shown.is(5, 5, [188, 0, 0, 128], 1), shown.is(12, 5, [0; 4], 0));

    // Somebody changes the file while it runs.
    std::fs::write(folder.0.join("stripes.slang"), STRIPES.replace("< 0.5 ?", "> 0.5 ?")).unwrap();
    {
        let (gpu, renderer) = desk.parts();
        assert!(renderer.refresh(gpu).unwrap());
    }
    check(&desk.canvas([80, 40], &all), blue, red);
    desk.renderer().drop_image(green);
    desk.canvas([80, 40], &all).is(50, 30, blue, 0);
    {
        let (gpu, renderer) = desk.parts();
        assert!(renderer.pass(gpu, "nothing.slang").is_err());
    }
}

/// A square of two metres that stands up, with a whole picture on it.
fn board() -> Blobs {
    let points = [vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0)];
    let mut out = Writer::default();
    out.put("points", "f32x3", &points.map(|it| Vec3::new(it.x, 0.0, it.y)))
        .put("frames", "u32x2", &[pack::frame(Vec3::NEG_Y, Vec4::new(1.0, 0.0, 0.0, 1.0)); 4])
        .put("uv", "f32x2", &points.map(|it| [it.x / 2.0 + 0.5, 0.5 - it.y / 2.0]))
        .put("indices", "u32", &[0u32, 1, 2, 0, 2, 3]);
    let part = pack::MeshPart { slot: "all".into(), first: 0, count: 6, casts_shadow: true, ..Default::default() };
    let about = pack::Mesh { stamp: String::new(), parts: vec![part], min: [-1.0, 0.0, -1.0], max: [1.0, 0.0, 1.0], influences: 0, bones: vec![] };
    out.memory("mesh", &about).unwrap()
}

#[test]
fn the_next_moving_board_is_identical_with_and_without_a_pause() {
    use heaven_render::Base;
    let sequence = |pause| {
        let mut desk = Desk::new(None)?;
        let book = desk.book;
        let (gpu, renderer) = desk.parts();
        let paint = renderer.material(pack::Material {
            kind: "plain".into(),
            values: BTreeMap::from([("color".into(), vec![1.0, 0.1, 0.05]), ("glow_low".into(), vec![1.0]), ("glow_high".into(), vec![1.0])]),
            ..Default::default()
        });
        let shape = renderer.shape(gpu, "board", &board(), vec![paint]).unwrap();
        let thing = Thing { id: 1, shape, place: Affine3A::IDENTITY, materials: vec![], bend: None, seen: true, shadow: true, person: false };
        let mut frame = Frame { things: vec![thing], camera: Camera::looking(Vec3::NEG_Y * 5.0, Vec3::ZERO, 0.8), ..Default::default() };
        renderer.draw(gpu, &frame).unwrap();
        let before = renderer.read(gpu).unwrap();
        if pause {
            let mut keep = Frame { base: Base::Keep, ..Default::default() };
            for i in 0..5 {
                keep.words = vec![write("R", book, 50.0, vec2(20.0 + i as f32 * 36.0, 72.0), WHITE)];
                renderer.draw(gpu, &keep).unwrap();
            }
            keep.words.clear();
            renderer.draw(gpu, &keep).unwrap();
            assert_eq!(renderer.read(gpu).unwrap(), before);
        }
        frame.things[0].place = Affine3A::from_translation(Vec3::X * 0.3);
        renderer.draw(gpu, &frame).unwrap();
        let after = renderer.read(gpu).unwrap();
        assert_ne!(before, after);
        Some(after)
    };
    assert_eq!(sequence(true), sequence(false));
}

#[test]
fn a_canvas_hangs_on_a_wall_and_changes_there() {
    let Some(mut desk) = Desk::new(None) else { return };
    let (gpu, renderer) = desk.parts();
    let canvas = renderer.canvas(gpu, [512, 512]).unwrap();
    renderer.name_image("on the wall", canvas).unwrap();
    let paint = renderer.material(pack::Material {
        kind: "plain".into(),
        values: BTreeMap::from([
            ("color".into(), vec![1.0; 3]),
            ("specular".into(), vec![0.0]),
            ("glow_low".into(), vec![1.0]),
            ("glow_high".into(), vec![1.0]),
        ]),
        textures: BTreeMap::from([("color_map".into(), "on the wall".into())]),
        ..Default::default()
    });
    let shape = renderer.shape(gpu, "board", &board(), vec![paint]).unwrap();
    let thing = Thing { id: 1, shape, place: Affine3A::IDENTITY, materials: vec![], bend: None, seen: true, shadow: true, person: false };
    let camera = Camera::looking(Vec3::new(0.0, -5.0, 0.0), Vec3::ZERO, 0.5);
    let mut light = |left: Ink, right: Ink| {
        let strokes = vec![card(rect(0.0, 0.0, 256.0, 512.0), Fill::Ink(left)), card(rect(256.0, 0.0, 256.0, 512.0), Fill::Ink(right))];
        let frame = Frame { camera, things: vec![thing.clone()], canvases: vec![Canvas { image: canvas, strokes }], ..Default::default() };
        renderer.draw(gpu, &frame).unwrap();
        let light = renderer.read_light(gpu).unwrap();
        [100, 156].map(|x| Vec3::from_slice(&light[72 * 256 + x]))
    };
    let near = |found: Vec3, wanted: Vec3| assert!(found.distance(wanted) < 0.02, "{found} and not {wanted}");
    let [left, right] = light(RED, [0.0, 0.5, 0.0, 1.0]);
    // Half on a screen is 21 percent of the light.
    (near(left, Vec3::X), near(right, Vec3::Y * 0.214));
    let [left, right] = light(BLUE, RED);
    (near(left, Vec3::Z), near(right, Vec3::X));
}

/// `cargo test --release -p heaven-render --test strokes -- --ignored --nocapture`, with nothing else on the card.
#[test]
#[ignore = "measures time, so nothing else may use the card"]
fn two_hundred_marks_take_less_than_a_millisecond() {
    let Some(mut desk) = Desk::new(None) else { return };
    let (book, bold) = (desk.book, desk.bold);
    let photo = desk.image([512, 512], &[120, 90, 60, 255].repeat(512 * 512));
    let (gpu, renderer) = desk.parts();
    renderer.resize(gpu, [1920, 1080]).unwrap();
    let mut strokes = Vec::new();
    for it in 0..40 {
        let at = vec2(40.0 + (it % 8) as f32 * 230.0, 40.0 + (it / 8) as f32 * 200.0);
        let gradient = Gradient { angle: 1.0, stops: vec![(0.0, RED), (0.4, BLUE), (1.0, [0.0, 0.0, 0.0, 0.6])], mix: Mix::Screen };
        let area = Rect::new(at, at + vec2(220.0, 180.0));
        strokes.push(Stroke::Card { rect: area, radii: [18.0; 4], fill: Fill::Gradient(gradient), border: Some(Border { wide: 3.0, ink: WHITE }) });
        strokes.push(Stroke::Card { rect: Rect::new(at + 10.0, at + 70.0), radii: [30.0; 4], fill: Fill::image(photo), border: None });
        strokes.push(Stroke::line(at + vec2(12.0, 102.0), at + vec2(208.0, 102.0), 2.0, WHITE));
        strokes.push(write("4", bold, 80.0, at + vec2(90.0, 80.0), WHITE));
        strokes.push(group(Place { share: 0.8, ..Place::clipped(area) }, write("%", book, 30.0, at + vec2(20.0, 150.0), WHITE)));
    }
    assert_eq!(strokes.len(), 200);
    for blending in [Blending::Screen, Blending::Light] {
        let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 1.0), Vec3::ZERO, 0.4), words: strokes.clone(), blending, ..Default::default() };
        for round in 0..3 {
            let mut times = Vec::new();
            for number in 0..400 {
                let (_, timings) = renderer.draw(gpu, &frame).unwrap();
                times.extend(timings.iter().filter(|it| number >= 50 && it.name == "words").map(|it| it.ms));
            }
            assert!(times.len() >= 300, "only {} GPU timestamps", times.len());
            times.sort_by(f32::total_cmp);
            let (middle, late) = (times[times.len() / 2], times[times.len() * 99 / 100]);
            println!("{blending:?}, round {round}: {} pictures, p50 {middle:.3} ms, p99 {late:.3} ms, most {:.3} ms", times.len(), times[times.len() - 1]);
            assert!(late < 1.0, "p99 is {late} ms");
        }
    }
}
