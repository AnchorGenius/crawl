//! AnchorGenius Crawl native GPU client ("The Sounding Desk") built on OpenCode Rune.
//!
//! Strictly a replaceable presentation shell: every crawl, sounding report, template cluster,
//! root-cause fold, query, verify loop, diff, export, cloud sync, and theme token flows through
//! `crawl_app_api`. Swapping Rune for GPUI touches zero core code.
//!
//! Headless debug snapshot examples:
//!   cargo run --manifest-path clients/rune/Cargo.toml -- --scene seeded --snap target/sounding.png
//!   cargo run --manifest-path clients/rune/Cargo.toml -- --scene connected-dark --snap target/sounding-dark.png
//!   cargo run --manifest-path clients/rune/Cargo.toml -- --scene cutaway --snap target/cutaway.png
//!   cargo run --manifest-path clients/rune/Cargo.toml -- --scene config --snap target/config.png

#![cfg_attr(
    all(target_os = "windows", not(debug_assertions), not(test)),
    windows_subsystem = "windows"
)]
#![forbid(unsafe_code)]

mod canvas;
mod content_view;
mod crawl_progress;
mod export_ui;
mod hubs;
mod mascot;
mod page_detail;
mod panels;
mod schema_view;
mod table_ui;
mod theme;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use crawl_app_api::{
    APP_VERSION, ActivityLevel, ActivityLog, AppChannel, AppEvent, AppHandle, BridgeSimulation,
    CalloutAction, ChartExportKind, CloudSyncConfig, Command, ContentAnalysis, CorridorLinkSample,
    CrawlConfig, CrawlHub, CrawlPhase, CrawlPreset, ExportFormat, ExportSheet, InkwakePalette,
    IssueSeverity, LEDGER_EXPORT_LIMIT, LinkStatusInfo, OpenHint, OutliersKind,
    PageComparisonDelta, PageHistoryReport, PageInspectorData, PageQuery, PageRow, PageSection,
    PageSlice, PaneSlot, PathHop, PlatformInstallKind, ReleaseInfo, ReportExportResult,
    ReportOptions, ReportRequest, ReportTarget, RunRecord, RunSilhouette, SamplePageSummary,
    SortColumn, SoundingReport, StatusFilter, StructuredDataAnalysis, TableViewSpec,
    TemplateContentBlueprint, TemplatePageOutlier, TemplateSchemaBlueprint,
    TemplateSectionConsensus, UpdateStatus, VerifyReport, WorkspaceRoute, WorkspaceState,
    apply_table_view, classify_url_template, detect_chrome_binary, is_allowed_release_url,
    is_pdf_export_available, previous_run_of_same_site, sheet_url_ledger, short_host_label,
    ttfb_bucket_bounds,
};
use rune::{App, AppSpec, Cx, El, Key, KeyEvent, TextEdit, Tx, col, el, row, spacer};

use crate::theme::{ViewportLayout, pane_scroll_key, rgba, vscroll_keyed, with_alpha};

/// Strict cross-platform filename segment sanitizer (ASCII allowlist only).
/// Strips path separators, Windows reserved characters (`?`, `*`, `:`, `"`, `<`, `>`, `|`),
/// shell metacharacters (`&`, `%`, `!`, `^`), traversal (`..`), and Windows reserved device names.
fn sanitize_filename_segment(raw: &str, max_len: usize, fallback: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len().min(max_len));
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' {
            cleaned.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            cleaned.push('-');
            prev_dash = true;
        }
    }
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "-");
    }
    while cleaned.contains("--") {
        cleaned = cleaned.replace("--", "-");
    }
    let trimmed = cleaned.trim_matches(['-', '.', '_']);
    let capped = if trimmed.len() > max_len {
        trimmed[..max_len].trim_end_matches(['-', '.', '_'])
    } else {
        trimmed
    };
    if capped.is_empty() || is_windows_reserved_device_name(capped) {
        fallback.to_owned()
    } else {
        capped.to_owned()
    }
}

fn is_windows_reserved_device_name(segment: &str) -> bool {
    let base = segment.split('.').next().unwrap_or(segment);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Ensures a file path passed to Unix `open`/`xdg-open` is canonicalized when possible
/// and never begins with `-` (which could be misinterpreted as a CLI option flag).
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn safe_external_open_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    if path
        .to_str()
        .is_some_and(|s| s.starts_with('-'))
    {
        return PathBuf::from(".").join(path);
    }
    path.to_path_buf()
}

#[derive(Clone, Debug)]
pub struct CachedPageDetail {
    pub inspector: PageInspectorData,
    pub shortest_path: Vec<PathHop>,
    pub history: PageHistoryReport,
    pub content: Option<ContentAnalysis>,
    pub structured: Option<StructuredDataAnalysis>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TemplateSortCol {
    #[default]
    Pages,
    Health,
    Depth,
    Ttfb,
    Words,
    Issues,
    Schema,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutliersHubMode {
    #[default]
    Slow,
    Deep,
    Broken,
    Redirects,
    Thin,
    MissingAlt,
}

#[derive(Clone, Debug)]
enum PendingExportJob {
    Chart {
        run_id: i64,
        kind: ChartExportKind,
        view: TableViewSpec,
        format: ExportFormat,
    },
    Report {
        run_id: i64,
        req: ReportRequest,
        format: ExportFormat,
        opts: ReportOptions,
    },
}

#[derive(Clone, Debug)]
struct ExportPickOutcome {
    job: PendingExportJob,
    path: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SchemaEntityFilter {
    #[default]
    All,
    IssuesOnly,
    JsonLd,
    Microdata,
    Rdfa,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutlinkFilter {
    #[default]
    All,
    Redirects,
    Broken,
    Internal,
    External,
    Unchecked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpticalLens {
    #[default]
    Structure,
    Hydration,
    Flow,
    Demand,
    Bridges,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutlierTab {
    #[default]
    Slowest,
    DeepOrUnlinked,
    Problems,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnlockIntent {
    #[default]
    General,
    GscClicks,
    SemanticLinks,
    AskMcp,
}

impl UnlockIntent {
    pub fn title(self) -> &'static str {
        match self {
            Self::General => "Connect & Sync to AnchorGenius Cloud",
            Self::GscClicks => "Overlay 28-Day GSC Clicks",
            Self::SemanticLinks => "Find Semantic Section Links",
            Self::AskMcp => "Ask in Claude & ChatGPT (Cloud MCP)",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::General => "Uploads compressed raw HTML snapshots, reads their sections, and unlocks the Demand lens and Cloud MCP.",
            Self::GscClicks => "Connect your workspace to morph template widths by 28-day Search Console clicks and rank root causes by traffic at risk.",
            Self::SemanticLinks => "Uploads compressed raw HTML with zero fetch credits so AnchorGenius strips boilerplate and suggests editorial link bridges.",
            Self::AskMcp => "Sync this crawl to AnchorGenius Cloud so Claude or ChatGPT can query live root causes, link corridors, and GSC truth via Cloud MCP.",
        }
    }
}

pub struct State {
    pub app: AppHandle,
    events_rx: Receiver<AppEvent>,
    pub dark: bool,
    pub show_mascot: bool,
    pub mascot_gallery_preview: bool,
    pub chrome_available: bool,
    pub cold_start_mode: bool,
    pub url_input: TextEdit,
    pub search_input: TextEdit,
    last_search: String,

    // Conservative Crawl Profile + Config Modal state
    pub crawl_config: CrawlConfig,
    pub config_modal_open: bool,
    pub cfg_rps_input: TextEdit,
    pub cfg_workers_input: TextEdit,
    pub cfg_max_pages_input: TextEdit,
    pub cfg_max_depth_input: TextEdit,
    pub cfg_weir_input: TextEdit,

    // Runs & Living Timeline
    pub runs: Vec<RunRecord>,
    pub silhouettes: Vec<RunSilhouette>,
    pub active_run_id: Option<i64>,
    pub compare_prev_run: bool,

    // Sounding Desk model
    pub sounding: SoundingReport,
    pub lens: OpticalLens,
    pub hydration_wipe: f32,
    pub selected_cause_id: Option<String>,
    pub sample_scrub_idx: usize,
    pub bridge_sim: Option<BridgeSimulation>,
    pub outlier_tab: OutlierTab,

    // Pure Workspace Navigation Engine (Structural Hierarchy, Tabs, Split View) + Page Cache
    pub workspace: WorkspaceState,
    pub page_cache: HashMap<i64, CachedPageDetail>,
    pub detail_show_all_tech: bool,
    pub expanded_callouts: HashSet<usize>,
    pub expanded_content_sections: HashSet<usize>,
    pub content_links_only: bool,
    pub template_blueprints: HashMap<String, TemplateContentBlueprint>,
    pub template_schema_blueprints: HashMap<String, TemplateSchemaBlueprint>,
    pub schema_filter: SchemaEntityFilter,
    pub schema_expand_all: bool,
    pub schema_toggled_entities: HashSet<String>,
    pub schema_toggled_blocks: HashSet<usize>,
    pub outlink_filter: OutlinkFilter,
    pub link_probe_in_progress: bool,
    link_probe_rx: Option<Receiver<(i64, Result<usize, String>)>>,

    // Live 5-URL Verify state
    pub verify_in_progress: bool,
    pub last_verify: Option<VerifyReport>,

    // Pull-Up Scoped Virtualized Ledger (Zoom Level 3)
    pub ledger_open: bool,
    pub ledger_template_scope: Option<String>,
    pub ledger_issue_scope: Option<String>,
    pub ledger_min_ttfb_ms: Option<u64>,
    pub ledger_max_ttfb_ms: Option<u64>,
    pub filter: StatusFilter,
    pub sort: SortColumn,
    pub descending: bool,
    pub slice: PageSlice,
    pub rows_version: u64,
    pub selected_page_id: Option<i64>,

    // Cloud Connect Modal
    pub connect_modal_open: bool,
    pub connect_intent: UnlockIntent,
    pub sync_in_progress: bool,
    pub cloud_url_input: TextEdit,
    pub cloud_website_input: TextEdit,
    pub cloud_org_input: TextEdit,
    pub cloud_token_input: TextEdit,

    // Settings Modal, Export Modal, Status Area & Non-Blocking Pickers
    pub settings_modal_open: bool,
    pub export_modal_open: bool,
    pub export_report_format: ExportFormat,
    pub export_report_req: ReportRequest,
    pub export_report_watermark: bool,
    pub export_in_progress: bool,
    pub pdf_available: bool,
    pub last_export_path: Option<PathBuf>,
    export_pick_tx: Sender<ExportPickOutcome>,
    export_pick_rx: Receiver<ExportPickOutcome>,
    pub export_picker_open: bool,
    export_done_tx: Sender<Result<ReportExportResult, String>>,
    export_done_rx: Receiver<Result<ReportExportResult, String>>,

    // Level-1 Drill-Down Hub State
    pub hub_arch_depth: Option<usize>,
    pub hub_arch_template: Option<String>,
    pub hub_arch_pages: Vec<SamplePageSummary>,
    pub hub_templates_sort: TemplateSortCol,
    pub hub_templates_desc: bool,
    pub hub_issues_severity: Option<IssueSeverity>,
    pub hub_outliers_mode: OutliersHubMode,
    pub hub_outliers_rows: Vec<PageRow>,
    pub hub_outliers_total: usize,
    pub hub_signals_corridor: Option<(String, String)>,
    pub hub_signals_corridor_links: Vec<CorridorLinkSample>,

    // Per-table Visual Sort & Cell-Value Filter State (shared 1:1 with exports)
    pub table_views: HashMap<String, TableViewSpec>,
    pub table_view_version: u64,
    pub table_filter_modal: Option<table_ui::ActiveTableFilterModal>,
    pub ledger_filtered_indices: Vec<usize>,
    ledger_filter_sig: (u64, u64),

    pub activity: ActivityLog,
    pub activity_drawer_open: bool,
    csv_pick_tx: Sender<(i64, Option<PathBuf>)>,
    csv_pick_rx: Receiver<(i64, Option<PathBuf>)>,
    pub csv_picker_open: bool,

    pub running: bool,
    pub live_crawl: crawl_progress::LiveCrawlTelemetry,
    pub live_clock_secs: f64,
    last_live_tick_secs: f64,
    last_active_sync_secs: f64,
    pub update_status: UpdateStatus,
    last_update_poll_secs: f64,
    last_update_sync_secs: f64,
    announced_update_version: Option<String>,
    pub last_opened_release_url: Option<String>,
    pub status_line: String,
    pub error_line: Option<String>,
}

impl State {
    fn new(app: AppHandle) -> Self {
        let events_rx = app.subscribe_mpsc();
        let update_status = app.update_status();

        let crawl_config = CrawlConfig::new("https://example.com");

        let mut url_input = TextEdit::default();
        url_input.replace_text("https://example.com");

        let mut cloud_url_input = TextEdit::default();
        cloud_url_input.replace_text("https://anchorgenius.com");

        let mut cloud_website_input = TextEdit::default();
        cloud_website_input.replace_text("1");

        let mut cloud_org_input = TextEdit::default();
        cloud_org_input.replace_text("my-workspace");

        let chrome_available = detect_chrome_binary().is_some();
        let (csv_pick_tx, csv_pick_rx) = mpsc::channel();
        let (export_pick_tx, export_pick_rx) = mpsc::channel();
        let (export_done_tx, export_done_rx) = mpsc::channel();
        let mut activity = ActivityLog::new();
        activity.push(
            ActivityLevel::Info,
            "Ready · Safe crawl defaults active (1.5 req/s, 2 workers, 250 pages).",
            None,
        );

        let mut state = Self {
            app,
            events_rx,
            dark: false,
            show_mascot: true,
            mascot_gallery_preview: false,
            chrome_available,
            cold_start_mode: true,
            url_input,
            search_input: TextEdit::default(),
            last_search: String::new(),
            crawl_config,
            config_modal_open: false,
            cfg_rps_input: TextEdit::default(),
            cfg_workers_input: TextEdit::default(),
            cfg_max_pages_input: TextEdit::default(),
            cfg_max_depth_input: TextEdit::default(),
            cfg_weir_input: TextEdit::default(),
            runs: Vec::new(),
            silhouettes: Vec::new(),
            active_run_id: None,
            compare_prev_run: false,
            sounding: SoundingReport::default(),
            lens: OpticalLens::Structure,
            hydration_wipe: 0.50,
            selected_cause_id: None,
            sample_scrub_idx: 0,
            bridge_sim: None,
            outlier_tab: OutlierTab::Slowest,
            workspace: WorkspaceState::new(),
            page_cache: HashMap::new(),
            detail_show_all_tech: false,
            expanded_callouts: HashSet::new(),
            expanded_content_sections: HashSet::new(),
            content_links_only: false,
            template_blueprints: HashMap::new(),
            template_schema_blueprints: HashMap::new(),
            schema_filter: SchemaEntityFilter::All,
            schema_expand_all: false,
            schema_toggled_entities: HashSet::new(),
            schema_toggled_blocks: HashSet::new(),
            outlink_filter: OutlinkFilter::All,
            link_probe_in_progress: false,
            link_probe_rx: None,
            verify_in_progress: false,
            last_verify: None,
            ledger_open: false,
            ledger_template_scope: None,
            ledger_issue_scope: None,
            ledger_min_ttfb_ms: None,
            ledger_max_ttfb_ms: None,
            filter: StatusFilter::All,
            sort: SortColumn::Id,
            descending: false,
            slice: PageSlice {
                total_matching: 0,
                offset: 0,
                rows: Vec::new(),
            },
            rows_version: 0,
            selected_page_id: None,
            connect_modal_open: false,
            connect_intent: UnlockIntent::General,
            sync_in_progress: false,
            cloud_url_input,
            cloud_website_input,
            cloud_org_input,
            cloud_token_input: TextEdit::default(),
            settings_modal_open: false,
            export_modal_open: false,
            export_report_format: ExportFormat::Html,
            export_report_req: ReportRequest::site(),
            export_report_watermark: true,
            export_in_progress: false,
            pdf_available: is_pdf_export_available(),
            last_export_path: None,
            export_pick_tx,
            export_pick_rx,
            export_picker_open: false,
            export_done_tx,
            export_done_rx,
            hub_arch_depth: None,
            hub_arch_template: None,
            hub_arch_pages: Vec::new(),
            hub_templates_sort: TemplateSortCol::Pages,
            hub_templates_desc: true,
            hub_issues_severity: None,
            hub_outliers_mode: OutliersHubMode::Slow,
            hub_outliers_rows: Vec::new(),
            hub_outliers_total: 0,
            hub_signals_corridor: None,
            hub_signals_corridor_links: Vec::new(),
            table_views: HashMap::new(),
            table_view_version: 0,
            table_filter_modal: None,
            ledger_filtered_indices: Vec::new(),
            ledger_filter_sig: (u64::MAX, u64::MAX),
            activity,
            activity_drawer_open: false,
            csv_pick_tx,
            csv_pick_rx,
            csv_picker_open: false,
            running: false,
            live_crawl: crawl_progress::LiveCrawlTelemetry::default(),
            live_clock_secs: 0.0,
            last_live_tick_secs: 0.0,
            last_active_sync_secs: 0.0,
            update_status,
            last_update_poll_secs: 0.0,
            last_update_sync_secs: 0.0,
            announced_update_version: None,
            last_opened_release_url: None,
            status_line: "Ready · Safe crawl defaults active.".into(),
            error_line: None,
        };

        state.sync_config_inputs();
        state.reload_runs_and_view();
        if state.active_run_id.is_some() {
            state.cold_start_mode = false;
        }
        state
    }

    fn interactive_default() -> Self {
        let extra = rune::extra_args();
        if extra.iter().any(|a| a == "--demo-schema-dark") {
            return Self::seeded_schema_demo(true);
        }
        if extra.iter().any(|a| a == "--demo-schema") {
            return Self::seeded_schema_demo(false);
        }
        if extra.iter().any(|a| a == "--demo-content-dark") {
            return Self::seeded_page_content(true);
        }
        if extra.iter().any(|a| a == "--demo-content") {
            return Self::seeded_page_content(false);
        }
        // When Rune runs `--scene` / `--snap` tooling, it replaces state right after `init`;
        // stay purely in-memory so tooling never opens the host DB or triggers network calls.
        if std::env::args().any(|a| {
            a == "--scene"
                || a.starts_with("--scene=")
                || a == "--snap"
                || a.starts_with("--snap=")
        }) {
            return Self::empty();
        }
        let app = AppHandle::open_default()
            .or_else(|_| AppHandle::open_in_memory())
            .expect("crawl app handle");
        Self::new(app)
    }

    fn demo_next_version() -> String {
        let mut parts = APP_VERSION.split('.');
        let major = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(4);
        format!("{major}.{}.0", minor + 1)
    }

    fn seeded_update_banner(dark: bool, dev_channel: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        let next_ver = Self::demo_next_version();
        let next_tag = format!("v{next_ver}");
        let status = UpdateStatus {
            current_version: APP_VERSION.to_owned(),
            channel: if dev_channel {
                AppChannel::Dev
            } else {
                AppChannel::Release
            },
            platform: PlatformInstallKind::WindowsX86_64,
            auto_check_enabled: true,
            checking: false,
            last_checked_unix_ms: Some(1_766_900_000_000),
            available_release: Some(ReleaseInfo {
                tag_name: next_tag.clone(),
                version: next_ver.clone(),
                release_url: format!(
                    "https://github.com/AnchorGenius/crawl/releases/tag/{next_tag}"
                ),
                download_url: format!(
                    "https://github.com/AnchorGenius/crawl/releases/download/{next_tag}/AnchorGenius-Crawl-{next_ver}-x86_64-setup.exe"
                ),
                download_label: "Download Installer".into(),
                published_at: Some("2026-12-28T10:00:00Z".into()),
                highlights: Some(
                    "Adds automatic desktop update alerts and Dev launcher isolation.".into(),
                ),
            }),
            dismissed_version: None,
            last_error: None,
        };
        s.app.seed_update_status_for_demo(status.clone());
        s.update_status = status;
        s
    }

    fn seeded_sounding(dark: bool, connected: bool) -> Self {
        let app = AppHandle::open_in_memory().expect("in-memory app");
        let run_id = app
            .seed_sounding_demo_run(connected)
            .expect("seed sounding demo");
        let mut s = Self::new(app);
        s.dark = dark;
        s.cold_start_mode = false;
        s.active_run_id = Some(run_id);
        s.url_input.replace_text("https://example-shop.test/");
        if connected {
            s.lens = OpticalLens::Demand;
            s.record_activity(
                ActivityLevel::Success,
                "Synced to AnchorGenius Cloud (0 fetch credits). Demand lens is on.",
                Some("Workspace: example-shop (pro)".into()),
            );
        } else {
            s.record_activity(
                ActivityLevel::Success,
                "Crawl Run #1 finished: 20 URLs mapped into 6 templates.",
                Some("https://example-shop.test/".into()),
            );
        }
        s.activity.mark_seen();
        s.reload_runs_and_view();
        s
    }

    fn seeded_activity_drawer(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.record_activity(
            ActivityLevel::Info,
            "Crawl speed preset set to Safe (1.5 req/s, 2 workers).",
            None,
        );
        s.record_activity(
            ActivityLevel::Success,
            "Verify complete: 5/5 sample URLs checked live.",
            Some("4 fixed, 1 still failing (canonical_mismatch)".into()),
        );
        s.record_activity(
            ActivityLevel::Success,
            "Exported 20 rows to CSV.",
            Some("~/Downloads/anchorgenius-example-shop.test-run-1.csv".into()),
        );
        s.activity_drawer_open = true;
        s.activity.mark_seen();
        s
    }

    fn seeded_settings(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.settings_modal_open = true;
        s
    }

    fn seeded_multi_run_history(dark: bool) -> Self {
        let app = AppHandle::open_in_memory().expect("in-memory app");
        let latest_run = app
            .seed_multi_run_history_demo()
            .expect("seed 5-run history demo");
        let mut s = Self::new(app);
        s.dark = dark;
        s.cold_start_mode = false;
        s.active_run_id = Some(latest_run);
        s.url_input.replace_text("https://example-shop.test/");
        s.record_activity(
            ActivityLevel::Success,
            format!("Loaded Run #{latest_run} (5 crawls tracked for example-shop.test)."),
            None,
        );
        s.activity.mark_seen();
        s.reload_runs_and_view();
        s
    }

    fn seeded_page_history(dark: bool, section: PageSection) -> Self {
        let mut s = Self::seeded_multi_run_history(dark);
        if let Some(target) = s
            .slice
            .rows
            .iter()
            .find(|r| r.url.contains("/products/trail-runner-v4"))
            .or_else(|| s.slice.rows.first())
            .map(|r| r.id)
        {
            s.open_page_in_pane(PaneSlot::Primary, target, OpenHint::Auto);
            s.set_page_section_in_pane(PaneSlot::Primary, section);
        }
        s
    }

    fn seeded_split_compare_runs(dark: bool) -> Self {
        let mut s = Self::seeded_page_history(dark, PageSection::Overview);
        let first_snap_pid = s
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id)
            .and_then(|pid| s.page_cache.get(&pid))
            .and_then(|c| c.history.snapshots.first().map(|sn| sn.page_id));
        if let Some(old_pid) = first_snap_pid {
            s.open_page_in_pane(PaneSlot::Primary, old_pid, OpenHint::InSplit);
        }
        s
    }

    fn seeded_cutaway(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.open_template_in_pane(PaneSlot::Primary, "/products/*".into(), OpenHint::Auto);
        s
    }

    fn seeded_page_content(dark: bool) -> Self {
        let mut s = Self::seeded_page_detail(dark, true);
        s.set_page_section_in_pane(PaneSlot::Primary, PageSection::Content);
        if let Some(pid) = s
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id)
            && let Some(cached) = s.page_cache.get_mut(&pid)
            && cached
                .content
                .as_ref()
                .is_none_or(|c| !c.has_source_html)
        {
            let url = cached.inspector.row.url.clone();
            cached.content = Some(ContentAnalysis::demo_sample(&url));
        }
        s
    }

    fn seeded_schema_demo(dark: bool) -> Self {
        let mut s = Self::seeded_page_detail(dark, true);
        s.set_page_section_in_pane(PaneSlot::Primary, PageSection::Schema);
        if let Some(pid) = s
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id)
            && let Some(cached) = s.page_cache.get_mut(&pid)
            && cached
                .structured
                .as_ref()
                .is_none_or(|sd| !sd.has_source_html)
        {
            let url = cached.inspector.row.url.clone();
            cached.structured = Some(StructuredDataAnalysis::demo_sample(&url));
        }
        s
    }

    fn seeded_cutaway_schema(dark: bool) -> Self {
        let mut s = Self::seeded_healthy_skewed(dark);
        s.open_template_in_pane(PaneSlot::Primary, "/software/*".into(), OpenHint::Auto);
        s
    }

    fn seeded_cutaway_blueprint(dark: bool) -> Self {
        let mut s = Self::seeded_cutaway(dark);
        let tpl_id = "/products/*".to_owned();
        if s.template_blueprints
            .get(&tpl_id)
            .is_some_and(|bp| bp.analyzed_pages > 0)
        {
            return s;
        }
        let sample_pages: Vec<(i64, String)> = s
            .sounding
            .templates
            .iter()
            .find(|t| t.id == tpl_id)
            .map(|t| {
                t.sample_pages
                    .iter()
                    .map(|sp| (sp.page_id, sp.url.clone()))
                    .collect()
            })
            .unwrap_or_default();

        let (p1_id, p1_url) = sample_pages
            .first()
            .cloned()
            .or_else(|| s.slice.rows.first().map(|r| (r.id, r.url.clone())))
            .unwrap_or((1, "https://example-shop.test/products/trail-runner-v4".into()));
        let (p2_id, p2_url) = sample_pages
            .get(1)
            .cloned()
            .or_else(|| s.slice.rows.get(1).map(|r| (r.id, r.url.clone())))
            .unwrap_or((2, "https://example-shop.test/products/alpine-pack-28l".into()));

        let bp = TemplateContentBlueprint {
            template_id: tpl_id.clone(),
            analyzed_pages: 8,
            median_body_words: 790,
            median_signal_ratio_pct: 78,
            median_flesch: 64.2,
            consensus_headings: vec![
                TemplateSectionConsensus {
                    normalized_heading: "overview & specs".into(),
                    display_heading: "Overview & Specs".into(),
                    level: 2,
                    present_pages: 8,
                    total_pages: 8,
                    coverage_pct: 100,
                    avg_words: 210,
                },
                TemplateSectionConsensus {
                    normalized_heading: "key features".into(),
                    display_heading: "Key Features".into(),
                    level: 2,
                    present_pages: 7,
                    total_pages: 8,
                    coverage_pct: 88,
                    avg_words: 245,
                },
                TemplateSectionConsensus {
                    normalized_heading: "sizing & fit guide".into(),
                    display_heading: "Sizing & Fit Guide".into(),
                    level: 2,
                    present_pages: 6,
                    total_pages: 8,
                    coverage_pct: 75,
                    avg_words: 190,
                },
                TemplateSectionConsensus {
                    normalized_heading: "pricing & license".into(),
                    display_heading: "Pricing & License".into(),
                    level: 2,
                    present_pages: 6,
                    total_pages: 8,
                    coverage_pct: 75,
                    avg_words: 145,
                },
            ],
            outliers: vec![
                TemplatePageOutlier {
                    page_id: p1_id,
                    url: p1_url,
                    body_words: 410,
                    signal_ratio_pct: 66,
                    missing_headings: vec!["Pricing & License".into()],
                },
                TemplatePageOutlier {
                    page_id: p2_id,
                    url: p2_url,
                    body_words: 285,
                    signal_ratio_pct: 52,
                    missing_headings: vec![
                        "Sizing & Fit Guide".into(),
                        "Pricing & License".into(),
                    ],
                },
            ],
        };
        s.template_blueprints.insert(tpl_id, bp);
        s
    }

    fn seeded_ledger(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, true);
        s.open_scoped_ledger(Some("/products/*".into()), Some("canonical_mismatch".into()));
        s
    }

    fn seeded_config(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.open_config_modal();
        s
    }

    fn seeded_hydration(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.lens = OpticalLens::Hydration;
        s.hydration_wipe = 0.54;
        s
    }

    fn seeded_flow(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.lens = OpticalLens::Flow;
        s
    }

    fn seeded_healthy_skewed(dark: bool) -> Self {
        let app = AppHandle::open_in_memory().expect("in-memory app");
        let run_id = app
            .seed_healthy_skewed_demo_run()
            .expect("seed healthy skewed demo");
        let mut s = Self::new(app);
        s.dark = dark;
        s.cold_start_mode = false;
        s.active_run_id = Some(run_id);
        s.url_input.replace_text("https://example-catalog.test/");
        s.status_line = "Healthy crawl: 118 URLs mapped into 5 templates via true BFS click depth.".into();
        s.reload_runs_and_view();
        s
    }

    fn seeded_page_detail(dark: bool, connected: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, connected);
        if let Some(target) = s
            .slice
            .rows
            .iter()
            .find(|r| r.url.contains("/products/trail-runner-v4"))
            .or_else(|| s.slice.rows.first())
            .map(|r| r.id)
        {
            s.open_page_in_pane(PaneSlot::Primary, target, OpenHint::Auto);
        }
        s
    }

    fn seeded_page_caution(dark: bool) -> Self {
        let mut s = Self::seeded_healthy_skewed(dark);
        let target = s
            .sounding
            .slowest_pages
            .first()
            .map(|p| p.page_id)
            .or_else(|| {
                s.slice
                    .rows
                    .iter()
                    .max_by_key(|r| r.response_time_ms)
                    .map(|r| r.id)
            });
        if let Some(pid) = target {
            s.open_page_in_pane(PaneSlot::Primary, pid, OpenHint::Auto);
        }
        s
    }

    fn seeded_tabs_and_path(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, true);
        s.open_template_in_pane(PaneSlot::Primary, "/products/*".into(), OpenHint::NewTab);
        let picks: Vec<i64> = s
            .slice
            .rows
            .iter()
            .filter(|r| r.url.contains("/products/"))
            .take(2)
            .map(|r| r.id)
            .collect();
        for pid in picks {
            s.open_page_in_pane(PaneSlot::Primary, pid, OpenHint::NewTab);
        }
        s
    }

    fn seeded_split_master_detail(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, true);
        if let Some(target) = s
            .slice
            .rows
            .iter()
            .find(|r| r.url.contains("/products/trail-runner-v4"))
            .or_else(|| s.slice.rows.first())
            .map(|r| r.id)
        {
            s.open_page_in_pane(PaneSlot::Primary, target, OpenHint::InSplit);
        }
        s
    }

    fn seeded_split_compare(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, true);
        let mut pages: Vec<i64> = s
            .slice
            .rows
            .iter()
            .filter(|r| r.url.contains("/products/"))
            .take(2)
            .map(|r| r.id)
            .collect();
        if pages.len() < 2 {
            pages = s.slice.rows.iter().take(2).map(|r| r.id).collect();
        }
        if let Some(&first) = pages.first() {
            s.open_page_in_pane(PaneSlot::Primary, first, OpenHint::Auto);
        }
        if let Some(&second) = pages.get(1) {
            s.open_page_in_pane(PaneSlot::Primary, second, OpenHint::InSplit);
        }
        s
    }

    fn seeded_cold_start(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.cold_start_mode = true;
        s
    }

    fn seeded_connect_modal(dark: bool, intent: UnlockIntent) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.open_connect_modal(intent);
        s.cloud_org_input.replace_text("example-shop");
        s
    }

    fn empty() -> Self {
        let app = AppHandle::open_in_memory().expect("in-memory app");
        Self::new(app)
    }

    fn sync_config_inputs(&mut self) {
        self.cfg_rps_input
            .replace_text(format!("{:.1}", self.crawl_config.requests_per_second));
        self.cfg_workers_input
            .replace_text(self.crawl_config.concurrency.to_string());
        self.cfg_max_pages_input
            .replace_text(self.crawl_config.max_pages.to_string());
        self.cfg_max_depth_input
            .replace_text(self.crawl_config.max_depth.to_string());
    }

    pub fn open_config_modal(&mut self) {
        self.sync_config_inputs();
        self.config_modal_open = true;
    }

    pub fn apply_preset(&mut self, preset: CrawlPreset) {
        preset.apply(&mut self.crawl_config);
        self.sync_config_inputs();
        let summary = self.crawl_config.profile_summary();
        self.record_activity(
            ActivityLevel::Info,
            format!("Crawl speed set to {}", preset.short_label()),
            Some(summary),
        );
    }

    pub fn apply_config_modal(&mut self) {
        if let Ok(rps) = self.cfg_rps_input.text.trim().parse::<f64>() {
            self.crawl_config.requests_per_second = rps.clamp(0.2, 100.0);
        }
        if let Ok(w) = self.cfg_workers_input.text.trim().parse::<usize>() {
            self.crawl_config.concurrency = w.clamp(1, 32);
        }
        if let Ok(p) = self.cfg_max_pages_input.text.trim().parse::<usize>() {
            self.crawl_config.max_pages = p.clamp(1, 250_000);
        }
        if let Ok(d) = self.cfg_max_depth_input.text.trim().parse::<u32>() {
            self.crawl_config.max_depth = d.clamp(1, 25);
        }
        self.config_modal_open = false;
        let summary = self.crawl_config.profile_summary();
        self.record_activity(
            ActivityLevel::Success,
            "Applied custom crawl profile.",
            Some(summary),
        );
    }

    pub fn drop_weir(&mut self, pattern: String) {
        let trimmed = pattern.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        if !self
            .crawl_config
            .exclude_patterns
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&trimmed))
        {
            self.crawl_config.exclude_patterns.push(trimmed.clone());
        }
        let _ = self.app.dispatch(Command::AddLiveWeir {
            pattern: trimmed.clone(),
        });
        self.record_activity(
            ActivityLevel::Info,
            format!("Weir dropped for '{trimmed}'."),
            Some("Skipped during active and future crawls.".into()),
        );
    }

    pub fn remove_weir(&mut self, pattern: &str) {
        self.crawl_config
            .exclude_patterns
            .retain(|p| !p.eq_ignore_ascii_case(pattern));
        self.record_activity(ActivityLevel::Info, format!("Removed weir '{pattern}'."), None);
    }

    pub fn open_connect_modal(&mut self, intent: UnlockIntent) {
        self.connect_intent = intent;
        self.connect_modal_open = true;
    }

    pub fn reload_runs_and_view(&mut self) {
        if let Ok(runs) = self.app.list_runs() {
            self.runs = runs;
        }
        if let Ok(sils) = self.app.run_silhouettes() {
            self.silhouettes = sils;
        }
        if self.active_run_id.is_none()
            && let Some(first) = self.runs.first()
        {
            self.active_run_id = Some(first.id);
            self.url_input.replace_text(&first.start_url);
        }
        self.refresh_sounding_and_ledger();
    }

    pub fn refresh_sounding_and_ledger(&mut self) {
        let Some(run_id) = self.active_run_id else {
            self.sounding = SoundingReport::default();
            self.slice = PageSlice {
                total_matching: 0,
                offset: 0,
                rows: Vec::new(),
            };
            self.selected_page_id = None;
            self.page_cache.clear();
            self.expanded_callouts.clear();
            self.expanded_content_sections.clear();
            self.template_blueprints.clear();
            self.template_schema_blueprints.clear();
            self.reset_schema_ui_state();
            self.outlink_filter = OutlinkFilter::All;
            self.hub_arch_depth = None;
            self.hub_arch_template = None;
            self.hub_arch_pages.clear();
            self.hub_outliers_rows.clear();
            self.hub_outliers_total = 0;
            self.hub_signals_corridor = None;
            self.hub_signals_corridor_links.clear();
            self.workspace.reset_to_overview();
            return;
        };

        let compare_id = if self.compare_prev_run {
            previous_run_of_same_site(&self.runs, run_id)
        } else {
            None
        };

        if let Ok(report) = self.app.sounding_report(run_id, compare_id) {
            let keep_cause = self
                .selected_cause_id
                .as_deref()
                .filter(|id| report.root_causes.iter().any(|c| c.id == *id))
                .map(str::to_owned);
            self.selected_cause_id =
                keep_cause.or_else(|| report.root_causes.first().map(|c| c.id.clone()));
            if self.outlier_tab == OutlierTab::Slowest && !report.problem_pages.is_empty() && report.verdict.status_4xx_5xx > 0 {
                self.outlier_tab = OutlierTab::Problems;
            }
            self.sounding = report;
        }

        self.refresh_ledger();

        let open_hubs: Vec<CrawlHub> = [PaneSlot::Primary, PaneSlot::Secondary]
            .into_iter()
            .filter_map(|slot| match self.workspace.pane_route(slot) {
                Some(WorkspaceRoute::Hub { hub, .. }) => Some(*hub),
                _ => None,
            })
            .collect();
        for hub in open_hubs {
            self.refresh_hub_data(hub);
        }
    }

    pub fn refresh_ledger(&mut self) {
        let Some(run_id) = self.active_run_id else {
            return;
        };
        let query = PageQuery {
            search: self.search_input.text.clone(),
            filter: self.filter,
            sort: self.sort,
            descending: self.descending,
            offset: 0,
            limit: LEDGER_EXPORT_LIMIT,
            template_id: self.ledger_template_scope.clone(),
            issue_code: self.ledger_issue_scope.clone(),
            min_ttfb_ms: self.ledger_min_ttfb_ms,
            max_ttfb_ms: self.ledger_max_ttfb_ms,
            ..PageQuery::default()
        };
        if let Ok(slice) = self.app.query_rows(run_id, &query) {
            self.slice = slice;
            self.rows_version = self.rows_version.wrapping_add(1);
            self.refresh_ledger_filtered_indices();
        }

        let keep_selected = self
            .selected_page_id
            .filter(|id| self.slice.rows.iter().any(|r| r.id == *id));
        self.selected_page_id = keep_selected.or_else(|| self.slice.rows.first().map(|r| r.id));

        self.refresh_open_page_cache();
    }

    pub fn resolve_template_for_url(&self, url: &str) -> String {
        let (raw, _, _) = classify_url_template(url);
        if raw == "__ROOT_SINGLE__" {
            if self.sounding.templates.iter().any(|t| t.id == "/:slug") {
                "/:slug".to_owned()
            } else {
                "CORE (/)".to_owned()
            }
        } else {
            raw
        }
    }

    fn reload_cached_page(&mut self, page_id: i64) -> bool {
        let Ok(Some(inspector)) = self.app.inspect_page(page_id) else {
            return false;
        };
        let page_run_id = if inspector.run_id > 0 {
            inspector.run_id
        } else {
            self.active_run_id.unwrap_or(0)
        };
        let shortest_path = if page_run_id > 0 {
            self.app
                .shortest_path(page_run_id, page_id)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let history = self
            .app
            .page_history(&inspector.row.url, page_run_id)
            .unwrap_or_default();
        let content = self.app.page_content_analysis(page_id).ok().flatten();
        let structured = self.app.page_structured_data(page_id).ok().flatten();
        self.page_cache.insert(
            page_id,
            CachedPageDetail {
                inspector,
                shortest_path,
                history,
                content,
                structured,
            },
        );
        true
    }

    pub fn ensure_page_loaded(&mut self, page_id: i64) -> bool {
        if self.page_cache.contains_key(&page_id) {
            return true;
        }
        self.reload_cached_page(page_id)
    }

    fn refresh_open_page_cache(&mut self) {
        let open_ids = self.workspace.open_page_ids();
        for pid in open_ids {
            self.reload_cached_page(pid);
        }
    }

    fn build_page_route(&mut self, page_id: i64) -> Option<WorkspaceRoute> {
        if !self.ensure_page_loaded(page_id) {
            return None;
        }
        let (url, status_code, page_run_id) = {
            let cached = self.page_cache.get(&page_id)?;
            (
                cached.inspector.row.url.clone(),
                cached.inspector.row.status_code,
                cached.inspector.run_id,
            )
        };
        let template_id = self.resolve_template_for_url(&url);
        let run_tag = (Some(page_run_id) != self.active_run_id && page_run_id > 0)
            .then_some(page_run_id);
        Some(WorkspaceRoute::Page {
            page_id,
            run_id: run_tag,
            template_id,
            url,
            status_code,
            section: PageSection::Overview,
            via_url: None,
        })
    }

    pub fn select_run(&mut self, run_id: i64) {
        self.active_run_id = Some(run_id);
        self.workspace.reset_to_overview();
        self.page_cache.clear();
        self.expanded_callouts.clear();
        self.expanded_content_sections.clear();
        self.template_blueprints.clear();
        self.template_schema_blueprints.clear();
        self.reset_schema_ui_state();
        self.outlink_filter = OutlinkFilter::All;
        self.hub_arch_depth = None;
        self.hub_arch_template = None;
        self.hub_arch_pages.clear();
        self.hub_issues_severity = None;
        self.hub_outliers_rows.clear();
        self.hub_outliers_total = 0;
        self.hub_signals_corridor = None;
        self.hub_signals_corridor_links.clear();
        self.ledger_template_scope = None;
        self.ledger_issue_scope = None;
        self.ledger_min_ttfb_ms = None;
        self.ledger_max_ttfb_ms = None;
        self.reset_table_views();
        self.bridge_sim = None;
        self.last_verify = None;
        if let Some(run) = self.runs.iter().find(|r| r.id == run_id) {
            self.url_input.replace_text(&run.start_url);
        }
        self.refresh_sounding_and_ledger();
    }

    pub fn select_cause(&mut self, cause_id: String) {
        self.selected_cause_id = Some(cause_id.clone());
        self.sample_scrub_idx = 0;
        if let Some(cause) = self.sounding.root_causes.iter().find(|c| c.id == cause_id) {
            self.ledger_template_scope = Some(cause.template_id.clone());
            self.ledger_issue_scope = Some(cause.issue_code.clone());
            self.ledger_min_ttfb_ms = None;
            self.ledger_max_ttfb_ms = None;
            self.refresh_ledger();
        }
    }

    pub fn ensure_template_blueprint_loaded(&mut self, template_id: &str) {
        let Some(run_id) = self.active_run_id else {
            return;
        };
        if !self.template_blueprints.contains_key(template_id)
            && let Ok(bp) = self.app.template_content_blueprint(run_id, template_id)
        {
            self.template_blueprints.insert(template_id.to_owned(), bp);
        }
        if !self.template_schema_blueprints.contains_key(template_id)
            && let Ok(sbp) = self.app.template_schema_blueprint(run_id, template_id)
        {
            self.template_schema_blueprints
                .insert(template_id.to_owned(), sbp);
        }
    }

    fn sync_template_scope(&mut self, template_id: &str) {
        self.ledger_template_scope = Some(template_id.to_owned());
        self.ledger_issue_scope = None;
        self.ledger_min_ttfb_ms = None;
        self.ledger_max_ttfb_ms = None;
        if let Some(cause) = self
            .sounding
            .root_causes
            .iter()
            .find(|c| c.template_id == template_id)
        {
            self.selected_cause_id = Some(cause.id.clone());
        }
        self.ensure_template_blueprint_loaded(template_id);
        self.refresh_ledger();
    }

    pub fn open_template_in_pane(
        &mut self,
        source_pane: PaneSlot,
        template_id: String,
        hint: OpenHint,
    ) {
        self.sync_template_scope(&template_id);
        self.workspace.open_from_pane(
            source_pane,
            WorkspaceRoute::Template { template_id },
            hint,
        );
    }

    pub fn open_scoped_ledger(&mut self, template_id: Option<String>, issue_code: Option<String>) {
        self.ledger_template_scope = template_id;
        self.ledger_issue_scope = issue_code;
        self.ledger_min_ttfb_ms = None;
        self.ledger_max_ttfb_ms = None;
        self.ledger_open = true;
        self.refresh_ledger();
    }

    pub fn open_ttfb_bucket_ledger(&mut self, bucket_idx: usize) {
        let Some((min_ms, max_ms)) = ttfb_bucket_bounds(bucket_idx) else {
            return;
        };
        self.ledger_template_scope = None;
        self.ledger_issue_scope = None;
        self.ledger_min_ttfb_ms = min_ms;
        self.ledger_max_ttfb_ms = max_ms;
        self.sort = SortColumn::ResponseTime;
        self.descending = true;
        self.ledger_open = true;
        self.refresh_ledger();
    }

    pub fn active_ttfb_bucket(&self) -> Option<usize> {
        if !self.ledger_open
            || self.ledger_template_scope.is_some()
            || self.ledger_issue_scope.is_some()
        {
            return None;
        }
        let current = (self.ledger_min_ttfb_ms, self.ledger_max_ttfb_ms);
        (0..5).find(|&i| ttfb_bucket_bounds(i) == Some(current))
    }

    pub fn clear_ledger_scope(&mut self) {
        self.ledger_template_scope = None;
        self.ledger_issue_scope = None;
        self.ledger_min_ttfb_ms = None;
        self.ledger_max_ttfb_ms = None;
        self.refresh_ledger();
    }

    fn reset_schema_ui_state(&mut self) {
        self.schema_filter = SchemaEntityFilter::All;
        self.schema_expand_all = false;
        self.schema_toggled_entities.clear();
        self.schema_toggled_blocks.clear();
    }

    pub fn open_page_in_pane(&mut self, source_pane: PaneSlot, page_id: i64, hint: OpenHint) {
        self.open_page_section_in_pane(source_pane, page_id, PageSection::Overview, hint);
    }

    pub fn open_page_section_in_pane(
        &mut self,
        source_pane: PaneSlot,
        page_id: i64,
        section: PageSection,
        hint: OpenHint,
    ) {
        let Some(mut route) = self.build_page_route(page_id) else {
            return;
        };
        if let WorkspaceRoute::Page {
            section: ref mut sec,
            ..
        } = route
        {
            *sec = section;
        }
        self.selected_page_id = Some(page_id);
        self.ledger_open = false;
        self.detail_show_all_tech = false;
        self.expanded_callouts.clear();
        self.expanded_content_sections.clear();
        self.content_links_only = false;
        self.reset_schema_ui_state();
        self.outlink_filter = OutlinkFilter::All;
        self.workspace.open_from_pane(source_pane, route, hint);
        let focused = self.workspace.focused_pane;
        self.workspace.set_page_section(focused, section);
    }

    pub fn toggle_schema_entity(&mut self, entity_id: &str) {
        if !self.schema_toggled_entities.remove(entity_id) {
            self.schema_toggled_entities.insert(entity_id.to_owned());
        }
    }

    pub fn focus_schema_entity(&mut self, entity_id: &str, default_expanded: bool) {
        self.schema_filter = SchemaEntityFilter::All;
        if default_expanded {
            self.schema_toggled_entities.remove(entity_id);
        } else {
            self.schema_toggled_entities.insert(entity_id.to_owned());
        }
    }

    pub fn toggle_schema_expand_all(
        &mut self,
        all_currently_expanded: bool,
        default_expanded_ids: &[String],
    ) {
        self.schema_toggled_entities.clear();
        if all_currently_expanded {
            self.schema_expand_all = false;
            for id in default_expanded_ids {
                self.schema_toggled_entities.insert(id.clone());
            }
        } else {
            self.schema_expand_all = true;
        }
    }

    pub fn toggle_schema_block(&mut self, block_index: usize) {
        if !self.schema_toggled_blocks.remove(&block_index) {
            self.schema_toggled_blocks.insert(block_index);
        }
    }

    pub fn toggle_callout_expanded(&mut self, idx: usize) {
        if !self.expanded_callouts.remove(&idx) {
            self.expanded_callouts.insert(idx);
        }
    }

    pub fn toggle_all_callouts_expanded(&mut self, total: usize) {
        if self.expanded_callouts.len() >= total && total > 0 {
            self.expanded_callouts.clear();
        } else {
            self.expanded_callouts.extend(0..total);
        }
    }

    pub fn execute_callout_action(&mut self, pane: PaneSlot, action: CalloutAction) {
        match action {
            CalloutAction::OpenContent { section_index } => {
                self.set_page_section_in_pane(pane, PageSection::Content);
                if let Some(order) = section_index {
                    self.content_links_only = false;
                    self.expand_content_section(order);
                }
            }
            CalloutAction::OpenSchema {
                entity_type,
                issues_only,
            } => {
                self.set_page_section_in_pane(pane, PageSection::Schema);
                self.schema_filter = if issues_only {
                    SchemaEntityFilter::IssuesOnly
                } else {
                    SchemaEntityFilter::All
                };
                if let Some(ty) = entity_type {
                    let targets: Vec<(String, bool)> = self
                        .workspace
                        .pane_route(pane)
                        .and_then(WorkspaceRoute::page_id)
                        .or(self.selected_page_id)
                        .and_then(|pid| self.page_cache.get(&pid))
                        .and_then(|c| c.structured.as_ref())
                        .map(|sd| {
                            sd.entities
                                .iter()
                                .enumerate()
                                .filter(|(_, e)| {
                                    e.primary_type.eq_ignore_ascii_case(&ty)
                                        || e.types.iter().any(|t| t.eq_ignore_ascii_case(&ty))
                                })
                                .map(|(idx, e)| {
                                    (
                                        e.id.clone(),
                                        schema_view::entity_default_expanded(self, idx, e),
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    for (entity_id, default_expanded) in targets {
                        if default_expanded {
                            self.schema_toggled_entities.remove(&entity_id);
                        } else {
                            self.schema_toggled_entities.insert(entity_id);
                        }
                    }
                }
            }
            CalloutAction::OpenInlinks => {
                self.set_page_section_in_pane(pane, PageSection::Inlinks);
            }
            CalloutAction::OpenOutlinks {
                filter_redirects,
                filter_broken,
            } => {
                self.set_page_section_in_pane(pane, PageSection::Outlinks);
                self.outlink_filter = if filter_broken {
                    OutlinkFilter::Broken
                } else if filter_redirects {
                    OutlinkFilter::Redirects
                } else {
                    OutlinkFilter::All
                };
            }
            CalloutAction::OpenHistory => {
                self.set_page_section_in_pane(pane, PageSection::History);
            }
            CalloutAction::ReverifyLive => {
                let url = self
                    .workspace
                    .pane_route(pane)
                    .and_then(|route| match route {
                        WorkspaceRoute::Page { page_id, url, .. } => self
                            .page_cache
                            .get(page_id)
                            .map(|c| c.inspector.row.url.clone())
                            .or_else(|| Some(url.clone())),
                        _ => None,
                    })
                    .or_else(|| {
                        self.selected_page_id
                            .and_then(|pid| self.page_cache.get(&pid))
                            .map(|c| c.inspector.row.url.clone())
                    });
                if let Some(url) = url {
                    self.reverify_single_page(url);
                }
            }
            CalloutAction::ExpandTechnicalMeta => {
                self.detail_show_all_tech = true;
            }
            CalloutAction::OpenTemplate => {
                self.go_up_in_pane(pane);
            }
        }
    }

    pub fn toggle_content_section(&mut self, order: usize) {
        if !self.expanded_content_sections.remove(&order) {
            self.expanded_content_sections.insert(order);
        }
    }

    pub fn expand_content_section(&mut self, order: usize) {
        self.expanded_content_sections.insert(order);
    }

    pub fn expand_all_content_sections(&mut self, orders: &[usize]) {
        for &ord in orders {
            self.expanded_content_sections.insert(ord);
        }
    }

    pub fn collapse_all_content_sections(&mut self) {
        self.expanded_content_sections.clear();
    }

    pub fn open_page_by_url_in_pane(
        &mut self,
        source_pane: PaneSlot,
        url: &str,
        hint: OpenHint,
    ) {
        let Some(run_id) = self.active_run_id else {
            return;
        };
        match self.app.find_page_id_by_url(run_id, url) {
            Ok(Some(pid)) => self.open_page_in_pane(source_pane, pid, hint),
            Ok(None) => {
                self.status_line = format!("URL not crawled in this run: {url}");
            }
            Err(err) => {
                self.error_line = Some(err.to_string());
            }
        }
    }

    pub fn go_up_in_pane(&mut self, pane: PaneSlot) {
        if self.workspace.go_up(pane) {
            self.expanded_callouts.clear();
            if let Some(WorkspaceRoute::Template { template_id }) =
                self.workspace.pane_route(pane).cloned()
            {
                self.sync_template_scope(&template_id);
            }
        }
    }

    fn sync_after_history_jump(&mut self, pane: PaneSlot) {
        match self.workspace.pane_route(pane).cloned() {
            Some(WorkspaceRoute::Page { page_id, .. }) => {
                if self.selected_page_id != Some(page_id) {
                    self.expanded_callouts.clear();
                }
                self.selected_page_id = Some(page_id);
                self.ensure_page_loaded(page_id);
            }
            Some(WorkspaceRoute::Hub { hub, focus }) => {
                self.expanded_callouts.clear();
                self.apply_hub_focus(hub, focus.as_deref());
                self.refresh_hub_data(hub);
            }
            Some(WorkspaceRoute::Template { template_id }) => {
                self.expanded_callouts.clear();
                self.sync_template_scope(&template_id);
            }
            _ => {
                self.expanded_callouts.clear();
            }
        }
    }

    pub fn go_back_in_pane(&mut self, pane: PaneSlot) -> bool {
        if self.workspace.go_back(pane) {
            self.sync_after_history_jump(pane);
            true
        } else {
            false
        }
    }

    pub fn go_forward_in_pane(&mut self, pane: PaneSlot) -> bool {
        if self.workspace.go_forward(pane) {
            self.sync_after_history_jump(pane);
            true
        } else {
            false
        }
    }

    pub fn navigate_crumb_in_pane(&mut self, pane: PaneSlot, target: WorkspaceRoute) {
        let tpl_sync = match &target {
            WorkspaceRoute::Template { template_id } => Some(template_id.clone()),
            _ => None,
        };
        let hub_sync = match &target {
            WorkspaceRoute::Hub { hub, focus } => Some((*hub, focus.clone())),
            _ => None,
        };
        if target.page_id() != self.selected_page_id {
            self.expanded_callouts.clear();
        }
        self.workspace.navigate_to_crumb(pane, target);
        if let Some(tid) = tpl_sync {
            self.sync_template_scope(&tid);
        }
        if let Some((hub, focus)) = hub_sync {
            self.apply_hub_focus(hub, focus.as_deref());
            self.refresh_hub_data(hub);
        }
    }

    pub fn select_tab(&mut self, tab_id: u64) {
        self.workspace.select_tab(tab_id);
        if let Some(tab) = self.workspace.tab(tab_id).cloned() {
            match tab.route {
                WorkspaceRoute::Page { page_id, .. } => {
                    if self.selected_page_id != Some(page_id) {
                        self.expanded_callouts.clear();
                    }
                    self.selected_page_id = Some(page_id);
                    self.ensure_page_loaded(page_id);
                }
                WorkspaceRoute::Hub { hub, focus } => {
                    self.expanded_callouts.clear();
                    self.apply_hub_focus(hub, focus.as_deref());
                    self.refresh_hub_data(hub);
                }
                WorkspaceRoute::Template { template_id } => {
                    self.expanded_callouts.clear();
                    self.sync_template_scope(&template_id);
                }
                _ => {
                    self.expanded_callouts.clear();
                }
            }
        }
    }

    pub fn close_tab(&mut self, tab_id: u64) {
        self.workspace.close_tab(tab_id);
        let focused_pid = self.workspace.focused_route().page_id();
        if focused_pid != self.selected_page_id {
            self.expanded_callouts.clear();
        }
        if let Some(pid) = focused_pid {
            self.selected_page_id = Some(pid);
            self.ensure_page_loaded(pid);
        }
    }

    pub fn set_page_section_in_pane(&mut self, pane: PaneSlot, section: PageSection) {
        self.workspace.set_page_section(pane, section);
    }

    pub fn set_outlink_filter(&mut self, filter: OutlinkFilter) {
        self.outlink_filter = filter;
    }

    pub fn probe_unchecked_outlinks_for_pane(&mut self, pane: PaneSlot) {
        if self.link_probe_in_progress {
            self.record_activity(
                ActivityLevel::Info,
                "Link status check already in progress.",
                None,
            );
            return;
        }
        let Some(page_id) = self
            .workspace
            .pane_route(pane)
            .and_then(WorkspaceRoute::page_id)
            .or(self.selected_page_id)
        else {
            return;
        };
        let Some(cached) = self.page_cache.get(&page_id) else {
            return;
        };
        let run_id = if cached.inspector.run_id > 0 {
            cached.inspector.run_id
        } else if let Some(rid) = self.active_run_id {
            rid
        } else {
            return;
        };

        let mut seen = HashSet::new();
        let mut urls = Vec::new();
        for link in &cached.inspector.outlinks {
            if cached
                .inspector
                .status_for_url(&link.target_url)
                .is_some_and(LinkStatusInfo::is_known)
            {
                continue;
            }
            if seen.insert(link.target_url.clone()) {
                urls.push(link.target_url.clone());
                if urls.len() >= 100 {
                    break;
                }
            }
        }

        if urls.is_empty() {
            self.record_activity(
                ActivityLevel::Info,
                "All outgoing links on this page already have known statuses.",
                None,
            );
            return;
        }

        let count = urls.len();
        let (tx, rx) = mpsc::channel();
        self.link_probe_in_progress = true;
        self.link_probe_rx = Some(rx);
        self.record_activity(
            ActivityLevel::Working,
            format!("Checking {count} unchecked link statuses via HEAD..."),
            None,
        );
        self.app.spawn_probe_urls_for_run(run_id, urls, move |res| {
            let _ = tx.send((page_id, res.map(|v| v.len()).map_err(|e| e.to_string())));
        });
    }

    pub fn step_page_in_pane(&mut self, pane: PaneSlot, delta: isize) {
        if self.slice.rows.is_empty() {
            return;
        }
        let len = self.slice.rows.len() as isize;
        let current_pid = self
            .workspace
            .pane_route(pane)
            .and_then(WorkspaceRoute::page_id)
            .or(self.selected_page_id);
        let cur_idx = current_pid
            .and_then(|id| self.slice.rows.iter().position(|r| r.id == id))
            .unwrap_or(0) as isize;
        let next_idx = (cur_idx + delta).rem_euclid(len) as usize;
        let next_id = self.slice.rows[next_idx].id;
        self.open_page_in_pane(pane, next_id, OpenHint::ReplacePane);
    }

    fn pick_split_fallback_route(&mut self, current: &WorkspaceRoute) -> Option<WorkspaceRoute> {
        let pick_pid: Option<i64> = match current {
            WorkspaceRoute::Overview
            | WorkspaceRoute::Hub { .. }
            | WorkspaceRoute::Ledger { .. } => self
                .sounding
                .problem_pages
                .first()
                .or_else(|| self.sounding.slowest_pages.first())
                .map(|sp| sp.page_id)
                .or_else(|| self.slice.rows.first().map(|r| r.id)),
            WorkspaceRoute::Template { template_id } => self
                .sounding
                .templates
                .iter()
                .find(|t| t.id == *template_id)
                .and_then(|t| t.sample_pages.first().map(|sp| sp.page_id))
                .or_else(|| self.slice.rows.first().map(|r| r.id)),
            WorkspaceRoute::Page {
                page_id,
                template_id,
                ..
            } => self
                .sounding
                .templates
                .iter()
                .find(|t| t.id == *template_id)
                .and_then(|t| {
                    t.sample_pages
                        .iter()
                        .find(|sp| sp.page_id != *page_id)
                        .map(|sp| sp.page_id)
                })
                .or_else(|| {
                    self.slice
                        .rows
                        .iter()
                        .find(|r| r.id != *page_id)
                        .map(|r| r.id)
                }),
        };
        pick_pid.and_then(|pid| self.build_page_route(pid))
    }

    pub fn toggle_split(&mut self) {
        if self.workspace.is_split() {
            self.workspace.close_split();
            return;
        }
        let primary_route = self
            .workspace
            .pane_route(PaneSlot::Primary)
            .cloned()
            .unwrap_or(WorkspaceRoute::Overview);
        let fallback = self.pick_split_fallback_route(&primary_route);
        self.workspace.toggle_split(fallback);
        self.refresh_open_page_cache();
    }

    pub fn compare_page_in_split(&mut self, pane: PaneSlot) {
        let current = self
            .workspace
            .pane_route(pane)
            .cloned()
            .unwrap_or(WorkspaceRoute::Overview);
        if let Some(peer) = self.pick_split_fallback_route(&current) {
            if let Some(pid) = peer.page_id() {
                self.ensure_page_loaded(pid);
            }
            self.workspace.open_from_pane(pane, peer, OpenHint::InSplit);
        } else {
            self.toggle_split();
        }
    }

    pub fn active_comparison_delta(&self) -> Option<PageComparisonDelta> {
        if !self.workspace.is_split() {
            return None;
        }
        let left_id = self.workspace.pane_route(PaneSlot::Primary)?.page_id()?;
        let right_id = self.workspace.pane_route(PaneSlot::Secondary)?.page_id()?;
        let left = self.page_cache.get(&left_id)?;
        let right = self.page_cache.get(&right_id)?;
        Some(PageComparisonDelta::compute(&left.inspector, &right.inspector))
    }

    pub fn reverify_single_page(&mut self, url: String) {
        self.verify_cause(
            format!("single::{url}"),
            "live_check".into(),
            vec![url],
        );
    }

    pub fn set_lens(&mut self, lens: OpticalLens) {
        self.lens = lens;
        if lens != OpticalLens::Flow {
            self.bridge_sim = None;
        }
    }

    pub fn toggle_compare_prev(&mut self) {
        self.compare_prev_run = !self.compare_prev_run;
        self.refresh_sounding_and_ledger();
    }

    pub fn toggle_what_if_bridge(&mut self) {
        if self.bridge_sim.is_some() {
            self.bridge_sim = None;
            return;
        }
        let Some(run_id) = self.active_run_id else {
            return;
        };
        let Some(source) = self.sounding.templates.first() else {
            return;
        };
        let target = self
            .sounding
            .templates
            .iter()
            .filter(|t| t.id != source.id && !t.is_param_trap)
            .max_by(|a, b| {
                a.avg_depth
                    .partial_cmp(&b.avg_depth)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .or_else(|| self.sounding.templates.get(1));
        if let Some(tgt) = target
            && let Ok(sim) = self.app.simulate_bridge(run_id, &source.id, &tgt.id)
        {
            self.bridge_sim = Some(sim);
        }
    }

    pub fn toggle_sort(&mut self, col: SortColumn) {
        if self.sort == col {
            self.descending = !self.descending;
        } else {
            self.sort = col;
            self.descending = matches!(
                col,
                SortColumn::WordCount | SortColumn::Issues | SortColumn::Status
            );
        }
        self.refresh_ledger();
    }

    pub fn active_run(&self) -> Option<&RunRecord> {
        self.active_run_id
            .and_then(|id| self.runs.iter().find(|r| r.id == id))
    }

    pub fn record_activity(
        &mut self,
        level: ActivityLevel,
        title: impl Into<String>,
        detail: Option<String>,
    ) {
        let title_str = title.into();
        self.activity.push(level, title_str.clone(), detail);
        if level == ActivityLevel::Error {
            self.error_line = Some(title_str);
        } else {
            self.error_line = None;
            self.status_line = title_str;
        }
    }

    pub fn toggle_activity_drawer(&mut self) {
        self.activity_drawer_open = !self.activity_drawer_open;
        if self.activity_drawer_open {
            self.activity.mark_seen();
        }
    }

    pub fn open_crawls_hub(&mut self) {
        self.cold_start_mode = true;
        self.ledger_open = false;
    }

    pub fn return_to_active_crawl(&mut self) {
        if self.active_run_id.is_some() {
            self.cold_start_mode = false;
        }
    }

    pub fn recrawl_active_site(&mut self) {
        if self.running {
            self.start_or_stop_crawl();
            return;
        }
        if let Some(url) = self.active_run().map(|r| r.start_url.clone()) {
            self.url_input.replace_text(&url);
        }
        self.start_or_stop_crawl();
    }

    pub fn verify_cause(&mut self, cause_id: String, issue_code: String, urls: Vec<String>) {
        if urls.is_empty() {
            self.record_activity(
                ActivityLevel::Warning,
                "No sample URLs to verify for this cause.",
                None,
            );
            return;
        }
        self.verify_in_progress = true;
        let sample_count = urls.len().min(5);
        self.record_activity(
            ActivityLevel::Working,
            format!("Verifying {sample_count} sample URL(s) live..."),
            Some(issue_code.clone()),
        );
        if let Err(err) = self.app.dispatch(Command::VerifyUrls {
            cause_id,
            issue_code,
            urls,
            render_js: self.crawl_config.render_js,
        }) {
            self.verify_in_progress = false;
            self.record_activity(ActivityLevel::Error, err.to_string(), None);
        }
    }

    pub fn copy_artifact(&mut self, notice: &str, content: String) {
        let _ = content;
        self.record_activity(ActivityLevel::Success, notice.to_owned(), None);
    }

    pub fn export_current_csv(&mut self) {
        if self.csv_picker_open {
            return;
        }
        let Some(run_id) = self.active_run_id else {
            self.record_activity(
                ActivityLevel::Warning,
                "No crawl run open to export.",
                None,
            );
            return;
        };
        let host = sanitize_filename_segment(
            &self
                .active_run()
                .map(|r| short_host_label(&r.start_url))
                .unwrap_or_else(|| "site".into()),
            48,
            "site",
        );
        let default_name = format!("anchorgenius-{host}-run-{run_id}.csv");
        self.csv_picker_open = true;
        self.record_activity(
            ActivityLevel::Working,
            "Choose save location for CSV export...",
            Some(default_name.clone()),
        );

        let tx = self.csv_pick_tx.clone();
        thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Export Crawl CSV")
                .set_file_name(&default_name)
                .add_filter("CSV Spreadsheet", &["csv"])
                .save_file();
            let _ = tx.send((run_id, picked));
        });
    }

    pub fn export_csv_to_path(&mut self, run_id: i64, path: PathBuf) {
        let path_str = path.display().to_string();
        self.record_activity(
            ActivityLevel::Working,
            format!("Exporting Run #{run_id} to CSV..."),
            Some(path_str),
        );
        if let Err(err) = self.app.dispatch(Command::ExportCsv { run_id, path }) {
            self.record_activity(ActivityLevel::Error, err.to_string(), None);
        }
    }

    pub fn open_hub_in_pane(
        &mut self,
        pane: PaneSlot,
        hub: CrawlHub,
        focus: Option<String>,
        hint: OpenHint,
    ) {
        self.cold_start_mode = false;
        self.apply_hub_focus(hub, focus.as_deref());
        self.workspace
            .open_from_pane(pane, WorkspaceRoute::Hub { hub, focus }, hint);
        self.refresh_hub_data(hub);
    }

    fn apply_hub_focus(&mut self, hub: CrawlHub, focus: Option<&str>) {
        let Some(f) = focus else {
            return;
        };
        match hub {
            CrawlHub::Architecture => {
                self.hub_arch_template = None;
                self.hub_arch_depth = match f {
                    "D0" | "0" => Some(0),
                    "D1" | "1" => Some(1),
                    "D2" | "2" => Some(2),
                    "D3" | "3" => Some(3),
                    "D4+" | "4" => Some(4),
                    "SHELF" | "5" => Some(5),
                    "all" | "ALL" => None,
                    _ => self.hub_arch_depth,
                };
            }
            CrawlHub::Outliers => {
                self.hub_outliers_mode = match f {
                    "slow" => OutliersHubMode::Slow,
                    "deep" => OutliersHubMode::Deep,
                    "broken" => OutliersHubMode::Broken,
                    "redirects" => OutliersHubMode::Redirects,
                    "thin" => OutliersHubMode::Thin,
                    "alt" | "missing_alt" => OutliersHubMode::MissingAlt,
                    _ => self.hub_outliers_mode,
                };
            }
            CrawlHub::Issues => {
                if self.sounding.root_causes.iter().any(|c| c.id == f) {
                    self.selected_cause_id = Some(f.to_owned());
                }
            }
            CrawlHub::Signals => {
                if let Some((from_t, to_t)) = f.split_once(" -> ") {
                    self.hub_signals_corridor = Some((from_t.to_owned(), to_t.to_owned()));
                }
            }
            CrawlHub::Templates => {}
        }
    }

    pub fn refresh_hub_data(&mut self, hub: CrawlHub) {
        let Some(run_id) = self.active_run_id else {
            return;
        };
        match hub {
            CrawlHub::Architecture => {
                if let Ok(pages) = self.app.pages_for_depth_bucket(
                    run_id,
                    self.hub_arch_depth,
                    self.hub_arch_template.as_deref(),
                    300,
                ) {
                    self.hub_arch_pages = pages;
                }
            }
            CrawlHub::Outliers => {
                let kind = match self.hub_outliers_mode {
                    OutliersHubMode::Slow => OutliersKind::Slow,
                    OutliersHubMode::Deep => OutliersKind::Deep,
                    OutliersHubMode::Broken => OutliersKind::Broken,
                    OutliersHubMode::Redirects => OutliersKind::Redirects,
                    OutliersHubMode::Thin => OutliersKind::Thin,
                    OutliersHubMode::MissingAlt => OutliersKind::MissingAlt,
                };
                if let Ok(slice) = self.app.query_outliers(run_id, kind, 250) {
                    self.hub_outliers_total = slice.total_matching;
                    self.hub_outliers_rows = slice.rows;
                }
            }
            CrawlHub::Signals => {
                if self.hub_signals_corridor.is_none()
                    && let Some(first) = self.sounding.corridors.first()
                {
                    self.hub_signals_corridor =
                        Some((first.from_template.clone(), first.to_template.clone()));
                }
                if let Some((from_t, to_t)) = self.hub_signals_corridor.clone()
                    && let Ok(links) = self.app.corridor_links(run_id, &from_t, &to_t, 120)
                {
                    self.hub_signals_corridor_links = links;
                }
            }
            CrawlHub::Templates | CrawlHub::Issues => {}
        }
    }

    pub fn set_hub_arch_filter(&mut self, depth: Option<usize>, template_id: Option<String>) {
        self.hub_arch_depth = depth;
        self.hub_arch_template = template_id;
        self.refresh_hub_data(CrawlHub::Architecture);
    }

    pub fn set_hub_templates_sort(&mut self, col: TemplateSortCol) {
        if self.hub_templates_sort == col {
            self.hub_templates_desc = !self.hub_templates_desc;
        } else {
            self.hub_templates_sort = col;
            self.hub_templates_desc = true;
        }
    }

    pub fn set_hub_outliers_mode(&mut self, mode: OutliersHubMode) {
        self.hub_outliers_mode = mode;
        self.refresh_hub_data(CrawlHub::Outliers);
    }

    pub fn select_hub_corridor(&mut self, from_tpl: String, to_tpl: String) {
        self.hub_signals_corridor = Some((from_tpl, to_tpl));
        self.refresh_hub_data(CrawlHub::Signals);
    }

    pub fn open_export_report_modal(&mut self, target: ReportTarget) {
        self.pdf_available = is_pdf_export_available();
        self.export_report_req.target = target;
        self.export_modal_open = true;
    }

    pub fn open_export_report_for_active_pane(&mut self) {
        let pane = self.workspace.focused_pane;
        let target = match self.workspace.pane_route(pane) {
            Some(WorkspaceRoute::Page { page_id, .. }) => ReportTarget::Page { page_id: *page_id },
            Some(WorkspaceRoute::Template { template_id }) => ReportTarget::Template {
                template_id: template_id.clone(),
            },
            _ => ReportTarget::Site,
        };
        self.open_export_report_modal(target);
    }

    pub fn table_view_spec(&self, table_key: &str) -> &TableViewSpec {
        static EMPTY_VIEW: std::sync::OnceLock<TableViewSpec> = std::sync::OnceLock::new();
        self.table_views
            .get(table_key)
            .unwrap_or_else(|| EMPTY_VIEW.get_or_init(TableViewSpec::default))
    }

    fn reset_table_views(&mut self) {
        self.table_views.clear();
        self.table_filter_modal = None;
        self.table_view_version = self.table_view_version.wrapping_add(1);
        self.ledger_filter_sig = (u64::MAX, u64::MAX);
    }

    fn bump_table_view(&mut self, table_key: &str) {
        self.table_view_version = self.table_view_version.wrapping_add(1);
        if table_key == "url-ledger" {
            self.refresh_ledger_filtered_indices();
        }
        let spec_snapshot = self.table_view_spec(table_key).clone();
        if let Some(modal) = self.table_filter_modal.as_mut()
            && modal.table_key == table_key
        {
            modal.refresh_live_counts(&spec_snapshot);
        }
    }

    pub fn refresh_ledger_filtered_indices(&mut self) {
        let sig = (self.rows_version, self.table_view_version);
        if self.ledger_filter_sig == sig {
            return;
        }
        self.ledger_filter_sig = sig;
        let spec = self.table_view_spec("url-ledger").clone();
        if !spec.has_user_controls() {
            self.ledger_filtered_indices = (0..self.slice.rows.len()).collect();
            return;
        }
        let sheet = sheet_url_ledger(
            self.ledger_template_scope.as_deref(),
            self.ledger_issue_scope.as_deref(),
            &self.slice.rows,
        );
        self.ledger_filtered_indices = apply_table_view(&sheet, &spec).matching_row_indices;
    }

    pub fn open_table_filter_modal(
        &mut self,
        table_key: String,
        title: String,
        sheet: impl Into<Arc<ExportSheet>>,
        initial_col: usize,
    ) {
        let spec = self.table_view_spec(&table_key).clone();
        self.table_filter_modal = Some(table_ui::ActiveTableFilterModal::open(
            table_key,
            title,
            sheet.into(),
            initial_col,
            &spec,
        ));
    }

    pub fn select_table_filter_column(&mut self, col_idx: usize) {
        let Some(table_key) = self
            .table_filter_modal
            .as_ref()
            .map(|m| m.table_key.clone())
        else {
            return;
        };
        let spec = self.table_view_spec(&table_key).clone();
        if let Some(modal) = self.table_filter_modal.as_mut() {
            let max_col = modal.sheet.columns.len().saturating_sub(1);
            modal.active_col = col_idx.min(max_col);
            modal.sync_column_inputs(&spec);
            modal.refresh_column_cache();
        }
    }

    pub fn toggle_table_sort(
        &mut self,
        table_key: &str,
        col_idx: usize,
        col_name: &str,
        numeric_default_desc: bool,
    ) {
        self.table_views
            .entry(table_key.to_owned())
            .or_default()
            .toggle_sort(col_idx, col_name, numeric_default_desc);
        self.bump_table_view(table_key);
    }

    pub fn set_table_sort(
        &mut self,
        table_key: &str,
        col_idx: usize,
        col_name: &str,
        descending: bool,
    ) {
        self.table_views
            .entry(table_key.to_owned())
            .or_default()
            .set_sort(col_idx, col_name, descending);
        self.bump_table_view(table_key);
    }

    pub fn clear_table_sort(&mut self, table_key: &str) {
        if let Some(spec) = self.table_views.get_mut(table_key) {
            spec.clear_sort();
        }
        self.bump_table_view(table_key);
    }

    fn clear_modal_column_buffers(
        &mut self,
        table_key: &str,
        col_idx: usize,
        clear_contains: bool,
        clear_range: bool,
    ) {
        if let Some(m) = self.table_filter_modal.as_mut()
            && m.table_key == table_key
            && m.active_col == col_idx
        {
            if clear_contains {
                m.contains_input.replace_text("");
            }
            if clear_range {
                m.min_input.replace_text("");
                m.max_input.replace_text("");
                m.range_error = None;
            }
        }
    }

    pub fn toggle_table_value_filter(
        &mut self,
        table_key: &str,
        col_idx: usize,
        col_name: &str,
        value: &str,
    ) {
        self.clear_modal_column_buffers(table_key, col_idx, true, true);
        self.table_views
            .entry(table_key.to_owned())
            .or_default()
            .toggle_value_filter(col_idx, col_name, value);
        self.bump_table_view(table_key);
    }

    pub fn set_table_empty_filter(
        &mut self,
        table_key: &str,
        col_idx: usize,
        col_name: &str,
        is_empty: bool,
    ) {
        self.clear_modal_column_buffers(table_key, col_idx, true, true);
        self.table_views
            .entry(table_key.to_owned())
            .or_default()
            .set_empty_filter(col_idx, col_name, is_empty);
        self.bump_table_view(table_key);
    }

    pub fn clear_table_column_filter(&mut self, table_key: &str, col_idx: usize) {
        self.clear_modal_column_buffers(table_key, col_idx, true, true);
        if let Some(spec) = self.table_views.get_mut(table_key) {
            spec.clear_column_filter(col_idx);
        }
        self.bump_table_view(table_key);
    }

    pub fn clear_table_search(&mut self, table_key: &str) {
        if let Some(spec) = self.table_views.get_mut(table_key) {
            spec.search.clear();
        }
        self.bump_table_view(table_key);
    }

    pub fn clear_table_filters(&mut self, table_key: &str) {
        if let Some(spec) = self.table_views.get_mut(table_key) {
            spec.clear_user_filters();
        }
        self.bump_table_view(table_key);
    }

    pub fn apply_modal_global_search(&mut self) {
        let Some((table_key, query)) = self
            .table_filter_modal
            .as_ref()
            .map(|m| (m.table_key.clone(), m.search_input.text.trim().to_owned()))
        else {
            return;
        };
        self.table_views
            .entry(table_key.clone())
            .or_default()
            .search = query;
        self.bump_table_view(&table_key);
    }

    pub fn apply_modal_contains_filter(&mut self) {
        let Some((table_key, col_idx, col_name, query)) = self.table_filter_modal.as_ref().map(|m| {
            (
                m.table_key.clone(),
                m.active_col,
                m.active_col_name(),
                m.contains_input.text.clone(),
            )
        }) else {
            return;
        };
        self.clear_modal_column_buffers(&table_key, col_idx, false, true);
        self.table_views
            .entry(table_key.clone())
            .or_default()
            .set_contains_filter(col_idx, &col_name, &query);
        self.bump_table_view(&table_key);
    }

    pub fn apply_modal_numeric_range(&mut self) -> bool {
        let Some((table_key, col_idx, col_name, min_txt, max_txt)) =
            self.table_filter_modal.as_ref().map(|m| {
                (
                    m.table_key.clone(),
                    m.active_col,
                    m.active_col_name(),
                    m.min_input.text.trim().to_owned(),
                    m.max_input.text.trim().to_owned(),
                )
            })
        else {
            return true;
        };
        let min = if min_txt.is_empty() {
            None
        } else {
            match min_txt.parse::<f64>() {
                Ok(v) if v.is_finite() => Some(v),
                _ => {
                    if let Some(m) = self.table_filter_modal.as_mut() {
                        m.range_error = Some(format!(
                            "Invalid Min value '{min_txt}': enter a number (existing filter kept)."
                        ));
                    }
                    return false;
                }
            }
        };
        let max = if max_txt.is_empty() {
            None
        } else {
            match max_txt.parse::<f64>() {
                Ok(v) if v.is_finite() => Some(v),
                _ => {
                    if let Some(m) = self.table_filter_modal.as_mut() {
                        m.range_error = Some(format!(
                            "Invalid Max value '{max_txt}': enter a number (existing filter kept)."
                        ));
                    }
                    return false;
                }
            }
        };
        if let Some(m) = self.table_filter_modal.as_mut() {
            m.range_error = None;
            m.contains_input.replace_text("");
        }
        self.table_views
            .entry(table_key.clone())
            .or_default()
            .set_numeric_range(col_idx, &col_name, min, max);
        self.bump_table_view(&table_key);
        true
    }

    /// Commits any pending search, contains, or numeric range edits typed into the filter modal
    /// before closing it so clicking "Done" or "Apply & Close" never silently drops typed inputs.
    pub fn commit_and_close_table_filter_modal(&mut self) {
        let Some((table_key, active_col, is_numeric, search_txt, contains_txt, min_txt, max_txt)) =
            self.table_filter_modal.as_ref().map(|m| {
                (
                    m.table_key.clone(),
                    m.active_col,
                    m.cached_col_is_numeric,
                    m.search_input.text.trim().to_owned(),
                    m.contains_input.text.trim().to_owned(),
                    m.min_input.text.trim().to_owned(),
                    m.max_input.text.trim().to_owned(),
                )
            })
        else {
            return;
        };

        let current_spec = self.table_view_spec(&table_key).clone();
        if search_txt != current_spec.search.trim() {
            self.apply_modal_global_search();
        }

        let existing_col_op = current_spec.column_filter(active_col).map(|cf| cf.op.clone());
        let existing_contains = match &existing_col_op {
            Some(crawl_app_api::ColumnFilterOp::Contains(q)) => Some(q.trim().to_owned()),
            _ => None,
        };
        if !contains_txt.is_empty() {
            if existing_contains.as_deref() != Some(contains_txt.as_str()) {
                self.apply_modal_contains_filter();
            }
        } else if existing_contains.is_some() {
            self.apply_modal_contains_filter();
        }

        if is_numeric {
            let (existing_min, existing_max) = match &existing_col_op {
                Some(crawl_app_api::ColumnFilterOp::NumericRange { min, max }) => (*min, *max),
                _ => (None, None),
            };
            let existing_range_present = existing_min.is_some() || existing_max.is_some();
            let typed_range_present = !min_txt.is_empty() || !max_txt.is_empty();
            if typed_range_present {
                let parsed_min = min_txt.parse::<f64>().ok();
                let parsed_max = max_txt.parse::<f64>().ok();
                let same_as_existing = existing_range_present
                    && ((min_txt.is_empty() && existing_min.is_none())
                        || (parsed_min.is_some()
                            && existing_min.is_some_and(|e| (e - parsed_min.unwrap()).abs() < 1e-6)))
                    && ((max_txt.is_empty() && existing_max.is_none())
                        || (parsed_max.is_some()
                            && existing_max.is_some_and(|e| (e - parsed_max.unwrap()).abs() < 1e-6)));
                if !same_as_existing && !self.apply_modal_numeric_range() {
                    return;
                }
            } else if existing_range_present && contains_txt.is_empty() {
                self.apply_modal_numeric_range();
            }
        }

        self.table_filter_modal = None;
    }

    pub fn trigger_chart_export(&mut self, kind: ChartExportKind, format: ExportFormat) {
        self.trigger_filtered_chart_export(kind, TableViewSpec::default(), format);
    }

    pub fn trigger_filtered_chart_export(
        &mut self,
        kind: ChartExportKind,
        view: TableViewSpec,
        format: ExportFormat,
    ) {
        if self.export_picker_open || self.export_in_progress {
            return;
        }
        let Some(run_id) = self.active_run_id else {
            self.record_activity(ActivityLevel::Warning, "No crawl run open to export.", None);
            return;
        };
        let host = sanitize_filename_segment(
            &self
                .active_run()
                .map(|r| short_host_label(&r.start_url))
                .unwrap_or_else(|| "site".into()),
            48,
            "site",
        );
        let slug = sanitize_filename_segment(&kind.suggested_slug(), 48, "export");
        let suffix = if view.has_user_controls() {
            "-filtered"
        } else {
            ""
        };
        let ext = format.extension();
        let default_name = format!("anchorgenius-{host}-run-{run_id}-{slug}{suffix}.{ext}");
        let title = if view.is_active() {
            format!("Export Filtered {} ({})", kind.display_label(), format.label())
        } else {
            format!("Export {} ({})", kind.display_label(), format.label())
        };
        let filter_label = format!("{} File", format.label());

        self.export_picker_open = true;
        self.record_activity(
            ActivityLevel::Working,
            format!(
                "Choose save location for {} ({})...",
                kind.display_label(),
                format.label()
            ),
            Some(default_name.clone()),
        );

        let tx = self.export_pick_tx.clone();
        let job = PendingExportJob::Chart {
            run_id,
            kind,
            view,
            format,
        };
        thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title(&title)
                .set_file_name(&default_name)
                .add_filter(&filter_label, &[ext])
                .save_file();
            let _ = tx.send(ExportPickOutcome { job, path: picked });
        });
    }

    pub fn trigger_report_export(&mut self) {
        if self.export_picker_open || self.export_in_progress {
            return;
        }
        let Some(run_id) = self.active_run_id else {
            self.record_activity(ActivityLevel::Warning, "No crawl run open to export.", None);
            return;
        };
        let format = self.export_report_format;
        let req = self.export_report_req.clone();
        let opts = ReportOptions {
            include_watermark: self.export_report_watermark,
            default_dark: self.dark,
            generated_at_label: String::new(),
        };
        let host = sanitize_filename_segment(
            &self
                .active_run()
                .map(|r| short_host_label(&r.start_url))
                .unwrap_or_else(|| "site".into()),
            48,
            "site",
        );
        let scope_slug = match &req.target {
            ReportTarget::Site => "site-report".to_owned(),
            ReportTarget::Template { template_id } => format!(
                "template-{}",
                sanitize_filename_segment(template_id, 48, "export")
            ),
            ReportTarget::Page { page_id } => format!("page-{page_id}"),
        };
        let ext = format.extension();
        let default_name = format!("anchorgenius-{host}-run-{run_id}-{scope_slug}.{ext}");
        let title = format!("Export AnchorGenius Report ({})", format.label());
        let filter_label = format!("{} Report", format.label());

        self.export_modal_open = false;
        self.export_picker_open = true;
        self.record_activity(
            ActivityLevel::Working,
            format!("Choose save location for {} report...", format.label()),
            Some(default_name.clone()),
        );

        let tx = self.export_pick_tx.clone();
        let job = PendingExportJob::Report {
            run_id,
            req,
            format,
            opts,
        };
        thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title(&title)
                .set_file_name(&default_name)
                .add_filter(&filter_label, &[ext])
                .save_file();
            let _ = tx.send(ExportPickOutcome { job, path: picked });
        });
    }

    fn run_export_job(&mut self, job: PendingExportJob, path: PathBuf) {
        self.export_in_progress = true;
        let path_display = path.display().to_string();
        let label = match &job {
            PendingExportJob::Chart { kind, format, .. } => {
                format!("Exporting {} ({})...", kind.display_label(), format.label())
            }
            PendingExportJob::Report { format, .. } => {
                format!("Generating {} report...", format.label())
            }
        };
        self.record_activity(ActivityLevel::Working, label, Some(path_display));

        let app = self.app.clone();
        let tx = self.export_done_tx.clone();
        thread::spawn(move || {
            let res = match job {
                PendingExportJob::Chart {
                    run_id,
                    kind,
                    view,
                    format,
                } => app
                    .export_chart_filtered(run_id, &kind, &view, format, &path)
                    .map_err(|e| e.to_string()),
                PendingExportJob::Report {
                    run_id,
                    req,
                    format,
                    opts,
                } => app
                    .export_report(run_id, &req, format, &opts, &path)
                    .map_err(|e| e.to_string()),
            };
            let _ = tx.send(res);
        });
    }

    pub fn check_for_updates_now(&mut self) {
        self.app.check_for_updates(true);
        self.update_status = self.app.update_status();
    }

    pub fn toggle_auto_update_check(&mut self) {
        let next = !self.update_status.auto_check_enabled;
        self.update_status = self.app.set_auto_update_check(next);
        if next {
            self.app.check_for_updates(false);
            self.update_status = self.app.update_status();
        }
    }

    pub fn dismiss_available_update(&mut self) {
        if let Some(version) = self
            .update_status
            .available_release
            .as_ref()
            .map(|r| r.version.clone())
        {
            self.update_status = self.app.dismiss_update_version(&version);
        }
    }

    pub fn open_release_url(&mut self, url: &str, tx: &mut Tx) {
        if !is_allowed_release_url(url) {
            self.record_activity(
                ActivityLevel::Warning,
                "Blocked untrusted release URL.".to_owned(),
                None,
            );
            return;
        }
        match tx.open_url(url) {
            Ok(()) => {
                self.last_opened_release_url = Some(url.to_owned());
                self.record_activity(
                    ActivityLevel::Info,
                    "Opened AnchorGenius Crawl release page.".to_owned(),
                    Some(url.to_owned()),
                );
            }
            Err(err) => {
                self.record_activity(
                    ActivityLevel::Warning,
                    format!("Could not open release link: {err}"),
                    Some(url.to_owned()),
                );
            }
        }
    }

    pub fn open_last_export_externally(&mut self) {
        let Some(path) = self.last_export_path.clone() else {
            return;
        };
        #[cfg(target_os = "windows")]
        let res = std::process::Command::new("explorer.exe")
            .arg(&path)
            .spawn();
        #[cfg(not(target_os = "windows"))]
        let res = {
            #[cfg(target_os = "macos")]
            let cmd = "open";
            #[cfg(all(unix, not(target_os = "macos")))]
            let cmd = "xdg-open";
            let safe_path = safe_external_open_path(&path);
            std::process::Command::new(cmd).arg(&safe_path).spawn()
        };

        match res {
            Ok(_) => self.record_activity(
                ActivityLevel::Info,
                format!(
                    "Opened {}.",
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("export")
                ),
                Some(path.display().to_string()),
            ),
            Err(err) => self.record_activity(
                ActivityLevel::Warning,
                format!("Could not open exported file: {err}"),
                Some(path.display().to_string()),
            ),
        }
    }

    pub fn submit_cloud_sync(&mut self) {
        self.error_line = None;
        let Some(run_id) = self.active_run_id else {
            self.record_activity(
                ActivityLevel::Warning,
                "Run a local crawl before syncing to AnchorGenius Cloud.",
                None,
            );
            return;
        };
        let base_url = self.cloud_url_input.text.trim().to_owned();
        let website_id = self.cloud_website_input.text.trim().to_owned();
        let org_slug = self.cloud_org_input.text.trim().to_owned();
        let bearer_token = self.cloud_token_input.text.trim().to_owned();
        if base_url.is_empty() || website_id.is_empty() || bearer_token.is_empty() {
            self.record_activity(
                ActivityLevel::Error,
                "Fill API URL, Website ID, and API token to sync.",
                None,
            );
            return;
        }
        let cfg = CloudSyncConfig {
            base_url,
            bearer_token,
            website_id,
            org_slug: if org_slug.is_empty() {
                "workspace".into()
            } else {
                org_slug
            },
            plan_tier: "pro".into(),
        };
        match self.app.dispatch(Command::SyncRunToCloud { run_id, config: cfg }) {
            Ok(()) => {
                self.sync_in_progress = true;
                self.connect_modal_open = false;
                self.record_activity(
                    ActivityLevel::Working,
                    format!("Syncing Run #{run_id} to AnchorGenius Cloud..."),
                    None,
                );
            }
            Err(err) => {
                self.record_activity(ActivityLevel::Error, err.to_string(), None);
            }
        }
    }

    pub fn start_or_stop_crawl(&mut self) {
        self.error_line = None;
        if self.running {
            let _ = self.app.dispatch(Command::CancelCrawl);
            self.record_activity(ActivityLevel::Warning, "Cancelling active crawl...", None);
            return;
        }

        let target = self.url_input.text.trim().to_owned();
        if target.is_empty() {
            self.record_activity(
                ActivityLevel::Error,
                "Enter a domain or URL to crawl first.",
                None,
            );
            return;
        }

        let mut cfg = self.crawl_config.clone();
        cfg.start_url = target.clone();
        let max_pages = cfg.max_pages;
        match self.app.start_crawl(cfg) {
            Ok(run_id) => {
                let normalized_target = self.app.active_state().start_url;
                let display_target = if normalized_target.is_empty() {
                    target.clone()
                } else {
                    self.url_input.replace_text(&normalized_target);
                    normalized_target
                };
                self.active_run_id = Some(run_id);
                self.cold_start_mode = false;
                self.workspace.reset_to_overview();
                self.page_cache.clear();
                self.expanded_callouts.clear();
                self.expanded_content_sections.clear();
                self.template_blueprints.clear();
                self.template_schema_blueprints.clear();
                self.reset_schema_ui_state();
                self.outlink_filter = OutlinkFilter::All;
                self.reset_table_views();
                self.bridge_sim = None;
                self.last_verify = None;
                self.running = true;
                self.live_crawl
                    .reset_for_run(run_id, display_target.clone(), max_pages, self.live_clock_secs);
                self.record_activity(
                    ActivityLevel::Working,
                    format!(
                        "Started Crawl Run #{run_id} on {}",
                        short_host_label(&display_target)
                    ),
                    Some(format!(
                        "{:.1} req/s · {} workers · max {} pages",
                        self.crawl_config.requests_per_second,
                        self.crawl_config.concurrency,
                        self.crawl_config.max_pages
                    )),
                );
                self.reload_runs_and_view();
            }
            Err(err) => {
                self.record_activity(ActivityLevel::Error, err.to_string(), None);
            }
        }
    }

    pub fn is_viewing_running_crawl(&self) -> bool {
        self.running && self.live_crawl.run_id.is_some() && self.live_crawl.run_id == self.active_run_id
    }

    pub fn show_live_crawl_stage(&self) -> bool {
        self.is_viewing_running_crawl() && !self.live_crawl.peek_preliminary
    }

    pub fn is_peeking_running_crawl(&self) -> bool {
        self.is_viewing_running_crawl() && self.live_crawl.peek_preliminary
    }

    fn seeded_live_crawl(dark: bool, peeking: bool, with_wait_notice: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        let run_id = s.active_run_id.unwrap_or(1);
        s.running = true;
        s.live_clock_secs = 26.4;
        s.live_crawl.reset_for_run(
            run_id,
            "https://www.example-media.test/".into(),
            250,
            0.0,
        );
        s.live_crawl.pages_crawled = 34;
        s.live_crawl.pages_failed = 1;
        s.live_crawl.queued_urls = 128;
        s.live_crawl.in_flight = 2;
        s.live_crawl.phase = CrawlPhase::CrawlingPages {
            queued: 128,
            in_flight: 2,
            max_pages: 250,
        };
        s.live_crawl.phase_detail =
            "Redirected to canonical host www.example-media.test · Crawling D1/D2 pages.".into();
        s.live_crawl.peek_preliminary = peeking;
        let samples = [
            ("https://www.example-media.test/en", Some(200), Some(142), None),
            ("https://www.example-media.test/en/products", Some(200), Some(198), None),
            ("https://www.example-media.test/en/blog", Some(200), Some(312), None),
            ("https://www.example-media.test/en/old-press", Some(301), Some(84), None),
            ("https://www.example-media.test/en/timeout-pdf", None, None, Some("request timed out".into())),
            ("https://www.example-media.test/en/pricing", Some(200), Some(165), None),
        ];
        for (idx, (url, code, ms, err)) in samples.into_iter().enumerate() {
            s.live_crawl.record_url_tick(
                url.to_owned(),
                code,
                ms,
                err,
                if with_wait_notice { 14.0 } else { 25.0 + idx as f64 * 0.1 },
            );
        }
        if with_wait_notice {
            s.live_crawl.last_event_secs = 14.0;
        }
        s.status_line =
            "Crawling 34/250 pages (1 failed, 128 queued) · https://www.example-media.test/en/pricing"
                .into();
        s
    }
}

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;
    s.live_clock_secs = s.live_clock_secs.max(now);

    if s.search_input.text != s.last_search {
        s.last_search = s.search_input.text.clone();
        s.refresh_ledger();
        dirty = true;
    }

    while let Ok((run_id, picked)) = s.csv_pick_rx.try_recv() {
        dirty = true;
        s.csv_picker_open = false;
        if let Some(path) = picked {
            s.export_csv_to_path(run_id, path);
        } else {
            s.record_activity(ActivityLevel::Info, "CSV export cancelled.", None);
        }
    }

    while let Ok(outcome) = s.export_pick_rx.try_recv() {
        dirty = true;
        s.export_picker_open = false;
        if let Some(path) = outcome.path {
            s.run_export_job(outcome.job, path);
        } else {
            s.record_activity(ActivityLevel::Info, "Export cancelled.", None);
        }
    }

    while let Ok(res) = s.export_done_rx.try_recv() {
        dirty = true;
        s.export_in_progress = false;
        match res {
            Ok(done) => {
                let kb = (done.bytes_written as f64 / 1024.0).max(0.1);
                s.last_export_path = Some(done.path.clone());
                let summary = if let Some(ref companion) = done.companion_filter_path {
                    format!(
                        "Exported {} ({:.1} KB, {} of {} filtered rows + Filters Applied file: {}).",
                        done.format.label(),
                        kb,
                        done.rows_exported,
                        done.total_rows,
                        companion
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("filters.csv")
                    )
                } else if done.filter_sheet_included {
                    format!(
                        "Exported {} ({:.1} KB, {} of {} filtered rows + Filters Applied sheet).",
                        done.format.label(),
                        kb,
                        done.rows_exported,
                        done.total_rows
                    )
                } else {
                    format!(
                        "Exported {} ({:.1} KB, {} rows).",
                        done.format.label(),
                        kb,
                        done.rows_exported
                    )
                };
                s.record_activity(
                    ActivityLevel::Success,
                    summary,
                    Some(done.path.display().to_string()),
                );
            }
            Err(err) => {
                s.record_activity(ActivityLevel::Error, format!("Export failed: {err}"), None);
            }
        }
    }

    let probe_event = s.link_probe_rx.as_ref().map(|rx| rx.try_recv());
    match probe_event {
        Some(Ok((page_id, outcome))) => {
            dirty = true;
            s.link_probe_in_progress = false;
            s.link_probe_rx = None;
            match outcome {
                Ok(probed) => {
                    s.reload_cached_page(page_id);
                    s.refresh_open_page_cache();
                    s.record_activity(
                        ActivityLevel::Success,
                        format!("Checked {probed} link statuses (saved to crawl.db)."),
                        None,
                    );
                }
                Err(err) => {
                    s.record_activity(
                        ActivityLevel::Error,
                        format!("Link probe failed: {err}"),
                        None,
                    );
                }
            }
        }
        Some(Err(TryRecvError::Disconnected)) => {
            dirty = true;
            s.link_probe_in_progress = false;
            s.link_probe_rx = None;
        }
        Some(Err(TryRecvError::Empty)) | None => {}
    }

    while let Ok(ev) = s.events_rx.try_recv() {
        dirty = true;
        match ev {
            AppEvent::CrawlStarted {
                run_id,
                start_url,
                max_pages,
            } => {
                s.active_run_id = Some(run_id);
                s.cold_start_mode = false;
                s.running = true;
                if s.live_crawl.run_id != Some(run_id) {
                    s.live_crawl
                        .reset_for_run(run_id, start_url.clone(), max_pages, now);
                } else {
                    s.live_crawl.max_pages = max_pages.max(1);
                    s.live_crawl.start_url = start_url.clone();
                    s.live_crawl.last_event_secs = now;
                }
                s.record_activity(
                    ActivityLevel::Working,
                    format!("Crawling Run #{run_id} on {}", short_host_label(&start_url)),
                    Some(start_url),
                );
                s.reload_runs_and_view();
            }
            AppEvent::CrawlPhase {
                run_id,
                phase,
                detail,
            } => {
                if s.live_crawl.run_id.is_none() || s.live_crawl.run_id == Some(run_id) {
                    s.live_crawl.run_id = Some(run_id);
                    if let CrawlPhase::CrawlingPages {
                        queued,
                        in_flight,
                        max_pages,
                    } = &phase
                    {
                        s.live_crawl.queued_urls = *queued;
                        s.live_crawl.in_flight = *in_flight;
                        s.live_crawl.max_pages = (*max_pages).max(1);
                    }
                    let phase_lbl = phase.short_label();
                    s.live_crawl.phase = phase;
                    s.live_crawl.phase_detail = detail.clone();
                    s.live_crawl.last_event_secs = now;
                    s.status_line = format!("{phase_lbl} · {detail}");
                }
            }
            AppEvent::CrawlProgress {
                run_id,
                pages_crawled,
                pages_failed,
                queued_urls,
                in_flight,
                max_pages,
                last_url,
                status_code,
                response_time_ms,
                error,
            } => {
                if s.active_run_id.is_none() || s.active_run_id == Some(run_id) {
                    s.active_run_id = Some(run_id);
                }
                s.live_crawl.run_id = Some(run_id);
                s.live_crawl.pages_crawled = pages_crawled;
                s.live_crawl.pages_failed = pages_failed;
                s.live_crawl.queued_urls = queued_urls;
                s.live_crawl.in_flight = in_flight;
                s.live_crawl.max_pages = max_pages.max(1);
                s.live_crawl.record_url_tick(
                    last_url.clone(),
                    status_code,
                    response_time_ms,
                    error,
                    now,
                );
                s.status_line = format!(
                    "Crawling {pages_crawled}/{max_pages} pages ({pages_failed} failed, {queued_urls} queued) · {last_url}"
                );
                // Only rebuild full SQLite sounding report mid-crawl when the user opted in to
                // peek at preliminary data; avoids DB lock contention during fast crawls.
                if s.live_crawl.peek_preliminary
                    && (pages_crawled <= 10 || pages_crawled.is_multiple_of(5))
                {
                    s.refresh_sounding_and_ledger();
                }
            }
            AppEvent::CrawlFinished {
                run_id,
                pages_crawled,
                pages_failed,
                status,
                failure,
            } => {
                let ended = s.app.active_state();
                s.active_run_id = Some(run_id);
                s.running = false;
                s.live_crawl.peek_preliminary = false;
                s.live_crawl.pages_crawled = pages_crawled;
                s.live_crawl.pages_failed = pages_failed;
                s.live_crawl.queued_urls = 0;
                s.live_crawl.in_flight = 0;
                s.record_activity(
                    if status == "failed" {
                        ActivityLevel::Error
                    } else if pages_failed > 0 {
                        ActivityLevel::Warning
                    } else {
                        ActivityLevel::Success
                    },
                    match failure {
                        Some(reason) => format!("Run #{run_id} failed: {reason}"),
                        None => format!(
                            "Run #{run_id} {status}: {pages_crawled} pages ({pages_failed} failed)."
                        ),
                    },
                    ended.warnings.into_iter().next(),
                );
                s.reload_runs_and_view();
            }
            AppEvent::WeirAdded { pattern } => {
                s.record_activity(
                    ActivityLevel::Info,
                    format!("Active Weir clamping '{pattern}'."),
                    None,
                );
            }
            AppEvent::VerifyCompleted(report) => {
                s.verify_in_progress = false;
                let level = if report.still_failing == 0 {
                    ActivityLevel::Success
                } else {
                    ActivityLevel::Warning
                };
                s.record_activity(
                    level,
                    format!(
                        "Verify complete: {}/{} passed ({} still failing).",
                        report.fixed, report.checked, report.still_failing
                    ),
                    Some(report.issue_code.clone()),
                );
                s.last_verify = Some(report);
            }
            AppEvent::CsvExported { rows, path, .. } => {
                s.record_activity(
                    ActivityLevel::Success,
                    format!("Exported {rows} rows to CSV."),
                    Some(path.display().to_string()),
                );
            }
            AppEvent::SyncCompleted {
                run_id,
                pages_uploaded,
                overlays_applied,
                ..
            } => {
                s.sync_in_progress = false;
                s.active_run_id = Some(run_id);
                s.lens = OpticalLens::Demand;
                s.record_activity(
                    ActivityLevel::Success,
                    format!("Synced Run #{run_id}: {pages_uploaded} pages uploaded."),
                    Some(format!("{overlays_applied} GSC / Layer 2 overlays active")),
                );
                s.refresh_sounding_and_ledger();
            }
            AppEvent::UpdateStatusChanged(status) => {
                let was_checking = s.update_status.checking;
                if !status.checking
                    && status.has_update()
                    && let Some(ref rel) = status.available_release
                    && s.announced_update_version.as_deref() != Some(rel.version.as_str())
                {
                    s.announced_update_version = Some(rel.version.clone());
                    s.record_activity(
                        ActivityLevel::Info,
                        format!("AnchorGenius Crawl v{} is available.", rel.version),
                        Some(rel.release_url.clone()),
                    );
                } else if was_checking
                    && !status.checking
                    && let Some(ref err) = status.last_error
                {
                    s.record_activity(
                        ActivityLevel::Warning,
                        format!("Update check failed: {err}"),
                        None,
                    );
                }
                s.update_status = status;
            }
            AppEvent::Warning { message } => {
                s.record_activity(ActivityLevel::Warning, message, None);
            }
            AppEvent::Error { message } => {
                s.sync_in_progress = false;
                s.verify_in_progress = false;
                s.record_activity(ActivityLevel::Error, message, None);
            }
        }
    }

    // Self-heal update state against AppHandle if a broadcast event lagged during a heavy crawl,
    // wake promptly while a check is in flight, and re-check on the 6-hour cadence while open.
    if s.update_status.checking {
        if (now - s.last_update_sync_secs).abs() >= 0.5 {
            s.last_update_sync_secs = now;
            let live = s.app.update_status();
            if live != s.update_status {
                s.update_status = live;
                dirty = true;
            }
        }
        if s.update_status.checking {
            tx.wake_after(std::time::Duration::from_millis(250));
        }
    } else if s.update_status.auto_check_enabled {
        if (now - s.last_update_poll_secs) >= 1800.0 {
            s.last_update_poll_secs = now;
            s.app.check_for_updates(false);
            let live = s.app.update_status();
            if live != s.update_status {
                s.update_status = live;
                dirty = true;
            }
        }
        if s.update_status.checking {
            tx.wake_after(std::time::Duration::from_millis(250));
        } else {
            tx.wake_after(std::time::Duration::from_secs(1800));
        }
    }

    // Keep elapsed timers, indeterminate progress bar, and stall wait indicators alive at 4Hz
    // while a crawl is active, and periodically self-heal against AppHandle::active_state().
    if s.running {
        if (now - s.last_live_tick_secs).abs() >= 0.25 {
            s.last_live_tick_secs = now;
            dirty = true;
        }
        if (now - s.last_active_sync_secs).abs() >= 1.0 {
            s.last_active_sync_secs = now;
            let active = s.app.active_state();
            if active.running {
                if s.live_crawl.run_id == active.run_id {
                    s.live_crawl.pages_crawled = s.live_crawl.pages_crawled.max(active.pages_crawled);
                    s.live_crawl.pages_failed = s.live_crawl.pages_failed.max(active.pages_failed);
                    s.live_crawl.queued_urls = active.queued_urls;
                    s.live_crawl.in_flight = active.in_flight;
                    if active.max_pages > 0 {
                        s.live_crawl.max_pages = active.max_pages;
                    }
                    if s.live_crawl.phase != active.phase {
                        s.live_crawl.phase = active.phase;
                        s.live_crawl.phase_detail = active.phase_detail;
                    }
                }
            } else if active.run_id.is_some() && active.run_id == s.live_crawl.run_id {
                s.running = false;
                s.live_crawl.peek_preliminary = false;
                s.reload_runs_and_view();
                dirty = true;
            }
        }
    }

    if dirty {
        tx.instant();
    }
    dirty
}

fn render_pane(
    s: &State,
    p: InkwakePalette,
    pane: PaneSlot,
    pane_vp: ViewportLayout,
    in_split: bool,
) -> El {
    let route = s
        .workspace
        .pane_route(pane)
        .cloned()
        .unwrap_or(WorkspaceRoute::Overview);
    let pane_key = match pane {
        PaneSlot::Primary => "pane-primary",
        PaneSlot::Secondary => "pane-secondary",
    };
    let show_ribbon = !in_split && !s.is_peeking_running_crawl();

    let body = match &route {
        WorkspaceRoute::Overview => {
            if pane_vp.is_stacked() {
                let mut scroll_body = col()
                    .w_full()
                    .pr(6.0)
                    .pb(6.0)
                    .gap(pane_vp.gap());
                if show_ribbon {
                    scroll_body = scroll_body.child(panels::crawl_config_ribbon(s, p, pane_vp));
                }
                scroll_body = scroll_body
                    .child(panels::executive_scoreboard(s, p, pane_vp))
                    .child(canvas::sounding_workspace_stacked(
                        s,
                        p,
                        pane_vp,
                        pane,
                        panels::verdict_proof_rail(s, p, pane_vp, pane),
                    ));
                vscroll_keyed(
                    scroll_body.w_full().grow(1.0).shrink().min_h(0.0),
                    pane_scroll_key("overview-scroll", pane),
                    p,
                )
            } else {
                let mut desk = col()
                    .key("overview-desktop-body")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(pane_vp.gap());
                if show_ribbon {
                    desk = desk.child(panels::crawl_config_ribbon(s, p, pane_vp));
                }
                desk.child(panels::executive_scoreboard(s, p, pane_vp))
                    .child(
                        row()
                            .key("sounding-desk-body")
                            .w_full()
                            .grow(1.0)
                            .min_h(0.0)
                            .gap(pane_vp.gap())
                            .child(canvas::sounding_workspace_left(s, p, pane_vp, pane))
                            .child(panels::verdict_proof_rail(s, p, pane_vp, pane)),
                    )
            }
        }
        WorkspaceRoute::Hub { hub, focus } => {
            hubs::render_hub_pane(s, *hub, focus.as_deref(), &route, p, pane_vp, pane)
        }
        WorkspaceRoute::Template { template_id } => {
            if let Some(tpl) = s.sounding.templates.iter().find(|t| t.id == *template_id) {
                canvas::template_cutaway_pane(s, tpl, &route, p, pane_vp, pane)
            } else {
                canvas::template_missing_pane(s, template_id, &route, s.dark, p, pane_vp, pane)
            }
        }
        WorkspaceRoute::Page {
            page_id,
            section,
            via_url,
            ..
        } => page_detail::page_detail_view(
            s,
            &route,
            *page_id,
            *section,
            via_url.as_deref(),
            pane,
            p,
            pane_vp,
        ),
        WorkspaceRoute::Ledger { .. } => {
            canvas::template_missing_pane(s, "URL Ledger", &route, s.dark, p, pane_vp, pane)
        }
    };

    if in_split {
        let is_focused = s.workspace.focused_pane == pane;
        let slot_lbl = match pane {
            PaneSlot::Primary => "LEFT PANE",
            PaneSlot::Secondary => "RIGHT PANE",
        };
        let pane_bar = panels::split_pane_header(
            slot_lbl,
            &route.tab_title(),
            is_focused,
            pane,
            s.dark,
            p,
        );
        col()
            .key(pane_key)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .gap(6.0)
            .padding(6.0)
            .radius(11.0)
            .fill(with_alpha(p.sunk, if s.dark { 0.35 } else { 0.42 }))
            .border(
                if is_focused { 1.5 } else { 1.0 },
                if is_focused {
                    with_alpha(p.sea, if s.dark { 0.65 } else { 0.55 })
                } else {
                    with_alpha(p.line, if s.dark { 0.22 } else { 0.14 })
                },
            )
            .child(pane_bar)
            .child(body)
    } else {
        col()
            .key(pane_key)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(body)
    }
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let p = InkwakePalette::for_mode(s.dark);
    let vp = ViewportLayout::from_size(cx.window_size());

    if s.mascot_gallery_preview {
        return el()
            .key("root")
            .w_full()
            .h_full()
            .fill(rgba(p.paper))
            .child(mascot::mascot_gallery_view(s.dark, p));
    }

    let is_cold = s.cold_start_mode || s.active_run_id.is_none();
    let is_live_stage = !is_cold && s.show_live_crawl_stage();
    let split_active = !is_cold && !is_live_stage && s.workspace.is_split() && vp.width >= 1040.0;
    let active_pane = if s.workspace.is_split() {
        s.workspace.focused_pane
    } else {
        PaneSlot::Primary
    };
    let single_route = s
        .workspace
        .pane_route(active_pane)
        .cloned()
        .unwrap_or(WorkspaceRoute::Overview);

    // Compact profile pill lives in the workspace tab bar whenever we are not showing the full config ribbon.
    let show_compact_cfg_in_tabs = split_active
        || is_live_stage
        || s.is_peeking_running_crawl()
        || !matches!(single_route, WorkspaceRoute::Overview);
    let show_section_switcher =
        !is_cold && !is_live_stage && !matches!(single_route, WorkspaceRoute::Page { .. });

    let avail_w = (vp.width - vp.shell_pad() * 2.0).max(320.0);
    let max_measure = if split_active {
        theme::SPLIT_MAX_WIDTH
    } else {
        theme::CANVAS_MAX_WIDTH
    };
    let constrained = !is_cold && avail_w > max_measure + 16.0;
    let content_w = if constrained { max_measure } else { avail_w };

    let mut inner = col()
        .key("workspace-inner")
        .h_full()
        .min_h(0.0)
        .gap(vp.gap());
    inner = if constrained {
        inner.w(content_w)
    } else {
        inner.w_full().grow(1.0)
    };

    let update_ribbon_h = if s.update_status.should_show_ribbon() {
        36.0
    } else {
        0.0
    };

    if is_cold {
        inner = inner.child(canvas::cold_start_view(s, p, vp));
    } else if is_live_stage {
        let live_vp = ViewportLayout::from_size((
            content_w,
            (vp.height - 96.0 - update_ribbon_h).max(320.0),
        ));
        inner = inner.child(crawl_progress::live_crawl_processing_view(s, p, live_vp));
    } else if split_active {
        let split_vp = ViewportLayout::from_size((content_w, (vp.height - update_ribbon_h).max(320.0)));
        if let Some(banner) = crawl_progress::live_crawl_progress_banner(s, p, split_vp) {
            inner = inner.child(banner);
        }
        if let Some(delta) = s.active_comparison_delta() {
            inner = inner.child(panels::page_comparison_delta_bar(
                &delta, s.dark, p, split_vp,
            ));
        }
        let pane_w = ((content_w - 10.0) * 0.5 - 14.0).max(340.0);
        let pane_h = (vp.height - 160.0 - update_ribbon_h).max(400.0);
        let pane_vp = ViewportLayout::from_size((pane_w, pane_h));
        inner = inner.child(
            row()
                .key("split-view-container")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .child(render_pane(s, p, PaneSlot::Primary, pane_vp, true))
                .child(render_pane(s, p, PaneSlot::Secondary, pane_vp, true)),
        );
        if let Some(drawer) = panels::scoped_ledger_drawer(s, p, vp) {
            inner = inner.child(drawer);
        }
        let either_is_overview = matches!(
            s.workspace.pane_route(PaneSlot::Primary),
            Some(
                WorkspaceRoute::Overview
                    | WorkspaceRoute::Hub { .. }
                    | WorkspaceRoute::Template { .. }
            )
        ) || matches!(
            s.workspace.pane_route(PaneSlot::Secondary),
            Some(
                WorkspaceRoute::Overview
                    | WorkspaceRoute::Hub { .. }
                    | WorkspaceRoute::Template { .. }
            )
        );
        if either_is_overview {
            inner = inner.child(panels::optical_bezel(s, p, split_vp));
        }
    } else {
        let switcher_h = if show_section_switcher { 32.0 } else { 0.0 };
        // On Site Summary the one-line banner takes the config ribbon's place, so it costs no extra height.
        let banner_h = if !s.is_peeking_running_crawl()
            || (content_w >= 1120.0 && matches!(single_route, WorkspaceRoute::Overview))
        {
            0.0
        } else {
            54.0
        };
        let drawer_h = if s.activity_drawer_open { 180.0 } else { 0.0 }
            + if s.ledger_open { 215.0 } else { 0.0 };
        let single_vp = ViewportLayout::from_size((
            content_w,
            (vp.height - 38.0 - switcher_h - update_ribbon_h - banner_h - drawer_h).max(320.0),
        ));
        if let Some(banner) = crawl_progress::live_crawl_progress_banner(s, p, single_vp) {
            inner = inner.child(banner);
        }
        inner = inner.child(render_pane(s, p, active_pane, single_vp, false));
        if let Some(drawer) = panels::scoped_ledger_drawer(s, p, vp) {
            inner = inner.child(drawer);
        }
        if matches!(
            single_route,
            WorkspaceRoute::Overview
                | WorkspaceRoute::Hub { .. }
                | WorkspaceRoute::Template { .. }
        ) {
            inner = inner.child(panels::optical_bezel(s, p, single_vp));
        }
    }

    let workspace = if constrained {
        row()
            .key("workspace-body")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(vp.shell_pad())
            .child(spacer())
            .child(inner)
            .child(spacer())
    } else {
        col()
            .key("workspace-body")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(vp.shell_pad())
            .child(inner)
    };

    let mut shell = col()
        .key("main-shell")
        .w_full()
        .h_full()
        .fill(rgba(p.paper))
        .child(panels::top_brand_bar(s, p, vp));
    if let Some(update_ribbon) = panels::update_available_ribbon(s, p, vp) {
        shell = shell.child(update_ribbon);
    }
    if !is_cold {
        shell = shell.child(panels::workspace_tab_bar(
            s,
            p,
            vp,
            show_compact_cfg_in_tabs,
        ));
        if show_section_switcher {
            shell = shell.child(hubs::crawl_section_switcher(s, p, vp, active_pane));
        }
    }
    shell = shell.child(workspace);
    if let Some(act_drawer) = panels::activity_log_drawer(s, p, vp) {
        shell = shell.child(act_drawer);
    }
    shell = shell.child(panels::status_area_bar(s, p, vp));

    let mut root = el().key("root").w_full().h_full().child(shell);
    if s.config_modal_open {
        root = root.child(panels::config_modal(s, p, vp));
    }
    if s.connect_modal_open {
        root = root.child(panels::connect_modal(s, p, vp));
    }
    if s.settings_modal_open {
        root = root.child(panels::settings_modal(s, p, vp));
    }
    if s.export_modal_open {
        root = root.child(export_ui::export_report_modal(s, p, vp));
    }
    if let Some(filter_modal) = table_ui::column_filter_modal(s, p, vp) {
        root = root.child(filter_modal);
    }
    root
}

fn handle_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.alt && !ev.mods.ctrl && !ev.mods.logo && !ev.mods.cmd && !ev.mods.shift {
        if s.cold_start_mode
            || s.config_modal_open
            || s.connect_modal_open
            || s.settings_modal_open
            || s.export_modal_open
            || s.table_filter_modal.is_some()
        {
            return false;
        }
        let pane = s.workspace.focused_pane;
        match ev.key {
            Key::Left if s.go_back_in_pane(pane) => {
                tx.instant();
                return true;
            }
            Key::Right if s.go_forward_in_pane(pane) => {
                tx.instant();
                return true;
            }
            _ => {}
        }
    }
    false
}

fn spec() -> AppSpec<State> {
    AppSpec {
        scenes: &[
            ("seeded", |s| *s = State::seeded_sounding(false, false)),
            ("dark", |s| *s = State::seeded_sounding(true, false)),
            ("hub-arch", |s| {
                let mut st = State::seeded_sounding(false, false);
                st.open_hub_in_pane(
                    PaneSlot::Primary,
                    CrawlHub::Architecture,
                    None,
                    OpenHint::ReplacePane,
                );
                *s = st;
            }),
            ("hub-templates", |s| {
                let mut st = State::seeded_sounding(false, false);
                st.open_hub_in_pane(
                    PaneSlot::Primary,
                    CrawlHub::Templates,
                    None,
                    OpenHint::ReplacePane,
                );
                *s = st;
            }),
            ("hub-issues", |s| {
                let mut st = State::seeded_sounding(false, false);
                st.open_hub_in_pane(
                    PaneSlot::Primary,
                    CrawlHub::Issues,
                    None,
                    OpenHint::ReplacePane,
                );
                *s = st;
            }),
            ("hub-outliers", |s| {
                let mut st = State::seeded_sounding(false, false);
                st.open_hub_in_pane(
                    PaneSlot::Primary,
                    CrawlHub::Outliers,
                    None,
                    OpenHint::ReplacePane,
                );
                *s = st;
            }),
            ("hub-signals", |s| {
                let mut st = State::seeded_sounding(false, false);
                st.open_hub_in_pane(
                    PaneSlot::Primary,
                    CrawlHub::Signals,
                    None,
                    OpenHint::ReplacePane,
                );
                *s = st;
            }),
            ("export-modal", |s| {
                let mut st = State::seeded_sounding(false, false);
                st.open_export_report_modal(ReportTarget::Site);
                *s = st;
            }),
            ("healthy-skewed", |s| *s = State::seeded_healthy_skewed(false)),
            ("page-detail", |s| *s = State::seeded_page_detail(false, true)),
            ("page-detail-expanded", |s| {
                let mut st = State::seeded_page_detail(false, true);
                if let Some(pid) = st
                    .workspace
                    .pane_route(PaneSlot::Primary)
                    .and_then(WorkspaceRoute::page_id)
                    && let Some(cached) = st.page_cache.get_mut(&pid)
                {
                    let url = cached.inspector.row.url.clone();
                    if cached.content.as_ref().is_none_or(|c| !c.has_source_html) {
                        cached.content = Some(ContentAnalysis::demo_sample(&url));
                    }
                    if cached
                        .structured
                        .as_ref()
                        .is_none_or(|sd| !sd.has_source_html)
                    {
                        cached.structured = Some(StructuredDataAnalysis::demo_sample(&url));
                    }
                }
                st.toggle_callout_expanded(0);
                *s = st;
            }),
            ("page-detail-expanded-dark", |s| {
                let mut st = State::seeded_page_detail(true, true);
                if let Some(pid) = st
                    .workspace
                    .pane_route(PaneSlot::Primary)
                    .and_then(WorkspaceRoute::page_id)
                    && let Some(cached) = st.page_cache.get_mut(&pid)
                {
                    let url = cached.inspector.row.url.clone();
                    if cached.content.as_ref().is_none_or(|c| !c.has_source_html) {
                        cached.content = Some(ContentAnalysis::demo_sample(&url));
                    }
                    if cached
                        .structured
                        .as_ref()
                        .is_none_or(|sd| !sd.has_source_html)
                    {
                        cached.structured = Some(StructuredDataAnalysis::demo_sample(&url));
                    }
                }
                st.toggle_callout_expanded(0);
                *s = st;
            }),
            ("page-detail-inlinks", |s| {
                let mut st = State::seeded_page_detail(false, true);
                st.set_page_section_in_pane(PaneSlot::Primary, PageSection::Inlinks);
                *s = st;
            }),
            ("page-detail-outlinks", |s| {
                let mut st = State::seeded_page_detail(false, true);
                st.set_page_section_in_pane(PaneSlot::Primary, PageSection::Outlinks);
                *s = st;
            }),
            ("page-detail-dark", |s| *s = State::seeded_page_detail(true, true)),
            ("page-caution", |s| *s = State::seeded_page_caution(false)),
            ("page-caution-dark", |s| *s = State::seeded_page_caution(true)),
            ("page-digest", |s| {
                *s = State::seeded_page_history(false, PageSection::Overview)
            }),
            ("page-history", |s| {
                *s = State::seeded_page_history(false, PageSection::History)
            }),
            ("page-history-dark", |s| {
                *s = State::seeded_page_history(true, PageSection::History)
            }),
            ("page-content", |s| *s = State::seeded_page_content(false)),
            ("page-content-expanded", |s| {
                let mut st = State::seeded_page_content(false);
                st.expand_content_section(2);
                st.expand_content_section(3);
                *s = st;
            }),
            ("page-content-dark", |s| *s = State::seeded_page_content(true)),
            ("page-schema", |s| *s = State::seeded_schema_demo(false)),
            ("page-schema-dark", |s| *s = State::seeded_schema_demo(true)),
            ("demo-schema", |s| *s = State::seeded_schema_demo(false)),
            ("demo-schema-dark", |s| *s = State::seeded_schema_demo(true)),
            ("cutaway-schema", |s| *s = State::seeded_cutaway_schema(false)),
            ("cutaway-blueprint", |s| {
                *s = State::seeded_cutaway_blueprint(false)
            }),
            ("split-compare-runs", |s| {
                *s = State::seeded_split_compare_runs(false)
            }),
            ("multi-run-hub", |s| {
                let mut st = State::seeded_multi_run_history(false);
                st.cold_start_mode = true;
                *s = st;
            }),
            ("tabs-and-path", |s| *s = State::seeded_tabs_and_path(false)),
            ("split-master-detail", |s| {
                *s = State::seeded_split_master_detail(false)
            }),
            ("split-compare", |s| *s = State::seeded_split_compare(false)),
            ("split-compare-dark", |s| {
                *s = State::seeded_split_compare(true)
            }),
            ("activity-drawer", |s| *s = State::seeded_activity_drawer(false)),
            ("settings", |s| *s = State::seeded_settings(false)),
            ("flow", |s| *s = State::seeded_flow(false)),
            ("connected", |s| *s = State::seeded_sounding(false, true)),
            ("connected-dark", |s| *s = State::seeded_sounding(true, true)),
            ("cutaway", |s| *s = State::seeded_cutaway(false)),
            ("ledger", |s| *s = State::seeded_ledger(false)),
            ("config", |s| *s = State::seeded_config(false)),
            ("hydration", |s| *s = State::seeded_hydration(false)),
            ("cold-start", |s| *s = State::seeded_cold_start(false)),
            ("cold-start-dark", |s| *s = State::seeded_cold_start(true)),
            ("mascot-gallery", |s| {
                let mut st = State::empty();
                st.dark = false;
                st.mascot_gallery_preview = true;
                *s = st;
            }),
            ("mascot-gallery-dark", |s| {
                let mut st = State::empty();
                st.dark = true;
                st.mascot_gallery_preview = true;
                *s = st;
            }),
            ("connect-mcp", |s| {
                *s = State::seeded_connect_modal(false, UnlockIntent::AskMcp)
            }),
            ("connect-mcp-dark", |s| {
                *s = State::seeded_connect_modal(true, UnlockIntent::AskMcp)
            }),
            ("table-filter-modal", |s| {
                let mut st = State::seeded_sounding(false, false);
                st.open_hub_in_pane(
                    PaneSlot::Primary,
                    CrawlHub::Templates,
                    None,
                    OpenHint::ReplacePane,
                );
                let sheet = crawl_app_api::sheet_templates(&st.sounding);
                st.toggle_table_value_filter("hub-templates", 0, "Template", "/products/*");
                st.set_table_sort("hub-templates", 4, "Avg TTFB (ms)", true);
                st.open_table_filter_modal(
                    "hub-templates".into(),
                    "Templates Directory".into(),
                    sheet,
                    0,
                );
                *s = st;
            }),
            ("table-filter-modal-dark", |s| {
                let mut st = State::seeded_sounding(true, false);
                st.open_hub_in_pane(
                    PaneSlot::Primary,
                    CrawlHub::Templates,
                    None,
                    OpenHint::ReplacePane,
                );
                let sheet = crawl_app_api::sheet_templates(&st.sounding);
                st.toggle_table_value_filter("hub-templates", 0, "Template", "/products/*");
                st.set_table_sort("hub-templates", 4, "Avg TTFB (ms)", true);
                st.open_table_filter_modal(
                    "hub-templates".into(),
                    "Templates Directory".into(),
                    sheet,
                    4,
                );
                *s = st;
            }),
            ("crawl-loading", |s| {
                *s = State::seeded_live_crawl(false, false, false);
            }),
            ("crawl-loading-dark", |s| {
                *s = State::seeded_live_crawl(true, false, true);
            }),
            ("crawl-running-banner", |s| {
                *s = State::seeded_live_crawl(false, true, false);
            }),
            ("update-banner", |s| {
                *s = State::seeded_update_banner(false, false);
            }),
            ("update-banner-dark", |s| {
                *s = State::seeded_update_banner(true, false);
            }),
            ("update-banner-dev", |s| {
                *s = State::seeded_update_banner(false, true);
            }),
            ("empty", |s| *s = State::empty()),
        ],
        setup: Some(|s, _waker| {
            // Runs after startup / scene setup; in-memory demo scenes are no-ops here.
            s.app.check_for_updates(false);
            s.update_status = s.app.update_status();
        }),
        poll: Some(poll),
        on_key: Some(handle_key),
        fonts: theme::BRAND_FONTS,
        families: theme::BRAND_FAMILIES,
        ..AppSpec::new(
            AppChannel::current().window_title(),
            (1220.0, 740.0),
            State::interactive_default,
            view,
        )
    }
}

fn main() {
    let channel = AppChannel::current();
    rune::set_app_id(channel.app_id());
    App::new(spec())
        .app_id(channel.app_id())
        .strict_keys(true)
        .run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crawl_app_api::{OpenBehavior, PageRow};
    use rune::{Env, Runtime};

    #[test]
    fn sounding_desk_renders_active_crawl_header_settings_and_activity_drawer() {
        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        assert!(rt.find("active-crawl-pill").is_some());
        assert!(rt.find("theme-toggle").is_none(), "Dark button removed from top bar");
        assert!(rt.find("ws-home-crawls").is_some());
        assert!(rt.find("workspace-tab-bar").is_some());
        assert!(rt.find("verdict-strip").is_some());
        assert!(rt.find("crawl-config-ribbon").is_some());
        assert!(rt.find("sounding-canvas-pane").is_some());
        assert!(rt.find("cause-card-1").is_some());
        assert!(rt.find("proof-bench").is_some());
        assert!(rt.find("status-bar").is_some());
        assert!(!rt.state.ledger_open, "raw ledger stays tucked by default");

        // Open Settings modal from bottom Status Area and switch theme + navigation policy
        let (sx, sy) = rt.find("open-settings-btn").expect("settings button");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.settings_modal_open);
        assert!(rt.find("settings-modal-card").is_some());

        let (dx, dy) = rt.find("settings-theme-dark").expect("dark theme option");
        rt.pointer_down(dx, dy);
        rt.pointer_up(dx, dy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.dark);

        let (px, py) = rt.find("settings-policy-inplace").expect("in-place policy option");
        rt.pointer_down(px, py);
        rt.pointer_up(px, py);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.workspace.open_behavior, OpenBehavior::InPlace);

        let (cx, cy) = rt.find("settings-close").expect("close settings");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.settings_modal_open);

        // Expand Activity Log drawer from Status Area
        let (ax, ay) = rt.find("activity-toggle-btn").expect("activity toggle");
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.activity_drawer_open);
        assert!(rt.find("activity-log-drawer").is_some());

        // Jump to Crawls Hub via < Crawls button
        let (hx, hy) = rt.find("ws-home-crawls").expect("crawls home button");
        rt.pointer_down(hx, hy);
        rt.pointer_up(hx, hy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.cold_start_mode);
        assert!(rt.find("cold-start-sheet").is_some());
    }

    #[test]
    fn conservative_config_ribbon_and_modal_switch_presets_cleanly() {
        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert_eq!(
            rt.state.crawl_config.matching_preset(),
            Some(CrawlPreset::Conservative)
        );
        assert_eq!(rt.state.crawl_config.max_pages, 250);

        let (ox, oy) = rt.find("open-config-modal").expect("open config button");
        rt.pointer_down(ox, oy);
        rt.pointer_up(ox, oy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.config_modal_open);
        assert!(rt.find("config-modal-card").is_some());

        let (fx, fy) = rt.find("cfg-preset-Fast").expect("Fast preset card");
        rt.pointer_down(fx, fy);
        rt.pointer_up(fx, fy);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.crawl_config.matching_preset(), Some(CrawlPreset::Fast));
        assert_eq!(rt.state.crawl_config.max_pages, 10_000);

        let (ax, ay) = rt.find("cfg-apply").expect("Apply button");
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.config_modal_open);
    }

    #[test]
    fn two_click_flow_zooms_horizon_to_cutaway_to_scoped_ledger_to_blueprint() {
        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        // Click 1: open Template Cutaway for /products/* via header click.
        let prod_idx = rt
            .state
            .sounding
            .templates
            .iter()
            .position(|t| t.id == "/products/*")
            .expect("/products/* template");
        let (tx, ty) = rt
            .find(&format!("tpl-col-head-{prod_idx}"))
            .expect("template header");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("template-cutaway-pane").is_some());

        // Click 2: click top anomaly bucket -> opens Scoped Virtualized Ledger for ONLY that fault.
        let (bx, by) = rt.find("bucket-0").expect("anomaly bucket");
        rt.pointer_down(bx, by);
        rt.pointer_up(bx, by);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.ledger_open);
        assert!(rt.find("scoped-ledger-panel").is_some());
        assert_eq!(rt.state.slice.total_matching, 4);
    }

    #[test]
    fn contextual_cloud_unlocks_open_matching_intent_and_hide_when_connected() {
        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("unlock-gsc-clicks").is_some());
        assert!(rt.find("unlock-semantic-links").is_some());
        assert!(rt.find("unlock-ask-mcp").is_some());

        // Trigger via Action Dock Cloud MCP button
        let (mx, my) = rt.find("action-mcp-handoff").expect("Cloud MCP action");
        rt.pointer_down(mx, my);
        rt.pointer_up(mx, my);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.connect_modal_open);
        assert_eq!(rt.state.connect_intent, UnlockIntent::AskMcp);

        let mut connected_rt = Runtime::new(
            State::seeded_sounding(false, true),
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        connected_rt.frame(0.0);
        assert_eq!(connected_rt.state.lens, OpticalLens::Demand);
        assert!(connected_rt.find("unlock-gsc-clicks").is_none());
        assert!(connected_rt.find("cloud-connected-card").is_some());
    }

    #[test]
    fn scoped_ledger_virtualizes_10k_rows_and_scrolls_deep() {
        let mut state = State::seeded_sounding(false, false);
        let total = 10_000usize;
        let rows: Vec<PageRow> = (0..total)
            .map(|i| PageRow {
                id: (i + 1) as i64,
                url: format!("https://scale.test/products/item-{i:05}"),
                final_url: format!("https://scale.test/products/item-{i:05}"),
                status_code: if i % 97 == 0 { 404 } else { 200 },
                depth: (i % 5) as u32,
                title: Some(format!("Running Product #{i}")),
                h1: Some(format!("Running Product #{i}")),
                word_count: 450 + (i % 1200) as u32,
                internal_links_count: 14,
                external_links_count: 2,
                redirect_hops: 0,
                issues_count: usize::from(i % 97 == 0),
                critical_count: usize::from(i % 97 == 0),
                response_time_ms: 48,
                overlay: None,
            })
            .collect();
        state.ledger_open = true;
        state.slice = PageSlice {
            total_matching: total,
            offset: 0,
            rows,
        };
        state.rows_version = 99;

        let mut rt = Runtime::new(
            state,
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        let mounted_ids = |rt: &Runtime<State>| -> Vec<i64> {
            rt.elements()
                .into_iter()
                .filter_map(|e| {
                    e.path
                        .rsplit('/')
                        .next()
                        .and_then(|seg| seg.strip_prefix("url-row-"))
                        .and_then(|num| num.parse::<i64>().ok())
                })
                .collect()
        };

        let initial = mounted_ids(&rt);
        assert!(!initial.is_empty() && initial.len() < 120);
        assert!(rt.find("url-row-1").is_some());
        assert!(rt.find("url-row-5000").is_none());

        rt.update(|_, tx| tx.scroll_to_instant("url-scroll", 0.0, 170_000.0));
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }

        let deep = mounted_ids(&rt);
        assert!(!deep.is_empty() && deep.len() < 120);
        assert!(rt.find("url-row-1").is_none());
        let min_id = *deep.iter().min().expect("deep rows");
        assert!(min_id >= 4_000, "expected scrolled rows >= 4000, got {min_id}");
    }

    #[test]
    fn cold_start_sheet_shows_silhouettes_and_conservative_presets() {
        let mut rt = Runtime::new(
            State::seeded_cold_start(false),
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("cold-start-sheet").is_some());
        assert!(rt.find("silhouette-1").is_some());
        assert!(rt.find("cold-preset-Conservative").is_some());
    }

    #[test]
    fn healthy_skewed_scene_folds_sitewide_info_and_fits_laptop_viewport() {
        let mut rt = Runtime::new(
            State::seeded_healthy_skewed(false),
            view,
            (1220.0, 740.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert_eq!(rt.state.sounding.root_causes.len(), 1);
        assert_eq!(rt.state.sounding.root_causes[0].template_id, "Sitewide");
        assert!(rt.find("m-alt").is_some());
        assert!(rt.find("rail-arch-summary").is_some());
        assert!(rt.find("optical-bezel").is_some());
        assert!(rt.find("toggle-ledger-btn").is_some());
        assert!(rt.find("action-mcp-handoff").is_some());
    }

    #[test]
    fn structural_up_level_walk_climbs_page_to_template_to_overview_and_switches_tabs() {
        let mut rt = Runtime::new(
            State::seeded_sounding(false, true),
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        // Jump straight from Overview outlier to Page Detail (opens a new workspace tab!)
        let (ox, oy) = rt.find("outlier-row-0").expect("first outlier row");
        rt.pointer_down(ox, oy);
        rt.pointer_up(ox, oy);
        rt.frame(1.0 / 60.0);

        assert_eq!(rt.state.workspace.tabs.len(), 2);
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Page { .. }
        ));
        assert!(rt.find("page-detail-view").is_some());
        assert!(rt.find("detail-digest-card").is_some());
        assert!(rt.find("detail-serp-preview").is_some());
        assert!(rt.find("detail-benchmark-card").is_some());
        assert!(rt.find("detail-tech-drawer").is_none());

        // Progressive disclosure: click Show details -> expands passing technical drawer
        let (dx, dy) = rt.find("detail-toggle-tech").expect("toggle tech details");
        rt.pointer_down(dx, dy);
        rt.pointer_up(dx, dy);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("detail-tech-drawer").is_some());

        // Switch to full Incoming Links tab
        let (ix, iy) = rt.find("detail-tab-inlinks").expect("inlinks tab");
        rt.pointer_down(ix, iy);
        rt.pointer_up(ix, iy);
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Page {
                section: PageSection::Inlinks,
                ..
            }
        ));
        assert!(rt.find("detail-full-inlinks-card").is_some());

        // Switch to full Outgoing Links tab
        let (tx, ty) = rt.find("detail-tab-outlinks").expect("outlinks tab");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Page {
                section: PageSection::Outlinks,
                ..
            }
        ));
        assert!(rt.find("detail-full-outlinks-card").is_some());

        // First Up goes to structural parent Template Cutaway (NOT chronological browser Back!)
        let (ux, uy) = rt.find("pane-up-btn").expect("structural Up button");
        rt.pointer_down(ux, uy);
        rt.pointer_up(ux, uy);
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Template { .. }
        ));
        assert!(rt.find("template-cutaway-pane").is_some());

        // Second Up climbs cleanly back to pinned Overview
        let (ux2, uy2) = rt.find("pane-up-btn").expect("second Up button");
        rt.pointer_down(ux2, uy2);
        rt.pointer_up(ux2, uy2);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.workspace.focused_route(), &WorkspaceRoute::Overview);
        assert!(rt.find("verdict-strip").is_some());
    }

    #[test]
    fn split_view_supports_master_detail_and_side_by_side_page_comparison() {
        // 1) Master-Detail Split: Overview left + clicking outlier updates right pane
        let mut md = Runtime::new(
            State::seeded_split_master_detail(false),
            view,
            (1560.0, 900.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        md.frame(0.0);
        assert!(md.state.workspace.is_split());
        assert!(md.find("split-view-container").is_some());
        assert!(md.find("pane-primary").is_some());
        assert!(md.find("pane-secondary").is_some());
        assert!(md.find("verdict-strip").is_some());
        assert!(md.find("page-detail-view").is_some());

        // 2) Side-by-Side Page Comparison: two Page Detail panes + live PageComparisonDelta strip
        let mut cmp = Runtime::new(
            State::seeded_split_compare(false),
            view,
            (1560.0, 900.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        cmp.frame(0.0);
        assert!(cmp.find("page-comparison-delta").is_some());
        let left_pid = cmp
            .state
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id);
        let right_pid = cmp
            .state
            .workspace
            .pane_route(PaneSlot::Secondary)
            .and_then(WorkspaceRoute::page_id);
        assert!(left_pid.is_some() && right_pid.is_some() && left_pid != right_pid);

        // Swap panes cleanly via tab bar Swap button
        let (sx, sy) = cmp.find("ws-split-swap").expect("swap panes button");
        cmp.pointer_down(sx, sy);
        cmp.pointer_up(sx, sy);
        cmp.frame(1.0 / 60.0);
        assert_eq!(
            cmp.state
                .workspace
                .pane_route(PaneSlot::Primary)
                .and_then(WorkspaceRoute::page_id),
            right_pid
        );

        // Close split cleanly
        let (cx, cy) = cmp.find("ws-split-toggle").expect("split toggle button");
        cmp.pointer_down(cx, cy);
        cmp.pointer_up(cx, cy);
        cmp.frame(1.0 / 60.0);
        assert!(!cmp.state.workspace.is_split());
        assert!(cmp.find("split-view-container").is_none());
    }

    #[test]
    fn responsive_layout_adapts_cleanly_at_medium_and_compact_widths() {
        for (w, h) in [(800.0, 900.0), (580.0, 880.0)] {
            let mut rt = Runtime::new(
                State::seeded_healthy_skewed(false),
                view,
                (w, h),
                Env {
                    system_dark: false,
                    scale: 1.0,
                },
            );
            rt.frame(0.0);
            assert!(rt.find("top-bar").is_some());
            assert!(rt.find("crawl-config-ribbon").is_some());
            assert!(rt.find("verdict-strip").is_some());
            assert!(rt.find("sounding-canvas-pane").is_some());
            assert!(rt.find("optical-bezel").is_some());
        }

        let mut detail_rt = Runtime::new(
            State::seeded_page_detail(false, true),
            view,
            (800.0, 900.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        detail_rt.frame(0.0);
        assert!(detail_rt.find("page-detail-view").is_some());
        assert!(detail_rt.find("detail-serp-preview").is_some());
        assert!(detail_rt.find("detail-tab-inlinks").is_some());
    }

    #[test]
    fn alt_arrow_and_toolbar_back_forward_replays_navigation_history() {
        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(handle_key);
        rt.frame(0.0);

        // Start on Overview -> drill into a Template -> drill into a Page
        let first_tpl = rt.state.sounding.templates[0].id.clone();
        rt.state
            .open_template_in_pane(PaneSlot::Primary, first_tpl.clone(), OpenHint::Auto);
        let first_pid = rt.state.slice.rows[0].id;
        rt.state
            .open_page_in_pane(PaneSlot::Primary, first_pid, OpenHint::Auto);
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Page { .. })
        ));
        assert!(rt.find("ws-nav-back").is_some());
        assert!(rt.find("ws-nav-forward").is_some());

        // Press Alt + Left -> jumps back to Template
        let alt_mods = rune::Mods {
            alt: true,
            ..rune::Mods::default()
        };
        rt.key(KeyEvent {
            key: Key::Left,
            mods: alt_mods,
        });
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Template { template_id }) if template_id == &first_tpl
        ));

        // Press Alt + Left again -> jumps back to Overview
        rt.key(KeyEvent {
            key: Key::Left,
            mods: alt_mods,
        });
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Overview)
        ));

        // Press Alt + Right -> jumps forward to Template
        rt.key(KeyEvent {
            key: Key::Right,
            mods: alt_mods,
        });
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Template { .. })
        ));

        // Click toolbar forward button -> jumps forward back to Page
        let (fx, fy) = rt.find("ws-nav-forward").expect("forward nav button");
        rt.pointer_down(fx, fy);
        rt.pointer_up(fx, fy);
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Page { page_id, .. }) if *page_id == first_pid
        ));
    }

    #[test]
    fn multi_crawl_page_digest_history_timeline_and_split_run_compare_work_end_to_end() {
        // 1. Multi-run Crawls Hub lists all 5 timestamped crawls
        let mut hub_state = State::seeded_multi_run_history(false);
        hub_state.cold_start_mode = true;
        let mut hub = Runtime::new(
            hub_state,
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        hub.frame(0.0);
        assert_eq!(hub.state.silhouettes.len(), 5);
        for sil in &hub.state.silhouettes {
            assert!(sil.started_at_unix_ms > 0);
            assert!(hub.find(&format!("silhouette-{}", sil.run_id)).is_some());
        }

        // 2. Page Digest view shows score/checklist/callouts + evolution preview
        let mut rt = Runtime::new(
            State::seeded_page_history(false, PageSection::Overview),
            view,
            (1440.0, 900.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("page-detail-view").is_some());
        assert!(rt.find("detail-contract-checklist").is_some());
        assert!(rt.find("detail-digest-card").is_some());
        assert!(rt.find("detail-evolution-preview").is_some());
        assert!(rt.find("hero-evolution-pill").is_some());
        assert!(rt.find("detail-tab-history").is_some());

        // 3. Click History tab -> shows 4 GPU sparklines and 5 run timeline cards
        let (hx, hy) = rt.find("detail-tab-history").expect("history tab");
        rt.pointer_down(hx, hy);
        rt.pointer_up(hx, hy);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("detail-full-history-card").is_some());
        assert!(rt.find("history-sparkline-grid").is_some());
        assert!(rt.find("spark-ttfb").is_some());
        assert!(rt.find("spark-words").is_some());
        assert!(rt.find("spark-inlinks").is_some());
        assert!(rt.find("spark-issues").is_some());
        assert!(rt.find("hist-run-5").is_some());
        assert!(rt.find("hist-run-1").is_some());

        // 4. Click || Compare on Run #4 (visible right below Run #5) -> opens Split View Run #5 vs Run #4
        let (cx, cy) = rt
            .find("hist-compare-4")
            .expect("compare run 4 button");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.workspace.is_split());
        assert!(rt.find("split-view-container").is_some());
        assert!(rt.find("page-comparison-delta").is_some());
    }

    #[test]
    fn page_content_scene_renders_structure_and_expands_section_on_click() {
        let mut rt = Runtime::new(
            State::seeded_page_content(false),
            view,
            (1340.0, 1280.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        assert!(rt.find("detail-tab-content").is_some());
        assert!(rt.find("crumb-crawls-home").is_some());
        assert!(rt.find("content-metrics-strip").is_some());
        assert!(rt.find("content-flow-minimap").is_some());
        assert!(rt.find("content-linked-targets-card").is_some());
        assert!(rt.find("content-lints-card").is_some());
        assert!(rt.find("content-terms-card").is_some());
        assert!(rt.find("content-outline-tree").is_some());
        assert!(rt.find("content-filter-links").is_some());
        assert!(rt.find("content-expand-all").is_some());
        assert!(rt.find("content-chrome-headings").is_some());
        assert!(rt.find("content-sec-body-2").is_none());

        let (sx, sy) = rt.find("content-sec-2").expect("section 2 row");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("content-sec-body-2").is_some());
        assert!(rt.find("content-sec-highlights-2").is_some());

        // Clicking Crawls breadcrumb returns cleanly to Crawls Dashboard Home
        let (hx, hy) = rt.find("crumb-crawls-home").expect("crawls home crumb");
        rt.pointer_down(hx, hy);
        rt.pointer_up(hx, hy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.cold_start_mode);
        assert!(rt.find("cold-start-sheet").is_some());

        // Clicking Return to active crawl restores the exact open Content tab
        let (rx, ry) = rt
            .find("return-active-crawl-btn")
            .expect("return to active crawl button");
        rt.pointer_down(rx, ry);
        rt.pointer_up(rx, ry);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.cold_start_mode);
        let (ex, ey) = rt.find("content-expand-all").expect("expand all button");
        rt.pointer_down(ex, ey);
        rt.pointer_up(ex, ey);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("content-sec-body-3").is_some());

        // Clicking a lint linked to a specific section expands that section cleanly
        let active_pid = rt
            .state
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id)
            .expect("active page id");
        let target_lint = rt
            .state
            .page_cache
            .get(&active_pid)
            .and_then(|c| c.content.as_ref())
            .and_then(|ca| {
                ca.lints
                    .iter()
                    .enumerate()
                    .find_map(|(idx, l)| l.section_order.map(|ord| (idx, ord)))
            });
        if let Some((lint_idx, sec_ord)) = target_lint {
            let body_key = format!("content-sec-body-{sec_ord}");
            let lint_key = format!("content-lint-{lint_idx}");
            if sec_ord != 2 {
                assert!(rt.find(&body_key).is_none());
            }
            let (lx, ly) = rt.find(&lint_key).expect("targeted content lint");
            rt.pointer_down(lx, ly);
            rt.pointer_up(lx, ly);
            rt.frame(1.0 / 60.0);
            assert!(rt.find(&body_key).is_some());
        }

        // Verify real multi-run seeded HTML generates non-empty section diffs end-to-end
        let hist_rt = State::seeded_page_history(false, PageSection::History);
        let h_pid = hist_rt
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id)
            .expect("history page id");
        let total_section_diffs: usize = hist_rt
            .page_cache
            .get(&h_pid)
            .map(|c| c.history.transitions.iter().map(|t| t.section_diffs.len()).sum())
            .unwrap_or(0);
        assert!(
            total_section_diffs >= 3,
            "expected real SQLite gzipped HTML section diffs across 5 runs, got {total_section_diffs}"
        );

        // Dark mode variant renders without panicking or missing keys
        let mut dark_rt = Runtime::new(
            State::seeded_page_content(true),
            view,
            (1340.0, 920.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        dark_rt.frame(0.0);
        assert!(dark_rt.find("content-metrics-strip").is_some());
        assert!(dark_rt.find("content-terms-card").is_some());
        assert!(dark_rt.find("content-outline-tree").is_some());
    }

    #[test]
    fn cutaway_blueprint_scene_renders_consensus_and_outliers() {
        let mut rt = Runtime::new(
            State::seeded_cutaway_blueprint(false),
            view,
            (1340.0, 920.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        assert!(rt.find("template-cutaway-pane").is_some());
        assert!(rt.find("cutaway-content-blueprint").is_some());
        assert!(rt.find("bp-consensus-0").is_some());
        assert!(rt.find("bp-outlier-0").is_some());
        assert!(rt.find("bp-outlier-1").is_some());

        // Clicking an outlier page drills directly into Page Detail
        let (ox, oy) = rt.find("bp-outlier-0").expect("first outlier row");
        rt.pointer_down(ox, oy);
        rt.pointer_up(ox, oy);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("page-detail-view").is_some());
    }

    #[test]
    fn history_section_diffs_render_in_preview_and_timeline() {
        use crawl_app_api::{SectionDiff, SectionDiffKind};

        let mut st = State::seeded_page_history(false, PageSection::Overview);
        let pid = st
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id)
            .expect("active page id");
        if let Some(cached) = st.page_cache.get_mut(&pid)
            && let Some(tr) = cached.history.transitions.last_mut()
        {
            tr.section_diffs = vec![
                SectionDiff {
                    kind: SectionDiffKind::Added,
                    level: 2,
                    heading_text: "Pricing & Warranty".into(),
                    word_diff: 140,
                    internal_link_diff: 2,
                    summary: "Added Pricing & Warranty".into(),
                },
                SectionDiff {
                    kind: SectionDiffKind::Edited,
                    level: 2,
                    heading_text: "Sizing, Drop & Outsole Specs".into(),
                    word_diff: 35,
                    internal_link_diff: 0,
                    summary: "Edited specs".into(),
                },
                SectionDiff {
                    kind: SectionDiffKind::Removed,
                    level: 3,
                    heading_text: "Legacy Foam Notes".into(),
                    word_diff: -85,
                    internal_link_diff: 0,
                    summary: "Removed legacy notes".into(),
                },
            ];
        }

        let mut rt = Runtime::new(
            st,
            view,
            (1440.0, 900.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("evo-secdiff-0").is_some());
        assert!(rt.find("evo-secdiff-1").is_some());
        assert!(rt.find("evo-secdiff-2").is_none(), "preview caps at 2 section diffs");

        let (hx, hy) = rt.find("detail-tab-history").expect("history tab");
        rt.pointer_down(hx, hy);
        rt.pointer_up(hx, hy);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("hist-secdiff-5-0-0").is_some());
        assert!(rt.find("hist-secdiff-5-0-1").is_some());
        assert!(rt.find("hist-secdiff-5-1-0").is_some());
    }

    #[test]
    fn always_visible_gutter_scrollbars_render_and_scroll_in_content_and_ledger() {
        let find_by_suffix = |rt: &Runtime<State>, suffix: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.path.ends_with(suffix))
                .unwrap_or_else(|| panic!("expected element ending with `{suffix}`"))
        };

        // 1. Overflowing Content Structure tab shows an always-visible gutter scrollbar cleanly beside the viewport
        let mut content_rt = Runtime::new(
            State::seeded_page_content(false),
            view,
            (1340.0, 720.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        content_rt.frame(0.0);
        for _ in 0..4 {
            content_rt.frame(1.0 / 60.0);
        }

        let vp_el = find_by_suffix(&content_rt, "/detail-content-scroll");
        let track_el = find_by_suffix(&content_rt, "/detail-content-scroll-scroll-area/scroll-bar");
        let thumb_before = find_by_suffix(
            &content_rt,
            "/detail-content-scroll-scroll-area/scroll-bar/thumb-slot/thumb",
        );
        let metrics_before = find_by_suffix(&content_rt, "/content-metrics-strip");

        assert!(
            track_el.rect[3] > 80.0,
            "expected overflowing content scrollbar track height > 80, got {:?}",
            track_el.rect
        );
        assert!(
            (track_el.rect[2] - theme::SCROLLBAR_GUTTER).abs() < 0.5,
            "expected gutter width {}, got {}",
            theme::SCROLLBAR_GUTTER,
            track_el.rect[2]
        );
        assert!(
            (track_el.rect[0] - (vp_el.rect[0] + vp_el.rect[2])).abs() < 0.5,
            "gutter scrollbar must sit beside viewport without overlap: vp={:?}, track={:?}",
            vp_el.rect,
            track_el.rect
        );
        assert!(
            track_el.opacity > 0.99,
            "always-visible scrollbar must rest at full opacity, got {}",
            track_el.opacity
        );
        assert!(
            thumb_before.rect[3] >= 24.0,
            "expected visible thumb height, got {:?}",
            thumb_before.rect
        );

        content_rt.update(|_, tx| tx.scroll_to_instant("detail-content-scroll", 0.0, 320.0));
        for _ in 0..6 {
            content_rt.frame(1.0 / 60.0);
        }

        let metrics_after = find_by_suffix(&content_rt, "/content-metrics-strip");
        let thumb_after = find_by_suffix(
            &content_rt,
            "/detail-content-scroll-scroll-area/scroll-bar/thumb-slot/thumb",
        );
        assert!(
            metrics_after.rect[1] < metrics_before.rect[1] - 100.0,
            "expected content to scroll upward: before={}, after={}",
            metrics_before.rect[1],
            metrics_after.rect[1]
        );
        assert!(
            thumb_after.rect[1] > thumb_before.rect[1] + 5.0,
            "expected scrollbar thumb to move downward: before={}, after={}",
            thumb_before.rect[1],
            thumb_after.rect[1]
        );

        // 2. Overflowing URL Ledger preserves the exact `url-scroll` key and attaches a gutter scrollbar
        let mut ledger_state = State::seeded_ledger(false);
        let rows: Vec<PageRow> = (0..60)
            .map(|i| PageRow {
                id: (i + 1) as i64,
                url: format!("https://scale.test/guides/article-{i:03}"),
                final_url: format!("https://scale.test/guides/article-{i:03}"),
                status_code: 200,
                depth: (i % 4) as u32,
                title: Some(format!("SEO Guide #{i}")),
                h1: Some(format!("SEO Guide #{i}")),
                word_count: 850,
                internal_links_count: 10,
                external_links_count: 2,
                redirect_hops: 0,
                issues_count: 0,
                critical_count: 0,
                response_time_ms: 42,
                overlay: None,
            })
            .collect();
        ledger_state.slice = PageSlice {
            total_matching: rows.len(),
            offset: 0,
            rows,
        };
        ledger_state.rows_version = 77;

        let mut ledger_rt = Runtime::new(
            ledger_state,
            view,
            (1340.0, 840.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        ledger_rt.frame(0.0);
        for _ in 0..4 {
            ledger_rt.frame(1.0 / 60.0);
        }

        let url_vp = find_by_suffix(&ledger_rt, "/url-scroll");
        let url_track = find_by_suffix(&ledger_rt, "/url-scroll-scroll-area/scroll-bar");
        let url_thumb_before = find_by_suffix(
            &ledger_rt,
            "/url-scroll-scroll-area/scroll-bar/thumb-slot/thumb",
        );
        assert!(url_track.rect[3] > 60.0, "expected ledger scrollbar track height > 60");
        assert!(url_track.opacity > 0.99, "expected always-visible ledger scrollbar");
        assert!(
            (url_track.rect[0] - (url_vp.rect[0] + url_vp.rect[2])).abs() < 0.5,
            "ledger gutter scrollbar must sit beside viewport: vp={:?}, track={:?}",
            url_vp.rect,
            url_track.rect
        );

        ledger_rt.update(|_, tx| tx.scroll_to_instant("url-scroll", 0.0, 900.0));
        for _ in 0..6 {
            ledger_rt.frame(1.0 / 60.0);
        }
        let url_thumb_after = find_by_suffix(
            &ledger_rt,
            "/url-scroll-scroll-area/scroll-bar/thumb-slot/thumb",
        );
        assert!(
            url_thumb_after.rect[1] > url_thumb_before.rect[1] + 5.0,
            "expected ledger thumb to move downward: before={}, after={}",
            url_thumb_before.rect[1],
            url_thumb_after.rect[1]
        );
        assert!(
            ledger_rt.find("url-row-1").is_none(),
            "expected top virtualized row to scroll out of view"
        );

        // 3. Split compare view gives Primary and Secondary panes unique scrollbar keys
        let mut split_rt = Runtime::new(
            State::seeded_split_compare(false),
            view,
            (1560.0, 760.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        split_rt.frame(0.0);
        for _ in 0..4 {
            split_rt.frame(1.0 / 60.0);
        }
        let primary_track = find_by_suffix(&split_rt, "/page-detail-scroll-scroll-area/scroll-bar");
        let secondary_track =
            find_by_suffix(&split_rt, "/page-detail-scroll-secondary-scroll-area/scroll-bar");
        assert!(primary_track.rect[3] > 80.0);
        assert!(secondary_track.rect[3] > 80.0);
        assert!(secondary_track.rect[0] > primary_track.rect[0] + 200.0);
    }

    #[test]
    fn schema_tab_renders_rich_results_social_parity_entities_and_scrollbar() {
        let find_by_suffix = |rt: &Runtime<State>, suffix: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.path.ends_with(suffix))
                .unwrap_or_else(|| panic!("expected element ending with `{suffix}`"))
        };

        // 1. Overflowing Schema & Rich tab renders all 5 sections + always-visible gutter scrollbar
        let mut rt = Runtime::new(
            State::seeded_schema_demo(false),
            view,
            (1340.0, 720.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }

        assert!(rt.find("detail-tab-schema").is_some());
        assert!(rt.find("header-schema-pill").is_some());
        assert!(rt.find("schema-metrics-strip").is_some());
        assert!(rt.find("schema-metric-health").is_some());
        assert!(rt.find("schema-metric-rich").is_some());
        assert!(rt.find("schema-metric-social").is_some());
        assert!(rt.find("schema-metric-parity").is_some());
        assert!(rt.find("schema-rich-results-card").is_some());
        assert!(rt.find("schema-rich-card-0").is_some());
        assert!(rt.find("schema-social-preview").is_some());
        assert!(rt.find("schema-parity-matrix").is_some());
        assert!(rt.find("schema-parity-0").is_some());
        assert!(rt.find("schema-findings-card").is_some());
        assert!(rt.find("schema-entities-card").is_some());
        assert!(rt.find("schema-filter-all").is_some());
        assert!(rt.find("schema-filter-issues").is_some());
        assert!(rt.find("schema-filter-jsonld").is_some());
        assert!(rt.find("schema-filter-microdata").is_some());
        assert!(rt.find("schema-filter-rdfa").is_some());
        assert!(rt.find("schema-expand-all-btn").is_some());
        assert!(rt.find("schema-jsonld-blocks-card").is_some());
        assert!(rt.find("schema-discovery-card").is_some());

        let vp_el = find_by_suffix(&rt, "/detail-schema-scroll");
        let track_el = find_by_suffix(&rt, "/detail-schema-scroll-scroll-area/scroll-bar");
        let thumb_before = find_by_suffix(
            &rt,
            "/detail-schema-scroll-scroll-area/scroll-bar/thumb-slot/thumb",
        );
        let metrics_before = find_by_suffix(&rt, "/schema-metrics-strip");

        assert!(
            track_el.rect[3] > 80.0,
            "expected overflowing schema scrollbar track height > 80, got {:?}",
            track_el.rect
        );
        assert!(
            (track_el.rect[2] - theme::SCROLLBAR_GUTTER).abs() < 0.5,
            "expected gutter width {}, got {}",
            theme::SCROLLBAR_GUTTER,
            track_el.rect[2]
        );
        assert!(
            (track_el.rect[0] - (vp_el.rect[0] + vp_el.rect[2])).abs() < 0.5,
            "gutter scrollbar must sit beside viewport without overlap: vp={:?}, track={:?}",
            vp_el.rect,
            track_el.rect
        );
        assert!(
            track_el.opacity > 0.99,
            "always-visible scrollbar must rest at full opacity, got {}",
            track_el.opacity
        );

        // Scroll downward cleanly via tx.scroll_to_instant
        rt.update(|_, tx| tx.scroll_to_instant("detail-schema-scroll", 0.0, 340.0));
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
        let metrics_after = find_by_suffix(&rt, "/schema-metrics-strip");
        let thumb_after = find_by_suffix(
            &rt,
            "/detail-schema-scroll-scroll-area/scroll-bar/thumb-slot/thumb",
        );
        assert!(
            metrics_after.rect[1] < metrics_before.rect[1] - 100.0,
            "expected schema content to scroll upward: before={}, after={}",
            metrics_before.rect[1],
            metrics_after.rect[1]
        );
        assert!(
            thumb_after.rect[1] > thumb_before.rect[1] + 5.0,
            "expected schema scrollbar thumb to move downward: before={}, after={}",
            thumb_before.rect[1],
            thumb_after.rect[1]
        );

        // 2. Interactive filters, Expand/Collapse All, and Rich Result focus on a tall viewport
        let mut tall = Runtime::new(
            State::seeded_schema_demo(false),
            view,
            (1340.0, 1600.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        tall.frame(0.0);

        let first_entity_id = {
            let pid = tall
                .state
                .workspace
                .pane_route(PaneSlot::Primary)
                .and_then(WorkspaceRoute::page_id)
                .expect("active page id");
            tall.state
                .page_cache
                .get(&pid)
                .and_then(|c| c.structured.as_ref())
                .and_then(|sd| sd.entities.first())
                .map(|e| e.id.clone())
                .expect("first schema entity")
        };
        let first_body_key = format!("schema-entity-body-{first_entity_id}");
        assert!(
            tall.find(&first_body_key).is_some(),
            "first entity should be auto-expanded"
        );

        // Toggle Issues Only filter
        let (fx, fy) = tall.find("schema-filter-issues").expect("issues filter");
        tall.pointer_down(fx, fy);
        tall.pointer_up(fx, fy);
        tall.frame(1.0 / 60.0);
        assert_eq!(tall.state.schema_filter, SchemaEntityFilter::IssuesOnly);

        // Clicking a Rich Result card resets filter to All and expands its target entity
        let (rx, ry) = tall.find("schema-rich-card-0").expect("first rich card");
        tall.pointer_down(rx, ry);
        tall.pointer_up(rx, ry);
        tall.frame(1.0 / 60.0);
        assert_eq!(tall.state.schema_filter, SchemaEntityFilter::All);
        assert!(tall.find(&first_body_key).is_some());

        // Toggle Expand All -> Collapse All -> Expand All
        let (ex, ey) = tall.find("schema-expand-all-btn").expect("expand all btn");
        tall.pointer_down(ex, ey);
        tall.pointer_up(ex, ey);
        tall.frame(1.0 / 60.0);
        if tall.state.schema_expand_all {
            // Second click collapses all visible entities
            let (ex2, ey2) = tall.find("schema-expand-all-btn").expect("collapse all btn");
            tall.pointer_down(ex2, ey2);
            tall.pointer_up(ex2, ey2);
            tall.frame(1.0 / 60.0);
        }
        assert!(
            tall.find(&first_body_key).is_none(),
            "collapsing all should hide entity property drawer"
        );

        // Expand All restores entity property drawers
        let (ex3, ey3) = tall.find("schema-expand-all-btn").expect("re-expand all btn");
        tall.pointer_down(ex3, ey3);
        tall.pointer_up(ex3, ey3);
        tall.frame(1.0 / 60.0);
        assert!(tall.state.schema_expand_all);
        assert!(tall.find(&first_body_key).is_some());

        // Dark mode variant renders cleanly with zero missing keys
        let mut dark_rt = Runtime::new(
            State::seeded_schema_demo(true),
            view,
            (1340.0, 920.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        dark_rt.frame(0.0);
        assert!(dark_rt.find("schema-metrics-strip").is_some());
        assert!(dark_rt.find("schema-rich-results-card").is_some());
        assert!(dark_rt.find("schema-social-preview").is_some());
        assert!(dark_rt.find("schema-entities-card").is_some());
    }

    #[test]
    fn template_cutaway_renders_schema_coverage_and_opens_outlier_on_schema_tab() {
        // 1. Template Cutaway renders real Template Schema & Rich Coverage card on /software/*
        let mut rt = Runtime::new(
            State::seeded_cutaway_schema(false),
            view,
            (1340.0, 1400.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }

        assert!(rt.find("template-cutaway-pane").is_some());
        assert!(rt.find("cutaway-schema-blueprint").is_some());
        assert!(rt.find("sbp-syntax-err-pill").is_some());
        assert!(rt.find("sbp-type-0").is_some());
        assert!(rt.find("sbp-missing-fields").is_some());
        assert!(rt.find("sbp-outlier-0").is_some());

        // Scroll cutaway buckets slightly so outlier row is comfortably inside visible viewport before clicking
        rt.update(|_, tx| tx.scroll_to_instant("cutaway-buckets-scroll", 0.0, 320.0));
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }

        let (ox, oy) = rt.find("sbp-outlier-0").expect("first schema outlier row");
        rt.pointer_down(ox, oy);
        rt.pointer_up(ox, oy);
        rt.frame(1.0 / 60.0);

        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Page {
                section: PageSection::Schema,
                ..
            }
        ));
        assert!(rt.find("schema-metrics-strip").is_some());
        // First outlier (/software/app-19) has a real JSON-LD parse error -> raw block is auto-expanded!
        assert!(rt.find("schema-jsonld-block-body-0").is_some());

        // 2. History tab renders real schema_diffs across runs & header-schema-pill jumps to Schema tab
        let mut hist_rt = Runtime::new(
            State::seeded_page_history(false, PageSection::History),
            view,
            (1440.0, 1400.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        hist_rt.frame(0.0);
        assert!(hist_rt.find("detail-full-history-card").is_some());
        assert!(
            hist_rt.find("hist-schemadiff-2-0-0").is_some(),
            "expected Run #1 -> Run #2 schema diff chip in History timeline"
        );
        assert!(
            hist_rt.find("hist-schemadiff-3-0-0").is_some(),
            "expected Run #2 -> Run #3 schema diff chip in History timeline"
        );

        let (px, py) = hist_rt
            .find("header-schema-pill")
            .expect("clickable header Schema contract pill");
        hist_rt.pointer_down(px, py);
        hist_rt.pointer_up(px, py);
        hist_rt.frame(1.0 / 60.0);
        assert!(matches!(
            hist_rt.state.workspace.focused_route(),
            WorkspaceRoute::Page {
                section: PageSection::Schema,
                ..
            }
        ));
        assert!(hist_rt.find("schema-metrics-strip").is_some());
    }

    #[test]
    fn single_pane_canvas_width_is_consistent_across_overview_template_and_page() {
        let width_of = |rt: &Runtime<State>, key: &str| -> f32 {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("expected element with key `{key}`"))
                .rect[2]
        };

        let mut rt = Runtime::new(
            State::seeded_sounding(false, true),
            view,
            (2200.0, 1100.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("verdict-strip").is_some());

        let overview_w = width_of(&rt, "workspace-inner");
        assert!(
            (overview_w - theme::CANVAS_MAX_WIDTH).abs() < 0.5,
            "expected Overview workspace-inner width {}, got {overview_w}",
            theme::CANVAS_MAX_WIDTH
        );

        // Switch to Template Cutaway -> exact same canvas width
        rt.update(|s, tx| {
            s.open_template_in_pane(PaneSlot::Primary, "/products/*".into(), OpenHint::Auto);
            tx.instant();
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.find("template-cutaway-pane").is_some());
        let template_w = width_of(&rt, "workspace-inner");
        assert!(
            (template_w - overview_w).abs() < 0.5,
            "expected Template workspace-inner width {overview_w}, got {template_w}"
        );

        // Switch to Page Detail -> exact same canvas width across Digest & Schema
        let prod_id = rt
            .state
            .slice
            .rows
            .iter()
            .find(|r| r.url.contains("/products/trail-runner-v4"))
            .or_else(|| rt.state.slice.rows.first())
            .map(|r| r.id)
            .expect("product page id");
        rt.update(|s, tx| {
            s.open_page_in_pane(PaneSlot::Primary, prod_id, OpenHint::Auto);
            tx.instant();
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.find("page-detail-view").is_some());
        let page_w = width_of(&rt, "workspace-inner");
        assert!(
            (page_w - overview_w).abs() < 0.5,
            "expected Page workspace-inner width {overview_w}, got {page_w}"
        );

        // Schema tab must also span the full uniform canvas width (no stale 1200px cap)
        rt.update(|s, tx| {
            if let Some(cached) = s.page_cache.get_mut(&prod_id)
                && cached
                    .structured
                    .as_ref()
                    .is_none_or(|sd| !sd.has_source_html)
            {
                let url = cached.inspector.row.url.clone();
                cached.structured = Some(StructuredDataAnalysis::demo_sample(&url));
            }
            s.set_page_section_in_pane(PaneSlot::Primary, PageSection::Schema);
            tx.instant();
        });
        rt.frame(1.0 / 60.0);
        let schema_w = width_of(&rt, "workspace-inner");
        let schema_strip_w = width_of(&rt, "schema-metrics-strip");
        assert!(
            (schema_w - overview_w).abs() < 0.5,
            "expected Schema workspace-inner width {overview_w}, got {schema_w}"
        );
        assert!(
            schema_strip_w > 1400.0,
            "expected schema-metrics-strip to fill uniform canvas width (> 1400), got {schema_strip_w}"
        );
    }

    #[test]
    fn header_height_hierarchy_steps_down_cleanly_from_top_bar_to_tabs_to_path_bar() {
        let rect_of = |rt: &Runtime<State>, key: &str| -> [f32; 4] {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("expected element with key `{key}`"))
                .rect
        };

        let mut rt = Runtime::new(
            State::seeded_page_detail(false, true),
            view,
            (2200.0, 1100.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        let top_bar = rect_of(&rt, "top-bar");
        let active_pill = rect_of(&rt, "active-crawl-pill");
        let tab_bar = rect_of(&rt, "workspace-tab-bar");
        let path_bar = rect_of(&rt, "structural-path-bar");
        let up_btn = rect_of(&rt, "pane-up-btn");
        let refetch_btn = rect_of(&rt, "detail-reverify-url");

        assert!(
            top_bar[3] >= 50.0,
            "expected top-bar height >= 50, got {}",
            top_bar[3]
        );
        assert!(
            active_pill[2] <= 620.5,
            "expected active-crawl-pill capped <= 620px on wide screen, got {}",
            active_pill[2]
        );
        assert!(
            tab_bar[3] <= 36.0,
            "expected workspace-tab-bar height <= 36, got {}",
            tab_bar[3]
        );
        assert!(
            path_bar[3] <= 30.0,
            "expected structural-path-bar height <= 30, got {}",
            path_bar[3]
        );
        assert!(
            top_bar[3] > tab_bar[3] && tab_bar[3] > path_bar[3],
            "expected strict height step-down top ({}) > tabs ({}) > path ({})",
            top_bar[3],
            tab_bar[3],
            path_bar[3]
        );
        assert!(
            (up_btn[3] - 24.0).abs() < 0.5 && (refetch_btn[3] - 24.0).abs() < 0.5,
            "expected uniform 24pt inline controls in path bar, got up={}, refetch={}",
            up_btn[3],
            refetch_btn[3]
        );
    }

    #[test]
    fn clickable_page_title_returns_to_digest_and_tabs_show_clear_link_labels() {
        let mut rt = Runtime::new(
            State::seeded_page_detail(false, true),
            view,
            (1440.0, 960.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.state
            .set_page_section_in_pane(PaneSlot::Primary, PageSection::Outlinks);
        rt.frame(0.0);

        let elems = rt.elements();
        let inlinks_tab = elems
            .iter()
            .find(|e| e.key.as_deref() == Some("detail-tab-inlinks"))
            .expect("detail-tab-inlinks");
        let outlinks_tab = elems
            .iter()
            .find(|e| e.key.as_deref() == Some("detail-tab-outlinks"))
            .expect("detail-tab-outlinks");

        let in_lbl = inlinks_tab.label.as_deref().unwrap_or("");
        let out_lbl = outlinks_tab.label.as_deref().unwrap_or("");
        assert!(
            in_lbl.contains("Incoming Links"),
            "expected Incoming Links tab label, got `{in_lbl}`"
        );
        assert!(
            out_lbl.contains("Outgoing Links"),
            "expected Outgoing Links tab label, got `{out_lbl}`"
        );
        assert!(rt.find("detail-full-outlinks-card").is_some());

        // Clicking the page title returns cleanly to PageSection::Overview
        let (tx, ty) = rt
            .find("detail-hero-title-btn")
            .expect("clickable page title button");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(1.0 / 60.0);

        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Page {
                section: PageSection::Overview,
                ..
            }
        ));
        assert!(rt.find("detail-links-preview-card").is_some());
        assert!(rt.find("detail-pulse-card").is_some());

        // Clicking Pulse Schema row switches to Schema, and clicking title returns to Overview again
        let (sx, sy) = rt
            .find("pulse-jump-schema")
            .expect("pulse schema jump row");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Page {
                section: PageSection::Schema,
                ..
            }
        ));

        let (tx2, ty2) = rt
            .find("detail-hero-title-btn")
            .expect("clickable page title button on schema");
        rt.pointer_down(tx2, ty2);
        rt.pointer_up(tx2, ty2);
        rt.frame(1.0 / 60.0);
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Page {
                section: PageSection::Overview,
                ..
            }
        ));
    }

    #[test]
    fn outlinks_view_renders_status_badges_and_filters_redirects_and_broken_links() {
        let mut rt = Runtime::new(
            State::seeded_page_detail(false, true),
            view,
            (1440.0, 1000.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.state
            .set_page_section_in_pane(PaneSlot::Primary, PageSection::Outlinks);
        rt.frame(0.0);

        let pid = rt
            .state
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id)
            .expect("active page id");
        let (expected_total, expected_redirects, expected_broken) = {
            let detail = &rt.state.page_cache.get(&pid).expect("cached page").inspector;
            let total = detail.outlinks.len();
            let redir = detail
                .outlinks
                .iter()
                .filter(|l| {
                    detail
                        .status_for_url(&l.target_url)
                        .is_some_and(LinkStatusInfo::is_redirect)
                })
                .count();
            let broken = detail
                .outlinks
                .iter()
                .filter(|l| {
                    detail
                        .status_for_url(&l.target_url)
                        .is_some_and(LinkStatusInfo::is_broken)
                })
                .count();
            (total, redir, broken)
        };
        assert!(expected_redirects >= 1, "demo page must include at least one 3xx redirect");
        assert!(expected_broken >= 1, "demo page must include at least one 4xx broken link");

        let count_outlink_rows = |rt: &Runtime<State>| -> usize {
            rt.elements()
                .into_iter()
                .filter(|e| {
                    !e.exiting
                        && e.key
                            .as_deref()
                            .is_some_and(|k| k.starts_with("full-outlink-"))
                })
                .count()
        };
        let has_rendered_text = |rt: &Runtime<State>, needle: &str| -> bool {
            rt.elements().into_iter().any(|e| {
                !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(needle))
            })
        };

        assert!(rt.find("detail-full-outlinks-card").is_some());
        assert!(rt.find("outlinks-probe-btn").is_some());
        assert_eq!(count_outlink_rows(&rt), expected_total);
        assert!(
            has_rendered_text(&rt, "301 \u{2192} 200"),
            "expected `301 → 200` status badge on Outgoing Links view"
        );
        assert!(
            has_rendered_text(&rt, "404"),
            "expected `404` status badge on Outgoing Links view"
        );

        // Filter to 3xx Redirects only
        let (rx, ry) = rt
            .find("outlink-filter-redirects")
            .expect("redirects filter pill");
        rt.pointer_down(rx, ry);
        rt.pointer_up(rx, ry);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.outlink_filter, OutlinkFilter::Redirects);
        assert_eq!(count_outlink_rows(&rt), expected_redirects);
        assert!(has_rendered_text(&rt, "301 \u{2192} 200"));

        // Filter to 4xx/5xx Broken only
        let (bx, by) = rt
            .find("outlink-filter-broken")
            .expect("broken filter pill");
        rt.pointer_down(bx, by);
        rt.pointer_up(bx, by);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.outlink_filter, OutlinkFilter::Broken);
        assert_eq!(count_outlink_rows(&rt), expected_broken);
        assert!(has_rendered_text(&rt, "404"));
        assert!(!has_rendered_text(&rt, "301 \u{2192} 200"));

        // Reset back to All
        let (ax, ay) = rt.find("outlink-filter-all").expect("all filter pill");
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.outlink_filter, OutlinkFilter::All);
        assert_eq!(count_outlink_rows(&rt), expected_total);

        // Switch to Incoming Links tab -> verify STATUS column header and rows render cleanly
        let (ix, iy) = rt.find("detail-tab-inlinks").expect("inlinks tab");
        rt.pointer_down(ix, iy);
        rt.pointer_up(ix, iy);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("detail-full-inlinks-card").is_some());
        assert!(has_rendered_text(&rt, "STATUS"));
    }

    #[test]
    fn needs_attention_callouts_expand_inline_evidence_and_run_follow_up_actions() {
        let mut st = State::seeded_page_history(false, PageSection::Overview);
        let pid = st
            .workspace
            .pane_route(PaneSlot::Primary)
            .and_then(WorkspaceRoute::page_id)
            .expect("active page id");
        if let Some(cached) = st.page_cache.get_mut(&pid) {
            let url = cached.inspector.row.url.clone();
            cached.content = Some(ContentAnalysis::demo_sample(&url));
            cached.structured = Some(StructuredDataAnalysis::demo_sample(&url));
        }

        let mut rt = Runtime::new(
            st,
            view,
            (1440.0, 1080.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        let has_rendered_text = |rt: &Runtime<State>, needle: &str| -> bool {
            rt.elements().into_iter().any(|e| {
                !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(needle))
            })
        };

        let callout_count = rt
            .elements()
            .into_iter()
            .filter(|e| {
                !e.exiting
                    && e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("digest-callout-toggle-"))
            })
            .count();
        assert!(
            callout_count >= 2,
            "expected at least 2 seeded Needs Attention callouts, got {callout_count}"
        );
        assert!(
            rt.find("digest-callout-body-0").is_none(),
            "callout detail drawer should start collapsed"
        );
        assert!(rt.find("attention-expand-all-btn").is_some());

        // 1. Clicking digest-callout-toggle-0 mounts digest-callout-body-0 with explanation & evidence.
        let (tx, ty) = rt
            .find("digest-callout-toggle-0")
            .expect("callout 0 toggle");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(1.0 / 60.0);

        assert!(rt.state.expanded_callouts.contains(&0));
        assert!(
            rt.find("digest-callout-body-0").is_some(),
            "expected callout 0 detail drawer to mount after click"
        );
        assert!(
            has_rendered_text(&rt, "WHAT THIS MEANS"),
            "expected WHAT THIS MEANS section inside expanded callout"
        );
        assert!(
            has_rendered_text(&rt, "EVIDENCE"),
            "expected EVIDENCE section inside expanded callout"
        );
        assert!(
            has_rendered_text(&rt, "HOW TO FIX"),
            "expected HOW TO FIX section inside expanded callout"
        );

        // 2. Clicking attention-expand-all-btn expands all callouts, and clicking again collapses them.
        let (ex, ey) = rt
            .find("attention-expand-all-btn")
            .expect("expand all button");
        rt.pointer_down(ex, ey);
        rt.pointer_up(ex, ey);
        rt.frame(1.0 / 60.0);

        assert_eq!(rt.state.expanded_callouts.len(), callout_count);
        for i in 0..callout_count {
            assert!(
                rt.find(&format!("digest-callout-body-{i}")).is_some(),
                "expected callout body {i} to be mounted after Expand all"
            );
        }
        assert!(has_rendered_text(&rt, "Collapse all"));

        let (ex2, ey2) = rt
            .find("attention-expand-all-btn")
            .expect("collapse all button");
        rt.pointer_down(ex2, ey2);
        rt.pointer_up(ex2, ey2);
        rt.frame(1.0 / 60.0);

        assert!(rt.state.expanded_callouts.is_empty());
        assert!(rt.find("digest-callout-body-0").is_none());
        assert!(has_rendered_text(&rt, "Expand all"));

        // 3. Re-open callout 0 and click its follow-up action button.
        let (tx2, ty2) = rt
            .find("digest-callout-toggle-0")
            .expect("callout 0 toggle reopen");
        rt.pointer_down(tx2, ty2);
        rt.pointer_up(tx2, ty2);
        rt.frame(1.0 / 60.0);

        let before_section = match rt.state.workspace.pane_route(PaneSlot::Primary) {
            Some(WorkspaceRoute::Page { section, .. }) => Some(*section),
            _ => None,
        };
        let before_tech = rt.state.detail_show_all_tech;
        let (ax, ay) = rt
            .find("digest-callout-action-0")
            .expect("callout 0 follow-up action button");
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(1.0 / 60.0);

        let after_section = match rt.state.workspace.pane_route(PaneSlot::Primary) {
            Some(WorkspaceRoute::Page { section, .. }) => Some(*section),
            _ => None,
        };
        assert!(
            after_section != before_section
                || rt.state.detail_show_all_tech != before_tech
                || rt.state.verify_in_progress,
            "clicking digest-callout-action-0 must execute its follow-up action"
        );

        // 4. Verify all typed CalloutAction variants execute cleanly.
        rt.state.content_links_only = true;
        rt.state.execute_callout_action(
            PaneSlot::Primary,
            CalloutAction::OpenContent {
                section_index: Some(2),
            },
        );
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Page {
                section: PageSection::Content,
                ..
            })
        ));
        assert!(
            !rt.state.content_links_only,
            "targeting a specific content section should clear links_only filter"
        );
        assert!(rt.state.expanded_content_sections.contains(&2));

        // OpenSchema with a matching entity type never collapses an already default-expanded entity,
        // and expands a previously collapsed entity.
        let target_entity = rt
            .state
            .page_cache
            .get(&pid)
            .and_then(|c| c.structured.as_ref())
            .and_then(|sd| sd.entities.iter().enumerate().next())
            .map(|(idx, e)| (idx, e.id.clone(), e.primary_type.clone()))
            .expect("demo schema entity");
        rt.state.execute_callout_action(
            PaneSlot::Primary,
            CalloutAction::OpenSchema {
                entity_type: Some(target_entity.2.clone()),
                issues_only: true,
            },
        );
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Page {
                section: PageSection::Schema,
                ..
            })
        ));
        assert_eq!(rt.state.schema_filter, SchemaEntityFilter::IssuesOnly);
        {
            let sd = rt
                .state
                .page_cache
                .get(&pid)
                .and_then(|c| c.structured.as_ref())
                .expect("cached schema");
            assert!(
                schema_view::is_entity_expanded(&rt.state, target_entity.0, &sd.entities[target_entity.0]),
                "OpenSchema must keep default-expanded entity expanded"
            );
        }

        // Manually collapse that entity, then ensure OpenSchema re-expands it cleanly.
        rt.state.toggle_schema_entity(&target_entity.1);
        rt.state.execute_callout_action(
            PaneSlot::Primary,
            CalloutAction::OpenSchema {
                entity_type: Some(target_entity.2),
                issues_only: false,
            },
        );
        assert_eq!(rt.state.schema_filter, SchemaEntityFilter::All);
        {
            let sd = rt
                .state
                .page_cache
                .get(&pid)
                .and_then(|c| c.structured.as_ref())
                .expect("cached schema");
            assert!(
                schema_view::is_entity_expanded(&rt.state, target_entity.0, &sd.entities[target_entity.0]),
                "OpenSchema must re-expand a previously collapsed matching entity"
            );
        }

        rt.state
            .execute_callout_action(PaneSlot::Primary, CalloutAction::OpenInlinks);
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Page {
                section: PageSection::Inlinks,
                ..
            })
        ));

        rt.state.execute_callout_action(
            PaneSlot::Primary,
            CalloutAction::OpenOutlinks {
                filter_redirects: true,
                filter_broken: false,
            },
        );
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Page {
                section: PageSection::Outlinks,
                ..
            })
        ));
        assert_eq!(rt.state.outlink_filter, OutlinkFilter::Redirects);

        rt.state.execute_callout_action(
            PaneSlot::Primary,
            CalloutAction::OpenOutlinks {
                filter_redirects: true,
                filter_broken: true,
            },
        );
        assert_eq!(rt.state.outlink_filter, OutlinkFilter::Broken);

        rt.state
            .execute_callout_action(PaneSlot::Primary, CalloutAction::OpenHistory);
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Page {
                section: PageSection::History,
                ..
            })
        ));

        rt.state.detail_show_all_tech = false;
        rt.state
            .execute_callout_action(PaneSlot::Primary, CalloutAction::ExpandTechnicalMeta);
        assert!(rt.state.detail_show_all_tech);

        rt.state.verify_in_progress = false;
        rt.state
            .execute_callout_action(PaneSlot::Primary, CalloutAction::ReverifyLive);
        assert!(rt.state.verify_in_progress);

        // 5. Expanded callouts clear when opening a different page so indices never bleed across pages.
        rt.state.expanded_callouts.insert(0);
        assert!(!rt.state.expanded_callouts.is_empty());
        if let Some(other_pid) = rt
            .state
            .slice
            .rows
            .iter()
            .find(|r| r.id != pid)
            .map(|r| r.id)
        {
            rt.state
                .open_page_in_pane(PaneSlot::Primary, other_pid, OpenHint::Auto);
            assert!(
                rt.state.expanded_callouts.is_empty(),
                "opening a different page must clear expanded_callouts"
            );
        }

        // OpenTemplate navigates up from Page to parent Template view.
        rt.state
            .execute_callout_action(PaneSlot::Primary, CalloutAction::OpenTemplate);
        assert!(matches!(
            rt.state.workspace.pane_route(PaneSlot::Primary),
            Some(WorkspaceRoute::Template { .. })
        ));
    }

    #[test]
    fn site_summary_cards_and_section_switcher_drill_into_all_five_hubs() {
        let click = |rt: &mut Runtime<State>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("expected element with key `{key}`"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        };

        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1440.0, 960.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        // Overview renders the slim crawl section switcher, all 5 card drill-downs, and per-chart export bars.
        assert!(rt.find("crawl-section-switcher").is_some());
        for key in [
            "card-open-hub-arch",
            "card-open-hub-templates",
            "card-open-hub-issues",
            "card-open-hub-outliers",
            "card-open-hub-signals",
            "exp-ov-depth-csv",
            "exp-ov-depth-xlsx",
            "exp-ov-depth-txt",
            "exp-ov-templates-csv",
            "exp-ov-templates-xlsx",
            "exp-ov-templates-txt",
            "exp-ov-causes-csv",
            "exp-ov-causes-xlsx",
            "exp-ov-causes-txt",
            "exp-ov-outliers-csv",
            "exp-ov-outliers-xlsx",
            "exp-ov-outliers-txt",
            "exp-ov-signals-csv",
            "exp-ov-signals-xlsx",
            "exp-ov-signals-txt",
            "top-export-report-btn",
            "bezel-export-report-btn",
        ] {
            assert!(rt.find(key).is_some(), "expected `{key}` on Site Summary");
        }

        // 1. Click card-open-hub-arch -> opens Architecture Hub and filters URLs when clicking a matrix cell.
        click(&mut rt, "card-open-hub-arch");
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Hub {
                hub: CrawlHub::Architecture,
                ..
            }
        ));
        assert!(rt.find("hub-arch-matrix-card").is_some());
        assert!(rt.find("hub-arch-urls-card").is_some());
        let all_arch_count = rt.state.hub_arch_pages.len();
        assert!(all_arch_count > 0, "expected seeded architecture pages");

        let (target_tidx, target_d, expected_cell_count) = rt
            .state
            .sounding
            .templates
            .iter()
            .enumerate()
            .find_map(|(tidx, tpl)| {
                tpl.depth_cells
                    .iter()
                    .enumerate()
                    .find(|(_, c)| c.total > 0 && c.total < all_arch_count)
                    .map(|(d, c)| (tidx, d, c.total))
            })
            .expect("non-empty depth matrix cell");
        click(&mut rt, &format!("arch-cell-{target_tidx}-{target_d}"));
        assert_eq!(rt.state.hub_arch_depth, Some(target_d));
        assert_eq!(
            rt.state.hub_arch_template.as_deref(),
            Some(rt.state.sounding.templates[target_tidx].id.as_str())
        );
        assert_eq!(rt.state.hub_arch_pages.len(), expected_cell_count);
        assert!(rt.find("hub-arch-urls-card").is_some());

        // 2. Switch to Templates Hub via section switcher and test sorting.
        click(&mut rt, "nav-sec-templates");
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Hub {
                hub: CrawlHub::Templates,
                ..
            }
        ));
        assert!(rt.find("hub-templates-table-card").is_some());
        assert_eq!(rt.state.hub_templates_sort, TemplateSortCol::Pages);
        click(&mut rt, "tpl-sort-depth");
        assert_eq!(rt.state.hub_templates_sort, TemplateSortCol::Depth);
        assert!(rt.state.hub_templates_desc);
        click(&mut rt, "tpl-sort-depth");
        assert!(!rt.state.hub_templates_desc);

        // 3. Switch to Issues Hub via section switcher and test severity filtering.
        click(&mut rt, "nav-sec-issues");
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Hub {
                hub: CrawlHub::Issues,
                ..
            }
        ));
        assert!(rt.find("hub-issues-toolbar").is_some());
        assert!(rt.find("hub-issues-list-card").is_some());
        click(&mut rt, "issues-filter-critical");
        assert_eq!(rt.state.hub_issues_severity, Some(IssueSeverity::Critical));
        click(&mut rt, "issues-filter-all");
        assert_eq!(rt.state.hub_issues_severity, None);

        // 4. Switch to Outliers Hub via section switcher and test mode switching.
        click(&mut rt, "nav-sec-outliers");
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Hub {
                hub: CrawlHub::Outliers,
                ..
            }
        ));
        assert!(rt.find("hub-outliers-table-card").is_some());
        click(&mut rt, "outliers-mode-deep");
        assert_eq!(rt.state.hub_outliers_mode, OutliersHubMode::Deep);
        click(&mut rt, "outliers-mode-broken");
        assert_eq!(rt.state.hub_outliers_mode, OutliersHubMode::Broken);

        // 5. Switch to Signals Hub via section switcher and test corridor selection.
        click(&mut rt, "nav-sec-signals");
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Hub {
                hub: CrawlHub::Signals,
                ..
            }
        ));
        assert!(rt.find("hub-signals-ttfb-card").is_some());
        assert!(rt.find("hub-signals-corridors-card").is_some());
        if rt.state.sounding.corridors.len() >= 2 {
            let expected = (
                rt.state.sounding.corridors[1].from_template.clone(),
                rt.state.sounding.corridors[1].to_template.clone(),
            );
            click(&mut rt, "signals-corridor-row-1");
            assert_eq!(rt.state.hub_signals_corridor, Some(expected));
        }

        // Return to Site Summary via switcher and verify clicking a depth axis label opens Architecture Hub pre-focused.
        click(&mut rt, "nav-sec-summary");
        assert_eq!(rt.state.workspace.focused_route(), &WorkspaceRoute::Overview);
        click(&mut rt, "depth-lbl-1");
        assert!(matches!(
            rt.state.workspace.focused_route(),
            WorkspaceRoute::Hub {
                hub: CrawlHub::Architecture,
                focus: Some(f),
            } if f == "D1"
        ));
        assert_eq!(rt.state.hub_arch_depth, Some(1));
    }

    #[test]
    fn chart_bars_are_clickable_like_their_labels() {
        let click = |rt: &mut Runtime<State>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("expected element with key `{key}`"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        };
        let runtime = |state: State| {
            let mut rt = Runtime::new(
                state,
                view,
                (1440.0, 800.0),
                Env {
                    system_dark: false,
                    scale: 1.0,
                },
            );
            rt.frame(0.0);
            rt
        };

        // Structure columns and Flow columns open the Architecture Hub on their own depth.
        for (state, key) in [
            (State::seeded_sounding(false, false), "depth-bar-2"),
            (State::seeded_flow(false), "depth-flow-bar-2"),
        ] {
            let mut rt = runtime(state);
            click(&mut rt, key);
            assert!(
                matches!(
                    rt.state.workspace.focused_route(),
                    WorkspaceRoute::Hub {
                        hub: CrawlHub::Architecture,
                        focus: Some(f),
                    } if f == "D2"
                ),
                "{key} must open the Architecture Hub on D2"
            );
            assert_eq!(rt.state.hub_arch_depth, Some(2));

            // The small profile bars under the matrix filter by depth, and a second click clears it.
            click(&mut rt, "arch-profile-bar-3");
            assert_eq!(rt.state.hub_arch_depth, Some(3));
            click(&mut rt, "arch-profile-bar-3");
            assert_eq!(rt.state.hub_arch_depth, None);
        }

        // Site Summary TTFB bars filter the URL Ledger to that exact response-time bucket.
        // In seeded_sounding: buckets are [5 (<100ms), 13 (100-199ms), 2 (200-399ms), 0, 0].
        let mut rt = runtime(State::seeded_sounding(false, false));
        let expected_buckets = rt.state.sounding.latency_histogram.buckets;
        assert!(expected_buckets[0] > 0 && expected_buckets[1] > 0 && expected_buckets[2] > 0);
        assert_eq!(expected_buckets[3], 0);
        assert_eq!(expected_buckets[4], 0);

        // Zero-count buckets on Site Summary are non-clickable and leave the ledger closed.
        click(&mut rt, "ov-ttfb-bar-3");
        assert!(!rt.state.ledger_open, "0-page TTFB bucket must not open ledger");
        click(&mut rt, "ov-ttfb-bar-4");
        assert!(!rt.state.ledger_open, "0-page TTFB bucket must not open ledger");

        // Clicking a populated Site Summary TTFB bar opens the ledger scoped to that bucket.
        click(&mut rt, "ov-ttfb-bar-1");
        assert!(rt.state.ledger_open);
        assert_eq!(rt.state.ledger_min_ttfb_ms, Some(100));
        assert_eq!(rt.state.ledger_max_ttfb_ms, Some(199));
        assert_eq!(rt.state.slice.total_matching, expected_buckets[1]);
        assert!(
            rt.state
                .slice
                .rows
                .iter()
                .all(|r| (100..=199).contains(&r.response_time_ms))
        );

        // Signals & Links TTFB rows open the exact same filtered ledger and ignore 0-page rows.
        let mut signals_state = State::seeded_sounding(false, false);
        signals_state.open_hub_in_pane(PaneSlot::Primary, CrawlHub::Signals, None, OpenHint::Auto);
        let mut rt = runtime(signals_state);
        click(&mut rt, "signals-ttfb-bucket-3");
        assert!(!rt.state.ledger_open, "0-page Signals TTFB row must not be clickable");
        click(&mut rt, "signals-ttfb-bucket-4");
        assert!(!rt.state.ledger_open, "0-page Signals TTFB row must not be clickable");

        for (bucket_idx, lo, hi) in [
            (0usize, None, Some(99u64)),
            (1usize, Some(100u64), Some(199u64)),
            (2usize, Some(200u64), Some(399u64)),
        ] {
            click(&mut rt, &format!("signals-ttfb-bucket-{bucket_idx}"));
            assert!(rt.state.ledger_open);
            assert_eq!(rt.state.ledger_min_ttfb_ms, lo);
            assert_eq!(rt.state.ledger_max_ttfb_ms, hi);
            assert_eq!(rt.state.active_ttfb_bucket(), Some(bucket_idx));
            assert_eq!(rt.state.slice.total_matching, expected_buckets[bucket_idx]);
            for row in &rt.state.slice.rows {
                if let Some(min_v) = lo {
                    assert!(row.response_time_ms >= min_v);
                }
                if let Some(max_v) = hi {
                    assert!(row.response_time_ms <= max_v);
                }
            }
        }

        // Clearing the ledger scope resets the TTFB bounds and restores all crawled URLs.
        click(&mut rt, "ledger-clear-scope");
        assert_eq!(rt.state.ledger_min_ttfb_ms, None);
        assert_eq!(rt.state.ledger_max_ttfb_ms, None);
        assert_eq!(rt.state.active_ttfb_bucket(), None);
        assert_eq!(
            rt.state.slice.total_matching,
            rt.state.sounding.verdict.total_pages
        );
    }

    #[test]
    fn export_report_modal_opens_from_top_bar_and_page_detail_with_scoped_targets() {
        let click = |rt: &mut Runtime<State>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("expected element with key `{key}`"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        };

        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1440.0, 960.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        // 1. Open Shareable Report Export Modal from Top Brand Bar on Site Summary -> Site target.
        click(&mut rt, "top-export-report-btn");
        assert!(rt.state.export_modal_open);
        assert!(rt.find("export-report-modal").is_some());
        assert_eq!(rt.state.export_report_req.target, ReportTarget::Site);
        assert_eq!(rt.state.export_report_format, ExportFormat::Html);

        // Toggle formats: PDF -> XLSX -> HTML
        click(&mut rt, "export-fmt-pdf");
        assert_eq!(rt.state.export_report_format, ExportFormat::Pdf);
        click(&mut rt, "export-fmt-xlsx");
        assert_eq!(rt.state.export_report_format, ExportFormat::Xlsx);
        click(&mut rt, "export-fmt-html");
        assert_eq!(rt.state.export_report_format, ExportFormat::Html);

        // Toggle section checkboxes and watermark
        assert!(rt.state.export_report_req.include_architecture);
        assert!(rt.state.export_report_req.include_signals);
        assert!(rt.state.export_report_watermark);
        click(&mut rt, "export-sec-arch");
        assert!(!rt.state.export_report_req.include_architecture);
        click(&mut rt, "export-sec-signals");
        assert!(!rt.state.export_report_req.include_signals);
        click(&mut rt, "export-toggle-watermark");
        assert!(!rt.state.export_report_watermark);

        // Close modal
        click(&mut rt, "export-modal-close");
        assert!(!rt.state.export_modal_open);

        // 2. Open a Page Detail -> section switcher hides cleanly, detail-export-report scopes to Page target.
        let page_id = rt.state.slice.rows[0].id;
        rt.update(|s, tx| {
            s.open_page_in_pane(PaneSlot::Primary, page_id, OpenHint::Auto);
            tx.instant();
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.find("page-detail-view").is_some());
        assert!(
            rt.find("crawl-section-switcher").is_none(),
            "crawl section switcher stays hidden on Page Detail"
        );
        assert!(rt.find("detail-export-report").is_some());

        click(&mut rt, "detail-export-report");
        assert!(rt.state.export_modal_open);
        assert_eq!(
            rt.state.export_report_req.target,
            ReportTarget::Page { page_id }
        );
        click(&mut rt, "export-modal-close");
        assert!(!rt.state.export_modal_open);

        // 3. Switch to Outgoing Links tab -> verify exp-page-outlinks-xlsx is mounted.
        click(&mut rt, "detail-tab-outlinks");
        assert!(rt.find("detail-full-outlinks-card").is_some());
        assert!(rt.find("exp-page-outlinks-csv").is_some());
        assert!(rt.find("exp-page-outlinks-xlsx").is_some());
        assert!(rt.find("exp-page-outlinks-txt").is_some());

        // Also check Incoming Links and History export bars mount cleanly.
        click(&mut rt, "detail-tab-inlinks");
        assert!(rt.find("exp-page-inlinks-xlsx").is_some());
        click(&mut rt, "detail-tab-history");
        assert!(rt.find("exp-page-history-xlsx").is_some());
    }

    #[test]
    fn genius_w1_system_renders_plates_slots_states_and_respects_toggle() {
        use crawl_app_api::{Rgba8, VerdictTone};
        use crate::mascot::{
            GENIUS_SLOTS, GeniusPlateKind, GeniusPose, GeniusSlotId, GeniusState, plate_tokens,
            pose_icon, resolve_slot, watch_status_state, welcome_state,
        };

        // 1. All 12 W1 concrete-hex SVGs resolve valid positive viewBox dimensions & hat rules.
        for pose in GeniusPose::ALL {
            let light_ic = pose_icon(pose, false);
            let dark_ic = pose_icon(pose, true);
            assert_ne!(light_ic.name, dark_ic.name);
            let light_vb = light_ic
                .view_box()
                .unwrap_or_else(|| panic!("missing light viewBox for {pose:?}"));
            let dark_vb = dark_ic
                .view_box()
                .unwrap_or_else(|| panic!("missing dark viewBox for {pose:?}"));
            assert!(light_vb[2] > 0.0 && light_vb[3] > 0.0);
            assert!(dark_vb[2] > 0.0 && dark_vb[3] > 0.0);
        }
        assert!(GeniusPose::Desk.has_hat());
        assert!(GeniusPose::Calm.has_hat());
        assert!(GeniusPose::Waist.has_hat());
        assert!(GeniusPose::Alert.has_hat());
        assert!(!GeniusPose::Happy.has_hat());
        assert!(!GeniusPose::Sleep.has_hat());

        // 2. Exact four-ink plate tokens match manifest.json (#DDE9F2 light / #316284 moonlit dark).
        let light_plate = plate_tokens(false);
        let dark_plate = plate_tokens(true);
        assert_eq!(light_plate.ground, Rgba8::rgb(0xDD, 0xE9, 0xF2));
        assert_eq!(dark_plate.ground, Rgba8::rgb(0x31, 0x62, 0x84));
        assert_eq!(light_plate.ink, Rgba8::rgb(0x0B, 0x1F, 0x3A));
        assert_eq!(dark_plate.ink, Rgba8::rgb(0x04, 0x0D, 0x17));

        // 3. Declarative slot registry maps states -> poses + dry hints faithfully.
        assert!(GENIUS_SLOTS.len() >= 4);
        let w_watch = resolve_slot(GeniusSlotId::Welcome, welcome_state(false));
        assert_eq!(w_watch.pose, GeniusPose::Waist);
        assert_eq!(w_watch.plate, GeniusPlateKind::BookCover);
        assert!(w_watch.hint.contains("start the watch"));
        let w_clear = resolve_slot(GeniusSlotId::Welcome, welcome_state(true));
        assert_eq!(w_clear.pose, GeniusPose::Happy);
        assert_eq!(w_clear.hint, "Bridge ready.");

        let local_crawl = resolve_slot(
            GeniusSlotId::WatchStatus,
            watch_status_state(VerdictTone::Healthy, true, false, 20),
        );
        assert_eq!(local_crawl.pose, GeniusPose::Calm);
        assert_eq!(local_crawl.hint, "Crawling pages on watch.");

        let cloud_sync = resolve_slot(
            GeniusSlotId::WatchStatus,
            watch_status_state(VerdictTone::Healthy, false, true, 20),
        );
        assert_eq!(cloud_sync.pose, GeniusPose::Calm);
        assert_eq!(cloud_sync.hint, "Syncing Search Console record.");
        assert_eq!(
            resolve_slot(
                GeniusSlotId::WatchStatus,
                watch_status_state(VerdictTone::AtRisk, false, false, 20)
            )
            .pose,
            GeniusPose::Alert
        );
        assert_eq!(
            resolve_slot(
                GeniusSlotId::WatchStatus,
                watch_status_state(VerdictTone::Healthy, false, false, 20)
            )
            .pose,
            GeniusPose::Happy
        );
        assert_eq!(
            resolve_slot(
                GeniusSlotId::WatchStatus,
                watch_status_state(VerdictTone::Healthy, false, false, 0)
            )
            .pose,
            GeniusPose::Sleep
        );
        assert_eq!(
            resolve_slot(GeniusSlotId::ExportDesk, GeniusState::Watching).pose,
            GeniusPose::Desk
        );

        // 4. Cold-start, empty runs, and connect modal mount W1 framed plates cleanly.
        let mut cold_rt = Runtime::new(
            State::seeded_cold_start(false),
            view,
            (1280.0, 820.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        cold_rt.frame(0.0);
        assert!(cold_rt.state.show_mascot);
        assert!(cold_rt.find("mascot-cold-start-welcome").is_some());

        let mut empty_rt = Runtime::new(
            State::empty(),
            view,
            (1280.0, 820.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        empty_rt.frame(0.0);
        assert!(empty_rt.find("mascot-cold-start-welcome").is_some());
        assert!(empty_rt.find("mascot-cold-start-sleep").is_some());

        let mut connect_rt = Runtime::new(
            State::seeded_connect_modal(true, UnlockIntent::AskMcp),
            view,
            (1280.0, 820.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        connect_rt.frame(0.0);
        assert!(connect_rt.find("mascot-connect-welcome").is_some());

        // 5. Seeded light and dark scenes mount verdict plate, and Settings toggle hides/restores it.
        for dark in [false, true] {
            let mut rt = Runtime::new(
                State::seeded_sounding(dark, false),
                view,
                (1320.0, 820.0),
                Env {
                    system_dark: dark,
                    scale: 1.0,
                },
            );
            rt.frame(0.0);
            assert!(rt.find("mascot-verdict").is_some());

            // Open Settings modal and toggle Genius Watch Companion off.
            let (sx, sy) = rt.find("open-settings-btn").expect("settings button");
            rt.pointer_down(sx, sy);
            rt.pointer_up(sx, sy);
            rt.frame(1.0 / 60.0);
            assert!(rt.state.settings_modal_open);

            let (tx, ty) = rt
                .find("settings-toggle-mascot")
                .expect("mascot toggle button");
            rt.pointer_down(tx, ty);
            rt.pointer_up(tx, ty);
            rt.frame(1.0 / 60.0);
            assert!(!rt.state.show_mascot);
            assert!(rt.find("mascot-verdict").is_none());

            // Toggle back on and verify plate returns cleanly.
            let (tx2, ty2) = rt
                .find("settings-toggle-mascot")
                .expect("mascot toggle button");
            rt.pointer_down(tx2, ty2);
            rt.pointer_up(tx2, ty2);
            rt.frame(1.0 / 60.0);
            assert!(rt.state.show_mascot);
            assert!(rt.find("mascot-verdict").is_some());
        }
    }

    #[test]
    fn filename_sanitizer_and_external_open_path_block_windows_and_shell_hazards() {
        assert_eq!(
            sanitize_filename_segment("/?* (Params)", 48, "export"),
            "Params"
        );
        assert_eq!(
            sanitize_filename_segment("/shop?*", 48, "export"),
            "shop"
        );
        assert_eq!(
            sanitize_filename_segment("a&b|c^d%e!f<g>h\"i", 48, "export"),
            "a-b-c-d-e-f-g-h-i"
        );
        assert_eq!(
            sanitize_filename_segment("../../etc/passwd", 48, "export"),
            "etc-passwd"
        );
        assert_eq!(sanitize_filename_segment("CON", 48, "export"), "export");
        assert_eq!(sanitize_filename_segment("nul.txt", 48, "export"), "export");
        assert_eq!(sanitize_filename_segment("???***", 48, "export"), "export");
        let long = "a".repeat(120);
        assert_eq!(sanitize_filename_segment(&long, 48, "export").len(), 48);

        let flag_like = safe_external_open_path(Path::new("-report.html"));
        assert!(!flag_like.to_string_lossy().starts_with('-'));
        assert_eq!(flag_like, PathBuf::from("./-report.html"));
    }

    #[test]
    fn visual_table_sort_column_filter_and_provenance_export_work_end_to_end() {
        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1360.0, 860.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        let click = |rt: &mut Runtime<State>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("expected clickable widget key '{key}'"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        };

        // 1. Open Templates Hub and open the Column Filter & Cell-Value Picker modal.
        click(&mut rt, "nav-sec-templates");
        assert!(rt.find("exp-hub-templates-filter-btn").is_some());
        click(&mut rt, "exp-hub-templates-filter-btn");
        assert!(rt.state.table_filter_modal.is_some());
        assert!(rt.find("table-filter-modal-card").is_some());

        // 2. Toggle the first distinct cell value on column 0 ("Template") and sort desc.
        click(&mut rt, "tfilter-val-0-0");
        click(&mut rt, "tfilter-sort-desc");
        click(&mut rt, "tfilter-close");
        assert!(rt.state.table_filter_modal.is_none());

        // 3. Active filter chips strip renders and table_views reflects exact filter + sort.
        assert!(rt.find("hub-tpl-active-filters").is_some());
        let spec = rt.state.table_view_spec("hub-templates").clone();
        assert_eq!(spec.column_filters.len(), 1);
        assert!(spec.sort.is_some());

        // 4. Filter-aware export writes only filtered rows + "Filters Applied" worksheet in XLSX.
        let run_id = rt.state.active_run_id.expect("active run");
        let tmp_dir = std::env::temp_dir().join(format!(
            "ag-rune-filter-export-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let xlsx_path = tmp_dir.join("templates-filtered.xlsx");
        let res = rt
            .state
            .app
            .export_chart_filtered(
                run_id,
                &ChartExportKind::Templates,
                &spec,
                ExportFormat::Xlsx,
                &xlsx_path,
            )
            .expect("filtered xlsx export");
        assert_eq!(res.rows_exported, 1);
        assert!(res.total_rows > 1);
        assert!(res.filter_sheet_included);
        assert!(xlsx_path.exists());

        // 5. Clear all filters via inline chip button.
        click(&mut rt, "hub-tpl-chip-clear-all");
        assert!(rt.find("hub-tpl-active-filters").is_none());
        assert!(!rt.state.table_view_spec("hub-templates").has_user_controls());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn live_crawl_loading_stage_transitions_to_preliminary_peek_banner_and_completion() {
        let mut rt = Runtime::new(
            State::seeded_live_crawl(false, false, true),
            view,
            (1360.0, 860.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        let click = |rt: &mut Runtime<State>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("expected clickable widget key '{key}'"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        };

        // 1. Dedicated loading stage hides partial sounding canvas and shows live progress + wait notice.
        assert!(rt.find("live-crawl-hero").is_some());
        assert!(rt.find("live-crawl-stepper").is_some());
        assert!(rt.find("live-crawl-progress-bar").is_some());
        assert!(rt.find("live-crawl-wait-notice").is_some());
        assert!(rt.find("live-crawl-feed").is_some());
        assert!(rt.find("sounding-canvas-pane").is_none());

        // 2. Opting in to preliminary data reveals Site Summary with slim persistent live banner.
        click(&mut rt, "live-crawl-peek-btn");
        assert!(rt.state.live_crawl.peek_preliminary);
        assert!(rt.find("live-crawl-banner").is_some());
        assert!(rt.find("sounding-canvas-pane").is_some());

        // 3. Clicking "Live Progress" in the banner returns to the full loading stage.
        click(&mut rt, "live-banner-show-stage");
        assert!(!rt.state.live_crawl.peek_preliminary);
        assert!(rt.find("live-crawl-hero").is_some());
        assert!(rt.find("live-crawl-banner").is_none());

        // 4. When crawl finishes, UI transitions cleanly to completed Site Summary with no live chrome.
        rt.update(|s, tx| {
            s.running = false;
            tx.instant();
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.find("live-crawl-hero").is_none());
        assert!(rt.find("live-crawl-banner").is_none());
        assert!(rt.find("sounding-canvas-pane").is_some());
    }

    #[test]
    fn filter_modal_commits_typed_inputs_preserves_range_on_invalid_text_and_resets_on_run_switch() {
        let mut rt = Runtime::new(
            State::seeded_sounding(false, false),
            view,
            (1360.0, 860.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        let sheet = crawl_app_api::sheet_templates(&rt.state.sounding);
        rt.update(|s, tx| {
            s.open_table_filter_modal(
                "hub-templates".into(),
                "Templates Directory".into(),
                sheet,
                4, // Avg TTFB (ms) - numeric column
            );
            if let Some(m) = s.table_filter_modal.as_mut() {
                m.search_input.replace_text("products");
                m.min_input.replace_text("100");
                m.max_input.replace_text("500");
            }
            // M3: Apply & Close commits pending search + numeric range without separate Apply clicks.
            s.commit_and_close_table_filter_modal();
            tx.instant();
        });
        rt.frame(1.0 / 60.0);

        assert!(rt.state.table_filter_modal.is_none());
        let spec = rt.state.table_view_spec("hub-templates");
        assert_eq!(spec.search, "products");
        assert!(matches!(
            spec.column_filter(4).map(|f| &f.op),
            Some(crawl_app_api::ColumnFilterOp::NumericRange {
                min: Some(lo),
                max: Some(hi)
            }) if (*lo - 100.0).abs() < 1e-6 && (*hi - 500.0).abs() < 1e-6
        ));

        // L7: Entering invalid non-numeric range text keeps modal open with error and preserves range.
        let sheet2 = crawl_app_api::sheet_templates(&rt.state.sounding);
        rt.update(|s, tx| {
            s.open_table_filter_modal(
                "hub-templates".into(),
                "Templates Directory".into(),
                sheet2,
                4,
            );
            if let Some(m) = s.table_filter_modal.as_mut() {
                m.min_input.replace_text("not-a-number");
            }
            s.commit_and_close_table_filter_modal();
            tx.instant();
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.table_filter_modal.is_some());
        assert!(
            rt.state
                .table_filter_modal
                .as_ref()
                .and_then(|m| m.range_error.as_ref())
                .is_some()
        );
        assert!(rt.state.table_view_spec("hub-templates").column_filter(4).is_some());

        // R2-M1: Switching filter modes clears competing text buffers so Done / Apply & Close
        // never reverts OneOf / IsEmpty / NotEmpty / NumericRange back to stale inputs.
        let sheet3 = crawl_app_api::sheet_templates(&rt.state.sounding);
        rt.update(|s, tx| {
            s.open_table_filter_modal(
                "hub-templates".into(),
                "Templates Directory".into(),
                sheet3,
                4, // Avg TTFB (ms) - numeric column
            );
            if let Some(m) = s.table_filter_modal.as_mut() {
                m.contains_input.replace_text("stale-text");
                m.min_input.replace_text("999");
            }
            // Switch to OneOf via value checkbox, then commit_and_close: must preserve OneOf!
            s.toggle_table_value_filter("hub-templates", 4, "Avg TTFB (ms)", "142");
            s.commit_and_close_table_filter_modal();
            tx.instant();
        });
        assert!(rt.state.table_filter_modal.is_none());
        assert!(matches!(
            rt.state
                .table_view_spec("hub-templates")
                .column_filter(4)
                .map(|f| &f.op),
            Some(crawl_app_api::ColumnFilterOp::OneOf(vals)) if vals == &vec!["142".to_owned()]
        ));

        // Switch from NumericRange -> IsEmpty -> commit_and_close: must preserve IsEmpty!
        let sheet4 = crawl_app_api::sheet_templates(&rt.state.sounding);
        rt.update(|s, tx| {
            s.open_table_filter_modal(
                "hub-templates".into(),
                "Templates Directory".into(),
                sheet4,
                4,
            );
            if let Some(m) = s.table_filter_modal.as_mut() {
                m.min_input.replace_text("100");
                m.max_input.replace_text("300");
            }
            assert!(s.apply_modal_numeric_range());
            s.set_table_empty_filter("hub-templates", 4, "Avg TTFB (ms)", true);
            s.commit_and_close_table_filter_modal();
            tx.instant();
        });
        assert!(rt.state.table_filter_modal.is_none());
        assert!(matches!(
            rt.state
                .table_view_spec("hub-templates")
                .column_filter(4)
                .map(|f| &f.op),
            Some(crawl_app_api::ColumnFilterOp::IsEmpty)
        ));

        // L2: Switching runs clears table_views and closes any open filter modal.
        let run_id = rt.state.active_run_id.expect("active run");
        rt.update(|s, tx| {
            s.select_run(run_id);
            tx.instant();
        });
        assert!(rt.state.table_filter_modal.is_none());
        assert!(rt.state.table_views.is_empty());
    }

    #[test]
    fn compare_uses_the_previous_run_of_the_same_site() {
        let app = AppHandle::open_in_memory().expect("app");
        let shop_old = app.seed_sounding_demo_run(false).expect("shop run");
        let other_site = app.seed_healthy_skewed_demo_run().expect("other site");
        let shop_new = app.seed_sounding_demo_run(false).expect("shop run");
        assert!(shop_old < other_site && other_site < shop_new);

        let mut s = State::new(app);
        s.compare_prev_run = true;
        let mut compared_with = |run_id: i64| {
            s.active_run_id = Some(run_id);
            s.reload_runs_and_view();
            assert_eq!(s.sounding.run_id, run_id);
            s.sounding.verdict.compare_run_id
        };
        assert_eq!(compared_with(shop_new), Some(shop_old));
        assert_eq!(compared_with(other_site), None);
        assert_eq!(compared_with(shop_old), None);
    }

    #[test]
    fn update_ribbon_and_settings_handle_download_dismiss_and_dev_channel() {
        let mut rt = Runtime::new(
            State::seeded_update_banner(false, false),
            view,
            (1220.0, 740.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("update-available-ribbon").is_some());
        assert!(rt.find("update-ribbon-download").is_some());
        assert!(rt.find("update-ribbon-notes").is_some());
        assert!(rt.find("settings-update-dot").is_some());
        assert!(rt.find("dev-channel-badge").is_none());

        // Clicking Download opens the validated Windows setup installer URL.
        let expected_ver = State::demo_next_version();
        let expected_url = format!(
            "https://github.com/AnchorGenius/crawl/releases/download/v{expected_ver}/AnchorGenius-Crawl-{expected_ver}-x86_64-setup.exe"
        );
        let (dx, dy) = rt.find("update-ribbon-download").expect("download btn");
        rt.pointer_down(dx, dy);
        rt.pointer_up(dx, dy);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.last_opened_release_url.as_deref(),
            Some(expected_url.as_str())
        );

        // Clicking Dismiss hides the top ribbon, while Settings still surfaces the available release.
        let (x, y) = rt.find("update-ribbon-dismiss").expect("dismiss btn");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(2.0 / 60.0);
        assert!(rt.find("update-available-ribbon").is_none());
        assert!(rt.find("settings-update-dot").is_some());

        let (sx, sy) = rt.find("open-settings-btn").expect("settings btn");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(3.0 / 60.0);
        assert!(rt.find("settings-toggle-updates").is_some());
        assert!(rt.find("settings-check-updates").is_some());
        assert!(rt.find("settings-download-update").is_some());

        let (tx, ty) = rt.find("settings-toggle-updates").expect("toggle updates");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(4.0 / 60.0);
        assert!(!rt.state.update_status.auto_check_enabled);

        // Dev channel renders distinct DEV badge in top bar and links View Release instead of installer.
        let mut dev_rt = Runtime::new(
            State::seeded_update_banner(false, true),
            view,
            (1220.0, 740.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        dev_rt.frame(0.0);
        assert!(dev_rt.find("dev-channel-badge").is_some());
        assert!(dev_rt.find("update-available-ribbon").is_some());
        assert!(dev_rt.find("update-ribbon-notes").is_none());
    }
}
