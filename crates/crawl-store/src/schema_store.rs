use std::collections::{HashMap, HashSet};

use crawl_engine::{
    SchemaDiff, SchemaEntityStatus, SchemaPropStatus, SchemaSeverity, StructuredDataAnalysis,
    TemplateSchemaBlueprint, TemplateSchemaOutlier, TemplateSchemaTypeCoverage,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::StoreError;

const MAX_SCHEMA_BLUEPRINT_PAGES: usize = 120;
const MAX_SCHEMA_TYPES: usize = 16;
const MAX_COMMON_MISSING_FIELDS: usize = 10;
const MAX_SCHEMA_OUTLIERS: usize = 12;

/// Load stored gzipped HTML for `page_id` from SQLite and run deterministic structured data analysis.
pub fn load_page_structured_data(
    conn: &Connection,
    page_id: i64,
) -> Result<Option<StructuredDataAnalysis>, StoreError> {
    type SnapshotRow = (String, String, Option<String>, Option<Vec<u8>>);
    let row: Option<SnapshotRow> = conn
        .query_row(
            "SELECT url, final_url, content_type, raw_html_gzip FROM pages WHERE id = ?1",
            params![page_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;

    let Some((url, final_url, content_type, raw_html_gzip)) = row else {
        return Ok(None);
    };

    if let Some(bytes) = raw_html_gzip
        && let Some(html) =
            crawl_engine::decompress_snapshot_html(&bytes, content_type.as_deref())
        && let Some(parsed_url) = final_url.parse().ok().or_else(|| url.parse().ok())
    {
        return Ok(Some(crawl_engine::analyze_structured_data_html(
            &html,
            &parsed_url,
        )));
    }

    Ok(Some(StructuredDataAnalysis {
        url,
        has_source_html: false,
        ..StructuredDataAnalysis::default()
    }))
}

/// Compare the stored HTML snapshots of two historical page rows (`older_page_id` -> `newer_page_id`)
/// and return deterministic structured data diffs.
pub fn diff_stored_page_structured_data(
    conn: &Connection,
    older_page_id: i64,
    newer_page_id: i64,
) -> Result<Vec<SchemaDiff>, StoreError> {
    let older = load_page_structured_data(conn, older_page_id)?;
    let newer = load_page_structured_data(conn, newer_page_id)?;

    match (older, newer) {
        (Some(old_sd), Some(new_sd)) if old_sd.has_source_html && new_sd.has_source_html => {
            Ok(crawl_engine::diff_structured_data(&old_sd, &new_sd))
        }
        _ => Ok(Vec::new()),
    }
}

/// Build a cross-page deterministic `TemplateSchemaBlueprint` across stored 2xx HTML pages
/// belonging to `template_id` in `run_id`.
pub fn build_template_schema_blueprint(
    conn: &Connection,
    run_id: i64,
    template_id: &str,
) -> Result<TemplateSchemaBlueprint, StoreError> {
    let assignment = crate::sounding::load_template_assignment(conn, run_id)?;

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

    let mut analyzed_pages: Vec<(i64, String, StructuredDataAnalysis)> = Vec::new();
    for (page_id, url) in candidates {
        if !assignment.url_matches_template(&url, template_id) {
            continue;
        }
        if let Some(analysis) = load_page_structured_data(conn, page_id)?
            && analysis.has_source_html
        {
            analyzed_pages.push((page_id, url, analysis));
            if analyzed_pages.len() >= MAX_SCHEMA_BLUEPRINT_PAGES {
                break;
            }
        }
    }

    Ok(assemble_template_schema_blueprint(
        template_id,
        &analyzed_pages,
    ))
}

#[derive(Default)]
struct TypeCoverageAgg {
    pages_present: usize,
    pages_eligible: usize,
    pages_with_errors: usize,
}

fn trim_reason(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = cleaned.chars().take(max_chars).collect();
    if cleaned.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

/// Pure, unit-testable builder for cross-page template schema coverage, missing fields, and outliers.
pub fn assemble_template_schema_blueprint(
    template_id: &str,
    pages: &[(i64, String, StructuredDataAnalysis)],
) -> TemplateSchemaBlueprint {
    let pages_analyzed = pages.len();
    if pages_analyzed == 0 {
        return TemplateSchemaBlueprint {
            template_id: template_id.to_owned(),
            ..TemplateSchemaBlueprint::default()
        };
    }

    let mut pages_with_schema = 0usize;
    let mut pages_with_syntax_errors = 0usize;
    let mut pages_with_og_card = 0usize;
    let mut total_health = 0u64;

    let mut type_agg: HashMap<String, TypeCoverageAgg> = HashMap::new();
    let mut missing_field_counts: HashMap<String, usize> = HashMap::new();

    for (_, _, analysis) in pages {
        if !analysis.entities.is_empty() {
            pages_with_schema += 1;
        }
        if analysis.syntax_error_count > 0 {
            pages_with_syntax_errors += 1;
        }
        if analysis.social.card_completeness_pct >= 60 {
            pages_with_og_card += 1;
        }
        total_health += u64::from(analysis.health_score);

        // Count each primary_type at most once per page.
        let mut page_types: HashMap<&str, (bool, bool)> = HashMap::new();
        for entity in &analysis.entities {
            let ty = entity.primary_type.trim();
            if ty.is_empty() {
                continue;
            }
            let has_error_prop = entity
                .properties
                .iter()
                .any(|p| p.status == SchemaPropStatus::Error);
            let is_invalid = entity.status == SchemaEntityStatus::Invalid || has_error_prop;
            let is_eligible_or_clean = entity.status == SchemaEntityStatus::Eligible || !is_invalid;
            let entry = page_types.entry(ty).or_insert((false, false));
            if is_eligible_or_clean {
                entry.0 = true;
            }
            if is_invalid {
                entry.1 = true;
            }
        }

        for (ty, (has_eligible, has_invalid)) in page_types {
            let agg = type_agg.entry(ty.to_owned()).or_default();
            agg.pages_present += 1;
            if has_eligible {
                agg.pages_eligible += 1;
            }
            if has_invalid {
                agg.pages_with_errors += 1;
            }
        }

        let mut page_missing: HashSet<String> = HashSet::new();
        for rr in &analysis.rich_results {
            for field in &rr.missing_required {
                let trimmed = field.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let key = format!("{}.{trimmed}", rr.schema_type);
                if page_missing.insert(key.clone()) {
                    *missing_field_counts.entry(key).or_insert(0) += 1;
                }
            }
        }
    }

    let avg_health_score =
        ((total_health + (pages_analyzed as u64 / 2)) / pages_analyzed as u64).min(100) as u8;

    let mut type_coverage: Vec<TemplateSchemaTypeCoverage> = type_agg
        .into_iter()
        .map(|(schema_type, agg)| TemplateSchemaTypeCoverage {
            schema_type,
            pages_present: agg.pages_present,
            pages_eligible: agg.pages_eligible,
            pages_with_errors: agg.pages_with_errors,
        })
        .collect();
    type_coverage.sort_by(|a, b| {
        b.pages_present
            .cmp(&a.pages_present)
            .then_with(|| a.schema_type.cmp(&b.schema_type))
    });
    type_coverage.truncate(MAX_SCHEMA_TYPES);

    let mut common_missing_fields: Vec<(String, usize)> = missing_field_counts.into_iter().collect();
    common_missing_fields.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    common_missing_fields.truncate(MAX_COMMON_MISSING_FIELDS);

    let expected_type = type_coverage
        .first()
        .filter(|tc| tc.pages_present * 2 >= pages_analyzed)
        .map(|tc| tc.schema_type.as_str());

    let mut outliers: Vec<TemplateSchemaOutlier> = Vec::new();
    for (page_id, url, analysis) in pages {
        let first_ineligible = analysis.rich_results.iter().find(|r| !r.eligible);
        let is_outlier = analysis.syntax_error_count > 0
            || first_ineligible.is_some()
            || analysis.health_score < 75;
        if !is_outlier {
            continue;
        }

        let reason = if analysis.syntax_error_count > 0 {
            let n = analysis.syntax_error_count;
            format!("{n} JSON-LD syntax error{}", if n == 1 { "" } else { "s" })
        } else if let Some(rr) = first_ineligible {
            if let Some(missing) = rr.missing_required.first() {
                format!("Missing {}.{}", rr.schema_type, missing)
            } else if let Some(inv) = rr.invalid_fields.first() {
                format!("Invalid {}: {}", rr.schema_type, trim_reason(inv, 64))
            } else {
                format!("Ineligible {} rich result", rr.schema_type)
            }
        } else if analysis.entities.is_empty() {
            if let Some(expected) = expected_type {
                format!("No schema.org markup (template expects {expected})")
            } else {
                "No schema.org markup".to_owned()
            }
        } else if let Some(finding) = analysis
            .findings
            .iter()
            .find(|f| matches!(f.severity, SchemaSeverity::Error | SchemaSeverity::Warning))
        {
            trim_reason(&finding.message, 84)
        } else {
            format!("Low schema health ({}/100)", analysis.health_score)
        };

        outliers.push(TemplateSchemaOutlier {
            page_id: *page_id,
            url: url.clone(),
            health_score: analysis.health_score,
            reason,
        });
    }

    outliers.sort_by(|a, b| {
        a.health_score
            .cmp(&b.health_score)
            .then_with(|| a.page_id.cmp(&b.page_id))
    });
    outliers.truncate(MAX_SCHEMA_OUTLIERS);

    TemplateSchemaBlueprint {
        template_id: template_id.to_owned(),
        pages_analyzed,
        pages_with_schema,
        pages_with_syntax_errors,
        pages_with_og_card,
        avg_health_score,
        type_coverage,
        common_missing_fields,
        outliers,
    }
}

#[cfg(test)]
mod tests {
    use crawl_engine::{CrawledPage, SchemaDiffKind};

    use super::*;
    use crate::CrawlStore;

    fn page_with_html(url: &str, html: Option<&str>) -> CrawledPage {
        let (raw_html_gzip, raw_html_sha256) = match html {
            Some(doc) => {
                let (gz, sha) = crawl_engine::parser::compress_snapshot(doc.as_bytes());
                (Some(gz), Some(sha))
            }
            None => (None, None),
        };
        CrawledPage {
            url: url.to_owned(),
            final_url: url.to_owned(),
            status_code: 200,
            content_type: Some("text/html; charset=utf-8".into()),
            redirect_chain: Vec::new(),
            depth: 1,
            title: Some("Sample Page".into()),
            meta_description: None,
            canonical_url: Some(url.to_owned()),
            robots_meta: None,
            h1: Some("Sample Page".into()),
            heading_count: 2,
            word_count: 420,
            internal_links_count: 2,
            external_links_count: 0,
            images_count: 1,
            images_missing_alt: 0,
            json_ld_types: Vec::new(),
            links: Vec::new(),
            issues: Vec::new(),
            response_time_ms: 85,
            raw_html_gzip,
            raw_html_sha256,
            fetched_at_unix_ms: 1_765_000_000_000,
        }
    }

    #[test]
    fn load_page_structured_data_handles_retroactive_gzip_missing_snapshot_and_missing_row() {
        let mut store = CrawlStore::open_in_memory().expect("store");
        let run_id = store.create_run("https://example.test/").expect("run");

        let html = r#"<!doctype html><html lang="en"><head>
            <title>Trail Runner v4</title>
            <link rel="canonical" href="https://example.test/products/trail-runner-v4">
            <meta property="og:title" content="Trail Runner v4">
            <meta property="og:description" content="Waterproof trail running shoe.">
            <meta property="og:image" content="https://example.test/img/shoe.jpg">
            <meta property="og:url" content="https://example.test/products/trail-runner-v4">
            <meta property="og:type" content="product">
            <meta name="twitter:card" content="summary_large_image">
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@type": "Product",
              "name": "Trail Runner v4",
              "url": "https://example.test/products/trail-runner-v4",
              "offers": {
                "@type": "Offer",
                "price": "159.00",
                "priceCurrency": "USD",
                "availability": "https://schema.org/InStock"
              }
            }
            </script>
        </head><body><h1>Trail Runner v4</h1><p>Waterproof trail shoe.</p></body></html>"#;

        let id_with_html = store
            .record_page(
                run_id,
                &page_with_html(
                    "https://example.test/products/trail-runner-v4",
                    Some(html),
                ),
            )
            .expect("insert 1");
        let id_without_html = store
            .record_page(
                run_id,
                &page_with_html("https://example.test/products/no-snapshot", None),
            )
            .expect("insert 2");

        let loaded = store
            .page_structured_data(id_with_html)
            .expect("query 1")
            .expect("row 1 exists");
        assert!(loaded.has_source_html);
        assert_eq!(loaded.url, "https://example.test/products/trail-runner-v4");
        assert_eq!(loaded.syntax_error_count, 0);
        assert_eq!(loaded.eligible_rich_count(), 1);
        assert!(loaded.entities.iter().any(|e| e.primary_type == "Product"));
        assert_eq!(loaded.social.card_completeness_pct, 100);

        let no_snap = store
            .page_structured_data(id_without_html)
            .expect("query 2")
            .expect("row 2 exists");
        assert!(!no_snap.has_source_html);
        assert_eq!(no_snap.url, "https://example.test/products/no-snapshot");
        assert!(no_snap.entities.is_empty());

        let missing = store
            .page_structured_data(999_999)
            .expect("query missing");
        assert!(missing.is_none());
    }

    #[test]
    fn diff_stored_page_structured_data_detects_fixes_and_additions_across_runs() {
        let mut store = CrawlStore::open_in_memory().expect("store");
        let run1 = store.create_run("https://example.test/").expect("run 1");
        let run2 = store.create_run("https://example.test/").expect("run 2");

        let older_html = r#"<!doctype html><html lang="en"><head>
            <title>AnchorGenius Crawl</title>
            <meta property="og:title" content="AnchorGenius Crawl">
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@type": "SoftwareApplication",
              "name": "AnchorGenius Crawl"
            }
            </script>
        </head><body><h1>AnchorGenius Crawl</h1></body></html>"#;

        let newer_html = r#"<!doctype html><html lang="en"><head>
            <title>AnchorGenius Crawl</title>
            <meta property="og:title" content="AnchorGenius Crawl">
            <meta property="og:description" content="Deterministic site crawler.">
            <meta property="og:image" content="https://example.test/og.png">
            <meta property="og:url" content="https://example.test/apps/crawl">
            <meta name="twitter:card" content="summary_large_image">
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@graph": [
                {
                  "@type": "SoftwareApplication",
                  "name": "AnchorGenius Crawl",
                  "url": "https://example.test/apps/crawl",
                  "offers": {
                    "@type": "Offer",
                    "price": "29",
                    "priceCurrency": "USD"
                  }
                },
                {
                  "@type": "BreadcrumbList",
                  "itemListElement": [
                    { "@type": "ListItem", "position": 1, "name": "Home", "item": "https://example.test/" },
                    { "@type": "ListItem", "position": 2, "name": "Crawl", "item": "https://example.test/apps/crawl" }
                  ]
                }
              ]
            }
            </script>
        </head><body><h1>AnchorGenius Crawl</h1></body></html>"#;

        let p1 = store
            .record_page(
                run1,
                &page_with_html("https://example.test/apps/crawl", Some(older_html)),
            )
            .expect("p1");
        let p2 = store
            .record_page(
                run2,
                &page_with_html("https://example.test/apps/crawl", Some(newer_html)),
            )
            .expect("p2");

        let diffs = diff_stored_page_structured_data(&store.conn, p1, p2).expect("diffs");
        assert!(
            diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Fixed && d.target.contains("SoftwareApplication")),
            "expected SoftwareApplication rich result fix in {diffs:?}"
        );
        assert!(
            diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Added && d.target == "BreadcrumbList"),
            "expected BreadcrumbList addition in {diffs:?}"
        );
        assert!(
            diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Fixed && d.target == "Social Cards"),
            "expected Social Cards improvement in {diffs:?}"
        );
    }

    #[test]
    fn template_schema_blueprint_aggregates_coverage_missing_fields_and_outliers() {
        let mut store = CrawlStore::open_in_memory().expect("store");
        let run_id = store.create_run("https://example.test/").expect("run");

        let healthy_app = |slug: &str, name: &str| {
            format!(
                r#"<!doctype html><html lang="en"><head>
                <title>{name}</title>
                <link rel="canonical" href="https://example.test/software/{slug}">
                <meta property="og:title" content="{name}">
                <meta property="og:description" content="Self-hosted developer software.">
                <meta property="og:image" content="https://example.test/og/{slug}.png">
                <meta property="og:url" content="https://example.test/software/{slug}">
                <meta name="twitter:card" content="summary_large_image">
                <script type="application/ld+json">
                {{
                  "@context": "https://schema.org",
                  "@type": "SoftwareApplication",
                  "name": "{name}",
                  "applicationCategory": "DeveloperApplication",
                  "operatingSystem": "Linux",
                  "url": "https://example.test/software/{slug}",
                  "offers": {{
                    "@type": "Offer",
                    "price": "0",
                    "priceCurrency": "USD"
                  }}
                }}
                </script>
                </head><body><h1>{name}</h1></body></html>"#
            )
        };

        let missing_offers_html = r#"<!doctype html><html lang="en"><head>
            <title>Missing Offers App</title>
            <meta property="og:title" content="Missing Offers App">
            <meta property="og:description" content="Incomplete schema.">
            <meta property="og:image" content="https://example.test/og/missing.png">
            <meta property="og:url" content="https://example.test/software/gamma">
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@type": "SoftwareApplication",
              "name": "Missing Offers App"
            }
            </script>
        </head><body><h1>Missing Offers App</h1></body></html>"#;

        let broken_syntax_html = r#"<!doctype html><html lang="en"><head>
            <title>Broken Syntax App</title>
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@type": "SoftwareApplication",
              "name": "Broken Syntax App",
            }
            </script>
        </head><body><h1>Broken Syntax App</h1></body></html>"#;

        let no_schema_html = r#"<!doctype html><html lang="en"><head>
            <title>Plain App</title>
        </head><body><h1>Plain App</h1></body></html>"#;

        store
            .record_page(
                run_id,
                &page_with_html(
                    "https://example.test/software/alpha",
                    Some(&healthy_app("alpha", "Alpha Tool")),
                ),
            )
            .expect("alpha");
        store
            .record_page(
                run_id,
                &page_with_html(
                    "https://example.test/software/beta",
                    Some(&healthy_app("beta", "Beta Tool")),
                ),
            )
            .expect("beta");
        let missing_id = store
            .record_page(
                run_id,
                &page_with_html(
                    "https://example.test/software/gamma",
                    Some(missing_offers_html),
                ),
            )
            .expect("gamma");
        let broken_id = store
            .record_page(
                run_id,
                &page_with_html(
                    "https://example.test/software/delta",
                    Some(broken_syntax_html),
                ),
            )
            .expect("delta");
        let plain_id = store
            .record_page(
                run_id,
                &page_with_html("https://example.test/software/plain", Some(no_schema_html)),
            )
            .expect("plain");
        // Different template must not pollute /software/* blueprint.
        store
            .record_page(
                run_id,
                &page_with_html("https://example.test/blog/news", Some(no_schema_html)),
            )
            .expect("blog");

        let bp = store
            .template_schema_blueprint(run_id, "/software/*")
            .expect("blueprint");
        assert_eq!(bp.template_id, "/software/*");
        assert_eq!(bp.pages_analyzed, 5);
        assert_eq!(bp.pages_with_schema, 3);
        assert_eq!(bp.pages_with_syntax_errors, 1);
        assert_eq!(bp.pages_with_og_card, 3);
        assert!(bp.avg_health_score > 40 && bp.avg_health_score < 95);

        let app_cov = bp
            .type_coverage
            .iter()
            .find(|tc| tc.schema_type == "SoftwareApplication")
            .expect("SoftwareApplication coverage");
        assert_eq!(app_cov.pages_present, 3);
        assert_eq!(app_cov.pages_eligible, 2);
        assert_eq!(app_cov.pages_with_errors, 1);

        assert!(
            bp.common_missing_fields
                .iter()
                .any(|(f, cnt)| f.starts_with("SoftwareApplication.offers") && *cnt == 1),
            "expected common missing field in {:?}",
            bp.common_missing_fields
        );

        assert_eq!(bp.outliers.len(), 3);
        // Sorted by health_score ASC: broken syntax (15) < plain no schema (40) < missing offers (~85)
        assert_eq!(bp.outliers[0].page_id, broken_id);
        assert_eq!(bp.outliers[0].reason, "1 JSON-LD syntax error");

        let plain_outlier = bp
            .outliers
            .iter()
            .find(|o| o.page_id == plain_id)
            .expect("plain outlier");
        assert_eq!(
            plain_outlier.reason,
            "No schema.org markup (template expects SoftwareApplication)"
        );

        let missing_outlier = bp
            .outliers
            .iter()
            .find(|o| o.page_id == missing_id)
            .expect("missing offers outlier");
        assert!(
            missing_outlier
                .reason
                .starts_with("Missing SoftwareApplication.offers"),
            "unexpected reason: {}",
            missing_outlier.reason
        );
    }
}
