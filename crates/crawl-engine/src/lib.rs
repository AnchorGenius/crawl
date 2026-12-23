pub mod charset;
mod chrome_proxy;
pub mod chrome_sandbox;
pub mod content;
pub mod content_dom;
pub mod content_signals;
pub mod content_types;
pub mod crawler;
pub mod js_renderer;
pub mod link_probe;
pub mod net_guard;
pub mod parser;
pub mod renderer;
pub mod robots;
pub mod schema;
pub mod schema_extract;
pub mod schema_types;
pub mod schema_validate;
pub mod sitemap;
pub mod types;

pub use charset::decode_html_body;
pub use chrome_sandbox::{
    NO_SANDBOX_ARG, is_sandbox_launch_error, should_disable_sandbox_initially,
};
pub use content::{analyze_content_html, decompress_snapshot_html, decompress_snapshot_utf8};
pub use content_dom::extract_dom_content;
pub use content_signals::{diff_content_sections, enrich_content_signals};
pub use content_types::{
    ChromeHeading, ChunkFitness, ContentAnalysis, ContentBoundaryKind, ContentLint,
    ContentLintSeverity, ContentSection, DuplicateLinkTarget, HeadingCountBreakdown,
    MissingAltImage, PassageReadiness, ReadabilityStats, SectionDiff, SectionDiffKind,
    SectionElements, SectionLink, TemplateContentBlueprint, TemplatePageOutlier,
    TemplateSectionConsensus, TermAlignment, TermSignal,
};
pub use crawler::{CrawlEngine, CrawlError, LiveWeirs, normalize_start_url};
pub use js_renderer::{CHROME_BIN_ENV, JsBrowserRenderer, detect_chrome_binary};
pub use link_probe::{
    DEFAULT_PROBE_USER_AGENT, LinkProbeResult, ProbeClient, build_probe_client, is_loopback_url,
    probe_url_status, probe_urls_batch, probe_urls_batch_with_timeout,
};
pub use net_guard::{BlockedAddress, NetworkGuard, is_public_ip};
pub use renderer::{FetchOutcome, HttpRenderer, PageRenderer, RenderError, TextFetchOutcome};
pub use robots::RobotsPolicy;
pub use schema::analyze_structured_data_html;
pub use schema_extract::{
    ExtractedEntity, ExtractedStructuredData, PageDomContext, extract_structured_data,
};
pub use schema_types::{
    DiscoveryMeta, FeedLink, HreflangLink, JsonLdBlock, RichResultEligibility, SchemaDiff,
    SchemaDiffKind, SchemaEntity, SchemaEntityStatus, SchemaFinding, SchemaParityCheck,
    SchemaPropStatus, SchemaProperty, SchemaSeverity, SchemaSyntax, SchemaValueKind,
    SocialCardMeta, StructuredDataAnalysis, TemplateSchemaBlueprint, TemplateSchemaOutlier,
    TemplateSchemaTypeCoverage,
};
pub use schema_validate::{diff_structured_data, validate_structured_data};
pub use sitemap::{ParsedSitemap, decode_sitemap_bytes, decode_xml_entities, parse_sitemap_xml};
pub use types::{
    CrawlConfig, CrawlPhase, CrawlPreset, CrawlProgressEvent, CrawledPage,
    DEFAULT_CRAWL_USER_AGENT, ExtractedLink, IssueSeverity, PageIssue, RedirectHop,
};

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::{mpsc, watch};

    use super::*;

    async fn spawn_fixture_site() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");

                    let response = match path {
                        "/robots.txt" => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nUser-agent: *\nDisallow: /private\n"
                        }
                        "/" => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                            <html><head><title>Home Page</title><meta name=\"description\" content=\"Main entry\"></head>\
                            <body><nav><a href=\"/old-guide\">Old Guide</a></nav>\
                            <main><h1>Welcome Home</h1><p>Fast native Rust crawler.</p>\
                            <a href=\"/broken\">Broken Link</a>\
                            <a href=\"/private/secret\">Blocked</a>\
                            <img src=\"/hero.png\"></main></body></html>"
                        }
                        "/old-guide" => {
                            "HTTP/1.1 301 Moved Permanently\r\nLocation: /guide-v2\r\nConnection: close\r\n\r\n"
                        }
                        "/guide-v2" => {
                            "HTTP/1.1 301 Moved Permanently\r\nLocation: /guide-final\r\nConnection: close\r\n\r\n"
                        }
                        "/guide-final" => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                            <html><head><title>Final Guide</title>\
                            <script type=\"application/ld+json\">{\"@type\":\"Article\"}</script></head>\
                            <body><h1>Final Guide</h1><p>Deep SEO content lives here.</p></body></html>"
                        }
                        _ => {
                            "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html><head><title>Missing</title></head><body>Not found</body></html>"
                        }
                    };
                    let _ = sock.write_all(response.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}/")
    }

    #[tokio::test]
    async fn crawls_fixture_site_traces_redirects_respects_robots_and_finds_issues() {
        let start = spawn_fixture_site().await;
        let mut cfg = CrawlConfig::new(&start);
        cfg.requests_per_second = 50.0;
        cfg.max_pages = 20;

        let engine = CrawlEngine::new_http(&cfg).expect("engine");
        let (tx, mut rx) = mpsc::channel(64);
        let (_cancel_tx, cancel_rx) = watch::channel(false);

        engine.run(cfg, tx, cancel_rx).await.expect("run");

        let mut pages = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                pages.push(*p);
            }
        }

        assert!(pages.iter().all(|p| !p.url.contains("/private")), "robots disallow honored");

        let home = pages.iter().find(|p| p.url.ends_with('/')).expect("home");
        assert_eq!(home.status_code, 200);
        assert_eq!(home.title.as_deref(), Some("Home Page"));
        assert_eq!(home.images_missing_alt, 1);
        assert!(home.raw_html_gzip.is_some());
        assert!(home.raw_html_sha256.is_some());

        let redirected = pages.iter().find(|p| p.url.ends_with("/old-guide")).expect("redirected");
        assert_eq!(redirected.status_code, 200);
        assert!(redirected.final_url.ends_with("/guide-final"));
        assert_eq!(redirected.redirect_chain.len(), 2);
        assert!(redirected.issues.iter().any(|i| i.code == "redirect_chain"));
        assert_eq!(redirected.json_ld_types, vec!["Article".to_string()]);

        let broken = pages.iter().find(|p| p.url.ends_with("/broken")).expect("broken");
        assert_eq!(broken.status_code, 404);
        assert!(broken.issues.iter().any(|i| i.code == "http_4xx"));
    }

    async fn spawn_sitemap_site() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let origin = format!("http://{addr}");
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let origin = origin.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");

                    let response = match path {
                        "/robots.txt" => format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nUser-agent: *\nAllow: /\nSitemap: {origin}/sitemap-index.xml\n"
                        ),
                        "/sitemap-index.xml" => format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n\
                             <?xml version=\"1.0\" encoding=\"UTF-8\"?>\
                             <sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\
                             <sitemap><loc>{origin}/sitemap-guides.xml</loc></sitemap>\
                             <sitemap><loc>{origin}/sitemap-nested-index.xml</loc></sitemap>\
                             </sitemapindex>"
                        ),
                        "/sitemap-guides.xml" => format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n\
                             <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\
                             <url><loc>{origin}/orphan-guide?ref=1&amp;lang=en</loc></url>\
                             <url><loc>https://other-host.example/ignored</loc></url>\
                             </urlset>"
                        ),
                        "/sitemap-nested-index.xml" => format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n\
                             <sitemapindex><sitemap><loc>{origin}/sitemap-level-2.xml</loc></sitemap></sitemapindex>"
                        ),
                        "/sitemap-level-2.xml" => format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n\
                             <urlset><url><loc>{origin}/too-deep-sitemap-page</loc></url></urlset>"
                        ),
                        "/" => "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
                            <html><head><title>Index</title></head><body><h1>Index</h1><a href=\"/linked-child\">Child</a></body></html>"
                            .to_owned(),
                        "/orphan-guide?ref=1&lang=en" => "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
                            <html><head><title>Orphan Guide</title></head><body><h1>Orphan Guide</h1></body></html>"
                            .to_owned(),
                        "/linked-child" => "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
                            <html><head><title>Linked Child</title></head><body><h1>Linked Child</h1><a href=\"/not-in-slice\">Not In Slice</a></body></html>"
                            .to_owned(),
                        "/not-in-slice" => "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
                            <html><head><title>Not In Slice</title></head><body><h1>Not In Slice</h1></body></html>"
                            .to_owned(),
                        _ => "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nConnection: close\r\n\r\nMissing"
                            .to_owned(),
                    };
                    let _ = sock.write_all(response.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}/")
    }

    #[tokio::test]
    async fn discovers_unlinked_pages_from_sitemap_index_with_one_level_limit() {
        let start = spawn_sitemap_site().await;
        let mut cfg = CrawlConfig::new(&start);
        cfg.requests_per_second = 100.0;
        cfg.max_pages = 20;

        let engine = CrawlEngine::new_http(&cfg).expect("engine");
        let (tx, mut rx) = mpsc::channel(64);
        let (_cancel_tx, cancel_rx) = watch::channel(false);

        engine.run(cfg, tx, cancel_rx).await.expect("run");

        let mut urls = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                urls.push(p.url);
            }
        }

        assert!(
            urls.iter().any(|u| u.ends_with("/orphan-guide?ref=1&lang=en")),
            "expected sitemap-seeded orphan URL in {urls:?}"
        );
        assert!(
            urls.iter().all(|u| !u.contains("other-host.example")),
            "cross-host sitemap URL must be ignored"
        );
        assert!(
            urls.iter().all(|u| !u.ends_with("/too-deep-sitemap-page")),
            "nested sitemapindex beyond 1 level must not be traversed"
        );
    }

    #[tokio::test]
    async fn crawl_seed_list_stays_at_depth_zero_without_following_outlinks() {
        let start = spawn_sitemap_site().await;
        let base = start.trim_end_matches('/');
        let seed_urls = vec![
            format!("{base}/"),
            format!("{base}/linked-child"),
            format!("{base}/linked-child"), // duplicate should be deduped
        ];

        let mut cfg = CrawlConfig::new(&start);
        cfg.requests_per_second = 100.0;
        cfg.max_pages = 10;

        let engine = CrawlEngine::new_http(&cfg).expect("engine");
        let (tx, mut rx) = mpsc::channel(64);
        let (_cancel_tx, cancel_rx) = watch::channel(false);

        engine
            .crawl_seed_list(cfg, seed_urls, tx, cancel_rx)
            .await
            .expect("seed crawl");

        let mut pages = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                pages.push(*p);
            }
        }

        assert_eq!(pages.len(), 2, "must crawl only the 2 unique seed URLs");
        assert!(pages.iter().all(|p| p.depth == 0), "all seed URLs must be depth 0");
        assert!(
            pages.iter().all(|p| !p.url.ends_with("/not-in-slice")),
            "outlinks outside slice must not be crawled"
        );
        assert!(
            pages.iter().all(|p| !p.url.contains("/orphan-guide")),
            "sitemap URLs must not be crawled in seed-list mode"
        );
    }

    #[tokio::test]
    async fn discovers_fallback_sitemap_xml_when_robots_omits_sitemap_directive() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let origin = format!("http://{addr}");
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let origin = origin.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let response = match path {
                        "/robots.txt" => "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nUser-agent: *\nAllow: /\n".to_owned(),
                        "/sitemap.xml" => format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n\
                             <urlset><url><loc>{origin}/from-fallback-sitemap</loc></url></urlset>"
                        ),
                        "/" => "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html><head><title>Root</title></head><body><h1>Root</h1></body></html>".to_owned(),
                        "/from-fallback-sitemap" => "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html><head><title>Fallback</title></head><body><h1>Fallback</h1></body></html>".to_owned(),
                        _ => "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n".to_owned(),
                    };
                    let _ = sock.write_all(response.as_bytes()).await;
                });
            }
        });
        let start = format!("http://{addr}/");

        let mut cfg = CrawlConfig::new(&start);
        cfg.requests_per_second = 100.0;
        cfg.max_pages = 10;
        assert!(cfg.discover_sitemaps);

        let engine = CrawlEngine::new_http(&cfg).expect("engine");
        let (tx, mut rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        engine.run(cfg, tx, cancel_rx).await.expect("run");

        let mut urls = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                urls.push(p.url);
            }
        }
        assert!(urls.iter().any(|u| u.ends_with("/from-fallback-sitemap")));
    }

    #[tokio::test]
    async fn conservative_defaults_and_weir_exclude_patterns_work() {
        let defaults = CrawlConfig::new("https://example.test/");
        assert_eq!(defaults.max_pages, 250);
        assert_eq!(defaults.max_depth, 5);
        assert_eq!(defaults.concurrency, 2);
        assert!((defaults.requests_per_second - 1.5).abs() < 0.01);
        assert!(defaults.respect_robots);
        assert!(!defaults.render_js);
        assert_eq!(defaults.matching_preset(), Some(CrawlPreset::Conservative));
        assert!(defaults.profile_summary().contains("Conservative"));
        assert_eq!(defaults.user_agent, DEFAULT_CRAWL_USER_AGENT);
        assert_eq!(DEFAULT_CRAWL_USER_AGENT, DEFAULT_PROBE_USER_AGENT);
        assert!(
            defaults
                .user_agent
                .contains(concat!("AnchorGeniusCrawl/", env!("CARGO_PKG_VERSION")))
        );

        let start = spawn_fixture_site().await;
        let mut cfg = CrawlConfig::new(&start);
        cfg.requests_per_second = 100.0;
        cfg.exclude_patterns.push("/broken".into());
        let engine = CrawlEngine::new_http(&cfg).expect("engine");
        let (tx, mut rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        engine.run(cfg, tx, cancel_rx).await.expect("run");

        let mut urls = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                urls.push(p.url);
            }
        }
        assert!(urls.iter().any(|u| u.ends_with('/')));
        assert!(
            urls.iter().all(|u| !u.contains("/broken")),
            "weir exclude pattern must skip /broken"
        );
    }
}
