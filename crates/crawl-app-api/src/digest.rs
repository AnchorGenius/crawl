use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{
    ContentAnalysis, ContentLint, ContentLintSeverity, ContentSection, IssueSeverity,
    PageHistoryReport, PageInspectorData, PageIssue, PathHop, SchemaFinding, SchemaParityCheck,
    SchemaSeverity, SoundingReport, StructuredDataAnalysis, VerdictTone, human_issue_label,
    short_url_path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
}

/// Typed follow-up navigation or verification action attached to a `PageCallout`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalloutAction {
    /// Open the Page Content tab, optionally targeting a specific section (`ContentSection::order`).
    OpenContent { section_index: Option<usize> },
    /// Open the Schema & Rich tab, optionally focusing an entity type and/or issues-only filter.
    OpenSchema {
        entity_type: Option<String>,
        issues_only: bool,
    },
    /// Open the Incoming Links tab for this page.
    OpenInlinks,
    /// Open the Outgoing Links tab with optional redirect/broken filters enabled.
    OpenOutlinks {
        filter_redirects: bool,
        filter_broken: bool,
    },
    /// Open the Crawl History tab for this page.
    OpenHistory,
    /// Trigger an on-demand live HTTP re-fetch to verify current status and latency.
    ReverifyLive,
    /// Expand the Technical Metadata card (title, meta description, canonical, robots, headers).
    ExpandTechnicalMeta,
    /// Navigate up to the parent URL template view.
    OpenTemplate,
}

/// One labeled concrete evidence datum supporting a `PageCallout`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalloutEvidenceItem {
    pub label: String,
    pub value: String,
}

/// One compact contract verification item rendered in the Page Detail Contract Checklist Strip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractCheck {
    pub label: String,
    pub value: String,
    pub status: CheckStatus,
}

/// One digested operator insight surfaced above the fold on Page Detail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageCallout {
    pub tag: String,
    pub message: String,
    pub detail: String,
    pub status: CheckStatus,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub fix_hint: String,
    #[serde(default)]
    pub evidence: Vec<CalloutEvidenceItem>,
    #[serde(default)]
    pub action_label: Option<String>,
    #[serde(default)]
    pub action: Option<CalloutAction>,
}

/// Digested operator brief for a single page (pure, UI-agnostic, unit-tested).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageDigest {
    pub score: u8,
    pub tone: VerdictTone,
    pub role_label: String,
    pub executive_summary: String,
    pub callouts: Vec<PageCallout>,
    pub checklist: Vec<ContractCheck>,
}

impl PageDigest {
    /// Compute digest including deterministic content lints when available.
    pub fn compute_with_content(
        detail: &PageInspectorData,
        hops: &[PathHop],
        site: &SoundingReport,
        history: Option<&PageHistoryReport>,
        content: Option<&ContentAnalysis>,
    ) -> Self {
        Self::compute_with_content_and_schema(detail, hops, site, history, content, None)
    }

    /// Compute digest including deterministic content lints and structured data validation when available.
    pub fn compute_with_content_and_schema(
        detail: &PageInspectorData,
        hops: &[PathHop],
        site: &SoundingReport,
        history: Option<&PageHistoryReport>,
        content: Option<&ContentAnalysis>,
        structured: Option<&StructuredDataAnalysis>,
    ) -> Self {
        let mut digest = Self::compute(detail, hops, site, history);
        let mut modified = false;

        if let Some(ca) = content.filter(|c| c.has_source_html) {
            apply_content_analysis(&mut digest, detail, ca);
            modified = true;
        }

        if let Some(sd) = structured.filter(|s| s.has_source_html) {
            apply_structured_data(&mut digest, sd);
            modified = true;
        }

        if modified {
            digest.callouts.sort_by_key(|c| match c.status {
                CheckStatus::Fail => 0u8,
                CheckStatus::Warn => 1u8,
                CheckStatus::Pass => 2u8,
            });
            digest.callouts.truncate(6);
        }
        digest
    }

    pub fn compute(
        detail: &PageInspectorData,
        hops: &[PathHop],
        site: &SoundingReport,
        history: Option<&PageHistoryReport>,
    ) -> Self {
        let row = &detail.row;
        let p50 = site.latency_histogram.p50_ms.max(1);
        let med_words = site.word_breakdown.median_words.max(1);
        let is_orphan = hops.len() == 1
            && hops[0]
                .anchor_text
                .to_ascii_lowercase()
                .contains("orphan");

        let crit_n = detail
            .issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Critical)
            .count();
        let warn_n = detail
            .issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Warning)
            .count();
        let info_n = detail
            .issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Info)
            .count();

        let noindex = detail
            .robots_meta
            .as_deref()
            .is_some_and(|r| r.to_ascii_lowercase().contains("noindex"));
        let canon_mismatch = detail.issues.iter().any(|i| i.code == "canonical_mismatch");
        let slow_ratio = row.response_time_ms as f32 / p50 as f32;

        // Score calculation (100 base, bounded 5..=100)
        let mut score: i32 = 100;
        if row.status_code >= 500 {
            score -= 55;
        } else if row.status_code >= 400 {
            score -= 48;
        } else if row.status_code >= 300 {
            score -= 14;
        }
        score -= (crit_n as i32 * 22).min(44);
        score -= (warn_n as i32 * 9).min(27);
        score -= (info_n as i32 * 3).min(9);
        if is_orphan {
            score -= 12;
        } else if row.depth >= 4 {
            score -= 6;
        }
        if row.response_time_ms >= 800 {
            score -= 10;
        } else if slow_ratio >= 2.0 {
            score -= 5;
        }
        if noindex && row.status_code < 400 {
            score -= 15;
        }
        let score = score.clamp(5, 100) as u8;

        let tone = if row.status_code >= 400 || crit_n > 0 || score < 65 {
            VerdictTone::AtRisk
        } else if warn_n > 0 || is_orphan || row.response_time_ms >= 800 || score < 88 {
            VerdictTone::Caution
        } else {
            VerdictTone::Healthy
        };

        // Concise architectural role label
        let role_label = if row.status_code >= 400 {
            format!("Broken HTTP {}", row.status_code)
        } else if row.status_code >= 300 {
            format!("Redirect ({} hops)", row.redirect_hops.max(1))
        } else if is_orphan {
            "Unlinked Orphan".to_owned()
        } else if row.depth == 0 {
            "D0 Site Root".to_owned()
        } else if row.depth == 1 && detail.inlinks.len() >= 15 {
            "D1 Navigation Hub".to_owned()
        } else if row.depth >= 4 {
            format!("Deep Page (D{})", row.depth)
        } else if row.word_count < 300 {
            "Thin Page (<300w)".to_owned()
        } else if row.word_count >= 1200 {
            format!("Long-Form (D{})", row.depth)
        } else {
            format!("Standard Page (D{})", row.depth)
        };

        // Compact 7-point Contract Checklist Strip
        let title_len = row.title.as_deref().map(|t| t.chars().count()).unwrap_or(0);
        let title_check = ContractCheck {
            label: "Title".into(),
            value: if title_len == 0 {
                "Missing".into()
            } else {
                format!("{title_len}c")
            },
            status: if title_len == 0 {
                CheckStatus::Fail
            } else if !(20..=65).contains(&title_len) {
                CheckStatus::Warn
            } else {
                CheckStatus::Pass
            },
        };

        let meta_len = detail
            .meta_description
            .as_deref()
            .map(|m| m.chars().count())
            .unwrap_or(0);
        let meta_check = ContractCheck {
            label: "Meta".into(),
            value: if meta_len == 0 {
                "Missing".into()
            } else {
                format!("{meta_len}c")
            },
            status: if meta_len == 0 || meta_len > 165 {
                CheckStatus::Warn
            } else {
                CheckStatus::Pass
            },
        };

        let h1_check = ContractCheck {
            label: "H1".into(),
            value: if row.h1.is_some() {
                format!("OK ({})", detail.heading_count.max(1))
            } else {
                "Missing".into()
            },
            status: if row.h1.is_some() {
                CheckStatus::Pass
            } else {
                CheckStatus::Warn
            },
        };

        let canon_check = ContractCheck {
            label: "Canonical".into(),
            value: if canon_mismatch {
                "Mismatch".into()
            } else if detail.canonical_url.is_some() {
                "Self".into()
            } else {
                "None".into()
            },
            status: if canon_mismatch {
                CheckStatus::Fail
            } else if detail.canonical_url.is_some() {
                CheckStatus::Pass
            } else {
                CheckStatus::Warn
            },
        };

        let index_check = ContractCheck {
            label: "Index".into(),
            value: if noindex || row.status_code >= 400 {
                "Blocked".into()
            } else {
                "OK".into()
            },
            status: if noindex || row.status_code >= 400 {
                CheckStatus::Fail
            } else {
                CheckStatus::Pass
            },
        };

        let schema_check = ContractCheck {
            label: "Schema".into(),
            value: detail
                .json_ld_types
                .first()
                .cloned()
                .unwrap_or_else(|| "None".into()),
            status: if detail.json_ld_types.is_empty() {
                CheckStatus::Warn
            } else {
                CheckStatus::Pass
            },
        };

        let alt_check = ContractCheck {
            label: "Img Alt".into(),
            value: if detail.images_count == 0 {
                "0 imgs".into()
            } else if detail.images_missing_alt == 0 {
                format!("{}/{}", detail.images_count, detail.images_count)
            } else {
                format!("{} missing", detail.images_missing_alt)
            },
            status: if detail.images_missing_alt > 0 {
                CheckStatus::Warn
            } else {
                CheckStatus::Pass
            },
        };

        let checklist = vec![
            index_check,
            canon_check,
            title_check,
            meta_check,
            h1_check,
            schema_check,
            alt_check,
        ];

        // Synthesized, deduplicated Operator Callouts (single source of truth for Needs Attention).
        let mut callouts: Vec<PageCallout> = Vec::new();
        let mut covered_codes: std::collections::HashSet<&str> = std::collections::HashSet::new();

        if row.status_code >= 400 {
            covered_codes.insert("http_4xx");
            covered_codes.insert("http_5xx");
            covered_codes.insert("broken_page");
            let mut evidence = vec![
                ev("Status", format!("HTTP {}", row.status_code)),
                ev("Final URL", row.final_url.clone()),
                ev(
                    "Internal inlinks",
                    format!("{} page(s) link here", detail.inlinks.len()),
                ),
            ];
            for (idx, link) in detail.inlinks.iter().take(3).enumerate() {
                let path = short_url_path(&link.source_url);
                let anchor = link.anchor_text.trim();
                let val = if anchor.is_empty() {
                    path
                } else {
                    format!("{path} (\"{}\")", truncate_inline(anchor, 40))
                };
                evidence.push(ev(format!("Inlink #{}", idx + 1), val));
            }
            let (explanation, fix_hint) = if row.status_code >= 500 {
                (
                    "Search engines drop URLs that repeatedly return 5xx server errors, and visitors hit a broken response. Server failures also waste crawl budget and stall indexing.",
                    "Inspect server logs and re-fetch live to confirm whether this route is throwing an unhandled error or timing out.",
                )
            } else if !detail.inlinks.is_empty() {
                (
                    "This URL returns a 4xx client error, creating a dead end for visitors and search crawlers. Internal links pointing to broken pages waste crawl equity and hurt site quality.",
                    "Restore the page, add a 301 redirect to the closest replacement URL, or update the internal links pointing here.",
                )
            } else {
                (
                    "This URL returns a 4xx client error, creating a dead end for visitors and search crawlers. Broken URLs left in sitemaps or links waste crawl budget.",
                    "Restore the page if it should stay live, or remove it from XML sitemaps and external references if retired.",
                )
            };
            let (action_label, action) = if !detail.inlinks.is_empty() {
                (
                    Some("Inspect Incoming Links ->".to_owned()),
                    Some(CalloutAction::OpenInlinks),
                )
            } else {
                (
                    Some("Re-fetch Live ->".to_owned()),
                    Some(CalloutAction::ReverifyLive),
                )
            };
            callouts.push(PageCallout {
                tag: "HTTP".into(),
                message: format!("Returns HTTP {}", row.status_code),
                detail: format!(
                    "{} internal page(s) still link here. Fix or redirect incoming links.",
                    detail.inlinks.len()
                ),
                status: CheckStatus::Fail,
                explanation: explanation.into(),
                fix_hint: fix_hint.into(),
                evidence,
                action_label,
                action,
            });
        }

        for iss in detail
            .issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Critical)
        {
            if covered_codes.insert(iss.code.as_str()) {
                callouts.push(build_issue_callout(
                    iss,
                    detail,
                    "CRITICAL",
                    CheckStatus::Fail,
                ));
            }
        }

        if let Some(ov) = &detail.overlay
            && let Some(comp) = &ov.cannibalizing_with
        {
            let mut evidence = vec![
                ev("This page", short_url_path(&row.url)),
                ev("Competing URL", comp.clone()),
            ];
            if let (Some(clicks), Some(impr)) = (ov.gsc_clicks_28d, ov.gsc_impressions_28d) {
                evidence.push(ev(
                    "28d search traffic",
                    format!("{clicks} clicks · {impr} impressions"),
                ));
            }
            if let Some(pos) = ov.avg_position {
                evidence.push(ev("Avg position", format!("{pos:.1}")));
            }
            callouts.push(PageCallout {
                tag: "COMPETING".into(),
                message: "Search intent cannibalization".into(),
                detail: format!("Competing directly with {comp}."),
                status: CheckStatus::Fail,
                explanation: "Two URLs on this site compete for the same search queries, splitting clicks, internal link authority, and ranking signals between them.".into(),
                fix_hint: "Differentiate each page's target intent and headings, or consolidate the weaker URL with a 301 redirect and updated internal links.".into(),
                evidence,
                action_label: Some("Inspect Incoming Links ->".into()),
                action: Some(CalloutAction::OpenInlinks),
            });
        }

        if row.response_time_ms >= 800 || slow_ratio >= 1.45 {
            covered_codes.insert("slow_ttfb");
            covered_codes.insert("slow_response");
            let mut evidence = vec![
                ev("This page", format!("{}ms", row.response_time_ms)),
                ev(
                    "Site median (p50)",
                    format!("{p50}ms ({slow_ratio:.1}x slower)"),
                ),
                ev("Threshold", "< 400ms fast · >= 800ms urgent"),
            ];
            if let Some(delta) = history.and_then(|h| h.active_vs_previous.as_ref()) {
                evidence.push(ev(
                    "Previous crawl",
                    format!("{:+}ms vs Run #{}", delta.ttfb_diff_ms, delta.previous_run_id),
                ));
            }
            callouts.push(PageCallout {
                tag: "SPEED".into(),
                message: format!("{}ms TTFB", row.response_time_ms),
                detail: format!("{slow_ratio:.1}x slower than site median ({p50}ms)."),
                status: if row.response_time_ms >= 800 {
                    CheckStatus::Fail
                } else {
                    CheckStatus::Warn
                },
                explanation: "Time to First Byte (TTFB) measures how long the server takes before sending the first byte of HTML. Slow origin responses delay Largest Contentful Paint (LCP) and reduce crawl throughput.".into(),
                fix_hint: "Re-fetch live to check whether this was a cold-cache spike, or profile origin caching, database queries, and server-side rendering for this route.".into(),
                evidence,
                action_label: Some("Re-fetch Live ->".into()),
                action: Some(CalloutAction::ReverifyLive),
            });
        }

        if is_orphan {
            covered_codes.insert("orphan_page");
            let mut evidence = vec![
                ev("Discovery path", "Sitemap / isolated (not reachable from D0)"),
                ev(
                    "Incoming links found",
                    format!("{} inlink(s)", detail.inlinks.len()),
                ),
            ];
            for (idx, link) in detail.inlinks.iter().take(3).enumerate() {
                let is_self = same_url_loose(&link.source_url, &row.url)
                    || same_url_loose(&link.source_url, &row.final_url);
                let path = short_url_path(&link.source_url);
                let anchor = link.anchor_text.trim();
                let mut val = if anchor.is_empty() {
                    path
                } else {
                    format!("{path} · \"{}\"", truncate_inline(anchor, 40))
                };
                if is_self {
                    val.push_str(" (self-link)");
                }
                evidence.push(ev(format!("Inlink #{}", idx + 1), val));
            }
            let (action_label, action) = if !detail.inlinks.is_empty() {
                (
                    Some("Inspect Incoming Links ->".to_owned()),
                    Some(CalloutAction::OpenInlinks),
                )
            } else {
                (
                    Some("Open Parent Template ->".to_owned()),
                    Some(CalloutAction::OpenTemplate),
                )
            };
            callouts.push(PageCallout {
                tag: "ORPHAN".into(),
                message: if detail.inlinks.is_empty() {
                    "Unlinked orphan (0 inlinks)".into()
                } else {
                    "Unreachable from homepage (D0)".into()
                },
                detail: if detail.inlinks.is_empty() {
                    "Discovered via XML sitemap only. Add an internal link from a D1 or D2 hub."
                        .into()
                } else {
                    format!(
                        "{} inlink(s) come from self or unlinked pages. Link from a D1 or D2 hub.",
                        detail.inlinks.len()
                    )
                },
                status: CheckStatus::Warn,
                explanation: "The crawler could not reach this URL by clicking internal links from the homepage (D0) during this crawl. It was only found via XML sitemap or an isolated loop, which limits crawl discovery and PageRank flow.".into(),
                fix_hint: "Add a contextual internal link to this URL from a crawled hub page at depth D1 or D2, such as the parent category or template index.".into(),
                evidence,
                action_label,
                action,
            });
        } else if detail.inlinks.len() >= 20 {
            let editorial_in = detail
                .inlinks
                .iter()
                .filter(|l| !l.in_boilerplate_landmark)
                .count();
            let chrome_in = detail.inlinks.len().saturating_sub(editorial_in);
            let boiler_pct = (chrome_in as f32 / detail.inlinks.len() as f32) * 100.0;
            if boiler_pct >= 85.0 {
                let mut evidence = vec![
                    ev("Total inlinks", format!("{} internal link(s)", detail.inlinks.len())),
                    ev("Nav / chrome inlinks", format!("{chrome_in} ({boiler_pct:.0}%)")),
                    ev(
                        "Editorial body inlinks",
                        format!("{editorial_in} ({:.0}%)", 100.0 - boiler_pct),
                    ),
                ];
                for (idx, link) in detail
                    .inlinks
                    .iter()
                    .filter(|l| !l.in_boilerplate_landmark)
                    .take(2)
                    .enumerate()
                {
                    let path = short_url_path(&link.source_url);
                    let anchor = link.anchor_text.trim();
                    let val = if anchor.is_empty() {
                        path
                    } else {
                        format!("{path} · \"{}\"", truncate_inline(anchor, 40))
                    };
                    evidence.push(ev(format!("Editorial #{}", idx + 1), val));
                }
                callouts.push(PageCallout {
                    tag: "LINKS".into(),
                    message: format!("{boiler_pct:.0}% nav/chrome inlinks"),
                    detail: format!(
                        "Only {editorial_in} of {} inlinks sit inside editorial body copy.",
                        detail.inlinks.len()
                    ),
                    status: CheckStatus::Warn,
                    explanation: "Most internal links pointing here sit inside repeated header, nav, sidebar, or footer chrome rather than body prose. Search engines give stronger topical relevance signals to contextual links inside editorial content.".into(),
                    fix_hint: "Add contextual internal links to this page from body paragraphs on closely related guides or category pages using descriptive anchor text.".into(),
                    evidence,
                    action_label: Some("Inspect Incoming Links ->".into()),
                    action: Some(CalloutAction::OpenInlinks),
                });
            }
        }

        if row.word_count < 300 && row.status_code < 400 {
            covered_codes.insert("thin_content");
            let evidence = vec![
                ev("Word count", format!("{} words", row.word_count)),
                ev("Site median", format!("{med_words} words")),
                ev("Threshold", "< 300 words flagged as thin"),
                ev("Headings", format!("{} heading tag(s)", detail.heading_count)),
            ];
            callouts.push(PageCallout {
                tag: "THIN".into(),
                message: format!("Thin content ({} words)", row.word_count),
                detail: format!("Below 300w threshold (site median {med_words}w)."),
                status: CheckStatus::Warn,
                explanation: "Pages with very little visible copy often struggle to satisfy search intent or stand apart from similar URLs on the site. Search engines may treat thin pages as low-value or soft-404 candidates.".into(),
                fix_hint: "Expand the main body copy with concrete specs, answers, or examples for this topic, or consolidate this page into a stronger parent URL.".into(),
                evidence,
                action_label: Some("Inspect Page Content ->".into()),
                action: Some(CalloutAction::OpenContent { section_index: None }),
            });
        }

        if detail.images_missing_alt > 0 {
            covered_codes.insert("images_missing_alt");
            let with_alt = detail
                .images_count
                .saturating_sub(detail.images_missing_alt);
            let alt_pct = if detail.images_count == 0 {
                100.0
            } else {
                (with_alt as f32 / detail.images_count as f32) * 100.0
            };
            let evidence = vec![
                ev(
                    "Coverage",
                    format!("{with_alt}/{} images ({alt_pct:.0}%)", detail.images_count),
                ),
                ev("Missing alt", format!("{} image(s)", detail.images_missing_alt)),
            ];
            callouts.push(PageCallout {
                tag: "MEDIA".into(),
                message: format!(
                    "{} of {} images missing alt text",
                    detail.images_missing_alt, detail.images_count
                ),
                detail: format!("{alt_pct:.0}% alt text coverage across page images."),
                status: CheckStatus::Warn,
                explanation: "Missing alt attributes hurt screen-reader accessibility and remove text context for Google Image Search. Informative images need short descriptive alt text; purely decorative icons should use empty alt=\"\".".into(),
                fix_hint: "Add concise descriptive alt text to the informative images listed above, or set explicit alt=\"\" on decorative UI icons.".into(),
                evidence,
                action_label: Some("Inspect Page Content ->".into()),
                action: Some(CalloutAction::OpenContent { section_index: None }),
            });
        }

        for iss in detail
            .issues
            .iter()
            .filter(|i| i.severity != IssueSeverity::Critical)
        {
            if covered_codes.insert(iss.code.as_str()) && callouts.len() < 5 {
                let tag = match iss.severity {
                    IssueSeverity::Warning => "WARN",
                    _ => "NOTICE",
                };
                callouts.push(build_issue_callout(iss, detail, tag, CheckStatus::Warn));
            }
        }

        if let Some(hist) = history
            && let Some(delta) = &hist.active_vs_previous
            && callouts.len() < 6
        {
            let mut parts = Vec::new();
            if delta.issues_diff < 0 {
                parts.push(format!("{} issue(s) fixed", -delta.issues_diff));
            } else if delta.issues_diff > 0 {
                parts.push(format!("+{} new issue(s)", delta.issues_diff));
            }
            if delta.ttfb_diff_ms.abs() >= 30 {
                parts.push(format!("{:+}ms TTFB", delta.ttfb_diff_ms));
            }
            if delta.word_diff.abs() >= 25 {
                parts.push(format!("{:+}w", delta.word_diff));
            }
            if delta.depth_diff != 0 {
                parts.push(format!("depth {:+}", delta.depth_diff));
            }
            if !parts.is_empty() {
                let st = if delta.issues_diff > 0 || delta.ttfb_diff_ms >= 120 {
                    CheckStatus::Warn
                } else {
                    CheckStatus::Pass
                };
                let mut evidence = vec![ev(
                    "Compared run",
                    format!("Run #{} -> active run", delta.previous_run_id),
                )];
                if let Some((old_st, new_st)) = delta.status_changed {
                    evidence.push(ev("HTTP status", format!("{old_st} -> {new_st}")));
                }
                if delta.issues_diff != 0 {
                    evidence.push(ev("Issues delta", format!("{:+}", delta.issues_diff)));
                }
                if delta.ttfb_diff_ms.abs() >= 30 {
                    evidence.push(ev(
                        "TTFB delta",
                        format!("{:+}ms (now {}ms)", delta.ttfb_diff_ms, row.response_time_ms),
                    ));
                }
                if delta.word_diff.abs() >= 25 {
                    evidence.push(ev(
                        "Word count delta",
                        format!("{:+}w (now {}w)", delta.word_diff, row.word_count),
                    ));
                }
                if delta.depth_diff != 0 {
                    evidence.push(ev(
                        "Crawl depth",
                        format!("{:+} (now D{})", delta.depth_diff, row.depth),
                    ));
                }
                if delta.inlinks_diff != 0 {
                    evidence.push(ev("Inlinks delta", format!("{:+}", delta.inlinks_diff)));
                }
                if delta.html_changed {
                    evidence.push(ev("HTML snapshot", "Markup changed since previous run"));
                }
                evidence.truncate(8);
                let (explanation, fix_hint) = if st == CheckStatus::Warn {
                    (
                        "Comparing this crawl snapshot against the previous saved run detected a regression in issue count or server response speed.",
                        "Open crawl history to pinpoint what changed since the prior run and verify whether a recent deploy introduced the regression.",
                    )
                } else {
                    (
                        "Comparing this crawl snapshot against the previous saved run highlights measurable changes in page health, size, depth, or latency.",
                        "Open crawl history to review the full timeline of status, content, and latency changes across runs.",
                    )
                };
                callouts.push(PageCallout {
                    tag: "EVOLUTION".into(),
                    message: format!("Changed vs Run #{}", delta.previous_run_id),
                    detail: parts.join(" · "),
                    status: st,
                    explanation: explanation.into(),
                    fix_hint: fix_hint.into(),
                    evidence,
                    action_label: Some("Inspect Run History ->".into()),
                    action: Some(CalloutAction::OpenHistory),
                });
            }
        }

        // Sort strictly Fail -> Warn -> Pass so the operator's eye hits the highest urgency first.
        callouts.sort_by_key(|c| match c.status {
            CheckStatus::Fail => 0u8,
            CheckStatus::Warn => 1u8,
            CheckStatus::Pass => 2u8,
        });
        callouts.truncate(6);

        // 1-sentence executive takeaway (strictly aligned with VerdictTone)
        let role_prose = if is_orphan {
            "unlinked page".to_owned()
        } else if row.depth == 0 {
            "D0 root page".to_owned()
        } else if row.depth == 1 && detail.inlinks.len() >= 15 {
            "D1 navigation hub".to_owned()
        } else if row.word_count >= 1200 {
            format!("long-form D{} page", row.depth)
        } else if row.word_count < 300 {
            format!("thin D{} page", row.depth)
        } else {
            format!("D{} page", row.depth)
        };
        let executive_summary = if row.status_code >= 400 {
            format!(
                "Broken URL (HTTP {}) receiving {} internal inlinks. Fix or redirect incoming links.",
                row.status_code,
                detail.inlinks.len()
            )
        } else if crit_n > 0 {
            let names: Vec<String> = detail
                .issues
                .iter()
                .filter(|i| i.severity == IssueSeverity::Critical)
                .take(2)
                .map(|i| human_issue_label(&i.code))
                .collect();
            format!(
                "{} critical fault{} ({}) on this {}w page at D{} ({}ms TTFB).",
                crit_n,
                if crit_n == 1 { "" } else { "s" },
                names.join(" + "),
                row.word_count,
                row.depth,
                row.response_time_ms
            )
        } else if tone != VerdictTone::Healthy {
            let mut reasons = Vec::new();
            if row.response_time_ms >= 800 {
                reasons.push(format!(
                    "{}ms TTFB ({slow_ratio:.1}x p50)",
                    row.response_time_ms
                ));
            }
            if is_orphan {
                reasons.push("unreachable from D0".to_owned());
            }
            if warn_n > 0 {
                for iss in detail
                    .issues
                    .iter()
                    .filter(|i| i.severity == IssueSeverity::Warning)
                    .take(2)
                {
                    reasons.push(human_issue_label(&iss.code).to_ascii_lowercase());
                }
            }
            if reasons.is_empty() && detail.images_missing_alt > 0 {
                reasons.push(format!("{} images missing alt", detail.images_missing_alt));
            }
            if reasons.is_empty() {
                format!(
                    "Needs attention on this {} ({}w, {}ms TTFB).",
                    role_prose, row.word_count, row.response_time_ms
                )
            } else {
                format!("Needs attention: {}.", reasons.join(" · "))
            }
        } else if info_n > 0 {
            format!(
                "Healthy {} ({}w, {} inlinks, {}ms TTFB). Only {} minor notice{}.",
                role_prose,
                row.word_count,
                detail.inlinks.len(),
                row.response_time_ms,
                info_n,
                if info_n == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "Healthy {} ({}w, {} inlinks, {}ms TTFB) with zero faults.",
                role_prose,
                row.word_count,
                detail.inlinks.len(),
                row.response_time_ms
            )
        };

        Self {
            score,
            tone,
            role_label,
            executive_summary,
            callouts,
            checklist,
        }
    }
}

fn apply_content_analysis(
    digest: &mut PageDigest,
    detail: &PageInspectorData,
    ca: &ContentAnalysis,
) {
    // Enrich existing MEDIA callout with concrete missing-alt image rows from DOM analysis.
    if !ca.missing_alt_images.is_empty()
        && let Some(media) = digest.callouts.iter_mut().find(|c| c.tag == "MEDIA")
    {
        media.evidence = build_missing_alt_evidence(detail, ca);
    }

    let has_images_alt = detail.images_missing_alt > 0
        || detail
            .issues
            .iter()
            .any(|i| matches!(i.code.as_str(), "images_missing_alt" | "missing_alt_text"))
        || digest.callouts.iter().any(|c| c.tag == "MEDIA");
    let has_missing_h1 = detail.issues.iter().any(|i| i.code == "missing_h1")
        || digest
            .callouts
            .iter()
            .any(|c| c.message.to_ascii_lowercase().contains("missing h1"));

    let preexisting_tags: HashSet<String> =
        digest.callouts.iter().map(|c| c.tag.clone()).collect();
    let mut seen_messages: HashSet<String> = digest
        .callouts
        .iter()
        .map(|c| c.message.trim().to_ascii_lowercase())
        .collect();
    let mut seen_codes: HashSet<String> = HashSet::new();

    let mut try_push_lint = |lint: &ContentLint, callouts: &mut Vec<PageCallout>| {
        let code = lint.code.as_str();
        if matches!(code, "images_missing_alt" | "missing_alt_text") && has_images_alt {
            return;
        }
        if code == "missing_h1" && has_missing_h1 {
            return;
        }
        if code == "thin_content" && preexisting_tags.contains("THIN") {
            return;
        }
        if !seen_codes.insert(code.to_owned()) {
            return;
        }
        let tag = content_lint_tag(code);
        if preexisting_tags.contains(tag) {
            return;
        }
        let msg_key = lint.headline.trim().to_ascii_lowercase();
        if msg_key.is_empty() || !seen_messages.insert(msg_key) {
            return;
        }
        let status = match lint.severity {
            ContentLintSeverity::Critical => CheckStatus::Fail,
            ContentLintSeverity::Warning | ContentLintSeverity::Info => CheckStatus::Warn,
        };
        callouts.push(build_content_lint_callout(lint, ca, tag, status));
    };

    // 1. Critical content lints first so they outrank warnings/notices.
    for lint in ca
        .lints
        .iter()
        .filter(|l| l.severity == ContentLintSeverity::Critical)
    {
        try_push_lint(lint, &mut digest.callouts);
    }

    // 2. Warning content lints (defer link_starved_section until space check).
    for lint in ca.lints.iter().filter(|l| {
        l.severity == ContentLintSeverity::Warning && l.code != "link_starved_section"
    }) {
        try_push_lint(lint, &mut digest.callouts);
    }

    // 3. link_starved_section if space allows.
    for lint in ca
        .lints
        .iter()
        .filter(|l| l.code == "link_starved_section")
    {
        if digest.callouts.len() < 6 {
            try_push_lint(lint, &mut digest.callouts);
        }
    }

    // Gentle score adjustment for high-signal structural/pacing faults (-4 each, max -12).
    let mut penalty: i32 = 0;
    let mut penalized_codes: HashSet<&str> = HashSet::new();
    for lint in &ca.lints {
        if matches!(
            lint.severity,
            ContentLintSeverity::Critical | ContentLintSeverity::Warning
        ) && matches!(
            lint.code.as_str(),
            "multiple_h1" | "skipped_heading_level" | "boilerplate_bloat" | "wall_of_text"
        ) && penalized_codes.insert(lint.code.as_str())
        {
            penalty = (penalty + 4).min(12);
        }
    }
    if penalty > 0 {
        digest.score = (i32::from(digest.score) - penalty).clamp(5, 100) as u8;
        if digest.tone == VerdictTone::Healthy && digest.score < 88 {
            digest.tone = VerdictTone::Caution;
            if digest.executive_summary.starts_with("Healthy") {
                let fault_names: Vec<&str> = ca
                    .lints
                    .iter()
                    .filter(|l| {
                        matches!(
                            l.severity,
                            ContentLintSeverity::Critical | ContentLintSeverity::Warning
                        )
                    })
                    .map(|l| l.headline.as_str())
                    .take(2)
                    .collect();
                if !fault_names.is_empty() {
                    digest.executive_summary =
                        format!("Needs attention: {}.", fault_names.join(" · "));
                }
            }
        }
    }
}

fn apply_structured_data(digest: &mut PageDigest, sd: &StructuredDataAnalysis) {
    if let Some(check) = digest.checklist.iter_mut().find(|c| c.label == "Schema") {
        if sd.syntax_error_count > 0 {
            check.status = CheckStatus::Fail;
            check.value = format!("{} syntax err", sd.syntax_error_count);
        } else if sd.error_count() > 0 {
            check.status = CheckStatus::Warn;
            check.value = format!("{} err · {} types", sd.error_count(), sd.entities.len());
        } else if !sd.entities.is_empty() {
            check.status = CheckStatus::Pass;
            let eligible = sd.eligible_rich_count();
            check.value = if eligible > 0 {
                format!("{eligible} eligible")
            } else {
                format!("{} types · {}/100", sd.entities.len(), sd.health_score)
            };
        } else {
            check.status = CheckStatus::Warn;
            check.value = "None".into();
        }
    }

    let mut seen_messages: HashSet<String> = digest
        .callouts
        .iter()
        .map(|c| c.message.trim().to_ascii_lowercase())
        .collect();
    let mut seen_finding_keys: HashSet<(String, Option<String>)> = HashSet::new();
    let mut summary_reasons: Vec<String> = Vec::new();

    let mut push_schema_finding = |finding: &SchemaFinding, callouts: &mut Vec<PageCallout>| {
        let key = (finding.code.clone(), finding.entity_type.clone());
        if !seen_finding_keys.insert(key) {
            return;
        }
        let headline = schema_finding_headline(finding);
        let msg_key = headline.trim().to_ascii_lowercase();
        if msg_key.is_empty() || !seen_messages.insert(msg_key) {
            return;
        }
        let tag = if finding.category == "Parity" {
            "PARITY"
        } else {
            "SCHEMA"
        };
        let status = match finding.severity {
            SchemaSeverity::Error => CheckStatus::Fail,
            SchemaSeverity::Warning | SchemaSeverity::Info => CheckStatus::Warn,
        };
        if summary_reasons.len() < 2 {
            summary_reasons.push(headline.clone());
        }
        callouts.push(build_schema_finding_callout(
            finding, sd, tag, headline, status,
        ));
    };

    // 1. Error-level schema findings first (broken JSON-LD syntax, ineligible rich results).
    for finding in sd
        .findings
        .iter()
        .filter(|f| f.severity == SchemaSeverity::Error)
    {
        push_schema_finding(finding, &mut digest.callouts);
    }

    // 2. High-signal schema warnings (HTML parity mismatches, syntax & rich-result warnings).
    for finding in sd.findings.iter().filter(|f| {
        f.severity == SchemaSeverity::Warning
            && matches!(f.category.as_str(), "Parity" | "Syntax" | "Rich Result")
    }) {
        push_schema_finding(finding, &mut digest.callouts);
    }

    // Gentle score adjustment for broken JSON-LD syntax, ineligible rich results, and parity faults.
    let mut penalty: i32 = 0;
    if sd.syntax_error_count > 0 {
        penalty += 8;
    }
    if sd.rich_results.iter().any(|r| !r.eligible) {
        penalty += 4;
    }
    if sd
        .findings
        .iter()
        .any(|f| f.severity == SchemaSeverity::Warning && f.category == "Parity")
    {
        penalty += 4;
    }
    penalty = penalty.min(12);

    if penalty > 0 {
        digest.score = (i32::from(digest.score) - penalty).clamp(5, 100) as u8;
        if digest.tone == VerdictTone::Healthy
            && (digest.score < 88 || sd.syntax_error_count > 0)
        {
            digest.tone = VerdictTone::Caution;
            if digest.executive_summary.starts_with("Healthy") && !summary_reasons.is_empty() {
                digest.executive_summary =
                    format!("Needs attention: {}.", summary_reasons.join(" · "));
            }
        }
    }
}

fn schema_finding_headline(finding: &SchemaFinding) -> String {
    match finding.code.as_str() {
        "schema_json_ld_syntax_error" => "Broken JSON-LD syntax".to_owned(),
        "schema_rich_result_invalid" => match finding.entity_type.as_deref() {
            Some(ty) => format!("{ty} rich result ineligible"),
            None => "Rich result ineligible".to_owned(),
        },
        "schema_parity_headline_mismatch" => "Schema headline disagrees with H1/title".to_owned(),
        "schema_parity_url_mismatch" => "Schema URL disagrees with canonical".to_owned(),
        "schema_parity_faq_hidden" => "FAQPage questions hidden from HTML".to_owned(),
        "schema_parity_breadcrumb_mismatch" => "BreadcrumbList final item mismatch".to_owned(),
        "schema_relative_media_url" => "Relative media URL in structured data".to_owned(),
        "schema_invalid_context" => "Missing or invalid schema @context".to_owned(),
        "schema_dangling_id_ref" => "Dangling @id reference in JSON-LD".to_owned(),
        "schema_breadcrumb_positions" => "Non-sequential BreadcrumbList positions".to_owned(),
        "schema_breadcrumb_missing_item" => "BreadcrumbList item missing URL".to_owned(),
        "schema_article_headline_long" => "Article schema headline too long".to_owned(),
        "schema_invalid_duration" => "Invalid ISO-8601 duration in schema".to_owned(),
        _ => finding.message.clone(),
    }
}

fn content_lint_tag(code: &str) -> &'static str {
    match code {
        "multiple_h1"
        | "missing_h1"
        | "skipped_heading_level"
        | "empty_section"
        | "empty_heading"
        | "chrome_polluted_heading" => "OUTLINE",
        "boilerplate_bloat" | "low_signal_ratio" => "BLOAT",
        "wall_of_text" | "dense_section" | "dense_passage" => "WALL",
        "link_starved_section" | "duplicate_link_target" | "duplicate_links" => "LINKS",
        "buried_lead" | "weak_lead" | "title_h1_mismatch" | "title_lead_mismatch" => "LEAD",
        other if other.contains("bloat") || other.contains("chrome") || other.contains("signal") => {
            "BLOAT"
        }
        other if other.contains("wall") || other.contains("dense") || other.contains("readability") => {
            "WALL"
        }
        other if other.contains("link") || other.contains("anchor") => "LINKS",
        other if other.contains("lead") || other.contains("title") => "LEAD",
        _ => "OUTLINE",
    }
}

fn ev(label: impl Into<String>, value: impl Into<String>) -> CalloutEvidenceItem {
    CalloutEvidenceItem {
        label: label.into(),
        value: value.into(),
    }
}

fn truncate_inline(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let budget = max_chars.saturating_sub(3);
    let cutoff = trimmed
        .char_indices()
        .nth(budget)
        .map(|(i, _)| i)
        .unwrap_or(trimmed.len());
    format!("{}...", trimmed[..cutoff].trim_end())
}

fn same_url_loose(a: &str, b: &str) -> bool {
    let na = a.trim().trim_end_matches('/');
    let nb = b.trim().trim_end_matches('/');
    na.eq_ignore_ascii_case(nb)
}

fn build_missing_alt_evidence(
    detail: &PageInspectorData,
    ca: &ContentAnalysis,
) -> Vec<CalloutEvidenceItem> {
    let mut rows = Vec::new();
    for img in ca.missing_alt_images.iter().take(8) {
        let label = match (img.in_chrome, img.section_heading.as_deref()) {
            (true, Some(loc)) => format!("Chrome · {}", truncate_inline(loc, 32)),
            (true, None) => "Chrome".to_owned(),
            (false, Some(sec)) => format!("Body · {}", truncate_inline(sec, 32)),
            (false, None) => "Body".to_owned(),
        };
        let value = match (img.width, img.height) {
            (Some(w), Some(h)) => format!("{} ({w}x{h})", img.src),
            (Some(w), None) => format!("{} ({w}w)", img.src),
            (None, Some(h)) => format!("{} ({h}h)", img.src),
            (None, None) => img.src.clone(),
        };
        rows.push(ev(label, value));
    }
    if ca.missing_alt_images.len() > 8 {
        let total = (detail.images_missing_alt as usize).max(ca.missing_alt_images.len());
        let extra = total.saturating_sub(8);
        if extra > 0 {
            rows.push(ev(
                "More images",
                format!("+{extra} additional image(s) missing alt text"),
            ));
        }
    }
    rows
}

fn build_issue_callout(
    iss: &PageIssue,
    detail: &PageInspectorData,
    tag: &str,
    status: CheckStatus,
) -> PageCallout {
    let row = &detail.row;
    let (explanation, fix_hint, mut evidence, action_label, action) = match iss.code.as_str() {
        "canonical_mismatch" => (
            "The canonical link tag points to a different URL than this page. Search engines typically consolidate ranking signals onto the canonical target and may drop this URL from the index.",
            "Update <link rel=\"canonical\"> to self-reference this page if it should rank on its own, or update internal links to point to the canonical URL.",
            vec![
                ev("Final URL", row.final_url.clone()),
                ev(
                    "Canonical",
                    detail
                        .canonical_url
                        .clone()
                        .unwrap_or_else(|| "(missing)".into()),
                ),
            ],
            Some("Show Technical Metadata ->".to_owned()),
            Some(CalloutAction::ExpandTechnicalMeta),
        ),
        "noindex" => (
            "A robots noindex directive instructs search engines to exclude this URL from search results. Any organic ranking potential for this page stays blocked while noindex is present.",
            "Remove noindex from the robots meta tag or HTTP header if this page should appear in search, or remove it from sitemaps if exclusion is intentional.",
            vec![
                ev(
                    "Robots",
                    detail
                        .robots_meta
                        .clone()
                        .unwrap_or_else(|| "noindex".into()),
                ),
                ev("Status", format!("HTTP {}", row.status_code)),
                ev(
                    "Internal inlinks",
                    format!("{} page(s) link here", detail.inlinks.len()),
                ),
            ],
            Some("Show Technical Metadata ->".to_owned()),
            Some(CalloutAction::ExpandTechnicalMeta),
        ),
        "missing_title" => {
            let mut items = vec![
                ev("Title", "(missing)"),
                ev("Target length", "30-60 characters"),
            ];
            if let Some(h1) = &row.h1 {
                items.push(ev("Page H1", truncate_inline(h1, 80)));
            }
            (
                "The HTML <title> tag is the primary headline shown in search results and browser tabs, and a strong relevance signal. Without it, search engines synthesize a fallback title from body text.",
                "Add a unique descriptive <title> tag between 30 and 60 characters summarizing this page's main topic.",
                items,
                Some("Show Technical Metadata ->".to_owned()),
                Some(CalloutAction::ExpandTechnicalMeta),
            )
        }
        "long_title" | "title_too_long" => {
            let title = row.title.as_deref().unwrap_or("");
            let len = title.chars().count();
            let mut items = vec![ev("Title length", format!("{len}c (target 30-60c)"))];
            if !title.is_empty() {
                items.push(ev("Title", truncate_inline(title, 90)));
            }
            (
                "Overly long <title> tags are frequently truncated or rewritten by search engines in result listings, hiding important topic terms or brand names.",
                "Tighten the <title> tag to 30-60 characters with the primary topic near the front.",
                items,
                Some("Show Technical Metadata ->".to_owned()),
                Some(CalloutAction::ExpandTechnicalMeta),
            )
        }
        "short_title" | "title_too_short" => {
            let title = row.title.as_deref().unwrap_or("");
            let len = title.chars().count();
            let mut items = vec![ev("Title length", format!("{len}c (target 30-60c)"))];
            if !title.is_empty() {
                items.push(ev("Title", truncate_inline(title, 90)));
            }
            (
                "Very short <title> tags provide limited topical context for search engines and less informative snippets for searchers.",
                "Expand the <title> tag to 30-60 characters with clear, specific topic terms.",
                items,
                Some("Show Technical Metadata ->".to_owned()),
                Some(CalloutAction::ExpandTechnicalMeta),
            )
        }
        "missing_meta_description" => {
            let mut items = vec![
                ev("Meta description", "(missing)"),
                ev("Target length", "120-160 characters"),
            ];
            if let Some(title) = &row.title {
                items.push(ev("Page title", truncate_inline(title, 80)));
            }
            (
                "A meta description provides the summary snippet search engines often display below your title. Without one, search engines auto-extract fragments that may miss your core answer.",
                "Write a unique <meta name=\"description\"> of 120-160 characters summarizing what visitors get on this page.",
                items,
                Some("Show Technical Metadata ->".to_owned()),
                Some(CalloutAction::ExpandTechnicalMeta),
            )
        }
        "long_meta_description"
        | "meta_description_too_long"
        | "short_meta_description"
        | "meta_description_too_short" => {
            let meta = detail.meta_description.as_deref().unwrap_or("");
            let len = meta.chars().count();
            let mut items = vec![ev("Meta length", format!("{len}c (target 120-160c)"))];
            if !meta.is_empty() {
                items.push(ev("Meta description", truncate_inline(meta, 110)));
            }
            (
                "Meta descriptions outside the 120-160 character sweet spot are often clipped or replaced by search engines when assembling snippets.",
                "Rewrite the meta description to 120-160 characters with the key takeaway up front.",
                items,
                Some("Show Technical Metadata ->".to_owned()),
                Some(CalloutAction::ExpandTechnicalMeta),
            )
        }
        "missing_h1" => {
            let mut items = vec![
                ev("H1", "(missing)"),
                ev(
                    "Total headings",
                    format!("{} heading tag(s)", detail.heading_count),
                ),
            ];
            if let Some(title) = &row.title {
                items.push(ev("Page title", truncate_inline(title, 80)));
            }
            (
                "The <h1> heading establishes the primary visible topic of the page for visitors, screen readers, and search crawlers. Omitting it weakens structural clarity and title alignment.",
                "Add a single descriptive <h1> inside the main content area aligned with the page <title>.",
                items,
                Some("Inspect Page Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index: None }),
            )
        }
        "redirect_chain" | "redirect" => {
            let hops_n = detail.redirect_chain.len().max(row.redirect_hops);
            let mut items = vec![ev("Hops", format!("{hops_n} redirect hop(s)"))];
            if !detail.redirect_chain.is_empty() {
                let mut parts: Vec<String> = detail
                    .redirect_chain
                    .iter()
                    .take(4)
                    .map(|h| format!("{} {}", h.status_code, short_url_path(&h.url)))
                    .collect();
                parts.push(format!("{} {}", row.status_code, short_url_path(&row.final_url)));
                items.push(ev("Redirect chain", parts.join(" -> ")));
            }
            items.push(ev("Final URL", row.final_url.clone()));
            if !detail.inlinks.is_empty() {
                items.push(ev(
                    "Internal inlinks",
                    format!("{} page(s) link to this redirecting URL", detail.inlinks.len()),
                ));
            }
            let has_redirect_outlinks = detail.outlink_statuses.values().any(|s| s.is_redirect());
            let (act_label, act) = if has_redirect_outlinks {
                (
                    Some("Filter Redirect Outlinks ->".to_owned()),
                    Some(CalloutAction::OpenOutlinks {
                        filter_redirects: true,
                        filter_broken: false,
                    }),
                )
            } else if !detail.inlinks.is_empty() {
                (
                    Some("Inspect Incoming Links ->".to_owned()),
                    Some(CalloutAction::OpenInlinks),
                )
            } else {
                (
                    Some("Re-fetch Live ->".to_owned()),
                    Some(CalloutAction::ReverifyLive),
                )
            };
            let expl = if iss.code == "redirect_chain" {
                "Multi-hop redirect chains add network round-trips for visitors, waste crawl budget, and risk losing link signals when crawlers stop following extra hops."
            } else {
                "This URL redirects before serving HTML. Pointing internal links directly at final destination URLs avoids unnecessary redirect latency."
            };
            (
                expl,
                "Update internal links and sitemaps to point straight to the final URL, and collapse multi-hop rules into a single 301 redirect.",
                items,
                act_label,
                act,
            )
        }
        "broken_outlinks" | "broken_links" => (
            "Outgoing links returning 4xx/5xx errors or network failures send readers to dead ends and leak link equity.",
            "Update or remove broken outgoing links on this page so every link resolves to a live 200 URL.",
            vec![ev("Finding", iss.message.clone())],
            Some("Filter Broken Outlinks ->".to_owned()),
            Some(CalloutAction::OpenOutlinks {
                filter_redirects: false,
                filter_broken: true,
            }),
        ),
        "redirect_outlinks" | "redirecting_outlinks" => (
            "Outgoing links pointing to redirecting URLs force extra HTTP round-trips for both visitors and search crawlers.",
            "Update outgoing href targets to point directly to each destination's final URL.",
            vec![ev("Finding", iss.message.clone())],
            Some("Filter Redirect Outlinks ->".to_owned()),
            Some(CalloutAction::OpenOutlinks {
                filter_redirects: true,
                filter_broken: false,
            }),
        ),
        "crawl_trap" => (
            "Parameterized filter or sort URLs can generate huge numbers of near-duplicate pages, trapping crawlers and wasting crawl budget.",
            "Disallow low-value parameter combinations in robots.txt or add a Weir rule, and canonicalize filtered views to the clean base URL.",
            vec![
                ev("URL", row.url.clone()),
                ev(
                    "Canonical",
                    detail
                        .canonical_url
                        .clone()
                        .unwrap_or_else(|| "(none)".into()),
                ),
                ev("Depth", format!("D{}", row.depth)),
            ],
            Some("Show Technical Metadata ->".to_owned()),
            Some(CalloutAction::ExpandTechnicalMeta),
        ),
        "cannibalization" => (
            "Multiple URLs on this site target overlapping search intent, splitting ranking signals and click share between competing pages.",
            "Differentiate each page's focus and headings, or consolidate duplicate intent onto one canonical URL with a 301 redirect.",
            vec![
                ev("URL", short_url_path(&row.url)),
                ev("Detail", iss.message.clone()),
            ],
            Some("Inspect Incoming Links ->".to_owned()),
            Some(CalloutAction::OpenInlinks),
        ),
        _ => (
            "This technical audit check detected a page condition that can reduce crawl efficiency, indexability, or search snippet quality.",
            "Inspect the page's technical metadata and re-fetch live after deploying a fix to verify the check clears.",
            vec![
                ev("Issue code", iss.code.clone()),
                ev("Detail", iss.message.clone()),
            ],
            Some("Show Technical Metadata ->".to_owned()),
            Some(CalloutAction::ExpandTechnicalMeta),
        ),
    };
    evidence.truncate(8);

    PageCallout {
        tag: tag.to_owned(),
        message: human_issue_label(&iss.code),
        detail: iss.message.clone(),
        status,
        explanation: explanation.into(),
        fix_hint: fix_hint.into(),
        evidence,
        action_label,
        action,
    }
}

fn find_lint_section<'a>(
    lint: &ContentLint,
    ca: &'a ContentAnalysis,
) -> Option<&'a ContentSection> {
    lint.section_order
        .and_then(|ord| ca.sections.iter().find(|s| s.order == ord))
        .or_else(|| {
            lint.headline.split_once(": ").and_then(|(_, suffix)| {
                let needle = suffix.trim();
                if needle.is_empty() {
                    return None;
                }
                ca.sections
                    .iter()
                    .find(|s| s.heading_text.trim().eq_ignore_ascii_case(needle))
            })
        })
}

fn format_section_heading(sec: &ContentSection) -> String {
    if sec.level == 0 {
        truncate_inline(&sec.heading_text, 64)
    } else {
        format!("H{}: {}", sec.level, truncate_inline(&sec.heading_text, 64))
    }
}

fn build_content_lint_callout(
    lint: &ContentLint,
    ca: &ContentAnalysis,
    tag: &str,
    status: CheckStatus,
) -> PageCallout {
    let matched_section = find_lint_section(lint, ca);
    let section_index = lint.section_order.or_else(|| matched_section.map(|s| s.order));

    let (explanation, fix_hint, mut evidence, action_label, action) = match lint.code.as_str() {
        "link_starved_section" => {
            let mut items = Vec::new();
            if let Some(sec) = matched_section {
                items.push(ev("Section", format_section_heading(sec)));
                items.push(ev(
                    "Length",
                    format!(
                        "{} words · {} paragraph(s)",
                        sec.word_count, sec.elements.paragraphs
                    ),
                ));
                items.push(ev(
                    "Links in section",
                    format!(
                        "{} internal · {} external",
                        sec.internal_link_count, sec.external_link_count
                    ),
                ));
            } else {
                items.push(ev("Detail", lint.detail.clone()));
            }
            (
                "Long editorial sections with zero internal links miss opportunities to connect readers and search crawlers to related pages on the site.",
                "Add 1 to 3 natural contextual internal links inside this section pointing to closely related pages or guides.",
                items,
                Some("Open Section in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        "multiple_h1" => {
            let mut items = vec![
                ev("H1 count", format!("{} H1 heading(s) in body", ca.headings_count.h1)),
                ev(
                    "Heading outline",
                    format!(
                        "H1:{} · H2:{} · H3:{} · H4+:{}",
                        ca.headings_count.h1,
                        ca.headings_count.h2,
                        ca.headings_count.h3,
                        ca.headings_count.h4 + ca.headings_count.h5 + ca.headings_count.h6
                    ),
                ),
            ];
            for (idx, sec) in ca.sections.iter().filter(|s| s.level == 1).take(4).enumerate() {
                items.push(ev(
                    format!("H1 #{}", idx + 1),
                    truncate_inline(&sec.heading_text, 72),
                ));
            }
            (
                "Having multiple <h1> tags inside main content dilutes the single primary topic signal and flattens the document outline for screen readers and crawlers.",
                "Keep one primary <h1> for the main page headline and demote secondary <h1> tags to <h2>.",
                items,
                Some("Inspect Outline in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        "skipped_heading_level" => {
            let mut items = Vec::new();
            if let Some(sec) = matched_section {
                items.push(ev("Section", format_section_heading(sec)));
            }
            items.push(ev(
                "Heading outline",
                format!(
                    "H1:{} · H2:{} · H3:{} · H4:{}",
                    ca.headings_count.h1,
                    ca.headings_count.h2,
                    ca.headings_count.h3,
                    ca.headings_count.h4
                ),
            ));
            items.push(ev("Detail", lint.detail.clone()));
            (
                "Jumping across heading levels (such as H2 straight to H4) breaks semantic nesting for screen readers and search passage extractors.",
                "Adjust heading tags so subtopics step down one level at a time (H1 -> H2 -> H3) without skipped levels.",
                items,
                Some("Inspect Outline in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        "chrome_polluted_heading" | "chrome_headings" => {
            let mut items = vec![ev(
                "Chrome headings",
                format!("{} heading(s) outside main content", ca.chrome_headings.len()),
            )];
            for ch in ca.chrome_headings.iter().take(5) {
                let tag_name = ch.tag.trim().trim_matches(['<', '>']);
                let lm = ch.landmark.trim().trim_matches(['<', '>']);
                items.push(ev(
                    format!("<{tag_name}> in <{lm}>"),
                    truncate_inline(&ch.text, 72),
                ));
            }
            (
                "Heading tags (<h1>-<h6>) placed inside nav, header, sidebar, or footer chrome inject repetitive boilerplate labels into the page's document outline.",
                "Replace chrome heading tags with styled <span>, <p>, or <div> labels so only editorial copy uses heading tags.",
                items,
                Some("Inspect Outline in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        "missing_h1" => (
            "Editorial content without an <h1> heading lacks a clear primary topic anchor for readers, assistive tools, and search crawlers.",
            "Add a single descriptive <h1> at the top of the main content area aligned with the page <title>.",
            vec![
                ev("Body words", format!("{} words", ca.body_words)),
                ev(
                    "Heading outline",
                    format!(
                        "H1:{} · H2:{} · H3:{}",
                        ca.headings_count.h1, ca.headings_count.h2, ca.headings_count.h3
                    ),
                ),
            ],
            Some("Inspect Outline in Content ->".to_owned()),
            Some(CalloutAction::OpenContent { section_index }),
        ),
        "empty_heading" | "empty_section" => {
            let mut items = Vec::new();
            if let Some(sec) = matched_section {
                items.push(ev("Section", format_section_heading(sec)));
                items.push(ev("Word count", format!("{} words", sec.word_count)));
            }
            items.push(ev("Detail", lint.detail.clone()));
            (
                "Empty headings or heading sections with zero body copy break reading flow and leave search and AI passage chunkers with hollow outline nodes.",
                "Add helpful copy beneath this heading or remove the unused placeholder heading tag.",
                items,
                Some("Inspect Outline in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        "wall_of_text" | "dense_section" | "dense_passage" => {
            let mut items = Vec::new();
            if let Some(sec) = matched_section {
                items.push(ev("Section", format_section_heading(sec)));
                items.push(ev(
                    "Size",
                    format!("{} words (~{} tokens)", sec.word_count, sec.estimated_tokens),
                ));
                items.push(ev(
                    "Structure",
                    format!(
                        "{} paragraph(s) · {} list(s) · {} table(s)",
                        sec.elements.paragraphs, sec.elements.lists, sec.elements.tables
                    ),
                ));
            } else {
                items.push(ev("Detail", lint.detail.clone()));
            }
            items.push(ev(
                "Passage readiness",
                format!(
                    "{}/100 ({} ideal chunk(s))",
                    ca.passage.score, ca.passage.ideal_chunk_sections
                ),
            ));
            (
                "Long uninterrupted walls of prose are hard for readers to scan and hard for search and AI engines to extract as self-contained answer passages.",
                "Split this section with H3 subheadings, concise bullet lists, or a structured comparison table.",
                items,
                Some("Inspect in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        "boilerplate_bloat" | "low_signal_ratio" => {
            let chrome_pct = 100u8.saturating_sub(ca.signal_ratio_pct);
            (
                "A low editorial-to-chrome word ratio means template navigation, sidebars, and footers outweigh the unique page copy. Heavy boilerplate dilutes topical relevance across the site.",
                "Trim repetitive navigation or sidebar chrome on this template, or expand the unique editorial body copy.",
                vec![
                    ev(
                        "Signal ratio",
                        format!("{}% body · {chrome_pct}% chrome", ca.signal_ratio_pct),
                    ),
                    ev(
                        "Body vs chrome",
                        format!("{} body words vs {} chrome words", ca.body_words, ca.chrome_words),
                    ),
                    ev(
                        "Total words",
                        format!("{} words ({})", ca.total_words, ca.boundary_kind.label()),
                    ),
                ],
                Some("Inspect in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index: None }),
            )
        }
        "duplicate_target_anchors"
        | "duplicate_link_targets"
        | "duplicate_link_target"
        | "duplicate_links" => {
            let mut items = Vec::new();
            let preferred: Vec<_> = ca
                .duplicate_link_targets
                .iter()
                .filter(|d| d.anchors.len() >= 2)
                .collect();
            let list = if preferred.is_empty() {
                ca.duplicate_link_targets.iter().collect::<Vec<_>>()
            } else {
                preferred
            };
            for dup in list.into_iter().take(5) {
                let anchors: Vec<String> = dup
                    .anchors
                    .iter()
                    .take(3)
                    .map(|a| format!("\"{}\"", truncate_inline(a, 28)))
                    .collect();
                items.push(ev(
                    format!("{} ({}x)", short_url_path(&dup.target_url), dup.occurrences),
                    anchors.join(", "),
                ));
            }
            if items.is_empty() {
                items.push(ev("Detail", lint.detail.clone()));
            }
            (
                "Linking to the same internal URL multiple times on one page with conflicting anchor text sends mixed relevance signals because search engines typically weight the first link's anchor most strongly.",
                "Align anchor text on repeated internal links to the same destination, or keep one clear descriptive link in the best spot.",
                items,
                Some("Inspect in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        "dense_link_section" => {
            let mut items = Vec::new();
            if let Some(sec) = matched_section {
                items.push(ev("Section", format_section_heading(sec)));
                items.push(ev("Word count", format!("{} words", sec.word_count)));
                items.push(ev(
                    "Links in section",
                    format!(
                        "{} internal · {} external",
                        sec.internal_link_count, sec.external_link_count
                    ),
                ));
            } else {
                items.push(ev("Detail", lint.detail.clone()));
            }
            (
                "Sections crowded with excessive links relative to surrounding prose dilute link equity and make body copy harder to read.",
                "Prune low-value or redundant links in this section and keep only the strongest contextual references.",
                items,
                Some("Inspect in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        "long_lead_paragraph" | "buried_lead" | "weak_lead" => {
            let mut items = vec![ev(
                "Answer-first leads",
                format!(
                    "{}/{} concise leads",
                    ca.passage.answer_first_leads_ok, ca.passage.answer_first_leads_total
                ),
            )];
            for sec in ca
                .sections
                .iter()
                .filter(|s| (s.level == 1 || s.level == 2) && s.lead_paragraph_words > 85)
                .take(4)
            {
                items.push(ev(
                    format!("H{} lead", sec.level),
                    format!(
                        "{} ({} words)",
                        truncate_inline(&sec.heading_text, 48),
                        sec.lead_paragraph_words
                    ),
                ));
            }
            (
                "Opening a section with an overly long lead paragraph buries the core takeaway and weakens passage extraction for search snippets and AI answers.",
                "Start key H1 and H2 sections with a crisp 2-sentence answer-first lead under 60 words before expanding into details.",
                items,
                Some("Inspect in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
        _ => {
            let mut items = Vec::new();
            if let Some(sec) = matched_section {
                items.push(ev("Section", format_section_heading(sec)));
                items.push(ev(
                    "Metrics",
                    format!(
                        "{} words · {} internal link(s)",
                        sec.word_count, sec.internal_link_count
                    ),
                ));
            }
            items.push(ev("Detail", lint.detail.clone()));
            (
                "This content structure check flagged a heading, pacing, or internal-link issue in the page's editorial body.",
                "Inspect this section in the Content tab and tighten its outline, readability, or contextual links.",
                items,
                Some("Inspect in Content ->".to_owned()),
                Some(CalloutAction::OpenContent { section_index }),
            )
        }
    };
    evidence.truncate(8);

    PageCallout {
        tag: tag.to_owned(),
        message: lint.headline.clone(),
        detail: lint.detail.clone(),
        status,
        explanation: explanation.into(),
        fix_hint: fix_hint.into(),
        evidence,
        action_label,
        action,
    }
}

fn find_mismatched_parity_check<'a>(
    finding: &SchemaFinding,
    sd: &'a StructuredDataAnalysis,
) -> Option<&'a SchemaParityCheck> {
    let keyword = match finding.code.as_str() {
        "schema_parity_headline_mismatch" => Some("headline"),
        "schema_parity_url_mismatch" => Some("schema url"),
        "schema_parity_faq_hidden" => Some("faq"),
        "schema_parity_breadcrumb_mismatch" => Some("breadcrumb"),
        _ => None,
    };
    if let Some(kw) = keyword
        && let Some(found) = sd
            .parity_checks
            .iter()
            .find(|c| !c.matched && c.label.to_ascii_lowercase().contains(kw))
    {
        return Some(found);
    }
    sd.parity_checks.iter().find(|c| !c.matched)
}

fn build_schema_finding_callout(
    finding: &SchemaFinding,
    sd: &StructuredDataAnalysis,
    tag: &str,
    headline: String,
    status: CheckStatus,
) -> PageCallout {
    let explanation = match finding.category.as_str() {
        "Syntax" => {
            "Invalid JSON prevents Google and AI search engines from parsing the entire <script type=\"application/ld+json\"> block, causing every entity inside it to be ignored."
        }
        "Rich Result" => {
            "Google requires specific Schema.org properties to be present and valid before showing rich snippets such as pricing, ratings, breadcrumbs, or FAQs in search results."
        }
        "Parity" => {
            "Schema.org claims should match visible page HTML 1:1 so search engines trust the structured markup and keep rich results eligible."
        }
        "Social" => {
            "Complete OpenGraph and Twitter Card tags with absolute image URLs control how shared links preview across social feeds, chat apps, and AI discovery surfaces."
        }
        _ => {
            "Complete discovery metadata such as hreflang, canonical alignment, and feed links helps search engines index international variants and syndication URLs accurately."
        }
    };

    let mut evidence: Vec<CalloutEvidenceItem> = Vec::new();

    if finding.category == "Syntax" {
        for blk in sd.json_ld_blocks.iter().filter(|b| b.parse_error.is_some()).take(3) {
            evidence.push(ev(
                format!("Block #{}", blk.index + 1),
                format!("{} bytes raw JSON-LD", blk.raw_bytes),
            ));
            if let Some(err) = &blk.parse_error {
                evidence.push(ev("Parse error", err.clone()));
            }
        }
        if evidence.is_empty() && finding.code == "schema_invalid_context" {
            for blk in sd.json_ld_blocks.iter().take(2) {
                evidence.push(ev(
                    format!("Block #{}", blk.index + 1),
                    format!(
                        "@context: {}",
                        blk.context.as_deref().unwrap_or("(missing)")
                    ),
                ));
            }
        }
    } else if finding.category == "Parity" {
        if let Some(ty) = &finding.entity_type {
            evidence.push(ev("Entity", ty.clone()));
        }
        if let Some(chk) = find_mismatched_parity_check(finding, sd) {
            evidence.push(ev("Check", chk.label.clone()));
            evidence.push(ev("Schema value", chk.schema_value.clone()));
            evidence.push(ev("Visible HTML", chk.html_value.clone()));
        }
    } else {
        let matched_rr = finding
            .entity_type
            .as_deref()
            .and_then(|ty| {
                sd.rich_results
                    .iter()
                    .find(|r| {
                        r.schema_type == ty
                            && (!r.eligible
                                || !r.missing_required.is_empty()
                                || !r.missing_recommended.is_empty()
                                || !r.invalid_fields.is_empty())
                    })
                    .or_else(|| sd.rich_results.iter().find(|r| r.schema_type == ty))
            })
            .or_else(|| {
                if finding.category == "Rich Result" {
                    sd.rich_results.iter().find(|r| !r.eligible)
                } else {
                    None
                }
            });

        if let Some(rr) = matched_rr {
            evidence.push(ev("Entity", format!("{} ({})", rr.schema_type, rr.feature)));
            if !rr.missing_required.is_empty() {
                evidence.push(ev("Missing required", rr.missing_required.join(", ")));
            }
            if !rr.missing_recommended.is_empty() {
                evidence.push(ev("Missing recommended", rr.missing_recommended.join(", ")));
            }
            if !rr.invalid_fields.is_empty() {
                evidence.push(ev("Invalid fields", rr.invalid_fields.join(", ")));
            }
        } else if finding.category == "Social" {
            evidence.push(ev(
                "Card completeness",
                format!("{}%", sd.social.card_completeness_pct),
            ));
            if let Some(og_url) = &sd.social.og_url {
                evidence.push(ev("og:url", og_url.clone()));
            }
            if let Some(og_img) = &sd.social.og_image {
                evidence.push(ev("og:image", og_img.clone()));
            }
        } else if finding.category == "Discovery" {
            evidence.push(ev(
                "Hreflang links",
                format!("{} alternate link(s)", sd.discovery.hreflang_links.len()),
            ));
            evidence.push(ev(
                "x-default",
                if sd.discovery.has_x_default {
                    "Present"
                } else {
                    "Missing"
                },
            ));
        }
    }

    if evidence.is_empty() {
        if let Some(ty) = &finding.entity_type {
            evidence.push(ev("Entity", ty.clone()));
        }
        evidence.push(ev("Category", finding.category.clone()));
        evidence.push(ev("Detail", finding.message.clone()));
    }
    evidence.truncate(8);

    let fix_hint = if finding.remediation.trim().is_empty() {
        "Inspect this structured data finding in the Schema & Rich tab and align the markup with Schema.org requirements.".to_owned()
    } else {
        finding.remediation.clone()
    };

    PageCallout {
        tag: tag.to_owned(),
        message: headline,
        detail: finding.message.clone(),
        status,
        explanation: explanation.into(),
        fix_hint,
        evidence,
        action_label: Some("Inspect in Schema & Rich ->".into()),
        action: Some(CalloutAction::OpenSchema {
            entity_type: finding.entity_type.clone(),
            issues_only: true,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InlinkRef, PageIssue, PageRow};

    #[test]
    fn digest_highlights_boilerplate_inlinks_and_computes_clean_score() {
        let mut inlinks = Vec::new();
        for i in 0..40 {
            inlinks.push(InlinkRef {
                source_url: format!("https://example.test/p/{i}"),
                anchor_text: "Software".into(),
                in_boilerplate_landmark: i >= 2,
                status: Default::default(),
            });
        }
        let detail = PageInspectorData {
            run_id: 1,
            fetched_at_unix_ms: 1_765_000_000_000,
            row: PageRow {
                id: 10,
                url: "https://example.test/software".into(),
                final_url: "https://example.test/software".into(),
                status_code: 200,
                depth: 1,
                title: Some("Most popular self-hosted software".into()),
                h1: Some("Most popular self-hosted software".into()),
                word_count: 2069,
                internal_links_count: 102,
                external_links_count: 6,
                redirect_hops: 0,
                issues_count: 1,
                critical_count: 0,
                response_time_ms: 300,
                overlay: None,
            },
            content_type: Some("text/html".into()),
            meta_description: Some("Browse the most popular self-hosted software ranked by stars.".into()),
            canonical_url: Some("https://example.test/software".into()),
            robots_meta: None,
            heading_count: 59,
            images_count: 55,
            images_missing_alt: 7,
            json_ld_types: vec!["ItemList".into()],
            redirect_chain: Vec::new(),
            issues: vec![PageIssue {
                code: "images_missing_alt".into(),
                severity: IssueSeverity::Info,
                message: "7 image(s) missing alt text.".into(),
            }],
            outlinks: Vec::new(),
            outlink_statuses: Default::default(),
            inlinks,
            raw_html_sha256: Some("abc123".into()),
            has_raw_snapshot: true,
            overlay: None,
        };
        let mut site = SoundingReport::default();
        site.latency_histogram.p50_ms = 200;
        site.word_breakdown.median_words = 1200;

        let digest = PageDigest::compute(&detail, &[], &site, None);
        assert_eq!(digest.tone, VerdictTone::Healthy);
        assert!(digest.score >= 90);
        assert_eq!(digest.role_label, "D1 Navigation Hub");
        assert!(digest.callouts.iter().any(|c| c.tag == "LINKS" && c.message.contains("95% nav/chrome")));
        assert!(digest.callouts.iter().any(|c| c.tag == "SPEED"));
        assert_eq!(digest.checklist.len(), 7);
    }

    #[test]
    fn slow_unlinked_caution_page_orders_fail_first_and_never_says_healthy() {
        let detail = PageInspectorData {
            run_id: 1,
            fetched_at_unix_ms: 1_765_000_000_000,
            row: PageRow {
                id: 99,
                url: "https://example.test/software/rustfs".into(),
                final_url: "https://example.test/software/rustfs".into(),
                status_code: 200,
                depth: 0,
                title: Some("RustFS - Self-hosted software".into()),
                h1: Some("RustFS".into()),
                word_count: 2294,
                internal_links_count: 77,
                external_links_count: 13,
                redirect_hops: 0,
                issues_count: 1,
                critical_count: 0,
                response_time_ms: 1767,
                overlay: None,
            },
            content_type: Some("text/html".into()),
            meta_description: Some("Open-source distributed object storage system written in Rust.".into()),
            canonical_url: Some("https://example.test/software/rustfs".into()),
            robots_meta: None,
            heading_count: 31,
            images_count: 28,
            images_missing_alt: 10,
            json_ld_types: vec!["BreadcrumbList".into(), "SoftwareApplication".into()],
            redirect_chain: Vec::new(),
            issues: vec![PageIssue {
                code: "images_missing_alt".into(),
                severity: IssueSeverity::Info,
                message: "10 image(s) missing alt text.".into(),
            }],
            outlinks: Vec::new(),
            outlink_statuses: Default::default(),
            inlinks: vec![
                InlinkRef {
                    source_url: "https://example.test/software/rustfs".into(),
                    anchor_text: "RustFS".into(),
                    in_boilerplate_landmark: true,
                    status: Default::default(),
                },
                InlinkRef {
                    source_url: "https://example.test/software/seaweedfs".into(),
                    anchor_text: "Details".into(),
                    in_boilerplate_landmark: false,
                    status: Default::default(),
                },
            ],
            raw_html_sha256: Some("08f5e1fddf4c5af7".into()),
            has_raw_snapshot: true,
            overlay: None,
        };
        let hops = vec![PathHop {
            page_id: Some(99),
            url: "https://example.test/software/rustfs".into(),
            status_code: 200,
            depth: 0,
            anchor_text: "Orphan (discovered via sitemap)".into(),
        }];
        let mut site = SoundingReport::default();
        site.latency_histogram.p50_ms = 203;
        site.word_breakdown.median_words = 1238;

        let digest = PageDigest::compute(&detail, &hops, &site, None);
        assert_eq!(digest.tone, VerdictTone::Caution);
        assert!(!digest.executive_summary.to_ascii_lowercase().contains("healthy"));
        assert!(digest.executive_summary.contains("Needs attention"));
        // Highest urgency (Fail: SPEED 1767ms) must sort first
        assert_eq!(digest.callouts[0].tag, "SPEED");
        assert_eq!(digest.callouts[0].status, CheckStatus::Fail);
        // Orphan callout should not contradict 2 inlinks by claiming "Zero crawled internal inlinks"
        let orphan = digest.callouts.iter().find(|c| c.tag == "ORPHAN").expect("orphan callout");
        assert!(orphan.message.contains("Unreachable from homepage"));
        assert!(!orphan.detail.contains("Zero"));
        // Deduplicated: images_missing_alt must appear once (as MEDIA), not duplicated as NOTICE
        assert_eq!(digest.callouts.iter().filter(|c| c.tag == "MEDIA" || c.tag == "NOTICE").count(), 1);
    }

    #[test]
    fn compute_with_content_merges_structural_lints_adjusts_score_and_deduplicates() {
        let mut inlinks = Vec::new();
        for i in 0..30 {
            inlinks.push(InlinkRef {
                source_url: format!("https://example.test/p/{i}"),
                anchor_text: "Guide".into(),
                in_boilerplate_landmark: i >= 2,
                status: Default::default(),
            });
        }
        let detail = PageInspectorData {
            run_id: 1,
            fetched_at_unix_ms: 1_765_000_000_000,
            row: PageRow {
                id: 42,
                url: "https://example.test/guides/trail".into(),
                final_url: "https://example.test/guides/trail".into(),
                status_code: 200,
                depth: 1,
                title: Some("Trail Running Guide for Wet Terrain".into()),
                h1: Some("Trail Running Guide".into()),
                word_count: 1400,
                internal_links_count: 12,
                external_links_count: 2,
                redirect_hops: 0,
                issues_count: 1,
                critical_count: 0,
                response_time_ms: 160,
                overlay: None,
            },
            content_type: Some("text/html".into()),
            meta_description: Some("Detailed wet trail running guide with outsole comparisons.".into()),
            canonical_url: Some("https://example.test/guides/trail".into()),
            robots_meta: None,
            heading_count: 8,
            images_count: 4,
            images_missing_alt: 1,
            json_ld_types: vec!["Article".into()],
            redirect_chain: Vec::new(),
            issues: vec![PageIssue {
                code: "images_missing_alt".into(),
                severity: IssueSeverity::Info,
                message: "1 image(s) missing alt text.".into(),
            }],
            outlinks: Vec::new(),
            outlink_statuses: Default::default(),
            inlinks,
            raw_html_sha256: Some("abc".into()),
            has_raw_snapshot: true,
            overlay: None,
        };
        let mut site = SoundingReport::default();
        site.latency_histogram.p50_ms = 180;
        site.word_breakdown.median_words = 1000;

        let base = PageDigest::compute(&detail, &[], &site, None);
        assert_eq!(base.tone, VerdictTone::Healthy);
        assert_eq!(base.score, 97);

        let content = ContentAnalysis {
            url: detail.row.url.clone(),
            has_source_html: true,
            lints: vec![
                ContentLint {
                    code: "multiple_h1".into(),
                    severity: ContentLintSeverity::Critical,
                    section_order: Some(2),
                    headline: "Multiple H1 headings found (2)".into(),
                    detail: "Keep a single primary H1 inside <main>.".into(),
                },
                ContentLint {
                    code: "boilerplate_bloat".into(),
                    severity: ContentLintSeverity::Warning,
                    section_order: None,
                    headline: "High boilerplate chrome ratio".into(),
                    detail: "Only 38% of words sit inside editorial copy.".into(),
                },
                ContentLint {
                    code: "wall_of_text".into(),
                    severity: ContentLintSeverity::Warning,
                    section_order: Some(3),
                    headline: "Dense wall of text in Outsole Specs".into(),
                    detail: "420 words without subheadings or lists.".into(),
                },
                ContentLint {
                    code: "skipped_heading_level".into(),
                    severity: ContentLintSeverity::Warning,
                    section_order: Some(4),
                    headline: "Heading jumps from H2 to H4".into(),
                    detail: "Use H3 under H2 for clean outline nesting.".into(),
                },
                ContentLint {
                    code: "images_missing_alt".into(),
                    severity: ContentLintSeverity::Warning,
                    section_order: Some(1),
                    headline: "Images missing alt text".into(),
                    detail: "Duplicate of page-level alt check.".into(),
                },
                ContentLint {
                    code: "link_starved_section".into(),
                    severity: ContentLintSeverity::Info,
                    section_order: Some(3),
                    headline: "Link-starved section".into(),
                    detail: "Should skip because LINKS tag is already surfaced.".into(),
                },
            ],
            ..ContentAnalysis::default()
        };

        let enriched = PageDigest::compute_with_content(&detail, &[], &site, None, Some(&content));
        // 4 penalized fault codes capped at -12: 97 - 12 = 85 (< 88 -> Caution)
        assert_eq!(enriched.score, 85);
        assert_eq!(enriched.tone, VerdictTone::Caution);
        assert!(enriched.callouts.len() <= 6);
        // Critical multiple_h1 -> Fail sorts first with OUTLINE tag
        assert_eq!(enriched.callouts[0].tag, "OUTLINE");
        assert_eq!(enriched.callouts[0].status, CheckStatus::Fail);
        assert!(enriched.callouts.iter().any(|c| c.tag == "BLOAT"));
        assert!(enriched.callouts.iter().any(|c| c.tag == "WALL"));
        // MEDIA and LINKS must not be duplicated
        assert_eq!(enriched.callouts.iter().filter(|c| c.tag == "MEDIA").count(), 1);
        assert_eq!(enriched.callouts.iter().filter(|c| c.tag == "LINKS").count(), 1);
    }

    #[test]
    fn compute_with_content_ignores_missing_html_and_surfaces_link_starved_when_space_allows() {
        let detail = PageInspectorData {
            run_id: 1,
            fetched_at_unix_ms: 1_765_000_000_000,
            row: PageRow {
                id: 7,
                url: "https://example.test/guides/clean".into(),
                final_url: "https://example.test/guides/clean".into(),
                status_code: 200,
                depth: 1,
                title: Some("Clean Running Guide for Marathoners".into()),
                h1: Some("Clean Running Guide".into()),
                word_count: 950,
                internal_links_count: 4,
                external_links_count: 1,
                redirect_hops: 0,
                issues_count: 0,
                critical_count: 0,
                response_time_ms: 140,
                overlay: None,
            },
            content_type: Some("text/html".into()),
            meta_description: Some("Clean guide with healthy metadata.".into()),
            canonical_url: Some("https://example.test/guides/clean".into()),
            robots_meta: None,
            heading_count: 4,
            images_count: 2,
            images_missing_alt: 0,
            json_ld_types: vec!["Article".into()],
            redirect_chain: Vec::new(),
            issues: Vec::new(),
            outlinks: Vec::new(),
            outlink_statuses: Default::default(),
            inlinks: Vec::new(),
            raw_html_sha256: Some("def".into()),
            has_raw_snapshot: true,
            overlay: None,
        };
        let mut site = SoundingReport::default();
        site.latency_histogram.p50_ms = 180;
        site.word_breakdown.median_words = 800;

        let base = PageDigest::compute(&detail, &[], &site, None);

        let no_html = ContentAnalysis {
            url: detail.row.url.clone(),
            has_source_html: false,
            lints: vec![ContentLint {
                code: "multiple_h1".into(),
                severity: ContentLintSeverity::Critical,
                section_order: Some(1),
                headline: "Should be ignored".into(),
                detail: "No source HTML".into(),
            }],
            ..ContentAnalysis::default()
        };
        assert_eq!(
            PageDigest::compute_with_content(&detail, &[], &site, None, Some(&no_html)),
            base
        );

        let with_link_lint = ContentAnalysis {
            url: detail.row.url.clone(),
            has_source_html: true,
            lints: vec![ContentLint {
                code: "link_starved_section".into(),
                severity: ContentLintSeverity::Info,
                section_order: Some(2),
                headline: "Link-starved section: Training Plan".into(),
                detail: "340 words with 0 internal links.".into(),
            }],
            ..ContentAnalysis::default()
        };
        let enriched =
            PageDigest::compute_with_content(&detail, &[], &site, None, Some(&with_link_lint));
        assert_eq!(enriched.score, base.score);
        assert_eq!(enriched.tone, VerdictTone::Healthy);
        let links_callout = enriched
            .callouts
            .iter()
            .find(|c| c.tag == "LINKS")
            .expect("link_starved_section surfaced");
        assert_eq!(links_callout.status, CheckStatus::Warn);
        assert!(links_callout.message.contains("Training Plan"));
    }

    #[test]
    fn compute_with_content_and_schema_handles_syntax_errors_valid_rich_results_and_none() {
        let detail = PageInspectorData {
            run_id: 1,
            fetched_at_unix_ms: 1_765_000_000_000,
            row: PageRow {
                id: 55,
                url: "https://example.test/tools/crawl".into(),
                final_url: "https://example.test/tools/crawl".into(),
                status_code: 200,
                depth: 1,
                title: Some("AnchorGenius Crawl Engine".into()),
                h1: Some("AnchorGenius Crawl Engine".into()),
                word_count: 920,
                internal_links_count: 8,
                external_links_count: 1,
                redirect_hops: 0,
                issues_count: 0,
                critical_count: 0,
                response_time_ms: 120,
                overlay: None,
            },
            content_type: Some("text/html".into()),
            meta_description: Some("Deterministic SEO crawler with structured data checks.".into()),
            canonical_url: Some("https://example.test/tools/crawl".into()),
            robots_meta: None,
            heading_count: 4,
            images_count: 2,
            images_missing_alt: 0,
            json_ld_types: vec!["SoftwareApplication".into()],
            redirect_chain: Vec::new(),
            issues: Vec::new(),
            outlinks: Vec::new(),
            outlink_statuses: Default::default(),
            inlinks: Vec::new(),
            raw_html_sha256: Some("abc".into()),
            has_raw_snapshot: true,
            overlay: None,
        };
        let mut site = SoundingReport::default();
        site.latency_histogram.p50_ms = 160;
        site.word_breakdown.median_words = 800;

        // 1. None structured data matches compute_with_content exactly.
        let base = PageDigest::compute_with_content(&detail, &[], &site, None, None);
        let with_none =
            PageDigest::compute_with_content_and_schema(&detail, &[], &site, None, None, None);
        assert_eq!(with_none, base);

        // 2. Valid rich results upgrade Schema check to Pass with eligible count.
        let valid_sd = StructuredDataAnalysis::demo_sample(&detail.row.url);
        let valid_digest = PageDigest::compute_with_content_and_schema(
            &detail,
            &[],
            &site,
            None,
            None,
            Some(&valid_sd),
        );
        let schema_ok = valid_digest
            .checklist
            .iter()
            .find(|c| c.label == "Schema")
            .expect("Schema check");
        assert_eq!(schema_ok.status, CheckStatus::Pass);
        assert_eq!(schema_ok.value, "2 eligible");
        assert_eq!(valid_digest.tone, VerdictTone::Healthy);
        assert_eq!(valid_digest.score, base.score);

        // 3. Broken JSON-LD syntax upgrades Schema check to Fail, adds SCHEMA callout, and drops tone.
        let broken_sd = StructuredDataAnalysis {
            url: detail.row.url.clone(),
            has_source_html: true,
            health_score: 15,
            syntax_error_count: 1,
            findings: vec![SchemaFinding {
                code: "schema_json_ld_syntax_error".into(),
                severity: SchemaSeverity::Error,
                category: "Syntax".into(),
                entity_type: None,
                message: "JSON-LD block #1 failed to parse: Line 4, col 2: trailing comma".into(),
                remediation: "Fix JSON syntax.".into(),
            }],
            ..StructuredDataAnalysis::default()
        };
        let broken_digest = PageDigest::compute_with_content_and_schema(
            &detail,
            &[],
            &site,
            None,
            None,
            Some(&broken_sd),
        );
        let schema_fail = broken_digest
            .checklist
            .iter()
            .find(|c| c.label == "Schema")
            .expect("Schema check");
        assert_eq!(schema_fail.status, CheckStatus::Fail);
        assert_eq!(schema_fail.value, "1 syntax err");
        assert_eq!(broken_digest.tone, VerdictTone::Caution);
        assert!(!broken_digest.executive_summary.starts_with("Healthy"));
        assert_eq!(broken_digest.callouts[0].tag, "SCHEMA");
        assert_eq!(broken_digest.callouts[0].status, CheckStatus::Fail);
        assert_eq!(broken_digest.callouts[0].message, "Broken JSON-LD syntax");

        // 4. Ineligible rich result + parity mismatch surface both SCHEMA (Fail) and PARITY (Warn).
        let mut mismatch_sd = StructuredDataAnalysis::demo_sample(&detail.row.url);
        mismatch_sd.rich_results[0].eligible = false;
        mismatch_sd.findings = vec![
            SchemaFinding {
                code: "schema_rich_result_invalid".into(),
                severity: SchemaSeverity::Error,
                category: "Rich Result".into(),
                entity_type: Some("SoftwareApplication".into()),
                message: "SoftwareApplication is missing offers or aggregateRating.".into(),
                remediation: "Add offers.".into(),
            },
            SchemaFinding {
                code: "schema_parity_headline_mismatch".into(),
                severity: SchemaSeverity::Warning,
                category: "Parity".into(),
                entity_type: Some("SoftwareApplication".into()),
                message: "SoftwareApplication name disagrees with page H1.".into(),
                remediation: "Align name with H1.".into(),
            },
        ];
        let mismatch_digest = PageDigest::compute_with_content_and_schema(
            &detail,
            &[],
            &site,
            None,
            None,
            Some(&mismatch_sd),
        );
        let schema_warn = mismatch_digest
            .checklist
            .iter()
            .find(|c| c.label == "Schema")
            .expect("Schema check");
        assert_eq!(schema_warn.status, CheckStatus::Warn);
        assert_eq!(schema_warn.value, "1 err · 3 types");
        assert!(
            mismatch_digest
                .callouts
                .iter()
                .any(|c| c.tag == "SCHEMA" && c.status == CheckStatus::Fail)
        );
        assert!(
            mismatch_digest
                .callouts
                .iter()
                .any(|c| c.tag == "PARITY" && c.status == CheckStatus::Warn)
        );
    }

    #[test]
    fn callouts_include_explanations_concrete_evidence_and_typed_actions() {
        use crate::{JsonLdBlock, MissingAltImage, PageRunDelta, SectionElements};

        let detail = PageInspectorData {
            run_id: 4,
            fetched_at_unix_ms: 1_765_000_000_000,
            row: PageRow {
                id: 77,
                url: "https://example.test/products/trail-v4".into(),
                final_url: "https://example.test/products/trail-v4".into(),
                status_code: 200,
                depth: 0,
                title: Some("Trail Runner v4 Waterproof Shoe".into()),
                h1: Some("Trail Runner v4".into()),
                word_count: 1450,
                internal_links_count: 12,
                external_links_count: 2,
                redirect_hops: 0,
                issues_count: 2,
                critical_count: 0,
                response_time_ms: 1120,
                overlay: None,
            },
            content_type: Some("text/html".into()),
            meta_description: Some("Detailed specs and wet-weather test results for Trail Runner v4.".into()),
            canonical_url: Some("https://example.test/products/trail-v4".into()),
            robots_meta: None,
            heading_count: 6,
            images_count: 14,
            images_missing_alt: 10,
            json_ld_types: vec!["Product".into()],
            redirect_chain: Vec::new(),
            issues: vec![PageIssue {
                code: "images_missing_alt".into(),
                severity: IssueSeverity::Info,
                message: "10 image(s) missing alt text.".into(),
            }],
            outlinks: Vec::new(),
            outlink_statuses: Default::default(),
            inlinks: vec![
                InlinkRef {
                    source_url: "https://example.test/products/trail-v4/".into(),
                    anchor_text: "Trail Runner v4".into(),
                    in_boilerplate_landmark: true,
                    status: Default::default(),
                },
                InlinkRef {
                    source_url: "https://example.test/guides/gear".into(),
                    anchor_text: "see specs".into(),
                    in_boilerplate_landmark: false,
                    status: Default::default(),
                },
            ],
            raw_html_sha256: Some("cafebabe".into()),
            has_raw_snapshot: true,
            overlay: None,
        };
        let hops = vec![PathHop {
            page_id: Some(77),
            url: detail.row.url.clone(),
            status_code: 200,
            depth: 0,
            anchor_text: "Orphan (discovered via sitemap)".into(),
        }];
        let mut site = SoundingReport::default();
        site.latency_histogram.p50_ms = 220;
        site.word_breakdown.median_words = 1100;

        let history = PageHistoryReport {
            url: detail.row.url.clone(),
            active_run_id: 4,
            snapshots: Vec::new(),
            transitions: Vec::new(),
            active_vs_previous: Some(PageRunDelta {
                previous_run_id: 3,
                status_changed: None,
                ttfb_diff_ms: 260,
                word_diff: 40,
                depth_diff: 0,
                inlinks_diff: 0,
                issues_diff: 0,
                html_changed: true,
            }),
            stability_label: "Slower in Run #4".into(),
        };

        // 10 missing-alt images -> MEDIA should show 8 concrete rows + "+2 additional" summary.
        let mut missing_imgs = vec![
            MissingAltImage {
                src: "/images/outsole.webp".into(),
                section_heading: Some("Features".into()),
                in_chrome: false,
                width: Some(800),
                height: Some(500),
            },
            MissingAltImage {
                src: "/assets/sidebar-ad.png".into(),
                section_heading: Some("<aside>".into()),
                in_chrome: true,
                width: Some(300),
                height: Some(250),
            },
        ];
        for idx in 2..10 {
            missing_imgs.push(MissingAltImage {
                src: format!("/images/gallery-{idx}.jpg"),
                section_heading: Some("Gallery".into()),
                in_chrome: false,
                width: None,
                height: None,
            });
        }

        let content_media = ContentAnalysis {
            url: detail.row.url.clone(),
            has_source_html: true,
            missing_alt_images: missing_imgs,
            ..ContentAnalysis::default()
        };

        let content_link_starved = ContentAnalysis {
            url: detail.row.url.clone(),
            has_source_html: true,
            sections: vec![ContentSection {
                order: 3,
                level: 2,
                heading_text: "Sizing, Drop & Outsole Specs".into(),
                word_count: 370,
                elements: SectionElements {
                    paragraphs: 4,
                    ..SectionElements::default()
                },
                internal_link_count: 0,
                external_link_count: 1,
                ..ContentSection::default()
            }],
            lints: vec![ContentLint {
                code: "link_starved_section".into(),
                severity: ContentLintSeverity::Warning,
                section_order: Some(3),
                headline: "Link-starved section: Sizing, Drop & Outsole Specs".into(),
                detail: "370 words with 0 internal links.".into(),
            }],
            ..ContentAnalysis::default()
        };

        let mut sd = StructuredDataAnalysis::demo_sample(&detail.row.url);
        sd.rich_results[0].eligible = false;
        sd.rich_results[0].missing_required = vec!["offers".into()];
        sd.rich_results[0].missing_recommended = vec!["aggregateRating".into()];
        sd.parity_checks[0].matched = false;
        sd.parity_checks[0].schema_value = "Old Shoe Title".into();
        sd.parity_checks[0].html_value = "Trail Runner v4".into();
        sd.findings = vec![
            SchemaFinding {
                code: "schema_rich_result_invalid".into(),
                severity: SchemaSeverity::Error,
                category: "Rich Result".into(),
                entity_type: Some("SoftwareApplication".into()),
                message: "SoftwareApplication is missing required offers property.".into(),
                remediation: "Add an Offer block with price and priceCurrency.".into(),
            },
            SchemaFinding {
                code: "schema_parity_headline_mismatch".into(),
                severity: SchemaSeverity::Warning,
                category: "Parity".into(),
                entity_type: Some("SoftwareApplication".into()),
                message: "Schema name disagrees with visible H1.".into(),
                remediation: "Match schema name to visible H1.".into(),
            },
        ];

        let digest = PageDigest::compute_with_content_and_schema(
            &detail,
            &hops,
            &site,
            Some(&history),
            Some(&content_media),
            Some(&sd),
        );

        // Every callout must have non-empty explanation, fix_hint, evidence, action, and zero em dashes.
        for c in &digest.callouts {
            assert!(!c.explanation.is_empty(), "missing explanation on {}", c.tag);
            assert!(!c.fix_hint.is_empty(), "missing fix_hint on {}", c.tag);
            assert!(!c.evidence.is_empty(), "missing evidence on {}", c.tag);
            assert!(c.action.is_some(), "missing action on {}", c.tag);
            assert!(c.action_label.is_some(), "missing action_label on {}", c.tag);
            assert!(!c.explanation.contains('\u{2014}'));
            assert!(!c.fix_hint.contains('\u{2014}'));
            for item in &c.evidence {
                assert!(!item.label.contains('\u{2014}'));
                assert!(!item.value.contains('\u{2014}'));
            }
        }

        // SPEED callout: ReverifyLive action + previous crawl delta evidence.
        let speed = digest.callouts.iter().find(|c| c.tag == "SPEED").expect("SPEED");
        assert_eq!(speed.action, Some(CalloutAction::ReverifyLive));
        assert!(speed.evidence.iter().any(|e| e.label == "This page" && e.value == "1120ms"));
        assert!(speed.evidence.iter().any(|e| e.label == "Previous crawl" && e.value.contains("+260ms")));

        // ORPHAN callout: self-link marker + OpenInlinks action.
        let orphan = digest.callouts.iter().find(|c| c.tag == "ORPHAN").expect("ORPHAN");
        assert_eq!(orphan.action, Some(CalloutAction::OpenInlinks));
        assert!(
            orphan
                .evidence
                .iter()
                .any(|e| e.value.contains("(self-link)")),
            "expected self-link marker in {:?}",
            orphan.evidence
        );

        // MEDIA callout: enriched with 8 concrete missing-alt images + More images row.
        let media = digest.callouts.iter().find(|c| c.tag == "MEDIA").expect("MEDIA");
        assert_eq!(
            media.action,
            Some(CalloutAction::OpenContent { section_index: None })
        );
        assert_eq!(media.evidence.len(), 9);
        assert_eq!(media.evidence[0].label, "Body · Features");
        assert_eq!(media.evidence[0].value, "/images/outsole.webp (800x500)");
        assert_eq!(media.evidence[1].label, "Chrome · <aside>");
        assert_eq!(media.evidence[1].value, "/assets/sidebar-ad.png (300x250)");
        assert_eq!(media.evidence[8].label, "More images");
        assert_eq!(
            media.evidence[8].value,
            "+2 additional image(s) missing alt text"
        );

        // SCHEMA callout: OpenSchema action, rich result missing_required evidence, verbatim remediation.
        let schema = digest.callouts.iter().find(|c| c.tag == "SCHEMA").expect("SCHEMA");
        assert_eq!(
            schema.action,
            Some(CalloutAction::OpenSchema {
                entity_type: Some("SoftwareApplication".into()),
                issues_only: true,
            })
        );
        assert_eq!(
            schema.fix_hint,
            "Add an Offer block with price and priceCurrency."
        );
        assert!(
            schema
                .evidence
                .iter()
                .any(|e| e.label == "Missing required" && e.value == "offers"),
            "schema evidence={:?}",
            schema.evidence
        );

        // PARITY callout: Schema value vs Visible HTML evidence.
        let parity = digest.callouts.iter().find(|c| c.tag == "PARITY").expect("PARITY");
        assert_eq!(
            parity.action,
            Some(CalloutAction::OpenSchema {
                entity_type: Some("SoftwareApplication".into()),
                issues_only: true,
            })
        );
        assert!(
            parity
                .evidence
                .iter()
                .any(|e| e.label == "Schema value" && e.value == "Old Shoe Title")
        );
        assert!(
            parity
                .evidence
                .iter()
                .any(|e| e.label == "Visible HTML" && e.value == "Trail Runner v4")
        );

        // EVOLUTION callout: OpenHistory action.
        let evo = digest
            .callouts
            .iter()
            .find(|c| c.tag == "EVOLUTION")
            .expect("EVOLUTION");
        assert_eq!(evo.action, Some(CalloutAction::OpenHistory));

        // Test link_starved_section + JSON-LD syntax error on a clean page.
        let mut clean_detail = detail.clone();
        clean_detail.row.response_time_ms = 140;
        clean_detail.images_missing_alt = 0;
        clean_detail.issues.clear();
        let syntax_sd = StructuredDataAnalysis {
            url: clean_detail.row.url.clone(),
            has_source_html: true,
            syntax_error_count: 1,
            json_ld_blocks: vec![JsonLdBlock {
                index: 0,
                raw_bytes: 188,
                raw_preview: "{broken".into(),
                parse_error: Some("Line 2, col 4: trailing comma".into()),
                context: None,
                entity_count: 0,
                root_types: Vec::new(),
            }],
            findings: vec![SchemaFinding {
                code: "schema_json_ld_syntax_error".into(),
                severity: SchemaSeverity::Error,
                category: "Syntax".into(),
                entity_type: None,
                message: "JSON-LD block #1 failed to parse.".into(),
                remediation: "Remove the trailing comma in JSON-LD block #1.".into(),
            }],
            ..StructuredDataAnalysis::default()
        };
        let clean_digest = PageDigest::compute_with_content_and_schema(
            &clean_detail,
            &[],
            &site,
            None,
            Some(&content_link_starved),
            Some(&syntax_sd),
        );
        let syntax_callout = clean_digest
            .callouts
            .iter()
            .find(|c| c.tag == "SCHEMA")
            .expect("syntax SCHEMA callout");
        assert!(
            syntax_callout
                .evidence
                .iter()
                .any(|e| e.label == "Block #1" && e.value.contains("188 bytes"))
        );
        assert!(
            syntax_callout
                .evidence
                .iter()
                .any(|e| e.label == "Parse error" && e.value.contains("trailing comma"))
        );
        assert_eq!(
            syntax_callout.fix_hint,
            "Remove the trailing comma in JSON-LD block #1."
        );
        let links = clean_digest
            .callouts
            .iter()
            .find(|c| c.tag == "LINKS")
            .expect("link_starved_section callout");
        assert_eq!(
            links.action,
            Some(CalloutAction::OpenContent {
                section_index: Some(3),
            })
        );
        assert!(
            links
                .evidence
                .iter()
                .any(|e| e.label == "Section" && e.value.contains("Sizing, Drop & Outsole Specs"))
        );
        assert!(
            links
                .evidence
                .iter()
                .any(|e| e.label == "Length" && e.value == "370 words · 4 paragraph(s)")
        );
        assert!(
            links
                .evidence
                .iter()
                .any(|e| e.label == "Links in section" && e.value == "0 internal · 1 external")
        );

        // Verify HTTP 404, canonical_mismatch, redirect_chain, and 0-inlink orphan actions & evidence.
        use crate::RedirectHop;
        let mut tech_detail = detail.clone();
        tech_detail.row.status_code = 404;
        tech_detail.row.response_time_ms = 120;
        tech_detail.row.redirect_hops = 2;
        tech_detail.canonical_url = Some("https://example.test/products/trail-v3".into());
        tech_detail.images_missing_alt = 0;
        tech_detail.redirect_chain = vec![
            RedirectHop {
                url: "https://example.test/old-shoe".into(),
                status_code: 301,
            },
            RedirectHop {
                url: "https://example.test/mid-shoe".into(),
                status_code: 301,
            },
        ];
        tech_detail.issues = vec![
            PageIssue {
                code: "http_4xx".into(),
                severity: IssueSeverity::Critical,
                message: "Broken URL returned HTTP 404.".into(),
            },
            PageIssue {
                code: "canonical_mismatch".into(),
                severity: IssueSeverity::Warning,
                message: "Canonical points to https://example.test/products/trail-v3.".into(),
            },
            PageIssue {
                code: "redirect_chain".into(),
                severity: IssueSeverity::Warning,
                message: "Redirect chain has 2 hops before final URL.".into(),
            },
        ];
        let tech_digest = PageDigest::compute(&tech_detail, &[], &site, None);
        let http_callout = tech_digest
            .callouts
            .iter()
            .find(|c| c.tag == "HTTP")
            .expect("HTTP callout");
        assert_eq!(http_callout.action, Some(CalloutAction::OpenInlinks));
        assert!(
            http_callout
                .evidence
                .iter()
                .any(|e| e.label == "Status" && e.value == "HTTP 404")
        );
        let canon_callout = tech_digest
            .callouts
            .iter()
            .find(|c| c.message.to_ascii_lowercase().contains("canonical"))
            .expect("canonical_mismatch callout");
        assert_eq!(canon_callout.action, Some(CalloutAction::ExpandTechnicalMeta));
        assert!(
            canon_callout
                .evidence
                .iter()
                .any(|e| e.label == "Canonical" && e.value.ends_with("/products/trail-v3"))
        );
        let redir_callout = tech_digest
            .callouts
            .iter()
            .find(|c| c.message.to_ascii_lowercase().contains("redirect"))
            .expect("redirect_chain callout");
        assert!(
            redir_callout
                .evidence
                .iter()
                .any(|e| e.label == "Redirect chain" && e.value.contains("301 /old-shoe -> 301 /mid-shoe"))
        );

        // 0-inlink orphan routes to OpenTemplate.
        let mut zero_inlink_orphan = clean_detail;
        zero_inlink_orphan.inlinks.clear();
        let zero_orphan_digest = PageDigest::compute(&zero_inlink_orphan, &hops, &site, None);
        let zero_orphan = zero_orphan_digest
            .callouts
            .iter()
            .find(|c| c.tag == "ORPHAN")
            .expect("0-inlink orphan");
        assert_eq!(zero_orphan.action, Some(CalloutAction::OpenTemplate));
    }
}
