use anyhow::{Context, Result};
use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PolicyConfig {
    pub hotspot_threshold: f64,
    pub warning_threshold: f64,
    pub min_complexity_delta: i32,
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            hotspot_threshold: 70.0,
            warning_threshold: 45.0,
            min_complexity_delta: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CoverageConfig {
    pub file: Option<String>,
    pub min_safe_pct: f64,
}

impl Default for CoverageConfig {
    fn default() -> Self {
        Self {
            file: None,
            min_safe_pct: 50.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestGravity {
    Critical,
    High,
    Medium,
    Low,
}

impl TestGravity {
    pub fn weight(self) -> f64 {
        match self {
            Self::Critical => 1.50,
            Self::High => 1.25,
            Self::Medium => 1.00,
            Self::Low => 0.85,
        }
    }

    pub fn is_high_stakes(self) -> bool {
        matches!(self, Self::Critical | Self::High)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Critical => "CRITICAL",
            Self::High => "HIGH",
            Self::Medium => "MEDIUM",
            Self::Low => "LOW",
        }
    }

    pub fn emoji(self) -> &'static str {
        match self {
            Self::Critical => "🔴",
            Self::High => "🟠",
            Self::Medium => "🟡",
            Self::Low => "🔵",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestGroupConfig {
    pub name: String,
    pub gravity: TestGravity,
    pub paths: Vec<String>,
    #[serde(default)]
    pub why: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TestsConfig {
    #[serde(default = "default_true")]
    pub use_defaults: bool,
    pub groups: Vec<TestGroupConfig>,
}

impl Default for TestsConfig {
    fn default() -> Self {
        Self {
            use_defaults: true,
            groups: Vec::new(),
        }
    }
}

pub fn default_test_groups() -> Vec<TestGroupConfig> {
    vec![
        TestGroupConfig {
            name: "golden".into(),
            gravity: TestGravity::Critical,
            paths: vec![
                "**/golden/**".into(),
                "**/__snapshots__/**".into(),
                "**/*.snap".into(),
                "**/testdata/**".into(),
            ],
            why: Some(
                "Ground-truth outputs — frequent rewrites risk rubber-stamping regressions.".into(),
            ),
        },
        TestGroupConfig {
            name: "business_logic".into(),
            gravity: TestGravity::High,
            paths: vec![
                "**/domain/**".into(),
                "**/contract/**".into(),
                "**/acceptance/**".into(),
                "**/scenarios/**".into(),
                "**/spec/**/*_spec.*".into(),
                "**/spec/**/*.spec.*".into(),
            ],
            why: Some(
                "Core domain/business rules — verify specs changed rather than weakening assertions."
                    .into(),
            ),
        },
        TestGroupConfig {
            name: "integration".into(),
            gravity: TestGravity::Medium,
            paths: vec![
                "**/integration/**".into(),
                "**/e2e/**".into(),
                "**/e2e_tests/**".into(),
                "**/*e2e*".into(),
                "**/*.e2e.*".into(),
                "**/*_controller_test.*".into(),
                "**/*_live_test.*".into(),
                "**/*_channel_test.*".into(),
                "**/*_api_test.*".into(),
                "**/cli.test.*".into(),
            ],
            why: Some(
                "Expected to move with routes/UI; watch solo edits (flakiness) and high nesting."
                    .into(),
            ),
        },
        TestGroupConfig {
            name: "helper".into(),
            gravity: TestGravity::Medium,
            paths: vec![
                "**/test/support/**".into(),
                "**/tests/support/**".into(),
                "**/test/common/**".into(),
                "**/tests/common/**".into(),
                "**/handlers.*".into(),
                "**/conftest.py".into(),
                "**/factories/**".into(),
                "**/*_helper.*".into(),
            ],
            why: Some("Shared test harness — complex churning helpers hide magic setup.".into()),
        },
    ]
}

#[derive(Debug, Clone)]
pub struct TestMatch {
    pub group: String,
    pub gravity: TestGravity,
    pub why: String,
}

struct CompiledTestGroup {
    name: String,
    gravity: TestGravity,
    why: String,
    require_test_file: bool,
    globs: GlobSet,
}

pub struct TestClassifier {
    groups: Vec<CompiledTestGroup>,
    default_unit_why: String,
}

impl TestClassifier {
    pub fn from_config(cfg: &TestsConfig) -> Result<Self> {
        let mut specs: Vec<(TestGroupConfig, bool)> = cfg
            .groups
            .iter()
            .cloned()
            .map(|g| (g, false)) // user-declared groups may match explicit golden/fixture paths directly
            .collect();
        if cfg.use_defaults {
            for g in default_test_groups() {
                // Built-in non-golden groups require `is_test_file` so prod files like
                // `src/domain/payment.ts` are never misclassified as tests.
                let require_test_file = g.name != "golden";
                specs.push((g, require_test_file));
            }
        }
        let mut compiled = Vec::with_capacity(specs.len());
        for (g, require_test_file) in specs {
            let mut b = GlobSetBuilder::new();
            for p in &g.paths {
                b.add(Glob::new(p)?);
            }
            let why = g.why.unwrap_or_else(|| match g.gravity {
                TestGravity::Critical => {
                    "High-stakes baseline — review diff to confirm intentional spec change."
                        .into()
                }
                TestGravity::High => {
                    "High-gravity spec — confirm requirement changed before altering assertions."
                        .into()
                }
                TestGravity::Medium => {
                    "Watch for frequent solo edits (flakiness) and high test complexity.".into()
                }
                TestGravity::Low => {
                    "Frequent deletions or wide prod fan-in can indicate coupling to internals."
                        .into()
                }
            });
            compiled.push(CompiledTestGroup {
                name: g.name,
                gravity: g.gravity,
                why,
                require_test_file,
                globs: b.build()?,
            });
        }
        Ok(Self {
            groups: compiled,
            default_unit_why:
                "Frequent deletions or wide prod fan-in can indicate coupling to internals."
                    .into(),
        })
    }

    /// Classify a file path if it belongs to a configured test/golden group or matches `is_test_file`.
    pub fn classify(&self, rel_path: &str) -> Option<TestMatch> {
        let test_file = is_test_file(rel_path);
        for g in &self.groups {
            if g.require_test_file && !test_file {
                continue;
            }
            if g.globs.is_match(rel_path) {
                return Some(TestMatch {
                    group: g.name.clone(),
                    gravity: g.gravity,
                    why: g.why.clone(),
                });
            }
        }
        if test_file {
            return Some(TestMatch {
                group: "unit".into(),
                gravity: TestGravity::Low,
                why: self.default_unit_why.clone(),
            });
        }
        None
    }

    pub fn is_test_artifact(&self, rel_path: &str) -> bool {
        self.classify(rel_path).is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub since: String,
    pub half_life: String,
    pub max_files_per_commit: usize,
    pub cleanup_commit_weight: f64,
    pub ignore_commit_markers: Vec<String>,
    pub include_tests: bool,
    pub top: usize,
    pub exclude: Vec<String>,
    pub ignore_authors: Vec<String>,
    pub coverage: CoverageConfig,
    pub policy: PolicyConfig,
    pub tests: TestsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            since: "180d".to_string(),
            half_life: "90d".to_string(),
            max_files_per_commit: 50,
            cleanup_commit_weight: 0.25,
            ignore_commit_markers: vec![
                "hot-potato:ignore".into(),
                "hot-potato-ignore: true".into(),
                "[skip-hotspot]".into(),
            ],
            include_tests: false,
            top: 20,
            exclude: vec![
                "**/vendor/**".into(),
                "**/node_modules/**".into(),
                "**/dist/**".into(),
                "**/build/**".into(),
                "**/_build/**".into(),
                "**/deps/**".into(),
                "**/target/**".into(),
                "**/.git/**".into(),
                "**/*.pb.go".into(),
                "**/*.min.js".into(),
                "**/*.min.css".into(),
                "**/*.d.ts".into(),
                "**/*_generated.*".into(),
                "**/package-lock.json".into(),
                "**/yarn.lock".into(),
                "**/pnpm-lock.yaml".into(),
                "**/Cargo.lock".into(),
                "**/go.sum".into(),
                "**/mix.lock".into(),
                "**/poetry.lock".into(),
                "**/uv.lock".into(),
            ],
            ignore_authors: vec![
                "*[bot]*".into(),
                "dependabot*".into(),
                "renovate*".into(),
                "github-actions*".into(),
            ],
            coverage: CoverageConfig::default(),
            policy: PolicyConfig::default(),
            tests: TestsConfig::default(),
        }
    }
}

impl Config {
    pub fn load(repo_root: &Path, explicit_path: Option<&Path>) -> Result<Self> {
        if let Some(path) = explicit_path {
            let text = fs::read_to_string(path)
                .with_context(|| format!("failed to read config file {}", path.display()))?;
            return serde_yaml::from_str(&text)
                .with_context(|| format!("failed to parse config file {}", path.display()));
        }
        for candidate in [".hotpotato.yaml", ".hotpotato.yml", "hotpotato.yaml"] {
            let p = repo_root.join(candidate);
            if p.exists() {
                let text = fs::read_to_string(&p)
                    .with_context(|| format!("failed to read config file {}", p.display()))?;
                return serde_yaml::from_str(&text)
                    .with_context(|| format!("failed to parse config file {}", p.display()));
            }
        }
        Ok(Self::default())
    }

    pub fn since_days(&self) -> Result<u64> {
        parse_duration_days(&self.since)
            .with_context(|| format!("invalid 'since' duration '{}'", self.since))
    }

    pub fn half_life_days(&self) -> Result<f64> {
        parse_duration_days(&self.half_life)
            .map(|d| d.max(1) as f64)
            .with_context(|| format!("invalid 'half_life' duration '{}'", self.half_life))
    }

    pub fn build_exclude_globset(&self) -> Result<GlobSet> {
        let mut builder = GlobSetBuilder::new();
        for pattern in &self.exclude {
            builder.add(Glob::new(pattern)?);
        }
        Ok(builder.build()?)
    }

    pub fn build_author_globset(&self) -> Result<GlobSet> {
        let mut builder = GlobSetBuilder::new();
        for pattern in &self.ignore_authors {
            let escaped = pattern
                .to_ascii_lowercase()
                .replace('[', "[[]")
                .replace(']', "[]]");
            builder.add(Glob::new(&escaped)?);
        }
        Ok(builder.build()?)
    }

    pub fn build_test_classifier(&self) -> Result<TestClassifier> {
        TestClassifier::from_config(&self.tests)
    }
}

/// Infer the sub-package scope for monorepo-aware prod<->test co-change matching.
/// Standard single-package roots (`src/`, `lib/`, `tests/`, etc.) map to `""` so they match each other,
/// while distinct sub-packages (`editor/`, `server/`, `packages/billing/`) stay isolated.
pub fn package_scope(rel_path: &str) -> String {
    let mut parts = rel_path.split('/');
    let Some(first) = parts.next() else {
        return String::new();
    };
    let Some(second) = parts.next() else {
        return String::new();
    };
    let first_lower = first.to_ascii_lowercase();
    if matches!(
        first_lower.as_str(),
        "packages" | "apps" | "services" | "crates" | "libs" | "modules"
    ) {
        return format!("{first}/{second}");
    }
    if matches!(
        first_lower.as_str(),
        "src"
            | "lib"
            | "pkg"
            | "cmd"
            | "internal"
            | "app"
            | "test"
            | "tests"
            | "spec"
            | "specs"
            | "__tests__"
            | "e2e"
            | "integration"
    ) {
        return String::new();
    }
    first.to_string()
}

/// Extract normalized stem for companion prod<->test matching (e.g. `publishing_test.exs` -> `publishing`).
pub fn companion_stem(rel_path: &str) -> String {
    let fname = rel_path
        .rsplit('/')
        .next()
        .unwrap_or(rel_path)
        .to_ascii_lowercase();
    let no_ext = fname.split('.').next().unwrap_or(&fname);
    let s = no_ext.strip_prefix("test_").unwrap_or(no_ext);
    let s = s.strip_suffix("_test").unwrap_or(s);
    let s = s.strip_suffix("_spec").unwrap_or(s);
    s.to_string()
}

pub fn scopes_match(prod_path: &str, test_path: &str) -> bool {
    let ps = package_scope(prod_path);
    let ts = package_scope(test_path);
    // Strict package alignment: both root-level (`""`) or identical sub-package.
    if ps == ts {
        return true;
    }
    // Only allow cross-scope match for non-generic companion stems (ignore `index`/`mod`/`main`/`lib`)
    let p_stem = companion_stem(prod_path);
    !p_stem.is_empty()
        && !matches!(p_stem.as_str(), "index" | "mod" | "main" | "lib" | "init" | "__init__")
        && p_stem == companion_stem(test_path)
}

pub fn parse_duration_days(input: &str) -> Result<u64> {
    let s = input.trim().to_ascii_lowercase();
    if let Some(num) = s.strip_suffix('d') {
        return Ok(num.parse()?);
    }
    if let Some(num) = s.strip_suffix('w') {
        return Ok(num.parse::<u64>()? * 7);
    }
    if let Some(num) = s.strip_suffix('m') {
        return Ok(num.parse::<u64>()? * 30);
    }
    if let Some(num) = s.strip_suffix('y') {
        return Ok(num.parse::<u64>()? * 365);
    }
    Ok(s.parse()?)
}

pub fn is_test_file(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    let filename = lower.rsplit('/').next().unwrap_or(&lower);
    lower.contains("/__tests__/")
        || lower.starts_with("tests/")
        || lower.contains("/tests/")
        || lower.starts_with("test/")
        || lower.contains("/test/")
        || filename == "conftest.py"
        || filename.ends_with("_test.go")
        || filename.ends_with("_test.rs")
        || filename.ends_with("_test.py")
        || filename.ends_with("_test.exs")
        || (filename.starts_with("test_") && filename.ends_with(".py"))
        || filename.contains(".test.")
        || filename.contains(".spec.")
        || filename.contains(".e2e.")
        || filename.starts_with("vitest.config.")
        || filename.starts_with("jest.config.")
}

pub fn is_likely_source_file(rel_path: &str) -> bool {
    let ext = rel_path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "go" | "py"
            | "pyi"
            | "ts"
            | "tsx"
            | "mts"
            | "cts"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "rs"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "rb"
            | "php"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "cs"
            | "scala"
            | "ex"
            | "exs"
            | "sh"
            | "bash"
            | "zsh"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_duration_days() {
        assert_eq!(parse_duration_days("180d").unwrap(), 180);
        assert_eq!(parse_duration_days("4w").unwrap(), 28);
        assert_eq!(parse_duration_days("1y").unwrap(), 365);
    }

    #[test]
    fn test_is_test_file() {
        assert!(is_test_file("pkg/foo/bar_test.go"));
        assert!(is_test_file("src/utils.test.ts"));
        assert!(is_test_file("src/Button.spec.tsx"));
        assert!(is_test_file("tests/test_billing.py"));
        assert!(is_test_file("conftest.py"));
        assert!(!is_test_file("src/billing/checkout.py"));
    }

    #[test]
    fn test_ignore_authors_bot_literal_brackets() {
        let cfg = Config::default();
        let set = cfg.build_author_globset().unwrap();
        assert!(set.is_match("dependabot[bot]@users.noreply.github.com"));
        assert!(!set.is_match("alice@example.com"));
    }

    #[test]
    fn test_classifier_custom_groups_take_precedence() {
        let yaml = r#"
tests:
  use_defaults: true
  groups:
    - name: discount-invariants
      gravity: critical
      paths: ["tests/discounts/**"]
      why: "Discount rules — verify spec before mutating."
"#;
        let cfg: Config = serde_yaml::from_str(yaml).unwrap();
        let c = cfg.build_test_classifier().unwrap();

        let disc = c.classify("tests/discounts/promo_test.py").unwrap();
        assert_eq!(disc.group, "discount-invariants");
        assert_eq!(disc.gravity, TestGravity::Critical);

        let snap = c.classify("renderer/test/__snapshots__/a.snap").unwrap();
        assert_eq!(snap.group, "golden");
        assert_eq!(snap.gravity, TestGravity::Critical);

        let ctrl = c
            .classify("server/test/alexandria_web/controllers/doc_controller_test.exs")
            .unwrap();
        assert_eq!(ctrl.group, "integration");
        assert_eq!(ctrl.gravity, TestGravity::Medium);

        let unit = c.classify("src/billing_test.go").unwrap();
        assert_eq!(unit.group, "unit");
        assert_eq!(unit.gravity, TestGravity::Low);

        assert!(c.classify("src/billing.go").is_none());
        // Production files under `domain/` or `*_helper.*` must NOT be misclassified as tests!
        assert!(c.classify("src/domain/payment.ts").is_none());
        assert!(c.classify("src/utils/date_helper.py").is_none());
    }

    #[test]
    fn test_package_scopes_match_single_and_monorepo() {
        // Single-package repo: src/ and tests/ both normalize to ""
        assert!(scopes_match("src/score.rs", "tests/integration_test.rs"));
        // Monorepo: separate packages do not cross-match
        assert!(!scopes_match(
            "editor/src/extensions/nodes.ts",
            "server/test/collab_channel_test.exs"
        ));
        assert!(scopes_match(
            "editor/src/extensions/nodes.ts",
            "editor/test/codec.test.ts"
        ));
    }
}
