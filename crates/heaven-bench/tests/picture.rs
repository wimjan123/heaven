//! One picture of a scene on a real card. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use glam::{Vec2, Vec3};
use heaven_asset::prop::Hull;
use heaven_bench::{
    case::Case,
    figure::Figure,
    stage::{Stage, lines, touched},
    view::{View, Way},
};
use heaven_render::{Firm, cores};

#[test]
fn a_hand_with_a_rod_is_in_the_middle_of_the_picture_and_well_lit() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let case = Case::open("pinch_from_box").unwrap();
    let size = [320, 240];
    let mut stage = Stage::open(&case.played, size, 32).unwrap();
    let shot = Way::of(&case.played, View::Hands, size).at(1.5);
    let picture = stage.draw(&case.played, &case.played.at(1.5), &shot).unwrap();
    let light = |x: u32, y: u32| picture.at(x, y).map(f32::from);
    let mut skin = 0;
    let mut burnt = 0;
    for (x, y) in (70..170).flat_map(|y| (90..230).map(move |x| (x, y))) {
        let [r, g, b] = light(x, y);
        // Skin is warmer than anything else here.
        skin += u32::from(r > 90.0 && r > g * 1.08 && g > b * 1.02);
        burnt += u32::from(r > 252.0 && g > 252.0 && b > 252.0);
    }
    // The same moment is the same picture, and another one is not.
    let again = stage.draw(&case.played, &case.played.at(1.5), &shot).unwrap();
    let later = stage.draw(&case.played, &case.played.at(1.2), &shot).unwrap();
    stage.close();
    assert!(skin > 2500, "only {skin} of 14000 pixels are skin");
    assert!(burnt < 200, "{burnt} pixels are burnt out");
    let apart = |other: &heaven_bench::paint::Picture| {
        picture.pixels.iter().zip(&other.pixels).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / picture.pixels.len() as f64
    };
    assert!(apart(&again) < 4.0 && apart(&later) > 2.0 * apart(&again), "{} and {}", apart(&again), apart(&later));
}

#[test]
fn ground_that_gives_way_shows_what_pressed_on_it() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let case = Case::open("prints").unwrap();
    let size = [320, 240];
    let second = 2.9;
    let shot = Way::of(&case.played, View::Side, size).at(second);
    let draw = |played: &heaven_clip::scene::Played| {
        let mut stage = Stage::open(played, size, 24).unwrap();
        let picture = stage.draw(played, &played.at(second), &shot).unwrap();
        stage.close();
        picture
    };
    let pressed = draw(&case.played);
    let untouched = draw(&heaven_clip::scene::Played { contacts: Vec::new(), ..case.played.clone() });
    let pixels = size[0] * size[1];
    let count = |of: &dyn Fn(u32, u32) -> bool| (0..pixels).filter(|it| of(it % size[0], it / size[0])).count();
    // Snow is bright, and without colour.
    let snow = count(&|x, y| untouched.at(x, y).iter().all(|it| *it > 130));
    let changed = count(&|x, y| pressed.at(x, y).iter().zip(untouched.at(x, y)).any(|(a, b)| a.abs_diff(b) > 40));
    assert!(snow > pixels as usize / 6, "only {snow} of {pixels} pixels are snow");
    assert!((pixels as usize / 200..pixels as usize / 4).contains(&changed), "{changed} of {pixels} pixels show that something pressed there");
}

/// Metres that a place is outside a hull. Worked out here by itself, and not as the shader does it.
fn off(hull: &Hull, at: Vec3) -> f32 {
    let two = |out: Vec2| out.max(Vec2::ZERO).length() + out.max_element().min(0.0);
    match hull {
        Hull::Box(half) => (at.abs() - *half).max(Vec3::ZERO).length() + (at.abs() - *half).max_element().min(0.0),
        Hull::Round(radius, half) => two(Vec2::new(at.truncate().length() - radius, at.z.abs() - half)),
        Hull::Pill(radius, half) => (at - Vec3::Z * at.z.clamp(-half, *half)).length() - radius,
        Hull::Ball(radius) => at.length() - radius,
        Hull::Tight(_) => panic!("none of these scenes has one"),
    }
}

/// How far a point of skin is beyond the side of a hull that one meets first on the way from inside the flesh.
fn beyond(it: &Firm, core: Vec3, skin: Vec3) -> f32 {
    let back = it.place.inverse();
    let (from, to) = (back.transform_point3(core), back.transform_point3(skin));
    if off(&it.hull, from) > from.distance(to) {
        return 0.0;
    }
    let Some(meets) = (0..=400).map(|k| from.lerp(to, k as f32 / 400.0)).find(|at| off(&it.hull, *at) <= 0.0) else { return 0.0 };
    let slope = |way: Vec3| off(&it.hull, meets + way * 1e-4) - off(&it.hull, meets - way * 1e-4);
    Vec3::new(slope(Vec3::X), slope(Vec3::Y), slope(Vec3::Z)).normalize_or_zero().dot(meets - to)
}

/// Flesh is thicker than the simple shapes that a grip is measured with. It once showed on the inside of a box of thin walls.
#[test]
fn no_skin_comes_through_what_a_hand_holds() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let moments = [("pinch_from_box", [0.25, 1.5, 3.25, 5.5]), ("drop_long", [0.29, 0.44, 0.58, 1.46]), ("flip_lid", [0.0, 0.69, 2.98, 4.58])];
    for (name, seconds) in moments {
        let case = Case::open(name).unwrap();
        let played = &case.played;
        let mut stage = Stage::open(played, [64, 64], 1).unwrap();
        let shot = Way::of(played, View::Whole, [64, 64]).at(0.0);
        let mut worst = [0.0f32; 2];
        for (who, person) in played.people.iter().enumerate() {
            let blobs = Figure::of(&person.human, person.marks).blobs(&person.human).unwrap();
            let inside = cores(&blobs, &lines(&person.human)).unwrap();
            let (joints, weights) = (blobs.get::<[u16; 4]>("joints").unwrap(), blobs.get::<[u16; 4]>("weights").unwrap());
            for second in seconds {
                let moment = played.at(second);
                let firm = touched(played, &moment, &person.human, person.marks, &moment.people[who]);
                let bones = Figure::matrices(&person.human, &moment.people[who]);
                let core = |index: usize| -> Vec3 {
                    let some = joints[index].iter().zip(&weights[index]).filter(|it| *it.1 > 0);
                    some.map(|(bone, share)| bones[usize::from(*bone)].transform_point3(inside[index]) * (f32::from(*share) / 65535.0)).sum()
                };
                for (flesh, worst) in [false, true].into_iter().zip(&mut worst) {
                    stage.flesh = flesh;
                    stage.draw(played, &moment, &shot).unwrap();
                    let skin = stage.skin(who).unwrap();
                    assert!(skin.iter().all(|it| it.is_finite()));
                    for it in &firm {
                        let (middle, reach) = (Vec3::from(it.place.translation), it.hull.half().length() + 0.02);
                        for (index, at) in skin.iter().enumerate().filter(|at| at.1.distance(middle) < reach) {
                            *worst = worst.max(beyond(it, core(index), *at));
                        }
                    }
                }
            }
        }
        stage.close();
        assert!(worst[0] > 0.0015, "{name} says nothing any more");
        assert!(worst[1] < 0.0003, "{name}: skin is {:.2} mm beyond what somebody holds", worst[1] * 1000.0);
    }
}
