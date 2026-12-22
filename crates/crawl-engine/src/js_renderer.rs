use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use tokio::process::Command;
use tokio::time::timeout;
use url::Url;

use crate::renderer::{FetchOutcome, HttpRenderer, PageRenderer, RenderError};

/// Environment variable overriding Chrome or Chromium binary discovery.
pub const CHROME_BIN_ENV: &str = "ANCHORGENIUS_CHROME_BIN";

#[cfg(not(windows))]
const PATH_CANDIDATES: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
];

#[cfg(windows)]
const PATH_CANDIDATES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "chromium.exe",
    "google-chrome.exe",
    "chromium",
];

#[cfg(not(windows))]
const MACOS_CHROME_PATHS: &[&str] = &[
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
];

const DEFAULT_VIRTUAL_TIME_BUDGET_MS: u64 = 3_500;
const MIN_RENDER_TIMEOUT_MS: u64 = 8_000;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Locate a local Chrome, Chromium, or Edge binary for headless DOM rendering.
///
/// Checks `ANCHORGENIUS_CHROME_BIN` first, then probes standard binary names on `PATH`,
/// then checks standard macOS or Windows application install paths.
pub fn detect_chrome_binary() -> Option<PathBuf> {
    let env_override = env::var_os(CHROME_BIN_ENV);
    let path_env = env::var_os("PATH");
    let mut owned_extra: Vec<PathBuf> = Vec::new();
    #[cfg(not(windows))]
    {
        owned_extra.extend(MACOS_CHROME_PATHS.iter().map(PathBuf::from));
    }
    #[cfg(windows)]
    {
        let pf = env::var_os("PROGRAMFILES");
        let pf86 = env::var_os("PROGRAMFILES(X86)");
        let local = env::var_os("LOCALAPPDATA");
        owned_extra.extend(windows_chrome_candidates(
            pf.as_deref(),
            pf86.as_deref(),
            local.as_deref(),
        ));
    }
    let extra_refs: Vec<&Path> = owned_extra.iter().map(PathBuf::as_path).collect();
    detect_chrome_binary_with(env_override.as_deref(), path_env.as_deref(), &extra_refs)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_chrome_candidates(
    program_files: Option<&OsStr>,
    program_files_x86: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let bases = [program_files, program_files_x86, local_app_data];
    for base in bases.into_iter().flatten() {
        if base.is_empty() {
            continue;
        }
        out.push(
            PathBuf::from(base)
                .join("Google")
                .join("Chrome")
                .join("Application")
                .join("chrome.exe"),
        );
    }
    for base in [program_files_x86, program_files, local_app_data]
        .into_iter()
        .flatten()
    {
        if base.is_empty() {
            continue;
        }
        out.push(
            PathBuf::from(base)
                .join("Microsoft")
                .join("Edge")
                .join("Application")
                .join("msedge.exe"),
        );
    }
    if let Some(local) = local_app_data.filter(|v| !v.is_empty()) {
        out.push(
            PathBuf::from(local)
                .join("Chromium")
                .join("Application")
                .join("chrome.exe"),
        );
    }
    out
}

fn detect_chrome_binary_with(
    env_override: Option<&OsStr>,
    path_env: Option<&OsStr>,
    extra_paths: &[&Path],
) -> Option<PathBuf> {
    if let Some(raw) = env_override
        && !raw.is_empty()
    {
        let raw_str = raw.to_string_lossy();
        let trimmed = raw_str.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
            if candidate.components().count() == 1
                && let Some(found) = find_on_path(trimmed, path_env)
            {
                return Some(found);
            }
        }
    }

    for name in PATH_CANDIDATES {
        if let Some(found) = find_on_path(name, path_env) {
            return Some(found);
        }
    }

    for path in extra_paths {
        if is_executable_file(path) {
            return Some((*path).to_path_buf());
        }
    }

    None
}

fn find_on_path(binary_name: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    for dir in env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(binary_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

static RENDER_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct RenderTempDir {
    path: PathBuf,
}

fn new_private_dir_builder() -> fs::DirBuilder {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    }
    #[cfg(not(unix))]
    {
        fs::DirBuilder::new()
    }
}

impl RenderTempDir {
    fn create() -> std::io::Result<Self> {
        let base = env::temp_dir();
        let pid = std::process::id();
        for _ in 0..32 {
            let seq = RENDER_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = base.join(format!("ag-crawl-js-{pid}-{nanos}-{seq}"));
            let builder = new_private_dir_builder();
            match builder.create(&dir) {
                Ok(()) => return Ok(Self { path: dir }),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "failed to allocate unique temp directory for JS render",
        ))
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RenderTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn os_flag_with_path(prefix: &str, path: &Path) -> OsString {
    let mut flag = OsString::from(prefix);
    flag.push(path.as_os_str());
    flag
}

fn is_html_content_type(content_type: Option<&str>) -> bool {
    content_type
        .map(|ct| ct.to_ascii_lowercase().contains("text/html"))
        .unwrap_or(false)
}

/// Hybrid HTTP + lazy headless Chrome renderer.
///
/// Always fetches over HTTP first so real status codes, content types, and redirect chains are
/// kept intact. Only spawns headless Chrome on 2xx `text/html` responses and falls back to the
/// raw HTTP HTML body if Chrome fails, times out, or returns empty output.
pub struct JsBrowserRenderer {
    http: HttpRenderer,
    chrome_bin: PathBuf,
    timeout_ms: u64,
    virtual_time_budget_ms: u64,
    max_body_bytes: usize,
}

impl JsBrowserRenderer {
    pub fn new(user_agent: &str, timeout_ms: u64) -> Result<Self, RenderError> {
        let chrome_bin = detect_chrome_binary().ok_or_else(|| {
            RenderError::BrowserUnavailable(format!(
                "no Chrome or Chromium binary found on PATH; install Chrome or set {CHROME_BIN_ENV}"
            ))
        })?;
        Self::with_binary(user_agent, timeout_ms, chrome_bin)
    }

    pub fn with_binary(
        user_agent: &str,
        timeout_ms: u64,
        chrome_bin: PathBuf,
    ) -> Result<Self, RenderError> {
        let http = HttpRenderer::new(user_agent, timeout_ms)?;
        Ok(Self {
            http,
            chrome_bin,
            timeout_ms,
            virtual_time_budget_ms: DEFAULT_VIRTUAL_TIME_BUDGET_MS,
            max_body_bytes: MAX_BODY_BYTES,
        })
    }

    pub fn chrome_binary(&self) -> &Path {
        &self.chrome_bin
    }

    async fn render_dom(&self, final_url: &Url) -> Option<Vec<u8>> {
        let render_timeout_ms = self.timeout_ms.max(MIN_RENDER_TIMEOUT_MS);
        let render_timeout = Duration::from_millis(render_timeout_ms);

        let temp_dir = match RenderTempDir::create() {
            Ok(dir) => dir,
            Err(err) => {
                tracing::warn!(
                    url = %final_url,
                    error = %err,
                    "failed to create isolated Chrome profile dir; falling back to HTTP body"
                );
                return None;
            }
        };
        let profile_dir = temp_dir.path().join("profile");
        let stdout_path = temp_dir.path().join("dom.html");
        let stderr_path = temp_dir.path().join("chrome.stderr");
        let (stdout_file, stderr_file) = match (File::create(&stdout_path), File::create(&stderr_path)) {
            (Ok(out), Ok(err)) => (out, err),
            (Err(err), _) | (_, Err(err)) => {
                tracing::warn!(
                    url = %final_url,
                    error = %err,
                    "failed to open Chrome output capture files; falling back to HTTP body"
                );
                return None;
            }
        };

        let mut cmd = Command::new(&self.chrome_bin);
        cmd.arg("--headless=new")
            .arg("--disable-gpu")
            .arg("--no-sandbox")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-dev-shm-usage")
            .arg("--disable-extensions")
            .arg("--disable-background-networking")
            .arg("--disable-sync")
            .arg("--disable-crash-reporter")
            .arg("--password-store=basic")
            .arg("--use-mock-keychain")
            .arg(os_flag_with_path("--user-data-dir=", &profile_dir))
            .arg("--dump-dom")
            .arg(format!("--virtual-time-budget={}", self.virtual_time_budget_ms))
            .arg(final_url.as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout_file))
            .stderr(Stdio::from(stderr_file))
            .kill_on_drop(true);

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                tracing::warn!(
                    url = %final_url,
                    binary = %self.chrome_bin.display(),
                    error = %err,
                    "failed to spawn headless Chrome; falling back to HTTP body"
                );
                return None;
            }
        };

        match timeout(render_timeout, child.wait()).await {
            Ok(Ok(status)) => {
                if !status.success() {
                    let stderr_bytes = fs::read(&stderr_path).unwrap_or_default();
                    let stderr = String::from_utf8_lossy(&stderr_bytes);
                    tracing::warn!(
                        url = %final_url,
                        status = ?status.code(),
                        stderr = %stderr.trim(),
                        "headless Chrome exited with error; falling back to HTTP body"
                    );
                    return None;
                }
                let stdout = fs::read(&stdout_path).unwrap_or_default();
                if stdout.is_empty() || stdout.iter().all(u8::is_ascii_whitespace) {
                    tracing::warn!(
                        url = %final_url,
                        "headless Chrome returned empty DOM; falling back to HTTP body"
                    );
                    return None;
                }
                let rendered = if stdout.len() > self.max_body_bytes {
                    stdout[..self.max_body_bytes].to_vec()
                } else {
                    stdout
                };
                Some(rendered)
            }
            Ok(Err(err)) => {
                tracing::warn!(
                    url = %final_url,
                    binary = %self.chrome_bin.display(),
                    error = %err,
                    "failed waiting on headless Chrome; falling back to HTTP body"
                );
                None
            }
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                tracing::warn!(
                    url = %final_url,
                    timeout_ms = render_timeout_ms,
                    "headless Chrome render timed out; falling back to HTTP body"
                );
                None
            }
        }
    }
}

#[async_trait]
impl PageRenderer for JsBrowserRenderer {
    async fn fetch(&self, url: &Url) -> Result<FetchOutcome, RenderError> {
        let started = Instant::now();
        let mut outcome = self.http.fetch(url).await?;

        if !(200..300).contains(&outcome.status_code)
            || !is_html_content_type(outcome.content_type.as_deref())
        {
            return Ok(outcome);
        }

        if let Some(rendered_body) = self.render_dom(&outcome.final_url).await {
            outcome.body = rendered_body;
            outcome.response_time_ms = started.elapsed().as_millis() as u64;
        }

        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::{mpsc, watch};

    use super::*;
    use crate::{CrawlConfig, CrawlEngine, CrawlProgressEvent};

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = env::temp_dir().join(format!(
            "ag-crawl-{prefix}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_executable_stub(dir: &Path, name: &str, script: &str) -> PathBuf {
        let path = dir.join(name);
        let mut file = File::create(&path).expect("create stub");
        file.write_all(script.as_bytes()).expect("write stub");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = file.metadata().expect("meta").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&path, perms).expect("chmod");
        }
        path
    }

    #[test]
    fn detect_chrome_binary_checks_env_then_path_then_macos_paths() {
        let root = unique_temp_dir("detect-chrome");
        let env_dir = root.join("env");
        let path_dir = root.join("path");
        let mac_dir = root.join("mac");
        fs::create_dir_all(&env_dir).expect("env dir");
        fs::create_dir_all(&path_dir).expect("path dir");
        fs::create_dir_all(&mac_dir).expect("mac dir");

        let env_bin = write_executable_stub(&env_dir, "custom-chrome", "#!/bin/sh\nexit 0\n");
        let path_bin = write_executable_stub(&path_dir, "chromium", "#!/bin/sh\nexit 0\n");
        let mac_bin = write_executable_stub(&mac_dir, "Google Chrome", "#!/bin/sh\nexit 0\n");

        let path_env = env::join_paths([&path_dir]).expect("join paths");

        let from_env = detect_chrome_binary_with(
            Some(env_bin.as_os_str()),
            Some(&path_env),
            &[mac_bin.as_path()],
        );
        assert_eq!(from_env, Some(env_bin));

        let from_path = detect_chrome_binary_with(None, Some(&path_env), &[mac_bin.as_path()]);
        assert_eq!(from_path, Some(path_bin));

        let empty_path = OsStr::new("");
        let from_mac = detect_chrome_binary_with(None, Some(empty_path), &[mac_bin.as_path()]);
        assert_eq!(from_mac, Some(mac_bin));

        let none = detect_chrome_binary_with(None, Some(empty_path), &[]);
        assert!(none.is_none());

        let win_root = root.join("win-pf");
        let win_edge = win_root
            .join("Microsoft")
            .join("Edge")
            .join("Application");
        fs::create_dir_all(&win_edge).expect("win edge dir");
        let edge_bin = write_executable_stub(&win_edge, "msedge.exe", "#!/bin/sh\nexit 0\n");
        let win_candidates = windows_chrome_candidates(Some(win_root.as_os_str()), None, None);
        let win_refs: Vec<&Path> = win_candidates.iter().map(PathBuf::as_path).collect();
        let from_win = detect_chrome_binary_with(None, Some(empty_path), &win_refs);
        assert_eq!(from_win, Some(edge_bin));

        let _ = fs::remove_dir_all(&root);
    }

    async fn spawn_js_fixture_site() -> String {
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
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nUser-agent: *\nAllow: /\n"
                        }
                        "/" => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                            <html><head><title>Initial Shell</title></head>\
                            <body><h1>Loading</h1>\
                            <script>document.title = \"Hydrated By JS\"; const a = document.createElement('a'); a.href = '/js-discovered'; a.textContent = 'JS Link'; document.body.appendChild(a);</script>\
                            </body></html>"
                        }
                        "/js-discovered" => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                            <html><head><title>JS Discovered Page</title></head>\
                            <body><h1>Found Via JS</h1>\
                            <a href=\"/js-redirect\">Redirect</a>\
                            <a href=\"/js-missing\">Missing</a>\
                            </body></html>"
                        }
                        "/js-redirect" => {
                            "HTTP/1.1 301 Moved Permanently\r\nLocation: /js-final\r\nConnection: close\r\n\r\n"
                        }
                        "/js-final" => {
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                            <html><head><title>JS Redirect Final</title></head><body><h1>Final</h1></body></html>"
                        }
                        "/data.xml" => {
                            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n<root/>"
                        }
                        _ => {
                            "HTTP/1.1 404 Not Found\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                            <html><head><title>Missing</title></head><body>Not found</body></html>"
                        }
                    };
                    let _ = sock.write_all(response.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        format!("http://{addr}/")
    }

    #[tokio::test]
    async fn js_renderer_falls_back_gracefully_when_chrome_fails_or_returns_empty() {
        let start = spawn_js_fixture_site().await;
        let home_url = Url::parse(&start).expect("url");
        let missing_url = home_url.join("/js-missing").expect("404 url");
        let xml_url = home_url.join("/data.xml").expect("xml url");

        let root = unique_temp_dir("js-fallback");
        let failing_bin = write_executable_stub(&root, "fail-chrome", "#!/bin/sh\nexit 1\n");
        let empty_bin = write_executable_stub(&root, "empty-chrome", "#!/bin/sh\nexit 0\n");

        let fail_renderer =
            JsBrowserRenderer::with_binary("TestAgent/1.0", 5_000, failing_bin).expect("renderer");
        let out = fail_renderer.fetch(&home_url).await.expect("fetch fallback");
        assert_eq!(out.status_code, 200);
        let body = String::from_utf8_lossy(&out.body);
        assert!(body.contains("<title>Initial Shell</title>"));

        // Non-2xx and non-HTML skip browser invocation cleanly.
        let out_404 = fail_renderer.fetch(&missing_url).await.expect("404 fetch");
        assert_eq!(out_404.status_code, 404);
        let out_xml = fail_renderer.fetch(&xml_url).await.expect("xml fetch");
        assert_eq!(out_xml.status_code, 200);
        assert_eq!(out_xml.body, b"<root/>");

        let empty_renderer =
            JsBrowserRenderer::with_binary("TestAgent/1.0", 5_000, empty_bin).expect("renderer");
        let out_empty = empty_renderer
            .fetch(&home_url)
            .await
            .expect("empty fallback");
        assert_eq!(out_empty.status_code, 200);
        assert!(String::from_utf8_lossy(&out_empty.body).contains("<title>Initial Shell</title>"));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn http_vs_js_renderer_hydrates_title_discovers_links_and_keeps_http_status() {
        let start = spawn_js_fixture_site().await;

        // 1. Plain HTTP crawl must NOT execute JS or discover /js-discovered.
        let mut http_cfg = CrawlConfig::new(&start);
        http_cfg.requests_per_second = 50.0;
        http_cfg.max_pages = 10;
        http_cfg.discover_sitemaps = false;
        assert!(!http_cfg.render_js);

        let http_engine = CrawlEngine::for_config(&http_cfg).expect("http engine");
        let (tx, mut rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        http_engine.run(http_cfg, tx, cancel_rx).await.expect("http run");

        let mut http_pages = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                http_pages.push(*p);
            }
        }
        let http_home = http_pages
            .iter()
            .find(|p| p.url.ends_with('/'))
            .expect("http home");
        assert_eq!(http_home.title.as_deref(), Some("Initial Shell"));
        assert_ne!(http_home.title.as_deref(), Some("Hydrated By JS"));
        assert!(
            http_pages.iter().all(|p| !p.url.ends_with("/js-discovered")),
            "plain HTTP renderer must not discover JS-created link"
        );

        // 2. When Chrome/Chromium is available locally, verify real JS hydration and link discovery.
        let Some(chrome_bin) = detect_chrome_binary() else {
            return;
        };
        eprintln!(
            "running real headless Chrome JS-hydration assertion with {}",
            chrome_bin.display()
        );

        let mut js_cfg = CrawlConfig::new(&start);
        js_cfg.render_js = true;
        js_cfg.timeout_ms = 25_000;
        js_cfg.requests_per_second = 20.0;
        js_cfg.concurrency = 2;
        js_cfg.max_pages = 10;
        js_cfg.discover_sitemaps = false;

        let js_engine = CrawlEngine::for_config(&js_cfg).expect("js engine");
        let (tx, mut rx) = mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        js_engine.run(js_cfg, tx, cancel_rx).await.expect("js run");

        let mut js_pages = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let CrawlProgressEvent::PageCrawled(p) = ev {
                js_pages.push(*p);
            }
        }

        let js_home = js_pages
            .iter()
            .find(|p| p.url.ends_with('/'))
            .expect("js home");
        assert_eq!(js_home.status_code, 200);
        assert_eq!(js_home.title.as_deref(), Some("Hydrated By JS"));

        let discovered = js_pages
            .iter()
            .find(|p| p.url.ends_with("/js-discovered"))
            .expect("expected /js-discovered to be crawled");
        assert_eq!(discovered.status_code, 200);
        assert_eq!(discovered.title.as_deref(), Some("JS Discovered Page"));

        let redirected = js_pages
            .iter()
            .find(|p| p.url.ends_with("/js-redirect"))
            .expect("expected /js-redirect to be crawled");
        assert_eq!(redirected.status_code, 200);
        assert!(redirected.final_url.ends_with("/js-final"));
        assert_eq!(redirected.redirect_chain.len(), 1);
        assert_eq!(redirected.redirect_chain[0].status_code, 301);

        let missing = js_pages
            .iter()
            .find(|p| p.url.ends_with("/js-missing"))
            .expect("expected /js-missing to be crawled");
        assert_eq!(missing.status_code, 404);
        assert!(missing.issues.iter().any(|i| i.code == "http_4xx"));
    }
}
