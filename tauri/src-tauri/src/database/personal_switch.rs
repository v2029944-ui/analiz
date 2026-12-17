//! Offline transition between two reviewed, standalone personal snapshots.
//! The file swap uses closed, sealed snapshots, including on startup.
use super::*;
use tempfile::NamedTempFile;

const VERSION: u8 = 2;
const LIVE: &str = "reports.sqlite3";
const CANDIDATE_PREFIX: &str = ".analiz-personal-candidate-";
const RETAINED_PREFIX: &str = ".analiz-personal-saved-";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    incoming_file: String,
    retained_file: String,
    // For activation, the outgoing witness belongs to the reserve used
    // to prepare the candidate, never to a new inspection of the live path.
    outgoing: Witness,
    incoming: Witness,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Witness {
    schema: i64,
    revision: i64,
    digest: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boundary {
    BeforeMarker,
    MarkerPublished,
    OutgoingSaved,
    LiveReplaced,
    Completed,
    WalCheckpointed,
    WalSealed,
}

impl Request {
    fn is_parts_restore(&self) -> bool {
        self.outgoing.schema == report_parts::PARTS_SCHEMA_VERSION
            && self.incoming.schema == report_parts::PARTS_SCHEMA_VERSION
    }

    fn paths(&self, root: &Path) -> Result<(PathBuf, PathBuf), String> {
        // A same-format restore needs a distinct outgoing witness so that a
        // restart can distinguish "not started" from "already replaced".
        let supported = if self.is_parts_restore() {
            self.incoming.digest != self.outgoing.digest
        } else {
            matches!(
                (self.outgoing.schema, self.incoming.schema),
                (4, 5) | (5, 4) | (4 | 5, 6) | (6, 4)
            )
        };
        if self.version != VERSION
            || !supported
            || [&self.outgoing, &self.incoming].iter().any(|snapshot| {
                snapshot.digest.len() != 64
                    || !snapshot.digest.bytes().all(|b| b.is_ascii_hexdigit())
            })
            || self.incoming_file.len() > 120
            || self.retained_file.len() > 120
        {
            return Err("Некорректный запрос переключения личной базы.".into());
        }
        // Separate prefixes keep both files distinct and off the live and
        // legacy-restore paths, including on case-insensitive volumes.
        Ok((
            leaf(root, &self.incoming_file, CANDIDATE_PREFIX)?,
            leaf(root, &self.retained_file, RETAINED_PREFIX)?,
        ))
    }
}

pub(super) fn present(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(err(error)),
    }
}

fn read_request(root: &Path) -> Result<Option<Request>, String> {
    let path = request_file(root);
    if !present(&path)? {
        return Ok(None);
    }
    ensure_regular(&path)?;
    if fs::metadata(&path).map_err(err)?.len() > 4096 {
        return Err("Повреждён запрос переключения личной базы.".into());
    }
    let bytes = fs::read(&path).map_err(err)?;
    let header: Value = serde_json::from_slice(&bytes).map_err(err)?;
    if header["version"].as_u64() == Some(1) {
        // Defer a valid legacy request to the existing restore entry point.
        load_request(root)?;
        return Ok(None);
    }
    let request: Request = serde_json::from_slice(&bytes).map_err(err)?;
    request.paths(root)?;
    Ok(Some(request))
}

fn read_schema_version(conn: &Connection) -> Result<i64, String> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(err)
}

fn inspect(path: &Path) -> Result<Witness, String> {
    ensure_regular(path)?;
    let conn = personal_parts::open_sealed_snapshot(path)?;
    witness(&conn)
}

fn witness(conn: &Connection) -> Result<Witness, String> {
    Ok(Witness {
        schema: read_schema_version(conn)?,
        revision: read_model::revision(conn)?,
        digest: recovery::check_snapshot_connection(conn, true)?.verification,
    })
}

fn require_match(actual: &Witness, expected: &Witness) -> Result<(), String> {
    if actual.schema != expected.schema {
        return Err("Файл не соответствует проверенной версии схемы SQLite.".into());
    }
    if actual != expected {
        return Err(
            "Изменились ревизия или отпечаток личной базы. Повторите проверку копий.".into(),
        );
    }
    Ok(())
}

fn sync_directory(root: &Path) -> Result<(), String> {
    #[cfg(unix)]
    fs::File::open(root)
        .and_then(|dir| dir.sync_all())
        .map_err(err)?;
    #[cfg(not(unix))]
    let _ = root;
    Ok(())
}

fn publish(staged: NamedTempFile, destination: &Path, replace: bool) -> Result<(), String> {
    staged.as_file().sync_all().map_err(err)?;
    let staged = staged.into_temp_path();
    #[cfg(not(windows))]
    if replace {
        staged.persist(destination).map_err(err)?;
    } else {
        staged.persist_noclobber(destination).map_err(err)?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(source: *const u16, destination: *const u16, flags: u32) -> i32;
            fn SetFileAttributesW(path: *const u16, attributes: u32) -> i32;
        }
        const REPLACE_EXISTING: u32 = 0x1;
        const WRITE_THROUGH: u32 = 0x8;
        const NORMAL_FILE: u32 = 0x80;
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let source_name = wide(&staged);
        let destination_name = wide(destination);
        let flags = WRITE_THROUGH | if replace { REPLACE_EXISTING } else { 0 };
        // Clear the TEMPORARY attribute tempfile set on our new staging file.
        // The files share one directory. Do not permit a copy/delete fallback.
        if unsafe { SetFileAttributesW(source_name.as_ptr(), NORMAL_FILE) } == 0
            || unsafe { MoveFileExW(source_name.as_ptr(), destination_name.as_ptr(), flags) } == 0
        {
            return Err(err(std::io::Error::last_os_error()));
        }
        fs::OpenOptions::new()
            .write(true)
            .open(destination)
            .and_then(|file| file.sync_all())
            .map_err(err)?;
    }
    sync_directory(
        destination
            .parent()
            .ok_or("Не найдена папка личной базы.")?,
    )
}

fn staged_copy(root: &Path, source: &Path, expected: &Witness) -> Result<NamedTempFile, String> {
    let mut file = NamedTempFile::new_in(root).map_err(err)?;
    std::io::copy(
        &mut fs::File::open(source).map_err(err)?,
        file.as_file_mut(),
    )
    .map_err(err)?;
    require_match(&inspect(file.path())?, expected)?;
    Ok(file)
}

fn begin(root: &Path, request: &Request) -> Result<(), String> {
    begin_with_boundary(root, request, |_| {})
}

fn begin_with_boundary(
    root: &Path,
    request: &Request,
    boundary: impl Fn(Boundary),
) -> Result<(), String> {
    let root = fs::canonicalize(root).map_err(err)?;
    check_local_cache(&root)?;
    let _lock = AppRestoreLock::acquire(&root)?;
    let (incoming, retained) = request.paths(&root)?;
    let marker = request_file(&root);
    if present(&marker)? || present(&retained)? {
        return Err("Запрос уже существует или имя защитной копии занято. Файлы сохранены.".into());
    }
    personal_parts::require_no_journal(&retained)?;
    require_match(&inspect(&root.join(LIVE))?, &request.outgoing)?;
    require_match(&inspect(&incoming)?, &request.incoming)?;
    boundary(Boundary::BeforeMarker);

    publish_request(&root, request)?;
    boundary(Boundary::MarkerPublished);
    finish(&root, request, boundary)
}

fn publish_request(root: &Path, request: &Request) -> Result<(), String> {
    // Older versions see their restore path and reject this version.
    let mut staged = NamedTempFile::new_in(root).map_err(err)?;
    serde_json::to_writer(staged.as_file_mut(), request).map_err(err)?;
    publish(staged, &request_file(root), false)
}

fn resume(root: &Path) -> Result<bool, String> {
    let root = fs::canonicalize(root).map_err(err)?;
    check_local_cache(&root)?;
    let _lock = AppRestoreLock::acquire(&root)?;
    if let Some(request) = read_request(&root)? {
        finish(&root, &request, |_| {})?;
        return Ok(true);
    }
    if !present(&request_file(&root))? {
        // This entry point only recovers an existing personal profile.
        // Never signal an ordinary SQLite open when the live file is missing.
        ensure_regular(&root.join(LIVE))?;
    }
    Ok(false)
}

fn finish(root: &Path, request: &Request, boundary: impl Fn(Boundary)) -> Result<(), String> {
    let (incoming, retained) = request.paths(root)?;
    let live = root.join(LIVE);
    let current = inspect(&live)?;
    require_match(&inspect(&incoming)?, &request.incoming)?;

    if current != request.incoming {
        require_match(&current, &request.outgoing)?;
        if !present(&retained)? {
            personal_parts::require_no_journal(&retained)?;
            publish(
                staged_copy(root, &live, &request.outgoing)?,
                &retained,
                false,
            )?;
        }
        require_match(&inspect(&retained)?, &request.outgoing)?;
        boundary(Boundary::OutgoingSaved);

        let stage = staged_copy(root, &incoming, &request.incoming)?;
        require_match(&inspect(&live)?, &request.outgoing)?;
        publish(stage, &live, true)?;
        boundary(Boundary::LiveReplaced);
        require_match(&inspect(&live)?, &request.incoming)?;
    }
    // Missing or mismatched outgoing data must leave the marker in place,
    // including when a previous process already replaced the live file.
    require_match(&inspect(&retained)?, &request.outgoing)?;
    fs::remove_file(request_file(root)).map_err(err)?;
    sync_directory(root)?;
    boundary(Boundary::Completed);
    Ok(())
}

#[path = "personal_wal_start.rs"]
pub(super) mod wal_start;

#[cfg(test)]
#[path = "tests/personal_switch_tests.rs"]
mod tests;
