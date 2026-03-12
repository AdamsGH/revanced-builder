use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

pub const IMAGE_NAME: &str = "revanced-builder";
pub const IMAGE_TAG: &str = "latest";

pub fn image_ref() -> String {
    format!("{IMAGE_NAME}:{IMAGE_TAG}")
}

/// Versions baked into the local Docker image via LABELs.
#[derive(Debug, Clone, Default)]
pub struct ImageVersions {
    /// Value of label `revanced.cli.version`, e.g. `revanced-cli-5.0.1-all.jar`
    pub cli: String,
    /// Value of label `revanced.patches.version`, e.g. `patches-5.50.2.rvp`
    pub patches: String,
}

impl ImageVersions {
    /// Extract bare semver tag from a filename like `revanced-cli-5.0.1-all.jar` → `5.0.1`
    pub fn cli_tag(&self) -> &str {
        tag_from_filename(&self.cli)
    }
    /// Extract bare semver tag from a filename like `patches-5.50.2.rvp` → `5.50.2`
    pub fn patches_tag(&self) -> &str {
        tag_from_filename(&self.patches)
    }
}

fn tag_from_filename(name: &str) -> &str {
    // Find the first segment that looks like a semver: starts with digit and contains a dot.
    // e.g. "revanced-cli-5.0.1-all.jar"  → split by '-' → "5.0.1"
    //      "patches-5.50.2.rvp"          → split by '-' → "5.50.2.rvp" → trim to "5.50.2"
    for part in name.split('-') {
        if part.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
            && part.contains('.')
        {
            // Keep only leading digits-and-dots, stop at first other char (e.g. '.', 'r' in ".rvp")
            // But we want to stop at the *last* run of digit.digit.digit, so trim trailing dots too.
            let semver_end = part
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(part.len());
            let semver = &part[..semver_end];
            return semver.trim_end_matches('.');
        }
    }
    name
}

/// Read the `revanced.*` labels from the local image.
/// Returns `None` if the image doesn't exist or has no labels.
pub async fn image_versions() -> Option<ImageVersions> {
    let out = Command::new("docker")
        .args([
            "inspect",
            "--format",
            "{{index .Config.Labels \"revanced.cli.version\"}}|{{index .Config.Labels \"revanced.patches.version\"}}",
            &image_ref(),
        ])
        .output()
        .await
        .ok()?;

    if !out.status.success() { return None; }
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.trim();
    if text.is_empty() || text == "|" { return None; }

    let mut parts = text.splitn(2, '|');
    let cli     = parts.next().unwrap_or("").trim().to_string();
    let patches = parts.next().unwrap_or("").trim().to_string();
    if cli.is_empty() && patches.is_empty() { return None; }

    Some(ImageVersions { cli, patches })
}

/// Check whether the revanced-builder image exists locally.
pub async fn image_exists() -> bool {
    Command::new("docker")
        .args(["image", "inspect", &image_ref()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// docker build
// ---------------------------------------------------------------------------

pub async fn build_image<F>(
    dockerfile_dir: &Path,
    cli_url: &str,
    cli_name: &str,
    patches_url: &str,
    patches_name: &str,
    mut on_line: F,
) -> Result<()>
where
    F: FnMut(String),
{
    let mut child = Command::new("docker")
        .args([
            "build",
            "--no-cache",
            "--build-arg", &format!("CLI_URL={cli_url}"),
            "--build-arg", &format!("CLI_NAME={cli_name}"),
            "--build-arg", &format!("PATCHES_URL={patches_url}"),
            "--build-arg", &format!("PATCHES_NAME={patches_name}"),
            "-t", &image_ref(),
            ".",
        ])
        .current_dir(dockerfile_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn docker build")?;

    drain_child(&mut child, &mut on_line).await?;

    let status = child.wait().await?;
    if !status.success() {
        bail!("docker build failed with exit code {:?}", status.code());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// docker run — patch
// ---------------------------------------------------------------------------

pub async fn run_patch<F>(apk_path: &Path, output_dir: &Path, mut on_line: F) -> Result<()>
where
    F: FnMut(String),
{
    let apk_abs = apk_path
        .canonicalize()
        .with_context(|| format!("APK not found: {}", apk_path.display()))?;
    let out_abs = output_dir
        .canonicalize()
        .with_context(|| format!("Output dir not found: {}", output_dir.display()))?;

    let apk_name = apk_abs
        .file_name()
        .context("APK has no filename")?
        .to_string_lossy()
        .to_string();
    let stem = apk_abs.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let output_name = format!("{stem}-patched.apk");

    let apk_vol = format!("{}:/input/{apk_name}:ro", apk_abs.display());
    let out_vol = format!("{}:/output", out_abs.display());

    let mut child = Command::new("docker")
        .args(["run", "--rm", "-v", &apk_vol, "-v", &out_vol, &image_ref(), &apk_name, &output_name])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn docker run")?;

    drain_child(&mut child, &mut on_line).await?;

    let status = child.wait().await?;
    if !status.success() {
        bail!("Patching failed with exit code {:?}", status.code());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// list-versions — what the patches support
// ---------------------------------------------------------------------------

/// One app entry from `revanced-cli list-versions`.
#[derive(Debug, Clone)]
pub struct AppVersionInfo {
    pub package: String,
    /// Sorted by patch count descending. Empty vec means "Any version".
    pub recommended: Vec<RecommendedVersion>,
}

#[derive(Debug, Clone)]
pub struct RecommendedVersion {
    pub version: String,
    #[allow(dead_code)]
    pub patch_count: usize,
}

impl AppVersionInfo {
    /// The top recommended version string, or "any" if unconstrained.
    pub fn recommended_version(&self) -> &str {
        self.recommended.first().map(|v| v.version.as_str()).unwrap_or("any")
    }

    #[allow(dead_code)]
    pub fn is_any(&self) -> bool {
        self.recommended.is_empty()
    }
}

pub async fn list_versions() -> Result<Vec<AppVersionInfo>> {
    let output = Command::new("docker")
        .args([
            "run", "--rm",
            "--entrypoint", "sh",
            &image_ref(),
            "-c", "java -jar /revanced/*.jar list-versions /revanced/*.rvp 2>&1",
        ])
        .output()
        .await
        .context("Failed to run docker for list-versions")?;

    parse_list_versions(&String::from_utf8_lossy(&output.stdout))
}

pub async fn list_versions_for(package: &str) -> Result<AppVersionInfo> {
    let cmd = format!(
        "java -jar /revanced/*.jar list-versions -f '{}' /revanced/*.rvp 2>&1",
        package
    );
    let output = Command::new("docker")
        .args(["run", "--rm", "--entrypoint", "sh", &image_ref(), "-c", &cmd])
        .output()
        .await
        .context("Failed to run docker for list-versions")?;

    let all = parse_list_versions(&String::from_utf8_lossy(&output.stdout))?;
    all.into_iter()
        .find(|a| a.package == package)
        .with_context(|| format!("No version info returned for {package}"))
}

fn parse_list_versions(output: &str) -> Result<Vec<AppVersionInfo>> {
    // Format:
    //   INFO: Package name: com.foo.bar        <- optional INFO: prefix on first line
    //   Package name: com.foo.bar
    //   Most common compatible versions:
    //       1.2.3 (42 patches)
    //       Any                                <- means no version constraint
    //   (blank line between entries)

    let mut results = Vec::new();
    let mut current_pkg: Option<String> = None;
    let mut current_versions: Vec<RecommendedVersion> = Vec::new();
    let mut in_versions = false;

    for raw_line in output.lines() {
        let line = raw_line.trim_start_matches("INFO: ").trim();

        if let Some(pkg) = line.strip_prefix("Package name: ") {
            // Save previous entry if any
            if let Some(pkg_name) = current_pkg.take() {
                results.push(AppVersionInfo {
                    package: pkg_name,
                    recommended: std::mem::take(&mut current_versions),
                });
            }
            current_pkg = Some(pkg.trim().to_string());
            in_versions = false;
        } else if line == "Most common compatible versions:" {
            in_versions = true;
        } else if in_versions && !line.is_empty() {
            if line.eq_ignore_ascii_case("Any") {
                // No version constraint — leave recommended empty
            } else {
                // "20.14.43 (59 patches)"
                let (ver, count) = parse_version_line(line);
                current_versions.push(RecommendedVersion {
                    version: ver,
                    patch_count: count,
                });
            }
        } else if line.is_empty() {
            in_versions = false;
        }
    }

    // Flush last entry
    if let Some(pkg_name) = current_pkg {
        results.push(AppVersionInfo {
            package: pkg_name,
            recommended: current_versions,
        });
    }

    Ok(results)
}

fn parse_version_line(line: &str) -> (String, usize) {
    // "20.14.43 (59 patches)"
    if let Some((ver, rest)) = line.split_once(" (") {
        let count = rest
            .split_whitespace()
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        (ver.trim().to_string(), count)
    } else {
        (line.trim().to_string(), 0)
    }
}

// ---------------------------------------------------------------------------
// list-patches for a specific package
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct PatchInfo {
    pub name: String,
    pub enabled_by_default: bool,
}

pub async fn list_patches(package: &str) -> Result<Vec<PatchInfo>> {
    let output = Command::new("docker")
        .args(["run", "--rm", &image_ref(), "--list", package])
        .output()
        .await
        .context("Failed to run docker for patch list")?;

    let text = String::from_utf8_lossy(&output.stdout).to_string()
        + &String::from_utf8_lossy(&output.stderr);

    parse_patch_list(&text)
}

fn parse_patch_list(output: &str) -> Result<Vec<PatchInfo>> {
    // Format (CLI v5 plain text):
    //   Index: 1
    //   Name: Some patch name
    //   Enabled: true
    //   Compatible packages:
    //       Package name: com.foo.bar
    //   (blank line)

    let mut patches = Vec::new();
    let mut current_name: Option<String> = None;
    let mut current_enabled = false;

    for raw_line in output.lines() {
        let line = raw_line.trim_start_matches("INFO: ").trim();

        if let Some(name) = line.strip_prefix("Name: ") {
            current_name = Some(name.trim().to_string());
        } else if let Some(enabled_str) = line.strip_prefix("Enabled: ") {
            current_enabled = enabled_str.trim().eq_ignore_ascii_case("true");
        } else if line.is_empty() {
            if let Some(name) = current_name.take() {
                if !name.is_empty() {
                    patches.push(PatchInfo { name, enabled_by_default: current_enabled });
                }
            }
        }
    }
    // Flush last
    if let Some(name) = current_name {
        if !name.is_empty() {
            patches.push(PatchInfo { name, enabled_by_default: current_enabled });
        }
    }

    Ok(patches)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn drain_child<F>(child: &mut tokio::process::Child, on_line: &mut F) -> Result<()>
where
    F: FnMut(String),
{
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut out = BufReader::new(stdout).lines();
    let mut err = BufReader::new(stderr).lines();

    loop {
        tokio::select! {
            line = out.next_line() => {
                match line? {
                    Some(l) => on_line(l),
                    None => break,
                }
            }
            line = err.next_line() => {
                if let Ok(Some(l)) = line { on_line(l); }
            }
        }
    }
    Ok(())
}
