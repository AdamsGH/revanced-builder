use anyhow::{bail, Context, Result};
use std::path::Path;
use tokio::process::Command;

/// Returns (device_serial, friendly_name) for the first connected device, or error.
pub async fn first_device() -> Result<String> {
    let out = Command::new("adb")
        .args(["devices", "-l"])
        .output()
        .await
        .context("adb not found — install Android Platform Tools")?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines().skip(1) {
        let line = line.trim();
        if line.is_empty() || line.starts_with("*") { continue; }
        let parts: Vec<&str> = line.splitn(2, char::is_whitespace).collect();
        if parts.len() >= 1 && !parts[0].is_empty() {
            if line.contains("device") && !line.contains("offline") {
                return Ok(parts[0].to_string());
            }
        }
    }
    bail!("No adb device connected — connect device and enable USB debugging")
}

/// adb push <local_path> <device_path>/<filename>
/// Verifies the remote directory exists first.
pub async fn push(local: &Path, device_dir: &str) -> Result<String> {
    let serial = first_device().await?;
    let filename = local.file_name()
        .context("APK has no filename")?
        .to_string_lossy();
    let dest = format!("{}/{}", device_dir.trim_end_matches('/'), filename);

    // Check remote dir exists
    let check = Command::new("adb")
        .args(["-s", &serial, "shell", &format!("test -d '{device_dir}' && echo ok || echo missing")])
        .output()
        .await
        .context("adb shell failed")?;
    let check_out = String::from_utf8_lossy(&check.stdout);
    if check_out.trim() != "ok" {
        bail!("Remote path does not exist: {device_dir}");
    }

    let out = Command::new("adb")
        .args(["-s", &serial, "push", &local.to_string_lossy(), &dest])
        .output()
        .await
        .context("adb push failed")?;

    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim().to_string());
    }

    let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(format!("Pushed to {dest}\n{msg}"))
}

/// Returns the primary ABI of the connected device, e.g. "arm64-v8a".
pub async fn device_abi(serial: &str) -> Result<String> {
    let out = Command::new("adb")
        .args(["-s", serial, "shell", "getprop ro.product.cpu.abi"])
        .output()
        .await
        .context("adb shell failed")?;
    let abi = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if abi.is_empty() { bail!("Could not read device ABI"); }
    Ok(abi)
}

/// Query the installed version of a package on the device, if any.
/// Returns None if the package is not installed or no device is connected.
pub async fn installed_version(package: &str) -> Result<Option<String>> {
    let serial = first_device().await?;
    let cmd = format!("dumpsys package {package} | grep versionName | head -1");
    let out = Command::new("adb")
        .args(["-s", &serial, "shell", &cmd])
        .output()
        .await
        .context("adb shell failed")?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    // Output: "    versionName=21.10.496"
    let version = stdout.lines()
        .find_map(|l| l.trim().strip_prefix("versionName="))
        .map(|v| v.trim().to_string());
    Ok(version)
}

/// Install an APKS bundle via adb install-multiple.
/// Unpacks the zip into a temp dir, installs base.apk first, then the rest.
pub async fn install_apks(local: &Path, serial: &str) -> Result<String> {
    let tmp = std::env::temp_dir().join(format!("revanced_apks_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).context("Failed to create temp dir")?;

    // Unzip
    let unzip = Command::new("unzip")
        .args(["-o", &local.to_string_lossy(), "-d", &tmp.to_string_lossy()])
        .output()
        .await
        .context("unzip not found — please install unzip")?;
    if !unzip.status.success() {
        let _ = std::fs::remove_dir_all(&tmp);
        bail!("{}", String::from_utf8_lossy(&unzip.stderr).trim());
    }

    // Collect APKs: base.apk first, then the rest sorted
    let mut apks: Vec<std::path::PathBuf> = std::fs::read_dir(&tmp)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "apk").unwrap_or(false))
        .collect();
    apks.sort_by_key(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        if name == "base.apk" { 0u8 } else { 1u8 }
    });

    if apks.is_empty() {
        let _ = std::fs::remove_dir_all(&tmp);
        bail!("No APK files found inside the APKS bundle");
    }

    let mut args = vec!["-s".to_string(), serial.to_string(),
                        "install-multiple".to_string(), "-r".to_string()];
    args.extend(apks.iter().map(|p| p.to_string_lossy().to_string()));

    let out = Command::new("adb")
        .args(&args)
        .output()
        .await
        .context("adb install-multiple failed")?;

    let _ = std::fs::remove_dir_all(&tmp);

    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();

    if !out.status.success() || stderr.contains("Failure") || stdout.contains("Failure") {
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        bail!("{msg}");
    }

    Ok(format!("Installed successfully (install-multiple, {} splits)\n{stdout}", apks.len()))
}

/// Install an APK or APKS bundle — routes automatically based on extension.
pub async fn install(local: &Path) -> Result<String> {
    let serial = first_device().await?;

    let ext = local.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if ext == "apks" {
        return install_apks(local, &serial).await;
    }

    let out = Command::new("adb")
        .args(["-s", &serial, "install", "-r", &local.to_string_lossy()])
        .output()
        .await
        .context("adb install failed")?;

    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();

    if !out.status.success() || stderr.contains("Failure") || stdout.contains("Failure") {
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        bail!("{msg}");
    }

    Ok(format!("Installed successfully\n{stdout}"))
}
