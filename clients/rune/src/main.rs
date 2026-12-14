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

#![forbid(unsafe_code)]

mod canvas;
mod page_detail;
mod panels;
mod theme;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use crawl_app_api::{
    AppEvent, AppHandle, BridgeSimulation, CloudSyncConfig, Command, CrawlConfig, CrawlPreset,
    InkwakePalette, PageInspectorData, PageQuery, PageSlice, PathHop, RunRecord, RunSilhouette,
    SortColumn, SoundingReport, StatusFilter, VerifyReport, detect_chrome_binary,
};
use rune::tok::type_;
use rune::{App, AppSpec, Cx, El, ScrollSpec, TextEdit, Tx, col, el, row, text};

use crate::theme::{ViewportLayout, rgba};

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
pub enum DetailSectionTab {
    #[default]
    Overview,
    Inlinks,
    Outlinks,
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
            Self::General => "Uploads gzipped raw HTML snapshots, runs Layer 2 section parsing, and unlocks Demand morph and Cloud MCP.",
            Self::GscClicks => "Connect your workspace to morph template widths by 28-day Search Console clicks and rank root causes by traffic at risk.",
            Self::SemanticLinks => "Uploads gzipped raw HTML via ADR-0033 with zero fetch credits so AnchorGenius strips boilerplate and suggests editorial link bridges.",
            Self::AskMcp => "Sync this crawl to AnchorGenius Cloud so Claude or ChatGPT can query live root causes, link corridors, and GSC truth via Cloud MCP.",
        }
    }
}

pub struct State {
    pub app: AppHandle,
    events_rx: Receiver<AppEvent>,
    pub dark: bool,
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
    pub cutaway_template_id: Option<String>,
    pub selected_cause_id: Option<String>,
    pub sample_scrub_idx: usize,
    pub bridge_sim: Option<BridgeSimulation>,
    pub page_detail_open: bool,
    pub detail_section: DetailSectionTab,
    pub page_history: Vec<i64>,
    pub outlier_tab: OutlierTab,

    // Live 5-URL Verify state
    pub verify_in_progress: bool,
    pub last_verify: Option<VerifyReport>,

    // Pull-Up Scoped Virtualized Ledger (Zoom Level 3)
    pub ledger_open: bool,
    pub ledger_template_scope: Option<String>,
    pub ledger_issue_scope: Option<String>,
    pub filter: StatusFilter,
    pub sort: SortColumn,
    pub descending: bool,
    pub slice: PageSlice,
    pub rows_version: u64,
    pub selected_page_id: Option<i64>,
    pub inspector: Option<PageInspectorData>,
    pub shortest_path: Vec<PathHop>,

    // Cloud Connect Modal
    pub connect_modal_open: bool,
    pub connect_intent: UnlockIntent,
    pub sync_in_progress: bool,
    pub cloud_url_input: TextEdit,
    pub cloud_website_input: TextEdit,
    pub cloud_org_input: TextEdit,
    pub cloud_token_input: TextEdit,

    pub running: bool,
    pub status_line: String,
    pub error_line: Option<String>,
}

impl State {
    fn new(app: AppHandle) -> Self {
        let mut rx = app.subscribe();
        let (tx, events_rx) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(ev) = rx.blocking_recv() {
                if tx.send(ev).is_err() {
                    break;
                }
            }
        });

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

        let mut state = Self {
            app,
            events_rx,
            dark: false,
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
            cutaway_template_id: None,
            selected_cause_id: None,
            sample_scrub_idx: 0,
            bridge_sim: None,
            page_detail_open: false,
            detail_section: DetailSectionTab::Overview,
            page_history: Vec::new(),
            outlier_tab: OutlierTab::Slowest,
            verify_in_progress: false,
            last_verify: None,
            ledger_open: false,
            ledger_template_scope: None,
            ledger_issue_scope: None,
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
            inspector: None,
            shortest_path: Vec::new(),
            connect_modal_open: false,
            connect_intent: UnlockIntent::General,
            sync_in_progress: false,
            cloud_url_input,
            cloud_website_input,
            cloud_org_input,
            cloud_token_input: TextEdit::default(),
            running: false,
            status_line: "Safe conservative crawl defaults active. Enter a URL or reopen a silhouette.".into(),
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
        let app = AppHandle::open_default()
            .or_else(|_| AppHandle::open_in_memory())
            .expect("crawl app handle");
        Self::new(app)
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
            s.status_line =
                "Synced via ADR-0033 (0 fetch credits). Demand morph and Layer 2 bridges active."
                    .into();
        } else {
            s.status_line = "Sounding complete: 20 URLs mapped into 6 templates.".into();
        }
        s.reload_runs_and_view();
        s
    }

    fn seeded_cutaway(dark: bool) -> Self {
        let mut s = Self::seeded_sounding(dark, false);
        s.open_template_cutaway("/products/*".into());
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
            s.open_page_detail(target);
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
        self.status_line = format!("Crawl profile set: {}", self.crawl_config.profile_summary());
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
        self.status_line = format!("Applied profile: {}", self.crawl_config.profile_summary());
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
        self.status_line = format!(
            "Weir dropped for '{trimmed}': skipped during active and future crawls."
        );
    }

    pub fn remove_weir(&mut self, pattern: &str) {
        self.crawl_config
            .exclude_patterns
            .retain(|p| !p.eq_ignore_ascii_case(pattern));
        self.status_line = format!("Removed weir '{pattern}'.");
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
            self.inspector = None;
            self.shortest_path.clear();
            return;
        };

        let compare_id = if self.compare_prev_run {
            self.runs.iter().find(|r| r.id < run_id).map(|r| r.id)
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
            limit: 25_000,
            template_id: self.ledger_template_scope.clone(),
            issue_code: self.ledger_issue_scope.clone(),
        };
        if let Ok(slice) = self.app.query_rows(run_id, &query) {
            self.slice = slice;
            self.rows_version = self.rows_version.wrapping_add(1);
        }

        let keep_selected = self
            .selected_page_id
            .filter(|id| self.slice.rows.iter().any(|r| r.id == *id));
        self.selected_page_id = keep_selected.or_else(|| self.slice.rows.first().map(|r| r.id));

        self.load_selected_page_details();
    }

    fn load_selected_page_details(&mut self) {
        let Some(page_id) = self.selected_page_id else {
            self.inspector = None;
            self.shortest_path.clear();
            return;
        };
        self.inspector = self.app.inspect_page(page_id).ok().flatten();
        if let Some(run_id) = self.active_run_id {
            self.shortest_path = self.app.shortest_path(run_id, page_id).unwrap_or_default();
        }
    }

    pub fn select_run(&mut self, run_id: i64) {
        self.active_run_id = Some(run_id);
        self.cutaway_template_id = None;
        self.page_detail_open = false;
        self.page_history.clear();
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
            self.refresh_ledger();
        }
    }

    pub fn open_template_cutaway(&mut self, template_id: String) {
        self.page_detail_open = false;
        self.cutaway_template_id = Some(template_id.clone());
        self.ledger_template_scope = Some(template_id.clone());
        self.ledger_issue_scope = None;
        if let Some(cause) = self
            .sounding
            .root_causes
            .iter()
            .find(|c| c.template_id == template_id)
        {
            self.selected_cause_id = Some(cause.id.clone());
        }
        self.refresh_ledger();
    }

    pub fn focus_template_cell(&mut self, template_id: String, issue_code: Option<String>) {
        self.ledger_template_scope = Some(template_id.clone());
        self.ledger_issue_scope = issue_code.clone();
        if let Some(cause) = self.sounding.root_causes.iter().find(|c| {
            c.template_id == template_id
                && issue_code.as_deref().is_none_or(|code| c.issue_code == code)
        }) {
            self.selected_cause_id = Some(cause.id.clone());
        }
        self.ledger_open = true;
        self.refresh_ledger();
    }

    pub fn open_scoped_ledger(&mut self, template_id: Option<String>, issue_code: Option<String>) {
        self.ledger_template_scope = template_id;
        self.ledger_issue_scope = issue_code;
        self.ledger_open = true;
        self.refresh_ledger();
    }

    pub fn clear_ledger_scope(&mut self) {
        self.ledger_template_scope = None;
        self.ledger_issue_scope = None;
        self.refresh_ledger();
    }

    pub fn open_page_detail(&mut self, page_id: i64) {
        if self.page_detail_open
            && let Some(prev) = self.selected_page_id
            && prev != page_id
        {
            self.page_history.push(prev);
            if self.page_history.len() > 24 {
                self.page_history.remove(0);
            }
        }
        self.selected_page_id = Some(page_id);
        self.page_detail_open = true;
        self.ledger_open = false;
        self.detail_section = DetailSectionTab::Overview;
        self.load_selected_page_details();
    }

    pub fn open_page_blueprint(&mut self, page_id: i64) {
        self.open_page_detail(page_id);
    }

    pub fn open_page_by_url(&mut self, url: &str) {
        let Some(run_id) = self.active_run_id else {
            return;
        };
        match self.app.find_page_id_by_url(run_id, url) {
            Ok(Some(pid)) => self.open_page_detail(pid),
            Ok(None) => {
                self.status_line = format!("URL not crawled in this run: {url}");
            }
            Err(err) => {
                self.error_line = Some(err.to_string());
            }
        }
    }

    pub fn close_page_detail(&mut self) {
        self.page_detail_open = false;
        self.page_history.clear();
    }

    pub fn pop_page_history(&mut self) {
        if let Some(prev_id) = self.page_history.pop() {
            self.selected_page_id = Some(prev_id);
            self.page_detail_open = true;
            self.load_selected_page_details();
        } else {
            self.page_detail_open = false;
        }
    }

    pub fn step_page_detail(&mut self, delta: isize) {
        if self.slice.rows.is_empty() {
            return;
        }
        let len = self.slice.rows.len() as isize;
        let cur_idx = self
            .selected_page_id
            .and_then(|id| self.slice.rows.iter().position(|r| r.id == id))
            .unwrap_or(0) as isize;
        let next_idx = (cur_idx + delta).rem_euclid(len) as usize;
        let next_id = self.slice.rows[next_idx].id;
        self.selected_page_id = Some(next_id);
        self.page_detail_open = true;
        self.load_selected_page_details();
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

    pub fn verify_cause(&mut self, cause_id: String, issue_code: String, urls: Vec<String>) {
        if urls.is_empty() {
            self.status_line = "No sample URLs to verify for this cause.".into();
            return;
        }
        self.verify_in_progress = true;
        self.error_line = None;
        self.status_line = format!("Verifying {} sample URL(s) live...", urls.len().min(5));
        if let Err(err) = self.app.dispatch(Command::VerifyUrls {
            cause_id,
            issue_code,
            urls,
            render_js: self.crawl_config.render_js,
        }) {
            self.verify_in_progress = false;
            self.error_line = Some(err.to_string());
        }
    }

    pub fn copy_artifact(&mut self, notice: &str, content: String) {
        let _ = content;
        self.status_line = notice.to_owned();
    }

    pub fn export_current_csv(&mut self) {
        self.error_line = None;
        let Some(run_id) = self.active_run_id else {
            self.error_line = Some("No crawl run selected to export.".into());
            return;
        };
        let path = PathBuf::from(format!("anchorgenius-crawl-run-{run_id}.csv"));
        if let Err(err) = self.app.dispatch(Command::ExportCsv { run_id, path }) {
            self.error_line = Some(err.to_string());
        }
    }

    pub fn submit_cloud_sync(&mut self) {
        self.error_line = None;
        let Some(run_id) = self.active_run_id else {
            self.error_line = Some("Run a local crawl before syncing to AnchorGenius Cloud.".into());
            return;
        };
        let base_url = self.cloud_url_input.text.trim().to_owned();
        let website_id = self.cloud_website_input.text.trim().to_owned();
        let org_slug = self.cloud_org_input.text.trim().to_owned();
        let bearer_token = self.cloud_token_input.text.trim().to_owned();
        if base_url.is_empty() || website_id.is_empty() || bearer_token.is_empty() {
            self.error_line = Some("Fill API URL, Website ID, and API token to sync.".into());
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
                self.status_line = format!("Syncing Run #{run_id} via ADR-0033...");
            }
            Err(err) => {
                self.error_line = Some(err.to_string());
            }
        }
    }

    pub fn start_or_stop_crawl(&mut self) {
        self.error_line = None;
        if self.running {
            let _ = self.app.dispatch(Command::CancelCrawl);
            self.status_line = "Cancelling active crawl...".into();
            return;
        }

        let target = self.url_input.text.trim().to_owned();
        if target.is_empty() {
            self.error_line = Some("Enter a full http:// or https:// URL first.".into());
            return;
        }

        let mut cfg = self.crawl_config.clone();
        cfg.start_url = target.clone();
        match self.app.start_crawl(cfg) {
            Ok(run_id) => {
                self.active_run_id = Some(run_id);
                self.cold_start_mode = false;
                self.page_detail_open = false;
                self.page_history.clear();
                self.cutaway_template_id = None;
                self.bridge_sim = None;
                self.last_verify = None;
                self.running = true;
                self.status_line = format!(
                    "Sounding {target} ({:.1} req/s, {} workers, max {} pages)...",
                    self.crawl_config.requests_per_second,
                    self.crawl_config.concurrency,
                    self.crawl_config.max_pages
                );
                self.reload_runs_and_view();
            }
            Err(err) => {
                self.error_line = Some(err.to_string());
            }
        }
    }
}

fn poll(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;

    if s.search_input.text != s.last_search {
        s.last_search = s.search_input.text.clone();
        s.refresh_ledger();
        dirty = true;
    }

    while let Ok(ev) = s.events_rx.try_recv() {
        dirty = true;
        match ev {
            AppEvent::CrawlStarted { run_id, start_url } => {
                s.active_run_id = Some(run_id);
                s.cold_start_mode = false;
                s.running = true;
                s.status_line = format!("Sounding #{run_id} live on {start_url}");
                s.reload_runs_and_view();
            }
            AppEvent::CrawlProgress {
                run_id,
                pages_crawled,
                pages_failed,
                last_url,
            } => {
                s.active_run_id = Some(run_id);
                s.status_line = format!(
                    "Mapped {pages_crawled} pages ({pages_failed} failed) | {last_url}"
                );
                // Recompute Sounding Canvas smoothly during live crawl (every page up to 25, then every 5)
                if pages_crawled <= 25 || pages_crawled.is_multiple_of(5) {
                    s.refresh_sounding_and_ledger();
                }
            }
            AppEvent::CrawlFinished {
                run_id,
                pages_crawled,
                pages_failed,
                status,
            } => {
                s.active_run_id = Some(run_id);
                s.running = false;
                s.status_line = format!(
                    "Run #{run_id} {status}: {pages_crawled} pages ({pages_failed} failed)."
                );
                s.reload_runs_and_view();
            }
            AppEvent::WeirAdded { pattern } => {
                s.status_line = format!("Active Weir clamping '{pattern}'.");
            }
            AppEvent::VerifyCompleted(report) => {
                s.verify_in_progress = false;
                s.status_line = format!(
                    "Verify complete: {}/{} passed ({} still failing).",
                    report.fixed, report.checked, report.still_failing
                );
                s.last_verify = Some(report);
            }
            AppEvent::CsvExported { rows, path, .. } => {
                s.status_line = format!("Exported {rows} rows to {}.", path.display());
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
                s.status_line = format!(
                    "Synced run #{run_id}: {pages_uploaded} pages uploaded, {overlays_applied} GSC/Layer 2 overlays active."
                );
                s.refresh_sounding_and_ledger();
            }
            AppEvent::Error { message } => {
                s.sync_in_progress = false;
                s.verify_in_progress = false;
                s.error_line = Some(message);
            }
        }
    }

    if dirty {
        tx.instant();
    }
    dirty
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let p = InkwakePalette::for_mode(s.dark);
    let vp = ViewportLayout::from_size(cx.window_size());

    let mut status_bar = row()
        .key("status-bar")
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .px(4.0)
        .child(
            text(
                s.error_line
                    .as_deref()
                    .unwrap_or(s.status_line.as_str())
                    .to_owned(),
            )
            .font(type_::LABEL)
            .color(if s.error_line.is_some() {
                rgba(p.coral)
            } else {
                rgba(p.muted)
            })
            .grow(1.0)
            .shrink()
            .truncate(),
        );
    if vp.width >= 780.0 {
        status_bar = status_bar.child(
            text("The Sounding Desk · Client: Rune · Core: crawl-app-api")
                .font(type_::LABEL)
                .color(rgba(p.muted)),
        );
    }

    let mut workspace = col()
        .key("workspace-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(vp.shell_pad())
        .gap(vp.gap());

    if s.cold_start_mode || s.active_run_id.is_none() {
        workspace = workspace
            .child(panels::crawl_config_ribbon(s, p, vp))
            .child(canvas::cold_start_view(s, p, vp))
            .child(status_bar);
    } else if s.page_detail_open {
        workspace = workspace
            .child(panels::crawl_config_ribbon(s, p, vp))
            .child(page_detail::page_detail_view(s, p, vp))
            .child(status_bar);
    } else if vp.is_stacked() {
        // Medium (760..1120, e.g. half-screen / 14" HiDPI) & Compact (<760):
        // Smooth vertical scroll between pinned Top Brand Bar and pinned Bottom Optical Bezel.
        let scroll_body = col()
            .key("sounding-desk-body")
            .w_full()
            .pr(6.0)
            .pb(6.0)
            .gap(vp.gap())
            .child(panels::crawl_config_ribbon(s, p, vp))
            .child(panels::executive_scoreboard(s, p, vp))
            .child(canvas::sounding_workspace_stacked(
                s,
                p,
                vp,
                panels::verdict_proof_rail(s, p, vp),
            ));
        workspace = workspace.child(
            scroll_body
                .scroll(ScrollSpec::default())
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        );
        if let Some(drawer) = panels::scoped_ledger_drawer(s, p) {
            workspace = workspace.child(drawer);
        }
        workspace = workspace
            .child(panels::optical_bezel(s, p, vp))
            .child(status_bar);
    } else {
        workspace = workspace
            .child(panels::crawl_config_ribbon(s, p, vp))
            .child(panels::executive_scoreboard(s, p, vp))
            .child(
                row()
                    .key("sounding-desk-body")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(vp.gap())
                    .child(canvas::sounding_workspace_left(s, p, vp))
                    .child(panels::verdict_proof_rail(s, p, vp)),
            );
        if let Some(drawer) = panels::scoped_ledger_drawer(s, p) {
            workspace = workspace.child(drawer);
        }
        workspace = workspace
            .child(panels::optical_bezel(s, p, vp))
            .child(status_bar);
    }

    let shell = col()
        .key("main-shell")
        .w_full()
        .h_full()
        .fill(rgba(p.paper))
        .child(panels::top_brand_bar(s, p, vp))
        .child(workspace);

    let mut root = el().key("root").w_full().h_full().child(shell);
    if s.config_modal_open {
        root = root.child(panels::config_modal(s, p, vp));
    }
    if s.connect_modal_open {
        root = root.child(panels::connect_modal(s, p, vp));
    }
    root
}

fn spec() -> AppSpec<State> {
    AppSpec {
        scenes: &[
            ("seeded", |s| *s = State::seeded_sounding(false, false)),
            ("dark", |s| *s = State::seeded_sounding(true, false)),
            ("healthy-skewed", |s| *s = State::seeded_healthy_skewed(false)),
            ("page-detail", |s| *s = State::seeded_page_detail(false, true)),
            ("page-detail-inlinks", |s| {
                let mut st = State::seeded_page_detail(false, true);
                st.detail_section = DetailSectionTab::Inlinks;
                *s = st;
            }),
            ("page-detail-dark", |s| *s = State::seeded_page_detail(true, true)),
            ("flow", |s| *s = State::seeded_flow(false)),
            ("connected", |s| *s = State::seeded_sounding(false, true)),
            ("connected-dark", |s| *s = State::seeded_sounding(true, true)),
            ("cutaway", |s| *s = State::seeded_cutaway(false)),
            ("ledger", |s| *s = State::seeded_ledger(false)),
            ("config", |s| *s = State::seeded_config(false)),
            ("hydration", |s| *s = State::seeded_hydration(false)),
            ("cold-start", |s| *s = State::seeded_cold_start(false)),
            ("connect-mcp", |s| {
                *s = State::seeded_connect_modal(false, UnlockIntent::AskMcp)
            }),
            ("empty", |s| *s = State::empty()),
        ],
        poll: Some(poll),
        fonts: theme::BRAND_FONTS,
        families: theme::BRAND_FAMILIES,
        ..AppSpec::new(
            "AnchorGenius Crawl",
            (1220.0, 740.0),
            State::interactive_default,
            view,
        )
    }
}

fn main() {
    App::new(spec()).strict_keys(true).run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crawl_app_api::PageRow;
    use rune::{Env, Runtime};

    #[test]
    fn sounding_desk_renders_templates_verdict_and_toggles_theme() {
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

        assert!(rt.find("verdict-strip").is_some());
        assert!(rt.find("crawl-config-ribbon").is_some());
        assert!(rt.find("sounding-canvas-pane").is_some());
        assert!(rt.find("cause-card-1").is_some());
        assert!(rt.find("proof-bench").is_some());
        assert!(!rt.state.ledger_open, "raw ledger stays tucked by default");

        let (dx, dy) = rt.find("theme-toggle").expect("theme toggle");
        rt.pointer_down(dx, dy);
        rt.pointer_up(dx, dy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.dark);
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
    fn clicking_page_opens_full_screen_page_detail_and_navigates_back() {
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

        let (ox, oy) = rt.find("outlier-row-0").expect("first outlier row");
        rt.pointer_down(ox, oy);
        rt.pointer_up(ox, oy);
        rt.frame(1.0 / 60.0);

        assert!(rt.state.page_detail_open);
        assert!(rt.find("page-detail-view").is_some());
        assert!(rt.find("detail-serp-preview").is_some());
        assert!(rt.find("detail-content-analysis-card").is_some());
        assert!(rt.find("detail-bot-path-card").is_some());
        assert!(rt.find("detail-benchmark-card").is_some());

        // Switch to full Incoming Links tab (pinned above the fold)
        let (ix, iy) = rt.find("detail-tab-inlinks").expect("inlinks tab");
        rt.pointer_down(ix, iy);
        rt.pointer_up(ix, iy);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.detail_section, DetailSectionTab::Inlinks);
        assert!(rt.find("detail-full-inlinks-card").is_some());

        // Switch to full Outgoing Links tab
        let (tx, ty) = rt.find("detail-tab-outlinks").expect("outlinks tab");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.detail_section, DetailSectionTab::Outlinks);
        assert!(rt.find("detail-full-outlinks-card").is_some());

        // Return cleanly to Overview
        let (bx, by) = rt.find("page-detail-back").expect("back to overview");
        rt.pointer_down(bx, by);
        rt.pointer_up(bx, by);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.page_detail_open);
        assert!(rt.find("verdict-strip").is_some());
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
}
