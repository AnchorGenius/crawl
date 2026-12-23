use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use thiserror::Error;
use tokio::sync::{Mutex, Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep};
use url::Url;

use crate::charset::decode_html_body;
use crate::js_renderer::{CHROME_BIN_ENV, JsBrowserRenderer, detect_chrome_binary};
use crate::net_guard::NetworkGuard;
use crate::parser::{compress_snapshot, detect_issues, is_in_host_scope, normalize_url, parse_html};
use crate::renderer::{
    FetchOutcome, HttpRenderer, PageRenderer, RenderError, TextFetchOutcome,
};
use crate::robots::RobotsPolicy;
use crate::sitemap::{ParsedSitemap, decode_sitemap_bytes, parse_sitemap_xml};
use crate::types::{CrawlConfig, CrawlPhase, CrawlProgressEvent, CrawledPage};

const MAX_CHILD_SITEMAPS: usize = 64;
const SITEMAP_CONCURRENCY: usize = 4;
const SITEMAP_DISCOVERY_BUDGET: Duration = Duration::from_secs(20);

#[derive(Debug, Error)]
pub enum CrawlError {
    #[error("invalid start URL: {0}")]
    InvalidStartUrl(String),
    #[error("renderer error: {0}")]
    Renderer(#[from] RenderError),
}

/// Normalize and validate a user-entered start URL, prepending `https://` when no scheme is present.
pub fn normalize_start_url(raw: &str) -> Result<String, CrawlError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CrawlError::InvalidStartUrl("start URL is empty".into()));
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let parsed = Url::parse(&with_scheme).map_err(|e| CrawlError::InvalidStartUrl(e.to_string()))?;
    if parsed.host_str().is_none() {
        return Err(CrawlError::InvalidStartUrl(
            "start URL must include a valid host".into(),
        ));
    }
    normalize_url(&parsed)
        .ok_or_else(|| CrawlError::InvalidStartUrl("only http and https URLs are supported".into()))
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

async fn wait_for_cancel(cancel_rx: &mut watch::Receiver<bool>) {
    loop {
        if *cancel_rx.borrow_and_update() {
            return;
        }
        if cancel_rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn hosts_equal(a: &Url, b: &Url) -> bool {
    match (a.host_str(), b.host_str()) {
        (Some(ah), Some(bh)) => ah.eq_ignore_ascii_case(bh),
        _ => false,
    }
}

/// Return true when two URLs share the same host or differ only by a leading `www.` prefix.
fn is_www_equivalent_host(a: &Url, b: &Url) -> bool {
    let (Some(ah), Some(bh)) = (a.host_str(), b.host_str()) else {
        return false;
    };
    let al = ah.to_ascii_lowercase();
    let bl = bh.to_ascii_lowercase();
    al == bl
        || al.strip_prefix("www.") == Some(bl.as_str())
        || bl.strip_prefix("www.") == Some(al.as_str())
}

fn canonical_origin_url(url: &Url) -> Option<Url> {
    let host = url.host_str()?;
    let port_part = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    Url::parse(&format!("{}://{}{}/", url.scheme(), host, port_part)).ok()
}

struct HostPacer {
    min_interval: Duration,
    next_slot: Mutex<Instant>,
}

impl HostPacer {
    fn new(rps: f64) -> Self {
        let clamped = rps.clamp(0.1, 200.0);
        Self {
            min_interval: Duration::from_secs_f64(1.0 / clamped),
            next_slot: Mutex::new(Instant::now()),
        }
    }

    async fn wait_cancellable(&self, cancel_rx: &mut watch::Receiver<bool>) -> bool {
        if *cancel_rx.borrow() {
            return false;
        }
        let target = {
            let mut slot = self.next_slot.lock().await;
            let now = Instant::now();
            let scheduled = if *slot > now { *slot } else { now };
            *slot = scheduled + self.min_interval;
            scheduled
        };
        let now = Instant::now();
        if target > now {
            tokio::select! {
                biased;
                _ = wait_for_cancel(cancel_rx) => return false,
                () = sleep(target - now) => {}
            }
        }
        !*cancel_rx.borrow()
    }
}

/// Thread-safe set of URL exclude patterns (Weirs) that can be updated mid-crawl.
#[derive(Clone, Default)]
pub struct LiveWeirs {
    patterns: Arc<RwLock<Vec<String>>>,
}

impl LiveWeirs {
    pub fn from_patterns(patterns: &[String]) -> Self {
        let cleaned: Vec<String> = patterns
            .iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        Self {
            patterns: Arc::new(RwLock::new(cleaned)),
        }
    }

    pub fn add(&self, pattern: impl Into<String>) {
        let norm = pattern.into().trim().to_ascii_lowercase();
        if norm.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.patterns.write()
            && !guard.contains(&norm)
        {
            guard.push(norm);
        }
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.patterns
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn is_excluded(&self, url: &str) -> bool {
        let Ok(guard) = self.patterns.read() else {
            return false;
        };
        if guard.is_empty() {
            return false;
        }
        let lower = url.to_ascii_lowercase();
        guard.iter().any(|pat| {
            let trimmed = pat.trim_end_matches('*');
            !trimmed.is_empty() && lower.contains(trimmed)
        })
    }
}

/// Async breadth-first SEO crawler supporting cancellation, politeness, live weirs, and pluggable renderers.
pub struct CrawlEngine {
    renderer: Arc<dyn PageRenderer>,
    /// Guard of the renderer, also used for robots.txt. Without one, the start URL decides.
    guard: Option<NetworkGuard>,
}

impl CrawlEngine {
    pub fn with_renderer(renderer: Arc<dyn PageRenderer>) -> Self {
        Self {
            renderer,
            guard: None,
        }
    }

    pub fn new_http(config: &CrawlConfig) -> Result<Self, CrawlError> {
        Self::http_with_guard(config, NetworkGuard::for_site(&config.start_url))
    }

    fn http_with_guard(config: &CrawlConfig, guard: NetworkGuard) -> Result<Self, CrawlError> {
        let renderer = HttpRenderer::new(&config.user_agent, config.timeout_ms, guard.clone())?;
        Ok(Self {
            renderer: Arc::new(renderer),
            guard: Some(guard),
        })
    }

    fn guard_for(&self, config: &CrawlConfig) -> NetworkGuard {
        self.guard
            .clone()
            .unwrap_or_else(|| NetworkGuard::for_site(&config.start_url))
    }

    /// Build a crawl engine matching `config.render_js`.
    ///
    /// Uses `JsBrowserRenderer` when `render_js` is true (returning `CrawlError::Renderer` if no
    /// local Chrome or Chromium binary is found) and `HttpRenderer` when false.
    pub fn for_config(config: &CrawlConfig) -> Result<Self, CrawlError> {
        Self::for_config_with_guard(config, NetworkGuard::for_site(&config.start_url))
    }

    /// Like [`Self::for_config`], but `guard` decides which addresses the crawl may reach, and not
    /// the start URL. Use this when the start URL comes from another system.
    pub fn for_config_with_guard(
        config: &CrawlConfig,
        guard: NetworkGuard,
    ) -> Result<Self, CrawlError> {
        let chrome = if config.render_js {
            detect_chrome_binary()
        } else {
            None
        };
        Self::for_config_with_chrome(config, chrome, guard)
    }

    fn for_config_with_chrome(
        config: &CrawlConfig,
        chrome_bin: Option<PathBuf>,
        guard: NetworkGuard,
    ) -> Result<Self, CrawlError> {
        if config.render_js {
            let bin = chrome_bin.ok_or_else(|| {
                RenderError::BrowserUnavailable(format!(
                    "no Chrome or Chromium binary found on PATH; install Chrome or set {CHROME_BIN_ENV}"
                ))
            })?;
            let renderer = JsBrowserRenderer::with_binary(
                &config.user_agent,
                config.timeout_ms,
                bin,
                guard.clone(),
            )?;
            return Ok(Self {
                renderer: Arc::new(renderer),
                guard: Some(guard),
            });
        }
        Self::http_with_guard(config, guard)
    }

    pub async fn run(
        &self,
        config: CrawlConfig,
        tx: mpsc::Sender<CrawlProgressEvent>,
        cancel_rx: watch::Receiver<bool>,
    ) -> Result<(), CrawlError> {
        let weirs = LiveWeirs::from_patterns(&config.exclude_patterns);
        self.run_with_weirs(config, weirs, tx, cancel_rx).await
    }

    pub async fn run_with_weirs(
        &self,
        config: CrawlConfig,
        weirs: LiveWeirs,
        tx: mpsc::Sender<CrawlProgressEvent>,
        cancel_rx: watch::Receiver<bool>,
    ) -> Result<(), CrawlError> {
        self.run_with_weirs_and_sitemap_budget(
            config,
            weirs,
            tx,
            cancel_rx,
            SITEMAP_DISCOVERY_BUDGET,
        )
        .await
    }

    async fn run_with_weirs_and_sitemap_budget(
        &self,
        config: CrawlConfig,
        weirs: LiveWeirs,
        tx: mpsc::Sender<CrawlProgressEvent>,
        cancel_rx: watch::Receiver<bool>,
        sitemap_budget: Duration,
    ) -> Result<(), CrawlError> {
        let robots_fetcher = HttpRobotsFetcher {
            guard: self.guard_for(&config),
        };
        self.run_with_weirs_budget_and_robots(
            config,
            weirs,
            tx,
            cancel_rx,
            sitemap_budget,
            &robots_fetcher,
        )
        .await
    }

    async fn run_with_weirs_budget_and_robots(
        &self,
        config: CrawlConfig,
        weirs: LiveWeirs,
        tx: mpsc::Sender<CrawlProgressEvent>,
        mut cancel_rx: watch::Receiver<bool>,
        sitemap_budget: Duration,
        robots_fetcher: &dyn RobotsFetcher,
    ) -> Result<(), CrawlError> {
        let start_norm = normalize_start_url(&config.start_url)?;
        let mut scope_base_url =
            Url::parse(&start_norm).map_err(|e| CrawlError::InvalidStartUrl(e.to_string()))?;

        let _ = tx
            .send(CrawlProgressEvent::Started {
                start_url: start_norm.clone(),
            })
            .await;

        let RobotsFetchResult {
            policy: mut robots,
            found: robots_found,
            final_url: mut robots_final_url,
            unavailable: robots_unavailable,
        } = if config.respect_robots {
            let host = scope_base_url
                .host_str()
                .unwrap_or("target host")
                .to_owned();
            let _ = tx
                .send(CrawlProgressEvent::PhaseChanged {
                    phase: CrawlPhase::FetchingRobots { host: host.clone() },
                    detail: format!("Checking robots.txt on {host}..."),
                })
                .await;
            tokio::select! {
                biased;
                _ = wait_for_cancel(&mut cancel_rx) => {
                    let _ = tx
                        .send(CrawlProgressEvent::Completed {
                            pages_crawled: 0,
                            pages_failed: 0,
                            cancelled: true,
                        })
                        .await;
                    return Ok(());
                }
                res = robots_fetcher.fetch(&scope_base_url, &config.user_agent, config.timeout_ms) => res,
            }
        } else {
            RobotsFetchResult::allow_all()
        };

        // Without the rules no page may be read. Report the start URL as failed, so the run does
        // not look like a clean crawl of an empty site.
        if let Some(reason) = robots_unavailable {
            let _ = tx
                .send(CrawlProgressEvent::Warning {
                    message: reason.clone(),
                })
                .await;
            let _ = tx
                .send(CrawlProgressEvent::PageFailed {
                    url: start_norm,
                    depth: 0,
                    error: reason,
                })
                .await;
            let _ = tx
                .send(CrawlProgressEvent::Completed {
                    pages_crawled: 0,
                    pages_failed: 1,
                    cancelled: false,
                })
                .await;
            return Ok(());
        }

        let mut effective_rps = match robots.crawl_delay_secs {
            Some(delay) if delay > 0.0 => config.requests_per_second.min(1.0 / delay),
            _ => config.requests_per_second,
        };
        let crawl_start_detail = match robots.crawl_delay_secs {
            Some(delay) if delay > 0.0 => format!(
                "Robots.txt requests Crawl-delay {delay:.1}s (pacing at {effective_rps:.2} req/s)."
            ),
            _ if robots_found => format!("Robots.txt loaded. Fetching entry URL {start_norm}"),
            _ => format!("Fetching entry URL {start_norm}"),
        };
        let _ = tx
            .send(CrawlProgressEvent::PhaseChanged {
                phase: CrawlPhase::CrawlingPages {
                    queued: 1,
                    in_flight: 0,
                    max_pages: config.max_pages,
                },
                detail: crawl_start_detail,
            })
            .await;
        let mut pacer = Arc::new(HostPacer::new(effective_rps));
        let max_workers = config.concurrency.clamp(1, 32);
        let sem = Arc::new(Semaphore::new(max_workers));

        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        seen.insert(start_norm.clone());
        queue.push_back((start_norm, 0u32));

        // Discover sitemaps lazily only after BFS from D0 drains and budget remains.
        // This guarantees D0 starts immediately (never stalling at 0 pages on large sitemap
        // indexes), preserves real internal-link click depth (D0 -> D1 -> D2 -> D3+), and
        // uses the canonical host if D0 redirected between apex and `www.`.
        let mut sitemaps_discovered = !config.discover_sitemaps;
        let mut deferred_sitemaps = VecDeque::new();
        let mut in_flight = JoinSet::new();

        let mut pages_crawled = 0usize;
        let mut pages_failed = 0usize;
        let mut cancelled = false;

        loop {
            if *cancel_rx.borrow() {
                cancelled = true;
                in_flight.abort_all();
                break;
            }

            if queue.is_empty()
                && in_flight.is_empty()
                && pages_crawled + pages_failed < config.max_pages
            {
                if !sitemaps_discovered {
                    sitemaps_discovered = true;
                    let host = scope_base_url
                        .host_str()
                        .unwrap_or("target host")
                        .to_owned();
                    let _ = tx
                        .send(CrawlProgressEvent::PhaseChanged {
                            phase: CrawlPhase::DiscoveringSitemaps {
                                sitemaps_checked: 0,
                                urls_found: 0,
                            },
                            detail: format!("Scanning sitemaps on {host}..."),
                        })
                        .await;
                    let sitemap_urls = self
                        .discover_sitemap_urls_with_budget(
                            &scope_base_url,
                            &robots,
                            &config,
                            &tx,
                            &mut cancel_rx,
                            sitemap_budget,
                        )
                        .await;
                    if *cancel_rx.borrow() {
                        cancelled = true;
                        break;
                    }
                    let mut added_count = 0usize;
                    for sm_url in sitemap_urls {
                        if !weirs.is_excluded(&sm_url) {
                            deferred_sitemaps.push_back(sm_url);
                            added_count += 1;
                        }
                    }
                    if added_count > 0 {
                        let _ = tx
                            .send(CrawlProgressEvent::PhaseChanged {
                                phase: CrawlPhase::CrawlingPages {
                                    queued: queue.len() + deferred_sitemaps.len(),
                                    in_flight: in_flight.len(),
                                    max_pages: config.max_pages,
                                },
                                detail: format!(
                                    "Queued {added_count} sitemap URLs for discovery."
                                ),
                            })
                            .await;
                    }
                }

                while let Some(sm_url) = deferred_sitemaps.pop_front() {
                    if seen.insert(sm_url.clone()) {
                        queue.push_back((sm_url, 1u32));
                        if queue.len() >= max_workers {
                            break;
                        }
                    }
                }
            }

            while in_flight.len() < max_workers
                && pages_crawled + pages_failed + in_flight.len() < config.max_pages
            {
                let Some((url_str, depth)) = queue.pop_front() else {
                    break;
                };
                let Ok(parsed_url) = Url::parse(&url_str) else {
                    continue;
                };
                if config.respect_robots && !robots.is_allowed(&parsed_url) {
                    continue;
                }
                if depth > 0 && weirs.is_excluded(&url_str) {
                    continue;
                }

                let renderer = Arc::clone(&self.renderer);
                let pacer = Arc::clone(&pacer);
                let sem = Arc::clone(&sem);
                let include_subdomains = config.include_subdomains;
                let capture_raw_html = config.capture_raw_html;
                let mut cancel = cancel_rx.clone();

                in_flight.spawn(async move {
                    let _permit = sem.acquire_owned().await.ok()?;
                    if !pacer.wait_cancellable(&mut cancel).await {
                        return None;
                    }
                    let outcome = tokio::select! {
                        biased;
                        _ = wait_for_cancel(&mut cancel) => return None,
                        res = renderer.fetch(&parsed_url) => res,
                    };
                    Some((url_str, depth, outcome, include_subdomains, capture_raw_html))
                });
            }

            if in_flight.is_empty() {
                if pages_crawled + pages_failed >= config.max_pages {
                    break;
                }
                if queue.is_empty() && deferred_sitemaps.is_empty() && sitemaps_discovered {
                    break;
                }
                continue;
            }

            let joined = tokio::select! {
                biased;
                _ = wait_for_cancel(&mut cancel_rx) => {
                    cancelled = true;
                    in_flight.abort_all();
                    break;
                }
                res = in_flight.join_next() => res,
            };

            let Some(Ok(Some((url_str, depth, outcome, include_subdomains, capture_raw_html)))) =
                joined
            else {
                continue;
            };

            match outcome {
                Ok(fetch) => {
                    // Canonical apex <-> www. host redirect on depth 0 promotes scope_base_url
                    // so internal links and sitemaps on the canonical host stay in scope.
                    let mut canonical_host_note: Option<String> = None;
                    if depth == 0
                        && is_www_equivalent_host(&scope_base_url, &fetch.final_url)
                        && !hosts_equal(&scope_base_url, &fetch.final_url)
                        && let Some(canonical_origin) = canonical_origin_url(&fetch.final_url)
                    {
                        let new_host = canonical_origin
                            .host_str()
                            .unwrap_or("canonical host")
                            .to_owned();
                        scope_base_url = canonical_origin;
                        canonical_host_note =
                            Some(format!("Redirected to canonical host {new_host}."));
                        let already_fetched_canonical_origin = robots_final_url
                            .as_ref()
                            .is_some_and(|u| u.origin() == scope_base_url.origin());
                        if config.respect_robots && !already_fetched_canonical_origin {
                            let canonical = tokio::select! {
                                biased;
                                _ = wait_for_cancel(&mut cancel_rx) => {
                                    cancelled = true;
                                    in_flight.abort_all();
                                    break;
                                }
                                r = robots_fetcher.fetch(&scope_base_url, &config.user_agent, config.timeout_ms) => r,
                            };
                            if let Some(reason) = canonical.unavailable {
                                robots = canonical.policy;
                                robots_final_url = None;
                                sitemaps_discovered = true;
                                let _ = tx
                                    .send(CrawlProgressEvent::Warning { message: reason })
                                    .await;
                            } else if canonical.found {
                                robots = canonical.policy;
                                robots_final_url = canonical.final_url;
                                if let Some(delay) = robots.crawl_delay_secs
                                    && delay > 0.0
                                {
                                    let canonical_rps = config.requests_per_second.min(1.0 / delay);
                                    if canonical_rps < effective_rps {
                                        effective_rps = canonical_rps;
                                        pacer = Arc::new(HostPacer::new(effective_rps));
                                        canonical_host_note = Some(format!(
                                            "Redirected to canonical host {new_host}. Robots.txt requests Crawl-delay {delay:.1}s (pacing at {effective_rps:.2} req/s)."
                                        ));
                                    }
                                }
                            }
                        }
                    }

                    let page = build_crawled_page(
                        url_str,
                        depth,
                        fetch,
                        include_subdomains,
                        capture_raw_html,
                    );

                    if depth < config.max_depth {
                        for link in &page.links {
                            if link.is_internal
                                && let Ok(u) = Url::parse(&link.target_url)
                                && is_in_host_scope(
                                    &scope_base_url,
                                    &u,
                                    config.include_subdomains,
                                )
                                && !weirs.is_excluded(&link.target_url)
                                && !seen.contains(&link.target_url)
                            {
                                seen.insert(link.target_url.clone());
                                queue.push_back((link.target_url.clone(), depth + 1));
                            }
                        }
                    }

                    pages_crawled += 1;
                    let queued_total = queue.len() + deferred_sitemaps.len();
                    let active_workers = in_flight.len();
                    let _ = tx.send(CrawlProgressEvent::PageCrawled(Box::new(page))).await;
                    if canonical_host_note.is_some()
                        || pages_crawled <= 25
                        || pages_crawled.is_multiple_of(5)
                    {
                        let detail = canonical_host_note.unwrap_or_else(|| {
                            format!(
                                "Crawled {pages_crawled} of {} max pages · {queued_total} queued",
                                config.max_pages
                            )
                        });
                        let _ = tx
                            .send(CrawlProgressEvent::PhaseChanged {
                                phase: CrawlPhase::CrawlingPages {
                                    queued: queued_total,
                                    in_flight: active_workers,
                                    max_pages: config.max_pages,
                                },
                                detail,
                            })
                            .await;
                    }
                }
                Err(err) => {
                    pages_failed += 1;
                    let queued_total = queue.len() + deferred_sitemaps.len();
                    let active_workers = in_flight.len();
                    let _ = tx
                        .send(CrawlProgressEvent::PageFailed {
                            url: url_str,
                            depth,
                            error: err.to_string(),
                        })
                        .await;
                    let _ = tx
                        .send(CrawlProgressEvent::PhaseChanged {
                            phase: CrawlPhase::CrawlingPages {
                                queued: queued_total,
                                in_flight: active_workers,
                                max_pages: config.max_pages,
                            },
                            detail: format!(
                                "{pages_crawled} crawled, {pages_failed} failed · {queued_total} queued"
                            ),
                        })
                        .await;
                }
            }
        }

        let _ = tx
            .send(CrawlProgressEvent::Completed {
                pages_crawled,
                pages_failed,
                cancelled,
            })
            .await;

        Ok(())
    }

    /// Crawl an explicit server-assigned list of URLs at depth 0 without discovering new links.
    pub async fn crawl_seed_list(
        &self,
        config: CrawlConfig,
        seed_urls: Vec<String>,
        tx: mpsc::Sender<CrawlProgressEvent>,
        mut cancel_rx: watch::Receiver<bool>,
    ) -> Result<(), CrawlError> {
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        let cap = config.max_pages.max(1);

        for raw in seed_urls {
            if queue.len() >= cap {
                break;
            }
            let Ok(parsed) = Url::parse(raw.trim()) else {
                continue;
            };
            let Some(norm) = normalize_url(&parsed) else {
                continue;
            };
            if seen.insert(norm.clone()) {
                queue.push_back(norm);
            }
        }

        let start_url_label = queue
            .front()
            .cloned()
            .unwrap_or_else(|| config.start_url.clone());
        let _ = tx
            .send(CrawlProgressEvent::Started {
                start_url: start_url_label,
            })
            .await;

        if queue.is_empty() {
            let _ = tx
                .send(CrawlProgressEvent::Completed {
                    pages_crawled: 0,
                    pages_failed: 0,
                    cancelled: false,
                })
                .await;
            return Ok(());
        }

        let mut robots_by_origin: HashMap<String, RobotsFetchResult> = HashMap::new();
        let mut effective_rps = config.requests_per_second;
        let guard = self.guard_for(&config);

        if config.respect_robots {
            for url_str in &queue {
                if *cancel_rx.borrow() {
                    let _ = tx
                        .send(CrawlProgressEvent::Completed {
                            pages_crawled: 0,
                            pages_failed: 0,
                            cancelled: true,
                        })
                        .await;
                    return Ok(());
                }
                if let Ok(u) = Url::parse(url_str) {
                    let origin = u.origin().ascii_serialization();
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        robots_by_origin.entry(origin)
                    {
                        let fetched = tokio::select! {
                            biased;
                            _ = wait_for_cancel(&mut cancel_rx) => {
                                let _ = tx
                                    .send(CrawlProgressEvent::Completed {
                                        pages_crawled: 0,
                                        pages_failed: 0,
                                        cancelled: true,
                                    })
                                    .await;
                                return Ok(());
                            }
                            res = fetch_robots(&u, &config.user_agent, config.timeout_ms, guard.clone()) => res,
                        };
                        if let Some(delay) = fetched.policy.crawl_delay_secs
                            && delay > 0.0
                        {
                            effective_rps = effective_rps.min(1.0 / delay);
                        }
                        if let Some(reason) = &fetched.unavailable {
                            let _ = tx
                                .send(CrawlProgressEvent::Warning {
                                    message: reason.clone(),
                                })
                                .await;
                        }
                        slot.insert(fetched);
                    }
                }
            }
        }

        let pacer = Arc::new(HostPacer::new(effective_rps));
        let max_workers = config.concurrency.clamp(1, 32);
        let sem = Arc::new(Semaphore::new(max_workers));
        let mut in_flight = JoinSet::new();

        let mut pages_crawled = 0usize;
        let mut pages_failed = 0usize;
        let mut cancelled = false;

        loop {
            if *cancel_rx.borrow() {
                cancelled = true;
                in_flight.abort_all();
                break;
            }

            while in_flight.len() < max_workers
                && pages_crawled + pages_failed + in_flight.len() < cap
            {
                let Some(url_str) = queue.pop_front() else {
                    break;
                };
                let Ok(parsed_url) = Url::parse(&url_str) else {
                    continue;
                };
                if config.respect_robots {
                    let origin = parsed_url.origin().ascii_serialization();
                    if let Some(robots) = robots_by_origin.get(&origin)
                        && !robots.policy.is_allowed(&parsed_url)
                    {
                        if let Some(reason) = &robots.unavailable {
                            pages_failed += 1;
                            let _ = tx
                                .send(CrawlProgressEvent::PageFailed {
                                    url: url_str,
                                    depth: 0,
                                    error: reason.clone(),
                                })
                                .await;
                        }
                        continue;
                    }
                }

                let renderer = Arc::clone(&self.renderer);
                let pacer = Arc::clone(&pacer);
                let sem = Arc::clone(&sem);
                let include_subdomains = config.include_subdomains;
                let capture_raw_html = config.capture_raw_html;
                let mut cancel = cancel_rx.clone();

                in_flight.spawn(async move {
                    let _permit = sem.acquire_owned().await.ok()?;
                    if !pacer.wait_cancellable(&mut cancel).await {
                        return None;
                    }
                    let outcome = tokio::select! {
                        biased;
                        _ = wait_for_cancel(&mut cancel) => return None,
                        res = renderer.fetch(&parsed_url) => res,
                    };
                    Some((url_str, outcome, include_subdomains, capture_raw_html))
                });
            }

            if in_flight.is_empty() {
                break;
            }

            let joined = tokio::select! {
                biased;
                _ = wait_for_cancel(&mut cancel_rx) => {
                    cancelled = true;
                    in_flight.abort_all();
                    break;
                }
                res = in_flight.join_next() => res,
            };

            let Some(Ok(Some((url_str, outcome, include_subdomains, capture_raw_html)))) = joined
            else {
                continue;
            };

            match outcome {
                Ok(fetch) => {
                    let page = build_crawled_page(
                        url_str,
                        0,
                        fetch,
                        include_subdomains,
                        capture_raw_html,
                    );
                    pages_crawled += 1;
                    let _ = tx.send(CrawlProgressEvent::PageCrawled(Box::new(page))).await;
                }
                Err(err) => {
                    pages_failed += 1;
                    let _ = tx
                        .send(CrawlProgressEvent::PageFailed {
                            url: url_str,
                            depth: 0,
                            error: err.to_string(),
                        })
                        .await;
                }
            }
        }

        let _ = tx
            .send(CrawlProgressEvent::Completed {
                pages_crawled,
                pages_failed,
                cancelled,
            })
            .await;

        Ok(())
    }

    async fn discover_sitemap_urls_with_budget(
        &self,
        base_url: &Url,
        robots: &RobotsPolicy,
        config: &CrawlConfig,
        tx: &mpsc::Sender<CrawlProgressEvent>,
        cancel_rx: &mut watch::Receiver<bool>,
        budget: Duration,
    ) -> Vec<String> {
        let mut candidates = Vec::new();
        if !robots.sitemaps.is_empty() {
            for raw in &robots.sitemaps {
                if let Ok(u) = Url::parse(raw.trim()).or_else(|_| base_url.join(raw.trim())) {
                    candidates.push(u);
                }
            }
        } else if let Ok(fallback) = base_url.join("/sitemap.xml") {
            candidates.push(fallback);
        }

        let deadline = Instant::now() + budget;
        let mut visited_sitemaps = HashSet::new();
        let mut discovered = Vec::new();
        let mut discovered_set = HashSet::new();
        let mut sitemaps_checked = 0usize;

        for sm_url in candidates {
            if *cancel_rx.borrow() || discovered.len() >= config.max_pages {
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Some(sm_norm) = normalize_url(&sm_url) else {
                continue;
            };
            if !visited_sitemaps.insert(sm_norm) {
                continue;
            }

            let fetched = tokio::select! {
                biased;
                _ = wait_for_cancel(cancel_rx) => break,
                res = tokio::time::timeout(remaining, fetch_and_parse_sitemap(self.renderer.as_ref(), &sm_url)) => res,
            };
            sitemaps_checked += 1;
            let Ok(Some(parsed)) = fetched else {
                continue;
            };

            match parsed {
                ParsedSitemap::UrlSet(locs) => {
                    collect_in_scope_urls(
                        locs,
                        base_url,
                        config.include_subdomains,
                        config.max_pages,
                        &mut discovered_set,
                        &mut discovered,
                    );
                    let _ = tx
                        .send(CrawlProgressEvent::PhaseChanged {
                            phase: CrawlPhase::DiscoveringSitemaps {
                                sitemaps_checked,
                                urls_found: discovered.len(),
                            },
                            detail: format!(
                                "Parsed {} ({} in-scope URLs found)",
                                sm_url.path(),
                                discovered.len()
                            ),
                        })
                        .await;
                }
                ParsedSitemap::Index(child_locs) => {
                    let mut child_urls = Vec::new();
                    for raw_child in child_locs.into_iter().take(MAX_CHILD_SITEMAPS) {
                        let Ok(child_url) = Url::parse(raw_child.trim())
                            .or_else(|_| sm_url.join(raw_child.trim()))
                        else {
                            continue;
                        };
                        let Some(child_norm) = normalize_url(&child_url) else {
                            continue;
                        };
                        if visited_sitemaps.insert(child_norm) {
                            child_urls.push(child_url);
                        }
                    }

                    let child_sem = Arc::new(Semaphore::new(SITEMAP_CONCURRENCY));
                    let mut child_tasks = JoinSet::new();
                    for child_url in child_urls {
                        let renderer = Arc::clone(&self.renderer);
                        let sem = Arc::clone(&child_sem);
                        child_tasks.spawn(async move {
                            let _permit = sem.acquire_owned().await.ok()?;
                            fetch_and_parse_sitemap(renderer.as_ref(), &child_url).await
                        });
                    }

                    loop {
                        if *cancel_rx.borrow() || discovered.len() >= config.max_pages {
                            child_tasks.abort_all();
                            break;
                        }
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            child_tasks.abort_all();
                            break;
                        }
                        let next = tokio::select! {
                            biased;
                            _ = wait_for_cancel(cancel_rx) => {
                                child_tasks.abort_all();
                                break;
                            }
                            res = tokio::time::timeout(remaining, child_tasks.join_next()) => res,
                        };
                        match next {
                            Ok(Some(Ok(Some(ParsedSitemap::UrlSet(locs))))) => {
                                sitemaps_checked += 1;
                                collect_in_scope_urls(
                                    locs,
                                    base_url,
                                    config.include_subdomains,
                                    config.max_pages,
                                    &mut discovered_set,
                                    &mut discovered,
                                );
                                let _ = tx
                                    .send(CrawlProgressEvent::PhaseChanged {
                                        phase: CrawlPhase::DiscoveringSitemaps {
                                            sitemaps_checked,
                                            urls_found: discovered.len(),
                                        },
                                        detail: format!(
                                            "Scanned {sitemaps_checked} sitemap(s) · {} URLs found",
                                            discovered.len()
                                        ),
                                    })
                                    .await;
                                if discovered.len() >= config.max_pages {
                                    child_tasks.abort_all();
                                    break;
                                }
                            }
                            Ok(Some(_)) => {
                                sitemaps_checked += 1;
                            }
                            Ok(None) => break,
                            Err(_) => {
                                child_tasks.abort_all();
                                break;
                            }
                        }
                    }
                }
            }
        }

        discovered
    }
}

async fn fetch_and_parse_sitemap(renderer: &dyn PageRenderer, url: &Url) -> Option<ParsedSitemap> {
    let outcome = renderer.fetch(url).await.ok()?;
    if !(200..300).contains(&outcome.status_code) || outcome.body.is_empty() {
        return None;
    }
    // A sitemap can hold 50 MiB of XML. Parse it off the async worker, so timeout and cancel keep
    // working.
    tokio::task::spawn_blocking(move || parse_sitemap_xml(&decode_sitemap_bytes(&outcome.body)))
        .await
        .ok()
}

fn collect_in_scope_urls(
    locs: Vec<String>,
    base_url: &Url,
    include_subdomains: bool,
    max_pages: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    for raw in locs {
        if out.len() >= max_pages {
            break;
        }
        let Ok(parsed) = Url::parse(raw.trim()).or_else(|_| base_url.join(raw.trim())) else {
            continue;
        };
        if !is_in_host_scope(base_url, &parsed, include_subdomains) {
            continue;
        }
        if let Some(norm) = normalize_url(&parsed)
            && seen.insert(norm.clone())
        {
            out.push(norm);
        }
    }
}

fn build_crawled_page(
    url_str: String,
    depth: u32,
    fetch: FetchOutcome,
    include_subdomains: bool,
    capture_raw_html: bool,
) -> CrawledPage {
    let is_html = fetch
        .content_type
        .as_deref()
        .map(|ct| ct.to_ascii_lowercase().contains("text/html"))
        .unwrap_or(true);

    let parsed = if is_html && !fetch.body.is_empty() {
        let html = decode_html_body(&fetch.body, fetch.content_type.as_deref());
        Some(parse_html(&html, &fetch.final_url, include_subdomains))
    } else {
        None
    };

    let final_url_str =
        normalize_url(&fetch.final_url).unwrap_or_else(|| fetch.final_url.to_string());
    let issues = detect_issues(
        fetch.status_code,
        &final_url_str,
        &fetch.redirect_chain,
        parsed.as_ref(),
    );

    let (raw_html_gzip, raw_html_sha256) = if capture_raw_html && is_html && !fetch.body.is_empty()
    {
        let (gz, sha) = compress_snapshot(&fetch.body);
        (Some(gz), Some(sha))
    } else {
        (None, None)
    };

    let (
        title,
        meta_description,
        canonical_url,
        robots_meta,
        h1,
        heading_count,
        word_count,
        images_count,
        images_missing_alt,
        json_ld_types,
        links,
    ) = match parsed {
        Some(p) => (
            p.title,
            p.meta_description,
            p.canonical_url,
            p.robots_meta,
            p.h1,
            p.heading_count,
            p.word_count,
            p.images_count,
            p.images_missing_alt,
            p.json_ld_types,
            p.links,
        ),
        None => (
            None,
            None,
            None,
            None,
            None,
            0,
            0,
            0,
            0,
            Vec::new(),
            Vec::new(),
        ),
    };

    let internal_links_count = links.iter().filter(|l| l.is_internal).count() as u32;
    let external_links_count = links.iter().filter(|l| !l.is_internal).count() as u32;

    CrawledPage {
        url: url_str,
        final_url: final_url_str,
        status_code: fetch.status_code,
        content_type: fetch.content_type,
        redirect_chain: fetch.redirect_chain,
        depth,
        title,
        meta_description,
        canonical_url,
        robots_meta,
        h1,
        heading_count,
        word_count,
        internal_links_count,
        external_links_count,
        images_count,
        images_missing_alt,
        json_ld_types,
        links,
        issues,
        response_time_ms: fetch.response_time_ms,
        raw_html_gzip,
        raw_html_sha256,
        fetched_at_unix_ms: now_unix_ms(),
    }
}

struct RobotsFetchResult {
    policy: RobotsPolicy,
    found: bool,
    final_url: Option<Url>,
    /// Why the rules are unknown. When set, `policy` forbids every page.
    unavailable: Option<String>,
}

impl RobotsFetchResult {
    /// The host has no robots.txt, so there are no limits.
    fn allow_all() -> Self {
        Self {
            policy: RobotsPolicy::default(),
            found: false,
            final_url: None,
            unavailable: None,
        }
    }

    /// The host may have rules, but they cannot be read now (RFC 9309, 2.3.1.4).
    fn unavailable(robots_url: &Url, problem: &str) -> Self {
        let host = robots_url.host_str().unwrap_or("this host");
        let message = format!(
            "The robots.txt file on {host} {problem}. The crawl rules are unknown, so no page on \
             this host is read. Try again later. For your own site you can turn off robots.txt."
        );
        tracing::warn!(url = %robots_url, "{message}");
        Self {
            policy: RobotsPolicy::disallow_all(),
            found: false,
            final_url: None,
            unavailable: Some(message),
        }
    }
}

#[async_trait]
trait RobotsFetcher: Send + Sync {
    async fn fetch(&self, base_url: &Url, user_agent: &str, timeout_ms: u64) -> RobotsFetchResult;
}

struct HttpRobotsFetcher {
    guard: NetworkGuard,
}

#[async_trait]
impl RobotsFetcher for HttpRobotsFetcher {
    async fn fetch(&self, base_url: &Url, user_agent: &str, timeout_ms: u64) -> RobotsFetchResult {
        fetch_robots(base_url, user_agent, timeout_ms, self.guard.clone()).await
    }
}

async fn fetch_robots(
    base_url: &Url,
    user_agent: &str,
    timeout_ms: u64,
    guard: NetworkGuard,
) -> RobotsFetchResult {
    let Ok(robots_url) = base_url.join("/robots.txt") else {
        return RobotsFetchResult::allow_all();
    };
    let fetched = match HttpRenderer::new(user_agent, timeout_ms, guard) {
        Ok(http) => http.fetch_text_outcome(&robots_url).await,
        Err(err) => Err(err),
    };
    match fetched {
        Ok(TextFetchOutcome {
            body: Some(text),
            final_url,
            ..
        }) => RobotsFetchResult {
            policy: RobotsPolicy::parse(&text, user_agent),
            found: true,
            final_url: Some(final_url),
            unavailable: None,
        },
        Ok(outcome) if outcome.status_code == 429 || outcome.status_code >= 500 => {
            let problem = format!("answered with HTTP {}", outcome.status_code);
            RobotsFetchResult::unavailable(&robots_url, &problem)
        }
        // Other 4xx codes and redirect loops mean that no usable file exists.
        Ok(_) | Err(RenderError::TooManyRedirects(_)) => RobotsFetchResult::allow_all(),
        Err(err) => {
            RobotsFetchResult::unavailable(&robots_url, &format!("could not be read ({err})"))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::types::RedirectHop;

    struct ApexToWwwMockRenderer;

    #[async_trait]
    impl PageRenderer for ApexToWwwMockRenderer {
        async fn fetch(&self, url: &Url) -> Result<FetchOutcome, RenderError> {
            let raw = url.as_str();
            match raw {
                "https://apex-media.test/" => Ok(FetchOutcome {
                    requested_url: raw.to_owned(),
                    final_url: Url::parse("https://www.apex-media.test/en").expect("url"),
                    status_code: 200,
                    content_type: Some("text/html; charset=utf-8".into()),
                    redirect_chain: vec![
                        RedirectHop {
                            url: "https://apex-media.test/".into(),
                            status_code: 307,
                        },
                        RedirectHop {
                            url: "https://www.apex-media.test/".into(),
                            status_code: 301,
                        },
                    ],
                    body: b"<html><head><title>Home</title></head><body><h1>Home</h1>\
                            <a href=\"/en/pricing\">Pricing</a>\
                            <a href=\"https://external.test/out\">External</a></body></html>"
                        .to_vec(),
                    response_time_ms: 10,
                }),
                "https://www.apex-media.test/en/pricing" => Ok(FetchOutcome {
                    requested_url: raw.to_owned(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("text/html; charset=utf-8".into()),
                    redirect_chain: Vec::new(),
                    body: b"<html><head><title>Pricing</title></head><body><h1>Pricing</h1></body></html>"
                        .to_vec(),
                    response_time_ms: 10,
                }),
                "https://www.apex-media.test/sitemap.xml" => Ok(FetchOutcome {
                    requested_url: raw.to_owned(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("application/xml".into()),
                    redirect_chain: Vec::new(),
                    body: b"<urlset><url><loc>https://www.apex-media.test/en/orphan</loc></url></urlset>"
                        .to_vec(),
                    response_time_ms: 10,
                }),
                "https://www.apex-media.test/en/orphan" => Ok(FetchOutcome {
                    requested_url: raw.to_owned(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("text/html; charset=utf-8".into()),
                    redirect_chain: Vec::new(),
                    body: b"<html><head><title>Orphan</title></head><body><h1>Orphan</h1></body></html>"
                        .to_vec(),
                    response_time_ms: 10,
                }),
                _ => Ok(FetchOutcome {
                    requested_url: raw.to_owned(),
                    final_url: url.clone(),
                    status_code: 404,
                    content_type: Some("text/html".into()),
                    redirect_chain: Vec::new(),
                    body: Vec::new(),
                    response_time_ms: 5,
                }),
            }
        }
    }

    struct StalledMockRenderer;

    #[async_trait]
    impl PageRenderer for StalledMockRenderer {
        async fn fetch(&self, url: &Url) -> Result<FetchOutcome, RenderError> {
            if url.path() == "/" {
                return Ok(FetchOutcome {
                    requested_url: url.to_string(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("text/html".into()),
                    redirect_chain: Vec::new(),
                    body: b"<html><head><title>Root</title></head><body><a href=\"/slow\">Slow</a></body></html>"
                        .to_vec(),
                    response_time_ms: 5,
                });
            }
            sleep(Duration::from_secs(30)).await;
            Err(RenderError::Http("timed out".into()))
        }
    }

    struct SlowSitemapMockRenderer;

    #[async_trait]
    impl PageRenderer for SlowSitemapMockRenderer {
        async fn fetch(&self, url: &Url) -> Result<FetchOutcome, RenderError> {
            match url.path() {
                "/" => Ok(FetchOutcome {
                    requested_url: url.to_string(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("text/html".into()),
                    redirect_chain: Vec::new(),
                    body: b"<html><head><title>Root</title></head><body><h1>Root</h1></body></html>"
                        .to_vec(),
                    response_time_ms: 5,
                }),
                "/sitemap.xml" => Ok(FetchOutcome {
                    requested_url: url.to_string(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("application/xml".into()),
                    redirect_chain: Vec::new(),
                    body: b"<sitemapindex>\
                            <sitemap><loc>https://slow-sm.test/sm-fast.xml</loc></sitemap>\
                            <sitemap><loc>https://slow-sm.test/sm-tarpit.xml</loc></sitemap>\
                            </sitemapindex>"
                        .to_vec(),
                    response_time_ms: 5,
                }),
                "/sm-fast.xml" => Ok(FetchOutcome {
                    requested_url: url.to_string(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("application/xml".into()),
                    redirect_chain: Vec::new(),
                    body: b"<urlset><url><loc>https://slow-sm.test/fast-orphan</loc></url></urlset>"
                        .to_vec(),
                    response_time_ms: 5,
                }),
                "/sm-tarpit.xml" => {
                    sleep(Duration::from_secs(30)).await;
                    Err(RenderError::Http("timed out".into()))
                }
                "/fast-orphan" => Ok(FetchOutcome {
                    requested_url: url.to_string(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("text/html".into()),
                    redirect_chain: Vec::new(),
                    body: b"<html><head><title>Fast Orphan</title></head><body><h1>Fast</h1></body></html>"
                        .to_vec(),
                    response_time_ms: 5,
                }),
                _ => Ok(FetchOutcome {
                    requested_url: url.to_string(),
                    final_url: url.clone(),
                    status_code: 404,
                    content_type: Some("text/html".into()),
                    redirect_chain: Vec::new(),
                    body: Vec::new(),
                    response_time_ms: 5,
                }),
            }
        }
    }

    #[test]
    fn for_config_returns_renderer_error_when_render_js_enabled_without_browser() {
        let mut cfg = CrawlConfig::new("https://example.test/");
        cfg.render_js = true;
        let err = match CrawlEngine::for_config_with_chrome(&cfg, None, NetworkGuard::public_only()) {
            Ok(_) => panic!("expected error when browser binary is missing"),
            Err(err) => err,
        };
        assert!(matches!(
            err,
            CrawlError::Renderer(RenderError::BrowserUnavailable(_))
        ));
    }

    #[tokio::test]
    async fn apex_to_www_redirect_promotes_scope_for_links_and_sitemaps() {
        let engine = CrawlEngine::with_renderer(Arc::new(ApexToWwwMockRenderer));
        let mut cfg = CrawlConfig::new("https://apex-media.test/");
        cfg.respect_robots = false;
        cfg.include_subdomains = false;
        cfg.discover_sitemaps = true;
        cfg.requests_per_second = 100.0;
        cfg.max_pages = 10;

        let (tx, mut rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        engine.run(cfg, tx, cancel_rx).await.expect("run");

        let mut urls = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                urls.push(p.url);
            }
        }

        assert!(
            urls.iter().any(|u| u == "https://apex-media.test/"),
            "root URL crawled: {urls:?}"
        );
        assert!(
            urls.iter().any(|u| u == "https://www.apex-media.test/en/pricing"),
            "internal links on canonical www host must be crawled: {urls:?}"
        );
        assert!(
            urls.iter().any(|u| u == "https://www.apex-media.test/en/orphan"),
            "sitemap URLs on canonical www host must be discovered: {urls:?}"
        );
        assert!(
            urls.iter().all(|u| !u.contains("external.test")),
            "external hosts must remain excluded: {urls:?}"
        );
    }

    #[tokio::test]
    async fn cancellation_immediately_aborts_in_flight_stalled_workers() {
        let engine = CrawlEngine::with_renderer(Arc::new(StalledMockRenderer));
        let mut cfg = CrawlConfig::new("https://stalled.test/");
        cfg.respect_robots = false;
        cfg.discover_sitemaps = false;
        cfg.requests_per_second = 100.0;
        cfg.max_pages = 10;

        let (tx, mut rx) = mpsc::channel(32);
        let (cancel_tx, cancel_rx) = watch::channel(false);

        let started = Instant::now();
        let crawl = tokio::spawn(async move { engine.run(cfg, tx, cancel_rx).await });

        // Wait for depth 0 page, then cancel while `/slow` is stuck in flight.
        let mut saw_root = false;
        let mut saw_cancelled = false;
        while let Some(ev) = rx.recv().await {
            match ev {
                CrawlProgressEvent::PageCrawled(p) if p.url == "https://stalled.test/" => {
                    saw_root = true;
                    sleep(Duration::from_millis(20)).await;
                    let _ = cancel_tx.send(true);
                }
                CrawlProgressEvent::Completed { cancelled, .. } => {
                    saw_cancelled = cancelled;
                }
                _ => {}
            }
        }
        crawl.await.expect("join").expect("crawl ok");

        assert!(saw_root);
        assert!(saw_cancelled, "expected Completed {{ cancelled: true }}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancellation must abort stalled fetch immediately, elapsed {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn slow_child_sitemap_is_bounded_by_discovery_budget_after_d0() {
        let engine = CrawlEngine::with_renderer(Arc::new(SlowSitemapMockRenderer));
        let mut cfg = CrawlConfig::new("https://slow-sm.test/");
        cfg.respect_robots = false;
        cfg.discover_sitemaps = true;
        cfg.requests_per_second = 100.0;
        cfg.max_pages = 10;

        let (tx, mut rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let weirs = LiveWeirs::default();

        let started = Instant::now();
        engine
            .run_with_weirs_and_sitemap_budget(
                cfg,
                weirs,
                tx,
                cancel_rx,
                Duration::from_millis(200),
            )
            .await
            .expect("run");

        let mut urls = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                urls.push(p.url);
            }
        }

        assert!(
            started.elapsed() < Duration::from_secs(2),
            "slow child sitemap must not block beyond discovery budget, elapsed {:?}",
            started.elapsed()
        );
        assert!(urls.iter().any(|u| u == "https://slow-sm.test/"));
        assert!(
            urls.iter().any(|u| u == "https://slow-sm.test/fast-orphan"),
            "fast child sitemap URLs must still be crawled even when sibling tarpits: {urls:?}"
        );
    }

    struct CanonicalRobotsMockRenderer;

    #[async_trait]
    impl PageRenderer for CanonicalRobotsMockRenderer {
        async fn fetch(&self, url: &Url) -> Result<FetchOutcome, RenderError> {
            let raw = url.as_str();
            match raw {
                "https://canon.test/" => Ok(FetchOutcome {
                    requested_url: raw.to_owned(),
                    final_url: Url::parse("https://www.canon.test/").expect("url"),
                    status_code: 200,
                    content_type: Some("text/html; charset=utf-8".into()),
                    redirect_chain: vec![RedirectHop {
                        url: raw.to_owned(),
                        status_code: 301,
                    }],
                    body: b"<html><head><title>Home</title></head><body>\
                            <a href=\"/public-1\">P1</a>\
                            <a href=\"/public-2\">P2</a>\
                            <a href=\"/public-3\">P3</a>\
                            <a href=\"/secret/private\">Secret</a>\
                            </body></html>"
                        .to_vec(),
                    response_time_ms: 5,
                }),
                "https://www.canon.test/public-1"
                | "https://www.canon.test/public-2"
                | "https://www.canon.test/public-3"
                | "https://www.canon.test/secret/private" => Ok(FetchOutcome {
                    requested_url: raw.to_owned(),
                    final_url: url.clone(),
                    status_code: 200,
                    content_type: Some("text/html; charset=utf-8".into()),
                    redirect_chain: Vec::new(),
                    body: b"<html><head><title>Page</title></head><body>OK</body></html>".to_vec(),
                    response_time_ms: 5,
                }),
                _ => Ok(FetchOutcome {
                    requested_url: raw.to_owned(),
                    final_url: url.clone(),
                    status_code: 404,
                    content_type: Some("text/html".into()),
                    redirect_chain: Vec::new(),
                    body: Vec::new(),
                    response_time_ms: 5,
                }),
            }
        }
    }

    /// The start host answers, but the `www.` host it redirects to has no readable robots.txt.
    struct WwwRobotsDownFetcher;

    #[async_trait]
    impl RobotsFetcher for WwwRobotsDownFetcher {
        async fn fetch(&self, base_url: &Url, _: &str, _: u64) -> RobotsFetchResult {
            if base_url.host_str() == Some("canon.test") {
                return RobotsFetchResult::allow_all();
            }
            RobotsFetchResult::unavailable(base_url, "answered with HTTP 503")
        }
    }

    #[tokio::test]
    async fn unavailable_robots_on_the_www_host_stops_before_the_linked_pages() {
        let engine = CrawlEngine::with_renderer(Arc::new(CanonicalRobotsMockRenderer));
        let mut cfg = CrawlConfig::new("https://canon.test/");
        cfg.requests_per_second = 100.0;
        let (tx, rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let run = engine.run_with_weirs_budget_and_robots(
            cfg,
            LiveWeirs::default(),
            tx,
            cancel_rx,
            SITEMAP_DISCOVERY_BUDGET,
            &WwwRobotsDownFetcher,
        );
        let (result, seen) = tokio::join!(run, collect_events(rx));
        result.expect("run");
        assert_eq!(seen.warnings.len(), 1);
        assert!(seen.warnings[0].contains("www.canon.test"));
        let urls: Vec<&str> = seen.pages.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, ["https://canon.test/"], "only the page read before the redirect");
    }

    struct MockRobotsFetcher {
        apex_redirects_to_www: bool,
        fetch_count: AtomicUsize,
    }

    #[async_trait]
    impl RobotsFetcher for MockRobotsFetcher {
        async fn fetch(&self, base_url: &Url, user_agent: &str, _timeout_ms: u64) -> RobotsFetchResult {
            self.fetch_count.fetch_add(1, Ordering::Relaxed);
            match base_url.host_str() {
                Some("canon.test") if self.apex_redirects_to_www => {
                    let body = "User-agent: *\nDisallow: /secret\n";
                    RobotsFetchResult {
                        policy: RobotsPolicy::parse(body, user_agent),
                        found: true,
                        final_url: Some(
                            Url::parse("https://www.canon.test/robots.txt").expect("url"),
                        ),
                        unavailable: None,
                    }
                }
                Some("canon.test") => {
                    let body = "User-agent: *\nAllow: /\n";
                    RobotsFetchResult {
                        policy: RobotsPolicy::parse(body, user_agent),
                        found: true,
                        final_url: Some(
                            Url::parse("https://canon.test/robots.txt").expect("url"),
                        ),
                        unavailable: None,
                    }
                }
                Some("www.canon.test") => {
                    let body = "User-agent: *\nDisallow: /secret\nCrawl-delay: 0.2\n";
                    RobotsFetchResult {
                        policy: RobotsPolicy::parse(body, user_agent),
                        found: true,
                        final_url: Some(
                            Url::parse("https://www.canon.test/robots.txt").expect("url"),
                        ),
                        unavailable: None,
                    }
                }
                _ => RobotsFetchResult::allow_all(),
            }
        }
    }

    #[tokio::test]
    async fn apex_200_robots_refetches_canonical_www_robots_for_disallow_and_crawl_delay() {
        let engine = CrawlEngine::with_renderer(Arc::new(CanonicalRobotsMockRenderer));
        let robots_fetcher = MockRobotsFetcher {
            apex_redirects_to_www: false,
            fetch_count: AtomicUsize::new(0),
        };
        let mut cfg = CrawlConfig::new("https://canon.test/");
        cfg.respect_robots = true;
        cfg.discover_sitemaps = false;
        cfg.requests_per_second = 100.0;
        cfg.concurrency = 4;
        cfg.max_pages = 10;

        let (tx, mut rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let started = Instant::now();
        engine
            .run_with_weirs_budget_and_robots(
                cfg,
                LiveWeirs::default(),
                tx,
                cancel_rx,
                SITEMAP_DISCOVERY_BUDGET,
                &robots_fetcher,
            )
            .await
            .expect("run");
        let elapsed = started.elapsed();

        let mut urls = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                urls.push(p.url);
            }
        }

        assert_eq!(
            robots_fetcher.fetch_count.load(Ordering::Relaxed),
            2,
            "canonical www robots.txt must be fetched even when apex returned 200"
        );
        assert!(
            urls.iter().all(|u| !u.contains("/secret")),
            "canonical www Disallow must block /secret: {urls:?}"
        );
        assert!(urls.iter().any(|u| u == "https://www.canon.test/public-1"));
        assert!(urls.iter().any(|u| u == "https://www.canon.test/public-2"));
        assert!(urls.iter().any(|u| u == "https://www.canon.test/public-3"));
        assert!(
            elapsed >= Duration::from_millis(350),
            "canonical www Crawl-delay 0.2s across 3 D1 fetches must pace requests (elapsed={elapsed:?})"
        );
    }

    #[tokio::test]
    async fn apex_robots_redirecting_to_canonical_www_is_not_refetched() {
        let engine = CrawlEngine::with_renderer(Arc::new(CanonicalRobotsMockRenderer));
        let robots_fetcher = MockRobotsFetcher {
            apex_redirects_to_www: true,
            fetch_count: AtomicUsize::new(0),
        };
        let mut cfg = CrawlConfig::new("https://canon.test/");
        cfg.respect_robots = true;
        cfg.discover_sitemaps = false;
        cfg.requests_per_second = 100.0;
        cfg.concurrency = 4;
        cfg.max_pages = 10;

        let (tx, mut rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        engine
            .run_with_weirs_budget_and_robots(
                cfg,
                LiveWeirs::default(),
                tx,
                cancel_rx,
                SITEMAP_DISCOVERY_BUDGET,
                &robots_fetcher,
            )
            .await
            .expect("run");

        let mut urls = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                urls.push(p.url);
            }
        }

        assert_eq!(
            robots_fetcher.fetch_count.load(Ordering::Relaxed),
            1,
            "robots.txt already redirected to canonical www origin must not be fetched twice"
        );
        assert!(urls.iter().all(|u| !u.contains("/secret")));
        assert!(urls.iter().any(|u| u == "https://www.canon.test/public-1"));
    }

    /// Local site with a chosen `/robots.txt` answer. Every other path is a small page.
    async fn spawn_site_with_robots(robots: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let answer: &[u8] = if request.starts_with("GET /robots.txt ") {
                        robots.as_bytes()
                    } else {
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=iso-8859-1\r\n\
                          Connection: close\r\n\r\n<title>Ger\xe4te</title><h1>Gr\xf6\xdfe</h1>"
                    };
                    let _ = sock.write_all(answer).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        format!("http://{addr}/")
    }

    #[derive(Default)]
    struct Seen {
        warnings: Vec<String>,
        pages: Vec<CrawledPage>,
        failed: Vec<(String, String)>,
        completed: Option<(usize, usize)>,
    }

    async fn collect_events(mut rx: mpsc::Receiver<CrawlProgressEvent>) -> Seen {
        let mut seen = Seen::default();
        while let Some(event) = rx.recv().await {
            match event {
                CrawlProgressEvent::Warning { message } => seen.warnings.push(message),
                CrawlProgressEvent::PageCrawled(page) => seen.pages.push(*page),
                CrawlProgressEvent::PageFailed { url, error, .. } => seen.failed.push((url, error)),
                CrawlProgressEvent::Completed {
                    pages_crawled,
                    pages_failed,
                    ..
                } => seen.completed = Some((pages_crawled, pages_failed)),
                _ => {}
            }
        }
        seen
    }

    fn robots_test_config(start: &str) -> CrawlConfig {
        let mut cfg = CrawlConfig::new(start);
        cfg.discover_sitemaps = false;
        cfg.requests_per_second = 100.0;
        cfg.timeout_ms = 2_000;
        cfg
    }

    async fn crawl(start: &str) -> Seen {
        let cfg = robots_test_config(start);
        let engine = CrawlEngine::for_config(&cfg).expect("engine");
        let (tx, rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let (result, seen) = tokio::join!(engine.run(cfg, tx, cancel_rx), collect_events(rx));
        result.expect("crawl");
        seen
    }

    #[tokio::test]
    async fn robots_server_error_stops_the_crawl_with_a_warning() {
        for (answer, code) in [
            (
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
                "HTTP 503",
            ),
            (
                "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n",
                "HTTP 429",
            ),
        ] {
            let seen = crawl(&spawn_site_with_robots(answer).await).await;
            assert!(seen.pages.is_empty(), "{code}: no page may be read");
            assert_eq!(seen.warnings.len(), 1, "{code}");
            assert!(seen.warnings[0].contains(code), "{}", seen.warnings[0]);
            assert_eq!(seen.failed.len(), 1, "{code}");
            assert_eq!(seen.failed[0].1, seen.warnings[0]);
            assert_eq!(seen.completed, Some((0, 1)), "{code}");
        }
    }

    #[tokio::test]
    async fn robots_connection_error_stops_the_crawl_with_a_warning() {
        // The server closes the connection without an answer.
        let seen = crawl(&spawn_site_with_robots("").await).await;
        assert!(seen.pages.is_empty());
        assert_eq!(seen.warnings.len(), 1);
        assert!(
            seen.warnings[0].contains("could not be read"),
            "{}",
            seen.warnings[0]
        );
        assert_eq!(seen.completed, Some((0, 1)));
    }

    #[tokio::test]
    async fn missing_robots_file_allows_the_crawl_without_a_warning() {
        for answer in [
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 410 Gone\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 302 Found\r\nLocation: /robots.txt\r\nContent-Length: 0\r\n\r\n",
        ] {
            let seen = crawl(&spawn_site_with_robots(answer).await).await;
            assert!(seen.warnings.is_empty(), "{answer}: {:?}", seen.warnings);
            assert_eq!(seen.completed, Some((1, 0)), "{answer}");
        }
    }

    #[tokio::test]
    async fn seed_list_reports_each_url_when_robots_is_unavailable() {
        let start =
            spawn_site_with_robots("HTTP/1.1 500 Error\r\nContent-Length: 0\r\n\r\n").await;
        let cfg = robots_test_config(&start);
        let engine = CrawlEngine::for_config(&cfg).expect("engine");
        let (tx, rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let seeds = vec![format!("{start}a"), format!("{start}b")];
        let (result, seen) = tokio::join!(
            engine.crawl_seed_list(cfg, seeds.clone(), tx, cancel_rx),
            collect_events(rx)
        );
        result.expect("crawl");
        assert_eq!(seen.warnings.len(), 1, "one warning per host");
        let failed: Vec<String> = seen.failed.into_iter().map(|(url, _)| url).collect();
        assert_eq!(failed, seeds);
        assert_eq!(seen.completed, Some((0, 2)));
    }

    #[tokio::test]
    async fn page_text_uses_the_declared_charset() {
        let start =
            spawn_site_with_robots("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await;
        let seen = crawl(&start).await;
        assert_eq!(seen.pages.len(), 1);
        assert_eq!(seen.pages[0].title.as_deref(), Some("Geräte"));
        assert_eq!(seen.pages[0].h1.as_deref(), Some("Größe"));
    }

    struct HugeSitemapRenderer;

    #[async_trait]
    impl PageRenderer for HugeSitemapRenderer {
        async fn fetch(&self, url: &Url) -> Result<FetchOutcome, RenderError> {
            let is_sitemap = url.path().ends_with(".xml");
            Ok(FetchOutcome {
                requested_url: url.to_string(),
                final_url: url.clone(),
                status_code: 200,
                content_type: Some(if is_sitemap { "application/xml" } else { "text/html" }.into()),
                redirect_chain: Vec::new(),
                body: if is_sitemap {
                    "<loc>https://loc.test/a\n".repeat(200_000).into_bytes()
                } else {
                    b"<title>Home</title>".to_vec()
                },
                response_time_ms: 1,
            })
        }
    }

    #[tokio::test]
    async fn broken_sitemap_does_not_hold_up_the_crawl() {
        let engine = CrawlEngine::with_renderer(Arc::new(HugeSitemapRenderer));
        let mut cfg = CrawlConfig::new("https://loc.test/");
        cfg.respect_robots = false;
        let (tx, rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        let run = async { tokio::join!(engine.run(cfg, tx, cancel_rx), collect_events(rx)) };
        let (result, seen) = tokio::time::timeout(Duration::from_secs(10), run)
            .await
            .expect("the old parser needed minutes for this file");
        result.expect("crawl");
        assert_eq!(seen.completed, Some((1, 0)));
    }
}
