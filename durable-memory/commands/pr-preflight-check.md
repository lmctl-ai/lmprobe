# lmprobe pr-preflight check

Compare a proposed change against the cache; makes no network calls.

## Use cases

| Case | Invocation |
| --- | --- |
| Diff plus title | `lmprobe pr-preflight check owner/repo --title 'Fix crash on empty input' --diff fix.patch --json` |
| Before any diff exists | `lmprobe pr-preflight check owner/repo --issue 42 --path src/lib.rs:10-30 --json` |
| Stricter text match | `lmprobe pr-preflight check owner/repo --title 'Fix crash' --body-file report.md --threshold 0.7 --top 10 --json` |

## Inputs and options

```text
lmprobe pr-preflight check [OPTIONS] <REPO>
```

| Argument / option | Behavior |
| --- | --- |
| `<REPO>` | `owner/repo` or a github.com URL. |
| `--title <TITLE>` | Title of the proposed PR or bug report. |
| `--body-file <FILE>` | Body text; `-` reads stdin. |
| `--diff <FILE>` | Unified diff of the change (`git diff` output); `-` reads stdin. Base-side hunk ranges are compared. |
| `--path <PATH[:START-END]>` | Repeatable touched location when no diff exists; without lines only `same_file` can match. |
| `--issue <NUMBER>` | Repeatable. The issue being fixed: dropped from candidates, and any PR referencing it gets `linked_issue`. |
| `--threshold <0-1>` | Lexical score that makes a candidate a potential duplicate. Default 0.5. |
| `--top <N>` | Candidates reported, strongest first. Default 5; `candidates_total` has the full count. |
| `--max-age-hours <N>` | Adds `PREFLIGHT_CACHE_STALE` when the snapshot is older. Default 24. |
| `--semantic <off>` | Semantic backend selector; only `off` exists (see the design chapter). |
| `--cache-dir <DIR>` | Cache root, as for sync. |
| `-h, --help` | Print help |

Inherited flags are catalogued in [common.md](common.md); this command reads only the output flags (`--json`, `--format`, `--outfile`).

## Boundaries and enhancement notes

Verdict/action: `duplicate`/`abort` (open PR overlaps the same base lines, or references the same issue), `potential_duplicate`/`review` (text score at or above the threshold, same file plus half the threshold, or any strong signal on a closed PR), `clear`/`proceed`, `locked`/`wait`, `unknown`/`sync` (no snapshot, status error). Exit status follows the usual contract: flagged or locked is matched (0), clear is no-match (1). With `--json` the object is under `payload.data` of `lmprobe.result.v1`. Candidate `tier` is `structural`, `similarity` or `historical`; `signals` lists `line_overlap`, `same_file`, `linked_issue`, `similar_text`, `already_merged`, `closed_unmerged`.

## Implementation entry points

- [CLI arguments and logic](../../crates/lmprobe/src/preflight_command.rs); [dispatch: Commands::PrPreflight](../../crates/lmprobe/src/cli.rs).
- [lmcode overlay](../../crates/lmprobe/lmcode/overlay.toml) and `operations.json` publish `pr_preflight_*`.
- Design and remaining phases: [32_pr_preflight](../32_pr_preflight.md).

## Verification

- [pr_preflight](../../crates/lmprobe/tests/pr_preflight.rs)

```bash
cargo test -p lmprobe --locked --bin lmprobe preflight
cargo test -p lmprobe --locked --test pr_preflight
```
