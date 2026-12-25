# 🥔 hot-potato

**Cross-reference code complexity with temporal git velocity (and optional test coverage) to find where refactoring actually pays off.**

Static analysis tells you what is complex, not what hurts. Velocity alone tells you what changes, not what is risky. `hot-potato` is a single, purely offline Rust binary with embedded `tree-sitter` grammars that surfaces the files and functions that are **complex, actively changing, and getting worse over time ($\Delta C / \Delta t$)**.

## Features
- **Embedded `tree-sitter` Complexity (zero external deps):** Go, Python, TypeScript/TSX, JavaScript/JSX, Rust, and Elixir (+ universal indentation fallback). Measures Cognitive Complexity, Cyclomatic Complexity, Max Nesting (`flat-dispatch` vs `nested`), SLOC, and Function Spans.
- **Temporal Velocity + Complexity Velocity ($\Delta C / \Delta t$):** Noise-filtered `git log` (recency decay, `-M` rename tracking, bulk-commit filter, `.git-blame-ignore-revs`, `hot-potato:ignore` trailer, and cleanup/net-deletion down-weighting) plus Stage 2 **Function-Level X-Ray** and **5–6 snapshot complexity trajectories** (*Boiling Over*, *Early Warning*, *Chronic*, *Cooling Down*, *Steady*).
- **Optional Coverage Overlay (`--coverage`):** Reads `lcov.info` (Jest, Vitest, pytest-cov, `cargo-llvm-cov`), `coverage.json` (`pytest-cov`/`coverage.py` & Istanbul summary), and Go `cover.out`. Splits critical hotspots into **🔴 Unprotected Hot Potatoes** vs **🟠 Covered Hot Potatoes** (safe to refactor).
- **3 Commands, 4 Outputs:**
  - `hot-potato scan` → terminal table (with Unicode sparklines), Markdown, `schema_version: 1` JSON (for agents/`jq`), or self-contained offline HTML dashboard (`--html dashboard.html`).
  - `hot-potato check --base origin/main` → PR complexity-delta guardrail with exit code + Markdown report (`--advisory`, `--allow-bypass`).
  - `hot-potato explain <file>` → single-file deep dive (all functions ranked, trajectory + sparkline, authors, bug-fix %, temporally coupled files).
- **GitHub Action (`action.yml`):** Uses `gh` CLI (preinstalled on runners) for sticky PR comments, regression gating (with `hot-potato:allow` label bypass), and a pinned `🥔 Hot Potato Dashboard` issue + HTML/JSON artifact uploads.

## Quickstart

```bash
# Install locally
cargo install --path .

# Scan hotspots in terminal (with Unicode sparklines)
hot-potato scan --since 180d --top 15

# Scan with coverage + generate agent JSON & offline interactive HTML dashboard
hot-potato --coverage lcov.info scan --format json --output report.json --html dashboard.html

# PR / branch guardrail
hot-potato check --base origin/main

# Deep-dive into one file
hot-potato explain src/payments/checkout.py
```

> **Note for GitHub Actions:** Always pass `fetch-depth: 0` to `actions/checkout` so `hot-potato` can measure git velocity and complexity trajectories accurately.

See [DESIGN.md](DESIGN.md) for the exact scoring equations and architecture.
