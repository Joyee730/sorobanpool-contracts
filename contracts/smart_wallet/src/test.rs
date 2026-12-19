extern crate std;

use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use p256::ecdsa::{signature::Signer, Signature as P256Sig, SigningKey};
use soroban_sdk::{
    testutils::{BytesN as _, Ledger},
    vec, Env, IntoVal,
};
use std::{format, vec::Vec as StdVec};

const UP_UV: u8 = 0x05;

struct Passkey {
    id: Bytes,
    sk: SigningKey,
}

impl Passkey {
    fn new(env: &Env, seed: u8) -> Self {
        let sk = SigningKey::from_slice(&[seed; 32]).unwrap();
        Passkey {
            id: Bytes::from_array(env, &[seed; 20]),
            sk,
        }
    }

    fn public_key(&self, env: &Env) -> BytesN<65> {
        let point = self.sk.verifying_key().to_encoded_point(false);
        BytesN::from_array(env, point.as_bytes().try_into().unwrap())
    }

    /// What a browser returns from navigator.credentials.get for `payload`, packaged as the contract expects.
    fn assert(&self, env: &Env, payload: &[u8; 32], flags: u8, kind: &str) -> Signature {
        let challenge = URL_SAFE_NO_PAD.encode(payload);
        let client = format!(
            r#"{{"type":"{kind}","challenge":"{challenge}","origin":"https://sorobanpool.app","crossOrigin":false}}"#
        );
        let mut auth_data = StdVec::from([0x11u8; 32]); // rpIdHash
        auth_data.push(flags);
        auth_data.extend_from_slice(&[0, 0, 0, 1]); // sign counter
        let client_hash = sha2_256(client.as_bytes());
        let mut msg = auth_data.clone();
        msg.extend_from_slice(&client_hash);
        // ES256: ECDSA over SHA-256(msg). The host rejects high-S, as browsers may produce; clients normalise.
        let sig: P256Sig = self.sk.sign(&msg);
        let sig = sig.normalize_s().unwrap_or(sig);
        Signature {
            credential_id: self.id.clone(),
            authenticator_data: Bytes::from_slice(env, &auth_data),
            client_data: Bytes::from_slice(env, client.as_bytes()),
            signature: BytesN::from_array(env, &sig.to_bytes().into()),
        }
    }

    /// Alternate high-S form of the assertion signature for malleability testing.
    fn assert_high_s(&self, env: &Env, payload: &[u8; 32], flags: u8, kind: &str) -> Signature {
        let mut sig = self.assert(env, payload, flags, kind);
        // Order n for secp256r1:
        // 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551
        let order = [
            0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2,
            0xfc, 0x63, 0x25, 0x51,
        ];
        let sig_bytes: [u8; 64] = sig.signature.to_array();
        let mut r = [0u8; 32];
        let mut s = [0u8; 32];
        r.copy_from_slice(&sig_bytes[..32]);
        s.copy_from_slice(&sig_bytes[32..]);

        // s_high = order - s
        let mut s_high = [0u8; 32];
        let mut borrow = 0i16;
        for i in (0..32).rev() {
            let diff = (order[i] as i16) - (s[i] as i16) - borrow;
            if diff < 0 {
                s_high[i] = (diff + 256) as u8;
                borrow = 1;
            } else {
                s_high[i] = diff as u8;
                borrow = 0;
            }
        }

        let mut high_bytes = [0u8; 64];
        high_bytes[..32].copy_from_slice(&r);
        high_bytes[32..].copy_from_slice(&s_high);
        sig.signature = BytesN::from_array(env, &high_bytes);
        sig
    }
}

fn sha2_256(data: &[u8]) -> [u8; 32] {
    let env = Env::default();
    env.crypto()
        .sha256(&Bytes::from_slice(&env, data))
        .to_array()
}

fn setup() -> (Env, Address, Passkey) {
    let env = Env::default();
    let pk = Passkey::new(&env, 7);
    let id = env.register(SmartWallet, (pk.id.clone(), pk.public_key(&env)));
    (env, id, pk)
}

fn check(env: &Env, wallet: &Address, payload: &BytesN<32>, sig: Signature) -> Result<(), Error> {
    env.try_invoke_contract_check_auth::<Error>(wallet, payload, sig.into_val(env), &vec![env])
        .map_err(|e| match e {
            Ok(err) => err,
            Err(_) => Error::UnknownSigner, // host-level failure (bad signature, failed WebAuthn check)
        })
}

fn host_rejects(env: &Env, wallet: &Address, payload: &BytesN<32>, sig: Signature) -> bool {
    env.try_invoke_contract_check_auth::<Error>(wallet, payload, sig.into_val(env), &vec![env])
        .is_err()
}

use soroban_sdk::Address;

#[test]
fn a_valid_passkey_assertion_authorises() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(check(&env, &wallet, &payload, sig), Ok(()));
}

#[test]
fn an_assertion_for_a_different_payload_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let other = BytesN::<32>::random(&env);
    let sig = pk.assert(&env, &other.to_array(), UP_UV, "webauthn.get");
    assert!(host_rejects(&env, &wallet, &payload, sig));
}

#[test]
fn a_signature_from_an_unregistered_key_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let attacker = Passkey::new(&env, 9);
    // Claims the victim's credential id but signs with another key.
    let mut sig = attacker.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    sig.credential_id = pk.id.clone();
    assert!(host_rejects(&env, &wallet, &payload, sig));
    // Unknown credential id altogether.
    let sig = attacker.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(
        check(&env, &wallet, &payload, sig),
        Err(Error::UnknownSigner)
    );
}

#[test]
fn user_verification_is_required() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let present_only = pk.assert(&env, &payload.to_array(), 0x01, "webauthn.get");
    assert!(host_rejects(&env, &wallet, &payload, present_only));
}

#[test]
fn a_registration_ceremony_cannot_be_replayed_as_an_assertion() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let create = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.create");
    assert!(host_rejects(&env, &wallet, &payload, create));
}

#[test]
fn malformed_client_data_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let mut sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    sig.client_data = Bytes::from_slice(&env, b"{");
    assert!(host_rejects(&env, &wallet, &payload, sig));
}

#[test]
fn tampered_authenticator_data_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let mut sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    sig.authenticator_data.set(36, 9); // bump the counter after signing
    assert!(host_rejects(&env, &wallet, &payload, sig));
}

#[test]
fn signers_can_be_added_and_removed_but_never_the_last() {
    let (env, wallet, pk) = setup();
    let c = SmartWalletClient::new(&env, &wallet);
    assert_eq!(c.signer_count(), 1);
    assert_eq!(c.public_key(&pk.id), Some(pk.public_key(&env)));

    // Management calls need the account's own authorisation.
    let phone2 = Passkey::new(&env, 8);
    assert!(c
        .try_add_signer(&phone2.id, &phone2.public_key(&env))
        .is_err());

    env.mock_all_auths();
    c.add_signer(&phone2.id, &phone2.public_key(&env));
    assert_eq!(c.signer_count(), 2);
    assert!(c
        .try_add_signer(&phone2.id, &phone2.public_key(&env))
        .is_err()); // duplicate
    env.ledger()
        .set_sequence_number(env.ledger().sequence() + DEFAULT_ACTIVATION_DELAY_LEDGERS);
    let payload = BytesN::<32>::random(&env);
    let sig = phone2.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(check(&env, &wallet, &payload, sig), Ok(()));

    c.remove_signer(&pk.id);
    assert_eq!(c.signer_count(), 1);
    assert_eq!(c.public_key(&pk.id), None);
    assert_eq!(
        c.try_remove_signer(&phone2.id),
        Err(Ok(Error::LastSigner.into()))
    );
    assert_eq!(
        c.try_remove_signer(&pk.id),
        Err(Ok(Error::UnknownSigner.into()))
    );
}

#[test]
fn added_signers_wait_for_activation_and_can_be_removed() {
    let (env, wallet, _pk) = setup();
    let c = SmartWalletClient::new(&env, &wallet);
    env.mock_all_auths();
    c.set_activation_delay(&10);
    let phone2 = Passkey::new(&env, 8);
    c.add_signer(&phone2.id, &phone2.public_key(&env));
    let payload = BytesN::<32>::random(&env);
    let sig = phone2.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(
        check(&env, &wallet, &payload, sig.clone()),
        Err(Error::SignerNotActive)
    );
    c.remove_signer(&phone2.id);
    assert_eq!(c.signer_count(), 1);

    c.add_signer(&phone2.id, &phone2.public_key(&env));
    env.ledger()
        .set_sequence_number(env.ledger().sequence() + 10);
    assert_eq!(check(&env, &wallet, &payload, sig), Ok(()));
}

#[test]
fn add_signer_rejects_duplicate_credential_id() {
    let (env, wallet, _pk) = setup();
    let c = SmartWalletClient::new(&env, &wallet);
    env.mock_all_auths();

    let phone2 = Passkey::new(&env, 8);
    // First add with a new id succeeds.
    c.add_signer(&phone2.id, &phone2.public_key(&env));
    assert_eq!(c.signer_count(), 2);

    // Second add with the same credential id is rejected.
    assert_eq!(
        c.try_add_signer(&phone2.id, &phone2.public_key(&env)),
        Err(Ok(Error::SignerExists.into()))
    );
    // Count must not have changed.
    assert_eq!(c.signer_count(), 2);

    // A different id still succeeds.
    let phone3 = Passkey::new(&env, 9);
    c.add_signer(&phone3.id, &phone3.public_key(&env));
    assert_eq!(c.signer_count(), 3);
}

#[test]
fn signer_limits() {
    let (env, wallet, _pk) = setup();
    let c = SmartWalletClient::new(&env, &wallet);
    env.mock_all_auths();
    for seed in 10..(10 + MAX_SIGNERS as u8 - 1) {
        let p = Passkey::new(&env, seed);
        c.add_signer(&p.id, &p.public_key(&env));
    }
    let extra = Passkey::new(&env, 99);
    assert_eq!(
        c.try_add_signer(&extra.id, &extra.public_key(&env)),
        Err(Ok(Error::TooManySigners.into()))
    );
    assert_eq!(
        c.try_remove_signer(&Bytes::new(&env)),
        Err(Ok(Error::BadCredentialId.into()))
    );
}

#[test]
fn signature_malleability_high_s_is_rejected_and_cannot_replay() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);

    // 1. Normal (low-S) signature verifies successfully
    let low_sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(check(&env, &wallet, &payload, low_sig.clone()), Ok(()));

    // 2. High-S alternate form of the same signature is rejected by the host verifier
    let high_sig = pk.assert_high_s(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert!(host_rejects(&env, &wallet, &payload, high_sig.clone()));

    // 3. Replay protection is independent of signature bytes:
    // Even if an attacker presents an alternate malleated signature, it cannot authorize
    // another action/payload, because Soroban authentication binds to invocation payloads and nonces.
    let next_payload = BytesN::<32>::random(&env);
    assert!(host_rejects(&env, &wallet, &next_payload, low_sig));
    assert!(host_rejects(&env, &wallet, &next_payload, high_sig));
}

/// Minimal contract that asks `who` to authorise, so the host runs the wallet's `__check_auth` through the real
/// authorisation path (nonce bookkeeping included), which `try_invoke_contract_check_auth` does not exercise.
mod gate {
    use soroban_sdk::{contract, contractimpl, Address, Env};

    #[contract]
    pub struct Gate;

    #[contractimpl]
    impl Gate {
        pub fn act(_env: Env, who: Address) {
            who.require_auth();
        }
    }
}

/// A passkey-signed Soroban authorisation entry for `Gate::act(wallet)` under `nonce`.
fn signed_entry(
    env: &Env,
    wallet: &Address,
    gate: &Address,
    pk: &Passkey,
    nonce: i64,
) -> soroban_sdk::xdr::SorobanAuthorizationEntry {
    use soroban_sdk::xdr::{
        HashIdPreimage, HashIdPreimageSorobanAuthorization, InvokeContractArgs, Limits, ScAddress,
        ScSymbol, ScVal, SorobanAddressCredentials, SorobanAuthorizationEntry,
        SorobanAuthorizedFunction, SorobanAuthorizedInvocation, SorobanCredentials, WriteXdr,
    };
    use soroban_sdk::{TryFromVal, TryIntoVal};

    let expiration = env.ledger().sequence() + 1_000;
    let invocation = SorobanAuthorizedInvocation {
        function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
            contract_address: ScAddress::from(gate),
            function_name: ScSymbol("act".try_into().unwrap()),
            args: std::vec![ScVal::from(wallet)].try_into().unwrap(),
        }),
        sub_invocations: Default::default(),
    };
    let preimage = HashIdPreimage::SorobanAuthorization(HashIdPreimageSorobanAuthorization {
        network_id: env.ledger().network_id().to_array().into(),
        nonce,
        signature_expiration_ledger: expiration,
        invocation: invocation.clone(),
    });
    let payload = sha2_256(&preimage.to_xdr(Limits::none()).unwrap());
    let sig = pk.assert(env, &payload, UP_UV, "webauthn.get");
    let sig_val: soroban_sdk::Val = sig.try_into_val(env).unwrap();
    SorobanAuthorizationEntry {
        credentials: SorobanCredentials::Address(SorobanAddressCredentials {
            address: ScAddress::from(wallet),
            nonce,
            signature_expiration_ledger: expiration,
            signature: ScVal::try_from_val(env, &sig_val).unwrap(),
        }),
        root_invocation: invocation,
    }
}

/// Replay protection comes from the host, not the wallet: the nonce is part of the signed payload and the host
/// records it as used on first authorisation (ADR 0006, "Signature malleability and replay protection").
#[test]
fn replaying_an_authorisation_payload_fails_and_a_fresh_nonce_succeeds() {
    let (env, wallet, pk) = setup();
    let gate = env.register(gate::Gate, ());
    let client = gate::GateClient::new(&env, &gate);

    let first = signed_entry(&env, &wallet, &gate, &pk, 1);
    env.set_auths(core::slice::from_ref(&first));
    client.act(&wallet);

    // Same entry, same nonce, same valid passkey assertion: rejected.
    env.set_auths(&[first]);
    assert!(client.try_act(&wallet).is_err());

    // The same call signed under a fresh nonce is a new payload and is accepted.
    let fresh = signed_entry(&env, &wallet, &gate, &pk, 2);
    env.set_auths(&[fresh]);
    client.act(&wallet);
}

/// The nonce is committed inside the payload the passkey signs, so an assertion made for one nonce cannot be
/// reused with a different one to dodge the replay check.
#[test]
fn an_assertion_cannot_be_moved_to_a_different_nonce() {
    use soroban_sdk::xdr::SorobanCredentials;

    let (env, wallet, pk) = setup();
    let gate = env.register(gate::Gate, ());
    let client = gate::GateClient::new(&env, &gate);

    let mut entry = signed_entry(&env, &wallet, &gate, &pk, 1);
    if let SorobanCredentials::Address(c) = &mut entry.credentials {
        c.nonce = 2;
    }
    env.set_auths(&[entry]);
    assert!(client.try_act(&wallet).is_err());
}

// --- Issue #343: public_key returns the right state for unknown, pending, and active signers ---

/// `public_key` returns `None` for a credential id that was never registered.
#[test]
fn public_key_unknown_signer_returns_none() {
    let (env, wallet, _pk) = setup();
    let c = SmartWalletClient::new(&env, &wallet);
    let unknown_id = Bytes::from_array(&env, &[0xFFu8; 20]);
    assert_eq!(c.public_key(&unknown_id), None);
}

/// A signer that has been added but whose activation ledger has not yet been reached is still stored
/// (public_key returns Some) but `__check_auth` rejects it with `SignerNotActive`.
#[test]
fn public_key_pending_signer_is_some_but_check_auth_rejects() {
    let (env, wallet, _pk) = setup();
    let c = SmartWalletClient::new(&env, &wallet);
    env.mock_all_auths();
    c.set_activation_delay(&100);
    let phone2 = Passkey::new(&env, 8);
    c.add_signer(&phone2.id, &phone2.public_key(&env));

    // Signer is stored — public_key returns Some — before it becomes active.
    assert_eq!(c.public_key(&phone2.id), Some(phone2.public_key(&env)));

    // But __check_auth rejects it as not yet active.
    let payload = BytesN::<32>::random(&env);
    let sig = phone2.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(
        check(&env, &wallet, &payload, sig),
        Err(Error::SignerNotActive)
    );
}

/// Once the activation ledger is reached, public_key returns Some and __check_auth succeeds.
#[test]
fn public_key_active_signer_is_returned_and_check_auth_passes() {
    let (env, wallet, _pk) = setup();
    let c = SmartWalletClient::new(&env, &wallet);
    env.mock_all_auths();
    c.set_activation_delay(&50);
    let phone2 = Passkey::new(&env, 8);
    c.add_signer(&phone2.id, &phone2.public_key(&env));
    env.ledger()
        .set_sequence_number(env.ledger().sequence() + 50);

    assert_eq!(c.public_key(&phone2.id), Some(phone2.public_key(&env)));

    let payload = BytesN::<32>::random(&env);
    let sig = phone2.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(check(&env, &wallet, &payload, sig), Ok(()));
}

// --- Issue #345: authenticator data length checks ---

/// Authenticator data shorter than the WebAuthn minimum (37 bytes: 32 rpIdHash + 1 flags + 4 signCount)
/// must be rejected without panicking unexpectedly.
#[test]
fn truncated_authenticator_data_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let mut sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    // Truncate to 10 bytes — well below the 37-byte minimum.
    let truncated: std::vec::Vec<u8> = sig.authenticator_data.iter().take(10).collect();
    sig.authenticator_data = Bytes::from_slice(&env, &truncated);
    assert!(host_rejects(&env, &wallet, &payload, sig));
}

/// Authenticator data that is one byte short of the minimum (36 bytes) is also rejected.
#[test]
fn one_byte_short_authenticator_data_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let mut sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    // 36 bytes — one below the 37-byte minimum.
    let truncated: std::vec::Vec<u8> = sig.authenticator_data.iter().take(36).collect();
    sig.authenticator_data = Bytes::from_slice(&env, &truncated);
    assert!(host_rejects(&env, &wallet, &payload, sig));
}

/// Oversized authenticator data (extra trailing bytes appended after valid data) is rejected because
/// the signature was made over the original bytes; the extra bytes change the signed message.
#[test]
fn oversized_authenticator_data_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let mut sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    // Append 100 extra bytes — the signature no longer covers this data.
    let mut oversized: std::vec::Vec<u8> = sig.authenticator_data.iter().collect();
    oversized.extend_from_slice(&[0xABu8; 100]);
    sig.authenticator_data = Bytes::from_slice(&env, &oversized);
    assert!(host_rejects(&env, &wallet, &payload, sig));
}

/// Valid authenticator data (exactly as produced by a browser) passes verification.
#[test]
fn valid_authenticator_data_passes() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(check(&env, &wallet, &payload, sig), Ok(()));
}

// --- Issue #346: WebAuthn origin and RP id mismatch checks ---

/// A signature produced for a different origin is rejected.  The origin is embedded in the
/// client_data JSON; changing it after signing invalidates the signature over client_data.
#[test]
fn wrong_origin_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    // Build a signature with a wrong origin in client_data.
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.to_array());
    let wrong_origin_client = std::format!(
        r#"{{"type":"webauthn.get","challenge":"{challenge}","origin":"https://evil.example.com","crossOrigin":false}}"#
    );
    let mut sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    sig.client_data = Bytes::from_slice(&env, wrong_origin_client.as_bytes());
    // The signature was computed over the correct client_data hash; swapping client_data breaks it.
    assert!(host_rejects(&env, &wallet, &payload, sig));
}

/// A signature produced with a different RP id hash in authenticator_data is rejected.
/// The rpIdHash occupies the first 32 bytes of authenticator_data and is part of the signed message.
#[test]
fn wrong_rp_id_hash_is_rejected() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let mut sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    // Overwrite the first 32 bytes (rpIdHash) with a different value.
    let mut auth_bytes: std::vec::Vec<u8> = sig.authenticator_data.iter().collect();
    for b in auth_bytes.iter_mut().take(32) {
        *b = b.wrapping_add(1);
    }
    sig.authenticator_data = Bytes::from_slice(&env, &auth_bytes);
    // Altering authenticator_data changes the signed message so the signature is now invalid.
    assert!(host_rejects(&env, &wallet, &payload, sig));
}

/// The correct origin and RP id hash together produce a valid, accepted assertion.
#[test]
fn correct_origin_and_rp_id_hash_are_accepted() {
    let (env, wallet, pk) = setup();
    let payload = BytesN::<32>::random(&env);
    let sig = pk.assert(&env, &payload.to_array(), UP_UV, "webauthn.get");
    assert_eq!(check(&env, &wallet, &payload, sig), Ok(()));
}
