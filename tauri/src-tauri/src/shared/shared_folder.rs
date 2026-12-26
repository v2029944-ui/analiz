//! The share transports immutable generations of application data. Every live
//! SQLite schema is initialized by this binary in a private local directory.
use super::{err, opened_file_path, Storage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tempfile::{NamedTempFile, TempDir};

const PREFIX: &str = "analiz-generation-";
const EXT: &str = ".snapshot";
const MAGIC: &[u8; 8] = b"ANALIZ02";
const RESET_MAGIC: &[u8; 8] = b"ANALIZR2";
const PENDING: &str = "pending.snapshot";
const ACTIVATION_RESERVE_PROOF: &str = "legacy-reserve.sha256";
// Reserved in the generation namespace so older clients fail closed even
// between publishing this marker and publishing the first F-32 generation.
const FORMAT_FLOOR: &str = "analiz-generation-format.snapshot";
pub(super) const RETAINED_SNAPSHOTS: usize = 3;
// Ordinary desktop activation and legacy transport use distinct entry points.
#[path = "shared_folder_v2.rs"]
pub(in crate::storage) mod v2;
#[path = "shared_folder_checkpoint.rs"]
mod checkpoint;
#[path = "shared_folder_files.rs"]
pub(super) mod files;
#[path = "shared_folder_retention.rs"]
pub(super) mod retention;
#[path = "shared_folder_return.rs"]
pub(crate) mod shared_return;
#[path = "shared_folder_wire.rs"]
mod wire;
use wire::{export_wire, import_wire};
#[path = "shared_folder_blocks.rs"]
mod blocks;
#[path = "shared_folder_cache.rs"]
mod cache;

#[path = "report_parts_snapshot.rs"]
mod report_parts_snapshot;
pub(super) const PARTS_READ_ONLY: &str =
    "Общая база F-32 доступна только для чтения и резервного копирования.";
use report_parts_snapshot::PartsHeader;

#[derive(Clone, Copy, PartialEq, Eq)]
struct ResetAnchor {
    generation: u64,
    digest: [u8; 32],
}

fn path(folder: &Path, generation: u64) -> PathBuf {
    folder.join(format!("{PREFIX}{generation:020}{EXT}"))
}

fn directory(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || !path.is_dir() {
        return Err("Требуется существующий абсолютный путь к папке.".into());
    }
    fs::canonicalize(path).map_err(err)
}

fn separate(shared: &Path, local: &Path) -> Result<(), String> {
    if shared.starts_with(local) || local.starts_with(shared) {
        Err("Общая папка и локальное хранилище должны находиться отдельно.".into())
    } else {
        Ok(())
    }
}

pub fn head(folder: &Path) -> Result<u64, String> {
    head_with_format(folder).map(|(latest, _)| latest)
}

pub(super) fn head_with_format(folder: &Path) -> Result<(u64, bool), String> {
    let mut latest = 0;
    let marked = scan_generations(folder, true, |generation| latest = latest.max(generation))?;
    if marked {
        let folder = directory(folder)?;
        let floor = read_format_floor(&folder)?.ok_or("Маркер формата общей базы исчез.")?;
        let activation = floor.number()?;
        if latest < activation {
            return Err("Активация F-32 не завершена. Возобновите её из исходного профиля.".into());
        }
        let mut file = open_regular(&path(&folder, activation))?;
        if !matches!(SharedHeader::read(&mut file, activation)?, SharedHeader::Parts(header) if header == floor)
        {
            return Err("Снимок активации не совпадает с маркером формата F-32.".into());
        }
        if latest != activation && !is_parts_head(&folder, latest)? {
            return Err(
                "Общая папка вернулась к прежнему формату. Восстановите снимок F-32.".into(),
            );
        }
    }
    Ok((latest, marked))
}

fn scan_generations(
    folder: &Path,
    recognize_floor: bool,
    mut visit: impl FnMut(u64),
) -> Result<bool, String> {
    let mut marked = false;
    for entry in fs::read_dir(folder).map_err(err)? {
        let entry = entry.map_err(err)?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // An incomplete v2 store must never be treated as an empty legacy share.
        if name.eq_ignore_ascii_case("analiz-v2") {
            return Err("Эта общая база требует клиента нового формата.".into());
        }
        if recognize_floor && name.eq_ignore_ascii_case(FORMAT_FLOOR) {
            if name != FORMAT_FLOOR || !entry.file_type().map_err(err)?.is_file() {
                return Err("Маркер формата общей базы повреждён.".into());
            }
            marked = true;
            continue;
        }
        if !name.starts_with(PREFIX) || !name.ends_with(EXT) {
            continue;
        }
        let digits = &name[PREFIX.len()..name.len() - EXT.len()];
        let generation: u64 = digits.parse().map_err(err)?;
        if digits.len() != 20
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || generation == 0
            || !entry.file_type().map_err(err)?.is_file()
        {
            return Err("Повреждена запись поколения в общей папке.".into());
        }
        visit(generation);
    }
    Ok(marked)
}

fn read_format_floor(folder: &Path) -> Result<Option<PartsHeader>, String> {
    let target = folder.join(FORMAT_FLOOR);
    match fs::symlink_metadata(&target) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(err(error)),
        Ok(_) => {}
    }
    let mut file = open_regular(&target)?;
    let header = PartsHeader::read(&mut file)?;
    if remaining(&mut file)? != 0 {
        return Err("Маркер формата общей базы повреждён.".into());
    }
    Ok(Some(header))
}

fn check_parts_lineage(folder: &Path, mut current: PartsHeader) -> Result<(), String> {
    let floor =
        read_format_floor(folder)?.ok_or("В общей папке отсутствует маркер активации F-32.")?;
    let floor_generation = floor.number()?;
    let mut generation = current.number()?;
    let control = checkpoint::read(folder)?;
    while generation > floor_generation {
        generation -= 1;
        let archived = control
            .as_ref()
            .and_then(|record| record.archived(generation));
        let previous = path(folder, generation);
        let found = match open_regular(&previous) {
            Ok(mut file) => match SharedHeader::read(&mut file, generation)? {
                SharedHeader::Parts(header) => header,
                _ => return Err("Цепочка снимков F-32 повреждена.".into()),
            },
            Err(e)
                if fs::symlink_metadata(&previous)
                    .is_err_and(|failure| failure.kind() == std::io::ErrorKind::NotFound) =>
            {
                match archived {
                    Some(header) => header,
                    None => checkpoint::read(folder)?
                        .and_then(|record| record.archived(generation))
                        .ok_or(e)?,
                }
            }
            Err(e) => return Err(e),
        };
        if found.digest != current.base_digest() || archived.is_some_and(|prior| prior != found) {
            return Err("Цепочка снимков F-32 не совпадает с маркером активации.".into());
        }
        current = found;
    }
    if current != floor {
        return Err("Цепочка снимков F-32 не совпадает с маркером активации.".into());
    }
    Ok(())
}

fn publish_format_floor(folder: &Path, expected: PartsHeader) -> Result<(), String> {
    if let Some(floor) = read_format_floor(folder)? {
        if floor != expected {
            return Err("Общая папка уже привязана к другой активации F-32.".into());
        }
    } else {
        let mut staged = NamedTempFile::new_in(folder).map_err(err)?;
        if opened_file_path(staged.as_file())? != staged.path() {
            return Err("Расположение общей папки изменилось.".into());
        }
        expected.write(staged.as_file_mut())?;
        staged.as_file().sync_all().map_err(err)?;
        let source = staged.into_temp_path();
        let target = folder.join(FORMAT_FLOOR);
        #[cfg(not(windows))]
        source.persist_noclobber(&target).map_err(err)?;
        #[cfg(windows)]
        move_write_through(&source, &target).map_err(err)?;
    }
    #[cfg(unix)]
    File::open(folder)
        .and_then(|directory| directory.sync_all())
        .map_err(err)?;
    if read_format_floor(folder)? != Some(expected) {
        return Err("Общая папка не подтвердила маркер формата F-32.".into());
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn move_write_through(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, replacement: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let from = wide(source);
    let to = wide(target);
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

// Paths passed here are a canonical directory plus our own fixed leaf. Check
// the opened handle before copying a single byte, including on Windows/SMB.
pub(super) fn open_regular(path: &Path) -> Result<File, String> {
    open_verified_file(path, false)
}

// Private SQLite can have a persistent local analytics connection open
// for writing. Keep no-follow and deny DELETE sharing on both paths.
// Immutable transport files continue to deny all concurrent writers.
fn open_verified_file(path: &Path, _local_sqlite: bool) -> Result<File, String> {
    if !fs::symlink_metadata(path)
        .map_err(err)?
        .file_type()
        .is_file()
    {
        return Err("Ожидался обычный файл общей базы.".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000 | 0o4000);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000).share_mode(if _local_sqlite { 3 } else { 1 });
    }
    let file = options.open(path).map_err(err)?;
    if !file.metadata().map_err(err)?.is_file() || opened_file_path(&file)? != path {
        return Err("Расположение файла общей базы изменилось.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if file.metadata().map_err(err)?.file_attributes() & 0x400 != 0 {
            return Err("Ссылки в общей базе недопустимы.".into());
        }
    }
    Ok(file)
}

pub(super) fn lock_publication(folder: &Path) -> Result<File, String> {
    let path = folder.join(".analiz-publication.lock");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000 | 0o4000);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000).share_mode(3);
    }
    let file = options.open(&path).map_err(err)?;
    if !file.metadata().map_err(err)?.is_file() || opened_file_path(&file)? != path {
        return Err("Расположение блокировки общей папки изменилось.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if file.metadata().map_err(err)?.file_attributes() & 0x400 != 0 {
            return Err("Ссылки в общей базе недопустимы.".into());
        }
    }
    fs2::FileExt::try_lock_exclusive(&file).map_err(err)?;
    Ok(file)
}

fn remaining(file: &mut File) -> Result<u64, String> {
    file.metadata()
        .map_err(err)?
        .len()
        .checked_sub(file.stream_position().map_err(err)?)
        .ok_or_else(|| "Размер файла общей базы изменился.".into())
}

#[cfg(test)]
fn transfer(source: &mut File, output: &mut impl Write) -> Result<[u8; 32], String> {
    transfer_snapshot(source, output, None)
}

fn snapshot_hasher(reset: Option<ResetAnchor>) -> Sha256 {
    let mut hash = Sha256::new();
    if let Some(anchor) = reset {
        hash.update(RESET_MAGIC);
        hash.update(anchor.generation.to_le_bytes());
        hash.update(anchor.digest);
    }
    hash
}

fn transfer_snapshot(
    source: &mut File,
    output: &mut impl Write,
    reset: Option<ResetAnchor>,
) -> Result<[u8; 32], String> {
    let bytes = remaining(source)?;
    let mut hash = snapshot_hasher(reset);
    let mut reader = source.take(bytes);
    let mut buffer = [0; 64 * 1024];
    while reader.limit() > 0 {
        let n = reader.read(&mut buffer).map_err(err)?;
        if n == 0 {
            return Err("Неполная копия общей базы.".into());
        }
        output.write_all(&buffer[..n]).map_err(err)?;
        hash.update(&buffer[..n]);
    }
    if remaining(source)? != 0 {
        return Err("Размер файла общей базы изменился.".into());
    }
    Ok(hash.finalize().into())
}

fn snapshot_header(
    file: &mut File,
    generation: u64,
) -> Result<([u8; 32], Option<ResetAnchor>), String> {
    let mut magic = [0; 8];
    file.read_exact(&mut magic).map_err(err)?;
    legacy_header(file, &magic, generation)
}

fn legacy_header(
    file: &mut File,
    magic: &[u8; 8],
    generation: u64,
) -> Result<([u8; 32], Option<ResetAnchor>), String> {
    if magic == report_parts_snapshot::MAGIC {
        return Err(PARTS_READ_ONLY.into());
    }
    let mut digest = [0; 32];
    file.read_exact(&mut digest).map_err(err)?;
    if magic == MAGIC {
        return Ok((digest, None));
    }
    if magic != RESET_MAGIC {
        return Err("Неизвестный или устаревший формат общей базы.".into());
    }
    let mut base = [0; 8];
    let mut prior_digest = [0; 32];
    file.read_exact(&mut base).map_err(err)?;
    file.read_exact(&mut prior_digest).map_err(err)?;
    let base = u64::from_le_bytes(base);
    if base == 0 || base.checked_add(1) != Some(generation) {
        return Err("Некорректное поколение сброса общей базы.".into());
    }
    Ok((
        digest,
        Some(ResetAnchor {
            generation: base,
            digest: prior_digest,
        }),
    ))
}

enum SharedHeader {
    Legacy {
        digest: [u8; 32],
        reset: Option<ResetAnchor>,
    },
    Parts(report_parts_snapshot::PartsHeader),
}

impl SharedHeader {
    fn read(file: &mut File, generation: u64) -> Result<Self, String> {
        let mut magic = [0; 8];
        file.read_exact(&mut magic).map_err(err)?;
        if &magic == report_parts_snapshot::MAGIC {
            let header = report_parts_snapshot::PartsHeader::read_after_magic(file)?;
            if header.number()? != generation {
                return Err("Некорректное поколение снимка F-32.".into());
            }
            Ok(Self::Parts(header))
        } else {
            let (digest, reset) = legacy_header(file, &magic, generation)?;
            Ok(Self::Legacy { digest, reset })
        }
    }

    fn digest(&self) -> [u8; 32] {
        match self {
            Self::Legacy { digest, .. } => *digest,
            Self::Parts(header) => header.digest,
        }
    }
}

pub(super) fn is_parts_head(folder: &Path, generation: u64) -> Result<bool, String> {
    if generation == 0 {
        return Ok(false);
    }
    let mut file = open_regular(&path(folder, generation))?;
    Ok(matches!(
        SharedHeader::read(&mut file, generation)?,
        SharedHeader::Parts(_)
    ))
}

fn hex_digest(digest: [u8; 32]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in digest {
        write!(&mut text, "{byte:02x}").expect("writing to String");
    }
    text
}

fn advertised(folder: &Path, generation: u64) -> Result<Option<[u8; 32]>, String> {
    if generation == 0 {
        return Ok(None);
    }
    Ok(Some(
        snapshot_header(&mut open_regular(&path(folder, generation))?, generation)?.0,
    ))
}

pub fn generation_digest(folder: &Path, generation: u64) -> Result<Option<String>, String> {
    let folder = directory(folder)?;
    if generation == 0 {
        return Ok(None);
    }
    let target = path(&folder, generation);
    match open_regular(&target) {
        Ok(mut file) => Ok(Some(hex_digest(
            SharedHeader::read(&mut file, generation)?.digest(),
        ))),
        Err(error)
            if fs::symlink_metadata(&target)
                .is_err_and(|failure| failure.kind() == std::io::ErrorKind::NotFound) =>
        {
            if let Some(header) =
                checkpoint::read(&folder)?.and_then(|history| history.archived(generation))
            {
                let head = head(&folder)?;
                let mut latest = open_regular(&path(&folder, head))?;
                let SharedHeader::Parts(current) = SharedHeader::read(&mut latest, head)? else {
                    return Err(error);
                };
                if generation >= head {
                    return Err(error);
                }
                check_parts_lineage(&folder, current)?;
                return Ok(Some(hex_digest(header.digest)));
            }
            retention::archived_digest(&folder, generation)?
                .map(|digest| Some(hex_digest(digest)))
                .ok_or(error)
        }
        Err(error) => Err(error),
    }
}

fn confirmed_digest(folder: &Path, generation: u64) -> Result<Option<[u8; 32]>, String> {
    match advertised(folder, generation) {
        Err(error)
            if fs::symlink_metadata(path(folder, generation))
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            retention::archived_digest(folder, generation)?
                .map(Some)
                .ok_or(error)
        }
        result => result,
    }
}

pub fn reset_follows(folder: &Path, generation: u64, digest: &str) -> Result<bool, String> {
    let folder = directory(folder)?;
    match fs::symlink_metadata(path(&folder, generation)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => return Ok(false),
        Err(error) => return Err(err(error)),
    }
    let next = generation
        .checked_add(1)
        .ok_or("Исчерпаны номера поколений.")?;
    let next_path = path(&folder, next);
    match fs::symlink_metadata(&next_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(err(error)),
        Ok(_) => {}
    }
    let mut file = open_regular(&next_path)?;
    let (expected, reset) = snapshot_header(&mut file, next)?;
    if !reset.is_some_and(|anchor| hex_digest(anchor.digest) == digest) {
        return Ok(false);
    }
    Ok(transfer_snapshot(&mut file, &mut std::io::sink(), reset)? == expected)
}

fn check_space(parent: &Path, bytes: u64) -> Result<(), String> {
    if fs2::available_space(parent).map_err(err)? < bytes {
        Err("Недостаточно свободного места для копии общей базы.".into())
    } else {
        Ok(())
    }
}

/// The usable local database and the verified share state it was checked out from.
pub struct Checkout {
    pub(super) storage: Storage,
    pub(super) snapshot: LocalSnapshot,
}

pub(super) struct LocalSnapshot {
    folder: PathBuf,
    local: cache::LocalDirectory,
    generation: u64,
    digest: Option<[u8; 32]>,
    reset_missing: bool,
}

impl Checkout {
    // A private copy always belongs to the same snapshot as the source.
    pub(super) fn fork(&self, local_parent: &Path) -> Result<Self, String> {
        let source = &self.storage;
        let snapshot = &self.snapshot;
        snapshot.check_local_storage(source)?;
        let parent = directory(local_parent)?;
        separate(&snapshot.folder, &parent)?;
        let local = cache::LocalDirectory::new(&parent)?;
        let mut storage = Storage::new(local.path().to_owned())?;
        // This fork is private. The outgoing wire database is validated by
        // export_wire before any journal or publication can expose its bytes.
        source.backup_sqlite(&storage.db_path())?;
        if source.parts_checkout {
            storage.mark_parts_checkout()?;
        }
        Ok(Checkout {
            storage,
            snapshot: LocalSnapshot {
                folder: snapshot.folder.clone(),
                local,
                generation: snapshot.generation,
                digest: snapshot.digest,
                reset_missing: false,
            },
        })
    }

    pub(super) fn empty_parts_successor(&self, local_parent: &Path) -> Result<Self, String> {
        let digest = self.snapshot.verified_digest();
        let mut candidate = Self::empty_successor(
            &self.snapshot.folder,
            local_parent,
            self.snapshot.generation(),
            digest.as_deref(),
            false,
        )?;
        let source = self.storage.connect()?;
        let mut target = candidate.storage.connect()?;
        crate::storage::report_parts::migrate_v4(&mut target)?;
        let tx = target.transaction().map_err(err)?;
        tx.execute("DELETE FROM report_data_sources", [])
            .map_err(err)?;
        let mut sources = source
            .prepare("SELECT id,slot,name,name_key FROM report_data_sources")
            .map_err(err)?;
        let mut rows = sources.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let id: String = row.get(0).map_err(err)?;
            let slot: i64 = row.get(1).map_err(err)?;
            let name: String = row.get(2).map_err(err)?;
            let key: String = row.get(3).map_err(err)?;
            tx.execute(
                "INSERT INTO report_data_sources(id,slot,name,name_key) VALUES(?1,?2,?3,?4)",
                rusqlite::params![id, slot, name, key],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        candidate.storage.mark_parts_checkout()?;
        Ok(candidate)
    }

    pub fn open(folder: &Path, local_parent: &Path) -> Result<Self, String> {
        let folder = directory(folder)?;
        let parent = directory(local_parent)?;
        separate(&folder, &parent)?;
        let generation = head(&folder)?;
        let remote = if generation == 0 {
            None
        } else {
            let mut input = open_regular(&path(&folder, generation))?;
            let header = SharedHeader::read(&mut input, generation)?;
            match header {
                SharedHeader::Legacy { digest, reset } => Some((input, digest, reset)),
                SharedHeader::Parts(parts) => {
                    check_parts_lineage(&folder, parts)?;
                    let local = cache::LocalDirectory::new(&parent)?;
                    let mut storage = Storage::new(local.path().to_owned())?;
                    check_space(&parent, remaining(&mut input)?)?;
                    let mut payload = NamedTempFile::new_in(local.path()).map_err(err)?;
                    parts.verify_payload(&mut input, payload.as_file_mut())?;
                    payload.as_file().sync_all().map_err(err)?;
                    let payload = payload.into_temp_path();
                    report_parts_snapshot::import_parts(&mut storage, &payload)?;
                    storage.revision()?;
                    return Ok(Self {
                        storage,
                        snapshot: LocalSnapshot {
                            folder,
                            local,
                            generation,
                            digest: Some(parts.digest),
                            reset_missing: false,
                        },
                    });
                }
            }
        };
        let digest = remote.as_ref().map(|(_, digest, _)| *digest);
        let previous = match cache::SavedCheckout::read(&parent, &folder) {
            Ok(candidate) => candidate,
            Err(issue) => {
                issue.report(&parent);
                None
            }
        };
        if let Some(record) = &previous {
            match Self::reopen(record, &folder, generation, digest) {
                Ok(Some(checkout)) => return Ok(checkout),
                Ok(None) => {}
                Err(issue) => issue.report(&parent),
            }
        }
        let local = cache::LocalDirectory::new(&parent)?;
        let storage = Storage::new(local.path().to_owned())?;
        if let Some((mut input, digest, reset)) = remote {
            let payload_bytes = remaining(&mut input)?;
            check_space(&parent, payload_bytes)?;
            let mut wire_file = NamedTempFile::new_in(local.path()).map_err(err)?;
            let offset = input.stream_position().map_err(err)?;
            let cached_payload = previous.and_then(|record| match record.open_wire() {
                Ok(wire) => wire,
                Err(issue) => {
                    issue.report(&parent);
                    None
                }
            });
            let reused = cached_payload.is_some_and(|mut prior| {
                let Ok(index) =
                    blocks::BlockIndex::read(&folder, generation, &digest, payload_bytes)
                else {
                    return false;
                };
                index
                    .reconstruct(&mut prior, &mut input, wire_file.as_file_mut(), reset)
                    .is_ok_and(|reconstructed| reconstructed == digest)
            });
            if !reused {
                input.seek(SeekFrom::Start(offset)).map_err(err)?;
                wire_file.as_file_mut().set_len(0).map_err(err)?;
                wire_file.as_file_mut().rewind().map_err(err)?;
                if transfer_snapshot(&mut input, wire_file.as_file_mut(), reset)? != digest {
                    return Err("Неполная или повреждённая копия общей базы.".into());
                }
            }
            // Close the writer before SQLite opens the private file.
            wire_file.as_file().sync_all().map_err(err)?;
            let wire = local.path().join(cache::WIRE);
            wire_file.into_temp_path().persist(&wire).map_err(err)?;
            import_wire(&storage, &wire)?;
        }
        storage.revision()?;
        Ok(Self {
            storage,
            snapshot: LocalSnapshot {
                folder,
                local,
                generation,
                digest,
                reset_missing: false,
            },
        })
    }
    pub fn empty_successor(
        folder: &Path,
        local_parent: &Path,
        generation: u64,
        digest: Option<&str>,
        reset_missing: bool,
    ) -> Result<Self, String> {
        let folder = directory(folder)?;
        let parent = directory(local_parent)?;
        separate(&folder, &parent)?;
        let invalid = "Не удалось проверить последнее подтверждённое поколение общей базы.";
        let digest = digest
            .map(|text| {
                if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(invalid.to_owned());
                }
                let mut bytes = [0; 32];
                for (i, byte) in bytes.iter_mut().enumerate() {
                    *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(err)?;
                }
                Ok(bytes)
            })
            .transpose()?;
        if (generation == 0) != digest.is_none() || (reset_missing && generation == 0) {
            return Err(invalid.into());
        }
        let local = cache::LocalDirectory::new(&parent)?;
        let storage = Storage::new(local.path().to_owned())?;
        Ok(Self {
            storage,
            snapshot: LocalSnapshot {
                folder,
                local,
                generation,
                digest,
                reset_missing,
            },
        })
    }
}

impl LocalSnapshot {
    fn check_local_storage(&self, storage: &Storage) -> Result<(), String> {
        if storage.root == self.local.path() {
            Ok(())
        } else {
            Err("Локальная база не соответствует рабочей копии.".into())
        }
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }
    pub(super) fn verified_digest(&self) -> Option<String> {
        self.digest.map(hex_digest)
    }
    pub(super) fn confirm_publication(
        &mut self,
        generation: u64,
        publication: &Publication,
    ) -> Result<(), String> {
        if self.generation.checked_add(1) != Some(generation)
            || self.folder != publication.folder
            || self.digest != publication.base
            || generation != publication.next
        {
            return Err("Поколение публикации не соответствует рабочей копии.".into());
        }
        self.digest = Some(publication.digest);
        self.generation = generation;
        self.reset_missing = false;
        Ok(())
    }
    pub(super) fn prepare_publication(&self, storage: &Storage) -> Result<Publication, String> {
        self.check_local_storage(storage)?;
        let next = self
            .generation
            .checked_add(1)
            .ok_or("Исчерпаны номера поколений.")?;
        let parent = self
            .local
            .path()
            .parent()
            .ok_or("Не найдена папка локальной копии.")?;
        let scratch = tempfile::tempdir_in(parent).map_err(err)?;
        let source = scratch.path().join("data.sqlite3");
        let reset = self.reset_missing.then(|| ResetAnchor {
            generation: self.generation,
            digest: self
                .digest
                .expect("a reset candidate has a confirmed base digest"),
        });
        let parts_header = if storage.parts_checkout {
            let base = self
                .digest
                .filter(|_| self.generation > 0 && reset.is_none())
                .ok_or("Нет подтверждённого поколения F-32.")?;
            report_parts_snapshot::export_parts(storage.connect()?, &source)?;
            let header = PartsHeader::new(self.generation, base, [0; 32]);
            let digest = header.copy_payload(&mut open_regular(&source)?, &mut std::io::sink())?;
            Some(PartsHeader::new(self.generation, base, digest))
        } else {
            export_wire(storage, &source)?;
            None
        };
        let digest = match parts_header {
            Some(header) => header.digest,
            None => transfer_snapshot(&mut open_regular(&source)?, &mut std::io::sink(), reset)?,
        };
        Ok(Publication {
            _scratch: Some(scratch),
            folder: self.folder.clone(),
            base: self.digest,
            next,
            digest,
            reset,
            parts_header,
            activation: false,
            parts_reset_backup: None,
            replacement_backup: None,
            source,
            offset: 0,
        })
    }

    pub(super) fn prepare_parts_activation(
        &self,
        storage: &Storage,
    ) -> Result<Publication, String> {
        let mut publication = self.prepare_publication(storage)?;
        if !publication.is_parts() {
            return Err("Не подготовлена рабочая копия F-32.".into());
        }
        publication.activation = true;
        Ok(publication)
    }

    pub(super) fn prepare_parts_reset(
        &self,
        storage: &Storage,
        verification: String,
    ) -> Result<Publication, String> {
        let mut publication = self.prepare_publication(storage)?;
        if !publication.is_parts() {
            return Err("Для сброса F-32 нужна рабочая копия этого формата.".into());
        }
        publication.parts_reset_backup = Some(verification);
        Ok(publication)
    }
}

#[cfg(test)]
impl Checkout {
    fn commit(self) -> Result<u64, String> {
        self.snapshot.prepare_publication(&self.storage)?.publish()
    }
}

#[derive(Serialize, Deserialize)]
enum JournalFormat {
    #[serde(rename = "ANALIZ04")]
    Parts,
    #[serde(rename = "ANALIZ04-activation")]
    PartsActivation,
    #[serde(rename = "ANALIZ04-reset")]
    PartsReset,
    #[serde(rename = "ANALIZ04-replacement")]
    PartsReplacement,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ReplacementBackup {
    pub(super) path: PathBuf,
    pub(super) verification: String,
}

impl ReplacementBackup {
    pub(super) fn verify(&self) -> Result<(), String> {
        let groups = self
            .path
            .file_name()
            .is_some_and(|name| name == "groups.json");
        if !fs::symlink_metadata(&self.path).is_ok_and(|meta| meta.file_type().is_file()) {
            return Err(if groups {
                "Проверенная копия групп недоступна. Замена остановлена.".into()
            } else {
                "Проверенная копия прежнего отчёта изменилась. Замена остановлена.".into()
            });
        }
        let verification = if groups {
            super::management::verify_group_recovery(&self.path)?
        } else {
            super::recovery::check_snapshot(&self.path)?.verification
        };
        if verification != self.verification {
            return Err(if groups {
                "Проверенная копия групп изменилась. Замена остановлена.".into()
            } else {
                "Проверенная копия прежнего отчёта изменилась. Замена остановлена.".into()
            });
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Journal {
    folder: PathBuf,
    base: Option<[u8; 32]>,
    generation: u64,
    digest: [u8; 32],
    #[serde(default)]
    reset_missing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<JournalFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parts_reset_backup: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replacement_backup: Option<ReplacementBackup>,
}

pub struct Publication {
    _scratch: Option<TempDir>,
    folder: PathBuf,
    next: u64,
    base: Option<[u8; 32]>,
    digest: [u8; 32],
    reset: Option<ResetAnchor>,
    parts_header: Option<PartsHeader>,
    activation: bool,
    parts_reset_backup: Option<String>,
    pub(super) replacement_backup: Option<ReplacementBackup>,
    source: PathBuf,
    offset: u64,
}
// Keep the lock through the local abandonment. A failed or missing local
// journal never authorizes clearing any shared admission, even another client's.
pub(super) fn lock_pending_discard(
    folder: &Path,
    publication: Option<&Publication>,
    parts: bool,
) -> Result<Option<File>, String> {
    if !parts
        && !publication.is_some_and(Publication::is_parts)
        && checkpoint::read(folder)?.is_none()
    {
        // The legacy path did not acquire a shared admission.
        return Ok(None);
    }
    let lock = lock_publication(folder)?;
    if checkpoint::read(folder)?.is_some_and(|state| state.has_pin()) {
        return Err("Операция закреплена в общей F-32. Повторите её из исходного профиля.".into());
    }
    if let Some(publication) = publication {
        publication.check_discard()?;
    }
    Ok(Some(lock))
}

impl Publication {
    pub fn digest(&self) -> String {
        hex_digest(self.digest)
    }
    pub fn generation(&self) -> u64 {
        self.next
    }
    pub(super) fn is_parts(&self) -> bool {
        self.parts_header.is_some()
    }
    pub(super) fn is_parts_activation(&self) -> bool {
        self.activation
    }
    pub(super) fn admit_parts(&self, staged: Option<&Path>) -> Result<(), String> {
        let activation_verification = if self.activation {
            Some(self.verify_activation_backup_before_admission(
                staged.ok_or("Не найдена папка резерва активации F-32.")?,
            )?)
        } else {
            if self.parts_reset_backup.is_some() {
                self.verify_staged_sqlite_reserve(
                    staged.ok_or("Не найдена папка резерва сброса F-32.")?,
                )?;
            }
            None
        };
        if let Some(backup) = &self.replacement_backup {
            backup.verify()?;
        }
        self.admit_checkpoint(activation_verification.as_deref())
    }

    pub(super) fn verify_staged_sqlite_reserve(&self, directory: &Path) -> Result<(), String> {
        let (filename, version) = if self.activation {
            ("legacy.sqlite3", super::STORAGE_SCHEMA_VERSION)
        } else if self.parts_reset_backup.is_some() {
            (
                "before-reset.sqlite3",
                super::report_parts::PARTS_SCHEMA_VERSION,
            )
        } else {
            return Ok(());
        };
        let conn = Self::open_staged_backup(&directory.join(filename))?;
        let snapshot = conn.unchecked_transaction().map_err(err)?;
        let verification = Self::sqlite_backup_verification(&snapshot, version)?;
        if self.activation {
            checkpoint::verify_activation_reserve(&self.folder, self.parts_header, &verification)?;
        }
        if self
            .parts_reset_backup
            .as_ref()
            .is_some_and(|expected| *expected != verification)
        {
            return Err("Резервная копия перед сбросом F-32 изменилась. Сброс остановлен.".into());
        }
        Ok(())
    }

    fn open_staged_backup(backup: &Path) -> Result<rusqlite::Connection, String> {
        if !fs::symlink_metadata(backup).is_ok_and(|metadata| metadata.file_type().is_file()) {
            return Err(
                "Обязательная резервная копия отсутствует или не является обычным файлом.".into(),
            );
        }
        rusqlite::Connection::open_with_flags(
            backup,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(err)
    }

    fn sqlite_backup_verification(
        conn: &rusqlite::Connection,
        expected_version: i64,
    ) -> Result<String, String> {
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(err)?;
        if version != expected_version {
            return Err(
                "Версия резервной копии не соответствует подтверждённой операции F-32.".into(),
            );
        }
        Ok(super::recovery::check_snapshot_connection(conn, true)?.verification)
    }

    pub(super) fn record_activation_reserve(
        &self,
        staged: &Path,
        verification: &str,
    ) -> Result<(), String> {
        let proof = self.activation_reserve_proof(verification);
        super::file_publish::write_new_file_before(
            &staged.join(ACTIVATION_RESERVE_PROOF),
            |file| file.write_all(proof.as_bytes()).map_err(err),
            || {},
        )
    }

    fn activation_reserve_proof(&self, verification: &str) -> String {
        format!("{}\n{verification}\n", self.digest())
    }

    fn verify_activation_backup_before_admission(&self, staged: &Path) -> Result<String, String> {
        let backup = Self::open_staged_backup(&staged.join("legacy.sqlite3"))?;
        let snapshot = backup.unchecked_transaction().map_err(err)?;
        let verification =
            Self::sqlite_backup_verification(&snapshot, super::STORAGE_SCHEMA_VERSION)?;
        let proof = staged.join(ACTIVATION_RESERVE_PROOF);
        match fs::symlink_metadata(&proof) {
            Ok(_) => {
                let expected = self.activation_reserve_proof(&verification);
                let mut checked = Vec::new();
                open_regular(&proof)?
                    .take(expected.len() as u64 + 1)
                    .read_to_end(&mut checked)
                    .map_err(err)?;
                if checked != expected.as_bytes() {
                    return Err("Проверенная копия перед активацией F-32 изменилась.".into());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // Older stages can resume an existing exact admission, but a
                // reserve without a recorded identity cannot claim a new pin.
                checkpoint::verify_activation_reserve(
                    &self.folder,
                    self.parts_header,
                    &verification,
                )?;
            }
            Err(error) => return Err(err(error)),
        }
        Ok(verification)
    }

    fn check_discard(&self) -> Result<(), String> {
        if self.activation
            && read_format_floor(&self.folder)? == self.parts_header
            && !self.confirmed(&path(&self.folder, self.next))?
        {
            return Err(
                "Маркер активации F-32 уже опубликован. Возобновите исходную публикацию.".into(),
            );
        }
        Ok(())
    }
    fn copy(&self, out: &mut impl Write) -> Result<(), String> {
        let mut input = open_regular(&self.source)?;
        input.seek(SeekFrom::Start(self.offset)).map_err(err)?;
        if let Some(header) = self.parts_header {
            return header.verify_payload(&mut input, out);
        }
        if transfer_snapshot(&mut input, out, self.reset)? != self.digest {
            return Err("Подготовленная копия общей базы изменилась.".into());
        }
        Ok(())
    }
    pub fn persist(&self, pending_folder: &Path) -> Result<(), String> {
        let parent = directory(pending_folder)?;
        separate(&self.folder, &parent)?;
        let journal = serde_json::to_vec(&Journal {
            folder: self.folder.clone(),
            generation: self.next,
            base: self.base,
            digest: self.digest,
            reset_missing: self.reset.is_some(),
            format: if self.activation {
                Some(JournalFormat::PartsActivation)
            } else if self.parts_reset_backup.is_some() {
                Some(JournalFormat::PartsReset)
            } else if self.replacement_backup.is_some() {
                Some(JournalFormat::PartsReplacement)
            } else {
                self.is_parts().then_some(JournalFormat::Parts)
            },
            parts_reset_backup: self.parts_reset_backup.clone(),
            replacement_backup: self.replacement_backup.clone(),
        })
        .map_err(err)?;
        let len = u32::try_from(journal.len()).map_err(err)?;
        let payload = fs::metadata(&self.source)
            .map_err(err)?
            .len()
            .checked_sub(self.offset)
            .ok_or("Коррупция подготовленной копии.")?;
        check_space(
            &parent,
            payload
                .checked_add(4 + u64::from(len))
                .ok_or("Файл слишком велик.")?,
        )?;
        let mut file = NamedTempFile::new_in(&parent).map_err(err)?;
        file.write_all(&len.to_le_bytes()).map_err(err)?;
        file.write_all(&journal).map_err(err)?;
        self.copy(file.as_file_mut())?;
        file.as_file().sync_all().map_err(err)?;
        match file
            .into_temp_path()
            .persist_noclobber(parent.join(PENDING))
        {
            Ok(()) => {
                #[cfg(unix)]
                File::open(&parent)
                    .and_then(|f| f.sync_all())
                    .map_err(err)?;
                Ok(())
            }
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                let prior = Self::resume(&self.folder, &parent)?;
                if prior.next == self.next
                    && prior.digest == self.digest
                    && prior.base == self.base
                    && prior.reset == self.reset
                    && prior.parts_header == self.parts_header
                    && prior.activation == self.activation
                    && prior.parts_reset_backup == self.parts_reset_backup
                    && prior.replacement_backup == self.replacement_backup
                {
                    Ok(())
                } else {
                    Err("Сначала завершите предыдущую публикацию.".into())
                }
            }
            Err(e) => Err(err(e.error)),
        }
    }
    pub fn resume(folder: &Path, pending_folder: &Path) -> Result<Self, String> {
        let parent = directory(pending_folder)?;
        let source = parent.join(PENDING);
        let mut file = open_regular(&source)?;
        let mut len = [0; 4];
        file.read_exact(&mut len).map_err(err)?;
        let len = u32::from_le_bytes(len) as usize;
        if len > 1024 * 1024 {
            return Err("Некорректная запись ожидающей публикации.".into());
        }
        let mut header = vec![0; len];
        file.read_exact(&mut header).map_err(err)?;
        let journal: Journal = serde_json::from_slice(&header).map_err(err)?;
        let parts = journal.format.is_some();
        let activation = matches!(journal.format, Some(JournalFormat::PartsActivation));
        let parts_reset = matches!(journal.format, Some(JournalFormat::PartsReset));
        if !folder.is_absolute()
            || journal.generation == 0
            || ((journal.generation == 1) != journal.base.is_none())
            || (journal.reset_missing && journal.generation == 1)
            || (parts
                && (journal.generation < if activation { 2 } else { 3 } || journal.reset_missing))
            || (parts_reset != journal.parts_reset_backup.is_some())
            || (matches!(journal.format, Some(JournalFormat::PartsReplacement))
                != journal.replacement_backup.is_some())
            || journal.replacement_backup.as_ref().is_some_and(|backup| {
                !backup.path.is_absolute()
                    || backup.verification.len() != 64
                    || !backup
                        .verification
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit())
            })
            || journal.parts_reset_backup.as_ref().is_some_and(|value| {
                value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
            || (journal.folder != folder
                && directory(folder).ok().as_ref() != Some(&journal.folder))
        {
            return Err("Ожидающая публикация относится к другой общей папке.".into());
        }
        separate(&journal.folder, &parent)?;
        let offset = file.stream_position().map_err(err)?;
        let reset = if journal.reset_missing {
            Some(ResetAnchor {
                generation: journal.generation - 1,
                digest: journal
                    .base
                    .ok_or("Не определена база ожидающего сброса.")?,
            })
        } else {
            None
        };
        let parts_header = if parts {
            Some(PartsHeader::new(
                journal.generation - 1,
                journal
                    .base
                    .ok_or("Не определена база ожидающей публикации F-32.")?,
                journal.digest,
            ))
        } else {
            None
        };
        if let Some(header) = parts_header {
            header.verify_payload(&mut file, &mut std::io::sink())?;
        } else if transfer_snapshot(&mut file, &mut std::io::sink(), reset)? != journal.digest {
            return Err("Неполная копия ожидающей публикации.".into());
        }
        Ok(Self {
            _scratch: None,
            folder: journal.folder,
            next: journal.generation,
            base: journal.base,
            digest: journal.digest,
            reset,
            parts_header,
            activation,
            parts_reset_backup: journal.parts_reset_backup,
            replacement_backup: journal.replacement_backup,
            source,
            offset,
        })
    }

    fn confirmed(&self, target: &Path) -> Result<bool, String> {
        match fs::symlink_metadata(target) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(err(e)),
            Ok(_) => {}
        }
        let mut file = open_regular(target)?;
        if let Some(expected) = self.parts_header {
            match SharedHeader::read(&mut file, self.next)? {
                SharedHeader::Parts(header) if header == expected => {
                    header.verify_payload(&mut file, &mut std::io::sink())?;
                    return Ok(true);
                }
                _ => {
                    return Err(
                        "Общая база изменилась. Обновите данные и повторите предпросмотр.".into(),
                    )
                }
            }
        }
        let (digest, reset) = snapshot_header(&mut file, self.next)?;
        if digest != self.digest || reset != self.reset {
            return Err("Общая база изменилась. Обновите данные и повторите предпросмотр.".into());
        }
        if transfer_snapshot(&mut file, &mut std::io::sink(), reset)? != self.digest {
            return Err("Контрольная сумма опубликованной базы не совпадает.".into());
        }
        Ok(true)
    }
    fn check_base(&self) -> Result<(), String> {
        if self.reset.is_some() {
            if head(&self.folder)? != 0 {
                return Err(
                    "Снимки общей базы снова доступны. Проверьте папку и повторите предпросмотр."
                        .into(),
                );
            }
        } else if self.is_parts() {
            if head(&self.folder)? != self.next - 1 {
                return Err("Исходное поколение общей базы изменилось.".into());
            }
            self.check_parts_base()?;
        } else if advertised(&self.folder, self.next - 1)? != self.base {
            return Err("Исходное поколение общей базы изменилось.".into());
        }
        Ok(())
    }
    fn check_parts_base(&self) -> Result<(), String> {
        if read_format_floor(&self.folder)?.is_none() {
            return Err("В общей папке отсутствует маркер активации F-32.".into());
        }
        let generation = self.next - 1;
        let mut file = open_regular(&path(&self.folder, generation))?;
        match SharedHeader::read(&mut file, generation)? {
            SharedHeader::Parts(header) if Some(header.digest) == self.base => {
                check_parts_lineage(&self.folder, header)?;
                header.verify_payload(&mut file, &mut std::io::sink())
            }
            _ => Err("Исходный снимок F-32 изменился.".into()),
        }
    }

    pub(super) fn publish_initial_empty(
        &self,
        save_admission: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let changed = "Для создания базы A/B нужна новая пустая папка. Выберите её ещё раз.";
        if self.next != 1
            || self.base.is_some()
            || self.reset.is_some()
            || self.is_parts()
            || fs::read_dir(&self.folder).map_err(err)?.next().is_some()
        {
            return Err(changed.into());
        }
        let _lock = lock_publication(&self.folder)?;
        for entry in fs::read_dir(&self.folder).map_err(err)? {
            if entry.map_err(err)?.file_name() != ".analiz-publication.lock" {
                return Err(changed.into());
            }
        }
        let staged = self.stage_snapshot()?;
        self.check_base()?;
        save_admission()?;
        self.finish_publication(staged, &path(&self.folder, 1))
    }

    pub fn publish(&self) -> Result<u64, String> {
        self.publish_with(|| Ok(()))
    }

    fn publish_with(
        &self,
        after_floor: impl FnOnce() -> Result<(), String>,
    ) -> Result<u64, String> {
        let _lock = lock_publication(&self.folder)?;
        let control = if let Some(state) = checkpoint::read(&self.folder)? {
            if !self.is_parts() {
                return Err("Публикация прежнего формата закрыта контрольной записью F-32.".into());
            }
            if (!self.activation || self.confirmed(&path(&self.folder, self.next))?)
                && self.acknowledged_by(&state)?
            {
                state.finish(&self.folder, self.parts_header)?;
                return Ok(self.next);
            }
            state.allows(self.parts_header)?;
            Some(state)
        } else {
            None
        };
        if self.activation {
            let published = self.publish_activation(after_floor)?;
            if let Some(state) = control {
                state.finish(&self.folder, self.parts_header)?;
            }
            return Ok(published);
        }
        if self.is_parts() {
            head(&self.folder)?;
            self.check_parts_base()?;
        } else if self.reset.is_none()
            && confirmed_digest(&self.folder, self.next - 1)? != self.base
        {
            return Err("Исходное поколение общей базы изменилось.".into());
        }
        let target = path(&self.folder, self.next);
        if self.confirmed(&target)? {
            return Ok(self.next);
        }
        let expected_head = if self.reset.is_some() {
            0
        } else {
            self.next - 1
        };
        let found = head(&self.folder)?;
        if found != expected_head {
            if self.confirmed(&target)?
                || (!self.is_parts()
                    && found > self.next
                    && retention::archived_digest(&self.folder, self.next)? == Some(self.digest))
            {
                return Ok(self.next);
            }
            return Err("Нарушена последовательность версий общей базы.".into());
        }
        let staged = self.stage_snapshot()?;
        self.check_base()?;
        if let Some(backup) = &self.replacement_backup {
            backup.verify()?;
        }
        self.finish_publication(staged, &target)?;
        if let Some(state) = control {
            state.finish(&self.folder, self.parts_header)?;
        }
        Ok(self.next)
    }

    fn check_activation_base(&self) -> Result<(), String> {
        let mut current = 0;
        scan_generations(&self.folder, true, |number| current = current.max(number))?;
        if current != self.next - 1 {
            return Err(
                "Общая база изменилась. Проверьте резерв и подтвердите активацию заново.".into(),
            );
        }
        let mut file = open_regular(&path(&self.folder, current))?;
        let (digest, reset) = snapshot_header(&mut file, current)?;
        if Some(digest) != self.base
            || transfer_snapshot(&mut file, &mut std::io::sink(), reset)? != digest
        {
            return Err("Исходный снимок активации F-32 изменился.".into());
        }
        Ok(())
    }

    fn publish_activation(
        &self,
        after_floor: impl FnOnce() -> Result<(), String>,
    ) -> Result<u64, String> {
        let expected = self
            .parts_header
            .ok_or("Ожидался заголовок активации F-32.")?;
        let target = path(&self.folder, self.next);
        let floor = read_format_floor(&self.folder)?;
        if floor.is_some_and(|floor| floor != expected) {
            return Err("Общая папка уже привязана к другой активации F-32.".into());
        }
        if self.confirmed(&target)? {
            if floor != Some(expected) {
                return Err("В общей папке отсутствует маркер активации F-32.".into());
            }
            head(&self.folder)?;
            return Ok(self.next);
        }
        self.check_activation_base()?;
        let staged = self.stage_snapshot()?;
        publish_format_floor(&self.folder, expected)?;
        after_floor()?;
        self.check_activation_base()?;
        self.finish_publication(staged, &target)?;
        Ok(self.next)
    }

    fn stage_snapshot(&self) -> Result<NamedTempFile, String> {
        let mut staged = NamedTempFile::new_in(&self.folder).map_err(err)?;
        if opened_file_path(staged.as_file())? != staged.path() {
            return Err("Расположение общей папки изменилось.".into());
        }
        if let Some(header) = self.parts_header {
            header.write(staged.as_file_mut())?;
        } else {
            staged
                .write_all(if self.reset.is_some() {
                    RESET_MAGIC
                } else {
                    MAGIC
                })
                .map_err(err)?;
            staged.write_all(&self.digest).map_err(err)?;
            if let Some(anchor) = self.reset {
                staged
                    .write_all(&anchor.generation.to_le_bytes())
                    .map_err(err)?;
                staged.write_all(&anchor.digest).map_err(err)?;
            }
        }
        self.copy(staged.as_file_mut())?;
        staged.as_file().sync_all().map_err(err)?;
        Ok(staged)
    }

    fn finish_publication(&self, staged: NamedTempFile, target: &Path) -> Result<(), String> {
        let staged = staged.into_temp_path();
        #[cfg(not(windows))]
        let persistence = staged
            .persist_noclobber(target)
            .map_err(|failure| failure.error);
        #[cfg(windows)]
        let persistence = if self.is_parts() {
            move_write_through(&staged, target)
        } else {
            staged
                .persist_noclobber(target)
                .map_err(|failure| failure.error)
        };
        if !self.confirmed(target)? {
            return Err(match persistence {
                Err(failure)=>format!("Не удалось подтвердить публикацию. Повторите отправку подготовленной копии: {failure}"),
                Ok(())=>"Общая папка не подтвердила публикацию. Повторите отправку подготовленной копии.".into()
            });
        }
        #[cfg(unix)]
        File::open(&self.folder)
            .and_then(|f| f.sync_all())
            .map_err(err)?;
        // The block index is optional and can refer only to a confirmed snapshot.
        if !self.is_parts()
            && blocks::publish_index(
                &self.folder,
                self.next,
                &self.digest,
                &self.source,
                self.offset,
            )
            .is_err()
        {
            eprintln!("Не удалось сохранить индекс блоков общей базы.");
        }
        Ok(())
    }
}
#[cfg(test)]
#[path = "tests/shared_folder_tests.rs"]
mod tests;
