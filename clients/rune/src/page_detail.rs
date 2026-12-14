use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use crawl_app_api::{
    ChangeDirection, CheckStatus, CloudConnectionState, InkwakePalette, IssueSeverity, OpenHint,
    PageChangeItem, PageDigest, PageHistoryReport, PageInspectorData, PageRunDelta,
    PageRunSnapshot, PageSection, PaneSlot, PathHop, Rgba8, WorkspaceRoute,
    format_relative_unix_ms, format_unix_ms_short, human_issue_label, short_url_path,
};
use rune::shape::{LineCap, Shape};
use rune::{Color, Cursor, El, ScrollSpec, canvas_with, col, el, row, spacer, text};

use crate::panels;
use crate::theme::{
    LayoutTier, TY_BODY, TY_CARD_TITLE, TY_EYEBROW, TY_HERO, TY_LABEL, TY_MONO, TY_MONO_SM,
    TY_PAGE_TITLE, TY_SERP_TITLE, TY_URL_HERO, ViewportLayout, action_button, calm_heading,
    card_col, health_ring_gauge, hero_card_col, hero_pill, rgba, screentone_shape, status_badge,
    with_alpha,
};
use crate::{State, UnlockIntent};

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

/// Full-workspace (or split-pane) Page Detail View with Operator Digest + Multi-Crawl Evolution.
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
    let digest = PageDigest::compute(detail, hops, &s.sounding, Some(history));

    let nav_bar = detail_top_nav(s, route, detail, via_url, pane, p, vp);
    let hero_card = detail_hero_card(s, detail, hops, &digest, history, pane, p, vp);
    let section_tabs = detail_section_tabs_bar(detail, history, section, pane, p, vp);

    if vp.is_stacked() {
        let mut flow = col()
            .key("page-detail-stacked-flow")
            .w_full()
            .pr(6.0)
            .pb(8.0)
            .gap(vp.gap())
            .child(nav_bar)
            .child(hero_card)
            .child(section_tabs);

        match section {
            PageSection::Overview => {
                flow = flow
                    .child(detail_digest_callouts_card(s, &digest, history, pane, p))
                    .child(detail_title_and_metadata_card(s, detail, p))
                    .child(detail_content_analysis_card(s, detail, p, vp));
                if history.snapshots.len() >= 2 {
                    flow = flow.child(detail_evolution_preview_card(s, detail, history, pane, p));
                }
                if vp.tier == LayoutTier::Medium {
                    flow = flow.child(
                        row()
                            .w_full()
                            .gap(vp.gap())
                            .child(detail_issues_card(s, detail, p).grow(1.1).shrink().min_w(0.0))
                            .child(
                                detail_benchmark_card(s, detail, p)
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(0.0),
                            ),
                    );
                } else {
                    flow = flow
                        .child(detail_issues_card(s, detail, p))
                        .child(detail_benchmark_card(s, detail, p));
                }
                flow = flow.child(detail_bot_path_card(s, hops, pane, p));
                if !detail.redirect_chain.is_empty() {
                    flow = flow.child(detail_redirect_card(s, detail, p));
                }
                flow = flow
                    .child(detail_links_preview_card(s, detail, pane, p, vp))
                    .child(detail_cloud_card(s, detail, pane, p));
            }
            PageSection::Inlinks => {
                flow = flow.child(detail_full_inlinks_view(s, detail, pane, p).min_h(360.0));
            }
            PageSection::Outlinks => {
                flow = flow.child(detail_full_outlinks_view(s, detail, pane, p).min_h(360.0));
            }
            PageSection::History => {
                flow = flow.child(
                    detail_full_history_view(s, detail, history, pane, p, vp).min_h(420.0),
                );
            }
        }

        return flow
            .scroll(ScrollSpec::default())
            .key("page-detail-view")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0);
    }

    let main_body = match section {
        PageSection::Overview => row()
            .key("page-detail-columns")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(vp.gap())
            .child(detail_overview_left(
                s, detail, hops, &digest, history, pane, p, vp,
            ))
            .child(detail_right_column(s, detail, history, pane, p, vp)),
        PageSection::Inlinks => detail_full_inlinks_view(s, detail, pane, p),
        PageSection::Outlinks => detail_full_outlinks_view(s, detail, pane, p),
        PageSection::History => detail_full_history_view(s, detail, history, pane, p, vp),
    };

    col()
        .key("page-detail-view")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(nav_bar)
        .child(hero_card)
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
                .h(26.0)
                .px(8.0)
                .on_press(move |s: &mut State| s.step_page_in_pane(pane, -1)),
        )
        .child(
            action_button("detail-next-page", "Next >", false, p)
                .h(26.0)
                .px(8.0)
                .on_press(move |s: &mut State| s.step_page_in_pane(pane, 1)),
        );

    if !s.workspace.is_split() && vp.width >= 820.0 {
        right = right.child(
            action_button("detail-compare-split", "|| Compare", false, p)
                .h(26.0)
                .px(9.0)
                .on_press(move |s: &mut State| s.compare_page_in_split(pane)),
        );
    }

    right = right.child(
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
        .h(26.0)
        .px(10.0)
        .on_press(move |s: &mut State| {
            s.reverify_single_page(url_verify.clone());
        }),
    );

    panels::structural_path_bar(route, via_url, pane, p, vp, right)
}

#[allow(clippy::too_many_arguments)]
fn detail_hero_card(
    s: &State,
    detail: &PageInspectorData,
    hops: &[PathHop],
    digest: &PageDigest,
    history: &PageHistoryReport,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let row_d = &detail.row;
    let p50 = s.sounding.latency_histogram.p50_ms.max(1);
    let slow_ratio = row_d.response_time_ms as f32 / p50 as f32;
    let ttfb_color = if row_d.response_time_ms >= 800 {
        rgba(p.coral)
    } else if row_d.response_time_ms >= 350 {
        rgba(p.warn)
    } else {
        rgba(p.good)
    };

    let redirected = detail.row.final_url != detail.row.url;
    let is_unlinked = hops.len() == 1
        && hops[0]
            .anchor_text
            .to_ascii_lowercase()
            .contains("orphan");

    let page_title = row_d
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or("(Untitled page)");
    let read_mins = ((row_d.word_count as f32) / 220.0).ceil().max(1.0) as u32;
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

    let role_pill = el()
        .px(7.5)
        .py(2.0)
        .radius(5.0)
        .fill(rgba(p.sea_soft))
        .border(1.0, with_alpha(p.sea, 0.42))
        .child(
            text(digest.role_label.clone())
                .font(TY_MONO_SM)
                .color(rgba(p.sea)),
        );

    let mut headline_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(status_badge(row_d.status_code, row_d.redirect_hops, p))
        .child(role_pill)
        .child(
            text(page_title.to_owned())
                .font(TY_PAGE_TITLE)
                .color(rgba(p.ink))
                .skew_xy(-0.045, 0.0)
                .grow(1.0)
                .shrink()
                .truncate(),
        );

    if history.snapshots.len() >= 2 && vp.width >= 760.0 {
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
        } else if vp.width >= 1120.0 {
            format!(
                "{} crawls (#{}..#{}) · {}",
                history.snapshots.len(),
                first_id,
                last_id,
                history.stability_label
            )
        } else {
            format!(
                "{} crawls · {}",
                history.snapshots.len(),
                history.stability_label
            )
        };
        headline_row = headline_row.child(
            el().key("hero-evolution-pill")
                .role("button")
                .label("Open multi-crawl page history")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(8.5)
                .py(3.0)
                .radius(6.0)
                .fill(ebg)
                .border(1.0, efg)
                .on_press(move |s: &mut State| {
                    s.set_page_section_in_pane(pane, PageSection::History);
                })
                .child(text(badge_txt).font(TY_MONO_SM).color(efg)),
        );
    } else if detail.has_raw_snapshot && vp.width >= 820.0 {
        headline_row = headline_row.child(
            el().px(7.5)
                .py(2.5)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line_soft, 0.5))
                .child(text("HTML Saved").font(TY_MONO_SM).color(rgba(p.muted))),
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
    if !run_stamp.is_empty() && vp.width >= 620.0 {
        url_row = url_row.child(text(run_stamp).font(TY_MONO_SM).color(rgba(p.muted)));
    }

    let mut identity_text = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(4.0)
        .child(headline_row)
        .child(url_row)
        .child(
            text(digest.executive_summary.clone())
                .font(TY_BODY)
                .color(rgba(p.ink2))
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

    let identity = row()
        .w_full()
        .gap(14.0)
        .center_y()
        .child(health_ring_gauge(digest.score, digest.tone, s.dark, p))
        .child(identity_text);

    let site_avg_d = {
        let tot = s.sounding.verdict.total_pages.max(1) as f32;
        s.sounding
            .templates
            .iter()
            .map(|t| t.avg_depth * t.total_pages as f32)
            .sum::<f32>()
            / tot
    };

    let prev: Option<&PageRunDelta> = history.active_vs_previous.as_ref();

    let stat_block = |label: &'static str, value: String, sub: String, val_color, sub_color| {
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(2.0)
            .child(text(label).font(TY_EYEBROW).color(rgba(p.muted)))
            .child(text(value).font(TY_CARD_TITLE).color(val_color).truncate())
            .child(text(sub).font(TY_MONO_SM).color(sub_color).truncate())
    };

    let (depth_sub, depth_sub_c) = if let Some(d) = prev.filter(|d| d.depth_diff != 0) {
        let prev_d = (row_d.depth as i32 - d.depth_diff).max(0);
        (
            format!("D{prev_d} -> D{} vs #{}", row_d.depth, d.previous_run_id),
            if d.depth_diff < 0 {
                rgba(p.good)
            } else {
                rgba(p.coral)
            },
        )
    } else if is_unlinked {
        ("Sitemap only".to_owned(), rgba(p.muted))
    } else {
        (format!("Site avg D{site_avg_d:.1}"), rgba(p.muted))
    };

    let (ttfb_sub, ttfb_sub_c) = if let Some(d) = prev.filter(|d| d.ttfb_diff_ms.abs() >= 20) {
        (
            format!("{:+}ms vs #{}", d.ttfb_diff_ms, d.previous_run_id),
            if d.ttfb_diff_ms < 0 {
                rgba(p.good)
            } else {
                rgba(p.coral)
            },
        )
    } else if slow_ratio >= 2.0 {
        (format!("{slow_ratio:.1}x slower than p50"), rgba(p.warn))
    } else {
        (format!("Site median {p50}ms"), rgba(p.muted))
    };

    let (content_sub, content_sub_c) = if let Some(d) = prev.filter(|d| d.word_diff.abs() >= 15) {
        (
            format!(
                "{:+}w vs #{} · {} hdgs",
                d.word_diff, d.previous_run_id, detail.heading_count
            ),
            if d.word_diff > 0 {
                rgba(p.good)
            } else {
                rgba(p.warn)
            },
        )
    } else {
        (
            format!("~{read_mins} min read · {} headings", detail.heading_count),
            rgba(p.muted),
        )
    };

    let (links_sub, links_sub_c) = if let Some(d) = prev.filter(|d| d.inlinks_diff != 0) {
        (
            format!("{:+} inlinks vs #{}", d.inlinks_diff, d.previous_run_id),
            if d.inlinks_diff > 0 {
                rgba(p.good)
            } else {
                rgba(p.warn)
            },
        )
    } else {
        (
            format!(
                "{} internal · {} ext",
                row_d.internal_links_count, row_d.external_links_count
            ),
            rgba(p.muted),
        )
    };

    let s_depth = stat_block(
        "CLICK DEPTH",
        if is_unlinked {
            "SHELF (Unlinked)".to_owned()
        } else {
            format!(
                "D{} ({} hop{})",
                row_d.depth,
                row_d.depth,
                if row_d.depth == 1 { "" } else { "s" }
            )
        },
        depth_sub,
        if is_unlinked || row_d.depth >= 4 {
            rgba(p.warn)
        } else {
            rgba(p.ink)
        },
        depth_sub_c,
    );
    let s_ttfb = stat_block(
        "RESPONSE (TTFB)",
        format!("{}ms", row_d.response_time_ms),
        ttfb_sub,
        ttfb_color,
        ttfb_sub_c,
    );
    let s_content = stat_block(
        "CONTENT",
        format!("{} words", row_d.word_count),
        content_sub,
        if row_d.word_count < 300 && row_d.status_code < 400 {
            rgba(p.warn)
        } else {
            rgba(p.ink)
        },
        content_sub_c,
    );
    let s_links = stat_block(
        "INCOMING / OUTGOING",
        format!("{} in · {} out", detail.inlinks.len(), detail.outlinks.len()),
        links_sub,
        rgba(p.ink),
        links_sub_c,
    );
    let s_imgs = stat_block(
        "IMAGES",
        format!("{} total", detail.images_count),
        if detail.images_missing_alt > 0 {
            format!("{} missing alt", detail.images_missing_alt)
        } else {
            "100% alt coverage".to_owned()
        },
        if detail.images_missing_alt > 0 {
            rgba(p.warn)
        } else {
            rgba(p.good)
        },
        if detail.images_missing_alt > 0 {
            rgba(p.warn)
        } else {
            rgba(p.muted)
        },
    );

    let stats_row = if vp.width >= 960.0 {
        row()
            .w_full()
            .pt(4.0)
            .gap(14.0)
            .center_y()
            .child(s_depth)
            .child(el().w(1.0).h(30.0).fill(with_alpha(p.line_soft, 0.55)))
            .child(s_ttfb)
            .child(el().w(1.0).h(30.0).fill(with_alpha(p.line_soft, 0.55)))
            .child(s_content)
            .child(el().w(1.0).h(30.0).fill(with_alpha(p.line_soft, 0.55)))
            .child(s_links)
            .child(el().w(1.0).h(30.0).fill(with_alpha(p.line_soft, 0.55)))
            .child(s_imgs)
    } else {
        col()
            .w_full()
            .pt(4.0)
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(s_depth)
                    .child(s_ttfb)
                    .child(s_content),
            )
            .child(row().w_full().gap(12.0).child(s_links).child(s_imgs))
    };

    // 7-point Contract Checklist Strip (chunked responsively so pills never overflow)
    let per_row = if vp.width >= 1080.0 {
        7
    } else if vp.width >= 660.0 {
        4
    } else {
        2
    };
    let mut checklist_wrap = col()
        .key("detail-contract-checklist")
        .w_full()
        .pt(2.0)
        .gap(5.0);
    for chunk in digest.checklist.chunks(per_row) {
        let mut r = row().w_full().gap(6.0);
        for chk in chunk {
            let (bg, border_c, fg) = match chk.status {
                CheckStatus::Pass => (
                    rgba(p.sunk),
                    with_alpha(p.line_soft, if s.dark { 0.40 } else { 0.55 }),
                    rgba(p.ink2),
                ),
                CheckStatus::Warn => (rgba(p.warn_soft), with_alpha(p.warn, 0.65), rgba(p.warn)),
                CheckStatus::Fail => (rgba(p.coral_soft), with_alpha(p.coral, 0.72), rgba(p.coral)),
            };
            let dot_c = match chk.status {
                CheckStatus::Pass => rgba(p.good),
                CheckStatus::Warn => rgba(p.warn),
                CheckStatus::Fail => rgba(p.coral),
            };
            r = r.child(
                row()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .px(7.0)
                    .py(3.5)
                    .gap(5.0)
                    .center_y()
                    .radius(6.0)
                    .fill(bg)
                    .border(1.0, border_c)
                    .child(el().size(6.5, 6.5).radius(4.0).fill(dot_c))
                    .child(
                        text(format!("{} · {}", chk.label, chk.value))
                            .font(TY_MONO_SM)
                            .color(fg)
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    ),
            );
        }
        checklist_wrap = checklist_wrap.child(r);
    }

    let hero_dot = if s.dark {
        with_alpha(p.sea, 0.08)
    } else {
        with_alpha(p.ink, 0.05)
    };
    hero_card_col("page-detail-hero", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(8.0)
        .shape_with(move |size, _| screentone_shape(size, hero_dot, 9.0, 1.0))
        .child(identity)
        .child(el().w_full().h(1.2).fill(with_alpha(p.line, 0.22)))
        .child(stats_row)
        .child(checklist_wrap)
}

fn detail_section_tabs_bar(
    detail: &PageInspectorData,
    history: &PageHistoryReport,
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
                    "detail-tab-inlinks",
                    if vp.is_compact() {
                        format!("In ({})", detail.inlinks.len())
                    } else {
                        format!("Incoming ({})", detail.inlinks.len())
                    },
                    PageSection::Inlinks,
                ))
                .child(tab(
                    "detail-tab-outlinks",
                    if vp.is_compact() {
                        format!("Out ({})", detail.outlinks.len())
                    } else {
                        format!("Outgoing ({})", detail.outlinks.len())
                    },
                    PageSection::Outlinks,
                ))
                .child(tab(
                    "detail-tab-history",
                    format!("History ({run_count})"),
                    PageSection::History,
                )),
        );
    if vp.width >= 960.0 {
        bar = bar.child(
            text("Alt+Left / Alt+Right for history · click links to walk graph")
                .font(TY_MONO_SM)
                .color(rgba(p.muted)),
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
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let mut stack = col()
        .key("detail-left-scroll")
        .w_full()
        .pr(6.0)
        .pb(6.0)
        .gap(12.0)
        .child(detail_digest_callouts_card(s, digest, history, pane, p))
        .child(detail_title_and_metadata_card(s, detail, p))
        .child(detail_content_analysis_card(s, detail, p, vp))
        .child(detail_bot_path_card(s, hops, pane, p));

    if !detail.redirect_chain.is_empty() {
        stack = stack.child(detail_redirect_card(s, detail, p));
    }

    stack = stack.child(detail_links_preview_card(s, detail, pane, p, vp));

    stack
        .scroll(ScrollSpec::default())
        .grow(1.55)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
}

/// Synthesized Operator Digest card: surfaces the 1-4 highest-signal non-obvious takeaways first.
fn detail_digest_callouts_card(
    s: &State,
    digest: &PageDigest,
    history: &PageHistoryReport,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let mut rows = col().w_full().gap(6.0);
    for (idx, callout) in digest.callouts.iter().enumerate() {
        let (bg, accent, fg) = check_colors(callout.status, p);
        rows = rows.child(
            row()
                .key(format!("digest-callout-{idx}"))
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(10.0)
                .center_y()
                .radius(7.0)
                .fill(bg)
                .border(1.0, with_alpha(p.line_soft, if s.dark { 0.30 } else { 0.35 }))
                .child(el().w(3.0).h(18.0).radius(2.0).fill(accent))
                .child(
                    el().w(78.0)
                        .py(2.0)
                        .center()
                        .radius(4.0)
                        .fill(rgba(p.panel))
                        .border(1.0, accent)
                        .child(text(callout.tag.clone()).font(TY_EYEBROW).color(fg)),
                )
                .child(
                    text(callout.message.clone())
                        .font(TY_BODY)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .wrap(),
                ),
        );
    }

    let mut header = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(calm_heading("Operator Digest & Key Signals", p));
    if history.snapshots.len() >= 2 {
        header = header.child(
            el().key("digest-open-history-link")
                .role("button")
                .label("Open page history")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| {
                    s.set_page_section_in_pane(pane, PageSection::History);
                })
                .child(
                    text(format!("{} crawls ->", history.snapshots.len()))
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea)),
                ),
        );
    } else {
        header = header.child(
            text(format!("Score {}/100", digest.score))
                .font(TY_MONO_SM)
                .color(rgba(p.muted)),
        );
    }

    card_col("detail-digest-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(header)
        .child(rows)
}

/// De-duplicated Search Snippet & Technical Metadata card (no 3x title/meta repetition).
fn detail_title_and_metadata_card(s: &State, detail: &PageInspectorData, p: InkwakePalette) -> El {
    let title_str = detail.row.title.as_deref().unwrap_or("(Missing <title>)");
    let title_len = detail.row.title.as_deref().map(|t| t.chars().count()).unwrap_or(0);
    let (title_badge, title_bg, title_fg) = if title_len == 0 {
        ("Title missing".to_owned(), rgba(p.coral_soft), rgba(p.coral))
    } else if title_len > 65 {
        (format!("Title {title_len}c · Long"), rgba(p.warn_soft), rgba(p.warn))
    } else if title_len < 20 {
        (format!("Title {title_len}c · Short"), rgba(p.warn_soft), rgba(p.warn))
    } else {
        (format!("Title {title_len}c · OK"), rgba(p.good_soft), rgba(p.good))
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
    let (meta_badge, meta_bg, meta_fg) = if meta_len == 0 {
        ("Meta missing".to_owned(), rgba(p.warn_soft), rgba(p.warn))
    } else if meta_len > 165 {
        (format!("Meta {meta_len}c · Long"), rgba(p.warn_soft), rgba(p.warn))
    } else {
        (format!("Meta {meta_len}c · OK"), rgba(p.good_soft), rgba(p.good))
    };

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
    let (h1_badge, h1_bg, h1_fg) = if detail.row.h1.is_some() {
        (
            format!("{} headings", detail.heading_count),
            rgba(p.good_soft),
            rgba(p.good),
        )
    } else {
        ("Missing".to_owned(), rgba(p.warn_soft), rgba(p.warn))
    };

    let canon_str = detail.canonical_url.as_deref().unwrap_or("(None)");
    let canon_mismatch = detail.issues.iter().any(|i| i.code == "canonical_mismatch");
    let (canon_badge, canon_bg, canon_fg) = if detail.canonical_url.is_none() {
        ("None".to_owned(), rgba(p.sunk), rgba(p.muted))
    } else if canon_mismatch {
        ("Mismatch".to_owned(), rgba(p.coral_soft), rgba(p.coral))
    } else {
        ("Self".to_owned(), rgba(p.good_soft), rgba(p.good))
    };

    let robots_str = detail.robots_meta.as_deref().unwrap_or("index, follow (default)");
    let noindex = robots_str.to_ascii_lowercase().contains("noindex");
    let (rob_badge, rob_bg, rob_fg) = if noindex || detail.row.status_code >= 400 {
        ("Blocked".to_owned(), rgba(p.coral_soft), rgba(p.coral))
    } else {
        ("Indexable".to_owned(), rgba(p.good_soft), rgba(p.good))
    };

    let schema_str = if detail.json_ld_types.is_empty() {
        "No JSON-LD structured data".to_owned()
    } else {
        detail.json_ld_types.join(", ")
    };

    let serp_preview = col()
        .key("detail-serp-preview")
        .w_full()
        .padding(11.0)
        .gap(4.0)
        .radius(9.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    text("SEARCH SNIPPET PREVIEW")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted)),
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
            text(display_host_crumb(&detail.row.final_url))
                .font(TY_MONO_SM)
                .color(rgba(p.good))
                .truncate(),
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

    let divider = with_alpha(p.line_soft, 0.42);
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
            .child(text(lbl).font(TY_EYEBROW).color(rgba(p.muted)).w(96.0))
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

    card_col("detail-metadata-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading("Search Snippet & Technical Directives", p))
                .child(
                    text(
                        detail
                            .content_type
                            .as_deref()
                            .unwrap_or("text/html")
                            .to_owned(),
                    )
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted)),
                ),
        )
        .child(serp_preview)
        .child(
            col()
                .w_full()
                .gap(1.0)
                .child(kv_row("<H1>", h1_display, h1_badge, h1_bg, h1_fg, false))
                .child(el().w_full().h(1.0).fill(divider))
                .child(kv_row(
                    "<CANONICAL>",
                    canon_str.to_owned(),
                    canon_badge,
                    canon_bg,
                    canon_fg,
                    true,
                ))
                .child(el().w_full().h(1.0).fill(divider))
                .child(kv_row(
                    "ROBOTS",
                    robots_str.to_owned(),
                    rob_badge,
                    rob_bg,
                    rob_fg,
                    true,
                ))
                .child(el().w_full().h(1.0).fill(divider))
                .child(kv_row(
                    "SCHEMA / LD",
                    schema_str,
                    format!(
                        "{} {}",
                        detail.json_ld_types.len(),
                        if detail.json_ld_types.len() == 1 {
                            "type"
                        } else {
                            "types"
                        }
                    ),
                    rgba(p.sunk),
                    rgba(p.muted),
                    true,
                )),
        )
}

/// Dedicated Content Analysis card: reading time, heading structure, word/link density,
/// editorial vs boilerplate link mix, title/H1 semantic alignment, and image alt coverage.
fn detail_content_analysis_card(
    s: &State,
    detail: &PageInspectorData,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let words = detail.row.word_count;
    let med_words = s.sounding.word_breakdown.median_words.max(1);
    let read_mins = ((words as f32) / 220.0).ceil().max(1.0) as u32;
    let headings = detail.heading_count;
    let words_per_heading = words.checked_div(headings).unwrap_or(words);

    let (depth_badge, depth_bg, depth_fg) = if detail.row.status_code >= 400 {
        ("Error page".to_owned(), rgba(p.coral_soft), rgba(p.coral))
    } else if words < 300 {
        ("Thin content (<300w)".to_owned(), rgba(p.warn_soft), rgba(p.warn))
    } else if words >= 1000 {
        ("Long-form depth".to_owned(), rgba(p.good_soft), rgba(p.good))
    } else {
        ("Standard depth".to_owned(), rgba(p.sea_soft), rgba(p.sea))
    };

    let total_links = (detail.row.internal_links_count + detail.row.external_links_count).max(1);
    let words_per_link = words / total_links;

    let editorial_out = detail
        .outlinks
        .iter()
        .filter(|l| !l.in_boilerplate_landmark)
        .count();
    let total_out_rec = detail.outlinks.len().max(1);
    let editorial_pct = (editorial_out as f32 / total_out_rec as f32) * 100.0;

    let editorial_in = detail
        .inlinks
        .iter()
        .filter(|l| !l.in_boilerplate_landmark)
        .count();

    let imgs_total = detail.images_count;
    let imgs_with_alt = imgs_total.saturating_sub(detail.images_missing_alt);
    let alt_pct = if imgs_total == 0 {
        100.0
    } else {
        (imgs_with_alt as f32 / imgs_total as f32) * 100.0
    };

    let (align_txt, align_ok) =
        title_h1_alignment(detail.row.title.as_deref(), detail.row.h1.as_deref());

    let metric_tile = |eyebrow: &'static str, big: String, sub: String, tone| {
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .padding(10.0)
            .gap(3.0)
            .radius(9.0)
            .fill(rgba(p.sunk))
            .border(1.0, with_alpha(p.line, if s.dark { 0.22 } else { 0.14 }))
            .child(text(eyebrow).font(TY_EYEBROW).color(rgba(p.muted)))
            .child(text(big).font(TY_CARD_TITLE).color(tone).truncate())
            .child(text(sub).font(TY_MONO_SM).color(rgba(p.muted)).truncate())
    };

    let alt_fill = (alt_pct / 100.0).clamp(0.02, 1.0);
    let alt_bar = row()
        .w_full()
        .h(6.0)
        .radius(3.0)
        .fill(rgba(p.sunk))
        .child(
            el().grow(alt_fill)
                .h_full()
                .radius(3.0)
                .fill(if alt_pct >= 95.0 {
                    rgba(p.good)
                } else if alt_pct >= 60.0 {
                    rgba(p.warn)
                } else {
                    rgba(p.coral)
                }),
        )
        .child(el().grow((1.0 - alt_fill).max(0.0)).h_full());

    card_col("detail-content-analysis-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading("Content Analysis", p))
                .child(
                    el().px(8.0)
                        .py(2.5)
                        .radius(5.0)
                        .fill(depth_bg)
                        .child(text(depth_badge).font(TY_MONO_SM).color(depth_fg)),
                ),
        )
        .child(if vp.is_compact() {
            col()
                .w_full()
                .gap(8.0)
                .child(metric_tile(
                    "READING TIME",
                    format!("~{read_mins} min"),
                    format!("{words}w (site median {med_words}w)"),
                    rgba(p.ink),
                ))
                .child(metric_tile(
                    "HEADING CADENCE",
                    if headings == 0 {
                        "0 headings".to_owned()
                    } else {
                        format!("{words_per_heading}w / heading")
                    },
                    format!("{headings} total headings"),
                    if headings == 0 || words_per_heading > 450 {
                        rgba(p.warn)
                    } else {
                        rgba(p.good)
                    },
                ))
                .child(metric_tile(
                    "EDITORIAL SIGNALS",
                    format!("{editorial_in} content inlinks"),
                    format!("{editorial_pct:.0}% editorial outlinks · {words_per_link}w/link"),
                    rgba(p.sea),
                ))
        } else {
            row()
                .w_full()
                .gap(10.0)
                .child(metric_tile(
                    "READING TIME",
                    format!("~{read_mins} min"),
                    format!("{words}w (site median {med_words}w)"),
                    rgba(p.ink),
                ))
                .child(metric_tile(
                    "HEADING CADENCE",
                    if headings == 0 {
                        "0 headings".to_owned()
                    } else {
                        format!("{words_per_heading}w / heading")
                    },
                    format!("{headings} total headings"),
                    if headings == 0 || words_per_heading > 450 {
                        rgba(p.warn)
                    } else {
                        rgba(p.good)
                    },
                ))
                .child(metric_tile(
                    "EDITORIAL SIGNALS",
                    format!("{editorial_in} content inlinks"),
                    format!("{editorial_pct:.0}% editorial outlinks · {words_per_link}w/link"),
                    rgba(p.sea),
                ))
        })
        .child(
            row()
                .w_full()
                .gap(14.0)
                .center_y()
                .child(
                    col()
                        .grow(1.2)
                        .shrink()
                        .gap(4.0)
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .child(
                                    text("IMAGE ALT COVERAGE")
                                        .font(TY_EYEBROW)
                                        .color(rgba(p.muted)),
                                )
                                .child(
                                    text(format!("{imgs_with_alt}/{imgs_total} ({alt_pct:.0}%)"))
                                        .font(TY_MONO_SM)
                                        .color(if alt_pct >= 95.0 {
                                            rgba(p.good)
                                        } else {
                                            rgba(p.warn)
                                        }),
                                ),
                        )
                        .child(alt_bar),
                )
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(3.0)
                        .child(
                            text("TITLE / H1 ALIGNMENT")
                                .font(TY_EYEBROW)
                                .color(rgba(p.muted)),
                        )
                        .child(
                            text(align_txt)
                                .font(TY_MONO_SM)
                                .color(if align_ok { rgba(p.good) } else { rgba(p.warn) }),
                        ),
                ),
        )
}

fn detail_bot_path_card(
    s: &State,
    hops: &[PathHop],
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let is_orphan = hops.len() == 1
        && hops[0]
            .anchor_text
            .to_ascii_lowercase()
            .contains("orphan");

    let mut body = col().w_full().gap(6.0);
    if hops.is_empty() {
        body = body.child(
            text("No crawl path recorded for this URL.")
                .font(TY_LABEL)
                .color(rgba(p.muted)),
        );
    } else if is_orphan {
        body = body.child(
            el().w_full()
                .padding(12.0)
                .radius(7.0)
                .fill(rgba(p.warn_soft))
                .border(1.0, with_alpha(p.warn, 0.4))
                .child(
                    text("Unlinked in crawl graph (discovered via XML sitemap only). Add an internal link from a D1 or D2 hub page to bring this URL into crawlable site architecture.")
                        .font(TY_LABEL)
                        .color(rgba(p.ink))
                        .w_full()
                        .wrap(),
                ),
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
                .px(10.0)
                .py(7.0)
                .gap(10.0)
                .center_y()
                .radius(7.0)
                .fill(if is_last {
                    rgba(p.sea_soft)
                } else {
                    rgba(p.sunk)
                })
                .border(
                    1.0,
                    if is_last {
                        with_alpha(p.sea, 0.5)
                    } else {
                        with_alpha(p.line_soft, 0.4)
                    },
                )
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| {
                    if let Some(pid) = hop_pid {
                        s.open_page_in_pane(pane, pid, OpenHint::Auto);
                    }
                })
                .child(
                    el().px(6.0)
                        .py(2.0)
                        .radius(4.0)
                        .fill(rgba(p.panel))
                        .child(
                            text(format!("D{}", hop.depth))
                                .font(TY_MONO_SM)
                                .color(rgba(p.ink)),
                        ),
                )
                .child(status_badge(hop.status_code, 0, p))
                .child(
                    text(short_url_path(&hop.url))
                        .font(TY_MONO)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(format!("\"{}\"", hop.anchor_text))
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea))
                        .truncate(),
                );
            body = body.child(hop_row);
        }
    }

    card_col("detail-bot-path-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading("Shortest Bot Crawl Path from D0", p))
                .child(
                    text(if is_orphan {
                        "Unlinked".to_owned()
                    } else {
                        format!(
                            "{} hop{} · click any hop to navigate",
                            hops.len().saturating_sub(1),
                            if hops.len() == 2 { "" } else { "s" }
                        )
                    })
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted)),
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

/// Side-by-side summary of Incoming & Outgoing Links right inside Overview.
fn detail_links_preview_card(
    s: &State,
    detail: &PageInspectorData,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let divider = with_alpha(p.line_soft, 0.42);

    let mut in_col = col().grow(1.0).shrink().min_w(0.0).gap(4.0).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .child(
                text(format!("INCOMING ({})", detail.inlinks.len()))
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted)),
            )
            .child(
                el().key("preview-all-inlinks")
                    .role("button")
                    .label("All incoming links")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut State| {
                        s.set_page_section_in_pane(pane, PageSection::Inlinks);
                    })
                    .child(text("View all ->").font(TY_MONO_SM).color(rgba(p.sea))),
            ),
    );
    if detail.inlinks.is_empty() {
        in_col = in_col.child(
            text("No crawled inlinks")
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .py(6.0),
        );
    } else {
        for (idx, inl) in detail.inlinks.iter().take(5).enumerate() {
            if idx > 0 {
                in_col = in_col.child(el().w_full().h(1.0).fill(divider));
            }
            let src_url = inl.source_url.clone();
            in_col = in_col.child(
                row()
                    .key(format!("prev-in-{idx}"))
                    .role("button")
                    .label(format!("Open {}", inl.source_url))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(5.0)
                    .py(5.0)
                    .gap(6.0)
                    .center_y()
                    .radius(4.0)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        s.open_page_by_url_in_pane(pane, &src_url, OpenHint::Auto);
                    })
                    .child(
                        text(short_url_path(&inl.source_url))
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink))
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        text(if inl.anchor_text.trim().is_empty() {
                            "(link)".to_owned()
                        } else {
                            format!("\"{}\"", inl.anchor_text.trim())
                        })
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .truncate(),
                    ),
            );
        }
    }

    let mut out_col = col().grow(1.0).shrink().min_w(0.0).gap(4.0).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .child(
                text(format!("OUTGOING ({})", detail.outlinks.len()))
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted)),
            )
            .child(
                el().key("preview-all-outlinks")
                    .role("button")
                    .label("All outgoing links")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut State| {
                        s.set_page_section_in_pane(pane, PageSection::Outlinks);
                    })
                    .child(text("View all ->").font(TY_MONO_SM).color(rgba(p.sea))),
            ),
    );
    if detail.outlinks.is_empty() {
        out_col = out_col.child(
            text("No outlinks extracted")
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .py(6.0),
        );
    } else {
        for (idx, outl) in detail.outlinks.iter().take(5).enumerate() {
            if idx > 0 {
                out_col = out_col.child(el().w_full().h(1.0).fill(divider));
            }
            let tgt_url = outl.target_url.clone();
            let is_int = outl.is_internal;
            let mut r = row()
                .key(format!("prev-out-{idx}"))
                .w_full()
                .px(5.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .radius(4.0);
            if is_int {
                r = r
                    .role("button")
                    .label(format!("Open {}", outl.target_url))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        s.open_page_by_url_in_pane(pane, &tgt_url, OpenHint::Auto);
                    });
            }
            out_col = out_col.child(
                r.child(
                    text(if is_int {
                        short_url_path(&outl.target_url)
                    } else {
                        outl.target_url.clone()
                    })
                    .font(TY_MONO_SM)
                    .color(if is_int { rgba(p.ink) } else { rgba(p.muted) })
                    .grow(1.0)
                    .shrink()
                    .truncate(),
                )
                .child(
                    text(if is_int { "Int" } else { "Ext" })
                        .font(TY_MONO_SM)
                        .color(if is_int { rgba(p.sea) } else { rgba(p.muted) }),
                ),
            );
        }
    }

    card_col("detail-links-card", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(10.0)
        .child(calm_heading("Incoming & Outgoing Links", p))
        .child(if vp.is_compact() {
            col()
                .w_full()
                .gap(12.0)
                .child(in_col.w_full())
                .child(el().w_full().h(1.0).fill(divider))
                .child(out_col.w_full())
        } else {
            row()
                .w_full()
                .gap(16.0)
                .child(in_col)
                .child(el().w(1.0).h_full().fill(divider))
                .child(out_col)
        })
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

        // Subtle baseline + midpoint guides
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
        ChangeDirection::Neutral => (rgba(p.sunk), with_alpha(p.line_soft, 0.55), rgba(p.ink2)),
    };
    let dot_c = match item.direction {
        ChangeDirection::Improved => rgba(p.good),
        ChangeDirection::Regressed => rgba(p.coral),
        ChangeDirection::Neutral => rgba(p.sea),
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

/// Compact multi-crawl evolution preview in the Right Rail of Digest & Audit.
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
        if tr.changes.is_empty() {
            changes_col = changes_col.child(
                text(format!(
                    "No measurable changes between Run #{} and Run #{}.",
                    tr.from_run_id, tr.to_run_id
                ))
                .font(TY_MONO_SM)
                .color(rgba(p.muted)),
            );
        } else {
            changes_col = changes_col.child(
                text(format!("RUN #{} -> RUN #{}", tr.from_run_id, tr.to_run_id))
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted)),
            );
            for item in tr.changes.iter().take(3) {
                changes_col = changes_col.child(change_item_chip(item, p).w_full());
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

    let mut header_right = row()
        .gap(8.0)
        .center_y()
        .child(
            el().px(8.0)
                .py(2.5)
                .radius(5.0)
                .fill(stab_bg)
                .child(
                    text(history.stability_label.clone())
                        .font(TY_MONO_SM)
                        .color(stab_fg),
                ),
        );

    if let Some(earliest) = snaps.first().filter(|x| x.page_id != detail.row.id) {
        let baseline_pid = earliest.page_id;
        header_right = header_right.child(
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
            }),
        );
    }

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
        // 4 GPU Trend Sparkline Cards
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

        let spark_grid = if vp.width >= 1060.0 {
            row()
                .key("history-sparkline-grid")
                .w_full()
                .gap(10.0)
                .child(c_ttfb)
                .child(c_words)
                .child(c_inlinks)
                .child(c_issues)
        } else if vp.width >= 660.0 {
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
                    .fill(rgba(p.sea_soft))
                    .border(1.0, with_alpha(p.sea, 0.35))
                    .child(
                        text("Baseline crawl recorded for this URL. Re-crawl the site later to track speed, content, click depth, and HTML diffs across runs.")
                            .font(TY_LABEL)
                            .color(rgba(p.ink2))
                            .w_full()
                            .wrap(),
                    ),
            );
        }

        // Chronological Run-by-Run Evolution Timeline (newest first)
        let mut timeline = col().key("history-timeline-list").w_full().gap(8.0);
        let chips_per_row = if vp.width >= 1120.0 {
            3
        } else if vp.width >= 700.0 {
            2
        } else {
            1
        };

        for (rev_idx, snap) in snaps.iter().rev().enumerate() {
            let is_viewing = snap.page_id == detail.row.id;
            let is_earliest = rev_idx + 1 == snaps.len();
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
                            rgba(p.good)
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
                            rgba(p.good)
                        } else if snap.critical_count > 0 {
                            rgba(p.coral)
                        } else {
                            rgba(p.warn)
                        }),
                );
            if let Some(sha) = sha_pill
                && vp.width >= 960.0
            {
                metrics = metrics.child(text(sha).font(TY_MONO_SM).color(rgba(p.muted)));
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
                        .color(rgba(p.muted)),
                );
            } else if let Some(tr) = history.transition_for_run(snap.run_id) {
                if tr.changes.is_empty() {
                    diff_area = diff_area.child(
                        text(format!("No measurable changes vs Run #{}.", tr.from_run_id))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    );
                } else {
                    for chunk in tr.changes.chunks(chips_per_row) {
                        let mut r = row().w_full().gap(6.0);
                        for ch in chunk {
                            r = r.child(change_item_chip(ch, p));
                        }
                        diff_area = diff_area.child(r);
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
                    with_alpha(p.sea_soft, if s.dark { 0.45 } else { 0.60 })
                } else {
                    rgba(p.panel)
                })
                .border(
                    if is_viewing { 1.5 } else { 1.0 },
                    if is_viewing {
                        rgba(p.sea)
                    } else {
                        with_alpha(p.line, if s.dark { 0.28 } else { 0.18 })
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
                            .color(rgba(p.muted)),
                    )
                    .child(
                        text("Click Open to inspect a snapshot or || Compare for side-by-side Split View")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            )
            .child(timeline);
    }

    card_col("detail-full-history-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(14.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading(
                    format!(
                        "Page Evolution Across {} Crawl{}",
                        snaps.len().max(1),
                        if snaps.len() == 1 { "" } else { "s" }
                    ),
                    p,
                ))
                .child(header_right),
        )
        .child(
            content
                .scroll(ScrollSpec::default())
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        )
}

/// Full-width dedicated Incoming Links tab table.
fn detail_full_inlinks_view(
    s: &State,
    detail: &PageInspectorData,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let divider = with_alpha(p.line_soft, 0.42);
    let content_count = detail
        .inlinks
        .iter()
        .filter(|l| !l.in_boilerplate_landmark)
        .count();
    let nav_count = detail.inlinks.len().saturating_sub(content_count);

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
    } else {
        for (idx, inl) in detail.inlinks.iter().take(120).enumerate() {
            if idx > 0 {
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
                    .key(format!("full-inlink-{idx}"))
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

    card_col("detail-full-inlinks-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading(
                    format!("Incoming Internal Links ({})", detail.inlinks.len()),
                    p,
                ))
                .child(
                    text(format!(
                        "{content_count} editorial content · {nav_count} nav/chrome"
                    ))
                    .font(TY_MONO_SM)
                    .color(rgba(p.sea)),
                ),
        )
        .child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(12.0)
                .radius(5.0)
                .fill(rgba(p.sunk))
                .child(
                    text("SOURCE PAGE")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.4),
                )
                .child(
                    text("ANCHOR TEXT")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0),
                )
                .child(
                    text("PLACEMENT")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .w(125.0),
                ),
        )
        .child(
            list.scroll(ScrollSpec::default())
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        )
}

/// Full-width dedicated Outgoing Links tab table.
fn detail_full_outlinks_view(
    s: &State,
    detail: &PageInspectorData,
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let divider = with_alpha(p.line_soft, 0.42);
    let internal_count = detail.outlinks.iter().filter(|l| l.is_internal).count();
    let external_count = detail.outlinks.len().saturating_sub(internal_count);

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
    } else {
        for (idx, outl) in detail.outlinks.iter().take(120).enumerate() {
            if idx > 0 {
                list = list.child(el().w_full().h(1.0).fill(divider));
            }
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
            let mut row_el = row()
                .key(format!("full-outlink-{idx}"))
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
                    .child(
                        text(outl.target_url.clone())
                            .font(TY_MONO_SM)
                            .color(if is_int { rgba(p.ink) } else { rgba(p.muted) })
                            .grow(1.4)
                            .shrink()
                            .truncate(),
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
                            .w(66.0)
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

    card_col("detail-full-outlinks-card", s.dark, p)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading(
                    format!("Outgoing Links ({})", detail.outlinks.len()),
                    p,
                ))
                .child(
                    text(format!(
                        "{internal_count} internal · {external_count} external"
                    ))
                    .font(TY_MONO_SM)
                    .color(rgba(p.sea)),
                ),
        )
        .child(
            row()
                .w_full()
                .px(10.0)
                .py(5.0)
                .gap(12.0)
                .radius(5.0)
                .fill(rgba(p.sunk))
                .child(
                    text("TARGET URL")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.4),
                )
                .child(
                    text("ANCHOR TEXT")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0),
                )
                .child(text("REL").font(TY_EYEBROW).color(rgba(p.muted)).w(66.0))
                .child(text("TYPE").font(TY_EYEBROW).color(rgba(p.muted)).w(125.0)),
        )
        .child(
            list.scroll(ScrollSpec::default())
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        )
}

fn detail_right_column(
    s: &State,
    detail: &PageInspectorData,
    history: &PageHistoryReport,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let issues_card = detail_issues_card(s, detail, p);
    let benchmark_card = detail_benchmark_card(s, detail, p);
    let cloud_card = detail_cloud_card(s, detail, pane, p);

    let mut rail = col()
        .key("detail-right-scroll")
        .w_full()
        .pr(6.0)
        .pb(6.0)
        .gap(12.0)
        .child(issues_card);

    if history.snapshots.len() >= 2 {
        rail = rail.child(detail_evolution_preview_card(s, detail, history, pane, p));
    }

    rail.child(benchmark_card)
        .child(cloud_card)
        .scroll(ScrollSpec::default())
        .w(vp.rail_width().max(326.0))
        .h_full()
        .min_h(0.0)
}

fn detail_issues_card(s: &State, detail: &PageInspectorData, p: InkwakePalette) -> El {
    let mut items = col().w_full().gap(6.0);
    if detail.issues.is_empty() {
        items = items.child(
            el().w_full()
                .padding(11.0)
                .radius(7.0)
                .fill(rgba(p.good_soft))
                .child(
                    text("All technical checks passed on this page.")
                        .font(TY_LABEL)
                        .color(rgba(p.good)),
                ),
        );
    } else {
        for (idx, iss) in detail.issues.iter().enumerate() {
            let (bg, fg, sev_lbl) = match iss.severity {
                IssueSeverity::Critical => (rgba(p.coral_soft), rgba(p.coral), "CRITICAL"),
                IssueSeverity::Warning => (rgba(p.warn_soft), rgba(p.warn), "WARNING"),
                IssueSeverity::Info => (rgba(p.sea_soft), rgba(p.sea), "INFO"),
            };
            items = items.child(
                col()
                    .key(format!("detail-iss-{idx}"))
                    .w_full()
                    .padding(10.0)
                    .gap(3.0)
                    .radius(7.0)
                    .fill(bg)
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .justify_between()
                            .child(
                                text(human_issue_label(&iss.code))
                                    .font(TY_LABEL)
                                    .color(rgba(p.ink)),
                            )
                            .child(text(sev_lbl).font(TY_EYEBROW).color(fg)),
                    )
                    .child(
                        text(iss.message.clone())
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink2))
                            .w_full()
                            .wrap(),
                    ),
            );
        }
    }

    if let Some(vr) = &s.last_verify
        && vr.outcomes.iter().any(|o| o.url == detail.row.url)
    {
        let passed = vr.still_failing == 0;
        items = items.child(
            el().key("detail-live-verify-banner")
                .w_full()
                .padding(10.0)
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

    card_col("detail-issues-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(calm_heading("Issues & Checks", p))
                .child(
                    text(format!("{} found", detail.issues.len()))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        )
        .child(items)
}

fn detail_benchmark_card(s: &State, detail: &PageInspectorData, p: InkwakePalette) -> El {
    let p50 = s.sounding.latency_histogram.p50_ms.max(1);
    let med_w = s.sounding.word_breakdown.median_words.max(1);
    let page_ms = detail.row.response_time_ms;
    let page_w = detail.row.word_count;

    let bench_bar = |label: &'static str,
                     page_lbl: String,
                     site_lbl: String,
                     ratio: f32,
                     bar_color| {
        let clamped = ratio.clamp(0.05, 1.0);
        col()
            .w_full()
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .child(text(label).font(TY_EYEBROW).color(rgba(p.muted)))
                    .child(
                        text(format!("{page_lbl}  vs  {site_lbl}"))
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink)),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .h(6.0)
                    .radius(3.0)
                    .fill(rgba(p.sunk))
                    .child(el().grow(clamped).h_full().radius(3.0).fill(bar_color))
                    .child(el().grow((1.0 - clamped).max(0.0)).h_full()),
            )
    };

    let ttfb_ratio = (page_ms as f32 / (p50 as f32 * 3.0)).clamp(0.05, 1.0);
    let ttfb_color = if page_ms >= 800 {
        rgba(p.coral)
    } else if page_ms > p50 {
        rgba(p.warn)
    } else {
        rgba(p.good)
    };

    let words_ratio = (page_w as f32 / (med_w as f32 * 1.6)).clamp(0.05, 1.0);
    let words_color = if page_w < 300 {
        rgba(p.warn)
    } else {
        rgba(p.sea)
    };

    let sha_line = detail
        .raw_html_sha256
        .as_deref()
        .map(|h| format!("SHA-256: {}...", &h[..h.len().min(16)]))
        .unwrap_or_else(|| "Raw HTML snapshot: not stored".to_owned());

    card_col("detail-benchmark-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(calm_heading("Page vs Site Median", p))
        .child(bench_bar(
            "RESPONSE TIME",
            format!("{page_ms}ms"),
            format!("p50 {p50}ms"),
            ttfb_ratio,
            ttfb_color,
        ))
        .child(bench_bar(
            "WORD COUNT",
            format!("{page_w}w"),
            format!("median {med_w}w"),
            words_ratio,
            words_color,
        ))
        .child(
            el().w_full()
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .child(
                    text(sha_line)
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .truncate(),
                ),
        )
}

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
            .border(1.2, with_alpha(p.gold, if s.dark { 0.45 } else { 0.55 }))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(calm_heading("Search Console & Layer 2", p))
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
                    "Impressions: {} · Suggested section links: {}",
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
                        text("CANNIBALIZATION PARTNER (CLICK TO COMPARE SIDE-BY-SIDE)")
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
    card_col("detail-cloud-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .fill(with_alpha(p.gold, if s.dark { 0.10 } else { 0.14 }))
        .border(1.0, with_alpha(p.gold, if s.dark { 0.36 } else { 0.45 }))
        .child(calm_heading("Search Console & Semantic Links", p))
        .child(
            text(if connected {
                "No GSC clicks recorded for this URL in the latest 28-day sync window."
            } else {
                "Connect AnchorGenius Cloud (0 fetch credits) to overlay 28-day GSC clicks, cannibalization alerts, and editorial link suggestions for this URL."
            })
            .font(TY_LABEL)
            .color(rgba(p.ink2))
            .w_full()
            .wrap(),
        )
        .child(if connected {
            spacer()
        } else {
            action_button("detail-connect-cloud", "Connect Cloud Sync", true, p)
                .h(28.0)
                .on_press(|s: &mut State| s.open_connect_modal(UnlockIntent::GscClicks))
        })
}
