//! Private working SQLite and its verified transport payload, retained between launches.
use super::*;
use crate::storage::recovery::hash_sql_value;
use rusqlite::Connection;
use std::io::ErrorKind;

const MARKER: &str = "checkout.json";
const DIAGNOSTIC: &str = "checkout-diagnostic.txt";
const DIRECTORY_PREFIX: &str = "checkout-";
pub(super) const WIRE: &str = "snapshot.sqlite3";

pub(super) struct LocalDirectory {
    path: PathBuf,
    temporary: Option<TempDir>,
}

impl LocalDirectory {
    pub(super) fn new(parent: &Path) -> Result<Self, String> {
        let temporary = tempfile::Builder::new()
            .prefix(DIRECTORY_PREFIX)
            .tempdir_in(parent)
            .map_err(err)?;
        Ok(Self {
            path: temporary.path().to_owned(),
            temporary: Some(temporary),
        })
    }

    pub(super) fn persistent(path: PathBuf) -> Self {
        Self { path, temporary: None }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    folder: PathBuf,
    leaf: String,
    generation: u64,
    digest: Option<[u8; 32]>,
    #[serde(default)]
    content_digest: Option<[u8; 32]>,
}

fn content_digest(connection: &Connection) -> Result<[u8; 32], String> {
    let mut hash = Sha256::new();
    hash.update(b"shared-checkout-content-v1\0");
    for &(table, columns) in wire::TABLES {
        // Local configuration and derived indexes are not shared. Updating
        // the local configuration can also advance storage_revision.
        let suffix = match table {
            "reports" | "metric_report_docs" => "ORDER BY id",
            "kv" => "WHERE name='settings'",
            "report_source_diagnostic_links" => "ORDER BY report_id",
            "metric_report_values" => "ORDER BY report_id,row_no,metric",
            "import_receipts" => "ORDER BY operation_id",
            "import_generation" | "metric_catalog_revision" => "ORDER BY singleton",
            "storage_revision" => continue,
            _ => return Err("Не задана проверка содержимого таблицы общей базы.".into()),
        };
        hash.update(table.as_bytes());
        hash.update([0]);
        let mut statement = connection
            .prepare(&format!("SELECT {columns} FROM main.{table} {suffix}"))
            .map_err(err)?;
        let fields = statement.column_count();
        let mut rows = statement.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            hash.update([0xff]);
            for index in 0..fields {
                hash_sql_value(&mut hash, row.get_ref(index).map_err(err)?);
            }
        }
    }
    Ok(hash.finalize().into())
}

pub(super) struct SavedCheckout {
    record: Record,
    dir: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CacheIssue {
    MarkerUnreadable,
    MarkerInvalid,
    DirectoryInvalid,
    SqliteUnreadable,
    SqliteInvalid,
    ContentChanged,
    WireUnreadable,
}

impl CacheIssue {
    pub(super) fn report(self, parent: &Path) {
        let code = match self {
            Self::MarkerUnreadable => "marker-unreadable",
            Self::MarkerInvalid => "marker-invalid",
            Self::DirectoryInvalid => "directory-invalid",
            Self::SqliteUnreadable => "sqlite-unreadable",
            Self::SqliteInvalid => "sqlite-invalid",
            Self::ContentChanged => "content-changed",
            Self::WireUnreadable => "wire-unreadable",
        };
        // The Windows GUI may have no stderr. Keep the last fixed code in the
        // private cache without delaying or replacing recovery on write failure.
        let written = NamedTempFile::new_in(parent).and_then(|mut file| {
            writeln!(file, "{code}")?;
            file.persist(parent.join(DIAGNOSTIC))?;
            Ok(())
        });
        if written.is_err() {
            let _ = writeln!(std::io::stderr().lock(), "shared-cache: {code}");
        }
    }
}

impl SavedCheckout {
    pub(super) fn read(parent: &Path, folder: &Path) -> Result<Option<Self>, CacheIssue> {
        let marker = parent.join(MARKER);
        let file = match open_regular(&marker) {
            Ok(file) => file,
            Err(_)
                if fs::symlink_metadata(&marker)
                    .is_err_and(|e| e.kind() == ErrorKind::NotFound) =>
            {
                return Ok(None);
            }
            Err(_) => return Err(CacheIssue::MarkerUnreadable),
        };
        let mut bytes = Vec::new();
        file.take(64 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| CacheIssue::MarkerUnreadable)?;
        if bytes.len() > 64 * 1024 {
            return Err(CacheIssue::MarkerInvalid);
        }
        let record: Record =
            serde_json::from_slice(&bytes).map_err(|_| CacheIssue::MarkerInvalid)?;
        if record.folder != folder {
            return Ok(None);
        }
        let suffix = record
            .leaf
            .strip_prefix(DIRECTORY_PREFIX)
            .ok_or(CacheIssue::MarkerInvalid)?;
        if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(CacheIssue::MarkerInvalid);
        }
        let dir = parent.join(&record.leaf);
        if directory(&dir).map_err(|_| CacheIssue::DirectoryInvalid)? != dir {
            return Err(CacheIssue::DirectoryInvalid);
        }
        Ok(Some(Self { record, dir }))
    }

    pub(super) fn open_wire(&self) -> Result<Option<File>, CacheIssue> {
        if self.record.generation == 0 {
            return Ok(None);
        }
        open_regular(&self.dir.join(WIRE))
            .map(Some)
            .map_err(|_| CacheIssue::WireUnreadable)
    }

    fn verified_storage(
        &self,
        generation: u64,
        digest: Option<[u8; 32]>,
    ) -> Result<Option<Storage>, CacheIssue> {
        if self.record.generation != generation || self.record.digest != digest {
            return Ok(None);
        }
        let Some(expected_content) = self.record.content_digest else {
            return Ok(None);
        };
        let unreadable = |_| CacheIssue::SqliteUnreadable;
        let storage = Storage::new(self.dir.clone()).map_err(unreadable)?;
        let mut file = open_regular(&storage.db_path()).map_err(unreadable)?;
        let mut header = [0; 16];
        file.read_exact(&mut header)
            .map_err(|_| CacheIssue::SqliteInvalid)?;
        if &header != b"SQLite format 3\0" {
            return Err(CacheIssue::SqliteInvalid);
        }
        drop(file);
        for sidecar in [
            "reports.sqlite3-wal",
            "reports.sqlite3-shm",
            "reports.sqlite3-journal",
        ] {
            let path = self.dir.join(sidecar);
            match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Ok(_) => {
                    open_regular(&path).map_err(unreadable)?;
                }
                Err(_) => return Err(CacheIssue::SqliteUnreadable),
            }
        }
        // A readable revision and SQLite header don't establish that the
        // report tables survived a crash. A damaged copy must fall back to
        // Checkout::open's verified wire path.
        let mut connection = storage.connect().map_err(unreadable)?;
        let tx = connection
            .transaction()
            .map_err(|_| CacheIssue::SqliteUnreadable)?;
        let integrity: String = tx
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .map_err(|_| CacheIssue::SqliteUnreadable)?;
        if integrity != "ok" {
            return Err(CacheIssue::SqliteInvalid);
        }
        crate::storage::read_model::revision(&tx).map_err(unreadable)?;
        if content_digest(&tx).map_err(unreadable)? != expected_content {
            return Err(CacheIssue::ContentChanged);
        }
        tx.commit().map_err(|_| CacheIssue::SqliteUnreadable)?;
        drop(connection);
        Ok(Some(storage))
    }
}

impl Checkout {
    pub(super) fn reopen(
        saved: &SavedCheckout,
        folder: &Path,
        generation: u64,
        digest: Option<[u8; 32]>,
    ) -> Result<Option<Self>, CacheIssue> {
        let Some(storage) = saved.verified_storage(generation, digest)? else {
            return Ok(None);
        };
        let local = LocalDirectory {
            path: storage.root().to_owned(),
            temporary: None,
        };
        Ok(Some(Self {
            storage,
            snapshot: LocalSnapshot {
                folder: folder.to_owned(),
                local,
                generation,
                digest,
                reset_missing: false,
            },
        }))
    }

    pub(in crate::storage) fn retain(&mut self, publication: Option<&Publication>) {
        if self.retain_inner(publication).is_err() {
            // A failed local cache write must not invalidate an already verified
            // checkout or report a successfully published mutation as failed.
            eprintln!("Не удалось сохранить рабочую копию общей базы для следующего запуска.");
        }
    }

    fn retain_inner(&mut self, publication: Option<&Publication>) -> Result<(), String> {
        let snapshot = &mut self.snapshot;
        let local = &mut snapshot.local;
        // The legacy cache fingerprint covers only the legacy wire tables.
        // A parts checkout is re-imported from verified bytes on restart.
        if self.storage.parts_checkout || local.temporary.is_none() {
            return Ok(());
        }
        let parent = local.path.parent().ok_or("Нет папки кэша общей базы.")?;
        let leaf = local
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Нет имени локальной копии.")?;
        if let Some(publication) = publication {
            let mut wire = NamedTempFile::new_in(&local.path).map_err(err)?;
            publication.copy(wire.as_file_mut())?;
            wire.as_file().sync_all().map_err(err)?;
            wire.into_temp_path()
                .persist(local.path.join(WIRE))
                .map_err(err)?;
        }
        let content = {
            let mut connection = self.storage.connect()?;
            let tx = connection.transaction().map_err(err)?;
            content_digest(&tx)?
        };
        // The previous marker is only needed for cleanup. Any read failure here
        // must not prevent saving a fresh copy.
        let previous = SavedCheckout::read(parent, &snapshot.folder).unwrap_or_default();
        let mut temporary = NamedTempFile::new_in(parent).map_err(err)?;
        serde_json::to_writer(
            &mut temporary,
            &Record {
                folder: snapshot.folder.clone(),
                leaf: leaf.to_owned(),
                generation: snapshot.generation,
                digest: snapshot.digest,
                content_digest: Some(content),
            },
        )
        .map_err(err)?;
        temporary.as_file().sync_all().map_err(err)?;
        temporary
            .into_temp_path()
            .persist(parent.join(MARKER))
            .map_err(err)?;
        if let Some(directory) = local.temporary.take() {
            local.path = directory.keep();
        }
        if let Some(previous) = previous {
            if previous.dir != local.path && fs::remove_dir_all(previous.dir).is_err() {
                eprintln!("Не удалось очистить предыдущую рабочую копию общей базы.");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reports(id: &str) -> serde_json::Value {
        json!({
            "reports": [{"id":id,"type":"day","start":"2025-01-01","end":"2025-01-01","rows":[]}],
            "settings": {"orgNames":["A","B","C","D"],"groups":[],"catalog":[]}
        })
    }

    #[test]
    fn retained_checkout_checks_shared_content_and_accepts_local_config_changes() {
        let folder = tempfile::tempdir().unwrap();
        let writer = tempfile::tempdir().unwrap();
        let reader = tempfile::tempdir().unwrap();
        let excel = tempfile::tempdir().unwrap();
        let original = Checkout::open(folder.path(), writer.path()).unwrap();
        original.storage.save(reports("verified")).unwrap();
        let generation = original.commit().unwrap();
        let mut checkout = Checkout::open(folder.path(), reader.path()).unwrap();
        checkout.retain(None);

        let folder = directory(folder.path()).unwrap();
        let reader = directory(reader.path()).unwrap();
        let mut record = SavedCheckout::read(&reader, &folder).unwrap().unwrap();
        let digest = record.record.digest;
        let expected = record.record.content_digest.unwrap();
        checkout
            .storage
            .set_folder(excel.path().to_str().unwrap().into())
            .unwrap();
        let verified_path = checkout.storage.db_path();
        drop(checkout);
        let reopened = Checkout::reopen(&record, &folder, generation, digest)
            .unwrap()
            .expect("the retained generation still matches");
        assert_eq!(reopened.storage.load().unwrap(), reports("verified"));
        assert_eq!(reopened.storage.db_path(), verified_path);

        let separate_copy = tempfile::tempdir().unwrap();
        let other = reopened.fork(separate_copy.path()).unwrap();
        other.storage.save(reports("different")).unwrap();
        let changed = content_digest(&other.storage.connect().unwrap()).unwrap();
        assert_ne!(changed, expected);
        drop(reopened);
        record.record.content_digest = Some(changed);
        let mismatch = Checkout::reopen(&record, &folder, generation, digest);
        assert!(matches!(mismatch, Err(CacheIssue::ContentChanged)));
        record.record.content_digest = None;
        assert!(Checkout::reopen(&record, &folder, generation, digest)
            .unwrap()
            .is_none());
        assert!(record.open_wire().unwrap().is_some());
    }

    #[test]
    fn corrupt_local_checkout_and_marker_are_rebuilt_from_the_verified_snapshot() {
        let folder = tempfile::tempdir().unwrap();
        let writer = tempfile::tempdir().unwrap();
        let reader = tempfile::tempdir().unwrap();
        // Match Checkout::open: the verified Windows handle uses canonical paths.
        let reader_path = directory(reader.path()).unwrap();
        let folder_path = directory(folder.path()).unwrap();
        assert!(SavedCheckout::read(&reader_path, &folder_path)
            .unwrap()
            .is_none());
        let original = Checkout::open(folder.path(), writer.path()).unwrap();
        original.storage.save(reports("verified")).unwrap();
        let generation = original.commit().unwrap();
        let mut checkout = Checkout::open(folder.path(), reader.path()).unwrap();
        checkout.retain(None);
        let damaged = checkout.storage.db_path();
        drop(checkout);

        let diagnostic = reader.path().join(DIAGNOSTIC);
        assert!(!diagnostic.exists());
        fs::write(&damaged, [0; 16]).unwrap();
        let mut rebuilt = Checkout::open(folder.path(), reader.path()).unwrap();
        assert_eq!(fs::read_to_string(&diagnostic).unwrap(), "sqlite-invalid\n");
        assert_ne!(rebuilt.storage.db_path(), damaged);
        assert_eq!(rebuilt.snapshot.generation(), generation);
        assert_eq!(rebuilt.storage.load().unwrap(), reports("verified"));
        rebuilt.retain(None);
        drop(rebuilt);

        fs::write(reader.path().join(MARKER), b"invalid test marker").unwrap();
        assert!(matches!(
            SavedCheckout::read(&reader_path, &folder_path),
            Err(CacheIssue::MarkerInvalid)
        ));
        let rebuilt = Checkout::open(folder.path(), reader.path()).unwrap();
        assert_eq!(fs::read_to_string(&diagnostic).unwrap(), "marker-invalid\n");
        assert_eq!(rebuilt.snapshot.generation(), generation);
        assert_eq!(rebuilt.storage.load().unwrap(), reports("verified"));
        assert_eq!(head(folder.path()).unwrap(), generation);

        fs::remove_file(&diagnostic).unwrap();
        fs::create_dir(&diagnostic).unwrap();
        let rebuilt = Checkout::open(folder.path(), reader.path()).unwrap();
        assert_eq!(rebuilt.storage.load().unwrap(), reports("verified"));
    }
}
