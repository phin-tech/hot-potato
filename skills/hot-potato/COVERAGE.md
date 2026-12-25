# Generating Coverage for `hot-potato`

`hot-potato` ingests `lcov.info`, `coverage.json` (`pytest-cov` / Istanbul), and Go `cover.out` rather than executing tests in-house.

## Agent Rule (Important)

- If a coverage artifact already exists (or the repo already has a fast local coverage script that runs without external services), use it with `--coverage <path>`.
- **If the repo has no coverage tooling or requires spinning up databases/Docker/scratch clones, run the baseline scan without `--coverage` first** and share the exact 1-line recipe below so the user decides whether to wire coverage in CI or locally.

## Per-Language Commands

| Language | Command | Output passed to `--coverage` |
| :--- | :--- | :--- |
| **Python (`pytest-cov`)** | `pytest --cov=. --cov-branch --cov-report=lcov:lcov.info` | `lcov.info` (or `coverage.json`) |
| **TS/JS (Vitest)** | `npx vitest run --coverage --coverage.reporter=lcov` | `coverage/lcov.info` |
| **TS/JS (Jest)** | `npx jest --coverage --coverageReporters=lcov` | `coverage/lcov.info` |
| **Go** | `go test -coverprofile=cover.out ./...` | `cover.out` |
| **Rust** | `cargo llvm-cov --lcov --output-path lcov.info` | `lcov.info` |
| **Elixir (`excoveralls`)** | `MIX_ENV=test mix coveralls.lcov` | `cover/lcov.info` |
| **Polyglot** | Normalize `SF:` paths to repo-relative and `cat *.lcov > merged.lcov` | `merged.lcov` |

Full CI snippets and zero-dependency Elixir `:cover` LCOV export live in `docs/COVERAGE.md`.
