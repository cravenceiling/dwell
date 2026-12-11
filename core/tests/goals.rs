use dwell_core::{Dwell, DwellError, Goal, GoalTarget, Platform};

fn open() -> (tempfile::TempDir, std::path::PathBuf, std::sync::Arc<Dwell>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("goals.db");
    let core = Dwell::open(
        path.to_string_lossy().into(),
        "Test".into(),
        Platform::Macos,
    )
    .unwrap();
    (dir, path, core)
}

fn goal(target: GoalTarget, daily_limit_ms: i64) -> Goal {
    Goal {
        target,
        daily_limit_ms,
    }
}

fn app(key: &str) -> GoalTarget {
    GoalTarget::App {
        app_key: key.into(),
        name: key.to_uppercase(),
    }
}

fn site(domain: &str) -> GoalTarget {
    GoalTarget::Site {
        domain: domain.into(),
    }
}

fn meta_rows(path: &std::path::Path) -> i64 {
    rusqlite::Connection::open(path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM meta WHERE key = 'goals'", [], |r| {
            r.get(0)
        })
        .unwrap()
}

#[test]
fn round_trip_keeps_order() {
    let (_dir, _path, core) = open();
    assert_eq!(core.goals().unwrap(), vec![]);
    let goals = vec![
        goal(site("github.com"), 3_600_000),
        goal(GoalTarget::Total, 86_400_000),
        goal(app("chrome"), 300_000),
    ];
    core.set_goals(goals.clone()).unwrap();
    assert_eq!(core.goals().unwrap(), goals);
}

#[test]
fn empty_list_removes_the_row() {
    let (_dir, path, core) = open();
    core.set_goals(vec![goal(GoalTarget::Total, 3_600_000)])
        .unwrap();
    assert_eq!(meta_rows(&path), 1);
    core.set_goals(vec![]).unwrap();
    assert_eq!(meta_rows(&path), 0);
    assert_eq!(core.goals().unwrap(), vec![]);
}

#[test]
fn rejects_invalid_goals_and_keeps_the_old_ones() {
    let (_dir, _path, core) = open();
    let kept = vec![goal(GoalTarget::Total, 3_600_000)];
    core.set_goals(kept.clone()).unwrap();
    let too_many: Vec<_> = (0..51)
        .map(|n| goal(site(&format!("{n}.example")), 3_600_000))
        .collect();
    let bad = [
        vec![goal(GoalTarget::Total, 60_000)],
        vec![goal(GoalTarget::Total, 299_999)],
        vec![goal(GoalTarget::Total, 86_400_001)],
        vec![
            goal(app("chrome"), 3_600_000),
            goal(app("chrome"), 7_200_000),
        ],
        vec![
            goal(app("chrome"), 3_600_000),
            goal(
                GoalTarget::App {
                    app_key: "chrome".into(),
                    name: "Google Chrome".into(),
                },
                7_200_000,
            ),
        ],
        vec![goal(app(""), 3_600_000)],
        vec![goal(site(""), 3_600_000)],
        too_many,
    ];
    for goals in bad {
        assert!(matches!(
            core.set_goals(goals),
            Err(DwellError::InvalidArgument(_))
        ));
    }
    assert_eq!(core.goals().unwrap(), kept);
}

#[test]
fn accepts_the_limits() {
    let (_dir, _path, core) = open();
    let fifty: Vec<_> = (0..50)
        .map(|n| goal(site(&format!("{n}.example")), 300_000))
        .collect();
    core.set_goals(fifty.clone()).unwrap();
    assert_eq!(core.goals().unwrap(), fifty);
    core.set_goals(vec![goal(GoalTarget::Total, 300_000)])
        .unwrap();
    assert_eq!(core.goals().unwrap()[0].daily_limit_ms, 300_000);
    core.set_goals(vec![goal(GoalTarget::Total, 86_400_000)])
        .unwrap();
}

#[test]
fn unparsable_stored_value_reads_as_no_goals() {
    let (_dir, path, core) = open();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('goals', 'not json')",
            [],
        )
        .unwrap();
    assert_eq!(core.goals().unwrap(), vec![]);
}
