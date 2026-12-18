# 32 — PR pre-flight duplicate shield

Goal: before a PR is drafted for someone else's repository, decide locally whether it would
duplicate an open PR, an open issue, or a recently closed PR. Command reference:
[commands/pr-preflight.md](commands/pr-preflight.md). Code: `crates/lmprobe/src/preflight_command.rs`.

## Phases

| Phase | Content | State |
| --- | --- | --- |
| 1 | Cache sync over list endpoints, structural + lexical + historical checks, repo lock | built |
| 2 | Local embedding backend behind `SemanticRanker` (issue asks for similarity > 0.85) | not built |
| 3 | Local LLM judge over the top-5 shortlist | not built |
| 4 | Scheduled multi-repository sync (the "ETL cron") | not built; callers loop over `sync` |
| 5 | Parquet or SQLite store if JSON snapshots get slow | not needed at 300 items per repo |

Phases 2 to 4 are tracked in issue 1 of this repository.

## Data flow

`sync` is the only network step. Three `gh api` list calls per repository, one page of 100 each,
newest-updated first: open issues, open PRs, closed PRs. Then `pulls/N/files` for open PRs
(`--max-pr-files`, default 100) and the newest closed PRs (`--closed-pr-files`, default 20).
A PR whose `updated_at` is unchanged, or that was already closed with files cached, is not
refetched, so a repeat sync usually costs 3 core-limit requests. The Search API is never used.

Cache: `<root>/<owner>/<repo>/snapshot.json` (`lmprobe.pr_preflight_cache.v1`) and `lock.json`.
Root is `--cache-dir`, else `$LMPROBE_PREFLIGHT_DIR`, else `$XDG_CACHE_HOME/lmprobe/pr-preflight`.
Bodies are cut to 4000 characters. Writes are tmp-file plus rename. A failed list call leaves the
old snapshot in place, because a partial snapshot would hide duplicates.

## Check tiers

- **Structural** (open PRs). The proposed diff and each cached PR patch are reduced to base-side
  hunk ranges per path. Base-side ranges are used because both changes describe the same base
  branch; hunks keep their context lines, which gives a few lines of tolerance. Overlapping
  ranges give `line_overlap` and the verdict `duplicate`. A PR that references an issue the
  proposal also references (`#N`, `GH-N`, `/issues/N`, or `--issue N`) gives `linked_issue`, also
  `duplicate`. A shared path without shared lines is `same_file`: informational, or
  `potential_duplicate` when the text score reaches half the threshold.
- **Similarity** (open issues and PRs). TF-IDF cosine over title (weight 3) and body tokens of
  the cached items. This is the cheap stand-in for the semantic tier; its default threshold is
  0.5, not the 0.85 the issue quotes for embeddings, because lexical scores run lower. At or
  above the threshold: `potential_duplicate`. The issue being fixed must be passed as `--issue`
  or it will match itself.
- **Historical** (closed PRs). Same signals; the result is at most `potential_duplicate`, tagged
  `already_merged` or `closed_unmerged`, because base lines move after a merge.

## Semantic interface (deferred)

`SemanticRanker::rerank(query, candidates) -> Option<Vec<f64>>` in `preflight_command.rs`. `None`
means no opinion. A returned score can only raise a candidate's score (`max` with lexical), so a
backend cannot hide a lexical hit. `--semantic` selects the backend; only `off` exists and the
result reports `semantic: {backend: "off", status: "deferred"}`. A backend must run locally and
must not call a paid API. Add the enum value, the implementation, and tests with a stub ranker.

## Lock (one-sweep rule)

`lock <repo> --pr <url>` writes `lock.json`. While it exists `check` returns `locked`/`wait`
without scoring. `sync` stays allowed because it is how resolution is detected: when the PR
appears in the closed list (or `pulls/N` reports closed) the lock is deleted and the sync result
says `lock.state: released`. `unlock` is the manual override.

## Limits

- One page per list: items older than the newest 100 are invisible (`window_full` reports it).
- Closed issues are not fetched.
- GitHub omits `patch` for binary and very large files; those match by path only.
- Line overlap ignores how far the base has moved between the two PR heads.
- The verdict is evidence for a human or agent, not a guarantee of uniqueness.
