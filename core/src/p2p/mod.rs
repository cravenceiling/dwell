mod discovery;
mod ifaces;
mod session;
mod wire;

use std::collections::{HashMap, HashSet};
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket,
};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, SockRef, Socket, Type};

use crate::{DwellError, Inner, PeerInfo, SyncReport};
use discovery::{Discovery, Found, MdnsDiscovery};
use wire::{Role, network};

#[derive(Default)]
struct Limits {
    stopped: AtomicBool,
    next: AtomicU64,
    handshakes: AtomicUsize,
    streams: Mutex<HashMap<u64, TcpStream>>,
}

pub(super) struct Permit {
    limits: Arc<Limits>,
    id: u64,
    handshaking: bool,
}

impl Limits {
    fn reserve(
        self: &Arc<Self>,
        stream: &TcpStream,
        role: Role,
    ) -> Result<Option<Permit>, DwellError> {
        let mut streams = self.streams.lock().unwrap_or_else(|p| p.into_inner());
        if self.stopped.load(Ordering::Acquire)
            || streams.len() >= 8
            || (matches!(role, Role::Responder) && self.handshakes.load(Ordering::Acquire) >= 2)
        {
            return Ok(None);
        }
        let clone = stream.try_clone().map_err(network)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        streams.insert(id, clone);
        let handshaking = matches!(role, Role::Responder);
        if handshaking {
            self.handshakes.fetch_add(1, Ordering::AcqRel);
        }
        Ok(Some(Permit {
            limits: self.clone(),
            id,
            handshaking,
        }))
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        for stream in self
            .streams
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
        {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

impl Permit {
    fn authenticated(&mut self) {
        if self.handshaking {
            self.limits.handshakes.fetch_sub(1, Ordering::AcqRel);
            self.handshaking = false;
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.authenticated();
        self.limits
            .streams
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.id);
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub running: Option<Arc<Peers>>,
    pub host: Option<bool>,
}

impl State {
    pub fn start(&mut self, inner: &Arc<Inner>, host: bool) -> Result<(), DwellError> {
        self.host = Some(host);
        let (config, generation) = inner.store().sync_config()?;
        if self
            .running
            .as_ref()
            .is_some_and(|peers| peers.host == host && peers.generation == generation)
        {
            return Ok(());
        }
        if let Some(previous) = self.running.take() {
            previous.stop();
        }
        if let Some((_, code)) = config {
            self.running = Some(Peers::start(
                Arc::downgrade(inner),
                &code,
                generation,
                host,
            )?);
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        self.host = None;
        if let Some(peers) = self.running.take() {
            peers.stop();
        }
    }
}

pub(crate) struct Peers {
    discovery: Arc<dyn Discovery>,
    limits: Arc<Limits>,
    listener: Mutex<Option<(JoinHandle<()>, TcpListener)>>,
    coordinator: Mutex<Option<JoinHandle<()>>>,
    wake: Mutex<Option<flume::Sender<()>>>,
    failures: Mutex<HashMap<SocketAddr, Instant>>,
    nearby: Mutex<HashMap<String, (SocketAddr, Instant)>>,
    port: Option<u16>,
    pub host: bool,
    generation: i64,
}

impl Peers {
    pub fn start(
        inner: Weak<Inner>,
        code: &str,
        generation: i64,
        host: bool,
    ) -> Result<Arc<Self>, DwellError> {
        let discovery = Arc::new(MdnsDiscovery::new(code)?);
        Self::with_discovery(inner, discovery, generation, host, true)
    }

    pub fn browse_only(
        inner: Weak<Inner>,
        code: &str,
        generation: i64,
    ) -> Result<Arc<Self>, DwellError> {
        Self::with_discovery(
            inner,
            Arc::new(MdnsDiscovery::new(code)?),
            generation,
            false,
            false,
        )
    }

    fn with_discovery(
        inner: Weak<Inner>,
        discovery: Arc<dyn Discovery>,
        generation: i64,
        host: bool,
        coordinate: bool,
    ) -> Result<Arc<Self>, DwellError> {
        let listener = if host {
            Some(bind(7854, |domain| {
                Socket::new(domain, Type::STREAM, Some(Protocol::TCP))
            })?)
        } else {
            None
        };
        let port = listener
            .as_ref()
            .map(|l| l.local_addr().map(|a| a.port()))
            .transpose()
            .map_err(network)?;
        if let Some(port) = port {
            discovery.advertise(port)?;
        }
        let peers = Arc::new(Self {
            discovery,
            limits: Arc::default(),
            listener: Mutex::new(None),
            coordinator: Mutex::new(None),
            wake: Mutex::new(None),
            failures: Mutex::new(HashMap::new()),
            nearby: Mutex::new(HashMap::new()),
            port,
            host,
            generation,
        });
        if let Some(listener) = listener {
            let socket = listener.try_clone().map_err(network)?;
            let limits = peers.limits.clone();
            let inner = inner.clone();
            let generation = peers.generation;
            let nearby = Arc::downgrade(&peers);
            let handle = thread::Builder::new()
                .name("dwell-peers-listen".into())
                .spawn(move || {
                    while !limits.stopped.load(Ordering::Acquire) {
                        match listener.accept() {
                            Ok((stream, addr))
                                if stream.local_addr().is_ok_and(|local| {
                                    ifaces::list().is_ok_and(|interfaces| {
                                        lan_route(local.ip(), addr, &interfaces)
                                    })
                                }) =>
                            {
                                let Ok(Some(mut permit)) = limits.reserve(&stream, Role::Responder)
                                else {
                                    continue;
                                };
                                let inner = inner.clone();
                                let nearby = nearby.clone();
                                let _ = thread::Builder::new()
                                    .name("dwell-peer-session".into())
                                    .spawn(move || {
                                        let Some(inner) = inner.upgrade() else {
                                            return;
                                        };
                                        match session::exchange(
                                            &inner,
                                            stream,
                                            Role::Responder,
                                            generation,
                                            &mut permit,
                                        ) {
                                            Ok(outcome) => {
                                                if let Some(peers) = nearby.upgrade() {
                                                    peers.saw(&outcome.device_id, addr);
                                                }
                                            }
                                            Err(error) => eprintln!("Dwell: peer session: {error}"),
                                        }
                                    });
                            }
                            Ok(_) => {}
                            Err(error) => {
                                if !limits.stopped.load(Ordering::Acquire) {
                                    eprintln!("Dwell: peer listener: {error}");
                                }
                                break;
                            }
                        }
                    }
                })
                .map_err(network)?;
            *peers.listener.lock().unwrap_or_else(|p| p.into_inner()) = Some((handle, socket));
        }
        if !coordinate {
            return Ok(peers);
        }
        // Discovery carries no device identity. Authenticate a newly found endpoint so apps can list it.
        let weak = Arc::downgrade(&peers);
        let limits = peers.limits.clone();
        let discovery = peers.discovery.clone();
        let (wake, stopped) = flume::bounded(1);
        *peers.wake.lock().unwrap_or_else(|p| p.into_inner()) = Some(wake);
        let handle = thread::Builder::new()
            .name("dwell-peers-discover".into())
            .spawn(move || {
                let mut contacted = HashSet::new();
                while !limits.stopped.load(Ordering::Acquire) {
                    let (Some(peers), Some(inner)) = (weak.upgrade(), inner.upgrade()) else {
                        break;
                    };
                    // Read before browsing: an event another caller records between the
                    // browse and this read would otherwise leave its endpoint uncontacted
                    // until the wait times out. Events this browse drains cost one extra pass.
                    let seen = peers.discovery.changes();
                    let found = peers.discovery.browse();
                    if let Ok(found) = found {
                        let current: HashSet<_> = found
                            .iter()
                            .filter(|f| f.tag_ok)
                            .flat_map(|f| f.addrs.iter().copied())
                            .collect();
                        contacted.retain(|addr| current.contains(addr));
                        for candidate in found {
                            if candidate.addrs.iter().any(|addr| contacted.contains(addr)) {
                                continue;
                            }
                            if peers
                                .contact(&inner, &candidate, true)
                                .ok()
                                .flatten()
                                .is_some()
                            {
                                contacted.extend(candidate.addrs);
                            }
                        }
                    }
                    drop(peers);
                    drop(inner);
                    // Found peers arrive as events. The timeout retries endpoints that failed or
                    // met a full connection limit.
                    discovery.wait(&stopped, seen, Duration::from_secs(5));
                }
            })
            .map_err(network)?;
        *peers.coordinator.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
        Ok(peers)
    }

    fn saw(&self, device_id: &str, addr: SocketAddr) {
        self.nearby
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(device_id.to_owned(), (addr, Instant::now()));
    }

    fn contact(
        &self,
        inner: &Inner,
        candidate: &Found,
        report_unavailable: bool,
    ) -> Result<Option<session::Outcome>, DwellError> {
        if inner
            .store()
            .meta_i64(crate::store::meta::SYNC_GENERATION)?
            != self.generation
        {
            return Ok(None);
        }
        if !candidate.tag_ok {
            return Ok(None);
        }
        let mut last_error = None;
        for addr in &candidate.addrs {
            if self.limits.stopped.load(Ordering::Acquire) {
                break;
            }
            if !local_address(addr.ip()) || (self.port == Some(addr.port()) && is_own_ip(addr.ip()))
            {
                continue;
            }
            if self
                .failures
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(addr)
                .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
            {
                continue;
            }
            let mut on_lan = false;
            let mut connected = false;
            let result = (|| {
                // A UDP connect selects a route without sending a packet. Cached LAN addresses
                // must not start using a tunnel when the device's network changes.
                let probe = UdpSocket::bind(if addr.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                })
                .map_err(network)?;
                probe.connect(addr).map_err(network)?;
                if !lan_route(
                    probe.local_addr().map_err(network)?.ip(),
                    *addr,
                    &ifaces::list().map_err(network)?,
                ) {
                    return Err(network("peer route is not on the LAN"));
                }
                on_lan = true;
                let stream =
                    TcpStream::connect_timeout(addr, Duration::from_secs(2)).map_err(network)?;
                if !lan_route(
                    stream.local_addr().map_err(network)?.ip(),
                    *addr,
                    &ifaces::list().map_err(network)?,
                ) {
                    on_lan = false;
                    return Err(network("peer route is not on the LAN"));
                }
                connected = true;
                let Some(mut permit) = self.limits.reserve(&stream, Role::Initiator)? else {
                    return Ok(None);
                };
                session::exchange(inner, stream, Role::Initiator, self.generation, &mut permit)
                    .map(Some)
            })();
            match result {
                Ok(Some(outcome)) => {
                    self.failures
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .remove(addr);
                    self.saw(&outcome.device_id, *addr);
                    return Ok(Some(outcome));
                }
                Ok(None) => return Ok(None),
                Err(error) => {
                    if on_lan
                        && let Err(error) = inner
                            .store()
                            .peer_failed(self.generation, &addr.to_string())
                    {
                        eprintln!("Dwell: peer cache: {error}");
                    }
                    self.failures
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(*addr, Instant::now());
                    if report_unavailable || connected || matches!(error, DwellError::PeerRefused) {
                        last_error = Some(error);
                    }
                }
            }
        }
        last_error.map_or(Ok(None), Err)
    }

    pub fn sync(&self, inner: &Inner, report: &mut SyncReport) {
        let mut found = match self.discovery.browse() {
            Ok(found) => found,
            Err(error) => {
                report.peer_errors.push(error.to_string());
                vec![]
            }
        };
        let discovered = found.len();
        match inner.store().peer_addresses() {
            Ok(addresses) => found.extend(
                addresses
                    .into_iter()
                    .filter_map(|s| s.parse().ok())
                    .map(|addr| Found {
                        tag_ok: true,
                        addrs: vec![addr],
                    }),
            ),
            Err(error) => report.peer_errors.push(error.to_string()),
        }
        let mut addresses = HashSet::new();
        let mut devices = HashSet::new();
        for (index, mut candidate) in found.into_iter().enumerate() {
            candidate.addrs.retain(|a| addresses.insert(*a));
            match self.contact(inner, &candidate, index < discovered) {
                Ok(Some(outcome)) => {
                    devices.insert(outcome.device_id);
                    report.pushed_spans += outcome.pushed;
                    report.pulled_spans += outcome.pulled;
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!("Dwell: peer sync: {error}");
                    report.peer_errors.push(error.to_string());
                }
            }
        }
        report.peers = devices.len() as u64;
    }

    pub fn nearby(&self, devices: &mut [PeerInfo]) {
        let discovered: HashSet<_> = self
            .discovery
            .browse()
            .unwrap_or_default()
            .into_iter()
            .filter(|peer| peer.tag_ok)
            .flat_map(|peer| peer.addrs)
            .collect();
        let nearby = self.nearby.lock().unwrap_or_else(|p| p.into_inner());
        for device in devices {
            device.nearby = nearby.get(&device.device_id).is_some_and(|(addr, at)| {
                discovered.contains(addr) || at.elapsed() < Duration::from_secs(90)
            });
        }
    }

    pub fn stop(&self) {
        self.limits.stop();
        self.wake.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some((handle, socket)) = self
            .listener
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let half = Duration::from_millis(500);
            let finished = || {
                let deadline = Instant::now() + half;
                while !handle.is_finished() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                handle.is_finished()
            };
            // Linux and Android end a blocked accept when its socket shuts down. Android can cut
            // an app's network, loopback included, the moment it leaves the foreground, so a
            // wake connection may never arrive there. macOS refuses to shut down a listener.
            let shut = SockRef::from(&socket).shutdown(Shutdown::Both).is_ok();
            drop(socket);
            // A blocked accept also returns for a loopback connection, then sees the stop flag.
            // On macOS another app's socket on 127.0.0.1 or ::1 with this port can take the
            // connection instead, so only a finished thread is joined. Otherwise the thread is
            // left to exit at its next connection.
            let woken = (shut && finished())
                || [
                    IpAddr::from(Ipv6Addr::LOCALHOST),
                    Ipv4Addr::LOCALHOST.into(),
                ]
                .into_iter()
                .any(|ip| {
                    self.port.is_some_and(|port| {
                        TcpStream::connect_timeout(&SocketAddr::new(ip, port), half).is_ok()
                    }) && finished()
                });
            if woken {
                let _ = handle.join();
            }
        }
        if let Some(handle) = self
            .coordinator
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            // The last Arc can be dropped by the coordinator itself.
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for Peers {
    fn drop(&mut self) {
        self.stop();
    }
}

fn bind(
    port: u16,
    new_socket: impl Fn(Domain) -> std::io::Result<Socket>,
) -> Result<TcpListener, DwellError> {
    let (socket, ip) = match new_socket(Domain::IPV6).and_then(|socket| {
        socket.set_only_v6(false)?;
        Ok(socket)
    }) {
        Ok(socket) => (socket, "::".parse::<IpAddr>().expect("literal address")),
        Err(_) => (
            new_socket(Domain::IPV4).map_err(network)?,
            "0.0.0.0".parse().expect("literal address"),
        ),
    };
    socket.set_reuse_address(true).map_err(network)?;
    socket
        .bind(&SocketAddr::new(ip, port).into())
        .or_else(|error| {
            if error.kind() == std::io::ErrorKind::AddrInUse {
                socket.bind(&SocketAddr::new(ip, 0).into())
            } else {
                Err(error)
            }
        })
        .map_err(network)?;
    socket.listen(8).map_err(network)?;
    Ok(socket.into())
}

fn lan_route(local: IpAddr, peer: SocketAddr, interfaces: &[if_addrs::Interface]) -> bool {
    let normalize = |ip| match ip {
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4),
        ip => ip,
    };
    let local = normalize(local);
    let ip = normalize(peer.ip());
    if !local_address(ip) {
        return false;
    }
    if local.is_loopback() {
        return ip.is_loopback();
    }
    interfaces.iter().any(|interface| {
        if interface.ip() != local || interface.is_p2p() || !discovery::lan_interface(&interface.name) {
            return false;
        }
        match (&interface.addr, ip) {
            (if_addrs::IfAddr::V4(addr), IpAddr::V4(ip)) => {
                ip.is_link_local() || (u32::from(ip) & u32::from(addr.netmask)) == (u32::from(addr.ip) & u32::from(addr.netmask))
            }
            (if_addrs::IfAddr::V6(addr), IpAddr::V6(ip)) => {
                let scope_ok = !ip.is_unicast_link_local() || matches!(peer, SocketAddr::V6(peer) if Some(peer.scope_id()) == interface.index);
                scope_ok && (ip.is_unicast_link_local() || (u128::from(ip) & u128::from(addr.netmask)) == (u128::from(addr.ip) & u128::from(addr.netmask)))
            }
            _ => false,
        }
    })
}

fn is_own_ip(ip: IpAddr) -> bool {
    ip.is_loopback()
        || ifaces::list()
            .is_ok_and(|interfaces| interfaces.iter().any(|interface| interface.ip() == ip))
}

pub(super) fn local_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|ip| local_address(IpAddr::V4(ip)))
        }
    }
}

#[cfg(test)]
mod tests;
