use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

/// Configuration for a single crawl run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CrawlConfig {
    pub start_url: String,
    pub max_pages: usize,
    pub max_depth: u32,
    pub concurrency: usize,
    pub requests_per_second: f64,
    pub respect_robots: bool,
    pub include_subdomains: bool,
    #[serde(default = "default_true")]
    pub discover_sitemaps: bool,
    pub user_agent: String,
    pub timeout_ms: u64,
    pub capture_raw_html: bool,
    #[serde(default)]
    pub render_js: bool,
}

impl CrawlConfig {
    pub fn new(start_url: impl Into<String>) -> Self {
        Self {
            start_url: start_url.into(),
            max_pages: 500,
            max_depth: 6,
            concurrency: 6,
            requests_per_second: 8.0,
            respect_robots: true,
            include_subdomains: false,
            discover_sitemaps: true,
            user_agent: "AnchorGeniusCrawl/0.1 (+https://anchorgenius.com/crawl)".into(),
            timeout_ms: 15_000,
            capture_raw_html: true,
            render_js: false,
        }
    }
}

/// One hop in an HTTP redirect chain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedirectHop {
    pub url: String,
    pub status_code: u16,
}

/// An anchor link discovered on a crawled page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedLink {
    pub target_url: String,
    pub anchor_text: String,
    pub rel: String,
    pub is_internal: bool,
    pub in_boilerplate_landmark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    Critical,
    Warning,
    Info,
}

/// Deterministic technical SEO finding attached to a page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageIssue {
    pub code: String,
    pub severity: IssueSeverity,
    pub message: String,
}

/// Complete extracted facts and optional raw snapshot of a crawled URL.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CrawledPage {
    pub url: String,
    pub final_url: String,
    pub status_code: u16,
    pub content_type: Option<String>,
    pub redirect_chain: Vec<RedirectHop>,
    pub depth: u32,
    pub title: Option<String>,
    pub meta_description: Option<String>,
    pub canonical_url: Option<String>,
    pub robots_meta: Option<String>,
    pub h1: Option<String>,
    pub heading_count: u32,
    pub word_count: u32,
    pub internal_links_count: u32,
    pub external_links_count: u32,
    pub images_count: u32,
    pub images_missing_alt: u32,
    pub json_ld_types: Vec<String>,
    pub links: Vec<ExtractedLink>,
    pub issues: Vec<PageIssue>,
    pub response_time_ms: u64,
    pub raw_html_gzip: Option<Vec<u8>>,
    pub raw_html_sha256: Option<String>,
    pub fetched_at_unix_ms: i64,
}

/// Events emitted while a crawl is running.
#[derive(Clone, Debug)]
pub enum CrawlProgressEvent {
    Started {
        start_url: String,
    },
    PageCrawled(Box<CrawledPage>),
    PageFailed {
        url: String,
        depth: u32,
        error: String,
    },
    Completed {
        pages_crawled: usize,
        pages_failed: usize,
        cancelled: bool,
    },
}
