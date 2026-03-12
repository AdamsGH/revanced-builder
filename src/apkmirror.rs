use anyhow::{bail, Context, Result};
use scraper::{Html, Selector};
use std::path::{Path, PathBuf};

const BASE_URL: &str = "https://www.apkmirror.com";
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:124.0) Gecko/20100101 Firefox/124.0";

/// Fetch a URL via the system curl binary.
/// Cloudflare passes curl's TLS fingerprint; reqwest's is blocked on APKMirror.
fn proxy_args() -> Vec<String> {
    let p = crate::config::global_config().proxy;
    if p.is_empty() { return vec![]; }

    // Detect scheme and pick the right curl flag.
    // Bare "host:port" or "socks5://..." → --socks5-hostname (DNS via proxy)
    // "http://..." or "https://..."      → --proxy
    if p.starts_with("http://") || p.starts_with("https://") {
        vec!["--proxy".to_string(), p]
    } else {
        // Strip socks5:// / socks4:// prefix if present — curl --socks5 wants bare host:port
        let addr = p
            .strip_prefix("socks5h://")
            .or_else(|| p.strip_prefix("socks5://"))
            .or_else(|| p.strip_prefix("socks4a://"))
            .or_else(|| p.strip_prefix("socks4://"))
            .unwrap_or(&p)
            .to_string();
        // --socks5-hostname: routes DNS through the proxy (avoids DNS leaks)
        vec!["--socks5-hostname".to_string(), addr]
    }
}

async fn curl_get(url: &str) -> Result<String> {
    let mut args = vec![
        "-sL".to_string(),
        "--max-time".to_string(), "20".to_string(),
        "-H".to_string(), format!("User-Agent: {USER_AGENT}"),
        "-H".to_string(), "Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".to_string(),
        "-H".to_string(), "Accept-Language: en-US,en;q=0.5".to_string(),
    ];
    args.extend(proxy_args());
    args.push(url.to_string());

    let out = tokio::process::Command::new("curl")
        .args(&args)
        .output()
        .await
        .context("curl not found — please install curl")?;

    if !out.status.success() {
        bail!("curl exited {}: {}", out.status, String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}



fn abs(url: &str) -> String {
    if url.starts_with("http") {
        url.to_string()
    } else if url.starts_with('/') {
        format!("{BASE_URL}{url}")
    } else {
        format!("{BASE_URL}/{url}")
    }
}

// ---------------------------------------------------------------------------
// Version listing — via RSS feed (reliable, not blocked)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AppVersion {
    /// Full title from RSS: "YouTube 21.10.496"
    pub name: String,
    /// Version string only: "21.10.496"
    pub version: String,
    pub url: String,
}

/// Fetch version list via RSS feed.
/// `org`/`repo` are APKMirror URL slugs, e.g. "google-inc" / "youtube".
pub async fn get_versions(org: &str, repo: &str) -> Result<Vec<AppVersion>> {
    let url = format!("{BASE_URL}/apk/{org}/{repo}/feed/");
    let xml = curl_get(&url).await?;
    parse_rss_versions(&xml)
        .with_context(|| format!("RSS feed parse failed for {org}/{repo}"))
}

/// Fetch the app's display name from the RSS feed.
/// e.g. "YouTube 21.10.496" → "YouTube"
pub async fn app_display_name(org: &str, repo: &str) -> Option<String> {
    let versions = get_versions(org, repo).await.ok()?;
    let title = versions.into_iter().next()?.name;
    Some(strip_version_suffix(&title))
}

/// Search APKMirror for versions of a specific app matching `query`.
/// Uses the global search endpoint filtered to org/repo — finds old versions
/// that are no longer in the RSS feed.
pub async fn search_versions(org: &str, repo: &str, query: &str) -> Result<Vec<AppVersion>> {
    // APKMirror global search: ?post_type=app_release&searchtype=apk&s=<repo+query>
    // Then filter results to only links under /apk/{org}/{repo}/
    let search_term = format!("{} {}", repo.replace('-', " "), query);
    let url = format!(
        "{BASE_URL}/?post_type=app_release&searchtype=apk&s={}",
        search_term.replace(' ', "+")
    );
    let html = curl_get(&url).await?;

    if html.contains("Just a moment") || html.contains("Enable JavaScript") {
        bail!("APKMirror blocked the request");
    }

    let doc = Html::parse_document(&html);
    let sel = Selector::parse("h5 a.fontBlack").unwrap();
    let prefix = format!("/apk/{org}/{repo}/");
    let q = query.to_lowercase();

    let versions: Vec<AppVersion> = doc.select(&sel)
        .filter_map(|a| {
            let href = a.value().attr("href")?;
            if !href.starts_with(&prefix) { return None; }
            let name = a.text().collect::<String>().trim().to_string();
            if name.is_empty() { return None; }
            let version = re(r"\d[\d.]+").find(&name)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            Some(AppVersion { name, version, url: abs(href) })
        })
        .filter(|v| v.name.to_lowercase().contains(&q) || v.version.contains(&q))
        .collect();

    Ok(versions)
}

/// Strip trailing version number: "YouTube 21.10.496" → "YouTube"
pub fn strip_version_suffix(name: &str) -> String {
    let version_re = re(r"\s+\d[\d.]+$");
    version_re.replace(name, "").trim().to_string()
}

fn parse_rss_versions(xml: &str) -> Result<Vec<AppVersion>> {
    // Each <item> has:
    //   <title><![CDATA[AppName X.Y.Z by Developer]]></title>
    //   <link>https://www.apkmirror.com/apk/.../release/</link>
    let item_re = re(r"(?s)<item>(.*?)</item>");
    let title_re = re(r"(?s)<title>(?:<!\[CDATA\[)?(.*?)(?:\]\]>)?</title>");
    let link_re  = re(r"<link>(https://www\.apkmirror\.com[^<]+)</link>");

    let versions: Vec<AppVersion> = item_re
        .captures_iter(xml)
        .filter_map(|cap| {
            let item = cap.get(1)?.as_str();

            let raw_title = title_re.captures(item)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim().to_string())?;

            // "AppName 20.14.43 by Google LLC" → strip " by ..." suffix
            let name = match raw_title.rfind(" by ") {
                Some(pos) => raw_title[..pos].trim().to_string(),
                None      => raw_title,
            };

            let url = link_re.captures(item)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim().to_string())?;

            if name.is_empty() || url.is_empty() { return None; }
            // "YouTube 21.10.496" → version = "21.10.496"
            let version = re(r"\d[\d.]+$").find(&name)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            Some(AppVersion { name, version, url })
        })
        .collect();

    if versions.is_empty() {
        bail!("RSS feed returned no items — check org/repo slugs");
    }
    Ok(versions)
}

// ---------------------------------------------------------------------------
// Variant listing — scrape release page for apk-download links + their arch
//
// APKMirror no longer renders a .variants-table in the HTML; instead each
// release page lists multiple *-apk-download/ links, and the arch/dpi is
// embedded in the <title> of each of those pages.
// We collect the links from the release page, then fetch each one in parallel
// (capped) to read its title and derive arch/dpi.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Variant {
    pub arch: String,
    #[allow(dead_code)]
    pub dpi: String,
    pub kind: String, // "apk" | "bundle"
    pub url: String,
}

pub async fn get_variants(release_url: &str) -> Result<Vec<Variant>> {
    let html = curl_get(release_url).await?;

    if html.contains("Enable JavaScript and cookies to continue")
        || html.contains("Just a moment")
    {
        bail!("APKMirror blocked the request (Cloudflare challenge)");
    }

    extract_variants(&html)
        .with_context(|| format!("Failed to parse variants from: {release_url}"))
}

fn extract_variants(html: &str) -> Result<Vec<Variant>> {
    let doc = Html::parse_document(html);

    // class="table topmargin variants-table" — CSS selector matches on any one class
    let table_sel  = Selector::parse(".variants-table").unwrap();
    let row_sel    = Selector::parse(".table-row").unwrap();
    let cell_sel   = Selector::parse(".table-cell").unwrap();
    let link_sel   = Selector::parse("a[href]").unwrap();

    let table = doc.select(&table_sel).next()
        .context("variants-table not found — page may need cookie warmup")?;

    let variants: Vec<Variant> = table
        .select(&row_sel)
        .skip(1) // header row
        .filter_map(|row| {
            let cells: Vec<_> = row.select(&cell_sel).collect();
            if cells.len() < 3 { return None; }

            // cell[0]: variant link (apk-download page) + type badge
            let url = cells[0].select(&link_sel).next()
                .and_then(|a| a.value().attr("href"))
                .map(abs)?;

            // Skip rows that are just comment/disqus links
            if !url.contains("apk-download") { return None; }

            let badge_text = cells[0].text().collect::<String>().to_uppercase();
            let kind = if badge_text.contains("BUNDLE") { "bundle" } else { "apk" };

            // col 1: arch (e.g. "arm64-v8a + armeabi-v7a" for bundles, "armeabi-v7a" for APKs)
            let arch = cells[1].text().collect::<String>()
                .split_whitespace().collect::<Vec<_>>().join(" ");
            // col 3: DPI (may be absent on some pages — default "nodpi")
            let dpi = cells.get(3)
                .map(|c| c.text().collect::<String>().trim().to_string())
                .unwrap_or_else(|| "nodpi".to_string());

            Some(Variant { arch, dpi, kind: kind.to_string(), url })
        })
        .collect();

    if variants.is_empty() {
        bail!("No variants parsed from variants-table");
    }
    Ok(variants)
}

/// Pick the best variant for the requested arch.
/// Priority:
///   1. Pure APK matching requested arch exactly
///   2. Pure APK universal/noarch
///   3. Bundle containing requested arch (install-multiple)
///   4. Bundle universal/noarch
///   — no silent fallback to wrong-arch APK —
pub fn filter_variant<'a>(variants: &'a [Variant], arch: &str, _dpi: &str) -> Option<&'a Variant> {
    let apks:    Vec<&Variant> = variants.iter().filter(|v| v.kind == "apk").collect();
    let bundles: Vec<&Variant> = variants.iter().filter(|v| v.kind == "bundle").collect();

    // 1. Pure APK, exact arch
    if let Some(v) = apks.iter().find(|v| v.arch.contains(arch)) {
        return Some(v);
    }
    // 2. Pure APK, universal/noarch
    if let Some(v) = apks.iter().find(|v| {
        let a = v.arch.to_lowercase();
        a == "universal" || a == "noarch" || a.is_empty()
    }) {
        return Some(v);
    }
    // 3. Bundle containing exact arch
    if let Some(v) = bundles.iter().find(|v| v.arch.contains(arch)) {
        return Some(v);
    }
    // 4. Bundle universal
    if let Some(v) = bundles.iter().find(|v| {
        let a = v.arch.to_lowercase();
        a == "universal" || a == "noarch" || a.is_empty()
    }) {
        return Some(v);
    }
    // No suitable variant found
    None
}

// ---------------------------------------------------------------------------
// Download URL resolution
//
// New flow (APKMirror 2025+):
//   apk-download page → href with ?key= → download/ page → direct APK link
// ---------------------------------------------------------------------------

/// Two-hop download URL resolution.
/// Hop 1: variant page (`a.downloadButton` href) → redirect URL with `?key=`
/// Hop 2: redirect page (`.card-with-tabs a[href]`) → direct CDN link
pub async fn resolve_download_url(variant_page_url: &str) -> Result<String> {
    // Hop 1: variant page → a.downloadButton href
    let html1 = curl_get(variant_page_url).await?;
    let redirect_url = {
        let doc = Html::parse_document(&html1);
        let sel = Selector::parse("a.downloadButton").unwrap();
        doc.select(&sel).next()
            .and_then(|a| a.value().attr("href"))
            .map(abs)
            .with_context(|| format!("No downloadButton on: {variant_page_url}"))?
    };

    // Hop 2: redirect page → .card-with-tabs a[href]
    let html2 = curl_get(&redirect_url).await?;
    let final_url = {
        let doc = Html::parse_document(&html2);
        let sel = Selector::parse(".card-with-tabs a[href]").unwrap();
        doc.select(&sel).next()
            .and_then(|a| a.value().attr("href"))
            .map(abs)
            .with_context(|| format!("No final download link on: {redirect_url}"))?
    };

    Ok(final_url)
}

// ---------------------------------------------------------------------------
// Download APK with streaming progress
// ---------------------------------------------------------------------------

pub async fn download_apk<F>(url: &str, dest: &Path, mut on_progress: F) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>),
{
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let mut dl_args = vec![
        "-sL".to_string(),
        "--max-time".to_string(), "300".to_string(),
        "-H".to_string(), format!("User-Agent: {USER_AGENT}"),
        "-H".to_string(), "Accept: application/octet-stream,*/*;q=0.8".to_string(),
        "-H".to_string(), "Referer: https://www.apkmirror.com/".to_string(),
        "-o".to_string(), dest.to_string_lossy().into_owned(),
    ];
    dl_args.extend(proxy_args());
    dl_args.push(url.to_string());

    let mut child = tokio::process::Command::new("curl")
        .args(&dl_args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("curl not found")?;

    // Poll file size every 300ms until curl exits
    loop {
        tokio::time::sleep(tokio::time::Duration::from_millis(300)).await;
        let downloaded = dest.metadata().map(|m| m.len()).unwrap_or(0);
        on_progress(downloaded, None);

        match child.try_wait()? {
            Some(status) => {
                let downloaded = dest.metadata().map(|m| m.len()).unwrap_or(0);
                on_progress(downloaded, None);
                if !status.success() {
                    bail!("curl download failed ({})", status);
                }
                break;
            }
            None => continue,
        }
    }

    let size = dest.metadata().map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        bail!("Download produced empty file");
    }

    Ok(dest.to_path_buf())
}

// ---------------------------------------------------------------------------
// High-level helpers
// ---------------------------------------------------------------------------

async fn fetch_and_download<F>(
    release_url: &str,
    version: &AppVersion,
    package: &str,
    arch: &str,
    dest_dir: &Path,
    on_status: &mut F,
) -> Result<PathBuf>
where
    F: FnMut(DownloadStatus),
{
    on_status(DownloadStatus::FetchingVariants(version.name.clone()));
    let variants = get_variants(release_url).await?;

    let variant = filter_variant(&variants, arch, "nodpi")
        .context(format!("No suitable {arch} variant found"))?
        .clone();

    on_status(DownloadStatus::ResolvingUrl);
    let final_url = resolve_download_url(&variant.url).await?;

    // Build a clean filename: last-package-segment_version_arch.apk
    // e.g. youtube_21.10.496_arm64-v8a.apk
    let pkg_short = package.rsplit('.').next().unwrap_or(package);
    // Clean arch: "arm64-v8a + armeabi-v7a" → "arm64-v8a", keep only primary
    let primary_arch = variant.arch
        .split('+').next().unwrap_or(&variant.arch).trim();
    let clean_arch = primary_arch.replace(['(', ')', ' '], "");
    let ext = if variant.kind == "bundle" { "apks" } else { "apk" };
    let filename = format!("{}_{}_{}.{}", pkg_short, version.version, clean_arch, ext);

    let dest = dest_dir.join(&filename);
    on_status(DownloadStatus::Downloading { filename: filename.clone(), downloaded: 0, total: None });

    download_apk(&final_url, &dest, |dl, total| {
        on_status(DownloadStatus::Downloading { filename: filename.clone(), downloaded: dl, total });
    }).await?;

    Ok(dest)
}

pub async fn download_latest<F>(
    org: &str, repo: &str, package: &str, arch: &str, dest_dir: &Path, mut on_status: F,
) -> Result<PathBuf>
where
    F: FnMut(DownloadStatus),
{
    on_status(DownloadStatus::FetchingVersions);
    let versions = get_versions(org, repo).await?;
    let latest = versions.into_iter().next().context("No versions found")?;
    let url = latest.url.clone();
    fetch_and_download(&url, &latest, package, arch, dest_dir, &mut on_status).await
}

pub async fn download_version<F>(
    org: &str, repo: &str, package: &str, version_name: &str, arch: &str,
    dest_dir: &Path, mut on_status: F,
) -> Result<PathBuf>
where
    F: FnMut(DownloadStatus),
{
    on_status(DownloadStatus::FetchingVersions);
    let versions = get_versions(org, repo).await?;
    let matched = versions.into_iter()
        .find(|v| v.name.to_lowercase().contains(&version_name.to_lowercase()))
        .with_context(|| format!("Version '{version_name}' not found for {org}/{repo}"))?;
    let url = matched.url.clone();
    fetch_and_download(&url, &matched, package, arch, dest_dir, &mut on_status).await
}

// ---------------------------------------------------------------------------
// Status enum
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum DownloadStatus {
    FetchingVersions,
    FetchingVariants(String),
    ResolvingUrl,
    Downloading { filename: String, downloaded: u64, total: Option<u64> },
}

// ---------------------------------------------------------------------------
// Regex cache
// ---------------------------------------------------------------------------

fn re(pattern: &'static str) -> regex::Regex {
    regex::Regex::new(pattern).expect("invalid regex pattern")
}
