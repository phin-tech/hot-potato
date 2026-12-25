# `hot-potato` Retrospective Empirical Benchmark

Evaluated **15** repo-window fold(s) across **5** public repositories (180d history -> 90d future ground truth).

## Macro-Averaged Ablation Results

| Model | P@10 | Lift@10 | R@20 | Defect NDCG@20 | Churn NDCG@20 | Spearman ρ (90d/180d) | Stable FPR@20 |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `B0_cognitive` | 0.640 | 10.15x | 0.246 | 0.582 | 0.734 | 1.000 | 0.066 |
| `B1_velocity` | 0.713 | 11.25x | 0.230 | 0.611 | 0.814 | 0.844 | 0.000 |
| `B2_geometric` | 0.747 | 11.94x | 0.243 | 0.636 | 0.826 | 0.850 | 0.000 |
| `B3_bugfix` | 0.740 | 11.84x | 0.248 | 0.640 | 0.813 | 0.851 | 0.000 |
| `B4_slope` | 0.760 | 12.11x | 0.237 | 0.625 | 0.825 | 0.849 | 0.000 |
| `B7_sloc` | 0.647 | 10.37x | 0.217 | 0.562 | 0.726 | 1.000 | 0.045 |

## Per-Repository Breakdown (Defect NDCG@20 / P@10)

| Repo (Lang) | B0 Cog | B1 Vel | B2 Geom | B3 +Fix | B7 SLOC |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `django` (python) | 0.647 (0.77) | 0.602 (0.77) | 0.608 (0.80) | 0.597 (0.73) | 0.640 (0.80) |
| `elixir` (elixir) | 0.480 (0.47) | 0.482 (0.57) | 0.477 (0.53) | 0.491 (0.53) | 0.363 (0.40) |
| `prometheus` (go) | 0.526 (0.47) | 0.496 (0.60) | 0.571 (0.63) | 0.571 (0.63) | 0.502 (0.60) |
| `ruff` (rust) | 0.597 (0.73) | 0.742 (0.83) | 0.755 (0.93) | 0.761 (0.93) | 0.556 (0.60) |
| `vite` (typescript) | 0.661 (0.77) | 0.732 (0.80) | 0.766 (0.83) | 0.779 (0.87) | 0.750 (0.83) |

## Display Threshold Calibration (`SCORE_HALF_SATURATION`, `score >= 70`)

| `k` | Mean F0.5 | Mean % Files Flagged (target: 1–5%) |
| ---: | ---: | ---: |
| `0.10` | 0.278 | 24.78% |
| `0.15` | 0.369 | 11.68% |
| `0.22` | 0.378 | 1.28% |
| `0.30` | 0.000 | 0.00% |
| `0.40` | 0.000 | 0.00% |
