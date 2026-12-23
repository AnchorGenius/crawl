use std::collections::{HashMap, HashSet, VecDeque};

use crawl_engine::{IssueSeverity, PageIssue};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::{StoreError, UrlOverlayRecord};

pub const DEPTH_LABELS: [&str; 6] = ["D0", "D1", "D2", "D3", "D4+", "SHELF"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictTone {
    #[default]
    Healthy,
    Caution,
    AtRisk,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VerdictSummary {
    pub tone: VerdictTone,
    pub headline: String,
    pub detail: String,
    #[serde(default)]
    pub health_score: u8,
    #[serde(default)]
    pub status_2xx: usize,
    #[serde(default)]
    pub status_3xx: usize,
    #[serde(default)]
    pub status_4xx_5xx: usize,
    #[serde(default)]
    pub deep_d4_plus: usize,
    #[serde(default)]
    pub slow_over_800ms: usize,
    pub total_symptoms: usize,
    pub compressed_causes: usize,
    pub total_pages: usize,
    pub total_templates: usize,
    pub avg_response_ms: u64,
    pub total_gsc_clicks: u64,
    pub has_cloud_overlays: bool,
    pub compare_run_id: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DepthCell {
    pub depth_bucket: usize,
    pub total: usize,
    pub healthy_2xx: usize,
    pub redirects: usize,
    pub errors_4xx_5xx: usize,
    pub with_issues: usize,
    #[serde(default)]
    pub critical_or_warn: usize,
    #[serde(default)]
    pub info_only: usize,
    #[serde(default)]
    pub unlinked_count: usize,
    #[serde(default)]
    pub avg_word_count: u32,
    #[serde(default)]
    pub avg_response_ms: u64,
    pub gsc_clicks: u64,
    pub top_issue_code: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TemplateContract {
    pub title_ok_pct: f32,
    pub h1_ok_pct: f32,
    pub canonical_ok_pct: f32,
    pub meta_desc_ok_pct: f32,
    pub indexable_ok_pct: f32,
    #[serde(default)]
    pub alt_text_ok_pct: f32,
    pub schema_ok_pct: f32,
    pub fast_ok_pct: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnomalyBucket {
    pub code: String,
    pub label: String,
    pub severity: IssueSeverity,
    pub count: usize,
    pub pct_of_template: f32,
    pub sample_page_ids: Vec<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamplePageSummary {
    pub page_id: i64,
    pub url: String,
    pub status_code: u16,
    pub depth: u32,
    pub title: Option<String>,
    pub h1: Option<String>,
    pub canonical_url: Option<String>,
    pub word_count: u32,
    pub response_time_ms: u64,
    pub redirect_hops: usize,
    pub issues_count: usize,
    #[serde(default)]
    pub critical_count: usize,
    pub gsc_clicks_28d: Option<u64>,
    pub role_tag: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TemplateColumn {
    pub id: String,
    pub label: String,
    pub total_pages: usize,
    pub share_of_site: f32,
    pub gsc_clicks_28d: u64,
    pub demand_share: f32,
    pub avg_depth: f32,
    pub avg_response_ms: u64,
    pub avg_word_count: u32,
    pub critical_pages: usize,
    pub warning_pages: usize,
    #[serde(default)]
    pub unlinked_pages: usize,
    #[serde(default)]
    pub primary_depth_bucket: usize,
    pub is_param_trap: bool,
    pub weir_pattern: String,
    pub depth_cells: [DepthCell; 6],
    pub contract: TemplateContract,
    pub anomaly_buckets: Vec<AnomalyBucket>,
    pub sample_pages: Vec<SamplePageSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinkCorridor {
    pub from_template: String,
    pub to_template: String,
    pub link_count: usize,
    pub sample_anchor: String,
    pub has_redirects: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorridorLinkSample {
    pub source_page_id: i64,
    pub source_url: String,
    pub target_url: String,
    pub target_page_id: Option<i64>,
    pub anchor_text: String,
    pub in_boilerplate_landmark: bool,
    pub target_status: crate::LinkStatusInfo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofKind {
    TemplateXRay,
    RedirectRibbon,
    BrokenPages,
    CrawlTrap,
    Cannibalization,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RootCause {
    pub id: String,
    pub rank: usize,
    pub title: String,
    pub template_id: String,
    pub issue_code: String,
    pub severity: IssueSeverity,
    pub affected_urls: usize,
    pub affected_pct_of_template: f32,
    pub primary_depth_bucket: usize,
    pub gsc_clicks_at_risk: u64,
    pub is_regression: bool,
    pub proof_kind: ProofKind,
    pub proof_lines: Vec<String>,
    pub sample_urls: Vec<String>,
    pub sample_page_ids: Vec<i64>,
    pub fix_ticket_markdown: String,
    pub mcp_prompt: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CannibalizationArc {
    pub from_template: String,
    pub to_template: String,
    pub source_url: String,
    pub competing_url: String,
    pub gsc_clicks_28d: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SemanticBridge {
    pub target_template: String,
    pub target_url: String,
    pub suggested_links: u32,
    pub gsc_clicks_28d: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DepthFlowEdge {
    pub from_template: String,
    pub from_depth: usize,
    pub to_template: String,
    pub to_depth: usize,
    pub pages_count: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LatencyHistogram {
    /// Counts for [<100ms, 100-200ms, 200-400ms, 400-800ms, >800ms].
    pub buckets: [usize; 5],
    pub p50_ms: u64,
    pub p95_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WordDepthBreakdown {
    pub thin_under_300: usize,
    pub standard_300_1000: usize,
    pub long_over_1000: usize,
    pub median_words: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SoundingReport {
    pub run_id: i64,
    pub verdict: VerdictSummary,
    pub templates: Vec<TemplateColumn>,
    pub corridors: Vec<LinkCorridor>,
    pub root_causes: Vec<RootCause>,
    pub cannibalization_arcs: Vec<CannibalizationArc>,
    pub semantic_bridges: Vec<SemanticBridge>,
    #[serde(default)]
    pub site_contract: TemplateContract,
    #[serde(default)]
    pub site_samples: Vec<SamplePageSummary>,
    #[serde(default)]
    pub unlinked_total: usize,
    #[serde(default)]
    pub depth_flows: Vec<DepthFlowEdge>,
    #[serde(default)]
    pub latency_histogram: LatencyHistogram,
    #[serde(default)]
    pub word_breakdown: WordDepthBreakdown,
    #[serde(default)]
    pub slowest_pages: Vec<SamplePageSummary>,
    #[serde(default)]
    pub deep_or_unlinked_pages: Vec<SamplePageSummary>,
    #[serde(default)]
    pub problem_pages: Vec<SamplePageSummary>,
}

/// Miniature cross-section shape for Crawls Hub cards and Timeline ticks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunSilhouette {
    pub run_id: i64,
    pub start_url: String,
    pub status: String,
    pub started_at_unix_ms: i64,
    pub finished_at_unix_ms: Option<i64>,
    pub total_pages: usize,
    pub error_pages: usize,
    pub avg_response_ms: u64,
    pub pages_delta: Option<isize>,
    pub errors_delta: Option<isize>,
    pub template_bars: Vec<(String, f32, bool)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PathHop {
    pub page_id: Option<i64>,
    pub url: String,
    pub anchor_text: String,
    pub status_code: u16,
    pub depth: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BridgeSimulation {
    pub from_template: String,
    pub to_template: String,
    pub pages_lifted: usize,
    pub old_avg_depth: f32,
    pub new_avg_depth: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyUrlOutcome {
    pub url: String,
    pub status_code: u16,
    pub redirect_hops: usize,
    pub title: Option<String>,
    pub still_has_issue: bool,
    pub response_time_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyReport {
    pub cause_id: String,
    pub issue_code: String,
    pub checked: usize,
    pub fixed: usize,
    pub still_failing: usize,
    pub outcomes: Vec<VerifyUrlOutcome>,
}

struct FoldedIssue {
    severity: IssueSeverity,
    page_indices: Vec<usize>,
    bucket_counts: [usize; 6],
    clicks_at_risk: u64,
    first_msg: String,
}

/// Raw page projection loaded in one fast sequential SQLite scan for Sounding analysis.
struct ScanPage {
    id: i64,
    url: String,
    status_code: u16,
    depth: u32,
    bfs_parent_idx: Option<usize>,
    is_unlinked: bool,
    title: Option<String>,
    meta_description: Option<String>,
    canonical_url: Option<String>,
    robots_meta: Option<String>,
    h1: Option<String>,
    word_count: u32,
    images_missing_alt: u32,
    redirect_hops: usize,
    response_time_ms: u64,
    json_ld_non_empty: bool,
    issues: Vec<PageIssue>,
    overlay: Option<UrlOverlayRecord>,
}

impl ScanPage {
    fn critical_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Critical)
            .count()
    }
}

/// Deterministically classify a URL into `(raw_template_id, is_param_trap, weir_pattern)`.
pub fn classify_url_template(raw_url: &str) -> (String, bool, String) {
    let trimmed = raw_url.trim();
    let after_scheme = trimmed
        .find("://")
        .map(|i| &trimmed[i + 3..])
        .unwrap_or(trimmed);
    let path_and_query = after_scheme
        .find('/')
        .map(|i| &after_scheme[i..])
        .unwrap_or("/");
    let (path_part, query_part) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_and_query, None),
    };

    let segs: Vec<&str> = path_part.split('/').filter(|s| !s.is_empty()).collect();

    if let Some(q) = query_part {
        let lower_q = q.to_ascii_lowercase();
        let param_count = q.split('&').filter(|kv| !kv.is_empty()).count();
        let trap_key = ["sort=", "filter=", "page=", "color=", "size=", "order=", "price=", "tag=", "facet=", "utm_"]
            .iter()
            .find(|k| lower_q.contains(**k))
            .copied();

        if trap_key.is_some() || param_count >= 2 {
            let prefix = segs.first().copied().unwrap_or("");
            let id = if prefix.is_empty() {
                "/?* (Params)".to_owned()
            } else {
                format!("/{prefix}?*")
            };
            let weir = trap_key
                .map(|k| format!("?{k}"))
                .unwrap_or_else(|| format!("/{prefix}?"));
            return (id, true, weir);
        }
    }

    match segs.len() {
        0 => ("CORE (/)".to_owned(), false, "/".to_owned()),
        1 => ("__ROOT_SINGLE__".to_owned(), false, format!("/{}", segs[0])),
        _ => {
            let first = segs[0];
            (format!("/{first}/*"), false, format!("/{first}/"))
        }
    }
}

/// Resolve whether a URL matches a template ID (used both by Sounding and Scoped Ledger queries).
pub fn url_matches_template(url: &str, template_id: &str, flat_root_mode: bool) -> bool {
    if template_id == "Sitewide" {
        return true;
    }
    let (resolved, _, _) = resolve_raw_template(url, flat_root_mode);
    resolved == template_id
}

fn resolve_raw_template(url: &str, flat_root_mode: bool) -> (String, bool, String) {
    let (raw, is_trap, weir) = classify_url_template(url);
    let resolved = if raw == "__ROOT_SINGLE__" {
        if flat_root_mode {
            "/:slug".to_owned()
        } else {
            "CORE (/)".to_owned()
        }
    } else {
        raw
    };
    (resolved, is_trap, weir)
}

fn page_depth_bucket(p: &ScanPage) -> usize {
    if p.status_code >= 400 || p.is_unlinked {
        5 // SHELF (broken 4xx/5xx or sitemap-only unlinked pages)
    } else {
        (p.depth as usize).min(4)
    }
}

pub(crate) struct TemplateAssignment {
    pub(crate) flat_root: bool,
    pub(crate) page_template: Vec<String>,
    pub(crate) final_groups: Vec<(String, bool, String, Vec<usize>)>,
    pub(crate) other_label: Option<String>,
    pub(crate) other_raw_templates: HashSet<String>,
}

impl TemplateAssignment {
    pub(crate) fn page_matches_template(&self, page_idx: usize, url: &str, template_id: &str) -> bool {
        if template_id == "Sitewide" {
            return true;
        }
        if self
            .page_template
            .get(page_idx)
            .is_some_and(|t| t == template_id)
        {
            return true;
        }
        url_matches_template(url, template_id, self.flat_root)
    }

    pub(crate) fn url_matches_template(&self, url: &str, template_id: &str) -> bool {
        if template_id == "Sitewide" {
            return true;
        }
        let (raw_tpl, _, _) = resolve_raw_template(url, self.flat_root);
        if raw_tpl == template_id {
            return true;
        }
        self.other_label.as_deref() == Some(template_id)
            && self.other_raw_templates.contains(&raw_tpl)
    }

    fn uncrawled_url_matches_template(&self, url: &str, template_id: &str) -> bool {
        self.url_matches_template(url, template_id)
    }
}

pub(crate) fn load_template_assignment(
    conn: &Connection,
    run_id: i64,
) -> Result<TemplateAssignment, StoreError> {
    let mut stmt = conn.prepare("SELECT url FROM pages WHERE run_id = ?1 ORDER BY id ASC")?;
    let urls = stmt
        .query_map(params![run_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(assign_templates_for_urls(urls.iter().map(String::as_str)))
}

pub(crate) fn assign_templates_for_urls<'a>(
    urls: impl Iterator<Item = &'a str>,
) -> TemplateAssignment {
    let url_list: Vec<&'a str> = urls.collect();
    let single_count = url_list
        .iter()
        .filter(|u| classify_url_template(u).0 == "__ROOT_SINGLE__")
        .count();
    let flat_root = single_count > 12;

    // 1. Assign every page to its deterministic template group.
    let mut raw_groups: HashMap<String, (bool, String, Vec<usize>)> = HashMap::new();
    for (idx, url) in url_list.iter().enumerate() {
        let (id, is_trap, weir) = resolve_raw_template(url, flat_root);
        raw_groups
            .entry(id)
            .or_insert_with(|| (is_trap, weir, Vec::new()))
            .2
            .push(idx);
    }

    // Keep at most 7 primary template columns so the Sounding Canvas stays calm and scannable.
    let mut ordered_keys: Vec<(String, usize, bool)> = raw_groups
        .iter()
        .map(|(k, (trap, _, idxs))| (k.clone(), idxs.len(), *trap))
        .collect();
    ordered_keys.sort_by(|a, b| {
        let a_core = a.0 == "CORE (/)";
        let b_core = b.0 == "CORE (/)";
        b_core
            .cmp(&a_core)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut page_template: Vec<String> = vec![String::new(); url_list.len()];
    let mut final_groups: Vec<(String, bool, String, Vec<usize>)> = Vec::new();
    let mut other_indices: Vec<usize> = Vec::new();
    let mut other_raw_templates: HashSet<String> = HashSet::new();
    let mut other_count = 0usize;

    for (pos, (key, _, _)) in ordered_keys.into_iter().enumerate() {
        let (is_trap, weir, idxs) = raw_groups.remove(&key).unwrap_or_default();
        if pos < 6 || (is_trap && pos < 7) {
            for &i in &idxs {
                page_template[i] = key.clone();
            }
            final_groups.push((key, is_trap, weir, idxs));
        } else {
            other_count += 1;
            other_raw_templates.insert(key);
            other_indices.extend(idxs);
        }
    }

    let mut other_label = None;
    if !other_indices.is_empty() {
        let label = if other_count == 1 {
            "Other (1 path)".to_owned()
        } else {
            format!("Other ({other_count} paths)")
        };
        for &i in &other_indices {
            page_template[i] = label.clone();
        }
        other_label = Some(label.clone());
        final_groups.push((label, false, "/".to_owned(), other_indices));
    }

    TemplateAssignment {
        flat_root,
        page_template,
        final_groups,
        other_label,
        other_raw_templates,
    }
}

pub fn human_issue_label(code: &str) -> String {
    match code {
        "http_5xx" => "Server errors (5xx)".into(),
        "http_4xx" => "Broken pages (4xx)".into(),
        "redirect_chain" => "Multi-hop redirect chains".into(),
        "redirect" => "Single-hop redirects".into(),
        "missing_title" => "Missing page titles".into(),
        "long_title" => "Long page titles (>65 chars)".into(),
        "missing_h1" => "Missing H1 headings".into(),
        "missing_meta_description" => "Missing meta descriptions".into(),
        "thin_content" => "Thin content pages".into(),
        "noindex" => "Noindex directive present".into(),
        "images_missing_alt" | "missing_alt_text" => "Images missing alt text".into(),
        "canonical_mismatch" => "Canonical mismatches".into(),
        "crawl_trap" => "Faceted parameter crawl trap".into(),
        "cannibalization" => "Competing pages (cannibalization)".into(),
        other => other.replace('_', " "),
    }
}

fn load_scan_pages(conn: &Connection, run_id: i64) -> Result<Vec<ScanPage>, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.url, p.status_code, p.depth, p.title, p.meta_description,
                p.canonical_url, p.robots_meta, p.h1, p.word_count, p.images_missing_alt,
                p.redirect_hops, p.response_time_ms, p.json_ld_json, p.issues_json,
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
    let pages = stmt
        .query_map(params![run_id], |r| {
            let json_ld_raw: String = r.get(13)?;
            let issues_raw: String = r.get(14)?;
            let issues: Vec<PageIssue> = serde_json::from_str(&issues_raw).unwrap_or_default();
            let ov_url: Option<String> = r.get(15)?;
            let overlay = ov_url.map(|u| UrlOverlayRecord {
                url: u,
                gsc_clicks_28d: r
                    .get::<_, Option<i64>>(16)
                    .ok()
                    .flatten()
                    .map(|v| v.max(0) as u64),
                gsc_impressions_28d: r
                    .get::<_, Option<i64>>(17)
                    .ok()
                    .flatten()
                    .map(|v| v.max(0) as u64),
                avg_position: r.get::<_, Option<f64>>(18).ok().flatten().map(|v| v as f32),
                cannibalizing_with: r.get::<_, Option<String>>(19).ok().flatten(),
                suggested_section_links: r
                    .get::<_, Option<i64>>(20)
                    .ok()
                    .flatten()
                    .unwrap_or(0)
                    .max(0) as u32,
            });
            Ok(ScanPage {
                id: r.get(0)?,
                url: r.get(1)?,
                status_code: r.get::<_, i64>(2)? as u16,
                depth: r.get::<_, i64>(3)? as u32,
                bfs_parent_idx: None,
                is_unlinked: false,
                title: r.get(4)?,
                meta_description: r.get(5)?,
                canonical_url: r.get(6)?,
                robots_meta: r.get(7)?,
                h1: r.get(8)?,
                word_count: r.get::<_, i64>(9)? as u32,
                images_missing_alt: r.get::<_, i64>(10)? as u32,
                redirect_hops: r.get::<_, i64>(11)? as usize,
                response_time_ms: r.get::<_, i64>(12)? as u64,
                json_ld_non_empty: json_ld_raw.trim() != "[]" && !json_ld_raw.trim().is_empty(),
                issues,
                overlay,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(pages)
}

/// Compute `(bfs_depth, bfs_parent_idx, is_unlinked)` for each `(page_id, url, recorded_depth)`
/// node over the run's recorded internal link graph.
///
/// Shared by `apply_true_bfs_depths` (Sounding / Architecture depth buckets) and
/// `CrawlStore::query_outliers(..., OutliersKind::Deep, ...)` so BFS click depth and unlinked
/// SHELF classification never diverge across views or exports.
pub(crate) fn compute_bfs_depths_for_nodes(
    conn: &Connection,
    run_id: i64,
    nodes: &[(i64, &str, u32)],
) -> Result<Vec<(u32, Option<usize>, bool)>, StoreError> {
    let mut result: Vec<(u32, Option<usize>, bool)> =
        nodes.iter().map(|&(_, _, d)| (d, None, false)).collect();
    if nodes.len() <= 1 {
        return Ok(result);
    }

    let mut id_to_idx: HashMap<i64, usize> = HashMap::with_capacity(nodes.len());
    let mut url_to_idx: HashMap<&str, usize> = HashMap::with_capacity(nodes.len());
    let mut norm_to_idx: HashMap<&str, usize> = HashMap::with_capacity(nodes.len());
    let mut roots: Vec<usize> = Vec::new();

    for (idx, &(id, url, depth)) in nodes.iter().enumerate() {
        id_to_idx.insert(id, idx);
        url_to_idx.insert(url, idx);
        norm_to_idx.insert(url.trim_end_matches('/'), idx);
        if depth == 0 {
            roots.push(idx);
        }
    }
    if roots.is_empty() {
        roots.push(0);
    }

    let mut stmt = conn.prepare(
        "SELECT source_page_id, target_url FROM links WHERE run_id = ?1 AND is_internal = 1",
    )?;
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut matched_edges = 0usize;
    let rows = stmt.query_map(params![run_id], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (src_id, tgt_url) = row?;
        let Some(&src_idx) = id_to_idx.get(&src_id) else {
            continue;
        };
        let tgt_idx = url_to_idx
            .get(tgt_url.as_str())
            .copied()
            .or_else(|| norm_to_idx.get(tgt_url.trim_end_matches('/')).copied());
        if let Some(t) = tgt_idx {
            adj.entry(src_idx).or_default().push(t);
            matched_edges += 1;
        }
    }

    // Keep recorded depths when no internal link graph exists for this run.
    if matched_edges == 0 {
        return Ok(result);
    }

    let mut dist: Vec<Option<u32>> = vec![None; nodes.len()];
    let mut parent: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut queue = VecDeque::new();
    for r in roots {
        if dist[r].is_none() {
            dist[r] = Some(0);
            queue.push_back(r);
        }
    }

    let mut reached = 0usize;
    while let Some(curr) = queue.pop_front() {
        reached += 1;
        let next_d = dist[curr].unwrap_or(0).saturating_add(1);
        if let Some(neighbors) = adj.get(&curr) {
            for &nxt in neighbors {
                if dist[nxt].is_none() {
                    dist[nxt] = Some(next_d);
                    parent[nxt] = Some(curr);
                    queue.push_back(nxt);
                }
            }
        }
    }

    // Only mark unreachable pages as unlinked/sitemap-only when link coverage is dense enough
    // that the graph actually reflects the site structure.
    let mark_unlinked = reached >= 2 && matched_edges >= nodes.len();
    for (idx, slot) in result.iter_mut().enumerate() {
        if let Some(d) = dist[idx] {
            *slot = (d, parent[idx], false);
        } else if mark_unlinked {
            *slot = (slot.0, None, true);
        }
    }
    Ok(result)
}

/// Recompute real click depths via BFS over recorded internal links from D0.
///
/// Older or sitemap-seeded crawls can record every sitemap URL at depth 1 even when the real
/// internal link graph descends D0 -> D1 -> D2 -> D3 -> D4+. Recomputing true BFS distances
/// from the stored `links` table restores real click depth immediately and surfaces unlinked
/// (sitemap-only) pages on `SHELF`.
fn apply_true_bfs_depths(
    conn: &Connection,
    run_id: i64,
    pages: &mut [ScanPage],
) -> Result<(), StoreError> {
    if pages.len() <= 1 {
        return Ok(());
    }
    let nodes: Vec<(i64, &str, u32)> = pages
        .iter()
        .map(|p| (p.id, p.url.as_str(), p.depth))
        .collect();
    let bfs = compute_bfs_depths_for_nodes(conn, run_id, &nodes)?;
    for (p, (depth, parent, is_unlinked)) in pages.iter_mut().zip(bfs) {
        p.depth = depth;
        p.bfs_parent_idx = parent;
        p.is_unlinked = is_unlinked;
    }
    Ok(())
}

/// Collect every `(raw template, issue code)` pair of the older run.
///
/// Raw template names are used, because `Other (N paths)` changes its name and its content from
/// run to run. `flat_root` comes from the newer run, so both runs name root pages the same way.
fn load_baseline_issue_signatures(
    conn: &Connection,
    compare_run_id: i64,
    flat_root: bool,
) -> Result<HashSet<(String, String)>, StoreError> {
    let pages = load_scan_pages(conn, compare_run_id)?;
    let mut sigs = HashSet::new();
    for p in &pages {
        let (tpl, _, _) = resolve_raw_template(&p.url, flat_root);
        for iss in &p.issues {
            sigs.insert((tpl.clone(), iss.code.clone()));
        }
    }
    Ok(sigs)
}

pub fn build_sounding_report(
    conn: &Connection,
    run_id: i64,
    compare_run_id: Option<i64>,
) -> Result<SoundingReport, StoreError> {
    let mut pages = load_scan_pages(conn, run_id)?;
    if pages.is_empty() {
        return Ok(SoundingReport {
            run_id,
            verdict: VerdictSummary {
                tone: VerdictTone::Healthy,
                headline: "No pages crawled in this run yet.".into(),
                detail: "Enter a URL to map its templates, click depth, and systemic issues.".into(),
                compare_run_id,
                ..Default::default()
            },
            ..Default::default()
        });
    }
    apply_true_bfs_depths(conn, run_id, &mut pages)?;

    let TemplateAssignment {
        flat_root,
        page_template,
        final_groups,
        ..
    } = assign_templates_for_urls(pages.iter().map(|p| p.url.as_str()));

    let baseline_sigs = match compare_run_id {
        Some(base_id) if base_id != run_id => {
            Some(load_baseline_issue_signatures(conn, base_id, flat_root)?)
        }
        _ => None,
    };

    let total_pages = pages.len();
    let total_gsc_clicks: u64 = pages
        .iter()
        .filter_map(|p| p.overlay.as_ref().and_then(|o| o.gsc_clicks_28d))
        .sum();
    let has_cloud_overlays = pages.iter().any(|p| p.overlay.is_some());
    let avg_response_ms = pages.iter().map(|p| p.response_time_ms).sum::<u64>() / total_pages as u64;

    // 2. Build each TemplateColumn with depth strata, Template X-Ray contract, anomalies, and samples.
    let mut templates = Vec::with_capacity(final_groups.len());
    let mut root_causes: Vec<RootCause> = Vec::new();
    let mut total_symptoms = 0usize;
    let mut site_title_ok = 0usize;
    let mut site_h1_ok = 0usize;
    let mut site_canon_ok = 0usize;
    let mut site_meta_ok = 0usize;
    let mut site_indexable_ok = 0usize;
    let mut site_alt_ok = 0usize;
    let mut site_schema_ok = 0usize;
    let mut site_fast_ok = 0usize;
    let mut unlinked_total = 0usize;

    for (tpl_id, is_trap, weir_pattern, idxs) in final_groups {
        let tpl_count = idxs.len().max(1);
        let mut depth_cells: [DepthCell; 6] = std::array::from_fn(|b| DepthCell {
            depth_bucket: b,
            ..Default::default()
        });
        let mut cell_words_sum = [0u64; 6];
        let mut cell_ms_sum = [0u64; 6];

        let mut depth_sum = 0u64;
        let mut ms_sum = 0u64;
        let mut words_sum = 0u64;
        let mut tpl_clicks = 0u64;
        let mut title_ok = 0usize;
        let mut h1_ok = 0usize;
        let mut canon_ok = 0usize;
        let mut meta_ok = 0usize;
        let mut indexable_ok = 0usize;
        let mut alt_ok = 0usize;
        let mut schema_ok = 0usize;
        let mut fast_ok = 0usize;
        let mut critical_pages = 0usize;
        let mut warning_pages = 0usize;
        let mut unlinked_pages = 0usize;

        // Per-template issue folding
        let mut folded: HashMap<String, FoldedIssue> = HashMap::new();
        let mut cell_issue_counts: [HashMap<String, usize>; 6] =
            std::array::from_fn(|_| HashMap::new());

        for &idx in &idxs {
            let p = &pages[idx];
            depth_sum += u64::from(p.depth);
            ms_sum += p.response_time_ms;
            words_sum += u64::from(p.word_count);
            let clicks = p.overlay.as_ref().and_then(|o| o.gsc_clicks_28d).unwrap_or(0);
            tpl_clicks += clicks;

            let is_err = p.status_code >= 400;
            let is_redir = p.redirect_hops > 0 || (300..400).contains(&p.status_code);
            let bucket = page_depth_bucket(p);

            let cell = &mut depth_cells[bucket];
            cell.total += 1;
            cell.gsc_clicks += clicks;
            cell_words_sum[bucket] += u64::from(p.word_count);
            cell_ms_sum[bucket] += p.response_time_ms;
            if is_err {
                cell.errors_4xx_5xx += 1;
            } else if p.is_unlinked {
                cell.unlinked_count += 1;
                unlinked_pages += 1;
                unlinked_total += 1;
            } else if is_redir {
                cell.redirects += 1;
            } else {
                cell.healthy_2xx += 1;
            }
            if !p.issues.is_empty() {
                cell.with_issues += 1;
            }

            if p.title.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                title_ok += 1;
                site_title_ok += 1;
            }
            if p.h1.as_deref().is_some_and(|h| !h.trim().is_empty()) {
                h1_ok += 1;
                site_h1_ok += 1;
            }
            let has_canon_mismatch = p.issues.iter().any(|i| i.code == "canonical_mismatch");
            if p.canonical_url.as_deref().is_some_and(|c| !c.trim().is_empty())
                && !has_canon_mismatch
            {
                canon_ok += 1;
                site_canon_ok += 1;
            }
            if p.meta_description.as_deref().is_some_and(|m| !m.trim().is_empty()) {
                meta_ok += 1;
                site_meta_ok += 1;
            }
            let noindex = p
                .robots_meta
                .as_deref()
                .is_some_and(|r| r.to_ascii_lowercase().contains("noindex"));
            if !is_err && !noindex {
                indexable_ok += 1;
                site_indexable_ok += 1;
            }
            let has_missing_alt = p.images_missing_alt > 0
                || p.issues
                    .iter()
                    .any(|i| i.code == "images_missing_alt" || i.code == "missing_alt_text");
            if !has_missing_alt {
                alt_ok += 1;
                site_alt_ok += 1;
            }
            if p.json_ld_non_empty {
                schema_ok += 1;
                site_schema_ok += 1;
            }
            if p.response_time_ms <= 500 {
                fast_ok += 1;
                site_fast_ok += 1;
            }

            let mut page_has_crit = false;
            let mut page_has_warn = false;
            let mut page_has_info = false;
            for iss in &p.issues {
                total_symptoms += 1;
                match iss.severity {
                    IssueSeverity::Critical => page_has_crit = true,
                    IssueSeverity::Warning => page_has_warn = true,
                    IssueSeverity::Info => page_has_info = true,
                }
                *cell_issue_counts[bucket].entry(iss.code.clone()).or_insert(0) += 1;
                let entry = folded.entry(iss.code.clone()).or_insert_with(|| FoldedIssue {
                    severity: iss.severity,
                    page_indices: Vec::new(),
                    bucket_counts: [0; 6],
                    clicks_at_risk: 0,
                    first_msg: iss.message.clone(),
                });
                if iss.severity < entry.severity {
                    entry.severity = iss.severity;
                }
                entry.page_indices.push(idx);
                entry.bucket_counts[bucket] += 1;
                entry.clicks_at_risk += clicks;
            }
            if page_has_crit || page_has_warn {
                depth_cells[bucket].critical_or_warn += 1;
            } else if page_has_info {
                depth_cells[bucket].info_only += 1;
            }
            if page_has_crit {
                critical_pages += 1;
            } else if page_has_warn {
                warning_pages += 1;
            }
        }

        for b in 0..6 {
            let cnt = depth_cells[b].total as u64;
            depth_cells[b].avg_word_count = cell_words_sum[b].checked_div(cnt).unwrap_or(0) as u32;
            depth_cells[b].avg_response_ms = cell_ms_sum[b].checked_div(cnt).unwrap_or(0);
            depth_cells[b].top_issue_code = cell_issue_counts[b]
                .iter()
                .max_by_key(|(_, c)| *c)
                .map(|(code, _)| code.clone());
        }

        let primary_depth_bucket = depth_cells[..5]
            .iter()
            .enumerate()
            .filter(|(_, c)| c.total > 0)
            .max_by_key(|(_, c)| c.total)
            .map(|(b, _)| b)
            .unwrap_or(5);

        let mut anomaly_buckets: Vec<AnomalyBucket> = folded
            .iter()
            .map(|(code, fi)| AnomalyBucket {
                code: code.clone(),
                label: human_issue_label(code),
                severity: fi.severity,
                count: fi.page_indices.len(),
                pct_of_template: (fi.page_indices.len() as f32 / tpl_count as f32) * 100.0,
                sample_page_ids: fi.page_indices.iter().take(5).map(|&i| pages[i].id).collect(),
            })
            .collect();
        anomaly_buckets.sort_by(|a, b| {
            a.severity
                .cmp(&b.severity)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| a.code.cmp(&b.code))
        });

        // Convert each folded template fault into a compressed RootCause.
        for (code, fi) in folded {
            let FoldedIssue {
                severity: sev,
                page_indices: p_idxs,
                bucket_counts,
                clicks_at_risk,
                first_msg,
            } = fi;
            let affected = p_idxs.len();
            let pct = (affected as f32 / tpl_count as f32) * 100.0;
            let primary_bucket = bucket_counts
                .iter()
                .enumerate()
                .max_by_key(|(_, c)| *c)
                .map(|(b, _)| b)
                .unwrap_or(0);
            let is_regression = baseline_sigs.as_ref().is_some_and(|sigs| {
                p_idxs.iter().any(|&i| {
                    let (raw_tpl, _, _) = resolve_raw_template(&pages[i].url, flat_root);
                    !sigs.contains(&(raw_tpl, code.clone()))
                })
            });

            let proof_kind = match code.as_str() {
                "redirect_chain" => ProofKind::RedirectRibbon,
                "http_4xx" | "http_5xx" => ProofKind::BrokenPages,
                _ => ProofKind::TemplateXRay,
            };

            let sample_urls: Vec<String> =
                p_idxs.iter().take(5).map(|&i| pages[i].url.clone()).collect();
            let sample_page_ids: Vec<i64> =
                p_idxs.iter().take(5).map(|&i| pages[i].id).collect();
            let first_url = sample_urls.first().cloned().unwrap_or_default();

            let label = human_issue_label(&code);
            let title = format!("{label} on {tpl_id}");
            let proof_lines = vec![
                format!(
                    "Observed: {affected} of {tpl_count} pages ({pct:.0}%) in {tpl_id} triggered '{code}'."
                ),
                format!("Detail: {first_msg}"),
                format!("Example URL: {first_url}"),
                if pct >= 80.0 {
                    format!("Likely cause: shared {tpl_id} layout or routing rule, not an isolated page edit.")
                } else {
                    format!("Likely cause: partial subset inside {tpl_id}; scrub samples below to isolate.")
                },
            ];

            let sample_bullets = sample_urls
                .iter()
                .map(|u| format!("- `{u}`"))
                .collect::<Vec<_>>()
                .join("\n");
            let fix_ticket_markdown = format!(
                "## {title}\n\n- **Template:** `{tpl_id}` ({affected}/{tpl_count} pages, {pct:.0}%)\n- **Issue code:** `{code}`\n- **28d GSC clicks at risk:** {clicks_at_risk}\n- **Observed:** {first_msg}\n\n### Representative URLs\n{sample_bullets}\n\n### Acceptance criteria\nRe-run `Verify 5 URLs` in AnchorGenius Crawl and confirm 5/5 pass."
            );
            let mcp_prompt = format!(
                "Inspect AnchorGenius Crawl run #{run_id} template `{tpl_id}` for `{code}` ({affected} pages, {clicks_at_risk} GSC clicks at risk). Sample URL: {first_url}. Suggest the code fix and priority internal links."
            );

            root_causes.push(RootCause {
                id: format!("{tpl_id}::{code}"),
                rank: 0,
                title,
                template_id: tpl_id.clone(),
                issue_code: code,
                severity: sev,
                affected_urls: affected,
                affected_pct_of_template: pct,
                primary_depth_bucket: primary_bucket,
                gsc_clicks_at_risk: clicks_at_risk,
                is_regression,
                proof_kind,
                proof_lines,
                sample_urls,
                sample_page_ids,
                fix_ticket_markdown,
                mcp_prompt,
            });
        }

        // Synthetic root cause for parameter/faceted crawl traps.
        if is_trap && idxs.len() >= 2 {
            let share_pct = (idxs.len() as f32 / total_pages as f32) * 100.0;
            let sample_urls: Vec<String> = idxs.iter().take(5).map(|&i| pages[i].url.clone()).collect();
            let sample_page_ids: Vec<i64> = idxs.iter().take(5).map(|&i| pages[i].id).collect();
            let title = format!("Faceted parameter trap on {tpl_id}");
            root_causes.push(RootCause {
                id: format!("{tpl_id}::crawl_trap"),
                rank: 0,
                title: title.clone(),
                template_id: tpl_id.clone(),
                issue_code: "crawl_trap".into(),
                severity: IssueSeverity::Warning,
                affected_urls: idxs.len(),
                affected_pct_of_template: 100.0,
                primary_depth_bucket: 4,
                gsc_clicks_at_risk: tpl_clicks,
                is_regression: false,
                proof_kind: ProofKind::CrawlTrap,
                proof_lines: vec![
                    format!(
                        "Observed: {} URLs ({share_pct:.0}% of site) generated by query parameters under {tpl_id}.",
                        idxs.len()
                    ),
                    format!("Recommended Weir / robots.txt rule: Disallow: *{weir_pattern}*"),
                    "Action: Drop a Weir on this column to stop crawling this trap on future runs.".into(),
                ],
                sample_urls: sample_urls.clone(),
                sample_page_ids,
                fix_ticket_markdown: format!(
                    "## {title}\n\n- **Volume:** {} URLs ({share_pct:.0}% of crawl)\n- **Suggested rule:** `Disallow: *{weir_pattern}*` or canonicalize to clean base path.",
                    idxs.len()
                ),
                mcp_prompt: format!(
                    "Review faceted crawl trap `{tpl_id}` ({} URLs) in AnchorGenius Crawl run #{run_id} and propose canonical + robots.txt rules.",
                    idxs.len()
                ),
            });
        }

        // Build representative Sample Pages (for 120fps Sample Scrubber).
        let sample_pages = pick_sample_pages(&pages, &idxs);

        let pct_of = |n: usize| (n as f32 / tpl_count as f32) * 100.0;
        let demand_share = if total_gsc_clicks > 0 {
            tpl_clicks as f32 / total_gsc_clicks as f32
        } else {
            idxs.len() as f32 / total_pages as f32
        };

        templates.push(TemplateColumn {
            id: tpl_id.clone(),
            label: tpl_id,
            total_pages: idxs.len(),
            share_of_site: idxs.len() as f32 / total_pages as f32,
            gsc_clicks_28d: tpl_clicks,
            demand_share,
            avg_depth: depth_sum as f32 / tpl_count as f32,
            avg_response_ms: ms_sum / tpl_count as u64,
            avg_word_count: (words_sum / tpl_count as u64) as u32,
            critical_pages,
            warning_pages,
            unlinked_pages,
            primary_depth_bucket,
            is_param_trap: is_trap,
            weir_pattern,
            depth_cells,
            contract: TemplateContract {
                title_ok_pct: pct_of(title_ok),
                h1_ok_pct: pct_of(h1_ok),
                canonical_ok_pct: pct_of(canon_ok),
                meta_desc_ok_pct: pct_of(meta_ok),
                indexable_ok_pct: pct_of(indexable_ok),
                alt_text_ok_pct: pct_of(alt_ok),
                schema_ok_pct: pct_of(schema_ok),
                fast_ok_pct: pct_of(fast_ok),
            },
            anomaly_buckets,
            sample_pages,
        });
    }

    // 3. Build Cloud Cannibalization arcs + Semantic Link Bridges.
    let mut url_to_tpl: HashMap<String, String> = HashMap::with_capacity(pages.len());
    for (idx, p) in pages.iter().enumerate() {
        url_to_tpl.insert(p.url.clone(), page_template[idx].clone());
    }

    let mut cannibalization_arcs: Vec<CannibalizationArc> = Vec::new();
    let mut semantic_bridges: Vec<SemanticBridge> = Vec::new();
    let mut cannib_by_tpl: HashMap<String, (usize, u64, Vec<String>, Vec<i64>)> = HashMap::new();

    for (idx, p) in pages.iter().enumerate() {
        let Some(ov) = &p.overlay else {
            continue;
        };
        let tpl = &page_template[idx];
        let clicks = ov.gsc_clicks_28d.unwrap_or(0);
        if let Some(comp) = &ov.cannibalizing_with {
            let target_tpl = url_to_tpl
                .get(comp)
                .cloned()
                .unwrap_or_else(|| {
                    let (raw, _, _) = classify_url_template(comp);
                    if raw == "__ROOT_SINGLE__" { "CORE (/)".into() } else { raw }
                });
            cannibalization_arcs.push(CannibalizationArc {
                from_template: tpl.clone(),
                to_template: target_tpl,
                source_url: p.url.clone(),
                competing_url: comp.clone(),
                gsc_clicks_28d: clicks,
            });
            let e = cannib_by_tpl
                .entry(tpl.clone())
                .or_insert_with(|| (0, 0, Vec::new(), Vec::new()));
            e.0 += 1;
            e.1 += clicks;
            if e.2.len() < 5 {
                e.2.push(p.url.clone());
                e.3.push(p.id);
            }
        }
        if ov.suggested_section_links > 0 {
            semantic_bridges.push(SemanticBridge {
                target_template: tpl.clone(),
                target_url: p.url.clone(),
                suggested_links: ov.suggested_section_links,
                gsc_clicks_28d: clicks,
            });
        }
    }
    semantic_bridges.sort_by(|a, b| {
        b.suggested_links
            .cmp(&a.suggested_links)
            .then_with(|| b.gsc_clicks_28d.cmp(&a.gsc_clicks_28d))
            .then_with(|| a.target_template.cmp(&b.target_template))
            .then_with(|| a.target_url.cmp(&b.target_url))
    });

    for (tpl_id, (count, clicks, sample_urls, sample_page_ids)) in cannib_by_tpl {
        let tpl_total = templates
            .iter()
            .find(|t| t.id == tpl_id)
            .map(|t| t.total_pages)
            .unwrap_or(count)
            .max(1);
        let pct = (count as f32 / tpl_total as f32) * 100.0;
        let partner = cannibalization_arcs
            .iter()
            .find(|a| a.from_template == tpl_id)
            .map(|a| a.competing_url.clone())
            .unwrap_or_default();
        root_causes.push(RootCause {
            id: format!("{tpl_id}::cannibalization"),
            rank: 0,
            title: format!("Competing pages splitting traffic on {tpl_id}"),
            template_id: tpl_id.clone(),
            issue_code: "cannibalization".into(),
            severity: IssueSeverity::Warning,
            affected_urls: count,
            affected_pct_of_template: pct,
            primary_depth_bucket: 1,
            gsc_clicks_at_risk: clicks,
            is_regression: false,
            proof_kind: ProofKind::Cannibalization,
            proof_lines: vec![
                format!("AnchorGenius Cloud detected {count} page(s) in {tpl_id} competing on shared Search Console queries."),
                format!("Competing partner: {partner}"),
                "Action: Consolidate overlapping intent or point canonical/internal anchors cleanly to the winning URL.".into(),
            ],
            sample_urls,
            sample_page_ids,
            fix_ticket_markdown: format!(
                "## Resolve query cannibalization on {tpl_id}\n\n- **Competing partner:** `{partner}`\n- **28d clicks impacted:** {clicks}"
            ),
            mcp_prompt: format!(
                "Compare competing pages in AnchorGenius Cloud for `{tpl_id}` vs `{partner}` and draft a consolidation plan."
            ),
        });
    }

    // 3b. Sitewide Root-Cause Folding:
    // If the same issue code fires across >= 3 templates AND >= 75% of all crawled pages,
    // fold those repetitive per-template alerts into ONE single Sitewide root cause.
    if templates.len() >= 3 {
        let mut code_groups: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, rc) in root_causes.iter().enumerate() {
            if rc.issue_code != "crawl_trap" && rc.issue_code != "cannibalization" {
                code_groups.entry(rc.issue_code.clone()).or_default().push(i);
            }
        }

        let mut remove_indices: HashSet<usize> = HashSet::new();
        let mut folded_sitewide: Vec<RootCause> = Vec::new();
        for (code, idxs) in code_groups {
            if idxs.len() < 3 {
                continue;
            }
            let total_affected: usize = idxs.iter().map(|&i| root_causes[i].affected_urls).sum();
            let site_pct = (total_affected as f32 / total_pages as f32) * 100.0;
            if site_pct < 75.0 {
                continue;
            }

            let tpl_hit_count = idxs.len();
            let mut min_sev = IssueSeverity::Info;
            let mut total_clicks = 0u64;
            let mut any_regression = false;
            let mut sample_urls: Vec<String> = Vec::new();
            let mut sample_page_ids: Vec<i64> = Vec::new();
            let mut primary_bucket = 1usize;
            let mut max_affected_in_group = 0usize;

            for &i in &idxs {
                let rc = &root_causes[i];
                if rc.severity < min_sev {
                    min_sev = rc.severity;
                }
                total_clicks += rc.gsc_clicks_at_risk;
                any_regression |= rc.is_regression;
                if rc.affected_urls > max_affected_in_group {
                    max_affected_in_group = rc.affected_urls;
                    primary_bucket = rc.primary_depth_bucket;
                }
                for u in &rc.sample_urls {
                    if sample_urls.len() < 5 && !sample_urls.contains(u) {
                        sample_urls.push(u.clone());
                    }
                }
                for &pid in &rc.sample_page_ids {
                    if sample_page_ids.len() < 5 && !sample_page_ids.contains(&pid) {
                        sample_page_ids.push(pid);
                    }
                }
                remove_indices.insert(i);
            }

            let label = human_issue_label(&code);
            let title = format!("Sitewide: {label}");
            let first_url = sample_urls.first().cloned().unwrap_or_default();
            let sample_bullets = sample_urls
                .iter()
                .map(|u| format!("- `{u}`"))
                .collect::<Vec<_>>()
                .join("\n");

            folded_sitewide.push(RootCause {
                id: format!("Sitewide::{code}"),
                rank: 0,
                title: title.clone(),
                template_id: "Sitewide".into(),
                issue_code: code.clone(),
                severity: min_sev,
                affected_urls: total_affected,
                affected_pct_of_template: site_pct,
                primary_depth_bucket: primary_bucket,
                gsc_clicks_at_risk: total_clicks,
                is_regression: any_regression,
                proof_kind: ProofKind::TemplateXRay,
                proof_lines: vec![
                    format!(
                        "Observed: {total_affected} of {total_pages} pages ({site_pct:.0}%) across {tpl_hit_count} templates triggered '{code}'."
                    ),
                    "Likely cause: shared site header, footer, or base layout component (fix once globally).".into(),
                    format!("Example URL: {first_url}"),
                ],
                sample_urls,
                sample_page_ids,
                fix_ticket_markdown: format!(
                    "## {title}\n\n- **Scope:** Sitewide ({total_affected}/{total_pages} pages across {tpl_hit_count} templates)\n- **Issue code:** `{code}`\n\n### Representative URLs\n{sample_bullets}\n\n### Acceptance criteria\nFix once in the shared layout, then run `Verify 5 URLs` in AnchorGenius Crawl."
                ),
                mcp_prompt: format!(
                    "Inspect sitewide `{code}` across {total_affected} pages ({tpl_hit_count} templates) in AnchorGenius Crawl run #{run_id}. Sample URL: {first_url}."
                ),
            });
        }

        if !remove_indices.is_empty() {
            let mut kept = Vec::with_capacity(root_causes.len());
            for (i, rc) in root_causes.into_iter().enumerate() {
                if !remove_indices.contains(&i) {
                    kept.push(rc);
                }
            }
            kept.extend(folded_sitewide);
            root_causes = kept;
        }
    }

    // 4. Rank Root Causes by GSC Clicks at Risk (when synced) or deterministic Blast Radius.
    root_causes.sort_by(|a, b| {
        let score = |c: &RootCause| -> f64 {
            let sev_w = match c.severity {
                IssueSeverity::Critical => 10.0,
                IssueSeverity::Warning => 4.0,
                IssueSeverity::Info => 1.5,
            };
            let reg_w = if c.is_regression { 2.5 } else { 1.0 };
            let depth_w = 1.0 + (5usize.saturating_sub(c.primary_depth_bucket) as f64) * 0.25;
            let click_bonus = if has_cloud_overlays && c.gsc_clicks_at_risk > 0 {
                (c.gsc_clicks_at_risk as f64).sqrt() * 8.0
            } else {
                0.0
            };
            (c.affected_urls as f64) * sev_w * reg_w * depth_w + click_bonus
        };
        score(b)
            .partial_cmp(&score(a))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });
    for (idx, cause) in root_causes.iter_mut().enumerate() {
        cause.rank = idx + 1;
    }

    // 5. Build internal Link Corridors between templates from SQLite `links`.
    let corridors = build_link_corridors(conn, run_id, &pages, &page_template)?;

    // 6. Compute aggregate status counts, outlier lists, deterministic Health Score (0..=100),
    // and ONE plain-English Verdict headline.
    let mut status_2xx = 0usize;
    let mut status_3xx = 0usize;
    let mut status_4xx_5xx = 0usize;
    let mut deep_d4_plus = 0usize;
    let mut slow_over_800ms = 0usize;
    let mut crit_pages_total = 0usize;
    let mut warn_pages_total = 0usize;

    for p in &pages {
        if p.status_code >= 400 {
            status_4xx_5xx += 1;
        } else if p.redirect_hops > 0 || (300..400).contains(&p.status_code) {
            status_3xx += 1;
        } else {
            status_2xx += 1;
        }
        if !p.is_unlinked && p.status_code < 400 && p.depth >= 4 {
            deep_d4_plus += 1;
        }
        if p.response_time_ms >= 800 {
            slow_over_800ms += 1;
        }
        if p.issues.iter().any(|i| i.severity == IssueSeverity::Critical) {
            crit_pages_total += 1;
        } else if p.issues.iter().any(|i| i.severity == IssueSeverity::Warning) {
            warn_pages_total += 1;
        }
    }

    let tp = total_pages.max(1) as f32;
    let mut score = 100.0f32;
    score -= ((status_4xx_5xx as f32 / tp) * 45.0).min(35.0);
    score -= ((crit_pages_total as f32 / tp) * 35.0).min(28.0);
    score -= ((warn_pages_total as f32 / tp) * 20.0).min(16.0);
    score -= ((status_3xx as f32 / tp) * 12.0).min(10.0);
    score -= ((unlinked_total as f32 / tp) * 25.0).min(10.0);
    score -= ((slow_over_800ms as f32 / tp) * 20.0).min(10.0);
    if !root_causes.is_empty() && crit_pages_total == 0 && warn_pages_total == 0 {
        score -= 3.0; // gentle deduction for info-only notices
    }
    let health_score = score.round().clamp(12.0, 100.0) as u8;

    let mut verdict = compose_verdict(
        &root_causes,
        total_symptoms,
        total_pages,
        templates.len(),
        avg_response_ms,
        total_gsc_clicks,
        has_cloud_overlays,
        compare_run_id,
    );
    verdict.health_score = health_score;
    verdict.status_2xx = status_2xx;
    verdict.status_3xx = status_3xx;
    verdict.status_4xx_5xx = status_4xx_5xx;
    verdict.deep_d4_plus = deep_d4_plus;
    verdict.slow_over_800ms = slow_over_800ms;

    // Build real clickable outlier lists for the Overview's Attention & Outliers card.
    let to_summary = |p: &ScanPage, role: &str| sample_page_summary_from_scan(p, role);

    let mut slow_idxs: Vec<usize> = (0..pages.len()).collect();
    slow_idxs.sort_by(|&a, &b| pages[b].response_time_ms.cmp(&pages[a].response_time_ms));
    let slowest_pages: Vec<SamplePageSummary> = slow_idxs
        .into_iter()
        .take(8)
        .map(|i| {
            let p = &pages[i];
            let tag = if p.response_time_ms >= 800 {
                "Slow"
            } else {
                "TTFB"
            };
            to_summary(p, tag)
        })
        .collect();

    let mut deep_idxs: Vec<usize> = (0..pages.len())
        .filter(|&i| pages[i].is_unlinked || pages[i].depth >= 3)
        .collect();
    deep_idxs.sort_by(|&a, &b| {
        pages[b]
            .is_unlinked
            .cmp(&pages[a].is_unlinked)
            .then_with(|| pages[b].depth.cmp(&pages[a].depth))
            .then_with(|| pages[b].response_time_ms.cmp(&pages[a].response_time_ms))
    });
    let deep_or_unlinked_pages: Vec<SamplePageSummary> = deep_idxs
        .into_iter()
        .take(8)
        .map(|i| {
            let p = &pages[i];
            let tag = if p.is_unlinked {
                "Unlinked"
            } else {
                "Deep"
            };
            to_summary(p, tag)
        })
        .collect();

    let mut prob_idxs: Vec<usize> = (0..pages.len())
        .filter(|&i| {
            let p = &pages[i];
            p.status_code >= 400
                || p.redirect_hops >= 2
                || p.issues
                    .iter()
                    .any(|x| x.severity != IssueSeverity::Info)
                || (p.status_code < 400 && p.word_count < 300)
        })
        .collect();
    prob_idxs.sort_by(|&a, &b| {
        let rank_p = |p: &ScanPage| -> u8 {
            if p.status_code >= 500 {
                0
            } else if p.status_code >= 400 {
                1
            } else if p.issues.iter().any(|x| x.severity == IssueSeverity::Critical) {
                2
            } else if p.redirect_hops >= 2 {
                3
            } else if p.issues.iter().any(|x| x.severity == IssueSeverity::Warning) {
                4
            } else {
                5
            }
        };
        rank_p(&pages[a])
            .cmp(&rank_p(&pages[b]))
            .then_with(|| pages[a].word_count.cmp(&pages[b].word_count))
    });
    let problem_pages: Vec<SamplePageSummary> = prob_idxs
        .into_iter()
        .take(8)
        .map(|i| {
            let p = &pages[i];
            let tag = if p.status_code >= 400 {
                "Broken"
            } else if p.redirect_hops >= 2 {
                "Redirect"
            } else if p.issues.iter().any(|x| x.severity == IssueSeverity::Critical) {
                "Critical"
            } else if p.issues.iter().any(|x| x.severity == IssueSeverity::Warning) {
                "Warning"
            } else {
                "Thin"
            };
            to_summary(p, tag)
        })
        .collect();

    let site_pct = |n: usize| (n as f32 / total_pages.max(1) as f32) * 100.0;
    let site_contract = TemplateContract {
        title_ok_pct: site_pct(site_title_ok),
        h1_ok_pct: site_pct(site_h1_ok),
        canonical_ok_pct: site_pct(site_canon_ok),
        meta_desc_ok_pct: site_pct(site_meta_ok),
        indexable_ok_pct: site_pct(site_indexable_ok),
        alt_text_ok_pct: site_pct(site_alt_ok),
        schema_ok_pct: site_pct(site_schema_ok),
        fast_ok_pct: site_pct(site_fast_ok),
    };
    let all_indices: Vec<usize> = (0..pages.len()).collect();
    let site_samples = pick_sample_pages(&pages, &all_indices);

    // 7. Build true BFS depth-to-depth Sankey flow edges (exact spanning-tree mass flow).
    let mut flow_agg: HashMap<(String, usize, String, usize), usize> = HashMap::new();
    for (idx, p) in pages.iter().enumerate() {
        let Some(parent_idx) = p.bfs_parent_idx else {
            continue;
        };
        let parent = &pages[parent_idx];
        let from_b = (parent.depth as usize).min(4);
        let to_b = page_depth_bucket(p);
        if to_b <= from_b {
            continue;
        }
        let from_tpl = page_template[parent_idx].clone();
        let to_tpl = page_template[idx].clone();
        *flow_agg.entry((from_tpl, from_b, to_tpl, to_b)).or_insert(0) += 1;
    }
    let mut depth_flows: Vec<DepthFlowEdge> = flow_agg
        .into_iter()
        .map(|((from_template, from_depth, to_template, to_depth), pages_count)| DepthFlowEdge {
            from_template,
            from_depth,
            to_template,
            to_depth,
            pages_count,
        })
        .collect();
    depth_flows.sort_by(|a, b| {
        a.from_depth
            .cmp(&b.from_depth)
            .then_with(|| a.to_depth.cmp(&b.to_depth))
            .then_with(|| b.pages_count.cmp(&a.pages_count))
            .then_with(|| a.from_template.cmp(&b.from_template))
            .then_with(|| a.to_template.cmp(&b.to_template))
    });

    // 8. Real TTFB latency histogram + p50/p95 & Content Word-Depth breakdown.
    let mut lat_buckets = [0usize; 5];
    let mut ms_vals: Vec<u64> = Vec::with_capacity(pages.len());
    let mut word_vals: Vec<u32> = Vec::with_capacity(pages.len());
    let mut thin_under_300 = 0usize;
    let mut standard_300_1000 = 0usize;
    let mut long_over_1000 = 0usize;

    for p in &pages {
        ms_vals.push(p.response_time_ms);
        let lb = if p.response_time_ms < 100 {
            0
        } else if p.response_time_ms < 200 {
            1
        } else if p.response_time_ms < 400 {
            2
        } else if p.response_time_ms < 800 {
            3
        } else {
            4
        };
        lat_buckets[lb] += 1;

        if p.status_code < 400 {
            word_vals.push(p.word_count);
            if p.word_count < 300 {
                thin_under_300 += 1;
            } else if p.word_count <= 1000 {
                standard_300_1000 += 1;
            } else {
                long_over_1000 += 1;
            }
        }
    }
    ms_vals.sort_unstable();
    word_vals.sort_unstable();
    let pct_val = |arr: &[u64], pct: usize| -> u64 {
        if arr.is_empty() {
            return 0;
        }
        let i = ((arr.len() - 1) * pct) / 100;
        arr[i]
    };
    let latency_histogram = LatencyHistogram {
        buckets: lat_buckets,
        p50_ms: pct_val(&ms_vals, 50),
        p95_ms: pct_val(&ms_vals, 95),
    };
    let median_words = if word_vals.is_empty() {
        0
    } else {
        word_vals[word_vals.len() / 2]
    };
    let word_breakdown = WordDepthBreakdown {
        thin_under_300,
        standard_300_1000,
        long_over_1000,
        median_words,
    };

    Ok(SoundingReport {
        run_id,
        verdict,
        templates,
        corridors,
        root_causes,
        cannibalization_arcs,
        semantic_bridges,
        site_contract,
        site_samples,
        unlinked_total,
        depth_flows,
        latency_histogram,
        word_breakdown,
        slowest_pages,
        deep_or_unlinked_pages,
        problem_pages,
    })
}

fn pick_sample_pages(pages: &[ScanPage], idxs: &[usize]) -> Vec<SamplePageSummary> {
    if idxs.is_empty() {
        return Vec::new();
    }
    let mut picked: Vec<(usize, &str)> = Vec::new();
    let mut seen = HashSet::new();

    let mut push = |idx: usize, role: &'static str| {
        if seen.insert(idx) {
            picked.push((idx, role));
        }
    };

    // First broken/critical page
    if let Some(&i) = idxs.iter().find(|&&i| pages[i].status_code >= 400 || pages[i].issues.iter().any(|x| x.severity == IssueSeverity::Critical)) {
        push(i, "Highest risk");
    }
    // Highest GSC clicks
    if let Some(&i) = idxs
        .iter()
        .filter(|&&i| pages[i].overlay.as_ref().and_then(|o| o.gsc_clicks_28d).unwrap_or(0) > 0)
        .max_by_key(|&&i| pages[i].overlay.as_ref().and_then(|o| o.gsc_clicks_28d).unwrap_or(0))
    {
        push(i, "Top traffic");
    }
    // Deepest page
    if let Some(&i) = idxs.iter().max_by_key(|&&i| pages[i].depth) {
        push(i, "Deepest");
    }
    // Slowest page
    if let Some(&i) = idxs.iter().max_by_key(|&&i| pages[i].response_time_ms) {
        push(i, "Slowest");
    }
    // Median / first remaining
    drop(push);
    for &i in idxs {
        if picked.len() >= 6 {
            break;
        }
        if seen.insert(i) {
            picked.push((i, "Sample"));
        }
    }

    picked
        .into_iter()
        .map(|(i, role)| sample_page_summary_from_scan(&pages[i], role))
        .collect()
}

fn build_link_corridors(
    conn: &Connection,
    run_id: i64,
    pages: &[ScanPage],
    page_template: &[String],
) -> Result<Vec<LinkCorridor>, StoreError> {
    let mut page_id_to_tpl: HashMap<i64, String> = HashMap::with_capacity(pages.len());
    let mut url_to_tpl_and_redir: HashMap<&str, (&str, bool)> = HashMap::with_capacity(pages.len());
    for (idx, p) in pages.iter().enumerate() {
        page_id_to_tpl.insert(p.id, page_template[idx].clone());
        url_to_tpl_and_redir.insert(p.url.as_str(), (page_template[idx].as_str(), p.redirect_hops > 0));
    }

    let mut stmt = conn.prepare(
        "SELECT source_page_id, target_url, anchor_text
         FROM links
         WHERE run_id = ?1 AND is_internal = 1
         ORDER BY id ASC",
    )?;
    let mut agg: HashMap<(String, String), (usize, String, bool)> = HashMap::new();
    let rows = stmt.query_map(params![run_id], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    })?;

    for row in rows {
        let (src_id, tgt_url, anchor) = row?;
        let Some(from_tpl) = page_id_to_tpl.get(&src_id) else {
            continue;
        };
        let (to_tpl, is_redir) = match url_to_tpl_and_redir.get(tgt_url.as_str()) {
            Some((t, r)) => ((*t).to_owned(), *r),
            None => continue,
        };
        if *from_tpl == to_tpl {
            continue;
        }
        let entry = agg
            .entry((from_tpl.clone(), to_tpl))
            .or_insert_with(|| (0, String::new(), false));
        entry.0 += 1;
        if entry.1.is_empty() && !anchor.trim().is_empty() {
            entry.1 = anchor.trim().to_owned();
        }
        if is_redir {
            entry.2 = true;
        }
    }

    let mut corridors: Vec<LinkCorridor> = agg
        .into_iter()
        .map(|((from_template, to_template), (link_count, sample_anchor, has_redirects))| {
            LinkCorridor {
                from_template,
                to_template,
                link_count,
                sample_anchor: if sample_anchor.is_empty() {
                    "(link)".into()
                } else {
                    sample_anchor
                },
                has_redirects,
            }
        })
        .collect();
    corridors.sort_by(|a, b| {
        b.link_count
            .cmp(&a.link_count)
            .then_with(|| a.from_template.cmp(&b.from_template))
            .then_with(|| a.to_template.cmp(&b.to_template))
    });
    corridors.truncate(18);
    Ok(corridors)
}

#[allow(clippy::too_many_arguments)]
fn compose_verdict(
    causes: &[RootCause],
    total_symptoms: usize,
    total_pages: usize,
    total_templates: usize,
    avg_response_ms: u64,
    total_gsc_clicks: u64,
    has_cloud_overlays: bool,
    compare_run_id: Option<i64>,
) -> VerdictSummary {
    let Some(top) = causes.first() else {
        return VerdictSummary {
            tone: VerdictTone::Healthy,
            headline: format!(
                "Clean crawl across {total_pages} pages and {total_templates} templates."
            ),
            detail: format!("Avg response {avg_response_ms} ms. Zero technical issues detected."),
            total_symptoms: 0,
            compressed_causes: 0,
            total_pages,
            total_templates,
            avg_response_ms,
            total_gsc_clicks,
            has_cloud_overlays,
            compare_run_id,
            ..Default::default()
        };
    };

    let tone = match top.severity {
        IssueSeverity::Critical => VerdictTone::AtRisk,
        IssueSeverity::Warning => VerdictTone::Caution,
        IssueSeverity::Info => VerdictTone::Healthy,
    };

    let click_suffix = if has_cloud_overlays && top.gsc_clicks_at_risk > 0 {
        format!(" ({} clicks/28d at risk)", top.gsc_clicks_at_risk)
    } else {
        String::new()
    };

    let headline = if top.severity == IssueSeverity::Info {
        if top.template_id == "Sitewide" {
            format!(
                "Healthy across {total_pages} pages and {total_templates} templates. 1 sitewide notice ({}).",
                human_issue_label(&top.issue_code).to_lowercase()
            )
        } else {
            format!(
                "Healthy across {total_pages} pages and {total_templates} templates. Minor notice: {}.",
                top.title
            )
        }
    } else if top.is_regression {
        format!(
            "Regression: {} hits {} pages since Run #{}{click_suffix}.",
            top.title,
            top.affected_urls,
            compare_run_id.unwrap_or(0)
        )
    } else if top.template_id == "Sitewide" {
        format!(
            "{} affects {} pages ({:.0}% of site){click_suffix}.",
            top.title, top.affected_urls, top.affected_pct_of_template
        )
    } else {
        format!(
            "{} affects {} pages ({:.0}% of {}){click_suffix}.",
            top.title, top.affected_urls, top.affected_pct_of_template, top.template_id
        )
    };

    let detail = format!(
        "{total_symptoms} symptoms compressed into {} root causes across {total_templates} templates ({total_pages} URLs, avg {avg_response_ms} ms).",
        causes.len()
    );

    VerdictSummary {
        tone,
        headline,
        detail,
        total_symptoms,
        compressed_causes: causes.len(),
        total_pages,
        total_templates,
        avg_response_ms,
        total_gsc_clicks,
        has_cloud_overlays,
        compare_run_id,
        ..Default::default()
    }
}

pub fn build_run_silhouettes(conn: &Connection) -> Result<Vec<RunSilhouette>, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT id, start_url, status, started_at_unix_ms, finished_at_unix_ms
         FROM crawl_runs ORDER BY id DESC LIMIT 12",
    )?;
    let runs = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut out = Vec::with_capacity(runs.len());
    for (run_id, start_url, status, started_at_unix_ms, finished_at_unix_ms) in runs {
        let mut p_stmt = conn.prepare(
            "SELECT url, status_code, response_time_ms FROM pages WHERE run_id = ?1",
        )?;
        let rows = p_stmt
            .query_map(params![run_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as u16,
                    r.get::<_, i64>(2)?.max(0) as u64,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let total = rows.len();
        let error_pages = rows.iter().filter(|(_, s, _)| *s >= 400).count();
        let avg_response_ms = if total > 0 {
            rows.iter().map(|(_, _, ms)| *ms).sum::<u64>() / total as u64
        } else {
            0
        };
        let mut counts: HashMap<String, (usize, bool)> = HashMap::new();
        for (url, status_code, _) in &rows {
            let (raw, _, _) = classify_url_template(url);
            let k = if raw == "__ROOT_SINGLE__" { "CORE (/)".into() } else { raw };
            let e = counts.entry(k).or_insert((0, false));
            e.0 += 1;
            if *status_code >= 400 {
                e.1 = true;
            }
        }
        let mut bars: Vec<(String, f32, bool)> = counts
            .into_iter()
            .map(|(k, (c, has_err))| (k, if total > 0 { c as f32 / total as f32 } else { 0.0 }, has_err))
            .collect();
        bars.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        bars.truncate(5);
        out.push(RunSilhouette {
            run_id,
            start_url,
            status,
            started_at_unix_ms,
            finished_at_unix_ms,
            total_pages: total,
            error_pages,
            avg_response_ms,
            pages_delta: None,
            errors_delta: None,
            template_bars: bars,
        });
    }

    // Populate run-to-run deltas against the previous crawl of the same start_url.
    for i in 0..out.len() {
        let cur_url = out[i].start_url.trim_end_matches('/').to_ascii_lowercase();
        let prev_stats = out[(i + 1)..]
            .iter()
            .find(|r| r.start_url.trim_end_matches('/').to_ascii_lowercase() == cur_url)
            .map(|r| (r.total_pages, r.error_pages));
        if let Some((prev_pages, prev_errors)) = prev_stats {
            out[i].pages_delta = Some(out[i].total_pages as isize - prev_pages as isize);
            out[i].errors_delta = Some(out[i].error_pages as isize - prev_errors as isize);
        }
    }

    Ok(out)
}

/// Real BFS shortest crawl path from Depth 0 homepage to `target_page_id`.
pub fn shortest_path_from_root(
    conn: &Connection,
    run_id: i64,
    target_page_id: i64,
) -> Result<Vec<PathHop>, StoreError> {
    let mut p_stmt = conn.prepare(
        "SELECT id, url, status_code, depth FROM pages WHERE run_id = ?1",
    )?;
    let mut by_id: HashMap<i64, (String, u16, u32)> = HashMap::new();
    let mut by_url: HashMap<String, i64> = HashMap::new();
    let mut roots: Vec<i64> = Vec::new();
    let rows = p_stmt.query_map(params![run_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)? as u16,
            r.get::<_, i64>(3)? as u32,
        ))
    })?;
    for row in rows {
        let (id, url, status, depth) = row?;
        if depth == 0 {
            roots.push(id);
        }
        by_url.insert(url.clone(), id);
        by_id.insert(id, (url, status, depth));
    }

    if !by_id.contains_key(&target_page_id) {
        return Ok(Vec::new());
    }
    if roots.contains(&target_page_id) {
        let (url, status, depth) = &by_id[&target_page_id];
        return Ok(vec![PathHop {
            page_id: Some(target_page_id),
            url: url.clone(),
            anchor_text: "Start URL (D0)".into(),
            status_code: *status,
            depth: *depth,
        }]);
    }

    let mut l_stmt = conn.prepare(
        "SELECT source_page_id, target_url, anchor_text FROM links WHERE run_id = ?1 AND is_internal = 1",
    )?;
    let mut adj: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
    let l_rows = l_stmt.query_map(params![run_id], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    })?;
    for row in l_rows {
        let (src, tgt_url, anchor) = row?;
        if let Some(&tgt_id) = by_url.get(&tgt_url) {
            adj.entry(src).or_default().push((tgt_id, anchor));
        }
    }

    let mut visited = HashSet::new();
    let mut parent: HashMap<i64, (i64, String)> = HashMap::new();
    let mut queue = VecDeque::new();
    for r in roots {
        if visited.insert(r) {
            queue.push_back(r);
        }
    }

    let mut found = false;
    while let Some(curr) = queue.pop_front() {
        if curr == target_page_id {
            found = true;
            break;
        }
        if let Some(neighbors) = adj.get(&curr) {
            for (next, anchor) in neighbors {
                if visited.insert(*next) {
                    parent.insert(*next, (curr, anchor.clone()));
                    queue.push_back(*next);
                }
            }
        }
    }

    if !found {
        let (url, status, depth) = &by_id[&target_page_id];
        return Ok(vec![PathHop {
            page_id: Some(target_page_id),
            url: url.clone(),
            anchor_text: "Discovered via sitemap or orphan".into(),
            status_code: *status,
            depth: *depth,
        }]);
    }

    let mut chain = Vec::new();
    let mut cur = target_page_id;
    loop {
        let (url, status, depth) = &by_id[&cur];
        let anchor = parent
            .get(&cur)
            .map(|(_, a)| if a.trim().is_empty() { "(link)".into() } else { a.clone() })
            .unwrap_or_else(|| "Start URL (D0)".into());
        chain.push(PathHop {
            page_id: Some(cur),
            url: url.clone(),
            anchor_text: anchor,
            status_code: *status,
            depth: *depth,
        });
        if let Some((prev, _)) = parent.get(&cur) {
            cur = *prev;
        } else {
            break;
        }
    }
    chain.reverse();
    Ok(chain)
}

/// Real BFS "What-If" link bridge simulation: link from shallowest hub in `from_template` to `to_template`.
pub fn simulate_link_bridge(
    conn: &Connection,
    run_id: i64,
    from_template: &str,
    to_template: &str,
) -> Result<BridgeSimulation, StoreError> {
    let pages = load_scan_pages(conn, run_id)?;
    let assignment = assign_templates_for_urls(pages.iter().map(|p| p.url.as_str()));

    let mut from_min_depth = u32::MAX;
    let mut target_depths: Vec<u32> = Vec::new();

    for (idx, p) in pages.iter().enumerate() {
        if assignment.page_matches_template(idx, &p.url, from_template) {
            from_min_depth = from_min_depth.min(p.depth);
        }
        if assignment.page_matches_template(idx, &p.url, to_template) {
            target_depths.push(p.depth);
        }
    }

    if target_depths.is_empty() || from_min_depth == u32::MAX {
        return Ok(BridgeSimulation {
            from_template: from_template.to_owned(),
            to_template: to_template.to_owned(),
            pages_lifted: 0,
            old_avg_depth: 0.0,
            new_avg_depth: 0.0,
        });
    }

    let bridged_depth = from_min_depth.saturating_add(1);
    let old_sum: u64 = target_depths.iter().map(|&d| u64::from(d)).sum();
    let mut new_sum = 0u64;
    let mut lifted = 0usize;
    for &d in &target_depths {
        if d > bridged_depth {
            lifted += 1;
            new_sum += u64::from(bridged_depth);
        } else {
            new_sum += u64::from(d);
        }
    }
    let count = target_depths.len() as f32;
    Ok(BridgeSimulation {
        from_template: from_template.to_owned(),
        to_template: to_template.to_owned(),
        pages_lifted: lifted,
        old_avg_depth: old_sum as f32 / count,
        new_avg_depth: new_sum as f32 / count,
    })
}

fn compare_scan_page_priority(a: &ScanPage, b: &ScanPage) -> std::cmp::Ordering {
    b.issues
        .len()
        .cmp(&a.issues.len())
        .then_with(|| b.response_time_ms.cmp(&a.response_time_ms))
        .then_with(|| a.url.cmp(&b.url))
}

fn sample_page_summary_from_scan(p: &ScanPage, role_tag: &str) -> SamplePageSummary {
    SamplePageSummary {
        page_id: p.id,
        url: p.url.clone(),
        status_code: p.status_code,
        depth: p.depth,
        title: p.title.clone(),
        h1: p.h1.clone(),
        canonical_url: p.canonical_url.clone(),
        word_count: p.word_count,
        response_time_ms: p.response_time_ms,
        redirect_hops: p.redirect_hops,
        issues_count: p.issues.len(),
        critical_count: p.critical_count(),
        gsc_clicks_28d: p.overlay.as_ref().and_then(|o| o.gsc_clicks_28d),
        role_tag: role_tag.to_owned(),
    }
}

/// List pages grouped across all 6 BFS click-depth buckets (`0..=3` = D0..D3, `4` = D4+,
/// `5` = SHELF for unlinked or 4xx/5xx pages) in a single DB scan and BFS pass.
///
/// Uses the exact same `apply_true_bfs_depths`, template assignment, and priority ordering as
/// `list_pages_for_depth_bucket` and `build_sounding_report`.
pub fn list_pages_by_depth_buckets(
    conn: &Connection,
    run_id: i64,
    template_id: Option<&str>,
    per_bucket_limit: usize,
) -> Result<[Vec<SamplePageSummary>; 6], StoreError> {
    let mut out: [Vec<SamplePageSummary>; 6] = std::array::from_fn(|_| Vec::new());
    if per_bucket_limit == 0 {
        return Ok(out);
    }
    let mut pages = load_scan_pages(conn, run_id)?;
    if pages.is_empty() {
        return Ok(out);
    }
    apply_true_bfs_depths(conn, run_id, &mut pages)?;

    let assignment = assign_templates_for_urls(pages.iter().map(|p| p.url.as_str()));
    let tpl_filter = template_id
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != "Sitewide");

    let mut bucket_indices: [Vec<usize>; 6] = std::array::from_fn(|_| Vec::new());
    for (idx, p) in pages.iter().enumerate() {
        if let Some(tpl) = tpl_filter
            && !assignment.page_matches_template(idx, &p.url, tpl)
        {
            continue;
        }
        let bucket = page_depth_bucket(p).min(5);
        bucket_indices[bucket].push(idx);
    }

    for (bucket, indices) in bucket_indices.iter_mut().enumerate() {
        indices.sort_by(|&a, &b| compare_scan_page_priority(&pages[a], &pages[b]));
        indices.truncate(per_bucket_limit);
        out[bucket] = indices
            .iter()
            .map(|&idx| sample_page_summary_from_scan(&pages[idx], &assignment.page_template[idx]))
            .collect();
    }

    Ok(out)
}

/// List pages belonging to an exact BFS click-depth bucket (`0..=3` = D0..D3, `4` = D4+,
/// `5` = SHELF for unlinked or 4xx/5xx pages) and optional template ID.
///
/// Uses the exact same `apply_true_bfs_depths` and template assignment as `build_sounding_report`
/// so bucket counts and membership match the Architecture chart 100% identically.
pub fn list_pages_for_depth_bucket(
    conn: &Connection,
    run_id: i64,
    depth_bucket: Option<usize>,
    template_id: Option<&str>,
    limit: usize,
) -> Result<Vec<SamplePageSummary>, StoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut pages = load_scan_pages(conn, run_id)?;
    if pages.is_empty() {
        return Ok(Vec::new());
    }
    apply_true_bfs_depths(conn, run_id, &mut pages)?;

    let assignment = assign_templates_for_urls(pages.iter().map(|p| p.url.as_str()));
    let tpl_filter = template_id
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != "Sitewide");

    let mut matched: Vec<usize> = (0..pages.len())
        .filter(|&idx| {
            let p = &pages[idx];
            if let Some(target_bucket) = depth_bucket
                && page_depth_bucket(p) != target_bucket
            {
                return false;
            }
            if let Some(tpl) = tpl_filter
                && !assignment.page_matches_template(idx, &p.url, tpl)
            {
                return false;
            }
            true
        })
        .collect();

    matched.sort_by(|&a, &b| compare_scan_page_priority(&pages[a], &pages[b]));
    matched.truncate(limit);

    Ok(matched
        .into_iter()
        .map(|idx| sample_page_summary_from_scan(&pages[idx], &assignment.page_template[idx]))
        .collect())
}

struct CorridorPageRow {
    id: i64,
    url: String,
    final_url: String,
    status_code: i64,
    redirect_hops: i64,
    redirect_chain_json: String,
}

/// List internal links flowing from `from_template` to `to_template` in `run_id`, resolving
/// `target_page_id` and `target_status` from `pages` (and `link_probes` when uncrawled).
///
/// Prioritizes broken and redirected editorial links first, then editorial links before
/// boilerplate landmark links, up to `limit` rows.
pub fn list_corridor_links(
    conn: &Connection,
    run_id: i64,
    from_template: &str,
    to_template: &str,
    limit: usize,
) -> Result<Vec<CorridorLinkSample>, StoreError> {
    let from_tpl = from_template.trim();
    let to_tpl = to_template.trim();
    if limit == 0 || from_tpl.is_empty() || to_tpl.is_empty() {
        return Ok(Vec::new());
    }

    let mut page_stmt = conn.prepare(
        "SELECT id, url, final_url, status_code, redirect_hops, redirect_chain_json
         FROM pages
         WHERE run_id = ?1
         ORDER BY id ASC",
    )?;
    let pages = page_stmt
        .query_map(params![run_id], |r| {
            Ok(CorridorPageRow {
                id: r.get(0)?,
                url: r.get(1)?,
                final_url: r.get(2)?,
                status_code: r.get(3)?,
                redirect_hops: r.get(4)?,
                redirect_chain_json: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    if pages.is_empty() {
        return Ok(Vec::new());
    }

    let assignment = assign_templates_for_urls(pages.iter().map(|p| p.url.as_str()));

    let mut page_id_to_idx: HashMap<i64, usize> = HashMap::with_capacity(pages.len());
    let mut url_to_idx: HashMap<&str, usize> = HashMap::with_capacity(pages.len());
    let mut norm_url_to_idx: HashMap<String, usize> = HashMap::with_capacity(pages.len());
    let mut final_url_to_idx: HashMap<&str, usize> = HashMap::with_capacity(pages.len());
    let mut norm_final_url_to_idx: HashMap<String, usize> = HashMap::with_capacity(pages.len());

    for (idx, p) in pages.iter().enumerate() {
        page_id_to_idx.insert(p.id, idx);
        url_to_idx.entry(p.url.as_str()).or_insert(idx);
        norm_url_to_idx
            .entry(p.url.trim_end_matches('/').to_owned())
            .or_insert(idx);
        final_url_to_idx.entry(p.final_url.as_str()).or_insert(idx);
        norm_final_url_to_idx
            .entry(p.final_url.trim_end_matches('/').to_owned())
            .or_insert(idx);
    }

    let mut probe_stmt = conn.prepare(
        "SELECT url, status_code, initial_status_code, redirect_hops, final_url, error_message
         FROM link_probes
         WHERE run_id = ?1
         ORDER BY id DESC",
    )?;
    let mut probe_by_url: HashMap<String, crate::LinkStatusInfo> = HashMap::new();
    let mut probe_by_norm: HashMap<String, crate::LinkStatusInfo> = HashMap::new();
    let probe_rows = probe_stmt.query_map(params![run_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, Option<i64>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    for row in probe_rows {
        let (url, code, init_code, hops, final_url, err_msg) = row?;
        let trimmed = url.trim().to_owned();
        let norm = trimmed.trim_end_matches('/').to_owned();
        let info = crate::status_from_probe_row(
            code,
            init_code,
            hops,
            final_url,
            err_msg,
            crate::LinkStatusSource::HeadProbe,
        );
        probe_by_url.entry(trimmed).or_insert_with(|| info.clone());
        probe_by_norm.entry(norm).or_insert(info);
    }

    let mut link_stmt = conn.prepare(
        "SELECT source_page_id, source_url, target_url, anchor_text, in_boilerplate_landmark
         FROM links
         WHERE run_id = ?1 AND is_internal = 1",
    )?;
    let link_rows = link_stmt.query_map(params![run_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)? != 0,
        ))
    })?;

    let mut samples = Vec::new();
    for row in link_rows {
        let (source_page_id, link_source_url, target_url, anchor_text, in_boilerplate_landmark) =
            row?;

        let source_url = if let Some(&src_idx) = page_id_to_idx.get(&source_page_id) {
            if !assignment.page_matches_template(src_idx, &pages[src_idx].url, from_tpl) {
                continue;
            }
            pages[src_idx].url.clone()
        } else {
            if !assignment.uncrawled_url_matches_template(&link_source_url, from_tpl) {
                continue;
            }
            link_source_url
        };

        let trimmed_tgt = target_url.trim();
        if trimmed_tgt.is_empty() {
            continue;
        }
        let norm_tgt = trimmed_tgt.trim_end_matches('/');

        let matched_target = url_to_idx
            .get(trimmed_tgt)
            .copied()
            .map(|idx| (idx, true))
            .or_else(|| norm_url_to_idx.get(norm_tgt).copied().map(|idx| (idx, true)))
            .or_else(|| {
                final_url_to_idx
                    .get(trimmed_tgt)
                    .copied()
                    .map(|idx| (idx, false))
            })
            .or_else(|| {
                norm_final_url_to_idx
                    .get(norm_tgt)
                    .copied()
                    .map(|idx| (idx, false))
            });

        let (target_page_id, target_status) = if let Some((tgt_idx, matched_by_url)) =
            matched_target
        {
            let tp = &pages[tgt_idx];
            let target_matches = if matched_by_url {
                assignment.page_matches_template(tgt_idx, &tp.url, to_tpl)
            } else {
                assignment.uncrawled_url_matches_template(trimmed_tgt, to_tpl)
            };
            if !target_matches {
                continue;
            }
            let status = crate::status_from_page_row(
                tp.status_code,
                tp.redirect_hops,
                &tp.redirect_chain_json,
                &tp.url,
                &tp.final_url,
                matched_by_url,
                crate::LinkStatusSource::CrawledRun,
            );
            (Some(tp.id), status)
        } else {
            if !assignment.uncrawled_url_matches_template(trimmed_tgt, to_tpl) {
                continue;
            }
            let status = probe_by_url
                .get(trimmed_tgt)
                .or_else(|| probe_by_norm.get(norm_tgt))
                .cloned()
                .unwrap_or_default();
            (None, status)
        };

        samples.push(CorridorLinkSample {
            source_page_id,
            source_url,
            target_url,
            target_page_id,
            anchor_text,
            in_boilerplate_landmark,
            target_status,
        });
    }

    samples.sort_by(|a, b| {
        let rank = |s: &CorridorLinkSample| -> u8 {
            if s.target_status.is_broken() {
                if s.in_boilerplate_landmark { 1 } else { 0 }
            } else if s.target_status.is_redirect() {
                if s.in_boilerplate_landmark { 3 } else { 2 }
            } else if !s.in_boilerplate_landmark {
                if !s.target_status.is_known() { 4 } else { 5 }
            } else if !s.target_status.is_known() {
                6
            } else {
                7
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.source_url.cmp(&b.source_url))
            .then_with(|| a.target_url.cmp(&b.target_url))
            .then_with(|| a.anchor_text.cmp(&b.anchor_text))
            .then_with(|| a.source_page_id.cmp(&b.source_page_id))
    });
    samples.truncate(limit);
    Ok(samples)
}
