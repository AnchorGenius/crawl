use std::collections::{HashMap, HashSet};

use crate::content_types::{
    ChunkFitness, ContentAnalysis, ContentLint, ContentLintSeverity, ContentSection,
    DuplicateLinkTarget, PassageReadiness, ReadabilityStats, SectionDiff, SectionDiffKind,
    TermAlignment, TermSignal,
};

const MAX_DUPLICATE_LINK_TARGETS: usize = 10;
const MAX_TOP_TERMS: usize = 8;
const MAX_SKIPPED_LEVEL_LINTS: usize = 3;
const MAX_EMPTY_SECTION_LINTS: usize = 3;
const MAX_WALL_OF_TEXT_LINTS: usize = 3;
const MAX_LINK_STARVED_LINTS: usize = 3;
const LONG_SENTENCE_WORD_THRESHOLD: u32 = 30;
const LONG_LEAD_PARAGRAPH_THRESHOLD: u32 = 85;
const ANSWER_FIRST_LEAD_LIMIT: u32 = 65;

/// Sorted static list of English and common web/UI stopwords (3+ chars, lowercase ASCII).
const STOPWORDS: &[&str] = &[
    "about",
    "above",
    "after",
    "again",
    "against",
    "all",
    "also",
    "among",
    "and",
    "any",
    "are",
    "aren",
    "around",
    "back",
    "because",
    "been",
    "before",
    "being",
    "below",
    "between",
    "both",
    "but",
    "can",
    "cannot",
    "click",
    "com",
    "cookie",
    "cookies",
    "copyright",
    "could",
    "couldn",
    "did",
    "didn",
    "does",
    "doesn",
    "doing",
    "don",
    "done",
    "down",
    "during",
    "each",
    "either",
    "else",
    "email",
    "even",
    "ever",
    "every",
    "few",
    "first",
    "footer",
    "for",
    "from",
    "further",
    "get",
    "gets",
    "getting",
    "got",
    "had",
    "hadn",
    "has",
    "hasn",
    "have",
    "haven",
    "having",
    "header",
    "her",
    "here",
    "hers",
    "herself",
    "him",
    "himself",
    "his",
    "home",
    "how",
    "however",
    "http",
    "https",
    "into",
    "isn",
    "its",
    "itself",
    "just",
    "keep",
    "know",
    "last",
    "least",
    "less",
    "let",
    "like",
    "likely",
    "link",
    "links",
    "login",
    "logout",
    "made",
    "make",
    "makes",
    "many",
    "may",
    "menu",
    "might",
    "more",
    "most",
    "much",
    "must",
    "myself",
    "nav",
    "navigation",
    "need",
    "neither",
    "net",
    "never",
    "new",
    "newsletter",
    "next",
    "not",
    "now",
    "off",
    "often",
    "once",
    "one",
    "only",
    "onto",
    "org",
    "other",
    "others",
    "our",
    "ours",
    "ourselves",
    "out",
    "over",
    "own",
    "page",
    "pages",
    "per",
    "please",
    "privacy",
    "put",
    "rather",
    "read",
    "really",
    "reserved",
    "right",
    "rights",
    "said",
    "same",
    "search",
    "see",
    "seem",
    "seems",
    "set",
    "several",
    "shall",
    "share",
    "she",
    "should",
    "shouldn",
    "show",
    "sign",
    "since",
    "site",
    "some",
    "still",
    "subscribe",
    "such",
    "take",
    "terms",
    "than",
    "that",
    "the",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "these",
    "they",
    "thing",
    "things",
    "think",
    "this",
    "those",
    "though",
    "through",
    "thus",
    "too",
    "top",
    "under",
    "until",
    "upon",
    "use",
    "used",
    "using",
    "very",
    "view",
    "want",
    "was",
    "wasn",
    "way",
    "website",
    "well",
    "were",
    "weren",
    "what",
    "when",
    "where",
    "whether",
    "which",
    "while",
    "who",
    "whom",
    "whose",
    "why",
    "will",
    "with",
    "within",
    "without",
    "won",
    "would",
    "wouldn",
    "www",
    "yes",
    "yet",
    "you",
    "your",
    "yours",
    "yourself",
    "yourselves",
];

/// Sorted static list of common abbreviations that should not split sentences on `.`.
const ABBREVIATIONS: &[&str] = &[
    "approx", "dr", "eg", "est", "etc", "fig", "ie", "inc", "jr", "ltd", "mr", "mrs", "ms", "no",
    "prof", "sr", "st", "vol", "vs",
];

/// Enrich a DOM-extracted `ContentAnalysis` with deterministic structural lints,
/// passage readiness, readability stats, term alignment, and duplicate target links.
pub fn enrich_content_signals(
    analysis: &mut ContentAnalysis,
    page_title: Option<&str>,
    page_h1: Option<&str>,
) {
    let duplicate_link_targets = collect_duplicate_link_targets(&analysis.sections);
    let lints = collect_content_lints(analysis, &duplicate_link_targets);
    let passage = compute_passage_readiness(analysis, &lints);
    let readability = compute_readability_stats(analysis);
    let terms = compute_term_alignment(analysis, page_title, page_h1);

    analysis.duplicate_link_targets = duplicate_link_targets;
    analysis.lints = lints;
    analysis.passage = passage;
    analysis.readability = readability;
    analysis.terms = terms;
}

/// Deterministically diff two ordered section lists from consecutive crawls of the same URL.
pub fn diff_content_sections(
    older: &[ContentSection],
    newer: &[ContentSection],
) -> Vec<SectionDiff> {
    let older_indexed = index_heading_sections(older);
    let newer_indexed = index_heading_sections(newer);

    let older_map: HashMap<&SectionKey, &ContentSection> =
        older_indexed.iter().map(|(key, sec)| (key, *sec)).collect();
    let newer_keys: HashSet<&SectionKey> = newer_indexed.iter().map(|(key, _)| key).collect();

    let mut added = Vec::new();
    let mut edited = Vec::new();
    let mut removed = Vec::new();

    for (key, new_sec) in &newer_indexed {
        let heading_label = display_heading(&new_sec.heading_text);
        match older_map.get(key) {
            None => {
                let word_diff = saturating_i32_from_u32(new_sec.word_count);
                let link_diff = saturating_i32_from_usize(new_sec.internal_link_count);
                let suffix = format_added_suffix(word_diff, link_diff);
                added.push(SectionDiff {
                    kind: SectionDiffKind::Added,
                    level: new_sec.level,
                    heading_text: new_sec.heading_text.clone(),
                    word_diff,
                    internal_link_diff: link_diff,
                    summary: format!(
                        "+ Added H{} \"{}\" ({})",
                        new_sec.level, heading_label, suffix
                    ),
                });
            }
            Some(old_sec) => {
                let hash_changed = old_sec.section_sha256 != new_sec.section_sha256;
                let word_diff = saturating_i32_from_u32(new_sec.word_count)
                    .saturating_sub(saturating_i32_from_u32(old_sec.word_count));
                let link_diff = saturating_i32_from_usize(new_sec.internal_link_count)
                    .saturating_sub(saturating_i32_from_usize(old_sec.internal_link_count));
                if hash_changed || word_diff != 0 || link_diff != 0 {
                    let suffix = format_edited_suffix(word_diff, link_diff);
                    edited.push(SectionDiff {
                        kind: SectionDiffKind::Edited,
                        level: new_sec.level,
                        heading_text: new_sec.heading_text.clone(),
                        word_diff,
                        internal_link_diff: link_diff,
                        summary: format!(
                            "~ Edited H{} \"{}\" ({})",
                            new_sec.level, heading_label, suffix
                        ),
                    });
                }
            }
        }
    }

    for (key, old_sec) in &older_indexed {
        if newer_keys.contains(key) {
            continue;
        }
        let heading_label = display_heading(&old_sec.heading_text);
        let word_diff = -saturating_i32_from_u32(old_sec.word_count);
        let link_diff = -saturating_i32_from_usize(old_sec.internal_link_count);
        let suffix = format_removed_suffix(word_diff, link_diff);
        removed.push(SectionDiff {
            kind: SectionDiffKind::Removed,
            level: old_sec.level,
            heading_text: old_sec.heading_text.clone(),
            word_diff,
            internal_link_diff: link_diff,
            summary: format!(
                "- Removed H{} \"{}\" ({})",
                old_sec.level, heading_label, suffix
            ),
        });
    }

    let mut out = Vec::with_capacity(added.len() + edited.len() + removed.len());
    out.extend(added);
    out.extend(edited);
    out.extend(removed);
    out
}

// ---------------------------------------------------------------------------
// Part A.1: Duplicate internal link targets
// ---------------------------------------------------------------------------

struct DuplicateTargetAcc {
    occurrences: usize,
    anchors: Vec<String>,
}

fn collect_duplicate_link_targets(sections: &[ContentSection]) -> Vec<DuplicateLinkTarget> {
    let mut grouped: HashMap<String, DuplicateTargetAcc> = HashMap::new();

    for sec in sections {
        for link in &sec.links {
            if !link.is_internal {
                continue;
            }
            let Some(normalized_url) = normalize_target_url(&link.target_url) else {
                continue;
            };
            let entry = grouped
                .entry(normalized_url)
                .or_insert_with(|| DuplicateTargetAcc {
                    occurrences: 0,
                    anchors: Vec::new(),
                });
            entry.occurrences += 1;

            let anchor = normalize_whitespace(&link.anchor_text);
            if !anchor.is_empty()
                && !entry
                    .anchors
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&anchor))
            {
                entry.anchors.push(anchor);
            }
        }
    }

    let mut results: Vec<DuplicateLinkTarget> = grouped
        .into_iter()
        .filter(|(_, acc)| (acc.occurrences >= 2 && acc.anchors.len() >= 2) || acc.occurrences >= 3)
        .map(|(target_url, acc)| DuplicateLinkTarget {
            target_url,
            occurrences: acc.occurrences,
            anchors: acc.anchors,
        })
        .collect();

    results.sort_by(|a, b| {
        b.occurrences
            .cmp(&a.occurrences)
            .then_with(|| b.anchors.len().cmp(&a.anchors.len()))
            .then_with(|| a.target_url.cmp(&b.target_url))
    });
    results.truncate(MAX_DUPLICATE_LINK_TARGETS);
    results
}

fn normalize_target_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed).trim();
    if without_fragment.is_empty() {
        return None;
    }

    if let Some((scheme, rest)) = without_fragment.split_once("://") {
        let lower_scheme = scheme.to_ascii_lowercase();
        let auth_end = rest.find(['/', '?']).unwrap_or(rest.len());
        let authority = rest[..auth_end].to_ascii_lowercase();
        let tail = &rest[auth_end..];
        let (path_part, query_part) = match tail.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (tail, None),
        };
        let normalized_path = if path_part.is_empty() {
            "/"
        } else if path_part.len() > 1 {
            let stripped = path_part.trim_end_matches('/');
            if stripped.is_empty() { "/" } else { stripped }
        } else {
            path_part
        };
        return Some(match query_part {
            Some(q) => format!("{lower_scheme}://{authority}{normalized_path}?{q}"),
            None => format!("{lower_scheme}://{authority}{normalized_path}"),
        });
    }

    let (path_part, query_part) = match without_fragment.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (without_fragment, None),
    };
    let normalized_path = if path_part.len() > 1 {
        let stripped = path_part.trim_end_matches('/');
        if stripped.is_empty() { "/" } else { stripped }
    } else {
        path_part
    };
    Some(match query_part {
        Some(q) => format!("{normalized_path}?{q}"),
        None => normalized_path.to_owned(),
    })
}

// ---------------------------------------------------------------------------
// Part A.2: Deterministic content lints
// ---------------------------------------------------------------------------

fn collect_content_lints(
    analysis: &ContentAnalysis,
    duplicates: &[DuplicateLinkTarget],
) -> Vec<ContentLint> {
    let mut lints = Vec::new();

    // 1. missing_h1
    if analysis.headings_count.h1 == 0 && analysis.body_words >= 30 {
        lints.push(ContentLint {
            code: "missing_h1".into(),
            severity: ContentLintSeverity::Warning,
            section_order: None,
            headline: "Missing H1 heading".into(),
            detail: format!(
                "Editorial body has {} words with no H1 heading to establish the main topic.",
                analysis.body_words
            ),
        });
    }

    // 2. multiple_h1
    if analysis.headings_count.h1 > 1 {
        let h1_titles: Vec<String> = analysis
            .sections
            .iter()
            .filter(|s| s.level == 1)
            .take(5)
            .map(|s| format!("\"{}\"", display_heading(&s.heading_text)))
            .collect();
        let detail = if h1_titles.is_empty() {
            "Use a single H1 heading to define the primary page topic.".to_owned()
        } else {
            format!(
                "Found multiple H1 headings: {}. Use a single H1 for the primary page topic.",
                h1_titles.join(", ")
            )
        };
        lints.push(ContentLint {
            code: "multiple_h1".into(),
            severity: ContentLintSeverity::Warning,
            section_order: None,
            headline: format!("Multiple H1 headings ({})", analysis.headings_count.h1),
            detail,
        });
    }

    // 3. skipped_heading_level (capped at 3)
    let mut prev_level: Option<u8> = None;
    let mut skipped_count = 0usize;
    for sec in &analysis.sections {
        if sec.level < 1 {
            continue;
        }
        if let Some(prev) = prev_level
            && sec.level > prev + 1
            && skipped_count < MAX_SKIPPED_LEVEL_LINTS
        {
            skipped_count += 1;
            lints.push(ContentLint {
                code: "skipped_heading_level".into(),
                severity: ContentLintSeverity::Warning,
                section_order: Some(sec.order),
                headline: format!("Skipped heading level (H{prev} -> H{})", sec.level),
                detail: format!(
                    "Heading \"{}\" jumps from H{prev} to H{}, skipping intermediate outline levels.",
                    display_heading(&sec.heading_text),
                    sec.level
                ),
            });
        }
        prev_level = Some(sec.level);
    }

    // 4. empty_heading
    for sec in &analysis.sections {
        if sec.level >= 1 && sec.heading_text.trim().is_empty() {
            lints.push(ContentLint {
                code: "empty_heading".into(),
                severity: ContentLintSeverity::Warning,
                section_order: Some(sec.order),
                headline: format!("Empty H{} heading", sec.level),
                detail: "Heading tag contains no visible text. Remove empty headings or add descriptive copy.".into(),
            });
        }
    }

    // 5. chrome_polluted_heading (1 rolled-up lint)
    if !analysis.chrome_headings.is_empty() {
        let count = analysis.chrome_headings.len();
        let headline = if count == 1 {
            "1 heading inside nav/footer chrome".to_owned()
        } else {
            format!("{count} headings inside nav/footer chrome")
        };
        let examples: Vec<String> = analysis
            .chrome_headings
            .iter()
            .take(3)
            .map(|ch| {
                let tag = ch.tag.trim().trim_matches(|c| c == '<' || c == '>');
                let landmark = ch.landmark.trim().trim_matches(|c| c == '<' || c == '>');
                format!("<{tag}> \"{}\" in <{landmark}>", display_heading(&ch.text))
            })
            .collect();
        let extra = if count > 3 {
            format!(" (+{} more)", count - 3)
        } else {
            String::new()
        };
        lints.push(ContentLint {
            code: "chrome_polluted_heading".into(),
            severity: ContentLintSeverity::Info,
            section_order: None,
            headline,
            detail: format!(
                "{}{extra}. Replace chrome headings with plain text or styled labels.",
                examples.join(", ")
            ),
        });
    }

    // 6. empty_section (capped at 3)
    let mut empty_section_count = 0usize;
    for (idx, sec) in analysis.sections.iter().enumerate() {
        if empty_section_count >= MAX_EMPTY_SECTION_LINTS {
            break;
        }
        if sec.level < 2 || sec.word_count > 0 {
            continue;
        }
        let has_immediate_child = analysis
            .sections
            .get(idx + 1)
            .is_some_and(|next| next.level > sec.level);
        if !has_immediate_child {
            empty_section_count += 1;
            lints.push(ContentLint {
                code: "empty_section".into(),
                severity: ContentLintSeverity::Info,
                section_order: Some(sec.order),
                headline: format!("Empty section: {}", display_heading(&sec.heading_text)),
                detail: format!(
                    "H{} heading has 0 words and no child subheadings beneath it.",
                    sec.level
                ),
            });
        }
    }

    // 7. wall_of_text (capped at 3)
    let parent_orders: HashSet<usize> = analysis
        .sections
        .iter()
        .filter_map(|s| s.parent_order)
        .collect();
    let mut wall_count = 0usize;
    for sec in &analysis.sections {
        if wall_count >= MAX_WALL_OF_TEXT_LINTS {
            break;
        }
        if sec.word_count > 350
            && sec.elements.structured_evidence_count() == 0
            && !parent_orders.contains(&sec.order)
        {
            wall_count += 1;
            lints.push(ContentLint {
                code: "wall_of_text".into(),
                severity: ContentLintSeverity::Warning,
                section_order: Some(sec.order),
                headline: format!("Wall of text ({}w): {}", sec.word_count, section_label(sec)),
                detail: "Long uninterrupted prose block with no lists, tables, code blocks, quotes, or child subheadings.".into(),
            });
        }
    }

    // 8. boilerplate_bloat
    if analysis.total_words >= 150 && analysis.signal_ratio_pct < 40 {
        let chrome_pct = 100u8.saturating_sub(analysis.signal_ratio_pct);
        lints.push(ContentLint {
            code: "boilerplate_bloat".into(),
            severity: ContentLintSeverity::Warning,
            section_order: None,
            headline: format!("Boilerplate bloat ({chrome_pct}% chrome)"),
            detail: format!(
                "Only {}% of page words ({}/{}) are editorial body copy; the rest is navigation or boilerplate chrome.",
                analysis.signal_ratio_pct, analysis.body_words, analysis.total_words
            ),
        });
    }

    // 9. link_starved_section (capped at 3)
    let mut starved_count = 0usize;
    for sec in &analysis.sections {
        if starved_count >= MAX_LINK_STARVED_LINTS {
            break;
        }
        if (sec.level == 2 || sec.level == 3)
            && sec.word_count >= 300
            && sec.internal_link_count == 0
        {
            starved_count += 1;
            lints.push(ContentLint {
                code: "link_starved_section".into(),
                severity: ContentLintSeverity::Info,
                section_order: Some(sec.order),
                headline: format!(
                    "Link-starved section ({}w, 0 internal links): {}",
                    sec.word_count,
                    section_label(sec)
                ),
                detail: "Substantial section with no internal links. Add contextual links to related pages where helpful.".into(),
            });
        }
    }

    // 10. duplicate_target_anchors (1 rolled-up lint)
    let conflicting: Vec<&DuplicateLinkTarget> =
        duplicates.iter().filter(|d| d.anchors.len() >= 2).collect();
    if !conflicting.is_empty() {
        let count = conflicting.len();
        let headline = if count == 1 {
            "1 internal URL linked with conflicting anchors".to_owned()
        } else {
            format!("{count} internal URLs linked with conflicting anchors")
        };
        let examples: Vec<String> = conflicting
            .iter()
            .take(3)
            .map(|d| {
                let anchors: Vec<String> = d
                    .anchors
                    .iter()
                    .take(3)
                    .map(|a| format!("\"{a}\""))
                    .collect();
                format!(
                    "{} ({}x: {})",
                    d.target_url,
                    d.occurrences,
                    anchors.join(", ")
                )
            })
            .collect();
        lints.push(ContentLint {
            code: "duplicate_target_anchors".into(),
            severity: ContentLintSeverity::Info,
            section_order: None,
            headline,
            detail: format!(
                "{}. Only the first link anchor typically carries primary weight.",
                examples.join("; ")
            ),
        });
    }

    // 11. long_lead_paragraph (1 rolled-up lint when >= 2 H1/H2 sections exceed 85w)
    let long_leads: Vec<&ContentSection> = analysis
        .sections
        .iter()
        .filter(|s| {
            (s.level == 1 || s.level == 2) && s.lead_paragraph_words > LONG_LEAD_PARAGRAPH_THRESHOLD
        })
        .collect();
    if long_leads.len() >= 2 {
        let examples: Vec<String> = long_leads
            .iter()
            .take(3)
            .map(|s| format!("\"{}\" ({}w)", section_label(s), s.lead_paragraph_words))
            .collect();
        lints.push(ContentLint {
            code: "long_lead_paragraph".into(),
            severity: ContentLintSeverity::Info,
            section_order: None,
            headline: format!(
                "{} sections open with long lead paragraphs (>{LONG_LEAD_PARAGRAPH_THRESHOLD}w)",
                long_leads.len()
            ),
            detail: format!(
                "{}. Open key sections with a concise answer-first lead paragraph.",
                examples.join(", ")
            ),
        });
    }

    lints.sort_by_key(|l| (severity_rank(l.severity), l.section_order));
    lints
}

const fn severity_rank(severity: ContentLintSeverity) -> u8 {
    match severity {
        ContentLintSeverity::Critical => 0,
        ContentLintSeverity::Warning => 1,
        ContentLintSeverity::Info => 2,
    }
}

// ---------------------------------------------------------------------------
// Part A.3: Passage readiness (AI Search / RAG chunking fitness)
// ---------------------------------------------------------------------------

fn compute_passage_readiness(
    analysis: &ContentAnalysis,
    lints: &[ContentLint],
) -> PassageReadiness {
    let evaluated: Vec<&ContentSection> = analysis
        .sections
        .iter()
        .filter(|s| s.level >= 1 && s.word_count > 0)
        .collect();

    let evaluated_sections = evaluated.len();
    let total_estimated_tokens: u32 = analysis.sections.iter().map(|s| s.estimated_tokens).sum();
    let ideal_chunk_sections = evaluated
        .iter()
        .filter(|s| s.chunk_fitness == ChunkFitness::Ideal)
        .count();
    let question_headings = analysis
        .sections
        .iter()
        .filter(|s| s.is_question_heading)
        .count();
    let structured_evidence_count: u32 = analysis
        .sections
        .iter()
        .map(|s| s.elements.structured_evidence_count())
        .sum();

    let h1_h2_leads: Vec<&ContentSection> = analysis
        .sections
        .iter()
        .filter(|s| (s.level == 1 || s.level == 2) && s.lead_paragraph_words > 0)
        .collect();
    let answer_first_leads_total = h1_h2_leads.len();
    let answer_first_leads_ok = h1_h2_leads
        .iter()
        .filter(|s| s.lead_paragraph_words <= ANSWER_FIRST_LEAD_LIMIT)
        .count();

    if evaluated_sections == 0 {
        return PassageReadiness {
            score: 0,
            total_estimated_tokens,
            ideal_chunk_sections: 0,
            evaluated_sections: 0,
            question_headings,
            structured_evidence_count,
            answer_first_leads_ok,
            answer_first_leads_total,
            summary: "No heading sections found for passage extraction.".into(),
        };
    }

    let base_score: i32 = 35;

    let chunk_weight_sum: f32 = evaluated
        .iter()
        .map(|s| match s.chunk_fitness {
            ChunkFitness::Ideal => 1.0,
            ChunkFitness::Compact if s.word_count >= 40 => 0.7,
            ChunkFitness::Compact => 0.35,
            ChunkFitness::Dense if s.word_count <= 350 => 0.2,
            ChunkFitness::Dense | ChunkFitness::Empty => 0.0,
        })
        .sum();
    let chunk_pts = ((chunk_weight_sum / evaluated_sections as f32) * 25.0).round() as i32;

    let lead_pts = if answer_first_leads_total > 0 {
        ((answer_first_leads_ok as f32 / answer_first_leads_total as f32) * 15.0).round() as i32
    } else {
        0
    };

    let evidence_pts: i32 = match structured_evidence_count {
        5.. => 15,
        3..=4 => 11,
        1..=2 => 6,
        0 => 0,
    };

    let mut hierarchy_pts: i32 = 0;
    if analysis.headings_count.h1 <= 1 {
        hierarchy_pts += 3;
    }
    if !lints.iter().any(|l| l.code == "skipped_heading_level") {
        hierarchy_pts += 4;
    }
    if analysis.signal_ratio_pct >= 60 {
        hierarchy_pts += 3;
    }

    let penalty_hits = lints
        .iter()
        .filter(|l| l.code == "wall_of_text" || l.code == "boilerplate_bloat")
        .count() as i32;
    let penalty = (penalty_hits * 8).min(24);

    let score = (base_score + chunk_pts + lead_pts + evidence_pts + hierarchy_pts - penalty)
        .clamp(5, 100) as u8;

    let dense_sections = evaluated
        .iter()
        .filter(|s| s.chunk_fitness == ChunkFitness::Dense)
        .count();
    let summary = build_passage_summary(
        ideal_chunk_sections,
        evaluated_sections,
        answer_first_leads_ok,
        answer_first_leads_total,
        structured_evidence_count,
        dense_sections,
    );

    PassageReadiness {
        score,
        total_estimated_tokens,
        ideal_chunk_sections,
        evaluated_sections,
        question_headings,
        structured_evidence_count,
        answer_first_leads_ok,
        answer_first_leads_total,
        summary,
    }
}

fn build_passage_summary(
    ideal: usize,
    evaluated: usize,
    leads_ok: usize,
    leads_total: usize,
    evidence: u32,
    dense: usize,
) -> String {
    let evidence_label = if evidence == 1 {
        "structured evidence block"
    } else {
        "structured evidence blocks"
    };
    let mut parts = vec![format!("{ideal}/{evaluated} ideal passage chunks")];
    if leads_total > 0 {
        parts.push(format!("{leads_ok}/{leads_total} concise leads"));
    }
    parts.push(format!("{evidence} {evidence_label}"));
    if dense > 0 {
        let dense_label = if dense == 1 {
            "dense section over 280w"
        } else {
            "dense sections over 280w"
        };
        parts.push(format!("{dense} {dense_label}"));
    }
    format!("{}.", parts.join(", "))
}

// ---------------------------------------------------------------------------
// Part A.4: Readability stats
// ---------------------------------------------------------------------------

fn compute_readability_stats(analysis: &ContentAnalysis) -> ReadabilityStats {
    let total_paragraphs: u32 = analysis
        .sections
        .iter()
        .map(|s| s.elements.paragraphs)
        .sum();
    let avg_paragraph_words = if analysis.body_words == 0 {
        0.0
    } else {
        round_1(analysis.body_words as f32 / total_paragraphs.max(1) as f32)
    };

    let prose = analysis
        .sections
        .iter()
        .map(|s| s.preview_text.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(". ");

    let sentences = split_sentences(&prose);
    if sentences.is_empty() {
        return ReadabilityStats {
            flesch_reading_ease: 0.0,
            grade_label: "No prose".into(),
            sentence_count: 0,
            avg_sentence_words: 0.0,
            long_sentence_count: 0,
            avg_paragraph_words,
        };
    }

    let mut sentence_count: u32 = 0;
    let mut total_words: u32 = 0;
    let mut total_syllables: u32 = 0;
    let mut long_sentence_count: u32 = 0;

    for sentence in sentences {
        let words = extract_prose_words(&sentence);
        if words.is_empty() {
            continue;
        }
        let word_count = words.len() as u32;
        sentence_count += 1;
        total_words += word_count;
        if word_count > LONG_SENTENCE_WORD_THRESHOLD {
            long_sentence_count += 1;
        }
        for word in words {
            total_syllables += estimate_syllables(word);
        }
    }

    if sentence_count == 0 || total_words == 0 {
        return ReadabilityStats {
            flesch_reading_ease: 0.0,
            grade_label: "No prose".into(),
            sentence_count: 0,
            avg_sentence_words: 0.0,
            long_sentence_count: 0,
            avg_paragraph_words,
        };
    }

    let avg_sentence_words_raw = total_words as f32 / sentence_count as f32;
    let avg_syllables_per_word = total_syllables as f32 / total_words as f32;
    let flesch_raw = (206.835 - 1.015 * avg_sentence_words_raw - 84.6 * avg_syllables_per_word)
        .clamp(0.0, 100.0);
    let flesch_reading_ease = round_1(flesch_raw);
    let avg_sentence_words = round_1(avg_sentence_words_raw);

    let grade_label = if flesch_reading_ease >= 70.0 {
        "Easy / Plain"
    } else if flesch_reading_ease >= 50.0 {
        "Clear / Standard"
    } else if flesch_reading_ease >= 30.0 {
        "Technical / Dense"
    } else {
        "Academic / Heavy"
    }
    .to_owned();

    ReadabilityStats {
        flesch_reading_ease,
        grade_label,
        sentence_count,
        avg_sentence_words,
        long_sentence_count,
        avg_paragraph_words,
    }
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut idx = 0usize;

    while idx < len {
        let ch = chars[idx];
        match ch {
            '!' | '?' => {
                while idx + 1 < len && matches!(chars[idx + 1], '!' | '?') {
                    idx += 1;
                }
                push_sentence_if_valid(&mut sentences, &mut current);
            }
            '.' => {
                let prev = idx.checked_sub(1).map(|p| chars[p]);
                let next = chars.get(idx + 1).copied();

                let is_decimal = next.is_some_and(|c| c.is_ascii_digit())
                    || (prev.is_some_and(|c| c.is_ascii_digit())
                        && next.is_some_and(|c| !c.is_whitespace()));

                let is_abbrev = is_trailing_abbreviation(&current);

                if is_decimal || is_abbrev {
                    current.push(ch);
                } else {
                    while idx + 1 < len && chars[idx + 1] == '.' {
                        idx += 1;
                    }
                    push_sentence_if_valid(&mut sentences, &mut current);
                }
            }
            _ => current.push(ch),
        }
        idx += 1;
    }

    push_sentence_if_valid(&mut sentences, &mut current);
    sentences
}

fn is_trailing_abbreviation(buffer: &str) -> bool {
    let trimmed = buffer.trim_end();
    if trimmed.is_empty() {
        return false;
    }
    let last_token = trimmed
        .rsplit(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '"' | '\'' | '/'))
        .next()
        .unwrap_or("");
    let cleaned = last_token.trim_matches(|c: char| !c.is_alphabetic());
    if cleaned.is_empty() {
        return false;
    }
    if cleaned.chars().count() == 1 {
        return true;
    }
    // Dotted abbreviations like "e.g" or "U.S"
    if last_token.contains('.') {
        let parts_are_short = last_token
            .split('.')
            .filter(|p| !p.is_empty())
            .all(|p| p.chars().count() == 1 && p.chars().all(|c| c.is_alphabetic()));
        if parts_are_short {
            return true;
        }
    }
    let lower = cleaned.to_ascii_lowercase();
    ABBREVIATIONS.binary_search(&lower.as_str()).is_ok()
}

fn push_sentence_if_valid(out: &mut Vec<String>, current: &mut String) {
    let trimmed = current.trim();
    if !trimmed.is_empty() && trimmed.chars().any(|c| c.is_alphanumeric()) {
        out.push(trimmed.to_owned());
    }
    current.clear();
}

fn extract_prose_words(sentence: &str) -> Vec<&str> {
    sentence
        .split_whitespace()
        .map(|tok| tok.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|tok| !tok.is_empty() && tok.chars().any(|c| c.is_alphanumeric()))
        .collect()
}

fn estimate_syllables(word: &str) -> u32 {
    let mut letters = String::with_capacity(word.len());
    for ch in word.chars() {
        if let Some(mapped) = normalize_latin_letter(ch) {
            letters.push(mapped);
        }
    }
    if letters.is_empty() {
        return 1;
    }

    let bytes = letters.as_bytes();
    let mut syllables: u32 = 0;
    let mut in_vowel_group = false;

    for &b in bytes {
        let is_vowel = matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y');
        if is_vowel {
            if !in_vowel_group {
                syllables += 1;
                in_vowel_group = true;
            }
        } else {
            in_vowel_group = false;
        }
    }

    // Subtract trailing silent 'e' when syllables > 1, preserving consonant + "le" endings (e.g. "table").
    if syllables > 1 && bytes.last() == Some(&b'e') {
        let is_consonant_le = bytes.len() >= 3
            && bytes[bytes.len() - 2] == b'l'
            && !matches!(
                bytes[bytes.len() - 3],
                b'a' | b'e' | b'i' | b'o' | b'u' | b'y'
            );
        if !is_consonant_le {
            syllables -= 1;
        }
    }

    syllables.max(1)
}

fn normalize_latin_letter(ch: char) -> Option<char> {
    let lower = ch.to_lowercase().next()?;
    match lower {
        'a'..='z' => Some(lower),
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => Some('a'),
        'é' | 'è' | 'ê' | 'ë' => Some('e'),
        'í' | 'ì' | 'î' | 'ï' => Some('i'),
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => Some('o'),
        'ú' | 'ù' | 'û' | 'ü' => Some('u'),
        'ý' | 'ÿ' => Some('y'),
        'ñ' => Some('n'),
        'ç' => Some('c'),
        _ => None,
    }
}

fn round_1(val: f32) -> f32 {
    (val * 10.0).round() / 10.0
}

// ---------------------------------------------------------------------------
// Part A.5: Term frequency and structural alignment
// ---------------------------------------------------------------------------

struct TermCandidate {
    term: String,
    count: u32,
    score: u32,
    bigram_parts: Option<(String, String)>,
}

fn compute_term_alignment(
    analysis: &ContentAnalysis,
    page_title: Option<&str>,
    page_h1: Option<&str>,
) -> TermAlignment {
    let mut unigram_counts: HashMap<String, u32> = HashMap::new();
    let mut bigram_counts: HashMap<(String, String), u32> = HashMap::new();

    for sec in &analysis.sections {
        accumulate_terms(&sec.heading_text, &mut unigram_counts, &mut bigram_counts);
        accumulate_terms(&sec.preview_text, &mut unigram_counts, &mut bigram_counts);
    }

    let mut candidates: Vec<TermCandidate> = Vec::new();
    for (word, &count) in &unigram_counts {
        candidates.push(TermCandidate {
            term: word.clone(),
            count,
            score: count.saturating_mul(10),
            bigram_parts: None,
        });
    }
    for ((first, second), &count) in &bigram_counts {
        if count < 2 {
            continue;
        }
        candidates.push(TermCandidate {
            term: format!("{first} {second}"),
            count,
            score: count.saturating_mul(16),
            bigram_parts: Some((first.clone(), second.clone())),
        });
    }

    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| b.bigram_parts.is_some().cmp(&a.bigram_parts.is_some()))
            .then_with(|| a.term.cmp(&b.term))
    });

    let mut selected: Vec<TermCandidate> = Vec::with_capacity(MAX_TOP_TERMS);
    let mut absorbed_by_bigram: HashMap<String, u32> = HashMap::new();

    for cand in candidates {
        if selected.len() >= MAX_TOP_TERMS {
            break;
        }
        if cand.bigram_parts.is_none()
            && let Some(&bigram_cov) = absorbed_by_bigram.get(&cand.term)
            && bigram_cov.saturating_mul(10) >= cand.count.saturating_mul(7)
        {
            continue;
        }
        if let Some((ref first, ref second)) = cand.bigram_parts {
            let e1 = absorbed_by_bigram.entry(first.clone()).or_insert(0);
            *e1 = (*e1).max(cand.count);
            let e2 = absorbed_by_bigram.entry(second.clone()).or_insert(0);
            *e2 = (*e2).max(cand.count);
        }
        selected.push(cand);
    }

    let effective_h1 = page_h1
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            analysis
                .sections
                .iter()
                .find(|s| s.level == 1 && !s.heading_text.trim().is_empty())
                .map(|s| s.heading_text.as_str())
        });

    let lead_text = analysis
        .sections
        .iter()
        .find(|s| !s.preview_text.trim().is_empty())
        .map(|s| s.preview_text.as_str())
        .unwrap_or("");

    let title_raw_tokens = raw_ascii_tokens(page_title.unwrap_or(""));
    let h1_raw_tokens = raw_ascii_tokens(effective_h1.unwrap_or(""));
    let h2_raw_token_lists: Vec<Vec<String>> = analysis
        .sections
        .iter()
        .filter(|s| s.level == 2)
        .map(|s| raw_ascii_tokens(&s.heading_text))
        .collect();
    let lead_raw_tokens = raw_ascii_tokens(lead_text);

    let top_terms: Vec<TermSignal> = selected
        .into_iter()
        .map(|cand| {
            let in_title = tokens_contain_term(&title_raw_tokens, &cand.term);
            let in_h1 = tokens_contain_term(&h1_raw_tokens, &cand.term);
            let in_h2 = h2_raw_token_lists
                .iter()
                .any(|toks| tokens_contain_term(toks, &cand.term));
            let in_lead = tokens_contain_term(&lead_raw_tokens, &cand.term);
            TermSignal {
                term: cand.term,
                count: cand.count,
                in_title,
                in_h1,
                in_h2,
                in_lead,
            }
        })
        .collect();

    let title_valid = unique_valid_tokens(page_title.unwrap_or(""));
    let h1_valid = unique_valid_tokens(effective_h1.unwrap_or(""));
    let mut h2_valid: HashSet<String> = HashSet::new();
    for sec in analysis.sections.iter().filter(|s| s.level == 2) {
        h2_valid.extend(unique_valid_tokens(&sec.heading_text));
    }
    let lead_valid = unique_valid_tokens(lead_text);

    let title_h1_overlap_pct = overlap_pct(&title_valid, &h1_valid);
    let title_in_h2_pct = overlap_pct(&title_valid, &h2_valid);
    let title_in_lead_pct = overlap_pct(&title_valid, &lead_valid);

    TermAlignment {
        top_terms,
        title_h1_overlap_pct,
        title_in_h2_pct,
        title_in_lead_pct,
    }
}

fn accumulate_terms(
    text: &str,
    unigrams: &mut HashMap<String, u32>,
    bigrams: &mut HashMap<(String, String), u32>,
) {
    for clause in text.split(|c: char| {
        matches!(
            c,
            '.' | ','
                | '!'
                | '?'
                | ';'
                | ':'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '"'
                | '/'
                | '|'
                | '\n'
                | '\r'
        )
    }) {
        let mut prev_valid: Option<String> = None;
        for raw in clause.split(|c: char| !c.is_ascii_alphanumeric()) {
            if raw.is_empty() {
                continue;
            }
            let lower = raw.to_ascii_lowercase();
            if is_valid_term_token(&lower) {
                *unigrams.entry(lower.clone()).or_insert(0) += 1;
                if let Some(prev) = prev_valid.take()
                    && prev != lower
                {
                    *bigrams.entry((prev, lower.clone())).or_insert(0) += 1;
                }
                prev_valid = Some(lower);
            } else {
                prev_valid = None;
            }
        }
    }
}

fn is_valid_term_token(lower: &str) -> bool {
    lower.len() >= 3
        && !lower.bytes().all(|b| b.is_ascii_digit())
        && STOPWORDS.binary_search(&lower).is_err()
}

fn raw_ascii_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

fn unique_valid_tokens(text: &str) -> HashSet<String> {
    raw_ascii_tokens(text)
        .into_iter()
        .filter(|tok| is_valid_term_token(tok))
        .collect()
}

fn tokens_contain_term(tokens: &[String], term: &str) -> bool {
    match term.split_once(' ') {
        Some((first, second)) => tokens
            .windows(2)
            .any(|pair| pair[0] == first && pair[1] == second),
        None => tokens.iter().any(|t| t == term),
    }
}

fn overlap_pct(source: &HashSet<String>, target: &HashSet<String>) -> u8 {
    if source.is_empty() {
        return 0;
    }
    let matched = source.iter().filter(|tok| target.contains(*tok)).count();
    let total = source.len();
    let pct = (matched * 100 + total / 2) / total;
    pct.min(100) as u8
}

// ---------------------------------------------------------------------------
// Part B helpers: Section diffing
// ---------------------------------------------------------------------------

type SectionKey = (u8, String, usize);

fn index_heading_sections(sections: &[ContentSection]) -> Vec<(SectionKey, &ContentSection)> {
    let mut occ_counts: HashMap<(u8, String), usize> = HashMap::new();
    let mut indexed = Vec::new();
    for sec in sections {
        if sec.level < 1 {
            continue;
        }
        let norm = normalize_whitespace(&sec.heading_text).to_ascii_lowercase();
        let counter = occ_counts.entry((sec.level, norm.clone())).or_insert(0);
        let occ = *counter;
        *counter += 1;
        indexed.push(((sec.level, norm, occ), sec));
    }
    indexed
}

fn format_added_suffix(word_diff: i32, link_diff: i32) -> String {
    let words = format!("+{word_diff}w");
    if link_diff == 0 {
        words
    } else {
        format!("{words}, {}", format_signed_links(link_diff))
    }
}

fn format_removed_suffix(word_diff: i32, link_diff: i32) -> String {
    let words = format!("{word_diff}w");
    if link_diff == 0 {
        words
    } else {
        format!("{words}, {}", format_signed_links(link_diff))
    }
}

fn format_edited_suffix(word_diff: i32, link_diff: i32) -> String {
    match (word_diff, link_diff) {
        (0, 0) => "copy updated".to_owned(),
        (w, 0) => format_signed_words(w),
        (0, l) => format_signed_links(l),
        (w, l) => format!("{}, {}", format_signed_words(w), format_signed_links(l)),
    }
}

fn format_signed_words(diff: i32) -> String {
    if diff > 0 {
        format!("+{diff}w")
    } else {
        format!("{diff}w")
    }
}

fn format_signed_links(diff: i32) -> String {
    let unit = if diff.abs() == 1 {
        "int link"
    } else {
        "int links"
    };
    if diff > 0 {
        format!("+{diff} {unit}")
    } else {
        format!("{diff} {unit}")
    }
}

// ---------------------------------------------------------------------------
// Shared formatting & conversion helpers
// ---------------------------------------------------------------------------

fn normalize_whitespace(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn display_heading(raw: &str) -> String {
    let cleaned = normalize_whitespace(raw);
    if cleaned.is_empty() {
        "(untitled)".to_owned()
    } else {
        cleaned
    }
}

fn section_label(sec: &ContentSection) -> String {
    let cleaned = normalize_whitespace(&sec.heading_text);
    if !cleaned.is_empty() {
        cleaned
    } else if sec.level == 0 {
        "Intro".to_owned()
    } else {
        "(untitled)".to_owned()
    }
}

fn saturating_i32_from_u32(val: u32) -> i32 {
    i32::try_from(val).unwrap_or(i32::MAX)
}

fn saturating_i32_from_usize(val: usize) -> i32 {
    i32::try_from(val).unwrap_or(i32::MAX)
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use crate::content_types::{
        ChromeHeading, ContentBoundaryKind, HeadingCountBreakdown, SectionElements, SectionLink,
    };

    use super::*;

    fn make_section(order: usize, level: u8, heading: &str, words: u32) -> ContentSection {
        let chunk_fitness = if words == 0 {
            ChunkFitness::Empty
        } else if words < 120 {
            ChunkFitness::Compact
        } else if words <= 280 {
            ChunkFitness::Ideal
        } else {
            ChunkFitness::Dense
        };
        ContentSection {
            order,
            level,
            parent_order: None,
            heading_text: heading.to_owned(),
            is_question_heading: heading.trim().ends_with('?'),
            word_count: words,
            estimated_tokens: (words * 4) / 3,
            lead_paragraph_words: words.min(45),
            preview_text: String::new(),
            elements: SectionElements {
                paragraphs: if words > 0 { 2 } else { 0 },
                ..SectionElements::default()
            },
            links: Vec::new(),
            internal_link_count: 0,
            external_link_count: 0,
            section_sha256: format!("sha-{order}-{level}-{words}"),
            chunk_fitness,
        }
    }

    fn internal_link(url: &str, anchor: &str) -> SectionLink {
        SectionLink {
            target_url: url.to_owned(),
            anchor_text: anchor.to_owned(),
            is_internal: true,
            ..SectionLink::default()
        }
    }

    #[test]
    fn static_lookup_tables_are_strictly_sorted() {
        for pair in STOPWORDS.windows(2) {
            assert!(
                pair[0] < pair[1],
                "STOPWORDS must be strictly sorted: {} >= {}",
                pair[0],
                pair[1]
            );
        }
        for pair in ABBREVIATIONS.windows(2) {
            assert!(
                pair[0] < pair[1],
                "ABBREVIATIONS must be strictly sorted: {} >= {}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn structural_and_hygiene_lints_cover_all_rules_and_sort_by_severity() {
        let mut h1_a = make_section(1, 1, "Main Guide", 80);
        h1_a.lead_paragraph_words = 95;
        h1_a.links.push(internal_link(
            "https://Example.Test/pricing/",
            "pricing tiers",
        ));
        h1_a.internal_link_count = 1;

        let mut h1_b = make_section(2, 1, "Second H1", 60);
        h1_b.lead_paragraph_words = 102;
        h1_b.links.push(internal_link(
            "https://example.test/pricing#plans",
            "compare plans",
        ));
        h1_b.internal_link_count = 1;

        // Skipped level H1 -> H4? Wait: test H2 -> H4 explicitly.
        let mut h2_wall = make_section(3, 2, "Deep Architecture Notes", 420);
        h2_wall.parent_order = Some(1);
        h2_wall.elements = SectionElements {
            paragraphs: 4,
            ..SectionElements::default()
        };
        h2_wall.internal_link_count = 0;

        // Skipped level: H2 -> H4
        let mut h4_skip = make_section(4, 4, "Hidden Subtopic", 50);
        h4_skip.parent_order = Some(1); // intentionally not child of h2_wall

        // Empty H2 with no immediate child heading
        let h2_empty = make_section(5, 2, "Placeholder Section", 0);

        // Empty container H2 WITH immediate H3 child (should NOT emit empty_section)
        let h2_container = make_section(6, 2, "Container Heading", 0);
        let mut h3_child = make_section(7, 3, "Child Details", 150);
        h3_child.parent_order = Some(6);

        // Empty heading text
        let h3_blank = make_section(8, 3, "   ", 40);

        let mut analysis = ContentAnalysis {
            url: "https://example.test/guide".into(),
            boundary_kind: ContentBoundaryKind::MainLandmark,
            total_words: 2000,
            body_words: 650,
            chrome_words: 1350,
            signal_ratio_pct: 32,
            headings_count: HeadingCountBreakdown {
                total: 8,
                h1: 2,
                h2: 3,
                h3: 2,
                h4: 1,
                h5: 0,
                h6: 0,
            },
            sections: vec![
                h1_a,
                h1_b,
                h2_wall,
                h4_skip,
                h2_empty,
                h2_container,
                h3_child,
                h3_blank,
            ],
            chrome_headings: vec![ChromeHeading {
                tag: "h3".into(),
                text: "Newsletter".into(),
                landmark: "footer".into(),
            }],
            ..ContentAnalysis::default()
        };

        enrich_content_signals(&mut analysis, Some("Main Guide"), Some("Main Guide"));

        let codes: Vec<&str> = analysis.lints.iter().map(|l| l.code.as_str()).collect();
        assert!(codes.contains(&"multiple_h1"), "codes={codes:?}");
        assert!(codes.contains(&"skipped_heading_level"), "codes={codes:?}");
        assert!(codes.contains(&"empty_heading"), "codes={codes:?}");
        assert!(
            codes.contains(&"chrome_polluted_heading"),
            "codes={codes:?}"
        );
        assert!(codes.contains(&"empty_section"), "codes={codes:?}");
        assert!(codes.contains(&"wall_of_text"), "codes={codes:?}");
        assert!(codes.contains(&"boilerplate_bloat"), "codes={codes:?}");
        assert!(codes.contains(&"link_starved_section"), "codes={codes:?}");
        assert!(
            codes.contains(&"duplicate_target_anchors"),
            "codes={codes:?}"
        );
        assert!(codes.contains(&"long_lead_paragraph"), "codes={codes:?}");

        // Verify skipped level headline and section_order
        let skipped = analysis
            .lints
            .iter()
            .find(|l| l.code == "skipped_heading_level")
            .expect("skipped lint");
        assert_eq!(skipped.section_order, Some(4));
        assert_eq!(skipped.headline, "Skipped heading level (H2 -> H4)");

        // Verify container H2 (order 6) was NOT flagged as empty_section, while order 5 was
        let empty_orders: Vec<Option<usize>> = analysis
            .lints
            .iter()
            .filter(|l| l.code == "empty_section")
            .map(|l| l.section_order)
            .collect();
        assert_eq!(empty_orders, vec![Some(5)]);

        // Verify chrome heading detail format
        let chrome = analysis
            .lints
            .iter()
            .find(|l| l.code == "chrome_polluted_heading")
            .expect("chrome lint");
        assert!(chrome.detail.contains("<h3> \"Newsletter\" in <footer>"));

        // Verify boilerplate bloat percentage
        let bloat = analysis
            .lints
            .iter()
            .find(|l| l.code == "boilerplate_bloat")
            .expect("bloat lint");
        assert_eq!(bloat.headline, "Boilerplate bloat (68% chrome)");

        // Verify duplicate link target normalization and anchor preservation
        assert_eq!(analysis.duplicate_link_targets.len(), 1);
        assert_eq!(
            analysis.duplicate_link_targets[0].target_url,
            "https://example.test/pricing"
        );
        assert_eq!(analysis.duplicate_link_targets[0].occurrences, 2);
        assert_eq!(
            analysis.duplicate_link_targets[0].anchors,
            vec!["pricing tiers".to_owned(), "compare plans".to_owned()]
        );

        // Verify strict sorting: Critical -> Warning -> Info, then section_order
        for pair in analysis.lints.windows(2) {
            let k0 = (severity_rank(pair[0].severity), pair[0].section_order);
            let k1 = (severity_rank(pair[1].severity), pair[1].section_order);
            assert!(k0 <= k1, "lints not sorted: {:?} > {:?}", pair[0], pair[1]);
        }
    }

    #[test]
    fn missing_h1_lint_triggers_when_body_has_at_least_30_words() {
        let mut analysis = ContentAnalysis {
            total_words: 120,
            body_words: 90,
            chrome_words: 30,
            signal_ratio_pct: 75,
            headings_count: HeadingCountBreakdown {
                total: 1,
                h1: 0,
                h2: 1,
                ..HeadingCountBreakdown::default()
            },
            sections: vec![make_section(1, 2, "Overview", 90)],
            ..ContentAnalysis::default()
        };

        enrich_content_signals(&mut analysis, None, None);
        assert!(analysis.lints.iter().any(|l| l.code == "missing_h1"));
    }

    #[test]
    fn passage_readiness_distinguishes_ideal_dense_and_empty_pages() {
        // 1. Empty page (no heading sections with words)
        let mut empty = ContentAnalysis {
            sections: vec![make_section(1, 2, "Empty Container", 0)],
            ..ContentAnalysis::default()
        };
        enrich_content_signals(&mut empty, None, None);
        assert_eq!(empty.passage.score, 0);
        assert_eq!(empty.passage.evaluated_sections, 0);
        assert_eq!(
            empty.passage.summary,
            "No heading sections found for passage extraction."
        );

        // 2. Ideal structured page
        let mut s1 = make_section(1, 1, "Object Storage Guide", 180);
        s1.lead_paragraph_words = 42;
        s1.elements.lists = 2;
        let mut s2 = make_section(2, 2, "How Does Replication Work?", 210);
        s2.parent_order = Some(1);
        s2.lead_paragraph_words = 48;
        s2.elements.tables = 2;
        s2.elements.code_blocks = 1;

        let mut ideal = ContentAnalysis {
            total_words: 450,
            body_words: 390,
            chrome_words: 60,
            signal_ratio_pct: 87,
            headings_count: HeadingCountBreakdown {
                total: 2,
                h1: 1,
                h2: 1,
                ..HeadingCountBreakdown::default()
            },
            sections: vec![s1, s2],
            ..ContentAnalysis::default()
        };
        enrich_content_signals(&mut ideal, Some("Object Storage Guide"), None);
        assert!(
            ideal.passage.score >= 90,
            "ideal score={}",
            ideal.passage.score
        );
        assert_eq!(ideal.passage.ideal_chunk_sections, 2);
        assert_eq!(ideal.passage.evaluated_sections, 2);
        assert_eq!(ideal.passage.question_headings, 1);
        assert_eq!(ideal.passage.structured_evidence_count, 5);
        assert_eq!(ideal.passage.answer_first_leads_ok, 2);
        assert_eq!(ideal.passage.answer_first_leads_total, 2);
        assert!(!ideal.passage.summary.contains('\u{2014}'));

        // 3. Dense wall-of-text page with boilerplate bloat
        let mut d1 = make_section(1, 1, "Long Essay", 480);
        d1.lead_paragraph_words = 120;
        let mut d2 = make_section(2, 2, "More Prose", 510);
        d2.parent_order = Some(1);
        d2.lead_paragraph_words = 110;

        let mut dense = ContentAnalysis {
            total_words: 3200,
            body_words: 990,
            chrome_words: 2210,
            signal_ratio_pct: 31,
            headings_count: HeadingCountBreakdown {
                total: 2,
                h1: 1,
                h2: 1,
                ..HeadingCountBreakdown::default()
            },
            sections: vec![d1, d2],
            ..ContentAnalysis::default()
        };
        enrich_content_signals(&mut dense, None, None);
        assert!(
            dense.passage.score < 35,
            "dense score={}",
            dense.passage.score
        );
        assert!(
            ideal.passage.score > dense.passage.score + 50,
            "expected clear separation: ideal={} dense={}",
            ideal.passage.score,
            dense.passage.score
        );
    }

    #[test]
    fn readability_scores_plain_prose_higher_than_academic_prose_and_counts_long_sentences() {
        let mut plain_sec = make_section(1, 1, "Quick Tips", 60);
        plain_sec.preview_text = "Run fast on dry trails. Pack light gear and clean water. \
            Check the map at each fork. Rest when your legs feel tight."
            .into();
        plain_sec.elements.paragraphs = 2;
        let mut plain = ContentAnalysis {
            body_words: 60,
            sections: vec![plain_sec],
            ..ContentAnalysis::default()
        };
        enrich_content_signals(&mut plain, None, None);

        let mut academic_sec = make_section(1, 1, "Methodology", 120);
        academic_sec.preview_text =
            "The epistemological operationalization of multidimensional infrastructural \
            heterogeneity necessitates comprehensive methodological reconceptualization across \
            interdisciplinary organizational hierarchies to systematically evaluate longitudinal \
            reproducibility and quantitative generalizability in decentralized computational \
            environments under unpredictable macroeconomic volatility. \
            Furthermore, contemporaneous meta-analytical investigations demonstrate substantial \
            interoperability complications."
                .into();
        academic_sec.elements.paragraphs = 2;
        let mut academic = ContentAnalysis {
            body_words: 120,
            sections: vec![academic_sec],
            ..ContentAnalysis::default()
        };
        enrich_content_signals(&mut academic, None, None);

        assert_eq!(plain.readability.sentence_count, 4);
        assert_eq!(plain.readability.long_sentence_count, 0);
        assert_eq!(plain.readability.grade_label, "Easy / Plain");
        assert!(plain.readability.flesch_reading_ease >= 70.0);
        assert!((plain.readability.avg_paragraph_words - 30.0).abs() < 0.1);

        assert_eq!(academic.readability.sentence_count, 2);
        assert_eq!(academic.readability.long_sentence_count, 1);
        assert!(
            plain.readability.flesch_reading_ease > academic.readability.flesch_reading_ease + 40.0,
            "plain={} academic={}",
            plain.readability.flesch_reading_ease,
            academic.readability.flesch_reading_ease
        );
        assert_eq!(academic.readability.grade_label, "Academic / Heavy");

        // Verify abbreviations and decimals do not inflate sentence count
        let mut abbrev_sec = make_section(1, 1, "Specs", 20);
        abbrev_sec.preview_text =
            "Dr. Smith tested 4.5mm lugs vs. standard treads, e.g. Vibram soles.".into();
        let mut abbrev = ContentAnalysis {
            body_words: 20,
            sections: vec![abbrev_sec],
            ..ContentAnalysis::default()
        };
        enrich_content_signals(&mut abbrev, None, None);
        assert_eq!(abbrev.readability.sentence_count, 1);
    }

    #[test]
    fn terms_extract_bigrams_filter_stopwords_and_compute_title_alignment() {
        let mut s1 = make_section(1, 1, "Trail Runner Waterproof Shoe Review", 120);
        s1.preview_text = "The Trail Runner pairs waterproof protection with durable Vibram \
            outsole grip. Every trail runner needs reliable waterproof shoes on wet rock."
            .into();
        let mut s2 = make_section(2, 2, "Waterproof Membrane and Outsole Grip", 140);
        s2.preview_text = "Our trail runner test measured waterproof drainage and outsole \
            traction across muddy mountain switchbacks."
            .into();

        let mut analysis = ContentAnalysis {
            body_words: 260,
            sections: vec![s1, s2],
            ..ContentAnalysis::default()
        };

        enrich_content_signals(
            &mut analysis,
            Some("Trail Runner Waterproof Shoe Guide"),
            Some("Trail Runner Waterproof Shoe Review"),
        );

        let term_names: Vec<&str> = analysis
            .terms
            .top_terms
            .iter()
            .map(|t| t.term.as_str())
            .collect();
        assert!(
            term_names.contains(&"trail runner"),
            "expected bigram 'trail runner' in {term_names:?}"
        );
        assert!(
            term_names.contains(&"waterproof"),
            "expected 'waterproof' in {term_names:?}"
        );
        assert!(
            !term_names.contains(&"the") && !term_names.contains(&"with"),
            "stopwords leaked into {term_names:?}"
        );
        // Redundant unigrams fully absorbed by "trail runner" should be suppressed
        assert!(
            !term_names.contains(&"trail") && !term_names.contains(&"runner"),
            "absorbed unigrams should be suppressed: {term_names:?}"
        );

        let tr = analysis
            .terms
            .top_terms
            .iter()
            .find(|t| t.term == "trail runner")
            .expect("trail runner signal");
        assert!(tr.in_title);
        assert!(tr.in_h1);
        assert!(!tr.in_h2);
        assert!(tr.in_lead);

        // Title valid tokens: {"trail", "runner", "waterproof", "shoe", "guide"} (5 tokens)
        // H1 matches 4/5 = 80% ("trail", "runner", "waterproof", "shoe")
        // H2 matches 1/5 = 20% ("waterproof")
        // Lead matches 3/5 = 60% ("trail", "runner", "waterproof")
        assert_eq!(analysis.terms.title_h1_overlap_pct, 80);
        assert_eq!(analysis.terms.title_in_h2_pct, 20);
        assert_eq!(analysis.terms.title_in_lead_pct, 60);
    }

    #[test]
    fn diff_content_sections_tracks_added_edited_removed_and_duplicate_headings() {
        let mut old_intro = make_section(0, 0, "", 40);
        old_intro.section_sha256 = "intro-v1".into();

        let mut old_setup = make_section(1, 2, "Docker Compose Setup", 120);
        old_setup.internal_link_count = 1;
        old_setup.section_sha256 = "setup-v1".into();

        let mut old_faq_1 = make_section(2, 3, "FAQ", 50);
        old_faq_1.section_sha256 = "faq-1-same".into();

        let mut old_faq_2 = make_section(3, 3, "FAQ", 70);
        old_faq_2.section_sha256 = "faq-2-v1".into();

        let mut old_legacy = make_section(4, 3, "Legacy v1 Config", 90);
        old_legacy.internal_link_count = 0;
        old_legacy.section_sha256 = "legacy-v1".into();

        let mut new_setup = make_section(1, 2, "Docker Compose Setup", 162);
        new_setup.internal_link_count = 2;
        new_setup.section_sha256 = "setup-v2".into();

        let mut new_bench = make_section(2, 2, "Benchmarks vs MinIO", 185);
        new_bench.internal_link_count = 2;
        new_bench.section_sha256 = "bench-v1".into();

        let mut new_faq_1 = make_section(3, 3, "  faq  ", 50);
        new_faq_1.section_sha256 = "faq-1-same".into();

        let mut new_faq_2 = make_section(4, 3, "FAQ", 70);
        new_faq_2.section_sha256 = "faq-2-v2-copy-tweak".into();

        let diffs = diff_content_sections(
            &[old_intro, old_setup, old_faq_1, old_faq_2, old_legacy],
            &[new_setup, new_bench, new_faq_1, new_faq_2],
        );

        assert_eq!(diffs.len(), 4, "diffs={diffs:?}");

        // Ordered strictly: Added, then Edited, then Removed
        assert_eq!(diffs[0].kind, SectionDiffKind::Added);
        assert_eq!(diffs[0].heading_text, "Benchmarks vs MinIO");
        assert_eq!(diffs[0].word_diff, 185);
        assert_eq!(diffs[0].internal_link_diff, 2);
        assert_eq!(
            diffs[0].summary,
            "+ Added H2 \"Benchmarks vs MinIO\" (+185w, +2 int links)"
        );

        assert_eq!(diffs[1].kind, SectionDiffKind::Edited);
        assert_eq!(diffs[1].heading_text, "Docker Compose Setup");
        assert_eq!(diffs[1].word_diff, 42);
        assert_eq!(diffs[1].internal_link_diff, 1);
        assert_eq!(
            diffs[1].summary,
            "~ Edited H2 \"Docker Compose Setup\" (+42w, +1 int link)"
        );

        // Second "FAQ" edited with 0 word/link diff -> copy updated; first "FAQ" unchanged
        assert_eq!(diffs[2].kind, SectionDiffKind::Edited);
        assert_eq!(diffs[2].heading_text, "FAQ");
        assert_eq!(diffs[2].word_diff, 0);
        assert_eq!(diffs[2].internal_link_diff, 0);
        assert_eq!(diffs[2].summary, "~ Edited H3 \"FAQ\" (copy updated)");

        assert_eq!(diffs[3].kind, SectionDiffKind::Removed);
        assert_eq!(diffs[3].heading_text, "Legacy v1 Config");
        assert_eq!(diffs[3].word_diff, -90);
        assert_eq!(diffs[3].internal_link_diff, 0);
        assert_eq!(diffs[3].summary, "- Removed H3 \"Legacy v1 Config\" (-90w)");
    }

    #[test]
    fn lint_caps_exemptions_and_duplicate_link_rules_behave_deterministically() {
        let mut sections = Vec::new();
        let mut h1 = make_section(1, 1, "Guide", 80);
        h1.lead_paragraph_words = 100; // Only 1 long lead -> must NOT trigger long_lead_paragraph

        // Add 12 distinct internal URLs linked 3 times with identical anchor (tests cap=10 and no conflicting-anchor lint)
        for idx in 0..12 {
            let url = format!("https://example.test/doc-{idx:02}");
            for _ in 0..(3 + (idx % 3)) {
                h1.links.push(internal_link(&url, "read docs"));
            }
        }
        // External link repeated 5 times with different anchors must be ignored
        for anchor in ["ext a", "ext b", "ext c", "ext d", "ext e"] {
            h1.links.push(SectionLink {
                target_url: "https://other.example/page".into(),
                anchor_text: anchor.into(),
                is_internal: false,
                ..SectionLink::default()
            });
        }
        h1.internal_link_count = h1.links.iter().filter(|l| l.is_internal).count();
        sections.push(h1);

        // 4 skipped-level jumps (H1->H3, then H2->H4 x3) to test cap at 3
        sections.push(make_section(2, 3, "Jump 1", 50));
        sections.push(make_section(3, 2, "Back to H2", 50));
        sections.push(make_section(4, 4, "Jump 2", 50));
        sections.push(make_section(5, 2, "Back to H2 again", 50));
        sections.push(make_section(6, 4, "Jump 3", 50));
        sections.push(make_section(7, 2, "Back to H2 third", 50));
        sections.push(make_section(8, 4, "Jump 4", 50));

        // 4 empty H2 sections -> capped at 3
        for idx in 0..4 {
            sections.push(make_section(9 + idx, 2, &format!("Empty {idx}"), 0));
        }

        // 4 walls of text + link-starved H2s -> each capped at 3
        for idx in 0..4 {
            let mut s = make_section(20 + idx, 2, &format!("Wall {idx}"), 400);
            s.internal_link_count = 0;
            sections.push(s);
        }

        // 400w section WITH a table -> NOT a wall of text
        let mut with_table = make_section(30, 2, "Structured Spec", 400);
        with_table.elements.tables = 1;
        with_table.internal_link_count = 1;
        sections.push(with_table);

        // 400w section WITH a child subheading -> NOT a wall of text
        let mut with_child = make_section(31, 2, "Parent Spec", 400);
        with_child.internal_link_count = 1;
        let mut child = make_section(32, 3, "Child Spec", 90);
        child.parent_order = Some(31);
        sections.push(with_child);
        sections.push(child);

        let mut analysis = ContentAnalysis {
            total_words: 2800,
            body_words: 2500,
            chrome_words: 300,
            signal_ratio_pct: 89,
            headings_count: HeadingCountBreakdown {
                total: sections.len() as u32,
                h1: 1,
                h2: 12,
                h3: 2,
                h4: 3,
                ..HeadingCountBreakdown::default()
            },
            sections,
            ..ContentAnalysis::default()
        };

        enrich_content_signals(&mut analysis, None, None);

        let count_code = |code: &str| analysis.lints.iter().filter(|l| l.code == code).count();
        assert_eq!(count_code("skipped_heading_level"), 3);
        assert_eq!(count_code("empty_section"), 3);
        assert_eq!(count_code("wall_of_text"), 3);
        assert_eq!(count_code("link_starved_section"), 3);
        assert_eq!(count_code("long_lead_paragraph"), 0);
        assert_eq!(count_code("duplicate_target_anchors"), 0);

        // Ensure neither exempt 400w section was flagged as wall_of_text
        assert!(
            analysis
                .lints
                .iter()
                .filter(|l| l.code == "wall_of_text")
                .all(|l| l.section_order != Some(30) && l.section_order != Some(31))
        );

        // Duplicate link targets capped at 10, sorted descending, external link excluded
        assert_eq!(analysis.duplicate_link_targets.len(), 10);
        assert!(
            analysis
                .duplicate_link_targets
                .iter()
                .all(|d| !d.target_url.contains("other.example"))
        );
        for pair in analysis.duplicate_link_targets.windows(2) {
            assert!(pair[0].occurrences >= pair[1].occurrences);
        }
    }

    #[test]
    fn readability_handles_empty_prose_cleanly() {
        let mut analysis = ContentAnalysis::default();
        enrich_content_signals(&mut analysis, None, None);
        assert_eq!(analysis.readability.sentence_count, 0);
        assert_eq!(analysis.readability.flesch_reading_ease, 0.0);
        assert_eq!(analysis.readability.grade_label, "No prose");
        assert_eq!(analysis.readability.avg_sentence_words, 0.0);
        assert_eq!(analysis.readability.avg_paragraph_words, 0.0);
        assert!(analysis.terms.top_terms.is_empty());
        assert_eq!(analysis.terms.title_h1_overlap_pct, 0);
    }
}
