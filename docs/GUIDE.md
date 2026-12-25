# Hot Potato Guide & Engineering Playbook

This guide covers how `hot-potato` scores codebases, how to sequence refactoring work without wasting cycles on quiet legacy files, how to configure test gravity and coverage overlays, and how to run `hot-potato` in CI.

## Contents

1. [Reading the Quadrant Plot & Complexity Velocity](#1-reading-the-quadrant-plot--complexity-velocity)
2. [Why Refactor (and When to Leave Code Alone)](#2-why-refactor-and-when-to-leave-code-alone)
3. [Test Co-Change & Test Slop / Gravity Watch](#3-test-co-change--test-slop--gravity-watch)
4. [Wiring Up Coverage](#4-wiring-up-coverage)
5. [GitHub Actions Playbook](#5-github-actions-playbook)
6. [Full `.hotpotato.yaml` Reference](#6-full-hotpotatoyaml-reference)

---

## 1. Reading the Quadrant Plot & Complexity Velocity

### How the Hotspot Score Works (0–100)

`hot-potato` measures two independent axes for every non-generated source file in your repository and combines them with a geometric mean:

1. **Normalized Complexity ($C_{\text{norm}} \in [0, 1]$):**
   - Blends **50% file-level cognitive complexity** and **50% single-worst-function cognitive complexity**, each log-normalized against your repo's 95th percentile (with floors of `40` for files and `15` for functions).
   - Blending file and max-function complexity prevents a 1,200-line file full of trivial 3-line getters from outranking a 250-line file containing one 75-cognitive-point state machine.
2. **Normalized Git Velocity ($V_{\text{norm}} \in [0, 1]$):**
   - Streams `git log --no-merges --numstat -M` across the `since` window (default `180d`), weighting each commit by exponential recency decay $w = 0.5^{\text{age\_days} / \text{half\_life}}$ (default `half_life: 90d`) and tracking file renames forward to their current path.
   - **Automatic noise filtering:** Skips commits in `.git-blame-ignore-revs`, bot authors (`*[bot]*`, `dependabot*`, `renovate*`, `github-actions*`), commits tagged with `hot-potato:ignore` / `[skip-hotspot]`, and repo-wide bulk formatting commits touching more than `max_files_per_commit` (default `50`).
   - **Cleanup discount:** Net-deletion cleanup commits (deletions $\ge 20$ and $> 3\times$ insertions, or cleanup commit subjects with net deletions) and pure-deletion file edits (`+0 / -N`) are multiplied by `cleanup_commit_weight` (default `0.25`) so deleting dead code never heats up a file.

The base score $100 \times \sqrt{C_{\text{norm}} \times V_{\text{norm}}}$ is then adjusted by three multipliers (and clamped to `0–100`):

- **Bug-fix boost:** Up to **`+15%`** proportional to the fraction of commits whose subject contains bug-fix tokens (`fix`, `bug`, `hotfix`, `revert`, `regression`, `crash`, `patch`).
- **Trajectory multiplier:** **`0.5×` to `1.5×`** (`1 + 0.25 × v_C_norm`) based on whether the file's cognitive complexity is rising or falling over recent snapshots.
- **Coverage penalty (when `--coverage` is supplied):** Up to **`+20%`** for `0%` test coverage (`1 + 0.20 × (1 - coverage_pct / 100)`), tapering to `1.0×` at `100%` coverage.

### The Quadrants

| Quadrant | Badge | Condition (Default Thresholds) | What It Means |
| :--- | :--- | :--- | :--- |
| **Unprotected Hot Potato** | `🔴 UNPROTECTED` | `score >= 70` and `--coverage` loaded with `< 50%` coverage (or uncovered) | High complexity, frequent edits, and weak test protection. Highest bug risk in the repo. |
| **Covered Hot Potato** | `🟠 HOT COVERED` | `score >= 70` and `--coverage` loaded with `>= 50%` coverage | High complexity and frequent edits, backed by an existing test suite. Best immediate refactoring ROI. |
| **Hot Potato** | `🔥 HOT POTATO` | `score >= 70` (when run *without* `--coverage`) | Critical complexity × velocity hotspot. Pass `--coverage` to split into Unprotected vs Covered. |
| **Heating Up** | `🟡 HEATING UP` | `45 <= score < 70` | Moderate-to-high complexity and velocity. Cheap to simplify now before it crosses `70`. |
| **Stable Complex** | `🔵 STABLE` | `score < 45`, `complexity_norm >= 0.65`, `velocity_norm < 0.25` | Dense or legacy code that almost never changes. Do not refactor for its own sake. |
| **Healthy** | `✅ HEALTHY` | All remaining files | Manageable complexity and/or low churn. No action needed. |

> **Why `🔥 HOT POTATO` stays distinct without `--coverage`:** `hot-potato` never guesses that a file is untested just because you didn't pass a coverage file. `🔴 UNPROTECTED` and `🟠 HOT COVERED` appear only when coverage data is loaded.

### Complexity Shapes (`nested` vs `flat-dispatch`)

Two files with cognitive complexity `45` can feel completely different to edit. `hot-potato` tags every file and function with its control-flow shape:

- **`nested(d=N)` (`deeply_nested`):** `max_nesting >= 4`. Deeply nested conditionals, loops, and error branches where state interacts combinatorially. Hardest for humans and agents to modify safely.
- **`flat-dispatch(d=N)` (`flat_dispatcher`):** `max_nesting <= 2` with `cognitive >= 15` or `cyclomatic >= 10`. Wide `match` / `switch` tables, CLI command routers, or event reducers. Each arm is local and independent.
- **`d=N` (`balanced`):** `max_nesting <= 3` without heavy flat branching.

### Complexity Velocity ($\Delta C / \Delta t$) & Trajectories

A single snapshot cannot tell you whether a score-68 file is a burning trash fire that doubled in complexity this month or a former score-92 monster that your team is actively dismantling.

For the top hotspots (`--top N`, or top `40+` when generating JSON/HTML), `hot-potato` samples up to **6 chronological git snapshots** across the `since` window (including the baseline commit just prior to the window via `git log --follow`, preserving history across file renames) and parses each historical revision with `tree-sitter`.

From that time series, it computes:
- **$\Delta C$ (`complexity_delta`):** Net cognitive complexity change from the oldest snapshot in the window to `HEAD`.
- **$v_C$ (`complexity_velocity`):** Recency-weighted rate of change in **cognitive points per 30 days**.
- **$\delta_C$ (`complexity_drift_per_commit`):** Average cognitive points added or removed per commit ($\Delta C / \text{commits}$).

| Trajectory | Badge | Trigger Criteria | How to Read It |
| :--- | :--- | :--- | :--- |
| **Boiling Over** | `🔥 BOILING OVER` | `ΔC >= +5`, normalized $v_C \ge +0.25$, and (`score >= 70` or `cognitive >= 45`) | An already heavy module is accumulating new branches on nearly every PR. Stop piling onto it. |
| **Early Warning** | `⚡ EARLY WARN` | `ΔC >= +5`, normalized $v_C \ge +0.25$, below critical size, with rapid growth (`ΔC >= +10` or `+50%`) | A smaller file is ballooning fast. Splitting an abstraction out now takes an hour instead of a sprint. |
| **Chronic** | `🔁 CHRONIC` | Hotspot or `Heating Up` file with flat drift (`-5 < ΔC < +5`) | Consistently complex and frequently edited, taxing reviews every week without actively spiking. |
| **Cooling Down** | `❄️ COOLING DOWN` | `ΔC <= -5` and normalized $v_C \le -0.20$ | Refactoring is working — cognitive complexity is dropping measurably across recent commits. |
| **Steady** | `→ STEADY` | Stable or healthy files without notable drift | Normal background activity. |

---

## 2. Why Refactor (and When to Leave Code Alone)

Use quadrants, trajectories, and shapes together to sequence engineering work in order of actual payback.

### Priority 1: `🟠 Covered Hot Potato` + `🔥 Boiling Over` (Refactor Immediately)

These files tax your team every week *and* already have $\ge 50\%$ test coverage. You do not need permission or a multi-week test-writing spike — run `hot-potato explain <file>` to identify the top 1–2 functions by `fn-score`, extract pure helpers to pull max nesting down to `d <= 3`, and verify the paydown with `hot-potato check`.

### Priority 2: `🔴 Unprotected Hot Potato` (Test First, Then Split)

Resist the urge to restructure an `UNPROTECTED` hotspot straight away. High velocity + high nesting + low coverage means unstated edge cases live inside those nested `if`/`else` blocks.

1. Run `hot-potato explain <file>` to find the exact function lines absorbing the most commits (`CMTS` and `SCORE` in the Function X-Ray table).
2. Write characterization tests around that function's inputs and outputs *without* changing its internal structure.
3. Re-run your test suite with coverage and confirm the file graduates from `🔴 UNPROTECTED` to `🟠 HOT COVERED`.
4. Now decompose the function safely.

### Priority 3: `🟡 Heating Up` + `⚡ Early Warning` (Opportunistic Boy-Scouting)

You rarely need a dedicated ticket for `Heating Up` files. Instead, when a feature PR touches one, avoid adding a fourth nesting level. Extract the new branch into a focused helper function so the file cools down instead of crossing `70`.

### Priority 4: `flat-dispatch` Hotspots (Check Before Splitting)

If a file ranks high because of a 30-arm `match` or HTTP route table (`[flat-dispatch(d=1)]` or `[flat-dispatch(d=2)]`), read the Function X-Ray before breaking it up:

- If each arm is 2–5 lines delegating to a handler, **leave the dispatcher intact** — indirection won't make it clearer.
- If individual arms contain nested loops and validation (`d >= 4`), extract those arms into named handler functions while keeping the flat dispatch table in one place.

### Do Not Touch: `🔵 Stable Complex`

When `src/legacy/billing_v1_parser.go` has cognitive complexity `130` and `0` or `1` commits in the last 180 days, **leave it alone**:

- Nobody is waiting on code reviews in that file.
- Nobody is introducing fresh bugs into it because nobody is editing it.
- Rewriting it trades known, quiet behavior for brand-new edge-case bugs with zero velocity return.

Only revisit a `Stable Complex` file when product roadmap work forces it back into active development.

### Finding Clean Seams with `explain`

Before splitting a hotspot, run:

```bash
hot-potato explain src/payments/checkout.py
```

Check two sections at the bottom of the output:
- **Function X-Ray:** Often 80% of a 900-line file's complexity and commits live inside *one* 110-line function. Extract helpers from that function rather than reorganizing the whole module.
- **Temporally Coupled Source Files:** If `src/payments/checkout.py` and `src/discounts/coupons.py` co-change in `75%` of commits, they share hidden knowledge. Moving shared rule evaluation into one cohesive domain module eliminates shotgun surgery across both files.

---

## 3. Test Co-Change & Test Slop / Gravity Watch

Line coverage tells you whether a line executed during a test run — not whether assertions are meaningful, whether changes are landing without test updates, or whether brittle mocks are churning your team to a standstill. `hot-potato` tracks test health directly from git history and AST analysis.

### Package-Scoped Test Co-Change (`Test Δ` / `TST%`)

For every production file, `hot-potato` measures **Test Co-Change**: the fraction of commits touching that production file that also modified at least one test file *in the same package scope*.

- **Single-package repos:** Standard roots (`src/`, `lib/`, `pkg/`, `cmd/`, `internal/`, `app/`) and standard test roots (`test/`, `tests/`, `spec/`, `specs/`, `__tests__/`, `e2e/`, `integration/`) share the root scope automatically. Editing `src/score.rs` alongside `tests/cli_integration.rs` counts as a test co-change.
- **Monorepos:** Workspace directories (`packages/<name>`, `apps/<name>`, `services/<name>`, `crates/<name>`, `libs/<name>`, `modules/<name>`) and distinct top-level sub-packages (`editor/...` vs `server/...`) are isolated to their own package scope. A commit touching `editor/src/nodes.ts` and `server/test/channel_test.exs` will **not** falsely credit `editor/src/nodes.ts` with test updates (unless the normalized companion file stems match directly, such as `publishing.ex` and `publishing_test.exs`).

**How to read `TST%` / `Test Δ`:**
- **`[0% test Δ]` on a file with $\ge 3$ commits:** Changes are repeatedly shipping to an active file without a single accompanying test edit.
- **`>= 60%` test co-change:** Healthy habit — behavioral changes in this module routinely ship with test updates.

### Classifying Tests by Gravity (`tests.groups`)

Not all test churn carries the same risk. Constantly rewriting a unit test's mocks is annoying tech debt; constantly rewriting golden snapshots or pricing invariants during bug fixes means regressions are likely being rubber-stamped into "expected output."

`hot-potato` classifies test files into **gravity tiers**, evaluating your custom `tests.groups` in `.hotpotato.yaml` **first** (in top-to-bottom order — custom groups can match non-code golden/fixture directories directly), followed by built-in defaults when `tests.use_defaults: true` (built-in `business_logic`, `integration`, and `helper` patterns require standard test filenames/directories so production paths like `src/domain/payment.ts` are never misclassified):

| Gravity | Badge | Score Multiplier | PR Advisory? | Built-in Default Groups (`use_defaults: true`) |
| :--- | :--- | :--- | :--- | :--- |
| `critical` | 🔴 `CRITICAL` | `1.50×` | **Yes** | **`golden`**: `**/golden/**`, `**/__snapshots__/**`, `**/*.snap`, `**/testdata/**` |
| `high` | 🟠 `HIGH` | `1.25×` | **Yes** | **`business_logic`**: `**/domain/**`, `**/contract/**`, `**/acceptance/**`, `**/scenarios/**`, `**/spec/**/*_spec.*`, `**/spec/**/*.spec.*` |
| `medium` | 🟡 `MEDIUM` | `1.00×` | No | **`integration`** (`**/integration/**`, `**/e2e/**`, `**/*.e2e.*`, `**/*_{controller,live,channel,api}_test.*`, `**/cli.test.*`) and **`helper`** (`**/test{,s}/support/**`, `**/conftest.py`, `**/factories/**`, `**/*_helper.*`) |
| `low` | 🔵 `LOW` | `0.85×` | No | **`unit`**: Any remaining test file (`tests/`, `test/`, `__tests__/`, `*_test.{go,rs,py,exs}`, `test_*.py`, `*.{test,spec,e2e}.*`) |

#### Configuring Custom Test Groups in `.hotpotato.yaml`

Define domain-specific test folders in `.hotpotato.yaml` with a clear `why` note — `hot-potato` surfaces that exact guidance in terminal scans, HTML dashboards, and PR review comments:

```yaml
tests:
  use_defaults: true   # keep built-in golden, business_logic, integration, helper, unit
  groups:
    - name: discount-invariants
      gravity: critical
      paths:
        - "tests/discounts/**"
        - "tests/pricing/**"
      why: "Discount & pricing invariants — never mutate expected totals without a signed-off spec change."

    - name: golden
      gravity: critical
      paths:
        - "crates/compiler/snapshots/**"
        - "testdata/wire_protocol/**"
      why: "Wire-format golden fixtures — verify backward compatibility before updating snapshots."

    - name: integration
      gravity: medium
      paths:
        - "tests/api/**"
        - "e2e/**"
      why: "Expected to evolve with HTTP endpoints; watch for solo flake fixes and deep nesting."

    - name: unit
      gravity: low
      paths:
        - "src/**/*.test.ts"
      why: "Fast unit specs — high rewrite % indicates mocks coupled to private implementation details."
```

### Reading Test Slop & Gravity Watch Signals

Purely additive test suites — where new features add new test cases with near-zero deletions and clean 1:1 co-change — stay completely off the watch list. **Test Slop & Gravity Watch** flags test artifacts scoring `>= 35.0` across five signals:

| Column | Field | What High Values Signal |
| :--- | :--- | :--- |
| **`RW%`** (Rewrite %) | `lines_deleted / (lines_added + lines_deleted)` (40% intensity weight) | **`>= 30%`**: Assertions, snapshots, or mocks are constantly being deleted and rewritten. On `critical`/`high` groups, check for rubber-stamped snapshot updates (`jest -u`); on `unit` tests, mocks are coupled to internals. |
| **`SOLO`** (Solo Edits) | `solo_commits / commits` (30% intensity weight) | **`>= 2` solo commits**: Test file was edited repeatedly in commits that touched **zero** production source files — classic signature of flaky tests, sleep/retry band-aids, or fragile shared fixtures. |
| **`Cog / Nest`** | `cognitive` & `d=N` (20% intensity weight) | **`d >= 3`**: Conditional `if`/`for`/`try` control flow *inside* test code ("tests that need their own tests"). Flatten into table-driven cases. |
| **`FAN`** (Prod Fan-In) | `coupled_prod_count` (10% intensity weight) | **`>= 5` prod files**: Omnibus "god test" coupled to half the package; any internal refactor breaks it. |
| **Fix-Commit Edits** | `fix_commits` (`+0.35` / `+0.20` intensity bonus) | `critical` (or `high`-gravity rewritten) tests modified inside `fix:` / `bug:` commits — verify the fix didn't just weaken the test assertion to make CI green. |

### PR High-Gravity Advisories

When `hot-potato check` runs on a pull request that modifies any `critical` or `high` gravity test file, it adds a **non-blocking** `⚖️ High-Gravity Tests Modified (Advisory)` section to the terminal output and sticky PR comment listing each touched spec and its configured `why` rule. Legitimate spec updates merge cleanly without label friction, while reviewers get an immediate heads-up to scrutinize assertion diffs.

---

## 4. Wiring Up Coverage

Pass `--coverage <path>` on the CLI (or set `coverage.file` in `.hotpotato.yaml`). `hot-potato` inspects the file contents automatically — filenames do not matter — and always prefers **branch coverage** when branch totals are present, because deeply nested hotspots hide bugs in untaken branches even when line coverage looks respectable.

### Copy-Paste One-Liners by Ecosystem

#### JavaScript / TypeScript — Jest

```bash
npx jest --coverage --coverageReporters=lcov
hot-potato --coverage coverage/lcov.info scan
```

*(Alternatively, `--coverageReporters=json-summary` produces `coverage/coverage-summary.json`, which `hot-potato` also parses directly.)*

#### JavaScript / TypeScript — Vitest

```bash
npx vitest run --coverage.enabled --coverage.reporter=lcov
hot-potato --coverage coverage/lcov.info scan
```

#### Python — `pytest-cov`

Include `--cov-branch` so `hot-potato` evaluates branch coverage rather than statement-only coverage:

```bash
pytest --cov=src --cov-branch --cov-report=lcov:lcov.info
hot-potato --coverage lcov.info scan

# Or with coverage.py JSON format:
pytest --cov=src --cov-branch --cov-report=json:coverage.json
hot-potato --coverage coverage.json scan
```

#### Go — `go test`

`hot-potato` strips Go module prefixes (e.g., `github.com/acme/payments/internal/ledger/post.go` → `internal/ledger/post.go`) automatically:

```bash
go test -coverprofile=cover.out ./...
hot-potato --coverage cover.out scan
```

#### Rust — `cargo-llvm-cov`

```bash
cargo llvm-cov --lcov --output-path lcov.info
hot-potato --coverage lcov.info scan
```

#### Elixir — `mix test --cover` (via `lcov_ex`)

Built-in `mix test --cover` writes HTML/Erlang coverdata by default; wire [`lcov_ex`](https://hex.pm/packages/lcov_ex) as your `test_coverage` tool in `mix.exs` (`test_coverage: [tool: LcovEx]`) so `mix test --cover` emits `cover/lcov.info`:

```bash
mix test --cover
hot-potato --coverage cover/lcov.info scan
```

---

## 5. GitHub Actions Playbook

### Prerequisite: `fetch-depth: 0`

GitHub's `actions/checkout@v4` fetches a single commit (`fetch-depth: 1`) by default. On a shallow clone, every file looks like it has 1 commit and zero complexity trajectory. Always configure `fetch-depth: 0`, and optionally set `strict-shallow: "true"` in CI so misconfigured workflows fail loudly instead of producing degraded scores:

```yaml
- uses: actions/checkout@v4
  with:
    fetch-depth: 0
```

### Playbook A: PR Regression Gate (`mode: pr`)

`hot-potato check` compares changed files against the PR merge-base and categorizes hotspot edits into three buckets:

- **🔴 Hotspot Regressions:** An existing hotspot gained cognitive complexity `>= policy.min_complexity_delta` (default `+2`).
  - **Blocking rule:** Only critical hotspots (`score >= policy.hotspot_threshold`, default `70`) fail the check with exit code `1`. `Heating Up` files (`45 <= score < 70`) appear in the table as early warnings without blocking merges.
- **🟡 Touched Existing Hotspots (Advisory):** A hotspot was modified without increasing complexity (`ΔC` between `-1` and `+1`). Also warns if the PR changed a hotspot without updating any test files.
- **🟢 Cooldown Wins:** Celebrates PRs that reduce cognitive complexity by `<= -2` on an existing hotspot (or any active complex file with `base_cognitive >= 15` and `commits >= 3`).

#### Recommended Rollout: Advisory First, Blocking Second

1. **Week 1 (Visibility — Action Default):** The GitHub Action defaults to `advisory: "true"`, posting sticky PR comments with hotspot scores, function deltas, and high-gravity test advisories without failing builds while your team calibrates `.hotpotato.yaml`.
2. **Week 2+ (Enforcement):** Set `advisory: "false"` to block merges on critical hotspot regressions (`score >= 70`, `ΔC >= +2`). When an urgent production incident genuinely requires adding a branch to a critical hotspot before refactoring, add the **`hot-potato:allow`** label to the PR and re-run the job to bypass the gate cleanly with an audit trail.

```yaml
name: Hot Potato PR Gate
on:
  pull_request:
    branches: [main]

permissions:
  contents: read
  pull-requests: write

jobs:
  hot-potato:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0

      # Optional: run tests with coverage first so the PR report shows 🔴 vs 🟠
      # - run: cargo llvm-cov --lcov --output-path lcov.info

      - uses: phin-tech/hot-potato@main
        with:
          mode: pr
          advisory: "false"
          comment: "true"
          allow-label: "hot-potato:allow"
          strict-shallow: "true"
          # coverage-file: lcov.info
```

### Playbook B: Pinned Dashboard Issue & Offline HTML Artifacts (`mode: dashboard`)

In `dashboard` mode, the action runs a full repository scan and does two things:

1. **Creates or updates a single open GitHub Issue** titled `🥔 Hot Potato Dashboard` (matched via an embedded `<!-- hot-potato-dashboard -->` HTML comment marker so it never spams duplicate issues). Pin this issue in your repository so anyone planning a sprint can see top hotspots, `❄️ Actively Cooling Down` wins, and `🧪 Test Slop & Gravity Watch` in one click.
2. **Generates `hot-potato-dashboard.html` and `hot-potato-report.json`** in the workspace root so you can upload them with `actions/upload-artifact@v4`.

Downloading `hot-potato-dashboard.html` gives you an offline, zero-dependency interactive app with:
- Clickable **Complexity × Velocity Quadrant Scatter Plot** (dot radius = SLOC).
- Sortable, filterable **Module Health Table** (`Unprotected`, `Covered Hot`, `Boiling Over`, `Early Warn`, `Cooling Down`, `Stable Complex`).
- Slide-over **Function X-Ray Drawer** with a multi-commit SVG complexity trajectory chart, co-changed test & source files, and a one-click **"Copy Agent Refactor Brief"** button formatted for coding agents or engineering tickets.

```yaml
name: Hot Potato Weekly Dashboard
on:
  push:
    branches: [main]
  schedule:
    - cron: "0 9 * * 1"
  workflow_dispatch:

permissions:
  contents: read
  issues: write

jobs:
  dashboard:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - uses: phin-tech/hot-potato@main
        with:
          mode: dashboard
          dashboard-title: "🥔 Hot Potato Dashboard"
          strict-shallow: "true"
          # coverage-file: lcov.info

      - uses: actions/upload-artifact@v4
        with:
          name: hot-potato-telemetry
          path: |
            hot-potato-dashboard.html
            hot-potato-report.json
```

### `action.yml` Inputs Reference

| Input | Default | Description |
| :--- | :--- | :--- |
| `mode` | `pr` | `'pr'` for PR complexity-delta check + sticky comment, or `'dashboard'` for pinned Issue + HTML/JSON generation. |
| `base-ref` | `""` | Base git ref for `pr` mode (defaults to `origin/${{ github.base_ref }}`, or `HEAD~1` outside PR events). |
| `advisory` | `"true"` | Report regressions in `pr` mode without failing CI (`"true"` by default until calibrated; set `"false"` to enforce blocking gate). |
| `coverage-file` | `""` | Optional path to `lcov.info`, `coverage.json` / `coverage-summary.json`, or Go `cover.out`. |
| `comment` | `"true"` | Create or update the sticky PR comment (`<!-- hot-potato-pr-comment -->`) via `gh`. |
| `allow-label` | `hot-potato:allow` | PR label name that passes `--allow-bypass` to override a failing gate. |
| `dashboard-title` | `🥔 Hot Potato Dashboard` | Issue title created/updated in `dashboard` mode. |
| `strict-shallow` | `"false"` | Fail the step if the git checkout is shallow (`fetch-depth` != `0`). |
| `token` | `${{ github.token }}` | GitHub token used by `gh` for PR comments and Dashboard issues. |
| `version` | `source` | `'source'` builds from the action checkout with Cargo; set a release tag (e.g., `v0.1.0`) to download a prebuilt binary tarball. |

---

## 6. Full `.hotpotato.yaml` Reference

`hot-potato` looks for `.hotpotato.yaml`, `.hotpotato.yml`, or `hotpotato.yaml` at the repository root (or any path passed to `--config <path>`). Every field is optional; omitted keys fall back to their compiled defaults.

### Complete Example

```yaml
# Git history window & exponential decay half-life (supports d, w, m, y suffixes)
since: 180d
half_life: 90d

# Noise filtering
max_files_per_commit: 50         # skip bulk formatting/codemod commits (0 = disable filter)
cleanup_commit_weight: 0.25      # multiplier (0.0–1.0) for net-deletion/cleanup commits & pure-deletion edits
ignore_commit_markers:
  - "hot-potato:ignore"
  - "hot-potato-ignore: true"
  - "[skip-hotspot]"

ignore_authors:
  - "*[bot]*"
  - "dependabot*"
  - "renovate*"
  - "github-actions*"

# File discovery
include_tests: false             # keep test files out of the prod hotspot table (Gravity Watch still runs)
top: 20                          # default top-N rows shown & Stage 2 X-Ray enrichment count

exclude:
  - "**/vendor/**"
  - "**/node_modules/**"
  - "**/dist/**"
  - "**/build/**"
  - "**/_build/**"
  - "**/deps/**"
  - "**/target/**"
  - "**/.git/**"
  - "**/*.pb.go"
  - "**/*.min.js"
  - "**/*.min.css"
  - "**/*.d.ts"
  - "**/*_generated.*"
  - "**/package-lock.json"
  - "**/yarn.lock"
  - "**/pnpm-lock.yaml"
  - "**/Cargo.lock"
  - "**/go.sum"
  - "**/mix.lock"
  - "**/poetry.lock"
  - "**/uv.lock"

# Coverage overlay
coverage:
  file: null                     # optional default path (e.g. "coverage/lcov.info") if --coverage is omitted
  min_safe_pct: 50.0             # < 50% -> Unprotected Hot Potato; >= 50% -> Covered Hot Potato

# Quadrant & PR gate thresholds
policy:
  hotspot_threshold: 70.0        # score >= 70 = critical Hot Potato (blocks PRs on complexity regression)
  warning_threshold: 45.0        # 45 <= score < 70 = Heating Up
  min_complexity_delta: 2        # minimum cognitive ΔC on a PR to count as Regression (+2) or Cooldown Win (-2)

# Test classification & Gravity Watch
tests:
  use_defaults: true             # append built-in golden, business_logic, integration, helper, and unit rules
  groups:
    - name: discount-invariants
      gravity: critical          # critical (1.50x) | high (1.25x) | medium (1.00x) | low (0.85x)
      paths:
        - "tests/discounts/**"
        - "tests/pricing/**"
      why: "Discount & pricing rules — never mutate assertions without a spec change."
```

### Field-by-Field Reference

| Key | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `since` | `string` | `"180d"` | Git history lookback window. Accepts `<N>d` (days), `<N>w` (weeks × 7), `<N>m` (months × 30), `<N>y` (years × 365), or raw integer days. Overridden by `scan --since`. |
| `half_life` | `string` | `"90d"` | Exponential recency-decay half-life for commit velocity and complexity velocity $v_C$. A commit `half_life` old carries weight `0.5`; twice `half_life` carries `0.25`. Overridden by `scan --half-life`. |
| `max_files_per_commit` | `usize` | `50` | Commits modifying more than this many files are excluded as bulk tree-wide sweeps (codemods, renames, mass formatting). Set to `0` to disable. |
| `cleanup_commit_weight` | `f64` | `0.25` | Weight multiplier (`0.0–1.0`) applied to net-deletion cleanup commits and individual `+0 / -N` file edits so dead-code removal does not inflate velocity. |
| `ignore_commit_markers` | `list<string>` | `["hot-potato:ignore", "hot-potato-ignore: true", "[skip-hotspot]"]` | Case-insensitive substrings checked against commit subjects and git trailers. Matching commits are skipped during velocity collection. (Commits listed in `.git-blame-ignore-revs` are also skipped automatically.) |
| `ignore_authors` | `list<string>` | `["*[bot]*", "dependabot*", "renovate*", "github-actions*"]` | Case-insensitive glob patterns matched against commit author emails (`%ae`). Literal `[` and `]` in patterns like `*[bot]*` are matched safely. |
| `include_tests` | `bool` | `false` | When `false`, test files are excluded from the main production hotspot table (they are still analyzed by **Test Slop & Gravity Watch**). Overridden by `scan --include-tests`. |
| `top` | `usize` | `20` | Number of top files displayed by `scan` and enriched with Stage 2 Function X-Ray and 6-snapshot trajectories (`json` and `html` outputs automatically enrich at least `40`). Overridden by `scan --top`. |
| `exclude` | `list<string>` | Vendor, build, lockfiles, generated globs | Repo-relative glob patterns excluded from file discovery, PR checks, and test hotspot scoring. `.gitignore` rules and `@generated` / `DO NOT EDIT` file headers (in the first 12 lines) are also respected automatically. |
| `coverage.file` | `string \| null` | `null` | Repo-relative fallback coverage file loaded automatically when it exists on disk and `--coverage` is not passed on the CLI. |
| `coverage.min_safe_pct` | `f64` | `50.0` | Coverage percentage threshold separating `🔴 Unprotected Hot Potato` (`< min_safe_pct` or missing from coverage report) from `🟠 Covered Hot Potato` (`>= min_safe_pct`). |
| `policy.hotspot_threshold` | `f64` | `70.0` | Minimum hotspot score (`0–100`) for critical hotspot status (`Hot Potato`, `Unprotected`, `Covered Hot`) and PR check blocking regressions. |
| `policy.warning_threshold` | `f64` | `45.0` | Minimum hotspot score for `🟡 Heating Up` status and advisory PR regression tracking. |
| `policy.min_complexity_delta` | `i32` | `2` | Minimum file cognitive complexity increase (`+N`) on a hotspot to trigger a PR `Regression`, or decrease (`-N`) to earn a `Cooldown Win`. |
| `tests.use_defaults` | `bool` | `true` | Append built-in `golden` (`critical`), `business_logic` (`high`), `integration` (`medium`), and `helper` (`medium`) groups after any custom `tests.groups`. Unmatched test files still fall back to `unit` (`low`). |
| `tests.groups[].name` | `string` | — | Group label shown in **Test Slop & Gravity Watch** and PR advisories (e.g., `discount-invariants`, `golden`). |
| `tests.groups[].gravity` | `enum` | — | One of `critical` (`1.50×`), `high` (`1.25×`), `medium` (`1.00×`), or `low` (`0.85×`). `critical` and `high` trigger PR advisories when modified. |
| `tests.groups[].paths` | `list<string>` | — | Repo-relative glob patterns matched against file paths. First matching group wins. |
| `tests.groups[].why` | `string \| null` | Gravity-specific default | Plain-English guidance displayed in scan verdicts and PR review comments explaining why edits to this group deserve scrutiny. |
