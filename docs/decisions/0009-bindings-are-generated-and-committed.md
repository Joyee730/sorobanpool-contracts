# 0009 TypeScript bindings are generated and committed

**Context.** Contributors ask why `bindings/` holds generated TypeScript clients instead of producing them at install time or publishing them only to a registry. The frontend and backend consume typed clients for all seven contracts; a mismatch between the Rust ABI and the client types is a production bug, and the packages are also versioned with the workspace.

**Decision.** Generate the TypeScript bindings from the release WASM and commit them under `bindings/<contract>/`. Regeneration is a single script, and CI fails when the committed files are stale.

How to regenerate:

```bash
just bindings          # or: bash scripts/bindings.sh
```

The script runs `stellar contract bindings typescript` for each contract against `target/wasm32v1-none/release/<contract>.wasm`, then aligns package versions (`scripts/align_bindings_version.py`) and refreshes exported artifacts (`scripts/export_artifacts.py`). Review the diff and commit the result together with the Rust change — see [docs/adding-a-function.md](../adding-a-function.md).

CI check reference: the `bindings` job in [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) ("Bindings freshness check"). It builds the contracts, runs `scripts/check_bindings_version.py` (all packages share the `Cargo.toml` workspace version), then runs `scripts/bindings.sh` and fails if `git diff --exit-code bindings/` is dirty. `just check-full` runs the same steps locally.

**Alternatives.** Generate at `postinstall` in each consumer (drifts whenever the CLI or WASM changes, and breaks offline installs); publish only to npm (reviewers cannot see the ABI diff in the PR, and the version bump is a separate chore); keep bindings as a build artifact with no source of truth (two consumers can silently disagree).

**Pros.** Deterministic consumers (the client types in the PR are exactly what ships), ABI diffs visible in code review, one regeneration command, CI enforcement of freshness and version alignment, and path-based consumption without a registry publish.

**Cons.** Generated noise in the repository, contributors must remember to run the script (CI catches a miss late), and the packages are not independently versioned from the contracts.

**Consequences.** Any public function signature change must regenerate and commit `bindings/` in the same PR; the freshness check makes that non-optional. The committed files are large but reviewable. Consumers can depend on the packages by path (`file:../sorobanpool-contracts/bindings/<contract>`) or via the workspace version.

