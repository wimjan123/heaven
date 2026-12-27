//! The texture compressor is partly C++ and forgets to ask for its library.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Windows brings its own by itself.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        println!("cargo:rustc-link-lib=stdc++");
    }
}
