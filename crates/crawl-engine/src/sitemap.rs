use std::io::Read;

use flate2::read::GzDecoder;

/// Parsed XML sitemap payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedSitemap {
    /// Standard `<urlset>` containing page URLs.
    UrlSet(Vec<String>),
    /// `<sitemapindex>` pointing to child sitemap URLs.
    Index(Vec<String>),
}

/// Maximum uncompressed sitemap size per the sitemaps.org specification (50 MiB).
const MAX_SITEMAP_UNCOMPRESSED_BYTES: u64 = 50 * 1024 * 1024;

/// Decompress gzipped sitemap bytes if the gzip magic header is present, otherwise decode UTF-8.
///
/// Caps gzip inflation at 50 MiB (the sitemaps.org specification limit) to defend against gzip bombs.
pub fn decode_sitemap_bytes(bytes: &[u8]) -> String {
    decode_sitemap_bytes_with_limit(bytes, MAX_SITEMAP_UNCOMPRESSED_BYTES)
}

fn decode_sitemap_bytes_with_limit(bytes: &[u8], max_uncompressed_bytes: u64) -> String {
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut decoder = GzDecoder::new(bytes).take(max_uncompressed_bytes);
        let mut decompressed = Vec::new();
        if decoder.read_to_end(&mut decompressed).is_ok() {
            return String::from_utf8_lossy(&decompressed).into_owned();
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Parse a standard XML `<urlset>` or `<sitemapindex>` document and extract its `<loc>` entries.
///
/// Ignores XML comments and extension `<image:loc>` / `<video:loc>` tags by matching only
/// `<loc>` elements in the same namespace prefix as the root `<urlset>` or `<sitemapindex>` tag.
pub fn parse_sitemap_xml(xml: &str) -> ParsedSitemap {
    let cleaned = strip_xml_comments(xml);
    let Some((is_index, root_prefix)) = detect_root_tag(&cleaned) else {
        return ParsedSitemap::UrlSet(Vec::new());
    };

    let target_tag = match root_prefix {
        Some(prefix) => format!("{prefix}:loc"),
        None => "loc".to_owned(),
    };
    let locs = extract_tag_texts(&cleaned, &target_tag);

    if is_index {
        ParsedSitemap::Index(locs)
    } else {
        ParsedSitemap::UrlSet(locs)
    }
}

fn strip_xml_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 4..];
        match after_start.find("-->") {
            Some(end) => rest = &after_start[end + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Detect whether the root sitemap element is `<sitemapindex>` or `<urlset>`, and capture any
/// XML namespace prefix (e.g. `sm` from `<sm:urlset ...>`).
fn detect_root_tag(xml: &str) -> Option<(bool, Option<String>)> {
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let after_lt = &rest[lt + 1..];
        let Some(gt) = after_lt.find('>') else {
            break;
        };
        let tag_body = after_lt[..gt].trim();
        rest = &after_lt[gt + 1..];

        if tag_body.is_empty()
            || tag_body.starts_with('?')
            || tag_body.starts_with('!')
            || tag_body.starts_with('/')
        {
            continue;
        }

        let name = tag_body
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let (prefix, local) = match name.split_once(':') {
            Some((p, l)) => (Some(p.to_ascii_lowercase()), l.to_ascii_lowercase()),
            None => (None, name.to_ascii_lowercase()),
        };

        if local == "sitemapindex" {
            return Some((true, prefix));
        }
        if local == "urlset" {
            return Some((false, prefix));
        }
    }
    None
}

fn extract_tag_texts(xml: &str, tag_name_lower: &str) -> Vec<String> {
    let mut results = Vec::new();
    let bytes = xml.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;

    while pos < len {
        let Some(rel_lt) = xml[pos..].find('<') else {
            break;
        };
        let tag_start = pos + rel_lt;
        let after_lt = &xml[tag_start + 1..];

        if after_lt.starts_with("![CDATA[") {
            if let Some(end) = after_lt.find("]]>") {
                pos = tag_start + 1 + end + 3;
                continue;
            }
            break;
        }

        let Some(rel_gt) = after_lt.find('>') else {
            break;
        };
        let tag_inner = after_lt[..rel_gt].trim();
        let content_start = tag_start + 1 + rel_gt + 1;
        pos = content_start;

        if tag_inner.starts_with('/')
            || tag_inner.starts_with('?')
            || tag_inner.starts_with('!')
            || tag_inner.ends_with('/')
        {
            continue;
        }

        let name = tag_inner
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        if !name.eq_ignore_ascii_case(tag_name_lower) {
            continue;
        }

        // Scan forward for matching closing tag, skipping CDATA blocks safely.
        let mut scan = content_start;
        let mut content_end = None;
        let mut after_close = content_start;

        while scan < len {
            let Some(next_lt) = xml[scan..].find('<') else {
                break;
            };
            let abs_lt = scan + next_lt;
            let tail = &xml[abs_lt + 1..];
            if tail.starts_with("![CDATA[") {
                if let Some(cd_end) = tail.find("]]>") {
                    scan = abs_lt + 1 + cd_end + 3;
                    continue;
                }
                break;
            }
            let Some(close_gt) = tail.find('>') else {
                break;
            };
            let close_inner = tail[..close_gt].trim();
            if let Some(stripped) = close_inner.strip_prefix('/')
                && stripped.trim().eq_ignore_ascii_case(tag_name_lower)
            {
                content_end = Some(abs_lt);
                after_close = abs_lt + 1 + close_gt + 1;
                break;
            }
            scan = abs_lt + 1 + close_gt + 1;
        }

        // No closing tag up to the end of the file. A later opening tag cannot have one either, and
        // a new scan for each of them would take quadratic time.
        let Some(end_idx) = content_end else {
            break;
        };
        let decoded = decode_loc_value(&xml[content_start..end_idx]);
        if !decoded.is_empty() {
            results.push(decoded);
        }
        pos = after_close;
    }

    results
}

fn decode_loc_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
    {
        return inner.trim().to_owned();
    }
    decode_xml_entities(trimmed).trim().to_owned()
}

/// Decode standard XML named and numeric entities (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`,
/// `&#123;`, `&#x1F;`).
pub fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        // Without another `;` there is no entity left. Stop here, so many `&` stay linear.
        let Some(semi) = after_amp.find(';') else {
            out.push('&');
            rest = after_amp;
            break;
        };
        let entity = &after_amp[..semi];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            num if num.starts_with("#x") || num.starts_with("#X") => {
                u32::from_str_radix(&num[2..], 16).ok().and_then(char::from_u32)
            }
            num if num.starts_with('#') => num[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match replacement {
            Some(ch) => {
                out.push(ch);
                rest = &after_amp[semi + 1..];
            }
            None => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
                rest = &after_amp[semi + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::time::{Duration, Instant};

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    #[test]
    fn parses_standard_urlset_and_decodes_entities_and_cdata() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <!-- <loc>https://example.com/commented-out</loc> -->
        <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"
                xmlns:image="http://www.google.com/schemas/sitemap-image/1.1">
            <url>
                <loc>https://example.com/products?cat=shoes&amp;sort=asc</loc>
                <image:image>
                    <image:loc>https://cdn.example.com/shoe.jpg</image:loc>
                </image:image>
            </url>
            <url>
                <loc><![CDATA[https://example.com/guides/flat-feet?ref=1&tab=2]]></loc>
            </url>
            <url>
                <loc>https://example.com/caf&#xE9;/&#97;</loc>
            </url>
        </urlset>"#;

        assert_eq!(
            parse_sitemap_xml(xml),
            ParsedSitemap::UrlSet(vec![
                "https://example.com/products?cat=shoes&sort=asc".into(),
                "https://example.com/guides/flat-feet?ref=1&tab=2".into(),
                "https://example.com/café/a".into(),
            ])
        );
    }

    #[test]
    fn parses_sitemapindex_including_prefixed_namespaces() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <sm:sitemapindex xmlns:sm="http://www.sitemaps.org/schemas/sitemap/0.9">
            <sm:sitemap>
                <sm:loc>https://example.com/sitemap-posts.xml</sm:loc>
            </sm:sitemap>
            <sm:sitemap>
                <sm:loc>https://example.com/sitemap-pages.xml</sm:loc>
            </sm:sitemap>
        </sm:sitemapindex>"#;

        assert_eq!(
            parse_sitemap_xml(xml),
            ParsedSitemap::Index(vec![
                "https://example.com/sitemap-posts.xml".into(),
                "https://example.com/sitemap-pages.xml".into(),
            ])
        );
    }

    /// Fastest of three runs, so a busy test machine does not fail the check.
    fn fastest_run(mut run: impl FnMut()) -> Duration {
        (0..3)
            .map(|_| {
                let started = Instant::now();
                run();
                started.elapsed()
            })
            .min()
            .expect("three runs")
    }

    #[test]
    fn unclosed_loc_tags_are_read_in_linear_time() {
        let mut xml = String::from("<urlset><url><loc>https://example.com/first</loc></url>");
        for i in 0..10_000 {
            xml.push_str(&format!("<url><loc>https://example.com/{i}"));
        }
        let expected = ParsedSitemap::UrlSet(vec!["https://example.com/first".into()]);
        let elapsed = fastest_run(|| assert_eq!(parse_sitemap_xml(&xml), expected));
        assert!(
            elapsed < Duration::from_millis(50),
            "10,000 unclosed <loc> tags took {elapsed:?}"
        );
    }

    #[test]
    fn many_ampersands_without_an_entity_are_read_in_linear_time() {
        let raw = "&".repeat(200_000);
        let xml = format!("<urlset><loc>{raw}</loc></urlset>");
        let elapsed = fastest_run(|| {
            assert_eq!(parse_sitemap_xml(&xml), ParsedSitemap::UrlSet(vec![raw.clone()]));
        });
        assert!(
            elapsed < Duration::from_millis(50),
            "200,000 bare ampersands took {elapsed:?}"
        );
    }

    #[test]
    fn decodes_gzipped_sitemap_payloads() {
        let raw = "<urlset><url><loc>https://example.com/gz-page</loc></url></urlset>";
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(raw.as_bytes()).expect("write");
        let gz = enc.finish().expect("finish");

        let decoded = decode_sitemap_bytes(&gz);
        assert_eq!(
            parse_sitemap_xml(&decoded),
            ParsedSitemap::UrlSet(vec!["https://example.com/gz-page".into()])
        );
    }

    #[test]
    fn caps_gzip_decompression_at_sitemap_limit() {
        // Compress 52 MiB of highly compressible bytes (exceeding the 50 MiB sitemaps.org cap).
        let chunk = vec![b'a'; 64 * 1024];
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        let total_chunks = (52 * 1024 * 1024) / chunk.len();
        for _ in 0..total_chunks {
            enc.write_all(&chunk).expect("write chunk");
        }
        let bomb_gz = enc.finish().expect("finish bomb");
        assert!(bomb_gz.len() < 512 * 1024, "test payload should compress tightly");

        // Verify helper cap on small limit and full 50 MiB cap on public decode_sitemap_bytes.
        let small_capped = decode_sitemap_bytes_with_limit(&bomb_gz, 1024);
        assert_eq!(small_capped.len(), 1024);

        let full_capped = decode_sitemap_bytes(&bomb_gz);
        assert_eq!(full_capped.len(), MAX_SITEMAP_UNCOMPRESSED_BYTES as usize);
    }
}
