//! Which addresses the proxy never opens, whatever the run's list says.
//!
//! A positive rule, not a list of bad ranges: an IPv4 address passes only
//! outside every special-purpose block (RFC 6890 and its successors), an
//! IPv6 address only inside global unicast (`2000::/3`) and outside the
//! blocks of it that carry an IPv4 address or are not routed. An address
//! that embeds an IPv4 one (mapped, compatible, NAT64, 6to4) is judged by
//! the IPv4 address it carries; Teredo hides its own, so it is refused.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Why an address is refused: the word a ledger row and a card carry.
pub(crate) fn refused(ip: IpAddr) -> Option<&'static str> {
    match ip {
        IpAddr::V4(ip) => refused_v4(ip),
        IpAddr::V6(ip) => refused_v6(ip),
    }
}

fn refused_v4(ip: Ipv4Addr) -> Option<&'static str> {
    let [a, b, c, _] = ip.octets();
    let reason = match (a, b, c) {
        (0, _, _) => "unspecified",
        (127, _, _) => "loopback",
        // The cloud metadata service lives here (169.254.169.254).
        (169, 254, _) => "link-local",
        (10, _, _) | (192, 168, _) => "private",
        (172, b, _) if (16..32).contains(&b) => "private",
        // Shared address space: carrier NAT, and the addresses of a
        // private overlay network on this machine.
        (100, b, _) if (64..128).contains(&b) => "private",
        (192, 0, 0) | (192, 0, 2) | (198, 51, 100) | (203, 0, 113) | (192, 88, 99) => "reserved",
        (198, b, _) if b == 18 || b == 19 => "reserved",
        (a, _, _) if a >= 224 => "reserved",
        _ => return None,
    };
    Some(reason)
}

fn refused_v6(ip: Ipv6Addr) -> Option<&'static str> {
    let segments = ip.segments();
    // `::ffff:a.b.c.d` (mapped) and `::a.b.c.d` (compatible, deprecated):
    // the IPv4 address decides. `::` and `::1` fall in the second.
    if segments[..5] == [0, 0, 0, 0, 0] && (segments[5] == 0xffff || segments[5] == 0) {
        if segments[5] == 0 && segments[6] == 0 {
            return Some(if segments[7] == 1 {
                "loopback"
            } else {
                "unspecified"
            });
        }
        return refused_v4(embedded(segments[6], segments[7])).or(Some("ipv4-in-ipv6"));
    }
    // NAT64 (`64:ff9b::/96`, `64:ff9b:1::/48`): a gateway turns it into the
    // IPv4 address it carries.
    if segments[0] == 0x64 && segments[1] == 0xff9b {
        return refused_v4(embedded(segments[6], segments[7])).or(Some("ipv4-in-ipv6"));
    }
    // 6to4 (`2002::/16`): the IPv4 address is in the second and third
    // segments.
    if segments[0] == 0x2002 {
        return refused_v4(embedded(segments[1], segments[2])).or(Some("ipv4-in-ipv6"));
    }
    // Teredo (`2001::/32`) carries an obfuscated IPv4 address and a relay.
    if segments[0] == 0x2001 && segments[1] == 0 {
        return Some("ipv4-in-ipv6");
    }
    // The special-purpose blocks inside `2000::/3` (IANA IPv6
    // Special-Purpose Address Registry): the IETF protocol assignments
    // (`2001::/23`: benchmarking, ORCHID, AMT and the rest), documentation
    // (`2001:db8::/32`, `3fff::/20`, RFC 9637) and SRv6 SIDs (`5f00::/16`,
    // RFC 9602). Refused whole, over-approximating (D13).
    if segments[0] == 0x2001 && segments[1] < 0x0200 {
        return Some("reserved");
    }
    if segments[0] == 0x2001 && segments[1] == 0x0db8 {
        return Some("reserved");
    }
    if (segments[0] == 0x3fff && segments[1] < 0x1000) || segments[0] == 0x5f00 {
        return Some("reserved");
    }
    // Global unicast only: link-local (`fe80::/10`), unique local
    // (`fc00::/7`, where a cloud's metadata `fd00:ec2::254` lives),
    // multicast and every unassigned block are outside `2000::/3`.
    if segments[0] & 0xe000 != 0x2000 {
        return Some(match segments[0] {
            s if s & 0xffc0 == 0xfe80 => "link-local",
            s if s & 0xfe00 == 0xfc00 => "private",
            _ => "reserved",
        });
    }
    None
}

fn embedded(high: u16, low: u16) -> Ipv4Addr {
    let [a, b] = high.to_be_bytes();
    let [c, d] = low.to_be_bytes();
    Ipv4Addr::new(a, b, c, d)
}
