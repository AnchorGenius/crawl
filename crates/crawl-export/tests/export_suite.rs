use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crawl_export::{
    BarChartBucket, BarChartSpec, CellValue, ExportError, ExportFormat, ExportSheet,
    ExportWorkbook, ReportDocument, ReportFinding, ReportKpi, ReportOptions, ReportScope,
    ReportSection, ReportTableSpec, ReportTone, StackedBarChartSpec, StackedBarSeries,
    export_sheet_csv, export_sheet_json, export_sheet_txt, export_sheet_xlsx, export_workbook_xlsx,
    is_pdf_export_available, render_report_html, render_report_pdf, report_to_txt,
    report_to_workbook, write_report_html, write_sheet_to_path,
};
use flate2::read::DeflateDecoder;

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_test_dir(prefix: &str) -> PathBuf {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "crawl-export-{prefix}-{}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn sample_sheet() -> ExportSheet {
    ExportSheet {
        name: "Crawl Depth & Status".to_string(),
        subtitle: Some("Distribution by click depth".to_string()),
        columns: vec![
            "URL".to_string(),
            "Depth".to_string(),
            "TTFB (s)".to_string(),
            "Indexable %".to_string(),
            "Canonical OK".to_string(),
            "Notes".to_string(),
        ],
        rows: vec![
            vec![
                CellValue::Text("https://example.test/docs/a&b<c>".to_string()),
                CellValue::Int(1),
                CellValue::Float(0.42),
                CellValue::Pct(85.2),
                CellValue::Bool(true),
                CellValue::Text("Quoted \"note\", with comma\nand newline".to_string()),
            ],
            vec![
                CellValue::Text("https://example.test/blog".to_string()),
                CellValue::Int(2),
                CellValue::Float(1.25),
                CellValue::Pct(100.0),
                CellValue::Bool(false),
                CellValue::Empty,
            ],
            vec![
                CellValue::Text("https://example.test/ctrl\x00\x07clean".to_string()),
                CellValue::Int(3),
                CellValue::Float(f64::NAN),
                CellValue::Pct(f64::INFINITY),
                CellValue::Bool(true),
                CellValue::Text(
                    "Very long description text that intentionally exceeds seventy two characters for truncation checks in TXT output".to_string(),
                ),
            ],
        ],
    }
}

fn sample_report() -> ReportDocument {
    ReportDocument {
        title: "Site Crawl Health Report".to_string(),
        subtitle: "Architecture, templates, and indexability findings".to_string(),
        scope: ReportScope::Site,
        site_host: "example.test".to_string(),
        run_label: "Run #42 · 1,240 URLs".to_string(),
        health_score: Some(84),
        verdict_tone: ReportTone::Caution,
        verdict_headline: "Strong core crawl with template canonical drift".to_string(),
        verdict_detail: "91% of pages return 200 OK, but /product/ templates leak parameterized URLs."
            .to_string(),
        sections: vec![
            ReportSection::KpiStrip {
                id: "kpis".to_string(),
                title: "Key Signals".to_string(),
                items: vec![
                    ReportKpi {
                        label: "Crawled URLs".to_string(),
                        value: "1,240".to_string(),
                        detail: "1,128 indexable (91.0%)".to_string(),
                        tone: ReportTone::Healthy,
                    },
                    ReportKpi {
                        label: "Broken Links".to_string(),
                        value: "14".to_string(),
                        detail: "Across 3 templates".to_string(),
                        tone: ReportTone::AtRisk,
                    },
                    ReportKpi {
                        label: "Median TTFB".to_string(),
                        value: "310 ms".to_string(),
                        detail: "P95 at 890 ms".to_string(),
                        tone: ReportTone::Caution,
                    },
                ],
            },
            ReportSection::StackedBarChart(StackedBarChartSpec {
                id: "depth-by-template".to_string(),
                title: "Click Depth by Template".to_string(),
                subtitle: "Stacked counts per depth bucket".to_string(),
                categories: vec!["D0".to_string(), "D1".to_string(), "D2".to_string(), "D3".to_string()],
                series: vec![
                    StackedBarSeries {
                        key: "blog".to_string(),
                        label: "Blog".to_string(),
                        color_hex: "#1F5E8C".to_string(),
                        values: vec![0, 12, 65, 24],
                    },
                    StackedBarSeries {
                        key: "product".to_string(),
                        label: "Product".to_string(),
                        color_hex: "#1B7A58".to_string(),
                        values: vec![1, 18, 120, 40],
                    },
                    StackedBarSeries {
                        key: "docs".to_string(),
                        label: "Docs".to_string(),
                        color_hex: "#E8B04B".to_string(),
                        values: vec![0, 9, 44, 15],
                    },
                ],
                filter_table_id: Some("pages-table".to_string()),
                filter_column_index: Some(1),
            }),
            ReportSection::BarChart(BarChartSpec {
                id: "status-buckets".to_string(),
                title: "HTTP Status Distribution".to_string(),
                subtitle: "All fetched URLs".to_string(),
                unit: "pages".to_string(),
                summary_note: "91.0% of crawled pages returned 2xx status codes.".to_string(),
                buckets: vec![
                    BarChartBucket {
                        label: "2xx OK".to_string(),
                        value: 1128,
                        color_hex: "#1B7A58".to_string(),
                        filter_value: Some("200".to_string()),
                    },
                    BarChartBucket {
                        label: "3xx Redirect".to_string(),
                        value: 82,
                        color_hex: "#E8B04B".to_string(),
                        filter_value: Some("301".to_string()),
                    },
                    BarChartBucket {
                        label: "4xx Client".to_string(),
                        value: 26,
                        color_hex: "#C2412D".to_string(),
                        filter_value: Some("404".to_string()),
                    },
                    BarChartBucket {
                        label: "5xx Server".to_string(),
                        value: 4,
                        color_hex: "#0B1F3A".to_string(),
                        filter_value: Some("500".to_string()),
                    },
                ],
                filter_table_id: Some("pages-table".to_string()),
                filter_column_index: Some(2),
            }),
            ReportSection::Findings {
                id: "audit-findings".to_string(),
                title: "Priority Findings".to_string(),
                subtitle: "Grouped by severity and template impact".to_string(),
                items: vec![
                    ReportFinding {
                        severity: "Critical".to_string(),
                        category: "Canonical".to_string(),
                        title: "Parameterized product URLs self-canonicalize".to_string(),
                        detail: "Sort and filter query parameters emit self-referencing canonical tags."
                            .to_string(),
                        affected: "48 URLs".to_string(),
                        fix_hint: "Point rel=canonical to the clean base product path.".to_string(),
                    },
                    ReportFinding {
                        severity: "Warning".to_string(),
                        category: "Performance".to_string(),
                        title: "Slow TTFB on collection archives".to_string(),
                        detail: "Median response time exceeded 600 ms across archive pages.".to_string(),
                        affected: "19 URLs".to_string(),
                        fix_hint: "Cache collection queries at the edge or precompute counts.".to_string(),
                    },
                    ReportFinding {
                        severity: "Info".to_string(),
                        category: "Metadata".to_string(),
                        title: "Short meta descriptions on changelog entries".to_string(),
                        detail: "12 changelog pages have descriptions under 70 characters.".to_string(),
                        affected: "12 URLs".to_string(),
                        fix_hint: "Expand meta descriptions to 135-155 characters.".to_string(),
                    },
                ],
            },
            ReportSection::DataTable(ReportTableSpec {
                id: "pages-table".to_string(),
                title: "Sampled Pages".to_string(),
                subtitle: "Click a bar above to cross-filter by depth or status".to_string(),
                columns: vec![
                    "URL".to_string(),
                    "Depth".to_string(),
                    "Status".to_string(),
                    "TTFB (ms)".to_string(),
                    "Signal %".to_string(),
                ],
                rows: vec![
                    vec![
                        CellValue::Text("https://example.test/".to_string()),
                        CellValue::Text("D0".to_string()),
                        CellValue::Int(200),
                        CellValue::Int(185),
                        CellValue::Pct(88.5),
                    ],
                    vec![
                        CellValue::Text("https://example.test/product/anchor".to_string()),
                        CellValue::Text("D2".to_string()),
                        CellValue::Int(200),
                        CellValue::Int(320),
                        CellValue::Pct(74.0),
                    ],
                    vec![
                        CellValue::Text("https://example.test/old-promo".to_string()),
                        CellValue::Text("D1".to_string()),
                        CellValue::Int(301),
                        CellValue::Int(95),
                        CellValue::Empty,
                    ],
                    vec![
                        CellValue::Text("https://example.test/missing".to_string()),
                        CellValue::Text("D2".to_string()),
                        CellValue::Int(404),
                        CellValue::Int(140),
                        CellValue::Pct(12.3),
                    ],
                ],
                searchable: true,
                initial_limit: 2,
            }),
            ReportSection::KeyValueCard {
                id: "crawl-profile".to_string(),
                title: "Crawl Profile".to_string(),
                subtitle: "Execution parameters".to_string(),
                rows: vec![
                    ("Robots.txt".to_string(), "Respected".to_string(), ReportTone::Healthy),
                    ("Renderer".to_string(), "HTTP + JS fallback".to_string(), ReportTone::Neutral),
                    ("Max Depth".to_string(), "6 hops".to_string(), ReportTone::Caution),
                ],
            },
        ],
    }
}

/// Pure-Rust ZIP reader used to validate generated `.xlsx` archives against the ZIP spec.
fn parse_zip_entries(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    assert!(bytes.len() >= 22, "zip too short for EOCD");

    // Locate End of Central Directory (0x06054b50)
    let eocd_pos = (0..=bytes.len() - 22)
        .rev()
        .find(|&pos| u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) == 0x0605_4b50)
        .expect("missing ZIP EOCD signature");

    let total_entries =
        u16::from_le_bytes(bytes[eocd_pos + 10..eocd_pos + 12].try_into().unwrap()) as usize;
    let cd_size =
        u32::from_le_bytes(bytes[eocd_pos + 12..eocd_pos + 16].try_into().unwrap()) as usize;
    let cd_offset =
        u32::from_le_bytes(bytes[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;

    assert_eq!(cd_offset + cd_size, eocd_pos, "central directory bounds mismatch");

    let mut entries = BTreeMap::new();
    let mut cursor = cd_offset;
    for _ in 0..total_entries {
        let sig = u32::from_le_bytes(bytes[cursor..cursor + 4].try_into().unwrap());
        assert_eq!(sig, 0x0201_4b50, "invalid central directory header signature");

        let method = u16::from_le_bytes(bytes[cursor + 10..cursor + 12].try_into().unwrap());
        assert_eq!(method, 8, "expected deflate compression method");

        let expected_crc = u32::from_le_bytes(bytes[cursor + 16..cursor + 20].try_into().unwrap());
        let comp_size =
            u32::from_le_bytes(bytes[cursor + 20..cursor + 24].try_into().unwrap()) as usize;
        let uncomp_size =
            u32::from_le_bytes(bytes[cursor + 24..cursor + 28].try_into().unwrap()) as usize;
        let name_len =
            u16::from_le_bytes(bytes[cursor + 28..cursor + 30].try_into().unwrap()) as usize;
        let extra_len =
            u16::from_le_bytes(bytes[cursor + 30..cursor + 32].try_into().unwrap()) as usize;
        let comment_len =
            u16::from_le_bytes(bytes[cursor + 32..cursor + 34].try_into().unwrap()) as usize;
        let local_offset =
            u32::from_le_bytes(bytes[cursor + 42..cursor + 46].try_into().unwrap()) as usize;

        let name = String::from_utf8(bytes[cursor + 46..cursor + 46 + name_len].to_vec())
            .expect("valid UTF-8 ZIP filename");
        cursor += 46 + name_len + extra_len + comment_len;

        // Validate Local File Header
        let local_sig =
            u32::from_le_bytes(bytes[local_offset..local_offset + 4].try_into().unwrap());
        assert_eq!(local_sig, 0x0403_4b50, "invalid local file header signature");
        let local_name_len =
            u16::from_le_bytes(bytes[local_offset + 26..local_offset + 28].try_into().unwrap())
                as usize;
        let local_extra_len =
            u16::from_le_bytes(bytes[local_offset + 28..local_offset + 30].try_into().unwrap())
                as usize;
        let data_start = local_offset + 30 + local_name_len + local_extra_len;
        let comp_slice = &bytes[data_start..data_start + comp_size];

        let mut decoder = DeflateDecoder::new(comp_slice);
        let mut inflated = Vec::new();
        decoder
            .read_to_end(&mut inflated)
            .expect("inflate deflate stream");
        assert_eq!(inflated.len(), uncomp_size, "uncompressed size mismatch for {name}");
        assert_eq!(
            crc32_check(&inflated),
            expected_crc,
            "CRC-32 mismatch for {name}"
        );

        entries.insert(name, inflated);
    }

    assert_eq!(entries.len(), total_entries);
    entries
}

fn crc32_check(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn export_format_metadata_is_complete() {
    let cases = [
        (ExportFormat::Csv, "csv", "CSV", "text/csv; charset=utf-8"),
        (
            ExportFormat::Xlsx,
            "xlsx",
            "XLSX",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        (ExportFormat::Txt, "txt", "TXT", "text/plain; charset=utf-8"),
        (ExportFormat::Json, "json", "JSON", "application/json; charset=utf-8"),
        (ExportFormat::Html, "html", "HTML", "text/html; charset=utf-8"),
        (ExportFormat::Pdf, "pdf", "PDF", "application/pdf"),
    ];
    for (fmt, ext, label, mime) in cases {
        assert_eq!(fmt.extension(), ext);
        assert_eq!(fmt.label(), label);
        assert_eq!(fmt.mime_type(), mime);
    }
}

#[test]
fn report_document_serde_roundtrip_preserves_all_sections() {
    let doc = sample_report();
    let json = serde_json::to_string_pretty(&doc).expect("serialize report document");
    assert!(json.contains("\"kind\": \"kpi_strip\""));
    assert!(json.contains("\"kind\": \"stacked_bar_chart\""));
    assert!(json.contains("\"kind\": \"bar_chart\""));
    assert!(json.contains("\"kind\": \"findings\""));
    assert!(json.contains("\"kind\": \"data_table\""));
    assert!(json.contains("\"kind\": \"key_value_card\""));

    let restored: ReportDocument = serde_json::from_str(&json).expect("deserialize report document");
    assert_eq!(restored, doc);

    let opts = ReportOptions::default();
    assert!(opts.include_watermark);
    assert!(!opts.default_dark);
}

#[test]
fn csv_exporter_follows_rfc4180_and_formats_types() {
    let csv = export_sheet_csv(&sample_sheet());
    assert!(!csv.starts_with('\u{FEFF}'), "UTF-8 CSV must not include BOM");
    assert!(csv.starts_with("URL,Depth,TTFB (s),Indexable %,Canonical OK,Notes\n"));
    assert!(csv.contains("https://example.test/docs/a&b<c>,1,0.42,85.2%,true,\"Quoted \"\"note\"\", with comma\nand newline\"\n"));
    assert!(csv.contains("https://example.test/blog,2,1.25,100.0%,false,\n"));
    assert!(csv.contains("https://example.test/ctrl\x00\x07clean,3,,,true,"));
}

#[test]
fn txt_exporter_aligns_numeric_columns_caps_width_and_adds_footer() {
    let txt = export_sheet_txt(&sample_sheet());
    assert!(txt.starts_with("# Crawl Depth & Status\nDistribution by click depth\n\n"));
    assert!(txt.contains("---: |"));
    assert!(txt.contains("85.2%"));
    assert!(txt.contains("..."));
    assert!(txt.trim_end().ends_with("3 rows"));
    assert!(!txt.contains('\u{2014}'), "no em dashes allowed");
}

#[test]
fn json_exporter_emits_structured_sheet_payload() {
    let json_str = export_sheet_json(&sample_sheet()).expect("export JSON");
    let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid JSON");
    assert_eq!(parsed["name"], "Crawl Depth & Status");
    assert_eq!(parsed["subtitle"], "Distribution by click depth");
    assert_eq!(parsed["columns"].as_array().unwrap().len(), 6);
    assert_eq!(parsed["row_count"], 3);
    assert_eq!(parsed["total_rows"], 3);
    assert_eq!(parsed["rows"][0][1], 1);
    assert_eq!(parsed["rows"][0][3], 85.2);
    assert_eq!(parsed["rows"][0][4], true);
    assert!(parsed["rows"][1][5].is_null());
    assert!(parsed["rows"][2][2].is_null(), "NaN serializes as null");
}

#[test]
fn xlsx_single_sheet_zip_xml_styles_and_escaping_are_valid() {
    let bytes = export_sheet_xlsx(&sample_sheet()).expect("build xlsx");
    let entries = parse_zip_entries(&bytes);

    for required in [
        "[Content_Types].xml",
        "_rels/.rels",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "xl/styles.xml",
        "xl/worksheets/sheet1.xml",
    ] {
        assert!(entries.contains_key(required), "missing OOXML part {required}");
    }

    let styles = String::from_utf8(entries["xl/styles.xml"].clone()).unwrap();
    assert!(styles.contains("FF0B1F3A"), "missing AnchorGenius Navy header fill");
    assert!(styles.contains("FFF7F4EC"), "missing Parchment header font");
    assert!(styles.contains("formatCode=\"0.0%\""));
    assert!(styles.contains("formatCode=\"#,##0\""));
    assert!(styles.contains("formatCode=\"#,##0.00\""));

    let workbook = String::from_utf8(entries["xl/workbook.xml"].clone()).unwrap();
    assert!(workbook.contains("name=\"Crawl Depth &amp; Status\""));

    let sheet1 = String::from_utf8(entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(sheet1.contains(r#"<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>"#));
    assert!(sheet1.contains("<cols>"));
    assert!(sheet1.contains(r#"<autoFilter ref="A1:F4"/>"#));
    assert!(sheet1.contains(r#"<c r="A1" s="1" t="inlineStr">"#));
    assert!(sheet1.contains("https://example.test/docs/a&amp;b&lt;c&gt;"));
    assert!(sheet1.contains(r#"<c r="B2" s="3"><v>1</v></c>"#));
    assert!(sheet1.contains(r#"<c r="C2" s="4"><v>0.42</v></c>"#));
    assert!(sheet1.contains(r#"<c r="D2" s="2"><v>0.852</v></c>"#));
    assert!(sheet1.contains(r#"<c r="E2" s="0" t="b"><v>1</v></c>"#));
    assert!(sheet1.contains(r#"<c r="E3" s="0" t="b"><v>0</v></c>"#));
    assert!(
        sheet1.contains("https://example.test/ctrlclean"),
        "illegal XML 1.0 control chars must be stripped"
    );
    assert!(!sheet1.contains("NaN"));
    assert!(!sheet1.contains("inf"));
}

#[test]
fn xlsx_multi_sheet_sanitizes_and_deduplicates_names() {
    let wb = ExportWorkbook {
        title: "Multi Sheet Test".to_string(),
        sheets: vec![
            ExportSheet {
                name: "Summary: A/B\\C?D*E[F]".to_string(),
                subtitle: None,
                columns: vec!["K".to_string()],
                rows: vec![vec![CellValue::Int(1)]],
            },
            ExportSheet {
                name: "Summary".to_string(),
                subtitle: None,
                columns: vec!["K".to_string()],
                rows: vec![vec![CellValue::Int(2)]],
            },
            ExportSheet {
                name: "summary".to_string(),
                subtitle: None,
                columns: vec!["K".to_string()],
                rows: vec![vec![CellValue::Int(3)]],
            },
            ExportSheet {
                name: "Very Long Worksheet Name That Easily Exceeds Thirty One Characters".to_string(),
                subtitle: None,
                columns: vec!["K".to_string()],
                rows: vec![vec![CellValue::Int(4)]],
            },
            ExportSheet {
                name: "Very Long Worksheet Name That Easily Exceeds Thirty One Characters".to_string(),
                subtitle: None,
                columns: vec!["K".to_string()],
                rows: vec![vec![CellValue::Int(5)]],
            },
        ],
    };

    let bytes = export_workbook_xlsx(&wb).expect("export multi-sheet workbook");
    let entries = parse_zip_entries(&bytes);
    let workbook_xml = String::from_utf8(entries["xl/workbook.xml"].clone()).unwrap();

    assert!(workbook_xml.contains("name=\"Summary- A-B-C-D-E-F-\""));
    assert!(workbook_xml.contains("name=\"Summary\""));
    assert!(workbook_xml.contains("name=\"summary (2)\""));
    assert!(workbook_xml.contains("name=\"Very Long Worksheet Name That E\""));
    assert!(workbook_xml.contains("name=\"Very Long Worksheet Name Th (2)\""));
    assert!(entries.contains_key("xl/worksheets/sheet5.xml"));

    // Blank sheet name produces InvalidSheetName error
    let bad = ExportSheet {
        name: "   ".to_string(),
        subtitle: None,
        columns: vec![],
        rows: vec![],
    };
    let err = export_sheet_xlsx(&bad).expect_err("blank sheet name must fail");
    assert!(matches!(err, ExportError::InvalidSheetName(_)));
}

#[test]
fn report_to_workbook_and_txt_convert_every_section() {
    let doc = sample_report();
    let wb = report_to_workbook(&doc);
    assert_eq!(wb.sheets.len(), 7, "Overview + 6 report sections");
    assert_eq!(wb.sheets[0].name, "Overview");
    assert_eq!(wb.sheets[1].name, "Key Signals");
    assert_eq!(wb.sheets[2].name, "Click Depth by Template");
    assert_eq!(wb.sheets[3].name, "HTTP Status Distribution");
    assert_eq!(wb.sheets[4].name, "Priority Findings");
    assert_eq!(wb.sheets[5].name, "Sampled Pages");
    assert_eq!(wb.sheets[6].name, "Crawl Profile");

    // Verify full report workbook exports cleanly to valid .xlsx
    let xlsx_bytes = export_workbook_xlsx(&wb).expect("report workbook xlsx");
    let entries = parse_zip_entries(&xlsx_bytes);
    assert!(entries.contains_key("xl/worksheets/sheet7.xml"));

    let txt = report_to_txt(&doc);
    assert!(txt.contains("# Site Crawl Health Report"));
    assert!(txt.contains("Health Score: 84/100"));
    assert!(txt.contains("## Key Signals"));
    assert!(txt.contains("## Click Depth by Template"));
    assert!(txt.contains("## HTTP Status Distribution"));
    assert!(txt.contains("## Priority Findings"));
    assert!(txt.contains("## Sampled Pages"));
    assert!(txt.contains("## Crawl Profile"));
    assert!(!txt.contains('\u{2014}'), "report_to_txt must not contain em dashes");
}

#[test]
fn html_report_is_self_contained_interactive_themed_and_escaped() {
    let mut doc = sample_report();
    // Inject script-breakout & XSS payloads into untrusted fields
    doc.title = "Audit </script><script>alert(1)</script> & Review".to_string();
    doc.verdict_detail = "<img src=x onerror=alert(1)> \"quoted\"".to_string();
    if let ReportSection::BarChart(ref mut spec) = doc.sections[2] {
        spec.buckets[0].color_hex = "red\" onload=\"alert(1)".to_string();
    }

    let opts = ReportOptions {
        include_watermark: true,
        default_dark: true,
        generated_at_label: "2026-12-17 14:30 UTC".to_string(),
    };
    let html = render_report_html(&doc, &opts);

    // Theme & identity checks
    assert!(html.contains("<html lang=\"en\" data-theme=\"dark\">"));
    assert!(html.contains(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:; connect-src 'none'; font-src 'none'; base-uri 'none'; form-action 'none';\">"
    ));
    assert!(html.contains("#F7F4EC"));
    assert!(html.contains("#0B1F3A"));
    assert!(html.contains("#E8B04B"));
    assert!(html.contains("ag-emblem"));
    assert!(html.contains("Generated with AnchorGenius Crawl · anchorgenius.com"));
    assert!(html.contains("@media print"));

    // Zero external CDN / script / link references
    assert!(!html.contains("<script src="));
    assert!(!html.contains("<link "));
    assert!(!html.contains("@import"));

    // Zero em dashes anywhere in generated HTML/CSS/JS
    assert!(!html.contains('\u{2014}'), "generated HTML must not contain em dashes");

    // Interactive UI hooks
    assert!(html.contains("data-mode=\"counts\""));
    assert!(html.contains("data-mode=\"pct\""));
    assert!(html.contains("data-series-key=\"blog\""));
    assert!(html.contains("data-export=\"csv\""));
    assert!(html.contains("data-export=\"svg\""));
    assert!(html.contains("data-table-search"));
    assert!(html.contains("data-active-filter"));
    assert!(html.contains("data-sev-filter=\"critical\""));
    assert!(html.contains("id=\"ag-theme-toggle\""));
    assert!(html.contains("id=\"ag-print-btn\""));
    assert!(html.contains("id=\"ag-export-all-csv\""));

    // XSS & script-breakout defense
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(!html.contains("<img src=x onerror=alert(1)>"));
    assert!(!html.contains("red\" onload=\"alert(1)"));
    assert!(html.contains("\\u003c/script\\u003e"));

    // Embedded JSON script parses cleanly
    let marker = "<script type=\"application/json\" id=\"ag-report-data\">";
    let start = html.find(marker).expect("embedded json script") + marker.len();
    let end = html[start..].find("</script>").expect("closing json script") + start;
    let payload: serde_json::Value =
        serde_json::from_str(&html[start..end]).expect("embedded JSON must parse cleanly");
    assert_eq!(payload["sections"].as_array().unwrap().len(), 6);
    assert_eq!(
        payload["sections"][2]["buckets"][0]["color_hex"],
        "#1F5E8C",
        "malicious color must fall back to safe hex"
    );

    // Watermark disabled check
    let no_wm = render_report_html(
        &sample_report(),
        &ReportOptions {
            include_watermark: false,
            default_dark: false,
            generated_at_label: String::new(),
        },
    );
    assert!(no_wm.contains("<html lang=\"en\" data-theme=\"light\">"));
    assert!(!no_wm.contains("<svg class=\"ag-emblem\""));
    assert!(!no_wm.contains("class=\"ag-brand-badge\""));
    assert!(!no_wm.contains("Generated with AnchorGenius Crawl"));
}

#[test]
fn xlsx_handles_empty_workbook_and_wide_columns_beyond_z() {
    let empty_wb = ExportWorkbook {
        title: "Empty".to_string(),
        sheets: vec![],
    };
    let empty_bytes = export_workbook_xlsx(&empty_wb).expect("empty workbook still valid xlsx");
    let empty_entries = parse_zip_entries(&empty_bytes);
    let empty_wb_xml = String::from_utf8(empty_entries["xl/workbook.xml"].clone()).unwrap();
    assert!(empty_wb_xml.contains("name=\"Sheet1\""));

    let wide_cols: Vec<String> = (1..=28).map(|i| format!("Col {i}")).collect();
    let wide_row: Vec<CellValue> = (1..=28).map(CellValue::Int).collect();
    let wide_sheet = ExportSheet {
        name: "Wide".to_string(),
        subtitle: None,
        columns: wide_cols,
        rows: vec![wide_row],
    };
    let wide_bytes = export_sheet_xlsx(&wide_sheet).expect("wide sheet xlsx");
    let wide_entries = parse_zip_entries(&wide_bytes);
    let sheet1 = String::from_utf8(wide_entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(sheet1.contains(r#"<c r="AA1" s="1" t="inlineStr">"#));
    assert!(sheet1.contains(r#"<c r="AB1" s="1" t="inlineStr">"#));
    assert!(sheet1.contains(r#"<c r="AB2" s="3"><v>28</v></c>"#));
    assert!(sheet1.contains(r#"<autoFilter ref="A1:AB2"/>"#));
}

#[test]
fn empty_and_zero_charts_render_without_nan_or_panic() {
    let doc = ReportDocument {
        title: "Zero Data Report".to_string(),
        subtitle: String::new(),
        scope: ReportScope::Page,
        site_host: "empty.test".to_string(),
        run_label: "Run #0".to_string(),
        health_score: None,
        verdict_tone: ReportTone::Neutral,
        verdict_headline: "No pages yet".to_string(),
        verdict_detail: String::new(),
        sections: vec![
            ReportSection::StackedBarChart(StackedBarChartSpec {
                id: "empty-stacked".to_string(),
                title: "Empty Stacked".to_string(),
                subtitle: String::new(),
                categories: vec!["D0".to_string()],
                series: vec![StackedBarSeries {
                    key: "s1".to_string(),
                    label: "Series 1".to_string(),
                    color_hex: "#1F5E8C".to_string(),
                    values: vec![0],
                }],
                filter_table_id: None,
                filter_column_index: None,
            }),
            ReportSection::BarChart(BarChartSpec {
                id: "empty-bar".to_string(),
                title: "Empty Bar".to_string(),
                subtitle: String::new(),
                unit: String::new(),
                summary_note: String::new(),
                buckets: vec![],
                filter_table_id: None,
                filter_column_index: None,
            }),
            ReportSection::Findings {
                id: "empty-findings".to_string(),
                title: "Findings".to_string(),
                subtitle: String::new(),
                items: vec![],
            },
            ReportSection::DataTable(ReportTableSpec {
                id: "empty-table".to_string(),
                title: "Empty Table".to_string(),
                subtitle: String::new(),
                columns: vec!["URL".to_string()],
                rows: vec![],
                searchable: false,
                initial_limit: 0,
            }),
        ],
    };

    let html = render_report_html(&doc, &ReportOptions::default());
    assert!(!html.contains("NaN"));
    assert!(html.contains("No findings recorded for this section."));
    assert!(html.contains("No rows available."));

    let wb = report_to_workbook(&doc);
    let xlsx = export_workbook_xlsx(&wb).expect("zero data workbook xlsx");
    let entries = parse_zip_entries(&xlsx);
    assert!(entries.contains_key("xl/worksheets/sheet5.xml"));

    let txt = report_to_txt(&doc);
    assert!(txt.contains("# Zero Data Report"));
}

#[test]
fn write_sheet_to_path_and_write_report_html_create_files() {
    let dir = temp_test_dir("writers");
    let sheet = sample_sheet();

    for fmt in [
        ExportFormat::Csv,
        ExportFormat::Txt,
        ExportFormat::Json,
        ExportFormat::Xlsx,
        ExportFormat::Html,
    ] {
        let out = dir.join(format!("sheet.{}", fmt.extension()));
        let written = write_sheet_to_path(&sheet, fmt, &out).expect("write sheet");
        assert!(written > 0);
        let disk_bytes = fs::read(&out).expect("read written file");
        assert_eq!(disk_bytes.len(), written);
        if fmt == ExportFormat::Xlsx {
            let entries = parse_zip_entries(&disk_bytes);
            assert!(entries.contains_key("xl/worksheets/sheet1.xml"));
        }
    }

    let html_path = dir.join("nested").join("report.html");
    let html_len = write_report_html(&sample_report(), &ReportOptions::default(), &html_path)
        .expect("write report html");
    assert!(html_len > 4_000);
    assert_eq!(fs::read(&html_path).unwrap().len(), html_len);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn real_chrome_pdf_export_when_available() {
    if !is_pdf_export_available() {
        return;
    }
    let dir = temp_test_dir("real-pdf");
    let pdf_path = dir.join("site-report.pdf");
    let size = render_report_pdf(&sample_report(), &ReportOptions::default(), &pdf_path)
        .expect("real Chrome PDF render should succeed");
    assert!(size > 1_024, "generated PDF unexpectedly small: {size} bytes");
    let bytes = fs::read(&pdf_path).expect("read generated PDF");
    assert!(bytes.starts_with(b"%PDF-"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn html_report_embedded_json_escapes_comments_and_script_tags_cleanly() {
    let mut doc = sample_report();
    let tricky_title = "<!-- comment --> </script><script>alert(1)</script> & sep\u{2028}end\u{2029}";
    let tricky_finding = "Header <!-- hidden --> & </script>";
    let tricky_cell = "<!-- raw --> & </script>";
    doc.title = tricky_title.to_string();
    if let ReportSection::Findings { ref mut items, .. } = doc.sections[3] {
        items[0].title = tricky_finding.to_string();
    }
    if let ReportSection::DataTable(ref mut spec) = doc.sections[4] {
        spec.rows[0][0] = CellValue::Text(tricky_cell.to_string());
    }

    let html = render_report_html(&doc, &ReportOptions::default());
    let marker = "<script type=\"application/json\" id=\"ag-report-data\">";
    let start = html.find(marker).expect("embedded json script") + marker.len();
    let end = html[start..].find("</script>").expect("closing json script") + start;
    let raw_json = &html[start..end];

    assert!(!raw_json.contains('<'), "raw '<' must not appear in script JSON");
    assert!(!raw_json.contains('>'), "raw '>' must not appear in script JSON");
    assert!(!raw_json.contains('&'), "raw '&' must not appear in script JSON");
    assert!(!raw_json.contains("<\\!--"), "invalid JSON escape must never be emitted");
    assert!(!raw_json.contains('\u{2028}'));
    assert!(!raw_json.contains('\u{2029}'));
    assert!(raw_json.contains("\\u003c!--"));
    assert!(raw_json.contains("--\\u003e"));
    assert!(raw_json.contains("\\u003c/script\\u003e"));
    assert!(raw_json.contains("\\u0026"));
    assert!(raw_json.contains("\\u2028"));
    assert!(raw_json.contains("\\u2029"));

    let payload: serde_json::Value =
        serde_json::from_str(raw_json).expect("embedded JSON must parse cleanly");
    assert_eq!(payload["title"], tricky_title);
    assert_eq!(payload["sections"][3]["items"][0]["title"], tricky_finding);
    assert_eq!(payload["sections"][4]["rows"][0][0]["d"], tricky_cell);
}

#[test]
fn csv_export_neutralizes_formula_injection_and_preserves_negative_numbers() {
    let sheet = ExportSheet {
        name: "Formula Guard".to_string(),
        subtitle: None,
        columns: vec![
            "=HEADER".to_string(),
            "TextA".to_string(),
            "TextB".to_string(),
            "NegInt".to_string(),
            "NegFloat".to_string(),
            "NegPct".to_string(),
        ],
        rows: vec![
            vec![
                CellValue::Text("=SUM(A1)".to_string()),
                CellValue::Text("+1+1".to_string()),
                CellValue::Text("-2+3".to_string()),
                CellValue::Int(-5),
                CellValue::Float(-1.5),
                CellValue::Pct(-2.5),
            ],
            vec![
                CellValue::Text("@SUM".to_string()),
                CellValue::Text(" =cmd".to_string()),
                CellValue::Text("\t=1".to_string()),
                CellValue::Int(-42),
                CellValue::Float(-0.25),
                CellValue::Pct(-10.0),
            ],
        ],
    };

    let csv = export_sheet_csv(&sheet);
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[0], "\"'=HEADER\",TextA,TextB,NegInt,NegFloat,NegPct");
    assert_eq!(
        lines[1],
        "\"'=SUM(A1)\",\"'+1+1\",\"'-2+3\",-5,-1.50,-2.5%"
    );
    assert_eq!(
        lines[2],
        "\"'@SUM\",\"' =cmd\",\"'\t=1\",-42,-0.25,-10.0%"
    );

    // Confirm inline JS csvField also skips finite JS numbers while guarding formula strings.
    let html = render_report_html(&sample_report(), &ReportOptions::default());
    assert!(html.contains("typeof val === 'number' && Number.isFinite(val)"));
    assert!(html.contains("/^\\s*[=+\\-@\\t\\r]/.test(str)"));
}

#[test]
fn xlsx_truncates_long_cells_remaps_history_and_handles_empty_report_titles() {
    let oversized: String = "⚓".repeat(33_000);
    let wb = ExportWorkbook {
        title: "Edge Cases".to_string(),
        sheets: vec![
            ExportSheet {
                name: "History".to_string(),
                subtitle: None,
                columns: vec!["Payload".to_string()],
                rows: vec![vec![CellValue::Text(oversized)]],
            },
            ExportSheet {
                name: "history".to_string(),
                subtitle: None,
                columns: vec!["Count".to_string()],
                rows: vec![vec![CellValue::Int(7)]],
            },
        ],
    };

    let bytes = export_workbook_xlsx(&wb).expect("xlsx edge cases");
    let entries = parse_zip_entries(&bytes);
    let workbook_xml = String::from_utf8(entries["xl/workbook.xml"].clone()).unwrap();
    assert!(workbook_xml.contains("name=\"History Data\""));
    assert!(workbook_xml.contains("name=\"History Data (2)\""));
    assert!(!workbook_xml.contains("name=\"History\""));

    let sheet1 = String::from_utf8(entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    let start_marker = r#"<c r="A2" s="0" t="inlineStr"><is><t xml:space="preserve">"#;
    let start = sheet1.find(start_marker).expect("A2 cell") + start_marker.len();
    let end = sheet1[start..].find("</t>").expect("closing </t>") + start;
    assert_eq!(sheet1[start..end].chars().count(), 32_767);

    // Empty report titles and blank/quote-only section titles still produce valid non-empty sheets.
    let mut empty_doc = sample_report();
    empty_doc.title = "   ".to_string();
    empty_doc.site_host = String::new();
    if let ReportSection::DataTable(ref mut spec) = empty_doc.sections[4] {
        spec.title = "'''".to_string();
    }
    let report_wb = report_to_workbook(&empty_doc);
    assert!(!report_wb.title.trim().is_empty());
    assert!(report_wb.sheets.iter().all(|s| !s.name.trim().is_empty()));
    let report_xlsx = export_workbook_xlsx(&report_wb).expect("empty-title report xlsx");
    let report_entries = parse_zip_entries(&report_xlsx);
    assert!(report_entries.contains_key("xl/worksheets/sheet7.xml"));
}

#[test]
fn txt_exporter_escapes_pipes_and_strips_non_whitespace_control_chars() {
    let sheet = ExportSheet {
        name: "Pipe & Control Check".to_string(),
        subtitle: None,
        columns: vec!["Col | One".to_string(), "Value".to_string()],
        rows: vec![vec![
            CellValue::Text("a | b \x00\x07\x1bc".to_string()),
            CellValue::Int(10),
        ]],
    };

    let txt = export_sheet_txt(&sheet);
    assert!(txt.contains("Col \\| One"));
    assert!(txt.contains("a \\| b c"));
    assert!(!txt.contains('\x00'));
    assert!(!txt.contains('\x07'));
    assert!(!txt.contains('\x1b'));
}
