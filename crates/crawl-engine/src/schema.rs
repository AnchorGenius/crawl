use url::Url;

use crate::schema_extract::extract_structured_data;
use crate::schema_types::StructuredDataAnalysis;
use crate::schema_validate::validate_structured_data;

/// Run the full 100% deterministic Schema.org, Rich Results, Microdata/RDFa, Social Cards,
/// Discovery, and 1:1 HTML Parity pipeline over raw HTML without network or LLM calls.
pub fn analyze_structured_data_html(html: &str, final_url: &Url) -> StructuredDataAnalysis {
    let extracted = extract_structured_data(html, final_url);
    validate_structured_data(extracted)
}

#[cfg(test)]
mod tests {
    use url::Url;

    use crate::schema::analyze_structured_data_html;
    use crate::schema_types::{
        SchemaDiffKind, SchemaEntityStatus, SchemaPropStatus, SchemaSeverity, SchemaSyntax,
        StructuredDataAnalysis,
    };
    use crate::schema_validate::diff_structured_data;

    fn test_url(s: &str) -> Url {
        Url::parse(s).expect("valid test URL")
    }

    #[test]
    fn analyzes_valid_json_ld_graph_with_software_app_offer_and_breadcrumbs() {
        let url = test_url("https://example.test/tools/crawl-engine");
        let html = r#"
        <!doctype html>
        <html lang="en">
        <head>
            <title>AnchorGenius Crawl Engine</title>
            <link rel="canonical" href="https://example.test/tools/crawl-engine">
            <meta name="viewport" content="width=device-width, initial-scale=1">
            <meta name="robots" content="index, follow">
            <meta property="og:title" content="AnchorGenius Crawl Engine">
            <meta property="og:description" content="Deterministic SEO crawl engine in Rust.">
            <meta property="og:image" content="https://example.test/og/crawl.png">
            <meta property="og:url" content="https://example.test/tools/crawl-engine">
            <meta property="og:type" content="website">
            <meta name="twitter:card" content="summary_large_image">
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@graph": [
                {
                  "@type": "SoftwareApplication",
                  "@id": "https://example.test/tools/crawl-engine#app",
                  "name": "AnchorGenius Crawl Engine",
                  "applicationCategory": "DeveloperApplication",
                  "operatingSystem": "Linux, macOS",
                  "url": "https://example.test/tools/crawl-engine",
                  "offers": {
                    "@type": "Offer",
                    "price": "29.00",
                    "priceCurrency": "USD"
                  }
                },
                {
                  "@type": "BreadcrumbList",
                  "itemListElement": [
                    {
                      "@type": "ListItem",
                      "position": 1,
                      "name": "Home",
                      "item": "https://example.test/"
                    },
                    {
                      "@type": "ListItem",
                      "position": 2,
                      "name": "Tools",
                      "item": "https://example.test/tools"
                    },
                    {
                      "@type": "ListItem",
                      "position": 3,
                      "name": "Crawl Engine",
                      "item": "https://example.test/tools/crawl-engine"
                    }
                  ]
                }
              ]
            }
            </script>
        </head>
        <body>
            <h1>AnchorGenius Crawl Engine</h1>
            <p>Native deterministic crawling and structured data checks.</p>
        </body>
        </html>
        "#;

        let report = analyze_structured_data_html(html, &url);

        assert!(report.has_source_html);
        assert_eq!(report.json_ld_blocks.len(), 1);
        assert!(report.json_ld_blocks[0].parse_error.is_none());
        assert_eq!(
            report.json_ld_blocks[0].context.as_deref(),
            Some("https://schema.org")
        );
        assert_eq!(
            report.json_ld_blocks[0].root_types,
            vec!["SoftwareApplication".to_owned(), "BreadcrumbList".to_owned()]
        );
        assert_eq!(report.syntax_error_count, 0);
        assert_eq!(report.json_ld_count as usize, report.entities.len());
        assert_eq!(report.error_count(), 0);
        assert_eq!(report.warning_count(), 0);
        assert_eq!(report.health_score, 100);
        assert_eq!(report.eligible_rich_count(), 2);

        let app = report
            .entities
            .iter()
            .find(|e| e.primary_type == "SoftwareApplication")
            .expect("SoftwareApplication entity");
        assert_eq!(app.syntax, SchemaSyntax::JsonLd);
        assert_eq!(app.syntax.label(), "JSON-LD");
        assert_eq!(app.status, SchemaEntityStatus::Eligible);
        assert_eq!(app.required_present, 2);
        assert_eq!(app.required_total, 2);
        assert_eq!(app.recommended_present, 3);
        assert_eq!(app.recommended_total, 3);

        let offer = report
            .entities
            .iter()
            .find(|e| e.primary_type == "Offer")
            .expect("nested Offer entity");
        assert_eq!(offer.depth, 1);
        assert_eq!(
            offer.parent_property.as_deref(),
            Some("SoftwareApplication -> offers")
        );

        assert!(report.parity_checks.iter().all(|c| c.matched));
        assert!(report.parity_checks.len() >= 4);
        assert_eq!(report.social.card_completeness_pct, 100);
    }

    #[test]
    fn detects_broken_json_ld_syntax_with_line_and_column() {
        let url = test_url("https://example.test/broken-schema");
        let html = r#"
        <html>
        <head>
            <title>Broken Schema</title>
            <script type="application/ld+json; charset=utf-8">
            {
              "@context": "https://schema.org",
              "@type": "Article",
              "headline": "Trailing comma breaks JSON",
            }
            </script>
        </head>
        <body><h1>Broken Schema</h1></body>
        </html>
        "#;

        let report = analyze_structured_data_html(html, &url);

        assert_eq!(report.json_ld_blocks.len(), 1);
        assert_eq!(report.syntax_error_count, 1);
        let parse_err = report.json_ld_blocks[0]
            .parse_error
            .as_deref()
            .expect("parse error captured");
        assert!(parse_err.contains("Line"), "expected line info in {parse_err}");
        assert!(parse_err.contains("col"), "expected col info in {parse_err}");
        assert!(
            report.json_ld_blocks[0]
                .raw_preview
                .contains("Trailing comma breaks JSON")
        );
        assert!(report.findings.iter().any(|f| {
            f.code == "schema_json_ld_syntax_error"
                && f.severity == SchemaSeverity::Error
                && f.category == "Syntax"
        }));
        assert!(report.health_score < 40);
    }

    #[test]
    fn extracts_and_validates_microdata_and_rdfa_entities() {
        let url = test_url("https://example.test/mixed");
        let html = r#"
        <html lang="en">
        <head><title>Mixed Formats</title></head>
        <body>
            <h1>Alpine Trail Pack</h1>
            <div itemscope itemtype="https://schema.org/Product" itemid="https://example.test/mixed#pack">
                <span itemprop="name">Alpine Trail Pack</span>
                <img itemprop="image" src="https://example.test/img/pack.jpg">
                <div itemprop="offers" itemscope itemtype="https://schema.org/Offer">
                    <meta itemprop="priceCurrency" content="EUR">
                    <span itemprop="price">149.50</span>
                    <link itemprop="availability" href="https://schema.org/InStock">
                </div>
            </div>

            <article vocab="https://schema.org/" typeof="schema:BlogPosting">
                <h2 property="headline">Lightweight Pack Notes</h2>
                <span property="author">Mina Park</span>
                <time property="datePublished" datetime="2026-04-12">April 12, 2026</time>
            </article>
        </body>
        </html>
        "#;

        let report = analyze_structured_data_html(html, &url);

        assert_eq!(report.microdata_count, 2);
        assert_eq!(report.rdfa_count, 1);
        assert_eq!(report.json_ld_count, 0);

        let product = report
            .entities
            .iter()
            .find(|e| e.primary_type == "Product")
            .expect("Microdata Product");
        assert_eq!(product.syntax, SchemaSyntax::Microdata);
        assert_eq!(product.syntax.label(), "Microdata");
        assert_eq!(product.depth, 0);

        let offer = report
            .entities
            .iter()
            .find(|e| e.primary_type == "Offer")
            .expect("nested Microdata Offer");
        assert_eq!(offer.syntax, SchemaSyntax::Microdata);
        assert_eq!(offer.depth, 1);
        assert_eq!(offer.parent_property.as_deref(), Some("Product -> offers"));

        let post = report
            .entities
            .iter()
            .find(|e| e.primary_type == "BlogPosting")
            .expect("RDFa BlogPosting");
        assert_eq!(post.syntax, SchemaSyntax::Rdfa);
        assert_eq!(post.syntax.label(), "RDFa");

        assert!(
            report
                .rich_results
                .iter()
                .any(|r| r.schema_type == "Product" && r.eligible)
        );
        assert!(
            report
                .rich_results
                .iter()
                .any(|r| r.schema_type == "BlogPosting" && r.eligible)
        );
    }

    #[test]
    fn checks_faq_page_html_parity_for_visible_and_hidden_questions() {
        let url = test_url("https://example.test/faq");

        let matching_html = r#"
        <html>
        <head>
            <title>FAQ</title>
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@type": "FAQPage",
              "mainEntity": [
                {
                  "@type": "Question",
                  "name": "How fast does the crawler run?",
                  "acceptedAnswer": {
                    "@type": "Answer",
                    "text": "It respects your rate limit and crawls concurrently in Rust."
                  }
                }
              ]
            }
            </script>
        </head>
        <body>
            <h1>FAQ</h1>
            <details>
                <summary>How fast does the crawler run?</summary>
                <p>It respects your rate limit and crawls concurrently in Rust.</p>
            </details>
        </body>
        </html>
        "#;

        let ok_report = analyze_structured_data_html(matching_html, &url);
        let faq_check = ok_report
            .parity_checks
            .iter()
            .find(|c| c.label == "FAQPage Questions in Visible DOM")
            .expect("FAQ parity check");
        assert!(faq_check.matched);
        assert!(
            !ok_report
                .findings
                .iter()
                .any(|f| f.code == "schema_parity_faq_hidden")
        );

        let hidden_html = r#"
        <html>
        <head>
            <title>Pricing</title>
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@type": "FAQPage",
              "mainEntity": [
                {
                  "@type": "Question",
                  "name": "How fast does the crawler run?",
                  "acceptedAnswer": { "@type": "Answer", "text": "Fast." }
                },
                {
                  "@type": "Question",
                  "name": "Is there a hidden enterprise discount?",
                  "acceptedAnswer": { "@type": "Answer", "text": "Yes." }
                }
              ]
            }
            </script>
        </head>
        <body>
            <h1>Pricing</h1>
            <h2>How fast does the crawler run?</h2>
            <p>Fast.</p>
        </body>
        </html>
        "#;

        let bad_report = analyze_structured_data_html(hidden_html, &url);
        let bad_check = bad_report
            .parity_checks
            .iter()
            .find(|c| c.label == "FAQPage Questions in Visible DOM")
            .expect("FAQ parity check");
        assert!(!bad_check.matched);
        assert_eq!(bad_check.html_value, "1/2 visible in HTML");
        assert!(bad_report.findings.iter().any(|f| {
            f.code == "schema_parity_faq_hidden"
                && f.severity == SchemaSeverity::Warning
                && f.category == "Parity"
        }));
    }

    #[test]
    fn flags_product_missing_offers_and_invalid_aggregate_rating() {
        let url = test_url("https://example.test/shop/mug");
        let html = r#"
        <html>
        <head>
            <title>Ceramic Camp Mug</title>
            <script type="application/ld+json">
            [
              {
                "@context": "https://schema.org",
                "@type": "Product",
                "name": "Ceramic Camp Mug"
              },
              {
                "@context": "https://schema.org",
                "@type": "AggregateRating",
                "ratingValue": 6.2,
                "bestRating": 5,
                "worstRating": 1,
                "ratingCount": 0
              }
            ]
            </script>
        </head>
        <body><h1>Ceramic Camp Mug</h1></body>
        </html>
        "#;

        let report = analyze_structured_data_html(html, &url);

        let prod_rr = report
            .rich_results
            .iter()
            .find(|r| r.schema_type == "Product")
            .expect("Product rich result");
        assert!(!prod_rr.eligible);
        assert!(
            prod_rr
                .missing_required
                .iter()
                .any(|m| m.contains("offers"))
        );

        let rating_rr = report
            .rich_results
            .iter()
            .find(|r| r.schema_type == "AggregateRating")
            .expect("AggregateRating rich result");
        assert!(!rating_rr.eligible);
        assert!(
            rating_rr
                .invalid_fields
                .iter()
                .any(|f| f.contains("out of bounds"))
        );
        assert!(
            rating_rr
                .invalid_fields
                .iter()
                .any(|f| f.contains("ratingCount must be > 0"))
        );

        let rating_entity = report
            .entities
            .iter()
            .find(|e| e.primary_type == "AggregateRating")
            .expect("AggregateRating entity");
        assert_eq!(rating_entity.status, SchemaEntityStatus::Invalid);
        assert!(rating_entity.properties.iter().any(|p| {
            p.name == "ratingValue" && p.status == SchemaPropStatus::Error
        }));
        assert!(rating_entity.properties.iter().any(|p| {
            p.name == "ratingCount" && p.status == SchemaPropStatus::Error
        }));
        assert!(report.error_count() >= 2);
    }

    #[test]
    fn extracts_social_cards_and_warns_on_relative_og_image() {
        let url = test_url("https://example.test/post");
        let html = r#"
        <html>
        <head>
            <title>Release Notes</title>
            <meta property="og:title" content="Release Notes">
            <meta property="og:description" content="New crawl engine features.">
            <meta property="og:image" content="/assets/card.png">
            <meta property="og:url" content="https://example.test/post">
            <meta property="og:type" content="article">
            <meta property="og:locale" content="en_US">
            <meta name="twitter:card" content="summary_large_image">
            <meta name="twitter:site" content="@anchorgenius">
            <meta name="twitter:image" content="/assets/tw.png">
        </head>
        <body><h1>Release Notes</h1></body>
        </html>
        "#;

        let report = analyze_structured_data_html(html, &url);

        assert_eq!(report.social.og_title.as_deref(), Some("Release Notes"));
        assert_eq!(report.social.og_image.as_deref(), Some("/assets/card.png"));
        assert!(!report.social.og_image_is_absolute);
        assert!(!report.social.twitter_image_is_absolute);
        assert_eq!(report.social.twitter_site.as_deref(), Some("@anchorgenius"));
        assert_eq!(report.social.card_completeness_pct, 100);
        assert_eq!(
            report.social.extra_og_tags,
            vec![("og:locale".to_owned(), "en_US".to_owned())]
        );
        assert!(report.findings.iter().any(|f| {
            f.code == "social_og_image_relative"
                && f.severity == SchemaSeverity::Warning
                && f.category == "Social"
        }));
        assert!(report.findings.iter().any(|f| {
            f.code == "social_twitter_image_relative"
                && f.severity == SchemaSeverity::Warning
                && f.category == "Social"
        }));
        // Zero schema entities with OG present -> 55 baseline.
        assert_eq!(report.health_score, 55);
    }

    #[test]
    fn validates_hreflang_bcp47_missing_x_default_and_rss_feeds() {
        let url = test_url("https://example.test/en/guide");
        let html = r#"
        <html lang="en-US">
        <head>
            <title>Guide</title>
            <meta name="viewport" content="width=device-width, initial-scale=1">
            <meta name="robots" content="index, follow">
            <meta name="googlebot" content="max-snippet:-1, follow">
            <link rel="alternate" hreflang="en-US" href="https://example.test/en/guide">
            <link rel="alternate" hreflang="zh-Hans" href="https://example.test/zh/guide">
            <link rel="alternate" hreflang="en_GB" href="https://example.test/uk/guide">
            <link rel="alternate" hreflang="es-419" href="https://example.test/es/guide">
            <link rel="alternate" type="application/rss+xml" title="Main RSS" href="https://example.test/rss.xml">
            <link rel="alternate" type="application/atom+xml" title="Releases Atom" href="/atom.xml">
            <link rel="alternate" type="application/feed+json" href="/feed.json">
        </head>
        <body><h1>Guide</h1></body>
        </html>
        "#;

        let report = analyze_structured_data_html(html, &url);

        assert_eq!(report.discovery.lang_attr.as_deref(), Some("en-US"));
        assert_eq!(
            report.discovery.viewport_meta.as_deref(),
            Some("width=device-width, initial-scale=1")
        );
        assert_eq!(
            report.discovery.robots_directives,
            vec!["index".to_owned(), "follow".to_owned(), "max-snippet:-1".to_owned()]
        );
        assert!(!report.discovery.has_x_default);
        assert_eq!(report.discovery.hreflang_links.len(), 4);

        let en_us = &report.discovery.hreflang_links[0];
        assert!(en_us.is_self);
        assert!(en_us.is_valid_bcp47);

        let zh_hans = &report.discovery.hreflang_links[1];
        assert!(!zh_hans.is_self);
        assert!(zh_hans.is_valid_bcp47);

        let bad_uk = &report.discovery.hreflang_links[2];
        assert!(!bad_uk.is_valid_bcp47);

        let es_419 = &report.discovery.hreflang_links[3];
        assert!(es_419.is_valid_bcp47);

        assert_eq!(report.discovery.feeds.len(), 3);
        assert_eq!(report.discovery.feeds[0].kind, "RSS");
        assert_eq!(report.discovery.feeds[0].title.as_deref(), Some("Main RSS"));
        assert_eq!(report.discovery.feeds[1].kind, "Atom");
        assert_eq!(report.discovery.feeds[2].kind, "JSON Feed");

        assert!(report.findings.iter().any(|f| {
            f.code == "discovery_invalid_hreflang" && f.category == "Discovery"
        }));
        assert!(report.findings.iter().any(|f| {
            f.code == "discovery_missing_x_default" && f.category == "Discovery"
        }));
        // Zero schema and zero OG -> 40 baseline.
        assert_eq!(report.health_score, 40);
    }

    #[test]
    fn diffs_structured_data_across_crawls() {
        let url = test_url("https://example.test/product");
        let older_html = r#"
        <html>
        <head>
            <title>Widget Pro</title>
            <meta property="og:title" content="Widget Pro">
            <meta property="og:description" content="Fast widget.">
            <meta property="og:image" content="https://example.test/og.png">
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@type": "Product",
              "name": "Widget Pro",
              "offers": {
                "@type": "Offer",
                "price": "49",
                "priceCurrency": "USD"
              }
            }
            </script>
            <script type="application/ld+json">
            { broken json here
            </script>
        </head>
        <body><h1>Widget Pro</h1></body>
        </html>
        "#;

        let newer_html = r#"
        <html>
        <head>
            <title>Widget Pro</title>
            <meta property="og:title" content="Widget Pro">
            <meta property="og:description" content="Fast widget.">
            <meta property="og:image" content="https://example.test/og.png">
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@graph": [
                {
                  "@type": "Product",
                  "name": "Widget Pro"
                },
                {
                  "@type": "Organization",
                  "name": "Acme Tools",
                  "url": "https://example.test/"
                }
              ]
            }
            </script>
        </head>
        <body><h1>Widget Pro</h1></body>
        </html>
        "#;

        let older = analyze_structured_data_html(older_html, &url);
        let newer = analyze_structured_data_html(newer_html, &url);
        let diffs = diff_structured_data(&older, &newer);

        assert!(
            diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Added && d.target == "Organization"),
            "expected added Organization in {diffs:?}"
        );
        assert!(
            diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Regressed && d.target.contains("Product")),
            "expected Product rich result regression in {diffs:?}"
        );
        assert!(
            diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Fixed && d.target == "JSON-LD Syntax"),
            "expected JSON-LD Syntax fix in {diffs:?}"
        );
    }

    #[test]
    fn catches_dangling_id_ref_relative_media_url_and_headline_mismatch() {
        let url = test_url("https://example.test/articles/rust-crawl");
        let html = r##"
        <html>
        <head>
            <title>Building a Rust Crawler</title>
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@graph": [
                {
                  "@type": "Article",
                  "headline": "Completely Unrelated Gardening Tips",
                  "author": { "@id": "#missing-author" },
                  "datePublished": "2026-05-01",
                  "image": "/images/hero.png",
                  "url": "https://example.test/wrong-path"
                }
              ]
            }
            </script>
        </head>
        <body><h1>Building a Rust Crawler</h1></body>
        </html>
        "##;

        let report = analyze_structured_data_html(html, &url);

        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "schema_dangling_id_ref")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "schema_relative_media_url")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "schema_parity_headline_mismatch")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "schema_parity_url_mismatch")
        );
    }

    #[test]
    fn validates_remaining_rich_result_types_and_graph_id_resolution() {
        let url = test_url("https://example.test/showcase");
        let html = r##"
        <html>
        <head>
            <title>Showcase</title>
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@graph": [
                {
                  "@type": "WebSite",
                  "name": "Example Showcase",
                  "url": "https://example.test/"
                },
                {
                  "@type": "LocalBusiness",
                  "name": "Alpine Coffee",
                  "address": {
                    "@type": "PostalAddress",
                    "streetAddress": "10 Main St",
                    "addressLocality": "Denver"
                  }
                },
                {
                  "@type": "Event",
                  "name": "Rust Conf",
                  "startDate": "2026-09-10T09:00:00Z",
                  "location": { "@type": "Place", "name": "Hall A" }
                },
                {
                  "@type": "Recipe",
                  "name": "Trail Mix Bars",
                  "image": "https://example.test/bars.jpg",
                  "prepTime": "PT15M"
                },
                {
                  "@type": "VideoObject",
                  "name": "Demo Walkthrough",
                  "description": "Short walkthrough of the engine.",
                  "thumbnailUrl": "https://example.test/thumb.jpg",
                  "uploadDate": "2026-04-01"
                },
                {
                  "@type": "ItemList",
                  "itemListElement": [
                    { "@type": "ListItem", "position": 1, "name": "First" }
                  ]
                },
                {
                  "@type": "Person",
                  "@id": "#reviewer",
                  "name": "Alex Rivera"
                },
                {
                  "@type": "Review",
                  "author": { "@id": "#reviewer" },
                  "reviewRating": { "@type": "Rating", "ratingValue": 5 }
                }
              ]
            }
            </script>
        </head>
        <body><h1>Showcase</h1></body>
        </html>
        "##;

        let report = analyze_structured_data_html(html, &url);
        assert_eq!(report.error_count(), 0);
        assert_eq!(report.eligible_rich_count(), 7);
        assert!(
            !report
                .findings
                .iter()
                .any(|f| f.code == "schema_dangling_id_ref")
        );
    }

    #[test]
    fn flags_invalid_context_and_non_monotonic_breadcrumbs() {
        let url = test_url("https://example.test/docs/intro");
        let html = r#"
        <html>
        <head>
            <title>Intro</title>
            <script type="application/ld+json">
            {
              "@type": "BreadcrumbList",
              "itemListElement": [
                { "@type": "ListItem", "position": 2, "name": "Docs" },
                { "@type": "ListItem", "position": 5, "name": "Intro", "item": "https://example.test/docs/other" }
              ]
            }
            </script>
        </head>
        <body><h1>Intro</h1></body>
        </html>
        "#;

        let report = analyze_structured_data_html(html, &url);
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "schema_invalid_context")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "schema_breadcrumb_positions")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "schema_breadcrumb_missing_item")
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "schema_parity_breadcrumb_mismatch")
        );
    }

    #[test]
    fn demo_sample_helper_counts_are_consistent() {
        let sample = StructuredDataAnalysis::demo_sample("https://example.test/crawl");
        assert!(sample.has_source_html);
        assert_eq!(sample.error_count(), 0);
        assert_eq!(sample.warning_count(), 1);
        assert_eq!(sample.eligible_rich_count(), 2);
    }
}
