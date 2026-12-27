//! Pieces of the wardrobe library on real people. Needs their raw bodies and the library, and passes without.

use std::path::PathBuf;

use glam::Vec3;
use heaven_asset::raw;
use heaven_bake::{
    Store, axes,
    wear::{Near, Stuff, Wears, around::TURN, art, edge::Place, ways},
};

fn store() -> Option<Store> {
    let home = PathBuf::from(std::env::var_os("HEAVEN_TEST_EXPORTS")?);
    let store = Store::new(&home);
    Some(match std::env::var_os("HEAVEN_OWN") {
        Some(own) => store.with_own(&PathBuf::from(own)),
        None => store,
    })
}

fn wears(piece: &str, layer: u32, close: bool) -> Wears {
    Wears {
        piece: piece.into(),
        layer,
        close,
        heel: None,
        stuff: vec![Stuff { part: "Cloth".into(), stretch: 0.15, thick: 0.0008, clear: false }],
        art: Vec::new(),
        edges: Vec::new(),
        along: false,
    }
}

/// The points of the cloth of a worn piece, with its triangles.
fn cloth(store: &Store, name: &str) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let file = store.raw(name).unwrap();
    let sewn = file.get::<u8>("sewn_on").unwrap();
    let points = file.get::<[f32; 3]>("points").unwrap().iter().map(|it| axes::point(*it)).collect();
    (points, file.get::<u32>("indices").unwrap().as_chunks::<3>().0.iter().filter(|t| t.iter().all(|k| sewn[*k as usize] == 0)).copied().collect())
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn one_file_fits_everybody_and_lies_over_what_is_below_it() {
    let Some(store) = store() else { return };
    let outfit = [wears("Shirt", 20, false), wears("Trousers", 30, true), wears("Waistcoat", 40, true)];
    if ["Skin"]
        .iter()
        .map(|it| format!("/Game/Pieces/{it}"))
        .chain(outfit.iter().map(|it| format!("/Game/Pieces/{0}/P_{0}", it.piece)))
        .any(|it| !store.raw_path(&it).exists())
    {
        return eprintln!("NOT TRIED: the wardrobe library was not sewn in HEAVEN_TEST_EXPORTS");
    }
    let mut tried = 0;
    for who in ["ActorA", "ActorB", "ActorC"] {
        let (body, face) = (format!("/Game/Reference/{who}/Body/SK_Fitting"), format!("/Game/Reference/{who}/Face/SKM_{who}_FaceMesh"));
        if !store.raw_path(&body).exists() || !store.raw_path(&face).exists() {
            continue;
        }
        tried += 1;
        let names = store.worn(who, &body, &face, &outfit).unwrap();
        assert_eq!(names, store.worn(who, &body, &face, &outfit).unwrap(), "the same outfit is the same files");
        let alone = store.worn(who, &body, &face, &outfit[..1]).unwrap();
        let [(shirt, under), (_, below), (over, triangles), (_, whole)] = [&names[0], &names[1], &names[2], &alone[0]].map(|it| cloth(&store, it));
        assert!(under.len() < whole.len() && !below.is_empty(), "what the waistcoat hides of the shirt is left out, and the file of the shirt is whole");
        // Nothing of the shirt that is left stands out of the waistcoat, away from its edges.
        let near = Near::new(&over, &ways(&over, &triangles), &triangles);
        let used: std::collections::BTreeSet<u32> = under.iter().flatten().copied().collect();
        let mut uses = std::collections::HashMap::new();
        triangles.iter().for_each(|t| [(0, 1), (1, 2), (2, 0)].iter().for_each(|(a, b)| *uses.entry([t[*a].min(t[*b]), t[*a].max(t[*b])]).or_insert(0) += 1));
        let rim: Vec<Vec3> = uses.into_iter().filter(|it| it.1 == 1).flat_map(|it| it.0).map(|k| over[k as usize]).collect();
        // A sleeve beside it faces the other way.
        let facing = ways(&shirt, &under);
        let out = used
            .iter()
            .filter(|k| near.closest(shirt[**k as usize], 0.02).is_some_and(|hit| hit.way.dot(facing[**k as usize]) > 0.3))
            .map(|k| shirt[*k as usize])
            .filter(|at| rim.iter().all(|it| it.distance(*at) > 0.015))
            .filter(|at| near.closest(*at, 0.02).is_some_and(|hit| hit.front > 0.002))
            .count();
        // Under the arms, where a sleeve begins, a few of them do.
        assert!(out * 100 < used.len(), "{out} of {} points of the shirt come out of the waistcoat of {who}", used.len());
        let about: raw::Cloth = store.raw(&names[2]).unwrap().header().unwrap();
        assert_eq!(about.sections.iter().map(|it| it.count / 3).sum::<u32>() as usize, store.raw(&names[2]).unwrap().get::<u32>("indices").unwrap().len() / 3);
    }
    if tried == 0 {
        eprintln!("NOT TRIED: nobody exported these bodies here");
    }
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn what_one_sees_through_hides_nothing_and_lace_ends_where_the_cloth_does() {
    let Some(store) = store() else { return };
    let of = |piece: &str, clear: bool, edges: Vec<Place>| {
        let mut it = wears(piece, 10, false);
        (it.stuff[0].clear, it.edges) = (clear, edges);
        it
    };
    let (body, face) = ("/Game/Reference/ActorA/Body/SK_Fitting", "/Game/Reference/ActorA/Face/SKM_ActorA_FaceMesh");
    if ["/Game/Pieces/Skin", "/Game/Pieces/Tights/P_Tights", "/Game/Pieces/Tee/P_Tee", body, face].iter().any(|it| !store.raw_path(it).exists()) {
        return eprintln!("NOT TRIED: the wardrobe library was not sewn in HEAVEN_TEST_EXPORTS");
    }
    let file = |it: Wears| store.raw(&store.worn("ActorA", body, face, &[it]).unwrap()[0]).unwrap();
    let hidden = |it: Wears| file(it).get::<u32>("covers").unwrap().len();
    assert!(hidden(of("Tights", false, Vec::new())) > 1000, "nobody sees skin under tights that are closed");
    assert_eq!(hidden(of("Tights", true, Vec::new())), 0, "and all of it under a net");

    // Around the leg the pattern is one whole turn, and no triangle is wider than a small part of it once the turn is taken off.
    let net = file(of("Tights", true, Vec::new()));
    let (lies, indices) = (net.get::<[f32; 2]>("uv1").unwrap(), net.get::<u32>("indices").unwrap());
    assert!(net.has("colors") && lies.iter().all(|it| it[0].abs() <= TURN / 2.0 + 1e-4));
    let wide = |t: &[u32; 3]| {
        let far = |a: u32, b: u32| {
            let it = (lies[a as usize][0] - lies[b as usize][0]) / TURN;
            (it - it.round()).abs()
        };
        far(t[0], t[1]).max(far(t[1], t[2])).max(far(t[2], t[0]))
    };
    let all = indices.as_chunks::<3>().0;
    let torn = all.iter().filter(|t| wide(t) > 0.12).count();
    assert!(torn * 200 < all.len(), "{torn} of {} triangles stretch the net over an eighth of the leg", all.len());

    // Lace lies behind the parts that were sewn, at both ends of the sleeves and around the hem.
    let laced = file(of("Tee", false, vec![Place::Cuffs, Place::Hem]));
    let (plain, about) = (file(of("Tee", false, Vec::new())), laced.header::<raw::Cloth>().unwrap());
    assert_eq!(about.sections.len(), plain.header::<raw::Cloth>().unwrap().sections.len() + 2);
    let at: Vec<Vec3> = laced.get::<[f32; 3]>("points").unwrap().iter().map(|it| axes::point(*it)).collect();
    let of = |section: &raw::Section| {
        laced.get::<u32>("indices").unwrap()[section.first as usize..(section.first + section.count) as usize]
            .iter()
            .map(|k| at[*k as usize])
            .collect::<Vec<_>>()
    };
    let [.., cuffs, hem] = &about.sections[..] else { panic!("it has no lace") };
    let (cuffs, hem) = (of(cuffs), of(hem));
    assert!(cuffs.iter().any(|it| it.x > 0.1) && cuffs.iter().any(|it| it.x < -0.1), "one on each arm");
    let lowest = |all: &[Vec3]| all.iter().map(|it| it.z).fold(f32::MAX, f32::min);
    let cloth =
        lowest(&plain.get::<[f32; 3]>("points").unwrap()[..plain.get::<[f32; 3]>("sewn").unwrap().len()].iter().map(|it| axes::point(*it)).collect::<Vec<_>>());
    assert!((0.01..0.04).contains(&(cloth - lowest(&hem))), "it hangs {} m below the hem", cloth - lowest(&hem));
}

/// A print on her back with lace along the hem: the drawing lies upright and keeps its size on a small and on a large woman.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn a_drawing_keeps_its_size_on_everybody_and_lace_goes_along_with_it() {
    let Some(store) = store() else { return };
    let place = art::Place { side: art::Side::Back, away: 0.1, hem: false, aside: 0.0, size: [0.26, 0.32], turn: 0.0 };
    let mut printed = wears("Tee", 10, false);
    (printed.art, printed.edges) = (vec![place], vec![Place::Hem]);
    let mut tried = 0;
    for who in ["ActorA", "ActorC", "ActorD"] {
        let (body, face) = (format!("/Game/Reference/{who}/Body/SK_Fitting"), format!("/Game/Reference/{who}/Face/SKM_{who}_FaceMesh"));
        if ["/Game/Pieces/Skin", "/Game/Pieces/Tee/P_Tee", &body, &face].iter().any(|it| !store.raw_path(it).exists()) {
            continue;
        }
        tried += 1;
        let plain = store.raw(&store.worn(who, &body, &face, &[wears("Tee", 10, false)]).unwrap()[0]).unwrap();
        let file = store.raw(&store.worn(who, &body, &face, std::slice::from_ref(&printed)).unwrap()[0]).unwrap();
        let (sections, before) = (file.header::<raw::Cloth>().unwrap().sections, plain.header::<raw::Cloth>().unwrap().sections);
        let [.., print, lace] = &sections[..] else { panic!("two more than the shirt has") };
        assert_eq!(sections.len(), before.len() + 2);
        assert!(lace.slot.ends_with("Hem") && print.count > 300);
        assert_eq!(
            sections[..before.len() + 1].iter().map(|it| it.count).sum::<u32>(),
            before.iter().map(|it| it.count).sum::<u32>(),
            "no triangle is lost or there twice"
        );
        let at: Vec<Vec3> = file.get::<[f32; 3]>("points").unwrap().iter().map(|it| axes::point(*it)).collect();
        let colors = file.get::<[u8; 4]>("colors").unwrap();
        assert_eq!(at.len(), colors.len());
        let on = |k: u32| {
            let [a, b, c, d] = colors[k as usize];
            glam::Vec2::new(f32::from(u16::from_le_bytes([a, b])), f32::from(u16::from_le_bytes([c, d]))) / 65535.0 - 0.5
        };
        let triangles = file.get::<u32>("indices").unwrap()[print.first as usize..(print.first + print.count) as usize].as_chunks::<3>().0;
        let (mut there, mut here, mut up, mut bent) = (0.0, 0.0, glam::Vec2::ZERO, 0.0);
        for t in triangles {
            let ([a, b, c], [p, q, r]) = (t.map(|k| at[k as usize]), t.map(on));
            let (real, flat) = ((b - a).cross(c - a).length() / 2.0, (q - p).perp_dot(r - p) / 2.0);
            (there, here) = (there + real, here + flat.abs());
            for (d, e) in [(b - a, q - p), (c - b, r - q), (a - c, p - r)] {
                up += e * d.z;
                bent += ((e.length() / d.length().max(1e-4)) - 1.0).abs() * real / 3.0;
            }
        }
        assert!((here / there - 1.0).abs() < 0.02, "{who}: {here} m2 of drawing on {there} m2 of cloth");
        assert!(bent / there < 0.03, "{who}: its lines are {:.1}% longer or shorter than they were drawn", bent / there * 100.0);
        assert!((up.x / up.y).abs() < 0.03, "{who}: it leans by {} on 1", up.x / up.y);
    }
    if tried == 0 {
        eprintln!("NOT TRIED: the wardrobe library was not sewn in HEAVEN_TEST_EXPORTS");
    }
}

/// A level stripe goes on where a sleeve or the back begins, and is as wide everywhere as it was drawn.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn a_level_stripe_meets_itself_at_every_seam() {
    let Some(store) = store() else { return };
    let (body, face) = ("/Game/Reference/ActorA/Body/SK_Fitting", "/Game/Reference/ActorA/Face/SKM_ActorA_FaceMesh");
    if ["/Game/Pieces/Skin", "/Game/Pieces/Tee/P_Tee", body, face].iter().any(|it| !store.raw_path(it).exists()) {
        return eprintln!("NOT TRIED: the wardrobe library was not sewn in HEAVEN_TEST_EXPORTS");
    }
    let file = |along: bool| store.raw(&store.worn("ActorA", body, face, &[Wears { along, ..wears("Tee", 10, false) }]).unwrap()[0]).unwrap();
    // The widest step from one side of a seam to the other, among points of the cloth that lie on each other.
    let step = |file: &heaven_asset::blob::Blobs| {
        let (sewn, on, lies) = (file.get::<[f32; 3]>("sewn").unwrap(), file.get::<u8>("sewn_on").unwrap(), file.get::<[f32; 2]>("uv1").unwrap());
        let mut spots: std::collections::HashMap<[i32; 3], [f32; 2]> = std::collections::HashMap::new();
        for ((at, on), lie) in sewn.iter().zip(on).zip(lies).filter(|it| *it.0.1 == 0) {
            let _ = on;
            let row = spots.entry(at.map(|it| (it * 1e5).round() as i32)).or_insert([lie[1]; 2]);
            *row = [row[0].min(lie[1]), row[1].max(lie[1])];
        }
        spots.values().map(|[low, high]| high - low).fold(0.0f32, f32::max)
    };
    let (plain, matched) = (file(false), file(true));
    assert!(step(&plain) > 0.5, "a sleeve counts from its own middle");
    assert!(step(&matched) < 1e-4, "it jumps {} m", step(&matched));
    // Away from the seams it climbs as the panel does. The first number says which panel.
    let (was, now, indices) = (plain.get::<[f32; 2]>("uv1").unwrap(), matched.get::<[f32; 2]>("uv1").unwrap(), plain.get::<u32>("indices").unwrap());
    let on = plain.get::<u8>("sewn_on").unwrap();
    let (mut off, mut all) = (0.0, 0.0);
    for t in indices.as_chunks::<3>().0.iter().filter(|t| t.iter().all(|k| on[*k as usize] == 0)) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].map(|(a, b)| (a as usize, b as usize)) {
            off += ((now[b][1] - now[a][1]) - (was[b][1] - was[a][1])).abs();
            all += (was[b][1] - was[a][1]).abs();
            assert!(((now[b][0] - now[a][0]) - (was[b][0] - was[a][0])).abs() < 1e-3, "no triangle lies on two panels");
        }
    }
    assert!(off / all < 0.12, "stripes are {:.0}% wider or narrower than they were drawn", off / all * 100.0);
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn a_sleeve_covers_the_armpit_on_a_dress_as_well_as_on_a_shirt() {
    let Some(store) = store() else { return };
    let body = "/Game/Reference/ActorD2/Body/SK_Fitting";
    let face = "/Game/Reference/ActorD2/Face/SKM_ActorD2_FaceMesh";
    if [body, face, "/Game/Pieces/Skin"].iter().any(|name| !store.raw_path(name).exists()) {
        return eprintln!("NOT TRIED: needs ActorD and the sewn library");
    }
    let bare = store.skin_under(body, face, &[]).unwrap();
    // In a sleeve the crease is covered, but the outer arm can still be seen through
    // an opening. The walk in test_worn checks what actually shows in motion.
    let crease = |at: Vec3| (0.18..0.26).contains(&at.x) && (1.26..1.34).contains(&at.z);
    let hand = |at: Vec3| at.x > 0.5;
    let count = |triangles: &[[u32; 3]], region: fn(Vec3) -> bool| triangles.iter().filter(|t| t.iter().all(|i| region(bare.points[*i as usize]))).count();
    assert!(count(&bare.triangles, hand) > 0);
    for (piece, layer) in [("Shirt", 20), ("LongDress", 32), ("ShirtDress", 32)] {
        if !store.raw_path(&format!("/Game/Pieces/{piece}/P_{piece}")).exists() {
            eprintln!("NOT TRIED: {piece} has not been sewn here");
            continue;
        }
        let files = store.worn("ActorD", body, face, &[wears(piece, layer, false)]).unwrap();
        let skin = store.skin_under(body, face, &files).unwrap();
        assert!(count(&skin.triangles, crease) < count(&bare.triangles, crease), "{piece} left the entire crease");
        assert_eq!(count(&skin.triangles, hand), count(&bare.triangles, hand), "{piece} cut her hand");
    }
}
