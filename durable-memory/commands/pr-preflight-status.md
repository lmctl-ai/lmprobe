# lmprobe pr-preflight status

Show cache age, item counts and lock state for one or all cached repositories.

## Use cases

| Case | Invocation |
| --- | --- |
| One repository | `lmprobe pr-preflight status owner/repo --json` |
| Everything cached | `lmprobe pr-preflight status --json` |

## Inputs and options

```text
lmprobe pr-preflight status [OPTIONS] [REPO]
```

| Argument / option | Behavior |
| --- | --- |
| `[REPO]` | Optional; omit to list every repository under the cache root. |
| `--cache-dir <DIR>` | Cache root, as for sync. |
| `-h, --help` | Print help |

Inherited flags are catalogued in [common.md](common.md); this command reads only the output flags (`--json`, `--format`, `--outfile`).

## Boundaries and enhancement notes

Local only. `rows[]` carries `cached`, `fetched_at`, `age_hours`, counts, `locked` and `lock`.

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
