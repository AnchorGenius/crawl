use std::sync::Arc;

use crawl_app_api::{
    ChartExportKind, ChunkFitness, ContentAnalysis, ContentLint, ContentLintSeverity,
    ContentSection, InkwakePalette, OpenHint, PageInspectorData, PaneSlot, SectionLink, TermSignal,
    apply_table_view, sheet_page_content_lints, sheet_page_content_sections,
    sheet_page_editorial_links, sheet_page_top_terms, short_host_label, short_url_path,
};
use rune::shape::{LineCap, Shape};
use rune::{Color, Cursor, El, canvas_with, col, el, row, spacer, text};

use crate::table_ui;
use crate::theme::{
    TY_BODY, TY_EYEBROW, TY_HERO, TY_LABEL, TY_MONO_SM, ViewportLayout, calm_heading, card_col,
    icon_link, link_status_badge, pane_scroll_key, rgba, vscroll_keyed, with_alpha,
};
use crate::State;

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

/// Full-width visual deterministic Content Structure tab (`PageSection::Content`).
///
/// Pairs scannable numbers-first KPIs, a GPU document-flow & link-density minimap,
/// an instant "What Is Linked" target overview, and an interactive Heading + Paragraph
/// tree with inline link chips and deterministic sentence-level anchor/term highlights.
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

    if vp.width >= 960.0 {
        stack = stack.child(
            row()
                .key("content-visual-overview-row")
                .w_full()
                .gap(vp.gap())
                .child(
                    content_flow_minimap_card(s, detail.row.id, ca, pane, p, vp)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(
                    content_linked_targets_card(s, detail, ca, pane, p, vp)
                        .grow(1.15)
                        .shrink()
                        .min_w(0.0),
                ),
        );
    } else {
        stack = stack
            .child(content_flow_minimap_card(s, detail.row.id, ca, pane, p, vp))
            .child(content_linked_targets_card(s, detail, ca, pane, p, vp));
    }

    if !ca.lints.is_empty() {
        stack = stack.child(content_lints_card(s, detail.row.id, ca, pane, p, vp));
    }

    stack = stack
        .child(content_terms_card(s, detail.row.id, ca, pane, p, vp))
        .child(content_outline_tree(s, ca, pane, p, vp));

    if !ca.chrome_headings.is_empty() {
        stack = stack.child(chrome_headings_footnote(s, ca, p));
    }

    if vp.is_stacked() {
        stack
    } else {
        vscroll_keyed(
            stack.w_full().grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("detail-content-scroll", pane),
            p,
        )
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
        "No raw HTML snapshot was saved for this URL. Enable raw HTML capture or re-crawl to inspect headings, paragraphs, readability, and section links."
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
    big_num: String,
    big_color: Color,
    tag: String,
    tag_color: Color,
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
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(
                    text(spec.eyebrow)
                        .font(TY_EYEBROW)
                        .color(with_alpha(p.muted, 0.78)),
                )
                .child(
                    text(spec.tag)
                        .font(TY_MONO_SM)
                        .color(spec.tag_color)
                        .truncate(),
                ),
        )
        .child(
            text(spec.big_num)
                .font(TY_HERO)
                .color(spec.big_color)
                .w_full()
                .truncate(),
        );

    if let Some(el_extra) = spec.extra {
        tile = tile.child(el_extra);
    }

    tile.child(
        text(spec.subline)
            .font(TY_MONO_SM)
            .color(with_alpha(p.muted, 0.76))
            .w_full()
            .wrap(),
    )
}

/// Top 4 numbers-first KPI cards: Body vs Chrome, Editorial Links, Headings & Blocks, Passages & Readability.
fn content_metrics_strip(
    s: &State,
    ca: &ContentAnalysis,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let quiet_bar = with_alpha(p.ink2, if s.dark { 0.45 } else { 0.34 });

    // 1. Signal vs Chrome
    let bloated = ca.signal_ratio_pct < 40 && ca.total_words >= 150;
    let sig_frac = (f32::from(ca.signal_ratio_pct) / 100.0).clamp(0.04, 1.0);
    let sig_bar = row()
        .w_full()
        .h(6.0)
        .radius(3.0)
        .fill(rgba(p.sunk))
        .child(
            el().grow(sig_frac)
                .h_full()
                .radius(3.0)
                .fill(if bloated { rgba(p.warn) } else { rgba(p.sea) }),
        )
        .child(el().grow((1.0 - sig_frac).max(0.0)).h_full());

    let c_signal = metric_tile(
        MetricTileSpec {
            key: "content-metric-signal",
            eyebrow: "BODY VS CHROME",
            big_num: format!("{}%", ca.signal_ratio_pct),
            big_color: if bloated { rgba(p.warn) } else { rgba(p.ink) },
            tag: ca.boundary_kind.label().to_owned(),
            tag_color: with_alpha(p.muted, 0.75),
            subline: format!("{}w body · {}w chrome", ca.body_words, ca.chrome_words),
            extra: Some(sig_bar),
        },
        s.dark,
        p,
    );

    // 2. Editorial Links (immediate numbers: total, internal, external, nofollow, starved sections)
    let total_int: usize = ca.sections.iter().map(|sec| sec.internal_link_count).sum();
    let total_ext: usize = ca.sections.iter().map(|sec| sec.external_link_count).sum();
    let total_links = total_int + total_ext;
    let total_nofollow: usize = ca
        .sections
        .iter()
        .flat_map(|sec| sec.links.iter())
        .filter(|l| l.nofollow)
        .count();
    let starved_secs = ca
        .sections
        .iter()
        .filter(|sec| sec.word_count >= 300 && sec.internal_link_count == 0)
        .count();

    let links_bar = if total_links == 0 {
        row()
            .w_full()
            .h(6.0)
            .radius(3.0)
            .fill(rgba(p.sunk))
            .child(el().grow(1.0).h_full())
    } else {
        let int_frac = (total_int as f32 / total_links as f32).clamp(0.0, 1.0);
        let ext_frac = (1.0 - int_frac).max(0.0);
        let mut r = row().w_full().h(6.0).gap(2.0).radius(3.0).fill(rgba(p.sunk));
        if int_frac > 0.0 {
            r = r.child(
                el().grow(int_frac.max(0.05))
                    .h_full()
                    .radius(3.0)
                    .fill(rgba(p.sea)),
            );
        }
        if ext_frac > 0.0 {
            r = r.child(
                el().grow(ext_frac.max(0.05))
                    .h_full()
                    .radius(3.0)
                    .fill(quiet_bar),
            );
        }
        r
    };

    let mut link_sub = format!("{total_int} internal · {total_ext} external");
    if total_nofollow > 0 {
        link_sub.push_str(&format!(" · {total_nofollow} nf"));
    }
    let (link_tag, link_tag_c) = if starved_secs > 0 {
        (
            format!("{starved_secs} starved"),
            rgba(p.warn),
        )
    } else if !ca.duplicate_link_targets.is_empty() {
        (
            format!("{} dup targets", ca.duplicate_link_targets.len()),
            rgba(p.warn),
        )
    } else if total_links == 0 {
        ("0 in body".to_owned(), rgba(p.warn))
    } else {
        ("Editorial body".to_owned(), rgba(p.sea))
    };

    let c_links = metric_tile(
        MetricTileSpec {
            key: "content-metric-outline",
            eyebrow: "EDITORIAL LINKS",
            big_num: format!("{total_links} link{}", if total_links == 1 { "" } else { "s" }),
            big_color: if total_links == 0 {
                rgba(p.warn)
            } else {
                rgba(p.sea)
            },
            tag: link_tag,
            tag_color: link_tag_c,
            subline: link_sub,
            extra: Some(links_bar),
        },
        s.dark,
        p,
    );

    // 3. Headings & Content Blocks (paragraphs, lists, tables, code, images)
    let hc = &ca.headings_count;
    let total_paras: u32 = ca.sections.iter().map(|sec| sec.elements.paragraphs).sum();
    let total_lists: u32 = ca.sections.iter().map(|sec| sec.elements.lists).sum();
    let total_tables: u32 = ca.sections.iter().map(|sec| sec.elements.tables).sum();
    let total_code: u32 = ca.sections.iter().map(|sec| sec.elements.code_blocks).sum();
    let total_imgs: u32 = ca.sections.iter().map(|sec| sec.elements.images).sum();

    let mut block_bits = vec![format!("{total_paras} paras")];
    if total_lists > 0 {
        block_bits.push(format!("{total_lists} lists"));
    }
    if total_tables > 0 {
        block_bits.push(format!("{total_tables} tbl"));
    }
    if total_code > 0 {
        block_bits.push(format!("{total_code} code"));
    }
    if total_imgs > 0 {
        block_bits.push(format!("{total_imgs} img"));
    }
    let hdg_breakdown = format!("H1:{} · H2:{} · H3:{}", hc.h1, hc.h2, hc.h3);

    let c_blocks = metric_tile(
        MetricTileSpec {
            key: "content-metric-readability",
            eyebrow: "HEADINGS & BLOCKS",
            big_num: format!("{} hdgs", hc.total),
            big_color: if hc.h1 != 1 {
                rgba(p.warn)
            } else {
                rgba(p.ink)
            },
            tag: hdg_breakdown,
            tag_color: with_alpha(p.muted, 0.78),
            subline: block_bits.join(" · "),
            extra: None,
        },
        s.dark,
        p,
    );

    // 4. Passages & Readability
    let pr = &ca.passage;
    let rd = &ca.readability;
    let pass_c = if pr.score < 50 {
        rgba(p.warn)
    } else if pr.score >= 80 {
        rgba(p.good)
    } else {
        rgba(p.ink)
    };
    let grade = if rd.grade_label.is_empty() {
        "No prose"
    } else {
        rd.grade_label.as_str()
    };

    let c_passage = metric_tile(
        MetricTileSpec {
            key: "content-metric-passage",
            eyebrow: "PASSAGES & PROSE",
            big_num: format!("{}/100", pr.score),
            big_color: pass_c,
            tag: format!("Flesch {:.0}", rd.flesch_reading_ease),
            tag_color: if rd.sentence_count > 0 && rd.flesch_reading_ease < 30.0 {
                rgba(p.warn)
            } else {
                with_alpha(p.muted, 0.78)
            },
            subline: format!(
                "{grade} · ~{} tok · {:.1}w/sent",
                pr.total_estimated_tokens, rd.avg_sentence_words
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
            .child(c_links)
            .child(c_blocks)
            .child(c_passage)
    } else if vp.width >= 620.0 {
        col()
            .key("content-metrics-strip")
            .w_full()
            .gap(10.0)
            .child(row().w_full().gap(10.0).child(c_signal).child(c_links))
            .child(row().w_full().gap(10.0).child(c_blocks).child(c_passage))
    } else {
        col()
            .key("content-metrics-strip")
            .w_full()
            .gap(8.0)
            .child(c_signal)
            .child(c_links)
            .child(c_blocks)
            .child(c_passage)
    }
}

/// GPU Document Flow & Link Density Minimap:
/// Visualizes every section from top to bottom as proportional word-weight blocks with
/// painted sea-blue link dots so operators spot content balance and link deserts in 0.5s.
fn content_flow_minimap_card(
    s: &State,
    page_id: i64,
    ca: &ContentAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let sheet = Arc::new(sheet_page_content_sections(Some(ca)));
    let spec = s.table_view_spec("page-content-sections");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix("exp-page-content", "exp-page-content-sec", pane);

    let matched_sections: Vec<&ContentSection> = filtered
        .matching_row_indices
        .iter()
        .filter_map(|&orig_idx| ca.sections.get(orig_idx))
        .collect();

    let blocks: Vec<(u8, u32, usize, usize, ChunkFitness, bool)> = matched_sections
        .iter()
        .map(|sec| {
            let starved = sec.word_count >= 300 && sec.internal_link_count == 0;
            (
                sec.level,
                sec.word_count,
                sec.internal_link_count,
                sec.external_link_count,
                sec.chunk_fitness,
                starved,
            )
        })
        .collect();

    let dark = s.dark;
    let total_weight: f32 = blocks
        .iter()
        .map(|&(_, w, _, _, _, _)| (w.max(22)) as f32)
        .sum::<f32>()
        .max(1.0);

    let rim_c = with_alpha(p.line, if dark { 0.38 } else { 0.24 });
    let good_fill = rgba(p.good_soft);
    let warn_fill = rgba(p.warn_soft);
    let normal_fill = if dark {
        with_alpha(p.sunk, 0.90)
    } else {
        rgba(p.sunk)
    };
    let good_top = rgba(p.good);
    let warn_top = rgba(p.warn);
    let sea_c = rgba(p.sea);
    let ext_dot_c = with_alpha(p.muted, 0.72);
    let quiet_top = with_alpha(p.ink2, if dark { 0.50 } else { 0.35 });

    let blocks_for_canvas = blocks.clone();
    let minimap_canvas = canvas_with(move |size, _| {
        let mut shape = Shape::new();
        let w = size[0];
        let h = size[1];
        if w <= 16.0 || h <= 16.0 || blocks_for_canvas.is_empty() {
            return shape;
        }
        let gap = 4.0;
        let count = blocks_for_canvas.len();
        let avail_w = (w - gap * (count.saturating_sub(1) as f32)).max(16.0);
        let mut x = 0.0;

        for &(level, words, int_n, ext_n, fitness, starved) in &blocks_for_canvas {
            let share = (words.max(22) as f32) / total_weight;
            let bw = (share * avail_w).max(12.0).min(w - x);
            if bw <= 2.0 {
                break;
            }
            let (fill_c, top_c) = if starved || fitness == ChunkFitness::Dense {
                (warn_fill, warn_top)
            } else if fitness == ChunkFitness::Ideal {
                (good_fill, good_top)
            } else {
                (normal_fill, if level <= 1 { sea_c } else { quiet_top })
            };

            // Section proportional card
            shape = shape.rounded_rect([x, 2.0, bw, h - 4.0], 5.0, fill_c);
            let border_svg = format!(
                "M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} Z",
                x + 0.5,
                2.5,
                x + bw - 0.5,
                2.5,
                x + bw - 0.5,
                h - 2.5,
                x + 0.5,
                h - 2.5
            );
            shape = shape.stroke_svg(&border_svg, 1.0, LineCap::Butt, rim_c);

            // Heading level cap bar along top edge (H1 thickest, H2 medium, H3+ slim)
            let cap_h = match level {
                0 | 1 => 5.0,
                2 => 3.5,
                _ => 2.2,
            };
            shape = shape.rounded_rect([x + 1.0, 2.5, (bw - 2.0).max(2.0), cap_h], 2.0, top_c);

            // Paint internal (sea) and external (muted) link pips along lower half
            let total_dots = (int_n + ext_n).min(8);
            if total_dots > 0 && bw >= 16.0 {
                let dot_r = 3.0;
                let step = 9.0_f32.min((bw - 10.0) / total_dots.max(1) as f32);
                let start_x = x + 7.0;
                let dot_y = h - 13.0;
                for d in 0..total_dots {
                    let cx = start_x + d as f32 * step;
                    if cx + dot_r > x + bw - 3.0 {
                        break;
                    }
                    let dc = if d < int_n { sea_c } else { ext_dot_c };
                    shape = shape.rounded_rect(
                        [cx - dot_r, dot_y - dot_r, dot_r * 2.0, dot_r * 2.0],
                        dot_r,
                        dc,
                    );
                }
            }

            x += bw + gap;
        }
        shape
    })
    .w_full()
    .h(46.0);

    // Compact legend + section tick labels
    let legend = row()
        .gap(10.0)
        .center_y()
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(el().size(6.5, 6.5).radius(4.0).fill(rgba(p.sea)))
                .child(
                    text("Internal link")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.78)),
                ),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(el().size(6.5, 6.5).radius(4.0).fill(rgba(p.good)))
                .child(
                    text("Ideal chunk")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.78)),
                ),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(el().size(6.5, 6.5).radius(4.0).fill(rgba(p.warn)))
                .child(
                    text("Dense / starved")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.78)),
                ),
        );

    let controls_bar = table_ui::table_controls_bar(
        key_prefix,
        "page-content-sections",
        "Page Content Sections",
        sheet.clone(),
        ChartExportKind::PageContentSections { page_id },
        Vec::new(),
        s,
        p,
    );
    let inline_legend = vp.width >= 1640.0;

    let mut ticks = row().w_full().gap(5.0).center_y();
    let max_ticks = if vp.width >= 1120.0 { 6 } else { 5 };
    if !ca.sections.is_empty() && matched_sections.is_empty() {
        ticks = ticks.child(
            text("No sections match the active column filters.")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.78)),
        );
    } else {
        for (idx, sec) in matched_sections.iter().take(max_ticks).enumerate() {
            let lvl = if sec.level == 0 {
                "Lead".to_owned()
            } else {
                format!("H{}", sec.level)
            };
            let short_h = if sec.heading_text.chars().count() > 14 {
                let cut: String = sec.heading_text.chars().take(13).collect();
                format!("{cut}...")
            } else {
                sec.heading_text.clone()
            };
            let sec_ord = sec.order;
            ticks = ticks.child(
                row()
                    .key(format!("minimap-tick-{idx}"))
                    .role("button")
                    .label(format!("Inspect section {}", sec.heading_text))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .px(5.0)
                    .py(2.0)
                    .gap(4.0)
                    .center_y()
                    .radius(4.0)
                    .hover_fill(rgba(p.sea_soft))
                    .on_press(move |s: &mut State| s.expand_content_section(sec_ord))
                    .child(
                        text(lvl)
                            .font(TY_EYEBROW)
                            .color(with_alpha(p.muted, 0.80)),
                    )
                    .child(
                        text(short_h)
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.72))
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    ),
            );
        }
    }

    let mut card = card_col("content-flow-minimap", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(8.0);
    if inline_legend {
        card = card.child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading("Document Flow & Link Map", p))
                .child(row().gap(10.0).center_y().child(legend).child(controls_bar)),
        );
    } else if vp.width < 480.0 {
        card = card
            .child(calm_heading("Document Flow & Link Map", p))
            .child(row().w_full().center_y().child(spacer()).child(controls_bar))
            .child(legend);
    } else {
        card = card
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("Document Flow & Link Map", p))
                    .child(controls_bar),
            )
            .child(legend);
    }

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-content-sections",
        "Page Content Sections",
        sheet,
        filtered.total_rows,
        filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(minimap_canvas).child(ticks)
}

struct EditorialLinkRow<'a> {
    target_url: &'a str,
    anchor_text: &'a str,
    section_label: String,
    is_internal: bool,
    target_host: String,
    nofollow: bool,
    new_tab: bool,
}

fn flatten_editorial_links(ca: &ContentAnalysis) -> Vec<EditorialLinkRow<'_>> {
    let mut out = Vec::new();
    for sec in &ca.sections {
        let sec_label = if sec.level == 0 {
            "Intro".to_owned()
        } else if sec.heading_text.trim().is_empty() {
            format!("H{}", sec.level)
        } else {
            format!("H{}: {}", sec.level, sec.heading_text.trim())
        };
        for link in &sec.links {
            out.push(EditorialLinkRow {
                target_url: link.target_url.as_str(),
                anchor_text: link.anchor_text.as_str(),
                section_label: sec_label.clone(),
                is_internal: link.is_internal,
                target_host: short_host_label(&link.target_url),
                nofollow: link.nofollow,
                new_tab: link.new_tab,
            });
        }
    }
    out
}

/// Instant "What Is Linked" visual card right in the overview: sortable and per-column filterable
/// editorial links table backed 1:1 by `sheet_page_editorial_links`.
fn content_linked_targets_card(
    s: &State,
    detail: &PageInspectorData,
    ca: &ContentAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let flat_links = flatten_editorial_links(ca);
    let total_links = flat_links.len();
    let int_count = flat_links.iter().filter(|l| l.is_internal).count();
    let ext_count = total_links.saturating_sub(int_count);

    let sheet = Arc::new(sheet_page_editorial_links(Some(ca)));
    let spec = s.table_view_spec("page-editorial-links");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix(
        "exp-page-editorial-links",
        "exp-page-editorial-links-sec",
        pane,
    );

    let card_w = if vp.width >= 960.0 {
        vp.width * 0.50
    } else {
        vp.width
    };
    let show_section = card_w >= 500.0;
    let show_host = card_w >= 760.0;
    let display_limit = if spec.has_user_controls() { 20 } else { 6 };

    let mut list = col().w_full().gap(5.0);
    if flat_links.is_empty() {
        list = list.child(
            row()
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .radius(7.0)
                .fill(rgba(p.warn_soft))
                .child(icon_link(13.0, rgba(p.warn)))
                .child(
                    text("No editorial links found inside the main content body (all links sit in nav/footer chrome).")
                        .font(TY_MONO_SM)
                        .color(rgba(p.warn))
                        .grow(1.0)
                        .shrink()
                        .wrap(),
                ),
        );
    } else if filtered.matching_row_indices.is_empty() {
        list = list.child(
            el().w_full()
                .px(10.0)
                .py(8.0)
                .radius(7.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No editorial links match the active column filters.")
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        for &orig_idx in filtered.matching_row_indices.iter().take(display_limit) {
            let Some(item) = flat_links.get(orig_idx) else {
                continue;
            };
            let display_url = if item.is_internal {
                short_url_path(item.target_url)
            } else {
                format!(
                    "{}{}",
                    short_host_label(item.target_url),
                    short_url_path(item.target_url)
                )
            };
            let anchor_trimmed = item.anchor_text.trim();
            let anchor_display = if anchor_trimmed.is_empty() {
                "(no anchor)".to_owned()
            } else {
                format!("\"{anchor_trimmed}\"")
            };

            let mut row_el = row()
                .key(format!("linked-target-{orig_idx}"))
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .radius(7.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line_soft, if s.dark { 0.28 } else { 0.35 }));

            if item.is_internal {
                let target_url = item.target_url.to_owned();
                row_el = row_el
                    .role("button")
                    .label(format!("Inspect linked page {display_url}"))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .hover_fill(rgba(p.sea_soft))
                    .on_press(move |s: &mut State| {
                        s.open_page_by_url_in_pane(pane, &target_url, OpenHint::Auto);
                    });
            }

            let mut url_cell = row()
                .grow(1.3)
                .shrink()
                .min_w(0.0)
                .gap(5.0)
                .center_y()
                .child(link_status_badge(detail.status_for_url(item.target_url), p))
                .child(
                    text(display_url)
                        .font(TY_MONO_SM)
                        .color(if item.is_internal {
                            rgba(p.sea)
                        } else {
                            rgba(p.ink2)
                        })
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                );
            if item.nofollow {
                url_cell = url_cell.child(
                    el().px(4.5)
                        .py(1.0)
                        .radius(3.5)
                        .fill(rgba(p.panel))
                        .child(
                            text("nf")
                                .font(TY_MONO_SM)
                                .color(with_alpha(p.muted, 0.75)),
                        ),
                );
            }
            if item.new_tab {
                url_cell = url_cell.child(
                    el().px(4.5)
                        .py(1.0)
                        .radius(3.5)
                        .fill(rgba(p.panel))
                        .child(
                            text("_blank")
                                .font(TY_MONO_SM)
                                .color(with_alpha(p.muted, 0.75)),
                        ),
                );
            }

            row_el = row_el
                .child(
                    row().w(68.0).center_y().child(
                        el().px(6.0)
                            .py(2.0)
                            .radius(4.0)
                            .fill(if item.is_internal {
                                rgba(p.sea_soft)
                            } else {
                                rgba(p.panel)
                            })
                            .child(
                                text(if item.is_internal { "INT" } else { "EXT" })
                                    .font(TY_EYEBROW)
                                    .color(if item.is_internal {
                                        rgba(p.sea)
                                    } else {
                                        with_alpha(p.muted, 0.78)
                                    }),
                            ),
                    ),
                )
                .child(
                    text(anchor_display)
                        .font(TY_LABEL)
                        .color(rgba(p.ink))
                        .grow(0.95)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(url_cell);

            if show_section {
                row_el = row_el.child(
                    text(item.section_label.clone())
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.75))
                        .w(118.0)
                        .truncate(),
                );
            }
            if show_host {
                row_el = row_el.child(
                    text(item.target_host.clone())
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.72))
                        .w(110.0)
                        .truncate(),
                );
            }

            list = list.child(row_el);
        }

        if filtered.matching_row_indices.len() > display_limit {
            list = list.child(
                text(format!(
                    "+{} more editorial links (use Filter or see Outgoing Links tab)",
                    filtered.matching_row_indices.len() - display_limit
                ))
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.72)),
            );
        }
    }

    let controls_bar = table_ui::table_controls_bar(
        key_prefix,
        "page-editorial-links",
        "Editorial Body Links",
        sheet.clone(),
        ChartExportKind::PageEditorialLinks {
            page_id: detail.row.id,
        },
        Vec::new(),
        s,
        p,
    );
    let summary_txt = text(format!(
        "{total_links} links ({int_count} int · {ext_count} ext)"
    ))
    .font(TY_MONO_SM)
    .color(rgba(p.sea));

    let header = if card_w < 480.0 {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("What Is Linked in Editorial Copy", p))
                    .child(summary_txt),
            )
            .child(row().w_full().center_y().child(spacer()).child(controls_bar))
    } else if card_w >= 680.0 {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(calm_heading("What Is Linked in Editorial Copy", p))
            .child(row().gap(8.0).center_y().child(summary_txt).child(controls_bar))
    } else {
        col()
            .w_full()
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("What Is Linked in Editorial Copy", p))
                    .child(controls_bar),
            )
            .child(summary_txt)
    };

    let mut card = card_col("content-linked-targets-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .child(header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-editorial-links",
        "Editorial Body Links",
        sheet.clone(),
        filtered.total_rows,
        filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    if !flat_links.is_empty() {
        let mut col_hdr = row()
            .w_full()
            .px(8.0)
            .py(4.0)
            .gap(8.0)
            .center_y()
            .radius(5.0)
            .fill(rgba(p.sunk))
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-editorial-links",
                    "Editorial Body Links",
                    sheet.clone(),
                    3,
                    "KIND",
                    false,
                    s,
                    p,
                )
                .w(68.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-editorial-links",
                    "Editorial Body Links",
                    sheet.clone(),
                    1,
                    "ANCHOR",
                    false,
                    s,
                    p,
                )
                .grow(0.95)
                .shrink()
                .min_w(0.0),
            )
            .child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-editorial-links",
                    "Editorial Body Links",
                    sheet.clone(),
                    0,
                    "TARGET URL",
                    false,
                    s,
                    p,
                )
                .grow(1.3)
                .shrink()
                .min_w(0.0),
            );
        if show_section {
            col_hdr = col_hdr.child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-editorial-links",
                    "Editorial Body Links",
                    sheet.clone(),
                    2,
                    "SECTION",
                    false,
                    s,
                    p,
                )
                .w(118.0),
            );
        }
        if show_host {
            col_hdr = col_hdr.child(
                table_ui::col_header_cell(
                    key_prefix,
                    "page-editorial-links",
                    "Editorial Body Links",
                    sheet,
                    4,
                    "HOST",
                    false,
                    s,
                    p,
                )
                .w(110.0),
            );
        }
        card = card.child(col_hdr);
    }

    card.child(list)
}

fn lint_colors(sev: ContentLintSeverity, p: InkwakePalette) -> (Color, Color, &'static str) {
    match sev {
        ContentLintSeverity::Critical => (rgba(p.coral_soft), rgba(p.coral), "CRITICAL"),
        ContentLintSeverity::Warning => (rgba(p.warn_soft), rgba(p.warn), "WARNING"),
        ContentLintSeverity::Info => (rgba(p.sea_soft), rgba(p.sea), "INFO"),
    }
}

fn content_lint_row(idx: usize, lint: &ContentLint, dark: bool, p: InkwakePalette) -> El {
    let (bg, fg, tag) = lint_colors(lint.severity, p);
    let target_sec = lint.section_order;

    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(1.5).child(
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
        .px(10.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .fill(bg)
        .border(
            1.0,
            if lint.severity == ContentLintSeverity::Critical {
                with_alpha(p.coral, if dark { 0.55 } else { 0.42 })
            } else {
                with_alpha(p.line_soft, if dark { 0.30 } else { 0.34 })
            },
        )
        .child(el().size(6.0, 6.0).radius(3.0).fill(fg))
        .child(
            el().w(72.0)
                .py(2.0)
                .center()
                .radius(4.0)
                .fill(rgba(p.panel))
                .border(1.0, fg)
                .child(text(tag).font(TY_EYEBROW).color(fg)),
        )
        .child(body);

    if let Some(ord) = target_sec {
        r = r
            .role("button")
            .label(format!("Expand section #{ord}: {}", lint.headline))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover_fill(rgba(p.sea_soft))
            .on_press(move |s: &mut State| s.expand_content_section(ord))
            .child(
                text(format!("Sec #{ord} ->"))
                    .font(TY_MONO_SM)
                    .color(rgba(p.sea)),
            );
    }

    r
}

fn content_lints_card(
    s: &State,
    page_id: i64,
    ca: &ContentAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let sheet = Arc::new(sheet_page_content_lints(Some(ca)));
    let spec = s.table_view_spec("page-content-lints");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix(
        "exp-page-content-lints",
        "exp-page-content-lints-sec",
        pane,
    );

    let mut list = col().w_full().gap(6.0);
    if filtered.matching_row_indices.is_empty() {
        list = list.child(
            el().w_full()
                .px(10.0)
                .py(8.0)
                .radius(7.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No content lints match the active column filters.")
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        for &orig_idx in &filtered.matching_row_indices {
            let Some(lint) = ca.lints.get(orig_idx) else {
                continue;
            };
            list = list.child(content_lint_row(orig_idx, lint, s.dark, p));
        }
    }

    let warn_or_crit = ca
        .lints
        .iter()
        .filter(|l| l.severity != ContentLintSeverity::Info)
        .count();

    let count_txt = text(format!(
        "{} finding{}",
        ca.lints.len(),
        if ca.lints.len() == 1 { "" } else { "s" }
    ))
    .font(TY_MONO_SM)
    .color(if warn_or_crit > 0 {
        rgba(p.warn)
    } else {
        with_alpha(p.muted, 0.78)
    });

    let controls_bar = table_ui::table_controls_bar(
        key_prefix,
        "page-content-lints",
        "Content Structure Lints",
        sheet.clone(),
        ChartExportKind::PageContentLints { page_id },
        Vec::new(),
        s,
        p,
    );

    let header = if vp.width < 640.0 {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("Content Hygiene Lints", p))
                    .child(count_txt),
            )
            .child(row().w_full().center_y().child(spacer()).child(controls_bar))
    } else {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(calm_heading("Content Hygiene Lints", p))
            .child(row().gap(8.0).center_y().child(count_txt).child(controls_bar))
    };

    let mut card = card_col("content-lints-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-content-lints",
        "Content Structure Lints",
        sheet,
        filtered.total_rows,
        filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(list)
}

fn placement_tag(label: &'static str, p: InkwakePalette) -> El {
    el().px(4.5)
        .py(1.0)
        .radius(3.0)
        .fill(rgba(p.panel))
        .border(1.0, with_alpha(p.line_soft, 0.45))
        .child(
            text(label)
                .font(TY_EYEBROW)
                .color(with_alpha(p.muted, 0.80)),
        )
}

fn term_pill(idx: usize, term: &TermSignal, dark: bool, p: InkwakePalette) -> El {
    let mut tags = row().gap(3.0).center_y();
    if term.in_title {
        tags = tags.child(placement_tag("T", p));
    }
    if term.in_h1 {
        tags = tags.child(placement_tag("H1", p));
    }
    if term.in_h2 {
        tags = tags.child(placement_tag("H2", p));
    }
    if term.in_lead {
        tags = tags.child(placement_tag("L", p));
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
        .border(1.0, with_alpha(p.line_soft, if dark { 0.30 } else { 0.40 }))
        .child(
            text(term.term.clone())
                .font(TY_LABEL)
                .color(rgba(p.ink))
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(
            row()
                .gap(5.0)
                .center_y()
                .child(
                    text(format!("x{}", term.count))
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.75)),
                )
                .child(tags),
        )
}

fn content_terms_card(
    s: &State,
    page_id: i64,
    ca: &ContentAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let per_row = if vp.width >= 1040.0 {
        4
    } else if vp.width >= 640.0 {
        2
    } else {
        1
    };

    let sheet = Arc::new(sheet_page_top_terms(Some(ca)));
    let spec = s.table_view_spec("page-top-terms");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix("exp-page-top-terms", "exp-page-top-terms-sec", pane);
    let display_limit = if spec.has_user_controls() { 24 } else { 8 };

    let mut body = col().w_full().gap(6.0);
    if ca.terms.top_terms.is_empty() {
        body = body.child(
            text("Not enough editorial text to extract top recurring terms.")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.72)),
        );
    } else if filtered.matching_row_indices.is_empty() {
        body = body.child(
            el().w_full()
                .px(10.0)
                .py(8.0)
                .radius(7.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No top terms match the active column filters.")
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        let indexed: Vec<(usize, &TermSignal)> = filtered
            .matching_row_indices
            .iter()
            .take(display_limit)
            .filter_map(|&orig_idx| ca.terms.top_terms.get(orig_idx).map(|t| (orig_idx, t)))
            .collect();
        for (ridx, chunk) in indexed.chunks(per_row).enumerate() {
            let mut r = row()
                .key(format!("content-term-row-{ridx}"))
                .w_full()
                .gap(7.0);
            for &(tidx, term) in chunk {
                r = r.child(term_pill(tidx, term, s.dark, p));
            }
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
    let align_txt = text(format!(
        "Title/H1 {}% · In H2 {}% · In Lead {}%",
        ca.terms.title_h1_overlap_pct,
        ca.terms.title_in_h2_pct,
        ca.terms.title_in_lead_pct
    ))
    .font(TY_MONO_SM)
    .color(align_fg)
    .truncate();

    let controls_bar = table_ui::table_controls_bar(
        key_prefix,
        "page-top-terms",
        "Top Content Terms",
        sheet.clone(),
        ChartExportKind::PageTopTerms { page_id },
        Vec::new(),
        s,
        p,
    );

    let header = if vp.width < 920.0 {
        col()
            .w_full()
            .gap(5.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("Top Terms & Title/H1 Alignment", p))
                    .child(controls_bar),
            )
            .child(align_txt)
    } else {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(calm_heading("Top Terms & Title/H1 Alignment", p))
            .child(row().gap(10.0).center_y().child(align_txt).child(controls_bar))
    };

    let mut card = card_col("content-terms-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-top-terms",
        "Top Content Terms",
        sheet,
        filtered.total_rows,
        filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(body)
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

/// Split section preview text deterministically into readable sentences for visual highlighting.
fn split_sentences_for_highlights(text_in: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = text_in.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        current.push(ch);
        let is_end = matches!(ch, '.' | '!' | '?');
        let next_is_space_or_end = chars
            .get(i + 1)
            .is_none_or(|c| c.is_whitespace() || matches!(c, '"' | ')' | ']'));
        if is_end && next_is_space_or_end && current.trim().len() >= 14 {
            sentences.push(current.trim().to_owned());
            current.clear();
        }
    }
    if !current.trim().is_empty() {
        sentences.push(current.trim().to_owned());
    }
    sentences
}

/// Highlighted sentence-by-sentence reader inside an expanded section:
/// - Sea-blue highlight for sentences containing a linked anchor phrase
/// - Warm gold highlighter tint for sentences matching a Top Page Term
/// - Lead sentence badge (`LEAD · Xw`) for quick answer-first inspection
fn highlighted_prose_block(
    sec: &ContentSection,
    top_terms: &[TermSignal],
    dark: bool,
    p: InkwakePalette,
) -> El {
    let sentences = split_sentences_for_highlights(&sec.preview_text);
    let mut col_el = col()
        .key(format!("content-sec-highlights-{}", sec.order))
        .w_full()
        .gap(5.0);

    if sentences.is_empty() {
        return col_el.child(
            text("No body prose captured directly under this heading.")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.72)),
        );
    }

    let term_list: Vec<&str> = top_terms.iter().take(6).map(|t| t.term.as_str()).collect();

    for (sidx, sent) in sentences.iter().take(8).enumerate() {
        let lower = sent.to_ascii_lowercase();
        let matched_anchor: Option<&str> = sec
            .links
            .iter()
            .map(|l| l.anchor_text.trim())
            .find(|a| a.len() >= 3 && lower.contains(&a.to_ascii_lowercase()));

        let matched_terms: Vec<&str> = term_list
            .iter()
            .copied()
            .filter(|t| t.len() >= 3 && lower.contains(&t.to_ascii_lowercase()))
            .take(2)
            .collect();

        let sent_words = sent.split_whitespace().count();
        let is_lead = sidx == 0;

        let (row_bg, accent_opt, badges) = if let Some(anchor) = matched_anchor {
            let mut b = row().gap(5.0).center_y();
            if is_lead {
                b = b.child(
                    el().px(5.0)
                        .py(1.0)
                        .radius(3.0)
                        .fill(rgba(p.panel))
                        .child(
                            text(format!("LEAD · {sent_words}w"))
                                .font(TY_EYEBROW)
                                .color(if sec.lead_paragraph_words <= 65 {
                                    rgba(p.good)
                                } else {
                                    rgba(p.warn)
                                }),
                        ),
                );
            }
            b = b.child(
                row()
                    .px(6.0)
                    .py(1.5)
                    .gap(4.0)
                    .center_y()
                    .radius(4.0)
                    .fill(rgba(p.panel))
                    .border(1.0, with_alpha(p.sea, 0.55))
                    .child(icon_link(10.5, rgba(p.sea)))
                    .child(
                        text(format!("\"{anchor}\""))
                            .font(TY_MONO_SM)
                            .color(rgba(p.sea))
                            .max_w(190.0)
                            .truncate(),
                    ),
            );
            (rgba(p.sea_soft), Some(rgba(p.sea)), Some(b))
        } else if !matched_terms.is_empty() {
            let mut b = row().gap(5.0).center_y();
            if is_lead {
                b = b.child(
                    el().px(5.0)
                        .py(1.0)
                        .radius(3.0)
                        .fill(rgba(p.panel))
                        .child(
                            text(format!("LEAD · {sent_words}w"))
                                .font(TY_EYEBROW)
                                .color(if sec.lead_paragraph_words <= 65 {
                                    rgba(p.good)
                                } else {
                                    rgba(p.warn)
                                }),
                        ),
                );
            }
            for t in &matched_terms {
                b = b.child(
                    el().px(5.5)
                        .py(1.0)
                        .radius(4.0)
                        .fill(rgba(p.panel))
                        .border(1.0, with_alpha(p.gold, 0.65))
                        .child(
                            text(format!("TERM: {t}"))
                                .font(TY_EYEBROW)
                                .color(if dark { rgba(p.gold) } else { rgba(p.warn) }),
                        ),
                );
            }
            (rgba(p.gold_soft), Some(rgba(p.gold)), Some(b))
        } else if is_lead {
            let b = row().gap(5.0).center_y().child(
                el().px(5.0)
                    .py(1.0)
                    .radius(3.0)
                    .fill(rgba(p.panel))
                    .child(
                        text(format!("LEAD · {sent_words}w"))
                            .font(TY_EYEBROW)
                            .color(if sec.lead_paragraph_words <= 65 {
                                rgba(p.good)
                            } else {
                                rgba(p.warn)
                            }),
                    ),
            );
            (Color::TRANSPARENT, None, Some(b))
        } else {
            (Color::TRANSPARENT, None, None)
        };

        let mut sent_col = col().grow(1.0).shrink().min_w(0.0).gap(3.0);
        if let Some(b) = badges {
            sent_col = sent_col.child(b);
        }
        sent_col = sent_col.child(
            text(sent.clone())
                .font(TY_BODY)
                .color(if accent_opt.is_some() {
                    rgba(p.ink)
                } else {
                    rgba(p.ink2)
                })
                .w_full()
                .wrap(),
        );

        let mut sent_row = row()
            .key(format!("sec-{}-sent-{sidx}", sec.order))
            .w_full()
            .px(if accent_opt.is_some() { 8.0 } else { 2.0 })
            .py(if accent_opt.is_some() { 6.0 } else { 2.0 })
            .gap(8.0)
            .radius(6.0)
            .fill(row_bg);

        if let Some(bar_c) = accent_opt {
            sent_row = sent_row.child(el().w(3.0).h(20.0).radius(2.0).fill(bar_c));
        }

        col_el = col_el.child(sent_row.child(sent_col));
    }

    col_el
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
        .gap(7.0)
        .center_y()
        .child(icon_link(
            12.0,
            if link.is_internal {
                rgba(p.sea)
            } else {
                with_alpha(p.muted, 0.65)
            },
        ))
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
                    with_alpha(p.muted, 0.80)
                })
                .grow(1.0)
                .shrink()
                .truncate(),
        );

    let mut flags = row().gap(4.0).center_y();
    let mut has_flags = false;
    if !link.is_internal {
        has_flags = true;
        flags = flags.child(
            el().px(5.0)
                .py(1.0)
                .radius(3.0)
                .fill(rgba(p.sunk))
                .child(text("ext").font(TY_MONO_SM).color(with_alpha(p.muted, 0.78))),
        );
    }
    if link.nofollow {
        has_flags = true;
        flags = flags.child(
            el().px(5.0)
                .py(1.0)
                .radius(3.0)
                .fill(rgba(p.warn_soft))
                .child(text("nofollow").font(TY_MONO_SM).color(rgba(p.warn))),
        );
    }
    if link.sponsored {
        has_flags = true;
        flags = flags.child(
            el().px(5.0)
                .py(1.0)
                .radius(3.0)
                .fill(rgba(p.warn_soft))
                .child(text("sponsored").font(TY_MONO_SM).color(rgba(p.warn))),
        );
    }
    if link.ugc {
        has_flags = true;
        flags = flags.child(
            el().px(5.0)
                .py(1.0)
                .radius(3.0)
                .fill(rgba(p.sunk))
                .child(text("ugc").font(TY_MONO_SM).color(with_alpha(p.muted, 0.78))),
        );
    }
    if link.new_tab {
        has_flags = true;
        flags = flags.child(
            el().px(5.0)
                .py(1.0)
                .radius(3.0)
                .fill(rgba(p.sunk))
                .child(
                    text("_blank")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.78)),
                ),
        );
    }
    if has_flags {
        top = top.child(flags);
    }

    let mut wrap = col()
        .key(format!("sec-{sec_order}-link-{idx}"))
        .w_full()
        .px(9.0)
        .py(7.0)
        .gap(3.0)
        .radius(6.0)
        .fill(rgba(p.panel))
        .border(1.0, with_alpha(p.line_soft, if dark { 0.30 } else { 0.38 }))
        .child(top);

    if !link.context_snippet.trim().is_empty() {
        wrap = wrap.child(
            text(format!("\"{}\"", link.context_snippet.trim()))
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.78))
                .w_full()
                .wrap(),
        );
    }

    if link.is_internal {
        let url = link.target_url.clone();
        wrap = wrap
            .role("button")
            .label(format!("Inspect linked page {}", link.target_url))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover_fill(rgba(p.sea_soft))
            .on_press(move |s: &mut State| {
                s.open_page_by_url_in_pane(pane, &url, OpenHint::Auto);
            });
    }

    wrap
}

/// Interactive Heading + Paragraph Visual Tree:
/// - Inline link chips & opening preview visible BEFORE expanding
/// - `Expand All` / `Collapse All` + `Links Only` filter
/// - Sentence-level anchor & term highlights when expanded!
fn content_outline_tree(
    s: &State,
    ca: &ContentAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let sheet = Arc::new(sheet_page_content_sections(Some(ca)));
    let spec = s.table_view_spec("page-content-sections");
    let filtered = apply_table_view(&sheet, spec);
    let outline_key_prefix = pane_key_prefix(
        "exp-page-content-outline",
        "exp-page-content-outline-sec",
        pane,
    );

    let max_words = ca
        .sections
        .iter()
        .map(|sec| sec.word_count)
        .max()
        .unwrap_or(1)
        .max(1);
    let indent_step = if vp.is_compact() { 10.0 } else { 18.0 };
    let linked_sec_count = ca.sections.iter().filter(|sec| !sec.links.is_empty()).count();

    let mut list = col().w_full().gap(7.0);
    let visible_sections: Vec<&ContentSection> = filtered
        .matching_row_indices
        .iter()
        .filter_map(|&orig_idx| ca.sections.get(orig_idx))
        .filter(|sec| !s.content_links_only || !sec.links.is_empty())
        .collect();

    let visible_len = visible_sections.len();
    let all_orders: Vec<usize> = visible_sections.iter().map(|sec| sec.order).collect();
    let all_expanded = !all_orders.is_empty()
        && all_orders
            .iter()
            .all(|o| s.expanded_content_sections.contains(o));

    if visible_sections.is_empty() {
        list = list.child(
            text(if ca.sections.is_empty() {
                "No heading sections were extracted from the main content container."
            } else if spec.has_user_controls() {
                "No sections match the active column filters."
            } else if s.content_links_only {
                "No sections contain links matching the Links Only filter."
            } else {
                "No heading sections were extracted from the main content container."
            })
            .font(TY_MONO_SM)
            .color(with_alpha(p.muted, 0.72)),
        );
    } else {
        for sec in visible_sections {
            let order = sec.order;
            let expanded = s.expanded_content_sections.contains(&order);
            let indent = (sec.level.saturating_sub(1) as f32 * indent_step).min(72.0);
            let is_container_heading = sec.word_count == 0
                && ca
                    .sections
                    .iter()
                    .any(|child| child.parent_order == Some(sec.order));
            let elem_txt = element_counters_summary(sec);

            let level_label = if sec.level == 0 {
                "LEAD".to_owned()
            } else {
                format!("H{}", sec.level)
            };
            let level_color = if sec.level == 1 {
                rgba(p.sea)
            } else if sec.level == 2 {
                rgba(p.ink)
            } else {
                with_alpha(p.muted, 0.85)
            };

            let heading_display = if sec.heading_text.trim().is_empty() {
                "(Empty heading)".to_owned()
            } else {
                sec.heading_text.clone()
            };

            let mut left = row()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .pl(indent)
                .gap(7.0)
                .center_y()
                .child(
                    el().px(6.0)
                        .py(2.0)
                        .radius(4.0)
                        .fill(rgba(p.panel))
                        .border(1.0, with_alpha(p.line_soft, 0.50))
                        .child(text(level_label).font(TY_EYEBROW).color(level_color)),
                );

            if sec.is_question_heading {
                left = left.child(
                    el().px(5.0)
                        .py(1.5)
                        .radius(4.0)
                        .fill(rgba(p.sea_soft))
                        .child(text("?").font(TY_EYEBROW).color(rgba(p.sea))),
                );
            }

            left = left.child(
                text(heading_display.clone())
                    .font(if sec.level <= 2 { TY_LABEL } else { TY_BODY })
                    .color(if sec.heading_text.trim().is_empty() {
                        rgba(p.warn)
                    } else {
                        rgba(p.ink)
                    })
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            );

            let mut right = row().gap(9.0).center_y();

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
                if vp.width >= 760.0 {
                    let ratio = (sec.word_count as f32 / max_words as f32).clamp(0.04, 1.0);
                    let bar_c = if sec.chunk_fitness == ChunkFitness::Dense {
                        rgba(p.warn)
                    } else {
                        with_alpha(p.ink2, if s.dark { 0.45 } else { 0.32 })
                    };
                    right = right.child(
                        row()
                            .w(46.0)
                            .h(5.0)
                            .radius(3.0)
                            .fill(rgba(p.panel))
                            .child(el().grow(ratio).h_full().radius(3.0).fill(bar_c))
                            .child(el().grow((1.0 - ratio).max(0.0)).h_full()),
                    );
                }

                let para_lbl = if sec.elements.paragraphs > 0 {
                    format!(
                        "{}w · {}p · ~{}t",
                        sec.word_count, sec.elements.paragraphs, sec.estimated_tokens
                    )
                } else {
                    format!("{}w · ~{}t", sec.word_count, sec.estimated_tokens)
                };
                right = right.child(
                    text(para_lbl)
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.78)),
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
                let total_sec_links = sec.internal_link_count + sec.external_link_count;
                if link_starved {
                    right = right.child(
                        row()
                            .px(6.0)
                            .py(2.0)
                            .gap(4.0)
                            .center_y()
                            .radius(4.0)
                            .fill(rgba(p.warn_soft))
                            .border(1.0, with_alpha(p.warn, 0.55))
                            .child(icon_link(11.0, rgba(p.warn)))
                            .child(text("0 int").font(TY_MONO_SM).color(rgba(p.warn))),
                    );
                } else if total_sec_links > 0 {
                    let ltxt = if sec.external_link_count > 0 {
                        format!("{} int · {} ext", sec.internal_link_count, sec.external_link_count)
                    } else {
                        format!("{} int", sec.internal_link_count)
                    };
                    right = right.child(
                        row()
                            .px(6.0)
                            .py(2.0)
                            .gap(4.0)
                            .center_y()
                            .radius(4.0)
                            .fill(rgba(p.sea_soft))
                            .child(icon_link(11.0, rgba(p.sea)))
                            .child(text(ltxt).font(TY_MONO_SM).color(rgba(p.sea))),
                    );
                } else {
                    right = right.child(
                        text("0 links")
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.58)),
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

            let top_header = row()
                .w_full()
                .gap(10.0)
                .center_y()
                .justify_between()
                .child(left)
                .child(right);

            let mut sec_card_inner = col().w_full().gap(5.0).child(top_header);

            // Always-visible compact excerpt + inline linked-anchor chips when collapsed!
            if !expanded && !is_container_heading {
                let preview_pl = (indent + 8.0).min(80.0);
                if !sec.preview_text.trim().is_empty() {
                    sec_card_inner = sec_card_inner.child(
                        text(sec.preview_text.trim().to_owned())
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.78))
                            .w_full()
                            .pl(preview_pl)
                            .truncate(),
                    );
                }
                if !sec.links.is_empty() {
                    let max_inline = if vp.width >= 960.0 { 3 } else { 2 };
                    let mut chips = row().w_full().pl(preview_pl).gap(6.0).center_y();
                    for (lidx, lnk) in sec.links.iter().take(max_inline).enumerate() {
                        let a_txt = if lnk.anchor_text.trim().is_empty() {
                            short_url_path(&lnk.target_url)
                        } else {
                            lnk.anchor_text.trim().to_owned()
                        };
                        let tgt = if lnk.is_internal {
                            short_url_path(&lnk.target_url)
                        } else {
                            short_host_label(&lnk.target_url)
                        };
                        let chip_bg = if lnk.is_internal {
                            rgba(p.sea_soft)
                        } else {
                            rgba(p.panel)
                        };
                        let chip_fg = if lnk.is_internal {
                            rgba(p.sea)
                        } else {
                            with_alpha(p.muted, 0.82)
                        };
                        chips = chips.child(
                            row()
                                .key(format!("sec-{order}-inline-lnk-{lidx}"))
                                .px(6.5)
                                .py(2.0)
                                .gap(4.0)
                                .center_y()
                                .radius(4.0)
                                .fill(chip_bg)
                                .child(icon_link(10.0, chip_fg))
                                .child(
                                    text(format!("\"{a_txt}\" -> {tgt}"))
                                        .font(TY_MONO_SM)
                                        .color(chip_fg)
                                        .max_w(if vp.width >= 960.0 { 380.0 } else { 220.0 })
                                        .truncate(),
                                ),
                        );
                    }
                    if sec.links.len() > max_inline {
                        chips = chips.child(
                            text(format!("+{} more", sec.links.len() - max_inline))
                                .font(TY_MONO_SM)
                                .color(with_alpha(p.muted, 0.72)),
                        );
                    }
                    chips = chips.child(spacer());
                    sec_card_inner = sec_card_inner.child(chips);
                }
            }

            let header_row = el()
                .key(format!("content-sec-{order}"))
                .role("button")
                .label(format!("Toggle section {heading_display}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(10.0)
                .py(8.5)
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
                .child(sec_card_inner);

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
                    .gap(9.0)
                    .radius(8.0)
                    .fill(rgba(p.sunk))
                    .border(
                        1.0,
                        with_alpha(p.line_soft, if s.dark { 0.30 } else { 0.38 }),
                    );

                drawer = drawer.child(highlighted_prose_block(sec, &ca.terms.top_terms, s.dark, p));

                let mut meta_bits = Vec::new();
                if sec.elements.paragraphs > 0 {
                    meta_bits.push(format!("{} paragraphs", sec.elements.paragraphs));
                }
                if sec.lead_paragraph_words > 0 {
                    meta_bits.push(format!("lead paragraph {}w", sec.lead_paragraph_words));
                }
                if !elem_txt.is_empty() {
                    meta_bits.push(elem_txt);
                }
                if sec.elements.images_missing_alt > 0 {
                    meta_bits.push(format!("{} img missing alt", sec.elements.images_missing_alt));
                }
                if !meta_bits.is_empty() {
                    drawer = drawer.child(
                        text(meta_bits.join(" · "))
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.72)),
                    );
                }

                if !sec.links.is_empty() {
                    let mut links_col = col()
                        .key(format!("content-sec-links-{order}"))
                        .w_full()
                        .gap(5.0)
                        .child(
                            text(format!(
                                "SECTION LINKS ({} internal · {} external)",
                                sec.internal_link_count, sec.external_link_count
                            ))
                            .font(TY_EYEBROW)
                            .color(with_alpha(p.muted, 0.78)),
                        );
                    for (lidx, lnk) in sec.links.iter().take(12).enumerate() {
                        links_col = links_col.child(section_link_row(order, lidx, lnk, pane, s.dark, p));
                    }
                    if sec.links.len() > 12 {
                        links_col = links_col.child(
                            text(format!("+{} more links in this section", sec.links.len() - 12))
                                .font(TY_MONO_SM)
                                .color(with_alpha(p.muted, 0.70)),
                        );
                    }
                    drawer = drawer.child(links_col);
                }

                item_col = item_col.child(drawer);
            }

            list = list.child(item_col);
        }
    }

    let filter_btn = el()
        .key("content-filter-links")
        .role("button")
        .label("Filter sections containing links")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(25.0)
        .px(8.5)
        .center()
        .radius(6.0)
        .fill(if s.content_links_only {
            rgba(p.sea_soft)
        } else {
            rgba(p.sunk)
        })
        .border(
            1.0,
            if s.content_links_only {
                rgba(p.sea)
            } else {
                with_alpha(p.line_soft, 0.45)
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .on_press(|s: &mut State| s.content_links_only = !s.content_links_only)
        .child(
            text(format!("Links Only ({linked_sec_count})"))
                .font(TY_MONO_SM)
                .color(if s.content_links_only {
                    rgba(p.sea)
                } else {
                    rgba(p.ink2)
                }),
        );

    let expand_btn = el()
        .key("content-expand-all")
        .role("button")
        .label(if all_expanded {
            "Collapse all sections"
        } else {
            "Expand all sections"
        })
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(25.0)
        .px(8.5)
        .center()
        .radius(6.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line_soft, 0.45))
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            if all_expanded {
                s.collapse_all_content_sections();
            } else {
                s.expand_all_content_sections(&all_orders);
            }
        })
        .child(
            text(if all_expanded {
                "Collapse All"
            } else {
                "Expand All"
            })
            .font(TY_MONO_SM)
            .color(rgba(p.ink2)),
        );

    let mut card = card_col("content-outline-tree", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading(
                    format!("Heading & Paragraph Structure ({})", ca.sections.len()),
                    p,
                ))
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(filter_btn)
                        .child(expand_btn),
                ),
        );

    if let Some(strip) = table_ui::active_filters_strip(
        outline_key_prefix,
        "page-content-sections",
        "Page Content Sections",
        sheet,
        ca.sections.len(),
        visible_len,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(list)
}

fn chrome_headings_footnote(s: &State, ca: &ContentAnalysis, p: InkwakePalette) -> El {
    let mut rows = col().w_full().gap(3.0);
    for (idx, ch) in ca.chrome_headings.iter().take(6).enumerate() {
        rows = rows.child(
            text(format!(
                "· <{}> \"{}\" inside <{}>",
                ch.tag, ch.text, ch.landmark
            ))
            .key(format!("chrome-hdg-{idx}"))
            .font(TY_MONO_SM)
            .color(with_alpha(p.muted, 0.72))
            .w_full()
            .truncate(),
        );
    }

    col()
        .key("content-chrome-headings")
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(5.0)
        .radius(9.0)
        .fill(with_alpha(p.sunk, if s.dark { 0.45 } else { 0.55 }))
        .border(1.0, with_alpha(p.line_soft, if s.dark { 0.28 } else { 0.36 }))
        .child(
            text(format!(
                "CHROME-POLLUTED HEADINGS ({} outside main editorial container)",
                ca.chrome_headings.len()
            ))
            .font(TY_EYEBROW)
            .color(with_alpha(p.muted, 0.78)),
        )
        .child(rows)
}
