//! Compatibility check for titles entering a shared database. It does not
//! validate or transform the title; older readers may reject a value even
//! when the new version accepts it. Keep this conservative for mixed versions.
/// Whether publishing this work title requires explicitly updating all peers.
pub fn shared_work_needs_updated_clients(work: &str) -> bool {
    const BREAKS: [char; 3] = ['\r', '\n', '\t'];
    if work.contains('\\') || (work.contains('/') && work.split(BREAKS).any(|line| line.trim_start().starts_with('/'))) {
        return true;
    }
    // This is only a compatibility notice. Match older readers' Unicode
    // case conversion, including the Kelvin sign, which lowercases to 'k'.
    let lower = work.to_lowercase();
    (work.contains('/') && work.split('/').any(|part| matches!(part.trim(), "." | "..")))
        || [":/", "://", ".xls", ".csv", ".pdf", "token", "password", "bearer", "secret=", ".json", ".zip", ".txt", ".db", ".sqlite", "api_key"]
            .iter().any(|p| lower.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_only_when_older_readers_can_reject() {
        for title in ["Датчики /МодельА/ Перепроверить,", "Труба D:110 мм", "Ремонт. № 2; (тест)", "Монтаж / демонтаж"] {
            assert!(!shared_work_needs_updated_clients(title), "{title:?}");
        }
        for title in [r"Монтаж \демонтаж", "Датчики\n/МодельА/\nПерепроверить,", "Сверка формата .xlsx", "Ремонт\n / демонтаж", "/МодельА/", "toKen=demo", "API_KEY"] {
            assert!(shared_work_needs_updated_clients(title), "{title:?}");
        }
    }
}
