---
name: hot-potato
description: Set up hot-potato in a repository or CI, run complexity-by-velocity hotspot scans, and interpret hot-potato JSON/HTML/PR reports to sequence refactors or triage brittle test slop.
---

Use `hot-potato` to decide *where* refactoring pays off (high complexity × active git churn × rising ΔC/Δt) and *where* to leave code alone.

## Choose a branch

- **Setting up `hot-potato` in a repo or GitHub Actions** (install, `.hotpotato.yaml`, `tests.groups`, coverage wiring, PR gate + dashboard workflows) → read [`SETUP.md`](SETUP.md).
- **Interpreting a scan, JSON report, HTML dashboard, or PR failure to plan work** → read [`INTERPRET.md`](INTERPRET.md).

## Core workflow

1. **Run a scan** (prefer `--format json` for agent consumption; pass `--coverage` when a coverage file exists):
   ```bash
   hot-potato scan --format json --output hot-potato-report.json
   hot-potato --coverage lcov.info scan --format json --output hot-potato-report.json --html hot-potato-dashboard.html
   ```
   Check `meta.is_shallow`: if `true`, history is truncated — fetch full history (`git fetch --unshallow` or `fetch-depth: 0` in CI) before trusting velocity or trajectories.
2. **Drill into candidates** with `hot-potato explain <path>` to get function-level spans (`start_line`–`end_line`), per-function churn, co-changed tests, and temporally coupled source files.
3. **Sequence work by quadrant and trajectory** (details in [`INTERPRET.md`](INTERPRET.md)):
   - `covered_hot_potato` → refactor directly while existing tests guard behavior.
   - `unprotected_hot_potato` → write characterization tests around the top churning function first, then split.
   - `hot_potato` (when `summary.coverage_loaded == false`) → inspect `test_co_change_ratio` and `coupled_tests` before editing; add tests if coverage is absent.
   - `stable_complex` → skip refactoring; high complexity with near-zero churn has negative ROI.
   - `test_hotspots[]` (`critical`/`high` gravity) → investigate whether specs changed or assertions were weakened before mutating them further.
4. **Verify every refactor** before finishing:
   ```bash
   hot-potato check --base origin/main
   ```
   Done when the modified hotspot reports `cooldown_win` (negative complexity delta) and tests stay green.
