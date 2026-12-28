pub mod updates;

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use reqwest::Client;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

pub use updates::{
    GITHUB_LATEST_RELEASE_API_URL, GITHUB_RELEASES_WEB_URL, PlatformInstallKind,
    ReleaseCheckOutcome, ReleaseInfo, SemVer, UPDATE_CHECK_INTERVAL_MS,
    check_latest_github_release, is_allowed_release_url, is_newer_version,
};

/// Source identifier matching AnchorGenius Cloud (`content_crawls.source`).
pub const LOCAL_CRAWLER_SOURCE: &str = "local_crawler";

const DEFAULT_OPEN_CRAWL_SUFFIX: &str = "/archive/crawls";
const DEFAULT_MAX_BATCH_PAGES: usize = 50;
const DEFAULT_SYNC_USER_AGENT: &str = concat!(
    "AnchorGeniusCrawl/",
    env!("CARGO_PKG_VERSION"),
    " (+https://anchorgenius.com/crawl)"
);

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("not connected to AnchorGenius cloud")]
    NotAuthenticated,
    #[error("transport error: {0}")]
    Transport(String),
    #[error("server returned HTTP {status}: {body}")]
    HttpStatus { status: u16, body: String },
    #[error("serialization error: {0}")]
    Serialization(String),
}

fn deserialize_string_or_int<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrInt {
        Str(String),
        Int(i64),
        Uint(u64),
    }

    match StringOrInt::deserialize(deserializer)? {
        StringOrInt::Str(s) => Ok(s),
        StringOrInt::Int(v) => Ok(v.to_string()),
        StringOrInt::Uint(v) => Ok(v.to_string()),
    }
}

/// Base64-encode gzipped raw HTML bytes for AnchorGenius Cloud upload.
pub fn encode_gzip_base64(gzip_bytes: &[u8]) -> String {
    BASE64_STANDARD.encode(gzip_bytes)
}

/// Request to open an AnchorGenius Cloud external crawl run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenCrawlRequest {
    pub source: String,
    pub crawler_version: String,
    pub max_pages: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenCrawlResponse {
    #[serde(deserialize_with = "deserialize_string_or_int")]
    pub crawl_id: String,
    pub max_batch_pages: usize,
}

/// One raw page uploaded to AnchorGenius Cloud (`POST .../crawls/{crawl}/pages`).
/// The server parses HTML via `PageDerivation` so every crawl source yields identical findings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawPageUpload {
    pub url: String,
    pub final_url: String,
    pub http_status: Option<u16>,
    pub content_type: Option<String>,
    pub fetched_at_unix_ms: i64,
    pub raw_html_gzip_base64: Option<String>,
    pub raw_html_sha256: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawPageBatchRequest {
    pub pages: Vec<RawPageUpload>,
}

/// Request payload for claiming an org crawl slice (`POST /api/v1/organizations/{org}/crawl-slices/claim`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClaimSliceRequest {
    #[serde(rename = "node_key", alias = "node_id")]
    pub node_id: String,
}

/// Request payload for reporting completion of an org crawl slice (`POST /api/v1/organizations/{org}/crawl-slices/{slice}/complete`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteSliceRequest {
    #[serde(rename = "node_key", alias = "node_id")]
    pub node_id: String,
    #[serde(rename = "pages_done", alias = "pages_crawled")]
    pub pages_crawled: usize,
    #[serde(default)]
    pub pages_failed: usize,
}

/// Coarse org crawl slice lease (`POST /api/v1/organizations/{org}/crawl-slices/claim`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrawlSliceLease {
    #[serde(deserialize_with = "deserialize_string_or_int")]
    pub slice_id: String,
    #[serde(deserialize_with = "deserialize_string_or_int")]
    pub crawl_id: String,
    #[serde(deserialize_with = "deserialize_string_or_int")]
    pub website_id: String,
    pub seed_urls: Vec<String>,
    pub max_rps: f64,
    pub lease_expires_at_unix_ms: i64,
}

/// Reverse-synced cloud intelligence overlaid onto local crawl rows once connected.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UrlCloudOverlay {
    pub url: String,
    pub gsc_clicks_28d: Option<u64>,
    pub gsc_impressions_28d: Option<u64>,
    pub avg_position: Option<f32>,
    pub cannibalizing_with: Option<String>,
    #[serde(default)]
    pub suggested_section_links: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloudConnectionState {
    #[default]
    OfflineOss,
    Connected {
        org_slug: String,
        plan_tier: String,
    },
}

/// Pluggable transport seam for AnchorGenius Cloud ingestion, overlays, and org slices.
#[async_trait]
pub trait SyncTransport: Send + Sync {
    async fn open_crawl(
        &self,
        website_id: &str,
        req: &OpenCrawlRequest,
    ) -> Result<OpenCrawlResponse, SyncError>;

    async fn upload_batch(
        &self,
        website_id: &str,
        crawl_id: &str,
        batch: &RawPageBatchRequest,
    ) -> Result<(), SyncError>;

    async fn finish_crawl(&self, website_id: &str, crawl_id: &str) -> Result<(), SyncError>;

    async fn fetch_overlay(&self, website_id: &str) -> Result<Vec<UrlCloudOverlay>, SyncError>;

    async fn claim_org_slice(
        &self,
        org_slug: &str,
        node_id: &str,
    ) -> Result<Option<CrawlSliceLease>, SyncError>;

    async fn complete_org_slice(
        &self,
        org_slug: &str,
        slice_id: &str,
        req: &CompleteSliceRequest,
    ) -> Result<(), SyncError>;
}

/// Real HTTPS client talking to AnchorGenius Cloud API v1.
#[derive(Clone, Debug)]
pub struct HttpSyncClient {
    client: Client,
    pub base_url: String,
    bearer_token: String,
    pub crawler_version: String,
    open_crawl_path_suffix: String,
}

impl HttpSyncClient {
    pub fn new(
        base_url: impl Into<String>,
        bearer_token: impl Into<String>,
        crawler_version: impl Into<String>,
    ) -> Result<Self, SyncError> {
        let base_url = base_url.into().trim().trim_end_matches('/').to_owned();
        let bearer_token = bearer_token.into().trim().to_owned();
        let crawler_version = crawler_version.into().trim().to_owned();

        if bearer_token.is_empty() {
            return Err(SyncError::NotAuthenticated);
        }

        let ua = if crawler_version.is_empty() {
            DEFAULT_SYNC_USER_AGENT.to_owned()
        } else {
            format!("AnchorGeniusCrawl/{crawler_version} (+https://anchorgenius.com/crawl)")
        };

        let client = Client::builder()
            .user_agent(ua)
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| SyncError::Transport(e.to_string()))?;

        Ok(Self {
            client,
            base_url,
            bearer_token,
            crawler_version,
            open_crawl_path_suffix: DEFAULT_OPEN_CRAWL_SUFFIX.to_owned(),
        })
    }

    /// Override the path suffix appended after `/api/v1/websites/{website_id}` for `open_crawl`
    /// (defaults to `/archive/crawls`, matching AnchorGenius Cloud API v1).
    pub fn with_open_crawl_path_suffix(mut self, suffix: impl Into<String>) -> Self {
        let raw = suffix.into();
        let trimmed = raw.trim();
        self.open_crawl_path_suffix = if trimmed.starts_with('/') {
            trimmed.to_owned()
        } else {
            format!("/{trimmed}")
        };
        self
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.bearer_token)
    }

    async fn post_json<T: Serialize>(&self, url: &str, payload: &T) -> Result<(u16, Vec<u8>), SyncError> {
        let body =
            serde_json::to_vec(payload).map_err(|e| SyncError::Serialization(e.to_string()))?;
        let resp = self
            .client
            .post(url)
            .header(AUTHORIZATION, self.auth_header())
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| SyncError::Transport(e.to_string()))?;

        let status = resp.status().as_u16();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| SyncError::Transport(e.to_string()))?
            .to_vec();
        check_status(status, &bytes)?;
        Ok((status, bytes))
    }

    async fn get_json(&self, url: &str) -> Result<(u16, Vec<u8>), SyncError> {
        let resp = self
            .client
            .get(url)
            .header(AUTHORIZATION, self.auth_header())
            .header(ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| SyncError::Transport(e.to_string()))?;

        let status = resp.status().as_u16();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| SyncError::Transport(e.to_string()))?
            .to_vec();
        check_status(status, &bytes)?;
        Ok((status, bytes))
    }
}

fn check_status(status: u16, body: &[u8]) -> Result<(), SyncError> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    if status == 401 {
        return Err(SyncError::NotAuthenticated);
    }
    Err(SyncError::HttpStatus {
        status,
        body: String::from_utf8_lossy(body).into_owned(),
    })
}

fn parse_open_crawl_response(bytes: &[u8]) -> Result<OpenCrawlResponse, SyncError> {
    let val: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| SyncError::Serialization(e.to_string()))?;
    let obj = val.get("data").filter(|v| v.is_object()).unwrap_or(&val);

    let crawl_id = obj
        .get("crawl_id")
        .or_else(|| obj.get("id"))
        .and_then(|v| match v {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .ok_or_else(|| {
            SyncError::Serialization("open_crawl response missing crawl_id/id".into())
        })?;

    let max_batch_pages = obj
        .get("max_batch_pages")
        .and_then(serde_json::Value::as_u64)
        .map(|n| n as usize)
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_MAX_BATCH_PAGES);

    Ok(OpenCrawlResponse {
        crawl_id,
        max_batch_pages,
    })
}

fn parse_overlay_response(bytes: &[u8]) -> Result<Vec<UrlCloudOverlay>, SyncError> {
    let val: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| SyncError::Serialization(e.to_string()))?;

    let arr_val = if val.is_array() {
        val
    } else if let Some(data) = val.get("data") {
        if data.is_array() {
            data.clone()
        } else if let Some(inner) = data
            .get("items")
            .or_else(|| data.get("overlays"))
            .or_else(|| data.get("urls"))
        {
            inner.clone()
        } else {
            return Err(SyncError::Serialization(
                "overlay response data is not a list".into(),
            ));
        }
    } else if let Some(inner) = val
        .get("items")
        .or_else(|| val.get("overlays"))
        .or_else(|| val.get("urls"))
    {
        inner.clone()
    } else {
        return Err(SyncError::Serialization(
            "overlay response missing array payload".into(),
        ));
    };

    serde_json::from_value(arr_val).map_err(|e| SyncError::Serialization(e.to_string()))
}

fn parse_claim_slice_response(
    status: u16,
    bytes: &[u8],
) -> Result<Option<CrawlSliceLease>, SyncError> {
    if status == 204 || bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let val: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| SyncError::Serialization(e.to_string()))?;
    if val.is_null() {
        return Ok(None);
    }
    let unwrapped = if let Some(data) = val.get("data") {
        data
    } else if let Some(slice) = val.get("slice") {
        slice
    } else {
        &val
    };
    if unwrapped.is_null() {
        return Ok(None);
    }
    let lease: CrawlSliceLease = serde_json::from_value(unwrapped.clone())
        .map_err(|e| SyncError::Serialization(e.to_string()))?;
    Ok(Some(lease))
}

#[async_trait]
impl SyncTransport for HttpSyncClient {
    async fn open_crawl(
        &self,
        website_id: &str,
        req: &OpenCrawlRequest,
    ) -> Result<OpenCrawlResponse, SyncError> {
        let url = format!(
            "{}/api/v1/websites/{website_id}{}",
            self.base_url, self.open_crawl_path_suffix
        );
        let effective = OpenCrawlRequest {
            source: if req.source.is_empty() {
                LOCAL_CRAWLER_SOURCE.to_owned()
            } else {
                req.source.clone()
            },
            crawler_version: if req.crawler_version.is_empty() {
                self.crawler_version.clone()
            } else {
                req.crawler_version.clone()
            },
            max_pages: req.max_pages,
        };
        let (_, bytes) = self.post_json(&url, &effective).await?;
        parse_open_crawl_response(&bytes)
    }

    async fn upload_batch(
        &self,
        website_id: &str,
        crawl_id: &str,
        batch: &RawPageBatchRequest,
    ) -> Result<(), SyncError> {
        let url = format!(
            "{}/api/v1/websites/{website_id}/archive/crawls/{crawl_id}/pages",
            self.base_url
        );
        self.post_json(&url, batch).await?;
        Ok(())
    }

    async fn finish_crawl(&self, website_id: &str, crawl_id: &str) -> Result<(), SyncError> {
        let url = format!(
            "{}/api/v1/websites/{website_id}/archive/crawls/{crawl_id}/finish",
            self.base_url
        );
        self.post_json(&url, &serde_json::json!({})).await?;
        Ok(())
    }

    async fn fetch_overlay(&self, website_id: &str) -> Result<Vec<UrlCloudOverlay>, SyncError> {
        let url = format!(
            "{}/api/v1/websites/{website_id}/archive/crawl-overlay",
            self.base_url
        );
        let (_, bytes) = self.get_json(&url).await?;
        parse_overlay_response(&bytes)
    }

    async fn claim_org_slice(
        &self,
        org_slug: &str,
        node_id: &str,
    ) -> Result<Option<CrawlSliceLease>, SyncError> {
        let url = format!(
            "{}/api/v1/organizations/{org_slug}/crawl-slices/claim",
            self.base_url
        );
        let req = ClaimSliceRequest {
            node_id: node_id.to_owned(),
        };
        let (status, bytes) = self.post_json(&url, &req).await?;
        parse_claim_slice_response(status, &bytes)
    }

    async fn complete_org_slice(
        &self,
        org_slug: &str,
        slice_id: &str,
        req: &CompleteSliceRequest,
    ) -> Result<(), SyncError> {
        let url = format!(
            "{}/api/v1/organizations/{org_slug}/crawl-slices/{slice_id}/complete",
            self.base_url
        );
        self.post_json(&url, req).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[derive(Default)]
    struct MockServerState {
        opened: Vec<OpenCrawlRequest>,
        uploaded_pages: Vec<RawPageUpload>,
        finished_crawls: Vec<String>,
        completed_slices: Vec<(String, CompleteSliceRequest)>,
        claim_calls: usize,
    }

    async fn read_http_request(sock: &mut tokio::net::TcpStream) -> (String, String, String, Vec<u8>) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        let header_end;
        loop {
            let n = sock.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                header_end = buf.len();
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = pos + 4;
                break;
            }
        }

        let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut lines = header_text.lines();
        let first = lines.next().unwrap_or("");
        let mut parts = first.split_whitespace();
        let method = parts.next().unwrap_or("").to_owned();
        let path = parts.next().unwrap_or("").to_owned();

        let mut content_length = 0usize;
        let mut auth = String::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                } else if k.eq_ignore_ascii_case("authorization") {
                    auth = v.trim().to_owned();
                }
            }
        }

        let mut body = buf[header_end..].to_vec();
        while body.len() < content_length {
            let n = sock.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(content_length);

        (method, path, auth, body)
    }

    async fn spawn_mock_cloud() -> (String, Arc<Mutex<MockServerState>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let state = Arc::new(Mutex::new(MockServerState::default()));
        let state_ref = Arc::clone(&state);

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let state = Arc::clone(&state_ref);
                tokio::spawn(async move {
                    let (method, path, auth, body) = read_http_request(&mut sock).await;
                    if auth != "Bearer test-secret" {
                        let resp = "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"error\":\"unauthenticated\"}";
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }

                    let (status_line, resp_body) = match (method.as_str(), path.as_str()) {
                        ("POST", "/api/v1/websites/42/archive/crawls") => {
                            let req: OpenCrawlRequest =
                                serde_json::from_slice(&body).expect("open req");
                            state.lock().expect("lock").opened.push(req);
                            (
                                "201 Created",
                                r#"{"data":{"crawl_id":"crawl-99","max_batch_pages":25}}"#.to_owned(),
                            )
                        }
                        ("POST", "/api/v1/websites/42/archive/crawls/crawl-99/pages") => {
                            let req: RawPageBatchRequest =
                                serde_json::from_slice(&body).expect("batch req");
                            state.lock().expect("lock").uploaded_pages.extend(req.pages);
                            ("200 OK", r#"{"accepted":1}"#.to_owned())
                        }
                        ("POST", "/api/v1/websites/42/archive/crawls/crawl-99/finish") => {
                            state
                                .lock()
                                .expect("lock")
                                .finished_crawls
                                .push("crawl-99".into());
                            ("200 OK", r#"{"status":"completed"}"#.to_owned())
                        }
                        ("GET", "/api/v1/websites/42/archive/crawl-overlay") => (
                            "200 OK",
                            r#"{"data":{"website_id":42,"days":28,"total":1,"items":[{"url":"https://example.test/","gsc_clicks_28d":310,"gsc_impressions_28d":9200,"avg_position":4.2,"cannibalizing_with":null,"suggested_section_links":3}]}}"#
                                .to_owned(),
                        ),
                        ("POST", "/api/v1/organizations/acme/crawl-slices/claim") => {
                            let mut guard = state.lock().expect("lock");
                            guard.claim_calls += 1;
                            if guard.claim_calls == 1 {
                                (
                                    "200 OK",
                                    r#"{"data":{"slice_id":"slice-7","crawl_id":"crawl-99","website_id":"42","seed_urls":["https://example.test/a","https://example.test/b"],"max_rps":4.0,"lease_expires_at_unix_ms":1900000000000}}"#
                                        .to_owned(),
                                )
                            } else {
                                ("204 No Content", String::new())
                            }
                        }
                        ("POST", "/api/v1/organizations/acme/crawl-slices/slice-7/complete") => {
                            let req: CompleteSliceRequest =
                                serde_json::from_slice(&body).expect("complete req");
                            state
                                .lock()
                                .expect("lock")
                                .completed_slices
                                .push(("slice-7".into(), req));
                            ("200 OK", r#"{"status":"completed"}"#.to_owned())
                        }
                        _ => ("404 Not Found", r#"{"error":"not_found"}"#.to_owned()),
                    };

                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), state)
    }

    #[test]
    fn encodes_gzip_bytes_as_standard_base64() {
        let encoded = encode_gzip_base64(&[0x1f, 0x8b, 0x08, 0x00]);
        assert_eq!(encoded, "H4sIAA==");
    }

    #[tokio::test]
    async fn http_sync_client_executes_cloud_sync_overlay_and_slice_protocol() {
        let (base_url, state) = spawn_mock_cloud().await;
        let client = HttpSyncClient::new(&base_url, "test-secret", "0.1.0").expect("client");

        let opened = client
            .open_crawl(
                "42",
                &OpenCrawlRequest {
                    source: LOCAL_CRAWLER_SOURCE.into(),
                    crawler_version: "0.1.0".into(),
                    max_pages: 100,
                },
            )
            .await
            .expect("open");
        assert_eq!(opened.crawl_id, "crawl-99");
        assert_eq!(opened.max_batch_pages, 25);

        client
            .upload_batch(
                "42",
                &opened.crawl_id,
                &RawPageBatchRequest {
                    pages: vec![RawPageUpload {
                        url: "https://example.test/".into(),
                        final_url: "https://example.test/".into(),
                        http_status: Some(200),
                        content_type: Some("text/html".into()),
                        fetched_at_unix_ms: 1_765_618_000_000,
                        raw_html_gzip_base64: Some(encode_gzip_base64(&[0x1f, 0x8b, 0x08])),
                        raw_html_sha256: Some("abc".into()),
                    }],
                },
            )
            .await
            .expect("upload");

        client
            .finish_crawl("42", &opened.crawl_id)
            .await
            .expect("finish");

        let overlays = client.fetch_overlay("42").await.expect("overlay");
        assert_eq!(overlays.len(), 1);
        assert_eq!(overlays[0].gsc_clicks_28d, Some(310));
        assert_eq!(overlays[0].suggested_section_links, 3);

        let lease = client
            .claim_org_slice("acme", "worker-1")
            .await
            .expect("claim 1")
            .expect("some lease");
        assert_eq!(lease.slice_id, "slice-7");
        assert_eq!(lease.seed_urls.len(), 2);

        client
            .complete_org_slice(
                "acme",
                &lease.slice_id,
                &CompleteSliceRequest {
                    node_id: "worker-1".into(),
                    pages_crawled: 2,
                    pages_failed: 0,
                },
            )
            .await
            .expect("complete");

        let empty_claim = client
            .claim_org_slice("acme", "worker-1")
            .await
            .expect("claim 2");
        assert!(empty_claim.is_none());

        let guard = state.lock().expect("lock");
        assert_eq!(guard.opened.len(), 1);
        assert_eq!(guard.opened[0].source, LOCAL_CRAWLER_SOURCE);
        assert_eq!(guard.uploaded_pages.len(), 1);
        assert_eq!(guard.finished_crawls, vec!["crawl-99"]);
        assert_eq!(guard.completed_slices.len(), 1);
        assert_eq!(guard.completed_slices[0].1.pages_crawled, 2);
    }

    #[tokio::test]
    async fn http_sync_client_maps_401_to_not_authenticated() {
        let (base_url, _) = spawn_mock_cloud().await;
        let client = HttpSyncClient::new(&base_url, "wrong-token", "0.1.0").expect("client");

        let err = client.fetch_overlay("42").await.expect_err("must fail 401");
        assert!(matches!(err, SyncError::NotAuthenticated));
    }

    #[test]
    fn parses_laravel_numeric_ids_and_flat_or_wrapped_envelopes() {
        let opened = parse_open_crawl_response(br#"{"data":{"id":77}}"#).expect("open");
        assert_eq!(opened.crawl_id, "77");
        assert_eq!(opened.max_batch_pages, 50);

        let overlays = parse_overlay_response(
            br#"[{"url":"https://a.test/","gsc_clicks_28d":12,"gsc_impressions_28d":100,"avg_position":6.5,"cannibalizing_with":null,"suggested_section_links":2}]"#,
        )
        .expect("flat overlays");
        assert_eq!(overlays.len(), 1);
        assert_eq!(overlays[0].gsc_clicks_28d, Some(12));

        let lease = parse_claim_slice_response(
            200,
            br#"{"slice":{"slice_id":9,"crawl_id":77,"website_id":42,"seed_urls":["https://a.test/"],"max_rps":2.5,"lease_expires_at_unix_ms":1900000000000}}"#,
        )
        .expect("lease")
        .expect("some");
        assert_eq!(lease.slice_id, "9");
        assert_eq!(lease.crawl_id, "77");
        assert_eq!(lease.website_id, "42");

        let none_lease = parse_claim_slice_response(200, br#"{"data":null}"#).expect("null data");
        assert!(none_lease.is_none());
        assert!(
            DEFAULT_SYNC_USER_AGENT
                .contains(concat!("AnchorGeniusCrawl/", env!("CARGO_PKG_VERSION")))
        );
    }
}
