//! What a player has to know when there is no picture to put it in, and what whoever helps him wants to read back later.

use std::{fs::OpenOptions, io::Write, path::PathBuf};

use heaven_game::settings;

fn file() -> PathBuf {
    settings::home().join("heaven.log")
}

/// A line in the log, with the time.
pub fn log(what: &str) {
    let path = file();
    let _ = path.parent().map(std::fs::create_dir_all);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        let _ = writeln!(file, "{now} {what}");
    }
}

/// A panic gets into the log too, because on Windows nobody sees what a game prints.
pub fn listen() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |what| {
        log(&format!("{what}"));
        before(what);
    }));
}
