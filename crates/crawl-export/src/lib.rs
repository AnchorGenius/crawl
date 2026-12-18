//! Reusable chart export (CSV, XLSX, TXT, JSON) and single-file interactive HTML / PDF report framework.

pub mod filter;
pub mod html_report;
pub mod pdf_report;
pub mod tabular;
pub mod xlsx;

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub use filter::{
    ColumnFilter, ColumnFilterOp, EMPTY_CELL_LABEL, FilteredSheetResult, FilteredWriteOutcome,
    TableSortSpec, TableViewSpec, apply_table_view, build_filters_applied_sheet,
    distinct_column_values, is_column_numeric, write_filtered_sheet_to_path,
};
pub use html_report::{render_report_html, write_report_html};
pub use pdf_report::{is_pdf_export_available, render_report_pdf};
pub use tabular::{
    export_sheet_csv, export_sheet_json, export_sheet_txt, report_to_txt, report_to_workbook,
};
pub use xlsx::{export_sheet_xlsx, export_workbook_xlsx};

/// Errors returned by chart and report export operations.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// Filesystem or stream I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization error.
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    /// Worksheet name is empty or cannot be sanitized into a valid OOXML sheet name.
    #[error("invalid worksheet name: {0}")]
    InvalidSheetName(String),
    /// No Chrome or Chromium executable was found to render PDF output.
    #[error("Chrome or Chromium binary not found for PDF export")]
    ChromeNotFoundForPdf,
    /// Headless Chrome invocation failed or did not emit a valid PDF file.
    #[error("PDF render failed: {0}")]
    PdfRenderFailed(String),
}

/// Supported chart and report output formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Csv,
    Xlsx,
    Txt,
    Json,
    Html,
    Pdf,
}

impl ExportFormat {
    /// File extension without a leading dot.
    #[must_use]
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Xlsx => "xlsx",
            Self::Txt => "txt",
            Self::Json => "json",
            Self::Html => "html",
            Self::Pdf => "pdf",
        }
    }

    /// Concise human-readable format label.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Xlsx => "XLSX",
            Self::Txt => "TXT",
            Self::Json => "JSON",
            Self::Html => "HTML",
            Self::Pdf => "PDF",
        }
    }

    /// Standard MIME content type for HTTP downloads and clipboard metadata.
    #[must_use]
    pub fn mime_type(&self) -> &'static str {
        match self {
            Self::Csv => "text/csv; charset=utf-8",
            Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Self::Txt => "text/plain; charset=utf-8",
            Self::Json => "application/json; charset=utf-8",
            Self::Html => "text/html; charset=utf-8",
            Self::Pdf => "application/pdf",
        }
    }
}

/// Typed cell value used across tabular sheets and interactive report tables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CellValue {
    /// UTF-8 text string.
    Text(String),
    /// Signed 64-bit integer.
    Int(i64),
    /// Floating-point decimal value.
    Float(f64),
    /// Percentage in percentage points (e.g. `85.2` formats as `"85.2%"` in CSV/TXT/HTML
    /// and is stored as proportion `0.852` with `0.0%` number formatting in XLSX).
    Pct(f64),
    /// Boolean flag.
    Bool(bool),
    /// Empty / missing value.
    Empty,
}

impl From<String> for CellValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for CellValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<i64> for CellValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<bool> for CellValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

/// Single tabular sheet or exported chart table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportSheet {
    /// Sheet or chart title.
    pub name: String,
    /// Optional explanatory subtitle.
    pub subtitle: Option<String>,
    /// Ordered column headers.
    pub columns: Vec<String>,
    /// Ordered data rows matching `columns`.
    pub rows: Vec<Vec<CellValue>>,
}

/// Multi-sheet workbook suitable for `.xlsx` export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportWorkbook {
    /// Workbook title.
    pub title: String,
    /// Ordered worksheets.
    pub sheets: Vec<ExportSheet>,
}

/// Granularity covered by a report document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportScope {
    Site,
    Template,
    Page,
}

impl ReportScope {
    /// Display label for badges and summaries.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Site => "Site Report",
            Self::Template => "Template Report",
            Self::Page => "Page Report",
        }
    }
}

/// Semantic status tone used for verdicts, KPIs, and key-value rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTone {
    Healthy,
    Caution,
    AtRisk,
    Neutral,
}

impl ReportTone {
    /// Human-readable status label.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Healthy => "Healthy",
            Self::Caution => "Caution",
            Self::AtRisk => "At Risk",
            Self::Neutral => "Neutral",
        }
    }

    /// Lowercase CSS tone token.
    #[must_use]
    pub fn css_token(&self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Caution => "caution",
            Self::AtRisk => "at-risk",
            Self::Neutral => "neutral",
        }
    }
}

/// Single KPI tile inside a `ReportSection::KpiStrip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportKpi {
    pub label: String,
    pub value: String,
    pub detail: String,
    pub tone: ReportTone,
}

/// One stacked series inside a `StackedBarChartSpec`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackedBarSeries {
    pub key: String,
    pub label: String,
    pub color_hex: String,
    pub values: Vec<u64>,
}

/// Interactive stacked bar chart specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackedBarChartSpec {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub categories: Vec<String>,
    pub series: Vec<StackedBarSeries>,
    pub filter_table_id: Option<String>,
    pub filter_column_index: Option<usize>,
}

/// One bucket inside a `BarChartSpec`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarChartBucket {
    pub label: String,
    pub value: u64,
    pub color_hex: String,
    pub filter_value: Option<String>,
}

/// Interactive bar / histogram chart specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarChartSpec {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub unit: String,
    pub summary_note: String,
    pub buckets: Vec<BarChartBucket>,
    pub filter_table_id: Option<String>,
    pub filter_column_index: Option<usize>,
}

/// Actionable issue or audit finding item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportFinding {
    pub severity: String,
    pub category: String,
    pub title: String,
    pub detail: String,
    pub affected: String,
    pub fix_hint: String,
}

/// Interactive searchable, sortable data table specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportTableSpec {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<CellValue>>,
    pub searchable: bool,
    pub initial_limit: usize,
}

/// Composable section inside a `ReportDocument`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportSection {
    KpiStrip {
        id: String,
        title: String,
        items: Vec<ReportKpi>,
    },
    StackedBarChart(StackedBarChartSpec),
    BarChart(BarChartSpec),
    Findings {
        id: String,
        title: String,
        subtitle: String,
        items: Vec<ReportFinding>,
    },
    DataTable(ReportTableSpec),
    KeyValueCard {
        id: String,
        title: String,
        subtitle: String,
        rows: Vec<(String, String, ReportTone)>,
    },
}

impl ReportSection {
    /// Section identifier used for HTML anchors and cross-filtering.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::KpiStrip { id, .. }
            | Self::Findings { id, .. }
            | Self::KeyValueCard { id, .. } => id,
            Self::StackedBarChart(spec) => &spec.id,
            Self::BarChart(spec) => &spec.id,
            Self::DataTable(spec) => &spec.id,
        }
    }

    /// Human-readable section title.
    #[must_use]
    pub fn title(&self) -> &str {
        match self {
            Self::KpiStrip { title, .. }
            | Self::Findings { title, .. }
            | Self::KeyValueCard { title, .. } => title,
            Self::StackedBarChart(spec) => &spec.title,
            Self::BarChart(spec) => &spec.title,
            Self::DataTable(spec) => &spec.title,
        }
    }
}

/// Rendering options for HTML and PDF report generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportOptions {
    /// Show the subtle AnchorGenius emblem badge and print/footer attribution.
    pub include_watermark: bool,
    /// Open the interactive HTML report in Midnight Hull dark theme by default.
    pub default_dark: bool,
    /// Optional human-readable timestamp label (e.g. `"2026-12-17 14:30 UTC"`).
    pub generated_at_label: String,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            include_watermark: true,
            default_dark: false,
            generated_at_label: String::new(),
        }
    }
}

/// Complete composable report document exportable to HTML, PDF, XLSX, and TXT.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportDocument {
    pub title: String,
    pub subtitle: String,
    pub scope: ReportScope,
    pub site_host: String,
    pub run_label: String,
    pub health_score: Option<u8>,
    pub verdict_tone: ReportTone,
    pub verdict_headline: String,
    pub verdict_detail: String,
    pub sections: Vec<ReportSection>,
}

/// Write a single `ExportSheet` to `path` in the requested `ExportFormat`.
///
/// Returns the number of bytes written.
pub fn write_sheet_to_path(
    sheet: &ExportSheet,
    format: ExportFormat,
    path: &Path,
) -> Result<usize, ExportError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    match format {
        ExportFormat::Csv => {
            let content = export_sheet_csv(sheet);
            let bytes = content.as_bytes();
            fs::write(path, bytes)?;
            Ok(bytes.len())
        }
        ExportFormat::Txt => {
            let content = export_sheet_txt(sheet);
            let bytes = content.as_bytes();
            fs::write(path, bytes)?;
            Ok(bytes.len())
        }
        ExportFormat::Json => {
            let content = export_sheet_json(sheet)?;
            let bytes = content.as_bytes();
            fs::write(path, bytes)?;
            Ok(bytes.len())
        }
        ExportFormat::Xlsx => {
            let bytes = export_sheet_xlsx(sheet)?;
            fs::write(path, &bytes)?;
            Ok(bytes.len())
        }
        ExportFormat::Html => {
            let doc = sheet_to_report_document(sheet);
            write_report_html(&doc, &ReportOptions::default(), path)
        }
        ExportFormat::Pdf => {
            let doc = sheet_to_report_document(sheet);
            render_report_pdf(&doc, &ReportOptions::default(), path)
        }
    }
}

fn sheet_to_report_document(sheet: &ExportSheet) -> ReportDocument {
    let subtitle = sheet.subtitle.clone().unwrap_or_default();
    let row_count = sheet.rows.len();
    let col_count = sheet.columns.len();
    ReportDocument {
        title: sheet.name.clone(),
        subtitle: subtitle.clone(),
        scope: ReportScope::Site,
        site_host: String::new(),
        run_label: format!("{row_count} rows · {col_count} columns"),
        health_score: None,
        verdict_tone: ReportTone::Neutral,
        verdict_headline: sheet.name.clone(),
        verdict_detail: if subtitle.is_empty() {
            format!("Exported table with {row_count} rows and {col_count} columns.")
        } else {
            subtitle.clone()
        },
        sections: vec![ReportSection::DataTable(ReportTableSpec {
            id: "sheet-data".to_string(),
            title: sheet.name.clone(),
            subtitle,
            columns: sheet.columns.clone(),
            rows: sheet.rows.clone(),
            searchable: true,
            initial_limit: 50,
        })],
    }
}
