//! Direct headless Chrome PDF renderer built on the single-file HTML report engine.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crawl_engine::{NO_SANDBOX_ARG, is_sandbox_launch_error, should_disable_sandbox_initially};

use crate::html_report::render_report_html;
use crate::{ExportError, ReportDocument, ReportOptions};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const DEFAULT_PDF_RENDER_TIMEOUT: Duration = Duration::from_secs(45);
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_TEMP_DIR_ATTEMPTS: usize = 64;
const MAX_STDERR_CAPTURE_BYTES: u64 = 8 * 1024;
const HOST_RESOLVER_RULES_ARG: &str =
    "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE localhost";

/// Returns `true` when a local Chrome or Chromium binary is available for PDF rendering.
#[must_use]
pub fn is_pdf_export_available() -> bool {
    crawl_engine::detect_chrome_binary().is_some()
}

/// Render a `ReportDocument` directly to a PDF file at `output_pdf_path` using headless Chrome.
///
/// Returns the number of bytes in the generated PDF file.
pub fn render_report_pdf(
    doc: &ReportDocument,
    opts: &ReportOptions,
    output_pdf_path: &Path,
) -> Result<usize, ExportError> {
    let chrome_bin =
        crawl_engine::detect_chrome_binary().ok_or(ExportError::ChromeNotFoundForPdf)?;
    render_report_pdf_with_binary(&chrome_bin, doc, opts, output_pdf_path)
}

pub(crate) fn render_report_pdf_with_binary(
    chrome_bin: &Path,
    doc: &ReportDocument,
    opts: &ReportOptions,
    output_pdf_path: &Path,
) -> Result<usize, ExportError> {
    render_report_pdf_internal(
        chrome_bin,
        doc,
        opts,
        output_pdf_path,
        should_disable_sandbox_initially(),
        DEFAULT_PDF_RENDER_TIMEOUT,
    )
}

fn render_report_pdf_internal(
    chrome_bin: &Path,
    doc: &ReportDocument,
    opts: &ReportOptions,
    output_pdf_path: &Path,
    no_sandbox_first: bool,
    timeout: Duration,
) -> Result<usize, ExportError> {
    let mut print_opts = opts.clone();
    print_opts.default_dark = false;
    let html = render_report_html(doc, &print_opts);

    if let Some(parent) = output_pdf_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let abs_pdf_path = if output_pdf_path.is_absolute() {
        output_pdf_path.to_path_buf()
    } else {
        std::env::current_dir()?.join(output_pdf_path)
    };

    let temp_dir = RenderTempDir::create()?;
    let tmp_html = temp_dir.path().join("report.html");
    write_private_file(&tmp_html, html.as_bytes())?;
    let file_url = path_to_file_url(&tmp_html);

    let attempts: &[(&str, bool)] = if no_sandbox_first {
        &[("--headless=new", true), ("--headless", true)]
    } else {
        &[
            ("--headless=new", false),
            ("--headless", false),
            ("--headless=new", true),
            ("--headless", true),
        ]
    };

    let deadline = Instant::now() + timeout;
    let mut last_error = String::new();
    // Turn the sandbox off only after Chrome reports that the operating system blocks it.
    let mut sandbox_blocked = no_sandbox_first;

    for (attempt_idx, &(headless_flag, use_no_sandbox)) in attempts.iter().enumerate() {
        // A blocked sandbox fails in both headless modes, so go straight to the next step.
        if use_no_sandbox != sandbox_blocked {
            continue;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ExportError::PdfRenderFailed(format_timeout_error(timeout)));
        }

        let profile_dir = temp_dir.path().join(format!("profile-{attempt_idx}"));
        create_private_subdir(&profile_dir)?;
        let staging_pdf = temp_dir.path().join(format!("staged-{attempt_idx}.pdf"));
        let stderr_path = temp_dir.path().join(format!("stderr-{attempt_idx}.log"));

        let outcome = run_chrome_print(
            chrome_bin,
            headless_flag,
            use_no_sandbox,
            &profile_dir,
            &staging_pdf,
            &file_url,
            &stderr_path,
            remaining,
        )?;

        match outcome {
            ChromeRunOutcome::TimedOut => {
                return Err(ExportError::PdfRenderFailed(format_timeout_error(timeout)));
            }
            ChromeRunOutcome::Exited(status) => {
                if status.success() && is_valid_pdf_file(&staging_pdf) {
                    return move_or_copy_pdf(&staging_pdf, &abs_pdf_path);
                }
                let stderr = read_stderr_summary(&stderr_path);
                sandbox_blocked |= !status.success() && is_sandbox_launch_error(&stderr);
                if !stderr.is_empty() {
                    last_error = stderr;
                } else if !status.success() {
                    last_error = format!("Chrome exited with status {:?}", status.code());
                } else if last_error.is_empty() {
                    last_error =
                        "Chrome completed without producing a valid %PDF- file".to_string();
                }
            }
        }
    }

    if last_error.is_empty() {
        last_error = "Chrome completed without producing a valid %PDF- file".to_string();
    }
    Err(ExportError::PdfRenderFailed(last_error))
}

enum ChromeRunOutcome {
    Exited(ExitStatus),
    TimedOut,
}

#[allow(clippy::too_many_arguments)]
fn run_chrome_print(
    chrome_bin: &Path,
    headless_flag: &str,
    use_no_sandbox: bool,
    profile_dir: &Path,
    staging_pdf: &Path,
    file_url: &str,
    stderr_path: &Path,
    timeout: Duration,
) -> Result<ChromeRunOutcome, ExportError> {
    let stderr_file = create_private_file(stderr_path)?;

    let mut cmd = Command::new(chrome_bin);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr_file))
        .arg(headless_flag)
        .arg("--disable-gpu");

    if use_no_sandbox {
        cmd.arg(NO_SANDBOX_ARG);
    }

    cmd.arg("--no-first-run")
        .arg("--disable-extensions")
        .arg("--disable-background-networking")
        .arg("--disable-sync")
        .arg(HOST_RESOLVER_RULES_ARG)
        .arg(os_flag_with_path("--user-data-dir=", profile_dir))
        .arg("--no-pdf-header-footer")
        .arg(os_flag_with_path("--print-to-pdf=", staging_pdf))
        .arg("--virtual-time-budget=2000")
        .arg(file_url);

    let mut child = cmd.spawn().map_err(|err| {
        ExportError::PdfRenderFailed(format!(
            "failed to launch {}: {err}",
            chrome_bin.display()
        ))
    })?;

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(ChromeRunOutcome::Exited(status)),
            Ok(None) => {
                let now = Instant::now();
                if now >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(ChromeRunOutcome::TimedOut);
                }
                let sleep_for = PROCESS_POLL_INTERVAL.min(deadline.saturating_duration_since(now));
                thread::sleep(sleep_for);
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ExportError::PdfRenderFailed(format!(
                    "failed while waiting for {}: {err}",
                    chrome_bin.display()
                )));
            }
        }
    }
}

fn format_timeout_error(timeout: Duration) -> String {
    if timeout.as_secs() >= 1 {
        format!("Chrome PDF render timed out after {}s", timeout.as_secs())
    } else {
        format!(
            "Chrome PDF render timed out after {}ms",
            timeout.as_millis()
        )
    }
}

fn os_flag_with_path(prefix: &str, path: &Path) -> OsString {
    let mut flag = OsString::from(prefix);
    flag.push(path.as_os_str());
    flag
}

fn is_valid_pdf_file(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 5];
    if file.read_exact(&mut header).is_err() {
        return false;
    }
    &header == b"%PDF-"
}

fn move_or_copy_pdf(staging_pdf: &Path, dest_pdf: &Path) -> Result<usize, ExportError> {
    let meta = fs::metadata(staging_pdf)?;
    let len = usize::try_from(meta.len()).map_err(|_| {
        ExportError::PdfRenderFailed("generated PDF size exceeds platform usize".to_string())
    })?;
    if fs::rename(staging_pdf, dest_pdf).is_err() {
        fs::copy(staging_pdf, dest_pdf)?;
    }
    Ok(len)
}

fn read_stderr_summary(path: &Path) -> String {
    let Ok(file) = File::open(path) else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = file.take(MAX_STDERR_CAPTURE_BYTES).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).trim().to_string()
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

fn create_private_subdir(path: &Path) -> Result<(), ExportError> {
    new_private_dir_builder().create(path)?;
    Ok(())
}

fn create_private_file(path: &Path) -> Result<File, ExportError> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok(opts.open(path)?)
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), ExportError> {
    let mut file = create_private_file(path)?;
    file.write_all(bytes)?;
    file.flush()?;
    Ok(())
}

fn path_to_file_url(path: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        encode_file_url_bytes(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        let raw = path.to_string_lossy();
        let normalized = raw.replace('\\', "/");
        encode_file_url_bytes(normalized.as_bytes())
    }
}

fn encode_file_url_bytes(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len() + 12);
    encoded.push_str("file://");
    if !bytes.starts_with(b"/") {
        encoded.push('/');
    }
    for &ch in bytes {
        if ch.is_ascii_alphanumeric() || matches!(ch, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            encoded.push(ch as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{ch:02X}");
        }
    }
    encoded
}

struct RenderTempDir {
    path: PathBuf,
}

impl RenderTempDir {
    fn create() -> Result<Self, ExportError> {
        let base = std::env::temp_dir();
        let pid = std::process::id();

        for _ in 0..MAX_TEMP_DIR_ATTEMPTS {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let candidate = base.join(format!("ag-crawl-pdf-{pid}-{seq}-{nanos}"));

            let builder = new_private_dir_builder();
            match builder.create(&candidate) {
                Ok(()) => return Ok(Self { path: candidate }),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(ExportError::Io(err)),
            }
        }

        Err(ExportError::PdfRenderFailed(
            "failed to allocate unique private temp directory for PDF render".to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::{ReportScope, ReportTone};

    #[cfg(unix)]
    fn sample_doc() -> ReportDocument {
        ReportDocument {
            title: "PDF Smoke Test".to_string(),
            subtitle: "Minimal report for PDF pipeline checks".to_string(),
            scope: ReportScope::Site,
            site_host: "example.test".to_string(),
            run_label: "Run #1".to_string(),
            health_score: Some(92),
            verdict_tone: ReportTone::Healthy,
            verdict_headline: "Healthy crawl".to_string(),
            verdict_detail: "All checks passed.".to_string(),
            sections: Vec::new(),
        }
    }

    #[cfg(unix)]
    fn make_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "crawl-export-pdf-unit-{tag}-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[cfg(unix)]
    fn write_fake_chrome(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, body).expect("write fake chrome");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake chrome");
    }

    #[test]
    fn path_to_file_url_encodes_spaces_and_special_chars() {
        let p = Path::new("/tmp/my report #1/file 100%.html");
        let url = path_to_file_url(p);
        assert_eq!(url, "file:///tmp/my%20report%20%231/file%20100%25.html");
    }

    #[cfg(unix)]
    #[test]
    fn os_flag_with_path_preserves_non_utf8_bytes() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let raw_path = OsString::from_vec(b"/tmp/report-\xff-\xfe.pdf".to_vec());
        let flag = os_flag_with_path("--print-to-pdf=", Path::new(&raw_path));
        assert_eq!(
            flag.as_bytes(),
            b"--print-to-pdf=/tmp/report-\xff-\xfe.pdf"
        );
    }

    #[cfg(unix)]
    #[test]
    fn private_temp_dir_and_file_have_restricted_permissions_and_cleanup_on_drop() {
        use std::os::unix::fs::PermissionsExt;

        let dir_path;
        {
            let guard = RenderTempDir::create().expect("create private temp dir");
            dir_path = guard.path().to_path_buf();
            let dir_mode = fs::metadata(&dir_path)
                .expect("stat private dir")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "private temp dir must have 0700 mode");

            let html_path = dir_path.join("report.html");
            write_private_file(&html_path, b"<html></html>").expect("write private html");
            let file_mode = fs::metadata(&html_path)
                .expect("stat private html")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600, "private temp html must have 0600 mode");
        }

        assert!(
            !dir_path.exists(),
            "private temp dir must be removed on Drop"
        );
    }

    #[cfg(unix)]
    #[test]
    fn pdf_renderer_handles_fallback_and_validates_pdf_header() {
        let dir = make_test_dir("fallback");

        // Fake Chrome that fails on --headless=new and writes a valid %PDF- on --headless
        let fake_chrome = dir.join("fake-chrome.sh");
        write_fake_chrome(
            &fake_chrome,
            r#"#!/bin/sh
out=""
mode=""
for arg in "$@"; do
  case "$arg" in
    --headless=new) mode="new" ;;
    --headless) mode="legacy" ;;
    --print-to-pdf=*) out="${arg#--print-to-pdf=}" ;;
  esac
done
if [ "$mode" = "new" ]; then
  echo "simulated new headless failure" >&2
  exit 1
fi
printf '%%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%%%EOF\n' > "$out"
exit 0
"#,
        );

        let out_pdf = dir.join("nested").join("out.pdf");
        let bytes = render_report_pdf_with_binary(
            &fake_chrome,
            &sample_doc(),
            &ReportOptions {
                include_watermark: true,
                default_dark: true,
                generated_at_label: "2026-12-17".to_string(),
            },
            &out_pdf,
        )
        .expect("fallback render should succeed");
        assert!(bytes >= 10);
        let written = fs::read(&out_pdf).expect("read written pdf");
        assert!(written.starts_with(b"%PDF-"));

        // Fake Chrome that writes invalid non-PDF bytes
        let bad_chrome = dir.join("bad-chrome.sh");
        write_fake_chrome(
            &bad_chrome,
            r#"#!/bin/sh
for arg in "$@"; do
  case "$arg" in
    --print-to-pdf=*) out="${arg#--print-to-pdf=}" ;;
  esac
done
printf 'NOT_A_PDF' > "$out"
exit 0
"#,
        );

        let bad_pdf = dir.join("bad.pdf");
        let err = render_report_pdf_with_binary(
            &bad_chrome,
            &sample_doc(),
            &ReportOptions::default(),
            &bad_pdf,
        )
        .expect_err("non-PDF output must fail");
        assert!(matches!(err, ExportError::PdfRenderFailed(_)));
        assert!(
            !bad_pdf.exists(),
            "destination PDF must not be created when staging validation fails"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn pdf_renderer_passes_hardened_flags_isolates_staging_and_cleans_up() {
        let dir = make_test_dir("hardened");
        let log_file = dir.join("args.log");
        let fake_chrome = dir.join("fake-chrome.sh");
        let script = format!(
            r#"#!/bin/sh
log="{}"
: > "$log"
out=""
for arg in "$@"; do
  printf '%s\n' "$arg" >> "$log"
  case "$arg" in
    --print-to-pdf=*) out="${{arg#--print-to-pdf=}}" ;;
  esac
done
if read -r _line; then
  printf 'STDIN_NOT_NULL\n' >> "$log"
else
  printf 'STDIN_EOF\n' >> "$log"
fi
printf '%%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%%%EOF\n' > "$out"
exit 0
"#,
            log_file.display()
        );
        write_fake_chrome(&fake_chrome, &script);

        let out_pdf = dir.join("final.pdf");
        let size = render_report_pdf_internal(
            &fake_chrome,
            &sample_doc(),
            &ReportOptions::default(),
            &out_pdf,
            false,
            Duration::from_secs(10),
        )
        .expect("hardened render should succeed");
        assert!(size >= 10);
        assert!(fs::read(&out_pdf).expect("read final pdf").starts_with(b"%PDF-"));

        let recorded = fs::read_to_string(&log_file).expect("read args log");
        let lines: Vec<&str> = recorded.lines().collect();

        assert!(lines.contains(&"--headless=new"));
        assert!(lines.contains(&"--no-first-run"));
        assert!(lines.contains(&"--disable-extensions"));
        assert!(lines.contains(&"--disable-background-networking"));
        assert!(lines.contains(&"--disable-sync"));
        assert!(lines.contains(&HOST_RESOLVER_RULES_ARG));
        assert!(lines.contains(&"STDIN_EOF"));
        assert!(
            !lines.contains(&"--no-sandbox"),
            "desktop non-root attempt must run sandboxed first"
        );

        let user_data = lines
            .iter()
            .find_map(|l| l.strip_prefix("--user-data-dir="))
            .expect("missing --user-data-dir flag");
        let staged_pdf = lines
            .iter()
            .find_map(|l| l.strip_prefix("--print-to-pdf="))
            .expect("missing --print-to-pdf flag");

        assert_ne!(
            Path::new(staged_pdf),
            out_pdf.as_path(),
            "Chrome must write to private staging path, not destination path"
        );
        let private_dir = Path::new(staged_pdf)
            .parent()
            .expect("staging pdf parent dir");
        assert_eq!(
            Path::new(user_data).parent(),
            Some(private_dir),
            "profile dir and staging PDF must share the private temp dir"
        );
        assert!(
            !private_dir.exists(),
            "private temp dir must be cleaned up after render"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn pdf_renderer_keeps_the_sandbox_on_after_an_unrelated_failure() {
        let dir = make_test_dir("sandbox-kept");
        let calls_file = dir.join("calls.log");
        let fake_chrome = dir.join("fake-chrome.sh");
        write_fake_chrome(
            &fake_chrome,
            &format!(
                "#!/bin/sh\necho \"$*\" >> \"{}\"\necho 'GPU process crashed' >&2\nexit 1\n",
                calls_file.display()
            ),
        );

        let err = render_report_pdf_internal(
            &fake_chrome,
            &sample_doc(),
            &ReportOptions::default(),
            &dir.join("out.pdf"),
            false,
            Duration::from_secs(10),
        )
        .expect_err("a crash must not be hidden");
        assert!(err.to_string().contains("GPU process crashed"), "{err}");

        let calls = fs::read_to_string(&calls_file).expect("read calls");
        assert_eq!(calls.lines().count(), 2, "both headless modes run once");
        assert!(!calls.contains(NO_SANDBOX_ARG));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn pdf_renderer_turns_the_sandbox_off_after_a_sandbox_error() {
        let dir = make_test_dir("sandbox-fallback");
        let calls_file = dir.join("calls.log");
        let fake_chrome = dir.join("fake-chrome.sh");
        let script = format!(
            r#"#!/bin/sh
calls="{}"
has_no_sandbox=0
out=""
for arg in "$@"; do
  case "$arg" in
    --no-sandbox) has_no_sandbox=1 ;;
    --print-to-pdf=*) out="${{arg#--print-to-pdf=}}" ;;
  esac
done
printf '%s\n' "$has_no_sandbox" >> "$calls"
if [ "$has_no_sandbox" -eq 0 ]; then
  echo "[1:1:0101/000000.000:FATAL:zygote_host_impl_linux.cc(128)] No usable sandbox!" >&2
  exit 1
fi
printf '%%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%%%EOF\n' > "$out"
exit 0
"#,
            calls_file.display()
        );
        write_fake_chrome(&fake_chrome, &script);

        let out_pdf = dir.join("sandbox-fallback.pdf");
        let size = render_report_pdf_internal(
            &fake_chrome,
            &sample_doc(),
            &ReportOptions::default(),
            &out_pdf,
            false,
            Duration::from_secs(10),
        )
        .expect("fallback to --no-sandbox should succeed");
        assert!(size >= 10);

        let calls_raw = fs::read_to_string(&calls_file).expect("read calls");
        let calls: Vec<&str> = calls_raw.lines().map(str::trim).collect();
        assert_eq!(calls, ["0", "1"], "one blocked start, then no sandbox");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn pdf_renderer_rejects_stale_preexisting_destination_pdf() {
        let dir = make_test_dir("stale-dest");
        let out_pdf = dir.join("existing.pdf");
        let stale_bytes = b"%PDF-1.4\n% stale preexisting file\n%%EOF\n";
        fs::write(&out_pdf, stale_bytes).expect("seed stale destination PDF");

        // Fake Chrome exits 0 without writing any staging PDF
        let noop_chrome = dir.join("noop-chrome.sh");
        write_fake_chrome(&noop_chrome, "#!/bin/sh\nexit 0\n");

        let err = render_report_pdf_internal(
            &noop_chrome,
            &sample_doc(),
            &ReportOptions::default(),
            &out_pdf,
            true,
            Duration::from_secs(10),
        )
        .expect_err("stale preexisting destination PDF must never cause a false positive");
        assert!(matches!(err, ExportError::PdfRenderFailed(_)));
        assert_eq!(
            fs::read(&out_pdf).expect("read untouched dest"),
            stale_bytes
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn pdf_renderer_enforces_timeout_and_kills_hung_process() {
        let dir = make_test_dir("timeout");
        let staged_path_log = dir.join("staged.log");
        let hung_chrome = dir.join("hung-chrome.sh");
        let script = format!(
            r#"#!/bin/sh
for arg in "$@"; do
  case "$arg" in
    --print-to-pdf=*) printf '%s\n' "${{arg#--print-to-pdf=}}" > "{}" ;;
  esac
done
exec sleep 30
"#,
            staged_path_log.display()
        );
        write_fake_chrome(&hung_chrome, &script);

        let out_pdf = dir.join("hung.pdf");
        let started = Instant::now();
        let err = render_report_pdf_internal(
            &hung_chrome,
            &sample_doc(),
            &ReportOptions::default(),
            &out_pdf,
            true,
            Duration::from_millis(250),
        )
        .expect_err("hung Chrome process must time out");
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(5),
            "timeout enforcement took too long: {elapsed:?}"
        );
        match err {
            ExportError::PdfRenderFailed(msg) => {
                assert!(msg.contains("timed out"), "unexpected error: {msg}");
            }
            other => panic!("expected PdfRenderFailed, got {other:?}"),
        }
        assert!(!out_pdf.exists());

        if let Ok(staged) = fs::read_to_string(&staged_path_log)
            && let Some(private_dir) = Path::new(staged.trim()).parent()
        {
            assert!(
                !private_dir.exists(),
                "private temp dir must be cleaned up after timeout"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
