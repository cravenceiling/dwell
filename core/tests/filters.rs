use dwell_core::{
    Activity, DomainUsage, Dwell, DwellError, Goal, GoalTarget, Platform, SummaryQuery, WebPage,
};

fn open() -> std::sync::Arc<Dwell> {
    Dwell::open(":memory:".into(), "box".into(), Platform::Linux).unwrap()
}
fn chrome(url: Option<&str>) -> Activity {
    Activity {
        app_id: "com.android.chrome".into(),
        app_name: "Chrome".into(),
        web: url.map(|url| WebPage { url: url.into() }),
    }
}
fn query() -> SummaryQuery {
    SummaryQuery {
        start_ms: 0,
        end_ms: 100_000,
        bucket_ms: 0,
        device_id: None,
    }
}
fn hint(m: &Dwell, at: i64, url: &str) {
    m.web_hint(at, "chrome".into(), WebPage { url: url.into() })
        .unwrap();
}

#[test]
fn normalizes_sorts_deduplicates_and_limits_filters() {
    let m = open();
    assert_eq!(
        m.add_site_filter("https://www.Example.com/x".into())
            .unwrap(),
        "example.com"
    );
    assert_eq!(
        m.add_site_filter("example.com".into()).unwrap(),
        "example.com"
    );
    assert!(matches!(
        m.add_site_filter("cats".into()),
        Err(DwellError::InvalidArgument(_))
    ));
    m.add_site_filter("a.example".into()).unwrap();
    assert_eq!(m.site_filters().unwrap(), ["a.example", "example.com"]);
    for n in 0..198 {
        m.add_site_filter(format!("site{n}.example")).unwrap();
    }
    assert!(matches!(
        m.add_site_filter("extra.example".into()),
        Err(DwellError::InvalidArgument(_))
    ));
    assert_eq!(m.site_filters().unwrap().len(), 200);
}

#[test]
fn hidden_hints_keep_browser_time_without_splitting_heartbeats() {
    let m = open();
    m.add_site_filter("example.com".into()).unwrap();
    hint(&m, 0, "mail.example.com");
    for at in (0..=60_000).step_by(5_000) {
        m.heartbeat(at, Some(chrome(None))).unwrap();
    }
    let s = m.summary(query()).unwrap();
    assert_eq!(s.apps[0].total_ms, 60_000);
    assert_eq!(
        s.apps[0].domains,
        [DomainUsage {
            domain: "".into(),
            total_ms: 60_000
        }]
    );
    assert_eq!(s.sites, []);
    assert_eq!(m.recent_spans(100).unwrap().len(), 1);
}

#[test]
fn a_hidden_hint_ends_the_previous_site_at_once() {
    let m = open();
    m.add_site_filter("example.com".into()).unwrap();
    hint(&m, 0, "youtube.com");
    hint(&m, 20_000, "example.com");
    for at in (0..=40_000).step_by(5_000) {
        m.heartbeat(at, Some(chrome(None))).unwrap();
    }
    let s = m.summary(query()).unwrap();
    assert_eq!(s.apps[0].total_ms, 40_000);
    assert_eq!(
        s.apps[0].domains,
        [
            DomainUsage {
                domain: "".into(),
                total_ms: 20_000
            },
            DomainUsage {
                domain: "youtube.com".into(),
                total_ms: 20_000
            }
        ]
    );
}

#[test]
fn direct_pages_and_android_interval_splits_hide_sites() {
    let m = open();
    m.add_site_filter("example.com".into()).unwrap();
    for at in (0..=20_000).step_by(5_000) {
        m.heartbeat(at, Some(chrome(Some("https://mail.example.com/x"))))
            .unwrap();
    }
    m.flush(20_000).unwrap();
    hint(&m, 30_000, "example.com");
    hint(&m, 40_000, "a.b.example.com");
    m.record_interval(30_000, 60_000, chrome(None)).unwrap();
    assert_eq!(m.summary(query()).unwrap().sites, []);
    assert_eq!(m.summary(query()).unwrap().total_ms, 50_000);
    assert_eq!(m.recent_spans(100).unwrap().len(), 2);
}

#[test]
fn matching_respects_label_boundaries_and_exact_ip_addresses() {
    let m = open();
    for f in ["example.com", "127.0.0.1", "[::1]", "a_b.example"] {
        m.add_site_filter(f.into()).unwrap();
    }
    for (n, url) in [
        "notexample.com",
        "example.com.au",
        "a.b.example.com",
        "127.0.0.1",
        "127.0.0.2",
        "[::1]",
        "[::2]",
        "a_b.example",
        "axb.example",
    ]
    .iter()
    .enumerate()
    {
        m.record_interval(
            n as i64 * 10_000,
            n as i64 * 10_000 + 5_000,
            chrome(Some(url)),
        )
        .unwrap();
    }
    assert_eq!(
        m.summary(query())
            .unwrap()
            .sites
            .into_iter()
            .map(|d| d.domain)
            .collect::<Vec<_>>(),
        [
            "127.0.0.2",
            "[::2]",
            "axb.example",
            "example.com.au",
            "notexample.com"
        ]
    );
}

#[test]
fn adding_scrubs_history_and_goals_and_removal_only_affects_new_time() {
    let m = open();
    hint(&m, 0, "mail.example.com");
    m.record_interval(0, 20_000, chrome(None)).unwrap();
    let old_rev = m.recent_spans(1).unwrap()[0].rev;
    m.set_goals(vec![
        Goal {
            target: GoalTarget::Site {
                domain: "mail.example.com".into(),
            },
            daily_limit_ms: 300_000,
        },
        Goal {
            target: GoalTarget::Total,
            daily_limit_ms: 300_000,
        },
    ])
    .unwrap();
    m.add_site_filter("example.com".into()).unwrap();
    assert_eq!(m.summary(query()).unwrap().total_ms, 20_000);
    assert_eq!(m.summary(query()).unwrap().sites, []);
    let scrubbed = &m.recent_spans(1).unwrap()[0];
    assert_eq!(scrubbed.domain, None);
    assert!(scrubbed.rev > old_rev);
    assert_eq!(
        m.goals().unwrap(),
        [Goal {
            target: GoalTarget::Total,
            daily_limit_ms: 300_000
        }]
    );
    m.remove_site_filter("example.com".into()).unwrap();
    m.record_interval(0, 20_000, chrome(None)).unwrap();
    assert_eq!(m.summary(query()).unwrap().sites, []);
    m.record_interval(30_000, 40_000, chrome(Some("example.com")))
        .unwrap();
    assert_eq!(
        m.summary(query()).unwrap().sites,
        [DomainUsage {
            domain: "example.com".into(),
            total_ms: 10_000
        }]
    );
    m.record_interval(0, 0, chrome(None)).unwrap();
    assert_eq!(m.summary(query()).unwrap().total_ms, 10_000);
}

#[test]
fn scrubbing_treats_underscores_as_domain_characters() {
    let m = open();
    m.record_interval(0, 10_000, chrome(Some("a_b.example")))
        .unwrap();
    m.record_interval(20_000, 30_000, chrome(Some("axb.example")))
        .unwrap();
    m.add_site_filter("a_b.example".into()).unwrap();
    assert_eq!(
        m.summary(query()).unwrap().sites,
        [DomainUsage {
            domain: "axb.example".into(),
            total_ms: 10_000
        }]
    );
    assert_eq!(m.summary(query()).unwrap().total_ms, 20_000);
}

#[test]
fn an_ip_filter_scrubs_only_the_exact_address() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.db");
    let m = Dwell::open(
        path.to_string_lossy().into_owned(),
        "box".into(),
        Platform::Linux,
    )
    .unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("INSERT INTO spans (device_id, id, start_ms, end_ms, app_id, app_name, domain, rev)
        VALUES ('remote', 'suffix', 40000, 50000, 'com.android.chrome', 'Chrome', 'host.10.0.0.1', 1)").unwrap();
    for (n, host) in ["10.0.0.1", "110.0.0.1"].iter().enumerate() {
        m.record_interval(
            n as i64 * 20_000,
            n as i64 * 20_000 + 10_000,
            chrome(Some(host)),
        )
        .unwrap();
    }
    m.add_site_filter("10.0.0.1".into()).unwrap();
    assert_eq!(
        m.summary(query()).unwrap().sites,
        [
            DomainUsage {
                domain: "110.0.0.1".into(),
                total_ms: 10_000
            },
            DomainUsage {
                domain: "host.10.0.0.1".into(),
                total_ms: 10_000
            }
        ]
    );
    assert_eq!(m.summary(query()).unwrap().total_ms, 30_000);
}

#[test]
fn adding_a_filter_clears_previously_pruned_hint_bytes_without_live_matches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.db");
    let m = Dwell::open(
        path.to_string_lossy().into_owned(),
        "box".into(),
        Platform::Linux,
    )
    .unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA secure_delete = OFF;").unwrap();
    let domain = "pruned-before-secure-delete.example.com";
    conn.execute(
        "INSERT INTO web_hints VALUES (0, 'chrome', 1, ?1)",
        [domain],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO web_hints VALUES (100, 'chrome', 1, 'kept.example')",
        [],
    )
    .unwrap();
    conn.execute_batch("DELETE FROM web_hints WHERE at_ms = 0; PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    assert!(
        std::fs::read(&path)
            .unwrap()
            .windows(domain.len())
            .any(|w| w == domain.as_bytes())
    );
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM web_hints WHERE domain = ?1",
            [domain],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    m.add_site_filter("example.com".into()).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let bytes = std::fs::read(format!("{}{suffix}", path.display())).unwrap();
        assert!(
            !bytes.windows(domain.len()).any(|w| w == domain.as_bytes()),
            "{suffix}"
        );
    }
}

#[test]
fn a_second_filter_scrubs_without_vacuuming_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.db");
    let m = Dwell::open(
        path.to_string_lossy().into_owned(),
        "box".into(),
        Platform::Linux,
    )
    .unwrap();
    m.add_site_filter("first.example".into()).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        conn.query_row(
            "SELECT value FROM meta WHERE key = 'filters_vacuumed'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "1"
    );
    conn.execute_batch("CREATE TABLE padding (value BLOB); INSERT INTO padding VALUES (zeroblob(262144)); DROP TABLE padding;").unwrap();
    let free_pages = || {
        conn.pragma_query_value(None, "freelist_count", |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert!(free_pages() > 0);
    hint(&m, 0, "second.example");
    m.add_site_filter("second.example".into()).unwrap();
    assert!(free_pages() > 0);
    assert_eq!(
        conn.query_row("SELECT domain FROM web_hints", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        ""
    );
}
