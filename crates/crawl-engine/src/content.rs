use std::io::Read;

use flate2::read::GzDecoder;
use scraper::{Html, Selector};
use url::Url;

use crate::charset::decode_html_body;
use crate::content_dom::extract_dom_content;
use crate::content_signals::enrich_content_signals;
use crate::content_types::ContentAnalysis;

/// Decompress a stored gzipped raw HTML snapshot and decode it to text.
///
/// `content_type` is the stored HTTP `Content-Type` header. It can name the character set, so pass
/// it whenever it is known. Returns `None` only when the gzip data itself is empty or damaged.
pub fn decompress_snapshot_html(gzip_bytes: &[u8], content_type: Option<&str>) -> Option<String> {
    if gzip_bytes.is_empty() {
        return None;
    }
    let mut raw = Vec::new();
    GzDecoder::new(gzip_bytes).read_to_end(&mut raw).ok()?;
    // Chrome wrote older JS snapshots as UTF-8, next to the charset of the original response.
    match String::from_utf8(raw) {
        Ok(html) => Some(html),
        Err(err) => Some(decode_html_body(err.as_bytes(), content_type).into_owned()),
    }
}

/// Decompress a stored gzipped raw HTML snapshot whose `Content-Type` header is not known.
pub fn decompress_snapshot_utf8(gzip_bytes: &[u8]) -> Option<String> {
    decompress_snapshot_html(gzip_bytes, None)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::compress_snapshot;

    #[test]
    fn snapshot_with_non_utf8_bytes_is_decoded() {
        let (declared, _) = compress_snapshot(b"<meta charset=iso-8859-1><h1>Ger\xE4te</h1>");
        assert!(
            decompress_snapshot_utf8(&declared)
                .expect("declared charset")
                .contains("<h1>Ger\u{e4}te</h1>")
        );

        let (undeclared, _) = compress_snapshot(b"<h1>Ger\xE4te</h1>");
        assert_eq!(
            decompress_snapshot_utf8(&undeclared).as_deref(),
            Some("<h1>Ger\u{fffd}te</h1>")
        );
        assert_eq!(
            decompress_snapshot_html(&undeclared, Some("text/html; charset=windows-1252"))
                .as_deref(),
            Some("<h1>Ger\u{e4}te</h1>")
        );
    }

    #[test]
    fn empty_or_damaged_snapshot_returns_none() {
        assert!(decompress_snapshot_utf8(b"").is_none());
        assert!(decompress_snapshot_utf8(b"not gzip").is_none());
    }

    #[test]
    fn content_analysis_uses_base_href_for_links_and_images() {
        let url = Url::parse("https://shop.test/de/list/page.html").expect("url");
        let analyze = |base: &str| {
            let html = format!(
                "<head><base href=\"{base}\"></head><body><h1>Shop</h1><p>\
                 <a href=\"item\">Item</a> <img src=\"img/a.jpg\"></p></body>"
            );
            analyze_content_html(&html, &url, false)
        };

        let same_host = analyze("/app/");
        let link = &same_host.sections[0].links[0];
        assert_eq!(link.target_url, "https://shop.test/app/item");
        assert!(link.is_internal);
        assert_eq!(same_host.missing_alt_images[0].src, "/app/img/a.jpg");

        let other_host = analyze("https://cdn.test/x/");
        let link = &other_host.sections[0].links[0];
        assert_eq!(link.target_url, "https://cdn.test/x/item");
        assert!(!link.is_internal);
        assert_eq!(
            other_host.missing_alt_images[0].src,
            "https://cdn.test/x/img/a.jpg"
        );
    }
}
