//! Every lmprobe operation runs through the lmcode host against an offline fixture. AWS
//! operations use an `aws` stub on PATH.

mod lmprobe_support;

use lmprobe_support::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
  /// Read op on the shared fixture.
  Read,
  /// Write op on a fresh fixture, with `confirm: true` in the parameter object.
  Write,
  /// Needs a network tool; offline it must fail with this standard code and tool_code.
  Offline(&'static str, &'static str),
  /// Covered by the aws stub tests below.
  Aws,
}
use Mode::*;

/// One invocation per published operation (JSON form; the flags form is unit-tested).
fn table() -> Vec<(&'static str, Value, Mode)> {
  vec![
    ("discover_projects", json!({"path": "."}), Read),
    (
      "search_symbols",
      json!({"name": "helper", "path": "src"}),
      Read,
    ),
    ("def_symbol", json!({"name": "helper"}), Read),
    ("ref_symbol", json!({"name": "helper"}), Read),
    ("list_kinds", json!({"lang": "rust"}), Read),
    ("callers_of", json!({"name": "helper"}), Read),
    ("imports_of", json!({"name": "os"}), Read),
    ("decorations_of", json!({"name": "require_auth"}), Read),
    ("evolution_of", json!({"name": "helper"}), Read),
    ("callees_of", json!({"name": "run"}), Read),
    ("supertypes_of", json!({"name": "Square"}), Read),
    ("subtypes_of", json!({"name": "Shape"}), Read),
    ("overrides_of", json!({"name": "area"}), Read),
    ("exports_of", json!({"name": "User"}), Read),
    ("impact_of", json!({"symbol": "helper"}), Read),
    (
      "pr_triage",
      json!({"url": "https://github.com/example/repo/pull/1"}),
      Offline("COMMAND_FAILED", "GITHUB_CLI_FAILED"),
    ),
    ("context_bundle", json!({"symbol": "User"}), Read),
    (
      "ast_diff",
      json!({"file": "src/lib.rs", "from": "HEAD~1", "to": "HEAD"}),
      Read,
    ),
    (
      "diff_context",
      json!({"from": "HEAD~1", "to": "HEAD"}),
      Read,
    ),
    (
      "resource_sites",
      json!({"acquire": "open", "release": "close", "path": "."}),
      Read,
    ),
    ("async_leaks", json!({"call": ["fetch"], "path": "."}), Read),
    (
      "crypto_sites",
      json!({"algorithm": ["md5"], "path": "."}),
      Read,
    ),
    (
      "config_keys",
      json!({"paths": ["config.yaml"], "key": "token_key"}),
      Read,
    ),
    (
      "secrets_scan",
      json!({"path": ".", "config": "rules.toml"}),
      Read,
    ),
    ("secrets_recipes_list", json!({"provider": "aws"}), Read),
    ("secrets_recipes_show", json!({"key": "aws/python"}), Read),
    ("secrets_sources_list", json!({"language": "python"}), Read),
    (
      "secrets_sources_show",
      json!({"key": "aws-secrets-manager/python"}),
      Read,
    ),
    (
      "guard_sites",
      json!({"sensitive": "delete_user", "guard": "authorize", "path": "."}),
      Read,
    ),
    ("openapi_facts", json!({"path": "openapi.yaml"}), Read),
    (
      "route_anchors",
      json!({"path": "app.py", "framework": "fastapi"}),
      Read,
    ),
    ("http_client_calls", json!({"path": "app.py"}), Read),
    ("py_slice_candidates", json!({"paths": ["app.py"]}), Read),
    (
      "callsite_args",
      json!({"callee": "authorize", "path": "."}),
      Read,
    ),
    (
      "grep_text",
      json!({"pattern": "hello", "path": ["."]}),
      Read,
    ),
    ("find_paths", json!({"pattern": "\\.py$"}), Read),
    ("git_status", json!({}), Read),
    ("git_diff", json!({"from": "HEAD~1", "to": "HEAD"}), Read),
    ("git_log", json!({"maxCount": 5}), Read),
    (
      "git_show",
      json!({"revision": "HEAD", "file": "src/lib.rs"}),
      Read,
    ),
    ("git_branch", json!({"all": true}), Read),
    ("git_remote", json!({}), Read),
    ("git_rev_parse", json!({"revision": "HEAD~1"}), Read),
    ("git_ls_files", json!({"path": ["src"]}), Read),
    ("git_blame", json!({"file": "src/lib.rs"}), Read),
    ("history_blame", json!({"target": "helper"}), Read),
    ("history_introduced", json!({"name": "helper"}), Read),
    ("history_commit", json!({"pattern": "helper"}), Read),
    ("history_diff", json!({"pattern": "helper"}), Read),
    ("history_churn", json!({"top": 3}), Read),
    ("history_co_change", json!({"file": "src/lib.rs"}), Read),
    ("history_todos", json!({}), Read),
    ("history_evolution", json!({"name": "helper"}), Read),
    ("aws_catalog", json!({}), Aws),
    (
      "aws_query",
      json!({"service": "sts", "operation": "get-caller-identity"}),
      Aws,
    ),
    // pr-preflight keeps its cache under .git here so other rows never see it.
    (
      "pr_preflight_sync",
      json!({"repo": "example/repo", "cacheDir": ".git/pf-empty"}),
      Offline("COMMAND_FAILED", "GITHUB_CLI_FAILED"),
    ),
    (
      "pr_preflight_check",
      json!({"repo": "example/repo", "title": "Fix crash", "cacheDir": ".git/pf-empty"}),
      Offline("COMMAND_FAILED", "PREFLIGHT_CACHE_MISSING"),
    ),
    (
      "pr_preflight_lock",
      json!({"repo": "example/repo", "pr": "https://github.com/example/repo/pull/1", "cacheDir": ".git/pf-lock"}),
      Read,
    ),
    (
      "pr_preflight_unlock",
      json!({"repo": "example/repo", "cacheDir": ".git/pf-empty"}),
      Read,
    ),
    (
      "pr_preflight_status",
      json!({"cacheDir": ".git/pf-empty"}),
      Read,
    ),
    (
      "edit_preview",
      json!({"pattern": "hello", "replacement": "bye", "files": ["notes.txt"]}),
      Read,
    ),
    (
      "edit_text",
      json!({"pattern": "hello", "replacement": "bye", "files": ["notes.txt"]}),
      Write,
    ),
    (
      "fix_preview",
      json!({"pattern": "x.saturating_add(1)", "replacement": "x + 1", "path": "src"}),
      Read,
    ),
    (
      "fix_ast",
      json!({"pattern": "x.saturating_add(1)", "replacement": "x + 1", "path": "src"}),
      Write,
    ),
    (
      "find_delete",
      json!({"pattern": "notes\\.txt$", "force": true}),
      Write,
    ),
    (
      "delete_paths",
      json!({"paths": ["notes.txt"], "force": true}),
      Write,
    ),
    (
      "trace_exec",
      json!({"query": "data = f.read()", "path": "app.py", "exec": "true"}),
      Write,
    ),
    (
      "query_graphql",
      json!({"query": "{ grep(pattern: \"hello\", path: \".\") { exitStatus } }"}),
      Read,
    ),
  ]
}

fn published_ops() -> BTreeSet<String> {
  let out = run_bin(
    &bin(),
    &["--lmcode-schema", "--json"],
    Path::new(env!("CARGO_MANIFEST_DIR")),
    Opts::default(),
  );
  assert_eq!(out.code(), 0);
  out.json()["functions"]
    .as_object()
    .unwrap()
    .keys()
    .map(|name| name.strip_prefix("probe_").unwrap().to_string())
    .collect()
}

#[test]
fn the_table_covers_every_published_operation_exactly_once() {
  let names: Vec<&str> = table().iter().map(|(n, _, _)| *n).collect();
  let unique: BTreeSet<String> = names.iter().map(|n| n.to_string()).collect();
  assert_eq!(unique.len(), names.len(), "duplicate rows");
  assert_eq!(unique, published_ops());
}

fn check_result(op: &str, out: &Run, mode: Mode) {
  let envelope = out.json();
  match mode {
    Offline(code, tool) => {
      assert_eq!(envelope["ok"], false, "{op}: {envelope}");
      assert!(
        envelope["code"].as_str().unwrap_or("").contains(tool),
        "{op}: {envelope}; expected {code}"
      );
    }
    _ => {
      assert_eq!(
        out.code(),
        0,
        "{op}: {envelope}\nstderr: {}",
        out.err_text()
      );
      assert_eq!(envelope["ok"], true, "{op}: {envelope}");
      let doc = &envelope["result"];
      assert_eq!(doc["schema"], "lmprobe.result.v1", "{op}: {doc}");
      assert!(
        ["ok", "no_match", "partial"].contains(&doc["status"].as_str().unwrap_or_default()),
        "{op}: {doc}"
      );
      assert!(
        doc["source_schema"]
          .as_str()
          .is_some_and(|s| s.starts_with("lmprobe.")),
        "{op}: {doc}"
      );
    }
  }
}

#[test]
fn every_operation_runs_end_to_end_offline() {
  let shared = fixture();
  let rows: Vec<_> = table()
    .into_iter()
    .filter(|(_, _, mode)| *mode != Aws)
    .collect();
  let failures = std::sync::Mutex::new(Vec::new());
  std::thread::scope(|scope| {
    for chunk in rows.chunks(rows.len().div_ceil(8)) {
      let shared = shared.path();
      let failures = &failures;
      scope.spawn(move || {
        for (op, params, mode) in chunk {
          let fresh;
          let cwd = if *mode == Write {
            fresh = fixture();
            fresh.path().to_path_buf()
          } else {
            shared.to_path_buf()
          };
          let mut body = params.clone();
          if *mode == Write {
            body["confirm"] = json!(true);
          }
          let opts = Opts {
            env: vec![("LMPROBE_GH", "/nonexistent/gh".to_string())],
            ..Opts::default()
          };
          let out = lmcode(op, &body, &cwd, opts);
          let result = std::panic::catch_unwind(|| check_result(op, &out, *mode));
          if result.is_err() {
            failures.lock().unwrap().push(op.to_string());
          }
        }
      });
    }
  });
  let failures = failures.into_inner().unwrap();
  assert!(failures.is_empty(), "failed operations: {failures:?}");
}

#[test]
fn write_operations_change_the_fixture() {
  let r = fixture();
  let out = lmcode(
    "edit_text",
    &json!({"pattern":"hello","replacement":"bye","files":["notes.txt"],"confirm":true}),
    r.path(),
    Opts::default(),
  );
  assert_eq!(out.code(), 0, "{}", out.text());
  assert_eq!(
    fs::read_to_string(r.path().join("notes.txt")).unwrap(),
    "bye world\n"
  );
  let r = fixture();
  let out = lmcode(
    "fix_ast",
    &json!({"pattern":"x.saturating_add(1)","replacement":"x + 1","path":"src","confirm":true}),
    r.path(),
    Opts::default(),
  );
  assert_eq!(out.code(), 0, "{}", out.text());
  assert!(fs::read_to_string(r.path().join("src/lib.rs"))
    .unwrap()
    .contains("    x + 1\n"));
  let r = fixture();
  let out = lmcode(
    "find_delete",
    &json!({"pattern":"notes\\.txt$","force":true,"confirm":true}),
    r.path(),
    Opts::default(),
  );
  assert_eq!(out.code(), 0, "{}", out.text());
  assert!(!r.path().join("notes.txt").exists());
}

#[test]
fn conditionally_required_params_surface_as_validation_errors() {
  // The operation catalog cannot express "service and operation, or requestFile" as a union.
  let r = fixture();
  let out = lmcode("aws_query", &json!({}), r.path(), Opts::default());
  let doc = out.json();
  assert_eq!(
    (out.code(), &doc["ok"], &doc["code"]),
    (0, &json!(false), &json!("ARGUMENT_ERROR")),
    "{doc}"
  );
  let out = lmcode("query_graphql", &json!({}), r.path(), Opts::default());
  assert_eq!(out.json()["code"], "ARGUMENT_ERROR");
  let out = lmcode(
    "edit_preview",
    &json!({"files":["notes.txt"]}),
    r.path(),
    Opts::default(),
  );
  assert_eq!(out.json()["code"], "ARGUMENT_ERROR");
}

// ---------------------------------------------------------------------------------------------
// AWS: a stub `aws` on PATH (no network, no credentials)
// ---------------------------------------------------------------------------------------------

/// A directory holding an `aws` stub that records its argv and prints a fixed identity.
fn aws_stub() -> tempfile::TempDir {
  let dir = tempfile::tempdir().unwrap();
  let script = dir.path().join("aws");
  fs::write(
    &script,
    format!(
      "#!/bin/sh\necho \"$@\" >> '{}/calls.log'\necho '{{\"UserId\": \"AIDEXAMPLE\", \"Account\": \"000000000000\", \"Arn\": \"arn:aws:iam::000000000000:user/fixture\"}}'\n",
      dir.path().display()
    ),
  )
  .unwrap();
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
  }
  dir
}

fn path_with(dir: &Path) -> String {
  format!(
    "{}:{}",
    dir.display(),
    std::env::var("PATH").unwrap_or_default()
  )
}

fn aws_opts(stub: &Path, home: &Path) -> Opts<'static> {
  Opts {
    env: vec![
      ("PATH", path_with(stub)),
      ("HOME", home.display().to_string()),
    ],
    remove_env: vec![
      "LMPROBE_AWS",
      "AWS_PROFILE",
      "AWS_CONFIG_FILE",
      "AWS_SHARED_CREDENTIALS_FILE",
    ],
    ..Opts::default()
  }
}

#[test]
fn aws_catalog_lists_the_read_only_allowlist() {
  let stub = aws_stub();
  let home = tempfile::tempdir().unwrap();
  let out = lmcode(
    "aws_catalog",
    &json!({}),
    home.path(),
    aws_opts(stub.path(), home.path()),
  );
  check_result("aws_catalog", &out, Read);
  let text = out.text();
  assert!(text.contains("get-caller-identity"), "{text}");
  assert!(
    !stub.path().join("calls.log").exists(),
    "the catalog never runs aws"
  );
}

#[test]
fn aws_query_runs_an_allowlisted_operation_through_the_stub() {
  let stub = aws_stub();
  let home = tempfile::tempdir().unwrap();
  let out = lmcode(
    "aws_query",
    &json!({"service":"sts","operation":"get-caller-identity"}),
    home.path(),
    aws_opts(stub.path(), home.path()),
  );
  check_result("aws_query", &out, Read);
  assert!(out.text().contains("000000000000"), "{}", out.text());
  let calls = fs::read_to_string(stub.path().join("calls.log")).unwrap();
  assert!(calls.starts_with("sts get-caller-identity"), "{calls}");
}

#[test]
fn aws_query_refuses_operations_outside_the_allowlist_without_running_aws() {
  let stub = aws_stub();
  let home = tempfile::tempdir().unwrap();
  for (service, operation) in [
    ("s3api", "delete-bucket"),
    ("iam", "create-user"),
    ("sts", "assume-role"),
  ] {
    let out = lmcode(
      "aws_query",
      &json!({"service":service,"operation":operation}),
      home.path(),
      aws_opts(stub.path(), home.path()),
    );
    let doc = out.json();
    assert_eq!(doc["ok"], false, "{service} {operation}: {doc}");
    assert_eq!(
      doc["code"], "AWS_OPERATION_REFUSED",
      "{service} {operation}: {doc}"
    );
  }
  assert!(
    !stub.path().join("calls.log").exists(),
    "aws must not run for refused operations"
  );
}

#[test]
fn a_missing_aws_cli_is_command_not_found() {
  let empty = tempfile::tempdir().unwrap();
  let home = tempfile::tempdir().unwrap();
  let out = lmcode(
    "aws_query",
    &json!({"service":"sts","operation":"get-caller-identity"}),
    home.path(),
    Opts {
      env: vec![
        ("PATH", empty.path().display().to_string()),
        ("HOME", home.path().display().to_string()),
      ],
      remove_env: vec!["LMPROBE_AWS"],
      ..Opts::default()
    },
  );
  let doc = out.json();
  assert_eq!(doc["ok"], false, "{doc}");
  assert_eq!(doc["code"], "AWS_CLI_UNAVAILABLE", "{doc}");
}
