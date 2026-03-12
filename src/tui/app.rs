use crate::apkmirror::{self, AppVersion, DownloadStatus};
use crate::config::{self, apkmirror_map, apks_dir, output_dir, ApkMirrorInfo};
use crate::docker::{self, AppVersionInfo, PatchInfo, RecommendedVersion};
use crate::github;
use anyhow::Result;
use crossterm::event::{Event, EventStream, KeyCode, KeyModifiers};
use futures_util::StreamExt;
use ratatui::{backend::Backend, Terminal};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;

// ---------------------------------------------------------------------------
// Screens
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Screen {
    Dashboard,
    // Patcher flow
    Library,
    PatchConfig,
    Patching,
    // Download flow
    AppList,
    ApkVersionPicker,
    Downloading,
    // Update flow
    Update,
    // Settings
    Settings,
}

// ---------------------------------------------------------------------------
// Library file entry
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct LibFile {
    pub path: PathBuf,
    pub package: String,
    pub version: String,
    pub arch: String,
    pub display_name: String,
    pub is_output: bool, // lives in apks/output/
    pub is_bundle: bool, // APKS container — not directly patchable
    pub size_mb: f32,
}

impl LibFile {
    /// Parse metadata from clean filename: `{pkg_short}_{version}_{arch}.apk`
    /// or legacy URL-encoded APKMirror filenames.
    pub fn from_path(path: PathBuf) -> Option<Self> {
        let fname = path.file_name()?.to_string_lossy().into_owned();
        let fname = fname.as_str();
        let is_output = path.parent()
            .and_then(|p| p.file_name())
            .map(|n| n == "output")
            .unwrap_or(false);

        let size_mb = path.metadata().map(|m| m.len() as f32 / 1_048_576.0).unwrap_or(0.0);
        // Detect APKS bundle: zip containing base.apk
        let is_bundle = std::process::Command::new("unzip")
            .args(["-l", path.to_str().unwrap_or("")])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("base.apk"))
            .unwrap_or(false);

        // Try clean format first: pkg_version_arch[-patched].apk
        // e.g. youtube_21.10.496_arm64-v8a.apk
        //      photos_7.66.0_armeabi-v7a-patched.apk
        let stem = fname.trim_end_matches(".apks").trim_end_matches(".apk");
        let parts: Vec<&str> = stem.splitn(3, '_').collect();
        if parts.len() == 3 {
            let short = parts[0];
            let package = apkmirror_map()
                .iter()
                .find(|(pkg, _)| pkg.rsplit('.').next().map(|s| s == short).unwrap_or(false))
                .map(|(pkg, _)| pkg.clone())
                .unwrap_or_else(|| short.to_string());
            let display_name = package_to_name(&package);
            // Strip -patched suffix from arch
            let arch = parts[2].trim_end_matches("-patched").to_string();
            return Some(LibFile {
                path,
                package,
                version: parts[1].to_string(),
                arch,
                display_name,
                is_output,
                is_bundle,
                size_mb,
            });
        }

        // Legacy format: com.google.android.youtube_21.10.496-..._minAPI28%28arm64-v8a...apk
        // First segment before first underscore is the package name if it contains dots
        let decoded = percent_decode(&fname);
        let parts: Vec<&str> = decoded.splitn(3, '_').collect();
        if parts.len() >= 2 && parts[0].contains('.') {
            let package = parts[0].to_string();
            // version: everything up to '-' in second segment
            let version = parts[1].split('-').next().unwrap_or(parts[1]).to_string();
            // arch: find arm64-v8a, armeabi-v7a, x86, x86_64 in the rest
            let rest = decoded.as_str();
            let arch = detect_arch(rest);
            let display_name = package_to_name(&package);
            return Some(LibFile { path, package, version, arch, display_name, is_output, is_bundle, size_mb });
        }

        None
    }
}

fn percent_decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i+1..i+3], 16) {
                out.push(b as char);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn detect_arch(s: &str) -> String {
    for arch in &["arm64-v8a", "armeabi-v7a", "x86_64", "x86"] {
        if s.contains(arch) { return arch.to_string(); }
    }
    "universal".to_string()
}

pub fn package_to_name(pkg: &str) -> String {
    let last = pkg.rsplit('.').next().unwrap_or(pkg);
    let mut c = last.chars();
    match c.next() {
        None    => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
    }
}

// ---------------------------------------------------------------------------
// App list entry (for Downloads flow)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AppEntry {
    pub package: String,
    pub display_name: String,
    pub recommended: Vec<RecommendedVersion>,
    pub apkmirror: Option<ApkMirrorInfo>,
}

impl AppEntry {
    pub fn from_version_info(info: AppVersionInfo) -> Self {
        let apkmirror = apkmirror_map().get(info.package.as_str()).cloned();
        let display_name = package_to_name(&info.package);
        Self { package: info.package, display_name, recommended: info.recommended, apkmirror }
    }

    pub fn can_download(&self) -> bool {
        self.apkmirror.as_ref().map(|i| i.is_configured()).unwrap_or(false)
    }

    pub fn recommended_version(&self) -> &str {
        self.recommended.first().map(|v| v.version.as_str()).unwrap_or("any")
    }

    pub fn matches(&self, query: &str) -> bool {
        let q = query.to_lowercase();
        self.display_name.to_lowercase().contains(&q) || self.package.to_lowercase().contains(&q)
    }
}

// ---------------------------------------------------------------------------
// Patch config item
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct PatchItem {
    pub info: PatchInfo,
    pub enabled: bool,
}

// ---------------------------------------------------------------------------
// Log
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum LogLevel { Info, Success, Error, Docker }

#[derive(Debug, Clone)]
pub struct LogLine {
    pub level: LogLevel,
    pub text: String,
}

impl LogLine {
    pub fn info(t: impl Into<String>)    -> Self { Self { level: LogLevel::Info,    text: t.into() } }
    pub fn success(t: impl Into<String>) -> Self { Self { level: LogLevel::Success, text: t.into() } }
    pub fn error(t: impl Into<String>)   -> Self { Self { level: LogLevel::Error,   text: t.into() } }
    pub fn docker(t: impl Into<String>)  -> Self { Self { level: LogLevel::Docker,  text: t.into() } }
}

// ---------------------------------------------------------------------------
// Download progress
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub filename: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub status: String,
}

// ---------------------------------------------------------------------------
// Internal async events
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum AppEvent {
    // System
    ImageStatus(bool),
    Versions(String, String),
    LogLine(LogLine),
    Done(Result<(), String>),

    // App list (Downloads)
    AppList(Vec<AppEntry>),
    AppListError(String),
    AppName(String, String),        // (package, display_name)

    // APK version picker (Downloads)
    ApkMirrorVersions(Vec<AppVersion>),

    // Library
    LibFiles(Vec<LibFile>),

    // Patch config
    PatchList(Vec<PatchInfo>),

    // Download
    DownloadProgress(DownloadProgress),
    DownloadDone(Result<PathBuf, String>),

    // ADB
    AdbDone(String),
    AdbError(String),
    AdbDevice(Option<String>, Option<String>), // (serial, abi)
    AdbInstalledVersion(Option<String>),

    // Image version labels
    ImageVersions(docker::ImageVersions),

    // Update already current
    AlreadyUpToDate { cli: String, patches: String },
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

pub struct App {
    pub screen: Screen,

    // Header
    pub image_exists: bool,
    pub image_status: String,
    pub cli_version: String,      // latest on GitHub
    pub patches_version: String,  // latest on GitHub
    pub image_cli: String,        // version baked into local image
    pub image_patches: String,    // version baked into local image
    pub is_busy: bool,
    pub update_force: bool,
    /// Serial of the first connected adb device, or None
    pub adb_device: Option<String>,
    /// Primary ABI of the connected device, e.g. "arm64-v8a"
    pub adb_device_abi: Option<String>,
    /// Installed version on device per package, fetched before install confirm
    pub adb_installed_version: Option<String>,

    // Global log (Update / Patching)
    pub log: Vec<LogLine>,
    pub log_scroll: usize,

    // --- Library ---
    pub lib_files: Vec<LibFile>,
    pub lib_sel: usize,
    pub lib_delete_confirm: bool,
    pub lib_install_confirm: bool,
    pub quit_pending: Option<std::time::Instant>,
    /// Short-lived status toast: (message, is_error, shown_at)
    pub status_msg: Option<(String, bool, std::time::Instant)>,

    // --- PatchConfig ---
    pub patch_items: Vec<PatchItem>,
    pub patch_package: String,
    pub patch_sel: usize,
    pub patch_loading: bool,

    // --- Downloads: App list ---
    pub apps: Vec<AppEntry>,
    pub apps_loading: bool,
    pub app_sel: usize,
    pub app_search_active: bool,
    pub app_search_query: String,

    // --- Downloads: Version picker ---
    pub dl_versions: Vec<AppVersion>,
    pub dl_versions_loading: bool,
    pub dl_version_sel: usize,
    pub dl_search_active: bool,
    pub dl_search_query: String,
    /// Package + APKMirror info for the current download — set independently of app list
    pub dl_package: String,
    pub dl_info: Option<ApkMirrorInfo>,
    /// Screen to return to when pressing Esc from VersionPicker
    pub dl_origin: Screen,

    // Download progress
    pub download_progress: Option<DownloadProgress>,

    // --- Settings ---
    // Cursor moves over: 0..ARCHES = arch rows, then ARCHES = proxy, ARCHES+1 = adb_path
    pub settings_cursor: usize,
    pub settings_arch_sel: usize,  // saved arch index (shown with ●)
    pub settings_proxy: String,
    pub settings_adb_path: String,
    pub settings_editing: bool,    // text field is active

    tx: mpsc::Sender<AppEvent>,
    rx: mpsc::Receiver<AppEvent>,
}

impl App {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(256);
        Self {
            screen: Screen::Dashboard,
            image_exists: false,
            image_status: "checking…".into(),
            cli_version: "—".into(),
            patches_version: "—".into(),
            image_cli: String::new(),
            image_patches: String::new(),
            is_busy: false,
            update_force: false,
            adb_device: None,
            adb_device_abi: None,
            adb_installed_version: None,
            log: vec![],
            log_scroll: 0,
            lib_files: vec![],
            lib_sel: 0,
            lib_delete_confirm: false,
            lib_install_confirm: false,
            quit_pending: None,
            status_msg: None,
            patch_items: vec![],
            patch_package: String::new(),
            patch_sel: 0,
            patch_loading: false,
            apps: vec![],
            apps_loading: false,
            app_sel: 0,
            app_search_active: false,
            app_search_query: String::new(),
            dl_versions: vec![],
            dl_versions_loading: false,
            dl_version_sel: 0,
            dl_search_active: false,
            dl_search_query: String::new(),
            dl_package: String::new(),
            dl_info: None,
            dl_origin: Screen::AppList,
            download_progress: None,
            settings_arch_sel: crate::config::KNOWN_ARCHES.iter()
                .position(|&a| a == crate::config::global_config().arch)
                .unwrap_or(0),
            settings_cursor: crate::config::KNOWN_ARCHES.iter()
                .position(|&a| a == crate::config::global_config().arch)
                .unwrap_or(0),
            settings_proxy: crate::config::global_config().proxy,
            settings_adb_path: crate::config::global_config().adb_path,
            settings_editing: false,
            tx,
            rx,
        }
    }

    // -----------------------------------------------------------------------
    // Filtered helpers
    // -----------------------------------------------------------------------

    pub fn filtered_apps(&self) -> Vec<&AppEntry> {
        if self.app_search_query.is_empty() {
            self.apps.iter().collect()
        } else {
            self.apps.iter().filter(|a| a.matches(&self.app_search_query)).collect()
        }
    }

    pub fn selected_app(&self) -> Option<&AppEntry> {
        self.filtered_apps().into_iter().nth(self.app_sel)
    }

    pub fn filtered_versions(&self) -> Vec<&AppVersion> {
        if self.dl_search_query.is_empty() {
            self.dl_versions.iter().collect()
        } else {
            let q = self.dl_search_query.to_lowercase();
            self.dl_versions.iter().filter(|v| v.name.to_lowercase().contains(&q)).collect()
        }
    }


    // -----------------------------------------------------------------------
    // Main loop
    // -----------------------------------------------------------------------

    pub async fn run<B: Backend>(&mut self, terminal: &mut Terminal<B>) -> Result<()> {
        self.spawn_status_check();
        self.poll_adb_device();
        let mut events = EventStream::new();
        let mut tick = tokio::time::interval(Duration::from_millis(16));

        loop {
            while let Ok(ev) = self.rx.try_recv() {
                self.handle_app_event(ev);
            }
            terminal.draw(|f| super::ui::draw(f, self))?;
            tokio::select! {
                _ = tick.tick() => {}
                maybe_event = events.next() => {
                    let Some(Ok(event)) = maybe_event else { break };
                    if let Event::Key(key) = event {
                        if self.handle_key(key).await? { break; }
                    }
                }
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Event handler
    // -----------------------------------------------------------------------

    fn handle_app_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::ImageStatus(exists) => {
                self.image_exists = exists;
                self.image_status = if exists { "built ✓".into() } else { "not built".into() };
            }
            AppEvent::Versions(cli, patches) => {
                self.cli_version = cli;
                self.patches_version = patches;
            }
            AppEvent::LogLine(l) => {
                self.log.push(l);
                self.log_scroll = self.log.len().saturating_sub(1);
            }
            AppEvent::Done(res) => {
                self.is_busy = false;
                match res {
                    Ok(())  => self.log.push(LogLine::success("Done.")),
                    Err(e)  => self.log.push(LogLine::error(format!("Error: {e}"))),
                }
                self.spawn_status_check();
            }
            AppEvent::AppList(list) => {
                self.apps_loading = false;
                self.log.push(LogLine::info(format!("App list loaded: {} apps", list.len())));
                self.apps = list;
                self.app_sel = 0;
            }
            AppEvent::AppListError(e) => {
                self.apps_loading = false;
                self.log.push(LogLine::error(format!("App list error: {e}")));
            }
            AppEvent::AppName(pkg, name) => {
                if let Some(app) = self.apps.iter_mut().find(|a| a.package == pkg) {
                    app.display_name = name;
                }
            }
            AppEvent::ApkMirrorVersions(versions) => {
                self.dl_versions_loading = false;
                self.dl_versions = versions;
                self.dl_version_sel = 0;
            }
            AppEvent::LibFiles(files) => {
                self.lib_files = files;
                if self.lib_sel >= self.lib_files.len() {
                    self.lib_sel = self.lib_files.len().saturating_sub(1);
                }
            }
            AppEvent::PatchList(list) => {
                self.patch_loading = false;
                let saved = config::patch_selection(&self.patch_package);
                let mut items: Vec<PatchItem> = list.into_iter().map(|p| {
                    let enabled = saved.is_enabled(&p.name, p.enabled_by_default);
                    PatchItem { info: p, enabled }
                }).collect();
                // Enabled patches first, then disabled — stable within each group
                items.sort_by_key(|p| !p.enabled);
                self.patch_items = items;
                self.patch_sel = 0;
            }
            AppEvent::DownloadProgress(p) => {
                self.download_progress = Some(p);
            }
            AppEvent::ImageVersions(v) => {
                self.image_cli     = v.cli_tag().to_string();
                self.image_patches = v.patches_tag().to_string();
            }
            AppEvent::AlreadyUpToDate { cli, patches } => {
                self.is_busy = false;
                self.log.push(LogLine::success(
                    format!("Already up to date — CLI {cli}  |  patches {patches}")
                ));
                self.log.push(LogLine::info("Press  f  to force rebuild anyway.".to_string()));
                self.log_scroll = self.log.len().saturating_sub(1);
            }
            AppEvent::AdbDevice(serial, abi) => {
                self.adb_device     = serial;
                self.adb_device_abi = abi;
            }
            AppEvent::AdbInstalledVersion(v) => {
                self.adb_installed_version = v;
            }
            AppEvent::AdbDone(msg) => {
                self.is_busy = false;
                self.log.push(LogLine::info(msg.clone()));
                self.set_status(msg, false);
            }
            AppEvent::AdbError(e) => {
                self.is_busy = false;
                self.log.push(LogLine::error(format!("adb: {e}")));
                self.set_status(e, true);
            }
            AppEvent::DownloadDone(res) => {
                self.is_busy = false;
                self.download_progress = None;
                match res {
                    Ok(path) => {
                        self.log.push(LogLine::success(
                            format!("Downloaded: {}", path.file_name().unwrap_or_default().to_string_lossy())
                        ));
                        self.refresh_lib();
                        self.screen = Screen::Library;
                    }
                    Err(e) => {
                        self.log.push(LogLine::error(format!("Download failed: {e}")));
                        self.screen = Screen::AppList;
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Key handling
    // -----------------------------------------------------------------------

    async fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Result<bool> {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Ok(true);
        }

        // Search modes intercept keys
        if self.app_search_active {
            return self.handle_app_search_key(key).await;
        }
        if self.dl_search_active {
            return self.handle_dl_search_key(key).await;
        }

        // Settings text field intercepts all keys when editing
        if self.screen == Screen::Settings && self.settings_editing {
            return self.handle_settings_text_key(key).await;
        }

        // Quit guard on Dashboard — first q starts 2s countdown, second q within that window exits
        if self.screen == Screen::Dashboard && (key.code == KeyCode::Char('q') || key.code == KeyCode::Esc) {
            if let Some(t) = self.quit_pending {
                if t.elapsed().as_secs() < 2 {
                    return Ok(true); // confirmed
                }
            }
            self.quit_pending = Some(std::time::Instant::now());
            return Ok(false);
        }
        // Any other key cancels pending quit
        if self.quit_pending.is_some() {
            self.quit_pending = None;
        }

        let back = key.code == KeyCode::Char('q') || key.code == KeyCode::Esc;
        let lib_dialog_open = self.screen == Screen::Library
            && (self.lib_install_confirm || self.lib_delete_confirm);
        if back && !lib_dialog_open {
            match self.screen {
                Screen::Dashboard        => return Ok(true), // fallback, handled above
                Screen::Library          => self.screen = Screen::Dashboard,
                Screen::PatchConfig      => self.screen = Screen::Library,
                Screen::Patching         => { if !self.is_busy { self.screen = Screen::Library; } }
                Screen::AppList          => self.screen = Screen::Dashboard,
                Screen::ApkVersionPicker => self.screen = self.dl_origin.clone(),
                Screen::Downloading      => {}
                Screen::Update           => { if !self.is_busy { self.screen = Screen::Dashboard; } }
                Screen::Settings         => {
                    self.save_settings();
                    self.screen = Screen::Dashboard;
                }
            }
            return Ok(false);
        }

        // Force-rebuild shortcut on Update screen (needs async)
        if self.screen == Screen::Update
            && key.code == KeyCode::Char('f')
            && !self.is_busy
        {
            self.log.clear();
            self.update_force = true;
            self.start_update_force().await;
            return Ok(false);
        }

        match self.screen.clone() {
            Screen::Dashboard        => self.key_dashboard(key).await,
            Screen::Library          => self.key_library(key).await,
            Screen::PatchConfig      => self.key_patch_config(key).await,
            Screen::Patching         => self.key_log_scroll(key),
            Screen::AppList          => self.key_app_list(key).await,
            Screen::ApkVersionPicker => self.key_version_picker(key).await,
            Screen::Downloading      => {}
            Screen::Update           => self.key_log_scroll(key),
            Screen::Settings         => self.key_settings(key),
        }
        Ok(false)
    }

    async fn handle_app_search_key(&mut self, key: crossterm::event::KeyEvent) -> Result<bool> {
        match key.code {
            KeyCode::Esc => { self.app_search_active = false; self.app_search_query.clear(); }
            KeyCode::Enter => { self.app_search_active = false; }
            KeyCode::Backspace => { self.app_search_query.pop(); self.app_sel = 0; }
            KeyCode::Char(c) => { self.app_search_query.push(c); self.app_sel = 0; }
            _ => {}
        }
        Ok(false)
    }

    async fn handle_dl_search_key(&mut self, key: crossterm::event::KeyEvent) -> Result<bool> {
        match key.code {
            KeyCode::Esc => {
                self.dl_search_active = false;
                self.dl_search_query.clear();
                self.dl_version_sel = 0;
            }
            KeyCode::Enter => {
                self.dl_search_active = false;
                // If no RSS results match — search APKMirror HTML
                if !self.dl_search_query.is_empty() && self.filtered_versions().is_empty() {
                    self.search_apkmirror_versions().await;
                }
            }
            KeyCode::Backspace => { self.dl_search_query.pop(); self.dl_version_sel = 0; }
            KeyCode::Char(c)   => { self.dl_search_query.push(c); self.dl_version_sel = 0; }
            _ => {}
        }
        Ok(false)
    }

    async fn key_dashboard(&mut self, key: crossterm::event::KeyEvent) {
        match key.code {
            KeyCode::Char('p') | KeyCode::Enter => {
                self.refresh_lib();
                self.screen = Screen::Library;
            }
            KeyCode::Char('d') => {
                self.screen = Screen::AppList;
                if self.apps.is_empty() {
                    self.load_app_list().await;
                }
            }
            KeyCode::Char('u') if !self.is_busy => {
                self.screen = Screen::Update;
                self.log.clear();
                self.update_force = false;
                self.start_update().await;
            }
            KeyCode::Char('s') => {
                let cfg = crate::config::global_config();
                let idx = crate::config::KNOWN_ARCHES.iter()
                    .position(|&a| a == cfg.arch).unwrap_or(0);
                self.settings_arch_sel = idx;
                self.settings_cursor   = idx;
                self.settings_proxy    = cfg.proxy;
                self.settings_adb_path = cfg.adb_path;
                self.settings_editing  = false;
                self.screen = Screen::Settings;
            }
            _ => {}
        }
    }

    fn key_settings(&mut self, key: crossterm::event::KeyEvent) {
        use crate::config::KNOWN_ARCHES;
        // Total rows: arch entries + proxy + adb_path
        let total = KNOWN_ARCHES.len() + 2;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.settings_cursor = self.settings_cursor.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.settings_cursor + 1 < total {
                    self.settings_cursor += 1;
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if self.settings_cursor < KNOWN_ARCHES.len() {
                    // Arch row — confirm selection
                    self.settings_arch_sel = self.settings_cursor;
                } else {
                    // Text field row — start editing
                    self.settings_editing = true;
                }
            }
            KeyCode::Char('x') | KeyCode::Delete => {
                // Clear current text field
                if self.settings_cursor == KNOWN_ARCHES.len() {
                    self.settings_proxy.clear();
                } else if self.settings_cursor == KNOWN_ARCHES.len() + 1 {
                    self.settings_adb_path.clear();
                }
            }
            _ => {}
        }
    }

    async fn handle_settings_text_key(&mut self, key: crossterm::event::KeyEvent) -> Result<bool> {
        use crate::config::KNOWN_ARCHES;
        match key.code {
            KeyCode::Enter | KeyCode::Esc => { self.settings_editing = false; }
            KeyCode::Backspace => {
                if self.settings_cursor == KNOWN_ARCHES.len() {
                    self.settings_proxy.pop();
                } else {
                    self.settings_adb_path.pop();
                }
            }
            KeyCode::Char(c) => {
                if self.settings_cursor == KNOWN_ARCHES.len() {
                    self.settings_proxy.push(c);
                } else {
                    self.settings_adb_path.push(c);
                }
            }
            _ => {}
        }
        Ok(false)
    }

    fn save_patch_selection(&self) {
        if self.patch_package.is_empty() { return; }
        let enabled:  Vec<String> = self.patch_items.iter()
            .filter(|p| p.enabled  && !p.info.enabled_by_default)
            .map(|p| p.info.name.clone()).collect();
        let disabled: Vec<String> = self.patch_items.iter()
            .filter(|p| !p.enabled && p.info.enabled_by_default)
            .map(|p| p.info.name.clone()).collect();
        config::save_patch_selection(&self.patch_package, &enabled, &disabled);
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_msg = Some((msg.into(), is_error, std::time::Instant::now()));
    }

    fn save_settings(&mut self) {
        let arch     = crate::config::KNOWN_ARCHES[self.settings_arch_sel].to_string();
        let proxy    = self.settings_proxy.trim().to_string();
        let adb_path = self.settings_adb_path.trim().to_string();
        crate::config::update_config(|cfg| {
            cfg.arch     = arch;
            cfg.proxy    = proxy;
            cfg.adb_path = adb_path;
        });
        let _ = crate::config::save_config();
    }

    async fn key_library(&mut self, key: crossterm::event::KeyEvent) {
        // Install confirm intercepts all keys
        if self.lib_install_confirm {
            self.lib_install_confirm = false;
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    if let Some(f) = self.lib_files.get(self.lib_sel) {
                        self.run_adb_install(f.path.clone()).await;
                    }
                }
                _ => {} // any other key including Esc — just close
            }
            return;
        }

        // Delete confirm intercepts all keys
        if self.lib_delete_confirm {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    if let Some(f) = self.lib_files.get(self.lib_sel) {
                        let path = f.path.clone();
                        let _ = std::fs::remove_file(&path);
                    }
                    self.lib_delete_confirm = false;
                    self.refresh_lib();
                }
                _ => { self.lib_delete_confirm = false; }
            }
            return;
        }

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.lib_sel = self.lib_sel.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.lib_sel + 1 < self.lib_files.len() { self.lib_sel += 1; }
            }
            KeyCode::Enter if !self.is_busy => {
                if let Some(f) = self.lib_files.get(self.lib_sel) {
                    if f.is_output || f.is_bundle { return; }
                    let pkg = f.package.clone();
                    self.patch_package = pkg.clone();
                    self.patch_loading = true;
                    self.patch_items.clear();
                    self.screen = Screen::PatchConfig;
                    self.load_patch_list(&pkg).await;
                }
            }
            KeyCode::Char('x') => {
                if !self.lib_files.is_empty() {
                    self.lib_delete_confirm = true;
                }
            }
            KeyCode::Char('a') if !self.is_busy => {
                if let Some(f) = self.lib_files.get(self.lib_sel) {
                    self.run_adb_push(f.path.clone()).await;
                }
            }
            KeyCode::Char('i') if !self.is_busy => {
                if let Some(f) = self.lib_files.get(self.lib_sel) {
                    let pkg = f.package.clone();
                    self.lib_install_confirm = true;
                    self.fetch_installed_version(&pkg).await;
                }
            }
            KeyCode::Char('d') => {
                // Jump straight to version picker for this file's app if configured,
                // otherwise fall back to the full app list.
                if let Some(file) = self.lib_files.get(self.lib_sel) {
                    let pkg = file.package.clone();
                    let map = crate::config::apkmirror_map();
                    if let Some(info) = map.get(&pkg).filter(|i| i.is_configured()) {
                        let org  = info.org.clone();
                        let repo = info.repo.clone();
                        self.dl_package = pkg.clone();
                        self.dl_info    = Some(info.clone());
                        self.dl_origin  = Screen::Library;
                        self.dl_versions.clear();
                        self.dl_version_sel = 0;
                        self.dl_search_query.clear();
                        self.dl_versions_loading = true;
                        self.screen = Screen::ApkVersionPicker;
                        self.load_apkmirror_versions(&org, &repo).await;
                        return;
                    }
                }
                // Fallback: show full app list
                self.screen = Screen::AppList;
                if self.apps.is_empty() {
                    self.load_app_list().await;
                }
            }
            _ => {}
        }
    }

    async fn key_patch_config(&mut self, key: crossterm::event::KeyEvent) {
        if self.patch_loading { return; }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.patch_sel = self.patch_sel.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.patch_sel + 1 < self.patch_items.len() { self.patch_sel += 1; }
            }
            KeyCode::Char(' ') => {
                if let Some(item) = self.patch_items.get_mut(self.patch_sel) {
                    item.enabled = !item.enabled;
                }
                self.save_patch_selection();
            }
            KeyCode::Enter if !self.is_busy => {
                if let Some(f) = self.lib_files.get(self.lib_sel) {
                    let apk = f.path.clone();
                    self.log.clear();
                    self.screen = Screen::Patching;
                    self.start_patch(apk).await;
                }
            }
            _ => {}
        }
    }

    async fn key_app_list(&mut self, key: crossterm::event::KeyEvent) {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.app_sel = self.app_sel.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.filtered_apps().len().saturating_sub(1);
                if self.app_sel < max { self.app_sel += 1; }
            }
            KeyCode::Enter => {
                if let Some(app) = self.selected_app() {
                    if !app.can_download() { return; }
                    let pkg  = app.package.clone();
                    let info = app.apkmirror.as_ref().unwrap().clone();
                    let org  = info.org.clone();
                    let repo = info.repo.clone();
                    self.dl_package = pkg;
                    self.dl_info    = Some(info);
                    self.dl_origin  = Screen::AppList;
                    self.dl_versions.clear();
                    self.dl_version_sel = 0;
                    self.dl_search_query.clear();
                    self.dl_versions_loading = true;
                    self.screen = Screen::ApkVersionPicker;
                    self.load_apkmirror_versions(&org, &repo).await;
                }
            }
            KeyCode::Char('/') => { self.app_search_active = true; }
            _ => {}
        }
    }

    async fn key_version_picker(&mut self, key: crossterm::event::KeyEvent) {
        if self.dl_versions_loading { return; }
        let filtered = self.filtered_versions();
        let count = filtered.len();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.dl_version_sel = self.dl_version_sel.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.dl_version_sel + 1 < count { self.dl_version_sel += 1; }
            }
            KeyCode::Char('/') => { self.dl_search_active = true; }
            KeyCode::Enter => {
                let version = match filtered.get(self.dl_version_sel) {
                    Some(v) => (*v).clone(),
                    None    => return,
                };
                let package = self.dl_package.clone();
                let info = match self.dl_info.clone() {
                    Some(i) => i,
                    None    => return,
                };
                self.screen = Screen::Downloading;
                self.download_progress = None;
                self.start_download(package, info, version).await;
            }
            _ => {}
        }
    }

    fn key_log_scroll(&mut self, key: crossterm::event::KeyEvent) {
        match key.code {
            KeyCode::Up   | KeyCode::Char('k') => {
                self.log_scroll = self.log_scroll.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.log_scroll + 1 < self.log.len() { self.log_scroll += 1; }
            }

            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // Background tasks
    // -----------------------------------------------------------------------

    fn poll_adb_device(&self) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            loop {
                let serial = crate::adb::first_device().await.ok();
                let abi = match &serial {
                    Some(s) => crate::adb::device_abi(s).await.ok(),
                    None    => None,
                };
                if tx.send(AppEvent::AdbDevice(serial, abi)).await.is_err() {
                    break; // channel closed — app exited
                }
                tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
            }
        });
    }

    async fn fetch_installed_version(&mut self, package: &str) {
        self.adb_installed_version = None; // None = loading indicator
        let tx  = self.tx.clone();
        let pkg = package.to_string();
        tokio::spawn(async move {
            // Ok(Some(ver)) = installed, Ok(None) = not installed, Err = no device
            let version = match crate::adb::installed_version(&pkg).await {
                Ok(v)  => v.or(Some(String::new())), // Some("") = not installed
                Err(_) => Some(String::new()),        // no device — show "not installed"
            };
            let _ = tx.send(AppEvent::AdbInstalledVersion(version)).await;
        });
    }

    fn spawn_status_check(&self) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let (exists, img_versions) = tokio::join!(
                docker::image_exists(),
                docker::image_versions(),
            );
            let _ = tx.send(AppEvent::ImageStatus(exists)).await;
            if let Some(v) = img_versions {
                let _ = tx.send(AppEvent::ImageVersions(v)).await;
            }
            let (cli, patches) = tokio::join!(github::latest_cli(), github::latest_patches());
            if let (Ok(c), Ok(p)) = (cli, patches) {
                let _ = tx.send(AppEvent::Versions(c.tag, p.tag)).await;
            }
        });
    }

    async fn load_app_list(&mut self) {
        self.apps_loading = true;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            match docker::list_versions().await {
                Ok(list) => {
                    let entries: Vec<AppEntry> = list.into_iter()
                        .map(AppEntry::from_version_info).collect();
                    let _ = tx.send(AppEvent::AppList(entries.clone())).await;

                    // Fetch human names from RSS — fire-and-forget, each updates independently
                    let map = apkmirror_map();
                    for entry in &entries {
                        if let Some(info) = map.get(&entry.package) {
                            if info.is_configured() {
                                let tx2  = tx.clone();
                                let pkg  = entry.package.clone();
                                let org  = info.org.clone();
                                let repo = info.repo.clone();
                                tokio::spawn(async move {
                                    if let Some(name) = apkmirror::app_display_name(&org, &repo).await {
                                        let _ = tx2.send(AppEvent::AppName(pkg, name)).await;
                                    }
                                });
                            }
                        }
                    }
                }
                Err(e) => { let _ = tx.send(AppEvent::AppListError(e.to_string())).await; }
            }
        });
    }

    async fn load_apkmirror_versions(&mut self, org: &str, repo: &str) {
        let tx   = self.tx.clone();
        let org  = org.to_string();
        let repo = repo.to_string();
        tokio::spawn(async move {
            match apkmirror::get_versions(&org, &repo).await {
                Ok(v)  => { let _ = tx.send(AppEvent::ApkMirrorVersions(v)).await; }
                Err(e) => {
                    let _ = tx.send(AppEvent::ApkMirrorVersions(vec![])).await;
                    let _ = tx.send(AppEvent::LogLine(LogLine::error(format!("APKMirror: {e}")))).await;
                }
            }
        });
    }

    async fn search_apkmirror_versions(&mut self) {
        let info = match self.dl_info.clone().filter(|i| i.is_configured()) {
            Some(i) => i,
            None    => match self.selected_app().and_then(|a| a.apkmirror.clone()).filter(|i| i.is_configured()) {
                Some(i) => i,
                None    => return,
            }
        };
        let query = self.dl_search_query.clone();
        self.dl_versions_loading = true;
        let tx   = self.tx.clone();
        let org  = info.org.clone();
        let repo = info.repo.clone();
        tokio::spawn(async move {
            match apkmirror::search_versions(&org, &repo, &query).await {
                Ok(v) => { let _ = tx.send(AppEvent::ApkMirrorVersions(v)).await; }
                Err(e) => {
                    let _ = tx.send(AppEvent::ApkMirrorVersions(vec![])).await;
                    let _ = tx.send(AppEvent::LogLine(LogLine::error(format!("APKMirror search: {e}")))).await;
                }
            }
        });
    }

    async fn load_patch_list(&mut self, package: &str) {
        let tx  = self.tx.clone();
        let pkg = package.to_string();
        tokio::spawn(async move {
            match docker::list_patches(&pkg).await {
                Ok(list) => { let _ = tx.send(AppEvent::PatchList(list)).await; }
                Err(e)   => { let _ = tx.send(AppEvent::LogLine(LogLine::error(e.to_string()))).await; }
            }
        });
    }

    fn refresh_lib(&mut self) {
        let apks = apks_dir();
        let out  = output_dir();
        let is_apk_or_apks = |p: &std::path::PathBuf| {
            matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(),
                Some("apk") | Some("apks"))
        };

        let mut files: Vec<LibFile> = std::fs::read_dir(&apks)
            .into_iter().flatten().flatten()
            .map(|e| e.path())
            .filter(|p| is_apk_or_apks(p))
            .filter_map(LibFile::from_path)
            .collect();

        if let Ok(rd) = std::fs::read_dir(&out) {
            for entry in rd.flatten() {
                let p = entry.path();
                if is_apk_or_apks(&p) {
                    if let Some(f) = LibFile::from_path(p) {
                        files.push(f);
                    }
                }
            }
        }

        files.sort_by(|a, b| a.package.cmp(&b.package).then(a.version.cmp(&b.version)));
        let tx = self.tx.clone();
        let _ = tx.try_send(AppEvent::LibFiles(files));
    }

    async fn start_update(&mut self) {
        self.start_update_inner(false).await;
    }

    async fn start_update_force(&mut self) {
        self.start_update_inner(true).await;
    }

    async fn start_update_inner(&mut self, force: bool) {
        if self.is_busy { return; }
        self.is_busy = true;
        let tx = self.tx.clone();
        let _ = tx.send(AppEvent::LogLine(LogLine::info("Fetching latest versions…".to_string()))).await;
        let work_dir   = crate::config::work_dir();
        let image_cli  = self.image_cli.clone();
        let image_patches = self.image_patches.clone();
        tokio::spawn(async move {
            let cli = match github::latest_cli().await {
                Ok(r)  => r,
                Err(e) => { let _ = tx.send(AppEvent::Done(Err(e.to_string()))).await; return; }
            };
            let patches = match github::latest_patches().await {
                Ok(r)  => r,
                Err(e) => { let _ = tx.send(AppEvent::Done(Err(e.to_string()))).await; return; }
            };

            let _ = tx.send(AppEvent::LogLine(LogLine::info(
                format!("Latest:  CLI {}  |  patches {}", cli.tag, patches.tag)
            ))).await;

            // Check if the local image already has these versions
            let strip_v = |s: &str| s.trim_start_matches('v').to_string();
            if !force && !image_cli.is_empty() && !image_patches.is_empty()
                && strip_v(&image_cli) == strip_v(&cli.tag)
                && strip_v(&image_patches) == strip_v(&patches.tag)
            {
                let _ = tx.send(AppEvent::AlreadyUpToDate {
                    cli:     cli.tag.clone(),
                    patches: patches.tag.clone(),
                }).await;
                return;
            }

            if !image_cli.is_empty() {
                let _ = tx.send(AppEvent::LogLine(LogLine::info(
                    format!("Image:   CLI {}  |  patches {}", image_cli, image_patches)
                ))).await;
            }

            let _ = tx.send(AppEvent::LogLine(LogLine::info("Building Docker image…".to_string()))).await;
            let tx2 = tx.clone();
            let result = docker::build_image(
                &work_dir,
                &cli.asset.download_url, &cli.asset.name,
                &patches.asset.download_url, &patches.asset.name,
                move |line| {
                    let tx3 = tx2.clone();
                    tokio::spawn(async move { let _ = tx3.send(AppEvent::LogLine(LogLine::docker(line))).await; });
                },
            ).await;
            let _ = tx.send(AppEvent::Done(result.map_err(|e| e.to_string()))).await;
        });
    }

    async fn start_patch(&mut self, apk: PathBuf) {
        if self.is_busy { return; }
        self.is_busy = true;
        let tx  = self.tx.clone();
        let out = output_dir();
        let enabled: Vec<String> = self.patch_items.iter()
            .filter(|p| p.enabled)
            .map(|p| p.info.name.clone())
            .collect();
        let _ = tx.send(AppEvent::LogLine(LogLine::info(
            format!("Patching {} with {} patches…",
                apk.file_name().unwrap_or_default().to_string_lossy(),
                enabled.len())
        ))).await;
        tokio::spawn(async move {
            std::fs::create_dir_all(&out).ok();
            let tx2 = tx.clone();
            let result = docker::run_patch(&apk, &out, move |line| {
                let tx3 = tx2.clone();
                tokio::spawn(async move { let _ = tx3.send(AppEvent::LogLine(LogLine::docker(line))).await; });
            }).await;
            let _ = tx.send(AppEvent::Done(result.map_err(|e| e.to_string()))).await;
        });
    }

    async fn start_download(&mut self, package: String, info: ApkMirrorInfo, version: AppVersion) {
        if self.is_busy { return; }
        self.is_busy = true;
        let tx   = self.tx.clone();
        let dest = apks_dir();
        let arch = crate::config::global_config().arch;
        tokio::spawn(async move {
            std::fs::create_dir_all(&dest).ok();
            let tx2 = tx.clone();
            let result = apkmirror::download_version(
                &info.org, &info.repo, &package,
                &version.version, &arch,
                &dest,
                move |s| emit_download_status(&tx2, s),
            ).await;
            let _ = tx.send(AppEvent::DownloadDone(result.map_err(|e| e.to_string()))).await;
        });
    }
    async fn run_adb_push(&mut self, path: std::path::PathBuf) {
        let adb_path = crate::config::global_config().adb_path;
        if adb_path.is_empty() {
            let msg = "ADB push path not set — configure it in Settings (s)".to_string();
            self.log.push(LogLine::error(msg.clone()));
            self.set_status(msg, true);
            return;
        }
        self.is_busy = true;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            match crate::adb::push(&path, &adb_path).await {
                Ok(msg)  => { let _ = tx.send(AppEvent::AdbDone(msg)).await; }
                Err(e)   => { let _ = tx.send(AppEvent::AdbError(e.to_string())).await; }
            }
        });
    }

    async fn run_adb_install(&mut self, path: std::path::PathBuf) {
        self.is_busy = true;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            match crate::adb::install(&path).await {
                Ok(msg)  => { let _ = tx.send(AppEvent::AdbDone(msg)).await; }
                Err(e)   => { let _ = tx.send(AppEvent::AdbError(e.to_string())).await; }
            }
        });
    }
}

fn emit_download_status(tx: &mpsc::Sender<AppEvent>, status: DownloadStatus) {
    let event = match status {
        DownloadStatus::FetchingVersions =>
            AppEvent::DownloadProgress(DownloadProgress {
                filename: String::new(), downloaded: 0, total: None,
                status: "Fetching versions…".into(),
            }),
        DownloadStatus::FetchingVariants(v) =>
            AppEvent::DownloadProgress(DownloadProgress {
                filename: String::new(), downloaded: 0, total: None,
                status: format!("Version: {v} — fetching variants…"),
            }),
        DownloadStatus::ResolvingUrl =>
            AppEvent::DownloadProgress(DownloadProgress {
                filename: String::new(), downloaded: 0, total: None,
                status: "Resolving download URL…".into(),
            }),
        DownloadStatus::Downloading { filename, downloaded, total } =>
            AppEvent::DownloadProgress(DownloadProgress {
                filename, downloaded, total, status: "Downloading…".into(),
            }),
    };
    let tx = tx.clone();
    tokio::spawn(async move { let _ = tx.send(event).await; });
}
