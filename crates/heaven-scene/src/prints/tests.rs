use glam::vec3;
use heaven_anim::mannequin;

use super::*;

#[test]
fn whoever_stands_goes_to_the_ground_that_one_sees() {
    assert_eq!(over(0.041, 0.4), Some(0.041), "still at the height of runners that are off");
    assert_eq!(over(-0.02, 0.4), Some(-0.02));
    assert_eq!(over(0.2, 0.01), Some(0.0), "she kneels");
    assert_eq!(over(0.2, 0.3), None, "she jumps");
}

#[test]
fn a_body_at_rest_has_its_soles_on_the_ground() {
    let human = mannequin::human();
    let pads = pads(&human, 0.0);
    let soles: Vec<Lying> = pads.iter().filter(|it| it.sole.is_some()).map(|it| it.lies(&human.still)).collect();
    assert_eq!(soles.len(), 6);
    assert!(soles.iter().all(|it| it.at.z.abs() < 1e-3 && it.up.is_some_and(|up| up.z > 0.99)));
    assert!(pads.iter().filter(|it| it.sole.is_none()).all(|it| it.lies(&human.still).at.z > 0.02), "nothing else is near it");
}

#[test]
fn what_slides_leaves_one_furrow() {
    let half = vec2(0.045, 0.06);
    let press = |at: Vec3, deep: f32| {
        let print = Print { half, yaw: 0.0, oval: true };
        Contact { from: 0.0, seconds: 0.066, at, normal: Vec3::Z, impulse: Vec3::NEG_Z, print, slip: Vec3::NEG_Z * deep, comes: Some(1.0), source: 0 }
    };
    let looks = [0.0, 0.3, 0.6].map(|x| (Vec3::X * x, 0.05));
    let floor = |contacts: &[Contact]| {
        let mut bed = Bed::new(powder(), CELL).with(contacts);
        bed.at(1.0);
        (0..=60).map(|it| bed.high(vec2(it as f32 * 0.01, 0.0))).fold(f32::NEG_INFINITY, f32::max)
    };
    let apart: Vec<Contact> = looks.iter().map(|it| press(it.0, it.1)).collect();
    assert!(floor(&apart) > -0.01, "three prints have snow between them");
    let slid: Vec<Contact> =
        (0..3).flat_map(|it| furrow((it > 0).then(|| looks[it - 1]), looks[it], 0.5 * half.min_element())).map(|(_, at, deep)| press(at, deep)).collect();
    assert!(floor(&slid) < -0.04, "{}", floor(&slid));
    assert_eq!(furrow(Some((Vec3::X * -3.0, 0.05)), looks[0], 0.02).count(), 1, "a cut to another spot is no slide");
}

#[test]
fn snow_that_a_scene_brings_is_ground_while_it_is_there() {
    let folder = std::env::temp_dir().join(format!("heaven-brought-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // Two pictures in which it waits far below, and two in which it lies on the road.
    let rows = [-90000.0, -90000.0, 0.0, 0.0].map(|high: f32| [0.0, 0.0, high, 0.0, 0.0, 0.0, 1.0]);
    std::fs::write(folder.join("Prop.bin"), rows.as_flattened().iter().flat_map(|it| it.to_le_bytes()).collect::<Vec<_>>()).unwrap();
    let plan = serde_json::json!({
        "scene": "Lane", "key": "", "fps": 30, "frames": 3, "place": "Lane", "origin": [0, 0, 0], "yaw": 0, "beats": [], "cast": [], "sounds": [],
        "lamps": [], "props": [{"name": "Fresh_0", "mesh": "/Game/Lane/Meshes/Fresh", "material": "", "size": [1, 1, 1], "file": "Prop.bin", "frames": 4}]
    });
    std::fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
    let plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();

    let flat = |mesh: &str| {
        let high = if mesh.ends_with("Fresh") { 0.04 } else { 0.0 };
        Some(vec![[vec3(-2.0, -2.0, high), vec3(2.0, -2.0, high), vec3(0.0, 2.0, high)]])
    };
    let mut solids = Solids::new(Arc::new(flat));
    let bounds = (Vec3::splat(-2.0), Vec3::splat(2.0));
    solids.stand("/Game/Lane/Meshes/Road", glam::Affine3A::IDENTITY, bounds, false);
    let piece = solids.stand("/Game/Lane/Meshes/Fresh", glam::Affine3A::IDENTITY, bounds, true);
    solids.ready();
    let mut ground = Ground { name: "Lane".into(), solids, controls: Vec::new(), loose: Vec::new(), arranged: Vec::new(), start: None };
    let kinds =
        ["Road", "Fresh"].map(|name| Gives { ground: "packed_snow".into(), on: vec![name.into()], fixed: false, sinks: 0.01, deepest: 0.02, runners: 0.0 });
    let mut foot = |frame: usize| {
        let second = frame as f64 / 30.0;
        bring(&mut ground, &[Brought { thing: 0, piece }], &plan, &plan.at(second), &[], second);
        soft(&ground, &kinds, vec3(0.0, 0.0, 0.02)).map(|(high, kind)| ((high * 100.0).round(), kind))
    };
    assert_eq!([0, 1, 2, 3, 0].map(&mut foot), [Some((0.0, 0)), Some((0.0, 0)), Some((4.0, 1)), Some((4.0, 1)), Some((0.0, 0))]);
}

#[test]
fn a_print_lies_under_the_cap_of_a_sign() {
    let contacts: Vec<_> = [-4.0, -3.9].map(|z| (None, Contact { at: Vec3::Z * z, ..trodden(1)[0].1 })).into();
    let below = highest(&contacts) + UNDER;
    assert!(-3.5 < below && below < -1.0, "the snow beside it is ground, and the cap three metres up is not: {below}");
    assert!(highest(&[]) + UNDER < -1e9, "without a print nothing is");
}

/// Two people who tread around for so many beats of three seconds, ten times a second.
fn trodden(beats: usize) -> Vec<(Option<usize>, Contact)> {
    let step = |i: usize| {
        let (from, turn) = (i as f32 * 0.1, i as f32 * 0.37);
        let at = Vec3::new(turn.sin() * 1.5, turn.cos() * 0.9, 0.0);
        let print = Print { half: vec2(0.045, 0.06), yaw: turn, oval: true };
        let slip = Vec3::NEG_Z * 0.05;
        let contact = Contact { from, seconds: 0.066, at, normal: Vec3::Z, impulse: Vec3::NEG_Z * 0.5, print, slip, comes: Some(0.5), source: (i % 2) as u32 };
        (Some(i / 30), contact)
    };
    (0..beats * 30).map(step).collect()
}

/// Each tile has a number of its own whenever it is made, and that says nothing about how it lies.
fn squares(dents: &Dents) -> Vec<(glam::IVec2, Arc<[heaven_asset::Dent]>)> {
    dents.tiles.iter().map(|it| (it.first, it.dents.clone())).collect()
}

fn powder() -> heaven_asset::Ground {
    Grounds::read(include_str!("../../../../assets/grounds.json")).unwrap().find("powder_snow").unwrap()
}

#[test]
fn whoever_walks_by_himself_leaves_his_own_prints_and_not_the_staged_ones() {
    let press = |x: f32, source: u32| {
        let print = Print { half: vec2(0.045, 0.06), yaw: 0.0, oval: true };
        let (at, slip) = (vec3(x, 0.3, -2.0), Vec3::NEG_Z * 0.05);
        let contact = Contact { from: 0.0, seconds: 0.066, at, normal: Vec3::Z, impulse: Vec3::NEG_Z, print, slip, comes: Some(1.0), source: source * 64 };
        (Some(0), contact)
    };
    // Somebody else at X 0, the player where the staging has him walk at 1, and where its camera has him at 2.
    let contacts = vec![press(0.0, 1), press(1.0, 0), press(2.0, 0)];
    let mut kind = Kind {
        on: vec![7],
        kind: powder(),
        below: highest(&contacts) + UNDER,
        contacts,
        his: vec![false, true, false],
        others: None,
        names: Vec::new(),
        brought: Vec::new(),
        number: 1,
        trod: None,
        over: Over::default(),
    };
    // His own print at X 0.1, in the same tile as that of the other one, and one that is far from both.
    let mut own = Bed::new(powder(), CELL).with(&[press(0.1, 0).1, press(-3.0, 0).1]);
    let own = Laid { dents: own.at(1.0).tiles.clone(), below: 1.5 };
    let mut deep = |own: Option<&Laid>, walks: bool| {
        let soft = kind.lay(&[0], None, 1.0, Vec3::ZERO, own, walks);
        let high = |x: f32| {
            let square = (vec2(x, 0.3) / CELL).round().as_ivec2();
            let first = square.div_euclid(glam::IVec2::splat(TILE as i32)) * TILE as i32;
            let tiles: Vec<_> = soft.dents.tiles.iter().filter(|it| it.first == first).collect();
            assert!(tiles.len() < 2, "two patches would lie in one spot");
            tiles.first().map_or(0.0, |it| it.dents[((square.y - first.y) * TILE as i32 + square.x - first.x) as usize].high)
        };
        ([-3.0, 0.0, 0.1, 1.0, 2.0].map(|x| high(x) < -0.03), soft.below, soft.id, soft.on)
    };
    let staged = ([false, true, false, true, true], -1.0, 1, vec![7]);
    assert_eq!(deep(None, false), staged, "a film of the staging has all of its prints");
    assert_eq!(deep(Some(&own), true), ([true, true, true, false, true], 1.5, 1, vec![7]));
    assert_eq!(deep(None, false), staged, "and the next film has them again");
}

#[test]
fn a_new_beat_presses_only_what_it_brings_and_the_ground_lies_as_if_it_came_at_once() {
    let contacts = trodden(12);
    let mut trod = Trod::new(powder(), &contacts, &[0]);
    for beat in 0..12 {
        let way: Vec<usize> = (0..=beat).collect();
        let since = beat as f32 * 3.0;
        assert!(trod.leads_to(&way, since));
        assert_eq!(trod.go_on(&contacts, &way, Some(since)), if beat == 0 { 0 } else { 30 }, "beat {beat}");
        assert_eq!(trod.go_on(&contacts, &way, Some(since)), 0, "the next picture brings nothing");
        // A beat that waits for an answer goes back to its start.
        for second in [since + 0.5, since + 2.9, since + 0.1, since + 2.9] {
            assert!(trod.leads_to(&way, second));
            let mut once = Trod::new(powder(), &contacts, &way);
            assert!(squares(trod.bed.at(second)) == squares(once.bed.at(second)), "other prints at second {second}");
        }
    }
    assert!(!trod.leads_to(&(0..12).collect::<Vec<_>>(), 5.0), "what is forgotten has to be pressed anew");
    assert!(!trod.leads_to(&[0, 1, 5], 35.0), "another way leaves other prints");
}

#[test]
fn a_bridge_behind_all_beats_does_not_press_everything_again() {
    // Somebody leaves out two beats of twelve, over a bridge at the end of the strip on which she treads as well.
    let mut contacts = trodden(12);
    let bridge = trodden(13).split_off(360).into_iter().map(|it| (None, it.1));
    contacts.extend(bridge);
    let mut trod = Trod::new(powder(), &contacts, &[0]);
    for beat in 0..7 {
        trod.go_on(&contacts, &(0..=beat).collect::<Vec<_>>(), Some(beat as f32 * 3.0));
    }
    let mut way: Vec<usize> = (0..7).collect();
    for second in [36.0, 36.4] {
        assert!(trod.leads_to(&way, second));
        assert_eq!(trod.go_on(&contacts, &way, None), 0);
        trod.bed.at(second);
    }
    way.push(9);
    assert!(trod.leads_to(&way, 27.0), "the beat after the bridge lies in front of it");
    assert_eq!(trod.go_on(&contacts, &way, Some(27.0)), 30);
    for second in [27.0, 29.9] {
        let mut once = Trod::new(powder(), &contacts, &way);
        assert!(squares(trod.bed.at(second)) == squares(once.bed.at(second)), "other prints at second {second}");
    }
}

#[test]
fn the_ground_of_a_long_scene_stays_small() {
    let contacts = trodden(400);
    let mut trod = Trod::new(powder(), &contacts, &[0]);
    let mut way = Vec::new();
    let mut most = [[0; 2]; 2];
    for beat in 0..400 {
        way.push(beat);
        trod.go_on(&contacts, &way, Some(beat as f32 * 3.0));
        trod.bed.at(beat as f32 * 3.0 + 2.9);
        let half = &mut most[beat / 200];
        *half = std::array::from_fn(|it| half[it].max(trod.bed.keeps()[it]));
    }
    println!("contacts and snapshots in the first half and in the second: {most:?}");
    assert!(most[1][0] <= most[0][0] + 32 && most[1][1] <= 5, "{most:?}");
}

#[test]
fn a_place_says_what_gives_way() {
    let folder = std::env::temp_dir().join(format!("heaven-soft-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    assert!(Gives::open(&folder, "Hill").unwrap().is_empty());
    let powder = r#"{"ground": "powder_snow", "on": ["Ground"], "sinks": 0.05, "deepest": 0.08}"#;
    let trodden = r#"{"ground": "packed_snow", "on": ["Lane"], "sinks": 0.01, "deepest": 0.02}"#;
    std::fs::write(folder.join("Soft.json"), format!(r#"{{"Hill": {powder}, "Street": [{trodden}, {powder}]}}"#)).unwrap();
    let hill = Gives::open(&folder, "Hill").unwrap();
    assert_eq!((hill.len(), &hill[0].on, hill[0].deepest, hill[0].runners), (1, &vec!["Ground".to_owned()], 0.08, 0.0));
    let street: Vec<f32> = Gives::open(&folder, "Street").unwrap().iter().map(|it| it.sinks).collect();
    assert_eq!(street, [0.01, 0.05], "a place can have more than one kind");
    assert!(Gives::open(&folder, "Lake").unwrap().is_empty());
    let drifts = Gives { on: vec!["Drift*".into(), "Lane".into()], ..hill[0].clone() };
    assert_eq!(["Drift12", "Lane", "Lane2", "Roof"].map(|it| drifts.has(it)), [true, true, false, false]);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn prints_cache_roundtrip_is_exact() {
    let path = std::env::temp_dir().join(format!("heaven-prints-cache-{}.bin", std::process::id()));
    let sinks = vec![vec![0.0, 0.03, 0.05], vec![0.01]];
    let contacts = trodden(3);
    let his: Vec<bool> = (0..contacts.len()).map(|i| i % 2 == 0).collect();
    let kinds = vec![Kind {
        on: Vec::new(),
        kind: powder(),
        contacts: contacts.clone(),
        his: his.clone(),
        others: None,
        names: vec!["Ground".into()],
        brought: Vec::new(),
        number: NUMBER,
        below: 1.0,
        trod: None,
        over: Over::default(),
    }];
    save_prints_cache(&path, &sinks, &kinds).unwrap();
    let (got_sinks, got_kinds) = load_prints_cache(&path, 1).unwrap();
    assert_eq!(got_sinks, sinks);
    assert_eq!(got_kinds.len(), 1);
    assert_eq!(got_kinds[0].1, his);
    assert_eq!(got_kinds[0].0.len(), contacts.len());
    for ((wb, wc), (gb, gc)) in contacts.iter().zip(&got_kinds[0].0) {
        assert_eq!(wb, gb);
        assert_eq!(
            (wc.from, wc.seconds, wc.at, wc.normal, wc.impulse, wc.slip, wc.comes, wc.source),
            (gc.from, gc.seconds, gc.at, gc.normal, gc.impulse, gc.slip, gc.comes, gc.source)
        );
        assert_eq!((wc.print.half, wc.print.yaw, wc.print.oval), (gc.print.half, gc.print.yaw, gc.print.oval));
    }
    assert!(load_prints_cache(&path, 2).is_none());
    // Corrupt header with absurd counts must return None without attempting huge allocations.
    let mut corrupt = Vec::from(*PRINTS_CACHE_MAGIC);
    corrupt.extend_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(&path, &corrupt).unwrap();
    assert!(load_prints_cache(&path, 1).is_none());
    let _ = std::fs::remove_file(&path);
}
