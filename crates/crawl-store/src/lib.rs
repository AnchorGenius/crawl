use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crawl_engine::{CrawledPage, ExtractedLink, IssueSeverity, PageIssue, RedirectHop};
use rusqlite::{Connection, OptionalExtension, params, types::Value};
use serde::{Deserialize, Serialize};
use thiserror::Error;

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

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PageQuery {
    pub search: String,
    pub filter: StatusFilter,
    pub sort: SortColumn,
    pub descending: bool,
    pub offset: usize,
    pub limit: usize,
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InlinkRef {
    pub source_url: String,
    pub anchor_text: String,
    pub in_boilerplate_landmark: bool,
}

/// Full page inspector payload shown in detail sidebars or CLI inspect views.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageInspectorData {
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
    pub inlinks: Vec<InlinkRef>,
    pub raw_html_sha256: Option<String>,
    pub has_raw_snapshot: bool,
    pub overlay: Option<UrlOverlayRecord>,
}

/// Raw snapshot batch item ready for ADR-0033 upload.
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

        let where_sql = clauses.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM pages p WHERE {where_sql}");
        let total_matching: usize = self
            .conn
            .query_row(&count_sql, rusqlite::params_from_iter(values.iter()), |r| {
                Ok(r.get::<_, i64>(0)? as usize)
            })?;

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
        let limit = query.limit.clamp(1, 5_000) as i64;
        let offset = query.offset as i64;

        let mut page_values = values;
        page_values.push(Value::Integer(limit));
        page_values.push(Value::Integer(offset));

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
             FROM pages p
             LEFT JOIN url_overlays o1 ON o1.run_id = p.run_id AND o1.url = p.url
             LEFT JOIN url_overlays o2 ON o1.id IS NULL AND o2.run_id = p.run_id AND o2.url = p.final_url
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
                        p.raw_html_sha256, p.raw_html_gzip IS NOT NULL,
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
                    let overlay = read_overlay_from_row(r, 27)?;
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

        let mut in_stmt = self.conn.prepare(
            "SELECT source_url, anchor_text, in_boilerplate_landmark
             FROM links WHERE run_id = ?1 AND (target_url = ?2 OR target_url = ?3) LIMIT 200",
        )?;
        let inlinks = in_stmt
            .query_map(params![run_id, &row.url, &row.final_url], |r| {
                Ok(InlinkRef {
                    source_url: r.get(0)?,
                    anchor_text: r.get(1)?,
                    in_boilerplate_landmark: r.get::<_, i64>(2)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Some(PageInspectorData {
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
            inlinks,
            raw_html_sha256,
            has_raw_snapshot,
            overlay,
        }))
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

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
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
}
