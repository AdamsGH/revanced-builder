use anyhow::{Context, Result};
use clap::Subcommand;
use std::path::PathBuf;

use crate::{adb, apkmirror, config, docker, github};

// ============================================================================
// Command definitions
// ============================================================================

#[derive(Subcommand)]
pub enum Command {
    /// Launch interactive TUI (default when no subcommand given)
    Tui,

    /// Pull latest CLI + patches and rebuild the Docker image
    Update {
        /// Force rebuild even if already up to date
        #[arg(short, long)]
        force: bool,
    },

    /// Download an APK from APKMirror
    Download {
        /// Android package name, e.g. com.google.android.youtube
        package: String,
        /// Target architecture (default: from config)
        #[arg(long)]
        arch: Option<String>,
        /// Specific version to download (default: recommended by patches)
        #[arg(long)]
        version: Option<String>,
        /// List available versions instead of downloading
        #[arg(long)]
        list: bool,
    },

    /// Patch an APK file
    Patch {
        /// Path to input APK, or package name to auto-find in apks/
        apk: String,
        /// Output directory (default: apks/output/)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Comma-separated patch names to enable (overrides saved selection)
        #[arg(long)]
        enable: Option<String>,
        /// Comma-separated patch names to disable (overrides saved selection)
        #[arg(long)]
        disable: Option<String>,
        /// Show what would be patched without running
        #[arg(long)]
        dry_run: bool,
    },

    /// List patches for a package
    List {
        /// Android package name
        package: String,
        /// Show only enabled patches (default + saved selection)
        #[arg(long)]
        enabled: bool,
        /// Filter by name substring
        #[arg(long)]
        filter: Option<String>,
    },

    /// List supported packages and their recommended versions
    Versions {
        /// Show only a specific package
        package: Option<String>,
    },

    /// Push APK to device via ADB
    Push {
        /// Path to APK/APKS, or package name to auto-find in apks/
        file: String,
        /// Remote directory on device (default: from config)
        #[arg(long)]
        dest: Option<String>,
    },

    /// Install APK on device via ADB
    Install {
        /// Path to APK/APKS, or package name to auto-find in apks/
        file: String,
    },

    /// Show or edit configuration
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },

    /// Show current status
    Status,
}

#[derive(Subcommand)]
pub enum ConfigAction {
    /// Show current config values
    Show,
    /// Set a config value (keys: arch, proxy, adb-path)
    Set { key: String, value: String },
}

// ============================================================================
// Dispatch
// ============================================================================

pub async fn run(cmd: Command) -> Result<()> {
    match cmd {
        Command::Tui => crate::tui::run().await?,
        Command::Update { force } => cmd_update(force).await?,
        Command::Download { package, arch, version, list } => cmd_download(package, arch, version, list).await?,
        Command::Patch { apk, out, enable, disable, dry_run } => cmd_patch(apk, out, enable, disable, dry_run).await?,
        Command::List { package, enabled, filter } => cmd_list(package, enabled, filter).await?,
        Command::Versions { package } => cmd_versions(package).await?,
        Command::Push { file, dest } => cmd_push(file, dest).await?,
        Command::Install { file } => cmd_install(file).await?,
        Command::Config { action } => cmd_config(action)?,
        Command::Status => cmd_status().await?,
    }
    Ok(())
}

// ============================================================================
// update
// ============================================================================

async fn cmd_update(force: bool) -> Result<()> {
    println!("Fetching latest release info…");
    let (cli_rel, patches_rel) = tokio::try_join!(
        github::latest_cli(),
        github::latest_patches(),
    )?;
    println!("  CLI:     {}", cli_rel.tag);
    println!("  Patches: {}", patches_rel.tag);

    if !force {
        if let Some(v) = docker::image_versions().await {
            let strip = |s: &str| s.trim_start_matches('v').to_string();
            if strip(v.cli_tag()) == strip(&cli_rel.tag)
                && strip(v.patches_tag()) == strip(&patches_rel.tag)
            {
                println!("Already up to date. Use --force to rebuild.");
                return Ok(());
            }
        }
    }

    println!("Building Docker image…");
    let work = config::work_dir();
    docker::build_image(
        &work,
        &cli_rel.asset.download_url,
        &cli_rel.asset.name,
        &patches_rel.asset.download_url,
        &patches_rel.asset.name,
        |line| println!("{line}"),
    ).await?;
    println!("✓ Done.");
    Ok(())
}

// ============================================================================
// download
// ============================================================================

async fn cmd_download(
    package: String,
    arch: Option<String>,
    version: Option<String>,
    list: bool,
) -> Result<()> {
    let cfg  = config::global_config();
    let arch = arch.unwrap_or_else(|| cfg.arch.clone());
    let map  = config::apkmirror_map();
    let info = map.get(&package)
        .with_context(|| format!("Package '{package}' not configured — check config"))?
        .clone();

    if !info.is_configured() {
        anyhow::bail!("Package '{package}' has no APKMirror org/repo configured");
    }

    if list {
        println!("Fetching versions for {package}…");
        let versions = apkmirror::get_versions(&info.org, &info.repo).await?;
        let recommended = recommended_version(&package).await;
        for v in &versions {
            let marker = if Some(&v.version) == recommended.as_ref() { " ★" } else { "" };
            println!("  {}{marker}", v.name);
        }
        return Ok(());
    }

    let dest_dir = config::apks_dir();
    std::fs::create_dir_all(&dest_dir)?;

    let progress = make_progress_printer();

    let ver = if version.is_some() {
        version
    } else {
        let rec = recommended_version(&package).await;
        if let Some(ref v) = rec {
            println!("Using recommended version: {v}");
        }
        rec
    };

    let result = if let Some(ver) = ver {
        apkmirror::download_version(&info.org, &info.repo, &package, &ver, &arch, &dest_dir, progress).await
    } else {
        apkmirror::download_latest(&info.org, &info.repo, &package, &arch, &dest_dir, progress).await
    };

    match result {
        Ok(path) => println!("\n✓ Saved: {}", path.display()),
        Err(e)   => anyhow::bail!("Download failed: {e}"),
    }
    Ok(())
}

// ============================================================================
// patch
// ============================================================================

async fn cmd_patch(
    apk: String,
    out: Option<PathBuf>,
    enable: Option<String>,
    disable: Option<String>,
    dry_run: bool,
) -> Result<()> {
    ensure_image().await?;

    let apk_path = resolve_apk_path(&apk)?;
    // Derive full package name from short stem (e.g. "youtube" → "com.google.android.youtube")
    let short = apk_path.file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.split('_').next())
        .unwrap_or("unknown");
    let package = config::apkmirror_map()
        .into_keys()
        .find(|pkg| pkg.rsplit('.').next().map(|s| s == short).unwrap_or(false))
        .unwrap_or_else(|| short.to_string());

    let out_dir = out.unwrap_or_else(|| config::output_dir());

    let saved   = config::patch_selection(&package);
    let patches = docker::list_patches(&package).await?;

    let extra_enabled:  Vec<&str> = enable.as_deref().map(|s| s.split(',').map(str::trim).collect()).unwrap_or_default();
    let extra_disabled: Vec<&str> = disable.as_deref().map(|s| s.split(',').map(str::trim).collect()).unwrap_or_default();

    let enabled: Vec<String> = patches.iter()
        .filter(|p| {
            if extra_enabled.iter().any(|&e| e == p.name)  { return true;  }
            if extra_disabled.iter().any(|&e| e == p.name) { return false; }
            saved.is_enabled(&p.name, p.enabled_by_default)
        })
        .map(|p| p.name.clone())
        .collect();

    println!("APK:     {}", apk_path.display());
    println!("Output:  {}", out_dir.display());
    println!("Patches: {} enabled", enabled.len());
    for name in &enabled {
        println!("  ● {name}");
    }

    if dry_run {
        println!("\n(dry run — not patching)");
        return Ok(());
    }

    std::fs::create_dir_all(&out_dir)?;
    docker::run_patch(&apk_path, &out_dir, |line| println!("{line}")).await?;
    println!("✓ Done.");
    Ok(())
}

// ============================================================================
// list
// ============================================================================

async fn cmd_list(
    package: String,
    only_enabled: bool,
    filter: Option<String>,
) -> Result<()> {
    ensure_image().await?;
    let patches = docker::list_patches(&package).await?;
    let saved   = config::patch_selection(&package);
    let filter  = filter.as_deref().unwrap_or("").to_lowercase();

    let mut shown = 0;
    for p in &patches {
        let effective = saved.is_enabled(&p.name, p.enabled_by_default);
        if only_enabled && !effective { continue; }
        if !filter.is_empty() && !p.name.to_lowercase().contains(&filter) { continue; }

        let mark = if effective { "●" } else { "○" };
        let saved_note = match (effective, p.enabled_by_default) {
            (true,  false) => " [+saved]",
            (false, true)  => " [-saved]",
            _              => "",
        };
        println!("{mark} {}{saved_note}", p.name);
        shown += 1;
    }
    println!("\n{shown}/{} patches", patches.len());
    Ok(())
}

// ============================================================================
// versions
// ============================================================================

async fn cmd_versions(package: Option<String>) -> Result<()> {
    ensure_image().await?;
    let versions = if let Some(pkg) = package {
        vec![docker::list_versions_for(&pkg).await?]
    } else {
        docker::list_versions().await?
    };
    for v in &versions {
        println!("{:<55} {}", v.package, v.recommended_version());
    }
    Ok(())
}

// ============================================================================
// push
// ============================================================================

async fn cmd_push(file: String, dest: Option<String>) -> Result<()> {
    let path = resolve_apk_path(&file)?;
    let cfg  = config::global_config();
    let remote_dir = dest
        .or_else(|| Some(cfg.adb_path.clone()).filter(|s| !s.is_empty()))
        .context("No ADB push path — use --dest or set adb-path in config")?;

    println!("Pushing {} → {remote_dir}…", path.display());
    adb::push(&path, &remote_dir).await?;
    println!("✓ Pushed to {remote_dir}/{}", path.file_name().unwrap().to_string_lossy());
    Ok(())
}

// ============================================================================
// install
// ============================================================================

async fn cmd_install(file: String) -> Result<()> {
    let path = resolve_apk_path(&file)?;
    println!("Installing {}…", path.display());
    adb::install(&path).await?;
    println!("✓ Installed.");
    Ok(())
}

// ============================================================================
// config
// ============================================================================

fn cmd_config(action: Option<ConfigAction>) -> Result<()> {
    match action.unwrap_or(ConfigAction::Show) {
        ConfigAction::Show => {
            let cfg = config::global_config();
            println!("arch:     {}", cfg.arch);
            println!("proxy:    {}", if cfg.proxy.is_empty() { "(none)" } else { &cfg.proxy });
            println!("adb-path: {}", cfg.adb_path);
            println!("apps:     {}", cfg.apps.len());
            let path = dirs::config_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("revanced").join("config.toml");
            println!("file:     {}", path.display());
        }
        ConfigAction::Set { key, value } => {
            match key.as_str() {
                "arch" => {
                    if !config::KNOWN_ARCHES.contains(&value.as_str()) {
                        anyhow::bail!("Unknown arch '{value}'. Valid: {}", config::KNOWN_ARCHES.join(", "));
                    }
                    config::update_config(|c| c.arch = value.clone());
                }
                "proxy" => config::update_config(|c| c.proxy = value.clone()),
                "adb-path" | "adb_path" => config::update_config(|c| c.adb_path = value.clone()),
                _ => anyhow::bail!("Unknown key '{key}'. Valid: arch, proxy, adb-path"),
            }
            config::save_config()?;
            println!("✓ {key} = {value}");
        }
    }
    Ok(())
}

// ============================================================================
// status
// ============================================================================

async fn cmd_status() -> Result<()> {
    if let Some(v) = docker::image_versions().await {
        println!("Image:    revanced-builder:latest ✓");
        println!("  CLI:     {}", v.cli_tag());
        println!("  Patches: {}", v.patches_tag());
    } else if docker::image_exists().await {
        println!("Image:    revanced-builder:latest (no version labels)");
    } else {
        println!("Image:    not built — run `revanced update`");
    }

    let cfg = config::global_config();
    println!("Arch:     {}", cfg.arch);
    println!("Proxy:    {}", if cfg.proxy.is_empty() { "(none)".into() } else { cfg.proxy });

    match adb::first_device().await {
        Ok(serial) => {
            let abi = adb::device_abi(&serial).await.unwrap_or_else(|_| "unknown".into());
            println!("ADB:      {serial} ({abi})");
        }
        Err(_) => println!("ADB:      no device"),
    }

    let apks_dir = config::apks_dir();
    let count = std::fs::read_dir(&apks_dir)
        .map(|d| d.filter_map(|e| e.ok())
            .filter(|e| { let n = e.file_name(); let s = n.to_string_lossy();
                s.ends_with(".apk") || s.ends_with(".apks") })
            .count())
        .unwrap_or(0);
    println!("Library:  {count} APK(s) in {}", apks_dir.display());

    Ok(())
}

// ============================================================================
// Helpers
// ============================================================================

async fn ensure_image() -> Result<()> {
    if !docker::image_exists().await {
        anyhow::bail!("Docker image not built — run `revanced update` first");
    }
    Ok(())
}

/// Resolve input to an APK path:
/// - existing path → use directly
/// - package name (contains '.') → find latest matching file in apks/
/// - bare filename → look in apks/
fn resolve_apk_path(input: &str) -> Result<PathBuf> {
    let p = PathBuf::from(input);
    if p.exists() { return Ok(p); }

    let apks_dir = config::apks_dir();

    if input.contains('.') {
        // Could be package name or filename with extension
        let short = input.rsplit('.').next().unwrap_or(input);
        // If it ends with .apk/.apks treat as filename
        if input.ends_with(".apk") || input.ends_with(".apks") {
            let candidate = apks_dir.join(input);
            if candidate.exists() { return Ok(candidate); }
        }
        // Search by package short name
        let mut candidates: Vec<PathBuf> = Vec::new();
        for dir in [&apks_dir, &apks_dir.join("output")] {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if (name.ends_with(".apk") || name.ends_with(".apks")) && name.starts_with(short) {
                        candidates.push(e.path());
                    }
                }
            }
        }
        if candidates.is_empty() {
            anyhow::bail!("No APK found for '{input}' in {}", apks_dir.display());
        }
        candidates.sort_by_key(|p| {
            p.metadata().and_then(|m| m.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH)
        });
        return Ok(candidates.pop().unwrap());
    }

    anyhow::bail!("File not found: {input}")
}

async fn recommended_version(package: &str) -> Option<String> {
    if !docker::image_exists().await { return None; }
    docker::list_versions_for(package).await.ok()
        .map(|v| v.recommended_version().to_string())
        .filter(|v| !v.is_empty() && v != "any")
}

fn make_progress_printer() -> impl FnMut(apkmirror::DownloadStatus) {
    move |s: apkmirror::DownloadStatus| {
        use apkmirror::DownloadStatus::*;
        match s {
            FetchingVersions        => println!("Fetching versions…"),
            FetchingVariants(v)     => println!("Version: {v} — fetching variants…"),
            ResolvingUrl            => println!("Resolving download URL…"),
            Downloading { filename, downloaded, total } => {
                let mb = downloaded as f64 / 1_048_576.0;
                let label = if let Some(t) = total {
                    format!("{mb:.1}/{:.1} MB", t as f64 / 1_048_576.0)
                } else {
                    format!("{mb:.1} MB")
                };
                print!("\r  {filename}  {label}   ");
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
        }
    }
}
