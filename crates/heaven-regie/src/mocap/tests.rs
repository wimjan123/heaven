//! A whole recording with a phone and a browser that are made up here.

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::atomic::{AtomicBool, Ordering},
};

use heaven_clip::{Controls, Source as Motion};
use md5::{Digest, Md5};
use serde_json::{Value, json};

use super::*;

const NAMES: [&str; 3] = ["CTRL_expressions_jawOpen", "CTRL_expressions_eyeBlinkL", "CTRL_expressions_mouthCornerPullL"];
const FILM: &[u8] = b"the film of the phone";

fn exactly(from: &mut impl Read, count: usize) -> Option<Vec<u8>> {
    let mut out = vec![0; count];
    from.read_exact(&mut out).ok()?;
    Some(out)
}

/// Answers like Live Link Face does, and sends a jaw that opens and shuts.
fn phone() -> String {
    let (control, export) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap());
    let (address, files) = (control.local_addr().unwrap().to_string(), export.local_addr().unwrap().port());
    thread::spawn(move || {
        for mut stream in export.incoming().flatten() {
            let head = exactly(&mut stream, 12 + 4).unwrap();
            assert!(head.starts_with(b"CPSEXPORT\0\x01\0"));
            let mut names = Vec::new();
            for _ in 0..2 {
                let long = u16::from_le_bytes(exactly(&mut stream, 2).unwrap().try_into().unwrap());
                names.push(String::from_utf8(exactly(&mut stream, usize::from(long)).unwrap()).unwrap());
            }
            exactly(&mut stream, 8).unwrap();
            assert_eq!(names, ["Hall_1", "Hall_1.mov"]);
            stream.write_all(&head).unwrap();
            stream.write_all(&[0]).unwrap();
            stream.write_all(&(FILM.len() as u64).to_le_bytes()).unwrap();
            stream.write_all(FILM).unwrap();
            stream.write_all(&Md5::digest(FILM)).unwrap();
        }
    });
    thread::spawn(move || {
        let (mut stream, _) = control.accept().unwrap();
        let ends = Arc::new(AtomicBool::new(false));
        let mut records = false;
        while let Some(head) = exactly(&mut stream, 13 + 4) {
            let long = u32::from_le_bytes(head[13..].try_into().unwrap());
            let asked: Value = serde_json::from_slice(&exactly(&mut stream, long as usize).unwrap()).unwrap();
            let path = asked["addressPath"].as_str().unwrap();
            let body = match path {
                "/session/start" => json!({ "sessionId": "s" }),
                "/information" => json!({ "exportPort": files }),
                "/state" => json!({ "isRecording": records, "platformState": { "batteryLevel": 0.5, "thermalState": "nominal" } }),
                "/stream/subjects" => {
                    json!({ "subjects": [{ "id": "one", "name": "Phone", "animationMetadata": { "type": "mha", "version": 1, "controls": NAMES } }] })
                }
                "/stream/start" => {
                    let (port, over) = (asked["body"]["streamPort"].as_u64().unwrap() as u16, ends.clone());
                    thread::spawn(move || {
                        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
                        let began = Instant::now();
                        for frame in 0.. {
                            if over.load(Ordering::Relaxed) {
                                return;
                            }
                            // On a busy computer they come late, but all of them come.
                            thread::sleep(Duration::from_micros(16_667 * frame as u64).saturating_sub(began.elapsed()));
                            let jaw = 0.5 + 0.5 * (frame as f32 / 10.0).sin();
                            let packet = livelink::tests::asked_packet("one", frame, &[jaw, 0.0, 0.2], [30.0, 0.0, 0.0]);
                            let _ = socket.send_to(&packet, ("127.0.0.1", port));
                        }
                    });
                    json!({})
                }
                "/take/record/start" => {
                    records = true;
                    assert_eq!(asked["body"]["slateName"], "Hall");
                    json!({})
                }
                "/take/record/stop" => {
                    records = false;
                    json!({ "name": "Hall_1" })
                }
                "/take/metadata" => json!({ "takes": [{ "name": "Hall_1", "files": [{ "name": "Hall_1.mov", "length": FILM.len() }] }] }),
                _ => json!({}),
            };
            // Something that it tells by itself comes in between.
            for answer in [
                json!({ "type": "update", "addressPath": "/take/added" }),
                json!({ "type": "response", "transactionId": asked["transactionId"], "addressPath": path, "body": body }),
            ] {
                let text = answer.to_string();
                let mut packet = b"CPSCONTROL\0\x01\0".to_vec();
                packet.extend((text.len() as u32).to_le_bytes());
                packet.extend(text.as_bytes());
                if stream.write_all(&packet).is_err() {
                    break;
                }
            }
        }
        ends.store(true, Ordering::Relaxed);
    });
    address
}

/// One question to the page of a camera.
fn ask(url: &str, path: &str, body: Option<&[u8]>) -> (u16, Vec<u8>) {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, base) = rest.split_once('/').unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    let method = if body.is_some() { "POST" } else { "GET" };
    let body = body.unwrap_or_default();
    write!(stream, "{method} /{base}{path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
    stream.write_all(body).unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).unwrap();
    let head = out.windows(4).position(|it| it == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&out[..head]).split(' ').nth(1).unwrap().parse().unwrap();
    (status, out[head + 4..].to_vec())
}

fn told(url: &str, path: &str) -> Value {
    serde_json::from_slice(&ask(url, path, None).1).unwrap()
}

fn folder(name: &str) -> PathBuf {
    let out = std::env::temp_dir().join(format!("heaven-regie-mocap-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    out
}

fn until(mocap: &mut Mocap, what: &str, mut done: impl FnMut(&mut Mocap, &[News]) -> bool) {
    let begin = Instant::now();
    loop {
        let news = mocap.poll();
        if done(mocap, &news) {
            return;
        }
        assert!(begin.elapsed() < Duration::from_secs(20), "waits for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// The smallest picture that a browser could send: grey, 8 by 8.
fn picture() -> Vec<u8> {
    let mut out = vec![0xff, 0xd8, 0xff, 0xdb, 0, 67, 0];
    out.extend([1; 64]);
    out.extend([0xff, 0xc0, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
    out.extend([0xff, 0xc4, 0, 20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend([0xff, 0xc4, 0, 20, 0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend([0xff, 0xda, 0, 8, 1, 1, 0, 0, 63, 0, 0x3f, 0xff, 0xd9]);
    out
}

#[test]
fn a_recording_of_everything_at_once() {
    let home = folder("whole");
    let mut mocap = Mocap::new(home.clone());
    mocap.address = Some(phone());
    mocap.begin(Some(0), false);
    until(&mut mocap, "a face", |it, _| it.face().is_some() && it.rest.is_some() && it.status().battery == Some(0.5));

    // A browser comes by, and only the page with the key gets an answer.
    let url = mocap.web().unwrap().address().url().unwrap().to_owned();
    let key = url.trim_end_matches('/').rsplit('/').next().unwrap();
    assert_eq!(ask(&url.replace(key, "guess"), "", None).0, 404);
    assert!(String::from_utf8(ask(&url, "", None).1).unwrap().contains("Regie camera"));
    assert_eq!(ask(&url, "picture?me=a", Some(&picture())).0, 409, "nobody said hello yet");
    assert_eq!(ask(&url, "hello?me=a", Some(b"")).0, 200);
    assert_eq!(ask(&url, "picture?me=a", Some(&picture())).0, 200);
    assert_eq!(ask(&url, "picture?me=a", Some(b"no picture")).0, 400);
    assert_eq!(mocap.web().unwrap().size(), Some([8, 8]));

    let piece =
        Piece { game: "Sample".into(), scene: "Hall".into(), plan: "one".into(), fps: 30, begin: 60, end: Some(80), along: true, who: Some("A".into()) };
    mocap.record(piece);
    assert_eq!(mocap.counts(), Some(3));
    until(&mut mocap, "the run", |_, _| {
        ask(&url, "picture?me=a", Some(&picture()));
        told(&url, "state?version=0&me=a")["run"].is_string()
    });
    let run = told(&url, "state?version=0&me=a")["run"].as_str().unwrap().to_owned();
    let begins = told(&url, "clock")["now"].as_f64().unwrap();
    assert_eq!(ask(&url, &format!("take/{run}/0?kind=webm"), Some(b"first ")).0, 200);
    // Zero waits for a camera that does not film yet, and no longer.
    until(&mut mocap, "the count", |it, _| it.counts() == Some(1));
    let held = Instant::now();
    until(&mut mocap, "a while", |it, news| {
        assert!(it.is_busy() && !news.contains(&News::Begins));
        held.elapsed() > Duration::from_millis(1500)
    });
    assert_eq!(ask(&url, &format!("take/{run}/rolls"), Some(b"")).0, 200);
    until(&mut mocap, "zero", |_, news| news.contains(&News::Begins));
    // The same part again changes nothing, and a hole in it is refused.
    assert_eq!(ask(&url, &format!("take/{run}/0?kind=webm"), Some(b"first ")).0, 200);
    assert_eq!(ask(&url, &format!("take/{run}/2?kind=webm"), Some(b"later")).0, 400);
    assert_eq!(ask(&url, &format!("take/{run}/1?kind=webm"), Some(b"second")).0, 200);
    let now = told(&url, "clock")["now"].as_f64().unwrap();
    let seen = json!([{ "at": now, "image": vec![[0.5, 0.5, 1.0]; 33], "world": vec![[0.0, 0.0, 0.0]; 33] }]).to_string();
    assert_eq!(ask(&url, "pose?me=a", Some(seen.as_bytes())).0, 200);
    assert!(mocap.body().is_some_and(|it| it.stance().is_none()), "all points in one place stand no way");
    let began = Instant::now();
    until(&mut mocap, "a second", |_, _| began.elapsed() > Duration::from_millis(1000));
    mocap.stop(90);
    assert!(told(&url, "state?version=0&me=a")["run"].is_null() && mocap.is_saving());
    let about = json!({ "file": "", "begins": begins, "size": [1920, 1080], "device": "test" }).to_string();
    assert_eq!(ask(&url, &format!("take/{run}/end"), Some(about.as_bytes())).0, 200);
    until(&mut mocap, "the files of the phone", |it, _| !it.is_saving() && it.fetching.is_empty());
    // A laptop that went on while this computer slept is ahead for a moment. What it says then is not newer than all that follows.
    let ahead = json!([{ "at": now + 900.0, "image": vec![[0.5, 0.5, 1.0]; 33], "world": vec![[0.0, 0.0, 0.0]; 33] }]).to_string();
    assert_eq!(ask(&url, "pose?me=a", Some(ahead.as_bytes())).0, 200);
    assert!(mocap.body().is_some() && mocap.newest() < now + 60.0);

    let takes = store::takes(&home, "Hall");
    let [take] = &takes[..] else { panic!("{} recordings", takes.len()) };
    assert_eq!((take.begin, take.end, take.along, take.who.as_deref(), &take.problems[..]), (60, 90, true, Some("A"), &[][..]));
    assert!((1.0..2.0).contains(&take.seconds));
    let camera = take.camera.as_ref().unwrap();
    assert_eq!(std::fs::read(take.path(&camera.file)).unwrap(), b"first second");
    assert!((-4.0..-0.5).contains(&camera.begins), "it films before zero: {}", camera.begins);
    let own = take.phone.as_ref().unwrap();
    assert_eq!((own.name.as_str(), &own.files[..]), ("Hall_1", &["Hall_1.mov".to_owned()][..]));
    assert!((-4.0..-0.5).contains(&own.begins));
    assert_eq!(std::fs::read(take.path("iphone/Hall_1.mov")).unwrap(), FILM);
    assert_eq!(take.pose.as_ref().unwrap().frames, 1);

    // The table is one that the reader of recordings takes, on even steps, with the head as it was against straight ahead.
    let face = take.face.as_ref().unwrap();
    // The last ones may still be on their way when it stops.
    assert!(face.metahuman && face.lost.iter().all(|it| it[1] >= take.seconds - 0.01 && it[1] - it[0] < 0.7), "{:?}", face.lost);
    let track = Track::read(&take.path(&face.file)).unwrap();
    assert_eq!(track.rows.len(), (take.seconds * 60.0).floor() as usize + 1);
    assert!(track.rows.iter().all(|it| it.1[0].abs() < 1e-3), "it looked straight ahead all the time");
    let jaw: Vec<f32> = track.rows.iter().map(|it| it.0[0]).collect();
    assert!(jaw.iter().copied().fold(0.0, f32::max) > 0.9 && jaw.iter().copied().fold(1.0, f32::min) < 0.1);
    assert!(jaw.windows(2).all(|it| (it[1] - it[0]).abs() < 0.12), "no jolts from the network");

    // Every file is listed, also after somebody writes a note.
    let sums =
        |take: &Take| -> std::collections::BTreeMap<String, String> { serde_json::from_slice(&std::fs::read(take.path("SHA256.json")).unwrap()).unwrap() };
    let before = sums(take);
    assert_eq!(before.keys().map(String::as_str).collect::<Vec<_>>(), ["body.webm", "face.csv", "iphone/Hall_1.mov", "pose.json", "take.json"]);
    let noted = Take { note: "Use the smile.".into(), ..take.clone() };
    noted.save().unwrap();
    assert!(sums(take)["take.json"] != before["take.json"] && sums(take)["face.csv"] == before["face.csv"]);
    let brief = noted.brief(&home);
    for expected in [
        "Sample",
        "Hall",
        "Use the smile.",
        "beeld 60 tot 90",
        "face.csv",
        "body.webm",
        "iphone/",
        "CTRL_expressions_",
        "take.py",
        &take.folder.display().to_string(),
    ] {
        assert!(brief.contains(expected), "missing {expected} in:\n{brief}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (path, mode) in [(home.clone(), 0o700), (take.folder.clone(), 0o700), (take.path("body.webm"), 0o600), (take.path("face.csv"), 0o600)] {
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, mode, "{}", path.display());
        }
    }
    mocap.quit(0);
    let _ = std::fs::remove_dir_all(&home);
}

fn piece() -> Piece {
    Piece { game: "Sample".into(), scene: "Hall".into(), fps: 30, ..Piece::default() }
}

#[test]
fn a_camera_that_is_early_late_or_gone_never_holds_anything_up() {
    let home = folder("camera");
    let mut mocap = Mocap::new(home.clone());
    mocap.begin(Some(0), false);
    let url = mocap.web().unwrap().address().url().unwrap().to_owned();
    ask(&url, "hello?me=a", Some(b""));
    // Another page only hears that it is not the one, and that somebody is.
    let other = told(&url, "state?version=0&me=b");
    assert_eq!((&other["mine"], &other["taken"], &other["run"]), (&json!(false), &json!(true), &Value::Null));
    let rolls = |mocap: &mut Mocap| {
        ask(&url, "picture?me=a", Some(&picture()));
        mocap.record(piece());
        until(mocap, "the run", |it, _| matches!(&it.phase, Phase::Counts { rolls: Some(_), .. }));
    };

    // A page that stays open notices another start by its name.
    assert!(other["regie"].as_str().is_some_and(|it| it.len() == 32));

    // Stopped before zero, and before the page heard of it: there is nothing to wait for.
    rolls(&mut mocap);
    mocap.stop(0);
    assert!(mocap.closing.is_empty());

    // The film is whole before Regie looks, for instance because another camera took over.
    rolls(&mut mocap);
    let run = told(&url, "state?version=0&me=a")["run"].as_str().unwrap().to_owned();
    ask(&url, &format!("take/{run}/0?kind=mp4"), Some(b"film"));
    let about = json!({ "file": "", "begins": 1.0, "size": [8, 8], "device": "test" }).to_string();
    // The page asks again when our answer got lost.
    for _ in 0..2 {
        assert_eq!(ask(&url, &format!("take/{run}/end"), Some(about.as_bytes())).0, 200);
    }
    mocap.stop(0);
    let last = |home: &Path| store::takes(home, "Hall").into_iter().next().unwrap();
    assert_eq!(last(&home).camera.unwrap().file, "body.mp4");

    // It went away in the middle. Closing the window keeps what there is and says so.
    rolls(&mut mocap);
    let run = told(&url, "state?version=0&me=a")["run"].as_str().unwrap().to_owned();
    ask(&url, &format!("take/{run}/0?kind=webm"), Some(b"half"));
    mocap.quit(0);
    let take = last(&home);
    assert!(take.camera.is_none() && take.problems.iter().any(|it| it.contains(".part")), "{:?}", take.problems);
    assert!(take.path("body.webm.part").is_file() && take.path("SHA256.json").is_file());
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_phone_that_is_connected_again_holds_nothing_up() {
    let home = folder("again");
    let mut mocap = Mocap::new(home.clone());
    mocap.address = Some(phone());
    mocap.begin(Some(0), false);
    until(&mut mocap, "a face", |it, _| it.face().is_some() && it.status().link == Link::On);
    mocap.record(piece());
    until(
        &mut mocap,
        "the phone",
        |it, _| matches!(&it.phase, Phase::Counts { rolls: Some(take), .. } if take.phone.as_ref().is_some_and(|it| it.begins > 0.0)),
    );
    mocap.connect("127.0.0.1:1").unwrap();
    until(&mut mocap, "zero", |_, news| news.contains(&News::Begins));
    let began = Instant::now();
    mocap.stop(0);
    until(&mut mocap, "the end", |it, _| !it.is_saving());
    assert!(began.elapsed() < Duration::from_secs(8));
    let take = store::takes(&home, "Hall").remove(0);
    assert!(take.phone.is_none() && take.problems.iter().any(|it| it.starts_with("iPhone")), "{:?}", take.problems);
    mocap.quit(0);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_note_that_comes_while_the_sums_are_made_is_in_the_list() {
    let home = folder("sums");
    let mut take = Take::begin(&home, Take { scene: "Hall".into(), ..Take::default() }).unwrap();
    std::fs::write(take.path("body.mp4"), vec![7; 32 << 20]).unwrap();
    take.save().unwrap();
    let seals = take.clone();
    let other = thread::spawn(move || (0..3).for_each(|_| seals.seal().unwrap()));
    while !other.is_finished() {
        take.note.push('x');
        take.save().unwrap();
    }
    other.join().unwrap();
    let list: Value = serde_json::from_slice(&std::fs::read(take.path("SHA256.json")).unwrap()).unwrap();
    let sum: String = sha2::Digest::finalize(sha2::Digest::chain_update(<sha2::Sha256 as sha2::Digest>::new(), std::fs::read(take.path("take.json")).unwrap()))
        .iter()
        .map(|it: &u8| format!("{it:02x}"))
        .collect();
    assert_eq!(list["take.json"], sum);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn without_a_phone_or_a_camera_nothing_waits() {
    let home = folder("alone");
    let mut mocap = Mocap::new(home.clone());
    mocap.begin(Some(0), false);
    assert!(!mocap.can_record());
    // Stopped before anything began to record there is no folder.
    mocap.record(Piece { scene: "Hall".into(), fps: 30, ..Piece::default() });
    assert_eq!(mocap.stop(0), [News::Says("Opname afgebroken".into())]);
    assert!(store::takes(&home, "Hall").is_empty() && !mocap.is_busy() && !mocap.is_saving());
    // Another address is remembered beside what other tools wrote there.
    std::fs::write(home.join("settings.json"), r#"{"phone": "old", "other": 1}"#).unwrap();
    mocap.connect(" 10.0.0.9 ").unwrap();
    let now: Value = serde_json::from_slice(&std::fs::read(home.join("settings.json")).unwrap()).unwrap();
    assert_eq!(now, json!({ "phone": "10.0.0.9", "other": 1 }));
    assert_eq!(std::fs::read_dir(&home).unwrap().flatten().filter(|it| it.file_name().to_string_lossy().starts_with("settings.")).count(), 2);
    mocap.quit(0);
    let _ = std::fs::remove_dir_all(&home);
}

fn sample(at: f64, stamp: f64, value: f32) -> Sample {
    Sample { at, face: Face { stamp, names: Arc::from([NAMES[0].to_owned()]), values: Arc::from([value]), head: [value, 0.0, 0.0] } }
}

#[test]
fn a_face_lies_on_even_steps_whatever_the_network_does() {
    // Its value is the time on the phone, and the packets come 20 to 60 ms late.
    let samples: Vec<Sample> =
        (0..180).map(|it| sample(10.0 + f64::from(it) / 60.0 + 0.02 + 0.04 * f64::from(it % 3) / 2.0, f64::from(it) / 60.0, it as f32 / 60.0)).collect();
    let track = Track::of(&samples, 11.0, 1.5, &Rest::default()).unwrap();
    assert_eq!(track.rows.len(), 91);
    for (row, (values, head)) in track.rows.iter().enumerate() {
        let wanted = 0.98 + row as f32 / 60.0;
        assert!((values[0] - wanted).abs() < 1e-3 && (head[0] - wanted).abs() < 1e-3, "row {row}: {}", values[0]);
    }
    assert!(track.lost.is_empty());

    // One that comes twice or after the next changes nothing.
    let mut mixed = samples.clone();
    mixed.swap(70, 71);
    mixed.insert(90, samples[90].clone());
    assert_eq!(Track::of(&mixed, 11.0, 1.5, &Rest::default()).unwrap(), track);

    // Half a second without a face stands still and is told, and one that came too late or too early is no recording.
    let gap: Vec<Sample> = samples.iter().filter(|it| !(1.5..2.0).contains(&it.face.stamp)).cloned().collect();
    let track = Track::of(&gap, 11.0, 1.5, &Rest::default()).unwrap();
    assert_eq!(track.lost.len(), 1);
    assert!((track.lost[0][1] - track.lost[0][0] - 0.517).abs() < 0.01);
    assert_eq!(track.rows[40].0, track.rows[50].0);
    assert!(Track::of(&samples, 20.0, 1.0, &Rest::default()).is_none() && Track::of(&[], 0.0, 1.0, &Rest::default()).is_none());
}

#[test]
fn the_reader_of_recordings_takes_our_table() {
    let home = folder("table");
    store::private(&home).unwrap();
    let samples: Vec<Sample> = (0..120).map(|it| sample(f64::from(it) / 60.0, f64::from(it) / 60.0, 0.5)).collect();
    let path = home.join("face.csv");
    Track::of(&samples, 0.0, 1.5, &Rest { head: [0.5, 0.0, 0.0], face: None }).unwrap().write(&path).unwrap();
    struct Nobody(heaven_clip::Inputs);
    impl heaven_clip::People for Nobody {
        fn inputs(&self) -> &heaven_clip::Inputs {
            &self.0
        }
        fn bones(&self, _: &str) -> anyhow::Result<Vec<heaven_asset::pack::Bone>> {
            anyhow::bail!("nobody")
        }
        fn lift(&self, _: &str) -> f32 {
            0.0
        }
        fn eyes(&self, _: &str) -> heaven_anim::walk::Eyes {
            unreachable!("a face needs no eyes")
        }
        fn trunk(&self, _: &str) -> Option<heaven_anim::repair::Trunk> {
            None
        }
        fn unreal(&self, _: &str) -> anyhow::Result<heaven_anim::Take> {
            anyhow::bail!("nobody")
        }
    }
    let read = heaven_clip::read(&path, None, None, &Controls::default(), &Nobody(heaven_clip::Inputs::of(&home))).unwrap();
    let Motion::Face { fps, curves, head } = read else { panic!("a face") };
    assert_eq!((fps, head.len()), (60.0, 91));
    assert!((curves[NAMES[0]][45] - 0.5).abs() < 1e-3 && head[45].angle_between(glam::Quat::IDENTITY) < 1e-3);
    let _ = std::fs::remove_dir_all(&home);
}
