use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::analyze;
use crate::config::{Config, TestClassifier, is_likely_source_file, scopes_match};
use crate::model::{CoupledFile, FileVelocity, FunctionMetrics, FunctionVelocity};

const COMMIT_PREFIX: &str = "HP_COMMIT\x1f";

#[derive(Debug, Clone)]
pub struct VelocityReport {
    pub is_shallow: bool,
    pub total_commits_analyzed: usize,
    pub skipped_bulk_commits: usize,
    pub downweighted_cleanup_commits: usize,
    pub files: HashMap<String, FileVelocity>,
    /// Filtered file lists per commit for temporal coupling analysis
    pub commit_files: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffStatus {
    Added,
    Modified,
    Renamed { from: String },
    Deleted,
}

#[derive(Debug, Clone)]
pub struct DiffEntry {
    pub path: String,
    pub status: DiffStatus,
}

#[derive(Debug, Clone)]
pub struct HistoricalFileCommit {
    pub sha: String,
    pub short_sha: String,
    pub ts: i64,
    pub path_at_commit: String,
}

pub fn repo_root(start: &Path) -> Result<PathBuf> {
    let out = Command::new("git")
        .arg("-C")
        .arg(start)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .context("failed to execute git rev-parse")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("not a git repository (or git failed): {}", stderr.trim());
    }
    let root = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(PathBuf::from(root))
}

pub fn current_commit_and_branch(repo_root: &Path) -> (String, String) {
    let commit = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "uncommitted".to_string());

    let branch = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".to_string());

    (commit, branch)
}

pub fn is_shallow_repo(repo_root: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["rev-parse", "--is-shallow-repository"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "true")
        .unwrap_or(false)
}

pub fn load_blame_ignore_revs(repo_root: &Path) -> HashSet<String> {
    let path = repo_root.join(".git-blame-ignore-revs");
    let Ok(text) = fs::read_to_string(path) else {
        return HashSet::new();
    };
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim().to_ascii_lowercase())
        .filter(|l| l.len() >= 7 && l.chars().all(|c| c.is_ascii_hexdigit()))
        .collect()
}

pub fn is_bug_fix_subject(subject: &str) -> bool {
    let lower = subject.to_ascii_lowercase();
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| {
            matches!(
                tok,
                "fix"
                    | "fixes"
                    | "fixed"
                    | "fixing"
                    | "bug"
                    | "bugfix"
                    | "hotfix"
                    | "revert"
                    | "reverts"
                    | "patch"
                    | "regression"
                    | "crash"
            )
        })
}

/// Parse git numstat rename notation:
/// - `src/{old.ts => new.ts}` -> `Some(("src/old.ts", "src/new.ts"))`
/// - `old/a.go => new/b.go` -> `Some(("old/a.go", "new/b.go"))`
pub fn parse_rename_path(raw: &str) -> Option<(String, String)> {
    if !raw.contains(" => ") {
        return None;
    }
    if let (Some(open), Some(close)) = (raw.find('{'), raw.find('}'))
        && open < close
    {
        let prefix = &raw[..open];
        let inner = &raw[open + 1..close];
        let suffix = &raw[close + 1..];
        let (old_mid, new_mid) = inner.split_once(" => ")?;
        let old_path = clean_joined_path(prefix, old_mid, suffix);
        let new_path = clean_joined_path(prefix, new_mid, suffix);
        return Some((old_path, new_path));
    }
    let (old_path, new_path) = raw.split_once(" => ")?;
    Some((old_path.trim().to_string(), new_path.trim().to_string()))
}

fn clean_joined_path(prefix: &str, mid: &str, suffix: &str) -> String {
    let joined = format!("{prefix}{mid}{suffix}");
    joined.replace("//", "/")
}

struct PendingCommit {
    hash: String,
    ts: i64,
    author: String,
    subject: String,
    body_lower: String,
    /// (path, added, deleted)
    changes: Vec<(String, u64, u64)>,
}

pub fn is_cleanup_commit(total_added: u64, total_deleted: u64, subject: &str) -> bool {
    // Predominantly deletion commit (e.g. deleting dead code / cleanup refactor: deletions > 3 * insertions)
    if total_deleted >= 20 && total_deleted > total_added.saturating_mul(3) {
        return true;
    }
    let lower = subject.to_ascii_lowercase();
    let has_cleanup_word = lower.contains("cleanup")
        || lower.contains("clean up")
        || lower.contains("dead code")
        || lower.contains("remove unused")
        || lower.contains("prune")
        || lower.contains("delete unused");
    has_cleanup_word && total_deleted > total_added
}

pub fn collect_velocity(
    repo_root: &Path,
    cfg: &Config,
    classifier: &TestClassifier,
    now_ts: i64,
) -> Result<VelocityReport> {
    let since_days = cfg.since_days()?;
    let half_life_days = cfg.half_life_days()?;
    let author_globs = cfg.build_author_globset()?;
    let ignore_revs = load_blame_ignore_revs(repo_root);
    let is_shallow = is_shallow_repo(repo_root);

    let cutoff_ts = now_ts - (since_days as i64) * 86_400;
    let after_arg = format!("--after=@{cutoff_ts}");
    let before_arg = format!("--before=@{now_ts}");
    let format_arg = "--format=HP_COMMIT%x1f%H%x1f%ct%x1f%ae%x1f%s%x1f%(trailers:unfold,separator=;)";

    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "log",
            "--no-merges",
            "--numstat",
            "-M",
            &after_arg,
            &before_arg,
            format_arg,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to spawn git log")?;

    let stdout = child.stdout.take().context("missing git log stdout")?;
    let reader = BufReader::new(stdout);

    // Map historical path -> latest canonical path (walking newest -> oldest)
    let mut rename_alias: HashMap<String, String> = HashMap::new();
    let mut files: HashMap<String, FileVelocity> = HashMap::new();
    let mut author_sets: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut commit_files: Vec<Vec<String>> = Vec::new();
    let mut total_commits_analyzed = 0usize;
    let mut skipped_bulk_commits = 0usize;
    let mut downweighted_cleanup_commits = 0usize;
    let ignore_markers: Vec<String> = cfg
        .ignore_commit_markers
        .iter()
        .map(|m| m.to_ascii_lowercase())
        .collect();
    let cleanup_weight = cfg.cleanup_commit_weight.clamp(0.0, 1.0);

    let mut current: Option<PendingCommit> = None;

    let flush_commit = |commit: PendingCommit,
                        files: &mut HashMap<String, FileVelocity>,
                        author_sets: &mut HashMap<String, BTreeSet<String>>,
                        commit_files: &mut Vec<Vec<String>>,
                        total_commits_analyzed: &mut usize,
                        skipped_bulk_commits: &mut usize,
                        downweighted_cleanup_commits: &mut usize| {
        if commit.changes.is_empty() {
            return;
        }
        let hash_lower = commit.hash.to_ascii_lowercase();
        if ignore_revs
            .iter()
            .any(|ig| hash_lower.starts_with(ig.as_str()))
        {
            return;
        }
        if author_globs.is_match(commit.author.to_ascii_lowercase()) {
            return;
        }
        if ignore_markers
            .iter()
            .any(|m| !m.is_empty() && commit.body_lower.contains(m.as_str()))
        {
            return;
        }
        if cfg.max_files_per_commit > 0 && commit.changes.len() > cfg.max_files_per_commit {
            *skipped_bulk_commits += 1;
            return;
        }

        *total_commits_analyzed += 1;
        let age_days = ((now_ts - commit.ts).max(0) as f64) / 86_400.0;
        let base_weight = 0.5_f64.powf(age_days / half_life_days);
        let total_added: u64 = commit.changes.iter().map(|(_, a, _)| *a).sum();
        let total_deleted: u64 = commit.changes.iter().map(|(_, _, d)| *d).sum();
        let is_cleanup = is_cleanup_commit(total_added, total_deleted, &commit.subject);
        if is_cleanup {
            *downweighted_cleanup_commits += 1;
        }
        let commit_weight = if is_cleanup {
            base_weight * cleanup_weight
        } else {
            base_weight
        };
        let is_fix = is_bug_fix_subject(&commit.subject);
        let test_paths_in_commit: Vec<String> = commit
            .changes
            .iter()
            .filter(|(p, _, _)| classifier.is_test_artifact(p))
            .map(|(p, _, _)| p.clone())
            .collect();
        let commit_has_prod = commit
            .changes
            .iter()
            .any(|(p, _, _)| !classifier.is_test_artifact(p) && is_likely_source_file(p));

        let mut seen_in_commit = HashSet::new();
        let mut c_paths = Vec::with_capacity(commit.changes.len());
        for (path, added, deleted) in commit.changes {
            if !seen_in_commit.insert(path.clone()) {
                continue;
            }
            c_paths.push(path.clone());

            // Also down-weight pure deletion edits on individual files
            let file_weight = if !is_cleanup && added == 0 && deleted > 0 {
                commit_weight * cleanup_weight
            } else {
                commit_weight
            };

            let entry = files.entry(path.clone()).or_insert_with(|| FileVelocity {
                path: path.clone(),
                ..Default::default()
            });
            entry.commits += 1;
            entry.velocity += file_weight;
            entry.lines_added += added;
            entry.lines_deleted += deleted;
            if is_fix {
                entry.bug_fix_commits += 1;
            }
            if classifier.is_test_artifact(&path) {
                if !commit_has_prod {
                    entry.solo_test_commits += 1;
                }
            } else if test_paths_in_commit.iter().any(|tp| scopes_match(&path, tp)) {
                entry.test_co_change_commits += 1;
            }
            if commit.ts > entry.last_commit_ts {
                entry.last_commit_ts = commit.ts;
            }
            if !commit.author.is_empty() {
                author_sets
                    .entry(path)
                    .or_default()
                    .insert(commit.author.clone());
            }
        }
        // Keep all eligible commits (including single-file commits) so temporal coupling
        // denominators reflect true total commits rather than only multi-file commits.
        if !c_paths.is_empty() {
            commit_files.push(c_paths);
        }
    };

    for line_res in reader.lines() {
        let line = line_res.context("error reading git log output")?;
        if let Some(rest) = line.strip_prefix(COMMIT_PREFIX) {
            if let Some(prev) = current.take() {
                flush_commit(
                    prev,
                    &mut files,
                    &mut author_sets,
                    &mut commit_files,
                    &mut total_commits_analyzed,
                    &mut skipped_bulk_commits,
                    &mut downweighted_cleanup_commits,
                );
            }
            let parts: Vec<&str> = rest.splitn(5, '\x1f').collect();
            if parts.len() >= 4 {
                let hash = parts[0].to_string();
                let ts = parts[1].parse::<i64>().unwrap_or(now_ts);
                let author = parts[2].trim().to_string();
                let subject = parts[3].to_string();
                let trailers = parts.get(4).copied().unwrap_or("");
                let body_lower = format!("{} {}", subject, trailers).to_ascii_lowercase();
                current = Some(PendingCommit {
                    hash,
                    ts,
                    author,
                    subject,
                    body_lower,
                    changes: Vec::new(),
                });
            }
        } else if !line.trim().is_empty()
            && let Some(commit) = current.as_mut()
        {
            // numstat format: <added>\t<deleted>\t<path>
            let mut parts = line.splitn(3, '\t');
            let (Some(a_str), Some(d_str), Some(raw_path)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            // Binary files show "-" for added/deleted
            let added = a_str.parse::<u64>().unwrap_or(0);
            let deleted = d_str.parse::<u64>().unwrap_or(0);

            let canonical = if let Some((old_p, new_p)) = parse_rename_path(raw_path) {
                let latest = rename_alias
                    .get(&new_p)
                    .cloned()
                    .unwrap_or_else(|| new_p.clone());
                rename_alias.insert(old_p, latest.clone());
                latest
            } else {
                rename_alias
                    .get(raw_path)
                    .cloned()
                    .unwrap_or_else(|| raw_path.to_string())
            };

            commit.changes.push((canonical, added, deleted));
        }
    }

    if let Some(last) = current.take() {
        flush_commit(
            last,
            &mut files,
            &mut author_sets,
            &mut commit_files,
            &mut total_commits_analyzed,
            &mut skipped_bulk_commits,
            &mut downweighted_cleanup_commits,
        );
    }

    let status = child.wait().context("failed waiting for git log")?;
    if !status.success() {
        // Empty repo (no commits yet) returns exit code 128; handle gracefully.
        let mut stderr = String::new();
        if let Some(mut err_pipe) = child.stderr {
            use std::io::Read;
            let _ = err_pipe.read_to_string(&mut stderr);
        }
        if !stderr.contains("does not have any commits yet") {
            bail!("git log failed: {}", stderr.trim());
        }
    }

    for (path, fv) in &mut files {
        if let Some(authors) = author_sets.remove(path) {
            fv.authors = authors.into_iter().collect();
        }
        if fv.commits > 0 {
            fv.bug_fix_ratio = fv.bug_fix_commits as f64 / fv.commits as f64;
            fv.test_co_change_ratio = fv.test_co_change_commits as f64 / fv.commits as f64;
        }
    }

    Ok(VelocityReport {
        is_shallow,
        total_commits_analyzed,
        skipped_bulk_commits,
        downweighted_cleanup_commits,
        files,
        commit_files,
    })
}

/// Stage 2: Function-level X-Ray using historical AST identity.
/// For each targeted file (in parallel), parses eligible historical revisions with embedded
/// tree-sitter and attributes commit velocity to a function only when that function's own
/// source body changed (or was introduced) in that revision — immune to line-number drift.
pub fn collect_function_velocity(
    repo_root: &Path,
    cfg: &Config,
    now_ts: i64,
    targets: &HashMap<String, Vec<FunctionMetrics>>,
) -> Result<HashMap<String, Vec<FunctionVelocity>>> {
    if targets.is_empty() {
        return Ok(HashMap::new());
    }

    let since_days = cfg.since_days()?;
    let half_life_days = cfg.half_life_days()?;
    let author_globs = cfg.build_author_globset()?;
    let ignore_revs = load_blame_ignore_revs(repo_root);
    let ignore_markers: Vec<String> = cfg
        .ignore_commit_markers
        .iter()
        .map(|m| m.to_ascii_lowercase())
        .collect();

    let entries: Vec<(&String, &Vec<FunctionMetrics>)> = targets.iter().collect();
    let per_file: Vec<(String, Vec<FunctionVelocity>)> = entries
        .par_iter()
        .map(|(path, head_fns)| {
            let fvs = compute_file_function_velocity_ast(
                repo_root,
                path,
                head_fns,
                since_days,
                half_life_days,
                now_ts,
                &author_globs,
                &ignore_revs,
                &ignore_markers,
            );
            ((*path).clone(), fvs)
        })
        .collect();

    Ok(per_file.into_iter().collect())
}

#[allow(clippy::too_many_arguments)]
fn compute_file_function_velocity_ast(
    repo_root: &Path,
    rel_path: &str,
    head_fns: &[FunctionMetrics],
    since_days: u64,
    half_life_days: f64,
    now_ts: i64,
    author_globs: &globset::GlobSet,
    ignore_revs: &HashSet<String>,
    ignore_markers: &[String],
) -> Vec<FunctionVelocity> {
    let mut fvs: Vec<FunctionVelocity> = head_fns
        .iter()
        .map(|f| FunctionVelocity {
            name: f.name.clone(),
            start_line: f.start_line,
            end_line: f.end_line,
            ..Default::default()
        })
        .collect();

    if head_fns.is_empty() {
        return fvs;
    }

    let cutoff_ts = now_ts - (since_days as i64) * 86_400;
    let before_arg = format!("--before=@{now_ts}");
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "log",
            "--no-merges",
            "--follow",
            "-n",
            "40",
            &before_arg,
            "--name-only",
            "--format=HP_FN%x1f%H%x1f%ct%x1f%ae%x1f%s%x1f%(trailers:unfold,separator=;)",
            "--",
            rel_path,
        ])
        .output();

    let Ok(out) = out else {
        return fvs;
    };
    if !out.status.success() {
        return fvs;
    }

    struct Rev {
        sha: String,
        ts: i64,
        is_fix: bool,
        eligible: bool,
        path_at_commit: String,
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut revs: Vec<Rev> = Vec::new();
    let mut cur: Option<(String, i64, bool, bool)> = None;
    let mut cur_path: Option<String> = None;

    let flush_rev = |cur: &mut Option<(String, i64, bool, bool)>,
                     cur_path: &mut Option<String>,
                     revs: &mut Vec<Rev>| {
        if let Some((sha, ts, is_fix, eligible)) = cur.take() {
            revs.push(Rev {
                sha,
                ts,
                is_fix,
                eligible,
                path_at_commit: cur_path.take().unwrap_or_else(|| rel_path.to_string()),
            });
        }
    };

    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("HP_FN\x1f") {
            flush_rev(&mut cur, &mut cur_path, &mut revs);
            let parts: Vec<&str> = rest.splitn(5, '\x1f').collect();
            if parts.len() >= 4 {
                let sha = parts[0].to_string();
                let ts = parts[1].parse::<i64>().unwrap_or(now_ts);
                let author = parts[2].trim();
                let subject = parts[3];
                let trailers = parts.get(4).copied().unwrap_or("");
                let body_lower = format!("{subject} {trailers}").to_ascii_lowercase();
                let sha_lower = sha.to_ascii_lowercase();
                let ignored = ignore_revs.iter().any(|ig| sha_lower.starts_with(ig.as_str()))
                    || author_globs.is_match(author.to_ascii_lowercase())
                    || ignore_markers
                        .iter()
                        .any(|m| !m.is_empty() && body_lower.contains(m.as_str()));
                cur = Some((sha, ts, is_bug_fix_subject(subject), !ignored));
            }
        } else if !line.trim().is_empty() && cur.is_some() && cur_path.is_none() {
            cur_path = Some(line.trim().to_string());
        }
    }
    flush_rev(&mut cur, &mut cur_path, &mut revs);

    // Keep commits inside window plus 1 pre-window baseline revision (so first in-window commit
    // is diffed against pre-window state instead of treating every function as newly introduced).
    let mut selected: Vec<Rev> = Vec::new();
    for r in revs {
        if r.ts >= cutoff_ts {
            selected.push(r);
        } else {
            selected.push(r);
            break;
        }
    }
    if selected.is_empty() {
        return fvs;
    }
    selected.reverse(); // chronological: oldest -> newest

    let mut prev_hashes: Option<HashMap<(String, usize), u64>> = None;
    let mut stats: HashMap<(String, usize), (u32, f64, u32)> = HashMap::new();

    for r in selected {
        let Ok(Some(src)) = read_file_at_ref(repo_root, &r.sha, &r.path_at_commit) else {
            continue;
        };
        let fc = analyze::analyze_source(&r.path_at_commit, &src);
        let cur_hashes = hash_functions_by_key(&src, &fc.functions);

        if r.ts >= cutoff_ts && r.eligible {
            let age_days = ((now_ts - r.ts).max(0) as f64) / 86_400.0;
            let weight = 0.5_f64.powf(age_days / half_life_days);

            for (key, hash) in &cur_hashes {
                let changed = match &prev_hashes {
                    None => true,
                    Some(prev) => prev.get(key) != Some(hash),
                };
                if changed {
                    let e = stats.entry(key.clone()).or_insert((0, 0.0, 0));
                    e.0 += 1;
                    e.1 += weight;
                    if r.is_fix {
                        e.2 += 1;
                    }
                }
            }
        }
        prev_hashes = Some(cur_hashes);
    }

    let mut occ_counts: HashMap<&str, usize> = HashMap::new();
    for fv in &mut fvs {
        let idx = {
            let c = occ_counts.entry(fv.name.as_str()).or_insert(0);
            let cur_i = *c;
            *c += 1;
            cur_i
        };
        if let Some((commits, vel, fix_commits)) = stats.get(&(fv.name.clone(), idx)) {
            fv.commits = *commits;
            fv.velocity = *vel;
            fv.bug_fix_commits = *fix_commits;
            if *commits > 0 {
                fv.bug_fix_ratio = *fix_commits as f64 / *commits as f64;
            }
        }
    }
    fvs
}

fn hash_functions_by_key(src: &str, fns: &[FunctionMetrics]) -> HashMap<(String, usize), u64> {
    let lines: Vec<&str> = src.lines().collect();
    let mut occ: HashMap<&str, usize> = HashMap::new();
    let mut map = HashMap::with_capacity(fns.len());
    for f in fns {
        let idx = {
            let c = occ.entry(f.name.as_str()).or_insert(0);
            let cur_i = *c;
            *c += 1;
            cur_i
        };
        let start = f.start_line.saturating_sub(1).min(lines.len());
        let end = f.end_line.min(lines.len());
        let mut hasher = DefaultHasher::new();
        for l in &lines[start..end] {
            l.trim().hash(&mut hasher);
        }
        map.insert((f.name.clone(), idx), hasher.finish());
    }
    map
}

/// Parse `@@ -12,4 +25,7 @@` -> `Some((25, 31))`
/// Parse `@@ -12,4 +25,0 @@` -> `Some((25, 25))`
/// Parse `@@ -12 +25 @@` -> `Some((25, 25))`
#[cfg(test)]
pub fn parse_hunk_new_range(header: &str) -> Option<(usize, usize)> {
    let plus_idx = header.find('+')?;
    let after_plus = &header[plus_idx + 1..];
    let token = after_plus.split_whitespace().next()?;
    let (start_s, count_s) = match token.split_once(',') {
        Some((s, c)) => (s, Some(c)),
        None => (token, None),
    };
    let start = start_s.parse::<usize>().ok()?.max(1);
    let count = match count_s {
        Some(c) => c.parse::<usize>().ok()?,
        None => 1,
    };
    let end = if count == 0 {
        start
    } else {
        start + count - 1
    };
    Some((start, end))
}

/// Resolve the comparison base commit (merge-base if available, else base_ref itself).
pub fn resolve_merge_base(repo_root: &Path, base_ref: &str) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["merge-base", base_ref, "HEAD"])
        .output();
    if let Ok(o) = out
        && o.status.success()
    {
        let sha = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !sha.is_empty() {
            return sha;
        }
    }
    base_ref.to_string()
}

/// List files changed between `base_commit` and the current working tree (including committed branch changes).
pub fn diff_files(repo_root: &Path, base_ref: &str) -> Result<(String, Vec<DiffEntry>)> {
    let base_commit = resolve_merge_base(repo_root, base_ref);
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["diff", "--name-status", "-M", &base_commit])
        .output()
        .context("failed to run git diff")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("git diff against '{}' failed: {}", base_ref, stderr.trim());
    }

    let mut entries = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let code = parts[0];
        if code.starts_with('R') && parts.len() >= 3 {
            entries.push(DiffEntry {
                path: parts[2].to_string(),
                status: DiffStatus::Renamed {
                    from: parts[1].to_string(),
                },
            });
        } else if code.starts_with('A') {
            entries.push(DiffEntry {
                path: parts[1].to_string(),
                status: DiffStatus::Added,
            });
        } else if code.starts_with('D') {
            entries.push(DiffEntry {
                path: parts[1].to_string(),
                status: DiffStatus::Deleted,
            });
        } else {
            entries.push(DiffEntry {
                path: parts[1].to_string(),
                status: DiffStatus::Modified,
            });
        }
    }

    Ok((base_commit, entries))
}

pub fn read_file_at_ref(repo_root: &Path, git_ref: &str, rel_path: &str) -> Result<Option<String>> {
    let spec = format!("{git_ref}:{rel_path}");
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["show", &spec])
        .output()
        .context("failed to execute git show")?;
    if !out.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
}

/// Sample up to `max_samples` chronological historical commits for `rel_path` across `since_days`
/// (including the commit just before the window start as baseline `t_0` when available).
/// Follows renames via `--follow --name-only` so `git show <sha>:<path_at_commit>` always succeeds.
pub fn sample_file_history(
    repo_root: &Path,
    rel_path: &str,
    since_days: u64,
    now_ts: i64,
    max_samples: usize,
) -> Vec<HistoricalFileCommit> {
    let max_k = max_samples.max(2);
    let cutoff_ts = now_ts - (since_days as i64) * 86_400;
    let before_arg = format!("--before=@{now_ts}");

    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "log",
            "--no-merges",
            "--follow",
            "-n",
            "300",
            &before_arg,
            "--name-only",
            "--format=HP_SNAP%x1f%H%x1f%h%x1f%ct",
            "--",
            rel_path,
        ])
        .output();

    let Ok(out) = out else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut in_window: Vec<HistoricalFileCommit> = Vec::new();
    let mut baseline_before: Option<HistoricalFileCommit> = None;

    let mut cur: Option<(String, String, i64)> = None;
    let mut cur_path: Option<String> = None;

    let flush = |cur: &mut Option<(String, String, i64)>,
                 cur_path: &mut Option<String>,
                 in_window: &mut Vec<HistoricalFileCommit>,
                 baseline_before: &mut Option<HistoricalFileCommit>| {
        if let Some((sha, short_sha, ts)) = cur.take() {
            let path_at_commit = cur_path
                .take()
                .unwrap_or_else(|| rel_path.to_string());
            let entry = HistoricalFileCommit {
                sha,
                short_sha,
                ts,
                path_at_commit,
            };
            if ts >= cutoff_ts {
                in_window.push(entry);
            } else if baseline_before.is_none() {
                *baseline_before = Some(entry);
            }
        }
    };

    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("HP_SNAP\x1f") {
            flush(&mut cur, &mut cur_path, &mut in_window, &mut baseline_before);
            if baseline_before.is_some() {
                // We already captured the single commit immediately prior to the window
                break;
            }
            let parts: Vec<&str> = rest.splitn(3, '\x1f').collect();
            if parts.len() == 3
                && let Ok(ts) = parts[2].parse::<i64>()
            {
                cur = Some((parts[0].to_string(), parts[1].to_string(), ts));
            }
        } else if !line.trim().is_empty() && cur.is_some() && cur_path.is_none() {
            cur_path = Some(line.trim().to_string());
        }
    }
    flush(&mut cur, &mut cur_path, &mut in_window, &mut baseline_before);

    if let Some(mut base) = baseline_before {
        // Clamp pre-window baseline timestamp to the window start so years-old baselines
        // represent the file's state entering the observation window instead of diluting slope.
        base.ts = cutoff_ts;
        in_window.push(base);
    }
    if in_window.is_empty() {
        return Vec::new();
    }

    // Reverse to chronological order (oldest -> newest)
    in_window.reverse();
    let t_start = in_window[0].ts;
    let t_end = now_ts.max(in_window[in_window.len() - 1].ts);
    let span = t_end - t_start;

    // Sample fixed calendar boundaries across [t_start, now_ts], carrying forward the latest
    // known commit at each boundary so bursts don't distort slope and inactivity ages out.
    if span < 86_400 {
        // Less than 1 day of observed span: return oldest & newest commit as-is
        if in_window.len() <= max_k {
            return in_window;
        }
        return vec![in_window[0].clone(), in_window[in_window.len() - 1].clone()];
    }

    let mut sampled: Vec<HistoricalFileCommit> = Vec::with_capacity(max_k);
    for slot in 0..max_k {
        let boundary_ts = t_start + ((span as f64) * (slot as f64 / (max_k - 1) as f64)).round() as i64;
        // Latest commit at or before boundary_ts
        let latest = in_window
            .iter()
            .rfind(|c| c.ts <= boundary_ts)
            .unwrap_or(&in_window[0]);
        let mut snap = latest.clone();
        snap.ts = boundary_ts;
        sampled.push(snap);
    }
    sampled
}

pub fn temporal_coupling_split(
    target: &str,
    commit_files: &[Vec<String>],
    classifier: &TestClassifier,
    top_n: usize,
) -> (Vec<CoupledFile>, Vec<CoupledFile>) {
    let mut target_commits = 0u32;
    let mut prod_counts: HashMap<&str, u32> = HashMap::new();
    let mut test_counts: HashMap<&str, u32> = HashMap::new();

    for files in commit_files {
        if files.iter().any(|f| f == target) {
            target_commits += 1;
            for f in files {
                if f == target {
                    continue;
                }
                if classifier.is_test_artifact(f) {
                    if scopes_match(target, f) {
                        *test_counts.entry(f.as_str()).or_default() += 1;
                    }
                } else if is_likely_source_file(f) {
                    *prod_counts.entry(f.as_str()).or_default() += 1;
                }
            }
        }
    }

    if target_commits == 0 {
        return (Vec::new(), Vec::new());
    }

    let build = |counts: HashMap<&str, u32>, min_shared: u32| -> Vec<CoupledFile> {
        let mut coupled: Vec<CoupledFile> = counts
            .into_iter()
            .filter(|(_, shared)| *shared >= min_shared)
            .map(|(path, shared)| CoupledFile {
                path: path.to_string(),
                shared_commits: shared,
                coupling_ratio: shared as f64 / target_commits as f64,
            })
            .collect();
        coupled.sort_by(|a, b| {
            b.shared_commits
                .cmp(&a.shared_commits)
                .then_with(|| b.coupling_ratio.total_cmp(&a.coupling_ratio))
        });
        coupled.truncate(top_n);
        coupled
    };

    (build(prod_counts, 2), build(test_counts, 1))
}

/// For a test artifact, return `(effective_prod_fan_in, top_coupled_prod_files)`.
/// Broad commits are discounted via fractional attribution `1 / |P_c|` so a single
/// 30-file feature commit does not falsely inflate test fan-in.
pub fn coupled_prod_for_test(
    test_path: &str,
    commit_files: &[Vec<String>],
    classifier: &TestClassifier,
    top_n: usize,
) -> (usize, Vec<CoupledFile>) {
    let mut test_commits = 0u32;
    let mut prod_counts: HashMap<&str, u32> = HashMap::new();
    let mut prod_fractional: HashMap<&str, f64> = HashMap::new();

    for files in commit_files {
        if files.iter().any(|f| f == test_path) {
            test_commits += 1;
            let eligible_prods: Vec<&str> = files
                .iter()
                .filter(|f| {
                    f.as_str() != test_path
                        && !classifier.is_test_artifact(f)
                        && is_likely_source_file(f)
                        && scopes_match(f, test_path)
                })
                .map(String::as_str)
                .collect();
            if eligible_prods.is_empty() {
                continue;
            }
            let frac = 1.0 / (eligible_prods.len() as f64);
            for p in eligible_prods {
                *prod_counts.entry(p).or_default() += 1;
                *prod_fractional.entry(p).or_default() += frac;
            }
        }
    }

    if test_commits == 0 {
        return (0, Vec::new());
    }
    // Count prod files with meaningful fractional coupling (>= 0.25) to discount broad commits
    let effective_fan_in = prod_fractional.values().filter(|&&w| w >= 0.25).count();
    let mut coupled: Vec<CoupledFile> = prod_counts
        .into_iter()
        .map(|(path, shared)| CoupledFile {
            path: path.to_string(),
            shared_commits: shared,
            coupling_ratio: shared as f64 / test_commits as f64,
        })
        .collect();
    coupled.sort_by(|a, b| {
        b.shared_commits
            .cmp(&a.shared_commits)
            .then_with(|| b.coupling_ratio.total_cmp(&a.coupling_ratio))
    });
    coupled.truncate(top_n);
    (effective_fan_in, coupled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_rename_path() {
        assert_eq!(
            parse_rename_path("src/{old.ts => new.ts}"),
            Some(("src/old.ts".into(), "src/new.ts".into()))
        );
        assert_eq!(
            parse_rename_path("pkg/{a => b}/file.go"),
            Some(("pkg/a/file.go".into(), "pkg/b/file.go".into()))
        );
        assert_eq!(
            parse_rename_path("old.py => new/dir/new.py"),
            Some(("old.py".into(), "new/dir/new.py".into()))
        );
        assert_eq!(parse_rename_path("src/plain.rs"), None);
    }

    #[test]
    fn test_parse_hunk_new_range() {
        assert_eq!(parse_hunk_new_range("@@ -10,3 +25,7 @@ fn foo()"), Some((25, 31)));
        assert_eq!(parse_hunk_new_range("@@ -10,3 +25,0 @@"), Some((25, 25)));
        assert_eq!(parse_hunk_new_range("@@ -10 +25 @@"), Some((25, 25)));
    }

    #[test]
    fn test_is_bug_fix_subject() {
        assert!(is_bug_fix_subject("fix(auth): handle nil token"));
        assert!(is_bug_fix_subject("Revert \"add caching\""));
        assert!(is_bug_fix_subject("hotfix: prevent crash on empty cart"));
        assert!(!is_bug_fix_subject("feat: add dark mode"));
        assert!(!is_bug_fix_subject("refactor: prefix handling")); // "prefix" != "fix"
    }

    #[test]
    fn test_temporal_coupling_splits_prod_and_tests() {
        let commits = vec![
            vec![
                "src/billing.ts".into(),
                "src/invoice.ts".into(),
                "src/billing.test.ts".into(),
            ],
            vec![
                "src/billing.ts".into(),
                "src/invoice.ts".into(),
                "tests/e2e_billing.test.ts".into(),
            ],
            vec!["src/billing.ts".into(), "src/other.ts".into()],
        ];
        let classifier = TestClassifier::from_config(&crate::config::TestsConfig::default()).unwrap();
        let (prod, tests) = temporal_coupling_split("src/billing.ts", &commits, &classifier, 5);
        assert_eq!(prod.len(), 1);
        assert_eq!(prod[0].path, "src/invoice.ts");
        assert_eq!(prod[0].shared_commits, 2);
        assert_eq!(tests.len(), 2);
        assert!(tests.iter().any(|t| t.path == "src/billing.test.ts"));
        assert!(tests.iter().any(|t| t.path == "tests/e2e_billing.test.ts"));
    }

    #[test]
    fn test_monorepo_scoped_coupling_isolates_packages() {
        let commits = vec![vec![
            "editor/src/extensions/nodes.ts".into(),
            "server/test/collab_channel_test.exs".into(),
            "editor/test/codec.test.ts".into(),
        ]];
        let classifier = TestClassifier::from_config(&crate::config::TestsConfig::default()).unwrap();
        let (_prod, tests) =
            temporal_coupling_split("editor/src/extensions/nodes.ts", &commits, &classifier, 5);
        assert_eq!(tests.len(), 1);
        assert_eq!(tests[0].path, "editor/test/codec.test.ts");
    }
}
