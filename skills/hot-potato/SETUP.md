# Setting Up `hot-potato`

Complete every applicable step below for the target repository.

## 1. Install the CLI

- Local dev (Rust toolchain installed):
  ```bash
  cargo install --git https://github.com/phin-tech/hot-potato
  ```
- GitHub Actions: reference `phin-tech/hot-potato@main` directly (builds the Rust binary automatically in the composite action).

## 2. Create `.hotpotato.yaml`

Inspect the repository layout first (languages, monorepo packages, generated folders, and high-stakes test folders such as golden fixtures, pricing/billing/auth specs, and integration suites). Write `.hotpotato.yaml` at repo root with only the overrides this repo needs:

```yaml
since: 180d
half_life: 90d
max_files_per_commit: 50
cleanup_commit_weight: 0.25
top: 20

exclude:
  - "**/generated/**"

coverage:
  min_safe_pct: 50.0

policy:
  hotspot_threshold: 70
  warning_threshold: 45
  min_complexity_delta: 2

# Custom groups match top-down before built-in defaults
# (golden=critical, business_logic=high, integration=medium, helper=medium, unit=low).
tests:
  use_defaults: true
  groups:
    - name: golden
      gravity: critical
      paths: ["**/golden/**", "**/__snapshots__/**", "**/*.snap"]
      why: "Ground-truth outputs — frequent rewrites risk rubber-stamping regressions."
    - name: domain-invariants
      gravity: high
      paths: ["tests/billing/**", "tests/auth/**"]
      why: "Core business rules — verify spec changed before mutating assertions."
```

Completion check: run `hot-potato scan --top 10` and verify generated/vendored files are excluded and test groups classify as intended in `test_hotspots[]`.

## 3. Wire Coverage (Recommended)

`hot-potato --coverage <path>` accepts `lcov.info`, `coverage.json` (`pytest-cov` / Istanbul `coverage-summary.json`), and Go `cover.out`. Generate coverage before scanning:

- **Vitest / Jest:** `npx vitest run --coverage --coverage.reporter=lcov` → `coverage/lcov.info`
- **pytest:** `pytest --cov --cov-branch --cov-report=json:coverage.json`
- **Go:** `go test -coverprofile=cover.out ./...`
- **Rust:** `cargo llvm-cov --lcov --output-path lcov.info`
- **Elixir:** `MIX_ENV=test mix test --cover --export-coverage cover` (convert `:cover` output to LCOV)
- **Polyglot monorepos:** normalize `SF:` paths to repo-relative paths and concatenate into a single `merged.lcov`.

## 4. Add GitHub Actions Workflows

Always configure `actions/checkout@v4` with **`fetch-depth: 0`** — shallow clones break velocity, trajectories, and temporal coupling.

### PR Regression Check (`.github/workflows/hot-potato-pr.yml`)

```yaml
name: Hot Potato PR Check
on:
  pull_request:
    types: [opened, synchronize, reopened, labeled, unlabeled]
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
      - uses: phin-tech/hot-potato@main
        with:
          mode: pr
          advisory: "true" # switch to "false" once baseline hotspots are triaged
          # coverage-file: coverage/lcov.info
```

### Weekly / Push Dashboard + HTML Artifact (`.github/workflows/hot-potato-dashboard.yml`)

```yaml
name: Hot Potato Dashboard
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
          # coverage-file: coverage/lcov.info
      - uses: actions/upload-artifact@v4
        with:
          name: hot-potato-dashboard
          path: |
            hot-potato-dashboard.html
            hot-potato-report.json
```

Completion check: confirm both workflows pass YAML syntax checks and include `fetch-depth: 0` plus `issues: write` / `pull-requests: write`.
