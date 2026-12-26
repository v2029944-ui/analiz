//! Local menu partition only. This is neither a capability nor a database ID
//! written into a backup. Ambiguous checkouts deliberately get no partition.
use super::{Connection, Storage};

#[cfg(windows)]
pub(super) fn physical_id(path: &std::path::Path, directory: bool) -> Option<[u32; 5]> {
    use std::os::windows::fs::OpenOptionsExt;
    // Attributes only. Open the final reparse point itself and reject it.
    let handle = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(0x02000000 | 0x00200000)
        .open(path)
        .ok()?;
    physical_handle(&handle, directory)
}

#[cfg(windows)]
pub(super) fn physical_handle(handle: &std::fs::File, directory: bool) -> Option<[u32; 5]> {
    let info = super::handle_information(handle).ok()?;
    if info.attributes & 0x400 != 0
        || (info.attributes & 0x10 != 0) != directory
        || (!directory && info.links != 1)
        || info.volume == 0
        || info.index == [0, 0]
        || info.times[..2] == [0, 0]
    {
        return None;
    }
    Some([
        info.volume,
        info.index[0],
        info.index[1],
        info.times[0],
        info.times[1],
    ])
}

impl Storage {
    #[cfg(windows)]
    pub(super) fn bind_report_presets(mut self, binding: Option<[u8; 32]>) -> Self {
        self.verified_preset_binding = binding;
        self
    }

    #[cfg(windows)]
    pub(super) fn matches_report_binding(&self, binding: Option<[u8; 32]>) -> bool {
        self.verified_preset_binding == binding
    }

    #[cfg(windows)]
    pub(super) fn report_preset_scope(&self, db: &Connection) -> Option<String> {
        use sha2::{Digest, Sha256};

        let mut digest = Sha256::new();
        digest.update(b"analiz/report-presets/windows/1\0");
        // Profile-local directory and file incarnations separate a restored
        // copy even if it contains an identical pair of source identities.
        // A verified V2 cache can be rebuilt in the same profile. Bind to
        // its parent, not the replaceable local projection directory.
        let profile = if self.parts_checkout {
            self.root.parent()?
        } else {
            &self.root
        };
        for word in physical_id(profile, true)? {
            digest.update(word.to_le_bytes());
        }
        if self.personal_parts_read_only {
            digest.update(b"personal\0");
            for word in physical_id(&self.db_path(), false)? {
                digest.update(word.to_le_bytes());
            }
        } else if self.parts_checkout {
            digest.update(b"shared\0");
            digest.update(self.verified_preset_binding?);
        } else {
            return None;
        }
        // Read immutable IDs inside the same snapshot as the organization
        // list. Names, edits, generations and session tokens are not keys.
        let mut statement = db
            .prepare("SELECT id FROM main.report_data_sources ORDER BY slot LIMIT 3")
            .ok()?;
        let ids = statement
            .query_map([], |row| row.get::<_, String>(0))
            .ok()?
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        if ids.len() != 2 || ids[0] == ids[1] {
            return None;
        }
        for id in ids {
            if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            digest.update(id.as_bytes());
        }
        Some(format!("{:x}", digest.finalize()))
    }

    #[cfg(not(windows))]
    pub(super) fn report_preset_scope(&self, _db: &Connection) -> Option<String> {
        None
    }
}
