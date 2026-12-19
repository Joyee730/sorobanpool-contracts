# Integrator Guide: Building Pool Transactions

This guide details how backend services and third-party integrators construct, hash, simulate, and submit transactions against the SorobanPool `group_buy` smart contract using the generated TypeScript bindings.

---

## 1. On-Chain vs. Off-Chain Architecture

SorobanPool separates rich product data from financial settlement:
- **Off-Chain Catalog:** Full product details, images, descriptions, supplier details, delivery hub contact info, and localized terms live in off-chain databases.
- **On-Chain Terms (`PoolTerms`):** Immutable snapshot of financial parameters that govern funds (supplier address, category symbol, pricing tiers, MOQ, member caps, lead time, and perishable flag).
- **Integrity Anchors:**
  - `offer_hash`: 32-byte SHA-256 digest of the canonical offer JSON. Guarantees that off-chain product specifications cannot be altered once a pool is created.
  - `unit_label_hash`: 32-byte SHA-256 digest of the normalized unit label string (e.g. `"50kg bag"`).
  - `hub_hash`: 32-byte SHA-256 digest of the canonical delivery hub address and contact payload.

---

## 2. Canonical JSON Hashing (`offer_hash` and `hub_hash`)

To ensure deterministic hashing across different platforms and runtimes, hashes must be computed using JSON Canonicalization Scheme (RFC 8785 / JCS):
1. Keys must be sorted lexicographically by UTF-16 code units.
2. No unnecessary whitespace (compact representation).
3. Deterministic number formatting.
4. Compute SHA-256 over the canonical UTF-8 bytes.

### Canonical JSON Hashing Helper (TypeScript)

```typescript
import { createHash } from "node:crypto";

/**
 * Serializes an object to deterministic canonical JSON (RFC 8785).
 */
export function canonicalJsonStringify(obj: any): string {
  if (obj === null || typeof obj !== "object") {
    return JSON.stringify(obj);
  }
  if (Array.isArray(obj)) {
    return "[" + obj.map(canonicalJsonStringify).join(",") + "]";
  }
  const sortedKeys = Object.keys(obj).sort();
  const pairs = sortedKeys.map(
    (k) => `${JSON.stringify(k)}:${canonicalJsonStringify(obj[k])}`
  );
  return "{" + pairs.join(",") + "}";
}

/**
 * Returns 32-byte Buffer SHA-256 of canonical JSON.
 */
export function computeCanonicalHash(payload: object): Buffer {
  const canonicalStr = canonicalJsonStringify(payload);
  return createHash("sha256").update(canonicalStr, "utf8").digest();
}

/**
 * Computes unit label hash.
 */
export function computeUnitLabelHash(label: string): Buffer {
  return createHash("sha256").update(label.trim().toLowerCase(), "utf8").digest();
}
```

---

## 3. Constructing `PoolTerms` from an Offer

When an organizer initiates a pool from a catalog offer, map the offer terms into `PoolTerms`:

```typescript
import type { PoolTerms, Tier } from "group_buy";

interface CatalogOffer {
  id: string;
  supplierAddress: string;
  category: string;
  unitLabel: string;
  tiers: Array<{ minUnits: number; unitPriceUsdc: number }>;
  moq: number;
  maxUnits: number;
  maxPerMember: number;
  leadTimeHours: number;
  perishable: boolean;
  description: string;
}

export function buildPoolTerms(offer: CatalogOffer): PoolTerms {
  // 1. Compute canonical offer hash over immutable product snapshot
  const offerSnapshot = {
    id: offer.id,
    supplier: offer.supplierAddress,
    category: offer.category,
    unitLabel: offer.unitLabel,
    moq: offer.moq,
    maxUnits: offer.maxUnits,
    leadTimeHours: offer.leadTimeHours,
    perishable: offer.perishable,
  };
  const offerHash = computeCanonicalHash(offerSnapshot);
  const unitLabelHash = computeUnitLabelHash(offer.unitLabel);

  // 2. Convert USDC decimal prices to i128 stroops (7 decimals: 1 USDC = 10,000,000)
  const USDC_DECIMALS = 10_000_000n;
  const tiers: Tier[] = offer.tiers.map((t) => ({
    min_units: t.minUnits,
    unit_price: BigInt(Math.round(t.unitPriceUsdc * 1e7)),
  }));

  return {
    supplier: offer.supplierAddress,
    offer_hash: offerHash,
    unit_label_hash: unitLabelHash,
    category: offer.category,
    tiers,
    moq: offer.moq,
    max_units: offer.maxUnits,
    max_per_member: offer.maxPerMember,
    lead_time_secs: BigInt(offer.leadTimeHours * 3600),
    perishable: offer.perishable,
  };
}
```

---

## 4. Complete Runnable Snippet (Testnet)

This snippet demonstrates initializing the `Client`, creating a pool, inspecting quote deposits, and committing units.

```typescript
import { Buffer } from "buffer";
import { Keypair } from "@stellar/stellar-sdk";
import { Client as GroupBuyClient } from "group_buy";
import {
  buildPoolTerms,
  computeCanonicalHash,
} from "./helpers";

// Testnet deployment addresses from deployments/testnet.json
export const TESTNET_CONFIG = {
  rpcUrl: "https://soroban-testnet.stellar.org",
  networkPassphrase: "Test SDF Network ; September 2015",
  contracts: {
    groupBuy: "CAVVOU7XCSBZYIX6ZWYLG45YIB3WIAU2UQN4FGUGTFMGDDHXRG34OUZF",
    config: "CCMCEWYED4Z5JNRV57VTSXA7FISK7EYST7RUP3LPAINXMO3QNGKGRDAN",
    usdc: "CB4Y5G47MT73ZVDAGBTSMSKAXRSHU6JYBHI7O3XAUQNKBCBVTEBZOCYB",
  },
};

async function main() {
  const client = new GroupBuyClient({
    contractId: TESTNET_CONFIG.contracts.groupBuy,
    networkPassphrase: TESTNET_CONFIG.networkPassphrase,
    rpcUrl: TESTNET_CONFIG.rpcUrl,
  });

  // Keypair for authorized organizer / member
  const organizerKeypair = Keypair.random(); // In production, use registered organizer key/passkey
  const memberKeypair = Keypair.random();

  console.log("Organizer:", organizerKeypair.publicKey());
  console.log("Member:", memberKeypair.publicKey());

  // 1. Build delivery hub payload and canonical hash
  const hubPayload = {
    hubId: "hub-lagos-island-01",
    name: "Lagos Island Distribution Hub",
    address: "12 Marina Street, Lagos Island",
    contactPhone: "+2348012345678",
  };
  const hubHash = computeCanonicalHash(hubPayload);

  // 2. Build PoolTerms from catalog offer
  const terms = buildPoolTerms({
    id: "offer-grains-2026-001",
    supplierAddress: "CDASLXELXFN4MFBRHHG2MC75KLI4EVU7Y5RQKMTJINGXF2PJOELZOTEA",
    category: "grains",
    unitLabel: "50kg bag",
    moq: 100,
    maxUnits: 500,
    maxPerMember: 50,
    leadTimeHours: 48,
    perishable: false,
    description: "Premium White Maize 50kg bags",
    tiers: [
      { minUnits: 100, unitPriceUsdc: 25.0 }, // 25.00 USDC
      { minUnits: 250, unitPriceUsdc: 23.5 }, // 23.50 USDC
      { minUnits: 400, unitPriceUsdc: 22.0 }, // 22.00 USDC
    ],
  });

  const nowSecs = BigInt(Math.floor(Date.now() / 1000));
  const fillDeadline = nowSecs + 86400n * 3n; // 3 days fill deadline

  console.log("Submitting create_pool transaction...");
  const createTx = await client.create_pool({
    organizer: organizerKeypair.publicKey(),
    terms,
    hub_hash: hubHash,
    organizer_fee_bp: 100, // 1.00% organizer fee
    cluster: "lagos",
    fill_deadline: fillDeadline,
  });

  // Sign and submit (requires registered organizer authorization)
  createTx.signAuthEntries({
    publicKey: organizerKeypair.publicKey(),
    signAuthEntry: async (entry) => organizerKeypair.sign(entry),
  });
  // const poolId = await createTx.signAndSend();
  // console.log("Created pool ID:", poolId);

  const demoPoolId = 1n;

  // 3. Quote commitment deposit
  console.log(`Getting quote for committing 20 units to pool ${demoPoolId}...`);
  const quoteTx = await client.quote_commit({
    pool_id: demoPoolId,
    units: 20,
  });
  const quoteResult = await quoteTx.simulate();
  console.log("Required escrow deposit (stroops):", quoteResult.result);

  // 4. Commit units
  console.log("Constructing commit transaction...");
  const commitTx = await client.commit({
    member: memberKeypair.publicKey(),
    pool_id: demoPoolId,
    units: 20,
  });
  console.log("Ready to sign and send commit transaction:", commitTx.built);
}

if (require.main === module) {
  main().catch(console.error);
}
```

---

## 5. Key Error Codes for Integrators

| Error Code | Error Name | Meaning & Resolution |
|---|---|---|
| `302` | `BadTerms` | MOQ does not equal tier[0].min_units, tiers are not strictly descending in price, or max_units < MOQ. |
| `303` | `CategoryNotAllowed` | Category symbol has not been enabled in `config.set_category`. |
| `304` | `NotVerified` | Organizer, supplier, or trader is not registered or is suspended in `registry`. |
| `305` | `BadDeadline` | Fill deadline exceeds maximum fill window or is in the past. |
| `314` | `ClusterMismatch` | Member's registered cluster does not match pool's cluster restriction. |
| `315` | `OverMemberLimit` | Units exceed pool's `max_per_member`. |
| `322` | `WithdrawLocked` | Member attempted to withdraw within the 2-hour pre-deadline lock window. |
| `323` | `WouldLowerTier` | Member withdrawal would drop total units below an already unlocked price tier (forbidden by ADR 0001). |

---

## 6. Rendering a Supplier Bond Screen

`supplier_bond.bond_summary(supplier)` returns everything a bond screen needs in one call, instead of combining `bond_of` with a separate cooldown lookup:

| Field | Type | Meaning |
|---|---|---|
| `free` | `i128` | `total - reserved`: what the supplier can withdraw once any slash cooldown has passed. |
| `reserved` | `i128` | Held against outstanding advances; not withdrawable. |
| `last_slashed_at` | `u64` | Ledger close time (unix seconds) of the last slash that took funds, `0` if the bond was never slashed. |

All amounts are USDC stroops. The values always agree with `bond_of`: `free + reserved == bond_of(supplier).0` and `reserved == bond_of(supplier).1`. An unknown supplier returns zeros.

Withdrawals are blocked until `last_slashed_at + params.bond_withdraw_cooldown_secs` (from `config.get_params()`), so a client can show the unlock time without extra contract calls once it has the params:

```ts
const { result: s } = await bond.bond_summary({ supplier });
const { result: params } = await config.get_params();
const withdrawableAt =
  s.last_slashed_at === 0n
    ? 0n
    : s.last_slashed_at + BigInt(params.bond_withdraw_cooldown_secs);
const canWithdrawNow = s.free > 0n && BigInt(nowSecs) >= withdrawableAt;
```


---

## 7. Reading the Exported Events and Errors Artifacts

`artifacts/events.json` and `artifacts/errors.json` are machine-readable exports regenerated by `just artifacts` (or `python3 scripts/export_artifacts.py`). CI fails if either file is out of date.

### Schema and versioning

Both files share the same top-level shape:

```json
{
  "schemaVersion": 1,
  "contractsVersion": "<git short SHA or tag>",
  "events": [ ... ]   // or "errors": [ ... ]
}
```

- **`schemaVersion`** — bumped only on breaking structural changes to the JSON format itself, not on new entries.
- **`contractsVersion`** — the git ref of the commit that produced the file. Use this to correlate artifacts with a specific release tag.

Each entry in `events`:

| Field | Type | Meaning |
|---|---|---|
| `contract` | string | Short contract name (e.g. `group_buy`, `rep`, `bond`) |
| `event` | string | Event symbol emitted in the `topics` array |
| `key` | string | Third topic — pool id, dispute id, or address |
| `data` | string | Payload description; actual types depend on the contract |

Each entry in `errors`:

| Field | Type | Meaning |
|---|---|---|
| `code` | number | Numeric error code returned by the contract |
| `contract` | string | Contract that owns the code range |
| `name` | string | Rust variant name (matches the TypeScript binding) |

### Decoding an event in TypeScript

Soroban events arrive from the RPC as raw XDR. The snippet below shows how to match a decoded event against `events.json`:

```typescript
import { Contract, SorobanRpc, xdr } from "@stellar/stellar-sdk";
import eventsArtifact from "../artifacts/events.json";

type EventEntry = (typeof eventsArtifact.events)[number];

/**
 * Returns the matching entry from events.json for a decoded Soroban event,
 * or undefined if the event is not in the catalog.
 */
function lookupEvent(
  topics: xdr.ScVal[],
): EventEntry | undefined {
  if (topics.length < 2) return undefined;

  // topics[0] = contract symbol, topics[1] = event symbol
  const contractSym = topics[0].value()?.toString();
  const eventSym = topics[1].value()?.toString();

  return eventsArtifact.events.find(
    (e) => e.contract === contractSym && e.event === eventSym,
  );
}

async function printPoolEvents(
  rpcUrl: string,
  groupBuyContractId: string,
  startLedger: number,
) {
  const server = new SorobanRpc.Server(rpcUrl);
  const { events } = await server.getEvents({
    startLedger,
    filters: [{ type: "contract", contractIds: [groupBuyContractId] }],
  });

  for (const ev of events) {
    const topics = ev.topic.map((t) => xdr.ScVal.fromXDR(t, "base64"));
    const entry = lookupEvent(topics);
    if (entry) {
      console.log(`[${entry.contract}] ${entry.event}  key=${entry.key}  data=${entry.data}`);
    }
  }
}
```

### Mapping an error code to its name

```typescript
import errorsArtifact from "../artifacts/errors.json";

function errorName(code: number): string {
  const entry = errorsArtifact.errors.find((e) => e.code === code);
  return entry ? `${entry.contract}::${entry.name} (${code})` : `unknown (${code})`;
}

// Example: errorName(309) → "group_buy::WrongState (309)"
```

---

## 8. Config Version for Cache Invalidation

`config.version()` returns a `u32` counter that increments on every mutating admin call (`set_params`, `set_address`, `set_attestor`, `set_arbiter`, `set_category`, `set_guardian`, `pause`, `unpause`, `propose_admin`, `accept_admin`, `cancel_admin_proposal`). The counter starts at `0` on deployment.

The version is also embedded in the `snapshot()` return value, so a client that polls `snapshot` can detect any config change with a single read:

```ts
const { result: snap } = await config.snapshot();
if (snap.version !== cachedVersion) {
  // config changed — update local cache
  cachedVersion = snap.version;
}
```

This avoids re-fetching all params on every request while remaining sensitive to any admin mutation.

---

---

## 9. Dispute Count Per Pool

`disputes.dispute_count_of(pool_id)` returns a `DisputeCounts` struct with two fields so a UI can show open and historical dispute totals without paging through the full list:

| Field | Type | Meaning |
|---|---|---|
| `open` | `u32` | Number of disputes currently open (not yet resolved or timed out) for this pool. |
| `total` | `u32` | Cumulative count of all disputes ever opened for this pool (open + resolved). |

Both counts are updated atomically: `open` and `total` increment together when a dispute is opened, and `open` decrements alone when a dispute is resolved or times out. `total` never decreases.

```ts
const { result: counts } = await disputes.dispute_count_of({ pool_id: poolId });
console.log("Open disputes:", counts.open);
console.log("Total disputes:", counts.total);
```
