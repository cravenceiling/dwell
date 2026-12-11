use std::fs;
use std::path::Path;

pub fn database(old: &Path, new: &Path, stop_old: impl FnOnce() -> bool) -> Result<bool, String> {
    if new.join("dwell.db").exists() || !(old.is_dir() || new.join("spentday.db").exists()) {
        return Ok(false);
    }
    if !stop_old() {
        return Err("Quit Spent Day, then reopen Dwell to migrate its database.".into());
    }
    let moved = old.is_dir();
    let migrate = || -> std::io::Result<()> {
        if moved {
            fs::rename(old, new)?;
        }
        // Move the sidecars first so an interrupted migration can resume before the DB opens.
        for suffix in ["-wal", "-shm", ""] {
            let source = new.join(format!("spentday.db{suffix}"));
            if source.exists() {
                fs::rename(source, new.join(format!("dwell.db{suffix}")))?;
            }
        }
        Ok(())
    };
    migrate().map_err(|error| format!("Could not migrate the database: {error}"))?;
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_the_folder_database_and_sidecars_once() {
        for (old_name, new_name) in [
            ("SpentDay", "Dwell"),
            ("SpentDay Dev", "Dwell Dev"),
            ("spentday", "dwell"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let old = root.path().join(old_name);
            let new = root.path().join(new_name);
            fs::create_dir(&old).unwrap();
            for (name, bytes) in [
                ("spentday.db", "database"),
                ("spentday.db-wal", "wal"),
                ("spentday.db-shm", "shm"),
                ("other", "settings"),
            ] {
                fs::write(old.join(name), bytes).unwrap();
            }
            assert!(database(&old, &new, || true).unwrap());
            assert!(!database(&old, &new, || panic!("already migrated")).unwrap());
            assert!(!old.exists());
            let mut names = fs::read_dir(&new)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>();
            names.sort();
            assert_eq!(names, ["dwell.db", "dwell.db-shm", "dwell.db-wal", "other"]);
            for (name, bytes) in [
                ("dwell.db", "database"),
                ("dwell.db-wal", "wal"),
                ("dwell.db-shm", "shm"),
                ("other", "settings"),
            ] {
                assert_eq!(fs::read_to_string(new.join(name)).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn an_existing_database_leaves_both_folders_untouched() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("spentday");
        let new = root.path().join("dwell");
        fs::create_dir(&old).unwrap();
        fs::create_dir(&new).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            fs::write(old.join(format!("spentday.db{suffix}")), "old").unwrap();
            fs::write(new.join(format!("dwell.db{suffix}")), "new").unwrap();
        }
        assert!(!database(&old, &new, || panic!("existing database")).unwrap());
        for suffix in ["", "-wal", "-shm"] {
            assert_eq!(
                fs::read_to_string(old.join(format!("spentday.db{suffix}"))).unwrap(),
                "old"
            );
            assert_eq!(
                fs::read_to_string(new.join(format!("dwell.db{suffix}"))).unwrap(),
                "new"
            );
        }
        assert_eq!(fs::read_dir(old).unwrap().count(), 3);
        assert_eq!(fs::read_dir(new).unwrap().count(), 3);
    }

    #[test]
    fn resumes_after_the_folder_and_one_sidecar_moved() {
        let root = tempfile::tempdir().unwrap();
        let new = root.path().join("Dwell");
        fs::create_dir(&new).unwrap();
        fs::write(new.join("spentday.db"), "database").unwrap();
        fs::write(new.join("dwell.db-wal"), "wal").unwrap();
        fs::write(new.join("spentday.db-shm"), "shm").unwrap();
        assert!(!database(&root.path().join("SpentDay"), &new, || true).unwrap());
        assert_eq!(
            fs::read_to_string(new.join("dwell.db")).unwrap(),
            "database"
        );
        assert_eq!(fs::read_to_string(new.join("dwell.db-wal")).unwrap(), "wal");
        assert_eq!(fs::read_to_string(new.join("dwell.db-shm")).unwrap(), "shm");
        assert_eq!(fs::read_dir(new).unwrap().count(), 3);
    }
    #[test]
    fn a_running_old_app_keeps_its_files_and_an_absent_old_folder_does_not_stop_it() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("spentday");
        let new = root.path().join("dwell");
        assert!(!database(&old, &new, || panic!("nothing to migrate")).unwrap());
        fs::create_dir(&old).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            fs::write(old.join(format!("spentday.db{suffix}")), suffix).unwrap();
        }
        assert_eq!(
            database(&old, &new, || false).unwrap_err(),
            "Quit Spent Day, then reopen Dwell to migrate its database."
        );
        assert!(!new.exists());
        assert_eq!(fs::read_dir(&old).unwrap().count(), 3);
        for suffix in ["", "-wal", "-shm"] {
            assert_eq!(
                fs::read_to_string(old.join(format!("spentday.db{suffix}"))).unwrap(),
                suffix
            );
        }
    }
}
