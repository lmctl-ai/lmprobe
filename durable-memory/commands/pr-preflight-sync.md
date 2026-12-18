# lmprobe pr-preflight sync

Fetch a repository's open issues, open PRs and recently closed PRs into the local cache.

## Use cases

| Case | Invocation |
| --- | --- |
| Refresh the cache | `lmprobe pr-preflight sync owner/repo --json` |
| Skip closed-PR file lists | `lmprobe pr-preflight sync owner/repo --closed-pr-files 0 --json` |

## Inputs and options

```text
lmprobe pr-preflight sync [OPTIONS] <REPO>
```

| Argument / option | Behavior |
| --- | --- |
| `<REPO>` | `owner/repo` or a github.com URL; lowercased for the cache key. |
| `--max-pr-files <N>` | Open PRs (newest first) whose changed files are fetched, one request each. Default 100. |
| `--closed-pr-files <N>` | Recently closed PRs whose changed files are fetched. Default 20. |
| `--cache-dir <DIR>` | Cache root; default `$LMPROBE_PREFLIGHT_DIR`, else `$XDG_CACHE_HOME/lmprobe/pr-preflight`. |
| `-h, --help` | Print help |

Inherited flags are catalogued in [common.md](common.md); this command reads only the output flags (`--json`, `--format`, `--outfile`).

## Boundaries and enhancement notes

The only subcommand that touches the network: three `gh api` list calls (`issues?state=open`, `pulls?state=open`, `pulls?state=closed`, each `per_page=100&sort=updated&direction=desc`, one page) plus `pulls/N/files` for PRs whose `updated_at` changed. Never the Search API. If a list call fails the previous snapshot is kept (`cache_updated: false`, status error). A failed file listing only adds `PREFLIGHT_FILES_INCOMPLETE`. `window_full` says a list filled its page, so older items exist outside the window. Releases `lock.json` when the locking PR is in the closed list (or `pulls/N` says closed). Set `LMPROBE_GH` to a wrapper in tests.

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
