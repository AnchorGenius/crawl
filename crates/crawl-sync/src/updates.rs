use std::cmp::Ordering;
use std::time::Duration;

use reqwest::Client;
use reqwest::header::{ACCEPT, ETAG, IF_NONE_MATCH};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::SyncError;

/// Official GitHub Releases latest endpoint for AnchorGenius Crawl.
pub const GITHUB_LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/AnchorGenius/crawl/releases/latest";

/// Public GitHub Releases landing page fallback.
pub const GITHUB_RELEASES_WEB_URL: &str = "https://github.com/AnchorGenius/crawl/releases/latest";

/// Default background check interval (6 hours).
pub const UPDATE_CHECK_INTERVAL_MS: i64 = 6 * 60 * 60 * 1000;

/// Generic browser User-Agent (no product, company, domain, or email identifier).
const UPDATE_CHECK_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36";

const MAX_RELEASE_BODY_BYTES: usize = 512 * 1024;
const ALLOWED_GITHUB_HOST: &str = "github.com";
const ALLOWED_RELEASE_PATH_PREFIX: &str = "/AnchorGenius/crawl/releases/";

/// Runtime platform and install mechanism used to pick the best update download link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformInstallKind {
    WindowsX86_64,
    MacOsArm64,
    MacOsX86_64,
    LinuxAppImage,
    LinuxNix,
    LinuxPackage,
    Other,
}

impl PlatformInstallKind {
    /// Detect the current platform and install packaging from OS, arch, env, and exe path.
    #[must_use]
    pub fn detect() -> Self {
        let appimage = std::env::var_os("APPIMAGE").is_some_and(|v| !v.is_empty());
        let exe_path = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        Self::detect_from(
            std::env::consts::OS,
            std::env::consts::ARCH,
            appimage,
            exe_path.as_deref(),
        )
    }

    #[must_use]
    pub fn detect_from(
        os: &str,
        arch: &str,
        has_appimage_env: bool,
        exe_path: Option<&str>,
    ) -> Self {
        match (os, arch) {
            ("windows", "x86_64") => Self::WindowsX86_64,
            ("macos", "aarch64") => Self::MacOsArm64,
            ("macos", "x86_64") => Self::MacOsX86_64,
            ("linux", "x86_64") => {
                if exe_path.is_some_and(|p| p.contains("/nix/store/")) {
                    Self::LinuxNix
                } else if has_appimage_env {
                    Self::LinuxAppImage
                } else {
                    Self::LinuxPackage
                }
            }
            ("linux", _) => {
                if exe_path.is_some_and(|p| p.contains("/nix/store/")) {
                    Self::LinuxNix
                } else {
                    Self::Other
                }
            }
            _ => Self::Other,
        }
    }
}

/// Parsed semantic version supporting optional leading `v`, prerelease tags, and ignored build metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<PreId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreId {
    Numeric(u64),
    AlphaNum(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            // Per SemVer 2.0.0 section 11.4.3: numeric identifiers always have lower precedence.
            (Self::Numeric(_), Self::AlphaNum(_)) => Ordering::Less,
            (Self::AlphaNum(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNum(a), Self::AlphaNum(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let stripped = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let (without_build, build_meta) = match stripped.split_once('+') {
            Some((before, after)) => (before, Some(after)),
            None => (stripped, None),
        };
        if let Some(meta) = build_meta
            && (meta.is_empty()
                || meta.split('.').any(|seg| {
                    seg.is_empty()
                        || !seg
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
        {
            return None;
        }
        let (core, pre_str) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };
        let parse_core_num = |seg: &str| -> Option<u64> {
            if seg.is_empty() || (seg.len() > 1 && seg.starts_with('0')) {
                return None;
            }
            if !seg.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            seg.parse::<u64>().ok()
        };
        let mut parts = core.split('.');
        let major = parse_core_num(parts.next()?)?;
        let minor = parse_core_num(parts.next()?)?;
        let patch = parse_core_num(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        let mut pre = Vec::new();
        if let Some(p) = pre_str {
            if p.is_empty() {
                return None;
            }
            for seg in p.split('.') {
                if seg.is_empty()
                    || !seg
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return None;
                }
                if seg.bytes().all(|b| b.is_ascii_digit()) {
                    if seg.len() > 1 && seg.starts_with('0') {
                        return None;
                    }
                    pre.push(PreId::Numeric(seg.parse::<u64>().ok()?));
                } else {
                    pre.push(PreId::AlphaNum(seg.to_owned()));
                }
            }
        }
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    #[must_use]
    pub fn canonical_string(&self) -> String {
        if self.pre.is_empty() {
            format!("{}.{}.{}", self.major, self.minor, self.patch)
        } else {
            let pre_joined = self
                .pre
                .iter()
                .map(|id| match id {
                    PreId::Numeric(n) => n.to_string(),
                    PreId::AlphaNum(s) => s.clone(),
                })
                .collect::<Vec<_>>()
                .join(".");
            format!("{}.{}.{}-{pre_joined}", self.major, self.minor, self.patch)
        }
    }
}

/// Returns true strictly when `candidate` parses as a higher SemVer than `current`.
#[must_use]
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some(cur), Some(cand)) = (SemVer::parse(current), SemVer::parse(candidate)) else {
        return false;
    };
    cand > cur
}

/// Validated metadata about the latest stable release from GitHub Releases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub release_url: String,
    pub download_url: String,
    pub download_label: String,
    pub published_at: Option<String>,
    pub highlights: Option<String>,
}

/// Outcome of querying the GitHub Releases API for the latest stable version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseCheckOutcome {
    /// Server returned HTTP 304 Not Modified for the cached ETag.
    NotModified,
    /// A newer or current stable release payload was parsed and validated.
    Latest {
        release: ReleaseInfo,
        etag: Option<String>,
    },
    /// No published non-draft, non-prerelease release was available.
    NoStableRelease,
}

#[derive(Debug, Deserialize)]
struct GitHubReleasePayload {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseAsset {
    name: String,
    browser_download_url: String,
}

/// Fail-closed check ensuring external links opened by the app point only to AnchorGenius/crawl
/// release pages or release downloads on github.com over default-port HTTPS with no traversal or credentials.
#[must_use]
pub fn is_allowed_release_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    if parsed.port().is_some() {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if !host.eq_ignore_ascii_case(ALLOWED_GITHUB_HOST) {
        return false;
    }
    let path = parsed.path();
    let lower_path = path.to_ascii_lowercase();
    if path.contains('\\')
        || path.contains("..")
        || lower_path.contains("%2e")
        || lower_path.contains("%2f")
        || lower_path.contains("%5c")
    {
        return false;
    }
    let Some(rest) = path.strip_prefix(ALLOWED_RELEASE_PATH_PREFIX) else {
        return false;
    };
    rest == "latest"
        || rest
            .strip_prefix("tag/")
            .is_some_and(|tag| !tag.is_empty() && !tag.contains('/'))
        || rest.strip_prefix("download/").is_some_and(|dl| {
            let mut segs = dl.split('/');
            let tag = segs.next().unwrap_or("");
            let file = segs.next().unwrap_or("");
            !tag.is_empty() && !file.is_empty() && segs.next().is_none()
        })
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]" || host == "::1"
}

/// Validate the update API endpoint URL. Production requires HTTPS; loopback HTTP is permitted
/// only for local automated tests.
fn validate_api_endpoint(raw: &str) -> Result<Url, SyncError> {
    let parsed = Url::parse(raw.trim())
        .map_err(|e| SyncError::Transport(format!("invalid update endpoint URL: {e}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(SyncError::Transport(
            "update endpoint URL must not contain credentials".into(),
        ));
    }
    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" => {
            if parsed.host_str().is_some_and(is_loopback_host) {
                Ok(parsed)
            } else {
                Err(SyncError::Transport(
                    "update endpoint must use https".into(),
                ))
            }
        }
        _ => Err(SyncError::Transport(
            "update endpoint must use https".into(),
        )),
    }
}

fn build_safe_redirect_policy(initial_url: &Url) -> reqwest::redirect::Policy {
    let allow_loopback_http =
        initial_url.scheme() == "http" && initial_url.host_str().is_some_and(is_loopback_host);
    let github_only = initial_url
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("api.github.com"));

    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        let target = attempt.url();
        if !target.username().is_empty() || target.password().is_some() {
            return attempt.error("redirect target must not contain credentials");
        }
        let target_host = match target.host_str() {
            Some(h) => h,
            None => return attempt.error("redirect target missing host"),
        };
        let scheme_ok = match target.scheme() {
            "https" => true,
            "http" => allow_loopback_http && is_loopback_host(target_host),
            _ => false,
        };
        if !scheme_ok {
            return attempt.error("redirect downgraded or switched away from https");
        }
        if github_only
            && ((!target_host.eq_ignore_ascii_case("api.github.com")
                && !target_host.eq_ignore_ascii_case("github.com"))
                || target.port().is_some())
        {
            return attempt.error("redirect left GitHub release host");
        }
        attempt.follow()
    })
}

fn pick_download_target(
    assets: &[GitHubReleaseAsset],
    release_url: &str,
    platform: PlatformInstallKind,
) -> (String, String) {
    let find_asset = |predicate: fn(&str) -> bool| -> Option<String> {
        assets.iter().find_map(|a| {
            let lower = a.name.to_ascii_lowercase();
            if predicate(&lower) && is_allowed_release_url(&a.browser_download_url) {
                Some(a.browser_download_url.clone())
            } else {
                None
            }
        })
    };

    match platform {
        PlatformInstallKind::WindowsX86_64 => {
            if let Some(url) = find_asset(|n| n.ends_with("-x86_64-setup.exe")) {
                return (url, "Download Installer".into());
            }
            if let Some(url) = find_asset(|n| {
                n.starts_with("anchorgenius-crawl-") && n.ends_with("-x86_64.exe")
            }) {
                return (url, "Download .exe".into());
            }
            if let Some(url) = find_asset(|n| {
                n.starts_with("anchorgenius-crawl-") && n.ends_with("-windows-msvc.zip")
            }) {
                return (url, "Download ZIP".into());
            }
            (release_url.to_owned(), "Download Release".into())
        }
        PlatformInstallKind::MacOsArm64 => {
            if let Some(url) = find_asset(|n| n.ends_with("-aarch64-apple-darwin.dmg")) {
                return (url, "Download DMG".into());
            }
            (release_url.to_owned(), "Download Release".into())
        }
        PlatformInstallKind::MacOsX86_64 => {
            if let Some(url) = find_asset(|n| n.ends_with("-x86_64-apple-darwin.dmg")) {
                return (url, "Download DMG".into());
            }
            (release_url.to_owned(), "View Release".into())
        }
        PlatformInstallKind::LinuxAppImage => {
            if let Some(url) = find_asset(|n| n.ends_with("-x86_64.appimage")) {
                return (url, "Download AppImage".into());
            }
            (release_url.to_owned(), "Download Release".into())
        }
        PlatformInstallKind::LinuxNix => (release_url.to_owned(), "View Release".into()),
        PlatformInstallKind::LinuxPackage | PlatformInstallKind::Other => {
            (release_url.to_owned(), "Download Release".into())
        }
    }
}

fn summarize_release_body(body: Option<&str>) -> Option<String> {
    let raw = body?;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("<!--")
            || trimmed.starts_with('|')
            || trimmed.starts_with("```")
            || trimmed.starts_with("---")
            || trimmed.starts_with('>')
            || trimmed.starts_with("![")
        {
            continue;
        }
        let cleaned = strip_markdown_links(
            &trimmed
                .trim_start_matches(['-', '*', '•', ' '])
                .replace('`', ""),
        );
        let safe: String = cleaned
            .chars()
            .filter(|c| !c.is_control() && *c != '<' && *c != '>')
            .collect();
        let collapsed: String = safe.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.chars().count() < 8 {
            continue;
        }
        let clipped = if collapsed.chars().count() > 140 {
            let mut s: String = collapsed.chars().take(137).collect();
            s.push_str("...");
            s
        } else {
            collapsed
        };
        return Some(clipped);
    }
    None
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(mid) = after_open.find("](") {
            let label = &after_open[..mid];
            let after_mid = &after_open[mid + 2..];
            if let Some(close) = after_mid.find(')') {
                out.push_str(label);
                rest = &after_mid[close + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

/// Query GitHub Releases for the latest stable desktop release using optional ETag revalidation.
pub async fn check_latest_github_release(
    api_url: &str,
    cached_etag: Option<&str>,
    platform: PlatformInstallKind,
) -> Result<ReleaseCheckOutcome, SyncError> {
    let url = validate_api_endpoint(api_url)?;
    let redirect_policy = build_safe_redirect_policy(&url);
    let client = Client::builder()
        .user_agent(UPDATE_CHECK_USER_AGENT)
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(12))
        .redirect(redirect_policy)
        .build()
        .map_err(|e| SyncError::Transport(e.to_string()))?;

    let mut req = client
        .get(url)
        .header(ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");

    if let Some(etag) = cached_etag.map(str::trim).filter(|e| !e.is_empty()) {
        req = req.header(IF_NONE_MATCH, etag);
    }

    let mut resp = req
        .send()
        .await
        .map_err(|e| SyncError::Transport(e.to_string()))?;

    let status = resp.status();
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(ReleaseCheckOutcome::NotModified);
    }
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(ReleaseCheckOutcome::NoStableRelease);
    }
    if !status.is_success() {
        let code = status.as_u16();
        let detail = if code == 403 || code == 429 {
            "GitHub API rate limit reached. Try again later.".to_owned()
        } else {
            format!("HTTP {code} from release server")
        };
        return Err(SyncError::HttpStatus {
            status: code,
            body: detail,
        });
    }

    let response_etag = resp
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    if resp
        .content_length()
        .is_some_and(|len| len > MAX_RELEASE_BODY_BYTES as u64)
    {
        return Err(SyncError::Transport(
            "release metadata response exceeded size limit".into(),
        ));
    }

    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| SyncError::Transport(e.to_string()))?
    {
        if buf.len().saturating_add(chunk.len()) > MAX_RELEASE_BODY_BYTES {
            return Err(SyncError::Transport(
                "release metadata response exceeded size limit".into(),
            ));
        }
        buf.extend_from_slice(&chunk);
    }

    let payload: GitHubReleasePayload =
        serde_json::from_slice(&buf).map_err(|e| SyncError::Serialization(e.to_string()))?;

    if payload.draft || payload.prerelease {
        return Ok(ReleaseCheckOutcome::NoStableRelease);
    }

    let parsed_ver = SemVer::parse(&payload.tag_name).ok_or_else(|| {
        SyncError::Serialization(format!(
            "release tag '{}' is not a valid semantic version",
            payload.tag_name
        ))
    })?;
    if !parsed_ver.pre.is_empty() {
        return Ok(ReleaseCheckOutcome::NoStableRelease);
    }

    let release_url = if is_allowed_release_url(&payload.html_url) {
        payload.html_url
    } else {
        GITHUB_RELEASES_WEB_URL.to_owned()
    };

    let (download_url, download_label) =
        pick_download_target(&payload.assets, &release_url, platform);

    Ok(ReleaseCheckOutcome::Latest {
        release: ReleaseInfo {
            tag_name: payload.tag_name,
            version: parsed_ver.canonical_string(),
            release_url,
            download_url,
            download_label,
            published_at: payload.published_at,
            highlights: summarize_release_body(payload.body.as_deref()),
        },
        etag: response_etag,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn semver_parsing_and_ordering() {
        assert!(is_newer_version("0.4.2", "v0.4.3"));
        assert!(is_newer_version("v0.4.2", "0.5.0"));
        assert!(is_newer_version("0.4.2", "1.0.0"));
        assert!(is_newer_version("0.5.0-beta.1", "0.5.0"));
        assert!(is_newer_version("0.5.0-beta.2", "0.5.0-beta.10"));
        assert!(!is_newer_version("0.4.2", "v0.4.2"));
        assert!(!is_newer_version("0.4.2", "0.4.1"));
        assert!(!is_newer_version("0.4.2", "0.4.2-rc.1"));
        assert!(!is_newer_version("0.4.2", "not-a-version"));
        // Strict SemVer 2.0.0 rejects leading zeros and malformed build metadata.
        assert!(SemVer::parse("01.2.3").is_none());
        assert!(SemVer::parse("1.2.3-alpha.01").is_none());
        assert!(SemVer::parse("1.2.3+").is_none());
        assert!(SemVer::parse("1.2.3+bad space").is_none());
        assert_eq!(
            SemVer::parse("1.2.3+build.42").map(|v| v.canonical_string()),
            Some("1.2.3".into())
        );
    }

    #[test]
    fn release_url_validation_fails_closed() {
        assert!(is_allowed_release_url(
            "https://github.com/AnchorGenius/crawl/releases/latest"
        ));
        assert!(is_allowed_release_url(
            "https://github.com/AnchorGenius/crawl/releases/tag/v0.5.0"
        ));
        assert!(is_allowed_release_url(
            "https://github.com/AnchorGenius/crawl/releases/download/v0.5.0/AnchorGenius-Crawl-0.5.0-x86_64-setup.exe"
        ));
        assert!(!is_allowed_release_url(
            "http://github.com/AnchorGenius/crawl/releases/tag/v0.5.0"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com:8443/AnchorGenius/crawl/releases/tag/v0.5.0"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/AnchorGenius/crawl/releases/%2e%2e/%2e%2e/OtherOrg/repo"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/AnchorGenius/crawl/releases/new"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/AnchorGenius/crawl/releases/edit/v0.5.0"
        ));
        assert!(!is_allowed_release_url(
            "https://evil.example/AnchorGenius/crawl/releases/tag/v0.5.0"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/OtherOrg/crawl/releases/tag/v0.5.0"
        ));
        assert!(!is_allowed_release_url(
            "https://user:pass@github.com/AnchorGenius/crawl/releases/tag/v0.5.0"
        ));
    }

    #[test]
    fn platform_asset_selection_picks_native_installer() {
        let assets = vec![
            GitHubReleaseAsset {
                name: "AnchorGenius-Crawl-0.5.0-x86_64-setup.exe".into(),
                browser_download_url: "https://github.com/AnchorGenius/crawl/releases/download/v0.5.0/AnchorGenius-Crawl-0.5.0-x86_64-setup.exe".into(),
            },
            GitHubReleaseAsset {
                name: "AnchorGenius-Crawl-0.5.0-aarch64-apple-darwin.dmg".into(),
                browser_download_url: "https://github.com/AnchorGenius/crawl/releases/download/v0.5.0/AnchorGenius-Crawl-0.5.0-aarch64-apple-darwin.dmg".into(),
            },
            GitHubReleaseAsset {
                name: "AnchorGenius-Crawl-0.5.0-x86_64.AppImage".into(),
                browser_download_url: "https://github.com/AnchorGenius/crawl/releases/download/v0.5.0/AnchorGenius-Crawl-0.5.0-x86_64.AppImage".into(),
            },
        ];
        let tag_url = "https://github.com/AnchorGenius/crawl/releases/tag/v0.5.0";

        let (win_url, win_lbl) =
            pick_download_target(&assets, tag_url, PlatformInstallKind::WindowsX86_64);
        assert!(win_url.ends_with("-x86_64-setup.exe"));
        assert_eq!(win_lbl, "Download Installer");

        let (mac_url, mac_lbl) =
            pick_download_target(&assets, tag_url, PlatformInstallKind::MacOsArm64);
        assert!(mac_url.ends_with(".dmg"));
        assert_eq!(mac_lbl, "Download DMG");

        let (ai_url, ai_lbl) =
            pick_download_target(&assets, tag_url, PlatformInstallKind::LinuxAppImage);
        assert!(ai_url.ends_with(".AppImage"));
        assert_eq!(ai_lbl, "Download AppImage");

        let (nix_url, nix_lbl) =
            pick_download_target(&assets, tag_url, PlatformInstallKind::LinuxNix);
        assert_eq!(nix_url, tag_url);
        assert_eq!(nix_lbl, "View Release");
    }

    #[test]
    fn platform_detection_distinguishes_appimage_and_nix() {
        assert_eq!(
            PlatformInstallKind::detect_from("linux", "x86_64", true, Some("/tmp/.mount/app")),
            PlatformInstallKind::LinuxAppImage
        );
        assert_eq!(
            PlatformInstallKind::detect_from(
                "linux",
                "x86_64",
                false,
                Some("/nix/store/abc-ag-crawl/bin/ag-crawl-rune")
            ),
            PlatformInstallKind::LinuxNix
        );
        assert_eq!(
            PlatformInstallKind::detect_from("linux", "x86_64", false, Some("/usr/bin/ag-crawl-rune")),
            PlatformInstallKind::LinuxPackage
        );
    }

    #[tokio::test]
    async fn github_check_handles_200_etag_and_304_not_modified() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = tokio::spawn(async move {
            for idx in 0..2 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.expect("read");
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(req.contains("Chrome/160.0.0.0"), "generic UA required: {req}");
                if idx == 0 {
                    let body = serde_json::json!({
                        "tag_name": "v0.5.0",
                        "html_url": "https://github.com/AnchorGenius/crawl/releases/tag/v0.5.0",
                        "draft": false,
                        "prerelease": false,
                        "published_at": "2026-12-28T10:00:00Z",
                        "body": "## Highlights\n- Added automatic release update ribbon and Settings check.\n",
                        "assets": [{
                            "name": "AnchorGenius-Crawl-0.5.0-x86_64.AppImage",
                            "browser_download_url": "https://github.com/AnchorGenius/crawl/releases/download/v0.5.0/AnchorGenius-Crawl-0.5.0-x86_64.AppImage"
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"rel-050\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    sock.write_all(resp.as_bytes()).await.expect("write");
                } else {
                    assert!(
                        req.to_ascii_lowercase().contains("if-none-match: \"rel-050\""),
                        "expected ETag revalidation header: {req}"
                    );
                    let resp = "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n";
                    sock.write_all(resp.as_bytes()).await.expect("write");
                }
            }
        });

        let endpoint = format!("http://{addr}/repos/AnchorGenius/crawl/releases/latest");
        let first = check_latest_github_release(&endpoint, None, PlatformInstallKind::LinuxAppImage)
            .await
            .expect("first check");
        let etag = match first {
            ReleaseCheckOutcome::Latest { release, etag } => {
                assert_eq!(release.version, "0.5.0");
                assert_eq!(release.download_label, "Download AppImage");
                assert!(release.download_url.ends_with(".AppImage"));
                assert_eq!(
                    release.highlights.as_deref(),
                    Some("Added automatic release update ribbon and Settings check.")
                );
                etag
            }
            other => panic!("expected Latest, got {other:?}"),
        };
        assert_eq!(etag.as_deref(), Some("\"rel-050\""));

        let second = check_latest_github_release(
            &endpoint,
            etag.as_deref(),
            PlatformInstallKind::LinuxAppImage,
        )
        .await
        .expect("second check");
        assert_eq!(second, ReleaseCheckOutcome::NotModified);

        server.await.expect("server join");
    }

    #[tokio::test]
    async fn github_check_blocks_redirect_to_non_loopback_http() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let resp = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nConnection: close\r\n\r\n";
            sock.write_all(resp.as_bytes()).await.expect("write");
        });

        let endpoint = format!("http://{addr}/repos/AnchorGenius/crawl/releases/latest");
        let err = check_latest_github_release(&endpoint, None, PlatformInstallKind::LinuxPackage)
            .await
            .expect_err("redirect to metadata IP must fail");
        assert!(
            err.to_string().contains("redirect") || err.to_string().contains("transport"),
            "unexpected error: {err}"
        );
        server.await.expect("server join");
    }
}
