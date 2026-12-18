# lmprobe pr-preflight lock

Mark a repository as locked by a submitted PR; check reports locked until it resolves.

## Use cases

| Case | Invocation |
| --- | --- |
| Lock after submitting | `lmprobe pr-preflight lock owner/repo --pr https://github.com/owner/repo/pull/123 --json` |

## Inputs and options

```text
lmprobe pr-preflight lock [OPTIONS] --pr <PR> <REPO>
```

| Argument / option | Behavior |
| --- | --- |
| `<REPO>` | `owner/repo` or a github.com URL. |
| `--pr <PR>` | URL of the submitted pull request; must belong to `<REPO>`. |
| `--cache-dir <DIR>` | Cache root, as for sync. |
| `-h, --help` | Print help |

Inherited flags are catalogued in [common.md](common.md); this command reads only the output flags (`--json`, `--format`, `--outfile`).

## Boundaries and enhancement notes

Writes `lock.json` next to the snapshot. A second lock for a different PR fails with `PREFLIGHT_ALREADY_LOCKED`. Published as a read operation on the lmcode host: it only touches lmprobe's own cache directory.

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
