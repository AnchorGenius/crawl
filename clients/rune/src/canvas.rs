use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crawl_app_api::{
    CellValue, ChartExportKind, CloudConnectionState, CrawlHub, CrawlPreset, DEPTH_LABELS,
    ExportSheet, InkwakePalette, IssueSeverity, OpenHint, PageSection, PaneSlot, ReportTarget,
    SamplePageSummary, TemplateColumn, TemplateContentBlueprint, TemplateSchemaBlueprint,
    WorkspaceRoute, apply_table_view, format_relative_unix_ms, format_unix_ms_short,
    sheet_click_depth, sheet_latency_histogram, sheet_link_corridors,
    sheet_template_content_blueprint, sheet_template_content_outliers,
    sheet_template_schema_blueprint, sheet_template_schema_outliers, sheet_templates,
    short_host_label, short_url_path,
};
use rune::shape::{LineCap, Shape, StrokeStyle};
use rune::tok::{radius, type_};
use rune::{Cursor, El, canvas_with, col, el, row, spacer, text, text_input};

use crate::export_ui;
use crate::mascot::{self, GeniusSlotId, GeniusState};
use crate::panels;
use crate::table_ui;
use crate::theme::{
    LayoutTier, TY_CARD_TITLE, TY_DISPLAY, TY_EYEBROW, TY_LABEL, TY_MONO, TY_MONO_SM, TY_URL_INPUT,
    ViewportLayout, action_button, brand_emblem_tile, calm_heading, card_col, hard_shadow,
    drill_chip, hero_card_col, hub_strip, icon_action_button, icon_arrow_left, icon_arrow_right, icon_arrow_up,
    icon_check, icon_only_button, icon_split, list_rule, ink_shadow_color, small_tag, strip_cell, pane_scroll_key, pill, rgba, screentone_shape, section_heading, status_badge,
    template_palette_rgba8, vscroll_keyed, with_alpha,
};
use crate::{OpticalLens, OutlierTab, State};

fn hub_drill_chip(key: &'static str, label: &str, a11y: &str, p: InkwakePalette) -> El {
    drill_chip(key, label, a11y, p.sea, p.sea_soft)
}

fn rounded_rect_svg(x: f32, y: f32, w: f32, h: f32, r: f32) -> String {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let x1 = x + w;
    let y1 = y + h;
    format!(
        "M {:.1} {:.1} L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1} L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1} L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1} L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1} Z",
        x + r, y,
        x1 - r, y,
        x1, y, x1, y + r,
        x1, y1 - r,
        x1, y1, x1 - r, y1,
        x + r, y1,
        x, y1, x, y1 - r,
        x, y + r,
        x, y, x + r, y
    )
}

/// Height of the site skyline inside a Recent Crawls card.
const SKYLINE_H: f32 = 24.0;

/// Cold-start archival drafting sheet with conservative crawl defaults and miniature Site Silhouettes.
pub fn cold_start_view(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    // Chart paper stays a whisper: captions sit directly on it, so lines must never cut through text.
    let grid_minor = with_alpha(p.line, if s.dark { 0.055 } else { 0.035 });
    let grid_major = with_alpha(p.line, if s.dark { 0.12 } else { 0.075 });
    let sea_accent = with_alpha(p.sea, if s.dark { 0.20 } else { 0.16 });

    let bg_grid = canvas_with(move |size, _| {
        let mut shape = Shape::new();
        let w = size[0];
        let h = size[1];
        let step = 32.0;
        let line_color = |i: usize| if i.is_multiple_of(4) { grid_major } else { grid_minor };
        for i in 1..=(w / step) as usize {
            let x = i as f32 * step;
            shape = shape.stroke_svg(
                &format!("M {x:.1} 0 L {x:.1} {h:.1}"),
                1.0,
                LineCap::Butt,
                line_color(i),
            );
        }
        for i in 1..=(h / step) as usize {
            let y = i as f32 * step;
            shape = shape.stroke_svg(
                &format!("M 0 {y:.1} L {w:.1} {y:.1}"),
                1.0,
                LineCap::Butt,
                line_color(i),
            );
        }
        // Subtle horizon sounding wave along the bottom
        shape = shape.stroke_svg(
            &format!(
                "M 0 {:.1} C {:.1} {:.1} {:.1} {:.1} {w:.1} {:.1}",
                h * 0.86,
                w * 0.30,
                h * 0.80,
                w * 0.70,
                h * 0.92,
                h * 0.84
            ),
            2.0,
            LineCap::Round,
            sea_accent,
        );
        shape
    })
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));

    let preset_chip = |preset: CrawlPreset| {
        let active = s.crawl_config.matching_preset() == Some(preset);
        pill(
            format!("cold-preset-{}", preset.short_label()),
            preset.short_label(),
            active,
            p.sea,
            p.sea_soft,
            p,
        )
        .on_press(move |s: &mut State| s.apply_preset(preset))
    };

    let card_w = (vp.width - 40.0).clamp(320.0, 760.0);
    let roomy = card_w >= 560.0;
    let tone_dot = if s.dark {
        with_alpha(p.sea, 0.10)
    } else {
        with_alpha(p.ink, 0.065)
    };
    let connected = !matches!(s.app.cloud_state(), crawl_app_api::CloudConnectionState::OfflineOss);
    let welcome_state = mascot::welcome_state(connected);
    let welcome_resolved = mascot::resolve_slot(GeniusSlotId::Welcome, welcome_state);
    let cover_size = if vp.width >= 980.0 { 116.0 } else { 86.0 };
    let mut intro_copy = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .pb(4.0)
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    row()
                        .gap(12.0)
                        .center_y()
                        .child(brand_emblem_tile(p))
                        .child(
                            text("Start a New Crawl")
                                .font(TY_DISPLAY)
                                .color(rgba(p.ink)),
                        ),
                )
                .children(roomy.then(|| {
                    el().px(9.0)
                        .py(3.0)
                        .radius(999.0)
                        .fill(rgba(p.gold_soft))
                        .border(1.0, with_alpha(p.gold, if s.dark { 0.55 } else { 0.90 }))
                        .child(
                            text("MIT Open Source · Local-First")
                                .font(TY_EYEBROW)
                                .color(rgba(p.ink2)),
                        )
                })),
        )
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(
                    text("Map any site into templates, true BFS click depth, speed outliers, and compressed root causes.")
                        .font(type_::BODY)
                        .color(rgba(p.ink2))
                        .w_full()
                        .wrap(),
                )
                .child(
                    text(if s.silhouettes.is_empty() {
                        "Enter a URL to start your first crawl."
                    } else {
                        "Pick a recent crawl below or enter a URL to start fresh."
                    })
                    .font(type_::BODY)
                    .color(rgba(p.ink2))
                    .w_full()
                    .wrap(),
                ),
        );
    if s.show_mascot {
        intro_copy = intro_copy.child(
            text(welcome_resolved.hint)
                .font(type_::LABEL)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        );
    }
    let mut intro_header = row()
        .key("cold-start-intro-row")
        .w_full()
        .gap(16.0)
        .center_y()
        .child(intro_copy);
    if vp.width >= 520.0
        && let Some((_, plate)) = mascot::slot_plate_if_enabled(
            s.show_mascot,
            GeniusSlotId::Welcome,
            welcome_state,
            s.dark,
            cover_size,
        )
    {
        intro_header = intro_header.child(plate.key("mascot-cold-start-welcome"));
    }

    let configure_btn = action_button("cold-open-config", "Configure...", false, p)
        .h(26.0)
        .on_press(|s: &mut State| s.open_config_modal());
    let speed_label = text("CRAWL SPEED").font(TY_EYEBROW).color(rgba(p.muted));
    let mut speed_row = row().w_full().gap(6.0).center_y();
    if roomy {
        speed_row = speed_row.child(speed_label.clone().pr(4.0));
    }
    speed_row = speed_row
        .child(preset_chip(CrawlPreset::Conservative))
        .child(preset_chip(CrawlPreset::Balanced))
        .child(preset_chip(CrawlPreset::Fast))
        .child(preset_chip(CrawlPreset::Unlimited));
    let mut profile_row = row().w_full().gap(10.0).center_y().child(
        text(s.crawl_config.profile_summary())
            .font(type_::LABEL)
            .color(rgba(p.ink2))
            .grow(1.0)
            .shrink()
            .truncate(),
    );
    // Wide cards pair Configure with the presets. Narrow cards keep the presets on their own line.
    if roomy {
        speed_row = speed_row.child(spacer()).child(configure_btn);
        profile_row = profile_row.child(
            text("Polite by default.")
                .font(type_::LABEL)
                .color(rgba(p.muted)),
        );
    } else {
        profile_row = profile_row.child(configure_btn);
    }
    let speed_panel = col()
        .key("cold-start-speed-panel")
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(10.0)
        .radius(radius::MD)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line, if s.dark { 0.20 } else { 0.10 }))
        .children((!roomy).then_some(speed_label))
        .child(speed_row)
        .child(
            el().w_full()
                .h(1.0)
                .fill(with_alpha(p.line, if s.dark { 0.18 } else { 0.10 })),
        )
        .child(profile_row);

    let launch_card = col()
        .key("cold-start-card")
        .w(card_w)
        .padding(if vp.is_compact() { 16.0 } else { 24.0 })
        .gap(14.0)
        .radius(14.0)
        .fill(rgba(p.panel))
        .border(2.0, rgba(p.line))
        .box_shadow(hard_shadow(5.0, 5.0, ink_shadow_color(s.dark, p)))
        .shape_with(move |size, _| screentone_shape(size, tone_dot, 9.0, 1.0))
        .child(intro_header)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text_input(&s.url_input, TY_URL_INPUT)
                        .single_line()
                        .key("cold-url-input")
                        .label("Target URL")
                        .placeholder("https://your-site.com", rgba(p.muted))
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .h(44.0)
                        .px(14.0)
                        .py(13.5)
                        .radius(radius::MD)
                        .fill(rgba(p.paper))
                        .border(1.5, with_alpha(p.line, if s.dark { 0.60 } else { 0.55 }))
                        .focus_border(rgba(p.gold))
                        .on_edit(|s: &mut State| &mut s.url_input)
                        .on_submit(|s: &mut State, _| s.start_or_stop_crawl()),
                )
                .child(
                    action_button(
                        "cold-start-crawl",
                        if s.running { "Stop Crawl" } else { "Start Crawl" },
                        true,
                        p,
                    )
                    .h(44.0)
                    .px(20.0)
                    .on_press(|s: &mut State| s.start_or_stop_crawl()),
                ),
        )
        .child(speed_panel);

    let mut content = col()
        .key("cold-start-content")
        .w(card_w)
        .gap(18.0)
        .child(launch_card);
    let mut silhouette_rows = 0;

    if !s.silhouettes.is_empty() {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let visible: Vec<_> = s.silhouettes.iter().take(6).collect();
        // One or two saved crawls share the full launch card width instead of leaving a gap.
        let per_row = if vp.is_compact() { 1 } else { visible.len().clamp(1, 3) };
        let cell_w = (card_w - 10.0 * (per_row - 1) as f32) / per_row as f32;
        silhouette_rows = visible.len().div_ceil(per_row);
        let mut grid = col().key("silhouette-row").w_full().gap(10.0);

        for (chunk_idx, chunk) in visible.chunks(per_row).enumerate() {
            let mut row_cards = row().key(format!("sil-row-{chunk_idx}")).w_full().gap(10.0);
            for sil in chunk {
                let rid = sil.run_id;
                let is_current = s.active_run_id == Some(rid);
                let host = short_host_label(&sil.start_url);
                let ts_short = format_unix_ms_short(sil.started_at_unix_ms);
                let ts_age = format_relative_unix_ms(sil.started_at_unix_ms, now_ms);

                // Site skyline: bars stand on one ground line, scaled to the largest template.
                let peak = sil
                    .template_bars
                    .iter()
                    .map(|(_, share, _)| *share)
                    .fold(0.01_f32, f32::max);
                let mut skyline = row().w_full().h(SKYLINE_H).gap(3.0);
                for (b_idx, (_name, share, has_err)) in sil.template_bars.iter().enumerate() {
                    let bar_color = if *has_err { rgba(p.coral) } else { rgba(p.sea) };
                    let bar_h = 5.0 + (share / peak).clamp(0.0, 1.0) * (SKYLINE_H - 5.0);
                    skyline = skyline.child(
                        col()
                            .key(format!("sil-bar-{rid}-{b_idx}"))
                            .grow((*share).max(0.12))
                            .h_full()
                            .justify_end()
                            .child(el().w_full().h(bar_h).radius(2.0).fill(bar_color)),
                    );
                }
                let mini_bars = col().w_full().pt(2.0).pb(2.0).child(skyline).child(
                    el().w_full()
                        .h(1.5)
                        .fill(with_alpha(p.line, if s.dark { 0.40 } else { 0.55 })),
                );

                let delta_txt = match (sil.pages_delta, sil.errors_delta) {
                    (Some(pd), Some(ed)) if pd != 0 || ed != 0 => {
                        let mut parts = Vec::new();
                        if pd != 0 {
                            parts.push(format!("{pd:+}p"));
                        }
                        if ed != 0 {
                            parts.push(format!("{ed:+} err"));
                        }
                        Some((parts.join(" · "), ed > 0))
                    }
                    _ => None,
                };

                // Three narrow columns plus a change badge leave room for the short count only.
                let run_facts = if per_row < 3 {
                    format!("Run #{rid} · {} pages", sil.total_pages)
                } else if delta_txt.is_some() {
                    format!("#{rid} · {}p", sil.total_pages)
                } else {
                    format!("#{rid} · {} pages", sil.total_pages)
                };
                let mut meta_row = row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(6.0)
                    .child(
                        text(run_facts)
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink2))
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        text(format!("{} err", sil.error_pages))
                            .font(TY_MONO_SM)
                            .color(if sil.error_pages > 0 {
                                rgba(p.coral)
                            } else {
                                rgba(p.muted)
                            }),
                    );
                if let Some((dtxt, regressed)) = delta_txt {
                    meta_row = meta_row.child(
                        el().px(5.0)
                            .py(1.0)
                            .radius(4.0)
                            .fill(if regressed {
                                rgba(p.coral_soft)
                            } else {
                                rgba(p.good_soft)
                            })
                            .child(
                                text(dtxt).font(TY_EYEBROW).color(if regressed {
                                    rgba(p.coral)
                                } else {
                                    rgba(p.good)
                                }),
                            ),
                    );
                }

                let host_txt = text(host.clone())
                    .font(TY_CARD_TITLE)
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .truncate();
                let open_link = row()
                    .gap(4.0)
                    .center_y()
                    .child(
                        text(if is_current { "Open" } else { "View" })
                            .font(TY_LABEL)
                            .color(rgba(p.sea)),
                    )
                    .child(icon_arrow_right(11.0, rgba(p.sea)));
                let when_row = row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(6.0)
                    .child(
                        text(format!("{ts_short} · {ts_age}"))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .grow(1.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        text(format!("{}ms", sil.avg_response_ms))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    );

                // A lone crawl uses a flat strip, so its skyline stays a thumbnail beside the facts.
                let body = if per_row == 1 && roomy {
                    row()
                        .w_full()
                        .gap(24.0)
                        .center_y()
                        .child(
                            col()
                                .grow(1.0)
                                .shrink()
                                .min_w(0.0)
                                .gap(5.0)
                                .child(row().w_full().child(host_txt))
                                .child(when_row)
                                .child(meta_row),
                        )
                        .child(mini_bars.w(230.0))
                        .child(open_link)
                } else {
                    col()
                        .w_full()
                        .gap(5.0)
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .justify_between()
                                .gap(6.0)
                                .child(host_txt)
                                .child(open_link),
                        )
                        .child(when_row)
                        .child(mini_bars)
                        .child(meta_row)
                };

                row_cards = row_cards.child(
                    col()
                        .key(format!("silhouette-{rid}"))
                        .role("button")
                        .label(format!("Open crawl {host} Run #{rid}"))
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .w(cell_w)
                        .px(14.0)
                        .py(11.0)
                        .radius(12.0)
                        .fill(rgba(p.panel))
                        .border(
                            if is_current { 1.5 } else { 1.0 },
                            if is_current {
                                with_alpha(p.sea, 0.80)
                            } else {
                                with_alpha(p.line, if s.dark { 0.30 } else { 0.20 })
                            },
                        )
                        .hover_fill(rgba(p.sunk))
                        .on_press(move |s: &mut State| {
                            s.cold_start_mode = false;
                            s.select_run(rid);
                        })
                        .child(body),
                );
            }
            grid = grid.child(row_cards);
        }

        content = content.child(
            col()
                .w_full()
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .child(
                            row()
                                .gap(8.0)
                                .items_baseline()
                                .child(
                                    text("RECENT CRAWLS")
                                        .font(TY_EYEBROW)
                                        .color(rgba(p.ink)),
                                )
                                .child(
                                    text("Click any crawl to inspect")
                                        .font(type_::LABEL)
                                        .color(rgba(p.muted)),
                                ),
                        )
                        .child(
                            text(format!("{} saved", s.runs.len()))
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted)),
                        ),
                )
                .child(grid),
        );
    } else {
        let mut empty_row = row()
            .key("cold-start-empty-runs")
            .w_full()
            .px(16.0)
            .py(14.0)
            .gap(14.0)
            .center_y()
            .radius(10.0)
            .fill(rgba(p.panel))
            .border(1.0, with_alpha(p.line_soft, if s.dark { 0.34 } else { 0.45 }));
        if let Some((_, plate)) = mascot::slot_plate_if_enabled(
            s.show_mascot,
            GeniusSlotId::EmptyState,
            GeniusState::Waiting,
            s.dark,
            56.0,
        ) {
            empty_row = empty_row.child(plate.key("mascot-cold-start-sleep"));
        }
        empty_row = empty_row.child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text("No crawls saved yet")
                        .font(TY_CARD_TITLE)
                        .color(rgba(p.ink)),
                )
                .child(
                    text("Enter a URL above and start a crawl to save your first local sounding run.")
                        .font(type_::BODY)
                        .color(rgba(p.ink2))
                        .w_full()
                        .wrap(),
                ),
        );
        content = content.child(empty_row);
    }

    // Centered when everything fits. Short windows get a scrollable, top-aligned sheet instead,
    // so the headline and the last crawl row are never cut off.
    let needed_h = 370.0 + 122.0 * silhouette_rows as f32;
    let sheet_h = vp.height - 82.0 - vp.shell_pad() * 2.0;
    let body = if needed_h <= sheet_h {
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .child(content)
    } else {
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(vscroll_keyed(
            col()
                .w_full()
                .h_full()
                .child(row().w_full().py(16.0).justify_center().child(content)),
            "cold-start-scroll",
            p,
        ))
    };

    el().key("cold-start-sheet")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .radius(radius::MD)
        .fill(rgba(p.paper))
        .border(1.5, rgba(p.line_soft))
        .child(bg_grid)
        .child(body)
}

/// Primary left-hand Sounding Canvas on Wide/Desktop.
pub fn sounding_workspace_left(
    s: &State,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
) -> El {
    sounding_horizon_view(s, p, vp, pane, None)
}

/// Responsive stacked Sounding workspace for Medium (2-col full-width + horizontal rail)
/// and Compact (single-column stack), rendered inside a smooth vertical scroll viewport.
pub fn sounding_workspace_stacked(
    s: &State,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
    rail: El,
) -> El {
    sounding_horizon_view(s, p, vp, pane, Some(rail))
}

fn sounding_horizon_view(
    s: &State,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
    stacked_rail: Option<El>,
) -> El {
    let report = &s.sounding;
    let connected = !matches!(s.app.cloud_state(), CloudConnectionState::OfflineOss);
    let demand_mode = s.lens == OpticalLens::Demand && report.verdict.has_cloud_overlays;
    let hydration_mode = s.lens == OpticalLens::Hydration;
    let bridges_mode = s.lens == OpticalLens::Bridges;
    let flow_mode = s.lens == OpticalLens::Flow;

    if report.templates.is_empty() {
        let mut empty = card_col("sounding-canvas-empty", s.dark, p)
            .w_full()
            .min_h(260.0)
            .padding(18.0)
            .child(section_heading("Click Depth & Site Architecture", p))
            .child(
                el().grow(1.0).w_full().center().child(
                    text("Start a crawl to map your templates, click depth, speed outliers, and root causes live.")
                        .font(type_::BODY)
                        .color(rgba(p.muted))
                        .w_full()
                        .wrap(),
                ),
            );
        if vp.is_side_by_side() {
            empty = empty.grow(1.0).shrink().h_full().min_h(0.0);
        }
        return empty;
    }

    let tpl_colors: Vec<crawl_app_api::Rgba8> = report
        .templates
        .iter()
        .enumerate()
        .map(|(i, t)| template_palette_rgba8(i, t.is_param_trap, s.dark, p))
        .collect();

    let depth_card = depth_architecture_card(
        s,
        &tpl_colors,
        connected,
        demand_mode,
        hydration_mode,
        bridges_mode,
        flow_mode,
        pane,
        p,
        vp,
    );
    let templates_card = templates_breakdown_card(s, &tpl_colors, demand_mode, pane, p, vp);
    let outliers_card = outliers_attention_card(s, pane, p, vp);
    let speed_links_card = speed_and_corridors_card(s, pane, p, vp);

    let g = vp.gap();
    if let Some(rail) = stacked_rail {
        if vp.tier == LayoutTier::Medium {
            return col()
                .key("sounding-left-workspace")
                .w_full()
                .gap(g)
                .child(
                    row()
                        .key("bento-row-top")
                        .w_full()
                        .h(335.0)
                        .gap(g)
                        .child(depth_card)
                        .child(templates_card),
                )
                .child(rail)
                .child(
                    row()
                        .key("bento-row-bottom")
                        .w_full()
                        .h(310.0)
                        .gap(g)
                        .child(outliers_card)
                        .child(speed_links_card),
                );
        }
        return col()
            .key("sounding-left-workspace")
            .w_full()
            .gap(g)
            .child(depth_card.w_full().h(310.0))
            .child(rail)
            .child(templates_card.w_full().h(265.0))
            .child(outliers_card.w_full().h(295.0))
            .child(speed_links_card.w_full().h(285.0));
    }

    col()
        .key("sounding-left-workspace")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(g)
        .child(
            row()
                .key("bento-row-top")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(g)
                .child(depth_card)
                .child(templates_card),
        )
        .child(
            row()
                .key("bento-row-bottom")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(g)
                .child(outliers_card)
                .child(speed_links_card),
        )
}

#[allow(clippy::too_many_arguments)]
fn depth_architecture_card(
    s: &State,
    tpl_colors: &[crawl_app_api::Rgba8],
    connected: bool,
    demand_mode: bool,
    hydration_mode: bool,
    bridges_mode: bool,
    flow_mode: bool,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let report = &s.sounding;
    let selected_cause = s
        .selected_cause_id
        .as_deref()
        .and_then(|id| report.root_causes.iter().find(|c| c.id == id))
        .or_else(|| report.root_causes.first());

    let gold_target = selected_cause.and_then(|c| {
        if c.template_id != "Sitewide" && c.severity != IssueSeverity::Info {
            Some((c.template_id.clone(), c.primary_depth_bucket))
        } else {
            None
        }
    });

    let has_warn_marks = report
        .templates
        .iter()
        .flat_map(|t| t.depth_cells.iter())
        .any(|cell| {
            cell.errors_4xx_5xx == 0 && (cell.redirects > 0 || cell.critical_or_warn > 0)
        });

    let (card_title, card_sub) = match s.lens {
        OpticalLens::Structure => (
            "Click Depth & Architecture",
            if has_warn_marks {
                "Internal-link depth by template · stripe = warnings"
            } else {
                "Internal-link depth from D0 by template"
            },
        ),
        OpticalLens::Hydration => (
            "Hydration: Raw HTML vs JS",
            "Left = Raw HTTP HTML · Right = Local Chrome JS DOM",
        ),
        OpticalLens::Flow => (
            "Site Flow River (BFS Sankey)",
            "Internal link flow from D0 to D4+ · test a What-If Bridge",
        ),
        OpticalLens::Demand => (
            "Search Demand by Click Depth",
            if report.verdict.has_cloud_overlays {
                "Column height weighted by 28-day GSC clicks"
            } else {
                "Connect AnchorGenius Cloud to weight depth by GSC clicks"
            },
        ),
        OpticalLens::Bridges => (
            "Cloud Layer 2 Bridges",
            if connected {
                "Terracotta cannibalization arcs + dashed green semantic bridges"
            } else {
                "Connect AnchorGenius Cloud to reveal cannibalization and link bridges"
            },
        ),
    };

    let depth_sheet = Arc::new(sheet_click_depth(&s.sounding));
    let depth_spec = s.table_view_spec("site-depth");
    let depth_filtered = apply_table_view(&depth_sheet, depth_spec);
    let visible_tpl_indices: Vec<usize> = if depth_spec.has_user_controls() {
        depth_filtered
            .matching_row_indices
            .iter()
            .copied()
            .filter(|&idx| idx < report.templates.len())
            .collect()
    } else {
        (0..report.templates.len()).collect()
    };

    let title_btn = el()
        .key("card-title-hub-arch")
        .role("button")
        .label(format!("Open {card_title} Hub"))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .px(4.0)
        .py(1.5)
        .radius(5.0)
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            s.open_hub_in_pane(pane, CrawlHub::Architecture, None, OpenHint::Auto);
        })
        .child(section_heading(card_title, p));

    let depth_controls = table_ui::table_controls(
        "exp-ov-depth",
        "site-depth",
        "Click Depth & Architecture",
        depth_sheet.clone(),
        ChartExportKind::ClickDepth,
        Vec::new(),
        vp.bento_icon_filter() || vp.width < 920.0,
        s,
        p,
    );

    let explore_chip = hub_drill_chip(
        "card-open-hub-arch",
        if vp.bento_one_line() && !vp.is_compact() { "Explore" } else { "" },
        "Open Architecture Hub",
        p,
    )
    .on_press(
        move |s: &mut State| {
            s.open_hub_in_pane(pane, CrawlHub::Architecture, None, OpenHint::Auto);
        },
    );

    let head = col()
        .key("sounding-canvas-head")
        .w_full()
        .gap(1.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(title_btn.shrink().min_w(0.0))
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(depth_controls)
                        .child(explore_chip),
                ),
        )
        .child(
            row().w_full().px(4.0).child(
                text(card_sub)
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            ),
        );

    let mode_ctrl: Option<El> = if hydration_mode {
        Some(
            row()
                .key("hydration-curtain-controls")
                .gap(4.0)
                .center_y()
                .child(
                    icon_only_button(
                        "wipe-left",
                        |c| icon_arrow_left(11.0, c),
                        "Move wipe left",
                        p,
                    )
                        .on_press(|s: &mut State| {
                            s.hydration_wipe = (s.hydration_wipe - 0.12).clamp(0.15, 0.85);
                        }),
                )
                .child(
                    text(format!("Wipe {:.0}%", s.hydration_wipe * 100.0))
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea)),
                )
                .child(
                    icon_only_button(
                        "wipe-right",
                        |c| icon_arrow_right(11.0, c),
                        "Move wipe right",
                        p,
                    )
                        .on_press(|s: &mut State| {
                            s.hydration_wipe = (s.hydration_wipe + 0.12).clamp(0.15, 0.85);
                        }),
                ),
        )
    } else if flow_mode && report.templates.len() >= 2 {
        let active_sim = s.bridge_sim.is_some();
        Some(
            pill(
                "what-if-bridge-btn",
                if active_sim {
                    "Clear Bridge"
                } else {
                    "What-If Bridge"
                },
                active_sim,
                p.gold,
                p.gold_soft,
                p,
            )
            .h(22.0)
            .on_press(|s: &mut State| s.toggle_what_if_bridge()),
        )
    } else {
        None
    };

    // Inline clickable Template Legend Strip (caps chips cleanly so legend never overflows narrow widths)
    let max_legend = if mode_ctrl.is_some() {
        if vp.width >= 1190.0 { 3 } else { 2 }
    } else if vp.is_compact() || (vp.tier == LayoutTier::Medium && vp.width < 920.0) {
        3
    } else if vp.tier == LayoutTier::Desktop {
        4
    } else {
        5
    };
    let mut legend = row()
        .key("depth-tpl-legend")
        .w_full()
        .gap(5.0)
        .center_y();
    for &i in visible_tpl_indices.iter().take(max_legend) {
        let Some(tpl) = report.templates.get(i) else {
            continue;
        };
        let tid = tpl.id.clone();
        let dot = tpl_colors[i % tpl_colors.len()];
        legend = legend.child(
            row()
                .key(format!("legend-tpl-{i}"))
                .role("button")
                .label(format!("Inspect {}", tpl.label))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .gap(4.0)
                .center_y()
                .px(7.0)
                .py(2.5)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| {
                    s.open_template_in_pane(pane, tid.clone(), OpenHint::Auto);
                })
                .child(
                    el().size(8.0, 8.0)
                        .radius(4.0)
                        .fill(rgba(dot))
                        .border(1.0, rgba(p.line)),
                )
                .child(
                    text(tpl.label.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink2))
                        .truncate(),
                ),
        );
    }
    if visible_tpl_indices.len() > max_legend {
        legend = legend.child(
            el().px(6.0)
                .py(2.5)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .child(
                    text(format!("+{}", visible_tpl_indices.len() - max_legend))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        );
    }
    if let Some(ctrl) = mode_ctrl {
        legend = legend.child(spacer()).child(ctrl);
    }

    let mut active_cols: Vec<usize> = (0..6)
        .filter(|&b| {
            visible_tpl_indices
                .iter()
                .filter_map(|&idx| report.templates.get(idx))
                .any(|t| t.depth_cells[b].total > 0)
        })
        .collect();
    if active_cols.is_empty() {
        active_cols.push(0);
    }
    let total_site_pages = report.verdict.total_pages.max(1);

    let chart_body = if depth_spec.has_user_controls() && visible_tpl_indices.is_empty() {
        el().key("depth-filtered-empty")
            .w_full()
            .grow(1.0)
            .center()
            .padding(14.0)
            .radius(7.0)
            .fill(rgba(p.sunk))
            .child(
                text("No templates match the active depth filters.")
                    .font(TY_LABEL)
                    .color(rgba(p.muted)),
            )
    } else if flow_mode {
        sankey_flow_river_body(
            s,
            &visible_tpl_indices,
            &active_cols,
            total_site_pages,
            tpl_colors,
            gold_target.as_ref(),
            demand_mode,
            pane,
            p,
            vp,
        )
    } else {
        stacked_depth_columns_body(
            s,
            &visible_tpl_indices,
            &active_cols,
            total_site_pages,
            tpl_colors,
            gold_target.as_ref(),
            demand_mode,
            hydration_mode,
            bridges_mode,
            pane,
            p,
            vp,
        )
    };

    let tight_v = vp.height < 720.0;
    let mut card = hero_card_col("sounding-canvas-pane", s.dark, p)
        .grow(1.32)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(if tight_v { 10.0 } else { vp.card_pad() })
        .gap(if tight_v { 6.0 } else { 8.0 })
        .child(head);

    if let Some(strip) = table_ui::active_filters_strip(
        "exp-ov-depth",
        "site-depth",
        "Click Depth & Architecture",
        depth_sheet,
        depth_filtered.total_rows,
        depth_filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card = card.child(legend);

    if let Some(sim) = &s.bridge_sim {
        card = card.child(
            row()
                .key("what-if-banner")
                .w_full()
                .px(9.0)
                .py(4.0)
                .center_y()
                .justify_between()
                .radius(6.0)
                .fill(rgba(p.gold_soft))
                .border(1.0, rgba(p.gold))
                .child(
                    text(format!(
                        "What-If Bridge: {} to {} lifts {} pages (D{:.1} to D{:.1})",
                        sim.from_template,
                        sim.to_template,
                        sim.pages_lifted,
                        sim.old_avg_depth,
                        sim.new_avg_depth
                    ))
                    .font(TY_MONO_SM)
                    .color(rgba(p.ink))
                    .truncate(),
                )
                .child(text("Live BFS").font(TY_EYEBROW).color(rgba(p.muted))),
        );
    }

    card.child(chart_body)
}

/// Crisp, labeled, multi-template stacked architectural depth columns (default Structure / Demand /
/// Hydration / Bridges view). Works cleanly on skewed single-template sites AND balanced multi-template sites.
#[allow(clippy::too_many_arguments)]
fn stacked_depth_columns_body(
    s: &State,
    visible_tpl_indices: &[usize],
    active_cols: &[usize],
    total_site_pages: usize,
    tpl_colors: &[crawl_app_api::Rgba8],
    gold_target: Option<&(String, usize)>,
    demand_mode: bool,
    hydration_mode: bool,
    bridges_mode: bool,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let report = &s.sounding;

    let col_metrics: Vec<(usize, f32, usize, u64)> = active_cols
        .iter()
        .map(|&b| {
            let pages: usize = visible_tpl_indices
                .iter()
                .filter_map(|&idx| report.templates.get(idx))
                .map(|t| t.depth_cells[b].total)
                .sum();
            let clicks: u64 = visible_tpl_indices
                .iter()
                .filter_map(|&idx| report.templates.get(idx))
                .map(|t| t.depth_cells[b].gsc_clicks)
                .sum();
            let val = if demand_mode {
                clicks as f32
            } else {
                pages as f32
            };
            (b, val, pages, clicks)
        })
        .collect();
    let max_val = col_metrics
        .iter()
        .map(|m| m.1)
        .fold(1.0f32, f32::max);

    #[derive(Clone)]
    struct BarSeg {
        val: f32,
        color: crawl_app_api::Rgba8,
        is_warn: bool,
        is_gold: bool,
    }
    let mut bar_stacks: Vec<(usize, f32, Vec<BarSeg>)> = Vec::with_capacity(active_cols.len());
    let unlinked_rgb = if s.dark {
        crawl_app_api::Rgba8::rgb(0x98, 0x90, 0x82)
    } else {
        crawl_app_api::Rgba8::rgb(0x8A, 0x82, 0x75)
    };

    for &(b, col_v, _, _) in &col_metrics {
        let mut segs = Vec::new();
        for &t_idx in visible_tpl_indices {
            let Some(tpl) = report.templates.get(t_idx) else {
                continue;
            };
            let cell = &tpl.depth_cells[b];
            if cell.total == 0 {
                continue;
            }
            let seg_v = if demand_mode {
                cell.gsc_clicks as f32
            } else {
                cell.total as f32
            };
            if seg_v <= 0.0 && demand_mode {
                continue;
            }
            let is_err = cell.errors_4xx_5xx > 0;
            let is_warn = cell.redirects > 0 || cell.critical_or_warn > 0;
            let is_unlinked_only = b == 5 && cell.unlinked_count > 0 && !is_err;
            let is_gold = gold_target.is_some_and(|(gt, gb)| gt == &tpl.id && *gb == b);
            let color = if is_err {
                p.coral
            } else if is_unlinked_only {
                unlinked_rgb
            } else {
                tpl_colors[t_idx % tpl_colors.len()]
            };
            segs.push(BarSeg {
                val: seg_v.max(1.0),
                color,
                is_warn: is_warn && !is_err,
                is_gold,
            });
        }
        bar_stacks.push((b, col_v, segs));
    }

    let n_cols = active_cols.len().max(1);
    let wipe_pos = s.hydration_wipe;
    let is_dark_bar = s.dark;
    let has_bridges = bridges_mode && !report.semantic_bridges.is_empty();
    let has_cannib = bridges_mode && !report.cannibalization_arcs.is_empty();

    // Crisp GPU stacked bar chart with subtle horizontal drafting guide rules
    let bars_canvas = canvas_with(move |size, _| {
        let mut shape = Shape::new();
        let w = size[0];
        let h = size[1];
        if w < 40.0 || h < 30.0 {
            return shape;
        }
        let pad_x = 12.0;
        let pad_top = 8.0;
        let pad_bot = 6.0;
        let chart_h = (h - pad_top - pad_bot).max(20.0);
        let base_y = h - pad_bot;

        // Subtle horizontal drafting hairlines at 33%, 66%, 100% + baseline
        for frac in [0.0f32, 0.33, 0.66, 1.0] {
            let y = base_y - chart_h * frac;
            shape = shape.stroke_svg(
                &format!("M {pad_x:.1} {y:.1} L {:.1} {y:.1}", w - pad_x),
                if frac == 0.0 { 1.2 } else { 0.8 },
                LineCap::Butt,
                with_alpha(p.line_soft, if frac == 0.0 { 0.9 } else { 0.22 }),
            );
        }

        let slot_w = (w - pad_x * 2.0) / n_cols as f32;
        let bar_w = (slot_w * 0.56).clamp(24.0, 74.0);

        for (c_idx, (b, col_v, segs)) in bar_stacks.iter().enumerate() {
            let cx = pad_x + (c_idx as f32 + 0.5) * slot_w;
            let bx = cx - bar_w * 0.5;

            // Dashed vertical separator before detached SHELF column
            if *b == 5 && c_idx > 0 {
                let sep_x = pad_x + c_idx as f32 * slot_w;
                let dash = StrokeStyle::new()
                    .with_cap(LineCap::Round)
                    .with_dash_array([4.0, 4.0]);
                shape = shape.stroke_svg_styled(
                    &format!("M {sep_x:.1} {pad_top:.1} L {sep_x:.1} {base_y:.1}"),
                    1.0,
                    &dash,
                    with_alpha(p.line, 0.75),
                );
            }

            if *col_v <= 0.0 || segs.is_empty() {
                continue;
            }
            let total_bar_h = ((*col_v / max_val).powf(0.72) * (chart_h - 4.0)).clamp(10.0, chart_h);
            let seg_sum: f32 = segs.iter().map(|sg| sg.val).sum::<f32>().max(1.0);
            let mut y_bottom = base_y;

            for (s_idx, seg) in segs.iter().enumerate() {
                let is_top = s_idx + 1 == segs.len();
                let seg_h = if is_top {
                    (y_bottom - (base_y - total_bar_h)).max(4.0)
                } else {
                    ((seg.val / seg_sum) * total_bar_h).max(4.0)
                };
                let y_top = (y_bottom - seg_h).max(pad_top);
                let actual_h = (y_bottom - y_top).max(3.0);

                let rad = if is_top { 5.0 } else { 2.0 };
                let rect = rounded_rect_svg(bx, y_top, bar_w, actual_h, rad);
                // Crisp Inkwake cel-shaded column: solid offset ink shadow + vivid fill + ink outline
                let cel_sh = rounded_rect_svg(bx + 2.5, y_top + 2.0, bar_w, actual_h, rad);
                shape = shape.fill_svg(
                    &cel_sh,
                    if is_dark_bar {
                        with_alpha(p.sea, 0.20)
                    } else {
                        with_alpha(p.ink, 0.18)
                    },
                );
                shape = shape.fill_svg(&rect, rgba(seg.color));
                if seg.is_warn {
                    shape = warn_stripe(shape, [bx, y_top, actual_h], rad, is_dark_bar, p);
                }
                shape = shape.stroke_svg(
                    &rect,
                    1.3,
                    LineCap::Round,
                    if is_dark_bar {
                        rgba(p.paper)
                    } else {
                        rgba(p.ink)
                    },
                );

                if seg.is_gold {
                    let halo = rounded_rect_svg(bx - 3.0, y_top - 3.0, bar_w + 6.0, actual_h + 6.0, 7.0);
                    shape = shape.stroke_svg(&halo, 2.6, LineCap::Round, rgba(p.gold));
                }
                y_bottom = y_top - 2.5;
            }
        }

        // Bridges lens: clean overhead cannibalization arc + semantic bridge curve
        if has_cannib && n_cols >= 3 {
            let x1 = pad_x + 1.5 * slot_w;
            let x2 = pad_x + 2.5 * slot_w;
            shape = shape.stroke_svg(
                &format!("M {x1:.1} {:.1} C {x1:.1} 2.0 {x2:.1} 2.0 {x2:.1} {:.1}", pad_top + 16.0, pad_top + 16.0),
                2.2,
                LineCap::Round,
                with_alpha(p.coral, 0.85),
            );
        }
        if has_bridges && n_cols >= 4 {
            let dash = StrokeStyle::new()
                .with_cap(LineCap::Round)
                .with_dash_array([6.0, 4.0]);
            let x1 = pad_x + 0.5 * slot_w;
            let x2 = pad_x + 3.5 * slot_w;
            shape = shape.stroke_svg_styled(
                &format!("M {x1:.1} {:.1} C {:.1} 6.0 {:.1} 6.0 {x2:.1} {:.1}", pad_top + 24.0, (x1 + x2) * 0.4, (x1 + x2) * 0.6, pad_top + 24.0),
                2.2,
                &dash,
                with_alpha(p.good, 0.85),
            );
        }

        // Hydration lens: vertical Raw HTML vs JS curtain
        if hydration_mode {
            let cut_x = pad_x + (w - pad_x * 2.0) * wipe_pos;
            shape = shape.fill_svg(
                &format!("M {cut_x:.1} 0 L {:.1} 0 L {:.1} {base_y:.1} L {cut_x:.1} {base_y:.1} Z", w - pad_x, w - pad_x),
                with_alpha(p.sea, if is_dark_bar { 0.14 } else { 0.10 }),
            );
            shape = shape.stroke_svg(
                &format!("M {cut_x:.1} 0 L {cut_x:.1} {base_y:.1}"),
                2.0,
                LineCap::Butt,
                rgba(p.sea),
            );
            // Grip on the curtain line
            let grip = rounded_rect_svg(cut_x - 4.0, base_y * 0.5 - 8.0, 8.0, 16.0, 4.0);
            shape = shape.fill_svg(&grip, rgba(p.panel));
            shape = shape.stroke_svg(&grip, 1.6, LineCap::Round, rgba(p.sea));
        }

        shape
    })
    .w_full()
    .grow(1.0)
    .min_h(34.0);

    let counts: Vec<(usize, usize, u64)> = col_metrics
        .iter()
        .map(|&(b, _, pages, clicks)| (b, pages, clicks))
        .collect();

    col()
        .key("depth-stacked-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(2.0)
        .child(depth_counts_row(
            s,
            visible_tpl_indices,
            &counts,
            total_site_pages,
            demand_mode,
            pane,
            p,
            vp,
        ))
        .child(with_depth_hit_columns(bars_canvas, "depth-bar", active_cols, pane, p))
        .child(depth_axis_row("depth-lbl", s, visible_tpl_indices, active_cols, pane, p))
}

/// Warning marker on a template-colored mark: a slim warn stripe with an ink edge, so the fill
/// keeps matching the template legend. `mark` is `[x, y, height]`.
fn warn_stripe(shape: Shape, mark: [f32; 3], rad: f32, dark: bool, p: InkwakePalette) -> Shape {
    let [x, y, h] = mark;
    let r = rad.min(h * 0.5);
    let x1 = x + 5.0;
    let stripe = format!(
        "M {x1:.1} {y:.1} L {:.1} {y:.1} Q {x:.1} {y:.1} {x:.1} {:.1} L {x:.1} {:.1} Q {x:.1} {:.1} {:.1} {:.1} L {x1:.1} {:.1} Z",
        x + r,
        y + r,
        y + h - r,
        y + h,
        x + r,
        y + h,
        y + h
    );
    shape.fill_svg(&stripe, rgba(p.warn)).stroke_svg(
        &format!("M {x1:.1} {y:.1} L {x1:.1} {:.1}", y + h),
        1.2,
        LineCap::Butt,
        rgba(if dark { p.paper } else { p.ink }),
    )
}

fn shelf_error_count(s: &State, visible_tpl_indices: &[usize]) -> usize {
    visible_tpl_indices
        .iter()
        .filter_map(|&idx| s.sounding.templates.get(idx))
        .map(|t| t.depth_cells[5].errors_4xx_5xx)
        .sum()
}

/// Page count and share centered above every depth column (`(bucket, pages, clicks)`).
#[allow(clippy::too_many_arguments)]
fn depth_counts_row(
    s: &State,
    visible_tpl_indices: &[usize],
    metrics: &[(usize, usize, u64)],
    total_site_pages: usize,
    demand_mode: bool,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let shelf_errors = shelf_error_count(s, visible_tpl_indices);
    let narrow = vp.is_compact() || (vp.tier == LayoutTier::Medium && vp.width < 920.0);
    let mut counts_row = row().w_full().px(12.0);
    for &(b, pages, clicks) in metrics {
        let share_pct = (pages as f32 / total_site_pages as f32) * 100.0;
        let primary = if demand_mode && narrow && clicks >= 1000 {
            format!("{:.1}k", clicks as f64 / 1000.0)
        } else if demand_mode {
            format!("{clicks}c")
        } else {
            pages.to_string()
        };
        let secondary = if demand_mode && narrow {
            // Clicks and pages do not fit side by side in a narrow column.
            String::new()
        } else if demand_mode {
            format!("{pages}p")
        } else if b == 5 && shelf_errors > 0 && shelf_errors == pages {
            "err".to_owned()
        } else if b == 5 && shelf_errors > 0 {
            format!("{shelf_errors} err")
        } else if b == 5 && (narrow || pages > 99) {
            "unl.".to_owned()
        } else if b == 5 {
            "unlinked".to_owned()
        } else {
            format!("{share_pct:.0}%")
        };
        let focus = DEPTH_LABELS[b].to_owned();
        counts_row = counts_row.child(
            el().key(format!("depth-top-{b}"))
                .role("button")
                .label(format!("Inspect {} in Architecture Hub", DEPTH_LABELS[b]))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .grow(1.0)
                .w(0.0)
                .shrink()
                .min_w(0.0)
                .center()
                .radius(5.0)
                .hover_fill(rgba(p.sunk))
                .on_press(move |s: &mut State| {
                    s.open_hub_in_pane(
                        pane,
                        CrawlHub::Architecture,
                        Some(focus.clone()),
                        OpenHint::Auto,
                    );
                })
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(text(primary).font(TY_CARD_TITLE).color(
                            if b == 5 && shelf_errors > 0 {
                                rgba(p.coral)
                            } else {
                                rgba(p.ink)
                            },
                        ))
                        .child(text(secondary).font(TY_MONO_SM).color(if demand_mode {
                            rgba(p.sea)
                        } else {
                            rgba(p.muted)
                        })),
                ),
        );
    }
    counts_row
}

/// Lays one click target over every drawn depth column, so a bar opens the same Architecture Hub
/// view as the count above it and the label below it. Those two stay the keyboard stops.
fn with_depth_hit_columns(
    chart: El,
    key_prefix: &str,
    active_cols: &[usize],
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let mut chart = chart.px(12.0);
    for &b in active_cols {
        let focus = DEPTH_LABELS[b].to_owned();
        chart = chart.child(
            el().key(format!("{key_prefix}-{b}"))
                .cursor(Cursor::Pointer)
                .grow(1.0)
                .w(0.0)
                .shrink()
                .min_w(0.0)
                .h_full()
                .radius(6.0)
                .hover_fill(with_alpha(p.sea, 0.10))
                .on_press(move |s: &mut State| {
                    s.open_hub_in_pane(
                        pane,
                        CrawlHub::Architecture,
                        Some(focus.clone()),
                        OpenHint::Auto,
                    );
                }),
        );
    }
    chart
}

/// Clickable depth labels under every column (each opens the Architecture Hub on that bucket).
fn depth_axis_row(
    key_prefix: &str,
    s: &State,
    visible_tpl_indices: &[usize],
    active_cols: &[usize],
    pane: PaneSlot,
    p: InkwakePalette,
) -> El {
    let shelf_errors = shelf_error_count(s, visible_tpl_indices);
    let mut axis = row().w_full().px(12.0);
    for &b in active_cols {
        let focus = DEPTH_LABELS[b].to_owned();
        axis = axis.child(
            el().key(format!("{key_prefix}-{b}"))
                .role("button")
                .label(format!("Inspect {} in Architecture Hub", DEPTH_LABELS[b]))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .grow(1.0)
                .w(0.0)
                .shrink()
                .min_w(0.0)
                .py(1.0)
                .center()
                .radius(5.0)
                .hover_fill(rgba(p.sunk))
                .on_press(move |s: &mut State| {
                    s.open_hub_in_pane(
                        pane,
                        CrawlHub::Architecture,
                        Some(focus.clone()),
                        OpenHint::Auto,
                    );
                })
                .child(text(DEPTH_LABELS[b]).font(TY_EYEBROW).color(
                    if b == 5 && shelf_errors > 0 {
                        rgba(p.coral)
                    } else {
                        rgba(p.ink2)
                    },
                )),
        );
    }
    axis
}

/// Horizontal GPU Sankey Flow River rendered cleanly when `Flow` optical lens is selected.
#[allow(clippy::too_many_arguments)]
fn sankey_flow_river_body(
    s: &State,
    visible_tpl_indices: &[usize],
    active_cols: &[usize],
    total_site_pages: usize,
    tpl_colors: &[crawl_app_api::Rgba8],
    gold_target: Option<&(String, usize)>,
    demand_mode: bool,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let report = &s.sounding;
    let tpl_id_to_idx: HashMap<String, usize> = report
        .templates
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.clone(), i))
        .collect();

    #[derive(Clone, Copy)]
    struct NodeSpec {
        tpl_idx: usize,
        weight: f32,
        is_err: bool,
        is_warn: bool,
        is_unlinked_only: bool,
        is_gold: bool,
    }
    let mut col_nodes: Vec<(usize, Vec<NodeSpec>)> = Vec::with_capacity(active_cols.len());
    for &b in active_cols {
        let mut nodes = Vec::new();
        for &t_idx in visible_tpl_indices {
            let Some(tpl) = report.templates.get(t_idx) else {
                continue;
            };
            let cell = &tpl.depth_cells[b];
            if cell.total == 0 {
                continue;
            }
            let val = if demand_mode {
                (cell.gsc_clicks as f32).max(1.0)
            } else {
                cell.total as f32
            };
            let is_err = cell.errors_4xx_5xx > 0;
            let is_warn = cell.redirects > 0 || cell.critical_or_warn > 0;
            let is_unlinked_only = b == 5 && cell.unlinked_count > 0 && !is_err;
            let is_gold = gold_target.is_some_and(|(gt, gb)| gt == &tpl.id && *gb == b);
            nodes.push(NodeSpec {
                tpl_idx: t_idx,
                weight: val,
                is_err,
                is_warn,
                is_unlinked_only,
                is_gold,
            });
        }
        col_nodes.push((b, nodes));
    }

    let mut flows: Vec<(usize, usize, usize, usize, f32)> = Vec::new();
    for e in &report.depth_flows {
        if let (Some(&fi), Some(&ti)) = (
            tpl_id_to_idx.get(&e.from_template),
            tpl_id_to_idx.get(&e.to_template),
        ) && e.to_depth < 5
        {
            flows.push((fi, e.from_depth, ti, e.to_depth, e.pages_count as f32));
        }
    }
    let sim_indices: Option<(usize, usize)> = s.bridge_sim.as_ref().and_then(|sim| {
        Some((
            *tpl_id_to_idx.get(&sim.from_template)?,
            *tpl_id_to_idx.get(&sim.to_template)?,
        ))
    });
    let primary_buckets: Vec<usize> = report
        .templates
        .iter()
        .map(|t| t.primary_depth_bucket)
        .collect();
    let tpl_colors_gpu = tpl_colors.to_vec();
    let active_cols_gpu = active_cols.to_vec();
    let dark = s.dark;

    let river = canvas_with(move |size, _| {
        let mut shape = Shape::new();
        let w = size[0];
        let h = size[1];
        if w < 40.0 || h < 30.0 || active_cols_gpu.is_empty() {
            return shape;
        }
        let pad_x = 12.0;
        let pad_y = 6.0;
        let node_w = 14.0;
        let inner_h = (h - pad_y * 2.0).max(20.0);
        // Same equal slots as the count and axis rows, so nodes sit right between their labels.
        let slot_w = (w - pad_x * 2.0) / active_cols_gpu.len() as f32;
        let col_x = |c_idx: usize| pad_x + (c_idx as f32 + 0.5) * slot_w - node_w * 0.5;

        // Dashed separator before the detached SHELF column
        if active_cols_gpu.len() > 1 && active_cols_gpu.last() == Some(&5) {
            let sep_x = pad_x + (active_cols_gpu.len() - 1) as f32 * slot_w;
            shape = shape.stroke_svg_styled(
                &format!("M {sep_x:.1} {pad_y:.1} L {sep_x:.1} {:.1}", h - pad_y),
                1.0,
                &StrokeStyle::new()
                    .with_cap(LineCap::Round)
                    .with_dash_array([4.0, 4.0]),
                with_alpha(p.line, 0.75),
            );
        }

        let col_totals: Vec<f32> = col_nodes
            .iter()
            .map(|(_, ns)| ns.iter().map(|n| n.weight).sum::<f32>().max(1.0))
            .collect();
        let max_tot = col_totals.iter().copied().fold(1.0f32, f32::max);

        struct Rect {
            x: f32,
            y0: f32,
            y1: f32,
            spec: NodeSpec,
        }
        let mut rects: HashMap<(usize, usize), Rect> = HashMap::new();
        let mut ordered = Vec::new();
        let gap = 5.0;

        for (c_idx, ((b, nodes), &c_tot)) in col_nodes.iter().zip(col_totals.iter()).enumerate() {
            if nodes.is_empty() {
                continue;
            }
            let x = col_x(c_idx);
            let scale = (c_tot / max_tot).powf(0.55).clamp(0.20, 1.0);
            let target_h = (inner_h * scale).max(nodes.len() as f32 * 12.0).min(inner_h);
            let gaps_t = gap * nodes.len().saturating_sub(1) as f32;
            let avail_h = (target_h - gaps_t).max(nodes.len() as f32 * 7.0);
            let raw_hs: Vec<f32> = nodes.iter().map(|n| ((n.weight / c_tot) * avail_h).max(7.0)).collect();
            let sum_h: f32 = raw_hs.iter().sum();
            let norm = if sum_h > avail_h && sum_h > 0.0 { avail_h / sum_h } else { 1.0 };
            let final_hs: Vec<f32> = raw_hs.iter().map(|&rh| (rh * norm).max(6.0)).collect();
            let stack_h: f32 = final_hs.iter().sum::<f32>() + gaps_t;
            // Short cards squeeze busy columns, so nodes never run into the axis labels.
            let fit = (inner_h / stack_h).min(1.0);
            let mut y_cur = pad_y + ((inner_h - stack_h * fit) * 0.5).max(0.0);

            for (n, nh) in nodes.iter().zip(final_hs.iter()) {
                let y0 = y_cur;
                let y1 = y0 + nh * fit;
                rects.insert((n.tpl_idx, *b), Rect { x, y0, y1, spec: *n });
                ordered.push(Rect { x, y0, y1, spec: *n });
                y_cur = y1 + gap * fit;
            }
        }

        let mut out_tot: HashMap<(usize, usize), f32> = HashMap::new();
        let mut in_tot: HashMap<(usize, usize), f32> = HashMap::new();
        for &(fi, fb, ti, tb, cnt) in &flows {
            if rects.contains_key(&(fi, fb)) && rects.contains_key(&(ti, tb)) {
                *out_tot.entry((fi, fb)).or_insert(0.0) += cnt;
                *in_tot.entry((ti, tb)).or_insert(0.0) += cnt;
            }
        }
        let mut out_cur: HashMap<(usize, usize), f32> = rects.iter().map(|(&k, r)| (k, r.y0)).collect();
        let mut in_cur: HashMap<(usize, usize), f32> = rects.iter().map(|(&k, r)| (k, r.y0)).collect();
        let r_alpha = if dark { 0.36 } else { 0.28 };

        for &(fi, fb, ti, tb, cnt) in &flows {
            let (Some(src), Some(dst)) = (rects.get(&(fi, fb)), rects.get(&(ti, tb))) else {
                continue;
            };
            let sh = (src.y1 - src.y0).max(1.0);
            let dh = (dst.y1 - dst.y0).max(1.0);
            let sb = ((cnt / out_tot.get(&(fi, fb)).copied().unwrap_or(cnt).max(1.0)) * sh).clamp(2.5, sh);
            let db = ((cnt / in_tot.get(&(ti, tb)).copied().unwrap_or(cnt).max(1.0)) * dh).clamp(2.5, dh);
            let sy0 = out_cur.get(&(fi, fb)).copied().unwrap_or(src.y0).min(src.y1 - sb);
            let sy1 = (sy0 + sb).min(src.y1);
            out_cur.insert((fi, fb), sy1);
            let ty0 = in_cur.get(&(ti, tb)).copied().unwrap_or(dst.y0).min(dst.y1 - db);
            let ty1 = (ty0 + db).min(dst.y1);
            in_cur.insert((ti, tb), ty1);
            let sx = src.x + node_w - 1.0;
            let tx = dst.x + 1.0;
            let mx = (sx + tx) * 0.5;
            let rgb = tpl_colors_gpu[ti % tpl_colors_gpu.len()];
            let poly = format!(
                "M {sx:.1} {sy0:.1} C {mx:.1} {sy0:.1} {mx:.1} {ty0:.1} {tx:.1} {ty0:.1} L {tx:.1} {ty1:.1} C {mx:.1} {ty1:.1} {mx:.1} {sy1:.1} {sx:.1} {sy1:.1} Z"
            );
            shape = shape.fill_svg(&poly, with_alpha(rgb, r_alpha));
        }

        let unlinked_rgb = if dark {
            crawl_app_api::Rgba8::rgb(0x98, 0x90, 0x82)
        } else {
            crawl_app_api::Rgba8::rgb(0x8A, 0x82, 0x75)
        };
        for r in &ordered {
            let ph = (r.y1 - r.y0).max(4.0);
            let rgb = if r.spec.is_err {
                p.coral
            } else if r.spec.is_unlinked_only {
                unlinked_rgb
            } else {
                tpl_colors_gpu[r.spec.tpl_idx % tpl_colors_gpu.len()]
            };
            shape = shape.fill_svg(&rounded_rect_svg(r.x, r.y0, node_w, ph, 3.5), rgba(rgb));
            if r.spec.is_warn && !r.spec.is_err {
                shape = warn_stripe(shape, [r.x, r.y0, ph], 3.0, dark, p);
            }
            if r.spec.is_gold {
                shape = shape.stroke_svg(
                    &rounded_rect_svg(r.x - 2.5, r.y0 - 2.5, node_w + 5.0, ph + 5.0, 5.0),
                    2.2,
                    LineCap::Round,
                    rgba(p.gold),
                );
            }
        }

        if let Some((fi, ti)) = sim_indices {
            let fb = primary_buckets.get(fi).copied().unwrap_or(0);
            let tb = primary_buckets.get(ti).copied().unwrap_or(3);
            if let (Some(r1), Some(r2)) = (rects.get(&(fi, fb)), rects.get(&(ti, tb))) {
                let dash = StrokeStyle::new()
                    .with_cap(LineCap::Round)
                    .with_dash_array([7.0, 4.0]);
                let x1 = r1.x + node_w;
                let y1 = (r1.y0 + r1.y1) * 0.5;
                let x2 = r2.x;
                let y2 = (r2.y0 + r2.y1) * 0.5;
                let cx = (x1 + x2) * 0.5;
                shape = shape.stroke_svg_styled(
                    &format!("M {x1:.1} {y1:.1} C {cx:.1} {y1:.1} {cx:.1} {y2:.1} {x2:.1} {y2:.1}"),
                    2.8,
                    &dash,
                    rgba(p.gold),
                );
            }
        }

        shape
    })
    .w_full()
    .grow(1.0)
    .min_h(36.0);

    let counts: Vec<(usize, usize, u64)> = active_cols
        .iter()
        .map(|&b| {
            let cells = || {
                visible_tpl_indices
                    .iter()
                    .filter_map(|&idx| report.templates.get(idx))
                    .map(|t| &t.depth_cells[b])
            };
            (
                b,
                cells().map(|c| c.total).sum(),
                cells().map(|c| c.gsc_clicks).sum(),
            )
        })
        .collect();

    col()
        .key("sankey-flow-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(2.0)
        .child(depth_counts_row(
            s,
            visible_tpl_indices,
            &counts,
            total_site_pages,
            demand_mode,
            pane,
            p,
            vp,
        ))
        .child(with_depth_hit_columns(river, "depth-flow-bar", active_cols, pane, p))
        .child(depth_axis_row("depth-flow-lbl", s, visible_tpl_indices, active_cols, pane, p))
}

/// Build an 8-column `ExportSheet` from `SamplePageSummary` rows whose column indices `0..=7`
/// match `sheet_outliers_pages` / `export_chart_filtered(OutliersSlow/Deep/Issues)` 1:1.
fn sheet_site_outliers(title: &str, items: &[SamplePageSummary]) -> ExportSheet {
    let rows = items
        .iter()
        .map(|sp| {
            let title_cell = match sp.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                Some(t) => CellValue::Text(t.to_owned()),
                None => CellValue::Empty,
            };
            vec![
                CellValue::Int(i64::from(sp.status_code)),
                CellValue::Text(sp.url.clone()),
                CellValue::Int(i64::from(sp.depth)),
                CellValue::Int(sp.response_time_ms as i64),
                CellValue::Int(i64::from(sp.word_count)),
                CellValue::Int(sp.issues_count as i64),
                CellValue::Int(sp.critical_count as i64),
                title_cell,
            ]
        })
        .collect();
    ExportSheet {
        name: title.to_owned(),
        subtitle: Some(format!("{} outlier pages", items.len())),
        columns: vec![
            "Status".to_owned(),
            "URL".to_owned(),
            "Depth".to_owned(),
            "TTFB (ms)".to_owned(),
            "Words".to_owned(),
            "Issues".to_owned(),
            "Critical".to_owned(),
            "Title".to_owned(),
        ],
        rows,
    }
}

/// Top-Right Card: Templates & Sections Breakdown (spacious interactive sparkbars -> Template Cutaway).
fn templates_breakdown_card(
    s: &State,
    tpl_colors: &[crawl_app_api::Rgba8],
    demand_mode: bool,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let report = &s.sounding;
    let tpl_sheet = Arc::new(sheet_templates(&s.sounding));
    let tpl_spec = s.table_view_spec("site-templates");
    let tpl_filtered = apply_table_view(&tpl_sheet, tpl_spec);
    let max_metric = report
        .templates
        .iter()
        .map(|t| {
            if demand_mode {
                t.gsc_clicks_28d.max(1) as f32
            } else {
                t.total_pages.max(1) as f32
            }
        })
        .fold(1.0f32, f32::max);

    let mut list = col().w_full().gap(1.0);
    let row_limit = if tpl_spec.has_user_controls() { 50 } else { 6 };
    if tpl_filtered.matching_row_indices.is_empty() && !report.templates.is_empty() {
        list = list.child(
            el().key("tpl-filtered-empty")
                .w_full()
                .padding(12.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No templates match the active filters.")
                        .font(TY_LABEL)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        for (display_idx, &t_idx) in tpl_filtered
            .matching_row_indices
            .iter()
            .take(row_limit)
            .enumerate()
        {
            let Some(tpl) = report.templates.get(t_idx) else {
                continue;
            };
            if display_idx > 0 {
                list = list.child(list_rule(p));
            }
            let tid = tpl.id.clone();
            let weir_pat = tpl.weir_pattern.clone();
            let is_dammed = s
                .crawl_config
                .exclude_patterns
                .iter()
                .any(|ep| ep.eq_ignore_ascii_case(&weir_pat));
            let bar_rgb = tpl_colors[t_idx % tpl_colors.len()];
            let fill_frac = if demand_mode {
                (tpl.gsc_clicks_28d as f32 / max_metric).clamp(0.03, 1.0)
            } else {
                (tpl.total_pages as f32 / max_metric).clamp(0.03, 1.0)
            };
            let empty_frac = (1.0 - fill_frac).max(0.0);

            let right_primary = if demand_mode {
                format!("{} clk", tpl.gsc_clicks_28d)
            } else {
                format!("{} ({:.0}%)", tpl.total_pages, tpl.share_of_site * 100.0)
            };
            let sub_meta = format!(
                "avg D{:.1} · {}ms · {}w{}",
                tpl.avg_depth,
                tpl.avg_response_ms,
                tpl.avg_word_count,
                if tpl.unlinked_pages > 0 {
                    format!(" · {} unlinked", tpl.unlinked_pages)
                } else {
                    String::new()
                }
            );

            let mut top_line = row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(
                    row()
                        .gap(7.0)
                        .center_y()
                        .grow(1.0)
                        .shrink()
                        .child(el().size(8.0, 8.0).radius(4.0).fill(rgba(bar_rgb)))
                        .child(
                            text(tpl.label.clone())
                                .font(TY_MONO)
                                .color(rgba(p.ink))
                                .grow(1.0)
                                .shrink()
                                .truncate(),
                        ),
                )
                .child(
                    text(right_primary)
                        .font(TY_MONO)
                        .color(if demand_mode { rgba(p.sea) } else { rgba(p.ink) }),
                );

            if tpl.is_param_trap && !is_dammed {
                top_line = top_line.child(
                    el().key(format!("weir-btn-{t_idx}"))
                        .role("button")
                        .label("Drop Weir")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .px(6.0)
                        .py(1.0)
                        .radius(4.0)
                        .fill(rgba(p.warn))
                        .on_press(move |s: &mut State| s.drop_weir(weir_pat.clone()))
                        .child(text("Weir").font(TY_EYEBROW).color(rgba(p.paper))),
                );
            } else if is_dammed {
                top_line = top_line.child(text("WEIR").font(TY_EYEBROW).color(rgba(p.warn)));
            }

            list = list.child(
                col()
                    .key(format!("tpl-col-head-{t_idx}"))
                    .role("button")
                    .label(format!("Inspect template {}", tpl.label))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(6.0)
                    .py(5.5)
                    .gap(2.0)
                    .radius(6.0)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        s.open_template_in_pane(pane, tid.clone(), OpenHint::Auto);
                    })
                    .child(top_line)
                    .child(
                        row()
                            .w_full()
                            .gap(10.0)
                            .center_y()
                            .child(
                                text(sub_meta)
                                    .font(TY_MONO_SM)
                                    .color(rgba(p.muted))
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(0.0)
                                    .truncate(),
                            )
                            .child(
                                row()
                                    .w(if vp.width >= 1440.0 || vp.is_compact() { 110.0 } else { 72.0 })
                                    .h(5.0)
                                    .radius(2.5)
                                    .fill(with_alpha(p.line_soft, 0.22))
                                    .child(
                                        el().grow(fill_frac)
                                            .h_full()
                                            .radius(2.5)
                                            .fill(rgba(bar_rgb)),
                                    )
                                    .child(el().grow(empty_frac).h_full()),
                            ),
                    ),
            );
        }
    }

    let tpl_controls_bar = table_ui::table_controls(
        "exp-ov-templates",
        "site-templates",
        "Templates & Sections",
        tpl_sheet.clone(),
        ChartExportKind::Templates,
        Vec::new(),
        vp.bento_icon_filter(),
        s,
        p,
    );
    let tpl_all_chip = hub_drill_chip("card-open-hub-templates", "All", "Open Templates Hub", p).on_press(
        move |s: &mut State| {
            s.open_hub_in_pane(pane, CrawlHub::Templates, None, OpenHint::Auto);
        },
    );
    let tpl_title_btn = el()
        .key("card-title-hub-templates")
        .role("button")
        .label("Open Templates Directory Hub")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .px(4.0)
        .py(1.5)
        .radius(5.0)
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            s.open_hub_in_pane(pane, CrawlHub::Templates, None, OpenHint::Auto);
        })
        .child(calm_heading("Templates & Sections", p));

    let tpl_header = if vp.bento_one_line() && !(tpl_spec.has_user_controls() && vp.bento_icon_filter()) {
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .justify_between()
            .child(tpl_title_btn.shrink().min_w(0.0))
            .child(
                row()
                    .gap(5.0)
                    .center_y()
                    .child(tpl_controls_bar)
                    .child(tpl_all_chip),
            )
    } else {
        col()
            .w_full()
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(6.0)
                    .child(tpl_title_btn)
                    .child(
                        text(format!("{} templates", report.templates.len()))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .justify_between()
                    .child(tpl_controls_bar)
                    .child(tpl_all_chip),
            )
    };

    let tight_v = vp.height < 720.0;
    let mut card = card_col("telemetry-templates-card", s.dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(if tight_v { 10.0 } else { vp.card_pad() })
        .gap(if tight_v { 6.0 } else { 8.0 })
        .child(tpl_header);

    if let Some(strip) = table_ui::active_filters_strip(
        "exp-ov-templates",
        "site-templates",
        "Templates & Sections",
        tpl_sheet,
        tpl_filtered.total_rows,
        tpl_filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(vscroll_keyed(
        list.pr(4.0).grow(1.0).shrink().min_h(0.0),
        pane_scroll_key("templates-list-scroll", pane),
        p,
    ))
}

/// Bottom-Left Card: Actionable Outliers & Attention Needed (Slowest / Unlinked & Deep / Issues & Thin).
fn outliers_attention_card(
    s: &State,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let report = &s.sounding;

    let tab_btn = |key: &'static str, lbl: String, tab: OutlierTab| {
        pill(
            key,
            &lbl,
            s.outlier_tab == tab,
            p.sea,
            p.sea_soft,
            p,
        )
        .h(22.0)
        .px(7.0)
        .on_press(move |s: &mut State| s.outlier_tab = tab)
    };

    let (outlier_kind, outlier_focus, tab_label) = match s.outlier_tab {
        OutlierTab::Slowest => (ChartExportKind::OutliersSlow, "slow", "Slowest TTFB"),
        OutlierTab::DeepOrUnlinked => (ChartExportKind::OutliersDeep, "deep", "Deep & Unlinked"),
        OutlierTab::Problems => (ChartExportKind::OutliersIssues, "broken", "Issues & Thin"),
    };

    let items: &[SamplePageSummary] = match s.outlier_tab {
        OutlierTab::Slowest => &report.slowest_pages,
        OutlierTab::DeepOrUnlinked => &report.deep_or_unlinked_pages,
        OutlierTab::Problems => &report.problem_pages,
    };
    let modal_title = format!("Attention & Outliers ({tab_label})");
    let outliers_sheet = Arc::new(sheet_site_outliers(&modal_title, items));
    let outliers_spec = s.table_view_spec("site-outliers");
    let outliers_filtered = apply_table_view(&outliers_sheet, outliers_spec);

    let title_btn = el()
        .key("card-title-hub-outliers")
        .role("button")
        .label("Open Outliers & Triage Hub")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .px(4.0)
        .py(1.5)
        .radius(5.0)
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            s.open_hub_in_pane(
                pane,
                CrawlHub::Outliers,
                Some(outlier_focus.to_owned()),
                OpenHint::Auto,
            );
        })
        .child(calm_heading("Attention & Outliers", p));

    let triage_chip = hub_drill_chip("card-open-hub-outliers", "Triage", "Open Triage Hub", p).on_press(
        move |s: &mut State| {
            s.open_hub_in_pane(
                pane,
                CrawlHub::Outliers,
                Some(outlier_focus.to_owned()),
                OpenHint::Auto,
            );
        },
    );

    let outliers_controls = table_ui::table_controls(
        "exp-ov-outliers",
        "site-outliers",
        modal_title.clone(),
        outliers_sheet.clone(),
        outlier_kind,
        vec![("Outlier Tab".to_owned(), tab_label.to_owned())],
        vp.bento_icon_filter(),
        s,
        p,
    );

    let tabs_row = row()
        .gap(4.0)
        .center_y()
        .child(tab_btn(
            "outlier-tab-slow",
            format!("Slow ({})", report.slowest_pages.len()),
            OutlierTab::Slowest,
        ))
        .child(tab_btn(
            "outlier-tab-deep",
            format!("Deep ({})", report.deep_or_unlinked_pages.len()),
            OutlierTab::DeepOrUnlinked,
        ))
        .child(tab_btn(
            "outlier-tab-prob",
            format!("Issues ({})", report.problem_pages.len()),
            OutlierTab::Problems,
        ));

    let header = if vp.bento_one_line() {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(6.0)
                    .child(title_btn.shrink().min_w(0.0))
                    .child(
                        row()
                            .gap(5.0)
                            .center_y()
                            .child(outliers_controls)
                            .child(triage_chip),
                    ),
            )
            .child(tabs_row.w_full())
    } else {
        let head = row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(6.0)
            .child(title_btn)
            .child(triage_chip);
        let stack = col().w_full().gap(5.0).child(head);
        if vp.width >= 1120.0 && !outliers_spec.has_user_controls() {
            stack.child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(6.0)
                    .child(tabs_row)
                    .child(outliers_controls),
            )
        } else {
            stack.child(tabs_row.w_full()).child(outliers_controls)
        }
    };

    let max_ms = report
        .slowest_pages
        .first()
        .map(|p| p.response_time_ms.max(1))
        .unwrap_or(1) as f32;

    let mut list = col().w_full().gap(1.0);
    if items.is_empty() {
        list = list.child(
            el().w_full()
                .padding(14.0)
                .radius(6.0)
                .fill(rgba(p.good_soft))
                .child(
                    text("Zero pages flagged in this outlier category.")
                        .font(TY_LABEL)
                        .color(rgba(p.good)),
                ),
        );
    } else if outliers_filtered.matching_row_indices.is_empty() {
        list = list.child(
            el().key("outliers-filtered-empty")
                .w_full()
                .padding(12.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No outlier pages match the active filters.")
                        .font(TY_LABEL)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        let row_limit = if outliers_spec.has_user_controls() { 50 } else { 8 };
        for (display_idx, &item_idx) in outliers_filtered
            .matching_row_indices
            .iter()
            .take(row_limit)
            .enumerate()
        {
            let Some(sp) = items.get(item_idx) else {
                continue;
            };
            if display_idx > 0 {
                list = list.child(list_rule(p));
            }
            let pid = sp.page_id;
            let short_path = sp
                .url
                .find("://")
                .and_then(|i| sp.url[i + 3..].find('/').map(|j| &sp.url[i + 3 + j..]))
                .unwrap_or(sp.url.as_str());

            let (tag_bg, tag_fg, metric_txt) = match s.outlier_tab {
                OutlierTab::Slowest => {
                    let slow = sp.response_time_ms >= 800;
                    let med = sp.response_time_ms >= 350;
                    (
                        if slow {
                            rgba(p.coral_soft)
                        } else if med {
                            rgba(p.warn_soft)
                        } else {
                            rgba(p.sea_soft)
                        },
                        if slow {
                            rgba(p.coral)
                        } else if med {
                            rgba(p.warn)
                        } else {
                            rgba(p.sea)
                        },
                        format!("{}ms", sp.response_time_ms),
                    )
                }
                OutlierTab::DeepOrUnlinked => {
                    let is_unl = sp.role_tag == "Unlinked";
                    (
                        if is_unl { rgba(p.warn_soft) } else { rgba(p.sea_soft) },
                        if is_unl { rgba(p.warn) } else { rgba(p.sea) },
                        if is_unl {
                            "UNLINKED".to_owned()
                        } else {
                            format!("D{}", sp.depth)
                        },
                    )
                }
                OutlierTab::Problems => {
                    let is_err = sp.status_code >= 400 || sp.role_tag == "Critical";
                    (
                        if is_err { rgba(p.coral_soft) } else { rgba(p.warn_soft) },
                        if is_err { rgba(p.coral) } else { rgba(p.warn) },
                        if sp.role_tag == "Thin" {
                            format!("Thin {}w", sp.word_count)
                        } else {
                            sp.role_tag.clone()
                        },
                    )
                }
            };

            let mut row_el = row()
                .key(format!("outlier-row-{display_idx}"))
                .role("button")
                .label(format!("Open page detail for {short_path}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(6.0)
                .py(7.0)
                .gap(9.0)
                .center_y()
                .radius(6.0)
                .hover_fill(rgba(p.sunk))
                .on_press(move |s: &mut State| s.open_page_in_pane(pane, pid, OpenHint::Auto))
                .child(status_badge(sp.status_code, sp.redirect_hops, p))
                .child(
                    text(short_path.to_owned())
                        .font(TY_MONO)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                );

            let show_lat_bar = vp.width >= 1260.0
                || vp.is_compact()
                || (vp.tier == LayoutTier::Medium && vp.width >= 900.0);
            if s.outlier_tab == OutlierTab::Slowest && show_lat_bar {
                let bar_frac = (sp.response_time_ms as f32 / max_ms).clamp(0.06, 1.0);
                row_el = row_el.child(
                    row()
                        .w(56.0)
                        .h(5.0)
                        .radius(2.5)
                        .fill(with_alpha(p.line_soft, 0.22))
                        .child(el().grow(bar_frac).h_full().radius(2.5).fill(tag_fg))
                        .child(el().grow((1.0 - bar_frac).max(0.0)).h_full()),
                );
            } else if s.outlier_tab != OutlierTab::Slowest && show_lat_bar {
                row_el = row_el.child(
                    text(format!("{}w · {}ms", sp.word_count, sp.response_time_ms))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                );
            }

            row_el = row_el.child(
                el().px(6.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(tag_bg)
                    .child(text(metric_txt).font(TY_MONO_SM).color(tag_fg)),
            );

            list = list.child(row_el);
        }
    }

    let tight_v = vp.height < 720.0;
    let mut card = card_col("outliers-attention-card", s.dark, p)
        .grow(1.32)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(if tight_v { 10.0 } else { vp.card_pad() })
        .gap(if tight_v { 6.0 } else { 8.0 })
        .child(header);

    if let Some(strip) = table_ui::active_filters_strip(
        "exp-ov-outliers",
        "site-outliers",
        modal_title,
        outliers_sheet,
        outliers_filtered.total_rows,
        outliers_filtered.matching_rows,
        s,
        p,
    ) {
        card = card.child(strip);
    }

    card.child(vscroll_keyed(
        list.pr(4.0).grow(1.0).shrink().min_h(0.0),
        pane_scroll_key("outliers-list-scroll", pane),
        p,
    ))
}

/// Bottom-Right Card: Labeled GPU TTFB Histogram + Content Word Depth + Top Internal Link Corridors.
fn speed_and_corridors_card(
    s: &State,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let report = &s.sounding;
    let signals_sheet = Arc::new(sheet_latency_histogram(&s.sounding));
    let signals_spec = s.table_view_spec("site-signals");
    let signals_filtered = apply_table_view(&signals_sheet, signals_spec);
    let mut bucket_active = [true; 5];
    if signals_spec.has_user_controls() {
        bucket_active = [false; 5];
        for &idx in &signals_filtered.matching_row_indices {
            if idx < 5 {
                bucket_active[idx] = true;
            }
        }
    }

    let corridors_sheet = Arc::new(sheet_link_corridors(&s.sounding));
    let corridors_spec = s.table_view_spec("site-corridors");
    let corridors_filtered = apply_table_view(&corridors_sheet, corridors_spec);

    let lat = report.latency_histogram.clone();
    let max_b = lat.buckets.iter().copied().max().unwrap_or(1).max(1) as f32;
    let is_dark_hist = s.dark;
    let bucket_colors = [p.good, p.sea, p.sea, p.warn, p.coral];
    let ttfb_bucket_names = ["<100ms", "100-200ms", "200-400ms", "400-800ms", "800ms+"];
    let active_ttfb_bucket = s.active_ttfb_bucket();

    let mut bucket_counts_row = row().w_full().gap(6.0);
    for (idx, &cnt) in lat.buckets.iter().enumerate() {
        let on = bucket_active[idx];
        let mut cell = el().key(format!("ov-ttfb-cnt-{idx}")).w(0.0).grow(1.0).center().radius(4.0);
        if cnt > 0 {
            cell = cell
                .cursor(Cursor::Pointer)
                .hover_fill(with_alpha(p.sea, 0.10))
                .on_press(move |s: &mut State| {
                    s.open_ttfb_bucket_ledger(idx);
                });
        }
        bucket_counts_row = bucket_counts_row.child(
            cell.child(
                text(cnt.to_string())
                    .font(TY_MONO_SM)
                    .color(if !on {
                        with_alpha(p.muted, 0.35)
                    } else if active_ttfb_bucket == Some(idx) {
                        rgba(p.sea)
                    } else if cnt > 0 {
                        rgba(p.ink2)
                    } else {
                        rgba(p.muted)
                    }),
            ),
        );
    }

    let mut bucket_labels_row = row().w_full().gap(6.0);
    for (idx, label) in ["<100ms", "200", "400", "800", "800+"].iter().enumerate() {
        let cnt = lat.buckets[idx];
        let mut cell = el().key(format!("ov-ttfb-lbl-{idx}")).w(0.0).grow(1.0).center().radius(4.0);
        if cnt > 0 {
            cell = cell
                .cursor(Cursor::Pointer)
                .hover_fill(with_alpha(p.sea, 0.10))
                .on_press(move |s: &mut State| {
                    s.open_ttfb_bucket_ledger(idx);
                });
        }
        bucket_labels_row = bucket_labels_row.child(
            cell.child(
                text(*label)
                    .font(TY_MONO_SM)
                    .color(rgba(if active_ttfb_bucket == Some(idx) {
                        p.sea
                    } else {
                        p.muted
                    })),
            ),
        );
    }

    let lat_for_canvas = lat.clone();
    let mut hist_canvas = canvas_with(move |size, _| {
        let mut shape = Shape::new();
        let w = size[0];
        let h = size[1];
        if w < 20.0 || h < 14.0 {
            return shape;
        }
        let gap = 6.0;
        let bar_w = ((w - gap * 4.0) / 5.0).max(6.0);
        let base_y = h - 1.5;
        shape = shape.stroke_svg(
            &format!("M 0 {base_y:.1} L {w:.1} {base_y:.1}"),
            1.0,
            LineCap::Butt,
            with_alpha(p.line_soft, 0.8),
        );
        for (i, &cnt) in lat_for_canvas.buckets.iter().enumerate() {
            let x = i as f32 * (bar_w + gap);
            let frac = (cnt as f32 / max_b).clamp(0.0, 1.0);
            let bh = if cnt == 0 {
                2.0
            } else {
                (frac * (h - 5.0)).max(5.0)
            };
            let y = base_y - bh;
            let on = bucket_active[i];
            let color = if cnt == 0 {
                with_alpha(p.line_soft, 0.5)
            } else if !on {
                with_alpha(bucket_colors[i], 0.22)
            } else {
                rgba(bucket_colors[i])
            };
            let bar_svg = rounded_rect_svg(x, y, bar_w, bh, 3.5);
            shape = shape.fill_svg(&bar_svg, color);
            if cnt > 0 && on {
                shape = shape.stroke_svg(
                    &bar_svg,
                    1.2,
                    LineCap::Round,
                    if is_dark_hist {
                        rgba(p.paper)
                    } else {
                        rgba(p.ink)
                    },
                );
            }
        }
        shape
    })
    .key("ov-ttfb-bars")
    .w_full()
    .h(26.0)
    .gap(6.0);

    for (i, &cnt) in lat.buckets.iter().enumerate() {
        let mut hit = el()
            .key(format!("ov-ttfb-bar-{i}"))
            .w(0.0)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .h_full()
            .radius(4.0);
        if cnt > 0 {
            let is_active = active_ttfb_bucket == Some(i);
            hit = hit
                .role("button")
                .label(format!(
                    "Inspect {} pages with TTFB {}",
                    cnt, ttfb_bucket_names[i]
                ))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .hover_fill(with_alpha(p.sea, 0.14))
                .on_press(move |s: &mut State| {
                    s.open_ttfb_bucket_ledger(i);
                });
            if is_active {
                hit = hit.fill(with_alpha(p.sea, 0.14));
            }
        }
        hist_canvas = hist_canvas.child(hit);
    }

    let wb = &report.word_breakdown;
    let w_total = (wb.thin_under_300 + wb.standard_300_1000 + wb.long_over_1000).max(1) as f32;
    let word_key = |label: String, tone: crawl_app_api::Rgba8| {
        text(label).font(TY_MONO_SM).color(rgba(tone))
    };
    let mut word_bar = row().h(7.0).radius(3.5).clip_rounded(3.5).fill(rgba(p.sunk));
    if wb.thin_under_300 > 0 {
        word_bar = word_bar.child(
            el().grow(wb.thin_under_300 as f32 / w_total)
                .h_full()
                .fill(rgba(p.warn)),
        );
    }
    if wb.standard_300_1000 > 0 {
        word_bar = word_bar.child(
            el().grow(wb.standard_300_1000 as f32 / w_total)
                .h_full()
                .fill(rgba(p.sea)),
        );
    }
    if wb.long_over_1000 > 0 {
        word_bar = word_bar.child(
            el().grow(wb.long_over_1000 as f32 / w_total)
                .h_full()
                .fill(rgba(p.good)),
        );
    }

    let mut corridors_list = col().w_full().gap(1.0);
    if corridors_filtered.matching_row_indices.is_empty() && !report.corridors.is_empty() {
        corridors_list = corridors_list.child(
            el().key("corridors-filtered-empty")
                .w_full()
                .padding(8.0)
                .radius(6.0)
                .fill(rgba(p.sunk))
                .child(
                    text("No link corridors match the active filters.")
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        );
    } else {
        let cor_limit = if corridors_spec.has_user_controls() { 50 } else { 5 };
        for (display_idx, &cor_idx) in corridors_filtered
            .matching_row_indices
            .iter()
            .take(cor_limit)
            .enumerate()
        {
            let Some(cor) = report.corridors.get(cor_idx) else {
                continue;
            };
            if display_idx > 0 {
                corridors_list = corridors_list.child(list_rule(p));
            }
            let corridor_focus = format!("{} -> {}", cor.from_template, cor.to_template);
            corridors_list = corridors_list.child(
                row()
                    .key(format!("ov-corridor-{display_idx}"))
                    .role("button")
                    .label(format!("Inspect corridor {corridor_focus}"))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(6.0)
                    .py(5.0)
                    .gap(6.0)
                    .center_y()
                    .justify_between()
                    .radius(5.0)
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| {
                        s.open_hub_in_pane(
                            pane,
                            CrawlHub::Signals,
                            Some(corridor_focus.clone()),
                            OpenHint::Auto,
                        );
                    })
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .child(
                                text(cor.from_template.clone())
                                    .font(TY_MONO_SM)
                                    .color(rgba(p.ink))
                                    .shrink()
                                    .truncate(),
                            )
                            .child(icon_arrow_right(9.0, rgba(p.muted)))
                            .child(
                                text(cor.to_template.clone())
                                    .font(TY_MONO_SM)
                                    .color(rgba(p.ink))
                                    .grow(1.0)
                                    .shrink()
                                    .truncate(),
                            ),
                    )
                    .child(
                        text(format!("{} links", cor.link_count))
                            .font(TY_MONO_SM)
                            .color(if cor.has_redirects {
                                rgba(p.warn)
                            } else {
                                rgba(p.sea)
                            }),
                    ),
            );
        }
    }

    let tight_v = vp.height < 720.0;
    let mut speed_body = col()
        .w_full()
        .pr(4.0)
        .gap(if tight_v { 3.0 } else { 4.0 });

    if let Some(strip) = table_ui::active_filters_strip(
        "exp-ov-signals",
        "site-signals",
        "TTFB Latency Distribution",
        signals_sheet.clone(),
        signals_filtered.total_rows,
        signals_filtered.matching_rows,
        s,
        p,
    ) {
        speed_body = speed_body.child(strip);
    }

    let corridors_heading = format!("TOP CORRIDORS ({})", corridors_filtered.matching_rows);
    let corridors_controls = table_ui::table_controls(
        "exp-site-corridors",
        "site-corridors",
        "Top Internal Link Corridors",
        corridors_sheet.clone(),
        ChartExportKind::LinkCorridors,
        Vec::new(),
        vp.bento_icon_filter() || vp.tier == LayoutTier::Medium,
        s,
        p,
    );

    speed_body = speed_body
        .child(bucket_counts_row)
        .child(hist_canvas)
        .child(bucket_labels_row)
        .child(
            row()
                .w_full()
                .pt(2.0)
                .gap(8.0)
                .center_y()
                .child(text("CONTENT DEPTH").font(TY_EYEBROW).color(rgba(p.muted)))
                .child(word_bar.grow(1.0).shrink().min_w(24.0))
                .child(word_key(format!("Thin {}", wb.thin_under_300), p.warn))
                .child(word_key(format!("Std {}", wb.standard_300_1000), p.sea))
                .child(word_key(format!("1k+ {}", wb.long_over_1000), p.good)),
        )
        .child(
            row()
                .w_full()
                .pt(2.0)
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(
                    text(corridors_heading)
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .child(corridors_controls),
        );

    if let Some(strip) = table_ui::active_filters_strip(
        "exp-site-corridors",
        "site-corridors",
        "Top Internal Link Corridors",
        corridors_sheet,
        corridors_filtered.total_rows,
        corridors_filtered.matching_rows,
        s,
        p,
    ) {
        speed_body = speed_body.child(strip);
    }
    speed_body = speed_body.child(corridors_list);

    let title_btn = el()
        .key("card-title-hub-signals")
        .role("button")
        .label("Open Performance & Link Graph Hub")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .px(4.0)
        .py(1.5)
        .radius(5.0)
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            s.open_hub_in_pane(pane, CrawlHub::Signals, None, OpenHint::Auto);
        })
        .child(calm_heading("TTFB & Link Signals", p));
    let signals_controls = table_ui::table_controls(
        "exp-ov-signals",
        "site-signals",
        "TTFB Latency Distribution",
        signals_sheet,
        ChartExportKind::LatencyHistogram,
        Vec::new(),
        vp.bento_icon_filter(),
        s,
        p,
    );
    let signals_chip = hub_drill_chip("card-open-hub-signals", "All", "Open Signals Hub", p)
        .on_press(move |s: &mut State| {
            s.open_hub_in_pane(pane, CrawlHub::Signals, None, OpenHint::Auto);
        });
    let header = if vp.bento_one_line()
        && !(signals_spec.has_user_controls() && vp.bento_icon_filter())
    {
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .justify_between()
            .child(title_btn.shrink().min_w(0.0))
            .child(
                row()
                    .gap(5.0)
                    .center_y()
                    .child(signals_controls)
                    .child(signals_chip),
            )
    } else {
        col()
            .w_full()
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .justify_between()
                    .child(title_btn)
                    .child(
                        text(format!(
                            "p50 {} · p95 {}ms",
                            report.latency_histogram.p50_ms, report.latency_histogram.p95_ms
                        ))
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea)),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .justify_between()
                    .child(signals_controls)
                    .child(signals_chip),
            )
    };

    card_col("telemetry-speed-card", s.dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(if tight_v { 10.0 } else { vp.card_pad() })
        .gap(if tight_v { 5.0 } else { 6.0 })
        .child(header)
        .child(vscroll_keyed(
            speed_body.grow(1.0).shrink().min_h(0.0),
            pane_scroll_key("corridors-list-scroll", pane),
            p,
        ))
}

/// Level 1 Structural Route: Template Cutaway (Up-level Path + Inbound Corridors + Anomaly Buckets + Sample Pages).
pub fn template_cutaway_pane(
    s: &State,
    tpl: &TemplateColumn,
    route: &WorkspaceRoute,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
) -> El {
    let inbound: Vec<_> = s
        .sounding
        .corridors
        .iter()
        .filter(|c| c.to_template == tpl.id)
        .collect();

    let dark = s.dark;
    let pad = vp.card_pad();
    let inbound_links: usize = inbound.iter().map(|c| c.link_count).sum();
    let mut inbound_col = card_col("cutaway-inbound", dark, p)
        .w_full()
        .padding(pad)
        .gap(6.0)
        .child(cutaway_card_head(
            "Inbound Link Corridors",
            if inbound.is_empty() {
                String::new()
            } else {
                count_noun(inbound_links, "link")
            },
            p,
        ));

    if inbound.is_empty() {
        inbound_col = inbound_col.child(
            text("Direct entry or sitemap-only discovery (no cross-template inbound links recorded).")
                .font(TY_LABEL)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        );
    } else {
        let mut rows = col().w_full();
        for (idx, cor) in inbound.iter().enumerate() {
            let from_tid = cor.from_template.clone();
            if idx > 0 {
                rows = rows.child(list_rule(p));
            }
            rows = rows.child(
                cutaway_row(format!("in-cor-{idx}"), p)
                    .label(format!("Inspect source template {}", cor.from_template))
                    .on_press(move |s: &mut State| {
                        s.open_template_in_pane(pane, from_tid.clone(), OpenHint::Auto);
                    })
                    .child(
                        text(cor.from_template.clone())
                            .font(TY_MONO)
                            .color(rgba(p.ink))
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        text(cor.sample_anchor.clone())
                            .font(TY_LABEL)
                            .color(rgba(p.muted))
                            .w(0.0)
                            .grow(1.3)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        text(count_noun(cor.link_count, "link"))
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink2))
                            .w(62.0),
                    )
                    .child(icon_arrow_right(10.0, rgba(p.sea))),
            );
        }
        inbound_col = inbound_col.child(rows);
    }

    let mut buckets_col = card_col("cutaway-buckets", dark, p)
        .w_full()
        .padding(pad)
        .gap(6.0)
        .child(cutaway_card_head(
            "Anomaly Buckets",
            "Select a row to list its URLs".to_owned(),
            p,
        ));

    let mut bucket_rows = col().w_full();
    if tpl.anomaly_buckets.is_empty() {
        bucket_rows = bucket_rows.child(
            row()
                .w_full()
                .min_h(34.0)
                .px(6.0)
                .gap(8.0)
                .center_y()
                .child(icon_check(11.0, rgba(p.good)))
                .child(
                    text("All pages in this template passed technical checks.")
                        .font(TY_LABEL)
                        .color(rgba(p.good)),
                ),
        );
    }
    for (idx, b) in tpl.anomaly_buckets.iter().enumerate() {
        let (fg, bg) = match b.severity {
            IssueSeverity::Critical => (p.coral, p.coral_soft),
            IssueSeverity::Warning => (p.warn, p.warn_soft),
            IssueSeverity::Info => (p.sea, p.sea_soft),
        };
        let tid = tpl.id.clone();
        let code = b.code.clone();
        if idx > 0 {
            bucket_rows = bucket_rows.child(list_rule(p));
        }
        bucket_rows = bucket_rows.child(
            cutaway_row(format!("bucket-{idx}"), p)
                .label(b.label.as_str())
                .on_press(move |s: &mut State| {
                    s.open_scoped_ledger(Some(tid.clone()), Some(code.clone()));
                })
                .child(el().size(8.0, 8.0).radius(4.0).fill(rgba(fg)))
                .child(
                    col()
                        .gap(1.0)
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text(b.label.clone()).font(TY_LABEL).color(rgba(p.ink)).truncate())
                        .child(
                            text(b.code.clone())
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted))
                                .truncate(),
                        ),
                )
                .child(
                    text(format!("{:.0}%", b.pct_of_template))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                )
                .child(small_tag(count_noun(b.count, "URL"), fg, bg))
                .child(icon_arrow_right(10.0, rgba(p.sea))),
        );
    }

    let healthy_count = tpl
        .total_pages
        .saturating_sub(tpl.critical_pages + tpl.warning_pages);
    let tid_all = tpl.id.clone();
    bucket_rows = bucket_rows.child(list_rule(p)).child(
        cutaway_row("bucket-all-tpl", p)
            .label("All template URLs")
            .on_press(move |s: &mut State| {
                s.open_scoped_ledger(Some(tid_all.clone()), None);
            })
            .child(
                text(format!("All {} in {}", count_noun(tpl.total_pages, "URL"), tpl.label))
                    .font(TY_LABEL)
                    .color(rgba(p.sea))
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                text(format!("{healthy_count} clean"))
                    .font(TY_MONO_SM)
                    .color(rgba(if healthy_count == 0 { p.muted } else { p.good })),
            )
            .child(icon_arrow_right(10.0, rgba(p.sea))),
    );
    buckets_col = buckets_col.child(bucket_rows);

    let content_card = s
        .template_blueprints
        .get(&tpl.id)
        .filter(|bp| bp.analyzed_pages > 0)
        .map(|bp| template_content_blueprint_card(s, bp, pane, p, vp));
    let schema_card = s
        .template_schema_blueprints
        .get(&tpl.id)
        .filter(|sbp| sbp.pages_analyzed > 0)
        .map(|sbp| template_schema_blueprint_card(s, sbp, pane, p, vp));

    // Representative Pages in Template: direct drill-down from Level 1 (Template) -> Level 2 (Page Detail)
    let samples_card = (!tpl.sample_pages.is_empty()).then(|| {
        let mut rows = col().w_full();
        for (idx, sp) in tpl.sample_pages.iter().take(8).enumerate() {
            let pid = sp.page_id;
            let short = short_url_path(&sp.url);
            if idx > 0 {
                rows = rows.child(list_rule(p));
            }
            rows = rows.child(
                cutaway_row(format!("tpl-sample-{idx}"), p)
                    .label(format!("Inspect page {short}"))
                    .on_press(move |s: &mut State| s.open_page_in_pane(pane, pid, OpenHint::Auto))
                    .child(status_badge(sp.status_code, sp.redirect_hops, p))
                    .child(
                        text(short)
                            .font(TY_MONO)
                            .color(rgba(p.ink))
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        text(format!(
                            "D{} · {}ms · {}w",
                            sp.depth, sp.response_time_ms, sp.word_count
                        ))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                    )
                    .child(icon_arrow_right(10.0, rgba(p.sea))),
            );
        }
        card_col("cutaway-sample-pages", dark, p)
            .w_full()
            .padding(pad)
            .gap(6.0)
            .child(cutaway_card_head(
                "Representative Pages",
                count_noun(tpl.sample_pages.len(), "sample"),
                p,
            ))
            .child(rows)
    });

    let weir_pat = tpl.weir_pattern.clone();
    let first_sample_pid = tpl.sample_pages.first().map(|sp| sp.page_id);
    let mut right_actions = row().gap(6.0).center_y();
    if !s.workspace.is_split()
        && let Some(spid) = first_sample_pid
        && vp.width >= 820.0
    {
        right_actions = right_actions.child(
            icon_action_button("cutaway-open-split", |c| icon_split(12.0, c), "Master-Detail", false, p)
                .h(24.0)
                .px(9.0)
                .on_press(move |s: &mut State| s.open_page_in_pane(pane, spid, OpenHint::InSplit)),
        );
    }
    right_actions = right_actions
        .child(export_ui::report_export_button(
            "cutaway-export-report",
            if vp.is_compact() { "Report" } else { "Export Report" },
            Some(ReportTarget::Template {
                template_id: tpl.id.clone(),
            }),
            p,
        ))
        .child(
            action_button("cutaway-weir", if vp.is_compact() { "Exclude" } else { "Exclude (Weir)" }, false, p)
                .h(24.0)
                .px(9.0)
                .on_press(move |s: &mut State| s.drop_weir(weir_pat.clone())),
        );

    let path_bar = panels::structural_path_bar(s, route, None, pane, p, vp, right_actions);

    let issue_cell = if tpl.critical_pages > 0 {
        (tpl.critical_pages, format!("critical · {} warnings", tpl.warning_pages), Some(p.coral))
    } else if tpl.warning_pages > 0 {
        (tpl.warning_pages, "warnings · 0 critical".to_owned(), Some(p.warn))
    } else {
        (0, "critical or warnings".to_owned(), None)
    };
    let summary_strip = hub_strip(
        "cutaway-summary-hero",
        [
            strip_cell(
                "cutaway-kpi-template",
                "TEMPLATE",
                tpl.label.clone(),
                format!(
                    "{} · {:.0}% of site",
                    count_noun(tpl.total_pages, "URL"),
                    tpl.share_of_site * 100.0
                ),
                None,
                p,
            ),
            strip_cell(
                "cutaway-kpi-depth",
                "AVG CLICK DEPTH",
                format!("D{:.1}", tpl.avg_depth),
                format!("{} unlinked", tpl.unlinked_pages),
                None,
                p,
            ),
            strip_cell(
                "cutaway-kpi-ttfb",
                "AVG TTFB",
                format!("{}ms", tpl.avg_response_ms),
                format!("{}w avg words", tpl.avg_word_count),
                (tpl.avg_response_ms >= 400).then_some(p.warn),
                p,
            ),
            strip_cell(
                "cutaway-kpi-issues",
                "PAGES WITH ISSUES",
                issue_cell.0.to_string(),
                issue_cell.1,
                issue_cell.2,
                p,
            ),
        ],
        vp,
        dark,
        p,
    );

    if vp.is_stacked() {
        let mut body = col()
            .key("template-cutaway-pane")
            .w_full()
            .gap(vp.gap())
            .child(buckets_col);
        for card in [content_card, schema_card].into_iter().flatten() {
            body = body.child(card);
        }
        body = body.child(inbound_col);
        if let Some(card) = samples_card {
            body = body.child(card);
        }
        return vscroll_keyed(
            col()
                .w_full()
                .pr(6.0)
                .pb(6.0)
                .gap(vp.gap())
                .child(path_bar)
                .child(summary_strip)
                .child(body)
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0),
            pane_scroll_key("template-cutaway-scroll", pane),
            p,
        );
    }

    // Checks on the left, content and links on the right. Without schema data the corridors
    // move left, so neither column runs empty.
    let mut checks_col = col().w_full().pr(4.0).gap(vp.gap()).child(buckets_col);
    let mut content_col = col().w_full().pr(4.0).gap(vp.gap());
    if let Some(card) = content_card {
        content_col = content_col.child(card);
    }
    if let Some(card) = schema_card {
        checks_col = checks_col.child(card);
        content_col = content_col.child(inbound_col);
    } else {
        checks_col = checks_col.child(inbound_col);
    }
    if let Some(card) = samples_card {
        content_col = content_col.child(card);
    }

    col()
        .key("template-cutaway-shell")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(vp.gap())
        .child(path_bar)
        .child(summary_strip)
        .child(
            row()
                .key("template-cutaway-pane")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .gap(vp.gap())
                .child(
                    vscroll_keyed(
                        checks_col.h_full().min_h(0.0),
                        pane_scroll_key("cutaway-buckets-scroll", pane),
                        p,
                    )
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    vscroll_keyed(
                        content_col.h_full().min_h(0.0),
                        pane_scroll_key("cutaway-content-scroll", pane),
                        p,
                    )
                    .w(0.0)
                    .grow(1.12)
                    .min_w(0.0),
                ),
        )
}

/// Card heading with one quiet mono note on the right.
fn cutaway_card_head(title: &'static str, note: String, p: InkwakePalette) -> El {
    row()
        .w_full()
        .h(22.0)
        .gap(8.0)
        .center_y()
        .child(calm_heading(title, p))
        .child(text(note).font(TY_MONO_SM).color(rgba(p.muted)))
}

/// Pressable list row shared by the cutaway cards. Rows are split by hairlines, not boxes.
fn cutaway_row(key: impl Into<String>, p: InkwakePalette) -> El {
    row()
        .key(key.into())
        .role("button")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .min_h(31.0)
        .px(6.0)
        .py(4.0)
        .gap(9.0)
        .center_y()
        .radius(6.0)
        .hover_fill(rgba(p.sea_soft))
}

fn count_noun(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// Calm Tier-2 cross-page Template Content Blueprint card inside Template Cutaway.
fn template_content_blueprint_card(
    s: &State,
    bp: &TemplateContentBlueprint,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let summary_txt = format!(
        "{} analyzed · median {}w · {}% body · Flesch {:.0}",
        bp.analyzed_pages, bp.median_body_words, bp.median_signal_ratio_pct, bp.median_flesch
    );
    let summary_fg = if bp.median_signal_ratio_pct < 40 {
        rgba(p.warn)
    } else {
        rgba(p.muted)
    };

    let bp_title = format!("Content Blueprint · {}", bp.template_id);
    let bp_sheet = Arc::new(sheet_template_content_blueprint(bp));
    let bp_spec = s.table_view_spec("cutaway-content-bp");
    let bp_filtered = apply_table_view(&bp_sheet, bp_spec);

    let export_bar = table_ui::table_controls(
        "exp-tpl-content",
        "cutaway-content-bp",
        bp_title.clone(),
        bp_sheet.clone(),
        ChartExportKind::TemplateContentBlueprint {
            template_id: bp.template_id.clone(),
        },
        Vec::new(),
        vp.is_side_by_side() || vp.is_compact(),
        s,
        p,
    );

    let header = col()
        .w_full()
        .gap(3.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(calm_heading("Content Blueprint", p))
                .child(export_bar),
        )
        .child(
            text(summary_txt)
                .font(TY_MONO_SM)
                .color(summary_fg)
                .w_full()
                .wrap(),
        );

    let mut card = card_col("cutaway-content-blueprint", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(header);

    if !bp.consensus_headings.is_empty() {
        let mut skeleton = col()
            .key("bp-consensus-list")
            .w_full()
            .gap(6.0)
            .child(
                text("CONSENSUS H2 SKELETON · PAGES WITH THE SECTION, AVG WORDS")
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted))
                    .truncate(),
            );

        if let Some(strip) = table_ui::active_filters_strip(
            "exp-tpl-content",
            "cutaway-content-bp",
            bp_title,
            bp_sheet,
            bp_filtered.total_rows,
            bp_filtered.matching_rows,
            s,
            p,
        ) {
            skeleton = skeleton.child(strip);
        }

        if bp_filtered.matching_row_indices.is_empty() {
            skeleton = skeleton.child(
                el().key("bp-consensus-filtered-empty")
                    .w_full()
                    .padding(10.0)
                    .radius(6.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("No consensus sections match the active filters.")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            );
        } else {
            let bar_fill = rgba(p.sea);
            let row_limit = if bp_spec.has_user_controls() { 50 } else { 8 };
            for (display_idx, &h_idx) in bp_filtered
                .matching_row_indices
                .iter()
                .take(row_limit)
                .enumerate()
            {
                let Some(ch) = bp.consensus_headings.get(h_idx) else {
                    continue;
                };
                let pct_clamped = ch.coverage_pct.min(100);
                let frac = (f32::from(pct_clamped) / 100.0).clamp(0.04, 1.0);
                let lvl_tag = if ch.level == 0 {
                    "LEAD".to_owned()
                } else {
                    format!("H{}", ch.level)
                };

                let mut bar_row = row()
                    .key(format!("bp-consensus-{display_idx}"))
                    .w_full()
                    .px(6.0)
                    .min_h(20.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(lvl_tag)
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .w(if ch.level == 0 { 30.0 } else { 16.0 }),
                    )
                    .child(
                        text(ch.display_heading.clone())
                            .font(TY_LABEL)
                            .color(rgba(p.ink))
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        row()
                            .w(0.0)
                            .grow(if vp.is_compact() { 0.5 } else { 1.0 })
                            .h(6.0)
                            .radius(3.0)
                            .fill(with_alpha(p.line_soft, 0.35))
                            .child(el().grow(frac).h_full().radius(3.0).fill(bar_fill))
                            .child(el().grow((1.0 - frac).max(0.0)).h_full()),
                    )
                    .child(
                        text(format!("{pct_clamped}%"))
                            .font(TY_MONO_SM)
                            .color(rgba(p.ink2))
                            .w(32.0),
                    );
                if !vp.is_compact() {
                    bar_row = bar_row.child(
                        text(format!("{}/{}", ch.present_pages, ch.total_pages))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .w(48.0),
                    );
                }
                bar_row = bar_row.child(
                    text(format!("{}w", ch.avg_words))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .w(36.0),
                );

                skeleton = skeleton.child(bar_row);
            }
        }

        card = card.child(skeleton);
    }

    if !bp.outliers.is_empty() {
        let co_title = format!("Content Outliers · {}", bp.template_id);
        let co_sheet = Arc::new(sheet_template_content_outliers(bp));
        let co_spec = s.table_view_spec("cutaway-content-outliers");
        let co_filtered = apply_table_view(&co_sheet, co_spec);

        let co_controls = table_ui::table_controls(
            "exp-cutaway-content-outliers",
            "cutaway-content-outliers",
            co_title.clone(),
            co_sheet.clone(),
            ChartExportKind::TemplateContentOutliers {
                template_id: bp.template_id.clone(),
            },
            Vec::new(),
            vp.is_side_by_side() || vp.is_compact(),
            s,
            p,
        );

        let mut outliers_col = col()
            .key("bp-outliers-list")
            .w_full()
            .pt(2.0)
            .gap(5.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(
                        text("OUTLIER PAGES MISSING SECTIONS")
                            .font(TY_EYEBROW)
                            .color(rgba(p.muted))
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(co_controls),
            );

        if let Some(strip) = table_ui::active_filters_strip(
            "exp-cutaway-content-outliers",
            "cutaway-content-outliers",
            co_title,
            co_sheet,
            co_filtered.total_rows,
            co_filtered.matching_rows,
            s,
            p,
        ) {
            outliers_col = outliers_col.child(strip);
        }

        if co_filtered.matching_row_indices.is_empty() {
            outliers_col = outliers_col.child(
                el().key("bp-outliers-filtered-empty")
                    .w_full()
                    .padding(10.0)
                    .radius(6.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("No outlier pages match the active filters.")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            );
        } else {
            let row_limit = if co_spec.has_user_controls() { 50 } else { 5 };
            for (display_idx, &o_idx) in co_filtered
                .matching_row_indices
                .iter()
                .take(row_limit)
                .enumerate()
            {
                let Some(outlier) = bp.outliers.get(o_idx) else {
                    continue;
                };
                let pid = outlier.page_id;
                let short = short_url_path(&outlier.url);
                let missing_label = if outlier.missing_headings.is_empty() {
                    "Thin body copy".to_owned()
                } else {
                    format!("Missing: {}", outlier.missing_headings.join(", "))
                };

                if display_idx > 0 {
                    outliers_col = outliers_col.child(list_rule(p));
                }
                outliers_col = outliers_col.child(
                    cutaway_row(format!("bp-outlier-{display_idx}"), p)
                        .label(format!("Inspect outlier page {short}"))
                        .on_press(move |s: &mut State| {
                            s.open_page_in_pane(pane, pid, OpenHint::Auto);
                        })
                        .child(
                            col()
                                .gap(1.0)
                                .w(0.0)
                                .grow(1.0)
                                .min_w(0.0)
                                .child(text(short).font(TY_MONO).color(rgba(p.ink)).truncate())
                                .child(
                                    text(missing_label)
                                        .font(TY_LABEL)
                                        .color(rgba(p.warn))
                                        .truncate(),
                                ),
                        )
                        .child(
                            text(format!("{}w", outlier.body_words))
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted)),
                        )
                        .child(icon_arrow_right(10.0, rgba(p.sea))),
                );
            }
        }

        card = card.child(outliers_col);
    }

    card
}

/// Calm Tier-2 cross-page Template Schema & Rich Coverage card inside Template Cutaway.
fn template_schema_blueprint_card(
    s: &State,
    sbp: &TemplateSchemaBlueprint,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    let analyzed = sbp.pages_analyzed.max(1);
    let schema_pct = ((sbp.pages_with_schema as f32 / analyzed as f32) * 100.0).round() as u32;
    let og_pct = ((sbp.pages_with_og_card as f32 / analyzed as f32) * 100.0).round() as u32;

    let health_fg = if sbp.avg_health_score >= 80 {
        rgba(p.good)
    } else if sbp.avg_health_score >= 55 {
        rgba(p.warn)
    } else {
        rgba(p.coral)
    };

    let summary_txt = format!(
        "{}/{} with schema ({schema_pct}%) · OG {}/{} ({og_pct}%)",
        sbp.pages_with_schema,
        sbp.pages_analyzed,
        sbp.pages_with_og_card,
        sbp.pages_analyzed
    );

    let sbp_title = format!("Schema Blueprint · {}", sbp.template_id);
    let sbp_sheet = Arc::new(sheet_template_schema_blueprint(sbp));
    let sbp_spec = s.table_view_spec("cutaway-schema-bp");
    let sbp_filtered = apply_table_view(&sbp_sheet, sbp_spec);

    let mut right_badges = row().gap(6.0).center_y();
    if sbp.pages_with_syntax_errors > 0 {
        right_badges = right_badges.child(
            el().key("sbp-syntax-err-pill")
                .px(7.0)
                .py(2.0)
                .radius(4.5)
                .fill(rgba(p.coral_soft))
                .border(1.0, with_alpha(p.coral, 0.60))
                .child(
                    text(format!("{} syntax err", sbp.pages_with_syntax_errors))
                        .font(TY_MONO_SM)
                        .color(rgba(p.coral)),
                ),
        );
    }
    right_badges = right_badges
        .child(
            text(format!("{}/100 avg", sbp.avg_health_score))
                .font(TY_MONO_SM)
                .color(health_fg),
        )
        .child(table_ui::table_controls(
            "exp-tpl-schema",
            "cutaway-schema-bp",
            sbp_title.clone(),
            sbp_sheet.clone(),
            ChartExportKind::TemplateSchemaBlueprint {
                template_id: sbp.template_id.clone(),
            },
            Vec::new(),
            vp.is_side_by_side() || vp.is_compact(),
            s,
            p,
        ));

    let header = if vp.is_compact() {
        col()
            .w_full()
            .gap(4.0)
            .child(calm_heading("Schema & Rich Coverage", p))
            .child(right_badges)
            .child(
                text(summary_txt)
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted))
                    .w_full()
                    .wrap(),
            )
    } else {
        col()
            .w_full()
            .gap(3.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(calm_heading("Schema & Rich Coverage", p))
                    .child(right_badges),
            )
            .child(
                text(summary_txt)
                    .font(TY_MONO_SM)
                    .color(rgba(p.muted))
                    .w_full()
                    .truncate(),
            )
    };

    let mut card = card_col("cutaway-schema-blueprint", s.dark, p)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(header);

    if !sbp.type_coverage.is_empty() {
        let mut types_col = col()
            .key("sbp-type-coverage-list")
            .w_full()
            .gap(6.0)
            .child(
                text("DETECTED SCHEMA TYPES")
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted)),
            );

        if let Some(strip) = table_ui::active_filters_strip(
            "exp-tpl-schema",
            "cutaway-schema-bp",
            sbp_title,
            sbp_sheet,
            sbp_filtered.total_rows,
            sbp_filtered.matching_rows,
            s,
            p,
        ) {
            types_col = types_col.child(strip);
        }

        if sbp_filtered.matching_row_indices.is_empty() {
            types_col = types_col.child(
                el().key("sbp-types-filtered-empty")
                    .w_full()
                    .padding(10.0)
                    .radius(6.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("No schema types match the active filters.")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            );
        } else {
            let row_limit = if sbp_spec.has_user_controls() { 50 } else { 8 };
            for (display_idx, &tc_idx) in sbp_filtered
                .matching_row_indices
                .iter()
                .take(row_limit)
                .enumerate()
            {
                let Some(tc) = sbp.type_coverage.get(tc_idx) else {
                    continue;
                };
                let frac = (tc.pages_present as f32 / analyzed as f32).clamp(0.04, 1.0);
                let bar_color = if tc.pages_eligible > 0 && tc.pages_eligible >= tc.pages_present {
                    rgba(p.good)
                } else {
                    rgba(p.sea)
                };

                let mut stats_parts = vec![format!("{}/{}", tc.pages_present, sbp.pages_analyzed)];
                if tc.pages_eligible > 0 {
                    stats_parts.push(format!("{} eligible", tc.pages_eligible));
                }
                let mut stats = row()
                    .w(0.0)
                    .grow(1.35)
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(stats_parts.join(" · "))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted))
                            .shrink()
                            .truncate(),
                    );
                if tc.pages_with_errors > 0 {
                    stats = stats.child(
                        text(count_noun(tc.pages_with_errors, "error"))
                            .font(TY_MONO_SM)
                            .color(rgba(p.coral)),
                    );
                }

                let bar_row = row()
                    .key(format!("sbp-type-{display_idx}"))
                    .w_full()
                    .px(6.0)
                    .min_h(20.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(tc.schema_type.clone())
                            .font(TY_MONO)
                            .color(rgba(p.ink))
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        row()
                            .w(0.0)
                            .grow(0.6)
                            .h(6.0)
                            .radius(3.0)
                            .fill(with_alpha(p.line_soft, 0.35))
                            .child(el().grow(frac).h_full().radius(3.0).fill(bar_color))
                            .child(el().grow((1.0 - frac).max(0.0)).h_full()),
                    )
                    .child(stats);

                types_col = types_col.child(bar_row);
            }
        }

        card = card.child(types_col);
    }

    if !sbp.common_missing_fields.is_empty() {
        let chips_per_row = if vp.width >= 1280.0 { 4 } else { 3 };
        let mut missing_col = col()
            .key("sbp-missing-fields")
            .w_full()
            .gap(5.0)
            .child(
                text("COMMON MISSING FIELDS")
                    .font(TY_EYEBROW)
                    .color(rgba(p.muted)),
            );

        let top_missing: Vec<&(String, usize)> = sbp.common_missing_fields.iter().take(8).collect();
        for (ridx, chunk) in top_missing.chunks(chips_per_row).enumerate() {
            let mut r = row()
                .key(format!("sbp-missing-row-{ridx}"))
                .w_full()
                .gap(5.0)
                .center_y();
            for (cidx, (field, count)) in chunk.iter().enumerate() {
                r = r.child(
                    el().key(format!("sbp-missing-{ridx}-{cidx}"))
                        .px(7.0)
                        .py(2.5)
                        .radius(4.5)
                        .fill(rgba(p.warn_soft))
                        .border(1.0, with_alpha(p.warn, 0.50))
                        .child(
                            text(format!("{field} x{count}"))
                                .font(TY_MONO_SM)
                                .color(rgba(p.warn))
                                .truncate(),
                        ),
                );
            }
            r = r.child(spacer());
            missing_col = missing_col.child(r);
        }

        card = card.child(missing_col);
    }

    if !sbp.outliers.is_empty() {
        let so_title = format!("Schema Outliers · {}", sbp.template_id);
        let so_sheet = Arc::new(sheet_template_schema_outliers(sbp));
        let so_spec = s.table_view_spec("cutaway-schema-outliers");
        let so_filtered = apply_table_view(&so_sheet, so_spec);

        let so_controls = table_ui::table_controls(
            "exp-cutaway-schema-outliers",
            "cutaway-schema-outliers",
            so_title.clone(),
            so_sheet.clone(),
            ChartExportKind::TemplateSchemaOutliers {
                template_id: sbp.template_id.clone(),
            },
            Vec::new(),
            vp.is_side_by_side() || vp.is_compact(),
            s,
            p,
        );

        let mut outliers_col = col()
            .key("sbp-outliers-list")
            .w_full()
            .pt(2.0)
            .gap(5.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(
                        text("SCHEMA OUTLIERS")
                            .font(TY_EYEBROW)
                            .color(rgba(p.muted))
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(so_controls),
            );

        if let Some(strip) = table_ui::active_filters_strip(
            "exp-cutaway-schema-outliers",
            "cutaway-schema-outliers",
            so_title,
            so_sheet,
            so_filtered.total_rows,
            so_filtered.matching_rows,
            s,
            p,
        ) {
            outliers_col = outliers_col.child(strip);
        }

        if so_filtered.matching_row_indices.is_empty() {
            outliers_col = outliers_col.child(
                el().key("sbp-outliers-filtered-empty")
                    .w_full()
                    .padding(10.0)
                    .radius(6.0)
                    .fill(rgba(p.sunk))
                    .child(
                        text("No schema outliers match the active filters.")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            );
        } else {
            let row_limit = if so_spec.has_user_controls() { 50 } else { 6 };
            for (display_idx, &o_idx) in so_filtered
                .matching_row_indices
                .iter()
                .take(row_limit)
                .enumerate()
            {
                let Some(outlier) = sbp.outliers.get(o_idx) else {
                    continue;
                };
                let pid = outlier.page_id;
                let short = short_url_path(&outlier.url);
                let is_severe = outlier.health_score < 55
                    || outlier.reason.to_ascii_lowercase().contains("syntax");
                let tone = if is_severe { p.coral } else { p.warn };

                if display_idx > 0 {
                    outliers_col = outliers_col.child(list_rule(p));
                }
                outliers_col = outliers_col.child(
                    cutaway_row(format!("sbp-outlier-{display_idx}"), p)
                        .label(format!("Inspect schema outlier {short}"))
                        .on_press(move |s: &mut State| {
                            s.open_page_section_in_pane(pane, pid, PageSection::Schema, OpenHint::Auto);
                        })
                        .child(
                            col()
                                .gap(1.0)
                                .w(0.0)
                                .grow(1.0)
                                .min_w(0.0)
                                .child(text(short).font(TY_MONO).color(rgba(p.ink)).truncate())
                                .child(
                                    text(outlier.reason.clone())
                                        .font(TY_LABEL)
                                        .color(rgba(tone))
                                        .truncate(),
                                ),
                        )
                        .child(
                            text(format!("{}/100", outlier.health_score))
                                .font(TY_MONO_SM)
                                .color(rgba(tone)),
                        )
                        .child(icon_arrow_right(10.0, rgba(p.sea))),
                );
            }
        }

        card = card.child(outliers_col);
    }

    card
}

/// Fallback view when a structural template route is missing from the active crawl run.
pub fn template_missing_pane(
    s: &State,
    label: &str,
    route: &WorkspaceRoute,
    dark: bool,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
) -> El {
    let path_bar = panels::structural_path_bar(s, route, None, pane, p, vp, el().size(1.0, 1.0));
    col()
        .key("template-missing-shell")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(vp.gap())
        .child(path_bar)
        .child(
            card_col("template-cutaway-pane", dark, p)
                .w_full()
                .grow(1.0)
                .padding(24.0)
                .center()
                .gap(10.0)
                .child(
                    text(format!("No pages matched '{label}' in this crawl run."))
                        .font(TY_CARD_TITLE)
                        .color(rgba(p.ink)),
                )
                .child(
                    icon_action_button("missing-go-up", |c| icon_arrow_up(12.0, c), "Up to Overview", true, p)
                        .on_press(move |s: &mut State| s.go_up_in_pane(pane)),
                ),
        )
}
