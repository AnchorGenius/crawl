use crawl_app_api::{
    ChartExportKind, CrawlHub, DEPTH_LABELS, InkwakePalette, IssueSeverity, OpenHint, PageRow,
    PaneSlot, Rgba8, RootCause, SamplePageSummary, TemplateColumn, TemplateContract,
    WorkspaceRoute, human_issue_label, short_url_path,
};
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, col, el, row, spacer, text};

use crate::theme::{
    SCROLLBAR_GUTTER, TY_BODY, TY_CARD_TITLE, TY_EYEBROW, TY_LABEL, TY_MONO, TY_MONO_SM,
    TY_PAGE_TITLE, ViewportLayout, action_button, calm_heading, card_col, contract_meter,
    link_status_badge, pane_scroll_key, pill, rgba, status_badge, template_palette_rgba8,
    vscroll_keyed, with_alpha,
};
use crate::mascot::{self, GeniusSlotId, GeniusState};
use crate::{OutliersHubMode, State, TemplateSortCol, export_ui, panels};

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
    let nav_pill = |key: &'static str,
                    label: String,
                    active: bool,
                    accent: Rgba8,
                    soft: Rgba8,
                    warm_idle: bool| {
        let fill = if active {
            rgba(soft)
        } else if warm_idle {
            with_alpha(accent, if s.dark { 0.14 } else { 0.10 })
        } else {
            Color::TRANSPARENT
        };
        let border = if active {
            with_alpha(accent, if s.dark { 0.85 } else { 0.65 })
        } else if warm_idle {
            with_alpha(accent, if s.dark { 0.50 } else { 0.42 })
        } else {
            Color::TRANSPARENT
        };
        let fg = if active {
            rgba(p.ink)
        } else if warm_idle {
            rgba(accent)
        } else {
            rgba(p.ink2)
        };
        el().key(key)
            .role("button")
            .label(label.as_str())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(23.0)
            .px(if compact { 7.5 } else { 9.5 })
            .center()
            .radius(999.0)
            .fill(fill)
            .border(1.0, border)
            .hover_fill(if active { rgba(soft) } else { rgba(p.panel) })
            .child(text(label).font(TY_LABEL).color(fg).truncate())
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
        .gap(if compact { 3.0 } else { 5.0 })
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(
            nav_pill(
                "nav-sec-summary",
                summary_label,
                is_summary,
                p.sea,
                p.sea_soft,
                false,
            )
            .on_press(move |s: &mut State| {
                s.navigate_crumb_in_pane(pane, WorkspaceRoute::Overview);
            }),
        )
        .child(
            nav_pill(
                "nav-sec-arch",
                arch_label,
                is_arch,
                p.sea,
                p.sea_soft,
                false,
            )
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Architecture, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_pill(
                "nav-sec-templates",
                format!("Templates ({tpl_count})"),
                is_templates,
                p.sea,
                p.sea_soft,
                false,
            )
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Templates, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_pill(
                "nav-sec-issues",
                format!("Issues ({cause_count})"),
                is_issues,
                issues_accent,
                issues_soft,
                has_critical || has_warning,
            )
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Issues, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_pill(
                "nav-sec-outliers",
                "Outliers".to_owned(),
                is_outliers,
                p.sea,
                p.sea_soft,
                false,
            )
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Outliers, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_pill(
                "nav-sec-signals",
                signals_label,
                is_signals,
                p.sea,
                p.sea_soft,
                false,
            )
            .on_press(move |s: &mut State| {
                s.open_hub_in_pane(pane, CrawlHub::Signals, None, OpenHint::ReplacePane);
            }),
        )
        .child(
            nav_pill(
                "nav-sec-ledger",
                format!("All URLs ({total_urls})"),
                is_ledger,
                p.gold,
                p.gold_soft,
                false,
            )
            .on_press(|s: &mut State| {
                s.open_scoped_ledger(None, None);
            }),
        );

    let bar_bg = with_alpha(p.sunk, if s.dark { 0.62 } else { 0.72 });
    let bar_border = with_alpha(p.line, if s.dark { 0.24 } else { 0.14 });

    row()
        .key("crawl-section-switcher")
        .w_full()
        .h(32.0)
        .px(14.0)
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

    let kpi_avg = kpi_card(
        "arch-kpi-avg-depth",
        "AVG CLICK DEPTH",
        format!("D{avg_depth:.1}"),
        format!("{} templates mapped", report.templates.len()),
        if avg_depth >= 3.5 {
            Some((p.warn, p.warn_soft))
        } else {
            Some((p.sea, p.sea_soft))
        },
        s.dark,
        p,
    );
    let kpi_deep = kpi_card(
        "arch-kpi-deep",
        "DEEP PAGES (D4+)",
        format!("{deep_d4_plus}"),
        format!("{deep_pct:.1}% of crawl"),
        if deep_d4_plus > 0 {
            Some((p.warn, p.warn_soft))
        } else {
            Some((p.good, p.good_soft))
        },
        s.dark,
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

    let shelf_sub = if shelf_total > unlinked_total {
        format!("{shelf_total} total on SHELF")
    } else {
        "sitemap-only / unlinked".to_owned()
    };
    let kpi_shelf = kpi_card(
        "arch-kpi-shelf",
        "SHELF / UNLINKED",
        format!("{unlinked_total}"),
        shelf_sub,
        if unlinked_total > 0 || shelf_total > 0 {
            Some((p.coral, p.coral_soft))
        } else {
            Some((p.good, p.good_soft))
        },
        s.dark,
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

    let kpi_reach = kpi_card(
        "arch-kpi-reachable",
        "REACHABLE D0..D3",
        format!("{reachable_0_3}"),
        format!("{reach_pct:.1}% within 3 clicks"),
        if reach_pct >= 80.0 || total_pages == 0 {
            Some((p.good, p.good_soft))
        } else {
            Some((p.warn, p.warn_soft))
        },
        s.dark,
        p,
    );

    let kpi_strip = if vp.width >= 780.0 {
        row()
            .key("arch-kpi-strip")
            .w_full()
            .gap(10.0)
            .child(kpi_avg)
            .child(kpi_deep)
            .child(kpi_shelf)
            .child(kpi_reach)
    } else {
        col()
            .key("arch-kpi-strip")
            .w_full()
            .gap(8.0)
            .child(row().w_full().gap(8.0).child(kpi_avg).child(kpi_deep))
            .child(row().w_full().gap(8.0).child(kpi_shelf).child(kpi_reach))
    };

    // Interactive Template x Click Depth Matrix Card
    let max_cell_count = report
        .templates
        .iter()
        .flat_map(|t| t.depth_cells.iter().map(|c| c.total))
        .max()
        .unwrap_or(1)
        .max(1) as f32;

    let compact_cols = vp.width < 820.0;
    let cell_w = if compact_cols { 44.0 } else { 58.0 };
    let show_avg_col = vp.width >= 680.0;

    let mut matrix_header = table_header_row("arch-matrix-header", p).child(
        el().grow(1.6)
            .shrink()
            .min_w(96.0)
            .pl(4.0)
            .child(
                text("TEMPLATE")
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted))
                    .truncate(),
            ),
    );

    for (d, lbl) in DEPTH_LABELS.iter().enumerate() {
        let is_selected_col = s.hub_arch_depth == Some(d);
        let is_shelf = d == 5;
        let lbl_str = *lbl;
        matrix_header = matrix_header.child(
            el().key(format!("arch-col-hdr-{d}"))
                .role("button")
                .label(format!("Filter column {lbl_str}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w(cell_w)
                .h(22.0)
                .center()
                .radius(5.0)
                .fill(if is_selected_col {
                    rgba(p.sea_soft)
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if is_selected_col {
                        rgba(p.sea)
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .hover_fill(rgba(p.panel))
                .on_press(move |s: &mut State| {
                    let next = if s.hub_arch_depth == Some(d) {
                        None
                    } else {
                        Some(d)
                    };
                    s.set_hub_arch_filter(next, s.hub_arch_template.clone());
                })
                .child(
                    text(lbl_str)
                        .font(TY_EYEBROW)
                        .color(if is_selected_col {
                            rgba(p.sea)
                        } else if is_shelf && shelf_total > 0 {
                            rgba(p.coral)
                        } else {
                            rgba(p.muted)
                        }),
                ),
        );
    }

    matrix_header = matrix_header.child(
        el().w(54.0)
            .center()
            .child(text("TOTAL").font(TY_EYEBROW).color(rgba(p.muted))),
    );
    if show_avg_col {
        matrix_header = matrix_header.child(
            el().w(66.0)
                .center()
                .child(text("AVG DEPTH").font(TY_EYEBROW).color(rgba(p.muted))),
        );
    }

    let mut matrix_rows = col().w_full().gap(2.0);
    if report.templates.is_empty() {
        matrix_rows = matrix_rows.child(empty_state_card(
            "arch-matrix-empty",
            "No templates mapped yet.",
            "Run a crawl to populate the Template x Click Depth matrix.",
            false,
            p,
        ));
    } else {
        let divider = with_alpha(p.line_soft, 0.35);
        for (tidx, tpl) in report.templates.iter().enumerate() {
            if tidx > 0 {
                matrix_rows = matrix_rows.child(el().w_full().h(1.0).fill(divider));
            }
            let dot_rgb = template_palette_rgba8(tidx, tpl.is_param_trap, s.dark, p);
            let tpl_selected = s.hub_arch_template.as_deref() == Some(tpl.id.as_str());
            let tid_cutaway = tpl.id.clone();
            let tid_total = tpl.id.clone();

            let mut row_el = row()
                .key(format!("arch-matrix-row-{tidx}"))
                .w_full()
                .h(30.0)
                .px(10.0)
                .gap(8.0)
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
                        .h(26.0)
                        .px(4.0)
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
                        .w(cell_w)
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
                el().key(format!("arch-tpl-total-{tidx}"))
                    .role("button")
                    .label(format!("Filter all depths for {}", tpl.label))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w(54.0)
                    .h(24.0)
                    .center()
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
                    el().w(66.0)
                        .center()
                        .child(text(format!("D{:.1}", tpl.avg_depth)).font(TY_MONO_SM).color(avg_c)),
                );
            }

            matrix_rows = matrix_rows.child(row_el);
        }
    }

    let matrix_scroll_h = ((report.templates.len() as f32 * 33.0) + 6.0).clamp(58.0, 210.0);
    let matrix_card = card_col("hub-arch-matrix-card", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(calm_heading("Click Depth Matrix (Template x Depth)", p))
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(if vp.width >= 1060.0 {
                            text("Click any depth header or cell to drill in")
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted))
                        } else {
                            el().size(1.0, 1.0)
                        })
                        .child(export_ui::chart_export_bar(
                            "exp-arch-depth",
                            ChartExportKind::ClickDepth,
                            p,
                        )),
                ),
        )
        .child(matrix_header)
        .child(vscroll_keyed(
            matrix_rows.w_full().h(matrix_scroll_h),
            pane_scroll_key("hub-arch-matrix-scroll", pane),
            p,
        ));

    // Filtered Depth URLs Explorer Card
    let filter_heading = match (s.hub_arch_depth, s.hub_arch_template.as_deref()) {
        (None, None) => format!("All Depths ({} URLs)", s.hub_arch_pages.len()),
        (Some(d), None) => format!(
            "{} · All Templates ({} URLs)",
            DEPTH_LABELS.get(d).copied().unwrap_or("Depth"),
            s.hub_arch_pages.len()
        ),
        (None, Some(tpl)) => format!("All Depths · {tpl} ({} URLs)", s.hub_arch_pages.len()),
        (Some(d), Some(tpl)) => format!(
            "{} · {tpl} ({} URLs)",
            DEPTH_LABELS.get(d).copied().unwrap_or("Depth"),
            s.hub_arch_pages.len()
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
            el().key("arch-active-tpl-chip")
                .role("button")
                .label("Clear template filter")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(23.0)
                .px(8.5)
                .center()
                .radius(999.0)
                .fill(rgba(p.gold_soft))
                .border(1.0, rgba(p.gold))
                .on_press(|s: &mut State| {
                    s.set_hub_arch_filter(s.hub_arch_depth, None);
                })
                .child(
                    text(format!("Template: {tpl} x"))
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink))
                        .max_w(160.0)
                        .truncate(),
                ),
        );
    }

    let show_tpl_col = vp.width >= 820.0;
    let show_words_col = vp.width >= 720.0;

    let mut urls_hdr = table_header_row("arch-urls-header", p)
        .child(text("STATUS").font(TY_EYEBROW).color(rgba(p.muted)).w(68.0))
        .child(
            text("URL")
                .font(TY_EYEBROW)
                .color(rgba(p.muted))
                .grow(1.8)
                .shrink()
                .min_w(110.0),
        );
    if show_tpl_col {
        urls_hdr = urls_hdr.child(text("TEMPLATE").font(TY_EYEBROW).color(rgba(p.muted)).w(130.0));
    }
    urls_hdr = urls_hdr
        .child(text("DEPTH").font(TY_EYEBROW).color(rgba(p.muted)).w(58.0))
        .child(text("TTFB").font(TY_EYEBROW).color(rgba(p.muted)).w(62.0));
    if show_words_col {
        urls_hdr = urls_hdr.child(text("WORDS").font(TY_EYEBROW).color(rgba(p.muted)).w(58.0));
    }
    urls_hdr = urls_hdr.child(text("ISSUES").font(TY_EYEBROW).color(rgba(p.muted)).w(62.0));

    let mut url_rows = col().w_full().gap(2.0);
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
    } else {
        let divider = with_alpha(p.line_soft, 0.35);
        for (idx, page) in s.hub_arch_pages.iter().enumerate() {
            if idx > 0 {
                url_rows = url_rows.child(el().w_full().h(1.0).fill(divider));
            }
            url_rows = url_rows.child(arch_url_row(
                s,
                idx,
                page,
                show_tpl_col,
                show_words_col,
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

    let urls_export = export_ui::chart_export_bar(
        "exp-arch-urls",
        ChartExportKind::DepthBucketPages {
            depth_bucket: s.hub_arch_depth,
            template_id: s.hub_arch_template.clone(),
        },
        p,
    );

    let stacked_outer = vp.height < 740.0 || vp.width < 760.0;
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
        .child(quick_pills)
        .child(urls_hdr)
        .child(urls_list_el);

    if !stacked_outer {
        urls_card = urls_card.grow(1.0).shrink().min_h(0.0);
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

fn arch_url_row(
    s: &State,
    idx: usize,
    page: &SamplePageSummary,
    show_tpl_col: bool,
    show_words_col: bool,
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

    let mut r = row()
        .key(format!("arch-url-row-{idx}"))
        .role("button")
        .label(format!("Inspect page {short_path}"))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .hover_fill(rgba(p.sunk))
        .on_press(move |s: &mut State| {
            s.open_page_in_pane(pane, pid, OpenHint::Auto);
        })
        .child(el().w(68.0).child(status_badge(
            page.status_code,
            page.redirect_hops,
            p,
        )))
        .child(
            text(short_path)
                .font(TY_MONO)
                .color(rgba(p.ink))
                .grow(1.8)
                .shrink()
                .min_w(110.0)
                .truncate(),
        );

    if show_tpl_col {
        r = r.child(
            el().w(130.0).child(
                el().px(6.0)
                    .py(1.5)
                    .radius(4.0)
                    .fill(rgba(p.sunk))
                    .border(1.0, with_alpha(p.line_soft, 0.55))
                    .child(
                        text(tpl_label)
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink2))
                            .truncate(),
                    ),
            ),
        );
    }

    r = r
        .child(el().w(58.0).child(depth_badge(
            &depth_lbl,
            is_shelf,
            page.depth >= 4,
            p,
        )))
        .child(
            text(format!("{}ms", page.response_time_ms))
                .font(TY_MONO_SM)
                .color(ttfb_color)
                .w(62.0),
        );

    if show_words_col {
        r = r.child(
            text(format!("{}w", page.word_count))
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w(58.0),
        );
    }

    r.child(text(iss_txt).font(TY_MONO_SM).color(iss_color).w(62.0))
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

    let kpi_n = kpi_card(
        "tpl-kpi-count",
        "DISCOVERED TEMPLATES",
        format!("{tpl_count}"),
        format!("{total_pages} crawled URLs"),
        Some((p.sea, p.sea_soft)),
        s.dark,
        p,
    );
    let kpi_largest = kpi_card(
        "tpl-kpi-largest",
        "LARGEST TEMPLATE",
        largest_val,
        largest_sub,
        None,
        s.dark,
        p,
    );
    let kpi_schema = kpi_card(
        "tpl-kpi-schema",
        "AVG SCHEMA COVERAGE",
        format!("{avg_schema:.0}%"),
        "weighted across templates".to_owned(),
        if avg_schema >= 75.0 {
            Some((p.good, p.good_soft))
        } else if avg_schema >= 35.0 {
            Some((p.sea, p.sea_soft))
        } else {
            Some((p.warn, p.warn_soft))
        },
        s.dark,
        p,
    );
    let kpi_crit = kpi_card(
        "tpl-kpi-crit",
        "WITH CRITICAL ISSUES",
        format!("{crit_tpls}"),
        format!("{warn_tpls} with warnings"),
        if crit_tpls > 0 {
            Some((p.coral, p.coral_soft))
        } else {
            Some((p.good, p.good_soft))
        },
        s.dark,
        p,
    );

    let kpis = if vp.width >= 780.0 {
        row()
            .w_full()
            .gap(10.0)
            .child(kpi_n)
            .child(kpi_largest)
            .child(kpi_schema)
            .child(kpi_crit)
    } else {
        col()
            .w_full()
            .gap(8.0)
            .child(row().w_full().gap(8.0).child(kpi_n).child(kpi_largest))
            .child(row().w_full().gap(8.0).child(kpi_schema).child(kpi_crit))
    };

    let header_card = card_col("hub-templates-header", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(calm_heading("Templates Directory", p))
                .child(export_ui::chart_export_bar(
                    "exp-hub-templates",
                    ChartExportKind::Templates,
                    p,
                )),
        )
        .child(kpis);

    // Sort templates preserving original index for consistent color dots
    let mut sorted: Vec<(usize, &TemplateColumn)> = templates.iter().enumerate().collect();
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

    let show_words = vp.width >= 820.0;
    let show_schema = vp.width >= 660.0;
    let show_micro_bars = vp.width >= 1060.0;
    let show_cutaway_cue = vp.width >= 760.0;
    let pages_w = if vp.width < 720.0 { 76.0 } else { 96.0 };
    let issues_w = if vp.width < 720.0 { 74.0 } else { 88.0 };

    let sort_hdr = |key: &'static str, lbl: &'static str, col_id: TemplateSortCol, width: f32| {
        let active = s.hub_templates_sort == col_id;
        let display = if active {
            format!("{lbl} {}", if s.hub_templates_desc { "v" } else { "^" })
        } else {
            lbl.to_owned()
        };
        el().key(key)
            .role("button")
            .label(format!("Sort templates by {lbl}"))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w(width)
            .h(22.0)
            .center_y()
            .px(4.0)
            .radius(4.0)
            .fill(if active {
                rgba(p.sea_soft)
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(rgba(p.panel))
            .on_press(move |s: &mut State| s.set_hub_templates_sort(col_id))
            .child(
                text(display)
                    .font(TY_EYEBROW)
                    .color(if active { rgba(p.sea) } else { rgba(p.muted) }),
            )
    };

    let mut tbl_hdr = table_header_row("hub-templates-table-header", p)
        .child(
            text("TEMPLATE")
                .font(TY_EYEBROW)
                .color(rgba(p.muted))
                .grow(1.5)
                .shrink()
                .min_w(100.0),
        )
        .child(sort_hdr("tpl-sort-pages", "PAGES", TemplateSortCol::Pages, pages_w))
        .child(sort_hdr("tpl-sort-depth", "DEPTH", TemplateSortCol::Depth, 60.0))
        .child(sort_hdr("tpl-sort-ttfb", "TTFB", TemplateSortCol::Ttfb, 64.0));

    if show_words {
        tbl_hdr = tbl_hdr.child(sort_hdr(
            "tpl-sort-words",
            "WORDS",
            TemplateSortCol::Words,
            66.0,
        ));
    }

    if show_schema {
        tbl_hdr = tbl_hdr.child(sort_hdr(
            "tpl-sort-schema",
            if show_micro_bars {
                "SCHEMA / ALT / TITLE"
            } else {
                "SCHEMA"
            },
            TemplateSortCol::Schema,
            if show_micro_bars { 196.0 } else { 76.0 },
        ));
    }

    tbl_hdr = tbl_hdr
        .child(sort_hdr("tpl-sort-issues", "ISSUES", TemplateSortCol::Issues, issues_w))
        .child(sort_hdr("tpl-sort-health", "HEALTH", TemplateSortCol::Health, 64.0));

    if show_cutaway_cue {
        tbl_hdr = tbl_hdr.child(el().w(72.0));
    }

    let mut rows_col = col().w_full().gap(2.0);
    if sorted.is_empty() {
        rows_col = rows_col.child(empty_state_card(
            "hub-templates-empty",
            "No URL templates discovered.",
            "Crawl a site to automatically cluster URLs into structural templates.",
            false,
            p,
        ));
    } else {
        let divider = with_alpha(p.line_soft, 0.35);
        for (idx, (orig_idx, tpl)) in sorted.into_iter().enumerate() {
            if idx > 0 {
                rows_col = rows_col.child(el().w_full().h(1.0).fill(divider));
            }
            let tid = tpl.id.clone();
            let dot_rgb = template_palette_rgba8(orig_idx, tpl.is_param_trap, s.dark, p);
            let health = template_health_score(tpl);
            let (h_fg, h_bg) = health_tone_colors(health, p);

            let mut name_col = col()
                .grow(1.5)
                .shrink()
                .min_w(100.0)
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

            let contract_cell = if show_micro_bars {
                row()
                    .w(196.0)
                    .gap(6.0)
                    .center_y()
                    .child(micro_pct_bar("Sch", tpl.contract.schema_ok_pct, p))
                    .child(micro_pct_bar("Alt", tpl.contract.alt_text_ok_pct, p))
                    .child(micro_pct_bar("Ttl", tpl.contract.title_ok_pct, p))
            } else {
                el().w(76.0)
                    .child(micro_pct_bar("Sch", tpl.contract.schema_ok_pct, p))
            };

            let mut r = row()
                .key(format!("hub-tpl-row-{idx}"))
                .role("button")
                .label(format!("Open template cutaway for {}", tpl.label))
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
                )
                .child(
                    text(format!("D{:.1}", tpl.avg_depth))
                        .font(TY_MONO_SM)
                        .color(if tpl.avg_depth >= 3.5 {
                            rgba(p.warn)
                        } else {
                            rgba(p.ink2)
                        })
                        .w(60.0),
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
                        .w(64.0),
                );

            if show_words {
                r = r.child(
                    text(format!("{}w", tpl.avg_word_count))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .w(66.0),
                );
            }

            if show_schema {
                r = r.child(contract_cell);
            }

            r = r
                .child(el().w(issues_w).child(issues_pill))
                .child(el().w(64.0).child(small_tag(
                    format!("{health:.0}%"),
                    h_fg,
                    h_bg,
                )));

            if show_cutaway_cue {
                r = r.child(
                    el().w(72.0).center_y().child(
                        text("Cutaway ->")
                            .font(TY_MONO_SM)
                            .color(rgba(p.sea)),
                    ),
                );
            }

            rows_col = rows_col.child(r);
        }
    }

    let table_card = card_col("hub-templates-table-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(180.0)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(tbl_hdr)
        .child(vscroll_keyed(
            rows_col.w_full().grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("hub-templates-scroll", pane),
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
                    lbl: String,
                    target: Option<IssueSeverity>,
                    accent: Rgba8,
                    soft: Rgba8| {
        pill(
            key,
            &lbl,
            s.hub_issues_severity == target,
            accent,
            soft,
            p,
        )
        .h(24.0)
        .px(9.0)
        .on_press(move |s: &mut State| {
            s.hub_issues_severity = target;
        })
    };

    let filter_bar = card_col("hub-issues-toolbar", s.dark, p)
        .w_full()
        .px(vp.card_pad())
        .py(10.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(sev_pill(
                            "issues-filter-all",
                            format!("All ({total_causes})"),
                            None,
                            p.sea,
                            p.sea_soft,
                        ))
                        .child(sev_pill(
                            "issues-filter-critical",
                            format!("Critical ({crit_n})"),
                            Some(IssueSeverity::Critical),
                            p.coral,
                            p.coral_soft,
                        ))
                        .child(sev_pill(
                            "issues-filter-warning",
                            format!("Warning ({warn_n})"),
                            Some(IssueSeverity::Warning),
                            p.warn,
                            p.warn_soft,
                        ))
                        .child(sev_pill(
                            "issues-filter-info",
                            format!("Info ({info_n})"),
                            Some(IssueSeverity::Info),
                            p.sea,
                            p.sea_soft,
                        )),
                )
                .child(export_ui::chart_export_bar(
                    "exp-hub-causes",
                    ChartExportKind::RootCauses,
                    p,
                )),
        )
        .child(
            text(format!(
                "{total_causes} folded root causes covering {total_symptoms} page-level symptoms across {} templates",
                s.sounding.templates.len()
            ))
            .font(TY_MONO_SM)
            .color(rgba(p.muted))
            .truncate(),
        );

    let filtered: Vec<&RootCause> = all_causes
        .iter()
        .filter(|c| s.hub_issues_severity.is_none_or(|sev| c.severity == sev))
        .collect();

    let selected: Option<&RootCause> = s
        .selected_cause_id
        .as_deref()
        .or(focus)
        .and_then(|id| filtered.iter().copied().find(|c| c.id == id))
        .or_else(|| filtered.first().copied());

    // Left Column: Ranked Root Causes List
    let mut cause_list = col().w_full().gap(6.0);
    if filtered.is_empty() {
        cause_list = cause_list.child(empty_state_card_with_mascot(
            "hub-issues-empty",
            "Zero root causes match this severity filter.",
            "Switch to All severities or review the Site X-Ray contract on the right.",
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
                (rgba(p.sunk), with_alpha(p.line_soft, 0.55))
            };

            let mut top_badges = row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(
                            el().px(5.5)
                                .py(1.5)
                                .radius(4.0)
                                .fill(rgba(p.panel))
                                .border(1.0, with_alpha(p.line_soft, 0.7))
                                .child(
                                    text(format!("#{}", cause.rank))
                                        .font(TY_MONO_SM)
                                        .color(rgba(p.ink)),
                                ),
                        )
                        .child(small_tag(sev_txt.to_owned(), sev_fg, sev_bg))
                        .child(if cause.is_regression {
                            small_tag("REGRESSION".to_owned(), p.coral, p.coral_soft)
                        } else {
                            el().size(1.0, 1.0)
                        }),
                );

            if cause.gsc_clicks_at_risk > 0 {
                top_badges = top_badges.child(small_tag(
                    format!("{} clk", cause.gsc_clicks_at_risk),
                    p.sea,
                    p.sea_soft,
                ));
            }

            cause_list = cause_list.child(
                col()
                    .key(format!("hub-cause-card-{}", cause.rank))
                    .role("button")
                    .label(cause.title.as_str())
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .padding(10.0)
                    .gap(5.0)
                    .radius(8.0)
                    .fill(bg)
                    .border(if is_sel { 1.5 } else { 1.0 }, border_c)
                    .hover_fill(if is_sel {
                        rgba(p.sea_soft)
                    } else {
                        rgba(p.panel)
                    })
                    .on_press(move |s: &mut State| s.select_cause(cid.clone()))
                    .child(top_badges)
                    .child(
                        text(cause.title.clone())
                            .font(TY_CARD_TITLE)
                            .color(rgba(p.ink))
                            .w_full()
                            .wrap(),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .justify_between()
                            .child(
                                el().px(6.0)
                                    .py(1.5)
                                    .radius(4.0)
                                    .fill(rgba(p.panel))
                                    .border(1.0, with_alpha(p.line_soft, 0.5))
                                    .child(
                                        text(cause.template_id.clone())
                                            .font(TY_MONO_SM)
                                            .color(rgba(p.ink2))
                                            .truncate(),
                                    ),
                            )
                            .child(
                                text(format!(
                                    "{} {} · {:.0}%",
                                    cause.affected_urls,
                                    if cause.affected_urls == 1 { "URL" } else { "URLs" },
                                    cause.affected_pct_of_template
                                ))
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted)),
                            ),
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
        .child(small_tag(sev_txt.to_owned(), sev_fg, sev_bg))
        .child(small_tag(cause.template_id.clone(), p.sea, p.sea_soft))
        .child(small_tag(
            human_issue_label(&cause.issue_code),
            p.ink2,
            p.sunk,
        ));
    if cause.is_regression {
        header_badges =
            header_badges.child(small_tag("NEW REGRESSION".to_owned(), p.coral, p.coral_soft));
    }

    let blast_text = if cause.gsc_clicks_at_risk > 0 {
        format!(
            "{} affected URLs ({:.0}% of {}) · {} 28-day GSC clicks at risk",
            cause.affected_urls,
            cause.affected_pct_of_template,
            cause.template_id,
            cause.gsc_clicks_at_risk
        )
    } else {
        format!(
            "{} affected URLs ({:.0}% of {})",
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

    let ledger_btn = action_button(
        "hub-issue-ledger-btn",
        "Open All Affected in Ledger",
        false,
        p,
    )
    .h(28.0)
    .on_press(move |s: &mut State| {
        s.open_scoped_ledger(tpl_scope.clone(), Some(code_l.clone()));
    });

    let ticket_btn = action_button("hub-issue-copy-ticket-btn", "Copy Fix Ticket", false, p)
        .h(28.0)
        .on_press(move |s: &mut State| {
            s.copy_artifact("Fix ticket Markdown copied.", ticket_md.clone());
        });

    let actions = if vp.width >= 1240.0 {
        let mut r = row()
            .key("hub-issue-actions")
            .w_full()
            .gap(6.0)
            .center_y()
            .child(verify_btn)
            .child(ledger_btn);
        if !is_sitewide {
            r = r.child(
                action_button("hub-issue-cutaway-btn", "Open Template Cutaway", false, p)
                    .h(28.0)
                    .on_press(move |s: &mut State| {
                        s.open_template_in_pane(pane, tid_cutaway.clone(), OpenHint::Auto);
                    }),
            );
        }
        r.child(ticket_btn)
    } else {
        let mut row2 = row().w_full().gap(6.0).center_y();
        if !is_sitewide {
            row2 = row2.child(
                action_button("hub-issue-cutaway-btn", "Open Template Cutaway", false, p)
                    .h(28.0)
                    .grow(1.0)
                    .on_press(move |s: &mut State| {
                        s.open_template_in_pane(pane, tid_cutaway.clone(), OpenHint::Auto);
                    }),
            );
        }
        row2 = row2.child(ticket_btn.grow(1.0));
        col()
            .key("hub-issue-actions")
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(verify_btn.grow(1.0))
                    .child(ledger_btn.grow(1.0)),
            )
            .child(row2)
    };

    let mut out = col()
        .key("hub-issue-xray-body")
        .w_full()
        .gap(12.0)
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(header_badges)
                .child(
                    text(cause.title.clone())
                        .font(TY_PAGE_TITLE)
                        .color(rgba(p.ink))
                        .w_full()
                        .wrap(),
                )
                .child(
                    text(blast_text)
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .w_full()
                        .wrap(),
                ),
        )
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
        format!("SITE CONTRACT X-RAY · All {} templates", s.sounding.templates.len())
    } else {
        format!("TEMPLATE CONTRACT X-RAY · {}", cause.template_id)
    };
    out = out.child(contract_readout_box(
        "hub-issue-contract-box",
        &xray_heading,
        contract,
        vp.width >= 1120.0,
        s.dark,
        p,
    ));

    // Full proof_lines evidence box
    if !cause.proof_lines.is_empty() {
        let mut proof_col = col()
            .key("hub-issue-proof-box")
            .w_full()
            .padding(11.0)
            .gap(5.0)
            .radius(9.0)
            .fill(rgba(p.sunk))
            .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
            .child(
                text("PROOF & DIAGNOSTIC EVIDENCE")
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted)),
            );
        for (idx, line) in cause.proof_lines.iter().enumerate() {
            proof_col = proof_col.child(
                row()
                    .key(format!("hub-proof-line-{idx}"))
                    .w_full()
                    .gap(7.0)
                    .child(text("·").font(TY_MONO).color(rgba(p.sea)))
                    .child(
                        text(line.clone())
                            .font(TY_BODY)
                            .color(rgba(p.ink2))
                            .grow(1.0)
                            .shrink()
                            .wrap(),
                    ),
            );
        }
        out = out.child(proof_col);
    }

    // Clickable sample_urls / sample_page_ids list
    if !cause.sample_urls.is_empty() || !cause.sample_page_ids.is_empty() {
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
                    .center_y()
                    .justify_between()
                    .child(
                        text("SAMPLE AFFECTED URLS (click to inspect Page Detail)")
                            .font(TY_EYEBROW)
                            .color(rgba(p.muted)),
                    )
                    .child(
                        text(format!("{} samples", cause.sample_urls.len().max(cause.sample_page_ids.len())))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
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
                    .child(text("Inspect ->").font(TY_MONO_SM).color(rgba(p.sea))),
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
                        text(if ticket_expanded {
                            "Hide ^"
                        } else {
                            "Expand v"
                        })
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea)),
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
    let left_meters = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(4.0)
        .child(contract_meter("hub-m-title", "<title>", c.title_ok_pct, p))
        .child(contract_meter("hub-m-h1", "<h1>", c.h1_ok_pct, p))
        .child(contract_meter(
            "hub-m-canon",
            "<canonical>",
            c.canonical_ok_pct,
            p,
        ))
        .child(contract_meter(
            "hub-m-index",
            "Indexable",
            c.indexable_ok_pct,
            p,
        ));
    let right_meters = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(4.0)
        .child(contract_meter("hub-m-meta", "Meta desc", c.meta_desc_ok_pct, p))
        .child(contract_meter("hub-m-schema", "Schema", c.schema_ok_pct, p))
        .child(contract_meter("hub-m-alt", "Images alt", c.alt_text_ok_pct, p))
        .child(contract_meter("hub-m-fast", "Fast TTFB", c.fast_ok_pct, p));

    let meters_body = if two_col {
        row()
            .w_full()
            .gap(16.0)
            .child(left_meters)
            .child(right_meters)
    } else {
        col().w_full().gap(4.0).child(left_meters).child(right_meters)
    };

    col()
        .key(key)
        .w_full()
        .padding(11.0)
        .gap(8.0)
        .radius(9.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line, if dark { 0.24 } else { 0.14 }))
        .child(text(title).font(TY_EYEBROW).color(rgba(p.muted)))
        .child(meters_body)
}

// =============================================================================
// Hub D: Outliers & Triage Hub
// =============================================================================

fn render_outliers_hub(s: &State, p: InkwakePalette, vp: ViewportLayout, pane: PaneSlot) -> El {
    let mode = s.hub_outliers_mode;
    let shown = s.hub_outliers_rows.len();
    let total = s.hub_outliers_total;

    let export_kind = match mode {
        OutliersHubMode::Slow => ChartExportKind::OutliersSlow,
        OutliersHubMode::Deep => ChartExportKind::OutliersDeep,
        OutliersHubMode::Broken
        | OutliersHubMode::Redirects
        | OutliersHubMode::Thin
        | OutliersHubMode::MissingAlt => ChartExportKind::OutliersIssues,
    };

    let mode_tab = |key: &'static str,
                    lbl: String,
                    target: OutliersHubMode,
                    accent: Rgba8,
                    soft: Rgba8| {
        pill(key, &lbl, mode == target, accent, soft, p)
            .h(25.0)
            .px(9.5)
            .on_press(move |s: &mut State| s.set_hub_outliers_mode(target))
    };

    let broken_cnt = s.sounding.verdict.status_4xx_5xx;
    let redir_cnt = s.sounding.verdict.status_3xx;
    let thin_cnt = s.sounding.word_breakdown.thin_under_300;

    let broken_lbl = if broken_cnt > 0 {
        format!("Broken 4xx/5xx ({broken_cnt})")
    } else {
        "Broken 4xx/5xx".to_owned()
    };
    let redir_lbl = if redir_cnt > 0 {
        format!("3xx Redirects ({redir_cnt})")
    } else {
        "3xx Redirects".to_owned()
    };
    let thin_lbl = if thin_cnt > 0 {
        format!("Thin (<300w) ({thin_cnt})")
    } else {
        "Thin (<300w)".to_owned()
    };

    let mode_desc = match mode {
        OutliersHubMode::Slow => {
            "Highest server response time (TTFB) first. Pages >= 400ms shown (or slowest overall when the origin is fast)."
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

    let tabs_strip = if vp.width >= 820.0 {
        row()
            .key("outliers-mode-tabs")
            .w_full()
            .gap(6.0)
            .center_y()
            .child(mode_tab(
                "outliers-mode-slow",
                "Slow TTFB".to_owned(),
                OutliersHubMode::Slow,
                p.warn,
                p.warn_soft,
            ))
            .child(mode_tab(
                "outliers-mode-deep",
                "Deepest / D4+".to_owned(),
                OutliersHubMode::Deep,
                p.sea,
                p.sea_soft,
            ))
            .child(mode_tab(
                "outliers-mode-broken",
                broken_lbl,
                OutliersHubMode::Broken,
                p.coral,
                p.coral_soft,
            ))
            .child(mode_tab(
                "outliers-mode-redirects",
                redir_lbl,
                OutliersHubMode::Redirects,
                p.warn,
                p.warn_soft,
            ))
            .child(mode_tab(
                "outliers-mode-thin",
                thin_lbl,
                OutliersHubMode::Thin,
                p.warn,
                p.warn_soft,
            ))
            .child(mode_tab(
                "outliers-mode-alt",
                "Missing Alt".to_owned(),
                OutliersHubMode::MissingAlt,
                p.sea,
                p.sea_soft,
            ))
    } else {
        col()
            .key("outliers-mode-tabs")
            .w_full()
            .gap(5.0)
            .child(
                row()
                    .gap(5.0)
                    .child(mode_tab(
                        "outliers-mode-slow",
                        "Slow TTFB".to_owned(),
                        OutliersHubMode::Slow,
                        p.warn,
                        p.warn_soft,
                    ))
                    .child(mode_tab(
                        "outliers-mode-deep",
                        "Deepest / D4+".to_owned(),
                        OutliersHubMode::Deep,
                        p.sea,
                        p.sea_soft,
                    ))
                    .child(mode_tab(
                        "outliers-mode-broken",
                        broken_lbl,
                        OutliersHubMode::Broken,
                        p.coral,
                        p.coral_soft,
                    )),
            )
            .child(
                row()
                    .gap(5.0)
                    .child(mode_tab(
                        "outliers-mode-redirects",
                        redir_lbl,
                        OutliersHubMode::Redirects,
                        p.warn,
                        p.warn_soft,
                    ))
                    .child(mode_tab(
                        "outliers-mode-thin",
                        thin_lbl,
                        OutliersHubMode::Thin,
                        p.warn,
                        p.warn_soft,
                    ))
                    .child(mode_tab(
                        "outliers-mode-alt",
                        "Missing Alt".to_owned(),
                        OutliersHubMode::MissingAlt,
                        p.sea,
                        p.sea_soft,
                    )),
            )
    };

    let header_card = card_col("hub-outliers-header", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(calm_heading("Outliers & Triage Queue", p))
                        .child(small_tag(
                            format!("Showing {shown} of {total} URLs"),
                            p.ink2,
                            p.sunk,
                        )),
                )
                .child(export_ui::chart_export_bar(
                    "exp-hub-outliers",
                    export_kind,
                    p,
                )),
        )
        .child(tabs_strip)
        .child(
            text(mode_desc)
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        );

    let show_words = vp.width >= 720.0;
    let mut tbl_hdr = table_header_row("hub-outliers-table-header", p)
        .child(text("STATUS").font(TY_EYEBROW).color(rgba(p.muted)).w(72.0))
        .child(
            text("URL & TITLE")
                .font(TY_EYEBROW)
                .color(rgba(p.muted))
                .grow(2.2)
                .shrink()
                .min_w(130.0),
        )
        .child(text("DEPTH").font(TY_EYEBROW).color(rgba(p.muted)).w(58.0))
        .child(text("TTFB").font(TY_EYEBROW).color(rgba(p.muted)).w(74.0));
    if show_words {
        tbl_hdr = tbl_hdr.child(text("WORDS").font(TY_EYEBROW).color(rgba(p.muted)).w(68.0));
    }
    tbl_hdr = tbl_hdr.child(text("ISSUES").font(TY_EYEBROW).color(rgba(p.muted)).w(78.0));

    let mut rows_col = col().w_full().gap(2.0);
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
    } else {
        let divider = with_alpha(p.line_soft, 0.35);
        for (idx, row_item) in s.hub_outliers_rows.iter().enumerate() {
            if idx > 0 {
                rows_col = rows_col.child(el().w_full().h(1.0).fill(divider));
            }
            rows_col = rows_col.child(outlier_triage_row(
                idx,
                row_item,
                mode,
                show_words,
                pane,
                p,
            ));
        }
    }

    let table_card = card_col("hub-outliers-table-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(180.0)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(tbl_hdr)
        .child(vscroll_keyed(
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

fn outlier_triage_row(
    idx: usize,
    item: &PageRow,
    mode: OutliersHubMode,
    show_words: bool,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let pid = item.id;
    let short_path = short_url_path(&item.url);
    let sub_title = if item.redirect_hops > 0 && item.final_url != item.url {
        format!("-> {}", short_url_path(&item.final_url))
    } else {
        item.title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or("(no title)")
            .to_owned()
    };
    let sub_color = if item.redirect_hops > 0 && item.final_url != item.url {
        rgba(p.warn)
    } else {
        rgba(p.muted)
    };

    let ttfb_color = if item.response_time_ms >= 800 {
        rgba(p.coral)
    } else if item.response_time_ms >= 400 || mode == OutliersHubMode::Slow {
        rgba(p.warn)
    } else {
        rgba(p.ink2)
    };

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
        small_tag("OK".to_owned(), p.good, p.good_soft)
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
        .child(el().w(72.0).child(status_badge(
            item.status_code,
            item.redirect_hops,
            p,
        )))
        .child(
            col()
                .grow(2.2)
                .shrink()
                .min_w(130.0)
                .gap(1.5)
                .child(
                    text(short_path)
                        .font(TY_MONO)
                        .color(rgba(p.ink))
                        .truncate(),
                )
                .child(text(sub_title).font(TY_MONO_SM).color(sub_color).truncate()),
        )
        .child(el().w(58.0).child(depth_badge(
            &format!("D{}", item.depth),
            item.status_code >= 400,
            item.depth >= 4,
            p,
        )))
        .child(
            text(format!("{}ms", item.response_time_ms))
                .font(TY_MONO_SM)
                .color(ttfb_color)
                .w(74.0),
        );

    if show_words {
        r = r.child(
            text(format!("{}w", item.word_count))
                .font(TY_MONO_SM)
                .color(words_color)
                .w(68.0),
        );
    }

    r.child(el().w(78.0).child(issues_pill))
}

// =============================================================================
// Hub E: Performance & Link Graph Hub
// =============================================================================

fn render_signals_hub(s: &State, p: InkwakePalette, vp: ViewportLayout, pane: PaneSlot) -> El {
    let report = &s.sounding;
    let lat = &report.latency_histogram;
    let lat_total: usize = lat.buckets.iter().sum();
    let lat_max = lat.buckets.iter().copied().max().unwrap_or(1).max(1) as f32;
    let lat_denom = lat_total.max(1) as f32;
    let bucket_colors = [p.good, p.sea, p.sea, p.warn, p.coral];

    // Left Top Card: TTFB Latency Distribution
    let mut lat_bars = col().w_full().gap(6.0);
    for (i, &cnt) in lat.buckets.iter().enumerate() {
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
                .h(20.0)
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
                        .h(10.0)
                        .radius(4.0)
                        .fill(rgba(p.sunk))
                        .border(1.0, with_alpha(p.line_soft, 0.45))
                        .child(el().grow(bar_frac).h_full().radius(3.0).fill(fill_c))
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

    // Compact per-template TTFB comparison
    let mut slowest_tpls: Vec<&TemplateColumn> = report.templates.iter().collect();
    slowest_tpls.sort_by_key(|t| std::cmp::Reverse(t.avg_response_ms));
    let mut tpl_ttfb_list = col().w_full().gap(3.0);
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
                .px(7.0)
                .py(3.5)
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
                    text(format!("{}ms avg", tpl.avg_response_ms))
                        .font(TY_MONO_SM)
                        .color(if tpl.avg_response_ms >= 800 {
                            rgba(p.coral)
                        } else if tpl.avg_response_ms >= 400 {
                            rgba(p.warn)
                        } else {
                            rgba(p.sea)
                        }),
                ),
        );
    }

    let inline_signal_badges = vp.width >= 1220.0;
    let p50_badge = small_tag(format!("p50 {}ms", lat.p50_ms), p.sea, p.sea_soft);
    let p95_badge = small_tag(
        format!("p95 {}ms", lat.p95_ms),
        if lat.p95_ms >= 800 { p.coral } else { p.warn },
        if lat.p95_ms >= 800 {
            p.coral_soft
        } else {
            p.warn_soft
        },
    );

    let mut ttfb_card = card_col("hub-signals-ttfb-card", s.dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(vp.card_pad())
        .gap(9.0);

    if inline_signal_badges {
        ttfb_card = ttfb_card.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(calm_heading("TTFB Latency Distribution", p))
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(p50_badge)
                        .child(p95_badge)
                        .child(export_ui::chart_export_bar(
                            "exp-hub-ttfb",
                            ChartExportKind::LatencyHistogram,
                            p,
                        )),
                ),
        );
    } else {
        ttfb_card = ttfb_card
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .justify_between()
                    .child(calm_heading("TTFB Latency Distribution", p))
                    .child(export_ui::chart_export_bar(
                        "exp-hub-ttfb",
                        ChartExportKind::LatencyHistogram,
                        p,
                    )),
            )
            .child(row().gap(6.0).center_y().child(p50_badge).child(p95_badge));
    }

    let ttfb_card = ttfb_card
        .child(lat_bars)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text("PER-TEMPLATE AVG TTFB")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted)),
                )
                .child(
                    el().key("signals-inspect-slowest")
                        .role("button")
                        .label("Inspect slowest pages in Outliers")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .px(8.0)
                        .py(3.0)
                        .radius(5.0)
                        .fill(rgba(p.warn_soft))
                        .border(1.0, with_alpha(p.warn, 0.55))
                        .hover_fill(rgba(p.gold_soft))
                        .on_press(move |s: &mut State| {
                            s.open_hub_in_pane(
                                pane,
                                CrawlHub::Outliers,
                                Some("slow".to_owned()),
                                OpenHint::ReplacePane,
                            );
                        })
                        .child(
                            text("Inspect Slowest ->")
                                .font(TY_MONO_SM)
                                .color(rgba(p.warn)),
                        ),
                ),
        )
        .child(tpl_ttfb_list);

    // Right Top Card: Content Depth Breakdown
    let wb = &report.word_breakdown;
    let w_total = wb.thin_under_300 + wb.standard_300_1000 + wb.long_over_1000;
    let w_denom = w_total.max(1) as f32;

    let mut stacked_word_bar = row()
        .w_full()
        .h(12.0)
        .radius(6.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line_soft, 0.45));
    if wb.thin_under_300 > 0 {
        stacked_word_bar = stacked_word_bar.child(
            el().grow(wb.thin_under_300 as f32 / w_denom)
                .h_full()
                .fill(rgba(p.warn)),
        );
    }
    if wb.standard_300_1000 > 0 {
        stacked_word_bar = stacked_word_bar.child(
            el().grow(wb.standard_300_1000 as f32 / w_denom)
                .h_full()
                .fill(rgba(p.sea)),
        );
    }
    if wb.long_over_1000 > 0 {
        stacked_word_bar = stacked_word_bar.child(
            el().grow(wb.long_over_1000 as f32 / w_denom)
                .h_full()
                .fill(rgba(p.good)),
        );
    }

    let word_buckets = [
        ("Thin (<300w)", wb.thin_under_300, p.warn),
        ("Standard (300-1000w)", wb.standard_300_1000, p.sea),
        ("Long (1000w+)", wb.long_over_1000, p.good),
    ];
    let mut word_rows = col().w_full().gap(6.0);
    for (idx, (lbl, cnt, accent)) in word_buckets.into_iter().enumerate() {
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

    let mut word_tpls: Vec<&TemplateColumn> = report.templates.iter().collect();
    word_tpls.sort_by_key(|t| t.avg_word_count);
    let mut tpl_words_list = col().w_full().gap(3.0);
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
                .px(7.0)
                .py(3.5)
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
                    text(format!("{}w avg", tpl.avg_word_count))
                        .font(TY_MONO_SM)
                        .color(if tpl.avg_word_count < 300 {
                            rgba(p.warn)
                        } else {
                            rgba(p.good)
                        }),
                ),
        );
    }

    let median_badge = small_tag(format!("median {}w", wb.median_words), p.sea, p.sea_soft);
    let mut words_card = card_col("hub-signals-words-card", s.dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(vp.card_pad())
        .gap(9.0);

    if inline_signal_badges {
        words_card = words_card.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(calm_heading("Content Depth Breakdown", p))
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(median_badge)
                        .child(export_ui::chart_export_bar(
                            "exp-hub-words",
                            ChartExportKind::ContentDepth,
                            p,
                        )),
                ),
        );
    } else {
        words_card = words_card
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .justify_between()
                    .child(calm_heading("Content Depth Breakdown", p))
                    .child(export_ui::chart_export_bar(
                        "exp-hub-words",
                        ChartExportKind::ContentDepth,
                        p,
                    )),
            )
            .child(row().gap(6.0).center_y().child(median_badge));
    }

    let words_card = words_card
        .child(stacked_word_bar)
        .child(word_rows)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text("PER-TEMPLATE AVG WORD COUNT")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted)),
                )
                .child(
                    el().key("signals-inspect-thin")
                        .role("button")
                        .label("Inspect thin pages in Outliers")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .px(8.0)
                        .py(3.0)
                        .radius(5.0)
                        .fill(rgba(p.warn_soft))
                        .border(1.0, with_alpha(p.warn, 0.55))
                        .hover_fill(rgba(p.gold_soft))
                        .on_press(move |s: &mut State| {
                            s.open_hub_in_pane(
                                pane,
                                CrawlHub::Outliers,
                                Some("thin".to_owned()),
                                OpenHint::ReplacePane,
                            );
                        })
                        .child(
                            text("Inspect Thin Pages ->")
                                .font(TY_MONO_SM)
                                .color(rgba(p.warn)),
                        ),
                ),
        )
        .child(tpl_words_list);

    // Bottom 2-Column Link Corridors Explorer
    let active_corridor: Option<(String, String)> = s
        .hub_signals_corridor
        .clone()
        .or_else(|| {
            report
                .corridors
                .first()
                .map(|c| (c.from_template.clone(), c.to_template.clone()))
        });

    let mut corridors_col = col().w_full().gap(4.0);
    if report.corridors.is_empty() {
        corridors_col = corridors_col.child(empty_state_card(
            "hub-corridors-empty",
            "No template link corridors recorded.",
            "Crawl internal links across templates to map internal link flows.",
            false,
            p,
        ));
    } else {
        for (idx, cor) in report.corridors.iter().enumerate() {
            let is_active = active_corridor
                .as_ref()
                .is_some_and(|(f, t)| f == &cor.from_template && t == &cor.to_template);
            let from_c = cor.from_template.clone();
            let to_c = cor.to_template.clone();
            let anchor_preview = if cor.sample_anchor.trim().is_empty() {
                "(no anchor text)".to_owned()
            } else {
                format!("Anchor: \"{}\"", cor.sample_anchor.trim())
            };

            corridors_col = corridors_col.child(
                col()
                    .key(format!("signals-corridor-row-{idx}"))
                    .role("button")
                    .label(format!(
                        "Inspect links from {} to {}",
                        cor.from_template, cor.to_template
                    ))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(9.0)
                    .py(7.0)
                    .gap(3.0)
                    .radius(7.0)
                    .fill(if is_active {
                        rgba(p.sea_soft)
                    } else {
                        rgba(p.sunk)
                    })
                    .border(
                        if is_active { 1.5 } else { 1.0 },
                        if is_active {
                            rgba(p.sea)
                        } else {
                            with_alpha(p.line_soft, 0.45)
                        },
                    )
                    .hover_fill(if is_active {
                        rgba(p.sea_soft)
                    } else {
                        rgba(p.panel)
                    })
                    .on_press(move |s: &mut State| {
                        s.select_hub_corridor(from_c.clone(), to_c.clone());
                    })
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .justify_between()
                            .child(
                                text(format!("{} -> {}", cor.from_template, cor.to_template))
                                    .font(TY_MONO)
                                    .color(rgba(p.ink))
                                    .grow(1.0)
                                    .shrink()
                                    .truncate(),
                            )
                            .child(
                                row()
                                    .gap(5.0)
                                    .center_y()
                                    .child(if cor.has_redirects {
                                        small_tag("3xx".to_owned(), p.warn, p.warn_soft)
                                    } else {
                                        el().size(1.0, 1.0)
                                    })
                                    .child(
                                        text(format!("{} links", cor.link_count))
                                            .font(TY_MONO_SM)
                                            .color(rgba(p.sea)),
                                    ),
                            ),
                    )
                    .child(
                        text(anchor_preview)
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .truncate(),
                    ),
            );
        }
    }

    let (cor_from, cor_to) = active_corridor
        .clone()
        .unwrap_or_else(|| (String::new(), String::new()));
    let links_title = if !cor_from.is_empty() && !cor_to.is_empty() {
        format!(
            "{cor_from} -> {cor_to} · {} sample links",
            s.hub_signals_corridor_links.len()
        )
    } else {
        "Corridor Links Drill-Down".to_owned()
    };

    let links_hdr = table_header_row("signals-links-header", p)
        .child(text("STATUS").font(TY_EYEBROW).color(rgba(p.muted)).w(76.0))
        .child(
            text("SOURCE -> TARGET & ANCHOR")
                .font(TY_EYEBROW)
                .color(rgba(p.muted))
                .grow(1.0)
                .shrink()
                .min_w(120.0),
        )
        .child(
            text("PLACEMENT")
                .font(TY_EYEBROW)
                .color(rgba(p.muted))
                .w(108.0),
        );

    let mut links_col = col().w_full().gap(2.0);
    if s.hub_signals_corridor_links.is_empty() {
        links_col = links_col.child(empty_state_card(
            "hub-corridor-links-empty",
            "No corridor links loaded for this pair.",
            "Select a template corridor on the left to inspect its live source -> target links.",
            false,
            p,
        ));
    } else {
        let divider = with_alpha(p.line_soft, 0.35);
        for (idx, lnk) in s.hub_signals_corridor_links.iter().enumerate() {
            if idx > 0 {
                links_col = links_col.child(el().w_full().h(1.0).fill(divider));
            }
            let src_pid = lnk.source_page_id;
            let tgt_pid = lnk.target_page_id;
            let primary_pid = tgt_pid.unwrap_or(src_pid);
            let src_short = short_url_path(&lnk.source_url);
            let tgt_short = short_url_path(&lnk.target_url);
            let anchor_lbl = if lnk.anchor_text.trim().is_empty() {
                "Anchor: (empty)".to_owned()
            } else {
                format!("Anchor: \"{}\"", lnk.anchor_text.trim())
            };

            let placement_pill = if lnk.in_boilerplate_landmark {
                small_tag("Nav".to_owned(), p.muted, p.sunk)
            } else {
                small_tag("Editorial".to_owned(), p.good, p.good_soft)
            };

            let mut right_slot = row().w(108.0).gap(5.0).center_y().child(placement_pill);
            if tgt_pid.is_some() {
                right_slot = right_slot.child(
                    el().key(format!("signals-link-src-{idx}"))
                        .role("button")
                        .label(format!("Open source page {src_short}"))
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .px(5.5)
                        .py(2.0)
                        .radius(4.0)
                        .fill(rgba(p.sunk))
                        .border(1.0, with_alpha(p.line_soft, 0.6))
                        .hover_fill(rgba(p.sea_soft))
                        .on_press(move |s: &mut State| {
                            s.open_page_in_pane(pane, src_pid, OpenHint::Auto);
                        })
                        .child(text("Src").font(TY_MONO_SM).color(rgba(p.sea))),
                );
            }

            links_col = links_col.child(
                row()
                    .key(format!("signals-link-row-{idx}"))
                    .w_full()
                    .min_h(40.0)
                    .px(10.0)
                    .py(4.0)
                    .gap(8.0)
                    .center_y()
                    .radius(6.0)
                    .hover_fill(rgba(p.sunk))
                    .child(
                        row()
                            .key(format!("signals-link-open-{idx}"))
                            .role("button")
                            .label(format!("Inspect link {src_short} -> {tgt_short}"))
                            .focusable(true)
                            .cursor(Cursor::Pointer)
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .gap(8.0)
                            .center_y()
                            .on_press(move |s: &mut State| {
                                s.open_page_in_pane(pane, primary_pid, OpenHint::Auto);
                            })
                            .child(el().w(76.0).child(link_status_badge(
                                Some(&lnk.target_status),
                                p,
                            )))
                            .child(
                                col()
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(110.0)
                                    .gap(1.5)
                                    .child(
                                        text(format!("{src_short} -> {tgt_short}"))
                                            .font(TY_MONO_SM)
                                            .color(rgba(p.ink))
                                            .truncate(),
                                    )
                                    .child(
                                        text(anchor_lbl)
                                            .font(TY_MONO_SM)
                                            .color(rgba(p.muted))
                                            .truncate(),
                                    ),
                            ),
                    )
                    .child(right_slot),
            );
        }
    }

    let desktop_split_layout = vp.width >= 980.0 && vp.height >= 680.0;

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

    let mut corridors_card = card_col("hub-signals-corridors-card", s.dark, p)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(
                    row()
                        .gap(7.0)
                        .center_y()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(calm_heading("Template Link Corridors", p))
                        .child(small_tag(
                            format!("{} edges", report.corridors.len()),
                            p.ink2,
                            p.sunk,
                        )),
                )
                .child(export_ui::chart_export_bar(
                    "exp-hub-corridors",
                    ChartExportKind::LinkCorridors,
                    p,
                )),
        )
        .child(corridors_scroll);

    let mut links_card = card_col("hub-signals-corridor-links-card", s.dark, p)
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(calm_heading(links_title, p))
                .child(export_ui::chart_export_bar(
                    "exp-hub-corridor-links",
                    ChartExportKind::CorridorLinks {
                        from_template: cor_from,
                        to_template: cor_to,
                    },
                    p,
                )),
        )
        .child(links_hdr)
        .child(links_scroll);

    let top_row = if vp.width >= 960.0 {
        row()
            .key("hub-signals-top-row")
            .w_full()
            .gap(10.0)
            .child(ttfb_card)
            .child(words_card)
    } else {
        col()
            .key("hub-signals-top-row")
            .w_full()
            .gap(10.0)
            .child(ttfb_card.w_full())
            .child(words_card.w_full())
    };

    if desktop_split_layout {
        corridors_card = corridors_card.grow(0.95).shrink().min_w(260.0).h_full().min_h(0.0);
        links_card = links_card.grow(1.35).shrink().min_w(0.0).h_full().min_h(0.0);
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(10.0)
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
            corridors_card = corridors_card.grow(0.95).shrink().min_w(260.0);
            links_card = links_card.grow(1.35).shrink().min_w(0.0);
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

fn kpi_card(
    key: &'static str,
    eyebrow: &'static str,
    value: String,
    sub: String,
    tone: Option<(Rgba8, Rgba8)>,
    dark: bool,
    p: InkwakePalette,
) -> El {
    let val_color = tone.map(|(fg, _)| rgba(fg)).unwrap_or_else(|| rgba(p.ink));
    let mut card = card_col(key, dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(13.0)
        .py(10.0)
        .gap(3.0)
        .child(text(eyebrow).font(TY_EYEBROW).color(rgba(p.muted)).truncate())
        .child(text(value).font(TY_KPI_VAL).color(val_color).truncate())
        .child(text(sub).font(TY_MONO_SM).color(rgba(p.muted)).truncate());

    if let Some((fg, bg)) = tone {
        card = card
            .fill(with_alpha(bg, if dark { 0.42 } else { 0.48 }))
            .border(1.0, with_alpha(fg, if dark { 0.42 } else { 0.30 }));
    }
    card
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

fn depth_badge(label: &str, is_shelf: bool, is_deep: bool, p: InkwakePalette) -> El {
    let (fg, bg) = if is_shelf {
        (p.coral, p.coral_soft)
    } else if is_deep {
        (p.warn, p.warn_soft)
    } else {
        (p.sea, p.sea_soft)
    };
    small_tag(label.to_owned(), fg, bg)
}

fn small_tag(label: String, fg: Rgba8, bg: Rgba8) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(5.0)
        .fill(rgba(bg))
        .border(1.0, with_alpha(fg, 0.55))
        .child(text(label).font(TY_MONO_SM).color(rgba(fg)).truncate())
}

fn severity_style(sev: IssueSeverity, p: InkwakePalette) -> (Rgba8, Rgba8, &'static str) {
    match sev {
        IssueSeverity::Critical => (p.coral, p.coral_soft, "CRITICAL"),
        IssueSeverity::Warning => (p.warn, p.warn_soft, "WARNING"),
        IssueSeverity::Info => (p.sea, p.sea_soft, "INFO"),
    }
}

fn template_health_score(tpl: &TemplateColumn) -> f32 {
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

fn health_tone_colors(score: f32, p: InkwakePalette) -> (Rgba8, Rgba8) {
    if score >= 85.0 {
        (p.good, p.good_soft)
    } else if score >= 60.0 {
        (p.warn, p.warn_soft)
    } else {
        (p.coral, p.coral_soft)
    }
}

fn micro_pct_bar(label: &'static str, pct: f32, p: InkwakePalette) -> El {
    let clamped = pct.clamp(0.0, 100.0);
    let tone = if clamped >= 90.0 {
        rgba(p.good)
    } else if clamped >= 60.0 {
        rgba(p.warn)
    } else {
        rgba(p.coral)
    };
    let fill_g = (clamped / 100.0).max(0.04);
    let empty_g = (1.0 - clamped / 100.0).max(0.0);

    col()
        .w(60.0)
        .gap(2.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .child(text(label).font(TY_MONO_SM).color(rgba(p.muted)))
                .child(text(format!("{clamped:.0}%")).font(TY_MONO_SM).color(tone)),
        )
        .child(
            row()
                .w_full()
                .h(4.0)
                .radius(2.0)
                .fill(with_alpha(p.line_soft, 0.45))
                .child(el().grow(fill_g).h_full().radius(2.0).fill(tone))
                .child(el().grow(empty_g).h_full()),
        )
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
