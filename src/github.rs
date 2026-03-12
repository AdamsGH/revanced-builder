use anyhow::{Context, Result};
use serde::Deserialize;

const CLI_REPO: &str = "ReVanced/revanced-cli";
const PATCHES_REPO: &str = "ReVanced/revanced-patches";

#[derive(Debug, Clone)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
}

#[derive(Debug, Clone)]
pub struct LatestRelease {
    pub tag: String,
    pub asset: ReleaseAsset,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

async fn fetch_latest(repo: &str, suffix: &str) -> Result<LatestRelease> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let client = reqwest::Client::builder()
        .user_agent("revanced-tui/0.1")
        .build()?;

    let mut req = client.get(&url);
    if let Ok(token) = std::env::var("GH_TOKEN") {
        req = req.bearer_auth(token);
    }

    let release: GhRelease = req.send().await?.json().await
        .with_context(|| format!("Failed to parse GitHub release for {repo}"))?;

    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name.ends_with(suffix) && !a.name.ends_with(".asc"))
        .with_context(|| format!("No asset with suffix '{suffix}' in {repo}"))?;

    Ok(LatestRelease {
        tag: release.tag_name,
        asset: ReleaseAsset {
            name: asset.name,
            download_url: asset.browser_download_url,
        },
    })
}

pub async fn latest_cli() -> Result<LatestRelease> {
    fetch_latest(CLI_REPO, "-all.jar").await
}

pub async fn latest_patches() -> Result<LatestRelease> {
    fetch_latest(PATCHES_REPO, ".rvp").await
}
