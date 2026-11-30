//! Offline endpoint validation.
//!
//! Validation never resolves DNS, opens a socket, or contacts the provider.
//! It inspects the submitted text and any IP literal directly, so a
//! declaration cannot make the gateway probe a private network.

use url::{Host, Url};

use super::error::EndpointRejection;
use super::model::{ENDPOINT_VALIDATION_POLICY_VERSION, EndpointUrl, MAX_ENDPOINT_URL_BYTES};

/// Parse and validate an absolute HTTPS endpoint URL.
///
/// Rules, in order:
///
/// 1. The value must be non-empty and within [`MAX_ENDPOINT_URL_BYTES`].
/// 2. It must not contain control characters, whitespace, or backslashes.
/// 3. It must parse as an absolute URL with the `https` scheme.
/// 4. It must carry a host, and no userinfo, query, or fragment.
/// 5. The host must not be a local-only name or a non-public IP literal.
///
/// The returned value is canonical: parsing its exposed form again yields an
/// identical value.
pub fn validate_endpoint_url(raw: &str) -> Result<EndpointUrl, EndpointRejection> {
    let url = parse_and_check_shape(raw)?;
    check_host(&url)?;
    let canonical = url.to_string();
    // Percent-encoding can make the canonical form longer than the input, so
    // enforce the bound on what is actually stored.
    if canonical.len() > MAX_ENDPOINT_URL_BYTES {
        return Err(EndpointRejection::TooLong);
    }
    Ok(EndpointUrl::from_canonical(canonical))
}

/// Reject a value that cannot be a confidential HTTPS endpoint before parsing.
fn parse_and_check_shape(raw: &str) -> Result<Url, EndpointRejection> {
    if raw.trim().is_empty() {
        return Err(EndpointRejection::Empty);
    }
    if raw.len() > MAX_ENDPOINT_URL_BYTES {
        return Err(EndpointRejection::TooLong);
    }
    if raw.chars().any(is_forbidden_character) {
        return Err(EndpointRejection::InvalidCharacter);
    }

    let url = Url::parse(raw).map_err(|error| match error {
        url::ParseError::RelativeUrlWithoutBase => EndpointRejection::NotAbsolute,
        _ => EndpointRejection::Malformed,
    })?;
    check_scheme_and_components(&url)?;
    Ok(url)
}

/// Whether a character cannot appear in a submitted endpoint URL.
///
/// Control characters and whitespace could smuggle a second value past a
/// reviewer, and a backslash is rewritten by some parsers before the host is
/// examined, so all three are refused before parsing.
fn is_forbidden_character(character: char) -> bool {
    character.is_control() || character.is_whitespace() || character == '\\'
}

/// Reject a non-HTTPS scheme and any component that could leak or confuse.
fn check_scheme_and_components(url: &Url) -> Result<(), EndpointRejection> {
    if url.scheme() != "https" {
        return Err(EndpointRejection::InsecureScheme);
    }
    if url.host().is_none() {
        return Err(EndpointRejection::MissingHost);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(EndpointRejection::CredentialsNotAllowed);
    }
    if url.query().is_some() {
        return Err(EndpointRejection::QueryNotAllowed);
    }
    if url.fragment().is_some() {
        return Err(EndpointRejection::FragmentNotAllowed);
    }
    Ok(())
}

/// Reject a host that is local-only or not publicly routable.
fn check_host(url: &Url) -> Result<(), EndpointRejection> {
    let rejection = match url.host() {
        Some(Host::Domain(domain)) => domain_rejection(domain),
        Some(Host::Ipv4(address)) => address_rejection(is_public_ipv4(address)),
        Some(Host::Ipv6(address)) => address_rejection(is_public_ipv6(address)),
        None => Some(EndpointRejection::MissingHost),
    };
    match rejection {
        Some(rejection) => Err(rejection),
        None => Ok(()),
    }
}

/// The rejection for a hostname, when it names a local-only destination.
fn domain_rejection(domain: &str) -> Option<EndpointRejection> {
    if is_local_hostname(domain) {
        Some(EndpointRejection::LocalHostname)
    } else {
        None
    }
}

/// The rejection for an address literal that is not publicly routable.
fn address_rejection(is_public: bool) -> Option<EndpointRejection> {
    if is_public {
        None
    } else {
        Some(EndpointRejection::NonPublicAddress)
    }
}

/// Validation policy version applied to newly stored bindings.
pub fn validation_policy_version() -> u16 {
    ENDPOINT_VALIDATION_POLICY_VERSION
}

fn is_local_hostname(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return true;
    }
    if !host.contains('.') {
        // Single-label names resolve through local search domains.
        return true;
    }
    [
        "localhost",
        "local",
        "localdomain",
        "internal",
        "home.arpa",
        "lan",
    ]
    .iter()
    .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

fn is_public_ipv4(address: std::net::Ipv4Addr) -> bool {
    let octets = address.octets();
    let routable = !is_local_ipv4(address) && !is_special_use_ipv4(address);
    // 0.0.0.0/8 "this network" and 240.0.0.0/4 reserved.
    routable && octets[0] != 0 && octets[0] < 240
}

fn is_local_ipv4(address: std::net::Ipv4Addr) -> bool {
    address.is_private() || address.is_loopback() || address.is_link_local()
}

fn is_special_use_ipv4(address: std::net::Ipv4Addr) -> bool {
    address.is_broadcast()
        || address.is_documentation()
        || address.is_unspecified()
        || address.is_multicast()
        || is_shared_or_benchmark_ipv4(address.octets())
}

// Special-purpose IPv4 ranges the IANA registry does not list as globally
// reachable. Rejecting a whole block is deliberately conservative: an exotic
// address is not worth a confidentiality exception.
fn is_shared_or_benchmark_ipv4(octets: [u8; 4]) -> bool {
    is_nat_or_benchmark_ipv4(octets) || is_ietf_or_relay_ipv4(octets)
}

// 100.64.0.0/10 carrier-grade NAT and 198.18.0.0/15 benchmarking.
fn is_nat_or_benchmark_ipv4(octets: [u8; 4]) -> bool {
    let carrier_grade_nat = octets[0] == 100 && (64..=127).contains(&octets[1]);
    let benchmarking = octets[0] == 198 && matches!(octets[1], 18 | 19);
    carrier_grade_nat || benchmarking
}

// 192.0.0.0/24 IETF protocol assignments and 192.88.99.0/24 6to4 relay.
fn is_ietf_or_relay_ipv4(octets: [u8; 4]) -> bool {
    let ietf_assignments = octets[..3] == [192, 0, 0];
    let six_to_four_relay = octets[..3] == [192, 88, 99];
    ietf_assignments || six_to_four_relay
}

fn is_public_ipv6(address: std::net::Ipv6Addr) -> bool {
    let segments = address.segments();
    let routable = !address.is_loopback()
        && !address.is_unspecified()
        && !address.is_multicast()
        && !is_unique_local_or_link_local(segments)
        && !is_reserved_ipv6(segments);
    routable
        && !is_documentation_ipv6(segments)
        && !is_translation_or_tunnel_ipv6(segments)
        && embedded_ipv4_is_public(address)
}

// Ranges whose global reachability the IANA registry denies or deprecates:
// IPv4/IPv6 translation (64:ff9b::/96, 64:ff9b:1::/48), discard-only
// 100::/64, the 100:0:0:1::/64 IPv4 dummy prefix, 6to4 (2002::/16),
// Teredo (2001::/32), IPv4-compatible ::/96, benchmarking (2001:2::/48),
// ORCHID (2001:10::/28, 2001:20::/28), documentation (3fff::/20), and
// SRv6 SIDs (5f00::/16). Rejecting these is conservative for a confidential
// endpoint.
fn is_translation_or_tunnel_ipv6(segments: [u16; 8]) -> bool {
    is_translation_ipv6(segments) || is_tunnel_ipv6(segments)
}

// 64:ff9b::/96 and 64:ff9b:1::/48 translation, discard-only 100::/64, and
// the 100:0:0:1::/64 IPv4 dummy prefix.
fn is_translation_ipv6(segments: [u16; 8]) -> bool {
    let translation = segments[0] == 0x0064 && segments[1] == 0xff9b;
    let discard = segments[..4] == [0x0100, 0, 0, 0];
    let ipv4_dummy = segments[..4] == [0x0100, 0, 0, 1];
    translation || discard || ipv4_dummy
}

// 6to4 2002::/16, Teredo 2001::/32, deprecated IPv4-compatible ::/96,
// benchmarking 2001:2::/48, ORCHID 2001:10::/28 and 2001:20::/28,
// documentation 3fff::/20, and SRv6 SIDs 5f00::/16.
fn is_tunnel_ipv6(segments: [u16; 8]) -> bool {
    is_relay_ipv6(segments) || is_special_purpose_ipv6(segments) || is_srv6(segments)
}

// 6to4 2002::/16, Teredo 2001::/32, and IPv4-compatible ::/96.
fn is_relay_ipv6(segments: [u16; 8]) -> bool {
    let six_to_four = segments[0] == 0x2002;
    let teredo = segments[..2] == [0x2001, 0];
    let v4_compatible = segments[..6] == [0, 0, 0, 0, 0, 0];
    six_to_four || teredo || v4_compatible
}

// Benchmarking 2001:2::/48, ORCHID 2001:10::/28 and 2001:20::/28, and
// documentation 3fff::/20.
fn is_special_purpose_ipv6(segments: [u16; 8]) -> bool {
    is_benchmarking_ipv6(segments) || is_orchid(segments) || is_3fff_documentation(segments)
}

fn is_benchmarking_ipv6(segments: [u16; 8]) -> bool {
    segments[..3] == [0x2001, 0x0002, 0]
}

fn is_orchid(segments: [u16; 8]) -> bool {
    segments[0] == 0x2001 && matches!(segments[1] & 0xfff0, 0x0010 | 0x0020)
}

fn is_3fff_documentation(segments: [u16; 8]) -> bool {
    segments[0] == 0x3fff && segments[1] & 0xf000 == 0
}

fn is_srv6(segments: [u16; 8]) -> bool {
    segments[0] == 0x5f00
}

// Global unicast is 2000::/3 (2000:: through 3fff::). Everything else is
// reserved by the IANA registry, including deprecated site-local fec0::/10
// and the unassigned 4000::/3 and 8000::/3 blocks. The 2001::/23 IETF
// protocol-assignment block is rejected as a whole: most of it is not
// globally reachable, and the few anycast exceptions are not worth a
// confidentiality exception.
fn is_reserved_ipv6(segments: [u16; 8]) -> bool {
    let not_global_unicast = segments[0] & 0xe000 != 0x2000;
    let ietf_assignments = segments[0] == 0x2001 && segments[1] < 0x0200;
    not_global_unicast || ietf_assignments
}

// Unique local fc00::/7 and link-local fe80::/10.
fn is_unique_local_or_link_local(segments: [u16; 8]) -> bool {
    let unique_local = segments[0] & 0xfe00 == 0xfc00;
    let link_local = segments[0] & 0xffc0 == 0xfe80;
    unique_local || link_local
}

// Documentation 2001:db8::/32.
fn is_documentation_ipv6(segments: [u16; 8]) -> bool {
    segments[0] == 0x2001 && segments[1] == 0x0db8
}

// An embedded IPv4 address must itself be public.
fn embedded_ipv4_is_public(address: std::net::Ipv6Addr) -> bool {
    match address.to_ipv4_mapped().or_else(|| address.to_ipv4()) {
        Some(embedded) => is_public_ipv4(embedded),
        None => true,
    }
}
