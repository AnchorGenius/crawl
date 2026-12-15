use crawl_engine::{ContentAnalysis, SectionDiff, TemplateContentBlueprint};
use rusqlite::Connection;

use crate::StoreError;

/// Load stored gzipped HTML for `page_id` from SQLite and run deterministic content analysis.
///
/// Implemented in slice `ca/3-store`.
pub fn load_page_content_analysis(
    _conn: &Connection,
    _page_id: i64,
) -> Result<Option<ContentAnalysis>, StoreError> {
    Ok(None)
}

/// Compare the stored HTML snapshots of two historical page rows (`older_page_id` -> `newer_page_id`)
/// and return deterministic section-level diffs (`Added` / `Removed` / `Edited`).
///
/// Implemented in slice `ca/3-store`.
pub fn diff_stored_page_sections(
    _conn: &Connection,
    _older_page_id: i64,
    _newer_page_id: i64,
) -> Result<Vec<SectionDiff>, StoreError> {
    Ok(Vec::new())
}

/// Build a cross-page deterministic `TemplateContentBlueprint` across all stored HTML pages
/// belonging to `template_id` in `run_id`.
///
/// Implemented in slice `ca/3-store`.
pub fn build_template_content_blueprint(
    _conn: &Connection,
    _run_id: i64,
    template_id: &str,
) -> Result<TemplateContentBlueprint, StoreError> {
    Ok(TemplateContentBlueprint {
        template_id: template_id.to_owned(),
        ..TemplateContentBlueprint::default()
    })
}
