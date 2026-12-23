use std::collections::HashSet;
use std::error::Error as _;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use url::{Host, Url};

use crate::net_guard::{NetworkGuard, find_blocked_address};

pub const DEFAULT_PROBE_USER_AGENT: &str = concat!(
    "AnchorGeniusCrawl/",
    env!("CARGO_PKG_VERSION"),
    " (+https://anchorgenius.com/crawl)"
);
const PROBE_CONNECT_TIMEOUT_SECS: u64 = 4;
const PROBE_TIMEOUT_SECS: u64 = 6;
const PROBE_URL_MAX_TOTAL_SECS: u64 = 12;
const PROBE_BATCH_DEFAULT_TIMEOUT_SECS: u64 = 25;
const MAX_REDIRECT_HOPS: u8 = 6;

/// Outcome of a lightweight redirect-aware HTTP `HEAD` (with `GET` fallback) probe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkProbeResult {
    pub url: String,
    pub status_code: u16,
    pub initial_status_code: Option<u16>,
    pub redirect_hops: u8,
    pub final_url: Option<String>,
    pub error_message: Option<String>,
    pub checked_at_unix_ms: i64,
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn concise_reqwest_error(err: &reqwest::Error) -> String {
    if let Some(blocked) = find_blocked_address(err) {
        return blocked.to_string();
    }
    if err.is_timeout() {
        return "Request timed out".to_owned();
    }
    let mut deepest = err.to_string();
    let mut source = err.source();
    while let Some(src) = source {
        let text = src.to_string();
        if !text.trim().is_empty() {
            deepest = text;
        }
        source = src.source();
    }
    let cleaned = if err.is_connect() && !deepest.to_ascii_lowercase().contains("connect") {
        format!("Connection failed: {deepest}")
    } else {
        deepest
    };
    const MAX_LEN: usize = 180;
    if cleaned.len() > MAX_LEN {
        let mut end = MAX_LEN;
        while !cleaned.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}...", &cleaned[..end])
    } else {
        cleaned
    }
}

/// HTTP client for link probes, limited to the addresses the crawl may reach.
#[derive(Clone)]
pub struct ProbeClient {
    client: Client,
    guard: NetworkGuard,
}

/// Build an async HTTP client configured for polite manual-redirect link probing.
pub fn build_probe_client(
    user_agent: &str,
    guard: NetworkGuard,
) -> Result<ProbeClient, reqwest::Error> {
    let ua = if user_agent.trim().is_empty() {
        DEFAULT_PROBE_USER_AGENT
    } else {
        user_agent.trim()
    };
    let client = Client::builder()
        .user_agent(ua)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(PROBE_CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(PROBE_TIMEOUT_SECS))
        .dns_resolver(guard.resolver())
        .build()?;
    Ok(ProbeClient { client, guard })
}

/// Return true if `raw` is an HTTP(S) URL pointing at localhost or a loopback IP.
pub fn is_loopback_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    match parsed.host() {
        Some(Host::Domain(domain)) => {
            let lower = domain.to_ascii_lowercase();
            lower == "localhost" || lower.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Probe a single URL using `HEAD` (falling back to header-only `GET` on 403/405/501)
/// and trace up to 6 manual redirect hops within a strict overall per-URL deadline.
pub async fn probe_url_status(client: &ProbeClient, url: &str) -> LinkProbeResult {
    match tokio::time::timeout(
        Duration::from_secs(PROBE_URL_MAX_TOTAL_SECS),
        probe_url_status_inner(client, url),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => LinkProbeResult {
            url: url.to_owned(),
            status_code: 0,
            initial_status_code: None,
            redirect_hops: 0,
            final_url: None,
            error_message: Some("Request timed out".to_owned()),
            checked_at_unix_ms: now_unix_ms(),
        },
    }
}

async fn probe_url_status_inner(probe: &ProbeClient, url: &str) -> LinkProbeResult {
    let client = &probe.client;
    let original_trimmed = url.trim();
    let parsed = match Url::parse(original_trimmed) {
        Ok(u) => u,
        Err(err) => {
            return LinkProbeResult {
                url: url.to_owned(),
                status_code: 0,
                initial_status_code: None,
                redirect_hops: 0,
                final_url: None,
                error_message: Some(format!("Invalid URL: {err}")),
                checked_at_unix_ms: now_unix_ms(),
            };
        }
    };

    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return LinkProbeResult {
            url: url.to_owned(),
            status_code: 0,
            initial_status_code: None,
            redirect_hops: 0,
            final_url: None,
            error_message: Some(format!("Unsupported URL scheme: {}", parsed.scheme())),
            checked_at_unix_ms: now_unix_ms(),
        };
    }

    let mut current = parsed;
    let mut initial_status_code: Option<u16> = None;
    let mut redirect_hops: u8 = 0;

    for hop in 0..=MAX_REDIRECT_HOPS {
        if let Err(blocked) = probe.guard.check_url(&current).await {
            return LinkProbeResult {
                url: url.to_owned(),
                status_code: 0,
                initial_status_code,
                redirect_hops,
                final_url: (redirect_hops > 0).then(|| current.to_string()),
                error_message: Some(blocked.to_string()),
                checked_at_unix_ms: now_unix_ms(),
            };
        }
        let resp = match client.head(current.clone()).send().await {
            Ok(r) => r,
            Err(err) => {
                let final_url = (redirect_hops > 0 && current.as_str() != original_trimmed)
                    .then(|| current.to_string());
                return LinkProbeResult {
                    url: url.to_owned(),
                    status_code: 0,
                    initial_status_code,
                    redirect_hops,
                    final_url,
                    error_message: Some(concise_reqwest_error(&err)),
                    checked_at_unix_ms: now_unix_ms(),
                };
            }
        };

        let mut resp = resp;
        let mut status = resp.status().as_u16();

        if matches!(status, 403 | 405 | 501) {
            drop(resp);
            match client.get(current.clone()).send().await {
                Ok(get_resp) => {
                    status = get_resp.status().as_u16();
                    resp = get_resp;
                }
                Err(err) => {
                    let final_url = (redirect_hops > 0 && current.as_str() != original_trimmed)
                        .then(|| current.to_string());
                    return LinkProbeResult {
                        url: url.to_owned(),
                        status_code: 0,
                        initial_status_code,
                        redirect_hops,
                        final_url,
                        error_message: Some(concise_reqwest_error(&err)),
                        checked_at_unix_ms: now_unix_ms(),
                    };
                }
            }
        }

        if is_redirect_status(status)
            && let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            && let Ok(next_url) = current.join(loc)
            && (next_url.scheme() == "http" || next_url.scheme() == "https")
        {
            drop(resp);
            initial_status_code.get_or_insert(status);
            if hop == MAX_REDIRECT_HOPS {
                let final_url = (redirect_hops > 0 && current.as_str() != original_trimmed)
                    .then(|| current.to_string());
                return LinkProbeResult {
                    url: url.to_owned(),
                    status_code: 0,
                    initial_status_code,
                    redirect_hops,
                    final_url,
                    error_message: Some(format!(
                        "Too many redirects (exceeded {MAX_REDIRECT_HOPS} hops)"
                    )),
                    checked_at_unix_ms: now_unix_ms(),
                };
            }
            redirect_hops = redirect_hops.saturating_add(1);
            current = next_url;
            continue;
        }

        // Drop response immediately without buffering any body bytes.
        drop(resp);
        let final_url = (redirect_hops > 0 && current.as_str() != original_trimmed)
            .then(|| current.to_string());
        return LinkProbeResult {
            url: url.to_owned(),
            status_code: status,
            initial_status_code,
            redirect_hops,
            final_url,
            error_message: None,
            checked_at_unix_ms: now_unix_ms(),
        };
    }

    let final_url = (redirect_hops > 0 && current.as_str() != original_trimmed)
        .then(|| current.to_string());
    LinkProbeResult {
        url: url.to_owned(),
        status_code: 0,
        initial_status_code,
        redirect_hops,
        final_url,
        error_message: Some(format!(
            "Too many redirects (exceeded {MAX_REDIRECT_HOPS} hops)"
        )),
        checked_at_unix_ms: now_unix_ms(),
    }
}

/// Probe a deduplicated batch of URLs with bounded concurrency (`max_concurrency.clamp(1, 8)`)
/// and a default overall wall-clock budget so stalled hosts cannot block crawl completion.
///
/// Uses a `JoinSet` so dropping the returned future (e.g. via `tokio::select!` cancellation)
/// immediately aborts all in-flight probe tasks.
pub async fn probe_urls_batch(
    urls: Vec<String>,
    max_concurrency: usize,
    user_agent: &str,
    guard: NetworkGuard,
) -> Vec<LinkProbeResult> {
    probe_urls_batch_with_timeout(
        urls,
        max_concurrency,
        user_agent,
        guard,
        Duration::from_secs(PROBE_BATCH_DEFAULT_TIMEOUT_SECS),
    )
    .await
}

/// Probe a deduplicated batch of URLs with bounded concurrency and an explicit overall wall-clock
/// timeout. Any probes still in flight when `overall_timeout` elapses are aborted cleanly and all
/// results collected so far are returned in original input order.
pub async fn probe_urls_batch_with_timeout(
    urls: Vec<String>,
    max_concurrency: usize,
    user_agent: &str,
    guard: NetworkGuard,
    overall_timeout: Duration,
) -> Vec<LinkProbeResult> {
    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for raw in urls {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let owned = trimmed.to_owned();
        if seen.insert(owned.clone()) {
            deduped.push(owned);
        }
    }

    if deduped.is_empty() {
        return Vec::new();
    }

    let client = match build_probe_client(user_agent, guard) {
        Ok(c) => c,
        Err(err) => {
            let msg = format!("Failed to build HTTP probe client: {err}");
            let ts = now_unix_ms();
            return deduped
                .into_iter()
                .map(|url| LinkProbeResult {
                    url,
                    status_code: 0,
                    initial_status_code: None,
                    redirect_hops: 0,
                    final_url: None,
                    error_message: Some(msg.clone()),
                    checked_at_unix_ms: ts,
                })
                .collect();
        }
    };

    let sem = Arc::new(Semaphore::new(max_concurrency.clamp(1, 8)));
    let total = deduped.len();
    let mut tasks = JoinSet::new();

    for (idx, url) in deduped.into_iter().enumerate() {
        let sem = Arc::clone(&sem);
        let client = client.clone();
        tasks.spawn(async move {
            let _permit = sem.acquire_owned().await;
            let result = probe_url_status(&client, &url).await;
            (idx, result)
        });
    }

    let deadline = tokio::time::Instant::now() + overall_timeout;
    let mut indexed = Vec::with_capacity(total);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            tasks.abort_all();
            break;
        }
        match tokio::time::timeout(remaining, tasks.join_next()).await {
            Ok(Some(Ok(pair))) => indexed.push(pair),
            Ok(Some(Err(_))) => {}
            Ok(None) => break,
            Err(_) => {
                tasks.abort_all();
                break;
            }
        }
    }

    indexed.sort_by_key(|(idx, _)| *idx);
    indexed.into_iter().map(|(_, res)| res).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    async fn spawn_probe_fixture() -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let head_hits = Arc::new(AtomicUsize::new(0));
        let get_hits = Arc::new(AtomicUsize::new(0));
        let head_counter = Arc::clone(&head_hits);
        let get_counter = Arc::clone(&get_hits);

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let head_counter = Arc::clone(&head_counter);
                let get_counter = Arc::clone(&get_counter);
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");

                    if method == "HEAD" {
                        head_counter.fetch_add(1, Ordering::Relaxed);
                    } else if method == "GET" {
                        get_counter.fetch_add(1, Ordering::Relaxed);
                    }

                    let response = match (method, path) {
                        ("HEAD", "/ok") => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n"
                        }
                        (_, "/redir-1") => {
                            "HTTP/1.1 301 Moved Permanently\r\nLocation: /ok\r\nConnection: close\r\n\r\n"
                        }
                        (_, "/chain-start") => {
                            "HTTP/1.1 302 Found\r\nLocation: /chain-mid\r\nConnection: close\r\n\r\n"
                        }
                        (_, "/chain-mid") => {
                            "HTTP/1.1 301 Moved Permanently\r\nLocation: /missing-target\r\nConnection: close\r\n\r\n"
                        }
                        (_, "/missing-target") => {
                            "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n"
                        }
                        ("HEAD", "/no-head") => {
                            "HTTP/1.1 405 Method Not Allowed\r\nAllow: GET\r\nConnection: close\r\n\r\n"
                        }
                        ("GET", "/no-head") => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<html><body>Fallback OK</body></html>"
                        }
                        (_, "/loop") => {
                            "HTTP/1.1 302 Found\r\nLocation: /loop\r\nConnection: close\r\n\r\n"
                        }
                        _ => "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n",
                    };
                    let _ = sock.write_all(response.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), head_hits, get_hits)
    }

    fn local_guard(origin: &str) -> NetworkGuard {
        NetworkGuard::for_start_url(&Url::parse(origin).expect("origin"))
    }

    fn local_client(origin: &str) -> ProbeClient {
        build_probe_client(DEFAULT_PROBE_USER_AGENT, local_guard(origin)).expect("client")
    }

    #[tokio::test]
    async fn public_crawl_never_probes_private_link_targets() {
        let (origin, head_hits, get_hits) = spawn_probe_fixture().await;
        let results = probe_urls_batch(
            vec![format!("{origin}/ok"), "http://rebind.test/ok".to_owned()],
            4,
            DEFAULT_PROBE_USER_AGENT,
            NetworkGuard::for_test(
                "https://public.test/",
                &[("public.test", "8.8.8.8"), ("rebind.test", "127.0.0.1")],
                crate::net_guard::is_public_ip,
            ),
        )
        .await;
        assert_eq!(results.len(), 2);
        for res in &results {
            assert_eq!(res.status_code, 0);
            let message = res.error_message.as_deref().unwrap_or_default();
            assert!(message.contains("private or local address"), "{message}");
        }
        assert_eq!(head_hits.load(Ordering::Relaxed), 0);
        assert_eq!(get_hits.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn probes_direct_200_via_head() {
        let (origin, head_hits, get_hits) = spawn_probe_fixture().await;
        let client = local_client(&origin);
        let url = format!("{origin}/ok");

        let res = probe_url_status(&client, &url).await;
        assert_eq!(res.url, url);
        assert_eq!(res.status_code, 200);
        assert_eq!(res.initial_status_code, None);
        assert_eq!(res.redirect_hops, 0);
        assert_eq!(res.final_url, None);
        assert_eq!(res.error_message, None);
        assert!(res.checked_at_unix_ms > 0);
        assert_eq!(head_hits.load(Ordering::Relaxed), 1);
        assert_eq!(get_hits.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn probes_single_301_to_200_redirect_chain() {
        let (origin, _, _) = spawn_probe_fixture().await;
        let client = local_client(&origin);
        let url = format!("{origin}/redir-1");

        let res = probe_url_status(&client, &url).await;
        assert_eq!(res.url, url);
        assert_eq!(res.status_code, 200);
        assert_eq!(res.initial_status_code, Some(301));
        assert_eq!(res.redirect_hops, 1);
        assert_eq!(res.final_url.as_deref(), Some(format!("{origin}/ok").as_str()));
        assert_eq!(res.error_message, None);
    }

    #[tokio::test]
    async fn probes_multi_hop_302_to_301_to_404_broken_target() {
        let (origin, _, _) = spawn_probe_fixture().await;
        let client = local_client(&origin);
        let url = format!("{origin}/chain-start");

        let res = probe_url_status(&client, &url).await;
        assert_eq!(res.status_code, 404);
        assert_eq!(res.initial_status_code, Some(302));
        assert_eq!(res.redirect_hops, 2);
        assert_eq!(
            res.final_url.as_deref(),
            Some(format!("{origin}/missing-target").as_str())
        );
        assert_eq!(res.error_message, None);
    }

    #[tokio::test]
    async fn falls_back_to_get_when_head_returns_405() {
        let (origin, head_hits, get_hits) = spawn_probe_fixture().await;
        let client = local_client(&origin);
        let url = format!("{origin}/no-head");

        let res = probe_url_status(&client, &url).await;
        assert_eq!(res.status_code, 200);
        assert_eq!(res.initial_status_code, None);
        assert_eq!(res.redirect_hops, 0);
        assert_eq!(res.final_url, None);
        assert_eq!(res.error_message, None);
        assert_eq!(head_hits.load(Ordering::Relaxed), 1);
        assert_eq!(get_hits.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn unreachable_port_returns_zero_status_and_error_message() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        drop(listener);

        let client = local_client(&format!("http://{addr}"));
        let url = format!("http://{addr}/down");

        let res = probe_url_status(&client, &url).await;
        assert_eq!(res.url, url);
        assert_eq!(res.status_code, 0);
        assert_eq!(res.initial_status_code, None);
        assert_eq!(res.redirect_hops, 0);
        assert!(
            res.error_message.as_deref().is_some_and(|m| !m.is_empty()),
            "expected concise error message, got {:?}",
            res.error_message
        );
    }

    #[tokio::test]
    async fn batch_deduplicates_preserves_order_and_stops_redirect_loops() {
        let (origin, _, _) = spawn_probe_fixture().await;
        let ok = format!("{origin}/ok");
        let redir = format!("{origin}/redir-1");
        let looped = format!("{origin}/loop");
        let bad = "not-a-valid-url".to_owned();

        let results = probe_urls_batch(
            vec![
                ok.clone(),
                redir.clone(),
                ok.clone(),
                looped.clone(),
                bad.clone(),
            ],
            4,
            DEFAULT_PROBE_USER_AGENT,
            local_guard(&origin),
        )
        .await;

        assert_eq!(results.len(), 4);
        assert_eq!(results[0].url, ok);
        assert_eq!(results[0].status_code, 200);
        assert_eq!(results[1].url, redir);
        assert_eq!(results[1].initial_status_code, Some(301));
        assert_eq!(results[1].status_code, 200);
        assert_eq!(results[2].url, looped);
        assert_eq!(results[2].status_code, 0);
        assert_eq!(results[2].initial_status_code, Some(302));
        assert_eq!(results[2].redirect_hops, MAX_REDIRECT_HOPS);
        assert!(results[2].error_message.is_some());
        assert_eq!(results[3].url, bad);
        assert_eq!(results[3].status_code, 0);
        assert!(results[3].error_message.is_some());
    }

    #[tokio::test]
    async fn batch_overall_timeout_aborts_tarpit_and_returns_completed_results() {
        let (ok_origin, _, _) = spawn_probe_fixture().await;
        let tarpit_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let tarpit_addr = tarpit_listener.local_addr().expect("addr");
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = tarpit_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    // Hold TCP socket open silently without sending any HTTP response.
                    let _keep = sock;
                    tokio::time::sleep(Duration::from_secs(30)).await;
                });
            }
        });

        let ok_url = format!("{ok_origin}/ok");
        let stall_url = format!("http://{tarpit_addr}/stall");
        let started = tokio::time::Instant::now();
        let results = probe_urls_batch_with_timeout(
            vec![ok_url.clone(), stall_url],
            4,
            DEFAULT_PROBE_USER_AGENT,
            local_guard(&ok_origin),
            Duration::from_millis(350),
        )
        .await;

        assert!(
            started.elapsed() < Duration::from_secs(2),
            "batch timeout must abort stalled tarpit quickly"
        );
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].url, ok_url);
        assert_eq!(results[0].status_code, 200);
    }
}
