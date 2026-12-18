use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crawl_app_api::{
    CalloutEvidenceItem, ChangeDirection, ChartExportKind, CheckStatus, CloudConnectionState,
    ColumnFilter, ColumnFilterOp, ContentAnalysis, InkwakePalette, LinkStatusInfo, OpenHint,
    PageChangeItem, PageDigest, PageHistoryReport, PageInspectorData, PageRunDelta,
    PageRunSnapshot, PageSection, PaneSlot, PathHop, ReportTarget, Rgba8, SchemaDiff,
    SchemaDiffKind, SectionDiff, SectionDiffKind, StructuredDataAnalysis, VerdictTone,
    WorkspaceRoute, apply_table_view, format_relative_unix_ms, format_unix_ms_short,
    sheet_page_callouts, sheet_page_history, sheet_page_inlinks, sheet_page_outlinks,
    short_host_label, short_url_path,
};
use rune::shape::{LineCap, Shape};
use rune::{Color, Cursor, El, canvas_with, col, el, row, spacer, text};

use crate::content_view;
use crate::export_ui;
use crate::mascot::{self, GeniusSlotId, GeniusState};
use crate::panels;
use crate::schema_view;
use crate::table_ui;
use crate::theme::{
    LayoutTier, SCROLLBAR_GUTTER, TY_BODY, TY_CARD_TITLE, TY_EYEBROW, TY_HERO, TY_LABEL,
    TY_MONO_SM, TY_PAGE_TITLE, TY_SERP_TITLE, TY_URL_HERO, ViewportLayout, action_button,
    calm_heading, card_col, health_ring_gauge, hero_card_col, hero_pill, link_status_badge,
    pane_scroll_key, pill, rgba, section_heading, status_badge, vscroll_keyed, with_alpha,
};
use crate::{OutlinkFilter, State, UnlockIntent};

const fn pane_key_prefix(
    primary: &'static str,
    secondary: &'static str,
    pane: PaneSlot,
) -> &'static str {
    match pane {
        PaneSlot::Primary => primary,
        PaneSlot::Secondary => secondary,
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct OutlinkPulseCounts {
    ok: usize,
    redirects: usize,
    broken: usize,
    unchecked: usize,
}

fn outlink_pulse_counts(detail: &PageInspectorData) -> OutlinkPulseCounts {
    let mut c = OutlinkPulseCounts::default();
    for l in &detail.outlinks {
        match detail.status_for_url(&l.target_url) {
            Some(st) if st.is_broken() => c.broken += 1,
            Some(st) if st.is_redirect() => c.redirects += 1,
            Some(st) if st.is_known() => c.ok += 1,
            _ => c.unchecked += 1,
        }
    }
    c
}

fn outlink_sort_priority(status: Option<&LinkStatusInfo>) -> u8 {
    match status {
        Some(st) if st.is_broken() => 0,
        Some(st) if st.is_redirect() => 1,
        Some(st) if st.is_known() => 2,
        _ => 3,
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn display_host_crumb(url: &str) -> String {
    let stripped = url
        .find("://")
        .map(|i| &url[i + 3..])
        .unwrap_or(url)
        .trim_end_matches('/');
    stripped.replace('/', " > ")
}

fn title_h1_alignment(title: Option<&str>, h1: Option<&str>) -> (&'static str, bool) {
    let (Some(t), Some(h)) = (title, h1) else {
        return ("Missing title or H1", false);
    };
    let tokenize = |s: &str| -> HashSet<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .map(str::to_ascii_lowercase)
            .filter(|w| w.len() >= 3)
            .collect()
    };
    let ts = tokenize(t);
    let hs = tokenize(h);
    if ts.is_empty() || hs.is_empty() {
        return ("Short heading text", true);
    }
    let overlap = ts.intersection(&hs).count();
    let ratio = overlap as f32 / hs.len().min(ts.len()).max(1) as f32;
    if ratio >= 0.45 {
        ("Strong title / H1 match", true)
    } else if overlap > 0 {
        ("Partial title / H1 overlap", true)
    } else {
        ("Title and H1 diverge", false)
    }
}

fn check_colors(status: CheckStatus, p: InkwakePalette) -> (Color, Color, Color) {
    match status {
        CheckStatus::Pass => (rgba(p.good_soft), rgba(p.good), rgba(p.good)),
        CheckStatus::Warn => (rgba(p.warn_soft), rgba(p.warn), rgba(p.warn)),
        CheckStatus::Fail => (rgba(p.coral_soft), rgba(p.coral), rgba(p.coral)),
    }
}

fn stability_colors(label: &str, p: InkwakePalette) -> (Color, Color) {
    let lower = label.to_ascii_lowercase();
    if lower.contains("improved") {
        (rgba(p.good_soft), rgba(p.good))
    } else if lower.contains("regressed") {
        (rgba(p.coral_soft), rgba(p.coral))
    } else if lower.contains("changed") {
        (rgba(p.sea_soft), rgba(p.sea))
    } else {
        (rgba(p.sunk), rgba(p.muted))
    }
}

fn comparison_target_snapshot(
    history: &PageHistoryReport,
    current_page_id: i64,
) -> Option<&PageRunSnapshot> {
    if history.snapshots.len() < 2 {
        return None;
    }
    let idx = history
        .snapshots
        .iter()
        .position(|s| s.page_id == current_page_id);
    match idx {
        Some(i) if i > 0 => history.snapshots.get(i - 1),
        Some(_) => history.snapshots.last(),
        None => history.snapshots.first(),
    }
}

fn is_orphan_hops(hops: &[PathHop]) -> bool {
    hops.len() == 1
        && hops[0]
            .anchor_text
            .to_ascii_lowercase()
            .contains("orphan")
}

/// Full-workspace (or split-pane) Page Detail View with Signal-vs-Silence hierarchy.
#[allow(clippy::too_many_arguments)]
pub fn page_detail_view(
    s: &State,
    route: &WorkspaceRoute,
    page_id: i64,
    section: PageSection,
    via_url: Option<&str>,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let Some(cached) = s.page_cache.get(&page_id) else {
        return card_col("page-detail-empty", s.dark, p)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(24.0)
            .center()
            .gap(12.0)
            .child(
                text("No page selected.")
                    .font(TY_CARD_TITLE)
                    .color(rgba(p.ink)),
            )
            .child(
                action_button("pane-up-btn", "^ Up to Overview", true, p)
                    .on_press(move |s: &mut State| s.go_up_in_pane(pane)),
            );
    };

    let detail = &cached.inspector;
    let hops = cached.shortest_path.as_slice();
    let history = &cached.history;
    let digest = PageDigest::compute_with_content_and_schema(
        detail,
        hops,
        &s.sounding,
        Some(history),
        cached.content.as_ref(),
        cached.structured.as_ref(),
    );
    let show_bot_path = hops.len() >= 2 || (s.detail_show_all_tech && !hops.is_empty());

    let nav_bar = detail_top_nav(s, route, detail, via_url, pane, p, vp);
    let masthead = detail_masthead(s, detail, &digest, history, section, pane, p, vp);
    let section_tabs = detail_section_tabs_bar(
        detail,
        history,
        cached.content.as_ref(),
        cached.structured.as_ref(),
        section,
        pane,
        p,
        vp,
    );

    if vp.is_stacked() {
        let mut flow = col()
            .key("page-detail-stacked-flow")
            .w_full()
            .pr(6.0)
            .pb(8.0)
            .gap(vp.gap())
            .child(nav_bar)
            .child(masthead)
            .child(section_tabs);

        match section {
            PageSection::Overview => {
                flow = flow
                    .child(detail_attention_card(s, detail, &digest, history, pane, p, vp))
                    .child(detail_snippet_and_directives_card(s, detail, p))
                    .child(detail_links_preview_card(s, detail, pane, p, vp));
                if history.snapshots.len() >= 2 {
                    flow = flow.child(detail_evolution_preview_card(s, detail, history, pane, p));
                }
                if vp.tier == LayoutTier::Medium {
                    flow = flow.child(
                        row()
                            .w_full()
                            .gap(vp.gap())
                            .child(
                                detail_telemetry_card(s, detail, hops, history, pane, p)
                                    .grow(1.2)
                                    .shrink()
                                    .min_w(0.0),
                            )
                            .child(
                                detail_pulse_card(
                                    s,
                                    detail,
                                    cached.content.as_ref(),
                                    cached.structured.as_ref(),
                                    pane,
                                    p,
                                )
                                .grow(1.0)
                                .shrink()
                                .min_w(0.0),
                            ),
                    );
                    flow = flow.child(detail_cloud_card(s, detail, pane, p));
                } else {
                    flow = flow
                        .child(detail_telemetry_card(s, detail, hops, history, pane, p))
                        .child(detail_pulse_card(
                            s,
                            detail,
                            cached.content.as_ref(),
                            cached.structured.as_ref(),
                            pane,
                            p,
                        ))
                        .child(detail_cloud_card(s, detail, pane, p));
                }
                if show_bot_path {
                    flow = flow.child(detail_bot_path_card(s, hops, pane, p));
                }
                if !detail.redirect_chain.is_empty() {
                    flow = flow.child(detail_redirect_card(s, detail, p));
                }
            }
            PageSection::Content => {
                flow = flow.child(content_view::detail_content_structure_view(
                    s,
                    detail,
                    cached.content.as_ref(),
                    pane,
                    p,
                    vp,
                ));
            }
            PageSection::Schema => {
                flow = flow.child(schema_view::detail_schema_view(
                    s,
                    detail,
                    cached.structured.as_ref(),
                    pane,
                    p,
                    vp,
                ));
            }
            PageSection::Inlinks => {
                flow = flow.child(detail_full_inlinks_view(s, detail, pane, p, vp).min_h(360.0));
            }
            PageSection::Outlinks => {
                flow = flow.child(detail_full_outlinks_view(s, detail, pane, p, vp).min_h(360.0));
            }
            PageSection::History => {
                flow = flow.child(
                    detail_full_history_view(s, detail, history, pane, p, vp).min_h(420.0),
                );
            }
        }

        return col()
            .key("page-detail-view")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(vscroll_keyed(
                flow.w_full().grow(1.0).shrink().min_h(0.0),
                pane_scroll_key("page-detail-scroll", pane),
                p,
            ));
    }

    let main_body = match section {
        PageSection::Overview => row()
            .key("page-detail-columns")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(16.0)
            .child(detail_overview_left(
                s,
                detail,
                hops,
                &digest,
                history,
                show_bot_path,
                pane,
                p,
                vp,
            ))
            .child(detail_right_column(
                s,
                detail,
                hops,
                history,
                cached.content.as_ref(),
                cached.structured.as_ref(),
                pane,
                p,
                vp,
            )),
        PageSection::Content => content_view::detail_content_structure_view(
            s,
            detail,
            cached.content.as_ref(),
            pane,
            p,
            vp,
        ),
        PageSection::Schema => schema_view::detail_schema_view(
            s,
            detail,
            cached.structured.as_ref(),
            pane,
            p,
            vp,
        ),
        PageSection::Inlinks => detail_full_inlinks_view(s, detail, pane, p, vp),
        PageSection::Outlinks => detail_full_outlinks_view(s, detail, pane, p, vp),
        PageSection::History => detail_full_history_view(s, detail, history, pane, p, vp),
    };

    col()
        .key("page-detail-view")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(nav_bar)
        .child(masthead)
        .child(section_tabs)
        .child(main_body)
}

fn detail_top_nav(
    s: &State,
    route: &WorkspaceRoute,
    detail: &PageInspectorData,
    via_url: Option<&str>,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let url_verify = detail.row.url.clone();

    let mut right = row()
        .gap(6.0)
        .center_y()
        .child(
            action_button("detail-prev-page", "< Prev", false, p)
                .h(24.0)
                .px(8.0)
                .on_press(move |s: &mut State| s.step_page_in_pane(pane, -1)),
        )
        .child(
            action_button("detail-next-page", "Next >", false, p)
                .h(24.0)
                .px(8.0)
                .on_press(move |s: &mut State| s.step_page_in_pane(pane, 1)),
        );

    if !s.workspace.is_split() && vp.width >= 820.0 {
        right = right.child(
            action_button("detail-compare-split", "|| Compare", false, p)
                .h(24.0)
                .px(9.0)
                .on_press(move |s: &mut State| s.compare_page_in_split(pane)),
        );
    }

    right = right
        .child(export_ui::report_export_button(
            "detail-export-report",
            "Export",
            Some(ReportTarget::Page {
                page_id: detail.row.id,
            }),
            p,
        ))
        .child(
            action_button(
                "detail-reverify-url",
                if s.verify_in_progress {
                    "Fetching..."
                } else if vp.is_compact() {
                    "Re-fetch"
                } else {
                    "Re-fetch Live"
                },
                !s.workspace.is_split(),
                p,
            )
            .h(24.0)
            .px(10.0)
            .on_press(move |s: &mut State| {
                s.reverify_single_page(url_verify.clone());
            }),
        );

    panels::structural_path_bar(s, route, via_url, pane, p, vp, right)
}

/// Calm, compact Page Masthead:
/// - Identity + score ring + 1-line honest verdict
/// - Flagged contract checks pop in coral/amber; passing checks recede into quiet disabled prose.
#[allow(clippy::too_many_arguments)]
fn detail_masthead(
    s: &State,
    detail: &PageInspectorData,
    digest: &PageDigest,
    history: &PageHistoryReport,
    section: PageSection,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let row_d = &detail.row;
    let redirected = row_d.final_url != row_d.url;
    let page_title = row_d
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or("(Untitled page)");
    let now_ms = now_unix_ms();

    let run_stamp = if detail.fetched_at_unix_ms > 0 {
        let short = format_unix_ms_short(detail.fetched_at_unix_ms);
        let rel = format_relative_unix_ms(detail.fetched_at_unix_ms, now_ms);
        if rel.is_empty() {
            format!("Run #{} · {short}", detail.run_id)
        } else {
            format!("Run #{} · {short} ({rel})", detail.run_id)
        }
    } else if detail.run_id > 0 {
        format!("Run #{}", detail.run_id)
    } else {
        String::new()
    };

    // Role tag only carries color when anomalous; normal pages stay muted gray.
    let risky_role = digest.role_label.contains("Broken")
        || digest.role_label.contains("Orphan")
        || digest.role_label.contains("Thin")
        || digest.role_label.contains("Deep");
    let (role_bg, role_border, role_fg) = if digest.role_label.contains("Broken") {
        (rgba(p.coral_soft), with_alpha(p.coral, 0.55), rgba(p.coral))
    } else if risky_role {
        (rgba(p.warn_soft), with_alpha(p.warn, 0.55), rgba(p.warn))
    } else {
        (
            rgba(p.sunk),
            with_alpha(p.line_soft, if s.dark { 0.36 } else { 0.48 }),
            rgba(p.muted),
        )
    };
    let role_pill = el()
        .px(7.0)
        .py(2.0)
        .radius(5.0)
        .fill(role_bg)
        .border(1.0, role_border)
        .child(text(digest.role_label.clone()).font(TY_MONO_SM).color(role_fg));

    let mut title_btn = row()
        .key("detail-hero-title-btn")
        .role("button")
        .label("Return to Digest & Audit overview")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .shrink()
        .min_w(0.0)
        .px(4.0)
        .py(1.0)
        .radius(5.0)
        .hover_fill(rgba(p.sunk))
        .on_press(move |s: &mut State| {
            s.set_page_section_in_pane(pane, PageSection::Overview);
        })
        .child(
            text(page_title.to_owned())
                .font(TY_PAGE_TITLE)
                .color(rgba(p.ink))
                .shrink()
                .truncate(),
        );
    if section != PageSection::Overview {
        title_btn = title_btn.border_sides([0.0, 0.0, 1.0, 0.0], with_alpha(p.sea, 0.42));
    }

    let mut headline_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(status_badge(row_d.status_code, row_d.redirect_hops, p))
        .child(title_btn)
        .child(spacer())
        .child(role_pill);

    if history.snapshots.len() >= 2 && vp.width >= 720.0 {
        let (ebg, efg) = stability_colors(&history.stability_label, p);
        let first_id = history.snapshots.first().map(|x| x.run_id).unwrap_or(1);
        let last_id = history.snapshots.last().map(|x| x.run_id).unwrap_or(1);
        let badge_txt = if history
            .stability_label
            .to_ascii_lowercase()
            .contains("crawls")
        {
            format!(
                "{} crawls (#{}..#{})",
                history.snapshots.len(),
                first_id,
                last_id
            )
        } else if vp.width >= 1040.0 {
            format!(
                "{} crawls · {}",
                history.snapshots.len(),
                history.stability_label
            )
        } else {
            format!("{} crawls", history.snapshots.len())
        };
        headline_row = headline_row.child(
            el().key("hero-evolution-pill")
                .role("button")
                .label("Open multi-crawl page history")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(8.5)
                .py(2.5)
                .radius(6.0)
                .fill(ebg)
                .border(1.0, efg)
                .on_press(move |s: &mut State| {
                    s.set_page_section_in_pane(pane, PageSection::History);
                })
                .child(text(badge_txt).font(TY_MONO_SM).color(efg)),
        );
    }

    let mut url_row = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .justify_between()
        .child(
            text(row_d.url.clone())
                .font(TY_URL_HERO)
                .color(rgba(p.sea))
                .grow(1.0)
                .shrink()
                .truncate(),
        );
    if !run_stamp.is_empty() && vp.width >= 580.0 {
        url_row = url_row.child(
            text(run_stamp)
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.85)),
        );
    }

    let summary_color = match digest.tone {
        VerdictTone::AtRisk => rgba(p.coral),
        VerdictTone::Caution => rgba(p.ink),
        VerdictTone::Healthy => rgba(p.ink2),
    };

    let mut identity_text = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(3.0)
        .child(headline_row)
        .child(url_row)
        .child(
            text(digest.executive_summary.clone())
                .font(TY_BODY)
                .color(summary_color)
                .w_full()
                .wrap(),
        );

    if redirected {
        identity_text = identity_text.child(
            text(format!("Redirected final URL: {}", row_d.final_url))
                .font(TY_MONO_SM)
                .color(rgba(p.warn))
                .truncate(),
        );
    }

    // Signal-vs-Silence Contract Strip:
    // Flagged checks (Fail/Warn) hug their text tightly in bright pills;
    // Passing checks collapse into quiet disabled-gray prose with zero borders.
    let flagged: Vec<_> = digest
        .checklist
        .iter()
        .filter(|c| c.status != CheckStatus::Pass)
        .collect();
    let passed: Vec<_> = digest
        .checklist
        .iter()
        .filter(|c| c.status == CheckStatus::Pass)
        .collect();

    let mut contract_strip = col()
        .key("detail-contract-checklist")
        .w_full()
        .pt(3.0)
        .gap(5.0);

    let passed_schema = passed.iter().copied().find(|c| c.label == "Schema");
    let make_quiet_schema_pill = |value: &str| {
        row()
            .key("header-schema-pill")
            .role("button")
            .label("Open Schema & Rich Results tab")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .px(7.5)
            .py(2.5)
            .gap(5.0)
            .center_y()
            .radius(5.0)
            .fill(rgba(p.good_soft))
            .border(1.0, with_alpha(p.good, 0.55))
            .hover_fill(rgba(p.sea_soft))
            .on_press(move |s: &mut State| {
                s.set_page_section_in_pane(pane, PageSection::Schema);
            })
            .child(el().size(6.0, 6.0).radius(3.0).fill(rgba(p.good)))
            .child(
                text(format!("Schema · {value}"))
                    .font(TY_MONO_SM)
                    .color(rgba(p.good)),
            )
    };

    if !flagged.is_empty() {
        let mut flagged_row = row().w_full().gap(6.0).center_y();
        for chk in &flagged {
            let (bg, border_c, fg) = check_colors(chk.status, p);
            let mut pill_el = row()
                .px(7.5)
                .py(2.5)
                .gap(5.0)
                .center_y()
                .radius(5.0)
                .fill(bg)
                .border(1.0, border_c)
                .child(el().size(6.0, 6.0).radius(3.0).fill(fg))
                .child(
                    text(format!("{} · {}", chk.label, chk.value))
                        .font(TY_MONO_SM)
                        .color(fg),
                );
            if chk.label == "Schema" {
                pill_el = pill_el
                    .key("header-schema-pill")
                    .role("button")
                    .label("Open Schema & Rich Results tab")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .hover_fill(rgba(p.sea_soft))
                    .on_press(move |s: &mut State| {
                        s.set_page_section_in_pane(pane, PageSection::Schema);
                    });
            }
            flagged_row = flagged_row.child(pill_el);
        }
        if let Some(sc) = passed_schema {
            flagged_row = flagged_row.child(make_quiet_schema_pill(&sc.value));
        }
        let passed_other: Vec<_> = passed
            .iter()
            .copied()
            .filter(|c| c.label != "Schema")
            .collect();
        if !passed_other.is_empty() && vp.width >= 900.0 && flagged.len() <= 2 {
            let passed_names: Vec<String> = passed_other
                .iter()
                .map(|c| {
                    if c.label == "Title" || c.label == "Meta" {
                        format!("{} {}", c.label, c.value)
                    } else {
                        c.label.clone()
                    }
                })
                .collect();
            flagged_row = flagged_row
                .child(el().w(1.0).h(14.0).fill(with_alpha(p.line_soft, 0.45)))
                .child(
                    text(format!(
                        "Passed ({}): {}",
                        passed.len(),
                        passed_names.join(" · ")
                    ))
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.72))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
                );
        } else {
            flagged_row = flagged_row.child(spacer());
        }
        contract_strip = contract_strip.child(flagged_row);

        if !passed_other.is_empty() && (vp.width < 900.0 || flagged.len() > 2) {
            let passed_names: Vec<String> = passed_other.iter().map(|c| c.label.clone()).collect();
            contract_strip = contract_strip.child(
                text(format!(
                    "Passed ({}): {}",
                    passed.len(),
                    passed_names.join(" · ")
                ))
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.70))
                .w_full()
                .truncate(),
            );
        }
    } else if !passed.is_empty() {
        let passed_names: Vec<String> = passed
            .iter()
            .filter(|c| c.label != "Schema")
            .map(|c| {
                if c.label == "Title" || c.label == "Meta" {
                    format!("{} {}", c.label, c.value)
                } else {
                    c.label.clone()
                }
            })
            .collect();
        let mut clean_row = row().w_full().gap(6.0).center_y();
        if let Some(sc) = passed_schema {
            clean_row = clean_row.child(make_quiet_schema_pill(&sc.value));
        } else {
            clean_row = clean_row.child(el().size(6.0, 6.0).radius(3.0).fill(with_alpha(p.good, 0.75)));
        }
        clean_row = clean_row.child(
            text(format!(
                "All {} contract checks passing: {}",
                passed.len(),
                passed_names.join(" · ")
            ))
            .font(TY_MONO_SM)
            .color(with_alpha(p.muted, 0.76))
            .grow(1.0)
            .shrink()
            .truncate(),
        );
        contract_strip = contract_strip.child(clean_row);
    }

    card_col("page-detail-hero", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(14.0)
                .center_y()
                .child(health_ring_gauge(digest.score, digest.tone, s.dark, p))
                .child(identity_text),
        )
        .child(el().w_full().h(1.0).fill(with_alpha(p.line_soft, 0.42)))
        .child(contract_strip)
}

#[allow(clippy::too_many_arguments)]
fn detail_section_tabs_bar(
    detail: &PageInspectorData,
    history: &PageHistoryReport,
    content: Option<&ContentAnalysis>,
    structured: Option<&StructuredDataAnalysis>,
    section: PageSection,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let tab = |key: &'static str, lbl: String, target: PageSection| {
        hero_pill(key, &lbl, section == target, p)
            .h(28.0)
            .px(if vp.is_compact() { 8.0 } else { 11.0 })
            .on_press(move |s: &mut State| s.set_page_section_in_pane(pane, target))
    };

    let run_count = history.snapshots.len().max(1);
    let content_label = match content.filter(|c| c.has_source_html) {
        Some(ca) => format!("Content ({})", ca.sections.len()),
        None => "Content".to_owned(),
    };
    let (schema_label, schema_alert_colors) = match structured.filter(|sd| sd.has_source_html) {
        Some(sd) => {
            let n = sd.entities.len();
            let base = if vp.is_compact() {
                "Schema"
            } else {
                "Schema & Rich"
            };
            let has_syntax_err = sd.syntax_error_count > 0;
            let has_err = has_syntax_err || sd.error_count() > 0;
            let lbl = if has_err {
                format!("{base} ({n} · !)")
            } else {
                format!("{base} ({n})")
            };
            let alert = if has_syntax_err {
                Some((p.coral_soft, p.coral))
            } else if has_err {
                Some((p.warn_soft, p.warn))
            } else {
                None
            };
            (lbl, alert)
        }
        None => (
            if vp.is_compact() {
                "Schema".to_owned()
            } else {
                "Schema & Rich".to_owned()
            },
            None,
        ),
    };
    let schema_tab = if section == PageSection::Schema {
        tab("detail-tab-schema", schema_label, PageSection::Schema)
    } else if let Some((soft, fg)) = schema_alert_colors {
        el().key("detail-tab-schema")
            .role("button")
            .label(schema_label.clone())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(28.0)
            .px(if vp.is_compact() { 8.0 } else { 11.0 })
            .center()
            .radius(999.0)
            .fill(rgba(soft))
            .border(1.0, with_alpha(fg, 0.65))
            .hover_fill(rgba(p.sunk))
            .on_press(move |s: &mut State| s.set_page_section_in_pane(pane, PageSection::Schema))
            .child(text(schema_label).font(TY_LABEL).color(rgba(fg)))
    } else {
        tab("detail-tab-schema", schema_label, PageSection::Schema)
    };

    let compact_tabs = vp.width < 720.0;
    let inlinks_label = if compact_tabs {
        format!("Inlinks ({})", detail.inlinks.len())
    } else {
        format!("Incoming Links ({})", detail.inlinks.len())
    };
    let out_pulse = outlink_pulse_counts(detail);
    let out_base = if compact_tabs {
        "Outlinks"
    } else {
        "Outgoing Links"
    };
    let outlinks_label = if out_pulse.broken > 0 {
        format!("{out_base} ({} · !)", detail.outlinks.len())
    } else {
        format!("{out_base} ({})", detail.outlinks.len())
    };
    let outlinks_tab = if section == PageSection::Outlinks {
        tab("detail-tab-outlinks", outlinks_label, PageSection::Outlinks)
    } else if out_pulse.broken > 0 || out_pulse.redirects > 0 {
        let (soft, fg) = if out_pulse.broken > 0 {
            (p.coral_soft, p.coral)
        } else {
            (p.warn_soft, p.warn)
        };
        el().key("detail-tab-outlinks")
            .role("button")
            .label(outlinks_label.clone())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(28.0)
            .px(if vp.is_compact() { 8.0 } else { 11.0 })
            .center()
            .radius(999.0)
            .fill(rgba(soft))
            .border(1.0, with_alpha(fg, 0.65))
            .hover_fill(rgba(p.sunk))
            .on_press(move |s: &mut State| {
                s.set_page_section_in_pane(pane, PageSection::Outlinks);
            })
            .child(text(outlinks_label).font(TY_LABEL).color(rgba(fg)))
    } else {
        tab("detail-tab-outlinks", outlinks_label, PageSection::Outlinks)
    };

    let mut bar = row()
        .key("detail-section-tabs")
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .gap(6.0)
                .child(tab(
                    "detail-tab-overview",
                    if vp.is_compact() {
                        "Digest".to_owned()
                    } else {
                        "Digest & Audit".to_owned()
                    },
                    PageSection::Overview,
                ))
                .child(tab(
                    "detail-tab-content",
                    content_label,
                    PageSection::Content,
                ))
                .child(schema_tab)
                .child(tab(
                    "detail-tab-inlinks",
                    inlinks_label,
                    PageSection::Inlinks,
                ))
                .child(outlinks_tab)
                .child(tab(
                    "detail-tab-history",
                    format!("History ({run_count})"),
                    PageSection::History,
                )),
        );
    if vp.width >= 1020.0 {
        bar = bar.child(
            text("Alt+Left / Alt+Right for history")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.68)),
        );
    }
    bar
}

#[allow(clippy::too_many_arguments)]
fn detail_overview_left(
    s: &State,
    detail: &PageInspectorData,
    hops: &[PathHop],
    digest: &PageDigest,
    history: &PageHistoryReport,
    show_bot_path: bool,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let mut stack = col()
        .w_full()
        .pr(6.0)
        .pb(6.0)
        .gap(14.0)
        .child(detail_attention_card(s, detail, digest, history, pane, p, vp))
        .child(detail_snippet_and_directives_card(s, detail, p))
        .child(detail_links_preview_card(s, detail, pane, p, vp));

    if show_bot_path {
        stack = stack.child(detail_bot_path_card(s, hops, pane, p));
    }

    if !detail.redirect_chain.is_empty() {
        stack = stack.child(detail_redirect_card(s, detail, p));
    }

    vscroll_keyed(
        stack.grow(1.55).shrink().min_w(0.0).h_full().min_h(0.0),
        pane_scroll_key("detail-left-scroll", pane),
        p,
    )
}

/// Dense, calm 2-column Link Health Preview card sitting below Search Snippet on Digest & Audit.
/// Surfaces up to 6 incoming links on the left and up to 6 priority-sorted outgoing links
/// (4xx/5xx broken first, then 3xx redirects, then 2xx/unchecked) on the right.
fn detail_links_preview_card(
    s: &State,
    detail: &PageInspectorData,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let divider = with_alpha(p.line_soft, 0.42);

    // Left column: Incoming Links (up to 6)
    let mut in_list = col().w_full().gap(4.0);
    if detail.inlinks.is_empty() {
        in_list = in_list.child(
            el().w_full()
                .px(10.0)
                .py(8.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .child(
                    text("Zero crawled internal pages link here.")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.80)),
                ),
        );
    } else {
        for (idx, inl) in detail.inlinks.iter().take(6).enumerate() {
            let src_url = inl.source_url.clone();
            let short_src = short_url_path(&inl.source_url);
            let anchor = if inl.anchor_text.trim().is_empty() {
                "(no anchor)".to_owned()
            } else {
                format!("\"{}\"", inl.anchor_text.trim())
            };
            in_list = in_list.child(
                row()
                    .key(format!("preview-inlink-{idx}"))
                    .role("button")
                    .label(format!("Inspect source {}", inl.source_url))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(7.0)
                    .py(5.0)
                    .gap(7.0)
                    .center_y()
                    .radius(6.0)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        s.open_page_by_url_in_pane(pane, &src_url, OpenHint::Auto);
                    })
                    .child(link_status_badge(Some(&inl.status), p))
                    .child(
                        text(short_src)
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink))
                            .grow(1.1)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        text(anchor)
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.82))
                            .grow(0.9)
                            .shrink()
                            .truncate(),
                    ),
            );
        }
    }

    let inlinks_col = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(7.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(calm_heading(
                    format!("Incoming Links ({})", detail.inlinks.len()),
                    p,
                ))
                .child(
                    el().key("preview-view-all-inlinks")
                        .role("button")
                        .label("View all incoming links")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .px(6.0)
                        .py(2.0)
                        .radius(4.0)
                        .hover_fill(rgba(p.sea_soft))
                        .on_press(move |s: &mut State| {
                            s.set_page_section_in_pane(pane, PageSection::Inlinks);
                        })
                        .child(text("View all ->").font(TY_MONO_SM).color(rgba(p.sea))),
                ),
        )
        .child(in_list);

    // Right column: Outgoing Links (up to 6, priority-sorted: 4xx/5xx -> 3xx -> 2xx -> unchecked)
    let mut sorted_out: Vec<_> = detail.outlinks.iter().enumerate().collect();
    sorted_out.sort_by_key(|(orig_idx, l)| {
        (
            outlink_sort_priority(detail.status_for_url(&l.target_url)),
            *orig_idx,
        )
    });

    let mut out_list = col().w_full().gap(4.0);
    if sorted_out.is_empty() {
        out_list = out_list.child(
            el().w_full()
                .px(10.0)
                .py(8.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No outgoing links extracted from this page.")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.80)),
                ),
        );
    } else {
        for (idx, (_orig, outl)) in sorted_out.into_iter().take(6).enumerate() {
            let st = detail.status_for_url(&outl.target_url);
            let display_target = if outl.is_internal {
                short_url_path(&outl.target_url)
            } else {
                format!(
                    "{}{}",
                    short_host_label(&outl.target_url),
                    short_url_path(&outl.target_url)
                )
            };
            let mut row_el = row()
                .key(format!("preview-outlink-{idx}"))
                .w_full()
                .px(7.0)
                .py(5.0)
                .gap(7.0)
                .center_y()
                .radius(6.0);
            if outl.is_internal {
                let tgt_url = outl.target_url.clone();
                row_el = row_el
                    .role("button")
                    .label(format!("Inspect target {}", outl.target_url))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        s.open_page_by_url_in_pane(pane, &tgt_url, OpenHint::Auto);
                    });
            }
            out_list = out_list.child(
                row_el
                    .child(link_status_badge(st, p))
                    .child(
                        text(display_target)
                            .font(TY_MONO_SM)
                            .color(if outl.is_internal {
                                rgba(p.ink)
                            } else {
                                rgba(p.ink2)
                            })
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        el().px(5.5)
                            .py(1.5)
                            .radius(4.0)
                            .fill(if outl.is_internal {
                                rgba(p.sea_soft)
                            } else {
                                rgba(p.sunk)
                            })
                            .child(
                                text(if outl.is_internal { "INT" } else { "EXT" })
                                    .font(TY_EYEBROW)
                                    .color(if outl.is_internal {
                                        rgba(p.sea)
                                    } else {
                                        with_alpha(p.muted, 0.78)
                                    }),
                            ),
                    ),
            );
        }
    }

    let outlinks_col = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(7.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(calm_heading(
                    format!("Outgoing Links ({})", detail.outlinks.len()),
                    p,
                ))
                .child(
                    el().key("preview-view-all-outlinks")
                        .role("button")
                        .label("View all outgoing links")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .px(6.0)
                        .py(2.0)
                        .radius(4.0)
                        .hover_fill(rgba(p.sea_soft))
                        .on_press(move |s: &mut State| {
                            s.set_page_section_in_pane(pane, PageSection::Outlinks);
                        })
                        .child(text("View all ->").font(TY_MONO_SM).color(rgba(p.sea))),
                ),
        )
        .child(out_list);

    let body = if vp.width >= 880.0 {
        row()
            .w_full()
            .gap(14.0)
            .child(inlinks_col)
            .child(el().w(1.0).h_full().fill(divider))
            .child(outlinks_col)
    } else {
        col()
            .w_full()
            .gap(12.0)
            .child(inlinks_col)
            .child(el().w_full().h(1.0).fill(divider))
            .child(outlinks_col)
    };

    card_col("detail-links-preview-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .child(body)
}

fn callout_evidence_block(
    evidence: &[CalloutEvidenceItem],
    dark: bool,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let label_w = if vp.is_compact() { 116.0 } else { 160.0 };
    let divider_color = with_alpha(p.line_soft, if dark { 0.30 } else { 0.36 });
    let mut table = col()
        .w_full()
        .radius(5.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line_soft, if dark { 0.32 } else { 0.38 }));

    for (ev_idx, ev) in evidence.iter().enumerate() {
        if ev_idx > 0 {
            table = table.child(el().w_full().h(1.0).fill(divider_color));
        }
        table = table.child(
            row()
                .w_full()
                .px(9.0)
                .py(5.5)
                .gap(10.0)
                .child(
                    text(ev.label.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .w(label_w)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(ev.value.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }

    col()
        .w_full()
        .gap(4.0)
        .child(text("EVIDENCE").font(TY_EYEBROW).color(rgba(p.muted)))
        .child(table)
}

/// THE SINGLE FOCAL CARD OF PAGE DETAIL:
/// Merges all prioritized signals + issues into one deduplicated, ordered action brief.
/// Uses Tier-1 Hero framing ONLY when actual faults/warnings exist; recedes to calm green when clean.
fn detail_attention_card(
    s: &State,
    detail: &PageInspectorData,
    digest: &PageDigest,
    history: &PageHistoryReport,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let actionable_count = digest
        .callouts
        .iter()
        .filter(|c| c.status != CheckStatus::Pass)
        .count();
    let fail_count = digest
        .callouts
        .iter()
        .filter(|c| c.status == CheckStatus::Fail)
        .count();
    let callout_count = digest.callouts.len();
    let all_expanded =
        callout_count > 0 && (0..callout_count).all(|i| s.expanded_callouts.contains(&i));

    let sheet = Arc::new(sheet_page_callouts(digest));
    let spec = s.table_view_spec("page-callouts");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix("exp-page-callouts", "exp-page-callouts-sec", pane);

    let mut rows = col().w_full().gap(7.0);
    if digest.callouts.is_empty() {
        let mut clean_banner = row()
            .w_full()
            .px(11.0)
            .py(9.0)
            .gap(10.0)
            .center_y()
            .radius(8.0)
            .fill(rgba(p.good_soft));
        if let Some((_, plate)) = mascot::slot_plate_if_enabled(
            s.show_mascot,
            GeniusSlotId::EmptyState,
            GeniusState::Clear,
            s.dark,
            44.0,
        ) {
            clean_banner = clean_banner.child(plate.key("mascot-detail-all-clear"));
        } else {
            clean_banner = clean_banner.child(el().size(7.0, 7.0).radius(4.0).fill(rgba(p.good)));
        }
        clean_banner = clean_banner.child(
            text(format!(
                "All technical checks passed ({}ms TTFB · {} words · {} inlinks).",
                detail.row.response_time_ms,
                detail.row.word_count,
                detail.inlinks.len()
            ))
            .font(TY_BODY)
            .color(rgba(p.good))
            .grow(1.0)
            .shrink()
            .wrap(),
        );
        rows = rows.child(clean_banner);
    } else if filtered.matching_row_indices.is_empty() {
        rows = rows.child(
            el().w_full()
                .px(11.0)
                .py(9.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No findings match the active column filters.")
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        for &orig_idx in &filtered.matching_row_indices {
            let Some(callout) = digest.callouts.get(orig_idx) else {
                continue;
            };
            let idx = orig_idx;
            let (bg, accent, fg) = check_colors(callout.status, p);
            let accent_raw = match callout.status {
                CheckStatus::Fail => p.coral,
                CheckStatus::Warn => p.warn,
                CheckStatus::Pass => p.good,
            };
            let is_urgent = callout.status == CheckStatus::Fail;
            let is_expanded = s.expanded_callouts.contains(&idx);
            let card_border = if is_expanded {
                with_alpha(accent_raw, if s.dark { 0.70 } else { 0.58 })
            } else if is_urgent {
                with_alpha(p.coral, if s.dark { 0.55 } else { 0.40 })
            } else {
                with_alpha(p.line_soft, if s.dark { 0.30 } else { 0.32 })
            };

            let mut body_col = col().grow(1.0).shrink().min_w(0.0).gap(1.5).child(
                text(callout.message.clone())
                    .font(TY_LABEL)
                    .color(rgba(p.ink))
                    .w_full()
                    .wrap(),
            );
            if !callout.detail.is_empty() {
                body_col = body_col.child(
                    text(callout.detail.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink2))
                        .w_full()
                        .wrap(),
                );
            }

            let disclosure_chip = el()
                .h(22.0)
                .px(7.5)
                .center()
                .radius(5.0)
                .fill(rgba(p.panel))
                .border(
                    1.0,
                    if is_expanded {
                        with_alpha(p.sea, if s.dark { 0.65 } else { 0.50 })
                    } else {
                        with_alpha(p.line_soft, if s.dark { 0.48 } else { 0.42 })
                    },
                )
                .child(
                    text(if is_expanded { "Hide ^" } else { "Details v" })
                        .font(TY_MONO_SM)
                        .color(if is_expanded {
                            rgba(p.sea)
                        } else {
                            rgba(p.ink2)
                        }),
                );

            let header_row = row()
                .key(format!("digest-callout-toggle-{idx}"))
                .role("button")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .label(format!("{} - {}", callout.tag, callout.message))
                .w_full()
                .px(11.0)
                .py(8.5)
                .gap(10.0)
                .center_y()
                .radius(7.0)
                .hover_fill(bg.brightness(if s.dark { 1.12 } else { 0.97 }))
                .on_press(move |s: &mut State| s.toggle_callout_expanded(idx))
                .child(el().w(3.5).h(26.0).radius(2.0).fill(accent))
                .child(
                    el().w(78.0)
                        .py(2.5)
                        .center()
                        .radius(4.0)
                        .fill(rgba(p.panel))
                        .border(1.0, accent)
                        .child(text(callout.tag.clone()).font(TY_EYEBROW).color(fg)),
                )
                .child(body_col)
                .child(disclosure_chip);

            let mut callout_card = col()
                .key(format!("digest-callout-{idx}"))
                .w_full()
                .radius(8.0)
                .fill(bg)
                .border(1.0, card_border)
                .child(header_row);

            if is_expanded {
                let mut drawer = col()
                    .key(format!("digest-callout-body-{idx}"))
                    .w_full()
                    .padding(10.0)
                    .gap(8.0)
                    .radius(6.0)
                    .fill(rgba(p.panel))
                    .border(1.0, with_alpha(p.line_soft, 0.45));

                let has_explanation = !callout.explanation.trim().is_empty();
                let has_evidence = !callout.evidence.is_empty();
                let has_fix = !callout.fix_hint.trim().is_empty();
                let action_pair = callout.action_label.as_ref().zip(callout.action.as_ref());

                if has_explanation {
                    drawer = drawer.child(
                        col()
                            .w_full()
                            .gap(3.0)
                            .child(
                                text("WHAT THIS MEANS")
                                    .font(TY_EYEBROW)
                                    .color(rgba(p.muted)),
                            )
                            .child(
                                text(callout.explanation.clone())
                                    .font(TY_BODY)
                                    .color(rgba(p.ink))
                                    .w_full()
                                    .wrap(),
                            ),
                    );
                }

                if has_evidence {
                    drawer = drawer.child(callout_evidence_block(&callout.evidence, s.dark, p, vp));
                }

                if has_fix || action_pair.is_some() {
                    if has_explanation || has_evidence {
                        drawer = drawer.child(
                            el().w_full()
                                .h(1.0)
                                .fill(with_alpha(p.line_soft, if s.dark { 0.30 } else { 0.38 })),
                        );
                    }

                    let fix_col = has_fix.then(|| {
                        col()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .gap(3.0)
                            .child(text("HOW TO FIX").font(TY_EYEBROW).color(rgba(p.muted)))
                            .child(
                                text(callout.fix_hint.clone())
                                    .font(TY_BODY)
                                    .color(rgba(p.ink2))
                                    .w_full()
                                    .wrap(),
                            )
                    });

                    let action_btn = action_pair.map(|(lbl, act)| {
                        let act_clone = act.clone();
                        let lbl_str = lbl.clone();
                        el().key(format!("digest-callout-action-{idx}"))
                            .role("button")
                            .label(lbl_str.clone())
                            .focusable(true)
                            .press_on_return()
                            .cursor(Cursor::Pointer)
                            .h(28.0)
                            .px(10.0)
                            .center()
                            .radius(6.0)
                            .fill(rgba(p.sea_soft))
                            .border(1.0, with_alpha(p.sea, if s.dark { 0.65 } else { 0.55 }))
                            .hover_fill(rgba(p.sea_soft).brightness(if s.dark {
                                1.15
                            } else {
                                0.94
                            }))
                            .on_press(move |s: &mut State| {
                                s.execute_callout_action(pane, act_clone.clone());
                            })
                            .child(text(lbl_str).font(TY_LABEL).color(rgba(p.sea)))
                    });

                    let footer = if vp.is_compact() {
                        let mut stack = col().w_full().gap(8.0);
                        if let Some(fc) = fix_col {
                            stack = stack.child(fc.w_full());
                        }
                        if let Some(btn) = action_btn {
                            stack = stack.child(row().w_full().child(btn).child(spacer()));
                        }
                        stack
                    } else {
                        let mut line = row().w_full().gap(12.0).center_y();
                        if let Some(fc) = fix_col {
                            line = line.child(fc);
                        } else {
                            line = line.child(spacer());
                        }
                        if let Some(btn) = action_btn {
                            line = line.child(btn);
                        }
                        line
                    };

                    drawer = drawer.child(footer);
                }

                if !has_explanation && !has_evidence && !has_fix && action_pair.is_none() {
                    drawer = drawer.child(
                        text("No additional diagnostic details recorded for this finding.")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .w_full()
                            .wrap(),
                    );
                }

                callout_card = callout_card.child(el().w_full().px(8.0).pb(8.0).child(drawer));
            }

            rows = rows.child(callout_card);
        }
    }

    if let Some(vr) = &s.last_verify
        && vr.outcomes.iter().any(|o| o.url == detail.row.url)
    {
        let passed = vr.still_failing == 0;
        rows = rows.child(
            el().key("detail-live-verify-banner")
                .w_full()
                .px(11.0)
                .py(8.0)
                .radius(7.0)
                .fill(if passed {
                    rgba(p.good_soft)
                } else {
                    rgba(p.coral_soft)
                })
                .child(
                    text(if let Some(out) = vr.outcomes.first() {
                        format!(
                            "Live check: HTTP {} in {}ms ({} redirect hops)",
                            out.status_code, out.response_time_ms, out.redirect_hops
                        )
                    } else {
                        "Live verification completed.".to_owned()
                    })
                    .font(TY_MONO_SM)
                    .color(if passed { rgba(p.good) } else { rgba(p.coral) })
                    .w_full()
                    .wrap(),
                ),
        );
    }

    let badge_text = if fail_count > 0 && actionable_count > fail_count {
        format!(
            "{fail_count} urgent · {} warning{}",
            actionable_count - fail_count,
            if actionable_count - fail_count == 1 {
                ""
            } else {
                "s"
            }
        )
    } else if actionable_count > 0 {
        format!(
            "{actionable_count} finding{}",
            if actionable_count == 1 { "" } else { "s" }
        )
    } else if history.snapshots.len() >= 2 {
        format!("0 faults · {} crawls ->", history.snapshots.len())
    } else {
        "0 faults".to_owned()
    };

    let right_badge: El = if actionable_count == 0 && history.snapshots.len() >= 2 {
        el().key("digest-open-history-link")
            .role("button")
            .label("Open page history")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| {
                s.set_page_section_in_pane(pane, PageSection::History);
            })
            .child(text(badge_text).font(TY_MONO_SM).color(rgba(p.sea)))
    } else {
        let fg = if fail_count > 0 {
            rgba(p.coral)
        } else if actionable_count > 0 {
            rgba(p.warn)
        } else {
            rgba(p.good)
        };
        text(badge_text).font(TY_MONO_SM).color(fg)
    };

    let needs_hero_focus = digest.tone != VerdictTone::Healthy || fail_count > 0;
    let heading_el = if needs_hero_focus {
        section_heading("Needs Attention", p)
    } else if actionable_count > 0 {
        calm_heading("Minor Notices", p)
    } else {
        calm_heading("Clean Page Verdict", p)
    };

    let header = if !digest.callouts.is_empty() {
        let expand_all_label = if all_expanded {
            "Collapse all"
        } else {
            "Expand all"
        };
        let expand_all_btn = el()
            .key("attention-expand-all-btn")
            .role("button")
            .label(if all_expanded {
                "Collapse all findings"
            } else {
                "Expand all findings"
            })
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .px(8.0)
            .py(3.0)
            .radius(5.0)
            .fill(rgba(p.sunk))
            .border(1.0, with_alpha(p.line_soft, 0.45))
            .hover_fill(rgba(p.sea_soft))
            .on_press(move |s: &mut State| s.toggle_all_callouts_expanded(callout_count))
            .child(
                text(expand_all_label)
                    .font(TY_MONO_SM)
                    .color(rgba(p.ink2)),
            );
        let controls = table_ui::table_controls_bar(
            key_prefix,
            "page-callouts",
            "Page Audit Callouts",
            sheet.clone(),
            ChartExportKind::PageCallouts {
                page_id: detail.row.id,
            },
            Vec::new(),
            s,
            p,
        );
        if vp.width < 720.0 {
            col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(8.0)
                        .child(heading_el)
                        .child(right_badge),
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(8.0)
                        .child(expand_all_btn)
                        .child(controls),
                )
        } else {
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(heading_el)
                .child(
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(right_badge)
                        .child(expand_all_btn)
                        .child(controls),
                )
        }
    } else {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(heading_el)
            .child(right_badge)
    };

    // Bold focal contrast: Tier-1 Hero border+shadow ONLY when the page truly needs attention!
    let base = if needs_hero_focus {
        hero_card_col("detail-digest-card", s.dark, p)
    } else {
        card_col("detail-digest-card", s.dark, p)
    };

    let mut card = base.w_full().padding(15.0).gap(10.0).child(header);
    if !digest.callouts.is_empty()
        && let Some(strip) = table_ui::active_filters_strip(
            key_prefix,
            "page-callouts",
            "Page Audit Callouts",
            sheet,
            filtered.total_rows,
            filtered.matching_rows,
            s,
            p,
        )
    {
        card = card.child(strip);
    }
    card.child(rows)
}

/// Clean Search Snippet Preview + Progressive Disclosure for passing technical directives.
/// Broken directives always surface immediately; passing directives stay quietly collapsed
/// until the operator clicks `Show details v`.
fn detail_snippet_and_directives_card(
    s: &State,
    detail: &PageInspectorData,
    p: InkwakePalette,
) -> El {
    let title_str = detail.row.title.as_deref().unwrap_or("(Missing <title>)");
    let title_len = detail.row.title.as_deref().map(|t| t.chars().count()).unwrap_or(0);
    let title_issue = title_len == 0 || !(20..=65).contains(&title_len);
    let (title_badge, title_bg, title_fg) = if title_len == 0 {
        ("Title missing".to_owned(), rgba(p.coral_soft), rgba(p.coral))
    } else if title_len > 65 {
        (format!("Title {title_len}c · Long"), rgba(p.warn_soft), rgba(p.warn))
    } else if title_len < 20 {
        (format!("Title {title_len}c · Short"), rgba(p.warn_soft), rgba(p.warn))
    } else {
        (format!("Title {title_len}c"), rgba(p.panel), with_alpha(p.muted, 0.78))
    };

    let meta_str = detail
        .meta_description
        .as_deref()
        .unwrap_or("No meta description found on this page.");
    let meta_len = detail
        .meta_description
        .as_deref()
        .map(|m| m.chars().count())
        .unwrap_or(0);
    let meta_issue = meta_len == 0 || meta_len > 165;
    let (meta_badge, meta_bg, meta_fg) = if meta_len == 0 {
        ("Meta missing".to_owned(), rgba(p.warn_soft), rgba(p.warn))
    } else if meta_len > 165 {
        (format!("Meta {meta_len}c · Long"), rgba(p.warn_soft), rgba(p.warn))
    } else {
        (format!("Meta {meta_len}c"), rgba(p.panel), with_alpha(p.muted, 0.78))
    };

    let h1_missing = detail.row.h1.is_none();
    let h1_matches_title = detail
        .row
        .h1
        .as_deref()
        .zip(detail.row.title.as_deref())
        .is_some_and(|(h, t)| h.trim().eq_ignore_ascii_case(t.trim()));
    let h1_display = match detail.row.h1.as_deref() {
        Some(_) if h1_matches_title => "Exact match with <title>".to_owned(),
        Some(h) => h.to_owned(),
        None => "(Missing <h1>)".to_owned(),
    };

    let canon_str = detail.canonical_url.as_deref().unwrap_or("(None)");
    let canon_mismatch = detail.issues.iter().any(|i| i.code == "canonical_mismatch");
    let canon_problem = canon_mismatch || detail.canonical_url.is_none();

    let robots_str = detail.robots_meta.as_deref().unwrap_or("index, follow (default)");
    let noindex = robots_str.to_ascii_lowercase().contains("noindex");
    let robots_problem = noindex || detail.row.status_code >= 400;

    let schema_str = if detail.json_ld_types.is_empty() {
        "No JSON-LD structured data".to_owned()
    } else {
        detail.json_ld_types.join(", ")
    };

    let serp_preview = col()
        .key("detail-serp-preview")
        .w_full()
        .padding(12.0)
        .gap(4.0)
        .radius(9.0)
        .fill(rgba(p.sunk))
        .border(
            1.0,
            if title_issue || meta_issue {
                with_alpha(p.warn, 0.45)
            } else {
                with_alpha(p.line_soft, if s.dark { 0.28 } else { 0.35 })
            },
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    text(display_host_crumb(&detail.row.final_url))
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.85))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    row()
                        .gap(5.0)
                        .child(
                            el().px(6.5)
                                .py(1.5)
                                .radius(4.0)
                                .fill(title_bg)
                                .child(text(title_badge).font(TY_MONO_SM).color(title_fg)),
                        )
                        .child(
                            el().px(6.5)
                                .py(1.5)
                                .radius(4.0)
                                .fill(meta_bg)
                                .child(text(meta_badge).font(TY_MONO_SM).color(meta_fg)),
                        ),
                ),
        )
        .child(
            text(title_str.to_owned())
                .font(TY_SERP_TITLE)
                .color(rgba(p.sea))
                .w_full()
                .wrap(),
        )
        .child(
            text(meta_str.to_owned())
                .font(TY_BODY)
                .color(rgba(p.ink2))
                .w_full()
                .wrap(),
        );

    let divider = with_alpha(p.line_soft, 0.38);
    let kv_row = |lbl: &'static str,
                  val: String,
                  badge: String,
                  badge_bg,
                  badge_fg,
                  mono: bool| {
        row()
            .w_full()
            .py(4.0)
            .gap(10.0)
            .center_y()
            .child(
                text(lbl)
                    .font(TY_EYEBROW)
                    .color(with_alpha(p.muted, 0.82))
                    .w(92.0),
            )
            .child(
                text(val)
                    .font(if mono { TY_MONO_SM } else { TY_BODY })
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            )
            .child(
                el().px(7.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(badge_bg)
                    .child(text(badge).font(TY_MONO_SM).color(badge_fg)),
            )
    };

    // Always surface any BROKEN technical directive immediately (never hide faults!).
    let mut alert_directives = col().w_full().gap(4.0);
    let mut has_alert_directives = false;
    if canon_mismatch {
        has_alert_directives = true;
        alert_directives = alert_directives.child(kv_row(
            "<CANONICAL>",
            canon_str.to_owned(),
            "Mismatch".to_owned(),
            rgba(p.coral_soft),
            rgba(p.coral),
            true,
        ));
    }
    if robots_problem {
        has_alert_directives = true;
        alert_directives = alert_directives.child(kv_row(
            "ROBOTS",
            robots_str.to_owned(),
            "Blocked".to_owned(),
            rgba(p.coral_soft),
            rgba(p.coral),
            true,
        ));
    }
    if h1_missing {
        has_alert_directives = true;
        alert_directives = alert_directives.child(kv_row(
            "<H1>",
            h1_display.clone(),
            "Missing".to_owned(),
            rgba(p.warn_soft),
            rgba(p.warn),
            false,
        ));
    }

    // Build quiet collapsed summary for passing technical metadata
    let mut passing_bits = Vec::new();
    if !h1_missing {
        passing_bits.push(format!("H1 ({} hdgs)", detail.heading_count));
    }
    if !canon_problem {
        passing_bits.push("Canonical self".to_owned());
    }
    if !robots_problem {
        passing_bits.push("Indexable".to_owned());
    }
    if !detail.json_ld_types.is_empty() {
        passing_bits.push(format!("{} JSON-LD", detail.json_ld_types.len()));
    }

    let toggle_bar = row()
        .w_full()
        .pt(2.0)
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(
            text(if s.detail_show_all_tech {
                "Showing full technical directives & content metrics".to_owned()
            } else if passing_bits.is_empty() {
                "Inspect raw technical directives & HTML hash".to_owned()
            } else {
                format!("Passing metadata hidden · {}", passing_bits.join(" · "))
            })
            .font(TY_MONO_SM)
            .color(with_alpha(p.muted, 0.72))
            .grow(1.0)
            .shrink()
            .truncate(),
        )
        .child(
            el().key("detail-toggle-tech")
                .role("button")
                .label(if s.detail_show_all_tech {
                    "Hide technical details"
                } else {
                    "Show technical details"
                })
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(8.0)
                .py(3.0)
                .radius(5.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line_soft, 0.45))
                .hover_fill(rgba(p.sea_soft))
                .on_press(|s: &mut State| {
                    s.detail_show_all_tech = !s.detail_show_all_tech;
                })
                .child(
                    text(if s.detail_show_all_tech {
                        "Hide details ^"
                    } else {
                        "Show details v"
                    })
                    .font(TY_MONO_SM)
                    .color(rgba(p.ink2)),
                ),
        );

    let mut card = card_col("detail-metadata-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading("Search Snippet", p))
                .child(
                    text(
                        detail
                            .content_type
                            .as_deref()
                            .unwrap_or("text/html")
                            .to_owned(),
                    )
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.72)),
                ),
        )
        .child(serp_preview);

    if has_alert_directives && !s.detail_show_all_tech {
        card = card.child(alert_directives);
    }

    card = card.child(toggle_bar);

    if s.detail_show_all_tech {
        let (align_txt, align_ok) =
            title_h1_alignment(detail.row.title.as_deref(), detail.row.h1.as_deref());
        let sha_txt = detail
            .raw_html_sha256
            .as_deref()
            .map(|h| format!("{}...", &h[..h.len().min(16)]))
            .unwrap_or_else(|| "Not stored".to_owned());
        let words_per_heading = detail
            .row
            .word_count
            .checked_div(detail.heading_count)
            .unwrap_or(detail.row.word_count);

        let tech_drawer = col()
            .key("detail-tech-drawer")
            .w_full()
            .pt(4.0)
            .gap(1.0)
            .child(el().w_full().h(1.0).fill(divider))
            .child(kv_row(
                "<H1>",
                h1_display,
                if h1_missing {
                    "Missing".to_owned()
                } else {
                    format!("{} headings", detail.heading_count)
                },
                if h1_missing {
                    rgba(p.warn_soft)
                } else {
                    rgba(p.sunk)
                },
                if h1_missing {
                    rgba(p.warn)
                } else {
                    rgba(p.muted)
                },
                false,
            ))
            .child(el().w_full().h(1.0).fill(divider))
            .child(kv_row(
                "<CANONICAL>",
                canon_str.to_owned(),
                if canon_mismatch {
                    "Mismatch".to_owned()
                } else if detail.canonical_url.is_some() {
                    "Self".to_owned()
                } else {
                    "None".to_owned()
                },
                if canon_mismatch {
                    rgba(p.coral_soft)
                } else {
                    rgba(p.sunk)
                },
                if canon_mismatch {
                    rgba(p.coral)
                } else {
                    rgba(p.muted)
                },
                true,
            ))
            .child(el().w_full().h(1.0).fill(divider))
            .child(kv_row(
                "ROBOTS",
                robots_str.to_owned(),
                if robots_problem {
                    "Blocked".to_owned()
                } else {
                    "Indexable".to_owned()
                },
                if robots_problem {
                    rgba(p.coral_soft)
                } else {
                    rgba(p.sunk)
                },
                if robots_problem {
                    rgba(p.coral)
                } else {
                    rgba(p.muted)
                },
                true,
            ))
            .child(el().w_full().h(1.0).fill(divider))
            .child(kv_row(
                "SCHEMA / LD",
                schema_str,
                format!("{} types", detail.json_ld_types.len()),
                rgba(p.sunk),
                rgba(p.muted),
                true,
            ))
            .child(el().w_full().h(1.0).fill(divider))
            .child(kv_row(
                "CADENCE",
                format!(
                    "{words_per_heading}w / heading · {align_txt}"
                ),
                if align_ok { "Aligned" } else { "Diverges" }.to_owned(),
                if align_ok {
                    rgba(p.sunk)
                } else {
                    rgba(p.warn_soft)
                },
                if align_ok {
                    rgba(p.muted)
                } else {
                    rgba(p.warn)
                },
                false,
            ))
            .child(el().w_full().h(1.0).fill(divider))
            .child(kv_row(
                "HTML SHA",
                sha_txt,
                if detail.has_raw_snapshot {
                    "Saved"
                } else {
                    "None"
                }
                .to_owned(),
                rgba(p.sunk),
                rgba(p.muted),
                true,
            ));

        card = card.child(tech_drawer);
    }

    card
}

fn detail_bot_path_card(
    s: &State,
    hops: &[PathHop],
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let is_orphan = is_orphan_hops(hops);

    let mut body = col().w_full().gap(5.0);
    if hops.is_empty() {
        body = body.child(
            text("No crawl path recorded for this URL.")
                .font(TY_LABEL)
                .color(rgba(p.muted)),
        );
    } else if is_orphan {
        body = body.child(
            text("Not reachable from homepage D0 via crawled links (discovered via XML sitemap).")
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        );
    } else {
        for (idx, hop) in hops.iter().enumerate() {
            let is_last = idx + 1 == hops.len();
            let hop_pid = hop.page_id;
            let hop_row = row()
                .key(format!("detail-hop-{idx}"))
                .role("button")
                .label(format!("Inspect {}", hop.url))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(9.0)
                .py(6.0)
                .gap(9.0)
                .center_y()
                .radius(6.0)
                .fill(if is_last {
                    rgba(p.sea_soft)
                } else {
                    rgba(p.sunk)
                })
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| {
                    if let Some(pid) = hop_pid {
                        s.open_page_in_pane(pane, pid, OpenHint::Auto);
                    }
                })
                .child(
                    text(format!("D{}", hop.depth))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .w(24.0),
                )
                .child(status_badge(hop.status_code, 0, p))
                .child(
                    text(short_url_path(&hop.url))
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(format!("\"{}\"", hop.anchor_text))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .truncate(),
                );
            body = body.child(hop_row);
        }
    }

    card_col("detail-bot-path-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading("Shortest Crawl Path from D0", p))
                .child(
                    text(if is_orphan {
                        "Unlinked".to_owned()
                    } else {
                        format!(
                            "{} hop{}",
                            hops.len().saturating_sub(1),
                            if hops.len() == 2 { "" } else { "s" }
                        )
                    })
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.78)),
                ),
        )
        .child(body)
}

fn detail_redirect_card(s: &State, detail: &PageInspectorData, p: InkwakePalette) -> El {
    let mut hops_col = col().w_full().gap(5.0);
    for (idx, hop) in detail.redirect_chain.iter().enumerate() {
        hops_col = hops_col.child(
            row()
                .key(format!("redir-hop-{idx}"))
                .w_full()
                .px(10.0)
                .py(6.0)
                .gap(10.0)
                .center_y()
                .radius(6.0)
                .fill(rgba(p.warn_soft))
                .child(status_badge(hop.status_code, 0, p))
                .child(
                    text(hop.url.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                ),
        );
    }
    hops_col = hops_col.child(
        row()
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(10.0)
            .center_y()
            .radius(6.0)
            .fill(rgba(p.good_soft))
            .child(status_badge(detail.row.status_code, 0, p))
            .child(
                text(format!("Final: {}", detail.row.final_url))
                    .font(TY_MONO_SM)
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            ),
    );

    card_col("detail-redirect-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading("Redirect Chain", p))
                .child(
                    text(format!("{} hop(s)", detail.redirect_chain.len()))
                        .font(TY_MONO_SM)
                        .color(rgba(p.warn)),
                ),
        )
        .child(hops_col)
}

/// Right Rail: Calm supporting telemetry + content/schema/links pulse + optional evolution + cloud sync.
#[allow(clippy::too_many_arguments)]
fn detail_right_column(
    s: &State,
    detail: &PageInspectorData,
    hops: &[PathHop],
    history: &PageHistoryReport,
    content: Option<&ContentAnalysis>,
    structured: Option<&StructuredDataAnalysis>,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let rail_w = if vp.width >= 1340.0 {
        360.0
    } else if vp.width >= 1120.0 {
        310.0
    } else {
        280.0
    };

    let mut rail = col()
        .w_full()
        .pr(6.0)
        .pb(6.0)
        .gap(12.0)
        .child(detail_telemetry_card(s, detail, hops, history, pane, p))
        .child(detail_pulse_card(s, detail, content, structured, pane, p));

    if history.snapshots.len() >= 2 {
        rail = rail.child(detail_evolution_preview_card(s, detail, history, pane, p));
    }

    vscroll_keyed(
        rail.child(detail_cloud_card(s, detail, pane, p))
            .w(rail_w)
            .h_full()
            .min_h(0.0),
        pane_scroll_key("detail-right-scroll", pane),
        p,
    )
}

/// Compact Right-Rail summary card linking directly to Content, Schema & Rich, and Outgoing Links.
fn detail_pulse_card(
    s: &State,
    detail: &PageInspectorData,
    content: Option<&ContentAnalysis>,
    structured: Option<&StructuredDataAnalysis>,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let divider = with_alpha(p.line_soft, 0.38);

    // 1. Content summary
    let (content_txt, content_c) = match content.filter(|c| c.has_source_html) {
        Some(ca) => (
            format!(
                "{}% signal · {} sections · {}w",
                ca.signal_ratio_pct,
                ca.sections.len(),
                ca.body_words
            ),
            if ca.signal_ratio_pct < 50 {
                rgba(p.warn)
            } else {
                rgba(p.ink2)
            },
        ),
        None => (
            format!("{}w · {} headings", detail.row.word_count, detail.heading_count),
            with_alpha(p.muted, 0.84),
        ),
    };

    // 2. Schema & Rich summary
    let (schema_txt, schema_c) = match structured.filter(|sd| sd.has_source_html) {
        Some(sd) if sd.syntax_error_count > 0 => (
            format!(
                "{}/100 · {} syntax error{}",
                sd.health_score,
                sd.syntax_error_count,
                if sd.syntax_error_count == 1 { "" } else { "s" }
            ),
            rgba(p.coral),
        ),
        Some(sd) => {
            let rich_n = sd.eligible_rich_count();
            let c = if sd.error_count() > 0 {
                rgba(p.coral)
            } else if sd.warning_count() > 0 {
                rgba(p.warn)
            } else {
                rgba(p.good)
            };
            (
                format!(
                    "{}/100 · {} entities · {} rich",
                    sd.health_score,
                    sd.entities.len(),
                    rich_n
                ),
                c,
            )
        }
        None => {
            if !detail.json_ld_types.is_empty() {
                (
                    format!("{} JSON-LD type(s)", detail.json_ld_types.len()),
                    rgba(p.ink2),
                )
            } else {
                ("No structured data parsed".to_owned(), with_alpha(p.muted, 0.80))
            }
        }
    };

    // 3. Link Health summary (highlights 3xx in amber and 4xx in coral)
    let pulse = outlink_pulse_counts(detail);
    let mut link_spans = row().w_full().gap(5.0).center_y();
    if detail.outlinks.is_empty() {
        link_spans = link_spans.child(
            text("0 outgoing links")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.80)),
        );
    } else {
        let mut need_sep = false;
        let push_sep = |r: El| {
            r.child(
                text("·")
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.60)),
            )
        };
        if pulse.ok > 0 || (pulse.redirects == 0 && pulse.broken == 0 && pulse.unchecked == 0) {
            link_spans = link_spans.child(
                text(format!("{} ok", pulse.ok))
                    .font(TY_MONO_SM)
                    .color(if pulse.ok > 0 {
                        rgba(p.good)
                    } else {
                        with_alpha(p.muted, 0.78)
                    }),
            );
            need_sep = true;
        }
        if pulse.redirects > 0 {
            if need_sep {
                link_spans = push_sep(link_spans);
            }
            link_spans = link_spans.child(
                text(format!("{} 3xx", pulse.redirects))
                    .font(TY_MONO_SM)
                    .color(rgba(p.warn)),
            );
            need_sep = true;
        }
        if pulse.broken > 0 {
            if need_sep {
                link_spans = push_sep(link_spans);
            }
            link_spans = link_spans.child(
                text(format!("{} 4xx", pulse.broken))
                    .font(TY_MONO_SM)
                    .color(rgba(p.coral)),
            );
            need_sep = true;
        }
        if pulse.unchecked > 0 {
            if need_sep {
                link_spans = push_sep(link_spans);
            }
            link_spans = link_spans.child(
                text(format!("{} unchecked", pulse.unchecked))
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.78)),
            );
        }
    }

    let pulse_row = |key: &'static str,
                     eyebrow: &'static str,
                     a11y: &'static str,
                     target: PageSection,
                     body: El| {
        col()
            .key(key)
            .role("button")
            .label(a11y)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .px(8.0)
            .py(6.0)
            .gap(3.0)
            .radius(6.0)
            .hover_fill(rgba(p.sunk))
            .on_press(move |s: &mut State| {
                s.set_page_section_in_pane(pane, target);
            })
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        text(eyebrow)
                            .font(TY_EYEBROW)
                            .color(with_alpha(p.muted, 0.82)),
                    )
                    .child(text("->").font(TY_MONO_SM).color(rgba(p.sea))),
            )
            .child(body)
    };

    card_col("detail-pulse-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(6.0)
        .child(calm_heading("Content, Schema & Links Pulse", p))
        .child(pulse_row(
            "pulse-jump-content",
            "CONTENT",
            "Open Content Structure tab",
            PageSection::Content,
            text(content_txt)
                .font(TY_MONO_SM)
                .color(content_c)
                .w_full()
                .truncate(),
        ))
        .child(el().w_full().h(1.0).fill(divider))
        .child(pulse_row(
            "pulse-jump-schema",
            "SCHEMA & RICH",
            "Open Schema & Rich Results tab",
            PageSection::Schema,
            text(schema_txt)
                .font(TY_MONO_SM)
                .color(schema_c)
                .w_full()
                .truncate(),
        ))
        .child(el().w_full().h(1.0).fill(divider))
        .child(pulse_row(
            "pulse-jump-links",
            "LINK HEALTH",
            "Open Outgoing Links tab",
            PageSection::Outlinks,
            link_spans,
        ))
}

/// Consolidated Right-Rail Telemetry Card:
/// Uses muted neutral tones for normal metrics so anomalous metrics (slow TTFB, thin copy, orphan)
/// are the ONLY colored signals in the rail.
fn detail_telemetry_card(
    s: &State,
    detail: &PageInspectorData,
    hops: &[PathHop],
    history: &PageHistoryReport,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let row_d = &detail.row;
    let p50 = s.sounding.latency_histogram.p50_ms.max(1);
    let med_w = s.sounding.word_breakdown.median_words.max(1);
    let page_ms = row_d.response_time_ms;
    let page_w = row_d.word_count;
    let read_mins = ((page_w as f32) / 220.0).ceil().max(1.0) as u32;
    let is_orphan = is_orphan_hops(hops);
    let prev: Option<&PageRunDelta> = history.active_vs_previous.as_ref();

    let quiet_bar_color = with_alpha(p.ink2, if s.dark { 0.45 } else { 0.34 });

    let ttfb_ratio = (page_ms as f32 / (p50 as f32 * 3.0)).clamp(0.05, 1.0);
    let (ttfb_val_c, ttfb_bar_c) = if page_ms >= 800 {
        (rgba(p.coral), rgba(p.coral))
    } else if (page_ms as f32 / p50 as f32) >= 1.5 {
        (rgba(p.warn), rgba(p.warn))
    } else {
        (rgba(p.ink), quiet_bar_color)
    };
    let ttfb_sub = if let Some(d) = prev.filter(|d| d.ttfb_diff_ms.abs() >= 20) {
        format!("{:+}ms vs #{} · p50 {p50}ms", d.ttfb_diff_ms, d.previous_run_id)
    } else {
        format!("vs p50 {p50}ms")
    };

    let words_ratio = (page_w as f32 / (med_w as f32 * 1.6)).clamp(0.05, 1.0);
    let is_thin = page_w < 300 && row_d.status_code < 400;
    let (word_val_c, word_bar_c) = if is_thin {
        (rgba(p.warn), rgba(p.warn))
    } else {
        (rgba(p.ink), quiet_bar_color)
    };
    let words_sub = if let Some(d) = prev.filter(|d| d.word_diff.abs() >= 15) {
        format!("{:+}w vs #{} · ~{read_mins}m", d.word_diff, d.previous_run_id)
    } else {
        format!("~{read_mins} min · {} hdgs", detail.heading_count)
    };

    let bench_bar = |label: &'static str,
                     val_txt: String,
                     sub_txt: String,
                     ratio: f32,
                     val_c: Color,
                     bar_c: Color| {
        let clamped = ratio.clamp(0.05, 1.0);
        col()
            .w_full()
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        text(label)
                            .font(TY_EYEBROW)
                            .color(with_alpha(p.muted, 0.80)),
                    )
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(text(val_txt).font(TY_LABEL).color(val_c))
                            .child(
                                text(sub_txt)
                                    .font(TY_MONO_SM)
                                    .color(with_alpha(p.muted, 0.78)),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .h(5.0)
                    .radius(3.0)
                    .fill(rgba(p.sunk))
                    .child(el().grow(clamped).h_full().radius(3.0).fill(bar_c))
                    .child(el().grow((1.0 - clamped).max(0.0)).h_full()),
            )
    };

    let editorial_in = detail
        .inlinks
        .iter()
        .filter(|l| !l.in_boilerplate_landmark)
        .count();
    let imgs_total = detail.images_count;
    let imgs_with_alt = imgs_total.saturating_sub(detail.images_missing_alt);
    let divider = with_alpha(p.line_soft, 0.38);

    let depth_txt = if is_orphan {
        "SHELF (Unlinked)".to_owned()
    } else {
        format!("D{} ({} hops)", row_d.depth, row_d.depth)
    };
    let depth_c = if is_orphan || row_d.depth >= 4 {
        rgba(p.warn)
    } else {
        rgba(p.ink2)
    };

    let img_txt = if imgs_total == 0 {
        "No images".to_owned()
    } else if detail.images_missing_alt > 0 {
        format!(
            "{imgs_with_alt}/{imgs_total} alt ({} missing)",
            detail.images_missing_alt
        )
    } else {
        format!("{imgs_total}/{imgs_total} alt (100%)")
    };
    let img_c = if detail.images_missing_alt > 0 {
        rgba(p.warn)
    } else {
        with_alpha(p.muted, 0.78)
    };

    card_col("detail-benchmark-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(calm_heading("Page Telemetry", p))
        .child(bench_bar(
            "TTFB",
            format!("{page_ms}ms"),
            ttfb_sub,
            ttfb_ratio,
            ttfb_val_c,
            ttfb_bar_c,
        ))
        .child(bench_bar(
            "CONTENT",
            format!("{page_w}w"),
            words_sub,
            words_ratio,
            word_val_c,
            word_bar_c,
        ))
        .child(el().w_full().h(1.0).fill(divider))
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text("DEPTH")
                                .font(TY_EYEBROW)
                                .color(with_alpha(p.muted, 0.80)),
                        )
                        .child(text(depth_txt).font(TY_MONO_SM).color(depth_c)),
                )
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text("IMAGES")
                                .font(TY_EYEBROW)
                                .color(with_alpha(p.muted, 0.80)),
                        )
                        .child(text(img_txt).font(TY_MONO_SM).color(img_c)),
                )
                .child(
                    row()
                        .key("telemetry-jump-inlinks")
                        .role("button")
                        .label("View incoming links")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .w_full()
                        .py(2.0)
                        .radius(4.0)
                        .hover_fill(rgba(p.sunk))
                        .justify_between()
                        .center_y()
                        .on_press(move |s: &mut State| {
                            s.set_page_section_in_pane(pane, PageSection::Inlinks);
                        })
                        .child(
                            text("INCOMING")
                                .font(TY_EYEBROW)
                                .color(with_alpha(p.muted, 0.80)),
                        )
                        .child(
                            text(format!(
                                "{} in ({} editorial) ->",
                                detail.inlinks.len(),
                                editorial_in
                            ))
                            .font(TY_MONO_SM)
                            .color(rgba(p.sea)),
                        ),
                )
                .child(
                    row()
                        .key("telemetry-jump-outlinks")
                        .role("button")
                        .label("View outgoing links")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .w_full()
                        .py(2.0)
                        .radius(4.0)
                        .hover_fill(rgba(p.sunk))
                        .justify_between()
                        .center_y()
                        .on_press(move |s: &mut State| {
                            s.set_page_section_in_pane(pane, PageSection::Outlinks);
                        })
                        .child(
                            text("OUTGOING")
                                .font(TY_EYEBROW)
                                .color(with_alpha(p.muted, 0.80)),
                        )
                        .child(
                            text(format!(
                                "{} out ({} int · {} ext) ->",
                                detail.outlinks.len(),
                                row_d.internal_links_count,
                                row_d.external_links_count
                            ))
                            .font(TY_MONO_SM)
                            .color(rgba(p.sea)),
                        ),
                ),
        )
}

/// Reusable crisp GPU sparkline canvas with shaded area, ink-rimmed nodes, and active-run gold halo.
fn sparkline_canvas(
    values: Vec<f32>,
    run_ids: Vec<i64>,
    active_run_id: i64,
    line_color: Rgba8,
    dark: bool,
    p: InkwakePalette,
    height: f32,
) -> El {
    let area_fill = with_alpha(line_color, if dark { 0.22 } else { 0.14 });
    let stroke_c = rgba(line_color);
    let grid_c = with_alpha(p.line_soft, if dark { 0.24 } else { 0.34 });
    let rim_c = rgba(p.line);
    let gold_c = rgba(p.gold);

    canvas_with(move |size, _| {
        let mut shape = Shape::new();
        let w = size[0];
        let h = size[1];
        if w <= 8.0 || h <= 8.0 || values.is_empty() {
            return shape;
        }

        let pad_x = 8.0;
        let pad_top = 7.0;
        let pad_bot = 7.0;
        let plot_w = (w - pad_x * 2.0).max(4.0);
        let plot_h = (h - pad_top - pad_bot).max(4.0);
        let bottom_y = h - pad_bot;

        let mid_y = pad_top + plot_h * 0.5;
        shape = shape.stroke_svg(
            &format!("M {pad_x:.1} {mid_y:.1} L {:.1} {mid_y:.1}", w - pad_x),
            1.0,
            LineCap::Butt,
            grid_c,
        );
        shape = shape.stroke_svg(
            &format!(
                "M {pad_x:.1} {bottom_y:.1} L {:.1} {bottom_y:.1}",
                w - pad_x
            ),
            1.0,
            LineCap::Butt,
            grid_c,
        );

        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for &v in &values {
            if v < min_v {
                min_v = v;
            }
            if v > max_v {
                max_v = v;
            }
        }
        let span = max_v - min_v;

        let n = values.len();
        let mut pts = Vec::with_capacity(n);
        for (i, &v) in values.iter().enumerate() {
            let x = if n == 1 {
                w * 0.5
            } else {
                pad_x + (i as f32 / (n - 1) as f32) * plot_w
            };
            let norm = if span.abs() < 0.001 {
                0.5
            } else {
                (v - min_v) / span
            };
            let y = bottom_y - norm * plot_h;
            pts.push((x, y));
        }

        if n >= 2 {
            let mut area = format!("M {:.2} {:.2}", pts[0].0, bottom_y);
            let mut line = String::new();
            for (idx, &(x, y)) in pts.iter().enumerate() {
                area.push_str(&format!(" L {x:.2} {y:.2}"));
                if idx == 0 {
                    line.push_str(&format!("M {x:.2} {y:.2}"));
                } else {
                    line.push_str(&format!(" L {x:.2} {y:.2}"));
                }
            }
            area.push_str(&format!(" L {:.2} {:.2} Z", pts[n - 1].0, bottom_y));
            shape = shape.fill_svg(&area, area_fill);
            shape = shape.stroke_svg(&line, 2.2, LineCap::Round, stroke_c);
        }

        for (i, &(x, y)) in pts.iter().enumerate() {
            let is_active = run_ids.get(i).copied() == Some(active_run_id);
            if is_active {
                shape = shape.rounded_rect([x - 5.2, y - 5.2, 10.4, 10.4], 5.2, gold_c);
                shape = shape.rounded_rect([x - 3.6, y - 3.6, 7.2, 7.2], 3.6, rim_c);
                shape = shape.rounded_rect([x - 2.3, y - 2.3, 4.6, 4.6], 2.3, stroke_c);
            } else {
                shape = shape.rounded_rect([x - 3.2, y - 3.2, 6.4, 6.4], 3.2, rim_c);
                shape = shape.rounded_rect([x - 2.0, y - 2.0, 4.0, 4.0], 2.0, stroke_c);
            }
        }

        shape
    })
    .w_full()
    .h(height)
}

#[allow(clippy::too_many_arguments)]
fn history_sparkline_card(
    key: &'static str,
    eyebrow: &'static str,
    headline: String,
    delta_label: String,
    delta_color: Color,
    values: Vec<f32>,
    run_ids: Vec<i64>,
    active_run_id: i64,
    line_color: Rgba8,
    range_note: String,
    dark: bool,
    p: InkwakePalette,
) -> El {
    let first_id = run_ids.first().copied().unwrap_or(1);
    let last_id = run_ids.last().copied().unwrap_or(first_id);
    col()
        .key(key)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(11.0)
        .gap(5.0)
        .radius(10.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line, if dark { 0.24 } else { 0.16 }))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(text(eyebrow).font(TY_EYEBROW).color(rgba(p.muted)))
                .child(
                    text(delta_label)
                        .font(TY_MONO_SM)
                        .color(delta_color)
                        .truncate(),
                ),
        )
        .child(
            text(headline)
                .font(TY_CARD_TITLE)
                .color(rgba(p.ink))
                .truncate(),
        )
        .child(sparkline_canvas(
            values,
            run_ids,
            active_run_id,
            line_color,
            dark,
            p,
            46.0,
        ))
        .child(
            row()
                .w_full()
                .justify_between()
                .child(
                    text(format!("Run #{first_id}"))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                )
                .child(text(range_note).font(TY_MONO_SM).color(rgba(p.muted)))
                .child(
                    text(format!("Run #{last_id}"))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        )
}

fn change_item_chip(item: &PageChangeItem, p: InkwakePalette) -> El {
    let (bg, border_c, fg) = match item.direction {
        ChangeDirection::Improved => (rgba(p.good_soft), with_alpha(p.good, 0.55), rgba(p.good)),
        ChangeDirection::Regressed => (rgba(p.coral_soft), with_alpha(p.coral, 0.65), rgba(p.coral)),
        ChangeDirection::Neutral => (rgba(p.sunk), with_alpha(p.line_soft, 0.45), with_alpha(p.muted, 0.85)),
    };
    let dot_c = match item.direction {
        ChangeDirection::Improved => rgba(p.good),
        ChangeDirection::Regressed => rgba(p.coral),
        ChangeDirection::Neutral => with_alpha(p.muted, 0.65),
    };
    row()
        .px(7.5)
        .py(3.0)
        .gap(5.0)
        .center_y()
        .radius(5.0)
        .fill(bg)
        .border(1.0, border_c)
        .child(el().size(5.5, 5.5).radius(3.0).fill(dot_c))
        .child(
            text(format!("{}: {}", item.field, item.summary))
                .font(TY_MONO_SM)
                .color(fg)
                .truncate(),
        )
}

fn section_diff_chip(key: String, diff: &SectionDiff, p: InkwakePalette) -> El {
    let (bg, border_c, fg, prefix) = match diff.kind {
        SectionDiffKind::Added => (
            rgba(p.good_soft),
            with_alpha(p.good, 0.55),
            rgba(p.good),
            "+ Added",
        ),
        SectionDiffKind::Removed => (
            rgba(p.coral_soft),
            with_alpha(p.coral, 0.65),
            rgba(p.coral),
            "- Removed",
        ),
        SectionDiffKind::Edited => (
            rgba(p.sea_soft),
            with_alpha(p.sea, 0.55),
            rgba(p.sea),
            "~ Edited",
        ),
    };
    let lvl = if diff.level == 0 {
        "Lead".to_owned()
    } else {
        format!("H{}", diff.level)
    };
    let word_note = if diff.word_diff != 0 {
        format!(" ({:+}w)", diff.word_diff)
    } else {
        String::new()
    };
    let label = format!("{prefix} {lvl} \"{}\"{word_note}", diff.heading_text);

    row()
        .key(key)
        .px(7.5)
        .py(3.0)
        .gap(5.0)
        .center_y()
        .radius(5.0)
        .fill(bg)
        .border(1.0, border_c)
        .child(el().size(5.5, 5.5).radius(3.0).fill(fg))
        .child(
            text(label)
                .font(TY_MONO_SM)
                .color(fg)
                .grow(1.0)
                .shrink()
                .truncate(),
        )
}

fn schema_diff_chip(key: String, diff: &SchemaDiff, p: InkwakePalette) -> El {
    let (badge, bg, border_c, fg) = match diff.kind {
        SchemaDiffKind::Added => (
            "ADDED",
            rgba(p.good_soft),
            with_alpha(p.good, 0.55),
            rgba(p.good),
        ),
        SchemaDiffKind::Fixed => (
            "FIXED",
            rgba(p.good_soft),
            with_alpha(p.good, 0.55),
            rgba(p.good),
        ),
        SchemaDiffKind::Regressed => (
            "REGRESSED",
            rgba(p.coral_soft),
            with_alpha(p.coral, 0.65),
            rgba(p.coral),
        ),
        SchemaDiffKind::Removed => (
            "REMOVED",
            rgba(p.warn_soft),
            with_alpha(p.warn, 0.60),
            rgba(p.warn),
        ),
        SchemaDiffKind::Changed => (
            "CHANGED",
            rgba(p.sea_soft),
            with_alpha(p.sea, 0.55),
            rgba(p.sea),
        ),
    };

    row()
        .key(key)
        .px(7.5)
        .py(3.5)
        .gap(6.0)
        .center_y()
        .radius(5.0)
        .fill(bg)
        .border(1.0, border_c)
        .child(
            el().px(5.0)
                .py(1.0)
                .radius(3.5)
                .fill(rgba(p.panel))
                .border(1.0, border_c)
                .child(text(badge).font(TY_EYEBROW).color(fg)),
        )
        .child(
            text(diff.target.clone())
                .font(TY_MONO_SM)
                .color(rgba(p.ink))
                .truncate(),
        )
        .child(
            text("·")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.72)),
        )
        .child(
            text(diff.summary.clone())
                .font(TY_MONO_SM)
                .color(fg)
                .grow(1.0)
                .shrink()
                .truncate(),
        )
}

/// Compact multi-crawl evolution preview in the Right Rail (shown only when >= 2 crawls exist).
fn detail_evolution_preview_card(
    s: &State,
    detail: &PageInspectorData,
    history: &PageHistoryReport,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let (sbg, sfg) = stability_colors(&history.stability_label, p);
    let run_ids: Vec<i64> = history.snapshots.iter().map(|x| x.run_id).collect();
    let ttfb_vals: Vec<f32> = history
        .snapshots
        .iter()
        .map(|x| x.response_time_ms as f32)
        .collect();
    let first_ttfb = history
        .snapshots
        .first()
        .map(|x| x.response_time_ms)
        .unwrap_or(0);
    let last_ttfb = history
        .snapshots
        .last()
        .map(|x| x.response_time_ms)
        .unwrap_or(0);
    let ttfb_net = last_ttfb as i64 - first_ttfb as i64;
    let spark_color = if ttfb_net <= -30 {
        p.good
    } else if ttfb_net >= 60 {
        p.coral
    } else {
        p.sea
    };

    let active_transition = history
        .transition_for_run(detail.run_id)
        .or_else(|| history.transitions.last());

    let mut changes_col = col().w_full().gap(4.0);
    if let Some(tr) = active_transition {
        if tr.changes.is_empty() && tr.section_diffs.is_empty() && tr.schema_diffs.is_empty() {
            changes_col = changes_col.child(
                text(format!(
                    "No measurable changes between Run #{} and Run #{}.",
                    tr.from_run_id, tr.to_run_id
                ))
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.78)),
            );
        } else {
            changes_col = changes_col.child(
                text(format!("RUN #{} -> RUN #{}", tr.from_run_id, tr.to_run_id))
                    .font(TY_EYEBROW)
                    .color(with_alpha(p.muted, 0.80)),
            );
            for (idx, item) in tr.changes.iter().take(3).enumerate() {
                changes_col = changes_col
                    .child(change_item_chip(item, p).key(format!("evo-change-{idx}")).w_full());
            }
            for (idx, sd) in tr.section_diffs.iter().take(2).enumerate() {
                changes_col = changes_col
                    .child(section_diff_chip(format!("evo-secdiff-{idx}"), sd, p).w_full());
            }
            for (idx, scd) in tr.schema_diffs.iter().take(2).enumerate() {
                changes_col = changes_col
                    .child(schema_diff_chip(format!("evo-schemadiff-{idx}"), scd, p).w_full());
            }
        }
    }

    let mut actions = row().w_full().gap(6.0).child(
        action_button(
            "detail-evolution-open-history",
            &format!("Timeline ({}) ->", history.snapshots.len()),
            false,
            p,
        )
        .h(26.0)
        .grow(1.0)
        .on_press(move |s: &mut State| {
            s.set_page_section_in_pane(pane, PageSection::History);
        }),
    );

    if let Some(target) = comparison_target_snapshot(history, detail.row.id) {
        let target_pid = target.page_id;
        actions = actions.child(
            action_button(
                "detail-evolution-compare-btn",
                &format!("|| vs #{}", target.run_id),
                false,
                p,
            )
            .h(26.0)
            .px(9.0)
            .on_press(move |s: &mut State| {
                s.open_page_in_pane(pane, target_pid, OpenHint::InSplit);
            }),
        );
    }

    card_col("detail-evolution-preview", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(calm_heading("Page Evolution", p))
                .child(
                    el().px(7.0)
                        .py(2.0)
                        .radius(4.0)
                        .fill(sbg)
                        .child(
                            text(history.stability_label.clone())
                                .font(TY_MONO_SM)
                                .color(sfg),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .padding(8.0)
                .gap(4.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(text("TTFB TREND").font(TY_EYEBROW).color(rgba(p.muted)))
                        .child(
                            text(format!("{first_ttfb}ms -> {last_ttfb}ms ({ttfb_net:+}ms)"))
                                .font(TY_MONO_SM)
                                .color(if ttfb_net <= -30 {
                                    rgba(p.good)
                                } else if ttfb_net >= 60 {
                                    rgba(p.coral)
                                } else {
                                    rgba(p.ink2)
                                }),
                        ),
                )
                .child(sparkline_canvas(
                    ttfb_vals,
                    run_ids,
                    detail.run_id,
                    spark_color,
                    s.dark,
                    p,
                    36.0,
                )),
        )
        .child(changes_col)
        .child(actions)
}

/// Full-width dedicated Multi-Crawl Page History & Evolution tab (`PageSection::History`).
fn detail_full_history_view(
    s: &State,
    detail: &PageInspectorData,
    history: &PageHistoryReport,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let now_ms = now_unix_ms();
    let snaps = &history.snapshots;
    let (stab_bg, stab_fg) = stability_colors(&history.stability_label, p);

    let sheet = Arc::new(sheet_page_history(Some(history)));
    let spec = s.table_view_spec("page-history");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix("exp-page-history", "exp-page-history-sec", pane);

    let stability_pill = el()
        .px(8.0)
        .py(2.5)
        .radius(5.0)
        .fill(stab_bg)
        .child(
            text(history.stability_label.clone())
                .font(TY_MONO_SM)
                .color(stab_fg),
        );

    let compare_btn = snaps
        .first()
        .filter(|x| x.page_id != detail.row.id)
        .map(|earliest| {
            let baseline_pid = earliest.page_id;
            action_button(
                "history-compare-baseline",
                &format!("|| Compare vs Run #{}", earliest.run_id),
                false,
                p,
            )
            .h(26.0)
            .px(9.0)
            .on_press(move |s: &mut State| {
                s.open_page_in_pane(pane, baseline_pid, OpenHint::InSplit);
            })
        });

    let controls_bar = table_ui::table_controls_bar(
        key_prefix,
        "page-history",
        "Page Crawl History",
        sheet.clone(),
        ChartExportKind::PageHistory {
            page_id: detail.row.id,
        },
        Vec::new(),
        s,
        p,
    );

    let header_title = calm_heading(
        format!(
            "Page Evolution Across {} Crawl{}",
            snaps.len().max(1),
            if snaps.len() == 1 { "" } else { "s" }
        ),
        p,
    );
    let card_header = if vp.width < 880.0 {
        let mut action_row = row().w_full().center_y().gap(8.0);
        if let Some(btn) = compare_btn {
            action_row = action_row.child(btn);
        }
        action_row = action_row.child(spacer()).child(controls_bar);
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(header_title)
                    .child(stability_pill),
            )
            .child(action_row)
    } else {
        let mut header_right = row().gap(8.0).center_y().child(stability_pill);
        if let Some(btn) = compare_btn {
            header_right = header_right.child(btn);
        }
        header_right = header_right.child(controls_bar);
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(header_title)
            .child(header_right)
    };

    let mut content = col().w_full().gap(12.0);

    if snaps.is_empty() {
        content = content.child(
            el().w_full()
                .padding(18.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No crawl history found for this URL yet.")
                        .font(TY_LABEL)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        let run_ids: Vec<i64> = snaps.iter().map(|x| x.run_id).collect();
        let first = &snaps[0];
        let last = &snaps[snaps.len() - 1];

        let ttfb_vals: Vec<f32> = snaps.iter().map(|x| x.response_time_ms as f32).collect();
        let ttfb_net = last.response_time_ms as i64 - first.response_time_ms as i64;
        let (ttfb_delta, ttfb_dc, ttfb_line) = if snaps.len() < 2 {
            ("Baseline".to_owned(), rgba(p.muted), p.sea)
        } else if ttfb_net <= -30 {
            (format!("{ttfb_net:+}ms faster"), rgba(p.good), p.good)
        } else if ttfb_net >= 50 {
            (format!("{ttfb_net:+}ms slower"), rgba(p.coral), p.coral)
        } else {
            (format!("{ttfb_net:+}ms"), rgba(p.muted), p.sea)
        };
        let ttfb_min = snaps.iter().map(|x| x.response_time_ms).min().unwrap_or(0);
        let ttfb_max = snaps.iter().map(|x| x.response_time_ms).max().unwrap_or(0);

        let word_vals: Vec<f32> = snaps.iter().map(|x| x.word_count as f32).collect();
        let word_net = i64::from(last.word_count) - i64::from(first.word_count);
        let (word_delta, word_dc, word_line) = if snaps.len() < 2 {
            ("Baseline".to_owned(), rgba(p.muted), p.sea)
        } else if word_net >= 25 {
            (format!("{word_net:+}w"), rgba(p.good), p.sea)
        } else if word_net <= -25 {
            (format!("{word_net:+}w"), rgba(p.warn), p.warn)
        } else {
            ("Steady".to_owned(), rgba(p.muted), p.sea)
        };
        let word_min = snaps.iter().map(|x| x.word_count).min().unwrap_or(0);
        let word_max = snaps.iter().map(|x| x.word_count).max().unwrap_or(0);

        let inlink_vals: Vec<f32> = snaps.iter().map(|x| x.inlinks_count as f32).collect();
        let inlink_net = last.inlinks_count as isize - first.inlinks_count as isize;
        let depth_note = if last.depth != first.depth {
            format!(" · D{}->D{}", first.depth, last.depth)
        } else {
            String::new()
        };
        let (in_delta, in_dc, in_line) = if snaps.len() < 2 {
            (format!("D{}", last.depth), rgba(p.muted), p.sea)
        } else if inlink_net > 0 || last.depth < first.depth {
            (format!("{inlink_net:+} in{depth_note}"), rgba(p.good), p.good)
        } else if inlink_net < 0 || last.depth > first.depth {
            (format!("{inlink_net:+} in{depth_note}"), rgba(p.coral), p.coral)
        } else {
            (format!("D{} steady", last.depth), rgba(p.muted), p.sea)
        };

        let issue_vals: Vec<f32> = snaps.iter().map(|x| x.issues_count as f32).collect();
        let issue_net = last.issues_count as isize - first.issues_count as isize;
        let (iss_delta, iss_dc, iss_line) = if snaps.len() < 2 {
            ("Baseline".to_owned(), rgba(p.muted), p.warn)
        } else if issue_net < 0 {
            (format!("{} fixed", -issue_net), rgba(p.good), p.good)
        } else if issue_net > 0 {
            (format!("+{issue_net} new"), rgba(p.coral), p.coral)
        } else if last.issues_count == 0 {
            ("0 faults".to_owned(), rgba(p.good), p.good)
        } else {
            ("Unchanged".to_owned(), rgba(p.muted), p.warn)
        };

        let c_ttfb = history_sparkline_card(
            "spark-ttfb",
            "RESPONSE (TTFB)",
            format!("{}ms", last.response_time_ms),
            ttfb_delta,
            ttfb_dc,
            ttfb_vals,
            run_ids.clone(),
            detail.run_id,
            ttfb_line,
            format!("{ttfb_min}..{ttfb_max}ms"),
            s.dark,
            p,
        );
        let c_words = history_sparkline_card(
            "spark-words",
            "WORD COUNT",
            format!("{} words", last.word_count),
            word_delta,
            word_dc,
            word_vals,
            run_ids.clone(),
            detail.run_id,
            word_line,
            format!("{word_min}..{word_max}w"),
            s.dark,
            p,
        );
        let c_inlinks = history_sparkline_card(
            "spark-inlinks",
            "INLINKS & DEPTH",
            format!("{} in · D{}", last.inlinks_count, last.depth),
            in_delta,
            in_dc,
            inlink_vals,
            run_ids.clone(),
            detail.run_id,
            in_line,
            format!("{} out", last.internal_links_count),
            s.dark,
            p,
        );
        let c_issues = history_sparkline_card(
            "spark-issues",
            "ISSUES",
            format!("{} open", last.issues_count),
            iss_delta,
            iss_dc,
            issue_vals,
            run_ids,
            detail.run_id,
            iss_line,
            format!("{} crit", last.critical_count),
            s.dark,
            p,
        );

        let spark_grid = if vp.width >= 1020.0 {
            row()
                .key("history-sparkline-grid")
                .w_full()
                .gap(10.0)
                .child(c_ttfb)
                .child(c_words)
                .child(c_inlinks)
                .child(c_issues)
        } else if vp.width >= 640.0 {
            col()
                .key("history-sparkline-grid")
                .w_full()
                .gap(10.0)
                .child(row().w_full().gap(10.0).child(c_ttfb).child(c_words))
                .child(row().w_full().gap(10.0).child(c_inlinks).child(c_issues))
        } else {
            col()
                .key("history-sparkline-grid")
                .w_full()
                .gap(8.0)
                .child(c_ttfb)
                .child(c_words)
                .child(c_inlinks)
                .child(c_issues)
        };
        content = content.child(spark_grid);

        if snaps.len() == 1 {
            content = content.child(
                el().w_full()
                    .px(12.0)
                    .py(9.0)
                    .radius(8.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("Baseline crawl recorded for this URL. Re-crawl the site later to track speed, content, click depth, and HTML diffs across runs.")
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.85))
                            .w_full()
                            .wrap(),
                    ),
            );
        }

        let mut timeline = col().key("history-timeline-list").w_full().gap(8.0);
        let chips_per_row = if vp.width >= 1020.0 {
            3
        } else if vp.width >= 680.0 {
            2
        } else {
            1
        };

        let mut display_indices = filtered.matching_row_indices.clone();
        if spec.sort.is_none() {
            display_indices.reverse();
        }

        if display_indices.is_empty() {
            timeline = timeline.child(
                el().w_full()
                    .padding(14.0)
                    .radius(8.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("No crawl snapshots match the active column filters.")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            );
        }

        for orig_idx in display_indices {
            let Some(snap) = snaps.get(orig_idx) else {
                continue;
            };
            let is_viewing = snap.page_id == detail.row.id;
            let is_earliest = orig_idx == 0;
            let stamp_ts = if snap.fetched_at_unix_ms > 0 {
                snap.fetched_at_unix_ms
            } else {
                snap.started_at_unix_ms
            };
            let date_txt = format_unix_ms_short(stamp_ts);
            let rel_txt = format_relative_unix_ms(stamp_ts, now_ms);
            let stamp_str = if rel_txt.is_empty() {
                date_txt
            } else {
                format!("{date_txt} · {rel_txt}")
            };

            let mut left_meta = row()
                .gap(8.0)
                .center_y()
                .child(
                    el().px(8.0)
                        .py(2.5)
                        .radius(5.0)
                        .fill(if is_viewing {
                            rgba(p.primary_bg)
                        } else {
                            rgba(p.sunk)
                        })
                        .child(
                            text(format!("Run #{}", snap.run_id))
                                .font(TY_LABEL)
                                .color(if is_viewing {
                                    rgba(p.primary_fg)
                                } else {
                                    rgba(p.ink)
                                }),
                        ),
                )
                .child(status_badge(snap.status_code, 0, p))
                .child(text(stamp_str).font(TY_MONO_SM).color(rgba(p.muted)));

            if is_viewing {
                left_meta = left_meta.child(
                    el().px(6.5)
                        .py(2.0)
                        .radius(4.0)
                        .fill(rgba(p.sea_soft))
                        .border(1.0, rgba(p.sea))
                        .child(text("Viewing").font(TY_EYEBROW).color(rgba(p.sea))),
                );
            }

            let sha_pill = snap.raw_html_sha256.as_deref().map(|h| {
                let clean = h
                    .strip_prefix("sha256:")
                    .or_else(|| h.strip_prefix("sha256-"))
                    .or_else(|| h.strip_prefix("sha256_"))
                    .unwrap_or(h);
                format!("sha {}", &clean[..clean.len().min(7)])
            });

            let mut metrics = row()
                .gap(10.0)
                .center_y()
                .child(
                    text(format!("D{}", snap.depth))
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink)),
                )
                .child(
                    text(format!("{}ms", snap.response_time_ms))
                        .font(TY_MONO_SM)
                        .color(if snap.response_time_ms >= 800 {
                            rgba(p.coral)
                        } else if snap.response_time_ms >= 350 {
                            rgba(p.warn)
                        } else {
                            rgba(p.ink2)
                        }),
                )
                .child(
                    text(format!("{}w", snap.word_count))
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink2)),
                )
                .child(
                    text(format!("{} in", snap.inlinks_count))
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea)),
                )
                .child(
                    text(format!("{} iss", snap.issues_count))
                        .font(TY_MONO_SM)
                        .color(if snap.issues_count == 0 {
                            with_alpha(p.muted, 0.75)
                        } else if snap.critical_count > 0 {
                            rgba(p.coral)
                        } else {
                            rgba(p.warn)
                        }),
                );
            if let Some(sha) = sha_pill
                && vp.width >= 920.0
            {
                metrics = metrics.child(
                    text(sha)
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.68)),
                );
            }

            let mut top_row = row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(10.0)
                .child(left_meta)
                .child(metrics);

            if !is_viewing {
                let open_pid = snap.page_id;
                let cmp_pid = snap.page_id;
                let open_key = format!("hist-open-{}", snap.run_id);
                let cmp_key = format!("hist-compare-{}", snap.run_id);
                top_row = top_row.child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(
                            el().key(open_key)
                                .role("button")
                                .label(format!("Open Run #{}", snap.run_id))
                                .focusable(true)
                                .cursor(Cursor::Pointer)
                                .h(24.0)
                                .px(9.0)
                                .center()
                                .radius(6.0)
                                .fill(rgba(p.panel))
                                .border(
                                    1.0,
                                    with_alpha(p.line, if s.dark { 0.34 } else { 0.22 }),
                                )
                                .hover_fill(rgba(p.sunk))
                                .on_press(move |s: &mut State| {
                                    s.open_page_in_pane(pane, open_pid, OpenHint::ReplacePane);
                                })
                                .child(text("Open").font(TY_MONO_SM).color(rgba(p.ink2))),
                        )
                        .child(
                            el().key(cmp_key)
                                .role("button")
                                .label(format!("Compare Run #{} side-by-side", snap.run_id))
                                .focusable(true)
                                .cursor(Cursor::Pointer)
                                .h(24.0)
                                .px(9.0)
                                .center()
                                .radius(6.0)
                                .fill(rgba(p.sea_soft))
                                .border(1.0, with_alpha(p.sea, 0.55))
                                .hover_fill(rgba(p.sea))
                                .on_press(move |s: &mut State| {
                                    s.open_page_in_pane(pane, cmp_pid, OpenHint::InSplit);
                                })
                                .child(text("|| Compare").font(TY_MONO_SM).color(rgba(p.sea))),
                        ),
                );
            }

            let mut diff_area = col().w_full().gap(5.0);
            if is_earliest {
                diff_area = diff_area.child(
                    text("Baseline crawl (first time this URL was captured in local storage).")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.72)),
                );
            } else if let Some(tr) = history.transition_for_run(snap.run_id) {
                if tr.changes.is_empty() && tr.section_diffs.is_empty() && tr.schema_diffs.is_empty() {
                    diff_area = diff_area.child(
                        text(format!("No measurable changes vs Run #{}.", tr.from_run_id))
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.72)),
                    );
                } else {
                    for (cidx, chunk) in tr.changes.chunks(chips_per_row).enumerate() {
                        let mut r = row()
                            .key(format!("hist-chg-row-{}-{cidx}", snap.run_id))
                            .w_full()
                            .gap(6.0);
                        for (iidx, ch) in chunk.iter().enumerate() {
                            r = r.child(
                                change_item_chip(ch, p)
                                    .key(format!("hist-chg-{}-{cidx}-{iidx}", snap.run_id)),
                            );
                        }
                        r = r.child(spacer());
                        diff_area = diff_area.child(r);
                    }
                    if !tr.section_diffs.is_empty() {
                        let sec_per_row = if vp.width >= 1020.0 { 2 } else { 1 };
                        for (sidx, chunk) in tr.section_diffs.chunks(sec_per_row).enumerate() {
                            let mut r = row()
                                .key(format!("hist-secdiff-row-{}-{sidx}", snap.run_id))
                                .w_full()
                                .gap(6.0);
                            for (didx, sd) in chunk.iter().enumerate() {
                                r = r.child(
                                    section_diff_chip(
                                        format!("hist-secdiff-{}-{sidx}-{didx}", snap.run_id),
                                        sd,
                                        p,
                                    )
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(0.0),
                                );
                            }
                            for pad in chunk.len()..sec_per_row {
                                r = r.child(
                                    el().key(format!(
                                        "hist-secdiff-pad-{}-{sidx}-{pad}",
                                        snap.run_id
                                    ))
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(0.0),
                                );
                            }
                            diff_area = diff_area.child(r);
                        }
                    }
                    if !tr.schema_diffs.is_empty() {
                        let sd_per_row = if vp.width >= 1020.0 { 2 } else { 1 };
                        for (sidx, chunk) in tr.schema_diffs.chunks(sd_per_row).enumerate() {
                            let mut r = row()
                                .key(format!("hist-schemadiff-row-{}-{sidx}", snap.run_id))
                                .w_full()
                                .gap(6.0);
                            for (didx, scd) in chunk.iter().enumerate() {
                                r = r.child(
                                    schema_diff_chip(
                                        format!("hist-schemadiff-{}-{sidx}-{didx}", snap.run_id),
                                        scd,
                                        p,
                                    )
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(0.0),
                                );
                            }
                            for pad in chunk.len()..sd_per_row {
                                r = r.child(
                                    el().key(format!(
                                        "hist-schemadiff-pad-{}-{sidx}-{pad}",
                                        snap.run_id
                                    ))
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(0.0),
                                );
                            }
                            diff_area = diff_area.child(r);
                        }
                    }
                }
            }

            let run_card = col()
                .key(format!("hist-run-{}", snap.run_id))
                .w_full()
                .padding(11.0)
                .gap(7.0)
                .radius(9.0)
                .fill(if is_viewing {
                    rgba(p.sea_soft)
                } else {
                    rgba(p.panel)
                })
                .border(
                    if is_viewing { 1.5 } else { 1.0 },
                    if is_viewing {
                        rgba(p.sea)
                    } else {
                        with_alpha(p.line, if s.dark { 0.28 } else { 0.16 })
                    },
                )
                .child(top_row)
                .child(diff_area);

            timeline = timeline.child(run_card);
        }

        content = content
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        text("CHRONOLOGICAL RUN-BY-RUN DIFF TIMELINE")
                            .font(TY_EYEBROW)
                            .color(with_alpha(p.muted, 0.80)),
                    )
                    .child(
                        text("Open a snapshot or || Compare side-by-side")
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.72)),
                    ),
            )
            .child(timeline);
    }

    let mut card = card_col("detail-full-history-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(14.0)
        .gap(10.0)
        .child(card_header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-history",
        "Page Crawl History",
        sheet,
        filtered.total_rows,
        filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(vscroll_keyed(
        content.pr(4.0).grow(1.0).shrink().min_h(0.0),
        pane_scroll_key("detail-history-scroll", pane),
        p,
    ))
}

/// Full-width dedicated Incoming Links tab table.
fn detail_full_inlinks_view(
    s: &State,
    detail: &PageInspectorData,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let divider = with_alpha(p.line_soft, 0.42);
    let content_count = detail
        .inlinks
        .iter()
        .filter(|l| !l.in_boilerplate_landmark)
        .count();
    let nav_count = detail.inlinks.len().saturating_sub(content_count);

    let sheet = Arc::new(sheet_page_inlinks(Some(detail)));
    let spec = s.table_view_spec("page-inlinks");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix("exp-page-inlinks", "exp-page-inlinks-sec", pane);

    let mut list = col().w_full().gap(1.0);
    if detail.inlinks.is_empty() {
        list = list.child(
            el().w_full()
                .padding(18.0)
                .radius(8.0)
                .fill(rgba(p.warn_soft))
                .child(
                    text("Zero crawled internal pages link to this URL (orphan or sitemap-only).")
                        .font(TY_LABEL)
                        .color(rgba(p.ink)),
                ),
        );
    } else if filtered.matching_row_indices.is_empty() {
        list = list.child(
            el().w_full()
                .padding(18.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No incoming links match the active column filters.")
                        .font(TY_LABEL)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        for (display_idx, &orig_idx) in filtered.matching_row_indices.iter().take(120).enumerate() {
            let Some(inl) = detail.inlinks.get(orig_idx) else {
                continue;
            };
            if display_idx > 0 {
                list = list.child(el().w_full().h(1.0).fill(divider));
            }
            let src_url = inl.source_url.clone();
            let anchor = if inl.anchor_text.trim().is_empty() {
                "(no anchor text)".to_owned()
            } else {
                inl.anchor_text.trim().to_owned()
            };
            list = list.child(
                row()
                    .key(format!("full-inlink-{orig_idx}"))
                    .role("button")
                    .label(format!("Navigate to {}", inl.source_url))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(10.0)
                    .py(7.0)
                    .gap(12.0)
                    .center_y()
                    .radius(6.0)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        s.open_page_by_url_in_pane(pane, &src_url, OpenHint::Auto);
                    })
                    .child(
                        text(inl.source_url.clone())
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink))
                            .grow(1.4)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        row()
                            .w(98.0)
                            .center_y()
                            .child(link_status_badge(Some(&inl.status), p)),
                    )
                    .child(
                        text(format!("\"{anchor}\""))
                            .font(TY_BODY)
                            .color(rgba(p.ink2))
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        row().w(125.0).child(
                            el().px(8.0)
                                .py(2.5)
                                .radius(4.0)
                                .fill(if inl.in_boilerplate_landmark {
                                    rgba(p.sunk)
                                } else {
                                    rgba(p.sea_soft)
                                })
                                .child(
                                    text(if inl.in_boilerplate_landmark {
                                        "Nav / Chrome"
                                    } else {
                                        "Editorial Content"
                                    })
                                    .font(TY_MONO_SM)
                                    .color(if inl.in_boilerplate_landmark {
                                        rgba(p.muted)
                                    } else {
                                        rgba(p.sea)
                                    }),
                                ),
                        ),
                    ),
            );
        }
    }

    let inlinks_controls = table_ui::table_controls_bar(
        key_prefix,
        "page-inlinks",
        "Incoming Links",
        sheet.clone(),
        ChartExportKind::PageInlinks {
            page_id: detail.row.id,
        },
        Vec::new(),
        s,
        p,
    );
    let inlinks_counts = text(format!(
        "{content_count} editorial content · {nav_count} nav/chrome"
    ))
    .font(TY_MONO_SM)
    .color(rgba(p.sea));
    let inlinks_heading = calm_heading(
        format!("Incoming Internal Links ({})", detail.inlinks.len()),
        p,
    );
    let inlinks_header = if vp.width < 780.0 {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(inlinks_heading)
                    .child(inlinks_controls),
            )
            .child(inlinks_counts)
    } else {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(10.0)
            .child(inlinks_heading)
            .child(
                row()
                    .gap(10.0)
                    .center_y()
                    .child(inlinks_counts)
                    .child(inlinks_controls),
            )
    };

    let mut card = card_col("detail-full-inlinks-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(10.0)
        .child(inlinks_header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-inlinks",
        "Incoming Links",
        sheet.clone(),
        filtered.total_rows,
        filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(
        row()
            .w_full()
            .pl(10.0)
            .pr(10.0 + SCROLLBAR_GUTTER)
            .py(5.0)
            .gap(12.0)
            .center_y()
            .radius(5.0)
            .fill(rgba(p.sunk))
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-inlinks",
                    "Incoming Links",
                    sheet.clone(),
                    1,
                    "SOURCE URL",
                    false,
                    s,
                    p,
                )
                .grow(1.4)
                .shrink()
                .min_w(0.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-inlinks",
                    "Incoming Links",
                    sheet.clone(),
                    0,
                    "STATUS",
                    false,
                    s,
                    p,
                )
                .w(98.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-inlinks",
                    "Incoming Links",
                    sheet.clone(),
                    2,
                    "ANCHOR TEXT",
                    false,
                    s,
                    p,
                )
                .grow(1.0)
                .shrink()
                .min_w(0.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-inlinks",
                    "Incoming Links",
                    sheet,
                    3,
                    "PLACEMENT",
                    false,
                    s,
                    p,
                )
                .w(125.0),
            ),
    )
    .child(vscroll_keyed(
        list.grow(1.0).shrink().min_h(0.0),
        pane_scroll_key("detail-inlinks-scroll", pane),
        p,
    ))
}

/// Full-width dedicated Outgoing Links tab table with HTTP status column, filters, and live HEAD probing.
fn detail_full_outlinks_view(
    s: &State,
    detail: &PageInspectorData,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let divider = with_alpha(p.line_soft, 0.42);
    let total_count = detail.outlinks.len();
    let internal_count = detail.outlinks.iter().filter(|l| l.is_internal).count();
    let external_count = total_count.saturating_sub(internal_count);
    let redirect_count = detail
        .outlinks
        .iter()
        .filter(|l| {
            detail
                .status_for_url(&l.target_url)
                .is_some_and(LinkStatusInfo::is_redirect)
        })
        .count();
    let broken_count = detail
        .outlinks
        .iter()
        .filter(|l| {
            detail
                .status_for_url(&l.target_url)
                .is_some_and(LinkStatusInfo::is_broken)
        })
        .count();
    let unchecked_count = detail
        .outlinks
        .iter()
        .filter(|l| {
            !detail
                .status_for_url(&l.target_url)
                .is_some_and(LinkStatusInfo::is_known)
        })
        .count();

    let active_filter = s.outlink_filter;
    let sheet = Arc::new(sheet_page_outlinks(Some(detail)));
    let base_spec = s.table_view_spec("page-outlinks");
    let table_filtered = apply_table_view(&sheet, base_spec);
    let key_prefix = pane_key_prefix("exp-page-outlinks", "exp-page-outlinks-sec", pane);

    let visible_indices: Vec<usize> = table_filtered
        .matching_row_indices
        .iter()
        .copied()
        .filter(|&orig_idx| {
            let Some(l) = detail.outlinks.get(orig_idx) else {
                return false;
            };
            let st = detail.status_for_url(&l.target_url);
            match active_filter {
                OutlinkFilter::All => true,
                OutlinkFilter::Redirects => st.is_some_and(LinkStatusInfo::is_redirect),
                OutlinkFilter::Broken => st.is_some_and(LinkStatusInfo::is_broken),
                OutlinkFilter::Internal => l.is_internal,
                OutlinkFilter::External => !l.is_internal,
                OutlinkFilter::Unchecked => !st.is_some_and(LinkStatusInfo::is_known),
            }
        })
        .collect();

    let mut merged_spec = base_spec.clone();
    match active_filter {
        OutlinkFilter::All => {}
        OutlinkFilter::Redirects => {
            let mut labels: Vec<String> = Vec::new();
            for l in &detail.outlinks {
                if let Some(st) = detail.status_for_url(&l.target_url)
                    && st.is_redirect()
                {
                    let lbl = st.short_label();
                    if !labels.iter().any(|existing| existing.eq_ignore_ascii_case(&lbl)) {
                        labels.push(lbl);
                    }
                }
            }
            let op = if labels.is_empty() {
                ColumnFilterOp::NumericRange {
                    min: Some(300.0),
                    max: Some(399.0),
                }
            } else {
                ColumnFilterOp::OneOf(labels)
            };
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 0,
                column_name: "Status".to_owned(),
                op,
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Outlink Filter".to_owned(),
                "Redirects".to_owned(),
            )]);
        }
        OutlinkFilter::Broken => {
            let mut labels: Vec<String> = Vec::new();
            for l in &detail.outlinks {
                if let Some(st) = detail.status_for_url(&l.target_url)
                    && st.is_broken()
                {
                    let lbl = st.short_label();
                    if !labels.iter().any(|existing| existing.eq_ignore_ascii_case(&lbl)) {
                        labels.push(lbl);
                    }
                }
            }
            let op = if labels.is_empty() {
                ColumnFilterOp::NumericRange {
                    min: Some(400.0),
                    max: Some(599.0),
                }
            } else {
                ColumnFilterOp::OneOf(labels)
            };
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 0,
                column_name: "Status".to_owned(),
                op,
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Outlink Filter".to_owned(),
                "Broken".to_owned(),
            )]);
        }
        OutlinkFilter::Internal => {
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 5,
                column_name: "Type".to_owned(),
                op: ColumnFilterOp::OneOf(vec!["Internal".to_owned()]),
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Outlink Filter".to_owned(),
                "Internal".to_owned(),
            )]);
        }
        OutlinkFilter::External => {
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 5,
                column_name: "Type".to_owned(),
                op: ColumnFilterOp::OneOf(vec!["External".to_owned()]),
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Outlink Filter".to_owned(),
                "External".to_owned(),
            )]);
        }
        OutlinkFilter::Unchecked => {
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 0,
                column_name: "Status".to_owned(),
                op: ColumnFilterOp::OneOf(vec!["Unchecked".to_owned()]),
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Outlink Filter".to_owned(),
                "Unchecked".to_owned(),
            )]);
        }
    }

    let mut list = col().w_full().gap(1.0);
    if detail.outlinks.is_empty() {
        list = list.child(
            el().w_full()
                .padding(18.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No outgoing links extracted from this page.")
                        .font(TY_LABEL)
                        .color(rgba(p.muted)),
                ),
        );
    } else if visible_indices.is_empty() {
        list = list.child(
            el().w_full()
                .padding(18.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No outgoing links match this filter.")
                        .font(TY_LABEL)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        for (display_idx, &orig_idx) in visible_indices.iter().take(120).enumerate() {
            let Some(outl) = detail.outlinks.get(orig_idx) else {
                continue;
            };
            if display_idx > 0 {
                list = list.child(el().w_full().h(1.0).fill(divider));
            }
            let st = detail.status_for_url(&outl.target_url);
            let tgt_url = outl.target_url.clone();
            let is_int = outl.is_internal;
            let anchor = if outl.anchor_text.trim().is_empty() {
                "(no anchor text)".to_owned()
            } else {
                outl.anchor_text.trim().to_owned()
            };
            let rel_txt = if outl.rel.trim().is_empty() {
                "follow".to_owned()
            } else {
                outl.rel.trim().to_owned()
            };
            let redirect_final = st
                .filter(|x| x.is_redirect())
                .and_then(|x| x.final_url.as_deref())
                .filter(|fu| !fu.is_empty() && *fu != outl.target_url.as_str());

            let target_cell = if let Some(fin) = redirect_final {
                col()
                    .grow(1.4)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(outl.target_url.clone())
                            .font(TY_MONO_SM)
                            .color(if is_int { rgba(p.ink) } else { rgba(p.muted) })
                            .w_full()
                            .truncate(),
                    )
                    .child(
                        text(format!("-> {fin}"))
                            .font(TY_MONO_SM)
                            .color(rgba(p.warn))
                            .w_full()
                            .truncate(),
                    )
            } else {
                text(outl.target_url.clone())
                    .font(TY_MONO_SM)
                    .color(if is_int { rgba(p.ink) } else { rgba(p.muted) })
                    .grow(1.4)
                    .shrink()
                    .truncate()
            };

            let mut row_el = row()
                .key(format!("full-outlink-{orig_idx}"))
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(12.0)
                .center_y()
                .radius(6.0);
            if is_int {
                row_el = row_el
                    .role("button")
                    .label(format!("Navigate to {}", outl.target_url))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        s.open_page_by_url_in_pane(pane, &tgt_url, OpenHint::Auto);
                    });
            }
            list = list.child(
                row_el
                    .child(target_cell)
                    .child(
                        row()
                            .w(104.0)
                            .center_y()
                            .child(link_status_badge(st, p)),
                    )
                    .child(
                        text(format!("\"{anchor}\""))
                            .font(TY_BODY)
                            .color(rgba(p.ink2))
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        text(rel_txt)
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .w(72.0)
                            .truncate(),
                    )
                    .child(
                        row().w(125.0).child(
                            el().px(8.0)
                                .py(2.5)
                                .radius(4.0)
                                .fill(if is_int {
                                    rgba(p.sea_soft)
                                } else {
                                    rgba(p.sunk)
                                })
                                .child(
                                    text(if !is_int {
                                        "External"
                                    } else if outl.in_boilerplate_landmark {
                                        "Internal · Nav"
                                    } else {
                                        "Internal · Content"
                                    })
                                    .font(TY_MONO_SM)
                                    .color(if is_int { rgba(p.sea) } else { rgba(p.muted) }),
                                ),
                        ),
                    ),
            );
        }
    }

    let filter_pill = |key: &'static str,
                       lbl: String,
                       target: OutlinkFilter,
                       accent: Rgba8,
                       accent_soft: Rgba8,
                       emphasize: bool| {
        let is_active = active_filter == target;
        if emphasize && !is_active {
            el().key(key)
                .role("button")
                .label(lbl.clone())
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(24.0)
                .px(9.0)
                .center()
                .radius(999.0)
                .fill(rgba(accent_soft))
                .border(1.0, with_alpha(accent, 0.55))
                .hover_fill(rgba(p.sunk))
                .on_press(move |s: &mut State| s.set_outlink_filter(target))
                .child(text(lbl).font(TY_LABEL).color(rgba(accent)))
        } else {
            pill(key, &lbl, is_active, accent, accent_soft, p)
                .h(24.0)
                .px(9.0)
                .on_press(move |s: &mut State| s.set_outlink_filter(target))
        }
    };

    let p_all = filter_pill(
        "outlink-filter-all",
        format!("All ({total_count})"),
        OutlinkFilter::All,
        p.sea,
        p.sea_soft,
        false,
    );
    let p_redir = filter_pill(
        "outlink-filter-redirects",
        format!("3xx Redirects ({redirect_count})"),
        OutlinkFilter::Redirects,
        p.warn,
        p.warn_soft,
        redirect_count > 0,
    );
    let p_broken = filter_pill(
        "outlink-filter-broken",
        format!("4xx/5xx Broken ({broken_count})"),
        OutlinkFilter::Broken,
        p.coral,
        p.coral_soft,
        broken_count > 0,
    );
    let p_int = filter_pill(
        "outlink-filter-internal",
        format!("Internal ({internal_count})"),
        OutlinkFilter::Internal,
        p.sea,
        p.sea_soft,
        false,
    );
    let p_ext = filter_pill(
        "outlink-filter-external",
        format!("External ({external_count})"),
        OutlinkFilter::External,
        p.sea,
        p.sea_soft,
        false,
    );
    let p_unchk = filter_pill(
        "outlink-filter-unchecked",
        format!("Unchecked ({unchecked_count})"),
        OutlinkFilter::Unchecked,
        p.muted,
        p.sunk,
        false,
    );

    let filter_bar = if vp.width < 700.0 {
        col()
            .key("outlinks-filter-bar")
            .w_full()
            .gap(5.0)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(p_all)
                    .child(p_redir)
                    .child(p_broken)
                    .child(spacer()),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(p_int)
                    .child(p_ext)
                    .child(p_unchk)
                    .child(spacer()),
            )
    } else {
        row()
            .key("outlinks-filter-bar")
            .w_full()
            .gap(6.0)
            .center_y()
            .child(p_all)
            .child(p_redir)
            .child(p_broken)
            .child(p_int)
            .child(p_ext)
            .child(p_unchk)
    };

    let can_probe = !s.link_probe_in_progress && unchecked_count > 0;
    let probe_lbl = if s.link_probe_in_progress {
        "Checking...".to_owned()
    } else if unchecked_count > 0 {
        format!("Check Unchecked ({unchecked_count})")
    } else {
        "All Checked".to_owned()
    };
    let mut probe_btn = action_button("outlinks-probe-btn", &probe_lbl, false, p)
        .h(26.0)
        .px(10.0)
        .focusable(can_probe)
        .cursor(if can_probe {
            Cursor::Pointer
        } else {
            Cursor::Default
        });
    if can_probe {
        probe_btn = probe_btn.on_press(move |s: &mut State| {
            s.probe_unchecked_outlinks_for_pane(pane);
        });
    }

    let outlinks_controls = row()
        .key(format!("{key_prefix}-table-controls"))
        .gap(5.0)
        .center_y()
        .child(table_ui::table_filter_trigger_btn(
            key_prefix,
            "page-outlinks",
            "Outgoing Links".to_owned(),
            sheet.clone(),
            base_spec,
            p,
        ))
        .child(export_ui::chart_export_bar_filtered(
            key_prefix,
            ChartExportKind::PageOutlinks {
                page_id: detail.row.id,
            },
            merged_spec,
            p,
        ));

    let outlinks_heading = calm_heading(format!("Outgoing Links ({total_count})"), p);
    let outlinks_counts = text(format!(
        "{internal_count} internal · {external_count} external"
    ))
    .font(TY_MONO_SM)
    .color(rgba(p.sea));

    let outlinks_header = if vp.width < 920.0 {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(outlinks_heading)
                    .child(outlinks_counts),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(probe_btn)
                    .child(outlinks_controls),
            )
    } else {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(10.0)
            .child(outlinks_heading)
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(outlinks_counts)
                    .child(probe_btn)
                    .child(outlinks_controls),
            )
    };

    let mut card = card_col("detail-full-outlinks-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(10.0)
        .child(outlinks_header)
        .child(filter_bar);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-outlinks",
        "Outgoing Links",
        sheet.clone(),
        total_count,
        visible_indices.len(),
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(
        row()
            .w_full()
            .pl(10.0)
            .pr(10.0 + SCROLLBAR_GUTTER)
            .py(5.0)
            .gap(12.0)
            .center_y()
            .radius(5.0)
            .fill(rgba(p.sunk))
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-outlinks",
                    "Outgoing Links",
                    sheet.clone(),
                    1,
                    "TARGET URL",
                    false,
                    s,
                    p,
                )
                .grow(1.4)
                .shrink()
                .min_w(0.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-outlinks",
                    "Outgoing Links",
                    sheet.clone(),
                    0,
                    "STATUS",
                    false,
                    s,
                    p,
                )
                .w(104.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-outlinks",
                    "Outgoing Links",
                    sheet.clone(),
                    3,
                    "ANCHOR TEXT",
                    false,
                    s,
                    p,
                )
                .grow(1.0)
                .shrink()
                .min_w(0.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-outlinks",
                    "Outgoing Links",
                    sheet.clone(),
                    4,
                    "REL",
                    false,
                    s,
                    p,
                )
                .w(72.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-outlinks",
                    "Outgoing Links",
                    sheet,
                    5,
                    "TYPE",
                    false,
                    s,
                    p,
                )
                .w(125.0),
            ),
    )
    .child(vscroll_keyed(
        list.grow(1.0).shrink().min_h(0.0),
        pane_scroll_key("detail-outlinks-scroll", pane),
        p,
    ))
}

/// Cloud Search Console card:
/// - Connected with GSC metrics: clean data card + cannibalization partner jump.
/// - Disconnected: whisper-quiet ghost link (never competes visually with page findings!).
fn detail_cloud_card(
    s: &State,
    detail: &PageInspectorData,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    if let Some(ov) = &detail.overlay {
        let mut c = card_col("detail-cloud-card", s.dark, p)
            .w_full()
            .padding(14.0)
            .gap(9.0)
            .border(1.0, with_alpha(p.gold, if s.dark { 0.42 } else { 0.48 }))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(calm_heading("Search Console", p))
                    .child(text("Synced").font(TY_MONO_SM).color(rgba(p.good))),
            )
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .child(
                        col()
                            .grow(1.0)
                            .child(text("28D CLICKS").font(TY_EYEBROW).color(rgba(p.muted)))
                            .child(
                                text(
                                    ov.gsc_clicks_28d
                                        .map(|v| v.to_string())
                                        .unwrap_or_else(|| "-".into()),
                                )
                                .font(TY_HERO)
                                .color(rgba(p.ink)),
                            ),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .child(text("AVG POS").font(TY_EYEBROW).color(rgba(p.muted)))
                            .child(
                                text(
                                    ov.avg_position
                                        .map(|v| format!("{v:.1}"))
                                        .unwrap_or_else(|| "-".into()),
                                )
                                .font(TY_HERO)
                                .color(rgba(p.sea)),
                            ),
                    ),
            )
            .child(
                text(format!(
                    "Impressions: {} · Suggested links: {}",
                    ov.gsc_impressions_28d
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".into()),
                    ov.suggested_section_links
                ))
                .font(TY_MONO_SM)
                .color(rgba(p.ink2)),
            );

        if let Some(comp) = &ov.cannibalizing_with {
            let comp_url = comp.clone();
            c = c.child(
                col()
                    .key("detail-cannib-jump")
                    .role("button")
                    .label("Inspect competing URL")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .padding(9.0)
                    .gap(2.0)
                    .radius(6.0)
                    .fill(rgba(p.coral_soft))
                    .on_press(move |s: &mut State| {
                        s.open_page_by_url_in_pane(pane, &comp_url, OpenHint::InSplit);
                    })
                    .child(
                        text("CANNIBALIZATION PARTNER (CLICK TO COMPARE)")
                            .font(TY_EYEBROW)
                            .color(rgba(p.coral)),
                    )
                    .child(
                        text(comp.clone())
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink))
                            .truncate(),
                    ),
            );
        }
        return c;
    }

    let connected = !matches!(s.app.cloud_state(), CloudConnectionState::OfflineOss);
    if connected {
        return col()
            .key("detail-cloud-card")
            .w_full()
            .px(12.0)
            .py(10.0)
            .radius(10.0)
            .border(1.0, with_alpha(p.line_soft, 0.35))
            .child(
                text("Search Console · 0 clicks recorded in 28d window")
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.72))
                    .w_full()
                    .wrap(),
            );
    }

    // Disconnected: intentionally whisper-quiet ghost card so attention stays on page faults.
    col()
        .key("detail-cloud-card")
        .role("button")
        .label("Connect Cloud Sync for Search Console clicks")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(3.0)
        .radius(10.0)
        .fill(with_alpha(p.sunk, if s.dark { 0.40 } else { 0.50 }))
        .border(1.0, with_alpha(p.line_soft, if s.dark { 0.32 } else { 0.42 }))
        .hover_fill(rgba(p.sunk))
        .on_press(|s: &mut State| s.open_connect_modal(UnlockIntent::GscClicks))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("SEARCH CONSOLE (OFFLINE)")
                        .font(TY_EYEBROW)
                        .color(with_alpha(p.muted, 0.75)),
                )
                .child(
                    text("Connect ->")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.sea, 0.85)),
                ),
        )
        .child(
            text("Overlay 28d GSC clicks, cannibalization, and section links (0 fetch credits).")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.72))
                .w_full()
                .wrap(),
        )
}
