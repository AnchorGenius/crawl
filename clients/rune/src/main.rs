//! AnchorGenius Crawl native GPU client built on OpenCode Rune (`anomalyco/rune`).
//!
//! Strictly a replaceable presentation shell: every crawl, query, diff, export, cloud sync,
//! and theme token flows through `crawl_app_api`. Swapping Rune for GPUI touches zero core code.
//!
//! Headless snapshot examples:
//!   cargo run --manifest-path clients/rune/Cargo.toml -- --scene seeded --snap target/seeded.png
//!   cargo run --manifest-path clients/rune/Cargo.toml -- --scene connected-dark --snap target/connected-dark.png
//!   cargo run --manifest-path clients/rune/Cargo.toml -- --scene diff --snap target/diff.png
//!   cargo run --manifest-path clients/rune/Cargo.toml -- --scene connect --snap target/connect.png

#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use crawl_app_api::{
    AppEvent, AppHandle, CloudConnectionState, CloudSyncConfig, Command, CrawlConfig, CrawlDiff,
    InkwakePalette, IssueSeverity, PageInspectorData, PageQuery, PageRow, PageSlice, Rgba8,
    RunRecord, RunSummary, SortColumn, StatusFilter, detect_chrome_binary,
};
use rune::tok::{radius, type_};
use rune::{
    App, AppSpec, Color, Cursor, Cx, El, GrowthSpec, ScrollSpec, TextEdit, Tx, col, el, row,
    spacer, text, text_input,
};

fn srgb_byte_to_linear(byte: u8) -> f32 {
    let s = f32::from(byte) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn rgba(c: Rgba8) -> Color {
    Color {
        r: srgb_byte_to_linear(c.r),
        g: srgb_byte_to_linear(c.g),
        b: srgb_byte_to_linear(c.b),
        a: f32::from(c.a) / 255.0,
    }
}

const FILTERS: &[(&str, StatusFilter)] = &[
    ("All", StatusFilter::All),
    ("2xx", StatusFilter::Ok2xx),
    ("3xx", StatusFilter::Redirect3xx),
    ("4xx", StatusFilter::ClientError4xx),
    ("5xx", StatusFilter::ServerError5xx),
    ("Issues", StatusFilter::WithIssues),
];

struct State {
    app: AppHandle,
    events_rx: Receiver<AppEvent>,
    dark: bool,
    render_js: bool,
    chrome_available: bool,
    url_input: TextEdit,
    search_input: TextEdit,
    last_search: String,
    runs: Vec<RunRecord>,
    active_run_id: Option<i64>,
    filter: StatusFilter,
    sort: SortColumn,
    descending: bool,
    summary: RunSummary,
    slice: PageSlice,
    rows_version: u64,
    selected_page_id: Option<i64>,
    inspector: Option<PageInspectorData>,
    show_diff: bool,
    diff_base_run_id: Option<i64>,
    diff_data: Option<CrawlDiff>,
    connect_modal_open: bool,
    sync_in_progress: bool,
    cloud_url_input: TextEdit,
    cloud_website_input: TextEdit,
    cloud_org_input: TextEdit,
    cloud_token_input: TextEdit,
    running: bool,
    status_line: String,
    error_line: Option<String>,
}

impl State {
    fn new(app: AppHandle) -> Self {
        let mut rx = app.subscribe();
        let (tx, events_rx) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(ev) = rx.blocking_recv() {
                if tx.send(ev).is_err() {
                    break;
                }
            }
        });

        let mut url_input = TextEdit::default();
        url_input.replace_text("https://example.com");

        let mut cloud_url_input = TextEdit::default();
        cloud_url_input.replace_text("https://anchorgenius.com");

        let mut cloud_website_input = TextEdit::default();
        cloud_website_input.replace_text("1");

        let mut cloud_org_input = TextEdit::default();
        cloud_org_input.replace_text("my-workspace");

        let chrome_available = detect_chrome_binary().is_some();

        let mut state = Self {
            app,
            events_rx,
            dark: false,
            render_js: false,
            chrome_available,
            url_input,
            search_input: TextEdit::default(),
            last_search: String::new(),
            runs: Vec::new(),
            active_run_id: None,
            filter: StatusFilter::All,
            sort: SortColumn::Id,
            descending: false,
            summary: RunSummary::default(),
            slice: PageSlice {
                total_matching: 0,
                offset: 0,
                rows: Vec::new(),
            },
            rows_version: 0,
            selected_page_id: None,
            inspector: None,
            show_diff: false,
            diff_base_run_id: None,
            diff_data: None,
            connect_modal_open: false,
            sync_in_progress: false,
            cloud_url_input,
            cloud_website_input,
            cloud_org_input,
            cloud_token_input: TextEdit::default(),
            running: false,
            status_line: "Ready. Enter a URL or inspect a local crawl.".into(),
            error_line: None,
        };

        state.reload_runs_and_view();
        state
    }

    fn interactive_default() -> Self {
        let app = AppHandle::open_default()
            .or_else(|_| AppHandle::open_in_memory())
            .expect("crawl app handle");
        let mut s = Self::new(app);
        if s.runs.is_empty() {
            s.status_line = "Ready. Persistent local SQLite ready. Enter a URL to crawl.".into();
        }
        s
    }

    fn seeded(dark: bool, filter: StatusFilter) -> Self {
        let app = AppHandle::open_in_memory().expect("in-memory app");
        let run_id = app.seed_demo_run().expect("seed demo run");
        let mut s = Self::new(app);
        s.dark = dark;
        s.active_run_id = Some(run_id);
        s.filter = filter;
        s.url_input.replace_text("https://example-shop.test/");
        s.status_line = "Local crawl finished (12 URLs, 0 fetch credits).".into();
        s.reload_runs_and_view();
        s
    }

    fn seeded_connected(dark: bool, filter: StatusFilter) -> Self {
        let app = AppHandle::open_in_memory().expect("in-memory app");
        let run_id = app.seed_demo_connected_run().expect("seed connected run");
        let mut s = Self::new(app);
        s.dark = dark;
        s.active_run_id = Some(run_id);
        s.filter = filter;
        s.url_input.replace_text("https://example-shop.test/");
        s.status_line =
            "Synced via ADR-0033 (0 fetch credits). GSC & Layer 2 overlays active.".into();
        s.reload_runs_and_view();
        s
    }

    fn seeded_diff(dark: bool) -> Self {
        let app = AppHandle::open_in_memory().expect("in-memory app");
        let (base_id, compare_id) = app.seed_demo_diff_runs().expect("seed diff runs");
        let mut s = Self::new(app);
        s.dark = dark;
        s.active_run_id = Some(compare_id);
        s.diff_base_run_id = Some(base_id);
        s.show_diff = true;
        s.url_input.replace_text("https://example-shop.test/");
        s.status_line = format!("Comparing local Run #{base_id} -> Run #{compare_id}.");
        s.reload_runs_and_view();
        s
    }

    fn seeded_connect_modal(dark: bool) -> Self {
        let mut s = Self::seeded(dark, StatusFilter::All);
        s.connect_modal_open = true;
        s.cloud_org_input.replace_text("example-shop");
        s
    }

    fn empty() -> Self {
        let app = AppHandle::open_in_memory().expect("in-memory app");
        Self::new(app)
    }

    fn reload_runs_and_view(&mut self) {
        if let Ok(runs) = self.app.list_runs() {
            self.runs = runs;
        }
        if self.active_run_id.is_none()
            && let Some(first) = self.runs.first()
        {
            self.active_run_id = Some(first.id);
            self.url_input.replace_text(&first.start_url);
        }
        self.refresh_view();
    }

    fn refresh_view(&mut self) {
        let Some(run_id) = self.active_run_id else {
            self.summary = RunSummary::default();
            self.slice = PageSlice {
                total_matching: 0,
                offset: 0,
                rows: Vec::new(),
            };
            self.selected_page_id = None;
            self.inspector = None;
            self.diff_data = None;
            return;
        };

        if let Ok(summary) = self.app.summary(run_id) {
            self.summary = summary;
        }
        let query = PageQuery {
            search: self.search_input.text.clone(),
            filter: self.filter,
            sort: self.sort,
            descending: self.descending,
            offset: 0,
            limit: 25_000,
        };
        if let Ok(slice) = self.app.query_rows(run_id, &query) {
            self.slice = slice;
            self.rows_version = self.rows_version.wrapping_add(1);
        }

        let keep_selected = self
            .selected_page_id
            .filter(|id| self.slice.rows.iter().any(|r| r.id == *id));
        self.selected_page_id = keep_selected.or_else(|| self.slice.rows.first().map(|r| r.id));

        self.inspector = self
            .selected_page_id
            .and_then(|id| self.app.inspect_page(id).ok().flatten());

        self.refresh_diff();
    }

    fn refresh_diff(&mut self) {
        let Some(current_id) = self.active_run_id else {
            self.diff_data = None;
            return;
        };
        let base_id = self.diff_base_run_id.or_else(|| {
            self.runs
                .iter()
                .find(|r| r.id < current_id)
                .map(|r| r.id)
        });
        self.diff_base_run_id = base_id;
        if self.show_diff
            && let Some(base) = base_id
            && base != current_id
        {
            self.diff_data = self.app.diff_runs(base, current_id).ok();
        } else if !self.show_diff {
            self.diff_data = None;
        }
    }

    fn set_filter(&mut self, filter: StatusFilter) {
        self.filter = filter;
        self.show_diff = false;
        self.refresh_view();
    }

    fn toggle_sort(&mut self, col: SortColumn) {
        if self.sort == col {
            self.descending = !self.descending;
        } else {
            self.sort = col;
            self.descending = matches!(col, SortColumn::WordCount | SortColumn::Issues | SortColumn::Status);
        }
        self.refresh_view();
    }

    fn toggle_diff(&mut self) {
        self.show_diff = !self.show_diff;
        self.refresh_diff();
    }

    fn select_run(&mut self, run_id: i64) {
        self.active_run_id = Some(run_id);
        self.diff_base_run_id = None;
        if let Some(run) = self.runs.iter().find(|r| r.id == run_id) {
            self.url_input.replace_text(&run.start_url);
        }
        self.refresh_view();
    }

    fn select_page(&mut self, page_id: i64) {
        self.selected_page_id = Some(page_id);
        self.inspector = self.app.inspect_page(page_id).ok().flatten();
    }

    fn export_current_csv(&mut self) {
        self.error_line = None;
        let Some(run_id) = self.active_run_id else {
            self.error_line = Some("No crawl run selected to export.".into());
            return;
        };
        let path = PathBuf::from(format!("anchorgenius-crawl-run-{run_id}.csv"));
        if let Err(err) = self.app.dispatch(Command::ExportCsv { run_id, path }) {
            self.error_line = Some(err.to_string());
        }
    }

    fn submit_cloud_sync(&mut self) {
        self.error_line = None;
        let Some(run_id) = self.active_run_id else {
            self.error_line = Some("Run a local crawl before syncing to AnchorGenius Cloud.".into());
            return;
        };
        let base_url = self.cloud_url_input.text.trim().to_owned();
        let website_id = self.cloud_website_input.text.trim().to_owned();
        let org_slug = self.cloud_org_input.text.trim().to_owned();
        let bearer_token = self.cloud_token_input.text.trim().to_owned();
        if base_url.is_empty() || website_id.is_empty() || bearer_token.is_empty() {
            self.error_line = Some("Fill API URL, Website ID, and API token to sync.".into());
            return;
        }
        let cfg = CloudSyncConfig {
            base_url,
            bearer_token,
            website_id,
            org_slug: if org_slug.is_empty() {
                "workspace".into()
            } else {
                org_slug
            },
            plan_tier: "pro".into(),
        };
        match self.app.dispatch(Command::SyncRunToCloud {
            run_id,
            config: cfg,
        }) {
            Ok(()) => {
                self.sync_in_progress = true;
                self.connect_modal_open = false;
                self.status_line = format!("Syncing Run #{run_id} via ADR-0033...");
            }
            Err(err) => {
                self.error_line = Some(err.to_string());
            }
        }
    }

    fn start_or_stop_crawl(&mut self) {
        self.error_line = None;
        if self.running {
            let _ = self.app.dispatch(Command::CancelCrawl);
            self.status_line = "Cancelling active crawl...".into();
            return;
        }

        let target = self.url_input.text.trim().to_owned();
        if target.is_empty() {
            self.error_line = Some("Enter a full http:// or https:// URL first.".into());
            return;
        }

        let mut cfg = CrawlConfig::new(target.clone());
        cfg.render_js = self.render_js;
        match self.app.start_crawl(cfg) {
            Ok(run_id) => {
                self.active_run_id = Some(run_id);
                self.show_diff = false;
                self.running = true;
                self.status_line = if self.render_js {
                    format!("Crawling {target} with lazy JS renderer...")
                } else {
                    format!("Crawling {target}...")
                };
                self.reload_runs_and_view();
            }
            Err(err) => {
                self.error_line = Some(err.to_string());
            }
        }
    }
}

fn poll(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;

    if s.search_input.text != s.last_search {
        s.last_search = s.search_input.text.clone();
        s.refresh_view();
        dirty = true;
    }

    while let Ok(ev) = s.events_rx.try_recv() {
        dirty = true;
        match ev {
            AppEvent::CrawlStarted { run_id, start_url } => {
                s.active_run_id = Some(run_id);
                s.running = true;
                s.status_line = format!("Crawl #{run_id} running on {start_url}");
                s.reload_runs_and_view();
            }
            AppEvent::CrawlProgress {
                run_id,
                pages_crawled,
                pages_failed,
                last_url,
            } => {
                s.active_run_id = Some(run_id);
                s.status_line = format!(
                    "Crawled {pages_crawled} pages ({pages_failed} failed) | {last_url}"
                );
                s.refresh_view();
            }
            AppEvent::CrawlFinished {
                run_id,
                pages_crawled,
                pages_failed,
                status,
            } => {
                s.active_run_id = Some(run_id);
                s.running = false;
                s.status_line = format!(
                    "Run #{run_id} {status}: {pages_crawled} pages ({pages_failed} failed)."
                );
                s.reload_runs_and_view();
            }
            AppEvent::CsvExported { rows, path, .. } => {
                s.status_line = format!("Exported {rows} rows to {}.", path.display());
            }
            AppEvent::SyncCompleted {
                run_id,
                pages_uploaded,
                overlays_applied,
                ..
            } => {
                s.sync_in_progress = false;
                s.active_run_id = Some(run_id);
                s.status_line = format!(
                    "Synced run #{run_id}: {pages_uploaded} pages uploaded, {overlays_applied} GSC/Layer 2 overlays loaded."
                );
                s.refresh_view();
            }
            AppEvent::Error { message } => {
                s.sync_in_progress = false;
                s.error_line = Some(message);
            }
        }
    }

    if dirty {
        tx.instant();
    }
    dirty
}

fn button(key: &'static str, label: &str, primary: bool, p: InkwakePalette) -> El {
    let bg = if primary { rgba(p.primary_bg) } else { rgba(p.panel) };
    let fg = if primary { rgba(p.primary_fg) } else { rgba(p.ink) };
    let border = if primary { rgba(p.primary_bg) } else { rgba(p.line_soft) };
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(34.0)
        .px(11.0)
        .center()
        .radius(radius::SM)
        .fill(bg)
        .border(1.5, border)
        .hover_fill(if primary { bg.brightness(1.1) } else { rgba(p.sunk) })
        .child(text(label).font(type_::LABEL).color(fg))
}

fn kpi_tile(key: &'static str, label: &'static str, value: String, tone: Rgba8, p: InkwakePalette) -> El {
    col()
        .key(key)
        .grow(1.0)
        .px(12.0)
        .py(8.0)
        .gap(2.0)
        .radius(radius::SM)
        .fill(rgba(p.panel))
        .border(1.0, rgba(p.line_soft))
        .child(text(value).font(type_::TITLE).color(rgba(tone)))
        .child(text(label).font(type_::LABEL).color(rgba(p.muted)))
}

fn status_badge(code: u16, hops: usize, p: InkwakePalette) -> El {
    let (bg, fg) = if code >= 400 {
        (rgba(p.coral_soft), rgba(p.coral))
    } else if hops > 0 || (300..400).contains(&code) {
        (rgba(p.warn_soft), rgba(p.warn))
    } else {
        (rgba(p.good_soft), rgba(p.good))
    };
    let label = if hops > 0 {
        format!("{code} ({hops}h)")
    } else {
        code.to_string()
    };
    el().px(7.0)
        .py(2.0)
        .radius(5.0)
        .fill(bg)
        .child(text(label).font(type_::LABEL).color(fg))
}

fn sort_header_label(label: &str, col: SortColumn, active: SortColumn, desc: bool) -> String {
    if col == active {
        format!("{label} {}", if desc { "v" } else { "^" })
    } else {
        label.to_owned()
    }
}

fn url_row(item: &PageRow, selected: bool, connected: bool, p: InkwakePalette) -> El {
    let id = item.id;
    let fill = if selected { rgba(p.gold_soft) } else { Color::TRANSPARENT };
    let border = if selected { rgba(p.gold) } else { Color::TRANSPARENT };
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
        .h(38.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(6.0)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(if selected { rgba(p.gold_soft) } else { rgba(p.sea_soft) })
        .on_press(move |s: &mut State| s.select_page(id))
        .child(el().w(68.0).child(status_badge(item.status_code, item.redirect_hops, p)))
        .child(
            text(item.url.clone())
                .font(type_::BODY)
                .color(rgba(p.ink))
                .grow(1.5)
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
                .w(60.0),
        );

    if connected {
        let clicks = item
            .overlay
            .as_ref()
            .and_then(|o| o.gsc_clicks_28d)
            .map(|c| c.to_string())
            .unwrap_or_else(|| "-".to_owned());
        r = r.child(text(clicks).font(type_::LABEL).color(rgba(p.sea)).w(56.0));
    }

    r.child(
        text(if item.issues_count == 0 {
            "OK".to_owned()
        } else {
            format!("{} iss", item.issues_count)
        })
        .font(type_::LABEL)
        .color(issue_color)
        .w(56.0),
    )
}

fn diff_panel(s: &State, p: InkwakePalette) -> El {
    let mut box_col = col()
        .key("diff-panel")
        .grow(1.0)
        .shrink()
        .h_full()
        .min_h(0.0)
        .padding(14.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(rgba(p.panel))
        .border(1.5, rgba(p.line_soft));

    let Some(diff) = &s.diff_data else {
        return box_col.child(
            text("Need at least two crawl runs in the local database to compare changes.")
                .font(type_::BODY)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        );
    };

    let base_id = s.diff_base_run_id.unwrap_or(0);
    let cur_id = s.active_run_id.unwrap_or(0);

    box_col = box_col
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text(format!("Local Crawl Diff: Run #{base_id} -> Run #{cur_id}"))
                        .font(type_::TITLE)
                        .color(rgba(p.ink)),
                )
                .child(
                    button("diff-back", "Back to URLs", false, p)
                        .on_press(|s: &mut State| s.toggle_diff()),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(kpi_tile("diff-added", "Added URLs", format!("+{}", diff.added_urls.len()), p.good, p))
                .child(kpi_tile("diff-removed", "Removed URLs", format!("-{}", diff.removed_urls.len()), p.coral, p))
                .child(kpi_tile("diff-status", "Status Changes", diff.status_changes.len().to_string(), p.warn, p))
                .child(kpi_tile("diff-title", "Title Changes", diff.title_changes.len().to_string(), p.sea, p)),
        );

    let mut list = col().key("diff-rows").w_full().gap(8.0);

    for (idx, sc) in diff.status_changes.iter().enumerate() {
        list = list.child(
            row()
                .key(format!("diff-st-{idx}"))
                .w_full()
                .padding(10.0)
                .gap(10.0)
                .center_y()
                .radius(8.0)
                .fill(rgba(p.coral_soft))
                .child(text(format!("{} -> {}", sc.old_status, sc.new_status)).font(type_::LABEL).color(rgba(p.coral)).w(76.0))
                .child(text(sc.url.clone()).font(type_::BODY).color(rgba(p.ink)).grow(1.0).shrink().truncate()),
        );
    }
    for (idx, tc) in diff.title_changes.iter().enumerate() {
        list = list.child(
            col()
                .key(format!("diff-ti-{idx}"))
                .w_full()
                .padding(10.0)
                .gap(3.0)
                .radius(8.0)
                .fill(rgba(p.sea_soft))
                .child(text(format!("Title updated: {}", tc.url)).font(type_::LABEL).color(rgba(p.sea)).truncate())
                .child(
                    text(format!(
                        "{} -> {}",
                        tc.old_title.as_deref().unwrap_or("(none)"),
                        tc.new_title.as_deref().unwrap_or("(none)")
                    ))
                    .font(type_::LABEL)
                    .color(rgba(p.ink))
                    .truncate(),
                ),
        );
    }
    for (idx, url) in diff.added_urls.iter().enumerate() {
        list = list.child(
            row()
                .key(format!("diff-add-{idx}"))
                .w_full()
                .padding(10.0)
                .gap(10.0)
                .center_y()
                .radius(8.0)
                .fill(rgba(p.good_soft))
                .child(text("ADDED").font(type_::LABEL).color(rgba(p.good)).w(68.0))
                .child(text(url.clone()).font(type_::BODY).color(rgba(p.ink)).grow(1.0).shrink().truncate()),
        );
    }
    for (idx, url) in diff.removed_urls.iter().enumerate() {
        list = list.child(
            row()
                .key(format!("diff-rem-{idx}"))
                .w_full()
                .padding(10.0)
                .gap(10.0)
                .center_y()
                .radius(8.0)
                .fill(rgba(p.warn_soft))
                .child(text("REMOVED").font(type_::LABEL).color(rgba(p.warn)).w(68.0))
                .child(text(url.clone()).font(type_::BODY).color(rgba(p.ink)).grow(1.0).shrink().truncate()),
        );
    }

    box_col.child(list.scroll(ScrollSpec::default()).grow(1.0).shrink().min_h(0.0))
}

fn inspector_pane(s: &State, p: InkwakePalette) -> El {
    let mut pane = col()
        .key("inspector-pane")
        .w(340.0)
        .h_full()
        .min_h(0.0)
        .padding(14.0)
        .gap(10.0)
        .radius(radius::MD)
        .fill(rgba(p.panel))
        .border(1.5, rgba(p.line_soft));

    let Some(detail) = &s.inspector else {
        return pane.child(
            text("Select a crawled URL to inspect headers, links, and technical SEO issues.")
                .font(type_::BODY)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        );
    };

    pane = pane
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text("Page Inspector").font(type_::TITLE).color(rgba(p.ink)))
                .child(status_badge(detail.row.status_code, detail.row.redirect_hops, p)),
        )
        .child(
            text(detail.row.url.clone())
                .font(type_::LABEL)
                .color(rgba(p.sea))
                .truncate(),
        )
        .child(
            col()
                .w_full()
                .padding(10.0)
                .gap(5.0)
                .radius(radius::SM)
                .fill(rgba(p.sunk))
                .child(
                    text(format!("Title: {}", detail.row.title.as_deref().unwrap_or("Missing")))
                        .font(type_::LABEL)
                        .color(rgba(p.ink))
                        .truncate(),
                )
                .child(
                    text(format!("H1: {}", detail.row.h1.as_deref().unwrap_or("Missing")))
                        .font(type_::LABEL)
                        .color(rgba(p.ink2))
                        .truncate(),
                )
                .child(
                    text(format!(
                        "Words: {}  |  Inlinks: {}  |  Outlinks: {}  |  {} ms",
                        detail.row.word_count,
                        detail.inlinks.len(),
                        detail.outlinks.len(),
                        detail.row.response_time_ms
                    ))
                    .font(type_::LABEL)
                    .color(rgba(p.muted)),
                )
                .child(
                    text(format!(
                        "ADR-0033 raw snapshot: {}",
                        if detail.has_raw_snapshot { "Captured (gzip ready)" } else { "None" }
                    ))
                    .font(type_::LABEL)
                    .color(rgba(p.good)),
                ),
        );

    let mut issues_col = col().w_full().gap(6.0).child(
        text(format!("Issues ({})", detail.issues.len()))
            .font(type_::LABEL)
            .color(rgba(p.ink)),
    );

    if detail.issues.is_empty() {
        issues_col = issues_col.child(
            el().w_full()
                .padding(9.0)
                .radius(radius::SM)
                .fill(rgba(p.good_soft))
                .child(text("No technical issues found on this page.").font(type_::LABEL).color(rgba(p.good))),
        );
    } else {
        for (idx, issue) in detail.issues.iter().enumerate() {
            let (bg, fg) = match issue.severity {
                IssueSeverity::Critical => (rgba(p.coral_soft), rgba(p.coral)),
                IssueSeverity::Warning => (rgba(p.warn_soft), rgba(p.warn)),
                IssueSeverity::Info => (rgba(p.sea_soft), rgba(p.sea)),
            };
            issues_col = issues_col.child(
                col()
                    .key(format!("issue-{idx}"))
                    .w_full()
                    .padding(8.0)
                    .gap(2.0)
                    .radius(radius::SM)
                    .fill(bg)
                    .child(text(issue.code.clone()).font(type_::LABEL).color(fg))
                    .child(
                        text(issue.message.clone())
                            .font(type_::LABEL)
                            .color(rgba(p.ink))
                            .w_full()
                            .wrap(),
                    ),
            );
        }
    }

    if !detail.redirect_chain.is_empty() {
        let mut hops_col = col().w_full().gap(4.0).child(
            text(format!("Redirect Chain ({} hops)", detail.redirect_chain.len()))
                .font(type_::LABEL)
                .color(rgba(p.ink)),
        );
        for (idx, hop) in detail.redirect_chain.iter().enumerate() {
            hops_col = hops_col.child(
                text(format!("{} -> {}", hop.status_code, hop.url))
                    .key(format!("hop-{idx}"))
                    .font(type_::LABEL)
                    .color(rgba(p.warn))
                    .truncate(),
            );
        }
        pane = pane.child(hops_col);
    }

    if let Some(overlay) = &detail.overlay {
        let mut cloud_card = col()
            .key("cloud-overlay-card")
            .w_full()
            .padding(10.0)
            .gap(4.0)
            .radius(radius::SM)
            .fill(rgba(p.gold_soft))
            .border(1.0, rgba(p.gold))
            .child(
                text("AnchorGenius Cloud Overlay (GSC + Layer 2)")
                    .font(type_::LABEL)
                    .color(rgba(p.ink)),
            )
            .child(
                text(format!(
                    "28d Clicks: {}  |  Impr: {}  |  Pos: {}",
                    overlay.gsc_clicks_28d.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                    overlay.gsc_impressions_28d.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                    overlay.avg_position.map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".into()),
                ))
                .font(type_::LABEL)
                .color(rgba(p.ink2)),
            )
            .child(
                text(format!(
                    "Suggested section links: {}",
                    overlay.suggested_section_links
                ))
                .font(type_::LABEL)
                .color(rgba(p.good)),
            );
        if let Some(comp) = &overlay.cannibalizing_with {
            cloud_card = cloud_card.child(
                text(format!("Competes with: {comp}"))
                    .font(type_::LABEL)
                    .color(rgba(p.coral))
                    .truncate(),
            );
        }
        pane = pane.child(cloud_card);
    }

    let footer_card = match s.app.cloud_state() {
        CloudConnectionState::OfflineOss => col()
            .key("open-connect-card")
            .cursor(Cursor::Pointer)
            .w_full()
            .padding(10.0)
            .gap(3.0)
            .radius(radius::SM)
            .fill(rgba(p.gold_soft))
            .border(1.0, rgba(p.gold))
            .on_press(|s: &mut State| s.connect_modal_open = true)
            .child(
                text("Unlock AnchorGenius Cloud")
                    .font(type_::LABEL)
                    .color(rgba(p.ink)),
            )
            .child(
                text("Sync for GSC clicks, Layer 2 links, and MCP.")
                    .font(type_::LABEL)
                    .color(rgba(p.ink2)),
            ),
        CloudConnectionState::Connected { org_slug, plan_tier } => col()
            .w_full()
            .padding(10.0)
            .gap(3.0)
            .radius(radius::SM)
            .fill(rgba(p.sea_soft))
            .border(1.0, rgba(p.sea))
            .child(
                text(format!("Synced to {org_slug} ({plan_tier})"))
                    .font(type_::LABEL)
                    .color(rgba(p.ink)),
            )
            .child(
                text("Live in Web App and queryable in Claude MCP.")
                    .font(type_::LABEL)
                    .color(rgba(p.ink2)),
            ),
    };

    pane.child(issues_col).child(spacer()).child(footer_card)
}

fn connect_modal(s: &State, p: InkwakePalette) -> El {
    let field = |key: &'static str,
                 lbl: &'static str,
                 placeholder: &'static str,
                 edit: &TextEdit,
                 setter: fn(&mut State) -> &mut TextEdit| {
        col().w_full().gap(4.0).child(text(lbl).font(type_::LABEL).color(rgba(p.ink2))).child(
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

    let card = col()
        .key("connect-modal-card")
        .w(510.0)
        .padding(20.0)
        .gap(12.0)
        .radius(radius::MD)
        .fill(rgba(p.panel))
        .border(2.0, rgba(p.line))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .justify_between()
                .child(text("Connect & Sync to AnchorGenius Cloud").font(type_::TITLE).color(rgba(p.ink)))
                .child(
                    el().px(8.0)
                        .py(3.0)
                        .radius(999.0)
                        .fill(rgba(p.gold_soft))
                        .child(text("ADR-0033 · 0 fetch credits").font(type_::LABEL).color(rgba(p.ink))),
                ),
        )
        .child(
            text("Uploads gzipped raw HTML snapshots, runs Layer 2 section parsing, and pulls 28d GSC clicks and link counts back into this grid.")
                .font(type_::LABEL)
                .color(rgba(p.muted))
                .w_full()
                .wrap(),
        )
        .child(field("cloud-url", "AnchorGenius API URL", "https://anchorgenius.com", &s.cloud_url_input, |s| &mut s.cloud_url_input))
        .child(field("cloud-website", "Website ID", "1", &s.cloud_website_input, |s| &mut s.cloud_website_input))
        .child(field("cloud-org", "Organization Slug", "example-shop", &s.cloud_org_input, |s| &mut s.cloud_org_input))
        .child(field("cloud-token", "API Bearer Token (archive:write)", "ag_tok_...", &s.cloud_token_input, |s| &mut s.cloud_token_input))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(spacer())
                .child(
                    button("modal-cancel", "Cancel", false, p)
                        .on_press(|s: &mut State| s.connect_modal_open = false),
                )
                .child(
                    button("modal-sync-submit", "Sync Crawl & Pull Overlays", true, p)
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

fn view(s: &State, _cx: &mut Cx<State>) -> El {
    let p = InkwakePalette::for_mode(s.dark);

    let connected = !matches!(s.app.cloud_state(), CloudConnectionState::OfflineOss);
    let (cloud_label, cloud_bg, cloud_fg) = match s.app.cloud_state() {
        CloudConnectionState::OfflineOss => (
            if s.sync_in_progress {
                "Syncing ADR-0033...".to_owned()
            } else {
                "Cloud Sync".to_owned()
            },
            rgba(p.gold_soft),
            rgba(p.ink),
        ),
        CloudConnectionState::Connected { org_slug, plan_tier } => (
            format!("Cloud: {org_slug} ({plan_tier})"),
            rgba(p.good_soft),
            rgba(p.good),
        ),
    };

    let js_label = if !s.chrome_available {
        "JS: No Chrome"
    } else if s.render_js {
        "JS: On"
    } else {
        "JS: Off"
    };

    let top_bar = row()
        .key("top-bar")
        .w_full()
        .gap(8.0)
        .center_y()
        .padding(11.0)
        .radius(radius::MD)
        .fill(rgba(p.panel))
        .border(1.5, rgba(p.line))
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(el().size(10.0, 10.0).radius(5.0).fill(rgba(p.gold)))
                .child(text("AnchorGenius Crawl").font(type_::TITLE).color(rgba(p.ink))),
        )
        .child(
            text_input(&s.url_input, type_::BODY)
                .key("url-input")
                .label("Start URL")
                .placeholder("https://your-site.com", rgba(p.muted))
                .color(rgba(p.ink))
                .grow(1.0)
                .shrink()
                .h(34.0)
                .px(10.0)
                .py(7.0)
                .radius(radius::SM)
                .fill(rgba(p.sunk))
                .border(1.0, rgba(p.line_soft))
                .focus_border(rgba(p.gold))
                .on_edit(|s: &mut State| &mut s.url_input),
        )
        .child(
            el().key("js-toggle")
                .role("button")
                .label(js_label)
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(34.0)
                .px(10.0)
                .center()
                .radius(radius::SM)
                .fill(if s.render_js { rgba(p.sea_soft) } else { rgba(p.panel) })
                .border(1.5, if s.render_js { rgba(p.sea) } else { rgba(p.line_soft) })
                .on_press(|s: &mut State| {
                    if s.chrome_available {
                        s.render_js = !s.render_js;
                    } else {
                        s.error_line = Some("No Chrome/Chromium binary detected on PATH.".into());
                    }
                })
                .child(
                    text(js_label)
                        .font(type_::LABEL)
                        .color(if s.render_js { rgba(p.sea) } else { rgba(p.ink2) }),
                ),
        )
        .child(
            button(
                "crawl-action",
                if s.running { "Stop crawl" } else { "Start crawl" },
                true,
                p,
            )
            .on_press(|s: &mut State| s.start_or_stop_crawl()),
        )
        .child(
            button("theme-toggle", if s.dark { "Light" } else { "Dark" }, false, p)
                .on_press(|s: &mut State| s.dark = !s.dark),
        )
        .child(
            el().key("cloud-sync-btn")
                .role("button")
                .label(cloud_label.as_str())
                .focusable(true)
                .cursor(Cursor::Pointer)
                .h(34.0)
                .px(11.0)
                .center()
                .radius(999.0)
                .fill(cloud_bg)
                .border(1.0, rgba(p.gold))
                .on_press(|s: &mut State| s.connect_modal_open = true)
                .child(text(cloud_label).font(type_::LABEL).color(cloud_fg)),
        );

    let kpis = row()
        .key("kpi-strip")
        .w_full()
        .gap(8.0)
        .child(kpi_tile("kpi-total", "Total URLs", s.summary.total_pages.to_string(), p.ink, p))
        .child(kpi_tile("kpi-2xx", "2xx OK", s.summary.status_2xx.to_string(), p.good, p))
        .child(kpi_tile("kpi-3xx", "Redirects", s.summary.status_3xx.to_string(), p.warn, p))
        .child(kpi_tile("kpi-4xx", "4xx Broken", s.summary.status_4xx.to_string(), p.coral, p))
        .child(kpi_tile("kpi-5xx", "5xx Errors", s.summary.status_5xx.to_string(), p.coral, p))
        .child(kpi_tile("kpi-crit", "Critical Issues", s.summary.critical_issues.to_string(), p.coral, p))
        .child(kpi_tile("kpi-ms", "Avg Response", format!("{} ms", s.summary.avg_response_ms), p.sea, p));

    let mut filter_chips = row().key("filter-chips").gap(6.0).center_y();
    for (label, filt) in FILTERS {
        let active = !s.show_diff && s.filter == *filt;
        let f = *filt;
        filter_chips = filter_chips.child(
            el().key(format!("filter-{label}"))
                .role("button")
                .label(*label)
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(10.0)
                .py(6.0)
                .radius(999.0)
                .fill(if active { rgba(p.primary_bg) } else { rgba(p.panel) })
                .border(1.0, if active { rgba(p.primary_bg) } else { rgba(p.line_soft) })
                .on_press(move |s: &mut State| s.set_filter(f))
                .child(
                    text(*label)
                        .font(type_::LABEL)
                        .color(if active { rgba(p.primary_fg) } else { rgba(p.ink2) }),
                ),
        );
    }

    let mut run_controls = row().key("run-controls").gap(6.0).center_y();
    for run in s.runs.iter().take(3) {
        let rid = run.id;
        let active = s.active_run_id == Some(rid);
        run_controls = run_controls.child(
            el().key(format!("run-chip-{rid}"))
                .role("button")
                .label(format!("Run #{rid}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(if active { rgba(p.sea_soft) } else { rgba(p.panel) })
                .border(1.0, if active { rgba(p.sea) } else { rgba(p.line_soft) })
                .on_press(move |s: &mut State| s.select_run(rid))
                .child(
                    text(format!("#{rid}"))
                        .font(type_::LABEL)
                        .color(if active { rgba(p.sea) } else { rgba(p.muted) }),
                ),
        );
    }

    if s.runs.len() >= 2 {
        run_controls = run_controls.child(
            el().key("diff-toggle")
                .role("button")
                .label("Diff")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .px(9.0)
                .py(5.0)
                .radius(6.0)
                .fill(if s.show_diff { rgba(p.gold_soft) } else { rgba(p.panel) })
                .border(1.0, if s.show_diff { rgba(p.gold) } else { rgba(p.line_soft) })
                .on_press(|s: &mut State| s.toggle_diff())
                .child(text("Diff").font(type_::LABEL).color(rgba(p.ink))),
        );
    }

    run_controls = run_controls.child(
        el().key("export-csv-btn")
            .role("button")
            .label("Export CSV")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .px(9.0)
            .py(5.0)
            .radius(6.0)
            .fill(rgba(p.panel))
            .border(1.0, rgba(p.line_soft))
            .on_press(|s: &mut State| s.export_current_csv())
            .child(text("CSV").font(type_::LABEL).color(rgba(p.ink2))),
    );

    let filter_bar = row()
        .key("filter-bar")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(filter_chips)
        .child(
            text_input(&s.search_input, type_::BODY)
                .key("search-input")
                .label("Filter URLs")
                .placeholder("Filter URL, title, or H1...", rgba(p.muted))
                .color(rgba(p.ink))
                .grow(1.0)
                .shrink()
                .h(32.0)
                .px(10.0)
                .py(6.0)
                .radius(radius::SM)
                .fill(rgba(p.panel))
                .border(1.0, rgba(p.line_soft))
                .focus_border(rgba(p.gold))
                .on_edit(|s: &mut State| &mut s.search_input),
        )
        .child(run_controls)
        .child(
            text(format!("{} / {}", s.slice.rows.len(), s.slice.total_matching))
                .font(type_::LABEL)
                .color(rgba(p.muted)),
        );

    let sort_btn = |key: &'static str, lbl: &'static str, col: SortColumn, width: Option<f32>, grow: Option<f32>| {
        let mut cell = el()
            .key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| s.toggle_sort(col))
            .child(
                text(sort_header_label(lbl, col, s.sort, s.descending))
                    .font(type_::LABEL)
                    .color(if s.sort == col { rgba(p.ink) } else { rgba(p.muted) }),
            );
        if let Some(w) = width {
            cell = cell.w(w);
        }
        if let Some(g) = grow {
            cell = cell.grow(g).shrink();
        }
        cell
    };

    let mut table_header = row()
        .key("table-header")
        .w_full()
        .h(30.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .fill(rgba(p.sunk))
        .radius(6.0)
        .child(sort_btn("sort-Status", "Status", SortColumn::Status, Some(68.0), None))
        .child(sort_btn("sort-URL", "URL", SortColumn::Url, None, Some(1.5)))
        .child(text("Title").font(type_::LABEL).color(rgba(p.muted)).grow(1.0).shrink())
        .child(sort_btn("sort-Depth", "Depth", SortColumn::Depth, Some(42.0), None))
        .child(sort_btn("sort-Words", "Words", SortColumn::WordCount, Some(60.0), None));
    if connected {
        table_header = table_header.child(text("Clicks").font(type_::LABEL).color(rgba(p.sea)).w(56.0));
    }
    table_header = table_header.child(sort_btn("sort-Health", "Health", SortColumn::Issues, Some(56.0), None));

    let rows_area = if s.slice.rows.is_empty() {
        el().key("empty-table")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(24.0)
            .center()
            .child(
                text("No URLs match this view. Start a crawl or clear filters.")
                    .font(type_::BODY)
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
                40.0,
                |s: &State, i| Cow::Owned(format!("url-row-{}", s.slice.rows[i].id)),
                move |s: &State, i| {
                    let item = &s.slice.rows[i];
                    let selected = s.selected_page_id == Some(item.id);
                    url_row(item, selected, connected, p)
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

    let left_pane = if s.show_diff {
        diff_panel(s, p)
    } else {
        col()
            .key("table-pane")
            .grow(1.0)
            .shrink()
            .h_full()
            .min_h(0.0)
            .padding(10.0)
            .gap(6.0)
            .radius(radius::MD)
            .fill(rgba(p.panel))
            .border(1.5, rgba(p.line_soft))
            .child(table_header)
            .child(rows_area)
    };

    let status_bar = row()
        .key("status-bar")
        .w_full()
        .center_y()
        .justify_between()
        .px(6.0)
        .child(
            text(
                s.error_line
                    .as_deref()
                    .unwrap_or(s.status_line.as_str())
                    .to_owned(),
            )
            .font(type_::LABEL)
            .color(if s.error_line.is_some() { rgba(p.coral) } else { rgba(p.muted) })
            .truncate(),
        )
        .child(
            text("Client: Rune | Core: crawl-app-api (replaceable)")
                .font(type_::LABEL)
                .color(rgba(p.muted)),
        );

    let main_col = col()
        .key("main-shell")
        .w_full()
        .h_full()
        .padding(14.0)
        .gap(10.0)
        .fill(rgba(p.paper))
        .child(top_bar)
        .child(kpis)
        .child(filter_bar)
        .child(
            row()
                .key("workspace")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .child(left_pane)
                .child(inspector_pane(s, p)),
        )
        .child(status_bar);

    let mut root = el().key("root").w_full().h_full().child(main_col);
    if s.connect_modal_open {
        root = root.child(connect_modal(s, p));
    }
    root
}

fn spec() -> AppSpec<State> {
    AppSpec {
        scenes: &[
            ("seeded", |s| *s = State::seeded(false, StatusFilter::All)),
            ("dark", |s| *s = State::seeded(true, StatusFilter::All)),
            ("connected", |s| *s = State::seeded_connected(false, StatusFilter::All)),
            ("connected-dark", |s| *s = State::seeded_connected(true, StatusFilter::All)),
            ("diff", |s| *s = State::seeded_diff(false)),
            ("connect", |s| *s = State::seeded_connect_modal(false)),
            ("issues", |s| *s = State::seeded(false, StatusFilter::WithIssues)),
            ("empty", |s| *s = State::empty()),
        ],
        poll: Some(poll),
        ..AppSpec::new(
            "AnchorGenius Crawl",
            (1260.0, 780.0),
            State::interactive_default,
            view,
        )
    }
}

fn main() {
    App::new(spec()).strict_keys(true).run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn rune_client_filters_sorts_inspects_and_toggles_inkwake_theme() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(
            State::seeded(false, StatusFilter::All),
            view,
            (1260.0, 780.0),
            env,
        );
        rt.frame(0.0);
        assert_eq!(rt.state.slice.total_matching, 12);

        // Sort by Words (descending first: 2140w flat-feet guide moves to row 0).
        let (sx, sy) = rt.find("sort-Words").expect("Words header");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.sort, SortColumn::WordCount);
        assert!(rt.state.descending);
        assert_eq!(rt.state.slice.rows[0].word_count, 2140);

        // Filter to Issues only.
        let (x, y) = rt.find("filter-Issues").expect("Issues chip");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.filter, StatusFilter::WithIssues);
        assert_eq!(rt.state.slice.total_matching, 6);

        // Toggle dark mode.
        let (dx, dy) = rt.find("theme-toggle").expect("theme button");
        rt.pointer_down(dx, dy);
        rt.pointer_up(dx, dy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.dark);
    }

    #[test]
    fn rune_client_opens_connect_modal_and_renders_diff_view() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(State::seeded_diff(false), view, (1260.0, 780.0), env);
        rt.frame(0.0);
        assert!(rt.find("diff-panel").is_some());
        assert!(rt.state.diff_data.as_ref().is_some_and(|d| !d.added_urls.is_empty()));

        // Open Cloud Connect modal and cancel cleanly.
        let (cx, cy) = rt.find("cloud-sync-btn").expect("cloud button");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.connect_modal_open);
        assert!(rt.find("connect-modal-card").is_some());

        let (kx, ky) = rt.find("modal-cancel").expect("cancel button");
        rt.pointer_down(kx, ky);
        rt.pointer_up(kx, ky);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.connect_modal_open);
    }

    #[test]
    fn rune_client_renders_connected_cloud_overlays() {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(
            State::seeded_connected(false, StatusFilter::All),
            view,
            (1260.0, 780.0),
            env,
        );
        rt.frame(0.0);
        assert!(rt.find("cloud-overlay-card").is_some());
    }

    #[test]
    fn rune_client_virtualizes_10k_url_rows_and_scrolls_deep() {
        let mut state = State::empty();
        let total = 10_000usize;
        let rows: Vec<PageRow> = (0..total)
            .map(|i| PageRow {
                id: (i + 1) as i64,
                url: format!("https://scale.test/products/item-{i:05}"),
                final_url: format!("https://scale.test/products/item-{i:05}"),
                status_code: if i % 97 == 0 { 404 } else { 200 },
                depth: (i % 5) as u32,
                title: Some(format!("Running Product #{i}")),
                h1: Some(format!("Running Product #{i}")),
                word_count: 450 + (i % 1200) as u32,
                internal_links_count: 14,
                external_links_count: 2,
                redirect_hops: 0,
                issues_count: usize::from(i % 97 == 0),
                critical_count: usize::from(i % 97 == 0),
                response_time_ms: 48,
                overlay: None,
            })
            .collect();
        state.slice = PageSlice {
            total_matching: total,
            offset: 0,
            rows,
        };
        state.summary.total_pages = total;
        state.selected_page_id = Some(1);
        state.rows_version = 1;

        let mut rt = Runtime::new(
            state,
            view,
            (1260.0, 780.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        let mounted_row_ids = |rt: &Runtime<State>| -> Vec<i64> {
            rt.elements()
                .into_iter()
                .filter_map(|e| {
                    e.path
                        .rsplit('/')
                        .next()
                        .and_then(|seg| seg.strip_prefix("url-row-"))
                        .and_then(|num| num.parse::<i64>().ok())
                })
                .collect()
        };

        let initial_ids = mounted_row_ids(&rt);
        assert!(
            !initial_ids.is_empty() && initial_ids.len() < 120,
            "expected virtualized window < 120 rows out of 10,000, got {}",
            initial_ids.len()
        );
        assert!(rt.find("url-row-1").is_some(), "top row should be mounted");
        assert!(
            rt.find("url-row-5000").is_none(),
            "row 5000 must not be mounted before scrolling"
        );

        // Scroll directly to row ~5000 (5000 * 40px = 200,000px).
        rt.update(|_, tx| tx.scroll_to_instant("url-scroll", 0.0, 200_000.0));
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }

        let scrolled_ids = mounted_row_ids(&rt);
        assert!(
            !scrolled_ids.is_empty() && scrolled_ids.len() < 120,
            "expected virtualized window < 120 rows after scrolling, got {}",
            scrolled_ids.len()
        );
        assert!(
            rt.find("url-row-1").is_none(),
            "top row should be unmounted after scrolling deep"
        );
        let min_deep = *scrolled_ids.iter().min().expect("non-empty scrolled rows");
        let max_deep = *scrolled_ids.iter().max().expect("non-empty scrolled rows");
        assert!(
            min_deep >= 4_500 && max_deep <= 5_600,
            "expected mounted deep window near row 5000, got {min_deep}..={max_deep}"
        );

        // Click a visible deep row and confirm selection updates cleanly at 200,000px offset.
        let target_id = scrolled_ids[scrolled_ids.len() / 2];
        let target_key = format!("url-row-{target_id}");
        let (rx, ry) = rt.find(&target_key).expect("visible deep row");
        rt.pointer_down(rx, ry);
        rt.pointer_up(rx, ry);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.selected_page_id, Some(target_id));
    }
}
