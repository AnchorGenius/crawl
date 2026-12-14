use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thiserror::Error;
use tokio::sync::{Mutex, Semaphore, mpsc, watch};
use tokio::time::{Instant, sleep};
use url::Url;

use crate::js_renderer::{CHROME_BIN_ENV, JsBrowserRenderer, detect_chrome_binary};
use crate::parser::{compress_snapshot, detect_issues, is_in_host_scope, normalize_url, parse_html};
use crate::renderer::{FetchOutcome, HttpRenderer, PageRenderer, RenderError};
use crate::robots::RobotsPolicy;
use crate::sitemap::{ParsedSitemap, decode_sitemap_bytes, parse_sitemap_xml};
use crate::types::{CrawlConfig, CrawlProgressEvent, CrawledPage};

const MAX_CHILD_SITEMAPS: usize = 64;

#[derive(Debug, Error)]
pub enum CrawlError {
    #[error("invalid start URL: {0}")]
    InvalidStartUrl(String),
    #[error("renderer error: {0}")]
    Renderer(#[from] RenderError),
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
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

    async fn wait(&self) {
        let target = {
            let mut slot = self.next_slot.lock().await;
            let now = Instant::now();
            let scheduled = if *slot > now { *slot } else { now };
            *slot = scheduled + self.min_interval;
            scheduled
        };
        let now = Instant::now();
        if target > now {
            sleep(target - now).await;
        }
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
}

impl CrawlEngine {
    pub fn with_renderer(renderer: Arc<dyn PageRenderer>) -> Self {
        Self { renderer }
    }

    pub fn new_http(config: &CrawlConfig) -> Result<Self, CrawlError> {
        let renderer = HttpRenderer::new(&config.user_agent, config.timeout_ms)?;
        Ok(Self {
            renderer: Arc::new(renderer),
        })
    }

    /// Build a crawl engine matching `config.render_js`.
    ///
    /// Uses `JsBrowserRenderer` when `render_js` is true (returning `CrawlError::Renderer` if no
    /// local Chrome or Chromium binary is found) and `HttpRenderer` when false.
    pub fn for_config(config: &CrawlConfig) -> Result<Self, CrawlError> {
        let chrome = if config.render_js {
            detect_chrome_binary()
        } else {
            None
        };
        Self::for_config_with_chrome(config, chrome)
    }

    fn for_config_with_chrome(
        config: &CrawlConfig,
        chrome_bin: Option<PathBuf>,
    ) -> Result<Self, CrawlError> {
        if config.render_js {
            let bin = chrome_bin.ok_or_else(|| {
                RenderError::BrowserUnavailable(format!(
                    "no Chrome or Chromium binary found on PATH; install Chrome or set {CHROME_BIN_ENV}"
                ))
            })?;
            let renderer = JsBrowserRenderer::with_binary(&config.user_agent, config.timeout_ms, bin)?;
            return Ok(Self {
                renderer: Arc::new(renderer),
            });
        }
        Self::new_http(config)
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
        let raw_start = Url::parse(config.start_url.trim())
            .map_err(|e| CrawlError::InvalidStartUrl(e.to_string()))?;
        let start_norm = normalize_url(&raw_start).ok_or_else(|| {
            CrawlError::InvalidStartUrl("only http and https URLs are supported".into())
        })?;
        let base_url =
            Url::parse(&start_norm).map_err(|e| CrawlError::InvalidStartUrl(e.to_string()))?;

        let _ = tx
            .send(CrawlProgressEvent::Started {
                start_url: start_norm.clone(),
            })
            .await;

        let robots = if config.respect_robots {
            fetch_robots(&base_url, &config.user_agent, config.timeout_ms).await
        } else {
            RobotsPolicy::default()
        };

        let effective_rps = match robots.crawl_delay_secs {
            Some(delay) if delay > 0.0 => config.requests_per_second.min(1.0 / delay),
            _ => config.requests_per_second,
        };
        let pacer = Arc::new(HostPacer::new(effective_rps));
        let sem = Arc::new(Semaphore::new(config.concurrency.clamp(1, 32)));

        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        seen.insert(start_norm.clone());
        queue.push_back((start_norm, 0u32));

        // Discover sitemap URLs up front, but hold them until BFS from D0 finishes
        // so real internal-link click depth (D0 -> D1 -> D2 -> D3+) is preserved!
        let mut deferred_sitemaps = VecDeque::new();
        if config.discover_sitemaps && !*cancel_rx.borrow() {
            let sitemap_urls = self
                .discover_sitemap_urls(&base_url, &robots, &config, &cancel_rx)
                .await;
            for sm_url in sitemap_urls {
                if weirs.is_excluded(&sm_url) {
                    continue;
                }
                deferred_sitemaps.push_back(sm_url);
            }
        }

        let mut pages_crawled = 0usize;
        let mut pages_failed = 0usize;
        let mut cancelled = false;

        loop {
            if queue.is_empty() {
                while let Some(sm_url) = deferred_sitemaps.pop_front() {
                    if seen.insert(sm_url.clone()) {
                        queue.push_back((sm_url, 1u32));
                        if queue.len() >= config.concurrency.max(1) {
                            break;
                        }
                    }
                }
            }
            if queue.is_empty() || pages_crawled + pages_failed >= config.max_pages {
                break;
            }
            if *cancel_rx.borrow() {
                cancelled = true;
                break;
            }

            let remaining = config.max_pages - (pages_crawled + pages_failed);
            let batch_size = queue.len().min(config.concurrency.max(1)).min(remaining);
            let mut handles = Vec::with_capacity(batch_size);

            for _ in 0..batch_size {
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
                let cancel = cancel_rx.clone();

                handles.push(tokio::spawn(async move {
                    let _permit = sem.acquire_owned().await.ok()?;
                    if *cancel.borrow() {
                        return None;
                    }
                    pacer.wait().await;
                    if *cancel.borrow() {
                        return None;
                    }
                    let outcome = renderer.fetch(&parsed_url).await;
                    Some((url_str, depth, outcome, include_subdomains, capture_raw_html))
                }));
            }

            for handle in handles {
                let Ok(Some((url_str, depth, outcome, include_subdomains, capture_raw_html))) =
                    handle.await
                else {
                    continue;
                };

                match outcome {
                    Ok(fetch) => {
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
                                    && is_in_host_scope(&base_url, &u, config.include_subdomains)
                                    && !weirs.is_excluded(&link.target_url)
                                    && !seen.contains(&link.target_url)
                                {
                                    seen.insert(link.target_url.clone());
                                    queue.push_back((link.target_url.clone(), depth + 1));
                                }
                            }
                        }

                        pages_crawled += 1;
                        let _ = tx.send(CrawlProgressEvent::PageCrawled(Box::new(page))).await;
                    }
                    Err(err) => {
                        pages_failed += 1;
                        let _ = tx
                            .send(CrawlProgressEvent::PageFailed {
                                url: url_str,
                                depth,
                                error: err.to_string(),
                            })
                            .await;
                    }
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
        cancel_rx: watch::Receiver<bool>,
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

        let mut robots_by_origin: HashMap<String, RobotsPolicy> = HashMap::new();
        let mut effective_rps = config.requests_per_second;

        if config.respect_robots {
            for url_str in &queue {
                if let Ok(u) = Url::parse(url_str) {
                    let origin = u.origin().ascii_serialization();
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        robots_by_origin.entry(origin)
                    {
                        let policy = fetch_robots(&u, &config.user_agent, config.timeout_ms).await;
                        if let Some(delay) = policy.crawl_delay_secs
                            && delay > 0.0
                        {
                            effective_rps = effective_rps.min(1.0 / delay);
                        }
                        slot.insert(policy);
                    }
                }
            }
        }

        let pacer = Arc::new(HostPacer::new(effective_rps));
        let sem = Arc::new(Semaphore::new(config.concurrency.clamp(1, 32)));

        let mut pages_crawled = 0usize;
        let mut pages_failed = 0usize;
        let mut cancelled = false;

        while !queue.is_empty() && pages_crawled + pages_failed < cap {
            if *cancel_rx.borrow() {
                cancelled = true;
                break;
            }

            let remaining = cap - (pages_crawled + pages_failed);
            let batch_size = queue.len().min(config.concurrency.max(1)).min(remaining);
            let mut handles = Vec::with_capacity(batch_size);

            for _ in 0..batch_size {
                let Some(url_str) = queue.pop_front() else {
                    break;
                };
                let Ok(parsed_url) = Url::parse(&url_str) else {
                    continue;
                };
                if config.respect_robots {
                    let origin = parsed_url.origin().ascii_serialization();
                    if let Some(policy) = robots_by_origin.get(&origin)
                        && !policy.is_allowed(&parsed_url)
                    {
                        continue;
                    }
                }

                let renderer = Arc::clone(&self.renderer);
                let pacer = Arc::clone(&pacer);
                let sem = Arc::clone(&sem);
                let include_subdomains = config.include_subdomains;
                let capture_raw_html = config.capture_raw_html;
                let cancel = cancel_rx.clone();

                handles.push(tokio::spawn(async move {
                    let _permit = sem.acquire_owned().await.ok()?;
                    if *cancel.borrow() {
                        return None;
                    }
                    pacer.wait().await;
                    if *cancel.borrow() {
                        return None;
                    }
                    let outcome = renderer.fetch(&parsed_url).await;
                    Some((url_str, outcome, include_subdomains, capture_raw_html))
                }));
            }

            for handle in handles {
                let Ok(Some((url_str, outcome, include_subdomains, capture_raw_html))) =
                    handle.await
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

    async fn discover_sitemap_urls(
        &self,
        base_url: &Url,
        robots: &RobotsPolicy,
        config: &CrawlConfig,
        cancel_rx: &watch::Receiver<bool>,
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

        let mut visited_sitemaps = HashSet::new();
        let mut discovered = Vec::new();
        let mut discovered_set = HashSet::new();

        for sm_url in candidates {
            if *cancel_rx.borrow() || discovered.len() >= config.max_pages {
                break;
            }
            let Some(sm_norm) = normalize_url(&sm_url) else {
                continue;
            };
            if !visited_sitemaps.insert(sm_norm) {
                continue;
            }

            let Some(parsed) = self.fetch_and_parse_sitemap(&sm_url).await else {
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
                }
                ParsedSitemap::Index(child_locs) => {
                    for raw_child in child_locs.into_iter().take(MAX_CHILD_SITEMAPS) {
                        if *cancel_rx.borrow() || discovered.len() >= config.max_pages {
                            break;
                        }
                        let Ok(child_url) = Url::parse(raw_child.trim())
                            .or_else(|_| sm_url.join(raw_child.trim()))
                        else {
                            continue;
                        };
                        let Some(child_norm) = normalize_url(&child_url) else {
                            continue;
                        };
                        if !visited_sitemaps.insert(child_norm) {
                            continue;
                        }
                        if let Some(ParsedSitemap::UrlSet(locs)) =
                            self.fetch_and_parse_sitemap(&child_url).await
                        {
                            collect_in_scope_urls(
                                locs,
                                base_url,
                                config.include_subdomains,
                                config.max_pages,
                                &mut discovered_set,
                                &mut discovered,
                            );
                        }
                    }
                }
            }
        }

        discovered
    }

    async fn fetch_and_parse_sitemap(&self, url: &Url) -> Option<ParsedSitemap> {
        let outcome = self.renderer.fetch(url).await.ok()?;
        if !(200..300).contains(&outcome.status_code) || outcome.body.is_empty() {
            return None;
        }
        let xml = decode_sitemap_bytes(&outcome.body);
        Some(parse_sitemap_xml(&xml))
    }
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
        let html_str = String::from_utf8_lossy(&fetch.body);
        Some(parse_html(&html_str, &fetch.final_url, include_subdomains))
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

async fn fetch_robots(base_url: &Url, user_agent: &str, timeout_ms: u64) -> RobotsPolicy {
    let Ok(robots_url) = base_url.join("/robots.txt") else {
        return RobotsPolicy::default();
    };
    let Ok(http) = HttpRenderer::new(user_agent, timeout_ms.min(5_000)) else {
        return RobotsPolicy::default();
    };
    match http.fetch_text(&robots_url).await {
        Ok(Some(text)) => RobotsPolicy::parse(&text, user_agent),
        _ => RobotsPolicy::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn for_config_returns_renderer_error_when_render_js_enabled_without_browser() {
        let mut cfg = CrawlConfig::new("https://example.test/");
        cfg.render_js = true;
        let err = match CrawlEngine::for_config_with_chrome(&cfg, None) {
            Ok(_) => panic!("expected error when browser binary is missing"),
            Err(err) => err,
        };
        assert!(matches!(
            err,
            CrawlError::Renderer(RenderError::BrowserUnavailable(_))
        ));
    }
}
