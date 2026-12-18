use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::Client;
use reqwest::redirect::Policy;
use thiserror::Error;
use url::Url;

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
    pub fn new(user_agent: &str, timeout_ms: u64) -> Result<Self, RenderError> {
        let effective_timeout_ms = timeout_ms.max(100);
        let connect_timeout_ms = effective_timeout_ms.min(MAX_CONNECT_TIMEOUT_MS);
        let client = Client::builder()
            .user_agent(user_agent)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_millis(connect_timeout_ms))
            .timeout(Duration::from_millis(effective_timeout_ms))
            .build()
            .map_err(|e| RenderError::Http(e.to_string()))?;
        Ok(Self {
            client,
            timeout_ms: effective_timeout_ms,
            max_redirects: 10,
            max_body_bytes: 4 * 1024 * 1024,
        })
    }

    /// Fetch a plain-text resource (such as `robots.txt`), following up to 5 HTTP redirects
    /// with bounded body size and overall deadline, returning both body text and final resolved URL.
    pub async fn fetch_text_with_final_url(
        &self,
        url: &Url,
    ) -> Result<Option<(String, Url)>, RenderError> {
        let mut current = url.clone();
        let deadline = Instant::now() + Duration::from_millis(self.timeout_ms);

        for _ in 0..=MAX_TEXT_REDIRECTS {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(RenderError::Http("request timed out".into()));
            }
            let resp = tokio::time::timeout(remaining, self.client.get(current.clone()).send())
                .await
                .map_err(|_| RenderError::Http("request timed out".into()))?
                .map_err(|e| RenderError::Http(e.to_string()))?;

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

            if !resp.status().is_success() {
                return Ok(None);
            }

            let bytes = read_bounded_body(resp, MAX_TEXT_BODY_BYTES, deadline).await?;
            return Ok(Some((String::from_utf8_lossy(&bytes).into_owned(), current)));
        }

        Ok(None)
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

            let resp = tokio::time::timeout(remaining, self.client.get(current.clone()).send())
                .await
                .map_err(|_| RenderError::Http("request timed out".into()))?
                .map_err(|e| RenderError::Http(e.to_string()))?;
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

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

        let http = HttpRenderer::new("TestAgent/1.0", 2_000).expect("client");
        let url = Url::parse(&format!("http://{addr}/robots.txt")).expect("url");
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

        let http = HttpRenderer::new("TestAgent/1.0", 250).expect("client");

        let started = Instant::now();
        let pdf_url = Url::parse(&format!("http://{addr}/file.pdf")).expect("pdf url");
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
}
