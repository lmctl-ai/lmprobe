# lmprobe pr-preflight unlock

Remove a repository lock by hand.

## Use cases

| Case | Invocation |
| --- | --- |
| Manual release | `lmprobe pr-preflight unlock owner/repo --json` |

## Inputs and options

```text
lmprobe pr-preflight unlock [OPTIONS] <REPO>
```

| Argument / option | Behavior |
| --- | --- |
| `<REPO>` | `owner/repo` or a github.com URL. |
| `--cache-dir <DIR>` | Cache root, as for sync. |
| `-h, --help` | Print help |

Inherited flags are catalogued in [common.md](common.md); this command reads only the output flags (`--json`, `--format`, `--outfile`).

## Boundaries and enhancement notes

`released` is false (no-match) when no lock existed. Normally `sync` releases the lock itself.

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
