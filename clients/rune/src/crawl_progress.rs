//! Dedicated live crawl loading/processing workspace view and slim persistent progress banner.
//!
//! Shown automatically while a crawl is running until the operator explicitly chooses to peek at
//! preliminary data (or until the crawl finishes and transitions straight into Site Summary).

use std::collections::VecDeque;

use crawl_app_api::{CrawlPhase, InkwakePalette, Rgba8, short_host_label, short_url_path};
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, col, el, row, spacer, text};

use crate::mascot::{self, GeniusSlotId, GeniusState};
use crate::theme::{
    TY_BODY, TY_CARD_TITLE, TY_EYEBROW, TY_HERO, TY_LABEL, TY_MONO, TY_MONO_SM, ViewportLayout,
    action_button, card_col, hero_card_col, icon_arrow_right, icon_check, is_dark_palette, list_rule,
    rgba, status_badge, vscroll_keyed, with_alpha,
};
use crate::State;

pub const MAX_LIVE_URL_TICKS: usize = 32;

const TY_KPI_BIG: TextStyle = TextStyle::new(21.0, 800.0)
    .tracking(-0.3)
    .features("'tnum' 1");

/// One streamed URL event shown inside the live crawl processing feed.
#[derive(Clone, Debug)]
pub struct LiveUrlTick {
    pub url: String,
    pub status_code: Option<u16>,
    pub response_time_ms: Option<u64>,
    pub error: Option<String>,
    pub seq: usize,
}

/// Live UI telemetry tracked while a crawl is actively executing.
#[derive(Clone, Debug, Default)]
pub struct LiveCrawlTelemetry {
    pub run_id: Option<i64>,
    pub start_url: String,
    pub max_pages: usize,
    pub pages_crawled: usize,
    pub pages_failed: usize,
    pub queued_urls: usize,
    pub in_flight: usize,
    pub phase: CrawlPhase,
    pub phase_detail: String,
    pub last_url: String,
    pub last_status: Option<u16>,
    pub last_ttfb_ms: Option<u64>,
    pub started_at_secs: f64,
    pub last_event_secs: f64,
    pub recent_urls: VecDeque<LiveUrlTick>,
    pub peek_preliminary: bool,
    pub tick_seq: usize,
}

impl LiveCrawlTelemetry {
    pub fn reset_for_run(&mut self, run_id: i64, start_url: String, max_pages: usize, now_secs: f64) {
        self.run_id = Some(run_id);
        self.start_url = start_url.clone();
        self.max_pages = max_pages.max(1);
        self.pages_crawled = 0;
        self.pages_failed = 0;
        self.queued_urls = 1;
        self.in_flight = 0;
        self.phase = CrawlPhase::Starting;
        self.phase_detail = format!("Preparing crawl for {start_url}...");
        self.last_url = start_url;
        self.last_status = None;
        self.last_ttfb_ms = None;
        self.started_at_secs = now_secs;
        self.last_event_secs = now_secs;
        self.recent_urls.clear();
        self.peek_preliminary = false;
        self.tick_seq = 0;
    }

    pub fn record_url_tick(
        &mut self,
        url: String,
        status_code: Option<u16>,
        response_time_ms: Option<u64>,
        error: Option<String>,
        now_secs: f64,
    ) {
        self.tick_seq = self.tick_seq.saturating_add(1);
        self.last_url = url.clone();
        self.last_status = status_code;
        self.last_ttfb_ms = response_time_ms;
        self.last_event_secs = now_secs;
        self.recent_urls.push_front(LiveUrlTick {
            url,
            status_code,
            response_time_ms,
            error,
            seq: self.tick_seq,
        });
        while self.recent_urls.len() > MAX_LIVE_URL_TICKS {
            self.recent_urls.pop_back();
        }
    }

    pub fn elapsed_secs(&self, now_secs: f64) -> f64 {
        (now_secs - self.started_at_secs).max(0.0)
    }

    pub fn idle_secs(&self, now_secs: f64) -> f64 {
        (now_secs - self.last_event_secs).max(0.0)
    }

    pub fn progress_fraction(&self) -> Option<f32> {
        match &self.phase {
            CrawlPhase::Starting
            | CrawlPhase::FetchingRobots { .. }
            | CrawlPhase::DiscoveringSitemaps { .. } => None,
            CrawlPhase::CrawlingPages { max_pages, .. } => {
                let cap = (*max_pages).max(self.max_pages).max(1);
                let done = self.pages_crawled + self.pages_failed;
                if done == 0 {
                    None
                } else {
                    Some((done as f32 / cap as f32).clamp(0.02, 1.0))
                }
            }
            CrawlPhase::ProbingOutlinks { checked, total } => {
                if *total == 0 {
                    None
                } else {
                    Some((*checked as f32 / *total as f32).clamp(0.06, 1.0))
                }
            }
            CrawlPhase::Finalizing => Some(0.98),
        }
    }
}

pub fn format_elapsed_mmss(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins}:{rem:02}")
}

fn progress_bar_el(
    key: &'static str,
    fraction: Option<f32>,
    now_secs: f64,
    height: f32,
    p: InkwakePalette,
) -> El {
    let dark = is_dark_palette(p);
    let track = el()
        .key(key)
        .w_full()
        .h(height)
        .radius(height * 0.5)
        .fill(with_alpha(p.sunk, if dark { 0.95 } else { 0.92 }))
        .border(1.0, with_alpha(p.line_soft, if dark { 0.45 } else { 0.35 }))
        .clip_x();

    if let Some(frac) = fraction {
        let pct = frac.clamp(0.02, 1.0);
        let rem = (1.0 - pct).max(0.0);
        let mut inner = row().w_full().h_full().child(
            el().grow(pct)
                .h_full()
                .radius(height * 0.5)
                .fill(rgba(p.sea)),
        );
        if rem > 0.001 {
            inner = inner.child(el().grow(rem).h_full());
        }
        track.child(inner)
    } else {
        // Smooth indeterminate sweep driven by the live clock while handshaking or reading sitemaps.
        let cycle = (now_secs * 0.45).fract() as f32;
        let bar_w = 0.28_f32;
        let left_pct = (cycle * (1.0 - bar_w)).clamp(0.0, 1.0 - bar_w);
        let right_pct = (1.0 - left_pct - bar_w).max(0.0);
        let mut inner = row().w_full().h_full();
        if left_pct > 0.001 {
            inner = inner.child(el().grow(left_pct).h_full());
        }
        inner = inner.child(
            el().grow(bar_w)
                .h_full()
                .radius(height * 0.5)
                .fill(with_alpha(p.sea, 0.85)),
        );
        if right_pct > 0.001 {
            inner = inner.child(el().grow(right_pct).h_full());
        }
        track.child(inner)
    }
}

/// Slim persistent progress banner pinned above workspace views while the user is peeking at
/// preliminary crawl results before the crawl finishes.
pub fn live_crawl_progress_banner(s: &State, p: InkwakePalette, vp: ViewportLayout) -> Option<El> {
    if !s.is_peeking_running_crawl() {
        return None;
    }

    let live = &s.live_crawl;
    let dark = is_dark_palette(p);
    let compact = vp.width < 760.0;
    // Wide windows keep the banner to one line, with the bar between the status and the buttons.
    let one_line = vp.width >= 1120.0;
    let elapsed = format_elapsed_mmss(live.elapsed_secs(s.live_clock_secs));
    let frac = live.progress_fraction();
    let pct_lbl = frac
        .map(|f| format!("{:.0}%", f * 100.0))
        .unwrap_or_else(|| "...".to_owned());
    let host = short_host_label(&live.start_url);
    let run_id = live.run_id.unwrap_or(0);

    let bar = progress_bar_el("live-banner-bar", frac, s.live_clock_secs, 6.0, p);

    let mut status = text(format!(
        "Run #{run_id} · {host} · {}/{} pages ({pct_lbl}) · {} queued · {elapsed}",
        live.pages_crawled, live.max_pages, live.queued_urls
    ))
    .font(TY_MONO_SM)
    .color(rgba(p.ink))
    .shrink()
    .truncate();
    if !one_line {
        status = status.grow(1.0);
    }
    let mut left = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .min_w(0.0)
        .child(
            el().size(8.0, 8.0)
                .radius(4.0)
                .fill(rgba(p.gold))
                .border(1.0, rgba(p.ink)),
        )
        .child(
            el().px(6.5)
                .py(2.0)
                .radius(999.0)
                .fill(rgba(p.sea_soft))
                .border(1.0, with_alpha(p.sea, 0.50))
                .child(
                    text(live.phase.short_label())
                        .font(TY_EYEBROW)
                        .color(rgba(p.sea)),
                ),
        )
        .child(status);
    if !one_line {
        left = left.grow(1.0);
    }

    let actions = row()
        .gap(6.0)
        .center_y()
        .child(
            action_button("live-banner-show-stage", "Live Progress", false, p)
                .h(24.0)
                .px(9.0)
                .on_press(|st: &mut State| {
                    st.live_crawl.peek_preliminary = false;
                }),
        )
        .child(
            el().key("live-banner-stop")
                .role("button")
                .label("Stop active crawl")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .h(24.0)
                .px(9.0)
                .center()
                .radius(6.0)
                .fill(rgba(p.coral_soft))
                .border(1.0, rgba(p.coral))
                .hover_fill(with_alpha(p.coral, 0.28))
                .on_press(|st: &mut State| st.start_or_stop_crawl())
                .child(text("Stop").font(TY_LABEL).color(rgba(p.coral))),
        );

    let banner = col()
        .key("live-crawl-banner")
        .w_full()
        .px(12.0)
        .radius(9.0)
        .fill(with_alpha(p.sea_soft, if dark { 0.45 } else { 0.55 }))
        .border(1.0, with_alpha(p.sea, if dark { 0.60 } else { 0.45 }));

    if one_line {
        return Some(
            banner.py(5.0).child(
                row()
                    .w_full()
                    .gap(12.0)
                    .center_y()
                    .child(left)
                    .child(el().grow(1.0).min_w(80.0).child(bar))
                    .child(actions),
            ),
        );
    }

    let top_row = if compact {
        col().w_full().gap(6.0).child(left).child(actions)
    } else {
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .justify_between()
            .child(left)
            .child(actions)
    };
    Some(banner.py(7.0).gap(6.0).child(top_row).child(bar))
}

/// Full-stage dedicated loading / processing view shown while a crawl is actively running and the
/// operator has not opted in to inspect preliminary partial data yet.
pub fn live_crawl_processing_view(s: &State, p: InkwakePalette, vp: ViewportLayout) -> El {
    let live = &s.live_crawl;
    let dark = is_dark_palette(p);
    let compact = vp.width < 760.0;
    let run_id = live.run_id.or(s.active_run_id).unwrap_or(0);
    let host = short_host_label(&live.start_url);
    let elapsed_secs = live.elapsed_secs(s.live_clock_secs);
    let elapsed_txt = format_elapsed_mmss(elapsed_secs);
    let idle_secs = live.idle_secs(s.live_clock_secs);
    let frac = live.progress_fraction();
    let total_done = live.pages_crawled + live.pages_failed;
    let rate_txt = if elapsed_secs >= 1.0 && total_done > 0 {
        format!("{:.1} pages/s", total_done as f64 / elapsed_secs)
    } else {
        "warming up...".to_owned()
    };

    let pct_badge = match frac {
        Some(f) => format!("{:.0}%", f * 100.0),
        None => "Working".to_owned(),
    };

    let stage_heading = match &live.phase {
        CrawlPhase::Starting => format!("Starting crawl on {host}"),
        CrawlPhase::FetchingRobots { .. } => format!("Checking robots.txt on {host}"),
        CrawlPhase::CrawlingPages { .. } => {
            if live.pages_crawled == 0 {
                format!("Fetching entry page on {host}")
            } else {
                format!("Crawling {host} ({} of {} pages)", live.pages_crawled, live.max_pages)
            }
        }
        CrawlPhase::DiscoveringSitemaps { .. } => format!("Discovering sitemap URLs on {host}"),
        CrawlPhase::ProbingOutlinks { checked, total } => {
            if *checked > 0 {
                format!("Checking link statuses ({checked} of {total})")
            } else {
                format!("Checking {total} unvisited outgoing links")
            }
        }
        CrawlPhase::Finalizing => format!("Building site sounding for {host}"),
    };

    let detail_line = if live.phase_detail.trim().is_empty() {
        live.phase.summary_text()
    } else {
        live.phase_detail.clone()
    };

    let can_peek = live.pages_crawled > 0;
    let peek_label = if can_peek {
        format!(
            "Inspect Preliminary Data ({} {})",
            live.pages_crawled,
            if live.pages_crawled == 1 { "page" } else { "pages" }
        )
    } else {
        "Waiting for first crawled page...".to_owned()
    };

    let peek_fg = if can_peek { rgba(p.sea) } else { rgba(p.muted) };
    let mut peek_btn = row()
        .key("live-crawl-peek-btn")
        .role("button")
        .label(peek_label.as_str())
        .focusable(can_peek)
        .h(32.0)
        .px(13.0)
        .gap(7.0)
        .center_y()
        .radius(8.0)
        .fill(if can_peek {
            rgba(p.panel)
        } else {
            with_alpha(p.sunk, 0.70)
        })
        .border(
            1.5,
            if can_peek {
                rgba(p.sea)
            } else {
                with_alpha(p.line_soft, 0.40)
            },
        )
        .child(text(peek_label).font(TY_LABEL).color(peek_fg));
    if can_peek {
        peek_btn = peek_btn
            .child(icon_arrow_right(12.0, peek_fg))
            .press_on_return()
            .cursor(Cursor::Pointer)
            .hover_fill(rgba(p.sea_soft))
            .on_press(|st: &mut State| {
                st.live_crawl.peek_preliminary = true;
                st.refresh_sounding_and_ledger();
            });
    }

    let stop_btn = el()
        .key("live-crawl-stop-btn")
        .role("button")
        .label("Stop active crawl")
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(32.0)
        .px(13.0)
        .center()
        .radius(8.0)
        .fill(rgba(p.coral_soft))
        .border(1.5, rgba(p.coral))
        .hover_fill(with_alpha(p.coral, 0.25))
        .on_press(|st: &mut State| st.start_or_stop_crawl())
        .child(text("Stop Crawl").font(TY_LABEL).color(rgba(p.coral)));

    let cfg_btn = action_button("live-crawl-config-btn", "Speed & Weirs...", false, p)
        .h(32.0)
        .px(11.0)
        .on_press(|st: &mut State| st.open_config_modal());

    let actions = if compact {
        col()
            .w_full()
            .gap(8.0)
            .child(row().w_full().child(peek_btn))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(cfg_btn)
                    .child(spacer())
                    .child(stop_btn),
            )
    } else {
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(peek_btn)
            .child(cfg_btn)
            .child(spacer())
            .child(stop_btn)
    };

    let mut hero_copy = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(
                    row()
                        .gap(7.0)
                        .center_y()
                        .child(
                            el().px(8.0)
                                .py(2.5)
                                .radius(999.0)
                                .fill(rgba(p.gold_soft))
                                .border(1.0, with_alpha(p.gold, 0.65))
                                .child(
                                    text(format!("LIVE CRAWL · RUN #{run_id}"))
                                        .font(TY_EYEBROW)
                                        .color(rgba(p.ink)),
                                ),
                        )
                        .child(
                            el().px(7.5)
                                .py(2.5)
                                .radius(999.0)
                                .fill(rgba(p.sea_soft))
                                .border(1.0, with_alpha(p.sea, 0.50))
                                .child(
                                    text(live.phase.short_label())
                                        .font(TY_MONO_SM)
                                        .color(rgba(p.sea)),
                                ),
                        ),
                )
                .child(
                    text(format!("{pct_badge} · {elapsed_txt}"))
                        .font(TY_MONO)
                        .color(rgba(p.ink2)),
                ),
        )
        .child(
            text(stage_heading)
                .font(TY_HERO)
                .color(rgba(p.ink))
                .wrap(),
        )
        .child(
            text(detail_line)
                .font(TY_BODY)
                .color(rgba(p.ink2))
                .wrap(),
        )
        .child(progress_bar_el(
            "live-crawl-progress-bar",
            frac,
            s.live_clock_secs,
            10.0,
            p,
        ));

    let waiting = idle_secs >= 6.0;
    if waiting {
        hero_copy = hero_copy.child(
            row()
                .key("live-crawl-wait-notice")
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(8.0)
                .center_y()
                .radius(7.0)
                .fill(rgba(p.warn_soft))
                .border(1.0, with_alpha(p.warn, 0.55))
                .child(
                    el().size(7.0, 7.0)
                        .radius(3.5)
                        .fill(rgba(p.warn)),
                )
                .child(
                    text(format!(
                        "Waiting on origin response ({:.0}s since last update). Bounded timeouts are active and Stop Crawl aborts immediately.",
                        idle_secs
                    ))
                    .font(TY_MONO_SM)
                    .color(rgba(p.ink))
                    .grow(1.0)
                    .shrink()
                    .wrap(),
                ),
        );
    }

    // One note at a time: the wait notice matters more than the standing explanation.
    if !waiting {
        hero_copy = hero_copy.child(
            text("Site metrics stay hidden until the crawl settles, so you never read a half-built map.")
                .font(TY_LABEL)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        );
    }
    hero_copy = hero_copy.child(actions);

    let hero_inner = if !compact
        && let Some((_resolved, plate)) = mascot::slot_plate_if_enabled(
            s.show_mascot,
            GeniusSlotId::WatchStatus,
            GeniusState::Crawling,
            dark,
            108.0,
        )
    {
        row()
            .w_full()
            .gap(16.0)
            .child(plate)
            .child(hero_copy)
    } else {
        hero_copy
    };

    let hero_card = hero_card_col("live-crawl-hero", dark, p)
        .w_full()
        .padding(if compact { 14.0 } else { 16.0 })
        .child(hero_inner);

    // 4-step lifecycle stepper matching actual CrawlEngine + AppHandle phases 1:1.
    let active_step = live.phase.step_index();
    let steps = [
        ("1", "Rules & Entry", "robots.txt & canonical host"),
        ("2", "Crawling Pages", "BFS frontier & HTML parse"),
        ("3", "Sitemaps", "Deferred sitemap discovery"),
        ("4", "Link Checks", "Bounded HEAD & sounding"),
    ];

    let last_step = steps.len() - 1;
    let step_cell = |idx: usize| {
        let (num, title, sub) = steps[idx];
        let is_done = idx < active_step;
        let is_cur = idx == active_step;
        let state = if is_done {
            "done"
        } else if is_cur {
            "active"
        } else {
            "next"
        };
        let mut node = el().size(20.0, 20.0).radius(10.0).center();
        node = if is_done {
            node.fill(rgba(p.good)).child(icon_check(11.0, rgba(p.panel)))
        } else if is_cur {
            node.fill(rgba(p.sea))
                .child(text(num).font(TY_EYEBROW).color(rgba(p.panel)))
        } else {
            node.border(1.0, with_alpha(p.line, if dark { 0.40 } else { 0.28 }))
                .child(text(num).font(TY_EYEBROW).color(rgba(p.muted)))
        };
        let mut head = row().w_full().gap(8.0).center_y().child(node).child(
            text(title)
                .font(TY_LABEL)
                .color(if is_cur {
                    rgba(p.sea)
                } else if is_done {
                    rgba(p.ink)
                } else {
                    rgba(p.muted)
                })
                .shrink()
                .truncate(),
        );
        // Connector to the next step: solid once this step is done.
        if idx < last_step && !(compact && idx % 2 == 1) {
            head = head.child(el().grow(1.0).min_w(8.0).h(2.0).radius(1.0).fill(if is_done {
                rgba(p.good)
            } else {
                with_alpha(p.line_soft, 0.28)
            }));
        }
        col()
            .key(format!("live-step-{idx}"))
            .label(format!("Step {num}, {title}: {state}"))
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .gap(3.0)
            .child(head)
            .child(
                row().w_full().pl(28.0).child(
                    text(sub)
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                ),
            )
    };

    let step_row = |a: usize, b: usize| {
        let mut r = row().w_full().gap(8.0);
        for idx in a..=b {
            r = r.child(step_cell(idx));
        }
        r
    };
    let mut stepper_card = card_col("live-crawl-stepper", dark, p)
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(10.0);
    stepper_card = if compact {
        stepper_card.child(step_row(0, 1)).child(step_row(2, 3))
    } else {
        stepper_card.child(step_row(0, 3))
    };

    // 4 live telemetry KPI cards
    let kpi = |key: &'static str, eyebrow: &'static str, val: String, sub: String, accent: Option<Rgba8>| {
        let val_color = accent.map(rgba).unwrap_or_else(|| rgba(p.ink));
        card_col(key, dark, p)
            .grow(1.0)
            .shrink()
            .w(0.0)
            .min_w(0.0)
            .px(14.0)
            .py(10.0)
            .gap(2.0)
            .child(text(eyebrow).font(TY_EYEBROW).color(rgba(p.muted)))
            .child(text(val).font(TY_KPI_BIG).color(val_color).truncate())
            .child(text(sub).font(TY_MONO_SM).color(rgba(p.muted)).truncate())
    };

    let kpi_pages = kpi(
        "live-kpi-pages",
        "PAGES CRAWLED",
        format!("{} / {}", live.pages_crawled, live.max_pages),
        format!(
            "{:.0}% of configured cap",
            (live.pages_crawled as f64 / live.max_pages.max(1) as f64 * 100.0).min(100.0)
        ),
        Some(p.sea),
    );
    let kpi_queue = kpi(
        "live-kpi-queue",
        "FRONTIER QUEUE",
        format!("{}", live.queued_urls),
        format!(
            "{} active · max {} workers",
            live.in_flight, s.crawl_config.concurrency
        ),
        None,
    );
    let kpi_pace = kpi(
        "live-kpi-pace",
        "ELAPSED & PACE",
        elapsed_txt,
        format!("{rate_txt} · cap {:.1}/s", s.crawl_config.requests_per_second),
        None,
    );
    let last_status_sub = match (live.last_status, live.last_ttfb_ms) {
        (Some(code), Some(ms)) => format!("Last: HTTP {code} · {ms}ms TTFB"),
        (Some(code), None) => format!("Last: HTTP {code}"),
        (None, _) => "Waiting for first page response".to_owned(),
    };
    let kpi_errors = kpi(
        "live-kpi-errors",
        "FAILED FETCHES",
        format!("{}", live.pages_failed),
        last_status_sub,
        if live.pages_failed > 0 {
            Some(p.coral)
        } else {
            Some(p.good)
        },
    );

    let kpi_strip = if compact {
        col()
            .w_full()
            .gap(8.0)
            .child(row().w_full().gap(8.0).child(kpi_pages).child(kpi_queue))
            .child(row().w_full().gap(8.0).child(kpi_pace).child(kpi_errors))
    } else {
        row()
            .w_full()
            .gap(10.0)
            .child(kpi_pages)
            .child(kpi_queue)
            .child(kpi_pace)
            .child(kpi_errors)
    };

    // Live URL Stream Card
    let mut feed_rows = col().w_full();
    if live.recent_urls.is_empty() {
        feed_rows = feed_rows.child(
            row()
                .w_full()
                .px(10.0)
                .py(12.0)
                .gap(8.0)
                .center_y()
                .radius(7.0)
                .fill(rgba(p.sunk))
                .child(
                    text("Waiting for first crawled URL... Robots rules and entry redirect checks are running now.")
                        .font(TY_BODY)
                        .color(rgba(p.muted))
                        .wrap(),
                ),
        );
    } else {
        for (i, tick) in live.recent_urls.iter().take(16).enumerate() {
            let path = short_url_path(&tick.url);
            let badge = if let Some(code) = tick.status_code {
                status_badge(code, 0, p)
            } else {
                el().px(6.0)
                    .py(1.5)
                    .radius(4.0)
                    .fill(rgba(p.coral_soft))
                    .border(1.0, with_alpha(p.coral, 0.55))
                    .child(text("ERR").font(TY_MONO_SM).color(rgba(p.coral)))
            };
            let right_meta = if let Some(ref err) = tick.error {
                text(err.clone())
                    .font(TY_MONO_SM)
                    .color(rgba(p.coral))
                    .max_w(260.0)
                    .truncate()
            } else if let Some(ms) = tick.response_time_ms {
                let c = if ms >= 800 {
                    rgba(p.coral)
                } else if ms >= 400 {
                    rgba(p.warn)
                } else {
                    rgba(p.muted)
                };
                text(format!("{ms}ms")).font(TY_MONO_SM).color(c)
            } else {
                text("-").font(TY_MONO_SM).color(rgba(p.muted))
            };

            if i > 0 {
                feed_rows = feed_rows.child(list_rule(p));
            }
            feed_rows = feed_rows.child(
                row()
                    .key(format!("live-tick-row-{i}-{}", tick.seq))
                    .w_full()
                    .px(8.0)
                    .py(5.0)
                    .gap(8.0)
                    .center_y()
                    .justify_between()
                    .radius(6.0)
                    .fill(if i == 0 {
                        if dark { with_alpha(p.sea, 0.10) } else { with_alpha(p.sea_soft, 0.50) }
                    } else {
                        Color::TRANSPARENT
                    })
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .child(el().w(48.0).child(badge))
                            .child(
                                text(path)
                                    .font(TY_MONO)
                                    .color(rgba(p.ink))
                                    .grow(1.0)
                                    .shrink()
                                    .truncate(),
                            ),
                    )
                    .child(right_meta),
            );
        }
    }

    let feed_card = card_col("live-crawl-feed", dark, p)
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text("Live URL Stream").font(TY_CARD_TITLE).color(rgba(p.ink)))
                        .child(
                            text(format!("latest {} events", live.recent_urls.len().min(16)))
                                .font(TY_MONO_SM)
                                .color(rgba(p.muted)),
                        ),
                )
                .child(
                    text(s.crawl_config.profile_summary())
                        .font(TY_MONO_SM)
                        .color(rgba(p.muted))
                        .truncate(),
                ),
        )
        .child(feed_rows);

    let stage_col = col()
        .key("live-crawl-stage-inner")
        .w_full()
        .max_w(980.0)
        .gap(10.0)
        .pb(6.0)
        .child(hero_card)
        .child(stepper_card)
        .child(kpi_strip)
        .child(feed_card);

    let centered = row()
        .w_full()
        .child(spacer())
        .child(stage_col)
        .child(spacer());

    vscroll_keyed(
        centered.w_full().grow(1.0).shrink().min_h(0.0),
        "live-crawl-stage-scroll",
        p,
    )
}
