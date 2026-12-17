//! Direct headless Chrome PDF renderer built on the single-file HTML report engine.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::html_report::render_report_html;
use crate::{ExportError, ReportDocument, ReportOptions};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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

    let tmp_html = unique_temp_html_path();
    fs::write(&tmp_html, html.as_bytes())?;
    let _cleanup = TempFileGuard(tmp_html.clone());

    let file_url = path_to_file_url(&tmp_html);
    let pdf_arg = format!("--print-to-pdf={}", abs_pdf_path.display());

    let first = run_chrome_print(chrome_bin, "--headless=new", &pdf_arg, &file_url)?;
    let final_output = if first.status.success() && is_valid_pdf_file(&abs_pdf_path) {
        first
    } else {
        let fallback = run_chrome_print(chrome_bin, "--headless", &pdf_arg, &file_url)?;
        if fallback.status.success() {
            fallback
        } else {
            let first_err = String::from_utf8_lossy(&first.stderr).trim().to_string();
            let fallback_err = String::from_utf8_lossy(&fallback.stderr).trim().to_string();
            let msg = if !fallback_err.is_empty() {
                fallback_err
            } else if !first_err.is_empty() {
                first_err
            } else {
                format!(
                    "Chrome exited with status {:?} (fallback {:?})",
                    first.status.code(),
                    fallback.status.code()
                )
            };
            return Err(ExportError::PdfRenderFailed(msg));
        }
    };

    if !final_output.status.success() {
        let stderr = String::from_utf8_lossy(&final_output.stderr)
            .trim()
            .to_string();
        return Err(ExportError::PdfRenderFailed(if stderr.is_empty() {
            format!("Chrome exited with status {:?}", final_output.status.code())
        } else {
            stderr
        }));
    }

    if !is_valid_pdf_file(&abs_pdf_path) {
        return Err(ExportError::PdfRenderFailed(
            "Chrome completed without producing a valid %PDF- file".to_string(),
        ));
    }

    let meta = fs::metadata(&abs_pdf_path)?;
    let len = usize::try_from(meta.len()).map_err(|_| {
        ExportError::PdfRenderFailed("generated PDF size exceeds platform usize".to_string())
    })?;
    Ok(len)
}

fn run_chrome_print(
    chrome_bin: &Path,
    headless_flag: &str,
    pdf_arg: &str,
    file_url: &str,
) -> Result<std::process::Output, ExportError> {
    Command::new(chrome_bin)
        .arg(headless_flag)
        .arg("--disable-gpu")
        .arg("--no-sandbox")
        .arg("--no-pdf-header-footer")
        .arg(pdf_arg)
        .arg("--virtual-time-budget=2000")
        .arg(file_url)
        .output()
        .map_err(|err| {
            ExportError::PdfRenderFailed(format!(
                "failed to launch {}: {err}",
                chrome_bin.display()
            ))
        })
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

fn unique_temp_html_path() -> PathBuf {
    let pid = std::process::id();
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("ag-crawl-report-{pid}-{seq}-{nanos}.html"))
}

fn path_to_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let normalized = raw.replace('\\', "/");
    let mut encoded = String::with_capacity(normalized.len() + 12);
    encoded.push_str("file://");
    if !normalized.starts_with('/') {
        encoded.push('/');
    }
    for byte in normalized.as_bytes() {
        let ch = *byte;
        if ch.is_ascii_alphanumeric() || matches!(ch, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            encoded.push(ch as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{ch:02X}");
        }
    }
    encoded
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ReportScope, ReportTone};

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

    #[test]
    fn path_to_file_url_encodes_spaces_and_special_chars() {
        let p = Path::new("/tmp/my report #1/file 100%.html");
        let url = path_to_file_url(p);
        assert_eq!(url, "file:///tmp/my%20report%20%231/file%20100%25.html");
    }

    #[cfg(unix)]
    #[test]
    fn pdf_renderer_handles_fallback_and_validates_pdf_header() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "crawl-export-pdf-unit-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");

        // Fake Chrome that fails on --headless=new and writes a valid %PDF- on --headless
        let fake_chrome = dir.join("fake-chrome.sh");
        let script = r#"#!/usr/bin/env sh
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
"#;
        fs::write(&fake_chrome, script).expect("write fake chrome");
        fs::set_permissions(&fake_chrome, fs::Permissions::from_mode(0o755))
            .expect("chmod fake chrome");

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
        let bad_script = r#"#!/usr/bin/env sh
for arg in "$@"; do
  case "$arg" in
    --print-to-pdf=*) out="${arg#--print-to-pdf=}" ;;
  esac
done
printf 'NOT_A_PDF' > "$out"
exit 0
"#;
        fs::write(&bad_chrome, bad_script).expect("write bad chrome");
        fs::set_permissions(&bad_chrome, fs::Permissions::from_mode(0o755))
            .expect("chmod bad chrome");

        let bad_pdf = dir.join("bad.pdf");
        let err = render_report_pdf_with_binary(
            &bad_chrome,
            &sample_doc(),
            &ReportOptions::default(),
            &bad_pdf,
        )
        .expect_err("non-PDF output must fail");
        assert!(matches!(err, ExportError::PdfRenderFailed(_)));

        let _ = fs::remove_dir_all(&dir);
    }
}
