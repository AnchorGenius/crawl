use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crawl_sync::{
    GITHUB_LATEST_RELEASE_API_URL, PlatformInstallKind, ReleaseInfo, SemVer,
    UPDATE_CHECK_INTERVAL_MS, is_allowed_release_url, is_newer_version,
};
use serde::{Deserialize, Serialize};

const UPDATE_STATE_FILE_NAME: &str = "update-state.json";
/// In-memory retry backoff after a failed automatic background check (15 minutes).
pub(crate) const FAILED_BACKGROUND_RETRY_MS: i64 = 15 * 60 * 1000;
static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Distribution channel of the running desktop or CLI binary.
///
/// Dev installs isolate their desktop entry, Wayland/X11 `app_id`, window title, and default
/// SQLite/state directory so they never conflict with an installed release package.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppChannel {
    #[default]
    Release,
    Dev,
}

impl AppChannel {
    /// Detect the active channel from `ANCHORGENIUS_CRAWL_CHANNEL` or the executable filename.
    #[must_use]
    pub fn current() -> Self {
        let env_val = env::var("ANCHORGENIUS_CRAWL_CHANNEL").ok();
        let exe_stem = env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()));
        Self::detect_from(env_val.as_deref(), exe_stem.as_deref())
    }

    #[must_use]
    pub fn detect_from(channel_env: Option<&str>, exe_stem: Option<&str>) -> Self {
        if let Some(raw) = channel_env.map(str::trim).filter(|s| !s.is_empty()) {
            if raw.eq_ignore_ascii_case("dev") {
                return Self::Dev;
            }
            if raw.eq_ignore_ascii_case("release") || raw.eq_ignore_ascii_case("stable") {
                return Self::Release;
            }
        }
        if exe_stem.is_some_and(|stem| stem.to_ascii_lowercase().ends_with("-dev")) {
            return Self::Dev;
        }
        Self::Release
    }

    #[must_use]
    pub const fn is_dev(self) -> bool {
        matches!(self, Self::Dev)
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Dev => "Dev",
        }
    }

    #[must_use]
    pub const fn data_dir_name(self) -> &'static str {
        match self {
            Self::Release => "anchorgenius-crawl",
            Self::Dev => "anchorgenius-crawl-dev",
        }
    }

    #[must_use]
    pub const fn app_id(self) -> &'static str {
        match self {
            Self::Release => "ag-crawl-rune",
            Self::Dev => "ag-crawl-rune-dev",
        }
    }

    #[must_use]
    pub const fn window_title(self) -> &'static str {
        match self {
            Self::Release => "AnchorGenius Crawl",
            Self::Dev => "AnchorGenius Crawl (Dev)",
        }
    }
}

/// Current compile-time package version of AnchorGenius Crawl.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Client-facing snapshot of update check preferences, cached release info, and live status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub current_version: String,
    pub channel: AppChannel,
    pub platform: PlatformInstallKind,
    pub auto_check_enabled: bool,
    pub checking: bool,
    pub last_checked_unix_ms: Option<i64>,
    pub available_release: Option<ReleaseInfo>,
    pub dismissed_version: Option<String>,
    pub last_error: Option<String>,
}

impl UpdateStatus {
    #[must_use]
    pub fn initial(channel: AppChannel, platform: PlatformInstallKind) -> Self {
        Self {
            current_version: APP_VERSION.to_owned(),
            channel,
            platform,
            auto_check_enabled: true,
            checking: false,
            last_checked_unix_ms: None,
            available_release: None,
            dismissed_version: None,
            last_error: None,
        }
    }

    /// True when the cached latest release is strictly newer than the running version.
    #[must_use]
    pub fn has_update(&self) -> bool {
        self.available_release
            .as_ref()
            .is_some_and(|rel| is_newer_version(&self.current_version, &rel.version))
    }

    /// True when the top notification ribbon should be displayed.
    #[must_use]
    pub fn should_show_ribbon(&self) -> bool {
        let Some(rel) = self.available_release.as_ref() else {
            return false;
        };
        if !is_newer_version(&self.current_version, &rel.version) {
            return false;
        }
        let rel_ver = canonical_version_str(&rel.version);
        let dismissed = self
            .dismissed_version
            .as_deref()
            .map(canonical_version_str);
        dismissed.as_deref() != Some(rel_ver.as_str())
    }

    /// True when an automatic background check is due under the 6-hour interval.
    #[must_use]
    pub fn is_check_due(&self, now_unix_ms: i64) -> bool {
        if !self.auto_check_enabled || self.checking {
            return false;
        }
        match self.last_checked_unix_ms {
            None => true,
            Some(prev) => now_unix_ms.saturating_sub(prev) >= UPDATE_CHECK_INTERVAL_MS,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PersistedUpdateState {
    #[serde(default = "default_true")]
    pub auto_check_enabled: bool,
    #[serde(default)]
    pub last_checked_unix_ms: Option<i64>,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub cached_release: Option<ReleaseInfo>,
    #[serde(default)]
    pub dismissed_version: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for PersistedUpdateState {
    fn default() -> Self {
        Self {
            auto_check_enabled: true,
            last_checked_unix_ms: None,
            etag: None,
            cached_release: None,
            dismissed_version: None,
        }
    }
}

pub(crate) struct UpdateManagerState {
    pub state_path: Option<PathBuf>,
    pub persisted: PersistedUpdateState,
    pub status: UpdateStatus,
    pub last_failed_attempt_unix_ms: Option<i64>,
}

impl UpdateManagerState {
    pub(crate) fn for_db_path(db_path: Option<&Path>, channel: AppChannel) -> Self {
        let platform = PlatformInstallKind::detect();
        let state_path = db_path
            .filter(|p| p.to_str() != Some(":memory:"))
            .map(|p| {
                let dir = match p.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                    _ => PathBuf::from("."),
                };
                dir.join(UPDATE_STATE_FILE_NAME)
            });
        let mut persisted = state_path
            .as_deref()
            .and_then(load_persisted_state)
            .unwrap_or_default();

        // Fail closed on cached URLs and versions in case a stale or tampered file exists on disk.
        if let Some(ref mut rel) = persisted.cached_release {
            if !is_allowed_release_url(&rel.release_url)
                || !is_allowed_release_url(&rel.download_url)
                || SemVer::parse(&rel.version).is_none()
            {
                persisted.cached_release = None;
                persisted.etag = None;
            } else {
                rel.version = canonical_version_str(&rel.version);
            }
        }
        if let Some(ref dismissed) = persisted.dismissed_version {
            persisted.dismissed_version = Some(canonical_version_str(dismissed));
        }

        let mut status = UpdateStatus::initial(channel, platform);
        status.auto_check_enabled = persisted.auto_check_enabled;
        status.last_checked_unix_ms = persisted.last_checked_unix_ms;
        status.available_release = persisted.cached_release.clone();
        status.dismissed_version = persisted.dismissed_version.clone();

        Self {
            state_path,
            persisted,
            status,
            last_failed_attempt_unix_ms: None,
        }
    }

    pub(crate) fn in_failed_cooldown(&self, now_unix_ms: i64) -> bool {
        self.last_failed_attempt_unix_ms
            .is_some_and(|ts| now_unix_ms.saturating_sub(ts) < FAILED_BACKGROUND_RETRY_MS)
    }

    pub(crate) fn save(&self) {
        let Some(ref path) = self.state_path else {
            return;
        };
        if let Err(err) = save_persisted_state(path, &self.persisted) {
            tracing::warn!(%err, path = %path.display(), "could not persist update check state");
        }
    }
}

pub(crate) fn resolve_update_api_url() -> String {
    env::var("ANCHORGENIUS_CRAWL_UPDATE_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| GITHUB_LATEST_RELEASE_API_URL.to_owned())
}

pub(crate) fn update_checks_disabled_by_env() -> bool {
    env::var("ANCHORGENIUS_CRAWL_NO_UPDATE_CHECK")
        .ok()
        .is_some_and(|v| {
            let trimmed = v.trim();
            trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
        })
}

pub(crate) fn canonical_version_str(raw: &str) -> String {
    SemVer::parse(raw)
        .map(|v| v.canonical_string())
        .unwrap_or_else(|| {
            let trimmed = raw.trim();
            trimmed
                .strip_prefix('v')
                .or_else(|| trimmed.strip_prefix('V'))
                .unwrap_or(trimmed)
                .to_owned()
        })
}

fn load_persisted_state(path: &Path) -> Option<PersistedUpdateState> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_persisted_state(path: &Path, state: &PersistedUpdateState) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(state)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.tmp.{}.{seq}", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    let rename_res = {
        #[cfg(windows)]
        {
            match fs::rename(&tmp, path) {
                Ok(()) => Ok(()),
                Err(_) => {
                    let _ = fs::remove_file(path);
                    fs::rename(&tmp, path)
                }
            }
        }
        #[cfg(not(windows))]
        {
            fs::rename(&tmp, path)
        }
    };
    if let Err(err) = rename_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_channel_detection_and_isolation_names() {
        assert_eq!(AppChannel::detect_from(None, Some("ag-crawl-rune")), AppChannel::Release);
        assert_eq!(
            AppChannel::detect_from(None, Some("ag-crawl-rune-dev")),
            AppChannel::Dev
        );
        assert_eq!(
            AppChannel::detect_from(Some("dev"), Some("ag-crawl-rune")),
            AppChannel::Dev
        );
        assert_eq!(
            AppChannel::detect_from(Some("release"), Some("ag-crawl-rune-dev")),
            AppChannel::Release
        );
        assert_eq!(AppChannel::Release.app_id(), "ag-crawl-rune");
        assert_eq!(AppChannel::Dev.app_id(), "ag-crawl-rune-dev");
        assert_eq!(AppChannel::Release.data_dir_name(), "anchorgenius-crawl");
        assert_eq!(AppChannel::Dev.data_dir_name(), "anchorgenius-crawl-dev");
    }

    #[test]
    fn update_status_ribbon_dismissal_and_cadence() {
        let mut status = UpdateStatus::initial(AppChannel::Release, PlatformInstallKind::LinuxNix);
        status.current_version = "0.4.2".into();
        assert!(!status.has_update());
        assert!(!status.should_show_ribbon());
        assert!(status.is_check_due(1_000_000));

        status.available_release = Some(ReleaseInfo {
            tag_name: "v0.5.0".into(),
            version: "0.5.0".into(),
            release_url: "https://github.com/AnchorGenius/crawl/releases/tag/v0.5.0".into(),
            download_url: "https://github.com/AnchorGenius/crawl/releases/tag/v0.5.0".into(),
            download_label: "View Release".into(),
            published_at: None,
            highlights: None,
        });
        assert!(status.has_update());
        assert!(status.should_show_ribbon());

        status.dismissed_version = Some("0.5.0".into());
        assert!(status.has_update());
        assert!(!status.should_show_ribbon());

        // Next release supersedes the dismissed version automatically.
        status.available_release.as_mut().unwrap().version = "0.5.1".into();
        assert!(status.should_show_ribbon());

        status.last_checked_unix_ms = Some(10_000);
        assert!(!status.is_check_due(10_000 + UPDATE_CHECK_INTERVAL_MS - 1));
        assert!(status.is_check_due(10_000 + UPDATE_CHECK_INTERVAL_MS));

        status.auto_check_enabled = false;
        assert!(!status.is_check_due(10_000 + UPDATE_CHECK_INTERVAL_MS * 2));
    }

    #[test]
    fn persisted_state_round_trips_and_drops_untrusted_urls() {
        let dir = env::temp_dir().join(format!(
            "ag-crawl-update-state-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let db_path = dir.join("crawl.db");
        let state_path = dir.join(UPDATE_STATE_FILE_NAME);

        let good = PersistedUpdateState {
            auto_check_enabled: true,
            last_checked_unix_ms: Some(123_456),
            etag: Some("\"etag-1\"".into()),
            cached_release: Some(ReleaseInfo {
                tag_name: "v0.5.0".into(),
                version: "0.5.0".into(),
                release_url: "https://github.com/AnchorGenius/crawl/releases/tag/v0.5.0".into(),
                download_url: "https://github.com/AnchorGenius/crawl/releases/tag/v0.5.0".into(),
                download_label: "View Release".into(),
                published_at: None,
                highlights: None,
            }),
            dismissed_version: Some("0.4.9".into()),
        };
        save_persisted_state(&state_path, &good).expect("save");
        let loaded = UpdateManagerState::for_db_path(Some(&db_path), AppChannel::Release);
        assert_eq!(loaded.status.last_checked_unix_ms, Some(123_456));
        assert_eq!(
            loaded.status.available_release.as_ref().map(|r| r.version.as_str()),
            Some("0.5.0")
        );

        let mut bad = good;
        bad.cached_release.as_mut().unwrap().download_url = "https://evil.example/payload.exe".into();
        save_persisted_state(&state_path, &bad).expect("save bad");
        let sanitized = UpdateManagerState::for_db_path(Some(&db_path), AppChannel::Release);
        assert!(sanitized.status.available_release.is_none());
        assert!(sanitized.persisted.etag.is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
