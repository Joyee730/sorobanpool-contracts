# Mainnet readiness checklist

What is done, what is left, and who owns the parts this repository cannot finish by itself. Status as of this testnet build across all three repos (contracts, backend, frontend).

## Contracts
- [x] Six contracts plus shared pricing/escrow logic; 62 tests, 600 cross-repo pricing vectors, a conservation property test, randomised sequence fuzzing.
- [x] ≥90% line coverage on `group_buy`, `disputes`, `supplier_bond`, enforced in CI.
- [x] Resource budget tests at a 200-member worst case (commit/settle/claim_refund <50%, push_refunds(25) <80% of an assumed limit).
- [ ] **External audit.** Not something this repository can do; needs a hired firm. `scripts/deploy.sh` already refuses a mainnet deploy without `MAINNET_CONFIRM=yes`, a clean tree, a release tag and an audit hash — the hash itself still needs to come from a real audit.
- [x] Budget test limits are the real testnet network config (not assumed): `txMaxInstructions`=400,000,000, `txMemoryLimit`=41,943,040 bytes, read live via RPC. Still: native execution under-reports Wasm cost, and mainnet config may differ from testnet's — re-confirm there before relying on this.
- [ ] Coverage-guided fuzzing (cargo-fuzz, needs nightly Rust) as a follow-up to the property-based fuzzing already in place.
- [x] Admin key: two-step handover implemented (`propose_admin`/`accept_admin`/`cancel_admin_proposal`) in config ready for multisig transfer before mainnet.
- [ ] `smart_wallet` (ADR 0006) is new code that holds user funds: include it in the audit scope.
- [x] Incident response runbook written and testnet dry-run completed: [`docs/runbooks/incident-response.md`](runbooks/incident-response.md). Covers pause scope selection, emergency upgrade (multisig required), parameter tuning, and what stays available to users during a pause.

## Backend
- [x] API, indexer, keeper jobs (close/fail/allocate/settle/push-refunds/dispute-timeout), ttl-extend, maintenance (offer expiry, sponsor-balance alert, deadline reminders, reconcile), notifier (SMS queue, quiet hours, retries).
- [x] Rate limiting, Prometheus metrics, generated OpenAPI, S3-compatible storage adapter, passkey sign-in, Sentry error reporting, CI run against real PostgreSQL 16.
- [ ] **Real naira anchor and withdrawals.** Only a mock exists (ADR 0005). Needs a licensed rail and a business decision on the provider.
- [x] **Live FX.** Two independent sources (`FX_SOURCES=er-api,coingecko`) and the `fx-refresh` job; publishing is blocked on >2% divergence; static rates are refused in production.
- [ ] A paid FX feed with an SLA alongside the free ones.
- [x] **KYC/KYB flow** (`/kyc/*`, supplier CAC and bank-name checks) through a provider port with a sandbox; PII sealed with AES-256-GCM; capped attestor (backend ADR 0006).
- [ ] **Real SMS/WhatsApp and KYC/KYB providers.** The ports exist (console SMS sender, sandbox verification). Needs provider contracts and an NDPA data-processing agreement.
- [ ] BullMQ (ADR 0002 chose an in-process scheduler for now) — run exactly one worker replica until this moves to a real queue, or multiple replicas will double-send keeper calls and notifications.
- [ ] OpenTelemetry, a pager integration (alerts are currently log lines), Testcontainers for Redis/MinIO.
- [ ] S3 adapter and Sentry delivery are tested against local fakes, not the real providers — confirm against the actual provider before relying on them in production.

## Frontend
- [x] Full PWA (trader/organizer, supplier, disputes, arbiter, admin), EN + Pidgin, live pool updates (SSE), passkey sign-in, offline support, accessibility (axe, EN/PCM/admin).
- [x] CI-enforced JS size budget on public pages (Lighthouse).
- [ ] **Pidgin copy review by a native speaker.** Written by this build, unreviewed.
- [x] **Passkey-controlled smart wallet** (contracts ADR 0006): onboarding creates a `smart_wallet` controlled by the user's passkey; no secret is stored in the browser.
- [ ] **Recovery when every passkey is lost** (guardian or social recovery); today a user adds a second passkey while they still have the first.
- [ ] Native-device testing — only Playwright's mobile emulation has run.
- [ ] Lighthouse performance/LCP thresholds are measured but not gated in CI (only JS size is); add once a stable CI runner baseline is established.

## Verifying a deployment against a repository tag

Before announcing a deployment, confirm that the on-chain WASM matches the tagged build.

**Steps:**

1. Check out the exact release tag:
   ```bash
   git checkout v<X.Y.Z>
   ```

2. Rebuild all contracts from source (the build script remaps paths for reproducibility):
   ```bash
   ./scripts/build.sh
   ```
   The script prints a `SHA-256` hash for each `.wasm` file under `target/wasm32v1-none/release/`.

3. Run the hash comparison script against the target network:
   ```bash
   python3 scripts/compare_wasm_hashes.py <network> --wasm-dir target/wasm32v1-none/release
   ```
   Replace `<network>` with `testnet` or `mainnet`. The script fetches each contract's on-chain WASM hash via RPC and reports any mismatch against the local build and against `deployments/<network>.json`.

4. Expected output when hashes match:
   ```
   config          ok
   registry        ok
   group_buy       ok
   disputes        ok
   supplier_bond   ok
   reputation      ok
   smart_wallet    ok
   All hashes match.
   ```
   Any `MISMATCH` line means the on-chain contract differs from the tagged source — do not proceed until the cause is identified.

5. Record the verified hashes in the audit handover document alongside the tag and the commit SHA (`git rev-parse HEAD`).

See `scripts/compare_wasm_hashes.py --help` for options such as `--rpc-url` (override the default RPC endpoint) and `just verify-deployment <network>` for the shorthand.

## Launch parameter sign-off

Launch parameters are set by the admin at deploy time. Two reviewers check the
live values against the parameter table in [`contracts/config/src/lib.rs`](../contracts/config/src/lib.rs)
(`Params` and the `caps` module) and the pricing rules in [`docs/pricing-math.md`](pricing-math.md).

- [ ] **Reviewer A** (owner: `____`): checks each value against `Params` and `caps`.
- [ ] **Reviewer B** (owner: `____`): checks the same values independently, not by copying A.
- [ ] **Admin** (owner: `____`): confirms the on-chain values match the signed record below.

Record of reviewed values. Fill it in before the deploy, one row per parameter:

| Parameter | Reviewed value | Cap | Reviewer A | Reviewer B | Date |
|---|---|---|---|---|---|

## Process
- [ ] Mainnet pilot plan and go/no-go criteria (brief milestone M7) — a product and business decision, not an engineering one.
- [ ] Legal/compliance review for handling Nigerian naira payments and KYC data.

This file should be updated as items move from the "left" lists to the "done" lists; it is not meant to be regenerated.
