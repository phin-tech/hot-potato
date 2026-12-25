# Generating Coverage for `hot-potato`

## Why `hot-potato` ingests coverage instead of running tests in-house

`hot-potato` intentionally stays a zero-dependency offline Rust binary that **reads** standard coverage outputs (`lcov.info`, `coverage.json`, Go `cover.out`) rather than executing your test suite. Running tests reliably requires language runtimes, databases, Redis, secrets, and mocks that belong in your existing test job or CI workflow.

Pass any generated report to `hot-potato`:
```bash
hot-potato --coverage coverage/lcov.info scan --html hot-potato-dashboard.html
```

---

## Per-Language Recipes

### Python (`pytest` + `pytest-cov`)
```bash
pip install pytest-cov
pytest --cov=. --cov-branch --cov-report=lcov:lcov.info
# Or JSON (also supported directly):
pytest --cov=. --cov-branch --cov-report=json:coverage.json

hot-potato --coverage lcov.info scan
```

### TypeScript / JavaScript — Vitest
```bash
npm i -D @vitest/coverage-v8
npx vitest run --coverage --coverage.reporter=lcov

hot-potato --coverage coverage/lcov.info scan
```

### TypeScript / JavaScript — Jest
```bash
npx jest --coverage --coverageReporters=lcov

hot-potato --coverage coverage/lcov.info scan
```

### Go (`go test`)
No extra tooling required — `hot-potato` parses Go's native `cover.out` directly:
```bash
go test -coverprofile=cover.out ./...

hot-potato --coverage cover.out scan
```

### Rust (`cargo-llvm-cov`)
```bash
cargo install cargo-llvm-cov
cargo llvm-cov --lcov --output-path lcov.info

hot-potato --coverage lcov.info scan
```

### Elixir / Phoenix (`excoveralls` or built-in `:cover`)
**Option A — `excoveralls` (recommended for CI):**
Add `{:excoveralls, "~> 0.18", only: :test}` to `mix.exs` with `test_coverage: [tool: ExCoveralls]`, then:
```bash
MIX_ENV=test mix coveralls.lcov
hot-potato --coverage cover/lcov.info scan
```

**Option B — zero-dependency Erlang `:cover` LCOV export:**
```bash
MIX_ENV=test mix test --cover --export-coverage default
MIX_ENV=test mix run --no-start -e '
  Mix.ensure_application!(:tools)
  :cover.start()
  :cover.import(~c"cover/default.coverdata")
  File.open!("cover/lcov.info", [:write], fn io ->
    for mod <- :cover.imported_modules(),
        {:ok, lines} <- [:cover.analyse(mod, :calls, :line)],
        source = mod.module_info(:compile)[:source],
        is_list(source) do
      rel = Path.relative_to_cwd(List.to_string(source))
      IO.puts(io, "SF:#{rel}")
      for {{_, line}, count} <- Enum.sort(lines), line > 0 do
        IO.puts(io, "DA:#{line},#{count}")
      end
      IO.puts(io, "end_of_record")
    end
  end)
'
hot-potato --coverage cover/lcov.info scan
```

---

## Polyglot Monorepos (Merging Multiple Languages)

Normalize `SF:` paths so they are repo-relative, concatenate into one `merged.lcov`, and pass it once:
```bash
# Example: prefix subpackage LCOV paths if generated inside a subdirectory
sed 's|^SF:|SF:web/|' web/coverage/lcov.info > web.lcov
sed 's|^SF:|SF:server/|' server/cover/lcov.info > server.lcov
cat web.lcov server.lcov > merged.lcov

hot-potato --coverage merged.lcov scan --html hot-potato-dashboard.html
```

---

## Wiring Coverage in GitHub Actions

Run your normal test job first (or in the same job), then pass `coverage-file` to the action:
```yaml
- uses: actions/checkout@v4
  with:
    fetch-depth: 0
- run: pytest --cov=. --cov-branch --cov-report=lcov:lcov.info
- uses: phin-tech/hot-potato@main
  with:
    mode: dashboard
    coverage-file: lcov.info
```

> **Note on missing coverage:** When `--coverage` is omitted, `hot-potato` never labels files as `UNPROTECTED` — it cleanly falls back to `HOT POTATO` and still surfaces `test_co_change_ratio` and `test_hotspots[]`.
