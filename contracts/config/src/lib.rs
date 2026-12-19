#![no_std]
use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, panic_with_error, symbol_short, vec,
    Address, BytesN, Env, Symbol, Vec,
};
use sp_common::events::{self, emit};
use sp_common::types::{caps, Params};

/// Returned by `snapshot()`: params plus a flag for each supported pause scope.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ConfigSnapshot {
    pub params: Params,
    pub version: u32,
    pub paused_all: bool,
    pub paused_create: bool,
    pub paused_commit: bool,
    pub paused_accept: bool,
}

/// Read-only limits used by `set_params`. Keep this in sync with `caps`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HardCaps {
    pub platform_fee_bp: u32,
    pub max_organizer_fee_bp: u32,
    pub max_fill_window_secs: u64,
    pub arbitration_sla_secs: u64,
    pub dispute_deposit_bp: u32,
    pub supplier_advance_bp: u32,
    pub basis_points: u32,
    pub supplier_tier_count: u32,
    pub organizer_tier_count: u32,
    pub trader_tier_count: u32,
    pub supplier_advance_tier_count: u32,
    /// Maximum number of attestors that may be stored in the attestor list.
    pub max_attestors: u32,
    /// Maximum number of arbiters that may be stored in the arbiter list.
    pub max_arbiters: u32,
    /// Maximum number of categories that may be stored in the category list.
    pub max_categories: u32,
    /// Maximum byte length of a category symbol string.
    pub max_category_symbol_len: u32,
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    NotAdmin = 100,
    NotAdminOrGuardian = 101,
    ParamsInvalid = 102,
    ParamsExceedHardCap = 103,
    AddressNotSet = 104,
    NoGuardian = 105,
    NoAdminProposal = 106,
    NotProposedAdmin = 107,
    TooManyArbiters = 108,
    TooManyAttestors = 109,
    TooManyCategories = 110,
    CategorySymbolInvalid = 111,
}

#[contracttype]
enum Key {
    Admin,
    Usdc,
    Treasury,
    Params,
    Guardian,
    Version,
    Addr(Symbol),
    Attestor(Address),
    AttestorList,
    Arbiter(Address),
    ArbiterList,
    Category(Symbol),
    Categories,
    Paused(Symbol),
    ProposedAdmin,
}

/// Bounded maximum sizes for enumerable admin lists in instance storage.
pub const MAX_ARBITERS: u32 = 20;
pub const MAX_ATTESTORS: u32 = 20;
pub const MAX_CATEGORIES: u32 = 50;
/// Maximum byte length of a category symbol string.
/// Allowed characters: ASCII letters (A–Z, a–z), digits (0–9), underscore (_).
/// The Soroban host enforces this charset via `Symbol`; no other characters are accepted.
pub const MAX_CATEGORY_SYMBOL_LEN: u32 = 32;

const C: Symbol = symbol_short!("config");

fn default_params(env: &Env) -> Params {
    let usdc = 10_000_000i128; // 1 USDC (7 decimals)
    Params {
        platform_fee_bp: 150,
        max_organizer_fee_bp: 100,
        max_fill_window_secs: 7 * 24 * 3600,
        accept_window_secs: 24 * 3600,
        delivery_grace_secs: 48 * 3600,
        confirm_window_secs: 48 * 3600,
        perishable_confirm_window_secs: 72 * 3600,
        organizer_confirm_window_secs: 48 * 3600,
        early_release_weight_bp: 6000,
        dispute_deposit_bp: 100,
        dispute_deposit_min: usdc / 2,
        arbitration_sla_secs: 5 * 24 * 3600,
        withdraw_lock_secs: 2 * 3600,
        bond_withdraw_cooldown_secs: 7 * 24 * 3600,
        max_member_share_bp: 5000,
        max_members_per_pool: 200,
        advance_enabled: false,
        supplier_tier_caps: vec![
            env,
            2_000 * usdc,
            10_000 * usdc,
            30_000 * usdc,
            100_000 * usdc,
        ],
        organizer_tier_caps: vec![env, 500 * usdc, 5_000 * usdc, 25_000 * usdc],
        trader_tier_caps: vec![env, 50 * usdc, 500 * usdc, 2_500 * usdc],
        supplier_advance_bp: vec![env, 0u32, 0, 2000, 3000],
    }
}

fn validate(p: &Params) -> Result<(), Error> {
    if p.platform_fee_bp > caps::PLATFORM_FEE_BP
        || p.max_organizer_fee_bp > caps::ORGANIZER_FEE_BP
        || p.max_fill_window_secs > caps::FILL_WINDOW_SECS
        || p.arbitration_sla_secs > caps::ARBITRATION_SLA_SECS
        || p.dispute_deposit_bp > caps::DISPUTE_DEPOSIT_BP
        || p.bond_withdraw_cooldown_secs > caps::BOND_WITHDRAW_COOLDOWN_SECS
    {
        return Err(Error::ParamsExceedHardCap);
    }
    for i in 0..p.supplier_advance_bp.len() {
        if p.supplier_advance_bp.get(i).unwrap_or(u32::MAX) > caps::ADVANCE_BP {
            return Err(Error::ParamsExceedHardCap);
        }
    }
    let ok = p.max_fill_window_secs > 0
        && p.accept_window_secs > 0
        && p.confirm_window_secs > 0
        && p.perishable_confirm_window_secs >= p.confirm_window_secs
        && p.arbitration_sla_secs > 0
        && p.early_release_weight_bp > 0
        && p.early_release_weight_bp <= caps::BASIS_POINTS
        && p.max_member_share_bp > 0
        && p.max_member_share_bp <= caps::BASIS_POINTS
        && p.max_members_per_pool > 0
        && p.dispute_deposit_min >= 0
        && p.supplier_tier_caps.len() == caps::SUPPLIER_TIER_COUNT
        && p.supplier_advance_bp.len() == caps::SUPPLIER_ADVANCE_TIER_COUNT
        && p.organizer_tier_caps.len() == caps::ORGANIZER_TIER_COUNT
        && p.trader_tier_caps.len() == caps::TRADER_TIER_COUNT;
    if ok {
        Ok(())
    } else {
        Err(Error::ParamsInvalid)
    }
}

/// Validate a category symbol string.
///
/// Allowed character set: `a-zA-Z0-9_` (enforced by the Soroban host — `Symbol::new`
/// traps on any other character). Empty strings and strings longer than 32 characters
/// are also rejected by the host before this code is reached.
///
/// This function is the documented contract-level guard. The Soroban host already
/// enforces the constraint; `MAX_CATEGORY_SYMBOL_LEN` documents the allowed maximum.
#[inline(always)]
fn validate_category_symbol(_cat: &Symbol) -> Result<(), Error> {
    // The Soroban host guarantees: non-empty, a-zA-Z0-9_ only, max 32 chars.
    // No additional charset validation is needed here.
    Ok(())
}

fn admin(env: &Env) -> Address {
    env.storage()
        .instance()
        .get(&Key::Admin)
        .unwrap_or_else(|| panic_with_error!(env, Error::NotAdmin))
}

fn require_admin(env: &Env) {
    admin(env).require_auth();
}

fn bump_version(env: &Env) {
    let v: u32 = env
        .storage()
        .instance()
        .get(&Key::Version)
        .unwrap_or(0u32);
    env.storage().instance().set(&Key::Version, &(v + 1));
}

#[contract]
pub struct Config;

#[contractimpl]
impl Config {
    pub fn __constructor(env: Env, admin: Address, usdc: Address, treasury: Address) {
        let s = env.storage().instance();
        s.set(&Key::Admin, &admin);
        s.set(&Key::Usdc, &usdc);
        s.set(&Key::Treasury, &treasury);
        s.set(&Key::Params, &default_params(&env));
        s.set(&Key::Version, &0u32);
    }

    pub fn admin(env: Env) -> Address {
        admin(&env)
    }
    pub fn usdc(env: Env) -> Address {
        env.storage()
            .instance()
            .get(&Key::Usdc)
            .unwrap_or_else(|| panic_with_error!(&env, Error::AddressNotSet))
    }
    pub fn treasury(env: Env) -> Address {
        env.storage()
            .instance()
            .get(&Key::Treasury)
            .unwrap_or_else(|| panic_with_error!(&env, Error::AddressNotSet))
    }

    /// Monotonically increasing counter; incremented on every mutating call.
    /// Clients that cache the snapshot can compare this cheaply before re-fetching.
    pub fn version(env: Env) -> u32 {
        env.storage()
            .instance()
            .get(&Key::Version)
            .unwrap_or(0u32)
    }

    pub fn set_params(env: Env, params: Params) {
        require_admin(&env);
        if let Err(e) = validate(&params) {
            panic_with_error!(&env, e);
        }
        env.storage().instance().set(&Key::Params, &params);
        bump_version(&env);
        emit(
            &env,
            C,
            events::PARAMS,
            symbol_short!("updated"),
            params.platform_fee_bp,
        );
    }

    pub fn get_params(env: Env) -> Params {
        env.storage()
            .instance()
            .get(&Key::Params)
            .unwrap_or_else(|| panic_with_error!(&env, Error::ParamsInvalid))
    }

    pub fn get_hard_caps(_env: Env) -> HardCaps {
        HardCaps {
            platform_fee_bp: caps::PLATFORM_FEE_BP,
            max_organizer_fee_bp: caps::ORGANIZER_FEE_BP,
            max_fill_window_secs: caps::FILL_WINDOW_SECS,
            arbitration_sla_secs: caps::ARBITRATION_SLA_SECS,
            dispute_deposit_bp: caps::DISPUTE_DEPOSIT_BP,
            supplier_advance_bp: caps::ADVANCE_BP,
            basis_points: caps::BASIS_POINTS,
            supplier_tier_count: caps::SUPPLIER_TIER_COUNT,
            organizer_tier_count: caps::ORGANIZER_TIER_COUNT,
            trader_tier_count: caps::TRADER_TIER_COUNT,
            supplier_advance_tier_count: caps::SUPPLIER_ADVANCE_TIER_COUNT,
            max_attestors: MAX_ATTESTORS,
            max_arbiters: MAX_ARBITERS,
            max_categories: MAX_CATEGORIES,
            max_category_symbol_len: MAX_CATEGORY_SYMBOL_LEN,
        }
    }

    pub fn set_address(env: Env, key: Symbol, addr: Address) {
        require_admin(&env);
        let old: Option<Address> = env.storage().instance().get(&Key::Addr(key.clone()));
        env.storage().instance().set(&Key::Addr(key.clone()), &addr);
        bump_version(&env);
        emit(&env, C, events::ADDR_SET, key, (addr, old));
    }

    pub fn get_address(env: Env, key: Symbol) -> Address {
        env.storage()
            .instance()
            .get(&Key::Addr(key))
            .unwrap_or_else(|| panic_with_error!(&env, Error::AddressNotSet))
    }

    pub fn set_attestor(env: Env, a: Address, enabled: bool) {
        require_admin(&env);
        env.storage()
            .persistent()
            .set(&Key::Attestor(a.clone()), &enabled);

        let mut list: Vec<Address> = env
            .storage()
            .instance()
            .get(&Key::AttestorList)
            .unwrap_or_else(|| Vec::new(&env));

        let mut found_idx: Option<u32> = None;
        for i in 0..list.len() {
            if list.get(i).unwrap() == a {
                found_idx = Some(i);
                break;
            }
        }

        if enabled {
            if found_idx.is_none() {
                if list.len() >= MAX_ATTESTORS {
                    panic_with_error!(&env, Error::TooManyAttestors);
                }
                list.push_back(a);
                env.storage().instance().set(&Key::AttestorList, &list);
            }
        } else if let Some(idx) = found_idx {
            list.remove(idx);
            env.storage().instance().set(&Key::AttestorList, &list);
        }
        bump_version(&env);
    }
    pub fn is_attestor(env: Env, a: Address) -> bool {
        env.storage()
            .persistent()
            .get(&Key::Attestor(a))
            .unwrap_or(false)
    }
    pub fn attestors(env: Env) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&Key::AttestorList)
            .unwrap_or_else(|| Vec::new(&env))
    }

    pub fn set_arbiter(env: Env, a: Address, enabled: bool) {
        require_admin(&env);
        env.storage()
            .persistent()
            .set(&Key::Arbiter(a.clone()), &enabled);

        let mut list: Vec<Address> = env
            .storage()
            .instance()
            .get(&Key::ArbiterList)
            .unwrap_or_else(|| Vec::new(&env));

        let mut found_idx: Option<u32> = None;
        for i in 0..list.len() {
            if list.get(i).unwrap() == a {
                found_idx = Some(i);
                break;
            }
        }

        if enabled {
            if found_idx.is_none() {
                if list.len() >= MAX_ARBITERS {
                    panic_with_error!(&env, Error::TooManyArbiters);
                }
                list.push_back(a);
                env.storage().instance().set(&Key::ArbiterList, &list);
            }
        } else if let Some(idx) = found_idx {
            list.remove(idx);
            env.storage().instance().set(&Key::ArbiterList, &list);
        }
        bump_version(&env);
    }
    pub fn is_arbiter(env: Env, a: Address) -> bool {
        env.storage()
            .persistent()
            .get(&Key::Arbiter(a))
            .unwrap_or(false)
    }
    pub fn arbiters(env: Env) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&Key::ArbiterList)
            .unwrap_or_else(|| Vec::new(&env))
    }

    pub fn set_category(env: Env, cat: Symbol, allowed: bool) {
        require_admin(&env);
        if let Err(e) = validate_category_symbol(&cat) {
            panic_with_error!(&env, e);
        }
        env.storage()
            .persistent()
            .set(&Key::Category(cat.clone()), &allowed);

        let mut list: Vec<Symbol> = env
            .storage()
            .instance()
            .get(&Key::Categories)
            .unwrap_or_else(|| Vec::new(&env));

        let mut found_idx: Option<u32> = None;
        for i in 0..list.len() {
            if list.get(i).unwrap() == cat {
                found_idx = Some(i);
                break;
            }
        }

        if allowed {
            if found_idx.is_none() {
                if list.len() >= MAX_CATEGORIES {
                    panic_with_error!(&env, Error::TooManyCategories);
                }
                list.push_back(cat);
                env.storage().instance().set(&Key::Categories, &list);
            }
        } else if let Some(idx) = found_idx {
            list.remove(idx);
            env.storage().instance().set(&Key::Categories, &list);
        }
        bump_version(&env);
    }

    pub fn is_category_allowed(env: Env, cat: Symbol) -> bool {
        env.storage()
            .persistent()
            .get(&Key::Category(cat))
            .unwrap_or(false)
    }

    pub fn categories(env: Env) -> Vec<Symbol> {
        env.storage()
            .instance()
            .get(&Key::Categories)
            .unwrap_or_else(|| Vec::new(&env))
    }

    pub fn set_guardian(env: Env, g: Address) {
        require_admin(&env);
        env.storage().instance().set(&Key::Guardian, &g);
        bump_version(&env);
    }

    /// Scopes: "create", "commit", "accept", "all". Admin or guardian.
    /// Pausing never blocks refunds, expiry, failures, dispute timeouts or settlement.
    pub fn pause(env: Env, caller: Address, scope: Symbol) {
        caller.require_auth();
        let guardian: Option<Address> = env.storage().instance().get(&Key::Guardian);
        if caller != admin(&env) && Some(caller.clone()) != guardian {
            panic_with_error!(&env, Error::NotAdminOrGuardian);
        }
        let ledger = env.ledger().sequence();
        env.storage()
            .persistent()
            .set(&Key::Paused(scope.clone()), &true);
        bump_version(&env);
        emit(&env, C, events::PAUSED, scope, (caller, ledger));
    }

    pub fn unpause(env: Env, scope: Symbol) {
        require_admin(&env);
        let caller = admin(&env);
        let ledger = env.ledger().sequence();
        env.storage()
            .persistent()
            .set(&Key::Paused(scope.clone()), &false);
        bump_version(&env);
        emit(&env, C, events::UNPAUSED, scope, (caller, ledger));
    }

    pub fn is_paused(env: Env, scope: Symbol) -> bool {
        let get = |s: Symbol| {
            env.storage()
                .persistent()
                .get(&Key::Paused(s))
                .unwrap_or(false)
        };
        get(symbol_short!("all")) || get(scope)
    }

    /// Read-only: returns params and every pause-scope flag in one RPC call.
    pub fn snapshot(env: Env) -> ConfigSnapshot {
        let get_paused = |s: Symbol| -> bool {
            env.storage()
                .persistent()
                .get(&Key::Paused(s))
                .unwrap_or(false)
        };
        let paused_all = get_paused(symbol_short!("all"));
        ConfigSnapshot {
            params: env
                .storage()
                .instance()
                .get(&Key::Params)
                .unwrap_or_else(|| panic_with_error!(&env, Error::ParamsInvalid)),
            version: env
                .storage()
                .instance()
                .get(&Key::Version)
                .unwrap_or(0u32),
            paused_all,
            paused_create: paused_all || get_paused(symbol_short!("create")),
            paused_commit: paused_all || get_paused(symbol_short!("commit")),
            paused_accept: paused_all || get_paused(symbol_short!("accept")),
        }
    }

    pub fn upgrade(env: Env, wasm_hash: BytesN<32>) {
        require_admin(&env);
        env.deployer()
            .update_current_contract(soroban_sdk::ContractExecutable::Wasm(wasm_hash.clone()));
        emit(
            &env,
            C,
            events::UPGRADED,
            symbol_short!("config"),
            wasm_hash,
        );
    }

    pub fn propose_admin(env: Env, new_admin: Address) {
        require_admin(&env);
        env.storage()
            .instance()
            .set(&Key::ProposedAdmin, &new_admin);
        bump_version(&env);
        emit(
            &env,
            C,
            events::admin_proposed(&env),
            new_admin,
            admin(&env),
        );
    }

    pub fn accept_admin(env: Env) {
        let proposed: Address = env
            .storage()
            .instance()
            .get(&Key::ProposedAdmin)
            .unwrap_or_else(|| panic_with_error!(&env, Error::NoAdminProposal));
        proposed.require_auth();
        let old = admin(&env);
        env.storage().instance().set(&Key::Admin, &proposed);
        env.storage().instance().remove(&Key::ProposedAdmin);
        bump_version(&env);
        emit(&env, C, events::admin_changed(&env), proposed, old);
    }

    pub fn cancel_admin_proposal(env: Env) {
        require_admin(&env);
        env.storage().instance().remove(&Key::ProposedAdmin);
        bump_version(&env);
    }

    pub fn proposed_admin(env: Env) -> Option<Address> {
        env.storage().instance().get(&Key::ProposedAdmin)
    }
}

#[allow(dead_code)]
fn _unused(_: Vec<u32>) {}

#[cfg(test)]
mod test;
