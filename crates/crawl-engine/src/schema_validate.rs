use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value};
use url::Url;

use crate::schema_extract::{
    ExtractedStructuredData, PageDomContext, is_absolute_http_url, is_iso_date_prefix,
    normalize_path_for_compare, normalize_schema_type, truncate_chars,
};
use crate::schema_types::{
    DiscoveryMeta, RichResultEligibility, SchemaDiff, SchemaDiffKind, SchemaEntity,
    SchemaEntityStatus, SchemaFinding, SchemaParityCheck, SchemaPropStatus, SchemaSeverity,
    SocialCardMeta, StructuredDataAnalysis,
};

const KNOWN_AVAILABILITY_VALUES: &[&str] = &[
    "BackOrder",
    "Discontinued",
    "InStock",
    "InStoreOnly",
    "LimitedAvailability",
    "MadeToOrder",
    "OnlineOnly",
    "OutOfStock",
    "PreOrder",
    "PreSale",
    "Reserved",
    "SoldOut",
];

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "is", "it", "of", "on",
    "or", "that", "the", "this", "to", "with",
];

struct IdIndex {
    by_exact: HashMap<String, usize>,
    by_resolved: HashMap<String, usize>,
    by_local_fragment: HashMap<String, usize>,
}

impl IdIndex {
    fn build(entities: &[SchemaEntity], final_url: &Url) -> Self {
        let mut by_exact = HashMap::new();
        let mut by_resolved = HashMap::new();
        let mut by_local_fragment = HashMap::new();

        for (idx, entity) in entities.iter().enumerate() {
            let Some(ref raw_id) = entity.node_id else {
                continue;
            };
            by_exact.entry(raw_id.clone()).or_insert(idx);
            if let Ok(resolved) = final_url.join(raw_id) {
                let resolved_str = resolved.to_string();
                by_resolved.entry(resolved_str).or_insert(idx);
                if let Some(frag) = resolved.fragment()
                    && same_page_without_fragment(&resolved, final_url)
                {
                    by_local_fragment
                        .entry(format!("#{frag}"))
                        .or_insert(idx);
                }
            } else if raw_id.starts_with('#') {
                by_local_fragment.entry(raw_id.clone()).or_insert(idx);
            }
        }

        Self {
            by_exact,
            by_resolved,
            by_local_fragment,
        }
    }

    fn resolve(&self, id_ref: &str, final_url: &Url) -> Option<usize> {
        if let Some(&idx) = self.by_exact.get(id_ref) {
            return Some(idx);
        }
        if id_ref.starts_with('#')
            && let Some(&idx) = self.by_local_fragment.get(id_ref)
        {
            return Some(idx);
        }
        if let Ok(resolved) = final_url.join(id_ref) {
            if let Some(&idx) = self.by_resolved.get(resolved.as_str()) {
                return Some(idx);
            }
            if let Some(frag) = resolved.fragment()
                && same_page_without_fragment(&resolved, final_url)
                && let Some(&idx) = self.by_local_fragment.get(&format!("#{frag}"))
            {
                return Some(idx);
            }
        }
        None
    }
}

fn same_page_without_fragment(a: &Url, b: &Url) -> bool {
    let host_a = a.host_str().map(str::to_ascii_lowercase);
    let host_b = b.host_str().map(str::to_ascii_lowercase);
    if host_a != host_b {
        return false;
    }
    normalize_path_for_compare(a.path()) == normalize_path_for_compare(b.path())
}

fn is_local_fragment_ref(id_ref: &str, final_url: &Url) -> bool {
    if id_ref.starts_with('#') {
        return id_ref.len() > 1;
    }
    if let Ok(parsed) = Url::parse(id_ref)
        && parsed.fragment().is_some_and(|f| !f.is_empty())
    {
        return same_page_without_fragment(&parsed, final_url);
    }
    false
}

/// Validate extracted structured data, run Rich Result rules, check 1:1 HTML parity,
/// inspect Social Card & Discovery hygiene, and compute the deterministic health score.
pub fn validate_structured_data(extracted: ExtractedStructuredData) -> StructuredDataAnalysis {
    let ExtractedStructuredData {
        json_ld_blocks,
        entities: extracted_entities,
        json_ld_count,
        microdata_count,
        rdfa_count,
        syntax_error_count,
        social,
        discovery,
        dom,
    } = extracted;

    let mut entities: Vec<SchemaEntity> = Vec::with_capacity(extracted_entities.len());
    let mut raw_props: Vec<Map<String, Value>> = Vec::with_capacity(extracted_entities.len());
    let mut id_refs: Vec<Vec<(String, String)>> = Vec::with_capacity(extracted_entities.len());

    for item in extracted_entities {
        entities.push(item.entity);
        raw_props.push(item.raw_props);
        id_refs.push(item.id_refs);
    }

    let id_index = IdIndex::build(&entities, &dom.final_url);
    let mut findings = Vec::new();
    let mut rich_results = Vec::new();
    let mut parity_checks = Vec::new();

    // 1. JSON-LD syntax and @context validation.
    for block in &json_ld_blocks {
        if let Some(ref parse_err) = block.parse_error {
            findings.push(SchemaFinding {
                code: "schema_json_ld_syntax_error".into(),
                severity: SchemaSeverity::Error,
                category: "Syntax".into(),
                entity_type: None,
                message: format!(
                    "JSON-LD block #{} failed to parse: {parse_err}",
                    block.index + 1
                ),
                remediation: "Fix the JSON syntax error inside this <script type=\"application/ld+json\"> tag (check trailing commas, unescaped quotes, or truncated output).".into(),
            });
            continue;
        }

        let valid_ctx = block
            .context
            .as_deref()
            .is_some_and(|c| c.to_ascii_lowercase().contains("schema.org"));
        if !valid_ctx {
            let detail = match block.context.as_deref() {
                None => format!("JSON-LD block #{} is missing @context.", block.index + 1),
                Some(ctx) => format!(
                    "JSON-LD block #{} uses non-Schema.org @context: {ctx}",
                    block.index + 1
                ),
            };
            findings.push(SchemaFinding {
                code: "schema_invalid_context".into(),
                severity: SchemaSeverity::Warning,
                category: "Syntax".into(),
                entity_type: block.root_types.first().cloned(),
                message: detail,
                remediation: "Set \"@context\": \"https://schema.org\" on the root JSON-LD object."
                    .into(),
            });
        }
    }

    // 2. Dangling @id fragment references.
    let mut seen_dangling = HashSet::new();
    for (idx, refs) in id_refs.iter().enumerate() {
        for (prop_name, target_id) in refs {
            if is_local_fragment_ref(target_id, &dom.final_url)
                && id_index.resolve(target_id, &dom.final_url).is_none()
            {
                mark_prop_status(&mut entities[idx], prop_name, SchemaPropStatus::Warning);
                if seen_dangling.insert((entities[idx].id.clone(), target_id.clone())) {
                    findings.push(SchemaFinding {
                        code: "schema_dangling_id_ref".into(),
                        severity: SchemaSeverity::Warning,
                        category: "Syntax".into(),
                        entity_type: Some(entities[idx].primary_type.clone()),
                        message: format!(
                            "{} property \"{prop_name}\" references missing @id \"{target_id}\".",
                            entities[idx].primary_type
                        ),
                        remediation: "Ensure the referenced @id node is defined in the page's JSON-LD graph or remove the broken reference.".into(),
                    });
                }
            }
        }
    }

    // 3. Rich Result validators across all 13 supported Schema.org families.
    for idx in 0..entities.len() {
        validate_entity_rich_result(
            idx,
            &mut entities,
            &raw_props,
            &id_index,
            &dom.final_url,
            &mut rich_results,
            &mut findings,
        );
    }

    // 4. Relative Schema media URL checks across all entities.
    for (entity, props_map) in entities.iter_mut().zip(raw_props.iter()) {
        check_relative_media_urls(entity, props_map, &mut findings);
    }

    // 5. HTML <-> Schema 1:1 parity checks.
    check_headline_parity(&entities, &raw_props, &dom, &mut parity_checks, &mut findings);
    check_schema_url_parity(&entities, &raw_props, &dom, &mut parity_checks, &mut findings);
    check_faq_dom_parity(
        &entities,
        &raw_props,
        &id_index,
        &dom,
        &mut parity_checks,
        &mut findings,
    );
    check_breadcrumb_parity(
        &entities,
        &raw_props,
        &id_index,
        &dom,
        &mut parity_checks,
        &mut findings,
    );

    // 6. Social Card hygiene & OpenGraph URL parity.
    check_social_hygiene(&social, &dom, &mut parity_checks, &mut findings);

    // 7. Discovery / Hreflang hygiene.
    check_discovery_hygiene(&discovery, &mut findings);

    // 8. Deterministic health score.
    let health_score = compute_health_score(
        entities.len(),
        syntax_error_count,
        &rich_results,
        &parity_checks,
        &findings,
        &social,
    );

    StructuredDataAnalysis {
        url: dom.final_url.to_string(),
        has_source_html: true,
        health_score,
        json_ld_blocks,
        entities,
        json_ld_count,
        microdata_count,
        rdfa_count,
        syntax_error_count,
        rich_results,
        findings,
        parity_checks,
        social,
        discovery,
    }
}

fn mark_prop_status(entity: &mut SchemaEntity, prop_name: &str, new_status: SchemaPropStatus) {
    for prop in &mut entity.properties {
        if prop.name == prop_name {
            prop.status = upgrade_prop_status(prop.status, new_status);
        }
    }
}

fn upgrade_prop_status(current: SchemaPropStatus, next: SchemaPropStatus) -> SchemaPropStatus {
    match (current, next) {
        (SchemaPropStatus::Error, _) | (_, SchemaPropStatus::Error) => SchemaPropStatus::Error,
        (SchemaPropStatus::Warning, _) | (_, SchemaPropStatus::Warning) => {
            SchemaPropStatus::Warning
        }
        (SchemaPropStatus::Ok, SchemaPropStatus::Ok) => SchemaPropStatus::Ok,
    }
}

fn canonical_rich_type(ty: &str) -> Option<&'static str> {
    match ty {
        "Article"
        | "NewsArticle"
        | "BlogPosting"
        | "TechArticle"
        | "ScholarlyArticle"
        | "Report"
        | "SocialMediaPosting" => Some("Article"),
        "SoftwareApplication" | "WebApplication" | "MobileApplication" | "VideoGame" => {
            Some("SoftwareApplication")
        }
        "Product" | "IndividualProduct" | "ProductModel" | "ProductGroup" => Some("Product"),
        "FAQPage" => Some("FAQPage"),
        "BreadcrumbList" => Some("BreadcrumbList"),
        "Organization"
        | "Corporation"
        | "EducationalOrganization"
        | "NGO"
        | "GovernmentOrganization"
        | "OnlineBusiness"
        | "NewsMediaOrganization"
        | "SportsOrganization" => Some("Organization"),
        "WebSite" => Some("WebSite"),
        "LocalBusiness"
        | "Restaurant"
        | "Store"
        | "AutoDealer"
        | "Bakery"
        | "BarOrPub"
        | "CafeOrCoffeeShop"
        | "Dentist"
        | "FinancialService"
        | "FoodEstablishment"
        | "HealthAndBeautyBusiness"
        | "HomeAndConstructionBusiness"
        | "Hotel"
        | "LegalService"
        | "LodgingBusiness"
        | "MedicalBusiness"
        | "MedicalClinic"
        | "ProfessionalService"
        | "RealEstateAgent"
        | "TravelAgency" => Some("LocalBusiness"),
        "Event"
        | "BusinessEvent"
        | "ChildrensEvent"
        | "ComedyEvent"
        | "CourseInstance"
        | "DanceEvent"
        | "DeliveryEvent"
        | "EducationEvent"
        | "ExhibitionEvent"
        | "Festival"
        | "FoodEvent"
        | "LiteraryEvent"
        | "MusicEvent"
        | "PublicationEvent"
        | "SaleEvent"
        | "ScreeningEvent"
        | "SocialEvent"
        | "SportsEvent"
        | "TheaterEvent"
        | "VisualArtsEvent" => Some("Event"),
        "Recipe" => Some("Recipe"),
        "VideoObject" => Some("VideoObject"),
        "ItemList" => Some("ItemList"),
        "Review" => Some("Review"),
        "AggregateRating" => Some("AggregateRating"),
        _ => None,
    }
}

fn is_nested_stub_role(entity: &SchemaEntity) -> bool {
    if entity.depth == 0 {
        return false;
    }
    let Some(ref parent_prop) = entity.parent_property else {
        return false;
    };
    let prop = parent_prop
        .rsplit("->")
        .next()
        .map(str::trim)
        .unwrap_or("");
    matches!(
        prop,
        "publisher"
            | "author"
            | "brand"
            | "seller"
            | "isPartOf"
            | "organizer"
            | "provider"
            | "manufacturer"
            | "creator"
            | "sourceOrganization"
    )
}

fn has_non_empty_prop(map: &Map<String, Value>, key: &str) -> bool {
    let Some(val) = map.get(key) else {
        return false;
    };
    value_is_non_empty(val)
}

fn value_is_non_empty(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(_) | Value::Number(_) => true,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(arr) => arr.iter().any(value_is_non_empty),
        Value::Object(obj) => !obj.is_empty(),
    }
}

fn extract_first_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        }
        Value::Array(arr) => arr.iter().find_map(extract_first_string),
        _ => None,
    }
}

fn parse_numeric_value(val: &Value) -> Option<f64> {
    match val {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let cleaned = s.trim().replace(',', "");
            cleaned.parse::<f64>().ok()
        }
        _ => None,
    }
}

fn resolve_object<'a>(
    val: &'a Value,
    raw_props: &'a [Map<String, Value>],
    id_index: &IdIndex,
    final_url: &Url,
) -> Option<&'a Map<String, Value>> {
    let obj = val.as_object()?;
    if obj.len() == 1
        && let Some(id_str) = obj.get("@id").and_then(Value::as_str)
        && let Some(target_idx) = id_index.resolve(id_str.trim(), final_url)
    {
        return raw_props.get(target_idx);
    }
    Some(obj)
}

fn collect_resolved_objects<'a>(
    val: &'a Value,
    raw_props: &'a [Map<String, Value>],
    id_index: &IdIndex,
    final_url: &Url,
) -> Vec<&'a Map<String, Value>> {
    let mut out = Vec::new();
    match val {
        Value::Object(_) => {
            if let Some(resolved) = resolve_object(val, raw_props, id_index, final_url) {
                out.push(resolved);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(resolved) = resolve_object(item, raw_props, id_index, final_url) {
                    out.push(resolved);
                }
            }
        }
        _ => {}
    }
    out
}

fn validate_entity_rich_result(
    idx: usize,
    entities: &mut [SchemaEntity],
    raw_props: &[Map<String, Value>],
    id_index: &IdIndex,
    final_url: &Url,
    rich_results: &mut Vec<RichResultEligibility>,
    findings: &mut Vec<SchemaFinding>,
) {
    let canonical = entities[idx]
        .types
        .iter()
        .find_map(|ty| canonical_rich_type(ty));

    let map = &raw_props[idx];

    // Special property-level highlighting for nested Offer entities even though Offer is not a standalone Rich Result.
    if canonical.is_none()
        && matches!(
            entities[idx].primary_type.as_str(),
            "Offer" | "AggregateOffer"
        )
    {
        let mut offer_errors = Vec::new();
        validate_single_offer_map(map, false, &mut offer_errors);
        if !offer_errors.is_empty() {
            for err in &offer_errors {
                if err.contains("priceCurrency") {
                    mark_prop_status(&mut entities[idx], "priceCurrency", SchemaPropStatus::Error);
                } else if err.contains("price") {
                    mark_prop_status(&mut entities[idx], "price", SchemaPropStatus::Error);
                    mark_prop_status(&mut entities[idx], "lowPrice", SchemaPropStatus::Error);
                } else if err.contains("availability") {
                    mark_prop_status(&mut entities[idx], "availability", SchemaPropStatus::Warning);
                }
            }
            entities[idx].status = SchemaEntityStatus::Invalid;
        }
        return;
    }

    let Some(canonical_kind) = canonical else {
        return;
    };

    if matches!(canonical_kind, "Organization" | "WebSite" | "LocalBusiness")
        && is_nested_stub_role(&entities[idx])
    {
        return;
    }

    let mut missing_required: Vec<String> = Vec::new();
    let mut missing_recommended: Vec<String> = Vec::new();
    let mut invalid_fields: Vec<String> = Vec::new();
    let mut required_total: u8 = 0;
    let mut required_present: u8 = 0;
    let mut recommended_total: u8 = 0;
    let mut recommended_present: u8 = 0;

    let feature: &str = match canonical_kind {
        "Article" => {
            check_required_list(
                map,
                &["headline", "author", "datePublished"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &["image", "dateModified", "publisher"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );

            if let Some(date_val) = map.get("datePublished").and_then(extract_first_string)
                && !is_iso_date_prefix(&date_val)
            {
                invalid_fields.push(format!(
                    "datePublished \"{date_val}\" must use ISO-8601 YYYY-MM-DD"
                ));
                mark_prop_status(&mut entities[idx], "datePublished", SchemaPropStatus::Error);
            }
            if let Some(mod_val) = map.get("dateModified").and_then(extract_first_string)
                && !is_iso_date_prefix(&mod_val)
            {
                invalid_fields.push(format!(
                    "dateModified \"{mod_val}\" must use ISO-8601 YYYY-MM-DD"
                ));
                mark_prop_status(&mut entities[idx], "dateModified", SchemaPropStatus::Error);
            }
            if let Some(headline) = map.get("headline").and_then(extract_first_string)
                && headline.chars().count() > 110
            {
                mark_prop_status(&mut entities[idx], "headline", SchemaPropStatus::Warning);
                findings.push(SchemaFinding {
                    code: "schema_article_headline_long".into(),
                    severity: SchemaSeverity::Warning,
                    category: "Rich Result".into(),
                    entity_type: Some(entities[idx].primary_type.clone()),
                    message: format!(
                        "{} headline is {} characters (recommended <= 110).",
                        entities[idx].primary_type,
                        headline.chars().count()
                    ),
                    remediation: "Keep Article headline concise (110 characters or fewer) so it is not truncated in search results.".into(),
                });
            }
            "Article"
        }
        "SoftwareApplication" => {
            check_required_list(
                map,
                &["name"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            required_total += 1;
            if has_non_empty_prop(map, "offers") || has_non_empty_prop(map, "aggregateRating") {
                required_present += 1;
            } else {
                missing_required.push("offers or aggregateRating".into());
            }
            check_recommended_list(
                map,
                &["applicationCategory", "operatingSystem", "url"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );

            if let Some(offers_val) = map.get("offers") {
                let mut offer_errs = Vec::new();
                validate_offers_value(offers_val, false, raw_props, id_index, final_url, &mut offer_errs);
                if !offer_errs.is_empty() {
                    mark_prop_status(&mut entities[idx], "offers", SchemaPropStatus::Error);
                    invalid_fields.extend(offer_errs);
                }
            }
            if let Some(rating_val) = map.get("aggregateRating") {
                let mut rating_errs = Vec::new();
                validate_aggregate_rating_value(
                    rating_val,
                    raw_props,
                    id_index,
                    final_url,
                    &mut rating_errs,
                );
                if !rating_errs.is_empty() {
                    mark_prop_status(
                        &mut entities[idx],
                        "aggregateRating",
                        SchemaPropStatus::Error,
                    );
                    invalid_fields.extend(rating_errs);
                }
            }
            "Software App"
        }
        "Product" => {
            check_required_list(
                map,
                &["name"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            required_total += 1;
            if has_non_empty_prop(map, "offers")
                || has_non_empty_prop(map, "review")
                || has_non_empty_prop(map, "aggregateRating")
            {
                required_present += 1;
            } else {
                missing_required.push("offers, review, or aggregateRating".into());
            }
            check_recommended_list(
                map,
                &["image", "description", "brand", "sku"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );

            if let Some(offers_val) = map.get("offers") {
                let mut offer_errs = Vec::new();
                validate_offers_value(offers_val, true, raw_props, id_index, final_url, &mut offer_errs);
                if !offer_errs.is_empty() {
                    mark_prop_status(&mut entities[idx], "offers", SchemaPropStatus::Error);
                    invalid_fields.extend(offer_errs);
                }
            }
            if let Some(rating_val) = map.get("aggregateRating") {
                let mut rating_errs = Vec::new();
                validate_aggregate_rating_value(
                    rating_val,
                    raw_props,
                    id_index,
                    final_url,
                    &mut rating_errs,
                );
                if !rating_errs.is_empty() {
                    mark_prop_status(
                        &mut entities[idx],
                        "aggregateRating",
                        SchemaPropStatus::Error,
                    );
                    invalid_fields.extend(rating_errs);
                }
            }
            "Product"
        }
        "FAQPage" => {
            check_required_list(
                map,
                &["mainEntity"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            if let Some(main_val) = map.get("mainEntity") {
                let questions = collect_resolved_objects(main_val, raw_props, id_index, final_url);
                if questions.is_empty() {
                    invalid_fields.push("mainEntity must contain at least one Question".into());
                    mark_prop_status(&mut entities[idx], "mainEntity", SchemaPropStatus::Error);
                } else {
                    for (q_idx, q) in questions.iter().enumerate() {
                        let has_q_name = q
                            .get("name")
                            .and_then(extract_first_string)
                            .is_some();
                        let has_answer_text = q
                            .get("acceptedAnswer")
                            .map(|ans| {
                                collect_resolved_objects(ans, raw_props, id_index, final_url)
                                    .into_iter()
                                    .any(|a| a.get("text").and_then(extract_first_string).is_some())
                            })
                            .unwrap_or(false);
                        if !has_q_name {
                            invalid_fields.push(format!(
                                "mainEntity[{}] Question missing name",
                                q_idx + 1
                            ));
                            mark_prop_status(
                                &mut entities[idx],
                                "mainEntity",
                                SchemaPropStatus::Error,
                            );
                        }
                        if !has_answer_text {
                            invalid_fields.push(format!(
                                "mainEntity[{}] Question missing acceptedAnswer.text",
                                q_idx + 1
                            ));
                            mark_prop_status(
                                &mut entities[idx],
                                "mainEntity",
                                SchemaPropStatus::Error,
                            );
                        }
                    }
                }
            }
            "FAQ"
        }
        "BreadcrumbList" => {
            check_required_list(
                map,
                &["itemListElement"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            if let Some(list_val) = map.get("itemListElement") {
                let items = collect_resolved_objects(list_val, raw_props, id_index, final_url);
                if items.is_empty() {
                    invalid_fields
                        .push("itemListElement must contain at least one ListItem".into());
                    mark_prop_status(
                        &mut entities[idx],
                        "itemListElement",
                        SchemaPropStatus::Error,
                    );
                } else {
                    let mut positions: Vec<i64> = Vec::new();
                    let mut missing_non_final_item = false;
                    let last_idx = items.len().saturating_sub(1);

                    for (i, item) in items.iter().enumerate() {
                        let pos = item
                            .get("position")
                            .and_then(parse_numeric_value)
                            .map(|n| n.round() as i64);
                        match pos {
                            Some(p) if p >= 1 => positions.push(p),
                            Some(p) => {
                                invalid_fields.push(format!(
                                    "itemListElement[{}] position must be >= 1 (got {p})",
                                    i + 1
                                ));
                                mark_prop_status(
                                    &mut entities[idx],
                                    "itemListElement",
                                    SchemaPropStatus::Error,
                                );
                            }
                            None => {
                                invalid_fields.push(format!(
                                    "itemListElement[{}] missing integer position",
                                    i + 1
                                ));
                                mark_prop_status(
                                    &mut entities[idx],
                                    "itemListElement",
                                    SchemaPropStatus::Error,
                                );
                            }
                        }

                        let has_name = breadcrumb_item_name(item, raw_props, id_index, final_url)
                            .is_some();
                        if !has_name {
                            invalid_fields.push(format!(
                                "itemListElement[{}] missing name",
                                i + 1
                            ));
                            mark_prop_status(
                                &mut entities[idx],
                                "itemListElement",
                                SchemaPropStatus::Error,
                            );
                        }

                        if i < last_idx
                            && breadcrumb_item_url(item, raw_props, id_index, final_url).is_none()
                        {
                            missing_non_final_item = true;
                        }
                    }

                    if positions.len() == items.len() {
                        let monotonic = positions
                            .iter()
                            .enumerate()
                            .all(|(i, &p)| p == (i as i64) + 1);
                        if !monotonic {
                            mark_prop_status(
                                &mut entities[idx],
                                "itemListElement",
                                SchemaPropStatus::Warning,
                            );
                            findings.push(SchemaFinding {
                                code: "schema_breadcrumb_positions".into(),
                                severity: SchemaSeverity::Warning,
                                category: "Rich Result".into(),
                                entity_type: Some(entities[idx].primary_type.clone()),
                                message: format!(
                                    "BreadcrumbList positions are not sequential starting at 1: {positions:?}."
                                ),
                                remediation: "Number BreadcrumbList ListItem positions sequentially starting at 1 (1, 2, 3...).".into(),
                            });
                        }
                    }

                    if missing_non_final_item {
                        mark_prop_status(
                            &mut entities[idx],
                            "itemListElement",
                            SchemaPropStatus::Warning,
                        );
                        findings.push(SchemaFinding {
                            code: "schema_breadcrumb_missing_item".into(),
                            severity: SchemaSeverity::Warning,
                            category: "Rich Result".into(),
                            entity_type: Some(entities[idx].primary_type.clone()),
                            message: "Non-final BreadcrumbList ListItem is missing its item URL."
                                .into(),
                            remediation: "Include an absolute \"item\" URL on every non-final BreadcrumbList ListItem.".into(),
                        });
                    }
                }
            }
            "Breadcrumb"
        }
        "Organization" => {
            check_required_list(
                map,
                &["name", "url"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &["logo", "sameAs"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );
            if let Some(url_str) = map.get("url").and_then(extract_first_string)
                && !is_absolute_http_url(&url_str)
            {
                invalid_fields.push(format!("url \"{url_str}\" must be an absolute HTTP(S) URL"));
                mark_prop_status(&mut entities[idx], "url", SchemaPropStatus::Error);
            }
            "Organization"
        }
        "WebSite" => {
            check_required_list(
                map,
                &["name", "url"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &["potentialAction"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );
            if let Some(url_str) = map.get("url").and_then(extract_first_string)
                && !is_absolute_http_url(&url_str)
            {
                invalid_fields.push(format!("url \"{url_str}\" must be an absolute HTTP(S) URL"));
                mark_prop_status(&mut entities[idx], "url", SchemaPropStatus::Error);
            }
            "WebSite"
        }
        "LocalBusiness" => {
            check_required_list(
                map,
                &["name", "address"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &[
                    "telephone",
                    "openingHoursSpecification",
                    "geo",
                    "image",
                    "url",
                ],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );
            if let Some(addr_val) = map.get("address") {
                let valid_addr = match addr_val {
                    Value::String(s) => !s.trim().is_empty(),
                    Value::Object(_) => {
                        resolve_object(addr_val, raw_props, id_index, final_url).is_some_and(|a| {
                            has_non_empty_prop(a, "streetAddress")
                                || has_non_empty_prop(a, "addressLocality")
                                || has_non_empty_prop(a, "postalCode")
                                || has_non_empty_prop(a, "addressCountry")
                        })
                    }
                    _ => false,
                };
                if !valid_addr {
                    invalid_fields.push("address must contain postal address details".into());
                    mark_prop_status(&mut entities[idx], "address", SchemaPropStatus::Error);
                }
            }
            "Local Business"
        }
        "Event" => {
            check_required_list(
                map,
                &["name", "startDate", "location"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &["endDate", "description", "image", "offers", "organizer"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );
            if let Some(start) = map.get("startDate").and_then(extract_first_string)
                && !is_iso_date_prefix(&start)
            {
                invalid_fields.push(format!(
                    "startDate \"{start}\" must use ISO-8601 YYYY-MM-DD"
                ));
                mark_prop_status(&mut entities[idx], "startDate", SchemaPropStatus::Error);
            }
            if let Some(end) = map.get("endDate").and_then(extract_first_string)
                && !is_iso_date_prefix(&end)
            {
                invalid_fields.push(format!("endDate \"{end}\" must use ISO-8601 YYYY-MM-DD"));
                mark_prop_status(&mut entities[idx], "endDate", SchemaPropStatus::Error);
            }
            "Event"
        }
        "Recipe" => {
            check_required_list(
                map,
                &["name", "image"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &[
                    "author",
                    "recipeIngredient",
                    "recipeInstructions",
                    "prepTime",
                    "cookTime",
                ],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );
            for time_prop in ["prepTime", "cookTime"] {
                if let Some(dur) = map.get(time_prop).and_then(extract_first_string)
                    && !dur.starts_with('P')
                {
                    mark_prop_status(&mut entities[idx], time_prop, SchemaPropStatus::Warning);
                    findings.push(SchemaFinding {
                        code: "schema_invalid_duration".into(),
                        severity: SchemaSeverity::Warning,
                        category: "Rich Result".into(),
                        entity_type: Some(entities[idx].primary_type.clone()),
                        message: format!(
                            "Recipe {time_prop} \"{dur}\" does not look like an ISO-8601 duration (e.g. PT25M)."
                        ),
                        remediation: "Use ISO-8601 duration format starting with P, such as PT15M or PT1H30M.".into(),
                    });
                }
            }
            "Recipe"
        }
        "VideoObject" => {
            check_required_list(
                map,
                &["name", "description", "thumbnailUrl", "uploadDate"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &["duration", "contentUrl", "embedUrl"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );
            if let Some(up) = map.get("uploadDate").and_then(extract_first_string)
                && !is_iso_date_prefix(&up)
            {
                invalid_fields.push(format!(
                    "uploadDate \"{up}\" must use ISO-8601 YYYY-MM-DD"
                ));
                mark_prop_status(&mut entities[idx], "uploadDate", SchemaPropStatus::Error);
            }
            "Video"
        }
        "ItemList" => {
            check_required_list(
                map,
                &["itemListElement"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &["numberOfItems", "name"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );
            if let Some(Value::Array(arr)) = map.get("itemListElement")
                && arr.is_empty()
            {
                invalid_fields.push("itemListElement array is empty".into());
                mark_prop_status(
                    &mut entities[idx],
                    "itemListElement",
                    SchemaPropStatus::Error,
                );
            }
            "Item List"
        }
        "AggregateRating" => {
            check_required_list(
                map,
                &["ratingValue"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            required_total += 1;
            if has_non_empty_prop(map, "ratingCount") || has_non_empty_prop(map, "reviewCount") {
                required_present += 1;
            } else {
                missing_required.push("ratingCount or reviewCount".into());
            }
            check_recommended_list(
                map,
                &["bestRating", "worstRating"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );

            let mut rating_errs = Vec::new();
            validate_aggregate_rating_map(map, &mut rating_errs);
            for err in &rating_errs {
                if err.contains("ratingValue") {
                    mark_prop_status(&mut entities[idx], "ratingValue", SchemaPropStatus::Error);
                }
                if err.contains("ratingCount") {
                    mark_prop_status(&mut entities[idx], "ratingCount", SchemaPropStatus::Error);
                }
                if err.contains("reviewCount") {
                    mark_prop_status(&mut entities[idx], "reviewCount", SchemaPropStatus::Error);
                }
            }
            invalid_fields.extend(rating_errs);
            "Aggregate Rating"
        }
        "Review" => {
            check_required_list(
                map,
                &["reviewRating", "author"],
                &mut required_total,
                &mut required_present,
                &mut missing_required,
            );
            check_recommended_list(
                map,
                &["itemReviewed", "datePublished"],
                &mut recommended_total,
                &mut recommended_present,
                &mut missing_recommended,
            );
            if let Some(rr_val) = map.get("reviewRating") {
                if let Some(rr_map) = resolve_object(rr_val, raw_props, id_index, final_url) {
                    let mut errs = Vec::new();
                    validate_rating_bounds(rr_map, &mut errs);
                    if !errs.is_empty() {
                        mark_prop_status(
                            &mut entities[idx],
                            "reviewRating",
                            SchemaPropStatus::Error,
                        );
                        invalid_fields.extend(errs);
                    }
                } else {
                    invalid_fields.push("reviewRating must be a Rating object".into());
                    mark_prop_status(&mut entities[idx], "reviewRating", SchemaPropStatus::Error);
                }
            }
            if let Some(date_val) = map.get("datePublished").and_then(extract_first_string)
                && !is_iso_date_prefix(&date_val)
            {
                invalid_fields.push(format!(
                    "datePublished \"{date_val}\" must use ISO-8601 YYYY-MM-DD"
                ));
                mark_prop_status(&mut entities[idx], "datePublished", SchemaPropStatus::Error);
            }
            "Review Snippet"
        }
        _ => return,
    };

    let eligible = missing_required.is_empty() && invalid_fields.is_empty();
    let has_prop_warning = entities[idx]
        .properties
        .iter()
        .any(|p| p.status == SchemaPropStatus::Warning);

    entities[idx].required_present = required_present;
    entities[idx].required_total = required_total;
    entities[idx].recommended_present = recommended_present;
    entities[idx].recommended_total = recommended_total;
    entities[idx].status = if !eligible {
        SchemaEntityStatus::Invalid
    } else if !missing_recommended.is_empty() || has_prop_warning {
        SchemaEntityStatus::Warnings
    } else {
        SchemaEntityStatus::Eligible
    };

    if !eligible {
        let mut parts = Vec::new();
        if !missing_required.is_empty() {
            parts.push(format!("missing required: {}", missing_required.join(", ")));
        }
        if !invalid_fields.is_empty() {
            parts.push(format!("invalid: {}", invalid_fields.join("; ")));
        }
        findings.push(SchemaFinding {
            code: "schema_rich_result_invalid".into(),
            severity: SchemaSeverity::Error,
            category: "Rich Result".into(),
            entity_type: Some(entities[idx].primary_type.clone()),
            message: format!(
                "{} ({feature}) is not eligible for rich results: {}.",
                entities[idx].primary_type,
                parts.join(" | ")
            ),
            remediation: format!(
                "Supply all required {feature} properties and fix invalid values on {}.",
                entities[idx].primary_type
            ),
        });
    } else if !missing_recommended.is_empty() {
        findings.push(SchemaFinding {
            code: "schema_rich_result_recommended".into(),
            severity: SchemaSeverity::Info,
            category: "Rich Result".into(),
            entity_type: Some(entities[idx].primary_type.clone()),
            message: format!(
                "{} ({feature}) is eligible, but missing recommended fields: {}.",
                entities[idx].primary_type,
                missing_recommended.join(", ")
            ),
            remediation: format!(
                "Add recommended fields ({}) to enrich {} display in search results.",
                missing_recommended.join(", "),
                entities[idx].primary_type
            ),
        });
    }

    rich_results.push(RichResultEligibility {
        feature: feature.to_owned(),
        schema_type: entities[idx].primary_type.clone(),
        entity_id: entities[idx].id.clone(),
        eligible,
        missing_required,
        missing_recommended,
        invalid_fields,
    });
}

fn check_required_list(
    map: &Map<String, Value>,
    fields: &[&str],
    total: &mut u8,
    present: &mut u8,
    missing: &mut Vec<String>,
) {
    for &field in fields {
        *total += 1;
        if has_non_empty_prop(map, field) {
            *present += 1;
        } else {
            missing.push(field.to_owned());
        }
    }
}

fn check_recommended_list(
    map: &Map<String, Value>,
    fields: &[&str],
    total: &mut u8,
    present: &mut u8,
    missing: &mut Vec<String>,
) {
    for &field in fields {
        *total += 1;
        if has_non_empty_prop(map, field) {
            *present += 1;
        } else {
            missing.push(field.to_owned());
        }
    }
}

fn validate_offers_value(
    val: &Value,
    check_availability: bool,
    raw_props: &[Map<String, Value>],
    id_index: &IdIndex,
    final_url: &Url,
    errors: &mut Vec<String>,
) {
    let offers = collect_resolved_objects(val, raw_props, id_index, final_url);
    if offers.is_empty() {
        errors.push("offers must be an Offer or AggregateOffer object".into());
        return;
    }
    for offer in offers {
        validate_single_offer_map(offer, check_availability, errors);
    }
}

fn validate_single_offer_map(
    offer: &Map<String, Value>,
    check_availability: bool,
    errors: &mut Vec<String>,
) {
    let is_aggregate = offer
        .get("@type")
        .and_then(extract_first_string)
        .is_some_and(|t| normalize_schema_type(&t) == "AggregateOffer");

    if is_aggregate {
        match offer.get("lowPrice").and_then(parse_numeric_value) {
            Some(p) if p >= 0.0 => {}
            _ => errors.push("AggregateOffer lowPrice must be a valid number".into()),
        }
    } else {
        let direct_price = offer.get("price").and_then(parse_numeric_value);
        let spec_price = offer
            .get("priceSpecification")
            .and_then(Value::as_object)
            .and_then(|s| s.get("price"))
            .and_then(parse_numeric_value);
        match direct_price.or(spec_price) {
            Some(p) if p >= 0.0 => {}
            _ => errors.push("Offer price must be a valid non-negative number".into()),
        }
    }

    let currency = offer
        .get("priceCurrency")
        .and_then(extract_first_string)
        .or_else(|| {
            offer
                .get("priceSpecification")
                .and_then(Value::as_object)
                .and_then(|s| s.get("priceCurrency"))
                .and_then(extract_first_string)
        });
    match currency {
        Some(c) if c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase()) => {}
        Some(c) => errors.push(format!(
            "Offer priceCurrency \"{c}\" must be a 3-letter uppercase ISO 4217 code"
        )),
        None => errors.push("Offer missing priceCurrency (3-letter ISO code)".into()),
    }

    if check_availability
        && let Some(avail) = offer.get("availability").and_then(extract_first_string)
    {
        let norm = normalize_schema_type(&avail);
        if !KNOWN_AVAILABILITY_VALUES
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&norm))
        {
            errors.push(format!(
                "Offer availability \"{avail}\" is not a valid Schema.org ItemAvailability value"
            ));
        }
    }
}

fn validate_aggregate_rating_value(
    val: &Value,
    raw_props: &[Map<String, Value>],
    id_index: &IdIndex,
    final_url: &Url,
    errors: &mut Vec<String>,
) {
    let Some(map) = resolve_object(val, raw_props, id_index, final_url) else {
        errors.push("aggregateRating must be an AggregateRating object".into());
        return;
    };
    validate_aggregate_rating_map(map, errors);
}

fn validate_aggregate_rating_map(map: &Map<String, Value>, errors: &mut Vec<String>) {
    validate_rating_bounds(map, errors);

    let rating_count = map.get("ratingCount").and_then(parse_numeric_value);
    let review_count = map.get("reviewCount").and_then(parse_numeric_value);

    match (rating_count, review_count) {
        (Some(rc), _) if rc <= 0.0 => {
            errors.push(format!("ratingCount must be > 0 (got {rc})"));
        }
        (_, Some(rvc)) if rvc <= 0.0 => {
            errors.push(format!("reviewCount must be > 0 (got {rvc})"));
        }
        (None, None) => {
            if map.contains_key("ratingCount") {
                errors.push("ratingCount must be a positive number".into());
            } else if map.contains_key("reviewCount") {
                errors.push("reviewCount must be a positive number".into());
            }
        }
        _ => {}
    }
}

fn validate_rating_bounds(map: &Map<String, Value>, errors: &mut Vec<String>) {
    let worst = map
        .get("worstRating")
        .and_then(parse_numeric_value)
        .unwrap_or(1.0);
    let best = map
        .get("bestRating")
        .and_then(parse_numeric_value)
        .unwrap_or(5.0);

    let Some(raw_rating) = map.get("ratingValue") else {
        return;
    };
    let Some(rating_val) = parse_numeric_value(raw_rating) else {
        errors.push("ratingValue must be numeric".into());
        return;
    };

    if rating_val < worst || rating_val > best {
        errors.push(format!(
            "ratingValue ({rating_val}) is out of bounds [{worst}..{best}]"
        ));
    }
}

fn check_relative_media_urls(
    entity: &mut SchemaEntity,
    map: &Map<String, Value>,
    findings: &mut Vec<SchemaFinding>,
) {
    for media_prop in ["image", "logo", "thumbnailUrl"] {
        let Some(val) = map.get(media_prop) else {
            continue;
        };
        let mut urls = Vec::new();
        collect_media_url_strings(val, &mut urls);

        let relative_urls: Vec<&String> = urls
            .iter()
            .filter(|u| !u.is_empty() && !is_absolute_http_url(u))
            .collect();
        if !relative_urls.is_empty() {
            mark_prop_status(entity, media_prop, SchemaPropStatus::Warning);
            if entity.status == SchemaEntityStatus::Informational
                || entity.status == SchemaEntityStatus::Eligible
            {
                entity.status = SchemaEntityStatus::Warnings;
            }
            findings.push(SchemaFinding {
                code: "schema_relative_media_url".into(),
                severity: SchemaSeverity::Warning,
                category: "Parity".into(),
                entity_type: Some(entity.primary_type.clone()),
                message: format!(
                    "{} property \"{media_prop}\" uses a relative or non-HTTP URL: {}",
                    entity.primary_type,
                    truncate_chars(relative_urls[0], 100)
                ),
                remediation: format!(
                    "Replace relative {media_prop} URLs in {} with full absolute https:// URLs.",
                    entity.primary_type
                ),
            });
        }
    }
}

fn collect_media_url_strings(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_owned());
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_media_url_strings(item, out);
            }
        }
        Value::Object(obj) => {
            for key in ["url", "contentUrl"] {
                if let Some(v) = obj.get(key) {
                    collect_media_url_strings(v, out);
                }
            }
        }
        _ => {}
    }
}

fn normalize_tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| tok.len() >= 2 && !STOPWORDS.contains(tok))
        .map(str::to_owned)
        .collect()
}

fn normalize_alnum_phrase(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn token_overlap_ratio(a: &str, b: &str) -> f32 {
    let norm_a = normalize_alnum_phrase(a);
    let norm_b = normalize_alnum_phrase(b);
    if norm_a.is_empty() || norm_b.is_empty() {
        return 0.0;
    }
    if norm_a == norm_b || norm_a.contains(&norm_b) || norm_b.contains(&norm_a) {
        return 1.0;
    }
    let set_a: HashSet<String> = normalize_tokens(a).into_iter().collect();
    let set_b: HashSet<String> = normalize_tokens(b).into_iter().collect();
    let denom = set_a.len().min(set_b.len());
    if denom == 0 {
        return 0.0;
    }
    let shared = set_a.intersection(&set_b).count();
    shared as f32 / denom as f32
}

fn is_primary_content_type(ty: &str) -> Option<u8> {
    match canonical_rich_type(ty) {
        Some("Article" | "Product" | "SoftwareApplication" | "Recipe" | "Event") => Some(1),
        _ if matches!(
            ty,
            "WebPage"
                | "AboutPage"
                | "ContactPage"
                | "CollectionPage"
                | "ItemPage"
                | "ProfilePage"
                | "CheckoutPage"
                | "QAPage"
        ) =>
        {
            Some(2)
        }
        _ => None,
    }
}

fn find_primary_content_entity(entities: &[SchemaEntity]) -> Option<usize> {
    let mut best: Option<(u8, u8, usize)> = None;
    for (idx, entity) in entities.iter().enumerate() {
        let Some(priority) = entity.types.iter().find_map(|t| is_primary_content_type(t)) else {
            continue;
        };
        let depth_rank = if entity.depth == 0 { 0 } else { entity.depth };
        let key = (priority, depth_rank, idx);
        if best.is_none_or(|b| key < b) {
            best = Some(key);
        }
    }
    best.map(|(_, _, idx)| idx)
}

fn check_headline_parity(
    entities: &[SchemaEntity],
    raw_props: &[Map<String, Value>],
    dom: &PageDomContext,
    parity_checks: &mut Vec<SchemaParityCheck>,
    findings: &mut Vec<SchemaFinding>,
) {
    let Some(idx) = find_primary_content_entity(entities) else {
        return;
    };
    let entity = &entities[idx];
    let map = &raw_props[idx];
    let schema_title = map
        .get("headline")
        .and_then(extract_first_string)
        .or_else(|| map.get("name").and_then(extract_first_string));
    let Some(schema_title) = schema_title else {
        return;
    };

    let h1_overlap = dom
        .h1
        .as_deref()
        .map(|h| token_overlap_ratio(&schema_title, h))
        .unwrap_or(0.0);
    let title_overlap = dom
        .title
        .as_deref()
        .map(|t| token_overlap_ratio(&schema_title, t))
        .unwrap_or(0.0);

    let best_overlap = h1_overlap.max(title_overlap);
    let matched = best_overlap >= 0.45;
    let html_value = dom
        .h1
        .clone()
        .or_else(|| dom.title.clone())
        .unwrap_or_else(|| "(missing H1 and <title>)".into());

    let detail = if matched {
        let pct = (best_overlap * 100.0).round() as u8;
        if h1_overlap >= title_overlap && dom.h1.is_some() {
            format!("Matches visible H1 ({pct}% token overlap).")
        } else {
            format!("Matches <title> ({pct}% token overlap).")
        }
    } else {
        format!(
            "{} headline/name does not match visible H1 or <title>.",
            entity.primary_type
        )
    };

    parity_checks.push(SchemaParityCheck {
        label: "Headline / Name vs H1 & Title".into(),
        schema_value: truncate_chars(&schema_title, 120),
        html_value: truncate_chars(&html_value, 120),
        matched,
        detail: detail.clone(),
    });

    if !matched {
        findings.push(SchemaFinding {
            code: "schema_parity_headline_mismatch".into(),
            severity: SchemaSeverity::Warning,
            category: "Parity".into(),
            entity_type: Some(entity.primary_type.clone()),
            message: format!(
                "{} title \"{}\" disagrees with page H1/title \"{}\".",
                entity.primary_type,
                truncate_chars(&schema_title, 80),
                truncate_chars(&html_value, 80)
            ),
            remediation: "Align structured data headline/name with the page's visible <h1> and <title> for 1:1 parity.".into(),
        });
    }
}

fn reference_page_url(dom: &PageDomContext) -> Url {
    dom.canonical
        .as_deref()
        .and_then(|c| dom.final_url.join(c).ok())
        .unwrap_or_else(|| dom.final_url.clone())
}

fn urls_match_host_and_path(raw_candidate: &str, reference: &Url) -> bool {
    let Ok(candidate) = reference.join(raw_candidate.trim()) else {
        return false;
    };
    same_page_without_fragment(&candidate, reference)
}

fn check_schema_url_parity(
    entities: &[SchemaEntity],
    raw_props: &[Map<String, Value>],
    dom: &PageDomContext,
    parity_checks: &mut Vec<SchemaParityCheck>,
    findings: &mut Vec<SchemaFinding>,
) {
    let primary_idx = find_primary_content_entity(entities);
    let candidate = primary_idx
        .and_then(|idx| {
            raw_props[idx]
                .get("url")
                .and_then(extract_first_string)
                .map(|u| (idx, u))
        })
        .or_else(|| {
            entities.iter().enumerate().find_map(|(idx, e)| {
                if e.primary_type == "WebPage" {
                    raw_props[idx]
                        .get("url")
                        .and_then(extract_first_string)
                        .map(|u| (idx, u))
                } else {
                    None
                }
            })
        });

    let Some((idx, schema_url)) = candidate else {
        return;
    };
    let ref_url = reference_page_url(dom);
    let matched = urls_match_host_and_path(&schema_url, &ref_url);

    let detail = if matched {
        "Schema URL matches page canonical/final URL.".into()
    } else {
        format!(
            "{} url \"{}\" does not match page URL \"{}\".",
            entities[idx].primary_type,
            schema_url,
            ref_url
        )
    };

    parity_checks.push(SchemaParityCheck {
        label: "Schema URL vs Canonical / Page URL".into(),
        schema_value: truncate_chars(&schema_url, 140),
        html_value: truncate_chars(ref_url.as_str(), 140),
        matched,
        detail: detail.clone(),
    });

    if !matched {
        findings.push(SchemaFinding {
            code: "schema_parity_url_mismatch".into(),
            severity: SchemaSeverity::Warning,
            category: "Parity".into(),
            entity_type: Some(entities[idx].primary_type.clone()),
            message: detail,
            remediation: "Set the primary schema entity \"url\" to match the page's canonical URL."
                .into(),
        });
    }
}

fn check_faq_dom_parity(
    entities: &[SchemaEntity],
    raw_props: &[Map<String, Value>],
    id_index: &IdIndex,
    dom: &PageDomContext,
    parity_checks: &mut Vec<SchemaParityCheck>,
    findings: &mut Vec<SchemaFinding>,
) {
    let mut question_texts = Vec::new();
    for (idx, entity) in entities.iter().enumerate() {
        if !entity.types.iter().any(|t| t == "FAQPage") {
            continue;
        }
        let Some(main_val) = raw_props[idx].get("mainEntity") else {
            continue;
        };
        for q in collect_resolved_objects(main_val, raw_props, id_index, &dom.final_url) {
            if let Some(name) = q.get("name").and_then(extract_first_string) {
                question_texts.push(name);
            }
        }
    }

    if question_texts.is_empty() {
        return;
    }

    let normalized_dom = normalize_alnum_phrase(&dom.visible_text_lower);
    let mut visible_count = 0usize;
    let mut missing_questions = Vec::new();

    for q_text in &question_texts {
        let norm_q = normalize_alnum_phrase(q_text);
        if !norm_q.is_empty() && normalized_dom.contains(&norm_q) {
            visible_count += 1;
        } else {
            missing_questions.push(truncate_chars(q_text, 70));
        }
    }

    let total = question_texts.len();
    let matched = visible_count == total;
    let detail = if matched {
        format!("All {total} FAQPage question(s) are present in visible HTML text.")
    } else {
        format!(
            "{} of {total} FAQPage question(s) not found in visible HTML: {}",
            missing_questions.len(),
            missing_questions.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
        )
    };

    parity_checks.push(SchemaParityCheck {
        label: "FAQPage Questions in Visible DOM".into(),
        schema_value: format!("{total} FAQ question(s) in schema"),
        html_value: format!("{visible_count}/{total} visible in HTML"),
        matched,
        detail: detail.clone(),
    });

    if !matched {
        findings.push(SchemaFinding {
            code: "schema_parity_faq_hidden".into(),
            severity: SchemaSeverity::Warning,
            category: "Parity".into(),
            entity_type: Some("FAQPage".into()),
            message: detail,
            remediation: "Render every FAQPage question and answer in visible SSR HTML so structured data matches user-visible content 1:1.".into(),
        });
    }
}

fn breadcrumb_item_name(
    item: &Map<String, Value>,
    raw_props: &[Map<String, Value>],
    id_index: &IdIndex,
    final_url: &Url,
) -> Option<String> {
    item.get("name")
        .and_then(extract_first_string)
        .or_else(|| {
            item.get("item")
                .and_then(|v| resolve_object(v, raw_props, id_index, final_url))
                .and_then(|obj| obj.get("name"))
                .and_then(extract_first_string)
        })
}

fn breadcrumb_item_url(
    item: &Map<String, Value>,
    raw_props: &[Map<String, Value>],
    id_index: &IdIndex,
    final_url: &Url,
) -> Option<String> {
    let val = item.get("item")?;
    match val {
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_owned())
            }
        }
        Value::Object(_) => resolve_object(val, raw_props, id_index, final_url).and_then(|obj| {
            obj.get("@id")
                .or_else(|| obj.get("url"))
                .and_then(extract_first_string)
        }),
        _ => None,
    }
}

fn check_breadcrumb_parity(
    entities: &[SchemaEntity],
    raw_props: &[Map<String, Value>],
    id_index: &IdIndex,
    dom: &PageDomContext,
    parity_checks: &mut Vec<SchemaParityCheck>,
    findings: &mut Vec<SchemaFinding>,
) {
    let bc_idx = entities
        .iter()
        .position(|e| e.types.iter().any(|t| t == "BreadcrumbList"));
    let Some(idx) = bc_idx else {
        return;
    };
    let Some(list_val) = raw_props[idx].get("itemListElement") else {
        return;
    };
    let mut items = collect_resolved_objects(list_val, raw_props, id_index, &dom.final_url);
    if items.is_empty() {
        return;
    }

    items.sort_by_key(|item| {
        item.get("position")
            .and_then(parse_numeric_value)
            .map(|n| n.round() as i64)
            .unwrap_or(i64::MAX)
    });

    let Some(last_item) = items.last() else {
        return;
    };

    let ref_url = reference_page_url(dom);
    let last_url = breadcrumb_item_url(last_item, raw_props, id_index, &dom.final_url);
    let last_name = breadcrumb_item_name(last_item, raw_props, id_index, &dom.final_url);

    let (matched, schema_val, html_val, detail) = if let Some(ref crumb_url) = last_url {
        let ok = urls_match_host_and_path(crumb_url, &ref_url);
        let msg = if ok {
            "Final BreadcrumbList item URL matches the current page URL.".into()
        } else {
            format!(
                "Final BreadcrumbList item \"{crumb_url}\" does not match page URL \"{}\".",
                ref_url
            )
        };
        (ok, crumb_url.clone(), ref_url.to_string(), msg)
    } else if let Some(ref crumb_name) = last_name {
        let slug = ref_url
            .path_segments()
            .and_then(|mut segs| segs.next_back())
            .unwrap_or("")
            .replace(['-', '_'], " ");
        let h1_match = dom
            .h1
            .as_deref()
            .is_some_and(|h| token_overlap_ratio(crumb_name, h) >= 0.45);
        let title_match = dom
            .title
            .as_deref()
            .is_some_and(|t| token_overlap_ratio(crumb_name, t) >= 0.45);
        let slug_match = !slug.is_empty() && token_overlap_ratio(crumb_name, &slug) >= 0.45;
        let ok = h1_match || title_match || slug_match;
        let html_ref = dom
            .h1
            .clone()
            .or_else(|| dom.title.clone())
            .unwrap_or_else(|| ref_url.path().to_owned());
        let msg = if ok {
            "Final BreadcrumbList crumb name aligns with the current page.".into()
        } else {
            format!(
                "Final BreadcrumbList crumb \"{crumb_name}\" does not align with page H1/title or path."
            )
        };
        (ok, crumb_name.clone(), html_ref, msg)
    } else {
        return;
    };

    parity_checks.push(SchemaParityCheck {
        label: "BreadcrumbList Final Crumb vs Page".into(),
        schema_value: truncate_chars(&schema_val, 140),
        html_value: truncate_chars(&html_val, 140),
        matched,
        detail: detail.clone(),
    });

    if !matched {
        findings.push(SchemaFinding {
            code: "schema_parity_breadcrumb_mismatch".into(),
            severity: SchemaSeverity::Warning,
            category: "Parity".into(),
            entity_type: Some("BreadcrumbList".into()),
            message: detail,
            remediation: "Ensure the final BreadcrumbList entry corresponds to the current page URL or heading.".into(),
        });
    }
}

fn check_social_hygiene(
    social: &SocialCardMeta,
    dom: &PageDomContext,
    parity_checks: &mut Vec<SchemaParityCheck>,
    findings: &mut Vec<SchemaFinding>,
) {
    if let Some(ref og_url) = social.og_url {
        let ref_url = reference_page_url(dom);
        let matched = urls_match_host_and_path(og_url, &ref_url);
        let detail = if matched {
            "og:url matches canonical/final page URL.".into()
        } else {
            format!("og:url \"{og_url}\" does not match page URL \"{ref_url}\".")
        };
        parity_checks.push(SchemaParityCheck {
            label: "OpenGraph og:url vs Canonical / Page URL".into(),
            schema_value: truncate_chars(og_url, 140),
            html_value: truncate_chars(ref_url.as_str(), 140),
            matched,
            detail: detail.clone(),
        });
        if !matched {
            findings.push(SchemaFinding {
                code: "social_og_url_mismatch".into(),
                severity: SchemaSeverity::Warning,
                category: "Social".into(),
                entity_type: None,
                message: detail,
                remediation: "Set <meta property=\"og:url\"> to the page's canonical absolute URL."
                    .into(),
            });
        }
    }

    if let Some(ref og_img) = social.og_image
        && !social.og_image_is_absolute
    {
        findings.push(SchemaFinding {
            code: "social_og_image_relative".into(),
            severity: SchemaSeverity::Warning,
            category: "Social".into(),
            entity_type: None,
            message: format!("og:image uses a relative URL: \"{og_img}\"."),
            remediation: "Use an absolute https:// URL for <meta property=\"og:image\"> so social scrapers can fetch the preview card.".into(),
        });
    }

    if let Some(ref tw_img) = social.twitter_image
        && !social.twitter_image_is_absolute
    {
        findings.push(SchemaFinding {
            code: "social_twitter_image_relative".into(),
            severity: SchemaSeverity::Warning,
            category: "Social".into(),
            entity_type: None,
            message: format!("twitter:image uses a relative URL: \"{tw_img}\"."),
            remediation: "Use an absolute https:// URL for <meta name=\"twitter:image\">.".into(),
        });
    }

    let mut missing_core_og = Vec::new();
    if social.og_title.is_none() {
        missing_core_og.push("og:title");
    }
    if social.og_description.is_none() {
        missing_core_og.push("og:description");
    }
    if social.og_image.is_none() {
        missing_core_og.push("og:image");
    }
    if !missing_core_og.is_empty() {
        findings.push(SchemaFinding {
            code: "social_og_incomplete".into(),
            severity: SchemaSeverity::Warning,
            category: "Social".into(),
            entity_type: None,
            message: format!(
                "Missing core OpenGraph tag(s): {}.",
                missing_core_og.join(", ")
            ),
            remediation: "Include og:title, og:description, and an absolute og:image meta tag for rich link previews.".into(),
        });
    }
}

fn check_discovery_hygiene(discovery: &DiscoveryMeta, findings: &mut Vec<SchemaFinding>) {
    if discovery.hreflang_links.is_empty() {
        return;
    }

    let invalid_langs: Vec<&str> = discovery
        .hreflang_links
        .iter()
        .filter(|l| !l.is_valid_bcp47)
        .map(|l| l.lang.as_str())
        .collect();
    if !invalid_langs.is_empty() {
        findings.push(SchemaFinding {
            code: "discovery_invalid_hreflang".into(),
            severity: SchemaSeverity::Warning,
            category: "Discovery".into(),
            entity_type: None,
            message: format!(
                "Invalid BCP-47 hreflang code(s): {}.",
                invalid_langs.join(", ")
            ),
            remediation: "Use valid BCP-47 codes with hyphens (for example en, en-US, de-DE, zh-Hans, or x-default).".into(),
        });
    }

    if !discovery.has_x_default {
        findings.push(SchemaFinding {
            code: "discovery_missing_x_default".into(),
            severity: SchemaSeverity::Warning,
            category: "Discovery".into(),
            entity_type: None,
            message: "Hreflang links are present without an x-default fallback entry.".into(),
            remediation: "Add <link rel=\"alternate\" hreflang=\"x-default\" href=\"...\"> for users whose language does not match a regional variant.".into(),
        });
    }

    if !discovery.hreflang_links.iter().any(|l| l.is_self) {
        findings.push(SchemaFinding {
            code: "discovery_missing_self_hreflang".into(),
            severity: SchemaSeverity::Info,
            category: "Discovery".into(),
            entity_type: None,
            message: "Hreflang set does not include a self-referencing link to this URL.".into(),
            remediation: "Include a self-referencing hreflang link matching this page's canonical URL.".into(),
        });
    }
}

fn compute_health_score(
    entities_count: usize,
    syntax_error_count: u32,
    rich_results: &[RichResultEligibility],
    parity_checks: &[SchemaParityCheck],
    findings: &[SchemaFinding],
    social: &SocialCardMeta,
) -> u8 {
    let has_og = social.og_title.is_some()
        || social.og_description.is_some()
        || social.og_image.is_some()
        || social.og_url.is_some()
        || social.og_type.is_some();

    let syntax_penalty = (syntax_error_count as i32 * 25).min(50);

    if entities_count == 0 {
        let base = if has_og { 55 } else { 40 };
        return (base - syntax_penalty).clamp(0, 100) as u8;
    }

    let ineligible_count = rich_results.iter().filter(|r| !r.eligible).count() as i32;
    let rich_penalty = (ineligible_count * 15).min(35);

    let parity_mismatch_count = parity_checks.iter().filter(|p| !p.matched).count() as i32;
    let parity_penalty = (parity_mismatch_count * 8).min(24);

    let warning_count = findings
        .iter()
        .filter(|f| f.severity == SchemaSeverity::Warning)
        .count() as i32;
    let warning_penalty = (warning_count * 4).min(20);

    let score = 100 - syntax_penalty - rich_penalty - parity_penalty - warning_penalty;
    score.clamp(0, 100) as u8
}

/// Compare two structured data analyses of the same URL across crawls and report deterministic diffs.
pub fn diff_structured_data(
    older: &StructuredDataAnalysis,
    newer: &StructuredDataAnalysis,
) -> Vec<SchemaDiff> {
    let mut diffs = Vec::new();

    // 1. Entity @type multiset diffs.
    let mut old_types: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &older.entities {
        *old_types.entry(e.primary_type.as_str()).or_insert(0) += 1;
    }
    let mut new_types: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &newer.entities {
        *new_types.entry(e.primary_type.as_str()).or_insert(0) += 1;
    }

    let all_types: BTreeSet<&str> = old_types
        .keys()
        .chain(new_types.keys())
        .copied()
        .collect();
    for ty in all_types {
        let old_c = old_types.get(ty).copied().unwrap_or(0);
        let new_c = new_types.get(ty).copied().unwrap_or(0);
        if new_c > old_c {
            let delta = new_c - old_c;
            let noun = if new_c == 1 { "entity" } else { "entities" };
            let summary = if old_c == 0 {
                format!("Added {ty} schema ({new_c} {noun}).")
            } else {
                format!("Added {delta} {ty} schema ({old_c} -> {new_c}).")
            };
            diffs.push(SchemaDiff {
                kind: SchemaDiffKind::Added,
                target: ty.to_owned(),
                summary,
            });
        } else if old_c > new_c {
            let delta = old_c - new_c;
            let summary = if new_c == 0 {
                format!("Removed {ty} schema (was {old_c}).")
            } else {
                format!("Removed {delta} {ty} schema ({old_c} -> {new_c}).")
            };
            diffs.push(SchemaDiff {
                kind: SchemaDiffKind::Removed,
                target: ty.to_owned(),
                summary,
            });
        }
    }

    // 2. Rich Result eligibility regressions and fixes.
    let mut old_rich: BTreeMap<(&str, &str), (usize, usize)> = BTreeMap::new();
    for r in &older.rich_results {
        let entry = old_rich
            .entry((r.feature.as_str(), r.schema_type.as_str()))
            .or_insert((0, 0));
        if r.eligible {
            entry.0 += 1;
        }
        entry.1 += 1;
    }
    let mut new_rich: BTreeMap<(&str, &str), (usize, usize)> = BTreeMap::new();
    for r in &newer.rich_results {
        let entry = new_rich
            .entry((r.feature.as_str(), r.schema_type.as_str()))
            .or_insert((0, 0));
        if r.eligible {
            entry.0 += 1;
        }
        entry.1 += 1;
    }

    let all_rich_keys: BTreeSet<(&str, &str)> = old_rich
        .keys()
        .chain(new_rich.keys())
        .copied()
        .collect();
    for key in all_rich_keys {
        let (feature, schema_type) = key;
        let target = format!("{feature} ({schema_type})");
        match (old_rich.get(&key), new_rich.get(&key)) {
            (Some(&(old_elig, _)), Some(&(new_elig, new_total))) => {
                if old_elig > 0 && new_elig == 0 {
                    let detail = newer
                        .rich_results
                        .iter()
                        .find(|r| r.feature == feature && r.schema_type == schema_type && !r.eligible)
                        .map(|r| {
                            let mut issues = r.missing_required.clone();
                            issues.extend(r.invalid_fields.clone());
                            if issues.is_empty() {
                                String::new()
                            } else {
                                format!(" ({})", issues.join(", "))
                            }
                        })
                        .unwrap_or_default();
                    diffs.push(SchemaDiff {
                        kind: SchemaDiffKind::Regressed,
                        target,
                        summary: format!(
                            "{feature} rich result regressed from eligible to ineligible{detail}."
                        ),
                    });
                } else if old_elig == 0 && new_elig > 0 {
                    diffs.push(SchemaDiff {
                        kind: SchemaDiffKind::Fixed,
                        target,
                        summary: format!("{feature} rich result fixed and is now eligible."),
                    });
                } else if new_elig < old_elig && new_total >= old_elig {
                    diffs.push(SchemaDiff {
                        kind: SchemaDiffKind::Regressed,
                        target,
                        summary: format!(
                            "Eligible {feature} rich results dropped ({old_elig} -> {new_elig})."
                        ),
                    });
                } else if new_elig > old_elig && old_elig > 0 {
                    diffs.push(SchemaDiff {
                        kind: SchemaDiffKind::Fixed,
                        target,
                        summary: format!(
                            "Eligible {feature} rich results increased ({old_elig} -> {new_elig})."
                        ),
                    });
                }
            }
            (Some(&(old_elig, _)), None) if old_elig > 0 => {
                diffs.push(SchemaDiff {
                    kind: SchemaDiffKind::Regressed,
                    target,
                    summary: format!("Lost eligible {feature} rich result."),
                });
            }
            (None, Some(&(new_elig, _))) if new_elig > 0 => {
                diffs.push(SchemaDiff {
                    kind: SchemaDiffKind::Added,
                    target,
                    summary: format!("Gained eligible {feature} rich result."),
                });
            }
            _ => {}
        }
    }

    // 3. JSON-LD syntax errors introduced or fixed.
    if newer.syntax_error_count > older.syntax_error_count {
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Regressed,
            target: "JSON-LD Syntax".into(),
            summary: format!(
                "JSON-LD syntax errors introduced ({} -> {}).",
                older.syntax_error_count, newer.syntax_error_count
            ),
        });
    } else if newer.syntax_error_count < older.syntax_error_count {
        let summary = if newer.syntax_error_count == 0 {
            format!(
                "Fixed all {} JSON-LD syntax error(s).",
                older.syntax_error_count
            )
        } else {
            format!(
                "Reduced JSON-LD syntax errors ({} -> {}).",
                older.syntax_error_count, newer.syntax_error_count
            )
        };
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Fixed,
            target: "JSON-LD Syntax".into(),
            summary,
        });
    }

    // 4. OpenGraph / Twitter card additions, regressions, and fixes.
    let old_pct = older.social.card_completeness_pct;
    let new_pct = newer.social.card_completeness_pct;
    if old_pct == 0 && new_pct > 0 {
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Added,
            target: "Social Cards".into(),
            summary: format!("Added OpenGraph/Twitter card metadata ({new_pct}% complete)."),
        });
    } else if old_pct > 0 && new_pct == 0 {
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Removed,
            target: "Social Cards".into(),
            summary: format!("Removed all OpenGraph/Twitter card metadata (was {old_pct}%)."),
        });
    } else if new_pct < old_pct {
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Regressed,
            target: "Social Cards".into(),
            summary: format!("Social card completeness dropped ({old_pct}% -> {new_pct}%)."),
        });
    } else if new_pct > old_pct {
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Fixed,
            target: "Social Cards".into(),
            summary: format!("Social card completeness improved ({old_pct}% -> {new_pct}%)."),
        });
    }

    if older.social.og_image_is_absolute
        && newer.social.og_image.is_some()
        && !newer.social.og_image_is_absolute
    {
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Regressed,
            target: "OpenGraph Image".into(),
            summary: "og:image regressed from absolute URL to relative URL.".into(),
        });
    } else if older.social.og_image.is_some()
        && !older.social.og_image_is_absolute
        && newer.social.og_image_is_absolute
    {
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Fixed,
            target: "OpenGraph Image".into(),
            summary: "og:image fixed to use an absolute HTTP(S) URL.".into(),
        });
    }

    // 5. Health score swings >= 10 pts.
    let score_delta = newer.health_score as i16 - older.health_score as i16;
    if score_delta.abs() >= 10 {
        diffs.push(SchemaDiff {
            kind: SchemaDiffKind::Changed,
            target: "Health Score".into(),
            summary: format!(
                "Structured data health score changed from {} to {} ({score_delta:+}).",
                older.health_score, newer.health_score
            ),
        });
    }

    diffs
}
