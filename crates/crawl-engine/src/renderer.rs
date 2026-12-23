use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::Client;
use reqwest::redirect::Policy;
use thiserror::Error;
use url::Url;

use crate::net_guard::{BlockedAddress, NetworkGuard, find_blocked_address};
use crate::types::RedirectHop;

const MAX_CONNECT_TIMEOUT_MS: u64 = 8_000;
const MAX_TOTAL_FETCH_TIMEOUT_MS: u64 = 45_000;
const MAX_TEXT_REDIRECTS: usize = 5;
const MAX_TEXT_BODY_BYTES: usize = 512 * 1024;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("HTTP request failed: {0}")]
    Http(String),
    #[error("redirect loop or limit exceeded after {0} hops")]
    TooManyRedirects(usize),
    #[error("JS browser renderer unavailable: {0}")]
    BrowserUnavailable(String),
    #[error(transparent)]
    BlockedAddress(#[from] BlockedAddress),
}

impl RenderError {
    fn from_request(err: &reqwest::Error) -> Self {
        match find_blocked_address(err) {
            Some(blocked) => Self::BlockedAddress(blocked),
            None => Self::Http(err.to_string()),
        }
    }
}

/// Response to a plain-text request after all redirects.
#[derive(Clone, Debug)]
pub struct TextFetchOutcome {
    pub status_code: u16,
    pub final_url: Url,
    /// Body text of a 2xx response.
    pub body: Option<String>,
}

/// Raw fetch output produced by either the fast HTTP renderer or a future lazy JS browser sidecar.
#[derive(Clone, Debug)]
pub struct FetchOutcome {
    pub requested_url: String,
    pub final_url: Url,
    pub status_code: u16,
    pub content_type: Option<String>,
    pub redirect_chain: Vec<RedirectHop>,
    pub body: Vec<u8>,
    pub response_time_ms: u64,
}

/// Pluggable page fetching seam. Default is `HttpRenderer`; a lazy CEF/Chromium sidecar
/// implements this same trait when JS rendering is toggled on.
#[async_trait]
pub trait PageRenderer: Send + Sync {
    async fn fetch(&self, url: &Url) -> Result<FetchOutcome, RenderError>;
}

/// Fast async HTTP/2 renderer that traces redirect hops manually so real status codes are kept.
pub struct HttpRenderer {
    client: Client,
    guard: NetworkGuard,
    timeout_ms: u64,
    max_redirects: usize,
    max_body_bytes: usize,
}

fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn should_skip_body_download(content_type: Option<&str>) -> bool {
    let Some(ct) = content_type else {
        return false;
    };
    let lower = ct.trim().to_ascii_lowercase();
    lower.starts_with("video/")
        || lower.starts_with("audio/")
        || lower.starts_with("image/")
        || lower.starts_with("font/")
        || lower.starts_with("application/pdf")
        || lower.starts_with("application/zip")
}

async fn read_bounded_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
    deadline: Instant,
) -> Result<Vec<u8>, RenderError> {
    let mut body = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(RenderError::Http("request timed out reading response body".into()));
        }
        let next = tokio::time::timeout(remaining, resp.chunk())
            .await
            .map_err(|_| RenderError::Http("request timed out reading response body".into()))?
            .map_err(|e| RenderError::Http(e.to_string()))?;
        let Some(chunk) = next else {
            break;
        };
        let space = max_bytes.saturating_sub(body.len());
        if space == 0 {
            break;
        }
        if chunk.len() >= space {
            body.extend_from_slice(&chunk[..space]);
            break;
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

impl HttpRenderer {
    /// Build a renderer that only reaches the addresses `guard` allows for this crawl.
    pub fn new(
        user_agent: &str,
        timeout_ms: u64,
        guard: NetworkGuard,
    ) -> Result<Self, RenderError> {
        let effective_timeout_ms = timeout_ms.max(100);
        let connect_timeout_ms = effective_timeout_ms.min(MAX_CONNECT_TIMEOUT_MS);
        let client = Client::builder()
            .user_agent(user_agent)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_millis(connect_timeout_ms))
            .timeout(Duration::from_millis(effective_timeout_ms))
            .dns_resolver(guard.resolver())
            .build()
            .map_err(|e| RenderError::Http(e.to_string()))?;
        Ok(Self {
            client,
            guard,
            timeout_ms: effective_timeout_ms,
            max_redirects: 10,
            max_body_bytes: 4 * 1024 * 1024,
        })
    }

    /// Send one GET request, after the network guard accepted the target.
    async fn send_get(
        &self,
        url: &Url,
        remaining: Duration,
    ) -> Result<reqwest::Response, RenderError> {
        tokio::time::timeout(remaining, async {
            self.guard.check_url(url).await?;
            self.client
                .get(url.clone())
                .send()
                .await
                .map_err(|e| RenderError::from_request(&e))
        })
        .await
        .map_err(|_| RenderError::Http("request timed out".into()))?
    }

    /// Fetch a plain-text resource (such as `robots.txt`), following up to 5 HTTP redirects
    /// with bounded body size and overall deadline. Keeps the final status code, so the caller can
    /// tell a missing file from a server error.
    pub async fn fetch_text_outcome(&self, url: &Url) -> Result<TextFetchOutcome, RenderError> {
        let mut current = url.clone();
        let deadline = Instant::now() + Duration::from_millis(self.timeout_ms);

        for _ in 0..=MAX_TEXT_REDIRECTS {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(RenderError::Http("request timed out".into()));
            }
            let resp = self.send_get(&current, remaining).await?;

            let status = resp.status().as_u16();
            if is_redirect_status(status)
                && let Some(loc) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                && let Ok(next_url) = current.join(loc.trim())
                && (next_url.scheme() == "http" || next_url.scheme() == "https")
            {
                current = next_url;
                continue;
            }

            let body = if resp.status().is_success() {
                let bytes = read_bounded_body(resp, MAX_TEXT_BODY_BYTES, deadline).await?;
                Some(String::from_utf8_lossy(&bytes).into_owned())
            } else {
                None
            };
            return Ok(TextFetchOutcome {
                status_code: status,
                final_url: current,
                body,
            });
        }

        Err(RenderError::TooManyRedirects(MAX_TEXT_REDIRECTS))
    }

    /// Fetch a plain-text resource and return the body text and the final URL of a 2xx response.
    pub async fn fetch_text_with_final_url(
        &self,
        url: &Url,
    ) -> Result<Option<(String, Url)>, RenderError> {
        match self.fetch_text_outcome(url).await {
            Ok(outcome) => Ok(outcome.body.map(|text| (text, outcome.final_url))),
            Err(RenderError::TooManyRedirects(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Fetch a plain-text resource (such as `robots.txt`), following up to 5 HTTP redirects
    /// with bounded body size and overall deadline.
    pub async fn fetch_text(&self, url: &Url) -> Result<Option<String>, RenderError> {
        Ok(self
            .fetch_text_with_final_url(url)
            .await?
            .map(|(text, _)| text))
    }
}

#[async_trait]
impl PageRenderer for HttpRenderer {
    async fn fetch(&self, start_url: &Url) -> Result<FetchOutcome, RenderError> {
        let started = Instant::now();
        let total_budget_ms = self
            .timeout_ms
            .saturating_mul(2)
            .clamp(self.timeout_ms, MAX_TOTAL_FETCH_TIMEOUT_MS);
        let deadline = started + Duration::from_millis(total_budget_ms);
        let mut current = start_url.clone();
        let mut chain = Vec::new();

        for _ in 0..=self.max_redirects {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(RenderError::Http("request timed out across redirects".into()));
            }

            let resp = self.send_get(&current, remaining).await?;
            let status = resp.status().as_u16();
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);

            if (300..400).contains(&status)
                && let Some(loc) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                && let Ok(next_url) = current.join(loc.trim())
                && (next_url.scheme() == "http" || next_url.scheme() == "https")
            {
                chain.push(RedirectHop {
                    url: current.to_string(),
                    status_code: status,
                });
                current = next_url;
                continue;
            }

            let body = if should_skip_body_download(content_type.as_deref()) {
                drop(resp);
                Vec::new()
            } else {
                read_bounded_body(resp, self.max_body_bytes, deadline).await?
            };

            return Ok(FetchOutcome {
                requested_url: start_url.to_string(),
                final_url: current,
                status_code: status,
                content_type,
                redirect_chain: chain,
                body,
                response_time_ms: started.elapsed().as_millis() as u64,
            });
        }

        Err(RenderError::TooManyRedirects(self.max_redirects))
    }
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::net_guard::is_public_ip;

    #[tokio::test]
    async fn fetch_text_follows_redirects_for_robots_txt() {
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
                            "HTTP/1.1 307 Temporary Redirect\r\nLocation: /canonical-robots.txt\r\nConnection: close\r\n\r\n"
                        }
                        "/canonical-robots.txt" => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nUser-agent: *\nDisallow: /secret\nSitemap: https://example.test/sitemap.xml\n"
                        }
                        _ => "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n",
                    };
                    let _ = sock.write_all(response.as_bytes()).await;
                });
            }
        });

        let url = Url::parse(&format!("http://{addr}/robots.txt")).expect("url");
        let http = HttpRenderer::new("TestAgent/1.0", 2_000, NetworkGuard::for_start_url(&url))
            .expect("client");
        let (text, final_url) = http
            .fetch_text_with_final_url(&url)
            .await
            .expect("fetch_text_with_final_url")
            .expect("robots body");
        assert!(text.contains("Disallow: /secret"));
        assert!(text.contains("Sitemap: https://example.test/sitemap.xml"));
        assert_eq!(final_url.path(), "/canonical-robots.txt");

        let plain = http
            .fetch_text(&url)
            .await
            .expect("fetch_text")
            .expect("robots body");
        assert_eq!(plain, text);
    }

    #[tokio::test]
    async fn fetch_skips_binary_pdf_body_and_caps_streaming_tarpit() {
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
                    match path {
                        "/file.pdf" => {
                            let hdr = "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: 10000000\r\nConnection: close\r\n\r\n%PDF-1.7";
                            let _ = sock.write_all(hdr.as_bytes()).await;
                            // Hold open to prove client does not wait to drain the PDF body.
                            tokio::time::sleep(Duration::from_secs(5)).await;
                        }
                        "/tarpit" => {
                            let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html>";
                            let _ = sock.write_all(hdr.as_bytes()).await;
                            tokio::time::sleep(Duration::from_secs(5)).await;
                        }
                        _ => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                    }
                });
            }
        });

        let pdf_url = Url::parse(&format!("http://{addr}/file.pdf")).expect("pdf url");
        let http = HttpRenderer::new("TestAgent/1.0", 250, NetworkGuard::for_start_url(&pdf_url))
            .expect("client");

        let started = Instant::now();
        let pdf = http.fetch(&pdf_url).await.expect("pdf headers");
        assert_eq!(pdf.status_code, 200);
        assert!(pdf.body.is_empty(), "binary PDF body download should be skipped");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "PDF response should return immediately after headers"
        );

        let tarpit_started = Instant::now();
        let tarpit_url = Url::parse(&format!("http://{addr}/tarpit")).expect("tarpit url");
        let err = http
            .fetch(&tarpit_url)
            .await
            .expect_err("stalled tarpit body must time out");
        assert!(matches!(err, RenderError::Http(_)));
        assert!(
            tarpit_started.elapsed() < Duration::from_secs(2),
            "tarpit must fail within bounded deadline"
        );
    }

    /// Serve `/ok`, and `/to?<url>` as a redirect to `<url>`. Counts requests to `/ok`.
    async fn spawn_redirect_site() -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let ok_hits = Arc::new(AtomicUsize::new(0));
        let hits = Arc::clone(&ok_hits);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let hits = Arc::clone(&hits);
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.split_whitespace().nth(1).unwrap_or("/");
                    let response = match path.strip_prefix("/to?") {
                        Some(target) => format!(
                            "HTTP/1.1 302 Found\r\nLocation: {target}\r\nConnection: close\r\n\r\n"
                        ),
                        None => {
                            hits.fetch_add(1, Ordering::Relaxed);
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\nsecret"
                                .to_owned()
                        }
                    };
                    let _ = sock.write_all(response.as_bytes()).await;
                });
            }
        });
        (port, ok_hits)
    }

    /// Treat the loopback test server as a public site. All other ranges keep their real class.
    fn loopback_is_public(ip: IpAddr) -> bool {
        ip == IpAddr::from([127, 0, 0, 1]) || is_public_ip(ip)
    }

    const TEST_DNS: &[(&str, &str)] = &[
        ("public.test", "127.0.0.1"),
        ("cdn.test", "127.0.0.1"),
        ("rebind.test", "10.0.0.5"),
        ("rebind.test", "127.0.0.2"),
    ];

    #[tokio::test]
    async fn public_start_rejects_redirects_to_private_addresses() {
        let (port, ok_hits) = spawn_redirect_site().await;
        let start = format!("http://public.test:{port}/");
        let guard = NetworkGuard::for_test(&start, TEST_DNS, loopback_is_public);
        let http = HttpRenderer::new("TestAgent/1.0", 5_000, guard).expect("client");

        for target in [
            "http://169.254.169.254/latest/meta-data/".to_owned(),
            "http://10.0.0.1/".to_owned(),
            "http://192.168.1.1/admin".to_owned(),
            "http://100.127.255.252/".to_owned(),
            format!("http://127.0.0.2:{port}/ok"),
            format!("http://localhost:{port}/ok"),
            format!("http://[::1]:{port}/ok"),
            format!("http://[::ffff:127.0.0.2]:{port}/ok"),
            format!("http://rebind.test:{port}/ok"),
            // The second hop is the private one.
            format!("http://cdn.test:{port}/to?http://rebind.test:{port}/ok"),
        ] {
            let url = Url::parse(&format!("{start}to?{target}")).expect("url");
            let err = http.fetch(&url).await.expect_err("page redirect must fail");
            assert!(
                matches!(err, RenderError::BlockedAddress(_)),
                "{target}: {err:?}"
            );
            let err = http
                .fetch_text_outcome(&url)
                .await
                .expect_err("text redirect must fail");
            assert!(
                matches!(err, RenderError::BlockedAddress(_)),
                "{target}: {err:?}"
            );
        }
        assert_eq!(ok_hits.load(Ordering::Relaxed), 0, "no private page was read");
    }

    #[tokio::test]
    async fn public_start_rejects_a_direct_request_to_a_private_address() {
        let guard =
            NetworkGuard::for_test("https://public.test/", TEST_DNS, loopback_is_public);
        let http = HttpRenderer::new("TestAgent/1.0", 2_000, guard).expect("client");
        for raw in ["http://169.254.169.254/sitemap.xml", "http://rebind.test/sitemap.xml"] {
            let url = Url::parse(raw).expect("url");
            let err = http.fetch(&url).await.expect_err("must be blocked");
            assert!(matches!(err, RenderError::BlockedAddress(_)), "{raw}: {err:?}");
        }
    }

    #[tokio::test]
    async fn public_start_still_follows_public_redirects() {
        let (port, ok_hits) = spawn_redirect_site().await;
        let start = format!("http://public.test:{port}/");
        let guard = NetworkGuard::for_test(&start, TEST_DNS, loopback_is_public);
        let http = HttpRenderer::new("TestAgent/1.0", 5_000, guard).expect("client");
        let url = Url::parse(&format!("{start}to?http://cdn.test:{port}/ok")).expect("url");
        let outcome = http.fetch(&url).await.expect("public redirect");
        assert_eq!(outcome.status_code, 200);
        assert_eq!(outcome.final_url.host_str(), Some("cdn.test"));
        assert_eq!(outcome.redirect_chain.len(), 1);
        assert_eq!(ok_hits.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn local_start_may_redirect_to_other_local_addresses() {
        let (port, ok_hits) = spawn_redirect_site().await;
        let start = Url::parse(&format!("http://127.0.0.1:{port}/")).expect("start");
        let http = HttpRenderer::new("TestAgent/1.0", 5_000, NetworkGuard::for_start_url(&start))
            .expect("client");
        let url = Url::parse(&format!("{start}to?http://localhost:{port}/ok")).expect("url");
        let outcome = http.fetch(&url).await.expect("local redirect");
        assert_eq!(outcome.status_code, 200);
        assert_eq!(ok_hits.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn fetch_text_outcome_keeps_the_error_status() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\n\r\n")
                    .await;
            }
        });
        let url = Url::parse(&format!("http://{addr}/robots.txt")).expect("url");
        let http = HttpRenderer::new("TestAgent/1.0", 2_000, NetworkGuard::for_start_url(&url))
            .expect("client");
        let outcome = http.fetch_text_outcome(&url).await.expect("outcome");
        assert_eq!(outcome.status_code, 503);
        assert!(outcome.body.is_none());
        assert!(http.fetch_text(&url).await.expect("text").is_none());
    }
}
