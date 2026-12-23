use std::io::Write;

use flate2::Compression;
use flate2::write::GzEncoder;
use scraper::{ElementRef, Html, Selector};
use sha2::{Digest, Sha256};
use url::Url;

use crate::types::{ExtractedLink, IssueSeverity, PageIssue, RedirectHop};

/// Parsed DOM summary extracted from raw HTML.
#[derive(Clone, Debug)]
pub struct ParsedHtml {
    pub title: Option<String>,
    pub meta_description: Option<String>,
    pub canonical_url: Option<String>,
    pub robots_meta: Option<String>,
    pub h1: Option<String>,
    pub heading_count: u32,
    pub word_count: u32,
    pub images_count: u32,
    pub images_missing_alt: u32,
    pub json_ld_types: Vec<String>,
    pub links: Vec<ExtractedLink>,
}

/// Normalize a URL for frontier deduplication (drop fragment, normalize host casing, keep query).
pub fn normalize_url(raw: &Url) -> Option<String> {
    if raw.scheme() != "http" && raw.scheme() != "https" {
        return None;
    }
    let mut normalized = raw.clone();
    normalized.set_fragment(None);
    if normalized.path().is_empty() {
        normalized.set_path("/");
    }
    Some(normalized.to_string())
}

/// Check whether `candidate` belongs to the crawl host scope.
pub fn is_in_host_scope(base: &Url, candidate: &Url, include_subdomains: bool) -> bool {
    let (Some(base_host), Some(cand_host)) = (base.host_str(), candidate.host_str()) else {
        return false;
    };
    let b = base_host.to_ascii_lowercase();
    let c = cand_host.to_ascii_lowercase();
    if b == c {
        return true;
    }
    if include_subdomains {
        let root = b.strip_prefix("www.").unwrap_or(&b);
        return c == root || c.ends_with(&format!(".{root}"));
    }
    false
}

/// Gzip-compress raw HTML bytes and compute a hex SHA-256 digest of the uncompressed HTML.
pub fn compress_snapshot(raw_html: &[u8]) -> (Vec<u8>, String) {
    let mut hasher = Sha256::new();
    hasher.update(raw_html);
    let digest = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();

    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    let _ = encoder.write_all(raw_html);
    let gzip = encoder.finish().unwrap_or_default();
    (gzip, digest)
}

/// Base URL for relative links: the first valid `<base href>` in `<head>`, or `final_url`.
pub(crate) fn document_base_url(doc: &Html, final_url: &Url) -> Url {
    let base_sel = Selector::parse("head base[href]").expect("valid selector");
    doc.select(&base_sel)
        .filter_map(|el| final_url.join(el.value().attr("href")?.trim()).ok())
        .find(|base| matches!(base.scheme(), "http" | "https"))
        .unwrap_or_else(|| final_url.clone())
}

fn clean_text(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_inside_boilerplate(el: ElementRef<'_>) -> bool {
    let mut cur = el.parent();
    while let Some(node) = cur {
        if let Some(elem) = ElementRef::wrap(node) {
            let tag = elem.value().name();
            if matches!(tag, "nav" | "header" | "footer" | "aside") {
                return true;
            }
            if let Some(role) = elem.value().attr("role")
                && matches!(role, "navigation" | "banner" | "contentinfo" | "complementary")
            {
                return true;
            }
        }
        cur = node.parent();
    }
    false
}

fn is_inside_non_visible(el: ElementRef<'_>) -> bool {
    let mut cur = Some(el);
    while let Some(elem) = cur {
        let tag = elem.value().name();
        if matches!(tag, "script" | "style" | "noscript" | "template" | "svg") {
            return true;
        }
        cur = elem.parent().and_then(ElementRef::wrap);
    }
    false
}

fn collect_json_ld_types(val: &serde_json::Value, out: &mut Vec<String>) {
    match val {
        serde_json::Value::Object(map) => {
            if let Some(ty) = map.get("@type") {
                match ty {
                    serde_json::Value::String(s) => out.push(s.clone()),
                    serde_json::Value::Array(arr) => {
                        for item in arr {
                            if let Some(s) = item.as_str() {
                                out.push(s.to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Some(graph) = map.get("@graph") {
                collect_json_ld_types(graph, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_json_ld_types(item, out);
            }
        }
        _ => {}
    }
}

/// Extract core technical SEO fields and links from HTML.
pub fn parse_html(html: &str, final_url: &Url, include_subdomains: bool) -> ParsedHtml {
    let doc = Html::parse_document(html);
    let base_url = document_base_url(&doc, final_url);

    let title_sel = Selector::parse("title").expect("valid selector");
    let title = doc
        .select(&title_sel)
        .next()
        .map(|el| clean_text(&el.text().collect::<String>()))
        .filter(|s| !s.is_empty());

    let meta_sel = Selector::parse("meta").expect("valid selector");
    let mut meta_description = None;
    let mut robots_meta = None;
    for el in doc.select(&meta_sel) {
        let Some(name) = el.value().attr("name") else {
            continue;
        };
        let Some(content) = el.value().attr("content") else {
            continue;
        };
        let cleaned = clean_text(content);
        if cleaned.is_empty() {
            continue;
        }
        if name.eq_ignore_ascii_case("description") && meta_description.is_none() {
            meta_description = Some(cleaned);
        } else if name.eq_ignore_ascii_case("robots") && robots_meta.is_none() {
            robots_meta = Some(cleaned);
        }
    }

    let canonical_sel = Selector::parse("link[rel]").expect("valid selector");
    let mut canonical_url = None;
    for el in doc.select(&canonical_sel) {
        let rel = el.value().attr("rel").unwrap_or_default();
        if rel
            .split_whitespace()
            .any(|token| token.eq_ignore_ascii_case("canonical"))
            && let Some(href) = el.value().attr("href")
            && let Ok(resolved) = base_url.join(href.trim())
            && let Some(norm) = normalize_url(&resolved)
        {
            canonical_url = Some(norm);
            break;
        }
    }

    let h1_sel = Selector::parse("h1").expect("valid selector");
    let h1 = doc
        .select(&h1_sel)
        .next()
        .map(|el| clean_text(&el.text().collect::<String>()))
        .filter(|s| !s.is_empty());

    let heading_sel = Selector::parse("h1, h2, h3, h4, h5, h6").expect("valid selector");
    let heading_count = doc.select(&heading_sel).count() as u32;

    let body_sel = Selector::parse("body").expect("valid selector");
    let mut word_count: u32 = 0;
    if let Some(body) = doc.select(&body_sel).next() {
        for node in body.descendants() {
            if let Some(text) = node.value().as_text() {
                let parent_visible = node
                    .parent()
                    .and_then(ElementRef::wrap)
                    .map(|el| !is_inside_non_visible(el))
                    .unwrap_or(true);
                if parent_visible {
                    word_count = word_count.saturating_add(text.split_whitespace().count() as u32);
                }
            }
        }
    }

    let img_sel = Selector::parse("img").expect("valid selector");
    let mut images_count: u32 = 0;
    let mut images_missing_alt: u32 = 0;
    for img in doc.select(&img_sel) {
        images_count += 1;
        let alt = img.value().attr("alt").map(str::trim).unwrap_or("");
        if alt.is_empty() {
            images_missing_alt += 1;
        }
    }

    let ld_sel = Selector::parse("script[type='application/ld+json']").expect("valid selector");
    let mut json_ld_types = Vec::new();
    for script in doc.select(&ld_sel) {
        let raw = script.text().collect::<String>();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
            collect_json_ld_types(&val, &mut json_ld_types);
        }
    }
    json_ld_types.sort();
    json_ld_types.dedup();

    let a_sel = Selector::parse("a[href]").expect("valid selector");
    let mut links = Vec::new();
    for a in doc.select(&a_sel) {
        let Some(raw_href) = a.value().attr("href") else {
            continue;
        };
        let trimmed = raw_href.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("mailto:")
            || trimmed.starts_with("tel:")
            || trimmed.starts_with("javascript:")
        {
            continue;
        }
        let Ok(resolved) = base_url.join(trimmed) else {
            continue;
        };
        let Some(target_url) = normalize_url(&resolved) else {
            continue;
        };
        let is_internal = is_in_host_scope(final_url, &resolved, include_subdomains);
        let anchor_text = clean_text(&a.text().collect::<String>());
        let rel = a.value().attr("rel").unwrap_or_default().trim().to_owned();
        let in_boilerplate_landmark = is_inside_boilerplate(a);
        links.push(ExtractedLink {
            target_url,
            anchor_text,
            rel,
            is_internal,
            in_boilerplate_landmark,
        });
    }

    ParsedHtml {
        title,
        meta_description,
        canonical_url,
        robots_meta,
        h1,
        heading_count,
        word_count,
        images_count,
        images_missing_alt,
        json_ld_types,
        links,
    }
}

/// Evaluate deterministic technical SEO issues for a crawled URL.
pub fn detect_issues(
    status_code: u16,
    final_url: &str,
    redirect_chain: &[RedirectHop],
    parsed: Option<&ParsedHtml>,
) -> Vec<PageIssue> {
    let mut issues = Vec::new();

    if status_code >= 500 {
        issues.push(PageIssue {
            code: "http_5xx".into(),
            severity: IssueSeverity::Critical,
            message: format!("Server returned HTTP {status_code}."),
        });
    } else if status_code >= 400 {
        issues.push(PageIssue {
            code: "http_4xx".into(),
            severity: IssueSeverity::Critical,
            message: format!("Broken URL returned HTTP {status_code}."),
        });
    }

    if redirect_chain.len() >= 2 {
        issues.push(PageIssue {
            code: "redirect_chain".into(),
            severity: IssueSeverity::Warning,
            message: format!("Redirect chain has {} hops before final URL.", redirect_chain.len()),
        });
    } else if redirect_chain.len() == 1 {
        issues.push(PageIssue {
            code: "redirect".into(),
            severity: IssueSeverity::Info,
            message: format!("Redirects ({}) to final URL.", redirect_chain[0].status_code),
        });
    }

    let Some(parsed) = parsed else {
        return issues;
    };

    if (200..300).contains(&status_code) {
        match parsed.title.as_deref() {
            None => issues.push(PageIssue {
                code: "missing_title".into(),
                severity: IssueSeverity::Critical,
                message: "Page has no <title> tag.".into(),
            }),
            Some(t) if t.chars().count() > 65 => issues.push(PageIssue {
                code: "long_title".into(),
                severity: IssueSeverity::Info,
                message: format!("Title is {} characters (over 65).", t.chars().count()),
            }),
            _ => {}
        }

        if parsed.meta_description.is_none() {
            issues.push(PageIssue {
                code: "missing_meta_description".into(),
                severity: IssueSeverity::Warning,
                message: "Page has no meta description.".into(),
            });
        }

        if parsed.h1.is_none() {
            issues.push(PageIssue {
                code: "missing_h1".into(),
                severity: IssueSeverity::Warning,
                message: "Page has no H1 heading.".into(),
            });
        }

        if let Some(robots) = parsed.robots_meta.as_deref()
            && robots.to_ascii_lowercase().contains("noindex")
        {
            issues.push(PageIssue {
                code: "noindex".into(),
                severity: IssueSeverity::Warning,
                message: "Robots meta tag contains noindex.".into(),
            });
        }

        if let Some(canon) = parsed.canonical_url.as_deref()
            && canon != final_url
        {
            issues.push(PageIssue {
                code: "canonical_mismatch".into(),
                severity: IssueSeverity::Warning,
                message: format!("Canonical points to {canon}."),
            });
        }

        if parsed.images_missing_alt > 0 {
            issues.push(PageIssue {
                code: "images_missing_alt".into(),
                severity: IssueSeverity::Info,
                message: format!("{} image(s) missing alt text.", parsed.images_missing_alt),
            });
        }
    }

    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(html: &str) -> ParsedHtml {
        let url = Url::parse("https://shop.test/de/list/page.html").expect("url");
        parse_html(html, &url, false)
    }

    fn targets(parsed: &ParsedHtml) -> Vec<(&str, bool)> {
        parsed
            .links
            .iter()
            .map(|l| (l.target_url.as_str(), l.is_internal))
            .collect()
    }

    #[test]
    fn base_href_resolves_links_and_canonical() {
        let parsed = parse(
            "<html><head><base href=\"/app/\"><link rel=\"canonical\" href=\"page\"></head>\
             <body><a href=\"one\">1</a><a href=\"/two\">2</a>\
             <a href=\"https://other.test/three\">3</a></body></html>",
        );
        assert_eq!(parsed.canonical_url.as_deref(), Some("https://shop.test/app/page"));
        assert_eq!(
            targets(&parsed),
            vec![
                ("https://shop.test/app/one", true),
                ("https://shop.test/two", true),
                ("https://other.test/three", false),
            ]
        );
    }

    #[test]
    fn base_on_another_host_makes_relative_links_external() {
        let parsed = parse(
            "<head><base href=\"https://cdn.test/x/\"></head><body><a href=\"one\">1</a></body>",
        );
        assert_eq!(targets(&parsed), vec![("https://cdn.test/x/one", false)]);
    }

    #[test]
    fn invalid_base_values_are_skipped() {
        let parsed = parse(
            "<head><base target=\"_blank\"><base href=\"javascript:alert(1)\">\
             <base href=\"https://\"><base href=\"/ok/\"><base href=\"/late/\"></head>\
             <body><a href=\"one\">1</a></body>",
        );
        assert_eq!(targets(&parsed), vec![("https://shop.test/ok/one", true)]);
    }

    #[test]
    fn page_without_base_uses_its_final_url() {
        let parsed = parse("<body><a href=\"one\">1</a></body>");
        assert_eq!(targets(&parsed), vec![("https://shop.test/de/list/one", true)]);
    }
}
