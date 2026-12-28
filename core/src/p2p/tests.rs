use std::io::{Read, Write};
use std::sync::mpsc;

use super::*;
use crate::{
    Activity, Dwell, Platform, SyncConfig, WebPage,
    store::meta,
    sync::{self, Batch, Keys, WireDevice},
};

fn device(name: &str, secret: u8) -> Arc<Dwell> {
    let dwell = Dwell::open(":memory:".into(), name.into(), Platform::Linux).unwrap();
    dwell
        .set_sync_config(Some(SyncConfig {
            server_url: None,
            sync_code: sync::encode_code(&[secret; 32]),
        }))
        .unwrap();
    dwell
}

fn terminal() -> Activity {
    Activity {
        app_id: "org.gnome.Terminal".into(),
        app_name: "Terminal".into(),
        web: None,
    }
}

fn generation(dwell: &Dwell) -> i64 {
    dwell.inner.store().meta_i64(meta::SYNC_GENERATION).unwrap()
}

fn exchange(
    a: &Arc<Dwell>,
    b: &Arc<Dwell>,
) -> (
    Result<session::Outcome, DwellError>,
    Result<session::Outcome, DwellError>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let b = b.clone();
    let responder = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let limits = Arc::new(Limits::default());
        let mut permit = limits.reserve(&stream, Role::Responder).unwrap().unwrap();
        session::exchange(
            &b.inner,
            stream,
            Role::Responder,
            generation(&b),
            &mut permit,
        )
    });
    let stream = TcpStream::connect(address).unwrap();
    let limits = Arc::new(Limits::default());
    let mut permit = limits.reserve(&stream, Role::Responder).unwrap().unwrap();
    let initiator = session::exchange(
        &a.inner,
        stream,
        Role::Initiator,
        generation(a),
        &mut permit,
    );
    (initiator, responder.join().unwrap())
}

fn link(a: &Arc<Dwell>, b: &Arc<Dwell>) -> session::Outcome {
    let (a, b) = exchange(a, b);
    b.unwrap();
    a.unwrap()
}

fn raw_responder(
    dwell: &Arc<Dwell>,
) -> (wire::Wire, JoinHandle<Result<session::Outcome, DwellError>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let code = dwell.sync_config().unwrap().unwrap().sync_code;
    let dwell = dwell.clone();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let limits = Arc::new(Limits::default());
        let mut permit = limits.reserve(&stream, Role::Responder).unwrap().unwrap();
        session::exchange(
            &dwell.inner,
            stream,
            Role::Responder,
            generation(&dwell),
            &mut permit,
        )
    });
    let stream = TcpStream::connect(address).unwrap();
    let wire = wire::Wire::handshake(
        stream,
        &Keys::peer_key(&code, b"p2p-psk").unwrap(),
        Role::Initiator,
    )
    .unwrap();
    (wire, handle)
}

fn hello(dwell: &Dwell) -> serde_json::Value {
    serde_json::json!({"Hello": {
        "proto": 1,
        "device": {"id": dwell.device().id, "name": dwell.device().name, "platform": "linux"},
        "vector": {}, "filters": {"domains": [], "set_at_ms": 0, "set_by": ""}
    }})
}

#[test]
fn bidirectional_and_transitive_updates_keep_origin_revisions() {
    let (a, b, c) = (device("A", 1), device("B", 1), device("C", 1));
    a.record_interval(0, 60_000, terminal()).unwrap();
    assert_eq!(link(&a, &b).pushed, 1);
    assert!(b.inner.store().peer_addresses().unwrap().is_empty());
    for d in [&a, &b] {
        let spans = d.recent_spans(10).unwrap();
        assert_eq!((spans.len(), spans[0].end_ms, spans[0].rev), (1, 60_000, 1));
        assert_eq!(spans[0].device_id, a.device().id);
    }
    assert_eq!(link(&b, &c).pushed, 1);
    assert_eq!(c.recent_spans(10).unwrap()[0].rev, 1);
    a.record_interval(0, 90_000, terminal()).unwrap();
    link(&a, &c);
    link(&c, &b);
    let spans = b.recent_spans(10).unwrap();
    assert_eq!((spans.len(), spans[0].end_ms, spans[0].rev), (1, 90_000, 2));
}

#[test]
fn wrong_code_refuses_before_any_application_data() {
    let (a, b) = (device("A", 1), device("B", 2));
    a.record_interval(0, 60_000, terminal()).unwrap();
    let (initiator, responder) = exchange(&a, &b);
    assert!(matches!(initiator, Err(DwellError::Network(_))));
    assert!(matches!(responder, Err(DwellError::PeerRefused)));
    assert_eq!(a.recent_spans(10).unwrap().len(), 1);
    assert_eq!(b.recent_spans(10).unwrap().len(), 0);
    assert_eq!(b.devices().unwrap().len(), 1);
}

#[test]
fn filters_scrub_before_export_and_null_wins_equal_revision() {
    let (a, b) = (device("A", 3), device("B", 3));
    b.record_interval(
        0,
        60_000,
        Activity {
            app_id: "com.google.Chrome".into(),
            app_name: "Chrome".into(),
            web: Some(WebPage {
                url: "https://mail.example.com/".into(),
            }),
        },
    )
    .unwrap();
    assert_eq!(b.recent_spans(1).unwrap()[0].rev, 1);
    a.add_site_filter("example.com".into()).unwrap();
    link(&a, &b);
    for d in [&a, &b] {
        let spans = d.recent_spans(1).unwrap();
        assert_eq!((spans[0].domain.clone(), spans[0].rev), (None, 2));
    }
    let c = device("C", 3);
    let mut spans = b.recent_spans(1).unwrap();
    spans[0].domain = Some("retained.example".into());
    let mut batch = Batch {
        device: WireDevice {
            id: b.device().id,
            name: "B".into(),
            platform: Platform::Linux,
        },
        spans,
        filters: None,
        sender: None,
    };
    let mut store = c.inner.store();
    store.merge_remote(generation(&a), &batch).unwrap();
    batch.spans[0].domain = None;
    store.merge_remote(generation(&a), &batch).unwrap();
    batch.spans[0].domain = Some("retained.example".into());
    store.merge_remote(generation(&a), &batch).unwrap();
    drop(store);
    assert_eq!(c.recent_spans(1).unwrap()[0].domain, None);
    assert_eq!(c.recent_spans(1).unwrap()[0].rev, 2);
}

#[test]
fn catchup_commits_chunks_and_resumes_after_a_dropped_connection() {
    let (a, b) = (device("A", 4), device("B", 4));
    {
        let own_id = a.device().id;
        let mut store = a.inner.store();
        for index in 0..4500 {
            store
                .put_own_span(crate::Span {
                    device_id: own_id.clone(),
                    id: format!("span-{index}"),
                    start_ms: index * 1000,
                    end_ms: index * 1000 + 500,
                    app_id: "org.gnome.Terminal".into(),
                    app_name: "Terminal".into(),
                    domain: None,
                    rev: 0,
                })
                .unwrap();
        }
    }
    let (mut wire, responder) = raw_responder(&a);
    wire.send(&hello(&b)).unwrap();
    let _: serde_json::Value = wire.receive().unwrap();
    let envelope = wire.receive::<serde_json::Value>().unwrap();
    let envelope = serde_json::from_value(envelope["Batch"].clone()).unwrap();
    let keys = Keys::derive(&a.sync_config().unwrap().unwrap().sync_code).unwrap();
    let batch = keys.open(&envelope).unwrap();
    assert_eq!(batch.spans.len(), 2000);
    assert_eq!((batch.spans[0].rev, batch.spans[1999].rev), (1, 2000));
    let b_generation = generation(&b);
    b.inner.store().merge_remote(b_generation, &batch).unwrap();
    drop(wire);
    assert!(responder.join().unwrap().is_err());
    assert_eq!(
        b.inner
            .store()
            .vector(&keys.space_id)
            .unwrap()
            .get(&a.device().id),
        Some(&2000)
    );
    assert_eq!(link(&b, &a).pulled, 2500);
    assert_eq!(b.recent_spans(5000).unwrap().len(), 4500);
    assert_eq!(
        b.inner
            .store()
            .vector(&keys.space_id)
            .unwrap()
            .get(&a.device().id),
        Some(&4500)
    );
    let a_id = a.device().id;
    let first = a
        .inner
        .store()
        .next_batch(&keys.space_id, &crate::store::Vector::new())
        .unwrap()
        .unwrap();
    let second = a
        .inner
        .store()
        .next_batch(
            &keys.space_id,
            &crate::store::Vector::from([(a_id.clone(), 2000)]),
        )
        .unwrap()
        .unwrap();
    let third = a
        .inner
        .store()
        .next_batch(&keys.space_id, &crate::store::Vector::from([(a_id, 4000)]))
        .unwrap()
        .unwrap();
    assert_eq!(
        (first.spans.len(), second.spans.len(), third.spans.len()),
        (2000, 2000, 500)
    );
}

#[test]
fn an_own_origin_batch_cannot_change_own_data() {
    let b = device("B", 5);
    b.record_interval(0, 60_000, terminal()).unwrap();
    let mut spans = b.recent_spans(1).unwrap();
    spans[0].rev = 999;
    spans[0].end_ms = 999_000;
    let batch = Batch {
        device: WireDevice {
            id: b.device().id,
            name: "Changed".into(),
            platform: Platform::Android,
        },
        spans,
        filters: None,
        sender: None,
    };
    let b_generation = generation(&b);
    b.inner.store().merge_remote(b_generation, &batch).unwrap();
    let spans = b.recent_spans(1).unwrap();
    assert_eq!((spans[0].end_ms, spans[0].rev), (60_000, 1));
    assert_eq!(b.device().name, "B");
}

#[test]
fn account_switch_interrupts_old_sessions_and_never_exports_old_origins() {
    let (a, b) = (device("A", 6), device("B", 6));
    a.record_interval(0, 60_000, terminal()).unwrap();
    link(&a, &b);
    let (mut wire, responder) = raw_responder(&b);
    b.set_sync_config(Some(SyncConfig {
        server_url: None,
        sync_code: sync::encode_code(&[7; 32]),
    }))
    .unwrap();
    let mut unseen = hello(&a);
    unseen["Hello"]["device"]["id"] = "unseen-old-account".into();
    unseen["Hello"]["filters"] = serde_json::json!({"domains": ["example.com"], "set_at_ms": 2_000_000_000_000i64, "set_by": "unseen-old-account"});
    wire.send(&unseen).unwrap();
    assert!(
        matches!(responder.join().unwrap(), Err(DwellError::Network(message)) if message == "sync config changed")
    );
    assert_eq!(b.devices().unwrap().len(), 2);
    assert_eq!(
        b.devices()
            .unwrap()
            .iter()
            .filter(|d| d.id == "unseen-old-account")
            .count(),
        0
    );
    assert_eq!(b.site_filters().unwrap(), Vec::<String>::new());
    drop(wire);
    assert!(b.nearby_devices().unwrap().is_empty());
    let c = device("C", 7);
    link(&b, &c);
    assert_eq!(b.recent_spans(10).unwrap().len(), 1);
    assert_eq!(c.recent_spans(10).unwrap().len(), 0);
    let account = Keys::derive(&sync::encode_code(&[7; 32])).unwrap().space_id;
    assert_eq!(
        b.inner.store().vector(&account).unwrap(),
        crate::store::Vector::new()
    );
}

#[test]
fn oversized_frame_is_refused_before_merging() {
    let b = device("B", 8);
    let (mut wire, responder) = raw_responder(&b);
    wire.send_header(9 * 1024 * 1024);
    drop(wire);
    assert!(
        matches!(responder.join().unwrap(), Err(DwellError::Network(message)) if message == "invalid peer frame length")
    );
    assert!(b.recent_spans(10).unwrap().is_empty());
    assert_eq!(b.devices().unwrap().len(), 1);
}

struct FakeDiscovery(Mutex<Vec<Found>>);
impl Discovery for FakeDiscovery {
    fn advertise(&self, _: u16) -> Result<(), DwellError> {
        Ok(())
    }
    fn browse(&self) -> Result<Vec<Found>, DwellError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn changes(&self) -> u64 {
        0
    }
    fn wait(&self, stop: &flume::Receiver<()>, _: u64, timeout: Duration) {
        let _ = stop.recv_timeout(timeout);
    }
}

fn fake(found: Vec<Found>) -> Arc<FakeDiscovery> {
    Arc::new(FakeDiscovery(Mutex::new(found)))
}

fn empty_report() -> SyncReport {
    SyncReport {
        peers: 0,
        peer_errors: vec![],
        relay_error: None,
        pushed_spans: 0,
        pulled_spans: 0,
        skipped_batches: 0,
        finished_at_ms: 0,
    }
}

#[test]
fn fake_discovery_counts_one_peer_and_skips_self_and_foreign_tags() {
    let (a, b) = (device("A", 9), device("B", 9));
    let b_peers = Peers::with_discovery(
        Arc::downgrade(&b.inner),
        fake(vec![]),
        generation(&b),
        true,
        false,
    )
    .unwrap();
    let b_address = format!("127.0.0.1:{}", b_peers.port.unwrap())
        .parse()
        .unwrap();
    let discovery = fake(vec![
        Found {
            tag_ok: true,
            addrs: vec![b_address, b_address],
        },
        Found {
            tag_ok: false,
            addrs: vec!["127.0.0.1:1".parse().unwrap()],
        },
    ]);
    let a_peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        discovery.clone(),
        generation(&a),
        true,
        false,
    )
    .unwrap();
    let self_address = format!("127.0.0.1:{}", a_peers.port.unwrap())
        .parse()
        .unwrap();
    discovery.0.lock().unwrap().push(Found {
        tag_ok: true,
        addrs: vec![self_address],
    });
    assert!(
        a_peers
            .contact(
                &a.inner,
                &Found {
                    tag_ok: true,
                    addrs: vec![self_address]
                },
                true
            )
            .unwrap()
            .is_none()
    );
    a.record_interval(0, 60_000, terminal()).unwrap();
    let mut report = empty_report();
    a_peers.sync(&a.inner, &mut report);
    assert_eq!(
        (report.peers, report.pushed_spans, report.pulled_spans),
        (1, 1, 0)
    );
    assert!(report.peer_errors.is_empty());
    let mut nearby = a.nearby_devices().unwrap();
    a_peers.nearby(&mut nearby);
    assert_eq!(nearby.len(), 1);
    assert_eq!(
        (
            nearby[0].name.as_str(),
            nearby[0].platform,
            nearby[0].nearby
        ),
        ("B", Platform::Linux, true)
    );
    assert!(nearby[0].last_seen_ms > 0 && nearby[0].last_synced_ms > 0);
    a_peers
        .nearby
        .lock()
        .unwrap()
        .get_mut(&b.device().id)
        .unwrap()
        .1 = Instant::now() - Duration::from_secs(120);
    a_peers.nearby(&mut nearby);
    assert!(nearby[0].nearby);
    discovery.0.lock().unwrap().clear();
    a_peers.nearby(&mut nearby);
    assert!(!nearby[0].nearby);
    let mut cached = empty_report();
    a_peers.sync(&a.inner, &mut cached);
    assert_eq!(
        (cached.peers, cached.pushed_spans, cached.pulled_spans),
        (1, 0, 0)
    );
    assert!(cached.peer_errors.is_empty());
    b_peers.stop();
    a_peers.stop();
}

#[test]
fn blocked_listener_survives_a_dropped_peer_and_stops_quickly() {
    let (a, b) = (device("A", 26), device("B", 26));
    let b_peers = Peers::with_discovery(
        Arc::downgrade(&b.inner),
        fake(vec![]),
        generation(&b),
        true,
        true,
    )
    .unwrap();
    let port = b_peers.port.unwrap();
    let mut dropped = TcpStream::connect(("127.0.0.1", port)).unwrap();
    dropped.write_all(&[0x7f; 100]).unwrap();
    drop(dropped);
    let a_peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        fake(vec![]),
        generation(&a),
        false,
        false,
    )
    .unwrap();
    a.record_interval(0, 60_000, terminal()).unwrap();
    let candidate = Found {
        tag_ok: true,
        addrs: vec![format!("127.0.0.1:{port}").parse().unwrap()],
    };
    let outcome = a_peers
        .contact(&a.inner, &candidate, true)
        .unwrap()
        .unwrap();
    assert_eq!((outcome.pushed, outcome.pulled), (1, 0));
    thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    b_peers.stop();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}

#[test]
fn stop_returns_when_another_socket_takes_the_wake_connection() {
    let b = device("B", 27);
    let b_peers = Peers::with_discovery(
        Arc::downgrade(&b.inner),
        fake(vec![]),
        generation(&b),
        true,
        true,
    )
    .unwrap();
    let port = b_peers.port.unwrap();
    // macOS lets other apps bind loopback on a port a wildcard listener holds. Linux refuses.
    let others: Vec<_> = ["127.0.0.1", "[::1]"]
        .into_iter()
        .filter_map(|ip| {
            let addr: SocketAddr = format!("{ip}:{port}").parse().unwrap();
            let socket = Socket::new(Domain::for_address(addr), Type::STREAM, None).ok()?;
            socket.set_reuse_address(true).ok()?;
            socket.bind(&addr.into()).ok()?;
            socket.listen(8).ok()?;
            Some(socket)
        })
        .collect();
    if others.len() < 2 {
        b_peers.stop();
        return;
    }
    let started = Instant::now();
    b_peers.stop();
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn simultaneous_inbound_and_outbound_do_not_deadlock() {
    let (a, b) = (device("A", 10), device("B", 10));
    a.record_interval(0, 60_000, terminal()).unwrap();
    b.record_interval(60_000, 90_000, terminal()).unwrap();
    let (done, received) = mpsc::channel();
    for (a, b) in [(a.clone(), b.clone()), (b.clone(), a.clone())] {
        let done = done.clone();
        thread::spawn(move || {
            link(&a, &b);
            done.send(()).unwrap();
        });
    }
    for _ in 0..2 {
        received.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    assert_eq!(a.recent_spans(10).unwrap().len(), 2);
    assert_eq!(b.recent_spans(10).unwrap().len(), 2);
}

#[test]
fn relay_and_p2p_forward_origins_transitively() {
    let dir = tempfile::tempdir().unwrap();
    let conn = dwell_server::open_db(&dir.path().join("relay.db").to_string_lossy()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                dwell_server::serve(tokio::net::TcpListener::from_std(listener).unwrap(), conn)
                    .await
                    .unwrap();
            });
    });
    let (a, b, c) = (device("A", 11), device("B", 11), device("C", 11));
    for d in [&a, &b] {
        d.set_sync_config(Some(SyncConfig {
            server_url: Some(url.clone()),
            sync_code: sync::encode_code(&[11; 32]),
        }))
        .unwrap();
        let peers = Peers::with_discovery(
            Arc::downgrade(&d.inner),
            fake(vec![]),
            generation(d),
            false,
            false,
        )
        .unwrap();
        d.peers.lock().unwrap().running = Some(peers);
    }
    a.record_interval(0, 60_000, terminal()).unwrap();
    c.record_interval(60_000, 90_000, terminal()).unwrap();
    assert_eq!(a.sync_now().unwrap().pushed_spans, 1);
    let report = b.sync_now().unwrap();
    assert_eq!((report.pulled_spans, report.pushed_spans), (1, 0));
    link(&b, &c);
    assert_eq!(b.sync_now().unwrap().pushed_spans, 1);
    assert_eq!(a.sync_now().unwrap().pulled_spans, 1);
    for d in [&a, &b, &c] {
        let mut spans = d.recent_spans(10).unwrap();
        spans.sort_by_key(|s| s.start_ms);
        assert_eq!(spans.len(), 2);
        assert_eq!(
            (spans[0].end_ms, spans[0].rev, spans[1].end_ms, spans[1].rev),
            (60_000, 1, 90_000, 1)
        );
    }
}

#[test]
fn limits_bound_handshakes_connections_and_stop_closes_streams() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let limits = Arc::new(Limits::default());
    let mut clients = vec![];
    let mut permits = vec![];
    for _ in 0..8 {
        clients.push(TcpStream::connect(listener.local_addr().unwrap()).unwrap());
        let (stream, _) = listener.accept().unwrap();
        let mut permit = limits.reserve(&stream, Role::Responder).unwrap().unwrap();
        permit.authenticated();
        permits.push(permit);
    }
    assert!(
        limits
            .reserve(&clients[0], Role::Responder)
            .unwrap()
            .is_none()
    );
    drop(permits);
    let _first = limits
        .reserve(&clients[0], Role::Responder)
        .unwrap()
        .unwrap();
    let _second = limits
        .reserve(&clients[1], Role::Responder)
        .unwrap()
        .unwrap();
    assert!(
        limits
            .reserve(&clients[2], Role::Responder)
            .unwrap()
            .is_none()
    );
    limits.stop();
    assert!(
        limits
            .reserve(&clients[2], Role::Responder)
            .unwrap()
            .is_none()
    );
    assert_eq!(clients[0].read(&mut [0; 1]).unwrap(), 0);
}

#[test]
fn peer_start_before_configuration_remembers_mode_without_advertising() {
    let dwell = Dwell::open(":memory:".into(), "New device".into(), Platform::Linux).unwrap();
    dwell.start_peers(true).unwrap();
    {
        let state = dwell.peers.lock().unwrap();
        assert_eq!(state.host, Some(true));
        assert!(state.running.is_none());
    }
    dwell.stop_peers();
    let state = dwell.peers.lock().unwrap();
    assert_eq!(state.host, None);
    assert!(state.running.is_none());
}

#[test]
fn an_empty_relay_url_means_lan_only_and_an_absent_peer_is_reported() {
    let dwell = device("A", 12);
    let code = dwell.sync_config().unwrap().unwrap().sync_code;
    dwell
        .set_sync_config(Some(SyncConfig {
            server_url: Some("  ".into()),
            sync_code: code,
        }))
        .unwrap();
    assert_eq!(dwell.sync_config().unwrap().unwrap().server_url, None);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let unavailable = listener.local_addr().unwrap();
    drop(listener);
    let peers = Peers::with_discovery(
        Arc::downgrade(&dwell.inner),
        fake(vec![Found {
            tag_ok: true,
            addrs: vec![unavailable],
        }]),
        generation(&dwell),
        false,
        false,
    )
    .unwrap();
    dwell.peers.lock().unwrap().running = Some(peers);
    let report = dwell.sync_now().unwrap();
    assert_eq!(
        (report.peers, report.pushed_spans, report.pulled_spans),
        (0, 0, 0)
    );
    assert_eq!(report.peer_errors.len(), 1);
    assert!(report.finished_at_ms > 0);
}

#[test]
fn handshake_disconnect_is_a_network_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (other, _) = listener.accept().unwrap();
    drop(other);
    let result = wire::Wire::handshake(stream, &[1; 32], Role::Responder);
    assert!(matches!(result, Err(DwellError::Network(_))));
}

pub(super) fn interface(name: &str, ip: &str, mask: &str) -> if_addrs::Interface {
    let addr = match (ip.parse().unwrap(), mask.parse().unwrap()) {
        (IpAddr::V4(ip), IpAddr::V4(netmask)) => if_addrs::IfAddr::V4(if_addrs::Ifv4Addr {
            ip,
            netmask,
            prefixlen: 24,
            broadcast: None,
        }),
        (IpAddr::V6(ip), IpAddr::V6(netmask)) => if_addrs::IfAddr::V6(if_addrs::Ifv6Addr {
            ip,
            netmask,
            prefixlen: 64,
            broadcast: None,
        }),
        _ => panic!("address family mismatch"),
    };
    if_addrs::Interface {
        name: name.into(),
        addr,
        index: Some(3),
        oper_status: if_addrs::IfOperStatus::Up,
        is_p2p: false,
        #[cfg(windows)]
        adapter_name: name.into(),
    }
}

#[test]
fn lan_routes_require_an_on_link_peer_and_a_lan_interface() {
    let ethernet = interface("en0", "192.168.1.20", "255.255.255.0");
    let carrier = interface("ccmni0", "10.24.1.1", "255.255.255.0");
    let ipv6 = interface("en0", "fd12:3456::20", "ffff:ffff:ffff:ffff::");
    let local_link = interface("en0", "fe80::20", "ffff:ffff:ffff:ffff::");
    let interfaces = [ethernet, carrier, ipv6, local_link];
    for (local, peer, expected) in [
        ("192.168.1.20", "192.168.1.38:7854", true),
        ("192.168.1.20", "192.168.2.38:7854", false),
        ("192.168.1.20", "10.24.1.38:7854", false),
        ("192.168.1.20", "169.254.2.38:7854", true),
        ("10.24.1.1", "192.168.1.38:7854", false),
        ("10.24.1.1", "10.24.1.38:7854", false),
        ("fd12:3456::20", "[fd12:3456::38]:7854", true),
        ("fd12:3456::20", "[fd12:3457::38]:7854", false),
        ("fe80::20", "[fe80::38%3]:7854", true),
        ("fe80::20", "[fe80::38%4]:7854", false),
        ("127.0.0.1", "127.0.0.1:7854", true),
        ("::ffff:127.0.0.1", "127.0.0.1:7854", true),
        ("::1", "[::1]:7854", true),
        ("127.0.0.1", "192.168.1.38:7854", false),
    ] {
        assert_eq!(
            lan_route(local.parse().unwrap(), peer.parse().unwrap(), &interfaces),
            expected,
            "{local} -> {peer}"
        );
    }
    for name in [
        "ccmni0",
        "v4-rmnet0",
        "ztabc123",
        "p2p-wlan0",
        "br-test",
        "utun4",
        "wg0",
    ] {
        let interface = interface(name, "192.168.1.20", "255.255.255.0");
        assert!(
            !lan_route(
                "192.168.1.20".parse().unwrap(),
                "192.168.1.38:7854".parse().unwrap(),
                &[interface]
            ),
            "{name}"
        );
    }
    let mut p2p = interface("en0", "192.168.1.20", "255.255.255.0");
    p2p.is_p2p = true;
    assert!(!lan_route(
        "192.168.1.20".parse().unwrap(),
        "192.168.1.38:7854".parse().unwrap(),
        &[p2p]
    ));
}

#[test]
fn two_inbound_handshakes_do_not_block_an_outbound_sync() {
    let (a, b) = (device("A", 13), device("B", 13));
    let a_peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        fake(vec![]),
        generation(&a),
        false,
        false,
    )
    .unwrap();
    let b_peers = Peers::with_discovery(
        Arc::downgrade(&b.inner),
        fake(vec![]),
        generation(&b),
        true,
        false,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (_other, _) = listener.accept().unwrap();
    let _first = a_peers
        .limits
        .reserve(&stream, Role::Responder)
        .unwrap()
        .unwrap();
    let _second = a_peers
        .limits
        .reserve(&stream, Role::Responder)
        .unwrap()
        .unwrap();
    a.record_interval(0, 60_000, terminal()).unwrap();
    let candidate = Found {
        tag_ok: true,
        addrs: vec![
            format!("127.0.0.1:{}", b_peers.port.unwrap())
                .parse()
                .unwrap(),
        ],
    };
    let outcome = a_peers
        .contact(&a.inner, &candidate, true)
        .unwrap()
        .unwrap();
    assert_eq!((outcome.pushed, outcome.pulled), (1, 0));
    assert_eq!(a_peers.limits.handshakes.load(Ordering::Acquire), 2);
    assert_eq!(a_peers.failures.lock().unwrap().len(), 0);
    assert_eq!(b.recent_spans(10).unwrap()[0].end_ms, 60_000);
    let mut full = vec![];
    for _ in 0..6 {
        full.push(
            a_peers
                .limits
                .reserve(&stream, Role::Initiator)
                .unwrap()
                .unwrap(),
        );
    }
    assert!(
        a_peers
            .contact(&a.inner, &candidate, true)
            .unwrap()
            .is_none()
    );
    assert_eq!(a_peers.failures.lock().unwrap().len(), 0);
    assert_eq!(a.inner.store().peer_addresses().unwrap().len(), 1);
    b_peers.stop();
}

#[test]
fn cached_only_connection_failures_stay_quiet_and_keep_recent_addresses() {
    let a = device("A", 14);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let unavailable = listener.local_addr().unwrap();
    drop(listener);
    let a_generation = generation(&a);
    a.inner
        .store()
        .note_peer(
            a_generation,
            &WireDevice {
                id: "retired-phone".into(),
                name: "Phone".into(),
                platform: Platform::Android,
            },
            &unavailable.to_string(),
            true,
        )
        .unwrap();
    for _ in 1..=5 {
        // A fresh runtime proves the failure count survives discovery restarts.
        let peers = Peers::with_discovery(
            Arc::downgrade(&a.inner),
            fake(vec![]),
            generation(&a),
            false,
            false,
        )
        .unwrap();
        let mut report = empty_report();
        peers.sync(&a.inner, &mut report);
        assert_eq!(
            (report.peers, report.pushed_spans, report.pulled_spans),
            (0, 0, 0)
        );
        assert_eq!(report.peer_errors, Vec::<String>::new());
        assert_eq!(a.inner.store().peer_addresses().unwrap().len(), 1);
    }
    assert_eq!(a.nearby_devices().unwrap()[0].name, "Phone");
}

#[test]
fn stale_runtime_keeps_the_generation_captured_with_its_discovery_key() {
    let a = device("A", 15);
    let old_generation = generation(&a);
    assert_eq!(old_generation, 1);
    a.set_sync_config(Some(SyncConfig {
        server_url: None,
        sync_code: sync::encode_code(&[16; 32]),
    }))
    .unwrap();
    assert_eq!(generation(&a), 2);
    let peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        fake(vec![]),
        old_generation,
        false,
        false,
    )
    .unwrap();
    assert_eq!(peers.generation, 1);
    assert!(
        peers
            .contact(
                &a.inner,
                &Found {
                    tag_ok: true,
                    addrs: vec!["127.0.0.1:1".parse().unwrap()]
                },
                true
            )
            .unwrap()
            .is_none()
    );
    assert_eq!(peers.failures.lock().unwrap().len(), 0);
}

#[test]
fn listener_reuses_a_port_after_a_session_and_falls_back_without_ipv6() {
    let ipv4_only = |domain| {
        if domain == Domain::IPV6 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "IPv6 disabled",
            ));
        }
        Socket::new(domain, Type::STREAM, Some(Protocol::TCP))
    };
    let listener = bind(0, ipv4_only).unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(listener.local_addr().unwrap().is_ipv4());
    assert!(socket2::SockRef::from(&listener).reuse_address().unwrap());
    let mut client = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
    let (stream, _) = listener.accept().unwrap();
    drop(stream);
    assert_eq!(client.read(&mut [0; 1]).unwrap(), 0);
    drop(client);
    drop(listener);
    let restarted = bind(port, ipv4_only).unwrap();
    assert_eq!(restarted.local_addr().unwrap().port(), port);
}

#[test]
fn relay_errors_preserve_successful_lan_results() {
    for fail_pull in [true, false] {
        let (a, b) = (device("A", 17), device("B", 17));
        let relay = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", relay.server_addr().to_ip().unwrap());
        a.set_sync_config(Some(SyncConfig {
            server_url: Some(url),
            sync_code: sync::encode_code(&[17; 32]),
        }))
        .unwrap();
        let relay_thread = thread::spawn(move || {
            if !fail_pull {
                let request = relay.recv().unwrap();
                assert_eq!(request.method(), &tiny_http::Method::Get);
                request
                    .respond(tiny_http::Response::from_string(
                        r#"{"batches":[],"more":false,"head":0}"#,
                    ))
                    .unwrap();
            }
            let request = relay.recv().unwrap();
            assert_eq!(
                request.method(),
                &if fail_pull {
                    tiny_http::Method::Get
                } else {
                    tiny_http::Method::Post
                }
            );
            request
                .respond(
                    tiny_http::Response::from_string("relay unavailable").with_status_code(503),
                )
                .unwrap();
        });
        let b_peers = Peers::with_discovery(
            Arc::downgrade(&b.inner),
            fake(vec![]),
            generation(&b),
            true,
            false,
        )
        .unwrap();
        let peers = Peers::with_discovery(
            Arc::downgrade(&a.inner),
            fake(vec![Found {
                tag_ok: true,
                addrs: vec![
                    format!("127.0.0.1:{}", b_peers.port.unwrap())
                        .parse()
                        .unwrap(),
                ],
            }]),
            generation(&a),
            false,
            false,
        )
        .unwrap();
        a.peers.lock().unwrap().running = Some(peers);
        a.record_interval(0, 60_000, terminal()).unwrap();
        b.record_interval(60_000, 90_000, terminal()).unwrap();
        let report = a.sync_now().unwrap();
        assert_eq!(
            (report.peers, report.pushed_spans, report.pulled_spans),
            (1, 1, 1)
        );
        assert_eq!(report.peer_errors, Vec::<String>::new());
        assert_eq!(
            report.relay_error,
            Some(DwellError::Server {
                status: 503,
                message: "relay unavailable".into()
            })
        );
        assert!(report.finished_at_ms > 0);
        assert_eq!(a.recent_spans(10).unwrap().len(), 2);
        assert_eq!(b.recent_spans(10).unwrap().len(), 2);
        relay_thread.join().unwrap();
        b_peers.stop();
    }
}

#[test]
fn invalid_stored_relay_url_still_completes_lan_sync() {
    let (a, b) = (device("A", 20), device("B", 20));
    a.inner
        .store()
        .set_meta(meta::SYNC_SERVER, Some("http://sync.example.com"))
        .unwrap();
    b.record_interval(0, 60_000, terminal()).unwrap();
    let host = Peers::with_discovery(
        Arc::downgrade(&b.inner),
        fake(vec![]),
        generation(&b),
        true,
        false,
    )
    .unwrap();
    let peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        fake(vec![Found {
            tag_ok: true,
            addrs: vec![format!("127.0.0.1:{}", host.port.unwrap()).parse().unwrap()],
        }]),
        generation(&a),
        false,
        false,
    )
    .unwrap();
    a.peers.lock().unwrap().running = Some(peers);
    let report = a.sync_now().unwrap();
    assert_eq!((report.peers, report.pulled_spans), (1, 1));
    assert_eq!(a.recent_spans(1).unwrap()[0].end_ms, 60_000);
    assert_eq!(report.relay_error, Some(DwellError::InvalidArgument("Use https:// for sync.example.com. Plain http:// only works for this device or a private network address.".into())));
    host.stop();
}

#[test]
fn cache_write_failure_keeps_network_error_and_tries_the_next_address() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let a = Dwell::open(path.to_string_lossy().into(), "A".into(), Platform::Linux).unwrap();
    a.set_sync_config(Some(SyncConfig {
        server_url: None,
        sync_code: sync::encode_code(&[21; 32]),
    }))
    .unwrap();
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch("CREATE TRIGGER refuse_failure BEFORE UPDATE OF failures ON peers WHEN NEW.failures > OLD.failures BEGIN SELECT RAISE(ABORT, 'cache write failed'); END;").unwrap();
    let dead = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = dead.local_addr().unwrap();
    drop(dead);
    let a_generation = generation(&a);
    a.inner
        .store()
        .note_peer(
            a_generation,
            &WireDevice {
                id: "sleeping".into(),
                name: "Phone".into(),
                platform: Platform::Android,
            },
            &addr.to_string(),
            true,
        )
        .unwrap();
    let b = device("B", 21);
    b.record_interval(0, 60_000, terminal()).unwrap();
    let host = Peers::with_discovery(
        Arc::downgrade(&b.inner),
        fake(vec![]),
        generation(&b),
        true,
        false,
    )
    .unwrap();
    let peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        fake(vec![]),
        generation(&a),
        false,
        false,
    )
    .unwrap();
    assert!(matches!(
        peers.contact(
            &a.inner,
            &Found {
                tag_ok: true,
                addrs: vec![addr]
            },
            true
        ),
        Err(DwellError::Network(_))
    ));
    peers.failures.lock().unwrap().clear();
    let outcome = peers
        .contact(
            &a.inner,
            &Found {
                tag_ok: true,
                addrs: vec![
                    addr,
                    format!("127.0.0.1:{}", host.port.unwrap()).parse().unwrap(),
                ],
            },
            true,
        )
        .unwrap()
        .unwrap();
    assert_eq!((outcome.pushed, outcome.pulled), (0, 1));
    assert_eq!(a.recent_spans(1).unwrap()[0].end_ms, 60_000);
    host.stop();
}

#[test]
fn off_lan_attempt_does_not_age_the_cached_address() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let a = Dwell::open(path.to_string_lossy().into(), "A".into(), Platform::Linux).unwrap();
    a.set_sync_config(Some(SyncConfig {
        server_url: None,
        sync_code: sync::encode_code(&[22; 32]),
    }))
    .unwrap();
    let addr = "[fdff:ffff:ffff:ffff::1]:7854";
    let a_generation = generation(&a);
    a.inner
        .store()
        .note_peer(
            a_generation,
            &WireDevice {
                id: "phone".into(),
                name: "Phone".into(),
                platform: Platform::Android,
            },
            addr,
            true,
        )
        .unwrap();
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute(
        "UPDATE peers SET failures = 4, last_synced_ms = ?1",
        [crate::now_ms() - 25 * 60 * 60 * 1000],
    )
    .unwrap();
    let peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        fake(vec![]),
        generation(&a),
        false,
        false,
    )
    .unwrap();
    let mut report = empty_report();
    peers.sync(&a.inner, &mut report);
    assert_eq!(
        conn.query_row("SELECT failures FROM peers", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        4
    );
    assert_eq!(a.inner.store().peer_addresses().unwrap(), [addr]);
    assert_eq!(report.peer_errors, Vec::<String>::new());
}

#[test]
fn cached_peer_handshake_failure_is_reported() {
    let a = device("A", 23);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let a_generation = generation(&a);
    a.inner
        .store()
        .note_peer(
            a_generation,
            &WireDevice {
                id: "phone".into(),
                name: "Phone".into(),
                platform: Platform::Android,
            },
            &addr.to_string(),
            true,
        )
        .unwrap();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        drop(stream);
    });
    let peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        fake(vec![]),
        generation(&a),
        false,
        false,
    )
    .unwrap();
    let mut report = empty_report();
    peers.sync(&a.inner, &mut report);
    assert_eq!(report.peer_errors.len(), 1);
    assert_eq!(report.peers, 0);
    server.join().unwrap();
}

#[test]
fn relay_pull_storage_failure_stays_typed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let a = Dwell::open(path.to_string_lossy().into(), "A".into(), Platform::Linux).unwrap();
    let relay = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}", relay.server_addr().to_ip().unwrap());
    let code = sync::encode_code(&[24; 32]);
    a.set_sync_config(Some(SyncConfig {
        server_url: Some(url),
        sync_code: code.clone(),
    }))
    .unwrap();
    let keys = Keys::derive(&code).unwrap();
    let batch = Batch {
        device: WireDevice {
            id: "remote".into(),
            name: "Phone".into(),
            platform: Platform::Android,
        },
        spans: vec![],
        filters: None,
        sender: None,
    };
    let mut envelope = serde_json::to_value(keys.seal("remote", &batch)).unwrap();
    envelope["cursor"] = 1.into();
    let server = thread::spawn(move || {
        relay
            .recv()
            .unwrap()
            .respond(tiny_http::Response::from_string(
                serde_json::json!({"batches": [envelope], "more": false, "head": 1}).to_string(),
            ))
            .unwrap();
    });
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch("CREATE TRIGGER refuse_remote BEFORE INSERT ON devices WHEN NEW.id = 'remote' BEGIN SELECT RAISE(ABORT, 'disk full'); END;").unwrap();
    a.peers.lock().unwrap().running = Some(
        Peers::with_discovery(
            Arc::downgrade(&a.inner),
            fake(vec![]),
            generation(&a),
            false,
            false,
        )
        .unwrap(),
    );
    assert_eq!(
        a.sync_now().unwrap().relay_error,
        Some(DwellError::Storage("disk full".into()))
    );
    server.join().unwrap();
}

#[test]
fn changing_only_the_relay_keeps_the_running_lan_coordinator() {
    let a = device("A", 25);
    let peers = Peers::with_discovery(
        Arc::downgrade(&a.inner),
        fake(vec![]),
        generation(&a),
        false,
        false,
    )
    .unwrap();
    a.peers.lock().unwrap().running = Some(peers.clone());
    for url in [Some("https://sync.example.com/".into()), Some("   ".into())] {
        a.set_relay_url(url).unwrap();
        let state = a.peers.lock().unwrap();
        assert!(Arc::ptr_eq(state.running.as_ref().unwrap(), &peers));
        assert_eq!(generation(&a), 1);
    }
    assert_eq!(a.sync_config().unwrap().unwrap().server_url, None);
}

fn browsing(dwell: &Dwell) {
    dwell
        .record_interval(
            0,
            10_000,
            Activity {
                app_id: "chrome".into(),
                app_name: "Chrome".into(),
                web: Some(WebPage {
                    url: "https://mail.example.com/".into(),
                }),
            },
        )
        .unwrap();
}

fn meta_of(dwell: &Dwell, key: &str) -> Option<String> {
    dwell.inner.store().meta(key).unwrap()
}

fn shows_hidden_site(dwell: &Dwell) -> bool {
    dwell
        .recent_spans(10)
        .unwrap()
        .iter()
        .any(|s| s.domain.is_some())
}

#[test]
fn both_session_roles_adopt_newer_filters_and_run_maintenance() {
    let (a, responder, initiator) = (device("A", 10), device("B", 10), device("C", 10));
    a.add_site_filter("example.com".into()).unwrap();
    browsing(&responder);
    browsing(&initiator);
    link(&a, &responder);
    link(&initiator, &a);
    for d in [&responder, &initiator] {
        assert_eq!(d.site_filters().unwrap(), ["example.com"]);
        assert!(!shows_hidden_site(d));
        assert_eq!(meta_of(d, meta::FILTERS_VACUUMED).as_deref(), Some("1"));
        assert_eq!(meta_of(d, meta::FILTERS_CHECKPOINT_PENDING), None);
    }
}

#[test]
fn a_session_cut_off_after_adopting_filters_already_ran_maintenance() {
    let (a, b) = (device("A", 11), device("B", 11));
    browsing(&b);
    let (mut wire, responder) = raw_responder(&b);
    let mut newer = hello(&a);
    newer["Hello"]["filters"] =
        serde_json::json!({"domains": ["example.com"], "set_at_ms": 5, "set_by": a.device().id});
    wire.send(&newer).unwrap();
    let _: serde_json::Value = wire.receive().unwrap();
    drop(wire);
    assert!(responder.join().unwrap().is_err());
    assert_eq!(b.site_filters().unwrap(), ["example.com"]);
    assert!(!shows_hidden_site(&b));
    assert_eq!(meta_of(&b, meta::FILTERS_VACUUMED).as_deref(), Some("1"));
    assert_eq!(meta_of(&b, meta::FILTERS_CHECKPOINT_PENDING), None);
}

/// Every batch carries the filters once any are set. With nothing newer, a
/// session leaves a checkpoint marked pending by hand alone.
#[test]
fn a_session_with_known_filters_runs_no_maintenance() {
    let (a, b) = (device("A", 12), device("B", 12));
    a.add_site_filter("example.com".into()).unwrap();
    link(&a, &b);
    a.record_interval(20_000, 30_000, terminal()).unwrap();
    b.record_interval(40_000, 50_000, terminal()).unwrap();
    for d in [&a, &b] {
        d.inner
            .store()
            .set_meta(meta::FILTERS_CHECKPOINT_PENDING, Some("1"))
            .unwrap();
    }
    let outcome = link(&a, &b);
    assert_eq!((outcome.pushed, outcome.pulled), (1, 1));
    for d in [&a, &b] {
        assert_eq!(
            meta_of(d, meta::FILTERS_CHECKPOINT_PENDING).as_deref(),
            Some("1")
        );
    }
}

/// Starts a relay in-process and returns its URL and the path of its database.
fn relay(dir: &tempfile::TempDir) -> (String, std::path::PathBuf) {
    let path = dir.path().join("relay.db");
    let conn = dwell_server::open_db(&path.to_string_lossy()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                dwell_server::serve(tokio::net::TcpListener::from_std(listener).unwrap(), conn)
                    .await
                    .unwrap();
            });
    });
    (url, path)
}

/// A device on code 21 with `url` as its relay and no LAN discovery, so
/// `sync_now` only talks to the relay.
fn on_relay(name: &str, url: Option<&str>) -> Arc<Dwell> {
    let d = device(name, 21);
    d.set_sync_config(Some(SyncConfig {
        server_url: url.map(str::to_owned),
        sync_code: sync::encode_code(&[21; 32]),
    }))
    .unwrap();
    let peers = Peers::with_discovery(
        Arc::downgrade(&d.inner),
        fake(vec![]),
        generation(&d),
        false,
        false,
    )
    .unwrap();
    d.peers.lock().unwrap().running = Some(peers);
    d
}

/// Origins of the batches on the relay, in upload order.
fn relay_origins(path: &std::path::Path) -> Vec<String> {
    let conn = rusqlite::Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare("SELECT device_id FROM batches ORDER BY cursor")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Puts one empty batch on the relay and has each device pull it, so their
/// later pulls continue from a cursor past 0, as on a device already in sync.
fn settle(url: &str, devices: &[&Arc<Dwell>]) {
    let keys = Keys::derive(&sync::encode_code(&[21; 32])).unwrap();
    sync::Client::new(url, keys)
        .push(&Batch {
            device: WireDevice {
                id: "seed".into(),
                name: "Seed".into(),
                platform: Platform::Linux,
            },
            spans: vec![],
            filters: None,
            sender: None,
        })
        .unwrap();
    for d in devices {
        d.sync_now().unwrap();
    }
}

fn pushed(d: &Dwell) -> u64 {
    let report = d.sync_now().unwrap();
    assert_eq!(report.relay_error, None);
    report.pushed_spans
}

#[test]
fn lan_peers_leave_an_origin_that_uploads_itself_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let (url, db) = relay(&dir);
    let (a, b, c) = (
        on_relay("A", Some(&url)),
        on_relay("B", Some(&url)),
        on_relay("C", Some(&url)),
    );
    settle(&url, &[&a, &c]);
    b.record_interval(0, 60_000, terminal()).unwrap();
    assert_eq!(pushed(&b), 1);
    for minute in 1..4 {
        b.record_interval(minute * 60_000, (minute + 1) * 60_000, terminal())
            .unwrap();
        link(&a, &b);
        link(&c, &b);
        assert_eq!(pushed(&a), 0);
        assert_eq!(pushed(&c), 0);
        assert_eq!(pushed(&b), 1);
    }
    assert_eq!(relay_origins(&db)[1..], vec![b.device().id; 4]);
    let joining = on_relay("D", Some(&url));
    assert_eq!(joining.sync_now().unwrap().pulled_spans, 4);
}

#[test]
fn a_lan_only_origin_reaches_a_relay_only_device_through_a_peer() {
    let dir = tempfile::tempdir().unwrap();
    let (url, _) = relay(&dir);
    let (a, lan_only, relay_only) = (
        on_relay("A", Some(&url)),
        on_relay("L", None),
        on_relay("R", Some(&url)),
    );
    for minute in 0..3 {
        lan_only
            .record_interval(minute * 60_000, (minute + 1) * 60_000, terminal())
            .unwrap();
        link(&a, &lan_only);
        assert_eq!(pushed(&a), 1);
        assert_eq!(relay_only.sync_now().unwrap().pulled_spans, 1);
    }
}

#[test]
fn an_origin_that_stops_uploading_is_forwarded_again_after_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let (url, db) = relay(&dir);
    let (a, b, relay_only) = (
        on_relay("A", Some(&url)),
        on_relay("B", Some(&url)),
        on_relay("R", Some(&url)),
    );
    settle(&url, &[&a]);
    b.record_interval(0, 60_000, terminal()).unwrap();
    assert_eq!(pushed(&b), 1);
    b.set_relay_url(None).unwrap();
    b.record_interval(60_000, 120_000, terminal()).unwrap();
    link(&a, &b);
    assert_eq!(pushed(&a), 0);

    let stale = crate::now_ms() - crate::store::SELF_UPLOAD_WINDOW_MS - 1;
    let uploaders = format!(r#"{{"{}":{stale}}}"#, b.device().id);
    a.inner
        .store()
        .set_meta(meta::RELAY_UPLOADERS, Some(&uploaders))
        .unwrap();
    assert_eq!(pushed(&a), 1);
    assert_eq!(relay_only.sync_now().unwrap().pulled_spans, 2);

    // A clock set back leaves a time in the future, which counts as stale too.
    b.record_interval(120_000, 180_000, terminal()).unwrap();
    link(&a, &b);
    let ahead = crate::now_ms() + 60_000;
    let uploaders = format!(r#"{{"{}":{ahead}}}"#, b.device().id);
    a.inner
        .store()
        .set_meta(meta::RELAY_UPLOADERS, Some(&uploaders))
        .unwrap();
    assert_eq!(pushed(&a), 1);
    assert_eq!(relay_origins(&db)[1..], vec![b.device().id; 3]);

    // Back on the relay, B skips the rows A already forwarded.
    b.set_relay_url(Some(url)).unwrap();
    assert_eq!(pushed(&b), 0);
    b.record_interval(180_000, 240_000, terminal()).unwrap();
    assert_eq!(pushed(&b), 1);
    assert_eq!(relay_only.sync_now().unwrap().pulled_spans, 2);
}

/// Seals `d`'s next relay batch as a build without `sender` would and
/// uploads it.
fn push_as_old_client(d: &Dwell, url: &str) {
    let keys = Keys::derive(&sync::encode_code(&[21; 32])).unwrap();
    let store = d.inner.store();
    let batch = store
        .next_batch(&keys.space_id, &store.relay_vector().unwrap())
        .unwrap()
        .unwrap();
    assert!(batch.sender.is_none());
    sync::Client::new(url, keys).push(&batch).unwrap();
}

#[test]
fn an_origin_on_an_old_build_is_still_forwarded() {
    let dir = tempfile::tempdir().unwrap();
    let (url, db) = relay(&dir);
    let (a, old) = (on_relay("A", Some(&url)), on_relay("O", Some(&url)));
    old.record_interval(0, 60_000, terminal()).unwrap();
    push_as_old_client(&old, &url);
    old.record_interval(60_000, 120_000, terminal()).unwrap();
    link(&a, &old);
    assert_eq!(pushed(&a), 1);
    assert_eq!(relay_origins(&db), vec![old.device().id; 2]);
}

#[test]
fn rows_an_old_peer_forwarded_are_not_uploaded_again() {
    let dir = tempfile::tempdir().unwrap();
    let (url, db) = relay(&dir);
    let (old_peer, b) = (on_relay("P", Some(&url)), on_relay("B", Some(&url)));
    b.record_interval(0, 60_000, terminal()).unwrap();
    b.record_interval(60_000, 120_000, terminal()).unwrap();
    link(&old_peer, &b);
    push_as_old_client(&old_peer, &url);
    // A row B changed since then still goes up, at its new rev.
    b.record_interval(60_000, 150_000, terminal()).unwrap();
    assert_eq!(pushed(&b), 1);
    assert_eq!(relay_origins(&db), vec![b.device().id; 2]);
    let joining = on_relay("D", Some(&url));
    joining.sync_now().unwrap();
    let mut spans = joining.recent_spans(10).unwrap();
    spans.sort_by_key(|s| s.start_ms);
    assert_eq!(
        spans.iter().map(|s| (s.end_ms, s.rev)).collect::<Vec<_>>(),
        vec![(60_000, 1), (150_000, 3)]
    );
}

#[test]
fn own_rows_the_relay_holds_under_other_ids_are_still_uploaded() {
    let dir = tempfile::tempdir().unwrap();
    let (url, _) = relay(&dir);
    let b = on_relay("B", Some(&url));
    b.record_interval(0, 60_000, terminal()).unwrap();
    b.record_interval(60_000, 120_000, terminal()).unwrap();
    // The relay holds revs 1 and 2 of B under other span ids, as it would
    // after B was restored from an older backup.
    let mut spans = b.recent_spans(10).unwrap();
    for span in &mut spans {
        span.id = format!("old-{}", span.id);
    }
    let keys = Keys::derive(&sync::encode_code(&[21; 32])).unwrap();
    sync::Client::new(&url, keys)
        .push(&Batch {
            device: WireDevice {
                id: b.device().id,
                name: "B".into(),
                platform: Platform::Linux,
            },
            spans,
            filters: None,
            sender: Some("someone".into()),
        })
        .unwrap();
    assert_eq!(pushed(&b), 2);
}

#[test]
fn a_catch_up_through_old_self_uploads_does_not_hold_an_origin_back() {
    let dir = tempfile::tempdir().unwrap();
    let (url, _) = relay(&dir);
    let lan_only = on_relay("L", Some(&url));
    lan_only.record_interval(0, 60_000, terminal()).unwrap();
    assert_eq!(pushed(&lan_only), 1);
    lan_only.set_relay_url(None).unwrap();
    // Another device uploads a page of batches after L's last own upload.
    let client = sync::Client::new(&url, Keys::derive(&sync::encode_code(&[21; 32])).unwrap());
    for _ in 0..sync::PULL_PAGE {
        client
            .push(&Batch {
                device: WireDevice {
                    id: "other".into(),
                    name: "O".into(),
                    platform: Platform::Linux,
                },
                spans: vec![],
                filters: None,
                sender: Some("other".into()),
            })
            .unwrap();
    }
    let joining = on_relay("N", Some(&url));
    lan_only
        .record_interval(60_000, 120_000, terminal())
        .unwrap();
    link(&joining, &lan_only);
    assert_eq!(pushed(&joining), 1);
}

#[test]
fn recording_an_uploader_drops_stale_and_future_times() {
    let dir = tempfile::tempdir().unwrap();
    let (url, _) = relay(&dir);
    let (a, c) = (on_relay("A", Some(&url)), on_relay("C", Some(&url)));
    settle(&url, &[&a]);
    let now = crate::now_ms();
    let window = crate::store::SELF_UPLOAD_WINDOW_MS;
    let record = format!(
        r#"{{"ahead":{},"old":{},"recent":{}}}"#,
        now + 86_400_000,
        now - window - 1,
        now - 60_000
    );
    a.inner
        .store()
        .set_meta(meta::RELAY_UPLOADERS, Some(&record))
        .unwrap();
    c.record_interval(0, 60_000, terminal()).unwrap();
    assert_eq!(pushed(&c), 1);
    a.sync_now().unwrap();
    let record: std::collections::BTreeMap<String, i64> = serde_json::from_str(
        &a.inner
            .store()
            .meta(meta::RELAY_UPLOADERS)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let mut expected = vec![c.device().id, "recent".to_owned()];
    expected.sort();
    assert_eq!(record.into_keys().collect::<Vec<_>>(), expected);
}

#[test]
fn a_join_that_fits_on_one_page_records_no_uploader() {
    let dir = tempfile::tempdir().unwrap();
    let (url, _) = relay(&dir);
    let lan_only = on_relay("L", Some(&url));
    lan_only.record_interval(0, 60_000, terminal()).unwrap();
    assert_eq!(pushed(&lan_only), 1);
    lan_only.set_relay_url(None).unwrap();
    // One batch short of the catch-up test above, so the join reads L's
    // upload on its only page.
    let client = sync::Client::new(&url, Keys::derive(&sync::encode_code(&[21; 32])).unwrap());
    for _ in 0..sync::PULL_PAGE - 1 {
        client
            .push(&Batch {
                device: WireDevice {
                    id: "other".into(),
                    name: "O".into(),
                    platform: Platform::Linux,
                },
                spans: vec![],
                filters: None,
                sender: Some("other".into()),
            })
            .unwrap();
    }
    let joining = on_relay("N", Some(&url));
    lan_only
        .record_interval(60_000, 120_000, terminal())
        .unwrap();
    link(&joining, &lan_only);
    assert_eq!(pushed(&joining), 1);
    assert_eq!(
        joining.inner.store().meta(meta::RELAY_UPLOADERS).unwrap(),
        None
    );
}
