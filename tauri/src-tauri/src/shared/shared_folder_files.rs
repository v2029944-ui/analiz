//! Atomic publication of the policy, history and checkpoint in the shared folder.
use super::*;

pub(in crate::storage) fn sync_directory(folder: &Path) -> Result<(), String> {
    #[cfg(unix)]
    File::open(folder)
        .and_then(|file| file.sync_all())
        .map_err(err)?;
    #[cfg(not(unix))]
    let _ = folder;
    Ok(())
}

pub(in crate::storage) fn publish_file(temporary: NamedTempFile, target: &Path) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        temporary.persist(target).map_err(err)?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(existing: *const u16, replacement: *const u16, flags: u32) -> i32;
        }
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
        let temporary = temporary.into_temp_path();
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let from = wide(&temporary);
        let to = wide(target);
        // The temp file is in the same directory and has already been flushed.
        if unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(err(std::io::Error::last_os_error()));
        }
        let mut options = OpenOptions::new();
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        options
            .read(true)
            .write(true)
            .custom_flags(0x00200000)
            .share_mode(3);
        let file = options.open(target).map_err(err)?;
        let metadata = file.metadata().map_err(err)?;
        if !metadata.is_file()
            || metadata.file_attributes() & 0x400 != 0
            || opened_file_path(&file)? != target
        {
            return Err("Расположение файла истории очистки изменилось.".into());
        }
        file.sync_all().map_err(err)?;
    }
    sync_directory(target.parent().ok_or("Не найдена общая папка.")?)
}
