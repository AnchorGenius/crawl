use crawl_app_api::{
    ChunkFitness, ContentAnalysis, ContentLint, ContentLintSeverity, ContentSection,
    InkwakePalette, OpenHint, PageInspectorData, PaneSlot, SectionLink, TermSignal,
    short_url_path,
};
use rune::{Color, Cursor, El, ScrollSpec, col, el, row, spacer, text};

use crate::theme::{
    TY_BODY, TY_CARD_TITLE, TY_EYEBROW, TY_LABEL, TY_MONO_SM, ViewportLayout, calm_heading,
    card_col, rgba, with_alpha,
};
use crate::State;

/// Full-width deterministic Content Structure tab (`PageSection::Content`).
///
/// Follows Signal-vs-Silence: passing stats recede into quiet muted tones so only anomalies
/// (boilerplate bloat, dense prose blobs, link-starved sections, chrome-polluted headings)
/// carry loud coral or amber color.
pub fn detail_content_structure_view(
    s: &State,
    detail: &PageInspectorData,
    content: Option<&ContentAnalysis>,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let Some(ca) = content.filter(|c| c.has_source_html) else {
        return empty_content_state(s, detail, p, vp);
    };

    let mut stack = col()
        .key("detail-content-stack")
        .w_full()
        .pr(if vp.is_stacked() { 0.0 } else { 6.0 })
        .pb(8.0)
        .gap(vp.gap())
        .child(content_metrics_strip(s, ca, p, vp));

    if !ca.lints.is_empty() {
        stack = stack.child(content_lints_card(s, ca, p));
    }

    stack = stack
        .child(content_terms_card(s, ca, p, vp))
        .child(content_outline_tree(s, ca, pane, p, vp));

    if !ca.chrome_headings.is_empty() {
        stack = stack.child(chrome_headings_footnote(s, ca, p));
    }

    if vp.is_stacked() {
        stack
    } else {
        stack
            .scroll(ScrollSpec::default())
            .key("detail-content-scroll")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
    }
}

fn empty_content_state(
    s: &State,
    detail: &PageInspectorData,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let subtitle = if detail.has_raw_snapshot {
        "Content structure report is not available yet for this snapshot."
    } else {
        "No raw HTML snapshot was saved for this URL. Enable raw HTML capture or re-crawl to inspect headings, readability, and section links."
    };

    let card = card_col("detail-content-empty", s.dark, p)
        .w_full()
        .padding(20.0)
        .gap(8.0)
        .child(calm_heading("Content Structure", p))
        .child(
            text(subtitle)
                .font(TY_BODY)
                .color(with_alpha(p.muted, 0.82))
                .w_full()
                .wrap(),
        );

    if vp.is_stacked() {
        card
    } else {
        col()
            .key("detail-content-empty-wrap")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(card)
    }
}

struct MetricTileSpec {
    key: &'static str,
    eyebrow: &'static str,
    headline: String,
    headline_color: Color,
    subline: String,
    extra: Option<El>,
}

fn metric_tile(spec: MetricTileSpec, dark: bool, p: InkwakePalette) -> El {
    let mut tile = col()
        .key(spec.key)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(12.0)
        .gap(5.0)
        .radius(10.0)
        .fill(rgba(p.panel))
        .border(1.2, with_alpha(p.line, if dark { 0.34 } else { 0.20 }))
        .child(
            text(spec.eyebrow)
                .font(TY_EYEBROW)
                .color(with_alpha(p.muted, 0.78)),
        )
        .child(
            text(spec.headline)
                .font(TY_CARD_TITLE)
                .color(spec.headline_color)
                .w_full()
                .truncate(),
        );

    if let Some(el_extra) = spec.extra {
        tile = tile.child(el_extra);
    }

    tile.child(
        text(spec.subline)
            .font(TY_MONO_SM)
            .color(with_alpha(p.muted, 0.72))
            .w_full()
            .wrap(),
    )
}

fn content_metrics_strip(
    s: &State,
    ca: &ContentAnalysis,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let signal_pct = ca.signal_ratio_pct.min(100);
    let signal_frac = (f32::from(signal_pct) / 100.0).clamp(0.04, 1.0);
    let chrome_frac = (1.0 - signal_frac).max(0.0);
    let signal_is_low = signal_pct < 40;
    let signal_is_crit = signal_pct < 25;

    let signal_fg = if signal_is_crit {
        rgba(p.coral)
    } else if signal_is_low {
        rgba(p.warn)
    } else {
        rgba(p.ink)
    };
    let signal_bar_fg = if signal_is_crit {
        rgba(p.coral)
    } else if signal_is_low {
        rgba(p.warn)
    } else {
        with_alpha(p.ink2, if s.dark { 0.48 } else { 0.36 })
    };
    let split_bar = row()
        .key("content-signal-split-bar")
        .w_full()
        .h(6.0)
        .radius(3.0)
        .fill(rgba(p.sunk))
        .child(el().grow(signal_frac).h_full().radius(3.0).fill(signal_bar_fg))
        .child(el().grow(chrome_frac).h_full());

    let c_signal = metric_tile(
        MetricTileSpec {
            key: "content-metric-signal",
            eyebrow: "SIGNAL VS CHROME",
            headline: format!("{signal_pct}% editorial"),
            headline_color: signal_fg,
            subline: format!(
                "{}w body / {}w chrome · {}",
                ca.body_words,
                ca.chrome_words,
                ca.boundary_kind.label()
            ),
            extra: Some(split_bar),
        },
        s.dark,
        p,
    );

    let passage_fg = if ca.passage.score < 45 {
        rgba(p.coral)
    } else if ca.passage.score < 65 {
        rgba(p.warn)
    } else {
        rgba(p.ink)
    };
    let c_passage = metric_tile(
        MetricTileSpec {
            key: "content-metric-passage",
            eyebrow: "AI PASSAGE READINESS",
            headline: format!("{}/100", ca.passage.score),
            headline_color: passage_fg,
            subline: format!(
                "{}/{} ideal chunks · {} tok · {} evidence · {} Q-hdgs",
                ca.passage.ideal_chunk_sections,
                ca.passage.evaluated_sections,
                ca.passage.total_estimated_tokens,
                ca.passage.structured_evidence_count,
                ca.passage.question_headings
            ),
            extra: None,
        },
        s.dark,
        p,
    );

    let flesch = ca.readability.flesch_reading_ease;
    let readability_fg = if ca.readability.sentence_count > 0 && flesch < 35.0 {
        rgba(p.warn)
    } else {
        rgba(p.ink)
    };
    let c_readability = metric_tile(
        MetricTileSpec {
            key: "content-metric-readability",
            eyebrow: "READABILITY",
            headline: format!("Flesch {flesch:.0}"),
            headline_color: readability_fg,
            subline: format!(
                "{} · {:.1}w/sent · {} long",
                ca.readability.grade_label,
                ca.readability.avg_sentence_words,
                ca.readability.long_sentence_count
            ),
            extra: None,
        },
        s.dark,
        p,
    );

    let hc = ca.headings_count;
    let outline_anomaly = hc.h1 == 0 || hc.h1 > 1;
    let outline_fg = if outline_anomaly {
        rgba(p.warn)
    } else {
        rgba(p.ink)
    };
    let c_outline = metric_tile(
        MetricTileSpec {
            key: "content-metric-outline",
            eyebrow: "OUTLINE & LINKS",
            headline: format!("H1:{} H2:{} H3:{}", hc.h1, hc.h2, hc.h3),
            headline_color: outline_fg,
            subline: format!(
                "{} hdgs · {} in chrome · {} dup targets",
                hc.total,
                ca.chrome_headings.len(),
                ca.duplicate_link_targets.len()
            ),
            extra: None,
        },
        s.dark,
        p,
    );

    if vp.width >= 1020.0 {
        row()
            .key("content-metrics-strip")
            .w_full()
            .gap(10.0)
            .child(c_signal)
            .child(c_passage)
            .child(c_readability)
            .child(c_outline)
    } else if vp.width >= 640.0 {
        col()
            .key("content-metrics-strip")
            .w_full()
            .gap(10.0)
            .child(
                row()
                    .key("content-metrics-row-0")
                    .w_full()
                    .gap(10.0)
                    .child(c_signal)
                    .child(c_passage),
            )
            .child(
                row()
                    .key("content-metrics-row-1")
                    .w_full()
                    .gap(10.0)
                    .child(c_readability)
                    .child(c_outline),
            )
    } else {
        col()
            .key("content-metrics-strip")
            .w_full()
            .gap(8.0)
            .child(c_signal)
            .child(c_passage)
            .child(c_readability)
            .child(c_outline)
    }
}

fn lint_colors(sev: ContentLintSeverity, p: InkwakePalette) -> (Color, Color, &'static str) {
    match sev {
        ContentLintSeverity::Critical => (rgba(p.coral_soft), rgba(p.coral), "CRITICAL"),
        ContentLintSeverity::Warning => (rgba(p.warn_soft), rgba(p.warn), "WARNING"),
        ContentLintSeverity::Info => (rgba(p.sea_soft), rgba(p.sea), "INFO"),
    }
}

fn content_lint_row(idx: usize, lint: &ContentLint, s: &State, p: InkwakePalette) -> El {
    let (bg, accent, tag) = lint_colors(lint.severity, p);
    let mut body = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(lint.headline.clone())
                .font(TY_LABEL)
                .color(rgba(p.ink))
                .w_full()
                .wrap(),
        );
    if !lint.detail.is_empty() {
        body = body.child(
            text(lint.detail.clone())
                .font(TY_MONO_SM)
                .color(rgba(p.ink2))
                .w_full()
                .wrap(),
        );
    }

    let mut r = row()
        .key(format!("content-lint-{idx}"))
        .w_full()
        .px(11.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .fill(bg)
        .border(
            1.0,
            match lint.severity {
                ContentLintSeverity::Critical => {
                    with_alpha(p.coral, if s.dark { 0.55 } else { 0.40 })
                }
                ContentLintSeverity::Warning => {
                    with_alpha(p.warn, if s.dark { 0.48 } else { 0.36 })
                }
                ContentLintSeverity::Info => {
                    with_alpha(p.line_soft, if s.dark { 0.30 } else { 0.32 })
                }
            },
        )
        .child(el().size(6.0, 6.0).radius(3.0).fill(accent))
        .child(
            el().w(68.0)
                .py(2.0)
                .center()
                .radius(4.0)
                .fill(rgba(p.panel))
                .border(1.0, accent)
                .child(text(tag).font(TY_EYEBROW).color(accent)),
        )
        .child(body);

    if let Some(ord) = lint.section_order {
        r = r
            .role("button")
            .label(format!("Expand section #{ord}: {}", lint.headline))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| s.expand_content_section(ord))
            .child(
                text(format!("Section #{ord} ->"))
                    .font(TY_MONO_SM)
                    .color(accent),
            );
    }
    r
}

fn content_lints_card(s: &State, ca: &ContentAnalysis, p: InkwakePalette) -> El {
    let mut rows = col().w_full().gap(6.0);
    for (idx, lint) in ca.lints.iter().enumerate() {
        rows = rows.child(content_lint_row(idx, lint, s, p));
    }

    let crit_n = ca
        .lints
        .iter()
        .filter(|l| l.severity == ContentLintSeverity::Critical)
        .count();
    let warn_n = ca
        .lints
        .iter()
        .filter(|l| l.severity == ContentLintSeverity::Warning)
        .count();
    let count_fg = if crit_n > 0 {
        rgba(p.coral)
    } else if warn_n > 0 {
        rgba(p.warn)
    } else {
        with_alpha(p.muted, 0.78)
    };

    card_col("content-lints-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading("Content Hygiene Lints", p))
                .child(
                    text(format!(
                        "{} finding{}",
                        ca.lints.len(),
                        if ca.lints.len() == 1 { "" } else { "s" }
                    ))
                    .font(TY_MONO_SM)
                    .color(count_fg),
                ),
        )
        .child(rows)
}

fn term_marker(key: String, lbl: &'static str, p: InkwakePalette) -> El {
    el().key(key)
        .px(4.5)
        .py(1.0)
        .radius(3.0)
        .fill(rgba(p.panel))
        .border(1.0, with_alpha(p.line_soft, 0.45))
        .child(
            text(lbl)
                .font(TY_EYEBROW)
                .color(with_alpha(p.muted, 0.80)),
        )
}

fn term_pill(idx: usize, term: &TermSignal, dark: bool, p: InkwakePalette) -> El {
    let mut markers = row().gap(3.0).center_y();
    if term.in_title {
        markers = markers.child(term_marker(format!("term-{idx}-t"), "T", p));
    }
    if term.in_h1 {
        markers = markers.child(term_marker(format!("term-{idx}-h1"), "H1", p));
    }
    if term.in_h2 {
        markers = markers.child(term_marker(format!("term-{idx}-h2"), "H2", p));
    }
    if term.in_lead {
        markers = markers.child(term_marker(format!("term-{idx}-l"), "L", p));
    }

    row()
        .key(format!("content-term-{idx}"))
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(9.0)
        .py(6.0)
        .gap(6.0)
        .center_y()
        .justify_between()
        .radius(7.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line, if dark { 0.24 } else { 0.14 }))
        .child(
            row()
                .gap(5.0)
                .center_y()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(
                    text(term.term.clone())
                        .font(TY_LABEL)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(format!("x{}", term.count))
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.72)),
                ),
        )
        .child(markers)
}

fn content_terms_card(
    s: &State,
    ca: &ContentAnalysis,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let terms: Vec<(usize, &TermSignal)> = ca.terms.top_terms.iter().take(8).enumerate().collect();
    let per_row = if vp.width >= 1020.0 {
        4
    } else if vp.width >= 680.0 {
        2
    } else {
        1
    };

    let mut body = col().w_full().gap(6.0);
    if terms.is_empty() {
        body = body.child(
            text("No repeated topical terms extracted from editorial prose.")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.72)),
        );
    } else {
        for (ridx, chunk) in terms.chunks(per_row).enumerate() {
            let mut r = row()
                .key(format!("content-term-row-{ridx}"))
                .w_full()
                .gap(7.0);
            for &(tidx, term) in chunk {
                r = r.child(term_pill(tidx, term, s.dark, p));
            }
            // Keep incomplete final row aligned cleanly without stretching pills across full width
            for pad in chunk.len()..per_row {
                r = r.child(
                    el().key(format!("content-term-pad-{ridx}-{pad}"))
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                );
            }
            body = body.child(r);
        }
    }

    let align_diverges = ca.terms.title_h1_overlap_pct < 30;
    let align_fg = if align_diverges {
        rgba(p.warn)
    } else {
        with_alpha(p.muted, 0.72)
    };

    card_col("content-terms-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading("Top Terms & Title/H1 Alignment", p))
                .child(
                    text(format!(
                        "Title/H1 {}% · In H2 {}% · In Lead {}%",
                        ca.terms.title_h1_overlap_pct,
                        ca.terms.title_in_h2_pct,
                        ca.terms.title_in_lead_pct
                    ))
                    .font(TY_MONO_SM)
                    .color(align_fg)
                    .truncate(),
                ),
        )
        .child(body)
}

fn chunk_fitness_badge(fitness: ChunkFitness, p: InkwakePalette) -> El {
    let (bg, fg, label) = match fitness {
        ChunkFitness::Ideal => (rgba(p.good_soft), rgba(p.good), "Ideal"),
        ChunkFitness::Dense => (rgba(p.warn_soft), rgba(p.warn), "Dense"),
        ChunkFitness::Compact => (rgba(p.sunk), with_alpha(p.muted, 0.78), "Compact"),
        ChunkFitness::Empty => (rgba(p.sunk), with_alpha(p.muted, 0.65), "Empty"),
    };
    el().px(6.0)
        .py(2.0)
        .radius(4.0)
        .fill(bg)
        .child(text(label).font(TY_MONO_SM).color(fg))
}

fn element_counters_summary(sec: &ContentSection) -> String {
    let mut parts = Vec::new();
    if sec.elements.tables > 0 {
        parts.push(format!("{} tbl", sec.elements.tables));
    }
    if sec.elements.lists > 0 {
        parts.push(format!(
            "{} list{}",
            sec.elements.lists,
            if sec.elements.lists == 1 { "" } else { "s" }
        ));
    }
    if sec.elements.code_blocks > 0 {
        parts.push(format!("{} code", sec.elements.code_blocks));
    }
    if sec.elements.images > 0 {
        parts.push(format!("{} img", sec.elements.images));
    }
    parts.join(" · ")
}

fn section_link_row(
    sec_order: usize,
    idx: usize,
    link: &SectionLink,
    pane: PaneSlot,
    dark: bool,
    p: InkwakePalette,
) -> El {
    let anchor = if link.anchor_text.trim().is_empty() {
        "(no anchor text)".to_owned()
    } else {
        link.anchor_text.trim().to_owned()
    };
    let display_target = if link.is_internal {
        short_url_path(&link.target_url)
    } else {
        link.target_url.clone()
    };

    let mut top = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(if link.is_internal {
                    rgba(p.sea)
                } else {
                    with_alpha(p.muted, 0.65)
                }),
        )
        .child(
            text(format!("\"{anchor}\""))
                .font(TY_LABEL)
                .color(rgba(p.ink))
                .truncate(),
        )
        .child(
            text(format!("-> {display_target}"))
                .font(TY_MONO_SM)
                .color(if link.is_internal {
                    rgba(p.sea)
                } else {
                    with_alpha(p.muted, 0.78)
                })
                .grow(1.0)
                .shrink()
                .truncate(),
        );

    let mut tag_row = row().gap(4.0).center_y();
    let mut has_tags = false;
    for (flag, lbl, warn_tint) in [
        (link.nofollow, "nofollow", true),
        (link.sponsored, "sponsored", true),
        (link.ugc, "ugc", false),
        (link.new_tab, "_blank", false),
    ] {
        if flag {
            has_tags = true;
            tag_row = tag_row.child(
                el().key(format!("sec-{sec_order}-link-{idx}-tag-{lbl}"))
                    .px(5.0)
                    .py(1.0)
                    .radius(3.0)
                    .fill(if warn_tint {
                        rgba(p.warn_soft)
                    } else {
                        rgba(p.panel)
                    })
                    .child(
                        text(lbl)
                            .font(TY_MONO_SM)
                            .color(if warn_tint {
                                rgba(p.warn)
                            } else {
                                with_alpha(p.muted, 0.78)
                            }),
                    ),
            );
        }
    }
    if has_tags {
        top = top.child(tag_row);
    }

    let mut item = col()
        .key(format!("content-sec-{sec_order}-link-{idx}"))
        .w_full()
        .px(9.0)
        .py(6.5)
        .gap(3.0)
        .radius(6.0)
        .fill(rgba(p.panel))
        .border(1.0, with_alpha(p.line, if dark { 0.24 } else { 0.14 }))
        .child(top);

    if !link.context_snippet.trim().is_empty() {
        item = item.child(
            text(link.context_snippet.trim().to_owned())
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.78))
                .w_full()
                .wrap(),
        );
    }

    if link.is_internal {
        let tgt = link.target_url.clone();
        item = item
            .role("button")
            .label(format!("Inspect linked page {}", link.target_url))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover_fill(rgba(p.sea_soft))
            .on_press(move |s: &mut State| {
                s.open_page_by_url_in_pane(pane, &tgt, OpenHint::Auto);
            });
    }

    item
}

fn content_outline_tree(
    s: &State,
    ca: &ContentAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let max_words = ca
        .sections
        .iter()
        .map(|sec| sec.word_count)
        .max()
        .unwrap_or(1)
        .max(1);
    let max_indent = if vp.is_compact() {
        24.0
    } else if vp.width < 900.0 {
        48.0
    } else {
        72.0
    };

    let mut list = col().w_full().gap(6.0);
    if ca.sections.is_empty() {
        list = list.child(
            el().w_full()
                .padding(14.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No heading sections extracted from the main content container.")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.78)),
                ),
        );
    } else {
        for sec in &ca.sections {
            let order = sec.order;
            let expanded = s.expanded_content_sections.contains(&order);
            let indent = (f32::from(sec.level.saturating_sub(1)) * 18.0).min(max_indent);
            let level_label = if sec.level == 0 {
                "LEAD".to_owned()
            } else {
                format!("H{}", sec.level)
            };
            let heading_display = if sec.heading_text.trim().is_empty() {
                if sec.level == 0 {
                    "Introductory lead copy".to_owned()
                } else {
                    "(Empty heading)".to_owned()
                }
            } else {
                sec.heading_text.clone()
            };

            let (lvl_bg, lvl_fg) = if sec.level == 1 {
                (rgba(p.sea_soft), rgba(p.sea))
            } else {
                (rgba(p.panel), with_alpha(p.muted, 0.85))
            };

            let mut left = row()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(7.0)
                .center_y();

            if indent > 0.0 {
                left = left.child(el().w(indent).h(1.0));
            }

            left = left.child(
                el().px(6.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(lvl_bg)
                    .border(1.0, with_alpha(p.line_soft, 0.45))
                    .child(text(level_label).font(TY_MONO_SM).color(lvl_fg)),
            );

            if sec.is_question_heading {
                left = left.child(
                    row()
                        .px(5.0)
                        .py(1.5)
                        .gap(3.0)
                        .center_y()
                        .radius(4.0)
                        .fill(rgba(p.sea_soft))
                        .child(el().size(5.0, 5.0).radius(3.0).fill(rgba(p.sea)))
                        .child(text("?").font(TY_MONO_SM).color(rgba(p.sea))),
                );
            }

            left = left.child(
                text(heading_display.clone())
                    .font(TY_LABEL)
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            );

            let is_container_heading = sec.word_count == 0
                && ca
                    .sections
                    .iter()
                    .any(|child| child.parent_order == Some(sec.order));
            let elem_txt = element_counters_summary(sec);

            let mut right = row().gap(10.0).center_y();

            if is_container_heading {
                right = right.child(
                    text(if sec.level == 1 {
                        "Page title"
                    } else {
                        "Section group"
                    })
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.65)),
                );
            } else {
                // Proportional word-weight bar on medium+ screens
                if vp.width >= 760.0 {
                    let ratio = (sec.word_count as f32 / max_words as f32).clamp(0.04, 1.0);
                    let bar_c = if sec.chunk_fitness == ChunkFitness::Dense {
                        rgba(p.warn)
                    } else {
                        with_alpha(p.ink2, if s.dark { 0.45 } else { 0.32 })
                    };
                    right = right.child(
                        row()
                            .w(48.0)
                            .h(5.0)
                            .radius(3.0)
                            .fill(rgba(p.panel))
                            .child(el().grow(ratio).h_full().radius(3.0).fill(bar_c))
                            .child(el().grow((1.0 - ratio).max(0.0)).h_full()),
                    );
                }

                right = right.child(
                    text(format!("{}w · ~{}t", sec.word_count, sec.estimated_tokens))
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.75)),
                );

                if !elem_txt.is_empty() && vp.width >= 960.0 {
                    right = right.child(
                        el().px(5.5)
                            .py(1.5)
                            .radius(4.0)
                            .fill(rgba(p.panel))
                            .child(
                                text(elem_txt.clone())
                                    .font(TY_MONO_SM)
                                    .color(with_alpha(p.muted, 0.78)),
                            ),
                    );
                }

                let link_starved = sec.internal_link_count == 0 && sec.word_count >= 300;
                if link_starved {
                    right = right.child(
                        el().px(6.0)
                            .py(2.0)
                            .radius(4.0)
                            .fill(rgba(p.warn_soft))
                            .border(1.0, with_alpha(p.warn, 0.55))
                            .child(text("0 int").font(TY_MONO_SM).color(rgba(p.warn))),
                    );
                } else {
                    right = right.child(
                        text(format!("{} int", sec.internal_link_count))
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.72)),
                    );
                }

                if vp.width >= 640.0 {
                    right = right.child(chunk_fitness_badge(sec.chunk_fitness, p));
                }
            }

            right = right.child(
                text(if expanded { "^" } else { "v" })
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted)),
            );

            let header_row = row()
                .key(format!("content-sec-{order}"))
                .role("button")
                .label(format!("Toggle section {heading_display}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(10.0)
                .center_y()
                .justify_between()
                .radius(8.0)
                .fill(if expanded {
                    rgba(p.sea_soft)
                } else {
                    rgba(p.sunk)
                })
                .border(
                    1.0,
                    if expanded {
                        with_alpha(p.sea, if s.dark { 0.65 } else { 0.55 })
                    } else {
                        with_alpha(p.line, if s.dark { 0.22 } else { 0.14 })
                    },
                )
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| s.toggle_content_section(order))
                .child(left)
                .child(right);

            let mut item_col = col()
                .key(format!("content-sec-wrap-{order}"))
                .w_full()
                .gap(4.0)
                .child(header_row);

            if expanded {
                let drawer_pad_l = (indent + 14.0).min(84.0);
                let mut drawer = col()
                    .key(format!("content-sec-body-{order}"))
                    .w_full()
                    .pl(drawer_pad_l)
                    .pr(12.0)
                    .py(10.0)
                    .gap(8.0)
                    .radius(8.0)
                    .fill(rgba(p.sunk))
                    .border(1.0, with_alpha(p.line_soft, if s.dark { 0.30 } else { 0.38 }));

                let preview = if sec.preview_text.trim().is_empty() {
                    "No body prose captured directly under this heading.".to_owned()
                } else {
                    sec.preview_text.trim().to_owned()
                };
                drawer = drawer.child(
                    text(preview)
                        .font(TY_BODY)
                        .color(rgba(p.ink2))
                        .w_full()
                        .wrap(),
                );

                let mut meta_bits = vec![
                    format!("Lead paragraph: {}w", sec.lead_paragraph_words),
                    format!("Fitness: {}", sec.chunk_fitness.label()),
                ];
                if !elem_txt.is_empty() {
                    meta_bits.push(elem_txt);
                }
                if sec.external_link_count > 0 {
                    meta_bits.push(format!("{} ext links", sec.external_link_count));
                }
                drawer = drawer.child(
                    text(meta_bits.join(" · "))
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.72))
                        .w_full()
                        .wrap(),
                );

                if !sec.links.is_empty() {
                    let mut links_col = col()
                        .key(format!("content-sec-{order}-links"))
                        .w_full()
                        .gap(5.0)
                        .child(
                            text(format!("SECTION LINKS ({})", sec.links.len()))
                                .font(TY_EYEBROW)
                                .color(with_alpha(p.muted, 0.80)),
                        );
                    for (lidx, link) in sec.links.iter().enumerate() {
                        links_col = links_col
                            .child(section_link_row(order, lidx, link, pane, s.dark, p));
                    }
                    drawer = drawer.child(links_col);
                }

                item_col = item_col.child(drawer);
            }

            list = list.child(item_col);
        }
    }

    card_col("content-outline-tree", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading("Heading Outline & Sections", p))
                .child(
                    text(format!(
                        "{} section{} · click row to expand",
                        ca.sections.len(),
                        if ca.sections.len() == 1 { "" } else { "s" }
                    ))
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.72)),
                ),
        )
        .child(list)
}

fn chrome_headings_footnote(s: &State, ca: &ContentAnalysis, p: InkwakePalette) -> El {
    let mut items = col().w_full().gap(4.0);
    for (idx, ch) in ca.chrome_headings.iter().enumerate() {
        items = items.child(
            row()
                .key(format!("chrome-hdg-{idx}"))
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    el().size(5.0, 5.0)
                        .radius(3.0)
                        .fill(with_alpha(p.muted, 0.65)),
                )
                .child(
                    text(format!(
                        "<{}> \"{}\" inside <{}>",
                        ch.tag, ch.text, ch.landmark
                    ))
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.78))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
                )
                .child(spacer()),
        );
    }

    col()
        .key("content-chrome-headings")
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(6.0)
        .radius(10.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line_soft, if s.dark { 0.28 } else { 0.36 }))
        .child(
            text(format!(
                "CHROME-POLLUTED HEADINGS ({} outside main editorial container)",
                ca.chrome_headings.len()
            ))
            .font(TY_EYEBROW)
            .color(with_alpha(p.muted, 0.78)),
        )
        .child(items)
}
