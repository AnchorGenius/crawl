pub mod activity;
pub mod digest;
pub mod report_builder;
mod storage_health;
pub mod theme;
pub mod updates;
mod upload_scope;
pub mod workspace;

use std::env;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crawl_engine::{
    CrawlEngine, CrawlProgressEvent, CrawledPage, ExtractedLink, LiveWeirs, NetworkGuard,
    RedirectHop,
};
use crawl_store::{CrawlStore, StoreError};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{broadcast, mpsc, watch};

use crate::storage_health::StorageHealth;
use crate::upload_scope::UploadScope;

// Re-export only client-facing view models, query types, sync client, and config so UI clients
// and CLI depend exclusively on `crawl-app-api`.
pub use crawl_engine::{
    ChromeHeading, ChunkFitness, ContentAnalysis, ContentBoundaryKind, ContentLint,
    ContentLintSeverity, ContentSection, CrawlConfig, CrawlPhase, CrawlPreset, DiscoveryMeta,
    DuplicateLinkTarget, FeedLink, HeadingCountBreakdown, HreflangLink, IssueSeverity,
    JsonLdBlock, LinkProbeResult, MissingAltImage, PageIssue, PassageReadiness, ReadabilityStats,
    RichResultEligibility, SchemaDiff, SchemaDiffKind, SchemaEntity, SchemaEntityStatus,
    SchemaFinding, SchemaParityCheck, SchemaPropStatus, SchemaProperty, SchemaSeverity,
    SchemaSyntax, SchemaValueKind, SectionDiff, SectionDiffKind, SectionElements, SectionLink,
    SocialCardMeta, StructuredDataAnalysis, TemplateContentBlueprint, TemplatePageOutlier,
    TemplateSchemaBlueprint, TemplateSchemaOutlier, TemplateSchemaTypeCoverage,
    TemplateSectionConsensus, TermAlignment, TermSignal, analyze_content_html,
    analyze_structured_data_html, detect_chrome_binary, diff_structured_data, normalize_start_url,
};
pub use crawl_store::{
    AnomalyBucket, BridgeSimulation, CannibalizationArc, ChangeDirection, CorridorLinkSample,
    CrawlDiff, DEPTH_LABELS, DepthCell, DepthFlowEdge, InlinkRef, LatencyHistogram, LinkCorridor,
    LinkStatusInfo, LinkStatusSource, OutliersKind, PageChangeItem, PageHistoryReport,
    PageInspectorData, PageQuery, PageRow, PageRunDelta, PageRunSnapshot, PageSlice,
    PageTransitionEvent, PathHop, ProofKind, RootCause, RunRecord, RunSilhouette, RunSummary,
    SamplePageSummary, SemanticBridge, SortColumn, SoundingReport, StatusChange, StatusFilter,
    TemplateColumn, TemplateContract, TitleChange, UrlOverlayRecord, VerdictSummary, VerdictTone,
    VerifyReport, VerifyUrlOutcome, WordDepthBreakdown, classify_url_template,
    format_relative_unix_ms, format_ttfb_range, format_unix_ms_short, human_issue_label,
    ttfb_bucket_bounds,
};
pub use crawl_export::{
    CellValue, ColumnFilter, ColumnFilterOp, EMPTY_CELL_LABEL, ExportError, ExportFormat,
    ExportSheet, ExportWorkbook, FilteredSheetResult, ReportDocument, ReportOptions, ReportScope,
    ReportSection, ReportTone, TableSortSpec, TableViewSpec, apply_table_view,
    build_filters_applied_sheet, distinct_column_values, is_column_numeric,
    is_pdf_export_available,
};
pub use crawl_sync::{
    CloudConnectionState, CompleteSliceRequest, CrawlSliceLease, GITHUB_LATEST_RELEASE_API_URL,
    GITHUB_RELEASES_WEB_URL, HttpSyncClient, LOCAL_CRAWLER_SOURCE, OpenCrawlRequest,
    OpenCrawlResponse, PlatformInstallKind, RawPageBatchRequest, RawPageUpload,
    ReleaseCheckOutcome, ReleaseInfo, SyncError, SyncTransport, UPDATE_CHECK_INTERVAL_MS,
    UrlCloudOverlay, encode_gzip_base64, is_allowed_release_url, is_newer_version,
};
pub use updates::{APP_VERSION, AppChannel, UpdateStatus};
pub use activity::{ActivityEntry, ActivityLevel, ActivityLog, MAX_ACTIVITY_ENTRIES};
pub use digest::{
    CalloutAction, CalloutEvidenceItem, CheckStatus, ContractCheck, PageCallout, PageDigest,
};
pub use report_builder::{
    ChartExportKind, LEDGER_EXPORT_LIMIT, ReportExportResult, ReportRequest, ReportTarget,
    build_chart_sheet, build_report_document, sheet_click_depth, sheet_content_depth,
    sheet_corridor_links, sheet_depth_bucket_pages, sheet_latency_histogram, sheet_link_corridors,
    sheet_outliers_pages, sheet_page_callouts, sheet_page_content_lints,
    sheet_page_content_sections, sheet_page_discovery, sheet_page_editorial_links,
    sheet_page_history, sheet_page_inlinks, sheet_page_outlinks, sheet_page_rich_results,
    sheet_page_schema_entities, sheet_page_schema_findings, sheet_page_top_terms,
    sheet_root_causes, sheet_sample_pages, sheet_template_content_blueprint,
    sheet_template_content_outliers, sheet_template_schema_blueprint,
    sheet_template_schema_outliers, sheet_templates, sheet_url_ledger, template_health_score,
};
pub use theme::{InkwakePalette, Rgba8};
pub use workspace::{
    CrawlHub, MAX_JUMP_HISTORY, MAX_WORKSPACE_TABS, OpenBehavior, OpenHint, PageComparisonDelta,
    PageSection, PaneSlot, StructuralCrumb, WorkspaceRoute, WorkspaceState, WorkspaceTab,
    short_host_label, short_url_path,
};

const SYNC_BATCH_MAX_PAGES: usize = 50;
const DEFAULT_PROBE_CONCURRENCY: usize = 6;
const POST_CRAWL_PROBE_LIMIT: usize = 60;
const APP_DATA_DIR_NAME: &str = "anchorgenius-crawl";
const DEFAULT_DB_FILE_NAME: &str = "crawl.db";

/// Resolve the default persistent SQLite database path for local crawl history.
///
/// Honors `ANCHORGENIUS_CRAWL_DB` when set. Otherwise uses the channel-scoped data directory
/// (`anchorgenius-crawl` for Release, `anchorgenius-crawl-dev` for Dev) under `$XDG_DATA_HOME`,
/// Windows `%LOCALAPPDATA%`/`%APPDATA%`, or `$HOME/.local/share`, and finally `./crawl.db`.
pub fn default_db_path() -> PathBuf {
    if let Ok(override_path) = env::var("ANCHORGENIUS_CRAWL_DB") {
        let trimmed = override_path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    default_db_path_for_channel(AppChannel::current())
}

/// Resolve the default persistent SQLite database path for an explicit [`AppChannel`].
pub fn default_db_path_for_channel(channel: AppChannel) -> PathBuf {
    let xdg = env::var("XDG_DATA_HOME").ok();
    #[cfg(windows)]
    let local_app_data = env::var("LOCALAPPDATA").ok();
    #[cfg(not(windows))]
    let local_app_data: Option<String> = None;
    #[cfg(windows)]
    let app_data = env::var("APPDATA").ok();
    #[cfg(not(windows))]
    let app_data: Option<String> = None;
    let home = env::var("HOME").ok();
    #[cfg(windows)]
    let user_profile = env::var("USERPROFILE").ok();
    #[cfg(not(windows))]
    let user_profile: Option<String> = None;
    default_db_path_for_dir_from(
        channel.data_dir_name(),
        xdg.as_deref(),
        local_app_data.as_deref(),
        app_data.as_deref(),
        home.as_deref(),
        user_profile.as_deref(),
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn default_db_path_from(
    xdg_data_home: Option<&str>,
    local_app_data: Option<&str>,
    app_data: Option<&str>,
    home: Option<&str>,
    user_profile: Option<&str>,
) -> PathBuf {
    default_db_path_for_dir_from(
        APP_DATA_DIR_NAME,
        xdg_data_home,
        local_app_data,
        app_data,
        home,
        user_profile,
    )
}

fn default_db_path_for_dir_from(
    app_dir_name: &str,
    xdg_data_home: Option<&str>,
    local_app_data: Option<&str>,
    app_data: Option<&str>,
    home: Option<&str>,
    user_profile: Option<&str>,
) -> PathBuf {
    if let Some(xdg) = xdg_data_home.map(str::trim).filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg)
            .join(app_dir_name)
            .join(DEFAULT_DB_FILE_NAME);
    }
    if let Some(local) = local_app_data.map(str::trim).filter(|v| !v.is_empty()) {
        return PathBuf::from(local)
            .join(app_dir_name)
            .join(DEFAULT_DB_FILE_NAME);
    }
    if let Some(roaming) = app_data.map(str::trim).filter(|v| !v.is_empty()) {
        return PathBuf::from(roaming)
            .join(app_dir_name)
            .join(DEFAULT_DB_FILE_NAME);
    }
    if let Some(home) = home.map(str::trim).filter(|v| !v.is_empty()) {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join(app_dir_name)
            .join(DEFAULT_DB_FILE_NAME);
    }
    if let Some(profile) = user_profile.map(str::trim).filter(|v| !v.is_empty()) {
        return PathBuf::from(profile)
            .join(".local")
            .join("share")
            .join(app_dir_name)
            .join(DEFAULT_DB_FILE_NAME);
    }
    PathBuf::from("./crawl.db")
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("store error: {0}")]
    Store(#[from] crawl_store::StoreError),
    #[error("crawl error: {0}")]
    Crawl(#[from] crawl_engine::CrawlError),
    #[error("sync error: {0}")]
    Sync(#[from] crawl_sync::SyncError),
    #[error("export failed: {0}")]
    Export(#[from] crawl_export::ExportError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("a crawl is already running")]
    CrawlAlreadyRunning,
    #[error("internal lock poisoned")]
    LockPoisoned,
    #[error("run #{run_id} failed: {message}")]
    RunFailed { run_id: i64, message: String },
}

/// Connection settings for uploading a local crawl run to AnchorGenius Cloud.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudSyncConfig {
    pub base_url: String,
    pub bearer_token: String,
    pub website_id: String,
    pub org_slug: String,
    pub plan_tier: String,
}

/// Every client action flows through this single UI-agnostic command enum.
#[derive(Clone, Debug)]
pub enum Command {
    StartCrawl(CrawlConfig),
    CancelCrawl,
    AddLiveWeir {
        pattern: String,
    },
    VerifyUrls {
        cause_id: String,
        issue_code: String,
        urls: Vec<String>,
        render_js: bool,
    },
    ExportCsv {
        run_id: i64,
        path: PathBuf,
    },
    SyncRunToCloud {
        run_id: i64,
        config: CloudSyncConfig,
    },
    CheckForUpdates {
        force: bool,
    },
}

/// Live events pushed from the core to any subscribed client (Rune, GPUI, CLI, mobile).
#[derive(Clone, Debug)]
pub enum AppEvent {
    CrawlStarted {
        run_id: i64,
        start_url: String,
        max_pages: usize,
    },
    CrawlPhase {
        run_id: i64,
        phase: CrawlPhase,
        detail: String,
    },
    CrawlProgress {
        run_id: i64,
        pages_crawled: usize,
        pages_failed: usize,
        queued_urls: usize,
        in_flight: usize,
        max_pages: usize,
        last_url: String,
        status_code: Option<u16>,
        response_time_ms: Option<u64>,
        error: Option<String>,
    },
    CrawlFinished {
        run_id: i64,
        pages_crawled: usize,
        pages_failed: usize,
        status: String,
        /// Why the run failed. Set exactly when `status` is "failed".
        failure: Option<String>,
    },
    WeirAdded {
        pattern: String,
    },
    /// Something limits the current crawl or check, for example an unreadable robots.txt.
    Warning {
        message: String,
    },
    VerifyCompleted(VerifyReport),
    CsvExported {
        run_id: i64,
        rows: usize,
        path: PathBuf,
    },
    SyncCompleted {
        run_id: i64,
        website_id: String,
        remote_crawl_id: String,
        pages_uploaded: usize,
        overlays_applied: usize,
    },
    UpdateStatusChanged(UpdateStatus),
    Error {
        message: String,
    },
}

/// Result summary returned after syncing a local crawl run to AnchorGenius Cloud.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSummary {
    pub run_id: i64,
    pub website_id: String,
    pub remote_crawl_id: String,
    pub pages_uploaded: usize,
    pub batches_sent: usize,
    pub overlays_applied: usize,
}

/// Result summary returned after claiming and executing one org crawl slice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SliceRunResult {
    pub org_slug: String,
    pub slice_id: String,
    pub crawl_id: String,
    pub website_id: String,
    pub pages_crawled: usize,
    pub pages_failed: usize,
    pub pages_uploaded: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ActiveCrawlState {
    pub run_id: Option<i64>,
    pub running: bool,
    pub start_url: String,
    pub max_pages: usize,
    pub pages_crawled: usize,
    pub pages_failed: usize,
    pub queued_urls: usize,
    pub in_flight: usize,
    pub last_url: String,
    pub last_status: Option<u16>,
    pub last_ttfb_ms: Option<u64>,
    pub phase: CrawlPhase,
    pub phase_detail: String,
    pub started_at_unix_ms: i64,
    pub last_event_unix_ms: i64,
    /// Limits the operator should know about, in the order they were found.
    pub warnings: Vec<String>,
    /// Why the run failed. `None` while it runs and after a run that worked.
    pub failure: Option<String>,
}

fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

struct Inner {
    runtime: Runtime,
    store: Mutex<CrawlStore>,
    events: broadcast::Sender<AppEvent>,
    active: Mutex<ActiveCrawlState>,
    cancel_tx: Mutex<Option<watch::Sender<bool>>>,
    active_weirs: Mutex<LiveWeirs>,
    cloud_state: Mutex<CloudConnectionState>,
    channel: AppChannel,
    persistent_updates: bool,
    updates: Mutex<updates::UpdateManagerState>,
}

impl Inner {
    /// Ask the active crawl to stop. Does nothing when no crawl is active.
    fn cancel_active_crawl(&self) {
        if let Ok(guard) = self.cancel_tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.send(true);
        }
    }

    /// Note the result of one database write. Stops the crawl when the database does not recover.
    fn note_write<T>(
        &self,
        health: &mut StorageHealth,
        run_id: i64,
        what: &str,
        result: &Result<T, String>,
    ) -> bool {
        let saved = health.note(result);
        if let Err(error) = result {
            tracing::error!(run_id, %error, "could not save {what}");
            if health.is_down() {
                self.cancel_active_crawl();
            }
        }
        saved
    }
}

/// Run one database call on a thread that may block, and return every failure as text.
async fn with_store<T, F>(inner: &Arc<Inner>, action: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&mut CrawlStore) -> Result<T, StoreError> + Send + 'static,
{
    let inner = Arc::clone(inner);
    tokio::task::spawn_blocking(move || {
        let mut store = inner
            .store
            .lock()
            .map_err(|_| AppError::LockPoisoned.to_string())?;
        action(&mut store).map_err(|err| err.to_string())
    })
    .await
    .unwrap_or_else(|err| Err(format!("database task failed: {err}")))
}

fn blocking_run_result(
    run_id: i64,
    status: &str,
    failure: Option<String>,
) -> Result<i64, AppError> {
    if status != "failed" && failure.is_none() {
        return Ok(run_id);
    }
    let message = failure.unwrap_or_else(|| "the crawl ended with an error".to_owned());
    Err(AppError::RunFailed { run_id, message })
}

/// Newest older run of the same site that stored at least one page.
///
/// `runs` can be in any order. Start URLs are compared after normalization, so `example.com` and
/// `https://example.com/` are the same site.
#[must_use]
pub fn previous_run_of_same_site(runs: &[RunRecord], run_id: i64) -> Option<i64> {
    let site = |run: &RunRecord| {
        normalize_start_url(&run.start_url).unwrap_or_else(|_| run.start_url.clone())
    };
    let current = site(runs.iter().find(|run| run.id == run_id)?);
    runs.iter()
        .filter(|run| run.id < run_id && run.pages_crawled > 0 && site(run) == current)
        .map(|run| run.id)
        .max()
}

/// Thread-safe, UI-framework-agnostic handle to the AnchorGenius Crawl core.
#[derive(Clone)]
pub struct AppHandle {
    inner: Arc<Inner>,
}

impl AppHandle {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path = db_path.as_ref();
        let store = CrawlStore::open(path)?;
        Self::from_store(store, Some(path))
    }

    /// Open the default persistent SQLite database, creating parent directories if needed.
    pub fn open_default() -> Result<Self, AppError> {
        Self::open_with_parents(default_db_path())
    }

    fn open_with_parents(db_path: PathBuf) -> Result<Self, AppError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        Self::open(db_path)
    }

    pub fn open_in_memory() -> Result<Self, AppError> {
        let store = CrawlStore::open_in_memory()?;
        Self::from_store(store, None)
    }

    fn from_store(store: CrawlStore, db_path: Option<&Path>) -> Result<Self, AppError> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()?;
        let (events, _) = broadcast::channel(2048);
        let channel = AppChannel::current();
        let persistent_updates = db_path.is_some_and(|p| p.to_str() != Some(":memory:"));
        let update_state = updates::UpdateManagerState::for_db_path(db_path, channel);
        Ok(Self {
            inner: Arc::new(Inner {
                runtime,
                store: Mutex::new(store),
                events,
                active: Mutex::new(ActiveCrawlState::default()),
                cancel_tx: Mutex::new(None),
                active_weirs: Mutex::new(LiveWeirs::default()),
                cloud_state: Mutex::new(CloudConnectionState::OfflineOss),
                channel,
                persistent_updates,
                updates: Mutex::new(update_state),
            }),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.inner.events.subscribe()
    }

    /// Subscribe to core events over a standard library channel that survives broadcast lag
    /// without dropping the listener.
    pub fn subscribe_mpsc(&self) -> std::sync::mpsc::Receiver<AppEvent> {
        let mut rx = self.inner.events.subscribe();
        let (tx, std_rx) = std::sync::mpsc::channel();
        self.inner.runtime.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if tx.send(ev).is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        std_rx
    }

    pub fn active_state(&self) -> ActiveCrawlState {
        self.inner
            .active
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn cloud_state(&self) -> CloudConnectionState {
        self.inner
            .cloud_state
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_cloud_state(&self, state: CloudConnectionState) -> Result<(), AppError> {
        let mut guard = self
            .inner
            .cloud_state
            .lock()
            .map_err(|_| AppError::LockPoisoned)?;
        *guard = state;
        Ok(())
    }

    /// Active distribution channel (`Release` vs `Dev`).
    #[must_use]
    pub fn channel(&self) -> AppChannel {
        self.inner.channel
    }

    /// Current cached and live desktop update check state.
    #[must_use]
    pub fn update_status(&self) -> UpdateStatus {
        self.inner
            .updates
            .lock()
            .map(|g| g.status.clone())
            .unwrap_or_else(|_| UpdateStatus::initial(self.inner.channel, PlatformInstallKind::detect()))
    }

    /// Enable or disable periodic automatic update checks and persist the preference.
    pub fn set_auto_update_check(&self, enabled: bool) -> UpdateStatus {
        let snapshot = if let Ok(mut guard) = self.inner.updates.lock() {
            guard.persisted.auto_check_enabled = enabled;
            guard.status.auto_check_enabled = enabled;
            guard.save();
            guard.status.clone()
        } else {
            UpdateStatus::initial(self.inner.channel, PlatformInstallKind::detect())
        };
        let _ = self
            .inner
            .events
            .send(AppEvent::UpdateStatusChanged(snapshot.clone()));
        snapshot
    }

    /// Seed an in-memory update status snapshot for demo scenes and headless UI tests.
    pub fn seed_update_status_for_demo(&self, status: UpdateStatus) {
        if let Ok(mut guard) = self.inner.updates.lock() {
            guard.persisted.auto_check_enabled = status.auto_check_enabled;
            guard.persisted.last_checked_unix_ms = status.last_checked_unix_ms;
            guard.persisted.cached_release = status.available_release.clone();
            guard.persisted.dismissed_version = status.dismissed_version.clone();
            guard.status = status;
        }
    }

    /// Dismiss the notification ribbon for a specific version until a newer release ships.
    pub fn dismiss_update_version(&self, version: &str) -> UpdateStatus {
        let clean = updates::canonical_version_str(version);
        let snapshot = if let Ok(mut guard) = self.inner.updates.lock() {
            let val = if clean.is_empty() { None } else { Some(clean) };
            guard.persisted.dismissed_version = val.clone();
            guard.status.dismissed_version = val;
            guard.save();
            guard.status.clone()
        } else {
            UpdateStatus::initial(self.inner.channel, PlatformInstallKind::detect())
        };
        let _ = self
            .inner
            .events
            .send(AppEvent::UpdateStatusChanged(snapshot.clone()));
        snapshot
    }

    /// Run a non-blocking GitHub Releases check.
    ///
    /// When `force` is false, obeys `auto_check_enabled`, the 6-hour interval cache,
    /// `ANCHORGENIUS_CRAWL_NO_UPDATE_CHECK`, and skips in-memory test instances.
    /// When `force` is true, always checks immediately without ETag cache and reports errors.
    pub fn check_for_updates(&self, force: bool) {
        if !force && (!self.inner.persistent_updates || updates::update_checks_disabled_by_env()) {
            return;
        }
        let now_ms = current_unix_ms();
        let (etag, platform, started_status) = {
            let Ok(mut guard) = self.inner.updates.lock() else {
                return;
            };
            if guard.status.checking {
                return;
            }
            if !force && (!guard.status.is_check_due(now_ms) || guard.in_failed_cooldown(now_ms)) {
                return;
            }
            guard.status.checking = true;
            if force {
                guard.status.last_error = None;
            }
            let etag = if force {
                None
            } else {
                guard.persisted.etag.clone()
            };
            (etag, guard.status.platform, guard.status.clone())
        };

        let _ = self
            .inner
            .events
            .send(AppEvent::UpdateStatusChanged(started_status));

        let api_url = updates::resolve_update_api_url();
        let inner = Arc::clone(&self.inner);
        self.inner.runtime.spawn(async move {
            let result =
                crawl_sync::check_latest_github_release(&api_url, etag.as_deref(), platform).await;
            let checked_ms = current_unix_ms();
            let updated_status = {
                let Ok(mut guard) = inner.updates.lock() else {
                    return;
                };
                guard.status.checking = false;
                match result {
                    Ok(ReleaseCheckOutcome::NotModified) => {
                        guard.last_failed_attempt_unix_ms = None;
                        guard.persisted.last_checked_unix_ms = Some(checked_ms);
                        guard.status.last_checked_unix_ms = Some(checked_ms);
                        guard.status.last_error = None;
                        guard.save();
                    }
                    Ok(ReleaseCheckOutcome::Latest { release, etag }) => {
                        guard.last_failed_attempt_unix_ms = None;
                        guard.persisted.last_checked_unix_ms = Some(checked_ms);
                        guard.persisted.etag = etag;
                        guard.persisted.cached_release = Some(release.clone());
                        guard.status.last_checked_unix_ms = Some(checked_ms);
                        guard.status.available_release = Some(release);
                        guard.status.last_error = None;
                        guard.save();
                    }
                    Ok(ReleaseCheckOutcome::NoStableRelease) => {
                        guard.last_failed_attempt_unix_ms = None;
                        guard.persisted.last_checked_unix_ms = Some(checked_ms);
                        guard.persisted.etag = None;
                        guard.persisted.cached_release = None;
                        guard.status.last_checked_unix_ms = Some(checked_ms);
                        guard.status.available_release = None;
                        guard.status.last_error = None;
                        guard.save();
                    }
                    Err(err) => {
                        // Keep persisted last_checked_unix_ms untouched on failure, and record an
                        // in-memory backoff so offline sessions do not spam retries on every poll.
                        guard.last_failed_attempt_unix_ms = Some(checked_ms);
                        if force {
                            guard.status.last_error = Some(err.to_string());
                        } else {
                            guard.status.last_error = None;
                            tracing::debug!(%err, "background update check failed");
                        }
                    }
                }
                guard.status.clone()
            };
            let _ = inner
                .events
                .send(AppEvent::UpdateStatusChanged(updated_status));
        });
    }

    /// Dispatch a user or agent command to the core.
    pub fn dispatch(&self, cmd: Command) -> Result<(), AppError> {
        match cmd {
            Command::StartCrawl(config) => self.start_crawl(config).map(|_| ()),
            Command::CancelCrawl => {
                self.inner.cancel_active_crawl();
                Ok(())
            }
            Command::AddLiveWeir { pattern } => {
                self.add_live_weir(pattern);
                Ok(())
            }
            Command::VerifyUrls {
                cause_id,
                issue_code,
                urls,
                render_js,
            } => self.start_verify_urls(cause_id, issue_code, urls, render_js),
            Command::ExportCsv { run_id, path } => {
                let app = self.clone();
                self.inner.runtime.spawn(async move {
                    let export_app = app.clone();
                    let export_path = path.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        export_app.export_csv(run_id, &export_path)
                    })
                    .await;
                    match res {
                        Ok(Ok(rows)) => {
                            let _ = app
                                .inner
                                .events
                                .send(AppEvent::CsvExported { run_id, rows, path });
                        }
                        Ok(Err(err)) => {
                            let _ = app.inner.events.send(AppEvent::Error {
                                message: format!("CSV export failed: {err}"),
                            });
                        }
                        Err(join_err) => {
                            let _ = app.inner.events.send(AppEvent::Error {
                                message: format!("CSV export task failed: {join_err}"),
                            });
                        }
                    }
                });
                Ok(())
            }
            Command::SyncRunToCloud { run_id, config } => self.start_cloud_sync(run_id, config),
            Command::CheckForUpdates { force } => {
                self.check_for_updates(force);
                Ok(())
            }
        }
    }

    /// Start an async crawl run and return its persisted `run_id`.
    pub fn start_crawl(&self, mut config: CrawlConfig) -> Result<i64, AppError> {
        {
            let active = self.inner.active.lock().map_err(|_| AppError::LockPoisoned)?;
            if active.running {
                return Err(AppError::CrawlAlreadyRunning);
            }
        }

        config.start_url = normalize_start_url(&config.start_url)?;
        let engine = CrawlEngine::for_config(&config)?;
        let run_id = {
            let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
            store.create_run(&config.start_url)?
        };

        let now_ms = current_unix_ms();
        let max_pages = config.max_pages;
        let (cancel_tx, cancel_rx) = watch::channel(false);
        {
            let mut active = self.inner.active.lock().map_err(|_| AppError::LockPoisoned)?;
            *active = ActiveCrawlState {
                run_id: Some(run_id),
                running: true,
                start_url: config.start_url.clone(),
                max_pages,
                pages_crawled: 0,
                pages_failed: 0,
                queued_urls: 1,
                in_flight: 0,
                last_url: config.start_url.clone(),
                last_status: None,
                last_ttfb_ms: None,
                phase: CrawlPhase::Starting,
                phase_detail: format!("Preparing crawl for {}", config.start_url),
                started_at_unix_ms: now_ms,
                last_event_unix_ms: now_ms,
                warnings: Vec::new(),
                failure: None,
            };
        }
        {
            let mut guard = self
                .inner
                .cancel_tx
                .lock()
                .map_err(|_| AppError::LockPoisoned)?;
            *guard = Some(cancel_tx);
        }

        let weirs = LiveWeirs::from_patterns(&config.exclude_patterns);
        if let Ok(mut guard) = self.inner.active_weirs.lock() {
            *guard = weirs.clone();
        }

        let _ = self.inner.events.send(AppEvent::CrawlStarted {
            run_id,
            start_url: config.start_url.clone(),
            max_pages,
        });

        let inner = Arc::clone(&self.inner);
        let (tx, mut rx) = mpsc::channel(256);
        let mut probe_cancel_rx = cancel_rx.clone();
        let start_url_for_probe = config.start_url.clone();
        let user_agent_for_probe = config.user_agent.clone();

        self.inner.runtime.spawn(async move {
            let crawl_task =
                tokio::spawn(async move { engine.run_with_weirs(config, weirs, tx, cancel_rx).await });

            let mut pages_crawled = 0usize;
            let mut pages_failed = 0usize;
            let mut queued_urls = 1usize;
            let mut in_flight = 0usize;
            let mut final_status = "completed".to_owned();
            let mut storage = StorageHealth::default();
            let mut failure: Option<String> = None;

            while let Some(ev) = rx.recv().await {
                match ev {
                    CrawlProgressEvent::Started { .. } => {}
                    CrawlProgressEvent::PhaseChanged { phase, detail } => {
                        if let CrawlPhase::CrawlingPages {
                            queued,
                            in_flight: active_w,
                            ..
                        } = &phase
                        {
                            queued_urls = *queued;
                            in_flight = *active_w;
                        }
                        let ts = current_unix_ms();
                        if let Ok(mut active) = inner.active.lock() {
                            active.phase = phase.clone();
                            active.phase_detail = detail.clone();
                            active.queued_urls = queued_urls;
                            active.in_flight = in_flight;
                            active.last_event_unix_ms = ts;
                        }
                        let _ = inner.events.send(AppEvent::CrawlPhase {
                            run_id,
                            phase,
                            detail,
                        });
                    }
                    CrawlProgressEvent::Warning { message } => {
                        if let Ok(mut active) = inner.active.lock() {
                            active.warnings.push(message.clone());
                        }
                        let _ = inner.events.send(AppEvent::Warning { message });
                    }
                    // The database is down and the crawl stops. Pages that are still on the way
                    // cannot be saved.
                    CrawlProgressEvent::PageCrawled(_) | CrawlProgressEvent::PageFailed { .. }
                        if storage.is_down() => {}
                    CrawlProgressEvent::PageCrawled(page) => {
                        let last_url = page.url.clone();
                        let status_code = page.status_code;
                        let response_time_ms = page.response_time_ms;
                        let saved =
                            with_store(&inner, move |store| store.record_page(run_id, &page)).await;
                        // A page that is not in the database is lost, so it counts as failed.
                        if inner.note_write(&mut storage, run_id, "a crawled page", &saved) {
                            pages_crawled += 1;
                        } else {
                            pages_failed += 1;
                        }
                        let ts = current_unix_ms();
                        if let Ok(mut active) = inner.active.lock() {
                            active.pages_crawled = pages_crawled;
                            active.pages_failed = pages_failed;
                            active.last_url = last_url.clone();
                            active.last_status = Some(status_code);
                            active.last_ttfb_ms = Some(response_time_ms);
                            active.last_event_unix_ms = ts;
                        }
                        let _ = inner.events.send(AppEvent::CrawlProgress {
                            run_id,
                            pages_crawled,
                            pages_failed,
                            queued_urls,
                            in_flight,
                            max_pages,
                            last_url,
                            status_code: Some(status_code),
                            response_time_ms: Some(response_time_ms),
                            error: saved
                                .err()
                                .map(|err| format!("could not save this page: {err}")),
                        });
                    }
                    CrawlProgressEvent::PageFailed { url, error, .. } => {
                        let saved =
                            with_store(&inner, move |store| store.record_failure(run_id)).await;
                        inner.note_write(&mut storage, run_id, "a failed page", &saved);
                        pages_failed += 1;
                        let ts = current_unix_ms();
                        if let Ok(mut active) = inner.active.lock() {
                            active.pages_failed = pages_failed;
                            active.last_url = url.clone();
                            active.last_status = None;
                            active.last_ttfb_ms = None;
                            active.last_event_unix_ms = ts;
                        }
                        let _ = inner.events.send(AppEvent::CrawlProgress {
                            run_id,
                            pages_crawled,
                            pages_failed,
                            queued_urls,
                            in_flight,
                            max_pages,
                            last_url: url,
                            status_code: None,
                            response_time_ms: None,
                            error: Some(error),
                        });
                    }
                    CrawlProgressEvent::Completed { cancelled, .. } => {
                        if cancelled {
                            final_status = "cancelled".to_owned();
                        }
                    }
                }
            }

            match crawl_task.await {
                Ok(Ok(())) => {}
                Ok(Err(err)) => failure = Some(err.to_string()),
                Err(join_err) => {
                    failure = Some(format!(
                        "Crawl worker task aborted unexpectedly: {join_err}"
                    ));
                }
            }
            failure = failure.or_else(|| storage.failure_message());
            if failure.is_some() {
                final_status = "failed".to_owned();
            }

            // Polite bounded post-crawl HEAD probe pass for uncrawled internal and external links.
            if final_status == "completed" && !*probe_cancel_rx.borrow() {
                let candidate_urls = with_store(&inner, move |store| {
                    store.list_unprobed_outlinks(run_id, POST_CRAWL_PROBE_LIMIT)
                })
                .await
                .unwrap_or_else(|error| {
                    tracing::error!(run_id, %error, "could not list outgoing links to check");
                    Vec::new()
                });

                let is_local_crawl = crawl_engine::is_loopback_url(&start_url_for_probe);
                let urls_to_probe: Vec<String> = if is_local_crawl {
                    candidate_urls
                        .into_iter()
                        .filter(|u| crawl_engine::is_loopback_url(u))
                        .collect()
                } else {
                    candidate_urls
                };

                if !urls_to_probe.is_empty() {
                    let probe_total = urls_to_probe.len();
                    let phase = CrawlPhase::ProbingOutlinks {
                        checked: 0,
                        total: probe_total,
                    };
                    let detail = format!(
                        "Checking status of {probe_total} unvisited outgoing link(s) via bounded HEAD..."
                    );
                    let ts = current_unix_ms();
                    if let Ok(mut active) = inner.active.lock() {
                        active.phase = phase.clone();
                        active.phase_detail = detail.clone();
                        active.last_event_unix_ms = ts;
                    }
                    let _ = inner.events.send(AppEvent::CrawlPhase {
                        run_id,
                        phase,
                        detail,
                    });

                    let probe_fut = crawl_engine::probe_urls_batch(
                        urls_to_probe,
                        DEFAULT_PROBE_CONCURRENCY,
                        &user_agent_for_probe,
                        NetworkGuard::for_site(&start_url_for_probe),
                    );
                    let cancel_fut = async {
                        while !*probe_cancel_rx.borrow() {
                            if probe_cancel_rx.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    };
                    tokio::select! {
                        results = probe_fut => {
                            let checked = results.len();
                            if !results.is_empty() {
                                let saved = with_store(&inner, move |store| {
                                    store.upsert_link_probes(run_id, &results)
                                })
                                .await;
                                if !inner.note_write(&mut storage, run_id, "link checks", &saved) {
                                    failure = storage.failure_message();
                                    final_status = "failed".to_owned();
                                }
                            }
                            let phase = CrawlPhase::ProbingOutlinks {
                                checked,
                                total: probe_total,
                            };
                            let detail = format!("Checked {checked} of {probe_total} outgoing links.");
                            let _ = inner.events.send(AppEvent::CrawlPhase {
                                run_id,
                                phase,
                                detail,
                            });
                        }
                        () = cancel_fut => {
                            final_status = "cancelled".to_owned();
                        }
                    }
                }
            }

            {
                let phase = CrawlPhase::Finalizing;
                let detail = "Finalizing run and building site sounding...".to_owned();
                let ts = current_unix_ms();
                if let Ok(mut active) = inner.active.lock() {
                    active.phase = phase.clone();
                    active.phase_detail = detail.clone();
                    active.last_event_unix_ms = ts;
                }
                let _ = inner.events.send(AppEvent::CrawlPhase {
                    run_id,
                    phase,
                    detail,
                });
            }

            let status_for_db = final_status.clone();
            let saved =
                with_store(&inner, move |store| store.finish_run(run_id, &status_for_db)).await;
            if !inner.note_write(&mut storage, run_id, "the end of the run", &saved) {
                final_status = "failed".to_owned();
                failure = failure.or_else(|| storage.failure_message());
                // Try once more, so the stored run does not say "running" forever.
                let saved =
                    with_store(&inner, move |store| store.finish_run(run_id, "failed")).await;
                inner.note_write(&mut storage, run_id, "the failed run status", &saved);
            }

            if let Some(message) = &failure {
                let _ = inner.events.send(AppEvent::Error {
                    message: message.clone(),
                });
            }

            if let Ok(mut active) = inner.active.lock() {
                active.running = false;
                active.failure = failure.clone();
                active.in_flight = 0;
                active.queued_urls = 0;
                active.last_event_unix_ms = current_unix_ms();
            }
            if let Ok(mut guard) = inner.cancel_tx.lock() {
                *guard = None;
            }

            let _ = inner.events.send(AppEvent::CrawlFinished {
                run_id,
                pages_crawled,
                pages_failed,
                status: final_status,
                failure,
            });
        });

        Ok(run_id)
    }

    /// Blocking crawl helper convenient for CLI commands and tests. Returns
    /// `AppError::RunFailed` when the run ended with the status "failed".
    ///
    /// The result comes from the finish event of this run. `active_state()` can already describe
    /// the next run.
    pub fn run_crawl_blocking(&self, config: CrawlConfig) -> Result<i64, AppError> {
        let mut rx = self.subscribe();
        let run_id = self.start_crawl(config)?;
        loop {
            let ended = match rx.blocking_recv() {
                Ok(AppEvent::CrawlFinished {
                    run_id: done_id,
                    status,
                    failure,
                    ..
                }) if done_id == run_id => Some((status, failure)),
                Ok(_) => None,
                // The finish event can be one of the lost events. The database knows the result.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    self.stored_end_status(run_id)?.map(|status| (status, None))
                }
                Err(broadcast::error::RecvError::Closed) => {
                    Some(("failed".to_owned(), Some("the event stream closed".to_owned())))
                }
            };
            if let Some((status, failure)) = ended {
                return blocking_run_result(run_id, &status, failure);
            }
        }
    }

    /// Status of a run that has ended, or `None` while it is still open in the database.
    fn stored_end_status(&self, run_id: i64) -> Result<Option<String>, AppError> {
        Ok(self
            .list_runs()?
            .into_iter()
            .find(|run| run.id == run_id && run.finished_at_unix_ms.is_some())
            .map(|run| run.status))
    }

    /// Non-blocking cloud sync for UI clients.
    ///
    /// Builds an `HttpSyncClient` and spawns upload plus reverse-sync on the internal Tokio
    /// runtime. On success, updates `cloud_state` to `Connected` and emits
    /// `AppEvent::SyncCompleted`. On error, emits `AppEvent::Error`.
    pub fn start_cloud_sync(&self, run_id: i64, cfg: CloudSyncConfig) -> Result<(), AppError> {
        let client = HttpSyncClient::new(
            &cfg.base_url,
            &cfg.bearer_token,
            env!("CARGO_PKG_VERSION"),
        )?;
        let app = self.clone();

        self.inner.runtime.spawn(async move {
            match app
                .sync_run_to_cloud_inner(run_id, &cfg.website_id, &client)
                .await
            {
                Ok(summary) => {
                    let _ = app.set_cloud_state(CloudConnectionState::Connected {
                        org_slug: cfg.org_slug,
                        plan_tier: cfg.plan_tier,
                    });
                    let _ = app.inner.events.send(AppEvent::SyncCompleted {
                        run_id: summary.run_id,
                        website_id: summary.website_id,
                        remote_crawl_id: summary.remote_crawl_id,
                        pages_uploaded: summary.pages_uploaded,
                        overlays_applied: summary.overlays_applied,
                    });
                }
                Err(err) => {
                    let _ = app.inner.events.send(AppEvent::Error {
                        message: err.to_string(),
                    });
                }
            }
        });

        Ok(())
    }

    /// Stream a local crawl run's raw snapshots to AnchorGenius Cloud, pull
    /// reverse-sync overlays into `url_overlays`, and emit `AppEvent::SyncCompleted`.
    pub fn sync_run_to_cloud(
        &self,
        run_id: i64,
        website_id: &str,
        transport: &dyn SyncTransport,
    ) -> Result<SyncSummary, AppError> {
        self.inner
            .runtime
            .block_on(self.sync_run_to_cloud_async(run_id, website_id, transport))
    }

    /// Async implementation of `sync_run_to_cloud` for callers already inside a Tokio runtime.
    pub async fn sync_run_to_cloud_async(
        &self,
        run_id: i64,
        website_id: &str,
        transport: &dyn SyncTransport,
    ) -> Result<SyncSummary, AppError> {
        let summary = self
            .sync_run_to_cloud_inner(run_id, website_id, transport)
            .await?;

        let _ = self.inner.events.send(AppEvent::SyncCompleted {
            run_id: summary.run_id,
            website_id: summary.website_id.clone(),
            remote_crawl_id: summary.remote_crawl_id.clone(),
            pages_uploaded: summary.pages_uploaded,
            overlays_applied: summary.overlays_applied,
        });

        Ok(summary)
    }

    async fn sync_run_to_cloud_inner(
        &self,
        run_id: i64,
        website_id: &str,
        transport: &dyn SyncTransport,
    ) -> Result<SyncSummary, AppError> {
        let (total_pages, scope) = {
            let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
            let start_url = store.run_start_url(run_id)?.unwrap_or_default();
            let scope = UploadScope::new(&start_url, store.list_page_urls(run_id)?);
            (store.run_summary(run_id)?.total_pages, scope)
        };

        let open_req = OpenCrawlRequest {
            source: LOCAL_CRAWLER_SOURCE.to_owned(),
            crawler_version: env!("CARGO_PKG_VERSION").to_owned(),
            max_pages: total_pages.max(1),
        };
        let opened = transport.open_crawl(website_id, &open_req).await?;
        let batch_limit = opened.max_batch_pages.clamp(1, SYNC_BATCH_MAX_PAGES);

        let mut after_page_id = 0i64;
        let mut pages_uploaded = 0usize;
        let mut batches_sent = 0usize;

        loop {
            let raw_pages = {
                let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
                store.raw_pages_for_sync(run_id, after_page_id, batch_limit)?
            };
            if raw_pages.is_empty() {
                break;
            }
            if let Some(last) = raw_pages.last() {
                after_page_id = last.page_id;
            }

            let batch = RawPageBatchRequest {
                pages: raw_pages
                    .into_iter()
                    .map(|p| {
                        let html = in_scope_html(
                            &scope,
                            &p.final_url,
                            p.raw_html_gzip.as_deref(),
                            p.raw_html_sha256,
                        );
                        RawPageUpload {
                            url: p.url,
                            final_url: p.final_url,
                            http_status: Some(p.status_code),
                            content_type: p.content_type,
                            fetched_at_unix_ms: p.fetched_at_unix_ms,
                            raw_html_gzip_base64: html.gzip_base64,
                            raw_html_sha256: html.sha256,
                        }
                    })
                    .collect(),
            };
            let batch_len = batch.pages.len();
            transport
                .upload_batch(website_id, &opened.crawl_id, &batch)
                .await?;
            pages_uploaded += batch_len;
            batches_sent += 1;
        }

        transport.finish_crawl(website_id, &opened.crawl_id).await?;

        let cloud_overlays = transport.fetch_overlay(website_id).await?;
        let records: Vec<UrlOverlayRecord> = cloud_overlays
            .into_iter()
            .map(overlay_from_cloud)
            .collect();
        let overlays_applied = {
            let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
            store.upsert_overlays(run_id, &records)?
        };

        Ok(SyncSummary {
            run_id,
            website_id: website_id.to_owned(),
            remote_crawl_id: opened.crawl_id,
            pages_uploaded,
            batches_sent,
            overlays_applied,
        })
    }

    /// Claim one org crawl slice, crawl its `seed_urls` politely at `lease.max_rps`, upload raw
    /// pages to `lease.crawl_id`, and report slice completion.
    ///
    /// The seed URLs come from the cloud, so a slice only ever reaches public addresses.
    pub fn run_org_slice_once(
        &self,
        org_slug: &str,
        node_id: &str,
        transport: &dyn SyncTransport,
    ) -> Result<Option<SliceRunResult>, AppError> {
        self.inner
            .runtime
            .block_on(self.run_org_slice_once_async(org_slug, node_id, transport))
    }

    /// Async implementation of `run_org_slice_once` for callers already inside a Tokio runtime.
    pub async fn run_org_slice_once_async(
        &self,
        org_slug: &str,
        node_id: &str,
        transport: &dyn SyncTransport,
    ) -> Result<Option<SliceRunResult>, AppError> {
        self.run_org_slice_with_guard(org_slug, node_id, transport, NetworkGuard::public_only())
            .await
    }

    async fn run_org_slice_with_guard(
        &self,
        org_slug: &str,
        node_id: &str,
        transport: &dyn SyncTransport,
        guard: NetworkGuard,
    ) -> Result<Option<SliceRunResult>, AppError> {
        let Some(lease) = transport.claim_org_slice(org_slug, node_id).await? else {
            return Ok(None);
        };

        let start_url = lease
            .seed_urls
            .iter()
            .find(|url| normalize_start_url(url).is_ok())
            .cloned()
            .unwrap_or_else(|| "https://invalid.local/".to_owned());
        let mut cfg = CrawlConfig::new(start_url);
        cfg.max_pages = lease.seed_urls.len().max(1);
        cfg.max_depth = 0;
        cfg.discover_sitemaps = false;
        cfg.capture_raw_html = true;
        cfg.requests_per_second = if lease.max_rps.is_finite() && lease.max_rps > 0.0 {
            lease.max_rps
        } else {
            2.0
        };

        let engine = CrawlEngine::for_config_with_guard(&cfg, guard)?;
        let scope = UploadScope::new(&cfg.start_url, &lease.seed_urls);
        let (tx, mut rx) = mpsc::channel(128);
        let (cancel_tx, cancel_rx) = watch::channel(false);

        let seed_urls = lease.seed_urls.clone();
        let crawl_fut = engine.crawl_seed_list(cfg, seed_urls, tx, cancel_rx);

        let upload_fut = async {
            let mut pending: Vec<RawPageUpload> = Vec::with_capacity(SYNC_BATCH_MAX_PAGES);
            let mut pages_crawled = 0usize;
            let mut pages_failed = 0usize;
            let mut pages_uploaded = 0usize;
            let mut upload_err: Option<SyncError> = None;

            while let Some(ev) = rx.recv().await {
                match ev {
                    CrawlProgressEvent::PageCrawled(page) => {
                        pages_crawled += 1;
                        if upload_err.is_some() {
                            continue;
                        }
                        pending.push(raw_upload_from_page(*page, &scope));
                        if pending.len() >= SYNC_BATCH_MAX_PAGES {
                            let batch = RawPageBatchRequest {
                                pages: std::mem::take(&mut pending),
                            };
                            let count = batch.pages.len();
                            match transport
                                .upload_batch(&lease.website_id, &lease.crawl_id, &batch)
                                .await
                            {
                                Ok(()) => pages_uploaded += count,
                                Err(err) => {
                                    upload_err = Some(err);
                                    let _ = cancel_tx.send(true);
                                }
                            }
                        }
                    }
                    CrawlProgressEvent::PageFailed { .. } => {
                        pages_failed += 1;
                    }
                    CrawlProgressEvent::Warning { message } => {
                        let _ = self.inner.events.send(AppEvent::Warning { message });
                    }
                    CrawlProgressEvent::Started { .. }
                    | CrawlProgressEvent::PhaseChanged { .. }
                    | CrawlProgressEvent::Completed { .. } => {}
                }
            }

            if let Some(err) = upload_err {
                return Err(AppError::Sync(err));
            }

            if !pending.is_empty() {
                let count = pending.len();
                transport
                    .upload_batch(
                        &lease.website_id,
                        &lease.crawl_id,
                        &RawPageBatchRequest { pages: pending },
                    )
                    .await?;
                pages_uploaded += count;
            }

            Ok((pages_crawled, pages_failed, pages_uploaded))
        };

        let (crawl_res, upload_res) = tokio::join!(crawl_fut, upload_fut);
        crawl_res?;
        let (pages_crawled, pages_failed, pages_uploaded) = upload_res?;

        transport
            .complete_org_slice(
                org_slug,
                &lease.slice_id,
                &CompleteSliceRequest {
                    node_id: node_id.to_owned(),
                    pages_crawled,
                    pages_failed,
                },
            )
            .await?;

        Ok(Some(SliceRunResult {
            org_slug: org_slug.to_owned(),
            slice_id: lease.slice_id,
            crawl_id: lease.crawl_id,
            website_id: lease.website_id,
            pages_crawled,
            pages_failed,
            pages_uploaded,
        }))
    }

    pub fn list_runs(&self) -> Result<Vec<RunRecord>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.list_runs()?)
    }

    pub fn summary(&self, run_id: i64) -> Result<RunSummary, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.run_summary(run_id)?)
    }

    pub fn query_rows(&self, run_id: i64, query: &PageQuery) -> Result<PageSlice, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.query_pages(run_id, query)?)
    }

    /// Query a canonical outlier dataset using the exact same filter and sort semantics as
    /// `ChartExportKind::Outliers*` tabular exports.
    pub fn query_outliers(
        &self,
        run_id: i64,
        kind: OutliersKind,
        limit: usize,
    ) -> Result<PageSlice, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.query_outliers(run_id, kind, limit)?)
    }

    pub fn inspect_page(&self, page_id: i64) -> Result<Option<PageInspectorData>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.inspect_page(page_id)?)
    }

    /// Longitudinal evolution of a URL across all crawl runs stored locally.
    pub fn page_history(
        &self,
        url: &str,
        active_run_id: i64,
    ) -> Result<PageHistoryReport, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.page_history(url, active_run_id)?)
    }

    /// Deterministic content structure analysis parsed from a stored page's raw HTML snapshot.
    pub fn page_content_analysis(&self, page_id: i64) -> Result<Option<ContentAnalysis>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.page_content_analysis(page_id)?)
    }

    /// Cross-page deterministic content blueprint (consensus headings & outliers) for a template.
    pub fn template_content_blueprint(
        &self,
        run_id: i64,
        template_id: &str,
    ) -> Result<TemplateContentBlueprint, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.template_content_blueprint(run_id, template_id)?)
    }

    /// Deterministic Schema.org, Rich Results, Social Card, and Discovery analysis
    /// parsed from a stored page's raw HTML snapshot.
    pub fn page_structured_data(
        &self,
        page_id: i64,
    ) -> Result<Option<StructuredDataAnalysis>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.page_structured_data(page_id)?)
    }

    /// Cross-page deterministic structured data blueprint (type coverage, missing fields, outliers)
    /// for a URL template.
    pub fn template_schema_blueprint(
        &self,
        run_id: i64,
        template_id: &str,
    ) -> Result<TemplateSchemaBlueprint, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.template_schema_blueprint(run_id, template_id)?)
    }

    pub fn find_page_id_by_url(&self, run_id: i64, url: &str) -> Result<Option<i64>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.find_page_id_by_url(run_id, url)?)
    }

    /// List up to `limit` distinct target URLs in `run_id` that have not been crawled or probed yet.
    pub fn list_unprobed_outlinks(
        &self,
        run_id: i64,
        limit: usize,
    ) -> Result<Vec<String>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.list_unprobed_outlinks(run_id, limit)?)
    }

    /// Probe a list of URLs via polite redirect-aware `HEAD` (with `GET` fallback), persist the
    /// results into `link_probes` for `run_id`, and return the probe results.
    pub fn probe_urls_for_run(
        &self,
        run_id: i64,
        urls: Vec<String>,
    ) -> Result<Vec<LinkProbeResult>, AppError> {
        self.inner
            .runtime
            .block_on(self.probe_urls_for_run_async(run_id, urls))
    }

    /// Async implementation of `probe_urls_for_run` for callers already inside a Tokio runtime.
    pub async fn probe_urls_for_run_async(
        &self,
        run_id: i64,
        urls: Vec<String>,
    ) -> Result<Vec<LinkProbeResult>, AppError> {
        if urls.is_empty() {
            return Ok(Vec::new());
        }
        let start_url = {
            let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
            store.run_start_url(run_id)?.unwrap_or_default()
        };
        let results = crawl_engine::probe_urls_batch(
            urls,
            DEFAULT_PROBE_CONCURRENCY,
            crawl_engine::DEFAULT_PROBE_USER_AGENT,
            NetworkGuard::for_site(&start_url),
        )
        .await;
        if !results.is_empty() {
            let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
            store.upsert_link_probes(run_id, &results)?;
        }
        Ok(results)
    }

    /// Spawn a non-blocking `HEAD` probe pass on the internal Tokio runtime and invoke `on_done`
    /// with the persisted results when finished.
    pub fn spawn_probe_urls_for_run<F>(&self, run_id: i64, urls: Vec<String>, on_done: F)
    where
        F: FnOnce(Result<Vec<LinkProbeResult>, AppError>) + Send + 'static,
    {
        let app = self.clone();
        self.inner.runtime.spawn(async move {
            let outcome = app.probe_urls_for_run_async(run_id, urls).await;
            on_done(outcome);
        });
    }

    pub fn diff_runs(&self, base_run_id: i64, compare_run_id: i64) -> Result<CrawlDiff, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.diff_runs(base_run_id, compare_run_id)?)
    }

    pub fn export_csv(&self, run_id: i64, path: impl AsRef<Path>) -> Result<usize, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        let file = File::create(path)?;
        Ok(store.export_csv(run_id, file)?)
    }

    /// Build a typed tabular `ExportSheet` for a chart, table, or page detail section.
    pub fn build_chart_sheet(
        &self,
        run_id: i64,
        kind: &ChartExportKind,
    ) -> Result<ExportSheet, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        report_builder::build_chart_sheet(&store, run_id, kind)
    }

    /// Export any `ChartExportKind` dataset directly to `path` in `format`.
    pub fn export_chart(
        &self,
        run_id: i64,
        kind: &ChartExportKind,
        format: ExportFormat,
        path: impl AsRef<Path>,
    ) -> Result<ReportExportResult, AppError> {
        self.export_chart_filtered(
            run_id,
            kind,
            &TableViewSpec::default(),
            format,
            path.as_ref(),
        )
    }

    /// Export any `ChartExportKind` dataset using the active `TableViewSpec` filter and sort view.
    ///
    /// When `view.is_active()` is true, writes or embeds the `"Filters Applied"` provenance sheet
    /// alongside the filtered and sorted rows.
    pub fn export_chart_filtered(
        &self,
        run_id: i64,
        kind: &ChartExportKind,
        view: &TableViewSpec,
        format: ExportFormat,
        path: &Path,
    ) -> Result<ReportExportResult, AppError> {
        let sheet = self.build_chart_sheet(run_id, kind)?;
        let out_path = path.to_path_buf();
        let outcome = crawl_export::write_filtered_sheet_to_path(&sheet, view, format, &out_path)?;
        Ok(ReportExportResult {
            bytes_written: outcome.bytes_written,
            rows_exported: outcome.exported_rows,
            total_rows: outcome.total_rows,
            filter_sheet_included: outcome.filter_sheet_included,
            companion_filter_path: outcome.companion_filter_path,
            format,
            path: out_path,
        })
    }

    /// Build a composable, cross-filtered `ReportDocument` for a site, template, or single page.
    pub fn build_report_document(
        &self,
        run_id: i64,
        req: &ReportRequest,
    ) -> Result<ReportDocument, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        report_builder::build_report_document(&store, run_id, req)
    }

    /// Export a shareable report document in HTML, PDF, XLSX, TXT, CSV, or JSON format.
    pub fn export_report(
        &self,
        run_id: i64,
        req: &ReportRequest,
        format: ExportFormat,
        opts: &ReportOptions,
        path: impl AsRef<Path>,
    ) -> Result<ReportExportResult, AppError> {
        let out_path = path.as_ref().to_path_buf();
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        if format == ExportFormat::Csv {
            let sheet = match &req.target {
                ReportTarget::Site => self.build_chart_sheet(
                    run_id,
                    &ChartExportKind::UrlLedger {
                        template_scope: None,
                        issue_scope: None,
                        status_filter: StatusFilter::All,
                        search: None,
                        min_ttfb_ms: None,
                        max_ttfb_ms: None,
                    },
                )?,
                ReportTarget::Template { template_id } => self.build_chart_sheet(
                    run_id,
                    &ChartExportKind::UrlLedger {
                        template_scope: Some(template_id.clone()),
                        issue_scope: None,
                        status_filter: StatusFilter::All,
                        search: None,
                        min_ttfb_ms: None,
                        max_ttfb_ms: None,
                    },
                )?,
                ReportTarget::Page { page_id } => {
                    let outlinks = self.build_chart_sheet(
                        run_id,
                        &ChartExportKind::PageOutlinks { page_id: *page_id },
                    )?;
                    if !outlinks.rows.is_empty() {
                        outlinks
                    } else {
                        let sections = self.build_chart_sheet(
                            run_id,
                            &ChartExportKind::PageContentSections { page_id: *page_id },
                        )?;
                        if !sections.rows.is_empty() {
                            sections
                        } else {
                            outlinks
                        }
                    }
                }
            };
            let csv = crawl_export::export_sheet_csv(&sheet);
            let bytes = csv.as_bytes();
            fs::write(&out_path, bytes)?;
            let rows_exported = sheet.rows.len();
            return Ok(ReportExportResult {
                bytes_written: bytes.len(),
                rows_exported,
                total_rows: rows_exported,
                filter_sheet_included: false,
                companion_filter_path: None,
                format,
                path: out_path,
            });
        }

        let doc = self.build_report_document(run_id, req)?;
        let (bytes_written, rows_exported) = match format {
            ExportFormat::Html => {
                let written = crawl_export::write_report_html(&doc, opts, &out_path)?;
                (written, report_builder::count_report_rows(&doc))
            }
            ExportFormat::Pdf => {
                let written = crawl_export::render_report_pdf(&doc, opts, &out_path)?;
                (written, report_builder::count_report_rows(&doc))
            }
            ExportFormat::Xlsx => {
                let workbook = crawl_export::report_to_workbook(&doc);
                let rows = workbook.sheets.iter().map(|s| s.rows.len()).sum();
                let bytes = crawl_export::export_workbook_xlsx(&workbook)?;
                fs::write(&out_path, &bytes)?;
                (bytes.len(), rows)
            }
            ExportFormat::Txt => {
                let txt = crawl_export::report_to_txt(&doc);
                let bytes = txt.as_bytes();
                fs::write(&out_path, bytes)?;
                (bytes.len(), report_builder::count_report_rows(&doc))
            }
            ExportFormat::Json => {
                let json = serde_json::to_string_pretty(&doc).map_err(ExportError::Json)?;
                let bytes = json.as_bytes();
                fs::write(&out_path, bytes)?;
                (bytes.len(), report_builder::count_report_rows(&doc))
            }
            ExportFormat::Csv => unreachable!("CSV handled above"),
        };

        Ok(ReportExportResult {
            bytes_written,
            rows_exported,
            total_rows: rows_exported,
            filter_sheet_included: false,
            companion_filter_path: None,
            format,
            path: out_path,
        })
    }

    /// Whether a local Chrome or Chromium binary is available for PDF report rendering.
    #[must_use]
    pub fn is_pdf_export_available() -> bool {
        crawl_export::is_pdf_export_available()
    }

    /// Add a Mid-Flight Weir pattern so the active crawl skips matching URLs immediately.
    pub fn add_live_weir(&self, pattern: impl Into<String>) {
        let pat = pattern.into();
        if pat.trim().is_empty() {
            return;
        }
        if let Ok(guard) = self.inner.active_weirs.lock() {
            guard.add(pat.clone());
        }
        let _ = self.inner.events.send(AppEvent::WeirAdded { pattern: pat });
    }

    /// Build the full Sounding Desk report for `run_id`, optionally comparing against `compare_run_id`.
    pub fn sounding_report(
        &self,
        run_id: i64,
        compare_run_id: Option<i64>,
    ) -> Result<SoundingReport, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.sounding_report(run_id, compare_run_id)?)
    }

    /// Exact BFS click-depth bucket drill-down matching `sounding_report` depth buckets identically.
    pub fn pages_for_depth_bucket(
        &self,
        run_id: i64,
        depth_bucket: Option<usize>,
        template_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SamplePageSummary>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.list_pages_for_depth_bucket(run_id, depth_bucket, template_id, limit)?)
    }

    /// Single-pass BFS click-depth bucketing across all 6 tiers (`0..=4` and `5 = SHELF`).
    pub fn list_pages_by_depth_buckets(
        &self,
        run_id: i64,
        template_id: Option<&str>,
        per_bucket_limit: usize,
    ) -> Result<[Vec<SamplePageSummary>; 6], AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.list_pages_by_depth_buckets(run_id, template_id, per_bucket_limit)?)
    }

    /// Exact internal link corridor drill-down between `from_template` and `to_template`.
    pub fn corridor_links(
        &self,
        run_id: i64,
        from_template: &str,
        to_template: &str,
        limit: usize,
    ) -> Result<Vec<CorridorLinkSample>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.list_corridor_links(run_id, from_template, to_template, limit)?)
    }

    /// List up to `limit` pages for `run_id` (capped at 25,000) for uncapped drill-downs and exports.
    pub fn list_all_pages_for_export(
        &self,
        run_id: i64,
        limit: usize,
    ) -> Result<Vec<PageRow>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.list_all_pages_for_export(run_id, limit)?)
    }

    /// Miniature cross-section silhouettes for Cold-Start recent sites and Timeline ticks.
    pub fn run_silhouettes(&self) -> Result<Vec<RunSilhouette>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.run_silhouettes()?)
    }

    /// Real BFS shortest crawl path from Depth 0 homepage to `page_id`.
    pub fn shortest_path(&self, run_id: i64, page_id: i64) -> Result<Vec<PathHop>, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.shortest_path_from_root(run_id, page_id)?)
    }

    /// Simulate adding a direct link bridge from `from_template` to `to_template`.
    pub fn simulate_bridge(
        &self,
        run_id: i64,
        from_template: &str,
        to_template: &str,
    ) -> Result<BridgeSimulation, AppError> {
        let store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        Ok(store.simulate_link_bridge(run_id, from_template, to_template)?)
    }

    /// Targeted 5-URL live verification loop (non-blocking, emits `AppEvent::VerifyCompleted`).
    pub fn start_verify_urls(
        &self,
        cause_id: String,
        issue_code: String,
        urls: Vec<String>,
        render_js: bool,
    ) -> Result<(), AppError> {
        let sample: Vec<String> = urls.into_iter().take(5).collect();
        let Some(first) = sample.first().cloned() else {
            return Ok(());
        };
        let mut cfg = CrawlConfig::new(first);
        cfg.max_pages = sample.len();
        cfg.concurrency = sample.len().clamp(1, 5);
        cfg.requests_per_second = 10.0;
        cfg.discover_sitemaps = false;
        cfg.render_js = render_js;

        let engine = CrawlEngine::for_config(&cfg)?;
        let events = self.inner.events.clone();

        self.inner.runtime.spawn(async move {
            let (tx, mut rx) = mpsc::channel(16);
            let (_cancel_tx, cancel_rx) = watch::channel(false);
            let task = tokio::spawn(async move {
                engine.crawl_seed_list(cfg, sample, tx, cancel_rx).await
            });

            let mut outcomes = Vec::new();
            while let Some(ev) = rx.recv().await {
                match ev {
                    CrawlProgressEvent::PageCrawled(page) => {
                        let hops = page.redirect_chain.len();
                        let still_has_issue = match issue_code.as_str() {
                            "http_4xx" => (400..500).contains(&page.status_code),
                            "http_5xx" => page.status_code >= 500,
                            "redirect_chain" => hops >= 2,
                            code => page.issues.iter().any(|i| i.code == code),
                        };
                        outcomes.push(VerifyUrlOutcome {
                            url: page.url,
                            status_code: page.status_code,
                            redirect_hops: hops,
                            title: page.title,
                            still_has_issue,
                            response_time_ms: page.response_time_ms,
                        });
                    }
                    CrawlProgressEvent::PageFailed { url, .. } => {
                        outcomes.push(VerifyUrlOutcome {
                            url,
                            status_code: 0,
                            redirect_hops: 0,
                            title: None,
                            still_has_issue: true,
                            response_time_ms: 0,
                        });
                    }
                    CrawlProgressEvent::Warning { message } => {
                        let _ = events.send(AppEvent::Warning { message });
                    }
                    _ => {}
                }
            }

            if let Ok(Err(err)) = task.await {
                let _ = events.send(AppEvent::Error {
                    message: format!("Verify failed: {err}"),
                });
                return;
            }

            let checked = outcomes.len();
            let still_failing = outcomes.iter().filter(|o| o.still_has_issue).count();
            let fixed = checked.saturating_sub(still_failing);
            let _ = events.send(AppEvent::VerifyCompleted(VerifyReport {
                cause_id,
                issue_code,
                checked,
                fixed,
                still_failing,
                outcomes,
            }));
        });

        Ok(())
    }

    /// Seed a multi-template Sounding Desk demo run (including link corridors, a redirect chain,
    /// broken pages, a faceted `/shop?*` crawl trap, and optional AnchorGenius Cloud GSC overlays).
    pub fn seed_sounding_demo_run(&self, connected: bool) -> Result<i64, AppError> {
        let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        let run_id = store.create_run("https://example-shop.test/")?;

        let link = |path: &str, anchor: &str| ExtractedLink {
            target_url: format!("https://example-shop.test{path}"),
            anchor_text: anchor.into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        };
        let ext_link = |url: &str, anchor: &str| ExtractedLink {
            target_url: url.into(),
            anchor_text: anchor.into(),
            rel: "noopener".into(),
            is_internal: false,
            in_boilerplate_landmark: false,
        };

        let mut pages = vec![
            demo_page("/", 200, 0, Some("Example Shop | Running Gear & Guides"), 980, 14, 2, 0, vec![], vec![]),
            demo_page("/pricing", 200, 1, Some("Team & Club Pricing"), 610, 8, 0, 0, vec![], vec![]),
            demo_page("/guides/running-shoes-flat-feet", 200, 1, Some("Best Running Shoes for Flat Feet (2026)"), 2140, 11, 3, 0, vec![], vec![]),
            demo_page("/guides/stability-shoes-2025", 200, 1, Some("Stability Running Shoes Review"), 1890, 9, 1, 0, vec![], vec![
                PageIssue { code: "canonical_mismatch".into(), severity: IssueSeverity::Warning, message: "Canonical points to /guides/running-shoes-flat-feet.".into() }
            ]),
            demo_page("/guides/wet-grip-outsoles", 200, 2, Some("Wet-Grip Outsoles Tested in Rain"), 1420, 8, 1, 0, vec![], vec![]),
            demo_page("/guides/marathon-rotation", 200, 2, Some("Two-Shoe Marathon Rotation Guide"), 1580, 9, 1, 0, vec![], vec![]),
            demo_page("/products/trail-runner-v4", 200, 2, Some("Trail Runner v4 Waterproof"), 640, 8, 0, 0, vec![], vec![
                PageIssue { code: "canonical_mismatch".into(), severity: IssueSeverity::Critical, message: "Hardcoded staging canonical https://staging.example-shop.test/products/trail-runner-v4".into() },
                PageIssue { code: "missing_meta_description".into(), severity: IssueSeverity::Warning, message: "Page has no meta description.".into() },
            ]),
            demo_page("/products/recovery-slide", 200, 3, Some("Post-Run Recovery Slide"), 530, 5, 0, 0, vec![], vec![
                PageIssue { code: "canonical_mismatch".into(), severity: IssueSeverity::Critical, message: "Hardcoded staging canonical https://staging.example-shop.test/products/recovery-slide".into() },
                PageIssue { code: "missing_h1".into(), severity: IssueSeverity::Warning, message: "Page has no H1 heading.".into() },
            ]),
            demo_page("/products/carbon-racer-pro", 200, 3, Some("Carbon Racer Pro Marathon Shoe"), 780, 6, 0, 0, vec![], vec![
                PageIssue { code: "canonical_mismatch".into(), severity: IssueSeverity::Critical, message: "Hardcoded staging canonical https://staging.example-shop.test/products/carbon-racer-pro".into() },
            ]),
            demo_page("/products/merino-ankle-sock", 200, 3, Some("Merino Trail Sock"), 410, 4, 0, 0, vec![], vec![
                PageIssue { code: "canonical_mismatch".into(), severity: IssueSeverity::Critical, message: "Hardcoded staging canonical https://staging.example-shop.test/products/merino-ankle-sock".into() },
            ]),
            demo_page("/blog/arch-support-myths", 200, 2, Some("Arch Support Myths Every Runner Hears"), 1650, 10, 2, 0, vec![], vec![]),
            demo_page("/blog/winter-layering-checklist", 200, 2, Some("Winter Layering Checklist"), 1320, 8, 1, 0, vec![], vec![]),
            demo_page("/blog/legacy-marathon-checklist", 404, 3, None, 0, 0, 0, 0, vec![], vec![
                PageIssue { code: "http_4xx".into(), severity: IssueSeverity::Critical, message: "Broken URL returned HTTP 404.".into() },
            ]),
            demo_page("/promo/winter-clearance", 200, 1, Some("Seasonal Running Deals"), 420, 6, 0, 2, vec![
                RedirectHop { url: "https://example-shop.test/promo/winter-clearance".into(), status_code: 301 },
                RedirectHop { url: "https://example-shop.test/deals/2025".into(), status_code: 301 },
            ], vec![
                PageIssue { code: "redirect_chain".into(), severity: IssueSeverity::Warning, message: "Redirect chain has 2 hops before final URL.".into() },
            ]),
            demo_page("/promo/spring-outlet", 200, 2, Some("Spring Running Outlet"), 380, 5, 0, 2, vec![
                RedirectHop { url: "https://example-shop.test/promo/spring-outlet".into(), status_code: 301 },
                RedirectHop { url: "https://example-shop.test/deals/spring".into(), status_code: 301 },
            ], vec![
                PageIssue { code: "redirect_chain".into(), severity: IssueSeverity::Warning, message: "Redirect chain has 2 hops before final URL.".into() },
            ]),
            demo_page("/shop?sort=price&page=1", 200, 3, Some("Shop All Running Gear"), 210, 12, 0, 0, vec![], vec![]),
            demo_page("/shop?sort=price&page=2", 200, 4, Some("Shop All Running Gear"), 210, 12, 0, 0, vec![], vec![]),
            demo_page("/shop?sort=rating&color=navy&page=3", 200, 4, Some("Shop All Running Gear"), 210, 12, 0, 0, vec![], vec![]),
            demo_page("/shop?sort=newest&size=43&page=4", 200, 5, Some("Shop All Running Gear"), 210, 12, 0, 0, vec![], vec![]),
            demo_page("/shop?sort=popular&color=black&page=5", 200, 5, Some("Shop All Running Gear"), 210, 12, 0, 0, vec![], vec![]),
        ];

        // Wire realistic inter-template link corridors so GPU Bezier currents & BFS paths work!
        pages[0].links = vec![
            link("/pricing", "Pricing"),
            link("/guides/running-shoes-flat-feet", "Running shoe guides"),
            link("/guides/stability-shoes-2025", "Stability shoes"),
            link("/promo/winter-clearance", "Winter clearance"),
            link("/blog/arch-support-myths", "Running blog"),
            link("/shop?sort=price&page=1", "Browse catalog"),
            ext_link(
                "https://docs.runnerslab.example/wet-traction-report",
                "RunnersLab wet traction report",
            ),
        ];
        pages[2].links = vec![
            link("/products/trail-runner-v4", "Best waterproof pick"),
            link("/guides/wet-grip-outsoles", "Wet-grip testing"),
        ];
        pages[3].links = vec![
            link("/guides/marathon-rotation", "Shoe rotation"),
            link("/blog/winter-layering-checklist", "Winter layering"),
        ];
        pages[4].links = vec![
            link("/products/carbon-racer-pro", "Carbon race option"),
            link("/products/recovery-slide", "Post-run recovery"),
        ];
        pages[6].links = vec![
            link("/guides/running-shoes-flat-feet", "Running shoes for flat feet"),
            link("/guides/wet-grip-outsoles", "Wet-grip outsole review"),
            link("/promo/winter-clearance", "Seasonal running deals"),
            link("/blog/legacy-marathon-checklist", "Legacy marathon checklist"),
            ext_link(
                "https://docs.runnerslab.example/wet-traction-report",
                "RunnersLab wet traction report",
            ),
        ];
        pages[10].links = vec![
            link("/guides/running-shoes-flat-feet", "Flat feet guide"),
            link("/blog/winter-layering-checklist", "Winter layering"),
        ];
        pages[11].links = vec![
            link("/products/merino-ankle-sock", "Merino trail socks"),
            link("/blog/legacy-marathon-checklist", "Marathon checklist"),
        ];
        pages[13].links = vec![link("/promo/spring-outlet", "Spring outlet")];
        pages[15].links = vec![link("/shop?sort=price&page=2", "Page 2")];
        pages[16].links = vec![link("/shop?sort=rating&color=navy&page=3", "Page 3")];
        pages[17].links = vec![link("/shop?sort=newest&size=43&page=4", "Page 4")];
        pages[18].links = vec![link("/shop?sort=popular&color=black&page=5", "Page 5")];

        for page in &pages {
            store.record_page(run_id, page)?;
        }
        store.upsert_link_probes(
            run_id,
            &[LinkProbeResult {
                url: "https://docs.runnerslab.example/wet-traction-report".into(),
                status_code: 200,
                initial_status_code: Some(301),
                redirect_hops: 1,
                final_url: Some(
                    "https://runnerslab.example/research/wet-traction-2026".into(),
                ),
                error_message: None,
                checked_at_unix_ms: 1_765_618_000_000,
            }],
        )?;
        store.finish_run(run_id, "completed")?;
        drop(store);

        if connected {
            self.set_cloud_state(CloudConnectionState::Connected {
                org_slug: "example-shop".into(),
                plan_tier: "pro".into(),
            })?;
            let overlays = vec![
                UrlOverlayRecord {
                    url: "https://example-shop.test/".into(),
                    gsc_clicks_28d: Some(1_840),
                    gsc_impressions_28d: Some(42_500),
                    avg_position: Some(3.1),
                    cannibalizing_with: None,
                    suggested_section_links: 4,
                },
                UrlOverlayRecord {
                    url: "https://example-shop.test/guides/running-shoes-flat-feet".into(),
                    gsc_clicks_28d: Some(4_820),
                    gsc_impressions_28d: Some(96_400),
                    avg_position: Some(2.4),
                    cannibalizing_with: None,
                    suggested_section_links: 6,
                },
                UrlOverlayRecord {
                    url: "https://example-shop.test/guides/stability-shoes-2025".into(),
                    gsc_clicks_28d: Some(1_310),
                    gsc_impressions_28d: Some(34_200),
                    avg_position: Some(9.8),
                    cannibalizing_with: Some("https://example-shop.test/blog/arch-support-myths".into()),
                    suggested_section_links: 5,
                },
                UrlOverlayRecord {
                    url: "https://example-shop.test/products/trail-runner-v4".into(),
                    gsc_clicks_28d: Some(3_420),
                    gsc_impressions_28d: Some(52_900),
                    avg_position: Some(3.7),
                    cannibalizing_with: None,
                    suggested_section_links: 5,
                },
                UrlOverlayRecord {
                    url: "https://example-shop.test/products/carbon-racer-pro".into(),
                    gsc_clicks_28d: Some(2_190),
                    gsc_impressions_28d: Some(39_100),
                    avg_position: Some(4.9),
                    cannibalizing_with: None,
                    suggested_section_links: 4,
                },
                UrlOverlayRecord {
                    url: "https://example-shop.test/products/recovery-slide".into(),
                    gsc_clicks_28d: Some(1_180),
                    gsc_impressions_28d: Some(21_400),
                    avg_position: Some(6.2),
                    cannibalizing_with: None,
                    suggested_section_links: 3,
                },
                UrlOverlayRecord {
                    url: "https://example-shop.test/blog/arch-support-myths".into(),
                    gsc_clicks_28d: Some(890),
                    gsc_impressions_28d: Some(28_600),
                    avg_position: Some(8.1),
                    cannibalizing_with: Some("https://example-shop.test/guides/stability-shoes-2025".into()),
                    suggested_section_links: 4,
                },
                UrlOverlayRecord {
                    url: "https://example-shop.test/shop?sort=price&page=1".into(),
                    gsc_clicks_28d: Some(12),
                    gsc_impressions_28d: Some(420),
                    avg_position: Some(41.0),
                    cannibalizing_with: None,
                    suggested_section_links: 0,
                },
            ];
            let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
            store.upsert_overlays(run_id, &overlays)?;
        }

        Ok(run_id)
    }

    /// Seed a realistic skewed healthy catalog crawl (heavy primary template, multi-depth BFS,
    /// sitemap-only unlinked pages on SHELF, and 1 sitewide info notice) for UI verification.
    pub fn seed_healthy_skewed_demo_run(&self) -> Result<i64, AppError> {
        let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        let run_id = store.create_run("https://example-catalog.test/")?;

        let mk_link = |path: &str, anchor: &str| ExtractedLink {
            target_url: format!("https://example-catalog.test{path}"),
            anchor_text: anchor.into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        };
        let mk_page = |path: &str, depth: u32, words: u32, ms: u64, links: Vec<ExtractedLink>| {
            let url = format!("https://example-catalog.test{path}");
            let title = format!("Catalog Page {path}");
            let html = demo_catalog_html(path, &title, &links);
            let (raw_gzip, raw_sha) = crawl_engine::parser::compress_snapshot(html.as_bytes());
            CrawledPage {
                url: url.clone(),
                final_url: url.clone(),
                status_code: 200,
                content_type: Some("text/html".into()),
                redirect_chain: vec![],
                depth,
                title: Some(title),
                meta_description: Some("Healthy catalog page with clean metadata.".into()),
                canonical_url: Some(url),
                robots_meta: Some("index,follow".into()),
                h1: Some(format!("Heading {path}")),
                heading_count: 3,
                word_count: words,
                internal_links_count: links.len() as u32,
                external_links_count: 1,
                images_count: 4,
                images_missing_alt: 1,
                json_ld_types: vec!["SoftwareApplication".into()],
                links,
                issues: vec![PageIssue {
                    code: "images_missing_alt".into(),
                    severity: IssueSeverity::Info,
                    message: "1 image(s) missing alt text.".into(),
                }],
                response_time_ms: ms,
                raw_html_gzip: Some(raw_gzip),
                raw_html_sha256: Some(raw_sha),
                fetched_at_unix_ms: 1_760_000_000_000,
            }
        };

        let mut pages = Vec::new();
        // D0 home -> D1 hubs
        let mut home_links = vec![mk_link("/ai/directory", "AI directory")];
        for i in 1..=6 {
            home_links.push(mk_link(&format!("/compare/pair-{i}"), "Compare"));
        }
        for i in 1..=4 {
            home_links.push(mk_link(&format!("/topic-{i}"), "Topic"));
        }
        for i in 1..=8 {
            home_links.push(mk_link(&format!("/software/app-{i}"), "Featured app"));
        }
        pages.push(mk_page("/", 0, 920, 94, home_links));

        // /ai/* (1 page)
        pages.push(mk_page(
            "/ai/directory",
            1,
            640,
            112,
            vec![mk_link("/software/app-9", "AI app")],
        ));

        // /compare/* (12 pages: 6 at D1, 6 at D2)
        for i in 1..=6 {
            let mut l = vec![mk_link(&format!("/compare/pair-{}", i + 6), "More comparisons")];
            for j in 0..4 {
                let app_id = 9 + (i - 1) * 4 + j;
                l.push(mk_link(&format!("/software/app-{app_id}"), "Compare app"));
            }
            pages.push(mk_page(&format!("/compare/pair-{i}"), 1, 1340, 128, l));
        }
        for i in 7..=12 {
            pages.push(mk_page(
                &format!("/compare/pair-{i}"),
                1,
                1220,
                134,
                vec![mk_link("/software/app-1", "Back")],
            ));
        }

        // /:slug (14 pages: 4 at D1, 10 at D2 -> forces /:slug flat root mode >12)
        for i in 1..=4 {
            let mut l = Vec::new();
            for k in 0..3 {
                let slug_id = 5 + (i - 1) * 3 + k;
                if slug_id <= 14 {
                    l.push(mk_link(&format!("/topic-{slug_id}"), "Subtopic"));
                }
            }
            pages.push(mk_page(&format!("/topic-{i}"), 1, 780, 105, l));
        }
        for i in 5..=14 {
            pages.push(mk_page(
                &format!("/topic-{i}"),
                1,
                710,
                110,
                vec![mk_link("/software/app-2", "App")],
            ));
        }

        // /software/* (90 pages: 8 at D1, 24 at D2, 32 at D3, 18 at D4+, 8 unlinked on SHELF)
        for i in 1..=90 {
            let mut l = vec![mk_link("/", "Home")];
            if (9..=32).contains(&i) {
                let target = 33 + (i - 9);
                l.push(mk_link(&format!("/software/app-{target}"), "Related"));
                if target + 8 <= 64 {
                    l.push(mk_link(&format!("/software/app-{}", target + 8), "Related"));
                }
            } else if (33..=50).contains(&i) {
                let target = 65 + (i - 33);
                l.push(mk_link(&format!("/software/app-{target}"), "Deep tool"));
            }
            pages.push(mk_page(&format!("/software/app-{i}"), 1, 860 + (i % 7) * 40, 118 + u64::from(i % 25), l));
        }

        for page in &pages {
            store.record_page(run_id, page)?;
        }
        store.finish_run(run_id, "completed")?;
        Ok(run_id)
    }

    /// Seed a realistic local crawl snapshot for offline demos, tests, and headless UI scenes.
    pub fn seed_demo_run(&self) -> Result<i64, AppError> {
        let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        let run_id = store.create_run("https://example-shop.test/")?;

        let mut demo_pages = vec![
            demo_page("/", 200, 0, Some("Example Shop | Running Gear & Guides"), 980, 14, 2, 0, vec![], vec![]),
            demo_page("/guides/running-shoes-flat-feet", 200, 1, Some("Best Running Shoes for Flat Feet (2026)"), 2140, 11, 3, 0, vec![], vec![]),
            demo_page("/guides/stability-shoes-2025", 200, 1, Some("Stability Running Shoes Review"), 1890, 9, 1, 0, vec![], vec![
                PageIssue { code: "canonical_mismatch".into(), severity: IssueSeverity::Warning, message: "Canonical points to /guides/running-shoes-flat-feet.".into() }
            ]),
            demo_page("/products/trail-runner-v4", 200, 2, Some("Trail Runner v4 Waterproof"), 640, 8, 0, 0, vec![], vec![
                PageIssue { code: "missing_meta_description".into(), severity: IssueSeverity::Warning, message: "Page has no meta description.".into() },
                PageIssue { code: "images_missing_alt".into(), severity: IssueSeverity::Info, message: "3 image(s) missing alt text.".into() },
            ]),
            demo_page("/promo/winter-clearance", 200, 1, Some("Seasonal Running Deals"), 420, 6, 0, 2, vec![
                RedirectHop { url: "https://example-shop.test/promo/winter-clearance".into(), status_code: 301 },
                RedirectHop { url: "https://example-shop.test/deals/2025".into(), status_code: 301 },
            ], vec![
                PageIssue { code: "redirect_chain".into(), severity: IssueSeverity::Warning, message: "Redirect chain has 2 hops before final URL.".into() },
            ]),
            demo_page("/legacy/marathon-checklist", 404, 2, None, 0, 0, 0, 0, vec![], vec![
                PageIssue { code: "http_4xx".into(), severity: IssueSeverity::Critical, message: "Broken URL returned HTTP 404.".into() },
            ]),
            demo_page("/size-chart/eu-to-us", 200, 2, Some("EU to US Shoe Size Conversion Table"), 910, 7, 0, 0, vec![], vec![]),
            demo_page("/products/recovery-slide", 200, 3, Some("Post-Run Recovery Slide"), 530, 5, 0, 0, vec![], vec![
                PageIssue { code: "missing_h1".into(), severity: IssueSeverity::Warning, message: "Page has no H1 heading.".into() },
            ]),
            demo_page("/blog/arch-support-myths", 200, 2, Some("Arch Support Myths Every Runner Hears"), 1650, 10, 2, 0, vec![], vec![]),
            demo_page("/checkout/legacy-hook", 500, 3, None, 0, 0, 0, 0, vec![], vec![
                PageIssue { code: "http_5xx".into(), severity: IssueSeverity::Critical, message: "Server returned HTTP 500.".into() },
            ]),
            demo_page("/guides/wet-grip-outsoles", 200, 2, Some("Wet-Grip Outsoles Tested in Rain"), 1420, 8, 1, 0, vec![], vec![]),
            demo_page("/compare/v3-vs-v4", 200, 2, Some("Trail Runner v3 vs v4: Full Comparison"), 1760, 12, 1, 0, vec![], vec![]),
        ];

        let featured_links = vec![
            ExtractedLink {
                target_url: "https://example-shop.test/guides/running-shoes-flat-feet".into(),
                anchor_text: "Running shoes for flat feet".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://example-shop.test/promo/winter-clearance".into(),
                anchor_text: "Winter clearance deals".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://example-shop.test/legacy/marathon-checklist".into(),
                anchor_text: "Legacy marathon checklist".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://docs.runnerslab.example/wet-traction-report".into(),
                anchor_text: "RunnersLab wet traction report".into(),
                rel: "noopener".into(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
        ];
        demo_pages[0].links = featured_links.clone();
        demo_pages[3].links = featured_links;

        for page in &demo_pages {
            store.record_page(run_id, page)?;
        }
        store.upsert_link_probes(
            run_id,
            &[LinkProbeResult {
                url: "https://docs.runnerslab.example/wet-traction-report".into(),
                status_code: 200,
                initial_status_code: Some(301),
                redirect_hops: 1,
                final_url: Some(
                    "https://runnerslab.example/research/wet-traction-2026".into(),
                ),
                error_message: None,
                checked_at_unix_ms: 1_765_618_000_000,
            }],
        )?;
        store.finish_run(run_id, "completed")?;
        Ok(run_id)
    }

    /// Seed the demo crawl run plus reverse-synced AnchorGenius Cloud GSC and section-link
    /// overlays so UI clients can render a connected cloud overlay scene.
    pub fn seed_demo_connected_run(&self) -> Result<i64, AppError> {
        let run_id = self.seed_demo_run()?;
        self.set_cloud_state(CloudConnectionState::Connected {
            org_slug: "example-shop".into(),
            plan_tier: "pro".into(),
        })?;

        let demo_overlays = vec![
            UrlOverlayRecord {
                url: "https://example-shop.test/".into(),
                gsc_clicks_28d: Some(1_840),
                gsc_impressions_28d: Some(42_500),
                avg_position: Some(3.1),
                cannibalizing_with: None,
                suggested_section_links: 4,
            },
            UrlOverlayRecord {
                url: "https://example-shop.test/guides/running-shoes-flat-feet".into(),
                gsc_clicks_28d: Some(2_410),
                gsc_impressions_28d: Some(58_200),
                avg_position: Some(2.4),
                cannibalizing_with: None,
                suggested_section_links: 6,
            },
            UrlOverlayRecord {
                url: "https://example-shop.test/guides/stability-shoes-2025".into(),
                gsc_clicks_28d: Some(310),
                gsc_impressions_28d: Some(19_400),
                avg_position: Some(11.8),
                cannibalizing_with: Some(
                    "https://example-shop.test/guides/running-shoes-flat-feet".into(),
                ),
                suggested_section_links: 5,
            },
            UrlOverlayRecord {
                url: "https://example-shop.test/products/trail-runner-v4".into(),
                gsc_clicks_28d: Some(920),
                gsc_impressions_28d: Some(18_900),
                avg_position: Some(4.7),
                cannibalizing_with: None,
                suggested_section_links: 3,
            },
            UrlOverlayRecord {
                url: "https://example-shop.test/size-chart/eu-to-us".into(),
                gsc_clicks_28d: Some(670),
                gsc_impressions_28d: Some(24_100),
                avg_position: Some(5.2),
                cannibalizing_with: None,
                suggested_section_links: 2,
            },
            UrlOverlayRecord {
                url: "https://example-shop.test/blog/arch-support-myths".into(),
                gsc_clicks_28d: Some(485),
                gsc_impressions_28d: Some(15_600),
                avg_position: Some(7.9),
                cannibalizing_with: None,
                suggested_section_links: 4,
            },
            UrlOverlayRecord {
                url: "https://example-shop.test/guides/wet-grip-outsoles".into(),
                gsc_clicks_28d: Some(290),
                gsc_impressions_28d: Some(9_300),
                avg_position: Some(8.4),
                cannibalizing_with: None,
                suggested_section_links: 3,
            },
            UrlOverlayRecord {
                url: "https://example-shop.test/compare/v3-vs-v4".into(),
                gsc_clicks_28d: Some(540),
                gsc_impressions_28d: Some(12_800),
                avg_position: Some(4.1),
                cannibalizing_with: None,
                suggested_section_links: 2,
            },
        ];

        let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        store.upsert_overlays(run_id, &demo_overlays)?;
        Ok(run_id)
    }

    /// Seed two realistic demo runs for local crawl-to-crawl diff previews and tests.
    ///
    /// Run 1 is the baseline snapshot. Run 2 introduces 1 added URL, 1 removed URL,
    /// 1 HTTP status regression (200 -> 404), and 1 title update.
    pub fn seed_demo_diff_runs(&self) -> Result<(i64, i64), AppError> {
        let base_run_id = self.seed_demo_run()?;

        let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;
        let compare_run_id = store.create_run("https://example-shop.test/")?;

        let compare_pages = vec![
            demo_page("/", 200, 0, Some("Example Shop | Running Gear & Guides"), 980, 14, 2, 0, vec![], vec![]),
            // 1 title update:
            demo_page(
                "/guides/running-shoes-flat-feet",
                200,
                1,
                Some("Best Running Shoes for Flat Feet: 2026 Lab Tested"),
                2240,
                12,
                3,
                0,
                vec![],
                vec![],
            ),
            // 1 status regression (200 -> 404, title unchanged so title_changes stays at 1):
            demo_page(
                "/guides/stability-shoes-2025",
                404,
                1,
                Some("Stability Running Shoes Review"),
                0,
                0,
                0,
                0,
                vec![],
                vec![PageIssue {
                    code: "http_4xx".into(),
                    severity: IssueSeverity::Critical,
                    message: "Broken URL returned HTTP 404.".into(),
                }],
            ),
            demo_page("/products/trail-runner-v4", 200, 2, Some("Trail Runner v4 Waterproof"), 640, 8, 0, 0, vec![], vec![
                PageIssue { code: "missing_meta_description".into(), severity: IssueSeverity::Warning, message: "Page has no meta description.".into() },
                PageIssue { code: "images_missing_alt".into(), severity: IssueSeverity::Info, message: "3 image(s) missing alt text.".into() },
            ]),
            // 1 removed URL: /promo/winter-clearance omitted from run 2.
            demo_page("/legacy/marathon-checklist", 404, 2, None, 0, 0, 0, 0, vec![], vec![
                PageIssue { code: "http_4xx".into(), severity: IssueSeverity::Critical, message: "Broken URL returned HTTP 404.".into() },
            ]),
            demo_page("/size-chart/eu-to-us", 200, 2, Some("EU to US Shoe Size Conversion Table"), 910, 7, 0, 0, vec![], vec![]),
            demo_page("/products/recovery-slide", 200, 3, Some("Post-Run Recovery Slide"), 530, 5, 0, 0, vec![], vec![
                PageIssue { code: "missing_h1".into(), severity: IssueSeverity::Warning, message: "Page has no H1 heading.".into() },
            ]),
            demo_page("/blog/arch-support-myths", 200, 2, Some("Arch Support Myths Every Runner Hears"), 1650, 10, 2, 0, vec![], vec![]),
            demo_page("/checkout/legacy-hook", 500, 3, None, 0, 0, 0, 0, vec![], vec![
                PageIssue { code: "http_5xx".into(), severity: IssueSeverity::Critical, message: "Server returned HTTP 500.".into() },
            ]),
            demo_page("/guides/wet-grip-outsoles", 200, 2, Some("Wet-Grip Outsoles Tested in Rain"), 1420, 8, 1, 0, vec![], vec![]),
            demo_page("/compare/v3-vs-v4", 200, 2, Some("Trail Runner v3 vs v4: Full Comparison"), 1760, 12, 1, 0, vec![], vec![]),
            // 1 added URL:
            demo_page(
                "/guides/carbon-plate-trainers-2026",
                200,
                1,
                Some("Best Carbon Plate Running Shoes (2026)"),
                2280,
                13,
                2,
                0,
                vec![],
                vec![],
            ),
        ];

        for page in &compare_pages {
            store.record_page(compare_run_id, page)?;
        }
        store.finish_run(compare_run_id, "completed")?;
        Ok((base_run_id, compare_run_id))
    }

    /// Seed 5 realistic historical crawls of `example-shop.test` across 5 days so every URL has
    /// a rich longitudinal evolution timeline (Run #1 -> #5: TTFB, words, depth, issues, HTML hash).
    pub fn seed_multi_run_history_demo(&self) -> Result<i64, AppError> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(1_765_618_000_000);
        let day_ms = 86_400_000i64;
        struct HistoryRunSpec {
            age_ms: i64,
            depth: u32,
            ttfb: u64,
            words: u32,
            title: &'static str,
            has_h1: bool,
            has_meta: bool,
            has_canon_bug: bool,
            inlink_count: usize,
        }
        let run_specs = [
            HistoryRunSpec {
                age_ms: 5 * day_ms,
                depth: 3,
                ttfb: 740,
                words: 260,
                title: "Trail Runner v4",
                has_h1: false,
                has_meta: false,
                has_canon_bug: true,
                inlink_count: 1,
            },
            HistoryRunSpec {
                age_ms: 4 * day_ms,
                depth: 3,
                ttfb: 520,
                words: 480,
                title: "Trail Runner v4 Waterproof",
                has_h1: false,
                has_meta: true,
                has_canon_bug: true,
                inlink_count: 2,
            },
            HistoryRunSpec {
                age_ms: 2 * day_ms,
                depth: 3,
                ttfb: 310,
                words: 610,
                title: "Trail Runner v4 Waterproof",
                has_h1: true,
                has_meta: true,
                has_canon_bug: false,
                inlink_count: 3,
            },
            HistoryRunSpec {
                age_ms: day_ms,
                depth: 2,
                ttfb: 195,
                words: 690,
                title: "Trail Runner v4 Waterproof Shoe",
                has_h1: true,
                has_meta: true,
                has_canon_bug: false,
                inlink_count: 5,
            },
            HistoryRunSpec {
                age_ms: 12 * 60_000,
                depth: 2,
                ttfb: 148,
                words: 780,
                title: "Trail Runner v4 Waterproof Shoe",
                has_h1: true,
                has_meta: true,
                has_canon_bug: false,
                inlink_count: 7,
            },
        ];

        let mut latest_run_id = 0;
        let mut store = self.inner.store.lock().map_err(|_| AppError::LockPoisoned)?;

        for (idx, spec) in run_specs.into_iter().enumerate() {
            let HistoryRunSpec {
                age_ms,
                depth,
                ttfb,
                words,
                title,
                has_h1,
                has_meta,
                has_canon_bug,
                inlink_count,
            } = spec;
            let run_id = store.create_run("https://example-shop.test/")?;
            let ts = now_ms - age_ms;
            let mut target_issues = Vec::new();
            if has_canon_bug {
                target_issues.push(PageIssue {
                    code: "canonical_mismatch".into(),
                    severity: IssueSeverity::Critical,
                    message: "Canonical points to staging.example-shop.test".into(),
                });
            }
            if !has_h1 {
                target_issues.push(PageIssue {
                    code: "missing_h1".into(),
                    severity: IssueSeverity::Warning,
                    message: "Page has no H1 heading.".into(),
                });
            }
            if !has_meta {
                target_issues.push(PageIssue {
                    code: "missing_meta_description".into(),
                    severity: IssueSeverity::Warning,
                    message: "Missing meta description.".into(),
                });
            }
            if words < 300 {
                target_issues.push(PageIssue {
                    code: "thin_content".into(),
                    severity: IssueSeverity::Warning,
                    message: format!("Thin content ({words} words)."),
                });
            }

            let mut target_page = demo_page(
                "/products/trail-runner-v4",
                200,
                depth,
                Some(title),
                words,
                8,
                1,
                0,
                Vec::new(),
                target_issues,
            );
            let hist_html = trail_runner_history_html(idx, title);
            let (hist_gzip, hist_sha) =
                crawl_engine::parser::compress_snapshot(hist_html.as_bytes());
            target_page.response_time_ms = ttfb;
            target_page.raw_html_gzip = Some(hist_gzip);
            target_page.raw_html_sha256 = Some(hist_sha);
            target_page.canonical_url = Some(if has_canon_bug {
                "https://staging.example-shop.test/products/trail-runner-v4".into()
            } else {
                "https://example-shop.test/products/trail-runner-v4".into()
            });
            target_page.fetched_at_unix_ms = ts;
            target_page.links = vec![
                ExtractedLink {
                    target_url: "https://example-shop.test/guides/trail-guide-1".into(),
                    anchor_text: "Wet trail testing guide".into(),
                    rel: String::new(),
                    is_internal: true,
                    in_boilerplate_landmark: false,
                },
                ExtractedLink {
                    target_url: "https://example-shop.test/promo/winter-clearance".into(),
                    anchor_text: "Seasonal running deals".into(),
                    rel: String::new(),
                    is_internal: true,
                    in_boilerplate_landmark: false,
                },
                ExtractedLink {
                    target_url: "https://example-shop.test/blog/old-broken-promo".into(),
                    anchor_text: "Archive promo notes".into(),
                    rel: String::new(),
                    is_internal: true,
                    in_boilerplate_landmark: false,
                },
                ExtractedLink {
                    target_url: "https://docs.runnerslab.example/wet-traction-report".into(),
                    anchor_text: "RunnersLab wet traction report".into(),
                    rel: "noopener".into(),
                    is_internal: false,
                    in_boilerplate_landmark: false,
                },
            ];

            let mut home = demo_page(
                "/",
                200,
                0,
                Some("Example Shop Running Gear"),
                820,
                12,
                1,
                0,
                Vec::new(),
                Vec::new(),
            );
            home.response_time_ms = 90 + (4 - idx as u64) * 15;
            home.links.push(ExtractedLink {
                target_url: "https://example-shop.test/guides/trail-guide-1".into(),
                anchor_text: "Running Shoes Guide".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            });
            if depth <= 2 {
                home.links.push(ExtractedLink {
                    target_url: "https://example-shop.test/products/trail-runner-v4".into(),
                    anchor_text: "Featured Trail Runner v4".into(),
                    rel: String::new(),
                    is_internal: true,
                    in_boilerplate_landmark: false,
                });
            }

            let mut pages = vec![home, target_page];
            for k in 0..inlink_count {
                let mut g = demo_page(
                    &format!("/guides/trail-guide-{}", k + 1),
                    200,
                    1,
                    Some(&format!("Trail Guide #{}", k + 1)),
                    1_250,
                    10,
                    2,
                    0,
                    Vec::new(),
                    Vec::new(),
                );
                g.response_time_ms = 115 + k as u64 * 10;
                g.links.push(ExtractedLink {
                    target_url: "https://example-shop.test/products/trail-runner-v4".into(),
                    anchor_text: format!("Trail Runner v4 review #{}", k + 1),
                    rel: String::new(),
                    is_internal: true,
                    in_boilerplate_landmark: false,
                });
                pages.push(g);
            }
            if idx < 3 {
                pages.push(demo_page(
                    "/blog/old-broken-promo",
                    404,
                    2,
                    None,
                    0,
                    0,
                    0,
                    0,
                    Vec::new(),
                    vec![PageIssue {
                        code: "http_4xx".into(),
                        severity: IssueSeverity::Critical,
                        message: "HTTP 404 Not Found".into(),
                    }],
                ));
            }

            for p in &pages {
                store.record_page(run_id, p)?;
            }
            store.upsert_link_probes(
                run_id,
                &[
                    LinkProbeResult {
                        url: "https://example-shop.test/promo/winter-clearance".into(),
                        status_code: 200,
                        initial_status_code: Some(301),
                        redirect_hops: 2,
                        final_url: Some("https://example-shop.test/deals".into()),
                        error_message: None,
                        checked_at_unix_ms: ts,
                    },
                    LinkProbeResult {
                        url: "https://docs.runnerslab.example/wet-traction-report".into(),
                        status_code: 200,
                        initial_status_code: Some(301),
                        redirect_hops: 1,
                        final_url: Some(
                            "https://runnerslab.example/research/wet-traction-2026".into(),
                        ),
                        error_message: None,
                        checked_at_unix_ms: ts,
                    },
                ],
            )?;
            store.finish_run(run_id, "completed")?;
            store.set_run_timestamps(run_id, ts, Some(ts + 18_000))?;
            latest_run_id = run_id;
        }

        Ok(latest_run_id)
    }
}

fn overlay_from_cloud(ov: UrlCloudOverlay) -> UrlOverlayRecord {
    UrlOverlayRecord {
        url: ov.url,
        gsc_clicks_28d: ov.gsc_clicks_28d,
        gsc_impressions_28d: ov.gsc_impressions_28d,
        avg_position: ov.avg_position,
        cannibalizing_with: ov.cannibalizing_with,
        suggested_section_links: ov.suggested_section_links,
    }
}

/// Raw HTML of one page in upload form. Both fields are empty when the page has no HTML or when it
/// belongs to a host outside the crawl.
struct UploadHtml {
    gzip_base64: Option<String>,
    sha256: Option<String>,
}

fn in_scope_html(
    scope: &UploadScope,
    final_url: &str,
    gzip: Option<&[u8]>,
    sha256: Option<String>,
) -> UploadHtml {
    if !scope.contains(final_url) {
        return UploadHtml {
            gzip_base64: None,
            sha256: None,
        };
    }
    UploadHtml {
        gzip_base64: gzip.map(encode_gzip_base64),
        sha256,
    }
}

fn raw_upload_from_page(page: CrawledPage, scope: &UploadScope) -> RawPageUpload {
    let html = in_scope_html(
        scope,
        &page.final_url,
        page.raw_html_gzip.as_deref(),
        page.raw_html_sha256,
    );
    RawPageUpload {
        url: page.url,
        final_url: page.final_url,
        http_status: Some(page.status_code),
        content_type: page.content_type,
        fetched_at_unix_ms: page.fetched_at_unix_ms,
        raw_html_gzip_base64: html.gzip_base64,
        raw_html_sha256: html.sha256,
    }
}

#[allow(clippy::too_many_arguments)]
fn demo_page(
    path: &str,
    status_code: u16,
    depth: u32,
    title: Option<&str>,
    word_count: u32,
    internal_links_count: u32,
    external_links_count: u32,
    _hops: usize,
    redirect_chain: Vec<RedirectHop>,
    issues: Vec<PageIssue>,
) -> CrawledPage {
    let url = format!("https://example-shop.test{path}");
    let final_url = if redirect_chain.is_empty() {
        url.clone()
    } else {
        "https://example-shop.test/deals".into()
    };
    let has_h1 = !issues.iter().any(|i| i.code == "missing_h1") && status_code < 400;
    let html = demo_shop_html(path, status_code, title, has_h1);
    let (raw_gzip, raw_sha) = crawl_engine::parser::compress_snapshot(html.as_bytes());
    CrawledPage {
        url,
        final_url: final_url.clone(),
        status_code,
        content_type: Some("text/html; charset=utf-8".into()),
        redirect_chain,
        depth,
        title: title.map(ToOwned::to_owned),
        meta_description: if issues.iter().any(|i| i.code == "missing_meta_description") {
            None
        } else {
            Some("Sample page description for AnchorGenius Crawl preview.".into())
        },
        canonical_url: Some(final_url),
        robots_meta: None,
        h1: if has_h1 {
            title.map(ToOwned::to_owned)
        } else {
            None
        },
        heading_count: if word_count > 0 { 6 } else { 0 },
        word_count,
        internal_links_count,
        external_links_count,
        images_count: if word_count > 0 { 4 } else { 0 },
        images_missing_alt: if issues.iter().any(|i| i.code == "images_missing_alt") { 3 } else { 0 },
        json_ld_types: if path.starts_with("/products/") {
            vec!["Product".into()]
        } else if path.starts_with("/guides/") {
            vec!["Article".into()]
        } else {
            Vec::new()
        },
        links: vec![ExtractedLink {
            target_url: "https://example-shop.test/guides/running-shoes-flat-feet".into(),
            anchor_text: "running shoes for flat feet".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        }],
        issues,
        response_time_ms: 65 + u64::from(depth) * 28,
        raw_html_gzip: Some(raw_gzip),
        raw_html_sha256: Some(raw_sha),
        fetched_at_unix_ms: 1_765_618_000_000,
    }
}

fn demo_shop_nav() -> &'static str {
    "<nav aria-label=\"Primary\">\
        <a href=\"https://example-shop.test/\">Home</a>\
        <a href=\"https://example-shop.test/guides/running-shoes-flat-feet\">Guides</a>\
        <a href=\"https://example-shop.test/products/trail-runner-v4\">Trail Gear</a>\
        <a href=\"https://example-shop.test/pricing\">Club Pricing</a>\
        <a href=\"https://example-shop.test/blog/arch-support-myths\">Blog</a>\
    </nav>"
}

fn demo_shop_footer() -> &'static str {
    "<footer>\
        <h3>Subscribe to Newsletter</h3>\
        <p>Weekly trail testing notes, seasonal clearance notices, and gear care reminders.</p>\
        <a href=\"https://example-shop.test/pricing\">Club Pricing</a>\
        <a href=\"https://example-shop.test/size-chart/eu-to-us\">Size Chart</a>\
        <a href=\"https://example-shop.test/guides/wet-grip-outsoles\">Outsole Guide</a>\
        <p>Copyright Example Shop Running Gear.</p>\
    </footer>"
}

fn escape_json_str(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"")
}

fn demo_shop_head_meta(path: &str, title: &str, og_type: &str, json_ld: &str) -> String {
    let url = format!("https://example-shop.test{path}");
    let json_ld_block = if json_ld.is_empty() {
        String::new()
    } else {
        format!("<script type=\"application/ld+json\">{json_ld}</script>")
    };
    format!(
        "<title>{title}</title>\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <link rel=\"canonical\" href=\"{url}\">\
         <link rel=\"alternate\" hreflang=\"en-US\" href=\"{url}\">\
         <link rel=\"alternate\" hreflang=\"de-DE\" href=\"https://example-shop.test/de{path}\">\
         <link rel=\"alternate\" hreflang=\"x-default\" href=\"{url}\">\
         <link rel=\"alternate\" type=\"application/rss+xml\" title=\"Example Shop Feed\" href=\"https://example-shop.test/rss.xml\">\
         <meta property=\"og:title\" content=\"{title}\">\
         <meta property=\"og:description\" content=\"Lab-tested running gear, sizing notes, and trail durability reviews.\">\
         <meta property=\"og:image\" content=\"https://example-shop.test/og/card.png\">\
         <meta property=\"og:url\" content=\"{url}\">\
         <meta property=\"og:type\" content=\"{og_type}\">\
         <meta name=\"twitter:card\" content=\"summary_large_image\">\
         {json_ld_block}"
    )
}

fn demo_shop_html(path: &str, status_code: u16, title: Option<&str>, has_h1: bool) -> String {
    let page_title = title.unwrap_or("Example Shop Page");
    let json_title = escape_json_str(page_title);
    let url = format!("https://example-shop.test{path}");
    let nav = demo_shop_nav();
    let footer = demo_shop_footer();
    if status_code >= 400 {
        return format!(
            "<!doctype html><html lang=\"en\"><head><title>HTTP {status_code} | Example Shop</title></head>\
             <body>{nav}<main><h1>Error {status_code}</h1><p>This page at {path} is unavailable. Visit our \
             <a href=\"https://example-shop.test/guides/running-shoes-flat-feet\">running shoe guides</a> instead.</p>\
             </main>{footer}</body></html>"
        );
    }

    let h1_tag = if has_h1 {
        format!("<h1>{page_title}</h1>")
    } else {
        String::new()
    };

    if path.starts_with("/products/") {
        let include_sizing = path != "/products/recovery-slide";
        let include_warranty = path != "/products/merino-ankle-sock";
        let product_ld = if path == "/products/recovery-slide" {
            // Intentionally omit offers on one product so template schema blueprints report an outlier.
            format!(
                "{{\"@context\":\"https://schema.org\",\"@graph\":[\
                  {{\"@type\":\"Product\",\"name\":\"{json_title}\",\"url\":\"{url}\",\"image\":\"https://example-shop.test/img/recovery-slide.jpg\"}},\
                  {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                    {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Home\",\"item\":\"https://example-shop.test/\"}},\
                    {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"Products\",\"item\":\"https://example-shop.test/products\"}},\
                    {{\"@type\":\"ListItem\",\"position\":3,\"name\":\"{json_title}\",\"item\":\"{url}\"}}\
                  ]}}\
                ]}}"
            )
        } else {
            format!(
                "{{\"@context\":\"https://schema.org\",\"@graph\":[\
                  {{\"@type\":\"Product\",\"name\":\"{json_title}\",\"url\":\"{url}\",\
                    \"image\":\"https://example-shop.test/img/product.jpg\",\
                    \"description\":\"Lab-tested running gear built for high-mileage terrain.\",\
                    \"brand\":{{\"@type\":\"Brand\",\"name\":\"Example Shop\"}},\
                    \"offers\":{{\"@type\":\"Offer\",\"price\":\"149.00\",\"priceCurrency\":\"USD\",\"availability\":\"https://schema.org/InStock\"}}}},\
                  {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                    {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Home\",\"item\":\"https://example-shop.test/\"}},\
                    {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"Products\",\"item\":\"https://example-shop.test/products\"}},\
                    {{\"@type\":\"ListItem\",\"position\":3,\"name\":\"{json_title}\",\"item\":\"{url}\"}}\
                  ]}}\
                ]}}"
            )
        };
        let head = demo_shop_head_meta(path, page_title, "product", &product_ld);
        let sizing_section = if include_sizing {
            "<h2>Sizing &amp; Outsole Fit</h2>\
             <p>Measured true to size across standard D and E lasts with consistent heel lockdown on steep climbs. \
             Pair with our <a href=\"https://example-shop.test/size-chart/eu-to-us\">EU to US shoe size chart</a> \
             before ordering for long alpine loops.</p>\
             <table><thead><tr><th>Spec</th><th>Measured</th></tr></thead>\
             <tbody><tr><td>Heel Drop</td><td>6mm</td></tr><tr><td>Lug Depth</td><td>4.5mm</td></tr>\
             <tr><td>Weight (US 9)</td><td>292g</td></tr></tbody></table>\
             <h3>Wide Foot Fit Notes</h3>\
             <p>Runners with wider forefeet should pick the Wide last to avoid toe rub during long descents.</p>"
        } else {
            ""
        };
        let warranty_section = if include_warranty {
            "<h2>Care &amp; Warranty</h2>\
             <p>Rinse mud with cool water after wet runs and air dry away from direct radiators. Covered by a \
             two-year seam and sole delamination warranty through club support.</p>"
        } else {
            ""
        };
        return format!(
            "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}<main>\
             {h1_tag}\
             <h2>Overview</h2>\
             <p>{page_title} is engineered for high-mileage runners who need dependable traction and breathable \
             protection across rocky and wet routes. Tested over 400km of mixed terrain by our gear lab.</p>\
             <h2>Key Features</h2>\
             <p>Every component balances durability with low weight so your stride stays responsive late in the race.</p>\
             <ul>\
               <li>Bonded waterproof upper with gusseted tongue to keep grit out</li>\
               <li>Dual-density midsole foam tuned for rock protection and energy return</li>\
               <li>High-carbon rubber lugs with wet-stone grip channels</li>\
             </ul>\
             <p>Compare wet-rock traction in our \
             <a href=\"https://example-shop.test/guides/wet-grip-outsoles\">wet-grip outsole review</a>.</p>\
             {sizing_section}\
             {warranty_section}\
             </main>{footer}</body></html>"
        );
    }

    if path.starts_with("/shop?") {
        return format!(
            "<!doctype html><html lang=\"en\"><head><title>{page_title}</title></head><body>{nav}\
             <aside><p>Filter by color navy black slate green red blue white gray orange yellow. \
             Filter by size 38 39 40 41 42 43 44 45 46. Sort by price low high rating newest popular \
             in stock sale clearance brand waterproof stability road trail track.</p></aside>\
             <main>{h1_tag}<h2>Filtered Catalog View</h2>\
             <p>Showing sorted running gear items for {path}. Browse the \
             <a href=\"https://example-shop.test/products/trail-runner-v4\">Trail Runner v4</a>.</p>\
             </main>{footer}</body></html>"
        );
    }

    let page_ld = if path.starts_with("/guides/") || path.starts_with("/blog/") {
        let section_name = if path.starts_with("/guides/") {
            "Guides"
        } else {
            "Blog"
        };
        let section_url = if path.starts_with("/guides/") {
            "https://example-shop.test/guides"
        } else {
            "https://example-shop.test/blog"
        };
        format!(
            "{{\"@context\":\"https://schema.org\",\"@graph\":[\
              {{\"@type\":\"Article\",\"headline\":\"{json_title}\",\"url\":\"{url}\",\
                \"author\":{{\"@type\":\"Person\",\"name\":\"Maya Lin\"}},\
                \"datePublished\":\"2026-03-14\",\"image\":\"https://example-shop.test/og/guide.png\"}},\
              {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Home\",\"item\":\"https://example-shop.test/\"}},\
                {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"{section_name}\",\"item\":\"{section_url}\"}},\
                {{\"@type\":\"ListItem\",\"position\":3,\"name\":\"{json_title}\",\"item\":\"{url}\"}}\
              ]}}\
            ]}}"
        )
    } else if path == "/pricing" {
        format!(
            "{{\"@context\":\"https://schema.org\",\"@graph\":[\
              {{\"@type\":\"SoftwareApplication\",\"name\":\"{json_title}\",\"url\":\"{url}\",\
                \"applicationCategory\":\"SportsApplication\",\"operatingSystem\":\"Web, iOS, Android\",\
                \"offers\":{{\"@type\":\"Offer\",\"price\":\"19.00\",\"priceCurrency\":\"USD\"}}}},\
              {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Home\",\"item\":\"https://example-shop.test/\"}},\
                {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"{json_title}\",\"item\":\"{url}\"}}\
              ]}}\
            ]}}"
        )
    } else {
        "{\"@context\":\"https://schema.org\",\"@graph\":[\
          {\"@type\":\"Organization\",\"name\":\"Example Shop\",\"url\":\"https://example-shop.test/\",\"logo\":\"https://example-shop.test/logo.png\"},\
          {\"@type\":\"WebSite\",\"name\":\"Example Shop\",\"url\":\"https://example-shop.test/\"}\
        ]}".to_owned()
    };
    let og_type = if path.starts_with("/guides/") || path.starts_with("/blog/") {
        "article"
    } else {
        "website"
    };
    let head = demo_shop_head_meta(path, page_title, og_type, &page_ld);

    format!(
        "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}<main>\
         {h1_tag}\
         <h2>Overview</h2>\
         <p>{page_title} brings together field-tested measurements, biomechanics notes, and practical gear advice \
         for everyday runners. Read our \
         <a href=\"https://example-shop.test/guides/running-shoes-flat-feet\">flat feet shoe guide</a> \
         and <a href=\"https://example-shop.test/products/trail-runner-v4\">Trail Runner v4 specs</a>.</p>\
         <h2>Testing Methodology</h2>\
         <p>Each model logs at least 120km across wet tarmac, packed gravel, and steep technical singletrack before scoring.</p>\
         <ul>\
           <li>Wet-surface slip angle testing on slick granite slabs</li>\
           <li>Midsole rebound checks at 0km, 100km, and 300km</li>\
           <li>Upper drainage and drying time measured after creek crossings</li>\
         </ul>\
         <h2>Key Takeaways</h2>\
         <table><thead><tr><th>Metric</th><th>Benchmark</th></tr></thead>\
         <tbody><tr><td>Target Drop</td><td>4mm to 8mm</td></tr><tr><td>Drainage</td><td>Under 18 min</td></tr></tbody></table>\
         <p>Use these benchmarks to match cushion stack and lug depth to your weekly terrain mix.</p>\
         </main>{footer}</body></html>"
    )
}

fn trail_runner_history_html(run_idx: usize, title: &str) -> String {
    let nav = demo_shop_nav();
    let json_title = escape_json_str(title);
    let page_url = "https://example-shop.test/products/trail-runner-v4";
    let heavy_footer = "<footer>\
        <h3>Newsletter &amp; Store Directory</h3>\
        <p>Sign up for weekly running sales, promo codes, store events, gift cards, student discounts, \
        military discounts, corporate bulk orders, international shipping terms, customs policy, return labels, \
        warranty claims, privacy policy, cookie preferences, accessibility statement, careers, press kit, \
        affiliate program, investor relations, wholesale inquiries, club sponsorships, race calendar, \
        size exchange instructions, gift wrap options, order tracking, and seasonal clearance notices.</p>\
        <p>Shop by category: road shoes, trail shoes, track spikes, recovery slides, compression socks, \
        hydration vests, GPS watches, headlamps, windbreakers, thermal tights, running belts, nutrition gels, \
        electrolyte tabs, insoles, gaiters, trekking poles, duffel bags, foam rollers, massage balls.</p>\
        <a href=\"https://example-shop.test/pricing\">Club Pricing</a>\
        <a href=\"https://example-shop.test/size-chart/eu-to-us\">Size Chart</a>\
    </footer>";
    let clean_footer = demo_shop_footer();

    let overview_v1 = "<h2>Overview</h2>\
        <p>Trail Runner v4 is a lightweight waterproof trail running shoe built for damp singletrack.</p>";

    let membrane_v2 = "<h2>Waterproof Membrane Specs</h2>\
        <p>The bonded three-layer liner blocks standing water while venting warm vapor during climbs.</p>\
        <ul>\
          <li>Hydrostatic head rating: 20,000mm waterproof column</li>\
          <li>Gusseted tongue height: 42mm splash barrier</li>\
          <li>Seam-sealed forefoot flex zone for dry creek crossings</li>\
        </ul>";

    let membrane_v4 = "<h2>Waterproof Membrane Specs</h2>\
        <p>The bonded three-layer liner blocks standing water while venting warm vapor during steep climbs. \
        In 40km of cold creek crossings and muddy switchbacks, socks stayed dry without heat buildup above 14C. \
        Compare lab drainage results in our \
        <a href=\"https://example-shop.test/guides/trail-guide-1\">wet trail testing guide</a>.</p>\
        <ul>\
          <li>Hydrostatic head rating: 20,000mm waterproof column</li>\
          <li>Gusseted tongue height: 42mm splash barrier</li>\
          <li>Seam-sealed forefoot flex zone tested across 10,000 bend cycles</li>\
          <li>Recycled ripstop collar resists scree abrasion</li>\
        </ul>";

    let sizing_v3 = "<h2>Sizing &amp; Outsole Fit</h2>\
        <p>True-to-size midfoot lockdown with a 6mm heel-to-toe drop and 4.5mm Vibram lugs for confident footing.</p>\
        <table><thead><tr><th>Spec</th><th>Value</th></tr></thead>\
        <tbody><tr><td>Drop</td><td>6mm</td></tr><tr><td>Weight (US 9)</td><td>292g</td></tr>\
        <tr><td>Lug Depth</td><td>4.5mm</td></tr></tbody></table>";

    let sizing_v5 = "<h2>Sizing &amp; Outsole Fit</h2>\
        <p>True-to-size midfoot lockdown with a 6mm heel-to-toe drop, 31mm heel stack, and 4.5mm Vibram Megagrip lugs. \
        After 350km of wet granite and shale, outsole tread retained 85 percent of original lug height.</p>\
        <table><thead><tr><th>Spec</th><th>Measured</th></tr></thead>\
        <tbody><tr><td>Drop</td><td>6mm (31mm / 25mm)</td></tr><tr><td>Weight (US 9)</td><td>292g</td></tr>\
        <tr><td>Lug Depth</td><td>4.5mm Vibram Megagrip</td></tr><tr><td>Durability</td><td>550km+</td></tr></tbody></table>";

    let wide_fit_h3 = "<h3>Wide Foot Fit Notes</h3>\
        <p>Runners with EE forefoot width should select the Wide last to prevent pinky-toe rub on steep switchbacks.</p>";

    let wet_compare_v5 = "<h2>How Does It Compare on Wet Trails?</h2>\
        <p>On slick limestone and wet roots, Trail Runner v4 stops 18 percent shorter than standard road-to-trail hybrids. \
        See full head-to-head field charts in our \
        <a href=\"https://example-shop.test/guides/trail-guide-1\">wet trail guide</a> and \
        <a href=\"https://example-shop.test/guides/trail-guide-2\">alpine grip comparison</a>.</p>\
        <table><thead><tr><th>Model</th><th>Wet Grip</th><th>Waterproof</th></tr></thead>\
        <tbody><tr><td>Trail Runner v4</td><td>9.4 / 10</td><td>Yes</td></tr>\
        <tr><td>Trail Runner v3</td><td>8.6 / 10</td><td>Yes</td></tr></tbody></table>";

    // Structured data & social metadata evolve realistically across Runs #1..#5:
    // Run #1: incomplete Product (missing offers) + missing og:image and twitter:card.
    // Run #2: adds Offer (fixes Product rich result) + adds og:image, og:url, twitter:card.
    // Run #3: adds BreadcrumbList + canonical + hreflang (en-US, de-DE, x-default).
    // Run #4: adds AggregateRating + brand + sku.
    // Run #5: full graph + RSS discovery feed.
    let head = match run_idx {
        0 => format!(
            "<title>{title}</title>\
             <meta property=\"og:title\" content=\"{title}\">\
             <meta property=\"og:description\" content=\"Waterproof trail running shoe for wet singletrack.\">\
             <script type=\"application/ld+json\">\
             {{\"@context\":\"https://schema.org\",\"@type\":\"Product\",\"name\":\"{json_title}\",\"url\":\"{page_url}\"}}\
             </script>"
        ),
        1 => format!(
            "<title>{title}</title>\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <meta property=\"og:title\" content=\"{title}\">\
             <meta property=\"og:description\" content=\"Waterproof trail running shoe built for damp singletrack.\">\
             <meta property=\"og:image\" content=\"https://example-shop.test/og/trail-runner-v4.png\">\
             <meta property=\"og:url\" content=\"{page_url}\">\
             <meta property=\"og:type\" content=\"product\">\
             <meta name=\"twitter:card\" content=\"summary_large_image\">\
             <script type=\"application/ld+json\">\
             {{\"@context\":\"https://schema.org\",\"@type\":\"Product\",\"name\":\"{json_title}\",\"url\":\"{page_url}\",\
               \"image\":\"https://example-shop.test/img/trail-runner-v4.jpg\",\
               \"offers\":{{\"@type\":\"Offer\",\"price\":\"165.00\",\"priceCurrency\":\"USD\",\"availability\":\"https://schema.org/InStock\"}}}}\
             </script>"
        ),
        2 => format!(
            "<title>{title}</title>\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <link rel=\"canonical\" href=\"{page_url}\">\
             <link rel=\"alternate\" hreflang=\"en-US\" href=\"{page_url}\">\
             <link rel=\"alternate\" hreflang=\"de-DE\" href=\"https://example-shop.test/de/products/trail-runner-v4\">\
             <link rel=\"alternate\" hreflang=\"x-default\" href=\"{page_url}\">\
             <meta property=\"og:title\" content=\"{title}\">\
             <meta property=\"og:description\" content=\"Waterproof trail running shoe with 4.5mm Vibram lugs.\">\
             <meta property=\"og:image\" content=\"https://example-shop.test/og/trail-runner-v4.png\">\
             <meta property=\"og:url\" content=\"{page_url}\">\
             <meta property=\"og:type\" content=\"product\">\
             <meta name=\"twitter:card\" content=\"summary_large_image\">\
             <script type=\"application/ld+json\">\
             {{\"@context\":\"https://schema.org\",\"@graph\":[\
               {{\"@type\":\"Product\",\"name\":\"{json_title}\",\"url\":\"{page_url}\",\
                 \"image\":\"https://example-shop.test/img/trail-runner-v4.jpg\",\
                 \"offers\":{{\"@type\":\"Offer\",\"price\":\"165.00\",\"priceCurrency\":\"USD\",\"availability\":\"https://schema.org/InStock\"}}}},\
               {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                 {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Home\",\"item\":\"https://example-shop.test/\"}},\
                 {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"Products\",\"item\":\"https://example-shop.test/products\"}},\
                 {{\"@type\":\"ListItem\",\"position\":3,\"name\":\"{json_title}\",\"item\":\"{page_url}\"}}\
               ]}}\
             ]}}\
             </script>"
        ),
        3 => format!(
            "<title>{title}</title>\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <link rel=\"canonical\" href=\"{page_url}\">\
             <link rel=\"alternate\" hreflang=\"en-US\" href=\"{page_url}\">\
             <link rel=\"alternate\" hreflang=\"de-DE\" href=\"https://example-shop.test/de/products/trail-runner-v4\">\
             <link rel=\"alternate\" hreflang=\"x-default\" href=\"{page_url}\">\
             <meta property=\"og:title\" content=\"{title}\">\
             <meta property=\"og:description\" content=\"Waterproof trail running shoe with 4.5mm Vibram lugs and wide-fit option.\">\
             <meta property=\"og:image\" content=\"https://example-shop.test/og/trail-runner-v4.png\">\
             <meta property=\"og:url\" content=\"{page_url}\">\
             <meta property=\"og:type\" content=\"product\">\
             <meta name=\"twitter:card\" content=\"summary_large_image\">\
             <script type=\"application/ld+json\">\
             {{\"@context\":\"https://schema.org\",\"@graph\":[\
               {{\"@type\":\"Product\",\"name\":\"{json_title}\",\"url\":\"{page_url}\",\
                 \"sku\":\"TRV4-WP-09\",\"brand\":{{\"@type\":\"Brand\",\"name\":\"Example Shop\"}},\
                 \"description\":\"Waterproof trail running shoe tested across 350km of wet granite.\",\
                 \"image\":\"https://example-shop.test/img/trail-runner-v4.jpg\",\
                 \"offers\":{{\"@type\":\"Offer\",\"price\":\"165.00\",\"priceCurrency\":\"USD\",\"availability\":\"https://schema.org/InStock\"}},\
                 \"aggregateRating\":{{\"@type\":\"AggregateRating\",\"ratingValue\":\"4.8\",\"ratingCount\":142}}}},\
               {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                 {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Home\",\"item\":\"https://example-shop.test/\"}},\
                 {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"Products\",\"item\":\"https://example-shop.test/products\"}},\
                 {{\"@type\":\"ListItem\",\"position\":3,\"name\":\"{json_title}\",\"item\":\"{page_url}\"}}\
               ]}}\
             ]}}\
             </script>"
        ),
        _ => format!(
            "<title>{title}</title>\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <link rel=\"canonical\" href=\"{page_url}\">\
             <link rel=\"alternate\" hreflang=\"en-US\" href=\"{page_url}\">\
             <link rel=\"alternate\" hreflang=\"de-DE\" href=\"https://example-shop.test/de/products/trail-runner-v4\">\
             <link rel=\"alternate\" hreflang=\"x-default\" href=\"{page_url}\">\
             <link rel=\"alternate\" type=\"application/rss+xml\" title=\"Example Shop Updates\" href=\"https://example-shop.test/rss.xml\">\
             <meta property=\"og:title\" content=\"{title}\">\
             <meta property=\"og:description\" content=\"Waterproof trail running shoe with 4.5mm Vibram Megagrip lugs and 550km durability.\">\
             <meta property=\"og:image\" content=\"https://example-shop.test/og/trail-runner-v4.png\">\
             <meta property=\"og:url\" content=\"{page_url}\">\
             <meta property=\"og:type\" content=\"product\">\
             <meta name=\"twitter:card\" content=\"summary_large_image\">\
             <script type=\"application/ld+json\">\
             {{\"@context\":\"https://schema.org\",\"@graph\":[\
               {{\"@type\":\"Product\",\"name\":\"{json_title}\",\"url\":\"{page_url}\",\
                 \"sku\":\"TRV4-WP-09\",\"brand\":{{\"@type\":\"Brand\",\"name\":\"Example Shop\"}},\
                 \"description\":\"Waterproof trail running shoe tested across 350km of wet granite.\",\
                 \"image\":\"https://example-shop.test/img/trail-runner-v4.jpg\",\
                 \"offers\":{{\"@type\":\"Offer\",\"price\":\"165.00\",\"priceCurrency\":\"USD\",\"availability\":\"https://schema.org/InStock\"}},\
                 \"aggregateRating\":{{\"@type\":\"AggregateRating\",\"ratingValue\":\"4.8\",\"ratingCount\":148}}}},\
               {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                 {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Home\",\"item\":\"https://example-shop.test/\"}},\
                 {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"Products\",\"item\":\"https://example-shop.test/products\"}},\
                 {{\"@type\":\"ListItem\",\"position\":3,\"name\":\"{json_title}\",\"item\":\"{page_url}\"}}\
               ]}}\
             ]}}\
             </script>"
        ),
    };

    match run_idx {
        // Run #1: missing H1, only 1 H2 ("Overview"), thin copy, heavy footer boilerplate.
        0 => format!(
            "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}\
             <main>{overview_v1}</main>{heavy_footer}</body></html>"
        ),
        // Run #2: still missing H1, keeps "Overview", adds H2 "Waterproof Membrane Specs" with <ul>.
        1 => format!(
            "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}\
             <main>{overview_v1}{membrane_v2}</main>{clean_footer}</body></html>"
        ),
        // Run #3: adds H1, keeps "Overview" and "Waterproof Membrane Specs", adds H2 "Sizing & Outsole Fit" with <table>.
        2 => format!(
            "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}\
             <main><h1>{title}</h1>{overview_v1}{membrane_v2}{sizing_v3}</main>{clean_footer}</body></html>"
        ),
        // Run #4: removes "Overview", edits "Waterproof Membrane Specs" (more copy + internal link), adds H3 "Wide Foot Fit Notes".
        3 => format!(
            "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}\
             <main><h1>{title}</h1>{membrane_v4}{sizing_v3}{wide_fit_h3}</main>{clean_footer}</body></html>"
        ),
        // Run #5: edits "Sizing & Outsole Fit", adds question H2 "How Does It Compare on Wet Trails?" with table + internal links.
        _ => format!(
            "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}\
             <main><h1>{title}</h1>{membrane_v4}{sizing_v5}{wide_fit_h3}{wet_compare_v5}</main>{clean_footer}</body></html>"
        ),
    }
}

fn demo_catalog_html(path: &str, title: &str, links: &[ExtractedLink]) -> String {
    let url = format!("https://example-catalog.test{path}");
    let json_title = escape_json_str(title);
    let nav = "<nav aria-label=\"Primary\">\
        <a href=\"https://example-catalog.test/\">Directory</a>\
        <a href=\"https://example-catalog.test/ai/directory\">AI Tools</a>\
        <a href=\"https://example-catalog.test/compare/pair-1\">Comparisons</a>\
        <a href=\"https://example-catalog.test/software/app-1\">Software</a>\
    </nav>";
    let footer = "<footer>\
        <p>Self-Hosted Software Catalog. Community maintained directory and deployment guides.</p>\
        <a href=\"https://example-catalog.test/\">Home</a>\
        <a href=\"https://example-catalog.test/ai/directory\">AI Directory</a>\
    </footer>";

    let link_items: String = links
        .iter()
        .take(4)
        .map(|l| format!("<li><a href=\"{}\">{}</a></li>", l.target_url, l.anchor_text))
        .collect();
    let related_block = if link_items.is_empty() {
        String::new()
    } else {
        format!("<ul>{link_items}</ul>")
    };

    if let Some(slug) = path.strip_prefix("/software/app-") {
        let app_num: u32 = slug.parse().unwrap_or(0);
        // Intentionally omit 1-2 consensus headings on specific pages so Template Content Blueprint
        // lights up with real consensus + outlier data immediately.
        let include_install = app_num != 7 && app_num != 19;
        let include_pricing = app_num != 12 && app_num != 19;

        // Intentionally introduce realistic structured data outliers on apps #7, #12, and #19
        // so Template Schema Blueprint surfaces missing fields, missing markup, and syntax errors.
        let schema_script = if app_num == 7 {
            format!(
                "<script type=\"application/ld+json\">\
                 {{\"@context\":\"https://schema.org\",\"@type\":\"SoftwareApplication\",\
                   \"name\":\"{json_title}\",\"url\":\"{url}\",\
                   \"applicationCategory\":\"DeveloperApplication\",\"operatingSystem\":\"Linux, macOS\"}}\
                 </script>"
            )
        } else if app_num == 12 {
            String::new()
        } else if app_num == 19 {
            format!(
                "<script type=\"application/ld+json\">\
                 {{\"@context\":\"https://schema.org\",\"@type\":\"SoftwareApplication\",\"name\":\"{json_title}\",}}\
                 </script>"
            )
        } else {
            format!(
                "<script type=\"application/ld+json\">\
                 {{\"@context\":\"https://schema.org\",\"@graph\":[\
                   {{\"@type\":\"SoftwareApplication\",\"name\":\"{json_title}\",\"url\":\"{url}\",\
                     \"applicationCategory\":\"DeveloperApplication\",\"operatingSystem\":\"Linux, macOS\",\
                     \"offers\":{{\"@type\":\"Offer\",\"price\":\"0\",\"priceCurrency\":\"USD\"}}}},\
                   {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                     {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Directory\",\"item\":\"https://example-catalog.test/\"}},\
                     {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"Software\",\"item\":\"https://example-catalog.test/software\"}},\
                     {{\"@type\":\"ListItem\",\"position\":3,\"name\":\"{json_title}\",\"item\":\"{url}\"}}\
                   ]}}\
                 ]}}\
                 </script>"
            )
        };

        let head = format!(
            "<title>{title}</title>\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <link rel=\"canonical\" href=\"{url}\">\
             <link rel=\"alternate\" hreflang=\"en-US\" href=\"{url}\">\
             <link rel=\"alternate\" hreflang=\"de-DE\" href=\"https://example-catalog.test/de{path}\">\
             <link rel=\"alternate\" hreflang=\"x-default\" href=\"{url}\">\
             <link rel=\"alternate\" type=\"application/rss+xml\" title=\"Catalog Releases\" href=\"https://example-catalog.test/rss.xml\">\
             <meta property=\"og:title\" content=\"{title}\">\
             <meta property=\"og:description\" content=\"Self-hosted software catalog entry with deployment specs and license details.\">\
             <meta property=\"og:image\" content=\"https://example-catalog.test/og/software.png\">\
             <meta property=\"og:url\" content=\"{url}\">\
             <meta property=\"og:type\" content=\"website\">\
             <meta name=\"twitter:card\" content=\"summary_large_image\">\
             {schema_script}"
        );

        let install_section = if include_install {
            let docker_h3 = if !app_num.is_multiple_of(5) {
                "<h3>Docker Compose Setup</h3>\
                 <p>Pin a tagged release image, mount a persistent volume for application data, and place \
                 a TLS reverse proxy in front of port 8080.</p>"
            } else {
                ""
            };
            format!(
                "<h2>Installation</h2>\
                 <p>Deploy App #{app_num} on Linux or macOS using a single static binary or container image. \
                 Backups run cleanly with standard SQLite or PostgreSQL snapshots.</p>\
                 {docker_h3}"
            )
        } else {
            String::new()
        };

        let pricing_section = if include_pricing {
            "<h2>Pricing &amp; License</h2>\
             <p>Core self-hosted edition is open source under MIT or Apache-2.0 with optional commercial team support.</p>\
             <table><thead><tr><th>Tier</th><th>License</th><th>Price</th></tr></thead>\
             <tbody><tr><td>Community</td><td>Open Source</td><td>Free</td></tr>\
             <tr><td>Team</td><td>Commercial Support</td><td>$19 / month</td></tr></tbody></table>"
        } else {
            ""
        };

        return format!(
            "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}<main>\
             <h1>Heading {path}</h1>\
             <h2>Overview</h2>\
             <p>Self-hosted application #{app_num} provides fast local-first workflows with full data ownership \
             and predictable resource usage on modest hardware.</p>\
             <h2>Key Features</h2>\
             <p>Designed for small teams and homelabs that want zero vendor lock-in and clean automation APIs.</p>\
             <ul>\
               <li>Single binary deployment with automatic schema migrations</li>\
               <li>Role-based access controls and audit logs</li>\
               <li>REST and webhook integrations for CI pipelines</li>\
             </ul>\
             {related_block}\
             {install_section}\
             {pricing_section}\
             </main>{footer}</body></html>"
        );
    }

    let generic_ld = if path == "/" {
        "{\"@context\":\"https://schema.org\",\"@graph\":[\
          {\"@type\":\"Organization\",\"name\":\"Self-Hosted Software Catalog\",\"url\":\"https://example-catalog.test/\"},\
          {\"@type\":\"WebSite\",\"name\":\"Self-Hosted Software Catalog\",\"url\":\"https://example-catalog.test/\"}\
        ]}".to_owned()
    } else {
        format!(
            "{{\"@context\":\"https://schema.org\",\"@graph\":[\
              {{\"@type\":\"BreadcrumbList\",\"itemListElement\":[\
                {{\"@type\":\"ListItem\",\"position\":1,\"name\":\"Directory\",\"item\":\"https://example-catalog.test/\"}},\
                {{\"@type\":\"ListItem\",\"position\":2,\"name\":\"{json_title}\",\"item\":\"{url}\"}}\
              ]}}\
            ]}}"
        )
    };
    let head = format!(
        "<title>{title}</title>\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <link rel=\"canonical\" href=\"{url}\">\
         <link rel=\"alternate\" hreflang=\"en-US\" href=\"{url}\">\
         <link rel=\"alternate\" hreflang=\"x-default\" href=\"{url}\">\
         <meta property=\"og:title\" content=\"{title}\">\
         <meta property=\"og:description\" content=\"Curated self-hosted software catalog and comparisons.\">\
         <meta property=\"og:image\" content=\"https://example-catalog.test/og/catalog.png\">\
         <meta property=\"og:url\" content=\"{url}\">\
         <meta property=\"og:type\" content=\"website\">\
         <meta name=\"twitter:card\" content=\"summary_large_image\">\
         <script type=\"application/ld+json\">{generic_ld}</script>"
    );

    format!(
        "<!doctype html><html lang=\"en\"><head>{head}</head><body>{nav}<main>\
         <h1>Heading {path}</h1>\
         <h2>Overview</h2>\
         <p>Curated overview for {path} covering deployment footprint, maintenance cadence, and community activity.</p>\
         <h2>Key Highlights</h2>\
         <p>Compare architecture choices, storage engines, and resource usage across top self-hosted tools.</p>\
         {related_block}\
         </main>{footer}</body></html>"
    )
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io::Read;
    use std::sync::mpsc as std_mpsc;
    use std::thread;

    use async_trait::async_trait;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
    use flate2::read::GzDecoder;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[derive(Default)]
    struct MockTransportState {
        opened: Vec<(String, OpenCrawlRequest)>,
        batches: Vec<(String, String, Vec<RawPageUpload>)>,
        finished: Vec<(String, String)>,
        overlays_to_return: Vec<UrlCloudOverlay>,
        slices_to_lease: VecDeque<CrawlSliceLease>,
        completed_slices: Vec<(String, String, CompleteSliceRequest)>,
        max_batch_pages: usize,
    }

    struct MockTransport {
        state: Mutex<MockTransportState>,
    }

    impl MockTransport {
        fn new(
            max_batch_pages: usize,
            overlays: Vec<UrlCloudOverlay>,
            slices: Vec<CrawlSliceLease>,
        ) -> Self {
            Self {
                state: Mutex::new(MockTransportState {
                    max_batch_pages,
                    overlays_to_return: overlays,
                    slices_to_lease: slices.into(),
                    ..Default::default()
                }),
            }
        }
    }

    #[async_trait]
    impl SyncTransport for MockTransport {
        async fn open_crawl(
            &self,
            website_id: &str,
            req: &OpenCrawlRequest,
        ) -> Result<OpenCrawlResponse, SyncError> {
            let mut st = self.state.lock().expect("lock");
            st.opened.push((website_id.to_owned(), req.clone()));
            Ok(OpenCrawlResponse {
                crawl_id: "remote-crawl-1".into(),
                max_batch_pages: st.max_batch_pages,
            })
        }

        async fn upload_batch(
            &self,
            website_id: &str,
            crawl_id: &str,
            batch: &RawPageBatchRequest,
        ) -> Result<(), SyncError> {
            let mut st = self.state.lock().expect("lock");
            st.batches
                .push((website_id.to_owned(), crawl_id.to_owned(), batch.pages.clone()));
            Ok(())
        }

        async fn finish_crawl(&self, website_id: &str, crawl_id: &str) -> Result<(), SyncError> {
            let mut st = self.state.lock().expect("lock");
            st.finished.push((website_id.to_owned(), crawl_id.to_owned()));
            Ok(())
        }

        async fn fetch_overlay(&self, _website_id: &str) -> Result<Vec<UrlCloudOverlay>, SyncError> {
            let st = self.state.lock().expect("lock");
            Ok(st.overlays_to_return.clone())
        }

        async fn claim_org_slice(
            &self,
            _org_slug: &str,
            _node_id: &str,
        ) -> Result<Option<CrawlSliceLease>, SyncError> {
            let mut st = self.state.lock().expect("lock");
            Ok(st.slices_to_lease.pop_front())
        }

        async fn complete_org_slice(
            &self,
            org_slug: &str,
            slice_id: &str,
            req: &CompleteSliceRequest,
        ) -> Result<(), SyncError> {
            let mut st = self.state.lock().expect("lock");
            st.completed_slices
                .push((org_slug.to_owned(), slice_id.to_owned(), req.clone()));
            Ok(())
        }
    }

    /// Spawn a tiny local fixture HTTP site on a dedicated background thread so sync `#[test]`
    /// functions can test `AppHandle` end-to-end without nesting Tokio runtimes.
    fn spawn_local_fixture_site() -> String {
        let (addr_tx, addr_rx) = std_mpsc::channel();
        thread::spawn(move || {
            let rt = Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("fixture rt");
            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
                let addr = listener.local_addr().expect("addr");
                let _ = addr_tx.send(format!("http://{addr}"));
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let mut buf = [0u8; 2048];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let body = match path {
                            "/robots.txt" => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nUser-agent: *\nAllow: /\n"
                            }
                            "/" => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                                 <html><head><title>Fixture Home</title></head><body><h1>Fixture Home</h1>\
                                 <a href=\"/about\">About</a><a href=\"/pricing\">Pricing</a></body></html>"
                            }
                            "/about" => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                                 <html><head><title>About Us</title></head><body><h1>About Us</h1>\
                                 <a href=\"/unassigned-outlink\">Outlink</a></body></html>"
                            }
                            "/pricing" => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                                 <html><head><title>Pricing</title></head><body><h1>Pricing</h1></body></html>"
                            }
                            "/unassigned-outlink" => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                                 <html><head><title>Unassigned</title></head><body><h1>Unassigned</h1></body></html>"
                            }
                            _ => "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nConnection: close\r\n\r\nMissing",
                        };
                        let _ = sock.write_all(body.as_bytes()).await;
                    });
                }
            });
        });
        addr_rx.recv().expect("fixture addr")
    }

    #[test]
    fn app_handle_seeds_queries_and_inspects_cleanly() {
        let app = AppHandle::open_in_memory().expect("app");
        let run_id = app.seed_demo_run().expect("seed");
        assert_eq!(app.cloud_state(), CloudConnectionState::OfflineOss);
        let summary = app.summary(run_id).expect("summary");
        assert_eq!(summary.total_pages, 12);
        assert_eq!(summary.status_4xx, 1);
        assert_eq!(summary.status_5xx, 1);

        let issues = app
            .query_rows(
                run_id,
                &PageQuery {
                    filter: StatusFilter::WithIssues,
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("query");
        assert_eq!(issues.total_matching, 6);
        assert!(issues.rows.iter().all(|r| r.overlay.is_none()));

        let first = issues.rows.first().expect("row");
        let detail = app.inspect_page(first.id).expect("inspect").expect("found");
        assert!(!detail.issues.is_empty());
        assert!(detail.overlay.is_none());
    }

    #[test]
    fn seed_demo_connected_run_populates_cloud_state_and_overlays() {
        let app = AppHandle::open_in_memory().expect("app");
        let run_id = app.seed_demo_connected_run().expect("connected seed");

        assert_eq!(
            app.cloud_state(),
            CloudConnectionState::Connected {
                org_slug: "example-shop".into(),
                plan_tier: "pro".into(),
            }
        );

        let slice = app
            .query_rows(
                run_id,
                &PageQuery {
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("query");
        assert_eq!(slice.total_matching, 12);

        let flat_feet = slice
            .rows
            .iter()
            .find(|r| r.url.ends_with("/guides/running-shoes-flat-feet"))
            .expect("flat feet");
        let ov = flat_feet.overlay.as_ref().expect("overlay");
        assert_eq!(ov.gsc_clicks_28d, Some(2_410));
        assert_eq!(ov.suggested_section_links, 6);

        let stability = slice
            .rows
            .iter()
            .find(|r| r.url.ends_with("/guides/stability-shoes-2025"))
            .expect("stability");
        let detail = app
            .inspect_page(stability.id)
            .expect("inspect")
            .expect("exists");
        assert_eq!(
            detail
                .overlay
                .as_ref()
                .and_then(|o| o.cannibalizing_with.as_deref()),
            Some("https://example-shop.test/guides/running-shoes-flat-feet")
        );
    }

    #[test]
    fn end_to_end_crawl_cloud_sync_overlays_and_org_slice_worker() {
        let origin = spawn_local_fixture_site();
        let home_url = format!("{origin}/");
        let about_url = format!("{origin}/about");
        let pricing_url = format!("{origin}/pricing");

        let app = AppHandle::open_in_memory().expect("app");
        let mut events = app.subscribe();

        // 1. Run local crawl against fixture site.
        let mut cfg = CrawlConfig::new(&home_url);
        cfg.requests_per_second = 100.0;
        cfg.max_pages = 10;
        let run_id = app.run_crawl_blocking(cfg).expect("crawl");
        assert_eq!(app.summary(run_id).expect("summary").total_pages, 4);

        // 2. Sync run to cloud with max_batch_pages = 2 so batching across multiple requests is tested.
        let transport = MockTransport::new(
            2,
            vec![
                UrlCloudOverlay {
                    url: home_url.clone(),
                    gsc_clicks_28d: Some(820),
                    gsc_impressions_28d: Some(14_000),
                    avg_position: Some(3.2),
                    cannibalizing_with: None,
                    suggested_section_links: 4,
                },
                UrlCloudOverlay {
                    url: about_url.clone(),
                    gsc_clicks_28d: Some(95),
                    gsc_impressions_28d: Some(3_100),
                    avg_position: Some(9.5),
                    cannibalizing_with: Some(home_url.clone()),
                    suggested_section_links: 1,
                },
            ],
            vec![CrawlSliceLease {
                slice_id: "slice-42".into(),
                crawl_id: "org-crawl-7".into(),
                website_id: "site-9".into(),
                seed_urls: vec![about_url.clone(), pricing_url.clone()],
                max_rps: 100.0,
                lease_expires_at_unix_ms: 1_900_000_000_000,
            }],
        );

        let sync = app
            .sync_run_to_cloud(run_id, "site-9", &transport)
            .expect("sync");
        assert_eq!(sync.remote_crawl_id, "remote-crawl-1");
        assert_eq!(sync.pages_uploaded, 4);
        assert_eq!(sync.batches_sent, 2);
        assert_eq!(sync.overlays_applied, 2);

        // Verify AppEvent::SyncCompleted was emitted.
        let mut saw_sync_event = false;
        while let Ok(ev) = events.try_recv() {
            if let AppEvent::SyncCompleted {
                run_id: ev_run,
                pages_uploaded,
                overlays_applied,
                ..
            } = ev
            {
                assert_eq!(ev_run, run_id);
                assert_eq!(pages_uploaded, 4);
                assert_eq!(overlays_applied, 2);
                saw_sync_event = true;
            }
        }
        assert!(saw_sync_event, "expected AppEvent::SyncCompleted");

        // Verify base64 gzip raw HTML round-trips back to real HTML.
        {
            let st = transport.state.lock().expect("lock");
            assert_eq!(st.opened.len(), 1);
            assert_eq!(st.opened[0].1.source, LOCAL_CRAWLER_SOURCE);
            assert_eq!(st.finished, vec![("site-9".into(), "remote-crawl-1".into())]);
            let home_upload = st
                .batches
                .iter()
                .flat_map(|(_, _, pages)| pages.iter())
                .find(|p| p.url == home_url)
                .expect("home uploaded");
            let gz_b64 = home_upload
                .raw_html_gzip_base64
                .as_deref()
                .expect("gzip b64");
            let gz = BASE64_STANDARD.decode(gz_b64).expect("decode b64");
            let mut html = String::new();
            GzDecoder::new(gz.as_slice())
                .read_to_string(&mut html)
                .expect("gunzip");
            assert!(html.contains("<title>Fixture Home</title>"));
        }

        // Verify overlays persisted and joined on query_rows + inspect_page.
        let rows = app
            .query_rows(
                run_id,
                &PageQuery {
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("rows");
        let about_row = rows
            .rows
            .iter()
            .find(|r| r.url == about_url)
            .expect("about row");
        assert_eq!(
            about_row.overlay.as_ref().and_then(|o| o.gsc_clicks_28d),
            Some(95)
        );
        let about_detail = app
            .inspect_page(about_row.id)
            .expect("inspect")
            .expect("exists");
        assert_eq!(
            about_detail
                .overlay
                .as_ref()
                .and_then(|o| o.cannibalizing_with.as_deref()),
            Some(home_url.as_str())
        );

        // 3. Execute org slice worker once: crawls ONLY /about and /pricing, NOT /unassigned-outlink.
        let slice_res = run_local_slice(&app, "mac-studio", &transport)
            .expect("slice")
            .expect("claimed");
        assert_eq!(slice_res.slice_id, "slice-42");
        assert_eq!(slice_res.crawl_id, "org-crawl-7");
        assert_eq!(slice_res.pages_crawled, 2);
        assert_eq!(slice_res.pages_failed, 0);
        assert_eq!(slice_res.pages_uploaded, 2);

        // Second call returns None once queue is empty.
        let none_res = app
            .run_org_slice_once("acme", "mac-studio", &transport)
            .expect("second slice");
        assert!(none_res.is_none());

        let st = transport.state.lock().expect("lock");
        let slice_urls: Vec<String> = st
            .batches
            .iter()
            .filter(|(_, cid, _)| cid == "org-crawl-7")
            .flat_map(|(_, _, pages)| pages.iter().map(|p| p.url.clone()))
            .collect();
        assert_eq!(slice_urls.len(), 2);
        assert!(slice_urls.iter().all(|u| !u.ends_with("/unassigned-outlink")));
        assert_eq!(st.completed_slices.len(), 1);
        assert_eq!(st.completed_slices[0].0, "acme");
        assert_eq!(st.completed_slices[0].1, "slice-42");
        assert_eq!(st.completed_slices[0].2.node_id, "mac-studio");
        assert_eq!(st.completed_slices[0].2.pages_crawled, 2);
    }

    /// Run one slice against the local test server, which a real worker refuses to open.
    fn run_local_slice(
        app: &AppHandle,
        node_id: &str,
        transport: &dyn SyncTransport,
    ) -> Result<Option<SliceRunResult>, AppError> {
        let local = NetworkGuard::for_site("http://127.0.0.1/");
        app.inner
            .runtime
            .block_on(app.run_org_slice_with_guard("acme", node_id, transport, local))
    }

    #[test]
    fn org_slice_never_opens_a_private_address() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        server.set_nonblocking(true).expect("nonblocking");
        let port = server.local_addr().expect("addr").port();
        // The first seed URL is the start URL of the slice. A local one must not open the network.
        let transport = MockTransport::new(
            10,
            Vec::new(),
            vec![CrawlSliceLease {
                slice_id: "slice-1".into(),
                crawl_id: "crawl-1".into(),
                website_id: "site-9".into(),
                seed_urls: vec![
                    format!("http://127.0.0.1:{port}/admin"),
                    format!("http://localhost:{port}/admin"),
                ],
                max_rps: 100.0,
                lease_expires_at_unix_ms: 1_900_000_000_000,
            }],
        );
        let app = AppHandle::open_in_memory().expect("app");
        let result = app
            .run_org_slice_once("acme", "node", &transport)
            .expect("slice")
            .expect("claimed");
        assert_eq!((result.pages_crawled, result.pages_failed), (0, 2));
        assert_eq!(result.pages_uploaded, 0);
        assert!(transport.state.lock().expect("lock").batches.is_empty());
        let err = server.accept().expect_err("no connection may arrive");
        assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    }

    fn spawn_local_mock_cloud() -> String {
        let (addr_tx, addr_rx) = std_mpsc::channel();
        thread::spawn(move || {
            let rt = Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("cloud rt");
            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
                let addr = listener.local_addr().expect("addr");
                let _ = addr_tx.send(format!("http://{addr}"));
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 2048];
                        let header_end;
                        loop {
                            let n = sock.read(&mut chunk).await.unwrap_or(0);
                            if n == 0 {
                                header_end = buf.len();
                                break;
                            }
                            buf.extend_from_slice(&chunk[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                header_end = pos + 4;
                                break;
                            }
                        }

                        let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                        let mut lines = header_text.lines();
                        let first = lines.next().unwrap_or("");
                        let mut parts = first.split_whitespace();
                        let method = parts.next().unwrap_or("");
                        let path = parts.next().unwrap_or("");

                        let mut content_length = 0usize;
                        let mut auth = String::new();
                        for line in lines {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_length = v.trim().parse().unwrap_or(0);
                                } else if k.eq_ignore_ascii_case("authorization") {
                                    auth = v.trim().to_owned();
                                }
                            }
                        }

                        let mut body_len = buf.len().saturating_sub(header_end);
                        while body_len < content_length {
                            let n = sock.read(&mut chunk).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            body_len += n;
                        }

                        if auth != "Bearer valid-token" {
                            let resp = "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 27\r\nConnection: close\r\n\r\n{\"error\":\"unauthenticated\"}";
                            let _ = sock.write_all(resp.as_bytes()).await;
                            return;
                        }

                        let (status_line, resp_body) = match (method, path) {
                            ("POST", "/api/v1/websites/site-77/archive/crawls") => (
                                "201 Created",
                                r#"{"data":{"crawl_id":"cloud-crawl-55","max_batch_pages":25}}"#,
                            ),
                            ("POST", "/api/v1/websites/site-77/archive/crawls/cloud-crawl-55/pages") => {
                                ("200 OK", r#"{"accepted":12}"#)
                            }
                            ("POST", "/api/v1/websites/site-77/archive/crawls/cloud-crawl-55/finish") => {
                                ("200 OK", r#"{"status":"completed"}"#)
                            }
                            ("GET", "/api/v1/websites/site-77/archive/crawl-overlay") => (
                                "200 OK",
                                r#"{"data":{"items":[{"url":"https://example-shop.test/","gsc_clicks_28d":1234,"gsc_impressions_28d":25000,"avg_position":2.8,"cannibalizing_with":null,"suggested_section_links":5}]}}"#,
                            ),
                            _ => ("404 Not Found", r#"{"error":"not_found"}"#),
                        };

                        let resp = format!(
                            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                            resp_body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    });
                }
            });
        });
        addr_rx.recv().expect("cloud addr")
    }

    #[test]
    fn default_db_path_resolves_xdg_home_and_relative_fallbacks() {
        assert_eq!(
            default_db_path_from(Some("/tmp/xdg-data"), None, None, Some("/home/tester"), None),
            PathBuf::from("/tmp/xdg-data/anchorgenius-crawl/crawl.db")
        );
        assert_eq!(
            default_db_path_from(
                None,
                Some("/tmp/localappdata"),
                Some("/tmp/appdata"),
                None,
                Some("/tmp/profile")
            ),
            PathBuf::from("/tmp/localappdata/anchorgenius-crawl/crawl.db")
        );
        assert_eq!(
            default_db_path_from(None, Some("  "), Some("/tmp/appdata"), None, Some("/tmp/profile")),
            PathBuf::from("/tmp/appdata/anchorgenius-crawl/crawl.db")
        );
        assert_eq!(
            default_db_path_from(Some("   "), None, None, Some("/home/tester"), None),
            PathBuf::from("/home/tester/.local/share/anchorgenius-crawl/crawl.db")
        );
        assert_eq!(
            default_db_path_from(None, None, None, Some("/home/tester"), None),
            PathBuf::from("/home/tester/.local/share/anchorgenius-crawl/crawl.db")
        );
        assert_eq!(
            default_db_path_from(None, None, None, None, Some("/tmp/profile")),
            PathBuf::from("/tmp/profile/.local/share/anchorgenius-crawl/crawl.db")
        );
        assert_eq!(
            default_db_path_from(None, None, None, None, None),
            PathBuf::from("./crawl.db")
        );

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = env::temp_dir().join(format!(
            "ag-crawl-open-default-{}-{nanos}",
            std::process::id()
        ));
        let nested_db = root.join("nested").join("anchorgenius-crawl").join("crawl.db");
        let app = AppHandle::open_with_parents(nested_db.clone()).expect("open with parents");
        assert!(nested_db.is_file());
        assert!(app.list_runs().expect("runs").is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn seed_demo_diff_runs_creates_expected_baseline_and_regression_deltas() {
        let app = AppHandle::open_in_memory().expect("app");
        let (run1, run2) = app.seed_demo_diff_runs().expect("seed diff runs");
        assert_ne!(run1, run2);

        let runs = app.list_runs().expect("list runs");
        assert_eq!(runs.len(), 2);

        let diff = app.diff_runs(run1, run2).expect("diff");
        assert_eq!(
            diff.added_urls,
            vec!["https://example-shop.test/guides/carbon-plate-trainers-2026"]
        );
        assert_eq!(
            diff.removed_urls,
            vec!["https://example-shop.test/promo/winter-clearance"]
        );
        assert_eq!(diff.status_changes.len(), 1);
        assert_eq!(
            diff.status_changes[0].url,
            "https://example-shop.test/guides/stability-shoes-2025"
        );
        assert_eq!(diff.status_changes[0].old_status, 200);
        assert_eq!(diff.status_changes[0].new_status, 404);

        assert_eq!(diff.title_changes.len(), 1);
        assert_eq!(
            diff.title_changes[0].url,
            "https://example-shop.test/guides/running-shoes-flat-feet"
        );
        assert_eq!(
            diff.title_changes[0].old_title.as_deref(),
            Some("Best Running Shoes for Flat Feet (2026)")
        );
        assert_eq!(
            diff.title_changes[0].new_title.as_deref(),
            Some("Best Running Shoes for Flat Feet: 2026 Lab Tested")
        );
    }

    #[test]
    fn start_cloud_sync_and_command_dispatch_run_non_blocking_with_events_and_state() {
        let base_url = spawn_local_mock_cloud();
        let app = AppHandle::open_in_memory().expect("app");
        let run_id = app.seed_demo_run().expect("seed");
        let mut events = app.subscribe();

        // Empty bearer token fails synchronously before spawning.
        let blank_err = app
            .start_cloud_sync(
                run_id,
                CloudSyncConfig {
                    base_url: base_url.clone(),
                    bearer_token: "  ".into(),
                    website_id: "site-77".into(),
                    org_slug: "acme-running".into(),
                    plan_tier: "pro".into(),
                },
            )
            .expect_err("blank token must fail");
        assert!(matches!(blank_err, AppError::Sync(SyncError::NotAuthenticated)));

        // Wrong token returns Ok(()) non-blockingly and emits AppEvent::Error.
        app.start_cloud_sync(
            run_id,
            CloudSyncConfig {
                base_url: base_url.clone(),
                bearer_token: "wrong-token".into(),
                website_id: "site-77".into(),
                org_slug: "acme-running".into(),
                plan_tier: "pro".into(),
            },
        )
        .expect("spawned");

        let err_event = events.blocking_recv().expect("error event");
        assert!(matches!(err_event, AppEvent::Error { .. }));
        assert_eq!(app.cloud_state(), CloudConnectionState::OfflineOss);

        // Valid config dispatched through Command::SyncRunToCloud connects and emits SyncCompleted.
        app.dispatch(Command::SyncRunToCloud {
            run_id,
            config: CloudSyncConfig {
                base_url,
                bearer_token: "valid-token".into(),
                website_id: "site-77".into(),
                org_slug: "acme-running".into(),
                plan_tier: "agency".into(),
            },
        })
        .expect("dispatch sync");

        let ev = events.blocking_recv().expect("sync event");
        match ev {
            AppEvent::SyncCompleted {
                run_id: ev_run,
                website_id,
                remote_crawl_id,
                pages_uploaded,
                overlays_applied,
            } => {
                assert_eq!(ev_run, run_id);
                assert_eq!(website_id, "site-77");
                assert_eq!(remote_crawl_id, "cloud-crawl-55");
                assert_eq!(pages_uploaded, 12);
                assert_eq!(overlays_applied, 1);
            }
            other => panic!("expected SyncCompleted, got {other:?}"),
        }

        // Cloud state is already Connected when SyncCompleted arrives, with no duplicate event.
        assert_eq!(
            app.cloud_state(),
            CloudConnectionState::Connected {
                org_slug: "acme-running".into(),
                plan_tier: "agency".into(),
            }
        );
        assert!(events.try_recv().is_err(), "SyncCompleted must only emit once");

        // Verify reverse-synced overlay landed in SQLite.
        let slice = app
            .query_rows(
                run_id,
                &PageQuery {
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("query");
        let home = slice
            .rows
            .iter()
            .find(|r| r.url == "https://example-shop.test/")
            .expect("home row");
        assert_eq!(
            home.overlay.as_ref().and_then(|o| o.gsc_clicks_28d),
            Some(1234)
        );
    }

    #[test]
    fn demo_seeders_store_real_gzip_html_snapshots_for_content_analysis_and_history() {
        // 1. Multi-run history demo: 5 evolving HTML snapshots for /products/trail-runner-v4
        let app = AppHandle::open_in_memory().expect("app");
        let latest_run = app.seed_multi_run_history_demo().expect("history demo");
        let history = app
            .page_history(
                "https://example-shop.test/products/trail-runner-v4",
                latest_run,
            )
            .expect("history");
        assert_eq!(history.snapshots.len(), 5);
        assert_eq!(history.transitions.len(), 4);

        let mut prev_sha: Option<String> = None;
        for (idx, snap) in history.snapshots.iter().enumerate() {
            let ca = app
                .page_content_analysis(snap.page_id)
                .expect("analysis query")
                .expect("page exists");
            assert!(ca.has_source_html, "run #{} should have real gzipped HTML", idx + 1);
            assert!(snap.raw_html_sha256.is_some());
            assert_ne!(snap.raw_html_sha256, prev_sha, "each run must have distinct HTML sha");
            prev_sha = snap.raw_html_sha256.clone();
        }

        // Verify the 5 generated HTML variants contain the expected headings.
        let r1 = trail_runner_history_html(0, "Trail Runner v4");
        assert!(!r1.contains("<h1>") && r1.contains("<h2>Overview</h2>"));
        let r2 = trail_runner_history_html(1, "Trail Runner v4 Waterproof");
        assert!(r2.contains("<h2>Waterproof Membrane Specs</h2>") && r2.contains("<ul>"));
        let r3 = trail_runner_history_html(2, "Trail Runner v4 Waterproof");
        assert!(r3.contains("<h1>") && r3.contains("<h2>Sizing &amp; Outsole Fit</h2>") && r3.contains("<table>"));
        let r4 = trail_runner_history_html(3, "Trail Runner v4 Waterproof Shoe");
        assert!(!r4.contains("<h2>Overview</h2>") && r4.contains("<h3>Wide Foot Fit Notes</h3>"));
        let r5 = trail_runner_history_html(4, "Trail Runner v4 Waterproof Shoe");
        assert!(r5.contains("<h2>How Does It Compare on Wet Trails?</h2>"));

        // 2. Sounding demo: /products/* pages have stored HTML snapshots for blueprint scanning.
        let shop_app = AppHandle::open_in_memory().expect("shop app");
        let shop_run = shop_app.seed_sounding_demo_run(false).expect("sounding demo");
        let shop_bp = shop_app
            .template_content_blueprint(shop_run, "/products/*")
            .expect("products blueprint");
        assert_eq!(shop_bp.analyzed_pages, 4);

        // 3. Healthy skewed catalog demo: /software/* pages have stored HTML snapshots.
        let cat_app = AppHandle::open_in_memory().expect("cat app");
        let cat_run = cat_app.seed_healthy_skewed_demo_run().expect("catalog demo");
        let cat_bp = cat_app
            .template_content_blueprint(cat_run, "/software/*")
            .expect("software blueprint");
        assert_eq!(cat_bp.analyzed_pages, 90);
    }

    #[test]
    fn demo_seeders_expose_structured_data_schema_diffs_and_template_schema_blueprints() {
        // 1. Multi-run history demo tracks real schema evolution from Run #1 -> Run #5.
        let app = AppHandle::open_in_memory().expect("app");
        let latest_run = app.seed_multi_run_history_demo().expect("history demo");
        let history = app
            .page_history(
                "https://example-shop.test/products/trail-runner-v4",
                latest_run,
            )
            .expect("history");
        assert_eq!(history.transitions.len(), 4);

        let r1_sd = app
            .page_structured_data(history.snapshots[0].page_id)
            .expect("r1 sd")
            .expect("r1 exists");
        assert!(r1_sd.has_source_html);
        assert_eq!(r1_sd.eligible_rich_count(), 0);
        assert!(r1_sd.social.og_image.is_none());

        let r5_sd = app
            .page_structured_data(history.snapshots[4].page_id)
            .expect("r5 sd")
            .expect("r5 exists");
        assert!(r5_sd.has_source_html);
        assert_eq!(r5_sd.syntax_error_count, 0);
        assert!(r5_sd.eligible_rich_count() >= 3);
        assert_eq!(r5_sd.social.card_completeness_pct, 100);
        assert!(r5_sd.discovery.has_x_default);

        // Run #1 -> Run #2 fixes Product rich result and adds Offer + og:image.
        let tr12 = &history.transitions[0];
        assert!(
            tr12.schema_diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Fixed && d.target.contains("Product")),
            "expected Product fix in Run #1 -> #2: {:?}",
            tr12.schema_diffs
        );
        assert!(
            tr12.schema_diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Fixed && d.target == "Social Cards"),
            "expected Social Cards fix in Run #1 -> #2: {:?}",
            tr12.schema_diffs
        );

        // Run #2 -> Run #3 adds BreadcrumbList.
        let tr23 = &history.transitions[1];
        assert!(
            tr23.schema_diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Added && d.target == "BreadcrumbList"),
            "expected BreadcrumbList addition in Run #2 -> #3: {:?}",
            tr23.schema_diffs
        );

        // 2. Healthy skewed catalog demo: /software/* template schema blueprint detects all 3 outlier kinds.
        let cat_app = AppHandle::open_in_memory().expect("cat app");
        let cat_run = cat_app.seed_healthy_skewed_demo_run().expect("catalog demo");
        let schema_bp = cat_app
            .template_schema_blueprint(cat_run, "/software/*")
            .expect("software schema blueprint");
        assert_eq!(schema_bp.pages_analyzed, 90);
        assert_eq!(schema_bp.pages_with_schema, 88);
        assert_eq!(schema_bp.pages_with_syntax_errors, 1);
        assert_eq!(schema_bp.pages_with_og_card, 90);
        assert!(
            schema_bp
                .type_coverage
                .iter()
                .any(|t| t.schema_type == "SoftwareApplication" && t.pages_present == 88)
        );
        assert!(
            schema_bp
                .common_missing_fields
                .iter()
                .any(|(f, c)| f.starts_with("SoftwareApplication.offers") && *c == 1)
        );
        assert_eq!(schema_bp.outliers.len(), 3);
        assert_eq!(schema_bp.outliers[0].reason, "1 JSON-LD syntax error");
    }

    fn spawn_local_probe_fixture_site() -> String {
        let (addr_tx, addr_rx) = std_mpsc::channel();
        thread::spawn(move || {
            let rt = Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("probe fixture rt");
            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
                let addr = listener.local_addr().expect("addr");
                let _ = addr_tx.send(format!("http://{addr}"));
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let mut buf = [0u8; 2048];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let first = req.lines().next().unwrap_or("");
                        let mut parts = first.split_whitespace();
                        let method = parts.next().unwrap_or("GET");
                        let path = parts.next().unwrap_or("/");
                        let body = match (method, path) {
                            (_, "/robots.txt") => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nUser-agent: *\nAllow: /\n"
                            }
                            (_, "/") => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                                 <html><head><title>Probe Fixture</title></head><body><h1>Home</h1>\
                                 <a href=\"/redirect-out\">Old Route</a>\
                                 <a href=\"/missing-out\">Missing Route</a>\
                                 <a href=\"/head-blocked\">Head Blocked</a>\
                                 <a href=\"https://never-contacted.invalid/ext\">External Ignored In Local Fixture</a>\
                                 </body></html>"
                            }
                            (_, "/redirect-out") => {
                                "HTTP/1.1 301 Moved Permanently\r\nLocation: /final-ok\r\nConnection: close\r\n\r\n"
                            }
                            (_, "/final-ok") => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html><body>OK</body></html>"
                            }
                            ("HEAD", "/head-blocked") => {
                                "HTTP/1.1 405 Method Not Allowed\r\nAllow: GET\r\nConnection: close\r\n\r\n"
                            }
                            ("GET", "/head-blocked") => {
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html><body>GET OK</body></html>"
                            }
                            _ => "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nConnection: close\r\n\r\nMissing",
                        };
                        let _ = sock.write_all(body.as_bytes()).await;
                    });
                }
            });
        });
        addr_rx.recv().expect("probe fixture addr")
    }

    #[test]
    fn post_crawl_probing_and_manual_probe_urls_populate_inspector_statuses() {
        let origin = spawn_local_probe_fixture_site();
        let home_url = format!("{origin}/");
        let redirect_url = format!("{origin}/redirect-out");
        let missing_url = format!("{origin}/missing-out");
        let blocked_head_url = format!("{origin}/head-blocked");

        let app = AppHandle::open_in_memory().expect("app");
        let mut cfg = CrawlConfig::new(&home_url);
        cfg.requests_per_second = 100.0;
        cfg.max_pages = 1; // Only crawl /; leave outlinks for the post-crawl HEAD probe pass.
        cfg.discover_sitemaps = false;

        let run_id = app.run_crawl_blocking(cfg).expect("crawl");
        assert_eq!(app.summary(run_id).expect("summary").total_pages, 1);

        let home_id = app
            .find_page_id_by_url(run_id, &home_url)
            .expect("find")
            .expect("home exists");
        let detail = app.inspect_page(home_id).expect("inspect").expect("exists");

        let redir_st = detail
            .status_for_url(&redirect_url)
            .expect("redirect outlink probed automatically");
        assert_eq!(redir_st.source, Some(LinkStatusSource::HeadProbe));
        assert_eq!(redir_st.initial_status_code, Some(301));
        assert_eq!(redir_st.status_code, Some(200));
        assert_eq!(redir_st.redirect_hops, 1);
        assert_eq!(redir_st.short_label(), "301 -> 200");

        let missing_st = detail
            .status_for_url(&missing_url)
            .expect("missing outlink probed automatically");
        assert_eq!(missing_st.source, Some(LinkStatusSource::HeadProbe));
        assert_eq!(missing_st.status_code, Some(404));
        assert!(missing_st.is_broken());
        assert_eq!(missing_st.short_label(), "404");

        let blocked_st = detail
            .status_for_url(&blocked_head_url)
            .expect("405 fallback to GET probed automatically");
        assert_eq!(blocked_st.source, Some(LinkStatusSource::HeadProbe));
        assert_eq!(blocked_st.status_code, Some(200));
        assert_eq!(blocked_st.short_label(), "200");

        // External link on a loopback fixture crawl is skipped by automatic probing.
        assert!(
            detail
                .status_for_url("https://never-contacted.invalid/ext")
                .is_none()
        );

        // Explicit probe_urls_for_run works on demand and updates link_probes cleanly.
        let manual = app
            .probe_urls_for_run(run_id, vec![redirect_url.clone(), missing_url.clone()])
            .expect("manual probe");
        assert_eq!(manual.len(), 2);
        assert_eq!(manual[0].initial_status_code, Some(301));
        assert_eq!(manual[0].status_code, 200);
        assert_eq!(manual[1].status_code, 404);
    }

    #[test]
    fn demo_seeders_surface_redirect_broken_and_probed_link_statuses() {
        // 1. Sounding demo: /products/trail-runner-v4 exposes crawled 301->200, crawled 404, and probed external 301->200.
        let shop_app = AppHandle::open_in_memory().expect("shop app");
        let shop_run = shop_app.seed_sounding_demo_run(false).expect("sounding");
        let prod_id = shop_app
            .find_page_id_by_url(shop_run, "https://example-shop.test/products/trail-runner-v4")
            .expect("find")
            .expect("prod exists");
        let prod_detail = shop_app
            .inspect_page(prod_id)
            .expect("inspect")
            .expect("exists");

        let promo = prod_detail
            .status_for_url("https://example-shop.test/promo/winter-clearance")
            .expect("promo redirect");
        assert_eq!(promo.source, Some(LinkStatusSource::CrawledRun));
        assert_eq!(promo.short_label(), "301 -> 200");
        assert!(promo.is_redirect());

        let broken = prod_detail
            .status_for_url("https://example-shop.test/blog/legacy-marathon-checklist")
            .expect("broken link");
        assert_eq!(broken.source, Some(LinkStatusSource::CrawledRun));
        assert_eq!(broken.short_label(), "404");
        assert!(broken.is_broken());

        let ext = prod_detail
            .status_for_url("https://docs.runnerslab.example/wet-traction-report")
            .expect("external probed link");
        assert_eq!(ext.source, Some(LinkStatusSource::HeadProbe));
        assert_eq!(ext.short_label(), "301 -> 200");
        assert!(ext.is_redirect());

        // 2. Multi-run history demo: Run #5 resolves /blog/old-broken-promo via PreviousRun (404)
        // plus probed external 301 -> 200.
        let hist_app = AppHandle::open_in_memory().expect("hist app");
        let latest_run = hist_app.seed_multi_run_history_demo().expect("history");
        let hist_prod_id = hist_app
            .find_page_id_by_url(
                latest_run,
                "https://example-shop.test/products/trail-runner-v4",
            )
            .expect("find")
            .expect("exists");
        let hist_detail = hist_app
            .inspect_page(hist_prod_id)
            .expect("inspect")
            .expect("exists");
        let prev_404 = hist_detail
            .status_for_url("https://example-shop.test/blog/old-broken-promo")
            .expect("previous run 404");
        assert_eq!(prev_404.source, Some(LinkStatusSource::PreviousRun));
        assert_eq!(prev_404.short_label(), "404");
        assert!(prev_404.is_broken());

        let hist_ext = hist_detail
            .status_for_url("https://docs.runnerslab.example/wet-traction-report")
            .expect("probed external");
        assert_eq!(hist_ext.source, Some(LinkStatusSource::HeadProbe));
        assert_eq!(hist_ext.short_label(), "301 -> 200");
    }

    #[test]
    fn app_handle_drill_down_depth_buckets_corridors_and_export_match_sounding() {
        // 1. Healthy skewed catalog demo (includes flat-root /:slug mode, D0..D4+, and SHELF unlinked).
        let cat_app = AppHandle::open_in_memory().expect("cat app");
        let cat_run = cat_app.seed_healthy_skewed_demo_run().expect("catalog demo");
        let cat_report = cat_app.sounding_report(cat_run, None).expect("cat report");

        for bucket in 0..6 {
            let expected: usize = cat_report
                .templates
                .iter()
                .map(|t| t.depth_cells[bucket].total)
                .sum();
            let got = cat_app
                .pages_for_depth_bucket(cat_run, Some(bucket), None, 500)
                .expect("bucket");
            assert_eq!(got.len(), expected, "bucket {bucket} mismatch on catalog demo");
        }
        let slug_d1 = cat_app
            .pages_for_depth_bucket(cat_run, Some(1), Some("/:slug"), 100)
            .expect("slug d1");
        assert_eq!(slug_d1.len(), 4);
        assert!(slug_d1.iter().all(|p| p.role_tag == "/:slug"));

        let slug_to_sw = cat_app
            .corridor_links(cat_run, "/:slug", "/software/*", 100)
            .expect("slug corridor");
        assert_eq!(slug_to_sw.len(), 10);
        assert!(slug_to_sw.iter().all(|l| l.target_page_id.is_some()));

        // 2. Sounding shop demo: corridors resolve 301->200 and 404 targets cleanly.
        let shop_app = AppHandle::open_in_memory().expect("shop app");
        let shop_run = shop_app.seed_sounding_demo_run(false).expect("shop demo");
        let prod_to_blog = shop_app
            .corridor_links(shop_run, "/products/*", "/blog/*", 50)
            .expect("prod to blog");
        assert_eq!(prod_to_blog.len(), 1);
        assert!(prod_to_blog[0].target_status.is_broken());
        assert_eq!(prod_to_blog[0].target_status.short_label(), "404");

        let prod_to_promo = shop_app
            .corridor_links(shop_run, "/products/*", "/promo/*", 50)
            .expect("prod to promo");
        assert_eq!(prod_to_promo.len(), 1);
        assert!(prod_to_promo[0].target_status.is_redirect());
        assert_eq!(prod_to_promo[0].target_status.short_label(), "301 -> 200");

        let exported = shop_app
            .list_all_pages_for_export(shop_run, 10_000)
            .expect("export");
        assert_eq!(exported.len(), 20);

        // Single-pass list_pages_by_depth_buckets on AppHandle matches pages_for_depth_bucket across all 6 tiers.
        let all_buckets = cat_app
            .list_pages_by_depth_buckets(cat_run, None, 500)
            .expect("app single-pass buckets");
        for (bucket, actual) in all_buckets.iter().enumerate() {
            let expected = cat_app
                .pages_for_depth_bucket(cat_run, Some(bucket), None, 500)
                .expect("app single bucket");
            assert_eq!(actual, &expected, "app handle bucket {bucket} mismatch");
        }
    }

    #[test]
    fn dispatch_export_csv_runs_async_off_ui_thread_and_emits_events() {
        let app = AppHandle::open_in_memory().expect("open in memory");
        let run_id = app.seed_sounding_demo_run(false).expect("seed");
        let mut rx = app.subscribe();

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ag-crawl-async-csv-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let out_path = dir.join("export.csv");

        app.dispatch(Command::ExportCsv {
            run_id,
            path: out_path.clone(),
        })
        .expect("dispatch ok");

        match rx.blocking_recv().expect("receive event") {
            AppEvent::CsvExported {
                run_id: ev_run,
                rows,
                path,
            } => {
                assert_eq!(ev_run, run_id);
                assert_eq!(rows, 20);
                assert_eq!(path, out_path);
            }
            other => panic!("expected CsvExported, got {other:?}"),
        }
        let csv = fs::read_to_string(&out_path).expect("read csv");
        assert!(csv.starts_with("url,final_url,status_code,depth,"));

        // Invalid path emits AppEvent::Error asynchronously without blocking or failing dispatch.
        let bad_path = dir.join("missing-parent-dir").join("out.csv");
        app.dispatch(Command::ExportCsv {
            run_id,
            path: bad_path,
        })
        .expect("dispatch bad path returns Ok immediately");
        match rx.blocking_recv().expect("receive error event") {
            AppEvent::Error { message } => {
                assert!(message.contains("CSV export failed"), "msg: {message}");
            }
            other => panic!("expected AppEvent::Error, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_crawl_validates_url_normalizes_scheme_and_emits_live_phase_events() {
        assert_eq!(
            normalize_start_url("example-media.test").expect("normalize bare host"),
            "https://example-media.test/"
        );
        assert!(normalize_start_url("   ").is_err());

        let app = AppHandle::open_in_memory().expect("open in memory");
        // Invalid URL fails before creating any crawl_runs row.
        assert!(app.start_crawl(CrawlConfig::new("   ")).is_err());
        assert!(app.list_runs().expect("runs").is_empty());

        let rx = app.subscribe_mpsc();
        let start = spawn_local_fixture_site();
        let mut cfg = CrawlConfig::new(&start);
        cfg.max_pages = 5;
        cfg.requests_per_second = 50.0;
        let run_id = app.start_crawl(cfg).expect("start crawl");

        let mut saw_started = false;
        let mut saw_robots_phase = false;
        let mut saw_crawling_phase = false;
        let mut saw_finalizing_phase = false;
        let mut saw_progress_with_status = false;
        let mut saw_finished = false;

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            let Ok(ev) = rx.recv_timeout(std::time::Duration::from_millis(250)) else {
                continue;
            };
            match ev {
                AppEvent::CrawlStarted {
                    run_id: rid,
                    max_pages,
                    ..
                } if rid == run_id => {
                    saw_started = true;
                    assert_eq!(max_pages, 5);
                }
                AppEvent::CrawlPhase {
                    run_id: rid, phase, ..
                } if rid == run_id => match phase {
                    CrawlPhase::FetchingRobots { .. } => saw_robots_phase = true,
                    CrawlPhase::CrawlingPages { .. } => saw_crawling_phase = true,
                    CrawlPhase::Finalizing => saw_finalizing_phase = true,
                    _ => {}
                },
                AppEvent::CrawlProgress {
                    run_id: rid,
                    status_code,
                    ..
                } if rid == run_id => {
                    if status_code.is_some() {
                        saw_progress_with_status = true;
                    }
                }
                AppEvent::CrawlFinished {
                    run_id: rid,
                    status,
                    ..
                } if rid == run_id => {
                    assert_eq!(status, "completed");
                    saw_finished = true;
                    break;
                }
                _ => {}
            }
        }

        assert!(saw_started, "expected CrawlStarted");
        assert!(saw_robots_phase, "expected FetchingRobots phase");
        assert!(saw_crawling_phase, "expected CrawlingPages phase");
        assert!(saw_finalizing_phase, "expected Finalizing phase");
        assert!(saw_progress_with_status, "expected CrawlProgress with status_code");
        assert!(saw_finished, "expected CrawlFinished");
        assert!(!app.active_state().running);
    }

    /// Local site with a home page that links to `/p0` to `/p19`. `extra` maps a path to a full
    /// HTTP answer.
    fn spawn_linked_site(extra: &'static [(&'static str, &'static str)]) -> String {
        let (addr_tx, addr_rx) = std_mpsc::channel();
        thread::spawn(move || {
            let rt = Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("fixture rt");
            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
                let addr = listener.local_addr().expect("addr");
                let _ = addr_tx.send(format!("http://{addr}/"));
                while let Ok((mut sock, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 2048];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                        let path = req.split_whitespace().nth(1).unwrap_or("/");
                        let known = extra.iter().find(|(p, _)| *p == path);
                        let answer = match (known, path) {
                            (Some((_, answer)), _) => (*answer).to_owned(),
                            (None, "/robots.txt" | "/sitemap.xml") => {
                                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_owned()
                            }
                            (None, _) => {
                                let links: String = (0..20)
                                    .map(|n| format!("<a href=\"/p{n}\">Page {n}</a>"))
                                    .collect();
                                format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
                                     Connection: close\r\n\r\n<title>{path}</title>{links}"
                                )
                            }
                        };
                        let _ = sock.write_all(answer.as_bytes()).await;
                        let _ = sock.shutdown().await;
                    });
                }
            });
        });
        addr_rx.recv().expect("fixture addr")
    }

    /// App with a database file and one SQL trigger that breaks some writes.
    struct BrokenStore {
        dir: PathBuf,
        app: AppHandle,
    }

    impl BrokenStore {
        fn new(name: &str, trigger: &str) -> Self {
            let dir = env::temp_dir().join(format!(
                "ag-crawl-store-{name}-{}-{}",
                std::process::id(),
                current_unix_ms()
            ));
            fs::create_dir_all(&dir).expect("temp dir");
            let db = dir.join("crawl.db");
            let app = AppHandle::open(&db).expect("app");
            rusqlite::Connection::open(&db)
                .expect("second connection")
                .execute_batch(&format!(
                    "CREATE TRIGGER broken BEFORE {trigger} BEGIN SELECT RAISE(ABORT, 'disk is full'); END;"
                ))
                .expect("trigger");
            Self { dir, app }
        }

        fn crawl(&self, start: &str) -> Result<i64, AppError> {
            self.app.run_crawl_blocking(fast_config(start))
        }

        fn stored_run(&self) -> RunRecord {
            self.app.list_runs().expect("runs").remove(0)
        }
    }

    impl Drop for BrokenStore {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn fast_config(start: &str) -> CrawlConfig {
        let mut cfg = CrawlConfig::new(start);
        cfg.requests_per_second = 200.0;
        cfg.max_pages = 50;
        cfg.discover_sitemaps = false;
        cfg
    }

    fn failure_message(result: Result<i64, AppError>) -> String {
        match result {
            Err(AppError::RunFailed { message, .. }) => message,
            other => panic!("the run must fail, got {other:?}"),
        }
    }

    #[test]
    fn run_stops_and_fails_when_pages_cannot_be_saved() {
        let broken = BrokenStore::new("pages", "INSERT ON pages");
        let mut events = broken.app.subscribe();
        let message = failure_message(broken.crawl(&spawn_linked_site(&[])));
        assert!(message.contains("disk is full"), "{message}");

        let run = broken.stored_run();
        assert_eq!(run.status, "failed");
        assert_eq!(run.pages_crawled, 0);
        assert!(run.finished_at_unix_ms.is_some());

        let active = broken.app.active_state();
        assert!(!active.running);
        assert_eq!(active.pages_crawled, 0, "unsaved pages are not crawled pages");
        assert_eq!(active.pages_failed, 3, "the run stops after three lost pages");
        assert_eq!(active.failure.as_deref(), Some(message.as_str()));

        let mut errors = Vec::new();
        let mut finished = Vec::new();
        while let Ok(event) = events.try_recv() {
            match event {
                AppEvent::Error { message } => errors.push(message),
                AppEvent::CrawlFinished {
                    pages_crawled,
                    status,
                    ..
                } => finished.push((pages_crawled, status)),
                _ => {}
            }
        }
        assert_eq!(errors, [message]);
        assert_eq!(finished, [(0, "failed".to_owned())]);
    }

    #[test]
    fn one_lost_page_marks_the_run_as_failed_but_keeps_the_other_pages() {
        let broken = BrokenStore::new("one", "INSERT ON pages WHEN NEW.url LIKE '%/p7'");
        let message = failure_message(broken.crawl(&spawn_linked_site(&[])));
        assert!(message.contains("Some results are missing"), "{message}");

        let run = broken.stored_run();
        assert_eq!(run.status, "failed");
        assert_eq!(run.pages_crawled, 20, "home page and 19 of 20 linked pages");
        let active = broken.app.active_state();
        assert_eq!((active.pages_crawled, active.pages_failed), (20, 1));
    }

    #[test]
    fn run_fails_when_a_failed_page_cannot_be_noted() {
        let broken = BrokenStore::new("failure", "UPDATE OF pages_failed ON crawl_runs");
        // An empty answer makes `/p3` fail.
        let message = failure_message(broken.crawl(&spawn_linked_site(&[("/p3", "")])));
        assert!(message.contains("disk is full"), "{message}");
        assert_eq!(broken.stored_run().status, "failed");
        assert_eq!(broken.app.active_state().pages_failed, 1);
    }

    #[test]
    fn run_that_cannot_be_closed_is_not_reported_as_completed() {
        let broken = BrokenStore::new(
            "finish",
            "UPDATE OF status ON crawl_runs WHEN NEW.status = 'completed'",
        );
        let message = failure_message(broken.crawl(&spawn_linked_site(&[])));
        assert!(message.contains("disk is full"), "{message}");
        assert_eq!(broken.stored_run().status, "failed");
    }

    #[test]
    fn run_ends_as_failed_when_the_store_lock_is_poisoned() {
        // The low request rate gives the test time to poison the lock during the crawl.
        let app = AppHandle::open_in_memory().expect("app");
        let events = app.subscribe_mpsc();
        let start = spawn_linked_site(&[]);
        let mut cfg = fast_config(&start);
        cfg.requests_per_second = 5.0;
        let run_id = app.start_crawl(cfg).expect("start");
        let inner = Arc::clone(&app.inner);
        thread::spawn(move || {
            let _store = inner.store.lock();
            panic!("poison the store lock for this test");
        })
        .join()
        .expect_err("the thread panics");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let status = loop {
            assert!(std::time::Instant::now() < deadline, "the run must end");
            if let Ok(AppEvent::CrawlFinished {
                run_id: id, status, ..
            }) = events.recv_timeout(std::time::Duration::from_millis(250))
            {
                assert_eq!(id, run_id);
                break status;
            }
        };
        assert_eq!(status, "failed");
        let failure = app.active_state().failure.expect("failure");
        assert!(failure.contains("lock poisoned"), "{failure}");
    }

    /// Run a crawl that must fail, while `disturb` runs on another thread after the first page.
    ///
    /// Only one page is lost. A database that is down would also stop the crawl, and that needs
    /// the `cancel_tx` lock.
    fn fail_while(name: &str, disturb: fn(&Inner)) -> String {
        let broken = BrokenStore::new(name, "INSERT ON pages WHEN NEW.url LIKE '%/p1'");
        let events = broken.app.subscribe_mpsc();
        let inner = Arc::clone(&broken.app.inner);
        let other = thread::spawn(move || {
            while !matches!(
                events.recv().expect("the crawl must reach a page"),
                AppEvent::CrawlProgress { .. }
            ) {}
            disturb(&inner);
        });
        // The low request rate gives the other thread time to act during the crawl.
        let mut cfg = fast_config(&spawn_linked_site(&[]));
        cfg.requests_per_second = 5.0;
        cfg.max_pages = 4;
        let message = failure_message(broken.app.run_crawl_blocking(cfg));
        // One caller panics on purpose, to poison a lock.
        let _ = other.join();
        message
    }

    #[test]
    fn blocking_crawl_reports_a_failure_when_the_active_state_is_unusable() {
        let message = fail_while("poisoned", |inner| {
            let _active = inner.active.lock();
            panic!("poison the active state lock for this test");
        });
        assert!(message.contains("disk is full"), "{message}");

        let message = fail_while("overlap", |inner| {
            // The worker needs this lock between the state update and the finish event.
            let _hold = inner.cancel_tx.lock().expect("lock");
            for _ in 0..2_000 {
                let mut active = inner.active.lock().expect("lock");
                if !active.running {
                    *active = ActiveCrawlState {
                        run_id: Some(999),
                        running: true,
                        ..ActiveCrawlState::default()
                    };
                    return;
                }
                drop(active);
                thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("the run must end");
        });
        assert!(message.contains("disk is full"), "{message}");
    }

    #[test]
    fn stored_status_decides_when_the_finish_event_is_lost() {
        let app = AppHandle::open_in_memory().expect("app");
        let end = |status: Option<&str>| {
            let store = app.inner.store.lock().expect("lock");
            let run_id = store.create_run("https://site.test/").expect("run");
            if let Some(status) = status {
                store.finish_run(run_id, status).expect("finish");
            }
            drop(store);
            app.stored_end_status(run_id)
                .expect("status")
                .map(|status| blocking_run_result(run_id, &status, None).is_ok())
        };
        assert_eq!(end(None), None, "an open run has no result yet");
        assert_eq!(end(Some("failed")), Some(false));
        assert_eq!(end(Some("completed")), Some(true));
        assert_eq!(end(Some("cancelled")), Some(true));
    }

    #[test]
    fn a_good_run_has_no_failure_and_clears_the_old_one() {
        let app = AppHandle::open_in_memory().expect("app");
        app.inner.active.lock().expect("lock").failure = Some("old".into());
        let run_id = app
            .run_crawl_blocking(fast_config(&spawn_linked_site(&[])))
            .expect("crawl");
        let active = app.active_state();
        assert_eq!(active.run_id, Some(run_id));
        assert_eq!(active.failure, None);
        assert!(active.warnings.is_empty());
        assert_eq!(app.list_runs().expect("runs")[0].status, "completed");
    }

    #[test]
    fn unavailable_robots_file_reaches_the_client_as_a_warning() {
        const DOWN: &str = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n";
        let app = AppHandle::open_in_memory().expect("app");
        let mut events = app.subscribe();
        let start = spawn_linked_site(&[("/robots.txt", DOWN)]);
        app.run_crawl_blocking(fast_config(&start)).expect("crawl");

        let active = app.active_state();
        assert_eq!((active.pages_crawled, active.pages_failed), (0, 1));
        assert_eq!(active.warnings.len(), 1);
        assert!(active.warnings[0].contains("HTTP 503"));
        let mut sent = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let AppEvent::Warning { message } = event {
                sent.push(message);
            }
        }
        assert_eq!(sent, active.warnings);
    }

    #[test]
    fn cloud_sync_sends_no_html_of_pages_that_left_the_site() {
        let app = AppHandle::open_in_memory().expect("app");
        let run_id = {
            let mut store = app.inner.store.lock().expect("lock");
            let run_id = store.create_run("https://example-shop.test/").expect("run");
            for (path, final_url) in [
                ("/", "https://example-shop.test/"),
                ("/www", "https://www.example-shop.test/www"),
                ("/partner", "https://partner.test/landing"),
                ("/inside", "http://192.168.1.1/admin"),
            ] {
                let mut page = demo_page(
                    path,
                    200,
                    0,
                    Some("Page"),
                    10,
                    0,
                    0,
                    0,
                    Vec::new(),
                    Vec::new(),
                );
                page.final_url = final_url.into();
                store.record_page(run_id, &page).expect("page");
            }
            run_id
        };
        let transport = MockTransport::new(10, Vec::new(), Vec::new());
        let sync = app
            .sync_run_to_cloud(run_id, "site-9", &transport)
            .expect("sync");
        assert_eq!(sync.pages_uploaded, 4, "the redirect details are still sent");

        let state = transport.state.lock().expect("lock");
        let sent: Vec<(&str, bool, bool)> = state.batches[0]
            .2
            .iter()
            .map(|p| {
                (
                    p.final_url.as_str(),
                    p.raw_html_gzip_base64.is_some(),
                    p.raw_html_sha256.is_some(),
                )
            })
            .collect();
        assert_eq!(
            sent,
            [
                ("https://example-shop.test/", true, true),
                ("https://www.example-shop.test/www", true, true),
                ("https://partner.test/landing", false, false),
                ("http://192.168.1.1/admin", false, false),
            ]
        );
    }

    #[test]
    fn org_slice_sends_no_html_of_pages_that_left_the_site() {
        // `localhost` and `127.0.0.1` are the same machine, but two different hosts.
        let other = spawn_linked_site(&[]).replace("127.0.0.1", "localhost");
        let redirect: &'static str = Box::leak(
            format!("HTTP/1.1 302 Found\r\nLocation: {other}\r\nContent-Length: 0\r\n\r\n")
                .into_boxed_str(),
        );
        let start = spawn_linked_site(Box::leak(Box::new([("/out", redirect)])));
        let transport = MockTransport::new(
            10,
            Vec::new(),
            vec![CrawlSliceLease {
                slice_id: "slice-1".into(),
                crawl_id: "crawl-1".into(),
                website_id: "site-9".into(),
                seed_urls: vec![format!("{start}in"), format!("{start}out")],
                max_rps: 100.0,
                lease_expires_at_unix_ms: 1_900_000_000_000,
            }],
        );
        let app = AppHandle::open_in_memory().expect("app");
        let result = run_local_slice(&app, "node", &transport)
            .expect("slice")
            .expect("claimed");
        assert_eq!(result.pages_uploaded, 2);

        let state = transport.state.lock().expect("lock");
        let has_html = |suffix: &str| {
            state.batches[0]
                .2
                .iter()
                .find(|p| p.url.ends_with(suffix))
                .expect("page sent")
                .raw_html_gzip_base64
                .is_some()
        };
        assert!(has_html("/in"));
        assert!(!has_html("/out"));
    }

    #[test]
    fn previous_run_is_the_newest_older_run_of_the_same_site() {
        let run = |id: i64, start_url: &str, pages_crawled: usize| RunRecord {
            id,
            start_url: start_url.into(),
            status: "completed".into(),
            started_at_unix_ms: id,
            finished_at_unix_ms: Some(id),
            pages_crawled,
            pages_failed: 0,
        };
        let runs = [
            run(7, "https://a.test/", 5),
            run(6, "https://a.test/", 0),
            run(5, "https://b.test/", 5),
            run(3, "a.test", 5),
            run(2, "https://a.test/", 5),
            run(1, "https://b.test/", 5),
        ];
        assert_eq!(previous_run_of_same_site(&runs, 7), Some(3));
        assert_eq!(previous_run_of_same_site(&runs, 5), Some(1));
        assert_eq!(previous_run_of_same_site(&runs, 3), Some(2));
        assert_eq!(previous_run_of_same_site(&runs, 2), None);
        assert_eq!(previous_run_of_same_site(&runs, 99), None);
    }
}
