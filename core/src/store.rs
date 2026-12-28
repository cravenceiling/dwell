//! SQLite storage. One connection per `Dwell`, guarded by its mutex. Other
//! handles may have the same file open.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::{DeviceInfo, DwellError, GoalTarget, Millis, Platform, filters::Filters, goals};

/// One row of the `spans` table. Rust-only: the CLI and the sync wire format use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub device_id: String,
    pub id: String,
    pub start_ms: Millis,
    pub end_ms: Millis,
    pub app_id: String,
    pub app_name: String,
    pub domain: Option<String>,
    pub rev: i64,
}

/// An empty `domain` is a no-page hint (see `web::record_hint`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub at_ms: Millis,
    pub domain: String,
}

/// The schema stores apps, domains and times. It has no column for a URL or a
/// title, so neither can reach the file or a sync batch.
///
/// `Store::open` also builds `spans_len` on `end_ms - start_ms` after these
/// run. A migration that drops or rewrites `start_ms` or `end_ms` must drop
/// that index first, or it fails on every file this build has opened.
const MIGRATIONS: &[&str] = &[
    r#"
    CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
    CREATE TABLE devices (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        platform TEXT NOT NULL
    ) STRICT;
    CREATE TABLE spans (
        device_id TEXT NOT NULL,
        id TEXT NOT NULL,
        start_ms INTEGER NOT NULL,
        end_ms INTEGER NOT NULL,
        app_id TEXT NOT NULL,
        app_name TEXT NOT NULL,
        domain TEXT,
        rev INTEGER NOT NULL,
        -- Local only, never synced: which interval (see tracker::record_interval)
        -- wrote this span, so a re-ingest can find pieces its new split dropped.
        interval_id TEXT,
        PRIMARY KEY (device_id, id)
    ) STRICT;
    CREATE INDEX spans_start ON spans (start_ms);
    CREATE INDEX spans_device_end ON spans (device_id, end_ms);
    CREATE INDEX spans_device_rev ON spans (device_id, rev);
    CREATE TABLE web_hints (
        at_ms INTEGER NOT NULL,
        browser TEXT NOT NULL,
        known_browser INTEGER NOT NULL,
        domain TEXT NOT NULL
    ) STRICT;
    CREATE INDEX web_hints_browser_at ON web_hints (browser, at_ms);
    CREATE INDEX web_hints_at ON web_hints (at_ms);
    CREATE INDEX spans_interval ON spans (interval_id) WHERE interval_id IS NOT NULL;
"#,
    r#"
    ALTER TABLE devices ADD COLUMN account TEXT;
    CREATE TABLE peers (
        device_id TEXT PRIMARY KEY,
        last_addr TEXT NOT NULL,
        last_seen_ms INTEGER NOT NULL,
        last_synced_ms INTEGER NOT NULL
    ) STRICT;
    INSERT INTO meta (key, value) VALUES ('p2p_migrate_accounts', '1');
"#,
    "ALTER TABLE peers ADD COLUMN failures INTEGER NOT NULL DEFAULT 0;",
];

pub mod meta {
    pub const SITE_FILTERS: &str = "site_filters";
    pub const FILTERS_PUSHED: &str = "filters_pushed";
    pub const FILTERS_VACUUMED: &str = "filters_vacuumed";
    pub const FILTERS_CHECKPOINT_PENDING: &str = "filters_checkpoint_pending";
    pub const DEVICE_ID: &str = "device_id";
    pub const OPEN_SPAN: &str = "open_span";
    pub const SYNC_SERVER: &str = "sync_server_url";
    pub const SYNC_CODE: &str = "sync_code";
    pub const RELAY_PUSHED: &str = "relay_pushed";
    pub const PUSHED_REV: &str = "pushed_rev";
    pub const PULL_CURSOR: &str = "pull_cursor";
    /// When each origin was last pulled from the relay in a batch it uploaded
    /// itself, by this device's clock.
    pub const RELAY_UPLOADERS: &str = "relay_uploaders";
    /// Bumped whenever the sync config changes. A sync started under another
    /// generation must not move this one's positions.
    pub const SYNC_GENERATION: &str = "sync_generation";
}

const SPAN_COLUMNS: &str = "device_id, id, start_ms, end_ms, app_id, app_name, domain, rev";

/// Bounds one pulled-page transaction to about half a full batch
/// (`PUSH_BATCH_SPANS`), so heartbeats wait no longer on the store than they
/// already do for one big batch. A batch costs its spans plus
/// `PULL_BATCH_COST` for its fixed statements. A whole page per transaction
/// saves only a few percent more CPU.
const PULL_TRANSACTION_COST: usize = 1000;
const PULL_BATCH_COST: usize = 10;

pub type Vector = BTreeMap<String, i64>;

/// How long after an origin's last own upload this device stops forwarding
/// that origin's rows to the relay. Twice the 15-minute Android sync, so a
/// phone that syncs on schedule is rarely forwarded; an origin that stops
/// using the relay is forwarded again within this time.
pub const SELF_UPLOAD_WINDOW_MS: Millis = 30 * 60 * 1000;

pub type StoredSyncConfig = (Option<String>, String);

pub struct Store {
    conn: Connection,
    pub maintenance_path: Option<std::path::PathBuf>,
    pub device_id: String,
}

fn platform_str(p: Platform) -> &'static str {
    match p {
        Platform::Macos => "macos",
        Platform::Linux => "linux",
        Platform::Android => "android",
        Platform::Ios => "ios",
        Platform::Windows => "windows",
    }
}

/// Unknown names (a platform added by a newer build) read as Linux.
pub fn parse_platform(s: &str) -> Platform {
    match s {
        "macos" => Platform::Macos,
        "android" => Platform::Android,
        "ios" => Platform::Ios,
        "windows" => Platform::Windows,
        _ => Platform::Linux,
    }
}

fn span_from_row(row: &Row) -> rusqlite::Result<Span> {
    Ok(Span {
        device_id: row.get(0)?,
        id: row.get(1)?,
        start_ms: row.get(2)?,
        end_ms: row.get(3)?,
        app_id: row.get(4)?,
        app_name: row.get(5)?,
        domain: row.get(6)?,
        rev: row.get(7)?,
    })
}

fn hint_from_row(row: &Row) -> rusqlite::Result<Hint> {
    Ok(Hint {
        at_ms: row.get(0)?,
        domain: row.get(1)?,
    })
}

impl From<rusqlite::Error> for DwellError {
    fn from(e: rusqlite::Error) -> Self {
        DwellError::Storage(e.to_string())
    }
}

type Result<T> = std::result::Result<T, DwellError>;

impl Store {
    /// Opens the database, creating it when `create` is set. Fails when the
    /// database has no device yet and `create` is not set.
    pub fn open(path: &str, create: bool) -> Result<Store> {
        // NOFOLLOW: SQLite refuses a path with a symlink in it, so one swapped
        // in after `make_private` checked the path is not opened. The path it
        // gets has its folders resolved, so a symlinked folder such as macOS's
        // /tmp still works.
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let real = make_private(path, create).map_err(|e| match unreadable(&e) {
            // It already names the file, in the command that fixes it.
            Some(unreadable) => DwellError::Storage(unreadable.to_string()),
            None => DwellError::Storage(format!("cannot make {path} private: {e}")),
        })?;
        let mut conn = Connection::open_with_flags(&real, flags)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        // Sorts and statement journals would otherwise spill to temp files,
        // with hidden domain names in them, during a filter scrub. VACUUM runs
        // on its own connection, so it still builds its copy on disk.
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.pragma_update(None, "journal_size_limit", 0)?;
        migrate(&mut conn, path)?;
        // Not a migration, so the schema version stays put: an older build
        // still opens the file, and SQLite keeps the index current on its
        // writes too. `spans_between` is correct without it, only slower, so a
        // handle that can't build it now still opens and retries next time.
        if let Err(e) =
            conn.execute_batch("CREATE INDEX IF NOT EXISTS spans_len ON spans (end_ms - start_ms)")
        {
            eprintln!("Dwell: could not index span lengths, range reads stay slower: {e}");
        }

        let existing: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [meta::DEVICE_ID],
                |r| r.get(0),
            )
            .optional()?;
        let device_id = match existing {
            Some(id) => id,
            None if create => {
                let id = uuid::Uuid::new_v4().to_string();
                conn.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)",
                    params![meta::DEVICE_ID, id],
                )?;
                id
            }
            None => {
                return Err(DwellError::Storage(format!(
                    "{path} has no Dwell device yet"
                )));
            }
        };
        if conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'p2p_migrate_accounts')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            let code: Option<String> = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = ?1",
                    [meta::SYNC_CODE],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(keys) = code.as_deref().map(crate::sync::Keys::derive).transpose()? {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                // Legacy remote origins have no account history. Relearn it from this relay.
                tx.execute(
                    "UPDATE devices SET account = ?1 WHERE id = ?2",
                    params![keys.space_id, device_id],
                )?;
                put_meta(&tx, meta::PULL_CURSOR, None)?;
                put_meta(&tx, "p2p_migrate_accounts", None)?;
                tx.commit()?;
            } else {
                put_meta(&conn, "p2p_migrate_accounts", None)?;
            }
        }
        let maintenance_path = (!path.is_empty() && path != ":memory:").then_some(real);
        Ok(Store {
            conn,
            maintenance_path,
            device_id,
        })
    }

    /// Runs `read` in one read transaction, so all it reads comes from one
    /// snapshot even while other handles commit.
    pub fn snapshot<T>(&self, read: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        let _tx = self.conn.unchecked_transaction()?;
        read(self)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn meta_i64(&self, key: &str) -> Result<i64> {
        Ok(self.meta(key)?.and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    pub fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        put_meta(&self.conn, key, value)
    }

    pub fn site_filters(&self) -> Result<Filters> {
        Filters::load(self)
    }

    pub fn put_site_filters(&mut self, filters: &Filters, domains: &[String]) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        put_meta(&tx, meta::SITE_FILTERS, Some(&filters.serialize()))?;
        scrub(&tx, &self.device_id, domains)?;
        if !domains.is_empty() {
            put_meta(&tx, meta::FILTERS_CHECKPOINT_PENDING, Some("1"))?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn finish_scrub(&self) {
        finish_scrub(&self.conn);
    }

    pub fn put_device(&self, id: &str, name: &str, platform: Platform) -> Result<()> {
        self.conn.execute(
            "INSERT INTO devices (id, name, platform) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, platform = excluded.platform",
            params![id, name, platform_str(platform)],
        )?;
        Ok(())
    }

    /// Every device, this one first, then by last activity.
    pub fn devices(&self) -> Result<Vec<DeviceInfo>> {
        let mut stmt = self.conn.prepare(
            "SELECT d.id, d.name, d.platform,
                    COALESCE((SELECT MAX(end_ms) FROM spans s WHERE s.device_id = d.id), 0) AS last_seen
             FROM devices d
             ORDER BY d.id = ?1 DESC, last_seen DESC, d.name",
        )?;
        let rows = stmt.query_map([&self.device_id], |r| {
            Ok(DeviceInfo {
                id: r.get(0)?,
                name: r.get(1)?,
                platform: parse_platform(&r.get::<_, String>(2)?),
                last_seen_ms: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn span(&self, id: &str) -> Result<Option<Span>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {SPAN_COLUMNS} FROM spans WHERE device_id = ?1 AND id = ?2"),
                params![self.device_id, id],
                span_from_row,
            )
            .optional()?)
    }

    /// Writes one of this device's spans. Bumps `rev` only when the row changes,
    /// so re-recording an identical span is a no-op for sync.
    pub fn put_own_span(&mut self, span: Span) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        upsert_own(&tx, &self.device_id, span, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Writes the pieces of one interval. Pieces an earlier write of the same
    /// interval had but this split lacks become zero-length, with a new rev, so
    /// other devices drop their time too. No pieces retracts the interval.
    pub fn put_interval(&mut self, interval_id: &str, pieces: Vec<Span>) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stale: Vec<Span> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT {SPAN_COLUMNS} FROM spans
                 WHERE device_id = ?1 AND interval_id = ?2 AND end_ms > start_ms"
            ))?;
            stmt.query_map(params![self.device_id, interval_id], span_from_row)?
                .collect::<rusqlite::Result<_>>()?
        };
        let kept: HashSet<&str> = pieces.iter().map(|p| p.id.as_str()).collect();
        stale.retain(|old| !kept.contains(old.id.as_str()));
        for piece in pieces {
            upsert_own(&tx, &self.device_id, piece, Some(interval_id))?;
        }
        for mut old in stale {
            old.end_ms = old.start_ms;
            upsert_own(&tx, &self.device_id, old, Some(interval_id))?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Writes `open`, forgets it as the open span, and cuts this device's
    /// heartbeat spans back to `cut_ms`, in one transaction. A span crossing
    /// the cut ends there. A span after it becomes zero-length at the cut, with
    /// a new rev so other devices drop its time too, and without holding
    /// `own_spans_end` past the cut.
    pub fn close_heartbeat_spans(&mut self, open: Option<Span>, cut_ms: Millis) -> Result<()> {
        if open.is_none() && cut_ms == Millis::MAX {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(open) = open {
            upsert_own(&tx, &self.device_id, open, None)?;
        }
        put_meta(&tx, meta::OPEN_SPAN, None)?;
        let late: Vec<Span> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT {SPAN_COLUMNS} FROM spans
                 WHERE device_id = ?1 AND end_ms > ?2 AND interval_id IS NULL"
            ))?;
            stmt.query_map(params![self.device_id, cut_ms], span_from_row)?
                .collect::<rusqlite::Result<_>>()?
        };
        for mut span in late {
            span.start_ms = span.start_ms.min(cut_ms);
            span.end_ms = cut_ms;
            upsert_own(&tx, &self.device_id, span, None)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The sync config and its generation, from one snapshot.
    pub fn sync_config(&self) -> Result<(Option<StoredSyncConfig>, i64)> {
        self.snapshot(|store| {
            let server = store.meta(meta::SYNC_SERVER)?;
            let code = store.meta(meta::SYNC_CODE)?;
            Ok((
                code.map(|code| (server, code)),
                store.meta_i64(meta::SYNC_GENERATION)?,
            ))
        })
    }

    /// Stores a new sync config, resets both sync positions and bumps the
    /// generation, all in one transaction.
    pub fn set_sync_config(&mut self, config: Option<(Option<&str>, &str)>) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (key, value) in [
            (meta::SYNC_SERVER, config.and_then(|c| c.0)),
            (meta::SYNC_CODE, config.map(|c| c.1)),
            (meta::PUSHED_REV, None),
            (meta::RELAY_PUSHED, None),
            (meta::RELAY_UPLOADERS, None),
            (meta::FILTERS_PUSHED, None),
            (meta::PULL_CURSOR, None),
        ] {
            put_meta(&tx, key, value)?;
        }
        let account = config
            .map(|(_, code)| crate::sync::Keys::derive(code))
            .transpose()?
            .map(|keys| keys.space_id);
        tx.execute(
            "UPDATE devices SET account = ?1 WHERE id = ?2",
            params![account, self.device_id],
        )?;
        tx.execute("DELETE FROM peers", [])?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, '1')
             ON CONFLICT (key) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
            [meta::SYNC_GENERATION],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_relay_url(&mut self, server_url: Option<&str>) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [meta::SYNC_SERVER],
                |r| r.get(0),
            )
            .optional()?;
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key = ?1)",
            [meta::SYNC_CODE],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(DwellError::SyncNotConfigured);
        }
        if current.as_deref() == server_url {
            return Ok(());
        }
        for (key, value) in [
            (meta::SYNC_SERVER, server_url),
            (meta::PUSHED_REV, None),
            (meta::RELAY_PUSHED, None),
            (meta::RELAY_UPLOADERS, None),
            (meta::FILTERS_PUSHED, None),
            (meta::PULL_CURSOR, None),
        ] {
            put_meta(&tx, key, value)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Sets the pull cursor back to `0`, so the next pull reads the whole
    /// space again, unless the sync config changed since `generation`.
    /// Returns whether it wrote.
    pub fn reset_pull_cursor(&mut self, generation: i64) -> Result<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !same_generation(&tx, generation)? {
            return Ok(false);
        }
        put_meta(&tx, meta::PULL_CURSOR, None)?;
        tx.commit()?;
        Ok(true)
    }

    /// Applies a batch of spans from a LAN peer (the highest `rev` wins),
    /// unless the sync config changed since `generation`. Returns `None` when
    /// it wrote nothing because of that, otherwise whether it adopted the
    /// batch's site filters, which leaves filter maintenance for the caller to
    /// run.
    pub fn merge_remote(
        &mut self,
        generation: i64,
        batch: &crate::sync::Batch,
    ) -> Result<Option<bool>> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !same_generation(&tx, generation)? {
            return Ok(None);
        }
        let adopted = Self::merge(&tx, &self.device_id, batch, None)?;
        tx.commit()?;
        Ok(Some(adopted))
    }

    /// Merges a pulled page's `(batch, cursor)` pairs in order. Each moves the
    /// pull cursor past itself in the same transaction as its spans, so the
    /// cursor never covers a batch that is not stored. A `None` batch (one that
    /// did not open) only moves the cursor. One transaction takes the longest
    /// prefix that fits `PULL_TRANSACTION_COST`, and at least one batch, so the
    /// store stays free for heartbeats between transactions.
    /// Returns how many batches it merged and whether it adopted site filters
    /// from any of them, which leaves filter maintenance for the caller to run,
    /// or `None` when the sync config changed since `generation`. When a batch
    /// fails, the ones before it stay merged and the error is returned, as when
    /// each batch had its own transaction.
    pub fn merge_pulled(
        &mut self,
        generation: i64,
        batches: &[(Option<crate::sync::Batch>, i64)],
    ) -> Result<Option<(usize, bool)>> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !same_generation(&tx, generation)? {
            return Ok(None);
        }
        let mut cost = 0;
        let mut adopted = false;
        for (merged, (batch, cursor)) in batches.iter().enumerate() {
            cost += PULL_BATCH_COST + batch.as_ref().map_or(0, |b| b.spans.len());
            if merged > 0 && cost > PULL_TRANSACTION_COST {
                tx.commit()?;
                return Ok(Some((merged, adopted)));
            }
            let result = match batch {
                None => advance(&tx, meta::PULL_CURSOR, *cursor).map(|()| false),
                Some(batch) => Self::merge(
                    &tx,
                    &self.device_id,
                    batch,
                    Some((meta::PULL_CURSOR, *cursor)),
                ),
            };
            match result {
                Ok(newer) => adopted |= newer,
                Err(e) => {
                    // Merge the batches before the failed one again on their own,
                    // so they stay merged as when each had its own transaction. A
                    // savepoint per batch would do the same, but it journals every
                    // page each batch touches.
                    drop(tx);
                    if merged > 0 {
                        self.merge_pulled(generation, &batches[..merged])?;
                    }
                    return Err(e);
                }
            }
        }
        tx.commit()?;
        Ok(Some((batches.len(), adopted)))
    }

    /// Applies a batch of spans from another device (the highest `rev` wins)
    /// and, given `position`, moves that sync position past it. Returns whether
    /// it adopted the batch's site filters.
    fn merge(
        tx: &rusqlite::Transaction,
        own_device_id: &str,
        batch: &crate::sync::Batch,
        position: Option<(&str, i64)>,
    ) -> Result<bool> {
        let device_id = &batch.device.id;
        let filters = batch.filters.as_ref();
        if device_id == own_device_id {
            if let Some((key, value)) = position {
                advance(tx, key, value)?;
                // A peer uploaded rows of this device, or an upload of its own
                // lost its reply. The upload position moves past the own rows
                // the relay now holds at their current rev, and stops at the
                // first one it lacks, so a restored device never skips rows.
                let relayed: HashSet<(&str, i64)> =
                    batch.spans.iter().map(|s| (s.id.as_str(), s.rev)).collect();
                let mut vector = relay_vector(tx, own_device_id)?;
                let pushed = vector.entry(device_id.clone()).or_default();
                let mut stmt = tx.prepare(
                    "SELECT id, rev FROM spans WHERE device_id = ?1 AND rev > ?2 ORDER BY rev",
                )?;
                let mut rows = stmt.query(params![device_id, *pushed])?;
                let mut held = *pushed;
                while let Some(row) = rows.next()? {
                    let (id, rev): (String, i64) = (row.get(0)?, row.get(1)?);
                    if !relayed.contains(&(id.as_str(), rev)) {
                        break;
                    }
                    held = rev;
                }
                if held > *pushed {
                    *pushed = held;
                    put_meta(
                        tx,
                        meta::RELAY_PUSHED,
                        Some(&serde_json::to_string(&vector).expect("vector serializes")),
                    )?;
                }
            }
            return Ok(false);
        }
        let value = tx
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")?
            .query_row([meta::SITE_FILTERS], |r| r.get(0))
            .optional()?;
        let mut current = Filters::parse(value);
        let adopted = filters
            .is_some_and(|f| (f.set_at_ms, &f.set_by) > (current.set_at_ms, &current.set_by));
        if let Some(filters) = filters.filter(|_| adopted) {
            current = filters.clone();
            put_meta(tx, meta::SITE_FILTERS, Some(&current.serialize()))?;
            scrub(tx, own_device_id, &current.domains)?;
            if !current.domains.is_empty() {
                put_meta(tx, meta::FILTERS_CHECKPOINT_PENDING, Some("1"))?;
            }
        }
        tx.prepare_cached(
            "INSERT INTO devices (id, name, platform, account) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, platform = excluded.platform, account = excluded.account",
        )?
        .execute(params![
            device_id,
            batch.device.name,
            platform_str(batch.device.platform),
            crate::sync::Keys::derive(&tx.prepare_cached("SELECT value FROM meta WHERE key = ?1")?.query_row([meta::SYNC_CODE], |r| r.get::<_, String>(0))?)?.space_id
        ])?;
        {
            let mut stmt = tx.prepare_cached(&format!(
                "INSERT INTO spans ({SPAN_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (device_id, id) DO UPDATE SET
                    start_ms = excluded.start_ms, end_ms = excluded.end_ms, app_id = excluded.app_id,
                    app_name = excluded.app_name, domain = excluded.domain, rev = excluded.rev
                 WHERE excluded.rev > spans.rev OR (excluded.rev = spans.rev AND excluded.domain IS NULL AND spans.domain IS NOT NULL)"
            ))?;
            for s in &batch.spans {
                stmt.execute(params![
                    device_id,
                    s.id,
                    s.start_ms,
                    s.end_ms,
                    s.app_id,
                    s.app_name,
                    current.admit(s.domain.clone()),
                    s.rev
                ])?;
            }
        }
        if let Some((key, value)) = position {
            advance(tx, key, value)?;
            // Batches already read from this relay do not need forwarding back to it.
            let mut vector = relay_vector(tx, own_device_id)?;
            let rev = batch.spans.iter().map(|s| s.rev).max().unwrap_or(0);
            let known = vector.entry(device_id.clone()).or_default();
            *known = (*known).max(rev);
            put_meta(
                tx,
                meta::RELAY_PUSHED,
                Some(&serde_json::to_string(&vector).expect("vector serializes")),
            )?;
            if batch.sender.as_deref() == Some(device_id.as_str()) {
                let now = crate::now_ms();
                let mut uploaders = relay_uploaders(tx)?;
                // A time written while the clock ran ahead would count again
                // once the clock catches up, so stale and future times go.
                uploaders.retain(|_, at| (now - SELF_UPLOAD_WINDOW_MS..=now).contains(at));
                uploaders.insert(device_id.clone(), now);
                put_meta(
                    tx,
                    meta::RELAY_UPLOADERS,
                    Some(&serde_json::to_string(&uploaders).expect("map serializes")),
                )?;
            }
        }
        Ok(adopted)
    }

    /// Origins seen uploading their own rows to the relay within
    /// `SELF_UPLOAD_WINDOW_MS`. This device leaves their rows to them. A time
    /// ahead of the clock counts as stale, so a clock set back cannot hold
    /// rows back for long.
    pub fn relay_uploaders(&self) -> Result<Vec<String>> {
        let now = crate::now_ms();
        Ok(relay_uploaders(&self.conn)?
            .into_iter()
            .filter(|(_, at)| (now - SELF_UPLOAD_WINDOW_MS..=now).contains(at))
            .map(|(origin, _)| origin)
            .collect())
    }

    pub fn vector(&self, account: &str) -> Result<Vector> {
        let mut stmt = self.conn.prepare(
            "SELECT d.id, (SELECT MAX(rev) FROM spans WHERE device_id = d.id) AS latest_rev
             FROM devices d WHERE d.account = ?1 AND latest_rev IS NOT NULL",
        )?;
        Ok(stmt
            .query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn next_batch(&self, account: &str, vector: &Vector) -> Result<Option<crate::sync::Batch>> {
        for (origin, max_rev) in self.vector(account)? {
            let rev = vector.get(&origin).copied().unwrap_or(0);
            if max_rev <= rev {
                continue;
            }
            let device = self.conn.query_row(
                "SELECT id, name, platform FROM devices WHERE id = ?1",
                [&origin],
                |r| {
                    Ok(crate::sync::WireDevice {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        platform: parse_platform(&r.get::<_, String>(2)?),
                    })
                },
            )?;
            let filters = self.site_filters()?;
            let filters = (filters.set_at_ms > 0).then_some(filters);
            let mut stmt = self.conn.prepare(&format!("SELECT {SPAN_COLUMNS} FROM spans WHERE device_id = ?1 AND rev > ?2 ORDER BY rev LIMIT ?3"))?;
            let spans = stmt
                .query_map(
                    params![origin, rev, crate::sync::PUSH_BATCH_SPANS as i64],
                    span_from_row,
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let spans = crate::sync::fit_batch(&device, filters.as_ref(), spans);
            return Ok(Some(crate::sync::Batch {
                device,
                spans,
                filters,
                sender: None,
            }));
        }
        Ok(None)
    }

    pub fn relay_vector(&self) -> Result<Vector> {
        relay_vector(&self.conn, &self.device_id)
    }

    pub fn advance_relay(
        &mut self,
        generation: i64,
        origin: &str,
        rev: i64,
        filters_at: i64,
    ) -> Result<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !same_generation(&tx, generation)? {
            return Ok(false);
        }
        let mut vector = relay_vector(&tx, &self.device_id)?;
        let known = vector.entry(origin.to_owned()).or_default();
        *known = (*known).max(rev);
        put_meta(
            &tx,
            meta::RELAY_PUSHED,
            Some(&serde_json::to_string(&vector).expect("vector serializes")),
        )?;
        advance(&tx, meta::FILTERS_PUSHED, filters_at)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn note_peer(
        &mut self,
        generation: i64,
        device: &crate::sync::WireDevice,
        addr: &str,
        synced: bool,
    ) -> Result<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !same_generation(&tx, generation)? || device.id == self.device_id {
            return Ok(false);
        }
        let account = crate::sync::Keys::derive(&tx.query_row(
            "SELECT value FROM meta WHERE key = ?1",
            [meta::SYNC_CODE],
            |r| r.get::<_, String>(0),
        )?)?
        .space_id;
        tx.execute("INSERT INTO devices(id, name, platform, account) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(id) DO UPDATE SET name = excluded.name, platform = excluded.platform, account = excluded.account", params![device.id, device.name, platform_str(device.platform), account])?;
        let now = crate::now_ms();
        tx.execute("INSERT INTO peers(device_id, last_addr, last_seen_ms, last_synced_ms) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(device_id) DO UPDATE SET last_addr = CASE WHEN excluded.last_addr = '' THEN peers.last_addr ELSE excluded.last_addr END, last_seen_ms = excluded.last_seen_ms, last_synced_ms = MAX(peers.last_synced_ms, excluded.last_synced_ms), failures = CASE WHEN excluded.last_synced_ms > 0 THEN 0 ELSE peers.failures END", params![device.id, addr, now, if synced { now } else { 0 }])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn mark_peer_synced(&mut self, generation: i64, device_id: &str) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !same_generation(&tx, generation)? {
            return Ok(());
        }
        tx.execute(
            "UPDATE peers SET last_synced_ms = ?1, failures = 0 WHERE device_id = ?2",
            params![crate::now_ms(), device_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn peer_addresses(&self) -> Result<Vec<String>> {
        self.conn.execute(
            "UPDATE peers SET last_addr = '' WHERE (failures >= 5 AND last_synced_ms <= ?1) OR last_synced_ms <= ?2",
            [crate::now_ms() - 24 * 60 * 60 * 1000, crate::now_ms() - 14 * 24 * 60 * 60 * 1000],
        )?;
        let mut stmt = self
            .conn
            .prepare("SELECT last_addr FROM peers WHERE last_synced_ms > 0 AND last_addr != ''")?;
        Ok(stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn peer_failed(&self, generation: i64, addr: &str) -> Result<()> {
        self.conn.execute("UPDATE peers SET failures = failures + 1, last_addr = CASE WHEN failures >= 4 AND last_synced_ms <= ?4 THEN '' ELSE last_addr END WHERE last_addr = ?1 AND COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key = ?2), 0) = ?3", params![addr, meta::SYNC_GENERATION, generation, crate::now_ms() - 24 * 60 * 60 * 1000])?;
        Ok(())
    }

    pub fn peers(&self) -> Result<Vec<crate::PeerInfo>> {
        let mut stmt = self.conn.prepare("SELECT p.device_id, d.name, d.platform, p.last_seen_ms, p.last_synced_ms FROM peers p JOIN devices d ON d.id = p.device_id ORDER BY p.last_seen_ms DESC, d.name")?;
        Ok(stmt
            .query_map([], |r| {
                Ok(crate::PeerInfo {
                    device_id: r.get(0)?,
                    name: r.get(1)?,
                    platform: parse_platform(&r.get::<_, String>(2)?),
                    last_seen_ms: r.get(3)?,
                    last_synced_ms: r.get(4)?,
                    nearby: false,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The latest `end_ms` among this device's spans. Its span table is the
    /// persisted high-water mark, so a cut (`away_since`) lowers it again.
    pub fn own_spans_end(&self) -> Result<Option<Millis>> {
        Ok(self.conn.query_row(
            "SELECT MAX(end_ms) FROM spans WHERE device_id = ?1",
            [&self.device_id],
            |r| r.get(0),
        )?)
    }

    pub fn own_spans_after_rev(&self, rev: i64, limit: usize) -> Result<Vec<Span>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SPAN_COLUMNS} FROM spans WHERE device_id = ?1 AND rev > ?2 ORDER BY rev LIMIT ?3"
        ))?;
        let rows = stmt.query_map(params![self.device_id, rev, limit as i64], span_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Spans overlapping `[start_ms, end_ms)`.
    pub fn spans_between(
        &self,
        start_ms: Millis,
        end_ms: Millis,
        device_id: Option<&str>,
    ) -> Result<Vec<Span>> {
        // `end_ms > ?1` alone gives `spans_start` no lower bound, so every older
        // span would be read. A span ending after ?1 starts after ?1 minus its
        // length, and no span is longer than the longest, which `spans_len`
        // finds in one lookup. Past i64 the length or the bound turns REAL and
        // rounds, so then, and for an empty table or only inverted spans, the
        // bound is i64::MIN.
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SPAN_COLUMNS} FROM spans
             WHERE start_ms < ?2 AND end_ms > ?1 AND (?3 IS NULL OR device_id = ?3)
                AND start_ms >= (SELECT CASE WHEN typeof(m) = 'integer' AND m >= 0
                                              AND ?1 > -9223372036854775807 + m
                                         THEN ?1 - m + 1 ELSE -9223372036854775808 END
                                 FROM (SELECT MAX(end_ms - start_ms) AS m FROM spans))"
        ))?;
        let rows = stmt.query_map(params![start_ms, end_ms, device_id], span_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn recent_spans(&self, limit: usize) -> Result<Vec<Span>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SPAN_COLUMNS} FROM spans ORDER BY start_ms DESC, end_ms DESC LIMIT ?1"
        ))?;
        let rows = stmt.query_map([limit as i64], span_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_hint(&self, at_ms: Millis, browser: &str, known: bool, domain: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO web_hints (at_ms, browser, known_browser, domain) VALUES (?1, ?2, ?3, ?4)",
            params![at_ms, browser, known, domain],
        )?;
        Ok(())
    }

    /// Latest hint in `[from_ms, at_ms]` naming `browser`, or, with
    /// `unknown_too`, a browser the app table does not know.
    pub fn latest_hint(
        &self,
        browser: &str,
        unknown_too: bool,
        from_ms: Millis,
        at_ms: Millis,
    ) -> Result<Option<Hint>> {
        Ok(self
            .conn
            .query_row(
                "SELECT at_ms, domain FROM web_hints
                 WHERE (browser = ?1 OR (?2 AND known_browser = 0)) AND at_ms >= ?3 AND at_ms <= ?4
                 ORDER BY at_ms DESC, rowid DESC LIMIT 1",
                params![browser, unknown_too, from_ms, at_ms],
                hint_from_row,
            )
            .optional()?)
    }

    /// Hints naming `browser` strictly inside `(start_ms, end_ms)`, oldest first.
    pub fn hints_inside(
        &self,
        browser: &str,
        start_ms: Millis,
        end_ms: Millis,
    ) -> Result<Vec<Hint>> {
        let mut stmt = self.conn.prepare(
            "SELECT at_ms, domain FROM web_hints WHERE browser = ?1 AND at_ms > ?2 AND at_ms < ?3
             ORDER BY at_ms, rowid",
        )?;
        let rows = stmt.query_map(params![browser, start_ms, end_ms], hint_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Drops hints more than `keep_ms` older than the newest one, or than
    /// `now_ms` when that is earlier.
    pub fn prune_hints(&self, keep_ms: Millis, now_ms: Millis) -> Result<()> {
        self.conn.execute(
            "DELETE FROM web_hints WHERE at_ms < MIN((SELECT MAX(at_ms) FROM web_hints), ?2) - ?1",
            [keep_ms, now_ms],
        )?;
        Ok(())
    }
}

/// The database holds the sync code in plain text, so on Unix only its owner
/// may read it, whatever the umask. With `create`, the directories this call
/// creates are made `0700`, and a missing file is created `0600` before SQLite
/// opens it. Existing directories are left alone. SQLite gives the `-wal` and
/// `-shm` files it creates later the mode of the database file, and existing
/// ones are set to `0600`. A database path that is a symlink or a `file:` URI is
/// refused, because the sidecars would not sit where they are protected. Only
/// a true in-memory database (`:memory:` or an empty path) is exempt. Any
/// protection that fails is an error.
///
/// Returns the path to hand SQLite: on Unix, `path` with its folders resolved.
/// It stays a `PathBuf`, because a resolved folder may have a name that is not
/// UTF-8, and a lossy conversion would point SQLite at another file.
fn make_private(path: &str, create: bool) -> std::io::Result<std::path::PathBuf> {
    if path.is_empty() || path == ":memory:" {
        return Ok(path.into());
    }
    if path.to_ascii_lowercase().starts_with("file:") {
        return Err(std::io::Error::other(
            "file: URIs are not supported, pass a plain path",
        ));
    }
    #[cfg(unix)]
    {
        let file = std::path::Path::new(path);
        protect(file, create)?;
        let dir = file.parent().filter(|d| !d.as_os_str().is_empty());
        let (Some(name), Ok(dir)) = (
            file.file_name(),
            std::fs::canonicalize(dir.unwrap_or(std::path::Path::new("."))),
        ) else {
            // No such folder: SQLite fails to open it and says so.
            return Ok(path.into());
        };
        Ok(dir.join(name))
    }
    #[cfg(not(unix))]
    {
        let _ = create;
        Ok(path.into())
    }
}

/// A database file or sidecar the core can't read. Its message is the shell
/// command that fixes it, with the path quoted, since the macOS default has a
/// space in it.
#[derive(Debug)]
struct Unreadable(std::path::PathBuf);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let quoted = self.0.to_string_lossy().replace('\'', "'\\''");
        write!(
            f,
            "Dwell can't read one of its database files. Run chmod 600 '{quoted}', then try again."
        )
    }
}

impl std::error::Error for Unreadable {}

fn unreadable(e: &std::io::Error) -> Option<&Unreadable> {
    e.get_ref()?.downcast_ref()
}

#[cfg(unix)]
fn protect(file: &std::path::Path, create: bool) -> std::io::Result<()> {
    use std::fs::{DirBuilder, OpenOptions, Permissions};
    use std::io::ErrorKind;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::path::PathBuf;

    let symlink = || std::io::Error::other("it is a symlink, pass the real path");
    // Opens `path` only if it is the regular file `lstat` saw: a symlink is
    // refused, and one swapped in between the check and the open shows up as a
    // different inode.
    let open_file = |path: &std::path::Path| -> std::io::Result<Option<std::fs::File>> {
        let seen = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if seen.file_type().is_symlink() {
            return Err(symlink());
        }
        if !seen.is_file() {
            return Err(std::io::Error::other(format!(
                "{} is not a file",
                path.display()
            )));
        }
        // A file of ours with no read bit, such as 0200, is not changed by
        // path: chmod follows a symlink swapped in after the check above.
        let opened = OpenOptions::new().read(true).open(path).map_err(|e| {
            if e.kind() == ErrorKind::PermissionDenied {
                std::io::Error::new(e.kind(), Unreadable(path.to_owned()))
            } else {
                e
            }
        })?;
        let meta = opened.metadata()?;
        if (meta.dev(), meta.ino()) != (seen.dev(), seen.ino()) {
            return Err(symlink());
        }
        Ok(Some(opened))
    };
    if create {
        if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
            // One folder at a time, so only the folders this call creates are
            // made private, whatever `..` or `.` the path holds.
            let mut sofar = PathBuf::new();
            for part in dir.components() {
                sofar.push(part);
                match DirBuilder::new().mode(0o700).create(&sofar) {
                    // Through a handle, not by path: O_NOFOLLOW refuses a
                    // symlink renamed in after the mkdir, so no other folder
                    // is changed.
                    Ok(()) => OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                        .open(&sofar)?
                        .set_permissions(Permissions::from_mode(0o700))?,
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
        }
        // O_EXCL creates the file itself, and never through a symlink.
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)
        {
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    // The database and each sidecar SQLite may have made: never a symlink, and
    // changed through the open file, so the check and the change are one file.
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = file.as_os_str().to_owned();
        name.push(suffix);
        if let Some(opened) = open_file(std::path::Path::new(&name))? {
            opened.set_permissions(Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

pub fn finish_scrub_at(path: &std::path::Path) {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    );
    match connection {
        Ok(conn) => finish_scrub(&conn),
        Err(e) => eprintln!("Dwell: filter maintenance failed: {e}"),
    }
}

fn finish_scrub(conn: &Connection) {
    let maintenance = || -> Result<()> {
        // A short wait rides out a heartbeat's write; a longer one would hold up recording.
        conn.busy_timeout(std::time::Duration::from_millis(500))?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        conn.pragma_update(None, "journal_size_limit", 0)?;
        let value = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [meta::SITE_FILTERS],
                |r| r.get(0),
            )
            .optional()?;
        let vacuumed: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key = ?1)",
            [meta::FILTERS_VACUUMED],
            |r| r.get(0),
        )?;
        if !vacuumed && !Filters::parse(value).domains.is_empty() {
            // Old pruned hints can survive in free pages even with no live matches.
            match conn.execute_batch("VACUUM") {
                Ok(()) => {
                    put_meta(conn, meta::FILTERS_CHECKPOINT_PENDING, Some("1"))?;
                    put_meta(conn, meta::FILTERS_VACUUMED, Some("1"))?;
                }
                Err(e) => eprintln!("Dwell: filter VACUUM failed: {e}"),
            }
        }
        let pending: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key = ?1)",
            [meta::FILTERS_CHECKPOINT_PENDING],
            |r| r.get(0),
        )?;
        if pending {
            let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
            if busy != 0 {
                eprintln!(
                    "Dwell: WAL checkpoint busy; leaving it to SQLite's automatic checkpoint"
                );
            } else {
                put_meta(conn, meta::FILTERS_CHECKPOINT_PENDING, None)?;
            }
        }
        Ok(())
    };
    if let Err(e) = maintenance() {
        eprintln!("Dwell: filter maintenance failed: {e}");
    }
}

fn scrub(tx: &rusqlite::Transaction, device_id: &str, domains: &[String]) -> Result<()> {
    if domains.is_empty() {
        return Ok(());
    }
    let filters = Filters {
        domains: domains.to_vec(),
        ..Filters::default()
    };
    let matching: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT domain FROM spans WHERE domain IS NOT NULL UNION SELECT domain FROM web_hints",
        )?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|domain| filters.hides(domain))
            .collect()
    };
    if !matching.is_empty() {
        // spans has no index on domain, so each statement below is a full
        // pass. They run once for all matching domains, since one filter can
        // match hundreds of subdomains. json_each needs no temp table.
        let matching = serde_json::to_string(&matching).expect("domains serialize");
        let own: Vec<(Span, Option<String>)> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT {SPAN_COLUMNS}, interval_id FROM spans
                 WHERE device_id = ?1 AND domain IN (SELECT value FROM json_each(?2))"
            ))?;
            stmt.query_map(params![device_id, matching], |r| {
                Ok((span_from_row(r)?, r.get(8)?))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        for (mut span, interval_id) in own {
            span.domain = None;
            upsert_own(tx, device_id, span, interval_id.as_deref())?;
        }
        tx.execute(
            "UPDATE spans SET domain = NULL
             WHERE device_id != ?1 AND domain IN (SELECT value FROM json_each(?2))",
            params![device_id, matching],
        )?;
        tx.execute(
            "UPDATE web_hints SET domain = '' WHERE domain IN (SELECT value FROM json_each(?1))",
            [matching],
        )?;
    }
    let value = tx
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            [goals::META_KEY],
            |r| r.get(0),
        )
        .optional()?;
    let mut goals = goals::parse(value);
    goals.retain(|g| !matches!(&g.target, GoalTarget::Site { domain } if filters.hides(domain)));
    let value =
        (!goals.is_empty()).then(|| serde_json::to_string(&goals).expect("goals serialize"));
    put_meta(tx, goals::META_KEY, value.as_deref())?;
    Ok(())
}

fn put_meta(conn: &Connection, key: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(v) => conn
            .prepare_cached(
                "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            )?
            .execute(params![key, v])?,
        None => conn
            .prepare_cached("DELETE FROM meta WHERE key = ?1")?
            .execute([key])?,
    };
    Ok(())
}

fn relay_vector(conn: &Connection, own: &str) -> Result<Vector> {
    let value: Option<String> = conn
        .prepare_cached("SELECT value FROM meta WHERE key = ?1")?
        .query_row([meta::RELAY_PUSHED], |r| r.get(0))
        .optional()?;
    if let Some(value) = value {
        return serde_json::from_str(&value).map_err(|e| DwellError::Storage(e.to_string()));
    }
    let rev: Option<String> = conn
        .prepare_cached("SELECT value FROM meta WHERE key = ?1")?
        .query_row([meta::PUSHED_REV], |r| r.get(0))
        .optional()?;
    Ok(BTreeMap::from([(
        own.to_owned(),
        rev.and_then(|v| v.parse().ok()).unwrap_or(0),
    )]))
}

fn relay_uploaders(conn: &Connection) -> Result<BTreeMap<String, Millis>> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            [meta::RELAY_UPLOADERS],
            |r| r.get(0),
        )
        .optional()?;
    value.map_or(Ok(BTreeMap::new()), |value| {
        serde_json::from_str(&value).map_err(|e| DwellError::Storage(e.to_string()))
    })
}

fn same_generation(conn: &Connection, generation: i64) -> Result<bool> {
    let current: Option<String> = conn
        .prepare_cached("SELECT value FROM meta WHERE key = ?1")?
        .query_row([meta::SYNC_GENERATION], |r| r.get(0))
        .optional()?;
    Ok(current.and_then(|v| v.parse().ok()).unwrap_or(0) == generation)
}

/// Sync positions only move forward, so two syncs racing on one database
/// cannot move one back.
fn advance(conn: &Connection, key: &str, value: i64) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE
         SET value = MAX(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER))",
    )?
    .execute(params![key, value.to_string()])?;
    Ok(())
}

/// The rev comes from the database inside the caller's write transaction, so
/// two handles on one file (an app and the CLI, or two Android components)
/// never hand out the same rev.
fn upsert_own(
    tx: &rusqlite::Transaction,
    device_id: &str,
    span: Span,
    interval_id: Option<&str>,
) -> Result<()> {
    let rev: i64 = tx.query_row(
        "SELECT COALESCE(MAX(rev), 0) + 1 FROM spans WHERE device_id = ?1",
        [device_id],
        |r| r.get(0),
    )?;
    tx.execute(
        &format!(
            "INSERT INTO spans ({SPAN_COLUMNS}, interval_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (device_id, id) DO UPDATE SET
                start_ms = excluded.start_ms, end_ms = excluded.end_ms, app_id = excluded.app_id,
                app_name = excluded.app_name, domain = excluded.domain, rev = excluded.rev,
                interval_id = excluded.interval_id
             WHERE start_ms IS NOT excluded.start_ms OR end_ms IS NOT excluded.end_ms
                OR app_id IS NOT excluded.app_id OR app_name IS NOT excluded.app_name
                OR domain IS NOT excluded.domain OR interval_id IS NOT excluded.interval_id"
        ),
        params![
            device_id,
            span.id,
            span.start_ms,
            span.end_ms,
            span.app_id,
            span.app_name,
            span.domain,
            rev,
            interval_id
        ],
    )?;
    Ok(())
}

fn migrate(conn: &mut Connection, path: &str) -> Result<()> {
    // Development builds stored URLs and titles. There is no migration from
    // them, so say so instead of failing on a column that is not there.
    let early: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('spans') WHERE name IN ('url', 'title')",
        [],
        |r| r.get(0),
    )?;
    if early > 0 {
        return Err(DwellError::OldDatabase {
            path: path.to_owned(),
        });
    }
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let version = version as usize;
    if version > MIGRATIONS.len() {
        return Err(DwellError::Storage(format!(
            "database schema v{version} is newer than this build (v{})",
            MIGRATIONS.len()
        )));
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_addresses_expire_after_fourteen_days_and_success_resets_failures() {
        let mut store = Store::open(":memory:", true).unwrap();
        let code = crate::sync::encode_code(&[19; 32]);
        store.set_sync_config(Some((None, &code))).unwrap();
        let device = crate::sync::WireDevice {
            id: "phone".into(),
            name: "Phone".into(),
            platform: Platform::Android,
        };
        let generation = store.meta_i64(meta::SYNC_GENERATION).unwrap();
        store
            .note_peer(generation, &device, "127.0.0.1:7854", true)
            .unwrap();
        for _ in 0..4 {
            store.peer_failed(generation, "127.0.0.1:7854").unwrap();
        }
        assert_eq!(store.peer_addresses().unwrap(), ["127.0.0.1:7854"]);
        store.mark_peer_synced(generation, "phone").unwrap();
        store.peer_failed(generation, "127.0.0.1:7854").unwrap();
        assert_eq!(store.peer_addresses().unwrap(), ["127.0.0.1:7854"]);
        store
            .note_peer(generation, &device, "127.0.0.1:7854", true)
            .unwrap();
        store
            .conn
            .execute(
                "UPDATE peers SET last_synced_ms = ?1",
                [crate::now_ms() - 13 * 24 * 60 * 60 * 1000],
            )
            .unwrap();
        assert_eq!(store.peer_addresses().unwrap(), ["127.0.0.1:7854"]);
        store
            .conn
            .execute(
                "UPDATE peers SET last_synced_ms = ?1",
                [crate::now_ms() - 14 * 24 * 60 * 60 * 1000 - 1000],
            )
            .unwrap();
        assert_eq!(store.peer_addresses().unwrap(), Vec::<String>::new());
        assert_eq!(store.peers().unwrap().len(), 1);
        store
            .note_peer(generation, &device, "127.0.0.1:7854", true)
            .unwrap();
        store
            .conn
            .execute(
                "UPDATE peers SET last_synced_ms = ?1",
                [crate::now_ms() - 25 * 60 * 60 * 1000],
            )
            .unwrap();
        for _ in 0..4 {
            store.peer_failed(generation, "127.0.0.1:7854").unwrap();
        }
        assert_eq!(store.peer_addresses().unwrap(), ["127.0.0.1:7854"]);
        store.peer_failed(generation - 1, "127.0.0.1:7854").unwrap();
        assert_eq!(store.peer_addresses().unwrap(), ["127.0.0.1:7854"]);
        store.peer_failed(generation, "127.0.0.1:7854").unwrap();
        assert_eq!(store.peer_addresses().unwrap(), Vec::<String>::new());
    }

    /// A crash between two transactions leaves the store as this first call
    /// does: every committed batch covered by the cursor, nothing after it.
    #[test]
    fn a_page_too_big_for_one_transaction_commits_in_prefixes_with_their_cursor() {
        let mut store = Store::open(":memory:", true).unwrap();
        let code = crate::sync::encode_code(&[7; 32]);
        store.set_sync_config(Some((None, &code))).unwrap();
        let generation = store.meta_i64(meta::SYNC_GENERATION).unwrap();
        let batch = |first_rev: i64| {
            Some(crate::sync::Batch {
                device: crate::sync::WireDevice {
                    id: "remote".into(),
                    name: "Other".into(),
                    platform: Platform::Android,
                },
                spans: (first_rev..first_rev + 400)
                    .map(|rev| Span {
                        device_id: "remote".into(),
                        id: format!("s{rev}"),
                        start_ms: rev * 1_000,
                        end_ms: rev * 1_000 + 500,
                        app_id: "terminal".into(),
                        app_name: "Terminal".into(),
                        domain: None,
                        rev,
                    })
                    .collect(),
                filters: None,
                sender: None,
            })
        };
        let page = [
            (batch(1), 10),
            (None, 11),
            (batch(401), 12),
            (batch(801), 13),
        ];
        let progress = |store: &Store| {
            (
                store.meta_i64(meta::PULL_CURSOR).unwrap(),
                store.relay_vector().unwrap().get("remote").copied(),
                store.recent_spans(10_000).unwrap().len(),
            )
        };
        assert_eq!(
            store.merge_pulled(generation, &page).unwrap(),
            Some((3, false))
        );
        assert_eq!(progress(&store), (12, Some(800), 800));
        assert_eq!(
            store.merge_pulled(generation, &page[3..]).unwrap(),
            Some((1, false))
        );
        assert_eq!(progress(&store), (13, Some(1200), 1200));
        assert_eq!(
            store.merge_pulled(generation - 1, &page[3..]).unwrap(),
            None
        );
    }

    #[test]
    fn relay_changes_preserve_peers_account_generation_and_reset_only_relay_progress() {
        let mut store = Store::open(":memory:", true).unwrap();
        let code = crate::sync::encode_code(&[7; 32]);
        store
            .put_device(&store.device_id, "Desktop", Platform::Linux)
            .unwrap();
        store
            .set_sync_config(Some((Some("https://old.example"), &code)))
            .unwrap();
        let generation = store.meta_i64(meta::SYNC_GENERATION).unwrap();
        store
            .note_peer(
                generation,
                &crate::sync::WireDevice {
                    id: "phone".into(),
                    name: "Phone".into(),
                    platform: Platform::Android,
                },
                "127.0.0.1:7854",
                true,
            )
            .unwrap();
        let peers = store.peers().unwrap();
        for url in [Some("https://new.example"), None] {
            for key in [
                meta::PUSHED_REV,
                meta::RELAY_PUSHED,
                meta::PULL_CURSOR,
                meta::FILTERS_PUSHED,
            ] {
                store.set_meta(key, Some("17")).unwrap();
            }
            store.set_meta(meta::SITE_FILTERS, Some("kept")).unwrap();
            store.set_relay_url(url).unwrap();
            assert_eq!(
                store.sync_config().unwrap(),
                (Some((url.map(str::to_owned), code.clone())), 1)
            );
            assert_eq!(store.peers().unwrap(), peers);
            assert_eq!(store.peer_addresses().unwrap(), ["127.0.0.1:7854"]);
            assert_eq!(
                store
                    .conn
                    .query_row(
                        "SELECT account FROM devices WHERE id = ?1",
                        [&store.device_id],
                        |r| r.get::<_, String>(0)
                    )
                    .unwrap(),
                "e44c35f296b205783c35f8bd45da5f74"
            );
            assert_eq!(
                store.meta(meta::SITE_FILTERS).unwrap().as_deref(),
                Some("kept")
            );
            for key in [
                meta::PUSHED_REV,
                meta::RELAY_PUSHED,
                meta::PULL_CURSOR,
                meta::FILTERS_PUSHED,
            ] {
                assert_eq!(store.meta(key).unwrap(), None);
            }
            store.set_meta(meta::PULL_CURSOR, Some("27")).unwrap();
            store.set_relay_url(url).unwrap();
            assert_eq!(store.meta_i64(meta::PULL_CURSOR).unwrap(), 27);
        }
    }

    #[test]
    fn legacy_migration_preserves_account_and_relay_progress() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        put_meta(&conn, meta::DEVICE_ID, Some("legacy")).unwrap();
        put_meta(
            &conn,
            meta::SYNC_CODE,
            Some(&crate::sync::encode_code(&[7; 32])),
        )
        .unwrap();
        put_meta(&conn, meta::SYNC_SERVER, Some("http://127.0.0.1:8787")).unwrap();
        put_meta(&conn, meta::PUSHED_REV, Some("17")).unwrap();
        put_meta(&conn, meta::PULL_CURSOR, Some("27")).unwrap();
        conn.execute("INSERT INTO devices(id, name, platform) VALUES ('legacy', 'Legacy', 'linux'), ('remote', 'Other', 'android')", []).unwrap();
        conn.execute("INSERT INTO spans(device_id, id, start_ms, end_ms, app_id, app_name, rev) VALUES ('legacy', 's1', 0, 60000, 'terminal', 'Terminal', 17), ('remote', 's2', 60000, 90000, 'terminal', 'Terminal', 4)", []).unwrap();
        drop(conn);
        let mut store = Store::open(path.to_str().unwrap(), false).unwrap();
        let account = "e44c35f296b205783c35f8bd45da5f74";
        assert_eq!(
            store.vector(account).unwrap(),
            Vector::from([("legacy".into(), 17)])
        );
        assert_eq!(
            store.relay_vector().unwrap(),
            Vector::from([("legacy".into(), 17)])
        );
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert!(
            store
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'spans_len')",
                    [],
                    |r| r.get::<_, bool>(0)
                )
                .unwrap()
        );
        assert_eq!(store.meta("p2p_migrate_accounts").unwrap(), None);
        assert_eq!(store.meta_i64(meta::PULL_CURSOR).unwrap(), 0);
        assert_eq!(store.recent_spans(10).unwrap().len(), 2);
        let generation = store.meta_i64(meta::SYNC_GENERATION).unwrap();
        let batch = crate::sync::Batch {
            device: crate::sync::WireDevice {
                id: "remote".into(),
                name: "Other".into(),
                platform: Platform::Android,
            },
            spans: store
                .recent_spans(10)
                .unwrap()
                .into_iter()
                .filter(|s| s.device_id == "remote")
                .collect(),
            filters: None,
            sender: None,
        };
        assert_eq!(
            store
                .merge_pulled(generation, &[(Some(batch), 27)])
                .unwrap(),
            Some((1, false))
        );
        assert_eq!(
            store.vector(account).unwrap(),
            Vector::from([("legacy".into(), 17), ("remote".into(), 4)])
        );
        assert_eq!(
            store.relay_vector().unwrap(),
            Vector::from([("legacy".into(), 17), ("remote".into(), 4)])
        );
        assert_eq!(store.meta_i64(meta::PULL_CURSOR).unwrap(), 27);
        assert!(
            store
                .next_batch(account, &store.relay_vector().unwrap())
                .unwrap()
                .is_none()
        );
        assert_eq!(store.recent_spans(10).unwrap().len(), 2);
    }

    #[test]
    fn vector_holds_only_account_origins_with_spans_and_a_device_row() {
        let mut store = Store::open(":memory:", true).unwrap();
        let own = store.device_id.clone();
        store.put_device(&own, "Desktop", Platform::Linux).unwrap();
        store
            .set_sync_config(Some((None, &crate::sync::encode_code(&[7; 32]))))
            .unwrap();
        let account = "e44c35f296b205783c35f8bd45da5f74";
        store
            .conn
            .execute_batch(&format!(
                "INSERT INTO devices (id, name, platform, account) VALUES
                    ('phone', 'Phone', 'android', '{account}'),
                    ('tablet', 'Tablet', 'android', '{account}'),
                    ('other', 'Other', 'linux', 'another-account'),
                    ('legacy', 'Legacy', 'linux', NULL);
                 INSERT INTO spans (device_id, id, start_ms, end_ms, app_id, app_name, rev) VALUES
                    ('{own}', 'a', 0, 1, 'x', 'X', 5),
                    ('phone', 'b', 0, 1, 'x', 'X', 3),
                    ('phone', 'c', 0, 1, 'x', 'X', 9),
                    ('other', 'd', 0, 1, 'x', 'X', 40),
                    ('legacy', 'e', 0, 1, 'x', 'X', 41),
                    ('ghost', 'f', 0, 1, 'x', 'X', 42);"
            ))
            .unwrap();
        assert_eq!(
            store.vector(account).unwrap(),
            Vector::from([(own, 5), ("phone".into(), 9)])
        );
    }

    #[test]
    fn spans_between_keeps_every_overlap_under_the_length_bound() {
        const H: Millis = 3_600_000;
        const DAY: Millis = 24 * H;
        let start = 100 * DAY;
        let mut store = Store::open(":memory:", true).unwrap();
        let own = store.device_id.clone();
        let span = |device_id: &str, id: &str, start_ms: Millis, end_ms: Millis| Span {
            device_id: device_id.into(),
            id: id.into(),
            start_ms,
            end_ms,
            app_id: "terminal".into(),
            app_name: "Terminal".into(),
            domain: None,
            rev: 1,
        };
        for s in [
            span(&own, "three-days", start - 3 * DAY, start + H),
            span(&own, "ends-at-start", start - H, start),
            span(&own, "starts-at-end", start + DAY, start + DAY + H),
            span(&own, "zero-inside", start + 2 * H, start + 2 * H),
            span(&own, "zero-at-start", start, start),
            span(&own, "old", start - 10 * DAY, start - 10 * DAY + H),
        ] {
            store.put_own_span(s).unwrap();
        }
        let ids = |store: &Store| {
            let mut ids: Vec<String> = store
                .spans_between(start, start + DAY, None)
                .unwrap()
                .into_iter()
                .map(|s| s.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids(&store), ["three-days", "zero-inside"]);

        // The longest span ends 1 ms into the range, so the bound has no slack.
        store
            .set_sync_config(Some((None, &crate::sync::encode_code(&[7; 32]))))
            .unwrap();
        let generation = store.meta_i64(meta::SYNC_GENERATION).unwrap();
        let batch = crate::sync::Batch {
            device: crate::sync::WireDevice {
                id: "phone".into(),
                name: "Phone".into(),
                platform: Platform::Android,
            },
            spans: vec![span("phone", "five-days", start + 1 - 5 * DAY, start + 1)],
            filters: None,
            sender: None,
        };
        assert!(store.merge_remote(generation, &batch).unwrap().is_some());
        assert_eq!(ids(&store), ["five-days", "three-days", "zero-inside"]);
        // A handle that could not build the index reads the same spans.
        store.conn.execute_batch("DROP INDEX spans_len").unwrap();
        assert_eq!(ids(&store), ["five-days", "three-days", "zero-inside"]);
        store
            .conn
            .execute_batch("CREATE INDEX spans_len ON spans (end_ms - start_ms)")
            .unwrap();
        assert_eq!(
            store
                .spans_between(start, start + DAY, Some("phone"))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn spans_between_keeps_spans_whose_length_overflows_i64() {
        for (start_ms, end_ms, from, to) in [
            (i64::MIN, 10, 0, 20),
            (
                -4611686018427389404,
                4611686018427388504,
                4611686018427388503,
                4611686018427388504,
            ),
        ] {
            let mut store = Store::open(":memory:", true).unwrap();
            let span = Span {
                device_id: store.device_id.clone(),
                id: "long".into(),
                start_ms,
                end_ms,
                app_id: "terminal".into(),
                app_name: "Terminal".into(),
                domain: None,
                rev: 1,
            };
            store.put_own_span(span.clone()).unwrap();
            assert_eq!(store.spans_between(from, to, None).unwrap(), [span]);
        }
    }

    #[test]
    fn a_failed_vacuum_does_not_fail_the_filter_change_and_sync_retries_it() {
        let store = Store::open(":memory:", true).unwrap();
        // VACUUM needs an internal ATTACH; the limit makes that operation fail.
        // The connection owns this handle and remains alive for the call.
        let previous = unsafe {
            rusqlite::ffi::sqlite3_limit(
                store.conn.handle(),
                rusqlite::ffi::SQLITE_LIMIT_ATTACHED,
                0,
            )
        };
        assert!(store.conn.execute_batch("VACUUM").is_err());
        let dwell = crate::Dwell::from_store(store).unwrap();
        assert_eq!(
            dwell.add_site_filter("example.com".into()).unwrap(),
            "example.com"
        );
        assert_eq!(dwell.site_filters().unwrap(), ["example.com"]);
        {
            let store = dwell.inner.store();
            assert_eq!(store.meta(meta::FILTERS_VACUUMED).unwrap(), None);
            // The guard keeps the connection and its handle alive.
            unsafe {
                rusqlite::ffi::sqlite3_limit(
                    store.conn.handle(),
                    rusqlite::ffi::SQLITE_LIMIT_ATTACHED,
                    previous,
                );
            }
        }
        assert!(matches!(
            dwell.sync_now(),
            Err(DwellError::SyncNotConfigured)
        ));
        assert_eq!(
            dwell
                .inner
                .store()
                .meta(meta::FILTERS_VACUUMED)
                .unwrap()
                .as_deref(),
            Some("1")
        );
    }

    #[test]
    fn vacuum_succeeds_next_to_a_reader_and_sync_retries_the_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db");
        let store = Store::open(path.to_str().unwrap(), true).unwrap();
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "journal_size_limit", |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        // 2 is MEMORY: a scrub's sorts and statement journals must not reach temp files.
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "temp_store", |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
        store
            .add_hint(0, "chrome", true, "mail.example.com")
            .unwrap();
        let reader = Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT * FROM web_hints;")
            .unwrap();
        let dwell = crate::Dwell::from_store(store).unwrap();
        dwell.add_site_filter("example.com".into()).unwrap();
        {
            let store = dwell.inner.store();
            assert_eq!(
                store.meta(meta::FILTERS_VACUUMED).unwrap().as_deref(),
                Some("1")
            );
            assert_eq!(
                store
                    .meta(meta::FILTERS_CHECKPOINT_PENDING)
                    .unwrap()
                    .as_deref(),
                Some("1")
            );
            assert_eq!(
                store
                    .latest_hint("chrome", false, 0, 0)
                    .unwrap()
                    .unwrap()
                    .domain,
                ""
            );
        }
        let wal = path.with_extension("db-wal");
        assert!(
            std::fs::read(&wal)
                .unwrap()
                .windows(b"mail.example.com".len())
                .any(|w| w == b"mail.example.com")
        );
        reader.execute_batch("ROLLBACK").unwrap();
        assert!(matches!(
            dwell.sync_now(),
            Err(DwellError::SyncNotConfigured)
        ));
        assert_eq!(
            dwell
                .inner
                .store()
                .meta(meta::FILTERS_CHECKPOINT_PENDING)
                .unwrap(),
            None
        );
        assert!(
            !std::fs::read(wal)
                .unwrap()
                .windows(b"mail.example.com".len())
                .any(|w| w == b"mail.example.com")
        );
    }

    /// The per-domain loop `scrub` used before it made one pass for all
    /// matching domains. The tests check both give the same result.
    fn scrub_per_domain(
        tx: &rusqlite::Transaction,
        device_id: &str,
        domains: &[String],
    ) -> Result<()> {
        if domains.is_empty() {
            return Ok(());
        }
        let filters = Filters {
            domains: domains.to_vec(),
            ..Filters::default()
        };
        let matching: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT domain FROM spans WHERE domain IS NOT NULL UNION SELECT domain FROM web_hints",
            )?;
            stmt.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter(|domain| filters.hides(domain))
                .collect()
        };
        for domain in matching {
            let own: Vec<(Span, Option<String>)> = {
                let mut stmt = tx.prepare(&format!(
                    "SELECT {SPAN_COLUMNS}, interval_id FROM spans WHERE device_id = ?2 AND domain = ?1"
                ))?;
                stmt.query_map(params![domain, device_id], |r| {
                    Ok((span_from_row(r)?, r.get(8)?))
                })?
                .collect::<rusqlite::Result<_>>()?
            };
            for (mut span, interval_id) in own {
                span.domain = None;
                upsert_own(tx, device_id, span, interval_id.as_deref())?;
            }
            tx.execute(
                "UPDATE spans SET domain = NULL WHERE device_id != ?2 AND domain = ?1",
                params![domain, device_id],
            )?;
            tx.execute(
                "UPDATE web_hints SET domain = '' WHERE domain = ?1",
                [domain],
            )?;
        }
        let value = tx
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [goals::META_KEY],
                |r| r.get(0),
            )
            .optional()?;
        let mut goals = goals::parse(value);
        goals
            .retain(|g| !matches!(&g.target, GoalTarget::Site { domain } if filters.hides(domain)));
        let value =
            (!goals.is_empty()).then(|| serde_json::to_string(&goals).expect("goals serialize"));
        put_meta(tx, goals::META_KEY, value.as_deref())?;
        Ok(())
    }

    /// Two stores on copies of one database: own spans (some with an
    /// interval), a remote device's spans, and hints, over several domains
    /// that one filter on example.com hides.
    fn scrub_fixture(dir: &std::path::Path) -> (Store, Store) {
        let path = dir.join("fixture.db");
        let mut store = Store::open(path.to_str().unwrap(), true).unwrap();
        let code = crate::sync::encode_code(&[11; 32]);
        store
            .put_device(&store.device_id, "Desktop", Platform::Macos)
            .unwrap();
        store.set_sync_config(Some((None, &code))).unwrap();
        store
            .put_device("phone", "Phone", Platform::Android)
            .unwrap();
        let own = store.device_id.clone();
        let spans = [
            (&*own, "o1", Some("a.example.com"), 1),
            (&own, "o2", Some("b.example.com"), 2),
            (&own, "o3", Some("a.example.com"), 3),
            (&own, "o4", Some("example.com"), 4),
            (&own, "o5", Some("keep.org"), 5),
            (&own, "o6", None, 6),
            (&own, "o7", Some("notexample.com"), 7),
            (&own, "o8", Some("q\"uo\\te.example.com"), 8),
            ("phone", "p1", Some("mail.example.com"), 40),
            ("phone", "p2", Some("keep.org"), 41),
            ("phone", "p3", Some("example.com"), 42),
            ("phone", "p4", Some("bücher.\"a\\.example.com"), 43),
        ];
        for (i, (device, id, domain, rev)) in spans.into_iter().enumerate() {
            store
                .conn
                .execute(
                    &format!("INSERT INTO spans ({SPAN_COLUMNS}) VALUES (?1, ?2, ?3, ?4, 'app', 'App', ?5, ?6)"),
                    params![device, id, i as i64 * 1000, i as i64 * 1000 + 500, domain, rev],
                )
                .unwrap();
        }
        store
            .conn
            .execute(
                "UPDATE spans SET interval_id = 'iv1' WHERE id IN ('o2', 'o3')",
                [],
            )
            .unwrap();
        for (at, domain) in [
            (1, "mail.example.com"),
            (2, "keep.org"),
            (3, ""),
            (4, "c.example.com"),
            (5, "example.com"),
            (6, "café.example.com"),
        ] {
            store.add_hint(at, "chrome", true, domain).unwrap();
        }
        drop(store);
        let other = dir.join("old.db");
        std::fs::copy(&path, &other).unwrap();
        (
            Store::open(path.to_str().unwrap(), false).unwrap(),
            Store::open(other.to_str().unwrap(), false).unwrap(),
        )
    }

    /// Rows without revs, each device's sorted revs, the spans whose rev
    /// moved past `bumped_after`, hints and meta.
    type Dump = (
        Vec<String>,
        Vec<(String, i64)>,
        Vec<String>,
        Vec<String>,
        Vec<String>,
    );

    fn dump(store: &Store, bumped_after: i64) -> Dump {
        let rows = |sql: &str| -> Vec<String> {
            let mut stmt = store.conn.prepare(sql).unwrap();
            let n = stmt.column_count();
            stmt.query_map([], |r| {
                Ok((0..n)
                    .map(|i| format!("{:?}", r.get::<_, rusqlite::types::Value>(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
        };
        let mut stmt = store
            .conn
            .prepare("SELECT device_id, rev FROM spans ORDER BY device_id, rev")
            .unwrap();
        let revs = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        (
            rows(
                "SELECT device_id, id, start_ms, end_ms, app_id, app_name, domain, interval_id FROM spans ORDER BY device_id, id",
            ),
            revs,
            rows(&format!(
                "SELECT device_id, id FROM spans WHERE rev > {bumped_after} AND device_id != 'phone' ORDER BY id"
            )),
            rows("SELECT at_ms, browser, known_browser, domain FROM web_hints ORDER BY rowid"),
            rows("SELECT key, value FROM meta ORDER BY key"),
        )
    }

    #[test]
    fn one_pass_scrub_matches_the_per_domain_loop_for_a_local_filter() {
        let dir = tempfile::tempdir().unwrap();
        let (mut new, mut old) = scrub_fixture(dir.path());
        let filters = Filters {
            domains: vec!["example.com".into()],
            set_at_ms: 10,
            set_by: new.device_id.clone(),
        };
        new.put_site_filters(&filters, &filters.domains).unwrap();
        let tx = old
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        put_meta(&tx, meta::SITE_FILTERS, Some(&filters.serialize())).unwrap();
        scrub_per_domain(&tx, &old.device_id, &filters.domains).unwrap();
        put_meta(&tx, meta::FILTERS_CHECKPOINT_PENDING, Some("1")).unwrap();
        tx.commit().unwrap();

        let after = dump(&new, 8);
        assert_eq!(after, dump(&old, 8));
        assert_eq!(
            after
                .0
                .iter()
                .filter(|r| r.contains("example.com\""))
                .count(),
            1,
            "only notexample.com keeps its name: {:#?}",
            after.0
        );
        // Own spans o1-o4 and o8 get new revs 9-13; remote revs stay.
        assert_eq!(after.2.len(), 5);
        assert!(after.1.iter().any(|(d, r)| d == "phone" && *r == 43));
        assert_eq!(after.1.iter().map(|(_, r)| *r).max(), Some(43));
        assert!(
            after
                .0
                .iter()
                .any(|r| r.contains("\"o3\"") && r.ends_with("Text(\"iv1\")"))
        );
        assert_eq!(
            after.3.iter().filter(|r| r.ends_with("Text(\"\")")).count(),
            5
        );
    }

    #[test]
    fn one_pass_scrub_matches_the_per_domain_loop_for_an_adopted_list() {
        let dir = tempfile::tempdir().unwrap();
        let (mut new, mut old) = scrub_fixture(dir.path());
        let filters = Filters {
            domains: vec!["example.com".into(), "keep.org".into()],
            set_at_ms: 10,
            set_by: "laptop".into(),
        };
        let batch = crate::sync::Batch {
            device: crate::sync::WireDevice {
                id: "laptop".into(),
                name: "Laptop".into(),
                platform: Platform::Linux,
            },
            spans: vec![Span {
                device_id: "laptop".into(),
                id: "l1".into(),
                start_ms: 0,
                end_ms: 10,
                app_id: "app".into(),
                app_name: "App".into(),
                domain: Some("x.keep.org".into()),
                rev: 1,
            }],
            filters: Some(filters.clone()),
            sender: None,
        };
        let generation = new.meta_i64(meta::SYNC_GENERATION).unwrap();
        assert!(new.merge_remote(generation, &batch).unwrap().is_some());
        let tx = old
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        put_meta(&tx, meta::SITE_FILTERS, Some(&filters.serialize())).unwrap();
        scrub_per_domain(&tx, &old.device_id, &filters.domains).unwrap();
        put_meta(&tx, meta::FILTERS_CHECKPOINT_PENDING, Some("1")).unwrap();
        tx.commit().unwrap();
        // The list is already current, so this merge only adds the span.
        assert!(old.merge_remote(generation, &batch).unwrap().is_some());

        let after = dump(&new, 8);
        assert_eq!(after, dump(&old, 8));
        assert!(
            !after
                .0
                .iter()
                .any(|r| r.contains("example.com\"") && !r.contains("notexample"))
        );
        assert!(!after.0.iter().any(|r| r.contains("keep.org")));
        assert_eq!(after.2.len(), 6);
    }

    #[test]
    fn a_filter_that_matches_nothing_changes_only_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let (mut new, old) = scrub_fixture(dir.path());
        let filters = Filters {
            domains: vec!["nothing.test".into()],
            set_at_ms: 10,
            set_by: new.device_id.clone(),
        };
        let before = dump(&old, 8);
        new.put_site_filters(&filters, &filters.domains).unwrap();
        let after = dump(&new, 8);
        assert_eq!(
            (&after.0, &after.1, &after.2, &after.3),
            (&before.0, &before.1, &before.2, &before.3)
        );
        assert!(after.2.is_empty());
    }
}
