use serde::{Deserialize, Serialize};

use crate::{
    IssueSeverity, PageHistoryReport, PageInspectorData, PathHop, SoundingReport, VerdictTone,
    human_issue_label,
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

        // Synthesized high-signal Operator Callouts (capped at 4 highest-value items)
        let mut callouts = Vec::new();

        if row.status_code >= 400 {
            callouts.push(PageCallout {
                tag: "HTTP".into(),
                message: format!(
                    "Returns HTTP {} ({} internal pages still link here).",
                    row.status_code,
                    detail.inlinks.len()
                ),
                status: CheckStatus::Fail,
            });
        }

        if let Some(first_crit) = detail
            .issues
            .iter()
            .find(|i| i.severity == IssueSeverity::Critical)
        {
            callouts.push(PageCallout {
                tag: "CRITICAL".into(),
                message: format!("{}: {}", human_issue_label(&first_crit.code), first_crit.message),
                status: CheckStatus::Fail,
            });
        }

        if let Some(ov) = &detail.overlay
            && let Some(comp) = &ov.cannibalizing_with
        {
            callouts.push(PageCallout {
                tag: "COMPETING".into(),
                message: format!("Cannibalizing search intent with {comp}."),
                status: CheckStatus::Fail,
            });
        }

        if is_orphan {
            callouts.push(PageCallout {
                tag: "ORPHAN".into(),
                message: "Zero crawled internal inlinks (discovered via XML sitemap only).".into(),
                status: CheckStatus::Warn,
            });
        } else if detail.inlinks.len() >= 20 {
            let editorial_in = detail
                .inlinks
                .iter()
                .filter(|l| !l.in_boilerplate_landmark)
                .count();
            let boiler_pct =
                ((detail.inlinks.len().saturating_sub(editorial_in)) as f32 / detail.inlinks.len() as f32) * 100.0;
            if boiler_pct >= 85.0 {
                callouts.push(PageCallout {
                    tag: "LINKS".into(),
                    message: format!(
                        "{boiler_pct:.0}% nav/chrome inlinks ({editorial_in} of {} editorial).",
                        detail.inlinks.len()
                    ),
                    status: CheckStatus::Warn,
                });
            }
        }

        if row.response_time_ms >= 800 || slow_ratio >= 1.45 {
            callouts.push(PageCallout {
                tag: "SPEED".into(),
                message: format!(
                    "{}ms TTFB ({slow_ratio:.1}x slower than site p50 {p50}ms).",
                    row.response_time_ms
                ),
                status: if row.response_time_ms >= 800 {
                    CheckStatus::Fail
                } else {
                    CheckStatus::Warn
                },
            });
        }

        if row.word_count < 300 && row.status_code < 400 {
            callouts.push(PageCallout {
                tag: "THIN".into(),
                message: format!(
                    "Only {} words vs site median {}w.",
                    row.word_count, med_words
                ),
                status: CheckStatus::Warn,
            });
        } else if detail.images_missing_alt > 0 && callouts.len() < 4 {
            callouts.push(PageCallout {
                tag: "MEDIA".into(),
                message: format!(
                    "{} of {} images lack alt text.",
                    detail.images_missing_alt, detail.images_count
                ),
                status: CheckStatus::Warn,
            });
        }

        if let Some(hist) = history
            && let Some(delta) = &hist.active_vs_previous
            && callouts.len() < 4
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
                    message: format!("vs Run #{}: {}", delta.previous_run_id, parts.join(" · ")),
                    status: st,
                });
            }
        }

        if callouts.is_empty() {
            callouts.push(PageCallout {
                tag: "CLEAN".into(),
                message: format!(
                    "All technical checks passed ({}ms TTFB, {}w, {} inlinks).",
                    row.response_time_ms,
                    row.word_count,
                    detail.inlinks.len()
                ),
                status: CheckStatus::Pass,
            });
        }
        callouts.truncate(4);

        // 1-sentence executive takeaway
        let role_prose = if is_orphan {
            "unlinked orphan page".to_owned()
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
        } else if warn_n > 0 {
            let names: Vec<String> = detail
                .issues
                .iter()
                .filter(|i| i.severity == IssueSeverity::Warning)
                .take(2)
                .map(|i| human_issue_label(&i.code))
                .collect();
            format!(
                "Indexable {} ({}w, {}ms TTFB) with {} warning{}: {}.",
                role_prose,
                row.word_count,
                row.response_time_ms,
                warn_n,
                if warn_n == 1 { "" } else { "s" },
                names.join(", ")
            )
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
                "Healthy {} ({}w, {} inlinks, {}ms TTFB) with zero technical faults.",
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
}
