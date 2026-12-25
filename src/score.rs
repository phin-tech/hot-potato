use anyhow::Result;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::analyze::{self, is_generated_source};
use crate::config::{Config, TestClassifier, TestGravity, is_likely_source_file, is_test_file};
use crate::coverage::{FileCoverage, lookup_coverage};
use crate::git::{self, DiffEntry, DiffStatus, VelocityReport};
use crate::model::{
    CheckResult, ComplexityPoint, ComplexityShape, CoverageInfo, FileCheckKind, FileCheckResult,
    FileComplexity, FileHotspot, FunctionDelta, FunctionHotspot, FunctionMetrics,
    FunctionVelocity, HighGravityTestTouch, Quadrant, QuadrantCounts, ScanSummary, TestHotspot,
    Trajectory,
};

const FILE_COG_FLOOR: f64 = 40.0;
const FN_COG_FLOOR: f64 = 15.0;
const VELOCITY_FLOOR: f64 = 8.0;
const COMPLEXITY_VEL_FLOOR: f64 = 10.0;
const SCORE_HALF_SATURATION: f64 = 0.22;
const ALPHA_BUG_FIX: f64 = 0.15;
const GAMMA_COVERAGE: f64 = 0.20;

pub fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Smooth, strictly monotonic asymptotic normalization in `[0, 1)`:
/// `L(x; k) = ln(1 + x) / (ln(1 + x) + ln(1 + k))`
/// Maps `0 -> 0`, `k -> 0.5`, and preserves ranking for arbitrarily large outliers without saturation.
pub fn log_norm(value: f64, scale: f64) -> f64 {
    if value <= 0.0 || scale <= 0.0 {
        return 0.0;
    }
    let lx = (1.0 + value).ln();
    let lk = (1.0 + scale).ln();
    (lx / (lx + lk)).clamp(0.0, 1.0)
}

fn risk_to_display_score(risk: f64) -> f64 {
    if risk <= 0.0 {
        return 0.0;
    }
    let s = 100.0 * (risk / (risk + SCORE_HALF_SATURATION));
    (s * 10.0).round() / 10.0
}

fn coverage_multiplier(coverage: Option<&CoverageInfo>) -> f64 {
    match coverage {
        Some(c) => 1.0 + GAMMA_COVERAGE * (1.0 - (c.percent / 100.0).clamp(0.0, 1.0)),
        None => 1.0,
    }
}

pub fn score_repo(
    complexities: &HashMap<String, FileComplexity>,
    velocity_report: &VelocityReport,
    coverage_map: Option<&HashMap<String, FileCoverage>>,
    cfg: &Config,
) -> Vec<FileHotspot> {
    let file_cogs: Vec<f64> = complexities.values().map(|fc| fc.cognitive as f64).collect();
    let fn_cogs: Vec<f64> = complexities
        .values()
        .map(|fc| fc.max_fn_cognitive as f64)
        .collect();
    let vels: Vec<f64> = complexities
        .keys()
        .filter_map(|p| velocity_report.files.get(p).map(|v| v.velocity))
        .filter(|&v| v > 0.0)
        .collect();

    let file_cap = percentile(&file_cogs, 0.95).max(FILE_COG_FLOOR);
    let fn_cap = percentile(&fn_cogs, 0.95).max(FN_COG_FLOOR);
    let vel_cap = percentile(&vels, 0.95).max(VELOCITY_FLOOR);

    let mut hotspots: Vec<FileHotspot> = complexities
        .iter()
        .map(|(path, fc)| {
            let fv = velocity_report.files.get(path);
            let commits = fv.map(|v| v.commits).unwrap_or(0);
            let velocity = fv.map(|v| v.velocity).unwrap_or(0.0);
            let authors = fv.map(|v| v.authors.clone()).unwrap_or_default();
            let bug_fix_commits = fv.map(|v| v.bug_fix_commits).unwrap_or(0);
            let bug_fix_ratio = fv.map(|v| v.bug_fix_ratio).unwrap_or(0.0);
            let test_co_change_commits = fv.map(|v| v.test_co_change_commits).unwrap_or(0);
            let test_co_change_ratio = fv.map(|v| v.test_co_change_ratio).unwrap_or(0.0);
            let last_touched = fv
                .filter(|v| v.last_commit_ts > 0)
                .and_then(|v| DateTime::<Utc>::from_timestamp(v.last_commit_ts, 0))
                .map(|dt| dt.to_rfc3339());

            let complexity_norm =
                0.5 * log_norm(fc.cognitive as f64, file_cap) + 0.5 * log_norm(fc.max_fn_cognitive as f64, fn_cap);
            let velocity_norm = log_norm(velocity, vel_cap);

            let coverage = coverage_map
                .and_then(|m| lookup_coverage(m, path))
                .map(|c| CoverageInfo {
                    percent: c.percent,
                    kind: c.kind.clone(),
                    stmts: c.stmts,
                    missed: c.missed,
                    branches: c.branches,
                    missed_branches: c.missed_branches,
                });

            let raw_risk = (complexity_norm * velocity_norm).sqrt();
            let adjusted_risk = raw_risk
                * (1.0 + ALPHA_BUG_FIX * bug_fix_ratio)
                * coverage_multiplier(coverage.as_ref());
            let score_rounded = risk_to_display_score(adjusted_risk);

            let quadrant = classify_quadrant(
                score_rounded,
                complexity_norm,
                velocity_norm,
                coverage.as_ref().map(|c| c.percent),
                coverage_map.is_some(),
                cfg.coverage.min_safe_pct,
                cfg.policy.hotspot_threshold,
                cfg.policy.warning_threshold,
            );
            let shape = ComplexityShape::classify(fc.cognitive, fc.cyclomatic, fc.max_nesting);
            let max_fn_cyclomatic = fc
                .functions
                .iter()
                .map(|f| f.cyclomatic)
                .max()
                .unwrap_or(fc.cyclomatic);

            FileHotspot {
                path: path.clone(),
                language: fc.language.clone(),
                sloc: fc.sloc,
                cognitive: fc.cognitive,
                cyclomatic: fc.cyclomatic,
                max_fn_cognitive: fc.max_fn_cognitive,
                max_fn_cyclomatic,
                max_nesting: fc.max_nesting,
                shape,
                commits,
                velocity: (velocity * 100.0).round() / 100.0,
                authors,
                bug_fix_commits,
                bug_fix_ratio: (bug_fix_ratio * 100.0).round() / 100.0,
                test_co_change_commits,
                test_co_change_ratio: (test_co_change_ratio * 100.0).round() / 100.0,
                last_touched,
                coverage,
                complexity_norm: (complexity_norm * 1000.0).round() / 1000.0,
                velocity_norm: (velocity_norm * 1000.0).round() / 1000.0,
                score: score_rounded,
                quadrant,
                complexity_delta: 0,
                complexity_delta_pct: None,
                complexity_velocity: 0.0,
                complexity_velocity_norm: 0.0,
                complexity_drift_per_commit: 0.0,
                trajectory: Trajectory::Steady,
                complexity_series: Vec::new(),
                functions: Vec::new(),
                coupled_files: Vec::new(),
                coupled_tests: Vec::new(),
            }
        })
        .collect();

    hotspots.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.cognitive.cmp(&a.cognitive))
            .then_with(|| a.path.cmp(&b.path))
    });
    hotspots
}

/// Compute exposure-aware recency-weighted linear slope `v_C(f)` (cognitive points per 30 days).
/// Requires at least 24 hours of observed history so same-day bursts do not extrapolate wildly.
pub fn compute_complexity_velocity(
    series: &[ComplexityPoint],
    half_life_days: f64,
    now_ts: i64,
) -> (i32, Option<f64>, f64) {
    if series.len() < 2 {
        return (0, None, 0.0);
    }
    let c_start = series[0].cognitive as i32;
    let c_end = series[series.len() - 1].cognitive as i32;
    let delta = c_end - c_start;
    let delta_pct = if c_start > 0 {
        Some(((delta as f64 / c_start as f64) * 1000.0).round() / 10.0)
    } else {
        None
    };

    let span_days = ((series[series.len() - 1].ts - series[0].ts).max(0) as f64) / 86_400.0;
    if span_days < 1.0 {
        return (delta, delta_pct, 0.0);
    }

    let hl = half_life_days.max(1.0);
    let t0 = series[0].ts as f64;
    let mut sum_w = 0.0_f64;
    let mut sum_wt = 0.0_f64;
    let mut sum_wc = 0.0_f64;

    let points: Vec<(f64, f64, f64)> = series
        .iter()
        .map(|p| {
            let t_days = (p.ts as f64 - t0) / 86_400.0;
            let age_days = ((now_ts - p.ts).max(0) as f64) / 86_400.0;
            let w = 0.5_f64.powf(age_days / hl);
            let c = p.cognitive as f64;
            sum_w += w;
            sum_wt += w * t_days;
            sum_wc += w * c;
            (w, t_days, c)
        })
        .collect();

    if sum_w <= 0.0 {
        return (delta, delta_pct, 0.0);
    }
    let mean_t = sum_wt / sum_w;
    let mean_c = sum_wc / sum_w;
    let mut cov_tc = 0.0_f64;
    let mut var_t = 0.0_f64;
    for (w, t, c) in points {
        let dt = t - mean_t;
        cov_tc += w * dt * (c - mean_c);
        var_t += w * dt * dt;
    }

    let slope_per_30d = if var_t > 1e-6 {
        (cov_tc / var_t) * 30.0
    } else {
        0.0
    };
    (delta, delta_pct, (slope_per_30d * 100.0).round() / 100.0)
}

/// Attach complexity trajectory diagnostics (`delta`, `v_C`, `trajectory`, `series`) without
/// mutating base hotspot scores — keeping scores 100% deterministic across `scan`, `explain`,
/// `check`, and `--top` display limits.
pub fn apply_complexity_velocity(
    hotspots: &mut [FileHotspot],
    series_map: &HashMap<String, Vec<ComplexityPoint>>,
    cfg: &Config,
    _coverage_loaded: bool,
    half_life_days: f64,
    now_ts: i64,
) {
    let mut abs_vc_vals = Vec::new();
    for h in hotspots.iter_mut() {
        if let Some(series) = series_map.get(&h.path) {
            let (delta, delta_pct, v_c) = compute_complexity_velocity(series, half_life_days, now_ts);
            h.complexity_delta = delta;
            h.complexity_delta_pct = delta_pct;
            h.complexity_velocity = v_c;
            h.complexity_drift_per_commit =
                ((delta as f64 / h.commits.max(1) as f64) * 100.0).round() / 100.0;
            h.complexity_series = series.clone();
            if v_c.abs() > 0.0 {
                abs_vc_vals.push(v_c.abs());
            }
        }
    }

    let v_scale = percentile(&abs_vc_vals, 0.95).max(COMPLEXITY_VEL_FLOOR);

    for h in hotspots.iter_mut() {
        if h.complexity_series.len() >= 2 {
            let v_c = h.complexity_velocity;
            let v_norm = if v_c == 0.0 {
                0.0
            } else {
                v_c.signum() * log_norm(v_c.abs(), v_scale)
            };
            h.complexity_velocity_norm = (v_norm * 1000.0).round() / 1000.0;
            h.trajectory = classify_trajectory(
                h.complexity_delta,
                h.complexity_delta_pct,
                h.complexity_velocity_norm,
                h.score,
                h.cognitive,
                h.quadrant,
                cfg.policy.hotspot_threshold,
            );
        }
    }
}

pub fn summarize(
    hotspots: &[FileHotspot],
    test_hotspots: &[TestHotspot],
    coverage_loaded: bool,
) -> ScanSummary {
    let mut quadrants = QuadrantCounts::default();
    let mut total_sloc = 0u64;
    let (mut boiling_over, mut early_warnings, mut cooling_down) = (0, 0, 0);
    let (mut cov_tot, mut cov_hit) = (0u64, 0u64);
    let (mut pct_sum, mut cov_files) = (0.0f64, 0usize);

    for h in hotspots {
        total_sloc += h.sloc as u64;
        match h.quadrant {
            Quadrant::HotPotato => quadrants.hot_potato += 1,
            Quadrant::UnprotectedHotPotato => quadrants.unprotected_hot_potato += 1,
            Quadrant::CoveredHotPotato => quadrants.covered_hot_potato += 1,
            Quadrant::HeatingUp => quadrants.heating_up += 1,
            Quadrant::StableComplex => quadrants.stable_complex += 1,
            Quadrant::Healthy => quadrants.healthy += 1,
        }
        match h.trajectory {
            Trajectory::BoilingOver => boiling_over += 1,
            Trajectory::EarlyWarning => early_warnings += 1,
            Trajectory::CoolingDown => cooling_down += 1,
            _ => {}
        }
        if let Some(ref c) = h.coverage {
            cov_files += 1;
            pct_sum += c.percent;
            if c.branches > 0 {
                cov_tot += c.branches;
                cov_hit += c.branches.saturating_sub(c.missed_branches);
            } else if c.stmts > 0 {
                cov_tot += c.stmts;
                cov_hit += c.stmts.saturating_sub(c.missed);
            }
        }
    }

    let overall_coverage_pct = if cov_tot > 0 {
        Some(((cov_hit as f64 / cov_tot as f64) * 1000.0).round() / 10.0)
    } else if cov_files > 0 {
        Some(((pct_sum / cov_files as f64) * 10.0).round() / 10.0)
    } else {
        None
    };

    let flagged_tests = test_hotspots.iter().filter(|t| t.score >= 35.0).count();

    ScanSummary {
        total_files: hotspots.len(),
        total_sloc,
        coverage_loaded,
        overall_coverage_pct,
        boiling_over,
        early_warnings,
        cooling_down,
        flagged_tests,
        quadrants,
    }
}

/// Score churning/mutated test files and golden fixtures using temporal signals
/// (rewrite ratio, solo test mutations, fix-commit edits, prod fan-in) + embedded tree-sitter
/// complexity on code tests, weighted by configured test group gravity.
pub fn score_test_hotspots(
    repo_root: &Path,
    velocity_report: &VelocityReport,
    classifier: &TestClassifier,
    cfg: &Config,
) -> Result<Vec<TestHotspot>> {
    let exclude_globs = cfg.build_exclude_globset()?;
    let mut candidates = Vec::new();
    let mut vels = Vec::new();

    for (path, fv) in &velocity_report.files {
        if exclude_globs.is_match(path) {
            continue;
        }
        let Some(matched) = classifier.classify(path) else {
            continue;
        };
        let full_path = repo_root.join(path);
        if !full_path.is_file() {
            continue;
        }
        // Only evaluate test files with repeat activity (or critical-gravity files with deletions)
        if fv.commits < 2 && !(matched.gravity == TestGravity::Critical && fv.lines_deleted > 0) {
            continue;
        }
        if fv.velocity > 0.0 {
            vels.push(fv.velocity);
        }
        candidates.push((path.clone(), fv, matched));
    }

    let vel_cap = percentile(&vels, 0.95).max(VELOCITY_FLOOR);
    let mut out = Vec::with_capacity(candidates.len());

    for (path, fv, matched) in candidates {
        let total_churn = fv.lines_added + fv.lines_deleted;
        let rewrite_ratio = if total_churn > 0 {
            fv.lines_deleted as f64 / total_churn as f64
        } else {
            0.0
        };
        let solo_ratio = if fv.commits > 0 {
            fv.solo_test_commits as f64 / fv.commits as f64
        } else {
            0.0
        };

        let (sloc, cognitive, max_nesting) = if let Ok(src) = fs::read_to_string(repo_root.join(&path))
        {
            if is_likely_source_file(&path) {
                let fc = analyze::analyze_source(&path, &src);
                (fc.sloc, fc.cognitive, fc.max_nesting)
            } else {
                let lines = src.lines().filter(|l| !l.trim().is_empty()).count() as u32;
                (lines, 0, 0)
            }
        } else {
            (0, 0, 0)
        };

        let (coupled_prod_count, coupled_prod_files) =
            git::coupled_prod_for_test(&path, &velocity_report.commit_files, classifier, 5);

        let vel_norm = log_norm(fv.velocity, vel_cap);
        let complexity_factor = log_norm(cognitive as f64, 40.0);
        let fan_in_factor = log_norm(coupled_prod_count as f64, 10.0);

        // Keep gravity as ordinal review priority rather than inflating the evidence score.
        let intensity = (0.40 * rewrite_ratio
            + 0.30 * solo_ratio
            + 0.20 * complexity_factor
            + 0.10 * fan_in_factor)
            .clamp(0.0, 1.0);

        let score_rounded = risk_to_display_score((vel_norm * intensity).sqrt());

        let verdict = build_test_verdict(
            &matched.group,
            matched.gravity,
            &matched.why,
            fv.commits,
            rewrite_ratio,
            fv.solo_test_commits,
            fv.bug_fix_commits,
            coupled_prod_count,
            max_nesting,
        );

        out.push(TestHotspot {
            path,
            group: matched.group,
            gravity: matched.gravity,
            why: matched.why,
            sloc,
            cognitive,
            max_nesting,
            commits: fv.commits,
            velocity: (fv.velocity * 100.0).round() / 100.0,
            lines_added: fv.lines_added,
            lines_deleted: fv.lines_deleted,
            rewrite_ratio: (rewrite_ratio * 100.0).round() / 100.0,
            solo_commits: fv.solo_test_commits,
            solo_ratio: (solo_ratio * 100.0).round() / 100.0,
            fix_commits: fv.bug_fix_commits,
            coupled_prod_count,
            coupled_prod_files,
            score: score_rounded,
            verdict,
        });
    }

    // Order by ordinal gravity priority for critical/high groups with activity, then evidence score.
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.gravity.weight().total_cmp(&a.gravity.weight()))
            .then_with(|| b.commits.cmp(&a.commits))
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn build_test_verdict(
    group: &str,
    gravity: TestGravity,
    why: &str,
    commits: u32,
    rewrite_ratio: f64,
    solo_commits: u32,
    fix_commits: u32,
    coupled_prod_count: usize,
    max_nesting: u32,
) -> String {
    let mut signals = Vec::new();
    if gravity.is_high_stakes() && fix_commits > 0 {
        signals.push(format!("edited in {fix_commits} fix commit(s)"));
    }
    if rewrite_ratio >= 0.30 {
        signals.push(format!("{:.0}% deletion share", rewrite_ratio * 100.0));
    }
    if solo_commits >= 2 {
        signals.push(format!("{solo_commits}/{commits} solo test-only edits"));
    } else if solo_commits == 1 && commits <= 3 {
        signals.push("edited without prod changes".into());
    }
    if coupled_prod_count >= 4 {
        signals.push(format!("co-changed across ~{coupled_prod_count} prod files"));
    }
    if max_nesting >= 3 {
        signals.push(format!("branching test logic (d={max_nesting})"));
    }
    if signals.is_empty() {
        format!("[{group}] Mostly additive edits ({commits} commits). {why}")
    } else {
        format!("[{group}] {} — {why}", signals.join(", "))
    }
}

pub fn classify_trajectory(
    delta: i32,
    delta_pct: Option<f64>,
    v_c_norm: f64,
    score: f64,
    cognitive: u32,
    quadrant: Quadrant,
    hotspot_threshold: f64,
) -> Trajectory {
    // Strictly monotonic growth classification:
    // - Positive trend on a high-complexity/critical file -> BoilingOver
    // - Positive trend on a moderate/smaller file -> EarlyWarning
    // - Negative trend -> CoolingDown
    if delta >= 5 && v_c_norm >= 0.20 {
        if score >= hotspot_threshold || cognitive >= 45 {
            Trajectory::BoilingOver
        } else if delta >= 8 || delta_pct.unwrap_or(0.0) >= 40.0 {
            Trajectory::EarlyWarning
        } else {
            Trajectory::Steady
        }
    } else if delta <= -5 && v_c_norm <= -0.15 {
        Trajectory::CoolingDown
    } else if quadrant.is_critical() || quadrant == Quadrant::HeatingUp {
        Trajectory::Chronic
    } else {
        Trajectory::Steady
    }
}

#[allow(clippy::too_many_arguments)]
pub fn classify_quadrant(
    score: f64,
    complexity_norm: f64,
    velocity_norm: f64,
    coverage_pct: Option<f64>,
    coverage_loaded: bool,
    min_safe_pct: f64,
    hotspot_threshold: f64,
    warning_threshold: f64,
) -> Quadrant {
    // Check StableComplex before HeatingUp so high-complexity / near-zero-velocity files
    // are not misclassified as HeatingUp.
    if complexity_norm >= 0.45 && velocity_norm < 0.18 {
        return Quadrant::StableComplex;
    }
    if score >= hotspot_threshold {
        if !coverage_loaded {
            Quadrant::HotPotato
        } else {
            match coverage_pct {
                Some(pct) if pct >= min_safe_pct => Quadrant::CoveredHotPotato,
                _ => Quadrant::UnprotectedHotPotato,
            }
        }
    } else if score >= warning_threshold {
        Quadrant::HeatingUp
    } else {
        Quadrant::Healthy
    }
}

pub fn attach_function_hotspots(
    hotspot: &mut FileHotspot,
    fn_metrics: &[FunctionMetrics],
    fn_vels: &[FunctionVelocity],
) {
    let mut fhs: Vec<FunctionHotspot> = fn_metrics
        .iter()
        .enumerate()
        .map(|(i, fm)| {
            let fv = fn_vels.get(i);
            let commits = fv.map(|v| v.commits).unwrap_or(0);
            let velocity = fv.map(|v| v.velocity).unwrap_or(0.0);
            let bug_fix_ratio = fv.map(|v| v.bug_fix_ratio).unwrap_or(0.0);

            let raw_risk = (log_norm(fm.cognitive as f64, FN_COG_FLOOR) * log_norm(velocity, 5.0)).sqrt();
            let score = risk_to_display_score(raw_risk * (1.0 + ALPHA_BUG_FIX * bug_fix_ratio));

            FunctionHotspot {
                name: fm.name.clone(),
                start_line: fm.start_line,
                end_line: fm.end_line,
                cognitive: fm.cognitive,
                cyclomatic: fm.cyclomatic,
                max_nesting: fm.max_nesting,
                shape: ComplexityShape::classify(fm.cognitive, fm.cyclomatic, fm.max_nesting),
                sloc: fm.sloc,
                commits,
                velocity: (velocity * 100.0).round() / 100.0,
                bug_fix_ratio: (bug_fix_ratio * 100.0).round() / 100.0,
                score,
            }
        })
        .collect();

    fhs.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.cognitive.cmp(&a.cognitive))
            .then_with(|| a.start_line.cmp(&b.start_line))
    });
    hotspot.functions = fhs;
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_pr_check(
    repo_root: &Path,
    base_ref: &str,
    base_commit: &str,
    is_shallow: bool,
    cfg: &Config,
    classifier: &TestClassifier,
    all_hotspots: &[FileHotspot],
    diff_entries: &[DiffEntry],
    advisory: bool,
    allow_bypass: bool,
) -> Result<CheckResult> {
    let exclude_globs = cfg.build_exclude_globset()?;
    let hotspot_map: HashMap<&str, &FileHotspot> =
        all_hotspots.iter().map(|h| (h.path.as_str(), h)).collect();

    let pr_touched_tests = diff_entries.iter().any(|e| {
        if e.status == DiffStatus::Deleted {
            return false;
        }
        if classifier.is_test_artifact(&e.path) {
            return true;
        }
        // Recognize inline Rust unit tests (`#[cfg(test)]`) inside modified `.rs` files
        if e.path.ends_with(".rs")
            && let Ok(src) = fs::read_to_string(repo_root.join(&e.path))
        {
            return src.contains("#[cfg(test)]");
        }
        false
    });

    let mut high_gravity_tests_touched = Vec::new();
    for entry in diff_entries {
        if let Some(m) = classifier.classify(&entry.path)
            && m.gravity.is_high_stakes()
        {
            high_gravity_tests_touched.push(HighGravityTestTouch {
                path: entry.path.clone(),
                group: m.group,
                gravity: m.gravity,
                why: m.why,
            });
        }
    }

    let mut files = Vec::new();
    for entry in diff_entries {
        if entry.status == DiffStatus::Deleted {
            continue;
        }
        let path = &entry.path;
        if !is_likely_source_file(path)
            || (!cfg.include_tests && is_test_file(path))
            || exclude_globs.is_match(path)
        {
            continue;
        }
        let Ok(head_src) = fs::read_to_string(repo_root.join(path)) else {
            continue;
        };
        if is_generated_source(&head_src) {
            continue;
        }
        let head_fc = analyze::analyze_source(path, &head_src);

        let base_path = match &entry.status {
            DiffStatus::Renamed { from } => from.as_str(),
            _ => path.as_str(),
        };
        let base_fc = if entry.status == DiffStatus::Added {
            None
        } else {
            git::read_file_at_ref(repo_root, base_commit, base_path)?
                .map(|src| analyze::analyze_source(path, &src))
        };

        let existing = hotspot_map.get(path.as_str()).copied();
        let hotspot_score = existing.map(|h| h.score).unwrap_or(0.0);
        let quadrant = existing.map(|h| h.quadrant).unwrap_or(Quadrant::Healthy);
        let commits = existing.map(|h| h.commits).unwrap_or(0);

        let (base_cog, fn_deltas) = match &base_fc {
            Some(bfc) => (
                bfc.cognitive,
                compute_function_deltas(&bfc.functions, &head_fc.functions),
            ),
            None => (0, Vec::new()),
        };

        let delta = head_fc.cognitive as i32 - base_cog as i32;
        let was_hot_at_base = base_cog >= 15 && commits >= 3;
        let is_hot = hotspot_score >= cfg.policy.warning_threshold
            || quadrant.is_critical()
            || quadrant == Quadrant::HeatingUp;

        let kind = if base_fc.is_none() {
            FileCheckKind::Clean
        } else if is_hot || (was_hot_at_base && delta <= -cfg.policy.min_complexity_delta) {
            if delta >= cfg.policy.min_complexity_delta {
                FileCheckKind::Regression
            } else if delta <= -cfg.policy.min_complexity_delta {
                FileCheckKind::CooldownWin
            } else {
                FileCheckKind::TouchedHotspot
            }
        } else {
            FileCheckKind::Clean
        };

        files.push(FileCheckResult {
            path: path.clone(),
            kind,
            base_cognitive: base_cog,
            head_cognitive: head_fc.cognitive,
            delta,
            hotspot_score,
            quadrant,
            commits,
            function_deltas: fn_deltas,
        });
    }

    files.sort_by(|a, b| {
        kind_rank(a.kind)
            .cmp(&kind_rank(b.kind))
            .then_with(|| b.hotspot_score.total_cmp(&a.hotspot_score))
            .then_with(|| b.delta.cmp(&a.delta))
    });

    let regressions = files
        .iter()
        .filter(|f| {
            f.kind == FileCheckKind::Regression && f.hotspot_score >= cfg.policy.hotspot_threshold
        })
        .count();

    let (passed, fail_reason) = if advisory || allow_bypass || regressions == 0 {
        (true, None)
    } else {
        (
            false,
            Some(format!(
                "{regressions} critical hotspot(s) increased in complexity (score >= {:.0}, delta >= +{})",
                cfg.policy.hotspot_threshold, cfg.policy.min_complexity_delta
            )),
        )
    };

    Ok(CheckResult {
        base_ref: base_ref.to_string(),
        is_shallow,
        passed,
        fail_reason,
        allow_bypass,
        pr_touched_tests,
        high_gravity_tests_touched,
        files,
    })
}

fn kind_rank(k: FileCheckKind) -> u8 {
    match k {
        FileCheckKind::Regression => 0,
        FileCheckKind::TouchedHotspot => 1,
        FileCheckKind::CooldownWin => 2,
        FileCheckKind::Clean => 3,
    }
}

fn compute_function_deltas(
    base_fns: &[FunctionMetrics],
    head_fns: &[FunctionMetrics],
) -> Vec<FunctionDelta> {
    let base_map: HashMap<&str, &FunctionMetrics> =
        base_fns.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut deltas = Vec::new();
    for hf in head_fns {
        let base_cog = base_map.get(hf.name.as_str()).map(|b| b.cognitive).unwrap_or(0);
        let d = hf.cognitive as i32 - base_cog as i32;
        if d != 0 {
            deltas.push(FunctionDelta {
                name: hf.name.clone(),
                start_line: hf.start_line,
                base_cognitive: base_cog,
                head_cognitive: hf.cognitive,
                delta: d,
            });
        }
    }
    deltas.sort_by_key(|a| std::cmp::Reverse(a.delta));
    deltas
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_geometric_mean_requires_both_signals() {
        assert_eq!(
            classify_quadrant(0.0, 0.85, 0.0, None, false, 50.0, 70.0, 45.0),
            Quadrant::StableComplex
        );
        // Without coverage loaded -> HotPotato (never falsely marked Unprotected!)
        assert_eq!(
            classify_quadrant(82.0, 0.85, 0.80, None, false, 50.0, 70.0, 45.0),
            Quadrant::HotPotato
        );
        assert_eq!(
            classify_quadrant(82.0, 0.85, 0.80, Some(20.0), true, 50.0, 70.0, 45.0),
            Quadrant::UnprotectedHotPotato
        );
        assert_eq!(
            classify_quadrant(82.0, 0.85, 0.80, Some(80.0), true, 50.0, 70.0, 45.0),
            Quadrant::CoveredHotPotato
        );
    }

    #[test]
    fn test_log_norm_bounds() {
        assert_eq!(log_norm(0.0, 40.0), 0.0);
        assert!((log_norm(40.0, 40.0) - 0.5).abs() < 1e-9);
        assert!(log_norm(500.0, 40.0) > 0.5 && log_norm(500.0, 40.0) < 1.0);
        assert!(log_norm(5000.0, 40.0) > log_norm(500.0, 40.0));
    }

    #[test]
    fn test_complexity_velocity_trajectories() {
        let now = 1_800_000_000_i64;
        let day = 86_400_i64;
        let pts = |vals: &[(i64, u32)]| -> Vec<ComplexityPoint> {
            vals.iter()
                .enumerate()
                .map(|(i, (days_ago, cog))| ComplexityPoint {
                    date: format!("2026-10-{:02}", i + 1),
                    ts: now - days_ago * day,
                    commit: format!("sha{i}"),
                    cognitive: *cog,
                    cyclomatic: *cog + 1,
                    sloc: 100,
                })
                .collect()
        };

        let (d_a, pct_a, vc_a) =
            compute_complexity_velocity(&pts(&[(90, 22), (45, 42), (0, 65)]), 90.0, now);
        assert_eq!(d_a, 43);
        assert!(pct_a.unwrap() > 190.0);
        assert!(vc_a > 10.0);

        let (d_b, _, vc_b) =
            compute_complexity_velocity(&pts(&[(90, 110), (45, 85), (0, 65)]), 90.0, now);
        assert_eq!(d_b, -45);
        assert!(vc_b < -10.0);

        let traj_d = classify_trajectory(22, Some(275.0), 0.55, 40.0, 30, Quadrant::Healthy, 70.0);
        assert_eq!(traj_d, Trajectory::EarlyWarning);
    }
}
