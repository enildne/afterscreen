//! What kind of link carries the connection (decides the stream path on the receiver).

use afterscreen_protocol::messages::LinkKind;
use std::ffi::CStr;
use std::net::IpAddr;
use std::path::Path;

/// The interface that owns `local`, if any.
pub fn interface_of(local: IpAddr) -> Option<String> {
    let mut found = None;
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return None;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let a = &*cur;
            if !a.ifa_addr.is_null() {
                let ip = match (*a.ifa_addr).sa_family as i32 {
                    libc::AF_INET => {
                        let s = &*(a.ifa_addr as *const libc::sockaddr_in);
                        Some(IpAddr::from(s.sin_addr.s_addr.to_ne_bytes()))
                    }
                    libc::AF_INET6 => {
                        let s = &*(a.ifa_addr as *const libc::sockaddr_in6);
                        Some(IpAddr::from(s.sin6_addr.s6_addr))
                    }
                    _ => None,
                };
                if ip == Some(local) {
                    found = Some(CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned());
                    break;
                }
            }
            cur = a.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    found
}

pub fn kind_of_interface(name: &str) -> LinkKind {
    let base = Path::new("/sys/class/net").join(name);
    if name == "lo" {
        LinkKind::Loopback
    } else if base.join("wireless").exists() || base.join("phy80211").exists() {
        LinkKind::Wifi
    } else if base.join("device").exists() {
        LinkKind::Ethernet
    } else {
        LinkKind::Unsupported
    }
}

/// Link kind of the interface that carries a connection whose local end is `local`.
pub fn kind_of(local: IpAddr) -> (LinkKind, Option<String>) {
    match interface_of(local) {
        Some(n) => (kind_of_interface(&n), Some(n)),
        None => (LinkKind::Unsupported, None),
    }
}

/// Whether `ip` is on a subnet one of our interfaces is in (address and netmask), so a connection to it
/// goes straight out of that interface. Decided without sending anything: the receiver counts even a bare
/// connect as the start of a session.
pub fn on_local_subnet(ip: std::net::Ipv4Addr) -> bool {
    let target = u32::from(ip);
    let mut found = false;
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return false;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let a = &*cur;
            if !a.ifa_addr.is_null() && !a.ifa_netmask.is_null() && (*a.ifa_addr).sa_family as i32 == libc::AF_INET
                && a.ifa_flags & (libc::IFF_UP as u32) != 0 && a.ifa_flags & (libc::IFF_LOOPBACK as u32) == 0 {
                let addr = u32::from_be((*(a.ifa_addr as *const libc::sockaddr_in)).sin_addr.s_addr);
                let mask = u32::from_be((*(a.ifa_netmask as *const libc::sockaddr_in)).sin_addr.s_addr);
                if mask != 0 && addr & mask == target & mask {
                    found = true;
                    break;
                }
            }
            cur = a.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_is_not_a_subnet_we_can_reach_through_a_nic() {
        assert!(!on_local_subnet(std::net::Ipv4Addr::new(127, 0, 0, 1)));
    }

    #[test]
    fn an_address_of_this_machines_own_subnet_is_on_it() {
        // Any up, non-loopback IPv4 interface address is on its own subnet.
        let own = (1..=254u8).map(|h| std::net::Ipv4Addr::new(192, 168, 50, h)).chain((1..=254u8).map(|h| std::net::Ipv4Addr::new(169, 254, 1, h)))
            .filter(|ip| on_local_subnet(*ip)).count();
        // Either this machine is on one of those networks (then many hosts match) or on neither (none match).
        assert!(own == 0 || own > 100, "{own}");
    }
}
