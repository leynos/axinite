//! Fixed Ed25519 interoperability vectors independent of Dalek signing code.

use pretty_assertions::assert_eq;
use rstest::rstest;

use crate::channels::wasm::signature::verify_discord_signature;

// Generated and verified with OpenSSL 3.5.8, using the public test seed from
// RFC 8032 section 7.1, TEST 1. This is a published fixture, not a secret.
// PKCS#8 DER: 302e020100300506032b657004220420 followed by that 32-byte seed.
// Message bytes: b"1234567890test body content".
// Reproduce with: openssl pkeyutl -sign -rawin -inkey key.der -keyform DER -in message
// Keep the signature fixed: signing at test time would let a shared signer and
// verifier defect masquerade as interoperability.
const PUBLIC_KEY: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
const SIGNATURE: &str = concat!(
    "e077ca71d35e97ad31d3c0530ba421eb33a3e36e82528d4a52ca1affd9ce7f58b7ef4",
    "aca0eb68375476d41c4e07e70cb86090f9859c067b47dc62f691ae7530d",
);

#[rstest]
#[case("1234567890", b"test body content", true)]
#[case("1234567890", b"tampered body content", false)]
#[case("1234567891", b"test body content", false)]
fn fixed_openssl_signature_preserves_message_binding(
    #[case] timestamp: &str,
    #[case] body: &[u8],
    #[case] expected: bool,
) {
    // Both timestamps are fresh: the altered timestamp must fail cryptographic
    // verification, rather than being rejected by the staleness check.
    assert_eq!(
        verify_discord_signature(PUBLIC_KEY, SIGNATURE, timestamp, body, 1_234_567_890),
        expected,
    );
}
