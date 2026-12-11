use clap::Parser;

/// Self-hostable Dwell sync server. Stores encrypted batches it cannot read.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(long, default_value = "127.0.0.1:8787")]
    listen: String,
    #[arg(long, default_value = "./dwell-server.db")]
    db: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    migrate_database(std::path::Path::new(&args.db))?;
    let conn = dwell_server::open_db(&args.db)?;
    let listener = tokio::net::TcpListener::bind(&args.listen).await?;
    eprintln!(
        "dwell-server listening on http://{} (db {})",
        listener.local_addr()?,
        args.db
    );
    dwell_server::serve(listener, conn).await?;
    Ok(())
}

fn migrate_database(path: &std::path::Path) -> std::io::Result<()> {
    if path
        .file_name()
        .is_none_or(|name| name != "dwell-server.db")
        || path.exists()
    {
        return Ok(());
    }
    let old = path.with_file_name("spentday-server.db");
    if !old.is_file() {
        return Ok(());
    }
    for suffix in ["-wal", "-shm", ""] {
        let mut source = old.as_os_str().to_os_string();
        source.push(suffix);
        if std::path::Path::new(&source).exists() {
            let mut destination = path.as_os_str().to_os_string();
            destination.push(suffix);
            std::fs::rename(source, destination)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_database_and_sidecars_to_the_default_name_once() {
        let dir = tempfile::tempdir().unwrap();
        for (suffix, content) in [("", "database"), ("-wal", "wal"), ("-shm", "shm")] {
            std::fs::write(
                dir.path().join(format!("spentday-server.db{suffix}")),
                content,
            )
            .unwrap();
        }
        let path = dir.path().join("dwell-server.db");
        migrate_database(&path).unwrap();
        migrate_database(&path).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "dwell-server.db",
                "dwell-server.db-shm",
                "dwell-server.db-wal"
            ]
        );
        for (suffix, content) in [("", "database"), ("-wal", "wal"), ("-shm", "shm")] {
            assert_eq!(
                std::fs::read_to_string(dir.path().join(format!("dwell-server.db{suffix}")))
                    .unwrap(),
                content
            );
        }
    }

    #[test]
    fn leaves_an_existing_database_and_legacy_files_untouched() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "spentday-server.db",
            "spentday-server.db-wal",
            "spentday-server.db-shm",
            "dwell-server.db",
        ] {
            std::fs::write(dir.path().join(name), name).unwrap();
        }
        migrate_database(&dir.path().join("dwell-server.db")).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 4);
        for name in [
            "spentday-server.db",
            "spentday-server.db-wal",
            "spentday-server.db-shm",
            "dwell-server.db",
        ] {
            assert_eq!(
                std::fs::read_to_string(dir.path().join(name)).unwrap(),
                name
            );
        }
    }
    #[test]
    fn a_custom_filename_leaves_the_legacy_database_untouched() {
        let dir = tempfile::tempdir().unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let name = format!("spentday-server.db{suffix}");
            std::fs::write(dir.path().join(&name), &name).unwrap();
        }
        migrate_database(&dir.path().join("custom.db")).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "spentday-server.db",
                "spentday-server.db-shm",
                "spentday-server.db-wal"
            ]
        );
        for name in names {
            assert_eq!(
                std::fs::read_to_string(dir.path().join(&name)).unwrap(),
                name.to_str().unwrap()
            );
        }
    }
}
