use crawl_app_api::{
    ChartExportKind, ExportFormat, InkwakePalette, PaneSlot, ReportTarget, TableViewSpec,
    WorkspaceRoute, short_host_label, short_url_path,
};
use rune::{Color, Cursor, El, col, el, row, spacer, text};

use crate::State;
use crate::mascot::{self, GeniusSlotId, GeniusState};
use crate::theme::{
    TY_CARD_TITLE, TY_EYEBROW, TY_LABEL, TY_MONO_SM, ViewportLayout, action_button,
    brand_emblem_tile, hard_shadow, ink_shadow_color, is_dark_palette, pill, rgba, vscroll_keyed,
    with_alpha,
};

/// Compact segmented per-chart / per-table export capsule (`CSV | XLSX | TXT`) designed
/// for card headers without crowding titles.
#[cfg_attr(not(test), allow(dead_code))]
pub fn chart_export_bar(key_prefix: &'static str, kind: ChartExportKind, p: InkwakePalette) -> El {
    chart_export_bar_filtered(key_prefix, kind, TableViewSpec::default(), p)
}

/// Filter-aware segmented per-table export capsule (`CSV | XLSX | TXT`) that passes the active
/// `TableViewSpec` (sort, column filters, quick search, and view scope) to `export_chart_filtered`,
/// lighting up subtly when filters are active so it is clear exported rows are filtered and carry
/// a `"Filters Applied"` provenance sheet.
pub fn chart_export_bar_filtered(
    key_prefix: &'static str,
    kind: ChartExportKind,
    view: TableViewSpec,
    p: InkwakePalette,
) -> El {
    let is_filtered = view.has_user_controls();
    let dark = is_dark_palette(p);
    let divider = || el().w(1.0).h(12.0).fill(with_alpha(p.line_soft, 0.45));

    let segment = |suffix: &'static str, fmt: ExportFormat| {
        let kind_owned = kind.clone();
        let view_owned = view.clone();
        let aria_label = if is_filtered {
            format!(
                "Export filtered {} as {} (with Filters Applied sheet)",
                kind.display_label(),
                fmt.label()
            )
        } else {
            format!("Export {} as {}", kind.display_label(), fmt.label())
        };
        el().key(format!("{key_prefix}-{suffix}"))
            .role("button")
            .label(aria_label)
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .h_full()
            .px(7.0)
            .center()
            .hover_fill(rgba(p.sea_soft))
            .on_press(move |s: &mut State| {
                s.trigger_filtered_chart_export(kind_owned.clone(), view_owned.clone(), fmt);
            })
            .child(
                text(fmt.label())
                    .font(TY_MONO_SM)
                    .color(if is_filtered { rgba(p.sea) } else { rgba(p.ink2) }),
            )
    };

    let mut capsule = row()
        .key(format!("{key_prefix}-export-bar"))
        .h(22.0)
        .center_y()
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(if is_filtered {
            with_alpha(p.sea_soft, if dark { 0.45 } else { 0.50 })
        } else {
            rgba(p.sunk)
        })
        .border(
            1.0,
            if is_filtered {
                with_alpha(p.sea, if dark { 0.80 } else { 0.60 })
            } else {
                with_alpha(p.line_soft, 0.32)
            },
        );
    if is_filtered {
        capsule = capsule.child(
            el().pl(6.0)
                .pr(2.0)
                .center()
                .child(el().size(5.0, 5.0).radius(2.5).fill(rgba(p.sea))),
        );
    }
    capsule
        .child(segment("csv", ExportFormat::Csv))
        .child(divider())
        .child(segment("xlsx", ExportFormat::Xlsx))
        .child(divider())
        .child(segment("txt", ExportFormat::Txt))
}

/// Reusable trigger button that opens the Shareable Report Export Modal scoped to either
/// an explicit `ReportTarget` or the active workspace pane.
pub fn report_export_button(
    key: &'static str,
    label: &'static str,
    target: Option<ReportTarget>,
    p: InkwakePalette,
) -> El {
    action_button(key, label, false, p)
        .h(24.0)
        .px(9.0)
        .radius(7.0)
        .on_press(move |s: &mut State| match &target {
            Some(t) => s.open_export_report_modal(t.clone()),
            None => s.open_export_report_for_active_pane(),
        })
}

/// Interactive Shareable Report Export Modal (Scope, Output Format, Sections, Branding, Actions).
pub fn export_report_modal(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let dark = is_dark_palette(p);
    let compact = vp.is_compact();
    let modal_w = (vp.width - 32.0).clamp(300.0, 680.0);

    let subtitle = active_run_subtitle(s);
    let template_candidate = resolve_template_candidate(s);
    let page_candidate = resolve_page_candidate(s);
    let scope_summary = describe_active_scope(s);

    let is_site = matches!(s.export_report_req.target, ReportTarget::Site);
    let is_template = matches!(s.export_report_req.target, ReportTarget::Template { .. });
    let is_page = matches!(s.export_report_req.target, ReportTarget::Page { .. });

    // Header
    let export_state = if s.last_export_path.is_some() && !s.export_in_progress {
        GeniusState::Clear
    } else {
        GeniusState::Watching
    };
    let mut header_right = row().gap(8.0).center_y();
    if !compact
        && let Some((_, plate)) = mascot::slot_plate_if_enabled(
            s.show_mascot,
            GeniusSlotId::ExportDesk,
            export_state,
            dark,
            42.0,
        )
    {
        header_right = header_right.child(plate.key("mascot-export-desk"));
    }
    header_right = header_right.child(
        action_button("export-modal-close", "Close", false, p)
            .h(26.0)
            .px(10.0)
            .on_press(|s: &mut State| s.export_modal_open = false),
    );

    let header = row()
        .key("export-modal-header")
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(brand_emblem_tile(p))
                .child(
                    col()
                        .gap(2.0)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(
                            text("Export Shareable Report")
                                .font(TY_CARD_TITLE)
                                .color(rgba(p.ink))
                                .truncate(),
                        )
                        .child(
                            text(subtitle)
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted))
                                .truncate(),
                        ),
                ),
        )
        .child(header_right);

    // Section 1: Report Scope
    let site_pill = scope_pill("export-scope-site", "Full Site", is_site, true, dark, p)
        .on_press(|s: &mut State| {
            s.export_report_req.target = ReportTarget::Site;
        });

    let template_pill = match template_candidate {
        Some(tpl_id) => scope_pill(
            "export-scope-template",
            "Current Template",
            is_template,
            true,
            dark,
            p,
        )
        .on_press(move |s: &mut State| {
            s.export_report_req.target = ReportTarget::Template {
                template_id: tpl_id.clone(),
            };
        }),
        None => scope_pill(
            "export-scope-template",
            "Current Template",
            false,
            false,
            dark,
            p,
        ),
    };

    let page_pill = match page_candidate {
        Some(pid) => scope_pill("export-scope-page", "Current Page", is_page, true, dark, p)
            .on_press(move |s: &mut State| {
                s.export_report_req.target = ReportTarget::Page { page_id: pid };
            }),
        None => scope_pill("export-scope-page", "Current Page", false, false, dark, p),
    };

    let scope_section = col()
        .key("export-modal-sec-scope")
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(text("REPORT SCOPE").font(TY_EYEBROW).color(rgba(p.muted)))
                .child(
                    text(scope_summary)
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea))
                        .shrink()
                        .truncate(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(site_pill)
                .child(template_pill)
                .child(page_pill),
        );

    // Section 2: Output Format
    let html_card = format_card(
        "export-fmt-html",
        "Interactive HTML (.html)",
        "Single offline file · interactive SVG charts (filter series, click bars, counts vs %), CSV/SVG chart downloads, light & dark.",
        Some(("Recommended", p.good, p.good_soft)),
        ExportFormat::Html,
        s.export_report_format == ExportFormat::Html,
        dark,
        p,
    );

    let (pdf_desc, pdf_badge) = if s.pdf_available {
        (
            "Print-ready vector PDF via local Chromium (charts, tables, clean page breaks).",
            Some(("Chromium ready", p.good, p.good_soft)),
        )
    } else {
        (
            "Requires Chrome/Chromium on PATH (not detected; export HTML and print to PDF).",
            Some(("No Chrome", p.warn, p.warn_soft)),
        )
    };
    let pdf_card = format_card(
        "export-fmt-pdf",
        "PDF Report (.pdf)",
        pdf_desc,
        pdf_badge,
        ExportFormat::Pdf,
        s.export_report_format == ExportFormat::Pdf,
        dark,
        p,
    );

    let xlsx_card = format_card(
        "export-fmt-xlsx",
        "Excel Workbook (.xlsx)",
        "Multi-sheet typed workbook: KPIs, Click Depth, Templates, Root Causes, Corridors, URLs.",
        None,
        ExportFormat::Xlsx,
        s.export_report_format == ExportFormat::Xlsx,
        dark,
        p,
    );

    let txt_card = format_card(
        "export-fmt-txt",
        "Plain Text / MD (.txt)",
        "Aligned plain-text tables ready to paste into tickets, Slack, or email.",
        None,
        ExportFormat::Txt,
        s.export_report_format == ExportFormat::Txt,
        dark,
        p,
    );

    let primary_formats = if compact {
        col()
            .w_full()
            .gap(8.0)
            .child(html_card)
            .child(pdf_card)
            .child(xlsx_card)
            .child(txt_card)
    } else {
        col()
            .w_full()
            .gap(8.0)
            .child(row().w_full().gap(8.0).child(html_card).child(pdf_card))
            .child(row().w_full().gap(8.0).child(xlsx_card).child(txt_card))
    };

    let secondary_formats = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text("Raw data:").font(TY_MONO_SM).color(rgba(p.muted)))
        .child(
            pill(
                "export-fmt-csv",
                "Raw CSV (.csv)",
                s.export_report_format == ExportFormat::Csv,
                p.sea,
                p.sea_soft,
                p,
            )
            .h(24.0)
            .press_on_return()
            .on_press(|s: &mut State| s.export_report_format = ExportFormat::Csv),
        )
        .child(
            pill(
                "export-fmt-json",
                "Structured JSON (.json)",
                s.export_report_format == ExportFormat::Json,
                p.sea,
                p.sea_soft,
                p,
            )
            .h(24.0)
            .press_on_return()
            .on_press(|s: &mut State| s.export_report_format = ExportFormat::Json),
        );

    let format_section = col()
        .key("export-modal-sec-format")
        .w_full()
        .gap(6.0)
        .child(text("OUTPUT FORMAT").font(TY_EYEBROW).color(rgba(p.muted)))
        .child(primary_formats)
        .child(secondary_formats);

    // Section 3: Included Report Sections (Site scope only)
    let mut body = col()
        .key("export-modal-body")
        .w_full()
        .gap(12.0)
        .child(scope_section)
        .child(format_section);

    if is_site {
        let req = &s.export_report_req;
        let selected_count = usize::from(req.include_architecture)
            + usize::from(req.include_templates)
            + usize::from(req.include_issues)
            + usize::from(req.include_outliers)
            + usize::from(req.include_signals)
            + usize::from(req.include_urls_table);

        let sec_arch = section_toggle_chip(
            "export-sec-arch",
            "Click Depth & Architecture",
            req.include_architecture,
            dark,
            p,
            |s| s.export_report_req.include_architecture = !s.export_report_req.include_architecture,
        );
        let sec_tpl = section_toggle_chip(
            "export-sec-templates",
            "Templates Matrix",
            req.include_templates,
            dark,
            p,
            |s| s.export_report_req.include_templates = !s.export_report_req.include_templates,
        );
        let sec_issues = section_toggle_chip(
            "export-sec-issues",
            "Root Causes & Issues",
            req.include_issues,
            dark,
            p,
            |s| s.export_report_req.include_issues = !s.export_report_req.include_issues,
        );
        let sec_outliers = section_toggle_chip(
            "export-sec-outliers",
            "Outliers & Triage",
            req.include_outliers,
            dark,
            p,
            |s| s.export_report_req.include_outliers = !s.export_report_req.include_outliers,
        );
        let sec_signals = section_toggle_chip(
            "export-sec-signals",
            "TTFB & Link Corridors",
            req.include_signals,
            dark,
            p,
            |s| s.export_report_req.include_signals = !s.export_report_req.include_signals,
        );
        let sec_urls = section_toggle_chip(
            "export-sec-urls",
            "Cross-Filtered URLs Table",
            req.include_urls_table,
            dark,
            p,
            |s| s.export_report_req.include_urls_table = !s.export_report_req.include_urls_table,
        );

        let toggles_grid = if modal_w < 460.0 {
            col()
                .w_full()
                .gap(6.0)
                .child(sec_arch)
                .child(sec_tpl)
                .child(sec_issues)
                .child(sec_outliers)
                .child(sec_signals)
                .child(sec_urls)
        } else {
            col()
                .w_full()
                .gap(6.0)
                .child(row().w_full().gap(8.0).child(sec_arch).child(sec_tpl))
                .child(row().w_full().gap(8.0).child(sec_issues).child(sec_outliers))
                .child(row().w_full().gap(8.0).child(sec_signals).child(sec_urls))
        };

        body = body.child(
            col()
                .key("export-modal-sec-included")
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(8.0)
                        .child(
                            text("INCLUDED REPORT SECTIONS")
                                .font(TY_EYEBROW)
                                .color(rgba(p.muted)),
                        )
                        .child(
                            text(format!("{selected_count} of 6 included"))
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted)),
                        ),
                )
                .child(toggles_grid),
        );
    }

    // Section 4: Branding & Watermark Strip
    let wm_on = s.export_report_watermark;
    let wm_label = if wm_on {
        "[x] Small AnchorGenius watermark"
    } else {
        "[ ] Watermark off"
    };
    let branding_strip = col()
        .key("export-modal-sec-branding")
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(5.0)
        .radius(8.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line_soft, if dark { 0.34 } else { 0.42 }))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    text("BRANDING & FOOTER")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted)),
                )
                .child(
                    pill("export-toggle-watermark", wm_label, wm_on, p.sea, p.sea_soft, p)
                        .h(24.0)
                        .press_on_return()
                        .on_press(|s: &mut State| {
                            s.export_report_watermark = !s.export_report_watermark;
                        }),
                ),
        )
        .child(
            text("Footer badge: Generated with AnchorGenius Crawl · anchorgenius.com")
                .font(TY_MONO_SM)
                .color(if wm_on {
                    rgba(p.muted)
                } else {
                    with_alpha(p.muted, 0.50)
                })
                .w_full()
                .wrap(),
        );

    body = body.child(branding_strip);

    // Footer
    let submit_label = if s.export_in_progress {
        "Exporting...".to_owned()
    } else {
        format!("Export {} Report", s.export_report_format.label())
    };

    let mut footer_row = row().w_full().center_y().gap(8.0);
    if s.last_export_path.is_some() {
        footer_row = footer_row.child(
            action_button("export-open-last-btn", "Open Last Export ->", false, p)
                .h(28.0)
                .px(10.0)
                .on_press(|s: &mut State| s.open_last_export_externally()),
        );
    }
    footer_row = footer_row
        .child(spacer().key("export-footer-spacer"))
        .child(
            action_button("export-modal-cancel", "Cancel", false, p)
                .on_press(|s: &mut State| s.export_modal_open = false),
        )
        .child(
            action_button("export-modal-submit", &submit_label, true, p)
                .on_press(|s: &mut State| s.trigger_report_export()),
        );

    let footer = col()
        .key("export-modal-footer")
        .w_full()
        .gap(10.0)
        .child(
            el().w_full()
                .h(1.0)
                .fill(with_alpha(p.line_soft, if dark { 0.30 } else { 0.35 })),
        )
        .child(footer_row);

    let needs_scroll = vp.height < 640.0;
    let mut card = col()
        .key("export-report-modal")
        .role("dialog")
        .label("Export Shareable Report")
        .modal(true, |s: &mut State| s.export_modal_open = false)
        .w(modal_w)
        .padding(if compact { 14.0 } else { 18.0 })
        .gap(12.0)
        .radius(12.0)
        .fill(rgba(p.panel))
        .border(1.5, if dark { rgba(p.line) } else { rgba(p.ink) })
        .box_shadow(hard_shadow(4.0, 4.0, ink_shadow_color(dark, p)))
        .child(header);

    if needs_scroll {
        card = card
            .h((vp.height - 28.0).max(320.0))
            .child(vscroll_keyed(
                body.grow(1.0).shrink().min_h(0.0),
                "export-modal-scroll",
                p,
            ))
            .child(footer);
    } else {
        card = card.child(body).child(footer);
    }

    el().key("export-modal-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.52,
        })
        .child(card)
}

fn active_run_subtitle(s: &State) -> String {
    if let Some(run) = s.active_run() {
        let host = short_host_label(&run.start_url);
        let pages = if run.pages_crawled > 0 {
            run.pages_crawled
        } else {
            s.sounding.verdict.total_pages
        };
        format!("{host} · Run #{} · {pages} pages", run.id)
    } else if let Some(run_id) = s.active_run_id {
        let host = short_host_label(&s.url_input.text);
        format!(
            "{host} · Run #{run_id} · {} pages",
            s.sounding.verdict.total_pages
        )
    } else {
        "No crawl run active".to_owned()
    }
}

fn resolve_template_candidate(s: &State) -> Option<String> {
    if let ReportTarget::Template { template_id } = &s.export_report_req.target {
        return Some(template_id.clone());
    }
    s.workspace
        .focused_route()
        .template_id()
        .map(str::to_owned)
        .or_else(|| s.ledger_template_scope.clone())
        .or_else(|| s.sounding.templates.first().map(|t| t.id.clone()))
}

fn resolve_page_candidate(s: &State) -> Option<i64> {
    if let ReportTarget::Page { page_id } = s.export_report_req.target {
        return Some(page_id);
    }
    s.workspace
        .focused_route()
        .page_id()
        .or_else(|| {
            s.workspace
                .pane_route(PaneSlot::Primary)
                .and_then(WorkspaceRoute::page_id)
        })
        .or_else(|| {
            s.workspace
                .pane_route(PaneSlot::Secondary)
                .and_then(WorkspaceRoute::page_id)
        })
        .or(s.selected_page_id)
}

fn describe_active_scope(s: &State) -> String {
    match &s.export_report_req.target {
        ReportTarget::Site => {
            let pages = s.sounding.verdict.total_pages;
            let templates = s.sounding.templates.len();
            if pages > 0 {
                format!("{pages} pages · {templates} templates")
            } else {
                "Entire crawl run".to_owned()
            }
        }
        ReportTarget::Template { template_id } => format!("Template: {template_id}"),
        ReportTarget::Page { page_id } => {
            if let Some(cached) = s.page_cache.get(page_id) {
                format!("Page: {}", short_url_path(&cached.inspector.row.url))
            } else if let WorkspaceRoute::Page { url, .. } = s.workspace.focused_route() {
                format!("Page: {}", short_url_path(url))
            } else if let Some(row) = s.slice.rows.iter().find(|r| r.id == *page_id) {
                format!("Page: {}", short_url_path(&row.url))
            } else {
                format!("Page #{page_id}")
            }
        }
    }
}

fn scope_pill(
    key: &'static str,
    label: &str,
    active: bool,
    enabled: bool,
    dark: bool,
    p: InkwakePalette,
) -> El {
    if !enabled {
        return el()
            .key(key)
            .role("button")
            .label(label)
            .disabled(true)
            .focusable(false)
            .cursor(Cursor::Default)
            .h(26.0)
            .px(10.0)
            .center()
            .radius(999.0)
            .fill(Color::TRANSPARENT)
            .border(
                1.0,
                with_alpha(p.line_soft, if dark { 0.22 } else { 0.24 }),
            )
            .child(text(label).font(TY_LABEL).color(with_alpha(p.muted, 0.48)));
    }
    pill(key, label, active, p.sea, p.sea_soft, p).press_on_return()
}

#[allow(clippy::too_many_arguments)]
fn format_card(
    key: &'static str,
    title: &'static str,
    desc: &'static str,
    badge: Option<(&'static str, crawl_app_api::Rgba8, crawl_app_api::Rgba8)>,
    fmt: ExportFormat,
    active: bool,
    dark: bool,
    p: InkwakePalette,
) -> El {
    let mut top = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(6.0)
        .child(
            text(title)
                .font(TY_LABEL)
                .color(rgba(p.ink))
                .grow(1.0)
                .shrink()
                .truncate(),
        );

    if let Some((badge_text, fg, bg)) = badge {
        top = top.child(
            el().px(6.0)
                .py(1.5)
                .radius(999.0)
                .fill(rgba(bg))
                .border(1.0, with_alpha(fg, if dark { 0.72 } else { 0.55 }))
                .child(text(badge_text).font(TY_MONO_SM).color(rgba(fg))),
        );
    }

    col()
        .key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(10.0)
        .gap(4.0)
        .radius(8.0)
        .fill(if active {
            rgba(p.sea_soft)
        } else {
            rgba(p.sunk)
        })
        .border(
            if active { 1.5 } else { 1.0 },
            if active {
                rgba(p.sea)
            } else {
                with_alpha(p.line, if dark { 0.24 } else { 0.14 })
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            s.export_report_format = fmt;
        })
        .child(top)
        .child(
            text(desc)
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        )
}

fn section_toggle_chip(
    key: &'static str,
    label: &'static str,
    on: bool,
    dark: bool,
    p: InkwakePalette,
    handler: fn(&mut State),
) -> El {
    let chip_text = format!("{} {label}", if on { "[x]" } else { "[ ]" });
    let aria = format!("{label}: {}", if on { "included" } else { "excluded" });
    row()
        .key(key)
        .role("button")
        .label(aria)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(28.0)
        .px(10.0)
        .center_y()
        .radius(7.0)
        .fill(if on {
            rgba(p.sea_soft)
        } else {
            rgba(p.sunk)
        })
        .border(
            1.0,
            if on {
                with_alpha(p.sea, if dark { 0.85 } else { 0.65 })
            } else {
                with_alpha(p.line, if dark { 0.22 } else { 0.14 })
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .on_press(handler)
        .child(
            text(chip_text)
                .font(TY_LABEL)
                .color(if on { rgba(p.ink) } else { rgba(p.muted) })
                .grow(1.0)
                .shrink()
                .truncate(),
        )
}

#[cfg(test)]
mod tests {
    use crawl_app_api::{ChartExportKind, ExportFormat, InkwakePalette, ReportTarget};
    use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};

    use super::{chart_export_bar, report_export_button};
    use crate::State;

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt
            .find(key)
            .unwrap_or_else(|| panic!("expected element with key `{key}`"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    fn has_text(rt: &Runtime<State>, needle: &str) -> bool {
        rt.elements()
            .into_iter()
            .any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(needle)))
    }

    #[test]
    fn export_report_modal_controls_update_state_and_dismiss_cleanly() {
        let mut st = State::seeded_page_detail(false, true);
        st.open_export_report_modal(ReportTarget::Site);
        st.last_export_path = Some(std::path::PathBuf::from("/tmp/anchorgenius-report.html"));

        let mut rt = Runtime::new(
            st,
            crate::view,
            (1280.0, 820.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        assert!(rt.find("export-modal-backdrop").is_some());
        assert!(rt.find("export-report-modal").is_some());
        assert!(rt.find("export-modal-close").is_some());
        assert!(rt.find("export-open-last-btn").is_some());
        assert!(has_text(&rt, "Export Shareable Report"));
        assert!(has_text(&rt, "Export HTML Report"));
        assert!(has_text(&rt, "[x] Small AnchorGenius watermark"));
        assert!(has_text(
            &rt,
            "Footer badge: Generated with AnchorGenius Crawl · anchorgenius.com"
        ));

        // Clicking inside dialog background keeps modal open
        let (hx, hy) = rt.find("export-modal-header").expect("modal header");
        rt.pointer_down(hx, hy);
        rt.pointer_up(hx, hy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.export_modal_open);

        // Format switches update state and primary CTA label
        click(&mut rt, "export-fmt-pdf");
        assert_eq!(rt.state.export_report_format, ExportFormat::Pdf);
        assert!(has_text(&rt, "Export PDF Report"));

        click(&mut rt, "export-fmt-xlsx");
        assert_eq!(rt.state.export_report_format, ExportFormat::Xlsx);
        assert!(has_text(&rt, "Export XLSX Report"));

        click(&mut rt, "export-fmt-txt");
        assert_eq!(rt.state.export_report_format, ExportFormat::Txt);
        assert!(has_text(&rt, "Export TXT Report"));

        click(&mut rt, "export-fmt-csv");
        assert_eq!(rt.state.export_report_format, ExportFormat::Csv);
        assert!(has_text(&rt, "Export CSV Report"));

        click(&mut rt, "export-fmt-json");
        assert_eq!(rt.state.export_report_format, ExportFormat::Json);
        assert!(has_text(&rt, "Export JSON Report"));

        click(&mut rt, "export-fmt-html");
        assert_eq!(rt.state.export_report_format, ExportFormat::Html);

        // Section toggles flip every Site section flag
        click(&mut rt, "export-sec-arch");
        click(&mut rt, "export-sec-templates");
        click(&mut rt, "export-sec-issues");
        click(&mut rt, "export-sec-outliers");
        click(&mut rt, "export-sec-signals");
        click(&mut rt, "export-sec-urls");
        assert!(!rt.state.export_report_req.include_architecture);
        assert!(!rt.state.export_report_req.include_templates);
        assert!(!rt.state.export_report_req.include_issues);
        assert!(!rt.state.export_report_req.include_outliers);
        assert!(!rt.state.export_report_req.include_signals);
        assert!(!rt.state.export_report_req.include_urls_table);

        // Watermark toggle flips state and text
        click(&mut rt, "export-toggle-watermark");
        assert!(!rt.state.export_report_watermark);
        assert!(has_text(&rt, "[ ] Watermark off"));

        // Scope switches hide Site section checkboxes on Template/Page scopes
        click(&mut rt, "export-scope-template");
        assert!(matches!(
            rt.state.export_report_req.target,
            ReportTarget::Template { .. }
        ));
        assert!(rt.find("export-sec-arch").is_none());

        click(&mut rt, "export-scope-page");
        assert!(matches!(
            rt.state.export_report_req.target,
            ReportTarget::Page { .. }
        ));

        click(&mut rt, "export-scope-site");
        assert_eq!(rt.state.export_report_req.target, ReportTarget::Site);
        assert!(rt.find("export-sec-arch").is_some());

        // Clicking backdrop outside dialog dismisses modal
        rt.pointer_down(12.0, 12.0);
        rt.pointer_up(12.0, 12.0);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.export_modal_open);
    }

    #[test]
    fn export_report_modal_dismisses_on_close_cancel_and_escape_in_dark_compact_mode() {
        let mut st = State::seeded_sounding(true, false);
        st.open_export_report_modal(ReportTarget::Site);

        let mut rt = Runtime::new(
            st,
            crate::view,
            (460.0, 560.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("export-modal-scroll").is_some());
        assert!(rt.find("export-open-last-btn").is_none());

        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.export_modal_open);

        // Close button dismissal
        let mut st2 = State::seeded_sounding(true, false);
        st2.open_export_report_modal(ReportTarget::Site);
        let mut rt2 = Runtime::new(
            st2,
            crate::view,
            (1280.0, 820.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt2.frame(0.0);
        click(&mut rt2, "export-modal-close");
        assert!(!rt2.state.export_modal_open);

        // Cancel button dismissal
        let mut st3 = State::seeded_sounding(false, false);
        st3.open_export_report_modal(ReportTarget::Site);
        let mut rt3 = Runtime::new(
            st3,
            crate::view,
            (1280.0, 820.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt3.frame(0.0);
        click(&mut rt3, "export-modal-cancel");
        assert!(!rt3.state.export_modal_open);
    }

    #[test]
    fn chart_export_bar_and_report_export_button_wire_keys_and_actions() {
        fn harness_view(s: &State, _cx: &mut Cx<State>) -> El {
            let p = InkwakePalette::for_mode(s.dark);
            col()
                .w(420.0)
                .h(200.0)
                .padding(16.0)
                .gap(12.0)
                .child(chart_export_bar("depth", ChartExportKind::ClickDepth, p))
                .child(report_export_button(
                    "open-site-export",
                    "Export Report",
                    Some(ReportTarget::Site),
                    p,
                ))
                .child(report_export_button(
                    "open-active-export",
                    "Export Active",
                    None,
                    p,
                ))
        }

        let mut st = State::seeded_sounding(false, false);
        st.active_run_id = None;
        let mut rt = Runtime::new(
            st,
            harness_view,
            (420.0, 200.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        let els = rt.elements();
        let csv_el = els
            .iter()
            .find(|e| e.key.as_deref() == Some("depth-csv"))
            .expect("depth-csv button");
        assert_eq!(
            csv_el.label.as_deref(),
            Some("Export Click Depth Architecture as CSV")
        );
        assert!(els.iter().any(|e| e.key.as_deref() == Some("depth-xlsx")));
        assert!(els.iter().any(|e| e.key.as_deref() == Some("depth-txt")));

        // Pressing chart export without an active run safely logs a warning without opening OS dialog
        click(&mut rt, "depth-csv");
        assert!(!rt.state.export_picker_open);
        assert!(rt.state.status_line.contains("No crawl run open"));

        // Pressing report_export_button opens modal with requested target
        click(&mut rt, "open-site-export");
        assert!(rt.state.export_modal_open);
        assert_eq!(rt.state.export_report_req.target, ReportTarget::Site);
    }
}
