use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{
    ContentAnalysis, ContentLint, ContentLintSeverity, IssueSeverity, PageHistoryReport,
    PageInspectorData, PathHop, SchemaFinding, SchemaSeverity, SoundingReport,
    StructuredDataAnalysis, VerdictTone, human_issue_label,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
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
            callouts.push(PageCallout {
                tag: "HTTP".into(),
                message: format!("Returns HTTP {}", row.status_code),
                detail: format!(
                    "{} internal page(s) still link here. Fix or redirect incoming links.",
                    detail.inlinks.len()
                ),
                status: CheckStatus::Fail,
            });
        }

        for iss in detail
            .issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Critical)
        {
            if covered_codes.insert(iss.code.as_str()) {
                callouts.push(PageCallout {
                    tag: "CRITICAL".into(),
                    message: human_issue_label(&iss.code),
                    detail: iss.message.clone(),
                    status: CheckStatus::Fail,
                });
            }
        }

        if let Some(ov) = &detail.overlay
            && let Some(comp) = &ov.cannibalizing_with
        {
            callouts.push(PageCallout {
                tag: "COMPETING".into(),
                message: "Search intent cannibalization".into(),
                detail: format!("Competing directly with {comp}."),
                status: CheckStatus::Fail,
            });
        }

        if row.response_time_ms >= 800 || slow_ratio >= 1.45 {
            covered_codes.insert("slow_ttfb");
            covered_codes.insert("slow_response");
            callouts.push(PageCallout {
                tag: "SPEED".into(),
                message: format!("{}ms TTFB", row.response_time_ms),
                detail: format!("{slow_ratio:.1}x slower than site median ({p50}ms)."),
                status: if row.response_time_ms >= 800 {
                    CheckStatus::Fail
                } else {
                    CheckStatus::Warn
                },
            });
        }

        if is_orphan {
            covered_codes.insert("orphan_page");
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
            });
        } else if detail.inlinks.len() >= 20 {
            let editorial_in = detail
                .inlinks
                .iter()
                .filter(|l| !l.in_boilerplate_landmark)
                .count();
            let boiler_pct = ((detail.inlinks.len().saturating_sub(editorial_in)) as f32
                / detail.inlinks.len() as f32)
                * 100.0;
            if boiler_pct >= 85.0 {
                callouts.push(PageCallout {
                    tag: "LINKS".into(),
                    message: format!("{boiler_pct:.0}% nav/chrome inlinks"),
                    detail: format!(
                        "Only {editorial_in} of {} inlinks sit inside editorial body copy.",
                        detail.inlinks.len()
                    ),
                    status: CheckStatus::Warn,
                });
            }
        }

        if row.word_count < 300 && row.status_code < 400 {
            covered_codes.insert("thin_content");
            callouts.push(PageCallout {
                tag: "THIN".into(),
                message: format!("Thin content ({} words)", row.word_count),
                detail: format!("Below 300w threshold (site median {med_words}w)."),
                status: CheckStatus::Warn,
            });
        }

        if detail.images_missing_alt > 0 {
            covered_codes.insert("images_missing_alt");
            let alt_pct = if detail.images_count == 0 {
                100.0
            } else {
                ((detail.images_count.saturating_sub(detail.images_missing_alt)) as f32
                    / detail.images_count as f32)
                    * 100.0
            };
            callouts.push(PageCallout {
                tag: "MEDIA".into(),
                message: format!(
                    "{} of {} images missing alt text",
                    detail.images_missing_alt, detail.images_count
                ),
                detail: format!("{alt_pct:.0}% alt text coverage across page images."),
                status: CheckStatus::Warn,
            });
        }

        for iss in detail
            .issues
            .iter()
            .filter(|i| i.severity != IssueSeverity::Critical)
        {
            if covered_codes.insert(iss.code.as_str()) && callouts.len() < 5 {
                callouts.push(PageCallout {
                    tag: match iss.severity {
                        IssueSeverity::Warning => "WARN",
                        _ => "NOTICE",
                    }
                    .into(),
                    message: human_issue_label(&iss.code),
                    detail: iss.message.clone(),
                    status: CheckStatus::Warn,
                });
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
                callouts.push(PageCallout {
                    tag: "EVOLUTION".into(),
                    message: format!("Changed vs Run #{}", delta.previous_run_id),
                    detail: parts.join(" · "),
                    status: st,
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
        callouts.push(PageCallout {
            tag: tag.to_owned(),
            message: lint.headline.clone(),
            detail: lint.detail.clone(),
            status,
        });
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
        callouts.push(PageCallout {
            tag: tag.to_owned(),
            message: headline,
            detail: finding.message.clone(),
            status,
        });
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
}
