use std::sync::Arc;

use crawl_app_api::{
    ChartExportKind, ColumnFilter, ColumnFilterOp, InkwakePalette, JsonLdBlock, PageInspectorData,
    PaneSlot, RichResultEligibility, SchemaEntity, SchemaEntityStatus, SchemaFinding,
    SchemaParityCheck, SchemaPropStatus, SchemaProperty, SchemaSeverity, SchemaSyntax,
    SchemaValueKind, StructuredDataAnalysis, apply_table_view, sheet_page_discovery,
    sheet_page_rich_results, sheet_page_schema_entities, sheet_page_schema_findings,
    short_host_label,
};
use rune::{Color, Cursor, El, col, el, row, spacer, text};

use crate::export_ui;
use crate::mascot::{self, GeniusSlotId, GeniusState};
use crate::table_ui;
use crate::theme::{
    TY_BODY, TY_EYEBROW, TY_HERO, TY_LABEL, TY_MONO, TY_MONO_SM, ViewportLayout, action_button,
    calm_heading, card_col, pane_scroll_key, rgba, vscroll_keyed, with_alpha,
};
use crate::{SchemaEntityFilter, State};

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

/// Full-width visual deterministic Schema & Rich Results tab (`PageSection::Schema`).
///
/// Surfaces Schema Health KPIs, Rich Result Eligibility cards, an unfurled Social Card preview,
/// HTML <-> Schema 1:1 parity checks, validation findings, a filterable collapsible Entity Graph,
/// raw JSON-LD script blocks, and international/discovery metadata.
pub fn detail_schema_view(
    s: &State,
    detail: &PageInspectorData,
    structured: Option<&StructuredDataAnalysis>,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let Some(sd) = structured.filter(|d| d.has_source_html) else {
        return empty_schema_state(s, detail, p, vp);
    };

    let mut stack = col()
        .key("detail-schema-stack")
        .w_full()
        .pr(if vp.is_stacked() { 0.0 } else { 6.0 })
        .pb(10.0)
        .gap(vp.gap())
        .child(schema_metrics_strip(s, sd, p, vp));

    // Row 2: 2-Column Visual Overview (Rich Result Eligibility + Social Share Preview & Parity)
    if !vp.is_compact() {
        stack = stack.child(
            row()
                .key("schema-visual-overview-row")
                .w_full()
                .gap(vp.gap())
                .child(
                    rich_results_card(s, detail.row.id, sd, pane, p, vp)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(
                    social_and_parity_card(s, sd, p, vp)
                        .grow(1.1)
                        .shrink()
                        .min_w(0.0),
                ),
        );
    } else {
        stack = stack
            .child(rich_results_card(s, detail.row.id, sd, pane, p, vp))
            .child(social_and_parity_card(s, sd, p, vp));
    }

    // Row 3: Validation & Parity Findings
    stack = stack.child(findings_card(s, detail.row.id, sd, pane, p, vp));

    // Row 4: Entity Graph & Property Inspector
    stack = stack.child(entity_graph_card(s, detail.row.id, sd, pane, p, vp));

    // Row 5: Bottom 2-Column Technical Strip (Raw JSON-LD Blocks + Discovery & International)
    if !vp.is_compact() {
        stack = stack.child(
            row()
                .key("schema-technical-strip")
                .w_full()
                .gap(vp.gap())
                .child(
                    json_ld_blocks_card(s, sd, p)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(
                    discovery_card(s, detail.row.id, sd, pane, p, vp)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                ),
        );
    } else {
        stack = stack
            .child(json_ld_blocks_card(s, sd, p))
            .child(discovery_card(s, detail.row.id, sd, pane, p, vp));
    }

    if vp.is_stacked() {
        stack
    } else {
        vscroll_keyed(
            stack.w_full().grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("detail-schema-scroll", pane),
            p,
        )
    }
}

fn empty_schema_state(
    s: &State,
    detail: &PageInspectorData,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let subtitle = if detail.has_raw_snapshot {
        "Structured data analysis is not available yet for this snapshot. Re-fetch live or re-crawl to parse Schema.org JSON-LD, Microdata, RDFa, OpenGraph, and hreflang."
    } else {
        "No raw HTML snapshot was saved for this URL. Click Re-fetch Live or re-crawl with raw HTML capture enabled to inspect Schema.org markup, Rich Results, Social Cards, and 1:1 HTML parity."
    };
    let url_verify = detail.row.url.clone();

    let mut empty_body = row().w_full().gap(14.0).center_y();
    if let Some((_, plate)) = mascot::slot_plate_if_enabled(
        s.show_mascot,
        GeniusSlotId::EmptyState,
        GeniusState::Waiting,
        s.dark,
        56.0,
    ) {
        empty_body = empty_body.child(plate.key("mascot-schema-empty"));
    }
    empty_body = empty_body.child(
        text(subtitle)
            .font(TY_BODY)
            .color(with_alpha(p.muted, 0.84))
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .wrap(),
    );

    let card = card_col("detail-schema-empty", s.dark, p)
        .w_full()
        .padding(20.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(10.0)
                .child(calm_heading("Schema & Rich Results", p))
                .child(
                    action_button(
                        "schema-empty-refetch",
                        if s.verify_in_progress {
                            "Fetching..."
                        } else {
                            "Re-fetch Live"
                        },
                        false,
                        p,
                    )
                    .h(26.0)
                    .px(10.0)
                    .on_press(move |s: &mut State| {
                        s.reverify_single_page(url_verify.clone());
                    }),
                ),
        )
        .child(empty_body);

    if vp.is_stacked() {
        card
    } else {
        col()
            .key("detail-schema-empty-wrap")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(card)
    }
}

/// Returns whether an entity should be expanded by default before manual toggles.
pub fn entity_default_expanded(s: &State, idx: usize, entity: &SchemaEntity) -> bool {
    s.schema_expand_all
        || idx < 3
        || matches!(
            entity.status,
            SchemaEntityStatus::Invalid | SchemaEntityStatus::Warnings
        )
}

/// Returns whether an entity card is currently expanded, combining defaults and per-entity toggles.
pub fn is_entity_expanded(s: &State, idx: usize, entity: &SchemaEntity) -> bool {
    let base = entity_default_expanded(s, idx, entity);
    if s.schema_toggled_entities.contains(&entity.id) {
        !base
    } else {
        base
    }
}

fn is_block_expanded(s: &State, block: &JsonLdBlock) -> bool {
    let base = block.parse_error.is_some();
    if s.schema_toggled_blocks.contains(&block.index) {
        !base
    } else {
        base
    }
}

fn badge_pill(label: impl Into<String>, bg: Color, border_c: Color, fg: Color) -> El {
    el().px(6.5)
        .py(2.0)
        .radius(4.5)
        .fill(bg)
        .border(1.0, border_c)
        .child(text(label.into()).font(TY_MONO_SM).color(fg).truncate())
}

fn eyebrow_badge(label: impl Into<String>, bg: Color, border_c: Color, fg: Color) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(4.0)
        .fill(bg)
        .border(1.0, border_c)
        .child(text(label.into()).font(TY_EYEBROW).color(fg))
}

fn progress_bar(frac: f32, fill_color: Color, p: InkwakePalette) -> El {
    let clamped = frac.clamp(0.0, 1.0);
    if clamped <= 0.001 {
        return row()
            .w_full()
            .h(6.0)
            .radius(3.0)
            .fill(rgba(p.sunk))
            .child(el().grow(1.0).h_full());
    }
    let filled = clamped.max(0.04);
    let rest = (1.0 - filled).max(0.0);
    row()
        .w_full()
        .h(6.0)
        .radius(3.0)
        .fill(rgba(p.sunk))
        .child(el().grow(filled).h_full().radius(3.0).fill(fill_color))
        .child(el().grow(rest).h_full())
}

struct KpiTileSpec {
    key: &'static str,
    eyebrow: &'static str,
    big_num: String,
    big_color: Color,
    pill_label: String,
    pill_bg: Color,
    pill_border: Color,
    pill_fg: Color,
    bar_frac: f32,
    bar_color: Color,
    footer: String,
}

fn kpi_tile(spec: KpiTileSpec, dark: bool, p: InkwakePalette) -> El {
    col()
        .key(spec.key)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(12.0)
        .gap(6.0)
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
                        .color(with_alpha(p.muted, 0.80)),
                )
                .child(badge_pill(
                    spec.pill_label,
                    spec.pill_bg,
                    spec.pill_border,
                    spec.pill_fg,
                )),
        )
        .child(
            text(spec.big_num)
                .font(TY_HERO)
                .color(spec.big_color)
                .w_full()
                .truncate(),
        )
        .child(progress_bar(spec.bar_frac, spec.bar_color, p))
        .child(
            text(spec.footer)
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.78))
                .w_full()
                .wrap(),
        )
}

/// Row 1: 4-Card KPI Strip (4-up on Wide/Desktop, 2x2 on Medium, stacked on Compact).
fn schema_metrics_strip(
    s: &State,
    sd: &StructuredDataAnalysis,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let soft_border = with_alpha(p.line_soft, if s.dark { 0.34 } else { 0.42 });

    // 1. SCHEMA HEALTH
    let health_color = if sd.health_score >= 80 {
        rgba(p.good)
    } else if sd.health_score >= 55 {
        rgba(p.warn)
    } else {
        rgba(p.coral)
    };
    let (h_pill, h_bg, h_bdr, h_fg) = if sd.syntax_error_count > 0 {
        (
            format!("{} syntax err", sd.syntax_error_count),
            rgba(p.coral_soft),
            with_alpha(p.coral, 0.60),
            rgba(p.coral),
        )
    } else {
        (
            format!("{} entities", sd.entities.len()),
            rgba(p.sunk),
            soft_border,
            rgba(p.ink2),
        )
    };
    let c_health = kpi_tile(
        KpiTileSpec {
            key: "schema-metric-health",
            eyebrow: "SCHEMA HEALTH",
            big_num: format!("{}/100", sd.health_score),
            big_color: health_color,
            pill_label: h_pill,
            pill_bg: h_bg,
            pill_border: h_bdr,
            pill_fg: h_fg,
            bar_frac: f32::from(sd.health_score) / 100.0,
            bar_color: health_color,
            footer: format!(
                "{} JSON-LD · {} Micro · {} RDFa",
                sd.json_ld_count, sd.microdata_count, sd.rdfa_count
            ),
        },
        s.dark,
        p,
    );

    // 2. RICH RESULTS
    let total_rich = sd.rich_results.len();
    let eligible_rich = sd.eligible_rich_count();
    let incomplete_rich = total_rich.saturating_sub(eligible_rich);
    let (rich_big_c, rich_bar_c) = if total_rich == 0 {
        (with_alpha(p.muted, 0.82), with_alpha(p.muted, 0.45))
    } else if incomplete_rich == 0 {
        (rgba(p.good), rgba(p.good))
    } else if eligible_rich > 0 {
        (rgba(p.warn), rgba(p.warn))
    } else {
        (rgba(p.coral), rgba(p.coral))
    };
    let (r_pill, r_bg, r_bdr, r_fg) = if incomplete_rich > 0 {
        (
            format!("{incomplete_rich} need fields"),
            rgba(p.warn_soft),
            with_alpha(p.warn, 0.58),
            rgba(p.warn),
        )
    } else if total_rich > 0 {
        (
            "All valid".to_owned(),
            rgba(p.good_soft),
            with_alpha(p.good, 0.55),
            rgba(p.good),
        )
    } else {
        (
            "None".to_owned(),
            rgba(p.sunk),
            soft_border,
            with_alpha(p.muted, 0.80),
        )
    };
    let rich_frac = if total_rich == 0 {
        0.0
    } else {
        eligible_rich as f32 / total_rich as f32
    };
    let c_rich = kpi_tile(
        KpiTileSpec {
            key: "schema-metric-rich",
            eyebrow: "RICH RESULTS",
            big_num: format!("{eligible_rich} eligible"),
            big_color: rich_big_c,
            pill_label: r_pill,
            pill_bg: r_bg,
            pill_border: r_bdr,
            pill_fg: r_fg,
            bar_frac: rich_frac,
            bar_color: rich_bar_c,
            footer: format!(
                "{total_rich} rich feature{} detected",
                if total_rich == 1 { "" } else { "s" }
            ),
        },
        s.dark,
        p,
    );

    // 3. SOCIAL CARDS
    let soc = &sd.social;
    let pct = soc.card_completeness_pct;
    let rel_img = (soc.og_image.is_some() && !soc.og_image_is_absolute)
        || (soc.twitter_image.is_some() && !soc.twitter_image_is_absolute);
    let soc_color = if pct >= 80 && !rel_img {
        rgba(p.good)
    } else if pct >= 40 || rel_img {
        rgba(p.warn)
    } else {
        rgba(p.coral)
    };
    let (s_pill, s_bg, s_bdr, s_fg) = if rel_img {
        (
            "Img relative".to_owned(),
            rgba(p.warn_soft),
            with_alpha(p.warn, 0.60),
            rgba(p.warn),
        )
    } else if let Some(card) = soc.twitter_card.as_deref().filter(|c| !c.trim().is_empty()) {
        let short_card = if card == "summary_large_image" {
            "large_image".to_owned()
        } else {
            card.to_owned()
        };
        (
            short_card,
            rgba(p.sea_soft),
            with_alpha(p.sea, 0.50),
            rgba(p.sea),
        )
    } else {
        (
            "OG + X".to_owned(),
            rgba(p.sunk),
            soft_border,
            with_alpha(p.muted, 0.82),
        )
    };
    let flag = |ok: bool| if ok { "ok" } else { "miss" };
    let soc_footer = format!(
        "title:{} · desc:{} · img:{} · card:{}",
        flag(soc.og_title.is_some()),
        flag(soc.og_description.is_some()),
        flag(soc.og_image.is_some()),
        flag(soc.twitter_card.is_some()),
    );
    let c_social = kpi_tile(
        KpiTileSpec {
            key: "schema-metric-social",
            eyebrow: "SOCIAL CARDS",
            big_num: format!("{pct}%"),
            big_color: soc_color,
            pill_label: s_pill,
            pill_bg: s_bg,
            pill_border: s_bdr,
            pill_fg: s_fg,
            bar_frac: f32::from(pct) / 100.0,
            bar_color: soc_color,
            footer: soc_footer,
        },
        s.dark,
        p,
    );

    // 4. PARITY & DISCOVERY
    let total_parity = sd.parity_checks.len();
    let matched_parity = sd.parity_checks.iter().filter(|c| c.matched).count();
    let mismatches = total_parity.saturating_sub(matched_parity);
    let hreflang_n = sd.discovery.hreflang_links.len();
    let feeds_n = sd.discovery.feeds.len();
    let lang_str = sd.discovery.lang_attr.as_deref().unwrap_or("-");

    let (p_big, p_big_c, p_frac, p_bar_c) = if total_parity > 0 {
        let col_c = if mismatches > 0 {
            rgba(p.coral)
        } else {
            rgba(p.good)
        };
        (
            format!("{matched_parity}/{total_parity}"),
            col_c,
            matched_parity as f32 / total_parity as f32,
            col_c,
        )
    } else {
        (
            format!("{hreflang_n} langs"),
            rgba(p.ink),
            if hreflang_n > 0 { 1.0 } else { 0.0 },
            rgba(p.sea),
        )
    };
    let (p_pill, p_bg, p_bdr, p_fg) = if mismatches > 0 {
        (
            format!("{mismatches} drift"),
            rgba(p.coral_soft),
            with_alpha(p.coral, 0.62),
            rgba(p.coral),
        )
    } else if total_parity > 0 {
        (
            "1:1 Match".to_owned(),
            rgba(p.good_soft),
            with_alpha(p.good, 0.55),
            rgba(p.good),
        )
    } else {
        (
            "Discovery".to_owned(),
            rgba(p.sunk),
            soft_border,
            with_alpha(p.muted, 0.80),
        )
    };
    let c_parity = kpi_tile(
        KpiTileSpec {
            key: "schema-metric-parity",
            eyebrow: "PARITY & DISCOVERY",
            big_num: p_big,
            big_color: p_big_c,
            pill_label: p_pill,
            pill_bg: p_bg,
            pill_border: p_bdr,
            pill_fg: p_fg,
            bar_frac: p_frac,
            bar_color: p_bar_c,
            footer: format!("{hreflang_n} hreflang · {feeds_n} feeds · lang:{lang_str}"),
        },
        s.dark,
        p,
    );

    if vp.width >= 1020.0 {
        row()
            .key("schema-metrics-strip")
            .w_full()
            .gap(10.0)
            .child(c_health)
            .child(c_rich)
            .child(c_social)
            .child(c_parity)
    } else if vp.width >= 620.0 {
        col()
            .key("schema-metrics-strip")
            .w_full()
            .gap(10.0)
            .child(row().w_full().gap(10.0).child(c_health).child(c_rich))
            .child(row().w_full().gap(10.0).child(c_social).child(c_parity))
    } else {
        col()
            .key("schema-metrics-strip")
            .w_full()
            .gap(8.0)
            .child(c_health)
            .child(c_rich)
            .child(c_social)
            .child(c_parity)
    }
}

/// Row 2 Left Card: Rich Result Eligibility.
fn rich_results_card(
    s: &State,
    page_id: i64,
    sd: &StructuredDataAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let total = sd.rich_results.len();
    let eligible = sd.eligible_rich_count();

    let sheet = Arc::new(sheet_page_rich_results(Some(sd)));
    let spec = s.table_view_spec("page-rich-results");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix(
        "exp-page-rich-results",
        "exp-page-rich-results-sec",
        pane,
    );

    let mut body = col().w_full().gap(7.0);

    if sd.rich_results.is_empty() {
        if sd.entities.is_empty() {
            body = body.child(
                col()
                    .w_full()
                    .padding(11.0)
                    .gap(4.0)
                    .radius(8.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("No Schema.org structured data detected on this page.")
                            .font(TY_LABEL)
                            .color(rgba(p.ink))
                            .w_full()
                            .wrap(),
                    )
                    .child(
                        text("Add JSON-LD for Article, Product, SoftwareApplication, FAQPage, or BreadcrumbList to unlock Rich Result eligibility.")
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.80))
                            .w_full()
                            .wrap(),
                    ),
            );
        } else {
            let mut seen_types: Vec<String> = Vec::new();
            for ent in &sd.entities {
                if !seen_types.contains(&ent.primary_type) {
                    seen_types.push(ent.primary_type.clone());
                }
            }
            let mut chips = row().w_full().gap(5.0).center_y();
            for (idx, ty) in seen_types.iter().take(6).enumerate() {
                chips = chips.child(
                    badge_pill(
                        ty.clone(),
                        rgba(p.panel),
                        with_alpha(p.line_soft, 0.45),
                        rgba(p.ink2),
                    )
                    .key(format!("non-rich-type-{idx}")),
                );
            }
            chips = chips.child(spacer());
            body = body.child(
                col()
                    .w_full()
                    .padding(11.0)
                    .gap(7.0)
                    .radius(8.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("Detected entities do not map to a Rich Result feature yet:")
                            .font(TY_LABEL)
                            .color(rgba(p.ink))
                            .w_full()
                            .wrap(),
                    )
                    .child(chips)
                    .child(
                        text("Rich Result validators check Article, Product, SoftwareApplication, FAQPage, HowTo, Event, Recipe, JobPosting, Organization, WebSite, and BreadcrumbList.")
                            .font(TY_MONO_SM)
                            .color(with_alpha(p.muted, 0.78))
                            .w_full()
                            .wrap(),
                    ),
            );
        }
    } else if filtered.matching_row_indices.is_empty() {
        body = body.child(
            el().w_full()
                .padding(11.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No rich result features match the active column filters.")
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        for &orig_idx in &filtered.matching_row_indices {
            let Some(rr) = sd.rich_results.get(orig_idx) else {
                continue;
            };
            body = body.child(rich_result_item_card(s, sd, orig_idx, rr, p));
        }
    }

    let summary_color = if total == 0 {
        with_alpha(p.muted, 0.78)
    } else if eligible == total {
        rgba(p.good)
    } else {
        rgba(p.warn)
    };
    let summary_txt = text(if total == 0 {
        "0 features".to_owned()
    } else {
        format!("{eligible}/{total} eligible")
    })
    .font(TY_MONO_SM)
    .color(summary_color);

    let controls_bar = table_ui::table_controls_bar(
        key_prefix,
        "page-rich-results",
        "Rich Result Eligibility",
        sheet.clone(),
        ChartExportKind::PageRichResults { page_id },
        Vec::new(),
        s,
        p,
    );

    let card_w = if vp.is_compact() {
        vp.width
    } else {
        vp.width * 0.45
    };
    let header = if card_w < 540.0 {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("Rich Result Eligibility", p))
                    .child(summary_txt),
            )
            .child(row().w_full().center_y().child(spacer()).child(controls_bar))
    } else {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(calm_heading("Rich Result Eligibility", p))
            .child(row().gap(8.0).center_y().child(summary_txt).child(controls_bar))
    };

    let mut card = card_col("schema-rich-results-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-rich-results",
        "Rich Result Eligibility",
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

fn rich_result_item_card(
    s: &State,
    sd: &StructuredDataAnalysis,
    idx: usize,
    rr: &RichResultEligibility,
    p: InkwakePalette,
) -> El {
    let (status_lbl, st_bg, st_bdr, st_fg) = if rr.eligible {
        (
            "ELIGIBLE",
            rgba(p.good_soft),
            with_alpha(p.good, 0.60),
            rgba(p.good),
        )
    } else if !rr.invalid_fields.is_empty() {
        (
            "INVALID",
            rgba(p.coral_soft),
            with_alpha(p.coral, 0.65),
            rgba(p.coral),
        )
    } else {
        (
            "INCOMPLETE",
            rgba(p.warn_soft),
            with_alpha(p.warn, 0.62),
            rgba(p.warn),
        )
    };

    let matched = sd
        .entities
        .iter()
        .enumerate()
        .find(|(_, e)| e.id == rr.entity_id);
    let req_rec_txt = matched.and_then(|(_, e)| {
        if e.required_total > 0 || e.recommended_total > 0 {
            Some(format!(
                "{}/{} req · {}/{} rec",
                e.required_present, e.required_total, e.recommended_present, e.recommended_total
            ))
        } else {
            None
        }
    });
    let default_exp = matched.is_some_and(|(eidx, e)| entity_default_expanded(s, eidx, e));
    let target_entity_id = rr.entity_id.clone();

    let mut header = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .gap(6.0)
                .center_y()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(eyebrow_badge(status_lbl, st_bg, st_bdr, st_fg))
                .child(
                    text(rr.feature.clone())
                        .font(TY_LABEL)
                        .color(rgba(p.ink))
                        .truncate(),
                )
                .child(badge_pill(
                    rr.schema_type.clone(),
                    rgba(p.panel),
                    with_alpha(p.line_soft, 0.45),
                    rgba(p.sea),
                )),
        );

    let mut right_meta = row().gap(6.0).center_y();
    if let Some(counters) = req_rec_txt {
        right_meta = right_meta.child(
            text(counters)
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.80)),
        );
    }
    right_meta = right_meta.child(
        text("Inspect ->")
            .font(TY_MONO_SM)
            .color(rgba(p.sea)),
    );
    header = header.child(right_meta);

    let mut inner = col()
        .key(format!("schema-rich-card-{idx}"))
        .role("button")
        .label(format!("Inspect {} ({}) entity below", rr.feature, rr.schema_type))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .radius(8.0)
        .fill(rgba(p.sunk))
        .border(
            1.0,
            if !rr.eligible {
                st_bdr
            } else {
                with_alpha(p.line, if s.dark { 0.24 } else { 0.14 })
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            s.focus_schema_entity(&target_entity_id, default_exp);
        })
        .child(header);

    if !rr.missing_required.is_empty() {
        for (cidx, chunk) in rr.missing_required.chunks(4).enumerate() {
            let mut r = row()
                .key(format!("rich-mreq-{idx}-{cidx}"))
                .w_full()
                .gap(5.0)
                .center_y();
            for field in chunk {
                r = r.child(badge_pill(
                    format!("- {field}"),
                    rgba(p.coral_soft),
                    with_alpha(p.coral, 0.55),
                    rgba(p.coral),
                ));
            }
            r = r.child(spacer());
            inner = inner.child(r);
        }
    }

    if !rr.missing_recommended.is_empty() {
        for (cidx, chunk) in rr.missing_recommended.chunks(4).enumerate() {
            let mut r = row()
                .key(format!("rich-mrec-{idx}-{cidx}"))
                .w_full()
                .gap(5.0)
                .center_y();
            for field in chunk {
                r = r.child(badge_pill(
                    format!("rec: {field}"),
                    rgba(p.warn_soft),
                    with_alpha(p.warn, 0.42),
                    rgba(p.warn),
                ));
            }
            r = r.child(spacer());
            inner = inner.child(r);
        }
    }

    if !rr.invalid_fields.is_empty() {
        for (iidx, inv) in rr.invalid_fields.iter().enumerate() {
            inner = inner.child(
                text(format!("Invalid: {inv}"))
                    .key(format!("rich-inv-{idx}-{iidx}"))
                    .font(TY_MONO_SM)
                    .color(rgba(p.coral))
                    .w_full()
                    .wrap(),
            );
        }
    }

    if rr.eligible && rr.missing_recommended.is_empty() && rr.invalid_fields.is_empty() {
        inner = inner.child(
            text("All required and recommended fields present.")
                .font(TY_MONO_SM)
                .color(with_alpha(p.good, 0.88)),
        );
    }

    inner
}

/// Row 2 Right Card: Live Unfurled Social Share Preview + HTML <-> Schema 1:1 Parity Matrix.
fn social_and_parity_card(
    s: &State,
    sd: &StructuredDataAnalysis,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let soc = &sd.social;
    let domain = soc
        .og_url
        .as_deref()
        .map(short_host_label)
        .unwrap_or_else(|| short_host_label(&sd.url));
    let preview_title = soc
        .og_title
        .as_deref()
        .or(soc.twitter_title.as_deref())
        .unwrap_or("(Missing og:title)");
    let preview_desc = soc
        .og_description
        .as_deref()
        .or(soc.twitter_description.as_deref())
        .unwrap_or("No og:description or twitter:description tag found on this page.");

    let (img_text, img_badge_lbl, img_bg, img_bdr, img_fg) = match soc.og_image.as_deref() {
        Some(url) if soc.og_image_is_absolute => (
            url.to_owned(),
            "ABS OK",
            rgba(p.good_soft),
            with_alpha(p.good, 0.55),
            rgba(p.good),
        ),
        Some(url) => (
            url.to_owned(),
            "RELATIVE URL",
            rgba(p.coral_soft),
            with_alpha(p.coral, 0.65),
            rgba(p.coral),
        ),
        None => match soc.twitter_image.as_deref() {
            Some(url) if soc.twitter_image_is_absolute => (
                format!("twitter:image {url}"),
                "ABS OK",
                rgba(p.good_soft),
                with_alpha(p.good, 0.55),
                rgba(p.good),
            ),
            Some(url) => (
                format!("twitter:image {url}"),
                "RELATIVE URL",
                rgba(p.coral_soft),
                with_alpha(p.coral, 0.65),
                rgba(p.coral),
            ),
            None => (
                "No og:image set".to_owned(),
                "NO OG:IMAGE",
                rgba(p.warn_soft),
                with_alpha(p.warn, 0.55),
                rgba(p.warn),
            ),
        },
    };

    let tw_card_badge = match soc.twitter_card.as_deref() {
        Some(c) => badge_pill(c, rgba(p.sea_soft), with_alpha(p.sea, 0.50), rgba(p.sea)),
        None => badge_pill(
            "no twitter:card",
            rgba(p.warn_soft),
            with_alpha(p.warn, 0.50),
            rgba(p.warn),
        ),
    };

    let mut meta_bits: Vec<String> = Vec::new();
    if let Some(t) = soc.og_type.as_deref() {
        meta_bits.push(format!("og:type={t}"));
    }
    if let Some(u) = soc.og_url.as_deref() {
        meta_bits.push(format!("og:url={u}"));
    }
    if let Some(site) = soc.twitter_site.as_deref() {
        meta_bits.push(format!("twitter:site={site}"));
    }
    if let Some(sn) = soc.og_site_name.as_deref() {
        meta_bits.push(format!("site={sn}"));
    }

    let social_preview = col()
        .key("schema-social-preview")
        .w_full()
        .radius(9.0)
        .fill(rgba(p.panel))
        .border(1.2, with_alpha(p.line, if s.dark { 0.30 } else { 0.18 }))
        .child(
            row()
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .justify_between()
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text(img_text)
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.85))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(eyebrow_badge(img_badge_lbl, img_bg, img_bdr, img_fg)),
        )
        .child(
            col()
                .w_full()
                .padding(10.0)
                .gap(4.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(6.0)
                        .child(
                            text(domain.to_ascii_uppercase())
                                .font(TY_EYEBROW)
                                .color(with_alpha(p.muted, 0.82))
                                .truncate(),
                        )
                        .child(tw_card_badge),
                )
                .child(
                    text(preview_title.to_owned())
                        .font(TY_LABEL)
                        .color(if soc.og_title.is_some() || soc.twitter_title.is_some() {
                            rgba(p.ink)
                        } else {
                            rgba(p.warn)
                        })
                        .w_full()
                        .wrap(),
                )
                .child(
                    text(truncate_chars(preview_desc, 175))
                        .font(TY_BODY)
                        .color(rgba(p.ink2))
                        .w_full()
                        .wrap(),
                )
                .child(
                    text(if meta_bits.is_empty() {
                        "No og:type, og:url, or twitter:site tags present.".to_owned()
                    } else {
                        meta_bits.join(" · ")
                    })
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.76))
                    .w_full()
                    .truncate(),
                ),
        );

    let matched_p = sd.parity_checks.iter().filter(|c| c.matched).count();
    let total_p = sd.parity_checks.len();
    let mut parity_col = col()
        .key("schema-parity-matrix")
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    text("HTML <-> SCHEMA 1:1 PARITY")
                        .font(TY_EYEBROW)
                        .color(with_alpha(p.muted, 0.82)),
                )
                .child(
                    text(if total_p == 0 {
                        "No checks".to_owned()
                    } else {
                        format!("{matched_p}/{total_p} matched")
                    })
                    .font(TY_MONO_SM)
                    .color(if total_p > 0 && matched_p < total_p {
                        rgba(p.coral)
                    } else if total_p > 0 {
                        rgba(p.good)
                    } else {
                        with_alpha(p.muted, 0.76)
                    }),
                ),
        );

    if sd.parity_checks.is_empty() {
        parity_col = parity_col.child(
            text("No cross-checked HTML vs Schema fields on this page.")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.76)),
        );
    } else {
        for (idx, chk) in sd.parity_checks.iter().enumerate() {
            parity_col = parity_col.child(parity_check_row(idx, chk, s.dark, p, vp));
        }
    }

    card_col("schema-social-parity-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading("Social Share Preview & HTML Parity", p))
                .child(
                    text(format!("{}% card", soc.card_completeness_pct))
                        .font(TY_MONO_SM)
                        .color(if soc.card_completeness_pct >= 80 {
                            rgba(p.good)
                        } else {
                            rgba(p.warn)
                        }),
                ),
        )
        .child(social_preview)
        .child(el().w_full().h(1.0).fill(with_alpha(p.line_soft, 0.42)))
        .child(parity_col)
}

fn parity_check_row(
    idx: usize,
    chk: &SchemaParityCheck,
    dark: bool,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let (pill_lbl, bg, bdr, fg) = if chk.matched {
        (
            "MATCH",
            rgba(p.good_soft),
            with_alpha(p.good, 0.55),
            rgba(p.good),
        )
    } else {
        (
            "MISMATCH",
            rgba(p.coral_soft),
            with_alpha(p.coral, 0.65),
            rgba(p.coral),
        )
    };

    let schema_val = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(7.0)
        .py(4.0)
        .radius(5.0)
        .fill(rgba(p.panel))
        .child(
            text(format!("Schema: {}", truncate_chars(&chk.schema_value, 84)))
                .font(TY_MONO_SM)
                .color(rgba(p.ink2))
                .w_full()
                .truncate(),
        );
    let html_val = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(7.0)
        .py(4.0)
        .radius(5.0)
        .fill(rgba(p.panel))
        .child(
            text(format!("HTML: {}", truncate_chars(&chk.html_value, 84)))
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.85))
                .w_full()
                .truncate(),
        );

    let comparison = if vp.width >= 960.0 {
        row().w_full().gap(6.0).child(schema_val).child(html_val)
    } else {
        col().w_full().gap(4.0).child(schema_val).child(html_val)
    };

    col()
        .key(format!("schema-parity-{idx}"))
        .w_full()
        .padding(8.5)
        .gap(5.0)
        .radius(7.0)
        .fill(if chk.matched {
            rgba(p.sunk)
        } else {
            rgba(p.coral_soft)
        })
        .border(
            1.0,
            if chk.matched {
                with_alpha(p.line, if dark { 0.22 } else { 0.14 })
            } else {
                with_alpha(p.coral, 0.55)
            },
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(eyebrow_badge(pill_lbl, bg, bdr, fg))
                        .child(
                            text(chk.label.clone())
                                .font(TY_LABEL)
                                .color(rgba(p.ink))
                                .grow(1.0)
                                .shrink()
                                .truncate(),
                        ),
                )
                .child(
                    text(chk.detail.clone())
                        .font(TY_MONO_SM)
                        .color(if chk.matched {
                            with_alpha(p.muted, 0.80)
                        } else {
                            rgba(p.coral)
                        })
                        .max_w(220.0)
                        .truncate(),
                ),
        )
        .child(comparison)
}

/// Row 3: Validation & Parity Findings Card.
fn findings_card(
    s: &State,
    page_id: i64,
    sd: &StructuredDataAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let err_n = sd.error_count();
    let warn_n = sd.warning_count();
    let info_n = sd
        .findings
        .iter()
        .filter(|f| f.severity == SchemaSeverity::Info)
        .count();

    let sheet = Arc::new(sheet_page_schema_findings(Some(sd)));
    let spec = s.table_view_spec("page-schema-findings");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix(
        "exp-page-schema-findings",
        "exp-page-schema-findings-sec",
        pane,
    );

    let count_color = if err_n > 0 {
        rgba(p.coral)
    } else if warn_n > 0 {
        rgba(p.warn)
    } else {
        rgba(p.good)
    };

    let mut list = col().w_full().gap(6.0);
    if sd.findings.is_empty() {
        let mut clean_strip = row()
            .key("schema-findings-clean")
            .w_full()
            .px(11.0)
            .py(9.0)
            .gap(10.0)
            .center_y()
            .radius(8.0)
            .fill(rgba(p.good_soft))
            .border(1.0, with_alpha(p.good, 0.45));
        if let Some((_, plate)) = mascot::slot_plate_if_enabled(
            s.show_mascot,
            GeniusSlotId::EmptyState,
            GeniusState::Clear,
            s.dark,
            40.0,
        ) {
            clean_strip = clean_strip.child(plate.key("mascot-schema-clean"));
        } else {
            clean_strip = clean_strip.child(el().size(7.0, 7.0).radius(4.0).fill(rgba(p.good)));
        }
        clean_strip = clean_strip.child(
            text("Zero schema, rich result, or parity findings on this snapshot.")
                .font(TY_BODY)
                .color(rgba(p.good))
                .grow(1.0)
                .shrink()
                .wrap(),
        );
        list = list.child(clean_strip);
    } else {
        let mut display_indices = filtered.matching_row_indices.clone();
        if spec.sort.is_none() {
            display_indices.sort_by_key(|&orig_idx| {
                let rank = sd
                    .findings
                    .get(orig_idx)
                    .map(|f| match f.severity {
                        SchemaSeverity::Error => 0u8,
                        SchemaSeverity::Warning => 1u8,
                        SchemaSeverity::Info => 2u8,
                    })
                    .unwrap_or(3);
                (rank, orig_idx)
            });
        }

        if display_indices.is_empty() {
            list = list.child(
                el().w_full()
                    .padding(11.0)
                    .radius(8.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("No validation findings match the active column filters.")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            );
        } else {
            for orig_idx in display_indices {
                let Some(f) = sd.findings.get(orig_idx) else {
                    continue;
                };
                list = list.child(finding_row(orig_idx, f, s.dark, p));
            }
        }
    }

    let count_txt = text(format!("{err_n} err · {warn_n} warn · {info_n} info"))
        .font(TY_MONO_SM)
        .color(count_color);
    let controls_bar = table_ui::table_controls_bar(
        key_prefix,
        "page-schema-findings",
        "Schema & Parity Findings",
        sheet.clone(),
        ChartExportKind::PageSchemaFindings { page_id },
        Vec::new(),
        s,
        p,
    );

    let header = if vp.width < 700.0 {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("Validation & Parity Findings", p))
                    .child(count_txt),
            )
            .child(row().w_full().center_y().child(spacer()).child(controls_bar))
    } else {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(calm_heading("Validation & Parity Findings", p))
            .child(row().gap(8.0).center_y().child(count_txt).child(controls_bar))
    };

    let mut card = card_col("schema-findings-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-schema-findings",
        "Schema & Parity Findings",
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

fn finding_row(idx: usize, f: &SchemaFinding, dark: bool, p: InkwakePalette) -> El {
    let (sev_lbl, bg, bdr, fg) = match f.severity {
        SchemaSeverity::Error => (
            "ERROR",
            rgba(p.coral_soft),
            with_alpha(p.coral, if dark { 0.62 } else { 0.48 }),
            rgba(p.coral),
        ),
        SchemaSeverity::Warning => (
            "WARN",
            rgba(p.warn_soft),
            with_alpha(p.warn, if dark { 0.55 } else { 0.42 }),
            rgba(p.warn),
        ),
        SchemaSeverity::Info => (
            "INFO",
            rgba(p.sea_soft),
            with_alpha(p.sea, if dark { 0.50 } else { 0.38 }),
            rgba(p.sea),
        ),
    };

    let mut chips = row()
        .gap(5.0)
        .center_y()
        .child(eyebrow_badge(sev_lbl, rgba(p.panel), bdr, fg))
        .child(eyebrow_badge(
            f.category.to_ascii_uppercase(),
            rgba(p.panel),
            with_alpha(p.line_soft, 0.45),
            with_alpha(p.muted, 0.85),
        ));

    if let Some(et) = f.entity_type.as_deref() {
        chips = chips.child(badge_pill(
            et,
            rgba(p.panel),
            with_alpha(p.sea, 0.40),
            rgba(p.sea),
        ));
    }

    let mut text_col = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(chips)
                .child(
                    text(f.message.clone())
                        .font(TY_LABEL)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .wrap(),
                ),
        );

    if !f.remediation.trim().is_empty() {
        text_col = text_col.child(
            text(format!("Fix: {}", f.remediation.trim()))
                .font(TY_MONO_SM)
                .color(rgba(p.ink2))
                .w_full()
                .wrap(),
        );
    }

    row()
        .key(format!("schema-finding-{idx}"))
        .w_full()
        .px(10.0)
        .py(8.5)
        .gap(9.0)
        .center_y()
        .radius(8.0)
        .fill(bg)
        .border(1.0, bdr)
        .child(el().w(3.5).h(26.0).radius(2.0).fill(fg))
        .child(text_col)
}

fn entity_has_issues(ent: &SchemaEntity) -> bool {
    matches!(
        ent.status,
        SchemaEntityStatus::Invalid | SchemaEntityStatus::Warnings
    ) || ent
        .properties
        .iter()
        .any(|pr| pr.status != SchemaPropStatus::Ok)
}

fn entity_matches_filter(ent: &SchemaEntity, filter: SchemaEntityFilter) -> bool {
    match filter {
        SchemaEntityFilter::All => true,
        SchemaEntityFilter::IssuesOnly => entity_has_issues(ent),
        SchemaEntityFilter::JsonLd => ent.syntax == SchemaSyntax::JsonLd,
        SchemaEntityFilter::Microdata => ent.syntax == SchemaSyntax::Microdata,
        SchemaEntityFilter::Rdfa => ent.syntax == SchemaSyntax::Rdfa,
    }
}

/// Row 4: Interactive Collapsible Entity Graph & Property Inspector.
fn entity_graph_card(
    s: &State,
    page_id: i64,
    sd: &StructuredDataAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let total_n = sd.entities.len();
    let issues_n = sd.entities.iter().filter(|e| entity_has_issues(e)).count();
    let jsonld_n = sd
        .entities
        .iter()
        .filter(|e| e.syntax == SchemaSyntax::JsonLd)
        .count();
    let micro_n = sd
        .entities
        .iter()
        .filter(|e| e.syntax == SchemaSyntax::Microdata)
        .count();
    let rdfa_n = sd
        .entities
        .iter()
        .filter(|e| e.syntax == SchemaSyntax::Rdfa)
        .count();

    let sheet = Arc::new(sheet_page_schema_entities(Some(sd)));
    let base_spec = s.table_view_spec("page-schema-entities");
    let table_filtered = apply_table_view(&sheet, base_spec);
    let key_prefix = pane_key_prefix("exp-page-schema", "exp-page-schema-sec", pane);

    let visible: Vec<(usize, &SchemaEntity)> = table_filtered
        .matching_row_indices
        .iter()
        .filter_map(|&orig_idx| {
            let ent = sd.entities.get(orig_idx)?;
            entity_matches_filter(ent, s.schema_filter).then_some((orig_idx, ent))
        })
        .collect();

    let mut merged_spec = base_spec.clone();
    match s.schema_filter {
        SchemaEntityFilter::All => {}
        SchemaEntityFilter::JsonLd => {
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 0,
                column_name: "Syntax".to_owned(),
                op: ColumnFilterOp::OneOf(vec!["JSON-LD".to_owned()]),
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Schema Filter".to_owned(),
                "JSON-LD".to_owned(),
            )]);
        }
        SchemaEntityFilter::Microdata => {
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 0,
                column_name: "Syntax".to_owned(),
                op: ColumnFilterOp::OneOf(vec!["Microdata".to_owned()]),
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Schema Filter".to_owned(),
                "Microdata".to_owned(),
            )]);
        }
        SchemaEntityFilter::Rdfa => {
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 0,
                column_name: "Syntax".to_owned(),
                op: ColumnFilterOp::OneOf(vec!["RDFa".to_owned()]),
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Schema Filter".to_owned(),
                "RDFa".to_owned(),
            )]);
        }
        SchemaEntityFilter::IssuesOnly => {
            merged_spec.column_filters.push(ColumnFilter {
                column_index: 4,
                column_name: "Status".to_owned(),
                op: ColumnFilterOp::OneOf(vec!["Invalid".to_owned(), "Warnings".to_owned()]),
            });
            merged_spec = merged_spec.with_context_filters(vec![(
                "Schema Filter".to_owned(),
                "Issues Only".to_owned(),
            )]);
        }
    }

    let all_expanded = !visible.is_empty()
        && visible
            .iter()
            .all(|&(idx, e)| is_entity_expanded(s, idx, e));
    let default_expanded_ids: Vec<String> = sd
        .entities
        .iter()
        .enumerate()
        .filter(|(idx, e)| {
            *idx < 3
                || matches!(
                    e.status,
                    SchemaEntityStatus::Invalid | SchemaEntityStatus::Warnings
                )
        })
        .map(|(_, e)| e.id.clone())
        .collect();

    let filter_pill = |key: &'static str, label: String, target: SchemaEntityFilter| {
        let active = s.schema_filter == target;
        el().key(key)
            .role("button")
            .label(label.clone())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(25.0)
            .px(8.5)
            .center()
            .radius(6.0)
            .fill(if active {
                rgba(p.sea_soft)
            } else {
                rgba(p.sunk)
            })
            .border(
                1.0,
                if active {
                    rgba(p.sea)
                } else {
                    with_alpha(p.line_soft, 0.45)
                },
            )
            .hover_fill(rgba(p.sea_soft))
            .on_press(move |s: &mut State| {
                s.schema_filter = target;
            })
            .child(
                text(label).font(TY_MONO_SM).color(if active {
                    rgba(p.sea)
                } else {
                    rgba(p.ink2)
                }),
            )
    };

    let expand_btn = el()
        .key("schema-expand-all-btn")
        .role("button")
        .label(if all_expanded {
            "Collapse all schema entities"
        } else {
            "Expand all schema entities"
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
            s.toggle_schema_expand_all(all_expanded, &default_expanded_ids);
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

    let controls = if vp.width >= 640.0 {
        row()
            .gap(5.0)
            .center_y()
            .child(filter_pill(
                "schema-filter-all",
                format!("All ({total_n})"),
                SchemaEntityFilter::All,
            ))
            .child(filter_pill(
                "schema-filter-issues",
                format!("Issues Only ({issues_n})"),
                SchemaEntityFilter::IssuesOnly,
            ))
            .child(filter_pill(
                "schema-filter-jsonld",
                format!("JSON-LD ({jsonld_n})"),
                SchemaEntityFilter::JsonLd,
            ))
            .child(filter_pill(
                "schema-filter-microdata",
                format!("Microdata ({micro_n})"),
                SchemaEntityFilter::Microdata,
            ))
            .child(filter_pill(
                "schema-filter-rdfa",
                format!("RDFa ({rdfa_n})"),
                SchemaEntityFilter::Rdfa,
            ))
            .child(expand_btn)
    } else {
        col()
            .w_full()
            .gap(5.0)
            .child(
                row()
                    .w_full()
                    .gap(5.0)
                    .center_y()
                    .child(filter_pill(
                        "schema-filter-all",
                        format!("All ({total_n})"),
                        SchemaEntityFilter::All,
                    ))
                    .child(filter_pill(
                        "schema-filter-issues",
                        format!("Issues Only ({issues_n})"),
                        SchemaEntityFilter::IssuesOnly,
                    ))
                    .child(spacer())
                    .child(expand_btn),
            )
            .child(
                row()
                    .w_full()
                    .gap(5.0)
                    .center_y()
                    .child(filter_pill(
                        "schema-filter-jsonld",
                        format!("JSON-LD ({jsonld_n})"),
                        SchemaEntityFilter::JsonLd,
                    ))
                    .child(filter_pill(
                        "schema-filter-microdata",
                        format!("Microdata ({micro_n})"),
                        SchemaEntityFilter::Microdata,
                    ))
                    .child(filter_pill(
                        "schema-filter-rdfa",
                        format!("RDFa ({rdfa_n})"),
                        SchemaEntityFilter::Rdfa,
                    ))
                    .child(spacer()),
            )
    };

    let table_controls = row()
        .key(format!("{key_prefix}-table-controls"))
        .gap(5.0)
        .center_y()
        .child(table_ui::table_filter_trigger_btn(
            key_prefix,
            "page-schema-entities",
            "Page Schema Entities".to_owned(),
            sheet.clone(),
            base_spec,
            p,
        ))
        .child(export_ui::chart_export_bar_filtered(
            key_prefix,
            ChartExportKind::PageSchemaEntities { page_id },
            merged_spec,
            p,
        ));

    let header = if vp.width >= 1340.0 {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(calm_heading(
                format!("Entity Graph & Property Inspector ({total_n})"),
                p,
            ))
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(controls)
                    .child(table_controls),
            )
    } else {
        col()
            .w_full()
            .gap(7.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading(
                        format!("Entity Graph & Property Inspector ({total_n})"),
                        p,
                    ))
                    .child(table_controls),
            )
            .child(controls)
    };

    let visible_len = visible.len();
    let mut list = col().w_full().gap(6.0);
    if visible.is_empty() {
        let msg = if total_n == 0 {
            "No structured data entities extracted from this HTML snapshot."
        } else {
            "No entities match the selected filter."
        };
        list = list.child(
            el().key("schema-entities-empty")
                .w_full()
                .padding(12.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text(msg)
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.80)),
                ),
        );
    } else {
        for (orig_idx, ent) in visible {
            list = list.child(entity_card(s, orig_idx, ent, p, vp));
        }
    }

    let mut card = card_col("schema-entities-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-schema-entities",
        "Page Schema Entities",
        sheet,
        total_n,
        visible_len,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(list)
}

fn entity_card(
    s: &State,
    orig_idx: usize,
    ent: &SchemaEntity,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let expanded = is_entity_expanded(s, orig_idx, ent);
    let indent = (f32::from(ent.depth) * 14.0).min(70.0);
    let ent_id = ent.id.clone();

    let (st_lbl, st_bg, st_bdr, st_fg) = match ent.status {
        SchemaEntityStatus::Eligible => (
            "Eligible",
            rgba(p.good_soft),
            with_alpha(p.good, 0.55),
            rgba(p.good),
        ),
        SchemaEntityStatus::Warnings => (
            "Warnings",
            rgba(p.warn_soft),
            with_alpha(p.warn, 0.55),
            rgba(p.warn),
        ),
        SchemaEntityStatus::Invalid => (
            "Invalid",
            rgba(p.coral_soft),
            with_alpha(p.coral, 0.62),
            rgba(p.coral),
        ),
        SchemaEntityStatus::Informational => (
            "Info",
            rgba(p.panel),
            with_alpha(p.line_soft, 0.45),
            with_alpha(p.muted, 0.80),
        ),
    };

    let extra_types: Vec<&str> = ent
        .types
        .iter()
        .skip(1)
        .map(String::as_str)
        .filter(|t| *t != ent.primary_type)
        .collect();
    let type_label = if extra_types.is_empty() {
        ent.primary_type.clone()
    } else {
        format!("{} (+{})", ent.primary_type, extra_types.join(", "))
    };

    let mut left = row()
        .gap(6.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(
            text(if expanded { "v" } else { ">" })
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w(12.0),
        )
        .child(
            text(type_label)
                .font(TY_LABEL)
                .color(rgba(p.ink))
                .truncate(),
        )
        .child(eyebrow_badge(
            ent.syntax.label(),
            rgba(p.panel),
            with_alpha(p.sea, 0.42),
            rgba(p.sea),
        ));

    if let Some(pp) = ent.parent_property.as_deref() {
        let lbl = if pp.starts_with("via ") {
            pp.to_owned()
        } else {
            format!("via {pp}")
        };
        left = left.child(badge_pill(
            lbl,
            rgba(p.panel),
            with_alpha(p.line_soft, 0.42),
            with_alpha(p.muted, 0.85),
        ));
    }

    if let Some(nid) = ent.node_id.as_deref()
        && vp.width >= 820.0
    {
        left = left.child(
            text(format!("@id {}", truncate_chars(nid, 38)))
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.72))
                .truncate(),
        );
    }

    let mut right = row().gap(7.0).center_y();
    if ent.required_total > 0 || ent.recommended_total > 0 {
        right = right.child(
            text(format!(
                "{}/{} req · {}/{} rec",
                ent.required_present,
                ent.required_total,
                ent.recommended_present,
                ent.recommended_total
            ))
            .font(TY_MONO_SM)
            .color(with_alpha(p.muted, 0.82)),
        );
    } else {
        right = right.child(
            text(format!("{} props", ent.properties.len()))
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.74)),
        );
    }
    right = right.child(badge_pill(st_lbl, st_bg, st_bdr, st_fg));

    let header_btn = row()
        .key(format!("schema-entity-{}", ent.id))
        .role("button")
        .label(format!("Toggle entity {}", ent.primary_type))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(8.0)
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
            if ent.status == SchemaEntityStatus::Invalid {
                with_alpha(p.coral, 0.58)
            } else if expanded {
                with_alpha(p.sea, if s.dark { 0.62 } else { 0.50 })
            } else {
                with_alpha(p.line, if s.dark { 0.22 } else { 0.14 })
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            s.toggle_schema_entity(&ent_id);
        })
        .child(left)
        .child(right);

    let mut card_stack = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(4.0)
        .child(header_btn);

    if expanded {
        let mut props_col = col()
            .key(format!("schema-entity-body-{}", ent.id))
            .w_full()
            .px(10.0)
            .py(8.0)
            .gap(4.0)
            .radius(8.0)
            .fill(rgba(p.sunk))
            .border(
                1.0,
                with_alpha(p.line_soft, if s.dark { 0.30 } else { 0.38 }),
            );

        if ent.properties.is_empty() {
            props_col = props_col.child(
                text("No properties extracted on this entity.")
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.76)),
            );
        } else {
            let divider = with_alpha(p.line_soft, 0.35);
            for (pidx, prop) in ent.properties.iter().enumerate() {
                if pidx > 0 {
                    props_col = props_col.child(el().w_full().h(1.0).fill(divider));
                }
                props_col = props_col.child(property_row(&ent.id, pidx, prop, p, vp));
            }
        }
        card_stack = card_stack.child(props_col);
    }

    if ent.depth > 0 {
        row()
            .key(format!("schema-entity-wrap-{}", ent.id))
            .w_full()
            .pl(indent)
            .gap(8.0)
            .child(
                el().w(2.5)
                    .min_h(32.0)
                    .radius(2.0)
                    .fill(with_alpha(p.sea, if s.dark { 0.45 } else { 0.32 })),
            )
            .child(card_stack)
    } else {
        col()
            .key(format!("schema-entity-wrap-{}", ent.id))
            .w_full()
            .child(card_stack)
    }
}

fn property_row(
    entity_id: &str,
    pidx: usize,
    prop: &SchemaProperty,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let (kind_lbl, k_bg, k_fg) = match prop.value_kind {
        SchemaValueKind::Url => ("URL", rgba(p.sea_soft), rgba(p.sea)),
        SchemaValueKind::Date => ("DATE", rgba(p.gold_soft), rgba(p.warn)),
        SchemaValueKind::Number => ("NUM", rgba(p.good_soft), rgba(p.good)),
        SchemaValueKind::Bool => ("BOOL", rgba(p.panel), rgba(p.ink2)),
        SchemaValueKind::EntityRef => ("REF", rgba(p.sea_soft), rgba(p.sea)),
        SchemaValueKind::List => ("LIST", rgba(p.panel), rgba(p.ink2)),
        SchemaValueKind::Text => ("TEXT", rgba(p.panel), with_alpha(p.muted, 0.80)),
    };

    let mut r = row()
        .key(format!("schema-prop-{entity_id}-{pidx}"))
        .w_full()
        .py(3.5)
        .gap(8.0)
        .center_y()
        .child(
            text(prop.name.clone())
                .font(TY_MONO)
                .color(rgba(p.ink))
                .w(if vp.is_compact() { 112.0 } else { 156.0 })
                .truncate(),
        )
        .child(
            el().w(44.0)
                .py(1.5)
                .center()
                .radius(4.0)
                .fill(k_bg)
                .border(1.0, with_alpha(p.line_soft, 0.35))
                .child(text(kind_lbl).font(TY_EYEBROW).color(k_fg)),
        )
        .child(
            text(truncate_chars(&prop.value_preview, 180))
                .font(TY_MONO_SM)
                .color(match prop.status {
                    SchemaPropStatus::Error => rgba(p.coral),
                    SchemaPropStatus::Warning => rgba(p.warn),
                    SchemaPropStatus::Ok => rgba(p.ink2),
                })
                .grow(1.0)
                .shrink()
                .wrap(),
        );

    match prop.status {
        SchemaPropStatus::Error => {
            r = r.child(eyebrow_badge(
                "ERR",
                rgba(p.coral_soft),
                with_alpha(p.coral, 0.60),
                rgba(p.coral),
            ));
        }
        SchemaPropStatus::Warning => {
            r = r.child(eyebrow_badge(
                "WARN",
                rgba(p.warn_soft),
                with_alpha(p.warn, 0.55),
                rgba(p.warn),
            ));
        }
        SchemaPropStatus::Ok => {}
    }
    r
}

/// Row 5 Left Card: Raw JSON-LD Script Blocks.
fn json_ld_blocks_card(s: &State, sd: &StructuredDataAnalysis, p: InkwakePalette) -> El {
    let mut list = col().w_full().gap(6.0);
    if sd.json_ld_blocks.is_empty() {
        list = list.child(
            el().w_full()
                .padding(11.0)
                .radius(8.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No <script type=\"application/ld+json\"> blocks found.")
                        .font(TY_MONO_SM)
                        .color(with_alpha(p.muted, 0.78)),
                ),
        );
    } else {
        for block in &sd.json_ld_blocks {
            let expanded = is_block_expanded(s, block);
            let bidx = block.index;
            let size_str = format_byte_size(block.raw_bytes);
            let ctx_short = block
                .context
                .as_deref()
                .map(short_context_label)
                .unwrap_or_else(|| "no @context".to_owned());

            let summary = if block.parse_error.is_some() {
                format!("Block #{} · {size_str}", block.index + 1)
            } else {
                format!(
                    "Block #{} · {size_str} · @context {ctx_short} · {} entit{}",
                    block.index + 1,
                    block.entity_count,
                    if block.entity_count == 1 { "y" } else { "ies" }
                )
            };

            let mut head = row()
                .key(format!("schema-jsonld-block-{bidx}"))
                .role("button")
                .label(format!("Toggle JSON-LD block #{}", block.index + 1))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(10.0)
                .py(7.5)
                .gap(8.0)
                .center_y()
                .justify_between()
                .radius(7.0)
                .fill(if block.parse_error.is_some() {
                    rgba(p.coral_soft)
                } else if expanded {
                    rgba(p.sea_soft)
                } else {
                    rgba(p.sunk)
                })
                .border(
                    1.0,
                    if block.parse_error.is_some() {
                        with_alpha(p.coral, 0.62)
                    } else {
                        with_alpha(p.line, if s.dark { 0.24 } else { 0.14 })
                    },
                )
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| {
                    s.toggle_schema_block(bidx);
                })
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(
                            text(if expanded { "v" } else { ">" })
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted))
                                .w(12.0),
                        )
                        .child(
                            text(summary)
                                .font(TY_MONO_SM)
                                .color(rgba(p.ink))
                                .grow(1.0)
                                .shrink()
                                .truncate(),
                        ),
                );

            if let Some(err) = &block.parse_error {
                head = head.child(eyebrow_badge(
                    format!("PARSE ERROR: {}", truncate_chars(err, 36)),
                    rgba(p.panel),
                    with_alpha(p.coral, 0.65),
                    rgba(p.coral),
                ));
            } else if !block.root_types.is_empty() {
                head = head.child(badge_pill(
                    block.root_types.join(", "),
                    rgba(p.panel),
                    with_alpha(p.line_soft, 0.45),
                    rgba(p.sea),
                ));
            }

            let mut item = col()
                .key(format!("schema-jsonld-wrap-{bidx}"))
                .w_full()
                .gap(4.0)
                .child(head);

            if expanded {
                let mut code_box = col()
                    .key(format!("schema-jsonld-block-body-{bidx}"))
                    .w_full()
                    .padding(10.0)
                    .gap(5.0)
                    .radius(7.0)
                    .fill(rgba(p.sunk))
                    .border(
                        1.0,
                        with_alpha(p.line_soft, if s.dark { 0.30 } else { 0.38 }),
                    );
                if let Some(err) = &block.parse_error {
                    code_box = code_box.child(
                        text(format!("Parse error: {err}"))
                            .font(TY_MONO_SM)
                            .color(rgba(p.coral))
                            .w_full()
                            .wrap(),
                    );
                }
                code_box = code_box.child(
                    text(block.raw_preview.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink2))
                        .w_full()
                        .wrap(),
                );
                item = item.child(code_box);
            }

            list = list.child(item);
        }
    }

    card_col("schema-jsonld-blocks-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(9.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading("Raw JSON-LD Blocks", p))
                .child(
                    text(format!(
                        "{} script{}",
                        sd.json_ld_blocks.len(),
                        if sd.json_ld_blocks.len() == 1 { "" } else { "s" }
                    ))
                    .font(TY_MONO_SM)
                    .color(if sd.syntax_error_count > 0 {
                        rgba(p.coral)
                    } else {
                        with_alpha(p.muted, 0.78)
                    }),
                ),
        )
        .child(list)
}

/// Row 5 Right Card: Discovery & International Metadata.
fn discovery_card(
    s: &State,
    page_id: i64,
    sd: &StructuredDataAnalysis,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let disc = &sd.discovery;
    let missing_x_default = !disc.hreflang_links.is_empty() && !disc.has_x_default;
    let divider = with_alpha(p.line_soft, 0.38);

    let sheet = Arc::new(sheet_page_discovery(Some(sd)));
    let spec = s.table_view_spec("page-discovery");
    let filtered = apply_table_view(&sheet, spec);
    let key_prefix = pane_key_prefix("exp-page-discovery", "exp-page-discovery-sec", pane);

    let hl_len = disc.hreflang_links.len();
    let mut matched_hreflangs: Vec<usize> = Vec::new();
    let mut matched_feeds: Vec<usize> = Vec::new();
    for &row_idx in &filtered.matching_row_indices {
        if row_idx < hl_len {
            matched_hreflangs.push(row_idx);
        } else {
            let fidx = row_idx - hl_len;
            if fidx < disc.feeds.len() {
                matched_feeds.push(fidx);
            }
        }
    }

    let kv_line = |label: &'static str, value: String, dim: bool| {
        row()
            .w_full()
            .py(3.5)
            .gap(10.0)
            .center_y()
            .child(
                text(label)
                    .font(TY_EYEBROW)
                    .color(with_alpha(p.muted, 0.80))
                    .w(84.0),
            )
            .child(
                text(value)
                    .font(TY_MONO_SM)
                    .color(if dim {
                        with_alpha(p.muted, 0.75)
                    } else {
                        rgba(p.ink)
                    })
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            )
    };

    let robots_row = {
        let mut chips = row().gap(5.0).center_y().grow(1.0).shrink().min_w(0.0);
        if disc.robots_directives.is_empty() {
            chips = chips.child(
                text("default (index, follow)")
                    .font(TY_MONO_SM)
                    .color(with_alpha(p.muted, 0.76)),
            );
        } else {
            for (ridx, dir) in disc.robots_directives.iter().take(6).enumerate() {
                let lower = dir.to_ascii_lowercase();
                let blocking = lower.contains("noindex")
                    || lower.contains("nofollow")
                    || lower == "none";
                chips = chips.child(
                    badge_pill(
                        dir.clone(),
                        if blocking {
                            rgba(p.coral_soft)
                        } else {
                            rgba(p.sunk)
                        },
                        if blocking {
                            with_alpha(p.coral, 0.55)
                        } else {
                            with_alpha(p.line_soft, 0.42)
                        },
                        if blocking {
                            rgba(p.coral)
                        } else {
                            rgba(p.ink2)
                        },
                    )
                    .key(format!("disc-robot-{ridx}")),
                );
            }
            chips = chips.child(spacer());
        }
        row()
            .w_full()
            .py(3.5)
            .gap(10.0)
            .center_y()
            .child(
                text("ROBOTS")
                    .font(TY_EYEBROW)
                    .color(with_alpha(p.muted, 0.80))
                    .w(84.0),
            )
            .child(chips)
    };

    let mut feeds_col = col().w_full().gap(4.0);
    if disc.feeds.is_empty() {
        feeds_col = feeds_col.child(kv_line("FEEDS", "None detected".to_owned(), true));
    } else if matched_feeds.is_empty() {
        feeds_col = feeds_col.child(kv_line(
            "FEEDS",
            "0 feeds match active filter".to_owned(),
            true,
        ));
    } else {
        let feed_limit = if spec.has_user_controls() { 12 } else { 4 };
        for (display_idx, &fidx) in matched_feeds.iter().take(feed_limit).enumerate() {
            let Some(feed) = disc.feeds.get(fidx) else {
                continue;
            };
            let title_part = feed
                .title
                .as_deref()
                .filter(|t| !t.trim().is_empty())
                .map(|t| format!("{t} · "))
                .unwrap_or_default();
            feeds_col = feeds_col.child(
                row()
                    .key(format!("disc-feed-{fidx}"))
                    .w_full()
                    .py(3.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(if display_idx == 0 { "FEEDS" } else { "" })
                            .font(TY_EYEBROW)
                            .color(with_alpha(p.muted, 0.80))
                            .w(84.0),
                    )
                    .child(eyebrow_badge(
                        feed.kind.clone(),
                        rgba(p.sea_soft),
                        with_alpha(p.sea, 0.45),
                        rgba(p.sea),
                    ))
                    .child(
                        text(format!("{title_part}{}", feed.href))
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink2))
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    ),
            );
        }
    }

    let mut hreflang_sec = col()
        .key("schema-hreflang-table")
        .w_full()
        .pt(4.0)
        .gap(5.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text(format!("HREFLANG ALTERNATES ({})", disc.hreflang_links.len()))
                        .font(TY_EYEBROW)
                        .color(with_alpha(p.muted, 0.80)),
                )
                .child(
                    text(if disc.hreflang_links.is_empty() {
                        "None".to_owned()
                    } else if disc.has_x_default {
                        "x-default OK".to_owned()
                    } else {
                        "No x-default".to_owned()
                    })
                    .font(TY_MONO_SM)
                    .color(if missing_x_default {
                        rgba(p.warn)
                    } else if disc.has_x_default {
                        rgba(p.good)
                    } else {
                        with_alpha(p.muted, 0.74)
                    }),
                ),
        );

    if disc.hreflang_links.is_empty() {
        hreflang_sec = hreflang_sec.child(
            text("No <link rel=\"alternate\" hreflang=\"...\"> links declared.")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.74)),
        );
    } else if matched_hreflangs.is_empty() {
        hreflang_sec = hreflang_sec.child(
            text("No hreflang alternates match the active column filters.")
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.74)),
        );
    } else {
        let hl_limit = if spec.has_user_controls() { 24 } else { 12 };
        for &hidx in matched_hreflangs.iter().take(hl_limit) {
            let Some(hl) = disc.hreflang_links.get(hidx) else {
                continue;
            };
            let is_xdef = hl.lang.eq_ignore_ascii_case("x-default");
            let mut row_el = row()
                .key(format!("disc-hreflang-{hidx}"))
                .w_full()
                .px(8.0)
                .py(5.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line_soft, 0.35))
                .child(badge_pill(
                    hl.lang.clone(),
                    rgba(p.panel),
                    with_alpha(p.line_soft, 0.45),
                    rgba(p.ink),
                ))
                .child(eyebrow_badge(
                    if hl.is_valid_bcp47 { "BCP47 OK" } else { "INVALID" },
                    if hl.is_valid_bcp47 {
                        rgba(p.good_soft)
                    } else {
                        rgba(p.coral_soft)
                    },
                    if hl.is_valid_bcp47 {
                        with_alpha(p.good, 0.45)
                    } else {
                        with_alpha(p.coral, 0.60)
                    },
                    if hl.is_valid_bcp47 {
                        rgba(p.good)
                    } else {
                        rgba(p.coral)
                    },
                ));

            if hl.is_self {
                row_el = row_el.child(eyebrow_badge(
                    "SELF",
                    rgba(p.sea_soft),
                    with_alpha(p.sea, 0.45),
                    rgba(p.sea),
                ));
            }
            if is_xdef {
                row_el = row_el.child(eyebrow_badge(
                    "X-DEFAULT",
                    rgba(p.good_soft),
                    with_alpha(p.good, 0.45),
                    rgba(p.good),
                ));
            }

            row_el = row_el.child(
                text(hl.href.clone())
                    .font(TY_MONO_SM)
                    .color(rgba(p.ink2))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            );
            hreflang_sec = hreflang_sec.child(row_el);
        }
        if matched_hreflangs.len() > hl_limit {
            hreflang_sec = hreflang_sec.child(
                text(format!(
                    "+{} more hreflang links",
                    matched_hreflangs.len() - hl_limit
                ))
                .font(TY_MONO_SM)
                .color(with_alpha(p.muted, 0.72)),
            );
        }
    }

    let header_pill = if missing_x_default {
        badge_pill(
            "Missing x-default",
            rgba(p.warn_soft),
            with_alpha(p.warn, 0.58),
            rgba(p.warn),
        )
    } else {
        text(if vp.is_compact() {
            "Meta".to_owned()
        } else {
            "BCP-47 & Feeds".to_owned()
        })
        .font(TY_MONO_SM)
        .color(with_alpha(p.muted, 0.78))
    };

    let controls_bar = table_ui::table_controls_bar(
        key_prefix,
        "page-discovery",
        "Discovery & International Links",
        sheet.clone(),
        ChartExportKind::PageDiscovery { page_id },
        Vec::new(),
        s,
        p,
    );

    let card_w = if vp.is_compact() {
        vp.width
    } else {
        vp.width * 0.47
    };
    let header = if card_w < 540.0 {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("Discovery & International", p))
                    .child(header_pill),
            )
            .child(row().w_full().center_y().child(spacer()).child(controls_bar))
    } else {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(calm_heading("Discovery & International", p))
            .child(row().gap(8.0).center_y().child(header_pill).child(controls_bar))
    };

    let mut card = card_col("schema-discovery-card", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(7.0)
        .child(header);

    if let Some(strip) = table_ui::active_filters_strip(
        key_prefix,
        "page-discovery",
        "Discovery & International Links",
        sheet,
        filtered.total_rows,
        filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(kv_line(
        "HTML[LANG]",
        disc.lang_attr
            .clone()
            .unwrap_or_else(|| "(not set)".to_owned()),
        disc.lang_attr.is_none(),
    ))
    .child(el().w_full().h(1.0).fill(divider))
    .child(kv_line(
        "VIEWPORT",
        disc.viewport_meta
            .clone()
            .unwrap_or_else(|| "(not set)".to_owned()),
        disc.viewport_meta.is_none(),
    ))
    .child(el().w_full().h(1.0).fill(divider))
    .child(robots_row)
    .child(el().w_full().h(1.0).fill(divider))
    .child(feeds_col)
    .child(el().w_full().h(1.0).fill(divider))
    .child(hreflang_sec)
}

fn format_byte_size(bytes: usize) -> String {
    if bytes >= 1024 {
        format!("{:.1} KB", bytes as f32 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn short_context_label(ctx: &str) -> String {
    ctx.trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned()
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let count = raw.chars().count();
    if count <= max_chars {
        raw.to_owned()
    } else {
        let mut out: String = raw.chars().take(max_chars.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}
