use std::collections::{HashMap, HashSet};
use std::io;
use std::path::PathBuf;

use crawl_engine::{
    ContentAnalysis, ContentLintSeverity, IssueSeverity, RichResultEligibility, SchemaEntityStatus,
    SchemaSeverity, StructuredDataAnalysis, TemplateContentBlueprint, TemplateSchemaBlueprint,
};
use crawl_export::{
    BarChartBucket, BarChartSpec, CellValue, ExportFormat, ExportSheet, ReportDocument,
    ReportFinding, ReportKpi, ReportScope, ReportSection, ReportTableSpec, ReportTone,
    StackedBarChartSpec, StackedBarSeries,
};
use crawl_store::{
    CorridorLinkSample, CrawlStore, DEPTH_LABELS, LinkStatusInfo, OutliersKind, PageHistoryReport,
    PageInspectorData, PageQuery, PageRow, RootCause, SamplePageSummary, SortColumn,
    SoundingReport, StatusFilter, TemplateColumn, VerdictTone, format_unix_ms_short,
    human_issue_label,
};
use serde::{Deserialize, Serialize};

use crate::digest::{CheckStatus, PageDigest};
use crate::workspace::{short_host_label, short_url_path};
use crate::AppError;

const MAX_EXPORT_ROWS: usize = 10_000;
/// Maximum rows exported by `ChartExportKind::UrlLedger`, matching the UI Scoped URL Ledger cap.
pub const LEDGER_EXPORT_LIMIT: usize = 25_000;
const REPORT_URL_TABLE_LIMIT: usize = 500;
const STACKED_TOP_TEMPLATES: usize = 6;

const INKWAKE_SERIES_PALETTE: [&str; 7] = [
    "#0B1F3A", "#1F5E8C", "#1B7A58", "#E8B04B", "#C2412D", "#6C5CE7", "#7D8B99",
];

const LATENCY_BUCKET_LABELS: [&str; 5] = ["<100ms", "100-200ms", "200-400ms", "400-800ms", "800ms+"];
const LATENCY_BUCKET_COLORS: [&str; 5] = ["#1B7A58", "#1F5E8C", "#7FA8C9", "#E8B04B", "#C2412D"];

const WORD_BUCKET_LABELS: [&str; 3] = ["Thin (<300w)", "Standard (300-1000w)", "Long (1000w+)"];
const WORD_BUCKET_COLORS: [&str; 3] = ["#E8B04B", "#1F5E8C", "#1B7A58"];

const DEPTH_BUCKET_COLORS: [&str; 6] = [
    "#0B1F3A", "#1F5E8C", "#1B7A58", "#7FA8C9", "#E8B04B", "#C2412D",
];

/// Dataset selector for tabular chart and table exports (CSV, XLSX, TXT, JSON, HTML, PDF).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChartExportKind {
    ClickDepth,
    Templates,
    RootCauses,
    OutliersSlow,
    OutliersDeep,
    OutliersIssues,
    OutliersBroken,
    OutliersRedirects,
    OutliersThin,
    OutliersMissingAlt,
    LatencyHistogram,
    ContentDepth,
    LinkCorridors,
    CorridorLinks {
        from_template: String,
        to_template: String,
    },
    DepthBucketPages {
        depth_bucket: Option<usize>,
        template_id: Option<String>,
    },
    UrlLedger {
        template_scope: Option<String>,
        issue_scope: Option<String>,
        #[serde(default)]
        status_filter: StatusFilter,
        #[serde(default)]
        search: Option<String>,
        #[serde(default)]
        min_ttfb_ms: Option<u64>,
        #[serde(default)]
        max_ttfb_ms: Option<u64>,
    },
    TemplateContentBlueprint {
        template_id: String,
    },
    TemplateContentOutliers {
        template_id: String,
    },
    TemplateSchemaBlueprint {
        template_id: String,
    },
    TemplateSchemaOutliers {
        template_id: String,
    },
    PageCallouts {
        page_id: i64,
    },
    PageContentSections {
        page_id: i64,
    },
    PageEditorialLinks {
        page_id: i64,
    },
    PageContentLints {
        page_id: i64,
    },
    PageTopTerms {
        page_id: i64,
    },
    PageRichResults {
        page_id: i64,
    },
    PageSchemaFindings {
        page_id: i64,
    },
    PageSchemaEntities {
        page_id: i64,
    },
    PageDiscovery {
        page_id: i64,
    },
    PageInlinks {
        page_id: i64,
    },
    PageOutlinks {
        page_id: i64,
    },
    PageHistory {
        page_id: i64,
    },
}

impl ChartExportKind {
    /// Clean lowercase ASCII filename slug suitable for default export filenames.
    #[must_use]
    pub fn suggested_slug(&self) -> String {
        match self {
            Self::ClickDepth => "click-depth".to_string(),
            Self::Templates => "templates".to_string(),
            Self::RootCauses => "root-causes".to_string(),
            Self::OutliersSlow => "slow-pages".to_string(),
            Self::OutliersDeep => "deep-pages".to_string(),
            Self::OutliersIssues => "problem-pages".to_string(),
            Self::OutliersBroken => "broken-pages".to_string(),
            Self::OutliersRedirects => "redirect-pages".to_string(),
            Self::OutliersThin => "thin-pages".to_string(),
            Self::OutliersMissingAlt => "missing-alt-pages".to_string(),
            Self::LatencyHistogram => "ttfb-latency".to_string(),
            Self::ContentDepth => "content-depth".to_string(),
            Self::LinkCorridors => "link-corridors".to_string(),
            Self::CorridorLinks {
                from_template,
                to_template,
            } => format!(
                "corridor-{}-to-{}",
                slugify_segment(from_template),
                slugify_segment(to_template)
            ),
            Self::DepthBucketPages {
                depth_bucket,
                template_id,
            } => {
                let mut parts = vec!["depth".to_string()];
                if let Some(bucket) = depth_bucket {
                    parts.push(slugify_segment(depth_bucket_label(*bucket)));
                } else {
                    parts.push("pages".to_string());
                }
                if let Some(tpl) = template_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    parts.push(slugify_segment(tpl));
                }
                parts.join("-")
            }
            Self::UrlLedger {
                template_scope,
                issue_scope,
                status_filter,
                min_ttfb_ms,
                max_ttfb_ms,
                ..
            } => {
                let mut parts = vec!["url-ledger".to_string()];
                if let Some(tpl) = template_scope
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    parts.push(slugify_segment(tpl));
                }
                if let Some(issue) = issue_scope
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    parts.push(slugify_segment(issue));
                }
                if let Some(slug) = status_filter_slug(*status_filter) {
                    parts.push(slug.to_string());
                }
                if let Some(ttfb) = crawl_store::format_ttfb_range(*min_ttfb_ms, *max_ttfb_ms) {
                    parts.push(format!("ttfb-{}", slugify_segment(&ttfb)));
                }
                parts.join("-")
            }
            Self::TemplateContentBlueprint { template_id } => {
                format!("content-blueprint-{}", slugify_segment(template_id))
            }
            Self::TemplateContentOutliers { template_id } => {
                format!("content-outliers-{}", slugify_segment(template_id))
            }
            Self::TemplateSchemaBlueprint { template_id } => {
                format!("schema-blueprint-{}", slugify_segment(template_id))
            }
            Self::TemplateSchemaOutliers { template_id } => {
                format!("schema-outliers-{}", slugify_segment(template_id))
            }
            Self::PageCallouts { .. } => "page-callouts".to_string(),
            Self::PageContentSections { .. } => "content-sections".to_string(),
            Self::PageEditorialLinks { .. } => "editorial-links".to_string(),
            Self::PageContentLints { .. } => "content-lints".to_string(),
            Self::PageTopTerms { .. } => "top-terms".to_string(),
            Self::PageRichResults { .. } => "rich-results".to_string(),
            Self::PageSchemaFindings { .. } => "schema-findings".to_string(),
            Self::PageSchemaEntities { .. } => "schema-entities".to_string(),
            Self::PageDiscovery { .. } => "page-discovery".to_string(),
            Self::PageInlinks { .. } => "incoming-links".to_string(),
            Self::PageOutlinks { .. } => "outgoing-links".to_string(),
            Self::PageHistory { .. } => "crawl-history".to_string(),
        }
    }

    /// Human-readable display label for titles, menus, and export summaries.
    #[must_use]
    pub fn display_label(&self) -> String {
        match self {
            Self::ClickDepth => "Click Depth Architecture".to_string(),
            Self::Templates => "URL Templates".to_string(),
            Self::RootCauses => "Root Causes".to_string(),
            Self::OutliersSlow => "Slowest Pages (TTFB)".to_string(),
            Self::OutliersDeep => "Deep & Unlinked Pages".to_string(),
            Self::OutliersIssues => "Pages With Issues".to_string(),
            Self::OutliersBroken => "Broken Pages (4xx-5xx)".to_string(),
            Self::OutliersRedirects => "Redirected Pages (3xx)".to_string(),
            Self::OutliersThin => "Thin Content Pages (<=300w)".to_string(),
            Self::OutliersMissingAlt => "Missing Alt Text Pages".to_string(),
            Self::LatencyHistogram => "TTFB Latency Distribution".to_string(),
            Self::ContentDepth => "Content Word Depth".to_string(),
            Self::LinkCorridors => "Internal Link Corridors".to_string(),
            Self::CorridorLinks {
                from_template,
                to_template,
            } => format!("Corridor Links: {from_template} -> {to_template}"),
            Self::DepthBucketPages {
                depth_bucket,
                template_id,
            } => {
                let bucket_part = depth_bucket
                    .map(depth_bucket_label)
                    .unwrap_or("All Depths");
                match template_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(tpl) => format!("Depth Bucket {bucket_part} ({tpl})"),
                    None => format!("Depth Bucket {bucket_part} Pages"),
                }
            }
            Self::UrlLedger {
                template_scope,
                issue_scope,
                status_filter,
                search,
                min_ttfb_ms,
                max_ttfb_ms,
            } => {
                let mut scopes = Vec::new();
                if let Some(tpl) = template_scope
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    scopes.push(tpl.to_string());
                }
                if let Some(issue) = issue_scope
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    scopes.push(human_issue_label(issue));
                }
                if let Some(lbl) = status_filter_label(*status_filter) {
                    scopes.push(lbl.to_string());
                }
                if let Some(ttfb) = crawl_store::format_ttfb_range(*min_ttfb_ms, *max_ttfb_ms) {
                    scopes.push(format!("TTFB {ttfb}"));
                }
                if let Some(q) = search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    scopes.push(format!("\"{q}\""));
                }
                if scopes.is_empty() {
                    "URL Ledger".to_string()
                } else {
                    format!("URL Ledger ({})", scopes.join(" · "))
                }
            }
            Self::TemplateContentBlueprint { template_id } => {
                format!("Content Blueprint: {template_id}")
            }
            Self::TemplateContentOutliers { template_id } => {
                format!("Content Outliers: {template_id}")
            }
            Self::TemplateSchemaBlueprint { template_id } => {
                format!("Schema Blueprint: {template_id}")
            }
            Self::TemplateSchemaOutliers { template_id } => {
                format!("Schema Outliers: {template_id}")
            }
            Self::PageCallouts { .. } => "Page Audit Callouts".to_string(),
            Self::PageContentSections { .. } => "Page Content Sections".to_string(),
            Self::PageEditorialLinks { .. } => "Editorial Body Links".to_string(),
            Self::PageContentLints { .. } => "Content Structure Lints".to_string(),
            Self::PageTopTerms { .. } => "Top Content Terms".to_string(),
            Self::PageRichResults { .. } => "Rich Result Eligibility".to_string(),
            Self::PageSchemaFindings { .. } => "Schema & Parity Findings".to_string(),
            Self::PageSchemaEntities { .. } => "Page Schema Entities".to_string(),
            Self::PageDiscovery { .. } => "Discovery & International Links".to_string(),
            Self::PageInlinks { .. } => "Incoming Links".to_string(),
            Self::PageOutlinks { .. } => "Outgoing Links".to_string(),
            Self::PageHistory { .. } => "Page Crawl History".to_string(),
        }
    }

    /// Return the corresponding canonical `OutliersKind` for the 6 hub outlier export variants.
    #[must_use]
    pub fn outliers_kind(&self) -> Option<OutliersKind> {
        match self {
            Self::OutliersSlow => Some(OutliersKind::Slow),
            Self::OutliersDeep => Some(OutliersKind::Deep),
            Self::OutliersBroken => Some(OutliersKind::Broken),
            Self::OutliersRedirects => Some(OutliersKind::Redirects),
            Self::OutliersThin => Some(OutliersKind::Thin),
            Self::OutliersMissingAlt => Some(OutliersKind::MissingAlt),
            _ => None,
        }
    }
}

impl From<OutliersKind> for ChartExportKind {
    fn from(kind: OutliersKind) -> Self {
        match kind {
            OutliersKind::Slow => Self::OutliersSlow,
            OutliersKind::Deep => Self::OutliersDeep,
            OutliersKind::Broken => Self::OutliersBroken,
            OutliersKind::Redirects => Self::OutliersRedirects,
            OutliersKind::Thin => Self::OutliersThin,
            OutliersKind::MissingAlt => Self::OutliersMissingAlt,
        }
    }
}

/// Target granularity for a generated shareable report document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReportTarget {
    Site,
    Template { template_id: String },
    Page { page_id: i64 },
}

/// Section and scope selection for building a `ReportDocument`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportRequest {
    pub target: ReportTarget,
    pub include_architecture: bool,
    pub include_templates: bool,
    pub include_issues: bool,
    pub include_outliers: bool,
    pub include_signals: bool,
    pub include_urls_table: bool,
}

impl Default for ReportRequest {
    fn default() -> Self {
        Self::site()
    }
}

impl ReportRequest {
    /// Full site report with all sections enabled.
    #[must_use]
    pub fn site() -> Self {
        Self {
            target: ReportTarget::Site,
            include_architecture: true,
            include_templates: true,
            include_issues: true,
            include_outliers: true,
            include_signals: true,
            include_urls_table: true,
        }
    }

    /// Template-scoped report with all sections enabled.
    #[must_use]
    pub fn template(template_id: impl Into<String>) -> Self {
        Self {
            target: ReportTarget::Template {
                template_id: template_id.into(),
            },
            ..Self::site()
        }
    }

    /// Single-page audit report with all sections enabled.
    #[must_use]
    pub fn page(page_id: i64) -> Self {
        Self {
            target: ReportTarget::Page { page_id },
            ..Self::site()
        }
    }
}

/// Summary metadata returned after exporting a chart or report file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportExportResult {
    pub bytes_written: usize,
    pub rows_exported: usize,
    pub total_rows: usize,
    pub filter_sheet_included: bool,
    pub companion_filter_path: Option<PathBuf>,
    pub format: ExportFormat,
    pub path: PathBuf,
}

/// Build a typed tabular `ExportSheet` for any `ChartExportKind` from `CrawlStore`.
pub fn build_chart_sheet(
    store: &CrawlStore,
    run_id: i64,
    kind: &ChartExportKind,
) -> Result<ExportSheet, AppError> {
    match kind {
        ChartExportKind::ClickDepth => {
            let sounding = store.sounding_report(run_id, None)?;
            Ok(sheet_click_depth(&sounding))
        }
        ChartExportKind::Templates => {
            let sounding = store.sounding_report(run_id, None)?;
            Ok(sheet_templates(&sounding))
        }
        ChartExportKind::RootCauses => {
            let sounding = store.sounding_report(run_id, None)?;
            Ok(sheet_root_causes(&sounding))
        }
        ChartExportKind::OutliersSlow => {
            let slice = store.query_outliers(run_id, OutliersKind::Slow, MAX_EXPORT_ROWS)?;
            let subtitle = if !slice.rows.is_empty()
                && slice.rows.iter().all(|r| r.response_time_ms >= 400)
            {
                format!(
                    "{} slow pages (>=400ms TTFB, slowest first)",
                    slice.rows.len()
                )
            } else {
                format!("{} pages ordered slowest TTFB first", slice.rows.len())
            };
            Ok(sheet_outliers_pages(
                &kind.display_label(),
                Some(subtitle),
                &slice.rows,
            ))
        }
        ChartExportKind::OutliersDeep => {
            let slice = store.query_outliers(run_id, OutliersKind::Deep, MAX_EXPORT_ROWS)?;
            Ok(sheet_outliers_pages(
                &kind.display_label(),
                Some(format!(
                    "{} deep / unlinked pages (deepest first)",
                    slice.rows.len()
                )),
                &slice.rows,
            ))
        }
        ChartExportKind::OutliersIssues => {
            let slice = store.query_pages(
                run_id,
                &PageQuery {
                    filter: StatusFilter::WithIssues,
                    sort: SortColumn::Issues,
                    descending: true,
                    limit: MAX_EXPORT_ROWS,
                    ..Default::default()
                },
            )?;
            Ok(sheet_outliers_pages(
                &kind.display_label(),
                Some(format!("{} pages with active issues", slice.rows.len())),
                &slice.rows,
            ))
        }
        ChartExportKind::OutliersBroken => {
            let slice = store.query_outliers(run_id, OutliersKind::Broken, MAX_EXPORT_ROWS)?;
            Ok(sheet_outliers_pages(
                &kind.display_label(),
                Some(format!("{} broken (4xx/5xx) pages", slice.rows.len())),
                &slice.rows,
            ))
        }
        ChartExportKind::OutliersRedirects => {
            let slice = store.query_outliers(run_id, OutliersKind::Redirects, MAX_EXPORT_ROWS)?;
            Ok(sheet_outliers_pages(
                &kind.display_label(),
                Some(format!(
                    "{} redirected pages (3xx or multi-hop)",
                    slice.rows.len()
                )),
                &slice.rows,
            ))
        }
        ChartExportKind::OutliersThin => {
            let slice = store.query_outliers(run_id, OutliersKind::Thin, MAX_EXPORT_ROWS)?;
            Ok(sheet_outliers_pages(
                &kind.display_label(),
                Some(format!(
                    "{} thin 2xx pages (<=300 words, thinnest first)",
                    slice.rows.len()
                )),
                &slice.rows,
            ))
        }
        ChartExportKind::OutliersMissingAlt => {
            let slice = store.query_outliers(run_id, OutliersKind::MissingAlt, MAX_EXPORT_ROWS)?;
            Ok(sheet_outliers_pages(
                &kind.display_label(),
                Some(format!(
                    "{} pages with images missing alt text",
                    slice.rows.len()
                )),
                &slice.rows,
            ))
        }
        ChartExportKind::LatencyHistogram => {
            let sounding = store.sounding_report(run_id, None)?;
            Ok(sheet_latency_histogram(&sounding))
        }
        ChartExportKind::ContentDepth => {
            let sounding = store.sounding_report(run_id, None)?;
            Ok(sheet_content_depth(&sounding))
        }
        ChartExportKind::LinkCorridors => {
            let sounding = store.sounding_report(run_id, None)?;
            Ok(sheet_link_corridors(&sounding))
        }
        ChartExportKind::CorridorLinks {
            from_template,
            to_template,
        } => {
            let links =
                store.list_corridor_links(run_id, from_template, to_template, MAX_EXPORT_ROWS)?;
            Ok(sheet_corridor_links(from_template, to_template, &links))
        }
        ChartExportKind::DepthBucketPages {
            depth_bucket,
            template_id,
        } => {
            let pages = store.list_pages_for_depth_bucket(
                run_id,
                *depth_bucket,
                template_id.as_deref(),
                MAX_EXPORT_ROWS,
            )?;
            Ok(sheet_depth_bucket_pages(
                *depth_bucket,
                template_id.as_deref(),
                &pages,
            ))
        }
        ChartExportKind::UrlLedger {
            template_scope,
            issue_scope,
            status_filter,
            search,
            min_ttfb_ms,
            max_ttfb_ms,
        } => {
            let slice = store.query_pages(
                run_id,
                &PageQuery {
                    search: search.clone().unwrap_or_default(),
                    filter: *status_filter,
                    template_id: template_scope.clone(),
                    issue_code: issue_scope.clone(),
                    min_ttfb_ms: *min_ttfb_ms,
                    max_ttfb_ms: *max_ttfb_ms,
                    limit: LEDGER_EXPORT_LIMIT,
                    ..Default::default()
                },
            )?;
            let mut sheet =
                sheet_url_ledger(template_scope.as_deref(), issue_scope.as_deref(), &slice.rows);
            sheet.name = kind.display_label();
            sheet.subtitle = Some(format!(
                "{} of {} matching URLs (Run #{run_id})",
                sheet.rows.len(),
                slice.total_matching
            ));
            Ok(sheet)
        }
        ChartExportKind::TemplateContentBlueprint { template_id } => {
            let bp = store.template_content_blueprint(run_id, template_id)?;
            Ok(sheet_template_content_blueprint(&bp))
        }
        ChartExportKind::TemplateContentOutliers { template_id } => {
            let bp = store.template_content_blueprint(run_id, template_id)?;
            Ok(sheet_template_content_outliers(&bp))
        }
        ChartExportKind::TemplateSchemaBlueprint { template_id } => {
            let bp = store.template_schema_blueprint(run_id, template_id)?;
            Ok(sheet_template_schema_blueprint(&bp))
        }
        ChartExportKind::TemplateSchemaOutliers { template_id } => {
            let bp = store.template_schema_blueprint(run_id, template_id)?;
            Ok(sheet_template_schema_outliers(&bp))
        }
        ChartExportKind::PageCallouts { page_id } => {
            let Some(detail) = store.inspect_page(*page_id)? else {
                return Ok(ExportSheet {
                    name: "Page Audit Callouts".to_string(),
                    subtitle: Some("Page not found.".to_string()),
                    columns: page_callouts_columns(),
                    rows: Vec::new(),
                });
            };
            let effective_run_id = if detail.run_id > 0 {
                detail.run_id
            } else {
                run_id
            };
            let sounding = store.sounding_report(effective_run_id, None)?;
            let hops = store.shortest_path_from_root(effective_run_id, *page_id)?;
            let history = store.page_history(&detail.row.url, effective_run_id)?;
            let content = store.page_content_analysis(*page_id)?;
            let structured = store.page_structured_data(*page_id)?;
            let digest = PageDigest::compute_with_content_and_schema(
                &detail,
                &hops,
                &sounding,
                Some(&history),
                content.as_ref(),
                structured.as_ref(),
            );
            Ok(sheet_page_callouts(&digest))
        }
        ChartExportKind::PageContentSections { page_id } => {
            let analysis = store.page_content_analysis(*page_id)?;
            Ok(sheet_page_content_sections(analysis.as_ref()))
        }
        ChartExportKind::PageEditorialLinks { page_id } => {
            let analysis = store.page_content_analysis(*page_id)?;
            Ok(sheet_page_editorial_links(analysis.as_ref()))
        }
        ChartExportKind::PageContentLints { page_id } => {
            let analysis = store.page_content_analysis(*page_id)?;
            Ok(sheet_page_content_lints(analysis.as_ref()))
        }
        ChartExportKind::PageTopTerms { page_id } => {
            let analysis = store.page_content_analysis(*page_id)?;
            Ok(sheet_page_top_terms(analysis.as_ref()))
        }
        ChartExportKind::PageRichResults { page_id } => {
            let structured = store.page_structured_data(*page_id)?;
            Ok(sheet_page_rich_results(structured.as_ref()))
        }
        ChartExportKind::PageSchemaFindings { page_id } => {
            let structured = store.page_structured_data(*page_id)?;
            Ok(sheet_page_schema_findings(structured.as_ref()))
        }
        ChartExportKind::PageSchemaEntities { page_id } => {
            let structured = store.page_structured_data(*page_id)?;
            Ok(sheet_page_schema_entities(structured.as_ref()))
        }
        ChartExportKind::PageDiscovery { page_id } => {
            let structured = store.page_structured_data(*page_id)?;
            Ok(sheet_page_discovery(structured.as_ref()))
        }
        ChartExportKind::PageInlinks { page_id } => {
            let detail = store.inspect_page(*page_id)?;
            Ok(sheet_page_inlinks(detail.as_ref()))
        }
        ChartExportKind::PageOutlinks { page_id } => {
            let detail = store.inspect_page(*page_id)?;
            Ok(sheet_page_outlinks(detail.as_ref()))
        }
        ChartExportKind::PageHistory { page_id } => {
            let detail = store.inspect_page(*page_id)?;
            let history = match detail {
                Some(ref d) => {
                    let effective_run_id = if d.run_id > 0 { d.run_id } else { run_id };
                    Some(store.page_history(&d.row.url, effective_run_id)?)
                }
                None => None,
            };
            Ok(sheet_page_history(history.as_ref()))
        }
    }
}

/// Build an interactive, cross-filtered `ReportDocument` for Site, Template, or Page targets.
pub fn build_report_document(
    store: &CrawlStore,
    run_id: i64,
    req: &ReportRequest,
) -> Result<ReportDocument, AppError> {
    match &req.target {
        ReportTarget::Site => build_site_report(store, run_id, req),
        ReportTarget::Template { template_id } => {
            build_template_report(store, run_id, template_id, req)
        }
        ReportTarget::Page { page_id } => build_page_report(store, run_id, *page_id, req),
    }
}

/// Count logical exported rows across all sections of a `ReportDocument`.
pub(crate) fn count_report_rows(doc: &ReportDocument) -> usize {
    doc.sections
        .iter()
        .map(|section| match section {
            ReportSection::KpiStrip { items, .. } => items.len(),
            ReportSection::StackedBarChart(spec) => spec.categories.len(),
            ReportSection::BarChart(spec) => spec.buckets.len(),
            ReportSection::Findings { items, .. } => items.len(),
            ReportSection::DataTable(spec) => spec.rows.len(),
            ReportSection::KeyValueCard { rows, .. } => rows.len(),
        })
        .sum()
}

// ---------------------------------------------------------------------------
// Report Builders (Site, Template, Page)
// ---------------------------------------------------------------------------

fn build_site_report(
    store: &CrawlStore,
    run_id: i64,
    req: &ReportRequest,
) -> Result<ReportDocument, AppError> {
    let sounding = store.sounding_report(run_id, None)?;
    let (site_host, run_label) = resolve_run_metadata(store, run_id, sounding.verdict.total_pages)?;
    let v = &sounding.verdict;

    let ok_pct = pct(v.status_2xx, v.total_pages);
    let weighted_avg_depth = compute_weighted_avg_depth(&sounding.templates);
    let p50 = sounding.latency_histogram.p50_ms;
    let p95 = sounding.latency_histogram.p95_ms;

    let mut sections: Vec<ReportSection> = Vec::new();

    sections.push(ReportSection::KpiStrip {
        id: "kpis-site".to_string(),
        title: "Site Health Overview".to_string(),
        items: vec![
            ReportKpi {
                label: "Site Health".to_string(),
                value: format!("{}/100", v.health_score),
                detail: format!(
                    "{} · {} templates",
                    map_verdict_tone(v.tone).label(),
                    v.total_templates
                ),
                tone: map_verdict_tone(v.tone),
            },
            ReportKpi {
                label: "Pages Crawled".to_string(),
                value: v.total_pages.to_string(),
                detail: format!(
                    "{ok_pct:.1}% 2xx · {} 3xx · {} 4xx/5xx",
                    v.status_3xx, v.status_4xx_5xx
                ),
                tone: if v.status_4xx_5xx > 0 {
                    ReportTone::AtRisk
                } else if v.status_3xx > 0 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "Avg Click Depth".to_string(),
                value: format!("D{weighted_avg_depth:.1}"),
                detail: format!(
                    "{} deep (D4+) · {} unlinked",
                    v.deep_d4_plus, sounding.unlinked_total
                ),
                tone: if sounding.unlinked_total > 0 || v.deep_d4_plus > 0 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "Median TTFB".to_string(),
                value: format!("{p50}ms"),
                detail: format!("p95 {p95}ms · {} slow (>800ms)", v.slow_over_800ms),
                tone: if v.slow_over_800ms > 0 || p50 >= 800 {
                    ReportTone::AtRisk
                } else if p50 >= 400 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "Root Causes".to_string(),
                value: sounding.root_causes.len().to_string(),
                detail: format!("{} symptoms folded", v.total_symptoms),
                tone: if sounding
                    .root_causes
                    .iter()
                    .any(|r| r.severity == IssueSeverity::Critical)
                {
                    ReportTone::AtRisk
                } else if !sounding.root_causes.is_empty() {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
        ],
    });

    if req.include_architecture {
        sections.push(ReportSection::StackedBarChart(build_click_depth_chart(
            &sounding.templates,
            req.include_urls_table,
        )));
    }

    if req.include_templates {
        let sheet = sheet_templates(&sounding);
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-templates".to_string(),
            title: "URL Templates & Contracts".to_string(),
            subtitle: sheet.subtitle.unwrap_or_default(),
            columns: sheet.columns,
            rows: sheet.rows,
            searchable: true,
            initial_limit: 25,
        }));
    }

    if req.include_issues {
        let findings = sounding
            .root_causes
            .iter()
            .map(root_cause_to_finding)
            .collect::<Vec<_>>();
        sections.push(ReportSection::Findings {
            id: "findings-root-causes".to_string(),
            title: "Root Causes & Action Items".to_string(),
            subtitle: format!(
                "{} folded root causes from {} total symptoms",
                findings.len(),
                v.total_symptoms
            ),
            items: findings,
        });
    }

    if req.include_signals {
        let hist = &sounding.latency_histogram;
        let ttfb_buckets = LATENCY_BUCKET_LABELS
            .iter()
            .enumerate()
            .map(|(idx, label)| BarChartBucket {
                label: (*label).to_string(),
                value: hist.buckets[idx] as u64,
                color_hex: LATENCY_BUCKET_COLORS[idx].to_string(),
                filter_value: None,
            })
            .collect();
        sections.push(ReportSection::BarChart(BarChartSpec {
            id: "chart-ttfb".to_string(),
            title: "TTFB Latency Distribution".to_string(),
            subtitle: "Server response time distribution across crawled URLs.".to_string(),
            unit: "pages".to_string(),
            summary_note: format!(
                "Site median (p50): {}ms · p95: {}ms · {} pages over 800ms",
                hist.p50_ms, hist.p95_ms, v.slow_over_800ms
            ),
            buckets: ttfb_buckets,
            filter_table_id: None,
            filter_column_index: None,
        }));

        let wb = &sounding.word_breakdown;
        let word_counts = [
            wb.thin_under_300,
            wb.standard_300_1000,
            wb.long_over_1000,
        ];
        let word_buckets = WORD_BUCKET_LABELS
            .iter()
            .enumerate()
            .map(|(idx, label)| BarChartBucket {
                label: (*label).to_string(),
                value: word_counts[idx] as u64,
                color_hex: WORD_BUCKET_COLORS[idx].to_string(),
                filter_value: None,
            })
            .collect();
        sections.push(ReportSection::BarChart(BarChartSpec {
            id: "chart-word-depth".to_string(),
            title: "Content Word Depth".to_string(),
            subtitle: "Word count distribution across crawled pages.".to_string(),
            unit: "pages".to_string(),
            summary_note: format!("Site median: {} words", wb.median_words),
            buckets: word_buckets,
            filter_table_id: None,
            filter_column_index: None,
        }));

        let corridors = sheet_link_corridors(&sounding);
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-corridors".to_string(),
            title: "Internal Link Corridors".to_string(),
            subtitle: corridors.subtitle.unwrap_or_default(),
            columns: corridors.columns,
            rows: corridors.rows,
            searchable: true,
            initial_limit: 20,
        }));
    }

    if req.include_outliers {
        sections.push(ReportSection::DataTable(build_site_outliers_table(
            &sounding,
        )));
    }

    if req.include_urls_table {
        let rows = collect_balanced_depth_rows(store, run_id, None, REPORT_URL_TABLE_LIMIT)?;
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-urls".to_string(),
            title: "Crawled URLs".to_string(),
            subtitle: format!(
                "Showing {} of {} crawled URLs (click Click Depth bars above to filter by depth)",
                rows.len(),
                v.total_pages
            ),
            columns: vec![
                "Status".to_string(),
                "URL".to_string(),
                "Template".to_string(),
                "Depth".to_string(),
                "TTFB (ms)".to_string(),
                "Words".to_string(),
                "Issues".to_string(),
                "Title".to_string(),
            ],
            rows,
            searchable: true,
            initial_limit: 50,
        }));
    }

    let title = if site_host.is_empty() {
        format!("Site Crawl Audit (Run #{run_id})")
    } else {
        format!("{site_host} · Site Crawl Audit")
    };
    let subtitle = format!(
        "{} pages across {} templates · {} root causes",
        v.total_pages,
        v.total_templates,
        sounding.root_causes.len()
    );

    Ok(ReportDocument {
        title,
        subtitle,
        scope: ReportScope::Site,
        site_host,
        run_label,
        health_score: Some(v.health_score),
        verdict_tone: map_verdict_tone(v.tone),
        verdict_headline: v.headline.clone(),
        verdict_detail: v.detail.clone(),
        sections,
    })
}

fn build_template_report(
    store: &CrawlStore,
    run_id: i64,
    template_id: &str,
    req: &ReportRequest,
) -> Result<ReportDocument, AppError> {
    let sounding = store.sounding_report(run_id, None)?;
    let trimmed_target = template_id.trim();
    let tpl = sounding
        .templates
        .iter()
        .find(|t| t.id == trimmed_target || t.label == trimmed_target)
        .or_else(|| {
            sounding.templates.iter().find(|t| {
                t.id.eq_ignore_ascii_case(trimmed_target)
                    || t.label.eq_ignore_ascii_case(trimmed_target)
            })
        })
        .ok_or_else(|| {
            AppError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("template '{template_id}' not found in run #{run_id}"),
            ))
        })?;

    let (site_host, run_label) = resolve_run_metadata(store, run_id, sounding.verdict.total_pages)?;
    let score = template_health_score(tpl).round().clamp(0.0, 100.0) as u8;
    let tone = if tpl.critical_pages > 0 || score < 65 {
        ReportTone::AtRisk
    } else if tpl.warning_pages > 0 || tpl.unlinked_pages > 0 || score < 88 {
        ReportTone::Caution
    } else {
        ReportTone::Healthy
    };
    let share_pct = f64::from(tpl.share_of_site) * 100.0;

    let mut sections: Vec<ReportSection> = Vec::new();

    sections.push(ReportSection::KpiStrip {
        id: "kpis-template".to_string(),
        title: "Template Health Overview".to_string(),
        items: vec![
            ReportKpi {
                label: "Template Pages".to_string(),
                value: tpl.total_pages.to_string(),
                detail: format!("{share_pct:.1}% of crawled site"),
                tone: ReportTone::Neutral,
            },
            ReportKpi {
                label: "Avg Click Depth".to_string(),
                value: format!("D{:.1}", tpl.avg_depth),
                detail: format!(
                    "Primary {} · {} unlinked",
                    depth_bucket_label(tpl.primary_depth_bucket),
                    tpl.unlinked_pages
                ),
                tone: if tpl.unlinked_pages > 0 || tpl.avg_depth >= 3.5 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "Avg TTFB".to_string(),
                value: format!("{}ms", tpl.avg_response_ms),
                detail: format!("{:.1}% under 400ms", tpl.contract.fast_ok_pct),
                tone: if tpl.avg_response_ms >= 800 {
                    ReportTone::AtRisk
                } else if tpl.avg_response_ms >= 400 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "Avg Words".to_string(),
                value: format!("{}w", tpl.avg_word_count),
                detail: format!(
                    "Title {:.0}% · H1 {:.0}%",
                    tpl.contract.title_ok_pct, tpl.contract.h1_ok_pct
                ),
                tone: if tpl.avg_word_count < 300 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "Issue Impact".to_string(),
                value: format!("{} crit · {} warn", tpl.critical_pages, tpl.warning_pages),
                detail: format!("{} anomaly bucket(s)", tpl.anomaly_buckets.len()),
                tone: if tpl.critical_pages > 0 {
                    ReportTone::AtRisk
                } else if tpl.warning_pages > 0 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
        ],
    });

    if req.include_architecture {
        let buckets = DEPTH_LABELS
            .iter()
            .enumerate()
            .map(|(idx, label)| BarChartBucket {
                label: (*label).to_string(),
                value: tpl.depth_cells[idx].total as u64,
                color_hex: DEPTH_BUCKET_COLORS[idx].to_string(),
                filter_value: Some((*label).to_string()),
            })
            .collect();
        sections.push(ReportSection::BarChart(BarChartSpec {
            id: "chart-template-depth".to_string(),
            title: format!("Click Depth Distribution: {}", tpl.label),
            subtitle:
                "BFS click depth from homepage (D0). Click any bar to filter the template URLs table."
                    .to_string(),
            unit: "pages".to_string(),
            summary_note: format!(
                "Avg depth D{:.1} · {} unlinked/shelf pages",
                tpl.avg_depth, tpl.depth_cells[5].total
            ),
            buckets,
            filter_table_id: if req.include_urls_table {
                Some("table-template-urls".to_string())
            } else {
                None
            },
            filter_column_index: if req.include_urls_table {
                Some(3)
            } else {
                None
            },
        }));
    }

    if req.include_templates {
        let c = &tpl.contract;
        sections.push(ReportSection::KeyValueCard {
            id: "card-template-contract".to_string(),
            title: "Template Contract Compliance".to_string(),
            subtitle: format!(
                "Percentage of {} URLs passing each technical SEO contract check.",
                tpl.label
            ),
            rows: vec![
                contract_kv("Indexable (2xx, no noindex)", c.indexable_ok_pct),
                contract_kv("Title Tag Present & Sized", c.title_ok_pct),
                contract_kv("H1 Heading Present", c.h1_ok_pct),
                contract_kv("Canonical Aligned", c.canonical_ok_pct),
                contract_kv("Meta Description Present", c.meta_desc_ok_pct),
                contract_kv("Schema Markup Present", c.schema_ok_pct),
                contract_kv("Image Alt Text Coverage", c.alt_text_ok_pct),
                contract_kv("Fast Origin TTFB", c.fast_ok_pct),
            ],
        });
    }

    if req.include_signals {
        let content_bp = store.template_content_blueprint(run_id, &tpl.id)?;
        let content_sheet = sheet_template_content_blueprint(&content_bp);
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-template-content".to_string(),
            title: "Template Content Blueprint".to_string(),
            subtitle: content_sheet.subtitle.unwrap_or_default(),
            columns: content_sheet.columns,
            rows: content_sheet.rows,
            searchable: true,
            initial_limit: 25,
        }));

        let schema_bp = store.template_schema_blueprint(run_id, &tpl.id)?;
        let schema_sheet = sheet_template_schema_blueprint(&schema_bp);
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-template-schema".to_string(),
            title: "Template Schema Coverage".to_string(),
            subtitle: schema_sheet.subtitle.unwrap_or_default(),
            columns: schema_sheet.columns,
            rows: schema_sheet.rows,
            searchable: true,
            initial_limit: 25,
        }));
    }

    if req.include_issues {
        let mut items: Vec<ReportFinding> = Vec::new();
        let mut covered_codes: HashSet<String> = HashSet::new();

        for rc in sounding
            .root_causes
            .iter()
            .filter(|r| r.template_id == tpl.id)
        {
            covered_codes.insert(rc.issue_code.clone());
            items.push(root_cause_to_finding(rc));
        }
        for anomaly in &tpl.anomaly_buckets {
            if covered_codes.insert(anomaly.code.clone()) {
                items.push(ReportFinding {
                    severity: issue_severity_label(anomaly.severity).to_string(),
                    category: format!("{} · {}", tpl.label, anomaly.code),
                    title: anomaly.label.clone(),
                    detail: format!(
                        "Detected on {} pages ({:.1}% of {}).",
                        anomaly.count, anomaly.pct_of_template, tpl.label
                    ),
                    affected: format!(
                        "{} URLs ({:.1}% of template)",
                        anomaly.count, anomaly.pct_of_template
                    ),
                    fix_hint: default_fix_hint_for_code(&anomaly.code).to_string(),
                });
            }
        }

        sections.push(ReportSection::Findings {
            id: "findings-template-anomalies".to_string(),
            title: "Template Anomalies & Root Causes".to_string(),
            subtitle: format!("{} issue group(s) detected in {}", items.len(), tpl.label),
            items,
        });
    }

    if req.include_urls_table {
        let rows =
            collect_balanced_depth_rows(store, run_id, Some(&tpl.id), REPORT_URL_TABLE_LIMIT)?;
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-template-urls".to_string(),
            title: format!("Template URLs: {}", tpl.label),
            subtitle: format!(
                "Showing {} of {} URLs in {} (click depth bars above to filter)",
                rows.len(),
                tpl.total_pages,
                tpl.label
            ),
            columns: vec![
                "Status".to_string(),
                "URL".to_string(),
                "Template".to_string(),
                "Depth".to_string(),
                "TTFB (ms)".to_string(),
                "Words".to_string(),
                "Issues".to_string(),
                "Title".to_string(),
            ],
            rows,
            searchable: true,
            initial_limit: 50,
        }));
    }

    let verdict_headline = if tpl.critical_pages > 0 {
        format!(
            "{} critical page(s) need attention in {}",
            tpl.critical_pages, tpl.label
        )
    } else if tpl.warning_pages > 0 || tpl.unlinked_pages > 0 {
        format!(
            "{} has {} warning page(s) and {} unlinked URL(s)",
            tpl.label, tpl.warning_pages, tpl.unlinked_pages
        )
    } else {
        format!("{} template is healthy across {} pages", tpl.label, tpl.total_pages)
    };

    let verdict_detail = format!(
        "Indexable {:.1}% · Title {:.1}% · H1 {:.1}% · Canonical {:.1}% · Schema {:.1}% · Avg depth D{:.1} · Avg TTFB {}ms.",
        tpl.contract.indexable_ok_pct,
        tpl.contract.title_ok_pct,
        tpl.contract.h1_ok_pct,
        tpl.contract.canonical_ok_pct,
        tpl.contract.schema_ok_pct,
        tpl.avg_depth,
        tpl.avg_response_ms,
    );

    Ok(ReportDocument {
        title: format!("{} · Template Audit", tpl.label),
        subtitle: format!(
            "{} pages ({share_pct:.1}% of site) · avg depth D{:.1} · avg {}ms TTFB",
            tpl.total_pages, tpl.avg_depth, tpl.avg_response_ms
        ),
        scope: ReportScope::Template,
        site_host,
        run_label,
        health_score: Some(score),
        verdict_tone: tone,
        verdict_headline,
        verdict_detail,
        sections,
    })
}

fn build_page_report(
    store: &CrawlStore,
    run_id: i64,
    page_id: i64,
    req: &ReportRequest,
) -> Result<ReportDocument, AppError> {
    let detail = store.inspect_page(page_id)?.ok_or_else(|| {
        AppError::Io(io::Error::new(
            io::ErrorKind::NotFound,
            format!("page #{page_id} not found"),
        ))
    })?;

    let effective_run_id = if detail.run_id > 0 {
        detail.run_id
    } else {
        run_id
    };
    let sounding = store.sounding_report(effective_run_id, None)?;
    let hops = store.shortest_path_from_root(effective_run_id, page_id)?;
    let history = store.page_history(&detail.row.url, effective_run_id)?;
    let content = store.page_content_analysis(page_id)?;
    let structured = store.page_structured_data(page_id)?;

    let digest = PageDigest::compute_with_content_and_schema(
        &detail,
        &hops,
        &sounding,
        Some(&history),
        content.as_ref(),
        structured.as_ref(),
    );

    let row = &detail.row;
    let site_host = short_host_label(&row.url);
    let run_label = format!("Run #{effective_run_id} · {}", digest.role_label);

    let schema_kpi = match structured.as_ref().filter(|s| s.has_source_html) {
        Some(sd) => {
            let tone = if sd.error_count() > 0 || sd.health_score < 60 {
                ReportTone::AtRisk
            } else if sd.warning_count() > 0 || sd.entities.is_empty() {
                ReportTone::Caution
            } else {
                ReportTone::Healthy
            };
            ReportKpi {
                label: "Schema Health".to_string(),
                value: format!("{}/100", sd.health_score),
                detail: format!(
                    "{} entities · {} eligible rich result(s)",
                    sd.entities.len(),
                    sd.eligible_rich_count()
                ),
                tone,
            }
        }
        None => ReportKpi {
            label: "Schema Health".to_string(),
            value: if detail.json_ld_types.is_empty() {
                "None".to_string()
            } else {
                format!("{} type(s)", detail.json_ld_types.len())
            },
            detail: if detail.json_ld_types.is_empty() {
                "No JSON-LD detected".to_string()
            } else {
                detail.json_ld_types.join(", ")
            },
            tone: if detail.json_ld_types.is_empty() {
                ReportTone::Caution
            } else {
                ReportTone::Healthy
            },
        },
    };

    let mut sections: Vec<ReportSection> = Vec::new();

    sections.push(ReportSection::KpiStrip {
        id: "kpis-page".to_string(),
        title: "Page Audit Metrics".to_string(),
        items: vec![
            ReportKpi {
                label: "Digest Score".to_string(),
                value: format!("{}/100", digest.score),
                detail: digest.role_label.clone(),
                tone: map_verdict_tone(digest.tone),
            },
            ReportKpi {
                label: "HTTP Status".to_string(),
                value: row.status_code.to_string(),
                detail: if row.redirect_hops > 0 {
                    format!("{} redirect hop(s)", row.redirect_hops)
                } else {
                    detail
                        .content_type
                        .clone()
                        .unwrap_or_else(|| "Direct response".to_string())
                },
                tone: if row.status_code >= 400 {
                    ReportTone::AtRisk
                } else if row.status_code >= 300 || row.redirect_hops > 0 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "Click Depth".to_string(),
                value: format!("D{}", row.depth),
                detail: format!(
                    "{} incoming · {} outgoing links",
                    detail.inlinks.len(),
                    detail.outlinks.len()
                ),
                tone: if row.depth >= 4 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "TTFB".to_string(),
                value: format!("{}ms", row.response_time_ms),
                detail: format!("Site median {}ms", sounding.latency_histogram.p50_ms),
                tone: if row.response_time_ms >= 800 {
                    ReportTone::AtRisk
                } else if row.response_time_ms >= 400 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            ReportKpi {
                label: "Word Count".to_string(),
                value: format!("{}w", row.word_count),
                detail: content
                    .as_ref()
                    .filter(|c| c.has_source_html)
                    .map(|c| {
                        format!(
                            "{} sections · {}% editorial signal",
                            c.sections.len(),
                            c.signal_ratio_pct
                        )
                    })
                    .unwrap_or_else(|| format!("{} headings", detail.heading_count)),
                tone: if row.word_count < 300 && row.status_code < 400 {
                    ReportTone::Caution
                } else {
                    ReportTone::Healthy
                },
            },
            schema_kpi,
        ],
    });

    if req.include_issues {
        let findings: Vec<ReportFinding> = digest
            .callouts
            .iter()
            .map(|c| {
                let severity = match c.status {
                    CheckStatus::Fail => "Critical",
                    CheckStatus::Warn => "Warning",
                    CheckStatus::Pass => "Info",
                };
                let detail_text = if c.explanation.trim().is_empty() {
                    c.detail.clone()
                } else {
                    format!("{} {}", c.detail, c.explanation)
                };
                let affected = if c.evidence.is_empty() {
                    short_url_path(&row.url)
                } else {
                    c.evidence
                        .iter()
                        .take(3)
                        .map(|ev| format!("{}: {}", ev.label, ev.value))
                        .collect::<Vec<_>>()
                        .join(" · ")
                };
                ReportFinding {
                    severity: severity.to_string(),
                    category: c.tag.clone(),
                    title: c.message.clone(),
                    detail: detail_text,
                    affected,
                    fix_hint: c.fix_hint.clone(),
                }
            })
            .collect();

        sections.push(ReportSection::Findings {
            id: "findings-page-callouts".to_string(),
            title: "Audit Findings & Recommendations".to_string(),
            subtitle: format!(
                "{} prioritized callout(s) synthesized from crawl, content, and schema checks",
                findings.len()
            ),
            items: findings,
        });
    }

    sections.push(build_page_directives_card(
        &detail,
        &hops,
        &digest,
        structured.as_ref(),
    ));

    if req.include_signals {
        let sections_sheet = sheet_page_content_sections(content.as_ref());
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-page-sections".to_string(),
            title: "Content Sections & Passage Fitness".to_string(),
            subtitle: sections_sheet.subtitle.unwrap_or_default(),
            columns: sections_sheet.columns,
            rows: sections_sheet.rows,
            searchable: true,
            initial_limit: 30,
        }));

        let schema_sheet = sheet_page_schema_entities(structured.as_ref());
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-page-schema".to_string(),
            title: "Schema Entities".to_string(),
            subtitle: schema_sheet.subtitle.unwrap_or_default(),
            columns: schema_sheet.columns,
            rows: schema_sheet.rows,
            searchable: true,
            initial_limit: 30,
        }));

        if let Some(sd) = structured.as_ref().filter(|s| !s.parity_checks.is_empty()) {
            let parity_rows = sd
                .parity_checks
                .iter()
                .map(|chk| {
                    vec![
                        CellValue::Text(chk.label.clone()),
                        text_or_empty(&chk.schema_value),
                        text_or_empty(&chk.html_value),
                        CellValue::Bool(chk.matched),
                        text_or_empty(&chk.detail),
                    ]
                })
                .collect::<Vec<_>>();
            sections.push(ReportSection::DataTable(ReportTableSpec {
                id: "table-page-schema-parity".to_string(),
                title: "Schema vs HTML Parity".to_string(),
                subtitle: format!(
                    "{} 1:1 parity checks comparing structured data against visible HTML",
                    parity_rows.len()
                ),
                columns: vec![
                    "Check".to_string(),
                    "Schema Value".to_string(),
                    "HTML Value".to_string(),
                    "Matched".to_string(),
                    "Detail".to_string(),
                ],
                rows: parity_rows,
                searchable: false,
                initial_limit: 20,
            }));
        }
    }

    if req.include_urls_table {
        let inlinks_sheet = sheet_page_inlinks(Some(&detail));
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-page-inlinks".to_string(),
            title: "Incoming Internal Links".to_string(),
            subtitle: inlinks_sheet.subtitle.unwrap_or_default(),
            columns: inlinks_sheet.columns,
            rows: inlinks_sheet.rows,
            searchable: true,
            initial_limit: 30,
        }));

        let outlinks_sheet = sheet_page_outlinks(Some(&detail));
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-page-outlinks".to_string(),
            title: "Outgoing Links & Resolved Status".to_string(),
            subtitle: outlinks_sheet.subtitle.unwrap_or_default(),
            columns: outlinks_sheet.columns,
            rows: outlinks_sheet.rows,
            searchable: true,
            initial_limit: 30,
        }));
    }

    if req.include_signals {
        let history_sheet = sheet_page_history(Some(&history));
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "table-page-history".to_string(),
            title: "Crawl Run History".to_string(),
            subtitle: history_sheet.subtitle.unwrap_or_default(),
            columns: history_sheet.columns,
            rows: history_sheet.rows,
            searchable: false,
            initial_limit: 25,
        }));
    }

    let title = row
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| short_url_path(&row.url));

    Ok(ReportDocument {
        title,
        subtitle: row.url.clone(),
        scope: ReportScope::Page,
        site_host,
        run_label,
        health_score: Some(digest.score),
        verdict_tone: map_verdict_tone(digest.tone),
        verdict_headline: digest.role_label,
        verdict_detail: digest.executive_summary,
        sections,
    })
}

// ---------------------------------------------------------------------------
// Sheet Builders (pure in-memory builders shared 1:1 between UI and exports)
// ---------------------------------------------------------------------------

/// Build the Click Depth Architecture sheet (`D0..D4+`, `SHELF`, totals, averages, share).
#[must_use]
pub fn sheet_click_depth(sounding: &SoundingReport) -> ExportSheet {
    let rows = sounding
        .templates
        .iter()
        .map(|tpl| {
            let mut counts = [0usize; 6];
            for (idx, cell) in tpl.depth_cells.iter().enumerate() {
                counts[idx] = cell.total;
            }
            vec![
                CellValue::Text(tpl.label.clone()),
                CellValue::Int(counts[0] as i64),
                CellValue::Int(counts[1] as i64),
                CellValue::Int(counts[2] as i64),
                CellValue::Int(counts[3] as i64),
                CellValue::Int(counts[4] as i64),
                CellValue::Int(counts[5] as i64),
                CellValue::Int(tpl.total_pages as i64),
                CellValue::Float(f64::from(tpl.avg_depth)),
                CellValue::Pct(f64::from(tpl.share_of_site) * 100.0),
            ]
        })
        .collect();

    ExportSheet {
        name: "Click Depth Architecture".to_string(),
        subtitle: Some(format!(
            "{} pages across {} templates (Run #{})",
            sounding.verdict.total_pages, sounding.templates.len(), sounding.run_id
        )),
        columns: vec![
            "Template".to_string(),
            "D0".to_string(),
            "D1".to_string(),
            "D2".to_string(),
            "D3".to_string(),
            "D4+".to_string(),
            "SHELF (Unlinked)".to_string(),
            "Total".to_string(),
            "Avg Depth".to_string(),
            "Share %".to_string(),
        ],
        rows,
    }
}

/// Build the URL Templates and contract compliance sheet.
#[must_use]
pub fn sheet_templates(sounding: &SoundingReport) -> ExportSheet {
    let rows = sounding
        .templates
        .iter()
        .map(|tpl| {
            let health_score = template_health_score(tpl).round().clamp(0.0, 100.0) as i64;
            vec![
                CellValue::Text(tpl.label.clone()),
                CellValue::Int(tpl.total_pages as i64),
                CellValue::Pct(f64::from(tpl.share_of_site) * 100.0),
                CellValue::Float(f64::from(tpl.avg_depth)),
                CellValue::Int(tpl.avg_response_ms as i64),
                CellValue::Int(i64::from(tpl.avg_word_count)),
                CellValue::Int(tpl.critical_pages as i64),
                CellValue::Int(tpl.warning_pages as i64),
                CellValue::Int(tpl.unlinked_pages as i64),
                CellValue::Pct(f64::from(tpl.contract.title_ok_pct)),
                CellValue::Pct(f64::from(tpl.contract.h1_ok_pct)),
                CellValue::Pct(f64::from(tpl.contract.canonical_ok_pct)),
                CellValue::Pct(f64::from(tpl.contract.schema_ok_pct)),
                CellValue::Pct(f64::from(tpl.contract.alt_text_ok_pct)),
                CellValue::Int(health_score),
            ]
        })
        .collect();

    ExportSheet {
        name: "URL Templates".to_string(),
        subtitle: Some(format!(
            "{} templates across {} pages (Run #{})",
            sounding.templates.len(),
            sounding.verdict.total_pages,
            sounding.run_id
        )),
        columns: vec![
            "Template".to_string(),
            "Pages".to_string(),
            "Share %".to_string(),
            "Avg Depth".to_string(),
            "Avg TTFB (ms)".to_string(),
            "Avg Words".to_string(),
            "Critical".to_string(),
            "Warnings".to_string(),
            "Unlinked".to_string(),
            "Title OK %".to_string(),
            "H1 OK %".to_string(),
            "Canonical OK %".to_string(),
            "Schema OK %".to_string(),
            "Alt Text OK %".to_string(),
            "Health Score".to_string(),
        ],
        rows,
    }
}

/// Build the folded Root Causes sheet.
#[must_use]
pub fn sheet_root_causes(sounding: &SoundingReport) -> ExportSheet {
    let rows = sounding
        .root_causes
        .iter()
        .enumerate()
        .map(|(idx, rc)| {
            let rank = if rc.rank > 0 { rc.rank } else { idx + 1 };
            vec![
                CellValue::Int(rank as i64),
                CellValue::Text(issue_severity_label(rc.severity).to_string()),
                CellValue::Text(rc.title.clone()),
                CellValue::Text(rc.template_id.clone()),
                CellValue::Text(rc.issue_code.clone()),
                CellValue::Int(rc.affected_urls as i64),
                CellValue::Pct(f64::from(rc.affected_pct_of_template)),
                CellValue::Text(depth_bucket_label(rc.primary_depth_bucket).to_string()),
                rc.sample_urls
                    .first()
                    .map(|u| CellValue::Text(u.clone()))
                    .unwrap_or(CellValue::Empty),
            ]
        })
        .collect();

    ExportSheet {
        name: "Root Causes".to_string(),
        subtitle: Some(format!(
            "{} folded root causes from {} symptoms (Run #{})",
            sounding.root_causes.len(),
            sounding.verdict.total_symptoms,
            sounding.run_id
        )),
        columns: vec![
            "Rank".to_string(),
            "Severity".to_string(),
            "Title".to_string(),
            "Template".to_string(),
            "Issue Code".to_string(),
            "Affected URLs".to_string(),
            "Template %".to_string(),
            "Primary Depth".to_string(),
            "Sample URL".to_string(),
        ],
        rows,
    }
}

/// Build the TTFB Latency Distribution sheet.
#[must_use]
pub fn sheet_latency_histogram(sounding: &SoundingReport) -> ExportSheet {
    let hist = &sounding.latency_histogram;
    let total: usize = hist.buckets.iter().sum();
    let rows = LATENCY_BUCKET_LABELS
        .iter()
        .enumerate()
        .map(|(idx, label)| {
            let count = hist.buckets[idx];
            vec![
                CellValue::Text((*label).to_string()),
                CellValue::Int(count as i64),
                CellValue::Pct(pct(count, total)),
                CellValue::Int(hist.p50_ms as i64),
                CellValue::Int(hist.p95_ms as i64),
            ]
        })
        .collect();

    ExportSheet {
        name: "TTFB Latency Distribution".to_string(),
        subtitle: Some(format!(
            "Site median (p50) {}ms · p95 {}ms ({} pages)",
            hist.p50_ms, hist.p95_ms, total
        )),
        columns: vec![
            "TTFB Bucket".to_string(),
            "Pages".to_string(),
            "Share %".to_string(),
            "Site p50 (ms)".to_string(),
            "Site p95 (ms)".to_string(),
        ],
        rows,
    }
}

/// Build the Content Word Depth distribution sheet.
#[must_use]
pub fn sheet_content_depth(sounding: &SoundingReport) -> ExportSheet {
    let wb = &sounding.word_breakdown;
    let counts = [
        wb.thin_under_300,
        wb.standard_300_1000,
        wb.long_over_1000,
    ];
    let total: usize = counts.iter().sum();
    let rows = WORD_BUCKET_LABELS
        .iter()
        .enumerate()
        .map(|(idx, label)| {
            let count = counts[idx];
            vec![
                CellValue::Text((*label).to_string()),
                CellValue::Int(count as i64),
                CellValue::Pct(pct(count, total)),
                CellValue::Int(i64::from(wb.median_words)),
            ]
        })
        .collect();

    ExportSheet {
        name: "Content Word Depth".to_string(),
        subtitle: Some(format!(
            "Site median {} words across {} pages",
            wb.median_words, total
        )),
        columns: vec![
            "Word Range".to_string(),
            "Pages".to_string(),
            "Share %".to_string(),
            "Site Median Words".to_string(),
        ],
        rows,
    }
}

/// Build the Internal Link Corridors summary sheet.
#[must_use]
pub fn sheet_link_corridors(sounding: &SoundingReport) -> ExportSheet {
    let rows = sounding
        .corridors
        .iter()
        .map(|c| {
            vec![
                CellValue::Text(c.from_template.clone()),
                CellValue::Text(c.to_template.clone()),
                CellValue::Int(c.link_count as i64),
                CellValue::Bool(c.has_redirects),
                text_or_empty(&c.sample_anchor),
            ]
        })
        .collect();

    ExportSheet {
        name: "Internal Link Corridors".to_string(),
        subtitle: Some(format!(
            "{} inter-template internal link corridors",
            sounding.corridors.len()
        )),
        columns: vec![
            "From Template".to_string(),
            "To Template".to_string(),
            "Links".to_string(),
            "Has Redirects".to_string(),
            "Sample Anchor".to_string(),
        ],
        rows,
    }
}

/// Build the Corridor Links drill-down sheet for internal links between two templates.
#[must_use]
pub fn sheet_corridor_links(
    from_tpl: &str,
    to_tpl: &str,
    links: &[CorridorLinkSample],
) -> ExportSheet {
    let rows = links
        .iter()
        .map(|link| {
            vec![
                CellValue::Text(link.source_url.clone()),
                CellValue::Text(link.target_url.clone()),
                CellValue::Text(link.target_status.short_label()),
                text_or_empty(&link.anchor_text),
                CellValue::Text(placement_label(link.in_boilerplate_landmark).to_string()),
            ]
        })
        .collect::<Vec<_>>();

    ExportSheet {
        name: format!("Corridor Links: {from_tpl} -> {to_tpl}"),
        subtitle: Some(format!(
            "{} internal links from {from_tpl} to {to_tpl}",
            rows.len()
        )),
        columns: vec![
            "Source URL".to_string(),
            "Target URL".to_string(),
            "Target Status".to_string(),
            "Anchor Text".to_string(),
            "Placement".to_string(),
        ],
        rows,
    }
}

/// Build a typed sheet from `SamplePageSummary` rows (shared with `DepthBucketPages`).
#[must_use]
pub fn sheet_sample_pages(
    title: &str,
    subtitle: Option<String>,
    pages: &[SamplePageSummary],
) -> ExportSheet {
    let rows = pages
        .iter()
        .map(|p| {
            vec![
                CellValue::Int(i64::from(p.status_code)),
                CellValue::Text(p.url.clone()),
                CellValue::Text(p.role_tag.clone()),
                CellValue::Int(i64::from(p.depth)),
                CellValue::Int(p.response_time_ms as i64),
                CellValue::Int(i64::from(p.word_count)),
                CellValue::Int(p.issues_count as i64),
                opt_text(p.title.clone()),
            ]
        })
        .collect::<Vec<_>>();

    ExportSheet {
        name: title.to_string(),
        subtitle,
        columns: vec![
            "Status".to_string(),
            "URL".to_string(),
            "Template".to_string(),
            "Depth".to_string(),
            "TTFB (ms)".to_string(),
            "Words".to_string(),
            "Issues".to_string(),
            "Title".to_string(),
        ],
        rows,
    }
}

/// Build the Depth Bucket Pages drill-down sheet for a BFS click-depth bucket and optional template.
#[must_use]
pub fn sheet_depth_bucket_pages(
    bucket: Option<usize>,
    tpl: Option<&str>,
    pages: &[SamplePageSummary],
) -> ExportSheet {
    let title = ChartExportKind::DepthBucketPages {
        depth_bucket: bucket,
        template_id: tpl.map(str::to_string),
    }
    .display_label();
    sheet_sample_pages(&title, Some(format!("{} matching pages", pages.len())), pages)
}

/// Build the unified 8-column Outliers sheet from `PageRow` slices (shared by all `Outliers*` modes).
#[must_use]
pub fn sheet_outliers_pages(
    title: &str,
    subtitle: Option<String>,
    rows: &[PageRow],
) -> ExportSheet {
    let data = rows
        .iter()
        .map(|r| {
            outlier_table_row(
                r.status_code,
                r.url.clone(),
                r.depth,
                r.response_time_ms,
                r.word_count,
                r.issues_count,
                r.critical_count,
                r.title.clone(),
            )
        })
        .collect();

    ExportSheet {
        name: title.to_string(),
        subtitle,
        columns: outlier_columns(),
        rows: data,
    }
}

/// Build the 13-column URL Ledger sheet matching `ChartExportKind::UrlLedger` 1:1.
#[must_use]
pub fn sheet_url_ledger(
    template_scope: Option<&str>,
    issue_scope: Option<&str>,
    rows: &[PageRow],
) -> ExportSheet {
    let name = ChartExportKind::UrlLedger {
        template_scope: template_scope.map(str::to_string),
        issue_scope: issue_scope.map(str::to_string),
        status_filter: StatusFilter::All,
        search: None,
        min_ttfb_ms: None,
        max_ttfb_ms: None,
    }
    .display_label();
    let data = rows
        .iter()
        .map(|r| {
            vec![
                CellValue::Int(i64::from(r.status_code)),
                CellValue::Text(r.url.clone()),
                CellValue::Text(r.final_url.clone()),
                CellValue::Int(i64::from(r.depth)),
                CellValue::Int(r.response_time_ms as i64),
                CellValue::Int(i64::from(r.word_count)),
                CellValue::Int(i64::from(r.internal_links_count)),
                CellValue::Int(i64::from(r.external_links_count)),
                CellValue::Int(r.redirect_hops as i64),
                CellValue::Int(r.issues_count as i64),
                CellValue::Int(r.critical_count as i64),
                opt_text(r.title.clone()),
                opt_text(r.h1.clone()),
            ]
        })
        .collect::<Vec<_>>();

    ExportSheet {
        name,
        subtitle: Some(format!("{} matching URLs", data.len())),
        columns: vec![
            "Status".to_string(),
            "URL".to_string(),
            "Final URL".to_string(),
            "Depth".to_string(),
            "TTFB (ms)".to_string(),
            "Words".to_string(),
            "In Links".to_string(),
            "Ext Links".to_string(),
            "Redirect Hops".to_string(),
            "Issues".to_string(),
            "Critical".to_string(),
            "Title".to_string(),
            "H1".to_string(),
        ],
        rows: data,
    }
}

/// Build the Template Content Blueprint consensus headings sheet.
#[must_use]
pub fn sheet_template_content_blueprint(bp: &TemplateContentBlueprint) -> ExportSheet {
    let rows = bp
        .consensus_headings
        .iter()
        .map(|sec| {
            vec![
                CellValue::Text(sec.display_heading.clone()),
                CellValue::Pct(f64::from(sec.coverage_pct)),
                CellValue::Int(sec.present_pages as i64),
                CellValue::Int(i64::from(sec.avg_words)),
            ]
        })
        .collect();

    ExportSheet {
        name: format!("Content Blueprint: {}", bp.template_id),
        subtitle: Some(format!(
            "{} analyzed pages · median {} body words · {}% signal ratio",
            bp.analyzed_pages, bp.median_body_words, bp.median_signal_ratio_pct
        )),
        columns: vec![
            "Section Heading".to_string(),
            "Coverage %".to_string(),
            "Pages Present".to_string(),
            "Median Words".to_string(),
        ],
        rows,
    }
}

/// Build the Template Content Outliers sheet listing pages missing consensus headings or thin copy.
#[must_use]
pub fn sheet_template_content_outliers(bp: &TemplateContentBlueprint) -> ExportSheet {
    let rows = bp
        .outliers
        .iter()
        .map(|o| {
            vec![
                CellValue::Text(o.url.clone()),
                CellValue::Int(i64::from(o.body_words)),
                CellValue::Pct(f64::from(o.signal_ratio_pct)),
                join_or_empty(&o.missing_headings),
            ]
        })
        .collect::<Vec<_>>();

    ExportSheet {
        name: format!("Content Outliers: {}", bp.template_id),
        subtitle: Some(format!(
            "{} outlier page(s) across {} analyzed pages (median {} body words)",
            rows.len(),
            bp.analyzed_pages,
            bp.median_body_words
        )),
        columns: vec![
            "URL".to_string(),
            "Body Words".to_string(),
            "Signal %".to_string(),
            "Missing Headings".to_string(),
        ],
        rows,
    }
}

/// Build the Template Schema Blueprint type coverage sheet.
#[must_use]
pub fn sheet_template_schema_blueprint(bp: &TemplateSchemaBlueprint) -> ExportSheet {
    let rows = bp
        .type_coverage
        .iter()
        .map(|tc| {
            vec![
                CellValue::Text(tc.schema_type.clone()),
                CellValue::Int(tc.pages_present as i64),
                CellValue::Int(tc.pages_eligible as i64),
                CellValue::Int(tc.pages_with_errors as i64),
            ]
        })
        .collect();

    ExportSheet {
        name: format!("Schema Blueprint: {}", bp.template_id),
        subtitle: Some(format!(
            "{} analyzed pages · {} with schema · avg score {}/100",
            bp.pages_analyzed, bp.pages_with_schema, bp.avg_health_score
        )),
        columns: vec![
            "Schema @type".to_string(),
            "Pages Present".to_string(),
            "Pages Eligible".to_string(),
            "Pages With Errors".to_string(),
        ],
        rows,
    }
}

/// Build the Template Schema Outliers sheet listing pages trailing template schema quality.
#[must_use]
pub fn sheet_template_schema_outliers(bp: &TemplateSchemaBlueprint) -> ExportSheet {
    let rows = bp
        .outliers
        .iter()
        .map(|o| {
            vec![
                CellValue::Text(o.url.clone()),
                CellValue::Int(i64::from(o.health_score)),
                text_or_empty(&o.reason),
            ]
        })
        .collect::<Vec<_>>();

    ExportSheet {
        name: format!("Schema Outliers: {}", bp.template_id),
        subtitle: Some(format!(
            "{} outlier page(s) across {} analyzed pages (avg score {}/100)",
            rows.len(),
            bp.pages_analyzed,
            bp.avg_health_score
        )),
        columns: vec![
            "URL".to_string(),
            "Schema Score".to_string(),
            "Reason".to_string(),
        ],
        rows,
    }
}

/// Build the Page Audit Callouts sheet from a computed `PageDigest`.
#[must_use]
pub fn sheet_page_callouts(digest: &PageDigest) -> ExportSheet {
    let rows = digest
        .callouts
        .iter()
        .map(|c| {
            vec![
                CellValue::Text(check_status_label(c.status).to_string()),
                CellValue::Text(c.tag.clone()),
                CellValue::Text(c.message.clone()),
                text_or_empty(&c.detail),
                text_or_empty(&c.explanation),
                text_or_empty(&c.fix_hint),
            ]
        })
        .collect::<Vec<_>>();

    ExportSheet {
        name: "Page Audit Callouts".to_string(),
        subtitle: Some(format!(
            "{} callout(s) · score {}/100 ({})",
            rows.len(),
            digest.score,
            digest.role_label
        )),
        columns: page_callouts_columns(),
        rows,
    }
}

/// Build the Page Content Sections and passage fitness sheet.
#[must_use]
pub fn sheet_page_content_sections(analysis: Option<&ContentAnalysis>) -> ExportSheet {
    let (subtitle, rows) = match analysis.filter(|a| a.has_source_html) {
        Some(ca) => {
            let rows = ca
                .sections
                .iter()
                .map(|sec| {
                    let level = if sec.level == 0 {
                        "Intro".to_string()
                    } else {
                        format!("H{}", sec.level)
                    };
                    vec![
                        CellValue::Int(sec.order as i64),
                        CellValue::Text(level),
                        CellValue::Text(sec.heading_text.clone()),
                        CellValue::Int(i64::from(sec.word_count)),
                        CellValue::Int(i64::from(sec.elements.paragraphs)),
                        CellValue::Int(sec.internal_link_count as i64),
                        CellValue::Int(sec.external_link_count as i64),
                        CellValue::Text(sec.chunk_fitness.label().to_string()),
                    ]
                })
                .collect();
            (
                Some(format!(
                    "{} sections · {} body words · {}% signal · passage score {}/100",
                    ca.sections.len(),
                    ca.body_words,
                    ca.signal_ratio_pct,
                    ca.passage.score
                )),
                rows,
            )
        }
        None => (
            Some("No stored HTML snapshot available for content section analysis.".to_string()),
            Vec::new(),
        ),
    };

    ExportSheet {
        name: "Page Content Sections".to_string(),
        subtitle,
        columns: vec![
            "Order".to_string(),
            "Heading Level".to_string(),
            "Heading".to_string(),
            "Words".to_string(),
            "Paragraphs".to_string(),
            "Internal Links".to_string(),
            "External Links".to_string(),
            "Chunk Fitness".to_string(),
        ],
        rows,
    }
}

/// Build the Editorial Body Links sheet from all links inside `ContentAnalysis.sections`.
#[must_use]
pub fn sheet_page_editorial_links(analysis: Option<&ContentAnalysis>) -> ExportSheet {
    let (subtitle, rows) = match analysis.filter(|a| a.has_source_html) {
        Some(ca) => {
            let mut rows = Vec::new();
            for sec in &ca.sections {
                let sec_label = if sec.level == 0 {
                    "Intro".to_string()
                } else if sec.heading_text.trim().is_empty() {
                    format!("H{}", sec.level)
                } else {
                    format!("H{}: {}", sec.level, sec.heading_text.trim())
                };
                for link in &sec.links {
                    let host = short_host_label(&link.target_url);
                    rows.push(vec![
                        CellValue::Text(link.target_url.clone()),
                        text_or_empty(&link.anchor_text),
                        CellValue::Text(sec_label.clone()),
                        CellValue::Text(if link.is_internal {
                            "Internal".to_string()
                        } else {
                            "External".to_string()
                        }),
                        text_or_empty(&host),
                    ]);
                }
            }
            (
                Some(format!(
                    "{} editorial link(s) across {} section(s)",
                    rows.len(),
                    ca.sections.len()
                )),
                rows,
            )
        }
        None => (
            Some("No stored HTML snapshot available for editorial link analysis.".to_string()),
            Vec::new(),
        ),
    };

    ExportSheet {
        name: "Editorial Body Links".to_string(),
        subtitle,
        columns: vec![
            "Target URL".to_string(),
            "Anchor Text".to_string(),
            "Section".to_string(),
            "Kind".to_string(),
            "Target Host".to_string(),
        ],
        rows,
    }
}

/// Build the Page Content Structure Lints sheet from `ContentAnalysis.lints`.
#[must_use]
pub fn sheet_page_content_lints(analysis: Option<&ContentAnalysis>) -> ExportSheet {
    let (subtitle, rows) = match analysis.filter(|a| a.has_source_html) {
        Some(ca) => {
            let rows = ca
                .lints
                .iter()
                .map(|lint| {
                    vec![
                        CellValue::Text(content_lint_severity_label(lint.severity).to_string()),
                        CellValue::Text(lint.code.clone()),
                        CellValue::Text(lint.headline.clone()),
                        text_or_empty(&lint.detail),
                    ]
                })
                .collect::<Vec<_>>();
            (
                Some(format!(
                    "{} content lint(s) across {} section(s)",
                    rows.len(),
                    ca.sections.len()
                )),
                rows,
            )
        }
        None => (
            Some("No stored HTML snapshot available for content lint analysis.".to_string()),
            Vec::new(),
        ),
    };

    ExportSheet {
        name: "Content Structure Lints".to_string(),
        subtitle,
        columns: vec![
            "Severity".to_string(),
            "Code".to_string(),
            "Title".to_string(),
            "Detail".to_string(),
        ],
        rows,
    }
}

/// Build the Page Top Content Terms sheet from `ContentAnalysis.terms.top_terms`.
#[must_use]
pub fn sheet_page_top_terms(analysis: Option<&ContentAnalysis>) -> ExportSheet {
    let (subtitle, rows) = match analysis.filter(|a| a.has_source_html) {
        Some(ca) => {
            let rows = ca
                .terms
                .top_terms
                .iter()
                .map(|term| {
                    vec![
                        CellValue::Text(term.term.clone()),
                        CellValue::Int(i64::from(term.count)),
                        CellValue::Bool(term.in_title),
                        CellValue::Bool(term.in_h1),
                        CellValue::Bool(term.in_h2),
                        CellValue::Bool(term.in_lead),
                    ]
                })
                .collect::<Vec<_>>();
            (
                Some(format!(
                    "{} top term(s) · Title/H1 {}% · In H2 {}% · In Lead {}%",
                    rows.len(),
                    ca.terms.title_h1_overlap_pct,
                    ca.terms.title_in_h2_pct,
                    ca.terms.title_in_lead_pct
                )),
                rows,
            )
        }
        None => (
            Some("No stored HTML snapshot available for term frequency analysis.".to_string()),
            Vec::new(),
        ),
    };

    ExportSheet {
        name: "Top Content Terms".to_string(),
        subtitle,
        columns: vec![
            "Term".to_string(),
            "Occurrences".to_string(),
            "In Title".to_string(),
            "In H1".to_string(),
            "In H2".to_string(),
            "In Lead".to_string(),
        ],
        rows,
    }
}

/// Build the Rich Result Eligibility sheet from `StructuredDataAnalysis.rich_results`.
#[must_use]
pub fn sheet_page_rich_results(sd: Option<&StructuredDataAnalysis>) -> ExportSheet {
    let (subtitle, rows) = match sd.filter(|s| s.has_source_html) {
        Some(sd) => {
            let rows = sd
                .rich_results
                .iter()
                .map(|rr| {
                    let syntax_cell = sd
                        .entities
                        .iter()
                        .find(|e| e.id == rr.entity_id)
                        .map(|e| CellValue::Text(e.syntax.label().to_string()))
                        .unwrap_or(CellValue::Empty);
                    vec![
                        CellValue::Text(rr.feature.clone()),
                        CellValue::Text(rr.schema_type.clone()),
                        CellValue::Text(rich_result_status_label(rr).to_string()),
                        syntax_cell,
                        join_or_empty(&rr.missing_required),
                        join_or_empty(&rr.missing_recommended),
                        join_or_empty(&rr.invalid_fields),
                    ]
                })
                .collect::<Vec<_>>();
            (
                Some(format!(
                    "{} of {} rich result feature(s) eligible",
                    sd.eligible_rich_count(),
                    sd.rich_results.len()
                )),
                rows,
            )
        }
        None => (
            Some("No stored HTML snapshot available for rich result eligibility analysis.".to_string()),
            Vec::new(),
        ),
    };

    ExportSheet {
        name: "Rich Result Eligibility".to_string(),
        subtitle,
        columns: vec![
            "Family".to_string(),
            "Schema Type".to_string(),
            "Status".to_string(),
            "Syntax".to_string(),
            "Missing Required".to_string(),
            "Missing Recommended".to_string(),
            "Invalid Fields".to_string(),
        ],
        rows,
    }
}

/// Build the Schema & Parity Findings sheet from `StructuredDataAnalysis.findings`.
#[must_use]
pub fn sheet_page_schema_findings(sd: Option<&StructuredDataAnalysis>) -> ExportSheet {
    let (subtitle, rows) = match sd.filter(|s| s.has_source_html) {
        Some(sd) => {
            let rows = sd
                .findings
                .iter()
                .map(|f| {
                    let entity_or_source = match f
                        .entity_type
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        Some(et) if !f.category.trim().is_empty() => {
                            CellValue::Text(format!("{et} ({})", f.category.trim()))
                        }
                        Some(et) => CellValue::Text(et.to_string()),
                        None => text_or_empty(&f.category),
                    };
                    vec![
                        CellValue::Text(schema_severity_label(f.severity).to_string()),
                        CellValue::Text(f.code.clone()),
                        CellValue::Text(f.message.clone()),
                        entity_or_source,
                        text_or_empty(&f.remediation),
                    ]
                })
                .collect::<Vec<_>>();
            (
                Some(format!(
                    "{} finding(s) · {} error(s) · {} warning(s)",
                    sd.findings.len(),
                    sd.error_count(),
                    sd.warning_count()
                )),
                rows,
            )
        }
        None => (
            Some("No stored HTML snapshot available for schema validation findings.".to_string()),
            Vec::new(),
        ),
    };

    ExportSheet {
        name: "Schema & Parity Findings".to_string(),
        subtitle,
        columns: vec![
            "Severity".to_string(),
            "Code".to_string(),
            "Message".to_string(),
            "Entity / Source".to_string(),
            "Remediation".to_string(),
        ],
        rows,
    }
}

/// Build the Page Schema Entities sheet from `StructuredDataAnalysis.entities`.
#[must_use]
pub fn sheet_page_schema_entities(sd: Option<&StructuredDataAnalysis>) -> ExportSheet {
    let (subtitle, rows) = match sd.filter(|s| s.has_source_html) {
        Some(sd) => {
            let rows = sd
                .entities
                .iter()
                .map(|ent| {
                    let schema_type = if ent.types.len() > 1 {
                        ent.types.join(", ")
                    } else {
                        ent.primary_type.clone()
                    };
                    let prop_issues = ent
                        .properties
                        .iter()
                        .filter(|pr| pr.status != crawl_engine::SchemaPropStatus::Ok)
                        .count();
                    let status_label = match ent.status {
                        crawl_engine::SchemaEntityStatus::Invalid => "Invalid",
                        crawl_engine::SchemaEntityStatus::Warnings => "Warnings",
                        _ if prop_issues > 0 => "Warnings",
                        _ => schema_entity_status_label(ent.status),
                    };
                    vec![
                        CellValue::Text(ent.syntax.label().to_string()),
                        CellValue::Text(schema_type),
                        CellValue::Int(i64::from(ent.depth)),
                        opt_text(ent.parent_property.clone()),
                        CellValue::Text(status_label.to_string()),
                        CellValue::Int(i64::from(ent.required_present)),
                        CellValue::Int(i64::from(ent.required_total)),
                        CellValue::Int(i64::from(ent.recommended_present)),
                        CellValue::Int(i64::from(ent.recommended_total)),
                        CellValue::Int(ent.properties.len() as i64),
                        CellValue::Int(prop_issues as i64),
                    ]
                })
                .collect();
            (
                Some(format!(
                    "{} entities · score {}/100 · {} JSON-LD · {} Microdata · {} RDFa",
                    sd.entities.len(),
                    sd.health_score,
                    sd.json_ld_count,
                    sd.microdata_count,
                    sd.rdfa_count
                )),
                rows,
            )
        }
        None => (
            Some("No stored HTML snapshot available for structured data analysis.".to_string()),
            Vec::new(),
        ),
    };

    ExportSheet {
        name: "Page Schema Entities".to_string(),
        subtitle,
        columns: vec![
            "Syntax".to_string(),
            "@type".to_string(),
            "Depth".to_string(),
            "Parent Property".to_string(),
            "Status".to_string(),
            "Required Present".to_string(),
            "Required Total".to_string(),
            "Recommended Present".to_string(),
            "Recommended Total".to_string(),
            "Properties Count".to_string(),
            "Property Issues".to_string(),
        ],
        rows,
    }
}

/// Build the Discovery & International Links sheet combining `hreflang_links` and `feeds`.
#[must_use]
pub fn sheet_page_discovery(sd: Option<&StructuredDataAnalysis>) -> ExportSheet {
    let (subtitle, rows) = match sd.filter(|s| s.has_source_html) {
        Some(sd) => {
            let mut rows = Vec::with_capacity(
                sd.discovery.hreflang_links.len() + sd.discovery.feeds.len(),
            );
            for hl in &sd.discovery.hreflang_links {
                let mut notes = Vec::new();
                notes.push(if hl.is_valid_bcp47 {
                    "Valid BCP-47"
                } else {
                    "Invalid BCP-47"
                });
                if hl.is_self {
                    notes.push("Self");
                }
                if hl.lang.eq_ignore_ascii_case("x-default") {
                    notes.push("x-default");
                }
                rows.push(vec![
                    CellValue::Text("Hreflang".to_string()),
                    CellValue::Text(hl.lang.clone()),
                    CellValue::Text(hl.href.clone()),
                    CellValue::Text(notes.join(", ")),
                ]);
            }
            for feed in &sd.discovery.feeds {
                rows.push(vec![
                    CellValue::Text("Feed".to_string()),
                    text_or_empty(&feed.kind),
                    CellValue::Text(feed.href.clone()),
                    opt_text(feed.title.clone()),
                ]);
            }
            (
                Some(format!(
                    "{} hreflang link(s) · {} feed(s) · x-default: {}",
                    sd.discovery.hreflang_links.len(),
                    sd.discovery.feeds.len(),
                    if sd.discovery.has_x_default {
                        "present"
                    } else {
                        "missing"
                    }
                )),
                rows,
            )
        }
        None => (
            Some("No stored HTML snapshot available for discovery signal analysis.".to_string()),
            Vec::new(),
        ),
    };

    ExportSheet {
        name: "Discovery & International Links".to_string(),
        subtitle,
        columns: vec![
            "Kind".to_string(),
            "Lang / Type".to_string(),
            "URL".to_string(),
            "Title / Notes".to_string(),
        ],
        rows,
    }
}

/// Build the Page Incoming Links sheet from `PageInspectorData.inlinks`.
#[must_use]
pub fn sheet_page_inlinks(detail: Option<&PageInspectorData>) -> ExportSheet {
    let (subtitle, rows) = match detail {
        Some(d) => {
            let rows = d
                .inlinks
                .iter()
                .map(|link| {
                    vec![
                        CellValue::Text(link.status.short_label()),
                        CellValue::Text(link.source_url.clone()),
                        text_or_empty(&link.anchor_text),
                        CellValue::Text(placement_label(link.in_boilerplate_landmark).to_string()),
                    ]
                })
                .collect::<Vec<_>>();
            (
                Some(format!(
                    "{} incoming internal links pointing to {}",
                    rows.len(),
                    short_url_path(&d.row.url)
                )),
                rows,
            )
        }
        None => (Some("Page not found.".to_string()), Vec::new()),
    };

    ExportSheet {
        name: "Incoming Links".to_string(),
        subtitle,
        columns: vec![
            "Source Status".to_string(),
            "Source URL".to_string(),
            "Anchor Text".to_string(),
            "Placement".to_string(),
        ],
        rows,
    }
}

/// Build the Page Outgoing Links sheet from `PageInspectorData.outlinks`.
#[must_use]
pub fn sheet_page_outlinks(detail: Option<&PageInspectorData>) -> ExportSheet {
    let (subtitle, rows) = match detail {
        Some(d) => {
            let rows = d
                .outlinks
                .iter()
                .map(|link| {
                    let status_info = d.status_for_url(&link.target_url);
                    let status_text = status_info
                        .map(LinkStatusInfo::short_label)
                        .unwrap_or_else(|| "Unchecked".to_string());
                    let final_url = status_info
                        .and_then(|s| s.final_url.as_ref())
                        .map(|u| CellValue::Text(u.clone()))
                        .unwrap_or(CellValue::Empty);
                    vec![
                        CellValue::Text(status_text),
                        CellValue::Text(link.target_url.clone()),
                        final_url,
                        text_or_empty(&link.anchor_text),
                        text_or_empty(&link.rel),
                        CellValue::Text(if link.is_internal {
                            "Internal".to_string()
                        } else {
                            "External".to_string()
                        }),
                    ]
                })
                .collect::<Vec<_>>();
            (
                Some(format!(
                    "{} outgoing links from {}",
                    rows.len(),
                    short_url_path(&d.row.url)
                )),
                rows,
            )
        }
        None => (Some("Page not found.".to_string()), Vec::new()),
    };

    ExportSheet {
        name: "Outgoing Links".to_string(),
        subtitle,
        columns: vec![
            "Status".to_string(),
            "Target URL".to_string(),
            "Final URL".to_string(),
            "Anchor Text".to_string(),
            "Rel".to_string(),
            "Type".to_string(),
        ],
        rows,
    }
}

/// Build the Page Crawl History sheet from `PageHistoryReport.snapshots`.
#[must_use]
pub fn sheet_page_history(history: Option<&PageHistoryReport>) -> ExportSheet {
    let (subtitle, rows) = match history {
        Some(hist) => {
            let rows = hist
                .snapshots
                .iter()
                .map(|snap| {
                    vec![
                        CellValue::Int(snap.run_id),
                        CellValue::Int(i64::from(snap.status_code)),
                        CellValue::Int(i64::from(snap.depth)),
                        CellValue::Int(snap.response_time_ms as i64),
                        CellValue::Int(i64::from(snap.word_count)),
                        CellValue::Int(snap.inlinks_count as i64),
                        CellValue::Int(i64::from(snap.internal_links_count)),
                        CellValue::Int(snap.issues_count as i64),
                        CellValue::Int(snap.critical_count as i64),
                        opt_text(snap.title.clone()),
                    ]
                })
                .collect::<Vec<_>>();
            (
                Some(format!(
                    "{} saved crawl snapshot(s) · {}",
                    rows.len(),
                    hist.stability_label
                )),
                rows,
            )
        }
        None => (Some("No crawl history recorded.".to_string()), Vec::new()),
    };

    ExportSheet {
        name: "Page Crawl History".to_string(),
        subtitle,
        columns: vec![
            "Run #".to_string(),
            "Status".to_string(),
            "Depth".to_string(),
            "TTFB (ms)".to_string(),
            "Words".to_string(),
            "Inlinks".to_string(),
            "Internal Outlinks".to_string(),
            "Issues".to_string(),
            "Critical".to_string(),
            "Title".to_string(),
        ],
        rows,
    }
}

// ---------------------------------------------------------------------------
// Chart & Section Helpers
// ---------------------------------------------------------------------------

fn build_click_depth_chart(
    templates: &[TemplateColumn],
    link_to_urls_table: bool,
) -> StackedBarChartSpec {
    let mut ordered: Vec<&TemplateColumn> = templates.iter().collect();
    ordered.sort_by(|a, b| {
        b.total_pages
            .cmp(&a.total_pages)
            .then_with(|| a.label.cmp(&b.label))
    });

    let mut series: Vec<StackedBarSeries> = Vec::new();
    for (idx, tpl) in ordered.iter().take(STACKED_TOP_TEMPLATES).enumerate() {
        series.push(StackedBarSeries {
            key: slugify_segment(&tpl.id),
            label: tpl.label.clone(),
            color_hex: INKWAKE_SERIES_PALETTE[idx].to_string(),
            values: tpl.depth_cells.iter().map(|c| c.total as u64).collect(),
        });
    }

    if ordered.len() > STACKED_TOP_TEMPLATES {
        let mut other_values = [0u64; 6];
        for tpl in ordered.iter().skip(STACKED_TOP_TEMPLATES) {
            for (idx, cell) in tpl.depth_cells.iter().enumerate() {
                other_values[idx] = other_values[idx].saturating_add(cell.total as u64);
            }
        }
        series.push(StackedBarSeries {
            key: "other".to_string(),
            label: "Other".to_string(),
            color_hex: INKWAKE_SERIES_PALETTE[STACKED_TOP_TEMPLATES].to_string(),
            values: other_values.to_vec(),
        });
    }

    StackedBarChartSpec {
        id: "chart-click-depth".to_string(),
        title: "Click Depth Architecture".to_string(),
        subtitle:
            "BFS click depth from homepage (D0) stacked by URL template. Click any depth bar to filter the URLs table."
                .to_string(),
        categories: DEPTH_LABELS.iter().map(|s| (*s).to_string()).collect(),
        series,
        filter_table_id: if link_to_urls_table {
            Some("table-urls".to_string())
        } else {
            None
        },
        filter_column_index: if link_to_urls_table { Some(3) } else { None },
    }
}

fn build_site_outliers_table(sounding: &SoundingReport) -> ReportTableSpec {
    let mut by_id: HashMap<i64, (Vec<&'static str>, &SamplePageSummary)> = HashMap::new();
    let mut order: Vec<i64> = Vec::new();

    for (tag, list) in [
        ("Problem", sounding.problem_pages.as_slice()),
        ("Slow", sounding.slowest_pages.as_slice()),
        ("Deep / Unlinked", sounding.deep_or_unlinked_pages.as_slice()),
    ] {
        for page in list {
            if let Some((tags, _)) = by_id.get_mut(&page.page_id) {
                if !tags.contains(&tag) {
                    tags.push(tag);
                }
            } else {
                order.push(page.page_id);
                by_id.insert(page.page_id, (vec![tag], page));
            }
        }
    }

    let rows = order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .map(|(tags, page)| {
            vec![
                CellValue::Text(tags.join(", ")),
                CellValue::Int(i64::from(page.status_code)),
                CellValue::Text(page.url.clone()),
                CellValue::Int(i64::from(page.depth)),
                CellValue::Int(page.response_time_ms as i64),
                CellValue::Int(i64::from(page.word_count)),
                CellValue::Int(page.issues_count as i64),
                opt_text(page.title.clone()),
            ]
        })
        .collect::<Vec<_>>();

    ReportTableSpec {
        id: "table-outliers".to_string(),
        title: "Outlier URLs (Slow, Deep, Problem)".to_string(),
        subtitle: format!(
            "{} prioritized outlier URLs requiring triage",
            rows.len()
        ),
        columns: vec![
            "Category".to_string(),
            "Status".to_string(),
            "URL".to_string(),
            "Depth".to_string(),
            "TTFB (ms)".to_string(),
            "Words".to_string(),
            "Issues".to_string(),
            "Title".to_string(),
        ],
        rows,
        searchable: true,
        initial_limit: 25,
    }
}

fn build_page_directives_card(
    detail: &PageInspectorData,
    hops: &[crawl_store::PathHop],
    digest: &PageDigest,
    structured: Option<&StructuredDataAnalysis>,
) -> ReportSection {
    let row = &detail.row;
    let check_tone = |label: &str| -> ReportTone {
        digest
            .checklist
            .iter()
            .find(|c| c.label == label)
            .map(|c| match c.status {
                CheckStatus::Pass => ReportTone::Healthy,
                CheckStatus::Warn => ReportTone::Caution,
                CheckStatus::Fail => ReportTone::AtRisk,
            })
            .unwrap_or(ReportTone::Neutral)
    };

    let title_val = match row.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => format!("{t} ({} chars)", t.chars().count()),
        None => "Missing".to_string(),
    };
    let meta_val = match detail
        .meta_description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(m) => format!("{m} ({} chars)", m.chars().count()),
        None => "Missing".to_string(),
    };
    let h1_val = row
        .h1
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "Missing".to_string());
    let canon_val = detail
        .canonical_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "None".to_string());
    let robots_val = detail
        .robots_meta
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "index, follow (default)".to_string());

    let mut kv_rows = vec![
        ("URL".to_string(), row.url.clone(), ReportTone::Neutral),
        (
            "Final URL".to_string(),
            row.final_url.clone(),
            if row.final_url != row.url {
                ReportTone::Caution
            } else {
                ReportTone::Healthy
            },
        ),
        ("Title Tag".to_string(), title_val, check_tone("Title")),
        ("Meta Description".to_string(), meta_val, check_tone("Meta")),
        ("H1 Heading".to_string(), h1_val, check_tone("H1")),
        ("Canonical URL".to_string(), canon_val, check_tone("Canonical")),
        ("Robots Directives".to_string(), robots_val, check_tone("Index")),
        (
            "Images & Alt Text".to_string(),
            format!(
                "{} total · {} missing alt",
                detail.images_count, detail.images_missing_alt
            ),
            check_tone("Img Alt"),
        ),
    ];

    if !hops.is_empty() {
        let path_trail = hops
            .iter()
            .map(|h| short_url_path(&h.url))
            .collect::<Vec<_>>()
            .join(" -> ");
        kv_rows.push((
            "Shortest Crawl Path".to_string(),
            path_trail,
            if hops.len() > 4 {
                ReportTone::Caution
            } else {
                ReportTone::Healthy
            },
        ));
    }

    if let Some(sd) = structured.filter(|s| s.has_source_html) {
        kv_rows.push((
            "Social Cards (OG / Twitter)".to_string(),
            format!("{}% complete", sd.social.card_completeness_pct),
            if sd.social.card_completeness_pct >= 80 {
                ReportTone::Healthy
            } else {
                ReportTone::Caution
            },
        ));
        if !sd.discovery.hreflang_links.is_empty() {
            kv_rows.push((
                "Hreflang Alternates".to_string(),
                format!(
                    "{} link(s) · x-default: {}",
                    sd.discovery.hreflang_links.len(),
                    if sd.discovery.has_x_default {
                        "present"
                    } else {
                        "missing"
                    }
                ),
                if sd.discovery.has_x_default {
                    ReportTone::Healthy
                } else {
                    ReportTone::Caution
                },
            ));
        }
    }

    ReportSection::KeyValueCard {
        id: "card-page-directives".to_string(),
        title: "Search Snippet & Technical Directives".to_string(),
        subtitle: "Rendered metadata, crawl directives, canonical target, and discovery signals."
            .to_string(),
        rows: kv_rows,
    }
}

/// Collect up to `max_rows` rows across all 6 BFS depth buckets (`D0..D4+, SHELF`), keeping every
/// non-empty depth bucket represented so clicking any Click Depth bar always cross-filters cleanly.
fn collect_balanced_depth_rows(
    store: &CrawlStore,
    run_id: i64,
    template_id: Option<&str>,
    max_rows: usize,
) -> Result<Vec<Vec<CellValue>>, AppError> {
    let buckets = store.list_pages_by_depth_buckets(run_id, template_id, max_rows)?;
    let total_available: usize = buckets.iter().map(Vec::len).sum();
    let per_bucket: Vec<(usize, Vec<SamplePageSummary>)> =
        buckets.into_iter().enumerate().collect();

    let mut out = Vec::with_capacity(total_available.min(max_rows));
    if total_available <= max_rows {
        for (bucket, pages) in per_bucket {
            let depth_label = depth_bucket_label(bucket);
            for p in pages {
                out.push(sample_page_to_url_row(p, depth_label));
            }
        }
        return Ok(out);
    }

    // Proportional allocation with a minimum floor so no non-empty depth bucket gets dropped.
    let mut cursors = [0usize; 6];
    let non_empty = per_bucket.iter().filter(|(_, v)| !v.is_empty()).count().max(1);
    let floor_per_bucket = (max_rows / (non_empty * 3)).max(1);

    for (bucket, pages) in &per_bucket {
        let take = pages.len().min(floor_per_bucket).min(max_rows - out.len());
        let depth_label = depth_bucket_label(*bucket);
        for p in pages.iter().take(take) {
            out.push(sample_page_to_url_row(p.clone(), depth_label));
        }
        cursors[*bucket] = take;
    }

    // Fill remaining budget round-robin across buckets that still have pages.
    while out.len() < max_rows {
        let mut progressed = false;
        for (bucket, pages) in &per_bucket {
            if out.len() >= max_rows {
                break;
            }
            let idx = cursors[*bucket];
            if idx < pages.len() {
                out.push(sample_page_to_url_row(
                    pages[idx].clone(),
                    depth_bucket_label(*bucket),
                ));
                cursors[*bucket] = idx + 1;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    Ok(out)
}

fn sample_page_to_url_row(p: SamplePageSummary, depth_label: &str) -> Vec<CellValue> {
    vec![
        CellValue::Int(i64::from(p.status_code)),
        CellValue::Text(p.url),
        CellValue::Text(p.role_tag),
        CellValue::Text(depth_label.to_string()),
        CellValue::Int(p.response_time_ms as i64),
        CellValue::Int(i64::from(p.word_count)),
        CellValue::Int(p.issues_count as i64),
        opt_text(p.title),
    ]
}

// ---------------------------------------------------------------------------
// Utility Helpers
// ---------------------------------------------------------------------------

fn resolve_run_metadata(
    store: &CrawlStore,
    run_id: i64,
    total_pages: usize,
) -> Result<(String, String), AppError> {
    let runs = store.list_runs()?;
    if let Some(run) = runs.into_iter().find(|r| r.id == run_id) {
        let host = short_host_label(&run.start_url);
        let run_label = if run.started_at_unix_ms > 0 {
            format!(
                "Run #{run_id} · {}",
                format_unix_ms_short(run.started_at_unix_ms)
            )
        } else {
            format!("Run #{run_id} · {total_pages} pages")
        };
        Ok((host, run_label))
    } else {
        Ok((String::new(), format!("Run #{run_id} · {total_pages} pages")))
    }
}

fn status_filter_slug(filter: StatusFilter) -> Option<&'static str> {
    match filter {
        StatusFilter::All => None,
        StatusFilter::Ok2xx => Some("2xx"),
        StatusFilter::Redirect3xx => Some("3xx"),
        StatusFilter::ClientError4xx => Some("4xx"),
        StatusFilter::ServerError5xx => Some("5xx"),
        StatusFilter::WithIssues => Some("issues"),
    }
}

fn status_filter_label(filter: StatusFilter) -> Option<&'static str> {
    match filter {
        StatusFilter::All => None,
        StatusFilter::Ok2xx => Some("2xx OK"),
        StatusFilter::Redirect3xx => Some("3xx Redirects"),
        StatusFilter::ClientError4xx => Some("4xx Client Errors"),
        StatusFilter::ServerError5xx => Some("5xx Server Errors"),
        StatusFilter::WithIssues => Some("With Issues"),
    }
}

fn outlier_columns() -> Vec<String> {
    vec![
        "Status".to_string(),
        "URL".to_string(),
        "Depth".to_string(),
        "TTFB (ms)".to_string(),
        "Words".to_string(),
        "Issues".to_string(),
        "Critical".to_string(),
        "Title".to_string(),
    ]
}

#[allow(clippy::too_many_arguments)]
fn outlier_table_row(
    status_code: u16,
    url: String,
    depth: u32,
    response_time_ms: u64,
    word_count: u32,
    issues_count: usize,
    critical_count: usize,
    title: Option<String>,
) -> Vec<CellValue> {
    vec![
        CellValue::Int(i64::from(status_code)),
        CellValue::Text(url),
        CellValue::Int(i64::from(depth)),
        CellValue::Int(response_time_ms as i64),
        CellValue::Int(i64::from(word_count)),
        CellValue::Int(issues_count as i64),
        CellValue::Int(critical_count as i64),
        opt_text(title),
    ]
}

fn page_callouts_columns() -> Vec<String> {
    vec![
        "Status".to_string(),
        "Category".to_string(),
        "Headline".to_string(),
        "Detail".to_string(),
        "Explanation".to_string(),
        "Fix Hint".to_string(),
    ]
}

fn root_cause_to_finding(rc: &RootCause) -> ReportFinding {
    let detail = rc
        .proof_lines
        .first()
        .cloned()
        .unwrap_or_else(|| {
            format!(
                "Primary depth: {} · Sample: {}",
                depth_bucket_label(rc.primary_depth_bucket),
                rc.sample_urls.first().map(String::as_str).unwrap_or("-")
            )
        });
    let fix_hint = extract_root_cause_fix_hint(rc);
    ReportFinding {
        severity: issue_severity_label(rc.severity).to_string(),
        category: format!("{} · {}", rc.template_id, rc.issue_code),
        title: rc.title.clone(),
        detail,
        affected: format!(
            "{} URLs ({:.1}% of template)",
            rc.affected_urls, rc.affected_pct_of_template
        ),
        fix_hint,
    }
}

fn extract_root_cause_fix_hint(rc: &RootCause) -> String {
    if let Some(line) = rc.proof_lines.iter().find(|l| {
        let low = l.to_ascii_lowercase();
        low.starts_with("action:")
            || low.starts_with("fix:")
            || low.starts_with("recommended")
    }) {
        return line.clone();
    }
    if let Some(line) = rc
        .fix_ticket_markdown
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("- **Suggested") || l.starts_with("- **Action") || l.starts_with("- **Fix"))
    {
        return line.trim_start_matches("- ").replace("**", "");
    }
    default_fix_hint_for_code(&rc.issue_code).to_string()
}

fn default_fix_hint_for_code(code: &str) -> &'static str {
    match code {
        "http_4xx" => "Restore removed URLs, redirect retired slugs with 301, or update internal links pointing here.",
        "http_5xx" => "Inspect origin server logs and re-fetch live to resolve 5xx failures.",
        "canonical_mismatch" => "Update the rel=canonical tag in this template to point to the live canonical production URL.",
        "redirect_chain" => "Update internal links to point directly to the final destination URL to collapse multi-hop redirects.",
        "missing_meta_description" => "Add unique, concise meta descriptions (135-155 chars) in this template.",
        "missing_h1" => "Ensure each page in this template renders one descriptive H1 heading.",
        "missing_title" => "Populate a unique <title> tag (<=60 chars) in this template.",
        "images_missing_alt" => "Add descriptive alt attributes to informative images or empty alt=\"\" to decorative icons.",
        "crawl_trap" => "Block faceted query parameters via robots.txt / Live Weir or canonicalize to the clean base URL.",
        _ => "Inspect sample URLs in this template and deploy a template-level fix, then re-verify.",
    }
}

fn compute_weighted_avg_depth(templates: &[TemplateColumn]) -> f64 {
    let total_pages: usize = templates.iter().map(|t| t.total_pages).sum();
    if total_pages == 0 {
        return 0.0;
    }
    let weighted: f64 = templates
        .iter()
        .map(|t| f64::from(t.avg_depth) * (t.total_pages as f64))
        .sum();
    weighted / total_pages as f64
}

/// Canonical 0..=100 template health score shared across Templates Hub UI and exported reports.
#[must_use]
pub fn template_health_score(tpl: &TemplateColumn) -> f32 {
    let c = &tpl.contract;
    let contract_avg = (c.title_ok_pct
        + c.h1_ok_pct
        + c.canonical_ok_pct
        + c.indexable_ok_pct
        + c.meta_desc_ok_pct
        + c.alt_text_ok_pct
        + c.fast_ok_pct)
        / 7.0;
    let total = tpl.total_pages.max(1) as f32;
    let crit_pen = (tpl.critical_pages as f32 / total) * 35.0;
    let warn_pen = (tpl.warning_pages as f32 / total) * 12.0;
    let trap_pen = if tpl.is_param_trap { 15.0 } else { 0.0 };
    (contract_avg - crit_pen - warn_pen - trap_pen).clamp(0.0, 100.0)
}

fn contract_kv(label: &str, pct_val: f32) -> (String, String, ReportTone) {
    let tone = if pct_val >= 90.0 {
        ReportTone::Healthy
    } else if pct_val >= 70.0 {
        ReportTone::Caution
    } else {
        ReportTone::AtRisk
    };
    (label.to_string(), format!("{pct_val:.1}%"), tone)
}

fn map_verdict_tone(tone: VerdictTone) -> ReportTone {
    match tone {
        VerdictTone::Healthy => ReportTone::Healthy,
        VerdictTone::Caution => ReportTone::Caution,
        VerdictTone::AtRisk => ReportTone::AtRisk,
    }
}

fn issue_severity_label(severity: IssueSeverity) -> &'static str {
    match severity {
        IssueSeverity::Critical => "Critical",
        IssueSeverity::Warning => "Warning",
        IssueSeverity::Info => "Info",
    }
}

fn check_status_label(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Fail => "Fail",
        CheckStatus::Warn => "Warn",
        CheckStatus::Pass => "Pass",
    }
}

fn content_lint_severity_label(severity: ContentLintSeverity) -> &'static str {
    match severity {
        ContentLintSeverity::Critical => "Critical",
        ContentLintSeverity::Warning => "Warning",
        ContentLintSeverity::Info => "Info",
    }
}

fn schema_severity_label(severity: SchemaSeverity) -> &'static str {
    match severity {
        SchemaSeverity::Error => "Error",
        SchemaSeverity::Warning => "Warning",
        SchemaSeverity::Info => "Info",
    }
}

fn rich_result_status_label(rr: &RichResultEligibility) -> &'static str {
    if rr.eligible {
        "Eligible"
    } else if !rr.invalid_fields.is_empty() {
        "Invalid"
    } else {
        "Incomplete"
    }
}

fn schema_entity_status_label(status: SchemaEntityStatus) -> &'static str {
    match status {
        SchemaEntityStatus::Eligible => "Eligible",
        SchemaEntityStatus::Warnings => "Warnings",
        SchemaEntityStatus::Invalid => "Invalid",
        SchemaEntityStatus::Informational => "Informational",
    }
}

fn depth_bucket_label(bucket: usize) -> &'static str {
    DEPTH_LABELS.get(bucket).copied().unwrap_or("SHELF")
}

fn placement_label(in_boilerplate_landmark: bool) -> &'static str {
    if in_boilerplate_landmark {
        "Nav / Chrome"
    } else {
        "Editorial"
    }
}

fn pct(part: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        (part as f64 / total as f64) * 100.0
    }
}

fn opt_text(value: Option<String>) -> CellValue {
    match value {
        Some(s) if !s.trim().is_empty() => CellValue::Text(s),
        _ => CellValue::Empty,
    }
}

fn text_or_empty(value: &str) -> CellValue {
    if value.trim().is_empty() {
        CellValue::Empty
    } else {
        CellValue::Text(value.to_string())
    }
}

fn join_or_empty(values: &[String]) -> CellValue {
    let non_empty: Vec<&str> = values
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if non_empty.is_empty() {
        CellValue::Empty
    } else {
        CellValue::Text(non_empty.join(", "))
    }
}

fn slugify_segment(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "root".to_string()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crawl_export::{ExportFormat, ReportOptions, ReportScope, ReportSection};

    use super::*;
    use crate::AppHandle;

    fn temp_export_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ag-crawl-report-tests-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp export dir");
        dir
    }

    #[test]
    fn chart_export_kind_slugs_and_labels_are_clean() {
        assert_eq!(ChartExportKind::ClickDepth.suggested_slug(), "click-depth");
        assert_eq!(ChartExportKind::Templates.suggested_slug(), "templates");
        assert_eq!(ChartExportKind::RootCauses.suggested_slug(), "root-causes");
        assert_eq!(
            ChartExportKind::LatencyHistogram.suggested_slug(),
            "ttfb-latency"
        );
        assert_eq!(
            ChartExportKind::LinkCorridors.suggested_slug(),
            "link-corridors"
        );
        assert_eq!(
            ChartExportKind::PageOutlinks { page_id: 42 }.suggested_slug(),
            "outgoing-links"
        );
        assert_eq!(
            ChartExportKind::PageSchemaEntities { page_id: 42 }.suggested_slug(),
            "schema-entities"
        );
        assert_eq!(
            ChartExportKind::CorridorLinks {
                from_template: "/guides/*".to_string(),
                to_template: "/products/*".to_string(),
            }
            .suggested_slug(),
            "corridor-guides-to-products"
        );
        assert!(!ChartExportKind::ClickDepth.display_label().contains('\u{2014}'));
    }

    #[test]
    fn build_chart_sheet_covers_core_charts_and_page_tables() {
        let app = AppHandle::open_in_memory().expect("open in memory");
        let sounding_run = app.seed_sounding_demo_run(true).expect("seed sounding");

        let sounding = app.sounding_report(sounding_run, None).expect("sounding");
        let click_depth = app
            .build_chart_sheet(sounding_run, &ChartExportKind::ClickDepth)
            .expect("click depth sheet");
        assert_eq!(
            click_depth.columns,
            vec![
                "Template",
                "D0",
                "D1",
                "D2",
                "D3",
                "D4+",
                "SHELF (Unlinked)",
                "Total",
                "Avg Depth",
                "Share %"
            ]
        );
        assert_eq!(click_depth.rows.len(), sounding.templates.len());
        assert!(
            !click_depth
                .rows
                .iter()
                .any(|r| r.first() == Some(&CellValue::Text("Site Total".to_string()))),
            "sheet_click_depth must not include synthetic Site Total row"
        );

        let templates = app
            .build_chart_sheet(sounding_run, &ChartExportKind::Templates)
            .expect("templates sheet");
        assert_eq!(templates.columns.len(), 15);
        assert_eq!(templates.columns[14], "Health Score");
        assert_eq!(templates.rows.len(), sounding.templates.len());
        for (row, tpl) in templates.rows.iter().zip(&sounding.templates) {
            let expected = template_health_score(tpl).round().clamp(0.0, 100.0) as i64;
            assert_eq!(row[14], CellValue::Int(expected));
        }

        let root_causes = app
            .build_chart_sheet(sounding_run, &ChartExportKind::RootCauses)
            .expect("root causes sheet");
        assert_eq!(
            root_causes.columns,
            vec![
                "Rank",
                "Severity",
                "Title",
                "Template",
                "Issue Code",
                "Affected URLs",
                "Template %",
                "Primary Depth",
                "Sample URL"
            ]
        );
        assert!(!root_causes.rows.is_empty());

        let latency = app
            .build_chart_sheet(sounding_run, &ChartExportKind::LatencyHistogram)
            .expect("latency sheet");
        assert_eq!(latency.rows.len(), 5);
        assert_eq!(
            latency.columns,
            vec![
                "TTFB Bucket",
                "Pages",
                "Share %",
                "Site p50 (ms)",
                "Site p95 (ms)"
            ]
        );

        let corridors = app
            .build_chart_sheet(sounding_run, &ChartExportKind::LinkCorridors)
            .expect("corridors sheet");
        assert_eq!(
            corridors.columns,
            vec![
                "From Template",
                "To Template",
                "Links",
                "Has Redirects",
                "Sample Anchor"
            ]
        );
        assert!(!corridors.rows.is_empty());

        // PageOutlinks on seeded sounding run home page (has internal + probed external links).
        let home_id = app
            .find_page_id_by_url(sounding_run, "https://example-shop.test/")
            .expect("find home")
            .expect("home id");
        let outlinks = app
            .build_chart_sheet(sounding_run, &ChartExportKind::PageOutlinks { page_id: home_id })
            .expect("outlinks sheet");
        assert_eq!(
            outlinks.columns,
            vec!["Status", "Target URL", "Final URL", "Anchor Text", "Rel", "Type"]
        );
        assert!(!outlinks.rows.is_empty());

        // PageSchemaEntities on healthy catalog run (contains rich JSON-LD HTML snapshots).
        let catalog_run = app
            .seed_healthy_skewed_demo_run()
            .expect("seed healthy catalog");
        let app1_id = app
            .find_page_id_by_url(catalog_run, "https://example-catalog.test/software/app-1")
            .expect("find app-1")
            .expect("app-1 id");
        let schema_entities = app
            .build_chart_sheet(
                catalog_run,
                &ChartExportKind::PageSchemaEntities { page_id: app1_id },
            )
            .expect("schema entities sheet");
        assert_eq!(
            schema_entities.columns,
            vec![
                "Syntax",
                "@type",
                "Depth",
                "Parent Property",
                "Status",
                "Required Present",
                "Required Total",
                "Recommended Present",
                "Recommended Total",
                "Properties Count",
                "Property Issues"
            ]
        );
        assert!(!schema_entities.rows.is_empty());

        // Remaining chart kinds: OutliersSlow, OutliersDeep, OutliersIssues, ContentDepth,
        // CorridorLinks, DepthBucketPages, UrlLedger, TemplateContentBlueprint,
        // TemplateSchemaBlueprint, PageContentSections, PageInlinks, PageHistory.
        let slow = app
            .build_chart_sheet(sounding_run, &ChartExportKind::OutliersSlow)
            .expect("outliers slow");
        assert_eq!(slow.columns.len(), 8);
        assert!(!slow.rows.is_empty());

        let deep = app
            .build_chart_sheet(sounding_run, &ChartExportKind::OutliersDeep)
            .expect("outliers deep");
        assert_eq!(deep.columns.len(), 8);
        assert!(!deep.rows.is_empty());

        let issues = app
            .build_chart_sheet(sounding_run, &ChartExportKind::OutliersIssues)
            .expect("outliers issues");
        assert_eq!(issues.columns.len(), 8);
        assert!(!issues.rows.is_empty());

        let word_depth = app
            .build_chart_sheet(sounding_run, &ChartExportKind::ContentDepth)
            .expect("content depth");
        assert_eq!(
            word_depth.columns,
            vec!["Word Range", "Pages", "Share %", "Site Median Words"]
        );
        assert_eq!(word_depth.rows.len(), 3);

        let first_corridor = corridors.rows.first().expect("at least one corridor");
        if let (CellValue::Text(from_tpl), CellValue::Text(to_tpl)) =
            (&first_corridor[0], &first_corridor[1])
        {
            let corridor_links = app
                .build_chart_sheet(
                    sounding_run,
                    &ChartExportKind::CorridorLinks {
                        from_template: from_tpl.clone(),
                        to_template: to_tpl.clone(),
                    },
                )
                .expect("corridor links");
            assert_eq!(
                corridor_links.columns,
                vec!["Source URL", "Target URL", "Target Status", "Anchor Text", "Placement"]
            );
            assert!(!corridor_links.rows.is_empty());
        }

        let depth_pages = app
            .build_chart_sheet(
                catalog_run,
                &ChartExportKind::DepthBucketPages {
                    depth_bucket: Some(5),
                    template_id: Some("/software/*".to_string()),
                },
            )
            .expect("depth bucket pages");
        assert_eq!(depth_pages.columns.len(), 8);
        assert!(!depth_pages.rows.is_empty());

        let ledger = app
            .build_chart_sheet(
                catalog_run,
                &ChartExportKind::UrlLedger {
                    template_scope: Some("/software/*".to_string()),
                    issue_scope: None,
                    status_filter: StatusFilter::All,
                    search: None,
                    min_ttfb_ms: None,
                    max_ttfb_ms: None,
                },
            )
            .expect("url ledger");
        assert_eq!(ledger.columns.len(), 13);
        assert_eq!(ledger.rows.len(), 90);

        let content_bp = app
            .build_chart_sheet(
                catalog_run,
                &ChartExportKind::TemplateContentBlueprint {
                    template_id: "/software/*".to_string(),
                },
            )
            .expect("template content blueprint");
        assert_eq!(
            content_bp.columns,
            vec!["Section Heading", "Coverage %", "Pages Present", "Median Words"]
        );
        assert!(!content_bp.rows.is_empty());

        let schema_bp = app
            .build_chart_sheet(
                catalog_run,
                &ChartExportKind::TemplateSchemaBlueprint {
                    template_id: "/software/*".to_string(),
                },
            )
            .expect("template schema blueprint");
        assert_eq!(
            schema_bp.columns,
            vec!["Schema @type", "Pages Present", "Pages Eligible", "Pages With Errors"]
        );
        assert!(!schema_bp.rows.is_empty());

        let sections = app
            .build_chart_sheet(
                catalog_run,
                &ChartExportKind::PageContentSections { page_id: app1_id },
            )
            .expect("page content sections");
        assert_eq!(sections.columns.len(), 8);
        assert!(!sections.rows.is_empty());

        let inlinks = app
            .build_chart_sheet(
                catalog_run,
                &ChartExportKind::PageInlinks { page_id: app1_id },
            )
            .expect("page inlinks");
        assert_eq!(
            inlinks.columns,
            vec!["Source Status", "Source URL", "Anchor Text", "Placement"]
        );
        assert!(!inlinks.rows.is_empty());

        let history = app
            .build_chart_sheet(
                catalog_run,
                &ChartExportKind::PageHistory { page_id: app1_id },
            )
            .expect("page history");
        assert_eq!(history.columns.len(), 10);
        assert!(!history.rows.is_empty());
    }

    #[test]
    fn export_chart_writes_csv_xlsx_txt_and_json_files() {
        let app = AppHandle::open_in_memory().expect("open in memory");
        let run_id = app.seed_sounding_demo_run(false).expect("seed sounding");
        let dir = temp_export_dir("chart-export");

        for (format, name) in [
            (ExportFormat::Csv, "click-depth.csv"),
            (ExportFormat::Xlsx, "click-depth.xlsx"),
            (ExportFormat::Txt, "click-depth.txt"),
            (ExportFormat::Json, "click-depth.json"),
        ] {
            let out_path = dir.join(name);
            let res = app
                .export_chart(run_id, &ChartExportKind::ClickDepth, format, &out_path)
                .expect("export chart");
            assert_eq!(res.format, format);
            assert!(res.bytes_written > 0);
            assert!(res.rows_exported >= 2);
            assert!(out_path.exists());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_report_generates_valid_html_xlsx_and_txt_for_site_template_and_page() {
        let app = AppHandle::open_in_memory().expect("open in memory");
        let run_id = app
            .seed_healthy_skewed_demo_run()
            .expect("seed healthy catalog");
        let app1_id = app
            .find_page_id_by_url(run_id, "https://example-catalog.test/software/app-1")
            .expect("find app-1")
            .expect("app-1 id");

        let dir = temp_export_dir("all-targets");
        let opts = ReportOptions::default();

        // 1. Site report -> HTML, XLSX, TXT, JSON, CSV
        let site_req = ReportRequest::site();
        let site_doc = app
            .build_report_document(run_id, &site_req)
            .expect("build site doc");
        assert_eq!(site_doc.scope, ReportScope::Site);
        let click_depth_section = site_doc
            .sections
            .iter()
            .find(|s| s.id() == "chart-click-depth")
            .expect("chart-click-depth section");
        match click_depth_section {
            ReportSection::StackedBarChart(spec) => {
                assert_eq!(spec.filter_table_id.as_deref(), Some("table-urls"));
                assert_eq!(spec.filter_column_index, Some(3));
            }
            other => panic!("expected StackedBarChart, got {other:?}"),
        }

        let urls_table = site_doc
            .sections
            .iter()
            .find(|s| s.id() == "table-urls")
            .expect("table-urls section");
        match urls_table {
            ReportSection::DataTable(spec) => {
                assert_eq!(spec.columns.get(3).map(String::as_str), Some("Depth"));
                assert!(!spec.rows.is_empty());
                for row in &spec.rows {
                    match row.get(3) {
                        Some(CellValue::Text(d)) => assert!(
                            DEPTH_LABELS.contains(&d.as_str()),
                            "unexpected depth bucket value: {d}"
                        ),
                        other => panic!("expected depth label text at col 3, got {other:?}"),
                    }
                }
            }
            other => panic!("expected DataTable, got {other:?}"),
        }

        let site_html_path = dir.join("site.html");
        let html_res = app
            .export_report(run_id, &site_req, ExportFormat::Html, &opts, &site_html_path)
            .expect("export site html");
        assert!(html_res.bytes_written > 1000);
        let html_text = fs::read_to_string(&site_html_path).expect("read site html");
        assert!(html_text.contains("ag-report-data"));
        assert!(html_text.contains("chart-click-depth"));
        assert!(html_text.contains("AnchorGenius"));

        let site_xlsx_path = dir.join("site.xlsx");
        let xlsx_res = app
            .export_report(run_id, &site_req, ExportFormat::Xlsx, &opts, &site_xlsx_path)
            .expect("export site xlsx");
        assert!(xlsx_res.bytes_written > 500);
        let xlsx_bytes = fs::read(&site_xlsx_path).expect("read site xlsx");
        assert_eq!(&xlsx_bytes[..2], b"PK");

        let site_txt_path = dir.join("site.txt");
        let txt_res = app
            .export_report(run_id, &site_req, ExportFormat::Txt, &opts, &site_txt_path)
            .expect("export site txt");
        assert!(txt_res.bytes_written > 200);
        let txt_content = fs::read_to_string(&site_txt_path).expect("read site txt");
        assert!(txt_content.contains("Site Report"));
        assert!(txt_content.contains("Click Depth Architecture"));

        let site_json_path = dir.join("site.json");
        let json_res = app
            .export_report(run_id, &site_req, ExportFormat::Json, &opts, &site_json_path)
            .expect("export site json");
        assert!(json_res.bytes_written > 200);

        let site_csv_path = dir.join("site.csv");
        let csv_res = app
            .export_report(run_id, &site_req, ExportFormat::Csv, &opts, &site_csv_path)
            .expect("export site csv");
        assert!(csv_res.rows_exported > 0);

        // 2. Template report -> HTML, XLSX, TXT
        let tpl_req = ReportRequest::template("/software/*");
        let tpl_html_path = dir.join("template.html");
        let tpl_html = app
            .export_report(run_id, &tpl_req, ExportFormat::Html, &opts, &tpl_html_path)
            .expect("export template html");
        assert!(tpl_html.bytes_written > 1000);
        let tpl_html_text = fs::read_to_string(&tpl_html_path).expect("read tpl html");
        assert!(tpl_html_text.contains("ag-report-data"));
        assert!(tpl_html_text.contains("Template Report"));
        assert!(tpl_html_text.contains("/software/*"));

        let tpl_xlsx_path = dir.join("template.xlsx");
        app.export_report(run_id, &tpl_req, ExportFormat::Xlsx, &opts, &tpl_xlsx_path)
            .expect("export template xlsx");
        assert_eq!(&fs::read(&tpl_xlsx_path).expect("read tpl xlsx")[..2], b"PK");

        let tpl_txt_path = dir.join("template.txt");
        app.export_report(run_id, &tpl_req, ExportFormat::Txt, &opts, &tpl_txt_path)
            .expect("export template txt");
        let tpl_txt = fs::read_to_string(&tpl_txt_path).expect("read tpl txt");
        assert!(tpl_txt.contains("Template Report"));
        assert!(tpl_txt.contains("Template Content Blueprint"));

        // 3. Page report -> HTML, XLSX, TXT
        let page_req = ReportRequest::page(app1_id);
        let page_html_path = dir.join("page.html");
        let page_html = app
            .export_report(run_id, &page_req, ExportFormat::Html, &opts, &page_html_path)
            .expect("export page html");
        assert!(page_html.bytes_written > 1000);
        let page_html_text = fs::read_to_string(&page_html_path).expect("read page html");
        assert!(page_html_text.contains("ag-report-data"));
        assert!(page_html_text.contains("Page Report"));
        assert!(page_html_text.contains("Schema Entities"));

        let page_xlsx_path = dir.join("page.xlsx");
        app.export_report(run_id, &page_req, ExportFormat::Xlsx, &opts, &page_xlsx_path)
            .expect("export page xlsx");
        assert_eq!(
            &fs::read(&page_xlsx_path).expect("read page xlsx")[..2],
            b"PK"
        );

        let page_txt_path = dir.join("page.txt");
        app.export_report(run_id, &page_req, ExportFormat::Txt, &opts, &page_txt_path)
            .expect("export page txt");
        let page_txt = fs::read_to_string(&page_txt_path).expect("read page txt");
        assert!(page_txt.contains("Page Report"));
        assert!(page_txt.contains("Outgoing Links"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dedicated_outlier_chart_variants_filter_and_sort_accurately() {
        assert_eq!(ChartExportKind::OutliersBroken.suggested_slug(), "broken-pages");
        assert_eq!(ChartExportKind::OutliersRedirects.suggested_slug(), "redirect-pages");
        assert_eq!(ChartExportKind::OutliersThin.suggested_slug(), "thin-pages");
        assert_eq!(ChartExportKind::OutliersMissingAlt.suggested_slug(), "missing-alt-pages");
        for kind in [
            ChartExportKind::OutliersBroken,
            ChartExportKind::OutliersRedirects,
            ChartExportKind::OutliersThin,
            ChartExportKind::OutliersMissingAlt,
        ] {
            assert!(!kind.display_label().is_empty());
            assert!(!kind.display_label().contains('\u{2014}'));
        }

        let mut store = CrawlStore::open_in_memory().expect("mem");
        let run_id = store.create_run("https://outliers.test/").expect("run");

        let make_page = |url: &str, status: u16, words: u32, missing_alt: u32, issues: Vec<crawl_engine::PageIssue>| {
            crawl_engine::CrawledPage {
                url: url.to_owned(),
                final_url: url.to_owned(),
                status_code: status,
                content_type: Some("text/html".into()),
                redirect_chain: Vec::new(),
                depth: 1,
                title: Some(format!("Title {url}")),
                meta_description: Some("Desc".into()),
                canonical_url: Some(url.to_owned()),
                robots_meta: None,
                h1: Some("Heading".into()),
                heading_count: 2,
                word_count: words,
                internal_links_count: 2,
                external_links_count: 0,
                images_count: missing_alt.max(1),
                images_missing_alt: missing_alt,
                json_ld_types: Vec::new(),
                links: Vec::new(),
                issues,
                response_time_ms: 150,
                raw_html_gzip: None,
                raw_html_sha256: None,
                fetched_at_unix_ms: 1_765_000_000_000,
            }
        };

        let issue = |code: &str, sev: IssueSeverity| crawl_engine::PageIssue {
            code: code.to_owned(),
            severity: sev,
            message: code.to_owned(),
        };

        // 1. Healthy long page (should not appear in broken, redirects, thin, or missing alt).
        store
            .record_page(run_id, &make_page("https://outliers.test/healthy", 200, 950, 0, vec![]))
            .expect("healthy");

        // 2. Broken 404 (thin word count, must appear in Broken, NOT in Thin because Thin requires Ok2xx).
        store
            .record_page(
                run_id,
                &make_page(
                    "https://outliers.test/missing-404",
                    404,
                    40,
                    0,
                    vec![issue("http_4xx", IssueSeverity::Critical)],
                ),
            )
            .expect("404");

        // 3. Broken 503 (must sort BEFORE 404 in OutliersBroken).
        store
            .record_page(
                run_id,
                &make_page(
                    "https://outliers.test/crash-503",
                    503,
                    20,
                    0,
                    vec![issue("http_5xx", IssueSeverity::Critical)],
                ),
            )
            .expect("503");

        // 4. Redirected page (200 final with 1 hop).
        let mut redir_hop = make_page(
            "https://outliers.test/moved-hop",
            200,
            180,
            0,
            vec![issue("redirect", IssueSeverity::Info)],
        );
        redir_hop.final_url = "https://outliers.test/healthy".into();
        redir_hop.redirect_chain = vec![crawl_engine::RedirectHop {
            url: "https://outliers.test/moved-hop".into(),
            status_code: 301,
        }];
        store.record_page(run_id, &redir_hop).expect("redir hop");

        // 5. Direct 302 redirect status.
        store
            .record_page(run_id, &make_page("https://outliers.test/moved-302", 302, 50, 0, vec![]))
            .expect("302");

        // 6. Thin 2xx page (120 words) + 2 issues + missing alt.
        store
            .record_page(
                run_id,
                &make_page(
                    "https://outliers.test/thin-120",
                    200,
                    120,
                    3,
                    vec![
                        issue("thin_content", IssueSeverity::Warning),
                        issue("images_missing_alt", IssueSeverity::Info),
                    ],
                ),
            )
            .expect("thin 120");

        // 7. Thin 2xx page (260 words) + 1 issue + missing alt.
        store
            .record_page(
                run_id,
                &make_page(
                    "https://outliers.test/thin-260",
                    200,
                    260,
                    1,
                    vec![issue("images_missing_alt", IssueSeverity::Info)],
                ),
            )
            .expect("thin 260");

        // 8. Long 2xx page with missing alt and 3 issues (sorts first in MissingAlt).
        store
            .record_page(
                run_id,
                &make_page(
                    "https://outliers.test/alt-heavy",
                    200,
                    800,
                    4,
                    vec![
                        issue("missing_meta_description", IssueSeverity::Warning),
                        issue("long_title", IssueSeverity::Warning),
                        issue("images_missing_alt", IssueSeverity::Info),
                    ],
                ),
            )
            .expect("alt heavy");

        let urls_of = |sheet: &ExportSheet| -> Vec<String> {
            sheet
                .rows
                .iter()
                .map(|r| match &r[1] {
                    CellValue::Text(u) => u.clone(),
                    other => panic!("expected URL text, got {other:?}"),
                })
                .collect()
        };

        // OutliersBroken: 503 then 404 (status DESC).
        let broken = build_chart_sheet(&store, run_id, &ChartExportKind::OutliersBroken)
            .expect("broken sheet");
        assert_eq!(
            urls_of(&broken),
            vec![
                "https://outliers.test/crash-503".to_string(),
                "https://outliers.test/missing-404".to_string(),
            ]
        );

        // OutliersRedirects: only redirected pages, status ASC (200-with-hop then 302).
        let redirects = build_chart_sheet(&store, run_id, &ChartExportKind::OutliersRedirects)
            .expect("redirects sheet");
        assert_eq!(
            urls_of(&redirects),
            vec![
                "https://outliers.test/moved-hop".to_string(),
                "https://outliers.test/moved-302".to_string(),
            ]
        );

        // OutliersThin: only Ok2xx with word_count <= 300, sorted word_count ASC.
        // Excludes 404, 503, 302, redirected 200-with-hop, and long pages.
        let thin = build_chart_sheet(&store, run_id, &ChartExportKind::OutliersThin)
            .expect("thin sheet");
        assert_eq!(
            urls_of(&thin),
            vec![
                "https://outliers.test/thin-120".to_string(),
                "https://outliers.test/thin-260".to_string(),
            ]
        );

        // OutliersMissingAlt: only pages with missing alt, sorted issues DESC.
        let missing_alt = build_chart_sheet(&store, run_id, &ChartExportKind::OutliersMissingAlt)
            .expect("missing alt sheet");
        assert_eq!(
            urls_of(&missing_alt),
            vec![
                "https://outliers.test/alt-heavy".to_string(),
                "https://outliers.test/thin-120".to_string(),
                "https://outliers.test/thin-260".to_string(),
            ]
        );
    }

    #[test]
    fn canonical_template_health_score_matches_contract_formula_and_template_report() {
        let app = AppHandle::open_in_memory().expect("open in memory");
        let run_id = app.seed_sounding_demo_run(false).expect("seed sounding");
        let sounding = app.sounding_report(run_id, None).expect("sounding");

        for tpl in &sounding.templates {
            let expected_f32 = {
                let c = &tpl.contract;
                let contract_avg = (c.title_ok_pct
                    + c.h1_ok_pct
                    + c.canonical_ok_pct
                    + c.indexable_ok_pct
                    + c.meta_desc_ok_pct
                    + c.alt_text_ok_pct
                    + c.fast_ok_pct)
                    / 7.0;
                let total = tpl.total_pages.max(1) as f32;
                let crit_pen = (tpl.critical_pages as f32 / total) * 35.0;
                let warn_pen = (tpl.warning_pages as f32 / total) * 12.0;
                let trap_pen = if tpl.is_param_trap { 15.0 } else { 0.0 };
                (contract_avg - crit_pen - warn_pen - trap_pen).clamp(0.0, 100.0)
            };
            let got_f32 = crate::template_health_score(tpl);
            assert!(
                (got_f32 - expected_f32).abs() < 1e-5,
                "template {}: expected {expected_f32}, got {got_f32}",
                tpl.id
            );

            let doc = app
                .build_report_document(run_id, &ReportRequest::template(tpl.id.clone()))
                .expect("template report");
            assert_eq!(
                doc.health_score,
                Some(got_f32.round().clamp(0.0, 100.0) as u8),
                "report health_score mismatch for template {}",
                tpl.id
            );
        }
    }

    #[test]
    fn nine_new_chart_export_kinds_build_non_empty_typed_sheets_with_pure_helper_parity() {
        let app = AppHandle::open_in_memory().expect("open in memory");
        let run_id = app.seed_sounding_demo_run(true).expect("seed sounding");

        let trail_id = app
            .find_page_id_by_url(run_id, "https://example-shop.test/products/trail-runner-v4")
            .expect("find trail")
            .expect("trail id");
        let slide_id = app
            .find_page_id_by_url(run_id, "https://example-shop.test/products/recovery-slide")
            .expect("find recovery-slide")
            .expect("recovery-slide id");

        let new_kinds = [
            ChartExportKind::PageCallouts { page_id: slide_id },
            ChartExportKind::PageEditorialLinks { page_id: trail_id },
            ChartExportKind::PageContentLints { page_id: trail_id },
            ChartExportKind::PageTopTerms { page_id: trail_id },
            ChartExportKind::PageRichResults { page_id: slide_id },
            ChartExportKind::PageSchemaFindings { page_id: slide_id },
            ChartExportKind::PageDiscovery { page_id: trail_id },
            ChartExportKind::TemplateContentOutliers {
                template_id: "/products/*".to_string(),
            },
            ChartExportKind::TemplateSchemaOutliers {
                template_id: "/products/*".to_string(),
            },
        ];

        for kind in &new_kinds {
            assert!(!kind.suggested_slug().is_empty());
            assert!(!kind.display_label().is_empty());
            assert!(!kind.display_label().contains('\u{2014}'));
        }
        assert_eq!(
            ChartExportKind::PageCallouts { page_id: slide_id }.suggested_slug(),
            "page-callouts"
        );
        assert_eq!(
            ChartExportKind::PageEditorialLinks { page_id: trail_id }.suggested_slug(),
            "editorial-links"
        );
        assert_eq!(
            ChartExportKind::PageContentLints { page_id: trail_id }.suggested_slug(),
            "content-lints"
        );
        assert_eq!(
            ChartExportKind::PageTopTerms { page_id: trail_id }.suggested_slug(),
            "top-terms"
        );
        assert_eq!(
            ChartExportKind::PageRichResults { page_id: slide_id }.suggested_slug(),
            "rich-results"
        );
        assert_eq!(
            ChartExportKind::PageSchemaFindings { page_id: slide_id }.suggested_slug(),
            "schema-findings"
        );
        assert_eq!(
            ChartExportKind::PageDiscovery { page_id: trail_id }.suggested_slug(),
            "page-discovery"
        );
        assert_eq!(
            ChartExportKind::TemplateContentOutliers {
                template_id: "/products/*".to_string(),
            }
            .suggested_slug(),
            "content-outliers-products"
        );
        assert_eq!(
            ChartExportKind::TemplateSchemaOutliers {
                template_id: "/products/*".to_string(),
            }
            .suggested_slug(),
            "schema-outliers-products"
        );

        // 1. PageCallouts
        let callouts = app
            .build_chart_sheet(run_id, &ChartExportKind::PageCallouts { page_id: slide_id })
            .expect("page callouts");
        assert_eq!(
            callouts.columns,
            vec!["Status", "Category", "Headline", "Detail", "Explanation", "Fix Hint"]
        );
        assert!(!callouts.rows.is_empty());

        // 2. PageEditorialLinks + 1:1 parity with sheet_page_editorial_links
        let trail_ca = app
            .page_content_analysis(trail_id)
            .expect("trail content analysis");
        let ed_links = app
            .build_chart_sheet(
                run_id,
                &ChartExportKind::PageEditorialLinks { page_id: trail_id },
            )
            .expect("editorial links");
        assert_eq!(
            ed_links.columns,
            vec!["Target URL", "Anchor Text", "Section", "Kind", "Target Host"]
        );
        assert!(!ed_links.rows.is_empty());
        assert_eq!(ed_links, sheet_page_editorial_links(trail_ca.as_ref()));

        // 3. PageContentLints + 1:1 parity with sheet_page_content_lints
        let lints = app
            .build_chart_sheet(
                run_id,
                &ChartExportKind::PageContentLints { page_id: trail_id },
            )
            .expect("content lints");
        assert_eq!(lints.columns, vec!["Severity", "Code", "Title", "Detail"]);
        assert!(!lints.rows.is_empty());
        assert_eq!(lints, sheet_page_content_lints(trail_ca.as_ref()));

        // 4. PageTopTerms + 1:1 parity with sheet_page_top_terms
        let terms = app
            .build_chart_sheet(run_id, &ChartExportKind::PageTopTerms { page_id: trail_id })
            .expect("top terms");
        assert_eq!(
            terms.columns,
            vec!["Term", "Occurrences", "In Title", "In H1", "In H2", "In Lead"]
        );
        assert!(!terms.rows.is_empty());
        assert!(matches!(terms.rows[0][1], CellValue::Int(_)));
        assert!(matches!(terms.rows[0][2], CellValue::Bool(_)));
        assert_eq!(terms, sheet_page_top_terms(trail_ca.as_ref()));

        // 5. PageRichResults + 1:1 parity with sheet_page_rich_results
        let slide_sd = app
            .page_structured_data(slide_id)
            .expect("slide structured data");
        let rich = app
            .build_chart_sheet(
                run_id,
                &ChartExportKind::PageRichResults { page_id: slide_id },
            )
            .expect("rich results");
        assert_eq!(
            rich.columns,
            vec![
                "Family",
                "Schema Type",
                "Status",
                "Syntax",
                "Missing Required",
                "Missing Recommended",
                "Invalid Fields",
            ]
        );
        assert!(!rich.rows.is_empty());
        assert_eq!(rich, sheet_page_rich_results(slide_sd.as_ref()));

        // 6. PageSchemaFindings + 1:1 parity with sheet_page_schema_findings
        let findings = app
            .build_chart_sheet(
                run_id,
                &ChartExportKind::PageSchemaFindings { page_id: slide_id },
            )
            .expect("schema findings");
        assert_eq!(
            findings.columns,
            vec!["Severity", "Code", "Message", "Entity / Source", "Remediation"]
        );
        assert!(!findings.rows.is_empty());
        assert_eq!(findings, sheet_page_schema_findings(slide_sd.as_ref()));

        // 7. PageDiscovery (contains both Hreflang and Feed rows)
        let trail_sd = app
            .page_structured_data(trail_id)
            .expect("trail structured data");
        let discovery = app
            .build_chart_sheet(
                run_id,
                &ChartExportKind::PageDiscovery { page_id: trail_id },
            )
            .expect("discovery");
        assert_eq!(
            discovery.columns,
            vec!["Kind", "Lang / Type", "URL", "Title / Notes"]
        );
        assert!(
            discovery
                .rows
                .iter()
                .any(|r| r[0] == CellValue::Text("Hreflang".to_string()))
        );
        assert!(
            discovery
                .rows
                .iter()
                .any(|r| r[0] == CellValue::Text("Feed".to_string()))
        );
        assert_eq!(discovery, sheet_page_discovery(trail_sd.as_ref()));

        // 8. TemplateContentOutliers + 1:1 parity with sheet_template_content_outliers
        let content_bp = app
            .template_content_blueprint(run_id, "/products/*")
            .expect("products content blueprint");
        let content_outliers = app
            .build_chart_sheet(
                run_id,
                &ChartExportKind::TemplateContentOutliers {
                    template_id: "/products/*".to_string(),
                },
            )
            .expect("content outliers");
        assert_eq!(
            content_outliers.columns,
            vec!["URL", "Body Words", "Signal %", "Missing Headings"]
        );
        assert!(!content_outliers.rows.is_empty());
        assert!(matches!(content_outliers.rows[0][1], CellValue::Int(_)));
        assert!(matches!(content_outliers.rows[0][2], CellValue::Pct(_)));
        assert_eq!(
            content_outliers,
            sheet_template_content_outliers(&content_bp)
        );

        // 9. TemplateSchemaOutliers + 1:1 parity with sheet_template_schema_outliers
        let schema_bp = app
            .template_schema_blueprint(run_id, "/products/*")
            .expect("products schema blueprint");
        let schema_outliers = app
            .build_chart_sheet(
                run_id,
                &ChartExportKind::TemplateSchemaOutliers {
                    template_id: "/products/*".to_string(),
                },
            )
            .expect("schema outliers");
        assert_eq!(
            schema_outliers.columns,
            vec!["URL", "Schema Score", "Reason"]
        );
        assert!(!schema_outliers.rows.is_empty());
        assert!(matches!(schema_outliers.rows[0][1], CellValue::Int(_)));
        assert_eq!(schema_outliers, sheet_template_schema_outliers(&schema_bp));

        // Unification check: ALL Outliers* variants share identical 8-column schema with sheet_outliers_pages.
        let expected_outlier_cols = sheet_outliers_pages("Test", None, &[]).columns;
        for kind in [
            ChartExportKind::OutliersSlow,
            ChartExportKind::OutliersDeep,
            ChartExportKind::OutliersIssues,
            ChartExportKind::OutliersBroken,
            ChartExportKind::OutliersRedirects,
            ChartExportKind::OutliersThin,
            ChartExportKind::OutliersMissingAlt,
        ] {
            let s = app.build_chart_sheet(run_id, &kind).expect("outlier sheet");
            assert_eq!(s.columns, expected_outlier_cols, "mismatch for {kind:?}");
        }
    }

    #[test]
    fn export_chart_filtered_writes_filtered_rows_and_filters_applied_provenance() {
        use std::io::Read as _;

        use crawl_export::TableViewSpec;
        use flate2::read::DeflateDecoder;

        fn extract_zip_entry(zip: &[u8], target_name: &str) -> Option<String> {
            let mut i = 0usize;
            while i + 30 <= zip.len() {
                if &zip[i..i + 4] != b"PK\x03\x04" {
                    break;
                }
                let comp_method = u16::from_le_bytes([zip[i + 8], zip[i + 9]]);
                let comp_size =
                    u32::from_le_bytes([zip[i + 18], zip[i + 19], zip[i + 20], zip[i + 21]])
                        as usize;
                let name_len = u16::from_le_bytes([zip[i + 26], zip[i + 27]]) as usize;
                let extra_len = u16::from_le_bytes([zip[i + 28], zip[i + 29]]) as usize;
                let name_start = i + 30;
                let data_start = name_start + name_len + extra_len;
                let data_end = data_start + comp_size;
                if data_end > zip.len() {
                    break;
                }
                let name = std::str::from_utf8(&zip[name_start..name_start + name_len]).ok()?;
                if name == target_name {
                    let slice = &zip[data_start..data_end];
                    if comp_method == 8 {
                        let mut dec = DeflateDecoder::new(slice);
                        let mut out = String::new();
                        dec.read_to_string(&mut out).ok()?;
                        return Some(out);
                    }
                    return String::from_utf8(slice.to_vec()).ok();
                }
                i = data_end;
            }
            None
        }

        let app = AppHandle::open_in_memory().expect("open in memory");
        let run_id = app.seed_sounding_demo_run(false).expect("seed sounding");
        let dir = temp_export_dir("chart-filtered");

        let kind = ChartExportKind::UrlLedger {
            template_scope: None,
            issue_scope: None,
            status_filter: StatusFilter::All,
            search: None,
            min_ttfb_ms: None,
            max_ttfb_ms: None,
        };
        let full_sheet = app.build_chart_sheet(run_id, &kind).expect("full sheet");
        assert!(full_sheet.rows.len() >= 10);

        // Build an active TableViewSpec: filter Status = 200, URL contains "/products/", sort Words desc.
        let mut view = TableViewSpec::default();
        view.toggle_value_filter(0, "Status", "200");
        view.set_contains_filter(1, "URL", "/products/");
        view.set_sort(5, "Words", true);
        view.context_filters
            .push(("Hub".to_string(), "URL Ledger".to_string()));

        // 1. XLSX embeds the "Filters Applied" worksheet as sheet2.
        let xlsx_path = dir.join("products-ledger.xlsx");
        let xlsx_res = app
            .export_chart_filtered(run_id, &kind, &view, ExportFormat::Xlsx, &xlsx_path)
            .expect("export filtered xlsx");
        assert_eq!(xlsx_res.total_rows, full_sheet.rows.len());
        assert_eq!(xlsx_res.rows_exported, 4);
        assert!(xlsx_res.filter_sheet_included);
        assert_eq!(xlsx_res.companion_filter_path, None);
        assert!(xlsx_res.bytes_written > 0);
        let xlsx_bytes = fs::read(&xlsx_path).expect("read xlsx");
        let wb_xml = extract_zip_entry(&xlsx_bytes, "xl/workbook.xml").expect("workbook.xml");
        assert!(wb_xml.contains("name=\"Filters Applied\""), "wb={wb_xml}");
        let sheet2_xml =
            extract_zip_entry(&xlsx_bytes, "xl/worksheets/sheet2.xml").expect("sheet2.xml");
        assert!(sheet2_xml.contains("Status"), "sheet2={sheet2_xml}");
        assert!(sheet2_xml.contains("/products/"), "sheet2={sheet2_xml}");
        assert!(sheet2_xml.contains("Words"), "sheet2={sheet2_xml}");

        // 2. CSV writes filtered data + companion -filters.csv provenance file.
        let csv_path = dir.join("products-ledger.csv");
        let csv_res = app
            .export_chart_filtered(run_id, &kind, &view, ExportFormat::Csv, &csv_path)
            .expect("export filtered csv");
        assert_eq!(csv_res.total_rows, full_sheet.rows.len());
        assert_eq!(csv_res.rows_exported, 4);
        assert!(csv_res.filter_sheet_included);
        let comp_path = csv_res
            .companion_filter_path
            .expect("companion -filters.csv path");
        assert!(comp_path.ends_with("products-ledger-filters.csv"));
        assert!(comp_path.exists());
        let csv_text = fs::read_to_string(&csv_path).expect("read csv");
        let csv_lines: Vec<&str> = csv_text.lines().collect();
        assert_eq!(csv_lines.len(), 5); // header + 4 matching product rows
        // Verify sorted by Words descending: carbon-racer-pro (780) -> trail-runner-v4 (640) -> recovery-slide (530) -> merino-ankle-sock (410).
        assert!(csv_lines[1].contains("carbon-racer-pro"));
        assert!(csv_lines[4].contains("merino-ankle-sock"));
        let comp_text = fs::read_to_string(&comp_path).expect("read companion csv");
        assert!(comp_text.contains("Column Filter,Status,equals,200"));
        assert!(comp_text.contains("/products/"));

        // 3. TXT appends "# Filters Applied" provenance table.
        let txt_path = dir.join("products-ledger.txt");
        let txt_res = app
            .export_chart_filtered(run_id, &kind, &view, ExportFormat::Txt, &txt_path)
            .expect("export filtered txt");
        assert!(txt_res.filter_sheet_included);
        assert_eq!(txt_res.companion_filter_path, None);
        let txt = fs::read_to_string(&txt_path).expect("read txt");
        assert!(txt.contains("# Filters Applied"), "txt={txt}");
        assert!(txt.contains("/products/"), "txt={txt}");

        // 4. Backward-compatible export_chart omits filter provenance when unfiltered.
        let unfiltered_csv = dir.join("unfiltered.csv");
        let unf_res = app
            .export_chart(run_id, &kind, ExportFormat::Csv, &unfiltered_csv)
            .expect("export unfiltered csv");
        assert_eq!(unf_res.rows_exported, full_sheet.rows.len());
        assert_eq!(unf_res.total_rows, full_sheet.rows.len());
        assert!(!unf_res.filter_sheet_included);
        assert_eq!(unf_res.companion_filter_path, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn url_ledger_export_supports_status_filter_search_serde_compat_and_25k_limit() {
        use crawl_export::TableViewSpec;

        assert_eq!(LEDGER_EXPORT_LIMIT, 25_000);

        // Serde backwards compatibility: legacy payloads without status_filter/search deserialize cleanly.
        let legacy_json = r#"{"UrlLedger":{"template_scope":"/products/*","issue_scope":null}}"#;
        let parsed: ChartExportKind =
            serde_json::from_str(legacy_json).expect("deserialize legacy UrlLedger");
        assert_eq!(
            parsed,
            ChartExportKind::UrlLedger {
                template_scope: Some("/products/*".to_string()),
                issue_scope: None,
                status_filter: StatusFilter::All,
                search: None,
                min_ttfb_ms: None,
                max_ttfb_ms: None,
            }
        );

        let app = AppHandle::open_in_memory().expect("open in memory");
        let run_id = app.seed_sounding_demo_run(false).expect("seed sounding");

        let urls_of = |sheet: &ExportSheet| -> Vec<String> {
            sheet
                .rows
                .iter()
                .map(|r| match &r[1] {
                    CellValue::Text(u) => u.clone(),
                    other => panic!("expected URL text, got {other:?}"),
                })
                .collect()
        };

        // Ok2xx excludes 200-with-redirect-hops (/promo/winter-clearance, /promo/spring-outlet) and 404.
        let ok_kind = ChartExportKind::UrlLedger {
            template_scope: None,
            issue_scope: None,
            status_filter: StatusFilter::Ok2xx,
            search: None,
            min_ttfb_ms: None,
            max_ttfb_ms: None,
        };
        assert_eq!(ok_kind.suggested_slug(), "url-ledger-2xx");
        let ok_sheet = app.build_chart_sheet(run_id, &ok_kind).expect("ok2xx sheet");
        let ok_urls = urls_of(&ok_sheet);
        assert!(!ok_urls.is_empty());
        assert!(
            !ok_urls.iter().any(|u| u.contains("/promo/")),
            "Ok2xx must exclude redirected 200s: {ok_urls:?}"
        );
        assert!(
            !ok_urls.iter().any(|u| u.contains("legacy-marathon-checklist")),
            "Ok2xx must exclude 404 pages: {ok_urls:?}"
        );

        // Redirect3xx matches SQL query_rows 1:1 (includes redirected 200-with-hops).
        let redir_kind = ChartExportKind::UrlLedger {
            template_scope: None,
            issue_scope: None,
            status_filter: StatusFilter::Redirect3xx,
            search: None,
            min_ttfb_ms: None,
            max_ttfb_ms: None,
        };
        assert_eq!(redir_kind.suggested_slug(), "url-ledger-3xx");
        let redir_sheet = app
            .build_chart_sheet(run_id, &redir_kind)
            .expect("redirect3xx sheet");
        let redir_sql = app
            .query_rows(
                run_id,
                &PageQuery {
                    filter: StatusFilter::Redirect3xx,
                    limit: LEDGER_EXPORT_LIMIT,
                    ..Default::default()
                },
            )
            .expect("sql redir");
        assert_eq!(
            urls_of(&redir_sheet),
            redir_sql.rows.into_iter().map(|r| r.url).collect::<Vec<_>>()
        );
        assert_eq!(redir_sheet.rows.len(), 2);

        // SQL toolbar search matches title/h1/url AND composes with TableViewSpec search/filters.
        let search_kind = ChartExportKind::UrlLedger {
            template_scope: None,
            issue_scope: None,
            status_filter: StatusFilter::Ok2xx,
            search: Some("Runner".to_string()),
            min_ttfb_ms: None,
            max_ttfb_ms: None,
        };
        let search_sheet = app
            .build_chart_sheet(run_id, &search_kind)
            .expect("search sheet");
        let search_sql = app
            .query_rows(
                run_id,
                &PageQuery {
                    filter: StatusFilter::Ok2xx,
                    search: "Runner".to_string(),
                    limit: LEDGER_EXPORT_LIMIT,
                    ..Default::default()
                },
            )
            .expect("sql search");
        assert_eq!(
            urls_of(&search_sheet),
            search_sql.rows.into_iter().map(|r| r.url).collect::<Vec<_>>()
        );

        // TTFB range scope exports only pages inside [min_ttfb_ms, max_ttfb_ms] and labels them.
        let ttfb_kind = ChartExportKind::UrlLedger {
            template_scope: None,
            issue_scope: None,
            status_filter: StatusFilter::All,
            search: None,
            min_ttfb_ms: Some(100),
            max_ttfb_ms: Some(199),
        };
        assert_eq!(ttfb_kind.suggested_slug(), "url-ledger-ttfb-100-200ms");
        assert_eq!(ttfb_kind.display_label(), "URL Ledger (TTFB 100-200ms)");
        let ttfb_sheet = app
            .build_chart_sheet(run_id, &ttfb_kind)
            .expect("ttfb sheet");
        let ttfb_sql = app
            .query_rows(
                run_id,
                &PageQuery {
                    min_ttfb_ms: Some(100),
                    max_ttfb_ms: Some(199),
                    limit: LEDGER_EXPORT_LIMIT,
                    ..Default::default()
                },
            )
            .expect("sql ttfb");
        assert_eq!(
            urls_of(&ttfb_sheet),
            ttfb_sql.rows.into_iter().map(|r| r.url).collect::<Vec<_>>()
        );
        assert!(!ttfb_sheet.rows.is_empty());
        assert!(search_sheet.rows.len() >= 2);

        // Combine SQL search ("Runner") + TableViewSpec filter (spec.search = "waterproof") on export.
        let dir = temp_export_dir("ledger-sql-plus-view");
        let out_csv = dir.join("runner-waterproof.csv");
        let view = TableViewSpec {
            search: "waterproof".to_string(),
            ..Default::default()
        };
        let res = app
            .export_chart_filtered(run_id, &search_kind, &view, ExportFormat::Csv, &out_csv)
            .expect("export filtered");
        assert_eq!(res.total_rows, search_sheet.rows.len());
        assert_eq!(res.rows_exported, 1);
        let csv_body = fs::read_to_string(&out_csv).expect("read csv");
        assert!(csv_body.contains("/products/trail-runner-v4"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn query_outliers_and_chart_exports_have_exact_one_to_one_parity() {
        let app = AppHandle::open_in_memory().expect("open in memory");
        let sounding_run = app.seed_sounding_demo_run(false).expect("seed sounding");
        let catalog_run = app
            .seed_healthy_skewed_demo_run()
            .expect("seed healthy catalog");

        let all_kinds = [
            OutliersKind::Slow,
            OutliersKind::Deep,
            OutliersKind::Broken,
            OutliersKind::Redirects,
            OutliersKind::Thin,
            OutliersKind::MissingAlt,
        ];

        for run_id in [sounding_run, catalog_run] {
            for kind in all_kinds {
                let chart_kind = ChartExportKind::from(kind);
                assert_eq!(chart_kind.outliers_kind(), Some(kind));

                let ui_slice = app
                    .query_outliers(run_id, kind, MAX_EXPORT_ROWS)
                    .expect("query_outliers");
                let sheet = app
                    .build_chart_sheet(run_id, &chart_kind)
                    .expect("build_chart_sheet");

                assert_eq!(
                    sheet.rows.len(),
                    ui_slice.rows.len(),
                    "row count mismatch for {kind:?} on run {run_id}"
                );
                for (row, page) in sheet.rows.iter().zip(&ui_slice.rows) {
                    assert_eq!(row[0], CellValue::Int(i64::from(page.status_code)));
                    assert_eq!(row[1], CellValue::Text(page.url.clone()));
                    assert_eq!(row[2], CellValue::Int(i64::from(page.depth)));
                    assert_eq!(row[3], CellValue::Int(page.response_time_ms as i64));
                    assert_eq!(row[4], CellValue::Int(i64::from(page.word_count)));
                    assert_eq!(row[5], CellValue::Int(page.issues_count as i64));
                    assert_eq!(row[6], CellValue::Int(page.critical_count as i64));
                }
            }
        }

        // OutliersIssues also reports real non-zero critical_count in column 6.
        let issues_sheet = app
            .build_chart_sheet(sounding_run, &ChartExportKind::OutliersIssues)
            .expect("outliers issues");
        assert!(!issues_sheet.rows.is_empty());
        assert_eq!(issues_sheet.columns[6], "Critical");
        let has_nonzero_crit = issues_sheet
            .rows
            .iter()
            .any(|r| matches!(r[6], CellValue::Int(n) if n > 0));
        assert!(
            has_nonzero_crit,
            "OutliersIssues must populate real critical_count values"
        );
    }

    #[test]
    fn templates_health_score_and_click_depth_filter_sort_cleanly() {
        use crawl_export::{TableViewSpec, apply_table_view};

        let app = AppHandle::open_in_memory().expect("open in memory");
        let run_id = app.seed_sounding_demo_run(false).expect("seed sounding");
        let sounding = app.sounding_report(run_id, None).expect("sounding");

        // 1. sheet_templates includes Health Score at col 14 and sorts numerically ascending/descending.
        let tpl_sheet = sheet_templates(&sounding);
        assert_eq!(tpl_sheet.columns.get(14).map(String::as_str), Some("Health Score"));
        let mut sort_asc = TableViewSpec::default();
        sort_asc.set_sort(14, "Health Score", false);
        let sorted_tpls = apply_table_view(&tpl_sheet, &sort_asc);
        let scores: Vec<i64> = sorted_tpls
            .sheet
            .rows
            .iter()
            .map(|r| match r[14] {
                CellValue::Int(v) => v,
                ref other => panic!("expected Int health score, got {other:?}"),
            })
            .collect();
        assert_eq!(scores.len(), sounding.templates.len());
        assert!(scores.windows(2).all(|w| w[0] <= w[1]));

        // 2. sheet_click_depth excludes synthetic Site Total row when sorted/filtered.
        let depth_sheet = sheet_click_depth(&sounding);
        assert_eq!(depth_sheet.rows.len(), sounding.templates.len());
        let mut depth_sort = TableViewSpec::default();
        depth_sort.set_sort(7, "Total", true);
        let sorted_depth = apply_table_view(&depth_sheet, &depth_sort);
        assert_eq!(sorted_depth.matching_rows, sounding.templates.len());
        assert!(
            !sorted_depth
                .sheet
                .rows
                .iter()
                .any(|r| r[0] == CellValue::Text("Site Total".to_string()))
        );
    }
}
