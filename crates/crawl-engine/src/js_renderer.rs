use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use tokio::process::Command;
use tokio::time::timeout;
use url::Url;

use crate::chrome_proxy::{ChromeProxy, ERROR_PAGE_MARKER};
use crate::chrome_sandbox::{
    NO_SANDBOX_ARG, is_sandbox_launch_error, should_disable_sandbox_initially,
};
use crate::net_guard::{NetworkGuard, chrome_resolver_rules};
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

/// `Content-Type` for a rendered page. Chrome always writes the DOM as UTF-8, so the character set
/// of the original response no longer applies.
fn rendered_content_type(original: Option<&str>) -> String {
    let mime = original
        .and_then(|ct| ct.split(';').next())
        .map(str::trim)
        .filter(|mime| !mime.is_empty())
        .unwrap_or("text/html");
    format!("{mime}; charset=utf-8")
}

/// Return true when the dumped DOM is Chrome's own "This site can't be reached" page, or the error
/// page of the local proxy.
fn is_chrome_error_page(dom: &[u8]) -> bool {
    let contains = |needle: &[u8]| dom.windows(needle.len()).any(|w| w == needle);
    contains(ERROR_PAGE_MARKER.as_bytes())
        || (contains(b"id=\"main-frame-error\"") && contains(b"class=\"neterror\""))
}

/// Command line for one `--dump-dom` run. With `proxy`, Chrome has no other way to the network.
fn dump_dom_args(
    url: &Url,
    profile_dir: &Path,
    virtual_time_budget_ms: u64,
    proxy: Option<SocketAddr>,
    no_sandbox: bool,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-dev-shm-usage",
        "--disable-extensions",
        "--disable-background-networking",
        "--disable-sync",
        "--disable-crash-reporter",
        "--password-store=basic",
        "--use-mock-keychain",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    if no_sandbox {
        args.push(NO_SANDBOX_ARG.into());
    }
    if let Some(proxy) = proxy {
        args.push(format!("--proxy-server=http://{proxy}").into());
        // Without this value Chrome opens loopback and link-local addresses directly.
        args.push("--proxy-bypass-list=<-loopback>".into());
        // WebRTC sends UDP past the proxy by default. Older Chrome versions use the second name.
        args.push("--webrtc-ip-handling-policy=disable_non_proxied_udp".into());
        args.push("--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into());
        let rules = chrome_resolver_rules(proxy.ip());
        args.push(format!("--host-resolver-rules={rules}").into());
    }
    args.push(os_flag_with_path("--user-data-dir=", profile_dir));
    args.push("--dump-dom".into());
    args.push(format!("--virtual-time-budget={virtual_time_budget_ms}").into());
    args.push(url.as_str().into());
    args
}

/// Result of one headless Chrome run.
enum ChromeRun {
    Rendered(Vec<u8>),
    /// The operating system blocked the Chrome sandbox, so Chrome never opened the page.
    SandboxBlocked,
    Failed,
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
    guard: NetworkGuard,
    /// Starts with the sandbox on. Changes only after Chrome reports that its sandbox is blocked.
    no_sandbox: AtomicBool,
}

impl JsBrowserRenderer {
    pub fn new(
        user_agent: &str,
        timeout_ms: u64,
        guard: NetworkGuard,
    ) -> Result<Self, RenderError> {
        let chrome_bin = detect_chrome_binary().ok_or_else(|| {
            RenderError::BrowserUnavailable(format!(
                "no Chrome or Chromium binary found on PATH; install Chrome or set {CHROME_BIN_ENV}"
            ))
        })?;
        Self::with_binary(user_agent, timeout_ms, chrome_bin, guard)
    }

    pub fn with_binary(
        user_agent: &str,
        timeout_ms: u64,
        chrome_bin: PathBuf,
        guard: NetworkGuard,
    ) -> Result<Self, RenderError> {
        let http = HttpRenderer::new(user_agent, timeout_ms, guard.clone())?;
        Ok(Self {
            http,
            chrome_bin,
            timeout_ms,
            virtual_time_budget_ms: DEFAULT_VIRTUAL_TIME_BUDGET_MS,
            max_body_bytes: MAX_BODY_BYTES,
            guard,
            no_sandbox: AtomicBool::new(should_disable_sandbox_initially()),
        })
    }

    pub fn chrome_binary(&self) -> &Path {
        &self.chrome_bin
    }

    async fn render_dom(&self, final_url: &Url) -> Option<Vec<u8>> {
        if let Err(err) = self.guard.check_url(final_url).await {
            tracing::warn!(url = %final_url, error = %err, "headless Chrome may not open this page");
            return None;
        }
        let no_sandbox = self.no_sandbox.load(Ordering::Relaxed);
        match self.run_chrome(final_url, no_sandbox).await {
            ChromeRun::Rendered(dom) => return Some(dom),
            ChromeRun::Failed => return None,
            ChromeRun::SandboxBlocked if no_sandbox => return None,
            ChromeRun::SandboxBlocked => {}
        }
        tracing::warn!(
            url = %final_url,
            "the operating system blocks the Chrome sandbox; retrying without it"
        );
        let ChromeRun::Rendered(dom) = self.run_chrome(final_url, true).await else {
            return None;
        };
        self.no_sandbox.store(true, Ordering::Relaxed);
        Some(dom)
    }

    /// Start the proxy that keeps Chrome on public addresses. A crawl that may reach private
    /// addresses needs none.
    async fn start_proxy(&self) -> std::io::Result<Option<ChromeProxy>> {
        static ENV_PROXY_WARNING: Once = Once::new();
        if self.guard.allows_private().await {
            return Ok(None);
        }
        if self.guard.has_env_proxy() {
            ENV_PROXY_WARNING.call_once(|| {
                tracing::warn!(
                    "Chrome does not use the proxy from the environment. It connects directly, \
                     because only then can the crawler check every address"
                );
            });
        }
        ChromeProxy::start(self.guard.clone()).await.map(Some)
    }

    async fn run_chrome(&self, final_url: &Url, no_sandbox: bool) -> ChromeRun {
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
                return ChromeRun::Failed;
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
                return ChromeRun::Failed;
            }
        };

        // Lives until this function returns, so it ends after Chrome.
        let proxy = match self.start_proxy().await {
            Ok(proxy) => proxy,
            Err(err) => {
                tracing::warn!(
                    url = %final_url,
                    error = %err,
                    "failed to start the local proxy for Chrome; falling back to HTTP body"
                );
                return ChromeRun::Failed;
            }
        };
        let mut cmd = Command::new(&self.chrome_bin);
        cmd.args(dump_dom_args(
            final_url,
            &profile_dir,
            self.virtual_time_budget_ms,
            proxy.as_ref().map(ChromeProxy::addr),
            no_sandbox,
        ))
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
                return ChromeRun::Failed;
            }
        };

        match timeout(render_timeout, child.wait()).await {
            Ok(Ok(status)) => {
                let stdout = fs::read(&stdout_path).unwrap_or_default();
                if !status.success() {
                    let stderr_bytes = fs::read(&stderr_path).unwrap_or_default();
                    let stderr = String::from_utf8_lossy(&stderr_bytes);
                    if stdout.is_empty() && is_sandbox_launch_error(&stderr) {
                        return ChromeRun::SandboxBlocked;
                    }
                    tracing::warn!(
                        url = %final_url,
                        status = ?status.code(),
                        stderr = %stderr.trim(),
                        "headless Chrome exited with error; falling back to HTTP body"
                    );
                    return ChromeRun::Failed;
                }
                if is_chrome_error_page(&stdout) {
                    tracing::warn!(
                        url = %final_url,
                        "headless Chrome could not open the page; falling back to HTTP body"
                    );
                    return ChromeRun::Failed;
                }
                if stdout.is_empty() || stdout.iter().all(u8::is_ascii_whitespace) {
                    tracing::warn!(
                        url = %final_url,
                        "headless Chrome returned empty DOM; falling back to HTTP body"
                    );
                    return ChromeRun::Failed;
                }
                let rendered = if stdout.len() > self.max_body_bytes {
                    stdout[..self.max_body_bytes].to_vec()
                } else {
                    stdout
                };
                ChromeRun::Rendered(rendered)
            }
            Ok(Err(err)) => {
                tracing::warn!(
                    url = %final_url,
                    binary = %self.chrome_bin.display(),
                    error = %err,
                    "failed waiting on headless Chrome; falling back to HTTP body"
                );
                ChromeRun::Failed
            }
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                tracing::warn!(
                    url = %final_url,
                    timeout_ms = render_timeout_ms,
                    "headless Chrome render timed out; falling back to HTTP body"
                );
                ChromeRun::Failed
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
            outcome.content_type = Some(rendered_content_type(outcome.content_type.as_deref()));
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
        serve_js_fixture_site(listener)
    }

    fn serve_js_fixture_site(listener: TcpListener) -> String {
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

    /// Real Chrome output on a Linux host that blocks unprivileged user namespaces.
    const SANDBOX_ERROR: &str = "[1:1:0101/000000.000:FATAL:zygote_host_impl_linux.cc(128)] No usable sandbox! See the docs.";

    /// Stub Chrome that writes one line per run (`sandbox` or `no-sandbox`) to `runs.log`.
    #[cfg(unix)]
    struct ChromeStub {
        root: PathBuf,
        renderer: JsBrowserRenderer,
    }

    #[cfg(unix)]
    impl ChromeStub {
        fn new(prefix: &str, start: &Url, sandboxed: &str, unsandboxed: &str) -> Self {
            let root = unique_temp_dir(prefix);
            let log = root.join("runs.log");
            let script = format!(
                "#!/bin/sh\n\
                 [ \"$1\" = --ag-probe ] && exit 0\n\
                 case \" $* \" in\n\
                 *\" --no-sandbox \"*) echo no-sandbox >> '{log}'\n{unsandboxed}\n;;\n\
                 *) echo sandbox >> '{log}'\n{sandboxed}\n;;\n\
                 esac\n",
                log = log.display()
            );
            let bin = write_executable_stub(&root, "chrome", &script);
            // Another test thread can fork while the stub is open for writing. Then the first
            // start fails with "text file busy".
            for _ in 0..100 {
                if std::process::Command::new(&bin)
                    .arg("--ag-probe")
                    .status()
                    .is_ok()
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut renderer = JsBrowserRenderer::with_binary(
                "TestAgent/1.0",
                5_000,
                bin,
                NetworkGuard::for_start_url(start),
            )
            .expect("renderer");
            // The test host can be a container. Start from the normal desktop state.
            renderer.no_sandbox = AtomicBool::new(false);
            Self { root, renderer }
        }

        async fn fetch_body(&self, url: &Url) -> String {
            let out = self.renderer.fetch(url).await.expect("fetch");
            String::from_utf8_lossy(&out.body).into_owned()
        }

        fn runs(&self) -> Vec<String> {
            fs::read_to_string(self.root.join("runs.log"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    #[cfg(unix)]
    impl Drop for ChromeStub {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sandbox_block_retries_once_without_sandbox_and_remembers_it() {
        let home = Url::parse(&spawn_js_fixture_site().await).expect("url");
        let stub = ChromeStub::new(
            "sandbox-block",
            &home,
            &format!("echo '{SANDBOX_ERROR}' >&2\nexit 133"),
            "echo '<html><title>Rendered</title></html>'",
        );

        assert!(stub.fetch_body(&home).await.contains("Rendered"));
        assert_eq!(stub.runs(), ["sandbox", "no-sandbox"]);

        // The next page does not pay for a second failed start.
        assert!(stub.fetch_body(&home).await.contains("Rendered"));
        assert_eq!(stub.runs(), ["sandbox", "no-sandbox", "no-sandbox"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn other_chrome_failures_never_turn_the_sandbox_off() {
        let home = Url::parse(&spawn_js_fixture_site().await).expect("url");
        let console_spoof = "echo '[1:1:INFO:CONSOLE:1] \"x' >&2\necho 'No usable sandbox!' >&2\nexit 1";
        let page_opened = format!("echo '<p>page</p>'\necho '{SANDBOX_ERROR}' >&2\nexit 1");
        let clean_exit = format!("echo '{SANDBOX_ERROR}' >&2\nexit 0");
        for (name, sandboxed) in [
            ("generic", "echo 'GPU process crashed' >&2\nexit 1"),
            ("console", console_spoof),
            ("opened", page_opened.as_str()),
            ("clean", clean_exit.as_str()),
        ] {
            let stub = ChromeStub::new(name, &home, sandboxed, "echo '<p>unsafe</p>'");
            let body = stub.fetch_body(&home).await;
            assert!(body.contains("Initial Shell"), "{name}: keeps the HTTP body");
            assert_eq!(stub.runs(), ["sandbox"], "{name}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn chrome_error_page_never_replaces_the_http_body() {
        let home = Url::parse(&spawn_js_fixture_site().await).expect("url");
        let stub = ChromeStub::new(
            "neterror",
            &home,
            r#"echo '<html><body id="t" class="neterror"><div id="main-frame-error"></div></body></html>'"#,
            "exit 1",
        );
        assert!(
            stub.fetch_body(&home)
                .await
                .contains("Initial Shell")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rendered_page_is_declared_as_utf8() {
        let home = Url::parse(&spawn_js_fixture_site().await).expect("url");
        let stub = ChromeStub::new("utf8", &home, "echo '<p>Geräte</p>'", "exit 1");
        let out = stub.renderer.fetch(&home).await.expect("fetch");
        assert_eq!(
            out.content_type.as_deref(),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(
            rendered_content_type(Some("text/html; charset=iso-8859-1")),
            "text/html; charset=utf-8"
        );
    }

    #[test]
    fn chrome_arguments_keep_the_sandbox_unless_asked() {
        let url = Url::parse("https://example.test/a").expect("url");
        let args = |proxy: Option<SocketAddr>, no_sandbox: bool| -> Vec<String> {
            dump_dom_args(&url, Path::new("/tmp/profile"), 5_000, proxy, no_sandbox)
                .into_iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        };

        let safe = args(None, false);
        assert!(!safe.iter().any(|a| a.contains("sandbox")));
        assert!(!safe.iter().any(|a| a.contains("host-resolver-rules")));
        assert!(!safe.iter().any(|a| a.contains("proxy")));
        assert!(safe.contains(&"--user-data-dir=/tmp/profile".to_string()));
        assert!(safe.contains(&"--virtual-time-budget=5000".to_string()));
        assert_eq!(safe.last().map(String::as_str), Some("https://example.test/a"));

        let open = args(Some(SocketAddr::from(([127, 0, 0, 1], 4321))), true);
        assert_eq!(open.iter().filter(|a| *a == NO_SANDBOX_ARG).count(), 1);
        for flag in [
            "--proxy-server=http://127.0.0.1:4321",
            "--proxy-bypass-list=<-loopback>",
            "--webrtc-ip-handling-policy=disable_non_proxied_udp",
        ] {
            assert!(open.iter().any(|a| a == flag), "missing: {flag}");
        }
        let rules = open
            .iter()
            .find_map(|a| a.strip_prefix("--host-resolver-rules="))
            .expect("rules");
        assert!(rules.contains("MAP localhost ~NOTFOUND"));
        assert!(rules.ends_with("EXCLUDE 127.0.0.1"));
        assert_eq!(open.last().map(String::as_str), Some("https://example.test/a"));
    }

    /// Real Chrome: a page of a public crawl cannot send the browser to a local server.
    #[tokio::test]
    async fn real_chrome_does_not_open_local_addresses_in_a_public_crawl() {
        let Some(chrome_bin) = detect_chrome_binary() else {
            return;
        };
        let local = Url::parse(&spawn_js_fixture_site().await).expect("url");
        let open = |guard: NetworkGuard| {
            JsBrowserRenderer::with_binary("TestAgent/1.0", 20_000, chrome_bin.clone(), guard)
                .expect("renderer")
        };

        let dom = open(NetworkGuard::for_start_url(&local))
            .render_dom(&local)
            .await
            .expect("a local crawl may open local pages");
        assert!(String::from_utf8_lossy(&dom).contains("Hydrated By JS"));

        let public = open(NetworkGuard::public_only());
        let mut targets = vec![local.clone(), local.clone()];
        targets[1].set_host(Some("localhost")).expect("host");
        if let Ok(listener) = TcpListener::bind("[::1]:0").await {
            targets.push(Url::parse(&serve_js_fixture_site(listener)).expect("url"));
        }
        for url in targets {
            assert!(public.render_dom(&url).await.is_none(), "{url}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_private_page_url_never_starts_chrome_in_a_public_crawl() {
        let home = Url::parse(&spawn_js_fixture_site().await).expect("url");
        let public = Url::parse("https://8.8.8.8/").expect("url");
        let stub = ChromeStub::new("private-url", &public, "echo '<p>page</p>'", "exit 1");
        assert!(stub.renderer.render_dom(&home).await.is_none());
        assert!(stub.runs().is_empty());
        assert!(stub.renderer.render_dom(&public).await.is_some());
        assert_eq!(stub.runs(), ["sandbox"]);
    }

    /// Serve `pages` by path and count the requests for every other path.
    fn serve_pages(
        listener: TcpListener,
        pages: Vec<(&'static str, String)>,
    ) -> std::sync::Arc<AtomicU64> {
        let other_requests = std::sync::Arc::new(AtomicU64::new(0));
        let counter = std::sync::Arc::clone(&other_requests);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let body = match pages.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) => body.as_str(),
                    None => {
                        counter.fetch_add(1, Ordering::Relaxed);
                        "private data"
                    }
                };
                let mime = if path.ends_with(".js") { "text/javascript" } else { "text/html" };
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\n\
                     Access-Control-Allow-Origin: *\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(answer.as_bytes()).await;
            }
        });
        other_requests
    }

    /// Real Chrome: names that DNS sends to a private address stay closed for every kind of
    /// request, while public hosts still work. `127.0.0.1` plays the public internet here and
    /// `127.0.0.2` the private network.
    #[tokio::test]
    async fn real_chrome_cannot_reach_private_addresses_through_dns() {
        const DNS: &[(&str, &str)] = &[
            ("public.test", "127.0.0.1"),
            ("cdn.test", "127.0.0.1"),
            ("rebind.test", "127.0.0.2"),
        ];
        fn test_net_is_public(ip: std::net::IpAddr) -> bool {
            ip == std::net::IpAddr::from([127, 0, 0, 1])
        }
        let Some(chrome_bin) = detect_chrome_binary() else {
            return;
        };
        // Only Linux has the whole 127.0.0.0/8 range without setup.
        let Ok(private) = TcpListener::bind("127.0.0.2:0").await else {
            return;
        };
        let secret = format!(
            "http://rebind.test:{}/secret",
            private.local_addr().expect("addr").port()
        );
        let secret_ip = secret.replace("rebind.test", "127.0.0.2");
        let private_requests = serve_pages(private, Vec::new());
        let stun = tokio::net::UdpSocket::bind("127.0.0.2:0").await.expect("udp");
        let stun_addr = stun.local_addr().expect("addr");

        let public = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = public.local_addr().expect("addr").port();
        let shell = |head: String| format!("<html><head><title>Kept</title>{head}</head></html>");
        serve_pages(
            public,
            vec![
                (
                    "/",
                    format!(
                        "<html><body><script src=\"http://cdn.test:{port}/app.js\"></script>\
                         <iframe src=\"{secret}\"></iframe><img src=\"{secret_ip}\"></body></html>"
                    ),
                ),
                (
                    "/app.js",
                    format!(
                        "document.title = 'Hydrated';\
                         for (const u of ['{secret}', '{secret_ip}'])\
                           fetch(u).then(r => r.text()).then(t => document.title = 'Leak ' + t, () => {{}});\
                         new WebSocket('{ws}');\
                         const p = new RTCPeerConnection({{iceServers: [{{urls: 'stun:{stun_addr}'}}]}});\
                         p.createDataChannel('x');\
                         p.createOffer().then(o => p.setLocalDescription(o));",
                        ws = secret.replace("http:", "ws:")
                    ),
                ),
                ("/script", shell(format!("<script>location = '{secret}'</script>"))),
                ("/script-ip", shell(format!("<script>location = '{secret_ip}'</script>"))),
                (
                    "/meta",
                    shell(format!("<meta http-equiv=refresh content=\"0;url={secret}\">")),
                ),
            ],
        );

        let base = Url::parse(&format!("http://public.test:{port}/")).expect("url");
        let guard = NetworkGuard::for_test(base.as_str(), DNS, test_net_is_public);
        let renderer = JsBrowserRenderer::with_binary("TestAgent/1.0", 20_000, chrome_bin, guard)
            .expect("renderer");
        let page = async |path: &str| {
            let url = base.join(path).expect("url");
            let page = renderer.fetch(&url).await.expect("fetch");
            String::from_utf8_lossy(&page.body).into_owned()
        };
        // Two at a time. More Chrome processes at once can hit the thread limit of the host.
        let (home, script) = tokio::join!(page("/"), page("/script"));
        let (script_ip, meta) = tokio::join!(page("/script-ip"), page("/meta"));

        assert!(home.contains("<title>Hydrated</title>"), "{home}");
        for left_page in [script, script_ip, meta] {
            assert!(left_page.contains("<title>Kept</title>"), "{left_page}");
        }
        assert_eq!(private_requests.load(Ordering::Relaxed), 0);
        let mut packet = [0u8; 64];
        assert!(stun.try_recv(&mut packet).is_err(), "WebRTC left the proxy");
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
        let guard = NetworkGuard::for_start_url(&home_url);

        let fail_renderer =
            JsBrowserRenderer::with_binary("TestAgent/1.0", 5_000, failing_bin, guard.clone())
                .expect("renderer");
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
            JsBrowserRenderer::with_binary("TestAgent/1.0", 5_000, empty_bin, guard)
                .expect("renderer");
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
