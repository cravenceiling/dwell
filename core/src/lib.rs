//! Public contract shared by every Dwell app. Swift and Kotlin see exactly this
//! through UniFFI; the Linux app links it as a Rust crate. See docs/DESIGN.md.

use std::sync::{Arc, Mutex, MutexGuard};

mod apps;
mod breaks;
pub use breaks::BreakReminder;
mod day;
pub use day::{DayDetail, DayItem, DayQuery, DeviceDay, ItemKind, Session};
mod filters;
pub use filters::Filters;
mod goals;
pub use goals::{Goal, GoalTarget, MAX_GOALS, MIN_GOAL_LIMIT_MS};
mod listener;
mod p2p;
mod store;
mod summary;
mod sync;
mod tracker;
mod web;

pub use store::Span;

uniffi::setup_scaffolding!();

pub type Millis = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Macos,
    Linux,
    Android,
    Ios,
    Windows,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub last_seen_ms: Millis,
}

/// The page a browser shows. The core keeps only the domain of `url` and
/// never stores the URL itself, so a path, query or fragment stays in memory.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct WebPage {
    /// A full URL or just an origin (`https://www.youtube.com`). Schemeless
    /// input (`youtube.com/watch`, as Android URL bars show it) reads as https.
    pub url: String,
}

/// What a collector sees in front of the user right now.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct Activity {
    /// Platform app id: bundle id, Android package, or X11/Wayland app class.
    pub app_id: String,
    pub app_name: String,
    /// Set when the collector read the URL itself (macOS AppleScript).
    /// When `None` and the app is a browser, the core attributes the latest web hint.
    pub web: Option<WebPage>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct SummaryQuery {
    pub start_ms: Millis,
    pub end_ms: Millis,
    /// Width of each slot in `Summary::buckets`. 3_600_000 for an hourly day view.
    pub bucket_ms: Millis,
    /// `None` means all devices.
    pub device_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct DeviceUsage {
    pub device: DeviceInfo,
    pub total_ms: Millis,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct DomainUsage {
    pub domain: String,
    pub total_ms: Millis,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct AppUsage {
    /// Canonical key: same value for Chrome on macOS, Linux and Android.
    pub app_key: String,
    pub app_name: String,
    pub is_browser: bool,
    pub total_ms: Millis,
    /// Sorted by time, descending. Empty for non-browsers. Browser time with no
    /// site recorded is one row with an empty `domain`, which apps show as "Other".
    pub domains: Vec<DomainUsage>,
    /// The distinct platform `app_id`s behind this row, most time first, ties
    /// by id. Apps use them to find a local icon (`com.google.Chrome` for `chrome`).
    #[uniffi(default = [])]
    pub app_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct Summary {
    pub start_ms: Millis,
    pub end_ms: Millis,
    pub total_ms: Millis,
    pub by_device: Vec<DeviceUsage>,
    /// Sorted by time, descending.
    pub apps: Vec<AppUsage>,
    /// Domains across all browsers and devices, sorted by time, descending.
    /// Never has an empty `domain`.
    pub sites: Vec<DomainUsage>,
    pub buckets: Vec<Millis>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct SyncConfig {
    pub server_url: Option<String>,
    pub sync_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct PeerInfo {
    pub device_id: String,
    pub name: String,
    pub platform: Platform,
    pub last_seen_ms: Millis,
    pub last_synced_ms: Millis,
    pub nearby: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize)]
pub struct SyncReport {
    pub pushed_spans: u64,
    pub pulled_spans: u64,
    pub finished_at_ms: Millis,
    /// Batches from the server that would not decrypt or parse. Sync skips
    /// them for good, so one corrupt batch cannot stop every later one.
    #[uniffi(default = 0)]
    pub skipped_batches: u64,
    #[uniffi(default = 0)]
    pub peers: u64,
    #[uniffi(default = [])]
    pub peer_errors: Vec<String>,
    #[uniffi(default = None)]
    pub relay_error: Option<DwellError>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, thiserror::Error, uniffi::Error)]
pub enum DwellError {
    #[error("storage: {0}")]
    Storage(String),
    #[error("sync is not configured")]
    SyncNotConfigured,
    #[error("invalid sync code")]
    InvalidSyncCode,
    #[error("peer refused the sync code")]
    PeerRefused,
    #[error("network: {0}")]
    Network(String),
    #[error("server rejected request: {status} {message}")]
    Server { status: u16, message: String },
    #[error("could not decrypt data from the server: wrong sync code?")]
    Decrypt,
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// The database at `path` is from an early build that stored web
    /// addresses and titles. There is no migration, so the only way on is to
    /// delete it. Apps show their own "start over" steps for this one error.
    #[error(
        "{path} was made by an early test build of Dwell and can't be opened. Delete it, with its -wal and -shm files, to start over."
    )]
    OldDatabase { path: String },
}

pub(crate) fn now_ms() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as Millis)
}

fn own_device(store: &store::Store) -> DeviceInfo {
    let devices = store.devices().unwrap_or_default();
    devices
        .into_iter()
        .find(|d| d.id == store.device_id)
        .unwrap_or_else(|| DeviceInfo {
            id: store.device_id.clone(),
            name: String::new(),
            platform: Platform::Linux,
            last_seen_ms: 0,
        })
}

/// State shared with the web listener thread.
pub(crate) struct Inner {
    store: Mutex<store::Store>,
}

impl Inner {
    fn store(&self) -> MutexGuard<'_, store::Store> {
        self.store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn finish_scrub(&self) {
        let path = {
            let store = self.store();
            match &store.maintenance_path {
                Some(path) => path.clone(),
                None => {
                    store.finish_scrub();
                    return;
                }
            }
        };
        store::finish_scrub_at(&path);
    }

    pub(crate) fn device_name(&self) -> String {
        own_device(&self.store()).name
    }

    /// `None` records a no-page hint.
    pub(crate) fn web_hint(
        &self,
        at_ms: Millis,
        browser: &str,
        page: Option<&WebPage>,
    ) -> Result<(), DwellError> {
        web::record_hint(&self.store(), at_ms, browser, page)
    }
}

/// One per process. Thread-safe; every method may block on SQLite or the network,
/// so UI code calls it off the main thread.
#[derive(uniffi::Object)]
pub struct Dwell {
    inner: Arc<Inner>,
    listener_started: Mutex<bool>,
    /// Held for a whole `sync_now`, so the UI and a background job never
    /// push the same batch twice.
    syncing: Mutex<()>,
    peers: Mutex<p2p::State>,
}

impl Dwell {
    fn from_store(store: store::Store) -> Result<Arc<Self>, DwellError> {
        web::prune(&store)?;
        Ok(Arc::new(Dwell {
            inner: Arc::new(Inner {
                store: Mutex::new(store),
            }),
            listener_started: Mutex::new(false),
            syncing: Mutex::new(()),
            peers: Mutex::default(),
        }))
    }

    /// Opens an existing database without touching its device name or platform.
    /// Rust-only, for tools such as `dwell-cli` that inspect another app's data.
    pub fn open_existing(db_path: &str) -> Result<Arc<Self>, DwellError> {
        Self::from_store(store::Store::open(db_path, false)?)
    }

    /// Raw span rows from every device, newest first. Rust-only, for `dwell-cli`.
    pub fn recent_spans(&self, limit: usize) -> Result<Vec<Span>, DwellError> {
        self.inner.store().recent_spans(limit)
    }

    /// The client for the stored config, and the config generation it belongs to.
    #[cfg(test)]
    fn sync_client(&self) -> Result<(sync::Client, i64), DwellError> {
        let (config, generation) = self.inner.store().sync_config()?;
        let (server_url, code) = config.ok_or(DwellError::SyncNotConfigured)?;
        // A URL stored by an older build was never held to today's rule, so
        // every client is built from the URL as it checks out now.
        let server_url = sync::check_server_url(&server_url.ok_or(DwellError::SyncNotConfigured)?)?;
        let client = sync::Client::new(&server_url, sync::Keys::derive(&code)?);
        Ok((client, generation))
    }

    /// Stops early, without error, once the sync config changes under it.
    fn push(&self, client: &sync::Client, generation: i64) -> Result<u64, DwellError> {
        let mut pushed = 0;
        loop {
            // One snapshot, so a batch read under this generation only holds
            // spans recorded before any account switch.
            let next = self.inner.store().snapshot(|store| {
                if store.meta_i64(store::meta::SYNC_GENERATION)? != generation {
                    return Ok(None);
                }
                let mut vector = store.relay_vector()?;
                // An origin that uploads its own rows will upload the ones this
                // device learned over the LAN too.
                for origin in store.relay_uploaders()? {
                    vector.insert(origin, i64::MAX);
                }
                let mut batch = store.next_batch(&client.keys().space_id, &vector)?;
                if batch.is_none() {
                    let filters = store.site_filters()?;
                    if filters.set_at_ms <= store.meta_i64(store::meta::FILTERS_PUSHED)? {
                        return Ok(None);
                    }
                    let device = own_device(store);
                    batch = Some(sync::Batch {
                        device: sync::WireDevice {
                            id: device.id,
                            name: device.name,
                            platform: device.platform,
                        },
                        spans: vec![],
                        filters: Some(filters),
                        sender: None,
                    });
                }
                let mut batch = batch.expect("batch or filters");
                batch.sender = Some(store.device_id.clone());
                let max_rev = batch.spans.last().map_or(0, |span| span.rev);
                let filters_at = batch
                    .filters
                    .as_ref()
                    .map_or(0, |filters| filters.set_at_ms);
                Ok(Some((batch, max_rev, filters_at)))
            })?;
            let Some((batch, max_rev, filters_at)) = next else {
                return Ok(pushed);
            };
            client.push(&batch)?;
            pushed += batch.spans.len() as u64;
            if !self.inner.store().advance_relay(
                generation,
                &batch.device.id,
                max_rev,
                filters_at,
            )? {
                return Ok(pushed);
            }
        }
    }

    /// Returns `(pulled spans, skipped batches)`. Stops early, without error,
    /// once the sync config changes under it.
    fn pull(&self, client: &sync::Client, generation: i64) -> Result<(u64, u64), DwellError> {
        let mut pulled = 0;
        let mut skipped = 0;
        let mut rescanned = false;
        // A pull that reads the space from the start (a join, a reset, a relay
        // change or a rescan) is reading old uploads, however few.
        let mut from_start = false;
        loop {
            let (cursor, own_id) = {
                let store = self.inner.store();
                (
                    store.meta_i64(store::meta::PULL_CURSOR)?,
                    store.device_id.clone(),
                )
            };
            from_start |= cursor == 0;
            let page = client.pull(cursor)?;
            // The cursor is past the newest batch the server has. Cursors are
            // not authenticated, so a server or anything in between could have
            // sent a bogus one. Merging is idempotent by rev, so read the whole
            // space again, at most once per sync so a server that keeps lying
            // cannot keep this loop going.
            if cursor > page.head && !rescanned {
                rescanned = true;
                if !self.inner.store().reset_pull_cursor(generation)? {
                    return Ok((pulled, skipped));
                }
                continue;
            }
            let batches: Vec<_> = page
                .batches
                .iter()
                .map(|item| {
                    let mut batch = client.keys().open(&item.envelope).ok();
                    // Only the last page of an incremental pull holds recent
                    // uploads. An older self-upload must not hold its origin back.
                    if (from_start || page.more)
                        && let Some(batch) = &mut batch
                    {
                        batch.sender = None;
                    }
                    (batch, item.cursor)
                })
                .collect();
            let mut done = 0;
            while done < batches.len() {
                let Some((merged, adopted)) = self
                    .inner
                    .store()
                    .merge_pulled(generation, &batches[done..])?
                else {
                    return Ok((pulled, skipped));
                };
                let chunk = &batches[done..done + merged];
                for ((batch, _), item) in chunk.iter().zip(&page.batches[done..]) {
                    // A batch of this device's own rows only moved its upload
                    // position.
                    if item.envelope.device_id == own_id {
                        continue;
                    }
                    pulled += batch.as_ref().map_or(0, |b| b.spans.len() as u64);
                    skipped += u64::from(batch.is_none());
                }
                // Every batch carries the filters once any are set, so only a
                // newer list pays for maintenance. Running it here, not at the
                // end, keeps a long pull from leaving hidden sites in free
                // pages and the WAL until it finishes.
                if adopted {
                    self.inner.finish_scrub();
                }
                done += merged;
            }
            if !page.more || page.batches.is_empty() {
                return Ok((pulled, skipped));
            }
        }
    }
}

#[uniffi::export]
impl Dwell {
    /// Opens or creates the database. The device id is generated on first open and
    /// kept; `device_name` and `platform` are updated on every open.
    #[uniffi::constructor]
    pub fn open(
        db_path: String,
        device_name: String,
        platform: Platform,
    ) -> Result<std::sync::Arc<Self>, DwellError> {
        let store = store::Store::open(&db_path, true)?;
        let device_name = web::clip(device_name, web::MAX_DEVICE_NAME_BYTES);
        store.put_device(&store.device_id, &device_name, platform)?;
        let dwell = Self::from_store(store)?;
        // Devices without sync never reach the retry at the end of `sync_now`.
        dwell.inner.finish_scrub();
        Ok(dwell)
    }

    pub fn device(&self) -> DeviceInfo {
        own_device(&self.inner.store())
    }

    /// Heartbeat path (macOS, Linux). `None` means the user is away.
    pub fn heartbeat(&self, at_ms: Millis, activity: Option<Activity>) -> Result<(), DwellError> {
        tracker::heartbeat(&mut self.inner.store(), at_ms, activity)
    }

    /// Heartbeat path, for an idle timeout. The user left at `last_input_ms`:
    /// behaves like `heartbeat(now_ms, None)`, then cuts every heartbeat span
    /// back to `last_input_ms`, including spans already closed after it.
    pub fn away_since(&self, last_input_ms: Millis, now_ms: Millis) -> Result<(), DwellError> {
        tracker::away_since(&mut self.inner.store(), last_input_ms, now_ms)
    }

    /// Interval path (Android UsageStats). Idempotent for the same `(app_id, start_ms)`.
    /// `end_ms <= start_ms` retracts the interval stored for `(app_id, start_ms)`:
    /// every piece becomes zero-length with a new `rev`, so other devices drop it
    /// too. With no such interval it does nothing.
    pub fn record_interval(
        &self,
        start_ms: Millis,
        end_ms: Millis,
        activity: Activity,
    ) -> Result<(), DwellError> {
        tracker::record_interval(&mut self.inner.store(), start_ms, end_ms, activity)
    }

    /// Active-tab report from the browser extension or the Android accessibility service.
    pub fn web_hint(
        &self,
        at_ms: Millis,
        browser: String,
        page: WebPage,
    ) -> Result<(), DwellError> {
        self.inner.web_hint(at_ms, &browser, Some(&page))
    }

    /// The browser shows no web page now (new tab, `chrome://`, a PDF, or a
    /// private window), so time from `at_ms` on goes to no site until the
    /// next `web_hint`.
    pub fn web_cleared(&self, at_ms: Millis, browser: String) -> Result<(), DwellError> {
        self.inner.web_hint(at_ms, &browser, None)
    }

    /// Closes the open span. Call on sleep, lock and quit.
    pub fn flush(&self, at_ms: Millis) -> Result<(), DwellError> {
        tracker::close(&mut self.inner.store(), at_ms)
    }

    pub fn summary(&self, query: SummaryQuery) -> Result<Summary, DwellError> {
        let store = self.inner.store();
        let spans =
            store.spans_between(query.start_ms, query.end_ms, query.device_id.as_deref())?;
        summary::summarize(&query, &spans, &store.devices()?)
    }

    pub fn day(&self, query: DayQuery) -> Result<DayDetail, DwellError> {
        self.inner.store().snapshot(|store| {
            let spans = store.spans_between(query.start_ms, query.end_ms, None)?;
            Ok(day::detail(&query, &spans, &store.devices()?))
        })
    }

    /// Every device known locally, this one first.
    pub fn devices(&self) -> Result<Vec<DeviceInfo>, DwellError> {
        self.inner.store().devices()
    }

    /// This device's goals, in the order they were saved.
    pub fn goals(&self) -> Result<Vec<Goal>, DwellError> {
        Ok(goals::parse(self.inner.store().meta(goals::META_KEY)?))
    }

    /// Replaces every goal. An empty list removes them all.
    pub fn set_goals(&self, goals: Vec<Goal>) -> Result<(), DwellError> {
        goals::check(&goals)?;
        let value =
            (!goals.is_empty()).then(|| serde_json::to_string(&goals).expect("goals serialize"));
        self.inner
            .store()
            .set_meta(goals::META_KEY, value.as_deref())
    }

    /// This device's reminder settings. They never sync.
    pub fn break_reminder(&self) -> Result<BreakReminder, DwellError> {
        Ok(self
            .inner
            .store()
            .meta(breaks::META_KEY)?
            .and_then(|value| serde_json::from_str::<BreakReminder>(&value).ok())
            .filter(|config| config.check().is_ok())
            .unwrap_or_default())
    }

    pub fn set_break_reminder(&self, config: BreakReminder) -> Result<(), DwellError> {
        config.check()?;
        let value = serde_json::to_string(&config).expect("reminder settings serialize");
        self.inner.store().set_meta(breaks::META_KEY, Some(&value))
    }

    pub fn site_filters(&self) -> Result<Vec<String>, DwellError> {
        Ok(self.inner.store().site_filters()?.domains)
    }

    pub fn add_site_filter(&self, site: String) -> Result<String, DwellError> {
        let domain = filters::Filters::normalize(&site)?;
        let mut store = self.inner.store();
        let mut filters = store.site_filters()?;
        if filters.domains.contains(&domain) {
            return Ok(domain);
        }
        if filters.domains.len() >= 200 {
            return Err(DwellError::InvalidArgument(
                "At most 200 hidden sites.".into(),
            ));
        }
        filters.domains.push(domain.clone());
        filters.domains.sort();
        filters.set_at_ms = now_ms().max(filters.set_at_ms + 1);
        filters.set_by = store.device_id.clone();
        store.put_site_filters(&filters, std::slice::from_ref(&domain))?;
        drop(store);
        self.inner.finish_scrub();
        Ok(domain)
    }

    pub fn remove_site_filter(&self, domain: String) -> Result<(), DwellError> {
        let mut store = self.inner.store();
        let mut filters = store.site_filters()?;
        let before = filters.domains.len();
        filters.domains.retain(|d| d != &domain);
        if filters.domains.len() == before {
            return Ok(());
        }
        filters.set_at_ms = now_ms().max(filters.set_at_ms + 1);
        filters.set_by = store.device_id.clone();
        store.put_site_filters(&filters, &[])
    }

    /// A fresh random sync code for a new account.
    pub fn new_sync_code(&self) -> String {
        sync::new_code()
    }

    pub fn check_sync_code(&self, code: String) -> Result<String, DwellError> {
        sync::canonical_code(&code)
    }

    pub fn sync_config(&self) -> Result<Option<SyncConfig>, DwellError> {
        let (config, _) = self.inner.store().sync_config()?;
        Ok(config.map(|(server_url, sync_code)| SyncConfig {
            server_url,
            sync_code,
        }))
    }

    /// Validates the code and stores the config. `None` turns sync off. A sync
    /// already running for the old config stops without writing anything more.
    pub fn set_sync_config(&self, config: Option<SyncConfig>) -> Result<(), DwellError> {
        let config = match config {
            Some(c) => {
                let server_url = c
                    .server_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(sync::check_server_url)
                    .transpose()?;
                Some((server_url, sync::canonical_code(&c.sync_code)?))
            }
            None => None,
        };
        let mut store = self.inner.store();
        if store.sync_config()?.0 == config {
            return Ok(());
        }
        store.set_sync_config(config.as_ref().map(|(s, c)| (s.as_deref(), c.as_str())))?;
        drop(store);
        let mut peers = self.peers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(host) = peers.host
            && let Err(error) = peers.start(&self.inner, host)
        {
            eprintln!("Dwell: peer startup: {error}");
        }
        Ok(())
    }

    /// Changes this device's relay without restarting LAN sync or forgetting peers.
    pub fn set_relay_url(&self, server_url: Option<String>) -> Result<(), DwellError> {
        let server_url = server_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(sync::check_server_url)
            .transpose()?;
        // A relay already in flight must finish before its cursors are reset.
        let _running = self.syncing.lock().unwrap_or_else(|p| p.into_inner());
        self.inner.store().set_relay_url(server_url.as_deref())
    }

    /// A call made while another is running waits for it, then runs.
    pub fn sync_now(&self) -> Result<SyncReport, DwellError> {
        let _running = self.syncing.lock().unwrap_or_else(|p| p.into_inner());
        let result = (|| {
            let (config, generation) = self.inner.store().sync_config()?;
            let (relay_url, code) = config.ok_or(DwellError::SyncNotConfigured)?;
            let mut report = SyncReport {
                peers: 0,
                peer_errors: vec![],
                relay_error: None,
                pushed_spans: 0,
                pulled_spans: 0,
                skipped_batches: 0,
                finished_at_ms: 0,
            };
            let running = self
                .peers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .running
                .clone();
            let peers = match running {
                Some(peers) => Some(peers),
                None => {
                    match p2p::Peers::browse_only(Arc::downgrade(&self.inner), &code, generation) {
                        Ok(peers) => {
                            std::thread::sleep(std::time::Duration::from_secs(3));
                            Some(peers)
                        }
                        Err(error) => {
                            report.peer_errors.push(error.to_string());
                            None
                        }
                    }
                }
            };
            if self.inner.store().meta_i64(store::meta::SYNC_GENERATION)? != generation {
                report.finished_at_ms = now_ms();
                return Ok(report);
            }
            if let Some(peers) = peers {
                peers.sync(&self.inner, &mut report);
            }
            if let Some(url) = relay_url {
                if self.inner.store().meta_i64(store::meta::SYNC_GENERATION)? != generation {
                    report.finished_at_ms = now_ms();
                    return Ok(report);
                }
                // Learn relay filters before forwarding any activity to it.
                let result = (|| {
                    let url = sync::check_server_url(&url)?;
                    let client = sync::Client::new(&url, sync::Keys::derive(&code)?);
                    let (pulled, skipped) = self.pull(&client, generation)?;
                    report.pulled_spans += pulled;
                    report.skipped_batches = skipped;
                    report.pushed_spans += self.push(&client, generation)?;
                    Ok::<(), DwellError>(())
                })();
                report.relay_error = result.err();
            }
            report.finished_at_ms = now_ms();
            Ok(report)
        })();
        self.inner.finish_scrub();
        result
    }

    /// Starts continuous LAN discovery, and optionally accepts peer connections.
    pub fn start_peers(&self, host: bool) -> Result<(), DwellError> {
        self.peers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .start(&self.inner, host)
    }

    /// Stops discovery, closes the listener and interrupts its active sessions.
    pub fn stop_peers(&self) {
        self.peers.lock().unwrap_or_else(|p| p.into_inner()).stop();
    }

    pub fn nearby_devices(&self) -> Result<Vec<PeerInfo>, DwellError> {
        let mut devices = self.inner.store().peers()?;
        if let Some(peers) = self
            .peers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .running
            .as_ref()
        {
            peers.nearby(&mut devices);
        }
        Ok(devices)
    }

    /// Serves `POST /v1/web` and `/v1/health` on 127.0.0.1:`port` for the browser extension, on a
    /// background thread. Only requests with a local `Host` and an extension `Origin` are served.
    /// Desktop only. Calling it twice is a no-op.
    pub fn start_web_listener(&self, port: u16) -> Result<(), DwellError> {
        let mut started = self
            .listener_started
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !*started {
            listener::spawn(self.inner.clone(), port)?;
            *started = true;
        }
        Ok(())
    }
}

impl Drop for Dwell {
    fn drop(&mut self) {
        self.peers
            .get_mut()
            .unwrap_or_else(|p| p.into_inner())
            .stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_code_validation_returns_the_canonical_code_without_joining() {
        let dwell = Dwell::open(":memory:".into(), "Desktop".into(), Platform::Linux).unwrap();
        let code = "0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3M-QC3F";
        assert_eq!(
            dwell
                .check_sync_code(code.to_lowercase().replace('-', " "))
                .unwrap(),
            code
        );
        assert_eq!(
            dwell.check_sync_code("WIFI:T:WPA;S:Network;P:password;;".into()),
            Err(DwellError::InvalidSyncCode)
        );
        assert_eq!(dwell.sync_config().unwrap(), None);
        assert_eq!(
            dwell.set_relay_url(None),
            Err(DwellError::SyncNotConfigured)
        );
    }

    #[test]
    fn an_offline_device_pulls_filters_before_its_first_upload() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr().to_ip().unwrap());
        let served = std::thread::spawn(move || {
            let mut batches = Vec::new();
            let mut uploaded = Vec::new();
            for mut request in server.incoming_requests().take(4) {
                let response = if *request.method() == tiny_http::Method::Post {
                    let mut body = String::new();
                    request.as_reader().read_to_string(&mut body).unwrap();
                    let envelope: serde_json::Value = serde_json::from_str(&body).unwrap();
                    uploaded.push(envelope.clone());
                    let mut item = envelope;
                    item["cursor"] = uploaded.len().into();
                    batches.push(item);
                    serde_json::json!({ "cursor": uploaded.len() })
                } else {
                    serde_json::json!({ "batches": batches, "more": false, "head": batches.len() })
                };
                request
                    .respond(tiny_http::Response::from_string(response.to_string()))
                    .unwrap();
            }
            uploaded
        });
        let a = Dwell::open(":memory:".into(), "A".into(), Platform::Linux).unwrap();
        let b = Dwell::open(":memory:".into(), "B".into(), Platform::Linux).unwrap();
        let code = a.new_sync_code();
        for device in [&a, &b] {
            device
                .set_sync_config(Some(SyncConfig {
                    server_url: Some(url.clone()),
                    sync_code: code.clone(),
                }))
                .unwrap();
        }
        b.record_interval(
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
        a.add_site_filter("example.com".into()).unwrap();
        a.sync_now().unwrap();
        assert_eq!(b.sync_now().unwrap().pushed_spans, 1);
        let keys = sync::Keys::derive(&code).unwrap();
        let batches = served.join().unwrap();
        let mut own = 0;
        for envelope in batches {
            let envelope: sync::Envelope = serde_json::from_value(envelope).unwrap();
            if envelope.device_id == b.device().id {
                own += 1;
                let batch = keys.open(&envelope).unwrap();
                assert!(
                    !serde_json::to_string(&batch)
                        .unwrap()
                        .contains("mail.example.com")
                );
                assert_eq!(batch.spans[0].domain, None);
            }
        }
        assert_eq!(own, 1);
    }

    /// A sync that read its config, then paused while the user switched
    /// accounts and kept working. Its server is unreachable, so any upload
    /// attempt with the old credentials shows up as an error.
    #[test]
    fn a_paused_sync_never_pushes_after_an_account_switch() {
        let dir = tempfile::tempdir().unwrap();
        let m = Dwell::open(
            dir.path().join("m.db").to_string_lossy().into_owned(),
            "box".into(),
            Platform::Linux,
        )
        .unwrap();
        let config = |sync_code| {
            Some(SyncConfig {
                server_url: Some("http://127.0.0.1:1".into()),
                sync_code,
            })
        };
        m.set_sync_config(config(m.new_sync_code())).unwrap();
        let (old_client, old_generation) = m.sync_client().unwrap();

        m.set_sync_config(config(m.new_sync_code())).unwrap();
        let activity = Activity {
            app_id: "slack".into(),
            app_name: "Slack".into(),
            web: None,
        };
        m.record_interval(0, 10_000, activity).unwrap();
        assert_eq!(m.push(&old_client, old_generation).unwrap(), 0);
    }

    /// A config stored before the https rule, written straight into the
    /// database as an older build would have.
    fn seeded(server_url: &str) -> (tempfile::TempDir, Arc<Dwell>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db").to_string_lossy().into_owned();
        let m = Dwell::open(path, "box".into(), Platform::Linux).unwrap();
        let code = m.new_sync_code();
        {
            let store = m.inner.store();
            store
                .set_meta(store::meta::SYNC_SERVER, Some(server_url))
                .unwrap();
            store.set_meta(store::meta::SYNC_CODE, Some(&code)).unwrap();
        }
        (dir, m)
    }

    fn filters(set_at_ms: i64) -> filters::Filters {
        filters::Filters {
            domains: vec!["example.com".into()],
            set_at_ms,
            set_by: "remote".into(),
        }
    }

    fn remote_batch(rev: i64, filters: Option<filters::Filters>) -> sync::Batch {
        sync::Batch {
            device: sync::WireDevice {
                id: "remote".into(),
                name: "Remote".into(),
                platform: Platform::Linux,
            },
            spans: vec![Span {
                device_id: "remote".into(),
                id: format!("span-{rev}"),
                start_ms: rev * 1000,
                end_ms: rev * 1000 + 500,
                app_id: "chrome".into(),
                app_name: "Chrome".into(),
                domain: Some("mail.example.com".into()),
                rev,
            }],
            filters,
            sender: None,
        }
    }

    /// One pull page holding `batches` at cursors `after + 1`, `after + 2`, ...
    fn page(
        keys: &sync::Keys,
        after: i64,
        batches: &[sync::Batch],
        more: bool,
    ) -> serde_json::Value {
        let items: Vec<_> = batches
            .iter()
            .zip(after + 1..)
            .map(|(batch, cursor)| {
                let mut item = serde_json::to_value(keys.seal(&batch.device.id, batch)).unwrap();
                item["cursor"] = cursor.into();
                item
            })
            .collect();
        let head = after + if more { 1000 } else { items.len() as i64 };
        serde_json::json!({ "batches": items, "more": more, "head": head })
    }

    /// A file-backed device with sync set to a fake relay, and one span of its
    /// own on mail.example.com.
    fn browsing_device() -> (tempfile::TempDir, Arc<Dwell>, tiny_http::Server, sync::Keys) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db").to_string_lossy().into_owned();
        let m = Dwell::open(path, "box".into(), Platform::Linux).unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let code = m.new_sync_code();
        m.set_sync_config(Some(SyncConfig {
            server_url: Some(format!("http://{}", server.server_addr().to_ip().unwrap())),
            sync_code: code.clone(),
        }))
        .unwrap();
        m.record_interval(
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
        (dir, m, server, sync::Keys::derive(&code).unwrap())
    }

    fn respond(request: tiny_http::Request, body: &serde_json::Value) {
        request
            .respond(tiny_http::Response::from_string(body.to_string()))
            .unwrap();
    }

    fn meta(m: &Dwell, key: &str) -> Option<String> {
        m.inner.store().meta(key).unwrap()
    }

    fn holds_hidden_site(m: &Dwell, dir: &tempfile::TempDir) -> bool {
        let wal = std::fs::read(dir.path().join("m.db-wal")).unwrap_or_default();
        m.recent_spans(10)
            .unwrap()
            .iter()
            .any(|s| s.domain.is_some())
            || wal
                .windows(b"mail.example.com".len())
                .any(|w| w == b"mail.example.com")
    }

    #[test]
    fn a_pulled_batch_with_newer_filters_hides_sites_and_runs_maintenance() {
        let (dir, m, server, keys) = browsing_device();
        assert!(holds_hidden_site(&m, &dir));
        let served = std::thread::spawn(move || {
            let request = server.recv().unwrap();
            respond(
                request,
                &page(&keys, 0, &[remote_batch(1, Some(filters(5)))], false),
            );
        });
        let (client, generation) = m.sync_client().unwrap();
        assert_eq!(m.pull(&client, generation).unwrap(), (1, 0));
        served.join().unwrap();
        assert_eq!(m.site_filters().unwrap(), ["example.com"]);
        assert_eq!(
            meta(&m, store::meta::FILTERS_VACUUMED).as_deref(),
            Some("1")
        );
        assert_eq!(meta(&m, store::meta::FILTERS_CHECKPOINT_PENDING), None);
        assert!(!holds_hidden_site(&m, &dir));
    }

    /// The connection fails on the second page, after the first adopted the
    /// filters. Maintenance already ran, and the next sync carries on from
    /// the stored cursor and uploads no hidden site.
    #[test]
    fn a_pull_cut_off_after_adopting_filters_already_ran_maintenance() {
        let (dir, m, server, keys) = browsing_device();
        let first = page(&keys, 0, &[remote_batch(1, Some(filters(5)))], true);
        let rest = page(&keys, 1, &[remote_batch(2, Some(filters(5)))], false);
        let served = std::thread::spawn(move || {
            respond(server.recv().unwrap(), &first);
            let cut = server.recv().unwrap();
            assert!(
                cut.url()
                    .ends_with(&format!("after=1&limit={}", sync::PULL_PAGE))
            );
            cut.respond(tiny_http::Response::empty(503)).unwrap();
            server
        });
        let (client, generation) = m.sync_client().unwrap();
        assert!(m.pull(&client, generation).is_err());
        let server = served.join().unwrap();
        assert_eq!(m.site_filters().unwrap(), ["example.com"]);
        assert_eq!(
            meta(&m, store::meta::FILTERS_VACUUMED).as_deref(),
            Some("1")
        );
        assert_eq!(meta(&m, store::meta::FILTERS_CHECKPOINT_PENDING), None);
        assert!(!holds_hidden_site(&m, &dir));

        let server = Arc::new(server);
        let served = std::thread::spawn({
            let server = server.clone();
            move || {
                let request = server.recv().unwrap();
                assert!(request.url().contains("after=1&"));
                respond(request, &rest);
                let mut uploads = Vec::new();
                for mut request in server.incoming_requests() {
                    let mut body = String::new();
                    request.as_reader().read_to_string(&mut body).unwrap();
                    uploads.push(body);
                    respond(request, &serde_json::json!({ "cursor": 2 + uploads.len() }));
                }
                uploads
            }
        });
        let report = m.sync_now().unwrap();
        server.unblock();
        assert_eq!((report.relay_error, report.pulled_spans), (None, 1));
        let uploads = served.join().unwrap();
        assert!(!uploads.is_empty());
        for upload in uploads {
            let batch = keys.open(&serde_json::from_str(&upload).unwrap()).unwrap();
            assert!(
                !serde_json::to_string(&batch)
                    .unwrap()
                    .contains("mail.example.com")
            );
        }
        assert!(!holds_hidden_site(&m, &dir));
    }

    /// Once filters are set every batch carries them. Batches with the same
    /// or older filters skip maintenance: a pending checkpoint marked by hand
    /// stays pending through the pull.
    #[test]
    fn batches_with_known_filters_run_no_maintenance() {
        let (_dir, m, server, keys) = browsing_device();
        let known = page(&keys, 0, &[remote_batch(1, Some(filters(5)))], false);
        let repeats = page(
            &keys,
            1,
            &[
                remote_batch(2, Some(filters(5))),
                remote_batch(3, Some(filters(4))),
                remote_batch(4, None),
            ],
            false,
        );
        let served = std::thread::spawn(move || {
            respond(server.recv().unwrap(), &known);
            respond(server.recv().unwrap(), &repeats);
        });
        let (client, generation) = m.sync_client().unwrap();
        assert_eq!(m.pull(&client, generation).unwrap(), (1, 0));
        assert_eq!(meta(&m, store::meta::FILTERS_CHECKPOINT_PENDING), None);
        m.inner
            .store()
            .set_meta(store::meta::FILTERS_CHECKPOINT_PENDING, Some("1"))
            .unwrap();
        assert_eq!(m.pull(&client, generation).unwrap(), (3, 0));
        served.join().unwrap();
        assert_eq!(
            meta(&m, store::meta::FILTERS_CHECKPOINT_PENDING).as_deref(),
            Some("1")
        );
        assert!(
            m.recent_spans(10)
                .unwrap()
                .iter()
                .all(|s| s.domain.is_none())
        );
    }

    #[test]
    fn a_stored_server_url_is_checked_every_time_sync_runs() {
        for refused in [
            "http://nas.local:8787",
            "http://sync.example.com",
            "ftp://x",
        ] {
            let (_dir, m) = seeded(refused);
            assert!(
                matches!(m.sync_client(), Err(DwellError::InvalidArgument(_))),
                "{refused}"
            );
            assert!(matches!(
                m.sync_now().unwrap().relay_error,
                Some(DwellError::InvalidArgument(_))
            ));
        }
        for (stored, dialed) in [
            ("http://localhost:8787", "http://127.0.0.1:8787"),
            ("http://LOCALHOST.:8787/", "http://127.0.0.1:8787"),
            ("http://10.0.0.1.:8787", "http://10.0.0.1:8787"),
        ] {
            let (_dir, m) = seeded(stored);
            let (client, _) = m.sync_client().unwrap();
            assert_eq!(client.base(), dialed);
        }
    }
}
