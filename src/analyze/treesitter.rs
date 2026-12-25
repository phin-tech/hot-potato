use tree_sitter::{Language as TsLanguage, Node, Parser};

use crate::model::{FileComplexity, FunctionMetrics, Language};

#[derive(Clone, Copy, PartialEq, Eq)]
enum TsLangKind {
    Go,
    Python,
    TypeScript,
    Tsx,
    JavaScript,
    Rust,
    Elixir,
}

impl TsLangKind {
    fn from_path(rel_path: &str) -> Option<Self> {
        let ext = rel_path
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "go" => Some(Self::Go),
            "py" | "pyi" => Some(Self::Python),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "rs" => Some(Self::Rust),
            "ex" | "exs" => Some(Self::Elixir),
            _ => None,
        }
    }

    fn ts_language(self) -> TsLanguage {
        match self {
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Elixir => tree_sitter_elixir::LANGUAGE.into(),
        }
    }

    fn model_language(self) -> Language {
        match self {
            Self::Go => Language::Go,
            Self::Python => Language::Python,
            Self::TypeScript | Self::Tsx => Language::TypeScript,
            Self::JavaScript => Language::JavaScript,
            Self::Rust => Language::Rust,
            Self::Elixir => Language::Elixir,
        }
    }
}

pub fn analyze_source(rel_path: &str, source: &str) -> Option<FileComplexity> {
    let lang_kind = TsLangKind::from_path(rel_path)?;
    let mut parser = Parser::new();
    parser.set_language(&lang_kind.ts_language()).ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    let bytes = source.as_bytes();

    let mut functions = Vec::new();
    collect_functions(root, bytes, lang_kind, None, &mut functions);

    // Also compute top-level/file complexity (for scripts/modules with logic outside functions)
    let mut top_acc = ComplexityAcc::default();
    walk_top_level(root, bytes, lang_kind, 0, &mut top_acc);

    let sloc = count_sloc(source, lang_kind);
    let fn_cog_sum: u32 = functions.iter().map(|f| f.cognitive).sum();
    let fn_cyc_sum: u32 = functions.iter().map(|f| f.cyclomatic).sum();
    let max_fn_cognitive = functions.iter().map(|f| f.cognitive).max().unwrap_or(0);
    let max_fn_nesting = functions.iter().map(|f| f.max_nesting).max().unwrap_or(0);

    let file_cognitive = fn_cog_sum + top_acc.cognitive;
    let file_cyclomatic = if functions.is_empty() {
        1 + top_acc.cyclomatic_decisions
    } else {
        fn_cyc_sum + top_acc.cyclomatic_decisions
    };
    let max_nesting = max_fn_nesting.max(top_acc.max_nesting);

    Some(FileComplexity {
        path: rel_path.to_string(),
        language: lang_kind.model_language(),
        adapter: "tree-sitter".to_string(),
        sloc,
        cognitive: file_cognitive,
        cyclomatic: file_cyclomatic,
        max_fn_cognitive,
        max_nesting,
        functions,
    })
}

#[derive(Default)]
struct ComplexityAcc {
    cognitive: u32,
    cyclomatic_decisions: u32,
    max_nesting: u32,
}

fn collect_functions(
    node: Node,
    source: &[u8],
    lang: TsLangKind,
    scope_prefix: Option<&str>,
    out: &mut Vec<FunctionMetrics>,
) {
    if is_function_node(node, source, lang) {
        let name = extract_function_name(node, source, lang, scope_prefix);
        let base_name = name
            .rsplit(['.', ':', ' '])
            .next()
            .unwrap_or(&name)
            .split('/')
            .next()
            .unwrap_or(&name);
        let start_line = node.start_position().row + 1;
        let end_line = node.end_position().row + 1;

        let mut acc = ComplexityAcc::default();
        walk_function_body(node, source, lang, base_name, 0, true, &mut acc);

        let slice = &source[node.start_byte()..node.end_byte()];
        let sloc = count_sloc(&String::from_utf8_lossy(slice), lang);

        out.push(FunctionMetrics {
            name,
            start_line,
            end_line,
            cognitive: acc.cognitive,
            cyclomatic: 1 + acc.cyclomatic_decisions,
            max_nesting: acc.max_nesting,
            sloc,
        });
        // Do not double-report nested lambdas/closures as top-level functions;
        // their complexity is already attributed (with nesting penalty) to the enclosing function.
        return;
    }

    // Track enclosing class / impl scope for readable method names
    let next_scope = extract_scope_name(node, source, lang);
    let effective_scope = next_scope.as_deref().or(scope_prefix);

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_functions(child, source, lang, effective_scope, out);
    }
}

fn walk_top_level(
    node: Node,
    source: &[u8],
    lang: TsLangKind,
    nesting: u32,
    acc: &mut ComplexityAcc,
) {
    if is_function_node(node, source, lang) {
        return;
    }
    walk_node_metrics(node, source, lang, "", nesting, false, true, acc);
}

fn walk_function_body(
    node: Node,
    source: &[u8],
    lang: TsLangKind,
    fn_name: &str,
    nesting: u32,
    is_root_fn: bool,
    acc: &mut ComplexityAcc,
) {
    walk_node_metrics(node, source, lang, fn_name, nesting, is_root_fn, false, acc);
}

#[allow(clippy::too_many_arguments)]
fn walk_node_metrics(
    node: Node,
    source: &[u8],
    lang: TsLangKind,
    fn_name: &str,
    nesting: u32,
    is_root_fn: bool,
    skip_functions: bool,
    acc: &mut ComplexityAcc,
) {
    let kind = node.kind();

    if skip_functions && is_function_node(node, source, lang) {
        return;
    }

    // Nested closures / inner functions increase nesting depth inside enclosing function
    if !is_root_fn && is_nested_callable(kind, lang) {
        if skip_functions {
            return;
        }
        let next_nesting = nesting + 1;
        acc.max_nesting = acc.max_nesting.max(next_nesting);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            walk_node_metrics(child, source, lang, fn_name, next_nesting, false, false, acc);
        }
        return;
    }

    // Check if this `if` is actually an `else if` (hybrid increment: +1, no extra nesting increment)
    if is_else_if_node(node, lang) {
        acc.cognitive += 1;
        acc.cyclomatic_decisions += 1;
        acc.max_nesting = acc.max_nesting.max(nesting);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            // Condition stays at current nesting; body uses same nesting (already inside the outer if's level)
            let child_nesting = if is_else_if_body(child, lang) {
                nesting + 1
            } else {
                nesting
            };
            walk_node_metrics(
                child,
                source,
                lang,
                fn_name,
                child_nesting,
                false,
                skip_functions,
                acc,
            );
        }
        return;
    }

    // Structural control-flow increments (+1 + nesting, and increases nesting for children)
    if is_structural_branch(node, source, lang) {
        acc.cognitive += 1 + nesting;
        acc.cyclomatic_decisions += 1;
        let next_nesting = nesting + 1;
        acc.max_nesting = acc.max_nesting.max(next_nesting);

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            // Do not double-nest the `else` / `elif` branch attached to an `if`
            let child_nesting = if is_else_or_elif_clause(child, lang) {
                nesting
            } else {
                next_nesting
            };
            walk_node_metrics(
                child,
                source,
                lang,
                fn_name,
                child_nesting,
                false,
                skip_functions,
                acc,
            );
        }
        return;
    }

    // Flat +1 increments (no nesting penalty): else, elif/else-if clause, catch/finally/default, labeled jumps
    if is_else_clause(node, lang) {
        acc.cognitive += 1;
        // Only increment nesting inside plain `else` block (not when wrapping `else if`,
        // and not in Elixir where `else_block` is already nested inside `do_block`).
        let wraps_if = has_child_if(node, lang);
        let child_nesting = if wraps_if || lang == TsLangKind::Elixir {
            nesting
        } else {
            nesting + 1
        };
        if !wraps_if {
            acc.max_nesting = acc.max_nesting.max(child_nesting);
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            walk_node_metrics(
                child,
                source,
                lang,
                fn_name,
                child_nesting,
                false,
                skip_functions,
                acc,
            );
        }
        return;
    }

    // Switch/match case arms contribute to cyclomatic complexity (cognitive already counted the switch/match)
    if is_case_arm(node, lang) {
        acc.cyclomatic_decisions += 1;
    }

    // Boolean operator chains (`&&`, `||`, `and`, `or`)
    if is_boolean_expr(node, source, lang) {
        // Only score at the root of a boolean expression chain
        let parent_is_bool = node
            .parent()
            .map(|p| is_boolean_expr(p, source, lang))
            .unwrap_or(false);
        if !parent_is_bool {
            let mut ops = Vec::new();
            collect_boolean_ops(node, source, lang, &mut ops);
            acc.cyclomatic_decisions += ops.len() as u32;
            // Sonar cognitive rule: +1 per sequence of identical boolean operators
            let mut prev: Option<&str> = None;
            for op in ops {
                if prev != Some(op) {
                    acc.cognitive += 1;
                    prev = Some(op);
                }
            }
        }
    }

    // Labeled break/continue or goto: +1 cognitive
    if is_jump_with_label(node, lang) {
        acc.cognitive += 1;
    }

    // Direct recursion: +1 cognitive
    if !fn_name.is_empty() && is_recursive_call(node, source, lang, fn_name) {
        acc.cognitive += 1;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_node_metrics(
            child,
            source,
            lang,
            fn_name,
            nesting,
            false,
            skip_functions,
            acc,
        );
    }
}

fn elixir_call_target<'a>(node: Node, source: &'a [u8]) -> Option<&'a str> {
    if node.kind() != "call" {
        return None;
    }
    node.child_by_field_name("target")
        .and_then(|t| t.utf8_text(source).ok())
}

fn elixir_has_body(node: Node, source: &[u8]) -> bool {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "do_block" {
            return true;
        }
        if child.kind() == "arguments" {
            let mut ac = child.walk();
            for arg in child.children(&mut ac) {
                if arg.kind() == "keywords"
                    && arg
                        .utf8_text(source)
                        .map(|t| t.contains("do:"))
                        .unwrap_or(false)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn is_function_node(node: Node, source: &[u8], lang: TsLangKind) -> bool {
    let kind = node.kind();
    match lang {
        TsLangKind::Go => matches!(kind, "function_declaration" | "method_declaration"),
        TsLangKind::Python => kind == "function_definition",
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            if matches!(kind, "function_declaration" | "method_definition") {
                return true;
            }
            // Top-level / assigned arrow functions: `const foo = () => { ... }`
            if matches!(kind, "arrow_function" | "function_expression")
                && let Some(p) = node.parent()
            {
                return matches!(p.kind(), "variable_declarator" | "pair" | "public_field_definition" | "field_definition");
            }
            false
        }
        TsLangKind::Rust => kind == "function_item",
        TsLangKind::Elixir => {
            matches!(
                elixir_call_target(node, source),
                Some("def" | "defp" | "defmacro" | "defmacrop" | "defguard" | "defguardp")
            ) && elixir_has_body(node, source)
        }
    }
}

fn is_nested_callable(kind: &str, lang: TsLangKind) -> bool {
    match lang {
        TsLangKind::Go => kind == "func_literal",
        TsLangKind::Python => matches!(kind, "function_definition" | "lambda"),
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            matches!(kind, "arrow_function" | "function_expression" | "function_declaration")
        }
        TsLangKind::Rust => matches!(kind, "closure_expression" | "function_item"),
        TsLangKind::Elixir => kind == "anonymous_function",
    }
}

fn is_structural_branch(node: Node, source: &[u8], lang: TsLangKind) -> bool {
    let kind = node.kind();
    match lang {
        TsLangKind::Go => matches!(
            kind,
            "if_statement"
                | "for_statement"
                | "expression_switch_statement"
                | "type_switch_statement"
                | "select_statement"
        ),
        TsLangKind::Python => matches!(
            kind,
            "if_statement"
                | "for_statement"
                | "while_statement"
                | "match_statement"
                | "except_clause"
                | "conditional_expression"
                | "list_comprehension"
                | "dictionary_comprehension"
                | "set_comprehension"
                | "generator_expression"
        ),
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => matches!(
            kind,
            "if_statement"
                | "for_statement"
                | "for_in_statement"
                | "while_statement"
                | "do_statement"
                | "switch_statement"
                | "catch_clause"
                | "ternary_expression"
        ),
        TsLangKind::Rust => matches!(
            kind,
            "if_expression"
                | "for_expression"
                | "while_expression"
                | "loop_expression"
                | "match_expression"
        ),
        TsLangKind::Elixir => {
            matches!(kind, "rescue_block" | "catch_block")
                || matches!(
                    elixir_call_target(node, source),
                    Some("if" | "unless" | "case" | "cond" | "with" | "for" | "receive")
                )
        }
    }
}

fn is_else_if_node(node: Node, lang: TsLangKind) -> bool {
    match lang {
        TsLangKind::Python => node.kind() == "elif_clause",
        TsLangKind::Go => {
            node.kind() == "if_statement"
                && node
                    .parent()
                    .map(|p| p.kind() == "if_statement")
                    .unwrap_or(false)
        }
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            node.kind() == "if_statement"
                && node
                    .parent()
                    .map(|p| p.kind() == "else_clause")
                    .unwrap_or(false)
        }
        TsLangKind::Rust => {
            node.kind() == "if_expression"
                && node
                    .parent()
                    .map(|p| p.kind() == "else_clause")
                    .unwrap_or(false)
        }
        TsLangKind::Elixir => false,
    }
}

fn is_else_if_body(child: Node, lang: TsLangKind) -> bool {
    match lang {
        TsLangKind::Python => child.kind() == "block",
        TsLangKind::Go => child.kind() == "block",
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            child.kind() == "statement_block"
        }
        TsLangKind::Rust => child.kind() == "block",
        TsLangKind::Elixir => false,
    }
}

fn is_else_or_elif_clause(node: Node, lang: TsLangKind) -> bool {
    let kind = node.kind();
    match lang {
        TsLangKind::Python => matches!(kind, "elif_clause" | "else_clause"),
        TsLangKind::Go => {
            // In tree-sitter-go, `if ... {} else ...` puts the else branch as `alternative`
            kind == "if_statement"
                || node
                    .parent()
                    .and_then(|p| p.child_by_field_name("alternative"))
                    .map(|alt| alt.id() == node.id())
                    .unwrap_or(false)
        }
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            kind == "else_clause"
        }
        TsLangKind::Rust => kind == "else_clause",
        TsLangKind::Elixir => kind == "else_block",
    }
}

fn is_else_clause(node: Node, lang: TsLangKind) -> bool {
    match lang {
        TsLangKind::Python => node.kind() == "else_clause",
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript | TsLangKind::Rust => {
            node.kind() == "else_clause" && !has_child_if(node, lang)
        }
        TsLangKind::Go => {
            // In tree-sitter-go, plain `else { ... }` is a `block` in the `alternative` field
            node.kind() == "block"
                && node
                    .parent()
                    .and_then(|p| p.child_by_field_name("alternative"))
                    .map(|alt| alt.id() == node.id())
                    .unwrap_or(false)
        }
        TsLangKind::Elixir => node.kind() == "else_block",
    }
}

fn has_child_if(node: Node, lang: TsLangKind) -> bool {
    let target = match lang {
        TsLangKind::Rust => "if_expression",
        _ => "if_statement",
    };
    let mut cursor = node.walk();
    node.children(&mut cursor).any(|c| c.kind() == target)
}

fn is_case_arm(node: Node, lang: TsLangKind) -> bool {
    let kind = node.kind();
    match lang {
        TsLangKind::Go => matches!(kind, "expression_case" | "type_case" | "communication_case"),
        TsLangKind::Python => kind == "case_clause",
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            kind == "switch_case"
        }
        TsLangKind::Rust => kind == "match_arm",
        TsLangKind::Elixir => {
            if kind != "stab_clause" {
                return false;
            }
            // Don't count a single-clause `fn x -> ... end` as a case arm;
            // multi-clause `fn` and `case`/`cond`/`with`/`rescue`/`catch`/`receive` arms count.
            if let Some(parent) = node.parent()
                && parent.kind() == "anonymous_function"
            {
                let mut c = parent.walk();
                let clause_count = parent
                    .children(&mut c)
                    .filter(|ch| ch.kind() == "stab_clause")
                    .count();
                return clause_count > 1;
            }
            true
        }
    }
}

fn boolean_op_of<'a>(node: Node, source: &'a [u8], lang: TsLangKind) -> Option<&'a str> {
    let kind = node.kind();
    let is_bin = match lang {
        TsLangKind::Python => kind == "boolean_operator",
        TsLangKind::Elixir => kind == "binary_operator",
        TsLangKind::Go | TsLangKind::Rust | TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            kind == "binary_expression"
        }
    };
    if !is_bin {
        return None;
    }
    let op_node = node.child_by_field_name("operator")?;
    let op = op_node.utf8_text(source).ok()?;
    match op {
        "&&" | "||" | "and" | "or" => Some(op),
        _ => None,
    }
}

fn is_boolean_expr(node: Node, source: &[u8], lang: TsLangKind) -> bool {
    boolean_op_of(node, source, lang).is_some()
}

fn collect_boolean_ops<'a>(
    node: Node,
    source: &'a [u8],
    lang: TsLangKind,
    ops: &mut Vec<&'a str>,
) {
    if let Some(op) = boolean_op_of(node, source, lang) {
        if let Some(left) = node.child_by_field_name("left") {
            collect_boolean_ops(left, source, lang, ops);
        }
        ops.push(op);
        if let Some(right) = node.child_by_field_name("right") {
            collect_boolean_ops(right, source, lang, ops);
        }
    }
}

fn is_jump_with_label(node: Node, lang: TsLangKind) -> bool {
    let kind = node.kind();
    match lang {
        TsLangKind::Go => {
            kind == "goto_statement"
                || (matches!(kind, "break_statement" | "continue_statement")
                    && node.named_child_count() > 0)
        }
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            matches!(kind, "break_statement" | "continue_statement")
                && node.named_child_count() > 0
        }
        TsLangKind::Rust => {
            matches!(kind, "break_expression" | "continue_expression") && {
                let mut cursor = node.walk();
                node.children(&mut cursor).any(|c| c.kind() == "lifetime" || c.kind() == "label")
            }
        }
        TsLangKind::Python | TsLangKind::Elixir => false,
    }
}

fn is_recursive_call(node: Node, source: &[u8], lang: TsLangKind, fn_name: &str) -> bool {
    if lang == TsLangKind::Elixir {
        if node.kind() != "call" {
            return false;
        }
        // Ignore the function header call inside `def foo(...)`
        if let Some(p) = node.parent()
            && p.kind() == "arguments"
            && let Some(gp) = p.parent()
            && is_function_node(gp, source, lang)
        {
            return false;
        }
        // Also ignore `foo(...)` inside `def foo(...) when ...`
        if let Some(p) = node.parent()
            && p.kind() == "binary_operator"
            && let Some(gp) = p.parent()
            && gp.kind() == "arguments"
            && let Some(ggp) = gp.parent()
            && is_function_node(ggp, source, lang)
        {
            return false;
        }
        if let Some(target) = node.child_by_field_name("target") {
            let text = target.utf8_text(source).unwrap_or("");
            let last_ident = text.rsplit('.').next().unwrap_or(text);
            return last_ident == fn_name;
        }
        return false;
    }
    let callee = match lang {
        TsLangKind::Go | TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript | TsLangKind::Rust
            if node.kind() == "call_expression" =>
        {
            node.child_by_field_name("function")
        }
        TsLangKind::Python if node.kind() == "call" => node.child_by_field_name("function"),
        _ => None,
    };
    let Some(callee_node) = callee else {
        return false;
    };
    let text = callee_node.utf8_text(source).unwrap_or("");
    let last_ident = text.rsplit(['.', ':']).next().unwrap_or(text);
    last_ident == fn_name
}

fn extract_scope_name(node: Node, source: &[u8], lang: TsLangKind) -> Option<String> {
    let kind = node.kind();
    match lang {
        TsLangKind::Python if kind == "class_definition" => node
            .child_by_field_name("name")
            .and_then(|n| n.utf8_text(source).ok())
            .map(String::from),
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript
            if matches!(kind, "class_declaration" | "class") =>
        {
            node.child_by_field_name("name")
                .and_then(|n| n.utf8_text(source).ok())
                .map(String::from)
        }
        TsLangKind::Rust if kind == "impl_item" => node
            .child_by_field_name("type")
            .and_then(|n| n.utf8_text(source).ok())
            .map(|s| s.split('<').next().unwrap_or(s).trim().to_string()),
        TsLangKind::Elixir
            if matches!(
                elixir_call_target(node, source),
                Some("defmodule" | "defprotocol" | "defimpl")
            ) =>
        {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "arguments"
                    && let Some(first) = child.named_child(0)
                    && let Ok(txt) = first.utf8_text(source)
                {
                    let short = txt.rsplit('.').next().unwrap_or(txt).trim();
                    if !short.is_empty() {
                        return Some(short.to_string());
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_elixir_fn_name(node: Node, source: &[u8]) -> String {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "arguments" {
            let Some(mut head) = child.named_child(0) else {
                continue;
            };
            // Unwrap guard: `foo(a, b) when is_integer(a)`
            if head.kind() == "binary_operator"
                && let Some(left) = head.child_by_field_name("left")
            {
                head = left;
            }
            if head.kind() == "call" {
                let name = head
                    .child_by_field_name("target")
                    .and_then(|n| n.utf8_text(source).ok())
                    .unwrap_or("<anon>");
                let mut arity = 0usize;
                let mut hc = head.walk();
                for ch in head.children(&mut hc) {
                    if ch.kind() == "arguments" {
                        arity = ch.named_child_count();
                    }
                }
                return format!("{name}/{arity}");
            }
            if head.kind() == "identifier"
                && let Ok(name) = head.utf8_text(source)
            {
                return format!("{name}/0");
            }
        }
    }
    "<anon>".to_string()
}

fn extract_function_name(
    node: Node,
    source: &[u8],
    lang: TsLangKind,
    scope_prefix: Option<&str>,
) -> String {
    let raw_name = match lang {
        TsLangKind::Go => {
            let fn_name = node
                .child_by_field_name("name")
                .and_then(|n| n.utf8_text(source).ok())
                .unwrap_or("<anon>");
            if node.kind() == "method_declaration"
                && let Some(recv) = node.child_by_field_name("receiver")
                && let Ok(recv_txt) = recv.utf8_text(source)
            {
                let recv_type = recv_txt
                    .trim_matches(|c| c == '(' || c == ')')
                    .split_whitespace()
                    .last()
                    .unwrap_or("")
                    .trim_start_matches('*');
                if !recv_type.is_empty() {
                    return format!("{recv_type}.{fn_name}");
                }
            }
            fn_name.to_string()
        }
        TsLangKind::Python | TsLangKind::Rust => node
            .child_by_field_name("name")
            .and_then(|n| n.utf8_text(source).ok())
            .unwrap_or("<anon>")
            .to_string(),
        TsLangKind::TypeScript | TsLangKind::Tsx | TsLangKind::JavaScript => {
            if let Some(n) = node
                .child_by_field_name("name")
                .and_then(|n| n.utf8_text(source).ok())
            {
                n.to_string()
            } else if let Some(parent) = node.parent() {
                parent
                    .child_by_field_name("name")
                    .or_else(|| parent.child_by_field_name("key"))
                    .and_then(|n| n.utf8_text(source).ok())
                    .unwrap_or("<anon>")
                    .to_string()
            } else {
                "<anon>".to_string()
            }
        }
        TsLangKind::Elixir => extract_elixir_fn_name(node, source),
    };

    match scope_prefix {
        Some(scope) => {
            let sep = if lang == TsLangKind::Rust { "::" } else { "." };
            format!("{scope}{sep}{raw_name}")
        }
        None => raw_name,
    }
}

fn count_sloc(source: &str, lang: TsLangKind) -> u32 {
    let line_comment = match lang {
        TsLangKind::Python | TsLangKind::Elixir => "#",
        _ => "//",
    };
    source
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with(line_comment)
        })
        .count() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_go_cognitive_and_cyclomatic() {
        let code = r#"
package billing

type Processor struct{}

func (p *Processor) Charge(amount int, retry bool, vip bool) int {
    if amount <= 0 {
        return 0
    }
    for i := 0; i < 3; i++ {
        if retry && vip {
            if amount > 100 {
                return amount - 10
            }
        } else {
            return amount
        }
    }
    return amount
}
"#;
        let fc = analyze_source("billing/processor.go", code).unwrap();
        assert_eq!(fc.functions.len(), 1);
        let f = &fc.functions[0];
        assert_eq!(f.name, "Processor.Charge");
        // if(+1), for(+1), if(+2), &&(+1), if(+3), else(+1) = 9
        assert!(f.cognitive >= 8, "expected cognitive >= 8, got {}", f.cognitive);
        assert!(f.cyclomatic >= 5, "expected cyclomatic >= 5, got {}", f.cyclomatic);
        assert!(f.max_nesting >= 3);
    }

    #[test]
    fn test_python_cognitive_and_nesting() {
        let code = r#"
class Checkout:
    def process_refund(self, order, force):
        if not order:
            return None
        for item in order.items:
            if item.refundable and (force or item.days < 30):
                try:
                    self.refund(item)
                except ValueError:
                    return False
            elif item.partial:
                self.partial(item)
        return True
"#;
        let fc = analyze_source("payments/checkout.py", code).unwrap();
        assert_eq!(fc.functions.len(), 1);
        let f = &fc.functions[0];
        assert_eq!(f.name, "Checkout.process_refund");
        assert!(f.cognitive >= 10, "got {}", f.cognitive);
        assert!(f.cyclomatic >= 6, "got {}", f.cyclomatic);
    }

    #[test]
    fn test_typescript_arrow_and_methods() {
        let code = r#"
export const evaluateRisk = (score: number, active: boolean) => {
    if (score > 80 && active) {
        for (let i = 0; i < 5; i++) {
            if (i % 2 === 0) {
                score += 1;
            }
        }
    }
    return score > 90 ? "high" : "low";
};
"#;
        let fc = analyze_source("src/risk.ts", code).unwrap();
        assert_eq!(fc.functions.len(), 1);
        let f = &fc.functions[0];
        assert_eq!(f.name, "evaluateRisk");
        assert!(f.cognitive >= 7, "got {}", f.cognitive);
    }

    #[test]
    fn test_rust_impl_methods() {
        let code = r#"
struct Engine;

impl Engine {
    fn run(&self, items: &[i32]) -> i32 {
        let mut sum = 0;
        for x in items {
            match x {
                0 => continue,
                v if *v > 10 => sum += v,
                _ => sum += 1,
            }
        }
        sum
    }
}
"#;
        let fc = analyze_source("src/engine.rs", code).unwrap();
        assert_eq!(fc.functions.len(), 1);
        assert_eq!(fc.functions[0].name, "Engine::run");
        assert!(fc.functions[0].cognitive >= 3);
        assert!(fc.functions[0].cyclomatic >= 4);
    }

    #[test]
    fn test_elixir_module_functions_and_branches() {
        let code = r#"
defmodule Alexandria.Publishing do
  # Bodyless head should be skipped
  def publish(doc, opts \\ [])

  def publish(doc, opts) when is_map(doc) and is_list(opts) do
    with {:ok, validated} <- validate(doc),
         {:ok, html} <- render(validated) do
      if opts[:notify] && !opts[:silent] do
        case notify(html) do
          :ok -> {:ok, html}
          {:error, reason} -> {:error, reason}
        end
      else
        {:ok, html}
      end
    else
      {:error, reason} -> {:error, reason}
    end
  rescue
    e -> {:error, e}
  end

  defp helper(x), do: if(x > 0, do: x, else: 0)
end
"#;
        let fc = analyze_source("server/lib/alexandria/publishing.ex", code).unwrap();
        assert_eq!(fc.language, Language::Elixir);
        assert_eq!(fc.adapter, "tree-sitter");
        assert_eq!(fc.functions.len(), 2, "functions: {:?}", fc.functions);
        assert_eq!(fc.functions[0].name, "Publishing.publish/2");
        assert!(
            fc.functions[0].cognitive >= 9,
            "expected cognitive >= 9, got {}",
            fc.functions[0].cognitive
        );
        assert!(
            fc.functions[0].cyclomatic >= 7,
            "expected cyclomatic >= 7, got {}",
            fc.functions[0].cyclomatic
        );
        assert!(
            fc.functions[0].max_nesting >= 3,
            "expected max_nesting >= 3, got {}",
            fc.functions[0].max_nesting
        );
        assert_eq!(fc.functions[1].name, "Publishing.helper/1");
        assert!(fc.functions[1].cognitive >= 1);
    }
}
