use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr, SocketAddrV6};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use mdns_sd::{IfKind, ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo};
use rand::Rng;
use sha2::Sha256;

use super::{local_address, wire::network};
use crate::{DwellError, sync::Keys};

pub(super) const SERVICE: &str = "_dwell-sync._tcp.local.";
/// Matches the daemon's own address check interval.
const INTERFACE_REFRESH: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(super) struct Found {
    pub tag_ok: bool,
    pub addrs: Vec<SocketAddr>,
}

pub(super) trait Discovery: Send + Sync {
    fn advertise(&self, port: u16) -> Result<(), DwellError>;
    fn browse(&self) -> Result<Vec<Found>, DwellError>;
    /// Counts recorded discovery changes, whichever caller drained them.
    fn changes(&self) -> u64;
    /// Blocks until discovery has news since `seen` changes, `stop` disconnects, or `timeout`
    /// passes.
    fn wait(&self, stop: &flume::Receiver<()>, seen: u64, timeout: Duration);
}

pub(super) fn tag(key: &[u8; 32], nonce: &[u8; 16]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts 32 bytes");
    mac.update(nonce);
    hex::encode(&mac.finalize().into_bytes()[..16])
}

fn verify_tag(key: &[u8; 32], nonce: &str, value: &str) -> bool {
    let (Ok(nonce), Ok(value)) = (hex::decode(nonce), hex::decode(value)) else {
        return false;
    };
    if nonce.len() != 16 || value.len() != 16 {
        return false;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts 32 bytes");
    mac.update(&nonce);
    mac.verify_truncated_left(&value).is_ok()
}

pub(super) struct MdnsDiscovery {
    daemon: ServiceDaemon,
    events: mdns_sd::Receiver<ServiceEvent>,
    key: [u8; 32],
    own: Mutex<Option<String>>,
    found: Mutex<BTreeMap<String, Found>>,
    interfaces: Mutex<BTreeMap<String, bool>>,
    refreshed: Mutex<Option<Instant>>,
    changes: AtomicU64,
}

impl MdnsDiscovery {
    pub fn new(code: &str) -> Result<Self, DwellError> {
        let key = Keys::peer_key(code, b"p2p-discovery")?;
        let daemon = ServiceDaemon::new().map_err(network)?;
        let interfaces = Mutex::new(BTreeMap::new());
        let setup = || {
            daemon.disable_interface(IfKind::All).map_err(network)?;
            daemon.set_ip_check_interval(5).map_err(network)?;
            Self::refresh_interfaces(
                &daemon,
                &interfaces,
                &if_addrs::get_if_addrs().map_err(network)?,
            )?;
            daemon.browse(SERVICE).map_err(network)
        };
        match setup() {
            Ok(events) => Ok(Self {
                daemon,
                events,
                key,
                own: Mutex::new(None),
                found: Mutex::new(BTreeMap::new()),
                interfaces,
                refreshed: Mutex::new(Some(Instant::now())),
                changes: AtomicU64::new(0),
            }),
            Err(error) => {
                let _ = daemon.shutdown();
                Err(error)
            }
        }
    }

    fn refresh_interfaces(
        daemon: &ServiceDaemon,
        selected: &Mutex<BTreeMap<String, bool>>,
        interfaces: &[if_addrs::Interface],
    ) -> Result<(), DwellError> {
        let mut current = BTreeMap::new();
        for interface in interfaces {
            let enabled =
                !interface.is_loopback() && !interface.is_p2p() && lan_interface(&interface.name);
            *current.entry(interface.name.clone()).or_insert(false) |= enabled;
        }
        let mut selected = selected.lock().unwrap_or_else(|p| p.into_inner());
        for (name, enabled) in current {
            if selected.get(&name) == Some(&enabled) {
                continue;
            }
            if enabled {
                daemon
                    .enable_interface(IfKind::Name(name.clone()))
                    .map_err(network)?;
            } else {
                daemon
                    .disable_interface(IfKind::Name(name.clone()))
                    .map_err(network)?;
            }
            selected.insert(name, enabled);
        }
        Ok(())
    }
}

pub(super) fn lan_interface(name: &str) -> bool {
    ![
        "utun",
        "tun",
        "wg",
        "tailscale",
        "ppp",
        "awdl",
        "llw",
        "rmnet",
        "ccmni",
        "v4-rmnet",
        "zt",
        "p2p-",
        "br-",
        "veth",
        "docker",
        "virbr",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

impl Discovery for MdnsDiscovery {
    fn advertise(&self, port: u16) -> Result<(), DwellError> {
        let mut nonce = [0; 16];
        let mut hostname = [0; 16];
        rand::rng().fill_bytes(&mut nonce);
        rand::rng().fill_bytes(&mut hostname);
        let nonce_hex = hex::encode(nonce);
        let hostname = format!("{}.local.", hex::encode(hostname));
        let properties = [
            ("v", "1".to_owned()),
            ("n", nonce_hex.clone()),
            ("t", tag(&self.key, &nonce)),
        ];
        let service = ServiceInfo::new(SERVICE, &nonce_hex, &hostname, "", port, &properties[..])
            .map_err(network)?
            .enable_addr_auto();
        *self.own.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(service.get_fullname().to_owned());
        self.daemon.register(service).map_err(network)
    }

    fn browse(&self) -> Result<Vec<Found>, DwellError> {
        {
            let mut refreshed = self.refreshed.lock().unwrap_or_else(|p| p.into_inner());
            if refreshed.is_none_or(|at| at.elapsed() >= INTERFACE_REFRESH) {
                Self::refresh_interfaces(
                    &self.daemon,
                    &self.interfaces,
                    &if_addrs::get_if_addrs().map_err(network)?,
                )?;
                *refreshed = Some(Instant::now());
            }
        }
        let own = self.own.lock().unwrap_or_else(|p| p.into_inner());
        let mut found = self.found.lock().unwrap_or_else(|p| p.into_inner());
        for event in self.events.try_iter() {
            self.record(own.as_deref(), &mut found, event);
        }
        Ok(found.values().cloned().collect())
    }

    fn changes(&self) -> u64 {
        self.changes.load(Ordering::Acquire)
    }

    fn wait(&self, stop: &flume::Receiver<()>, seen: u64, timeout: Duration) {
        if self.changes() != seen {
            return;
        }
        // A dead daemon's channel is always ready, so it must not be selected on.
        if self.events.is_disconnected() {
            let _ = stop.recv_timeout(timeout);
            return;
        }
        let event = flume::Selector::new()
            .recv(&self.events, Result::ok)
            .recv(stop, |_| None)
            .wait_timeout(timeout)
            .ok()
            .flatten();
        if let Some(event) = event {
            let own = self.own.lock().unwrap_or_else(|p| p.into_inner());
            let mut found = self.found.lock().unwrap_or_else(|p| p.into_inner());
            self.record(own.as_deref(), &mut found, event);
        }
    }
}

impl MdnsDiscovery {
    fn record(&self, own: Option<&str>, found: &mut BTreeMap<String, Found>, event: ServiceEvent) {
        match event {
            ServiceEvent::ServiceResolved(info) if own != Some(info.get_fullname()) => {
                let tag_ok = info.get_property_val_str("v") == Some("1")
                    && verify_tag(
                        &self.key,
                        info.get_property_val_str("n").unwrap_or(""),
                        info.get_property_val_str("t").unwrap_or(""),
                    );
                let mut addrs: Vec<_> = info
                    .get_addresses()
                    .iter()
                    .filter_map(|ip| {
                        let address = match ip {
                            ScopedIp::V4(v4) => {
                                SocketAddr::new(IpAddr::V4(*v4.addr()), info.get_port())
                            }
                            ScopedIp::V6(v6) => SocketAddr::V6(SocketAddrV6::new(
                                *v6.addr(),
                                info.get_port(),
                                0,
                                v6.scope_id().index,
                            )),
                            _ => return None,
                        };
                        local_address(address.ip()).then_some(address)
                    })
                    .collect();
                addrs.sort_by_key(|addr| (!addr.is_ipv4(), *addr));
                found.insert(info.get_fullname().to_owned(), Found { tag_ok, addrs });
                self.changes.fetch_add(1, Ordering::AcqRel);
            }
            ServiceEvent::ServiceRemoved(_, name) => {
                found.remove(&name);
                self.changes.fetch_add(1, Ordering::AcqRel);
            }
            _ => {}
        }
    }
}

impl Drop for MdnsDiscovery {
    fn drop(&mut self) {
        if let Some(name) = self.own.get_mut().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = self.daemon.unregister(&name);
        }
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_browse_starts_with_lan_interfaces_enabled() {
        let discovery = MdnsDiscovery::new(&crate::sync::encode_code(&[18; 32])).unwrap();
        let event = discovery
            .events
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let ServiceEvent::SearchStarted(message) = event else {
            panic!("expected SearchStarted");
        };
        assert!(!message.contains(" on 0 interfaces []"));
    }

    #[test]
    fn browse_refreshes_interfaces_and_selects_new_lan_names() {
        let discovery = MdnsDiscovery::new(&crate::sync::encode_code(&[18; 32])).unwrap();
        discovery.interfaces.lock().unwrap().clear();
        discovery.browse().unwrap();
        assert!(discovery.interfaces.lock().unwrap().is_empty());
        *discovery.refreshed.lock().unwrap() = None;
        discovery.browse().unwrap();
        let actual = if_addrs::get_if_addrs().unwrap();
        let selected = discovery.interfaces.lock().unwrap().clone();
        assert!(!selected.is_empty());
        for interface in &actual {
            assert!(selected.contains_key(&interface.name));
        }
        let mut wifi =
            super::super::tests::interface("wlan-hotplug", "192.168.1.2", "255.255.255.0");
        let tunnel = super::super::tests::interface("utun-new", "10.2.1.2", "255.255.255.0");
        MdnsDiscovery::refresh_interfaces(
            &discovery.daemon,
            &discovery.interfaces,
            &[wifi.clone(), tunnel],
        )
        .unwrap();
        assert_eq!(
            discovery.interfaces.lock().unwrap().get("wlan-hotplug"),
            Some(&true)
        );
        assert_eq!(
            discovery.interfaces.lock().unwrap().get("utun-new"),
            Some(&false)
        );
        wifi.is_p2p = true;
        MdnsDiscovery::refresh_interfaces(&discovery.daemon, &discovery.interfaces, &[wifi])
            .unwrap();
        assert_eq!(
            discovery.interfaces.lock().unwrap().get("wlan-hotplug"),
            Some(&false)
        );
    }

    #[test]
    fn fixed_tag_is_account_specific() {
        let key = Keys::peer_key(&crate::sync::encode_code(&[7; 32]), b"p2p-discovery").unwrap();
        let nonce = [0; 16];
        let value = tag(&key, &nonce);
        assert_eq!(value, "0a825a478b8276386d4cb11706556a7f");
        assert!(verify_tag(&key, &hex::encode(nonce), &value));
        let other = Keys::peer_key(&crate::sync::encode_code(&[8; 32]), b"p2p-discovery").unwrap();
        assert!(!verify_tag(&other, &hex::encode(nonce), &value));
        assert!(!verify_tag(&key, "00", &value));
    }
}
