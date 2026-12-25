use crate::model::{FileComplexity, Language};

const BRANCH_KEYWORDS: &[&str] = &[
    "if", "elsif", "elif", "else", "for", "while", "until", "switch", "case", "when", "catch",
    "rescue", "except", "match",
];

/// Universal pure-Rust indentation + branch-keyword complexity estimator.
/// Used for languages without a built-in tree-sitter grammar (Ruby, Java, C#, Bash, etc.).
pub fn analyze_source(rel_path: &str, source: &str) -> FileComplexity {
    let mut sloc = 0u32;
    let mut cognitive = 0u32;
    let mut cyclomatic = 1u32;
    let mut max_nesting = 0u32;

    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with('#')
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
        {
            continue;
        }
        sloc += 1;

        let indent_cols: usize = line
            .chars()
            .take_while(|c| c.is_whitespace())
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        let depth = (indent_cols / 4) as u32;
        max_nesting = max_nesting.max(depth);

        let first_word = trimmed
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");
        if BRANCH_KEYWORDS.contains(&first_word) {
            cognitive += 1 + depth.saturating_sub(1);
            cyclomatic += 1;
        }
        let bool_ops = trimmed.matches("&&").count() + trimmed.matches("||").count();
        if bool_ops > 0 {
            cognitive += 1;
            cyclomatic += bool_ops as u32;
        }
    }

    FileComplexity {
        path: rel_path.to_string(),
        language: Language::from_path(rel_path),
        adapter: "indentation-fallback".to_string(),
        sloc,
        cognitive,
        cyclomatic,
        max_fn_cognitive: cognitive,
        max_nesting,
        functions: Vec::new(),
    }
}
