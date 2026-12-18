# lmprobe pr-preflight

Check a proposed pull request against cached issues and PRs for duplicates.

## Use cases

| Case | Invocation |
| --- | --- |
| Refresh, then check | `lmprobe pr-preflight sync owner/repo --json` |
| Gate a drafted change | `lmprobe pr-preflight check owner/repo --title 'Fix crash on empty input' --diff fix.patch --json` |

## Subcommands

| Subcommand | Purpose |
| --- | --- |
| [sync](pr-preflight-sync.md) | Fetch open issues, open PRs and recently closed PRs into the local cache (the only network step). |
| [check](pr-preflight-check.md) | Verdict for a proposed change: duplicate, potential_duplicate, clear, locked. |
| [lock](pr-preflight-lock.md) | One-sweep rule: lock the repository behind a submitted PR. |
| [unlock](pr-preflight-unlock.md) | Manual lock release. |
| [status](pr-preflight-status.md) | Cache age, counts and lock state. |

```text
lmprobe pr-preflight <COMMAND>
```

| Argument / option | Behavior |
| --- | --- |
| `-h, --help` | Print help |

## Implementation entry points

- [CLI arguments and logic](../../crates/lmprobe/src/preflight_command.rs); [dispatch: Commands::PrPreflight](../../crates/lmprobe/src/cli.rs).
- [lmcode overlay](../../crates/lmprobe/lmcode/overlay.toml) and `operations.json` publish `pr_preflight_*`.
- Design and remaining phases: [32_pr_preflight](../32_pr_preflight.md).

## Boundaries and enhancement notes

`--workspace` is refused (`PREFLIGHT_WORKSPACE_UNSUPPORTED`). Envelope schemas: `lmprobe.pr_preflight_{sync,check,lock,status}.v1`. The semantic tier is not built; see the design chapter before adding it.

## Verification

- [pr_preflight](../../crates/lmprobe/tests/pr_preflight.rs)

```bash
cargo test -p lmprobe --locked --bin lmprobe preflight
cargo test -p lmprobe --locked --test pr_preflight
```
