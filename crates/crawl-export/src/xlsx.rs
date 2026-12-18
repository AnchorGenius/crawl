//! Pure-Rust OOXML `.xlsx` writer built on `flate2` Deflate compression and IEEE 802.3 CRC-32.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::Write as _;

use flate2::Compression;
use flate2::write::DeflateEncoder;

use crate::tabular::format_cell_display;
use crate::{CellValue, ExportError, ExportSheet, ExportWorkbook};

const MAX_SHEET_NAME_CHARS: usize = 31;
const MAX_EXCEL_CELL_CHARS: usize = 32_767;
const MIN_COL_WIDTH: f64 = 10.0;
const MAX_COL_WIDTH: f64 = 56.0;

const ZIP_LOCAL_HEADER_SIG: u32 = 0x0403_4b50;
const ZIP_CENTRAL_DIR_SIG: u32 = 0x0201_4b50;
const ZIP_EOCD_SIG: u32 = 0x0605_4b50;
const ZIP_VERSION_NEEDED: u16 = 20;
const ZIP_FLAG_UTF8: u16 = 0x0800;
const ZIP_METHOD_DEFLATE: u16 = 8;
const ZIP_DOS_DATE_1980_01_01: u16 = 0x0021;

/// Export a single `ExportSheet` into a valid OOXML `.xlsx` byte buffer.
pub fn export_sheet_xlsx(sheet: &ExportSheet) -> Result<Vec<u8>, ExportError> {
    let wb = ExportWorkbook {
        title: sheet.name.clone(),
        sheets: vec![sheet.clone()],
    };
    export_workbook_xlsx(&wb)
}

/// Export a multi-sheet `ExportWorkbook` into a valid OOXML `.xlsx` byte buffer.
pub fn export_workbook_xlsx(wb: &ExportWorkbook) -> Result<Vec<u8>, ExportError> {
    let fallback_sheet;
    let sheets: &[ExportSheet] = if wb.sheets.is_empty() {
        fallback_sheet = [ExportSheet {
            name: "Sheet1".to_string(),
            subtitle: None,
            columns: Vec::new(),
            rows: Vec::new(),
        }];
        &fallback_sheet
    } else {
        &wb.sheets
    };

    let mut seen_names = HashSet::with_capacity(sheets.len());
    let mut sheet_names = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        let unique = sanitize_and_dedupe_sheet_name(&sheet.name, &mut seen_names)?;
        sheet_names.push(unique);
    }

    let mut zip = ZipWriter::new();
    zip.add_file("[Content_Types].xml", build_content_types_xml(sheets.len()).as_bytes())?;
    zip.add_file("_rels/.rels", ROOT_RELS_XML.as_bytes())?;
    zip.add_file("xl/workbook.xml", build_workbook_xml(&sheet_names).as_bytes())?;
    zip.add_file(
        "xl/_rels/workbook.xml.rels",
        build_workbook_rels_xml(sheets.len()).as_bytes(),
    )?;
    zip.add_file("xl/styles.xml", STYLES_XML.as_bytes())?;

    for (idx, sheet) in sheets.iter().enumerate() {
        let path = format!("xl/worksheets/sheet{}.xml", idx + 1);
        let xml = build_worksheet_xml(sheet);
        zip.add_file(&path, xml.as_bytes())?;
    }

    zip.finish()
}

/// Sanitize a worksheet name according to Excel OOXML constraints and deduplicate it
/// case-insensitively against previously emitted sheet names.
fn sanitize_and_dedupe_sheet_name(
    raw: &str,
    seen_lower: &mut HashSet<String>,
) -> Result<String, ExportError> {
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            ':' | '\\' | '/' | '?' | '*' | '[' | ']' => cleaned.push('-'),
            _ => cleaned.push(ch),
        }
    }

    let trimmed = cleaned.trim().trim_matches('\'').trim();
    if trimmed.is_empty() {
        return Err(ExportError::InvalidSheetName(raw.to_string()));
    }

    let base = truncate_chars(trimmed, MAX_SHEET_NAME_CHARS)
        .trim_end_matches('\'')
        .trim()
        .to_string();
    if base.is_empty() {
        return Err(ExportError::InvalidSheetName(raw.to_string()));
    }

    let base = if base.eq_ignore_ascii_case("history") {
        "History Data".to_string()
    } else {
        base
    };

    let base_lower = base.to_lowercase();
    if seen_lower.insert(base_lower) {
        return Ok(base);
    }

    for suffix_num in 2usize..=10_000 {
        let suffix = format!(" ({suffix_num})");
        let max_base = MAX_SHEET_NAME_CHARS.saturating_sub(suffix.chars().count());
        let truncated = truncate_chars(&base, max_base);
        let prefix = truncated.trim_end_matches('\'').trim_end();
        let candidate = format!("{prefix}{suffix}");
        let candidate_lower = candidate.to_lowercase();
        if seen_lower.insert(candidate_lower) {
            return Ok(candidate);
        }
    }

    Err(ExportError::InvalidSheetName(raw.to_string()))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn build_content_types_xml(sheet_count: usize) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
"#,
    );
    for idx in 1..=sheet_count {
        let _ = writeln!(
            xml,
            r#"  <Override PartName="/xl/worksheets/sheet{idx}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        );
    }
    xml.push_str("</Types>\n");
    xml
}

const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>
"#;

fn build_workbook_xml(sheet_names: &[String]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
"#,
    );
    for (idx, name) in sheet_names.iter().enumerate() {
        let sheet_id = idx + 1;
        let escaped = xml_escape(name);
        let _ = writeln!(
            xml,
            r#"    <sheet name="{escaped}" sheetId="{sheet_id}" r:id="rId{sheet_id}"/>"#
        );
    }
    xml.push_str("  </sheets>\n</workbook>\n");
    xml
}

fn build_workbook_rels_xml(sheet_count: usize) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
"#,
    );
    for idx in 1..=sheet_count {
        let _ = writeln!(
            xml,
            r#"  <Relationship Id="rId{idx}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{idx}.xml"/>"#
        );
    }
    let styles_rid = sheet_count + 1;
    let _ = writeln!(
        xml,
        r#"  <Relationship Id="rId{styles_rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#
    );
    xml.push_str("</Relationships>\n");
    xml
}

/// Stylesheet:
/// - Style 0: clean default font
/// - Style 1: AnchorGenius Navy header (`#0B1F3A` fill, `#F7F4EC` bold text, gold bottom rule)
/// - Style 2: percentage `0.0%`
/// - Style 3: integer `#,##0`
/// - Style 4: decimal `#,##0.00`
const STYLES_XML: &str = r###"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="3">
    <numFmt numFmtId="164" formatCode="0.0%"/>
    <numFmt numFmtId="165" formatCode="#,##0"/>
    <numFmt numFmtId="166" formatCode="#,##0.00"/>
  </numFmts>
  <fonts count="2">
    <font>
      <sz val="11"/>
      <color rgb="FF0B1F3A"/>
      <name val="Calibri"/>
    </font>
    <font>
      <b/>
      <sz val="11"/>
      <color rgb="FFF7F4EC"/>
      <name val="Calibri"/>
    </font>
  </fonts>
  <fills count="3">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill>
      <patternFill patternType="solid">
        <fgColor rgb="FF0B1F3A"/>
        <bgColor indexed="64"/>
      </patternFill>
    </fill>
  </fills>
  <borders count="2">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border>
      <left/>
      <right/>
      <top/>
      <bottom style="medium"><color rgb="FFE8B04B"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
  </cellStyleXfs>
  <cellXfs count="5">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1">
      <alignment vertical="center"/>
    </xf>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
    <xf numFmtId="166" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
  </cellXfs>
  <cellStyles count="1">
    <cellStyle name="Normal" xfId="0" builtinId="0"/>
  </cellStyles>
</styleSheet>
"###;

fn build_worksheet_xml(sheet: &ExportSheet) -> String {
    let col_count = sheet
        .columns
        .len()
        .max(sheet.rows.iter().map(Vec::len).max().unwrap_or(0));
    let has_header = !sheet.columns.is_empty();

    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
"#,
    );

    // 1. Sheet views (freeze header row when columns exist)
    if has_header {
        xml.push_str(
            r#"  <sheetViews>
    <sheetView workbookViewId="0">
      <pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>
    </sheetView>
  </sheetViews>
"#,
        );
    } else {
        xml.push_str(
            r#"  <sheetViews>
    <sheetView workbookViewId="0"/>
  </sheetViews>
"#,
        );
    }

    // 2. Column widths clamped 10..56
    if col_count > 0 {
        let widths = compute_column_widths(sheet, col_count);
        xml.push_str("  <cols>\n");
        for (idx, width) in widths.iter().enumerate() {
            let col_num = idx + 1;
            let _ = writeln!(
                xml,
                r#"    <col min="{col_num}" max="{col_num}" width="{width:.2}" customWidth="1"/>"#
            );
        }
        xml.push_str("  </cols>\n");
    }

    // 3. Sheet data
    xml.push_str("  <sheetData>\n");
    let mut row_num: usize = 1;

    if has_header {
        let _ = writeln!(xml, r#"    <row r="{row_num}" ht="24" customHeight="1">"#);
        for (col_idx, header) in sheet.columns.iter().enumerate() {
            let cell_ref = format!("{}{row_num}", col_index_to_letters(col_idx));
            let escaped = xml_escape_truncated(header, MAX_EXCEL_CELL_CHARS);
            let _ = writeln!(
                xml,
                r#"      <c r="{cell_ref}" s="1" t="inlineStr"><is><t xml:space="preserve">{escaped}</t></is></c>"#
            );
        }
        xml.push_str("    </row>\n");
        row_num += 1;
    }

    for row in &sheet.rows {
        let _ = writeln!(xml, r#"    <row r="{row_num}">"#);
        for (col_idx, cell) in row.iter().enumerate() {
            let cell_ref = format!("{}{row_num}", col_index_to_letters(col_idx));
            match cell {
                CellValue::Text(s) => {
                    let escaped = xml_escape_truncated(s, MAX_EXCEL_CELL_CHARS);
                    let _ = writeln!(
                        xml,
                        r#"      <c r="{cell_ref}" s="0" t="inlineStr"><is><t xml:space="preserve">{escaped}</t></is></c>"#
                    );
                }
                CellValue::Int(n) => {
                    let _ = writeln!(xml, r#"      <c r="{cell_ref}" s="3"><v>{n}</v></c>"#);
                }
                CellValue::Float(v) => {
                    if v.is_finite() {
                        let _ = writeln!(xml, r#"      <c r="{cell_ref}" s="4"><v>{v}</v></c>"#);
                    }
                }
                CellValue::Pct(v) => {
                    if v.is_finite() {
                        let proportion = *v / 100.0;
                        let _ = writeln!(
                            xml,
                            r#"      <c r="{cell_ref}" s="2"><v>{proportion}</v></c>"#
                        );
                    }
                }
                CellValue::Bool(b) => {
                    let flag = if *b { 1 } else { 0 };
                    let _ = writeln!(
                        xml,
                        r#"      <c r="{cell_ref}" s="0" t="b"><v>{flag}</v></c>"#
                    );
                }
                CellValue::Empty => {}
            }
        }
        xml.push_str("    </row>\n");
        row_num += 1;
    }

    xml.push_str("  </sheetData>\n");

    // 4. AutoFilter when non-empty
    if has_header {
        let last_col = col_index_to_letters(sheet.columns.len() - 1);
        let last_row = 1 + sheet.rows.len();
        let _ = writeln!(xml, r#"  <autoFilter ref="A1:{last_col}{last_row}"/>"#);
    }

    xml.push_str("</worksheet>\n");
    xml
}

fn compute_column_widths(sheet: &ExportSheet, col_count: usize) -> Vec<f64> {
    let mut max_chars = vec![0usize; col_count];
    for (idx, header) in sheet.columns.iter().enumerate() {
        max_chars[idx] = max_chars[idx].max(header.chars().count());
    }
    for row in &sheet.rows {
        for (idx, cell) in row.iter().enumerate() {
            if idx < col_count {
                let len = format_cell_display(cell).chars().count();
                max_chars[idx] = max_chars[idx].max(len);
            }
        }
    }
    max_chars
        .into_iter()
        .map(|n| ((n as f64) + 4.0).clamp(MIN_COL_WIDTH, MAX_COL_WIDTH))
        .collect()
}

/// Convert zero-based column index to Excel column letters (0 -> "A", 25 -> "Z", 26 -> "AA").
fn col_index_to_letters(mut idx: usize) -> String {
    let mut buf = Vec::new();
    loop {
        let rem = (idx % 26) as u8;
        buf.push((b'A' + rem) as char);
        if idx < 26 {
            break;
        }
        idx = (idx / 26) - 1;
    }
    buf.into_iter().rev().collect()
}

/// Escape XML entities and strip characters forbidden by XML 1.0.
fn xml_escape(input: &str) -> String {
    xml_escape_truncated(input, usize::MAX)
}

/// Escape XML entities, strip XML 1.0 illegal characters, and char-safely cap the
/// emitted character count at `max_chars` (e.g. Excel's 32,767-character cell limit).
fn xml_escape_truncated(input: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(input.len().min(max_chars.saturating_mul(2)));
    let mut emitted = 0usize;
    for ch in input.chars() {
        if emitted >= max_chars {
            break;
        }
        let code = ch as u32;
        if (code < 0x20 && !matches!(ch, '\t' | '\n' | '\r'))
            || code == 0xFFFE
            || code == 0xFFFF
        {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
        emitted += 1;
    }
    out
}

// ---------------------------------------------------------------------------
// Minimal IEEE 802.3 CRC-32 + Deflate ZIP writer
// ---------------------------------------------------------------------------

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        let idx = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[idx];
    }
    !crc
}

struct ZipEntryMeta {
    name: Vec<u8>,
    crc32: u32,
    compressed_size: u32,
    uncompressed_size: u32,
    local_header_offset: u32,
}

struct ZipWriter {
    buf: Vec<u8>,
    entries: Vec<ZipEntryMeta>,
}

impl ZipWriter {
    fn new() -> Self {
        Self {
            buf: Vec::new(),
            entries: Vec::new(),
        }
    }

    fn add_file(&mut self, name: &str, data: &[u8]) -> Result<(), ExportError> {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| {
            ExportError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "ZIP entry name exceeds 65535 bytes",
            ))
        })?;
        let uncompressed_size = u32::try_from(data.len()).map_err(|_| {
            ExportError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "ZIP entry exceeds 4 GiB limit",
            ))
        })?;
        let local_header_offset = u32::try_from(self.buf.len()).map_err(|_| {
            ExportError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "ZIP archive exceeds 4 GiB limit",
            ))
        })?;

        let crc32 = crc32_ieee(data);
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data)?;
        let compressed = encoder.finish()?;
        let compressed_size = u32::try_from(compressed.len()).map_err(|_| {
            ExportError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "compressed ZIP entry exceeds 4 GiB limit",
            ))
        })?;

        // Local File Header
        self.buf.extend_from_slice(&ZIP_LOCAL_HEADER_SIG.to_le_bytes());
        self.buf.extend_from_slice(&ZIP_VERSION_NEEDED.to_le_bytes());
        self.buf.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        self.buf.extend_from_slice(&ZIP_METHOD_DEFLATE.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
        self.buf
            .extend_from_slice(&ZIP_DOS_DATE_1980_01_01.to_le_bytes());
        self.buf.extend_from_slice(&crc32.to_le_bytes());
        self.buf.extend_from_slice(&compressed_size.to_le_bytes());
        self.buf.extend_from_slice(&uncompressed_size.to_le_bytes());
        self.buf.extend_from_slice(&name_len.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
        self.buf.extend_from_slice(name_bytes);
        self.buf.extend_from_slice(&compressed);

        self.entries.push(ZipEntryMeta {
            name: name_bytes.to_vec(),
            crc32,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });

        Ok(())
    }

    fn finish(mut self) -> Result<Vec<u8>, ExportError> {
        let cd_offset = u32::try_from(self.buf.len()).map_err(|_| {
            ExportError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "ZIP central directory offset exceeds 4 GiB",
            ))
        })?;
        let entry_count = u16::try_from(self.entries.len()).map_err(|_| {
            ExportError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "ZIP entry count exceeds 65535",
            ))
        })?;

        for entry in &self.entries {
            let name_len = entry.name.len() as u16;
            self.buf.extend_from_slice(&ZIP_CENTRAL_DIR_SIG.to_le_bytes());
            self.buf.extend_from_slice(&ZIP_VERSION_NEEDED.to_le_bytes()); // version made by
            self.buf.extend_from_slice(&ZIP_VERSION_NEEDED.to_le_bytes()); // version needed
            self.buf.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
            self.buf.extend_from_slice(&ZIP_METHOD_DEFLATE.to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
            self.buf
                .extend_from_slice(&ZIP_DOS_DATE_1980_01_01.to_le_bytes());
            self.buf.extend_from_slice(&entry.crc32.to_le_bytes());
            self.buf
                .extend_from_slice(&entry.compressed_size.to_le_bytes());
            self.buf
                .extend_from_slice(&entry.uncompressed_size.to_le_bytes());
            self.buf.extend_from_slice(&name_len.to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk start
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // internal attr
            self.buf.extend_from_slice(&0u32.to_le_bytes()); // external attr
            self.buf
                .extend_from_slice(&entry.local_header_offset.to_le_bytes());
            self.buf.extend_from_slice(&entry.name);
        }

        let cd_size = u32::try_from(self.buf.len() - cd_offset as usize).map_err(|_| {
            ExportError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "ZIP central directory size exceeds 4 GiB",
            ))
        })?;

        // End of Central Directory Record
        self.buf.extend_from_slice(&ZIP_EOCD_SIG.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk with cd
        self.buf.extend_from_slice(&entry_count.to_le_bytes());
        self.buf.extend_from_slice(&entry_count.to_le_bytes());
        self.buf.extend_from_slice(&cd_size.to_le_bytes());
        self.buf.extend_from_slice(&cd_offset.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

        Ok(self.buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ReportDocument, ReportScope, ReportSection, ReportTableSpec, ReportTone, report_to_workbook,
    };

    #[test]
    fn sanitize_sheet_name_remaps_reserved_history_case_insensitively() {
        let mut seen = HashSet::new();
        assert_eq!(
            sanitize_and_dedupe_sheet_name("History", &mut seen).expect("History remap"),
            "History Data"
        );
        assert_eq!(
            sanitize_and_dedupe_sheet_name("history", &mut seen).expect("lowercase history remap"),
            "History Data (2)"
        );
        assert_eq!(
            sanitize_and_dedupe_sheet_name("  'HISTORY'  ", &mut seen)
                .expect("quoted uppercase history remap"),
            "History Data (3)"
        );
    }

    #[test]
    fn worksheet_xml_truncates_multibyte_text_at_excel_32767_char_limit() {
        let long_multibyte: String = "é".repeat(MAX_EXCEL_CELL_CHARS + 500);
        let sheet = ExportSheet {
            name: "Long Text".to_string(),
            subtitle: None,
            columns: vec!["Body".to_string()],
            rows: vec![vec![CellValue::Text(long_multibyte)]],
        };

        let xml = build_worksheet_xml(&sheet);
        let start_marker = r#"<c r="A2" s="0" t="inlineStr"><is><t xml:space="preserve">"#;
        let start = xml.find(start_marker).expect("A2 cell present") + start_marker.len();
        let end = xml[start..].find("</t>").expect("closing </t>") + start;
        let cell_text = &xml[start..end];
        assert_eq!(cell_text.chars().count(), MAX_EXCEL_CELL_CHARS);
        assert!(cell_text.chars().all(|c| c == 'é'));
    }

    #[test]
    fn report_to_workbook_with_empty_titles_exports_valid_xlsx() {
        let doc = ReportDocument {
            title: String::new(),
            subtitle: String::new(),
            scope: ReportScope::Site,
            site_host: String::new(),
            run_label: String::new(),
            health_score: None,
            verdict_tone: ReportTone::Neutral,
            verdict_headline: String::new(),
            verdict_detail: String::new(),
            sections: vec![
                ReportSection::DataTable(ReportTableSpec {
                    id: String::new(),
                    title: "   ".to_string(),
                    subtitle: String::new(),
                    columns: vec!["Col".to_string()],
                    rows: vec![vec![CellValue::Text("ok".to_string())]],
                    searchable: false,
                    initial_limit: 0,
                }),
                ReportSection::DataTable(ReportTableSpec {
                    id: String::new(),
                    title: "History".to_string(),
                    subtitle: String::new(),
                    columns: vec!["Col".to_string()],
                    rows: vec![vec![CellValue::Int(1)]],
                    searchable: false,
                    initial_limit: 0,
                }),
            ],
        };

        let wb = report_to_workbook(&doc);
        assert!(!wb.title.trim().is_empty());
        assert!(wb.sheets.iter().all(|s| !s.name.trim().is_empty()));
        let bytes = export_workbook_xlsx(&wb).expect("xlsx export must succeed");
        assert!(bytes.starts_with(b"PK\x03\x04"));
    }
}
