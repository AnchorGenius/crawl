use std::borrow::Cow;

use crawl_app_api::{
    CloudConnectionState, CrawlPreset, InkwakePalette, IssueSeverity, PageRow, Rgba8, RootCause,
    SortColumn, VerdictTone,
};
use rune::tok::{radius, type_};
use rune::{
    Color, Cursor, El, GrowthSpec, ScrollSpec, TextEdit, col, el, row, spacer, text, text_input,
};

use crate::theme::{
    LayoutTier, TY_BODY, TY_BRAND, TY_CARD_TITLE, TY_EYEBROW, TY_HERO, TY_LABEL, TY_MONO_SM,
    ViewportLayout, action_button, brand_emblem_tile, card_col, contract_meter, cta_shadow_color,
    glint_dot, hard_shadow, health_ring_gauge, ink_shadow_color, kpi_tile_col, pill, rgba,
    screentone_shape, section_heading, status_badge, verdict_tone_colors, with_alpha,
};
use crate::{OpticalLens, State, UnlockIntent};

/// Full-bleed AnchorGenius Inkwake Dark-Navy Brand Topbar (adapts cleanly from 1 row to 2 rows).
pub fn top_brand_bar(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let nav_bg = if s.dark {
        Rgba8::rgb(0x03, 0x0C, 0x16)
    } else {
        Rgba8::rgb(0x0B, 0x1F, 0x3A)
    };
    let cream = Rgba8::rgb(0xF7, 0xF4, 0xEC);
    let navy = Rgba8::rgb(0x0B, 0x1F, 0x3A);
    let sea_light = Rgba8::rgb(0x7F, 0xA8, 0xC9);
    let btn_border = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 0.28,
    };
    let btn_hover = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 0.14,
    };

    let nav_ctrl_btn = |key: &'static str, lbl: &str| {
        el().key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(30.0)
            .px(if vp.is_compact() { 9.0 } else { 11.0 })
            .center()
            .radius(8.0)
            .border(1.5, btn_border)
            .hover_fill(btn_hover)
            .child(text(lbl).font(TY_LABEL).color(rgba(cream)))
    };

    let (cloud_label, cloud_bg, cloud_border, cloud_fg) = match s.app.cloud_state() {
        CloudConnectionState::OfflineOss => (
            if s.sync_in_progress {
                "Syncing...".to_owned()
            } else if vp.is_compact() {
                "Cloud".to_owned()
            } else {
                "Cloud Sync".to_owned()
            },
            with_alpha(p.gold, 0.20),
            rgba(p.gold),
            rgba(p.gold),
        ),
        CloudConnectionState::Connected {
            org_slug,
            plan_tier,
        } => (
            if vp.is_compact() {
                format!("Cloud: {org_slug}")
            } else {
                format!("Cloud: {org_slug} ({plan_tier})")
            },
            with_alpha(Rgba8::rgb(0x7F, 0xDC, 0xA8), 0.18),
            rgba(Rgba8::rgb(0x7F, 0xDC, 0xA8)),
            rgba(Rgba8::rgb(0x7F, 0xDC, 0xA8)),
        ),
    };

    let show_crawl_pill = vp.width >= 1020.0 || vp.width < 900.0;
    let mut brand_wordmark = row()
        .gap(9.0)
        .center_y()
        .child(brand_emblem_tile(p))
        .child(
            row()
                .gap(0.0)
                .center_y()
                .child(text("Anchor").font(TY_BRAND).color(rgba(cream)))
                .child(text("Genius").font(TY_BRAND).color(rgba(p.gold))),
        );
    if show_crawl_pill && vp.width >= 520.0 {
        brand_wordmark = brand_wordmark.child(
            el().px(7.5)
                .py(2.5)
                .radius(999.0)
                .fill(with_alpha(p.gold, 0.20))
                .border(1.0, with_alpha(p.gold, 0.55))
                .child(text("CRAWL").font(TY_EYEBROW).color(rgba(p.gold))),
        );
    }

    let cta_bg = if s.running {
        rgba(p.coral)
    } else {
        rgba(p.gold)
    };
    let cta_fg = if s.running {
        rgba(cream)
    } else {
        rgba(navy)
    };

    let url_bar = text_input(&s.url_input, TY_BODY)
        .key("url-input")
        .label("Start URL")
        .placeholder("https://your-site.com", rgba(p.muted))
        .color(rgba(p.ink))
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(32.0)
        .px(11.0)
        .py(5.0)
        .radius(8.0)
        .fill(rgba(p.panel))
        .border(1.5, if s.dark { rgba(p.line) } else { rgba(navy) })
        .focus_border(rgba(p.gold))
        .on_edit(|s: &mut State| &mut s.url_input);

    let crawl_cta = el()
        .key("crawl-action")
        .role("button")
        .label(if s.running { "Stop Crawl" } else { "Start Crawl" })
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(32.0)
        .px(14.0)
        .center()
        .radius(8.0)
        .fill(cta_bg)
        .border(1.5, rgba(navy))
        .box_shadow(hard_shadow(2.0, 2.0, rgba(sea_light)))
        .hover_fill(cta_bg.brightness(1.08))
        .on_press(|s: &mut State| s.start_or_stop_crawl())
        .child(
            text(if s.running { "Stop Crawl" } else { "Start Crawl" })
                .font(TY_LABEL)
                .color(cta_fg),
        );

    let new_btn = nav_ctrl_btn(
        "new-crawl-btn",
        if s.cold_start_mode { "Overview" } else { "+ New" },
    )
    .on_press(|s: &mut State| {
        if s.active_run_id.is_some() {
            s.cold_start_mode = !s.cold_start_mode;
        }
    });

    let theme_btn = nav_ctrl_btn("theme-toggle", if s.dark { "Light" } else { "Dark" })
        .on_press(|s: &mut State| s.dark = !s.dark);

    let cloud_btn = el()
        .key("cloud-sync-btn")
        .role("button")
        .label(cloud_label.as_str())
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(30.0)
        .px(11.0)
        .center()
        .radius(999.0)
        .fill(cloud_bg)
        .border(1.5, cloud_border)
        .hover_fill(with_alpha(p.gold, 0.30))
        .on_press(|s: &mut State| s.open_connect_modal(UnlockIntent::General))
        .child(text(cloud_label).font(TY_LABEL).color(cloud_fg));

    let border_col = if s.dark { rgba(p.line) } else { rgba(p.gold) };

    if vp.width >= 900.0 {
        row()
            .key("top-bar")
            .w_full()
            .gap(10.0)
            .center_y()
            .px(14.0)
            .py(7.0)
            .fill(rgba(nav_bg))
            .border_sides([0.0, 0.0, 2.5, 0.0], border_col)
            .child(brand_wordmark)
            .child(url_bar)
            .child(crawl_cta)
            .child(new_btn)
            .child(theme_btn)
            .child(cloud_btn)
    } else {
        col()
            .key("top-bar")
            .w_full()
            .gap(8.0)
            .px(12.0)
            .py(8.0)
            .fill(rgba(nav_bg))
            .border_sides([0.0, 0.0, 2.5, 0.0], border_col)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(brand_wordmark)
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(new_btn)
                            .child(theme_btn)
                            .child(cloud_btn),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(url_bar)
                    .child(crawl_cta),
            )
    }
}

/// Prominent, welcoming Safe-Default Crawl Configuration Ribbon with tactile Inkwake speed pills.
pub fn crawl_config_ribbon(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let active_preset = s.crawl_config.matching_preset();
    let is_conservative = active_preset == Some(CrawlPreset::Conservative);
    let mode_badge_txt = match active_preset {
        Some(CrawlPreset::Conservative) => "SAFE DEFAULT",
        Some(CrawlPreset::Balanced) => "BALANCED",
        Some(CrawlPreset::Fast) => "FAST MODE",
        Some(CrawlPreset::Unlimited) => "UNLIMITED",
        None => "CUSTOM",
    };
    let accent_rgb = if is_conservative { p.good } else { p.sea };
    let accent_soft = if is_conservative { p.good_soft } else { p.sea_soft };

    let js_txt = if s.crawl_config.render_js {
        "Chrome JS ON"
    } else {
        "JS Off"
    };
    let robots_txt = if s.crawl_config.respect_robots {
        "robots.txt ON"
    } else {
        "robots.txt OFF"
    };
    let ribbon_detail = format!(
        "{:.1} req/s · {} workers · max {} pages · depth {} · {robots_txt} · {js_txt}",
        s.crawl_config.requests_per_second,
        s.crawl_config.concurrency,
        s.crawl_config.max_pages,
        s.crawl_config.max_depth
    );

    let mut left_side = row()
        .gap(9.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .child(
            el().px(8.0)
                .py(3.0)
                .radius(6.0)
                .fill(rgba(accent_soft))
                .border(1.0, rgba(accent_rgb))
                .child(
                    text(mode_badge_txt)
                        .font(TY_EYEBROW)
                        .color(rgba(accent_rgb)),
                ),
        )
        .child(
            text(ribbon_detail)
                .font(TY_MONO_SM)
                .color(rgba(p.ink))
                .grow(1.0)
                .shrink()
                .truncate(),
        );

    for (idx, pat) in s.crawl_config.exclude_patterns.iter().take(2).enumerate() {
        let pat_rm = pat.clone();
        left_side = left_side.child(
            el().key(format!("ribbon-weir-{idx}"))
                .role("button")
                .label(format!("Remove weir {pat}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(8.0)
                .py(2.0)
                .radius(999.0)
                .fill(rgba(p.warn_soft))
                .border(1.5, rgba(p.warn))
                .on_press(move |s: &mut State| s.remove_weir(&pat_rm))
                .child(
                    text(format!("Weir: {pat} x"))
                        .font(TY_MONO_SM)
                        .color(rgba(p.warn)),
                ),
        );
    }

    let quick_preset = |preset: CrawlPreset, lbl: &'static str| {
        let on = active_preset == Some(preset);
        let mut btn = el()
            .key(format!("ribbon-preset-{}", preset.short_label()))
            .role("button")
            .label(preset.label())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(24.0)
            .px(9.0)
            .center()
            .radius(6.0)
            .fill(if on {
                rgba(p.primary_bg)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.5,
                if on {
                    rgba(p.line)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(if on {
                rgba(p.primary_bg).brightness(1.1)
            } else {
                rgba(p.panel)
            })
            .on_press(move |s: &mut State| s.apply_preset(preset))
            .child(
                text(lbl).font(TY_LABEL).color(if on {
                    rgba(p.primary_fg)
                } else {
                    rgba(p.ink2)
                }),
            );
        if on {
            btn = btn.box_shadow(hard_shadow(2.0, 2.0, cta_shadow_color(s.dark, p)));
        }
        btn
    };

    let speed_controls = row()
        .gap(5.0)
        .center_y()
        .child(text("SPEED").font(TY_EYEBROW).color(rgba(p.muted)))
        .child(quick_preset(CrawlPreset::Conservative, "Safe"))
        .child(quick_preset(CrawlPreset::Balanced, "Balanced"))
        .child(quick_preset(CrawlPreset::Fast, "Fast"))
        .child(
            action_button("open-config-modal", "Configure...", false, p)
                .h(25.0)
                .px(10.0)
                .on_press(|s: &mut State| s.open_config_modal()),
        );

    if vp.width >= 920.0 {
        row()
            .key("crawl-config-ribbon")
            .w_full()
            .px(12.0)
            .py(6.0)
            .gap(10.0)
            .center_y()
            .justify_between()
            .radius(10.0)
            .fill(rgba(p.sunk))
            .border(1.5, rgba(p.line))
            .box_shadow(hard_shadow(2.0, 2.0, ink_shadow_color(s.dark, p)))
            .child(left_side)
            .child(speed_controls)
    } else {
        col()
            .key("crawl-config-ribbon")
            .w_full()
            .px(11.0)
            .py(7.0)
            .gap(7.0)
            .radius(10.0)
            .fill(rgba(p.sunk))
            .border(1.5, rgba(p.line))
            .box_shadow(hard_shadow(2.0, 2.0, ink_shadow_color(s.dark, p)))
            .child(left_side)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .child(speed_controls),
            )
    }
}

/// Executive 5-Card Site Health Scoreboard (5-across on Wide/Desktop; Hero + 4-col or 2x2 on Medium/Compact).
pub fn executive_scoreboard(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let v = &s.sounding.verdict;
    let lat = &s.sounding.latency_histogram;
    let (badge_bg, badge_fg, badge_txt) = verdict_tone_colors(v.tone, p);

    let tp = v.total_pages.max(1) as f32;
    let ok_pct = (v.status_2xx as f32 / tp) * 100.0;
    let weighted_depth: f32 = if v.total_pages > 0 {
        let sum: f32 = s
            .sounding
            .templates
            .iter()
            .map(|t| t.avg_depth * t.total_pages as f32)
            .sum();
        sum / v.total_pages as f32
    } else {
        0.0
    };

    let tone_dot = if s.dark {
        with_alpha(p.sea, 0.11)
    } else {
        with_alpha(p.ink, 0.065)
    };
    let kpi_h = if vp.is_side_by_side() { 88.0 } else { 80.0 };
    let health_card = kpi_tile_col("kpi-health-card", s.dark, p)
        .grow(if vp.is_side_by_side() { 1.85 } else { 1.0 })
        .shrink()
        .min_w(0.0)
        .min_h(kpi_h)
        .px(14.0)
        .py(10.0)
        .justify_center()
        .shape_with(move |size, _| screentone_shape(size, tone_dot, 8.0, 1.0))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(health_ring_gauge(v.health_score, v.tone, s.dark, p))
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .child(glint_dot(p))
                                .child(
                                    text("SITE HEALTH")
                                        .font(TY_EYEBROW)
                                        .color(rgba(p.ink2)),
                                )
                                .child(
                                    el().px(6.5)
                                        .py(1.5)
                                        .radius(5.0)
                                        .fill(badge_bg)
                                        .border(1.0, badge_fg)
                                        .child(
                                            text(badge_txt)
                                                .font(TY_EYEBROW)
                                                .color(badge_fg),
                                        ),
                                ),
                        )
                        .child(
                            text(v.headline.clone())
                                .font(TY_LABEL)
                                .color(rgba(p.ink))
                                .w_full()
                                .wrap(),
                        ),
                ),
        );

    let mut http_bar = row().w_full().h(4.0).radius(2.0).fill(rgba(p.sunk));
    if v.status_2xx > 0 {
        http_bar = http_bar.child(
            el().grow(v.status_2xx as f32 / tp)
                .h_full()
                .fill(rgba(p.good)),
        );
    }
    if v.status_3xx > 0 {
        http_bar = http_bar.child(
            el().grow(v.status_3xx as f32 / tp)
                .h_full()
                .fill(rgba(p.warn)),
        );
    }
    if v.status_4xx_5xx > 0 {
        http_bar = http_bar.child(
            el().grow(v.status_4xx_5xx as f32 / tp)
                .h_full()
                .fill(rgba(p.coral)),
        );
    }

    let pages_card = kpi_tile_col("kpi-pages-card", s.dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .min_h(kpi_h)
        .px(14.0)
        .py(10.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(
                    text("PAGES CRAWLED")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(format!("{ok_pct:.0}% 2xx"))
                        .font(TY_MONO_SM)
                        .color(if v.status_4xx_5xx > 0 {
                            rgba(p.coral)
                        } else {
                            rgba(p.good)
                        }),
                ),
        )
        .child(
            text(v.total_pages.to_string())
                .font(TY_HERO)
                .color(rgba(p.ink)),
        )
        .child(http_bar)
        .child(
            text(format!(
                "{} templates · {} err",
                v.total_templates, v.status_4xx_5xx
            ))
            .font(TY_MONO_SM)
            .color(rgba(p.muted))
            .truncate(),
        );

    let depth_card = kpi_tile_col("kpi-depth-card", s.dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .min_h(kpi_h)
        .px(14.0)
        .py(10.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(
                    text("AVG CLICK DEPTH")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(format!("{} unlinked", s.sounding.unlinked_total))
                        .font(TY_MONO_SM)
                        .color(if s.sounding.unlinked_total > 0 {
                            rgba(p.warn)
                        } else {
                            rgba(p.muted)
                        }),
                ),
        )
        .child(
            text(format!("D{weighted_depth:.1}"))
                .font(TY_HERO)
                .color(rgba(p.ink)),
        )
        .child(spacer())
        .child(
            text(format!("{} pages at D4+ deep", v.deep_d4_plus))
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .truncate(),
        );

    let speed_card = kpi_tile_col("kpi-speed-card", s.dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .min_h(kpi_h)
        .px(14.0)
        .py(10.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(
                    text("MEDIAN TTFB")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(format!("p95 {}ms", lat.p95_ms))
                        .font(TY_MONO_SM)
                        .color(rgba(p.sea)),
                ),
        )
        .child(
            text(format!("{}ms", lat.p50_ms))
                .font(TY_HERO)
                .color(rgba(p.ink)),
        )
        .child(spacer())
        .child(
            text(if v.slow_over_800ms > 0 {
                format!("{} slow pages (>800ms)", v.slow_over_800ms)
            } else {
                format!("avg {}ms · 0 slow", v.avg_response_ms)
            })
            .font(TY_MONO_SM)
            .color(if v.slow_over_800ms > 0 {
                rgba(p.warn)
            } else {
                rgba(p.muted)
            })
            .truncate(),
        );

    let cause_sub = if v.has_cloud_overlays && v.total_gsc_clicks > 0 {
        format!("{} GSC clicks/28d", v.total_gsc_clicks)
    } else if v.compressed_causes > 0 {
        format!("{} symptoms folded", v.total_symptoms)
    } else {
        "Zero technical faults".to_owned()
    };
    let causes_card = kpi_tile_col("kpi-causes-card", s.dark, p)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .min_h(kpi_h)
        .px(14.0)
        .py(10.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .justify_between()
                .child(
                    text("ROOT CAUSES")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(if v.compressed_causes == 1 {
                        "Folded"
                    } else {
                        "Ranked"
                    })
                    .font(TY_MONO_SM)
                    .color(rgba(p.sea)),
                ),
        )
        .child(
            text(v.compressed_causes.to_string())
                .font(TY_HERO)
                .color(if v.tone == VerdictTone::AtRisk {
                    rgba(p.coral)
                } else {
                    rgba(p.ink)
                }),
        )
        .child(spacer())
        .child(
            text(cause_sub)
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .truncate(),
        );

    if vp.is_side_by_side() {
        row()
            .key("verdict-strip")
            .w_full()
            .gap(vp.gap())
            .child(health_card)
            .child(pages_card)
            .child(depth_card)
            .child(speed_card)
            .child(causes_card)
    } else if vp.width >= 960.0 {
        col()
            .key("verdict-strip")
            .w_full()
            .gap(vp.gap())
            .child(health_card.w_full())
            .child(
                row()
                    .w_full()
                    .gap(vp.gap())
                    .child(pages_card)
                    .child(depth_card)
                    .child(speed_card)
                    .child(causes_card),
            )
    } else {
        col()
            .key("verdict-strip")
            .w_full()
            .gap(vp.gap())
            .child(health_card.w_full())
            .child(
                row()
                    .w_full()
                    .gap(vp.gap())
                    .child(pages_card)
                    .child(depth_card),
            )
            .child(
                row()
                    .w_full()
                    .gap(vp.gap())
                    .child(speed_card)
                    .child(causes_card),
            )
    }
}

/// Diagnostic Rail: Right column on Wide/Desktop; full-width 2-col desk on Medium; 1-col card on Compact.
pub fn verdict_proof_rail(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let cause_count = s.sounding.root_causes.len();
    let count_lbl = if cause_count == 1 {
        "1 cause".to_owned()
    } else {
        format!("{cause_count} causes")
    };

    let header = row()
        .key("rail-tabs")
        .w_full()
        .gap(6.0)
        .center_y()
        .justify_between()
        .child(section_heading("Root Causes & X-Ray", p))
        .child(
            el().px(7.0)
                .py(2.0)
                .radius(999.0)
                .fill(rgba(p.sunk))
                .border(1.0, with_alpha(p.line, 0.35))
                .child(text(count_lbl).font(TY_MONO_SM).color(rgba(p.ink2))),
        );

    let mut card = card_col("verdict-proof-rail", s.dark, p)
        .padding(vp.card_pad())
        .gap(10.0)
        .child(header)
        .child(causes_and_xray_body(s, p, vp));

    if vp.is_side_by_side() {
        card = card.w(vp.rail_width()).h_full().min_h(0.0);
    } else {
        card = card.w_full();
    }
    card
}

fn causes_and_xray_body(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let causes = &s.sounding.root_causes;
    let selected = s
        .selected_cause_id
        .as_deref()
        .and_then(|id| causes.iter().find(|c| c.id == id))
        .or_else(|| causes.first());

    let mut stack_col = col().key("cause-stack").w_full().gap(5.0);

    if causes.is_empty() {
        stack_col = stack_col.child(
            el().w_full()
                .padding(12.0)
                .radius(radius::SM)
                .fill(rgba(p.good_soft))
                .child(
                    text("Zero systemic issues found across all discovered templates.")
                        .font(type_::LABEL)
                        .color(rgba(p.good))
                        .w_full()
                        .wrap(),
                ),
        );
    } else {
        for cause in causes.iter().take(3) {
            let is_selected = selected.is_some_and(|sel| sel.id == cause.id);
            let is_gold_lead = cause.rank == 1 && cause.severity != IssueSeverity::Info;
            let cid = cause.id.clone();

            let (dot_color, card_bg, card_border) = if is_gold_lead && is_selected {
                (rgba(p.gold), rgba(p.gold_soft), rgba(p.gold))
            } else if is_selected {
                (
                    match cause.severity {
                        IssueSeverity::Critical => rgba(p.coral),
                        IssueSeverity::Warning => rgba(p.warn),
                        IssueSeverity::Info => rgba(p.sea),
                    },
                    rgba(p.sea_soft),
                    rgba(p.sea),
                )
            } else {
                (
                    if is_gold_lead {
                        rgba(p.gold)
                    } else if cause.severity == IssueSeverity::Critical {
                        rgba(p.coral)
                    } else if cause.severity == IssueSeverity::Warning {
                        rgba(p.warn)
                    } else {
                        rgba(p.sea)
                    },
                    rgba(p.sunk),
                    rgba(p.line_soft),
                )
            };

            let meta_right = if cause.gsc_clicks_at_risk > 0 {
                format!("{} clk", cause.gsc_clicks_at_risk)
            } else if cause.is_regression {
                "NEW".to_owned()
            } else {
                format!("{} URLs", cause.affected_urls)
            };

            stack_col = stack_col.child(
                col()
                    .key(format!("cause-card-{}", cause.rank))
                    .role("button")
                    .label(cause.title.as_str())
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(8.0)
                    .py(4.0)
                    .gap(1.0)
                    .radius(radius::SM)
                    .fill(card_bg)
                    .border(if is_selected { 1.5 } else { 1.0 }, card_border)
                    .on_press(move |s: &mut State| s.select_cause(cid.clone()))
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .justify_between()
                            .child(
                                row()
                                    .gap(6.0)
                                    .center_y()
                                    .grow(1.0)
                                    .shrink()
                                    .child(el().size(7.0, 7.0).radius(4.0).fill(dot_color))
                                    .child(
                                        text(format!("#{} {}", cause.rank, cause.title))
                                            .font(type_::LABEL)
                                            .color(rgba(p.ink))
                                            .grow(1.0)
                                            .shrink()
                                            .truncate(),
                                    ),
                            )
                            .child(
                                text(meta_right)
                                    .font(type_::LABEL)
                                    .color(if cause.is_regression {
                                        rgba(p.coral)
                                    } else if cause.gsc_clicks_at_risk > 0 {
                                        rgba(p.sea)
                                    } else {
                                        rgba(p.muted)
                                    }),
                            ),
                    )
                    .child(
                        text(format!(
                            "{} · {} {} ({:.0}%)",
                            cause.template_id,
                            cause.affected_urls,
                            if cause.affected_urls == 1 { "URL" } else { "URLs" },
                            cause.affected_pct_of_template
                        ))
                        .font(type_::LABEL)
                        .color(rgba(p.muted))
                        .truncate(),
                    ),
            );
        }
    }

    if vp.is_side_by_side() {
        let mut content = col()
            .key("xray-scroll-body")
            .w_full()
            .gap(10.0)
            .child(stack_col);

        if let Some(cause) = selected {
            content = content.child(proof_bench_for_cause(s, cause, p));
        }
        if let Some(quick) = quick_jump_highlights(s, p) {
            content = content.child(quick);
        }

        let mut rail_inner = col()
            .key("causes-rail-inner")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(10.0)
            .child(
                content
                    .scroll(ScrollSpec::default())
                    .grow(1.0)
                    .shrink()
                    .min_h(0.0),
            );

        if let Some(cause) = selected {
            rail_inner = rail_inner.child(pinned_action_dock(s, cause, p));
        }
        return rail_inner.child(cloud_footer_card(s, p));
    }

    if vp.tier == LayoutTier::Medium {
        let mut left_col = col()
            .grow(1.2)
            .shrink()
            .min_w(0.0)
            .gap(10.0)
            .child(stack_col);
        if let Some(cause) = selected {
            left_col = left_col.child(proof_bench_for_cause(s, cause, p));
        }

        let mut right_col = col().grow(1.0).shrink().min_w(0.0).gap(10.0);
        if let Some(quick) = quick_jump_highlights(s, p) {
            right_col = right_col.child(quick);
        }
        if let Some(cause) = selected {
            right_col = right_col.child(pinned_action_dock(s, cause, p));
        }
        right_col = right_col.child(cloud_footer_card(s, p));

        return row()
            .key("causes-rail-inner")
            .w_full()
            .gap(12.0)
            .child(left_col)
            .child(right_col);
    }

    // Compact: clean single-column flow
    let mut stack = col()
        .key("causes-rail-inner")
        .w_full()
        .gap(10.0)
        .child(stack_col);
    if let Some(cause) = selected {
        stack = stack.child(proof_bench_for_cause(s, cause, p));
    }
    if let Some(quick) = quick_jump_highlights(s, p) {
        stack = stack.child(quick);
    }
    if let Some(cause) = selected {
        stack = stack.child(pinned_action_dock(s, cause, p));
    }
    stack.child(cloud_footer_card(s, p))
}

fn pinned_action_dock(s: &State, cause: &RootCause, p: InkwakePalette) -> El {
    let cid_v = cause.id.clone();
    let code_v = cause.issue_code.clone();
    let urls_v = cause.sample_urls.clone();
    let tid_l = cause.template_id.clone();
    let code_l = cause.issue_code.clone();
    let ticket_md = cause.fix_ticket_markdown.clone();
    let mcp_txt = cause.mcp_prompt.clone();
    let connected = !matches!(s.app.cloud_state(), CloudConnectionState::OfflineOss);

    col()
        .key("pinned-action-dock")
        .w_full()
        .gap(5.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    action_button(
                        "action-verify-5",
                        if s.verify_in_progress {
                            "Verifying..."
                        } else {
                            "Verify 5 URLs"
                        },
                        true,
                        p,
                    )
                    .h(28.0)
                    .grow(1.0)
                    .on_press(move |s: &mut State| {
                        s.verify_cause(cid_v.clone(), code_v.clone(), urls_v.clone());
                    }),
                )
                .child(
                    action_button("action-scoped-ledger", "Scoped Ledger", false, p)
                        .h(28.0)
                        .grow(1.0)
                        .on_press(move |s: &mut State| {
                            s.open_scoped_ledger(Some(tid_l.clone()), Some(code_l.clone()));
                        }),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    action_button("action-copy-ticket", "Copy Fix Ticket", false, p)
                        .h(28.0)
                        .grow(1.0)
                        .on_press(move |s: &mut State| {
                            s.copy_artifact("Fix ticket Markdown copied.", ticket_md.clone());
                        }),
                )
                .child(
                    action_button(
                        "action-mcp-handoff",
                        if connected { "Pin for MCP" } else { "Cloud MCP" },
                        false,
                        p,
                    )
                    .h(28.0)
                    .grow(1.0)
                    .on_press(move |s: &mut State| {
                        if connected {
                            s.copy_artifact(
                                "Cloud MCP context copied for Claude / ChatGPT.",
                                mcp_txt.clone(),
                            );
                        } else {
                            s.open_connect_modal(UnlockIntent::AskMcp);
                        }
                    }),
                ),
        )
}

fn proof_bench_for_cause(s: &State, cause: &RootCause, p: InkwakePalette) -> El {
    let is_sitewide = cause.template_id == "Sitewide";
    let tpl = if is_sitewide {
        None
    } else {
        s.sounding
            .templates
            .iter()
            .find(|t| t.id == cause.template_id)
    };

    let xray_title = if is_sitewide {
        format!("SITE X-RAY · All {} templates", s.sounding.templates.len())
    } else {
        format!("TEMPLATE X-RAY · {}", cause.template_id)
    };

    let (scope_label, scope_color) = match cause.severity {
        IssueSeverity::Info => (
            if is_sitewide { "Info · Sitewide" } else { "Info" },
            rgba(p.sea),
        ),
        IssueSeverity::Warning => (
            if cause.affected_pct_of_template >= 80.0 {
                "Systemic"
            } else {
                "Subset"
            },
            rgba(p.warn),
        ),
        IssueSeverity::Critical => (
            if cause.affected_pct_of_template >= 80.0 {
                "Systemic"
            } else {
                "Subset"
            },
            rgba(p.coral),
        ),
    };

    let mut box_col = col()
        .key("proof-bench")
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .radius(9.0)
        .fill(rgba(p.sunk))
        .border(1.5, rgba(p.line))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(
                    text(xray_title)
                        .font(TY_CARD_TITLE)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(text(scope_label).font(TY_MONO_SM).color(scope_color)),
        );

    let contract = tpl
        .map(|t| &t.contract)
        .unwrap_or(&s.sounding.site_contract);
    let samples = tpl
        .map(|t| t.sample_pages.as_slice())
        .unwrap_or(s.sounding.site_samples.as_slice());

    box_col = box_col.child(
        col()
            .key("contract-meters")
            .w_full()
            .gap(2.5)
            .child(contract_meter("m-title", "<title>", contract.title_ok_pct, p))
            .child(contract_meter("m-h1", "<h1>", contract.h1_ok_pct, p))
            .child(contract_meter(
                "m-canon",
                "<canonical>",
                contract.canonical_ok_pct,
                p,
            ))
            .child(contract_meter(
                "m-index",
                "Indexable",
                contract.indexable_ok_pct,
                p,
            ))
            .child(contract_meter(
                "m-meta",
                "Meta desc",
                contract.meta_desc_ok_pct,
                p,
            ))
            .child(contract_meter(
                "m-alt",
                "Images alt",
                contract.alt_text_ok_pct,
                p,
            )),
    );

    // 120fps Sample Scrubber
    if !samples.is_empty() {
        let idx = s.sample_scrub_idx % samples.len();
        let sample = &samples[idx];
        let sample_id = sample.page_id;
        let count = samples.len();
        box_col = box_col.child(
            col()
                .key("sample-scrubber")
                .w_full()
                .padding(7.0)
                .gap(4.0)
                .radius(6.0)
                .fill(rgba(p.panel))
                .border(1.0, rgba(p.line_soft))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .child(
                            text(format!(
                                "Sample {}/{} · {}",
                                idx + 1,
                                count,
                                sample.role_tag
                            ))
                            .font(type_::LABEL)
                            .color(rgba(p.sea)),
                        )
                        .child(
                            row()
                                .gap(4.0)
                                .child(
                                    action_button("scrub-prev", "<", false, p)
                                        .h(22.0)
                                        .px(7.0)
                                        .on_press(move |s: &mut State| {
                                            s.sample_scrub_idx =
                                                s.sample_scrub_idx.wrapping_add(count - 1) % count;
                                        }),
                                )
                                .child(
                                    action_button("scrub-next", ">", false, p)
                                        .h(22.0)
                                        .px(7.0)
                                        .on_press(move |s: &mut State| {
                                            s.sample_scrub_idx = (s.sample_scrub_idx + 1) % count;
                                        }),
                                ),
                        ),
                )
                .child(
                    row()
                        .key("scrub-open-page")
                        .role("button")
                        .label("Inspect sample page")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .on_press(move |s: &mut State| s.open_page_blueprint(sample_id))
                        .child(status_badge(sample.status_code, sample.redirect_hops, p))
                        .child(
                            text(sample.url.clone())
                                .font(type_::LABEL)
                                .color(rgba(p.ink))
                                .grow(1.0)
                                .shrink()
                                .truncate(),
                        ),
                ),
        );
    }

    // Surgical proof lines (concise top 2; representative URLs live in the clickable feed below)
    let mut proof_list = col().w_full().gap(2.0);
    for (idx, line) in cause.proof_lines.iter().take(2).enumerate() {
        proof_list = proof_list.child(
            text(line.clone())
                .key(format!("proof-line-{idx}"))
                .font(type_::LABEL)
                .color(rgba(p.ink2))
                .w_full()
                .wrap(),
        );
    }
    box_col = box_col.child(proof_list);

    // Compact crawl architecture telemetry line
    let v = &s.sounding.verdict;
    let arch_summary = if s.sounding.unlinked_total > 0 {
        format!(
            "{} URLs · avg {} ms · {} unlinked on SHELF",
            v.total_pages, v.avg_response_ms, s.sounding.unlinked_total
        )
    } else {
        format!(
            "{} URLs · {} templates · avg {} ms",
            v.total_pages, v.total_templates, v.avg_response_ms
        )
    };
    box_col = box_col.child(
        el().key("rail-arch-summary")
            .w_full()
            .px(7.0)
            .py(4.0)
            .radius(5.0)
            .fill(rgba(p.panel))
            .child(
                text(arch_summary)
                    .font(type_::LABEL)
                    .color(rgba(p.muted))
                    .truncate(),
            ),
    );

    // Live 5-URL Verify result badge when completed for this cause
    if let Some(vr) = &s.last_verify
        && vr.cause_id == cause.id
    {
        let all_fixed = vr.still_failing == 0 && vr.checked > 0;
        box_col = box_col.child(
            el().key("verify-result-banner")
                .w_full()
                .padding(7.0)
                .radius(6.0)
                .fill(if all_fixed {
                    rgba(p.good_soft)
                } else {
                    rgba(p.coral_soft)
                })
                .child(
                    text(if all_fixed {
                        format!("VERIFIED FIXED: {}/{} samples passed live check.", vr.fixed, vr.checked)
                    } else {
                        format!(
                            "LIVE CHECK: {}/{} samples still failing ({} fixed).",
                            vr.still_failing, vr.checked, vr.fixed
                        )
                    })
                    .font(type_::LABEL)
                    .color(if all_fixed {
                        rgba(p.good)
                    } else {
                        rgba(p.coral)
                    })
                    .w_full()
                    .wrap(),
                ),
        );
    }

    box_col
}

/// Compact 3-slot Quick Jump card in the right rail (Deepest / Slowest / Origin) so tall monitors
/// never show a sterile white void and every key page is 1-click into the full Page Detail View.
fn quick_jump_highlights(s: &State, p: InkwakePalette) -> Option<El> {
    let mut picks: Vec<(&'static str, i64, String, String, Rgba8, Rgba8)> = Vec::new();
    let mut seen = Vec::new();

    if let Some(slow) = s.sounding.slowest_pages.first() {
        seen.push(slow.page_id);
        picks.push((
            "SLOWEST",
            slow.page_id,
            slow.url.clone(),
            format!("{}ms", slow.response_time_ms),
            p.coral,
            p.coral_soft,
        ));
    }
    if let Some(deep) = s.sounding.deep_or_unlinked_pages.first()
        && !seen.contains(&deep.page_id)
    {
        seen.push(deep.page_id);
        let tag = if deep.role_tag == "Unlinked" {
            "UNLINKED".to_owned()
        } else {
            format!("D{}", deep.depth)
        };
        picks.push((
            "DEEPEST",
            deep.page_id,
            deep.url.clone(),
            tag,
            p.warn,
            p.warn_soft,
        ));
    }
    if let Some(home) = s
        .sounding
        .site_samples
        .iter()
        .find(|sp| sp.depth == 0)
        .or_else(|| s.sounding.site_samples.first())
        && !seen.contains(&home.page_id)
    {
        picks.push((
            "ORIGIN",
            home.page_id,
            home.url.clone(),
            format!("D{}", home.depth),
            p.sea,
            p.sea_soft,
        ));
    }

    if picks.is_empty() {
        return None;
    }

    let mut rows = col().w_full().gap(4.0);
    for (idx, (tag_lbl, pid, url, metric, fg, bg)) in picks.into_iter().enumerate() {
        let short = url
            .find("://")
            .and_then(|i| url[i + 3..].find('/').map(|j| &url[i + 3 + j..]))
            .unwrap_or(url.as_str())
            .to_owned();
        rows = rows.child(
            row()
                .key(format!("quick-jump-{idx}"))
                .role("button")
                .label(format!("Inspect {short}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(8.0)
                .py(5.5)
                .gap(7.0)
                .center_y()
                .radius(7.0)
                .fill(rgba(p.panel))
                .border(1.0, with_alpha(p.line, 0.35))
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| s.open_page_detail(pid))
                .child(
                    el().px(5.5)
                        .py(1.5)
                        .radius(4.0)
                        .fill(rgba(bg))
                        .border(1.0, rgba(fg))
                        .child(text(tag_lbl).font(TY_EYEBROW).color(rgba(fg))),
                )
                .child(
                    text(short)
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(text(metric).font(TY_MONO_SM).color(rgba(fg))),
        );
    }

    Some(
        col()
            .key("rail-quick-jump")
            .w_full()
            .padding(10.0)
            .gap(6.0)
            .radius(9.0)
            .fill(rgba(p.sunk))
            .border(1.5, with_alpha(p.line, 0.55))
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(glint_dot(p))
                            .child(
                                text("QUICK INSPECT")
                                    .font(TY_EYEBROW)
                                    .color(rgba(p.ink2)),
                            ),
                    )
                    .child(
                        text("Opens Page Detail")
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            )
            .child(rows),
    )
}

fn cloud_footer_card(s: &State, p: InkwakePalette) -> El {
    match s.app.cloud_state() {
        CloudConnectionState::OfflineOss => {
            let unlock_chip = |key: &'static str, label: &'static str, intent: UnlockIntent| {
                el().key(key)
                    .role("button")
                    .label(label)
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .grow(1.0)
                    .h(27.0)
                    .px(6.0)
                    .center()
                    .radius(6.0)
                    .fill(rgba(p.panel))
                    .border(1.5, rgba(p.line))
                    .box_shadow(hard_shadow(2.0, 2.0, ink_shadow_color(s.dark, p)))
                    .hover_fill(rgba(p.sunk))
                    .on_press(move |s: &mut State| s.open_connect_modal(intent))
                    .child(text(label).font(TY_LABEL).color(rgba(p.ink)).truncate())
            };
            let tone_dot = if s.dark {
                with_alpha(p.gold, 0.14)
            } else {
                with_alpha(p.ink, 0.08)
            };
            col()
                .key("open-connect-card")
                .w_full()
                .padding(10.0)
                .gap(7.0)
                .radius(10.0)
                .fill(rgba(p.gold_soft))
                .border(1.5, rgba(p.line))
                .box_shadow(hard_shadow(3.0, 3.0, cta_shadow_color(s.dark, p)))
                .shape_with(move |size, _| screentone_shape(size, tone_dot, 8.0, 1.0))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .child(glint_dot(p))
                                .child(
                                    text("Cloud Unlocks (0 fetch credits)")
                                        .font(TY_LABEL)
                                        .color(rgba(p.ink)),
                                ),
                        )
                        .child(text("OPTIONAL").font(TY_EYEBROW).color(rgba(p.ink2))),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .child(unlock_chip(
                            "unlock-gsc-clicks",
                            "GSC clicks",
                            UnlockIntent::GscClicks,
                        ))
                        .child(unlock_chip(
                            "unlock-semantic-links",
                            "Section links",
                            UnlockIntent::SemanticLinks,
                        ))
                        .child(unlock_chip(
                            "unlock-ask-mcp",
                            "Claude MCP",
                            UnlockIntent::AskMcp,
                        )),
                )
        }
        CloudConnectionState::Connected {
            org_slug,
            plan_tier,
        } => col()
            .key("cloud-connected-card")
            .w_full()
            .padding(9.0)
            .gap(2.0)
            .radius(radius::SM)
            .fill(rgba(p.sea_soft))
            .border(1.0, rgba(p.sea))
            .child(
                text(format!("Synced to {org_slug} ({plan_tier})"))
                    .font(type_::LABEL)
                    .color(rgba(p.ink)),
            )
            .child(
                text("Demand morph, Layer 2 bridges, and Cloud MCP active.")
                    .font(type_::LABEL)
                    .color(rgba(p.ink2)),
            ),
    }
}

/// Zoom Level 3: Pull-Up Scoped Virtualized 100k+ Row Ledger (only mounts when expanded;
/// when collapsed, its toggle lives cleanly inside the single unified `optical_bezel`).
pub fn scoped_ledger_drawer(s: &State, p: InkwakePalette) -> Option<El> {
    if !s.ledger_open {
        return None;
    }
    let connected = !matches!(s.app.cloud_state(), CloudConnectionState::OfflineOss);

    let scope_desc = match (&s.ledger_template_scope, &s.ledger_issue_scope) {
        (Some(tpl), Some(code)) => format!("{tpl} · {code}"),
        (Some(tpl), None) => tpl.clone(),
        (None, Some(code)) => format!("All templates · {code}"),
        (None, None) => "All crawled URLs".to_owned(),
    };

    let dock_header = row()
        .key("ledger-dock-bar")
        .grow(1.0)
        .shrink()
        .h(28.0)
        .gap(8.0)
        .center_y()
        .justify_between()
        .child(
            row()
                .gap(8.0)
                .center_y()
                .grow(1.0)
                .shrink()
                .child(
                    text(format!(
                        "SCOPED LEDGER · {} URLs · {scope_desc}",
                        s.slice.total_matching
                    ))
                    .font(type_::LABEL)
                    .color(rgba(p.ink))
                    .truncate(),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(if s.ledger_template_scope.is_some() || s.ledger_issue_scope.is_some() {
                    action_button("ledger-clear-scope", "All Site URLs", false, p)
                        .h(24.0)
                        .px(8.0)
                        .on_press(|s: &mut State| s.clear_ledger_scope())
                } else {
                    el().size(1.0, 1.0)
                })
                .child(
                    action_button("close-ledger-btn", "Hide", false, p)
                        .h(24.0)
                        .px(8.0)
                        .on_press(|s: &mut State| s.ledger_open = false),
                ),
        );

    let sort_lbl = |name: &str, col_id: SortColumn| {
        if s.sort == col_id {
            format!("{name} {}", if s.descending { "v" } else { "^" })
        } else {
            name.to_owned()
        }
    };
    let sort_btn = |key: &'static str, lbl: &'static str, col_id: SortColumn, w: Option<f32>, g: Option<f32>| {
        let mut cell = el()
            .key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| s.toggle_sort(col_id))
            .child(
                text(sort_lbl(lbl, col_id))
                    .font(type_::LABEL)
                    .color(if s.sort == col_id {
                        rgba(p.ink)
                    } else {
                        rgba(p.muted)
                    }),
            );
        if let Some(width) = w {
            cell = cell.w(width);
        }
        if let Some(grow) = g {
            cell = cell.grow(grow).shrink();
        }
        cell
    };

    let mut header = row()
        .key("ledger-table-header")
        .w_full()
        .h(26.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .fill(rgba(p.sunk))
        .radius(5.0)
        .child(sort_btn("sort-Status", "Status", SortColumn::Status, Some(64.0), None))
        .child(sort_btn("sort-URL", "URL", SortColumn::Url, None, Some(1.6)))
        .child(text("Title").font(type_::LABEL).color(rgba(p.muted)).grow(1.0).shrink())
        .child(sort_btn("sort-Depth", "Depth", SortColumn::Depth, Some(42.0), None))
        .child(sort_btn("sort-Words", "Words", SortColumn::WordCount, Some(56.0), None));
    if connected {
        header = header.child(text("Clicks").font(type_::LABEL).color(rgba(p.sea)).w(54.0));
    }
    header = header.child(sort_btn("sort-Health", "Health", SortColumn::Issues, Some(54.0), None));

    let rows_area = if s.slice.rows.is_empty() {
        el().key("empty-ledger")
            .w_full()
            .grow(1.0)
            .center()
            .child(
                text("No URLs match this scope.")
                    .font(type_::LABEL)
                    .color(rgba(p.muted)),
            )
    } else {
        let count = s.slice.rows.len();
        let rows_list = col()
            .key("url-rows")
            .w_full()
            .gap(2.0)
            .growth(GrowthSpec::default())
            .virtual_rows(
                count,
                34.0,
                |s: &State, i| Cow::Owned(format!("url-row-{}", s.slice.rows[i].id)),
                move |s: &State, i| {
                    let item = &s.slice.rows[i];
                    let selected = s.selected_page_id == Some(item.id);
                    ledger_row(item, selected, connected, p)
                },
            )
            .virtual_rows_version(s.rows_version);

        col()
            .key("url-scroll")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(rows_list)
    };

    Some(
        col()
            .key("scoped-ledger-panel")
            .w_full()
            .h(215.0)
            .padding(8.0)
            .gap(6.0)
            .radius(radius::MD)
            .fill(rgba(p.panel))
            .border(1.0, rgba(p.line))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(dock_header)
                    .child(
                        text_input(&s.search_input, type_::BODY)
                            .key("search-input")
                            .label("Filter scoped URLs")
                            .placeholder("Filter URL or title...", rgba(p.muted))
                            .color(rgba(p.ink))
                            .w(210.0)
                            .h(26.0)
                            .px(8.0)
                            .py(4.0)
                            .radius(radius::SM)
                            .fill(rgba(p.sunk))
                            .border(1.0, rgba(p.line_soft))
                            .focus_border(rgba(p.gold))
                            .on_edit(|s: &mut State| &mut s.search_input),
                    ),
            )
            .child(header)
            .child(rows_area),
    )
}

fn ledger_row(item: &PageRow, selected: bool, connected: bool, p: InkwakePalette) -> El {
    let id = item.id;
    let title = item.title.as_deref().unwrap_or("(no title)");
    let issue_color = if item.critical_count > 0 {
        rgba(p.coral)
    } else if item.issues_count > 0 {
        rgba(p.warn)
    } else {
        rgba(p.good)
    };

    let mut r = row()
        .key(format!("url-row-{id}"))
        .role("option")
        .focusable(true)
        .focus_selected(selected)
        .cursor(Cursor::Pointer)
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(5.0)
        .fill(if selected {
            rgba(p.gold_soft)
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if selected {
                rgba(p.gold)
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| s.open_page_blueprint(id))
        .child(el().w(64.0).child(status_badge(item.status_code, item.redirect_hops, p)))
        .child(
            text(item.url.clone())
                .font(type_::LABEL)
                .color(rgba(p.ink))
                .grow(1.6)
                .shrink()
                .truncate(),
        )
        .child(
            text(title.to_owned())
                .font(type_::LABEL)
                .color(rgba(p.ink2))
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(
            text(format!("d{}", item.depth))
                .font(type_::LABEL)
                .color(rgba(p.muted))
                .w(42.0),
        )
        .child(
            text(format!("{}w", item.word_count))
                .font(type_::LABEL)
                .color(rgba(p.muted))
                .w(56.0),
        );

    if connected {
        let clicks = item
            .overlay
            .as_ref()
            .and_then(|o| o.gsc_clicks_28d)
            .map(|c| c.to_string())
            .unwrap_or_else(|| "-".to_owned());
        r = r.child(text(clicks).font(type_::LABEL).color(rgba(p.sea)).w(54.0));
    }

    r.child(
        text(if item.issues_count == 0 {
            "OK".to_owned()
        } else {
            format!("{} iss", item.issues_count)
        })
        .font(type_::LABEL)
        .color(issue_color)
        .w(54.0),
    )
}

/// Unified Bottom Command Bezel: adapts cleanly from 1 row to 2 rows below 880pt.
pub fn optical_bezel(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let lens_btn = |key: &'static str, lbl: &'static str, lens: OpticalLens, accent: Rgba8, soft: Rgba8| {
        pill(key, lbl, s.lens == lens, accent, soft, p).on_press(move |s: &mut State| {
            s.set_lens(lens);
        })
    };

    let lenses = row()
        .key("optical-lenses")
        .gap(4.0)
        .center_y()
        .child(text("LENS").font(type_::LABEL).color(rgba(p.muted)))
        .child(lens_btn("lens-structure", "Structure", OpticalLens::Structure, p.sea, p.sea_soft))
        .child(lens_btn("lens-hydration", "Hydration", OpticalLens::Hydration, p.sea, p.sea_soft))
        .child(lens_btn("lens-flow", "Flow", OpticalLens::Flow, p.sea, p.sea_soft))
        .child(lens_btn("lens-demand", "Demand", OpticalLens::Demand, p.gold, p.gold_soft))
        .child(lens_btn("lens-bridges", "Bridges", OpticalLens::Bridges, p.gold, p.gold_soft));

    let mut timeline = row()
        .key("living-timeline")
        .gap(4.0)
        .center_y()
        .child(text("RUNS").font(type_::LABEL).color(rgba(p.muted)));

    for run in s.runs.iter().take(3).rev() {
        let rid = run.id;
        let active = s.active_run_id == Some(rid);
        timeline = timeline.child(
            pill(
                format!("timeline-run-{rid}"),
                &format!("#{rid} ({})", run.pages_crawled),
                active,
                p.sea,
                p.sea_soft,
                p,
            )
            .on_press(move |s: &mut State| s.select_run(rid)),
        );
    }

    if s.runs.len() >= 2 {
        timeline = timeline.child(
            pill(
                "timeline-diff-toggle",
                if s.compare_prev_run { "Diff ON" } else { "Diff" },
                s.compare_prev_run,
                p.coral,
                p.coral_soft,
                p,
            )
            .on_press(|s: &mut State| s.toggle_compare_prev()),
        );
    }

    let ledger_lbl = if s.ledger_open {
        format!("v Ledger ({})", s.slice.total_matching)
    } else {
        format!("^ Ledger ({})", s.slice.total_matching)
    };
    let right_tools = row()
        .gap(6.0)
        .center_y()
        .child(timeline)
        .child(
            action_button("toggle-ledger-btn", &ledger_lbl, s.ledger_open, p)
                .h(26.0)
                .px(8.0)
                .on_press(|s: &mut State| s.ledger_open = !s.ledger_open),
        )
        .child(
            action_button("export-csv-btn", "CSV", false, p)
                .h(26.0)
                .px(8.0)
                .on_press(|s: &mut State| s.export_current_csv()),
        );

    if vp.width >= 880.0 {
        row()
            .key("optical-bezel")
            .w_full()
            .px(12.0)
            .py(6.0)
            .center_y()
            .justify_between()
            .radius(10.0)
            .fill(rgba(p.sunk))
            .border(1.5, rgba(p.line))
            .box_shadow(hard_shadow(2.0, 2.0, ink_shadow_color(s.dark, p)))
            .child(lenses)
            .child(right_tools)
    } else {
        col()
            .key("optical-bezel")
            .w_full()
            .px(10.0)
            .py(7.0)
            .gap(7.0)
            .radius(10.0)
            .fill(rgba(p.sunk))
            .border(1.5, rgba(p.line))
            .box_shadow(hard_shadow(2.0, 2.0, ink_shadow_color(s.dark, p)))
            .child(lenses)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .child(right_tools),
            )
    }
}

/// Crawl Configuration & Speed-Up Modal (presets + conservative safety controls + live Weirs).
pub fn config_modal(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let num_field = |key: &'static str,
                     lbl: &'static str,
                     edit: &TextEdit,
                     setter: fn(&mut State) -> &mut TextEdit| {
        col()
            .grow(1.0)
            .gap(4.0)
            .child(text(lbl).font(type_::LABEL).color(rgba(p.ink2)))
            .child(
                text_input(edit, type_::BODY)
                    .key(key)
                    .label(lbl)
                    .color(rgba(p.ink))
                    .w_full()
                    .h(32.0)
                    .px(9.0)
                    .py(6.0)
                    .radius(radius::SM)
                    .fill(rgba(p.sunk))
                    .border(1.0, rgba(p.line_soft))
                    .focus_border(rgba(p.gold))
                    .on_edit(setter),
            )
    };

    let preset_card = |preset: CrawlPreset, desc: &'static str| {
        let active = s.crawl_config.matching_preset() == Some(preset);
        col()
            .key(format!("cfg-preset-{}", preset.short_label()))
            .role("button")
            .label(preset.label())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .grow(1.0)
            .padding(9.0)
            .gap(2.0)
            .radius(radius::SM)
            .fill(if active { rgba(p.gold_soft) } else { rgba(p.sunk) })
            .border(if active { 1.5 } else { 1.0 }, if active { rgba(p.gold) } else { rgba(p.line_soft) })
            .on_press(move |s: &mut State| s.apply_preset(preset))
            .child(text(preset.short_label()).font(type_::LABEL).color(rgba(p.ink)))
            .child(text(desc).font(type_::LABEL).color(rgba(p.muted)))
    };

    let toggle_chip = |key: &'static str, lbl: &'static str, on: bool, handler: fn(&mut State)| {
        pill(
            key,
            &format!("{lbl}: {}", if on { "ON" } else { "OFF" }),
            on,
            p.sea,
            p.sea_soft,
            p,
        )
        .on_press(handler)
    };

    let modal_w = (vp.width - 32.0).clamp(320.0, 560.0);
    let presets_el = if vp.is_compact() {
        col()
            .w_full()
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(preset_card(CrawlPreset::Conservative, "1.5/s · 2w · 250p"))
                    .child(preset_card(CrawlPreset::Balanced, "5/s · 4w · 1.5k")),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(preset_card(CrawlPreset::Fast, "15/s · 8w · 10k"))
                    .child(preset_card(CrawlPreset::Unlimited, "25/s · 12w · 100k")),
            )
    } else {
        row()
            .w_full()
            .gap(8.0)
            .child(preset_card(CrawlPreset::Conservative, "1.5/s · 2w · 250p"))
            .child(preset_card(CrawlPreset::Balanced, "5/s · 4w · 1.5k"))
            .child(preset_card(CrawlPreset::Fast, "15/s · 8w · 10k"))
            .child(preset_card(CrawlPreset::Unlimited, "25/s · 12w · 100k"))
    };

    let nums_el = if vp.is_compact() {
        col()
            .w_full()
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(num_field("cfg-rps", "Requests / sec", &s.cfg_rps_input, |s| {
                        &mut s.cfg_rps_input
                    }))
                    .child(num_field("cfg-workers", "Workers", &s.cfg_workers_input, |s| {
                        &mut s.cfg_workers_input
                    })),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(num_field(
                        "cfg-max-pages",
                        "Max pages",
                        &s.cfg_max_pages_input,
                        |s| &mut s.cfg_max_pages_input,
                    ))
                    .child(num_field(
                        "cfg-max-depth",
                        "Max depth",
                        &s.cfg_max_depth_input,
                        |s| &mut s.cfg_max_depth_input,
                    )),
            )
    } else {
        row()
            .w_full()
            .gap(8.0)
            .child(num_field("cfg-rps", "Requests / sec", &s.cfg_rps_input, |s| {
                &mut s.cfg_rps_input
            }))
            .child(num_field("cfg-workers", "Workers", &s.cfg_workers_input, |s| {
                &mut s.cfg_workers_input
            }))
            .child(num_field(
                "cfg-max-pages",
                "Max pages",
                &s.cfg_max_pages_input,
                |s| &mut s.cfg_max_pages_input,
            ))
            .child(num_field(
                "cfg-max-depth",
                "Max depth",
                &s.cfg_max_depth_input,
                |s| &mut s.cfg_max_depth_input,
            ))
    };

    let card = col()
        .key("config-modal-card")
        .w(modal_w)
        .padding(if vp.is_compact() { 14.0 } else { 20.0 })
        .gap(12.0)
        .radius(12.0)
        .fill(rgba(p.panel))
        .border(2.0, rgba(p.line))
        .box_shadow(hard_shadow(4.0, 4.0, ink_shadow_color(s.dark, p)))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(section_heading("Crawl Configuration & Speed", p))
                .child(
                    el().px(8.0)
                        .py(3.0)
                        .radius(999.0)
                        .fill(rgba(p.good_soft))
                        .border(1.0, rgba(p.good))
                        .child(
                            text("Safe defaults active")
                                .font(type_::LABEL)
                                .color(rgba(p.good)),
                        ),
                ),
        )
        .child(
            text("AnchorGenius Crawl starts conservative (1.5 req/s, 2 workers, 250 pages) so you never overload small servers or trip WAF limits. Pick a faster preset below when crawling your own infrastructure.")
                .font(type_::LABEL)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        )
        .child(presets_el)
        .child(nums_el)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(toggle_chip(
                    "cfg-robots-toggle",
                    "robots.txt",
                    s.crawl_config.respect_robots,
                    |s| s.crawl_config.respect_robots = !s.crawl_config.respect_robots,
                ))
                .child(toggle_chip(
                    "cfg-sitemaps-toggle",
                    "XML sitemaps",
                    s.crawl_config.discover_sitemaps,
                    |s| s.crawl_config.discover_sitemaps = !s.crawl_config.discover_sitemaps,
                ))
                .child(toggle_chip(
                    "cfg-js-toggle",
                    if s.chrome_available {
                        "Local Chrome JS"
                    } else {
                        "JS (no Chrome)"
                    },
                    s.crawl_config.render_js,
                    |s| {
                        if s.chrome_available {
                            s.crawl_config.render_js = !s.crawl_config.render_js;
                        } else {
                            s.error_line =
                                Some("No local Chrome or Chromium binary detected on PATH.".into());
                        }
                    },
                )),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text_input(&s.cfg_weir_input, type_::BODY)
                        .key("cfg-weir-input")
                        .label("Weir exclude pattern")
                        .placeholder("Add Weir exclude pattern (e.g. ?sort= or /tag/)", rgba(p.muted))
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .h(32.0)
                        .px(9.0)
                        .py(6.0)
                        .radius(radius::SM)
                        .fill(rgba(p.sunk))
                        .border(1.0, rgba(p.line_soft))
                        .focus_border(rgba(p.gold))
                        .on_edit(|s: &mut State| &mut s.cfg_weir_input),
                )
                .child(
                    action_button("cfg-add-weir", "Add Weir", false, p)
                        .h(32.0)
                        .on_press(|s: &mut State| {
                            let pat = s.cfg_weir_input.text.trim().to_owned();
                            if !pat.is_empty() {
                                s.drop_weir(pat);
                                s.cfg_weir_input.replace_text("");
                            }
                        }),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(spacer())
                .child(
                    action_button("cfg-cancel", "Close", false, p)
                        .on_press(|s: &mut State| s.config_modal_open = false),
                )
                .child(
                    action_button("cfg-apply", "Apply Profile", true, p)
                        .on_press(|s: &mut State| s.apply_config_modal()),
                ),
        );

    el().key("config-modal-backdrop")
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

pub fn connect_modal(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let field = |key: &'static str,
                 lbl: &'static str,
                 placeholder: &'static str,
                 edit: &TextEdit,
                 setter: fn(&mut State) -> &mut TextEdit| {
        col()
            .w_full()
            .gap(4.0)
            .child(text(lbl).font(type_::LABEL).color(rgba(p.ink2)))
            .child(
                text_input(edit, type_::BODY)
                    .key(key)
                    .label(lbl)
                    .placeholder(placeholder, rgba(p.muted))
                    .color(rgba(p.ink))
                    .w_full()
                    .h(34.0)
                    .px(10.0)
                    .py(7.0)
                    .radius(radius::SM)
                    .fill(rgba(p.sunk))
                    .border(1.0, rgba(p.line_soft))
                    .focus_border(rgba(p.gold))
                    .on_edit(setter),
            )
    };

    let modal_w = (vp.width - 32.0).clamp(320.0, 520.0);
    let card = col()
        .key("connect-modal-card")
        .w(modal_w)
        .padding(if vp.is_compact() { 14.0 } else { 20.0 })
        .gap(12.0)
        .radius(12.0)
        .fill(rgba(p.panel))
        .border(2.0, rgba(p.line))
        .box_shadow(hard_shadow(4.0, 4.0, ink_shadow_color(s.dark, p)))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .justify_between()
                .child(
                    text(s.connect_intent.title())
                        .font(type_::TITLE)
                        .color(rgba(p.ink)),
                )
                .child(
                    el().px(8.0)
                        .py(3.0)
                        .radius(999.0)
                        .fill(rgba(p.gold_soft))
                        .child(
                            text("ADR-0033 · 0 fetch credits")
                                .font(type_::LABEL)
                                .color(rgba(p.ink)),
                        ),
                ),
        )
        .child(
            text(s.connect_intent.subtitle())
                .font(type_::LABEL)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        )
        .child(field(
            "cloud-url",
            "AnchorGenius API URL",
            "https://anchorgenius.com",
            &s.cloud_url_input,
            |s| &mut s.cloud_url_input,
        ))
        .child(field(
            "cloud-website",
            "Website ID",
            "1",
            &s.cloud_website_input,
            |s| &mut s.cloud_website_input,
        ))
        .child(field(
            "cloud-org",
            "Organization Slug",
            "example-shop",
            &s.cloud_org_input,
            |s| &mut s.cloud_org_input,
        ))
        .child(field(
            "cloud-token",
            "API Bearer Token (archive:write)",
            "ag_tok_...",
            &s.cloud_token_input,
            |s| &mut s.cloud_token_input,
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(spacer())
                .child(
                    action_button("modal-cancel", "Cancel", false, p)
                        .on_press(|s: &mut State| s.connect_modal_open = false),
                )
                .child(
                    action_button("modal-sync-submit", "Sync Crawl & Pull Overlays", true, p)
                        .on_press(|s: &mut State| s.submit_cloud_sync()),
                ),
        );

    el().key("connect-modal-backdrop")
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
