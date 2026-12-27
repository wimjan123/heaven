//! Optional native bridges for the in-process Slang compiler and NVIDIA DLSS Ray Reconstruction.
//! Without either SDK installed, the crate builds cleanly and falls back to `slangc` and the built-in denoiser.

use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const SLANG_VERSION: &str = "2026.24.2";

fn sdk_root() -> PathBuf {
    if let Some(dir) = env::var_os("HEAVEN_SDK").filter(|it| !it.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(home) = env::var_os("HEAVEN_HOME").filter(|it| !it.is_empty()) {
        return PathBuf::from(home).join("sdk");
    }
    let cache = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CACHE_HOME")
            .filter(|it| !it.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
    };
    cache.unwrap_or_default().join("heaven-engine/sdk")
}

fn has_vulkan_headers_linux() -> Option<PathBuf> {
    if let Some(vk_sdk) = env::var_os("VULKAN_SDK").filter(|it| !it.is_empty()) {
        let inc = PathBuf::from(vk_sdk).join("include");
        if inc.join("vulkan/vulkan.h").is_file() {
            return Some(inc);
        }
    }
    if Path::new("/usr/include/vulkan/vulkan.h").is_file() {
        return Some(PathBuf::from("/usr/include"));
    }
    if let Ok(out) = Command::new("pkg-config").args(["--cflags-only-I", "vulkan"]).output()
        && out.status.success()
    {
        for flag in String::from_utf8_lossy(&out.stdout).split_whitespace() {
            if let Some(dir) = flag.strip_prefix("-I") {
                let inc = PathBuf::from(dir);
                if inc.join("vulkan/vulkan.h").is_file() {
                    return Some(inc);
                }
            }
        }
    }
    None
}

fn watch_path(watched: &mut BTreeSet<PathBuf>, sdk_root: &Path, path: &Path) {
    // Only walk up to an existing ancestor within `sdk_root`. Walking above `sdk_root` can land on
    // `~/.cache` or `/`, causing Cargo to recursively hash huge or virtual directory trees.
    let target = if path.exists() {
        path.to_path_buf()
    } else {
        path.ancestors().skip(1).take_while(|ancestor| ancestor.starts_with(sdk_root)).find(|ancestor| ancestor.exists()).unwrap_or(sdk_root).to_path_buf()
    };
    if watched.insert(target.clone()) {
        println!("cargo:rerun-if-changed={}", target.display());
    }
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(dlss)");
    println!("cargo:rustc-check-cfg=cfg(slang_lib)");
    println!("cargo:rerun-if-changed=src/dlss.cpp");
    println!("cargo:rerun-if-changed=src/slang.cpp");
    for var in ["HEAVEN_SDK", "HEAVEN_HOME", "HEAVEN_NO_DLSS", "VULKAN_SDK", "XDG_CACHE_HOME", "HOME", "LOCALAPPDATA"] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    let sdk_root = sdk_root();
    let system = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let mut watched = BTreeSet::new();

    let slang_inc = sdk_root.join(format!("slang-{SLANG_VERSION}/include"));
    watch_path(&mut watched, &sdk_root, &slang_inc.join("slang.h"));
    if system == "linux" && slang_inc.join("slang.h").exists() {
        cc::Build::new().cpp(true).std("c++17").file("src/slang.cpp").include(&slang_inc).warnings(false).compile("heaven_slang");
        println!("cargo:rustc-link-lib=dl");
        println!("cargo:rustc-cfg=slang_lib");
    }

    if env::var_os("HEAVEN_NO_DLSS").is_some() {
        return;
    }

    let dlss = sdk_root.join("dlss");
    let library = match system.as_str() {
        "linux" => "libnvsdk_ngx.a",
        "windows" => "nvsdk_ngx_s.lib",
        _ => return,
    };
    watch_path(&mut watched, &sdk_root, &dlss.join("include"));
    watch_path(&mut watched, &sdk_root, &dlss.join("lib").join(library));
    if !dlss.join("lib").join(library).exists() {
        return;
    }

    let mut build = cc::Build::new();
    if system == "windows" {
        let headers = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("include");
        for folder in ["vulkan", "vk_video"] {
            copy(&PathBuf::from("/usr/include").join(folder), &headers.join(folder));
        }
        build.include(headers).cpp_link_stdlib(None);
        println!("cargo:rustc-link-lib=static=nvsdk_ngx_s");
        for library in ["advapi32", "user32", "shell32", "setupapi", "ole32", "version"] {
            println!("cargo:rustc-link-lib={library}");
        }
    } else {
        let Some(vk_inc) = has_vulkan_headers_linux() else {
            println!("cargo:warning=DLSS SDK found at {} but Vulkan C headers (vulkan/vulkan.h) were not found; building without DLSS", dlss.display());
            return;
        };
        build.include(vk_inc);
        println!("cargo:rustc-link-lib=static=nvsdk_ngx");
        println!("cargo:rustc-link-lib=dl");
    }
    build.cpp(true).std("c++17").file("src/dlss.cpp").include(dlss.join("include")).warnings(false).compile("heaven_dlss");
    println!("cargo:rustc-link-search=native={}", dlss.join("lib").display());
    println!("cargo:rustc-cfg=dlss");
}

fn copy(from: &Path, to: &Path) {
    let _ = fs::create_dir_all(to);
    for file in fs::read_dir(from).into_iter().flatten().flatten() {
        let _ = fs::copy(file.path(), to.join(file.file_name()));
    }
}
