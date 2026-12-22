use std::sync::Arc;

use crawl_app_api::{
    ChartExportKind, ColumnFilter, ColumnFilterOp, CrawlHub, DEPTH_LABELS, InkwakePalette,
    IssueSeverity, OpenHint, PageRow, PaneSlot, Rgba8, RootCause, SamplePageSummary, StatusFilter,
    TableViewSpec, TemplateColumn, TemplateContract, WorkspaceRoute, apply_table_view,
    human_issue_label, sheet_click_depth, sheet_content_depth, sheet_corridor_links,
    sheet_depth_bucket_pages, sheet_latency_histogram, sheet_link_corridors, sheet_outliers_pages,
    sheet_root_causes, sheet_templates, short_url_path, template_health_score,
};
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, col, el, row, spacer, text};

use crate::theme::{
    SCROLLBAR_GUTTER, TY_BODY, TY_CARD_TITLE, TY_EYEBROW, TY_LABEL, TY_MONO, TY_MONO_SM,
    TY_PAGE_TITLE, ViewportLayout, action_button, calm_heading, card_col, contract_meter,
    link_status_badge, pane_scroll_key, pill, rgba, status_badge, template_palette_rgba8,
    drill_chip, icon_arrow_right, icon_close, icon_drawer_chevron, list_rule, vscroll_keyed,
    with_alpha,
};
use crate::mascot::{self, GeniusSlotId, GeniusState};
use crate::{OutliersHubMode, State, TemplateSortCol, export_ui, panels, table_ui};

const HUB_TICKET_EXPAND_KEY: usize = 900_001;
const LATENCY_LABELS: [&str; 5] = ["<100ms", "100-200ms", "200-400ms", "400-800ms", "800ms+"];

const TY_KPI_VAL: TextStyle = TextStyle::new(20.0, 800.0)
    .tracking(-0.3)
    .features("'tnum' 1");

/// Slim horizontal section switcher displayed across crawl views (Overview, Hubs, Cutaway, Ledger)
/// so the operator can jump between top-level crawl sections in a single click.
pub fn crawl_section_switcher(
    s: &State,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
) -> El {
    let active_route = s.workspace.pane_route(pane);
    let is_summary = matches!(active_route, Some(WorkspaceRoute::Overview) | None);
    let is_arch = matches!(
        active_route,
        Some(WorkspaceRoute::Hub {
            hub: CrawlHub::Architecture,
            ..
        })
    );
    let is_templates = matches!(
        active_route,
        Some(
            WorkspaceRoute::Hub {
                hub: CrawlHub::Templates,
                ..
            } | WorkspaceRoute::Template { .. }
        )
    );
    let is_issues = matches!(
        active_route,
        Some(WorkspaceRoute::Hub {
            hub: CrawlHub::Issues,
            ..
        })
    );
    let is_outliers = matches!(
        active_route,
        Some(WorkspaceRoute::Hub {
            hub: CrawlHub::Outliers,
            ..
        })
    );
    let is_signals = matches!(
        active_route,
        Some(WorkspaceRoute::Hub {
            hub: CrawlHub::Signals,
            ..
        })
    );
    let is_ledger = s.ledger_open || matches!(active_route, Some(WorkspaceRoute::Ledger { .. }));

    let tpl_count = s.sounding.templates.len();
    let cause_count = s.sounding.root_causes.len();
    let total_urls = s.sounding.verdict.total_pages;
    let has_critical = s
        .sounding
        .root_causes
        .iter()
        .any(|c| c.severity == IssueSeverity::Critical);
    let has_warning = s
        .sounding
        .root_causes
        .iter()
        .any(|c| c.severity == IssueSeverity::Warning);

    let compact = vp.width < 880.0;
    // Tier 3 reads as underlined text tabs, so it never competes with the boxed workspace tabs above.
    let nav_tab = |key: &'static str,
                   name: String,
                   count: Option<usize>,
                   active: bool,
                   accent: Rgba8,
                   warm: Option<Rgba8>| {
        let label = match count {
            Some(n) => format!("{name} ({n})"),
            None => name.clone(),
        };
        let mut tab = row()
            .key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(31.0)
            .px(if compact { 6.0 } else { 10.0 })
            .gap(if compact { 4.0 } else { 6.0 })
            .center_y()
            .border_sides(
                [0.0, 0.0, 2.5, 0.0],
                if active { rgba(accent) } else { Color::TRANSPARENT },
            )
            .hover_fill(with_alpha(p.sea, if s.dark { 0.14 } else { 0.08 }))
            .child(
                text(name)
                    .font(TY_LABEL)
                    .color(if active { rgba(p.ink) } else { rgba(p.ink2) })
                    .truncate(),
            );
        if let Some(n) = count {
            tab = tab.child(
                el().px(if compact { 4.0 } else { 5.5 })
                    .h(16.0)
                    .center()
                    .radius(999.0)
                    .fill(match warm {
                        Some(soft) => rgba(soft),
                        None => with_alpha(p.line, if s.dark { 0.16 } else { 0.08 }),
                    })
                    .child(text(n.to_string()).font(TY_MONO_SM).color(if warm.is_some() {
                        rgba(accent)
                    } else {
                        rgba(p.muted)
                    })),
            );
        }
        tab
    };

    let (issues_accent, issues_soft) = if has_critical {
        (p.coral, p.coral_soft)
    } else if has_warning {
        (p.warn, p.warn_soft)
    } else {
        (p.sea, p.sea_soft)
    };

    let summary_label = if vp.width >= 640.0 {
        "Site Summary".to_owned()
    } else {
        "Summary".to_owned()
    };
    let arch_label = if vp.width >= 640.0 {
        "Architecture".to_owned()
    } else {
        "Arch".to_owned()
    };
    let signals_label = if vp.width >= 820.0 {
        "Signals & Links".to_owned()
    } else {
        "Signals".to_owned()
    };

    let nav_strip = row()
        .key("crawl-section-nav-strip")
        .gap(if compact { 1.0 } else { 4.0 })
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(
            nav_tab("nav-sec-summary", summary_label, None, is_summary, p.sea, None)
            .on_press(move |s: &mut State| {
                s.navigate_crumb_in_pane(pane, WorkspaceRoute::Overview);
            }),
        )
        .child(
            nav_tab("nav-sec-arch", arch_label, None, is_arch, p.sea, None)
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Architecture, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_tab(
                "nav-sec-templates",
                "Templates".to_owned(),
                Some(tpl_count),
                is_templates,
                p.sea,
                None,
            )
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Templates, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_tab(
                "nav-sec-issues",
                "Issues".to_owned(),
                Some(cause_count),
                is_issues,
                issues_accent,
                (has_critical || has_warning).then_some(issues_soft),
            )
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Issues, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_tab("nav-sec-outliers", "Outliers".to_owned(), None, is_outliers, p.sea, None)
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Outliers, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_tab("nav-sec-signals", signals_label, None, is_signals, p.sea, None)
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Signals, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_tab(
                "nav-sec-ledger",
                "All URLs".to_owned(),
                Some(total_urls),
                is_ledger,
                p.gold,
                None,
            )
            .on_press(|s: &mut State| {
                s.open_scoped_ledger(None, None);
            }),
        );

    let bar_bg = with_alpha(p.panel, if s.dark { 0.42 } else { 0.80 });
    let bar_border = with_alpha(p.line, if s.dark { 0.24 } else { 0.14 });

    row()
        .key("crawl-section-switcher")
        .w_full()
        .h(32.0)
        .px(if compact { 8.0 } else { 14.0 })
        .gap(8.0)
        .center_y()
        .justify_between()
        .fill(bar_bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], bar_border)
        .child(nav_strip)
}

/// Level-1 Drill-Down Hub router rendering all 5 interactive crawl hubs.
pub fn render_hub_pane(
    s: &State,
    hub: CrawlHub,
    focus: Option<&str>,
    route: &WorkspaceRoute,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
) -> El {
    let all_urls_label = if vp.is_compact() {
        "All URLs".to_owned()
    } else {
        format!("All URLs ({})", s.sounding.verdict.total_pages)
    };
    let right_actions = row().gap(6.0).center_y().child(
        action_button("hub-all-urls-btn", &all_urls_label, false, p)
            .h(24.0)
            .px(9.0)
            .on_press(|s: &mut State| s.open_scoped_ledger(None, None)),
    );

    let body = match hub {
        CrawlHub::Architecture => render_architecture_hub(s, p, vp, pane),
        CrawlHub::Templates => render_templates_hub(s, p, vp, pane),
        CrawlHub::Issues => render_issues_hub(s, focus, p, vp, pane),
        CrawlHub::Outliers => render_outliers_hub(s, p, vp, pane),
        CrawlHub::Signals => render_signals_hub(s, p, vp, pane),
    };

    col()
        .key(format!("hub-pane-{hub:?}").to_ascii_lowercase())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(panels::structural_path_bar(
            s,
            route,
            None,
            pane,
            p,
            vp,
            right_actions,
        ))
        .child(body)
}

// =============================================================================
// Hub A: Architecture & Click Depth Hub
// =============================================================================

fn render_architecture_hub(s: &State, p: InkwakePalette, vp: ViewportLayout, pane: PaneSlot) -> El {
    let report = &s.sounding;
    let total_pages = report.verdict.total_pages;
    let denom = total_pages.max(1) as f32;

    let weighted_depth_sum: f32 = report
        .templates
        .iter()
        .map(|t| t.avg_depth * t.total_pages as f32)
        .sum();
    let tpl_pages_sum: usize = report.templates.iter().map(|t| t.total_pages).sum();
    let avg_depth = if tpl_pages_sum > 0 {
        weighted_depth_sum / tpl_pages_sum as f32
    } else {
        0.0
    };

    let d4_from_cells: usize = report.templates.iter().map(|t| t.depth_cells[4].total).sum();
    let deep_d4_plus = report.verdict.deep_d4_plus.max(d4_from_cells);
    let deep_pct = (deep_d4_plus as f32 / denom) * 100.0;

    let shelf_total: usize = report.templates.iter().map(|t| t.depth_cells[5].total).sum();
    let unlinked_total = report.unlinked_total;

    let reachable_0_3: usize = report
        .templates
        .iter()
        .map(|t| {
            t.depth_cells[0].total
                + t.depth_cells[1].total
                + t.depth_cells[2].total
                + t.depth_cells[3].total
        })
        .sum();
    let reach_pct = (reachable_0_3 as f32 / denom) * 100.0;

    let kpi_avg = strip_cell(
        "arch-kpi-avg-depth",
        "AVG CLICK DEPTH",
        format!("D{avg_depth:.1}"),
        format!("{} templates", report.templates.len()),
        (avg_depth >= 3.5).then_some(p.warn),
        p,
    );
    let kpi_deep = strip_cell(
        "arch-kpi-deep",
        "DEEP PAGES (D4+)",
        format!("{deep_d4_plus}"),
        format!("{deep_pct:.0}% of crawl"),
        (deep_d4_plus > 0).then_some(p.warn),
        p,
    )
    .role("button")
    .label("Filter to D4+ deep pages")
    .focusable(true)
    .cursor(Cursor::Pointer)
    .hover_fill(rgba(p.sunk))
    .on_press(|s: &mut State| {
        let next = if s.hub_arch_depth == Some(4) { None } else { Some(4) };
        s.set_hub_arch_filter(next, s.hub_arch_template.clone());
    });

    let off_graph = shelf_total.max(unlinked_total);
    let kpi_shelf = strip_cell(
        "arch-kpi-shelf",
        "SHELF / UNLINKED",
        format!("{off_graph}"),
        format!("{unlinked_total} unlinked"),
        (off_graph > 0).then_some(p.coral),
        p,
    )
    .role("button")
    .label("Filter to SHELF and unlinked pages")
    .focusable(true)
    .cursor(Cursor::Pointer)
    .hover_fill(rgba(p.sunk))
    .on_press(|s: &mut State| {
        let next = if s.hub_arch_depth == Some(5) { None } else { Some(5) };
        s.set_hub_arch_filter(next, s.hub_arch_template.clone());
    });

    let kpi_reach = strip_cell(
        "arch-kpi-reachable",
        "WITHIN 3 CLICKS",
        format!("{reachable_0_3}"),
        format!("{reach_pct:.0}% of crawl"),
        (reach_pct < 80.0 && total_pages > 0).then_some(p.warn),
        p,
    );

    let kpi_strip = hub_strip(
        "arch-kpi-strip",
        [kpi_avg, kpi_deep, kpi_shelf, kpi_reach],
        vp,
        s.dark,
        p,
    );

    // Laptop-height windows put the matrix beside its URL list, so a cell press shows its result
    // without scrolling. Taller windows stack both at full width.
    let side_by_side = vp.width >= 1150.0 && vp.height >= 560.0 && vp.height < 860.0;

    // Interactive Template x Click Depth Matrix Card
    let max_cell_count = report
        .templates
        .iter()
        .flat_map(|t| t.depth_cells.iter().map(|c| c.total))
        .max()
        .unwrap_or(1)
        .max(1) as f32;

    let matrix_sheet = Arc::new(sheet_click_depth(report));
    let matrix_spec = s.table_view_spec("hub-arch-matrix");
    let matrix_filtered = apply_table_view(&matrix_sheet, matrix_spec);
    let tpl_indices: Vec<usize> = matrix_filtered
        .matching_row_indices
        .iter()
        .copied()
        .filter(|&i| i < report.templates.len())
        .collect();

    let compact_cols = vp.width < 900.0 || side_by_side;
    let cell_w = if side_by_side {
        48.0
    } else if compact_cols {
        54.0
    } else {
        68.0
    };
    let shelf_w = if compact_cols { 64.0 } else { 76.0 };
    let total_w = if compact_cols { 72.0 } else { 80.0 };
    let avg_w = if compact_cols { 54.0 } else { 64.0 };
    let col_gap = if side_by_side { 5.0 } else { 8.0 };
    let row_h = if side_by_side {
        let strip_h = if matrix_spec.has_user_controls() { 36.0 } else { 0.0 };
        ((vp.height - 446.0 - strip_h) / tpl_indices.len().max(1) as f32 - 1.0).clamp(28.0, 42.0)
    } else {
        29.0
    };
    let show_avg_col = vp.width >= 760.0;

    let mut matrix_header = table_header_row("arch-matrix-header", p).gap(col_gap).child(
        table_ui::col_header_cell(
            "arch-m",
            "hub-arch-matrix",
            "Click Depth Matrix",
            matrix_sheet.clone(),
            0,
            "TEMPLATE",
            false,
            s,
            p,
        )
        .grow(1.6)
        .shrink()
        .min_w(96.0),
    );

    for (d, lbl) in DEPTH_LABELS.iter().enumerate() {
        let w = if d == 5 { shelf_w } else { cell_w };
        matrix_header = matrix_header.child(
            table_ui::col_header_cell(
                "arch-m",
                "hub-arch-matrix",
                "Click Depth Matrix",
                matrix_sheet.clone(),
                d + 1,
                lbl,
                true,
                s,
                p,
            )
            .w(w),
        );
    }

    matrix_header = matrix_header.child(
        table_ui::col_header_cell(
            "arch-m",
            "hub-arch-matrix",
            "Click Depth Matrix",
            matrix_sheet.clone(),
            7,
            "TOTAL",
            true,
            s,
            p,
        )
        .w(total_w)
        .pl(6.0),
    );
    if show_avg_col {
        matrix_header = matrix_header.child(
            table_ui::col_header_cell(
                "arch-m",
                "hub-arch-matrix",
                "Click Depth Matrix",
                matrix_sheet.clone(),
                8,
                "AVG",
                true,
                s,
                p,
            )
            .w(avg_w),
        );
    }

    let mut matrix_rows = col().w_full();
    if report.templates.is_empty() {
        matrix_rows = matrix_rows.child(empty_state_card(
            "arch-matrix-empty",
            "No templates mapped yet.",
            "Run a crawl to populate the Template x Click Depth matrix.",
            false,
            p,
        ));
    } else if tpl_indices.is_empty() {
        matrix_rows = matrix_rows.child(empty_state_card(
            "arch-matrix-filtered-empty",
            "No templates match the active column filters.",
            "Clear or adjust filters above to restore template rows in the Click Depth Matrix.",
            false,
            p,
        ));
    } else {
        for (disp_idx, &tidx) in tpl_indices.iter().enumerate() {
            let Some(tpl) = report.templates.get(tidx) else {
                continue;
            };
            if disp_idx > 0 {
                matrix_rows = matrix_rows.child(list_rule(p));
            }
            let dot_rgb = template_palette_rgba8(tidx, tpl.is_param_trap, s.dark, p);
            let tpl_selected = s.hub_arch_template.as_deref() == Some(tpl.id.as_str());
            let tid_cutaway = tpl.id.clone();
            let tid_total = tpl.id.clone();

            let mut row_el = row()
                .key(format!("arch-matrix-row-{tidx}"))
                .w_full()
                .h(row_h)
                .px(10.0)
                .gap(col_gap)
                .center_y()
                .radius(6.0)
                .fill(if tpl_selected {
                    with_alpha(p.sea, if s.dark { 0.12 } else { 0.06 })
                } else {
                    Color::TRANSPARENT
                })
                .child(
                    row()
                        .key(format!("arch-tpl-open-{tidx}"))
                        .role("button")
                        .label(format!("Open template cutaway for {}", tpl.label))
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .grow(1.6)
                        .shrink()
                        .min_w(96.0)
                        .h(24.0)
                        .gap(7.0)
                        .center_y()
                        .radius(5.0)
                        .hover_fill(rgba(p.sunk))
                        .on_press(move |s: &mut State| {
                            s.open_template_in_pane(pane, tid_cutaway.clone(), OpenHint::Auto);
                        })
                        .child(el().size(8.0, 8.0).radius(4.0).fill(rgba(dot_rgb)))
                        .child(
                            text(tpl.label.clone())
                                .font(TY_MONO)
                                .color(rgba(p.ink))
                                .grow(1.0)
                                .shrink()
                                .truncate(),
                        ),
                );

            for (d, depth_lbl) in DEPTH_LABELS.iter().enumerate() {
                let count = tpl.depth_cells[d].total;
                let exact_active = s.hub_arch_depth == Some(d) && tpl_selected;
                let col_active = s.hub_arch_depth == Some(d) && s.hub_arch_template.is_none();
                let intensity = (count as f32 / max_cell_count).sqrt().clamp(0.0, 1.0);
                let w = if d == 5 { shelf_w } else { cell_w };

                let (bg, border_c, fg) = if exact_active {
                    (rgba(p.sea_soft), rgba(p.sea), rgba(p.ink))
                } else if col_active && count > 0 {
                    (
                        with_alpha(p.sea, if s.dark { 0.24 } else { 0.16 }),
                        with_alpha(p.sea, 0.55),
                        rgba(p.ink),
                    )
                } else if d == 5 && count > 0 {
                    (
                        with_alpha(p.coral, (0.12 + intensity * 0.24).min(0.36)),
                        with_alpha(p.coral, 0.45),
                        rgba(p.coral),
                    )
                } else if d == 4 && count > 0 {
                    (
                        with_alpha(p.warn, (0.10 + intensity * 0.20).min(0.30)),
                        with_alpha(p.warn, 0.35),
                        rgba(p.warn),
                    )
                } else if count > 0 {
                    (
                        with_alpha(p.sea, (0.06 + intensity * 0.20).min(0.28)),
                        Color::TRANSPARENT,
                        rgba(p.ink),
                    )
                } else {
                    (Color::TRANSPARENT, Color::TRANSPARENT, with_alpha(p.muted, 0.55))
                };

                let tid_cell = tpl.id.clone();
                let cell_txt = if count > 0 {
                    count.to_string()
                } else {
                    "-".to_owned()
                };

                row_el = row_el.child(
                    el().key(format!("arch-cell-{tidx}-{d}"))
                        .role("button")
                        .label(format!("Filter {} at {depth_lbl}", tpl.label))
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .w(w)
                        .h(24.0)
                        .center()
                        .radius(5.0)
                        .fill(bg)
                        .border(if exact_active { 1.5 } else { 1.0 }, border_c)
                        .hover_fill(rgba(p.sea_soft))
                        .on_press(move |s: &mut State| {
                            let same = s.hub_arch_depth == Some(d)
                                && s.hub_arch_template.as_deref() == Some(tid_cell.as_str());
                            if same {
                                s.set_hub_arch_filter(None, None);
                            } else {
                                s.set_hub_arch_filter(Some(d), Some(tid_cell.clone()));
                            }
                        })
                        .child(text(cell_txt).font(TY_MONO_SM).color(fg)),
                );
            }

            row_el = row_el.child(
                row().key(format!("arch-tpl-total-{tidx}"))
                    .role("button")
                    .label(format!("Filter all depths for {}", tpl.label))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w(total_w)
                    .h(24.0)
                    .pl(6.0)
                    .center_y()
                    .radius(5.0)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        let same = s.hub_arch_depth.is_none()
                            && s.hub_arch_template.as_deref() == Some(tid_total.as_str());
                        if same {
                            s.set_hub_arch_filter(None, None);
                        } else {
                            s.set_hub_arch_filter(None, Some(tid_total.clone()));
                        }
                    })
                    .child(text(tpl.total_pages.to_string()).font(TY_MONO_SM).color(rgba(p.ink))),
            );

            if show_avg_col {
                let avg_c = if tpl.avg_depth >= 3.5 {
                    rgba(p.warn)
                } else {
                    rgba(p.ink2)
                };
                row_el = row_el.child(
                    el().w(avg_w)
                        .child(text(format!("D{:.1}", tpl.avg_depth)).font(TY_MONO_SM).color(avg_c)),
                );
            }

            matrix_rows = matrix_rows.child(row_el);
        }
    }

    let matrix_scroll_h = if report.templates.is_empty() || tpl_indices.is_empty() {
        76.0
    } else {
        (tpl_indices.len() as f32 * (row_h + 1.0)).clamp(58.0, if vp.height >= 860.0 { 300.0 } else { 186.0 })
    };
    let mut matrix_card = card_col("hub-arch-matrix-card", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(calm_heading("Click Depth Matrix", p))
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(if vp.width >= 1160.0 && !side_by_side {
                            text("Select a cell to list its pages")
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted))
                        } else {
                            el().size(1.0, 1.0)
                        })
                        .child(table_ui::table_controls(
                            "exp-arch-depth",
                            "hub-arch-matrix",
                            "Click Depth Matrix",
                            matrix_sheet.clone(),
                            ChartExportKind::ClickDepth,
                            Vec::new(),
                            side_by_side,
                            s,
                            p,
                        )),
                ),
        );
    if let Some(strip) = table_ui::active_filters_strip(
        "arch-m",
        "hub-arch-matrix",
        "Click Depth Matrix",
        matrix_sheet,
        report.templates.len(),
        tpl_indices.len(),
        s,
        p,
    ) {
        matrix_card = matrix_card.child(strip);
    }
    let matrix_view = if side_by_side {
        matrix_rows.w_full().grow(1.0).shrink().min_h(0.0)
    } else {
        matrix_rows.w_full().h(matrix_scroll_h)
    };
    matrix_card = matrix_card.child(matrix_header).child(vscroll_keyed(
        matrix_view,
        pane_scroll_key("hub-arch-matrix-scroll", pane),
        p,
    ));

    if !report.templates.is_empty() {
        let mut site_depth_totals = [0usize; 6];
        for tpl in &report.templates {
            for (d, cell) in tpl.depth_cells.iter().enumerate() {
                site_depth_totals[d] += cell.total;
            }
        }
        let mut total_row = row()
            .key("arch-matrix-site-total")
            .w_full()
            .h(28.0)
            .pl(10.0)
            .pr(10.0 + SCROLLBAR_GUTTER)
            .gap(col_gap)
            .center_y()
            .radius(6.0)
            .fill(rgba(p.sunk))
            .child(
                el().grow(1.6)
                    .shrink()
                    .min_w(96.0)
                    .child(
                        text("Site Total")
                            .font(TY_LABEL)
                            .color(rgba(p.ink))
                            .truncate(),
                    ),
            );
        for (d, lbl) in DEPTH_LABELS.iter().enumerate() {
            let cnt = site_depth_totals[d];
            let w = if d == 5 { shelf_w } else { cell_w };
            let is_col_sel = s.hub_arch_depth == Some(d) && s.hub_arch_template.is_none();
            let fg = if is_col_sel {
                rgba(p.sea)
            } else if d == 5 && cnt > 0 {
                rgba(p.coral)
            } else if cnt > 0 {
                rgba(p.ink)
            } else {
                with_alpha(p.muted, 0.6)
            };
            total_row = total_row.child(
                el().key(format!("arch-total-d{d}"))
                    .role("button")
                    .label(format!("Filter Site Total at {lbl}"))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w(w)
                    .h(22.0)
                    .center()
                    .radius(4.0)
                    .fill(if is_col_sel {
                        rgba(p.sea_soft)
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(rgba(p.panel))
                    .on_press(move |s: &mut State| {
                        let next = if s.hub_arch_depth == Some(d) && s.hub_arch_template.is_none() {
                            None
                        } else {
                            Some(d)
                        };
                        s.set_hub_arch_filter(next, None);
                    })
                    .child(text(cnt.to_string()).font(TY_MONO_SM).color(fg)),
            );
        }
        total_row = total_row.child(
            el().w(total_w)
                .pl(6.0)
                .child(text(tpl_pages_sum.to_string()).font(TY_MONO_SM).color(rgba(p.ink))),
        );
        if show_avg_col {
            total_row = total_row.child(
                el().w(avg_w).child(
                    text(format!("D{avg_depth:.1}"))
                        .font(TY_MONO_SM)
                        .color(if avg_depth >= 3.5 {
                            rgba(p.warn)
                        } else {
                            rgba(p.ink2)
                        }),
                ),
            );
        }
        matrix_card = matrix_card.child(total_row);

        // Depth profile under the totals: the same columns, drawn as shares of the crawl.
        if side_by_side {
            let peak = site_depth_totals.iter().copied().max().unwrap_or(1).max(1) as f32;
            let mut profile = row()
                .key("arch-depth-profile")
                .w_full()
                .h(44.0)
                .pl(10.0)
                .pr(10.0 + SCROLLBAR_GUTTER)
                .gap(col_gap)
                .child(
                    col().grow(1.6).shrink().min_w(96.0).h_full().justify_end().child(
                        text("Share of crawl")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .truncate(),
                    ),
                );
            for (d, &cnt) in site_depth_totals.iter().enumerate() {
                let tone = match d {
                    5 => p.coral,
                    4 => p.warn,
                    _ => p.sea,
                };
                profile = profile.child(
                    col()
                        .w(if d == 5 { shelf_w } else { cell_w })
                        .h_full()
                        .gap(3.0)
                        .justify_end()
                        .child(
                            row().w_full().justify_center().child(
                                el().w(24.0)
                                    .h((cnt as f32 / peak * 26.0).max(2.0))
                                    .radius(2.0)
                                    .fill(if cnt == 0 {
                                        with_alpha(p.line_soft, 0.45)
                                    } else {
                                        rgba(tone)
                                    }),
                            ),
                        )
                        .child(
                            row().w_full().justify_center().child(
                                text(format!("{:.0}%", cnt as f32 / denom * 100.0))
                                    .font(TY_MONO_SM)
                                    .color(rgba(p.muted)),
                            ),
                        ),
                );
            }
            profile = profile.child(el().w(total_w));
            if show_avg_col {
                profile = profile.child(el().w(avg_w));
            }
            matrix_card = matrix_card.child(profile);
        }
    }

    // Filtered Depth URLs Explorer Card
    let arch_urls_sheet = Arc::new(sheet_depth_bucket_pages(
        s.hub_arch_depth,
        s.hub_arch_template.as_deref(),
        &s.hub_arch_pages,
    ));
    let arch_urls_spec = s.table_view_spec("hub-arch-urls");
    let arch_urls_filtered = apply_table_view(&arch_urls_sheet, arch_urls_spec);

    let mut arch_url_context_filters = Vec::new();
    if let Some(d) = s.hub_arch_depth {
        let lbl = DEPTH_LABELS.get(d).copied().unwrap_or("Depth");
        arch_url_context_filters.push(("Depth Bucket".to_owned(), lbl.to_owned()));
    }
    if let Some(tpl) = &s.hub_arch_template {
        arch_url_context_filters.push(("Template".to_owned(), tpl.clone()));
    }

    let url_count_label = if arch_urls_spec.has_user_controls() {
        format!(
            "{} of {} URLs",
            arch_urls_filtered.matching_rows, arch_urls_filtered.total_rows
        )
    } else {
        format!("{} URLs", s.hub_arch_pages.len())
    };
    let filter_heading = match (s.hub_arch_depth, s.hub_arch_template.as_deref()) {
        (None, None) => format!("All Depths ({url_count_label})"),
        (Some(d), None) => format!(
            "{} · All Templates ({url_count_label})",
            DEPTH_LABELS.get(d).copied().unwrap_or("Depth"),
        ),
        (None, Some(tpl)) => format!("All Depths · {tpl} ({url_count_label})"),
        (Some(d), Some(tpl)) => format!(
            "{} · {tpl} ({url_count_label})",
            DEPTH_LABELS.get(d).copied().unwrap_or("Depth"),
        ),
    };
    let has_filter = s.hub_arch_depth.is_some() || s.hub_arch_template.is_some();

    let mut quick_pills = row().gap(5.0).center_y().w_full();
    quick_pills = quick_pills.child(
        pill(
            "arch-filter-all",
            "All",
            s.hub_arch_depth.is_none(),
            p.sea,
            p.sea_soft,
            p,
        )
        .h(23.0)
        .px(8.5)
        .on_press(|s: &mut State| {
            s.set_hub_arch_filter(None, s.hub_arch_template.clone());
        }),
    );
    for (d, lbl) in DEPTH_LABELS.iter().enumerate() {
        let is_shelf = d == 5;
        let (acc, soft) = if is_shelf {
            (p.coral, p.coral_soft)
        } else if d == 4 {
            (p.warn, p.warn_soft)
        } else {
            (p.sea, p.sea_soft)
        };
        quick_pills = quick_pills.child(
            pill(
                format!("arch-filter-d{d}"),
                lbl,
                s.hub_arch_depth == Some(d),
                acc,
                soft,
                p,
            )
            .h(23.0)
            .px(8.5)
            .on_press(move |s: &mut State| {
                s.set_hub_arch_filter(Some(d), s.hub_arch_template.clone());
            }),
        );
    }
    if let Some(tpl) = &s.hub_arch_template {
        quick_pills = quick_pills.child(
            row()
                .key("arch-active-tpl-chip")
                .role("button")
                .label("Clear template filter")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(23.0)
                .px(8.5)
                .gap(5.0)
                .center_y()
                .radius(999.0)
                .fill(rgba(p.gold_soft))
                .border(1.0, rgba(p.gold))
                .on_press(|s: &mut State| {
                    s.set_hub_arch_filter(s.hub_arch_depth, None);
                })
                .child(
                    text(tpl.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink))
                        .max_w(150.0)
                        .truncate(),
                )
                .child(icon_close(9.0, rgba(p.ink2))),
        );
    }

    // Beside the matrix the list is narrow: template and words move to a second line in each row.
    let show_tpl_col = vp.width >= 820.0 && !side_by_side;
    let show_words_col = vp.width >= 720.0 && !side_by_side;
    let url_cols = if side_by_side {
        ArchUrlCols { status: 66.0, depth: 60.0, ttfb: 56.0, issues: 62.0 }
    } else {
        ArchUrlCols { status: 76.0, depth: 72.0, ttfb: 70.0, issues: 74.0 }
    };

    let mut urls_hdr = table_header_row("arch-urls-header", p)
        .child(
            table_ui::col_header_cell(
                "arch-u",
                "hub-arch-urls",
                "Architecture URLs",
                arch_urls_sheet.clone(),
                0,
                "STATUS",
                false,
                s,
                p,
            )
            .w(url_cols.status),
        )
        .child(
            table_ui::col_header_cell(
                "arch-u",
                "hub-arch-urls",
                "Architecture URLs",
                arch_urls_sheet.clone(),
                1,
                "URL",
                false,
                s,
                p,
            )
            .grow(1.8)
            .shrink()
            .min_w(110.0),
        );
    if show_tpl_col {
        urls_hdr = urls_hdr.child(
            table_ui::col_header_cell(
                "arch-u",
                "hub-arch-urls",
                "Architecture URLs",
                arch_urls_sheet.clone(),
                2,
                "TEMPLATE",
                false,
                s,
                p,
            )
            .w(130.0),
        );
    }
    urls_hdr = urls_hdr
        .child(
            table_ui::col_header_cell(
                "arch-u",
                "hub-arch-urls",
                "Architecture URLs",
                arch_urls_sheet.clone(),
                3,
                "DEPTH",
                true,
                s,
                p,
            )
            .w(url_cols.depth),
        )
        .child(
            table_ui::col_header_cell(
                "arch-u",
                "hub-arch-urls",
                "Architecture URLs",
                arch_urls_sheet.clone(),
                4,
                "TTFB",
                true,
                s,
                p,
            )
            .w(url_cols.ttfb),
        );
    if show_words_col {
        urls_hdr = urls_hdr.child(
            table_ui::col_header_cell(
                "arch-u",
                "hub-arch-urls",
                "Architecture URLs",
                arch_urls_sheet.clone(),
                5,
                "WORDS",
                true,
                s,
                p,
            )
            .w(72.0),
        );
    }
    urls_hdr = urls_hdr.child(
        table_ui::col_header_cell(
            "arch-u",
            "hub-arch-urls",
            "Architecture URLs",
            arch_urls_sheet.clone(),
            6,
            "ISSUES",
            true,
            s,
            p,
        )
        .w(url_cols.issues),
    );

    let mut url_rows = col().w_full();
    if s.hub_arch_pages.is_empty() {
        url_rows = url_rows.child(empty_state_card_with_mascot(
            "arch-urls-empty",
            "No URLs match this depth filter.",
            "Choose another depth bucket or clear the active filter to inspect all crawled URLs.",
            false,
            mascot::slot_plate_if_enabled(
                s.show_mascot,
                GeniusSlotId::EmptyState,
                GeniusState::Waiting,
                s.dark,
                46.0,
            )
            .map(|(_, plate)| plate.key("mascot-arch-urls-empty")),
            p,
        ));
    } else if arch_urls_filtered.matching_row_indices.is_empty() {
        url_rows = url_rows.child(empty_state_card(
            "arch-urls-filtered-empty",
            "No URLs match the active column filters.",
            "Remove one of the filter chips above or adjust the column filter settings.",
            false,
            p,
        ));
    } else {
        for (disp_idx, &orig_idx) in arch_urls_filtered.matching_row_indices.iter().enumerate() {
            let Some(page) = s.hub_arch_pages.get(orig_idx) else {
                continue;
            };
            if disp_idx > 0 {
                url_rows = url_rows.child(list_rule(p));
            }
            url_rows = url_rows.child(arch_url_row(
                s,
                orig_idx,
                page,
                show_tpl_col,
                show_words_col,
                url_cols,
                pane,
                p,
            ));
        }
    }

    let mut urls_head_left = row()
        .gap(8.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(calm_heading(filter_heading, p));
    if has_filter {
        urls_head_left = urls_head_left.child(
            el().key("arch-clear-filter")
                .role("button")
                .label("Clear filter")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(22.0)
                .px(8.0)
                .center()
                .radius(999.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line, if s.dark { 0.34 } else { 0.22 }))
                .hover_fill(rgba(p.sea_soft))
                .on_press(|s: &mut State| s.set_hub_arch_filter(None, None))
                .child(text("Clear filter").font(TY_MONO_SM).color(rgba(p.ink2))),
        );
    }

    let urls_export = table_ui::table_controls(
        "exp-arch-urls",
        "hub-arch-urls",
        "Architecture URLs",
        arch_urls_sheet.clone(),
        ChartExportKind::DepthBucketPages {
            depth_bucket: s.hub_arch_depth,
            template_id: s.hub_arch_template.clone(),
        },
        arch_url_context_filters,
        side_by_side,
        s,
        p,
    );

    let stacked_outer = !side_by_side && (vp.height < 740.0 || vp.width < 760.0);
    let urls_list_el = if stacked_outer {
        vscroll_keyed(
            url_rows.w_full().h(260.0),
            pane_scroll_key("hub-arch-urls-scroll", pane),
            p,
        )
    } else {
        vscroll_keyed(
            url_rows.w_full().grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-arch-urls-scroll", pane),
            p,
        )
    };

    let mut urls_card = card_col("hub-arch-urls-card", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(urls_head_left)
                .child(urls_export),
        )
        .child(quick_pills);

    if let Some(strip) = table_ui::active_filters_strip(
        "arch-u",
        "hub-arch-urls",
        "Architecture URLs",
        arch_urls_sheet,
        arch_urls_filtered.total_rows,
        arch_urls_filtered.matching_rows,
        s,
        p,
    ) {
        urls_card = urls_card.child(strip);
    }

    urls_card = urls_card.child(urls_hdr).child(urls_list_el);

    if !stacked_outer {
        urls_card = urls_card.grow(1.0).shrink().min_h(0.0);
    }

    if side_by_side {
        return col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(10.0)
            .child(kpi_strip)
            .child(
                row()
                    .key("hub-arch-split")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(10.0)
                    .child(
                        matrix_card
                            .w((vp.width * 0.53).clamp(620.0, 780.0))
                            .h_full()
                            .min_h(0.0),
                    )
                    .child(urls_card.w(0.0).grow(1.0).min_w(0.0).h_full()),
            );
    }

    let content = col()
        .w_full()
        .gap(10.0)
        .child(kpi_strip)
        .child(matrix_card)
        .child(urls_card);

    if stacked_outer {
        vscroll_keyed(
            content.pr(4.0).grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-arch-outer-scroll", pane),
            p,
        )
    } else {
        content.grow(1.0).min_h(0.0)
    }
}

#[derive(Clone, Copy)]
struct ArchUrlCols {
    status: f32,
    depth: f32,
    ttfb: f32,
    issues: f32,
}

#[allow(clippy::too_many_arguments)]
fn arch_url_row(
    s: &State,
    idx: usize,
    page: &SamplePageSummary,
    show_tpl_col: bool,
    show_words_col: bool,
    cols: ArchUrlCols,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let pid = page.page_id;
    let short_path = short_url_path(&page.url);
    let tpl_label = if page.role_tag.is_empty() {
        s.resolve_template_for_url(&page.url)
    } else {
        page.role_tag.clone()
    };
    let is_shelf = s.hub_arch_depth == Some(5) || page.status_code >= 400;
    let depth_lbl = if is_shelf {
        "SHELF".to_owned()
    } else {
        format!("D{}", page.depth)
    };
    let ttfb_color = if page.response_time_ms >= 800 {
        rgba(p.coral)
    } else if page.response_time_ms >= 400 {
        rgba(p.warn)
    } else {
        rgba(p.muted)
    };
    let (iss_txt, iss_color) = if page.issues_count == 0 {
        ("OK".to_owned(), rgba(p.good))
    } else {
        (format!("{} iss", page.issues_count), rgba(p.warn))
    };
    let mut url_cell = col()
        .grow(1.8)
        .shrink()
        .min_w(110.0)
        .gap(1.0)
        .child(text(short_path.clone()).font(TY_MONO).color(rgba(p.ink)).truncate());
    if !show_tpl_col && !show_words_col {
        url_cell = url_cell.child(
            text(format!("{tpl_label} · {}w", page.word_count))
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .truncate(),
        );
    }

    let mut r = row()
        .key(format!("arch-url-row-{idx}"))
        .role("button")
        .label(format!("Inspect page {short_path}"))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .min_h(if show_words_col { 32.0 } else { 40.0 })
        .py(4.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .hover_fill(rgba(p.sunk))
        .on_press(move |s: &mut State| {
            s.open_page_in_pane(pane, pid, OpenHint::Auto);
        })
        .child(el().w(cols.status).child(status_badge(
            page.status_code,
            page.redirect_hops,
            p,
        )))
        .child(url_cell);

    if show_tpl_col {
        r = r.child(
            text(tpl_label)
                .font(TY_MONO_SM)
                .color(rgba(p.ink2))
                .w(130.0)
                .truncate(),
        );
    }

    r = r
        .child(el().w(cols.depth).child(depth_badge(
            &depth_lbl,
            is_shelf,
            page.depth >= 4,
            p,
        )))
        .child(
            text(format!("{}ms", page.response_time_ms))
                .font(TY_MONO_SM)
                .color(ttfb_color)
                .w(cols.ttfb),
        );

    if show_words_col {
        r = r.child(
            text(format!("{}w", page.word_count))
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w(72.0),
        );
    }

    r.child(text(iss_txt).font(TY_MONO_SM).color(iss_color).w(cols.issues))
}

// =============================================================================
// Hub B: Templates Directory Hub
// =============================================================================

fn render_templates_hub(s: &State, p: InkwakePalette, vp: ViewportLayout, pane: PaneSlot) -> El {
    let templates = &s.sounding.templates;
    let tpl_count = templates.len();
    let total_pages = s.sounding.verdict.total_pages;

    let largest = templates.iter().max_by_key(|t| t.total_pages);
    let largest_val = largest.map(|t| t.label.clone()).unwrap_or_else(|| "-".into());
    let largest_sub = largest
        .map(|t| format!("{} URLs · {:.0}% share", t.total_pages, t.share_of_site * 100.0))
        .unwrap_or_else(|| "no templates".into());

    let weighted_schema_num: f32 = templates
        .iter()
        .map(|t| t.contract.schema_ok_pct * t.total_pages.max(1) as f32)
        .sum();
    let weighted_denom: f32 = templates
        .iter()
        .map(|t| t.total_pages.max(1) as f32)
        .sum::<f32>()
        .max(1.0);
    let avg_schema = if templates.is_empty() {
        0.0
    } else {
        weighted_schema_num / weighted_denom
    };

    let crit_tpls = templates.iter().filter(|t| t.critical_pages > 0).count();
    let warn_tpls = templates.iter().filter(|t| t.warning_pages > 0).count();

    let kpi_n = strip_cell(
        "tpl-kpi-count",
        "TEMPLATES",
        format!("{tpl_count}"),
        format!("{total_pages} crawled URLs"),
        None,
        p,
    );
    let kpi_largest = strip_cell(
        "tpl-kpi-largest",
        "LARGEST TEMPLATE",
        largest_val,
        largest_sub,
        None,
        p,
    );
    let kpi_schema = strip_cell(
        "tpl-kpi-schema",
        "SCHEMA COVERAGE",
        format!("{avg_schema:.0}%"),
        "average by page".to_owned(),
        (avg_schema < 75.0 && tpl_count > 0).then_some(p.warn),
        p,
    );
    let kpi_crit = strip_cell(
        "tpl-kpi-crit",
        "WITH CRITICAL ISSUES",
        format!("{crit_tpls}"),
        format!("{warn_tpls} with warnings"),
        (crit_tpls > 0).then_some(p.coral),
        p,
    );
    let kpi_strip = hub_strip(
        "hub-templates-header",
        [kpi_n, kpi_largest, kpi_schema, kpi_crit],
        vp,
        s.dark,
        p,
    );

    let tpl_sheet = Arc::new(sheet_templates(&s.sounding));
    let tpl_spec = s.table_view_spec("hub-templates");
    let tpl_filtered = apply_table_view(&tpl_sheet, tpl_spec);

    let title_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .justify_between()
        .child(calm_heading("Templates Directory", p))
        .child(table_ui::table_controls_bar(
            "exp-hub-templates",
            "hub-templates",
            "Templates Directory",
            tpl_sheet.clone(),
            ChartExportKind::Templates,
            Vec::new(),
            s,
            p,
        ));

    // Filter via apply_table_view; use spec.sort when set, else keep hub_templates_sort order.
    let mut sorted: Vec<(usize, &TemplateColumn)> = tpl_filtered
        .matching_row_indices
        .iter()
        .filter_map(|&idx| templates.get(idx).map(|t| (idx, t)))
        .collect();
    if tpl_spec.sort.is_none() {
        sorted.sort_by(|(_, a), (_, b)| {
            let ord = match s.hub_templates_sort {
                TemplateSortCol::Pages => a.total_pages.cmp(&b.total_pages),
                TemplateSortCol::Depth => a
                    .avg_depth
                    .partial_cmp(&b.avg_depth)
                    .unwrap_or(std::cmp::Ordering::Equal),
                TemplateSortCol::Ttfb => a.avg_response_ms.cmp(&b.avg_response_ms),
                TemplateSortCol::Words => a.avg_word_count.cmp(&b.avg_word_count),
                TemplateSortCol::Schema => a
                    .contract
                    .schema_ok_pct
                    .partial_cmp(&b.contract.schema_ok_pct)
                    .unwrap_or(std::cmp::Ordering::Equal),
                TemplateSortCol::Issues => (a.critical_pages, a.warning_pages)
                    .cmp(&(b.critical_pages, b.warning_pages)),
                TemplateSortCol::Health => template_health_score(a)
                    .partial_cmp(&template_health_score(b))
                    .unwrap_or(std::cmp::Ordering::Equal),
            };
            let ord = if s.hub_templates_desc { ord.reverse() } else { ord };
            ord.then_with(|| a.id.cmp(&b.id))
        });
    }

    let show_words = vp.width >= 880.0;
    let show_schema = vp.width >= 680.0;
    // Narrow panes keep what a triage needs: pages, issues and health.
    let show_depth_ttfb = vp.width >= 480.0;
    let show_micro_bars = vp.width >= 1100.0;
    let show_cutaway_cue = vp.width >= 820.0;
    let pages_w = if vp.width < 760.0 { 76.0 } else { 96.0 };
    let depth_w = 72.0;
    let ttfb_w = 70.0;
    let words_w = 74.0;
    let schema_w = 84.0;
    let issues_w = if vp.width < 760.0 { 78.0 } else { 88.0 };
    let health_w = 82.0;

    let sort_hdr = |key: &'static str,
                    lbl: &'static str,
                    col_id: TemplateSortCol,
                    sheet_col: Option<(usize, &'static str)>,
                    width: f32| {
        let is_sorted = match (&tpl_spec.sort, sheet_col) {
            (Some(st), Some((c_idx, _))) => st.column_index == c_idx,
            (Some(_), None) => false,
            (None, _) => s.hub_templates_sort == col_id,
        };
        let is_desc = match &tpl_spec.sort {
            Some(st) => st.descending,
            None => s.hub_templates_desc,
        };
        let sort_btn = row()
            .key(key)
            .role("button")
            .label(format!("Sort templates by {lbl}"))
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
            .on_press(move |s: &mut State| {
                s.set_hub_templates_sort(col_id);
                if let Some((c_idx, c_name)) = sheet_col {
                    let desc = s.hub_templates_desc;
                    s.set_table_sort("hub-templates", c_idx, c_name, desc);
                } else {
                    s.clear_table_sort("hub-templates");
                }
            })
            .child(table_ui::sort_label(
                lbl,
                is_sorted.then_some(is_desc),
                if is_sorted { rgba(p.sea) } else { rgba(p.muted) },
            ));

        let mut cell = row().w(width).gap(2.0).center_y().min_w(0.0).child(sort_btn);
        if let Some((c_idx, c_name)) = sheet_col {
            let is_filtered = tpl_spec.column_filter(c_idx).is_some();
            let funnel_fg = if is_filtered {
                rgba(p.ink)
            } else {
                with_alpha(p.muted, 0.72)
            };
            let sheet_clone = tpl_sheet.clone();
            cell = cell.child(
                el().key(format!("hub-tpl-filt-c{c_idx}"))
                    .role("button")
                    .label(format!("Filter column {c_name}"))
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
                            "hub-templates".to_owned(),
                            "Templates Directory".to_owned(),
                            sheet_clone.clone(),
                            c_idx,
                        );
                    })
                    .child(table_ui::icon_funnel(10.0, funnel_fg)),
            );
        }
        cell
    };

    let mut tbl_hdr = table_header_row("hub-templates-table-header", p)
        .child(
            table_ui::col_header_cell(
                "hub-tpl",
                "hub-templates",
                "Templates Directory",
                tpl_sheet.clone(),
                0,
                "TEMPLATE",
                false,
                s,
                p,
            )
            .grow(1.5)
            .shrink()
            .min_w(86.0),
        )
        .child(sort_hdr(
            "tpl-sort-pages",
            "PAGES",
            TemplateSortCol::Pages,
            Some((1, "Pages")),
            pages_w,
        ));
    if show_depth_ttfb {
        tbl_hdr = tbl_hdr
            .child(sort_hdr(
                "tpl-sort-depth",
                "DEPTH",
                TemplateSortCol::Depth,
                Some((3, "Avg Depth")),
                depth_w,
            ))
            .child(sort_hdr(
                "tpl-sort-ttfb",
                "TTFB",
                TemplateSortCol::Ttfb,
                Some((4, "Avg TTFB (ms)")),
                ttfb_w,
            ));
    }

    if show_words {
        tbl_hdr = tbl_hdr.child(sort_hdr(
            "tpl-sort-words",
            "WORDS",
            TemplateSortCol::Words,
            Some((5, "Avg Words")),
            words_w,
        ));
    }

    if show_schema {
        tbl_hdr = tbl_hdr.child(sort_hdr(
            "tpl-sort-schema",
            "SCHEMA",
            TemplateSortCol::Schema,
            Some((12, "Schema OK %")),
            schema_w,
        ));
    }
    if show_micro_bars {
        for (col_idx, lbl) in [(13, "IMG ALT"), (9, "TITLE")] {
            tbl_hdr = tbl_hdr.child(
                table_ui::col_header_cell(
                    "hub-tpl",
                    "hub-templates",
                    "Templates Directory",
                    tpl_sheet.clone(),
                    col_idx,
                    lbl,
                    false,
                    s,
                    p,
                )
                .w(schema_w),
            );
        }
    }

    tbl_hdr = tbl_hdr
        .child(sort_hdr(
            "tpl-sort-issues",
            "ISSUES",
            TemplateSortCol::Issues,
            Some((6, "Critical")),
            issues_w,
        ))
        .child(sort_hdr(
            "tpl-sort-health",
            "HEALTH",
            TemplateSortCol::Health,
            Some((14, "Health Score")),
            health_w,
        ));

    if show_cutaway_cue {
        tbl_hdr = tbl_hdr.child(el().w(68.0));
    }

    let mut rows_col = col().w_full();
    if templates.is_empty() {
        rows_col = rows_col.child(empty_state_card(
            "hub-templates-empty",
            "No URL templates discovered.",
            "Crawl a site to automatically cluster URLs into structural templates.",
            false,
            p,
        ));
    } else if sorted.is_empty() {
        rows_col = rows_col.child(empty_state_card(
            "hub-templates-filtered-empty",
            "No templates match the active column filters.",
            "Clear or adjust filters above to inspect all discovered templates.",
            false,
            p,
        ));
    } else {
        // A short directory uses the free height instead of leaving it blank under the last row.
        let row_h = ((vp.height - 350.0) / sorted.len() as f32 - 1.0).clamp(40.0, 52.0);
        for (disp_idx, (orig_idx, tpl)) in sorted.into_iter().enumerate() {
            if disp_idx > 0 {
                rows_col = rows_col.child(list_rule(p));
            }
            let tid = tpl.id.clone();
            let dot_rgb = template_palette_rgba8(orig_idx, tpl.is_param_trap, s.dark, p);
            let health = template_health_score(tpl);
            let (h_fg, h_bg) = health_tone_colors(health, p);

            let mut name_col = col()
                .grow(1.5)
                .shrink()
                .min_w(86.0)
                .gap(1.5)
                .child(
                    row()
                        .w_full()
                        .gap(7.0)
                        .center_y()
                        .child(el().size(8.0, 8.0).radius(4.0).fill(rgba(dot_rgb)))
                        .child(
                            text(tpl.label.clone())
                                .font(TY_MONO)
                                .color(rgba(p.ink))
                                .grow(1.0)
                                .shrink()
                                .truncate(),
                        ),
                );
            if tpl.is_param_trap || tpl.unlinked_pages > 0 {
                let mut sub_parts = Vec::new();
                if tpl.is_param_trap {
                    sub_parts.push("Parameter trap".to_owned());
                }
                if tpl.unlinked_pages > 0 {
                    sub_parts.push(format!("{} unlinked", tpl.unlinked_pages));
                }
                name_col = name_col.child(
                    text(sub_parts.join(" · "))
                        .pl(15.0)
                        .font(TY_MONO_SM)
                        .color(if tpl.is_param_trap {
                            rgba(p.warn)
                        } else {
                            rgba(p.muted)
                        })
                        .truncate(),
                );
            }

            let issues_pill = if tpl.critical_pages > 0 {
                let txt = if tpl.warning_pages > 0 {
                    format!("{}c / {}w", tpl.critical_pages, tpl.warning_pages)
                } else {
                    format!("{} crit", tpl.critical_pages)
                };
                small_tag(txt, p.coral, p.coral_soft)
            } else if tpl.warning_pages > 0 {
                small_tag(format!("{} warn", tpl.warning_pages), p.warn, p.warn_soft)
            } else {
                small_tag("Clean".to_owned(), p.good, p.good_soft)
            };

            let mut r = row()
                .key(format!("hub-tpl-row-{orig_idx}"))
                .role("button")
                .label(format!("Open template cutaway for {}", tpl.label))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .min_h(row_h)
                .px(10.0)
                .py(5.0)
                .gap(8.0)
                .center_y()
                .radius(6.0)
                .hover_fill(rgba(p.sunk))
                .on_press(move |s: &mut State| {
                    s.open_template_in_pane(pane, tid.clone(), OpenHint::Auto);
                })
                .child(name_col)
                .child(
                    text(format!(
                        "{} ({:.0}%)",
                        tpl.total_pages,
                        tpl.share_of_site * 100.0
                    ))
                    .font(TY_MONO_SM)
                    .color(rgba(p.ink))
                    .w(pages_w),
                );

            if show_depth_ttfb {
                r = r
                    .child(
                        text(format!("D{:.1}", tpl.avg_depth))
                            .font(TY_MONO_SM)
                            .color(if tpl.avg_depth >= 3.5 {
                                rgba(p.warn)
                            } else {
                                rgba(p.ink2)
                            })
                            .w(depth_w),
                    )
                    .child(
                        text(format!("{}ms", tpl.avg_response_ms))
                            .font(TY_MONO_SM)
                            .color(if tpl.avg_response_ms >= 800 {
                                rgba(p.coral)
                            } else if tpl.avg_response_ms >= 400 {
                                rgba(p.warn)
                            } else {
                                rgba(p.ink2)
                            })
                            .w(ttfb_w),
                    );
            }

            if show_words {
                r = r.child(
                    text(format!("{}w", tpl.avg_word_count))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .w(words_w),
                );
            }

            if show_schema {
                r = r.child(pct_cell(tpl.contract.schema_ok_pct, schema_w, p));
            }
            if show_micro_bars {
                r = r
                    .child(pct_cell(tpl.contract.alt_text_ok_pct, schema_w, p))
                    .child(pct_cell(tpl.contract.title_ok_pct, schema_w, p));
            }

            r = r
                .child(el().w(issues_w).child(issues_pill))
                .child(el().w(health_w).child(small_tag(
                    format!("{health:.0}%"),
                    h_fg,
                    h_bg,
                )));

            if show_cutaway_cue {
                r = r.child(
                    row()
                        .w(68.0)
                        .gap(4.0)
                        .center_y()
                        .justify_end()
                        .child(text("Cutaway").font(TY_LABEL).color(rgba(p.sea)))
                        .child(icon_arrow_right(10.0, rgba(p.sea))),
                );
            }

            rows_col = rows_col.child(r);
        }
    }

    let mut table_card = card_col("hub-templates-table-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(180.0)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(title_row);

    if let Some(strip) = table_ui::active_filters_strip(
        "hub-tpl",
        "hub-templates",
        "Templates Directory",
        tpl_sheet,
        tpl_filtered.total_rows,
        tpl_filtered.matching_rows,
        s,
        p,
    ) {
        table_card = table_card.child(strip);
    }

    table_card = table_card.child(tbl_hdr).child(vscroll_keyed(
        rows_col.w_full().grow(1.0).shrink().min_h(0.0),
        pane_scroll_key("hub-templates-scroll", pane),
        p,
    ));

    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(kpi_strip)
        .child(table_card)
}

// =============================================================================
// Hub C: Issues & Root Causes Hub
// =============================================================================

fn render_issues_hub(
    s: &State,
    focus: Option<&str>,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
) -> El {
    let all_causes = &s.sounding.root_causes;
    let total_causes = all_causes.len();
    let total_symptoms = s.sounding.verdict.total_symptoms;
    let crit_n = all_causes
        .iter()
        .filter(|c| c.severity == IssueSeverity::Critical)
        .count();
    let warn_n = all_causes
        .iter()
        .filter(|c| c.severity == IssueSeverity::Warning)
        .count();
    let info_n = all_causes
        .iter()
        .filter(|c| c.severity == IssueSeverity::Info)
        .count();

    let sev_pill = |key: &'static str,
                    lbl: &'static str,
                    count: usize,
                    target: Option<IssueSeverity>,
                    accent: Rgba8,
                    soft: Rgba8| {
        count_tab(
            key,
            lbl,
            Some(count),
            s.hub_issues_severity == target,
            accent,
            soft,
            s.dark,
            p,
        )
        .on_press(move |s: &mut State| {
            s.hub_issues_severity = target;
        })
    };

    let causes_sheet = Arc::new(sheet_root_causes(&s.sounding));
    let causes_base_spec = s.table_view_spec("hub-issues-causes");
    let mut causes_merged_spec = causes_base_spec.clone();
    if let Some(sev) = s.hub_issues_severity {
        let sev_str = match sev {
            IssueSeverity::Critical => "Critical",
            IssueSeverity::Warning => "Warning",
            IssueSeverity::Info => "Info",
        }
        .to_owned();
        let already_exact = causes_merged_spec.column_filters.iter().any(|f| {
            f.column_index == 1
                && matches!(
                    &f.op,
                    ColumnFilterOp::OneOf(vals)
                        if vals.len() == 1 && vals[0].eq_ignore_ascii_case(&sev_str)
                )
        });
        if !already_exact {
            causes_merged_spec.column_filters.push(ColumnFilter {
                column_index: 1,
                column_name: "Severity".to_owned(),
                op: ColumnFilterOp::OneOf(vec![sev_str.clone()]),
            });
        }
        causes_merged_spec = causes_merged_spec
            .with_context_filters(vec![("Severity Filter".to_owned(), sev_str)]);
    }

    let causes_filtered = apply_table_view(&causes_sheet, &causes_merged_spec);
    let filtered: Vec<&RootCause> = causes_filtered
        .matching_row_indices
        .iter()
        .filter_map(|&idx| all_causes.get(idx))
        .collect();

    let sev_pills_row = row()
        .gap(6.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(sev_pill(
            "issues-filter-all",
            "All",
            total_causes,
            None,
            p.sea,
            p.sea_soft,
        ))
        .child(sev_pill(
            "issues-filter-critical",
            "Critical",
            crit_n,
            Some(IssueSeverity::Critical),
            p.coral,
            p.coral_soft,
        ))
        .child(sev_pill(
            "issues-filter-warning",
            "Warning",
            warn_n,
            Some(IssueSeverity::Warning),
            p.warn,
            p.warn_soft,
        ))
        .child(sev_pill(
            "issues-filter-info",
            "Info",
            info_n,
            Some(IssueSeverity::Info),
            p.sea,
            p.sea_soft,
        ));

    let causes_controls = row()
        .key("exp-hub-causes-table-controls")
        .gap(5.0)
        .center_y()
        .child(table_ui::table_filter_trigger_btn(
            "exp-hub-causes",
            "hub-issues-causes",
            "Ranked Root Causes".to_owned(),
            causes_sheet.clone(),
            causes_base_spec,
            p,
        ))
        .child(export_ui::chart_export_bar_filtered(
            "exp-hub-causes",
            ChartExportKind::RootCauses,
            causes_merged_spec,
            p,
        ));

    let summary = text(format!(
        "{total_symptoms} page symptoms folded into {total_causes} causes"
    ))
    .font(TY_MONO_SM)
    .color(rgba(p.muted))
    .truncate();

    let toolbar_top = if vp.width >= 680.0 {
        let mut bar = row()
            .w_full()
            .gap(12.0)
            .center_y()
            .justify_between()
            .child(sev_pills_row);
        if vp.width >= 960.0 {
            bar = bar.child(summary);
        }
        bar.child(causes_controls)
    } else {
        col()
            .w_full()
            .gap(6.0)
            .child(sev_pills_row)
            .child(causes_controls)
    };

    let mut filter_bar = card_col("hub-issues-toolbar", s.dark, p)
        .w_full()
        .px(vp.card_pad())
        .py(10.0)
        .gap(8.0)
        .child(toolbar_top);

    if let Some(strip) = table_ui::active_filters_strip(
        "hub-causes",
        "hub-issues-causes",
        "Ranked Root Causes",
        causes_sheet,
        causes_filtered.total_rows,
        causes_filtered.matching_rows,
        s,
        p,
    ) {
        filter_bar = filter_bar.child(strip);
    }

    let selected: Option<&RootCause> = s
        .selected_cause_id
        .as_deref()
        .or(focus)
        .and_then(|id| filtered.iter().copied().find(|c| c.id == id))
        .or_else(|| filtered.first().copied());

    // Left Column: Ranked Root Causes List
    let mut cause_list = col().w_full().gap(5.0);
    if filtered.is_empty() {
        let (empty_title, empty_detail) = if causes_base_spec.has_user_controls() {
            (
                "Zero root causes match the active filters.",
                "Clear column filters or switch severities to review all root causes.",
            )
        } else {
            (
                "Zero root causes match this severity filter.",
                "Switch to All severities or review the Site X-Ray contract on the right.",
            )
        };
        cause_list = cause_list.child(empty_state_card_with_mascot(
            "hub-issues-empty",
            empty_title,
            empty_detail,
            true,
            mascot::slot_plate_if_enabled(
                s.show_mascot,
                GeniusSlotId::EmptyState,
                GeniusState::Clear,
                s.dark,
                46.0,
            )
            .map(|(_, plate)| plate.key("mascot-hub-issues-empty")),
            p,
        ));
    } else {
        for cause in &filtered {
            let is_sel = selected.is_some_and(|sel| sel.id == cause.id);
            let cid = cause.id.clone();
            let (sev_fg, sev_bg, sev_txt) = severity_style(cause.severity, p);

            let (bg, border_c) = if is_sel {
                (rgba(p.sea_soft), rgba(p.sea))
            } else {
                (rgba(p.sunk), with_alpha(p.line_soft, 0.25))
            };

            let mut title_line = row()
                .w_full()
                .gap(7.0)
                .items_baseline()
                .child(
                    text(format!("#{}", cause.rank))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .w(17.0),
                )
                .child(
                    text(cause.title.clone())
                        .font(TY_CARD_TITLE)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                );
            if cause.is_regression {
                title_line = title_line.child(small_tag("NEW".to_owned(), p.coral, p.coral_soft));
            }
            title_line = title_line.child(small_tag(sev_txt.to_owned(), sev_fg, sev_bg));

            let mut meta = format!(
                "{} · {} {} · {:.0}%",
                cause.template_id,
                cause.affected_urls,
                if cause.affected_urls == 1 { "URL" } else { "URLs" },
                cause.affected_pct_of_template
            );
            if cause.gsc_clicks_at_risk > 0 {
                meta.push_str(&format!(" · {} clk at risk", cause.gsc_clicks_at_risk));
            }

            cause_list = cause_list.child(
                col()
                    .key(format!("hub-cause-card-{}", cause.rank))
                    .role("button")
                    .label(format!("{sev_txt}: {}", cause.title))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(10.0)
                    .py(7.0)
                    .gap(2.0)
                    .radius(8.0)
                    .fill(bg)
                    .border(if is_sel { 1.5 } else { 1.0 }, border_c)
                    .hover_fill(if is_sel {
                        rgba(p.sea_soft)
                    } else {
                        rgba(p.panel)
                    })
                    .on_press(move |s: &mut State| s.select_cause(cid.clone()))
                    .child(title_line)
                    .child(
                        text(meta)
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .pl(24.0)
                            .truncate(),
                    ),
            );
        }
    }

    let side_by_side = vp.width >= 960.0 && vp.height >= 540.0;

    let left_scroll = if side_by_side {
        vscroll_keyed(
            cause_list.w_full().grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-issues-list-scroll", pane),
            p,
        )
    } else {
        vscroll_keyed(
            cause_list.w_full().h(240.0),
            pane_scroll_key("hub-issues-list-scroll", pane),
            p,
        )
    };

    let mut left_card = card_col("hub-issues-list-card", s.dark, p)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading("Ranked Root Causes", p))
                .child(
                    text(format!("{} shown", filtered.len()))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        )
        .child(left_scroll);

    // Right Column: Deep Root Cause X-Ray
    let detail_inner = if let Some(cause) = selected {
        issue_cause_xray_detail(s, cause, p, vp, pane)
    } else {
        site_xray_fallback(s, p)
    };

    let right_body = if side_by_side {
        vscroll_keyed(
            detail_inner.w_full().grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-issues-detail-scroll", pane),
            p,
        )
    } else {
        detail_inner.w_full()
    };

    let mut right_card = card_col("hub-issues-detail-card", s.dark, p)
        .padding(vp.card_pad())
        .gap(10.0)
        .child(right_body);

    if side_by_side {
        left_card = left_card.grow(0.95).shrink().min_w(280.0).h_full().min_h(0.0);
        right_card = right_card.grow(1.4).shrink().min_w(0.0).h_full().min_h(0.0);
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(10.0)
            .child(filter_bar)
            .child(
                row()
                    .key("hub-issues-split")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(10.0)
                    .child(left_card)
                    .child(right_card),
            )
    } else {
        let stacked = col()
            .w_full()
            .gap(10.0)
            .child(filter_bar)
            .child(left_card.w_full())
            .child(right_card.w_full());
        vscroll_keyed(
            stacked.grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-issues-outer-scroll", pane),
            p,
        )
    }
}

fn issue_cause_xray_detail(
    s: &State,
    cause: &RootCause,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
) -> El {
    let is_sitewide = cause.template_id == "Sitewide";
    let tpl = if is_sitewide {
        None
    } else {
        s.sounding
            .templates
            .iter()
            .find(|t| t.id == cause.template_id)
    };
    let contract = tpl
        .map(|t| &t.contract)
        .unwrap_or(&s.sounding.site_contract);
    let (sev_fg, sev_bg, sev_txt) = severity_style(cause.severity, p);

    let mut header_badges = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(small_tag(format!("#{}", cause.rank), p.ink2, p.sunk))
        .child(small_tag(sev_txt.to_owned(), sev_fg, sev_bg));
    if cause.is_regression {
        header_badges =
            header_badges.child(small_tag("NEW REGRESSION".to_owned(), p.coral, p.coral_soft));
    }

    let url_word = if cause.affected_urls == 1 { "URL" } else { "URLs" };
    let blast_text = if cause.gsc_clicks_at_risk > 0 {
        format!(
            "{} affected {url_word} ({:.0}% of {}) · {} 28-day GSC clicks at risk",
            cause.affected_urls,
            cause.affected_pct_of_template,
            cause.template_id,
            cause.gsc_clicks_at_risk
        )
    } else {
        format!(
            "{} affected {url_word} ({:.0}% of {})",
            cause.affected_urls, cause.affected_pct_of_template, cause.template_id
        )
    };

    // Action Bar
    let cid_v = cause.id.clone();
    let code_v = cause.issue_code.clone();
    let urls_v = cause.sample_urls.clone();
    let tpl_scope = if is_sitewide {
        None
    } else {
        Some(cause.template_id.clone())
    };
    let code_l = cause.issue_code.clone();
    let tid_cutaway = cause.template_id.clone();
    let ticket_md = cause.fix_ticket_markdown.clone();
    let is_urgent = cause.severity != IssueSeverity::Info;

    let verify_btn = action_button(
        "hub-issue-verify-btn",
        if s.verify_in_progress {
            "Verifying..."
        } else {
            "Verify 5 URLs"
        },
        is_urgent,
        p,
    )
    .h(28.0)
    .on_press(move |s: &mut State| {
        s.verify_cause(cid_v.clone(), code_v.clone(), urls_v.clone());
    });

    let ledger_btn = action_button("hub-issue-ledger-btn", "Open in Ledger", false, p)
        .label("Open all affected URLs in the Ledger")
        .h(28.0)
        .on_press(move |s: &mut State| {
            s.open_scoped_ledger(tpl_scope.clone(), Some(code_l.clone()));
        });

    let ticket_btn = action_button("hub-issue-copy-ticket-btn", "Copy Fix Ticket", false, p)
        .h(28.0)
        .on_press(move |s: &mut State| {
            s.copy_artifact("Fix ticket Markdown copied.", ticket_md.clone());
        });

    let cutaway_btn = (!is_sitewide).then(|| {
        action_button("hub-issue-cutaway-btn", "Template Cutaway", false, p)
            .label("Open Template Cutaway")
            .h(28.0)
            .on_press(move |s: &mut State| {
                s.open_template_in_pane(pane, tid_cutaway.clone(), OpenHint::Auto);
            })
    });

    // One primary action, the rest at natural width beside it. Narrow panes wrap to two rows.
    let mut lead = row().gap(8.0).center_y().child(verify_btn).child(ledger_btn);
    let actions = if vp.width >= 560.0 {
        if let Some(btn) = cutaway_btn {
            lead = lead.child(btn);
        }
        lead.key("hub-issue-actions").w_full().child(ticket_btn)
    } else {
        let mut rest = row().gap(8.0).center_y();
        if let Some(btn) = cutaway_btn {
            rest = rest.child(btn);
        }
        col()
            .key("hub-issue-actions")
            .w_full()
            .gap(8.0)
            .child(lead)
            .child(rest.child(ticket_btn))
    };

    let blast_line = text(blast_text).font(TY_MONO_SM).color(rgba(p.muted));
    let title_line = text(cause.title.clone())
        .font(TY_PAGE_TITLE)
        .color(rgba(p.ink))
        .w_full()
        .wrap();
    let head = if vp.width >= 560.0 {
        col()
            .w_full()
            .gap(5.0)
            .child(header_badges.child(blast_line.grow(1.0).shrink().min_w(0.0).truncate()))
            .child(title_line)
    } else {
        col()
            .w_full()
            .gap(5.0)
            .child(header_badges)
            .child(title_line)
            .child(blast_line.w_full().wrap())
    };

    let mut out = col()
        .key("hub-issue-xray-body")
        .w_full()
        .gap(12.0)
        .child(head)
        .child(actions);

    // Live verify banner if results exist for this cause
    if let Some(vr) = &s.last_verify
        && vr.cause_id == cause.id
    {
        let all_fixed = vr.still_failing == 0 && vr.checked > 0;
        let mut vr_box = col()
            .key("hub-issue-verify-banner")
            .w_full()
            .padding(10.0)
            .gap(5.0)
            .radius(8.0)
            .fill(if all_fixed {
                rgba(p.good_soft)
            } else {
                rgba(p.coral_soft)
            })
            .border(
                1.0,
                if all_fixed {
                    rgba(p.good)
                } else {
                    rgba(p.coral)
                },
            )
            .child(
                text(if all_fixed {
                    format!(
                        "VERIFIED FIXED: {}/{} live samples passed check.",
                        vr.fixed, vr.checked
                    )
                } else {
                    format!(
                        "LIVE CHECK: {}/{} samples still failing ({} fixed).",
                        vr.still_failing, vr.checked, vr.fixed
                    )
                })
                .font(TY_LABEL)
                .color(if all_fixed {
                    rgba(p.good)
                } else {
                    rgba(p.coral)
                })
                .w_full()
                .wrap(),
            );
        for (v_idx, item) in vr.outcomes.iter().take(5).enumerate() {
            vr_box = vr_box.child(
                row()
                    .key(format!("hub-verify-out-{v_idx}"))
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(status_badge(item.status_code, item.redirect_hops, p))
                    .child(
                        text(short_url_path(&item.url))
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink))
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        text(if item.still_has_issue {
                            format!("Failing · {}ms", item.response_time_ms)
                        } else {
                            format!("Passed · {}ms", item.response_time_ms)
                        })
                        .font(TY_MONO_SM)
                        .color(if item.still_has_issue {
                            rgba(p.coral)
                        } else {
                            rgba(p.good)
                        }),
                    ),
            );
        }
        out = out.child(vr_box);
    }

    // Full TemplateContract 8-bar health readout
    let xray_heading = if is_sitewide {
        format!("SITE X-RAY · {} templates", s.sounding.templates.len())
    } else {
        format!("TEMPLATE X-RAY · {}", cause.template_id)
    };
    out = out.child(contract_readout_box(
        "hub-issue-contract-box",
        &xray_heading,
        contract,
        vp.width >= 560.0,
        s.dark,
        p,
    ));

    // Full proof_lines evidence box
    if !cause.proof_lines.is_empty() {
        let mut proof_col = col()
            .key("hub-issue-proof-box")
            .w_full()
            .px(11.0)
            .gap(7.0)
            .child(
                text("PROOF & DIAGNOSTIC EVIDENCE")
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted)),
            );
        for (idx, line) in cause.proof_lines.iter().enumerate() {
            // "Observed: 4 of 4 pages" reads as a labelled fact when the lead-in is short.
            let labelled = line
                .split_once(": ")
                .filter(|(lead, _)| lead.chars().count() <= 14);
            let (lead, body) = match labelled {
                Some((lead, body)) => (lead.to_owned(), sentence_case(body)),
                None => ("Note".to_owned(), line.clone()),
            };
            proof_col = proof_col.child(
                row()
                    .key(format!("hub-proof-line-{idx}"))
                    .w_full()
                    .gap(8.0)
                    .items_baseline()
                    .child(text(lead).font(TY_MONO_SM).color(rgba(p.muted)).w(84.0))
                    .child(
                        text(body)
                            .font(TY_BODY)
                            .color(rgba(p.ink))
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            );
        }
        out = out.child(proof_col);
    }

    // Clickable sample_urls / sample_page_ids list
    if !cause.sample_urls.is_empty() || !cause.sample_page_ids.is_empty() {
        let export_tpl_scope = if is_sitewide {
            None
        } else {
            Some(cause.template_id.clone())
        };
        let export_issue_scope = Some(cause.issue_code.clone());
        let mut cause_url_ctx = Vec::new();
        if let Some(tpl) = &export_tpl_scope {
            cause_url_ctx.push(("Template".to_owned(), tpl.clone()));
        }
        cause_url_ctx.push(("Issue".to_owned(), human_issue_label(&cause.issue_code)));
        let cause_url_view = TableViewSpec::default().with_context_filters(cause_url_ctx);
        let sample_count = cause.sample_urls.len().max(cause.sample_page_ids.len());

        let mut samples_box = col()
            .key("hub-issue-samples-box")
            .w_full()
            .padding(11.0)
            .gap(5.0)
            .radius(9.0)
            .fill(rgba(p.sunk))
            .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .justify_between()
                    .child(
                        text("SAMPLE AFFECTED URLS")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                    )
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(
                                text(format!("{sample_count} samples"))
                                    .font(TY_MONO_SM)
                                    .color(rgba(p.muted)),
                            )
                            .child(export_ui::chart_export_bar_filtered(
                                "exp-hub-cause-urls",
                                ChartExportKind::UrlLedger {
                                    template_scope: export_tpl_scope,
                                    issue_scope: export_issue_scope,
                                    status_filter: StatusFilter::All,
                                    search: None,
                                },
                                cause_url_view,
                                p,
                            )),
                    ),
            );

        let count = cause.sample_urls.len().max(cause.sample_page_ids.len());
        for i in 0..count {
            let pid_opt = cause.sample_page_ids.get(i).copied();
            let url_opt = cause.sample_urls.get(i).cloned();
            let display_url = url_opt
                .as_deref()
                .map(short_url_path)
                .unwrap_or_else(|| format!("Page #{}", pid_opt.unwrap_or(0)));
            let full_url_for_click = url_opt.clone();

            samples_box = samples_box.child(
                row()
                    .key(format!("hub-cause-sample-{i}"))
                    .role("button")
                    .label(format!("Inspect sample page {display_url}"))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .justify_between()
                    .radius(6.0)
                    .fill(rgba(p.panel))
                    .border(1.0, with_alpha(p.line_soft, 0.55))
                    .hover_fill(rgba(p.sea_soft))
                    .on_press(move |s: &mut State| {
                        if let Some(pid) = pid_opt {
                            s.open_page_in_pane(pane, pid, OpenHint::Auto);
                        } else if let Some(u) = full_url_for_click.as_deref() {
                            s.open_page_by_url_in_pane(pane, u, OpenHint::Auto);
                        }
                    })
                    .child(
                        row()
                            .gap(7.0)
                            .center_y()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .child(
                                text(format!("{}.", i + 1))
                                    .font(TY_MONO_SM)
                                    .color(rgba(p.muted)),
                            )
                            .child(
                                text(display_url)
                                    .font(TY_MONO)
                                    .color(rgba(p.ink))
                                    .grow(1.0)
                                    .shrink()
                                    .truncate(),
                            ),
                    )
                    .child(
                        row()
                            .gap(4.0)
                            .center_y()
                            .child(text("Inspect").font(TY_LABEL).color(rgba(p.sea)))
                            .child(icon_arrow_right(10.0, rgba(p.sea))),
                    ),
            );
        }
        out = out.child(samples_box);
    }

    // Inline collapsible Fix Ticket Markdown preview
    if !cause.fix_ticket_markdown.trim().is_empty() {
        let ticket_expanded = s.expanded_callouts.contains(&HUB_TICKET_EXPAND_KEY);
        let ticket_copy = cause.fix_ticket_markdown.clone();

        let mut ticket_box = col()
            .key("hub-issue-ticket-box")
            .w_full()
            .padding(11.0)
            .gap(8.0)
            .radius(9.0)
            .fill(rgba(p.sunk))
            .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
            .child(
                row()
                    .key("hub-issue-ticket-toggle")
                    .role("button")
                    .label("Toggle Fix Ticket Markdown preview")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .py(2.0)
                    .center_y()
                    .justify_between()
                    .on_press(|s: &mut State| s.toggle_callout_expanded(HUB_TICKET_EXPAND_KEY))
                    .child(
                        text("FIX TICKET MARKDOWN PREVIEW")
                            .font(TY_EYEBROW)
                            .color(rgba(p.ink2)),
                    )
                    .child(
                        row()
                            .gap(4.0)
                            .center_y()
                            .child(
                                text(if ticket_expanded { "Hide" } else { "Expand" })
                                    .font(TY_LABEL)
                                    .color(rgba(p.sea)),
                            )
                            .child(icon_drawer_chevron(10.0, !ticket_expanded, rgba(p.sea))),
                    ),
            );

        if ticket_expanded {
            ticket_box = ticket_box
                .child(
                    el().w_full()
                        .padding(10.0)
                        .radius(7.0)
                        .fill(rgba(p.panel))
                        .border(1.0, with_alpha(p.line_soft, 0.65))
                        .child(
                            text(cause.fix_ticket_markdown.clone())
                                .font(TY_MONO_SM)
                                .color(rgba(p.ink2))
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(
                    row().w_full().justify_between().center_y().child(spacer()).child(
                        action_button("hub-ticket-inline-copy", "Copy Markdown", false, p)
                            .h(24.0)
                            .px(9.0)
                            .on_press(move |s: &mut State| {
                                s.copy_artifact(
                                    "Fix ticket Markdown copied.",
                                    ticket_copy.clone(),
                                );
                            }),
                    ),
                );
        }

        out = out.child(ticket_box);
    }

    out
}

/// Capitalises a sentence that lost its lead-in. URLs and paths stay as they are.
fn sentence_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() && !s.starts_with("http") => {
            c.to_ascii_uppercase().to_string() + chars.as_str()
        }
        _ => s.to_owned(),
    }
}

fn site_xray_fallback(s: &State, p: InkwakePalette) -> El {
    col()
        .key("hub-issues-site-xray")
        .w_full()
        .gap(12.0)
        .child(empty_state_card(
            "hub-issues-all-clear",
            "Site Health Contract X-Ray",
            "No root cause is selected. Below is the aggregate sitewide contract across all discovered templates.",
            true,
            p,
        ))
        .child(contract_readout_box(
            "hub-site-contract-box",
            "SITEWIDE TEMPLATE CONTRACT",
            &s.sounding.site_contract,
            true,
            s.dark,
            p,
        ))
        .child(
            row().w_full().child(
                action_button("hub-site-xray-ledger", "Open All URLs in Ledger", false, p)
                    .h(28.0)
                    .on_press(|s: &mut State| s.open_scoped_ledger(None, None)),
            ),
        )
}

fn contract_readout_box(
    key: &'static str,
    title: &str,
    c: &TemplateContract,
    two_col: bool,
    dark: bool,
    p: InkwakePalette,
) -> El {
    // Failing checks lead, worst first, the same order as the Site Summary X-Ray.
    let mut meters = [
        ("hub-m-title", "<title>", c.title_ok_pct),
        ("hub-m-h1", "<h1>", c.h1_ok_pct),
        ("hub-m-canon", "<canonical>", c.canonical_ok_pct),
        ("hub-m-index", "Indexable", c.indexable_ok_pct),
        ("hub-m-meta", "Meta desc", c.meta_desc_ok_pct),
        ("hub-m-schema", "Schema", c.schema_ok_pct),
        ("hub-m-alt", "Images alt", c.alt_text_ok_pct),
        ("hub-m-fast", "Fast TTFB", c.fast_ok_pct),
    ];
    let passes = |pct: f32| pct >= 95.0;
    let failing = meters.iter().filter(|m| !passes(m.2)).count();
    meters.sort_by(|a, b| match (passes(a.2), passes(b.2)) {
        (false, false) => a.2.total_cmp(&b.2),
        (fa, fb) => fa.cmp(&fb),
    });

    let meter_col = || col().w(0.0).grow(1.0).min_w(0.0).gap(4.0);
    let meters_body = if two_col {
        let (mut left, mut right) = (meter_col(), meter_col());
        for (i, (k, label, pct)) in meters.into_iter().enumerate() {
            let meter = contract_meter(k, label, pct, p);
            if i % 2 == 0 {
                left = left.child(meter);
            } else {
                right = right.child(meter);
            }
        }
        row().w_full().gap(18.0).child(left).child(right)
    } else {
        meters
            .into_iter()
            .fold(col().w_full().gap(4.0), |acc, (k, label, pct)| {
                acc.child(contract_meter(k, label, pct, p))
            })
    };
    let (verdict, verdict_c) = if failing == 0 {
        ("All checks pass".to_owned(), p.good)
    } else {
        (format!("{failing} of 8 checks fail"), p.coral)
    };

    col()
        .key(key)
        .w_full()
        .padding(11.0)
        .gap(8.0)
        .radius(9.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line, if dark { 0.24 } else { 0.14 }))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(
                    text(title)
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(text(verdict).font(TY_MONO_SM).color(rgba(verdict_c))),
        )
        .child(meters_body)
}

// =============================================================================
// Hub D: Outliers & Triage Hub
// =============================================================================

fn render_outliers_hub(s: &State, p: InkwakePalette, vp: ViewportLayout, pane: PaneSlot) -> El {
    let mode = s.hub_outliers_mode;
    let total = s.hub_outliers_total;

    let (export_kind, mode_label) = match mode {
        OutliersHubMode::Slow => (ChartExportKind::OutliersSlow, "Slow TTFB"),
        OutliersHubMode::Deep => (ChartExportKind::OutliersDeep, "Deepest / D4+"),
        OutliersHubMode::Broken => (ChartExportKind::OutliersBroken, "Broken 4xx/5xx"),
        OutliersHubMode::Redirects => (ChartExportKind::OutliersRedirects, "3xx Redirects"),
        OutliersHubMode::Thin => (ChartExportKind::OutliersThin, "Thin (<300w)"),
        OutliersHubMode::MissingAlt => (ChartExportKind::OutliersMissingAlt, "Missing Alt"),
    };

    let outliers_title = format!("Outliers · {mode_label}");
    let outliers_sheet = Arc::new(sheet_outliers_pages(
        &export_kind.display_label(),
        Some(format!("{} of {} matching URLs", s.hub_outliers_rows.len(), total)),
        &s.hub_outliers_rows,
    ));
    let outliers_spec = s.table_view_spec("hub-outliers");
    let outliers_filtered = apply_table_view(&outliers_sheet, outliers_spec);
    let shown = outliers_filtered.matching_rows;

    let verdict = &s.sounding.verdict;
    let mode_tabs: [El; 6] = [
        ("outliers-mode-slow", "Slow TTFB", None, OutliersHubMode::Slow, p.warn, p.warn_soft),
        ("outliers-mode-deep", "Deepest / D4+", None, OutliersHubMode::Deep, p.sea, p.sea_soft),
        (
            "outliers-mode-broken",
            "Broken 4xx/5xx",
            Some(verdict.status_4xx_5xx),
            OutliersHubMode::Broken,
            p.coral,
            p.coral_soft,
        ),
        (
            "outliers-mode-redirects",
            "3xx Redirects",
            Some(verdict.status_3xx),
            OutliersHubMode::Redirects,
            p.warn,
            p.warn_soft,
        ),
        (
            "outliers-mode-thin",
            "Thin (<300w)",
            Some(s.sounding.word_breakdown.thin_under_300),
            OutliersHubMode::Thin,
            p.warn,
            p.warn_soft,
        ),
        (
            "outliers-mode-alt",
            "Missing Alt",
            None,
            OutliersHubMode::MissingAlt,
            p.sea,
            p.sea_soft,
        ),
    ]
    .map(|(key, label, count, target, accent, soft)| {
        count_tab(key, label, count, mode == target, accent, soft, s.dark, p)
            .on_press(move |s: &mut State| s.set_hub_outliers_mode(target))
    });

    let mode_desc = match mode {
        OutliersHubMode::Slow => {
            "Slowest server response first. Pages of 400ms and more, or the slowest overall on a fast origin."
        }
        OutliersHubMode::Deep => {
            "Deepest click depth pages first. Lift high-value D4+ pages closer to D1-D2 via internal links."
        }
        OutliersHubMode::Broken => {
            "All 4xx client errors and 5xx server errors discovered in this crawl."
        }
        OutliersHubMode::Redirects => {
            "All 3xx responses and multi-hop redirect chains wasting crawl budget."
        }
        OutliersHubMode::Thin => {
            "2xx pages with fewer than 300 words, sorted thinnest first."
        }
        OutliersHubMode::MissingAlt => {
            "Pages containing images missing alt text, sorted by issue volume."
        }
    };

    let one_line = vp.width >= 880.0;
    let tabs_strip = if vp.width >= 760.0 {
        mode_tabs.into_iter().fold(
            row().key("outliers-mode-tabs").gap(6.0).center_y(),
            |acc, tab| acc.child(tab),
        )
    } else {
        let per_row = if vp.width >= 440.0 { 3 } else { 2 };
        let mut strip = col().key("outliers-mode-tabs").w_full().gap(6.0);
        let mut line = row().gap(6.0);
        let count = mode_tabs.len();
        for (i, tab) in mode_tabs.into_iter().enumerate() {
            line = line.child(tab);
            if (i + 1) % per_row == 0 || i + 1 == count {
                strip = strip.child(std::mem::replace(&mut line, row().gap(6.0)));
            }
        }
        strip
    };

    let controls = table_ui::table_controls_bar(
        "exp-hub-outliers",
        "hub-outliers",
        outliers_title.clone(),
        outliers_sheet.clone(),
        export_kind,
        vec![("Outliers View".to_owned(), mode_label.to_owned())],
        s,
        p,
    );
    let mut header_card = card_col("hub-outliers-header", s.dark, p)
        .w_full()
        .px(vp.card_pad())
        .py(10.0)
        .gap(8.0);
    header_card = if one_line {
        header_card.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(tabs_strip)
                .child(controls),
        )
    } else {
        header_card.child(tabs_strip).child(controls)
    };

    // The table names the active view, says how it is ordered and how much of it is shown.
    let shown_label = if shown == total {
        format!("{total} {}", if total == 1 { "URL" } else { "URLs" })
    } else {
        format!("{shown} of {total} URLs")
    };
    let view_title = text(mode_label).font(TY_CARD_TITLE).color(rgba(p.ink));
    let view_desc = text(mode_desc).font(TY_MONO_SM).color(rgba(p.muted));
    let view_count = text(shown_label).font(TY_MONO_SM).color(rgba(p.ink2));
    let table_head = if one_line {
        row()
            .w_full()
            .gap(10.0)
            .items_baseline()
            .child(view_title)
            .child(view_desc.grow(1.0).shrink().min_w(0.0).truncate())
            .child(view_count)
    } else {
        col()
            .w_full()
            .gap(3.0)
            .child(row().w_full().justify_between().child(view_title).child(view_count))
            .child(view_desc.w_full().wrap())
    };

    let cols = OutlierCols {
        depth: vp.width >= 480.0 || mode == OutliersHubMode::Deep,
        ttfb: vp.width >= 480.0 || mode == OutliersHubMode::Slow,
        words: vp.width >= 720.0 || (vp.width < 480.0 && mode == OutliersHubMode::Thin),
        url_min_w: if vp.width >= 480.0 { 130.0 } else { 96.0 },
    };
    let mut tbl_hdr = table_header_row("hub-outliers-table-header", p)
        .child(
            table_ui::col_header_cell(
                "hub-out",
                "hub-outliers",
                outliers_title.clone(),
                outliers_sheet.clone(),
                0,
                "STATUS",
                false,
                s,
                p,
            )
            .w(76.0),
        )
        .child(
            table_ui::col_header_cell(
                "hub-out",
                "hub-outliers",
                outliers_title.clone(),
                outliers_sheet.clone(),
                1,
                "URL & TITLE",
                false,
                s,
                p,
            )
            .grow(2.2)
            .shrink()
            .min_w(cols.url_min_w),
        );
    if cols.depth {
        tbl_hdr = tbl_hdr
            .child(
                table_ui::col_header_cell(
                    "hub-out",
                    "hub-outliers",
                    outliers_title.clone(),
                    outliers_sheet.clone(),
                    2,
                    "DEPTH",
                    true,
                    s,
                    p,
                )
                .w(72.0),
            );
    }
    if cols.ttfb {
        tbl_hdr = tbl_hdr
            .child(
                table_ui::col_header_cell(
                    "hub-out",
                    "hub-outliers",
                    outliers_title.clone(),
                    outliers_sheet.clone(),
                    3,
                    "TTFB",
                    true,
                    s,
                    p,
                )
                .w(74.0),
            );
    }
    if cols.words {
        tbl_hdr = tbl_hdr.child(
            table_ui::col_header_cell(
                "hub-out",
                "hub-outliers",
                outliers_title.clone(),
                outliers_sheet.clone(),
                4,
                "WORDS",
                true,
                s,
                p,
            )
            .w(74.0),
        );
    }
    tbl_hdr = tbl_hdr.child(
        table_ui::col_header_cell(
            "hub-out",
            "hub-outliers",
            outliers_title.clone(),
            outliers_sheet.clone(),
            5,
            "ISSUES",
            true,
            s,
            p,
        )
        .w(80.0),
    );

    let mut rows_col = col().w_full();
    if s.hub_outliers_rows.is_empty() {
        let (title, detail) = match mode {
            OutliersHubMode::Slow => (
                "Zero slow TTFB outliers in this crawl.",
                "Every crawled page responded well within fast latency thresholds.",
            ),
            OutliersHubMode::Deep => (
                "Zero deep pages found in this crawl.",
                "All crawled pages sit at shallow click depths.",
            ),
            OutliersHubMode::Broken => (
                "Zero broken 4xx/5xx pages in this crawl.",
                "All fetched URLs returned healthy non-error HTTP status codes.",
            ),
            OutliersHubMode::Redirects => (
                "Zero 3xx redirect pages in this crawl.",
                "Internal links point directly to final canonical destinations without redirect hops.",
            ),
            OutliersHubMode::Thin => (
                "Zero thin (<300w) 2xx pages in this crawl.",
                "Every indexable page meets or exceeds 300 words of content.",
            ),
            OutliersHubMode::MissingAlt => (
                "Zero pages with missing image alt text in this crawl.",
                "All inspected images include descriptive alt attributes.",
            ),
        };
        rows_col = rows_col.child(empty_state_card_with_mascot(
            "hub-outliers-empty",
            title,
            detail,
            true,
            mascot::slot_plate_if_enabled(
                s.show_mascot,
                GeniusSlotId::EmptyState,
                GeniusState::Clear,
                s.dark,
                48.0,
            )
            .map(|(_, plate)| plate.key("mascot-hub-outliers-empty")),
            p,
        ));
    } else if outliers_filtered.matching_row_indices.is_empty() {
        rows_col = rows_col.child(empty_state_card(
            "hub-outliers-filtered-empty",
            "No outlier URLs match the active column filters.",
            "Remove one of the filter chips above or adjust the column filter settings.",
            false,
            p,
        ));
    } else {
        let slowest_ms = s
            .hub_outliers_rows
            .iter()
            .map(|r| r.response_time_ms)
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        for (disp_idx, &orig_idx) in outliers_filtered.matching_row_indices.iter().enumerate() {
            let Some(row_item) = s.hub_outliers_rows.get(orig_idx) else {
                continue;
            };
            if disp_idx > 0 {
                rows_col = rows_col.child(list_rule(p));
            }
            rows_col = rows_col.child(outlier_triage_row(
                orig_idx,
                row_item,
                mode,
                slowest_ms,
                cols,
                pane,
                p,
            ));
        }
    }

    let mut table_card = card_col("hub-outliers-table-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(180.0)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(table_head);

    if let Some(strip) = table_ui::active_filters_strip(
        "hub-out",
        "hub-outliers",
        outliers_title,
        outliers_sheet,
        outliers_filtered.total_rows,
        outliers_filtered.matching_rows,
        s,
        p,
    ) {
        table_card = table_card.child(strip);
    }

    table_card = table_card.child(tbl_hdr).child(vscroll_keyed(
        rows_col.w_full().grow(1.0).shrink().min_h(0.0),
        pane_scroll_key("hub-outliers-scroll", pane),
        p,
    ));

    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(header_card)
        .child(table_card)
}

/// Optional columns of the outliers table. Narrow panes keep the one the active view ranks by.
#[derive(Clone, Copy)]
struct OutlierCols {
    depth: bool,
    ttfb: bool,
    words: bool,
    url_min_w: f32,
}

fn outlier_triage_row(
    idx: usize,
    item: &PageRow,
    mode: OutliersHubMode,
    slowest_ms: f32,
    cols: OutlierCols,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let pid = item.id;
    let short_path = short_url_path(&item.url);
    let is_redirected = item.redirect_hops > 0 && item.final_url != item.url;
    let sub_title = if is_redirected {
        short_url_path(&item.final_url)
    } else {
        item.title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or("(no title)")
            .to_owned()
    };
    let sub_color = if is_redirected { rgba(p.warn) } else { rgba(p.muted) };
    let mut sub_line = row().w_full().gap(4.0).center_y();
    if is_redirected {
        sub_line = sub_line.child(icon_arrow_right(10.0, sub_color));
    }
    sub_line = sub_line.child(
        text(sub_title)
            .font(TY_MONO_SM)
            .color(sub_color)
            .grow(1.0)
            .shrink()
            .truncate(),
    );

    let ttfb_color = if item.response_time_ms >= 800 {
        rgba(p.coral)
    } else if item.response_time_ms >= 400 {
        rgba(p.warn)
    } else if mode == OutliersHubMode::Slow {
        rgba(p.ink)
    } else {
        rgba(p.ink2)
    };
    let mut ttfb_cell = col().w(74.0).gap(3.0).child(
        text(format!("{}ms", item.response_time_ms))
            .font(TY_MONO_SM)
            .color(ttfb_color),
    );
    if mode == OutliersHubMode::Slow {
        // Length against the slowest page in the list, so the drop-off reads without the figures.
        let frac = (item.response_time_ms as f32 / slowest_ms).clamp(0.04, 1.0);
        ttfb_cell = ttfb_cell.child(
            el().w(50.0 * frac)
                .h(3.0)
                .radius(1.5)
                .fill(if item.response_time_ms >= 400 { ttfb_color } else { rgba(p.sea) }),
        );
    }

    let words_color = if item.word_count < 300 && item.status_code < 300 {
        rgba(p.warn)
    } else {
        rgba(p.muted)
    };

    let issues_pill = if item.critical_count > 0 {
        small_tag(
            format!("{} crit", item.critical_count),
            p.coral,
            p.coral_soft,
        )
    } else if item.issues_count > 0 {
        small_tag(format!("{} iss", item.issues_count), p.warn, p.warn_soft)
    } else {
        text("OK").font(TY_MONO_SM).color(rgba(p.good))
    };

    let mut r = row()
        .key(format!("outlier-triage-row-{idx}"))
        .role("button")
        .label(format!("Inspect page {short_path}"))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .min_h(40.0)
        .px(10.0)
        .py(5.0)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .hover_fill(rgba(p.sunk))
        .on_press(move |s: &mut State| {
            s.open_page_in_pane(pane, pid, OpenHint::Auto);
        })
        .child(el().w(76.0).child(status_badge(
            item.status_code,
            item.redirect_hops,
            p,
        )))
        .child(
            col()
                .grow(2.2)
                .shrink()
                .min_w(cols.url_min_w)
                .gap(1.5)
                .child(
                    text(short_path)
                        .font(TY_MONO)
                        .color(rgba(p.ink))
                        .truncate(),
                )
                .child(sub_line),
        );

    if cols.depth {
        r = r
            .child(el().w(72.0).child(depth_badge(
                &format!("D{}", item.depth),
                item.status_code >= 400,
                item.depth >= 4,
                p,
            )));
    }
    if cols.ttfb {
        r = r.child(ttfb_cell);
    }
    if cols.words {
        r = r.child(
            text(format!("{}w", item.word_count))
                .font(TY_MONO_SM)
                .color(words_color)
                .w(74.0),
        );
    }

    r.child(el().w(80.0).child(issues_pill))
}

// =============================================================================
// Hub E: Performance & Link Graph Hub
// =============================================================================

/// Column plan shared by the Sample Links header and its rows.
const LINK_STATUS_W: f32 = 74.0;
const LINK_SRC_G: f32 = 1.0;
const LINK_TGT_G: f32 = 1.2;
const LINK_ANCHOR_G: f32 = 0.8;
const LINK_PLACE_W: f32 = 89.0;

/// Card body with the distribution on the left and the ranked templates on the right.
fn chart_beside_templates(
    chart: El,
    list_title: &'static str,
    list: El,
    beside: bool,
    p: InkwakePalette,
) -> El {
    let ranked = col()
        .gap(3.0)
        .child(text(list_title).font(TY_EYEBROW).color(rgba(p.muted)).truncate())
        .child(list);
    if beside {
        row()
            .w_full()
            .gap(14.0)
            .child(chart.w(0.0).grow(1.45).min_w(0.0))
            .child(el().w(1.0).h_full().fill(with_alpha(p.line_soft, 0.25)))
            .child(ranked.w(0.0).grow(1.0).min_w(0.0))
    } else {
        col().w_full().gap(10.0).child(chart).child(ranked.w_full())
    }
}

fn render_signals_hub(s: &State, p: InkwakePalette, vp: ViewportLayout, pane: PaneSlot) -> El {
    let report = &s.sounding;
    let lat = &report.latency_histogram;
    let lat_total: usize = lat.buckets.iter().sum();
    let lat_max = lat.buckets.iter().copied().max().unwrap_or(1).max(1) as f32;
    let lat_denom = lat_total.max(1) as f32;
    let bucket_colors = [p.good, p.sea, p.sea, p.warn, p.coral];

    let lat_sheet = Arc::new(sheet_latency_histogram(report));
    let lat_spec = s.table_view_spec("hub-signals-latency");
    let lat_filtered = apply_table_view(&lat_sheet, lat_spec);

    let wb = &report.word_breakdown;
    let corridor_links: usize = report.corridors.iter().map(|c| c.link_count).sum();
    let kpi_strip = hub_strip(
        "hub-signals-strip",
        [
            strip_cell(
                "signals-kpi-p50",
                "MEDIAN TTFB",
                format!("{}ms", lat.p50_ms),
                format!("{lat_total} responses"),
                (lat.p50_ms >= 400).then_some(p.warn),
                p,
            ),
            strip_cell(
                "signals-kpi-p95",
                "P95 TTFB",
                format!("{}ms", lat.p95_ms),
                "95% are faster".to_owned(),
                match lat.p95_ms {
                    800.. => Some(p.coral),
                    400.. => Some(p.warn),
                    _ => None,
                },
                p,
            ),
            strip_cell(
                "signals-kpi-words",
                "MEDIAN CONTENT",
                format!("{}w", wb.median_words),
                format!("{} thin pages", wb.thin_under_300),
                (wb.median_words < 300 && lat_total > 0).then_some(p.warn),
                p,
            ),
            strip_cell(
                "signals-kpi-corridors",
                "LINK CORRIDORS",
                report.corridors.len().to_string(),
                format!("{corridor_links} links"),
                None,
                p,
            ),
        ],
        vp,
        s.dark,
        p,
    );

    // The figure cards sit side by side once each can hold its chart and its template list.
    let top_side_by_side = vp.width >= 1100.0;
    let card_split = top_side_by_side || vp.width >= 560.0;
    let icon_filter = vp.width < 1440.0;

    // Left Top Card: TTFB Latency Distribution
    let mut lat_bars = col().w_full().gap(1.0);
    if lat_filtered.matching_row_indices.is_empty() {
        lat_bars = lat_bars.child(
            text("No TTFB latency buckets match the active filters.")
                .key("signals-ttfb-filtered-empty")
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .py(6.0),
        );
    } else {
        for &i in &lat_filtered.matching_row_indices {
            let Some(&cnt) = lat.buckets.get(i) else {
                continue;
            };
            let pct = (cnt as f32 / lat_denom) * 100.0;
            let bar_frac = if cnt == 0 {
                0.015
            } else {
                (cnt as f32 / lat_max).clamp(0.04, 1.0)
            };
            let empty_frac = (1.0 - bar_frac).max(0.0);
            let fill_c = if cnt == 0 {
                with_alpha(p.line_soft, 0.45)
            } else {
                rgba(bucket_colors[i])
            };

            lat_bars = lat_bars.child(
                row()
                    .key(format!("signals-ttfb-bucket-{i}"))
                    .w_full()
                    .h(17.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(LATENCY_LABELS[i])
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink2))
                            .w(72.0),
                    )
                    .child(
                        row()
                            .grow(1.0)
                            .h(8.0)
                            .radius(4.0)
                            .fill(rgba(p.sunk))
                            .child(el().grow(bar_frac).h_full().radius(4.0).fill(fill_c))
                            .child(el().grow(empty_frac).h_full()),
                    )
                    .child(
                        text(format!("{cnt} ({pct:.0}%)"))
                            .font(TY_MONO_SM)
                            .color(if cnt > 0 && i >= 3 {
                                rgba(bucket_colors[i])
                            } else {
                                rgba(p.muted)
                            })
                            .w(74.0),
                    ),
            );
        }
    }

    // Compact per-template TTFB comparison
    let mut slowest_tpls: Vec<&TemplateColumn> = report.templates.iter().collect();
    slowest_tpls.sort_by_key(|t| std::cmp::Reverse(t.avg_response_ms));
    let mut tpl_ttfb_list = col().w_full();
    for (idx, tpl) in slowest_tpls.iter().take(4).enumerate() {
        let tid = tpl.id.clone();
        tpl_ttfb_list = tpl_ttfb_list.child(
            row()
                .key(format!("signals-tpl-ttfb-{idx}"))
                .role("button")
                .label(format!("Inspect template {}", tpl.label))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .h(18.0)
                .gap(8.0)
                .radius(5.0)
                .center_y()
                .justify_between()
                .hover_fill(rgba(p.sunk))
                .on_press(move |s: &mut State| {
                    s.open_template_in_pane(pane, tid.clone(), OpenHint::Auto);
                })
                .child(
                    text(tpl.label.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink2))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(format!("{}ms", tpl.avg_response_ms))
                        .font(TY_MONO_SM)
                        .color(if tpl.avg_response_ms >= 800 {
                            rgba(p.coral)
                        } else if tpl.avg_response_ms >= 400 {
                            rgba(p.warn)
                        } else {
                            rgba(p.ink)
                        }),
                ),
        );
    }

    let mut ttfb_card = card_col("hub-signals-ttfb-card", s.dark, p)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(calm_heading("TTFB Latency", p))
                .child(table_ui::table_controls(
                    "exp-hub-ttfb",
                    "hub-signals-latency",
                    "TTFB Latency Distribution",
                    lat_sheet.clone(),
                    ChartExportKind::LatencyHistogram,
                    Vec::new(),
                    icon_filter,
                    s,
                    p,
                ))
                .child(
                    drill_chip(
                        "signals-inspect-slowest",
                        "Slowest pages",
                        "Inspect slowest pages in Outliers",
                        p.sea,
                        p.sea_soft,
                    )
                    .on_press(move |s: &mut State| {
                        s.open_hub_in_pane(
                            pane,
                            CrawlHub::Outliers,
                            Some("slow".to_owned()),
                            OpenHint::ReplacePane,
                        );
                    }),
                ),
        );

    if let Some(strip) = table_ui::active_filters_strip(
        "sig-lat",
        "hub-signals-latency",
        "TTFB Latency Distribution",
        lat_sheet,
        lat_filtered.total_rows,
        lat_filtered.matching_rows,
        s,
        p,
    ) {
        ttfb_card = ttfb_card.child(strip);
    }

    let ttfb_card = ttfb_card.child(chart_beside_templates(
        lat_bars,
        "SLOWEST TEMPLATES (AVG)",
        tpl_ttfb_list,
        card_split,
        p,
    ));

    // Right Top Card: Content Depth Breakdown
    let w_total = wb.thin_under_300 + wb.standard_300_1000 + wb.long_over_1000;
    let w_denom = w_total.max(1) as f32;
    let words_sheet = Arc::new(sheet_content_depth(report));
    let words_spec = s.table_view_spec("hub-signals-content");
    let words_filtered = apply_table_view(&words_sheet, words_spec);

    let mut stacked_word_bar = row()
        .w_full()
        .h(12.0)
        .gap(2.0);
    if wb.thin_under_300 > 0 {
        stacked_word_bar = stacked_word_bar.child(
            el().grow(wb.thin_under_300 as f32 / w_denom)
                .h_full()
                .radius(3.0)
                .fill(rgba(p.warn)),
        );
    }
    if wb.standard_300_1000 > 0 {
        stacked_word_bar = stacked_word_bar.child(
            el().grow(wb.standard_300_1000 as f32 / w_denom)
                .h_full()
                .radius(3.0)
                .fill(rgba(p.sea)),
        );
    }
    if wb.long_over_1000 > 0 {
        stacked_word_bar = stacked_word_bar.child(
            el().grow(wb.long_over_1000 as f32 / w_denom)
                .h_full()
                .radius(3.0)
                .fill(rgba(p.good)),
        );
    }

    let word_buckets = [
        ("Thin (<300w)", wb.thin_under_300, p.warn),
        ("Standard (300-1000w)", wb.standard_300_1000, p.sea),
        ("Long (1000w+)", wb.long_over_1000, p.good),
    ];
    let mut word_rows = col().w_full().gap(4.0);
    if words_filtered.matching_row_indices.is_empty() {
        word_rows = word_rows.child(
            text("No word-depth buckets match the active filters.")
                .key("signals-words-filtered-empty")
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .py(6.0),
        );
    } else {
        for &idx in &words_filtered.matching_row_indices {
            let Some(&(lbl, cnt, accent)) = word_buckets.get(idx) else {
                continue;
            };
            let pct = (cnt as f32 / w_denom) * 100.0;
            let fill_f = if cnt == 0 {
                0.015
            } else {
                (cnt as f32 / w_denom).clamp(0.04, 1.0)
            };
            word_rows = word_rows.child(
                row()
                    .key(format!("signals-word-bucket-{idx}"))
                    .w_full()
                    .h(20.0)
                    .gap(8.0)
                    .center_y()
                    .child(el().size(8.0, 8.0).radius(4.0).fill(rgba(accent)))
                    .child(text(lbl).font(TY_MONO_SM).color(rgba(p.ink2)).w(128.0))
                    .child(
                        row()
                            .grow(1.0)
                            .h(8.0)
                            .radius(4.0)
                            .fill(rgba(p.sunk))
                            .child(el().grow(fill_f).h_full().radius(4.0).fill(rgba(accent)))
                            .child(el().grow((1.0 - fill_f).max(0.0)).h_full()),
                    )
                    .child(
                        text(format!("{cnt} ({pct:.0}%)"))
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink))
                            .w(74.0),
                    ),
            );
        }
    }

    let mut word_tpls: Vec<&TemplateColumn> = report.templates.iter().collect();
    word_tpls.sort_by_key(|t| t.avg_word_count);
    let mut tpl_words_list = col().w_full();
    for (idx, tpl) in word_tpls.iter().take(4).enumerate() {
        let tid = tpl.id.clone();
        tpl_words_list = tpl_words_list.child(
            row()
                .key(format!("signals-tpl-words-{idx}"))
                .role("button")
                .label(format!("Inspect template {}", tpl.label))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .h(18.0)
                .gap(8.0)
                .radius(5.0)
                .center_y()
                .justify_between()
                .hover_fill(rgba(p.sunk))
                .on_press(move |s: &mut State| {
                    s.open_template_in_pane(pane, tid.clone(), OpenHint::Auto);
                })
                .child(
                    text(tpl.label.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink2))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(format!("{}w", tpl.avg_word_count))
                        .font(TY_MONO_SM)
                        .color(if tpl.avg_word_count < 300 {
                            rgba(p.warn)
                        } else {
                            rgba(p.ink)
                        }),
                ),
        );
    }

    let mut words_card = card_col("hub-signals-words-card", s.dark, p)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(calm_heading("Content Depth", p))
                .child(table_ui::table_controls(
                    "exp-hub-words",
                    "hub-signals-content",
                    "Content Depth Breakdown",
                    words_sheet.clone(),
                    ChartExportKind::ContentDepth,
                    Vec::new(),
                    icon_filter,
                    s,
                    p,
                ))
                .child(
                    drill_chip(
                        "signals-inspect-thin",
                        "Thin pages",
                        "Inspect thin pages in Outliers",
                        p.sea,
                        p.sea_soft,
                    )
                    .on_press(move |s: &mut State| {
                        s.open_hub_in_pane(
                            pane,
                            CrawlHub::Outliers,
                            Some("thin".to_owned()),
                            OpenHint::ReplacePane,
                        );
                    }),
                ),
        );

    if let Some(strip) = table_ui::active_filters_strip(
        "sig-words",
        "hub-signals-content",
        "Content Depth Breakdown",
        words_sheet,
        words_filtered.total_rows,
        words_filtered.matching_rows,
        s,
        p,
    ) {
        words_card = words_card.child(strip);
    }

    let words_card = words_card.child(chart_beside_templates(
        col().w_full().gap(8.0).child(stacked_word_bar).child(word_rows),
        "THINNEST TEMPLATES (AVG)",
        tpl_words_list,
        card_split,
        p,
    ));

    // Bottom 2-Column Link Corridors Explorer. Rows sit on the same columns as their headers.
    let desktop_split_layout = top_side_by_side && vp.height >= 640.0;
    let links_w = if vp.width >= 980.0 { vp.width * 0.65 } else { vp.width };
    let show_target_col = links_w >= 560.0;
    let show_anchor_col = links_w >= 700.0;
    let show_corridor_anchor = !desktop_split_layout || vp.height >= 800.0;
    let corridors_sheet = Arc::new(sheet_link_corridors(report));
    let corridors_spec = s.table_view_spec("hub-signals-corridors");
    let corridors_filtered = apply_table_view(&corridors_sheet, corridors_spec);

    let active_corridor: Option<(String, String)> = s
        .hub_signals_corridor
        .clone()
        .or_else(|| {
            report
                .corridors
                .first()
                .map(|c| (c.from_template.clone(), c.to_template.clone()))
        });

    let corridors_hdr = table_header_row("signals-corridors-header", p)
        .child(
            table_ui::col_header_cell(
                "sig-cor",
                "hub-signals-corridors",
                "Template Link Corridors",
                corridors_sheet.clone(),
                0,
                "FROM",
                false,
                s,
                p,
            )
            .w(0.0)
            .grow(1.0)
            .min_w(62.0),
        )
        .child(
            table_ui::col_header_cell(
                "sig-cor",
                "hub-signals-corridors",
                "Template Link Corridors",
                corridors_sheet.clone(),
                1,
                "TO",
                false,
                s,
                p,
            )
            .w(0.0)
            .grow(1.0)
            .min_w(62.0),
        )
        .child(
            table_ui::col_header_cell(
                "sig-cor",
                "hub-signals-corridors",
                "Template Link Corridors",
                corridors_sheet.clone(),
                3,
                "3XX",
                true,
                s,
                p,
            )
            .w(52.0),
        )
        .child(
            table_ui::col_header_cell(
                "sig-cor",
                "hub-signals-corridors",
                "Template Link Corridors",
                corridors_sheet.clone(),
                2,
                "LINKS",
                true,
                s,
                p,
            )
            .w(62.0),
        );

    let mut corridors_col = col().w_full().gap(1.0);
    if report.corridors.is_empty() {
        corridors_col = corridors_col.child(empty_state_card(
            "hub-corridors-empty",
            "No template link corridors recorded.",
            "Crawl internal links across templates to map internal link flows.",
            false,
            p,
        ));
    } else if corridors_filtered.matching_row_indices.is_empty() {
        corridors_col = corridors_col.child(empty_state_card(
            "hub-corridors-filtered-empty",
            "No link corridors match the active column filters.",
            "Clear or adjust filters above to inspect template link corridors.",
            false,
            p,
        ));
    } else {
        for &orig_idx in &corridors_filtered.matching_row_indices {
            let Some(cor) = report.corridors.get(orig_idx) else {
                continue;
            };
            let is_active = active_corridor
                .as_ref()
                .is_some_and(|(f, t)| f == &cor.from_template && t == &cor.to_template);
            let from_c = cor.from_template.clone();
            let to_c = cor.to_template.clone();
            let mut row_el = col()
                .key(format!("signals-corridor-row-{orig_idx}"))
                .role("button")
                .label(format!(
                    "Inspect links from {} to {}",
                    cor.from_template, cor.to_template
                ))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(10.0)
                .min_h(31.5)
                .py(6.0)
                .gap(2.0)
                .justify_center()
                .radius(6.0)
                .fill(if is_active {
                    rgba(p.sea_soft)
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if is_active {
                        rgba(p.sea)
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .hover_fill(if is_active {
                    rgba(p.sea_soft)
                } else {
                    rgba(p.sunk)
                })
                .on_press(move |s: &mut State| {
                    s.select_hub_corridor(from_c.clone(), to_c.clone());
                })
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            row()
                                .w(0.0)
                                .grow(1.0)
                                .min_w(62.0)
                                .gap(4.0)
                                .center_y()
                                .child(
                                    text(cor.from_template.clone())
                                        .font(TY_MONO)
                                        .color(rgba(p.ink))
                                        .grow(1.0)
                                        .shrink()
                                        .truncate(),
                                )
                                .child(icon_arrow_right(11.0, rgba(p.muted))),
                        )
                        .child(
                            text(cor.to_template.clone())
                                .font(TY_MONO)
                                .color(rgba(p.ink))
                                .w(0.0)
                                .grow(1.0)
                                .min_w(62.0)
                                .truncate(),
                        )
                        .child(el().w(52.0).child(if cor.has_redirects {
                            text("3xx").font(TY_MONO_SM).color(rgba(p.warn))
                        } else {
                            text("-").font(TY_MONO_SM).color(with_alpha(p.muted, 0.6))
                        }))
                        .child(
                            text(cor.link_count.to_string())
                                .font(TY_MONO_SM)
                                .color(rgba(p.ink))
                                .w(62.0),
                        ),
                );
            if show_corridor_anchor {
                let anchor = cor.sample_anchor.trim();
                row_el = row_el.child(
                    text(if anchor.is_empty() {
                        "(no anchor text)".to_owned()
                    } else {
                        format!("Anchor: \"{anchor}\"")
                    })
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted))
                    .truncate(),
                );
            }
            corridors_col = corridors_col.child(row_el);
        }
    }

    let (cor_from, cor_to) = active_corridor
        .clone()
        .unwrap_or_else(|| (String::new(), String::new()));
    let links_sheet = Arc::new(sheet_corridor_links(
        &cor_from,
        &cor_to,
        &s.hub_signals_corridor_links,
    ));
    let links_spec = s.table_view_spec("hub-signals-links");
    let links_filtered = apply_table_view(&links_sheet, links_spec);
    let links_ctx = if !cor_from.is_empty() && !cor_to.is_empty() {
        vec![("Corridor".to_owned(), format!("{cor_from} -> {cor_to}"))]
    } else {
        Vec::new()
    };

    let links_title = if !cor_from.is_empty() && !cor_to.is_empty() {
        let count = if links_spec.has_user_controls() {
            format!(
                "{} of {} links",
                links_filtered.matching_rows, links_filtered.total_rows
            )
        } else {
            format!("{} sample links", s.hub_signals_corridor_links.len())
        };
        let name = |t: &str| {
            text(t.to_owned())
                .font(TY_CARD_TITLE)
                .color(rgba(p.ink))
                .shrink()
                .truncate()
        };
        row()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(7.0)
            .center_y()
            .child(name(&cor_from))
            .child(icon_arrow_right(12.0, rgba(p.muted)))
            .child(name(&cor_to))
            .child(text(count).font(TY_MONO_SM).color(rgba(p.muted)).truncate())
    } else {
        calm_heading("Corridor Links Drill-Down", p)
    };

    let link_hdr_cell = |col_idx: usize, label: &'static str| {
        table_ui::col_header_cell(
            "sig-lnk",
            "hub-signals-links",
            "Corridor Sample Links",
            links_sheet.clone(),
            col_idx,
            label,
            false,
            s,
            p,
        )
    };
    let flex = |cell: El, g: f32| cell.w(0.0).grow(g).min_w(58.0);
    let mut links_hdr = table_header_row("signals-links-header", p)
        .child(link_hdr_cell(2, "STATUS").w(LINK_STATUS_W))
        .child(flex(link_hdr_cell(0, "SOURCE"), LINK_SRC_G));
    if show_target_col {
        links_hdr = links_hdr.child(flex(link_hdr_cell(1, "TARGET"), LINK_TGT_G));
    }
    if show_anchor_col {
        links_hdr = links_hdr.child(flex(link_hdr_cell(3, "ANCHOR"), LINK_ANCHOR_G));
    }
    links_hdr = links_hdr.child(link_hdr_cell(4, "PLACEMENT").w(LINK_PLACE_W));

    let mut links_col = col().w_full();
    if s.hub_signals_corridor_links.is_empty() {
        links_col = links_col.child(empty_state_card(
            "hub-corridor-links-empty",
            "No corridor links loaded for this pair.",
            "Select a template corridor to list its source and target links.",
            false,
            p,
        ));
    } else if links_filtered.matching_row_indices.is_empty() {
        links_col = links_col.child(empty_state_card(
            "hub-corridor-links-filtered-empty",
            "No corridor links match the active column filters.",
            "Remove one of the filter chips above or adjust the column filter settings.",
            false,
            p,
        ));
    } else {
        for (disp_idx, &orig_idx) in links_filtered.matching_row_indices.iter().enumerate() {
            let Some(lnk) = s.hub_signals_corridor_links.get(orig_idx) else {
                continue;
            };
            if disp_idx > 0 {
                links_col = links_col.child(list_rule(p));
            }
            let src_pid = lnk.source_page_id;
            let tgt_pid = lnk.target_page_id;
            let primary_pid = tgt_pid.unwrap_or(src_pid);
            let src_short = short_url_path(&lnk.source_url);
            let tgt_short = short_url_path(&lnk.target_url);
            let anchor = lnk.anchor_text.trim();
            let anchor_lbl = if anchor.is_empty() {
                "(empty)".to_owned()
            } else {
                anchor.to_owned()
            };
            let path = |t: String| text(t).font(TY_MONO_SM).truncate();

            // Two press targets per row: the source cell opens the linking page, target and
            // anchor open the linked page.
            let source_cell = el()
                .key(format!("signals-link-src-{orig_idx}"))
                .role("button")
                .label(format!("Open source page {src_short}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w(0.0)
                .min_w(58.0)
                .py(6.0)
                .radius(5.0)
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| {
                    s.open_page_in_pane(pane, src_pid, OpenHint::Auto);
                })
                .child(path(src_short.clone()).color(rgba(p.ink2)));

            let opens_target = |cell: El, key: String| {
                cell.key(key)
                    .role("button")
                    .label(format!("Inspect link from {src_short} to {tgt_short}"))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .min_w(58.0)
                    .py(6.0)
                    .radius(5.0)
                    .hover_fill(rgba(p.sea_soft))
                    .on_press(move |s: &mut State| {
                        s.open_page_in_pane(pane, primary_pid, OpenHint::Auto);
                    })
            };
            let open_key = format!("signals-link-open-{orig_idx}");
            let anchor_text = text(anchor_lbl)
                .font(TY_LABEL)
                .color(rgba(p.muted))
                .truncate();
            let target_text = path(tgt_short.clone()).color(rgba(p.ink));

            let placement = if lnk.in_boilerplate_landmark {
                text("Nav").font(TY_MONO_SM).color(rgba(p.muted))
            } else {
                text("Editorial").font(TY_MONO_SM).color(rgba(p.good))
            };

            let pair = if show_target_col {
                let mut cells = row()
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(source_cell.grow(LINK_SRC_G));
                if show_anchor_col {
                    cells = cells
                        .child(
                            opens_target(el().child(target_text), open_key)
                                .w(0.0)
                                .grow(LINK_TGT_G),
                        )
                        .child(
                            opens_target(
                                el().child(anchor_text),
                                format!("signals-link-anchor-{orig_idx}"),
                            )
                            .w(0.0)
                            .grow(LINK_ANCHOR_G),
                        );
                } else {
                    cells = cells.child(
                        opens_target(
                            col().gap(1.0).child(target_text).child(anchor_text),
                            open_key,
                        )
                        .w(0.0)
                        .grow(LINK_TGT_G),
                    );
                }
                cells
            } else {
                col()
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(source_cell.w_full().py(2.0))
                    .child(
                        opens_target(
                            col().gap(1.0).child(target_text).child(anchor_text),
                            open_key,
                        )
                        .w_full()
                        .py(2.0),
                    )
            };

            links_col = links_col.child(
                row()
                    .key(format!("signals-link-row-{orig_idx}"))
                    .w_full()
                    .min_h(30.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        el().w(LINK_STATUS_W)
                            .child(link_status_badge(Some(&lnk.target_status), p)),
                    )
                    .child(pair)
                    .child(el().w(LINK_PLACE_W).child(placement)),
            );
        }
    }

    let corridors_scroll = if desktop_split_layout {
        vscroll_keyed(
            corridors_col.w_full().grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-signals-corridors-scroll", pane),
            p,
        )
    } else {
        vscroll_keyed(
            corridors_col.w_full().h(250.0),
            pane_scroll_key("hub-signals-corridors-scroll", pane),
            p,
        )
    };

    let links_scroll = if desktop_split_layout {
        vscroll_keyed(
            links_col.w_full().grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-signals-links-scroll", pane),
            p,
        )
    } else {
        vscroll_keyed(
            links_col.w_full().h(250.0),
            pane_scroll_key("hub-signals-links-scroll", pane),
            p,
        )
    };

    let corridors_heading = if vp.width >= 1500.0 {
        row()
            .gap(7.0)
            .center_y()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(calm_heading("Template Link Corridors", p))
            .child(small_tag(
                format!("{} edges", corridors_filtered.matching_rows),
                p.ink2,
                p.sunk,
            ))
    } else {
        row()
            .gap(6.0)
            .center_y()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(calm_heading(
                format!("Link Corridors ({})", corridors_filtered.matching_rows),
                p,
            ))
    };

    let mut corridors_card = card_col("hub-signals-corridors-card", s.dark, p)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(corridors_heading)
                .child(table_ui::table_controls(
                    "exp-hub-corridors",
                    "hub-signals-corridors",
                    "Template Link Corridors",
                    corridors_sheet.clone(),
                    ChartExportKind::LinkCorridors,
                    Vec::new(),
                    icon_filter,
                    s,
                    p,
                )),
        );

    if let Some(strip) = table_ui::active_filters_strip(
        "sig-cor",
        "hub-signals-corridors",
        "Template Link Corridors",
        corridors_sheet,
        corridors_filtered.total_rows,
        corridors_filtered.matching_rows,
        s,
        p,
    ) {
        corridors_card = corridors_card.child(strip);
    }

    corridors_card = corridors_card.child(corridors_hdr).child(corridors_scroll);

    let mut links_card = card_col("hub-signals-corridor-links-card", s.dark, p)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(links_title)
                .child(table_ui::table_controls_bar(
                    "exp-hub-corridor-links",
                    "hub-signals-links",
                    "Corridor Sample Links",
                    links_sheet.clone(),
                    ChartExportKind::CorridorLinks {
                        from_template: cor_from,
                        to_template: cor_to,
                    },
                    links_ctx,
                    s,
                    p,
                )),
        );

    if let Some(strip) = table_ui::active_filters_strip(
        "sig-lnk",
        "hub-signals-links",
        "Corridor Sample Links",
        links_sheet,
        links_filtered.total_rows,
        links_filtered.matching_rows,
        s,
        p,
    ) {
        links_card = links_card.child(strip);
    }

    links_card = links_card.child(links_hdr).child(links_scroll);

    let top_row = if top_side_by_side {
        row()
            .key("hub-signals-top-row")
            .w_full()
            .gap(10.0)
            .child(ttfb_card.w(0.0).grow(1.0))
            .child(words_card.w(0.0).grow(1.0))
    } else {
        col()
            .key("hub-signals-top-row")
            .w_full()
            .gap(10.0)
            .child(ttfb_card.w_full())
            .child(words_card.w_full())
    };

    if desktop_split_layout {
        corridors_card = corridors_card.w(0.0).grow(0.72).min_w(260.0).h_full().min_h(0.0);
        links_card = links_card.w(0.0).grow(1.58).min_w(0.0).h_full().min_h(0.0);
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(10.0)
            .child(kpi_strip)
            .child(top_row)
            .child(
                row()
                    .key("hub-signals-bottom-row")
                    .w_full()
                    .grow(1.0)
                    .min_h(200.0)
                    .gap(10.0)
                    .child(corridors_card)
                    .child(links_card),
            )
    } else {
        let bottom_section = if vp.width >= 980.0 {
            corridors_card = corridors_card.w(0.0).grow(0.72).min_w(260.0);
            links_card = links_card.w(0.0).grow(1.58).min_w(0.0);
            row()
                .key("hub-signals-bottom-row")
                .w_full()
                .gap(10.0)
                .child(corridors_card)
                .child(links_card)
        } else {
            col()
                .key("hub-signals-bottom-row")
                .w_full()
                .gap(10.0)
                .child(corridors_card.w_full())
                .child(links_card.w_full())
        };

        let stacked = col()
            .w_full()
            .gap(10.0)
            .child(kpi_strip)
            .child(top_row)
            .child(bottom_section);

        vscroll_keyed(
            stacked.grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-signals-outer-scroll", pane),
            p,
        )
    }
}

// =============================================================================
// Shared Hub UI Primitives
// =============================================================================

/// One figure inside a [`hub_strip`]: eyebrow, value and a short qualifier on the value's baseline.
/// `tone` is reserved for figures that need attention; healthy figures stay in ink.
fn strip_cell(
    key: &'static str,
    eyebrow: &'static str,
    value: String,
    sub: String,
    tone: Option<Rgba8>,
    p: InkwakePalette,
) -> El {
    col()
        .key(key)
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .px(12.0)
        .py(5.0)
        .gap(1.0)
        .radius(8.0)
        .child(text(eyebrow).font(TY_EYEBROW).color(rgba(p.muted)).truncate())
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_baseline()
                .child(
                    text(value)
                        .font(TY_KPI_VAL)
                        .color(rgba(tone.unwrap_or(p.ink)))
                        .truncate(),
                )
                .child(
                    text(sub)
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                ),
        )
}

/// First band of the figure-led hubs: one calm card, four cells, hairline separators.
fn hub_strip(key: &'static str, cells: [El; 4], vp: ViewportLayout, dark: bool, p: InkwakePalette) -> El {
    let rule = || el().w(1.0).h(30.0).fill(with_alpha(p.line_soft, 0.35));
    let card = card_col(key, dark, p).w_full().padding(4.0);
    let [a, b, c, d] = cells;
    if vp.width >= 780.0 {
        return card.child(
            row()
                .w_full()
                .center_y()
                .child(a)
                .child(rule())
                .child(b)
                .child(rule())
                .child(c)
                .child(rule())
                .child(d),
        );
    }
    card.gap(4.0)
        .child(row().w_full().center_y().child(a).child(rule()).child(b))
        .child(list_rule(p))
        .child(row().w_full().center_y().child(c).child(rule()).child(d))
}

/// Filter tab with its count set apart in mono, so the label stays readable at a glance.
#[allow(clippy::too_many_arguments)]
fn count_tab(
    key: &'static str,
    label: &'static str,
    count: Option<usize>,
    active: bool,
    accent: Rgba8,
    accent_soft: Rgba8,
    dark: bool,
    p: InkwakePalette,
) -> El {
    let a11y = match count {
        Some(n) => format!("{label} ({n})"),
        None => label.to_owned(),
    };
    let mut tab = row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(26.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(999.0)
        .fill(if active { rgba(accent_soft) } else { Color::TRANSPARENT })
        .border(
            if active { 1.5 } else { 1.0 },
            if active {
                rgba(accent)
            } else {
                with_alpha(p.line, if dark { 0.26 } else { 0.16 })
            },
        )
        .hover_fill(if active { rgba(accent_soft) } else { rgba(p.sunk) })
        .child(
            text(label)
                .font(TY_LABEL)
                .color(rgba(if active { p.ink } else { p.ink2 })),
        );
    if let Some(n) = count {
        tab = tab.child(text(n.to_string()).font(TY_MONO_SM).color(if n == 0 {
            with_alpha(p.muted, 0.7)
        } else {
            rgba(accent)
        }));
    }
    tab
}

fn table_header_row(key: &'static str, p: InkwakePalette) -> El {
    row()
        .key(key)
        .w_full()
        .h(28.0)
        .pl(10.0)
        .pr(10.0 + SCROLLBAR_GUTTER)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .fill(rgba(p.sunk))
}

/// Click depth: plain figure up to D3, tinted tag once the page is deep or off the link graph.
fn depth_badge(label: &str, is_shelf: bool, is_deep: bool, p: InkwakePalette) -> El {
    if is_shelf {
        small_tag(label.to_owned(), p.coral, p.coral_soft)
    } else if is_deep {
        small_tag(label.to_owned(), p.warn, p.warn_soft)
    } else {
        text(label.to_owned()).font(TY_MONO_SM).color(rgba(p.ink2))
    }
}

fn small_tag(label: String, fg: Rgba8, bg: Rgba8) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(5.0)
        .fill(rgba(bg))
        .border(1.0, with_alpha(fg, 0.35))
        .child(text(label).font(TY_MONO_SM).color(rgba(fg)).truncate())
}

fn severity_style(sev: IssueSeverity, p: InkwakePalette) -> (Rgba8, Rgba8, &'static str) {
    match sev {
        IssueSeverity::Critical => (p.coral, p.coral_soft, "CRITICAL"),
        IssueSeverity::Warning => (p.warn, p.warn_soft, "WARNING"),
        IssueSeverity::Info => (p.sea, p.sea_soft, "INFO"),
    }
}

fn health_tone_colors(score: f32, p: InkwakePalette) -> (Rgba8, Rgba8) {
    if score >= 85.0 {
        (p.good, p.good_soft)
    } else if score >= 60.0 {
        (p.warn, p.warn_soft)
    } else {
        (p.coral, p.coral_soft)
    }
}

/// Contract share as one line: short bar, then the figure. Columns line up under their own header.
fn pct_cell(pct: f32, w: f32, p: InkwakePalette) -> El {
    let clamped = pct.clamp(0.0, 100.0);
    let (bar, fg) = if clamped >= 90.0 {
        (rgba(p.good), rgba(p.ink2))
    } else if clamped >= 60.0 {
        (rgba(p.warn), rgba(p.warn))
    } else {
        (rgba(p.coral), rgba(p.coral))
    };
    row()
        .w(w)
        .gap(7.0)
        .center_y()
        .child(
            row()
                .w(34.0)
                .h(5.0)
                .radius(2.5)
                .fill(with_alpha(p.line_soft, 0.35))
                .child(
                    el().grow((clamped / 100.0).max(0.06))
                        .h_full()
                        .radius(2.5)
                        .fill(bar),
                )
                .child(el().grow((1.0 - clamped / 100.0).max(0.0)).h_full()),
        )
        .child(text(format!("{clamped:.0}%")).font(TY_MONO_SM).color(fg))
}

fn empty_state_card(
    key: &'static str,
    title: &str,
    detail: &str,
    good_tone: bool,
    p: InkwakePalette,
) -> El {
    empty_state_card_with_mascot(key, title, detail, good_tone, None, p)
}

fn empty_state_card_with_mascot(
    key: &'static str,
    title: &str,
    detail: &str,
    good_tone: bool,
    mascot_el: Option<El>,
    p: InkwakePalette,
) -> El {
    let (bg, border, title_c) = if good_tone {
        (rgba(p.good_soft), with_alpha(p.good, 0.50), rgba(p.good))
    } else {
        (rgba(p.sunk), with_alpha(p.line_soft, 0.55), rgba(p.ink))
    };
    let copy = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(4.0)
        .child(text(title).font(TY_CARD_TITLE).color(title_c))
        .child(
            text(detail)
                .font(TY_BODY)
                .color(rgba(p.ink2))
                .w_full()
                .wrap(),
        );
    let mut card = row()
        .key(key)
        .w_full()
        .padding(16.0)
        .gap(14.0)
        .center_y()
        .radius(9.0)
        .fill(bg)
        .border(1.0, border);
    if let Some(cap) = mascot_el {
        card = card.child(cap);
    }
    card.child(copy)
}
