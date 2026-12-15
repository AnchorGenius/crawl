use std::io::Read;

use flate2::read::GzDecoder;
use scraper::{Html, Selector};
use url::Url;

use crate::content_dom::extract_dom_content;
use crate::content_signals::enrich_content_signals;
use crate::content_types::ContentAnalysis;

/// Decompress a stored gzipped raw HTML snapshot back to UTF-8 text.
pub fn decompress_snapshot_utf8(gzip_bytes: &[u8]) -> Option<String> {
    if gzip_bytes.is_empty() {
        return None;
    }
    let mut decoder = GzDecoder::new(gzip_bytes);
    let mut out = String::new();
    decoder.read_to_string(&mut out).ok()?;
    Some(out)
}

/// Run the full deterministic content analysis pipeline (DOM extraction + signals/lints/readability/terms)
/// over raw HTML without performing any network I/O or LLM calls.
pub fn analyze_content_html(
    html: &str,
    final_url: &Url,
    include_subdomains: bool,
) -> ContentAnalysis {
    let mut analysis = extract_dom_content(html, final_url, include_subdomains);
    let doc = Html::parse_document(html);
    let title = Selector::parse("title")
        .ok()
        .and_then(|sel| doc.select(&sel).next())
        .map(|el| {
            el.text()
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|s| !s.is_empty());
    let h1 = analysis
        .sections
        .iter()
        .find(|s| s.level == 1)
        .map(|s| s.heading_text.clone());
    enrich_content_signals(&mut analysis, title.as_deref(), h1.as_deref());
    analysis
}
