use serde::{Deserialize, Serialize};

/// Structured data serialization format extracted from HTML.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaSyntax {
    #[default]
    JsonLd,
    Microdata,
    Rdfa,
}

impl SchemaSyntax {
    pub const fn label(&self) -> &'static str {
        match self {
            Self::JsonLd => "JSON-LD",
            Self::Microdata => "Microdata",
            Self::Rdfa => "RDFa",
        }
    }
}

/// Severity level for a structured data, social card, or discovery finding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaSeverity {
    Error,
    Warning,
    #[default]
    Info,
}

/// Eligibility and validation state of an extracted Schema.org entity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaEntityStatus {
    Eligible,
    Warnings,
    Invalid,
    #[default]
    Informational,
}

/// Value shape classification for an extracted schema property.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaValueKind {
    #[default]
    Text,
    Url,
    Number,
    Date,
    Bool,
    EntityRef,
    List,
}

/// Per-property validation status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaPropStatus {
    #[default]
    Ok,
    Warning,
    Error,
}

/// One key-value property belonging to a Schema.org entity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaProperty {
    pub name: String,
    pub value_preview: String,
    pub value_kind: SchemaValueKind,
    pub status: SchemaPropStatus,
}

/// Metadata and parse result for one `<script type="application/ld+json">` block.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonLdBlock {
    pub index: usize,
    pub raw_bytes: usize,
    pub raw_preview: String,
    pub parse_error: Option<String>,
    pub context: Option<String>,
    pub entity_count: usize,
    pub root_types: Vec<String>,
}

/// One extracted Schema.org entity from JSON-LD, Microdata, or RDFa.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaEntity {
    pub id: String,
    pub node_id: Option<String>,
    pub syntax: SchemaSyntax,
    pub types: Vec<String>,
    pub primary_type: String,
    pub parent_property: Option<String>,
    pub depth: u8,
    pub block_index: Option<usize>,
    pub properties: Vec<SchemaProperty>,
    pub required_present: u8,
    pub required_total: u8,
    pub recommended_present: u8,
    pub recommended_total: u8,
    pub status: SchemaEntityStatus,
}

/// Rich Result eligibility audit for one validated entity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichResultEligibility {
    pub feature: String,
    pub schema_type: String,
    pub entity_id: String,
    pub eligible: bool,
    pub missing_required: Vec<String>,
    pub missing_recommended: Vec<String>,
    pub invalid_fields: Vec<String>,
}

/// Deterministic structured data, parity, social card, or discovery finding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaFinding {
    pub code: String,
    pub severity: SchemaSeverity,
    pub category: String,
    pub entity_type: Option<String>,
    pub message: String,
    pub remediation: String,
}

/// 1:1 parity check comparing declared structured data or OpenGraph fields against visible HTML.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaParityCheck {
    pub label: String,
    pub schema_value: String,
    pub html_value: String,
    pub matched: bool,
    pub detail: String,
}

/// Extracted OpenGraph and Twitter Card metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocialCardMeta {
    pub og_title: Option<String>,
    pub og_description: Option<String>,
    pub og_image: Option<String>,
    pub og_url: Option<String>,
    pub og_type: Option<String>,
    pub og_site_name: Option<String>,
    pub twitter_card: Option<String>,
    pub twitter_title: Option<String>,
    pub twitter_description: Option<String>,
    pub twitter_image: Option<String>,
    pub twitter_site: Option<String>,
    pub og_image_is_absolute: bool,
    pub twitter_image_is_absolute: bool,
    pub extra_og_tags: Vec<(String, String)>,
    pub extra_twitter_tags: Vec<(String, String)>,
    pub card_completeness_pct: u8,
}

/// Extracted `<link rel="alternate" hreflang="...">` entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HreflangLink {
    pub lang: String,
    pub href: String,
    pub is_self: bool,
    pub is_valid_bcp47: bool,
}

/// Extracted RSS, Atom, or JSON Feed discovery link.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedLink {
    pub kind: String,
    pub title: Option<String>,
    pub href: String,
}

/// Internationalization, syndication, robots, viewport, and language discovery metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryMeta {
    pub hreflang_links: Vec<HreflangLink>,
    pub has_x_default: bool,
    pub feeds: Vec<FeedLink>,
    pub robots_directives: Vec<String>,
    pub viewport_meta: Option<String>,
    pub lang_attr: Option<String>,
}

/// Master deterministic Schema.org, Rich Results, Social Cards, Discovery, and Parity report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredDataAnalysis {
    pub url: String,
    pub has_source_html: bool,
    pub health_score: u8,
    pub json_ld_blocks: Vec<JsonLdBlock>,
    pub entities: Vec<SchemaEntity>,
    pub json_ld_count: u32,
    pub microdata_count: u32,
    pub rdfa_count: u32,
    pub syntax_error_count: u32,
    pub rich_results: Vec<RichResultEligibility>,
    pub findings: Vec<SchemaFinding>,
    pub parity_checks: Vec<SchemaParityCheck>,
    pub social: SocialCardMeta,
    pub discovery: DiscoveryMeta,
}

impl StructuredDataAnalysis {
    /// Count findings with Error severity.
    pub fn error_count(&self) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == SchemaSeverity::Error)
            .count()
    }

    /// Count findings with Warning severity.
    pub fn warning_count(&self) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == SchemaSeverity::Warning)
            .count()
    }

    /// Count Rich Result entries that pass eligibility checks.
    pub fn eligible_rich_count(&self) -> usize {
        self.rich_results.iter().filter(|r| r.eligible).count()
    }

    /// Deterministic populated sample useful for UI layout tests and visual snapshots.
    pub fn demo_sample(url: &str) -> Self {
        let base_url = url.trim_end_matches('/');
        Self {
            url: url.to_owned(),
            has_source_html: true,
            health_score: 92,
            json_ld_blocks: vec![JsonLdBlock {
                index: 0,
                raw_bytes: 742,
                raw_preview: "{\"@context\":\"https://schema.org\",\"@graph\":[{\"@type\":\"SoftwareApplication\",\"name\":\"AnchorGenius Crawl\",\"applicationCategory\":\"DeveloperApplication\",\"offers\":{\"@type\":\"Offer\",\"price\":\"29\",\"priceCurrency\":\"USD\"}}]}".into(),
                parse_error: None,
                context: Some("https://schema.org".into()),
                entity_count: 3,
                root_types: vec!["SoftwareApplication".into(), "BreadcrumbList".into()],
            }],
            entities: vec![
                SchemaEntity {
                    id: "jsonld-0-1".into(),
                    node_id: Some(format!("{base_url}/#app")),
                    syntax: SchemaSyntax::JsonLd,
                    types: vec!["SoftwareApplication".into()],
                    primary_type: "SoftwareApplication".into(),
                    parent_property: None,
                    depth: 0,
                    block_index: Some(0),
                    properties: vec![
                        SchemaProperty {
                            name: "name".into(),
                            value_preview: "AnchorGenius Crawl".into(),
                            value_kind: SchemaValueKind::Text,
                            status: SchemaPropStatus::Ok,
                        },
                        SchemaProperty {
                            name: "applicationCategory".into(),
                            value_preview: "DeveloperApplication".into(),
                            value_kind: SchemaValueKind::Text,
                            status: SchemaPropStatus::Ok,
                        },
                        SchemaProperty {
                            name: "operatingSystem".into(),
                            value_preview: "macOS, Linux, Windows".into(),
                            value_kind: SchemaValueKind::Text,
                            status: SchemaPropStatus::Ok,
                        },
                        SchemaProperty {
                            name: "url".into(),
                            value_preview: url.to_owned(),
                            value_kind: SchemaValueKind::Url,
                            status: SchemaPropStatus::Ok,
                        },
                        SchemaProperty {
                            name: "offers".into(),
                            value_preview: "Offer: 29 USD".into(),
                            value_kind: SchemaValueKind::EntityRef,
                            status: SchemaPropStatus::Ok,
                        },
                    ],
                    required_present: 2,
                    required_total: 2,
                    recommended_present: 3,
                    recommended_total: 3,
                    status: SchemaEntityStatus::Eligible,
                },
                SchemaEntity {
                    id: "jsonld-0-2".into(),
                    node_id: None,
                    syntax: SchemaSyntax::JsonLd,
                    types: vec!["Offer".into()],
                    primary_type: "Offer".into(),
                    parent_property: Some("SoftwareApplication -> offers".into()),
                    depth: 1,
                    block_index: Some(0),
                    properties: vec![
                        SchemaProperty {
                            name: "price".into(),
                            value_preview: "29".into(),
                            value_kind: SchemaValueKind::Number,
                            status: SchemaPropStatus::Ok,
                        },
                        SchemaProperty {
                            name: "priceCurrency".into(),
                            value_preview: "USD".into(),
                            value_kind: SchemaValueKind::Text,
                            status: SchemaPropStatus::Ok,
                        },
                    ],
                    required_present: 0,
                    required_total: 0,
                    recommended_present: 0,
                    recommended_total: 0,
                    status: SchemaEntityStatus::Informational,
                },
                SchemaEntity {
                    id: "jsonld-0-3".into(),
                    node_id: Some(format!("{base_url}/#breadcrumbs")),
                    syntax: SchemaSyntax::JsonLd,
                    types: vec!["BreadcrumbList".into()],
                    primary_type: "BreadcrumbList".into(),
                    parent_property: None,
                    depth: 0,
                    block_index: Some(0),
                    properties: vec![SchemaProperty {
                        name: "itemListElement".into(),
                        value_preview: "2 items: Home, Crawl Engine".into(),
                        value_kind: SchemaValueKind::List,
                        status: SchemaPropStatus::Ok,
                    }],
                    required_present: 1,
                    required_total: 1,
                    recommended_present: 0,
                    recommended_total: 0,
                    status: SchemaEntityStatus::Eligible,
                },
            ],
            json_ld_count: 3,
            microdata_count: 0,
            rdfa_count: 0,
            syntax_error_count: 0,
            rich_results: vec![
                RichResultEligibility {
                    feature: "Software App".into(),
                    schema_type: "SoftwareApplication".into(),
                    entity_id: "jsonld-0-1".into(),
                    eligible: true,
                    missing_required: Vec::new(),
                    missing_recommended: Vec::new(),
                    invalid_fields: Vec::new(),
                },
                RichResultEligibility {
                    feature: "Breadcrumb".into(),
                    schema_type: "BreadcrumbList".into(),
                    entity_id: "jsonld-0-3".into(),
                    eligible: true,
                    missing_required: Vec::new(),
                    missing_recommended: Vec::new(),
                    invalid_fields: Vec::new(),
                },
            ],
            findings: vec![SchemaFinding {
                code: "discovery_missing_x_default".into(),
                severity: SchemaSeverity::Warning,
                category: "Discovery".into(),
                entity_type: None,
                message: "Hreflang links are present without an x-default fallback entry.".into(),
                remediation: "Add <link rel=\"alternate\" hreflang=\"x-default\" href=\"...\"> pointing to your default international URL.".into(),
            }],
            parity_checks: vec![
                SchemaParityCheck {
                    label: "Headline / Name vs H1 & Title".into(),
                    schema_value: "AnchorGenius Crawl".into(),
                    html_value: "AnchorGenius Crawl".into(),
                    matched: true,
                    detail: "Matches visible H1 (100% token overlap).".into(),
                },
                SchemaParityCheck {
                    label: "Schema URL vs Canonical / Page URL".into(),
                    schema_value: url.to_owned(),
                    html_value: url.to_owned(),
                    matched: true,
                    detail: "Schema URL matches page canonical URL.".into(),
                },
            ],
            social: SocialCardMeta {
                og_title: Some("AnchorGenius Crawl".into()),
                og_description: Some(
                    "Deterministic site crawler with Schema.org, parity, and passage checks.".into(),
                ),
                og_image: Some(format!("{base_url}/og-card.png")),
                og_url: Some(url.to_owned()),
                og_type: Some("website".into()),
                og_site_name: Some("AnchorGenius".into()),
                twitter_card: Some("summary_large_image".into()),
                twitter_title: Some("AnchorGenius Crawl".into()),
                twitter_description: Some(
                    "Deterministic site crawler with Schema.org, parity, and passage checks.".into(),
                ),
                twitter_image: Some(format!("{base_url}/og-card.png")),
                twitter_site: Some("@anchorgenius".into()),
                og_image_is_absolute: true,
                twitter_image_is_absolute: true,
                extra_og_tags: vec![("og:locale".into(), "en_US".into())],
                extra_twitter_tags: Vec::new(),
                card_completeness_pct: 100,
            },
            discovery: DiscoveryMeta {
                hreflang_links: vec![
                    HreflangLink {
                        lang: "en-US".into(),
                        href: url.to_owned(),
                        is_self: true,
                        is_valid_bcp47: true,
                    },
                    HreflangLink {
                        lang: "de-DE".into(),
                        href: format!("{base_url}/de/"),
                        is_self: false,
                        is_valid_bcp47: true,
                    },
                ],
                has_x_default: false,
                feeds: vec![FeedLink {
                    kind: "RSS".into(),
                    title: Some("Changelog RSS".into()),
                    href: format!("{base_url}/rss.xml"),
                }],
                robots_directives: vec!["index".into(), "follow".into()],
                viewport_meta: Some("width=device-width, initial-scale=1".into()),
                lang_attr: Some("en".into()),
            },
        }
    }
}

/// Kind of structured data change detected between two crawl snapshots of the same URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaDiffKind {
    Added,
    Removed,
    Regressed,
    Fixed,
    Changed,
}

/// One deterministic structured data diff entry between an older and newer crawl snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaDiff {
    pub kind: SchemaDiffKind,
    pub target: String,
    pub summary: String,
}

/// Per-type schema coverage summary across pages belonging to a URL template.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateSchemaTypeCoverage {
    pub schema_type: String,
    pub pages_present: usize,
    pub pages_eligible: usize,
    pub pages_with_errors: usize,
}

/// Outlier page within a URL template trailing expected structured data quality.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateSchemaOutlier {
    pub page_id: i64,
    pub url: String,
    pub health_score: u8,
    pub reason: String,
}

/// Cross-page deterministic structured data rollup for a URL template.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateSchemaBlueprint {
    pub template_id: String,
    pub pages_analyzed: usize,
    pub pages_with_schema: usize,
    pub pages_with_syntax_errors: usize,
    pub pages_with_og_card: usize,
    pub avg_health_score: u8,
    pub type_coverage: Vec<TemplateSchemaTypeCoverage>,
    pub common_missing_fields: Vec<(String, usize)>,
    pub outliers: Vec<TemplateSchemaOutlier>,
}
