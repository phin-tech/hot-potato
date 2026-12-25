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
}
