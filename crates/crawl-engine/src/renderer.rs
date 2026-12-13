use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::Client;
use reqwest::redirect::Policy;
use thiserror::Error;
use url::Url;

use crate::types::RedirectHop;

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
    max_redirects: usize,
    max_body_bytes: usize,
}

impl HttpRenderer {
    pub fn new(user_agent: &str, timeout_ms: u64) -> Result<Self, RenderError> {
        let client = Client::builder()
            .user_agent(user_agent)
            .redirect(Policy::none())
            .timeout(Duration::from_millis(timeout_ms))
            .build()
            .map_err(|e| RenderError::Http(e.to_string()))?;
        Ok(Self {
            client,
            max_redirects: 10,
            max_body_bytes: 4 * 1024 * 1024,
        })
    }

    pub async fn fetch_text(&self, url: &Url) -> Result<Option<String>, RenderError> {
        let resp = self
            .client
            .get(url.clone())
            .send()
            .await
            .map_err(|e| RenderError::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let text = resp
            .text()
            .await
            .map_err(|e| RenderError::Http(e.to_string()))?;
        Ok(Some(text))
    }
}

#[async_trait]
impl PageRenderer for HttpRenderer {
    async fn fetch(&self, start_url: &Url) -> Result<FetchOutcome, RenderError> {
        let started = Instant::now();
        let mut current = start_url.clone();
        let mut chain = Vec::new();

        for _ in 0..=self.max_redirects {
            let resp = self
                .client
                .get(current.clone())
                .send()
                .await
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
            {
                chain.push(RedirectHop {
                    url: current.to_string(),
                    status_code: status,
                });
                current = next_url;
                continue;
            }

            let bytes = resp
                .bytes()
                .await
                .map_err(|e| RenderError::Http(e.to_string()))?;
            let body = if bytes.len() > self.max_body_bytes {
                bytes[..self.max_body_bytes].to_vec()
            } else {
                bytes.to_vec()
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
