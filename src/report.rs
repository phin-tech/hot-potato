use std::fmt::Write as _;

use crate::model::{
    CheckResult, ComplexityPoint, ExplainResult, FileCheckKind, FileCheckResult, FileHotspot,
    Quadrant, ScanResult, Trajectory,
};

pub const PR_COMMENT_MARKER: &str = "<!-- hot-potato-pr-comment -->";
pub const DASHBOARD_MARKER: &str = "<!-- hot-potato-dashboard -->";

pub fn render_unicode_sparkline(series: &[ComplexityPoint]) -> String {
    if series.len() < 2 {
        return String::new();
    }
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let min_v = series.iter().map(|p| p.cognitive).min().unwrap_or(0);
    let max_v = series.iter().map(|p| p.cognitive).max().unwrap_or(0);
    let span = max_v.saturating_sub(min_v);
    series
        .iter()
        .map(|p| {
            if span == 0 {
                BARS[3]
            } else {
                let idx = ((p.cognitive - min_v) as f64 / span as f64 * 7.0).round() as usize;
                BARS[idx.min(7)]
            }
        })
        .collect()
}

pub fn render_scan_table(scan: &ScanResult, top: usize) -> String {
    let mut out = String::new();
    let has_cov = scan.summary.coverage_loaded;
    let _ = writeln!(
        out,
        "🥔 hot-potato scan  (window: {}, half-life: {}, commits: {}, files: {})",
        scan.meta.window,
        scan.meta.half_life,
        scan.meta.total_commits_analyzed,
        scan.summary.total_files
    );
    if scan.meta.skipped_bulk_commits > 0 {
        let _ = writeln!(
            out,
            "   filtered {} bulk commit(s) exceeding max_files_per_commit",
            scan.meta.skipped_bulk_commits
        );
    }
    if scan.meta.downweighted_cleanup_commits > 0 {
        let _ = writeln!(
            out,
            "   down-weighted {} net-deletion/cleanup commit(s)",
            scan.meta.downweighted_cleanup_commits
        );
    }
    if scan.meta.is_shallow {
        let _ = writeln!(
            out,
            "⚠️  WARNING: shallow git clone detected — use fetch-depth: 0 in CI for full velocity"
        );
    }
    if scan.meta.total_commits_analyzed == 0 {
        let _ = writeln!(
            out,
            "ℹ️  No commits in the last {} — try --since 1y or --since 3y to include older history",
            scan.meta.window
        );
    }
    let _ = writeln!(out);

    let shown: Vec<&FileHotspot> = scan.files.iter().take(top).collect();
    if shown.is_empty() {
        let _ = writeln!(out, "No source files matched the scan criteria.");
        return out;
    }

    let col = if has_cov { "COV%" } else { "TST%" };
    let _ = writeln!(
        out,
        "{:<13} {:>5}  {:>5}  {:>4}  {:>5}  {:>5}  FILE",
        "STATUS", "SCORE", "COG", "NEST", "CMTS", col
    );
    let _ = writeln!(out, "{}", "-".repeat(88));

    for h in &shown {
        let mut tags = format!(" [{}]", h.shape.tag(h.max_nesting));
        if h.complexity_series.len() >= 2 {
            let spark = render_unicode_sparkline(&h.complexity_series);
            if matches!(
                h.trajectory,
                Trajectory::BoilingOver | Trajectory::EarlyWarning | Trajectory::CoolingDown
            ) {
                tags.push_str(&format!(
                    " [{} {} ΔC {:+} {}]",
                    h.trajectory.emoji(),
                    h.trajectory.label(),
                    h.complexity_delta,
                    spark
                ));
            } else if !spark.is_empty() {
                tags.push_str(&format!(" [{spark}]"));
            }
        }
        if has_cov && h.commits >= 3 && h.test_co_change_commits == 0 {
            tags.push_str(" [0% test Δ]");
        }

        let status = format!("{} {}", h.quadrant.emoji(), h.quadrant.label());
        let metric_col = if has_cov {
            h.coverage
                .as_ref()
                .map(|c| format!("{:>4.0}%", c.percent))
                .unwrap_or_else(|| "   — ".into())
        } else if h.commits > 0 {
            format!("{:>4.0}%", h.test_co_change_ratio * 100.0)
        } else {
            "   — ".into()
        };
        let _ = writeln!(
            out,
            "{:<13} {:>5.1}  {:>5}  {:>4}  {:>5}  {}  {}{}",
            status, h.score, h.cognitive, h.max_nesting, h.commits, metric_col, h.path, tags
        );

        for f in h.functions.iter().take(2).filter(|f| f.cognitive > 0) {
            let _ = writeln!(
                out,
                "              └─ fn {} (L{}-L{}): cog={}, cyc={}, {}, cmts={}, fn-score={:.1}",
                f.name,
                f.start_line,
                f.end_line,
                f.cognitive,
                f.cyclomatic,
                f.shape.tag(f.max_nesting),
                f.commits,
                f.score
            );
        }
    }

    let q = &scan.summary.quadrants;
    let _ = writeln!(out);
    if has_cov {
        let _ = writeln!(
            out,
            "Summary: 🔴 {} unprotected · 🟠 {} covered hot · 🟡 {} heating up · 🔵 {} stable complex · 🔥 {} boiling · ❄️ {} cooling",
            q.unprotected_hot_potato,
            q.covered_hot_potato,
            q.heating_up,
            q.stable_complex,
            scan.summary.boiling_over,
            scan.summary.cooling_down
        );
    } else {
        let _ = writeln!(
            out,
            "Summary: 🔥 {} hot potato(es) · 🟡 {} heating up · 🔵 {} stable complex · 🔥 {} boiling · ❄️ {} cooling",
            q.hot_potato,
            q.heating_up,
            q.stable_complex,
            scan.summary.boiling_over,
            scan.summary.cooling_down
        );
    }

    let flagged_tests: Vec<_> = scan
        .test_hotspots
        .iter()
        .filter(|t| t.score >= 35.0)
        .take(8)
        .collect();
    if !flagged_tests.is_empty() {
        let _ = writeln!(out, "\n🧪 Test Change & Gravity Watch (top {}):", flagged_tests.len());
        let _ = writeln!(
            out,
            "{:<15} {:>5}  {:>4}  {:>4}  {:>5}  {:>4}  FILE",
            "GROUP", "SCORE", "CMTS", "DEL%", "SOLO", "FAN"
        );
        let _ = writeln!(out, "{}", "-".repeat(88));
        for t in flagged_tests {
            let grp = format!("{} {}", t.gravity.emoji(), truncate(&t.group, 12));
            let _ = writeln!(
                out,
                "{:<15} {:>5.1}  {:>4}  {:>3.0}%  {:>2}/{:<2}  {:>4}  {}  [cog={}, d={}]",
                grp,
                t.score,
                t.commits,
                t.rewrite_ratio * 100.0,
                t.solo_commits,
                t.commits,
                t.coupled_prod_count,
                t.path,
                t.cognitive,
                t.max_nesting
            );
            let _ = writeln!(out, "                └─ {}", t.verdict);
        }
    }
    out
}

pub fn render_scan_markdown(scan: &ScanResult, top: usize) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{DASHBOARD_MARKER}");
    let _ = writeln!(out, "# 🥔 Hot Potato Report\n");
    let _ = writeln!(
        out,
        "> Window: **{}** · Half-life: **{}** · Commits: **{}** · Files: **{}**\n",
        scan.meta.window,
        scan.meta.half_life,
        scan.meta.total_commits_analyzed,
        scan.summary.total_files
    );
    let _ = writeln!(
        out,
        "> **Why refactor hotspots?** Complexity alone isn't worth fixing if nobody touches a file (`🔵 STABLE` = leave alone). Refactoring pays off on files that are *both* complex and frequently edited — especially **`🔥 BOILING OVER`** files getting harder on every PR. Refactor **`🟠 HOT COVERED`** directly; wrap **`🔴 UNPROTECTED`** in tests first.\n"
    );
    if scan.meta.is_shallow {
        let _ = writeln!(
            out,
            "> ⚠️ **Shallow clone detected** — configure `actions/checkout` with `fetch-depth: 0`.\n"
        );
    }

    let _ = writeln!(
        out,
        "| Status | Score | File | Worst Function | Cog / Shape | Trajectory (ΔC) | Commits | Test Δ | Cov |"
    );
    let _ = writeln!(out, "| :--- | ---: | :--- | :--- | :--- | :--- | ---: | ---: | ---: |");

    for h in scan.files.iter().take(top) {
        let worst = h
            .functions
            .first()
            .map(|f| format!("`{}` (L{}, cog {})", f.name, f.start_line, f.cognitive))
            .unwrap_or_else(|| "—".into());
        let spark = render_unicode_sparkline(&h.complexity_series);
        let traj = if h.complexity_series.len() >= 2 {
            format!("{} {:+} `{}`", h.trajectory.emoji(), h.complexity_delta, spark)
        } else {
            "—".into()
        };
        let test_delta = if h.commits > 0 {
            format!("{}/{} ({:.0}%)", h.test_co_change_commits, h.commits, h.test_co_change_ratio * 100.0)
        } else {
            "—".into()
        };
        let cov = h
            .coverage
            .as_ref()
            .map(|c| {
                if h.quadrant == Quadrant::UnprotectedHotPotato {
                    format!("🩸 **{:.0}%**", c.percent)
                } else {
                    format!("{:.0}%", c.percent)
                }
            })
            .unwrap_or_else(|| "—".into());
        let _ = writeln!(
            out,
            "| {} {} | **{:.1}** | `{}` | {} | {} `{}` | {} | {} | {} | {} |",
            h.quadrant.emoji(),
            h.quadrant.label(),
            h.score,
            h.path,
            worst,
            h.cognitive,
            h.shape.tag(h.max_nesting),
            traj,
            h.commits,
            test_delta,
            cov
        );
    }

    let cooling: Vec<&FileHotspot> = scan
        .files
        .iter()
        .filter(|h| h.trajectory == Trajectory::CoolingDown)
        .take(6)
        .collect();
    if !cooling.is_empty() {
        let _ = writeln!(out, "\n### ❄️ Actively Cooling Down\n");
        for h in cooling {
            let spark = render_unicode_sparkline(&h.complexity_series);
            let _ = writeln!(
                out,
                "- `{}`: ΔC **{:+}** ({:+.1} pts/30d) `{}`",
                h.path, h.complexity_delta, h.complexity_velocity, spark
            );
        }
    }

    let flagged_tests: Vec<_> = scan
        .test_hotspots
        .iter()
        .filter(|t| t.score >= 35.0)
        .take(10)
        .collect();
    if !flagged_tests.is_empty() {
        let _ = writeln!(out, "\n### 🧪 Test Change & Gravity Watch\n");
        let _ = writeln!(
            out,
            "| Group | Score | File | Commits | Deletion% | Solo | Prod Fan-In | Signal & Why |"
        );
        let _ = writeln!(out, "| :--- | ---: | :--- | ---: | ---: | ---: | ---: | :--- |");
        for t in flagged_tests {
            let _ = writeln!(
                out,
                "| {} `{}` | **{:.1}** | `{}` | {} | {:.0}% | {}/{} | {} | {} |",
                t.gravity.emoji(),
                t.group,
                t.score,
                t.path,
                t.commits,
                t.rewrite_ratio * 100.0,
                t.solo_commits,
                t.commits,
                t.coupled_prod_count,
                t.verdict
            );
        }
    }
    out
}

pub fn render_check_table(check: &CheckResult) -> String {
    let mut out = String::new();
    let header = if check.passed {
        "🥔 hot-potato check: PASSED"
    } else {
        "🥔 hot-potato check: FAILED"
    };
    let _ = writeln!(out, "{header}  (base: {})", check.base_ref);
    if check.is_shallow {
        let _ = writeln!(out, "⚠️  WARNING: shallow git clone detected");
    }
    if check.allow_bypass {
        let _ = writeln!(out, "🏷️  Bypass applied — gate overridden.");
    }
    if let Some(reason) = &check.fail_reason {
        let _ = writeln!(out, "❌ Policy failure: {reason}");
    }
    let _ = writeln!(out);

    let notable: Vec<_> = check
        .files
        .iter()
        .filter(|f| f.kind != FileCheckKind::Clean)
        .collect();
    if notable.is_empty() && check.high_gravity_tests_touched.is_empty() {
        let _ = writeln!(
            out,
            "✅ No hotspots regressed or touched across {} changed source file(s).",
            check.files.len()
        );
        return out;
    }
    if !check.high_gravity_tests_touched.is_empty() {
        let _ = writeln!(out, "⚖️  High-Gravity Tests Modified (Advisory):");
        for t in &check.high_gravity_tests_touched {
            let _ = writeln!(
                out,
                "   {} [{} / {}] {} — {}",
                t.gravity.emoji(),
                t.group,
                t.gravity.label(),
                t.path,
                t.why
            );
        }
        let _ = writeln!(out);
    }
    let touched_hotspot = notable
        .iter()
        .any(|f| matches!(f.kind, FileCheckKind::Regression | FileCheckKind::TouchedHotspot));
    if touched_hotspot && !check.pr_touched_tests {
        let _ = writeln!(
            out,
            "⚠️  No test files were modified in this diff alongside hotspot changes.\n"
        );
    }

    for f in notable {
        let badge = match f.kind {
            FileCheckKind::Regression => "🔴 REGRESSION",
            FileCheckKind::TouchedHotspot => "🟡 HOTSPOT TOUCHED",
            FileCheckKind::CooldownWin => "🟢 COOLDOWN WIN",
            FileCheckKind::Clean => "✅ CLEAN",
        };
        let _ = writeln!(
            out,
            "{:<18} {}  (score: {:.1}, cog: {} -> {} [{:+}], commits: {})",
            badge, f.path, f.hotspot_score, f.base_cognitive, f.head_cognitive, f.delta, f.commits
        );
        for fd in f.function_deltas.iter().take(4) {
            let _ = writeln!(
                out,
                "                   └─ fn {} (L{}): {} -> {} ({:+})",
                fd.name, fd.start_line, fd.base_cognitive, fd.head_cognitive, fd.delta
            );
        }
    }
    out
}

pub fn render_check_markdown(check: &CheckResult) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{PR_COMMENT_MARKER}");
    let _ = writeln!(
        out,
        "{}\n",
        if check.passed {
            "## 🥔 Hot Potato Check — Passed"
        } else {
            "## 🥔 Hot Potato Check — Action Needed"
        }
    );
    if check.is_shallow {
        let _ = writeln!(
            out,
            "> ⚠️ **Shallow clone detected.** Set `fetch-depth: 0` in `actions/checkout`.\n"
        );
    }
    if check.allow_bypass {
        let _ = writeln!(out, "> 🏷️ Bypass applied — gate overridden for this PR.\n");
    }
    if let Some(reason) = &check.fail_reason {
        let _ = writeln!(out, "> ❌ **Gate failed:** {reason}\n");
    }
    let touched_hotspot = check
        .files
        .iter()
        .any(|f| matches!(f.kind, FileCheckKind::Regression | FileCheckKind::TouchedHotspot));
    if touched_hotspot && !check.pr_touched_tests {
        let _ = writeln!(
            out,
            "> ⚠️ **No test files were updated in this PR** alongside hotspot changes.\n"
        );
    }

    let groups: [(&str, FileCheckKind); 3] = [
        ("### 🔴 Hotspot Regressions", FileCheckKind::Regression),
        ("### 🟡 Touched Existing Hotspots (Advisory)", FileCheckKind::TouchedHotspot),
        ("### 🟢 Cooldown Wins (Complexity Reduced!)", FileCheckKind::CooldownWin),
    ];

    let mut any = false;
    for (heading, kind) in groups {
        let rows: Vec<&FileCheckResult> = check.files.iter().filter(|f| f.kind == kind).collect();
        if rows.is_empty() {
            continue;
        }
        any = true;
        let _ = writeln!(out, "{heading}\n");
        let _ = writeln!(
            out,
            "| File | Score | Cognitive (Base → Head) | Commits | Function Deltas |"
        );
        let _ = writeln!(out, "| :--- | ---: | ---: | ---: | :--- |");
        for f in rows {
            let fns = if f.function_deltas.is_empty() {
                "—".into()
            } else {
                f.function_deltas
                    .iter()
                    .take(3)
                    .map(|d| format!("`{}` ({:+})", d.name, d.delta))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let _ = writeln!(
                out,
                "| `{}` | {} **{:.1}** | {} → {} (**{:+}**) | {} | {} |",
                f.path,
                f.quadrant.emoji(),
                f.hotspot_score,
                f.base_cognitive,
                f.head_cognitive,
                f.delta,
                f.commits,
                fns
            );
        }
        let _ = writeln!(out);
    }

    if !check.high_gravity_tests_touched.is_empty() {
        any = true;
        let _ = writeln!(out, "### ⚖️ High-Gravity Tests Modified (Advisory)\n");
        let _ = writeln!(out, "| Gravity | Group | File | Why It Matters |");
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- |");
        for t in &check.high_gravity_tests_touched {
            let _ = writeln!(
                out,
                "| {} {} | `{}` | `{}` | {} |",
                t.gravity.emoji(),
                t.gravity.label(),
                t.group,
                t.path,
                t.why
            );
        }
        let _ = writeln!(out);
    }

    if !any {
        let _ = writeln!(
            out,
            "✅ None of the {} changed source file(s) introduce hotspot regressions.",
            check.files.len()
        );
    }
    out
}

pub fn render_explain_table(exp: &ExplainResult) -> String {
    let h = &exp.hotspot;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "🥔 hot-potato explain: {}  [{} {} | score {:.1}]",
        h.path,
        h.quadrant.emoji(),
        h.quadrant.label(),
        h.score
    );
    let _ = writeln!(
        out,
        "   Language: {}  |  SLOC: {}  |  Cognitive: {}  |  Cyclomatic: {}  |  Shape: {}",
        h.language, h.sloc, h.cognitive, h.cyclomatic, h.shape.tag(h.max_nesting)
    );
    let cov = h
        .coverage
        .as_ref()
        .map(|c| format!("{:.1}% ({})", c.percent, c.kind))
        .unwrap_or_else(|| "n/a".into());
    let _ = writeln!(
        out,
        "   Commits: {}  |  Velocity: {:.2}  |  Test Co-Change: {}/{} ({:.0}%)  |  Bug-Fix: {}/{} ({:.0}%)  |  Coverage: {}",
        h.commits,
        h.velocity,
        h.test_co_change_commits,
        h.commits,
        h.test_co_change_ratio * 100.0,
        h.bug_fix_commits,
        h.commits,
        h.bug_fix_ratio * 100.0,
        cov
    );
    if !h.authors.is_empty() {
        let _ = writeln!(
            out,
            "   Authors: {}",
            h.authors.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
        );
    }
    if h.complexity_series.len() >= 2 {
        let spark = render_unicode_sparkline(&h.complexity_series);
        let pct = h
            .complexity_delta_pct
            .map(|p| format!(" ({p:+.0}%)"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "   Trajectory: {} {}  |  ΔC: {:+}{}  |  v_C: {:+.1} pts/30d  |  δ_C: {:+.2}/commit  |  {}",
            h.trajectory.emoji(),
            h.trajectory.label(),
            h.complexity_delta,
            pct,
            h.complexity_velocity,
            h.complexity_drift_per_commit,
            spark
        );
    }
    let _ = writeln!(out, "\nWhy refactor?\n   {}", why_refactor(h));

    if !h.functions.is_empty() {
        let _ = writeln!(out, "\nFunction X-Ray:");
        let _ = writeln!(
            out,
            "  {:<28} {:>8}  {:>5}  {:>4}  {:>4}  {:>18}  {:>4}",
            "FUNCTION", "LINES", "SCORE", "COG", "CYC", "SHAPE", "CMTS"
        );
        let _ = writeln!(out, "  {}", "-".repeat(82));
        for f in &h.functions {
            let _ = writeln!(
                out,
                "  {:<28} {:>8}  {:>5.1}  {:>4}  {:>4}  {:>18}  {:>4}",
                truncate(&f.name, 28),
                format!("{}-{}", f.start_line, f.end_line),
                f.score,
                f.cognitive,
                f.cyclomatic,
                f.shape.tag(f.max_nesting),
                f.commits
            );
        }
    }

    if !exp.coupled_tests.is_empty() {
        let _ = writeln!(out, "\nCo-Changed Test Files:");
        for c in &exp.coupled_tests {
            let _ = writeln!(
                out,
                "  • {}  ({} shared commit(s), {:.0}% co-change)",
                c.path,
                c.shared_commits,
                c.coupling_ratio * 100.0
            );
        }
    } else if h.commits > 0 {
        let _ = writeln!(
            out,
            "\nCo-Changed Test Files:\n  None — no test files changed alongside this file in the window."
        );
    }

    if !exp.coupled_files.is_empty() {
        let _ = writeln!(out, "\nTemporally Coupled Source Files:");
        for c in &exp.coupled_files {
            let _ = writeln!(
                out,
                "  • {}  ({} shared commits, {:.0}% co-change)",
                c.path,
                c.shared_commits,
                c.coupling_ratio * 100.0
            );
        }
    }
    out
}

fn truncate(s: &str, max_len: usize) -> String {
    if s.chars().count() <= max_len {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_len.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub fn why_refactor(h: &FileHotspot) -> String {
    let top_fn = h
        .functions
        .first()
        .filter(|f| f.cognitive > 0)
        .map(|f| format!("`{}` (L{}-L{}, cog {}, d={})", f.name, f.start_line, f.end_line, f.cognitive, f.max_nesting));
    let trend = match h.trajectory {
        Trajectory::BoilingOver => format!("and getting harder on recent edits (ΔC {:+})", h.complexity_delta),
        Trajectory::EarlyWarning => format!("and gaining complexity quickly (ΔC {:+})", h.complexity_delta),
        Trajectory::CoolingDown => format!("though trending down (ΔC {:+}) as refactoring lands", h.complexity_delta),
        _ => "with steady complexity".to_string(),
    };
    let cov_str = h
        .coverage
        .as_ref()
        .map(|c| format!("{:.0}% {} coverage", c.percent, c.kind))
        .unwrap_or_else(|| "no test coverage recorded".to_string());

    let mut msg = match h.quadrant {
        Quadrant::UnprotectedHotPotato => {
            let target = top_fn
                .as_deref()
                .map(|t| format!(" Start by wrapping {t} in characterization tests before splitting it."))
                .unwrap_or_else(|| " Add characterization tests before restructuring it.".into());
            format!(
                "High payback, high risk: changed {}× {}, cognitive {} (d={}), with {}. Every edit here risks silent regressions.{}",
                h.commits, trend, h.cognitive, h.max_nesting, cov_str, target
            )
        }
        Quadrant::CoveredHotPotato => {
            let target = top_fn
                .as_deref()
                .map(|t| format!(" Consider decomposing {t} after confirming test assertions cover its branches."))
                .unwrap_or_else(|| " Confirm test assertions exercise the hot paths before refactoring.".into());
            format!(
                "High priority with test coverage: changed {}× {}, cognitive {} (d={}), with {}.{}",
                h.commits, trend, h.cognitive, h.max_nesting, cov_str, target
            )
        }
        Quadrant::HotPotato => {
            let target = top_fn
                .as_deref()
                .map(|t| format!(" Simplifying {t} pays back on every future change."))
                .unwrap_or_else(|| " Simplifying it pays back on every future change.".into());
            format!(
                "Active maintenance tax: changed {}× {}, cognitive {} (d={}).{} (Pass --coverage to check test safety first.)",
                h.commits, trend, h.cognitive, h.max_nesting, target
            )
        }
        Quadrant::HeatingUp => {
            let target = top_fn
                .as_deref()
                .map(|t| format!(" Tightening {t} now is much cheaper than later."))
                .unwrap_or_default();
            format!(
                "Early payback: changed {}× {} (cognitive {}, d={}).{}",
                h.commits, trend, h.cognitive, h.max_nesting, target
            )
        }
        Quadrant::StableComplex => format!(
            "Leave alone for now: high complexity ({}), but barely touched ({} commit(s)). Rewriting quiet, working code creates churn without payback.",
            h.cognitive, h.commits
        ),
        Quadrant::Healthy => "Low risk — manageable complexity and churn. No refactoring needed.".into(),
    };

    if h.shape == crate::model::ComplexityShape::FlatDispatcher && h.quadrant != Quadrant::Healthy {
        msg.push_str(" Note: mostly flat dispatch (low nesting), so it is easier to read than deeply nested state machines of the same score.");
    }
    if h.commits >= 3 && h.test_co_change_commits == 0 {
        msg.push_str(&format!(
            " Zero test files changed across all {} commits — changes are landing without accompanying test updates.",
            h.commits
        ));
    } else if h.commits >= 3 && h.test_co_change_ratio >= 0.6 {
        msg.push_str(&format!(
            " Tests co-changed in {}/{} commits ({:.0}%).",
            h.test_co_change_commits,
            h.commits,
            h.test_co_change_ratio * 100.0
        ));
    }
    if let Some(c) = h.coupled_files.first().filter(|c| c.coupling_ratio >= 0.6) {
        msg.push_str(&format!(
            " Often changes alongside `{}` ({:.0}% co-change) — consider clarifying the boundary between them.",
            c.path,
            c.coupling_ratio * 100.0
        ));
    }
    msg
}
