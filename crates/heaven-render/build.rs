//! Remembers which version of the source this program was made of. See `src/version.rs`.

#[path = "src/version.rs"]
mod version;

fn main() {
    println!("cargo::rerun-if-changed=src");
    println!("cargo::rustc-env=HEAVEN_RENDER={}", version::of("src".as_ref()).expect("its own source"));
}
