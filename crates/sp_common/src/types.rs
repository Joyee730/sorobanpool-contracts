use soroban_sdk::{contracttype, Address, BytesN, Symbol, Vec};

#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Trader,
    Organizer,
    Supplier,
}

#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Unregistered,
    Registered,
    Verified,
    Suspended,
    Closed,
}

#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PoolState {
    Open,
    Filled,
    Accepted,
    Dispatched,
    Delivered,
    Settled,
    Expired,
    Failed,
    Cancelled,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tier {
    pub min_units: u32,
    pub unit_price: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolTerms {
    pub supplier: Address,
    pub offer_hash: BytesN<32>,
    pub unit_label_hash: BytesN<32>,
    pub category: Symbol,
    pub tiers: Vec<Tier>,
    pub moq: u32,
    pub max_units: u32,
    pub max_per_member: u32,
    pub lead_time_secs: u64,
    pub perishable: bool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pool {
    pub id: u64,
    pub organizer: Address,
    pub terms: PoolTerms,
    pub hub_hash: BytesN<32>,
    pub organizer_fee_bp: u32,
    pub platform_fee_bp: u32,
    pub cluster: Option<Symbol>,
    pub fill_deadline: u64,
    pub created_at: u64,
    pub filled_at: u64,
    pub accepted_at: u64,
    pub dispatched_at: u64,
    pub delivered_at: u64,
    pub total_units: u32,
    pub received_units: u32,
    /// Price per unit fixed when the pool reaches Filled.
    pub final_price: i128,
    /// Sum of all member payments (never decreases except on withdrawal).
    pub total_paid: i128,
    /// Tokens the contract still holds for this pool.
    pub escrow_balance: i128,
    pub frozen_amount: i128,
    /// Dispute outcomes already earmarked for members (pre-settlement).
    pub diverted: i128,
    /// Extra refund shared pro-rata among all members (`RefundPool` outcome).
    pub extra_refund_pool: i128,
    pub advance_paid: i128,
    /// Whether supplier advances were enabled when this pool was created.
    pub advance_enabled: bool,
    /// Members with units > 0.
    pub member_count: u32,
    /// Length of the member list, including withdrawn members.
    pub listed_members: u32,
    pub picked_units: u32,
    pub confirm_units: u32,
    pub alloc_cursor: u32,
    pub alloc_cum: u32,
    pub alloc_done: bool,
    pub refund_cursor: u32,
    /// Total owed back to members once the pool is final (refunds + credits).
    pub owed_total: i128,
    pub refunds_paid: i128,
    pub state: PoolState,
    /// Tier indices that have already emitted `tier_up` events (for idempotency).
    pub emitted_tiers: Vec<u32>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Commitment {
    pub member: Address,
    pub units: u32,
    pub paid: i128,
    pub allocated_units: u32,
    /// Total refund amount already paid out to the member.
    pub refund_claimed: i128,
    /// Extra credit from dispute outcomes.
    pub extra_credit: i128,
    pub picked_up: bool,
    pub delivery_confirmed: bool,
    pub committed_at: u64,
}

#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisputeReason {
    Short,
    WrongItem,
    Damaged,
    Quality,
    NotDelivered,
    Other,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    ReleaseToSupplier,
    RefundMember(u32),
    Split(u32),
    RefundPool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dispute {
    pub id: u64,
    pub pool_id: u64,
    pub opener: Address,
    pub reason: DisputeReason,
    pub claimed_units: u32,
    pub claimed_amount: i128,
    pub deposit: i128,
    pub evidence: Vec<BytesN<32>>,
    pub opened_at: u64,
    pub resolved: bool,
    /// Empty until resolved, then exactly one element (Option<Outcome> is not supported by the SDK).
    pub outcome: Vec<Outcome>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Params {
    pub platform_fee_bp: u32,
    pub max_organizer_fee_bp: u32,
    pub max_fill_window_secs: u64,
    pub accept_window_secs: u64,
    pub delivery_grace_secs: u64,
    pub confirm_window_secs: u64,
    pub perishable_confirm_window_secs: u64,
    pub organizer_confirm_window_secs: u64,
    pub early_release_weight_bp: u32,
    pub dispute_deposit_bp: u32,
    pub dispute_deposit_min: i128,
    pub arbitration_sla_secs: u64,
    pub withdraw_lock_secs: u64,
    pub bond_withdraw_cooldown_secs: u64,
    pub max_member_share_bp: u32,
    pub max_members_per_pool: u32,
    pub advance_enabled: bool,
    pub supplier_tier_caps: Vec<i128>,
    pub organizer_tier_caps: Vec<i128>,
    pub trader_tier_caps: Vec<i128>,
    pub supplier_advance_bp: Vec<u32>,
}

#[contracttype]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RepStats {
    pub pools_settled: u32,
    pub pools_failed: u32,
    pub on_time: u32,
    pub late: u32,
    pub disputes_opened: u32,
    pub disputes_won: u32,
    pub disputes_lost: u32,
    pub short_deliveries: u32,
    pub pickups_confirmed: u32,
    pub first_active_at: u64,
    /// Ledger time of the most recent `failed` event (0 if none); drives the 2-failures-in-90-days suspension.
    pub last_failed_at: u64,
}

/// Hard caps enforced by `config` (changing them needs a contract upgrade).
pub mod caps {
    pub const BASIS_POINTS: u32 = 10_000;
    pub const PLATFORM_FEE_BP: u32 = 500;
    pub const ORGANIZER_FEE_BP: u32 = 200;
    pub const FILL_WINDOW_SECS: u64 = 14 * 24 * 3600;
    pub const ADVANCE_BP: u32 = 4000;
    pub const ARBITRATION_SLA_SECS: u64 = 14 * 24 * 3600;
    pub const DISPUTE_DEPOSIT_BP: u32 = 500;
    pub const MAX_TIERS: u32 = 5;
    pub const SUPPLIER_TIER_COUNT: u32 = 4;
    pub const ORGANIZER_TIER_COUNT: u32 = 3;
    pub const TRADER_TIER_COUNT: u32 = 3;
    pub const SUPPLIER_ADVANCE_TIER_COUNT: u32 = 4;
    pub const BOND_WITHDRAW_COOLDOWN_SECS: u64 = 30 * 24 * 3600;
}

/// Maximum verification level accepted for each registry role.
pub mod attestation {
    pub const TRADER_MAX_LEVEL: u32 = 2;
    pub const ORGANIZER_MAX_LEVEL: u32 = 2;
    pub const SUPPLIER_MAX_LEVEL: u32 = 3;
}

/// Which contract owns a [`StorageKey`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyOwner {
    Config,
    Registry,
    Reputation,
    SupplierBond,
    GroupBuy,
    Disputes,
    SmartWallet,
}

/// Soroban storage area a key lives in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageArea {
    /// Shared with the contract instance; its TTL also keeps the WASM alive.
    Instance,
    /// Per-entry TTL and rent.
    Persistent,
}

/// One variant per storage key used by a SorobanPool contract.
///
/// Each contract keeps its own private `Key` enum for the real reads and
/// writes; this registry lists them all in one place so their storage area and
/// TTL class (`StorageKey::ttl_class` in [`crate::ttl`]) are documented and
/// tested. Variant names are `<Contract><Key>`. Nothing is stored under this
/// type. Adding a key to a contract means adding a variant here, to
/// `StorageKey::ALL` and to `docs/storage-and-ttl.md`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageKey {
    /// `config::Key::Admin`: current admin address.
    ConfigAdmin,
    /// `config::Key::Usdc`: settlement token address.
    ConfigUsdc,
    /// `config::Key::Treasury`: fee and dust recipient.
    ConfigTreasury,
    /// `config::Key::Params`: protocol `Params`.
    ConfigParams,
    /// `config::Key::Guardian`: optional pause guardian.
    ConfigGuardian,
    /// `config::Key::ProposedAdmin`: pending admin of a two-step transfer; removed on accept or cancel.
    ConfigProposedAdmin,
    /// `config::Key::Addr(Symbol)`: well-known contract address registry (see `sp_common::keys`).
    ConfigAddr,
    /// `config::Key::AttestorList`: enumerable attestors, capped at 20.
    ConfigAttestorList,
    /// `config::Key::ArbiterList`: enumerable arbiters, capped at 20.
    ConfigArbiterList,
    /// `config::Key::Categories`: enumerable category allow-list, capped at 50.
    ConfigCategories,
    /// `config::Key::Attestor(Address)`: attestor flag.
    ConfigAttestor,
    /// `config::Key::Arbiter(Address)`: arbiter flag.
    ConfigArbiter,
    /// `config::Key::Category(Symbol)`: category allowed flag.
    ConfigCategory,
    /// `config::Key::Paused(Symbol)`: pause flag per scope.
    ConfigPaused,
    /// `registry::Key::Config`: config contract address.
    RegistryConfig,
    /// `registry::Key::Rec(Address, Role)`: registration record per user and role.
    RegistryRec,
    /// `registry::Key::Cluster(Address)`: geographic cluster of a user.
    RegistryCluster,
    /// `reputation::Key::Config`: config contract address.
    ReputationConfig,
    /// `reputation::Key::Stats(Address, Role)`: `RepStats` per user and role.
    ReputationStats,
    /// `reputation::Key::History(Address, Role)`: bounded ring of the last `TIER_HISTORY_CAP` tier changes.
    ReputationHistory,
    /// `supplier_bond::Key::Config`: config contract address.
    SupplierBondConfig,
    /// `supplier_bond::Key::Bond(Address)`: total and reserved bond per supplier.
    SupplierBondBond,
    /// `supplier_bond::Key::LastSlashed(Address)`: timestamp of the last slash; gates withdrawals.
    SupplierBondLastSlashed,
    /// `group_buy::Key::Config`: config contract address.
    GroupBuyConfig,
    /// `group_buy::Key::NextId`: next pool id.
    GroupBuyNextId,
    /// `group_buy::Key::Pool(u64)`: `Pool` by id.
    GroupBuyPool,
    /// `group_buy::Key::Commit(u64, Address)`: `Commitment` per pool and member.
    GroupBuyCommit,
    /// `group_buy::Key::Page(u64, u32)`: page of up to 50 member addresses.
    GroupBuyPage,
    /// `disputes::Key::Config`: config contract address.
    DisputesConfig,
    /// `disputes::Key::NextId`: next dispute id.
    DisputesNextId,
    /// `disputes::Key::Dispute(u64)`: `Dispute` by id.
    DisputesDispute,
    /// `disputes::Key::PoolList(u64)`: open dispute ids of a pool, capped at 50.
    DisputesPoolList,
    /// `disputes::Key::Opened(u64, Address)`: set once a party has disputed a pool; never cleared.
    DisputesOpened,
    /// `disputes::Key::PoolCount(u64)`: running open and total dispute counts for a pool.
    DisputesPoolCount,
    /// `smart_wallet::Key::Count`: number of signers.
    SmartWalletCount,
    /// `smart_wallet::Key::ActivationDelay`: ledgers before a new signer becomes active.
    SmartWalletActivationDelay,
    /// `smart_wallet::Key::Signer(Bytes)`: passkey public key per credential id.
    SmartWalletSigner,
    /// `smart_wallet::Key::Activation(Bytes)`: ledger at which a signer becomes active.
    SmartWalletActivation,
}

impl StorageKey {
    /// Every variant, in declaration order. `ordinal` and the `ttl` tests keep this complete.
    pub const ALL: [StorageKey; 38] = [
        StorageKey::ConfigAdmin,
        StorageKey::ConfigUsdc,
        StorageKey::ConfigTreasury,
        StorageKey::ConfigParams,
        StorageKey::ConfigGuardian,
        StorageKey::ConfigProposedAdmin,
        StorageKey::ConfigAddr,
        StorageKey::ConfigAttestorList,
        StorageKey::ConfigArbiterList,
        StorageKey::ConfigCategories,
        StorageKey::ConfigAttestor,
        StorageKey::ConfigArbiter,
        StorageKey::ConfigCategory,
        StorageKey::ConfigPaused,
        StorageKey::RegistryConfig,
        StorageKey::RegistryRec,
        StorageKey::RegistryCluster,
        StorageKey::ReputationConfig,
        StorageKey::ReputationStats,
        StorageKey::ReputationHistory,
        StorageKey::SupplierBondConfig,
        StorageKey::SupplierBondBond,
        StorageKey::SupplierBondLastSlashed,
        StorageKey::GroupBuyConfig,
        StorageKey::GroupBuyNextId,
        StorageKey::GroupBuyPool,
        StorageKey::GroupBuyCommit,
        StorageKey::GroupBuyPage,
        StorageKey::DisputesConfig,
        StorageKey::DisputesNextId,
        StorageKey::DisputesDispute,
        StorageKey::DisputesPoolList,
        StorageKey::DisputesOpened,
        StorageKey::DisputesPoolCount,
        StorageKey::SmartWalletCount,
        StorageKey::SmartWalletActivationDelay,
        StorageKey::SmartWalletSigner,
        StorageKey::SmartWalletActivation,
    ];

    /// Position in [`StorageKey::ALL`]. The match has no wildcard, so a new variant fails to compile until listed.
    pub const fn ordinal(self) -> usize {
        match self {
            StorageKey::ConfigAdmin => 0,
            StorageKey::ConfigUsdc => 1,
            StorageKey::ConfigTreasury => 2,
            StorageKey::ConfigParams => 3,
            StorageKey::ConfigGuardian => 4,
            StorageKey::ConfigProposedAdmin => 5,
            StorageKey::ConfigAddr => 6,
            StorageKey::ConfigAttestorList => 7,
            StorageKey::ConfigArbiterList => 8,
            StorageKey::ConfigCategories => 9,
            StorageKey::ConfigAttestor => 10,
            StorageKey::ConfigArbiter => 11,
            StorageKey::ConfigCategory => 12,
            StorageKey::ConfigPaused => 13,
            StorageKey::RegistryConfig => 14,
            StorageKey::RegistryRec => 15,
            StorageKey::RegistryCluster => 16,
            StorageKey::ReputationConfig => 17,
            StorageKey::ReputationStats => 18,
            StorageKey::ReputationHistory => 19,
            StorageKey::SupplierBondConfig => 20,
            StorageKey::SupplierBondBond => 21,
            StorageKey::SupplierBondLastSlashed => 22,
            StorageKey::GroupBuyConfig => 23,
            StorageKey::GroupBuyNextId => 24,
            StorageKey::GroupBuyPool => 25,
            StorageKey::GroupBuyCommit => 26,
            StorageKey::GroupBuyPage => 27,
            StorageKey::DisputesConfig => 28,
            StorageKey::DisputesNextId => 29,
            StorageKey::DisputesDispute => 30,
            StorageKey::DisputesPoolList => 31,
            StorageKey::DisputesOpened => 32,
            StorageKey::DisputesPoolCount => 33,
            StorageKey::SmartWalletCount => 34,
            StorageKey::SmartWalletActivationDelay => 35,
            StorageKey::SmartWalletSigner => 36,
            StorageKey::SmartWalletActivation => 37,
        }
    }

    /// Contract that owns the key.
    pub const fn owner(self) -> KeyOwner {
        match self {
            StorageKey::ConfigAdmin
            | StorageKey::ConfigUsdc
            | StorageKey::ConfigTreasury
            | StorageKey::ConfigParams
            | StorageKey::ConfigGuardian
            | StorageKey::ConfigProposedAdmin
            | StorageKey::ConfigAddr
            | StorageKey::ConfigAttestorList
            | StorageKey::ConfigArbiterList
            | StorageKey::ConfigCategories
            | StorageKey::ConfigAttestor
            | StorageKey::ConfigArbiter
            | StorageKey::ConfigCategory
            | StorageKey::ConfigPaused => KeyOwner::Config,
            StorageKey::RegistryConfig | StorageKey::RegistryRec | StorageKey::RegistryCluster => {
                KeyOwner::Registry
            }
            StorageKey::ReputationConfig | StorageKey::ReputationStats | StorageKey::ReputationHistory => KeyOwner::Reputation,
            StorageKey::SupplierBondConfig
            | StorageKey::SupplierBondBond
            | StorageKey::SupplierBondLastSlashed => KeyOwner::SupplierBond,
            StorageKey::GroupBuyConfig
            | StorageKey::GroupBuyNextId
            | StorageKey::GroupBuyPool
            | StorageKey::GroupBuyCommit
            | StorageKey::GroupBuyPage => KeyOwner::GroupBuy,
            StorageKey::DisputesConfig
            | StorageKey::DisputesNextId
            | StorageKey::DisputesDispute
            | StorageKey::DisputesPoolList
            | StorageKey::DisputesOpened
            | StorageKey::DisputesPoolCount => KeyOwner::Disputes,
            StorageKey::SmartWalletCount
            | StorageKey::SmartWalletActivationDelay
            | StorageKey::SmartWalletSigner
            | StorageKey::SmartWalletActivation => KeyOwner::SmartWallet,
        }
    }

    /// Storage area the key is written to.
    pub const fn area(self) -> StorageArea {
        match self {
            StorageKey::ConfigAdmin
            | StorageKey::ConfigUsdc
            | StorageKey::ConfigTreasury
            | StorageKey::ConfigParams
            | StorageKey::ConfigGuardian
            | StorageKey::ConfigProposedAdmin
            | StorageKey::ConfigAddr
            | StorageKey::ConfigAttestorList
            | StorageKey::ConfigArbiterList
            | StorageKey::ConfigCategories
            | StorageKey::RegistryConfig
            | StorageKey::ReputationConfig
            | StorageKey::SupplierBondConfig
            | StorageKey::GroupBuyConfig
            | StorageKey::GroupBuyNextId
            | StorageKey::DisputesConfig
            | StorageKey::DisputesNextId
            | StorageKey::SmartWalletCount
            | StorageKey::SmartWalletActivationDelay => StorageArea::Instance,
            StorageKey::ConfigAttestor
            | StorageKey::ConfigArbiter
            | StorageKey::ConfigCategory
            | StorageKey::ConfigPaused
            | StorageKey::RegistryRec
            | StorageKey::RegistryCluster
            | StorageKey::ReputationStats
            | StorageKey::ReputationHistory
            | StorageKey::SupplierBondBond
            | StorageKey::SupplierBondLastSlashed
            | StorageKey::GroupBuyPool
            | StorageKey::GroupBuyCommit
            | StorageKey::GroupBuyPage
            | StorageKey::DisputesDispute
            | StorageKey::DisputesPoolList
            | StorageKey::DisputesOpened
            | StorageKey::DisputesPoolCount
            | StorageKey::SmartWalletSigner
            | StorageKey::SmartWalletActivation => StorageArea::Persistent,
        }
    }
}
