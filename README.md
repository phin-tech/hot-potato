# 🥔 hot-potato

**Find the 3% of your codebase where refactoring actually pays back.**

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE) · **[Live Sample Dashboards &rarr;](https://docs.phin.tech/hot-potato/)** · **[User Guide (`docs/GUIDE.md`)](docs/GUIDE.md)** · **[Companion: `eww-gross` &rarr;](https://docs.phin.tech/eww-gross/)**

`hot-potato` cross-references AST cognitive complexity with recency-weighted git velocity, complexity trajectories ($\Delta C / \Delta t$), and optional test coverage. It ships as a single offline Rust binary with embedded `tree-sitter` grammars — no language servers, daemon processes, or network calls.

---

## Why Refactoring Everything Complex Is a Trap

Static linters rank every 600-line parser or legacy migration at the top of your tech-debt backlog. Most of those files are touched once a year. Rewriting complex code that nobody edits does not speed up your team — it burns a week and introduces fresh regressions into battle-tested logic.

Git churn alone has the opposite blind spot: a `CHANGELOG` or localization map changes every day with near-zero structural risk.

Refactoring only pays compound interest where **high cognitive complexity** collides with **high edit velocity**:

$$\text{Hotspot Score} \propto \sqrt{C_{\text{norm}} \times V_{\text{norm}}}$$

Because `hot-potato` uses a geometric mean, a file needs *both* signals to rank as a hotspot:

- **🔵 Stable Complex** (high complexity, near-zero velocity) → **Leave it alone.** Quiet code is not taxing your PRs.
- **🟠 Covered Hot Potato** (high complexity, high velocity, $\ge 50\%$ coverage) → **Refactor now.** Best ROI; existing tests guard behavior while you split functions.
- **🔴 Unprotected Hot Potato** (high complexity, high velocity, $< 50\%$ coverage) → **Add characterization tests first.** Every edit here risks silent breakage.
- **🔥 Boiling Over ($\Delta C / \Delta t > 0$)** → **Intervene immediately.** Complexity is actively climbing on recent commits.

---

## Quickstart

### Install

```bash
# Install the Rust CLI
cargo install --git https://github.com/phin-tech/hot-potato

# Install the coding-agent skill (setup + report interpretation)
npx skills add phin-tech/hot-potato
```

### 1. Scan repository hotspots

```bash
hot-potato scan --since 180d --top 15
```

```text
🥔 hot-potato scan  (window: 180d, half-life: 90d, commits: 312, files: 184)
   filtered 2 bulk commit(s) exceeding max_files_per_commit
   down-weighted 9 net-deletion/cleanup commit(s)

STATUS        SCORE    COG  NEST   CMTS   TST%  FILE
----------------------------------------------------------------------------------------
🔥 HOT POTATO  86.4     94     6     28    14%  src/billing/checkout.rs [nested(d=6)] [🔥 BOILING OVER ΔC +24 ▂▃▄▅▇█]
              └─ fn apply_promotions (L142-L268): cog=58, cyc=24, nested(d=6), cmts=19, fn-score=88.2
🟡 HEATING UP  54.2     41     4     12    75%  src/auth/session.rs [nested(d=4)] [⚡ EARLY WARN ΔC +14 ▁▂▃▅▆█]
🔵 STABLE      14.0    112     5      1   100%  src/legacy/xml_import.rs [nested(d=5)]
```

### 2. Overlay test coverage & build an offline HTML dashboard

Pass `--coverage` to split critical hotspots into **🔴 Unprotected** vs **🟠 Covered**, and `--html` to write a self-contained interactive quadrant plot with Function X-Ray drawers:

```bash
hot-potato --coverage lcov.info scan \
  --format json --output hot-potato-report.json \
  --html hot-potato-dashboard.html
```

### 3. Gate pull requests against hotspot regressions

Fail CI (exit code `1`) only when a PR adds cognitive complexity (`ΔC >= +2`) to an existing critical hotspot (`score >= 70`), while celebrating complexity paydowns as **🟢 Cooldown Wins**:

```bash
hot-potato check --base origin/main
```

### 4. Inspect a single file in depth

Rank every function inside a file by function-level git hunk velocity, view its 6-snapshot complexity sparkline, and list temporally coupled production and test files:

```bash
hot-potato explain src/billing/checkout.rs
```

---

## Supported Languages & Coverage Formats

### Languages

Embedded `tree-sitter` grammars compute Cognitive Complexity, Cyclomatic Complexity, Max Nesting (`nested` vs `flat-dispatch`), SLOC, and exact function line spans for **Stage 2 Function X-Ray**.

| Language | Extensions | Parser | Function X-Ray |
| :--- | :--- | :--- | :--- |
| **Go** | `.go` | Embedded `tree-sitter-go` | Yes |
| **Python** | `.py`, `.pyi` | Embedded `tree-sitter-python` | Yes |
| **TypeScript / TSX** | `.ts`, `.tsx`, `.mts`, `.cts` | Embedded `tree-sitter-typescript` | Yes |
| **JavaScript / JSX** | `.js`, `.jsx`, `.mjs`, `.cjs` | Embedded `tree-sitter-javascript` | Yes |
| **Rust** | `.rs` | Embedded `tree-sitter-rust` | Yes |
| **Elixir** | `.ex`, `.exs` | Embedded `tree-sitter-elixir` | Yes |
| **Fallback (17 exts)** | `.java`, `.kt`, `.kts`, `.swift`, `.rb`, `.php`, `.c`, `.h`, `.cc`, `.cpp`, `.cxx`, `.hpp`, `.cs`, `.scala`, `.sh`, `.bash`, `.zsh` | Built-in indentation + branch estimator | File-level only |

### Coverage Formats (`--coverage`)

Format is auto-detected from file contents. Whenever a report includes branch counts, `hot-potato` uses **branch coverage** over line coverage.

| Format | Produced By | Coverage Basis |
| :--- | :--- | :--- |
| **LCOV** (`lcov.info`) | Jest, Vitest, `pytest-cov`, `cargo-llvm-cov`, `cargo-tarpaulin`, Elixir `lcov_ex` | Branch (`BRH/BRF`), fallback to Line (`LH/LF`) |
| **Coverage JSON** (`coverage.json`, `coverage-summary.json`) | Python `coverage.py` / `pytest-cov`, Jest / Vitest / Istanbul `json-summary` | Branch when recorded, fallback to Line / Statement |
| **Go Coverprofile** (`cover.out`) | `go test -coverprofile=cover.out ./...` | Statement block coverage (module paths auto-stripped) |

---

## GitHub Actions Setup

> **Important:** Always set `fetch-depth: 0` on `actions/checkout` so `hot-potato` can read full git velocity and historical complexity snapshots.

### PR Regression Check (`.github/workflows/hot-potato-pr.yml`)

Posts an auto-updating sticky PR comment, flags edits to high-gravity golden/domain tests, and lets maintainers override intentional complexity bumps with the `hot-potato:allow` PR label:

```yaml
name: Hot Potato PR Check
on:
  pull_request:

permissions:
  contents: read
  pull-requests: write

jobs:
  hotspot-check:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - uses: phin-tech/hot-potato@main
        with:
          mode: pr
          comment: "true"
          advisory: "true"             # default: non-blocking visibility; set "false" to enforce gate
          # coverage-file: lcov.info   # optional: generate coverage in a prior step
```

### Weekly Hotspot Dashboard & Artifacts (`.github/workflows/hot-potato-dashboard.yml`)

Maintains a single pinned `🥔 Hot Potato Dashboard` GitHub Issue and uploads the interactive offline HTML dashboard and `schema_version: 1` JSON report:

```yaml
name: Hot Potato Dashboard
on:
  push:
    branches: [main]
  schedule:
    - cron: "0 9 * * 1" # Mondays at 09:00 UTC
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

      - uses: actions/upload-artifact@v4
        with:
          name: hot-potato-dashboard
          path: |
            hot-potato-dashboard.html
            hot-potato-report.json
```

---

## Documentation & License

- **[Live Interactive Sample Reports](https://docs.phin.tech/hot-potato/)** — Explore real offline HTML dashboards (Alexandria Elixir/TS/Go with coverage overlay, `hot-potato` self-scan, and companion [`eww-gross`](https://docs.phin.tech/eww-gross/) hygiene report).
- **[User Guide & Playbook (`docs/GUIDE.md`)](docs/GUIDE.md)** — Reading the Quadrant Plot and $\Delta C / \Delta t$ trajectories, refactoring decision playbook, Test Co-Change & Test Change / Gravity Watch, coverage one-liners for every language, GitHub Actions rollout recipes, and the full `.hotpotato.yaml` reference.
- **[Agent Skill (`skills/hot-potato/SKILL.md`)](skills/hot-potato/SKILL.md)** — Install with `npx skills add phin-tech/hot-potato` to let coding agents configure `.hotpotato.yaml`, wire coverage/CI, and interpret JSON reports.
- **[Architecture & Scoring Internals (`DESIGN.md`)](DESIGN.md)** — Normalization math, Stage 1 / Stage 2 git pipeline, and JSON schema design.

Licensed under the [Apache License 2.0](LICENSE).
