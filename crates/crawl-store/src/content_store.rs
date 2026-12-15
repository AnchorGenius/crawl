use std::collections::{HashMap, HashSet};

use crawl_engine::{
    ContentAnalysis, SectionDiff, TemplateContentBlueprint, TemplatePageOutlier,
    TemplateSectionConsensus,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::StoreError;

const MAX_BLUEPRINT_PAGES: usize = 120;
const MAX_CONSENSUS_HEADINGS: usize = 10;
const MAX_OUTLIER_PAGES: usize = 12;

/// Load stored gzipped HTML for `page_id` from SQLite and run deterministic content analysis.
pub fn load_page_content_analysis(
    conn: &Connection,
    page_id: i64,
) -> Result<Option<ContentAnalysis>, StoreError> {
    let row: Option<(String, String, Option<Vec<u8>>)> = conn
        .query_row(
            "SELECT url, final_url, raw_html_gzip FROM pages WHERE id = ?1",
            params![page_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;

    let Some((url, final_url, raw_html_gzip)) = row else {
        return Ok(None);
    };

    if let Some(bytes) = raw_html_gzip
        && let Some(html) = crawl_engine::decompress_snapshot_utf8(&bytes)
        && let Some(parsed_url) = final_url.parse().ok().or_else(|| url.parse().ok())
    {
        return Ok(Some(crawl_engine::analyze_content_html(
            &html,
            &parsed_url,
            false,
        )));
    }

    Ok(Some(ContentAnalysis {
        url,
        has_source_html: false,
        ..ContentAnalysis::default()
    }))
}

/// Compare the stored HTML snapshots of two historical page rows (`older_page_id` -> `newer_page_id`)
/// and return deterministic section-level diffs (`Added` / `Removed` / `Edited`).
pub fn diff_stored_page_sections(
    conn: &Connection,
    older_page_id: i64,
    newer_page_id: i64,
) -> Result<Vec<SectionDiff>, StoreError> {
    let older = load_page_content_analysis(conn, older_page_id)?;
    let newer = load_page_content_analysis(conn, newer_page_id)?;

    match (older, newer) {
        (Some(old_ca), Some(new_ca)) if old_ca.has_source_html && new_ca.has_source_html => {
            Ok(crawl_engine::diff_content_sections(
                &old_ca.sections,
                &new_ca.sections,
            ))
        }
        _ => Ok(Vec::new()),
    }
}

/// Build a cross-page deterministic `TemplateContentBlueprint` across all stored HTML pages
/// belonging to `template_id` in `run_id`.
pub fn build_template_content_blueprint(
    conn: &Connection,
    run_id: i64,
    template_id: &str,
) -> Result<TemplateContentBlueprint, StoreError> {
    let flat_root = if template_id == "CORE (/)" || template_id == "/:slug" {
        is_flat_root_run(conn, run_id)?
    } else {
        false
    };

    let mut stmt = conn.prepare(
        "SELECT id, url
         FROM pages
         WHERE run_id = ?1
           AND status_code >= 200
           AND status_code < 300
           AND raw_html_gzip IS NOT NULL
           AND (content_type IS NULL OR LOWER(content_type) LIKE '%html%')
         ORDER BY word_count DESC, id ASC",
    )?;
    let candidates = stmt
        .query_map(params![run_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut analyzed_pages: Vec<(i64, String, ContentAnalysis)> = Vec::new();
    for (page_id, url) in candidates {
        if !crate::sounding::url_matches_template(&url, template_id, flat_root) {
            continue;
        }
        if let Some(analysis) = load_page_content_analysis(conn, page_id)?
            && analysis.has_source_html
        {
            analyzed_pages.push((page_id, url, analysis));
            if analyzed_pages.len() >= MAX_BLUEPRINT_PAGES {
                break;
            }
        }
    }

    Ok(assemble_template_blueprint(template_id, &analyzed_pages))
}

pub(crate) fn is_flat_root_run(conn: &Connection, run_id: i64) -> Result<bool, StoreError> {
    let mut stmt = conn.prepare("SELECT url FROM pages WHERE run_id = ?1")?;
    let urls = stmt
        .query_map(params![run_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let single_count = urls
        .iter()
        .filter(|u| crate::sounding::classify_url_template(u).0 == "__ROOT_SINGLE__")
        .count();
    Ok(single_count > 12)
}

#[derive(Default)]
struct HeadingAggregate {
    present_pages: usize,
    total_words: u64,
    display_counts: HashMap<String, usize>,
}

fn normalize_heading_key(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn clean_display_heading(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn median_u32(values: &mut [u32]) -> u32 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        ((u64::from(values[mid - 1]) + u64::from(values[mid])) / 2) as u32
    }
}

fn median_u8(values: &mut [u8]) -> u8 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        ((u16::from(values[mid - 1]) + u16::from(values[mid])) / 2) as u8
    }
}

fn median_f32(values: &mut [f32]) -> f32 {
    let mut finite: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() {
        return 0.0;
    }
    finite.sort_by(f32::total_cmp);
    let mid = finite.len() / 2;
    if finite.len() % 2 == 1 {
        finite[mid]
    } else {
        (finite[mid - 1] + finite[mid]) / 2.0
    }
}

/// Pure, unit-testable builder for cross-page template consensus headings, medians, and outliers.
pub fn assemble_template_blueprint(
    template_id: &str,
    pages: &[(i64, String, ContentAnalysis)],
) -> TemplateContentBlueprint {
    let total_pages = pages.len();
    if total_pages == 0 {
        return TemplateContentBlueprint {
            template_id: template_id.to_owned(),
            ..TemplateContentBlueprint::default()
        };
    }

    let mut body_words: Vec<u32> = pages.iter().map(|(_, _, a)| a.body_words).collect();
    let mut signal_ratios: Vec<u8> = pages.iter().map(|(_, _, a)| a.signal_ratio_pct).collect();
    let mut flesch_scores: Vec<f32> = pages
        .iter()
        .map(|(_, _, a)| a.readability.flesch_reading_ease)
        .collect();

    let median_body_words = median_u32(&mut body_words);
    let median_signal_ratio_pct = median_u8(&mut signal_ratios);
    let median_flesch = median_f32(&mut flesch_scores);

    let mut per_page_headings: Vec<HashSet<(u8, String)>> = Vec::with_capacity(total_pages);
    let mut aggregates: HashMap<(u8, String), HeadingAggregate> = HashMap::new();

    for (_, _, analysis) in pages {
        let mut page_seen: HashSet<(u8, String)> = HashSet::new();
        for sec in &analysis.sections {
            if sec.level != 2 && sec.level != 3 {
                continue;
            }
            let normalized = normalize_heading_key(&sec.heading_text);
            if normalized.is_empty() {
                continue;
            }
            let key = (sec.level, normalized);
            if !page_seen.insert(key.clone()) {
                continue;
            }
            let display = clean_display_heading(&sec.heading_text);
            let agg = aggregates.entry(key).or_default();
            agg.present_pages += 1;
            agg.total_words += u64::from(sec.word_count);
            *agg.display_counts.entry(display).or_insert(0) += 1;
        }
        per_page_headings.push(page_seen);
    }

    let min_pages = if total_pages >= 2 { 2 } else { 1 };
    let mut consensus_headings: Vec<TemplateSectionConsensus> = aggregates
        .into_iter()
        .filter_map(|((level, normalized_heading), agg)| {
            if agg.present_pages < min_pages {
                return None;
            }
            let min_pct = if level == 3 { 70 } else { 60 };
            if agg.present_pages * 100 < min_pct * total_pages {
                return None;
            }
            let coverage_pct =
                ((agg.present_pages * 100 + total_pages / 2) / total_pages).min(100) as u8;
            let avg_words = (agg.total_words / agg.present_pages as u64) as u32;
            let display_heading = agg
                .display_counts
                .into_iter()
                .max_by(|(a_str, a_cnt), (b_str, b_cnt)| {
                    a_cnt.cmp(b_cnt).then_with(|| b_str.cmp(a_str))
                })
                .map(|(s, _)| s)
                .unwrap_or_else(|| normalized_heading.clone());

            Some(TemplateSectionConsensus {
                normalized_heading,
                display_heading,
                level,
                present_pages: agg.present_pages,
                total_pages,
                coverage_pct,
                avg_words,
            })
        })
        .collect();

    consensus_headings.sort_by(|a, b| {
        b.coverage_pct
            .cmp(&a.coverage_pct)
            .then_with(|| b.avg_words.cmp(&a.avg_words))
            .then_with(|| a.level.cmp(&b.level))
            .then_with(|| a.normalized_heading.cmp(&b.normalized_heading))
    });
    consensus_headings.truncate(MAX_CONSENSUS_HEADINGS);

    let required_headings: Vec<&TemplateSectionConsensus> = consensus_headings
        .iter()
        .filter(|h| h.coverage_pct >= 70)
        .collect();

    let mut outliers: Vec<TemplatePageOutlier> = Vec::new();
    for ((page_id, url, analysis), page_set) in pages.iter().zip(per_page_headings.iter()) {
        let missing_headings: Vec<String> = required_headings
            .iter()
            .filter(|req| !page_set.contains(&(req.level, req.normalized_heading.clone())))
            .map(|req| req.display_heading.clone())
            .collect();

        let is_thin = median_body_words >= 150 && analysis.body_words < (median_body_words / 2);
        let is_low_signal =
            u16::from(analysis.signal_ratio_pct) + 20 < u16::from(median_signal_ratio_pct);

        if !missing_headings.is_empty() || is_thin || is_low_signal {
            outliers.push(TemplatePageOutlier {
                page_id: *page_id,
                url: url.clone(),
                body_words: analysis.body_words,
                signal_ratio_pct: analysis.signal_ratio_pct,
                missing_headings,
            });
        }
    }

    outliers.sort_by(|a, b| {
        b.missing_headings
            .len()
            .cmp(&a.missing_headings.len())
            .then_with(|| a.body_words.cmp(&b.body_words))
            .then_with(|| a.page_id.cmp(&b.page_id))
    });
    outliers.truncate(MAX_OUTLIER_PAGES);

    TemplateContentBlueprint {
        template_id: template_id.to_owned(),
        analyzed_pages: total_pages,
        median_body_words,
        median_signal_ratio_pct,
        median_flesch,
        consensus_headings,
        outliers,
    }
}

#[cfg(test)]
mod tests {
    use crawl_engine::{ContentSection, CrawledPage, ReadabilityStats};

    use super::*;
    use crate::CrawlStore;

    fn make_section(order: usize, level: u8, heading: &str, words: u32) -> ContentSection {
        ContentSection {
            order,
            level,
            heading_text: heading.to_owned(),
            word_count: words,
            ..ContentSection::default()
        }
    }

    fn make_analysis(
        url: &str,
        body_words: u32,
        signal_ratio_pct: u8,
        flesch: f32,
        headings: &[(u8, &str, u32)],
    ) -> ContentAnalysis {
        let sections = headings
            .iter()
            .enumerate()
            .map(|(i, (lvl, txt, w))| make_section(i + 1, *lvl, txt, *w))
            .collect();
        ContentAnalysis {
            url: url.to_owned(),
            body_words,
            signal_ratio_pct,
            sections,
            readability: ReadabilityStats {
                flesch_reading_ease: flesch,
                ..ReadabilityStats::default()
            },
            has_source_html: true,
            ..ContentAnalysis::default()
        }
    }

    #[test]
    fn assemble_template_blueprint_computes_medians_consensus_and_outliers() {
        let pages = vec![
            (
                1,
                "https://example.test/software/alpha".to_owned(),
                make_analysis(
                    "https://example.test/software/alpha",
                    600,
                    80,
                    65.0,
                    &[
                        (1, "Alpha", 40),
                        (2, "Overview", 150),
                        (2, "Overview", 150), // duplicate on same page must not double-vote
                        (2, "Key Features", 220),
                        (2, "Installation", 140),
                        (3, "Docker Setup", 90),
                        (2, "Changelog", 100),
                    ],
                ),
            ),
            (
                2,
                "https://example.test/software/beta".to_owned(),
                make_analysis(
                    "https://example.test/software/beta",
                    640,
                    82,
                    68.0,
                    &[
                        (1, "Beta", 45),
                        (2, "Overview", 170),
                        (2, "Key Features", 240),
                        (2, "Installation", 160),
                        (3, "Docker Setup", 80),
                        (2, "Changelog", 90),
                    ],
                ),
            ),
            (
                3,
                "https://example.test/software/gamma".to_owned(),
                make_analysis(
                    "https://example.test/software/gamma",
                    580,
                    78,
                    62.0,
                    &[
                        (1, "Gamma", 30),
                        (2, "overview ", 140), // lowercase variant
                        (2, "Key Features", 200),
                        (2, "Installation", 120),
                        (3, "Docker Setup", 70),
                        (2, "Changelog", 80),
                    ],
                ),
            ),
            (
                4,
                "https://example.test/software/delta".to_owned(),
                make_analysis(
                    "https://example.test/software/delta",
                    560,
                    50, // low signal ratio: 50 + 20 < 78
                    60.0,
                    &[
                        (1, "Delta", 30),
                        (2, "Overview", 140),
                        (2, "Key Features", 180),
                        (3, "Docker Setup", 80),
                        (3, "FAQ", 60),
                    ],
                ),
            ),
            (
                5,
                "https://example.test/software/thin".to_owned(),
                make_analysis(
                    "https://example.test/software/thin",
                    180, // thin body: 180 < 580 / 2
                    76,
                    70.0,
                    &[
                        (1, "Thin", 20),
                        (2, "Overview", 100),
                        (2, "Installation", 60),
                        (3, "FAQ", 40),
                    ],
                ),
            ),
        ];

        let bp = assemble_template_blueprint("/software/*", &pages);
        assert_eq!(bp.template_id, "/software/*");
        assert_eq!(bp.analyzed_pages, 5);
        // Sorted body_words: [180, 560, 580, 600, 640] -> median 580
        assert_eq!(bp.median_body_words, 580);
        // Sorted signal_ratio_pct: [50, 76, 78, 80, 82] -> median 78
        assert_eq!(bp.median_signal_ratio_pct, 78);
        // Sorted flesch: [60.0, 62.0, 65.0, 68.0, 70.0] -> median 65.0
        assert!((bp.median_flesch - 65.0).abs() < 0.01);

        // Consensus headings:
        // - H2 "Overview": 5/5 = 100% (display "Overview", not "overview")
        // - H2 "Key Features": 4/5 = 80%, avg 210
        // - H2 "Installation": 4/5 = 80%, avg 120
        // - H3 "Docker Setup": 4/5 = 80% (>= 70% threshold for H3), avg 80
        // - H2 "Changelog": 3/5 = 60% (>= 60% threshold for H2)
        // - H3 "FAQ": 2/5 = 40% (excluded)
        assert_eq!(bp.consensus_headings.len(), 5);
        assert_eq!(bp.consensus_headings[0].display_heading, "Overview");
        assert_eq!(bp.consensus_headings[0].coverage_pct, 100);
        assert_eq!(bp.consensus_headings[0].present_pages, 5);

        assert_eq!(bp.consensus_headings[1].display_heading, "Key Features");
        assert_eq!(bp.consensus_headings[1].coverage_pct, 80);
        assert_eq!(bp.consensus_headings[1].avg_words, 210);

        assert_eq!(bp.consensus_headings[2].display_heading, "Installation");
        assert_eq!(bp.consensus_headings[2].coverage_pct, 80);

        assert_eq!(bp.consensus_headings[3].display_heading, "Docker Setup");
        assert_eq!(bp.consensus_headings[3].level, 3);
        assert_eq!(bp.consensus_headings[3].coverage_pct, 80);

        assert_eq!(bp.consensus_headings[4].display_heading, "Changelog");
        assert_eq!(bp.consensus_headings[4].coverage_pct, 60);

        // Outliers:
        // - Page 5 (thin): missing Key Features & Docker Setup (2 missing >= 70% headings) + thin body -> first!
        // - Page 4 (delta): missing Installation (1 missing >= 70% heading) + low signal ratio -> second!
        // - Pages 1, 2, 3 have all >= 70% headings, healthy body words & signal ratio -> not outliers.
        assert_eq!(bp.outliers.len(), 2);
        assert_eq!(bp.outliers[0].page_id, 5);
        assert_eq!(bp.outliers[0].missing_headings.len(), 2);
        assert!(
            bp.outliers[0]
                .missing_headings
                .contains(&"Key Features".to_owned())
        );
        assert!(
            bp.outliers[0]
                .missing_headings
                .contains(&"Docker Setup".to_owned())
        );

        assert_eq!(bp.outliers[1].page_id, 4);
        assert_eq!(
            bp.outliers[1].missing_headings,
            vec!["Installation".to_owned()]
        );
    }

    #[test]
    fn load_page_content_analysis_handles_gzip_missing_snapshot_and_missing_row() {
        let mut store = CrawlStore::open_in_memory().expect("store");
        let run_id = store.create_run("https://example.test/").expect("run");

        let html = "<!doctype html><html><head><title>Test Product</title></head>\
            <body><main><h1>Test Product</h1><h2>Overview</h2><p>Detailed product overview copy.</p></main></body></html>";
        let (gzip, sha) = crawl_engine::parser::compress_snapshot(html.as_bytes());

        let page_with_html = CrawledPage {
            url: "https://example.test/products/shoe".into(),
            final_url: "https://example.test/products/shoe".into(),
            status_code: 200,
            content_type: Some("text/html; charset=utf-8".into()),
            redirect_chain: Vec::new(),
            depth: 1,
            title: Some("Test Product".into()),
            meta_description: None,
            canonical_url: None,
            robots_meta: None,
            h1: Some("Test Product".into()),
            heading_count: 2,
            word_count: 100,
            internal_links_count: 0,
            external_links_count: 0,
            images_count: 0,
            images_missing_alt: 0,
            json_ld_types: Vec::new(),
            links: Vec::new(),
            issues: Vec::new(),
            response_time_ms: 80,
            raw_html_gzip: Some(gzip),
            raw_html_sha256: Some(sha),
            fetched_at_unix_ms: 1_765_000_000_000,
        };
        let mut page_without_html = page_with_html.clone();
        page_without_html.url = "https://example.test/products/no-snapshot".into();
        page_without_html.final_url = page_without_html.url.clone();
        page_without_html.raw_html_gzip = None;
        page_without_html.raw_html_sha256 = None;

        let id_with_html = store.record_page(run_id, &page_with_html).expect("insert 1");
        let id_without_html = store
            .record_page(run_id, &page_without_html)
            .expect("insert 2");

        let loaded = store
            .page_content_analysis(id_with_html)
            .expect("query 1")
            .expect("row 1 exists");
        assert!(loaded.has_source_html);
        assert_eq!(loaded.url, "https://example.test/products/shoe");

        let no_snap = store
            .page_content_analysis(id_without_html)
            .expect("query 2")
            .expect("row 2 exists");
        assert!(!no_snap.has_source_html);
        assert_eq!(no_snap.url, "https://example.test/products/no-snapshot");

        let missing = store.page_content_analysis(999_999).expect("query missing");
        assert!(missing.is_none());

        // Template blueprint scans only pages with stored HTML in the requested template.
        let bp = store
            .template_content_blueprint(run_id, "/products/*")
            .expect("blueprint");
        assert_eq!(bp.template_id, "/products/*");
        assert_eq!(bp.analyzed_pages, 1);
    }
}
