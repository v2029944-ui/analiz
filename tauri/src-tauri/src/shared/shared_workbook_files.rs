//! An Excel import can publish hundreds of small immutable objects. Keep the
//! publication lock, SQLite transaction and pointer change on the caller.
//! Workers only run Store::put on disjoint object names. A phase must finish
//! successfully (including read-back) before its caller can use the result.
use super::{check, err, hash, Counts, Hash, Result, Store};
use std::sync::mpsc::sync_channel;
use std::thread;

// One outstanding write and at most one queued object per lane. Each object
// is bounded by LIMIT. No threads or pending work survive the current phase.
const LANES: usize = 8;
// Small edits cannot fill even two rounds of the bounded queues.
pub(super) const MIN_CHUNKS: usize = LANES * 2;

impl Counts {
    fn add_file_io(&mut self, other: Counts) {
        self.data_written += other.data_written;
        self.data_read += other.data_read;
        self.data_files_written += other.data_files_written;
        self.data_files_read += other.data_files_read;
        self.meta_written += other.meta_written;
        self.meta_read += other.meta_read;
        self.service_files_written += other.service_files_written;
        self.service_files_read += other.service_files_read;
        #[cfg(test)]
        if let (Some(target), Some(log)) = (&mut self.payload_log, other.payload_log) {
            target.extend(log);
        }
    }
}

impl Store {
    pub(super) fn put_objects<T>(
        &self,
        role: u8,
        parallel: bool,
        produce: impl FnOnce(&mut dyn FnMut(Vec<u8>) -> Result<Hash>) -> Result<T>,
    ) -> Result<T> {
        check(
            matches!(role, b'N' | b'P'),
            "not an immutable data or tree object",
        )?;
        if !parallel || self.preview.get() {
            return produce(&mut |bytes| self.put(role, &bytes));
        }
        thread::scope(|scope| {
            let mut senders = Vec::with_capacity(LANES);
            let mut workers = Vec::with_capacity(LANES);
            for _ in 0..LANES {
                // Store is not Sync. Each lane owns its file counters. No
                // connection, transaction, progress callback or journal crosses
                // a thread boundary.
                let writer = Store::new(&self.folder, self.identity)?;
                check(writer.folder == self.folder, "redirected store")?;
                #[cfg(test)]
                if self.counters.borrow().payload_log.is_some() {
                    writer.counters.borrow_mut().payload_log = Some(Vec::new());
                }
                let (sender, receiver) = sync_channel::<Vec<u8>>(1);
                let worker = thread::Builder::new().spawn_scoped(scope, move || {
                    let result = receiver.into_iter().try_for_each(|bytes| {
                        writer.put(role, &bytes).map(|_| ())
                    });
                    (result, writer.counters.into_inner())
                });
                // No work has been submitted yet. Fewer available threads just
                // mean fewer lanes, including a plain serial fallback.
                let Ok(worker) = worker else { break };
                senders.push(sender);
                workers.push(worker);
            }

            let mut lanes = senders.iter().cycle();
            let produced = produce(&mut |bytes| {
                let Some(lane) = lanes.next() else {
                    return self.put(role, &bytes);
                };
                check(bytes.len() <= super::LIMIT, "object too big")?;
                let id = hash(&bytes);
                lane.send(bytes).map_err(err)?;
                Ok(id)
            });
            drop(senders);
            // Join even if the producer or another worker failed. Never retry
            // writes or advance the root on a partial batch.
            let mut result = Ok(());
            for worker in workers {
                let status = match worker.join() {
                    Ok((status, counts)) => {
                        self.counters.borrow_mut().add_file_io(counts);
                        status
                    }
                    Err(_) => Err("Ошибка записи фрагмента общей базы.".into()),
                };
                result = result.and(status);
            }
            result.and(produced)
        })
    }
}
