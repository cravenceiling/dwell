//! The host's network interfaces, as `if_addrs::get_if_addrs` lists them.

#[cfg(not(target_vendor = "apple"))]
pub(super) fn list() -> std::io::Result<Vec<if_addrs::Interface>> {
    if_addrs::get_if_addrs()
}

#[cfg(target_vendor = "apple")]
pub(super) use apple::list;

// if-addrs calls `if_nametoindex` once per address, and on Apple platforms that runs a whole
// `getifaddrs` of its own. Discovery lists interfaces several times a second, so this reads each
// index from the interface's `AF_LINK` entry in the same list instead.
#[cfg(target_vendor = "apple")]
mod apple {
    use std::collections::HashMap;
    use std::ffi::CStr;
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use if_addrs::{IfAddr, IfOperStatus, Ifv4Addr, Ifv6Addr, Interface};

    struct List(*mut libc::ifaddrs);

    impl Drop for List {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a successful `getifaddrs` and is freed only here.
            unsafe { libc::freeifaddrs(self.0) }
        }
    }

    pub(in super::super) fn list() -> io::Result<Vec<Interface>> {
        let mut head = std::ptr::null_mut();
        // SAFETY: `head` is a valid out pointer; on success it holds a list we now own.
        if unsafe { libc::getifaddrs(&mut head) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let list = List(head);
        // SAFETY: the list stays alive until `list` drops, after `from_list` has copied
        // everything it needs out of it.
        Ok(unsafe { from_list(list.0) })
    }

    /// # Safety
    /// `head` is null or the head of a live `ifaddrs` list in the layout `getifaddrs` returns.
    pub(super) unsafe fn from_list(head: *const libc::ifaddrs) -> Vec<Interface> {
        let mut entries = Vec::new();
        let mut next = head;
        // SAFETY: by the caller's contract every `ifa_next` is null or points to a live entry.
        while let Some(entry) = unsafe { next.as_ref() } {
            entries.push(entry);
            next = entry.ifa_next;
        }
        let mut indexes = HashMap::new();
        for entry in &entries {
            if family(entry.ifa_addr) == Some(libc::AF_LINK) {
                // SAFETY: an `AF_LINK` address is a `sockaddr_dl`, and `getifaddrs` aligns the
                // addresses it returns. `ifa_name` is a NUL-terminated string in the list.
                let (name, index) = unsafe {
                    (
                        CStr::from_ptr(entry.ifa_name),
                        (*entry.ifa_addr.cast::<libc::sockaddr_dl>()).sdl_index,
                    )
                };
                // `if_nametoindex` takes the first matching entry.
                indexes.entry(name).or_insert(u32::from(index));
            }
        }
        let mut interfaces = Vec::new();
        for entry in entries {
            let broadcast = || {
                if entry.ifa_flags & libc::IFF_BROADCAST as u32 != 0 {
                    ip(entry.ifa_dstaddr)
                } else {
                    None
                }
            };
            // mdns-sd turns on if-addrs' `link-local` feature, so link-local addresses are kept
            // here too. The test against the crate fails if that ever changes.
            let addr = match ip(entry.ifa_addr) {
                None => continue,
                Some(IpAddr::V4(ip)) => {
                    let netmask = match self::ip(entry.ifa_netmask) {
                        Some(IpAddr::V4(netmask)) => netmask,
                        _ => Ipv4Addr::UNSPECIFIED,
                    };
                    IfAddr::V4(Ifv4Addr {
                        ip,
                        netmask,
                        prefixlen: u32::from(netmask).count_ones() as u8,
                        broadcast: match broadcast() {
                            Some(IpAddr::V4(broadcast)) => Some(broadcast),
                            _ => None,
                        },
                    })
                }
                Some(IpAddr::V6(ip)) => {
                    let netmask = match self::ip(entry.ifa_netmask) {
                        Some(IpAddr::V6(netmask)) => netmask,
                        _ => Ipv6Addr::UNSPECIFIED,
                    };
                    IfAddr::V6(Ifv6Addr {
                        ip,
                        netmask,
                        prefixlen: u128::from(netmask).count_ones() as u8,
                        broadcast: match broadcast() {
                            Some(IpAddr::V6(broadcast)) => Some(broadcast),
                            _ => None,
                        },
                    })
                }
            };
            // SAFETY: `ifa_name` is a NUL-terminated string in the live list.
            let name = unsafe { CStr::from_ptr(entry.ifa_name) };
            interfaces.push(Interface {
                name: name.to_string_lossy().into_owned(),
                addr,
                // `if_nametoindex` returns 0 for a name without an `AF_LINK` entry.
                index: indexes.get(name).copied().filter(|&index| index != 0),
                oper_status: if entry.ifa_flags & libc::IFF_RUNNING as u32 != 0 {
                    IfOperStatus::Up
                } else {
                    IfOperStatus::Unknown
                },
                is_p2p: entry.ifa_flags & libc::IFF_POINTOPOINT as u32 != 0,
            });
        }
        interfaces
    }

    fn family(addr: *const libc::sockaddr) -> Option<i32> {
        // SAFETY: a non-null address in a live `ifaddrs` list starts with a `sockaddr` header.
        unsafe { addr.as_ref() }.map(|addr| i32::from(addr.sa_family))
    }

    fn ip(addr: *const libc::sockaddr) -> Option<IpAddr> {
        match family(addr)? {
            libc::AF_INET => {
                let addr: libc::sockaddr_in = copy(addr);
                Some(IpAddr::V4(Ipv4Addr::from(
                    addr.sin_addr.s_addr.to_ne_bytes(),
                )))
            }
            libc::AF_INET6 => {
                let addr: libc::sockaddr_in6 = copy(addr);
                Some(IpAddr::V6(Ipv6Addr::from(addr.sin6_addr.s6_addr)))
            }
            _ => None,
        }
    }

    /// Netmasks come back truncated to their nonzero bytes (`sa_len` 5 for a /8), so copy
    /// only `sa_len` bytes and leave the rest zero instead of reading past the record.
    fn copy<T>(addr: *const libc::sockaddr) -> T {
        // SAFETY: `T` is a plain C sockaddr type, for which all-zero bytes are valid.
        let mut out: T = unsafe { std::mem::zeroed() };
        // SAFETY: the caller checked that `addr` is non-null, and a sockaddr in a live
        // `ifaddrs` list holds at least `sa_len` readable bytes. The copy is bytewise, so
        // alignment doesn't matter.
        unsafe {
            let len = usize::from((*addr).sa_len).min(std::mem::size_of::<T>());
            std::ptr::copy_nonoverlapping(addr.cast::<u8>(), (&raw mut out).cast::<u8>(), len);
        }
        out
    }
}

#[cfg(all(test, target_vendor = "apple"))]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use if_addrs::{IfAddr, Interface};

    fn sorted(mut interfaces: Vec<Interface>) -> Vec<Interface> {
        interfaces.sort_by_cached_key(|interface| format!("{interface:?}"));
        interfaces
    }

    #[test]
    fn listing_matches_if_addrs() {
        // An address can change between the two listings, so allow a retry.
        for attempt in 0..3 {
            let ours = sorted(super::list().unwrap());
            let crate_ = sorted(if_addrs::get_if_addrs().unwrap());
            assert!(!ours.is_empty());
            if ours == crate_ || attempt == 2 {
                assert_eq!(ours, crate_);
                return;
            }
        }
    }

    #[test]
    fn address_without_a_link_layer_entry_has_no_index() {
        // SAFETY: these are plain C structures for which all-zero bytes are valid.
        let (mut v4, mut v4_mask, mut link, mut v6, mut tunnel, mut named, mut wired) = unsafe {
            (
                std::mem::zeroed::<libc::sockaddr_in>(),
                std::mem::zeroed::<libc::sockaddr_in>(),
                std::mem::zeroed::<libc::sockaddr_dl>(),
                std::mem::zeroed::<libc::sockaddr_in6>(),
                std::mem::zeroed::<libc::ifaddrs>(),
                std::mem::zeroed::<libc::ifaddrs>(),
                std::mem::zeroed::<libc::ifaddrs>(),
            )
        };
        v4.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
        v4.sin_family = libc::AF_INET as u8;
        v4.sin_addr.s_addr = u32::from_ne_bytes([192, 168, 1, 2]);
        // Truncated the way the kernel stores a /24: `sin_len` 7 stops before the last
        // address byte, so the 255 written there must read back as 0.
        v4_mask.sin_len = 7;
        v4_mask.sin_family = libc::AF_INET as u8;
        v4_mask.sin_addr.s_addr = u32::from_ne_bytes([255, 255, 255, 255]);
        link.sdl_family = libc::AF_LINK as u8;
        link.sdl_index = 7;
        v6.sin6_len = std::mem::size_of::<libc::sockaddr_in6>() as u8;
        v6.sin6_family = libc::AF_INET6 as u8;
        v6.sin6_addr.s6_addr = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1).octets();

        // Built back to front so each entry is complete before the previous one points at it.
        wired.ifa_name = c"dwell-link0".as_ptr().cast_mut();
        wired.ifa_addr = (&raw mut v6).cast();
        named.ifa_name = c"dwell-link0".as_ptr().cast_mut();
        named.ifa_addr = (&raw mut link).cast();
        named.ifa_next = &raw mut wired;
        // "dwell-none0" has an address but no AF_LINK entry, like a pseudo-interface.
        tunnel.ifa_name = c"dwell-none0".as_ptr().cast_mut();
        tunnel.ifa_flags = libc::IFF_RUNNING as u32;
        tunnel.ifa_addr = (&raw mut v4).cast();
        tunnel.ifa_netmask = (&raw mut v4_mask).cast();
        tunnel.ifa_next = &raw mut named;

        // SAFETY: the list and everything it points to live on this stack frame.
        let interfaces = unsafe { super::apple::from_list(&tunnel) };
        assert_eq!(interfaces.len(), 2);
        assert_eq!(interfaces[0].name, "dwell-none0");
        assert_eq!(interfaces[0].index, None);
        assert!(interfaces[0].is_oper_up());
        assert!(matches!(
            &interfaces[0].addr,
            IfAddr::V4(addr) if addr.ip == Ipv4Addr::new(192, 168, 1, 2) && addr.prefixlen == 24
        ));
        assert_eq!(interfaces[1].index, Some(7));
        assert!(!interfaces[1].is_oper_up());
        // The crate maps `if_nametoindex`'s 0 for such a name to `None` as well.
        // SAFETY: the argument is a NUL-terminated string.
        assert_eq!(unsafe { libc::if_nametoindex(c"dwell-none0".as_ptr()) }, 0);
    }
}
