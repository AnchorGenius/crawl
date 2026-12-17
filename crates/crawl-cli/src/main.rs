use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use crawl_app_api::{
    AppError, AppHandle, CrawlConfig, ExportFormat, HttpSyncClient, PageQuery, ReportOptions,
    ReportRequest, SortColumn, StatusFilter, SyncError,
};

#[derive(Parser)]
#[command(name = "ag-crawl", about = "AnchorGenius Crawl headless CLI")]
struct Cli {
    /// Local SQLite database file holding crawl runs.
    #[arg(long, global = true, default_value = "crawl.db")]
    db: PathBuf,

    #[command(subcommand)]
    command: CliCommand,
}

#[derive(Clone, Copy, ValueEnum)]
enum FilterArg {
    All,
    Ok,
    Redirects,
    Client4xx,
    Server5xx,
    Issues,
}

impl From<FilterArg> for StatusFilter {
    fn from(v: FilterArg) -> Self {
        match v {
            FilterArg::All => StatusFilter::All,
            FilterArg::Ok => StatusFilter::Ok2xx,
            FilterArg::Redirects => StatusFilter::Redirect3xx,
            FilterArg::Client4xx => StatusFilter::ClientError4xx,
            FilterArg::Server5xx => StatusFilter::ServerError5xx,
            FilterArg::Issues => StatusFilter::WithIssues,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum ExportFormatArg {
    Csv,
    Xlsx,
    Txt,
    Json,
    Html,
    Pdf,
}

impl From<ExportFormatArg> for ExportFormat {
    fn from(v: ExportFormatArg) -> Self {
        match v {
            ExportFormatArg::Csv => ExportFormat::Csv,
            ExportFormatArg::Xlsx => ExportFormat::Xlsx,
            ExportFormatArg::Txt => ExportFormat::Txt,
            ExportFormatArg::Json => ExportFormat::Json,
            ExportFormatArg::Html => ExportFormat::Html,
            ExportFormatArg::Pdf => ExportFormat::Pdf,
        }
    }
}

fn infer_export_format(path: &Path) -> ExportFormat {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html" | "htm") => ExportFormat::Html,
        Some("pdf") => ExportFormat::Pdf,
        Some("xlsx") => ExportFormat::Xlsx,
        Some("txt" | "md") => ExportFormat::Txt,
        Some("json") => ExportFormat::Json,
        _ => ExportFormat::Csv,
    }
}

#[derive(Subcommand)]
enum CliCommand {
    /// Crawl a site and persist results locally (conservative polite defaults).
    Run {
        url: String,
        #[arg(long, default_value_t = 250)]
        max_pages: usize,
        #[arg(long, default_value_t = 5)]
        depth: u32,
        #[arg(long, default_value_t = 2)]
        concurrency: usize,
        #[arg(long, default_value_t = 1.5)]
        rps: f64,
        #[arg(long)]
        ignore_robots: bool,
        #[arg(long)]
        no_sitemaps: bool,
        /// Render 2xx HTML pages with a local headless Chrome/Chromium sidecar for JS hydration.
        #[arg(long)]
        render_js: bool,
    },
    /// List stored crawl runs in the local database.
    Runs,
    /// Query pages from a stored crawl run.
    Inspect {
        #[arg(long)]
        run: Option<i64>,
        #[arg(long, value_enum, default_value_t = FilterArg::All)]
        filter: FilterArg,
        #[arg(long, default_value = "")]
        search: String,
        #[arg(long, default_value_t = 40)]
        limit: usize,
    },
    /// Export a crawl run or shareable report (csv, xlsx, txt, json, html, pdf).
    Export {
        #[arg(long)]
        run: Option<i64>,
        #[arg(long)]
        out: PathBuf,
        /// Export format (inferred from --out extension if omitted).
        #[arg(long, value_enum)]
        format: Option<ExportFormatArg>,
        /// Optional template scope (e.g. "/software/*") for scoped reports.
        #[arg(long)]
        template: Option<String>,
        /// Optional single page URL for a single-page audit report.
        #[arg(long)]
        page_url: Option<String>,
        /// Omit the small AnchorGenius watermark footer in HTML/PDF reports.
        #[arg(long)]
        no_watermark: bool,
    },
    /// Compare two crawl runs locally.
    Diff {
        base_run_id: i64,
        compare_run_id: i64,
    },
    /// Upload a local crawl run to AnchorGenius Cloud via ADR-0033 and pull GSC overlays.
    Sync {
        #[arg(long)]
        website: String,
        #[arg(long)]
        api_url: String,
        #[arg(long)]
        token: String,
        #[arg(long)]
        run: Option<i64>,
    },
    /// Claim org crawl slices over HTTPS, crawl locally, and upload raw HTML via ADR-0033.
    Worker {
        #[arg(long)]
        org: String,
        #[arg(long)]
        node: String,
        #[arg(long)]
        api_url: String,
        #[arg(long)]
        token: String,
        /// Process at most one slice and exit.
        #[arg(long)]
        once: bool,
        /// Seconds to wait between polls when no slice is queued.
        #[arg(long, default_value_t = 5)]
        poll_secs: u64,
    },
}

fn resolve_run_id(app: &AppHandle, explicit: Option<i64>) -> Result<i64> {
    if let Some(id) = explicit {
        return Ok(id);
    }
    let runs = app.list_runs()?;
    runs.first()
        .map(|r| r.id)
        .context("no crawl runs found in database")
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    let app = AppHandle::open(&cli.db)?;

    match cli.command {
        CliCommand::Run {
            url,
            max_pages,
            depth,
            concurrency,
            rps,
            ignore_robots,
            no_sitemaps,
            render_js,
        } => {
            let mut cfg = CrawlConfig::new(url);
            cfg.max_pages = max_pages;
            cfg.max_depth = depth;
            cfg.concurrency = concurrency;
            cfg.requests_per_second = rps;
            cfg.respect_robots = !ignore_robots;
            cfg.discover_sitemaps = !no_sitemaps;
            cfg.render_js = render_js;

            let run_id = app.run_crawl_blocking(cfg)?;
            let s = app.summary(run_id)?;
            println!(
                "Run #{run_id} finished: {} pages (2xx: {}, 3xx: {}, 4xx: {}, 5xx: {}, critical: {}, warnings: {}, avg {} ms)",
                s.total_pages,
                s.status_2xx,
                s.status_3xx,
                s.status_4xx,
                s.status_5xx,
                s.critical_issues,
                s.warning_issues,
                s.avg_response_ms
            );
        }
        CliCommand::Runs => {
            let runs = app.list_runs()?;
            if runs.is_empty() {
                println!("No runs in {}.", cli.db.display());
                return Ok(());
            }
            for r in runs {
                println!(
                    "#{:<4} {:<10} {:>6} pages ({} failed)  {}",
                    r.id, r.status, r.pages_crawled, r.pages_failed, r.start_url
                );
            }
        }
        CliCommand::Inspect {
            run,
            filter,
            search,
            limit,
        } => {
            let run_id = resolve_run_id(&app, run)?;
            let slice = app.query_rows(
                run_id,
                &PageQuery {
                    search,
                    filter: filter.into(),
                    sort: SortColumn::Id,
                    descending: false,
                    offset: 0,
                    limit,
                    ..Default::default()
                },
            )?;
            println!(
                "Run #{run_id}: showing {} of {} matching pages",
                slice.rows.len(),
                slice.total_matching
            );
            for row in slice.rows {
                let overlay_tag = match &row.overlay {
                    Some(ov) => format!(
                        "  [gsc={}c links={}]",
                        ov.gsc_clicks_28d.unwrap_or(0),
                        ov.suggested_section_links
                    ),
                    None => String::new(),
                };
                println!(
                    "{:>3}  d={:<2}  w={:<5}  iss={:<2}  {}  {}{}",
                    row.status_code,
                    row.depth,
                    row.word_count,
                    row.issues_count,
                    row.url,
                    row.title.as_deref().unwrap_or(""),
                    overlay_tag
                );
            }
        }
        CliCommand::Export {
            run,
            out,
            format,
            template,
            page_url,
            no_watermark,
        } => {
            if template.is_some() && page_url.is_some() {
                bail!("pass either --template or --page-url, not both");
            }
            let run_id = resolve_run_id(&app, run)?;
            let resolved_format = format
                .map(ExportFormat::from)
                .unwrap_or_else(|| infer_export_format(&out));

            if resolved_format == ExportFormat::Csv && template.is_none() && page_url.is_none() {
                let rows = app.export_csv(run_id, &out)?;
                println!(
                    "Exported {rows} rows from run #{run_id} to {}.",
                    out.display()
                );
            } else {
                let req = if let Some(url) = page_url {
                    let page_id = app
                        .find_page_id_by_url(run_id, &url)?
                        .with_context(|| format!("page URL '{url}' not found in run #{run_id}"))?;
                    ReportRequest::page(page_id)
                } else if let Some(tpl) = template {
                    ReportRequest::template(tpl)
                } else {
                    ReportRequest::site()
                };
                let opts = ReportOptions {
                    include_watermark: !no_watermark,
                    ..ReportOptions::default()
                };
                let res = app.export_report(run_id, &req, resolved_format, &opts, &out)?;
                println!(
                    "Exported {} report ({} bytes) to {}.",
                    res.format.label(),
                    res.bytes_written,
                    res.path.display()
                );
            }
        }
        CliCommand::Diff {
            base_run_id,
            compare_run_id,
        } => {
            if base_run_id == compare_run_id {
                bail!("pass two different run IDs to diff");
            }
            let diff = app.diff_runs(base_run_id, compare_run_id)?;
            println!(
                "Diff #{base_run_id} -> #{compare_run_id}: +{} added, -{} removed, {} status changes, {} title changes",
                diff.added_urls.len(),
                diff.removed_urls.len(),
                diff.status_changes.len(),
                diff.title_changes.len()
            );
            for c in diff.status_changes {
                println!("  status {} -> {}  {}", c.old_status, c.new_status, c.url);
            }
            for u in diff.added_urls {
                println!("  + {u}");
            }
            for u in diff.removed_urls {
                println!("  - {u}");
            }
        }
        CliCommand::Sync {
            website,
            api_url,
            token,
            run,
        } => {
            let run_id = resolve_run_id(&app, run)?;
            let client = HttpSyncClient::new(api_url, token, env!("CARGO_PKG_VERSION"))?;
            let summary = app.sync_run_to_cloud(run_id, &website, &client)?;
            println!(
                "Synced run #{} to website {} (remote crawl {}): {} pages in {} batch(es), {} overlay(s) applied.",
                summary.run_id,
                summary.website_id,
                summary.remote_crawl_id,
                summary.pages_uploaded,
                summary.batches_sent,
                summary.overlays_applied
            );
        }
        CliCommand::Worker {
            org,
            node,
            api_url,
            token,
            once,
            poll_secs,
        } => {
            let client = HttpSyncClient::new(api_url, token, env!("CARGO_PKG_VERSION"))?;
            let sleep_duration = Duration::from_secs(poll_secs.max(1));

            loop {
                match app.run_org_slice_once(&org, &node, &client) {
                    Ok(Some(res)) => {
                        println!(
                            "Completed slice {} (crawl {}, website {}): {} crawled, {} failed, {} uploaded.",
                            res.slice_id,
                            res.crawl_id,
                            res.website_id,
                            res.pages_crawled,
                            res.pages_failed,
                            res.pages_uploaded
                        );
                        if once {
                            break;
                        }
                    }
                    Ok(None) => {
                        if once {
                            println!("No crawl slice available for org {org}.");
                            break;
                        }
                        thread::sleep(sleep_duration);
                    }
                    Err(AppError::Sync(SyncError::NotAuthenticated)) => {
                        bail!("authentication failed for org {org}; check --token");
                    }
                    Err(err) => {
                        if once {
                            return Err(err.into());
                        }
                        eprintln!("Worker slice error: {err}");
                        thread::sleep(sleep_duration);
                    }
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sync_subcommand_flags() {
        let cli = Cli::try_parse_from([
            "ag-crawl",
            "--db",
            "/tmp/test.db",
            "sync",
            "--website",
            "42",
            "--api-url",
            "https://api.anchorgenius.test",
            "--token",
            "tok-123",
            "--run",
            "7",
        ])
        .expect("parse sync");

        match cli.command {
            CliCommand::Sync {
                website,
                api_url,
                token,
                run,
            } => {
                assert_eq!(website, "42");
                assert_eq!(api_url, "https://api.anchorgenius.test");
                assert_eq!(token, "tok-123");
                assert_eq!(run, Some(7));
            }
            _ => panic!("expected sync command"),
        }
    }

    #[test]
    fn parses_worker_subcommand_flags() {
        let cli = Cli::try_parse_from([
            "ag-crawl",
            "worker",
            "--org",
            "acme",
            "--node",
            "build-box",
            "--api-url",
            "https://api.anchorgenius.test",
            "--token",
            "tok-123",
            "--once",
        ])
        .expect("parse worker");

        match cli.command {
            CliCommand::Worker {
                org,
                node,
                api_url,
                token,
                once,
                poll_secs,
            } => {
                assert_eq!(org, "acme");
                assert_eq!(node, "build-box");
                assert_eq!(api_url, "https://api.anchorgenius.test");
                assert_eq!(token, "tok-123");
                assert!(once);
                assert_eq!(poll_secs, 5);
            }
            _ => panic!("expected worker command"),
        }
    }

    #[test]
    fn parses_run_subcommand_render_js_flag() {
        let cli_default =
            Cli::try_parse_from(["ag-crawl", "run", "https://example.test/"]).expect("default run");
        match cli_default.command {
            CliCommand::Run { render_js, .. } => assert!(!render_js),
            _ => panic!("expected run command"),
        }

        let cli_js = Cli::try_parse_from([
            "ag-crawl",
            "run",
            "https://example.test/",
            "--render-js",
        ])
        .expect("render-js run");
        match cli_js.command {
            CliCommand::Run { render_js, .. } => assert!(render_js),
            _ => panic!("expected run command"),
        }
    }

    #[test]
    fn parses_export_subcommand_backward_compat_and_report_flags() {
        let legacy =
            Cli::try_parse_from(["ag-crawl", "export", "--out", "crawl.csv"]).expect("legacy csv");
        match legacy.command {
            CliCommand::Export {
                run,
                out,
                format,
                template,
                page_url,
                no_watermark,
            } => {
                assert_eq!(run, None);
                assert_eq!(out, PathBuf::from("crawl.csv"));
                assert_eq!(format, None);
                assert_eq!(template, None);
                assert_eq!(page_url, None);
                assert!(!no_watermark);
            }
            _ => panic!("expected export command"),
        }

        let report = Cli::try_parse_from([
            "ag-crawl",
            "export",
            "--run",
            "3",
            "--out",
            "audit.html",
            "--template",
            "/software/*",
            "--no-watermark",
        ])
        .expect("template html export");
        match report.command {
            CliCommand::Export {
                run,
                out,
                format,
                template,
                page_url,
                no_watermark,
            } => {
                assert_eq!(run, Some(3));
                assert_eq!(out, PathBuf::from("audit.html"));
                assert_eq!(format, None);
                assert_eq!(template.as_deref(), Some("/software/*"));
                assert_eq!(page_url, None);
                assert!(no_watermark);
            }
            _ => panic!("expected export command"),
        }

        let page_pdf = Cli::try_parse_from([
            "ag-crawl",
            "export",
            "--out",
            "page-audit",
            "--format",
            "pdf",
            "--page-url",
            "https://example.test/",
        ])
        .expect("page pdf export");
        match page_pdf.command {
            CliCommand::Export {
                format, page_url, ..
            } => {
                assert_eq!(format, Some(ExportFormatArg::Pdf));
                assert_eq!(page_url.as_deref(), Some("https://example.test/"));
            }
            _ => panic!("expected export command"),
        }
    }

    #[test]
    fn infers_export_format_from_extension() {
        assert_eq!(infer_export_format(Path::new("out.html")), ExportFormat::Html);
        assert_eq!(infer_export_format(Path::new("out.HTM")), ExportFormat::Html);
        assert_eq!(infer_export_format(Path::new("out.pdf")), ExportFormat::Pdf);
        assert_eq!(infer_export_format(Path::new("out.xlsx")), ExportFormat::Xlsx);
        assert_eq!(infer_export_format(Path::new("out.txt")), ExportFormat::Txt);
        assert_eq!(infer_export_format(Path::new("out.md")), ExportFormat::Txt);
        assert_eq!(infer_export_format(Path::new("out.json")), ExportFormat::Json);
        assert_eq!(infer_export_format(Path::new("out.csv")), ExportFormat::Csv);
        assert_eq!(infer_export_format(Path::new("out")), ExportFormat::Csv);
    }
}
