# `hot-potato` Design Document

> **Cross-referencing code complexity with temporal git velocity (and optional test coverage) to find where refactoring actually pays off.**

`hot-potato` is a single, purely offline Rust binary with embedded `tree-sitter` grammars (zero runtime or HTTP/TLS dependencies).

---

## 1. Architecture

1. **Complexity Engine (`src/analyze/`)** — Parallel `rayon` AST analysis using embedded `tree-sitter` (**Go, Python, TypeScript/TSX, JavaScript/JSX, Rust**) + universal indentation fallback:
   * **Cognitive Complexity** (Sonar/Campbell spec) & **McCabe Cyclomatic Complexity**
   * **Max Nesting Depth & Structural Shape** (`flat_dispatcher` vs `deeply_nested` vs `balanced`)
   * **Exact Function Spans** (`[start_line, end_line]`)
2. **Temporal Velocity Engine (`src/git.rs`)** — Single-pass `git log --no-merges --numstat -M` with:
   * Exponential recency decay ($w = 2^{-\text{age}/\tau}$, default $\tau = 90\text{d}$)
   * Bulk-commit filter (`max_files_per_commit: 50`), `.git-blame-ignore-revs`, `hot-potato:ignore` commit trailers, bot author filter, test/generated-file filter
   * Net-deletion / cleanup commit down-weighting (`deletions > 3 * insertions`, weight `0.25`) so dead-code removals don't heat up files
   * **Stage 2 Function X-Ray** (`git log --unified=0 -p` hunk-to-span intersection on Top-N files)
   * **Stage 2 Historical Snapshot Sampling** (up to 6 chronological commits via `git log --follow` + `git show` for Complexity Velocity)
   * **Temporal Coupling** (files that frequently change in the same commits)
3. **Optional Coverage Overlay (`src/coverage.rs`)** — Supports `lcov.info` (Jest, Vitest, pytest-cov, `cargo-llvm-cov`), `coverage.json` (`pytest-cov`/`coverage.py` & Istanbul summary), and Go `cover.out`.

---

## 2. Scoring & Complexity Velocity Equations

### Recency-Weighted Complexity Velocity ($v_C$)
Given $K$ chronological snapshots $(t_0, C_0), \dots, (t_{K-1}, C_{K-1})$ of a file's cognitive complexity across the window, let $\Delta C_i = C_i - C_{i-1}$, $\Delta t_i = \max\!\left(\frac{t_i - t_{i-1}}{30\text{d}}, \frac{1}{30}\right)$, and midpoint age $a_i = t_{\text{now}} - \frac{t_i + t_{i-1}}{2}$:

$$v_C(f) = \frac{\sum_{i=1}^{K-1} w_i \, \Delta C_i}{\sum_{i=1}^{K-1} w_i \, \Delta t_i}, \qquad w_i = 2^{-\frac{a_i}{\tau}}$$

$$\bar{\delta}_C(f) = \frac{C_{K-1} - C_0}{\max(1, N_{\text{commits}})}$$

### Signed Robust Normalization ($\hat{v}_C \in [-1, +1]$)

$$\hat{v}_C(f) = \operatorname{clamp}\!\left(\frac{\operatorname{sgn}(v_C(f)) \cdot \ln(1 + |v_C(f)|)}{\ln(1 + \max(p_{95}(|v_C|),\ v_{\text{floor}}))},\ -1,\ 1\right)$$

* **`boiling_over`**: complexity growing rapidly ($\Delta C > 0$, boosted up to `+25%`)
* **`early_warning`**: moderate complexity growing fast — catch before it becomes a monster
* **`chronic`**: high complexity/churn with $\Delta C \approx 0$ (steady maintenance tax)
* **`cooling_down`**: actively being refactored down ($\Delta C < 0$, cooled up to `-25%` and celebrated)
* **`steady`**: normal

### Unified Hotspot Score & 5 Quadrants
With log-p95 normalized complexity $c_{\text{norm}}$ and commit velocity $v_{\text{norm}}$ ($\alpha = 0.15$, $\beta = 0.25$, $\gamma = 0.20$ when coverage is supplied):

$$\text{score}(f) = \operatorname{clamp}\!\Big(100 \cdot \sqrt{c_{\text{norm}} \cdot v_{\text{norm}}} \cdot (1 + \alpha \, r_{\text{bug}}) \cdot (1 + \beta \, \hat{v}_C(f)) \cdot (1 + \gamma \, (1 - \text{cov}(f))),\ 0,\ 100\Big)$$

* **`hot_potato`** 🔥 — `score >= 70` when no `--coverage` report is provided
* **`unprotected_hot_potato`** 🔴 — `score >= 70` with `--coverage` loaded and `< 50%` (add tests first)
* **`covered_hot_potato`** 🟠 — `score >= 70` with `--coverage` loaded and `>= 50%` (safe to refactor)
* **`heating_up`** 🟡 — `45 <= score < 70`
* **`stable_complex`** 🔵 — high complexity, low velocity (**leave alone**)
* **`healthy`** ✅ — low risk

---

## 3. CLI & GitHub Action

* `hot-potato scan` — `table` (with Unicode sparklines), `md` (with `<!-- hot-potato-dashboard -->` marker), `json` (`schema_version: 1`), and `html` / `--html dashboard.html` (self-contained offline SVG scatter plot + inline sparklines + File X-Ray drawer with Trajectory Chart).
* `hot-potato check --base <ref>` — compares `base` vs working tree per file and function, fails if an active hotspot increases in complexity (`--advisory` to warn only, `--allow-bypass` to override).
* `hot-potato explain <file>` — single-file Function X-Ray, trajectory, authors, and temporally coupled files.
* `action.yml` — Composite GitHub Action using `gh` CLI (preinstalled on runners) for sticky PR comments, `hot-potato:allow` label bypass, Dashboard Issue updates, and HTML/JSON artifact uploads.
