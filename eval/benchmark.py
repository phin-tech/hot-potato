#!/usr/bin/env python3
"""
Retrospective empirical benchmark & ablation harness for `hot-potato`.

Design based on Codex GPT-6.3-Astra methodology audit:
- 5 diverse polyglot public repositories (Django/Python, Vite/TS, Prometheus/Go, Ruff/Rust, Elixir/Elixir)
- Leak-free chronological holdout folds (180d lookback -> next 90d future outcomes)
- Ablation matrix: B0 (Cognitive), B1 (Velocity), B2 (Geometric Mean), B3 (+ Bug-Fix),
  B4 (+ Positive Slope), B7 (SLOC size control)
- Metrics: Precision@10, Lift@10, Recall@20, Defect NDCG@20, Churn NDCG@20,
  Spearman rank stability (90d vs 180d), StableComplex FPR@20, and k calibration F0.5.
"""

from __future__ import annotations

import argparse
import csv
import json
import math
import re
import shutil
import subprocess
import sys
import tempfile
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
EVAL_DIR = ROOT / "eval"
CACHE_DIR = EVAL_DIR / "cache"
RESULTS_DIR = EVAL_DIR / "results"
LOCK_FILE = EVAL_DIR / "corpus.lock.json"
HOT_POTATO_BIN = ROOT / "target" / "release" / "hot-potato"

CORPUS = [
    {"name": "django", "lang": "python", "url": "https://github.com/django/django.git", "holdout_only": False},
    {"name": "vite", "lang": "typescript", "url": "https://github.com/vitejs/vite.git", "holdout_only": False},
    {"name": "prometheus", "lang": "go", "url": "https://github.com/prometheus/prometheus.git", "holdout_only": False},
    {"name": "ruff", "lang": "rust", "url": "https://github.com/astral-sh/ruff.git", "holdout_only": False},
    {"name": "elixir", "lang": "elixir", "url": "https://github.com/elixir-lang/elixir.git", "holdout_only": True},
]

# Chronological 180d train -> 90d holdout folds (UTC midnight)
FOLDS = [
    {"id": "D1", "role": "dev", "train": "2024-07-01T00:00:00Z", "holdout": "2024-09-29T00:00:00Z"},
    {"id": "D2", "role": "dev", "train": "2025-01-01T00:00:00Z", "holdout": "2025-04-01T00:00:00Z"},
    {"id": "D3", "role": "dev", "train": "2025-07-01T00:00:00Z", "holdout": "2025-09-29T00:00:00Z"},
    {"id": "V1", "role": "val", "train": "2026-01-01T00:00:00Z", "holdout": "2026-04-01T00:00:00Z"},
    {"id": "H1", "role": "holdout", "train": "2026-07-01T00:00:00Z", "holdout": "2026-09-29T00:00:00Z"},
]

SHALLOW_SINCE = "2023-09-01T00:00:00Z"

RE_HIGH_DEFECT = re.compile(
    r"\b(?:revert|reverts|regression|crash|panic|deadlock|segfault|race condition|data loss|cve-\d+)\b",
    re.I,
)
RE_MED_DEFECT = re.compile(
    r"(?:^fix(?:\([^)]+\))?!?:|\bfixed\s+#\d+\b|\b(?:fix|fixes|fixed|bugfix|hotfix)\b)",
    re.I,
)
RE_NON_DEFECT_PREFIX = re.compile(
    r"^(?:docs|chore|style|ci|build|perf|refactor|test|tests|release)(?:\([^)]+\))?:",
    re.I,
)
RE_RUFF_AUTOFIX_FEATURE = re.compile(
    r"\b(?:add|implement|implementing|mark|make|support|new)\b.*\b(?:autofix|auto-fix|fixable|unsafe fix|safe fix)\b",
    re.I,
)
RE_BOT_AUTHOR = re.compile(r"(?:\[bot\]|dependabot|renovate|github-actions)", re.I)


def run_cmd(cmd: list[str], cwd: Path | None = None, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        cwd=str(cwd) if cwd else None,
        text=True,
        capture_output=True,
        check=check,
    )


def parse_rename_path(raw: str) -> tuple[str, str] | None:
    if " => " not in raw:
        return None
    if "{" in raw and "}" in raw:
        o = raw.find("{")
        c = raw.find("}")
        if o < c:
            prefix, inner, suffix = raw[:o], raw[o + 1 : c], raw[c + 1 :]
            if " => " in inner:
                old_m, new_m = inner.split(" => ", 1)
                return (
                    f"{prefix}{old_m}{suffix}".replace("//", "/"),
                    f"{prefix}{new_m}{suffix}".replace("//", "/"),
                )
    old_p, new_p = raw.split(" => ", 1)
    return old_p.strip(), new_p.strip()


def is_corrective_commit(repo_name: str, subject: str, author: str) -> bool:
    if RE_BOT_AUTHOR.search(author):
        return False
    s = subject.strip()
    if RE_NON_DEFECT_PREFIX.match(s):
        return False
    if repo_name == "ruff" and RE_RUFF_AUTOFIX_FEATURE.search(s):
        return False
    if RE_HIGH_DEFECT.search(s):
        return True
    return bool(RE_MED_DEFECT.search(s))


# --- Pure scoring math matching src/score.rs ---


def percentile(values: list[float], p: float) -> float:
    if not values:
        return 0.0
    s = sorted(values)
    idx = round((len(s) - 1) * p)
    return s[min(idx, len(s) - 1)]


def log_norm(val: float, scale: float) -> float:
    if val <= 0.0 or scale <= 0.0:
        return 0.0
    lx = math.log1p(val)
    lk = math.log1p(scale)
    return min(1.0, max(0.0, lx / (lx + lk)))


def compute_model_scores(
    files: list[dict[str, Any]],
    *,
    alpha: float = 0.15,
    beta_slope: float = 0.0,
    file_cog_floor: float = 40.0,
    fn_cog_floor: float = 15.0,
    vel_floor: float = 8.0,
    half_sat: float = 0.22,
) -> dict[str, dict[str, float]]:
    cogs = [float(f["cognitive"]) for f in files]
    fn_cogs = [float(f["max_fn_cognitive"]) for f in files]
    vels = [float(f["velocity"]) for f in files if float(f["velocity"]) > 0.0]

    kc = max(percentile(cogs, 0.95), file_cog_floor)
    kf = max(percentile(fn_cogs, 0.95), fn_cog_floor)
    kv = max(percentile(vels, 0.95), vel_floor)

    out: dict[str, dict[str, float]] = {}
    for f in files:
        p = f["path"]
        c_norm = 0.5 * log_norm(float(f["cognitive"]), kc) + 0.5 * log_norm(float(f["max_fn_cognitive"]), kf)
        v_norm = log_norm(float(f["velocity"]), kv)
        g = math.sqrt(c_norm * v_norm)
        b = float(f.get("bug_fix_ratio", 0.0))
        s = max(0.0, float(f.get("complexity_velocity_norm", 0.0)))

        b2 = g
        b3 = g * (1.0 + alpha * b)
        b4 = g * (1.0 + 0.15 * s)
        b6 = g * (1.0 + alpha * b) * (1.0 + beta_slope * s)

        out[p] = {
            "B0_cognitive": float(f["cognitive"]),
            "B1_velocity": float(f["velocity"]),
            "B2_geometric": b2,
            "B3_bugfix": b3,
            "B4_slope": b4,
            "B6_combined": b6,
            "B7_sloc": float(f["sloc"]),
            "display_score": 100.0 * (b3 / (b3 + half_sat)) if b3 > 0.0 else 0.0,
            "c_norm": c_norm,
            "v_norm": v_norm,
        }
    return out


# --- Ranking & Evaluation Metrics ---


def rank_paths(scores: dict[str, float]) -> list[str]:
    return [p for p, _ in sorted(scores.items(), key=lambda kv: (-kv[1], kv[0]))]


def precision_at_k(ranked: list[str], positives: set[str], k: int = 10) -> float:
    top = ranked[:k]
    if not top:
        return 0.0
    return sum(1 for p in top if p in positives) / len(top)


def recall_at_k(ranked: list[str], positives: set[str], k: int = 20) -> float | None:
    if not positives:
        return None
    top = ranked[:k]
    return sum(1 for p in top if p in positives) / len(positives)


def ndcg_at_k(ranked: list[str], gains: dict[str, float], k: int = 20) -> float | None:
    ideal = sorted(gains.values(), reverse=True)[:k]
    idcg = sum(g / math.log2(i + 2) for i, g in enumerate(ideal))
    if idcg <= 0.0:
        return None
    dcg = sum(gains.get(p, 0.0) / math.log2(i + 2) for i, p in enumerate(ranked[:k]))
    return dcg / idcg


def average_ranks(values: list[float]) -> list[float]:
    n = len(values)
    order = sorted(range(n), key=lambda i: values[i])
    ranks = [0.0] * n
    i = 0
    while i < n:
        j = i
        while j + 1 < n and values[order[j + 1]] == values[order[i]]:
            j += 1
        avg_r = (i + j) / 2.0 + 1.0
        for t in range(i, j + 1):
            ranks[order[t]] = avg_r
        i = j + 1
    return ranks


def spearman_rho(xs: list[float], ys: list[float]) -> float | None:
    if len(xs) < 3:
        return None
    rx = average_ranks(xs)
    ry = average_ranks(ys)
    mx = sum(rx) / len(rx)
    my = sum(ry) / len(ry)
    num = sum((a - mx) * (b - my) for a, b in zip(rx, ry))
    dx = math.sqrt(sum((a - mx) ** 2 for a in rx))
    dy = math.sqrt(sum((b - my) ** 2 for b in ry))
    if dx <= 0.0 or dy <= 0.0:
        return None
    return num / (dx * dy)


# --- Git Operations ---


def prepare_corpus(repos: list[dict[str, Any]], folds: list[dict[str, Any]]) -> dict[str, Any]:
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    lock: dict[str, Any] = {"shallow_since": SHALLOW_SINCE, "repos": {}}

    for spec in repos:
        name = spec["name"]
        repo_dir = CACHE_DIR / name
        if not repo_dir.exists():
            print(f"[prepare] cloning {name} ({spec['url']}) --shallow-since={SHALLOW_SINCE} ...", flush=True)
            run_cmd(
                [
                    "git",
                    "clone",
                    "--single-branch",
                    "--no-tags",
                    "--no-checkout",
                    f"--shallow-since={SHALLOW_SINCE}",
                    spec["url"],
                    str(repo_dir),
                ]
            )
        else:
            print(f"[prepare] using cached {repo_dir}", flush=True)

        tip = run_cmd(["git", "-C", str(repo_dir), "rev-parse", "HEAD"]).stdout.strip()
        tip_ts = int(run_cmd(["git", "-C", str(repo_dir), "show", "-s", "--format=%ct", tip]).stdout.strip())
        oldest_ts = int(
            run_cmd(["git", "-C", str(repo_dir), "log", "--reverse", "--format=%ct", "-n", "1"]).stdout.strip()
            or "0"
        )

        resolved_folds = {}
        for f in folds:
            tr = run_cmd(
                ["git", "-C", str(repo_dir), "rev-list", "--first-parent", "-1", f"--before={f['train']}", "HEAD"],
                check=False,
            ).stdout.strip()
            ho = run_cmd(
                ["git", "-C", str(repo_dir), "rev-list", "--first-parent", "-1", f"--before={f['holdout']}", "HEAD"],
                check=False,
            ).stdout.strip()
            if not tr or not ho or tr == ho:
                continue
            ho_ts = int(run_cmd(["git", "-C", str(repo_dir), "show", "-s", "--format=%ct", ho]).stdout.strip())
            tr_ts = int(run_cmd(["git", "-C", str(repo_dir), "show", "-s", "--format=%ct", tr]).stdout.strip())
            # Ensure at least 60 days elapsed between train_sha and holdout_sha
            if (ho_ts - tr_ts) < 60 * 86_400:
                continue
            resolved_folds[f["id"]] = {
                "role": f["role"],
                "train_date": f["train"],
                "holdout_date": f["holdout"],
                "train_sha": tr,
                "holdout_sha": ho,
                "train_ts": tr_ts,
                "holdout_ts": ho_ts,
            }

        lock["repos"][name] = {
            "lang": spec["lang"],
            "url": spec["url"],
            "holdout_only": spec["holdout_only"],
            "tip_sha": tip,
            "tip_ts": tip_ts,
            "oldest_ts": oldest_ts,
            "folds": resolved_folds,
        }
        print(f"  -> {name}: resolved folds {list(resolved_folds.keys())}", flush=True)

    LOCK_FILE.write_text(json.dumps(lock, indent=2) + "\n")
    return lock


def scan_at_checkout(repo_dir: Path, sha: str, as_of: str, since: str = "180d", top: int = 40) -> dict[str, Any]:
    wt_dir = Path(tempfile.mkdtemp(prefix="hp-eval-wt-"))
    try:
        run_cmd(["git", "-C", str(repo_dir), "worktree", "add", "--detach", "--quiet", str(wt_dir), sha])
        proc = run_cmd(
            [
                str(HOT_POTATO_BIN),
                "--path",
                str(wt_dir),
                "scan",
                "--as-of",
                as_of,
                "--since",
                since,
                "--half-life",
                "90d",
                "--top",
                str(top),
                "--format",
                "json",
            ]
        )
        return json.loads(proc.stdout)
    finally:
        run_cmd(["git", "-C", str(repo_dir), "worktree", "remove", "--force", str(wt_dir)], check=False)
        shutil.rmtree(wt_dir, ignore_errors=True)


def extract_future_outcomes(
    repo_dir: Path,
    repo_name: str,
    train_sha: str,
    holdout_sha: str,
    candidate_paths: set[str],
) -> dict[str, dict[str, int]]:
    """
    Collect leak-free ground-truth outcomes over (train_sha, holdout_sha]
    walking first-parent commits chronologically (oldest -> newest) so renames map forward
    from their T_train identity.
    """
    proc = run_cmd(
        [
            "git",
            "-C",
            str(repo_dir),
            "log",
            "--first-parent",
            "--reverse",
            "--numstat",
            "-M50%",
            "--format=EVAL_C\x1f%H\x1f%ae\x1f%s",
            f"{train_sha}..{holdout_sha}",
        ]
    )

    # Map current path at commit t -> original path at T_train
    canonical_origin: dict[str, str] = {p: p for p in candidate_paths}
    outcomes: dict[str, dict[str, int]] = {
        p: {"fix_count": 0, "touches": 0, "lines_changed": 0} for p in candidate_paths
    }

    cur_author = ""
    cur_subject = ""
    cur_changes: list[tuple[str, int, int]] = []

    def flush() -> None:
        if not cur_changes or len(cur_changes) > 50:
            return
        is_fix = is_corrective_commit(repo_name, cur_subject, cur_author)
        seen_origins: set[str] = set()
        for raw_path, added, deleted in cur_changes:
            ren = parse_rename_path(raw_path)
            if ren:
                old_p, new_p = ren
                if old_p in canonical_origin:
                    origin = canonical_origin[old_p]
                    canonical_origin[new_p] = origin
                else:
                    continue
            else:
                origin = canonical_origin.get(raw_path)
                if not origin:
                    continue
            outcomes[origin]["lines_changed"] += added + deleted
            if origin not in seen_origins:
                seen_origins.add(origin)
                outcomes[origin]["touches"] += 1
                if is_fix:
                    outcomes[origin]["fix_count"] += 1

    for line in proc.stdout.splitlines():
        if line.startswith("EVAL_C\x1f"):
            flush()
            parts = line.split("\x1f", 3)
            cur_author = parts[2] if len(parts) > 2 else ""
            cur_subject = parts[3] if len(parts) > 3 else ""
            cur_changes = []
        elif line.strip():
            parts = line.split("\t", 2)
            if len(parts) == 3:
                try:
                    a = int(parts[0])
                    d = int(parts[1])
                except ValueError:
                    a, d = 0, 0
                cur_changes.append((parts[2], a, d))
    flush()
    return outcomes


# --- Main Evaluation Driver ---


def evaluate_all(lock: dict[str, Any], selected_repos: set[str] | None, selected_folds: set[str] | None) -> None:
    RESULTS_DIR.mkdir(parents=True, exist_ok=True)
    models = ["B0_cognitive", "B1_velocity", "B2_geometric", "B3_bugfix", "B4_slope", "B7_sloc"]
    rows: list[dict[str, Any]] = []
    cached_folds: list[tuple[str, str, str, list[dict[str, Any]], dict[str, dict[str, int]]]] = []

    for repo_name, rdata in lock["repos"].items():
        if selected_repos and repo_name not in selected_repos:
            continue
        repo_dir = CACHE_DIR / repo_name
        for fold_id, fdata in rdata["folds"].items():
            if selected_folds and fold_id not in selected_folds:
                continue
            print(f"[eval] {repo_name} @ {fold_id} ({fdata['train_date'][:10]} -> {fdata['holdout_date'][:10]}) ...", flush=True)
            scan180 = scan_at_checkout(repo_dir, fdata["train_sha"], fdata["train_date"], since="180d", top=60)
            scan90 = scan_at_checkout(repo_dir, fdata["train_sha"], fdata["train_date"], since="90d", top=0)
            files180 = scan180["files"]
            files90_by_path = {f["path"]: f for f in scan90["files"]}

            cand_paths = {f["path"] for f in files180}
            outcomes = extract_future_outcomes(
                repo_dir, repo_name, fdata["train_sha"], fdata["holdout_sha"], cand_paths
            )
            cached_folds.append((repo_name, fold_id, fdata["role"], files180, outcomes))

            positives = {p for p, o in outcomes.items() if o["fix_count"] >= 1}
            prevalence = len(positives) / len(cand_paths) if cand_paths else 0.0
            defect_gains = {p: math.log2(1.0 + o["fix_count"]) for p, o in outcomes.items()}
            churn_gains = {
                p: math.log2(1.0 + o["touches"]) + math.log2(1.0 + o["lines_changed"])
                for p, o in outcomes.items()
            }

            scores180 = compute_model_scores(files180)
            scores90 = compute_model_scores(scan90["files"])
            stable_negs = {
                f["path"]
                for f in files180
                if scores180[f["path"]]["c_norm"] >= 0.45
                and scores180[f["path"]]["v_norm"] < 0.18
                and f["path"] not in positives
            }
            active_union = [
                f["path"]
                for f in files180
                if float(f["velocity"]) > 0.0 or float(files90_by_path.get(f["path"], {}).get("velocity", 0.0)) > 0.0
            ]

            for m in models:
                s_map = {p: scores180[p][m] for p in cand_paths}
                ranked = rank_paths(s_map)
                p10 = precision_at_k(ranked, positives, 10)
                lift10 = (p10 / prevalence) if prevalence > 0 else 0.0
                r20 = recall_at_k(ranked, positives, 20)
                ndcg_def = ndcg_at_k(ranked, defect_gains, 20)
                ndcg_ch = ndcg_at_k(ranked, churn_gains, 20)
                top20 = set(ranked[:20])
                stable_fpr = (
                    sum(1 for p in stable_negs if p in top20) / len(stable_negs)
                    if stable_negs
                    else 0.0
                )
                xs = [scores180[p][m] for p in active_union if p in scores90]
                ys = [scores90[p][m] for p in active_union if p in scores90]
                rho = spearman_rho(xs, ys)

                rows.append(
                    {
                        "repo": repo_name,
                        "lang": rdata["lang"],
                        "fold": fold_id,
                        "role": fdata["role"],
                        "model": m,
                        "candidates": len(cand_paths),
                        "positives": len(positives),
                        "prevalence": round(prevalence, 4),
                        "p10": round(p10, 4),
                        "lift10": round(lift10, 2),
                        "r20": round(r20, 4) if r20 is not None else "",
                        "ndcg_defect": round(ndcg_def, 4) if ndcg_def is not None else "",
                        "ndcg_churn": round(ndcg_ch, 4) if ndcg_ch is not None else "",
                        "spearman_90_180": round(rho, 4) if rho is not None else "",
                        "stable_fpr20": round(stable_fpr, 4),
                    }
                )

    csv_path = RESULTS_DIR / "comparison.csv"
    if rows:
        with csv_path.open("w", newline="") as fh:
            w = csv.DictWriter(fh, fieldnames=list(rows[0].keys()))
            w.writeheader()
            w.writerows(rows)

    # Display calibration sweep on SCORE_HALF_SATURATION k
    cal_lines = []
    for k in [0.10, 0.15, 0.22, 0.30, 0.40]:
        f05s, flag_pcts = [], []
        for _repo, _fold, _role, files180, outcomes in cached_folds:
            sc = compute_model_scores(files180, half_sat=k)
            positives = {p for p, o in outcomes.items() if o["fix_count"] >= 1}
            flagged = {p for p, vals in sc.items() if vals["display_score"] >= 70.0}
            flag_pcts.append(100.0 * len(flagged) / max(1, len(sc)))
            tp = len(flagged & positives)
            prec = tp / len(flagged) if flagged else 0.0
            rec = tp / len(positives) if positives else 0.0
            f05 = (1.25 * prec * rec / (0.25 * prec + rec)) if (prec + rec) > 0 else 0.0
            f05s.append(f05)
        if f05s:
            cal_lines.append((k, sum(f05s) / len(f05s), sum(flag_pcts) / len(flag_pcts)))

    # Aggregate macro averages by model (equal weight per repo)
    by_model_repo: dict[str, dict[str, list[dict[str, Any]]]] = defaultdict(lambda: defaultdict(list))
    for r in rows:
        by_model_repo[r["model"]][r["repo"]].append(r)

    def macro_avg(m: str, key: str) -> float | None:
        repo_means = []
        for _repo, rlist in by_model_repo[m].items():
            vals = [float(x[key]) for x in rlist if x[key] != ""]
            if vals:
                repo_means.append(sum(vals) / len(vals))
        return (sum(repo_means) / len(repo_means)) if repo_means else None

    md = ["# `hot-potato` Retrospective Empirical Benchmark\n"]
    md.append(f"Evaluated **{len(cached_folds)}** repo-window fold(s) across **{len({r['repo'] for r in rows})}** public repositories (180d history -> 90d future ground truth).\n")
    md.append("## Macro-Averaged Ablation Results\n")
    md.append("| Model | P@10 | Lift@10 | R@20 | Defect NDCG@20 | Churn NDCG@20 | Spearman ρ (90d/180d) | Stable FPR@20 |")
    md.append("| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")

    def fmt(v: float | None, dec: int = 3) -> str:
        return f"{v:.{dec}f}" if v is not None else "—"

    for m in models:
        md.append(
            f"| `{m}` | {fmt(macro_avg(m, 'p10'))} | {fmt(macro_avg(m, 'lift10'), 2)}x | "
            f"{fmt(macro_avg(m, 'r20'))} | {fmt(macro_avg(m, 'ndcg_defect'))} | "
            f"{fmt(macro_avg(m, 'ndcg_churn'))} | {fmt(macro_avg(m, 'spearman_90_180'))} | "
            f"{fmt(macro_avg(m, 'stable_fpr20'))} |"
        )

    md.append("\n## Per-Repository Breakdown (Defect NDCG@20 / P@10)\n")
    repos_seen = sorted({r["repo"] for r in rows})
    md.append("| Repo (Lang) | B0 Cog | B1 Vel | B2 Geom | B3 +Fix | B7 SLOC |")
    md.append("| :--- | ---: | ---: | ---: | ---: | ---: |")
    for repo in repos_seen:
        lang = next(r["lang"] for r in rows if r["repo"] == repo)
        cells = []
        for m in ["B0_cognitive", "B1_velocity", "B2_geometric", "B3_bugfix", "B7_sloc"]:
            rlist = by_model_repo[m][repo]
            nd = [float(x["ndcg_defect"]) for x in rlist if x["ndcg_defect"] != ""]
            p10 = [float(x["p10"]) for x in rlist]
            if nd:
                cells.append(f"{sum(nd)/len(nd):.3f} ({sum(p10)/len(p10):.2f})")
            else:
                cells.append("—")
        md.append(f"| `{repo}` ({lang}) | " + " | ".join(cells) + " |")

    if cal_lines:
        md.append("\n## Display Threshold Calibration (`SCORE_HALF_SATURATION`, `score >= 70`)\n")
        md.append("| `k` | Mean F0.5 | Mean % Files Flagged (target: 1–5%) |")
        md.append("| ---: | ---: | ---: |")
        for k, f05, fp in cal_lines:
            md.append(f"| `{k:.2f}` | {f05:.3f} | {fp:.2f}% |")

    md_path = RESULTS_DIR / "comparison.md"
    md_path.write_text("\n".join(md) + "\n")
    print("\n" + "\n".join(md))


def main() -> None:
    ap = argparse.ArgumentParser(description="hot-potato empirical retrospective benchmark")
    ap.add_argument("cmd", choices=["prepare", "run", "all"], default="all", nargs="?")
    ap.add_argument("--repos", help="Comma-separated subset of repos (e.g. django,vite,prometheus,ruff,elixir)")
    ap.add_argument("--folds", help="Comma-separated subset of folds (e.g. D2,D3,V1)")
    args = ap.parse_args()

    if not HOT_POTATO_BIN.exists():
        print(f"error: {HOT_POTATO_BIN} not found; run `cargo build --release` first", file=sys.stderr)
        sys.exit(2)

    sel_repos = set(args.repos.split(",")) if args.repos else None
    sel_folds = set(args.folds.split(",")) if args.folds else None
    repos = [r for r in CORPUS if not sel_repos or r["name"] in sel_repos]
    folds = [f for f in FOLDS if not sel_folds or f["id"] in sel_folds]

    if args.cmd in ("prepare", "all"):
        lock = prepare_corpus(repos, folds)
    else:
        lock = json.loads(LOCK_FILE.read_text())

    if args.cmd in ("run", "all"):
        evaluate_all(lock, sel_repos, sel_folds)


if __name__ == "__main__":
    main()
