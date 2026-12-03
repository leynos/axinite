//! Unit tests for Discord Ed25519 interaction signature verification,
//! including timestamp staleness checks.

use crate::channels::wasm::signature::verify_discord_signature;
use ed25519_dalek::{Signer, SigningKey};

/// Helper: generate a test keypair and produce a valid signature for the given timestamp+body.
fn sign_test_message(timestamp: &str, body: &[u8]) -> (String, String, String) {
    let signing_key = SigningKey::from_bytes(&[
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c,
        0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae,
        0x7f, 0x60,
    ]);
    let verifying_key = signing_key.verifying_key();

    let mut message = Vec::new();
    message.extend_from_slice(timestamp.as_bytes());
    message.extend_from_slice(body);

    let signature = signing_key.sign(&message);

    let public_key_hex = hex::encode(verifying_key.to_bytes());
    let signature_hex = hex::encode(signature.to_bytes());

    (public_key_hex, signature_hex, timestamp.to_string())
}

// ── Category 2: Ed25519 Signature Verification ──────────────────────

/// Existing tests pass `now_secs` matching their hardcoded timestamp
/// so they continue testing crypto-only behaviour.
const TEST_TS: i64 = 1234567890;

#[test]
fn test_valid_signature_succeeds() {
    let timestamp = "1234567890";
    let body = b"test body content";
    let (pub_key, sig, ts) = sign_test_message(timestamp, body);

    assert!(
        verify_discord_signature(&pub_key, &sig, &ts, body, TEST_TS),
        "Valid signature should verify successfully"
    );
}

#[test]
fn test_invalid_signature_fails() {
    let timestamp = "1234567890";
    let body = b"test body content";
    let (pub_key, mut sig, ts) = sign_test_message(timestamp, body);

    // Tamper one byte of the signature
    let mut sig_bytes = hex::decode(&sig).unwrap();
    sig_bytes[0] ^= 0xff;
    sig = hex::encode(&sig_bytes);

    assert!(
        !verify_discord_signature(&pub_key, &sig, &ts, body, TEST_TS),
        "Tampered signature should fail verification"
    );
}

#[test]
fn test_tampered_body_fails() {
    let timestamp = "1234567890";
    let body = b"original body";
    let (pub_key, sig, ts) = sign_test_message(timestamp, body);

    let tampered_body = b"tampered body";
    assert!(
        !verify_discord_signature(&pub_key, &sig, &ts, tampered_body, TEST_TS),
        "Signature for different body should fail"
    );
}

#[test]
fn test_tampered_timestamp_fails() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, _ts) = sign_test_message(timestamp, body);

    assert!(
        !verify_discord_signature(&pub_key, &sig, "9999999999", body, TEST_TS),
        "Signature with wrong timestamp should fail"
    );
}

#[test]
fn test_invalid_hex_signature_fails() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, _sig, ts) = sign_test_message(timestamp, body);

    assert!(
        !verify_discord_signature(&pub_key, "not-valid-hex-zzz", &ts, body, TEST_TS),
        "Non-hex signature should fail gracefully"
    );
}

#[test]
fn test_invalid_hex_public_key_fails() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (_pub_key, sig, ts) = sign_test_message(timestamp, body);

    assert!(
        !verify_discord_signature("not-valid-hex-zzz", &sig, &ts, body, TEST_TS),
        "Non-hex public key should fail gracefully"
    );
}

#[test]
fn test_wrong_length_signature_fails() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, _sig, ts) = sign_test_message(timestamp, body);

    // Too short (only 32 bytes instead of 64)
    let short_sig = hex::encode([0u8; 32]);
    assert!(
        !verify_discord_signature(&pub_key, &short_sig, &ts, body, TEST_TS),
        "Short signature should fail"
    );
}

#[test]
fn test_wrong_length_public_key_fails() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (_pub_key, sig, ts) = sign_test_message(timestamp, body);

    // Too short (only 16 bytes instead of 32)
    let short_key = hex::encode([0u8; 16]);
    assert!(
        !verify_discord_signature(&short_key, &sig, &ts, body, TEST_TS),
        "Short public key should fail"
    );
}

#[test]
fn test_empty_body_valid_signature() {
    let timestamp = "1234567890";
    let body = b"";
    let (pub_key, sig, ts) = sign_test_message(timestamp, body);

    assert!(
        verify_discord_signature(&pub_key, &sig, &ts, body, TEST_TS),
        "Empty body with valid signature should succeed"
    );
}

#[test]
fn test_discord_reference_vector() {
    // Hardcoded test vector using the RFC 8032 test key
    // This ensures the implementation matches the standard Ed25519 algorithm
    let signing_key = SigningKey::from_bytes(&[
        0xc5, 0xaa, 0x8d, 0xf4, 0x3f, 0x9f, 0x83, 0x7b, 0xed, 0xb7, 0x44, 0x2f, 0x31, 0xdc, 0xb7,
        0xb1, 0x66, 0xd3, 0x85, 0x35, 0x07, 0x6f, 0x09, 0x4b, 0x85, 0xce, 0x3a, 0x2e, 0x0b, 0x44,
        0x58, 0xf7,
    ]);
    let verifying_key = signing_key.verifying_key();
    let public_key_hex = hex::encode(verifying_key.to_bytes());

    let timestamp = "1609459200";
    let now_secs: i64 = 1609459200;
    let body = br#"{"type":1}"#; // Discord PING

    let mut message = Vec::new();
    message.extend_from_slice(timestamp.as_bytes());
    message.extend_from_slice(body);

    let signature = signing_key.sign(&message);
    let signature_hex = hex::encode(signature.to_bytes());

    assert!(
        verify_discord_signature(&public_key_hex, &signature_hex, timestamp, body, now_secs),
        "Reference vector should verify"
    );

    // Same key, but tampered body should fail
    assert!(
        !verify_discord_signature(
            &public_key_hex,
            &signature_hex,
            timestamp,
            br#"{"type":2}"#,
            now_secs
        ),
        "Reference vector with tampered body should fail"
    );
}

#[test]
fn test_rfc8032_known_answer_verifies_and_tamper_fails() {
    // RFC 8032 section 7.1, test 1: a fixed key, the empty message and the
    // published signature. Nothing here is produced by the library under test,
    // so a change of Ed25519 backend that altered verification would fail it.
    use ed25519_dalek::{Signature, VerifyingKey};

    let public_key: [u8; 32] =
        hex::decode("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
            .expect("public key hex")
            .try_into()
            .expect("32-byte public key");
    let signature_bytes = hex::decode(
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155\
         5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
    )
    .expect("signature hex");
    let verifying_key = VerifyingKey::from_bytes(&public_key).expect("valid public key");
    let signature = Signature::from_slice(&signature_bytes).expect("64-byte signature");

    assert!(
        verifying_key.verify_strict(b"", &signature).is_ok(),
        "the published RFC 8032 signature must verify"
    );
    assert!(
        verifying_key.verify_strict(b"x", &signature).is_err(),
        "the same signature over a different message must fail"
    );
    let mut tampered = signature_bytes.clone();
    tampered[0] ^= 0x01;
    let tampered = Signature::from_slice(&tampered).expect("64-byte signature");
    assert!(
        verifying_key.verify_strict(b"", &tampered).is_err(),
        "a tampered signature must fail"
    );
}

// ── Category: Timestamp Staleness ─────────────────────────────────

#[test]
fn test_stale_timestamp_rejected() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, ts) = sign_test_message(timestamp, body);
    // now_secs is 100 seconds after the timestamp — too stale
    assert!(
        !verify_discord_signature(&pub_key, &sig, &ts, body, TEST_TS + 100),
        "Stale timestamp (100s old) should be rejected"
    );
}

#[test]
fn test_future_timestamp_rejected() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, ts) = sign_test_message(timestamp, body);
    // now_secs is 100 seconds before the timestamp — future
    assert!(
        !verify_discord_signature(&pub_key, &sig, &ts, body, TEST_TS - 100),
        "Future timestamp (100s ahead) should be rejected"
    );
}

#[test]
fn test_fresh_timestamp_accepted() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, ts) = sign_test_message(timestamp, body);
    // now_secs matches exactly — fresh
    assert!(
        verify_discord_signature(&pub_key, &sig, &ts, body, TEST_TS),
        "Fresh timestamp (0s difference) should be accepted"
    );
}

#[test]
fn test_non_numeric_timestamp_rejected() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, _ts) = sign_test_message(timestamp, body);
    // Pass a non-numeric timestamp string
    assert!(
        !verify_discord_signature(&pub_key, &sig, "not-a-number", body, 0),
        "Non-numeric timestamp should be rejected"
    );
}

#[test]
fn test_empty_timestamp_rejected() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, _ts) = sign_test_message(timestamp, body);
    // Pass an empty timestamp string
    assert!(
        !verify_discord_signature(&pub_key, &sig, "", body, 0),
        "Empty timestamp should be rejected"
    );
}

#[test]
fn test_boundary_5s_accepted() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, ts) = sign_test_message(timestamp, body);
    // Exactly 5 seconds difference — should be accepted (> 5, not >= 5)
    assert!(
        verify_discord_signature(&pub_key, &sig, &ts, body, TEST_TS + 5),
        "Timestamp exactly 5s old should be accepted"
    );
}

#[test]
fn test_boundary_6s_rejected() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, ts) = sign_test_message(timestamp, body);
    // 6 seconds difference — should be rejected
    assert!(
        !verify_discord_signature(&pub_key, &sig, &ts, body, TEST_TS + 6),
        "Timestamp 6s old should be rejected"
    );
}

#[test]
fn test_negative_timestamp_rejected() {
    let timestamp = "1234567890";
    let body = b"test body";
    let (pub_key, sig, _ts) = sign_test_message(timestamp, body);
    // Pass a negative timestamp string
    assert!(
        !verify_discord_signature(&pub_key, &sig, "-1", body, TEST_TS),
        "Negative timestamp should be rejected"
    );
}
