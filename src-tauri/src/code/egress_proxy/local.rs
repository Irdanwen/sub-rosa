//! This machine's own networks, read again at every judgment (the network
//! changes): an address public by its range may still be this machine, or
//! a neighbour on its link, when the home or office network hands out
//! global IPv6 (or public IPv4) addresses. A name that resolves there is
//! refused like a private one (ADR-0127, addendum of the security review).

use std::net::IpAddr;

/// One network of an interface: its address and its prefix length.
pub(crate) type Network = (IpAddr, u8);

/// Whether `ip` is an address of one of `networks`, or on the same link
/// (inside its prefix). IPv4 is compared with IPv4, IPv6 with IPv6.
pub(crate) fn on_a_local_link(ip: IpAddr, networks: &[Network]) -> bool {
    networks
        .iter()
        .any(|(network, prefix)| match (ip, network) {
            (IpAddr::V4(ip), IpAddr::V4(network)) => {
                same_prefix(&ip.octets(), &network.octets(), *prefix)
            }
            (IpAddr::V6(ip), IpAddr::V6(network)) => {
                same_prefix(&ip.octets(), &network.octets(), *prefix)
            }
            _ => false,
        })
}

fn same_prefix(a: &[u8], b: &[u8], prefix: u8) -> bool {
    let bits = usize::from(prefix).min(a.len() * 8);
    let (whole, rest) = (bits / 8, bits % 8);
    if a[..whole] != b[..whole] {
        return false;
    }
    if rest == 0 {
        return true;
    }
    let mask = 0xffu8 << (8 - rest);
    a[whole] & mask == b[whole] & mask
}

/// The prefix length a netmask says (its leading ones).
fn prefix_of(mask: &[u8]) -> u8 {
    let mut ones = 0u8;
    for byte in mask {
        let leading = byte.leading_ones() as u8;
        ones += leading;
        if leading < 8 {
            break;
        }
    }
    ones
}

/// Every IPv4 and IPv6 network of this machine's interfaces (`getifaddrs`).
/// An error when they cannot be read: the caller refuses.
#[cfg(unix)]
pub(crate) fn networks() -> std::io::Result<Vec<Network>> {
    let mut first: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs(3) fills `first` with a list the caller frees with
    // freeifaddrs(3), done below on every path.
    if unsafe { libc::getifaddrs(&mut first) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut found = Vec::new();
    let mut entry = first;
    while !entry.is_null() {
        // SAFETY: `entry` is a node of the list getifaddrs returned, alive
        // until freeifaddrs; its address and mask pointers are null or
        // point to sockaddrs of the family they say.
        unsafe {
            let address = (*entry).ifa_addr;
            let mask = (*entry).ifa_netmask;
            if !address.is_null() {
                match i32::from((*address).sa_family) {
                    libc::AF_INET => {
                        let ip = (*address.cast::<libc::sockaddr_in>())
                            .sin_addr
                            .s_addr
                            .to_ne_bytes();
                        let prefix = if mask.is_null() {
                            32
                        } else {
                            prefix_of(
                                &(*mask.cast::<libc::sockaddr_in>())
                                    .sin_addr
                                    .s_addr
                                    .to_ne_bytes(),
                            )
                        };
                        found.push((IpAddr::from(ip), prefix));
                    }
                    libc::AF_INET6 => {
                        let ip = (*address.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr;
                        let prefix = if mask.is_null() {
                            128
                        } else {
                            prefix_of(&(*mask.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr)
                        };
                        found.push((IpAddr::from(ip), prefix));
                    }
                    _ => {}
                }
            }
            entry = (*entry).ifa_next;
        }
    }
    // SAFETY: the list getifaddrs returned, freed once.
    unsafe { libc::freeifaddrs(first) };
    if found.is_empty() {
        return Err(std::io::Error::other("no interface address could be read"));
    }
    Ok(found)
}

/// Without `getifaddrs` the interfaces cannot be read: the caller refuses.
#[cfg(not(unix))]
pub(crate) fn networks() -> std::io::Result<Vec<Network>> {
    Err(std::io::Error::other("interfaces are read on Unix only"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn an_address_of_an_interface_or_its_link_is_local() {
        let networks = vec![(ip("2a01:e0a:1:2::5"), 64), (ip("82.64.10.7"), 24)];
        assert!(on_a_local_link(ip("2a01:e0a:1:2::5"), &networks));
        assert!(on_a_local_link(ip("2a01:e0a:1:2:aaaa::99"), &networks));
        assert!(on_a_local_link(ip("82.64.10.200"), &networks));
        assert!(!on_a_local_link(ip("2a01:e0a:1:3::5"), &networks));
        assert!(!on_a_local_link(ip("2606:4700:4700::1111"), &networks));
        assert!(!on_a_local_link(ip("82.64.11.1"), &networks));
        assert!(!on_a_local_link(ip("140.82.112.3"), &networks));
        assert_eq!(prefix_of(&[255, 255, 255, 0]), 24);
        assert_eq!(prefix_of(&[255, 255, 254, 0]), 23);
        assert_eq!(prefix_of(&[255; 16]), 128);
    }

    #[cfg(unix)]
    #[test]
    fn this_machines_interfaces_are_read_and_include_the_loopback() {
        let networks = networks().unwrap();
        assert!(
            networks.iter().any(|(ip, _)| ip.is_loopback()),
            "{networks:?}"
        );
        assert!(on_a_local_link(ip("127.0.0.1"), &networks));
    }
}
