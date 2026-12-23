use std::sync::OnceLock;

use scraper::{ElementRef, Html, Node, Selector};
use serde_json::{Map, Value};
use url::Url;

use crate::parser::document_base_url;
use crate::schema_types::{
    DiscoveryMeta, FeedLink, HreflangLink, JsonLdBlock, SchemaEntity, SchemaEntityStatus,
    SchemaPropStatus, SchemaProperty, SchemaSyntax, SchemaValueKind, SocialCardMeta,
};

const MAX_SCHEMA_DEPTH: u8 = 6;
const MAX_RAW_PREVIEW_CHARS: usize = 600;
const MAX_PROP_PREVIEW_CHARS: usize = 160;

/// DOM context captured alongside structured data for 1:1 HTML parity validation.
#[derive(Clone, Debug)]
pub struct PageDomContext {
    pub final_url: Url,
    pub title: Option<String>,
    pub h1: Option<String>,
    pub canonical: Option<String>,
    pub meta_description: Option<String>,
    pub visible_text_lower: String,
    pub heading_texts: Vec<String>,
}

/// Extracted entity paired with its full raw property map and `@id` references for validation.
#[derive(Clone, Debug)]
pub struct ExtractedEntity {
    pub entity: SchemaEntity,
    pub raw_props: Map<String, Value>,
    pub id_refs: Vec<(String, String)>,
}

/// Intermediate deterministic extraction output passed into `validate_structured_data`.
#[derive(Clone, Debug)]
pub struct ExtractedStructuredData {
    pub json_ld_blocks: Vec<JsonLdBlock>,
    pub entities: Vec<ExtractedEntity>,
    pub json_ld_count: u32,
    pub microdata_count: u32,
    pub rdfa_count: u32,
    pub syntax_error_count: u32,
    pub social: SocialCardMeta,
    pub discovery: DiscoveryMeta,
    pub dom: PageDomContext,
}

fn selector_script() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("script").expect("valid static selector"))
}

fn selector_meta() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("meta").expect("valid static selector"))
}

fn selector_link() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("link").expect("valid static selector"))
}

fn selector_html() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("html").expect("valid static selector"))
}

fn selector_title() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("title").expect("valid static selector"))
}

fn selector_body() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("body").expect("valid static selector"))
}

fn selector_headings() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("h1, h2, h3, h4, h5, h6").expect("valid static selector"))
}

fn selector_itemscope() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("[itemscope]").expect("valid static selector"))
}

fn selector_typeof() -> &'static Selector {
    static SEL: OnceLock<Selector> = OnceLock::new();
    SEL.get_or_init(|| Selector::parse("[typeof]").expect("valid static selector"))
}

/// Extract JSON-LD, Microdata, RDFa, Social Cards, Discovery metadata, and DOM parity context
/// deterministically from raw HTML.
pub fn extract_structured_data(html: &str, final_url: &Url) -> ExtractedStructuredData {
    let doc = Html::parse_document(html);

    let mut json_ld_blocks = Vec::new();
    let mut entities = Vec::new();
    let mut syntax_error_count = 0u32;

    let json_ld_count = extract_json_ld(
        &doc,
        &mut json_ld_blocks,
        &mut entities,
        &mut syntax_error_count,
    );
    let microdata_count = extract_microdata(&doc, &mut entities);
    let rdfa_count = extract_rdfa(&doc, &mut entities);
    let social = extract_social_cards(&doc);
    let base_url = document_base_url(&doc, final_url);
    let discovery = extract_discovery_meta(&doc, final_url, &base_url);
    let dom = extract_dom_context(&doc, final_url, &base_url);

    ExtractedStructuredData {
        json_ld_blocks,
        entities,
        json_ld_count,
        microdata_count,
        rdfa_count,
        syntax_error_count,
        social,
        discovery,
        dom,
    }
}

pub(crate) fn clean_text(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut iter = input.chars();
    let truncated: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}

/// Normalize a Schema.org type name by stripping common namespace prefixes.
pub(crate) fn normalize_schema_type(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stripped = if lower.starts_with("https://schema.org/") {
        &trimmed["https://schema.org/".len()..]
    } else if lower.starts_with("http://schema.org/") {
        &trimmed["http://schema.org/".len()..]
    } else if lower.starts_with("https://www.schema.org/") {
        &trimmed["https://www.schema.org/".len()..]
    } else if lower.starts_with("http://www.schema.org/") {
        &trimmed["http://www.schema.org/".len()..]
    } else if lower.starts_with("https://schema.org#") {
        &trimmed["https://schema.org#".len()..]
    } else if lower.starts_with("http://schema.org#") {
        &trimmed["http://schema.org#".len()..]
    } else if lower.starts_with("schema:") {
        &trimmed["schema:".len()..]
    } else {
        trimmed
    };
    stripped.trim().trim_start_matches('/').trim_start_matches('#').to_owned()
}

/// Check if a string is a valid absolute HTTP(S) URL with a non-empty host.
pub(crate) fn is_absolute_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    Url::parse(trimmed)
        .ok()
        .is_some_and(|u| u.host_str().is_some_and(|h| !h.is_empty()))
}

/// Validate an ISO-8601 date prefix (`YYYY-MM-DD`, optionally followed by `T...` or space).
pub(crate) fn is_iso_date_prefix(raw: &str) -> bool {
    let s = raw.trim();
    let bytes = s.as_bytes();
    if bytes.len() < 10 {
        return false;
    }
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let year_ok = bytes[0..4].iter().all(u8::is_ascii_digit);
    let month_ok = bytes[5..7].iter().all(u8::is_ascii_digit);
    let day_ok = bytes[8..10].iter().all(u8::is_ascii_digit);
    if !year_ok || !month_ok || !day_ok {
        return false;
    }
    let year: u16 = s[0..4].parse().unwrap_or(0);
    let month: u8 = s[5..7].parse().unwrap_or(0);
    let day: u8 = s[8..10].parse().unwrap_or(0);
    if !(1000..=2999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return false;
    }
    if bytes.len() == 10 {
        return true;
    }
    matches!(bytes[10], b'T' | b't' | b' ')
}

/// Validate a BCP-47 hreflang tag (including `x-default`, language, optional script/region/variant).
pub(crate) fn is_valid_bcp47_tag(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.eq_ignore_ascii_case("x-default") {
        return true;
    }
    if trimmed.contains('_') || trimmed.contains(' ') {
        return false;
    }

    let parts: Vec<&str> = trimmed.split('-').collect();
    let Some(lang) = parts.first() else {
        return false;
    };
    if !(2..=3).contains(&lang.len()) || !lang.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }

    let mut idx = 1;

    // Optional ISO 15924 script subtag (4 alpha chars, e.g. Hans, Latn).
    if let Some(part) = parts.get(idx)
        && part.len() == 4
        && part.bytes().all(|b| b.is_ascii_alphabetic())
    {
        idx += 1;
    }

    // Optional ISO 3166-1 alpha-2 (2 alpha) or UN M.49 (3 digit) region subtag.
    if let Some(part) = parts.get(idx) {
        let is_alpha_region = part.len() == 2 && part.bytes().all(|b| b.is_ascii_alphabetic());
        let is_num_region = part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit());
        if is_alpha_region || is_num_region {
            idx += 1;
        }
    }

    // Optional variant subtags (5..=8 alnum or 1 digit + 3 alnum).
    while let Some(part) = parts.get(idx) {
        let is_long_variant =
            (5..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric());
        let is_digit_variant = part.len() == 4
            && part.as_bytes()[0].is_ascii_digit()
            && part.bytes().skip(1).all(|b| b.is_ascii_alphanumeric());
        if is_long_variant || is_digit_variant {
            idx += 1;
        } else {
            return false;
        }
    }

    true
}

fn preprocess_json_ld(raw: &str) -> &str {
    let mut s = raw.trim_start_matches('\u{feff}').trim();

    if let Some(inner) = s.strip_prefix("<!--").and_then(|rest| rest.strip_suffix("-->")) {
        s = inner.trim();
    }
    if let Some(inner) = s
        .strip_prefix("/*<![CDATA[*/")
        .and_then(|rest| rest.strip_suffix("/*]]>*/"))
    {
        s = inner.trim();
    } else if let Some(inner) = s
        .strip_prefix("<![CDATA[")
        .and_then(|rest| rest.strip_suffix("]]>"))
    {
        s = inner.trim();
    }

    s
}

fn format_json_parse_error(err: &serde_json::Error) -> String {
    let line = err.line();
    let col = err.column();
    let raw = err.to_string();
    let suffix = format!(" at line {line} column {col}");
    let clean = raw.strip_suffix(&suffix).unwrap_or(&raw);
    format!("Line {line}, col {col}: {clean}")
}

fn extract_json_ld_context(val: &Value) -> Option<String> {
    match val {
        Value::Object(map) => map.get("@context").and_then(summarize_context_value),
        Value::Array(arr) => arr.iter().find_map(extract_json_ld_context),
        _ => None,
    }
}

fn summarize_context_value(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        }
        Value::Array(arr) => {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(summarize_context_value)
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join(", "))
            }
        }
        Value::Object(map) => {
            if let Some(vocab) = map.get("@vocab").and_then(Value::as_str) {
                let trimmed = vocab.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
            Some(truncate_chars(&Value::Object(map.clone()).to_string(), 120))
        }
        _ => None,
    }
}

fn extract_json_ld(
    doc: &Html,
    blocks: &mut Vec<JsonLdBlock>,
    entities: &mut Vec<ExtractedEntity>,
    syntax_error_count: &mut u32,
) -> u32 {
    let start_entities = entities.len();
    let mut block_idx = 0usize;

    for script_el in doc.select(selector_script()) {
        let Some(script_type) = script_el.value().attr("type") else {
            continue;
        };
        let normalized_type = script_type.trim().to_ascii_lowercase();
        if !normalized_type.starts_with("application/ld+json") {
            continue;
        }

        let raw_text: String = script_el.text().collect();
        let raw_bytes = raw_text.len();
        let raw_preview = truncate_chars(raw_text.trim(), MAX_RAW_PREVIEW_CHARS);
        let candidate = preprocess_json_ld(&raw_text);

        if candidate.is_empty() {
            *syntax_error_count += 1;
            blocks.push(JsonLdBlock {
                index: block_idx,
                raw_bytes,
                raw_preview,
                parse_error: Some("Empty JSON-LD script block".into()),
                context: None,
                entity_count: 0,
                root_types: Vec::new(),
            });
            block_idx += 1;
            continue;
        }

        match serde_json::from_str::<Value>(candidate) {
            Err(err) => {
                *syntax_error_count += 1;
                blocks.push(JsonLdBlock {
                    index: block_idx,
                    raw_bytes,
                    raw_preview,
                    parse_error: Some(format_json_parse_error(&err)),
                    context: None,
                    entity_count: 0,
                    root_types: Vec::new(),
                });
            }
            Ok(parsed) => {
                let context = extract_json_ld_context(&parsed);
                let before_count = entities.len();
                let mut root_types = Vec::new();
                let mut seq = 0usize;

                walk_json_ld_value(
                    &parsed,
                    block_idx,
                    0,
                    None,
                    &mut seq,
                    &mut root_types,
                    entities,
                );

                let entity_count = entities.len().saturating_sub(before_count);
                blocks.push(JsonLdBlock {
                    index: block_idx,
                    raw_bytes,
                    raw_preview,
                    parse_error: None,
                    context,
                    entity_count,
                    root_types,
                });
            }
        }

        block_idx += 1;
    }

    entities.len().saturating_sub(start_entities) as u32
}

fn extract_types_from_map(map: &Map<String, Value>) -> Vec<String> {
    let Some(ty) = map.get("@type") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match ty {
        Value::String(s) => {
            let norm = normalize_schema_type(s);
            if !norm.is_empty() {
                out.push(norm);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let norm = normalize_schema_type(s);
                    if !norm.is_empty() && !out.contains(&norm) {
                        out.push(norm);
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn walk_json_ld_value(
    val: &Value,
    block_idx: usize,
    depth: u8,
    parent_property: Option<String>,
    seq: &mut usize,
    root_types: &mut Vec<String>,
    entities: &mut Vec<ExtractedEntity>,
) {
    if depth > MAX_SCHEMA_DEPTH {
        return;
    }

    match val {
        Value::Array(arr) => {
            for item in arr {
                walk_json_ld_value(
                    item,
                    block_idx,
                    depth,
                    parent_property.clone(),
                    seq,
                    root_types,
                    entities,
                );
            }
        }
        Value::Object(map) => {
            let types = extract_types_from_map(map);
            if types.is_empty() {
                if let Some(graph) = map.get("@graph") {
                    walk_json_ld_value(
                        graph,
                        block_idx,
                        depth,
                        parent_property,
                        seq,
                        root_types,
                        entities,
                    );
                }
                return;
            }

            *seq += 1;
            let primary_type = types[0].clone();
            if depth == 0 && !root_types.contains(&primary_type) {
                root_types.push(primary_type.clone());
            }

            let node_id = map
                .get("@id")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());

            let properties = build_schema_properties(map);
            let id_refs = collect_id_refs(map);

            entities.push(ExtractedEntity {
                entity: SchemaEntity {
                    id: format!("jsonld-{block_idx}-{}", *seq),
                    node_id,
                    syntax: SchemaSyntax::JsonLd,
                    types,
                    primary_type: primary_type.clone(),
                    parent_property,
                    depth,
                    block_index: Some(block_idx),
                    properties,
                    required_present: 0,
                    required_total: 0,
                    recommended_present: 0,
                    recommended_total: 0,
                    status: SchemaEntityStatus::Informational,
                },
                raw_props: map.clone(),
                id_refs,
            });

            if depth >= MAX_SCHEMA_DEPTH {
                return;
            }

            for (prop_name, prop_val) in map {
                if matches!(prop_name.as_str(), "@context" | "@type" | "@id") {
                    continue;
                }
                let child_parent = Some(format!("{primary_type} -> {prop_name}"));
                walk_nested_json_ld_prop(
                    prop_val,
                    block_idx,
                    depth + 1,
                    child_parent,
                    seq,
                    root_types,
                    entities,
                );
            }
        }
        _ => {}
    }
}

fn walk_nested_json_ld_prop(
    val: &Value,
    block_idx: usize,
    depth: u8,
    parent_property: Option<String>,
    seq: &mut usize,
    root_types: &mut Vec<String>,
    entities: &mut Vec<ExtractedEntity>,
) {
    if depth > MAX_SCHEMA_DEPTH {
        return;
    }
    match val {
        Value::Object(map) => {
            if map.contains_key("@type") || map.contains_key("@graph") {
                walk_json_ld_value(
                    val,
                    block_idx,
                    depth,
                    parent_property,
                    seq,
                    root_types,
                    entities,
                );
            }
        }
        Value::Array(arr) => {
            for item in arr {
                walk_nested_json_ld_prop(
                    item,
                    block_idx,
                    depth,
                    parent_property.clone(),
                    seq,
                    root_types,
                    entities,
                );
            }
        }
        _ => {}
    }
}

fn collect_id_refs(map: &Map<String, Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (prop_name, prop_val) in map {
        if prop_name.starts_with('@') {
            continue;
        }
        collect_id_refs_from_value(prop_name, prop_val, &mut out);
    }
    out
}

fn collect_id_refs_from_value(prop_name: &str, val: &Value, out: &mut Vec<(String, String)>) {
    match val {
        Value::Object(obj) => {
            if !obj.contains_key("@type")
                && let Some(id_str) = obj.get("@id").and_then(Value::as_str)
            {
                let trimmed = id_str.trim();
                if !trimmed.is_empty() {
                    out.push((prop_name.to_owned(), trimmed.to_owned()));
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_id_refs_from_value(prop_name, item, out);
            }
        }
        _ => {}
    }
}

fn build_schema_properties(map: &Map<String, Value>) -> Vec<SchemaProperty> {
    let mut props = Vec::new();
    for (name, val) in map {
        if matches!(name.as_str(), "@context" | "@type" | "@id" | "@graph") {
            continue;
        }
        let (value_kind, value_preview) = classify_and_preview_value(name, val);
        props.push(SchemaProperty {
            name: name.clone(),
            value_preview,
            value_kind,
            status: SchemaPropStatus::Ok,
        });
    }
    props
}

fn classify_and_preview_value(prop_name: &str, val: &Value) -> (SchemaValueKind, String) {
    match val {
        Value::Null => (SchemaValueKind::Text, "null".into()),
        Value::Bool(b) => (SchemaValueKind::Bool, b.to_string()),
        Value::Number(n) => (SchemaValueKind::Number, n.to_string()),
        Value::String(s) => {
            let trimmed = s.trim();
            let kind = classify_string_value(prop_name, trimmed);
            (kind, truncate_chars(trimmed, MAX_PROP_PREVIEW_CHARS))
        }
        Value::Object(obj) => {
            let kind = if obj.contains_key("@type") || obj.contains_key("@id") {
                SchemaValueKind::EntityRef
            } else {
                SchemaValueKind::Text
            };
            (kind, preview_object(obj))
        }
        Value::Array(arr) => {
            let preview = preview_array(arr);
            (SchemaValueKind::List, preview)
        }
    }
}

fn classify_string_value(prop_name: &str, s: &str) -> SchemaValueKind {
    if is_absolute_http_url(s) {
        return SchemaValueKind::Url;
    }
    let lower_prop = prop_name.to_ascii_lowercase();
    if (lower_prop.contains("url")
        || lower_prop == "image"
        || lower_prop == "logo"
        || lower_prop == "sameas"
        || lower_prop == "item")
        && (s.starts_with('/') || s.starts_with("./") || s.starts_with("../"))
    {
        return SchemaValueKind::Url;
    }
    if is_iso_date_prefix(s) {
        return SchemaValueKind::Date;
    }
    SchemaValueKind::Text
}

fn preview_object(obj: &Map<String, Value>) -> String {
    let types = extract_types_from_map(obj);
    let label = obj
        .get("name")
        .or_else(|| obj.get("headline"))
        .or_else(|| obj.get("url"))
        .or_else(|| obj.get("text"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(ty) = types.first() {
        if let Some(lbl) = label {
            return truncate_chars(&format!("{ty}: {lbl}"), MAX_PROP_PREVIEW_CHARS);
        }
        if ty == "Offer"
            && let Some(price) = obj.get("price")
        {
            let price_str = match price {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            let currency = obj
                .get("priceCurrency")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !price_str.is_empty() {
                let joined = format!("{ty}: {price_str} {currency}");
                return truncate_chars(joined.trim(), MAX_PROP_PREVIEW_CHARS);
            }
        }
        return truncate_chars(ty, MAX_PROP_PREVIEW_CHARS);
    }

    if let Some(id) = obj.get("@id").and_then(Value::as_str) {
        return truncate_chars(&format!("@id: {}", id.trim()), MAX_PROP_PREVIEW_CHARS);
    }

    truncate_chars(&Value::Object(obj.clone()).to_string(), MAX_PROP_PREVIEW_CHARS)
}

fn preview_array(arr: &[Value]) -> String {
    if arr.is_empty() {
        return "0 items".into();
    }
    let samples: Vec<String> = arr
        .iter()
        .take(3)
        .map(|v| match v {
            Value::String(s) => truncate_chars(s.trim(), 40),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Object(o) => truncate_chars(&preview_object(o), 48),
            Value::Array(inner) => format!("[{} items]", inner.len()),
            Value::Null => "null".into(),
        })
        .collect();
    let summary = format!("{} items: {}", arr.len(), samples.join(", "));
    truncate_chars(&summary, MAX_PROP_PREVIEW_CHARS)
}

fn is_inside_non_visible(el: ElementRef<'_>) -> bool {
    let mut cur = Some(el);
    while let Some(elem) = cur {
        if matches!(
            elem.value().name(),
            "script" | "style" | "noscript" | "template" | "svg"
        ) {
            return true;
        }
        cur = elem.parent().and_then(ElementRef::wrap);
    }
    false
}

fn has_ancestor_attr(el: ElementRef<'_>, attr: &str) -> bool {
    let mut cur = el.parent().and_then(ElementRef::wrap);
    while let Some(parent) = cur {
        if parent.value().attr(attr).is_some() {
            return true;
        }
        cur = parent.parent().and_then(ElementRef::wrap);
    }
    false
}

fn insert_prop_value(map: &mut Map<String, Value>, key: String, val: Value) {
    match map.get_mut(&key) {
        None => {
            map.insert(key, val);
        }
        Some(Value::Array(arr)) => {
            arr.push(val);
        }
        Some(existing) => {
            let prev = existing.take();
            *existing = Value::Array(vec![prev, val]);
        }
    }
}

fn extract_microdata(doc: &Html, entities: &mut Vec<ExtractedEntity>) -> u32 {
    let start_entities = entities.len();
    let mut seq = 0usize;

    for el in doc.select(selector_itemscope()) {
        if is_inside_non_visible(el) || has_ancestor_attr(el, "itemscope") {
            continue;
        }
        let _ = extract_microdata_scope(el, 0, None, &mut seq, entities);
    }

    entities.len().saturating_sub(start_entities) as u32
}

fn extract_microdata_scope(
    scope_el: ElementRef<'_>,
    depth: u8,
    parent_property: Option<String>,
    seq: &mut usize,
    entities: &mut Vec<ExtractedEntity>,
) -> Option<Value> {
    if depth > MAX_SCHEMA_DEPTH {
        return None;
    }

    let types: Vec<String> = scope_el
        .value()
        .attr("itemtype")
        .map(|attr| {
            attr.split_whitespace()
                .map(normalize_schema_type)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let primary_type = types.first().cloned().unwrap_or_default();
    let node_id = scope_el
        .value()
        .attr("itemid")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let mut raw_props = Map::new();
    if !types.is_empty() {
        if types.len() == 1 {
            raw_props.insert("@type".into(), Value::String(types[0].clone()));
        } else {
            raw_props.insert(
                "@type".into(),
                Value::Array(types.iter().cloned().map(Value::String).collect()),
            );
        }
    }
    if let Some(ref id) = node_id {
        raw_props.insert("@id".into(), Value::String(id.clone()));
    }

    let parent_id = if !types.is_empty() {
        *seq += 1;
        Some(format!("microdata-{}", *seq))
    } else {
        None
    };

    let mut child_entities = Vec::new();
    collect_microdata_children(
        scope_el,
        &primary_type,
        depth,
        &mut raw_props,
        seq,
        &mut child_entities,
    );

    if let Some(id) = parent_id {
        let properties = build_schema_properties(&raw_props);
        entities.push(ExtractedEntity {
            entity: SchemaEntity {
                id,
                node_id,
                syntax: SchemaSyntax::Microdata,
                types,
                primary_type,
                parent_property,
                depth,
                block_index: None,
                properties,
                required_present: 0,
                required_total: 0,
                recommended_present: 0,
                recommended_total: 0,
                status: SchemaEntityStatus::Informational,
            },
            raw_props: raw_props.clone(),
            id_refs: Vec::new(),
        });
    }

    entities.extend(child_entities);

    if raw_props.is_empty() {
        None
    } else {
        Some(Value::Object(raw_props))
    }
}

fn collect_microdata_children(
    container: ElementRef<'_>,
    parent_type: &str,
    depth: u8,
    raw_props: &mut Map<String, Value>,
    seq: &mut usize,
    child_entities: &mut Vec<ExtractedEntity>,
) {
    for child_node in container.children() {
        let Some(child_el) = ElementRef::wrap(child_node) else {
            continue;
        };
        if matches!(
            child_el.value().name(),
            "script" | "style" | "noscript" | "template" | "svg"
        ) {
            continue;
        }

        let prop_names: Vec<String> = child_el
            .value()
            .attr("itemprop")
            .map(|attr| {
                attr.split_whitespace()
                    .map(normalize_schema_type)
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let is_scope = child_el.value().attr("itemscope").is_some();

        if is_scope {
            let child_parent = prop_names.first().map(|p| {
                if parent_type.is_empty() {
                    p.clone()
                } else {
                    format!("{parent_type} -> {p}")
                }
            });
            let nested_val = extract_microdata_scope(
                child_el,
                depth + 1,
                child_parent,
                seq,
                child_entities,
            );
            if let Some(val) = nested_val {
                for prop in prop_names {
                    insert_prop_value(raw_props, prop, val.clone());
                }
            }
            // Do not descend across nested itemscope boundary for parent's properties.
            continue;
        }

        if !prop_names.is_empty() {
            let val = extract_microdata_prop_value(child_el);
            for prop in prop_names {
                insert_prop_value(raw_props, prop, Value::String(val.clone()));
            }
        }

        collect_microdata_children(
            child_el,
            parent_type,
            depth,
            raw_props,
            seq,
            child_entities,
        );
    }
}

fn extract_microdata_prop_value(el: ElementRef<'_>) -> String {
    let tag = el.value().name();
    let attr_val = match tag {
        "meta" => el.value().attr("content"),
        "audio" | "embed" | "iframe" | "img" | "source" | "track" | "video" => {
            el.value().attr("src")
        }
        "a" | "area" | "link" => el.value().attr("href"),
        "object" => el.value().attr("data"),
        "data" | "meter" => el.value().attr("value"),
        "time" => el.value().attr("datetime"),
        _ => None,
    };

    if let Some(v) = attr_val {
        let trimmed = v.trim();
        if !trimmed.is_empty() || matches!(tag, "meta" | "img" | "link" | "a" | "area") {
            return trimmed.to_owned();
        }
    }

    clean_text(&el.text().collect::<String>())
}

fn extract_rdfa(doc: &Html, entities: &mut Vec<ExtractedEntity>) -> u32 {
    let start_entities = entities.len();
    let mut seq = 0usize;

    for el in doc.select(selector_typeof()) {
        if is_inside_non_visible(el) || has_ancestor_attr(el, "typeof") {
            continue;
        }
        let _ = extract_rdfa_scope(el, 0, None, &mut seq, entities);
    }

    entities.len().saturating_sub(start_entities) as u32
}

fn extract_rdfa_scope(
    scope_el: ElementRef<'_>,
    depth: u8,
    parent_property: Option<String>,
    seq: &mut usize,
    entities: &mut Vec<ExtractedEntity>,
) -> Option<Value> {
    if depth > MAX_SCHEMA_DEPTH {
        return None;
    }

    let types: Vec<String> = scope_el
        .value()
        .attr("typeof")
        .map(|attr| {
            attr.split_whitespace()
                .map(normalize_schema_type)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    if types.is_empty() {
        return None;
    }

    let primary_type = types[0].clone();
    let node_id = scope_el
        .value()
        .attr("resource")
        .or_else(|| scope_el.value().attr("about"))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let mut raw_props = Map::new();
    if types.len() == 1 {
        raw_props.insert("@type".into(), Value::String(types[0].clone()));
    } else {
        raw_props.insert(
            "@type".into(),
            Value::Array(types.iter().cloned().map(Value::String).collect()),
        );
    }
    if let Some(ref id) = node_id {
        raw_props.insert("@id".into(), Value::String(id.clone()));
    }

    *seq += 1;
    let entity_id = format!("rdfa-{}", *seq);

    let mut child_entities = Vec::new();
    collect_rdfa_children(
        scope_el,
        &primary_type,
        depth,
        &mut raw_props,
        seq,
        &mut child_entities,
    );

    let properties = build_schema_properties(&raw_props);
    entities.push(ExtractedEntity {
        entity: SchemaEntity {
            id: entity_id,
            node_id,
            syntax: SchemaSyntax::Rdfa,
            types,
            primary_type,
            parent_property,
            depth,
            block_index: None,
            properties,
            required_present: 0,
            required_total: 0,
            recommended_present: 0,
            recommended_total: 0,
            status: SchemaEntityStatus::Informational,
        },
        raw_props: raw_props.clone(),
        id_refs: Vec::new(),
    });
    entities.extend(child_entities);

    Some(Value::Object(raw_props))
}

fn collect_rdfa_children(
    container: ElementRef<'_>,
    parent_type: &str,
    depth: u8,
    raw_props: &mut Map<String, Value>,
    seq: &mut usize,
    child_entities: &mut Vec<ExtractedEntity>,
) {
    for child_node in container.children() {
        let Some(child_el) = ElementRef::wrap(child_node) else {
            continue;
        };
        if matches!(
            child_el.value().name(),
            "script" | "style" | "noscript" | "template" | "svg"
        ) {
            continue;
        }

        let prop_names: Vec<String> = child_el
            .value()
            .attr("property")
            .map(|attr| {
                attr.split_whitespace()
                    .map(normalize_schema_type)
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let has_typeof = child_el
            .value()
            .attr("typeof")
            .is_some_and(|t| !t.trim().is_empty());

        if has_typeof {
            let child_parent = prop_names
                .first()
                .map(|p| format!("{parent_type} -> {p}"));
            let nested_val = extract_rdfa_scope(
                child_el,
                depth + 1,
                child_parent,
                seq,
                child_entities,
            );
            if let Some(val) = nested_val {
                for prop in prop_names {
                    insert_prop_value(raw_props, prop, val.clone());
                }
            }
            // Do not cross nested typeof boundary for parent's properties.
            continue;
        }

        if !prop_names.is_empty() {
            let val = extract_rdfa_prop_value(child_el);
            for prop in prop_names {
                insert_prop_value(raw_props, prop, Value::String(val.clone()));
            }
        }

        collect_rdfa_children(
            child_el,
            parent_type,
            depth,
            raw_props,
            seq,
            child_entities,
        );
    }
}

fn extract_rdfa_prop_value(el: ElementRef<'_>) -> String {
    if let Some(content) = el.value().attr("content") {
        let trimmed = content.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }

    let tag = el.value().name();
    let attr_val = match tag {
        "a" | "area" | "link" => el.value().attr("href").or_else(|| el.value().attr("resource")),
        "img" | "audio" | "video" | "source" | "iframe" | "embed" => {
            el.value().attr("src").or_else(|| el.value().attr("resource"))
        }
        "time" => el.value().attr("datetime"),
        _ => None,
    };

    if let Some(v) = attr_val {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }

    let text = clean_text(&el.text().collect::<String>());
    if !text.is_empty() {
        return text;
    }

    el.value()
        .attr("resource")
        .or_else(|| el.value().attr("href"))
        .or_else(|| el.value().attr("src"))
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn extract_social_cards(doc: &Html) -> SocialCardMeta {
    let mut social = SocialCardMeta::default();

    for meta_el in doc.select(selector_meta()) {
        let Some(raw_content) = meta_el.value().attr("content") else {
            continue;
        };
        let content = raw_content.trim();
        if content.is_empty() {
            continue;
        }

        let key_opt = meta_el
            .value()
            .attr("property")
            .or_else(|| meta_el.value().attr("name"))
            .map(|k| k.trim().to_ascii_lowercase());
        let Some(key) = key_opt else {
            continue;
        };

        if key.starts_with("og:") {
            match key.as_str() {
                "og:title" if social.og_title.is_none() => social.og_title = Some(content.to_owned()),
                "og:description" if social.og_description.is_none() => {
                    social.og_description = Some(content.to_owned());
                }
                "og:image" if social.og_image.is_none() => social.og_image = Some(content.to_owned()),
                "og:image:secure_url" if social.og_image.is_none() => {
                    social.og_image = Some(content.to_owned());
                }
                "og:url" if social.og_url.is_none() => social.og_url = Some(content.to_owned()),
                "og:type" if social.og_type.is_none() => social.og_type = Some(content.to_owned()),
                "og:site_name" if social.og_site_name.is_none() => {
                    social.og_site_name = Some(content.to_owned());
                }
                _ => social.extra_og_tags.push((key, content.to_owned())),
            }
        } else if key.starts_with("twitter:") {
            match key.as_str() {
                "twitter:card" if social.twitter_card.is_none() => {
                    social.twitter_card = Some(content.to_owned());
                }
                "twitter:title" if social.twitter_title.is_none() => {
                    social.twitter_title = Some(content.to_owned());
                }
                "twitter:description" if social.twitter_description.is_none() => {
                    social.twitter_description = Some(content.to_owned());
                }
                "twitter:image" | "twitter:image:src" if social.twitter_image.is_none() => {
                    social.twitter_image = Some(content.to_owned());
                }
                "twitter:site" if social.twitter_site.is_none() => {
                    social.twitter_site = Some(content.to_owned());
                }
                _ => social.extra_twitter_tags.push((key, content.to_owned())),
            }
        }
    }

    social.og_image_is_absolute = social
        .og_image
        .as_deref()
        .is_some_and(is_absolute_http_url);
    social.twitter_image_is_absolute = social
        .twitter_image
        .as_deref()
        .is_some_and(is_absolute_http_url);

    let core_present = usize::from(social.og_title.is_some())
        + usize::from(social.og_description.is_some())
        + usize::from(social.og_image.is_some())
        + usize::from(social.og_url.is_some())
        + usize::from(social.og_type.is_some())
        + usize::from(social.twitter_card.is_some());
    social.card_completeness_pct = ((core_present as f32 / 6.0) * 100.0).round() as u8;

    social
}

fn urls_match_exact(raw_href: &str, final_url: &Url, base_url: &Url) -> bool {
    let Ok(resolved) = base_url.join(raw_href.trim()) else {
        return false;
    };
    let host_a = resolved.host_str().map(str::to_ascii_lowercase);
    let host_b = final_url.host_str().map(str::to_ascii_lowercase);
    if host_a != host_b {
        return false;
    }
    let path_a = normalize_path_for_compare(resolved.path());
    let path_b = normalize_path_for_compare(final_url.path());
    path_a == path_b && resolved.query() == final_url.query()
}

pub(crate) fn normalize_path_for_compare(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() { "/" } else { trimmed }
}

fn extract_discovery_meta(doc: &Html, final_url: &Url, base_url: &Url) -> DiscoveryMeta {
    let mut discovery = DiscoveryMeta {
        lang_attr: doc
            .select(selector_html())
            .next()
            .and_then(|el| el.value().attr("lang"))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        ..DiscoveryMeta::default()
    };

    for meta_el in doc.select(selector_meta()) {
        let Some(name) = meta_el.value().attr("name") else {
            continue;
        };
        let Some(content) = meta_el.value().attr("content") else {
            continue;
        };
        let content = content.trim();
        if content.is_empty() {
            continue;
        }
        let name_lower = name.trim().to_ascii_lowercase();
        if name_lower == "viewport" && discovery.viewport_meta.is_none() {
            discovery.viewport_meta = Some(content.to_owned());
        } else if name_lower == "robots" || name_lower == "googlebot" {
            for part in content.split(',') {
                let directive = part.trim().to_ascii_lowercase();
                if !directive.is_empty() && !discovery.robots_directives.contains(&directive) {
                    discovery.robots_directives.push(directive);
                }
            }
        }
    }

    for link_el in doc.select(selector_link()) {
        let Some(rel_attr) = link_el.value().attr("rel") else {
            continue;
        };
        let has_alternate = rel_attr
            .split_whitespace()
            .any(|tok| tok.eq_ignore_ascii_case("alternate"));
        if !has_alternate {
            continue;
        }

        let Some(href_raw) = link_el.value().attr("href") else {
            continue;
        };
        let href = href_raw.trim();
        if href.is_empty() {
            continue;
        }

        if let Some(hreflang_raw) = link_el.value().attr("hreflang") {
            let lang = hreflang_raw.trim();
            if !lang.is_empty() {
                if lang.eq_ignore_ascii_case("x-default") {
                    discovery.has_x_default = true;
                }
                discovery.hreflang_links.push(HreflangLink {
                    lang: lang.to_owned(),
                    href: href.to_owned(),
                    is_self: urls_match_exact(href, final_url, base_url),
                    is_valid_bcp47: is_valid_bcp47_tag(lang),
                });
            }
        }

        if let Some(mime_raw) = link_el.value().attr("type") {
            let mime = mime_raw.trim().to_ascii_lowercase();
            let kind = match mime.as_str() {
                "application/rss+xml" => Some("RSS"),
                "application/atom+xml" => Some("Atom"),
                "application/feed+json" => Some("JSON Feed"),
                _ => None,
            };
            if let Some(kind_str) = kind {
                let title = link_el
                    .value()
                    .attr("title")
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty());
                discovery.feeds.push(FeedLink {
                    kind: kind_str.to_owned(),
                    title,
                    href: href.to_owned(),
                });
            }
        }
    }

    discovery
}

fn extract_dom_context(doc: &Html, final_url: &Url, base_url: &Url) -> PageDomContext {
    let title = doc
        .select(selector_title())
        .next()
        .map(|el| clean_text(&el.text().collect::<String>()))
        .filter(|s| !s.is_empty());

    let mut canonical = None;
    for link_el in doc.select(selector_link()) {
        if let Some(rel) = link_el.value().attr("rel")
            && rel
                .split_whitespace()
                .any(|tok| tok.eq_ignore_ascii_case("canonical"))
            && let Some(href) = link_el.value().attr("href")
        {
            let trimmed = href.trim();
            if !trimmed.is_empty() {
                // Keep the text from the page, unless `<base href>` changes what it points to.
                canonical = match base_url.join(trimmed) {
                    Ok(resolved) if base_url != final_url => Some(resolved.to_string()),
                    _ => Some(trimmed.to_owned()),
                };
                break;
            }
        }
    }

    let mut meta_description = None;
    for meta_el in doc.select(selector_meta()) {
        if let Some(name) = meta_el.value().attr("name")
            && name.trim().eq_ignore_ascii_case("description")
            && let Some(content) = meta_el.value().attr("content")
        {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                meta_description = Some(trimmed.to_owned());
                break;
            }
        }
    }

    let mut h1 = None;
    let mut heading_texts = Vec::new();
    for h_el in doc.select(selector_headings()) {
        if is_inside_non_visible(h_el) {
            continue;
        }
        let text = clean_text(&h_el.text().collect::<String>());
        if text.is_empty() {
            continue;
        }
        if h1.is_none() && h_el.value().name().eq_ignore_ascii_case("h1") {
            h1 = Some(text.clone());
        }
        heading_texts.push(text);
    }

    let mut visible_chunks = Vec::new();
    let root = doc
        .select(selector_body())
        .next()
        .unwrap_or_else(|| doc.root_element());
    collect_visible_text(root, &mut visible_chunks);
    let visible_text_lower = clean_text(&visible_chunks.join(" ")).to_lowercase();

    PageDomContext {
        final_url: final_url.clone(),
        title,
        h1,
        canonical,
        meta_description,
        visible_text_lower,
        heading_texts,
    }
}

fn collect_visible_text(el: ElementRef<'_>, chunks: &mut Vec<String>) {
    if matches!(
        el.value().name(),
        "script" | "style" | "noscript" | "template" | "svg" | "head"
    ) {
        return;
    }
    for child in el.children() {
        match child.value() {
            Node::Text(text) => {
                let t = text.trim();
                if !t.is_empty() {
                    chunks.push(t.to_owned());
                }
            }
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_visible_text(child_el, chunks);
                }
            }
            _ => {}
        }
    }
}
