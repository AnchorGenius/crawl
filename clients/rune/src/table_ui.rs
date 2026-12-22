//! Reusable Inkwake visual sort, per-column cell-value filter modal, active filter chips,
//! and filter-aware export toolbar shared across every table and list in AnchorGenius Crawl.

use std::sync::Arc;

use crawl_app_api::{
    ChartExportKind, ColumnFilterOp, EMPTY_CELL_LABEL, ExportSheet, InkwakePalette, TableViewSpec,
    apply_table_view, distinct_column_values, is_column_numeric,
};
use rune::shape::{LineCap, Shape};
use rune::tok::type_;
use rune::{Color, Cursor, El, TextEdit, canvas_with, col, el, row, spacer, text, text_input};

use crate::State;
use crate::export_ui;
use crate::theme::{
    TY_BODY, TY_CARD_TITLE, TY_EYEBROW, TY_LABEL, TY_MONO_SM, ViewportLayout, action_button,
    check_box, icon_close, icon_drawer_chevron, is_dark_palette, list_rule, modal_backdrop,
    modal_card, pill, rgba, vscroll_keyed, with_alpha,
};

/// Active Column Filter & Sort Modal state stored on `State` (at most one open at a time).
pub struct ActiveTableFilterModal {
    pub table_key: String,
    pub title: String,
    pub sheet: Arc<ExportSheet>,
    pub active_col: usize,
    pub search_input: TextEdit,
    pub contains_input: TextEdit,
    pub min_input: TextEdit,
    pub max_input: TextEdit,
    pub value_search_input: TextEdit,
    pub range_error: Option<String>,
    /// Cached per-column distinct values and numeric classification (recomputed only on col switch).
    pub cached_distinct_values: Vec<(String, usize)>,
    pub cached_col_is_numeric: bool,
    /// Cached live matching/total row counts (recomputed only when table_view_spec changes).
    pub cached_matching_rows: usize,
    pub cached_total_rows: usize,
}

impl ActiveTableFilterModal {
    pub fn open(
        table_key: String,
        title: String,
        sheet: Arc<ExportSheet>,
        initial_col: usize,
        spec: &TableViewSpec,
    ) -> Self {
        let max_col = sheet.columns.len().saturating_sub(1);
        let active_col = initial_col.min(max_col);
        let mut search_input = TextEdit::default();
        search_input.replace_text(&spec.search);
        let mut modal = Self {
            table_key,
            title,
            sheet,
            active_col,
            search_input,
            contains_input: TextEdit::default(),
            min_input: TextEdit::default(),
            max_input: TextEdit::default(),
            value_search_input: TextEdit::default(),
            range_error: None,
            cached_distinct_values: Vec::new(),
            cached_col_is_numeric: false,
            cached_matching_rows: 0,
            cached_total_rows: 0,
        };
        modal.sync_column_inputs(spec);
        modal.refresh_column_cache();
        modal.refresh_live_counts(spec);
        modal
    }

    pub fn refresh_column_cache(&mut self) {
        self.cached_col_is_numeric = is_column_numeric(&self.sheet, self.active_col);
        self.cached_distinct_values = distinct_column_values(&self.sheet, self.active_col, 200);
    }

    pub fn refresh_live_counts(&mut self, spec: &TableViewSpec) {
        let res = apply_table_view(&self.sheet, spec);
        self.cached_matching_rows = res.matching_rows;
        self.cached_total_rows = res.total_rows;
    }

    pub fn sync_column_inputs(&mut self, spec: &TableViewSpec) {
        self.contains_input.replace_text("");
        self.min_input.replace_text("");
        self.max_input.replace_text("");
        self.value_search_input.replace_text("");
        self.range_error = None;

        if let Some(cf) = spec.column_filter(self.active_col) {
            match &cf.op {
                ColumnFilterOp::Contains(q) => {
                    self.contains_input.replace_text(q);
                }
                ColumnFilterOp::NumericRange { min, max } => {
                    if let Some(lo) = min {
                        self.min_input.replace_text(format_bound(*lo));
                    }
                    if let Some(hi) = max {
                        self.max_input.replace_text(format_bound(*hi));
                    }
                }
                ColumnFilterOp::OneOf(_) | ColumnFilterOp::IsEmpty | ColumnFilterOp::NotEmpty => {}
            }
        }
    }

    pub fn active_col_name(&self) -> String {
        self.sheet
            .columns
            .get(self.active_col)
            .cloned()
            .unwrap_or_else(|| format!("Column {}", self.active_col + 1))
    }
}

fn format_bound(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v.round())
    } else {
        format!("{v:.2}")
    }
}

/// Crisp GPU stroke funnel icon used on column filter buttons and toolbars.
pub fn icon_funnel(size: f32, color: Color) -> El {
    canvas_with(move |bounds, _| {
        let s = bounds[0].min(bounds[1]) / 16.0;
        let sw = (1.55 * s).max(1.1);
        let path = format!(
            "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z",
            2.2 * s,
            3.0 * s,
            13.8 * s,
            3.0 * s,
            9.6 * s,
            8.0 * s,
            9.6 * s,
            13.0 * s,
            6.4 * s,
            11.4 * s,
            6.4 * s,
            8.0 * s
        );
        Shape::new().stroke_svg(&path, sw, LineCap::Round, color)
    })
    .size(size, size)
}

/// Unified header toolbar placing a visual `Filter` button right beside the filter-aware
/// `CSV | XLSX | TXT` export capsule so every exportable table/list supports sorting,
/// per-column cell-value filtering, and filter-aware export provenance.
#[allow(clippy::too_many_arguments)]
pub fn table_controls_bar(
    key_prefix: &'static str,
    table_key: &'static str,
    title: impl Into<String>,
    sheet: impl Into<Arc<ExportSheet>>,
    kind: ChartExportKind,
    context_filters: Vec<(String, String)>,
    s: &State,
    p: InkwakePalette,
) -> El {
    table_controls(key_prefix, table_key, title, sheet, kind, context_filters, false, s, p)
}

/// [`table_controls_bar`] for narrow card headers: with `icon_filter` the idle `Filter` control
/// shows only its funnel. The label returns as soon as a filter or sort is active.
#[allow(clippy::too_many_arguments)]
pub fn table_controls(
    key_prefix: &'static str,
    table_key: &'static str,
    title: impl Into<String>,
    sheet: impl Into<Arc<ExportSheet>>,
    kind: ChartExportKind,
    context_filters: Vec<(String, String)>,
    icon_filter: bool,
    s: &State,
    p: InkwakePalette,
) -> El {
    let spec = s.table_view_spec(table_key);
    let merged_spec = spec.with_context_filters(context_filters);
    let filter_btn = filter_trigger_btn(
        key_prefix,
        table_key,
        title.into(),
        sheet,
        spec,
        icon_filter,
        p,
    );
    let export_bar = export_ui::chart_export_bar_filtered(
        key_prefix,
        kind,
        merged_spec,
        p,
    );
    row()
        .key(format!("{key_prefix}-table-controls"))
        .gap(5.0)
        .center_y()
        .child(filter_btn)
        .child(export_bar)
}

/// Compact `Filter` / `Filter (N)` trigger button that opens the Column Filter & Sort modal.
pub fn table_filter_trigger_btn(
    key_prefix: &'static str,
    table_key: &'static str,
    title: String,
    sheet: impl Into<Arc<ExportSheet>>,
    spec: &TableViewSpec,
    p: InkwakePalette,
) -> El {
    filter_trigger_btn(key_prefix, table_key, title, sheet, spec, false, p)
}

fn filter_trigger_btn(
    key_prefix: &'static str,
    table_key: &'static str,
    title: String,
    sheet: impl Into<Arc<ExportSheet>>,
    spec: &TableViewSpec,
    icon_only_when_idle: bool,
    p: InkwakePalette,
) -> El {
    let sheet_arc: Arc<ExportSheet> = sheet.into();
    let active_filters = spec.active_filter_count();
    let has_sort = spec.sort.is_some();
    let active = active_filters > 0 || has_sort;
    let label = if active_filters > 0 && has_sort {
        format!("Filter ({active_filters}) · Sort")
    } else if active_filters > 0 {
        format!("Filter ({active_filters})")
    } else if has_sort {
        "Sorted".to_owned()
    } else {
        "Filter".to_owned()
    };

    let dark = is_dark_palette(p);
    let fg = if active { rgba(p.sea) } else { rgba(p.ink2) };
    let bg = if active {
        rgba(p.sea_soft)
    } else {
        rgba(p.sunk)
    };
    let border = if active {
        with_alpha(p.sea, if dark { 0.85 } else { 0.65 })
    } else {
        with_alpha(p.line_soft, 0.32)
    };

    let initial_col = spec
        .column_filters
        .first()
        .map(|f| f.column_index)
        .or_else(|| spec.sort.as_ref().map(|s| s.column_index))
        .unwrap_or(0);

    let mut btn = row()
        .key(format!("{key_prefix}-filter-btn"))
        .role("button")
        .label(format!("Sort and filter {title}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(22.0)
        .px(7.5)
        .gap(4.0)
        .center_y()
        .radius(6.0)
        .fill(bg)
        .border(1.0, border)
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |st: &mut State| {
            st.open_table_filter_modal(
                table_key.to_owned(),
                title.clone(),
                Arc::clone(&sheet_arc),
                initial_col,
            );
        })
        .child(icon_funnel(11.0, fg));
    if active || !icon_only_when_idle {
        btn = btn.child(text(label).font(TY_MONO_SM).color(fg));
    }
    btn
}

/// Column label with a drawn sort chevron: down for descending, up for ascending, none when idle.
pub fn sort_label(label: &'static str, sorted_desc: Option<bool>, fg: Color) -> El {
    let mut lbl = row()
        .gap(3.0)
        .center_y()
        .shrink()
        .min_w(0.0)
        .child(text(label).font(TY_EYEBROW).color(fg).shrink().truncate());
    if let Some(desc) = sorted_desc {
        lbl = lbl.child(icon_drawer_chevron(9.0, desc, fg));
    }
    lbl
}

/// Interactive sortable + per-column filterable table header cell.
/// Clicking the column label cycles ascending/descending/default sort; clicking the inline
/// funnel button opens the Column Filter & Cell-Value Picker directly on `col_idx`.
#[allow(clippy::too_many_arguments)]
pub fn col_header_cell(
    key_prefix: &'static str,
    table_key: &'static str,
    modal_title: impl Into<String>,
    sheet: impl Into<Arc<ExportSheet>>,
    col_idx: usize,
    label: &'static str,
    numeric_default_desc: bool,
    s: &State,
    p: InkwakePalette,
) -> El {
    let sheet_arc: Arc<ExportSheet> = sheet.into();
    let spec = s.table_view_spec(table_key);
    let col_name = sheet_arc
        .columns
        .get(col_idx)
        .cloned()
        .unwrap_or_else(|| label.to_owned());
    let is_sorted = spec.sort.as_ref().is_some_and(|st| st.column_index == col_idx);
    let sorted_desc = spec
        .sort
        .as_ref()
        .filter(|st| st.column_index == col_idx)
        .map(|st| st.descending);
    let is_filtered = spec.column_filter(col_idx).is_some();

    let col_name_sort = col_name.clone();
    let title_owned = modal_title.into();
    let sort_fg = if is_sorted {
        rgba(p.sea)
    } else {
        rgba(p.muted)
    };
    let funnel_fg = if is_filtered {
        rgba(p.ink)
    } else {
        with_alpha(p.muted, 0.72)
    };

    let sort_btn = row()
        .key(format!("{key_prefix}-sort-c{col_idx}"))
        .role("button")
        .label(format!("Sort by {col_name}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(20.0)
        .center_y()
        .radius(4.0)
        .hover_fill(with_alpha(p.sea_soft, 0.75))
        .on_press(move |st: &mut State| {
            st.toggle_table_sort(table_key, col_idx, &col_name_sort, numeric_default_desc);
        })
        .child(sort_label(label, sorted_desc, sort_fg));

    let filter_btn = el()
        .key(format!("{key_prefix}-filt-c{col_idx}"))
        .role("button")
        .label(format!("Filter column {col_name}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .size(18.0, 18.0)
        .center()
        .radius(4.0)
        .fill(if is_filtered {
            rgba(p.gold_soft)
        } else {
            Color::TRANSPARENT
        })
        .border(
            if is_filtered { 1.0 } else { 0.0 },
            if is_filtered {
                rgba(p.gold)
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |st: &mut State| {
            st.open_table_filter_modal(
                table_key.to_owned(),
                title_owned.clone(),
                Arc::clone(&sheet_arc),
                col_idx,
            );
        })
        .child(icon_funnel(10.0, funnel_fg));

    row()
        .gap(2.0)
        .center_y()
        .min_w(0.0)
        .child(sort_btn)
        .child(filter_btn)
}

/// Slim inline strip shown directly above table rows whenever any user sort, quick search,
/// or per-column cell filter is active. Returns `None` when the table is untouched.
#[allow(clippy::too_many_arguments)]
pub fn active_filters_strip(
    key_prefix: &'static str,
    table_key: &'static str,
    title: impl Into<String>,
    sheet: impl Into<Arc<ExportSheet>>,
    total_rows: usize,
    shown_rows: usize,
    s: &State,
    p: InkwakePalette,
) -> Option<El> {
    let title_owned = title.into();
    let sheet_arc: Arc<ExportSheet> = sheet.into();
    active_filters_strip_lazy(
        key_prefix,
        table_key,
        total_rows,
        shown_rows,
        s,
        p,
        move |st: &mut State| {
            st.open_table_filter_modal(
                table_key.to_owned(),
                title_owned.clone(),
                Arc::clone(&sheet_arc),
                0,
            );
        },
    )
}

/// Variant of [`active_filters_strip`] whose `+ Filter` button invokes a lazy callback so
/// large virtualized tables (like the 10k-row URL Ledger) build zero `ExportSheet` data per frame.
#[allow(clippy::too_many_arguments)]
pub fn active_filters_strip_lazy(
    key_prefix: &'static str,
    table_key: &'static str,
    total_rows: usize,
    shown_rows: usize,
    s: &State,
    p: InkwakePalette,
    on_edit: impl Fn(&mut State) + 'static,
) -> Option<El> {
    let spec = s.table_view_spec(table_key);
    if !spec.has_user_controls() {
        return None;
    }

    let dark = is_dark_palette(p);
    let mut strip = row()
        .key(format!("{key_prefix}-active-filters"))
        .w_full()
        .px(8.0)
        .py(5.0)
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .radius(8.0)
        .fill(with_alpha(p.sea_soft, if dark { 0.55 } else { 0.65 }))
        .child(
            el().px(6.0)
                .py(1.5)
                .radius(4.0)
                .fill(rgba(p.panel))
                .border(1.0, with_alpha(p.sea, 0.40))
                .child(
                    text(format!("Showing {shown_rows} of {total_rows}"))
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea)),
                ),
        );

    if !spec.search.trim().is_empty() {
        let q = spec.search.trim().to_owned();
        strip = strip.child(
            removable_chip(
                format!("{key_prefix}-chip-search"),
                format!("Search: \"{q}\""),
                p,
                move |st| st.clear_table_search(table_key),
            ),
        );
    }

    if let Some(sort) = &spec.sort {
        let arrow = if sort.descending { "\u{2193}" } else { "\u{2191}" };
        strip = strip.child(removable_chip(
            format!("{key_prefix}-chip-sort"),
            format!("Sort: {} {arrow}", sort.column_name),
            p,
            move |st| st.clear_table_sort(table_key),
        ));
    }

    for cf in &spec.column_filters {
        let col_idx = cf.column_index;
        let chip_txt = cf.op.chip_label(&cf.column_name);
        strip = strip.child(removable_chip(
            format!("{key_prefix}-chip-col-{col_idx}"),
            chip_txt,
            p,
            move |st| st.clear_table_column_filter(table_key, col_idx),
        ));
    }

    strip = strip
        .child(spacer())
        .child(
            el().key(format!("{key_prefix}-chip-edit"))
                .role("button")
                .label("Edit column filters")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .px(6.5)
                .py(2.0)
                .radius(5.0)
                .fill(rgba(p.panel))
                .border(1.0, with_alpha(p.line_soft, 0.45))
                .hover_fill(rgba(p.sea_soft))
                .on_press(on_edit)
                .child(text("+ Filter").font(TY_MONO_SM).color(rgba(p.sea))),
        )
        .child(
            el().key(format!("{key_prefix}-chip-clear-all"))
                .role("button")
                .label("Clear all table filters")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .px(6.5)
                .py(2.0)
                .radius(5.0)
                .fill(rgba(p.panel))
                .border(1.0, with_alpha(p.coral, 0.45))
                .hover_fill(rgba(p.coral_soft))
                .on_press(move |st: &mut State| {
                    st.clear_table_filters(table_key);
                })
                .child(text("Clear all").font(TY_MONO_SM).color(rgba(p.coral))),
        );

    Some(strip)
}

fn removable_chip(
    key: String,
    label: String,
    p: InkwakePalette,
    on_remove: impl Fn(&mut State) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("Remove filter {label}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(20.0)
        .px(7.0)
        .gap(6.0)
        .center_y()
        .radius(5.0)
        .fill(rgba(p.panel))
        .border(1.0, with_alpha(p.line_soft, 0.45))
        .hover_fill(rgba(p.coral_soft))
        .on_press(on_remove)
        .child(
            text(label)
                .font(TY_MONO_SM)
                .color(rgba(p.ink))
                .max_w(260.0)
                .truncate(),
        )
        .child(icon_close(9.0, rgba(p.muted)))
}

/// One sort choice in the filter dialog: label plus the same drawn chevron as the table head.
fn sort_choice(
    key: &'static str,
    label: &'static str,
    descending: Option<bool>,
    active: bool,
    p: InkwakePalette,
) -> El {
    let fg = if active { rgba(p.ink) } else { rgba(p.muted) };
    let mut chip = row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(24.0)
        .px(9.0)
        .gap(5.0)
        .center_y()
        .radius(6.0)
        .fill(if active {
            rgba(p.sea_soft)
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if active {
                with_alpha(p.sea, 0.65)
            } else {
                with_alpha(p.line_soft, 0.32)
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .child(text(label).font(TY_LABEL).color(fg));
    if let Some(desc) = descending {
        chip = chip.child(icon_drawer_chevron(10.0, desc, fg));
    }
    chip
}

/// Interactive Column Filter & Cell-Value Picker modal rendered as a top-level overlay.
pub fn column_filter_modal(s: &State, p: InkwakePalette, vp: ViewportLayout) -> Option<El> {
    let modal = s.table_filter_modal.as_ref()?;
    let dark = is_dark_palette(p);
    let compact = vp.is_compact();
    let modal_w = (vp.width - 32.0).clamp(320.0, 720.0);

    let spec = s.table_view_spec(&modal.table_key);
    let active_col = modal.active_col;
    let active_col_name = modal.active_col_name();
    let col_is_numeric = modal.cached_col_is_numeric;
    let active_col_filter = spec.column_filter(active_col);

    // Header
    let table_key_clear_all = modal.table_key.clone();
    let header = row()
        .key("tfilter-modal-header")
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(
                    el().size(26.0, 26.0)
                        .radius(7.0)
                        .center()
                        .fill(rgba(p.sea_soft))
                        .border(1.0, with_alpha(p.sea, 0.55))
                        .child(icon_funnel(14.0, rgba(p.sea))),
                )
                .child(
                    col()
                        .gap(1.0)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(
                            text(format!("Sort & Filter · {}", modal.title))
                                .font(TY_CARD_TITLE)
                                .color(rgba(p.ink))
                                .truncate(),
                        )
                        .child(
                            text(format!(
                                "Showing {} of {} rows · {} columns",
                                modal.cached_matching_rows,
                                modal.cached_total_rows,
                                modal.sheet.columns.len()
                            ))
                            .font(TY_MONO_SM)
                            .color(rgba(p.sea))
                            .truncate(),
                        ),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(
                    action_button("tfilter-clear-all", "Clear All", false, p)
                        .h(26.0)
                        .px(9.0)
                        .on_press(move |st: &mut State| {
                            st.clear_table_filters(&table_key_clear_all);
                            if let Some(m) = st.table_filter_modal.as_mut() {
                                m.search_input.replace_text("");
                                m.contains_input.replace_text("");
                                m.min_input.replace_text("");
                                m.max_input.replace_text("");
                                m.range_error = None;
                            }
                        }),
                )
                .child(
                    action_button("tfilter-close", "Done", false, p)
                        .h(26.0)
                        .px(11.0)
                        .on_press(|st: &mut State| st.commit_and_close_table_filter_modal()),
                ),
        );

    // Quick search across all columns
    let search_bar = row()
        .key("tfilter-search-row")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text_input(&modal.search_input, type_::BODY)
                .single_line()
                .key("tfilter-global-search")
                .label("Quick search across all columns")
                .placeholder("Quick search any column...", rgba(p.muted))
                .color(rgba(p.ink))
                .grow(1.0)
                .shrink()
                .h(30.0)
                .px(10.0)
                .py(6.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line_soft, 0.50))
                .focus_border(rgba(p.sea))
                .on_edit(|st: &mut State| {
                    &mut st
                        .table_filter_modal
                        .as_mut()
                        .expect("filter modal open")
                        .search_input
                })
                .on_submit(|st: &mut State, _| st.apply_modal_global_search()),
        )
        .child(
            action_button("tfilter-apply-search", "Apply Search", false, p)
                .h(30.0)
                .px(10.0)
                .on_press(|st: &mut State| st.apply_modal_global_search()),
        );

    // Column Selector Grid (rows of up to 5 columns so even 14-column tables never overflow)
    let per_row = if compact { 3 } else { 5 };
    let mut col_grid = col().key("tfilter-col-grid").w_full().gap(5.0);
    for (r_idx, chunk) in modal.sheet.columns.chunks(per_row).enumerate() {
        let mut r = row().w_full().gap(5.0).center_y();
        for (offset, col_label) in chunk.iter().enumerate() {
            let c_idx = r_idx * per_row + offset;
            let is_selected = c_idx == active_col;
            let has_filt = spec.column_filter(c_idx).is_some();
            let sorted_desc = spec
                .sort
                .as_ref()
                .filter(|st| st.column_index == c_idx)
                .map(|st| st.descending);
            let in_use = has_filt || sorted_desc.is_some();
            let border_c = if is_selected {
                rgba(p.sea)
            } else if in_use {
                with_alpha(p.sea, 0.55)
            } else {
                with_alpha(p.line_soft, 0.28)
            };
            let bg_c = if is_selected {
                rgba(p.sea_soft)
            } else {
                Color::TRANSPARENT
            };
            let mark_c = rgba(p.sea);
            let mut chip = row()
                .key(format!("tfilter-col-tab-{c_idx}"))
                    .role("button")
                    .label(format!("Select column {col_label}"))
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .h(26.0)
                    .px(8.0)
                    .gap(5.0)
                    .center_y()
                    .radius(6.0)
                    .fill(bg_c)
                    .border(if is_selected { 1.5 } else { 1.0 }, border_c)
                    .hover_fill(rgba(p.sea_soft))
                    .on_press(move |st: &mut State| st.select_table_filter_column(c_idx))
                    .child(
                        text(col_label.clone())
                            .font(TY_MONO_SM)
                            .color(if is_selected || in_use {
                                rgba(p.ink)
                            } else {
                                rgba(p.ink2)
                            })
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    );
            if let Some(desc) = sorted_desc {
                chip = chip.child(icon_drawer_chevron(10.0, desc, mark_c));
            }
            if has_filt {
                chip = chip.child(icon_funnel(10.0, mark_c));
            }
            r = r.child(chip);
        }
        col_grid = col_grid.child(r);
    }

    // Selected Column Sort + Text/Numeric Controls
    let sort_is_asc = spec
        .sort
        .as_ref()
        .is_some_and(|st| st.column_index == active_col && !st.descending);
    let sort_is_desc = spec
        .sort
        .as_ref()
        .is_some_and(|st| st.column_index == active_col && st.descending);
    let tk_asc = modal.table_key.clone();
    let tk_desc = modal.table_key.clone();
    let tk_def = modal.table_key.clone();
    let cn_asc = active_col_name.clone();
    let cn_desc = active_col_name.clone();

    let sort_row = row()
        .key("tfilter-sort-row")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(text("SORT").font(TY_EYEBROW).color(rgba(p.muted)))
        .child(
            sort_choice("tfilter-sort-asc", "Ascending", Some(false), sort_is_asc, p)
                .on_press(move |st: &mut State| {
                    st.set_table_sort(&tk_asc, active_col, &cn_asc, false);
                }),
        )
        .child(
            sort_choice("tfilter-sort-desc", "Descending", Some(true), sort_is_desc, p)
                .on_press(move |st: &mut State| {
                    st.set_table_sort(&tk_desc, active_col, &cn_desc, true);
                }),
        )
        .child(
            sort_choice(
                "tfilter-sort-none",
                "Default",
                None,
                !sort_is_asc && !sort_is_desc,
                p,
            )
            .on_press(move |st: &mut State| {
                st.clear_table_sort(&tk_def);
            }),
        );

    let is_empty_on = matches!(
        active_col_filter.map(|f| &f.op),
        Some(ColumnFilterOp::IsEmpty)
    );
    let not_empty_on = matches!(
        active_col_filter.map(|f| &f.op),
        Some(ColumnFilterOp::NotEmpty)
    );
    let tk_emp = modal.table_key.clone();
    let tk_nemp = modal.table_key.clone();
    let tk_clr_col = modal.table_key.clone();
    let cn_emp = active_col_name.clone();
    let cn_nemp = active_col_name.clone();

    let contains_row = row()
        .key("tfilter-contains-row")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text_input(&modal.contains_input, type_::BODY)
                .single_line()
                .key("tfilter-contains-input")
                .label(format!("Filter {active_col_name} contains"))
                .placeholder(format!("Filter {active_col_name} contains..."), rgba(p.muted))
                .color(rgba(p.ink))
                .grow(1.0)
                .shrink()
                .h(30.0)
                .px(9.0)
                .py(6.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line_soft, 0.50))
                .focus_border(rgba(p.sea))
                .on_edit(|st: &mut State| {
                    &mut st
                        .table_filter_modal
                        .as_mut()
                        .expect("filter modal open")
                        .contains_input
                })
                .on_submit(|st: &mut State, _| st.apply_modal_contains_filter()),
        )
        .child(
            action_button("tfilter-apply-contains", "Apply", false, p)
                .h(30.0)
                .px(9.0)
                .on_press(|st: &mut State| st.apply_modal_contains_filter()),
        )
        .child(
            pill("tfilter-op-empty", "Empty", is_empty_on, p.warn, p.warn_soft, p)
                .h(26.0)
                .press_on_return()
                .on_press(move |st: &mut State| {
                    if is_empty_on {
                        st.clear_table_column_filter(&tk_emp, active_col);
                    } else {
                        st.set_table_empty_filter(&tk_emp, active_col, &cn_emp, true);
                    }
                }),
        )
        .child(
            pill(
                "tfilter-op-not-empty",
                "Non-empty",
                not_empty_on,
                p.good,
                p.good_soft,
                p,
            )
            .h(26.0)
            .press_on_return()
            .on_press(move |st: &mut State| {
                if not_empty_on {
                    st.clear_table_column_filter(&tk_nemp, active_col);
                } else {
                    st.set_table_empty_filter(&tk_nemp, active_col, &cn_nemp, false);
                }
            }),
        );

    let mut col_panel = col()
        .key("tfilter-col-panel")
        .w_full()
        .gap(9.0)
        .child(list_rule(p))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text(active_col_name.clone())
                        .font(TY_CARD_TITLE)
                        .color(rgba(p.ink)),
                )
                .child(
                    action_button("tfilter-clear-col", "Clear Column", false, p)
                        .h(22.0)
                        .px(8.0)
                        .on_press(move |st: &mut State| {
                            st.clear_table_column_filter(&tk_clr_col, active_col);
                            if let Some(m) = st.table_filter_modal.as_mut() {
                                m.contains_input.replace_text("");
                                m.min_input.replace_text("");
                                m.max_input.replace_text("");
                                m.range_error = None;
                            }
                        }),
                ),
        )
        .child(sort_row)
        .child(contains_row);

    if col_is_numeric {
        let range_row = row()
            .key("tfilter-range-row")
            .w_full()
            .gap(6.0)
            .center_y()
            .child(text("RANGE").font(TY_EYEBROW).color(rgba(p.muted)))
            .child(
                text_input(&modal.min_input, type_::BODY)
                    .single_line()
                    .key("tfilter-min-input")
                    .label("Minimum numeric value")
                    .placeholder("Min (e.g. 400)", rgba(p.muted))
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .h(28.0)
                    .px(8.0)
                    .py(5.0)
                    .radius(6.0)
                    .fill(rgba(p.sunk))
                    .border(1.0, with_alpha(p.line_soft, 0.50))
                    .focus_border(rgba(p.sea))
                    .on_edit(|st: &mut State| {
                        &mut st
                            .table_filter_modal
                            .as_mut()
                            .expect("filter modal open")
                            .min_input
                    })
                    .on_submit(|st: &mut State, _| {
                        let _ = st.apply_modal_numeric_range();
                    }),
            )
            .child(text("to").font(TY_MONO_SM).color(rgba(p.muted)))
            .child(
                text_input(&modal.max_input, type_::BODY)
                    .single_line()
                    .key("tfilter-max-input")
                    .label("Maximum numeric value")
                    .placeholder("Max (e.g. 1000)", rgba(p.muted))
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .h(28.0)
                    .px(8.0)
                    .py(5.0)
                    .radius(6.0)
                    .fill(rgba(p.sunk))
                    .border(1.0, with_alpha(p.line_soft, 0.50))
                    .focus_border(rgba(p.sea))
                    .on_edit(|st: &mut State| {
                        &mut st
                            .table_filter_modal
                            .as_mut()
                            .expect("filter modal open")
                            .max_input
                    })
                    .on_submit(|st: &mut State, _| {
                        let _ = st.apply_modal_numeric_range();
                    }),
            )
            .child(
                action_button("tfilter-apply-range", "Apply Range", false, p)
                    .h(28.0)
                    .px(9.0)
                    .on_press(|st: &mut State| {
                        let _ = st.apply_modal_numeric_range();
                    }),
            );
        col_panel = col_panel.child(range_row);
        if let Some(ref err) = modal.range_error {
            col_panel = col_panel.child(
                text(err.clone())
                    .key("tfilter-range-error")
                    .font(TY_MONO_SM)
                    .color(rgba(p.coral)),
            );
        }
    }

    // Distinct Cell Values Picker (served from cached_distinct_values, zero per-frame scan)
    let all_values = &modal.cached_distinct_values;
    let val_needle = modal.value_search_input.text.trim().to_lowercase();
    let visible_values: Vec<(String, usize)> = all_values
        .iter()
        .filter(|(val, _)| {
            if val_needle.is_empty() {
                return true;
            }
            let display = if val.is_empty() {
                EMPTY_CELL_LABEL
            } else {
                val.as_str()
            };
            display.to_lowercase().contains(&val_needle)
        })
        .cloned()
        .collect();

    let selected_one_of: Vec<String> = match active_col_filter.map(|f| &f.op) {
        Some(ColumnFilterOp::OneOf(vals)) => vals.clone(),
        _ => Vec::new(),
    };

    let mut values_header = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(
            text(format!(
                "FILTER BY CELL VALUE ({} distinct)",
                all_values.len()
            ))
            .font(TY_EYEBROW)
            .color(rgba(p.muted)),
        );
    if all_values.len() > 6 {
        values_header = values_header.child(
            text_input(&modal.value_search_input, type_::BODY)
                .single_line()
                .key("tfilter-value-search")
                .label("Search distinct values")
                .placeholder("Find cell value...", rgba(p.muted))
                .color(rgba(p.ink))
                .w(180.0)
                .h(24.0)
                .px(8.0)
                .py(3.5)
                .radius(5.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line_soft, 0.45))
                .focus_border(rgba(p.sea))
                .on_edit(|st: &mut State| {
                    &mut st
                        .table_filter_modal
                        .as_mut()
                        .expect("filter modal open")
                        .value_search_input
                }),
        );
    }

    let mut values_list = col().w_full().gap(1.0);
    if visible_values.is_empty() {
        values_list = values_list.child(
            text("No cell values match that search.")
                .font(TY_BODY)
                .color(rgba(p.muted))
                .px(8.0)
                .py(6.0),
        );
    } else {
        for (v_idx, (raw_val, count)) in visible_values.into_iter().enumerate() {
            let display_val = if raw_val.is_empty() {
                EMPTY_CELL_LABEL.to_owned()
            } else {
                raw_val.clone()
            };
            let raw_lower = raw_val.to_lowercase();
            let is_checked = selected_one_of
                .iter()
                .any(|sel| sel.to_lowercase() == raw_lower);
            let tk_val = modal.table_key.clone();
            let cn_val = active_col_name.clone();
            let toggle_val = raw_val;

            if v_idx > 0 {
                values_list = values_list.child(list_rule(p));
            }
            values_list = values_list.child(
                row()
                    .key(format!("tfilter-val-{active_col}-{v_idx}"))
                    .role("button")
                    .label(format!("Toggle cell value {display_val}"))
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(8.0)
                    .py(4.5)
                    .gap(8.0)
                    .center_y()
                    .justify_between()
                    .radius(5.0)
                    .fill(if is_checked {
                        rgba(p.sea_soft)
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(rgba(p.sea_soft))
                    .on_press(move |st: &mut State| {
                        st.toggle_table_value_filter(&tk_val, active_col, &cn_val, &toggle_val);
                    })
                    .child(
                        row()
                            .gap(7.0)
                            .center_y()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .child(check_box(is_checked, p))
                            .child(
                                text(display_val)
                                    .font(TY_LABEL)
                                    .color(rgba(p.ink))
                                    .grow(1.0)
                                    .shrink()
                                    .truncate(),
                            ),
                    )
                    .child(
                        text(if count == 1 {
                            "1 row".to_owned()
                        } else {
                            format!("{count} rows")
                        })
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                    ),
            );
        }
    }

    // The value list gives up height first, so the dialog and its footer stay inside a short window.
    let dialog_chrome_h = if vp.is_compact() { 530.0 } else { 484.0 };
    let values_h = (vp.height - dialog_chrome_h).clamp(76.0, 176.0);
    let values_scroll = vscroll_keyed(
        values_list.pr(4.0).w_full().h(values_h),
        "tfilter-values-scroll",
        p,
    );

    col_panel = col_panel.child(values_header).child(values_scroll);

    // Provenance footer
    let footer = row()
        .key("tfilter-modal-footer")
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(
            text("Exports keep these filters. XLSX adds a Filters Applied sheet, and CSV, TXT, and JSON list the filters.")
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .grow(1.0)
                .shrink()
                .wrap(),
        )
        .child(
            action_button("tfilter-done-footer", "Apply & Close", true, p)
                .on_press(|st: &mut State| st.commit_and_close_table_filter_modal()),
        );

    let card = modal_card("table-filter-modal-card", modal_w, compact, dark, p)
        .role("dialog")
        .label(format!("Sort and filter {}", modal.title))
        .modal(true, |st: &mut State| st.table_filter_modal = None)
        .child(header)
        .child(search_bar)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(text("COLUMNS").font(TY_EYEBROW).color(rgba(p.muted)))
                .child(col_grid),
        )
        .child(col_panel)
        .child(footer);

    Some(modal_backdrop("table-filter-modal-backdrop", card))
}
