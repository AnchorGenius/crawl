use crate::content_types::{ContentAnalysis, ContentSection, SectionDiff};

/// Enrich a DOM-extracted `ContentAnalysis` with deterministic structural lints,
/// passage readiness, readability stats, term alignment, and duplicate target links.
///
/// Implemented in slice `ca/2-signals`.
pub fn enrich_content_signals(
    _analysis: &mut ContentAnalysis,
    _page_title: Option<&str>,
    _page_h1: Option<&str>,
) {
}

/// Deterministically diff two ordered section lists from consecutive crawls of the same URL.
///
/// Implemented in slice `ca/2-signals`.
pub fn diff_content_sections(
    _older: &[ContentSection],
    _newer: &[ContentSection],
) -> Vec<SectionDiff> {
    Vec::new()
}
