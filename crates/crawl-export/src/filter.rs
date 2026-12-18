//! Pure tabular filtering, sorting, distinct cell-value inspection, and "Filters Applied"
//! provenance sheet generation shared 1:1 between desktop UI tables and all export formats.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::tabular::{
    JsonExportSheet, export_sheet_csv, export_sheet_txt, format_cell_display, is_numeric_cell,
    sheet_rows_to_json, sheet_to_json_payload,
};
use crate::{
    CellValue, ExportError, ExportFormat, ExportSheet, ExportWorkbook, ReportDocument,
    ReportOptions, ReportScope, ReportSection, ReportTableSpec, ReportTone, export_workbook_xlsx,
    render_report_pdf, write_report_html,
};

/// Label displayed for empty cells in distinct-value pickers and provenance sheets.
pub const EMPTY_CELL_LABEL: &str = "(empty)";

/// Filter operator applied to a single column's cell value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", content = "value", rename_all = "snake_case")]
pub enum ColumnFilterOp {
    /// Case-insensitive substring match against the cell's display value.
    Contains(String),
    /// Case-insensitive exact match against one or more selected cell display values.
    OneOf(Vec<String>),
    /// Inclusive numeric bounds (`>= min` and/or `<= max`) on numeric or parseable text cells.
    NumericRange {
        min: Option<f64>,
        max: Option<f64>,
    },
    /// Matches only empty / blank cells.
    IsEmpty,
    /// Matches only non-empty cells.
    NotEmpty,
}

impl ColumnFilterOp {
    /// Short operator name for provenance sheets and chips.
    #[must_use]
    pub fn operator_label(&self) -> &'static str {
        match self {
            Self::Contains(_) => "contains",
            Self::OneOf(vals) if vals.len() == 1 => "equals",
            Self::OneOf(_) => "in",
            Self::NumericRange { .. } => "range",
            Self::IsEmpty => "is empty",
            Self::NotEmpty => "is not empty",
        }
    }

    /// Human-readable filter value description for chips and provenance sheets.
    #[must_use]
    pub fn value_summary(&self) -> String {
        match self {
            Self::Contains(q) => format!("\"{q}\""),
            Self::OneOf(vals) => vals
                .iter()
                .map(|v| {
                    if v.is_empty() {
                        EMPTY_CELL_LABEL.to_string()
                    } else {
                        v.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", "),
            Self::NumericRange { min, max } => match (min, max) {
                (Some(lo), Some(hi)) => format!("{} .. {}", format_num(*lo), format_num(*hi)),
                (Some(lo), None) => format!(">= {}", format_num(*lo)),
                (None, Some(hi)) => format!("<= {}", format_num(*hi)),
                (None, None) => "any".to_string(),
            },
            Self::IsEmpty => EMPTY_CELL_LABEL.to_string(),
            Self::NotEmpty => "non-empty".to_string(),
        }
    }

    /// Compact inline chip text (e.g. `Status = 301, 404` or `TTFB >= 400`).
    #[must_use]
    pub fn chip_label(&self, col_name: &str) -> String {
        match self {
            Self::Contains(q) => format!("{col_name} ~ \"{q}\""),
            Self::OneOf(vals) => {
                let preview = if vals.len() <= 2 {
                    self.value_summary()
                } else {
                    let first_two = vals[..2]
                        .iter()
                        .map(|v| if v.is_empty() { EMPTY_CELL_LABEL } else { v.as_str() })
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{first_two} +{}", vals.len() - 2)
                };
                format!("{col_name} = {preview}")
            }
            Self::NumericRange { .. } => format!("{col_name} {}", self.value_summary()),
            Self::IsEmpty => format!("{col_name} is empty"),
            Self::NotEmpty => format!("{col_name} not empty"),
        }
    }
}

/// One active filter targeting a single column of a table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnFilter {
    pub column_index: usize,
    pub column_name: String,
    pub op: ColumnFilterOp,
}

/// Active sort specification for a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSortSpec {
    pub column_index: usize,
    pub column_name: String,
    pub descending: bool,
}

/// Complete view state (search, sort, per-column cell filters, and contextual scope notes)
/// shared 1:1 between UI table rendering and file export provenance.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TableViewSpec {
    /// Optional global quick-search string matching any column (case-insensitive).
    pub search: String,
    /// Optional active sort column and direction.
    pub sort: Option<TableSortSpec>,
    /// Per-column cell-value filters (AND-ed across columns; OR-ed inside `OneOf`).
    pub column_filters: Vec<ColumnFilter>,
    /// Contextual view scopes already active in the UI (e.g. `("Depth Bucket", "D4+")`).
    pub context_filters: Vec<(String, String)>,
}

impl TableViewSpec {
    /// True when any search, column filter, contextual scope, or sort is active.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.search.trim().is_empty()
            || self.sort.is_some()
            || !self.column_filters.is_empty()
            || !self.context_filters.is_empty()
    }

    /// True when any user-driven search, column filter, or sort is active (excluding context notes).
    #[must_use]
    pub fn has_user_controls(&self) -> bool {
        !self.search.trim().is_empty() || self.sort.is_some() || !self.column_filters.is_empty()
    }

    /// Count of active user filters (each column filter + 1 if quick search is non-empty).
    #[must_use]
    pub fn active_filter_count(&self) -> usize {
        self.column_filters.len() + usize::from(!self.search.trim().is_empty())
    }

    /// Lookup an active filter for `column_index`.
    #[must_use]
    pub fn column_filter(&self, column_index: usize) -> Option<&ColumnFilter> {
        self.column_filters
            .iter()
            .find(|f| f.column_index == column_index)
    }

    /// Cycle sort state on `column_index`: None -> Asc -> Desc -> None (or start Desc for numeric).
    pub fn toggle_sort(&mut self, column_index: usize, column_name: &str, numeric_default_desc: bool) {
        match &self.sort {
            Some(cur) if cur.column_index == column_index => {
                if cur.descending == numeric_default_desc {
                    self.sort = Some(TableSortSpec {
                        column_index,
                        column_name: column_name.to_string(),
                        descending: !cur.descending,
                    });
                } else {
                    self.sort = None;
                }
            }
            _ => {
                self.sort = Some(TableSortSpec {
                    column_index,
                    column_name: column_name.to_string(),
                    descending: numeric_default_desc,
                });
            }
        }
    }

    /// Set an explicit sort direction for `column_index`.
    pub fn set_sort(&mut self, column_index: usize, column_name: &str, descending: bool) {
        self.sort = Some(TableSortSpec {
            column_index,
            column_name: column_name.to_string(),
            descending,
        });
    }

    /// Clear active sort.
    pub fn clear_sort(&mut self) {
        self.sort = None;
    }

    /// Toggle a distinct cell display value inside a column's `OneOf` selection.
    pub fn toggle_value_filter(&mut self, column_index: usize, column_name: &str, value: &str) {
        let normalized = value.trim().to_string();
        let target_lower = normalized.to_lowercase();
        if let Some(existing) = self
            .column_filters
            .iter_mut()
            .find(|f| f.column_index == column_index)
        {
            if let ColumnFilterOp::OneOf(ref mut values) = existing.op {
                if let Some(pos) = values
                    .iter()
                    .position(|v| v.trim().to_lowercase() == target_lower)
                {
                    values.remove(pos);
                } else {
                    values.push(normalized);
                }
                if values.is_empty() {
                    self.clear_column_filter(column_index);
                }
                return;
            }
            existing.column_name = column_name.to_string();
            existing.op = ColumnFilterOp::OneOf(vec![normalized]);
            return;
        }

        self.column_filters.push(ColumnFilter {
            column_index,
            column_name: column_name.to_string(),
            op: ColumnFilterOp::OneOf(vec![normalized]),
        });
    }

    /// Set or clear a case-insensitive substring (`Contains`) filter on `column_index`.
    pub fn set_contains_filter(&mut self, column_index: usize, column_name: &str, query: &str) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            self.clear_column_filter(column_index);
            return;
        }
        self.upsert_column_filter(
            column_index,
            column_name,
            ColumnFilterOp::Contains(trimmed.to_string()),
        );
    }

    /// Set or clear an inclusive numeric range filter on `column_index`.
    pub fn set_numeric_range(
        &mut self,
        column_index: usize,
        column_name: &str,
        min: Option<f64>,
        max: Option<f64>,
    ) {
        let min = min.filter(|v| v.is_finite());
        let max = max.filter(|v| v.is_finite());
        if min.is_none() && max.is_none() {
            self.clear_column_filter(column_index);
            return;
        }
        self.upsert_column_filter(
            column_index,
            column_name,
            ColumnFilterOp::NumericRange { min, max },
        );
    }

    /// Set `IsEmpty` or `NotEmpty` on `column_index`.
    pub fn set_empty_filter(&mut self, column_index: usize, column_name: &str, is_empty: bool) {
        let op = if is_empty {
            ColumnFilterOp::IsEmpty
        } else {
            ColumnFilterOp::NotEmpty
        };
        self.upsert_column_filter(column_index, column_name, op);
    }

    /// Set an explicit `OneOf` list of cell values for `column_index`.
    pub fn set_one_of_filter(
        &mut self,
        column_index: usize,
        column_name: &str,
        values: Vec<String>,
    ) {
        if values.is_empty() {
            self.clear_column_filter(column_index);
            return;
        }
        self.upsert_column_filter(column_index, column_name, ColumnFilterOp::OneOf(values));
    }

    fn upsert_column_filter(
        &mut self,
        column_index: usize,
        column_name: &str,
        op: ColumnFilterOp,
    ) {
        if let Some(existing) = self
            .column_filters
            .iter_mut()
            .find(|f| f.column_index == column_index)
        {
            existing.column_name = column_name.to_string();
            existing.op = op;
        } else {
            self.column_filters.push(ColumnFilter {
                column_index,
                column_name: column_name.to_string(),
                op,
            });
        }
    }

    /// Remove the filter on `column_index` if present.
    pub fn clear_column_filter(&mut self, column_index: usize) {
        self.column_filters
            .retain(|f| f.column_index != column_index);
    }

    /// Clear search, sort, and all column filters while keeping any external context scope.
    pub fn clear_user_filters(&mut self) {
        self.search.clear();
        self.sort = None;
        self.column_filters.clear();
    }

    /// Clone this spec and append additional UI context filters (deduplicated by key+value).
    #[must_use]
    pub fn with_context_filters(&self, extra: Vec<(String, String)>) -> Self {
        let mut out = self.clone();
        for (k, v) in extra {
            if k.trim().is_empty() || v.trim().is_empty() {
                continue;
            }
            if !out
                .context_filters
                .iter()
                .any(|(ek, ev)| ek == &k && ev == &v)
            {
                out.context_filters.push((k, v));
            }
        }
        out
    }
}

/// Result of applying a `TableViewSpec` to an `ExportSheet`.
#[derive(Debug, Clone, PartialEq)]
pub struct FilteredSheetResult {
    /// Filtered and sorted data sheet matching the exact UI view.
    pub sheet: ExportSheet,
    /// Original 0-based row indices from the input sheet, in sorted display order.
    pub matching_row_indices: Vec<usize>,
    /// Row count before applying `TableViewSpec`.
    pub total_rows: usize,
    /// Row count after applying `TableViewSpec`.
    pub matching_rows: usize,
    /// Structured `"Filters Applied"` provenance sheet documenting every active filter and sort.
    pub filters_sheet: ExportSheet,
}

/// Outcome returned by `write_filtered_sheet_to_path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilteredWriteOutcome {
    pub bytes_written: usize,
    pub total_rows: usize,
    pub exported_rows: usize,
    pub filter_sheet_included: bool,
    pub companion_filter_path: Option<PathBuf>,
}

/// Inspect whether non-empty values in `col_idx` are predominantly numeric.
#[must_use]
pub fn is_column_numeric(sheet: &ExportSheet, col_idx: usize) -> bool {
    let mut non_empty = 0usize;
    let mut numeric = 0usize;
    for row in &sheet.rows {
        let Some(cell) = row.get(col_idx) else {
            continue;
        };
        if cell_is_blank(cell) {
            continue;
        }
        non_empty += 1;
        if is_numeric_cell(cell) || parse_cell_number(cell).is_some() {
            numeric += 1;
        }
    }
    non_empty > 0 && numeric * 2 >= non_empty
}

/// Return the top `limit` distinct cell display values for `col_idx` with row counts,
/// bucketed case-insensitively (Unicode) and ordered by frequency descending then value ascending.
#[must_use]
pub fn distinct_column_values(
    sheet: &ExportSheet,
    col_idx: usize,
    limit: usize,
) -> Vec<(String, usize)> {
    let mut buckets: BTreeMap<String, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
    for row in &sheet.rows {
        let raw = row
            .get(col_idx)
            .map(format_cell_display)
            .unwrap_or_default();
        let trimmed = raw.trim().to_string();
        let key = trimmed.to_lowercase();
        let entry = buckets
            .entry(key)
            .or_insert_with(|| (0usize, BTreeMap::new()));
        entry.0 += 1;
        *entry.1.entry(trimmed).or_insert(0) += 1;
    }

    let mut pairs: Vec<(String, usize)> = buckets
        .into_values()
        .map(|(total, spellings)| {
            let best_spelling = spellings
                .into_iter()
                .min_by(|(sa, ca), (sb, cb)| cb.cmp(ca).then_with(|| sa.cmp(sb)))
                .map(|(s, _)| s)
                .unwrap_or_default();
            (best_spelling, total)
        })
        .collect();
    pairs.sort_by(|(va, ca), (vb, cb)| {
        cb.cmp(ca)
            .then_with(|| va.to_lowercase().cmp(&vb.to_lowercase()))
            .then_with(|| va.cmp(vb))
    });
    if limit > 0 && pairs.len() > limit {
        pairs.truncate(limit);
    }
    pairs
}

/// Apply search, per-column filters, and sorting to `sheet` deterministically, returning both
/// the filtered sheet (plus matching source row indices) and the `"Filters Applied"` sheet.
#[must_use]
pub fn apply_table_view(sheet: &ExportSheet, spec: &TableViewSpec) -> FilteredSheetResult {
    let total_rows = sheet.rows.len();
    let search_needle = spec.search.trim().to_lowercase();

    let mut matching_indices: Vec<usize> = Vec::with_capacity(total_rows);
    for (idx, row) in sheet.rows.iter().enumerate() {
        if !search_needle.is_empty() && !row_matches_search(row, &search_needle) {
            continue;
        }
        let all_cols_ok = spec.column_filters.iter().all(|cf| {
            let cell = row.get(cf.column_index).unwrap_or(&CellValue::Empty);
            cell_matches_filter(cell, &cf.op)
        });
        if all_cols_ok {
            matching_indices.push(idx);
        }
    }

    if let Some(sort) = &spec.sort {
        let col_idx = sort.column_index;
        let desc = sort.descending;
        matching_indices.sort_by(|&a, &b| {
            let ca = sheet.rows[a].get(col_idx).unwrap_or(&CellValue::Empty);
            let cb = sheet.rows[b].get(col_idx).unwrap_or(&CellValue::Empty);
            compare_cells_for_sort(ca, cb, desc).then_with(|| a.cmp(&b))
        });
    }

    let filtered_rows: Vec<Vec<CellValue>> = matching_indices
        .iter()
        .map(|&idx| sheet.rows[idx].clone())
        .collect();
    let matching_rows = filtered_rows.len();

    let subtitle = if spec.is_active() {
        let summary = format!("Filtered & sorted view: {matching_rows} of {total_rows} rows");
        match &sheet.subtitle {
            Some(base) if !base.trim().is_empty() => Some(format!("{base} · {summary}")),
            _ => Some(summary),
        }
    } else {
        sheet.subtitle.clone()
    };

    let filtered_sheet = ExportSheet {
        name: sheet.name.clone(),
        subtitle,
        columns: sheet.columns.clone(),
        rows: filtered_rows,
    };

    let filters_sheet =
        build_filters_applied_sheet(&sheet.name, total_rows, matching_rows, spec);

    FilteredSheetResult {
        sheet: filtered_sheet,
        matching_row_indices: matching_indices,
        total_rows,
        matching_rows,
        filters_sheet,
    }
}

/// Build the structured `"Filters Applied"` provenance sheet documenting every applied
/// context scope, column filter, global search, sort order, and row counts.
#[must_use]
pub fn build_filters_applied_sheet(
    source_name: &str,
    total_rows: usize,
    matching_rows: usize,
    spec: &TableViewSpec,
) -> ExportSheet {
    let excluded = total_rows.saturating_sub(matching_rows);
    let mut rows: Vec<Vec<CellValue>> = Vec::new();

    rows.push(vec![
        CellValue::from("Metadata"),
        CellValue::from("Source Table"),
        CellValue::from("info"),
        CellValue::from(source_name),
        CellValue::from("Dataset exported from AnchorGenius Crawl"),
    ]);
    rows.push(vec![
        CellValue::from("Metadata"),
        CellValue::from("Exported Rows"),
        CellValue::from("count"),
        CellValue::Int(matching_rows as i64),
        CellValue::from(format!(
            "{matching_rows} of {total_rows} rows included ({excluded} filtered out)"
        )),
    ]);

    if let Some(sort) = &spec.sort {
        let dir = if sort.descending {
            "Descending"
        } else {
            "Ascending"
        };
        rows.push(vec![
            CellValue::from("Sort"),
            CellValue::from(sort.column_name.clone()),
            CellValue::from(if sort.descending { "desc" } else { "asc" }),
            CellValue::from(dir),
            CellValue::from(format!("Column #{}", sort.column_index + 1)),
        ]);
    } else {
        rows.push(vec![
            CellValue::from("Sort"),
            CellValue::from("Default Order"),
            CellValue::from("none"),
            CellValue::from("Default"),
            CellValue::from("No custom column sort applied"),
        ]);
    }

    if !spec.search.trim().is_empty() {
        rows.push(vec![
            CellValue::from("Search"),
            CellValue::from("All Columns"),
            CellValue::from("contains"),
            CellValue::from(spec.search.trim()),
            CellValue::from("Case-insensitive match across every column"),
        ]);
    }

    for (ctx_field, ctx_val) in &spec.context_filters {
        rows.push(vec![
            CellValue::from("View Scope"),
            CellValue::from(ctx_field.clone()),
            CellValue::from("equals"),
            CellValue::from(ctx_val.clone()),
            CellValue::from("Active tab or hub filter when exported"),
        ]);
    }

    for cf in &spec.column_filters {
        rows.push(vec![
            CellValue::from("Column Filter"),
            CellValue::from(cf.column_name.clone()),
            CellValue::from(cf.op.operator_label()),
            CellValue::from(cf.op.value_summary()),
            CellValue::from(format!("Column #{} cell filter", cf.column_index + 1)),
        ]);
    }

    if !spec.is_active() {
        rows.push(vec![
            CellValue::from("Filter Status"),
            CellValue::from("All Columns"),
            CellValue::from("none"),
            CellValue::from("Unfiltered"),
            CellValue::from("Full dataset exported with no active filters"),
        ]);
    }

    ExportSheet {
        name: "Filters Applied".to_string(),
        subtitle: Some(format!(
            "Filter and sort provenance for {source_name} ({matching_rows} of {total_rows} rows)"
        )),
        columns: vec![
            "Category".to_string(),
            "Field / Column".to_string(),
            "Operator".to_string(),
            "Value".to_string(),
            "Details".to_string(),
        ],
        rows,
    }
}

/// Write a filtered and sorted `ExportSheet` to `path` in `format`, embedding or writing
/// the `"Filters Applied"` provenance sheet whenever `spec.is_active()` is true.
pub fn write_filtered_sheet_to_path(
    sheet: &ExportSheet,
    spec: &TableViewSpec,
    format: ExportFormat,
    path: &Path,
) -> Result<FilteredWriteOutcome, ExportError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let result = apply_table_view(sheet, spec);
    let include_filters = spec.is_active();

    match format {
        ExportFormat::Xlsx => {
            let bytes = if include_filters {
                let wb = ExportWorkbook {
                    title: result.sheet.name.clone(),
                    sheets: vec![result.sheet.clone(), result.filters_sheet.clone()],
                };
                export_workbook_xlsx(&wb)?
            } else {
                crate::export_sheet_xlsx(&result.sheet)?
            };
            fs::write(path, &bytes)?;
            Ok(FilteredWriteOutcome {
                bytes_written: bytes.len(),
                total_rows: result.total_rows,
                exported_rows: result.matching_rows,
                filter_sheet_included: include_filters,
                companion_filter_path: None,
            })
        }
        ExportFormat::Csv => {
            let csv = export_sheet_csv(&result.sheet);
            let bytes = csv.as_bytes();
            fs::write(path, bytes)?;
            let companion = if include_filters {
                let filters_path = companion_filters_csv_path(path);
                let filters_csv = export_sheet_csv(&result.filters_sheet);
                fs::write(&filters_path, filters_csv.as_bytes())?;
                Some(filters_path)
            } else {
                None
            };
            Ok(FilteredWriteOutcome {
                bytes_written: bytes.len(),
                total_rows: result.total_rows,
                exported_rows: result.matching_rows,
                filter_sheet_included: include_filters,
                companion_filter_path: companion,
            })
        }
        ExportFormat::Txt => {
            let mut content = export_sheet_txt(&result.sheet);
            if include_filters {
                content.push_str("\n\n");
                content.push_str(&export_sheet_txt(&result.filters_sheet));
            }
            let bytes = content.as_bytes();
            fs::write(path, bytes)?;
            Ok(FilteredWriteOutcome {
                bytes_written: bytes.len(),
                total_rows: result.total_rows,
                exported_rows: result.matching_rows,
                filter_sheet_included: include_filters,
                companion_filter_path: None,
            })
        }
        ExportFormat::Json => {
            let payload = if include_filters {
                export_filtered_sheet_json(&result, spec)?
            } else {
                crate::export_sheet_json(&result.sheet)?
            };
            let bytes = payload.as_bytes();
            fs::write(path, bytes)?;
            Ok(FilteredWriteOutcome {
                bytes_written: bytes.len(),
                total_rows: result.total_rows,
                exported_rows: result.matching_rows,
                filter_sheet_included: include_filters,
                companion_filter_path: None,
            })
        }
        ExportFormat::Html => {
            let doc = filtered_result_to_report_document(&result, include_filters);
            let bytes_written = write_report_html(&doc, &ReportOptions::default(), path)?;
            Ok(FilteredWriteOutcome {
                bytes_written,
                total_rows: result.total_rows,
                exported_rows: result.matching_rows,
                filter_sheet_included: include_filters,
                companion_filter_path: None,
            })
        }
        ExportFormat::Pdf => {
            let doc = filtered_result_to_report_document(&result, include_filters);
            let bytes_written = render_report_pdf(&doc, &ReportOptions::default(), path)?;
            Ok(FilteredWriteOutcome {
                bytes_written,
                total_rows: result.total_rows,
                exported_rows: result.matching_rows,
                filter_sheet_included: include_filters,
                companion_filter_path: None,
            })
        }
    }
}

fn companion_filters_csv_path(csv_path: &Path) -> PathBuf {
    let mut file_name = csv_path
        .file_stem()
        .filter(|s| !s.is_empty())
        .map(OsStr::to_os_string)
        .unwrap_or_else(|| OsString::from("export"));
    file_name.push("-filters.csv");
    match csv_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

fn export_filtered_sheet_json(
    result: &FilteredSheetResult,
    spec: &TableViewSpec,
) -> Result<String, ExportError> {
    #[derive(Serialize)]
    struct FilteredJsonPayload<'a> {
        name: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        subtitle: Option<&'a str>,
        columns: &'a [String],
        row_count: usize,
        total_rows: usize,
        filters_applied: &'a TableViewSpec,
        filters_sheet: JsonExportSheet<'a>,
        rows: Vec<Vec<serde_json::Value>>,
    }

    let payload = FilteredJsonPayload {
        name: &result.sheet.name,
        subtitle: result.sheet.subtitle.as_deref(),
        columns: &result.sheet.columns,
        row_count: result.matching_rows,
        total_rows: result.total_rows,
        filters_applied: spec,
        filters_sheet: sheet_to_json_payload(
            &result.filters_sheet,
            result.filters_sheet.rows.len(),
        ),
        rows: sheet_rows_to_json(&result.sheet),
    };
    Ok(serde_json::to_string_pretty(&payload)?)
}

fn filtered_result_to_report_document(
    result: &FilteredSheetResult,
    include_filters: bool,
) -> ReportDocument {
    let subtitle = result.sheet.subtitle.clone().unwrap_or_default();
    let row_count = result.sheet.rows.len();
    let col_count = result.sheet.columns.len();
    let mut sections = Vec::new();
    if include_filters {
        sections.push(ReportSection::DataTable(ReportTableSpec {
            id: "filters-applied".to_string(),
            title: result.filters_sheet.name.clone(),
            subtitle: result.filters_sheet.subtitle.clone().unwrap_or_default(),
            columns: result.filters_sheet.columns.clone(),
            rows: result.filters_sheet.rows.clone(),
            searchable: false,
            initial_limit: 50,
        }));
    }
    sections.push(ReportSection::DataTable(ReportTableSpec {
        id: "sheet-data".to_string(),
        title: result.sheet.name.clone(),
        subtitle: subtitle.clone(),
        columns: result.sheet.columns.clone(),
        rows: result.sheet.rows.clone(),
        searchable: true,
        initial_limit: 50,
    }));

    ReportDocument {
        title: result.sheet.name.clone(),
        subtitle: subtitle.clone(),
        scope: ReportScope::Site,
        site_host: String::new(),
        run_label: format!("{row_count} of {} rows · {col_count} columns", result.total_rows),
        health_score: None,
        verdict_tone: ReportTone::Neutral,
        verdict_headline: result.sheet.name.clone(),
        verdict_detail: if subtitle.is_empty() {
            format!("Exported table with {row_count} rows and {col_count} columns.")
        } else {
            subtitle
        },
        sections,
    }
}

fn row_matches_search(row: &[CellValue], needle_lower: &str) -> bool {
    row.iter().any(|cell| {
        let display = format_cell_display(cell);
        display.to_lowercase().contains(needle_lower)
    })
}

fn cell_is_blank(cell: &CellValue) -> bool {
    match cell {
        CellValue::Empty => true,
        CellValue::Text(s) => s.trim().is_empty(),
        CellValue::Float(v) | CellValue::Pct(v) => !v.is_finite(),
        CellValue::Int(_) | CellValue::Bool(_) => false,
    }
}

fn parse_cell_number(cell: &CellValue) -> Option<f64> {
    match cell {
        CellValue::Int(n) => Some(*n as f64),
        CellValue::Float(v) | CellValue::Pct(v) if v.is_finite() => Some(*v),
        CellValue::Text(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            let cleaned = trimmed
                .trim_end_matches('%')
                .trim_end_matches("ms")
                .trim_end_matches('w')
                .trim_start_matches('D')
                .replace(',', "");
            let v = cleaned.trim().parse::<f64>().ok()?;
            v.is_finite().then_some(v)
        }
        _ => None,
    }
}

fn cell_matches_filter(cell: &CellValue, op: &ColumnFilterOp) -> bool {
    match op {
        ColumnFilterOp::Contains(query) => {
            let needle = query.trim().to_lowercase();
            if needle.is_empty() {
                return true;
            }
            format_cell_display(cell).to_lowercase().contains(&needle)
        }
        ColumnFilterOp::OneOf(values) => {
            if values.is_empty() {
                return true;
            }
            let display = format_cell_display(cell);
            let cell_lower = display.trim().to_lowercase();
            values.iter().any(|target| {
                let target_trimmed = target.trim();
                if target_trimmed.is_empty() {
                    cell_lower.is_empty()
                } else {
                    cell_lower == target_trimmed.to_lowercase()
                }
            })
        }
        ColumnFilterOp::NumericRange { min, max } => {
            let Some(val) = parse_cell_number(cell) else {
                return false;
            };
            if let Some(lo) = min
                && val < *lo
            {
                return false;
            }
            if let Some(hi) = max
                && val > *hi
            {
                return false;
            }
            true
        }
        ColumnFilterOp::IsEmpty => cell_is_blank(cell),
        ColumnFilterOp::NotEmpty => !cell_is_blank(cell),
    }
}

fn normalize_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

fn compare_display_strings(a: &CellValue, b: &CellValue) -> Ordering {
    let sa = format_cell_display(a);
    let sb = format_cell_display(b);
    sa.to_lowercase()
        .cmp(&sb.to_lowercase())
        .then_with(|| sa.cmp(&sb))
}

fn compare_cells_for_sort(a: &CellValue, b: &CellValue, descending: bool) -> Ordering {
    let a_empty = cell_is_blank(a);
    let b_empty = cell_is_blank(b);
    if a_empty && b_empty {
        return Ordering::Equal;
    }
    if a_empty {
        return Ordering::Greater;
    }
    if b_empty {
        return Ordering::Less;
    }

    let base = match (parse_cell_number(a), parse_cell_number(b)) {
        (Some(na), Some(nb)) => normalize_zero(na)
            .total_cmp(&normalize_zero(nb))
            .then_with(|| compare_display_strings(a, b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => compare_display_strings(a, b),
    };

    if descending { base.reverse() } else { base }
}

fn format_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v.round())
    } else {
        format!("{v:.2}")
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrd};

    use flate2::read::DeflateDecoder;

    use super::*;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn sample_sheet() -> ExportSheet {
        ExportSheet {
            name: "URL Ledger".to_string(),
            subtitle: Some("20 crawled URLs".to_string()),
            columns: vec![
                "Status".to_string(),
                "URL".to_string(),
                "Template".to_string(),
                "TTFB ms".to_string(),
                "Title".to_string(),
            ],
            rows: vec![
                vec![
                    CellValue::Int(200),
                    CellValue::from("https://example.test/"),
                    CellValue::from("CORE (/)"),
                    CellValue::Int(120),
                    CellValue::from("Home"),
                ],
                vec![
                    CellValue::Int(301),
                    CellValue::from("https://example.test/old-shoe"),
                    CellValue::from("/products/*"),
                    CellValue::Int(450),
                    CellValue::Empty,
                ],
                vec![
                    CellValue::Int(404),
                    CellValue::from("https://example.test/products/gone"),
                    CellValue::from("/products/*"),
                    CellValue::Int(890),
                    CellValue::from("Not Found"),
                ],
                vec![
                    CellValue::Int(200),
                    CellValue::from("https://example.test/products/shoe"),
                    CellValue::from("/products/*"),
                    CellValue::Int(620),
                    CellValue::from("Trail Shoe"),
                ],
            ],
        }
    }

    #[test]
    fn apply_table_view_filters_by_column_values_range_empty_and_sorts_numerically() {
        let sheet = sample_sheet();
        let mut spec = TableViewSpec::default();
        spec.toggle_value_filter(2, "Template", "/products/*");
        spec.set_numeric_range(3, "TTFB ms", Some(500.0), None);
        spec.set_sort(3, "TTFB ms", true);

        let res = apply_table_view(&sheet, &spec);
        assert_eq!(res.total_rows, 4);
        assert_eq!(res.matching_rows, 2);
        assert_eq!(res.matching_row_indices, vec![2, 3]);
        assert_eq!(res.sheet.rows[0][0], CellValue::Int(404));
        assert_eq!(res.sheet.rows[1][0], CellValue::Int(200));

        // Empty filter finds row 1 (missing Title).
        let mut empty_spec = TableViewSpec::default();
        empty_spec.set_empty_filter(4, "Title", true);
        let empty_res = apply_table_view(&sheet, &empty_spec);
        assert_eq!(empty_res.matching_row_indices, vec![1]);

        // Distinct values return counts sorted by frequency desc.
        let distinct_tpl = distinct_column_values(&sheet, 2, 10);
        assert_eq!(
            distinct_tpl,
            vec![("/products/*".to_string(), 3), ("CORE (/)".to_string(), 1)]
        );
        assert!(is_column_numeric(&sheet, 0));
        assert!(is_column_numeric(&sheet, 3));
        assert!(!is_column_numeric(&sheet, 1));
    }

    #[test]
    fn write_filtered_sheet_embeds_filters_applied_sheet_in_xlsx_txt_json_and_csv_companion() {
        let sheet = sample_sheet();
        let mut spec = TableViewSpec::default();
        spec.toggle_value_filter(0, "Status", "404");
        spec.toggle_value_filter(0, "Status", "301");
        spec.set_sort(3, "TTFB ms", true);
        spec.context_filters
            .push(("Template Scope".to_string(), "/products/*".to_string()));

        let dir = std::env::temp_dir().join(format!(
            "crawl-export-filter-test-{}-{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, AtomicOrd::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("mkdir");

        // 1. XLSX must contain 2 worksheets: data sheet + "Filters Applied".
        let xlsx_path = dir.join("filtered.xlsx");
        let xlsx_out = write_filtered_sheet_to_path(&sheet, &spec, ExportFormat::Xlsx, &xlsx_path)
            .expect("xlsx export");
        assert_eq!(xlsx_out.total_rows, 4);
        assert_eq!(xlsx_out.exported_rows, 2);
        assert!(xlsx_out.filter_sheet_included);
        let xlsx_bytes = fs::read(&xlsx_path).expect("read xlsx");
        let wb_xml = extract_zip_entry(&xlsx_bytes, "xl/workbook.xml").expect("workbook.xml");
        assert!(wb_xml.contains("name=\"URL Ledger\""), "wb={wb_xml}");
        assert!(wb_xml.contains("name=\"Filters Applied\""), "wb={wb_xml}");
        let sheet2_xml =
            extract_zip_entry(&xlsx_bytes, "xl/worksheets/sheet2.xml").expect("sheet2.xml");
        assert!(sheet2_xml.contains("Status"), "sheet2={sheet2_xml}");
        assert!(sheet2_xml.contains("404, 301"), "sheet2={sheet2_xml}");
        assert!(sheet2_xml.contains("TTFB ms"), "sheet2={sheet2_xml}");
        assert!(sheet2_xml.contains("Template Scope"), "sheet2={sheet2_xml}");

        // 2. TXT includes "# Filters Applied" provenance table.
        let txt_path = dir.join("filtered.txt");
        write_filtered_sheet_to_path(&sheet, &spec, ExportFormat::Txt, &txt_path)
            .expect("txt export");
        let txt = fs::read_to_string(&txt_path).expect("read txt");
        assert!(txt.contains("# Filters Applied"), "txt={txt}");
        assert!(txt.contains("404, 301"), "txt={txt}");

        // 3. JSON embeds filters_applied and filters_sheet using consistent array rows.
        let json_path = dir.join("filtered.json");
        write_filtered_sheet_to_path(&sheet, &spec, ExportFormat::Json, &json_path)
            .expect("json export");
        let json_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&json_path).expect("read json"))
                .expect("parse json");
        assert_eq!(json_val["row_count"], 2);
        assert_eq!(json_val["total_rows"], 4);
        assert_eq!(json_val["filters_sheet"]["name"], "Filters Applied");
        assert!(json_val["rows"][0].is_array());
        assert_eq!(json_val["rows"][0][0], 404);
        assert_eq!(json_val["rows"][1][0], 301);

        // Unfiltered JSON export uses the exact same array-row schema and row counts.
        let unfiltered_json_path = dir.join("unfiltered.json");
        write_filtered_sheet_to_path(
            &sheet,
            &TableViewSpec::default(),
            ExportFormat::Json,
            &unfiltered_json_path,
        )
        .expect("unfiltered json export");
        let unf_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&unfiltered_json_path).expect("read json"))
                .expect("parse unfiltered json");
        assert_eq!(unf_val["row_count"], 4);
        assert_eq!(unf_val["total_rows"], 4);
        assert!(unf_val["rows"][0].is_array());
        assert_eq!(unf_val["rows"][0][0], 200);
        assert!(unf_val.get("filters_applied").is_none());
        assert!(unf_val.get("filters_sheet").is_none());

        // 4. CSV writes pure RFC 4180 data + companion -filters.csv provenance sheet.
        let csv_path = dir.join("filtered.csv");
        let csv_out = write_filtered_sheet_to_path(&sheet, &spec, ExportFormat::Csv, &csv_path)
            .expect("csv export");
        let comp = csv_out
            .companion_filter_path
            .expect("companion filters csv");
        assert!(comp.exists());
        let csv_data = fs::read_to_string(&csv_path).expect("read csv");
        assert_eq!(csv_data.lines().count(), 3); // header + 2 matching rows
        let csv_filters = fs::read_to_string(&comp).expect("read filters csv");
        assert!(csv_filters.contains("Column Filter,Status,in,\"404, 301\""));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compare_cells_is_strict_total_order_on_mixed_types_and_sorts_text_numbers() {
        let samples = vec![
            CellValue::Int(10),
            CellValue::Text("10".into()),
            CellValue::Text("2".into()),
            CellValue::Int(2),
            CellValue::Float(-0.0),
            CellValue::Float(0.0),
            CellValue::Pct(50.0),
            CellValue::Text("D2".into()),
            CellValue::Text("D10".into()),
            CellValue::Text("450ms".into()),
            CellValue::Text("1200ms".into()),
            CellValue::Text("200".into()),
            CellValue::Text("404".into()),
            CellValue::Text("alpha".into()),
            CellValue::Text("Beta".into()),
            CellValue::Text("München".into()),
            CellValue::Text("münchen".into()),
            CellValue::Empty,
            CellValue::Text("   ".into()),
            CellValue::Float(f64::NAN),
            CellValue::Float(f64::INFINITY),
            CellValue::Pct(f64::NEG_INFINITY),
        ];

        for descending in [false, true] {
            for a in &samples {
                assert_eq!(compare_cells_for_sort(a, a, descending), Ordering::Equal);
                for b in &samples {
                    let ab = compare_cells_for_sort(a, b, descending);
                    let ba = compare_cells_for_sort(b, a, descending);
                    assert_eq!(ab, ba.reverse(), "antisymmetry failed for {a:?} vs {b:?}");
                    for c in &samples {
                        let bc = compare_cells_for_sort(b, c, descending);
                        let ac = compare_cells_for_sort(a, c, descending);
                        if ab == Ordering::Less && bc == Ordering::Less {
                            assert_eq!(
                                ac,
                                Ordering::Less,
                                "transitivity (<) failed for {a:?}, {b:?}, {c:?}"
                            );
                        }
                        if ab == Ordering::Equal && bc == Ordering::Equal {
                            assert_eq!(
                                ac,
                                Ordering::Equal,
                                "transitivity (==) failed for {a:?}, {b:?}, {c:?}"
                            );
                        }
                    }
                }
            }
        }

        // Repeat samples to exceed driftsort small-slice threshold without panicking.
        let mut big_rows = Vec::new();
        for _ in 0..4 {
            for cell in &samples {
                big_rows.push(vec![cell.clone()]);
            }
        }
        let big_sheet = ExportSheet {
            name: "Mixed".into(),
            subtitle: None,
            columns: vec!["Val".into()],
            rows: big_rows,
        };
        let mut asc = TableViewSpec::default();
        asc.set_sort(0, "Val", false);
        let sorted_asc = apply_table_view(&big_sheet, &asc);
        assert_eq!(sorted_asc.matching_rows, samples.len() * 4);

        let mut desc = TableViewSpec::default();
        desc.set_sort(0, "Val", true);
        let sorted_desc = apply_table_view(&big_sheet, &desc);
        assert_eq!(sorted_desc.matching_rows, samples.len() * 4);

        // Text-formatted numeric columns sort numerically (D2 < D10, 450ms < 1200ms, 200 < 404).
        let text_num_sheet = ExportSheet {
            name: "Text Metrics".into(),
            subtitle: None,
            columns: vec!["Depth".into(), "TTFB".into(), "Status".into()],
            rows: vec![
                vec![CellValue::from("D10"), CellValue::from("1200ms"), CellValue::from("404")],
                vec![CellValue::from("D2"), CellValue::from("450ms"), CellValue::from("200")],
                vec![CellValue::from("D1"), CellValue::from("90ms"), CellValue::from("301")],
            ],
        };
        let mut by_depth = TableViewSpec::default();
        by_depth.set_sort(0, "Depth", false);
        let depth_sorted = apply_table_view(&text_num_sheet, &by_depth);
        assert_eq!(depth_sorted.matching_row_indices, vec![2, 1, 0]);

        let mut by_ttfb = TableViewSpec::default();
        by_ttfb.set_sort(1, "TTFB", false);
        let ttfb_sorted = apply_table_view(&text_num_sheet, &by_ttfb);
        assert_eq!(ttfb_sorted.matching_row_indices, vec![2, 1, 0]);

        let mut by_status = TableViewSpec::default();
        by_status.set_sort(2, "Status", false);
        let status_sorted = apply_table_view(&text_num_sheet, &by_status);
        assert_eq!(status_sorted.matching_row_indices, vec![1, 2, 0]);
    }

    #[test]
    fn non_finite_floats_and_pcts_are_treated_as_blank() {
        let sheet = ExportSheet {
            name: "NonFinite".into(),
            subtitle: None,
            columns: vec!["Metric".into()],
            rows: vec![
                vec![CellValue::Float(2.5)],
                vec![CellValue::Float(f64::NAN)],
                vec![CellValue::Pct(f64::INFINITY)],
                vec![CellValue::Float(f64::NEG_INFINITY)],
                vec![CellValue::Float(1.0)],
                vec![CellValue::Empty],
            ],
        };

        let mut is_empty = TableViewSpec::default();
        is_empty.set_empty_filter(0, "Metric", true);
        let empty_res = apply_table_view(&sheet, &is_empty);
        assert_eq!(empty_res.matching_row_indices, vec![1, 2, 3, 5]);

        let mut not_empty = TableViewSpec::default();
        not_empty.set_empty_filter(0, "Metric", false);
        let non_empty_res = apply_table_view(&sheet, &not_empty);
        assert_eq!(non_empty_res.matching_row_indices, vec![0, 4]);

        // Blanks (including NaN and Inf) always sort after finite values in both directions.
        let mut sort_desc = TableViewSpec::default();
        sort_desc.set_sort(0, "Metric", true);
        let desc_res = apply_table_view(&sheet, &sort_desc);
        assert_eq!(&desc_res.matching_row_indices[..2], &[0, 4]);
    }

    #[test]
    fn unicode_case_folding_and_strict_empty_one_of_semantics() {
        let sheet = ExportSheet {
            name: "Cities".into(),
            subtitle: None,
            columns: vec!["City".into()],
            rows: vec![
                vec![CellValue::from("München")],
                vec![CellValue::from("münchen")],
                vec![CellValue::from("münchen")],
                vec![CellValue::from("Foo")],
                vec![CellValue::from("foo")],
                vec![CellValue::from("(empty)")],
                vec![CellValue::Empty],
                vec![CellValue::from("   ")],
            ],
        };

        // distinct_column_values buckets case-insensitively (Unicode), preferring highest frequency
        // then lexicographical tie-break.
        let distinct = distinct_column_values(&sheet, 0, 20);
        assert_eq!(
            distinct,
            vec![
                ("münchen".to_string(), 3),
                (String::new(), 2),
                ("Foo".to_string(), 2),
                ("(empty)".to_string(), 1),
            ]
        );

        // Literal "(empty)" in OneOf matches ONLY the literal "(empty)" cell, never blank cells.
        let mut literal_empty = TableViewSpec::default();
        literal_empty.set_one_of_filter(0, "City", vec![EMPTY_CELL_LABEL.to_string()]);
        let literal_res = apply_table_view(&sheet, &literal_empty);
        assert_eq!(literal_res.matching_row_indices, vec![5]);

        // Empty string "" in OneOf matches ONLY blank cells, never literal "(empty)".
        let mut blank_only = TableViewSpec::default();
        blank_only.toggle_value_filter(0, "City", "");
        let blank_res = apply_table_view(&sheet, &blank_only);
        assert_eq!(blank_res.matching_row_indices, vec![6, 7]);
        assert_eq!(
            blank_only.column_filters[0].op.value_summary(),
            EMPTY_CELL_LABEL
        );

        // Unicode case-folding in OneOf, Contains, search, and toggle_value_filter.
        let mut spec = TableViewSpec::default();
        spec.toggle_value_filter(0, "City", "MÜNCHEN");
        assert_eq!(apply_table_view(&sheet, &spec).matching_row_indices, vec![0, 1, 2]);
        spec.toggle_value_filter(0, "City", "münchen");
        assert!(spec.column_filters.is_empty());

        let mut contains_spec = TableViewSpec::default();
        contains_spec.set_contains_filter(0, "City", "ÜNCH");
        assert_eq!(
            apply_table_view(&sheet, &contains_spec).matching_row_indices,
            vec![0, 1, 2]
        );

        let search_spec = TableViewSpec {
            search: "MÜNCHEN".to_string(),
            ..TableViewSpec::default()
        };
        assert_eq!(
            apply_table_view(&sheet, &search_spec).matching_row_indices,
            vec![0, 1, 2]
        );
    }

    #[test]
    fn companion_filters_csv_path_preserves_stems_and_non_utf8_bytes() {
        assert_eq!(
            companion_filters_csv_path(Path::new("/tmp/audit.csv")),
            PathBuf::from("/tmp/audit-filters.csv")
        );
        assert_eq!(
            companion_filters_csv_path(Path::new("audit.csv")),
            PathBuf::from("audit-filters.csv")
        );
        assert_eq!(
            companion_filters_csv_path(Path::new("")),
            PathBuf::from("export-filters.csv")
        );

        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt as _;
            let raw = OsStr::from_bytes(b"/tmp/report-\xff.csv");
            let companion = companion_filters_csv_path(Path::new(raw));
            assert_eq!(
                companion.as_os_str().as_bytes(),
                b"/tmp/report-\xff-filters.csv"
            );
        }
    }

    fn extract_zip_entry(zip: &[u8], target_name: &str) -> Option<String> {
        let mut i = 0usize;
        while i + 30 <= zip.len() {
            if &zip[i..i + 4] != b"PK\x03\x04" {
                break;
            }
            let comp_method = u16::from_le_bytes([zip[i + 8], zip[i + 9]]);
            let comp_size =
                u32::from_le_bytes([zip[i + 18], zip[i + 19], zip[i + 20], zip[i + 21]]) as usize;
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
}
