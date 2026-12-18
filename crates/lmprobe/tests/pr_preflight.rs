//! `pr-preflight`: sync through a fake `gh`, then local-only duplicate checks and the repo lock.
#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SHIM: &str = r#"#!/bin/sh
echo "$2" >> "$FAKE_GH_DIR/calls.log"
case "$2" in
  */issues\?state=open*) cat "$FAKE_GH_DIR/issues.json" ;;
  */pulls\?state=open*) cat "$FAKE_GH_DIR/open.json" ;;
  */pulls\?state=closed*) cat "$FAKE_GH_DIR/closed.json" ;;
  */pulls/*/files*) n=${2%/files*}; cat "$FAKE_GH_DIR/files_${n##*/}.json" ;;
  *) echo "unexpected $2" >&2; exit 1 ;;
esac
"#;

struct Fixture {
  dir: tempfile::TempDir,
}

fn patch(old_start: u64) -> String {
  format!("@@ -{old_start},3 +{old_start},4 @@ fn parse()\n ctx\n-old\n+new\n+more\n ctx")
}

fn pr(number: u64, state: &str, merged: bool, title: &str, body: &str) -> Value {
  json!({
    "number": number, "state": state, "title": title, "body": body,
    "merged_at": if merged { json!("2026-01-02T00:00:00Z") } else { Value::Null },
    "user": {"login": "someone"}, "updated_at": "2026-01-02T00:00:00Z",
    "html_url": format!("https://github.com/acme/widget/pull/{number}"),
  })
}

impl Fixture {
  fn new() -> Self {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Self { dir };
    let gh = fixture.path("gh");
    fs::write(&gh, SHIM).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.write(
      "issues.json",
      json!([
        {"number": 7, "state": "open", "title": "Parser panics on empty heredoc",
         "body": "thread main panicked in the heredoc lexer when the body is empty",
         "user": {"login": "reporter"}, "updated_at": "2026-01-01T00:00:00Z",
         "html_url": "https://github.com/acme/widget/issues/7"},
        {"number": 8, "state": "open", "title": "Add dark mode to the settings page",
         "body": "users want a dark theme", "user": {"login": "x"},
         "updated_at": "2026-01-01T00:00:00Z", "html_url": "https://github.com/acme/widget/issues/8"},
        // The issues list also returns PRs; they must not be stored twice.
        {"number": 20, "state": "open", "title": "Rework lexer buffering", "pull_request": {},
         "user": {"login": "someone"}, "updated_at": "2026-01-02T00:00:00Z"}
      ]),
    );
    fixture.write(
      "open.json",
      json!([pr(
        20,
        "open",
        false,
        "Rework lexer buffering",
        "Closes #31. Touches the lexer."
      )]),
    );
    fixture.write(
      "closed.json",
      json!([
        pr(15, "closed", true, "Speed up tokenizer tables", "perf work"),
        pr(16, "closed", false, "Rename config keys", "abandoned")
      ]),
    );
    fixture.write(
      "files_20.json",
      json!([{"filename": "src/lexer.rs", "patch": patch(100)}]),
    );
    fixture.write(
      "files_15.json",
      json!([{"filename": "src/tables.rs", "patch": patch(40)}]),
    );
    fixture.write("files_16.json", json!([{"filename": "src/config.rs"}]));
    fixture
  }

  fn path(&self, name: &str) -> PathBuf {
    self.dir.path().join(name)
  }

  fn write(&self, name: &str, value: Value) {
    fs::write(self.path(name), value.to_string()).unwrap();
  }

  fn diff(&self, file: &str, start: u64) -> String {
    let path = self.path("proposed.patch");
    let text = format!(
      "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{start},2 +{start},2 @@\n ctx\n-a\n+b\n"
    );
    fs::write(&path, text).unwrap();
    path.to_string_lossy().into_owned()
  }

  fn run(&self, args: &[&str]) -> (Value, Output) {
    let out = Command::new(env!("CARGO_BIN_EXE_lmprobe"))
      .arg("pr-preflight")
      .args(args)
      .args([
        "--cache-dir",
        &self.path("cache").to_string_lossy(),
        "--json",
      ])
      .env("LMPROBE_GH", self.path("gh"))
      .env("FAKE_GH_DIR", self.dir.path())
      .current_dir(self.dir.path())
      .output()
      .unwrap();
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|error| {
      panic!(
        "{error}\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
      )
    });
    // --json prints the program envelope; fold its header into the command's own object.
    assert_eq!(envelope["schema"], "lmprobe.result.v1", "{envelope}");
    let mut value = envelope["payload"]["data"].clone();
    value["schema"] = envelope["source_schema"].clone();
    value["exit_status"] = envelope["status"].clone();
    value["warnings"] = envelope["diagnostics"].clone();
    (value, out)
  }

  fn calls(&self) -> Vec<String> {
    fs::read_to_string(self.path("calls.log"))
      .unwrap_or_default()
      .lines()
      .map(str::to_string)
      .collect()
  }

  fn synced() -> Self {
    let fixture = Self::new();
    let (res, _) = fixture.run(&["sync", "acme/widget"]);
    assert_eq!(res["exit_status"], "ok", "{res}");
    fixture
  }
}

fn candidate(res: &Value, number: u64) -> &Value {
  res["candidates"]
    .as_array()
    .unwrap()
    .iter()
    .find(|candidate| candidate["number"] == number)
    .unwrap_or_else(|| panic!("no candidate #{number} in {res}"))
}

#[test]
fn sync_uses_list_endpoints_only_and_reuses_unchanged_pr_files() {
  let fixture = Fixture::new();
  let (res, _) = fixture.run(&["sync", "https://github.com/Acme/Widget"]);
  assert_eq!(res["schema"], "lmprobe.pr_preflight_sync.v1");
  assert_eq!(res["repo"], "acme/widget");
  assert_eq!(
    res["counts"],
    json!({"open_issues": 2, "open_prs": 1, "closed_prs": 2,
           "pr_files_fetched": 3, "pr_files_reused": 0, "pr_files_failed": 0})
  );
  assert_eq!(res["requests"], 6);
  let calls = fixture.calls();
  assert!(
    calls
      .iter()
      .all(|call| call.starts_with("repos/acme/widget/")),
    "{calls:?}"
  );
  assert!(
    !calls.iter().any(|call| call.contains("search")),
    "{calls:?}"
  );
  assert!(
    calls
      .iter()
      .take(3)
      .all(|call| call.contains("per_page=100")),
    "{calls:?}"
  );
  assert!(Path::new(res["cache_path"].as_str().unwrap()).is_file());

  let (again, _) = fixture.run(&["sync", "acme/widget"]);
  assert_eq!(again["counts"]["pr_files_reused"], 3, "{again}");
  assert_eq!(again["requests"], 3);
}

#[test]
fn sync_failure_keeps_the_previous_snapshot() {
  let fixture = Fixture::synced();
  fs::remove_file(fixture.path("closed.json")).unwrap();
  let (res, out) = fixture.run(&["sync", "acme/widget"]);
  assert_eq!(res["exit_status"], "error", "{res}");
  assert_eq!(res["cache_updated"], false);
  assert_ne!(out.status.code(), Some(0));
  let (status, _) = fixture.run(&["status", "acme/widget"]);
  assert_eq!(status["rows"][0]["closed_prs"], 2, "{status}");
}

#[test]
fn overlapping_lines_with_an_open_pr_abort_and_distant_lines_do_not() {
  let fixture = Fixture::synced();
  let before = fixture.calls().len();
  let diff = fixture.diff("src/lexer.rs", 101);
  let (res, out) = fixture.run(&["check", "acme/widget", "--diff", &diff]);
  assert_eq!(res["schema"], "lmprobe.pr_preflight_check.v1");
  assert_eq!(res["verdict"], "duplicate", "{res}");
  assert_eq!(res["action"], "abort");
  assert_eq!(out.status.code(), Some(0));
  let hit = candidate(&res, 20);
  assert_eq!(hit["tier"], "structural");
  assert_eq!(hit["signals"], json!(["line_overlap"]));
  assert_eq!(
    hit["overlaps"],
    json!([{"path": "src/lexer.rs", "ranges": [[100, 102]]}])
  );

  let diff = fixture.diff("src/lexer.rs", 900);
  let (res, out) = fixture.run(&["check", "acme/widget", "--diff", &diff]);
  assert_eq!(res["verdict"], "clear", "{res}");
  assert_eq!(res["action"], "proceed");
  assert_eq!(out.status.code(), Some(1));
  assert_eq!(candidate(&res, 20)["signals"], json!(["same_file"]));
  assert_eq!(candidate(&res, 20)["level"], "info");

  let (res, _) = fixture.run(&["check", "acme/widget", "--path", "src/lexer.rs:95-100"]);
  assert_eq!(res["verdict"], "duplicate", "{res}");
  assert_eq!(fixture.calls().len(), before, "check must not call gh");
}

#[test]
fn similar_report_is_a_potential_duplicate_unless_it_is_the_issue_being_fixed() {
  let fixture = Fixture::synced();
  let title = "Panic in parser when heredoc is empty";
  let (res, _) = fixture.run(&["check", "acme/widget", "--title", title]);
  assert_eq!(res["verdict"], "potential_duplicate", "{res}");
  assert_eq!(res["action"], "review");
  assert_eq!(
    res["semantic"],
    json!({"backend": "off", "status": "deferred"})
  );
  let hit = candidate(&res, 7);
  assert_eq!(hit["kind"], "issue");
  assert_eq!(hit["tier"], "similarity");
  assert!(hit["score"].as_f64().unwrap() >= 0.5, "{hit}");

  let (res, _) = fixture.run(&["check", "acme/widget", "--title", title, "--issue", "7"]);
  assert_eq!(res["verdict"], "clear", "{res}");

  let (res, _) = fixture.run(&["check", "acme/widget", "--title", "Support YAML anchors"]);
  assert_eq!(res["verdict"], "clear", "{res}");
  assert_eq!(res["candidates_total"], 0);
}

#[test]
fn an_open_pr_that_references_the_same_issue_is_a_duplicate() {
  let fixture = Fixture::synced();
  let (res, _) = fixture.run(&["check", "acme/widget", "--issue", "31"]);
  assert_eq!(res["verdict"], "duplicate", "{res}");
  let hit = candidate(&res, 20);
  assert_eq!(hit["signals"], json!(["linked_issue"]));
  assert_eq!(hit["linked_issues"], json!([31]));
}

#[test]
fn closed_prs_on_the_same_lines_ask_for_review() {
  let fixture = Fixture::synced();
  let diff = fixture.diff("src/tables.rs", 41);
  let (res, _) = fixture.run(&["check", "acme/widget", "--diff", &diff]);
  assert_eq!(res["verdict"], "potential_duplicate", "{res}");
  let hit = candidate(&res, 15);
  assert_eq!(hit["tier"], "historical");
  assert_eq!(hit["signals"], json!(["line_overlap", "already_merged"]));
  assert_eq!(
    res["flagged"],
    json!({"structural": 0, "similarity": 0, "historical": 1})
  );

  let (res, _) = fixture.run(&["check", "acme/widget", "--title", "Rename the config keys"]);
  assert_eq!(
    candidate(&res, 16)["signals"],
    json!(["similar_text", "closed_unmerged"])
  );
}

#[test]
fn a_locked_repo_refuses_checks_until_sync_sees_the_pr_resolved() {
  let fixture = Fixture::synced();
  let url = "https://github.com/acme/widget/pull/20";
  let (res, _) = fixture.run(&["lock", "acme/widget", "--pr", url]);
  assert_eq!(res["locked"], true, "{res}");
  let (res, out) = fixture.run(&["check", "acme/widget", "--title", "Support YAML anchors"]);
  assert_eq!(res["verdict"], "locked", "{res}");
  assert_eq!(res["action"], "wait");
  assert_eq!(res["lock"]["pr_number"], 20);
  assert_eq!(out.status.code(), Some(0));

  // Still open: the lock is held across a sync.
  let (res, _) = fixture.run(&["sync", "acme/widget"]);
  assert_eq!(res["lock"]["state"], "held", "{res}");
  let (res, _) = fixture.run(&["status"]);
  assert_eq!(res["rows"][0]["repo"], "acme/widget");
  assert_eq!(res["rows"][0]["locked"], true, "{res}");

  // Merged upstream: the next sync releases it.
  fixture.write("open.json", json!([]));
  fixture.write(
    "closed.json",
    json!([pr(
      20,
      "closed",
      true,
      "Rework lexer buffering",
      "Closes #31."
    )]),
  );
  let (res, _) = fixture.run(&["sync", "acme/widget"]);
  assert_eq!(res["lock"]["state"], "released", "{res}");
  let (res, _) = fixture.run(&["check", "acme/widget", "--title", "Support YAML anchors"]);
  assert_eq!(res["verdict"], "clear", "{res}");
}

#[test]
fn lock_rejects_foreign_prs_and_unlock_is_manual_release() {
  let fixture = Fixture::new();
  let out = Command::new(env!("CARGO_BIN_EXE_lmprobe"))
    .args([
      "pr-preflight",
      "lock",
      "acme/widget",
      "--pr",
      "https://github.com/other/repo/pull/1",
    ])
    .args([
      "--cache-dir",
      &fixture.path("cache").to_string_lossy(),
      "--json",
    ])
    .output()
    .unwrap();
  assert!(!out.status.success());
  let text = format!(
    "{}{}",
    String::from_utf8_lossy(&out.stdout),
    String::from_utf8_lossy(&out.stderr)
  );
  assert!(text.contains("PREFLIGHT_PR_URL_INVALID"), "{text}");

  let url = "https://github.com/acme/widget/pull/3";
  fixture.run(&["lock", "acme/widget", "--pr", url]);
  let (res, _) = fixture.run(&["unlock", "acme/widget"]);
  assert_eq!(res["released"], true, "{res}");
  let (res, _) = fixture.run(&["unlock", "acme/widget"]);
  assert_eq!(res["released"], false, "{res}");
}

#[test]
fn check_without_a_snapshot_is_an_error_that_names_sync() {
  let fixture = Fixture::new();
  let (res, out) = fixture.run(&["check", "acme/widget", "--title", "Anything at all"]);
  assert_eq!(res["exit_status"], "error", "{res}");
  assert_eq!(res["verdict"], "unknown");
  assert_eq!(res["warnings"][0]["code"], "PREFLIGHT_CACHE_MISSING");
  assert_ne!(out.status.code(), Some(0));
  assert!(fixture.calls().is_empty());
}
