//! Labels shared by settings, imported reports and snapshot validation.
use super::err;

const TOKEN: usize = 65536;

pub(super) fn label(s: &str) -> Result<(), String> {
    if s.len() > TOKEN || serde_json::to_string(s).map_err(err)?.len() > TOKEN + 2 {
        Err("Management string/raw token exceeds64KiB".into())
    } else {
        Ok(())
    }
}

pub(super) fn unified_normalized(input: &str) -> String {
    input
        .to_lowercase()
        .trim_end_matches(['.', ',', ';', ':'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
