use std::io::Read;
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
        let mut permit = limits.reserve(&stream).unwrap();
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
    let mut permit = limits.reserve(&stream).unwrap();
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
        let mut permit = limits.reserve(&stream).unwrap();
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
    assert!(matches!(initiator, Err(DwellError::PeerRefused)));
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
    };
    let mut store = c.inner.store();
    store.merge_remote(generation(&a), &batch, None).unwrap();
    batch.spans[0].domain = None;
    store.merge_remote(generation(&a), &batch, None).unwrap();
    batch.spans[0].domain = Some("retained.example".into());
    store.merge_remote(generation(&a), &batch, None).unwrap();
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
    b.inner
        .store()
        .merge_remote(b_generation, &batch, None)
        .unwrap();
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
    };
    let b_generation = generation(&b);
    b.inner
        .store()
        .merge_remote(b_generation, &batch, None)
        .unwrap();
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
    wire.send(&hello(&a)).unwrap();
    drop(wire);
    assert!(responder.join().unwrap().is_err());
    assert_eq!(b.devices().unwrap().len(), 2);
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
}

fn fake(found: Vec<Found>) -> Arc<FakeDiscovery> {
    Arc::new(FakeDiscovery(Mutex::new(found)))
}

fn empty_report() -> SyncReport {
    SyncReport {
        peers: 0,
        peer_errors: vec![],
        pushed_spans: 0,
        pulled_spans: 0,
        skipped_batches: 0,
        finished_at_ms: 0,
    }
}

#[test]
fn fake_discovery_counts_one_peer_and_skips_self_and_foreign_tags() {
    let (a, b) = (device("A", 9), device("B", 9));
    let b_peers =
        Peers::with_discovery(Arc::downgrade(&b.inner), fake(vec![]), true, false).unwrap();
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
    let a_peers =
        Peers::with_discovery(Arc::downgrade(&a.inner), discovery.clone(), true, false).unwrap();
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
                }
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
        let peers =
            Peers::with_discovery(Arc::downgrade(&d.inner), fake(vec![]), false, false).unwrap();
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
        let mut permit = limits.reserve(&stream).unwrap();
        permit.authenticated();
        permits.push(permit);
    }
    assert!(limits.reserve(&clients[0]).is_err());
    drop(permits);
    let _first = limits.reserve(&clients[0]).unwrap();
    let _second = limits.reserve(&clients[1]).unwrap();
    assert!(limits.reserve(&clients[2]).is_err());
    limits.stop();
    assert!(limits.reserve(&clients[2]).is_err());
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
