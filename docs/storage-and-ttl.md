# Storage and TTL

This document details the storage layout, key schemas, and TTL management policies across all seven Soroban contracts in SorobanPool.

- **Instance:** config pointers (`config` address), id counters, config parameters/admin/treasury, category allow-list (`categories()`, bounded at `MAX_CATEGORIES = 50` symbols).
- **Persistent:** pools, commitments, member pages (50 addresses per page), disputes and per-pool dispute lists, bonds, registry records, reputation stats, config flags (attestors, arbiters, categories, pause scopes).
- **Temporary:** none for money-related data.

### Config Category Storage Growth
The enumerable category allow-list (`categories()`) is stored in `config` instance storage as a `Vec<Symbol>`. To prevent unbounded state growth in instance storage, the list is strictly capped at `MAX_CATEGORIES = 50` unique entries. `set_category` maintains this enumerable collection without duplicates, only retaining active (allowed) categories, bounding the footprint to < 500 bytes.

Category symbols must comply with the Soroban `Symbol` character set: `a-zA-Z0-9_`, with a maximum length of `MAX_CATEGORY_SYMBOL_LEN = 32` characters. The Soroban host enforces this constraint; any symbol with an invalid character or empty string will trap before reaching contract logic.

Every read or write of a persistent entry extends its TTL (`sp_common::ttl`, threshold ~30 days, extend to ~60 days).

## High-Level Architecture & TTL Policies

- **Instance Storage:** Reserved for global contract configurations (e.g., config pointer, admin, treasury address, global parameters) and sequential ID counters (`NextId`).
- **Persistent Storage:** Used for core stateful entities (pools, commitments, member directory pages, bonds, reputation tallies, registry records, dispute records, and passkey public keys).
- **Temporary Storage:** Never used for financial or ledger state.

### TTL Extension Strategy

1. **Persistent Entries:**
   Every read or write to a persistent entry invokes `sp_common::ttl::extend_persistent` (or `extend_ttl` directly), maintaining a threshold of ~30 days (518,400 ledgers) and extending the entry to ~60 days (1,036,800 ledgers). In `smart_wallet`, passkey signers are extended on every authorization up to ~120 days.

| Constant | Value (Ledgers) | Time (at 5s/ledger) | Purpose |
|---|---|---|---|
| `TTL_THRESHOLD` | 518,400 | ~30 days | Extension is triggered when remaining entry TTL drops below this threshold |
| `TTL_EXTEND_TO` | 1,036,800 | ~60 days | Target TTL to extend the entry to when bumping |
2. **Instance and Code Storage:**
   **Instance and code TTL are never extended by inline contract calls.** In Soroban, extending instance storage also extends the contract's executable WASM code, which charges rent on the total contract bytecode. Extending this on standard user calls (e.g. `create_pool`) would cause severe, unnecessary transaction fees (measured up to ~159 XLM). Instead, an automated backend `ttl-extend` keeper job inspects contract instances, bytecode, active pools, open disputes, bonds, and active user accounts when remaining TTL drops below ~20 days and bumps them deliberately from the sponsor account.
3. **Archival & Finality:**
   Final pools (`Settled`, `Expired`, `Failed`, `Cancelled` with all refunds fully paid) are left to archive after 180 days. Pools with outstanding obligations (`owed_total > refunds_paid`) are monitored and refreshed by the backend until all refunds are drained.

---

## Key to TTL class

Every storage key is listed once in `sp_common::types::StorageKey` (rustdoc on each variant) and classified by `StorageKey::ttl_class()` in `sp_common::ttl`. A test walks `StorageKey::ALL`, so a new key cannot be added without a class. Each contract still reads and writes through its own private `Key` enum; when you add a key there, add the matching `StorageKey` variant, an entry in `StorageKey::ALL`, and a row here.

| TTL class | Meaning | Keys |
|---|---|---|
| `InstanceKeeper` | Instance storage. Not bumped inline (it would also rent the WASM); the `ttl-extend` keeper bumps it. | 19 keys: `config` `Admin`, `Usdc`, `Treasury`, `Params`, `Guardian`, `ProposedAdmin`, `Addr`, `AttestorList`, `ArbiterList`, `Categories`; `Config` of `registry`, `reputation`, `supplier_bond`, `group_buy`, `disputes`; `NextId` of `group_buy` and `disputes`; `smart_wallet` `Count`, `ActivationDelay` |
| `PersistentBumped` | Persistent. The contract extends it (`bump_persistent`, threshold ~30d, extend to ~60d) whenever it reads or writes the entry. | 14 keys: `registry` `Rec`, `Cluster`; `reputation` `Stats`, `History`; `supplier_bond` `Bond`; `group_buy` `Pool`, `Commit`, `Page`; `disputes` `Dispute`, `PoolList`, `Opened`, `PoolCount`; `smart_wallet` `Signer`, `Activation` |
| `PersistentKeeper` | Persistent, but the contract never bumps it. It lapses about 30 days after its last write unless the keeper extends it. | 5 keys: `config` `Attestor`, `Arbiter`, `Category`, `Paused`; `supplier_bond` `LastSlashed` |

`PersistentKeeper` keys need keeper coverage: a lapsed `Paused` flag reads as "not paused", and a lapsed `LastSlashed` removes a supplier's withdrawal cooldown. `smart_wallet` extends `Signer` and `Activation` with the same constants, but to ~120 days on authorization (see below).

## Storage rent estimates

Operators budgeting TTL extension should plan per storage class, not per key. Rent is prepaid when a TTL is extended; the payer is whoever submits the extending transaction (the sponsor for keeper jobs, the user for inline `bump_persistent` calls).

### Assumptions and network parameters

| Parameter | Value used here | Notes |
|---|---|---|
| Ledger close time | 5 s | Already assumed in the TTL tables above |
| 1 XLM | 10,000,000 stroops | Stellar native unit |
| Typical persistent entry size | 100–400 bytes | Pools/commitments at the high end, flags at the low end |
| Inline bump window | threshold ~30 d → extend to ~60 d | `sp_common::ttl` constants |
| Keeper instance/code window | bump at ~20 d remaining, out to the ledger max | ADR 0005 |
| Max entry TTL (persistent) | ~1 year (protocol cap) | Above this the ledger rejects the extension |

Estimates below are **budgeting guides**, not quotes. Measured whole-transaction costs from ADR 0005 (testnet, simulated resource fee) are included as anchors; re-measure on mainnet-like settings before pricing the product.

### Estimated cost per storage class

| Storage class | What is being rented | Order-of-magnitude cost | Anchor from ADR 0005 |
|---|---|---|---|
| `PersistentBumped` | One persistent entry, extended ~30 d → ~60 d on touch | ~0.01–0.05 XLM per entry per bump | `registry.register` (bumps `Rec` + `Cluster`): 2,868,948 stroops (~0.29 XLM) for the whole transaction |
| `PersistentKeeper` | One persistent entry, extended by the keeper from ~30 d remaining to the target window | ~0.01–0.05 XLM per entry per bump, same as above | Same order as `PersistentBumped`; the keeper batches many entries per run so the per-entry cost is dominated by the batch |
| `InstanceKeeper` | Contract instance **and** its WASM code | **Dominated by code rent** — tens to hundreds of XLM per extension, independent of pool size | `config.get_params` with an inline instance extend: 350,055,587 stroops (~35 XLM); `create_pool` likewise: 1,589,512,927 stroops (~159 XLM) |
| Read-only call | No storage write, no bump | ~14,000 stroops (~0.0014 XLM) | ADR 0005 |

### Budgeting rules of thumb

1. **Never rent instance/code inline.** A single user transaction that happens to find instance TTL low pays ~35–159 XLM. That is why `InstanceKeeper` is bumped only by the `ttl-extend` keeper (ADR 0005).
2. **`PersistentBumped` scales with live entities.** Budget roughly `live_entries × 0.01–0.05 XLM` per 30-day cycle for pools, commitments, disputes, bonds, and registry records. A pilot with ~1,000 live commitments is on the order of 10–50 XLM per cycle.
3. **`PersistentKeeper` is small and easy to forget.** The set is tiny (attestors, arbiters, categories, pause flags, `LastSlashed`) but a lapse is a correctness bug, not just a cost. Keep them in the keeper sweep.
4. **Instance/code rent is the real bill.** Seven contracts × periodic code rent is the dominant storage cost. Track it on the `sponsor-balance` alert; see ADR 0005 for the failure mode if `ttl-extend` stops running.
5. **Final pools stop costing.** Once a pool is `Settled`/`Expired`/`Failed`/`Cancelled` and every refund is paid, stop extending it and let it archive (see *Archival & Finality* above).

Keepers: see [keepers.md](keepers.md) for the jobs that apply these estimates.

## Storage Layout by Contract

### 1. `config` Contract

### Config Admin Lists Storage Growth
Enumerable attestor and arbiter lists (`attestors()`, `arbiters()`) are stored in `config` instance storage as `Vec<Address>`. To ensure bounded instance storage footprint and predictable serialization cost, each list is strictly limited to 20 entries (`MAX_ATTESTORS = 20`, `MAX_ARBITERS = 20`). Exceeding either limit panics with named errors `TooManyAttestors` or `TooManyArbiters`. Disabling an attestor or arbiter automatically removes it from the respective enumerable list.



Stores protocol-wide addresses, financial parameters, and role whitelists.

| Storage Key Variant | Storage Type | Key Schema | Value Type | Written By | TTL Policy | Bounded / Paged |
|---|---|---|---|---|---|---|
| `Key::Admin` | Instance | `()` | `Address` | Constructor, `transfer_admin` | Keeper maintained | Bounded (1 entry) |
| `Key::Usdc` | Instance | `()` | `Address` | Constructor | Keeper maintained | Bounded (1 entry) |
| `Key::Treasury` | Instance | `()` | `Address` | Constructor, `set_treasury` | Keeper maintained | Bounded (1 entry) |
| `Key::Params` | Instance | `()` | `Params` | Constructor, `set_params` | Keeper maintained | Bounded (1 entry) |
| `Key::Guardian` | Instance | `()` | `Option<Address>` | Constructor, `set_guardian` | Keeper maintained | Bounded (1 entry) |
| `Key::ProposedAdmin` | Instance | `()` | `Address` | `propose_admin` (removed on accept or cancel) | Keeper maintained | Bounded (1 entry) |
| `Key::Addr(Symbol)` | Instance | `Symbol` | `Address` | Admin (`set_address`) | Keeper maintained | Bounded (contract registry) |
| `Key::AttestorList` | Instance | `()` | `Vec<Address>` | Admin (`set_attestor`) | Keeper maintained | Bounded (`MAX_ATTESTORS = 20`) |
| `Key::ArbiterList` | Instance | `()` | `Vec<Address>` | Admin (`set_arbiter`) | Keeper maintained | Bounded (`MAX_ARBITERS = 20`) |
| `Key::Categories` | Instance | `()` | `Vec<Symbol>` | Admin (`set_category`) | Keeper maintained | Bounded (`MAX_CATEGORIES = 50`) |
| `Key::Attestor(Address)` | Persistent | `Address` | `bool` | Admin (`set_attestor`) | Not bumped by the contract; keeper | Bounded by active attestor count |
| `Key::Arbiter(Address)` | Persistent | `Address` | `bool` | Admin (`set_arbiter`) | Not bumped by the contract; keeper | Bounded by active arbiter count |
| `Key::Category(Symbol)` | Persistent | `Symbol` | `bool` | Admin (`set_category`) | Not bumped by the contract; keeper | Bounded protocol categories |
| `Key::Paused(Symbol)` | Persistent | `Symbol` | `bool` | Guardian / Admin (`pause`, `unpause`) | Not bumped by the contract; keeper | Bounded pause scopes |

---

### 2. `registry` Contract

Tracks trader/supplier/organizer verification attestations and geographic clusters.

| Storage Key Variant | Storage Type | Key Schema | Value Type | Written By | TTL Policy | Bounded / Paged |
|---|---|---|---|---|---|---|
| `Key::Config` | Instance | `()` | `Address` | Constructor | Keeper maintained | Bounded (1 entry) |
| `Key::Rec(Address, Role)` | Persistent | `(Address, Role)` | `RegistrationRecord` | Attestor (`register`), Admin (`suspend_user`) | Threshold ~30d, extend ~60d | **Unbounded**: grows with users; indexed by `(Address, Role)` for $O(1)$ lookups |
| `Key::Cluster(Address)` | Persistent | `Address` | `Symbol` | Attestor (`register`) | Threshold ~30d, extend ~60d | **Unbounded**: grows with users; $O(1)$ lookup |

---

### 3. `reputation` Contract

Records historical performance, completed pools, volume, and supplier failure penalties.

| Storage Key Variant | Storage Type | Key Schema | Value Type | Written By | TTL Policy | Bounded / Paged |
|---|---|---|---|---|---|---|
| `Key::Config` | Instance | `()` | `Address` | Constructor | Keeper maintained | Bounded (1 entry) |
| `Key::Stats(Address, Role)` | Persistent | `(Address, Role)` | `RepStats` | `group_buy` / `disputes` contracts | Threshold ~30d, extend ~60d | **Unbounded**: grows with active participants; $O(1)$ update |
| `Key::History(Address, Role)` | Persistent | `(Address, Role)` | `Vec<TierChange>` | `record` (whenever tier changes) | Threshold ~30d, extend ~60d | **Bounded**: capped at `TIER_HISTORY_CAP = 20` entries per `(subject, role)`; oldest entries are dropped when the cap is reached (ring buffer). |

---

### 4. `supplier_bond` Contract

Manages staked supplier collateral, advance disbursements, and slashing upon default.

| Storage Key Variant | Storage Type | Key Schema | Value Type | Written By | TTL Policy | Bounded / Paged |
|---|---|---|---|---|---|---|
| `Key::Config` | Instance | `()` | `Address` | Constructor | Keeper maintained | Bounded (1 entry) |
| `Key::Bond(Address)` | Persistent | `Address` | `BondAccount` | Supplier (`deposit`, `withdraw`), `group_buy` (`lock`, `release`, `slash`) | Threshold ~30d, extend ~60d | **Unbounded**: grows with registered suppliers; $O(1)$ updates |
| `Key::LastSlashed(Address)` | Persistent | `Address` | `u64` (timestamp) | `group_buy` (`slash`, only when funds were taken) | Not bumped by the contract; keeper | **Unbounded**: one per slashed supplier; $O(1)$ |

---

### 5. `group_buy` Contract

Core pooling engine managing deposits, commitments, escrow balances, and settlements.

| Storage Key Variant | Storage Type | Key Schema | Value Type | Written By | TTL Policy | Bounded / Paged |
|---|---|---|---|---|---|---|
| `Key::Config` | Instance | `()` | `Address` | Constructor | Keeper maintained | Bounded (1 entry) |
| `Key::NextId` | Instance | `()` | `u64` | `create_pool` | Keeper maintained | Bounded (1 entry) |
| `Key::Pool(u64)` | Persistent | `u64` (pool_id) | `Pool` | `create_pool`, state machine transitions | Threshold ~30d, extend ~60d | **Unbounded**: grows with pools created; $O(1)$ read/write |
| `Key::Commit(u64, Address)` | Persistent | `(u64, Address)` | `Commitment` | `commit`, `increase`, `withdraw_commitment`, `claim_refund` | Threshold ~30d, extend ~60d | **Unbounded**: grows with member joins; $O(1)$ lookup |
| `Key::Page(u64, u32)` | Persistent | `(u64, page_idx)` | `Vec<Address>` | `commit` | Threshold ~30d, extend ~60d | **Paged**: Stores member addresses in chunks of up to `PAGE_SIZE = 50`. Pools enforce `max_members_per_pool = 200` (max 4 pages). `allocate_shortfall` and `push_refunds` process in batches of 50 to guarantee bounded compute/memory limits. |

---

### 6. `disputes` Contract

Orchestrates member/supplier disputes, escrow freezing, evidence submission, and arbitration.

| Storage Key Variant | Storage Type | Key Schema | Value Type | Written By | TTL Policy | Bounded / Paged |
|---|---|---|---|---|---|---|
| `Key::Config` | Instance | `()` | `Address` | Constructor | Keeper maintained | Bounded (1 entry) |
| `Key::NextId` | Instance | `()` | `u64` | `open` | Keeper maintained | Bounded (1 entry) |
| `Key::Dispute(u64)` | Persistent | `u64` (dispute_id) | `Dispute` | `open`, `resolve`, `timeout` | Threshold ~30d, extend ~60d | **Unbounded**: grows with disputes raised; $O(1)$ access |
| `Key::PoolList(u64)` | Persistent | `u64` (pool_id) | `Vec<u64>` | `open` | Threshold ~30d, extend ~60d | Bounded to 50 open disputes per pool (`TooManyOpenDisputes` at the cap); resolved ids are removed |
| `Key::Opened(u64, Address)` | Persistent | `(u64, Address)` | `bool` | `open` | Threshold ~30d, extend ~60d | Bounded to one per party per pool; never cleared |
| `Key::PoolCount(u64)` | Persistent | `u64` (pool_id) | `DisputeCounts` | `open`, `resolve`, `timeout` | Threshold ~30d, extend ~60d | Bounded to one entry per pool; `open` increments on open, decrements on close; `total` only increments |

#### Evidence hash format

Each evidence entry stored in `Dispute.evidence` is a `BytesN<32>` — a fixed-length 32-byte hash (e.g. SHA-256 of the off-chain evidence document). The fixed length is enforced at the type level by the Soroban SDK: callers cannot submit a shorter or longer payload. At most `MAX_EVIDENCE = 20` hashes may be stored per dispute (opening hash counts as the first); `add_evidence` returns `TooMuchEvidence` once the cap is reached.

---

### 7. `smart_wallet` Contract

Passkey-controlled WebAuthn (secp256r1) user account contract.

| Storage Key Variant | Storage Type | Key Schema | Value Type | Written By | TTL Policy | Bounded / Paged |
|---|---|---|---|---|---|---|
| `Key::Count` | Instance | `()` | `u32` | Constructor, `add_signer`, `remove_signer` | Keeper maintained | Bounded (1 entry) |
| `Key::ActivationDelay` | Instance | `()` | `u32` (ledgers) | Constructor, `set_activation_delay` | Keeper maintained | Bounded (1 entry) |
| `Key::Signer(Bytes)` | Persistent | `Bytes` (credential_id) | `BytesN<65>` (public key) | Constructor, `add_signer`, `remove_signer` | Extended on every auth (threshold ~30d to ~120d) | **Bounded**: strictly capped at `MAX_SIGNERS = 10` per wallet. No paging required. |
| `Key::Activation(Bytes)` | Persistent | `Bytes` (credential_id) | `u32` (activation ledger) | Constructor, `add_signer`, `remove_signer` | Extended with its signer (threshold ~30d to ~120d) | **Bounded**: one per signer |

---

## Reviewer Checklist

- [x] `config`: `Admin`, `Usdc`, `Treasury`, `Params`, `Guardian`, `ProposedAdmin`, `Addr`, `AttestorList`, `ArbiterList`, `Categories`, `Attestor`, `Arbiter`, `Category`, `Paused`
- [x] `registry`: `Config`, `Rec`, `Cluster`
- [x] `reputation`: `Config`, `Stats`, `History`
- [x] `supplier_bond`: `Config`, `Bond`, `LastSlashed`
- [x] `group_buy`: `Config`, `NextId`, `Pool`, `Commit`, `Page`
- [x] `disputes`: `Config`, `NextId`, `Dispute`, `PoolList`, `Opened`, `PoolCount`
- [x] `smart_wallet`: `Count`, `ActivationDelay`, `Signer`, `Activation`
- [x] Every key above has a `sp_common::types::StorageKey` variant and a TTL class
- [x] Paged collections explicitly documented (`group_buy::Key::Page` with `PAGE_SIZE = 50`)
