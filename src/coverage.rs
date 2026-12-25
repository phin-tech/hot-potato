use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct FileCoverage {
    pub percent: f64,
    pub kind: String,
    pub stmts: u64,
    pub missed: u64,
    pub branches: u64,
    pub missed_branches: u64,
}

/// Load coverage overlay from the 3 universal formats covering Jest/Vitest, pytest, Rust, and Go:
/// - `lcov.info` (Jest, Vitest, pytest-cov, cargo-llvm-cov, tarpaulin)
/// - `coverage.json` (`pytest-cov` / `coverage.py`, and Jest/Vitest `coverage-summary.json`)
/// - Go `cover.out` (`go test -coverprofile=cover.out`)
pub fn load_coverage(path: &Path, repo_root: &Path) -> Result<HashMap<String, FileCoverage>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read coverage file {}", path.display()))?;
    let trimmed = raw.trim_start();
    let root_str = repo_root.to_string_lossy().replace('\\', "/");
    let root_prefix = format!("{}/", root_str.trim_end_matches('/'));

    let raw_map = if trimmed.starts_with('{') {
        parse_json_coverage(trimmed)?
    } else if trimmed.starts_with("mode:") {
        parse_go_coverprofile(trimmed)
    } else {
        parse_lcov_normalized(trimmed, &root_prefix)
    };

    Ok(raw_map
        .into_iter()
        .map(|(k, v)| {
            let mut p = k.replace('\\', "/");
            if let Some(stripped) = p.strip_prefix(&root_prefix) {
                p = stripped.to_string();
            }
            (p.trim_start_matches("./").to_string(), v)
        })
        .collect())
}

pub fn lookup_coverage<'a>(
    map: &'a HashMap<String, FileCoverage>,
    rel_path: &str,
) -> Option<&'a FileCoverage> {
    if let Some(c) = map.get(rel_path) {
        return Some(c);
    }
    let suffix = format!("/{rel_path}");
    let mut matches: Vec<(&String, &FileCoverage)> = map
        .iter()
        .filter(|(k, _)| k.ends_with(&suffix))
        .collect();
    // Deterministic lookup: prefer shortest path (closest match) then lexical tie-break
    matches.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(b.0)));
    matches.first().map(|(_, v)| *v)
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

#[derive(Default)]
struct LcovAcc {
    da_lines: HashMap<u64, bool>,
    brda_branches: HashMap<(u64, String, String), bool>,
    summary_lf: u64,
    summary_lh: u64,
    summary_brf: u64,
    summary_brh: u64,
}

fn normalize_cov_path(raw: &str, root_prefix: &str) -> String {
    let mut p = raw.trim().replace('\\', "/");
    if !root_prefix.is_empty()
        && let Some(stripped) = p.strip_prefix(root_prefix)
    {
        p = stripped.to_string();
    }
    p.trim_start_matches("./").to_string()
}

#[cfg(test)]
fn parse_lcov(raw: &str) -> HashMap<String, FileCoverage> {
    parse_lcov_normalized(raw, "")
}

/// Parse LCOV while merging multiple `SF:` records for the same file (common in Elixir
/// multi-module `.ex` files and concatenated multi-suite LCOV reports).
fn parse_lcov_normalized(raw: &str, root_prefix: &str) -> HashMap<String, FileCoverage> {
    let mut accs: HashMap<String, LcovAcc> = HashMap::new();
    let mut cur_file: Option<String> = None;
    let mut rec_da: Vec<(u64, bool)> = Vec::new();
    let mut rec_brda: Vec<((u64, String, String), bool)> = Vec::new();
    let (mut rec_lf, mut rec_lh, mut rec_brf, mut rec_brh) = (0u64, 0u64, 0u64, 0u64);

    let flush_record = |accs: &mut HashMap<String, LcovAcc>,
                        file: String,
                        rec_da: &mut Vec<(u64, bool)>,
                        rec_brda: &mut Vec<((u64, String, String), bool)>,
                        rec_lf: u64,
                        rec_lh: u64,
                        rec_brf: u64,
                        rec_brh: u64| {
        let entry = accs.entry(file).or_default();
        if !rec_da.is_empty() {
            for (line_no, hit) in rec_da.drain(..) {
                let slot = entry.da_lines.entry(line_no).or_insert(false);
                *slot |= hit;
            }
        } else if rec_lf > 0 {
            entry.summary_lf += rec_lf;
            entry.summary_lh += rec_lh.min(rec_lf);
        }
        if !rec_brda.is_empty() {
            for (key, hit) in rec_brda.drain(..) {
                let slot = entry.brda_branches.entry(key).or_insert(false);
                *slot |= hit;
            }
        } else if rec_brf > 0 {
            entry.summary_brf += rec_brf;
            entry.summary_brh += rec_brh.min(rec_brf);
        }
    };

    for line in raw.lines() {
        let l = line.trim();
        if let Some(sf) = l.strip_prefix("SF:") {
            cur_file = Some(normalize_cov_path(sf, root_prefix));
            rec_da.clear();
            rec_brda.clear();
            (rec_lf, rec_lh, rec_brf, rec_brh) = (0, 0, 0, 0);
        } else if let Some(v) = l.strip_prefix("DA:") {
            let mut parts = v.split(',');
            if let (Some(ln), Some(hits)) = (parts.next(), parts.next())
                && let Ok(line_no) = ln.trim().parse::<u64>()
            {
                let count = hits.trim().parse::<u64>().unwrap_or(0);
                rec_da.push((line_no, count > 0));
            }
        } else if let Some(v) = l.strip_prefix("BRDA:") {
            let mut parts = v.split(',');
            if let (Some(ln), Some(blk), Some(br), Some(taken)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
                && let Ok(line_no) = ln.trim().parse::<u64>()
            {
                let hit = taken.trim().parse::<u64>().map(|n| n > 0).unwrap_or(false);
                rec_brda.push(((line_no, blk.trim().to_string(), br.trim().to_string()), hit));
            }
        } else if let Some(v) = l.strip_prefix("LF:") {
            rec_lf = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = l.strip_prefix("LH:") {
            rec_lh = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = l.strip_prefix("BRF:") {
            rec_brf = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = l.strip_prefix("BRH:") {
            rec_brh = v.trim().parse().unwrap_or(0);
        } else if l == "end_of_record"
            && let Some(file) = cur_file.take()
        {
            flush_record(
                &mut accs,
                file,
                &mut rec_da,
                &mut rec_brda,
                rec_lf,
                rec_lh,
                rec_brf,
                rec_brh,
            );
        }
    }

    let mut map = HashMap::new();
    for (file, acc) in accs {
        let lf = acc.da_lines.len() as u64 + acc.summary_lf;
        let lh = acc.da_lines.values().filter(|&&c| c).count() as u64 + acc.summary_lh;
        let brf = acc.brda_branches.len() as u64 + acc.summary_brf;
        let brh = acc.brda_branches.values().filter(|&&c| c).count() as u64 + acc.summary_brh;

        // Skip empty records with zero executable lines and zero branches (unknown, not 100%)
        if brf == 0 && lf == 0 {
            continue;
        }
        let (kind, pct) = if brf > 0 {
            ("branch".to_string(), (brh as f64 / brf as f64) * 100.0)
        } else {
            ("line".to_string(), (lh as f64 / lf as f64) * 100.0)
        };
        map.insert(
            file,
            FileCoverage {
                percent: round1(pct),
                kind,
                stmts: lf,
                missed: lf.saturating_sub(lh),
                branches: brf,
                missed_branches: brf.saturating_sub(brh),
            },
        );
    }
    map
}

fn parse_json_coverage(raw: &str) -> Result<HashMap<String, FileCoverage>> {
    let v: Value = serde_json::from_str(raw).context("failed to parse coverage JSON")?;
    let mut map = HashMap::new();

    // Python `coverage.py` / `pytest-cov` JSON
    if let Some(files_obj) = v.get("files").and_then(|f| f.as_object()) {
        for (path, entry) in files_obj {
            if let Some(s) = entry.get("summary") {
                let nb = s.get("num_branches").and_then(|x| x.as_u64()).unwrap_or(0);
                let cb = s
                    .get("covered_branches")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let ns = s.get("num_statements").and_then(|x| x.as_u64()).unwrap_or(0);
                let cl = s.get("covered_lines").and_then(|x| x.as_u64()).unwrap_or(0);
                let (kind, pct) = if nb > 0 {
                    ("branch".to_string(), (cb as f64 / nb as f64) * 100.0)
                } else if let Some(p) = s.get("percent_covered").and_then(|x| x.as_f64()) {
                    ("line".to_string(), p)
                } else if ns > 0 {
                    ("line".to_string(), (cl as f64 / ns as f64) * 100.0)
                } else {
                    ("line".to_string(), 100.0)
                };
                map.insert(
                    path.clone(),
                    FileCoverage {
                        percent: round1(pct),
                        kind,
                        stmts: ns,
                        missed: ns.saturating_sub(cl),
                        branches: nb,
                        missed_branches: nb.saturating_sub(cb),
                    },
                );
            }
        }
        return Ok(map);
    }

    // Node/TS Jest/Vitest/Istanbul `coverage-summary.json`
    if let Some(root_obj) = v.as_object() {
        for (path, entry) in root_obj {
            if path == "total" || path == "meta" {
                continue;
            }
            let b = entry.get("branches");
            let l = entry.get("lines").or_else(|| entry.get("statements"));
            let bt = b.and_then(|x| x.get("total")).and_then(|x| x.as_u64()).unwrap_or(0);
            let bc = b.and_then(|x| x.get("covered")).and_then(|x| x.as_u64()).unwrap_or(0);
            let lt = l.and_then(|x| x.get("total")).and_then(|x| x.as_u64()).unwrap_or(0);
            let lc = l.and_then(|x| x.get("covered")).and_then(|x| x.as_u64()).unwrap_or(0);

            let (kind, pct) = if bt > 0 {
                let p = b
                    .and_then(|x| x.get("pct"))
                    .and_then(|x| x.as_f64())
                    .unwrap_or((bc as f64 / bt as f64) * 100.0);
                ("branch".to_string(), p)
            } else if lt > 0 {
                let p = l
                    .and_then(|x| x.get("pct"))
                    .and_then(|x| x.as_f64())
                    .unwrap_or((lc as f64 / lt as f64) * 100.0);
                ("line".to_string(), p)
            } else {
                continue;
            };
            map.insert(
                path.clone(),
                FileCoverage {
                    percent: round1(pct),
                    kind,
                    stmts: lt,
                    missed: lt.saturating_sub(lc),
                    branches: bt,
                    missed_branches: bt.saturating_sub(bc),
                },
            );
        }
    }
    Ok(map)
}

fn parse_go_coverprofile(raw: &str) -> HashMap<String, FileCoverage> {
    let mut totals: HashMap<String, (u64, u64)> = HashMap::new();
    for line in raw.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with("mode:") {
            continue;
        }
        let parts: Vec<&str> = l.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let Some((file, _)) = parts[0].split_once(':') else {
            continue;
        };
        let stmts: u64 = parts[1].parse().unwrap_or(0);
        let count: u64 = parts[2].parse().unwrap_or(0);
        let entry = totals.entry(file.to_string()).or_insert((0, 0));
        entry.1 += stmts;
        if count > 0 {
            entry.0 += stmts;
        }
    }
    totals
        .into_iter()
        .map(|(file, (cov, tot))| {
            let pct = if tot > 0 {
                (cov as f64 / tot as f64) * 100.0
            } else {
                100.0
            };
            (
                file,
                FileCoverage {
                    percent: round1(pct),
                    kind: "line".to_string(),
                    stmts: tot,
                    missed: tot.saturating_sub(cov),
                    branches: 0,
                    missed_branches: 0,
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_lcov_json_and_go() {
        let lcov = "SF:src/a.ts\nLF:10\nLH:8\nBRF:4\nBRH:1\nend_of_record\nSF:src/empty.ts\nLF:0\nLH:0\nend_of_record\n";
        let lm = parse_lcov(lcov);
        assert_eq!(lm["src/a.ts"].percent, 25.0);
        assert_eq!(lm["src/a.ts"].kind, "branch");
        assert!(!lm.contains_key("src/empty.ts"));

        let py = r#"{"files":{"src/b.py":{"summary":{"num_statements":20,"covered_lines":10,"num_branches":10,"covered_branches":3}}}}"#;
        assert_eq!(parse_json_coverage(py).unwrap()["src/b.py"].percent, 30.0);

        let js = r#"{"src/c.ts":{"branches":{"total":10,"covered":6,"pct":60}}}"#;
        assert_eq!(parse_json_coverage(js).unwrap()["src/c.ts"].percent, 60.0);

        let go = "mode: set\ngithub.com/x/y/pkg/d.go:1.1,5.2 4 1\ngithub.com/x/y/pkg/d.go:6.1,9.2 6 0\n";
        let gm = parse_go_coverprofile(go);
        assert_eq!(lookup_coverage(&gm, "pkg/d.go").unwrap().percent, 40.0);
    }

    #[test]
    fn test_parse_lcov_merges_multiple_records_per_file() {
        // Simulates Elixir multi-module `.ex` file (e.g. tools.ex) with two SF: records,
        // plus an overlapping DA line merged from a second test suite.
        let lcov = "\
SF:lib/tools.ex
DA:10,0
DA:11,0
DA:12,1
LF:3
LH:1
end_of_record
SF:./lib/tools.ex
DA:10,2
DA:20,1
DA:21,0
LF:3
LH:2
end_of_record
SF:lib/summary_only.ex
LF:10
LH:4
end_of_record
SF:lib/summary_only.ex
LF:10
LH:6
end_of_record
";
        let lm = parse_lcov(lcov);
        // Unique lines in lib/tools.ex: 10 (covered via 2nd record), 11 (missed), 12 (hit), 20 (hit), 21 (missed) -> 3/5 = 60.0%
        let tools = &lm["lib/tools.ex"];
        assert_eq!(tools.stmts, 5);
        assert_eq!(tools.missed, 2);
        assert_eq!(tools.percent, 60.0);

        // Summary-only duplicate records sum LF/LH: (4+6)/(10+10) = 50.0%
        let sum_only = &lm["lib/summary_only.ex"];
        assert_eq!(sum_only.stmts, 20);
        assert_eq!(sum_only.missed, 10);
        assert_eq!(sum_only.percent, 50.0);
    }
}
