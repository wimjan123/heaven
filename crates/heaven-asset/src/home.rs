//! Application identity and shared cache, SDK, and packed-game paths. No GPU or driver code belongs here.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{LazyLock, OnceLock},
};

/// Default NVIDIA NGX / DLSS project UUID used when an application does not supply its own.
/// Games should pass their own UUID via [`App::with_dlss_project_id`].
pub const DEFAULT_DLSS_PROJECT_ID: &str = "c8a91e42-7b3d-4f19-a6d2-3e84b5c710f4";

/// Application identity and path configuration for an engine consumer.
///
/// Call [`configure`] once at startup before creating a [`heaven_gpu::Gpu`] or [`heaven_bake::Store`],
/// or pass an explicit [`App`] directly where supported. When unconfigured, [`App::default`] is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// Filesystem-safe identifier used for per-app cache and temp folders (default `"heaven-engine"`).
    pub id: String,
    /// Human-readable application name reported to Vulkan (default `"Heaven Engine"`). On Windows the saved games lie in a folder of this name.
    pub name: String,
    /// Optional app-specific environment variable checked before `HEAVEN_HOME` (for example `"MYGAME_HOME"`).
    pub home_env: Option<String>,
    /// Optional NVIDIA NGX / DLSS project UUID string.
    pub dlss_project_id: Option<String>,
}

impl Default for App {
    fn default() -> Self {
        Self { id: "heaven-engine".into(), name: "Heaven Engine".into(), home_env: None, dlss_project_id: Some(DEFAULT_DLSS_PROJECT_ID.into()) }
    }
}

impl App {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self { id: id.into(), name: name.into(), ..Self::default() }
    }

    pub fn with_home_env(mut self, var: impl Into<String>) -> Self {
        self.home_env = Some(var.into());
        self
    }

    pub fn with_dlss_project_id(mut self, uuid: impl Into<String>) -> Self {
        self.dlss_project_id = Some(uuid.into());
        self
    }

    pub fn dlss_id(&self) -> &str {
        self.dlss_project_id.as_deref().unwrap_or(DEFAULT_DLSS_PROJECT_ID)
    }
}

static CONFIGURED: OnceLock<App> = OnceLock::new();
static DEFAULT_APP: LazyLock<App> = LazyLock::new(App::default);

/// Set the process-wide [`App`] identity. Returns `true` if installed, or `false` if already configured.
pub fn configure(app: App) -> bool {
    CONFIGURED.set(app).is_ok()
}

/// Active [`App`] identity for this process.
pub fn app() -> &'static App {
    CONFIGURED.get().unwrap_or(&DEFAULT_APP)
}

/// The `game/` directory beside the executable in a packaged build (identified by `pack.json`), or `None` in development.
pub fn packed() -> Option<&'static Path> {
    static FOLDER: LazyLock<Option<PathBuf>> =
        LazyLock::new(|| Some(std::env::current_exe().ok()?.parent()?.join("game")).filter(|it| it.join("pack.json").exists()));
    FOLDER.as_deref()
}

fn non_empty_env(name: &str, lookup: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    lookup(name).filter(|it| !it.is_empty()).map(PathBuf::from)
}

fn cache_root_with(lookup: &impl Fn(&str) -> Option<OsString>) -> PathBuf {
    if cfg!(windows) {
        non_empty_env("LOCALAPPDATA", lookup)
    } else {
        non_empty_env("XDG_CACHE_HOME", lookup).or_else(|| non_empty_env("HOME", lookup).map(|home| home.join(".cache")))
    }
    .unwrap_or_default()
}

/// Base user cache root (`%LOCALAPPDATA%` on Windows, `$XDG_CACHE_HOME` or `~/.cache` on Unix).
pub fn cache_root() -> PathBuf {
    cache_root_with(&|name| std::env::var_os(name))
}

/// Per-application cache directory (`<cache_root>/<app.id>`).
pub fn cache_for(app: &App) -> PathBuf {
    cache_root().join(&app.id)
}

/// Per-application cache directory for the configured [`App`].
pub fn cache() -> PathBuf {
    cache_for(app())
}

fn home_with(app: &App, packed: Option<&Path>, lookup: &impl Fn(&str) -> Option<OsString>) -> PathBuf {
    if let Some(folder) = packed {
        return folder.join("home");
    }
    if let Some(var) = app.home_env.as_deref()
        && let Some(dir) = non_empty_env(var, lookup)
    {
        return dir;
    }
    if let Some(dir) = non_empty_env("HEAVEN_HOME", lookup) {
        return dir;
    }
    cache_root_with(lookup).join(&app.id).join("heaven")
}

/// Per-application engine working directory (baked assets, compiled shaders, pipeline caches).
/// Precedence: packaged `game/home` -> `app.home_env` -> `HEAVEN_HOME` -> `<cache_root>/<app.id>/heaven`.
pub fn home_for(app: &App) -> PathBuf {
    home_with(app, packed(), &|name| std::env::var_os(name))
}

/// Engine working directory for the configured [`App`].
pub fn home() -> PathBuf {
    home_for(app())
}

fn sdk_with(packed: Option<&Path>, lookup: &impl Fn(&str) -> Option<OsString>) -> PathBuf {
    if let Some(folder) = packed {
        return folder.join("home/sdk");
    }
    if let Some(dir) = non_empty_env("HEAVEN_SDK", lookup) {
        return dir;
    }
    if let Some(dir) = non_empty_env("HEAVEN_HOME", lookup) {
        return dir.join("sdk");
    }
    cache_root_with(lookup).join("heaven-engine/sdk")
}

/// Directory holding external engine SDKs (Slang, optional DLSS, optional validation layers).
/// Precedence: packaged `game/home/sdk` -> `HEAVEN_SDK` -> `<HEAVEN_HOME>/sdk` -> `<cache_root>/heaven-engine/sdk`.
/// Matches `crates/heaven-gpu/build.rs` and `tools/setup.py`.
pub fn sdk() -> PathBuf {
    sdk_with(packed(), &|name| std::env::var_os(name))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs.iter().map(|(k, v)| ((*k).into(), OsString::from(v))).collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn default_paths_separate_app_cache_and_share_engine_sdk() {
        let app = App::new("sample-game", "Sample Game").with_home_env("SAMPLE_HOME");
        let e = env(&[("HOME", "/user")]);
        assert_eq!(home_with(&app, None, &e), PathBuf::from("/user/.cache/sample-game/heaven"));
        assert_eq!(sdk_with(None, &e), PathBuf::from("/user/.cache/heaven-engine/sdk"));

        let e = env(&[("HOME", "/user"), ("XDG_CACHE_HOME", "/xdg")]);
        assert_eq!(home_with(&app, None, &e), PathBuf::from("/xdg/sample-game/heaven"));
        assert_eq!(sdk_with(None, &e), PathBuf::from("/xdg/heaven-engine/sdk"));
    }

    #[test]
    fn env_overrides_and_packed_paths_follow_precedence() {
        let app = App::new("sample-game", "Sample Game").with_home_env("SAMPLE_HOME");

        let e = env(&[("HOME", "/user"), ("HEAVEN_HOME", "/shared")]);
        assert_eq!(home_with(&app, None, &e), PathBuf::from("/shared"));
        assert_eq!(sdk_with(None, &e), PathBuf::from("/shared/sdk"));

        // Setting the game's home_env redirects per-app cache without breaking shared SDK lookup.
        let e = env(&[("HOME", "/user"), ("SAMPLE_HOME", "/custom")]);
        assert_eq!(home_with(&app, None, &e), PathBuf::from("/custom"));
        assert_eq!(sdk_with(None, &e), PathBuf::from("/user/.cache/heaven-engine/sdk"));

        let e = env(&[("HOME", "/user"), ("HEAVEN_HOME", "/shared"), ("SAMPLE_HOME", "/custom")]);
        assert_eq!(home_with(&app, None, &e), PathBuf::from("/custom"));
        assert_eq!(sdk_with(None, &e), PathBuf::from("/shared/sdk"));

        let e = env(&[("HOME", "/user"), ("SAMPLE_HOME", "/custom"), ("HEAVEN_SDK", "/sdks")]);
        assert_eq!(home_with(&app, None, &e), PathBuf::from("/custom"));
        assert_eq!(sdk_with(None, &e), PathBuf::from("/sdks"));

        let packed = Path::new("/opt/game");
        assert_eq!(home_with(&app, Some(packed), &e), PathBuf::from("/opt/game/home"));
        assert_eq!(sdk_with(Some(packed), &e), PathBuf::from("/opt/game/home/sdk"));
    }
}
