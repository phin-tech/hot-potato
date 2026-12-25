use anyhow::Result;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::analyze::{self, is_generated_source};
use crate::config::{Config, is_likely_source_file, is_test_file};
use crate::coverage::{FileCoverage, lookup_coverage};
use crate::git::{self, DiffEntry, DiffStatus, VelocityReport};
use crate::model::{
    CheckResult, ComplexityPoint, ComplexityShape, CoverageInfo, FileCheckKind, FileCheckResult,
    FileComplexity, FileHotspot, FunctionDelta, FunctionHotspot, FunctionMetrics,
    FunctionVelocity, Quadrant, QuadrantCounts, ScanSummary, Trajectory,
};

const FILE_COG_FLOOR: f64 = 40.0;
const FN_COG_FLOOR: f64 = 15.0;
const VELOCITY_FLOOR: f64 = 8.0;
const COMPLEXITY_VEL_FLOOR: f64 = 10.0;
const ALPHA_BUG_FIX: f64 = 0.15;
const BETA_COMPLEXITY_VEL: f64 = 0.25;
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

pub fn log_norm(value: f64, cap: f64) -> f64 {
    if value <= 0.0 || cap <= 0.0 {
        return 0.0;
    }
    ((1.0 + value).ln() / (1.0 + cap).ln()).clamp(0.0, 1.0)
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

            let raw_score = 100.0 * (complexity_norm * velocity_norm).sqrt();
            let score = (raw_score
                * (1.0 + ALPHA_BUG_FIX * bug_fix_ratio)
                * coverage_multiplier(coverage.as_ref()))
            .clamp(0.0, 100.0);
            let score_rounded = (score * 10.0).round() / 10.0;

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
                trajectory: if quadrant.is_critical() || quadrant == Quadrant::HeatingUp {
                    Trajectory::Chronic
                } else {
                    Trajectory::Steady
                },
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

/// Compute recency-weighted Complexity Velocity `v_C(f)` (cognitive points per 30 days).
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
    } else if delta > 0 {
        Some(100.0)
    } else {
        None
    };

    let month_secs = 30.0 * 86_400.0;
    let min_dt_months = 1.0 / 30.0;
    let hl = half_life_days.max(1.0);
    let (mut num, mut den) = (0.0_f64, 0.0_f64);

    for pair in series.windows(2) {
        let dc = pair[1].cognitive as f64 - pair[0].cognitive as f64;
        let dt_months = ((pair[1].ts - pair[0].ts).max(0) as f64 / month_secs).max(min_dt_months);
        let mid_ts = (pair[1].ts + pair[0].ts) as f64 / 2.0;
        let age_days = ((now_ts as f64 - mid_ts).max(0.0)) / 86_400.0;
        let w = 0.5_f64.powf(age_days / hl);
        num += w * dc;
        den += w * dt_months;
    }

    let v_c = if den > 0.0 { num / den } else { 0.0 };
    (delta, delta_pct, (v_c * 100.0).round() / 100.0)
}

pub fn apply_complexity_velocity(
    hotspots: &mut [FileHotspot],
    series_map: &HashMap<String, Vec<ComplexityPoint>>,
    cfg: &Config,
    coverage_loaded: bool,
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

    let v_cap = percentile(&abs_vc_vals, 0.95).max(COMPLEXITY_VEL_FLOOR);
    let denom = (1.0 + v_cap).ln();

    for h in hotspots.iter_mut() {
        if h.complexity_series.len() >= 2 {
            let v_c = h.complexity_velocity;
            let v_norm = if v_c == 0.0 {
                0.0
            } else {
                (v_c.signum() * (1.0 + v_c.abs()).ln() / denom).clamp(-1.0, 1.0)
            };
            h.complexity_velocity_norm = (v_norm * 1000.0).round() / 1000.0;

            let raw_score = 100.0 * (h.complexity_norm * h.velocity_norm).sqrt();
            let traj_mult = (1.0 + BETA_COMPLEXITY_VEL * v_norm).clamp(0.5, 1.5);
            let unified = (raw_score
                * (1.0 + ALPHA_BUG_FIX * h.bug_fix_ratio)
                * traj_mult
                * coverage_multiplier(h.coverage.as_ref()))
            .clamp(0.0, 100.0);
            h.score = (unified * 10.0).round() / 10.0;

            h.quadrant = classify_quadrant(
                h.score,
                h.complexity_norm,
                h.velocity_norm,
                h.coverage.as_ref().map(|c| c.percent),
                coverage_loaded,
                cfg.coverage.min_safe_pct,
                cfg.policy.hotspot_threshold,
                cfg.policy.warning_threshold,
            );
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

    hotspots.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.cognitive.cmp(&a.cognitive))
            .then_with(|| a.path.cmp(&b.path))
    });
}

pub fn summarize(hotspots: &[FileHotspot], coverage_loaded: bool) -> ScanSummary {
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

    ScanSummary {
        total_files: hotspots.len(),
        total_sloc,
        coverage_loaded,
        overall_coverage_pct,
        boiling_over,
        early_warnings,
        cooling_down,
        quadrants,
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
    if delta >= 5 && v_c_norm >= 0.25 {
        if score >= hotspot_threshold || cognitive >= 45 {
            Trajectory::BoilingOver
        } else if delta_pct.unwrap_or(0.0) >= 50.0 || delta >= 10 {
            Trajectory::EarlyWarning
        } else {
            Trajectory::BoilingOver
        }
    } else if delta <= -5 && v_c_norm <= -0.20 {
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
    } else if complexity_norm >= 0.65 && velocity_norm < 0.25 {
        Quadrant::StableComplex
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

            let raw = 100.0 * (log_norm(fm.cognitive as f64, FN_COG_FLOOR) * log_norm(velocity, 5.0)).sqrt();
            let score = ((raw * (1.0 + ALPHA_BUG_FIX * bug_fix_ratio)).min(100.0) * 10.0).round() / 10.0;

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
    all_hotspots: &[FileHotspot],
    diff_entries: &[DiffEntry],
    advisory: bool,
    allow_bypass: bool,
) -> Result<CheckResult> {
    let exclude_globs = cfg.build_exclude_globset()?;
    let hotspot_map: HashMap<&str, &FileHotspot> =
        all_hotspots.iter().map(|h| (h.path.as_str(), h)).collect();

    let pr_touched_tests = diff_entries
        .iter()
        .any(|e| e.status != DiffStatus::Deleted && is_test_file(&e.path));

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
        assert!((log_norm(40.0, 40.0) - 1.0).abs() < 1e-9);
        assert_eq!(log_norm(500.0, 40.0), 1.0);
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
