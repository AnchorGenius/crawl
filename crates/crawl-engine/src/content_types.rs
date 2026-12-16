use serde::{Deserialize, Serialize};

/// How the deterministic DOM parser isolated the primary editorial container on the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContentBoundaryKind {
    MainLandmark,
    ArticleLandmark,
    RoleMain,
    DensityFallback,
    #[default]
    BodyFallback,
}

impl ContentBoundaryKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::MainLandmark => "<main> landmark",
            Self::ArticleLandmark => "<article> landmark",
            Self::RoleMain => "role=\"main\"",
            Self::DensityFallback => "text-density container",
            Self::BodyFallback => "<body> fallback",
        }
    }
}

/// Counts of headings inside the main content boundary by tag level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadingCountBreakdown {
    pub total: u32,
    pub h1: u32,
    pub h2: u32,
    pub h3: u32,
    pub h4: u32,
    pub h5: u32,
    pub h6: u32,
}

/// One link owned by a specific content section with surrounding anchor context.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionLink {
    pub target_url: String,
    pub anchor_text: String,
    pub context_snippet: String,
    pub rel: String,
    pub is_internal: bool,
    pub nofollow: bool,
    pub sponsored: bool,
    pub ugc: bool,
    pub new_tab: bool,
}

/// Structured evidence elements extracted inside one heading section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionElements {
    pub paragraphs: u32,
    pub lists: u32,
    pub list_items: u32,
    pub tables: u32,
    pub code_blocks: u32,
    pub blockquotes: u32,
    pub images: u32,
    pub images_missing_alt: u32,
}

impl SectionElements {
    pub const fn structured_evidence_count(self) -> u32 {
        self.lists + self.tables + self.code_blocks + self.blockquotes
    }
}

/// Deterministic passage chunking fitness for AI search / RAG extraction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChunkFitness {
    /// 120..=280 words (roughly 160..=380 tokens): self-contained passage sweet spot.
    Ideal,
    /// Non-empty, under 120 words.
    Compact,
    /// Over 280 words; consider subheadings or structured breaks.
    Dense,
    /// 0 body words under this heading.
    #[default]
    Empty,
}

impl ChunkFitness {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ideal => "Ideal passage",
            Self::Compact => "Compact",
            Self::Dense => "Dense blob",
            Self::Empty => "Empty",
        }
    }
}

/// One ordered heading section inside the page's editorial content tree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentSection {
    /// 0 for an optional intro block before the first heading; 1-based for heading sections.
    pub order: usize,
    /// 0 for intro lead before first heading; 1..=6 for h1..h6.
    pub level: u8,
    /// Document `order` of the logical parent heading in the outline hierarchy.
    pub parent_order: Option<usize>,
    pub heading_text: String,
    pub is_question_heading: bool,
    pub word_count: u32,
    pub estimated_tokens: u32,
    /// Word count of the opening paragraph directly beneath this heading.
    pub lead_paragraph_words: u32,
    /// Clean readable text preview (whitespace normalized, truncated to ~1200 chars).
    pub preview_text: String,
    pub elements: SectionElements,
    pub links: Vec<SectionLink>,
    pub internal_link_count: usize,
    pub external_link_count: usize,
    /// Deterministic SHA-256 of `(level, normalized heading, normalized body text)`.
    pub section_sha256: String,
    pub chunk_fitness: ChunkFitness,
}

/// Heading tag accidentally placed inside boilerplate chrome (`<nav>`, `<footer>`, `<aside>`, `<header>`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChromeHeading {
    pub tag: String,
    pub text: String,
    pub landmark: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContentLintSeverity {
    Critical,
    Warning,
    #[default]
    Info,
}

/// One deterministic structural, pacing, link-distribution, or passage lint finding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentLint {
    pub code: String,
    pub severity: ContentLintSeverity,
    pub section_order: Option<usize>,
    pub headline: String,
    pub detail: String,
}

/// Deterministic AI Search & Passage Readiness evaluation across the page's sections.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassageReadiness {
    pub score: u8,
    pub total_estimated_tokens: u32,
    pub ideal_chunk_sections: usize,
    pub evaluated_sections: usize,
    pub question_headings: usize,
    pub structured_evidence_count: u32,
    pub answer_first_leads_ok: usize,
    pub answer_first_leads_total: usize,
    pub summary: String,
}

/// Pure-math readability & sentence pacing metrics over main editorial prose.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReadabilityStats {
    pub flesch_reading_ease: f32,
    pub grade_label: String,
    pub sentence_count: u32,
    pub avg_sentence_words: f32,
    pub long_sentence_count: u32,
    pub avg_paragraph_words: f32,
}

/// One high-frequency topical unigram or bigram with structural placement checks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSignal {
    pub term: String,
    pub count: u32,
    pub in_title: bool,
    pub in_h1: bool,
    pub in_h2: bool,
    pub in_lead: bool,
}

/// Stopword-filtered term frequency and `<title>` / `<h1>` outline alignment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermAlignment {
    pub top_terms: Vec<TermSignal>,
    pub title_h1_overlap_pct: u8,
    pub title_in_h2_pct: u8,
    pub title_in_lead_pct: u8,
}

/// Target URL linked multiple times within editorial body copy (with conflicting or repeated anchors).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateLinkTarget {
    pub target_url: String,
    pub occurrences: usize,
    pub anchors: Vec<String>,
}

/// One `<img>` element found without usable `alt` text (missing or whitespace-only).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingAltImage {
    pub src: String,
    pub section_heading: Option<String>,
    pub in_chrome: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Master deterministic content structure report for one crawled page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ContentAnalysis {
    pub url: String,
    pub boundary_kind: ContentBoundaryKind,
    pub total_words: u32,
    pub body_words: u32,
    pub chrome_words: u32,
    pub signal_ratio_pct: u8,
    pub headings_count: HeadingCountBreakdown,
    pub sections: Vec<ContentSection>,
    pub chrome_headings: Vec<ChromeHeading>,
    #[serde(default)]
    pub missing_alt_images: Vec<MissingAltImage>,
    pub lints: Vec<ContentLint>,
    pub passage: PassageReadiness,
    pub readability: ReadabilityStats,
    pub terms: TermAlignment,
    pub duplicate_link_targets: Vec<DuplicateLinkTarget>,
    pub has_source_html: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectionDiffKind {
    Added,
    Removed,
    Edited,
}

/// Deterministic section-level diff between two stored crawl snapshots of the same URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionDiff {
    pub kind: SectionDiffKind,
    pub level: u8,
    pub heading_text: String,
    pub word_diff: i32,
    pub internal_link_diff: i32,
    pub summary: String,
}

/// One consensus heading shared across pages of a URL template (e.g. >= 70% of `/software/*`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateSectionConsensus {
    pub normalized_heading: String,
    pub display_heading: String,
    pub level: u8,
    pub present_pages: usize,
    pub total_pages: usize,
    pub coverage_pct: u8,
    pub avg_words: u32,
}

/// Page within a template missing expected consensus headings or trailing template content density.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplatePageOutlier {
    pub page_id: i64,
    pub url: String,
    pub body_words: u32,
    pub signal_ratio_pct: u8,
    pub missing_headings: Vec<String>,
}

/// Cross-page deterministic content blueprint for all analyzed pages in a URL template.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TemplateContentBlueprint {
    pub template_id: String,
    pub analyzed_pages: usize,
    pub median_body_words: u32,
    pub median_signal_ratio_pct: u8,
    pub median_flesch: f32,
    pub consensus_headings: Vec<TemplateSectionConsensus>,
    pub outliers: Vec<TemplatePageOutlier>,
}

impl ContentAnalysis {
    /// Deterministic populated sample useful for UI layout tests and headless visual snapshots.
    pub fn demo_sample(url: &str) -> Self {
        Self {
            url: url.to_owned(),
            boundary_kind: ContentBoundaryKind::MainLandmark,
            total_words: 980,
            body_words: 790,
            chrome_words: 190,
            signal_ratio_pct: 81,
            headings_count: HeadingCountBreakdown {
                total: 5,
                h1: 1,
                h2: 3,
                h3: 1,
                h4: 0,
                h5: 0,
                h6: 0,
            },
            sections: vec![
                ContentSection {
                    order: 1,
                    level: 1,
                    parent_order: None,
                    heading_text: "Trail Runner v4 Waterproof Shoe".into(),
                    is_question_heading: false,
                    word_count: 95,
                    estimated_tokens: 128,
                    lead_paragraph_words: 42,
                    preview_text: "Built for wet alpine singletrack, Trail Runner v4 pairs a breathable Gore-Tex membrane with 4.5mm Vibram lugs.".into(),
                    elements: SectionElements {
                        paragraphs: 2,
                        images: 1,
                        ..SectionElements::default()
                    },
                    links: vec![SectionLink {
                        target_url: "https://example-shop.test/guides/running-shoes-flat-feet".into(),
                        anchor_text: "flat-feet trail guide".into(),
                        context_snippet: "Compare arch stability in our flat-feet trail guide before picking a drop.".into(),
                        rel: String::new(),
                        is_internal: true,
                        nofollow: false,
                        sponsored: false,
                        ugc: false,
                        new_tab: false,
                    }],
                    internal_link_count: 1,
                    external_link_count: 0,
                    section_sha256: "a1b2c3d4e5f601".into(),
                    chunk_fitness: ChunkFitness::Compact,
                },
                ContentSection {
                    order: 2,
                    level: 2,
                    parent_order: Some(1),
                    heading_text: "How Does the Waterproof Membrane Perform?".into(),
                    is_question_heading: true,
                    word_count: 215,
                    estimated_tokens: 288,
                    lead_paragraph_words: 48,
                    preview_text: "In 40km of wet creek crossings, the bonded liner kept socks dry without trapping heat above 14C.".into(),
                    elements: SectionElements {
                        paragraphs: 3,
                        tables: 1,
                        lists: 1,
                        list_items: 4,
                        ..SectionElements::default()
                    },
                    links: vec![],
                    internal_link_count: 0,
                    external_link_count: 0,
                    section_sha256: "b2c3d4e5f60102".into(),
                    chunk_fitness: ChunkFitness::Ideal,
                },
                ContentSection {
                    order: 3,
                    level: 2,
                    parent_order: Some(1),
                    heading_text: "Sizing, Drop & Outsole Specs".into(),
                    is_question_heading: false,
                    word_count: 370,
                    estimated_tokens: 495,
                    lead_paragraph_words: 54,
                    preview_text: "True-to-size forefoot with a 6mm heel-to-toe drop and 292g men's US 9 measured weight.".into(),
                    elements: SectionElements {
                        paragraphs: 4,
                        tables: 1,
                        images: 1,
                        images_missing_alt: 1,
                        ..SectionElements::default()
                    },
                    links: vec![],
                    internal_link_count: 0,
                    external_link_count: 0,
                    section_sha256: "c3d4e5f6010203".into(),
                    chunk_fitness: ChunkFitness::Dense,
                },
                ContentSection {
                    order: 4,
                    level: 3,
                    parent_order: Some(3),
                    heading_text: "Wide Foot Fit Notes".into(),
                    is_question_heading: false,
                    word_count: 110,
                    estimated_tokens: 146,
                    lead_paragraph_words: 38,
                    preview_text: "Runners with EE width should choose the Wide last to avoid pinky-toe rub on steep descents.".into(),
                    elements: SectionElements {
                        paragraphs: 2,
                        ..SectionElements::default()
                    },
                    links: vec![],
                    internal_link_count: 0,
                    external_link_count: 0,
                    section_sha256: "d4e5f601020304".into(),
                    chunk_fitness: ChunkFitness::Compact,
                },
            ],
            chrome_headings: vec![ChromeHeading {
                tag: "h3".into(),
                text: "Subscribe to Newsletter".into(),
                landmark: "footer".into(),
            }],
            missing_alt_images: vec![
                MissingAltImage {
                    src: "/images/outsole-lug-diagram.webp".into(),
                    section_heading: Some("Sizing, Drop & Outsole Specs".into()),
                    in_chrome: false,
                    width: Some(800),
                    height: Some(520),
                },
                MissingAltImage {
                    src: "/assets/newsletter-badge.png".into(),
                    section_heading: Some("<footer>".into()),
                    in_chrome: true,
                    width: Some(120),
                    height: Some(36),
                },
            ],
            lints: vec![
                ContentLint {
                    code: "link_starved_section".into(),
                    severity: ContentLintSeverity::Warning,
                    section_order: Some(3),
                    headline: "Link-starved section: Sizing, Drop & Outsole Specs".into(),
                    detail: "370 words with 0 internal links. Strong spot for an editorial internal link.".into(),
                },
                ContentLint {
                    code: "chrome_polluted_heading".into(),
                    severity: ContentLintSeverity::Info,
                    section_order: None,
                    headline: "1 heading inside footer/nav chrome".into(),
                    detail: "<h3> \"Subscribe to Newsletter\" inside <footer> pollutes the document outline.".into(),
                },
            ],
            passage: PassageReadiness {
                score: 82,
                total_estimated_tokens: 1057,
                ideal_chunk_sections: 1,
                evaluated_sections: 4,
                question_headings: 1,
                structured_evidence_count: 3,
                answer_first_leads_ok: 4,
                answer_first_leads_total: 4,
                summary: "Strong answer-first leads (4/4) and 3 structured evidence blocks; 1 dense section over 280w.".into(),
            },
            readability: ReadabilityStats {
                flesch_reading_ease: 66.4,
                grade_label: "Clear / Standard".into(),
                sentence_count: 46,
                avg_sentence_words: 17.2,
                long_sentence_count: 3,
                avg_paragraph_words: 71.8,
            },
            terms: TermAlignment {
                top_terms: vec![
                    TermSignal {
                        term: "trail runner".into(),
                        count: 11,
                        in_title: true,
                        in_h1: true,
                        in_h2: false,
                        in_lead: true,
                    },
                    TermSignal {
                        term: "waterproof".into(),
                        count: 9,
                        in_title: true,
                        in_h1: true,
                        in_h2: true,
                        in_lead: true,
                    },
                    TermSignal {
                        term: "outsole".into(),
                        count: 6,
                        in_title: false,
                        in_h1: false,
                        in_h2: true,
                        in_lead: false,
                    },
                ],
                title_h1_overlap_pct: 100,
                title_in_h2_pct: 50,
                title_in_lead_pct: 75,
            },
            duplicate_link_targets: Vec::new(),
            has_source_html: true,
        }
    }
}
