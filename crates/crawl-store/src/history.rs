use std::collections::HashSet;

use crawl_engine::{PageIssue, SchemaDiff, SectionDiff};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::{StoreError, human_issue_label};

/// Semantic direction for a longitudinal change between two crawls of the same URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeDirection {
    Improved,
    Regressed,
    Neutral,
}

/// One structured field-level change detected between consecutive crawls of the same URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageChangeItem {
    pub field: String,
    pub summary: String,
    pub direction: ChangeDirection,
}

/// One historical crawl snapshot of a URL inside a specific crawl run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageRunSnapshot {
    pub run_id: i64,
    pub page_id: i64,
    pub started_at_unix_ms: i64,
    pub fetched_at_unix_ms: i64,
    pub status_code: u16,
    pub depth: u32,
    pub response_time_ms: u64,
    pub word_count: u32,
    pub title: Option<String>,
    pub h1: Option<String>,
    pub canonical_url: Option<String>,
    pub robots_meta: Option<String>,
    pub internal_links_count: u32,
    pub inlinks_count: usize,
    pub issues_count: usize,
    pub critical_count: usize,
    pub issue_codes: Vec<String>,
    pub raw_html_sha256: Option<String>,
}

/// Transition summary between consecutive crawls (`from_run_id -> to_run_id`) of the same URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageTransitionEvent {
    pub from_run_id: i64,
    pub to_run_id: i64,
    pub to_page_id: i64,
    pub timestamp_unix_ms: i64,
    pub changes: Vec<PageChangeItem>,
    #[serde(default)]
    pub section_diffs: Vec<SectionDiff>,
    #[serde(default)]
    pub schema_diffs: Vec<SchemaDiff>,
}

/// Signed numeric delta between the currently viewed run snapshot and its immediate predecessor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageRunDelta {
    pub previous_run_id: i64,
    pub status_changed: Option<(u16, u16)>,
    pub ttfb_diff_ms: i64,
    pub word_diff: i64,
    pub depth_diff: i32,
    pub inlinks_diff: isize,
    pub issues_diff: isize,
    pub html_changed: bool,
}

/// Full longitudinal evolution report for a single URL across all saved crawl runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageHistoryReport {
    pub url: String,
    pub active_run_id: i64,
    /// Ordered oldest -> newest by `run_id`.
    pub snapshots: Vec<PageRunSnapshot>,
    /// Chronological run-to-run change events (`snapshots[i-1] -> snapshots[i]`).
    pub transitions: Vec<PageTransitionEvent>,
    /// Immediate delta for `active_run_id` vs the previous snapshot of this URL (if any).
    pub active_vs_previous: Option<PageRunDelta>,
    /// Concise operator-facing evolution summary (e.g. "Improved in Run #5", "Steady across 5 crawls").
    pub stability_label: String,
}

impl PageHistoryReport {
    pub fn transition_for_run(&self, run_id: i64) -> Option<&PageTransitionEvent> {
        self.transitions.iter().find(|t| t.to_run_id == run_id)
    }
}

/// Build the full multi-crawl evolution timeline for `url` across all runs stored in SQLite.
pub fn build_page_history(
    conn: &Connection,
    url: &str,
    active_run_id: i64,
) -> Result<PageHistoryReport, StoreError> {
    let trimmed = url.trim();
    let alt = if trimmed.ends_with('/') && trimmed.len() > 8 {
        trimmed.trim_end_matches('/').to_owned()
    } else {
        format!("{trimmed}/")
    };

    let mut stmt = conn.prepare(
        "SELECT p.run_id, p.id, r.started_at_unix_ms, p.fetched_at_unix_ms,
                p.status_code, p.depth, p.response_time_ms, p.word_count,
                p.title, p.h1, p.canonical_url, p.robots_meta,
                p.internal_links_count, p.issues_count, p.critical_count,
                p.issues_json, p.raw_html_sha256, p.url, p.final_url
         FROM pages p
         INNER JOIN crawl_runs r ON r.id = p.run_id
         WHERE p.url = ?1 OR p.url = ?2 OR p.final_url = ?1
         ORDER BY p.run_id ASC, p.id ASC",
    )?;

    let raw_rows = stmt
        .query_map(params![trimmed, alt], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)? as u16,
                r.get::<_, i64>(5)? as u32,
                r.get::<_, i64>(6)? as u64,
                r.get::<_, i64>(7)? as u32,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, Option<String>>(10)?,
                r.get::<_, Option<String>>(11)?,
                r.get::<_, i64>(12)? as u32,
                r.get::<_, i64>(13)? as usize,
                r.get::<_, i64>(14)? as usize,
                r.get::<_, String>(15)?,
                r.get::<_, Option<String>>(16)?,
                r.get::<_, String>(17)?,
                r.get::<_, String>(18)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut snapshots = Vec::with_capacity(raw_rows.len());
    let mut seen_runs = HashSet::new();

    for (
        run_id,
        page_id,
        started_at_unix_ms,
        fetched_at_unix_ms,
        status_code,
        depth,
        response_time_ms,
        word_count,
        title,
        h1,
        canonical_url,
        robots_meta,
        internal_links_count,
        issues_count,
        critical_count,
        issues_json,
        raw_html_sha256,
        row_url,
        row_final_url,
    ) in raw_rows
    {
        if !seen_runs.insert(run_id) {
            continue;
        }
        let inlinks_count: usize = conn
            .query_row(
                "SELECT COUNT(*) FROM links WHERE run_id = ?1 AND (target_url = ?2 OR target_url = ?3)",
                params![run_id, &row_url, &row_final_url],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            .max(0) as usize;

        let parsed_issues: Vec<PageIssue> =
            serde_json::from_str(&issues_json).unwrap_or_default();
        let mut issue_codes: Vec<String> = Vec::new();
        for iss in parsed_issues {
            if !issue_codes.contains(&iss.code) {
                issue_codes.push(iss.code);
            }
        }

        snapshots.push(PageRunSnapshot {
            run_id,
            page_id,
            started_at_unix_ms,
            fetched_at_unix_ms,
            status_code,
            depth,
            response_time_ms,
            word_count,
            title,
            h1,
            canonical_url,
            robots_meta,
            internal_links_count,
            inlinks_count,
            issues_count,
            critical_count,
            issue_codes,
            raw_html_sha256,
        });
    }

    let mut report = assemble_page_history(trimmed, active_run_id, snapshots);
    for tr in &mut report.transitions {
        if let Some(prev) = report.snapshots.iter().find(|s| s.run_id == tr.from_run_id) {
            tr.section_diffs = crate::content_store::diff_stored_page_sections(
                conn,
                prev.page_id,
                tr.to_page_id,
            )?;
            tr.schema_diffs = crate::schema_store::diff_stored_page_structured_data(
                conn,
                prev.page_id,
                tr.to_page_id,
            )?;
        }
    }
    Ok(report)
}

/// Pure transition and delta builder (also directly unit-testable without SQLite).
pub fn assemble_page_history(
    url: &str,
    active_run_id: i64,
    snapshots: Vec<PageRunSnapshot>,
) -> PageHistoryReport {
    let mut transitions = Vec::new();
    for win in snapshots.windows(2) {
        let prev = &win[0];
        let curr = &win[1];
        let changes = diff_snapshots(prev, curr);
        transitions.push(PageTransitionEvent {
            from_run_id: prev.run_id,
            to_run_id: curr.run_id,
            to_page_id: curr.page_id,
            timestamp_unix_ms: curr.started_at_unix_ms.max(curr.fetched_at_unix_ms),
            changes,
            section_diffs: Vec::new(),
            schema_diffs: Vec::new(),
        });
    }

    let active_idx = snapshots
        .iter()
        .position(|s| s.run_id == active_run_id)
        .or_else(|| snapshots.len().checked_sub(1));

    let active_vs_previous = active_idx.and_then(|idx| {
        if idx == 0 {
            return None;
        }
        let prev = &snapshots[idx - 1];
        let curr = &snapshots[idx];
        let html_changed = match (&prev.raw_html_sha256, &curr.raw_html_sha256) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        };
        Some(PageRunDelta {
            previous_run_id: prev.run_id,
            status_changed: (prev.status_code != curr.status_code)
                .then_some((prev.status_code, curr.status_code)),
            ttfb_diff_ms: curr.response_time_ms as i64 - prev.response_time_ms as i64,
            word_diff: i64::from(curr.word_count) - i64::from(prev.word_count),
            depth_diff: curr.depth as i32 - prev.depth as i32,
            inlinks_diff: curr.inlinks_count as isize - prev.inlinks_count as isize,
            issues_diff: curr.issues_count as isize - prev.issues_count as isize,
            html_changed,
        })
    });

    let stability_label = if snapshots.len() <= 1 {
        "Single crawl snapshot".to_owned()
    } else if let Some(last_tr) = active_idx
        .and_then(|idx| idx.checked_sub(1))
        .and_then(|ti| transitions.get(ti))
    {
        let reg = last_tr
            .changes
            .iter()
            .filter(|c| c.direction == ChangeDirection::Regressed)
            .count();
        let imp = last_tr
            .changes
            .iter()
            .filter(|c| c.direction == ChangeDirection::Improved)
            .count();
        if reg > 0 && imp == 0 {
            format!("Regressed in Run #{}", last_tr.to_run_id)
        } else if imp > 0 && reg == 0 {
            format!("Improved in Run #{}", last_tr.to_run_id)
        } else if reg > 0 && imp > 0 {
            format!("Mixed changes in Run #{}", last_tr.to_run_id)
        } else if !last_tr.changes.is_empty() {
            format!("Updated in Run #{}", last_tr.to_run_id)
        } else {
            format!("Steady across {} crawls", snapshots.len())
        }
    } else {
        format!("Tracked across {} crawls", snapshots.len())
    };

    PageHistoryReport {
        url: url.to_owned(),
        active_run_id,
        snapshots,
        transitions,
        active_vs_previous,
        stability_label,
    }
}

fn diff_snapshots(prev: &PageRunSnapshot, curr: &PageRunSnapshot) -> Vec<PageChangeItem> {
    let mut changes = Vec::new();

    if prev.status_code != curr.status_code {
        let dir = if prev.status_code >= 400 && curr.status_code < 400 {
            ChangeDirection::Improved
        } else if prev.status_code < 400 && curr.status_code >= 400 {
            ChangeDirection::Regressed
        } else if prev.status_code >= 300 && curr.status_code == 200 {
            ChangeDirection::Improved
        } else {
            ChangeDirection::Neutral
        };
        changes.push(PageChangeItem {
            field: "Status".to_owned(),
            summary: format!("HTTP {} -> {}", prev.status_code, curr.status_code),
            direction: dir,
        });
    }

    // Issue code transitions (newly introduced vs resolved)
    for code in &curr.issue_codes {
        if !prev.issue_codes.contains(code) {
            changes.push(PageChangeItem {
                field: "Issue".to_owned(),
                summary: format!("New: {}", human_issue_label(code)),
                direction: ChangeDirection::Regressed,
            });
        }
    }
    for code in &prev.issue_codes {
        if !curr.issue_codes.contains(code) {
            changes.push(PageChangeItem {
                field: "Issue".to_owned(),
                summary: format!("Fixed: {}", human_issue_label(code)),
                direction: ChangeDirection::Improved,
            });
        }
    }

    if prev.title != curr.title {
        let dir = match (&prev.title, &curr.title) {
            (None, Some(_)) => ChangeDirection::Improved,
            (Some(_), None) => ChangeDirection::Regressed,
            _ => ChangeDirection::Neutral,
        };
        changes.push(PageChangeItem {
            field: "Title".to_owned(),
            summary: format!(
                "\"{}\" -> \"{}\"",
                trim_snippet(prev.title.as_deref().unwrap_or("(none)"), 30),
                trim_snippet(curr.title.as_deref().unwrap_or("(none)"), 30)
            ),
            direction: dir,
        });
    }

    if prev.h1 != curr.h1 {
        let dir = match (&prev.h1, &curr.h1) {
            (None, Some(_)) => ChangeDirection::Improved,
            (Some(_), None) => ChangeDirection::Regressed,
            _ => ChangeDirection::Neutral,
        };
        changes.push(PageChangeItem {
            field: "H1".to_owned(),
            summary: match (&prev.h1, &curr.h1) {
                (None, Some(h)) => format!("Added H1 \"{}\"", trim_snippet(h, 32)),
                (Some(_), None) => "H1 removed".to_owned(),
                (Some(a), Some(b)) => format!(
                    "\"{}\" -> \"{}\"",
                    trim_snippet(a, 24),
                    trim_snippet(b, 24)
                ),
                (None, None) => String::new(),
            },
            direction: dir,
        });
    }

    if prev.canonical_url != curr.canonical_url {
        changes.push(PageChangeItem {
            field: "Canonical".to_owned(),
            summary: format!(
                "{} -> {}",
                trim_snippet(prev.canonical_url.as_deref().unwrap_or("(none)"), 32),
                trim_snippet(curr.canonical_url.as_deref().unwrap_or("(none)"), 32)
            ),
            direction: ChangeDirection::Neutral,
        });
    }

    if prev.robots_meta != curr.robots_meta {
        let was_no = prev
            .robots_meta
            .as_deref()
            .is_some_and(|r| r.to_ascii_lowercase().contains("noindex"));
        let now_no = curr
            .robots_meta
            .as_deref()
            .is_some_and(|r| r.to_ascii_lowercase().contains("noindex"));
        let dir = if !was_no && now_no {
            ChangeDirection::Regressed
        } else if was_no && !now_no {
            ChangeDirection::Improved
        } else {
            ChangeDirection::Neutral
        };
        changes.push(PageChangeItem {
            field: "Robots".to_owned(),
            summary: format!(
                "{} -> {}",
                prev.robots_meta.as_deref().unwrap_or("default"),
                curr.robots_meta.as_deref().unwrap_or("default")
            ),
            direction: dir,
        });
    }

    if prev.depth != curr.depth {
        let dir = if curr.depth < prev.depth {
            ChangeDirection::Improved
        } else {
            ChangeDirection::Regressed
        };
        changes.push(PageChangeItem {
            field: "Depth".to_owned(),
            summary: format!("D{} -> D{}", prev.depth, curr.depth),
            direction: dir,
        });
    }

    let ttfb_diff = curr.response_time_ms as i64 - prev.response_time_ms as i64;
    let ttfb_pct = (ttfb_diff.unsigned_abs() as f64) / (prev.response_time_ms.max(1) as f64);
    if ttfb_diff.abs() >= 40 && ttfb_pct >= 0.18 {
        let dir = if ttfb_diff < 0 {
            ChangeDirection::Improved
        } else {
            ChangeDirection::Regressed
        };
        changes.push(PageChangeItem {
            field: "TTFB".to_owned(),
            summary: format!(
                "{ttfb_diff:+}ms ({}ms -> {}ms)",
                prev.response_time_ms, curr.response_time_ms
            ),
            direction: dir,
        });
    }

    let word_diff = i64::from(curr.word_count) - i64::from(prev.word_count);
    let word_pct = (word_diff.unsigned_abs() as f64) / (prev.word_count.max(1) as f64);
    if word_diff.abs() >= 25 && word_pct >= 0.08 {
        let dir = if word_diff > 0 {
            ChangeDirection::Improved
        } else if curr.word_count < 300 {
            ChangeDirection::Regressed
        } else {
            ChangeDirection::Neutral
        };
        changes.push(PageChangeItem {
            field: "Words".to_owned(),
            summary: format!("{word_diff:+}w ({}w -> {}w)", prev.word_count, curr.word_count),
            direction: dir,
        });
    }

    let in_diff = curr.inlinks_count as isize - prev.inlinks_count as isize;
    if in_diff != 0 {
        changes.push(PageChangeItem {
            field: "Inlinks".to_owned(),
            summary: format!(
                "{in_diff:+} ({} -> {})",
                prev.inlinks_count, curr.inlinks_count
            ),
            direction: if in_diff > 0 {
                ChangeDirection::Improved
            } else {
                ChangeDirection::Regressed
            },
        });
    }

    if let (Some(a), Some(b)) = (&prev.raw_html_sha256, &curr.raw_html_sha256)
        && a != b
    {
        changes.push(PageChangeItem {
            field: "HTML".to_owned(),
            summary: "Snapshot digest changed".to_owned(),
            direction: ChangeDirection::Neutral,
        });
    }

    changes
}

fn trim_snippet(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

/// Format a Unix millisecond timestamp into a compact human-readable UTC stamp (e.g. `Dec 14, 22:15 UTC`).
pub fn format_unix_ms_short(unix_ms: i64) -> String {
    if unix_ms <= 0 {
        return "Unknown time".to_owned();
    }
    let total_secs = unix_ms / 1000;
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let (_year, month, day) = civil_from_days(days);
    let mon = match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        _ => "Dec",
    };
    format!("{mon} {day:02}, {hour:02}:{minute:02}")
}

/// Format a relative age between `unix_ms` and `now_unix_ms` (e.g. `just now`, `14m ago`, `3h ago`, `2d ago`).
pub fn format_relative_unix_ms(unix_ms: i64, now_unix_ms: i64) -> String {
    if unix_ms <= 0 {
        return "-".to_owned();
    }
    let diff_secs = (now_unix_ms - unix_ms).max(0) / 1000;
    if diff_secs < 45 {
        "just now".to_owned()
    } else if diff_secs < 3600 {
        format!("{}m ago", diff_secs / 60)
    } else if diff_secs < 86_400 {
        format!("{}h ago", diff_secs / 3600)
    } else {
        format!("{}d ago", diff_secs / 86_400)
    }
}

/// Exact civil calendar conversion from days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = y + i64::from(m <= 2);
    (year, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn snap(
        run_id: i64,
        status: u16,
        depth: u32,
        ms: u64,
        words: u32,
        inlinks: usize,
        codes: &[&str],
        sha: &str,
    ) -> PageRunSnapshot {
        PageRunSnapshot {
            run_id,
            page_id: run_id * 100,
            started_at_unix_ms: 1_765_000_000_000 + run_id * 86_400_000,
            fetched_at_unix_ms: 1_765_000_000_000 + run_id * 86_400_000,
            status_code: status,
            depth,
            response_time_ms: ms,
            word_count: words,
            title: Some(format!("Trail Runner v{run_id}")),
            h1: if run_id >= 3 {
                Some("Trail Runner v4".into())
            } else {
                None
            },
            canonical_url: Some("https://example-shop.test/products/trail-runner-v4".into()),
            robots_meta: None,
            internal_links_count: 8,
            inlinks_count: inlinks,
            issues_count: codes.len(),
            critical_count: usize::from(codes.contains(&"canonical_mismatch")),
            issue_codes: codes.iter().map(|s| (*s).to_owned()).collect(),
            raw_html_sha256: Some(sha.to_owned()),
        }
    }

    #[test]
    fn multi_crawl_history_tracks_transitions_improvements_and_deltas() {
        let snaps = vec![
            snap(1, 200, 3, 620, 260, 1, &["canonical_mismatch", "missing_h1"], "sha-1"),
            snap(2, 200, 3, 410, 520, 2, &["canonical_mismatch", "missing_h1"], "sha-2"),
            snap(3, 200, 2, 180, 640, 5, &[], "sha-3"),
        ];
        let report = assemble_page_history(
            "https://example-shop.test/products/trail-runner-v4",
            3,
            snaps,
        );
        assert_eq!(report.snapshots.len(), 3);
        assert_eq!(report.transitions.len(), 2);
        assert_eq!(report.stability_label, "Improved in Run #3");

        let delta = report.active_vs_previous.as_ref().expect("delta vs run 2");
        assert_eq!(delta.previous_run_id, 2);
        assert_eq!(delta.ttfb_diff_ms, -230);
        assert_eq!(delta.word_diff, 120);
        assert_eq!(delta.depth_diff, -1);
        assert_eq!(delta.inlinks_diff, 3);
        assert_eq!(delta.issues_diff, -2);
        assert!(delta.html_changed);

        let tr3 = report.transition_for_run(3).expect("transition to run 3");
        assert!(
            tr3.changes
                .iter()
                .any(|c| c.field == "Issue" && c.summary.contains("Fixed:"))
        );
        assert!(
            tr3.changes
                .iter()
                .any(|c| c.field == "Depth" && c.direction == ChangeDirection::Improved)
        );
    }

    #[test]
    fn unix_ms_formatter_produces_expected_utc_calendar_date() {
        // 2026-12-14 22:15:00 UTC -> verify month/day/time cleanly
        assert_eq!(format_unix_ms_short(1_734_214_500_000), "Dec 14, 22:15");
        assert_eq!(format_relative_unix_ms(1_000_000, 1_000_000 + 600_000), "10m ago");
        assert_eq!(format_relative_unix_ms(1_000_000, 1_000_000 + 7_200_000), "2h ago");
    }

    #[test]
    fn build_page_history_populates_schema_diffs_across_stored_runs() {
        use crawl_engine::{CrawledPage, SchemaDiffKind};

        use crate::CrawlStore;

        let mut store = CrawlStore::open_in_memory().expect("store");
        let run1 = store.create_run("https://example.test/").expect("run 1");
        let run2 = store.create_run("https://example.test/").expect("run 2");

        let make_page = |html: &str, ts: i64| {
            let (gz, sha) = crawl_engine::parser::compress_snapshot(html.as_bytes());
            CrawledPage {
                url: "https://example.test/products/pack".into(),
                final_url: "https://example.test/products/pack".into(),
                status_code: 200,
                content_type: Some("text/html; charset=utf-8".into()),
                redirect_chain: Vec::new(),
                depth: 1,
                title: Some("Alpine Pack".into()),
                meta_description: Some("Ultralight alpine pack.".into()),
                canonical_url: Some("https://example.test/products/pack".into()),
                robots_meta: None,
                h1: Some("Alpine Pack".into()),
                heading_count: 2,
                word_count: 420,
                internal_links_count: 4,
                external_links_count: 0,
                images_count: 2,
                images_missing_alt: 0,
                json_ld_types: vec!["Product".into()],
                links: Vec::new(),
                issues: Vec::new(),
                response_time_ms: 120,
                raw_html_gzip: Some(gz),
                raw_html_sha256: Some(sha),
                fetched_at_unix_ms: ts,
            }
        };

        let html_run1 = r#"<!doctype html><html lang="en"><head>
            <title>Alpine Pack</title>
            <meta property="og:title" content="Alpine Pack">
            <script type="application/ld+json">
            { "@context": "https://schema.org", "@type": "Product", "name": "Alpine Pack" }
            </script>
        </head><body><h1>Alpine Pack</h1></body></html>"#;

        let html_run2 = r#"<!doctype html><html lang="en"><head>
            <title>Alpine Pack</title>
            <meta property="og:title" content="Alpine Pack">
            <meta property="og:description" content="Ultralight alpine pack.">
            <meta property="og:image" content="https://example.test/og/pack.png">
            <meta property="og:url" content="https://example.test/products/pack">
            <meta name="twitter:card" content="summary_large_image">
            <script type="application/ld+json">
            {
              "@context": "https://schema.org",
              "@type": "Product",
              "name": "Alpine Pack",
              "offers": { "@type": "Offer", "price": "199", "priceCurrency": "USD" }
            }
            </script>
        </head><body><h1>Alpine Pack</h1></body></html>"#;

        store
            .record_page(run1, &make_page(html_run1, 1_765_000_000_000))
            .expect("record run 1");
        store
            .record_page(run2, &make_page(html_run2, 1_765_086_400_000))
            .expect("record run 2");

        let report = store
            .page_history("https://example.test/products/pack", run2)
            .expect("history");
        assert_eq!(report.transitions.len(), 1);
        let tr = &report.transitions[0];
        assert!(
            tr.schema_diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Fixed && d.target.contains("Product")),
            "expected Product rich result fix in {:?}",
            tr.schema_diffs
        );
        assert!(
            tr.schema_diffs
                .iter()
                .any(|d| d.kind == SchemaDiffKind::Added && d.target == "Offer"),
            "expected Offer addition in {:?}",
            tr.schema_diffs
        );
    }
}
