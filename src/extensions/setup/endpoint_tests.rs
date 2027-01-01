//! Behavioural tests for offline endpoint validation.

use proptest::prelude::*;
use rstest::rstest;

use super::endpoint::validate_endpoint_url;
use super::error::EndpointRejection;
use super::model::MAX_ENDPOINT_URL_BYTES;

#[rstest]
#[case("https://mail.example.com/jmap/", "https://mail.example.com/jmap/")]
#[case("https://example.com", "https://example.com/")]
#[case("https://example.com:8443/base", "https://example.com:8443/base")]
#[case("https://8.8.8.8/jmap", "https://8.8.8.8/jmap")]
#[case("https://100.63.255.255/jmap", "https://100.63.255.255/jmap")]
#[case("https://100.128.0.0/jmap", "https://100.128.0.0/jmap")]
#[case("https://100.128.0.1/jmap", "https://100.128.0.1/jmap")]
#[case("https://198.17.255.255/jmap", "https://198.17.255.255/jmap")]
#[case("https://198.20.0.0/jmap", "https://198.20.0.0/jmap")]
#[case("https://198.20.0.1/jmap", "https://198.20.0.1/jmap")]
#[case("https://198.51.101.1/jmap", "https://198.51.101.1/jmap")]
#[case("https://203.0.114.1/jmap", "https://203.0.114.1/jmap")]
#[case(
    "https://[2606:4700:4700::1111]/jmap",
    "https://[2606:4700:4700::1111]/jmap"
)]
#[case("https://[2001:200::1]/jmap", "https://[2001:200::1]/jmap")]
#[case("https://[3fff:1000::1]/jmap", "https://[3fff:1000::1]/jmap")]
fn accepts_and_canonicalizes_public_https(#[case] raw: &str, #[case] canonical: &str) {
    let parsed = validate_endpoint_url(raw).expect("valid endpoint");

    assert_eq!(parsed.expose(), canonical);
}

#[rstest]
#[case("", EndpointRejection::Empty)]
#[case("   ", EndpointRejection::Empty)]
#[case("http://example.com", EndpointRejection::InsecureScheme)]
#[case("ftp://example.com", EndpointRejection::InsecureScheme)]
#[case("example.com/path", EndpointRejection::NotAbsolute)]
#[case(
    "https://user:pass@example.com",
    EndpointRejection::CredentialsNotAllowed
)]
#[case("https://user@example.com", EndpointRejection::CredentialsNotAllowed)]
#[case("https://example.com/?token=abc", EndpointRejection::QueryNotAllowed)]
#[case("https://example.com/#frag", EndpointRejection::FragmentNotAllowed)]
#[case("https://localhost/jmap", EndpointRejection::LocalHostname)]
#[case("https://mail.localhost/jmap", EndpointRejection::LocalHostname)]
#[case("https://printer.local/jmap", EndpointRejection::LocalHostname)]
#[case("https://service.internal/jmap", EndpointRejection::LocalHostname)]
#[case("https://intranet/jmap", EndpointRejection::LocalHostname)]
#[case("https://127.0.0.1/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://10.1.2.3/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://100.64.0.0/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://100.127.255.255/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://198.18.0.0/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://198.19.255.255/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://192.168.0.1/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://169.254.169.254/latest", EndpointRejection::NonPublicAddress)]
#[case("https://2130706433/jmap", EndpointRejection::NonPublicAddress)]
// IANA special-purpose blocks that are not globally reachable: IETF
// protocol assignments, the deprecated 6to4 relay anycast, IPv4/IPv6
// translation, discard-only, 6to4, Teredo, and IPv4-compatible forms.
#[case("https://192.0.0.8/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://192.88.99.1/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[64:ff9b::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[64:ff9b:1::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[100::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[2002::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[2001::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[2001:2::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[100:0:0:1::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[2001:10::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[2001:20::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[3fff::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[5f00::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://0x7f.1/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[fe80::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[fd00::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[fec0::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[4000::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[8000::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[2001:100::1]/jmap", EndpointRejection::NonPublicAddress)]
// Unspecified, multicast, reserved and broadcast IPv4 forms, the IPv6
// link-local multicast group, and IPv4-mapped and documentation IPv6.
#[case("https://0.0.0.0/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://224.0.0.1/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://240.0.0.1/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://255.255.255.255/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[ff02::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[::ffff:127.0.0.1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://[2001:db8::1]/jmap", EndpointRejection::NonPublicAddress)]
#[case("https://home.arpa/jmap", EndpointRejection::LocalHostname)]
#[case("https://home.arpa./jmap", EndpointRejection::LocalHostname)]
#[case("https://example.com\\@evil.com", EndpointRejection::InvalidCharacter)]
fn rejects_unsafe_endpoints(#[case] raw: &str, #[case] expected: EndpointRejection) {
    assert_eq!(validate_endpoint_url(raw), Err(expected));
}

#[test]
fn control_characters_are_rejected() {
    assert_eq!(
        validate_endpoint_url("https://example.com/\u{0007}"),
        Err(EndpointRejection::InvalidCharacter)
    );
    assert_eq!(
        validate_endpoint_url("https://example.com/a b"),
        Err(EndpointRejection::InvalidCharacter)
    );
}

#[test]
fn overlong_endpoints_are_rejected() {
    let raw = format!("https://example.com/{}", "a".repeat(9000));

    assert_eq!(validate_endpoint_url(&raw), Err(EndpointRejection::TooLong));
}

#[test]
fn endpoint_url_debug_is_redacted() {
    let parsed = validate_endpoint_url("https://mail.example.com/secret-path").expect("valid");
    let rendered = format!("{parsed:?}");

    assert_eq!(rendered, "EndpointUrl([REDACTED])");
    assert!(!rendered.contains("example.com"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    // The generated inputs vary the host's letter case, the port, and the
    // percent-encoding of the path, because those are the parts a canonical
    // form actually rewrites; a fixed lowercase host with an ASCII path
    // would never exercise the rewrite.
    #[test]
    fn canonicalization_is_idempotent(
        host in "[A-Za-z]{1,8}\\.[A-Za-z]{2,6}",
        port in prop::option::of(1u16..=65535),
        path in "/[a-zA-Z0-9%!_~.'()-]{0,40}",
    ) {
        let port = port.map(|port| format!(":{port}")).unwrap_or_default();
        let raw = format!("https://{host}{port}{path}");
        let Ok(first) = validate_endpoint_url(&raw) else {
            return Ok(());
        };
        let second = validate_endpoint_url(first.expose()).expect("canonical URL revalidates");

        prop_assert_eq!(first, second);
    }

    #[test]
    fn arbitrary_strings_never_panic(raw in ".*") {
        let outcome = std::panic::catch_unwind(|| validate_endpoint_url(&raw));
        prop_assert!(outcome.is_ok());
    }
}

#[test]
fn canonicalization_cannot_exceed_the_stored_bound() {
    // 3,000 two-byte characters stay under the raw bound but serialize to
    // roughly 18,000 percent-encoded bytes.
    let raw = format!("https://example.com/{}", "é".repeat(3_000));
    assert!(
        raw.len() < MAX_ENDPOINT_URL_BYTES,
        "input is under the bound"
    );

    assert_eq!(validate_endpoint_url(&raw), Err(EndpointRejection::TooLong));
}
