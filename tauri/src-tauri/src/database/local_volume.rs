//! Local-only storage for staging and personal database work.
use super::{err, fs, Path};

pub fn check_local_cache(root: &Path) -> Result<(), String> {
    let _canonical = fs::canonicalize(root).map_err(err)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetVolumePathNameW(file: *const u16, volume: *mut u16, len: u32) -> i32;
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        let path: Vec<u16> = _canonical
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut volume = vec![0u16; 32768];
        if unsafe { GetVolumePathNameW(path.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) }
            == 0
        {
            return Err("Не удалось проверить локальный диск кэша общей базы.".into());
        }
        if !matches!(unsafe { GetDriveTypeW(volume.as_ptr()) }, 2 | 3 | 6) {
            return Err(
                "Кэш общей базы должен находиться на локальном диске компьютера, вне сетевых папок.".into()
            );
        }
    }
    Ok(())
}
