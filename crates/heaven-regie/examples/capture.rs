//! Records without a window, to see whether a phone and a camera work: `-- <seconds> [address of the phone, or - for none]`.
//! It tells the address of the camera page, waits a minute for something to record, and prints what an agent would get.
//! The phone only sends its live face and keeps no recording of its own. `CAPTURE_HOME` says where recordings go.
#![forbid(unsafe_code)]

use std::{
    thread::sleep,
    time::{Duration, Instant},
};

use heaven_regie::mocap::{Mocap, News, Piece, store};

fn main() {
    let mut words = std::env::args().skip(1);
    let seconds: f64 = words.next().and_then(|it| it.parse().ok()).unwrap_or(5.0);
    let address = words.next();
    let camera_only = address.as_deref() == Some("-");
    let mut mocap = Mocap::new(store::home());
    mocap.phone_films = false;
    if let Some(address) = address {
        // A port that nobody listens on.
        mocap.address = Some(if camera_only { "127.0.0.1:1".into() } else { address });
    }
    mocap.open();
    let begin = Instant::now();
    let (mut told, mut asked, mut stopped) = (false, false, false);
    while begin.elapsed() < Duration::from_secs(60) + Duration::from_secs_f64(seconds) {
        for news in mocap.poll() {
            println!("{news:?}");
            if news == News::Takes && !mocap.is_busy() {
                while mocap.is_saving() {
                    mocap.poll();
                    sleep(Duration::from_millis(20));
                }
                println!("\n{}", store::takes(mocap.home(), "Test")[0].brief(mocap.home()));
                mocap.quit(0);
                return;
            }
        }
        if let Some(url) = mocap.web().and_then(|it| it.address().url().map(str::to_owned))
            && !std::mem::replace(&mut told, true)
        {
            println!("camera: {url}  {:?}", mocap.web().map(|it| it.address()));
        }
        let ready = if camera_only { mocap.web().is_some_and(|it| it.size().is_some()) } else { mocap.face().is_some() };
        if ready && !std::mem::replace(&mut asked, true) {
            println!("phone: {:?}, {} faces a second, camera {:?}", mocap.status(), mocap.rate(), mocap.web().and_then(|it| it.size()));
            mocap.record(Piece { game: "Test".into(), scene: "Test".into(), fps: 30, ..Piece::default() });
        }
        if mocap.rolling().is_some_and(|it| it >= seconds) && !std::mem::replace(&mut stopped, true) {
            mocap.stop((seconds * 30.0) as u32);
        }
        sleep(Duration::from_millis(5));
    }
    println!("Nothing came in: {:?}, camera {:?}", mocap.status(), mocap.web().and_then(|it| it.size()));
    mocap.quit(0);
    std::process::exit(1);
}
