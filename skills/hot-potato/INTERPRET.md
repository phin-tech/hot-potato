# Interpreting `hot-potato` Reports

Use the canonical JSON output (`schema_version: 1`) when planning refactors or triaging code health.

## 1. Quick `jq` Queries

```bash
# Top actionable hotspots (unprotected or boiling over)
jq '.files[] | select(.quadrant == "unprotected_hot_potato" or .quadrant == "hot_potato") | {path, score, cognitive, max_nesting, shape, trajectory, complexity_delta, commits, cov: .coverage.percent, test_co: .test_co_change_ratio, top_fn: .functions[0].name}' hot-potato-report.json

# Safe-to-refactor hotspots (high complexity + high churn + >= 50% coverage)
jq '.files[] | select(.quadrant == "covered_hot_potato") | {path, score, cognitive, cov: .coverage.percent, top_fn: .functions[0]}' hot-potato-report.json

# Test slop & high-gravity mutated tests
jq '.test_hotspots[] | select(.score >= 35) | {path, group, gravity, score, commits, rewrite_ratio, solo_commits, coupled_prod_count, verdict}' hot-potato-report.json
```

## 2. Decision Matrix (Production Files)

| Quadrant | Meaning | Action |
|---|---|---|
| `covered_hot_potato` | High complexity, high churn, strong coverage (`>= min_safe_pct`) | **Best immediate ROI.** Decompose the top churning function (`functions[0]`) into focused helpers while existing tests guard behavior. |
| `unprotected_hot_potato` | High complexity, high churn, low/missing coverage | **Highest regression risk.** Write characterization tests for `functions[0]` first, then refactor. |
| `hot_potato` | High complexity, high churn, `--coverage` omitted | Check `test_co_change_ratio` and `coupled_tests`. If `0%` test co-change across `>= 3` commits, treat as unprotected and add tests first. |
| `heating_up` | Moderate hotspot score | Prioritize if `trajectory == "early_warning"` or `"boiling_over"`; cheaper to tighten before it hits critical. |
| `stable_complex` | High complexity, minimal churn | **Leave alone.** Refactoring quiet working code adds churn without velocity payback. |
| `healthy` | Low complexity or low churn | No refactoring needed. |

## 3. Reading Trajectory, Shape, and Coupling

- **Trajectory (`ΔC / Δt`):**
  - `boiling_over` / `early_warning` (`complexity_delta > 0`) → actively getting harder every PR; intervene first.
  - `chronic` (`ΔC ≈ 0`) → steady tax; tackle after boiling-over files.
  - `cooling_down` (`complexity_delta < 0`) → recent refactoring is working; avoid piling on unnecessary churn.
- **Complexity Shape (`shape` + `max_nesting`):**
  - `deeply_nested` (`d >= 4`) → tangled control flow/state machine; decompose with guard clauses and extracted helpers.
  - `flat_dispatcher` (`d <= 2`, high cognitive/cyclomatic) → long CLI/router switch; lower cognitive hazard than nested logic of the same score.
- **Temporal Coupling (`coupled_files[]`):**
  - Pairs with `coupling_ratio >= 0.6` change in lockstep; inspect for shared state, duplicated logic, or leaky boundaries before refactoring either file in isolation.
- **Test Co-Change (`test_co_change_ratio`, `coupled_tests[]`):**
  - Package-scoped fraction of commits where a test changed alongside the file. Use `coupled_tests[]` to locate the exact test suite to run and extend before editing.

## 4. Reading `test_hotspots[]` (Test Change & Gravity Watch)

Interpret flagged tests by their `group` and `gravity`:

- **`critical` (`golden`, custom invariant groups):** high deletion share (`rewrite_ratio`) or edits in `fix_commits` warrant checking the git diff against the actual requirement before updating baselines further.
- **`high` (`business_logic`):** high `rewrite_ratio` signals potential behavioral drift or weakened assertions. Confirm the business rule changed rather than relaxing expectations.
- **`medium` (`integration`, `helper`):** `solo_commits >= 2` (test-only edits with zero prod changes) points to flakiness, timing hacks, or fixture fragility; high `cognitive`/`max_nesting` points to complex branching logic inside tests.
- **`low` (`unit`):** high `rewrite_ratio` + high `coupled_prod_count` points to over-mocked tests tied to internal wiring; shift assertions to public interfaces.

## 5. Handling `hot-potato check` Failures on a PR

- **`regression`:** a hotspot's complexity rose by `>= min_complexity_delta`. Check `function_deltas[]` for the exact function that grew, extract logic to flatten nesting, and re-run `hot-potato check`.
- **`high_gravity_tests_touched` (advisory):** verify the underlying spec changed intentionally before merging.
- **`pr_touched_tests == false`** alongside a touched hotspot: add or update tests covering the changed behavior.
- Emergency override: apply the `hot-potato:allow` PR label only when a deliberate complexity spike is documented for follow-up.
