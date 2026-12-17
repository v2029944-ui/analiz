//! Cancellation and commit share a single state machine for all import paths.
use super::{ensure_import_active, err, Arc, AtomicBool, Connection, Mutex, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum JobState {
    Open,
    Cancelled,
    Committed,
}
/// Share by reference/Arc with a worker. One job per apply attempt.
/// Cancellation and commit serialize on state; a successful commit always wins over late cancel.
pub struct ImportJob {
    state: Mutex<JobState>,
    cancelled: Arc<AtomicBool>,
    check_source: Option<Box<dyn Fn() -> Result<(), String> + Send + Sync>>,
}
impl Default for ImportJob {
    fn default() -> Self {
        Self::new()
    }
}
impl ImportJob {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(JobState::Open),
            cancelled: Arc::new(AtomicBool::new(false)),
            check_source: None,
        }
    }
    pub(super) fn for_checked_source(
        check_source: impl Fn() -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            check_source: Some(Box::new(check_source)),
            ..Self::new()
        }
    }
    pub fn cancellation(&self) -> &AtomicBool {
        self.cancelled.as_ref()
    }
    /// Check once before starting a phase and pass the same flag to its
    /// long-running operations, so a later cancellation still interrupts them.
    pub fn active_cancellation(&self) -> Result<&AtomicBool, String> {
        self.check()?;
        Ok(self.cancellation())
    }
    pub(super) fn with_sql_cancel<T>(
        &self,
        connection: &Connection,
        work: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        with_sql_cancel(connection, &self.cancelled, work)
    }
    pub(super) fn verify_source_before_commit(&self) -> Result<(), String> {
        match &self.check_source {
            Some(check) => check(),
            None => Ok(()),
        }
    }
    pub fn cancellation_handle(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }
    /// False means commit already succeeded; true means cancellation is accepted.
    pub fn cancel(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if *state == JobState::Committed {
            return false;
        }
        *state = JobState::Cancelled;
        self.cancelled.store(true, Ordering::Release);
        true
    }
    pub(super) fn commit(&self, tx: rusqlite::Transaction<'_>) -> Result<(), String> {
        let mut state = self.state.lock().map_err(err)?;
        match *state {
            JobState::Cancelled => return Err("Import cancelled before commit.".into()),
            JobState::Committed => return Err("Import job was already used.".into()),
            JobState::Open => {}
        }
        tx.commit().map_err(err)?;
        *state = JobState::Committed;
        Ok(())
    }
    pub(super) fn completed(&self) {
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = JobState::Committed;
    }
    pub(super) fn check(&self) -> Result<(), String> {
        ensure_import_active(&self.cancelled)
    }
}

/// An import may already hold a transaction. Interrupt its active SQL through
/// the connection handle while the cancellation monitor owns no SQLite state.
pub(super) fn with_sql_cancel<T>(
    conn: &Connection,
    cancel: &AtomicBool,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    struct Monitor(Arc<AtomicBool>);
    impl Drop for Monitor {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    ensure_import_active(cancel)?;
    std::thread::scope(|scope| {
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let interrupt = conn.get_interrupt_handle();
        scope.spawn(move || {
            while !finished.load(Ordering::Acquire) {
                if cancel.load(Ordering::Acquire) {
                    interrupt.interrupt();
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let _monitor = Monitor(done);
        work()
    })
}
