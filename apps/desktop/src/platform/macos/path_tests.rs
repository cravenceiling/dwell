use super::test_support::Scratch;
use super::*;
#[test]
fn folder_is_private_on_creation_and_upgrade() {
    let dir = Scratch::new();
    let folder = dir.0.join("Dwell");
    make_private_folder(&folder).unwrap();
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    make_private_folder(&folder).unwrap();
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(folder_name(Some("dev.cravenceiling.Dwell")), "Dwell");
    assert_eq!(
        folder_name(Some("dev.cravenceiling.Dwell.dev")),
        "Dwell Dev"
    );
}
#[test]
fn folder_failures_stop_startup() {
    let dir = Scratch::new();
    let locked = dir.0.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    let result = make_private_folder(&locked.join("Dwell"));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(result.unwrap_err().contains(&format!(
        "couldn't make its folder {}/Dwell private",
        locked.display()
    )));
    let file = dir.0.join("file");
    fs::write(&file, []).unwrap();
    assert!(make_private_folder(&file).is_err());
}
#[test]
fn override_is_verbatim_and_leaves_parent_permissions_alone() {
    let dir = Scratch::new();
    fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o755)).unwrap();
    let path = dir.0.join("custom.db").into_os_string();
    assert_eq!(
        resolve_db_path(
            Some(path.clone()),
            || panic!("override uses no default folder"),
            |_| panic!("override does not migrate"),
            |_| panic!("override does not move")
        )
        .unwrap(),
        path.to_str().unwrap()
    );
    assert_eq!(
        fs::metadata(&dir.0).unwrap().permissions().mode() & 0o777,
        0o755
    );
    use std::os::unix::ffi::OsStringExt;
    assert!(
        resolve_db_path(
            Some(std::ffi::OsString::from_vec(vec![0xff])),
            || unreachable!(),
            |_| unreachable!(),
            |_| unreachable!()
        )
        .is_err()
    );
}

#[test]
fn default_paths_migrate_both_bundle_folders_before_opening() {
    for (legacy, bundle) in [
        ("SpentDay", "dev.cravenceiling.Dwell"),
        ("SpentDay Dev", "dev.cravenceiling.Dwell.dev"),
    ] {
        let dir = Scratch::new();
        let old = dir.0.join(legacy);
        let new = dir.0.join(folder_name(Some(bundle)));
        fs::create_dir(&old).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            fs::write(old.join(format!("spentday.db{suffix}")), suffix).unwrap();
        }
        let path = resolve_db_path(
            None,
            || Ok(new.clone()),
            |old| {
                assert_eq!(
                    old,
                    if legacy.ends_with("Dev") {
                        "day.spent.SpentDay.dev"
                    } else {
                        "day.spent.SpentDay"
                    }
                );
                true
            },
            |old_bundle| {
                assert_eq!(
                    old_bundle,
                    if legacy.ends_with("Dev") {
                        "day.spent.SpentDay.dev"
                    } else {
                        "day.spent.SpentDay"
                    }
                );
                assert!(!old.exists());
            },
        )
        .unwrap();
        assert_eq!(path, new.join("dwell.db").to_str().unwrap());
        assert!(!old.exists());
        for suffix in ["", "-wal", "-shm"] {
            assert_eq!(
                fs::read_to_string(new.join(format!("dwell.db{suffix}"))).unwrap(),
                suffix
            );
        }
        assert_eq!(fs::read_dir(&new).unwrap().count(), 3);
        assert_eq!(
            resolve_db_path(
                None,
                || Ok(new.clone()),
                |_| panic!("already migrated"),
                |_| panic!("must not move twice")
            )
            .unwrap(),
            path
        );
    }
}

#[test]
fn a_running_legacy_app_leaves_its_database_and_sidecars_in_place() {
    let dir = Scratch::new();
    let old = dir.0.join("SpentDay");
    let new = dir.0.join("Dwell");
    fs::create_dir(&old).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        fs::write(old.join(format!("spentday.db{suffix}")), suffix).unwrap();
    }
    assert!(
        resolve_db_path(
            None,
            || Ok(new.clone()),
            |_| false,
            |_| panic!("must not move")
        )
        .unwrap_err()
        .contains("Quit Spent Day")
    );
    assert_eq!(fs::read_dir(&old).unwrap().count(), 3);
    assert!(!new.exists());
    for suffix in ["", "-wal", "-shm"] {
        assert_eq!(
            fs::read_to_string(old.join(format!("spentday.db{suffix}"))).unwrap(),
            suffix
        );
    }
}

#[test]
fn a_new_install_does_not_stop_an_old_app_or_run_upgrade_actions() {
    let dir = Scratch::new();
    let new = dir.0.join("Dwell");
    assert_eq!(
        resolve_db_path(
            None,
            || Ok(new.clone()),
            |_| panic!("no old folder"),
            |_| panic!("no folder moved")
        )
        .unwrap(),
        new.join("dwell.db").to_str().unwrap()
    );
    assert_eq!(fs::read_dir(new).unwrap().count(), 0);
}
