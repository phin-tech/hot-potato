use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Alice Dev")
        .env("GIT_AUTHOR_EMAIL", "alice@example.com")
        .env("GIT_COMMITTER_NAME", "Alice Dev")
        .env("GIT_COMMITTER_EMAIL", "alice@example.com")
        .output()
        .expect("git command failed to spawn");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn git_at(dir: &Path, args: &[&str], unix_ts: i64) {
    let date_str = format!("@{unix_ts} +0000");
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Alice Dev")
        .env("GIT_AUTHOR_EMAIL", "alice@example.com")
        .env("GIT_COMMITTER_NAME", "Alice Dev")
        .env("GIT_COMMITTER_EMAIL", "alice@example.com")
        .env("GIT_AUTHOR_DATE", &date_str)
        .env("GIT_COMMITTER_DATE", &date_str)
        .output()
        .expect("git command failed");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn hot_potato(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hot-potato"))
        .arg("--path")
        .arg(dir)
        .args(args)
        .output()
        .expect("hot-potato binary failed to execute")
}

fn setup_polyglot_repo() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    git(root, &["init", "-b", "main"]);
    fs::create_dir_all(root.join("src")).unwrap();

    let complex_py = r#"
class Billing:
    def process_refund(self, order, retries, force):
        if not order:
            return None
        for item in order.items:
            if item.refundable and (force or item.age_days < 30):
                for attempt in range(retries):
                    if attempt > 0 and item.requires_approval:
                        if item.amount > 500:
                            if not item.approved:
                                return False
                        else:
                            item.auto_approve()
                    elif item.partial:
                        if item.amount > 10:
                            item.refund_partial()
        return True

    def tiny_helper(self, x):
        return x + 1
"#;

    let stable_go = r#"
package parser

func ParseLegacy(tokens []string, strict bool) int {
    total := 0
    for _, t := range tokens {
        if t == "a" || t == "b" {
            if strict {
                for i := 0; i < 3; i++ {
                    if i > 1 {
                        total += i
                    }
                }
            }
        } else if t == "c" {
            total += 2
        }
    }
    return total
}
"#;

    let simple_ts = r#"
export const VERSION = "1.0.0";
export function getVersion(): string {
    return VERSION;
}
"#;

    fs::write(root.join("src/billing.py"), complex_py).unwrap();
    fs::write(root.join("src/legacy_parser.go"), stable_go).unwrap();
    fs::write(root.join("src/version.ts"), simple_ts).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "feat: initial polyglot repo"]);

    for i in 1..=8 {
        let updated_py =
            complex_py.replace("item.amount > 500", &format!("item.amount > {}", 500 + i));
        fs::write(root.join("src/billing.py"), updated_py).unwrap();
        let updated_ts = simple_ts.replace("1.0.0", &format!("1.0.{i}"));
        fs::write(root.join("src/version.ts"), updated_ts).unwrap();
        git(root, &["add", "."]);
        let msg = if i % 2 == 0 {
            format!("fix(billing): handle edge case #{i}")
        } else {
            format!("chore(billing): tweak refund threshold #{i}")
        };
        git(root, &["commit", "-m", &msg]);
    }

    tmp
}

fn make_py_with_branches(n_branches: usize) -> String {
    let mut s = String::from("def work(x, items):\n    total = 0\n    for i in items:\n");
    for k in 0..n_branches {
        s.push_str(&format!(
            "        if x == {k}:\n            if i > {k}:\n                total += i\n"
        ));
    }
    s.push_str("    return total\n");
    s
}

#[test]
fn test_scan_canonical_schema_v1_and_html_dashboard() {
    let tmp = setup_polyglot_repo();
    let root = tmp.path();

    // Add a coverage.json splitting billing.py (15% unprotected) vs legacy_parser.go (85% covered)
    fs::write(
        root.join("coverage.json"),
        r#"{
            "files": {
                "src/billing.py": { "summary": { "num_statements": 40, "covered_lines": 10, "num_branches": 20, "covered_branches": 3 } },
                "src/legacy_parser.go": { "summary": { "num_statements": 30, "covered_lines": 27, "num_branches": 20, "covered_branches": 17 } }
            }
        }"#,
    )
    .unwrap();

    let html_path = root.join("dashboard.html");
    // Without --coverage, hot files must report "hot_potato" (never "unprotected_hot_potato")
    let no_cov = hot_potato(root, &["scan", "--format", "json"]);
    assert!(no_cov.status.success());
    let no_cov_json: serde_json::Value = serde_json::from_slice(&no_cov.stdout).unwrap();
    assert_eq!(no_cov_json["summary"]["coverage_loaded"], false);
    assert_eq!(no_cov_json["files"][0]["quadrant"], "hot_potato");

    let out = hot_potato(
        root,
        &[
            "--coverage",
            &root.join("coverage.json").to_string_lossy(),
            "scan",
            "--format",
            "json",
            "--html",
            &html_path.to_string_lossy(),
        ],
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["meta"]["branch"], "main");
    assert_eq!(json["summary"]["total_files"], 3);

    let files = json["files"].as_array().unwrap();
    let top = &files[0];
    assert_eq!(top["path"], "src/billing.py");
    assert_eq!(top["quadrant"], "unprotected_hot_potato");
    assert!(top["score"].as_f64().unwrap() > 65.0);
    assert_eq!(top["functions"][0]["name"], "Billing.process_refund");

    let go_entry = files.iter().find(|h| h["path"] == "src/legacy_parser.go").unwrap();
    assert!(top["score"].as_f64().unwrap() > go_entry["score"].as_f64().unwrap());

    let ts_entry = files.iter().find(|h| h["path"] == "src/version.ts").unwrap();
    assert_eq!(ts_entry["score"].as_f64().unwrap(), 0.0);

    let html = fs::read_to_string(&html_path).unwrap();
    assert!(html.contains(r#"<script id="hot-potato-data" type="application/json">"#));
    assert!(html.contains("Copy Agent Refactor Brief"));
    assert!(html.contains("src/billing.py"));
}

#[test]
fn test_check_fails_on_hotspot_regression_and_passes_on_cooldown() {
    let tmp = setup_polyglot_repo();
    let root = tmp.path();

    git(root, &["checkout", "-b", "feat/add-more-branches"]);
    let cur = fs::read_to_string(root.join("src/billing.py")).unwrap();
    let worse = cur.replace(
        "item.auto_approve()",
        "if item.vip and (force or item.country == 'US'):\n                                if item.tax_exempt:\n                                    item.auto_approve()",
    );
    fs::write(root.join("src/billing.py"), worse).unwrap();

    let out = hot_potato(root, &["check", "--base", "main", "--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    let check_json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(check_json["passed"], false);
    assert_eq!(check_json["files"][0]["kind"], "regression");

    let bypass = hot_potato(root, &["check", "--base", "main", "--allow-bypass"]);
    assert!(bypass.status.success());

    let simpler = "class Billing:\n    def process_refund(self, order, retries, force):\n        return bool(order)\n";
    fs::write(root.join("src/billing.py"), simpler).unwrap();
    let win = hot_potato(root, &["check", "--base", "main", "--format", "json"]);
    assert!(win.status.success());
    let win_json: serde_json::Value = serde_json::from_slice(&win.stdout).unwrap();
    assert_eq!(win_json["files"][0]["kind"], "cooldown_win");
}

#[test]
fn test_explain_shows_functions_and_temporal_coupling() {
    let tmp = setup_polyglot_repo();
    let exp = hot_potato(tmp.path(), &["explain", "src/billing.py"]);
    assert!(exp.status.success());
    let out = String::from_utf8_lossy(&exp.stdout);
    assert!(out.contains("Billing.process_refund"));
    assert!(out.contains("src/version.ts"));
}

#[test]
fn test_complexity_velocity_separates_boiling_over_from_cooling_down() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    git(root, &["init", "-b", "main"]);
    fs::create_dir_all(root.join("src")).unwrap();

    let now = chrono::Utc::now().timestamp();
    let day = 86_400_i64;
    let schedule = [(60, 1, 16), (45, 3, 14), (30, 5, 12), (15, 7, 10), (1, 8, 8)];

    for (idx, (days_ago, boil_n, cool_n)) in schedule.iter().enumerate() {
        fs::write(root.join("src/boiling.py"), make_py_with_branches(*boil_n)).unwrap();
        fs::write(root.join("src/cooling.py"), make_py_with_branches(*cool_n)).unwrap();
        git(root, &["add", "."]);
        git_at(
            root,
            &["commit", "-m", &format!("chore: step {idx}")],
            now - days_ago * day,
        );
    }

    let out = hot_potato(root, &["scan", "--format", "json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let files = json["files"].as_array().unwrap();
    let boil = files.iter().find(|f| f["path"] == "src/boiling.py").unwrap();
    let cool = files.iter().find(|f| f["path"] == "src/cooling.py").unwrap();

    assert_eq!(boil["trajectory"], "boiling_over");
    assert_eq!(cool["trajectory"], "cooling_down");
    assert!(boil["score"].as_f64().unwrap() > cool["score"].as_f64().unwrap());
}
