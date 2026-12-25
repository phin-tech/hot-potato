mod analyze;
mod config;
mod coverage;
mod git;
mod html;
mod model;
mod report;
mod score;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, NaiveDate, Utc};
use clap::{Parser, Subcommand, ValueEnum};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::config::Config;
use crate::model::{
    ExplainResult, FileComplexity, FunctionMetrics, SCHEMA_VERSION, ScanMeta, ScanResult,
};

#[derive(Parser)]
#[command(
    name = "hot-potato",
    version,
    about = "Cross-reference code complexity with temporal git velocity to find refactoring hotspots"
)]
struct Cli {
    /// Repository path (defaults to current working directory)
    #[arg(long, global = true, default_value = ".")]
    path: PathBuf,

    /// Explicit path to .hotpotato.yaml
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    /// Optional coverage report overlay (lcov.info, coverage.json, or Go cover.out)
    #[arg(long, global = true)]
    coverage: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputFormat {
    Table,
    Md,
    Json,
    Html,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan repository hotspots (complexity x git velocity x ΔC/Δt trajectory)
    Scan {
        /// Git history lookback window (e.g. 90d, 180d, 1y)
        #[arg(long)]
        since: Option<String>,
        /// Recency decay half-life (e.g. 90d)
        #[arg(long)]
        half_life: Option<String>,
        /// Number of top hotspots to display & enrich with Stage 2 X-Ray
        #[arg(long)]
        top: Option<usize>,
        /// Include test files in scan
        #[arg(long)]
        include_tests: bool,
        /// Output format (table, md, json [schema v1], html)
        #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
        format: OutputFormat,
        /// Write primary output to file instead of stdout
        #[arg(long)]
        output: Option<PathBuf>,
        /// Also write a self-contained interactive HTML dashboard to this path
        #[arg(long)]
        html: Option<PathBuf>,
        /// Evaluate repository as of a historical UTC timestamp (RFC3339 or YYYY-MM-DD)
        #[arg(long)]
        as_of: Option<String>,
        /// Exit non-zero if shallow git clone is detected
        #[arg(long)]
        strict_shallow: bool,
    },

    /// Check changed files against a base git ref (fails on hotspot complexity regressions)
    Check {
        /// Base git ref (e.g. origin/main, main, HEAD~1)
        #[arg(long, default_value = "origin/main")]
        base: String,
        /// Advisory mode: report regressions without failing with exit code 1
        #[arg(long)]
        advisory: bool,
        /// Output format (table, md, json)
        #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
        format: OutputFormat,
        /// Write output to file instead of stdout
        #[arg(long)]
        output: Option<PathBuf>,
        /// Append markdown report to $GITHUB_STEP_SUMMARY if set
        #[arg(long)]
        summary: bool,
        /// Bypass policy gate (e.g. when PR has hot-potato:allow label)
        #[arg(long)]
        allow_bypass: bool,
        /// Exit non-zero if shallow git clone is detected
        #[arg(long)]
        strict_shallow: bool,
    },

    /// Deep-dive into a single file: function X-Ray, trajectory, authors, temporal coupling
    Explain {
        /// Repo-relative path to inspect
        file: String,
        /// Output format (table, json)
        #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
        format: OutputFormat,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let repo_root = git::repo_root(&cli.path)?;
    let mut cfg = Config::load(&repo_root, cli.config.as_deref())?;

    let coverage_path = cli.coverage.or_else(|| {
        cfg.coverage
            .file
            .as_deref()
            .map(|f| repo_root.join(f))
            .filter(|p| p.exists())
    });
    let coverage_map = match coverage_path {
        Some(ref p) => Some(coverage::load_coverage(p, &repo_root)?),
        None => None,
    };

    match cli.command {
        Commands::Scan {
            since,
            half_life,
            top,
            include_tests,
            format,
            output,
            html: html_out,
            as_of,
            strict_shallow,
        } => {
            if let Some(s) = since {
                cfg.since = s;
            }
            if let Some(hl) = half_life {
                cfg.half_life = hl;
            }
            if include_tests {
                cfg.include_tests = true;
            }
            let as_of_dt = match as_of {
                Some(ref s) => parse_as_of(s)?,
                None => Utc::now(),
            };
            let top_n = top.unwrap_or(cfg.top);
            let enrich_n = if matches!(format, OutputFormat::Json | OutputFormat::Html)
                || html_out.is_some()
            {
                top_n.max(40)
            } else {
                top_n
            };

            let (scan, _, _) =
                execute_scan(&repo_root, &cfg, coverage_map.as_ref(), enrich_n, as_of_dt)?;
            if strict_shallow && scan.meta.is_shallow {
                bail!("shallow git repository detected; re-run with fetch-depth: 0");
            }

            if let Some(ref html_path) = html_out {
                let rendered_html = html::render_html_dashboard(&scan)?;
                fs::write(html_path, rendered_html)
                    .with_context(|| format!("failed to write HTML to {}", html_path.display()))?;
            }

            let rendered = match format {
                OutputFormat::Table => report::render_scan_table(&scan, top_n),
                OutputFormat::Md => report::render_scan_markdown(&scan, top_n),
                OutputFormat::Json => serde_json::to_string_pretty(&scan)?,
                OutputFormat::Html => html::render_html_dashboard(&scan)?,
            };
            write_output(&rendered, output.as_deref())?;
            Ok(ExitCode::SUCCESS)
        }

        Commands::Check {
            base,
            advisory,
            format,
            output,
            summary,
            allow_bypass,
            strict_shallow,
        } => {
            let (base_commit, diff_entries) = git::diff_files(&repo_root, &base)?;
            let classifier = cfg.build_test_classifier()?;
            let (scan, _, _) =
                execute_scan(&repo_root, &cfg, coverage_map.as_ref(), 0, Utc::now())?;

            if strict_shallow && scan.meta.is_shallow {
                bail!("shallow git repository detected; re-run with fetch-depth: 0");
            }

            let check = score::evaluate_pr_check(
                &repo_root,
                &base,
                &base_commit,
                scan.meta.is_shallow,
                &cfg,
                &classifier,
                &scan.files,
                &diff_entries,
                advisory,
                allow_bypass,
            )?;

            let rendered = match format {
                OutputFormat::Table => report::render_check_table(&check),
                OutputFormat::Md | OutputFormat::Html => report::render_check_markdown(&check),
                OutputFormat::Json => serde_json::to_string_pretty(&check)?,
            };
            write_output(&rendered, output.as_deref())?;

            if summary && let Ok(summary_path) = env::var("GITHUB_STEP_SUMMARY") {
                use std::io::Write;
                if let Ok(mut f) = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&summary_path)
                {
                    let _ = writeln!(f, "\n{}", report::render_check_markdown(&check));
                }
            }

            Ok(if check.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        }

        Commands::Explain { file, format } => {
            let norm_file = file.replace('\\', "/").trim_start_matches("./").to_string();
            let now_dt = Utc::now();
            let (scan, complexities, velocity_report) =
                execute_scan(&repo_root, &cfg, coverage_map.as_ref(), 0, now_dt)?;
            let hotspot = scan
                .files
                .into_iter()
                .find(|h| h.path == norm_file)
                .with_context(|| format!("file '{norm_file}' not found in analyzed source files"))?;

            let now_ts = Utc::now().timestamp();
            let series_map = analyze::sample_complexity_series(
                &repo_root,
                std::slice::from_ref(&norm_file),
                cfg.since_days()?,
                now_ts,
                6,
            );
            let mut single = vec![hotspot];
            score::apply_complexity_velocity(
                &mut single,
                &series_map,
                &cfg,
                coverage_map.is_some(),
                cfg.half_life_days()?,
                now_ts,
            );
            let mut hotspot = single.pop().unwrap();

            if let Some(fc) = complexities.get(&norm_file)
                && !fc.functions.is_empty()
            {
                let mut targets: HashMap<String, Vec<FunctionMetrics>> = HashMap::new();
                targets.insert(norm_file.clone(), fc.functions.clone());
                let fn_vels = git::collect_function_velocity(&repo_root, &cfg, now_ts, &targets)?;
                if let Some(vels) = fn_vels.get(&norm_file) {
                    score::attach_function_hotspots(&mut hotspot, &fc.functions, vels);
                }
            }

            let classifier = cfg.build_test_classifier()?;
            let (coupled_files, coupled_tests) =
                git::temporal_coupling_split(&norm_file, &velocity_report.commit_files, &classifier, 10);
            hotspot.coupled_files = coupled_files.clone();
            hotspot.coupled_tests = coupled_tests.clone();
            let exp = ExplainResult {
                hotspot,
                coupled_files,
                coupled_tests,
            };

            let rendered = match format {
                OutputFormat::Json => serde_json::to_string_pretty(&exp)?,
                _ => report::render_explain_table(&exp),
            };
            print!("{rendered}");
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn parse_as_of(raw: &str) -> Result<DateTime<Utc>> {
    let trimmed = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok(dt.with_timezone(&Utc));
    }
    if let Ok(d) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        && let Some(ndt) = d.and_hms_opt(0, 0, 0)
    {
        return Ok(DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc));
    }
    bail!("invalid --as-of timestamp '{raw}' (expected RFC3339 like 2025-07-01T00:00:00Z or YYYY-MM-DD)")
}

fn execute_scan(
    repo_root: &Path,
    cfg: &Config,
    coverage_map: Option<&HashMap<String, coverage::FileCoverage>>,
    enrich_top_n: usize,
    now: DateTime<Utc>,
) -> Result<(ScanResult, HashMap<String, FileComplexity>, git::VelocityReport)> {
    let now_ts = now.timestamp();
    let since_days = cfg.since_days()?;
    let half_life_days = cfg.half_life_days()?;
    let classifier = cfg.build_test_classifier()?;

    let discovered = analyze::discover_files(repo_root, cfg)?;
    let (velocity_report, complexities) = rayon::join(
        || git::collect_velocity(repo_root, cfg, &classifier, now_ts),
        || analyze::analyze_files(repo_root, &discovered),
    );
    let velocity_report = velocity_report?;
    let complexities = complexities?;

    let mut hotspots = score::score_repo(&complexities, &velocity_report, coverage_map, cfg);
    let test_hotspots = score::score_test_hotspots(repo_root, &velocity_report, &classifier, cfg)?;

    if enrich_top_n > 0 {
        let candidate_paths: Vec<String> = hotspots
            .iter()
            .take(enrich_top_n)
            .filter(|h| h.commits >= 2)
            .map(|h| h.path.clone())
            .collect();
        if !candidate_paths.is_empty() {
            let series_map =
                analyze::sample_complexity_series(repo_root, &candidate_paths, since_days, now_ts, 6);
            score::apply_complexity_velocity(
                &mut hotspots,
                &series_map,
                cfg,
                coverage_map.is_some(),
                half_life_days,
                now_ts,
            );
        }

        let mut xray_targets: HashMap<String, Vec<FunctionMetrics>> = HashMap::new();
        for h in hotspots.iter().take(enrich_top_n) {
            if let Some(fc) = complexities.get(&h.path)
                && !fc.functions.is_empty()
            {
                xray_targets.insert(h.path.clone(), fc.functions.clone());
            }
        }
        if !xray_targets.is_empty() {
            let fn_vels = git::collect_function_velocity(repo_root, cfg, now_ts, &xray_targets)?;
            for h in hotspots.iter_mut().take(enrich_top_n) {
                if let (Some(fc), Some(vels)) = (complexities.get(&h.path), fn_vels.get(&h.path)) {
                    score::attach_function_hotspots(h, &fc.functions, vels);
                }
            }
        }

        for h in hotspots.iter_mut().take(enrich_top_n) {
            let (prod_coupled, test_coupled) =
                git::temporal_coupling_split(&h.path, &velocity_report.commit_files, &classifier, 5);
            h.coupled_files = prod_coupled;
            h.coupled_tests = test_coupled;
        }
    }

    let (commit, branch) = git::current_commit_and_branch(repo_root);
    let repo_name = repo_root
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| repo_root.display().to_string());
    let summary = score::summarize(&hotspots, &test_hotspots, coverage_map.is_some());

    let scan = ScanResult {
        schema_version: SCHEMA_VERSION,
        meta: ScanMeta {
            date: now.format("%Y-%m-%d").to_string(),
            generated_at: now.to_rfc3339(),
            repo: repo_name,
            commit,
            branch,
            window: cfg.since.clone(),
            half_life: cfg.half_life.clone(),
            is_shallow: velocity_report.is_shallow,
            total_commits_analyzed: velocity_report.total_commits_analyzed,
            skipped_bulk_commits: velocity_report.skipped_bulk_commits,
            downweighted_cleanup_commits: velocity_report.downweighted_cleanup_commits,
        },
        summary,
        files: hotspots,
        test_hotspots,
    };

    Ok((scan, complexities, velocity_report))
}

fn write_output(content: &str, out_path: Option<&Path>) -> Result<()> {
    match out_path {
        Some(p) => {
            fs::write(p, content)
                .with_context(|| format!("failed to write output to {}", p.display()))?;
        }
        None => print!("{content}"),
    }
    Ok(())
}
