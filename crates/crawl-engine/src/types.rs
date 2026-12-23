use serde::{Deserialize, Serialize};

/// Default HTTP User-Agent string identifying AnchorGenius Crawl with its crate version.
pub const DEFAULT_CRAWL_USER_AGENT: &str = concat!(
    "AnchorGeniusCrawl/",
    env!("CARGO_PKG_VERSION"),
    " (+https://anchorgenius.com/crawl)"
);

fn default_true() -> bool {
    true
}

/// Speed/safety presets for local crawling. Default is always `Conservative`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrawlPreset {
    #[default]
    Conservative,
    Balanced,
    Fast,
    Unlimited,
}

impl CrawlPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Conservative => "Conservative (Safe default)",
            Self::Balanced => "Balanced",
            Self::Fast => "Fast (Own server)",
            Self::Unlimited => "Unlimited local",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Conservative => "Conservative",
            Self::Balanced => "Balanced",
            Self::Fast => "Fast",
            Self::Unlimited => "Unlimited",
        }
    }

    pub fn apply(self, cfg: &mut CrawlConfig) {
        match self {
            Self::Conservative => {
                cfg.max_pages = 250;
                cfg.max_depth = 5;
                cfg.concurrency = 2;
                cfg.requests_per_second = 1.5;
                cfg.respect_robots = true;
            }
            Self::Balanced => {
                cfg.max_pages = 1_500;
                cfg.max_depth = 6;
                cfg.concurrency = 4;
                cfg.requests_per_second = 5.0;
                cfg.respect_robots = true;
            }
            Self::Fast => {
                cfg.max_pages = 10_000;
                cfg.max_depth = 8;
                cfg.concurrency = 8;
                cfg.requests_per_second = 15.0;
                cfg.respect_robots = true;
            }
            Self::Unlimited => {
                cfg.max_pages = 100_000;
                cfg.max_depth = 10;
                cfg.concurrency = 12;
                cfg.requests_per_second = 25.0;
                cfg.respect_robots = true;
            }
        }
    }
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
    /// Substring or prefix patterns (Weirs) skipped during crawl frontier expansion.
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
}

impl CrawlConfig {
    /// Creates a very conservative, polite crawl config by default:
    /// 1.5 req/s, 2 concurrent workers, max 250 pages, depth 5, robots.txt ON, JS Off.
    pub fn new(start_url: impl Into<String>) -> Self {
        let mut cfg = Self {
            start_url: start_url.into(),
            max_pages: 250,
            max_depth: 5,
            concurrency: 2,
            requests_per_second: 1.5,
            respect_robots: true,
            include_subdomains: false,
            discover_sitemaps: true,
            user_agent: DEFAULT_CRAWL_USER_AGENT.into(),
            timeout_ms: 15_000,
            capture_raw_html: true,
            render_js: false,
            exclude_patterns: Vec::new(),
        };
        CrawlPreset::Conservative.apply(&mut cfg);
        cfg
    }

    /// Infer which named preset matches the current numeric settings, if any.
    pub fn matching_preset(&self) -> Option<CrawlPreset> {
        for preset in [
            CrawlPreset::Conservative,
            CrawlPreset::Balanced,
            CrawlPreset::Fast,
            CrawlPreset::Unlimited,
        ] {
            let mut probe = Self::new("");
            preset.apply(&mut probe);
            if self.max_pages == probe.max_pages
                && self.max_depth == probe.max_depth
                && self.concurrency == probe.concurrency
                && (self.requests_per_second - probe.requests_per_second).abs() < 0.05
            {
                return Some(preset);
            }
        }
        None
    }

    /// Human-readable one-line summary for the Crawl Profile Ribbon.
    pub fn profile_summary(&self) -> String {
        let name = self
            .matching_preset()
            .map(CrawlPreset::label)
            .unwrap_or("Custom profile");
        let robots = if self.respect_robots { "robots ON" } else { "robots OFF" };
        let js = if self.render_js { "JS On" } else { "JS Off" };
        let weirs = if self.exclude_patterns.is_empty() {
            String::new()
        } else {
            format!(" · {} weir(s)", self.exclude_patterns.len())
        };
        format!(
            "{name} · {:.1} req/s · {} workers · max {} pages · depth {} · {robots} · {js}{weirs}",
            self.requests_per_second, self.concurrency, self.max_pages, self.max_depth
        )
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

/// Distinct lifecycle phase reported while a crawl run is active.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum CrawlPhase {
    #[default]
    Starting,
    FetchingRobots {
        host: String,
    },
    CrawlingPages {
        queued: usize,
        in_flight: usize,
        max_pages: usize,
    },
    DiscoveringSitemaps {
        sitemaps_checked: usize,
        urls_found: usize,
    },
    ProbingOutlinks {
        checked: usize,
        total: usize,
    },
    Finalizing,
}

impl CrawlPhase {
    /// Zero-based index into the 4-stage operator stepper:
    /// 0 = Rules & Entry, 1 = Crawling Pages, 2 = Sitemaps, 3 = Link Checks & Sounding.
    pub fn step_index(&self) -> usize {
        match self {
            Self::Starting | Self::FetchingRobots { .. } => 0,
            Self::CrawlingPages { .. } => 1,
            Self::DiscoveringSitemaps { .. } => 2,
            Self::ProbingOutlinks { .. } | Self::Finalizing => 3,
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Starting => "Starting",
            Self::FetchingRobots { .. } => "Checking robots.txt",
            Self::CrawlingPages { .. } => "Crawling pages",
            Self::DiscoveringSitemaps { .. } => "Reading sitemaps",
            Self::ProbingOutlinks { .. } => "Checking link statuses",
            Self::Finalizing => "Building sounding",
        }
    }

    pub fn summary_text(&self) -> String {
        match self {
            Self::Starting => "Preparing crawl workers and frontier...".to_owned(),
            Self::FetchingRobots { host } => format!("Fetching robots.txt rules for {host}..."),
            Self::CrawlingPages {
                queued,
                in_flight,
                max_pages,
            } => format!(
                "{in_flight} active worker(s) · {queued} queued · cap {max_pages} pages"
            ),
            Self::DiscoveringSitemaps {
                sitemaps_checked,
                urls_found,
            } => format!(
                "Scanned {sitemaps_checked} sitemap(s) · {urls_found} in-scope URLs found"
            ),
            Self::ProbingOutlinks { checked, total } => {
                if *checked > 0 {
                    format!("Probed {checked} of {total} unvisited outgoing links...")
                } else {
                    format!("Running bounded HEAD checks on {total} unvisited links...")
                }
            }
            Self::Finalizing => {
                "Persisting crawl summary and computing site architecture...".to_owned()
            }
        }
    }
}

/// Events emitted while a crawl is running.
#[derive(Clone, Debug)]
pub enum CrawlProgressEvent {
    Started {
        start_url: String,
    },
    PhaseChanged {
        phase: CrawlPhase,
        detail: String,
    },
    /// Something limits this crawl and the operator should know about it.
    Warning {
        message: String,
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
