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
