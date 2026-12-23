//! Character set detection and decoding for HTML bodies.
//!
//! Supports UTF-8, Windows-1252 and ISO-8859-1. Browsers read ISO-8859-1 as Windows-1252, and this
//! module does the same. Every other label falls back to lossy UTF-8.

use std::borrow::Cow;

use scraper::{Html, Selector};

/// HTML authors must place the charset declaration in the first 1024 bytes. Real pages are often
/// late, so the scan reads a little more.
const META_SCAN_BYTES: usize = 4096;
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// Windows-1252 characters for the bytes `0x80..=0x9F`. All other bytes match Unicode directly.
const WINDOWS_1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Charset {
    Utf8,
    Windows1252,
}

impl Charset {
    fn from_label(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().as_str() {
            "utf-8" | "utf8" | "unicode-1-1-utf-8" | "x-unicode20utf8" => Some(Self::Utf8),
            "windows-1252" | "cp1252" | "x-cp1252" | "iso-8859-1" | "iso8859-1" | "iso88591"
            | "iso_8859-1" | "iso_8859-1:1987" | "iso-ir-100" | "latin1" | "latin-1" | "l1"
            | "csisolatin1" | "cp819" | "ibm819" | "ascii" | "us-ascii" | "ansi_x3.4-1968" => {
                Some(Self::Windows1252)
            }
            _ => None,
        }
    }
}

/// Decode an HTML body to text.
///
/// The order follows browsers: UTF-8 byte order mark, then the `charset` of the HTTP
/// `Content-Type` header, then the `<meta>` declaration in the document. Without a known charset
/// the body is read as UTF-8, and invalid bytes become the replacement character.
#[must_use]
pub fn decode_html_body<'a>(body: &'a [u8], content_type: Option<&str>) -> Cow<'a, str> {
    if let Some(rest) = body.strip_prefix(UTF8_BOM) {
        return String::from_utf8_lossy(rest);
    }
    let charset = content_type
        .and_then(charset_label)
        .and_then(|label| Charset::from_label(&label))
        .or_else(|| charset_from_meta(body));
    match charset {
        Some(Charset::Windows1252) => decode_windows_1252(body),
        Some(Charset::Utf8) | None => String::from_utf8_lossy(body),
    }
}

/// Read the `charset` parameter from a `Content-Type` header or a `<meta content>` attribute.
///
/// Some pages write a space or a comma instead of the `;` before the parameter. Browsers accept
/// that, so only the last word before `=` is the parameter name.
fn charset_label(content_type: &str) -> Option<String> {
    content_type.split(';').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        let name = key
            .trim()
            .rsplit(|c: char| c.is_whitespace() || c == ',')
            .next()?;
        if !name.eq_ignore_ascii_case("charset") {
            return None;
        }
        let label: String = value
            .trim_start()
            .trim_start_matches(['"', '\''])
            .chars()
            .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | ','))
            .collect();
        (!label.is_empty()).then_some(label)
    })
}

fn charset_from_meta(body: &[u8]) -> Option<Charset> {
    // An ASCII body reads the same in every supported charset.
    if body.is_ascii() {
        return None;
    }
    // All supported charsets share the ASCII range, so a lossy read finds the tag.
    let head = String::from_utf8_lossy(&body[..body.len().min(META_SCAN_BYTES)]);
    let doc = Html::parse_document(&head);
    let meta_sel = Selector::parse("meta").expect("valid selector");
    doc.select(&meta_sel).find_map(|el| {
        let meta = el.value();
        let label = match meta.attr("charset") {
            Some(label) => label.to_owned(),
            None => {
                let is_content_type = meta
                    .attr("http-equiv")
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("content-type"));
                if !is_content_type {
                    return None;
                }
                charset_label(meta.attr("content")?)?
            }
        };
        Charset::from_label(&label)
    })
}

fn decode_windows_1252(body: &[u8]) -> Cow<'_, str> {
    if body.is_ascii() {
        return String::from_utf8_lossy(body);
    }
    body.iter()
        .map(|&b| match b {
            0x80..=0x9F => WINDOWS_1252_HIGH[usize::from(b - 0x80)],
            _ => char::from(b),
        })
        .collect::<String>()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_header_charset_decodes_latin1_and_windows_1252() {
        let body = b"<title>Ger\xE4te f\xFCr 5 \x80 \x96 \x84Test\x93</title>";
        for header in [
            "text/html; charset=ISO-8859-1",
            "text/html;charset=\"windows-1252\"",
            "text/html; Charset = latin1 ; foo=bar",
        ] {
            assert_eq!(
                decode_html_body(body, Some(header)),
                "<title>Ger\u{e4}te f\u{fc}r 5 \u{20ac} \u{2013} \u{201e}Test\u{201c}</title>",
                "{header}"
            );
        }
    }

    #[test]
    fn meta_charset_is_used_when_the_header_has_none() {
        for head in [
            &b"<meta charset=\"iso-8859-1\">"[..],
            b"<META CHARSET=windows-1252>",
            b"<meta http-equiv=\"Content-Type\" content=\"text/html; charset=ISO-8859-1\">",
            b"<meta content='text/html; charset=iso-8859-1' http-equiv='content-type'>",
        ] {
            let mut body = b"<html><head>".to_vec();
            body.extend_from_slice(head);
            body.extend_from_slice(b"</head><body>\xDCbersicht</body></html>");
            for header in [
                None,
                Some("text/html"),
                Some("text/html; charset=unknown-9"),
            ] {
                let text = decode_html_body(&body, header);
                assert!(text.contains("\u{dc}bersicht"), "{header:?}: {text}");
            }
        }
    }

    #[test]
    fn http_header_wins_over_meta_and_bom_wins_over_both() {
        let utf8 = "<meta charset=\"iso-8859-1\"><p>Ger\u{e4}te</p>".as_bytes();
        assert!(decode_html_body(utf8, Some("text/html; charset=utf-8")).contains("Ger\u{e4}te"));
        let mut with_bom = UTF8_BOM.to_vec();
        with_bom.extend_from_slice(utf8);
        let text = decode_html_body(&with_bom, Some("text/html; charset=iso-8859-1"));
        assert!(text.starts_with("<meta"), "BOM must be removed");
        assert!(text.contains("Ger\u{e4}te"));
    }

    #[test]
    fn unrelated_text_does_not_set_the_charset() {
        let body = "<!-- <meta charset=latin1> --><meta name=\"description\" content=\"charset=latin1\"><p>Ger\u{e4}te</p>";
        assert!(decode_html_body(body.as_bytes(), None).contains("Ger\u{e4}te"));
    }

    #[test]
    fn only_a_parameter_with_the_exact_name_sets_the_charset() {
        for (content_type, label) in [
            ("text/html; mycharset=latin1", None),
            ("text/html; charset-hint=latin1", None),
            ("text/html; x=charset; y=charset=latin1", None),
            ("text/html; charset", None),
            ("text/html; charset=", None),
            ("text/html; mycharset=latin1; charset=utf-8", Some("utf-8")),
            ("text/html;CHARSET='utf-8'", Some("utf-8")),
            ("text/html charset=latin1", Some("latin1")),
            ("text/html,charset=latin1", Some("latin1")),
            ("charset=latin1", Some("latin1")),
        ] {
            assert_eq!(
                charset_label(content_type).as_deref(),
                label,
                "{content_type}"
            );
        }
        let body = "<p>Ger\u{e4}te</p>".as_bytes();
        let text = decode_html_body(body, Some("text/html; mycharset=latin1"));
        assert!(text.contains("Ger\u{e4}te"));
    }

    #[test]
    fn unknown_charset_with_invalid_utf8_falls_back_to_lossy_text() {
        let text = decode_html_body(b"<p>Ger\xE4te</p>", None);
        assert_eq!(text, "<p>Ger\u{fffd}te</p>");
    }

    #[test]
    fn every_byte_decodes_to_exactly_one_character() {
        let all: Vec<u8> = (0..=255).collect();
        let text = decode_windows_1252(&all);
        assert_eq!(text.chars().count(), 256);
        assert_eq!(text.chars().nth(0x80), Some('\u{20ac}'));
        assert_eq!(text.chars().nth(0xFF), Some('\u{ff}'));
    }
}
