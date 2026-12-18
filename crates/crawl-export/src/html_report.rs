//! Single-file interactive HTML report generator with AnchorGenius Inkwake visual identity.
//!
//! Zero external URLs or CDNs: all CSS, SVG artwork, chart data, and interactive vanilla JS
//! are bundled inside one self-contained HTML file.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::tabular::{format_cell_display, is_numeric_cell};
use crate::{
    BarChartSpec, CellValue, ExportError, ReportDocument, ReportFinding, ReportKpi, ReportOptions,
    ReportSection, ReportTableSpec, ReportTone, StackedBarChartSpec,
};

const FALLBACK_SERIES_COLOR: &str = "#1F5E8C";

const EMBLEM_SVG: &str = r##"<svg class="ag-emblem" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="20" height="20" aria-hidden="true"><rect x="10" y="10" width="492" height="492" rx="85" ry="85" fill="#F7F4EC" stroke="#D6CEBC" stroke-width="20"/><g transform="translate(256 256) scale(0.86) translate(-256 -256)"><g transform="translate(0.000000,512.000000) scale(0.100000,-0.100000)" fill="#FFFDF7"><path d="M2295 4615 c-604 -86 -1292 -464 -1846 -1015 -433 -429 -384 -788 152 -1113 21 -13 27 -25 31 -66 3 -34 16 -69 38 -103 l32 -53 -18 -34 c-56 -103 -209 -210 -335 -234 -69 -14 -70 -14 -21 -48 52 -36 114 -58 183 -66 68 -7 70 -12 34 -83 -38 -74 -56 -155 -57 -251 0 -126 7 -143 39 -88 68 120 133 179 133 121 0 -16 9 -65 21 -110 19 -77 19 -82 3 -114 -65 -126 -56 -356 20 -507 20 -39 26 -65 26 -116 l0 -65 -135 0 -135 0 0 -85 0 -85 2095 0 2095 0 0 85 0 85 -135 0 -135 0 0 64 c0 46 7 78 25 117 74 162 84 369 24 493 -23 48 -23 62 -4 151 8 39 17 87 20 107 4 23 11 38 20 38 15 0 101 -100 118 -137 17 -37 25 -27 32 40 9 85 -16 201 -66 304 -48 101 -49 93 16 93 63 0 132 21 187 57 50 33 48 39 -14 47 -84 11 -173 61 -255 144 -82 81 -83 83 -48 123 26 32 45 87 45 135 0 25 6 33 43 51 118 58 277 204 347 319 187 309 62 578 -471 1021 -714 591 -1463 869 -2104 778z"/></g><g transform="translate(0.000000,512.000000) scale(0.100000,-0.100000)" fill="#0B1F3A"><path d="M2295 4615 c-468 -66 -939 -282 -1434 -658 -268 -203 -504 -429 -596 -571 -216 -331 -103 -632 337 -900 22 -13 28 -24 28 -54 0 -43 29 -111 59 -141 l22 -22 -33 -47 c-79 -116 -204 -202 -329 -225 -69 -14 -70 -14 -21 -48 54 -37 116 -59 188 -66 35 -3 64 -8 64 -10 0 -2 -14 -30 -30 -63 -43 -85 -61 -162 -62 -261 -1 -133 6 -143 48 -72 19 32 55 81 79 108 l44 50 1 -41 c0 -22 9 -77 21 -122 19 -77 19 -82 3 -114 -86 -166 -46 -436 92 -631 19 -26 34 -49 34 -52 0 -3 -79 -5 -175 -5 l-175 0 0 -85 0 -85 2095 0 2095 0 0 85 0 85 -175 0 c-96 0 -175 2 -175 5 0 3 18 32 40 64 132 193 167 448 85 613 l-23 46 18 74 c10 40 21 100 25 133 l7 60 54 -60 c29 -32 61 -74 71 -92 25 -46 30 -42 38 30 9 85 -16 201 -66 304 -48 101 -49 93 16 93 63 0 132 21 187 57 50 33 48 39 -14 47 -84 11 -173 61 -255 144 -82 81 -83 83 -48 123 26 32 45 87 45 135 0 25 6 33 43 51 297 145 484 470 408 711 -136 437 -1162 1185 -1861 1356 -253 62 -557 82 -775 51z m475 -139 c535 -72 1064 -340 1626 -823 453 -388 521 -607 271 -870 -62 -65 -204 -173 -227 -173 -5 0 -10 56 -12 124 -4 151 -5 153 -144 249 -235 162 -582 307 -915 382 -84 20 -337 65 -359 65 -3 0 -25 -27 -49 -60 -201 -276 -632 -273 -818 5 -19 30 -42 55 -49 55 -7 0 -77 -11 -157 -24 -419 -71 -800 -214 -1097 -411 -155 -103 -154 -102 -159 -256 -1 -71 -5 -129 -8 -129 -15 0 -115 65 -166 107 -172 144 -246 325 -192 471 66 175 371 477 753 745 609 428 1186 612 1702 543z m9 -1496 c533 -31 973 -137 1356 -325 209 -103 240 -136 214 -230 -12 -43 -5 -44 -99 10 -427 247 -1236 403 -1901 366 -601 -33 -1199 -183 -1522 -382 -53 -33 -60 -31 -73 19 -25 93 81 173 389 296 471 190 1066 279 1636 246z m156 -581 c147 -12 297 -35 615 -93 362 -66 496 -70 618 -16 71 32 87 11 26 -34 -112 -82 -316 -96 -609 -42 -558 103 -633 111 -1045 111 -382 -1 -465 -9 -905 -91 -434 -80 -610 -73 -734 32 -47 40 -25 47 57 18 142 -49 273 -42 679 36 476 92 864 116 1298 79z m-876 -296 c13 -73 74 -210 113 -257 l25 -29 6 114 c6 117 22 217 38 234 5 5 9 -2 9 -17 0 -124 170 -440 278 -516 l29 -21 6 72 c6 82 31 154 84 235 42 67 185 252 194 252 11 0 -12 -115 -42 -204 -16 -49 -27 -91 -25 -93 26 -27 211 143 262 242 33 63 28 62 164 40 221 -35 226 -39 326 -249 63 -133 67 -126 -79 -126 -232 0 -578 -37 -605 -64 -20 -20 -27 -136 -10 -159 12 -16 20 -16 128 -2 242 32 442 47 633 47 219 0 213 -2 177 67 -35 70 -67 99 -114 106 l-43 7 14 46 c8 26 17 91 20 145 7 115 10 116 75 23 119 -173 164 -378 135 -621 l-9 -70 37 35 c20 19 48 54 62 78 14 24 27 42 28 40 18 -20 -67 -589 -113 -753 l-8 -30 -1301 -3 -1301 -2 -26 107 c-25 105 -86 449 -86 486 0 15 8 12 42 -17 63 -54 66 -52 43 34 -39 143 -55 334 -36 435 l7 40 18 -75 c31 -124 40 -135 55 -60 26 131 121 362 179 437 9 11 31 24 48 28 l32 6 4 -98 c3 -64 12 -118 25 -154 l21 -57 -79 -4 c-91 -5 -114 -20 -155 -100 -41 -81 -40 -82 79 -75 132 7 389 -8 642 -38 225 -27 220 -28 219 48 -1 82 -10 104 -46 116 -52 16 -289 41 -461 48 l-159 6 6 31 c8 46 112 248 149 290 30 34 38 38 122 50 158 24 150 27 164 -51z m-1129 -779 c11 -36 20 -68 20 -70 0 -2 -15 -4 -32 -4 -55 0 -78 -30 -78 -99 0 -42 14 -55 25 -22 41 129 165 -26 222 -278 18 -80 36 -154 39 -163 5 -16 -3 -18 -64 -18 l-70 0 -66 70 c-191 203 -229 552 -69 635 45 23 51 19 73 -51z m3357 22 c117 -126 66 -422 -104 -606 l-65 -70 -69 0 c-38 0 -69 2 -69 4 0 57 75 323 106 376 77 132 114 153 153 89 l20 -32 6 25 c18 72 -26 128 -91 115 -17 -3 -24 0 -21 7 3 7 13 40 23 75 17 62 17 63 48 57 17 -3 45 -21 63 -40z M2470 4208 c-88 -61 -91 -212 -6 -258 50 -26 32 -40 -51 -40 -97 0 -105 -5 -101 -61 l3 -44 89 -3 88 -3 -4 -144 c-4 -166 -15 -194 -76 -180 -55 12 -140 85 -99 85 50 1 41 22 -43 100 l-85 79 -14 -27 c-20 -37 -26 -170 -11 -216 11 -35 13 -36 29 -22 19 17 41 21 41 8 0 -23 101 -108 171 -143 43 -21 93 -52 112 -69 42 -37 42 -37 83 -1 18 16 69 48 114 71 57 30 96 60 133 101 l53 58 21 -21 21 -21 12 44 c14 52 8 160 -11 207 l-14 32 -82 -76 c-91 -83 -95 -91 -58 -100 33 -8 32 -18 -8 -48 -120 -92 -157 -55 -157 155 l0 128 88 3 87 3 3 44 c4 56 -4 61 -100 61 -87 0 -94 8 -47 48 146 122 -24 357 -181 250z m120 -86 c45 -36 22 -102 -35 -102 -57 0 -81 55 -41 95 30 30 46 31 76 7z M1650 1419 c-206 -14 -270 -33 -270 -78 0 -49 18 -55 123 -43 50 7 122 14 160 18 l67 6 0 -45 c0 -60 33 -108 88 -127 86 -30 172 33 172 124 l0 41 48 -3 c35 -3 57 -12 89 -38 62 -51 102 -38 74 23 -8 18 -9 29 -1 37 71 71 -191 112 -550 85z M3082 1419 c-163 -14 -203 -32 -175 -79 10 -15 10 -25 2 -44 -28 -61 14 -72 74 -21 23 20 52 35 66 35 14 0 36 3 49 6 20 6 22 3 22 -38 0 -61 33 -108 88 -128 87 -30 172 33 172 127 l0 45 63 -6 c34 -4 106 -12 159 -18 112 -13 131 -6 126 46 -2 26 -9 33 -38 42 -92 30 -434 49 -608 33z M1420 1225 c-18 -21 0 -76 44 -136 114 -154 383 -199 579 -96 53 28 107 77 107 97 0 33 -32 30 -112 -9 -211 -104 -449 -58 -530 103 -30 58 -61 73 -88 41z M3601 1185 c-95 -168 -324 -209 -545 -98 -62 31 -70 33 -84 19 -22 -22 7 -60 79 -104 225 -136 544 -55 634 161 37 89 -35 109 -84 22z"/></g></g></svg>"##;

/// Render a `ReportDocument` into a self-contained single-file interactive HTML string.
#[must_use]
pub fn render_report_html(doc: &ReportDocument, opts: &ReportOptions) -> String {
    let theme = if opts.default_dark { "dark" } else { "light" };
    let page_title = if opts.include_watermark {
        format!("{} - AnchorGenius Crawl", doc.title.trim())
    } else {
        doc.title.trim().to_string()
    };

    let mut html = String::with_capacity(32 * 1024);
    html.push_str("<!DOCTYPE html>\n<html lang=\"en\" data-theme=\"");
    html.push_str(theme);
    html.push_str("\">\n<head>\n<meta charset=\"utf-8\">\n");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    html.push_str("<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:; connect-src 'none'; font-src 'none'; base-uri 'none'; form-action 'none';\">\n");
    html.push_str("<title>");
    push_html_escaped(&mut html, &page_title);
    html.push_str("</title>\n<style>\n");
    html.push_str(REPORT_CSS);
    html.push_str("\n</style>\n</head>\n<body>\n");

    render_hero(&mut html, doc, opts);
    render_toolbar(&mut html, doc, opts);

    html.push_str("<main class=\"ag-main\">\n");
    for (idx, section) in doc.sections.iter().enumerate() {
        render_section(&mut html, section, idx);
    }
    html.push_str("</main>\n");

    render_footer(&mut html, opts);

    html.push_str("<div id=\"ag-tooltip\" class=\"ag-tooltip\" role=\"tooltip\" hidden></div>\n");

    let payload_json = build_embedded_json(doc, opts);
    html.push_str("<script type=\"application/json\" id=\"ag-report-data\">");
    html.push_str(&payload_json);
    html.push_str("</script>\n<script>\n");
    html.push_str(REPORT_JS);
    html.push_str("\n</script>\n</body>\n</html>\n");
    html
}

/// Render a `ReportDocument` to HTML and write it to `path`, returning bytes written.
pub fn write_report_html(
    doc: &ReportDocument,
    opts: &ReportOptions,
    path: &Path,
) -> Result<usize, ExportError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let html = render_report_html(doc, opts);
    let bytes = html.as_bytes();
    fs::write(path, bytes)?;
    Ok(bytes.len())
}

// ---------------------------------------------------------------------------
// SSR HTML Rendering
// ---------------------------------------------------------------------------

fn render_hero(out: &mut String, doc: &ReportDocument, opts: &ReportOptions) {
    out.push_str("<header class=\"ag-hero\">\n<div class=\"ag-hero-inner\">\n");

    // Top metadata bar + optional AnchorGenius badge
    out.push_str("<div class=\"ag-hero-top\">\n<div class=\"ag-meta-chips\">\n");
    let _ = write!(
        out,
        "<span class=\"ag-chip ag-chip-scope\">{}</span>",
        html_escape(doc.scope.label())
    );
    if !doc.site_host.trim().is_empty() {
        let _ = write!(
            out,
            "<span class=\"ag-chip ag-chip-host\">{}</span>",
            html_escape(doc.site_host.trim())
        );
    }
    if !doc.run_label.trim().is_empty() {
        let _ = write!(
            out,
            "<span class=\"ag-chip\">{}</span>",
            html_escape(doc.run_label.trim())
        );
    }
    if !opts.generated_at_label.trim().is_empty() {
        let _ = write!(
            out,
            "<span class=\"ag-chip\">{}</span>",
            html_escape(opts.generated_at_label.trim())
        );
    }
    out.push_str("</div>\n");

    if opts.include_watermark {
        out.push_str("<div class=\"ag-brand-badge\">");
        out.push_str(EMBLEM_SVG);
        out.push_str("<span>AnchorGenius Crawl</span></div>\n");
    }
    out.push_str("</div>\n");

    // Main title + verdict + optional health score dial
    out.push_str("<div class=\"ag-hero-grid\">\n<div class=\"ag-hero-copy\">\n");
    let _ = writeln!(out, "<h1 class=\"ag-title\">{}</h1>", html_escape(&doc.title));
    if !doc.subtitle.trim().is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"ag-subtitle\">{}</p>",
            html_escape(doc.subtitle.trim())
        );
    }

    let tone_cls = doc.verdict_tone.css_token();
    let _ = write!(
        out,
        "<div class=\"ag-verdict ag-tone-{tone_cls}\">\n<div class=\"ag-verdict-head\"><span class=\"ag-tone-pill ag-tone-{tone_cls}\">{}</span><strong>{}</strong></div>\n",
        html_escape(doc.verdict_tone.label()),
        html_escape(&doc.verdict_headline)
    );
    if !doc.verdict_detail.trim().is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"ag-verdict-detail\">{}</p>",
            html_escape(doc.verdict_detail.trim())
        );
    }
    out.push_str("</div>\n</div>\n");

    if let Some(score) = doc.health_score {
        render_health_dial(out, score, doc.verdict_tone);
    }

    out.push_str("</div>\n</div>\n</header>\n");
}

fn render_health_dial(out: &mut String, score: u8, tone: ReportTone) {
    let clamped = score.min(100);
    let radius = 42.0f64;
    let circumference = 2.0 * std::f64::consts::PI * radius;
    let dash_offset = circumference * (1.0 - f64::from(clamped) / 100.0);
    let stroke = match tone {
        ReportTone::Healthy => "#38B287",
        ReportTone::Caution => "#E8B04B",
        ReportTone::AtRisk => "#E66752",
        ReportTone::Neutral => "#7FA8C9",
    };

    let _ = write!(
        out,
        r##"<div class="ag-score-card" aria-label="Health score {clamped} out of 100">
<svg class="ag-score-ring" viewBox="0 0 108 108" width="108" height="108" aria-hidden="true">
  <circle cx="54" cy="54" r="42" fill="none" stroke="rgba(247,244,236,0.16)" stroke-width="9"/>
  <circle cx="54" cy="54" r="42" fill="none" stroke="{stroke}" stroke-width="9" stroke-linecap="round"
    stroke-dasharray="{circumference:.2}" stroke-dashoffset="{dash_offset:.2}" transform="rotate(-90 54 54)"/>
  <text x="54" y="57" text-anchor="middle" fill="#F7F4EC" font-size="27" font-weight="700" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">{clamped}</text>
  <text x="54" y="73" text-anchor="middle" fill="#B6C6DA" font-size="10" font-weight="600" letter-spacing="0.06em">/ 100</text>
</svg>
<div class="ag-score-label">Health Score</div>
</div>
"##
    );
}

fn render_toolbar(out: &mut String, doc: &ReportDocument, opts: &ReportOptions) {
    out.push_str("<nav class=\"ag-toolbar ag-no-print\" aria-label=\"Report navigation\">\n<div class=\"ag-toolbar-inner\">\n<div class=\"ag-jump-list\">\n");
    for (idx, section) in doc.sections.iter().enumerate() {
        let dom_id = section_dom_id(section.id(), idx);
        let title = if section.title().trim().is_empty() {
            format!("Section {}", idx + 1)
        } else {
            section.title().trim().to_string()
        };
        let _ = writeln!(
            out,
            "<a class=\"ag-jump-pill\" href=\"#{dom_id}\">{}</a>",
            html_escape(&title)
        );
    }
    out.push_str("</div>\n<div class=\"ag-toolbar-actions\">\n");
    let theme_label = if opts.default_dark {
        "Light Theme"
    } else {
        "Dark Theme"
    };
    let _ = writeln!(
        out,
        "<button type=\"button\" class=\"ag-btn\" id=\"ag-theme-toggle\" aria-label=\"Toggle color theme\">{theme_label}</button>"
    );
    out.push_str("<button type=\"button\" class=\"ag-btn\" id=\"ag-export-all-csv\">Download All CSV</button>\n");
    out.push_str("<button type=\"button\" class=\"ag-btn ag-btn-primary\" id=\"ag-print-btn\">Print / Save PDF</button>\n");
    out.push_str("</div>\n</div>\n</nav>\n");
}

fn render_section(out: &mut String, section: &ReportSection, idx: usize) {
    let dom_id = section_dom_id(section.id(), idx);
    match section {
        ReportSection::KpiStrip { title, items, .. } => {
            render_kpi_strip(out, &dom_id, title, items);
        }
        ReportSection::StackedBarChart(spec) => {
            render_stacked_bar_section(out, &dom_id, spec);
        }
        ReportSection::BarChart(spec) => {
            render_bar_chart_section(out, &dom_id, spec);
        }
        ReportSection::Findings {
            id,
            title,
            subtitle,
            items,
        } => {
            render_findings_section(out, &dom_id, id, title, subtitle, items);
        }
        ReportSection::DataTable(spec) => {
            render_data_table_section(out, &dom_id, spec);
        }
        ReportSection::KeyValueCard {
            title,
            subtitle,
            rows,
            ..
        } => {
            render_key_value_section(out, &dom_id, title, subtitle, rows);
        }
    }
}

fn render_kpi_strip(out: &mut String, dom_id: &str, title: &str, items: &[ReportKpi]) {
    let _ = writeln!(out, "<section id=\"{dom_id}\" class=\"ag-section\">");
    if !title.trim().is_empty() {
        let _ = writeln!(out, "<h2 class=\"ag-strip-heading\">{}</h2>", html_escape(title));
    }
    out.push_str("<div class=\"ag-kpi-grid\">\n");
    for item in items {
        let tone = item.tone.css_token();
        let _ = write!(
            out,
            "<article class=\"ag-kpi ag-tone-{tone}\">\n<div class=\"ag-kpi-label\">{}</div>\n<div class=\"ag-kpi-value\">{}</div>\n<div class=\"ag-kpi-detail\">{}</div>\n</article>\n",
            html_escape(&item.label),
            html_escape(&item.value),
            html_escape(&item.detail)
        );
    }
    out.push_str("</div>\n</section>\n");
}

fn render_stacked_bar_section(out: &mut String, dom_id: &str, spec: &StackedBarChartSpec) {
    let chart_id_attr = html_escape(&spec.id);
    let _ = writeln!(
        out,
        "<section id=\"{dom_id}\" class=\"ag-card ag-chart-card\" data-chart-kind=\"stacked\" data-chart-id=\"{chart_id_attr}\">"
    );
    out.push_str("<div class=\"ag-card-head\">\n<div>\n");
    let _ = writeln!(out, "<h2 class=\"ag-card-title\">{}</h2>", html_escape(&spec.title));
    if !spec.subtitle.trim().is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"ag-card-sub\">{}</p>",
            html_escape(spec.subtitle.trim())
        );
    }
    out.push_str("</div>\n<div class=\"ag-card-tools ag-no-print\">\n");
    out.push_str("<div class=\"ag-seg\" role=\"group\" aria-label=\"Display mode\">");
    out.push_str("<button type=\"button\" class=\"ag-seg-btn is-active\" data-mode=\"counts\" aria-pressed=\"true\">Counts</button>");
    out.push_str("<button type=\"button\" class=\"ag-seg-btn\" data-mode=\"pct\" aria-pressed=\"false\">%</button>");
    out.push_str("</div>\n");
    out.push_str("<button type=\"button\" class=\"ag-btn ag-btn-sm\" data-export=\"csv\">CSV</button>\n");
    out.push_str("<button type=\"button\" class=\"ag-btn ag-btn-sm\" data-export=\"svg\">SVG</button>\n");
    out.push_str("</div>\n</div>\n");

    // Interactive legend pills
    out.push_str("<div class=\"ag-legend\" role=\"group\" aria-label=\"Toggle chart series\">\n");
    for s in &spec.series {
        let color = sanitize_hex_color(&s.color_hex);
        let sum: u64 = s.values.iter().copied().sum();
        let _ = writeln!(
            out,
            "<button type=\"button\" class=\"ag-legend-pill\" data-series-key=\"{}\" aria-pressed=\"true\"><span class=\"ag-swatch\" style=\"background:{color}\"></span><span>{}</span><span class=\"ag-legend-num\">{sum}</span></button>",
            html_escape(&s.key),
            html_escape(&s.label)
        );
    }
    out.push_str("</div>\n");

    // Initial SSR SVG chart (immediately visible and hydrated live by JS)
    out.push_str("<div class=\"ag-chart-stage\">\n");
    render_initial_stacked_svg(out, spec);
    out.push_str("</div>\n");

    if spec.filter_table_id.is_some() && spec.filter_column_index.is_some() {
        out.push_str("<p class=\"ag-chart-hint ag-no-print\">Tip: click any series pill to toggle it, or click a bar to cross-filter the linked table.</p>\n");
    } else {
        out.push_str("<p class=\"ag-chart-hint ag-no-print\">Tip: click any series pill to show or hide it, or switch between Counts and %.</p>\n");
    }

    out.push_str("</section>\n");
}

fn render_initial_stacked_svg(out: &mut String, spec: &StackedBarChartSpec) {
    let width = 820.0f64;
    let height = 290.0f64;
    let pad_l = 58.0f64;
    let pad_r = 20.0f64;
    let pad_t = 26.0f64;
    let pad_b = 52.0f64;
    let plot_w = width - pad_l - pad_r;
    let plot_h = height - pad_t - pad_b;

    let cat_count = spec.categories.len();
    let max_total = (0..cat_count)
        .map(|ci| {
            spec.series
                .iter()
                .map(|s| s.values.get(ci).copied().unwrap_or(0))
                .sum::<u64>()
        })
        .max()
        .unwrap_or(1)
        .max(1);
    let y_max = nice_ceil(max_total) as f64;

    let _ = writeln!(
        out,
        "<svg class=\"ag-svg-chart\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\" role=\"img\" aria-label=\"{}\">",
        html_escape(&spec.title)
    );
    let _ = writeln!(
        out,
        "<rect class=\"ag-svg-bg\" x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" rx=\"4\" fill=\"#FFFDF8\"/>"
    );

    // Gridlines
    for tick_idx in 0..=4 {
        let ratio = f64::from(tick_idx) / 4.0;
        let y = pad_t + plot_h * (1.0 - ratio);
        let val = (y_max * ratio).round() as u64;
        let _ = writeln!(
            out,
            "<line x1=\"{pad_l}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"#D6CEBC\" stroke-dasharray=\"3 3\"/>",
            width - pad_r
        );
        let _ = writeln!(
            out,
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#475A73\" font-size=\"11\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\">{val}</text>",
            pad_l - 8.0,
            y + 4.0
        );
    }

    if cat_count > 0 {
        let slot_w = plot_w / (cat_count as f64);
        let bar_w = (slot_w * 0.62).clamp(14.0, 68.0);
        for (ci, cat) in spec.categories.iter().enumerate() {
            let cx = pad_l + slot_w * (ci as f64 + 0.5);
            let x = cx - bar_w * 0.5;
            let mut acc_h = 0.0f64;
            let mut total: u64 = 0;

            for s in &spec.series {
                let v = s.values.get(ci).copied().unwrap_or(0);
                total = total.saturating_add(v);
                if v == 0 {
                    continue;
                }
                let seg_h = ((v as f64) / y_max) * plot_h;
                let y = pad_t + plot_h - acc_h - seg_h;
                acc_h += seg_h;
                let color = sanitize_hex_color(&s.color_hex);
                let _ = writeln!(
                    out,
                    "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{bar_w:.1}\" height=\"{seg_h:.1}\" fill=\"{color}\"/>"
                );
            }

            let label_y = (pad_t + plot_h - acc_h - 6.0).max(14.0);
            let _ = writeln!(
                out,
                "<text x=\"{cx:.1}\" y=\"{label_y:.1}\" text-anchor=\"middle\" fill=\"#0B1F3A\" font-size=\"11\" font-weight=\"700\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\">{total}</text>"
            );
            let _ = writeln!(
                out,
                "<text x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#0B1F3A\" font-size=\"11\" font-family=\"system-ui, sans-serif\">{}</text>",
                height - 20.0,
                html_escape(&truncate_svg_label(cat, 14))
            );
        }
    }

    out.push_str("</svg>\n");
}

fn render_bar_chart_section(out: &mut String, dom_id: &str, spec: &BarChartSpec) {
    let chart_id_attr = html_escape(&spec.id);
    let _ = writeln!(
        out,
        "<section id=\"{dom_id}\" class=\"ag-card ag-chart-card\" data-chart-kind=\"bar\" data-chart-id=\"{chart_id_attr}\">"
    );
    out.push_str("<div class=\"ag-card-head\">\n<div>\n");
    let _ = writeln!(out, "<h2 class=\"ag-card-title\">{}</h2>", html_escape(&spec.title));
    if !spec.subtitle.trim().is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"ag-card-sub\">{}</p>",
            html_escape(spec.subtitle.trim())
        );
    }
    out.push_str("</div>\n<div class=\"ag-card-tools ag-no-print\">\n");
    out.push_str("<div class=\"ag-seg\" role=\"group\" aria-label=\"Display mode\">");
    out.push_str("<button type=\"button\" class=\"ag-seg-btn is-active\" data-mode=\"counts\" aria-pressed=\"true\">Counts</button>");
    out.push_str("<button type=\"button\" class=\"ag-seg-btn\" data-mode=\"pct\" aria-pressed=\"false\">%</button>");
    out.push_str("</div>\n");
    out.push_str("<button type=\"button\" class=\"ag-btn ag-btn-sm\" data-export=\"csv\">CSV</button>\n");
    out.push_str("<button type=\"button\" class=\"ag-btn ag-btn-sm\" data-export=\"svg\">SVG</button>\n");
    out.push_str("</div>\n</div>\n");

    out.push_str("<div class=\"ag-chart-stage\">\n");
    render_initial_bar_svg(out, spec);
    out.push_str("</div>\n");

    if !spec.summary_note.trim().is_empty() {
        let _ = writeln!(
            out,
            "<div class=\"ag-note-bar\">{}</div>",
            html_escape(spec.summary_note.trim())
        );
    }
    if spec.filter_table_id.is_some() && spec.filter_column_index.is_some() {
        out.push_str("<p class=\"ag-chart-hint ag-no-print\">Tip: click any bar to cross-filter the linked table, or click it again to clear.</p>\n");
    }

    out.push_str("</section>\n");
}

fn render_initial_bar_svg(out: &mut String, spec: &BarChartSpec) {
    let width = 820.0f64;
    let height = 270.0f64;
    let pad_l = 58.0f64;
    let pad_r = 20.0f64;
    let pad_t = 26.0f64;
    let pad_b = 52.0f64;
    let plot_w = width - pad_l - pad_r;
    let plot_h = height - pad_t - pad_b;

    let max_val = spec.buckets.iter().map(|b| b.value).max().unwrap_or(1).max(1);
    let y_max = nice_ceil(max_val) as f64;

    let _ = writeln!(
        out,
        "<svg class=\"ag-svg-chart\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\" role=\"img\" aria-label=\"{}\">",
        html_escape(&spec.title)
    );
    let _ = writeln!(
        out,
        "<rect class=\"ag-svg-bg\" x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" rx=\"4\" fill=\"#FFFDF8\"/>"
    );

    for tick_idx in 0..=4 {
        let ratio = f64::from(tick_idx) / 4.0;
        let y = pad_t + plot_h * (1.0 - ratio);
        let val = (y_max * ratio).round() as u64;
        let _ = writeln!(
            out,
            "<line x1=\"{pad_l}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"#D6CEBC\" stroke-dasharray=\"3 3\"/>",
            width - pad_r
        );
        let _ = writeln!(
            out,
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#475A73\" font-size=\"11\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\">{val}</text>",
            pad_l - 8.0,
            y + 4.0
        );
    }

    let count = spec.buckets.len();
    if count > 0 {
        let slot_w = plot_w / (count as f64);
        let bar_w = (slot_w * 0.60).clamp(16.0, 72.0);
        for (idx, bucket) in spec.buckets.iter().enumerate() {
            let cx = pad_l + slot_w * (idx as f64 + 0.5);
            let x = cx - bar_w * 0.5;
            let bar_h = ((bucket.value as f64) / y_max) * plot_h;
            let y = pad_t + plot_h - bar_h;
            let color = sanitize_hex_color(&bucket.color_hex);
            let _ = writeln!(
                out,
                "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{bar_w:.1}\" height=\"{bar_h:.1}\" rx=\"2\" fill=\"{color}\"/>"
            );
            let label_y = (y - 6.0).max(14.0);
            let _ = writeln!(
                out,
                "<text x=\"{cx:.1}\" y=\"{label_y:.1}\" text-anchor=\"middle\" fill=\"#0B1F3A\" font-size=\"11\" font-weight=\"700\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\">{}</text>",
                bucket.value
            );
            let _ = writeln!(
                out,
                "<text x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#0B1F3A\" font-size=\"11\" font-family=\"system-ui, sans-serif\">{}</text>",
                height - 20.0,
                html_escape(&truncate_svg_label(&bucket.label, 14))
            );
        }
    }

    out.push_str("</svg>\n");
}

fn render_findings_section(
    out: &mut String,
    dom_id: &str,
    section_id: &str,
    title: &str,
    subtitle: &str,
    items: &[ReportFinding],
) {
    let id_attr = html_escape(section_id);
    let _ = writeln!(
        out,
        "<section id=\"{dom_id}\" class=\"ag-card ag-findings-card\" data-findings-id=\"{id_attr}\">"
    );
    out.push_str("<div class=\"ag-card-head\">\n<div>\n");
    let _ = writeln!(out, "<h2 class=\"ag-card-title\">{}</h2>", html_escape(title));
    if !subtitle.trim().is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"ag-card-sub\">{}</p>",
            html_escape(subtitle.trim())
        );
    }
    out.push_str("</div>\n<div class=\"ag-card-tools ag-no-print\">\n");
    let _ = writeln!(
        out,
        "<span class=\"ag-count-pill\" data-findings-count>{} items</span>",
        items.len()
    );
    out.push_str("<button type=\"button\" class=\"ag-btn ag-btn-sm\" data-export=\"csv\">CSV</button>\n");
    out.push_str("</div>\n</div>\n");

    // Severity filter pills
    let crit_count = items
        .iter()
        .filter(|f| normalize_severity(&f.severity) == "critical")
        .count();
    let warn_count = items
        .iter()
        .filter(|f| normalize_severity(&f.severity) == "warning")
        .count();
    let info_count = items
        .iter()
        .filter(|f| normalize_severity(&f.severity) == "info")
        .count();

    out.push_str("<div class=\"ag-filter-pills ag-no-print\" role=\"group\" aria-label=\"Filter findings by severity\">\n");
    let _ = writeln!(
        out,
        "<button type=\"button\" class=\"ag-pill is-active\" data-sev-filter=\"all\" aria-pressed=\"true\">All ({})</button>",
        items.len()
    );
    let _ = writeln!(
        out,
        "<button type=\"button\" class=\"ag-pill ag-sev-critical\" data-sev-filter=\"critical\" aria-pressed=\"false\">Critical ({crit_count})</button>"
    );
    let _ = writeln!(
        out,
        "<button type=\"button\" class=\"ag-pill ag-sev-warning\" data-sev-filter=\"warning\" aria-pressed=\"false\">Warning ({warn_count})</button>"
    );
    let _ = writeln!(
        out,
        "<button type=\"button\" class=\"ag-pill ag-sev-info\" data-sev-filter=\"info\" aria-pressed=\"false\">Info ({info_count})</button>"
    );
    out.push_str("</div>\n");

    out.push_str("<div class=\"ag-findings-list\">\n");
    if items.is_empty() {
        out.push_str("<p class=\"ag-empty\">No findings recorded for this section.</p>\n");
    } else {
        for item in items {
            let sev_norm = normalize_severity(&item.severity);
            let _ = write!(
                out,
                "<article class=\"ag-finding ag-sev-{sev_norm}\" data-severity=\"{sev_norm}\">\n<div class=\"ag-finding-top\">\n<div class=\"ag-finding-badges\">\n<span class=\"ag-sev-badge ag-sev-{sev_norm}\">{}</span>\n<span class=\"ag-cat-badge\">{}</span>\n</div>\n",
                html_escape(&item.severity),
                html_escape(&item.category)
            );
            if !item.affected.trim().is_empty() {
                let _ = writeln!(
                    out,
                    "<span class=\"ag-affected-badge\">{}</span>",
                    html_escape(item.affected.trim())
                );
            }
            out.push_str("</div>\n");
            let _ = writeln!(
                out,
                "<h3 class=\"ag-finding-title\">{}</h3>",
                html_escape(&item.title)
            );
            if !item.detail.trim().is_empty() {
                let _ = writeln!(
                    out,
                    "<p class=\"ag-finding-detail\">{}</p>",
                    html_escape(item.detail.trim())
                );
            }
            if !item.fix_hint.trim().is_empty() {
                let _ = writeln!(
                    out,
                    "<details class=\"ag-fix-details\"><summary>Fix hint</summary><div class=\"ag-fix-body\">{}</div></details>",
                    html_escape(item.fix_hint.trim())
                );
            }
            out.push_str("</article>\n");
        }
    }
    out.push_str("</div>\n</section>\n");
}

fn render_data_table_section(out: &mut String, dom_id: &str, spec: &ReportTableSpec) {
    let table_id_attr = html_escape(&spec.id);
    let _ = writeln!(
        out,
        "<section id=\"{dom_id}\" class=\"ag-card ag-table-card\" data-table-id=\"{table_id_attr}\">"
    );
    out.push_str("<div class=\"ag-card-head\">\n<div>\n");
    let _ = writeln!(out, "<h2 class=\"ag-card-title\">{}</h2>", html_escape(&spec.title));
    if !spec.subtitle.trim().is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"ag-card-sub\">{}</p>",
            html_escape(spec.subtitle.trim())
        );
    }
    out.push_str("</div>\n<div class=\"ag-card-tools ag-no-print\">\n");
    let total_rows = spec.rows.len();
    let shown_initial = if spec.initial_limit > 0 {
        total_rows.min(spec.initial_limit)
    } else {
        total_rows
    };
    let _ = writeln!(
        out,
        "<span class=\"ag-count-pill\" data-table-count>Showing {shown_initial} of {total_rows} rows</span>"
    );
    out.push_str("<button type=\"button\" class=\"ag-btn ag-btn-sm\" data-export=\"csv\">CSV</button>\n");
    out.push_str("</div>\n</div>\n");

    // Controls: live search + cross-filter indicator pill
    out.push_str("<div class=\"ag-table-controls ag-no-print\">\n");
    if spec.searchable {
        let _ = writeln!(
            out,
            "<input type=\"search\" class=\"ag-search\" data-table-search placeholder=\"Search {}...\" aria-label=\"Search {}\">",
            html_escape(&spec.title),
            html_escape(&spec.title)
        );
    }
    out.push_str("<div class=\"ag-active-filter\" data-active-filter hidden></div>\n");
    out.push_str("</div>\n");

    // Table markup (SSR initial rows)
    out.push_str("<div class=\"ag-table-wrap\">\n<table class=\"ag-table\">\n<thead>\n<tr>\n");
    let col_is_num: Vec<bool> = (0..spec.columns.len())
        .map(|col_idx| {
            let mut saw = false;
            for row in &spec.rows {
                if let Some(cell) = row.get(col_idx) {
                    if matches!(cell, CellValue::Empty) {
                        continue;
                    }
                    if !is_numeric_cell(cell) {
                        return false;
                    }
                    saw = true;
                }
            }
            saw
        })
        .collect();

    for (col_idx, col) in spec.columns.iter().enumerate() {
        let num_cls = if col_is_num.get(col_idx).copied().unwrap_or(false) {
            " ag-num"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "<th class=\"ag-th{num_cls}\" data-col-idx=\"{col_idx}\" tabindex=\"0\" role=\"button\" aria-sort=\"none\"><span>{}</span><span class=\"ag-sort-ind\" aria-hidden=\"true\"></span></th>",
            html_escape(col)
        );
    }
    out.push_str("</tr>\n</thead>\n<tbody>\n");

    if spec.rows.is_empty() {
        let span = spec.columns.len().max(1);
        let _ = writeln!(
            out,
            "<tr><td colspan=\"{span}\" class=\"ag-empty-cell\">No rows available.</td></tr>"
        );
    } else {
        for (row_idx, row) in spec.rows.iter().enumerate() {
            let collapsed = spec.initial_limit > 0 && row_idx >= spec.initial_limit;
            if collapsed {
                out.push_str("<tr data-collapsed-row hidden>");
            } else {
                out.push_str("<tr>");
            }
            for col_idx in 0..spec.columns.len() {
                let cell = row.get(col_idx).unwrap_or(&CellValue::Empty);
                let text = format_cell_display(cell);
                let num_cls = if is_numeric_cell(cell)
                    || col_is_num.get(col_idx).copied().unwrap_or(false)
                {
                    " class=\"ag-num\""
                } else {
                    ""
                };
                let _ = write!(out, "<td{num_cls}>{}</td>", html_escape(&text));
            }
            out.push_str("</tr>\n");
        }
    }

    out.push_str("</tbody>\n</table>\n</div>\n");

    if spec.initial_limit > 0 && total_rows > spec.initial_limit {
        let _ = writeln!(
            out,
            "<div class=\"ag-table-foot ag-no-print\"><button type=\"button\" class=\"ag-btn ag-btn-sm\" data-toggle-all>Show all {total_rows} rows</button></div>"
        );
    } else {
        out.push_str("<div class=\"ag-table-foot ag-no-print\" hidden><button type=\"button\" class=\"ag-btn ag-btn-sm\" data-toggle-all></button></div>\n");
    }

    out.push_str("</section>\n");
}

fn render_key_value_section(
    out: &mut String,
    dom_id: &str,
    title: &str,
    subtitle: &str,
    rows: &[(String, String, ReportTone)],
) {
    let _ = writeln!(out, "<section id=\"{dom_id}\" class=\"ag-card ag-kv-card\">");
    out.push_str("<div class=\"ag-card-head\">\n<div>\n");
    let _ = writeln!(out, "<h2 class=\"ag-card-title\">{}</h2>", html_escape(title));
    if !subtitle.trim().is_empty() {
        let _ = writeln!(
            out,
            "<p class=\"ag-card-sub\">{}</p>",
            html_escape(subtitle.trim())
        );
    }
    out.push_str("</div>\n</div>\n<dl class=\"ag-kv-grid\">\n");
    for (k, v, tone) in rows {
        let tone_cls = tone.css_token();
        let _ = write!(
            out,
            "<div class=\"ag-kv-row\">\n<dt class=\"ag-kv-key\"><span class=\"ag-tone-dot ag-tone-{tone_cls}\" aria-hidden=\"true\"></span>{}</dt>\n<dd class=\"ag-kv-val\">{}</dd>\n</div>\n",
            html_escape(k),
            html_escape(v)
        );
    }
    out.push_str("</dl>\n</section>\n");
}

fn render_footer(out: &mut String, opts: &ReportOptions) {
    if !opts.include_watermark {
        return;
    }
    out.push_str("<footer class=\"ag-footer\">\n<div class=\"ag-footer-inner\">\n");
    out.push_str(EMBLEM_SVG);
    out.push_str("<span>Generated with AnchorGenius Crawl · anchorgenius.com</span>");
    if !opts.generated_at_label.trim().is_empty() {
        let _ = write!(
            out,
            "<span class=\"ag-footer-sep\">·</span><span>{}</span>",
            html_escape(opts.generated_at_label.trim())
        );
    }
    out.push_str("\n</div>\n</footer>\n");
}

// ---------------------------------------------------------------------------
// Embedded JSON Payload for Vanilla JS Engine
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct EmbeddedPayload<'a> {
    title: &'a str,
    site_host: &'a str,
    run_label: &'a str,
    include_watermark: bool,
    sections: Vec<EmbeddedSection<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EmbeddedSection<'a> {
    KpiStrip {
        id: &'a str,
        title: &'a str,
        items: &'a [ReportKpi],
    },
    StackedBarChart {
        id: &'a str,
        title: &'a str,
        subtitle: &'a str,
        categories: &'a [String],
        series: Vec<EmbeddedStackedSeries<'a>>,
        filter_table_id: Option<&'a str>,
        filter_column_index: Option<usize>,
    },
    BarChart {
        id: &'a str,
        title: &'a str,
        subtitle: &'a str,
        unit: &'a str,
        summary_note: &'a str,
        buckets: Vec<EmbeddedBarBucket<'a>>,
        filter_table_id: Option<&'a str>,
        filter_column_index: Option<usize>,
    },
    Findings {
        id: &'a str,
        title: &'a str,
        subtitle: &'a str,
        items: &'a [ReportFinding],
    },
    DataTable {
        id: &'a str,
        title: &'a str,
        subtitle: &'a str,
        columns: &'a [String],
        rows: Vec<Vec<EmbeddedCell>>,
        searchable: bool,
        initial_limit: usize,
    },
    KeyValueCard {
        id: &'a str,
        title: &'a str,
        subtitle: &'a str,
        rows: Vec<(&'a str, &'a str, &'static str)>,
    },
}

#[derive(Serialize)]
struct EmbeddedStackedSeries<'a> {
    key: &'a str,
    label: &'a str,
    color_hex: String,
    values: &'a [u64],
}

#[derive(Serialize)]
struct EmbeddedBarBucket<'a> {
    label: &'a str,
    value: u64,
    color_hex: String,
    filter_value: Option<&'a str>,
}

#[derive(Serialize)]
struct EmbeddedCell {
    d: String,
    n: Option<f64>,
}

fn build_embedded_json(doc: &ReportDocument, opts: &ReportOptions) -> String {
    let sections = doc
        .sections
        .iter()
        .map(|sec| match sec {
            ReportSection::KpiStrip { id, title, items } => EmbeddedSection::KpiStrip {
                id,
                title,
                items,
            },
            ReportSection::StackedBarChart(spec) => EmbeddedSection::StackedBarChart {
                id: &spec.id,
                title: &spec.title,
                subtitle: &spec.subtitle,
                categories: &spec.categories,
                series: spec
                    .series
                    .iter()
                    .map(|s| EmbeddedStackedSeries {
                        key: &s.key,
                        label: &s.label,
                        color_hex: sanitize_hex_color(&s.color_hex),
                        values: &s.values,
                    })
                    .collect(),
                filter_table_id: spec.filter_table_id.as_deref(),
                filter_column_index: spec.filter_column_index,
            },
            ReportSection::BarChart(spec) => EmbeddedSection::BarChart {
                id: &spec.id,
                title: &spec.title,
                subtitle: &spec.subtitle,
                unit: &spec.unit,
                summary_note: &spec.summary_note,
                buckets: spec
                    .buckets
                    .iter()
                    .map(|b| EmbeddedBarBucket {
                        label: &b.label,
                        value: b.value,
                        color_hex: sanitize_hex_color(&b.color_hex),
                        filter_value: b.filter_value.as_deref(),
                    })
                    .collect(),
                filter_table_id: spec.filter_table_id.as_deref(),
                filter_column_index: spec.filter_column_index,
            },
            ReportSection::Findings {
                id,
                title,
                subtitle,
                items,
            } => EmbeddedSection::Findings {
                id,
                title,
                subtitle,
                items,
            },
            ReportSection::DataTable(spec) => EmbeddedSection::DataTable {
                id: &spec.id,
                title: &spec.title,
                subtitle: &spec.subtitle,
                columns: &spec.columns,
                rows: spec
                    .rows
                    .iter()
                    .map(|row| {
                        (0..spec.columns.len())
                            .map(|col_idx| {
                                let cell = row.get(col_idx).unwrap_or(&CellValue::Empty);
                                EmbeddedCell {
                                    d: format_cell_display(cell),
                                    n: cell_numeric_sort_key(cell),
                                }
                            })
                            .collect()
                    })
                    .collect(),
                searchable: spec.searchable,
                initial_limit: spec.initial_limit,
            },
            ReportSection::KeyValueCard {
                id,
                title,
                subtitle,
                rows,
            } => EmbeddedSection::KeyValueCard {
                id,
                title,
                subtitle,
                rows: rows
                    .iter()
                    .map(|(k, v, t)| (k.as_str(), v.as_str(), t.label()))
                    .collect(),
            },
        })
        .collect();

    let payload = EmbeddedPayload {
        title: &doc.title,
        site_host: &doc.site_host,
        run_label: &doc.run_label,
        include_watermark: opts.include_watermark,
        sections,
    };

    let raw = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    escape_json_for_script_tag(&raw)
}

fn cell_numeric_sort_key(cell: &CellValue) -> Option<f64> {
    match cell {
        CellValue::Int(n) => Some(*n as f64),
        CellValue::Float(v) | CellValue::Pct(v) if v.is_finite() => Some(*v),
        _ => None,
    }
}

/// Escape JSON so it can never close or break out of an inline `<script>` element
/// while remaining strictly valid RFC 8259 JSON.
fn escape_json_for_script_tag(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(ch),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Escaping and Sanitization Helpers
// ---------------------------------------------------------------------------

fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    push_html_escaped(&mut out, input);
    out
}

fn push_html_escaped(out: &mut String, input: &str) {
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

fn sanitize_hex_color(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix('#')
        && (hex.len() == 3 || hex.len() == 6)
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return trimmed.to_string();
    }
    FALLBACK_SERIES_COLOR.to_string()
}

fn section_dom_id(raw_id: &str, idx: usize) -> String {
    let mut slug = String::from("sec-");
    for ch in raw_id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            slug.push(ch.to_ascii_lowercase());
        } else if ch.is_whitespace() {
            slug.push('-');
        }
    }
    if slug.len() <= 4 {
        let _ = write!(slug, "{idx}");
    }
    slug
}

fn normalize_severity(raw: &str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("crit") || lower.contains("err") || lower.contains("high") || lower.contains("risk") {
        "critical"
    } else if lower.contains("warn") || lower.contains("caut") || lower.contains("med") {
        "warning"
    } else {
        "info"
    }
}

fn truncate_svg_label(raw: &str, max_chars: usize) -> String {
    let count = raw.chars().count();
    if count <= max_chars {
        return raw.to_string();
    }
    if max_chars <= 3 {
        return raw.chars().take(max_chars).collect();
    }
    let mut out: String = raw.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn nice_ceil(max_val: u64) -> u64 {
    if max_val <= 4 {
        return 4;
    }
    let f = max_val as f64;
    let exp = f.log10().floor();
    let base = 10.0f64.powf(exp);
    let norm = f / base;
    let nice = if norm <= 1.2 {
        1.2
    } else if norm <= 1.6 {
        1.6
    } else if norm <= 2.0 {
        2.0
    } else if norm <= 2.5 {
        2.5
    } else if norm <= 3.0 {
        3.0
    } else if norm <= 4.0 {
        4.0
    } else if norm <= 5.0 {
        5.0
    } else if norm <= 6.0 {
        6.0
    } else if norm <= 8.0 {
        8.0
    } else {
        10.0
    };
    (nice * base).ceil() as u64
}

// ---------------------------------------------------------------------------
// Inkwake CSS (Light: Nautical Parchment, Dark: Midnight Hull, Print-ready)
// ---------------------------------------------------------------------------

const REPORT_CSS: &str = r##"
:root,
html[data-theme="light"] {
  --bg: #F7F4EC;
  --surface: #FFFDF8;
  --surface-alt: #F1ECE0;
  --ink: #0B1F3A;
  --ink-muted: #475A73;
  --border: #D6CEBC;
  --border-strong: #0B1F3A;
  --navy: #0B1F3A;
  --navy-soft: #132E52;
  --gold: #E8B04B;
  --gold-soft: rgba(232, 176, 75, 0.18);
  --sea: #1F5E8C;
  --sea-soft: rgba(31, 94, 140, 0.12);
  --teal: #1B7A58;
  --teal-soft: rgba(27, 122, 88, 0.13);
  --coral: #C2412D;
  --coral-soft: rgba(194, 65, 45, 0.12);
  --shadow: 3px 3px 0 rgba(11, 31, 58, 0.11);
  --radius: 6px;
  --font-sans: 'Inter', 'Avenir Next', 'Segoe UI', -apple-system, BlinkMacSystemFont, sans-serif;
  --font-mono: 'JetBrains Mono', 'SFMono-Regular', ui-monospace, 'Cascadia Code', Menlo, Consolas, monospace;
}

html[data-theme="dark"] {
  --bg: #071324;
  --surface: #0D1E36;
  --surface-alt: #132948;
  --ink: #F2EEE4;
  --ink-muted: #9FB3CC;
  --border: #213B5E;
  --border-strong: #E8B04B;
  --navy: #08172C;
  --navy-soft: #122947;
  --gold: #E8B04B;
  --gold-soft: rgba(232, 176, 75, 0.18);
  --sea: #56ACE0;
  --sea-soft: rgba(86, 172, 224, 0.16);
  --teal: #38B287;
  --teal-soft: rgba(56, 178, 135, 0.18);
  --coral: #E66752;
  --coral-soft: rgba(230, 103, 82, 0.18);
  --shadow: 3px 3px 0 rgba(0, 0, 0, 0.42);
}

*, *::before, *::after { box-sizing: border-box; }
html { scroll-behavior: smooth; }
body {
  margin: 0;
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-sans);
  font-size: 14px;
  line-height: 1.5;
  -webkit-font-smoothing: antialiased;
}

/* Hero Banner */
.ag-hero {
  background: #0B1F3A;
  color: #F7F4EC;
  border-bottom: 3px solid #E8B04B;
}
.ag-hero-inner {
  max-width: 1180px;
  margin: 0 auto;
  padding: 22px 24px 28px;
}
.ag-hero-top {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 16px;
}
.ag-meta-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}
.ag-chip {
  display: inline-flex;
  align-items: center;
  padding: 3px 10px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 600;
  background: rgba(247, 244, 236, 0.11);
  color: #E2EAF4;
  border: 1px solid rgba(247, 244, 236, 0.18);
}
.ag-chip-scope {
  background: #E8B04B;
  color: #0B1F3A;
  border-color: #E8B04B;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  font-size: 11px;
}
.ag-chip-host {
  font-family: var(--font-mono);
  font-size: 12px;
}
.ag-brand-badge {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  padding: 4px 10px 4px 6px;
  border-radius: 6px;
  background: rgba(247, 244, 236, 0.09);
  border: 1px solid rgba(247, 244, 236, 0.18);
  font-size: 12px;
  font-weight: 600;
  color: #F7F4EC;
}
.ag-emblem { flex-shrink: 0; display: block; }
.ag-hero-grid {
  display: grid;
  grid-template-columns: 1fr auto;
  gap: 24px;
  align-items: center;
}
.ag-title {
  margin: 0 0 6px;
  font-size: 28px;
  line-height: 1.18;
  letter-spacing: -0.02em;
  color: #FFFDF8;
}
.ag-subtitle {
  margin: 0 0 16px;
  color: #C3D3E6;
  font-size: 15px;
  max-width: 72ch;
}
.ag-verdict {
  padding: 12px 16px;
  border-radius: var(--radius);
  background: rgba(255, 253, 248, 0.07);
  border: 1px solid rgba(247, 244, 236, 0.16);
  border-left: 4px solid #7FA8C9;
}
.ag-verdict.ag-tone-healthy { border-left-color: #38B287; }
.ag-verdict.ag-tone-caution { border-left-color: #E8B04B; }
.ag-verdict.ag-tone-at-risk { border-left-color: #E66752; }
.ag-verdict-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  font-size: 15px;
  color: #FFFDF8;
}
.ag-tone-pill {
  display: inline-flex;
  align-items: center;
  padding: 2px 8px;
  border-radius: 4px;
  font-size: 11px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  background: rgba(127, 168, 201, 0.25);
  color: #E8F1FA;
}
.ag-tone-pill.ag-tone-healthy { background: #1B7A58; color: #FFFDF8; }
.ag-tone-pill.ag-tone-caution { background: #E8B04B; color: #0B1F3A; }
.ag-tone-pill.ag-tone-at-risk { background: #C2412D; color: #FFFDF8; }
.ag-verdict-detail {
  margin: 6px 0 0;
  color: #D2DFEE;
  font-size: 13.5px;
}
.ag-score-card {
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 12px 18px;
  border-radius: var(--radius);
  background: rgba(255, 253, 248, 0.06);
  border: 1px solid rgba(247, 244, 236, 0.16);
}
.ag-score-label {
  margin-top: 4px;
  font-size: 11px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.06em;
  color: #C3D3E6;
}

/* Sticky Toolbar */
.ag-toolbar {
  position: sticky;
  top: 0;
  z-index: 30;
  background: var(--surface);
  border-bottom: 1px solid var(--border);
}
.ag-toolbar-inner {
  max-width: 1180px;
  margin: 0 auto;
  padding: 10px 24px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}
.ag-jump-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.ag-jump-pill {
  display: inline-flex;
  align-items: center;
  padding: 4px 10px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--bg);
  color: var(--ink);
  text-decoration: none;
  font-size: 12px;
  font-weight: 600;
  transition: border-color 0.12s ease, background 0.12s ease;
}
.ag-jump-pill:hover {
  border-color: var(--sea);
  background: var(--sea-soft);
}
.ag-toolbar-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

/* Buttons */
.ag-btn {
  appearance: none;
  border: 1px solid var(--border);
  background: var(--surface-alt);
  color: var(--ink);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 600;
  padding: 6px 11px;
  border-radius: 5px;
  cursor: pointer;
  line-height: 1.2;
}
.ag-btn:hover { border-color: var(--sea); background: var(--sea-soft); }
.ag-btn-primary {
  background: #0B1F3A;
  color: #FFFDF8;
  border-color: #0B1F3A;
}
html[data-theme="dark"] .ag-btn-primary {
  background: #E8B04B;
  color: #0B1F3A;
  border-color: #E8B04B;
}
.ag-btn-primary:hover { opacity: 0.92; }
.ag-btn-sm { padding: 4px 9px; font-size: 11.5px; }

/* Main Layout & Cards */
.ag-main {
  max-width: 1180px;
  margin: 0 auto;
  padding: 24px 24px 40px;
  display: flex;
  flex-direction: column;
  gap: 22px;
}
.ag-section { scroll-margin-top: 68px; }
.ag-strip-heading {
  margin: 0 0 12px;
  font-size: 14px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.06em;
  color: var(--ink-muted);
}
.ag-card {
  scroll-margin-top: 68px;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  box-shadow: var(--shadow);
  padding: 18px 20px;
}
.ag-card-head {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 14px;
}
.ag-card-title {
  margin: 0;
  font-size: 18px;
  line-height: 1.25;
  color: var(--ink);
}
.ag-card-sub {
  margin: 3px 0 0;
  font-size: 13px;
  color: var(--ink-muted);
}
.ag-card-tools {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}

/* Segmented Toggle */
.ag-seg {
  display: inline-flex;
  border: 1px solid var(--border);
  border-radius: 5px;
  overflow: hidden;
  background: var(--bg);
}
.ag-seg-btn {
  appearance: none;
  border: 0;
  background: transparent;
  color: var(--ink-muted);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: 700;
  padding: 4px 10px;
  cursor: pointer;
}
.ag-seg-btn.is-active {
  background: #0B1F3A;
  color: #FFFDF8;
}
html[data-theme="dark"] .ag-seg-btn.is-active {
  background: #E8B04B;
  color: #0B1F3A;
}

/* KPI Strip */
.ag-kpi-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
  gap: 14px;
}
.ag-kpi {
  background: var(--surface);
  border: 1px solid var(--border);
  border-top: 3px solid var(--sea);
  border-radius: var(--radius);
  box-shadow: var(--shadow);
  padding: 14px 16px;
}
.ag-kpi.ag-tone-healthy { border-top-color: var(--teal); }
.ag-kpi.ag-tone-caution { border-top-color: var(--gold); }
.ag-kpi.ag-tone-at-risk { border-top-color: var(--coral); }
.ag-kpi-label {
  font-size: 12px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--ink-muted);
}
.ag-kpi-value {
  margin: 6px 0 4px;
  font-size: 26px;
  font-weight: 800;
  line-height: 1.1;
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  color: var(--ink);
}
.ag-kpi-detail {
  font-size: 12.5px;
  color: var(--ink-muted);
}

/* Charts & Legend */
.ag-legend {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 12px;
}
.ag-legend-pill {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 4px 10px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  transition: opacity 0.14s ease, border-color 0.14s ease;
}
.ag-legend-pill:hover { border-color: var(--sea); }
.ag-legend-pill[aria-pressed="false"] {
  opacity: 0.42;
  text-decoration: line-through;
}
.ag-swatch {
  width: 10px;
  height: 10px;
  border-radius: 2px;
  flex-shrink: 0;
}
.ag-legend-num {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  font-size: 11px;
  color: var(--ink-muted);
}
.ag-chart-stage {
  width: 100%;
  overflow-x: auto;
}
.ag-svg-chart {
  display: block;
  width: 100%;
  height: auto;
  max-height: 360px;
}
.ag-bar-hit { cursor: pointer; }
.ag-note-bar {
  margin-top: 10px;
  padding: 9px 12px;
  border-radius: 5px;
  background: var(--surface-alt);
  border-left: 3px solid var(--gold);
  font-size: 13px;
  color: var(--ink);
}
.ag-chart-hint {
  margin: 8px 0 0;
  font-size: 12px;
  color: var(--ink-muted);
}

/* Findings */
.ag-filter-pills {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 14px;
}
.ag-pill {
  appearance: none;
  border: 1px solid var(--border);
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 600;
  padding: 4px 11px;
  border-radius: 999px;
  cursor: pointer;
}
.ag-pill.is-active {
  background: #0B1F3A;
  color: #FFFDF8;
  border-color: #0B1F3A;
}
html[data-theme="dark"] .ag-pill.is-active {
  background: #E8B04B;
  color: #0B1F3A;
  border-color: #E8B04B;
}
.ag-findings-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.ag-finding {
  border: 1px solid var(--border);
  border-left: 4px solid var(--sea);
  border-radius: 5px;
  padding: 12px 14px;
  background: var(--bg);
}
.ag-finding.ag-sev-critical { border-left-color: var(--coral); }
.ag-finding.ag-sev-warning { border-left-color: var(--gold); }
.ag-finding.ag-sev-info { border-left-color: var(--sea); }
.ag-finding-top {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 6px;
}
.ag-finding-badges {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
}
.ag-sev-badge {
  display: inline-block;
  padding: 2px 8px;
  border-radius: 4px;
  font-size: 11px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  background: var(--sea-soft);
  color: var(--sea);
}
.ag-sev-badge.ag-sev-critical { background: var(--coral-soft); color: var(--coral); }
.ag-sev-badge.ag-sev-warning { background: var(--gold-soft); color: #9A6608; }
html[data-theme="dark"] .ag-sev-badge.ag-sev-warning { color: #F5CA76; }
.ag-cat-badge,
.ag-affected-badge,
.ag-count-pill {
  display: inline-flex;
  align-items: center;
  padding: 2px 8px;
  border-radius: 4px;
  font-size: 11.5px;
  font-weight: 600;
  background: var(--surface-alt);
  color: var(--ink-muted);
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
}
.ag-finding-title {
  margin: 0 0 4px;
  font-size: 15px;
  color: var(--ink);
}
.ag-finding-detail {
  margin: 0 0 8px;
  font-size: 13.5px;
  color: var(--ink-muted);
}
.ag-fix-details summary {
  cursor: pointer;
  font-size: 12.5px;
  font-weight: 700;
  color: var(--sea);
  user-select: none;
}
.ag-fix-body {
  margin-top: 6px;
  padding: 8px 10px;
  border-radius: 4px;
  background: var(--surface);
  border: 1px solid var(--border);
  font-size: 13px;
  color: var(--ink);
}

/* Data Tables */
.ag-table-controls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  margin-bottom: 12px;
}
.ag-search {
  flex: 1 1 240px;
  max-width: 360px;
  padding: 7px 11px;
  border-radius: 5px;
  border: 1px solid var(--border);
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-sans);
  font-size: 13px;
}
.ag-search:focus { outline: 2px solid var(--sea); outline-offset: 1px; }
.ag-active-filter {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  padding: 4px 10px;
  border-radius: 999px;
  background: var(--gold-soft);
  border: 1px solid var(--gold);
  font-size: 12px;
  font-weight: 700;
  color: var(--ink);
}
.ag-clear-filter {
  appearance: none;
  border: 0;
  background: #0B1F3A;
  color: #FFFDF8;
  border-radius: 999px;
  padding: 2px 8px;
  font-size: 11px;
  font-weight: 700;
  cursor: pointer;
}
.ag-table-wrap {
  width: 100%;
  overflow-x: auto;
  border: 1px solid var(--border);
  border-radius: 5px;
}
.ag-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;
}
.ag-table thead th {
  position: sticky;
  top: 0;
  background: #0B1F3A;
  color: #F7F4EC;
  text-align: left;
  padding: 9px 12px;
  font-size: 12px;
  font-weight: 700;
  border-bottom: 2px solid #E8B04B;
  cursor: pointer;
  user-select: none;
  white-space: nowrap;
}
.ag-table thead th:hover { background: #132E52; }
.ag-sort-ind {
  display: inline-block;
  margin-left: 5px;
  font-size: 10px;
  opacity: 0.72;
}
.ag-table tbody td {
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
  vertical-align: top;
  word-break: break-word;
}
.ag-table tbody tr:nth-child(even) { background: var(--surface-alt); }
.ag-table tbody tr:last-child td { border-bottom: 0; }
.ag-num {
  text-align: right !important;
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.ag-empty,
.ag-empty-cell {
  color: var(--ink-muted);
  text-align: center;
  padding: 18px 12px;
}
.ag-table-foot {
  margin-top: 10px;
  display: flex;
  justify-content: flex-end;
}

/* KeyValue Card */
.ag-kv-grid {
  margin: 0;
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
  gap: 10px 18px;
}
.ag-kv-row {
  padding: 9px 12px;
  border-radius: 5px;
  background: var(--bg);
  border: 1px solid var(--border);
}
.ag-kv-key {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: 11.5px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--ink-muted);
}
.ag-kv-val {
  margin: 4px 0 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--ink);
  word-break: break-word;
}
.ag-tone-dot {
  width: 8px;
  height: 8px;
  border-radius: 999px;
  background: var(--sea);
  flex-shrink: 0;
}
.ag-tone-dot.ag-tone-healthy { background: var(--teal); }
.ag-tone-dot.ag-tone-caution { background: var(--gold); }
.ag-tone-dot.ag-tone-at-risk { background: var(--coral); }

/* Floating Tooltip */
.ag-tooltip {
  position: fixed;
  z-index: 60;
  pointer-events: none;
  max-width: 280px;
  padding: 10px 12px;
  border-radius: 6px;
  background: #0B1F3A;
  color: #F7F4EC;
  border: 1px solid #E8B04B;
  box-shadow: 0 8px 20px rgba(0, 0, 0, 0.25);
  font-size: 12px;
  line-height: 1.45;
}
.ag-tt-title {
  font-weight: 700;
  margin-bottom: 5px;
  color: #FFFDF8;
  border-bottom: 1px solid rgba(247, 244, 236, 0.16);
  padding-bottom: 4px;
}
.ag-tt-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-top: 3px;
}
.ag-tt-label {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.ag-tt-num {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  font-weight: 600;
}

/* Footer */
.ag-footer {
  border-top: 1px solid var(--border);
  background: var(--surface);
  padding: 14px 24px;
}
.ag-footer-inner {
  max-width: 1180px;
  margin: 0 auto;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: center;
  gap: 8px;
  font-size: 12px;
  color: var(--ink-muted);
}
.ag-footer-sep { opacity: 0.5; }

@media (max-width: 720px) {
  .ag-hero-grid { grid-template-columns: 1fr; }
  .ag-score-card { flex-direction: row; gap: 14px; justify-content: center; }
  .ag-main { padding: 16px; }
  .ag-card { padding: 14px; }
}

@media print {
  @page { margin: 12mm; }
  :root,
  html[data-theme="dark"],
  html[data-theme="light"] {
    --bg: #FFFFFF;
    --surface: #FFFFFF;
    --surface-alt: #F6F4EE;
    --ink: #0B1F3A;
    --ink-muted: #475A73;
    --border: #CFC8B8;
    --shadow: none;
  }
  body {
    background: #FFFFFF !important;
    color: #0B1F3A !important;
    font-size: 12px;
    -webkit-print-color-adjust: exact;
    print-color-adjust: exact;
  }
  .ag-no-print,
  .ag-toolbar,
  .ag-tooltip { display: none !important; }
  .ag-main { padding: 14px 0 24px; gap: 14px; }
  .ag-card,
  .ag-kpi,
  .ag-finding,
  .ag-kv-row {
    box-shadow: none !important;
    break-inside: avoid;
    page-break-inside: avoid;
  }
  .ag-table-wrap { overflow: visible; }
  .ag-table tbody tr[data-collapsed-row] { display: table-row !important; }
  .ag-footer {
    border-top: 1px solid #CFC8B8;
    background: #FFFFFF !important;
    padding: 8px 0 0;
    margin-top: 14px;
  }
}
"##;

// ---------------------------------------------------------------------------
// Interactive Vanilla JS Engine (Zero Frameworks, Zero External Requests)
// ---------------------------------------------------------------------------

const REPORT_JS: &str = r##"(function () {
  'use strict';

  var dataEl = document.getElementById('ag-report-data');
  if (!dataEl) return;
  var report;
  try {
    report = JSON.parse(dataEl.textContent || '{}');
  } catch (err) {
    if (typeof console !== 'undefined' && typeof console.error === 'function') {
      console.error('Failed to parse embedded report payload:', err);
    }
    return;
  }

  var tooltip = document.getElementById('ag-tooltip');
  var sections = Array.isArray(report.sections) ? report.sections : [];
  var chartControllers = [];
  var tableControllers = {};
  var activeFilters = {};

  function cssEsc(v) {
    if (typeof CSS !== 'undefined' && typeof CSS.escape === 'function') {
      return CSS.escape(String(v));
    }
    return String(v).replace(/["\\]/g, '\\$&');
  }

  function svgEl(tag, attrs) {
    var el = document.createElementNS('http://www.w3.org/2000/svg', tag);
    if (attrs) {
      Object.keys(attrs).forEach(function (k) {
        el.setAttribute(k, String(attrs[k]));
      });
    }
    return el;
  }

  function themePalette() {
    var dark = document.documentElement.getAttribute('data-theme') === 'dark';
    return dark
      ? { bg: '#0D1E36', grid: '#213B5E', ink: '#F2EEE4', muted: '#9FB3CC', ring: '#E8B04B' }
      : { bg: '#FFFDF8', grid: '#D6CEBC', ink: '#0B1F3A', muted: '#475A73', ring: '#0B1F3A' };
  }

  function niceCeil(maxVal) {
    if (maxVal <= 4) return 4;
    var exp = Math.floor(Math.log10(maxVal));
    var base = Math.pow(10, exp);
    var norm = maxVal / base;
    var nice = norm <= 1.2 ? 1.2
      : norm <= 1.6 ? 1.6
      : norm <= 2.0 ? 2.0
      : norm <= 2.5 ? 2.5
      : norm <= 3.0 ? 3.0
      : norm <= 4.0 ? 4.0
      : norm <= 5.0 ? 5.0
      : norm <= 6.0 ? 6.0
      : norm <= 8.0 ? 8.0 : 10.0;
    return Math.ceil(nice * base);
  }

  function fmtInt(n) {
    return Number(n || 0).toLocaleString('en-US');
  }

  function fmtPct(v) {
    return Number(v || 0).toFixed(1) + '%';
  }

  function truncLabel(s, maxLen) {
    var str = String(s || '');
    return str.length <= maxLen ? str : str.slice(0, maxLen - 1) + '\u2026';
  }

  function slugify(s) {
    var cleaned = String(s || 'export').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
    return cleaned || 'export';
  }

  function csvField(val) {
    if (typeof val === 'number' && Number.isFinite(val)) {
      return String(val);
    }
    var str = String(val == null ? '' : val);
    var neutralize = /^\s*[=+\-@\t\r]/.test(str);
    if (neutralize) {
      str = "'" + str;
    }
    if (neutralize || /[",\r\n]/.test(str)) {
      return '"' + str.replace(/"/g, '""') + '"';
    }
    return str;
  }

  function tableCellCsvValue(cell) {
    if (!cell) return '';
    if (typeof cell.n === 'number' && Number.isFinite(cell.n) && String(cell.d).slice(-1) !== '%') {
      return cell.n;
    }
    return cell.d;
  }

  function toCsv(columns, rows) {
    var lines = [];
    if (columns && columns.length) {
      lines.push(columns.map(csvField).join(','));
    }
    rows.forEach(function (r) {
      lines.push(r.map(csvField).join(','));
    });
    return lines.join('\n') + '\n';
  }

  function downloadBlob(filename, content, mimeType) {
    var blob = new Blob([content], { type: mimeType });
    var url = URL.createObjectURL(blob);
    var a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    setTimeout(function () { URL.revokeObjectURL(url); }, 1000);
  }

  function showTooltip(evt, title, rows) {
    if (!tooltip) return;
    tooltip.textContent = '';
    var head = document.createElement('div');
    head.className = 'ag-tt-title';
    head.textContent = title;
    tooltip.appendChild(head);
    rows.forEach(function (r) {
      var line = document.createElement('div');
      line.className = 'ag-tt-row';
      var left = document.createElement('span');
      left.className = 'ag-tt-label';
      if (r.color) {
        var dot = document.createElement('span');
        dot.className = 'ag-swatch';
        dot.style.background = r.color;
        left.appendChild(dot);
      }
      var lbl = document.createElement('span');
      lbl.textContent = r.label;
      left.appendChild(lbl);
      var right = document.createElement('span');
      right.className = 'ag-tt-num';
      right.textContent = r.value;
      line.appendChild(left);
      line.appendChild(right);
      tooltip.appendChild(line);
    });
    tooltip.hidden = false;
    moveTooltip(evt);
  }

  function moveTooltip(evt) {
    if (!tooltip || tooltip.hidden) return;
    var pad = 14;
    var w = tooltip.offsetWidth || 220;
    var h = tooltip.offsetHeight || 80;
    var x = evt.clientX + pad;
    var y = evt.clientY + pad;
    if (x + w > window.innerWidth - 10) x = Math.max(10, evt.clientX - w - pad);
    if (y + h > window.innerHeight - 10) y = Math.max(10, evt.clientY - h - pad);
    tooltip.style.left = x + 'px';
    tooltip.style.top = y + 'px';
  }

  function hideTooltip() {
    if (tooltip) tooltip.hidden = true;
  }

  function setTableFilter(tableId, filterSpec) {
    if (!tableId) return;
    var current = activeFilters[tableId];
    if (
      filterSpec &&
      current &&
      current.sourceChartId === filterSpec.sourceChartId &&
      current.value === filterSpec.value &&
      current.colIndex === filterSpec.colIndex
    ) {
      delete activeFilters[tableId];
    } else if (filterSpec) {
      activeFilters[tableId] = filterSpec;
    } else {
      delete activeFilters[tableId];
    }
    if (tableControllers[tableId]) {
      tableControllers[tableId].render();
    }
    chartControllers.forEach(function (ctrl) { ctrl.render(); });
  }

  function initStackedBar(spec) {
    var card = document.querySelector('[data-chart-kind="stacked"][data-chart-id="' + cssEsc(spec.id) + '"]');
    if (!card) return;
    var stage = card.querySelector('.ag-chart-stage');
    var mode = 'counts';
    var hiddenKeys = {};

    function getActiveValue() {
      if (!spec.filter_table_id) return null;
      var f = activeFilters[spec.filter_table_id];
      return f && f.sourceChartId === spec.id ? f.value : null;
    }

    function visibleSeries() {
      return spec.series.filter(function (s) { return !hiddenKeys[s.key]; });
    }

    function render() {
      var pal = themePalette();
      var vis = visibleSeries();
      var cats = spec.categories || [];
      var width = 820;
      var height = 296;
      var padL = 58;
      var padR = 20;
      var padT = 26;
      var padB = 56;
      var plotW = width - padL - padR;
      var plotH = height - padT - padB;
      var activeVal = getActiveValue();

      var catTotals = cats.map(function (_c, ci) {
        return vis.reduce(function (acc, s) { return acc + Number((s.values && s.values[ci]) || 0); }, 0);
      });
      var maxTotal = catTotals.reduce(function (a, b) { return Math.max(a, b); }, 0);
      var yMax = mode === 'pct' ? 100 : niceCeil(Math.max(maxTotal, 1));

      var svg = svgEl('svg', {
        'class': 'ag-svg-chart',
        xmlns: 'http://www.w3.org/2000/svg',
        viewBox: '0 0 ' + width + ' ' + height,
        role: 'img',
        'aria-label': spec.title
      });
      svg.appendChild(svgEl('rect', { x: 0, y: 0, width: width, height: height, rx: 4, fill: pal.bg }));

      for (var t = 0; t <= 4; t++) {
        var ratio = t / 4;
        var y = padT + plotH * (1 - ratio);
        svg.appendChild(svgEl('line', {
          x1: padL, y1: y.toFixed(1), x2: (width - padR).toFixed(1), y2: y.toFixed(1),
          stroke: pal.grid, 'stroke-dasharray': '3 3'
        }));
        var tickTxt = svgEl('text', {
          x: (padL - 8).toFixed(1), y: (y + 4).toFixed(1),
          'text-anchor': 'end', fill: pal.muted, 'font-size': '11',
          'font-family': 'ui-monospace, SFMono-Regular, Menlo, monospace'
        });
        tickTxt.textContent = mode === 'pct' ? Math.round(ratio * 100) + '%' : fmtInt(Math.round(yMax * ratio));
        svg.appendChild(tickTxt);
      }

      if (cats.length > 0) {
        var slotW = plotW / cats.length;
        var barW = Math.max(14, Math.min(68, slotW * 0.62));
        var labelCap = cats.length > 10 ? 9 : 14;

        cats.forEach(function (cat, ci) {
          var cx = padL + slotW * (ci + 0.5);
          var x = cx - barW / 2;
          var total = catTotals[ci];
          var accH = 0;
          var isSelected = activeVal !== null && activeVal === cat;
          var isDimmed = activeVal !== null && activeVal !== cat;

          var grp = svgEl('g', {
            'class': 'ag-bar-hit',
            opacity: isDimmed ? '0.42' : '1'
          });

          vis.forEach(function (s) {
            var v = Number((s.values && s.values[ci]) || 0);
            if (v <= 0) return;
            var metric = mode === 'pct' ? (total > 0 ? (v / total) * 100 : 0) : v;
            var segH = (metric / yMax) * plotH;
            var y = padT + plotH - accH - segH;
            accH += segH;
            grp.appendChild(svgEl('rect', {
              x: x.toFixed(1), y: y.toFixed(1), width: barW.toFixed(1), height: segH.toFixed(1),
              fill: s.color_hex
            }));
          });

          if (isSelected && accH > 0) {
            grp.appendChild(svgEl('rect', {
              x: (x - 2.5).toFixed(1),
              y: (padT + plotH - accH - 2.5).toFixed(1),
              width: (barW + 5).toFixed(1),
              height: (accH + 5).toFixed(1),
              rx: 3,
              fill: 'none',
              stroke: pal.ring,
              'stroke-width': '2.5'
            }));
          }

          var hit = svgEl('rect', {
            x: (padL + slotW * ci).toFixed(1),
            y: padT,
            width: slotW.toFixed(1),
            height: plotH + 28,
            fill: 'transparent'
          });
          grp.appendChild(hit);

          var valLabel = svgEl('text', {
            x: cx.toFixed(1),
            y: Math.max(14, padT + plotH - accH - 6).toFixed(1),
            'text-anchor': 'middle',
            fill: pal.ink,
            'font-size': '11',
            'font-weight': '700',
            'font-family': 'ui-monospace, SFMono-Regular, Menlo, monospace'
          });
          valLabel.textContent = mode === 'pct' ? (total > 0 ? '100%' : '0%') : fmtInt(total);
          grp.appendChild(valLabel);

          var catTxt = svgEl('text', {
            x: cx.toFixed(1),
            y: (height - 20).toFixed(1),
            'text-anchor': 'middle',
            fill: pal.ink,
            'font-size': '11',
            'font-weight': isSelected ? '700' : '500',
            'font-family': 'system-ui, sans-serif'
          });
          catTxt.textContent = truncLabel(cat, labelCap);
          grp.appendChild(catTxt);

          grp.addEventListener('mouseenter', function (evt) {
            var rows = [{ label: 'Total', value: fmtInt(total) }];
            vis.forEach(function (s) {
              var v = Number((s.values && s.values[ci]) || 0);
              var pct = total > 0 ? (v / total) * 100 : 0;
              rows.push({
                color: s.color_hex,
                label: s.label,
                value: fmtInt(v) + ' (' + fmtPct(pct) + ')'
              });
            });
            showTooltip(evt, cat, rows);
          });
          grp.addEventListener('mousemove', moveTooltip);
          grp.addEventListener('mouseleave', hideTooltip);

          if (spec.filter_table_id && spec.filter_column_index != null) {
            grp.addEventListener('click', function () {
              setTableFilter(spec.filter_table_id, {
                sourceChartId: spec.id,
                colIndex: spec.filter_column_index,
                value: cat
              });
            });
          }

          svg.appendChild(grp);
        });
      }

      stage.textContent = '';
      stage.appendChild(svg);
    }

    card.querySelectorAll('.ag-seg-btn').forEach(function (btn) {
      btn.addEventListener('click', function () {
        mode = btn.getAttribute('data-mode') || 'counts';
        card.querySelectorAll('.ag-seg-btn').forEach(function (other) {
          var active = other === btn;
          other.classList.toggle('is-active', active);
          other.setAttribute('aria-pressed', active ? 'true' : 'false');
        });
        render();
      });
    });

    card.querySelectorAll('.ag-legend-pill').forEach(function (pill) {
      pill.addEventListener('click', function () {
        var key = pill.getAttribute('data-series-key');
        if (!key) return;
        if (hiddenKeys[key]) {
          delete hiddenKeys[key];
          pill.setAttribute('aria-pressed', 'true');
        } else {
          hiddenKeys[key] = true;
          pill.setAttribute('aria-pressed', 'false');
        }
        render();
      });
    });

    var csvBtn = card.querySelector('[data-export="csv"]');
    if (csvBtn) {
      csvBtn.addEventListener('click', function () {
        var vis = visibleSeries();
        var cols = ['Category'].concat(vis.map(function (s) {
          return mode === 'pct' ? s.label + ' (%)' : s.label;
        })).concat(['Total']);
        var rows = (spec.categories || []).map(function (cat, ci) {
          var total = vis.reduce(function (acc, s) { return acc + Number((s.values && s.values[ci]) || 0); }, 0);
          var vals = vis.map(function (s) {
            var v = Number((s.values && s.values[ci]) || 0);
            if (mode === 'pct') return total > 0 ? fmtPct((v / total) * 100) : '0.0%';
            return v;
          });
          return [cat].concat(vals).concat([total]);
        });
        downloadBlob(slugify(spec.title) + '.csv', toCsv(cols, rows), 'text/csv;charset=utf-8');
      });
    }

    var svgBtn = card.querySelector('[data-export="svg"]');
    if (svgBtn) {
      svgBtn.addEventListener('click', function () {
        var svg = stage.querySelector('svg');
        if (!svg) return;
        var serializer = new XMLSerializer();
        var xml = '<?xml version="1.0" encoding="UTF-8"?>\n' + serializer.serializeToString(svg);
        downloadBlob(slugify(spec.title) + '.svg', xml, 'image/svg+xml;charset=utf-8');
      });
    }

    var ctrl = { render: render };
    chartControllers.push(ctrl);
    render();
  }

  function initBarChart(spec) {
    var card = document.querySelector('[data-chart-kind="bar"][data-chart-id="' + cssEsc(spec.id) + '"]');
    if (!card) return;
    var stage = card.querySelector('.ag-chart-stage');
    var mode = 'counts';

    function getActiveValue() {
      if (!spec.filter_table_id) return null;
      var f = activeFilters[spec.filter_table_id];
      return f && f.sourceChartId === spec.id ? f.value : null;
    }

    function render() {
      var pal = themePalette();
      var buckets = spec.buckets || [];
      var width = 820;
      var height = 276;
      var padL = 58;
      var padR = 20;
      var padT = 26;
      var padB = 54;
      var plotW = width - padL - padR;
      var plotH = height - padT - padB;
      var activeVal = getActiveValue();

      var sumTotal = buckets.reduce(function (acc, b) { return acc + Number(b.value || 0); }, 0);
      var maxVal = buckets.reduce(function (acc, b) { return Math.max(acc, Number(b.value || 0)); }, 0);
      var maxPct = sumTotal > 0 ? (maxVal / sumTotal) * 100 : 100;
      var yMax = mode === 'pct' ? niceCeil(Math.max(Math.ceil(maxPct), 10)) : niceCeil(Math.max(maxVal, 1));
      if (mode === 'pct' && yMax > 100) yMax = 100;

      var svg = svgEl('svg', {
        'class': 'ag-svg-chart',
        xmlns: 'http://www.w3.org/2000/svg',
        viewBox: '0 0 ' + width + ' ' + height,
        role: 'img',
        'aria-label': spec.title
      });
      svg.appendChild(svgEl('rect', { x: 0, y: 0, width: width, height: height, rx: 4, fill: pal.bg }));

      for (var t = 0; t <= 4; t++) {
        var ratio = t / 4;
        var y = padT + plotH * (1 - ratio);
        svg.appendChild(svgEl('line', {
          x1: padL, y1: y.toFixed(1), x2: (width - padR).toFixed(1), y2: y.toFixed(1),
          stroke: pal.grid, 'stroke-dasharray': '3 3'
        }));
        var tickTxt = svgEl('text', {
          x: (padL - 8).toFixed(1), y: (y + 4).toFixed(1),
          'text-anchor': 'end', fill: pal.muted, 'font-size': '11',
          'font-family': 'ui-monospace, SFMono-Regular, Menlo, monospace'
        });
        tickTxt.textContent = mode === 'pct' ? Math.round(yMax * ratio) + '%' : fmtInt(Math.round(yMax * ratio));
        svg.appendChild(tickTxt);
      }

      if (buckets.length > 0) {
        var slotW = plotW / buckets.length;
        var barW = Math.max(16, Math.min(72, slotW * 0.60));
        var labelCap = buckets.length > 10 ? 9 : 14;

        buckets.forEach(function (bucket, idx) {
          var cx = padL + slotW * (idx + 0.5);
          var x = cx - barW / 2;
          var val = Number(bucket.value || 0);
          var share = sumTotal > 0 ? (val / sumTotal) * 100 : 0;
          var metric = mode === 'pct' ? share : val;
          var barH = (metric / yMax) * plotH;
          var y = padT + plotH - barH;
          var filterVal = bucket.filter_value || bucket.label;
          var isSelected = activeVal !== null && activeVal === filterVal;
          var isDimmed = activeVal !== null && activeVal !== filterVal;

          var grp = svgEl('g', {
            'class': 'ag-bar-hit',
            opacity: isDimmed ? '0.42' : '1'
          });

          grp.appendChild(svgEl('rect', {
            x: x.toFixed(1),
            y: y.toFixed(1),
            width: barW.toFixed(1),
            height: barH.toFixed(1),
            rx: 2,
            fill: bucket.color_hex
          }));

          if (isSelected) {
            grp.appendChild(svgEl('rect', {
              x: (x - 2.5).toFixed(1),
              y: (y - 2.5).toFixed(1),
              width: (barW + 5).toFixed(1),
              height: (barH + 5).toFixed(1),
              rx: 3,
              fill: 'none',
              stroke: pal.ring,
              'stroke-width': '2.5'
            }));
          }

          grp.appendChild(svgEl('rect', {
            x: (padL + slotW * idx).toFixed(1),
            y: padT,
            width: slotW.toFixed(1),
            height: plotH + 28,
            fill: 'transparent'
          }));

          var valLabel = svgEl('text', {
            x: cx.toFixed(1),
            y: Math.max(14, y - 6).toFixed(1),
            'text-anchor': 'middle',
            fill: pal.ink,
            'font-size': '11',
            'font-weight': '700',
            'font-family': 'ui-monospace, SFMono-Regular, Menlo, monospace'
          });
          valLabel.textContent = mode === 'pct' ? fmtPct(share) : fmtInt(val);
          grp.appendChild(valLabel);

          var lbl = svgEl('text', {
            x: cx.toFixed(1),
            y: (height - 20).toFixed(1),
            'text-anchor': 'middle',
            fill: pal.ink,
            'font-size': '11',
            'font-weight': isSelected ? '700' : '500',
            'font-family': 'system-ui, sans-serif'
          });
          lbl.textContent = truncLabel(bucket.label, labelCap);
          grp.appendChild(lbl);

          grp.addEventListener('mouseenter', function (evt) {
            var unitSuffix = spec.unit ? ' ' + spec.unit : '';
            showTooltip(evt, bucket.label, [
              { color: bucket.color_hex, label: spec.unit || 'Count', value: fmtInt(val) + unitSuffix },
              { label: 'Share', value: fmtPct(share) }
            ]);
          });
          grp.addEventListener('mousemove', moveTooltip);
          grp.addEventListener('mouseleave', hideTooltip);

          if (spec.filter_table_id && spec.filter_column_index != null) {
            grp.addEventListener('click', function () {
              setTableFilter(spec.filter_table_id, {
                sourceChartId: spec.id,
                colIndex: spec.filter_column_index,
                value: filterVal
              });
            });
          }

          svg.appendChild(grp);
        });
      }

      stage.textContent = '';
      stage.appendChild(svg);
    }

    card.querySelectorAll('.ag-seg-btn').forEach(function (btn) {
      btn.addEventListener('click', function () {
        mode = btn.getAttribute('data-mode') || 'counts';
        card.querySelectorAll('.ag-seg-btn').forEach(function (other) {
          var active = other === btn;
          other.classList.toggle('is-active', active);
          other.setAttribute('aria-pressed', active ? 'true' : 'false');
        });
        render();
      });
    });

    var csvBtn = card.querySelector('[data-export="csv"]');
    if (csvBtn) {
      csvBtn.addEventListener('click', function () {
        var total = (spec.buckets || []).reduce(function (a, b) { return a + Number(b.value || 0); }, 0);
        var cols = ['Bucket', spec.unit || 'Count', 'Share %'];
        var rows = (spec.buckets || []).map(function (b) {
          var pct = total > 0 ? (Number(b.value || 0) / total) * 100 : 0;
          return [b.label, b.value, fmtPct(pct)];
        });
        downloadBlob(slugify(spec.title) + '.csv', toCsv(cols, rows), 'text/csv;charset=utf-8');
      });
    }

    var svgBtn = card.querySelector('[data-export="svg"]');
    if (svgBtn) {
      svgBtn.addEventListener('click', function () {
        var svg = stage.querySelector('svg');
        if (!svg) return;
        var serializer = new XMLSerializer();
        var xml = '<?xml version="1.0" encoding="UTF-8"?>\n' + serializer.serializeToString(svg);
        downloadBlob(slugify(spec.title) + '.svg', xml, 'image/svg+xml;charset=utf-8');
      });
    }

    var ctrl = { render: render };
    chartControllers.push(ctrl);
    render();
  }

  function initDataTable(spec) {
    var card = document.querySelector('[data-table-id="' + cssEsc(spec.id) + '"]');
    if (!card) return;
    var tbody = card.querySelector('tbody');
    var countEl = card.querySelector('[data-table-count]');
    var searchEl = card.querySelector('[data-table-search]');
    var filterBox = card.querySelector('[data-active-filter]');
    var footBox = card.querySelector('.ag-table-foot');
    var toggleBtn = card.querySelector('[data-toggle-all]');
    var headers = Array.prototype.slice.call(card.querySelectorAll('thead th'));

    var query = '';
    var sortCol = -1;
    var sortDir = 0; // 0 none, 1 asc, -1 desc
    var showAll = !(spec.initial_limit > 0);
    var colNumeric = (spec.columns || []).map(function (_c, ci) {
      var saw = false;
      for (var i = 0; i < spec.rows.length; i++) {
        var cell = spec.rows[i][ci];
        if (!cell || cell.d === '') continue;
        if (cell.n == null) return false;
        saw = true;
      }
      return saw;
    });

    function computeFilteredSorted() {
      var filter = activeFilters[spec.id];
      var q = query.trim().toLowerCase();
      var rows = spec.rows.filter(function (row) {
        if (filter) {
          var targetCell = row[filter.colIndex];
          var val = targetCell ? String(targetCell.d || '').trim().toLowerCase() : '';
          if (val !== String(filter.value || '').trim().toLowerCase()) return false;
        }
        if (q) {
          var matched = row.some(function (cell) {
            return String((cell && cell.d) || '').toLowerCase().indexOf(q) !== -1;
          });
          if (!matched) return false;
        }
        return true;
      });

      if (sortCol >= 0 && sortDir !== 0) {
        rows = rows.slice().sort(function (a, b) {
          var ca = a[sortCol] || { d: '', n: null };
          var cb = b[sortCol] || { d: '', n: null };
          var ea = ca.d === '';
          var eb = cb.d === '';
          if (ea && eb) return 0;
          if (ea) return 1;
          if (eb) return -1;
          var cmp;
          if (ca.n != null && cb.n != null) {
            cmp = ca.n - cb.n;
          } else {
            cmp = String(ca.d).localeCompare(String(cb.d), undefined, { numeric: true, sensitivity: 'base' });
          }
          return cmp * sortDir;
        });
      }
      return rows;
    }

    function render() {
      var filter = activeFilters[spec.id];
      if (filterBox) {
        if (filter) {
          filterBox.hidden = false;
          filterBox.textContent = '';
          var lbl = document.createElement('span');
          lbl.textContent = 'Filtered: ' + filter.value;
          var clr = document.createElement('button');
          clr.type = 'button';
          clr.className = 'ag-clear-filter';
          clr.textContent = 'Clear';
          clr.addEventListener('click', function () { setTableFilter(spec.id, null); });
          filterBox.appendChild(lbl);
          filterBox.appendChild(clr);
        } else {
          filterBox.hidden = true;
          filterBox.textContent = '';
        }
      }

      headers.forEach(function (th, idx) {
        var ind = th.querySelector('.ag-sort-ind');
        if (idx === sortCol && sortDir !== 0) {
          th.setAttribute('aria-sort', sortDir === 1 ? 'ascending' : 'descending');
          if (ind) ind.textContent = sortDir === 1 ? '\u25B2' : '\u25BC';
        } else {
          th.setAttribute('aria-sort', 'none');
          if (ind) ind.textContent = '\u2195';
        }
      });

      var rows = computeFilteredSorted();
      var limit = (!showAll && spec.initial_limit > 0) ? spec.initial_limit : rows.length;
      var shown = Math.min(rows.length, limit);

      if (countEl) {
        countEl.textContent = 'Showing ' + fmtInt(shown) + ' of ' + fmtInt(rows.length) + ' rows';
      }

      tbody.textContent = '';
      if (rows.length === 0) {
        var trEmpty = document.createElement('tr');
        var tdEmpty = document.createElement('td');
        tdEmpty.colSpan = Math.max(1, spec.columns.length);
        tdEmpty.className = 'ag-empty-cell';
        tdEmpty.textContent = 'No matching rows.';
        trEmpty.appendChild(tdEmpty);
        tbody.appendChild(trEmpty);
      } else {
        rows.forEach(function (row, rIdx) {
          var tr = document.createElement('tr');
          if (!showAll && spec.initial_limit > 0 && rIdx >= spec.initial_limit) {
            tr.setAttribute('data-collapsed-row', '');
            tr.hidden = true;
          }
          spec.columns.forEach(function (_col, cIdx) {
            var cell = row[cIdx] || { d: '', n: null };
            var td = document.createElement('td');
            if (cell.n != null || colNumeric[cIdx]) td.className = 'ag-num';
            td.textContent = cell.d;
            tr.appendChild(td);
          });
          tbody.appendChild(tr);
        });
      }

      if (footBox && toggleBtn) {
        if (spec.initial_limit > 0 && rows.length > spec.initial_limit) {
          footBox.hidden = false;
          toggleBtn.textContent = showAll
            ? 'Show top ' + fmtInt(spec.initial_limit) + ' rows'
            : 'Show all ' + fmtInt(rows.length) + ' rows';
        } else {
          footBox.hidden = true;
        }
      }
    }

    if (searchEl) {
      searchEl.addEventListener('input', function () {
        query = searchEl.value || '';
        render();
      });
    }

    headers.forEach(function (th, idx) {
      function toggleSort() {
        if (sortCol !== idx) {
          sortCol = idx;
          sortDir = 1;
        } else if (sortDir === 1) {
          sortDir = -1;
        } else {
          sortCol = -1;
          sortDir = 0;
        }
        render();
      }
      th.addEventListener('click', toggleSort);
      th.addEventListener('keydown', function (evt) {
        if (evt.key === 'Enter' || evt.key === ' ') {
          evt.preventDefault();
          toggleSort();
        }
      });
    });

    if (toggleBtn) {
      toggleBtn.addEventListener('click', function () {
        showAll = !showAll;
        render();
      });
    }

    var csvBtn = card.querySelector('[data-export="csv"]');
    if (csvBtn) {
      csvBtn.addEventListener('click', function () {
        var rows = computeFilteredSorted().map(function (r) {
          return r.map(tableCellCsvValue);
        });
        downloadBlob(slugify(spec.title) + '.csv', toCsv(spec.columns, rows), 'text/csv;charset=utf-8');
      });
    }

    tableControllers[spec.id] = { render: render };
    render();
  }

  function initFindings(spec) {
    var card = document.querySelector('[data-findings-id="' + cssEsc(spec.id) + '"]');
    if (!card) return;
    var activeSev = 'all';
    var countEl = card.querySelector('[data-findings-count]');
    var articles = Array.prototype.slice.call(card.querySelectorAll('.ag-finding'));

    function applyFilter() {
      var visible = 0;
      articles.forEach(function (el) {
        var sev = el.getAttribute('data-severity') || 'info';
        var show = activeSev === 'all' || sev === activeSev;
        el.hidden = !show;
        if (show) visible++;
      });
      if (countEl) {
        countEl.textContent = fmtInt(visible) + (visible === 1 ? ' item' : ' items');
      }
    }

    card.querySelectorAll('[data-sev-filter]').forEach(function (pill) {
      pill.addEventListener('click', function () {
        activeSev = pill.getAttribute('data-sev-filter') || 'all';
        card.querySelectorAll('[data-sev-filter]').forEach(function (other) {
          var isAct = other === pill;
          other.classList.toggle('is-active', isAct);
          other.setAttribute('aria-pressed', isAct ? 'true' : 'false');
        });
        applyFilter();
      });
    });

    var csvBtn = card.querySelector('[data-export="csv"]');
    if (csvBtn) {
      csvBtn.addEventListener('click', function () {
        var cols = ['Severity', 'Category', 'Title', 'Affected', 'Detail', 'Fix Hint'];
        var rows = (spec.items || []).filter(function (item) {
          if (activeSev === 'all') return true;
          var low = String(item.severity || '').toLowerCase();
          var norm = (low.indexOf('crit') !== -1 || low.indexOf('err') !== -1 || low.indexOf('high') !== -1 || low.indexOf('risk') !== -1)
            ? 'critical'
            : (low.indexOf('warn') !== -1 || low.indexOf('caut') !== -1 || low.indexOf('med') !== -1)
              ? 'warning'
              : 'info';
          return norm === activeSev;
        }).map(function (item) {
          return [item.severity, item.category, item.title, item.affected, item.detail, item.fix_hint];
        });
        downloadBlob(slugify(spec.title) + '.csv', toCsv(cols, rows), 'text/csv;charset=utf-8');
      });
    }
  }

  function exportAllCsv() {
    var chunks = [];
    chunks.push(toCsv(['Report', 'Site', 'Run'], [[report.title || '', report.site_host || '', report.run_label || '']]));
    sections.forEach(function (sec) {
      chunks.push('\n' + csvField('## ' + (sec.title || sec.id || 'Section')) + '\n');
      if (sec.kind === 'kpi_strip') {
        var rows = (sec.items || []).map(function (k) { return [k.label, k.value, k.detail, k.tone]; });
        chunks.push(toCsv(['Metric', 'Value', 'Detail', 'Tone'], rows));
      } else if (sec.kind === 'stacked_bar_chart') {
        var cols = ['Category'].concat((sec.series || []).map(function (s) { return s.label; })).concat(['Total']);
        var rows2 = (sec.categories || []).map(function (cat, ci) {
          var total = 0;
          var vals = (sec.series || []).map(function (s) {
            var v = Number((s.values && s.values[ci]) || 0);
            total += v;
            return v;
          });
          return [cat].concat(vals).concat([total]);
        });
        chunks.push(toCsv(cols, rows2));
      } else if (sec.kind === 'bar_chart') {
        var sum = (sec.buckets || []).reduce(function (a, b) { return a + Number(b.value || 0); }, 0);
        var rows3 = (sec.buckets || []).map(function (b) {
          return [b.label, b.value, fmtPct(sum > 0 ? (b.value / sum) * 100 : 0)];
        });
        chunks.push(toCsv(['Bucket', sec.unit || 'Count', 'Share %'], rows3));
      } else if (sec.kind === 'findings') {
        var rows4 = (sec.items || []).map(function (f) {
          return [f.severity, f.category, f.title, f.affected, f.detail, f.fix_hint];
        });
        chunks.push(toCsv(['Severity', 'Category', 'Title', 'Affected', 'Detail', 'Fix Hint'], rows4));
      } else if (sec.kind === 'data_table') {
        var rows5 = (sec.rows || []).map(function (r) {
          return r.map(tableCellCsvValue);
        });
        chunks.push(toCsv(sec.columns || [], rows5));
      } else if (sec.kind === 'key_value_card') {
        chunks.push(toCsv(['Field', 'Value', 'Status'], sec.rows || []));
      }
    });
    var stem = slugify(report.site_host || report.title || 'report');
    downloadBlob(stem + '-report.csv', chunks.join(''), 'text/csv;charset=utf-8');
  }

  // Initialize interactive controllers
  sections.forEach(function (sec) {
    if (sec.kind === 'data_table') initDataTable(sec);
  });
  sections.forEach(function (sec) {
    if (sec.kind === 'stacked_bar_chart') initStackedBar(sec);
    else if (sec.kind === 'bar_chart') initBarChart(sec);
    else if (sec.kind === 'findings') initFindings(sec);
  });

  // Theme toggle
  var themeBtn = document.getElementById('ag-theme-toggle');
  if (themeBtn) {
    themeBtn.addEventListener('click', function () {
      var cur = document.documentElement.getAttribute('data-theme');
      var next = cur === 'dark' ? 'light' : 'dark';
      document.documentElement.setAttribute('data-theme', next);
      themeBtn.textContent = next === 'dark' ? 'Light Theme' : 'Dark Theme';
      chartControllers.forEach(function (ctrl) { ctrl.render(); });
    });
  }

  // Print & Download All CSV
  var printBtn = document.getElementById('ag-print-btn');
  if (printBtn) {
    printBtn.addEventListener('click', function () { window.print(); });
  }
  var allCsvBtn = document.getElementById('ag-export-all-csv');
  if (allCsvBtn) {
    allCsvBtn.addEventListener('click', exportAllCsv);
  }

  // Ensure light SVG ink during print
  var savedThemeBeforePrint = null;
  window.addEventListener('beforeprint', function () {
    savedThemeBeforePrint = document.documentElement.getAttribute('data-theme');
    if (savedThemeBeforePrint === 'dark') {
      document.documentElement.setAttribute('data-theme', 'light');
      chartControllers.forEach(function (ctrl) { ctrl.render(); });
    }
    document.querySelectorAll('details.ag-fix-details').forEach(function (d) { d.open = true; });
  });
  window.addEventListener('afterprint', function () {
    if (savedThemeBeforePrint === 'dark') {
      document.documentElement.setAttribute('data-theme', 'dark');
      chartControllers.forEach(function (ctrl) { ctrl.render(); });
    }
    savedThemeBeforePrint = null;
  });
})();
"##;
