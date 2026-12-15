use url::Url;

use crate::content_types::ContentAnalysis;

/// Extract deterministic DOM content boundary, heading/section tree, per-section links,
/// structured elements, and chrome-polluted headings from raw HTML.
///
/// Implemented in slice `ca/1-parser`.
pub fn extract_dom_content(
    _html: &str,
    final_url: &Url,
    _include_subdomains: bool,
) -> ContentAnalysis {
    ContentAnalysis {
        url: final_url.to_string(),
        has_source_html: true,
        ..ContentAnalysis::default()
    }
}
