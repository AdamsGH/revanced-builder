use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

// ---------------------------------------------------------------------------
// Global config — loaded from config.toml, editable at runtime via Settings
// ---------------------------------------------------------------------------

pub const KNOWN_ARCHES: &[&str] = &["arm64-v8a", "armeabi-v7a", "x86_64", "x86"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSlug {
    #[serde(default)]
    pub org: String,
    #[serde(default)]
    pub repo: String,
}

impl AppSlug {
    pub fn is_configured(&self) -> bool {
        !self.org.is_empty() && !self.repo.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PatchSelection {
    /// Patches explicitly enabled (overrides default)
    #[serde(default)]
    pub enabled: Vec<String>,
    /// Patches explicitly disabled (overrides default)
    #[serde(default)]
    pub disabled: Vec<String>,
}

impl PatchSelection {
    /// Apply saved selection on top of default enabled state.
    /// Returns the effective enabled state for a patch by name.
    pub fn is_enabled(&self, name: &str, default: bool) -> bool {
        if self.enabled.iter().any(|n| n == name) {
            return true;
        }
        if self.disabled.iter().any(|n| n == name) {
            return false;
        }
        default
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.enabled.is_empty() && self.disabled.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalConfig {
    #[serde(default = "default_arch")]
    pub arch: String,

    #[serde(default)]
    pub proxy: String,

    /// Path on the Android device for adb push
    #[serde(default = "default_adb_path")]
    pub adb_path: String,

    #[serde(default)]
    pub apps: HashMap<String, AppSlug>,

    /// Saved patch selections per package name
    #[serde(default)]
    pub patches: HashMap<String, PatchSelection>,
}

fn default_arch()     -> String { "arm64-v8a".to_string() }
fn default_adb_path() -> String { "/sdcard/Download".to_string() }

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            arch:     default_arch(),
            proxy:    String::new(),
            adb_path:  default_adb_path(),
            apps:     default_apps(),
            patches:  HashMap::new(),
        }
    }
}

fn default_apps() -> HashMap<String, AppSlug> {
    let list = [
        ("com.google.android.youtube",           "google-inc",            "youtube"),
        ("com.google.android.apps.youtube.music","google-inc",            "youtube-music"),
        ("com.google.android.apps.photos",       "google-inc",            "photos"),
        ("com.reddit.frontpage",                 "redditinc",             "reddit"),
        ("com.twitter.android",                  "twitter-inc",           "twitter"),
        ("tv.twitch.android.app",                "twitch-interactive-inc","twitch"),
    ];
    list.into_iter().map(|(pkg, org, repo)| {
        (pkg.to_string(), AppSlug { org: org.to_string(), repo: repo.to_string() })
    }).collect()
}

// ---------------------------------------------------------------------------
// Runtime-mutable singleton — RwLock so Settings screen can update it live
// ---------------------------------------------------------------------------

static CONFIG: OnceLock<RwLock<GlobalConfig>> = OnceLock::new();

fn config_lock() -> &'static RwLock<GlobalConfig> {
    CONFIG.get_or_init(|| RwLock::new(load_config()))
}

pub fn global_config() -> GlobalConfig {
    config_lock().read().unwrap().clone()
}

pub fn update_config(f: impl FnOnce(&mut GlobalConfig)) {
    let mut cfg = config_lock().write().unwrap();
    f(&mut cfg);
}

pub fn save_config() -> std::io::Result<()> {
    let cfg = global_config();
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let header = "# ReVanced config\n\
                  # arch:  arm64-v8a | armeabi-v7a | x86_64 | x86\n\
                  # proxy: host:port  or  socks5://host:port  or  http://host:port  (bare host:port treated as socks5)\n\n";
    let body = toml::to_string_pretty(&cfg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    std::fs::write(&path, format!("{header}{body}"))
}

fn load_config() -> GlobalConfig {
    let candidates = [
        config_path(),
        work_dir().join("config.toml"),
    ];
    for path in &candidates {
        if let Ok(text) = std::fs::read_to_string(path) {
            match toml::from_str::<GlobalConfig>(&text) {
                Ok(cfg) => return cfg,
                Err(e)  => eprintln!("Warning: failed to parse {}: {e}", path.display()),
            }
        }
    }
    // No config file yet — try migrating from legacy apps.toml
    migrate_apps_toml().unwrap_or_default()
}

fn config_path() -> std::path::PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("revanced")
        .join("config.toml")
}

/// One-time migration: read old apps.toml and fold slugs into GlobalConfig.
fn migrate_apps_toml() -> Option<GlobalConfig> {
    #[derive(Deserialize)]
    struct OldAppsToml {
        apps: HashMap<String, OldAppEntry>,
    }
    #[derive(Deserialize)]
    struct OldAppEntry {
        #[serde(default)] org:  String,
        #[serde(default)] repo: String,
    }

    let candidates = [
        work_dir().join("apps.toml"),
        dirs::config_dir().unwrap_or_default().join("revanced").join("apps.toml"),
    ];
    for path in &candidates {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(old) = toml::from_str::<OldAppsToml>(&text) {
                let mut cfg = GlobalConfig::default();
                for (pkg, entry) in old.apps {
                    cfg.apps.insert(pkg, AppSlug { org: entry.org, repo: entry.repo });
                }
                return Some(cfg);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Convenience accessor used everywhere (replaces old apkmirror_map())
// ---------------------------------------------------------------------------

/// Cloned snapshot of the apps map — cheap since GlobalConfig is cloned anyway.
pub fn apkmirror_map() -> HashMap<String, AppSlug> {
    global_config().apps
}

/// Load saved patch selection for a package.
pub fn patch_selection(package: &str) -> PatchSelection {
    global_config().patches.get(package).cloned().unwrap_or_default()
}

/// Persist patch selection for a package and save config to disk.
pub fn save_patch_selection(package: &str, enabled: &[String], disabled: &[String]) {
    update_config(|cfg| {
        let sel = cfg.patches.entry(package.to_string()).or_default();
        sel.enabled  = enabled.to_vec();
        sel.disabled = disabled.to_vec();
    });
    let _ = save_config();
}

// Backward-compat alias so existing call sites compile without change
pub type ApkMirrorInfo = AppSlug;

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

pub fn work_dir() -> std::path::PathBuf {
    if let Ok(d) = std::env::var("REVANCED_DIR") {
        return std::path::PathBuf::from(d);
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut candidate = exe.clone();
        if let Ok(real) = std::fs::canonicalize(&exe) {
            candidate = real;
        }
        let mut dir = candidate;
        loop {
            if dir.join("Dockerfile").exists() {
                return dir;
            }
            match dir.parent() {
                Some(p) => dir = p.to_path_buf(),
                None    => break,
            }
        }
    }
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn apks_dir() -> std::path::PathBuf {
    work_dir().join("apks")
}

pub fn output_dir() -> std::path::PathBuf {
    work_dir().join("apks").join("output")
}
