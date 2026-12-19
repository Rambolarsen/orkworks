use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;

const NOW: u64 = 1_800_000_000;
fn signed(time: u64, entries: serde_json::Value) -> Vec<u8> {
    let key = SigningKey::from_bytes(&[7; 32]);
    let bytes =
        serde_json::to_vec(&json!({"scope":SCOPE, "issuedAt":time, "entries":entries})).unwrap();
    serde_json::to_vec(&json!({"payload":STANDARD.encode(&bytes),"signature":STANDARD.encode(key.sign(&bytes).to_bytes())})).unwrap()
}

#[test]
fn only_fresh_exact_measurements_survive_refresh() {
    let key = SigningKey::from_bytes(&[7; 32]).verifying_key();
    let entries = json!([[[0, 177, 4], "ab".repeat(32)]]);
    let valid = signed(NOW, entries.clone());
    let initial = verify(&valid, &key, NOW, None).unwrap();
    assert!(initial.matches([0, 177, 4], &[0xab; 32], NOW));
    assert!(!initial.matches([0, 177, 4], &[0xac; 32], NOW));
    assert!(!initial.matches([0, 177, 3], &[0xab; 32], NOW));
    assert!(!initial.matches([0, 177, 4], &[0xab; 32], NOW + TTL));
    assert!(verify(&valid, &key, NOW + TTL, None).is_err());
    assert!(verify(&valid, &key, NOW - 1, None).is_err());
    assert!(verify(&valid, &key, NOW, Some(&initial)).is_ok());
    assert!(verify(&signed(NOW - 1, entries), &key, NOW, Some(&initial)).is_err());
    let changed = json!([[[0, 177, 4], "aa".repeat(32)]]);
    for ts in [NOW, NOW + 1] {
        assert!(verify(&signed(ts, changed.clone()), &key, NOW + 1, Some(&initial)).is_err());
    }
    assert!(verify(
        &valid,
        &SigningKey::from_bytes(&[8; 32]).verifying_key(),
        NOW,
        None
    )
    .is_err());
    assert!(verify(&vec![0; MAX_BYTES + 1], &key, NOW, None).is_err());
}

#[test]
fn reject_ambiguous_or_invalid_entries_even_with_valid_signature() {
    let key = SigningKey::from_bytes(&[7; 32]).verifying_key();
    let a = json!([[0, 177, 4], "ab".repeat(32)]);
    let b = json!([[0, 177, 5], "ac".repeat(32)]);
    for entries in [
        json!([]),
        json!([a, a]),
        json!([b, a]),
        json!([[[0, 1, 0], "bad"]]),
        json!([[[0, 0, 1], "AA".repeat(32)]]),
    ] {
        assert!(verify(&signed(NOW, entries), &key, NOW, None).is_err());
    }
}

#[test]
fn node_signed_feed_reaches_cache_and_failed_refresh_keeps_the_last_good_list() {
    let script = r#"
        import {generateKeyPairSync} from 'node:crypto';
        import {extend,signList} from './scripts/codex-catalog.mjs';
        const {publicKey,privateKey} = generateKeyPairSync('ed25519');
        const payload = extend(null, [[[0,177,4],'ab'.repeat(32)]], 1800000000);
        console.log(publicKey.export({format:'der',type:'spki'}).toString('base64'));
        console.log(signList(payload,privateKey));
    "#;
    let result = std::process::Command::new("node")
        .args(["--input-type=module", "-e", script])
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap();
    assert!(result.status.success());
    let text = String::from_utf8(result.stdout).unwrap();
    let (pin, bytes) = text.trim().split_once('\n').unwrap();
    let key = VerifyingKey::from_public_key_der(&STANDARD.decode(pin).unwrap()).unwrap();
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("catalog");
    let accepted = publish(&dir, &key, bytes.as_bytes(), NOW).unwrap();
    assert!(accepted.matches([0, 177, 4], &[0xab; 32], NOW));
    assert!(publish(&dir, &key, b"invalid", NOW + 1).is_err());
    assert_eq!(
        cached(&Owner::acquire(&dir).unwrap(), &key).unwrap(),
        Some(accepted)
    );
}

#[tokio::test]
async fn repeated_refreshes_reuse_valid_cache_and_never_extend_expiry() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("catalog");
    let key = SigningKey::from_bytes(&[7; 32]).verifying_key();
    let now = time().unwrap();
    let entries = json!([[[0, 177, 4], "ab".repeat(32)]]);
    let bytes = signed(now - 86400, entries.clone());
    let mut retry = None;
    refresh_with(&dir, &key, &mut retry, async { Ok(bytes) })
        .await
        .unwrap();
    refresh_with(&dir, &key, &mut retry, async {
        panic!("redundant download")
    })
    .await
    .unwrap();
    retry = None;
    refresh_with(&dir, &key, &mut retry, async { Err(()) })
        .await
        .unwrap();
    let owner = Owner::acquire(&dir).unwrap();
    owner
        .write(&cache_name(&key), &signed(now - TTL, entries))
        .unwrap();
    drop(owner);
    assert!(
        refresh_with(&dir, &key, &mut retry, async { panic!("retry too early") })
            .await
            .is_err()
    );
}

#[test]
fn reviewed_key_rotation_starts_a_separate_cache() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("catalog");
    let original = SigningKey::from_bytes(&[7; 32]).verifying_key();
    let rotated = SigningKey::from_bytes(&[8; 32]).verifying_key();
    let bytes = signed(NOW, json!([[[0, 177, 4], "ab".repeat(32)]]));
    let first = publish(&dir, &original, &bytes, NOW).unwrap();
    let owner = Owner::acquire(&dir).unwrap();
    assert_eq!(cached(&owner, &rotated).unwrap(), None);
    assert_eq!(cached(&owner, &original).unwrap(), Some(first));
    assert!(authenticate(&bytes, &rotated).is_err());
}

pub(in crate::privacy_authority) fn fixture_catalog(version: [u32; 3], byte: u8) -> Catalog {
    let key = SigningKey::from_bytes(&[7; 32]).verifying_key();
    let now = time().unwrap();
    verify(
        &signed(now, json!([[version, hex::encode([byte; 32])]])),
        &key,
        now,
        None,
    )
    .unwrap()
}

#[test]
fn admission_requires_current_signed_measurements() {
    use crate::privacy_authority::codex_updates::{Candidate, Prefix};
    let version = [0, 178, 0];
    let current = fixture_catalog(version, 7);
    assert!(Candidate::checked(&current, Prefix::Homebrew, version, &[7; 32]).is_some());
    assert!(Candidate::checked(&current, Prefix::Homebrew, version, &[8; 32]).is_none());
    assert!(Candidate::checked(&current, Prefix::Homebrew, [0, 178, 1], &[7; 32]).is_none());
    let old = signed(
        time().unwrap() - TTL,
        json!([[version, hex::encode([7; 32])]]),
    );
    let expired = authenticate(&old, &SigningKey::from_bytes(&[7; 32]).verifying_key()).unwrap();
    assert!(Candidate::checked(&expired, Prefix::Homebrew, version, &[7; 32]).is_none());
}
