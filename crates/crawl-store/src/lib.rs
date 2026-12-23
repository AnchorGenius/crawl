pub mod content_store;
pub mod history;
pub mod schema_store;
pub mod sounding;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crawl_engine::{CrawledPage, ExtractedLink, IssueSeverity, PageIssue, RedirectHop};
use rusqlite::{Connection, OptionalExtension, params, types::Value};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crawl_engine::{
    ChromeHeading, ChunkFitness, ContentAnalysis, ContentBoundaryKind, ContentLint,
    ContentLintSeverity, ContentSection, DuplicateLinkTarget, HeadingCountBreakdown,
    LinkProbeResult, PassageReadiness, ReadabilityStats, SchemaDiff, SchemaDiffKind, SectionDiff,
    SectionDiffKind, SectionElements, SectionLink, StructuredDataAnalysis,
    TemplateContentBlueprint, TemplatePageOutlier, TemplateSchemaBlueprint, TemplateSchemaOutlier,
    TemplateSchemaTypeCoverage, TemplateSectionConsensus, TermAlignment, TermSignal,
};
pub use history::{
    ChangeDirection, PageChangeItem, PageHistoryReport, PageRunDelta, PageRunSnapshot,
    PageTransitionEvent, assemble_page_history, format_relative_unix_ms, format_unix_ms_short,
};
pub use sounding::{
    AnomalyBucket, BridgeSimulation, CannibalizationArc, CorridorLinkSample, DEPTH_LABELS,
    DepthCell, DepthFlowEdge, LatencyHistogram, LinkCorridor, PathHop, ProofKind, RootCause,
    RunSilhouette, SamplePageSummary, SemanticBridge, SoundingReport, TemplateColumn,
    TemplateContract, VerdictSummary, VerdictTone, VerifyReport, VerifyUrlOutcome,
    WordDepthBreakdown, classify_url_template, human_issue_label,
};

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

fn normalize_overlay_url(url: &str) -> String {
    let trimmed = url.trim();
    if let Some(scheme_idx) = trimmed.find("://") {
        let rest = &trimmed[scheme_idx + 3..];
        if !rest.contains('/') {
            if let Some(q_idx) = rest.find('?') {
                let split = scheme_idx + 3 + q_idx;
                return format!("{}/{}", &trimmed[..split], &trimmed[split..]);
            }
            return format!("{trimmed}/");
        }
    }
    trimmed.to_owned()
}

fn url_trailing_slash_alt(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.ends_with('/') {
        trimmed.trim_end_matches('/').to_owned()
    } else {
        format!("{trimmed}/")
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: i64,
    pub start_url: String,
    pub status: String,
    pub started_at_unix_ms: i64,
    pub finished_at_unix_ms: Option<i64>,
    pub pages_crawled: usize,
    pub pages_failed: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RunSummary {
    pub total_pages: usize,
    pub status_2xx: usize,
    pub status_3xx: usize,
    pub status_4xx: usize,
    pub status_5xx: usize,
    pub critical_issues: usize,
    pub warning_issues: usize,
    pub avg_response_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusFilter {
    #[default]
    All,
    Ok2xx,
    Redirect3xx,
    ClientError4xx,
    ServerError5xx,
    WithIssues,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    #[default]
    Id,
    Url,
    Status,
    Depth,
    WordCount,
    Issues,
    ResponseTime,
}

/// Canonical outlier dataset selector shared across UI triage views and tabular exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutliersKind {
    Slow,
    Deep,
    Broken,
    Redirects,
    Thin,
    MissingAlt,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PageQuery {
    pub search: String,
    pub filter: StatusFilter,
    pub sort: SortColumn,
    pub descending: bool,
    pub offset: usize,
    pub limit: usize,
    /// Optional template ID scope (e.g. `"/products/*"` or `"CORE (/)"`).
    #[serde(default)]
    pub template_id: Option<String>,
    /// Optional issue code scope (e.g. `"redirect_chain"`, `"http_4xx"`, `"cannibalization"`).
    #[serde(default)]
    pub issue_code: Option<String>,
    /// Optional minimum response time / TTFB threshold in milliseconds (inclusive).
    #[serde(default)]
    pub min_ttfb_ms: Option<u64>,
    /// Optional maximum response time / TTFB threshold in milliseconds (inclusive).
    #[serde(default)]
    pub max_ttfb_ms: Option<u64>,
    /// Optional maximum word count threshold (inclusive).
    #[serde(default)]
    pub max_word_count: Option<u32>,
    /// When true, include only pages with images missing alt text.
    #[serde(default)]
    pub only_missing_alt: bool,
    /// When true, include only redirected pages (3xx status or redirect hops > 0).
    #[serde(default)]
    pub only_redirects: bool,
}

/// Cloud intelligence overlay metrics persisted per URL for a crawl run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UrlOverlayRecord {
    pub url: String,
    pub gsc_clicks_28d: Option<u64>,
    pub gsc_impressions_28d: Option<u64>,
    pub avg_position: Option<f32>,
    pub cannibalizing_with: Option<String>,
    pub suggested_section_links: u32,
}

/// Compact row projection optimized for 100k+ row virtualized tables.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageRow {
    pub id: i64,
    pub url: String,
    pub final_url: String,
    pub status_code: u16,
    pub depth: u32,
    pub title: Option<String>,
    pub h1: Option<String>,
    pub word_count: u32,
    pub internal_links_count: u32,
    pub external_links_count: u32,
    pub redirect_hops: usize,
    pub issues_count: usize,
    pub critical_count: usize,
    pub response_time_ms: u64,
    pub overlay: Option<UrlOverlayRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageSlice {
    pub total_matching: usize,
    pub offset: usize,
    pub rows: Vec<PageRow>,
}

/// Origin of a resolved HTTP status attached to an outlink or inlink.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkStatusSource {
    CrawledRun,
    PreviousRun,
    HeadProbe,
}

/// Deterministic HTTP status metadata for a linked URL.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkStatusInfo {
    pub status_code: Option<u16>,
    pub initial_status_code: Option<u16>,
    pub redirect_hops: u8,
    pub final_url: Option<String>,
    pub error_message: Option<String>,
    pub source: Option<LinkStatusSource>,
}

impl LinkStatusInfo {
    pub fn is_known(&self) -> bool {
        self.status_code.is_some()
            || self.initial_status_code.is_some()
            || self.error_message.is_some()
    }

    pub fn effective_status(&self) -> Option<u16> {
        self.initial_status_code.or(self.status_code)
    }

    pub fn is_redirect(&self) -> bool {
        self.redirect_hops > 0
            || self
                .effective_status()
                .is_some_and(|c| (300..400).contains(&c))
    }

    pub fn is_broken(&self) -> bool {
        self.error_message.is_some()
            || self.status_code.is_some_and(|c| c == 0 || c >= 400)
    }

    pub fn short_label(&self) -> String {
        if self.error_message.is_some() && self.status_code.unwrap_or(0) == 0 {
            return "ERR".to_owned();
        }
        if let (Some(init), Some(fin)) = (self.initial_status_code, self.status_code)
            && init != fin
        {
            return format!("{init} -> {fin}");
        }
        if let Some(code) = self.effective_status() {
            return code.to_string();
        }
        "Unchecked".to_owned()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InlinkRef {
    pub source_url: String,
    pub anchor_text: String,
    pub in_boilerplate_landmark: bool,
    #[serde(default)]
    pub status: LinkStatusInfo,
}

/// Full page inspector payload shown in detail sidebars or CLI inspect views.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageInspectorData {
    #[serde(default)]
    pub run_id: i64,
    #[serde(default)]
    pub fetched_at_unix_ms: i64,
    pub row: PageRow,
    pub content_type: Option<String>,
    pub meta_description: Option<String>,
    pub canonical_url: Option<String>,
    pub robots_meta: Option<String>,
    pub heading_count: u32,
    pub images_count: u32,
    pub images_missing_alt: u32,
    pub json_ld_types: Vec<String>,
    pub redirect_chain: Vec<RedirectHop>,
    pub issues: Vec<PageIssue>,
    pub outlinks: Vec<ExtractedLink>,
    #[serde(default)]
    pub outlink_statuses: HashMap<String, LinkStatusInfo>,
    pub inlinks: Vec<InlinkRef>,
    pub raw_html_sha256: Option<String>,
    pub has_raw_snapshot: bool,
    pub overlay: Option<UrlOverlayRecord>,
}

impl PageInspectorData {
    /// Look up the resolved status for `url`, checking exact match and trailing-slash alternate.
    pub fn status_for_url(&self, url: &str) -> Option<&LinkStatusInfo> {
        if let Some(info) = self.outlink_statuses.get(url) {
            return Some(info);
        }
        let trimmed = url.trim();
        if trimmed != url
            && let Some(info) = self.outlink_statuses.get(trimmed)
        {
            return Some(info);
        }
        let alt = url_trailing_slash_alt(trimmed);
        self.outlink_statuses.get(&alt)
    }
}

/// Raw snapshot batch item ready for AnchorGenius Cloud upload.
#[derive(Clone, Debug)]
pub struct StoredRawPage {
    pub page_id: i64,
    pub url: String,
    pub final_url: String,
    pub status_code: u16,
    pub content_type: Option<String>,
    pub fetched_at_unix_ms: i64,
    pub raw_html_gzip: Option<Vec<u8>>,
    pub raw_html_sha256: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StatusChange {
    pub url: String,
    pub old_status: u16,
    pub new_status: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TitleChange {
    pub url: String,
    pub old_title: Option<String>,
    pub new_title: Option<String>,
}

/// Local crawl-to-crawl diff between two runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CrawlDiff {
    pub added_urls: Vec<String>,
    pub removed_urls: Vec<String>,
    pub status_changes: Vec<StatusChange>,
    pub title_changes: Vec<TitleChange>,
}

pub struct CrawlStore {
    conn: Connection,
}

impl CrawlStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<(), StoreError> {
        self.conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS crawl_runs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                start_url TEXT NOT NULL,
                status TEXT NOT NULL,
                started_at_unix_ms INTEGER NOT NULL,
                finished_at_unix_ms INTEGER,
                pages_crawled INTEGER NOT NULL DEFAULT 0,
                pages_failed INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS pages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id INTEGER NOT NULL REFERENCES crawl_runs(id) ON DELETE CASCADE,
                url TEXT NOT NULL,
                final_url TEXT NOT NULL,
                status_code INTEGER NOT NULL,
                content_type TEXT,
                redirect_chain_json TEXT NOT NULL,
                redirect_hops INTEGER NOT NULL DEFAULT 0,
                depth INTEGER NOT NULL,
                title TEXT,
                meta_description TEXT,
                canonical_url TEXT,
                robots_meta TEXT,
                h1 TEXT,
                heading_count INTEGER NOT NULL DEFAULT 0,
                word_count INTEGER NOT NULL DEFAULT 0,
                internal_links_count INTEGER NOT NULL DEFAULT 0,
                external_links_count INTEGER NOT NULL DEFAULT 0,
                images_count INTEGER NOT NULL DEFAULT 0,
                images_missing_alt INTEGER NOT NULL DEFAULT 0,
                json_ld_json TEXT NOT NULL DEFAULT '[]',
                issues_json TEXT NOT NULL DEFAULT '[]',
                issues_count INTEGER NOT NULL DEFAULT 0,
                critical_count INTEGER NOT NULL DEFAULT 0,
                warning_count INTEGER NOT NULL DEFAULT 0,
                response_time_ms INTEGER NOT NULL DEFAULT 0,
                raw_html_gzip BLOB,
                raw_html_sha256 TEXT,
                fetched_at_unix_ms INTEGER NOT NULL,
                UNIQUE(run_id, url)
            );

            CREATE INDEX IF NOT EXISTS idx_pages_run_status ON pages(run_id, status_code);
            CREATE INDEX IF NOT EXISTS idx_pages_run_issues ON pages(run_id, issues_count);
            CREATE INDEX IF NOT EXISTS idx_pages_run_depth ON pages(run_id, depth);
            CREATE INDEX IF NOT EXISTS idx_pages_url_run ON pages(url, run_id);
            CREATE INDEX IF NOT EXISTS idx_pages_final_url_run ON pages(final_url, run_id);

            CREATE TABLE IF NOT EXISTS links (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id INTEGER NOT NULL REFERENCES crawl_runs(id) ON DELETE CASCADE,
                source_page_id INTEGER NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
                source_url TEXT NOT NULL,
                target_url TEXT NOT NULL,
                anchor_text TEXT NOT NULL,
                rel TEXT NOT NULL,
                is_internal INTEGER NOT NULL,
                in_boilerplate_landmark INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_links_run_source ON links(run_id, source_page_id);
            CREATE INDEX IF NOT EXISTS idx_links_run_target ON links(run_id, target_url);

            CREATE TABLE IF NOT EXISTS url_overlays (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id INTEGER NOT NULL REFERENCES crawl_runs(id) ON DELETE CASCADE,
                url TEXT NOT NULL,
                gsc_clicks_28d INTEGER,
                gsc_impressions_28d INTEGER,
                avg_position REAL,
                cannibalizing_with TEXT,
                suggested_section_links INTEGER NOT NULL DEFAULT 0,
                UNIQUE(run_id, url)
            );

            CREATE INDEX IF NOT EXISTS idx_url_overlays_run_url ON url_overlays(run_id, url);

            CREATE TABLE IF NOT EXISTS link_probes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id INTEGER NOT NULL REFERENCES crawl_runs(id) ON DELETE CASCADE,
                url TEXT NOT NULL,
                status_code INTEGER NOT NULL,
                initial_status_code INTEGER,
                redirect_hops INTEGER NOT NULL DEFAULT 0,
                final_url TEXT,
                error_message TEXT,
                checked_at_unix_ms INTEGER NOT NULL,
                UNIQUE(run_id, url)
            );

            CREATE INDEX IF NOT EXISTS idx_link_probes_run_url ON link_probes(run_id, url);
            CREATE INDEX IF NOT EXISTS idx_link_probes_url_run ON link_probes(url, run_id);
            ",
        )?;
        Ok(())
    }

    pub fn create_run(&self, start_url: &str) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO crawl_runs (start_url, status, started_at_unix_ms) VALUES (?1, 'running', ?2)",
            params![start_url, now_unix_ms()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn record_page(&mut self, run_id: i64, page: &CrawledPage) -> Result<i64, StoreError> {
        let redirect_chain_json = serde_json::to_string(&page.redirect_chain)?;
        let json_ld_json = serde_json::to_string(&page.json_ld_types)?;
        let issues_json = serde_json::to_string(&page.issues)?;
        let critical_count = page
            .issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Critical)
            .count() as i64;
        let warning_count = page
            .issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Warning)
            .count() as i64;

        let tx = self.conn.transaction()?;
        tx.execute(
            "
            INSERT INTO pages (
                run_id, url, final_url, status_code, content_type,
                redirect_chain_json, redirect_hops, depth, title, meta_description,
                canonical_url, robots_meta, h1, heading_count, word_count,
                internal_links_count, external_links_count, images_count, images_missing_alt,
                json_ld_json, issues_json, issues_count, critical_count, warning_count,
                response_time_ms, raw_html_gzip, raw_html_sha256, fetched_at_unix_ms
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10,
                ?11, ?12, ?13, ?14, ?15,
                ?16, ?17, ?18, ?19,
                ?20, ?21, ?22, ?23, ?24,
                ?25, ?26, ?27, ?28
            )
            ON CONFLICT(run_id, url) DO UPDATE SET
                final_url = excluded.final_url,
                status_code = excluded.status_code,
                content_type = excluded.content_type,
                title = excluded.title,
                issues_json = excluded.issues_json,
                issues_count = excluded.issues_count,
                critical_count = excluded.critical_count,
                warning_count = excluded.warning_count,
                raw_html_gzip = excluded.raw_html_gzip,
                raw_html_sha256 = excluded.raw_html_sha256,
                fetched_at_unix_ms = excluded.fetched_at_unix_ms
            ",
            params![
                run_id,
                page.url,
                page.final_url,
                page.status_code as i64,
                page.content_type,
                redirect_chain_json,
                page.redirect_chain.len() as i64,
                page.depth as i64,
                page.title,
                page.meta_description,
                page.canonical_url,
                page.robots_meta,
                page.h1,
                page.heading_count as i64,
                page.word_count as i64,
                page.internal_links_count as i64,
                page.external_links_count as i64,
                page.images_count as i64,
                page.images_missing_alt as i64,
                json_ld_json,
                issues_json,
                page.issues.len() as i64,
                critical_count,
                warning_count,
                page.response_time_ms as i64,
                page.raw_html_gzip,
                page.raw_html_sha256,
                page.fetched_at_unix_ms,
            ],
        )?;

        let page_id: i64 = tx.query_row(
            "SELECT id FROM pages WHERE run_id = ?1 AND url = ?2",
            params![run_id, page.url],
            |r| r.get(0),
        )?;

        tx.execute("DELETE FROM links WHERE source_page_id = ?1", params![page_id])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO links (run_id, source_page_id, source_url, target_url, anchor_text, rel, is_internal, in_boilerplate_landmark)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for link in &page.links {
                stmt.execute(params![
                    run_id,
                    page_id,
                    page.final_url,
                    link.target_url,
                    link.anchor_text,
                    link.rel,
                    i64::from(link.is_internal),
                    i64::from(link.in_boilerplate_landmark),
                ])?;
            }
        }

        tx.execute(
            "UPDATE crawl_runs SET pages_crawled = (SELECT COUNT(*) FROM pages WHERE run_id = ?1) WHERE id = ?1",
            params![run_id],
        )?;
        tx.commit()?;
        Ok(page_id)
    }

    pub fn record_failure(&self, run_id: i64) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE crawl_runs SET pages_failed = pages_failed + 1 WHERE id = ?1",
            params![run_id],
        )?;
        Ok(())
    }

    pub fn finish_run(&self, run_id: i64, status: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE crawl_runs SET status = ?2, finished_at_unix_ms = ?3 WHERE id = ?1",
            params![run_id, status, now_unix_ms()],
        )?;
        Ok(())
    }

    pub fn list_runs(&self) -> Result<Vec<RunRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, start_url, status, started_at_unix_ms, finished_at_unix_ms, pages_crawled, pages_failed
             FROM crawl_runs ORDER BY id DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(RunRecord {
                    id: r.get(0)?,
                    start_url: r.get(1)?,
                    status: r.get(2)?,
                    started_at_unix_ms: r.get(3)?,
                    finished_at_unix_ms: r.get(4)?,
                    pages_crawled: r.get::<_, i64>(5)? as usize,
                    pages_failed: r.get::<_, i64>(6)? as usize,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Start URL of one run.
    pub fn run_start_url(&self, run_id: i64) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT start_url FROM crawl_runs WHERE id = ?1",
                params![run_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Requested URL (before redirects) of every page in one run.
    pub fn list_page_urls(&self, run_id: i64) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT url FROM pages WHERE run_id = ?1 ORDER BY id ASC")?;
        let urls = stmt
            .query_map(params![run_id], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(urls)
    }

    pub fn run_summary(&self, run_id: i64) -> Result<RunSummary, StoreError> {
        let summary = self.conn.query_row(
            "
            SELECT
                COUNT(*),
                COALESCE(SUM(CASE WHEN status_code BETWEEN 200 AND 299 AND redirect_hops = 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN redirect_hops > 0 OR status_code BETWEEN 300 AND 399 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status_code BETWEEN 400 AND 499 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status_code >= 500 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(critical_count), 0),
                COALESCE(SUM(warning_count), 0),
                COALESCE(CAST(AVG(response_time_ms) AS INTEGER), 0)
            FROM pages
            WHERE run_id = ?1
            ",
            params![run_id],
            |r| {
                Ok(RunSummary {
                    total_pages: r.get::<_, i64>(0)? as usize,
                    status_2xx: r.get::<_, i64>(1)? as usize,
                    status_3xx: r.get::<_, i64>(2)? as usize,
                    status_4xx: r.get::<_, i64>(3)? as usize,
                    status_5xx: r.get::<_, i64>(4)? as usize,
                    critical_issues: r.get::<_, i64>(5)? as usize,
                    warning_issues: r.get::<_, i64>(6)? as usize,
                    avg_response_ms: r.get::<_, i64>(7)? as u64,
                })
            },
        )?;
        Ok(summary)
    }

    pub fn upsert_overlays(
        &mut self,
        run_id: i64,
        overlays: &[UrlOverlayRecord],
    ) -> Result<usize, StoreError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO url_overlays (
                    run_id, url, gsc_clicks_28d, gsc_impressions_28d,
                    avg_position, cannibalizing_with, suggested_section_links
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(run_id, url) DO UPDATE SET
                    gsc_clicks_28d = excluded.gsc_clicks_28d,
                    gsc_impressions_28d = excluded.gsc_impressions_28d,
                    avg_position = excluded.avg_position,
                    cannibalizing_with = excluded.cannibalizing_with,
                    suggested_section_links = excluded.suggested_section_links",
            )?;
            for ov in overlays {
                let normalized_url = normalize_overlay_url(&ov.url);
                stmt.execute(params![
                    run_id,
                    normalized_url,
                    ov.gsc_clicks_28d.map(|v| v as i64),
                    ov.gsc_impressions_28d.map(|v| v as i64),
                    ov.avg_position.map(f64::from),
                    ov.cannibalizing_with,
                    i64::from(ov.suggested_section_links),
                ])?;
            }
        }
        tx.commit()?;
        Ok(overlays.len())
    }

    pub fn get_overlays(&self, run_id: i64) -> Result<Vec<UrlOverlayRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT url, gsc_clicks_28d, gsc_impressions_28d, avg_position,
                    cannibalizing_with, suggested_section_links
             FROM url_overlays
             WHERE run_id = ?1
             ORDER BY url ASC",
        )?;
        let rows = stmt
            .query_map(params![run_id], |r| {
                Ok(UrlOverlayRecord {
                    url: r.get(0)?,
                    gsc_clicks_28d: r.get::<_, Option<i64>>(1)?.map(|v| v.max(0) as u64),
                    gsc_impressions_28d: r.get::<_, Option<i64>>(2)?.map(|v| v.max(0) as u64),
                    avg_position: r.get::<_, Option<f64>>(3)?.map(|v| v as f32),
                    cannibalizing_with: r.get(4)?,
                    suggested_section_links: r.get::<_, i64>(5)?.max(0) as u32,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn upsert_link_probes(
        &mut self,
        run_id: i64,
        probes: &[LinkProbeResult],
    ) -> Result<usize, StoreError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO link_probes (
                    run_id, url, status_code, initial_status_code,
                    redirect_hops, final_url, error_message, checked_at_unix_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(run_id, url) DO UPDATE SET
                    status_code = excluded.status_code,
                    initial_status_code = excluded.initial_status_code,
                    redirect_hops = excluded.redirect_hops,
                    final_url = excluded.final_url,
                    error_message = excluded.error_message,
                    checked_at_unix_ms = excluded.checked_at_unix_ms",
            )?;
            for probe in probes {
                stmt.execute(params![
                    run_id,
                    probe.url,
                    i64::from(probe.status_code),
                    probe.initial_status_code.map(i64::from),
                    i64::from(probe.redirect_hops),
                    probe.final_url,
                    probe.error_message,
                    probe.checked_at_unix_ms,
                ])?;
            }
        }
        tx.commit()?;
        Ok(probes.len())
    }

    /// List up to `limit` distinct target URLs in `run_id` that have not been crawled in `pages`
    /// or probed in `link_probes`, prioritizing uncrawled internal links before external links.
    ///
    /// Runs in linear O(pages + probes + links) time via in-memory set filtering instead of
    /// quadratic correlated `NOT EXISTS` subqueries with `RTRIM(...)`.
    pub fn list_unprobed_outlinks(
        &self,
        run_id: i64,
        limit: usize,
    ) -> Result<Vec<String>, StoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let mut known = HashSet::new();
        {
            let mut page_stmt = self
                .conn
                .prepare("SELECT url, final_url FROM pages WHERE run_id = ?1")?;
            let page_rows = page_stmt.query_map(params![run_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in page_rows {
                let (url, final_url) = row?;
                known.insert(url.trim_end_matches('/').to_owned());
                known.insert(final_url.trim_end_matches('/').to_owned());
            }
        }
        {
            let mut probe_stmt = self
                .conn
                .prepare("SELECT url FROM link_probes WHERE run_id = ?1")?;
            let probe_rows = probe_stmt.query_map(params![run_id], |r| r.get::<_, String>(0))?;
            for row in probe_rows {
                let url = row?;
                known.insert(url.trim_end_matches('/').to_owned());
            }
        }

        let mut aggregated: HashMap<String, (bool, usize)> = HashMap::new();
        {
            let mut link_stmt = self
                .conn
                .prepare("SELECT target_url, is_internal FROM links WHERE run_id = ?1")?;
            let link_rows = link_stmt.query_map(params![run_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0))
            })?;
            for row in link_rows {
                let (target_url, is_internal) = row?;
                let trimmed = target_url.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let is_http = target_url
                    .get(..7)
                    .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
                    || target_url
                        .get(..8)
                        .is_some_and(|p| p.eq_ignore_ascii_case("https://"));
                if !is_http {
                    continue;
                }
                if known.contains(target_url.trim_end_matches('/')) {
                    continue;
                }
                let entry = aggregated.entry(target_url).or_insert((false, 0));
                entry.0 |= is_internal;
                entry.1 += 1;
            }
        }

        let mut ranked: Vec<(String, bool, usize)> = aggregated
            .into_iter()
            .map(|(url, (is_internal, count))| (url, is_internal, count))
            .collect();
        ranked.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        ranked.truncate(limit);

        Ok(ranked.into_iter().map(|(url, _, _)| url).collect())
    }

    pub fn query_pages(&self, run_id: i64, query: &PageQuery) -> Result<PageSlice, StoreError> {
        let mut clauses = vec!["p.run_id = ?".to_owned()];
        let mut values: Vec<Value> = vec![Value::Integer(run_id)];

        match query.filter {
            StatusFilter::All => {}
            StatusFilter::Ok2xx => {
                clauses.push("p.status_code BETWEEN 200 AND 299 AND p.redirect_hops = 0".into());
            }
            StatusFilter::Redirect3xx => {
                clauses.push("(p.redirect_hops > 0 OR p.status_code BETWEEN 300 AND 399)".into());
            }
            StatusFilter::ClientError4xx => {
                clauses.push("p.status_code BETWEEN 400 AND 499".into());
            }
            StatusFilter::ServerError5xx => clauses.push("p.status_code >= 500".into()),
            StatusFilter::WithIssues => clauses.push("p.issues_count > 0".into()),
        }

        let needle = query.search.trim();
        if !needle.is_empty() {
            let pattern = format!("%{}%", needle.to_ascii_lowercase());
            clauses.push("(LOWER(p.url) LIKE ? OR LOWER(COALESCE(p.title, '')) LIKE ? OR LOWER(COALESCE(p.h1, '')) LIKE ?)".into());
            values.push(Value::Text(pattern.clone()));
            values.push(Value::Text(pattern.clone()));
            values.push(Value::Text(pattern));
        }

        if let Some(code) = query.issue_code.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            if code == "cannibalization" {
                clauses.push("COALESCE(o1.cannibalizing_with, o2.cannibalizing_with) IS NOT NULL".into());
            } else if code != "crawl_trap" {
                clauses.push("p.issues_json LIKE ?".into());
                values.push(Value::Text(format!("%\"code\":\"{code}\"%")));
            }
        }

        if let Some(min_ms) = query.min_ttfb_ms {
            clauses.push("p.response_time_ms >= ?".into());
            values.push(Value::Integer(min_ms.min(i64::MAX as u64) as i64));
        }

        if let Some(max_ms) = query.max_ttfb_ms {
            clauses.push("p.response_time_ms <= ?".into());
            values.push(Value::Integer(max_ms.min(i64::MAX as u64) as i64));
        }

        if let Some(max_words) = query.max_word_count {
            clauses.push("p.word_count <= ?".into());
            values.push(Value::Integer(i64::from(max_words)));
        }

        if query.only_missing_alt {
            clauses.push(
                "(p.images_missing_alt > 0 OR p.issues_json LIKE '%\"code\":\"images_missing_alt\"%' OR p.issues_json LIKE '%\"code\":\"missing_alt_text\"%')".into(),
            );
        }

        if query.only_redirects {
            clauses.push("(p.redirect_hops > 0 OR p.status_code BETWEEN 300 AND 399)".into());
        }

        let where_sql = clauses.join(" AND ");
        let order_col = match query.sort {
            SortColumn::Id => "p.id",
            SortColumn::Url => "p.url",
            SortColumn::Status => "p.status_code",
            SortColumn::Depth => "p.depth",
            SortColumn::WordCount => "p.word_count",
            SortColumn::Issues => "p.issues_count",
            SortColumn::ResponseTime => "p.response_time_ms",
        };
        let dir = if query.descending { "DESC" } else { "ASC" };
        let limit = query.limit.clamp(1, 25_000);
        let offset = query.offset;

        let join_sql = "FROM pages p
             LEFT JOIN url_overlays o1 ON o1.run_id = p.run_id AND o1.url = p.url
             LEFT JOIN url_overlays o2 ON o1.id IS NULL AND o2.run_id = p.run_id AND o2.url = p.final_url";

        if let Some(tpl) = query.template_id.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            let assignment = sounding::load_template_assignment(&self.conn, run_id)?;
            let rows_sql = format!(
                "SELECT p.id, p.url, p.final_url, p.status_code, p.depth, p.title, p.h1, p.word_count,
                        p.internal_links_count, p.external_links_count, p.redirect_hops,
                        p.issues_count, p.critical_count, p.response_time_ms,
                        COALESCE(o1.url, o2.url),
                        COALESCE(o1.gsc_clicks_28d, o2.gsc_clicks_28d),
                        COALESCE(o1.gsc_impressions_28d, o2.gsc_impressions_28d),
                        COALESCE(o1.avg_position, o2.avg_position),
                        COALESCE(o1.cannibalizing_with, o2.cannibalizing_with),
                        COALESCE(o1.suggested_section_links, o2.suggested_section_links)
                 {join_sql}
                 WHERE {where_sql}
                 ORDER BY {order_col} {dir}, p.id ASC"
            );
            let mut stmt = self.conn.prepare(&rows_sql)?;
            let all_rows = stmt
                .query_map(rusqlite::params_from_iter(values.iter()), |r| {
                    Ok(PageRow {
                        id: r.get(0)?,
                        url: r.get(1)?,
                        final_url: r.get(2)?,
                        status_code: r.get::<_, i64>(3)? as u16,
                        depth: r.get::<_, i64>(4)? as u32,
                        title: r.get(5)?,
                        h1: r.get(6)?,
                        word_count: r.get::<_, i64>(7)? as u32,
                        internal_links_count: r.get::<_, i64>(8)? as u32,
                        external_links_count: r.get::<_, i64>(9)? as u32,
                        redirect_hops: r.get::<_, i64>(10)? as usize,
                        issues_count: r.get::<_, i64>(11)? as usize,
                        critical_count: r.get::<_, i64>(12)? as usize,
                        response_time_ms: r.get::<_, i64>(13)? as u64,
                        overlay: read_overlay_from_row(r, 14)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let filtered: Vec<PageRow> = all_rows
                .into_iter()
                .filter(|row| assignment.url_matches_template(&row.url, tpl))
                .collect();
            let total_matching = filtered.len();
            let rows = filtered.into_iter().skip(offset).take(limit).collect();
            return Ok(PageSlice {
                total_matching,
                offset,
                rows,
            });
        }

        let count_sql = format!("SELECT COUNT(*) {join_sql} WHERE {where_sql}");
        let total_matching: usize = self
            .conn
            .query_row(&count_sql, rusqlite::params_from_iter(values.iter()), |r| {
                Ok(r.get::<_, i64>(0)? as usize)
            })?;

        let mut page_values = values;
        page_values.push(Value::Integer(limit as i64));
        page_values.push(Value::Integer(offset as i64));

        let rows_sql = format!(
            "SELECT p.id, p.url, p.final_url, p.status_code, p.depth, p.title, p.h1, p.word_count,
                    p.internal_links_count, p.external_links_count, p.redirect_hops,
                    p.issues_count, p.critical_count, p.response_time_ms,
                    COALESCE(o1.url, o2.url),
                    COALESCE(o1.gsc_clicks_28d, o2.gsc_clicks_28d),
                    COALESCE(o1.gsc_impressions_28d, o2.gsc_impressions_28d),
                    COALESCE(o1.avg_position, o2.avg_position),
                    COALESCE(o1.cannibalizing_with, o2.cannibalizing_with),
                    COALESCE(o1.suggested_section_links, o2.suggested_section_links)
             {join_sql}
             WHERE {where_sql}
             ORDER BY {order_col} {dir}, p.id ASC
             LIMIT ? OFFSET ?"
        );
        let mut stmt = self.conn.prepare(&rows_sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(page_values.iter()), |r| {
                Ok(PageRow {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    final_url: r.get(2)?,
                    status_code: r.get::<_, i64>(3)? as u16,
                    depth: r.get::<_, i64>(4)? as u32,
                    title: r.get(5)?,
                    h1: r.get(6)?,
                    word_count: r.get::<_, i64>(7)? as u32,
                    internal_links_count: r.get::<_, i64>(8)? as u32,
                    external_links_count: r.get::<_, i64>(9)? as u32,
                    redirect_hops: r.get::<_, i64>(10)? as usize,
                    issues_count: r.get::<_, i64>(11)? as usize,
                    critical_count: r.get::<_, i64>(12)? as usize,
                    response_time_ms: r.get::<_, i64>(13)? as u64,
                    overlay: read_overlay_from_row(r, 14)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(PageSlice {
            total_matching,
            offset: query.offset,
            rows,
        })
    }

    /// Query one of the canonical outlier datasets using a single source-of-truth filter and
    /// ordering definition shared across UI triage views and tabular chart exports.
    pub fn query_outliers(
        &self,
        run_id: i64,
        kind: OutliersKind,
        limit: usize,
    ) -> Result<PageSlice, StoreError> {
        if limit == 0 {
            return Ok(PageSlice {
                total_matching: 0,
                offset: 0,
                rows: Vec::new(),
            });
        }
        let capped_limit = limit.min(25_000);
        match kind {
            OutliersKind::Slow => {
                let mut q = PageQuery {
                    min_ttfb_ms: Some(400),
                    sort: SortColumn::ResponseTime,
                    descending: true,
                    limit: capped_limit,
                    ..Default::default()
                };
                let slice = self.query_pages(run_id, &q)?;
                if slice.rows.is_empty() {
                    q.min_ttfb_ms = None;
                    self.query_pages(run_id, &q)
                } else {
                    Ok(slice)
                }
            }
            OutliersKind::Deep => self.query_deep_outliers(run_id, capped_limit),
            OutliersKind::Broken => self.query_broken_outliers(run_id, capped_limit),
            OutliersKind::Redirects => self.query_pages(
                run_id,
                &PageQuery {
                    only_redirects: true,
                    sort: SortColumn::Status,
                    descending: false,
                    limit: capped_limit,
                    ..Default::default()
                },
            ),
            OutliersKind::Thin => self.query_pages(
                run_id,
                &PageQuery {
                    filter: StatusFilter::Ok2xx,
                    max_word_count: Some(300),
                    sort: SortColumn::WordCount,
                    descending: false,
                    limit: capped_limit,
                    ..Default::default()
                },
            ),
            OutliersKind::MissingAlt => self.query_pages(
                run_id,
                &PageQuery {
                    only_missing_alt: true,
                    sort: SortColumn::Issues,
                    descending: true,
                    limit: capped_limit,
                    ..Default::default()
                },
            ),
        }
    }

    fn query_broken_outliers(&self, run_id: i64, limit: usize) -> Result<PageSlice, StoreError> {
        let total_matching: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM pages WHERE run_id = ?1 AND status_code >= 400",
            params![run_id],
            |r| Ok(r.get::<_, i64>(0)? as usize),
        )?;

        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.url, p.final_url, p.status_code, p.depth, p.title, p.h1, p.word_count,
                    p.internal_links_count, p.external_links_count, p.redirect_hops,
                    p.issues_count, p.critical_count, p.response_time_ms,
                    COALESCE(o1.url, o2.url),
                    COALESCE(o1.gsc_clicks_28d, o2.gsc_clicks_28d),
                    COALESCE(o1.gsc_impressions_28d, o2.gsc_impressions_28d),
                    COALESCE(o1.avg_position, o2.avg_position),
                    COALESCE(o1.cannibalizing_with, o2.cannibalizing_with),
                    COALESCE(o1.suggested_section_links, o2.suggested_section_links)
             FROM pages p
             LEFT JOIN url_overlays o1 ON o1.run_id = p.run_id AND o1.url = p.url
             LEFT JOIN url_overlays o2 ON o1.id IS NULL AND o2.run_id = p.run_id AND o2.url = p.final_url
             WHERE p.run_id = ?1 AND p.status_code >= 400
             ORDER BY p.status_code DESC, p.id ASC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![run_id, limit as i64], read_page_row)?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(PageSlice {
            total_matching,
            offset: 0,
            rows,
        })
    }

    fn query_deep_outliers(&self, run_id: i64, limit: usize) -> Result<PageSlice, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.url, p.final_url, p.status_code, p.depth, p.title, p.h1, p.word_count,
                    p.internal_links_count, p.external_links_count, p.redirect_hops,
                    p.issues_count, p.critical_count, p.response_time_ms,
                    COALESCE(o1.url, o2.url),
                    COALESCE(o1.gsc_clicks_28d, o2.gsc_clicks_28d),
                    COALESCE(o1.gsc_impressions_28d, o2.gsc_impressions_28d),
                    COALESCE(o1.avg_position, o2.avg_position),
                    COALESCE(o1.cannibalizing_with, o2.cannibalizing_with),
                    COALESCE(o1.suggested_section_links, o2.suggested_section_links)
             FROM pages p
             LEFT JOIN url_overlays o1 ON o1.run_id = p.run_id AND o1.url = p.url
             LEFT JOIN url_overlays o2 ON o1.id IS NULL AND o2.run_id = p.run_id AND o2.url = p.final_url
             WHERE p.run_id = ?1
             ORDER BY p.id ASC",
        )?;
        let all_rows = stmt
            .query_map(params![run_id], read_page_row)?
            .collect::<Result<Vec<_>, _>>()?;

        if all_rows.is_empty() {
            return Ok(PageSlice {
                total_matching: 0,
                offset: 0,
                rows: Vec::new(),
            });
        }

        let nodes: Vec<(i64, &str, u32)> = all_rows
            .iter()
            .map(|r| (r.id, r.url.as_str(), r.depth))
            .collect();
        let bfs = sounding::compute_bfs_depths_for_nodes(&self.conn, run_id, &nodes)?;

        let mut entries: Vec<(PageRow, bool)> = all_rows
            .into_iter()
            .zip(bfs)
            .map(|(mut row, (bfs_depth, _, is_unlinked))| {
                row.depth = bfs_depth;
                (row, is_unlinked)
            })
            .collect();

        let has_deep_or_unlinked = entries
            .iter()
            .any(|(row, is_unlinked)| *is_unlinked || row.depth >= 3);
        if has_deep_or_unlinked {
            entries.retain(|(row, is_unlinked)| *is_unlinked || row.depth >= 3);
        }

        entries.sort_by(|(a, a_unlinked), (b, b_unlinked)| {
            b_unlinked
                .cmp(a_unlinked)
                .then_with(|| b.depth.cmp(&a.depth))
                .then_with(|| b.response_time_ms.cmp(&a.response_time_ms))
                .then_with(|| a.id.cmp(&b.id))
        });

        let total_matching = entries.len();
        let rows = entries
            .into_iter()
            .take(limit)
            .map(|(row, _)| row)
            .collect();

        Ok(PageSlice {
            total_matching,
            offset: 0,
            rows,
        })
    }

    pub fn find_page_id_by_url(
        &self,
        run_id: i64,
        url: &str,
    ) -> Result<Option<i64>, StoreError> {
        let trimmed = url.trim();
        let alt = if trimmed.ends_with('/') {
            trimmed.trim_end_matches('/').to_owned()
        } else {
            format!("{trimmed}/")
        };
        let found = self
            .conn
            .query_row(
                "SELECT id FROM pages
                 WHERE run_id = ?1 AND (url = ?2 OR final_url = ?2 OR url = ?3 OR final_url = ?3)
                 ORDER BY id ASC LIMIT 1",
                params![run_id, trimmed, alt],
                |r| r.get::<_, i64>(0),
            )
            .optional()?;
        Ok(found)
    }

    pub fn inspect_page(&self, page_id: i64) -> Result<Option<PageInspectorData>, StoreError> {
        let base = self
            .conn
            .query_row(
                "SELECT p.run_id, p.id, p.url, p.final_url, p.status_code, p.depth, p.title, p.h1, p.word_count,
                        p.internal_links_count, p.external_links_count, p.redirect_hops,
                        p.issues_count, p.critical_count, p.response_time_ms,
                        p.content_type, p.meta_description, p.canonical_url, p.robots_meta,
                        p.heading_count, p.images_count, p.images_missing_alt,
                        p.json_ld_json, p.redirect_chain_json, p.issues_json,
                        p.raw_html_sha256, p.raw_html_gzip IS NOT NULL, p.fetched_at_unix_ms,
                        COALESCE(o1.url, o2.url),
                        COALESCE(o1.gsc_clicks_28d, o2.gsc_clicks_28d),
                        COALESCE(o1.gsc_impressions_28d, o2.gsc_impressions_28d),
                        COALESCE(o1.avg_position, o2.avg_position),
                        COALESCE(o1.cannibalizing_with, o2.cannibalizing_with),
                        COALESCE(o1.suggested_section_links, o2.suggested_section_links)
                 FROM pages p
                 LEFT JOIN url_overlays o1 ON o1.run_id = p.run_id AND o1.url = p.url
                 LEFT JOIN url_overlays o2 ON o1.id IS NULL AND o2.run_id = p.run_id AND o2.url = p.final_url
                 WHERE p.id = ?1",
                params![page_id],
                |r| {
                    let overlay = read_overlay_from_row(r, 28)?;
                    Ok((
                        r.get::<_, i64>(0)?,
                        PageRow {
                            id: r.get(1)?,
                            url: r.get(2)?,
                            final_url: r.get(3)?,
                            status_code: r.get::<_, i64>(4)? as u16,
                            depth: r.get::<_, i64>(5)? as u32,
                            title: r.get(6)?,
                            h1: r.get(7)?,
                            word_count: r.get::<_, i64>(8)? as u32,
                            internal_links_count: r.get::<_, i64>(9)? as u32,
                            external_links_count: r.get::<_, i64>(10)? as u32,
                            redirect_hops: r.get::<_, i64>(11)? as usize,
                            issues_count: r.get::<_, i64>(12)? as usize,
                            critical_count: r.get::<_, i64>(13)? as usize,
                            response_time_ms: r.get::<_, i64>(14)? as u64,
                            overlay: overlay.clone(),
                        },
                        r.get::<_, Option<String>>(15)?,
                        r.get::<_, Option<String>>(16)?,
                        r.get::<_, Option<String>>(17)?,
                        r.get::<_, Option<String>>(18)?,
                        r.get::<_, i64>(19)? as u32,
                        r.get::<_, i64>(20)? as u32,
                        r.get::<_, i64>(21)? as u32,
                        r.get::<_, String>(22)?,
                        r.get::<_, String>(23)?,
                        r.get::<_, String>(24)?,
                        r.get::<_, Option<String>>(25)?,
                        r.get::<_, bool>(26)?,
                        r.get::<_, i64>(27)?,
                        overlay,
                    ))
                },
            )
            .optional()?;

        let Some((
            run_id,
            row,
            content_type,
            meta_description,
            canonical_url,
            robots_meta,
            heading_count,
            images_count,
            images_missing_alt,
            json_ld_json,
            redirect_chain_json,
            issues_json,
            raw_html_sha256,
            has_raw_snapshot,
            fetched_at_unix_ms,
            overlay,
        )) = base
        else {
            return Ok(None);
        };

        let mut out_stmt = self.conn.prepare(
            "SELECT target_url, anchor_text, rel, is_internal, in_boilerplate_landmark
             FROM links WHERE source_page_id = ?1 LIMIT 200",
        )?;
        let outlinks = out_stmt
            .query_map(params![page_id], |r| {
                Ok(ExtractedLink {
                    target_url: r.get(0)?,
                    anchor_text: r.get(1)?,
                    rel: r.get(2)?,
                    is_internal: r.get::<_, i64>(3)? != 0,
                    in_boilerplate_landmark: r.get::<_, i64>(4)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let outlink_statuses = self.resolve_outlink_statuses(run_id, page_id, &outlinks)?;

        let mut in_stmt = self.conn.prepare(
            "SELECT l.source_url, l.anchor_text, l.in_boilerplate_landmark,
                    p.url, p.status_code, p.redirect_hops, p.redirect_chain_json, p.final_url
             FROM links l
             LEFT JOIN pages p ON p.id = l.source_page_id
             WHERE l.run_id = ?1 AND (l.target_url = ?2 OR l.target_url = ?3)
             LIMIT 200",
        )?;
        let inlinks = in_stmt
            .query_map(params![run_id, &row.url, &row.final_url], |r| {
                let source_url: String = r.get(0)?;
                let anchor_text: String = r.get(1)?;
                let in_boilerplate_landmark = r.get::<_, i64>(2)? != 0;
                let page_url: Option<String> = r.get(3)?;
                let status_code: Option<i64> = r.get(4)?;
                let redirect_hops: Option<i64> = r.get(5)?;
                let redirect_chain_json: Option<String> = r.get(6)?;
                let final_url: Option<String> = r.get(7)?;
                let status = match status_code {
                    Some(code) => status_from_page_row(
                        code,
                        redirect_hops.unwrap_or(0),
                        redirect_chain_json.as_deref().unwrap_or("[]"),
                        page_url.as_deref().unwrap_or(&source_url),
                        final_url.as_deref().unwrap_or(&source_url),
                        true,
                        LinkStatusSource::CrawledRun,
                    ),
                    None => LinkStatusInfo::default(),
                };
                Ok(InlinkRef {
                    source_url,
                    anchor_text,
                    in_boilerplate_landmark,
                    status,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Some(PageInspectorData {
            run_id,
            fetched_at_unix_ms,
            row,
            content_type,
            meta_description,
            canonical_url,
            robots_meta,
            heading_count,
            images_count,
            images_missing_alt,
            json_ld_types: serde_json::from_str(&json_ld_json)?,
            redirect_chain: serde_json::from_str(&redirect_chain_json)?,
            issues: serde_json::from_str(&issues_json)?,
            outlinks,
            outlink_statuses,
            inlinks,
            raw_html_sha256,
            has_raw_snapshot,
            overlay,
        }))
    }

    fn resolve_outlink_statuses(
        &self,
        run_id: i64,
        page_id: i64,
        outlinks: &[ExtractedLink],
    ) -> Result<HashMap<String, LinkStatusInfo>, StoreError> {
        let mut distinct_urls = Vec::new();
        let mut seen = HashSet::new();
        for link in outlinks {
            if seen.insert(link.target_url.clone()) {
                distinct_urls.push(link.target_url.clone());
            }
        }
        if outlinks.len() >= 200 {
            let mut extra_stmt = self
                .conn
                .prepare("SELECT DISTINCT target_url FROM links WHERE source_page_id = ?1 LIMIT 500")?;
            let extras = extra_stmt
                .query_map(params![page_id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for url in extras {
                if seen.insert(url.clone()) {
                    distinct_urls.push(url);
                }
            }
        }

        if distinct_urls.is_empty() {
            return Ok(HashMap::new());
        }

        let mut tier1_page_stmt = self.conn.prepare(
            "SELECT url, final_url, status_code, redirect_hops, redirect_chain_json
             FROM pages
             WHERE run_id = ?1 AND (url = ?2 OR url = ?3 OR final_url = ?2 OR final_url = ?3)
             ORDER BY CASE
                 WHEN url = ?2 THEN 0
                 WHEN url = ?3 THEN 1
                 WHEN final_url = ?2 THEN 2
                 ELSE 3
             END, id ASC
             LIMIT 1",
        )?;

        let mut tier2_probe_stmt = self.conn.prepare(
            "SELECT status_code, initial_status_code, redirect_hops, final_url, error_message
             FROM link_probes
             WHERE run_id = ?1 AND (url = ?2 OR url = ?3)
             ORDER BY CASE WHEN url = ?2 THEN 0 ELSE 1 END, id DESC
             LIMIT 1",
        )?;

        let mut tier3_page_stmt = self.conn.prepare(
            "SELECT run_id, url, final_url, status_code, redirect_hops, redirect_chain_json
             FROM pages
             WHERE run_id < ?1 AND (url = ?2 OR url = ?3 OR final_url = ?2 OR final_url = ?3)
             ORDER BY run_id DESC, CASE
                 WHEN url = ?2 THEN 0
                 WHEN url = ?3 THEN 1
                 WHEN final_url = ?2 THEN 2
                 ELSE 3
             END, id ASC
             LIMIT 1",
        )?;

        let mut tier3_probe_stmt = self.conn.prepare(
            "SELECT run_id, status_code, initial_status_code, redirect_hops, final_url, error_message
             FROM link_probes
             WHERE run_id < ?1 AND (url = ?2 OR url = ?3)
             ORDER BY run_id DESC, CASE WHEN url = ?2 THEN 0 ELSE 1 END, id DESC
             LIMIT 1",
        )?;

        let mut resolved = HashMap::with_capacity(distinct_urls.len());
        for target_url in distinct_urls {
            let trimmed = target_url.trim();
            if trimmed.is_empty() {
                continue;
            }
            let alt = url_trailing_slash_alt(trimmed);

            // Tier 1: Crawled page in the active run.
            if let Some((p_url, p_final, status_code, hops, chain_json)) = tier1_page_stmt
                .query_row(params![run_id, trimmed, &alt], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .optional()?
            {
                let matched_by_url = p_url == trimmed || p_url == alt;
                resolved.insert(
                    target_url,
                    status_from_page_row(
                        status_code,
                        hops,
                        &chain_json,
                        &p_url,
                        &p_final,
                        matched_by_url,
                        LinkStatusSource::CrawledRun,
                    ),
                );
                continue;
            }

            // Tier 2: HEAD/GET probe persisted for the active run.
            if let Some((status_code, init_code, hops, final_url, error_msg)) = tier2_probe_stmt
                .query_row(params![run_id, trimmed, &alt], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                })
                .optional()?
            {
                resolved.insert(
                    target_url,
                    status_from_probe_row(
                        status_code,
                        init_code,
                        hops,
                        final_url,
                        error_msg,
                        LinkStatusSource::HeadProbe,
                    ),
                );
                continue;
            }

            // Tier 3: Most recent prior crawl page or link probe from older runs.
            let prev_page = tier3_page_stmt
                .query_row(params![run_id, trimmed, &alt], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })
                .optional()?;
            let prev_probe = tier3_probe_stmt
                .query_row(params![run_id, trimmed, &alt], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                })
                .optional()?;

            let chosen = match (prev_page, prev_probe) {
                (Some((p_run, p_url, p_final, code, hops, chain_json)), Some((pr_run, pr_code, pr_init, pr_hops, pr_final, pr_err))) => {
                    if p_run >= pr_run {
                        let matched_by_url = p_url == trimmed || p_url == alt;
                        Some(status_from_page_row(
                            code,
                            hops,
                            &chain_json,
                            &p_url,
                            &p_final,
                            matched_by_url,
                            LinkStatusSource::PreviousRun,
                        ))
                    } else {
                        Some(status_from_probe_row(
                            pr_code,
                            pr_init,
                            pr_hops,
                            pr_final,
                            pr_err,
                            LinkStatusSource::PreviousRun,
                        ))
                    }
                }
                (Some((_, p_url, p_final, code, hops, chain_json)), None) => {
                    let matched_by_url = p_url == trimmed || p_url == alt;
                    Some(status_from_page_row(
                        code,
                        hops,
                        &chain_json,
                        &p_url,
                        &p_final,
                        matched_by_url,
                        LinkStatusSource::PreviousRun,
                    ))
                }
                (None, Some((_, pr_code, pr_init, pr_hops, pr_final, pr_err))) => {
                    Some(status_from_probe_row(
                        pr_code,
                        pr_init,
                        pr_hops,
                        pr_final,
                        pr_err,
                        LinkStatusSource::PreviousRun,
                    ))
                }
                (None, None) => None,
            };

            if let Some(info) = chosen {
                resolved.insert(target_url, info);
            }
        }

        Ok(resolved)
    }

    pub fn raw_pages_for_sync(
        &self,
        run_id: i64,
        after_page_id: i64,
        limit: usize,
    ) -> Result<Vec<StoredRawPage>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, url, final_url, status_code, content_type, fetched_at_unix_ms, raw_html_gzip, raw_html_sha256
             FROM pages
             WHERE run_id = ?1 AND id > ?2
             ORDER BY id ASC
             LIMIT ?3",
        )?;
        let items = stmt
            .query_map(params![run_id, after_page_id, limit as i64], |r| {
                Ok(StoredRawPage {
                    page_id: r.get(0)?,
                    url: r.get(1)?,
                    final_url: r.get(2)?,
                    status_code: r.get::<_, i64>(3)? as u16,
                    content_type: r.get(4)?,
                    fetched_at_unix_ms: r.get(5)?,
                    raw_html_gzip: r.get(6)?,
                    raw_html_sha256: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(items)
    }

    pub fn diff_runs(&self, base_run_id: i64, compare_run_id: i64) -> Result<CrawlDiff, StoreError> {
        let load = |run_id: i64| -> Result<HashMap<String, (u16, Option<String>)>, StoreError> {
            let mut stmt = self
                .conn
                .prepare("SELECT url, status_code, title FROM pages WHERE run_id = ?1")?;
            let map = stmt
                .query_map(params![run_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        (r.get::<_, i64>(1)? as u16, r.get::<_, Option<String>>(2)?),
                    ))
                })?
                .collect::<Result<HashMap<_, _>, _>>()?;
            Ok(map)
        };

        let base = load(base_run_id)?;
        let cmp = load(compare_run_id)?;
        let mut diff = CrawlDiff::default();

        for (url, (new_status, new_title)) in &cmp {
            match base.get(url) {
                None => diff.added_urls.push(url.clone()),
                Some((old_status, old_title)) => {
                    if old_status != new_status {
                        diff.status_changes.push(StatusChange {
                            url: url.clone(),
                            old_status: *old_status,
                            new_status: *new_status,
                        });
                    }
                    if old_title != new_title {
                        diff.title_changes.push(TitleChange {
                            url: url.clone(),
                            old_title: old_title.clone(),
                            new_title: new_title.clone(),
                        });
                    }
                }
            }
        }
        for url in base.keys() {
            if !cmp.contains_key(url) {
                diff.removed_urls.push(url.clone());
            }
        }

        diff.added_urls.sort();
        diff.removed_urls.sort();
        diff.status_changes.sort_by(|a, b| a.url.cmp(&b.url));
        diff.title_changes.sort_by(|a, b| a.url.cmp(&b.url));
        Ok(diff)
    }

    pub fn export_csv(&self, run_id: i64, mut writer: impl Write) -> Result<usize, StoreError> {
        writeln!(
            writer,
            "url,final_url,status_code,depth,title,h1,word_count,internal_links,external_links,redirect_hops,issues,response_ms"
        )?;
        let mut stmt = self.conn.prepare(
            "SELECT url, final_url, status_code, depth, title, h1, word_count,
                    internal_links_count, external_links_count, redirect_hops, issues_count, response_time_ms
             FROM pages WHERE run_id = ?1 ORDER BY id ASC",
        )?;
        let mut count = 0usize;
        let rows = stmt.query_map(params![run_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, i64>(10)?,
                r.get::<_, i64>(11)?,
            ))
        })?;

        for row in rows {
            let (url, final_url, status, depth, title, h1, words, in_l, ext_l, hops, issues, ms) =
                row?;
            writeln!(
                writer,
                "{},{},{status},{depth},{},{},{words},{in_l},{ext_l},{hops},{issues},{ms}",
                csv_escape(&url),
                csv_escape(&final_url),
                csv_escape(&title),
                csv_escape(&h1),
            )?;
            count += 1;
        }
        Ok(count)
    }

    /// List up to `limit` pages for `run_id` (capped at 25,000) for uncapped drill-downs and exports.
    pub fn list_all_pages_for_export(
        &self,
        run_id: i64,
        limit: usize,
    ) -> Result<Vec<PageRow>, StoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let slice = self.query_pages(
            run_id,
            &PageQuery {
                limit: limit.clamp(1, 25_000),
                ..Default::default()
            },
        )?;
        Ok(slice.rows)
    }

    /// Build the full Sounding Desk report (templates, depth strata, corridors, compressed root causes).
    pub fn sounding_report(
        &self,
        run_id: i64,
        compare_run_id: Option<i64>,
    ) -> Result<SoundingReport, StoreError> {
        sounding::build_sounding_report(&self.conn, run_id, compare_run_id)
    }

    /// Single-pass BFS click-depth bucketing across all 6 tiers (`0..=4` and `5 = SHELF`).
    pub fn list_pages_by_depth_buckets(
        &self,
        run_id: i64,
        template_id: Option<&str>,
        per_bucket_limit: usize,
    ) -> Result<[Vec<SamplePageSummary>; 6], StoreError> {
        sounding::list_pages_by_depth_buckets(&self.conn, run_id, template_id, per_bucket_limit)
    }

    /// Exact BFS click-depth bucket drill-down matching `sounding_report` buckets 100% identically.
    pub fn list_pages_for_depth_bucket(
        &self,
        run_id: i64,
        depth_bucket: Option<usize>,
        template_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SamplePageSummary>, StoreError> {
        sounding::list_pages_for_depth_bucket(&self.conn, run_id, depth_bucket, template_id, limit)
    }

    /// Exact internal link corridor drill-down between `from_template` and `to_template`.
    pub fn list_corridor_links(
        &self,
        run_id: i64,
        from_template: &str,
        to_template: &str,
        limit: usize,
    ) -> Result<Vec<CorridorLinkSample>, StoreError> {
        sounding::list_corridor_links(&self.conn, run_id, from_template, to_template, limit)
    }

    /// Miniature cross-section silhouettes of recent crawl runs.
    pub fn run_silhouettes(&self) -> Result<Vec<RunSilhouette>, StoreError> {
        sounding::build_run_silhouettes(&self.conn)
    }

    /// Shortest BFS click path from Depth 0 homepage to `page_id`.
    pub fn shortest_path_from_root(
        &self,
        run_id: i64,
        page_id: i64,
    ) -> Result<Vec<PathHop>, StoreError> {
        sounding::shortest_path_from_root(&self.conn, run_id, page_id)
    }

    /// Simulate adding an internal link bridge from `from_template` to `to_template`.
    pub fn simulate_link_bridge(
        &self,
        run_id: i64,
        from_template: &str,
        to_template: &str,
    ) -> Result<BridgeSimulation, StoreError> {
        sounding::simulate_link_bridge(&self.conn, run_id, from_template, to_template)
    }

    /// Longitudinal evolution of a single URL across all saved crawl runs.
    pub fn page_history(
        &self,
        url: &str,
        active_run_id: i64,
    ) -> Result<PageHistoryReport, StoreError> {
        history::build_page_history(&self.conn, url, active_run_id)
    }

    /// Stamp explicit run timestamps (used for reproducible historical demos and imports).
    /// Run deterministic content analysis on a page's stored gzipped HTML snapshot.
    pub fn page_content_analysis(&self, page_id: i64) -> Result<Option<ContentAnalysis>, StoreError> {
        content_store::load_page_content_analysis(&self.conn, page_id)
    }

    /// Build cross-page deterministic content blueprint for a template in `run_id`.
    pub fn template_content_blueprint(
        &self,
        run_id: i64,
        template_id: &str,
    ) -> Result<TemplateContentBlueprint, StoreError> {
        content_store::build_template_content_blueprint(&self.conn, run_id, template_id)
    }

    /// Run deterministic structured data analysis on a page's stored gzipped HTML snapshot.
    pub fn page_structured_data(
        &self,
        page_id: i64,
    ) -> Result<Option<StructuredDataAnalysis>, StoreError> {
        schema_store::load_page_structured_data(&self.conn, page_id)
    }

    /// Build cross-page deterministic structured data blueprint for a template in `run_id`.
    pub fn template_schema_blueprint(
        &self,
        run_id: i64,
        template_id: &str,
    ) -> Result<TemplateSchemaBlueprint, StoreError> {
        schema_store::build_template_schema_blueprint(&self.conn, run_id, template_id)
    }

    pub fn set_run_timestamps(
        &self,
        run_id: i64,
        started_at_unix_ms: i64,
        finished_at_unix_ms: Option<i64>,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE crawl_runs SET started_at_unix_ms = ?2, finished_at_unix_ms = ?3 WHERE id = ?1",
            params![run_id, started_at_unix_ms, finished_at_unix_ms],
        )?;
        self.conn.execute(
            "UPDATE pages SET fetched_at_unix_ms = ?2 WHERE run_id = ?1",
            params![run_id, started_at_unix_ms],
        )?;
        Ok(())
    }
}

fn read_page_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PageRow> {
    Ok(PageRow {
        id: r.get(0)?,
        url: r.get(1)?,
        final_url: r.get(2)?,
        status_code: r.get::<_, i64>(3)? as u16,
        depth: r.get::<_, i64>(4)? as u32,
        title: r.get(5)?,
        h1: r.get(6)?,
        word_count: r.get::<_, i64>(7)? as u32,
        internal_links_count: r.get::<_, i64>(8)? as u32,
        external_links_count: r.get::<_, i64>(9)? as u32,
        redirect_hops: r.get::<_, i64>(10)? as usize,
        issues_count: r.get::<_, i64>(11)? as usize,
        critical_count: r.get::<_, i64>(12)? as usize,
        response_time_ms: r.get::<_, i64>(13)? as u64,
        overlay: read_overlay_from_row(r, 14)?,
    })
}

pub(crate) fn status_from_page_row(
    status_code: i64,
    redirect_hops: i64,
    redirect_chain_json: &str,
    url: &str,
    final_url: &str,
    matched_by_url: bool,
    source: LinkStatusSource,
) -> LinkStatusInfo {
    let code_u16 = status_code.clamp(0, i64::from(u16::MAX)) as u16;
    if !matched_by_url {
        return LinkStatusInfo {
            status_code: Some(code_u16),
            initial_status_code: None,
            redirect_hops: 0,
            final_url: None,
            error_message: None,
            source: Some(source),
        };
    }

    let chain: Vec<RedirectHop> = serde_json::from_str(redirect_chain_json).unwrap_or_default();
    let hops = (redirect_hops.clamp(0, i64::from(u8::MAX)) as u8)
        .max(chain.len().min(usize::from(u8::MAX)) as u8);
    let initial_status_code = if hops > 0 {
        chain.first().map(|h| h.status_code)
    } else {
        None
    };
    let final_url_opt = if hops > 0 && final_url != url {
        Some(final_url.to_owned())
    } else {
        None
    };

    LinkStatusInfo {
        status_code: Some(code_u16),
        initial_status_code,
        redirect_hops: hops,
        final_url: final_url_opt,
        error_message: None,
        source: Some(source),
    }
}

pub(crate) fn status_from_probe_row(
    status_code: i64,
    initial_status_code: Option<i64>,
    redirect_hops: i64,
    final_url: Option<String>,
    error_message: Option<String>,
    source: LinkStatusSource,
) -> LinkStatusInfo {
    LinkStatusInfo {
        status_code: Some(status_code.clamp(0, i64::from(u16::MAX)) as u16),
        initial_status_code: initial_status_code
            .map(|c| c.clamp(0, i64::from(u16::MAX)) as u16),
        redirect_hops: redirect_hops.clamp(0, i64::from(u8::MAX)) as u8,
        final_url,
        error_message,
        source: Some(source),
    }
}

fn read_overlay_from_row(
    r: &rusqlite::Row<'_>,
    start_idx: usize,
) -> rusqlite::Result<Option<UrlOverlayRecord>> {
    let url: Option<String> = r.get(start_idx)?;
    let Some(url) = url else {
        return Ok(None);
    };
    let gsc_clicks_28d = r.get::<_, Option<i64>>(start_idx + 1)?.map(|v| v.max(0) as u64);
    let gsc_impressions_28d = r.get::<_, Option<i64>>(start_idx + 2)?.map(|v| v.max(0) as u64);
    let avg_position = r.get::<_, Option<f64>>(start_idx + 3)?.map(|v| v as f32);
    let cannibalizing_with = r.get::<_, Option<String>>(start_idx + 4)?;
    let suggested_section_links = r
        .get::<_, Option<i64>>(start_idx + 5)?
        .unwrap_or(0)
        .max(0) as u32;
    Ok(Some(UrlOverlayRecord {
        url,
        gsc_clicks_28d,
        gsc_impressions_28d,
        avg_position,
        cannibalizing_with,
        suggested_section_links,
    }))
}

fn needs_csv_formula_neutralization(s: &str) -> bool {
    if matches!(
        s.as_bytes().first(),
        Some(b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r')
    ) {
        return true;
    }
    let trimmed = s.trim_start();
    if matches!(
        trimmed.as_bytes().first(),
        Some(b'=' | b'+' | b'-' | b'@')
    ) {
        return true;
    }
    let leading_ws = &s[..s.len() - trimmed.len()];
    leading_ws.bytes().any(|b| matches!(b, b'\t' | b'\r'))
}

fn csv_escape(s: &str) -> String {
    if needs_csv_formula_neutralization(s) {
        let escaped = s.replace('"', "\"\"");
        format!("\"'{escaped}\"")
    } else if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// Inclusive `(min_ms, max_ms)` bounds matching the 5 TTFB latency histogram buckets:
/// `0` (`<100ms`), `1` (`100-200ms`), `2` (`200-400ms`), `3` (`400-800ms`), `4` (`800ms+`).
#[must_use]
pub fn ttfb_bucket_bounds(bucket_idx: usize) -> Option<(Option<u64>, Option<u64>)> {
    match bucket_idx {
        0 => Some((None, Some(99))),
        1 => Some((Some(100), Some(199))),
        2 => Some((Some(200), Some(399))),
        3 => Some((Some(400), Some(799))),
        4 => Some((Some(800), None)),
        _ => None,
    }
}

/// Human-readable label for a `(min_ttfb_ms, max_ttfb_ms)` response-time range filter.
#[must_use]
pub fn format_ttfb_range(min_ms: Option<u64>, max_ms: Option<u64>) -> Option<String> {
    match (min_ms, max_ms) {
        (None, Some(99)) => Some("<100ms".into()),
        (Some(100), Some(199)) => Some("100-200ms".into()),
        (Some(200), Some(399)) => Some("200-400ms".into()),
        (Some(400), Some(799)) => Some("400-800ms".into()),
        (Some(800), None) => Some("800ms+".into()),
        (Some(min), Some(max)) => Some(format!("{min}-{max}ms")),
        (Some(min), None) => Some(format!("{min}ms+")),
        (None, Some(max)) => Some(format!("<={max}ms")),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_page(url: &str, status: u16, title: Option<&str>, issues: Vec<PageIssue>) -> CrawledPage {
        CrawledPage {
            url: url.into(),
            final_url: url.into(),
            status_code: status,
            content_type: Some("text/html".into()),
            redirect_chain: Vec::new(),
            depth: 1,
            title: title.map(ToOwned::to_owned),
            meta_description: Some("Desc".into()),
            canonical_url: Some(url.into()),
            robots_meta: None,
            h1: title.map(ToOwned::to_owned),
            heading_count: 2,
            word_count: 420,
            internal_links_count: 1,
            external_links_count: 0,
            images_count: 1,
            images_missing_alt: 0,
            json_ld_types: vec!["Article".into()],
            links: vec![ExtractedLink {
                target_url: "https://example.test/target".into(),
                anchor_text: "Target".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            }],
            issues,
            response_time_ms: 85,
            raw_html_gzip: Some(vec![1, 2, 3]),
            raw_html_sha256: Some("abc123".into()),
            fetched_at_unix_ms: 1_700_000_000_000,
        }
    }

    #[test]
    fn stores_queries_inspects_diffs_and_exports_csv() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run1 = store.create_run("https://example.test/").expect("run1");
        let p1 = store
            .record_page(run1, &sample_page("https://example.test/", 200, Some("Home"), vec![]))
            .expect("p1");
        store
            .record_page(
                run1,
                &sample_page(
                    "https://example.test/broken",
                    404,
                    None,
                    vec![PageIssue {
                        code: "http_4xx".into(),
                        severity: IssueSeverity::Critical,
                        message: "404".into(),
                    }],
                ),
            )
            .expect("p2");
        store.finish_run(run1, "completed").expect("finish");

        let summary = store.run_summary(run1).expect("summary");
        assert_eq!(summary.total_pages, 2);
        assert_eq!(summary.status_2xx, 1);
        assert_eq!(summary.status_4xx, 1);
        assert_eq!(summary.critical_issues, 1);

        let only_4xx = store
            .query_pages(
                run1,
                &PageQuery {
                    filter: StatusFilter::ClientError4xx,
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("query");
        assert_eq!(only_4xx.total_matching, 1);
        assert_eq!(only_4xx.rows[0].status_code, 404);

        let inspected = store.inspect_page(p1).expect("inspect").expect("exists");
        assert!(inspected.has_raw_snapshot);
        assert_eq!(inspected.outlinks.len(), 1);

        let mut csv = Vec::new();
        let exported = store.export_csv(run1, &mut csv).expect("csv");
        assert_eq!(exported, 2);
        assert!(String::from_utf8(csv).unwrap().contains("https://example.test/broken"));

        let run2 = store.create_run("https://example.test/").expect("run2");
        store
            .record_page(run2, &sample_page("https://example.test/", 200, Some("Home Updated"), vec![]))
            .expect("r2p1");
        store
            .record_page(run2, &sample_page("https://example.test/new", 200, Some("New"), vec![]))
            .expect("r2p2");
        let diff = store.diff_runs(run1, run2).expect("diff");
        assert_eq!(diff.added_urls, vec!["https://example.test/new"]);
        assert_eq!(diff.removed_urls, vec!["https://example.test/broken"]);
        assert_eq!(diff.title_changes.len(), 1);
    }

    #[test]
    fn upserts_and_joins_url_overlays_on_query_and_inspect() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://example.test/").expect("run");

        let p1 = store
            .record_page(
                run_id,
                &sample_page("https://example.test/", 200, Some("Home"), vec![]),
            )
            .expect("p1");

        let mut redirected = sample_page("https://example.test/old", 200, Some("Target"), vec![]);
        redirected.final_url = "https://example.test/new".into();
        let p2 = store.record_page(run_id, &redirected).expect("p2");

        let p3 = store
            .record_page(
                run_id,
                &sample_page("https://example.test/plain", 200, Some("Plain"), vec![]),
            )
            .expect("p3");

        let inserted = store
            .upsert_overlays(
                run_id,
                &[
                    UrlOverlayRecord {
                        url: "https://example.test/".into(),
                        gsc_clicks_28d: Some(420),
                        gsc_impressions_28d: Some(12_000),
                        avg_position: Some(3.4),
                        cannibalizing_with: None,
                        suggested_section_links: 5,
                    },
                    UrlOverlayRecord {
                        url: "https://example.test/new".into(),
                        gsc_clicks_28d: Some(15),
                        gsc_impressions_28d: Some(900),
                        avg_position: Some(11.2),
                        cannibalizing_with: Some("https://example.test/".into()),
                        suggested_section_links: 2,
                    },
                ],
            )
            .expect("upsert");
        assert_eq!(inserted, 2);

        // Upsert update replaces existing metrics cleanly.
        store
            .upsert_overlays(
                run_id,
                &[UrlOverlayRecord {
                    url: "https://example.test/".into(),
                    gsc_clicks_28d: Some(500),
                    gsc_impressions_28d: Some(13_500),
                    avg_position: Some(2.9),
                    cannibalizing_with: None,
                    suggested_section_links: 7,
                }],
            )
            .expect("update");

        let slice = store
            .query_pages(
                run_id,
                &PageQuery {
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("query");
        assert_eq!(slice.rows.len(), 3);

        let home_row = slice.rows.iter().find(|r| r.id == p1).expect("home");
        let home_ov = home_row.overlay.as_ref().expect("home overlay");
        assert_eq!(home_ov.gsc_clicks_28d, Some(500));
        assert_eq!(home_ov.suggested_section_links, 7);

        let redir_row = slice.rows.iter().find(|r| r.id == p2).expect("redir");
        let redir_ov = redir_row.overlay.as_ref().expect("final_url fallback overlay");
        assert_eq!(redir_ov.gsc_clicks_28d, Some(15));
        assert_eq!(
            redir_ov.cannibalizing_with.as_deref(),
            Some("https://example.test/")
        );

        let plain_row = slice.rows.iter().find(|r| r.id == p3).expect("plain");
        assert!(plain_row.overlay.is_none());

        let detail = store.inspect_page(p1).expect("inspect").expect("exists");
        assert_eq!(detail.overlay.as_ref().and_then(|o| o.gsc_clicks_28d), Some(500));
        assert_eq!(detail.row.overlay, detail.overlay);
    }

    #[test]
    fn normalizes_bare_root_overlay_url_to_match_crawled_root_page() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://example.test/").expect("run");
        let p1 = store
            .record_page(
                run_id,
                &sample_page("https://example.test/", 200, Some("Home"), vec![]),
            )
            .expect("p1");

        // AnchorGenius UrlNormalizer omits the trailing slash for bare root URLs.
        store
            .upsert_overlays(
                run_id,
                &[UrlOverlayRecord {
                    url: "https://example.test".into(),
                    gsc_clicks_28d: Some(888),
                    gsc_impressions_28d: Some(12_000),
                    avg_position: Some(3.4),
                    cannibalizing_with: None,
                    suggested_section_links: 5,
                }],
            )
            .expect("upsert");

        let detail = store.inspect_page(p1).expect("inspect").expect("exists");
        let ov = detail.overlay.expect("root overlay joined");
        assert_eq!(ov.gsc_clicks_28d, Some(888));
        assert_eq!(ov.suggested_section_links, 5);
    }

    #[test]
    fn builds_sounding_report_compresses_causes_scopes_ledger_and_simulates_bridge() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://shop.test/").expect("run");

        let mut home = sample_page("https://shop.test/", 200, Some("Home"), vec![]);
        home.depth = 0;
        home.links = vec![ExtractedLink {
            target_url: "https://shop.test/products/shoe-1".into(),
            anchor_text: "Shop shoes".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        }];
        store.record_page(run_id, &home).expect("home");

        for i in 1..=4 {
            let mut prod = sample_page(
                &format!("https://shop.test/products/shoe-{i}"),
                200,
                None,
                vec![PageIssue {
                    code: "missing_title".into(),
                    severity: IssueSeverity::Critical,
                    message: "Page has no <title> element".into(),
                }],
            );
            prod.depth = 3;
            store.record_page(run_id, &prod).expect("prod");
        }
        for i in 1..=3 {
            let mut trap = sample_page(
                &format!("https://shop.test/shop?sort=price&page={i}"),
                200,
                Some("Catalog"),
                vec![],
            );
            trap.depth = 4;
            store.record_page(run_id, &trap).expect("trap");
        }

        let report = store.sounding_report(run_id, None).expect("sounding");
        assert_eq!(report.verdict.tone, VerdictTone::AtRisk);
        assert!(report.templates.iter().any(|t| t.id == "/products/*"));
        assert!(
            report
                .templates
                .iter()
                .any(|t| t.id == "/shop?*" && t.is_param_trap)
        );
        // 4 missing_title symptoms compressed into 1 root cause for /products/*
        let top = report.root_causes.first().expect("top cause");
        assert_eq!(top.template_id, "/products/*");
        assert_eq!(top.issue_code, "missing_title");
        assert_eq!(top.affected_urls, 4);
        assert_eq!(top.rank, 1);

        // Scoped PageQuery returns only the 4 /products/* missing_title rows.
        let scoped = store
            .query_pages(
                run_id,
                &PageQuery {
                    template_id: Some("/products/*".into()),
                    issue_code: Some("missing_title".into()),
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("scoped");
        assert_eq!(scoped.total_matching, 4);

        // What-If Link Bridge lifts /products/* from depth 3 -> depth 1 when linked from CORE (/).
        let sim = store
            .simulate_link_bridge(run_id, "CORE (/)", "/products/*")
            .expect("bridge");
        assert_eq!(sim.pages_lifted, 4);
        assert!((sim.old_avg_depth - 3.0).abs() < 0.01);
        assert!((sim.new_avg_depth - 1.0).abs() < 0.01);
    }

    fn issue(code: &str) -> PageIssue {
        PageIssue {
            code: code.into(),
            severity: IssueSeverity::Warning,
            message: code.into(),
        }
    }

    /// Store one run. Each section gets `pages` URLs, and `issues` names `(section, code)` pairs.
    fn store_section_run(
        store: &mut CrawlStore,
        sections: &[(&str, usize)],
        issues: &[(&str, &str)],
    ) -> i64 {
        let run_id = store.create_run("https://example.test/").expect("run");
        for (section, pages) in sections {
            for n in 0..*pages {
                let found = issues
                    .iter()
                    .filter(|(s, _)| s == section)
                    .map(|(_, code)| issue(code))
                    .collect();
                let url = format!("https://example.test/{section}/item-{n}");
                store
                    .record_page(run_id, &sample_page(&url, 200, Some("T"), found))
                    .expect("page");
            }
        }
        run_id
    }

    #[test]
    fn sounding_compares_regressions_by_raw_template_name() {
        const SECTIONS: &[(&str, usize)] = &[
            ("a", 9),
            ("b", 8),
            ("c", 7),
            ("d", 6),
            ("e", 5),
            ("f", 4),
            ("g", 3),
            ("h", 2),
        ];
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let old_issues = [("a", "missing_h1"), ("g", "slow_response")];
        let base = store_section_run(&mut store, SECTIONS, &old_issues);

        // One new small section renames `Other (2 paths)` to `Other (3 paths)`.
        let mut sections = SECTIONS.to_vec();
        sections.push(("i", 1));
        let mut issues = old_issues.to_vec();
        issues.push(("b", "missing_h1"));
        issues.push(("h", "missing_title"));
        let current = store_section_run(&mut store, &sections, &issues);

        let report = store
            .sounding_report(current, Some(base))
            .expect("report");
        let regression = |template: &str, code: &str| {
            report
                .root_causes
                .iter()
                .find(|c| c.template_id == template && c.issue_code == code)
                .unwrap_or_else(|| {
                    let ids: Vec<_> = report.root_causes.iter().map(|c| &c.id).collect();
                    panic!("no cause {template}::{code} in {ids:?}")
                })
                .is_regression
        };
        assert!(!regression("/a/*", "missing_h1"), "old issue");
        assert!(regression("/b/*", "missing_h1"), "new issue");
        assert!(
            !regression("Other (3 paths)", "slow_response"),
            "old issue in a renamed Other group"
        );
        assert!(
            regression("Other (3 paths)", "missing_title"),
            "new issue in the Other group"
        );

        // Without an older run nothing can be a regression. The same is true for a run that is
        // compared with itself.
        for compare in [None, Some(current)] {
            let report = store.sounding_report(current, compare).expect("report");
            assert!(report.root_causes.iter().all(|c| !c.is_regression));
        }
    }

    #[test]
    fn sounding_finds_a_known_issue_that_moves_into_the_other_group() {
        // `/z` has its own column in the old run and sits inside `Other` in the new run.
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let base = store_section_run(&mut store, &[("z", 2)], &[("z", "missing_h1")]);
        let sections = [
            ("a", 9),
            ("b", 8),
            ("c", 7),
            ("d", 6),
            ("e", 5),
            ("f", 4),
            ("y", 3),
            ("z", 2),
        ];
        let issues = [("z", "missing_h1"), ("y", "slow_response")];
        let current = store_section_run(&mut store, &sections, &issues);
        let report = store
            .sounding_report(current, Some(base))
            .expect("report");
        let flags: Vec<(&str, bool)> = report
            .root_causes
            .iter()
            .filter(|c| c.template_id == "Other (2 paths)")
            .map(|c| (c.issue_code.as_str(), c.is_regression))
            .collect();
        assert!(flags.contains(&("missing_h1", false)), "{flags:?}");
        assert!(flags.contains(&("slow_response", true)), "{flags:?}");
    }

    #[test]
    fn sounding_names_root_pages_the_same_way_in_both_runs() {
        // 12 root pages are `CORE (/)`, 13 are `/:slug`. One new page must not flag old issues.
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let mut add_run = |pages: usize| {
            let run_id = store.create_run("https://example.test/").expect("run");
            for n in 0..pages {
                let url = format!("https://example.test/page-{n}");
                let page = sample_page(&url, 200, Some("T"), vec![issue("missing_h1")]);
                store.record_page(run_id, &page).expect("page");
            }
            run_id
        };
        let base = add_run(12);
        let current = add_run(13);
        let report = store
            .sounding_report(current, Some(base))
            .expect("report");
        assert!(!report.root_causes.is_empty());
        assert!(report.root_causes.iter().all(|c| !c.is_regression));
    }

    #[test]
    fn stored_non_utf8_snapshot_is_decoded_with_its_content_type() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://example.test/").expect("run");
        let mut page = sample_page("https://example.test/geraete", 200, Some("T"), Vec::new());
        let html = b"<html><head><title>Ger\xe4te</title></head><body><main><h1>Gr\xf6\xdfe</h1>\
            <p>\x80 20</p></main></body></html>";
        let (gzip, sha) = crawl_engine::parser::compress_snapshot(html);
        page.raw_html_gzip = Some(gzip);
        page.raw_html_sha256 = Some(sha);
        page.content_type = Some("text/html; charset=windows-1252".into());
        let page_id = store.record_page(run_id, &page).expect("page");

        let content = store
            .page_content_analysis(page_id)
            .expect("content")
            .expect("page exists");
        assert!(content.has_source_html);
        assert!(
            content
                .sections
                .iter()
                .any(|s| s.heading_text.contains("Größe")),
            "{:?}",
            content.sections
        );
        let schema = store
            .page_structured_data(page_id)
            .expect("schema")
            .expect("page exists");
        assert!(schema.has_source_html);
    }

    #[test]
    fn run_start_url_and_page_urls_are_scoped_to_one_run() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let first = store_section_run(&mut store, &[("a", 2)], &[]);
        store_section_run(&mut store, &[("b", 1)], &[]);
        assert_eq!(
            store.run_start_url(first).expect("start").as_deref(),
            Some("https://example.test/")
        );
        assert_eq!(store.run_start_url(999).expect("start"), None);
        assert_eq!(
            store.list_page_urls(first).expect("urls"),
            [
                "https://example.test/a/item-0",
                "https://example.test/a/item-1"
            ]
        );
    }

    #[test]
    fn sounding_recovers_true_bfs_depths_and_folds_sitewide_info_notices() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://catalog.test/").expect("run");

        let alt_issue = || {
            vec![PageIssue {
                code: "images_missing_alt".into(),
                severity: IssueSeverity::Info,
                message: "2 image(s) missing alt text.".into(),
            }]
        };
        let lnk = |to: &str| ExtractedLink {
            target_url: format!("https://catalog.test{to}"),
            anchor_text: "Go".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        };

        // Simulate a sitemap-seeded crawl where every non-root page had stored depth = 1,
        // even though real internal links descend D0 -> D1 -> D2 -> D3 and 1 page is unlinked.
        let mut home = sample_page("https://catalog.test/", 200, Some("Home"), alt_issue());
        home.depth = 0;
        home.images_missing_alt = 2;
        home.links = vec![lnk("/hub/alpha"), lnk("/compare/a-vs-b"), lnk("/docs/intro")];
        store.record_page(run_id, &home).expect("home");

        let mut hub = sample_page("https://catalog.test/hub/alpha", 200, Some("Hub"), alt_issue());
        hub.depth = 1;
        hub.images_missing_alt = 2;
        hub.links = vec![lnk("/item/one"), lnk("/item/two")];
        store.record_page(run_id, &hub).expect("hub");

        let mut cmp = sample_page(
            "https://catalog.test/compare/a-vs-b",
            200,
            Some("Compare"),
            alt_issue(),
        );
        cmp.depth = 1;
        cmp.images_missing_alt = 2;
        cmp.links = vec![lnk("/item/one")];
        store.record_page(run_id, &cmp).expect("cmp");

        let mut doc = sample_page("https://catalog.test/docs/intro", 200, Some("Docs"), alt_issue());
        doc.depth = 1;
        doc.images_missing_alt = 2;
        doc.links = vec![lnk("/item/two")];
        store.record_page(run_id, &doc).expect("doc");

        let mut item1 = sample_page("https://catalog.test/item/one", 200, Some("One"), alt_issue());
        item1.depth = 1; // flattened by sitemap!
        item1.images_missing_alt = 2;
        item1.links = vec![lnk("/item/deep")];
        store.record_page(run_id, &item1).expect("item1");

        let mut item2 = sample_page("https://catalog.test/item/two", 200, Some("Two"), alt_issue());
        item2.depth = 1;
        item2.images_missing_alt = 2;
        item2.links = vec![lnk("/hub/alpha")];
        store.record_page(run_id, &item2).expect("item2");

        let mut deep = sample_page("https://catalog.test/item/deep", 200, Some("Deep"), alt_issue());
        deep.depth = 1; // flattened by sitemap, really D3!
        deep.images_missing_alt = 2;
        deep.links = vec![lnk("/")];
        store.record_page(run_id, &deep).expect("deep");

        // Unlinked sitemap-only page (no internal links point to it)
        let mut orphan = sample_page(
            "https://catalog.test/item/sitemap-only",
            200,
            Some("Orphan"),
            alt_issue(),
        );
        orphan.depth = 1;
        orphan.images_missing_alt = 2;
        store.record_page(run_id, &orphan).expect("orphan");

        let report = store.sounding_report(run_id, None).expect("sounding");
        // All 8 pages across 5 templates had images_missing_alt -> folded into 1 Sitewide cause!
        assert_eq!(report.root_causes.len(), 1);
        assert_eq!(report.root_causes[0].template_id, "Sitewide");
        assert_eq!(report.root_causes[0].issue_code, "images_missing_alt");
        assert_eq!(report.root_causes[0].affected_urls, 8);
        assert_eq!(report.verdict.tone, VerdictTone::Healthy);
        assert!(report.verdict.headline.contains("Healthy across 8 pages"));
        assert!((report.site_contract.alt_text_ok_pct - 0.0).abs() < 0.01);

        // True BFS depth recovered: /item/* has 2 at D2, 1 at D3, and 1 unlinked on SHELF (bucket 5)!
        let item_tpl = report
            .templates
            .iter()
            .find(|t| t.id == "/item/*")
            .expect("/item/* template");
        assert_eq!(item_tpl.depth_cells[2].total, 2);
        assert_eq!(item_tpl.depth_cells[3].total, 1);
        assert_eq!(item_tpl.depth_cells[5].unlinked_count, 1);
        assert_eq!(report.unlinked_total, 1);
        assert!(!report.depth_flows.is_empty(), "BFS flow edges populated for Sankey");
        assert!(report.latency_histogram.p50_ms > 0);
        assert_eq!(
            report.word_breakdown.thin_under_300
                + report.word_breakdown.standard_300_1000
                + report.word_breakdown.long_over_1000,
            8
        );

        // Sitewide scoped PageQuery returns all 8 affected pages.
        let scoped = store
            .query_pages(
                run_id,
                &PageQuery {
                    template_id: Some("Sitewide".into()),
                    issue_code: Some("images_missing_alt".into()),
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("sitewide scoped");
        assert_eq!(scoped.total_matching, 8);
    }

    #[test]
    fn resolves_three_tier_outlink_statuses_link_probes_and_inlink_statuses() {
        let mut store = CrawlStore::open_in_memory().expect("mem");

        // Run #1 crawls /moved (301 -> 200), /old-only (200), and /broken (404).
        let run1 = store.create_run("https://example.test/").expect("run1");

        let mut moved = sample_page("https://example.test/moved", 200, Some("Destination"), vec![]);
        moved.final_url = "https://example.test/destination".into();
        moved.redirect_chain = vec![RedirectHop {
            url: "https://example.test/moved".into(),
            status_code: 301,
        }];
        moved.links = vec![ExtractedLink {
            target_url: "https://example.test/".into(),
            anchor_text: "Back home".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        }];

        let mut home1 = sample_page("https://example.test/", 200, Some("Home"), vec![]);
        home1.depth = 0;
        home1.links = vec![
            ExtractedLink {
                target_url: "https://example.test/moved".into(),
                anchor_text: "Moved page".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://example.test/broken".into(),
                anchor_text: "Broken page".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://external.test/legacy".into(),
                anchor_text: "External redirect".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://external.test/missing".into(),
                anchor_text: "External 404".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://example.test/uncrawled-internal".into(),
                anchor_text: "Uncrawled internal".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
        ];

        let mut broken = sample_page("https://example.test/broken", 404, None, vec![]);
        broken.links.clear();
        let mut old_only =
            sample_page("https://example.test/old-only", 200, Some("Old Only"), vec![]);
        old_only.links.clear();

        let home1_id = store.record_page(run1, &home1).expect("home1");
        store.record_page(run1, &moved).expect("moved");
        store.record_page(run1, &broken).expect("broken");
        store.record_page(run1, &old_only).expect("old-only");
        store.finish_run(run1, "completed").expect("finish1");

        // Unprobed outlinks prioritize internal uncrawled links before external links.
        let unprobed = store.list_unprobed_outlinks(run1, 10).expect("unprobed");
        assert_eq!(
            unprobed,
            vec![
                "https://example.test/uncrawled-internal".to_owned(),
                "https://external.test/legacy".to_owned(),
                "https://external.test/missing".to_owned(),
            ]
        );

        // Persist HEAD probes for external targets.
        let upserted = store
            .upsert_link_probes(
                run1,
                &[
                    LinkProbeResult {
                        url: "https://external.test/legacy".into(),
                        status_code: 200,
                        initial_status_code: Some(301),
                        redirect_hops: 1,
                        final_url: Some("https://external.test/new-home".into()),
                        error_message: None,
                        checked_at_unix_ms: 1_765_000_000_000,
                    },
                    LinkProbeResult {
                        url: "https://external.test/missing".into(),
                        status_code: 404,
                        initial_status_code: None,
                        redirect_hops: 0,
                        final_url: None,
                        error_message: None,
                        checked_at_unix_ms: 1_765_000_000_000,
                    },
                ],
            )
            .expect("upsert probes");
        assert_eq!(upserted, 2);

        // Once probed, external URLs drop out of list_unprobed_outlinks.
        let remaining = store.list_unprobed_outlinks(run1, 10).expect("remaining");
        assert_eq!(remaining, vec!["https://example.test/uncrawled-internal".to_owned()]);

        let detail1 = store
            .inspect_page(home1_id)
            .expect("inspect1")
            .expect("exists1");

        // Tier 1: crawled 301 -> 200 redirect page resolves initial_status_code and short_label.
        let moved_st = detail1
            .status_for_url("https://example.test/moved")
            .expect("moved status");
        assert_eq!(moved_st.source, Some(LinkStatusSource::CrawledRun));
        assert_eq!(moved_st.initial_status_code, Some(301));
        assert_eq!(moved_st.status_code, Some(200));
        assert_eq!(moved_st.redirect_hops, 1);
        assert_eq!(
            moved_st.final_url.as_deref(),
            Some("https://example.test/destination")
        );
        assert!(moved_st.is_known());
        assert!(moved_st.is_redirect());
        assert!(!moved_st.is_broken());
        assert_eq!(moved_st.short_label(), "301 -> 200");

        // Trailing-slash alternate lookup matches the same entry.
        assert_eq!(
            detail1.status_for_url("https://example.test/moved/"),
            Some(moved_st)
        );

        // Tier 1: crawled 404 page.
        let broken_st = detail1
            .status_for_url("https://example.test/broken")
            .expect("broken status");
        assert_eq!(broken_st.source, Some(LinkStatusSource::CrawledRun));
        assert_eq!(broken_st.status_code, Some(404));
        assert!(broken_st.is_broken());
        assert_eq!(broken_st.short_label(), "404");

        // Tier 2: persisted external HEAD probes.
        let ext_redir = detail1
            .status_for_url("https://external.test/legacy")
            .expect("ext redir");
        assert_eq!(ext_redir.source, Some(LinkStatusSource::HeadProbe));
        assert_eq!(ext_redir.initial_status_code, Some(301));
        assert_eq!(ext_redir.status_code, Some(200));
        assert_eq!(ext_redir.short_label(), "301 -> 200");

        let ext_404 = detail1
            .status_for_url("https://external.test/missing")
            .expect("ext 404");
        assert_eq!(ext_404.source, Some(LinkStatusSource::HeadProbe));
        assert_eq!(ext_404.status_code, Some(404));
        assert!(ext_404.is_broken());
        assert_eq!(ext_404.short_label(), "404");

        // Unprobed, uncrawled URL stays absent from outlink_statuses.
        assert!(
            detail1
                .status_for_url("https://example.test/uncrawled-internal")
                .is_none()
        );
        assert_eq!(LinkStatusInfo::default().short_label(), "Unchecked");

        // Inlinks carry source page status (CrawledRun), including redirect info from /moved.
        assert_eq!(detail1.inlinks.len(), 1);
        assert_eq!(detail1.inlinks[0].status.source, Some(LinkStatusSource::CrawledRun));
        assert_eq!(detail1.inlinks[0].status.initial_status_code, Some(301));
        assert_eq!(detail1.inlinks[0].status.status_code, Some(200));
        assert_eq!(detail1.inlinks[0].status.short_label(), "301 -> 200");

        // Run #2 only crawls / linking to /old-only and https://external.test/legacy (neither crawled/probed in Run #2).
        let run2 = store.create_run("https://example.test/").expect("run2");
        let mut home2 = sample_page("https://example.test/", 200, Some("Home v2"), vec![]);
        home2.depth = 0;
        home2.links = vec![
            ExtractedLink {
                target_url: "https://example.test/old-only".into(),
                anchor_text: "From Run 1".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://external.test/legacy".into(),
                anchor_text: "Probed in Run 1".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
        ];
        let home2_id = store.record_page(run2, &home2).expect("home2");
        store.finish_run(run2, "completed").expect("finish2");

        // Tier 3: PreviousRun fallback resolves both Run #1 crawled page and Run #1 HEAD probe.
        let detail2 = store
            .inspect_page(home2_id)
            .expect("inspect2")
            .expect("exists2");
        let old_only_st = detail2
            .status_for_url("https://example.test/old-only")
            .expect("old-only prev run");
        assert_eq!(old_only_st.source, Some(LinkStatusSource::PreviousRun));
        assert_eq!(old_only_st.status_code, Some(200));
        assert_eq!(old_only_st.short_label(), "200");

        let prev_probe_st = detail2
            .status_for_url("https://external.test/legacy")
            .expect("external prev run");
        assert_eq!(prev_probe_st.source, Some(LinkStatusSource::PreviousRun));
        assert_eq!(prev_probe_st.initial_status_code, Some(301));
        assert_eq!(prev_probe_st.status_code, Some(200));
        assert_eq!(prev_probe_st.short_label(), "301 -> 200");

        // Error probe helper checks.
        let err_info = LinkStatusInfo {
            status_code: Some(0),
            initial_status_code: None,
            redirect_hops: 0,
            final_url: None,
            error_message: Some("Connection refused".into()),
            source: Some(LinkStatusSource::HeadProbe),
        };
        assert!(err_info.is_known());
        assert!(err_info.is_broken());
        assert_eq!(err_info.short_label(), "ERR");
    }

    #[test]
    fn list_pages_for_depth_bucket_matches_sounding_report_buckets_and_templates() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://arch.test/").expect("run");

        let lnk = |to: &str| ExtractedLink {
            target_url: format!("https://arch.test{to}"),
            anchor_text: "Link".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        };

        // Build a graph with D0, D1, D2, D3, D4 (D4+), broken 404 (SHELF), and unlinked 200 (SHELF).
        // Stored depths are intentionally flattened to 1 to verify true BFS recovery matches sounding_report.
        let mut home = sample_page("https://arch.test/", 200, Some("Home"), vec![]);
        home.depth = 0;
        home.response_time_ms = 50;
        home.links = vec![lnk("/guides/a"), lnk("/guides/b"), lnk("/products/p1")];
        store.record_page(run_id, &home).expect("home");

        let mut g_a = sample_page("https://arch.test/guides/a", 200, Some("Guide A"), vec![]);
        g_a.depth = 1;
        g_a.response_time_ms = 120;
        g_a.links = vec![lnk("/products/p2"), lnk("/guides/b")];
        store.record_page(run_id, &g_a).expect("g_a");

        let mut g_b = sample_page(
            "https://arch.test/guides/b",
            200,
            Some("Guide B"),
            vec![PageIssue {
                code: "missing_meta_description".into(),
                severity: IssueSeverity::Warning,
                message: "Missing meta".into(),
            }],
        );
        g_b.depth = 1;
        g_b.response_time_ms = 240;
        g_b.links = vec![lnk("/products/p2"), lnk("/products/broken")];
        store.record_page(run_id, &g_b).expect("g_b");

        let mut p1 = sample_page("https://arch.test/products/p1", 200, Some("P1"), vec![]);
        p1.depth = 1;
        p1.response_time_ms = 310;
        p1.links = vec![lnk("/")];
        store.record_page(run_id, &p1).expect("p1");

        // D2 via /guides/a -> /products/p2
        let mut p2 = sample_page("https://arch.test/products/p2", 200, Some("P2"), vec![]);
        p2.depth = 1;
        p2.response_time_ms = 190;
        p2.links = vec![lnk("/products/p3")];
        store.record_page(run_id, &p2).expect("p2");

        // D3 via /products/p2 -> /products/p3
        let mut p3 = sample_page("https://arch.test/products/p3", 200, Some("P3"), vec![]);
        p3.depth = 1;
        p3.response_time_ms = 210;
        p3.links = vec![lnk("/products/p4")];
        store.record_page(run_id, &p3).expect("p3");

        // D4 via /products/p3 -> /products/p4
        let mut p4 = sample_page("https://arch.test/products/p4", 200, Some("P4"), vec![]);
        p4.depth = 1;
        p4.response_time_ms = 410;
        p4.links = vec![lnk("/")];
        store.record_page(run_id, &p4).expect("p4");

        // Broken 404 linked at D2 -> lands on SHELF (bucket 5) in sounding_report
        let mut broken = sample_page(
            "https://arch.test/products/broken",
            404,
            None,
            vec![PageIssue {
                code: "http_4xx".into(),
                severity: IssueSeverity::Critical,
                message: "404".into(),
            }],
        );
        broken.depth = 1;
        broken.response_time_ms = 90;
        broken.links.clear();
        store.record_page(run_id, &broken).expect("broken");

        // Unlinked sitemap-only page -> lands on SHELF (bucket 5)
        let mut orphan = sample_page(
            "https://arch.test/products/sitemap-orphan",
            200,
            Some("Orphan"),
            vec![],
        );
        orphan.depth = 1;
        orphan.response_time_ms = 160;
        orphan.links.clear();
        store.record_page(run_id, &orphan).expect("orphan");

        let report = store.sounding_report(run_id, None).expect("report");

        // Every depth bucket 0..=5 must match build_sounding_report totals 100% identically!
        for bucket in 0..6 {
            let expected_total: usize = report
                .templates
                .iter()
                .map(|t| t.depth_cells[bucket].total)
                .sum();
            let got = store
                .list_pages_for_depth_bucket(run_id, Some(bucket), None, 100)
                .expect("bucket query");
            assert_eq!(
                got.len(),
                expected_total,
                "sitewide mismatch for depth bucket {bucket}"
            );

            for tpl in &report.templates {
                let got_tpl = store
                    .list_pages_for_depth_bucket(run_id, Some(bucket), Some(&tpl.id), 100)
                    .expect("tpl bucket query");
                assert_eq!(
                    got_tpl.len(),
                    tpl.depth_cells[bucket].total,
                    "template {} mismatch for depth bucket {bucket}",
                    tpl.id
                );
                assert!(got_tpl.iter().all(|p| p.role_tag == tpl.id));
            }
        }

        // Verify exact bucket memberships.
        let d0 = store
            .list_pages_for_depth_bucket(run_id, Some(0), None, 50)
            .expect("d0");
        assert_eq!(d0.len(), 1);
        assert_eq!(d0[0].url, "https://arch.test/");
        assert_eq!(d0[0].role_tag, "CORE (/)");

        // D1 has /guides/b (1 issue, 240ms), /products/p1 (0 issues, 310ms), /guides/a (0 issues, 120ms).
        // Sort order must be: issues_count DESC, response_time_ms DESC, url ASC.
        let d1 = store
            .list_pages_for_depth_bucket(run_id, Some(1), None, 50)
            .expect("d1");
        assert_eq!(
            d1.iter().map(|p| p.url.as_str()).collect::<Vec<_>>(),
            vec![
                "https://arch.test/guides/b",
                "https://arch.test/products/p1",
                "https://arch.test/guides/a",
            ]
        );

        let d2 = store
            .list_pages_for_depth_bucket(run_id, Some(2), None, 50)
            .expect("d2");
        assert_eq!(d2.len(), 1);
        assert_eq!(d2[0].url, "https://arch.test/products/p2");
        assert_eq!(d2[0].depth, 2);

        let shelf = store
            .list_pages_for_depth_bucket(run_id, Some(5), None, 50)
            .expect("shelf");
        assert_eq!(shelf.len(), 2);
        // Broken (1 issue) sorts before unlinked orphan (0 issues).
        assert_eq!(shelf[0].url, "https://arch.test/products/broken");
        assert_eq!(shelf[1].url, "https://arch.test/products/sitemap-orphan");
        assert_eq!(shelf[1].role_tag, "/products/*");

        // Depth None returns all 9 pages across all buckets, respecting limit.
        let all = store
            .list_pages_for_depth_bucket(run_id, None, None, 100)
            .expect("all");
        assert_eq!(all.len(), 9);
        let limited = store
            .list_pages_for_depth_bucket(run_id, None, None, 2)
            .expect("limited");
        assert_eq!(limited.len(), 2);
    }

    #[test]
    fn list_corridor_links_resolves_statuses_and_prioritizes_broken_redirected_editorial() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://corridor.test/").expect("run");

        let mut guide = sample_page("https://corridor.test/guides/main", 200, Some("Guide"), vec![]);
        guide.depth = 1;
        guide.links = vec![
            ExtractedLink {
                target_url: "https://corridor.test/products/ok".into(),
                anchor_text: "Footer ok".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: true,
            },
            ExtractedLink {
                target_url: "https://corridor.test/products/ok".into(),
                anchor_text: "Editorial ok".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://corridor.test/products/moved".into(),
                anchor_text: "Nav redirect".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: true,
            },
            ExtractedLink {
                target_url: "https://corridor.test/products/moved".into(),
                anchor_text: "Editorial redirect".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://corridor.test/products/missing".into(),
                anchor_text: "Footer 404".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: true,
            },
            ExtractedLink {
                target_url: "https://corridor.test/products/missing".into(),
                anchor_text: "Editorial 404".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://corridor.test/products/probed-uncrawled".into(),
                anchor_text: "Probed editorial 404".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            // Non-matching template and external link must be excluded.
            ExtractedLink {
                target_url: "https://corridor.test/blog/other".into(),
                anchor_text: "Blog post".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://external.test/products/ext".into(),
                anchor_text: "External".into(),
                rel: "noopener".into(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
        ];
        let guide_id = store.record_page(run_id, &guide).expect("guide");

        let mut ok_prod = sample_page("https://corridor.test/products/ok", 200, Some("OK"), vec![]);
        ok_prod.links.clear();
        let ok_id = store.record_page(run_id, &ok_prod).expect("ok");

        let mut moved_prod =
            sample_page("https://corridor.test/products/moved", 200, Some("Moved"), vec![]);
        moved_prod.final_url = "https://corridor.test/products/ok".into();
        moved_prod.redirect_chain = vec![RedirectHop {
            url: "https://corridor.test/products/moved".into(),
            status_code: 301,
        }];
        moved_prod.links.clear();
        let moved_id = store.record_page(run_id, &moved_prod).expect("moved");

        let mut missing_prod =
            sample_page("https://corridor.test/products/missing", 404, None, vec![]);
        missing_prod.links.clear();
        let missing_id = store.record_page(run_id, &missing_prod).expect("missing");

        store
            .upsert_link_probes(
                run_id,
                &[LinkProbeResult {
                    url: "https://corridor.test/products/probed-uncrawled".into(),
                    status_code: 404,
                    initial_status_code: None,
                    redirect_hops: 0,
                    final_url: None,
                    error_message: None,
                    checked_at_unix_ms: 1_765_000_000_000,
                }],
            )
            .expect("probes");

        let links = store
            .list_corridor_links(run_id, "/guides/*", "/products/*", 50)
            .expect("corridor links");
        assert_eq!(links.len(), 7);
        assert!(links.iter().all(|l| l.source_page_id == guide_id));

        // Broken editorial (crawled + probed) come first, then broken boilerplate,
        // then redirected editorial, redirected boilerplate, healthy editorial, healthy boilerplate.
        assert_eq!(links[0].anchor_text, "Editorial 404");
        assert_eq!(links[0].target_page_id, Some(missing_id));
        assert!(links[0].target_status.is_broken());
        assert_eq!(links[0].target_status.source, Some(LinkStatusSource::CrawledRun));

        assert_eq!(links[1].anchor_text, "Probed editorial 404");
        assert_eq!(links[1].target_page_id, None);
        assert!(links[1].target_status.is_broken());
        assert_eq!(links[1].target_status.source, Some(LinkStatusSource::HeadProbe));
        assert_eq!(links[1].target_status.status_code, Some(404));

        assert_eq!(links[2].anchor_text, "Footer 404");
        assert!(links[2].in_boilerplate_landmark);
        assert!(links[2].target_status.is_broken());

        assert_eq!(links[3].anchor_text, "Editorial redirect");
        assert_eq!(links[3].target_page_id, Some(moved_id));
        assert!(!links[3].in_boilerplate_landmark);
        assert!(links[3].target_status.is_redirect());
        assert_eq!(links[3].target_status.short_label(), "301 -> 200");

        assert_eq!(links[4].anchor_text, "Nav redirect");
        assert!(links[4].in_boilerplate_landmark);
        assert!(links[4].target_status.is_redirect());

        assert_eq!(links[5].anchor_text, "Editorial ok");
        assert_eq!(links[5].target_page_id, Some(ok_id));
        assert!(!links[5].in_boilerplate_landmark);
        assert_eq!(links[5].target_status.status_code, Some(200));

        assert_eq!(links[6].anchor_text, "Footer ok");
        assert!(links[6].in_boilerplate_landmark);

        // Respects limit.
        let top2 = store
            .list_corridor_links(run_id, "/guides/*", "/products/*", 2)
            .expect("top2");
        assert_eq!(top2.len(), 2);
        assert_eq!(top2[0].anchor_text, "Editorial 404");
    }

    #[test]
    fn page_query_filters_outliers_signals_and_preserves_json_compat() {
        // Legacy JSON without the 4 new optional fields deserializes cleanly.
        let legacy_json = r#"{
            "search": "",
            "filter": "all",
            "sort": "id",
            "descending": false,
            "offset": 0,
            "limit": 25
        }"#;
        let decoded: PageQuery = serde_json::from_str(legacy_json).expect("legacy json");
        assert_eq!(decoded.min_ttfb_ms, None);
        assert_eq!(decoded.max_word_count, None);
        assert!(!decoded.only_missing_alt);
        assert!(!decoded.only_redirects);

        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://signals.test/").expect("run");

        let mut fast_long = sample_page("https://signals.test/articles/deep", 200, Some("Deep"), vec![]);
        fast_long.response_time_ms = 140;
        fast_long.word_count = 1400;
        fast_long.images_missing_alt = 0;

        let mut slow_thin_alt = sample_page(
            "https://signals.test/articles/slow-thin",
            200,
            Some("Slow Thin"),
            vec![PageIssue {
                code: "images_missing_alt".into(),
                severity: IssueSeverity::Info,
                message: "2 images missing alt".into(),
            }],
        );
        slow_thin_alt.response_time_ms = 920;
        slow_thin_alt.word_count = 180;
        slow_thin_alt.images_missing_alt = 2;

        let mut alt_col_only =
            sample_page("https://signals.test/products/no-alt", 200, Some("No Alt"), vec![]);
        alt_col_only.response_time_ms = 420;
        alt_col_only.word_count = 600;
        alt_col_only.images_missing_alt = 1;

        let mut redirected =
            sample_page("https://signals.test/promo/old", 200, Some("Promo"), vec![]);
        redirected.final_url = "https://signals.test/promo/new".into();
        redirected.redirect_chain = vec![RedirectHop {
            url: "https://signals.test/promo/old".into(),
            status_code: 301,
        }];
        redirected.response_time_ms = 850;
        redirected.word_count = 290;

        store.record_page(run_id, &fast_long).expect("p1");
        store.record_page(run_id, &slow_thin_alt).expect("p2");
        store.record_page(run_id, &alt_col_only).expect("p3");
        store.record_page(run_id, &redirected).expect("p4");

        // min_ttfb_ms >= 800 matches slow_thin_alt (920ms) and redirected (850ms).
        let slow = store
            .query_pages(
                run_id,
                &PageQuery {
                    min_ttfb_ms: Some(800),
                    sort: SortColumn::ResponseTime,
                    descending: true,
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("slow");
        assert_eq!(slow.total_matching, 2);
        assert_eq!(slow.rows[0].url, "https://signals.test/articles/slow-thin");
        assert_eq!(slow.rows[1].url, "https://signals.test/promo/old");

        // max_word_count <= 300 matches slow_thin_alt (180) and redirected (290).
        let thin = store
            .query_pages(
                run_id,
                &PageQuery {
                    max_word_count: Some(300),
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("thin");
        assert_eq!(thin.total_matching, 2);

        // only_missing_alt matches both slow_thin_alt and alt_col_only.
        let missing_alt = store
            .query_pages(
                run_id,
                &PageQuery {
                    only_missing_alt: true,
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("missing alt");
        assert_eq!(missing_alt.total_matching, 2);

        // only_redirects matches redirected.
        let redirs = store
            .query_pages(
                run_id,
                &PageQuery {
                    only_redirects: true,
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("redirects");
        assert_eq!(redirs.total_matching, 1);
        assert_eq!(redirs.rows[0].url, "https://signals.test/promo/old");

        // Composable with template_id filter.
        let scoped_slow = store
            .query_pages(
                run_id,
                &PageQuery {
                    template_id: Some("/articles/*".into()),
                    min_ttfb_ms: Some(800),
                    max_word_count: Some(300),
                    only_missing_alt: true,
                    limit: 50,
                    ..Default::default()
                },
            )
            .expect("scoped slow");
        assert_eq!(scoped_slow.total_matching, 1);
        assert_eq!(
            scoped_slow.rows[0].url,
            "https://signals.test/articles/slow-thin"
        );

        // list_all_pages_for_export returns full page set up to limit (and empty for limit 0).
        assert!(
            store
                .list_all_pages_for_export(run_id, 0)
                .expect("zero export")
                .is_empty()
        );
        let exported = store
            .list_all_pages_for_export(run_id, 10_000)
            .expect("export all");
        assert_eq!(exported.len(), 4);
    }

    #[test]
    fn export_csv_neutralizes_formula_injection_and_preserves_numeric_columns() {
        assert_eq!(csv_escape("=SUM(A1:A2)"), "\"'=SUM(A1:A2)\"");
        assert_eq!(csv_escape("+cmd|' /C calc'!A0"), "\"'+cmd|' /C calc'!A0\"");
        assert_eq!(csv_escape("-2+3"), "\"'-2+3\"");
        assert_eq!(csv_escape("@SUM(1+1)"), "\"'@SUM(1+1)\"");
        assert_eq!(csv_escape("\t=1+1"), "\"'\t=1+1\"");
        assert_eq!(csv_escape("\r=1+1"), "\"'\r=1+1\"");
        assert_eq!(csv_escape("  =HYPERLINK(\"https://evil.test\",\"go\")"), "\"'  =HYPERLINK(\"\"https://evil.test\"\",\"\"go\"\")\"");
        assert_eq!(csv_escape("   +1+1"), "\"'   +1+1\"");
        assert_eq!(csv_escape("  \tplain"), "\"'  \tplain\"");
        assert_eq!(csv_escape("Plain Title"), "Plain Title");
        assert_eq!(csv_escape("Title, with \"quotes\""), "\"Title, with \"\"quotes\"\"\"");

        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://formula.test/").expect("run");

        let mut p1 = sample_page(
            "https://formula.test/eq",
            200,
            Some("=HYPERLINK(\"https://evil.test\",\"Click\")"),
            vec![],
        );
        p1.h1 = Some("  +cmd|' /C calc'!A0".into());
        p1.word_count = 512;
        p1.response_time_ms = 95;
        store.record_page(run_id, &p1).expect("p1");

        let mut p2 = sample_page("https://formula.test/minus", 404, Some("-2+3"), vec![]);
        p2.h1 = Some("@SUM(1+1)".into());
        store.record_page(run_id, &p2).expect("p2");

        let mut p3 = sample_page("https://formula.test/ws", 200, Some("\tTabTitle"), vec![]);
        p3.h1 = Some("\rCrHeading".into());
        store.record_page(run_id, &p3).expect("p3");

        let mut buf = Vec::new();
        let count = store.export_csv(run_id, &mut buf).expect("export csv");
        assert_eq!(count, 3);
        let csv = String::from_utf8(buf).expect("utf8");
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "url,final_url,status_code,depth,title,h1,word_count,internal_links,external_links,redirect_hops,issues,response_ms"
        );
        assert!(
            lines[1].contains("\"'=HYPERLINK(\"\"https://evil.test\"\",\"\"Click\"\")\""),
            "expected neutralized =HYPERLINK in line: {}",
            lines[1]
        );
        assert!(
            lines[1].contains("\"'  +cmd|' /C calc'!A0\""),
            "expected neutralized leading-space +cmd in line: {}",
            lines[1]
        );
        // Numeric columns must not be quoted or apostrophe-prefixed.
        assert!(lines[1].contains(",200,1,"), "unexpected status/depth: {}", lines[1]);
        assert!(lines[1].ends_with(",512,1,0,0,0,95"), "unexpected numeric tail: {}", lines[1]);
        assert!(lines[2].contains("\"'-2+3\",\"'@SUM(1+1)\""), "line2: {}", lines[2]);
        assert!(csv.contains("\"'\tTabTitle\""), "expected neutralized tab title");
        assert!(csv.contains("\"'\rCrHeading\""), "expected neutralized cr h1");
    }

    #[test]
    fn list_pages_by_depth_buckets_matches_single_bucket_queries_across_all_tiers() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://buckets.test/").expect("run");

        let lnk = |to: &str| ExtractedLink {
            target_url: format!("https://buckets.test{to}"),
            anchor_text: "Link".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        };

        let mut home = sample_page("https://buckets.test/", 200, Some("Home"), vec![]);
        home.depth = 0;
        home.response_time_ms = 40;
        home.links = vec![lnk("/guides/a"), lnk("/guides/b"), lnk("/products/p1")];
        store.record_page(run_id, &home).expect("home");

        let mut g_a = sample_page("https://buckets.test/guides/a", 200, Some("A"), vec![]);
        g_a.depth = 1;
        g_a.response_time_ms = 110;
        g_a.links = vec![lnk("/products/p2")];
        store.record_page(run_id, &g_a).expect("g_a");

        let mut g_b = sample_page(
            "https://buckets.test/guides/b",
            200,
            Some("B"),
            vec![PageIssue {
                code: "missing_meta_description".into(),
                severity: IssueSeverity::Warning,
                message: "Missing meta".into(),
            }],
        );
        g_b.depth = 1;
        g_b.response_time_ms = 230;
        g_b.links = vec![lnk("/products/broken")];
        store.record_page(run_id, &g_b).expect("g_b");

        let mut p1 = sample_page("https://buckets.test/products/p1", 200, Some("P1"), vec![]);
        p1.depth = 1;
        p1.response_time_ms = 320;
        p1.links = vec![lnk("/")];
        store.record_page(run_id, &p1).expect("p1");

        let mut p2 = sample_page("https://buckets.test/products/p2", 200, Some("P2"), vec![]);
        p2.depth = 1;
        p2.response_time_ms = 180;
        p2.links = vec![lnk("/products/p3")];
        store.record_page(run_id, &p2).expect("p2");

        let mut p3 = sample_page("https://buckets.test/products/p3", 200, Some("P3"), vec![]);
        p3.depth = 1;
        p3.response_time_ms = 210;
        p3.links = vec![lnk("/products/p4")];
        store.record_page(run_id, &p3).expect("p3");

        let mut p4 = sample_page("https://buckets.test/products/p4", 200, Some("P4"), vec![]);
        p4.depth = 1;
        p4.response_time_ms = 450;
        p4.links = vec![lnk("/")];
        store.record_page(run_id, &p4).expect("p4");

        let mut broken = sample_page(
            "https://buckets.test/products/broken",
            404,
            None,
            vec![PageIssue {
                code: "http_4xx".into(),
                severity: IssueSeverity::Critical,
                message: "404".into(),
            }],
        );
        broken.depth = 1;
        broken.links.clear();
        store.record_page(run_id, &broken).expect("broken");

        let mut orphan = sample_page(
            "https://buckets.test/products/orphan",
            200,
            Some("Orphan"),
            vec![],
        );
        orphan.depth = 1;
        orphan.links.clear();
        store.record_page(run_id, &orphan).expect("orphan");

        // Zero limit returns 6 empty buckets.
        let empty = store
            .list_pages_by_depth_buckets(run_id, None, 0)
            .expect("zero limit");
        assert!(empty.iter().all(Vec::is_empty));

        // Sitewide + per-template + tight per_bucket_limit must match individual calls identically.
        for tpl in [None, Some("Sitewide"), Some("/products/*"), Some("/guides/*"), Some("CORE (/)")] {
            for limit in [1usize, 2, 100] {
                let all_buckets = store
                    .list_pages_by_depth_buckets(run_id, tpl, limit)
                    .expect("single-pass buckets");
                for (bucket, actual) in all_buckets.iter().enumerate() {
                    let expected = store
                        .list_pages_for_depth_bucket(run_id, Some(bucket), tpl, limit)
                        .expect("single bucket");
                    assert_eq!(
                        actual, &expected,
                        "mismatch for template={tpl:?} bucket={bucket} limit={limit}"
                    );
                }
            }
        }
    }

    #[test]
    fn query_pages_and_blueprints_scope_other_template_bucket_accurately() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://many.test/").expect("run");

        let html_for = |heading: &str| {
            let doc = format!(
                "<!doctype html><html><head><title>{heading}</title></head>\
                 <body><main><h1>{heading}</h1><h2>Shared Section</h2><p>Body copy for {heading}.</p></main></body></html>"
            );
            crawl_engine::parser::compress_snapshot(doc.as_bytes())
        };

        // Home (CORE (/)) plus 8 distinct /prefix/* templates:
        // top 6 stay primary (CORE (/), /t1/* .. /t5/*), leaving /t6/*, /t7/*, /t8/* folded into "Other (3 paths)".
        let mut home = sample_page("https://many.test/", 200, Some("Home"), vec![]);
        home.depth = 0;
        let (gz, sha) = html_for("Home");
        home.raw_html_gzip = Some(gz);
        home.raw_html_sha256 = Some(sha);
        store.record_page(run_id, &home).expect("home");

        for (prefix, count) in [
            ("t1", 5usize),
            ("t2", 5),
            ("t3", 4),
            ("t4", 4),
            ("t5", 3),
            ("t6", 1),
            ("t7", 1),
            ("t8", 1),
        ] {
            for idx in 1..=count {
                let url = format!("https://many.test/{prefix}/page-{idx}");
                let is_404 = prefix == "t7" || (prefix == "t1" && idx == 1);
                let status = if is_404 { 404 } else { 200 };
                let issues = if is_404 {
                    vec![PageIssue {
                        code: "http_4xx".into(),
                        severity: IssueSeverity::Critical,
                        message: "404".into(),
                    }]
                } else {
                    vec![]
                };
                let mut page = sample_page(&url, status, Some(&format!("{prefix}-{idx}")), issues);
                page.depth = if matches!(prefix, "t6" | "t7" | "t8") { 3 } else { 1 };
                let (gz, sha) = html_for(&format!("{prefix}-{idx}"));
                page.raw_html_gzip = Some(gz);
                page.raw_html_sha256 = Some(sha);
                store.record_page(run_id, &page).expect("record page");
            }
        }

        let report = store.sounding_report(run_id, None).expect("sounding");
        let other_tpl = report
            .templates
            .iter()
            .find(|t| t.id == "Other (3 paths)")
            .expect("expected Other (3 paths) template column");
        assert_eq!(other_tpl.total_pages, 3);

        // query_pages scoped to "Other (3 paths)" must return ONLY the 3 folded pages, never all 25 rows.
        let other_slice = store
            .query_pages(
                run_id,
                &PageQuery {
                    template_id: Some("Other (3 paths)".into()),
                    limit: 100,
                    ..Default::default()
                },
            )
            .expect("other query");
        assert_eq!(other_slice.total_matching, 3);
        let mut other_urls: Vec<&str> = other_slice.rows.iter().map(|r| r.url.as_str()).collect();
        other_urls.sort_unstable();
        assert_eq!(
            other_urls,
            vec![
                "https://many.test/t6/page-1",
                "https://many.test/t7/page-1",
                "https://many.test/t8/page-1",
            ]
        );

        // Combining "Other (3 paths)" with a SQL status filter still resolves template membership
        // against the full run, returning only /t7/page-1 (and NOT /t1/page-1).
        let other_404 = store
            .query_pages(
                run_id,
                &PageQuery {
                    template_id: Some("Other (3 paths)".into()),
                    filter: StatusFilter::ClientError4xx,
                    limit: 100,
                    ..Default::default()
                },
            )
            .expect("other 404 query");
        assert_eq!(other_404.total_matching, 1);
        assert_eq!(other_404.rows[0].url, "https://many.test/t7/page-1");

        // Content and schema blueprints scoped to "Other (3 paths)" analyze only the two 200 HTML pages (/t6, /t8).
        let content_bp = store
            .template_content_blueprint(run_id, "Other (3 paths)")
            .expect("content bp");
        assert_eq!(content_bp.analyzed_pages, 2);

        let schema_bp = store
            .template_schema_blueprint(run_id, "Other (3 paths)")
            .expect("schema bp");
        assert_eq!(schema_bp.pages_analyzed, 2);

        // Bridge simulation to "Other (3 paths)" lifts all 3 depth-3 pages to depth 1.
        let sim = store
            .simulate_link_bridge(run_id, "CORE (/)", "Other (3 paths)")
            .expect("bridge sim");
        assert_eq!(sim.pages_lifted, 3);

        // Single-pass depth buckets scoped to "Other (3 paths)" total 3 pages matching report.
        let other_buckets = store
            .list_pages_by_depth_buckets(run_id, Some("Other (3 paths)"), 50)
            .expect("other buckets");
        let bucket_total: usize = other_buckets.iter().map(Vec::len).sum();
        assert_eq!(bucket_total, 3);
    }

    #[test]
    fn list_unprobed_outlinks_normalizes_trailing_slashes_and_ranks_deterministically() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://rank.test/").expect("run");

        let mut p1 = sample_page("https://rank.test/", 200, Some("Home"), vec![]);
        p1.final_url = "https://rank.test/en".into();
        p1.links = vec![
            // Covered by p1.url (trailing slash variant) and p1.final_url (trailing slash variant).
            ExtractedLink {
                target_url: "https://rank.test".into(),
                anchor_text: "Home".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://rank.test/en/".into(),
                anchor_text: "EN".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            // Covered by link_probes (trailing slash variant).
            ExtractedLink {
                target_url: "https://ext.test/probed/".into(),
                anchor_text: "Probed".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
            // Non-HTTP ignored.
            ExtractedLink {
                target_url: "mailto:hi@rank.test".into(),
                anchor_text: "Mail".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
            // Unprobed internal (appears twice -> highest priority).
            ExtractedLink {
                target_url: "https://rank.test/hot".into(),
                anchor_text: "Hot 1".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://rank.test/hot".into(),
                anchor_text: "Hot 2".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            // Unprobed internal (appears once).
            ExtractedLink {
                target_url: "https://rank.test/alpha".into(),
                anchor_text: "Alpha".into(),
                rel: String::new(),
                is_internal: true,
                in_boilerplate_landmark: false,
            },
            // Unprobed external (appears 3 times, still ranked after internal).
            ExtractedLink {
                target_url: "https://ext.test/popular".into(),
                anchor_text: "Pop 1".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://ext.test/popular".into(),
                anchor_text: "Pop 2".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
            ExtractedLink {
                target_url: "https://ext.test/popular".into(),
                anchor_text: "Pop 3".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
            // Unprobed external (appears once).
            ExtractedLink {
                target_url: "https://ext.test/rare".into(),
                anchor_text: "Rare".into(),
                rel: String::new(),
                is_internal: false,
                in_boilerplate_landmark: false,
            },
        ];
        store.record_page(run_id, &p1).expect("record");
        store
            .upsert_link_probes(
                run_id,
                &[LinkProbeResult {
                    url: "https://ext.test/probed".into(),
                    status_code: 200,
                    initial_status_code: None,
                    redirect_hops: 0,
                    final_url: None,
                    error_message: None,
                    checked_at_unix_ms: 1_765_000_000_000,
                }],
            )
            .expect("probe");

        let unprobed = store.list_unprobed_outlinks(run_id, 10).expect("unprobed");
        assert_eq!(
            unprobed,
            vec![
                "https://rank.test/hot".to_owned(),
                "https://rank.test/alpha".to_owned(),
                "https://ext.test/popular".to_owned(),
                "https://ext.test/rare".to_owned(),
            ]
        );
    }

    #[test]
    fn sample_page_summary_populates_real_critical_count_everywhere() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://crit.test/").expect("run");

        let mk_issue = |code: &str, severity: IssueSeverity| PageIssue {
            code: code.to_owned(),
            severity,
            message: code.to_owned(),
        };

        let mut home = sample_page("https://crit.test/", 200, Some("Home"), vec![]);
        home.depth = 0;
        home.response_time_ms = 120;
        home.links = vec![ExtractedLink {
            target_url: "https://crit.test/guides/a".into(),
            anchor_text: "Guide A".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        }];
        store.record_page(run_id, &home).expect("home");

        let mut guide_a = sample_page(
            "https://crit.test/guides/a",
            200,
            Some("Guide A"),
            vec![mk_issue("missing_meta_description", IssueSeverity::Warning)],
        );
        guide_a.depth = 1;
        guide_a.response_time_ms = 250;
        guide_a.links = vec![ExtractedLink {
            target_url: "https://crit.test/guides/b".into(),
            anchor_text: "Guide B".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        }];
        store.record_page(run_id, &guide_a).expect("guide a");

        let mut guide_b = sample_page(
            "https://crit.test/guides/b",
            200,
            Some("Guide B"),
            vec![
                mk_issue("canonical_mismatch", IssueSeverity::Critical),
                mk_issue("noindex", IssueSeverity::Critical),
                mk_issue("long_title", IssueSeverity::Warning),
            ],
        );
        guide_b.depth = 2;
        guide_b.response_time_ms = 900;
        guide_b.links = vec![ExtractedLink {
            target_url: "https://crit.test/guides/deep".into(),
            anchor_text: "Deep".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        }];
        store.record_page(run_id, &guide_b).expect("guide b");

        let mut deep = sample_page(
            "https://crit.test/guides/deep",
            404,
            None,
            vec![mk_issue("http_4xx", IssueSeverity::Critical)],
        );
        deep.depth = 3;
        deep.response_time_ms = 600;
        store.record_page(run_id, &deep).expect("deep");

        let report = store.sounding_report(run_id, None).expect("sounding");

        // slowest_pages includes guide_b (2 critical) and deep (1 critical).
        let slow_b = report
            .slowest_pages
            .iter()
            .find(|p| p.url == "https://crit.test/guides/b")
            .expect("guide b in slowest");
        assert_eq!(slow_b.issues_count, 3);
        assert_eq!(slow_b.critical_count, 2);

        let slow_a = report
            .slowest_pages
            .iter()
            .find(|p| p.url == "https://crit.test/guides/a")
            .expect("guide a in slowest");
        assert_eq!(slow_a.issues_count, 1);
        assert_eq!(slow_a.critical_count, 0);

        // problem_pages includes guide_b (2 critical) and deep (1 critical).
        let prob_b = report
            .problem_pages
            .iter()
            .find(|p| p.url == "https://crit.test/guides/b")
            .expect("guide b in problem_pages");
        assert_eq!(prob_b.critical_count, 2);

        // deep_or_unlinked_pages includes deep (1 critical).
        let deep_summary = report
            .deep_or_unlinked_pages
            .iter()
            .find(|p| p.url == "https://crit.test/guides/deep")
            .expect("deep in deep_or_unlinked");
        assert_eq!(deep_summary.critical_count, 1);

        // site_samples, template sample_pages, and depth bucket drill-downs all carry real critical_count.
        let guides_tpl = report
            .templates
            .iter()
            .find(|t| t.id == "/guides/*")
            .expect("guides template");
        for sp in &guides_tpl.sample_pages {
            match sp.url.as_str() {
                "https://crit.test/guides/b" => assert_eq!(sp.critical_count, 2),
                "https://crit.test/guides/deep" => assert_eq!(sp.critical_count, 1),
                "https://crit.test/guides/a" => assert_eq!(sp.critical_count, 0),
                _ => {}
            }
        }

        let d2_pages = store
            .list_pages_for_depth_bucket(run_id, Some(2), None, 20)
            .expect("d2 pages");
        let d2_b = d2_pages
            .iter()
            .find(|p| p.url == "https://crit.test/guides/b")
            .expect("guide b in D2");
        assert_eq!(d2_b.critical_count, 2);

        let all_buckets = store
            .list_pages_by_depth_buckets(run_id, None, 20)
            .expect("all buckets");
        let shelf_deep = all_buckets[5]
            .iter()
            .find(|p| p.url == "https://crit.test/guides/deep")
            .expect("deep 404 in SHELF");
        assert_eq!(shelf_deep.critical_count, 1);
    }

    #[test]
    fn query_outliers_covers_all_six_kinds_and_fallbacks_deterministically() {
        let mut store = CrawlStore::open_in_memory().expect("mem");
        let mk_issue = |code: &str, severity: IssueSeverity| PageIssue {
            code: code.to_owned(),
            severity,
            message: code.to_owned(),
        };
        let mk_link = |target: &str| ExtractedLink {
            target_url: target.to_owned(),
            anchor_text: "Link".into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        };

        // Run 1: Rich site with slow pages (>=400ms), BFS D3/D4/unlinked pages, 5xx+4xx, redirects, thin, missing alt.
        let run1 = store.create_run("https://out.test/").expect("run1");
        let mut p_home = sample_page("https://out.test/", 200, Some("Home"), vec![]);
        p_home.depth = 0;
        p_home.word_count = 800;
        p_home.response_time_ms = 120;
        p_home.links = vec![
            mk_link("https://out.test/d1"),
            mk_link("https://out.test/broken-404"),
            mk_link("https://out.test/broken-503"),
        ];
        store.record_page(run1, &p_home).expect("home");

        let mut p_d1 = sample_page("https://out.test/d1", 200, Some("D1"), vec![]);
        p_d1.depth = 1;
        p_d1.word_count = 150; // thin 2xx
        p_d1.response_time_ms = 450; // slow >=400ms
        p_d1.links = vec![mk_link("https://out.test/d2"), mk_link("https://out.test/")];
        store.record_page(run1, &p_d1).expect("d1");

        let mut p_d2 = sample_page(
            "https://out.test/d2",
            200,
            Some("D2"),
            vec![mk_issue("images_missing_alt", IssueSeverity::Info)],
        );
        p_d2.depth = 1; // BFS will compute depth = 2
        p_d2.word_count = 700;
        p_d2.images_missing_alt = 2;
        p_d2.response_time_ms = 920; // slowest >=400ms
        p_d2.links = vec![mk_link("https://out.test/d3"), mk_link("https://out.test/d1")];
        store.record_page(run1, &p_d2).expect("d2");

        let mut p_d3 = sample_page(
            "https://out.test/d3",
            200,
            Some("D3"),
            vec![
                mk_issue("canonical_mismatch", IssueSeverity::Critical),
                mk_issue("images_missing_alt", IssueSeverity::Info),
            ],
        );
        p_d3.depth = 1; // BFS will compute depth = 3
        p_d3.word_count = 90; // thinnest 2xx
        p_d3.images_missing_alt = 1;
        p_d3.response_time_ms = 210;
        p_d3.links = vec![mk_link("https://out.test/d4"), mk_link("https://out.test/")];
        store.record_page(run1, &p_d3).expect("d3");

        let mut p_d4 = sample_page("https://out.test/d4", 200, Some("D4"), vec![]);
        p_d4.depth = 1; // BFS will compute depth = 4
        p_d4.word_count = 500;
        p_d4.response_time_ms = 180;
        p_d4.links = vec![mk_link("https://out.test/"), mk_link("https://out.test/d2")];
        store.record_page(run1, &p_d4).expect("d4");

        let mut p_orphan = sample_page("https://out.test/orphan", 200, Some("Orphan"), vec![]);
        p_orphan.depth = 1; // unreachable -> unlinked SHELF
        p_orphan.word_count = 600;
        p_orphan.response_time_ms = 140;
        p_orphan.links = vec![mk_link("https://out.test/")];
        store.record_page(run1, &p_orphan).expect("orphan");

        let mut p_404 = sample_page(
            "https://out.test/broken-404",
            404,
            None,
            vec![mk_issue("http_4xx", IssueSeverity::Critical)],
        );
        p_404.depth = 1;
        p_404.word_count = 20;
        p_404.response_time_ms = 90;
        store.record_page(run1, &p_404).expect("404");

        let mut p_503 = sample_page(
            "https://out.test/broken-503",
            503,
            None,
            vec![mk_issue("http_5xx", IssueSeverity::Critical)],
        );
        p_503.depth = 1;
        p_503.word_count = 10;
        p_503.response_time_ms = 110;
        store.record_page(run1, &p_503).expect("503");

        let mut p_redir = sample_page("https://out.test/moved", 200, Some("Moved"), vec![]);
        p_redir.depth = 1;
        p_redir.word_count = 50; // redirected -> excluded from Thin (Ok2xx)
        p_redir.final_url = "https://out.test/".into();
        p_redir.redirect_chain = vec![RedirectHop {
            url: "https://out.test/moved".into(),
            status_code: 301,
        }];
        p_redir.links = vec![mk_link("https://out.test/")];
        store.record_page(run1, &p_redir).expect("redir");

        let urls = |slice: &PageSlice| -> Vec<String> {
            slice.rows.iter().map(|r| r.url.clone()).collect()
        };

        // Slow: only >= 400ms (d2 920ms then d1 450ms).
        let slow = store.query_outliers(run1, OutliersKind::Slow, 50).expect("slow");
        assert_eq!(slow.total_matching, 2);
        assert_eq!(urls(&slow), vec!["https://out.test/d2", "https://out.test/d1"]);

        // Deep: unlinked first (orphan, moved), then BFS D4, then BFS D3 (with real BFS depth and critical_count).
        let deep = store.query_outliers(run1, OutliersKind::Deep, 50).expect("deep");
        assert!(deep.rows.iter().any(|r| r.url == "https://out.test/orphan"));
        assert!(deep.rows.iter().any(|r| r.url == "https://out.test/d4" && r.depth == 4));
        assert!(
            deep.rows
                .iter()
                .any(|r| r.url == "https://out.test/d3" && r.depth == 3 && r.critical_count == 1)
        );
        assert!(!deep.rows.iter().any(|r| r.url == "https://out.test/"));
        assert!(!deep.rows.iter().any(|r| r.url == "https://out.test/d1"));
        assert!(!deep.rows.iter().any(|r| r.url == "https://out.test/d2"));
        let d4_pos = deep
            .rows
            .iter()
            .position(|r| r.url == "https://out.test/d4")
            .unwrap();
        let d3_pos = deep
            .rows
            .iter()
            .position(|r| r.url == "https://out.test/d3")
            .unwrap();
        assert!(d4_pos < d3_pos);

        // Broken: 503 before 404, exact total_matching even with tight limit.
        let broken = store.query_outliers(run1, OutliersKind::Broken, 50).expect("broken");
        assert_eq!(broken.total_matching, 2);
        assert_eq!(
            urls(&broken),
            vec!["https://out.test/broken-503", "https://out.test/broken-404"]
        );
        let broken_one = store.query_outliers(run1, OutliersKind::Broken, 1).expect("broken 1");
        assert_eq!(broken_one.total_matching, 2);
        assert_eq!(urls(&broken_one), vec!["https://out.test/broken-503"]);

        // Redirects: only redirected pages.
        let redirs = store
            .query_outliers(run1, OutliersKind::Redirects, 50)
            .expect("redirects");
        assert_eq!(redirs.total_matching, 1);
        assert_eq!(urls(&redirs), vec!["https://out.test/moved"]);

        // Thin: only Ok2xx <= 300w, thinnest first (d3 90w then d1 150w).
        let thin = store.query_outliers(run1, OutliersKind::Thin, 50).expect("thin");
        assert_eq!(thin.total_matching, 2);
        assert_eq!(urls(&thin), vec!["https://out.test/d3", "https://out.test/d1"]);

        // MissingAlt: issues DESC (d3 has 2 issues, d2 has 1 issue).
        let alt = store
            .query_outliers(run1, OutliersKind::MissingAlt, 50)
            .expect("alt");
        assert_eq!(alt.total_matching, 2);
        assert_eq!(urls(&alt), vec!["https://out.test/d3", "https://out.test/d2"]);

        // Limit 0 returns empty slice cleanly.
        let empty = store.query_outliers(run1, OutliersKind::Slow, 0).expect("zero");
        assert_eq!(empty.total_matching, 0);
        assert!(empty.rows.is_empty());

        // Run 2: Fast shallow fully-linked site -> Slow and Deep both fall back to all pages.
        let run2 = store.create_run("https://fast.test/").expect("run2");
        let mut f0 = sample_page("https://fast.test/", 200, Some("Home"), vec![]);
        f0.depth = 0;
        f0.response_time_ms = 80;
        f0.links = vec![mk_link("https://fast.test/a")];
        store.record_page(run2, &f0).expect("f0");

        let mut f1 = sample_page("https://fast.test/a", 200, Some("A"), vec![]);
        f1.depth = 1;
        f1.response_time_ms = 220;
        f1.links = vec![mk_link("https://fast.test/b")];
        store.record_page(run2, &f1).expect("f1");

        let mut f2 = sample_page("https://fast.test/b", 200, Some("B"), vec![]);
        f2.depth = 2;
        f2.response_time_ms = 150;
        f2.links = vec![mk_link("https://fast.test/")];
        store.record_page(run2, &f2).expect("f2");

        let slow_fb = store
            .query_outliers(run2, OutliersKind::Slow, 50)
            .expect("slow fallback");
        assert_eq!(slow_fb.total_matching, 3);
        assert_eq!(
            urls(&slow_fb),
            vec!["https://fast.test/a", "https://fast.test/b", "https://fast.test/"]
        );

        let deep_fb = store
            .query_outliers(run2, OutliersKind::Deep, 50)
            .expect("deep fallback");
        assert_eq!(deep_fb.total_matching, 3);
        assert_eq!(
            urls(&deep_fb),
            vec!["https://fast.test/b", "https://fast.test/a", "https://fast.test/"]
        );
    }

    #[test]
    fn corridors_sort_deterministically_on_equal_link_counts() {
        let mut store = CrawlStore::open_in_memory().expect("open");
        let run_id = store.create_run("https://tie.test/").expect("run");

        let mk_link = |to: &str, anchor: &str| ExtractedLink {
            target_url: to.into(),
            anchor_text: anchor.into(),
            rel: String::new(),
            is_internal: true,
            in_boilerplate_landmark: false,
        };

        let mut p_blog = sample_page("https://tie.test/blog/post-1", 200, Some("Blog"), vec![]);
        p_blog.links = vec![
            mk_link("https://tie.test/guides/g-1", "Guide link"),
            mk_link("https://tie.test/products/p-1", "Product link"),
        ];
        store.record_page(run_id, &p_blog).expect("blog");

        let mut p_guides = sample_page("https://tie.test/guides/g-1", 200, Some("Guide"), vec![]);
        p_guides.links = vec![
            mk_link("https://tie.test/blog/post-1", "Blog link"),
            mk_link("https://tie.test/products/p-1", "Guide to product"),
        ];
        store.record_page(run_id, &p_guides).expect("guides");

        let mut p_prod = sample_page("https://tie.test/products/p-1", 200, Some("Prod"), vec![]);
        p_prod.links = vec![
            mk_link("https://tie.test/blog/post-1", "Prod to blog"),
            mk_link("https://tie.test/guides/g-1", "Prod to guide"),
        ];
        store.record_page(run_id, &p_prod).expect("prod");

        let expected = vec![
            ("/blog/*".to_owned(), "/guides/*".to_owned()),
            ("/blog/*".to_owned(), "/products/*".to_owned()),
            ("/guides/*".to_owned(), "/blog/*".to_owned()),
            ("/guides/*".to_owned(), "/products/*".to_owned()),
            ("/products/*".to_owned(), "/blog/*".to_owned()),
            ("/products/*".to_owned(), "/guides/*".to_owned()),
        ];

        for _ in 0..8 {
            let report = store.sounding_report(run_id, None).expect("report");
            let pairs: Vec<(String, String)> = report
                .corridors
                .into_iter()
                .map(|c| (c.from_template, c.to_template))
                .collect();
            assert_eq!(pairs, expected);
        }
    }

    #[test]
    fn query_pages_ttfb_range_matches_latency_histogram_buckets_exactly() {
        let mut store = CrawlStore::open_in_memory().expect("open");
        let run_id = store.create_run("https://ttfb.test/").expect("run");

        // Cover every exact boundary: 0, 99 | 100, 199 | 200, 399 | 400, 799 | 800, 1200.
        let samples = [
            ("https://ttfb.test/p0", 0u64),
            ("https://ttfb.test/p99", 99),
            ("https://ttfb.test/p100", 100),
            ("https://ttfb.test/p199", 199),
            ("https://ttfb.test/p200", 200),
            ("https://ttfb.test/p399", 399),
            ("https://ttfb.test/p400", 400),
            ("https://ttfb.test/p799", 799),
            ("https://ttfb.test/p800", 800),
            ("https://ttfb.test/p1200", 1200),
        ];
        for (url, ms) in samples {
            let mut p = sample_page(url, 200, Some("Page"), vec![]);
            p.response_time_ms = ms;
            store.record_page(run_id, &p).expect("record");
        }

        let report = store.sounding_report(run_id, None).expect("sounding");
        assert_eq!(report.latency_histogram.buckets, [2, 2, 2, 2, 2]);

        for (bucket_idx, &expected_count) in report.latency_histogram.buckets.iter().enumerate() {
            let (min_ttfb_ms, max_ttfb_ms) = ttfb_bucket_bounds(bucket_idx).expect("bounds");
            let slice = store
                .query_pages(
                    run_id,
                    &PageQuery {
                        min_ttfb_ms,
                        max_ttfb_ms,
                        limit: 50,
                        ..PageQuery::default()
                    },
                )
                .expect("query");
            assert_eq!(slice.total_matching, expected_count);
            assert_eq!(slice.rows.len(), 2);
            for row in &slice.rows {
                if let Some(min_v) = min_ttfb_ms {
                    assert!(row.response_time_ms >= min_v);
                }
                if let Some(max_v) = max_ttfb_ms {
                    assert!(row.response_time_ms <= max_v);
                }
            }
        }
        assert_eq!(ttfb_bucket_bounds(5), None);
    }
}
