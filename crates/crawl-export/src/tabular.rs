//! Tabular exporters (CSV, aligned TXT/Markdown, JSON) and report-to-workbook/text adapters.

use std::fmt::Write as _;

use serde::Serialize;
use serde_json::{Number, Value};

use crate::{
    BarChartSpec, CellValue, ExportError, ExportSheet, ExportWorkbook, ReportDocument,
    ReportSection, StackedBarChartSpec,
};

const MAX_TXT_COL_WIDTH: usize = 72;
const MIN_TXT_COL_WIDTH: usize = 3;

/// Format a `CellValue` into its standard human-readable text representation.
#[must_use]
pub(crate) fn format_cell_display(cell: &CellValue) -> String {
    match cell {
        CellValue::Text(s) => s.clone(),
        CellValue::Int(n) => n.to_string(),
        CellValue::Float(v) => {
            if v.is_finite() {
                format!("{v:.2}")
            } else {
                String::new()
            }
        }
        CellValue::Pct(v) => {
            if v.is_finite() {
                format!("{v:.1}%")
            } else {
                String::new()
            }
        }
        CellValue::Bool(b) => {
            if *b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        CellValue::Empty => String::new(),
    }
}

/// Whether a cell should be treated as numeric for alignment and sorting.
#[must_use]
pub(crate) fn is_numeric_cell(cell: &CellValue) -> bool {
    matches!(cell, CellValue::Int(_) | CellValue::Float(_) | CellValue::Pct(_))
}

/// Export an `ExportSheet` as RFC-4180 compliant UTF-8 CSV (without BOM).
#[must_use]
pub fn export_sheet_csv(sheet: &ExportSheet) -> String {
    let mut out = String::new();

    if !sheet.columns.is_empty() {
        write_csv_row(&mut out, sheet.columns.iter().map(String::as_str));
    }

    let col_count = sheet.columns.len();
    for row in &sheet.rows {
        let len = row.len().max(col_count);
        let mut fields = Vec::with_capacity(len);
        for idx in 0..len {
            match row.get(idx) {
                Some(cell) => fields.push(format_cell_display(cell)),
                None => fields.push(String::new()),
            }
        }
        write_csv_row(&mut out, fields.iter().map(String::as_str));
    }

    out
}

fn write_csv_row<'a, I>(out: &mut String, fields: I)
where
    I: IntoIterator<Item = &'a str>,
{
    for (idx, field) in fields.into_iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_csv_field(out, field);
    }
    out.push('\n');
}

fn write_csv_field(out: &mut String, field: &str) {
    let needs_quotes = field
        .bytes()
        .any(|b| matches!(b, b',' | b'"' | b'\n' | b'\r'));
    if !needs_quotes {
        out.push_str(field);
        return;
    }
    out.push('"');
    for ch in field.chars() {
        if ch == '"' {
            out.push_str("\"\"");
        } else {
            out.push(ch);
        }
    }
    out.push('"');
}

/// Export an `ExportSheet` as a clean aligned ASCII / Markdown table with title,
/// subtitle, capped column widths, right-aligned numeric columns, and row footer.
#[must_use]
pub fn export_sheet_txt(sheet: &ExportSheet) -> String {
    let mut out = String::new();

    if !sheet.name.trim().is_empty() {
        let _ = writeln!(out, "# {}", sheet.name.trim());
    }
    if let Some(sub) = sheet.subtitle.as_deref()
        && !sub.trim().is_empty()
    {
        let _ = writeln!(out, "{}", sub.trim());
    }
    if !out.is_empty() {
        out.push('\n');
    }

    append_aligned_table(&mut out, &sheet.columns, &sheet.rows);

    let row_count = sheet.rows.len();
    let noun = if row_count == 1 { "row" } else { "rows" };
    let _ = writeln!(out, "\n{row_count} {noun}");

    out
}

fn append_aligned_table(out: &mut String, columns: &[String], rows: &[Vec<CellValue>]) {
    let col_count = columns
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    if col_count == 0 {
        out.push_str("(empty table)\n");
        return;
    }

    let headers: Vec<String> = (0..col_count)
        .map(|i| {
            columns
                .get(i)
                .map(|s| sanitize_txt_cell(s))
                .unwrap_or_else(|| format!("Col {}", i + 1))
        })
        .collect();

    let formatted_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            (0..col_count)
                .map(|i| {
                    row.get(i)
                        .map(|c| sanitize_txt_cell(&format_cell_display(c)))
                        .unwrap_or_default()
                })
                .collect()
        })
        .collect();

    let right_aligned: Vec<bool> = (0..col_count)
        .map(|col_idx| {
            let mut saw_non_empty = false;
            for row in rows {
                if let Some(cell) = row.get(col_idx) {
                    if matches!(cell, CellValue::Empty) {
                        continue;
                    }
                    if !is_numeric_cell(cell) {
                        return false;
                    }
                    saw_non_empty = true;
                }
            }
            saw_non_empty
        })
        .collect();

    let mut widths: Vec<usize> = headers
        .iter()
        .map(|h| h.chars().count().clamp(MIN_TXT_COL_WIDTH, MAX_TXT_COL_WIDTH))
        .collect();

    for row in &formatted_rows {
        for (col_idx, cell) in row.iter().enumerate() {
            let w = cell.chars().count().min(MAX_TXT_COL_WIDTH);
            if w > widths[col_idx] {
                widths[col_idx] = w;
            }
        }
    }

    // Header row
    out.push('|');
    for (col_idx, header) in headers.iter().enumerate() {
        let cell = truncate_cell(header, widths[col_idx]);
        let pad = widths[col_idx].saturating_sub(cell.chars().count());
        out.push(' ');
        if right_aligned[col_idx] {
            push_spaces(out, pad);
            out.push_str(&cell);
        } else {
            out.push_str(&cell);
            push_spaces(out, pad);
        }
        out.push_str(" |");
    }
    out.push('\n');

    // Separator rule
    out.push('|');
    for (col_idx, &width) in widths.iter().enumerate() {
        out.push(' ');
        if right_aligned[col_idx] {
            let dashes = width.saturating_sub(1).max(2);
            for _ in 0..dashes {
                out.push('-');
            }
            out.push(':');
        } else {
            for _ in 0..width {
                out.push('-');
            }
        }
        out.push_str(" |");
    }
    out.push('\n');

    // Data rows
    for row in &formatted_rows {
        out.push('|');
        for (col_idx, raw_cell) in row.iter().enumerate() {
            let cell = truncate_cell(raw_cell, widths[col_idx]);
            let pad = widths[col_idx].saturating_sub(cell.chars().count());
            out.push(' ');
            if right_aligned[col_idx] {
                push_spaces(out, pad);
                out.push_str(&cell);
            } else {
                out.push_str(&cell);
                push_spaces(out, pad);
            }
            out.push_str(" |");
        }
        out.push('\n');
    }
}

fn sanitize_txt_cell(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn truncate_cell(text: &str, max_width: usize) -> String {
    let char_count = text.chars().count();
    if char_count <= max_width {
        return text.to_string();
    }
    if max_width <= 3 {
        return text.chars().take(max_width).collect();
    }
    let mut truncated: String = text.chars().take(max_width - 3).collect();
    truncated.push_str("...");
    truncated
}

fn push_spaces(out: &mut String, count: usize) {
    for _ in 0..count {
        out.push(' ');
    }
}

#[derive(Serialize)]
struct JsonExportSheet<'a> {
    name: &'a str,
    subtitle: Option<&'a str>,
    columns: &'a [String],
    rows: Vec<Vec<Value>>,
}

/// Export an `ExportSheet` as pretty-printed structured JSON `{ name, subtitle, columns, rows }`.
pub fn export_sheet_json(sheet: &ExportSheet) -> Result<String, ExportError> {
    let rows = sheet
        .rows
        .iter()
        .map(|row| row.iter().map(cell_to_json_value).collect())
        .collect();
    let payload = JsonExportSheet {
        name: &sheet.name,
        subtitle: sheet.subtitle.as_deref(),
        columns: &sheet.columns,
        rows,
    };
    Ok(serde_json::to_string_pretty(&payload)?)
}

fn cell_to_json_value(cell: &CellValue) -> Value {
    match cell {
        CellValue::Text(s) => Value::String(s.clone()),
        CellValue::Int(n) => Value::Number((*n).into()),
        CellValue::Float(v) | CellValue::Pct(v) => {
            Number::from_f64(*v).map_or(Value::Null, Value::Number)
        }
        CellValue::Bool(b) => Value::Bool(*b),
        CellValue::Empty => Value::Null,
    }
}

/// Convert an entire `ReportDocument` into a multi-sheet `ExportWorkbook`.
///
/// Includes an `"Overview"` summary sheet plus one sheet per `ReportSection`.
#[must_use]
pub fn report_to_workbook(doc: &ReportDocument) -> ExportWorkbook {
    let mut sheets = Vec::with_capacity(doc.sections.len() + 1);
    sheets.push(build_overview_sheet(doc));

    for (idx, section) in doc.sections.iter().enumerate() {
        sheets.push(section_to_sheet(section, idx + 1));
    }

    ExportWorkbook {
        title: doc.title.clone(),
        sheets,
    }
}

fn build_overview_sheet(doc: &ReportDocument) -> ExportSheet {
    let mut rows = vec![
        vec![
            CellValue::Text("Title".to_string()),
            CellValue::Text(doc.title.clone()),
        ],
        vec![
            CellValue::Text("Subtitle".to_string()),
            CellValue::Text(doc.subtitle.clone()),
        ],
        vec![
            CellValue::Text("Scope".to_string()),
            CellValue::Text(doc.scope.label().to_string()),
        ],
        vec![
            CellValue::Text("Site".to_string()),
            CellValue::Text(doc.site_host.clone()),
        ],
        vec![
            CellValue::Text("Run".to_string()),
            CellValue::Text(doc.run_label.clone()),
        ],
    ];

    if let Some(score) = doc.health_score {
        rows.push(vec![
            CellValue::Text("Health Score".to_string()),
            CellValue::Int(i64::from(score)),
        ]);
    }

    rows.push(vec![
        CellValue::Text("Verdict Status".to_string()),
        CellValue::Text(doc.verdict_tone.label().to_string()),
    ]);
    rows.push(vec![
        CellValue::Text("Verdict".to_string()),
        CellValue::Text(doc.verdict_headline.clone()),
    ]);
    rows.push(vec![
        CellValue::Text("Summary".to_string()),
        CellValue::Text(doc.verdict_detail.clone()),
    ]);

    ExportSheet {
        name: "Overview".to_string(),
        subtitle: non_empty_opt(&doc.subtitle),
        columns: vec!["Field".to_string(), "Value".to_string()],
        rows,
    }
}

/// Convert a single `ReportSection` into a clean `ExportSheet`.
#[must_use]
pub(crate) fn section_to_sheet(section: &ReportSection, section_index: usize) -> ExportSheet {
    match section {
        ReportSection::KpiStrip { title, items, .. } => ExportSheet {
            name: non_empty_name(title, section_index, "KPIs"),
            subtitle: None,
            columns: vec![
                "Metric".to_string(),
                "Value".to_string(),
                "Detail".to_string(),
                "Status".to_string(),
            ],
            rows: items
                .iter()
                .map(|kpi| {
                    vec![
                        CellValue::Text(kpi.label.clone()),
                        CellValue::Text(kpi.value.clone()),
                        CellValue::Text(kpi.detail.clone()),
                        CellValue::Text(kpi.tone.label().to_string()),
                    ]
                })
                .collect(),
        },
        ReportSection::StackedBarChart(spec) => stacked_bar_to_sheet(spec, section_index),
        ReportSection::BarChart(spec) => bar_chart_to_sheet(spec, section_index),
        ReportSection::Findings {
            title,
            subtitle,
            items,
            ..
        } => ExportSheet {
            name: non_empty_name(title, section_index, "Findings"),
            subtitle: non_empty_opt(subtitle),
            columns: vec![
                "Severity".to_string(),
                "Category".to_string(),
                "Title".to_string(),
                "Affected".to_string(),
                "Detail".to_string(),
                "Fix Hint".to_string(),
            ],
            rows: items
                .iter()
                .map(|item| {
                    vec![
                        CellValue::Text(item.severity.clone()),
                        CellValue::Text(item.category.clone()),
                        CellValue::Text(item.title.clone()),
                        CellValue::Text(item.affected.clone()),
                        CellValue::Text(item.detail.clone()),
                        CellValue::Text(item.fix_hint.clone()),
                    ]
                })
                .collect(),
        },
        ReportSection::DataTable(spec) => ExportSheet {
            name: non_empty_name(&spec.title, section_index, "Data"),
            subtitle: non_empty_opt(&spec.subtitle),
            columns: spec.columns.clone(),
            rows: spec.rows.clone(),
        },
        ReportSection::KeyValueCard {
            title,
            subtitle,
            rows,
            ..
        } => ExportSheet {
            name: non_empty_name(title, section_index, "Details"),
            subtitle: non_empty_opt(subtitle),
            columns: vec![
                "Field".to_string(),
                "Value".to_string(),
                "Status".to_string(),
            ],
            rows: rows
                .iter()
                .map(|(k, v, tone)| {
                    vec![
                        CellValue::Text(k.clone()),
                        CellValue::Text(v.clone()),
                        CellValue::Text(tone.label().to_string()),
                    ]
                })
                .collect(),
        },
    }
}

fn stacked_bar_to_sheet(spec: &StackedBarChartSpec, section_index: usize) -> ExportSheet {
    let mut columns = Vec::with_capacity(spec.series.len() + 2);
    columns.push("Category".to_string());
    for s in &spec.series {
        columns.push(s.label.clone());
    }
    columns.push("Total".to_string());

    let mut rows = Vec::with_capacity(spec.categories.len());
    for (cat_idx, cat) in spec.categories.iter().enumerate() {
        let mut row = Vec::with_capacity(spec.series.len() + 2);
        row.push(CellValue::Text(cat.clone()));
        let mut total: u64 = 0;
        for s in &spec.series {
            let val = s.values.get(cat_idx).copied().unwrap_or(0);
            total = total.saturating_add(val);
            row.push(CellValue::Int(i64::try_from(val).unwrap_or(i64::MAX)));
        }
        row.push(CellValue::Int(i64::try_from(total).unwrap_or(i64::MAX)));
        rows.push(row);
    }

    ExportSheet {
        name: non_empty_name(&spec.title, section_index, "Stacked Chart"),
        subtitle: non_empty_opt(&spec.subtitle),
        columns,
        rows,
    }
}

fn bar_chart_to_sheet(spec: &BarChartSpec, section_index: usize) -> ExportSheet {
    let unit_header = if spec.unit.trim().is_empty() {
        "Count".to_string()
    } else {
        spec.unit.trim().to_string()
    };
    let total: u64 = spec
        .buckets
        .iter()
        .fold(0u64, |acc, b| acc.saturating_add(b.value));

    let rows = spec
        .buckets
        .iter()
        .map(|bucket| {
            let share = if total > 0 {
                (bucket.value as f64 / total as f64) * 100.0
            } else {
                0.0
            };
            vec![
                CellValue::Text(bucket.label.clone()),
                CellValue::Int(i64::try_from(bucket.value).unwrap_or(i64::MAX)),
                CellValue::Pct(share),
            ]
        })
        .collect();

    ExportSheet {
        name: non_empty_name(&spec.title, section_index, "Chart"),
        subtitle: non_empty_opt(&spec.subtitle),
        columns: vec!["Bucket".to_string(), unit_header, "Share %".to_string()],
        rows,
    }
}

fn non_empty_opt(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn non_empty_name(raw: &str, index: usize, fallback_prefix: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        format!("{fallback_prefix} {index}")
    } else {
        trimmed.to_string()
    }
}

/// Convert an entire `ReportDocument` into a clean plain-text / Markdown report.
#[must_use]
pub fn report_to_txt(doc: &ReportDocument) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "# {}", doc.title.trim());
    if !doc.subtitle.trim().is_empty() {
        let _ = writeln!(out, "{}", doc.subtitle.trim());
    }
    out.push('\n');

    let _ = writeln!(out, "- Scope: {}", doc.scope.label());
    if !doc.site_host.trim().is_empty() {
        let _ = writeln!(out, "- Site: {}", doc.site_host.trim());
    }
    if !doc.run_label.trim().is_empty() {
        let _ = writeln!(out, "- Run: {}", doc.run_label.trim());
    }
    if let Some(score) = doc.health_score {
        let _ = writeln!(out, "- Health Score: {score}/100");
    }
    let _ = writeln!(
        out,
        "- Verdict ({}): {}",
        doc.verdict_tone.label(),
        doc.verdict_headline.trim()
    );
    if !doc.verdict_detail.trim().is_empty() {
        let _ = writeln!(out, "  {}", doc.verdict_detail.trim());
    }

    for (idx, section) in doc.sections.iter().enumerate() {
        out.push_str("\n---\n\n");
        let sheet = section_to_sheet(section, idx + 1);
        let _ = writeln!(out, "## {}", sheet.name);
        if let Some(sub) = sheet.subtitle.as_deref() {
            let _ = writeln!(out, "{sub}");
        }
        if let ReportSection::BarChart(spec) = section
            && !spec.summary_note.trim().is_empty()
        {
            let _ = writeln!(out, "Note: {}", spec.summary_note.trim());
        }
        out.push('\n');
        append_aligned_table(&mut out, &sheet.columns, &sheet.rows);

        let row_count = sheet.rows.len();
        let noun = if row_count == 1 { "row" } else { "rows" };
        let _ = writeln!(out, "\n{row_count} {noun}");
    }

    out
}
