#!/usr/bin/env python3
"""Live-repo integration test suite for the Phin Tech code-health trio:
  1. hot-potato  (temporal evolution: complexity x velocity x test co-evolution)
  2. eww-gross   (static hygiene: swallowed errors, clones, debug leftovers, test smells)
  3. deep-state  (architectural purity: call-chain effects, DI warnings, inferred boundaries)

Runs all three compiled binaries against real polyglot repositories (Python, TS/JS,
Go, Rust, Elixir) and asserts schema, invariant, HTML rendering, and performance checks.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
ORG_ROOT = ROOT.parent


def resolve_bin(env_key: str, default_path: Path, cmd_name: str) -> Path:
    if env_key in os.environ:
        return Path(os.environ[env_key])
    if default_path.is_file():
        return default_path
    found = shutil.which(cmd_name)
    return Path(found) if found else default_path


HOT_POTATO_BIN = resolve_bin("HOT_POTATO_BIN", ROOT / "target/release/hot-potato", "hot-potato")
EWW_GROSS_BIN = resolve_bin("EWW_GROSS_BIN", ORG_ROOT / "eww-gross/eww-gross", "eww-gross")
DEEP_STATE_BIN = resolve_bin("DEEP_STATE_BIN", ORG_ROOT / "deep-state/target/release/deep-state", "deep-state")

LIVE_REPOS: list[tuple[str, str, Path]] = [
    ("alexandria", "Elixir+TS", ORG_ROOT / "alexandria"),
    ("infinite-monkeys", "Python+JS", ORG_ROOT / "infinite-monkeys"),
    ("dottie", "TypeScript+JS", ORG_ROOT / "dottie"),
    ("redpen", "Rust", ORG_ROOT / "redpen"),
    ("hot-potato", "Rust+Python", ORG_ROOT / "hot-potato"),
    ("eww-gross", "Go", ORG_ROOT / "eww-gross"),
    ("typecase-talk-go", "Go", ORG_ROOT / "typecase-talk-go"),
    ("deep-state", "Rust", ORG_ROOT / "deep-state"),
]

# Real-world public OSS repos covering FastAPI+SQLAlchemy, Python DS+boto3,
# Drizzle+Redis+S3, Go pgx/Redis, Rust Axum+SQLx, and Elixir Phoenix+Ecto.
PUBLIC_CORPUS: list[tuple[str, str, str]] = [
    ("full-stack-fastapi", "FastAPI+TS", "https://github.com/fastapi/full-stack-fastapi-template.git"),
    ("netflix-dispatch", "FastAPI+SA", "https://github.com/Netflix/dispatch.git"),
    ("dlt", "Python+boto3", "https://github.com/dlt-hub/dlt.git"),
    ("karakeep", "Drizzle+Redis", "https://github.com/karakeep-app/karakeep.git"),
    ("river", "Go+pgx", "https://github.com/riverqueue/river.git"),
    ("asynq", "Go+Redis", "https://github.com/hibiken/asynq.git"),
    ("realworld-axum-sqlx", "Rust+Axum", "https://github.com/launchbadge/realworld-axum-sqlx.git"),
    ("teslamate", "Elixir+Ecto", "https://github.com/teslamate-org/teslamate.git"),
]

# Heavyweight production stress-test corpus (NestJS/TypeORM, NestJS/Mongoose,
# Python ML Feature Store, Rust Axum/SQLx/CLI, Elixir Phoenix/Ecto/ClickHouse).
STRESS_CORPUS: list[tuple[str, str, str]] = [
    ("immich", "NestJS+TypeORM", "https://github.com/immich-app/immich.git"),
    ("novu", "NestJS+Mongo", "https://github.com/novuhq/novu.git"),
    ("feast", "Python+ML+AWS", "https://github.com/feast-dev/feast.git"),
    ("atuin", "Rust+Axum+SQLx", "https://github.com/atuinsh/atuin.git"),
    ("plausible", "Elixir+Ecto", "https://github.com/plausible/analytics.git"),
]


@dataclass
class CheckResult:
    repo: str
    lang: str
    tool: str
    ok: bool
    elapsed_s: float
    summary: str
    error: str = ""


def run_cmd(cmd: list[str], cwd: Path | None = None, timeout: int = 300) -> tuple[int, str, str, float]:
    t0 = time.perf_counter()
    proc = subprocess.run(
        cmd,
        cwd=str(cwd) if cwd else None,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=timeout,
    )
    return proc.returncode, proc.stdout, proc.stderr, time.perf_counter() - t0


def check_hot_potato(name: str, lang: str, repo: Path, tmp: Path) -> CheckResult:
    html_out = tmp / f"{name}-hot-potato.html"
    rc, out, err, dt = run_cmd(
        [
            str(HOT_POTATO_BIN),
            "--path",
            str(repo),
            "scan",
            "--since",
            "180d",
            "--top",
            "10",
            "--format",
            "json",
            "--html",
            str(html_out),
        ]
    )
    if rc != 0:
        return CheckResult(name, lang, "hot-potato", False, dt, "", f"exit {rc}: {err.strip()[:240]}")

    data: dict[str, Any] = json.loads(out)
    assert data.get("schema_version") == 1, f"bad schema_version: {data.get('schema_version')}"
    files = data.get("files", [])
    assert len(files) > 0, "no files analyzed"

    top_score = 0.0
    for f in files:
        sc = float(f["score"])
        assert 0.0 <= sc < 100.0, f"saturated or invalid score {sc} on {f['path']}"
        assert f["quadrant"] != "unprotected_hot_potato", (
            f"unprotected_hot_potato should not appear without --coverage ({f['path']})"
        )
        top_score = max(top_score, sc)

    html = html_out.read_text(encoding="utf-8")
    assert '<script id="hot-potato-data"' in html and len(html) > 2000, "invalid HTML output"

    summary = f"files={len(files)} top={top_score:.1f} tests_watched={len(data.get('test_hotspots', []))}"
    return CheckResult(name, lang, "hot-potato", True, dt, summary)


def check_eww_gross(name: str, lang: str, repo: Path, tmp: Path) -> CheckResult:
    html_out = tmp / f"{name}-eww-gross.html"
    rc, out, err, dt = run_cmd(
        [
            str(EWW_GROSS_BIN),
            "-path",
            str(repo),
            "-builtin-only",
            "-format",
            "json",
            "-html",
            str(html_out),
        ]
    )
    if rc != 0:
        return CheckResult(name, lang, "eww-gross", False, dt, "", f"exit {rc}: {err.strip()[:240]}")

    data: dict[str, Any] = json.loads(out)
    assert data.get("schema_version") == 1, f"bad schema_version: {data.get('schema_version')}"
    checks = data.get("checks") or []
    assert len(checks) > 0, "no checks executed"
    total_findings = int(data.get("total_findings", 0))
    counted = 0
    by_check: list[str] = []
    for chk in checks:
        cnt = int(chk.get("count", 0))
        counted += cnt
        if cnt:
            by_check.append(f"{chk['id']}:{cnt}")
        for item in (chk.get("findings") or [])[:50]:
            assert item.get("file"), f"missing file in finding: {item}"
            assert item.get("message"), f"missing message in finding: {item}"
    assert counted == total_findings, f"sum(check.count)={counted} != total_findings={total_findings}"

    html = html_out.read_text(encoding="utf-8")
    assert len(html) > 1500 and "<html" in html.lower(), "invalid HTML output"

    breakdown = ",".join(by_check) or "clean"
    summary = f"findings={total_findings} ({breakdown})"
    return CheckResult(name, lang, "eww-gross", True, dt, summary)


def check_deep_state(name: str, lang: str, repo: Path, tmp: Path) -> CheckResult:
    html_out = tmp / f"{name}-deep-state.html"
    rc, out, err, dt = run_cmd(
        [
            str(DEEP_STATE_BIN),
            "--path",
            str(repo),
            "scan",
            "--format",
            "json",
            "--html",
            str(html_out),
        ]
    )
    if rc != 0:
        return CheckResult(name, lang, "deep-state", False, dt, "", f"exit {rc}: {err.strip()[:240]}")

    data: dict[str, Any] = json.loads(out)
    assert data.get("schema_version") == 1, f"bad schema_version: {data.get('schema_version')}"
    s = data["summary"]
    assert s["total_files"] > 0, "total_files == 0"
    assert s["total_functions"] > 0, "total_functions == 0"
    assert 0.0 <= float(s["core_purity_pct"]) <= 100.0, f"bad purity {s['core_purity_pct']}"

    modules = data.get("modules", [])
    assert len(modules) > 0, "modules empty"
    lane_sum = (
        s["inferred_shell_files"]
        + s["inferred_core_files"]
        + s["inferred_adapter_files"]
        + s["inferred_mixed_files"]
    )
    assert lane_sum == len(modules), f"lane_sum {lane_sum} != modules {len(modules)}"

    leaks = data.get("leaks", [])
    max_freed = 0
    for lk in leaks:
        sc = float(lk["score"])
        assert 0.0 <= sc < 100.0, f"invalid score {sc} on {lk['id']}"
        assert lk["severity"] in ("error", "warning"), f"bad severity {lk['severity']}"
        assert lk["freed_if_hoisted"] <= lk["tainted_callers"], (
            f"freed_if_hoisted ({lk['freed_if_hoisted']}) > tainted_callers ({lk['tainted_callers']}) on {lk['id']}"
        )
        assert lk.get("effects"), f"empty effects on {lk['id']}"
        assert lk.get("injection_hint"), f"empty hint on {lk['id']}"
        max_freed = max(max_freed, int(lk["freed_if_hoisted"]))

    html = html_out.read_text(encoding="utf-8")
    assert '<script id="deep-state-data"' in html and len(html) > 2000, "invalid HTML output"

    # Also validate `boundaries --suggest-config`
    rc2, cfg_out, err2, dt2 = run_cmd(
        [str(DEEP_STATE_BIN), "--path", str(repo), "boundaries", "--suggest-config"]
    )
    if rc2 != 0:
        return CheckResult(name, lang, "deep-state", False, dt + dt2, "", f"boundaries exit {rc2}: {err2.strip()[:200]}")
    assert "min_depth:" in cfg_out and "shell_paths:" in cfg_out and "core_paths:" in cfg_out, (
        "boundaries --suggest-config missing YAML keys"
    )

    summary = (
        f"fns={s['total_functions']} purity={s['core_purity_pct']:.1f}% "
        f"leaks={s['deep_leaks']}(di:{s['di_warnings']}) max_freed={max_freed} "
        f"S/M/A/C={s['inferred_shell_files']}/{s['inferred_mixed_files']}/"
        f"{s['inferred_adapter_files']}/{s['inferred_core_files']} xing={s['boundary_crossings']}"
    )
    return CheckResult(name, lang, "deep-state", True, dt, summary)


def ensure_eww_gross_bin(tmp: Path) -> Path:
    if EWW_GROSS_BIN.is_file():
        return EWW_GROSS_BIN
    out_bin = tmp / "eww-gross"
    rc, _, err, _ = run_cmd(
        ["go", "build", "-o", str(out_bin), "./cmd/eww-gross"],
        cwd=ORG_ROOT / "eww-gross",
    )
    if rc != 0:
        raise RuntimeError(f"failed to build eww-gross: {err.strip()}")
    return out_bin


def ensure_public_repo(name: str, url: str, cache_dir: Path) -> Path:
    dest = cache_dir / name
    if dest.is_dir() and (dest / ".git").exists():
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    # Shallow clone with ~6 months of history (or fallback to --depth 50 if repo had no commits in 180d)
    rc, _, _, _ = run_cmd(
        ["git", "clone", "--quiet", "--shallow-since=200 days ago", "--single-branch", url, str(dest)],
        timeout=180,
    )
    if rc != 0 or not dest.is_dir():
        shutil.rmtree(dest, ignore_errors=True)
        rc2, _, err2, _ = run_cmd(
            ["git", "clone", "--quiet", "--depth", "50", "--single-branch", url, str(dest)],
            timeout=180,
        )
        if rc2 != 0:
            raise RuntimeError(f"git clone {url} failed: {err2.strip()[:200]}")
    return dest


def main() -> int:
    ap = argparse.ArgumentParser(description="Live-repo integration tests for hot-potato, eww-gross, deep-state")
    ap.add_argument("--public-corpus", action="store_true", help="Clone and test against the 8 public OSS repos")
    ap.add_argument("--stress-corpus", action="store_true", help="Clone and stress-test against the 5 heavyweight OSS repos")
    ap.add_argument("--cache-dir", type=Path, default=ROOT / "eval/cache/public", help="Directory for cached public repos")
    args = ap.parse_args()

    for label, path in [
        ("hot-potato", HOT_POTATO_BIN),
        ("deep-state", DEEP_STATE_BIN),
    ]:
        if not path.is_file():
            print(f"ERROR: missing {label} binary at {path}", file=sys.stderr)
            return 2

    targets: list[tuple[str, str, Path]] = []
    if args.stress_corpus:
        for name, lang, url in STRESS_CORPUS:
            print(f"[CLONE] {name} ({lang}) <- {url}", flush=True)
            targets.append((name, lang, ensure_public_repo(name, url, args.cache_dir)))
    elif args.public_corpus:
        for name, lang, url in PUBLIC_CORPUS:
            print(f"[CLONE] {name} ({lang}) <- {url}", flush=True)
            targets.append((name, lang, ensure_public_repo(name, url, args.cache_dir)))
    else:
        targets = LIVE_REPOS

    results: list[CheckResult] = []
    with tempfile.TemporaryDirectory(prefix="trio-live-int-") as tmpdir:
        tmp = Path(tmpdir)
        global EWW_GROSS_BIN  # noqa: PLW0603
        EWW_GROSS_BIN = ensure_eww_gross_bin(tmp)
        for name, lang, repo in targets:
            if not repo.is_dir():
                print(f"[SKIP] {name} ({lang}) not present at {repo}")
                continue
            for fn in (check_hot_potato, check_eww_gross, check_deep_state):
                try:
                    res = fn(name, lang, repo, tmp)
                except Exception as exc:  # noqa: BLE001
                    res = CheckResult(name, lang, fn.__name__.replace("check_", ""), False, 0.0, "", str(exc))
                results.append(res)
                status = "PASS" if res.ok else "FAIL"
                detail = res.summary if res.ok else res.error
                print(f"[{status}] {res.repo:<20} {res.lang:<13} {res.tool:<10} {res.elapsed_s:>5.2f}s  {detail}", flush=True)

    passed = sum(1 for r in results if r.ok)
    failed = len(results) - passed
    print(f"\nLive Trio Integration Summary: {passed}/{len(results)} passed, {failed} failed")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
