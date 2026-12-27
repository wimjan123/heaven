use glam::{Quat, Vec2, Vec3};
use heaven_anim::{
    BodyMass, Take, Touch,
    anatomy::{self, Limits},
    bed::Bed,
    mannequin, measure_with_mass, sink,
};

mod steps;
use steps::{grounds, late, people, stroll};

#[test]
fn each_sole_and_its_print_agree_while_standing_and_walking() {
    for h in people() {
        let body = BodyMass::of(&h, 60.0);
        for fps in [60.0, 30.0, 120.0] {
            let still = Take::new(h.skeleton.clone(), fps, vec![h.skeleton.rest(); fps as usize + 1]);
            for (gait, base) in [("still", still), ("walk", stroll().take(&h, 2, fps)), ("late", late().take(&h, 2, fps))] {
                let hard = measure_with_mass(&base, &h, &body);
                for name in ["powder_snow", "packed_snow", "dry_sand", "mud"] {
                    for boots in [false, true] {
                        let limits = if boots { Limits::default().in_boots(12.0, 6.0, 4.0) } else { Limits::default() };
                        let g = grounds().find(name).unwrap();
                        let mut take = base.clone();
                        let sunk = sink::feet(&mut take, &h, &body, &limits, &g, &|_| 0.0, 1);
                        let mut bed = Bed::new(g, 0.008).with(&sunk.contacts);
                        let mut gap = 0f32;
                        let mut inside = 0f32;
                        let mut angle = 0f32;
                        let quarter = (fps * 0.25).ceil() as usize;
                        for (i, p) in take.poses.iter().enumerate() {
                            let posed = h.place(p);
                            let time = i as f32 / fps;
                            bed.at(time);
                            for side in 0..2 {
                                angle = angle.max(limits.beyond_ankle(&anatomy::ankle(&h, &posed, side)));
                                let knee = anatomy::knee(&h, &posed, side);
                                assert!((limits.knee_bends[0]..=limits.knee_bends[1]).contains(&knee), "{name} {fps} {time} knee {knee}");
                                for (k, flag) in [Touch::HEEL[side], Touch::BALL[side]].into_iter().enumerate() {
                                    let a = h.sole(&posed, side)[k];
                                    let err = 1000.0 * (a.z - bed.high(a.truncate()));
                                    if i >= quarter && take.touches[i - quarter..=i].iter().all(|t| t.has(flag)) {
                                        gap = gap.max(err.abs());
                                    }
                                    inside = inside.max(-err);
                                }
                            }
                        }
                        if gait != "still" {
                            assert_eq!(sunk.contacts.len(), 4);
                            for c in &sunk.contacts {
                                if c.from > 0.0 {
                                    let centre = c.at.truncate();
                                    bed.at(c.from - 1.0 / fps);
                                    assert_eq!(bed.high(centre), 0.0);
                                    bed.at(c.from);
                                    assert_eq!(bed.high(centre), 0.0);
                                    bed.at(c.from + c.seconds.min(0.23) * 0.5);
                                    assert!((bed.high(centre) - c.slip.z * 0.5).abs() < 0.002);
                                }
                            }
                        }
                        let soft = measure_with_mass(&take, &h, &body);
                        assert!(gap <= 5.0 && inside <= 5.0);
                        assert!(angle < 0.001);
                        assert!(soft.slide[1] <= hard.slide[1] + 1.0);
                        assert!(soft.jump.0 <= hard.jump.0 * 1.2 + 0.001);
                        assert!(soft.zmp_out <= hard.zmp_out * 1.2 + 0.01);
                    }
                }
            }
        }
    }
}

#[test]
fn the_ends_of_a_board_rest_at_the_depths_they_pressed() {
    use heaven_anim::{
        Place,
        prop::{Parent, PropTrack, Props, Span},
    };
    use heaven_asset::{Contact, Print, Prop};
    use std::sync::Arc;
    let board = Arc::new(Prop::read(r#"{"weight":3,"solids":[{"hull":{"box":[0.05,0.64,0.01]}}]}"#).unwrap());
    for name in ["powder_snow", "packed_snow", "dry_sand", "mud"] {
        let ground = grounds().find(name).unwrap();
        for fps in [30., 60., 120.] {
            for offset in [0.0, 0.36, -0.43] {
                let initial = Place::new(Vec3::new(1.41, -0.61, 0.01), Quat::from_rotation_z(0.512));
                let at = initial.point(Vec3::new(0.0, offset, -0.01));
                let mut contacts = vec![Contact {
                    at,
                    from: 0.2,
                    seconds: 0.01,
                    impulse: Vec3::NEG_Z * 14.0,
                    comes: Some(4.0),
                    normal: Vec3::Z,
                    slip: Vec3::ZERO,
                    source: 0,
                    print: Print { half: Vec2::splat(0.03), yaw: 0.0, oval: false },
                }];
                let span = Span { parent: Parent::World, first: 0, places: vec![initial; fps as usize + 1] };
                let props = Props::new(vec![(board.clone(), PropTrack::new(fps, vec![span], vec![], vec![]).unwrap())]).unwrap();
                let settled = sink::things(&props, &mut contacts, &ground, &|_| 0.).unwrap();
                let frames = &settled.track(0).spans()[0].places;
                assert_eq!(frames[0], initial);
                let last = frames[fps as usize];
                assert_eq!(initial.at.truncate(), last.at.truncate());
                let heading = |p: Place| (p.turn * Vec3::Y).truncate().normalize();
                assert!(heading(last).distance(heading(initial)) < 1e-5);
                let mut bed = Bed::new(ground, 0.008).with(&contacts);
                bed.at(1.0);
                assert!(last.at.z < initial.at.z);
                assert!((last.turn * Vec3::Y).z * offset <= 0.0);
                for x in [-0.05, 0., 0.05] {
                    for y in [-0.64, 0.0, 0.64] {
                        let p = last.point(Vec3::new(x, y, -0.01));
                        let gap = p.z - bed.high(p.truncate());
                        assert!((-0.008..=0.005).contains(&gap), "{name} {fps} {offset} at {p:?} gap {gap}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_rigid_support_carries_one_foot_while_the_other_sinks() {
    for h in people() {
        let body = BodyMass::of(&h, 60.0);
        let limits = Limits::default().in_boots(12.0, 6.0, 4.0);
        for fixed in 0..2 {
            let g = grounds().find("powder_snow").unwrap();
            let mut take = Take::new(h.skeleton.clone(), 60.0, vec![h.skeleton.rest(); 61]);
            let support = |side, _, _| (side != fixed).then_some(0.0);
            let result = sink::feet_on(&mut take, &h, &body, &limits, &g, &support, 0);
            assert_eq!(result.contacts.len(), 1);
            let mut bed = Bed::new(g, 0.008).with(&result.contacts);
            bed.at(1.0);
            let p = h.place(&take.poses[60]);
            for side in 0..2 {
                let sole = h.sole(&p, side);
                let angle = limits.beyond_ankle(&anatomy::ankle(&h, &p, side));
                assert!(angle < 0.001);
                for at in sole {
                    let floor = if side == fixed { 0.0 } else { bed.high(at.truncate()) };
                    assert!((floor - at.z).abs() < 0.005, "fixed {fixed} side {side} at {at:?} floor {floor} limited {:?}", result.limited);
                }
            }
        }
    }
}

#[test]
fn a_cushion_waits_for_the_foot_to_lift_before_it_recovers() {
    let h = mannequin::human();
    let mut take = Take::new(h.skeleton.clone(), 60.0, vec![h.skeleton.rest(); 121]);
    let g = grounds().find("cushion").unwrap();
    let result = sink::feet(&mut take, &h, &BodyMass::of(&h, 60.0), &Limits::default(), &g, &|_| 0., 0);
    let mut bed = Bed::new(g, 0.008).with(&result.contacts);
    let at = h.sole(&h.place(&take.poses[60]), 0)[1];
    assert!(at.z < -0.02);
    for t in [0.0, 1.9, 0.9, 2.0] {
        bed.at(t);
        assert!((bed.high(at.truncate()) - at.z).abs() < 0.001);
    }
    bed.at(2. + 7. * g.returns.unwrap());
    assert!(bed.high(at.truncate()).abs() < 0.01 * at.z.abs());
}

#[test]
fn the_ground_carries_the_foot_early_if_it_cannot_come_back_out() {
    let h = mannequin::human();
    let mut take = Take::new(h.skeleton.clone(), 60.0, vec![h.skeleton.rest(); 61]);
    let g = heaven_asset::Ground { loose: 1.0, stiffens: 0.0, ..grounds().find("powder_snow").unwrap() };
    let result = sink::feet(&mut take, &h, &BodyMass::of(&h, 60.0), &Limits::default(), &g, &|_| 0., 0);
    assert_eq!(result.limited.len(), 2);
    for load in result.limited {
        assert!(load.short > 0.5);
        let at = h.sole(&h.place(&take.poses[60]), load.side)[1];
        assert!((at.z + g.loose - load.short).abs() < 0.005);
    }
}

const RATES: [f32; 4] = [24., 30., 60., 120.];

#[test]
fn the_heel_ball_and_edges_follow_the_hill_and_a_raised_heel_stays_raised() {
    let limits = Limits::default();
    for h in people() {
        let body = BodyMass::of(&h, 60.);
        for fps in RATES {
            for (grade, name) in [(Vec2::Y * 0.25, "powder_snow"), (Vec2::X * 0.2, "powder_snow"), (Vec2::ZERO, "powder_snow"), (Vec2::ZERO, "dry_sand")] {
                let ground = grounds().find(name).unwrap();
                let toes = grade == Vec2::ZERO;
                let under = |p: Vec2| grade.dot(p);
                let mut pose = h.skeleton.rest();
                let mut posed = h.place(&pose);
                let pitch = if toes { 0.30 } else { grade.y.atan() };
                for side in 0..2 {
                    let ankle = h.leg[side].end;
                    h.stand(&mut pose, &posed, ankle, Quat::from_rotation_x(pitch) * posed.bone(ankle).turn);
                    pose.place(&h.skeleton, &mut posed);
                }
                let [heel, ball] = h.sole(&posed, 0);
                h.shift(&mut pose, Vec3::Z * (grade.y * ball.y - ball.z));
                let count = fps as usize + 1;
                let mut take = Take::new(h.skeleton.clone(), fps, vec![pose; count]);
                take.touches = vec![if toes { Touch(Touch::BALL[0].0 | Touch::BALL[1].0) } else { Touch(15) }; count];
                let sunk = sink::feet(&mut take, &h, &body, &limits, &ground, &under, 1);
                assert_eq!(sunk.contacts.len(), 2);
                assert!(sunk.contacts.iter().all(heaven_asset::Contact::is_sane));
                let mut bed = Bed::new(ground, 0.008).with(&sunk.contacts);
                for (i, p) in take.poses.iter().enumerate() {
                    let posed = h.place(p);
                    bed.at(i as f32 / fps);
                    for (side, shoe) in heaven_anim::repair::shoes(&posed, &h, 0.).iter().enumerate() {
                        assert!(limits.beyond_ankle(&anatomy::ankle(&h, &posed, side)) < 0.001);
                        if toes {
                            assert!(((shoe[1].z - shoe[2].z) - (heel.z - ball.z)).abs() < 0.001);
                            assert!(!take.touches[i].has(Touch::HEEL[side]));
                        } else {
                            assert!(take.touches[i].has(Touch::HEEL[side]), "{fps} {grade} frame {i} side {side}");
                        }
                        for k in [1, 2, 4, 5, 6, 7] {
                            if toes && matches!(k, 1 | 4 | 5) {
                                continue;
                            }
                            let p = shoe[k];
                            let gap = p.z - under(p.truncate()) - bed.high(p.truncate());
                            assert!(gap.abs() < 0.003, "{fps} {grade} frame {i} side {side} spot {k} gap {gap}");
                        }
                    }
                }
            }
        }
    }
}

mod things {
    use super::*;
    use heaven_anim::{
        Place,
        prop::{Parent, PropTrack, Props, Span},
    };
    use heaven_asset::{Contact, Print, Prop};
    use std::sync::Arc;

    fn block(half: Vec3, weight: f32, fps: f32, at: impl Fn(f32) -> Place) -> (Arc<Prop>, PropTrack) {
        let sheet = Prop::read(&format!(r#"{{"weight":{weight},"solids":[{{"hull":{{"box":{:?}}}}}]}}"#, half.to_array())).unwrap();
        let places = (0..=fps as usize).map(|i| at(i as f32 / fps)).collect();
        let span = Span { parent: Parent::World, first: 0, places };
        (Arc::new(sheet), PropTrack::new(fps, vec![span], vec![], vec![]).unwrap())
    }

    fn strike(source: u32, at: Vec3, from: f32) -> Contact {
        Contact {
            source,
            at,
            from,
            seconds: 0.01,
            impulse: Vec3::NEG_Z * 14.,
            comes: Some(4.),
            normal: Vec3::Z,
            slip: Vec3::ZERO,
            print: Print { half: Vec2::splat(0.03), yaw: 0., oval: false },
        }
    }

    #[test]
    fn a_board_holds_a_cushion_down_until_it_is_removed() {
        let g = grounds().find("cushion").unwrap();
        for fps in RATES {
            let at = Place::new(Vec3::Z * 0.01, Quat::IDENTITY);
            let props = Props::new(vec![block(Vec3::new(0.05, 0.64, 0.01), 3., fps, |_| at)]).unwrap();
            let mut contacts = vec![strike(0, Vec3::NEG_Y * 0.36, 0.2)];
            let result = sink::things(&props, &mut contacts, &g, &|_| 0.).unwrap();
            let mut bed = Bed::new(g, 0.008).with(&contacts);
            for (i, p) in result.track(0).spans()[0].places.iter().enumerate() {
                bed.at(i as f32 / fps);
                for y in [-0.64, 0., 0.64] {
                    let spot = p.point(Vec3::new(0., y, -0.01));
                    assert!((bed.high(spot.truncate()) - spot.z).abs() < 0.002, "{fps} {i} {spot}");
                }
            }
            assert!(bed.high(Vec2::ZERO) < -0.02);
            bed.at(1. + 7. * g.returns.unwrap());
            assert!(bed.high(Vec2::ZERO).abs() < 0.001);
        }
    }

    #[test]
    fn stacked_blocks_sink_together_even_on_a_thin_support() {
        let snow = grounds().find("powder_snow").unwrap();
        for fps in RATES {
            for h in [0.004, 0.03] {
                let lower = block(Vec3::new(0.1, 0.1, h), 5., fps, |_| Place::new(Vec3::Z * h, Quat::IDENTITY));
                let upper = block(Vec3::new(0.06, 0.06, 0.03), 3., fps, |_| Place::new(Vec3::Z * (2. * h + 0.03), Quat::IDENTITY));
                let props = Props::new(vec![upper, lower]).unwrap();
                let mut contacts = vec![strike(1, Vec3::X * 0.05, 0.2), strike(0, Vec3::Z * (2. * h), 0.5)];
                let solved = sink::things(&props, &mut contacts, &snow, &|_| 0.).unwrap();
                assert_eq!(contacts.len(), 1);
                assert_eq!(contacts[0].source, 1);
                for (upper, lower) in solved.track(0).spans()[0].places.iter().zip(&solved.track(1).spans()[0].places) {
                    assert!(upper.point(Vec3::NEG_Z * 0.03).distance(lower.point(Vec3::Z * h)) < 0.0001);
                }
                assert!(solved.track(1).local(1.).at.z < h - 0.01);
            }
        }
    }

    #[test]
    fn a_small_cube_reaches_an_earlier_print_but_a_wide_one_bridges_it() {
        let snow = grounds().find("powder_snow").unwrap();
        for fps in RATES {
            for width in [0.03, 0.16] {
                let at = Vec3::NEG_Y * 0.35;
                let cube = block(Vec3::new(width, 0.03, 0.03), 0.2, fps, |t| Place::new(at + Vec3::Z * (0.03 + (0.5 - t).max(0.)), Quat::IDENTITY));
                let props = Props::new(vec![cube]).unwrap();
                let foot = Contact {
                    slip: Vec3::NEG_Z * 0.095,
                    seconds: 0.25,
                    print: Print { half: Vec2::new(0.06, 0.14), yaw: 0., oval: false },
                    ..strike(99, at, 0.)
                };
                let mut contacts = vec![foot, Contact { impulse: Vec3::NEG_Z * 0.5, comes: Some(2.), ..strike(0, at + Vec3::Y * 0.02, 0.5) }];
                let solved = sink::things(&props, &mut contacts, &snow, &|_| 0.).unwrap();
                let bottom = solved.track(0).local(1.).at.z - 0.03;
                let mut bed = Bed::new(snow, 0.008).with(&contacts);
                bed.at(1.);
                let floor = bed.high(at.truncate());
                assert!((floor + 0.095).abs() < 0.001);
                if width < 0.06 {
                    assert!((bottom - floor).abs() < 0.001);
                } else {
                    assert!(bottom > floor + 0.05);
                }
            }
        }
    }

    #[test]
    fn an_earlier_bounce_stays_where_it_was() {
        let snow = grounds().find("powder_snow").unwrap();
        for fps in RATES {
            let arc = |t: f32| {
                let u = ((t - 0.2) / 0.4).clamp(0., 1.);
                Place::new(Vec3::new(0.5 * u, 0., 0.05 + 1.2 * u * (1. - u)), Quat::IDENTITY)
            };
            let props = Props::new(vec![block(Vec3::splat(0.05), 2., fps, arc)]).unwrap();
            let bounce = strike(0, Vec3::ZERO, 0.2);
            let mut alone = vec![bounce];
            let untouched = sink::things(&props, &mut alone, &snow, &|_| 0.).unwrap();
            assert_eq!(alone, [bounce]);
            assert_eq!(untouched.track(0).spans()[0].places, props.track(0).spans()[0].places);
            let mut contacts = vec![bounce, Contact { comes: Some(0.), ..strike(0, Vec3::X * 0.5, 0.6) }];
            let solved = sink::things(&props, &mut contacts, &snow, &|_| 0.).unwrap();
            assert_eq!(contacts[0], bounce);
            for (i, p) in solved.track(0).spans()[0].places.iter().enumerate() {
                let t = i as f32 / fps;
                if t < 0.6 {
                    assert_eq!(*p, arc(t));
                }
            }
            assert!(solved.track(0).local(1.).at.z < 0.05);
        }
    }

    #[test]
    fn a_board_with_its_local_y_up_tilts_without_spinning() {
        let snow = grounds().find("powder_snow").unwrap();
        for fps in RATES {
            let initial = Place::new(Vec3::Z * 0.01, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
            let props = Props::new(vec![block(Vec3::new(0.05, 0.01, 0.64), 3., fps, |_| initial)]).unwrap();
            let mut contacts = vec![strike(0, Vec3::NEG_Y * 0.36, 0.2)];
            let solved = sink::things(&props, &mut contacts, &snow, &|_| 0.).unwrap();
            let last = solved.track(0).local(1.);
            assert!(initial.turn.angle_between(last.turn) < 0.16);
            assert!((last.turn * Vec3::Z).z < -0.001);
            assert!((last.turn * Vec3::Z).truncate().normalize().distance(Vec2::NEG_Y) < 1e-5);
        }
    }
}

#[test]
fn the_ball_or_an_edge_on_a_stair_holds_the_whole_foot_up() {
    let h = mannequin::human();
    let snow = grounds().find("powder_snow").unwrap();
    let mut pose = h.skeleton.rest();
    h.shift(&mut pose, Vec3::Z * 0.18);
    let shoes = heaven_anim::repair::shoes(&h.place(&pose), &h, 0.);
    for fps in RATES {
        for spot in [1, 2, 4, 7] {
            let count = fps as usize + 1;
            let mut take = Take::new(h.skeleton.clone(), fps, vec![pose.clone(); count]);
            take.touches = vec![Touch(15); count];
            let floor = |side: usize, _, p: Vec2| (p.distance(shoes[side][spot].truncate()) > 0.005).then_some(0.);
            let sunk = sink::feet_on(&mut take, &h, &BodyMass::of(&h, 60.), &Limits::default(), &snow, &floor, 0);
            assert!(sunk.contacts.is_empty());
            for p in &take.poses {
                assert_eq!(p.bones(), pose.bones());
            }
        }
    }
}

#[test]
fn a_light_foot_finds_the_deep_print_even_when_listed_first() {
    let h = mannequin::human();
    let snow = grounds().find("powder_snow").unwrap();
    let limits = Limits::default();
    let heavy = BodyMass::of(&h, 90.);
    let light = BodyMass::of(&h, 45.);
    for fps in RATES {
        let mut walk = stroll().take(&h, 2, fps);
        let print = sink::feet(&mut walk.clone(), &h, &heavy, &limits, &snow, &|_| 0., 1).contacts[0];
        let mut pose = h.skeleton.rest();
        h.shift(&mut pose, (print.at - h.sole(&h.still, 0)[1]).with_z(0.));
        let count = (fps * 2.) as usize + 1;
        let mut still = Take::new(h.skeleton.clone(), fps, vec![pose; count]);
        still.touches = vec![Touch(15); count];
        let mut people = [
            sink::Footing { take: &mut still, human: &h, body: &light, limits: &limits, source: 2 },
            sink::Footing { take: &mut walk, human: &h, body: &heavy, limits: &limits, source: 1 },
        ];
        let solved = sink::feet_together(&mut people, &snow, &|_, _, _, _| Some(0.));
        let contacts: Vec<_> = solved.into_iter().flat_map(|it| it.contacts).collect();
        let mut bed = Bed::new(snow, 0.008).with(&contacts);
        for (i, p) in still.poses.iter().enumerate().skip((0.25 * fps).ceil() as usize) {
            bed.at(i as f32 / fps);
            let [heel, ball] = h.sole(&h.place(p), 0);
            assert!(ball.z < -0.07, "{fps} {ball}");
            for pad in [heel, ball] {
                let gap = pad.z - bed.high(pad.truncate());
                assert!(gap.abs() < 0.005, "{fps} {i} {pad} gap {gap}");
            }
        }
    }
}
