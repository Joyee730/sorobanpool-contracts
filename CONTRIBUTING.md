# Contributing
- Branches: `feat/…`, `fix/…`, `chore/…`. Conventional Commits. Squash merges.
- Every PR must build, pass fmt/clippy/tests, update docs, and reference an issue.
- User-visible changes add a line under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) (Keep a Changelog format).
- No `unwrap()`/`expect()` in contract code. Never commit secrets.
- Escrow, settlement, disputes and bond changes need two maintainer reviews.

## Pre-commit and CI checks

Run the full local check before pushing. It mirrors CI: fmt, clippy `-D warnings`, `typos` (`cargo install typos-cli --locked`), the markdown link check, and tests on the pinned toolchain from `rust-toolchain.toml`. It stops at the first failing step.

```bash
just check          # or: ./scripts/check.sh
```

A fuzz test failed? See **[docs/fuzzing.md](docs/fuzzing.md)** for how to replay its seed locally:

```bash
PROPTEST_RNG_SEED=<seed> FUZZ_CASES=<n> cargo test -p scenarios --test main <test_name>
```

Third-party GitHub Actions are pinned to commit SHAs with the version in a trailing comment; Dependabot updates both. Do not reference actions by tag or branch.

To automatically run these checks on every `git commit`, install the pre-commit hook:

```bash
./scripts/check.sh --install-hook
```

### CI caching

The `rust`, `bindings` and `coverage` jobs use `Swatinem/rust-cache`, which caches
`~/.cargo/registry`, `~/.cargo/git` and `target/`. The cache key is built from the
`Cargo.lock` hash, the toolchain version and the job's `shared-key`, so a dependency
bump produces a fresh entry and anything else restores the previous one.

- Only pushes to `main` save a cache; pull requests restore it read-only. This keeps
  PR branches from filling the quota with one-off entries.
- GitHub gives a repository 10 GB of Actions cache in total. Entries not used for
  7 days are removed, and the oldest entries are evicted once the limit is hit. Each
  job keeps one entry per `Cargo.lock`, and `rust-cache` drops the workspace's own
  crates before saving so entries stay small.
- Check current usage under *Actions → Caches*, or with `gh cache list`.
- A stale or corrupt cache can be deleted with `gh cache delete <key>`.

### Unused dependencies

The `unused-deps` job runs [`cargo machete`](https://github.com/bnjbvr/cargo-machete) and
fails on any dependency a crate declares but never uses (unused crates grow the wasm
and the audit surface). Run `cargo machete` locally to check. If it flags a dependency
that is really needed (for example one used only by a macro), allow-list it in that
crate's `Cargo.toml` and say why:

```toml
[package.metadata.cargo-machete]
# used by the `contractimpl` macro expansion, not named in source
ignored = ["some-crate"]
```

## Common Tasks (`justfile`)

A `justfile` is provided for common developer workflows. Run `just --list` to view available targets:

| Command | Action | Wrapped Command |
|---|---|---|
| `just lint` | Code style & clippy checks | `cargo fmt --all -- --check` && `cargo clippy --workspace --all-targets -- -D warnings` |
| `just build` | Build contracts & workspace | `cargo build --workspace` && `stellar contract build` |
| `just test` | Run all workspace tests | `cargo test --workspace` |
| `just bindings` | Regenerate TypeScript bindings | `scripts/bindings.sh` |
| `just artifacts` | Export errors & events JSON (also regenerates the table in `docs/errors.md`) | `python3 scripts/export_artifacts.py` |
| `just docs-check` | Fail if `docs/errors.md` / `docs/events.md` are out of date | `python3 scripts/export_artifacts.py --check` |
| `just cov` | Run test line coverage | `cargo llvm-cov --workspace --summary-only` |
| `cargo machete` | Fail on unused dependencies | (CI job `unused-deps`) |
| `just footprint` | Markdown report of ledger entries written per entry point | `scripts/storage_footprint.sh` |
| `just verify-deployment <network>` | Compare `deployments/<network>.json` wasm hashes with the chain | `python3 scripts/compare_wasm_hashes.py <network>` |
| `just script-tests` | Unit tests for the Python scripts | `python3 -m unittest discover -s scripts -p 'test_*.py'` |
| `just check` | Fast CI mirror (fmt, clippy, typos, links, test); fails fast | `scripts/check.sh` |
| `just check-full` | Full validation suite | `just lint test schema links bindings artifacts` |

## Reviewing storage and deployments

- **Storage footprint.** `scripts/storage_footprint.sh` runs the standard scenario and writes `target/storage-footprint.md`: per entry point, the metered read/write entry counts and the keys written. CI attaches it to each run (job summary and the `storage-footprint` artifact); diff it against `main` when a PR touches storage. Read *keys* are not exposed by the test host, only counts. A snapshot test (`crates/scenarios/tests/snapshots/group_buy_commit.md`) pins one entry point; regenerate with `UPDATE_SNAPSHOTS=1 cargo test -p scenarios footprint`.
- **Deployment files.** `scripts/validate_deployments.py` (run in CI) checks `deployments/<network>.json` against the schema, rejects one address assigned to two contracts, and requires `network` to match the file name.
- **Deployed code vs a build.** `scripts/compare_wasm_hashes.py <network> [--rpc-url URL] [--wasm-dir [DIR]]` fetches each contract's on-chain wasm hash over RPC and reports mismatches against the deployment file and, with `--wasm-dir`, against a local build (`scripts/build.sh` output). Run it on the tagged commit before announcing a deployment.

## Running a single scenario and inspecting its events

To run one specific test without executing the entire suite, pass a filter to `cargo test`:

```bash
# Run a single test by name (exact match)
cargo test -p scenarios --test main group_buy_commit

# Run all tests whose name contains "dispute"
cargo test -p scenarios --test main dispute
```

To see contract events printed to stdout, enable log capture and pass `--nocapture`:

```bash
cargo test -p scenarios --test main group_buy_commit -- --nocapture
```

Events are emitted via `soroban_sdk::log!` inside the test harness. The output appears inline after the test name when `--nocapture` is set.

To replay a fuzzing seed from CI and inspect its event trace:

```bash
PROPTEST_RNG_SEED=<seed> FUZZ_CASES=<n> cargo test -p scenarios --test main <test_name> -- --nocapture
```

See **[docs/fuzzing.md](docs/fuzzing.md)** for further details on fuzz replays.

## Adding a new contract function

See **[docs/adding-a-function.md](docs/adding-a-function.md)** for the full step-by-step checklist: implementation → tests → WASM build → TypeScript bindings → artifact export → docs → downstream notifications.

## Release Process

Release artifacts and checksums are automatically compiled and published by `.github/workflows/release.yml`:

1. Ensure all CI checks pass on `main` and the workspace version in `Cargo.toml` is up to date.
2. In `CHANGELOG.md`, move the `## [Unreleased]` entries under a new `## [X.Y.Z] - YYYY-MM-DD` heading (leave an empty `## [Unreleased]` above it). The release body is exactly that section, so the workflow fails on a tag with no matching or an empty section. Preview it with `python3 scripts/release_notes.py vX.Y.Z`.
3. Push a version tag matching `v*` (e.g. `v0.1.0`):
   ```bash
   git tag v0.1.0
   git push origin v0.1.0
   ```
4. The release workflow builds all contract WASMs via `scripts/build.sh`, exports `errors.json` and `events.json`, generates a comprehensive `SHA256SUMS` manifest, and creates a tagged GitHub Release whose notes are the matching `CHANGELOG.md` section.

To dry-run the workflow without publishing, trigger **release** manually from the Actions tab (`workflow_dispatch`) with a tag name. It extracts the notes, builds, and uploads the assets and `release-notes.md` as a `release-dry-run` artifact instead of creating a release.
