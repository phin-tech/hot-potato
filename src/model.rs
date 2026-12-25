use serde::{Deserialize, Serialize};
use std::fmt;

use crate::config::TestGravity;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Go,
    Python,
    TypeScript,
    JavaScript,
    Rust,
    Elixir,
    Other(String),
}

impl Language {
    pub fn from_path(path: &str) -> Self {
        let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "go" => Self::Go,
            "py" | "pyi" => Self::Python,
            "ts" | "tsx" | "mts" | "cts" => Self::TypeScript,
            "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "rs" => Self::Rust,
            "ex" | "exs" => Self::Elixir,
            other => Self::Other(other.to_string()),
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Go => write!(f, "go"),
            Self::Python => write!(f, "python"),
            Self::TypeScript => write!(f, "typescript"),
            Self::JavaScript => write!(f, "javascript"),
            Self::Rust => write!(f, "rust"),
            Self::Elixir => write!(f, "elixir"),
            Self::Other(s) if s.is_empty() => write!(f, "unknown"),
            Self::Other(s) => write!(f, "{s}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComplexityShape {
    FlatDispatcher,
    DeeplyNested,
    Balanced,
}

impl ComplexityShape {
    pub fn classify(cognitive: u32, cyclomatic: u32, max_nesting: u32) -> Self {
        if max_nesting >= 4 {
            Self::DeeplyNested
        } else if (cognitive >= 15 || cyclomatic >= 10) && max_nesting <= 2 {
            Self::FlatDispatcher
        } else {
            Self::Balanced
        }
    }

    pub fn tag(&self, max_nesting: u32) -> String {
        match self {
            Self::DeeplyNested => format!("nested(d={max_nesting})"),
            Self::FlatDispatcher => format!("flat-dispatch(d={max_nesting})"),
            Self::Balanced => format!("d={max_nesting}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trajectory {
    BoilingOver,
    EarlyWarning,
    Chronic,
    CoolingDown,
    #[default]
    Steady,
}

impl Trajectory {
    pub fn label(self) -> &'static str {
        match self {
            Self::BoilingOver => "BOILING OVER",
            Self::EarlyWarning => "EARLY WARN",
            Self::Chronic => "CHRONIC",
            Self::CoolingDown => "COOLING DOWN",
            Self::Steady => "STEADY",
        }
    }

    pub fn emoji(self) -> &'static str {
        match self {
            Self::BoilingOver => "🔥",
            Self::EarlyWarning => "⚡",
            Self::Chronic => "🔁",
            Self::CoolingDown => "❄️",
            Self::Steady => "→",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quadrant {
    HotPotato,
    UnprotectedHotPotato,
    CoveredHotPotato,
    HeatingUp,
    StableComplex,
    Healthy,
}

impl Quadrant {
    pub fn is_critical(self) -> bool {
        matches!(
            self,
            Self::HotPotato | Self::UnprotectedHotPotato | Self::CoveredHotPotato
        )
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::HotPotato => "HOT POTATO",
            Self::UnprotectedHotPotato => "UNPROTECTED",
            Self::CoveredHotPotato => "HOT COVERED",
            Self::HeatingUp => "HEATING UP",
            Self::StableComplex => "STABLE",
            Self::Healthy => "HEALTHY",
        }
    }

    pub fn emoji(&self) -> &'static str {
        match self {
            Self::HotPotato => "🔥",
            Self::UnprotectedHotPotato => "🔴",
            Self::CoveredHotPotato => "🟠",
            Self::HeatingUp => "🟡",
            Self::StableComplex => "🔵",
            Self::Healthy => "✅",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionMetrics {
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub cognitive: u32,
    pub cyclomatic: u32,
    pub max_nesting: u32,
    pub sloc: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileComplexity {
    pub path: String,
    pub language: Language,
    pub adapter: String,
    pub sloc: u32,
    pub cognitive: u32,
    pub cyclomatic: u32,
    pub max_fn_cognitive: u32,
    pub max_nesting: u32,
    pub functions: Vec<FunctionMetrics>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileVelocity {
    pub path: String,
    pub commits: u32,
    pub velocity: f64,
    pub lines_added: u64,
    pub lines_deleted: u64,
    pub authors: Vec<String>,
    pub bug_fix_commits: u32,
    pub bug_fix_ratio: f64,
    pub test_co_change_commits: u32,
    pub test_co_change_ratio: f64,
    pub solo_test_commits: u32,
    pub last_commit_ts: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FunctionVelocity {
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub commits: u32,
    pub velocity: f64,
    pub bug_fix_commits: u32,
    pub bug_fix_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComplexityPoint {
    pub date: String,
    pub ts: i64,
    pub commit: String,
    pub cognitive: u32,
    pub cyclomatic: u32,
    pub sloc: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoverageInfo {
    pub percent: f64,
    pub kind: String,
    pub stmts: u64,
    pub missed: u64,
    pub branches: u64,
    pub missed_branches: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionHotspot {
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub cognitive: u32,
    pub cyclomatic: u32,
    pub max_nesting: u32,
    pub shape: ComplexityShape,
    pub sloc: u32,
    pub commits: u32,
    pub velocity: f64,
    pub bug_fix_ratio: f64,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoupledFile {
    pub path: String,
    pub shared_commits: u32,
    pub coupling_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileHotspot {
    pub path: String,
    pub language: Language,
    pub sloc: u32,
    pub cognitive: u32,
    pub cyclomatic: u32,
    pub max_fn_cognitive: u32,
    pub max_fn_cyclomatic: u32,
    pub max_nesting: u32,
    pub shape: ComplexityShape,
    pub commits: u32,
    pub velocity: f64,
    pub authors: Vec<String>,
    pub bug_fix_commits: u32,
    pub bug_fix_ratio: f64,
    pub test_co_change_commits: u32,
    pub test_co_change_ratio: f64,
    pub last_touched: Option<String>,
    pub coverage: Option<CoverageInfo>,
    pub complexity_norm: f64,
    pub velocity_norm: f64,
    pub score: f64,
    pub quadrant: Quadrant,
    pub complexity_delta: i32,
    pub complexity_delta_pct: Option<f64>,
    pub complexity_velocity: f64,
    pub complexity_velocity_norm: f64,
    pub complexity_drift_per_commit: f64,
    pub trajectory: Trajectory,
    pub complexity_series: Vec<ComplexityPoint>,
    pub functions: Vec<FunctionHotspot>,
    pub coupled_files: Vec<CoupledFile>,
    pub coupled_tests: Vec<CoupledFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanMeta {
    pub date: String,
    pub generated_at: String,
    pub repo: String,
    pub commit: String,
    pub branch: String,
    pub window: String,
    pub half_life: String,
    pub is_shallow: bool,
    pub total_commits_analyzed: usize,
    pub skipped_bulk_commits: usize,
    pub downweighted_cleanup_commits: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuadrantCounts {
    pub hot_potato: usize,
    pub unprotected_hot_potato: usize,
    pub covered_hot_potato: usize,
    pub heating_up: usize,
    pub stable_complex: usize,
    pub healthy: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestHotspot {
    pub path: String,
    pub group: String,
    pub gravity: TestGravity,
    pub why: String,
    pub sloc: u32,
    pub cognitive: u32,
    pub max_nesting: u32,
    pub commits: u32,
    pub velocity: f64,
    pub lines_added: u64,
    pub lines_deleted: u64,
    pub rewrite_ratio: f64,
    pub solo_commits: u32,
    pub solo_ratio: f64,
    pub fix_commits: u32,
    pub coupled_prod_count: usize,
    pub coupled_prod_files: Vec<CoupledFile>,
    pub score: f64,
    pub verdict: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanSummary {
    pub total_files: usize,
    pub total_sloc: u64,
    pub coverage_loaded: bool,
    pub overall_coverage_pct: Option<f64>,
    pub boiling_over: usize,
    pub early_warnings: usize,
    pub cooling_down: usize,
    pub flagged_tests: usize,
    pub quadrants: QuadrantCounts,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanResult {
    pub schema_version: u32,
    pub meta: ScanMeta,
    pub summary: ScanSummary,
    pub files: Vec<FileHotspot>,
    pub test_hotspots: Vec<TestHotspot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionDelta {
    pub name: String,
    pub start_line: usize,
    pub base_cognitive: u32,
    pub head_cognitive: u32,
    pub delta: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileCheckKind {
    Regression,
    TouchedHotspot,
    CooldownWin,
    Clean,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileCheckResult {
    pub path: String,
    pub kind: FileCheckKind,
    pub base_cognitive: u32,
    pub head_cognitive: u32,
    pub delta: i32,
    pub hotspot_score: f64,
    pub quadrant: Quadrant,
    pub commits: u32,
    pub function_deltas: Vec<FunctionDelta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HighGravityTestTouch {
    pub path: String,
    pub group: String,
    pub gravity: TestGravity,
    pub why: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckResult {
    pub base_ref: String,
    pub is_shallow: bool,
    pub passed: bool,
    pub fail_reason: Option<String>,
    pub allow_bypass: bool,
    pub pr_touched_tests: bool,
    pub high_gravity_tests_touched: Vec<HighGravityTestTouch>,
    pub files: Vec<FileCheckResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExplainResult {
    pub hotspot: FileHotspot,
    pub coupled_files: Vec<CoupledFile>,
    pub coupled_tests: Vec<CoupledFile>,
}
