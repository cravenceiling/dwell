mod discovery;
mod session;
mod wire;

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};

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
    fn reserve(self: &Arc<Self>, stream: &TcpStream) -> Result<Permit, DwellError> {
        let mut streams = self.streams.lock().unwrap_or_else(|p| p.into_inner());
        if self.stopped.load(Ordering::Acquire)
            || streams.len() >= 8
            || self.handshakes.load(Ordering::Acquire) >= 2
        {
            return Err(network("peer connection limit reached"));
        }
        let clone = stream.try_clone().map_err(network)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        streams.insert(id, clone);
        self.handshakes.fetch_add(1, Ordering::AcqRel);
        Ok(Permit {
            limits: self.clone(),
            id,
            handshaking: true,
        })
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
            self.running = Some(Peers::start(Arc::downgrade(inner), &code, host)?);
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
    listener: Mutex<Option<JoinHandle<()>>>,
    coordinator: Mutex<Option<JoinHandle<()>>>,
    failures: Mutex<HashMap<SocketAddr, Instant>>,
    nearby: Mutex<HashMap<String, (SocketAddr, Instant)>>,
    port: Option<u16>,
    pub host: bool,
    generation: i64,
}

impl Peers {
    pub fn start(inner: Weak<Inner>, code: &str, host: bool) -> Result<Arc<Self>, DwellError> {
        let discovery = Arc::new(MdnsDiscovery::new(code)?);
        Self::with_discovery(inner, discovery, host, true)
    }

    pub fn browse_only(inner: Weak<Inner>, code: &str) -> Result<Arc<Self>, DwellError> {
        Self::with_discovery(inner, Arc::new(MdnsDiscovery::new(code)?), false, false)
    }

    fn with_discovery(
        inner: Weak<Inner>,
        discovery: Arc<dyn Discovery>,
        host: bool,
        coordinate: bool,
    ) -> Result<Arc<Self>, DwellError> {
        let generation = inner
            .upgrade()
            .ok_or_else(|| network("Dwell closed"))?
            .store()
            .meta_i64(crate::store::meta::SYNC_GENERATION)?;
        let listener = if host { Some(bind()?) } else { None };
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
            failures: Mutex::new(HashMap::new()),
            nearby: Mutex::new(HashMap::new()),
            port,
            host,
            generation,
        });
        if let Some(listener) = listener {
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
                                if local_address(addr.ip())
                                    && stream
                                        .local_addr()
                                        .is_ok_and(|local| lan_source(local.ip())) =>
                            {
                                if let Err(error) = stream.set_nonblocking(false) {
                                    eprintln!("Dwell: peer socket: {error}");
                                    continue;
                                }
                                let Ok(mut permit) = limits.reserve(&stream) else {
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
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(50))
                            }
                            Err(error) => {
                                eprintln!("Dwell: peer listener: {error}");
                                break;
                            }
                        }
                    }
                })
                .map_err(network)?;
            *peers.listener.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
        }
        if !coordinate {
            return Ok(peers);
        }
        // Discovery carries no device identity. Authenticate a newly found endpoint so apps can list it.
        let weak = Arc::downgrade(&peers);
        let limits = peers.limits.clone();
        let handle = thread::Builder::new()
            .name("dwell-peers-discover".into())
            .spawn(move || {
                let mut contacted = HashSet::new();
                while !limits.stopped.load(Ordering::Acquire) {
                    let (Some(peers), Some(inner)) = (weak.upgrade(), inner.upgrade()) else {
                        break;
                    };
                    if let Ok(found) = peers.discovery.browse() {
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
                            if peers.contact(&inner, &candidate).ok().flatten().is_some() {
                                contacted.extend(candidate.addrs);
                            }
                        }
                    }
                    drop(peers);
                    drop(inner);
                    thread::sleep(Duration::from_millis(250));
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
                if !lan_source(probe.local_addr().map_err(network)?.ip()) {
                    return Err(network("peer route is not on the LAN"));
                }
                let stream =
                    TcpStream::connect_timeout(addr, Duration::from_secs(2)).map_err(network)?;
                if !lan_source(stream.local_addr().map_err(network)?.ip()) {
                    return Err(network("peer route is not on the LAN"));
                }
                let mut permit = self.limits.reserve(&stream)?;
                session::exchange(inner, stream, Role::Initiator, self.generation, &mut permit)
            })();
            match result {
                Ok(outcome) => {
                    self.failures
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .remove(addr);
                    self.saw(&outcome.device_id, *addr);
                    return Ok(Some(outcome));
                }
                Err(error) => {
                    self.failures
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(*addr, Instant::now());
                    last_error = Some(error);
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
        for mut candidate in found {
            candidate.addrs.retain(|a| addresses.insert(*a));
            match self.contact(inner, &candidate) {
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
        for handle in [&self.listener, &self.coordinator] {
            if let Some(handle) = handle.lock().unwrap_or_else(|p| p.into_inner()).take() {
                // The last Arc can be dropped by the coordinator itself.
                if handle.thread().id() != thread::current().id() {
                    let _ = handle.join();
                }
            }
        }
    }
}

impl Drop for Peers {
    fn drop(&mut self) {
        self.stop();
    }
}

fn bind() -> Result<TcpListener, DwellError> {
    let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP)).map_err(network)?;
    socket.set_only_v6(false).map_err(network)?;
    socket
        .bind(
            &"[::]:7854"
                .parse::<SocketAddr>()
                .expect("literal address")
                .into(),
        )
        .or_else(|error| {
            if error.kind() == std::io::ErrorKind::AddrInUse {
                socket.bind(
                    &"[::]:0"
                        .parse::<SocketAddr>()
                        .expect("literal address")
                        .into(),
                )
            } else {
                Err(error)
            }
        })
        .map_err(network)?;
    socket.listen(8).map_err(network)?;
    socket.set_nonblocking(true).map_err(network)?;
    Ok(socket.into())
}

fn lan_source(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4),
        ip => ip,
    };
    ip.is_loopback()
        || if_addrs::get_if_addrs().is_ok_and(|interfaces| {
            interfaces.iter().any(|interface| {
                interface.ip() == ip
                    && !interface.is_p2p()
                    && discovery::lan_interface(&interface.name)
            })
        })
}

fn is_own_ip(ip: IpAddr) -> bool {
    ip.is_loopback()
        || if_addrs::get_if_addrs()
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
