use std::collections::HashSet;

use crawl_app_api::{
    CloudConnectionState, InkwakePalette, IssueSeverity, PageInspectorData, classify_url_template,
    human_issue_label,
};
use rune::{Cursor, El, ScrollSpec, col, el, row, spacer, text};

use crate::theme::{
    LayoutTier, TY_BODY, TY_CARD_TITLE, TY_EYEBROW, TY_HERO, TY_LABEL, TY_MONO, TY_MONO_SM,
    TY_PAGE_TITLE, TY_SERP_TITLE, TY_URL_HERO, ViewportLayout, action_button, card_col,
    cta_shadow_color, hard_shadow, ink_shadow_color, pill, rgba, screentone_shape, section_heading,
    status_badge, with_alpha,
};
use crate::{DetailSectionTab, State, UnlockIntent};

fn short_url_path(url: &str) -> String {
    url.find("://")
        .and_then(|i| url[i + 3..].find('/').map(|j| url[i + 3 + j..].to_owned()))
        .unwrap_or_else(|| url.to_owned())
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

/// Full-workspace Page Detail View (responsive across Wide/Desktop 2-col and Medium/Compact stacked scroll).
pub fn page_detail_view(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let Some(detail) = &s.inspector else {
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
                action_button("page-detail-back", "< Back to Overview", true, p)
                    .on_press(|s: &mut State| s.close_page_detail()),
            );
    };

    let (raw_tpl, _, _) = classify_url_template(&detail.row.url);
    let tpl_label = if raw_tpl == "__ROOT_SINGLE__" {
        if s.sounding.templates.iter().any(|t| t.id == "/:slug") {
            "/:slug".to_owned()
        } else {
            "CORE (/)".to_owned()
        }
    } else {
        raw_tpl
    };

    let nav_bar = detail_top_nav(s, detail, &tpl_label, p, vp);
    let hero_card = detail_hero_card(s, detail, p, vp);
    let section_tabs = detail_section_tabs_bar(s, detail, p, vp);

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

        match s.detail_section {
            DetailSectionTab::Overview => {
                flow = flow
                    .child(detail_title_and_metadata_card(s, detail, p))
                    .child(detail_content_analysis_card(s, detail, p, vp));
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
                flow = flow.child(detail_bot_path_card(s, p));
                if !detail.redirect_chain.is_empty() {
                    flow = flow.child(detail_redirect_card(s, detail, p));
                }
                flow = flow
                    .child(detail_links_preview_card(s, detail, p, vp))
                    .child(detail_cloud_card(s, detail, p));
            }
            DetailSectionTab::Inlinks => {
                flow = flow.child(detail_full_inlinks_view(s, detail, p).min_h(360.0));
            }
            DetailSectionTab::Outlinks => {
                flow = flow.child(detail_full_outlinks_view(s, detail, p).min_h(360.0));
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

    let main_body = match s.detail_section {
        DetailSectionTab::Overview => row()
            .key("page-detail-columns")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(vp.gap())
            .child(detail_overview_left(s, detail, p, vp))
            .child(detail_right_column(s, detail, p, vp)),
        DetailSectionTab::Inlinks => detail_full_inlinks_view(s, detail, p),
        DetailSectionTab::Outlinks => detail_full_outlinks_view(s, detail, p),
    };

    col()
        .key("page-detail-view")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(nav_bar)
        .child(hero_card)
        .child(section_tabs)
        .child(main_body)
}

fn detail_top_nav(
    s: &State,
    detail: &PageInspectorData,
    tpl_label: &str,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let tid_open = tpl_label.to_owned();
    let url_verify = detail.row.url.clone();
    let has_back = !s.page_history.is_empty();

    let mut left = row()
        .gap(8.0)
        .center_y()
        .child(
            action_button("page-detail-back", "< Overview", false, p)
                .h(28.0)
                .px(11.0)
                .on_press(|s: &mut State| s.close_page_detail()),
        );

    if has_back {
        left = left.child(
            action_button("page-detail-history-back", "< Previous URL", false, p)
                .h(28.0)
                .px(10.0)
                .on_press(|s: &mut State| s.pop_page_history()),
        );
    }

    left = left
        .child(text("/").font(TY_MONO_SM).color(rgba(p.muted)))
        .child(
            el().key("detail-tpl-crumb")
                .role("button")
                .label(format!("Open template {tpl_label}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(8.0)
                .py(4.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| {
                    s.page_detail_open = false;
                    s.open_template_cutaway(tid_open.clone());
                })
                .child(
                    text(format!("Template: {tpl_label}"))
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea)),
                ),
        );
    if !vp.is_compact() {
        left = left
            .child(text("/").font(TY_MONO_SM).color(rgba(p.muted)))
            .child(
                text(short_url_path(&detail.row.url))
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            );
    }

    let right = row()
        .gap(6.0)
        .center_y()
        .child(
            action_button("detail-prev-page", "< Prev", false, p)
                .h(28.0)
                .px(9.0)
                .on_press(|s: &mut State| s.step_page_detail(-1)),
        )
        .child(
            action_button("detail-next-page", "Next >", false, p)
                .h(28.0)
                .px(9.0)
                .on_press(|s: &mut State| s.step_page_detail(1)),
        )
        .child(
            action_button(
                "detail-reverify-url",
                if s.verify_in_progress {
                    "Fetching..."
                } else {
                    "Re-fetch Live"
                },
                true,
                p,
            )
            .h(28.0)
            .px(12.0)
            .on_press(move |s: &mut State| {
                s.reverify_single_page(url_verify.clone());
            }),
        );

    row()
        .key("page-detail-header")
        .w_full()
        .center_y()
        .justify_between()
        .gap(10.0)
        .child(left.grow(1.0).shrink().min_w(0.0))
        .child(right)
}

fn detail_hero_card(
    s: &State,
    detail: &PageInspectorData,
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
    let is_unlinked = s.shortest_path.len() == 1
        && s.shortest_path[0]
            .anchor_text
            .to_ascii_lowercase()
            .contains("orphan");

    let page_title = row_d
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or("(Untitled page)");
    let read_mins = ((row_d.word_count as f32) / 220.0).ceil().max(1.0) as u32;

    let stat_block = |label: &'static str, value: String, sub: String, val_color| {
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(2.0)
            .child(text(label).font(TY_EYEBROW).color(rgba(p.muted)))
            .child(text(value).font(TY_CARD_TITLE).color(val_color).truncate())
            .child(text(sub).font(TY_MONO_SM).color(rgba(p.muted)).truncate())
    };

    let title_block = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(page_title.to_owned())
                .font(TY_PAGE_TITLE)
                .color(rgba(p.ink))
                .skew_xy(-0.055, 0.0)
                .truncate(),
        )
        .child(
            el().w(140.0)
                .h(4.0)
                .radius(2.0)
                .fill(if s.dark {
                    rgba(p.sea)
                } else {
                    rgba(p.gold)
                }),
        );

    let mut identity = col()
        .w_full()
        .gap(5.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(status_badge(row_d.status_code, row_d.redirect_hops, p))
                .child(title_block)
                .child(if detail.has_raw_snapshot {
                    el().px(8.0)
                        .py(3.0)
                        .radius(6.0)
                        .fill(rgba(p.sea_soft))
                        .border(1.0, rgba(p.sea))
                        .child(text("HTML Snapshot Saved").font(TY_MONO_SM).color(rgba(p.sea)))
                } else {
                    el().size(1.0, 1.0)
                }),
        )
        .child(
            text(row_d.url.clone())
                .font(TY_URL_HERO)
                .color(rgba(p.sea))
                .truncate(),
        );

    if redirected {
        identity = identity.child(
            text(format!("Redirected final URL: {}", row_d.final_url))
                .font(TY_MONO_SM)
                .color(rgba(p.warn))
                .truncate(),
        );
    }

    let site_avg_d = {
        let tot = s.sounding.verdict.total_pages.max(1) as f32;
        s.sounding
            .templates
            .iter()
            .map(|t| t.avg_depth * t.total_pages as f32)
            .sum::<f32>()
            / tot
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
        if is_unlinked {
            "Sitemap only".to_owned()
        } else {
            format!("Site avg D{site_avg_d:.1}")
        },
        if is_unlinked || row_d.depth >= 4 {
            rgba(p.warn)
        } else {
            rgba(p.ink)
        },
    );
    let s_ttfb = stat_block(
        "RESPONSE (TTFB)",
        format!("{}ms", row_d.response_time_ms),
        if slow_ratio >= 2.0 {
            format!("{slow_ratio:.1}x slower than p50")
        } else {
            format!("Site median {p50}ms")
        },
        ttfb_color,
    );
    let s_content = stat_block(
        "CONTENT",
        format!("{} words", row_d.word_count),
        format!("~{read_mins} min read · {} headings", detail.heading_count),
        if row_d.word_count < 300 && row_d.status_code < 400 {
            rgba(p.warn)
        } else {
            rgba(p.ink)
        },
    );
    let s_links = stat_block(
        "INCOMING / OUTGOING",
        format!("{} in · {} out", detail.inlinks.len(), detail.outlinks.len()),
        format!(
            "{} internal · {} ext",
            row_d.internal_links_count, row_d.external_links_count
        ),
        rgba(p.ink),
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
    );

    let stats_row = if vp.width >= 960.0 {
        row()
            .w_full()
            .pt(6.0)
            .gap(14.0)
            .center_y()
            .child(s_depth)
            .child(el().w(1.0).h(32.0).fill(with_alpha(p.line_soft, 0.55)))
            .child(s_ttfb)
            .child(el().w(1.0).h(32.0).fill(with_alpha(p.line_soft, 0.55)))
            .child(s_content)
            .child(el().w(1.0).h(32.0).fill(with_alpha(p.line_soft, 0.55)))
            .child(s_links)
            .child(el().w(1.0).h(32.0).fill(with_alpha(p.line_soft, 0.55)))
            .child(s_imgs)
    } else {
        col()
            .w_full()
            .pt(4.0)
            .gap(10.0)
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

    let hero_dot = if s.dark {
        with_alpha(p.sea, 0.09)
    } else {
        with_alpha(p.ink, 0.055)
    };
    card_col("page-detail-hero", s.dark, p)
        .w_full()
        .padding(vp.card_pad())
        .gap(8.0)
        .shape_with(move |size, _| screentone_shape(size, hero_dot, 9.0, 1.0))
        .child(identity)
        .child(el().w_full().h(1.5).fill(with_alpha(p.line, 0.28)))
        .child(stats_row)
}

fn detail_section_tabs_bar(
    s: &State,
    detail: &PageInspectorData,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let tab = |key: &'static str, lbl: String, target: DetailSectionTab| {
        pill(
            key,
            &lbl,
            s.detail_section == target,
            p.sea,
            p.sea_soft,
            p,
        )
        .h(28.0)
        .px(if vp.is_compact() { 9.0 } else { 12.0 })
        .on_press(move |s: &mut State| s.detail_section = target)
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
                        "Audit & Content".to_owned()
                    } else {
                        "Title, Content & SEO Audit".to_owned()
                    },
                    DetailSectionTab::Overview,
                ))
                .child(tab(
                    "detail-tab-inlinks",
                    if vp.is_compact() {
                        format!("Inlinks ({})", detail.inlinks.len())
                    } else {
                        format!("Incoming Links ({})", detail.inlinks.len())
                    },
                    DetailSectionTab::Inlinks,
                ))
                .child(tab(
                    "detail-tab-outlinks",
                    if vp.is_compact() {
                        format!("Outlinks ({})", detail.outlinks.len())
                    } else {
                        format!("Outgoing Links ({})", detail.outlinks.len())
                    },
                    DetailSectionTab::Outlinks,
                )),
        );
    if vp.width >= 900.0 {
        bar = bar.child(
            text("Click any internal link or hop to walk the crawl graph")
                .font(TY_MONO_SM)
                .color(rgba(p.muted)),
        );
    }
    bar
}

fn detail_overview_left(
    s: &State,
    detail: &PageInspectorData,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let mut stack = col()
        .key("detail-left-scroll")
        .w_full()
        .pr(6.0)
        .pb(6.0)
        .gap(14.0)
        .child(detail_title_and_metadata_card(s, detail, p))
        .child(detail_content_analysis_card(s, detail, p, vp))
        .child(detail_bot_path_card(s, p));

    if !detail.redirect_chain.is_empty() {
        stack = stack.child(detail_redirect_card(s, detail, p));
    }

    stack = stack.child(detail_links_preview_card(s, detail, p, vp));

    stack
        .scroll(ScrollSpec::default())
        .grow(1.55)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
}

fn detail_title_and_metadata_card(s: &State, detail: &PageInspectorData, p: InkwakePalette) -> El {
    let title_str = detail.row.title.as_deref().unwrap_or("(Missing <title>)");
    let title_len = detail.row.title.as_deref().map(|t| t.chars().count()).unwrap_or(0);
    let (title_badge, title_bg, title_fg) = if title_len == 0 {
        ("Missing".to_owned(), rgba(p.coral_soft), rgba(p.coral))
    } else if title_len > 65 {
        (format!("{title_len} chars · Long"), rgba(p.warn_soft), rgba(p.warn))
    } else if title_len < 20 {
        (format!("{title_len} chars · Short"), rgba(p.warn_soft), rgba(p.warn))
    } else {
        (format!("{title_len} chars · Optimal"), rgba(p.good_soft), rgba(p.good))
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
        ("Missing".to_owned(), rgba(p.warn_soft), rgba(p.warn))
    } else if meta_len > 165 {
        (format!("{meta_len} chars · Long"), rgba(p.warn_soft), rgba(p.warn))
    } else {
        (format!("{meta_len} chars · Good"), rgba(p.good_soft), rgba(p.good))
    };

    let h1_str = detail.row.h1.as_deref().unwrap_or("(Missing <h1>)");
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
        ("Self-referencing".to_owned(), rgba(p.good_soft), rgba(p.good))
    };

    let robots_str = detail.robots_meta.as_deref().unwrap_or("index, follow (default)");
    let noindex = robots_str.to_ascii_lowercase().contains("noindex");
    let (rob_badge, rob_bg, rob_fg) = if noindex || detail.row.status_code >= 400 {
        ("Non-indexable".to_owned(), rgba(p.coral_soft), rgba(p.coral))
    } else {
        ("Indexable".to_owned(), rgba(p.good_soft), rgba(p.good))
    };

    let schema_str = if detail.json_ld_types.is_empty() {
        "No JSON-LD structured data detected".to_owned()
    } else {
        detail.json_ld_types.join(", ")
    };

    let serp_preview = col()
        .key("detail-serp-preview")
        .w_full()
        .padding(11.0)
        .gap(3.0)
        .radius(9.0)
        .fill(rgba(p.sunk))
        .border(1.5, rgba(p.line))
        .box_shadow(hard_shadow(2.0, 2.0, ink_shadow_color(s.dark, p)))
        .child(
            text("LIVE SEARCH SNIPPET PREVIEW")
                .font(TY_EYEBROW)
                .color(rgba(p.muted)),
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
            .py(4.5)
            .gap(12.0)
            .center_y()
            .child(text(lbl).font(TY_EYEBROW).color(rgba(p.muted)).w(110.0))
            .child(
                text(val)
                    .font(if mono { TY_MONO_SM } else { TY_BODY })
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .wrap(),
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
                .child(section_heading("Title, Snippet & Technical Metadata", p))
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
                .child(kv_row(
                    "<TITLE>",
                    title_str.to_owned(),
                    title_badge,
                    title_bg,
                    title_fg,
                    false,
                ))
                .child(el().w_full().h(1.0).fill(divider))
                .child(kv_row(
                    "META DESC",
                    meta_str.to_owned(),
                    meta_badge,
                    meta_bg,
                    meta_fg,
                    false,
                ))
                .child(el().w_full().h(1.0).fill(divider))
                .child(kv_row(
                    "<H1>",
                    h1_str.to_owned(),
                    h1_badge,
                    h1_bg,
                    h1_fg,
                    false,
                ))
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

    let (align_txt, align_ok) = title_h1_alignment(detail.row.title.as_deref(), detail.row.h1.as_deref());

    let metric_tile = |eyebrow: &'static str, big: String, sub: String, tone| {
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .padding(10.0)
            .gap(3.0)
            .radius(9.0)
            .fill(rgba(p.sunk))
            .border(1.5, rgba(p.line))
            .box_shadow(hard_shadow(2.0, 2.0, ink_shadow_color(s.dark, p)))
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
        .padding(16.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(section_heading("Content Analysis", p))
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
                                .child(text("IMAGE ALT COVERAGE").font(TY_EYEBROW).color(rgba(p.muted)))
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
                        .child(text("TITLE / H1 ALIGNMENT").font(TY_EYEBROW).color(rgba(p.muted)))
                        .child(
                            text(align_txt)
                                .font(TY_MONO_SM)
                                .color(if align_ok { rgba(p.good) } else { rgba(p.warn) }),
                        ),
                ),
        )
}

fn detail_bot_path_card(s: &State, p: InkwakePalette) -> El {
    let hops = &s.shortest_path;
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
                        s.open_page_detail(pid);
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
        .padding(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(section_heading("Shortest Bot Crawl Path from D0", p))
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
        .padding(16.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text("Redirect Chain")
                        .font(TY_CARD_TITLE)
                        .color(rgba(p.ink)),
                )
                .child(
                    text(format!("{} hop(s)", detail.redirect_chain.len()))
                        .font(TY_MONO_SM)
                        .color(rgba(p.warn)),
                ),
        )
        .child(hops_col)
}

/// Side-by-side summary of Incoming & Outgoing Links right inside Overview (with 1-click jump to full tabs).
fn detail_links_preview_card(
    s: &State,
    detail: &PageInspectorData,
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
                    .on_press(|s: &mut State| s.detail_section = DetailSectionTab::Inlinks)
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
                    .on_press(move |s: &mut State| s.open_page_by_url(&src_url))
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
                    .on_press(|s: &mut State| s.detail_section = DetailSectionTab::Outlinks)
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
                    .on_press(move |s: &mut State| s.open_page_by_url(&tgt_url));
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
        .child(section_heading("Incoming & Outgoing Links", p))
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

/// Full-width dedicated Incoming Links tab table.
fn detail_full_inlinks_view(s: &State, detail: &PageInspectorData, p: InkwakePalette) -> El {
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
                    .on_press(move |s: &mut State| s.open_page_by_url(&src_url))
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
                .child(section_heading(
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
                .child(text("PLACEMENT").font(TY_EYEBROW).color(rgba(p.muted)).w(125.0)),
        )
        .child(
            list.scroll(ScrollSpec::default())
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        )
}

/// Full-width dedicated Outgoing Links tab table.
fn detail_full_outlinks_view(s: &State, detail: &PageInspectorData, p: InkwakePalette) -> El {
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
                    .on_press(move |s: &mut State| s.open_page_by_url(&tgt_url));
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
                .child(section_heading(
                    format!("Outgoing Links ({})", detail.outlinks.len()),
                    p,
                ))
                .child(
                    text(format!("{internal_count} internal · {external_count} external"))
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
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let issues_card = detail_issues_card(s, detail, p);
    let benchmark_card = detail_benchmark_card(s, detail, p);
    let cloud_card = detail_cloud_card(s, detail, p);

    col()
        .key("detail-right-scroll")
        .w_full()
        .pr(6.0)
        .pb(6.0)
        .gap(14.0)
        .child(issues_card)
        .child(benchmark_card)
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
                .padding(12.0)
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
                .fill(if passed { rgba(p.good_soft) } else { rgba(p.coral_soft) })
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
        .padding(16.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(section_heading("Issues & Checks", p))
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
    let words_color = if page_w < 300 { rgba(p.warn) } else { rgba(p.sea) };

    let sha_line = detail
        .raw_html_sha256
        .as_deref()
        .map(|h| format!("SHA-256: {}...", &h[..h.len().min(16)]))
        .unwrap_or_else(|| "Raw HTML snapshot: not stored".to_owned());

    card_col("detail-benchmark-card", s.dark, p)
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .child(section_heading("Page vs Site Median", p))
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
                .child(text(sha_line).font(TY_MONO_SM).color(rgba(p.muted)).truncate()),
        )
}

fn detail_cloud_card(s: &State, detail: &PageInspectorData, p: InkwakePalette) -> El {
    if let Some(ov) = &detail.overlay {
        let mut c = card_col("detail-cloud-card", s.dark, p)
            .w_full()
            .padding(16.0)
            .gap(10.0)
            .box_shadow(hard_shadow(4.0, 4.0, cta_shadow_color(s.dark, p)))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(section_heading("Search Console & Layer 2", p))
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
                    .on_press(move |s: &mut State| s.open_page_by_url(&comp_url))
                    .child(
                        text("CANNIBALIZATION PARTNER (CLICK TO INSPECT)")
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
    let cloud_dot = if s.dark {
        with_alpha(p.gold, 0.12)
    } else {
        with_alpha(p.ink, 0.07)
    };
    card_col("detail-cloud-card", s.dark, p)
        .w_full()
        .padding(16.0)
        .gap(8.0)
        .fill(rgba(p.gold_soft))
        .box_shadow(hard_shadow(4.0, 4.0, cta_shadow_color(s.dark, p)))
        .shape_with(move |size, _| screentone_shape(size, cloud_dot, 8.0, 1.0))
        .child(section_heading("Search Console & Semantic Links", p))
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
