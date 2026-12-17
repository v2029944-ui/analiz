//! A bounded SQLite session for analytics, reports and management reads.
use super::{err, AnalysisReadError, Storage};
use rusqlite::{Connection, OpenFlags, Transaction};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    fs,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, OnceLock, TryLockError, Weak,
    },
    time::{Duration, Instant},
};

const SESSION_PRAGMAS: &str = "PRAGMA synchronous=FULL; PRAGMA temp_store=FILE;
     PRAGMA main.cache_size=-32768; PRAGMA temp.cache_size=-32768;";

// Disk-backed SQLite pages retained between requests, per projection. The
// working set of a cold query can exceed this; its result is still returned.
const MAX_RETAINED_TEMP_BYTES: u64 = 64 * 1024 * 1024;
// Bound aggregate TEMP retention across personal, shared and pending local copies.
const MAX_PROCESS_RETAINED_TEMP_BYTES: u64 = 6 * MAX_RETAINED_TEMP_BYTES;
static PROCESS_RETAINED_TEMP_BYTES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Default)]
pub struct AnalysisReadControl(Arc<AtomicBool>);

impl AnalysisReadControl {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub(super) fn check(&self) -> Result<(), AnalysisReadError> {
        if self.is_cancelled() {
            return Err(AnalysisReadError::Cancelled);
        }
        Ok(())
    }

    pub(super) fn wait_for_lock<T>(
        &self,
        acquire: impl Fn() -> std::sync::TryLockResult<T>,
    ) -> Result<T, AnalysisReadError> {
        loop {
            self.check()?;
            match acquire() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(error)) => return Err(err(error).into()),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    pub(super) fn install(&self, connection: &mut Connection) -> rusqlite::Result<()> {
        let control = self.clone();
        connection.progress_handler(1_000, Some(move || control.is_cancelled()))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisCacheDiagnostics {
    pub process_retained_temp_bytes: u64,
    pub process_retained_temp_limit_bytes: u64,
    pub snapshot: AnalysisCacheStats,
    pub catalog: AnalysisCacheStats,
    pub retained_temp_limit_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisCacheStats {
    hits: u64,
    misses: u64,
    evictions: u64,
    budget_rejections: u64,
    retained_temp_bytes: u64,
    queued_reads: u64,
    queued_micros: u64,
}

#[derive(Default)]
pub(super) struct CacheMetrics {
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
    budget_rejections: AtomicU64,
    retained_temp_bytes: AtomicU64,
    queued_reads: AtomicU64,
    queued_micros: AtomicU64,
}

impl CacheMetrics {
    fn read(&self) -> AnalysisCacheStats {
        AnalysisCacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            budget_rejections: self.budget_rejections.load(Ordering::Relaxed),
            retained_temp_bytes: self.retained_temp_bytes.load(Ordering::Relaxed),
            queued_reads: self.queued_reads.load(Ordering::Relaxed),
            queued_micros: self.queued_micros.load(Ordering::Relaxed),
        }
    }

    pub(super) fn record_hit(&self) {
        self.hits.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record_miss(&self) {
        self.misses.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record_budget_rejection(&self) {
        self.budget_rejections.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn finish_preparation(
        &self,
        tx: Transaction<'_>,
    ) -> Result<bool, AnalysisReadError> {
        // The SQLite slot guarantees exclusive updates to this projection.
        let previous = self.retained_temp_bytes.load(Ordering::Relaxed);
        let bytes = retained_temp_bytes(&tx)?;
        let extra = bytes.saturating_sub(previous);
        if bytes > MAX_RETAINED_TEMP_BYTES
            || !reserve_retained_bytes(&PROCESS_RETAINED_TEMP_BYTES, extra)
        {
            tx.rollback()?;
            self.record_budget_rejection();
            return Ok(false);
        }
        if let Err(error) = tx.commit() {
            PROCESS_RETAINED_TEMP_BYTES.fetch_sub(extra, Ordering::Relaxed);
            return Err(error.into());
        }
        PROCESS_RETAINED_TEMP_BYTES.fetch_sub(previous.saturating_sub(bytes), Ordering::Relaxed);
        self.retained_temp_bytes.store(bytes, Ordering::Relaxed);
        if previous != 0 {
            self.evictions.fetch_add(1, Ordering::Relaxed);
        }
        Ok(true)
    }

    fn discard(&self) {
        let bytes = self.retained_temp_bytes.swap(0, Ordering::Relaxed);
        PROCESS_RETAINED_TEMP_BYTES.fetch_sub(bytes, Ordering::Relaxed);
        if bytes != 0 {
            self.evictions.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn begin_wait(&self) -> Instant {
        self.queued_reads.fetch_add(1, Ordering::Relaxed);
        Instant::now()
    }

    fn record_wait(&self, start: Instant) {
        self.queued_micros
            .fetch_add(start.elapsed().as_micros() as u64, Ordering::Relaxed);
    }

    fn lock<'a, T>(&self, slot: &'a Mutex<T>) -> Result<MutexGuard<'a, T>, String> {
        match slot.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(error)) => return Err(err(error)),
            Err(TryLockError::WouldBlock) => {}
        }
        let start = self.begin_wait();
        let result = slot.lock().map_err(err);
        self.record_wait(start);
        result
    }
}

impl Drop for CacheMetrics {
    fn drop(&mut self) {
        self.discard();
    }
}

#[allow(deprecated)] // fetch_update supports the minimum Rust version.
fn reserve_retained_bytes(reserved: &AtomicU64, extra: u64) -> bool {
    reserved
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            let next = used + extra;
            (next <= MAX_PROCESS_RETAINED_TEMP_BYTES).then_some(next)
        })
        .is_ok()
}

fn retained_temp_bytes(connection: &Connection) -> Result<u64, String> {
    let pages: u64 = connection
        .pragma_query_value(Some("temp"), "page_count", |row| row.get(0))
        .map_err(err)?;
    let page_size: u64 = connection
        .pragma_query_value(Some("temp"), "page_size", |row| row.get(0))
        .map_err(err)?;
    Ok(pages * page_size)
}

pub(super) struct NameCatalog {
    pub(super) connection: Connection,
    pub(super) stamp: Option<CatalogStamp>,
}

pub(super) struct CatalogStamp {
    pub(super) revision: i64,
    pub(super) data_version: i64,
    pub(super) has_omitted_names: bool,
}

#[derive(Default)]
struct SnapshotSlot {
    connection: Mutex<Option<Connection>>,
    metrics: CacheMetrics,
}

#[derive(Default)]
pub(super) struct LocalConnections {
    analysis: Mutex<Option<Connection>>,
    report_readiness: Mutex<ReportReadiness>,
    snapshots: [SnapshotSlot; 2],
    migrated: Mutex<bool>,
    filter_writer: Mutex<()>,
    name_catalog: Mutex<Option<NameCatalog>>,
    catalog_metrics: CacheMetrics,
}

#[derive(Default)]
struct ReportReadiness {
    stamp: Option<(i64, i64)>,
    ready_types: HashSet<Option<String>>,
}

impl LocalConnections {
    fn reset_report_readiness(&self) -> Result<(), String> {
        // PRAGMA data_version is only comparable on the same connection.
        *self.report_readiness.lock().map_err(err)? = ReportReadiness::default();
        Ok(())
    }

    pub(super) fn check_report_readiness(
        &self,
        revision: i64,
        data_version: i64,
        report_type: Option<&str>,
        check: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut state = self.report_readiness.lock().map_err(err)?;
        let stamp = Some((revision, data_version));
        if state.stamp != stamp {
            state.stamp = stamp;
            state.ready_types.clear();
        }
        if !state
            .ready_types
            .iter()
            .any(|ready| ready.is_none() || ready.as_deref() == report_type)
        {
            check()?;
            state.ready_types.insert(report_type.map(str::to_owned));
        }
        Ok(())
    }

    pub(super) fn migrate_once(
        &self,
        migrate: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut migrated = self.migrated.lock().map_err(err)?;
        if !*migrated {
            migrate()?;
            *migrated = true;
        }
        Ok(())
    }

    pub(super) fn lock_filter_writer(&self) -> Result<MutexGuard<'_, ()>, String> {
        self.filter_writer.lock().map_err(err)
    }

    #[cfg(test)]
    pub(super) fn try_lock_filter_writer(&self) -> std::sync::TryLockResult<MutexGuard<'_, ()>> {
        self.filter_writer.try_lock()
    }

    pub(super) fn lock_name_catalog(&self) -> Result<MutexGuard<'_, Option<NameCatalog>>, String> {
        self.catalog_metrics.lock(&self.name_catalog)
    }

    pub(super) fn record_catalog_hit(&self) {
        self.catalog_metrics.record_hit();
    }

    pub(super) fn record_catalog_miss(&self) {
        self.catalog_metrics.record_miss();
    }

    pub(super) fn finish_catalog_preparation(
        &self,
        tx: Transaction<'_>,
    ) -> Result<bool, AnalysisReadError> {
        self.catalog_metrics.finish_preparation(tx)
    }

    fn catalog_stats(&self) -> AnalysisCacheStats {
        self.catalog_metrics.read()
    }

    fn ordinary_slot(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<MutexGuard<'_, Option<Connection>>, String> {
        match control {
            Some(control) => control
                .wait_for_lock(|| self.analysis.try_lock())
                .map_err(Into::into),
            None => self.analysis.lock().map_err(err),
        }
    }

    fn snapshot_stats(&self) -> AnalysisCacheStats {
        let [first, second] = self.snapshots.each_ref().map(|slot| slot.metrics.read());
        AnalysisCacheStats {
            hits: first.hits + second.hits,
            misses: first.misses + second.misses,
            evictions: first.evictions + second.evictions,
            budget_rejections: first.budget_rejections + second.budget_rejections,
            retained_temp_bytes: first.retained_temp_bytes + second.retained_temp_bytes,
            queued_reads: first.queued_reads + second.queued_reads,
            queued_micros: first.queued_micros + second.queued_micros,
        }
    }

    fn snapshot_slot(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<(MutexGuard<'_, Option<Connection>>, &CacheMetrics), AnalysisReadError> {
        let mut queued_at = None;
        let result = 'queue: loop {
            if let Some(control) = control {
                if let Err(error) = control.check() {
                    break Err(error);
                }
            }
            // Prefer the first reader when idle to preserve sequential reuse.
            for slot in &self.snapshots {
                match slot.connection.try_lock() {
                    Ok(guard) => break 'queue Ok((guard, &slot.metrics)),
                    Err(TryLockError::Poisoned(error)) => break 'queue Err(err(error).into()),
                    Err(TryLockError::WouldBlock) => {}
                }
            }
            if queued_at.is_none() {
                queued_at = Some(self.snapshots[0].metrics.begin_wait());
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if let Some(start) = queued_at {
            self.snapshots[0].metrics.record_wait(start);
        }
        result
    }
}

static DATABASES: OnceLock<Mutex<HashMap<PathBuf, Weak<LocalConnections>>>> = OnceLock::new();

pub(super) fn for_database(root: &Path) -> Result<Arc<LocalConnections>, String> {
    let path = fs::canonicalize(root).map_err(err)?;
    let mut databases = DATABASES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map_err(err)?;
    databases.retain(|_, state| state.strong_count() != 0);
    if let Some(state) = databases.get(&path).and_then(Weak::upgrade) {
        return Ok(state);
    }
    let state = Arc::new(LocalConnections::default());
    databases.insert(path, Arc::downgrade(&state));
    Ok(state)
}

pub(super) struct AnalysisConnection<'a> {
    slot: MutexGuard<'a, Option<Connection>>,
    snapshot_metrics: Option<&'a CacheMetrics>,
}

impl Storage {
    pub fn analysis_cache_diagnostics(&self) -> AnalysisCacheDiagnostics {
        AnalysisCacheDiagnostics {
            process_retained_temp_bytes: PROCESS_RETAINED_TEMP_BYTES.load(Ordering::Relaxed),
            process_retained_temp_limit_bytes: MAX_PROCESS_RETAINED_TEMP_BYTES,
            snapshot: self.local_connections.snapshot_stats(),
            catalog: self.local_connections.catalog_stats(),
            retained_temp_limit_bytes: MAX_RETAINED_TEMP_BYTES,
        }
    }

    pub(super) fn connect_analysis(&self) -> Result<AnalysisConnection<'_>, String> {
        self.connect_analysis_with(None, || self.connect())
    }

    pub(super) fn connect_analysis_with(
        &self,
        control: Option<&AnalysisReadControl>,
        open: impl FnOnce() -> Result<Connection, String>,
    ) -> Result<AnalysisConnection<'_>, String> {
        let slot = self.local_connections.ordinary_slot(control)?;
        self.analysis_session(slot, None, control, || {
            // Preserve each caller's initialization rules before converting
            // the long-lived connection into a read-only SQLite handle.
            drop(open()?);
            let reader = self.open_analysis_reader()?;
            self.local_connections.reset_report_readiness()?;
            Ok(reader)
        })
        .map_err(Into::into)
    }

    pub(super) fn connect_analysis_snapshot(
        &self,
        control: Option<&AnalysisReadControl>,
    ) -> Result<AnalysisConnection<'_>, AnalysisReadError> {
        let (slot, metrics) = self.local_connections.snapshot_slot(control)?;
        self.analysis_session(slot, Some(metrics), control, || self.open_analysis_reader())
    }

    fn open_analysis_reader(&self) -> Result<Connection, AnalysisReadError> {
        let connection =
            Connection::open_with_flags(self.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        self.check_schema_version(&connection)?;
        Ok(connection)
    }

    fn analysis_session<'a>(
        &self,
        mut slot: MutexGuard<'a, Option<Connection>>,
        snapshot_metrics: Option<&'a CacheMetrics>,
        control: Option<&AnalysisReadControl>,
        open: impl FnOnce() -> Result<Connection, AnalysisReadError>,
    ) -> Result<AnalysisConnection<'a>, AnalysisReadError> {
        if slot.is_none() {
            let connection = open()?;
            connection.execute_batch(SESSION_PRAGMAS)?;
            *slot = Some(connection);
        }
        let mut lease = AnalysisConnection {
            slot,
            snapshot_metrics,
        };
        if let Some(control) = control {
            control.check()?;
            control
                .install(&mut lease)
                .map_err(AnalysisReadError::from)?;
        }
        Ok(lease)
    }
}

impl<'a> AnalysisConnection<'a> {
    pub(super) fn metrics(&self) -> &'a CacheMetrics {
        self.snapshot_metrics
            .expect("snapshot connection has metrics")
    }
}

impl Deref for AnalysisConnection<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.slot.as_ref().expect("checked-out analysis connection")
    }
}

impl DerefMut for AnalysisConnection<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        self.slot.as_mut().expect("checked-out analysis connection")
    }
}

impl Drop for AnalysisConnection<'_> {
    fn drop(&mut self) {
        let keep_snapshot = self.snapshot_metrics.is_some();
        if reset(self, keep_snapshot).is_err() {
            self.slot.take();
            if let Some(metrics) = self.snapshot_metrics {
                metrics.discard();
            }
            eprintln!("Не удалось сбросить соединение SQLite. Оно будет открыто заново.");
        }
    }
}

fn reset(connection: &mut Connection, keep_snapshot: bool) -> rusqlite::Result<()> {
    connection.progress_handler(0, None::<fn() -> bool>)?;
    if !connection.is_autocommit() {
        connection.execute_batch("ROLLBACK")?;
    }
    let attached: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_database_list WHERE name NOT IN ('main','temp'))",
        [],
        |row| row.get(0),
    )?;
    if attached {
        return Err(rusqlite::Error::InvalidQuery);
    }
    connection.busy_timeout(Duration::from_secs(5))?;
    // Changing temp_store invalidates the entire TEMP schema. No SQL runs
    // while MEMORY is selected, and the main database page cache stays warm.
    if keep_snapshot {
        // Selection sources belong to one lease, even when its prepared
        // aggregate tables remain cached by revision and filter fingerprint.
        connection.execute_batch(
            "DROP VIEW IF EXISTS temp.report_rows;
            DROP VIEW IF EXISTS temp.analysis_orgs;
            DROP VIEW IF EXISTS temp.analysis_reports;
            DROP VIEW IF EXISTS temp.reports;
            DROP VIEW IF EXISTS temp.an_daily_rows;
            DROP TABLE IF EXISTS temp.an_daily_source;
            DROP VIEW IF EXISTS temp.analysis_groups;
            DROP VIEW IF EXISTS temp.analysis_group_nodes;
            DROP VIEW IF EXISTS temp.analysis_group_ancestors;
            DROP VIEW IF EXISTS temp.an_excluded_works;
            DROP VIEW IF EXISTS temp.an_excluded_groups;
            DROP TABLE IF EXISTS temp.an_exclusion_keys;
            DROP TABLE IF EXISTS temp.analysis_filter_items;
            DROP TABLE IF EXISTS temp.analysis_filters;",
        )?;
    } else {
        connection.execute_batch("PRAGMA temp_store=MEMORY;")?;
    }
    connection.execute_batch(SESSION_PRAGMAS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_readiness_is_reused_only_for_a_checked_type_and_snapshot() {
        let connections = LocalConnections::default();
        connections
            .check_report_readiness(3, 1, Some("day"), || Ok(()))
            .unwrap();
        connections
            .check_report_readiness(3, 1, Some("day"), || {
                panic!("the same snapshot was already checked")
            })
            .unwrap();
        assert!(connections
            .check_report_readiness(3, 1, Some("week"), || Err(
                "unfinished weekly projection".into()
            ))
            .is_err());
        assert!(connections
            .check_report_readiness(3, 2, Some("day"), || Err(
                "an external write changed the projection".into()
            ))
            .is_err());
        connections
            .check_report_readiness(3, 2, None, || Ok(()))
            .unwrap();
        connections
            .check_report_readiness(3, 2, Some("week"), || {
                panic!("the whole snapshot was already checked")
            })
            .unwrap();
    }

    #[test]
    fn concurrent_projections_cannot_overbook_the_process_budget() {
        let reserved = AtomicU64::new(MAX_PROCESS_RETAINED_TEMP_BYTES - 1);
        let (first, second) = std::thread::scope(|threads| {
            let first = threads.spawn(|| reserve_retained_bytes(&reserved, 1));
            let second = threads.spawn(|| reserve_retained_bytes(&reserved, 1));
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(first, second);
        assert_eq!(
            reserved.load(Ordering::Relaxed),
            MAX_PROCESS_RETAINED_TEMP_BYTES
        );
    }

    #[test]
    fn oversized_preparation_rolls_back_without_evicting_retained_pages() {
        let metrics = CacheMetrics::default();
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch("PRAGMA temp_store=FILE;").unwrap();
        let tx = connection.transaction().unwrap();
        tx.execute_batch("CREATE TEMP TABLE saved(value); INSERT INTO saved VALUES(1);")
            .unwrap();
        assert!(metrics.finish_preparation(tx).unwrap());
        let before = metrics.read().retained_temp_bytes;

        let tx = connection.transaction().unwrap();
        tx.execute(
            "INSERT INTO saved VALUES(zeroblob(?1))",
            [MAX_RETAINED_TEMP_BYTES],
        )
        .unwrap();
        assert!(!metrics.finish_preparation(tx).unwrap());

        let rows: i64 = connection
            .query_row("SELECT COUNT(*) FROM saved", [], |row| row.get(0))
            .unwrap();
        let stats = metrics.read();
        assert_eq!(rows, 1);
        assert_eq!(stats.retained_temp_bytes, before);
        assert_eq!(stats.evictions, 0);
        assert_eq!(stats.budget_rejections, 1);
    }

    #[test]
    fn report_reads_warm_the_same_session_used_by_analytics() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage::new(root.path().to_owned()).unwrap();
        let revision = crate::storage::read_model::revision(&store.connect().unwrap()).unwrap();
        assert!(store
            .report_page(revision, &crate::storage::ReadFilter::default(), None, 10)
            .unwrap()
            .is_empty());
        assert_eq!(store.management_revision().unwrap(), revision);
        let connection = store
            .connect_analysis_with(None, || panic!("read connection was not retained"))
            .unwrap();
        assert_eq!(
            connection
                .pragma_query_value(Some("main"), "cache_size", |r| r.get::<_, i64>(0))
                .unwrap(),
            -32768
        );
    }

    #[test]
    fn analytics_reuses_a_session_for_the_same_database_and_resets_it_on_error() {
        let root = tempfile::tempdir().unwrap();
        let first = Storage::new(root.path().to_owned()).unwrap();
        let second = Storage::new(root.path().join(".")).unwrap();
        assert!(Arc::ptr_eq(
            &first.local_connections,
            &second.local_connections
        ));
        let changes = {
            let mut connection = first.connect_analysis().unwrap();
            connection.execute_batch("CREATE TEMP TABLE pending(k); CREATE TEMP VIEW summaries AS SELECT k FROM pending; BEGIN; INSERT INTO pending VALUES('live');").unwrap();
            // A cancellation from this request must never affect the next one.
            connection.progress_handler(1, Some(|| true)).unwrap();
            assert!(connection
                .query_row("SELECT 1", [], |row| row.get::<_, i64>(0))
                .is_err());
            connection.total_changes()
        };
        let connection = second.connect_analysis().unwrap();
        assert_eq!(connection.total_changes(), changes);
        assert!(connection.is_autocommit());
        assert!(connection
            .query_row("SELECT count(*) FROM temp.sqlite_schema", [], |row| row
                .get::<_, i64>(0))
            .is_ok_and(|objects| objects == 0));
        assert!(connection.is_readonly("main").unwrap());
        for schema in ["main", "temp"] {
            let kib: i64 = connection
                .pragma_query_value(Some(schema), "cache_size", |row| row.get(0))
                .unwrap();
            assert_eq!(kib, -32768);
        }
        assert_eq!(
            connection
                .pragma_query_value(None, "temp_store", |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
}
