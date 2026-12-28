use std::borrow::Cow;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crawl_app_api::{
    APP_VERSION, ActivityLevel, ChartExportKind, CloudConnectionState, CrawlHub, CrawlPreset,
    InkwakePalette, IssueSeverity, OpenBehavior, OpenHint, PageComparisonDelta, PageRow, PaneSlot,
    PlatformInstallKind, Rgba8, RootCause, SortColumn, StatusFilter, TableSortSpec, VerdictTone,
    WorkspaceRoute, apply_table_view, format_relative_unix_ms, format_ttfb_range,
    format_unix_ms_short, sheet_root_causes, sheet_url_ledger, short_host_label, short_url_path,
};
use rune::tok::{radius, type_};
use rune::{Color, Cursor, El, GrowthSpec, TextEdit, Tx, col, el, row, spacer, text, text_input};

use crate::export_ui;
use crate::mascot::{self, GeniusSlotId};
use crate::table_ui;
use crate::theme::{
    LayoutTier, SCROLLBAR_GUTTER, TY_BRAND, TY_CARD_TITLE, TY_EYEBROW, TY_HERO, TY_LABEL, TY_MONO,
    TY_MONO_SM, ViewportLayout, action_button, brand_emblem_tile, calm_heading, card_col,
    check_row, choice_card, contract_meter, cta_shadow_color, depth_badge, drill_chip, glint_dot,
    hard_shadow, health_ring_gauge, hero_card_col, icon_action_button, icon_arrow_left,
    icon_arrow_right, icon_arrow_up, icon_chevron_right, icon_close, icon_drawer_chevron,
    icon_home, icon_only_button, icon_split, list_rule, modal_backdrop, modal_card,
    pane_scroll_key, pill, rgba, screentone_shape, section_heading, small_tag, status_badge,
    verdict_tone_colors, vscroll, vscroll_keyed, with_alpha,
};
use crate::{OpticalLens, State, UnlockIntent};

/// Full-bleed AnchorGenius Inkwake Dark-Navy Brand Topbar.
/// Shows unmistakable Active Crawl identity when viewing a crawl, or clean Hub chrome on Crawls Home.
pub fn top_brand_bar(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let nav_bg = if s.dark {
        Rgba8::rgb(0x03, 0x0C, 0x16)
    } else {
        Rgba8::rgb(0x0B, 0x1F, 0x3A)
    };
    let cream = Rgba8::rgb(0xF7, 0xF4, 0xEC);
    let navy = Rgba8::rgb(0x0B, 0x1F, 0x3A);
    let sea_light = Rgba8::rgb(0x7F, 0xA8, 0xC9);
    let mist = Rgba8::rgb(0xB8, 0xCB, 0xDD);
    let good_bright = Rgba8::rgb(0x7F, 0xDC, 0xA8);
    let btn_border = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 0.20,
    };
    let btn_hover = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 0.12,
    };
    let pill_bg = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 0.08,
    };
    let pill_hover = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 0.14,
    };

    let nav_ctrl_shell = |key: &'static str, lbl: &str| {
        el().key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(32.0)
            .px(if vp.is_compact() { 9.0 } else { 12.0 })
            .center()
            .radius(8.0)
            .border(1.0, btn_border)
            .hover_fill(btn_hover)
    };
    let nav_ctrl_btn = |key: &'static str, lbl: &str| {
        nav_ctrl_shell(key, lbl).child(text(lbl).font(TY_LABEL).color(rgba(cream)))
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
            with_alpha(p.gold, 0.12),
            with_alpha(p.gold, 0.55),
            rgba(p.gold),
        ),
        CloudConnectionState::Connected {
            org_slug,
            plan_tier,
        } => (
            if vp.is_compact() {
                "Cloud".to_owned()
            } else {
                format!("Cloud: {org_slug} ({plan_tier})")
            },
            with_alpha(good_bright, 0.18),
            rgba(good_bright),
            rgba(good_bright),
        ),
    };

    let show_crawl_pill = vp.width >= 960.0 || vp.width < 820.0;
    let mut brand_wordmark = row()
        .key("brand-home-btn")
        .role("button")
        .label("Go to Crawls Hub")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .gap(9.0)
        .center_y()
        .px(4.0)
        .py(2.0)
        .radius(8.0)
        .hover_fill(btn_hover)
        .on_press(|s: &mut State| s.open_crawls_hub())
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
            el().h(20.0)
                .px(7.5)
                .center()
                .radius(999.0)
                .fill(with_alpha(p.gold, 0.20))
                .border(1.0, with_alpha(p.gold, 0.55))
                .child(text("CRAWL").font(TY_EYEBROW).color(rgba(p.gold))),
        );
    }
    if s.update_status.channel.is_dev() {
        brand_wordmark = brand_wordmark.child(
            el().key("dev-channel-badge")
                .h(20.0)
                .px(7.0)
                .center()
                .radius(999.0)
                .fill(rgba(p.gold))
                .border(1.0, rgba(navy))
                .child(text("DEV").font(TY_EYEBROW).color(rgba(navy))),
        );
    }

    let cloud_btn = el()
        .key("cloud-sync-btn")
        .role("button")
        .label(cloud_label.as_str())
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(32.0)
        .px(12.0)
        .center()
        .radius(999.0)
        .fill(cloud_bg)
        .border(1.0, cloud_border)
        .hover_fill(with_alpha(p.gold, 0.30))
        .on_press(|s: &mut State| s.open_connect_modal(UnlockIntent::General))
        .child(text(cloud_label).font(TY_LABEL).color(cloud_fg));

    // One gold keyline in both themes: cyan stays reserved for focal cards and links.
    let border_col = with_alpha(p.gold, if s.dark { 0.72 } else { 1.0 });
    let is_cold = s.cold_start_mode || s.active_run_id.is_none();

    if is_cold {
        let mut center_hub = row()
            .gap(10.0)
            .center_y()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .children((vp.width >= 520.0).then(|| {
                text("Crawls & Launchpad")
                    .font(TY_LABEL)
                    .color(rgba(mist))
                    .truncate()
            }));
        if let Some(run) = s.active_run() {
            let return_lbl = if vp.width >= 640.0 {
                let host = short_host_label(&run.start_url);
                center_hub = center_hub.child(el().w(1.0).h(18.0).fill(btn_border));
                format!("Return to {host} · Run #{}", run.id)
            } else {
                format!("Run #{}", run.id)
            };
            center_hub = center_hub.child(
                nav_ctrl_shell("return-active-crawl-btn", &return_lbl)
                    .child(
                        row()
                            .gap(7.0)
                            .center_y()
                            .child(text(return_lbl.clone()).font(TY_LABEL).color(rgba(cream)))
                            .child(icon_arrow_right(12.0, rgba(cream))),
                    )
                    .fill(pill_bg)
                    .on_press(|s: &mut State| s.return_to_active_crawl()),
            );
        }
        return row()
            .key("top-bar")
            .w_full()
            .h(54.0)
            .gap(12.0)
            .center_y()
            .justify_between()
            .px(16.0)
            .fill(rgba(nav_bg))
            .border_sides([0.0, 0.0, 2.5, 0.0], border_col)
            .child(brand_wordmark)
            .child(center_hub)
            .child(cloud_btn);
    }

    // Active Crawl Identity Pill: makes it immediately clear which crawl run is open and when it ran.
    let now_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    // A finished run with broken pages shows both facts: green status plus a coral error count.
    // The connected cloud button is wider, so it needs more room before the extra badge fits.
    let cloud_connected = !matches!(s.app.cloud_state(), CloudConnectionState::OfflineOss);
    let show_error_badge = vp.width >= if cloud_connected { 1400.0 } else { 1200.0 };
    let error_pages = if s.is_viewing_running_crawl() || s.running {
        0
    } else {
        s.sounding.verdict.status_4xx_5xx
    };
    let (host_lbl, run_meta, status_dot, status_txt) = if s.is_viewing_running_crawl() {
        let live = &s.live_crawl;
        let run_id = live.run_id.or(s.active_run_id).unwrap_or(0);
        let host = short_host_label(&live.start_url);
        let elapsed = crate::crawl_progress::format_elapsed_mmss(live.elapsed_secs(s.live_clock_secs));
        (
            host,
            format!(
                "Run #{run_id} · {}/{} pages · {} queued · {elapsed}",
                live.pages_crawled, live.max_pages, live.queued_urls
            ),
            rgba(p.gold),
            live.phase.short_label().to_owned(),
        )
    } else if let Some(run) = s.active_run() {
        let host = short_host_label(&run.start_url);
        let status_label = if s.running {
            "Crawling"
        } else if run.status.eq_ignore_ascii_case("completed") {
            "Completed"
        } else {
            run.status.as_str()
        };
        let dot = if s.running {
            rgba(p.gold)
        } else if error_pages > 0 && !show_error_badge {
            rgba(p.coral)
        } else {
            rgba(good_bright)
        };
        let ts_short = format_unix_ms_short(run.started_at_unix_ms);
        let ts_age = format_relative_unix_ms(run.started_at_unix_ms, now_unix_ms);
        (
            host,
            format!("Run #{} · {} pages · {} ({})", run.id, run.pages_crawled, ts_short, ts_age),
            dot,
            status_label.to_owned(),
        )
    } else {
        (
            short_host_label(&s.url_input.text),
            format!("{} pages", s.sounding.verdict.total_pages),
            rgba(good_bright),
            "Active".to_owned(),
        )
    };

    let desktop_bar = vp.width >= 880.0;
    let run_meta_el = if desktop_bar {
        text(run_meta)
            .font(TY_MONO_SM)
            .color(rgba(mist))
            .shrink()
            .truncate()
    } else {
        text(run_meta)
            .font(TY_MONO_SM)
            .color(rgba(mist))
            .grow(1.0)
            .shrink()
            .truncate()
    };

    let mut text_group = row()
        .items_baseline()
        .gap(8.0)
        .shrink()
        .min_w(0.0)
        .child(
            text(host_lbl)
                .font(TY_LABEL)
                .color(rgba(cream))
                .shrink()
                .truncate(),
        )
        .child(run_meta_el);
    if !desktop_bar {
        text_group = text_group.grow(1.0);
    }

    let mut active_pill = row()
        .key("active-crawl-pill")
        .role("button")
        .label("Switch crawl or start a new crawl")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(34.0)
        .max_w(620.0)
        .px(11.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(pill_bg)
        .border(1.0, btn_border)
        .hover_fill(pill_hover)
        .shrink()
        .min_w(0.0)
        .on_press(|s: &mut State| s.open_crawls_hub())
        .child(el().size(7.0, 7.0).radius(3.5).fill(status_dot))
        .child(text_group);
    if !desktop_bar {
        active_pill = active_pill.grow(1.0);
    }
    if vp.width >= 760.0 {
        active_pill = active_pill.child(
            el().h(20.0)
                .px(7.5)
                .center()
                .radius(4.0)
                .fill(if s.running {
                    with_alpha(p.gold, 0.22)
                } else {
                    with_alpha(good_bright, 0.16)
                })
                .child(
                    text(status_txt)
                        .font(TY_EYEBROW)
                        .color(if s.running { rgba(p.gold) } else { rgba(good_bright) }),
                ),
        );
    }
    if show_error_badge && error_pages > 0 {
        let coral_bright = Rgba8::rgb(0xFF, 0x8E, 0x7A);
        let plural = if error_pages == 1 { "" } else { "s" };
        active_pill = active_pill.child(
            el().h(20.0)
                .px(7.5)
                .center()
                .radius(4.0)
                .fill(with_alpha(coral_bright, 0.18))
                .child(
                    text(format!("{error_pages} error{plural}"))
                        .font(TY_EYEBROW)
                        .color(rgba(coral_bright)),
                ),
        );
    }

    let cta_bg = if s.running {
        rgba(p.coral)
    } else {
        rgba(p.gold)
    };
    let cta_fg = if s.running && !s.dark {
        rgba(cream)
    } else {
        rgba(navy)
    };
    let cta_lbl = if s.running { "Stop Crawl" } else { "Re-crawl" };

    let crawl_cta = el()
        .key("crawl-action")
        .role("button")
        .label(cta_lbl)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(32.0)
        .px(12.0)
        .center()
        .radius(8.0)
        .fill(cta_bg)
        .border(1.5, rgba(navy))
        .box_shadow(hard_shadow(2.0, 2.0, rgba(sea_light)))
        .hover_fill(cta_bg.brightness(1.08))
        .on_press(|s: &mut State| s.recrawl_active_site())
        .child(text(cta_lbl).font(TY_LABEL).color(cta_fg));

    let new_btn = nav_ctrl_btn(
        "new-crawl-btn",
        if vp.is_compact() { "+ New" } else { "+ New Crawl" },
    )
    .on_press(|s: &mut State| s.open_crawls_hub());

    let export_btn = nav_ctrl_btn("top-export-report-btn", "Export")
        .on_press(|s: &mut State| s.open_export_report_for_active_pane());

    if desktop_bar {
        row()
            .key("top-bar")
            .w_full()
            .h(54.0)
            .gap(10.0)
            .center_y()
            .px(16.0)
            .fill(rgba(nav_bg))
            .border_sides([0.0, 0.0, 2.5, 0.0], border_col)
            .child(brand_wordmark)
            .child(active_pill)
            .child(spacer())
            .child(crawl_cta)
            .child(new_btn)
            .child(export_btn)
            .child(cloud_btn)
    } else {
        col()
            .key("top-bar")
            .w_full()
            .gap(7.0)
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
                            .child(export_btn)
                            .child(cloud_btn),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(active_pill)
                    .child(crawl_cta),
            )
    }
}

/// Quiet Tier-2 Workspace Tab Bar directly under the Navy Brand Header.
/// Supports pinned Overview + closable Template/Page tabs + Split View controls.
pub fn workspace_tab_bar(
    s: &State,
    p: InkwakePalette,
    vp: ViewportLayout,
    compact_config_chip: bool,
) -> El {
    let bar_bg = with_alpha(p.sunk, if s.dark { 0.86 } else { 0.90 });
    let bar_border = with_alpha(p.line, if s.dark { 0.24 } else { 0.14 });
    let split_active = s.workspace.is_split() && vp.width >= 1040.0;

    let focused = s.workspace.focused_pane;
    let can_back = s.workspace.can_go_back(focused);
    let can_fwd = s.workspace.can_go_forward(focused);

    let nav_arrow = |key: &'static str, is_back: bool, a11y: &'static str, enabled: bool| {
        let icon_color = if enabled {
            rgba(p.ink)
        } else {
            with_alpha(p.muted, 0.34)
        };
        let glyph = if is_back {
            icon_arrow_left(13.0, icon_color)
        } else {
            icon_arrow_right(13.0, icon_color)
        };
        el().key(key)
            .role("button")
            .label(a11y)
            .focusable(enabled)
            .cursor(if enabled {
                Cursor::Pointer
            } else {
                Cursor::Default
            })
            .h(24.0)
            .w(26.0)
            .center()
            .radius(6.0)
            .fill(if enabled {
                rgba(p.panel)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if enabled {
                    with_alpha(p.line, if s.dark { 0.34 } else { 0.22 })
                } else {
                    with_alpha(p.line_soft, if s.dark { 0.22 } else { 0.26 })
                },
            )
            .hover_fill(if enabled {
                rgba(p.sea_soft)
            } else {
                Color::TRANSPARENT
            })
            .child(glyph)
    };

    let home_crawls_btn = row()
        .key("ws-home-crawls")
        .role("button")
        .label("All Crawls & Dashboard Home")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(24.0)
        .px(8.5)
        .gap(5.0)
        .center_y()
        .radius(6.0)
        .fill(rgba(p.panel))
        .border(1.2, with_alpha(p.sea, if s.dark { 0.55 } else { 0.42 }))
        .hover_fill(rgba(p.sea_soft))
        .on_press(|s: &mut State| s.open_crawls_hub())
        .child(icon_home(13.0, rgba(p.sea)))
        .child(text("Crawls").font(TY_LABEL).color(rgba(p.sea)));

    let nav_capsule = row()
        .gap(4.0)
        .center_y()
        .child(
            nav_arrow("ws-nav-back", true, "Back (Alt+Left)", can_back).on_press(
                move |s: &mut State| {
                    let pane = s.workspace.focused_pane;
                    s.go_back_in_pane(pane);
                },
            ),
        )
        .child(
            nav_arrow("ws-nav-forward", false, "Forward (Alt+Right)", can_fwd).on_press(
                move |s: &mut State| {
                    let pane = s.workspace.focused_pane;
                    s.go_forward_in_pane(pane);
                },
            ),
        );

    let mut tab_strip = row()
        .key("ws-tab-strip")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .child(home_crawls_btn)
        .child(nav_capsule)
        .child(
            el().w(1.0)
                .h(14.0)
                .fill(with_alpha(p.line, if s.dark { 0.28 } else { 0.18 })),
        );

    let max_tabs_visible = if vp.width < 520.0 {
        1
    } else if vp.width < 680.0 {
        2
    } else if vp.width < 900.0 {
        4
    } else if vp.width < 1040.0 {
        5
    } else {
        8
    };

    // The focused tab always stays in view: it takes the last slot when it sits further right.
    let focused_tab_idx = {
        let focused_id = match focused {
            PaneSlot::Primary => Some(s.workspace.primary_tab_id),
            PaneSlot::Secondary => s.workspace.secondary_tab_id,
        };
        s.workspace
            .tabs
            .iter()
            .position(|t| Some(t.id) == focused_id)
            .unwrap_or(0)
    };
    let shown_tabs = s.workspace.tabs.iter().enumerate().filter(|(idx, _)| {
        if focused_tab_idx < max_tabs_visible {
            *idx < max_tabs_visible
        } else {
            *idx + 1 < max_tabs_visible || *idx == focused_tab_idx
        }
    });

    for (_, tab) in shown_tabs {
        let tid = tab.id;
        let in_primary = s.workspace.primary_tab_id == tid;
        let in_secondary = s.workspace.secondary_tab_id == Some(tid);
        let is_focused = (s.workspace.focused_pane == PaneSlot::Primary && in_primary)
            || (s.workspace.focused_pane == PaneSlot::Secondary && in_secondary);
        let is_visible = in_primary || (split_active && in_secondary);

        let dot_rgb = match &tab.route {
            WorkspaceRoute::Overview => p.sea,
            WorkspaceRoute::Hub { .. } => p.sea,
            WorkspaceRoute::Template { .. } => p.gold,
            WorkspaceRoute::Page { status_code, .. } => {
                if *status_code >= 400 {
                    p.coral
                } else if *status_code >= 300 {
                    p.warn
                } else {
                    p.good
                }
            }
            WorkspaceRoute::Ledger { .. } => p.ink2,
        };

        let mut tab_el = row()
            .key(format!("ws-tab-{tid}"))
            .min_w(0.0)
            .h(24.0)
            .px(8.0)
            .gap(5.5)
            .center_y()
            .radius(6.0)
            .fill(if is_focused || is_visible {
                rgba(p.panel)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if is_focused {
                    with_alpha(p.sea, if s.dark { 0.65 } else { 0.50 })
                } else if is_visible {
                    with_alpha(p.line, if s.dark { 0.28 } else { 0.18 })
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(rgba(p.panel));

        if split_active && (in_primary || in_secondary) {
            let slot_tag = if in_primary && in_secondary {
                "L/R"
            } else if in_primary {
                "L"
            } else {
                "R"
            };
            tab_el = tab_el.child(
                el().px(4.0)
                    .py(0.5)
                    .radius(3.0)
                    .fill(if is_focused {
                        rgba(p.sea_soft)
                    } else {
                        rgba(p.sunk)
                    })
                    .child(
                        text(slot_tag)
                            .font(TY_EYEBROW)
                            .color(if is_focused {
                                rgba(p.sea)
                            } else {
                                rgba(p.muted)
                            }),
                    ),
            );
        }

        let title_str = tab.route.tab_title();
        let max_w = if tab.pinned {
            90.0
        } else if vp.width < 520.0 {
            96.0
        } else if vp.width < 900.0 {
            125.0
        } else {
            175.0
        };
        // Tabs give way before they run under the controls on the right; the focused one stays whole.
        if !is_focused {
            tab_el = tab_el.shrink();
        }
        let label_btn = row()
            .key(format!("ws-tab-select-{tid}"))
            .shrink()
            .min_w(0.0)
            .role("button")
            .label(format!("Switch to tab {title_str}"))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .gap(5.0)
            .center_y()
            .on_press(move |s: &mut State| s.select_tab(tid))
            .child(el().size(6.0, 6.0).radius(3.0).fill(rgba(dot_rgb)))
            .child(
                text(title_str)
                    .font(TY_LABEL)
                    .color(if is_focused {
                        rgba(p.ink)
                    } else if is_visible {
                        rgba(p.ink2)
                    } else {
                        rgba(p.muted)
                    })
                    .max_w(max_w)
                    .truncate(),
            );

        tab_el = tab_el.child(label_btn);

        if !tab.pinned {
            tab_el = tab_el.child(
                el().key(format!("ws-tab-close-{tid}"))
                    .role("button")
                    .label("Close tab")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .size(16.0, 16.0)
                    .center()
                    .radius(4.0)
                    .hover_fill(rgba(p.coral_soft))
                    .on_press(move |s: &mut State| s.close_tab(tid))
                    .child(icon_close(10.0, rgba(p.muted))),
            );
        }

        tab_strip = tab_strip.child(tab_el);
    }

    if s.workspace.tabs.len() > max_tabs_visible {
        let next_tab_id = s.workspace.tabs[(focused_tab_idx + 1) % s.workspace.tabs.len()].id;
        tab_strip = tab_strip.child(
            el().key("ws-tab-more")
                .role("button")
                .label("Show the next tab")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(24.0)
                .px(6.0)
                .center()
                .radius(6.0)
                .hover_fill(rgba(p.panel))
                .on_press(move |s: &mut State| s.select_tab(next_tab_id))
                .child(
                    text(format!("+{}", s.workspace.tabs.len() - max_tabs_visible))
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        );
    }

    let mut right = row().gap(6.0).center_y();

    if compact_config_chip {
        let mode_short = match s.crawl_config.matching_preset() {
            Some(CrawlPreset::Conservative) => "SAFE",
            Some(CrawlPreset::Balanced) => "BALANCED",
            Some(CrawlPreset::Fast) => "FAST",
            Some(CrawlPreset::Unlimited) => "UNLIM",
            None => "CUSTOM",
        };
        let chip_txt = if vp.width < 680.0 {
            mode_short.to_owned()
        } else {
            format!(
                "{mode_short} · {:.1}/s · {}p",
                s.crawl_config.requests_per_second, s.crawl_config.max_pages
            )
        };
        right = right.child(
            el().key("compact-config-pill")
                .role("button")
                .label("Configure crawl profile")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(24.0)
                .px(8.5)
                .center()
                .radius(6.0)
                .fill(rgba(p.panel))
                .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
                .hover_fill(rgba(p.sea_soft))
                .on_press(|s: &mut State| s.open_config_modal())
                .child(text(chip_txt).font(TY_MONO_SM).color(rgba(p.muted))),
        );
    }

    if vp.width >= 1040.0 {
        if split_active {
            right = right
                .child(
                    action_button("ws-split-swap", "Swap", false, p)
                        .h(24.0)
                        .px(8.5)
                        .on_press(|s: &mut State| s.workspace.swap_panes()),
                )
                .child(
                    pill("ws-split-toggle", "Split ON", true, p.sea, p.sea_soft, p)
                        .h(24.0)
                        .px(8.5)
                        .on_press(|s: &mut State| s.toggle_split()),
                );
        } else {
            right = right.child(
                icon_action_button("ws-split-toggle", |c| icon_split(12.0, c), "Split", false, p)
                    .h(24.0)
                    .px(8.5)
                    .on_press(|s: &mut State| s.toggle_split()),
            );
        }
    }

    row()
        .key("workspace-tab-bar")
        .w_full()
        .h(34.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .justify_between()
        .fill(bar_bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], bar_border)
        .child(tab_strip)
        .child(right)
}

/// Shared Structural Up-Level Path Bar for Level 1 (Template) and Level 2 (Page) views.
/// Full clickable hierarchy: `Crawls Home > Active Crawl (Site Summary) > Template > Current Page`.
pub fn structural_path_bar(
    s: &State,
    route: &WorkspaceRoute,
    via_url: Option<&str>,
    pane: PaneSlot,
    p: InkwakePalette,
    vp: ViewportLayout,
    right_actions: El,
) -> El {
    let mut left = row()
        .gap(6.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0);

    if route.parent().is_some() {
        left = left.child(
            row()
                .key("pane-up-btn")
                .role("button")
                .label("Go up one level")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(24.0)
                .px(8.0)
                .gap(4.5)
                .center_y()
                .radius(6.0)
                .fill(Color::TRANSPARENT)
                .border(1.0, with_alpha(p.line, if s.dark { 0.28 } else { 0.18 }))
                .hover_fill(rgba(p.sunk))
                .on_press(move |s: &mut State| s.go_up_in_pane(pane))
                .child(icon_arrow_up(12.5, rgba(p.ink2)))
                .child(text("Up").font(TY_LABEL).color(rgba(p.ink2))),
        );
    }

    let chev_c = with_alpha(p.muted, 0.55);

    // Full clickable breadcrumb root back to Crawls Dashboard Home
    if !vp.is_compact() {
        left = left
            .child(
                row()
                    .key("crumb-crawls-home")
                    .role("button")
                    .label("Go to Crawls Home")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .h(24.0)
                    .px(6.0)
                    .gap(4.5)
                    .center_y()
                    .radius(5.0)
                    .fill(Color::TRANSPARENT)
                    .hover_fill(rgba(p.sea_soft))
                    .on_press(|s: &mut State| s.open_crawls_hub())
                    .child(icon_home(12.5, rgba(p.sea)))
                    .child(text("Crawls").font(TY_MONO_SM).color(rgba(p.sea))),
            )
            .child(icon_chevron_right(11.0, chev_c));
    }

    let active_host = s
        .active_run()
        .map(|r| short_host_label(&r.start_url))
        .filter(|h| !h.is_empty());

    let crumbs = route.structural_path();
    for (idx, crumb) in crumbs.into_iter().enumerate() {
        let show_current = !vp.is_compact() || idx == 0;
        if crumb.is_current && !show_current {
            continue;
        }
        if idx > 0 {
            left = left.child(icon_chevron_right(11.0, chev_c));
        }
        let display_lbl = if idx == 0 && !crumb.is_current {
            active_host
                .clone()
                .unwrap_or_else(|| crumb.label.clone())
        } else {
            crumb
                .label
                .strip_prefix("Template: ")
                .unwrap_or(&crumb.label)
                .to_owned()
        };
        if crumb.is_current {
            left = left.child(
                text(display_lbl)
                    .font(TY_LABEL)
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            );
        } else {
            let target = crumb.target;
            left = left.child(
                el().key(format!("crumb-{idx}"))
                    .role("button")
                    .label(format!("Go to {display_lbl}"))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .h(24.0)
                    .px(6.0)
                    .center()
                    .radius(5.0)
                    .fill(Color::TRANSPARENT)
                    .hover_fill(rgba(p.sea_soft))
                    .shrink()
                    .min_w(0.0)
                    .on_press(move |s: &mut State| s.navigate_crumb_in_pane(pane, target.clone()))
                    .child(
                        text(display_lbl)
                            .font(TY_MONO_SM)
                            .color(rgba(p.sea))
                            .truncate(),
                    ),
            );
        }
    }

    if let Some(via) = via_url
        && vp.width >= 640.0
    {
        let via_owned = via.to_owned();
        let via_short = short_url_path(via);
        left = left.child(
            el().key("pane-via-jump")
                .role("button")
                .label(format!("Return to {via_short}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(24.0)
                .px(6.5)
                .center()
                .radius(5.0)
                .fill(with_alpha(p.gold, 0.14))
                .border(1.0, with_alpha(p.gold, 0.40))
                .hover_fill(rgba(p.gold_soft))
                .on_press(move |s: &mut State| {
                    s.open_page_by_url_in_pane(pane, &via_owned, OpenHint::ReplacePane);
                })
                .child(
                    text(format!("via {via_short}"))
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink2))
                        .max_w(140.0)
                        .truncate(),
                ),
        );
    }

    row()
        .key("structural-path-bar")
        .w_full()
        .h(26.0)
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(left)
        .child(right_actions)
}

/// Slim Split Pane Focus Bar shown only inside Split View frames.
pub fn split_pane_header(
    slot_lbl: &'static str,
    route_title: &str,
    is_focused: bool,
    pane: PaneSlot,
    dark: bool,
    p: InkwakePalette,
) -> El {
    let mut bar = row()
        .key("split-pane-head")
        .w_full()
        .h(22.0)
        .px(6.0)
        .gap(6.0)
        .center_y()
        .justify_between()
        .radius(6.0)
        .fill(if is_focused {
            rgba(p.sea_soft)
        } else {
            rgba(if dark { p.sunk } else { p.panel })
        })
        .child(
            row()
                .key("split-pane-focus")
                .role("button")
                .label(format!("Focus {slot_lbl}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .on_press(move |s: &mut State| s.workspace.focus_pane(pane))
                .child(
                    el().size(6.0, 6.0).radius(3.0).fill(if is_focused {
                        rgba(p.sea)
                    } else {
                        rgba(p.muted)
                    }),
                )
                .child(
                    text(slot_lbl)
                        .font(TY_EYEBROW)
                        .color(if is_focused {
                            rgba(p.sea)
                        } else {
                            rgba(p.muted)
                        }),
                )
                .child(
                    text(route_title.to_owned())
                        .font(TY_MONO_SM)
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                ),
        );

    if pane == PaneSlot::Secondary {
        bar = bar.child(
            el().key("split-pane-close")
                .role("button")
                .label("Close split pane")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(5.0)
                .h(18.0)
                .center()
                .radius(4.0)
                .hover_fill(rgba(p.coral_soft))
                .on_press(|s: &mut State| s.workspace.close_split())
                .child(icon_close(10.0, rgba(p.muted))),
        );
    }

    bar
}

/// Compact signed delta bar rendered above Split View whenever two Pages are open side-by-side.
pub fn page_comparison_delta_bar(
    delta: &PageComparisonDelta,
    dark: bool,
    p: InkwakePalette,
    vp: ViewportLayout,
) -> El {
    // One quiet figure per metric. Only the number carries a tone.
    let figure = |lbl: &'static str, val: String, tone: Rgba8| {
        row()
            .gap(5.0)
            .center_y()
            .child(text(lbl).font(TY_EYEBROW).color(rgba(p.muted)))
            .child(text(val).font(TY_MONO_SM).color(rgba(tone)))
    };
    let tone = |diff: i64, more_is_good: bool, bad: Rgba8| {
        if diff == 0 {
            p.muted
        } else if (diff > 0) == more_is_good {
            p.good
        } else {
            bad
        }
    };

    let signed = |diff: i64| {
        if diff == 0 {
            "0".to_owned()
        } else {
            format!("{diff:+}")
        }
    };

    let ttfb = delta.ttfb_diff_ms;
    let words = delta.word_diff;
    let depth = delta.depth_diff as i64;
    let inlinks = delta.inlinks_diff as i64;
    let issues = delta.issues_diff as i64;
    let mut figures = row()
        .gap(14.0)
        .center_y()
        .child(figure("TTFB", format!("{}ms", signed(ttfb)), tone(ttfb, false, p.coral)))
        .child(figure("WORDS", signed(words), tone(words, true, p.warn)))
        .child(figure("DEPTH", signed(depth), tone(depth, false, p.warn)))
        .child(figure("INLINKS", signed(inlinks), tone(inlinks, true, p.warn)))
        .child(figure("ISSUES", signed(issues), tone(issues, false, p.coral)));

    if delta.left_gsc_clicks.is_some() || delta.right_gsc_clicks.is_some() {
        let diff = delta.right_gsc_clicks.unwrap_or(0) as i64
            - delta.left_gsc_clicks.unwrap_or(0) as i64;
        figures = figures.child(figure("CLICKS", signed(diff), tone(diff, true, p.warn)));
    }

    let left_short = short_url_path(&delta.left_url);
    let right_short = short_url_path(&delta.right_url);
    let same_url_runs =
        delta.left_url == delta.right_url && delta.left_run_id != delta.right_run_id;
    let (title, subject) = if same_url_runs {
        (
            format!("Run #{} against #{}", delta.right_run_id, delta.left_run_id),
            left_short,
        )
    } else {
        (
            "Right against left".to_owned(),
            format!("{right_short} against {left_short}"),
        )
    };

    let mut lead = row()
        .gap(8.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(icon_split(12.0, rgba(p.sea)))
        .child(text(title).font(TY_LABEL).color(rgba(p.ink)));
    if vp.width >= 1220.0 {
        lead = lead.child(
            text(subject)
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .grow(1.0)
                .shrink()
                .truncate(),
        );
    }

    let mut line = row()
        .w_full()
        .min_h(24.0)
        .gap(14.0)
        .center_y()
        .child(lead)
        .child(figures);
    if vp.width >= 1140.0 {
        line = line.child(
            action_button("delta-swap-btn", "Swap sides", false, p)
                .h(24.0)
                .px(8.0)
                .on_press(|s: &mut State| s.workspace.swap_panes()),
        );
    }
    card_col("page-comparison-delta", dark, p)
        .w_full()
        .px(12.0)
        .py(6.0)
        .child(line)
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
                .border(1.0, with_alpha(accent_rgb, 0.55))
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
            row()
                .key(format!("ribbon-weir-{idx}"))
                .role("button")
                .label(format!("Remove weir {pat}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(22.0)
                .px(7.0)
                .gap(6.0)
                .center_y()
                .radius(5.0)
                .fill(rgba(p.warn_soft))
                .border(1.0, with_alpha(p.warn, 0.45))
                .on_press(move |s: &mut State| s.remove_weir(&pat_rm))
                .child(
                    text(format!("Weir: {pat}"))
                        .font(TY_MONO_SM)
                        .color(rgba(p.warn))
                        .max_w(180.0)
                        .truncate(),
                )
                .child(icon_close(9.0, rgba(p.warn))),
        );
    }

    let quick_preset = |preset: CrawlPreset, lbl: &'static str| {
        let on = active_preset == Some(preset);
        el().key(format!("ribbon-preset-{}", preset.short_label()))
            .role("button")
            .label(preset.label())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(22.0)
            .px(8.0)
            .center()
            .radius(5.0)
            .fill(if on {
                rgba(p.panel)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if on {
                    with_alpha(p.line, if s.dark { 0.34 } else { 0.22 })
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(rgba(p.panel))
            .on_press(move |s: &mut State| s.apply_preset(preset))
            .child(
                text(lbl)
                    .font(TY_LABEL)
                    .color(if on { rgba(p.ink) } else { rgba(p.muted) }),
            )
    };

    // One recessed track makes the three presets read as a single choice.
    let speed_track = row()
        .gap(2.0)
        .center_y()
        .padding(2.0)
        .radius(7.0)
        .fill(with_alpha(p.line, if s.dark { 0.10 } else { 0.06 }))
        .child(quick_preset(CrawlPreset::Conservative, "Safe"))
        .child(quick_preset(CrawlPreset::Balanced, "Balanced"))
        .child(quick_preset(CrawlPreset::Fast, "Fast"));

    let speed_controls = row()
        .gap(8.0)
        .center_y()
        .child(text("CRAWL SPEED").font(TY_EYEBROW).color(rgba(p.muted)))
        .child(speed_track)
        .child(
            action_button("open-config-modal", "Configure...", false, p)
                .h(26.0)
                .px(9.0)
                .on_press(|s: &mut State| s.open_config_modal()),
        );

    let ribbon_bg = with_alpha(p.sunk, if s.dark { 0.72 } else { 0.78 });
    let ribbon_border = with_alpha(p.line, if s.dark { 0.22 } else { 0.13 });

    if vp.width >= 920.0 {
        row()
            .key("crawl-config-ribbon")
            .w_full()
            .px(11.0)
            .py(3.5)
            .gap(10.0)
            .center_y()
            .justify_between()
            .radius(8.0)
            .fill(ribbon_bg)
            .border(1.0, ribbon_border)
            .child(left_side)
            .child(speed_controls)
    } else {
        col()
            .key("crawl-config-ribbon")
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(6.0)
            .radius(8.0)
            .fill(ribbon_bg)
            .border(1.0, ribbon_border)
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

/// Tier 1 Hero: Unified Verdict & Vitals Sheet (ONE bold Inkwake cel sheet instead of 5 separate boxes).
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

    let hair = with_alpha(p.line, if s.dark { 0.22 } else { 0.14 });
    let tone_dot = if s.dark {
        with_alpha(p.sea, 0.10)
    } else {
        with_alpha(p.ink, 0.055)
    };

    let watch_state = mascot::watch_status_state(
        v.tone,
        s.running,
        s.sync_in_progress,
        v.total_pages,
    );
    let watch_resolved = mascot::resolve_slot(GeniusSlotId::WatchStatus, watch_state);
    let mut verdict_copy = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(3.0)
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(glint_dot(p))
                .child(text("SITE HEALTH").font(TY_EYEBROW).color(rgba(p.ink2)))
                .child(
                    el().px(6.5)
                        .py(1.5)
                        .radius(5.0)
                        .fill(badge_bg)
                        .border(1.0, badge_fg)
                        .child(text(badge_txt).font(TY_EYEBROW).color(badge_fg)),
                ),
        )
        .child(
            text(v.headline.clone())
                .font(TY_LABEL)
                .color(rgba(p.ink))
                .w_full()
                .wrap(),
        );
    // A three-line headline takes the hint's slot, so the sheet keeps one height on every site.
    if s.show_mascot && (!vp.is_side_by_side() || v.headline.chars().count() <= 90) {
        verdict_copy = verdict_copy.child(
            text(watch_resolved.hint)
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w_full()
                .truncate(),
        );
    }

    let mut verdict_zone = row()
        .key("kpi-health-card")
        .grow(if vp.is_side_by_side() { 2.1 } else { 1.0 })
        .shrink()
        .min_w(0.0)
        .px(14.0)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .shape_with(move |size, _| screentone_shape(size, tone_dot, 8.0, 1.0))
        .child(health_ring_gauge(v.health_score, v.tone, s.dark, p))
        .child(verdict_copy);
    if vp.width >= 520.0
        && let Some((_, plate)) = mascot::slot_plate_if_enabled(
            s.show_mascot,
            GeniusSlotId::WatchStatus,
            watch_state,
            s.dark,
            if vp.width >= 980.0 { 50.0 } else { 42.0 },
        )
    {
        verdict_zone = verdict_zone.child(plate.key("mascot-verdict"));
    }

    let mut http_bar = row()
        .grow(1.0)
        .h(6.0)
        .radius(3.0)
        .clip_rounded(3.0)
        .fill(rgba(p.sunk));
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

    let pages_vital = col()
        .key("kpi-pages-card")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(12.0)
        .py(8.0)
        .gap(2.0)
        .justify_center()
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
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(text(v.total_pages.to_string()).font(TY_HERO).color(rgba(p.ink)))
                .child(http_bar),
        )
        .child(
            text(format!(
                "{} templates · {} err",
                v.total_templates, v.status_4xx_5xx
            ))
            .font(TY_MONO_SM)
            .color(rgba(p.muted))
            .truncate(),
        );

    let depth_vital = col()
        .key("kpi-depth-card")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(12.0)
        .py(8.0)
        .gap(2.0)
        .justify_center()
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
        .child(
            text(format!("{} pages at D4+ deep", v.deep_d4_plus))
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .truncate(),
        );

    let speed_vital = col()
        .key("kpi-speed-card")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(12.0)
        .py(8.0)
        .gap(2.0)
        .justify_center()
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
    let causes_vital = col()
        .key("kpi-causes-card")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(12.0)
        .py(8.0)
        .gap(2.0)
        .justify_center()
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
        .child(
            text(cause_sub)
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .truncate(),
        );

    let v_sep = || el().w(1.0).h(54.0).fill(hair);
    let h_sep = || el().w_full().h(1.0).fill(hair);

    let sheet = hero_card_col("verdict-strip", s.dark, p).w_full();

    if vp.is_side_by_side() {
        sheet.child(
            row()
                .w_full()
                .min_h(76.0)
                .center_y()
                .child(verdict_zone)
                .child(v_sep())
                .child(pages_vital)
                .child(v_sep())
                .child(depth_vital)
                .child(v_sep())
                .child(speed_vital)
                .child(v_sep())
                .child(causes_vital),
        )
    } else if vp.width >= 960.0 {
        sheet
            .child(verdict_zone.w_full())
            .child(h_sep())
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(pages_vital)
                    .child(v_sep())
                    .child(depth_vital)
                    .child(v_sep())
                    .child(speed_vital)
                    .child(v_sep())
                    .child(causes_vital),
            )
    } else {
        sheet
            .child(verdict_zone.w_full())
            .child(h_sep())
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(pages_vital)
                    .child(v_sep())
                    .child(depth_vital),
            )
            .child(h_sep())
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(speed_vital)
                    .child(v_sep())
                    .child(causes_vital),
            )
    }
}

/// Diagnostic Rail: calm supporting container on Healthy sites; urgency spotlight when Critical/Warning exists.
pub fn verdict_proof_rail(s: &State, p: InkwakePalette, vp: ViewportLayout, pane: PaneSlot) -> El {
    let causes_sheet = Arc::new(sheet_root_causes(&s.sounding));
    let causes_spec = s.table_view_spec("site-causes");
    let causes_filtered = apply_table_view(&causes_sheet, causes_spec);
    let cause_count = s.sounding.root_causes.len();
    let count_lbl = if causes_spec.has_user_controls() {
        format!("{}/{}", causes_filtered.matching_rows, causes_filtered.total_rows)
    } else if cause_count == 1 {
        "1 cause".to_owned()
    } else {
        format!("{cause_count} causes")
    };
    let has_urgent = s
        .sounding
        .root_causes
        .iter()
        .any(|c| c.severity != IssueSeverity::Info);

    // Beside the cards the header is one line: title, controls and a drill chip that carries the count.
    let one_line = vp.is_side_by_side() && !causes_spec.has_user_controls();
    let chip_lbl = if one_line { cause_count.to_string() } else { count_lbl.clone() };
    let (chip_tone, chip_soft) = if has_urgent {
        (p.coral, p.coral_soft)
    } else {
        (p.sea, p.sea_soft)
    };
    let issues_hub_chip = drill_chip(
        "card-open-hub-issues",
        &chip_lbl,
        &format!("Open Issues Hub ({count_lbl})"),
        chip_tone,
        chip_soft,
    )
    .on_press(move |s: &mut State| {
        s.open_hub_in_pane(pane, CrawlHub::Issues, None, OpenHint::Auto);
    });
    let heading = if one_line { "Root Causes" } else { "Root Causes & X-Ray" };
    let title_btn = el()
        .key("card-title-hub-issues")
        .role("button")
        .label("Open Issues & Root Causes Hub")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .px(4.0)
        .py(1.5)
        .radius(5.0)
        .shrink()
        .min_w(0.0)
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |s: &mut State| {
            s.open_hub_in_pane(pane, CrawlHub::Issues, None, OpenHint::Auto);
        })
        .child(if has_urgent {
            section_heading(heading, p)
        } else {
            calm_heading(heading, p)
        });
    let controls = table_ui::table_controls(
        "exp-ov-causes",
        "site-causes",
        "Root Causes & X-Ray",
        causes_sheet.clone(),
        ChartExportKind::RootCauses,
        Vec::new(),
        one_line,
        s,
        p,
    );
    let head_row = row()
        .key("rail-tabs")
        .w_full()
        .gap(6.0)
        .center_y()
        .justify_between()
        .child(title_btn);
    let header = if one_line {
        head_row.child(
            row()
                .key("rail-hub-actions")
                .gap(5.0)
                .center_y()
                .child(controls)
                .child(issues_hub_chip),
        )
    } else {
        col()
            .w_full()
            .gap(6.0)
            .child(head_row.child(issues_hub_chip))
            .child(row().key("rail-hub-actions").w_full().child(controls))
    };

    let active_strip = table_ui::active_filters_strip(
        "exp-ov-causes",
        "site-causes",
        "Root Causes & X-Ray",
        causes_sheet,
        causes_filtered.total_rows,
        causes_filtered.matching_rows,
        s,
        p,
    );

    // Same inset as the cards beside it, so all headers share one line.
    let pad = if vp.is_side_by_side() && vp.height < 720.0 { 10.0 } else { vp.card_pad() };
    let mut card = card_col("verdict-proof-rail", s.dark, p)
        .padding(pad)
        .gap(8.0)
        .child(header)
        .child(causes_and_xray_body(
            s,
            &causes_filtered.matching_row_indices,
            active_strip,
            p,
            vp,
            pane,
        ));

    if vp.is_side_by_side() {
        card = card.w(vp.rail_width()).h_full().min_h(0.0);
    } else {
        card = card.w_full();
    }
    card
}

fn causes_and_xray_body(
    s: &State,
    matching_indices: &[usize],
    active_strip: Option<El>,
    p: InkwakePalette,
    vp: ViewportLayout,
    pane: PaneSlot,
) -> El {
    let causes = &s.sounding.root_causes;
    let causes_spec = s.table_view_spec("site-causes");
    let visible_causes: Vec<&RootCause> = matching_indices
        .iter()
        .filter_map(|&idx| causes.get(idx))
        .collect();
    let selected = s
        .selected_cause_id
        .as_deref()
        .and_then(|id| visible_causes.iter().copied().find(|c| c.id == id))
        .or_else(|| visible_causes.first().copied())
        .or_else(|| {
            s.selected_cause_id
                .as_deref()
                .and_then(|id| causes.iter().find(|c| c.id == id))
        })
        .or_else(|| causes.first());

    let mut stack_col = col().key("cause-stack").w_full().gap(4.0);
    if let Some(strip) = active_strip {
        stack_col = stack_col.child(strip);
    }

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
    } else if visible_causes.is_empty() {
        stack_col = stack_col.child(
            el().key("causes-filtered-empty")
                .w_full()
                .padding(10.0)
                .radius(radius::SM)
                .fill(rgba(p.sunk))
                .child(
                    text("No root causes match the active filters.")
                        .font(type_::LABEL)
                        .color(rgba(p.muted))
                        .w_full()
                        .wrap(),
                ),
        );
    } else {
        let row_limit = if causes_spec.has_user_controls() { 12 } else { 3 };
        for cause in visible_causes.into_iter().take(row_limit) {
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
                    with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }),
                )
            };

            // The URL count lives on the second line, so only extra signals sit beside the title.
            let meta_right = if cause.gsc_clicks_at_risk > 0 {
                Some(format!("{} clk", cause.gsc_clicks_at_risk))
            } else if cause.is_regression {
                Some("NEW".to_owned())
            } else {
                None
            };

            let mut cause_el = col()
                .key(format!("cause-card-{}", cause.rank))
                .role("button")
                .label(cause.title.as_str())
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(9.0)
                .py(5.0)
                .gap(2.0)
                .radius(8.0)
                .fill(card_bg)
                .border(
                    if is_gold_lead && is_selected {
                        1.5
                    } else {
                        1.0
                    },
                    if is_gold_lead && is_selected {
                        rgba(p.line)
                    } else if is_selected {
                        with_alpha(p.sea, 0.50)
                    } else {
                        card_border
                    },
                )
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
                                .child(if is_gold_lead {
                                    glint_dot(p)
                                } else {
                                    el().size(7.0, 7.0).radius(4.0).fill(dot_color)
                                })
                                .child(
                                    text(format!("#{} {}", cause.rank, cause.title))
                                        .font(type_::LABEL)
                                        .color(rgba(p.ink))
                                        .grow(1.0)
                                        .shrink()
                                        .truncate(),
                                ),
                        )
                        .children(meta_right.map(|meta| {
                            text(meta)
                                .font(type_::LABEL)
                                .color(if cause.is_regression { rgba(p.coral) } else { rgba(p.sea) })
                        })),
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
                );
            if is_gold_lead && is_selected {
                cause_el = cause_el.box_shadow(hard_shadow(2.0, 2.0, cta_shadow_color(s.dark, p)));
            }
            stack_col = stack_col.child(cause_el);
        }
    }

    if vp.is_side_by_side() {
        let mut content = col()
            .w_full()
            .pr(4.0)
            .gap(6.0)
            .child(stack_col);

        if let Some(cause) = selected {
            content = content.child(proof_bench_for_cause(s, cause, pane, p));
        }
        if let Some(quick) = quick_jump_highlights(s, pane, p) {
            content = content.child(quick);
        }

        let mut rail_inner = col()
            .key("causes-rail-inner")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(8.0)
            .child(vscroll_keyed(
                content.grow(1.0).shrink().min_h(0.0),
                pane_scroll_key("xray-scroll-body", pane),
                p,
            ));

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
            left_col = left_col.child(proof_bench_for_cause(s, cause, pane, p));
        }

        let mut right_col = col().grow(1.0).shrink().min_w(0.0).gap(10.0);
        if let Some(quick) = quick_jump_highlights(s, pane, p) {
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
        stack = stack.child(proof_bench_for_cause(s, cause, pane, p));
    }
    if let Some(quick) = quick_jump_highlights(s, pane, p) {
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

    let is_urgent = cause.severity != IssueSeverity::Info;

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
                        is_urgent,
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

fn proof_bench_for_cause(
    s: &State,
    cause: &RootCause,
    pane: PaneSlot,
    p: InkwakePalette,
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

    let xray_title = if is_sitewide {
        format!("SITE X-RAY · {} templates", s.sounding.templates.len())
    } else {
        format!("TEMPLATE X-RAY · {}", cause.template_id)
    };

    let (scope_label, scope_color) = match cause.severity {
        IssueSeverity::Info => (
            "Info",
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
        .px(10.0)
        .py(8.0)
        .gap(4.0)
        .radius(9.0)
        .fill(rgba(p.sunk))
        .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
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

    // Failing checks lead, so the reason for the X-Ray is visible without scrolling.
    let mut meters = [
        ("m-title", "<title>", contract.title_ok_pct),
        ("m-h1", "<h1>", contract.h1_ok_pct),
        ("m-canon", "<canonical>", contract.canonical_ok_pct),
        ("m-index", "Indexable", contract.indexable_ok_pct),
        ("m-meta", "Meta desc", contract.meta_desc_ok_pct),
        ("m-alt", "Images alt", contract.alt_text_ok_pct),
    ];
    meters.sort_by_key(|&(_, _, pct)| pct >= 95.0);
    let mut meter_col = col().key("contract-meters").w_full().gap(1.0);
    for (key, label, pct) in meters {
        meter_col = meter_col.child(contract_meter(key, label, pct, p));
    }
    box_col = box_col.child(meter_col);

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
                                    icon_only_button("scrub-prev", |c| icon_arrow_left(11.0, c), "Previous sample", p)
                                        .on_press(move |s: &mut State| {
                                            s.sample_scrub_idx =
                                                s.sample_scrub_idx.wrapping_add(count - 1) % count;
                                        }),
                                )
                                .child(
                                    icon_only_button("scrub-next", |c| icon_arrow_right(11.0, c), "Next sample", p)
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
                        .on_press(move |s: &mut State| {
                            s.open_page_in_pane(pane, sample_id, OpenHint::Auto);
                        })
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
fn quick_jump_highlights(s: &State, pane: PaneSlot, p: InkwakePalette) -> Option<El> {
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
                .border(1.0, with_alpha(p.line, 0.14))
                .hover_fill(rgba(p.sea_soft))
                .on_press(move |s: &mut State| s.open_page_in_pane(pane, pid, OpenHint::Auto))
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
            .padding(9.0)
            .gap(6.0)
            .radius(9.0)
            .fill(rgba(p.sunk))
            .border(1.0, with_alpha(p.line, if s.dark { 0.20 } else { 0.12 }))
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .child(text("QUICK INSPECT").font(TY_EYEBROW).color(rgba(p.muted)))
                    .child(
                        text("Page Detail")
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
                    .h(25.0)
                    .px(6.0)
                    .center()
                    .radius(6.0)
                    .fill(rgba(p.panel))
                    .border(1.0, with_alpha(p.gold, if s.dark { 0.35 } else { 0.45 }))
                    .hover_fill(rgba(p.gold_soft))
                    .on_press(move |s: &mut State| s.open_connect_modal(intent))
                    .child(text(label).font(TY_MONO_SM).color(rgba(p.ink2)).truncate())
            };
            col()
                .key("open-connect-card")
                .w_full()
                .padding(9.0)
                .gap(6.0)
                .radius(9.0)
                .fill(with_alpha(p.gold, if s.dark { 0.09 } else { 0.13 }))
                .border(1.0, with_alpha(p.gold, if s.dark { 0.32 } else { 0.42 }))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .child(
                            text("Cloud Unlocks · 0 fetch credits")
                                .font(TY_LABEL)
                                .color(rgba(p.ink2)),
                        )
                        .child(text("Optional").font(TY_MONO_SM).color(rgba(p.muted))),
                )
                .child(
                    row()
                        .w_full()
                        .gap(5.0)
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
                text("Search demand, link bridges, and Cloud MCP are on.")
                    .font(type_::LABEL)
                    .color(rgba(p.ink2))
                    .w_full()
                    .wrap(),
            ),
    }
}

/// Zoom Level 3: Pull-Up Scoped Virtualized 100k+ Row Ledger (only mounts when expanded;
/// when collapsed, its toggle lives cleanly inside the single unified `optical_bezel`).
pub fn scoped_ledger_drawer(s: &State, p: InkwakePalette, vp: ViewportLayout) -> Option<El> {
    if !s.ledger_open {
        return None;
    }
    // Narrow windows keep status, URL and health. The other columns return from 760pt up.
    let compact = vp.is_compact();
    let connected = !matches!(s.app.cloud_state(), CloudConnectionState::OfflineOss);
    let spec = s.table_view_spec("url-ledger");
    let use_filtered = spec.has_user_controls();
    let shown_count = if use_filtered {
        s.ledger_filtered_indices.len()
    } else {
        s.slice.rows.len()
    };

    let ttfb_scope_label = format_ttfb_range(s.ledger_min_ttfb_ms, s.ledger_max_ttfb_ms);
    let mut scope_parts: Vec<String> = Vec::new();
    if let Some(tpl) = s.ledger_template_scope.as_ref() {
        scope_parts.push(tpl.clone());
    }
    if let Some(code) = s.ledger_issue_scope.as_ref() {
        scope_parts.push(code.clone());
    }
    if let Some(ttfb) = ttfb_scope_label.as_ref() {
        scope_parts.push(format!("TTFB {ttfb}"));
    }
    let scope_desc = if scope_parts.is_empty() {
        "All crawled URLs".to_owned()
    } else {
        scope_parts.join(" · ")
    };
    let modal_title = format!("Scoped URL Ledger ({scope_desc})");

    // Pass exact SQL StatusFilter + toolbar search directly to ChartExportKind::UrlLedger so
    // Ok2xx (redirect_hops = 0), Redirect3xx (redirect_hops > 0 OR 3xx), and combined toolbar +
    // modal search match the visible UI rows 1:1 on the full DB dataset.
    let mut export_spec = spec.clone();
    let mut context_filters: Vec<(String, String)> = Vec::new();
    match s.filter {
        StatusFilter::All => {}
        StatusFilter::Ok2xx => {
            context_filters.push(("Status Filter".to_owned(), "2xx OK (no redirects)".to_owned()));
        }
        StatusFilter::Redirect3xx => {
            context_filters.push(("Status Filter".to_owned(), "3xx Redirects".to_owned()));
        }
        StatusFilter::ClientError4xx => {
            context_filters.push(("Status Filter".to_owned(), "4xx Client Errors".to_owned()));
        }
        StatusFilter::ServerError5xx => {
            context_filters.push(("Status Filter".to_owned(), "5xx Server Errors".to_owned()));
        }
        StatusFilter::WithIssues => {
            context_filters.push(("Status Filter".to_owned(), "With Issues".to_owned()));
        }
    }
    if let Some(ttfb) = ttfb_scope_label {
        context_filters.push(("TTFB Range".to_owned(), ttfb));
    }
    let ledger_search = s.search_input.text.trim();
    let ledger_search_opt = if ledger_search.is_empty() {
        None
    } else {
        context_filters.push(("Ledger Search".to_owned(), ledger_search.to_owned()));
        Some(ledger_search.to_owned())
    };
    if export_spec.sort.is_none() {
        let mapped_sort = match s.sort {
            SortColumn::Id => None,
            SortColumn::Status => Some((0usize, "Status")),
            SortColumn::Url => Some((1usize, "URL")),
            SortColumn::Depth => Some((3usize, "Depth")),
            SortColumn::ResponseTime => Some((4usize, "TTFB (ms)")),
            SortColumn::WordCount => Some((5usize, "Words")),
            SortColumn::Issues => Some((9usize, "Issues")),
        };
        if let Some((col_idx, col_name)) = mapped_sort {
            export_spec.sort = Some(TableSortSpec {
                column_index: col_idx,
                column_name: col_name.to_owned(),
                descending: s.descending,
            });
        }
    }
    let export_spec = export_spec.with_context_filters(context_filters);

    let ledger_note = if use_filtered {
        format!("{shown_count} of {} URLs · {scope_desc}", s.slice.total_matching)
    } else {
        format!("{} URLs · {scope_desc}", s.slice.total_matching)
    };

    let dock_header = row()
        .key("ledger-dock-bar")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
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
                .min_w(0.0)
                .child(text("URL Ledger").font(TY_CARD_TITLE).color(rgba(p.ink)))
                .child(
                    text(ledger_note)
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(
                    if s.ledger_template_scope.is_some()
                        || s.ledger_issue_scope.is_some()
                        || s.ledger_min_ttfb_ms.is_some()
                        || s.ledger_max_ttfb_ms.is_some()
                    {
                        action_button("ledger-clear-scope", "All Site URLs", false, p)
                            .h(24.0)
                            .px(8.0)
                            .on_press(|s: &mut State| s.clear_ledger_scope())
                    } else {
                        el().size(1.0, 1.0)
                    },
                )
                .child(
                    action_button("close-ledger-btn", "Hide", false, p)
                        .h(24.0)
                        .px(8.0)
                        .on_press(|s: &mut State| s.ledger_open = false),
                ),
        );

    // Lazy Filter button: builds capped 2,000-row modal preview sheet ONLY when clicked,
    // keeping 10k-row virtual scrolling at zero per-frame sheet allocation overhead.
    let active_filters = spec.active_filter_count();
    let has_sort = spec.sort.is_some();
    let filter_active = active_filters > 0 || has_sort;
    let filter_label = if active_filters > 0 && has_sort {
        format!("Filter ({active_filters}) · Sort")
    } else if active_filters > 0 {
        format!("Filter ({active_filters})")
    } else if has_sort {
        "Sorted".to_owned()
    } else {
        "Filter".to_owned()
    };
    let initial_col = spec
        .column_filters
        .first()
        .map(|f| f.column_index)
        .or_else(|| spec.sort.as_ref().map(|st| st.column_index))
        .unwrap_or(0);
    let modal_title_btn = modal_title.clone();
    let filter_fg = if filter_active {
        rgba(p.sea)
    } else {
        rgba(p.ink2)
    };
    let filter_bg = if filter_active {
        rgba(p.sea_soft)
    } else {
        rgba(p.sunk)
    };
    let filter_border = if filter_active {
        with_alpha(p.sea, if s.dark { 0.85 } else { 0.65 })
    } else {
        with_alpha(p.line_soft, 0.45)
    };
    let ledger_filter_btn = row()
        .key("exp-ledger-filter-btn")
        .role("button")
        .label(format!("Sort and filter {modal_title}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(22.0)
        .px(7.5)
        .gap(4.0)
        .center_y()
        .radius(6.0)
        .fill(filter_bg)
        .border(1.0, filter_border)
        .hover_fill(rgba(p.sea_soft))
        .on_press(move |st: &mut State| {
            let cap = st.slice.rows.len().min(2_000);
            let sheet = sheet_url_ledger(
                st.ledger_template_scope.as_deref(),
                st.ledger_issue_scope.as_deref(),
                &st.slice.rows[..cap],
            );
            st.open_table_filter_modal(
                "url-ledger".to_owned(),
                modal_title_btn.clone(),
                sheet,
                initial_col,
            );
        })
        .child(table_ui::icon_funnel(11.0, filter_fg))
        .child(text(filter_label).font(TY_MONO_SM).color(filter_fg));

    let ledger_controls = row()
        .key("exp-ledger-table-controls")
        .gap(5.0)
        .center_y()
        .child(ledger_filter_btn)
        .child(export_ui::chart_export_bar_filtered(
            "exp-ledger",
            ChartExportKind::UrlLedger {
                template_scope: s.ledger_template_scope.clone(),
                issue_scope: s.ledger_issue_scope.clone(),
                status_filter: s.filter,
                search: ledger_search_opt,
                min_ttfb_ms: s.ledger_min_ttfb_ms,
                max_ttfb_ms: s.ledger_max_ttfb_ms,
            },
            export_spec,
            p,
        ));

    let col_funnel_btn = |col_idx: usize, col_name: &'static str| {
        let is_filtered = spec.column_filter(col_idx).is_some();
        let title_owned = modal_title.clone();
        let funnel_fg = if is_filtered {
            rgba(p.ink)
        } else {
            with_alpha(p.muted, 0.72)
        };
        el().key(format!("ledger-filt-c{col_idx}"))
            .role("button")
            .label(format!("Filter column {col_name}"))
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .size(16.0, 16.0)
            .center()
            .radius(4.0)
            .fill(if is_filtered {
                rgba(p.gold_soft)
            } else {
                Color::TRANSPARENT
            })
            .border(
                if is_filtered { 1.0 } else { 0.0 },
                if is_filtered {
                    rgba(p.gold)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(rgba(p.sea_soft))
            .on_press(move |st: &mut State| {
                let cap = st.slice.rows.len().min(2_000);
                let sheet = sheet_url_ledger(
                    st.ledger_template_scope.as_deref(),
                    st.ledger_issue_scope.as_deref(),
                    &st.slice.rows[..cap],
                );
                st.open_table_filter_modal(
                    "url-ledger".to_owned(),
                    title_owned.clone(),
                    sheet,
                    col_idx,
                );
            })
            .child(table_ui::icon_funnel(9.5, funnel_fg))
    };

    let sort_header_cell = |key: &'static str,
                            lbl: &'static str,
                            lbl_caps: &'static str,
                            col_id: SortColumn,
                            sheet_col: usize,
                            sheet_col_name: &'static str,
                            w: Option<f32>,
                            g: Option<f32>| {
        let (is_sorted, desc) = match &spec.sort {
            Some(ts) => (ts.column_index == sheet_col, ts.descending),
            None => (s.sort == col_id, s.descending),
        };
        let sort_btn = el()
            .key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .on_press(move |st: &mut State| {
                if st.table_view_spec("url-ledger").sort.is_some() {
                    st.clear_table_sort("url-ledger");
                }
                st.toggle_sort(col_id);
            })
            .child(table_ui::sort_label(
                lbl_caps,
                is_sorted.then_some(desc),
                rgba(if is_sorted { p.sea } else { p.muted }),
            ));
        let mut cell = row()
            .gap(2.0)
            .center_y()
            .min_w(0.0)
            .child(sort_btn)
            .child(col_funnel_btn(sheet_col, sheet_col_name));
        if let Some(width) = w {
            cell = cell.w(width);
        }
        if let Some(grow) = g {
            cell = cell.grow(grow).shrink();
        }
        cell
    };

    let title_sorted = spec
        .sort
        .as_ref()
        .filter(|ts| ts.column_index == 11)
        .map(|ts| ts.descending);
    let title_header_cell = row()
        .gap(2.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(
            el().key("sort-Title")
                .role("button")
                .label("Sort by Title")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .on_press(|st: &mut State| {
                    st.toggle_table_sort("url-ledger", 11, "Title", false);
                })
                .child(table_ui::sort_label(
                    "TITLE",
                    title_sorted,
                    rgba(if title_sorted.is_some() { p.sea } else { p.muted }),
                )),
        )
        .child(col_funnel_btn(11, "Title"));

    let mut header = row()
        .key("ledger-table-header")
        .w_full()
        .h(28.0)
        .pl(10.0)
        .pr(10.0 + SCROLLBAR_GUTTER)
        .gap(10.0)
        .center_y()
        .fill(rgba(p.sunk))
        .radius(6.0)
        .child(sort_header_cell(
            "sort-Status",
            "Status",
            "STATUS",
            SortColumn::Status,
            0,
            "Status",
            Some(70.0),
            None,
        ))
        .child(sort_header_cell(
            "sort-URL",
            "URL",
            "URL",
            SortColumn::Url,
            1,
            "URL",
            None,
            Some(1.6),
        ));
    if !compact {
        header = header
        .child(title_header_cell)
        .child(sort_header_cell(
            "sort-Depth",
            "Depth",
            "DEPTH",
            SortColumn::Depth,
            3,
            "Depth",
            Some(60.0),
            None,
        ))
        .child(sort_header_cell(
            "sort-TTFB",
            "TTFB",
            "TTFB",
            SortColumn::ResponseTime,
            4,
            "TTFB (ms)",
            Some(64.0),
            None,
        ))
        .child(sort_header_cell(
            "sort-Words",
            "Words",
            "WORDS",
            SortColumn::WordCount,
            5,
            "Words",
            Some(66.0),
            None,
        ));
    }
    if connected && !compact {
        header = header.child(text("CLICKS").font(TY_EYEBROW).color(rgba(p.muted)).w(54.0));
    }
    header = header.child(sort_header_cell(
        "sort-Health",
        "Health",
        "HEALTH",
        SortColumn::Issues,
        9,
        "Issues",
        Some(68.0),
        None,
    ));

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
    } else if use_filtered && s.ledger_filtered_indices.is_empty() {
        el().key("empty-ledger-filtered")
            .w_full()
            .grow(1.0)
            .center()
            .child(
                text("No URLs match the active column filters.")
                    .font(type_::LABEL)
                    .color(rgba(p.muted)),
            )
    } else {
        let count = shown_count;
        let version = s
            .rows_version
            .wrapping_mul(31)
            .wrapping_add(s.table_view_version);
        let rows_list = col()
            .key("url-rows")
            .w_full()
            .gap(2.0)
            .growth(GrowthSpec::default())
            .virtual_rows(
                count,
                34.0,
                move |s: &State, i| {
                    let row_idx = if use_filtered {
                        s.ledger_filtered_indices.get(i).copied().unwrap_or(0)
                    } else {
                        i
                    };
                    let id = s
                        .slice
                        .rows
                        .get(row_idx)
                        .map(|r| r.id)
                        .unwrap_or(i as i64);
                    Cow::Owned(format!("url-row-{id}"))
                },
                move |s: &State, i| {
                    let row_idx = if use_filtered {
                        s.ledger_filtered_indices.get(i).copied().unwrap_or(0)
                    } else {
                        i
                    };
                    let item = &s.slice.rows[row_idx.min(s.slice.rows.len() - 1)];
                    let selected = s.selected_page_id == Some(item.id);
                    ledger_row(item, &ledger_url_label(s, &item.url), selected, connected, compact, p)
                },
            )
            .virtual_rows_version(version);

        vscroll(
            col()
                .key("url-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .child(rows_list),
            p,
        )
    };

    let search = text_input(&s.search_input, type_::BODY)
        .single_line()
        .key("search-input")
        .label("Filter scoped URLs")
        .placeholder("Filter URL or title...", rgba(p.muted))
        .color(rgba(p.ink))
        .h(26.0)
        .px(9.0)
        .py(4.5)
        .radius(8.0)
        .fill(rgba(p.paper))
        .border(1.0, with_alpha(p.line, if s.dark { 0.34 } else { 0.22 }))
        .focus_border(rgba(p.gold))
        .on_edit(|s: &mut State| &mut s.search_input);
    let ledger_toolbar = if compact {
        col()
            .w_full()
            .gap(6.0)
            .child(row().w_full().child(dock_header))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(ledger_controls)
                    .child(search.w(0.0).grow(1.0).min_w(0.0)),
            )
    } else {
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(dock_header)
            .child(ledger_controls)
            .child(search.w(210.0))
    };

    let mut panel = col()
        .key("scoped-ledger-panel")
        .w_full()
        .h(if use_filtered { 254.0 } else { 222.0 } + if compact { 34.0 } else { 0.0 })
        .px(12.0)
        .pt(9.0)
        .pb(8.0)
        .gap(6.0)
        .radius(12.0)
        .fill(rgba(p.panel))
        .border(1.2, with_alpha(p.line, if s.dark { 0.44 } else { 0.34 }))
        .child(ledger_toolbar)
        .child(header);

    if use_filtered {
        let title_lazy = modal_title;
        if let Some(strip) = table_ui::active_filters_strip_lazy(
            "exp-ledger",
            "url-ledger",
            s.slice.rows.len(),
            shown_count,
            s,
            p,
            move |st: &mut State| {
                let cap = st.slice.rows.len().min(2_000);
                let sheet = sheet_url_ledger(
                    st.ledger_template_scope.as_deref(),
                    st.ledger_issue_scope.as_deref(),
                    &st.slice.rows[..cap],
                );
                st.open_table_filter_modal(
                    "url-ledger".to_owned(),
                    title_lazy.clone(),
                    sheet,
                    0,
                );
            },
        ) {
            panel = panel.child(strip);
        }
    }

    Some(panel.child(rows_area))
}

/// Path only for pages on the crawled host. Pages on another host keep the host in view.
fn ledger_url_label(s: &State, url: &str) -> String {
    let same_host = s
        .active_run()
        .is_some_and(|r| short_host_label(&r.start_url) == short_host_label(url));
    if same_host { short_url_path(url) } else { url.to_owned() }
}

fn ledger_row(
    item: &PageRow,
    url_label: &str,
    selected: bool,
    connected: bool,
    compact: bool,
    p: InkwakePalette,
) -> El {
    let id = item.id;
    let title = item.title.as_deref().unwrap_or("(no title)");
    let health = if item.critical_count > 0 {
        small_tag(format!("{} iss", item.issues_count.max(item.critical_count)), p.coral, p.coral_soft)
    } else if item.issues_count > 0 {
        small_tag(format!("{} iss", item.issues_count), p.warn, p.warn_soft)
    } else {
        text("OK").font(TY_MONO_SM).color(rgba(p.good))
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
        .radius(6.0)
        .fill(if selected {
            rgba(p.sea_soft)
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if selected {
                rgba(p.sea)
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(rgba(if selected { p.sea_soft } else { p.sunk }))
        .on_press(move |s: &mut State| {
            let target_pane = s.workspace.focused_pane;
            s.open_page_in_pane(target_pane, id, OpenHint::Auto);
        })
        .child(el().w(70.0).child(status_badge(item.status_code, item.redirect_hops, p)))
        .child(
            text(url_label.to_owned())
                .font(TY_MONO)
                .color(rgba(p.ink))
                .grow(1.6)
                .shrink()
                .truncate(),
        );
    if compact {
        return r.child(el().w(68.0).child(health));
    }
    r = r
        .child(
            text(title.to_owned())
                .font(TY_LABEL)
                .color(rgba(p.ink2))
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(el().w(60.0).child(depth_badge(
            &format!("D{}", item.depth),
            false,
            item.depth >= 4,
            p,
        )))
        .child(
            text(format!("{}ms", item.response_time_ms))
                .font(TY_MONO_SM)
                .color(if item.response_time_ms >= 800 {
                    rgba(p.coral)
                } else if item.response_time_ms >= 400 {
                    rgba(p.warn)
                } else {
                    rgba(p.muted)
                })
                .w(64.0),
        )
        .child(
            text(format!("{}w", item.word_count))
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .w(66.0),
        );

    if connected {
        let clicks = item
            .overlay
            .as_ref()
            .and_then(|o| o.gsc_clicks_28d)
            .map(|c| c.to_string())
            .unwrap_or_else(|| "-".to_owned());
        r = r.child(text(clicks).font(TY_MONO_SM).color(rgba(p.sea)).w(54.0));
    }

    r.child(el().w(68.0).child(health))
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
        .child(text("LENS").font(TY_EYEBROW).color(rgba(p.muted)).pr(4.0))
        .child(lens_btn("lens-structure", "Structure", OpticalLens::Structure, p.sea, p.sea_soft))
        .child(lens_btn("lens-hydration", "Hydration", OpticalLens::Hydration, p.sea, p.sea_soft))
        .child(lens_btn("lens-flow", "Flow", OpticalLens::Flow, p.sea, p.sea_soft))
        .child(lens_btn("lens-demand", "Demand", OpticalLens::Demand, p.gold, p.gold_soft))
        .child(lens_btn("lens-bridges", "Bridges", OpticalLens::Bridges, p.gold, p.gold_soft));

    let mut timeline = row()
        .key("living-timeline")
        .gap(4.0)
        .center_y()
        .child(text("RUNS").font(TY_EYEBROW).color(rgba(p.muted)).pr(4.0));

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

    let ledger_open = s.ledger_open;
    let ledger_lbl = format!("Ledger ({})", s.slice.total_matching);
    let right_tools = row()
        .gap(6.0)
        .center_y()
        .child(timeline)
        .child(
            el().w(1.0)
                .h(16.0)
                .fill(with_alpha(p.line, if s.dark { 0.28 } else { 0.18 })),
        )
        .child(
            icon_action_button(
                "toggle-ledger-btn",
                move |c| icon_drawer_chevron(11.0, ledger_open, c),
                &ledger_lbl,
                ledger_open,
                p,
            )
            .h(26.0)
            .px(9.0)
            .on_press(|s: &mut State| s.ledger_open = !s.ledger_open),
        )
        .child(
            action_button(
                "export-csv-btn",
                if s.csv_picker_open { "Saving..." } else { "CSV" },
                false,
                p,
            )
            .h(26.0)
            .px(8.0)
            .on_press(|s: &mut State| s.export_current_csv()),
        )
        .child(
            action_button("bezel-export-report-btn", "Report", false, p)
                .h(26.0)
                .px(8.0)
                .on_press(|s: &mut State| s.open_export_report_for_active_pane()),
        );

    let bezel_bg = with_alpha(p.sunk, if s.dark { 0.72 } else { 0.78 });
    let bezel_border = with_alpha(p.line, if s.dark { 0.24 } else { 0.15 });

    if vp.width >= 960.0 {
        row()
            .key("optical-bezel")
            .w_full()
            .px(11.0)
            .py(5.0)
            .center_y()
            .justify_between()
            .radius(9.0)
            .fill(bezel_bg)
            .border(1.0, bezel_border)
            .child(lenses)
            .child(right_tools)
    } else {
        col()
            .key("optical-bezel")
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(6.0)
            .radius(9.0)
            .fill(bezel_bg)
            .border(1.0, bezel_border)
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
                    .single_line()
                    .key(key)
                    .label(lbl)
                    .color(rgba(p.ink))
                    .w_full()
                    .h(34.0)
                    .px(9.0)
                    .py(8.0)
                    .radius(radius::SM)
                    .fill(rgba(p.sunk))
                    .border(1.0, with_alpha(p.line_soft, 0.50))
                    .focus_border(rgba(p.sea))
                    .on_edit(setter),
            )
    };

    let active_preset = s.crawl_config.matching_preset();
    let preset_card = |preset: CrawlPreset, desc: &'static str| {
        choice_card(
            format!("cfg-preset-{}", preset.short_label()),
            preset.short_label(),
            desc,
            None,
            active_preset == Some(preset),
            p,
        )
        .label(preset.label())
        .on_press(move |s: &mut State| s.apply_preset(preset))
    };
    let toggle = |key: &'static str, lbl: &'static str, on: bool, handler: fn(&mut State)| {
        check_row(key, lbl, on, p).on_press(handler)
    };

    // The tag names the profile that is really active, not always the safe one.
    let (profile_txt, profile_fg, profile_bg) = match active_preset {
        Some(CrawlPreset::Conservative) => ("Safe defaults active".to_owned(), p.good, p.good_soft),
        Some(preset) => (format!("{} active", preset.short_label()), p.sea, p.sea_soft),
        None => ("Custom limits active".to_owned(), p.sea, p.sea_soft),
    };

    let modal_w = (vp.width - 32.0).clamp(320.0, 640.0);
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

    let card = modal_card("config-modal-card", modal_w, vp.is_compact(), s.dark, p)
        .role("dialog")
        .label("Crawl configuration and speed")
        .modal(true, |s: &mut State| s.config_modal_open = false)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(section_heading("Crawl Configuration & Speed", p))
                .child(small_tag(profile_txt, profile_fg, profile_bg)),
        )
        .child(
            text("AnchorGenius Crawl starts slow, so it never overloads a small server or trips a firewall. Pick a faster preset when you crawl your own site.")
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
                .child(toggle(
                    "cfg-robots-toggle",
                    "robots.txt",
                    s.crawl_config.respect_robots,
                    |s| s.crawl_config.respect_robots = !s.crawl_config.respect_robots,
                ))
                .child(toggle(
                    "cfg-sitemaps-toggle",
                    "XML sitemaps",
                    s.crawl_config.discover_sitemaps,
                    |s| s.crawl_config.discover_sitemaps = !s.crawl_config.discover_sitemaps,
                ))
                .child(toggle(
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
                        .single_line()
                        .key("cfg-weir-input")
                        .label("Weir exclude pattern")
                        .placeholder("Add Weir exclude pattern (e.g. ?sort= or /tag/)", rgba(p.muted))
                        .color(rgba(p.ink))
                        .grow(1.0)
                        .h(34.0)
                        .px(9.0)
                        .py(8.0)
                        .radius(radius::SM)
                        .fill(rgba(p.sunk))
                        .border(1.0, with_alpha(p.line_soft, 0.50))
                        .focus_border(rgba(p.sea))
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

    modal_backdrop("config-modal-backdrop", card)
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
                    .single_line()
                    .key(key)
                    .label(lbl)
                    .placeholder(placeholder, rgba(p.muted))
                    .color(rgba(p.ink))
                    .w_full()
                    .h(36.0)
                    .px(10.0)
                    .py(9.0)
                    .radius(radius::SM)
                    .fill(rgba(p.sunk))
                    .border(1.0, with_alpha(p.line_soft, 0.50))
                    .focus_border(rgba(p.sea))
                    .on_edit(setter),
            )
    };

    let connected = !matches!(s.app.cloud_state(), CloudConnectionState::OfflineOss);
    let welcome_state = mascot::welcome_state(connected);
    let welcome_resolved = mascot::resolve_slot(GeniusSlotId::Welcome, welcome_state);
    let mut header_row = row().w_full().gap(12.0).center_y();
    if !vp.is_compact()
        && let Some((_, plate)) = mascot::slot_plate_if_enabled(
            s.show_mascot,
            GeniusSlotId::Welcome,
            welcome_state,
            s.dark,
            66.0,
        )
    {
        header_row = header_row.child(plate.key("mascot-connect-welcome"));
    }
    let mut header_copy = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(5.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(
                    text(s.connect_intent.title())
                        .font(type_::TITLE)
                        .color(rgba(p.ink)),
                )
                .child(small_tag("0 fetch credits".to_owned(), p.ink2, p.sunk)),
        )
        .child(
            text(s.connect_intent.subtitle())
                .font(type_::LABEL)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        );
    if s.show_mascot {
        header_copy = header_copy.child(
            text(welcome_resolved.hint)
                .font(TY_MONO_SM)
                .color(rgba(p.sea))
                .w_full()
                .wrap(),
        );
    }
    header_row = header_row.child(header_copy);

    let modal_w = (vp.width - 32.0).clamp(320.0, 560.0);
    let website_field = field(
        "cloud-website",
        "Website ID",
        "1",
        &s.cloud_website_input,
        |s| &mut s.cloud_website_input,
    );
    let org_field = field(
        "cloud-org",
        "Organization Slug",
        "example-shop",
        &s.cloud_org_input,
        |s| &mut s.cloud_org_input,
    );
    let scope_fields = if vp.is_compact() {
        col().w_full().gap(12.0).child(website_field).child(org_field)
    } else {
        row()
            .w_full()
            .gap(10.0)
            .child(col().w(120.0).child(website_field))
            .child(col().grow(1.0).shrink().min_w(0.0).child(org_field))
    };

    let card = modal_card("connect-modal-card", modal_w, vp.is_compact(), s.dark, p)
        .role("dialog")
        .label("Connect AnchorGenius Cloud")
        .modal(true, |s: &mut State| s.connect_modal_open = false)
        .child(header_row)
        .child(field(
            "cloud-url",
            "AnchorGenius API URL",
            "https://anchorgenius.com",
            &s.cloud_url_input,
            |s| &mut s.cloud_url_input,
        ))
        .child(scope_fields)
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

    modal_backdrop("connect-modal-backdrop", card)
}

fn activity_level_color(level: ActivityLevel, p: InkwakePalette) -> Rgba8 {
    match level {
        ActivityLevel::Info => p.muted,
        ActivityLevel::Working => p.sea,
        ActivityLevel::Success => p.good,
        ActivityLevel::Warning => p.warn,
        ActivityLevel::Error => p.coral,
    }
}

fn activity_level_tag(level: ActivityLevel) -> &'static str {
    match level {
        ActivityLevel::Info => "INFO",
        ActivityLevel::Working => "ACTIVE",
        ActivityLevel::Success => "DONE",
        ActivityLevel::Warning => "WARN",
        ActivityLevel::Error => "ERROR",
    }
}

/// Persistent flush bottom Status Area: live operational status + Activity Log drawer toggle + Settings.
pub fn status_area_bar(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let latest = s.activity.latest();
    let is_working = s.running || s.verify_in_progress || s.sync_in_progress || s.csv_picker_open;

    let (dot_rgb, headline, tone_fg) = if let Some(err) = &s.error_line {
        (p.coral, err.clone(), rgba(p.coral))
    } else if s.running {
        (p.sea, s.status_line.clone(), rgba(p.ink))
    } else if let Some(entry) = latest {
        let fg = match entry.level {
            ActivityLevel::Error => rgba(p.coral),
            ActivityLevel::Warning => rgba(p.warn),
            ActivityLevel::Success => rgba(p.ink),
            ActivityLevel::Working => rgba(p.sea),
            ActivityLevel::Info => rgba(p.ink2),
        };
        (activity_level_color(entry.level, p), entry.title.clone(), fg)
    } else {
        (p.muted, s.status_line.clone(), rgba(p.muted))
    };

    let unread = s.activity.unread_count;
    let act_count_lbl = if unread > 0 && !s.activity_drawer_open {
        format!("Activity ({unread} new)")
    } else {
        format!("Activity ({})", s.activity.len())
    };
    let act_fg = if unread > 0 && !s.activity_drawer_open {
        rgba(p.sea)
    } else {
        rgba(p.muted)
    };

    let mut left_btn = row()
        .key("activity-toggle-btn")
        .role("button")
        .label("Toggle Activity Log")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(22.0)
        .px(7.0)
        .gap(7.0)
        .center_y()
        .radius(5.0)
        .fill(if s.activity_drawer_open {
            rgba(p.panel)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(rgba(p.panel))
        .on_press(|s: &mut State| s.toggle_activity_drawer())
        .child(
            el().size(7.5, 7.5)
                .radius(4.0)
                .fill(rgba(dot_rgb)),
        )
        .child(
            text(headline)
                .font(TY_MONO_SM)
                .color(tone_fg)
                .grow(1.0)
                .shrink()
                .truncate(),
        );

    if is_working {
        left_btn = left_btn.child(
            el().px(5.5)
                .py(1.0)
                .radius(4.0)
                .fill(rgba(p.sea_soft))
                .child(text("WORKING").font(TY_EYEBROW).color(rgba(p.sea))),
        );
    }

    left_btn = left_btn.child(
        row()
            .h(20.0)
            .px(7.0)
            .gap(5.0)
            .center_y()
            .radius(5.0)
            .fill(if unread > 0 && !s.activity_drawer_open {
                rgba(p.sea_soft)
            } else {
                rgba(p.paper)
            })
            .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
            .child(icon_drawer_chevron(10.0, s.activity_drawer_open, act_fg))
            .child(text(act_count_lbl).font(TY_MONO_SM).color(act_fg)),
    );

    let mut settings_inner = row().gap(5.0).center_y();
    if s.update_status.has_update() {
        settings_inner = settings_inner.child(
            el().key("settings-update-dot")
                .size(6.5, 6.5)
                .radius(3.5)
                .fill(rgba(p.gold))
                .border(1.0, rgba(p.ink)),
        );
    }
    settings_inner = settings_inner.child(
        text(if s.dark {
            "Settings · Dark"
        } else {
            "Settings · Light"
        })
        .font(TY_MONO_SM)
        .color(rgba(p.ink2)),
    );

    let settings_btn = el()
        .key("open-settings-btn")
        .role("button")
        .label("Open Settings and Appearance")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(20.0)
        .px(8.0)
        .center()
        .radius(5.0)
        .fill(if s.settings_modal_open {
            rgba(p.sea_soft)
        } else {
            rgba(p.panel)
        })
        .border(1.0, with_alpha(p.line, if s.dark { 0.24 } else { 0.14 }))
        .hover_fill(rgba(p.sea_soft))
        .on_press(|s: &mut State| s.settings_modal_open = !s.settings_modal_open)
        .child(settings_inner);

    let mut right = row().gap(8.0).center_y();
    if vp.width >= 960.0 {
        let ver_label = if s.update_status.channel.is_dev() {
            format!("v{APP_VERSION} · DEV · Rune")
        } else {
            format!("v{APP_VERSION} · Rune")
        };
        right = right.child(
            text(ver_label)
                .font(TY_MONO_SM)
                .color(rgba(p.muted)),
        );
    }
    right = right.child(settings_btn);

    let bar_bg = with_alpha(p.sunk, if s.dark { 0.90 } else { 0.92 });
    let bar_border = with_alpha(p.line, if s.dark { 0.24 } else { 0.15 });

    row()
        .key("status-bar")
        .w_full()
        .h(28.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .justify_between()
        .fill(bar_bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], bar_border)
        .child(left_btn)
        .child(right)
}

/// Expandable Activity & Operations Drawer docked cleanly right above the bottom Status Area.
pub fn activity_log_drawer(s: &State, p: InkwakePalette, _vp: ViewportLayout) -> Option<El> {
    if !s.activity_drawer_open {
        return None;
    }

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let divider = with_alpha(p.line_soft, 0.42);

    let mut list = col().w_full().gap(2.0);
    if s.activity.is_empty() {
        list = list.child(
            text("No activity recorded yet.")
                .font(TY_MONO_SM)
                .color(rgba(p.muted))
                .py(12.0),
        );
    } else {
        for (idx, entry) in s.activity.entries().iter().rev().enumerate() {
            if idx > 0 {
                list = list.child(el().w_full().h(1.0).fill(divider));
            }
            let tone = activity_level_color(entry.level, p);
            let mut text_col = col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(entry.title.clone())
                        .font(TY_LABEL)
                        .color(rgba(p.ink))
                        .truncate(),
                );
            if let Some(detail) = &entry.detail {
                text_col = text_col.child(
                    text(detail.clone())
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .truncate(),
                );
            }
            list = list.child(
                row()
                    .key(format!("activity-row-{}", entry.id))
                    .w_full()
                    .px(8.0)
                    .py(5.0)
                    .gap(8.0)
                    .center_y()
                    .child(el().size(7.0, 7.0).radius(3.5).fill(rgba(tone)))
                    .child(
                        el().w(48.0).child(
                            text(activity_level_tag(entry.level))
                                .font(TY_EYEBROW)
                                .color(rgba(tone)),
                        ),
                    )
                    .child(text_col)
                    .child(
                        text(entry.age_label(now_secs))
                            .font(TY_MONO_SM)
                            .color(rgba(p.muted)),
                    ),
            );
        }
    }

    Some(
        col()
            .key("activity-log-drawer")
            .w_full()
            .h(180.0)
            .px(12.0)
            .py(8.0)
            .gap(6.0)
            .fill(rgba(p.panel))
            .border_sides(
                [1.5, 0.0, 0.0, 0.0],
                with_alpha(p.line, if s.dark { 0.34 } else { 0.22 }),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(calm_heading("Activity & Operations Log", p))
                            .child(
                                text(format!("{} events", s.activity.len()))
                                    .font(TY_MONO_SM)
                                    .color(rgba(p.muted)),
                            ),
                    )
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(
                                action_button("activity-clear-btn", "Clear", false, p)
                                    .h(22.0)
                                    .px(8.0)
                                    .on_press(|s: &mut State| s.activity.clear()),
                            )
                            .child(
                                action_button("activity-hide-btn", "Hide", false, p)
                                    .h(22.0)
                                    .px(8.0)
                                    .on_press(|s: &mut State| s.activity_drawer_open = false),
                            ),
                    ),
            )
            .child(vscroll_keyed(
                list.pr(4.0).w_full().grow(1.0).shrink().min_h(0.0),
                "activity-log-scroll",
                p,
            )),
    )
}

/// Slim full-width notification ribbon shown beneath the top bar when a newer release exists on GitHub.
pub fn update_available_ribbon(s: &State, p: InkwakePalette, vp: ViewportLayout) -> Option<El> {
    if !s.update_status.should_show_ribbon() {
        return None;
    }
    let rel = s.update_status.available_release.as_ref()?;
    let version = rel.version.clone();
    let current = s.update_status.current_version.clone();
    let download_url = rel.download_url.clone();
    let release_url = rel.release_url.clone();
    let download_label = if s.update_status.channel.is_dev() {
        "View Release".to_owned()
    } else {
        rel.download_label.clone()
    };
    let primary_url = if s.update_status.channel.is_dev() {
        release_url.clone()
    } else {
        download_url.clone()
    };
    let show_notes_btn = !vp.is_compact() && primary_url != release_url;
    let headline = if s.update_status.channel.is_dev() {
        if vp.is_compact() {
            format!("Release v{version} (dev v{current}).")
        } else {
            format!("Release v{version} is available (running dev v{current}).")
        }
    } else if vp.is_compact() {
        format!("v{version} available (current v{current}).")
    } else {
        format!("AnchorGenius Crawl v{version} is available (you have v{current}).")
    };

    let bg = with_alpha(p.gold, if s.dark { 0.14 } else { 0.16 });
    let border_col = with_alpha(p.gold, if s.dark { 0.45 } else { 0.55 });
    let badge_bg = if s.dark {
        with_alpha(p.gold, 0.24)
    } else {
        rgba(p.ink)
    };
    let badge_fg = if s.dark {
        rgba(p.gold)
    } else {
        rgba(p.paper)
    };

    let mut left = row()
        .gap(8.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(
            el().px(6.5)
                .py(2.0)
                .radius(999.0)
                .fill(badge_bg)
                .child(text("UPDATE").font(TY_EYEBROW).color(badge_fg)),
        )
        .child(
            text(headline)
                .font(TY_LABEL)
                .color(rgba(p.ink))
                .shrink()
                .truncate(),
        );

    if vp.width >= 1120.0
        && let Some(ref highlights) = rel.highlights
    {
        left = left.child(
            text(highlights.clone())
                .font(TY_MONO_SM)
                .color(rgba(p.ink2))
                .grow(1.0)
                .shrink()
                .truncate(),
        );
    }

    let primary_cta = action_button("update-ribbon-download", download_label.as_str(), true, p)
        .h(24.0)
        .px(10.0)
        .on_press(move |st: &mut State, tx: &mut Tx| {
            st.open_release_url(&primary_url, tx);
        });

    let mut actions = row().gap(6.0).center_y().child(primary_cta);
    if show_notes_btn {
        actions = actions.child(
            action_button("update-ribbon-notes", "Release Notes", false, p)
                .h(24.0)
                .px(9.0)
                .on_press(move |st: &mut State, tx: &mut Tx| {
                    st.open_release_url(&release_url, tx);
                }),
        );
    }
    actions = actions.child(
        el().key("update-ribbon-dismiss")
            .role("button")
            .label("Dismiss update notice for this version")
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .size(24.0, 24.0)
            .center()
            .radius(6.0)
            .hover_fill(with_alpha(p.ink, 0.10))
            .on_press(|st: &mut State| st.dismiss_available_update())
            .child(icon_close(12.0, rgba(p.ink2))),
    );

    Some(
        row()
            .key("update-available-ribbon")
            .role("status")
            .label(format!("Update v{version} available"))
            .w_full()
            .h(36.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .justify_between()
            .fill(bg)
            .border_sides([0.0, 0.0, 1.0, 0.0], border_col)
            .child(left)
            .child(actions),
    )
}

/// Settings & Preferences Modal (Appearance Light/Dark, Navigation Policy, Updates, Default Crawl Profile).
pub fn settings_modal(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let modal_w = (vp.width - 32.0).clamp(320.0, 520.0);

    let option_card = |key: &'static str, title: &'static str, desc: &'static str, active: bool| {
        choice_card(key, title, desc, None, active, p)
    };

    let now_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let upd = &s.update_status;
    let version_badge = format!("v{} · {}", upd.current_version, upd.channel.label());
    let (update_summary, update_tone) = if upd.checking {
        ("Checking GitHub Releases...".to_owned(), rgba(p.sea))
    } else if let Some(ref err) = upd.last_error {
        (format!("Last check failed: {err}"), rgba(p.coral))
    } else if upd.has_update()
        && let Some(ref rel) = upd.available_release
    {
        let hint = if upd.channel.is_dev() {
            format!("Release v{} is out. Update Dev via scripts/install-dev.sh.", rel.version)
        } else if upd.platform == PlatformInstallKind::LinuxNix {
            format!("Release v{} is available (upgrade via Nix or GitHub Releases).", rel.version)
        } else {
            format!("Update v{} is available on GitHub Releases.", rel.version)
        };
        (hint, rgba(p.ink))
    } else if let Some(ts) = upd.last_checked_unix_ms {
        (
            format!("Up to date · checked {}.", format_relative_unix_ms(ts, now_unix_ms)),
            rgba(p.muted),
        )
    } else {
        (
            "Checks GitHub Releases on launch and every 6 hours.".to_owned(),
            rgba(p.muted),
        )
    };

    let mut update_actions = row().gap(6.0).center_y().wrap().child(
        pill(
            "settings-toggle-updates",
            if upd.auto_check_enabled { "Auto: On" } else { "Auto: Off" },
            upd.auto_check_enabled,
            p.sea,
            p.sea_soft,
            p,
        )
        .h(26.0)
        .px(10.0)
        .press_on_return()
        .on_press(|s: &mut State| s.toggle_auto_update_check()),
    );
    update_actions = update_actions.child(
        action_button(
            "settings-check-updates",
            if upd.checking { "Checking..." } else { "Check now" },
            false,
            p,
        )
        .h(26.0)
        .px(10.0)
        .on_press(|s: &mut State| s.check_for_updates_now()),
    );
    if upd.has_update()
        && let Some(ref rel) = upd.available_release
    {
        let dl_url = if upd.channel.is_dev() {
            rel.release_url.clone()
        } else {
            rel.download_url.clone()
        };
        let dl_lbl = if upd.channel.is_dev() || upd.platform == PlatformInstallKind::LinuxNix {
            format!("View v{}", rel.version)
        } else {
            format!("Get v{}", rel.version)
        };
        update_actions = update_actions.child(
            action_button("settings-download-update", dl_lbl.as_str(), true, p)
                .h(26.0)
                .px(10.0)
                .on_press(move |st: &mut State, tx: &mut Tx| {
                    st.open_release_url(&dl_url, tx);
                }),
        );
    }

    let card = modal_card("settings-modal-card", modal_w, vp.is_compact(), s.dark, p)
        .role("dialog")
        .label("Settings and preferences")
        .modal(true, |s: &mut State| s.settings_modal_open = false)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(section_heading("Settings & Preferences", p))
                .child(
                    text(version_badge)
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted)),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(text("APPEARANCE").font(TY_EYEBROW).color(rgba(p.muted)))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            option_card(
                                "settings-theme-light",
                                "Light · Inkwake Paper",
                                "Warm parchment canvas with deep navy ink.",
                                !s.dark,
                            )
                            .on_press(|s: &mut State| s.dark = false),
                        )
                        .child(
                            option_card(
                                "settings-theme-dark",
                                "Dark · Midnight Ocean",
                                "Low-glare deep ocean canvas with cyan accents.",
                                s.dark,
                            )
                            .on_press(|s: &mut State| s.dark = true),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text("NAVIGATION & TAB POLICY")
                        .font(TY_EYEBROW)
                        .color(rgba(p.muted)),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            option_card(
                                "settings-policy-smart",
                                "Smart Tabs & Master-Detail",
                                "One tab per page. In Split View, a click on the left updates the right pane.",
                                s.workspace.open_behavior == OpenBehavior::SmartTabsAndMasterDetail,
                            )
                            .on_press(|s: &mut State| {
                                s.workspace.open_behavior = OpenBehavior::SmartTabsAndMasterDetail;
                            }),
                        )
                        .child(
                            option_card(
                                "settings-policy-inplace",
                                "In-Place Single Pane",
                                "Keeps the current tab until you open Split View.",
                                s.workspace.open_behavior == OpenBehavior::InPlace,
                            )
                            .on_press(|s: &mut State| {
                                s.workspace.open_behavior = OpenBehavior::InPlace;
                            }),
                        ),
                ),
        )
        .child(list_rule(p))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text("Genius Watch Companion")
                                .font(TY_LABEL)
                                .color(rgba(p.ink)),
                        )
                        .child(
                            text("Shows Genius and his hints on welcome, summary, and empty screens.")
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted))
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(
                    pill(
                        "settings-toggle-mascot",
                        if s.show_mascot { "Shown" } else { "Hidden" },
                        s.show_mascot,
                        p.sea,
                        p.sea_soft,
                        p,
                    )
                    .h(26.0)
                    .px(12.0)
                    .press_on_return()
                    .on_press(|s: &mut State| {
                        s.show_mascot = !s.show_mascot;
                    }),
                ),
        )
        .child(list_rule(p))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(text("UPDATES").font(TY_EYEBROW).color(rgba(p.muted)))
                .child(
                    text(update_summary)
                        .font(TY_MONO_SM)
                        .color(update_tone)
                        .w_full()
                        .wrap(),
                )
                .child(update_actions),
        )
        .child(list_rule(p))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text("Default Crawl Profile")
                                .font(TY_LABEL)
                                .color(rgba(p.ink)),
                        )
                        .child(
                            text(s.crawl_config.profile_summary())
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted))
                                .w_full()
                                .wrap(),
                        ),
                )
                .child(
                    action_button("settings-open-crawl-cfg", "Edit Limits...", false, p)
                        .h(26.0)
                        .on_press(|s: &mut State| {
                            s.settings_modal_open = false;
                            s.open_config_modal();
                        }),
                ),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .child(spacer())
                .child(
                    action_button("settings-close", "Done", true, p)
                        .on_press(|s: &mut State| s.settings_modal_open = false),
                ),
        );

    modal_backdrop("settings-modal-backdrop", card)
}
