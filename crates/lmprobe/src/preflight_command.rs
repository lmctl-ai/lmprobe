//! `pr-preflight`: local duplicate pre-flight for a pull request that is about to be drafted.
//!
//! `sync` is the only subcommand that talks to GitHub (list endpoints through `gh api`, core
//! rate limit, never the Search API). `check`, `lock`, `unlock` and `status` read and write the
//! local JSON cache only. Design: `durable-memory/32_pr_preflight.md`.
use crate::schema::Diagnostic;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const CACHE_SCHEMA: &str = "lmprobe.pr_preflight_cache.v1";
const BODY_LIMIT: usize = 4000;
const PAGE: usize = 100;

#[derive(Args, Debug)]
pub struct PreflightArgs {
  #[command(subcommand)]
  pub command: PreflightCommand,
}

#[derive(Subcommand, Debug)]
pub enum PreflightCommand {
  /// Fetch a repository's open issues, open PRs and recently closed PRs into the local cache.
  #[command(
    after_help = "Example:\n  lmprobe pr-preflight sync owner/repo --json\n\nUses gh api list endpoints (core rate limit, no Search API). Requires the gh CLI with access to the repository. Also releases the repository lock once its PR is closed or merged."
  )]
  Sync(SyncArgs),
  /// Compare a proposed change against the cache; makes no network calls.
  #[command(
    after_help = "Examples:\n  lmprobe pr-preflight check owner/repo --title 'Fix crash on empty input' --diff fix.patch --json\n  lmprobe pr-preflight check owner/repo --issue 42 --path src/lib.rs:10-30 --json\n\nVerdicts: duplicate (abort), potential_duplicate (review), clear (proceed), locked (wait). Run pr-preflight sync first."
  )]
  Check(Box<CheckArgs>),
  /// Mark a repository as locked by a submitted PR; check reports locked until it resolves.
  #[command(
    after_help = "Example:\n  lmprobe pr-preflight lock owner/repo --pr https://github.com/owner/repo/pull/123 --json"
  )]
  Lock(LockArgs),
  /// Remove a repository lock by hand.
  #[command(after_help = "Example:\n  lmprobe pr-preflight unlock owner/repo --json")]
  Unlock(RepoArgs),
  /// Show cache age, item counts and lock state for one or all cached repositories.
  #[command(after_help = "Example:\n  lmprobe pr-preflight status owner/repo --json")]
  Status(StatusArgs),
}

#[derive(Args, Debug)]
pub struct CacheArgs {
  /// Cache root (default: $LMPROBE_PREFLIGHT_DIR, else the XDG cache under lmprobe/pr-preflight).
  #[arg(long)]
  pub cache_dir: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct SyncArgs {
  /// Repository as owner/repo or a github.com URL.
  pub repo: String,
  /// Fetch changed files for at most this many open PRs (one request each, newest first).
  #[arg(long, default_value_t = 100)]
  pub max_pr_files: usize,
  /// Fetch changed files for at most this many recently closed PRs.
  #[arg(long, default_value_t = 20)]
  pub closed_pr_files: usize,
  #[command(flatten)]
  pub cache: CacheArgs,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticBackend {
  /// No semantic step: lexical similarity only.
  Off,
}

#[derive(Args, Debug)]
pub struct CheckArgs {
  /// Repository as owner/repo or a github.com URL.
  pub repo: String,
  /// Title of the proposed PR or bug report.
  #[arg(long)]
  pub title: Option<String>,
  /// File holding the proposed PR body or bug report; - reads stdin.
  #[arg(long)]
  pub body_file: Option<PathBuf>,
  /// Unified diff of the proposed change (git diff output); - reads stdin.
  #[arg(long)]
  pub diff: Option<PathBuf>,
  /// Touched location when no diff exists yet: PATH or PATH:START-END (base-branch lines).
  #[arg(long = "path", value_name = "PATH[:START-END]")]
  pub paths: Vec<String>,
  /// Issue number the change fixes; excluded from candidates, matched against PR references.
  #[arg(long = "issue", value_name = "NUMBER")]
  pub issues: Vec<u64>,
  /// Lexical similarity (0-1) at which a candidate becomes a potential duplicate.
  #[arg(long, default_value_t = 0.5)]
  pub threshold: f64,
  /// Maximum candidates to report, strongest first.
  #[arg(long, default_value_t = 5)]
  pub top: usize,
  /// Warn when the cache is older than this many hours.
  #[arg(long, default_value_t = 24)]
  pub max_age_hours: i64,
  /// Semantic (embedding/LLM) backend; none is built yet, so only off is accepted.
  #[arg(long, value_enum, default_value = "off")]
  pub semantic: SemanticBackend,
  #[command(flatten)]
  pub cache: CacheArgs,
}

#[derive(Args, Debug)]
pub struct LockArgs {
  /// Repository as owner/repo or a github.com URL.
  pub repo: String,
  /// URL of the submitted pull request that holds the lock.
  #[arg(long)]
  pub pr: String,
  #[command(flatten)]
  pub cache: CacheArgs,
}

#[derive(Args, Debug)]
pub struct RepoArgs {
  /// Repository as owner/repo or a github.com URL.
  pub repo: String,
  #[command(flatten)]
  pub cache: CacheArgs,
}

#[derive(Args, Debug)]
pub struct StatusArgs {
  /// Repository as owner/repo or a github.com URL; omit to list every cached repository.
  pub repo: Option<String>,
  #[command(flatten)]
  pub cache: CacheArgs,
}

pub fn input_paths(args: &PreflightArgs) -> Vec<PathBuf> {
  match &args.command {
    PreflightCommand::Check(check) => check
      .body_file
      .iter()
      .chain(check.diff.iter())
      .filter(|path| path.as_path() != Path::new("-"))
      .cloned()
      .collect(),
    _ => Vec::new(),
  }
}

// ---------------------------------------------------------------------------------------------
// Cache model

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct FileTouch {
  pub path: String,
  /// Inclusive base-side line ranges. Empty means "touched, lines unknown".
  pub ranges: Vec<(u64, u64)>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Item {
  number: u64,
  /// `issue` or `pr`.
  kind: String,
  /// `open` or `closed`.
  state: String,
  #[serde(default)]
  merged: bool,
  title: String,
  #[serde(default)]
  body: String,
  #[serde(default)]
  author: String,
  #[serde(default)]
  url: String,
  #[serde(default)]
  updated_at: String,
  #[serde(default)]
  files_fetched: bool,
  #[serde(default)]
  files: Vec<FileTouch>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Snapshot {
  schema: String,
  repo: String,
  fetched_at: String,
  items: Vec<Item>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Lock {
  repo: String,
  pr_url: String,
  pr_number: u64,
  locked_at: String,
}

#[derive(Clone, Debug, PartialEq)]
struct RepoId {
  owner: String,
  name: String,
}

impl RepoId {
  fn parse(raw: &str) -> Result<Self> {
    let trimmed = raw
      .trim()
      .trim_start_matches("https://github.com/")
      .trim_start_matches("http://github.com/")
      .trim_start_matches("github.com/")
      .trim_end_matches('/')
      .trim_end_matches(".git");
    let mut parts = trimmed.split('/');
    let (owner, name) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let ok = |part: &str| {
      !part.is_empty()
        && part != "."
        && part != ".."
        && part
          .chars()
          .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !ok(owner) || !ok(name) {
      bail!("PREFLIGHT_REPO_INVALID: expected owner/repo or a github.com URL, got {raw:?}");
    }
    Ok(Self {
      owner: owner.to_ascii_lowercase(),
      name: name.to_ascii_lowercase(),
    })
  }
  fn slug(&self) -> String {
    format!("{}/{}", self.owner, self.name)
  }
}

fn parse_pr_url(raw: &str) -> Result<(RepoId, u64)> {
  let repo = RepoId::parse(raw)?;
  let number = raw
    .trim()
    .trim_end_matches('/')
    .rsplit_once("/pull/")
    .and_then(|(_, n)| n.split(['/', '#', '?']).next())
    .and_then(|n| n.parse::<u64>().ok())
    .with_context(|| {
      format!(
        "PREFLIGHT_PR_URL_INVALID: expected https://github.com/owner/repo/pull/N, got {raw:?}"
      )
    })?;
  Ok((repo, number))
}

fn cache_root(args: &CacheArgs) -> PathBuf {
  if let Some(dir) = &args.cache_dir {
    return dir.clone();
  }
  if let Some(dir) = std::env::var_os("LMPROBE_PREFLIGHT_DIR").filter(|v| !v.is_empty()) {
    return PathBuf::from(dir);
  }
  let base = std::env::var_os("XDG_CACHE_HOME")
    .filter(|v| !v.is_empty())
    .map(PathBuf::from)
    .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
    .unwrap_or_else(|| PathBuf::from(".cache"));
  base.join("lmprobe").join("pr-preflight")
}

fn repo_dir(root: &Path, repo: &RepoId) -> PathBuf {
  root.join(&repo.owner).join(&repo.name)
}

fn write_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
  if let Some(parent) = path.parent() {
    fs::create_dir_all(parent)?;
  }
  let tmp = path.with_extension(format!("tmp{}", std::process::id()));
  fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
  fs::rename(&tmp, path).with_context(|| format!("write {}", path.display()))
}

fn load_snapshot(dir: &Path) -> Option<Snapshot> {
  let snapshot: Snapshot =
    serde_json::from_slice(&fs::read(dir.join("snapshot.json")).ok()?).ok()?;
  (snapshot.schema == CACHE_SCHEMA).then_some(snapshot)
}

fn load_lock(dir: &Path) -> Option<Lock> {
  serde_json::from_slice(&fs::read(dir.join("lock.json")).ok()?).ok()
}

fn now() -> String {
  chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn age_hours(timestamp: &str) -> Option<i64> {
  let then = chrono::DateTime::parse_from_rfc3339(timestamp).ok()?;
  Some((chrono::Utc::now() - then.with_timezone(&chrono::Utc)).num_hours())
}

fn envelope(name: &str, status: &str, warnings: &[Diagnostic], mut body: Value) -> Value {
  let object = body.as_object_mut().expect("object body");
  object.insert("schema".into(), json!(format!("lmprobe.{name}.v1")));
  object.insert("exit_status".into(), json!(status));
  object.insert("warnings".into(), json!(warnings));
  body
}

// ---------------------------------------------------------------------------------------------
// Diff parsing

fn parse_hunk_header(line: &str) -> Option<(u64, u64, u64)> {
  // "@@ -start[,count] +start[,count] @@" -> (old start, old count, new count)
  let rest = line.strip_prefix("@@ -")?;
  let (old, rest) = rest.split_once(" +")?;
  let (new, _) = rest.split_once(" @@")?;
  let pair = |text: &str| -> Option<(u64, u64)> {
    match text.split_once(',') {
      Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
      None => Some((text.parse().ok()?, 1)),
    }
  };
  let (old_start, old_count) = pair(old)?;
  let (_, new_count) = pair(new)?;
  Some((old_start, old_count, new_count))
}

fn base_range(start: u64, count: u64) -> (u64, u64) {
  if count == 0 {
    // Pure insertion after `start`: anchor it between its two neighbours.
    (start, start + 1)
  } else {
    (start, start + count - 1)
  }
}

fn strip_diff_path(raw: &str) -> Option<String> {
  let path = raw.split('\t').next().unwrap_or(raw).trim();
  if path == "/dev/null" {
    return None;
  }
  let path = path
    .strip_prefix("a/")
    .or_else(|| path.strip_prefix("b/"))
    .unwrap_or(path);
  Some(path.to_string())
}

/// Parse a unified diff (or a bare GitHub `patch` when `default_path` is given) into base-side
/// touches. Hunk bodies are skipped by line count so content lines that look like headers are safe.
pub(crate) fn parse_unified_diff(text: &str, default_path: Option<&str>) -> Vec<FileTouch> {
  let mut touches: Vec<FileTouch> = Vec::new();
  let mut old_path: Option<String> = None;
  let mut current: Option<String> = default_path.map(str::to_string);
  let (mut old_left, mut new_left) = (0u64, 0u64);
  for line in text.lines() {
    if old_left > 0 || new_left > 0 {
      match line.as_bytes().first() {
        Some(b'-') => old_left = old_left.saturating_sub(1),
        Some(b'+') => new_left = new_left.saturating_sub(1),
        Some(b'\\') => {}
        _ => {
          old_left = old_left.saturating_sub(1);
          new_left = new_left.saturating_sub(1);
        }
      }
      continue;
    }
    if let Some(rest) = line.strip_prefix("--- ") {
      old_path = strip_diff_path(rest);
    } else if let Some(rest) = line.strip_prefix("+++ ") {
      current = old_path.take().or_else(|| strip_diff_path(rest));
    } else if let Some((start, old_count, new_count)) = parse_hunk_header(line) {
      old_left = old_count;
      new_left = new_count;
      let Some(path) = current.clone() else {
        continue;
      };
      let range = base_range(start, old_count);
      match touches.iter_mut().find(|touch| touch.path == path) {
        Some(touch) => touch.ranges.push(range),
        None => touches.push(FileTouch {
          path,
          ranges: vec![range],
        }),
      }
    }
  }
  touches
}

fn parse_path_spec(spec: &str) -> Result<FileTouch> {
  let bad = || format!("PREFLIGHT_PATH_INVALID: expected PATH or PATH:START-END, got {spec:?}");
  if let Some((path, lines)) = spec.rsplit_once(':') {
    if let Some((start, end)) = lines.split_once('-') {
      if let (Ok(start), Ok(end)) = (start.parse::<u64>(), end.parse::<u64>()) {
        if path.is_empty() || end < start {
          bail!(bad());
        }
        return Ok(FileTouch {
          path: path.to_string(),
          ranges: vec![(start, end)],
        });
      }
    } else if let Ok(line) = lines.parse::<u64>() {
      if path.is_empty() {
        bail!(bad());
      }
      return Ok(FileTouch {
        path: path.to_string(),
        ranges: vec![(line, line)],
      });
    }
  }
  if spec.is_empty() {
    bail!(bad());
  }
  Ok(FileTouch {
    path: spec.to_string(),
    ranges: Vec::new(),
  })
}

/// Paths shared by both sides, with the cached side's ranges that overlap the proposed ones.
fn overlap(proposed: &[FileTouch], cached: &[FileTouch]) -> Vec<(String, Vec<(u64, u64)>)> {
  let mut shared = Vec::new();
  for mine in proposed {
    for theirs in cached.iter().filter(|theirs| theirs.path == mine.path) {
      let hits: Vec<(u64, u64)> = theirs
        .ranges
        .iter()
        .filter(|(start, end)| mine.ranges.iter().any(|(s, e)| s <= end && start <= e))
        .copied()
        .collect();
      shared.push((mine.path.clone(), hits));
    }
  }
  shared
}

// ---------------------------------------------------------------------------------------------
// Lexical similarity (the cheap stand-in for the deferred semantic tier)

const STOPWORDS: &[&str] = &[
  "the", "and", "for", "with", "that", "this", "from", "into", "when", "are", "was", "not", "but",
  "can", "has", "have", "does", "should", "would", "will", "its", "fix", "fixes", "fixed", "bug",
  "issue", "add", "adds", "use", "using", "after", "before", "then", "than", "also", "you", "all",
];

fn tokens(text: &str) -> Vec<String> {
  text
    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
    .map(str::to_lowercase)
    .filter(|token| {
      token.chars().count() >= 3
        && !token.chars().all(|c| c.is_ascii_digit())
        && !STOPWORDS.contains(&token.as_str())
    })
    .collect()
}

fn term_counts(title: &str, body: &str) -> HashMap<String, f64> {
  let mut counts = HashMap::new();
  for token in tokens(title) {
    *counts.entry(token).or_insert(0.0) += 3.0;
  }
  for token in tokens(body).into_iter().take(400) {
    *counts.entry(token).or_insert(0.0) += 1.0;
  }
  counts
}

/// TF-IDF cosine similarity of one query against a small corpus.
pub(crate) struct LexicalIndex {
  docs: Vec<HashMap<String, f64>>,
  idf: HashMap<String, f64>,
}

impl LexicalIndex {
  pub(crate) fn new(texts: &[(&str, &str)]) -> Self {
    let raw: Vec<HashMap<String, f64>> = texts.iter().map(|(t, b)| term_counts(t, b)).collect();
    let mut df: HashMap<String, f64> = HashMap::new();
    for doc in &raw {
      for term in doc.keys() {
        *df.entry(term.clone()).or_insert(0.0) += 1.0;
      }
    }
    let total = raw.len() as f64;
    let idf: HashMap<String, f64> = df
      .into_iter()
      .map(|(term, count)| (term, ((total + 1.0) / (count + 1.0)).ln() + 1.0))
      .collect();
    let mut index = Self {
      docs: Vec::new(),
      idf,
    };
    index.docs = raw.into_iter().map(|doc| index.weigh(doc)).collect();
    index
  }

  fn weigh(&self, counts: HashMap<String, f64>) -> HashMap<String, f64> {
    let unseen = ((self.docs.len().max(1) as f64) + 1.0).ln() + 1.0;
    let mut vector: HashMap<String, f64> = counts
      .into_iter()
      .map(|(term, count)| {
        let idf = self.idf.get(&term).copied().unwrap_or(unseen);
        (term, (1.0 + count.ln()) * idf)
      })
      .collect();
    let norm = vector.values().map(|w| w * w).sum::<f64>().sqrt();
    if norm > 0.0 {
      vector.values_mut().for_each(|w| *w /= norm);
    }
    vector
  }

  pub(crate) fn scores(&self, title: &str, body: &str) -> Vec<f64> {
    let query = self.weigh(term_counts(title, body));
    self
      .docs
      .iter()
      .map(|doc| {
        query
          .iter()
          .filter_map(|(term, weight)| doc.get(term).map(|other| weight * other))
          .sum()
      })
      .collect()
  }
}

/// Issue numbers a text refers to: `#12`, `GH-12`, `/issues/12`.
fn issue_refs(text: &str) -> BTreeSet<u64> {
  let mut refs = BTreeSet::new();
  let bytes = text.as_bytes();
  let digits_at = |from: usize| -> Option<u64> {
    let end = bytes[from..]
      .iter()
      .position(|b| !b.is_ascii_digit())
      .map_or(bytes.len(), |n| from + n);
    text.get(from..end)?.parse().ok()
  };
  for (index, byte) in bytes.iter().enumerate() {
    if *byte == b'#' && (index == 0 || !bytes[index - 1].is_ascii_alphanumeric()) {
      refs.extend(digits_at(index + 1));
    }
  }
  for marker in ["/issues/", "GH-", "gh-"] {
    for (index, _) in text.match_indices(marker) {
      refs.extend(digits_at(index + marker.len()));
    }
  }
  refs
}

/// The deferred semantic tier. A backend re-scores the lexical shortlist; `None` means "no
/// opinion" and the lexical score stands. Implementations must stay local (no paid APIs).
pub(crate) trait SemanticRanker {
  fn name(&self) -> &'static str;
  /// One similarity in 0..=1 per candidate text, or `None` when the backend is unavailable.
  fn rerank(&self, query: &str, candidates: &[String]) -> Option<Vec<f64>>;
}

struct NoSemantic;
impl SemanticRanker for NoSemantic {
  fn name(&self) -> &'static str {
    "off"
  }
  fn rerank(&self, _query: &str, _candidates: &[String]) -> Option<Vec<f64>> {
    None
  }
}

fn semantic_ranker(backend: SemanticBackend) -> Box<dyn SemanticRanker> {
  match backend {
    SemanticBackend::Off => Box::new(NoSemantic),
  }
}

// ---------------------------------------------------------------------------------------------
// GitHub access (sync only)

struct Gh {
  program: OsString,
  requests: usize,
}

impl Gh {
  fn new() -> Self {
    Self {
      program: std::env::var_os("LMPROBE_GH").unwrap_or_else(|| OsString::from("gh")),
      requests: 0,
    }
  }
  fn api(&mut self, path: &str) -> std::result::Result<Value, Diagnostic> {
    self.requests += 1;
    let output = Command::new(&self.program)
      .arg("api")
      .arg(path)
      .output()
      .map_err(|error| {
        Diagnostic::new("GITHUB_CLI_FAILED", "failed to execute GitHub CLI").with_hint(format!(
          "install `gh`, authenticate it, or set LMPROBE_GH; {error}"
        ))
      })?;
    if !output.status.success() {
      let stderr = String::from_utf8_lossy(&output.stderr);
      let hint: String = stderr.trim().chars().take(240).collect();
      return Err(
        Diagnostic::new("GITHUB_CLI_FAILED", format!("gh api {path} failed")).with_hint(hint),
      );
    }
    serde_json::from_slice(&output.stdout).map_err(|error| {
      Diagnostic::new("GITHUB_CLI_JSON", "GitHub CLI output was not valid JSON")
        .with_hint(error.to_string())
    })
  }
}

fn text_field(value: &Value, key: &str) -> String {
  value[key].as_str().unwrap_or("").to_string()
}

fn item_from(value: &Value, kind: &str) -> Option<Item> {
  Some(Item {
    number: value["number"].as_u64()?,
    kind: kind.to_string(),
    state: text_field(value, "state"),
    merged: value["merged_at"].is_string(),
    title: text_field(value, "title"),
    body: text_field(value, "body").chars().take(BODY_LIMIT).collect(),
    author: text_field(&value["user"], "login"),
    url: text_field(value, "html_url"),
    updated_at: text_field(value, "updated_at"),
    files_fetched: false,
    files: Vec::new(),
  })
}

fn files_from(listing: &Value) -> Vec<FileTouch> {
  let mut touches: Vec<FileTouch> = Vec::new();
  for file in listing.as_array().into_iter().flatten() {
    let path = file["previous_filename"]
      .as_str()
      .or_else(|| file["filename"].as_str())
      .unwrap_or("");
    if path.is_empty() {
      continue;
    }
    let ranges = file["patch"]
      .as_str()
      .map(|patch| parse_unified_diff(patch, Some(path)))
      .and_then(|mut parsed| parsed.pop())
      .map(|touch| touch.ranges)
      .unwrap_or_default();
    touches.push(FileTouch {
      path: path.to_string(),
      ranges,
    });
  }
  touches
}

fn sync(args: &SyncArgs) -> Result<Value> {
  let repo = RepoId::parse(&args.repo)?;
  let dir = repo_dir(&cache_root(&args.cache), &repo);
  let previous = load_snapshot(&dir);
  let known: HashMap<u64, &Item> = previous
    .iter()
    .flat_map(|snapshot| snapshot.items.iter())
    .map(|item| (item.number, item))
    .collect();
  let mut gh = Gh::new();
  let mut warnings: Vec<Diagnostic> = Vec::new();
  let base = format!("repos/{}/{}", repo.owner, repo.name);
  let list = "per_page=100&sort=updated&direction=desc";

  let mut pages = Vec::new();
  for path in [
    format!("{base}/issues?state=open&{list}"),
    format!("{base}/pulls?state=open&{list}"),
    format!("{base}/pulls?state=closed&{list}"),
  ] {
    match gh.api(&path) {
      Ok(Value::Array(rows)) => pages.push(rows),
      Ok(_) => {
        warnings.push(Diagnostic::new(
          "GITHUB_CLI_JSON",
          format!("gh api {path} did not return a list"),
        ));
        break;
      }
      Err(diagnostic) => {
        warnings.push(diagnostic);
        break;
      }
    }
  }
  if pages.len() < 3 {
    // Keep the previous snapshot: a partial one would hide duplicates.
    return Ok(envelope(
      "pr_preflight_sync",
      "error",
      &warnings,
      json!({"repo": repo.slug(), "requests": gh.requests, "cache_updated": false}),
    ));
  }
  let truncated: Vec<bool> = pages.iter().map(|rows| rows.len() >= PAGE).collect();
  let issues: Vec<Item> = pages[0]
    .iter()
    .filter(|row| row.get("pull_request").is_none())
    .filter_map(|row| item_from(row, "issue"))
    .collect();
  let mut open_prs: Vec<Item> = pages[1].iter().filter_map(|r| item_from(r, "pr")).collect();
  let mut closed_prs: Vec<Item> = pages[2].iter().filter_map(|r| item_from(r, "pr")).collect();

  let (mut fetched, mut reused, mut failed) = (0usize, 0usize, 0usize);
  let budgets = [
    (&mut open_prs, args.max_pr_files),
    (&mut closed_prs, args.closed_pr_files),
  ];
  for (prs, budget) in budgets {
    for pr in prs.iter_mut().take(budget) {
      let cached = known.get(&pr.number).filter(|old| {
        old.files_fetched && (old.updated_at == pr.updated_at || old.state == "closed")
      });
      if let Some(old) = cached {
        pr.files = old.files.clone();
        pr.files_fetched = true;
        reused += 1;
        continue;
      }
      match gh.api(&format!("{base}/pulls/{}/files?per_page=100", pr.number)) {
        Ok(listing) => {
          pr.files = files_from(&listing);
          pr.files_fetched = true;
          fetched += 1;
        }
        Err(_) => failed += 1,
      }
    }
  }
  if failed > 0 {
    warnings.push(
      Diagnostic::new(
        "PREFLIGHT_FILES_INCOMPLETE",
        format!("changed files could not be fetched for {failed} pull request(s)"),
      )
      .with_hint("those PRs are compared by title and body only; run sync again"),
    );
  }

  // One-sweep lock: released as soon as its PR is seen closed or merged.
  let mut lock_state = json!({"state": "none"});
  if let Some(lock) = load_lock(&dir) {
    let resolved = if closed_prs.iter().any(|pr| pr.number == lock.pr_number) {
      true
    } else if open_prs.iter().any(|pr| pr.number == lock.pr_number) {
      false
    } else {
      match gh.api(&format!("{base}/pulls/{}", lock.pr_number)) {
        Ok(pr) => pr["state"].as_str() == Some("closed"),
        Err(diagnostic) => {
          warnings.push(diagnostic);
          false
        }
      }
    };
    if resolved {
      fs::remove_file(dir.join("lock.json"))?;
      lock_state = json!({"state": "released", "pr_url": lock.pr_url});
    } else {
      lock_state = json!({"state": "held", "pr_url": lock.pr_url, "locked_at": lock.locked_at});
    }
  }

  let counts = json!({
    "open_issues": issues.len(),
    "open_prs": open_prs.len(),
    "closed_prs": closed_prs.len(),
    "pr_files_fetched": fetched,
    "pr_files_reused": reused,
    "pr_files_failed": failed,
  });
  let snapshot = Snapshot {
    schema: CACHE_SCHEMA.to_string(),
    repo: repo.slug(),
    fetched_at: now(),
    items: issues
      .into_iter()
      .chain(open_prs)
      .chain(closed_prs)
      .collect(),
  };
  write_atomic(&dir.join("snapshot.json"), &snapshot)?;
  Ok(envelope(
    "pr_preflight_sync",
    "matched",
    &warnings,
    json!({
      "repo": repo.slug(),
      "cache_updated": true,
      "cache_path": dir.join("snapshot.json"),
      "fetched_at": snapshot.fetched_at,
      "requests": gh.requests,
      "counts": counts,
      // A full page means older items exist beyond the fetched window.
      "window_full": {"open_issues": truncated[0], "open_prs": truncated[1], "closed_prs": truncated[2]},
      "lock": lock_state,
    }),
  ))
}

// ---------------------------------------------------------------------------------------------
// check

fn read_input(path: &Path) -> Result<String> {
  if path == Path::new("-") {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    Ok(text)
  } else {
    fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
  }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
  Info,
  Potential,
  Duplicate,
}

fn check(args: &CheckArgs) -> Result<Value> {
  if !(0.0..=1.0).contains(&args.threshold) {
    bail!("PREFLIGHT_THRESHOLD_INVALID: --threshold must be between 0 and 1");
  }
  if args.body_file.as_deref() == Some(Path::new("-"))
    && args.diff.as_deref() == Some(Path::new("-"))
  {
    bail!("PREFLIGHT_STDIN_CONFLICT: only one of --body-file and --diff can read stdin");
  }
  let repo = RepoId::parse(&args.repo)?;
  let dir = repo_dir(&cache_root(&args.cache), &repo);
  let ranker = semantic_ranker(args.semantic);
  let semantic = json!({"backend": ranker.name(), "status": "deferred"});
  let mut warnings: Vec<Diagnostic> = Vec::new();

  if let Some(lock) = load_lock(&dir) {
    return Ok(envelope(
      "pr_preflight_check",
      "matched",
      &warnings,
      json!({
        "repo": repo.slug(), "verdict": "locked", "action": "wait", "lock": lock,
        "candidates": [], "candidates_total": 0, "semantic": semantic,
      }),
    ));
  }
  let Some(snapshot) = load_snapshot(&dir) else {
    warnings.push(
      Diagnostic::new(
        "PREFLIGHT_CACHE_MISSING",
        "no cached snapshot for this repository",
      )
      .with_hint(format!(
        "run `lmprobe pr-preflight sync {}` first",
        repo.slug()
      )),
    );
    return Ok(envelope(
      "pr_preflight_check",
      "error",
      &warnings,
      json!({
        "repo": repo.slug(), "verdict": "unknown", "action": "sync", "lock": null,
        "candidates": [], "candidates_total": 0, "semantic": semantic,
      }),
    ));
  };
  let age = age_hours(&snapshot.fetched_at);
  if age.is_none_or(|hours| hours > args.max_age_hours) {
    warnings.push(
      Diagnostic::new(
        "PREFLIGHT_CACHE_STALE",
        "cached snapshot is older than --max-age-hours",
      )
      .with_hint(format!("run `lmprobe pr-preflight sync {}`", repo.slug())),
    );
  }

  let title = args.title.clone().unwrap_or_default();
  let body = args
    .body_file
    .as_deref()
    .map(read_input)
    .transpose()?
    .unwrap_or_default();
  let mut proposed: Vec<FileTouch> = match &args.diff {
    Some(path) => parse_unified_diff(&read_input(path)?, None),
    None => Vec::new(),
  };
  for spec in &args.paths {
    proposed.push(parse_path_spec(spec)?);
  }
  if title.is_empty() && body.is_empty() && proposed.is_empty() && args.issues.is_empty() {
    bail!(
      "PREFLIGHT_INPUT_MISSING: give at least one of --title, --body-file, --diff, --path, --issue"
    );
  }
  let own_issues: HashSet<u64> = args.issues.iter().copied().collect();
  let mut wanted: BTreeSet<u64> = issue_refs(&format!("{title}\n{body}"));
  wanted.extend(own_issues.iter().copied());

  let texts: Vec<(&str, &str)> = snapshot
    .items
    .iter()
    .map(|item| (item.title.as_str(), item.body.as_str()))
    .collect();
  let lexical = LexicalIndex::new(&texts).scores(&title, &body);
  // Deferred tier: a backend may raise (never lower) the score of the lexical shortlist.
  let rescored = ranker.rerank(
    &format!("{title}\n{body}"),
    &texts
      .iter()
      .map(|(t, b)| format!("{t}\n{b}"))
      .collect::<Vec<_>>(),
  );

  let mut candidates: Vec<(Level, f64, Value)> = Vec::new();
  let (mut structural, mut similar, mut historical) = (0usize, 0usize, 0usize);
  for (index, item) in snapshot.items.iter().enumerate() {
    let is_pr = item.kind == "pr";
    let open = item.state == "open";
    if !is_pr && own_issues.contains(&item.number) {
      continue;
    }
    let mut score = lexical[index];
    if let Some(extra) = rescored.as_ref().and_then(|scores| scores.get(index)) {
      score = score.max(*extra);
    }
    let shared = if is_pr {
      overlap(&proposed, &item.files)
    } else {
      Vec::new()
    };
    let line_overlap = shared.iter().any(|(_, ranges)| !ranges.is_empty());
    let same_file = !shared.is_empty();
    let linked: Vec<u64> = if is_pr {
      issue_refs(&format!("{}\n{}", item.title, item.body))
        .intersection(&wanted)
        .copied()
        .collect()
    } else {
      Vec::new()
    };

    let mut signals: Vec<&str> = Vec::new();
    if line_overlap {
      signals.push("line_overlap");
    } else if same_file {
      signals.push("same_file");
    }
    if !linked.is_empty() {
      signals.push("linked_issue");
    }
    if score >= args.threshold {
      signals.push("similar_text");
    }
    let strong = line_overlap || !linked.is_empty();
    let level = if is_pr && open && strong {
      Level::Duplicate
    } else if strong || score >= args.threshold || (same_file && score >= args.threshold / 2.0) {
      Level::Potential
    } else if same_file || score >= args.threshold / 2.0 {
      Level::Info
    } else {
      continue;
    };
    let tier = if is_pr && !open {
      signals.push(if item.merged {
        "already_merged"
      } else {
        "closed_unmerged"
      });
      historical += usize::from(level >= Level::Potential);
      "historical"
    } else if strong || same_file {
      structural += usize::from(level >= Level::Potential);
      "structural"
    } else {
      similar += usize::from(level >= Level::Potential);
      "similarity"
    };
    let overlaps: Vec<Value> = shared
      .iter()
      .map(|(path, ranges)| json!({"path": path, "ranges": ranges}))
      .collect();
    candidates.push((
      level,
      score,
      json!({
        "number": item.number,
        "kind": item.kind,
        "state": item.state,
        "merged": item.merged,
        "title": item.title,
        "url": item.url,
        "author": item.author,
        "tier": tier,
        "level": match level {
          Level::Duplicate => "duplicate",
          Level::Potential => "potential_duplicate",
          Level::Info => "info",
        },
        "signals": signals,
        "score": (score * 1000.0).round() / 1000.0,
        "linked_issues": linked,
        "overlaps": overlaps,
      }),
    ));
  }
  candidates.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
  let worst = candidates.first().map(|candidate| candidate.0);
  let (verdict, action, status) = match worst {
    Some(Level::Duplicate) => ("duplicate", "abort", "matched"),
    Some(Level::Potential) => ("potential_duplicate", "review", "matched"),
    _ => ("clear", "proceed", "no_match"),
  };
  let total = candidates.len();
  let shown: Vec<Value> = candidates.into_iter().take(args.top).map(|c| c.2).collect();
  Ok(envelope(
    "pr_preflight_check",
    status,
    &warnings,
    json!({
      "repo": repo.slug(),
      "verdict": verdict,
      "action": action,
      "lock": null,
      "cache": {"fetched_at": snapshot.fetched_at, "age_hours": age, "items": snapshot.items.len()},
      "proposed": {"files": proposed, "issues": wanted},
      "threshold": args.threshold,
      "semantic": semantic,
      "flagged": {"structural": structural, "similarity": similar, "historical": historical},
      "candidates_total": total,
      "candidates": shown,
    }),
  ))
}

// ---------------------------------------------------------------------------------------------
// lock / unlock / status

fn lock(args: &LockArgs) -> Result<Value> {
  let repo = RepoId::parse(&args.repo)?;
  let (pr_repo, pr_number) = parse_pr_url(&args.pr)?;
  if pr_repo != repo {
    bail!(
      "PREFLIGHT_PR_URL_INVALID: {} is not a pull request of {}",
      args.pr,
      repo.slug()
    );
  }
  let dir = repo_dir(&cache_root(&args.cache), &repo);
  if let Some(held) = load_lock(&dir) {
    if held.pr_number != pr_number {
      bail!(
        "PREFLIGHT_ALREADY_LOCKED: {} is locked by {}; unlock it or wait for sync to release it",
        repo.slug(),
        held.pr_url
      );
    }
  }
  let lock = Lock {
    repo: repo.slug(),
    pr_url: format!("https://github.com/{}/pull/{pr_number}", repo.slug()),
    pr_number,
    locked_at: now(),
  };
  write_atomic(&dir.join("lock.json"), &lock)?;
  Ok(envelope(
    "pr_preflight_lock",
    "matched",
    &[],
    json!({"repo": repo.slug(), "locked": true, "lock": lock}),
  ))
}

fn unlock(args: &RepoArgs) -> Result<Value> {
  let repo = RepoId::parse(&args.repo)?;
  let path = repo_dir(&cache_root(&args.cache), &repo).join("lock.json");
  let released = path.exists();
  if released {
    fs::remove_file(&path)?;
  }
  Ok(envelope(
    "pr_preflight_lock",
    if released { "matched" } else { "no_match" },
    &[],
    json!({"repo": repo.slug(), "locked": false, "released": released}),
  ))
}

fn status_row(repo: &RepoId, dir: &Path) -> Value {
  let snapshot = load_snapshot(dir);
  let count = |kind: &str, state: &str| {
    snapshot.as_ref().map(|snapshot| {
      snapshot
        .items
        .iter()
        .filter(|item| item.kind == kind && item.state == state)
        .count()
    })
  };
  json!({
    "repo": repo.slug(),
    "cached": snapshot.is_some(),
    "fetched_at": snapshot.as_ref().map(|s| s.fetched_at.clone()),
    "age_hours": snapshot.as_ref().and_then(|s| age_hours(&s.fetched_at)),
    "open_issues": count("issue", "open"),
    "open_prs": count("pr", "open"),
    "closed_prs": count("pr", "closed"),
    "locked": load_lock(dir).is_some(),
    "lock": load_lock(dir),
  })
}

fn status(args: &StatusArgs) -> Result<Value> {
  let root = cache_root(&args.cache);
  let mut rows = Vec::new();
  if let Some(raw) = &args.repo {
    let repo = RepoId::parse(raw)?;
    rows.push(status_row(&repo, &repo_dir(&root, &repo)));
  } else {
    let subdirs = |dir: &Path| -> Vec<(String, PathBuf)> {
      let mut found: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| {
          (
            entry.file_name().to_string_lossy().into_owned(),
            entry.path(),
          )
        })
        .collect();
      found.sort();
      found
    };
    for (owner, owner_dir) in subdirs(&root) {
      for (name, dir) in subdirs(&owner_dir) {
        rows.push(status_row(
          &RepoId {
            owner: owner.clone(),
            name,
          },
          &dir,
        ));
      }
    }
  }
  let any = rows
    .iter()
    .any(|row| row["cached"] == true || row["locked"] == true);
  Ok(envelope(
    "pr_preflight_status",
    if any { "matched" } else { "no_match" },
    &[],
    json!({"cache_root": root, "rows": rows}),
  ))
}

pub fn run(args: &PreflightArgs) -> Result<Value> {
  match &args.command {
    PreflightCommand::Sync(args) => sync(args),
    PreflightCommand::Check(args) => check(args),
    PreflightCommand::Lock(args) => lock(args),
    PreflightCommand::Unlock(args) => unlock(args),
    PreflightCommand::Status(args) => status(args),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn unified_diff_yields_base_side_ranges_per_file() {
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -10,3 +10,4 @@ fn x()\n ctx\n-old\n+new\n+more\n ctx\n@@ -40 +41,0 @@\n-gone\ndiff --git a/new.txt b/new.txt\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n";
    let touches = parse_unified_diff(diff, None);
    assert_eq!(
      touches,
      vec![
        FileTouch {
          path: "src/a.rs".into(),
          ranges: vec![(10, 12), (40, 40)]
        },
        FileTouch {
          path: "new.txt".into(),
          ranges: vec![(0, 1)]
        },
      ]
    );
  }

  #[test]
  fn hunk_content_that_looks_like_a_header_is_not_a_header() {
    // A removed SQL comment line renders as "--- drop" inside the hunk body.
    let patch = "@@ -5,2 +5,1 @@\n keep\n--- drop\n";
    let touches = parse_unified_diff(patch, Some("q.sql"));
    assert_eq!(
      touches,
      vec![FileTouch {
        path: "q.sql".into(),
        ranges: vec![(5, 6)]
      }]
    );
  }

  #[test]
  fn overlap_separates_shared_lines_from_a_merely_shared_file() {
    let mine = vec![FileTouch {
      path: "a.rs".into(),
      ranges: vec![(10, 20)],
    }];
    let hit = vec![FileTouch {
      path: "a.rs".into(),
      ranges: vec![(1, 5), (20, 30)],
    }];
    let miss = vec![FileTouch {
      path: "a.rs".into(),
      ranges: vec![(21, 30)],
    }];
    assert_eq!(
      overlap(&mine, &hit),
      vec![("a.rs".to_string(), vec![(20, 30)])]
    );
    assert_eq!(overlap(&mine, &miss), vec![("a.rs".to_string(), vec![])]);
    assert!(overlap(
      &mine,
      &[FileTouch {
        path: "b.rs".into(),
        ranges: vec![(10, 20)]
      }]
    )
    .is_empty());
  }

  #[test]
  fn lexical_scores_rank_the_same_report_above_unrelated_ones() {
    let index = LexicalIndex::new(&[
      (
        "Parser panics on empty heredoc",
        "thread main panicked in heredoc lexer",
      ),
      ("Add dark mode to settings page", "users want a dark theme"),
      ("Update CI to node 22", ""),
    ]);
    let scores = index.scores("Panic in parser when heredoc is empty", "");
    assert!(scores[0] > 0.5, "{scores:?}");
    assert!(scores[1] < 0.1 && scores[2] < 0.1, "{scores:?}");
    assert!(index.scores("", "").iter().all(|score| *score == 0.0));
  }

  #[test]
  fn issue_refs_and_repo_and_path_parsing() {
    assert_eq!(
      issue_refs("Fixes #12, see https://github.com/o/r/issues/7 and GH-3; not abc#9"),
      BTreeSet::from([3, 7, 12])
    );
    assert_eq!(
      RepoId::parse("https://github.com/Owner/Repo.git")
        .unwrap()
        .slug(),
      "owner/repo"
    );
    assert!(RepoId::parse("../etc").is_err());
    assert!(RepoId::parse("owner").is_err());
    assert_eq!(
      parse_pr_url("https://github.com/o/r/pull/45/files")
        .unwrap()
        .1,
      45
    );
    assert_eq!(
      parse_path_spec("src/a.rs:3-9").unwrap().ranges,
      vec![(3, 9)]
    );
    assert!(parse_path_spec("src/a.rs").unwrap().ranges.is_empty());
    assert!(parse_path_spec("src/a.rs:9-3").is_err());
  }
}
