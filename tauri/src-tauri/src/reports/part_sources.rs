//! Source identity is shared by personal and shared daily reports.
use super::{Connection, Serialize};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartsSource {
    pub id: String,
    pub name: String,
}

impl PartsSource {
    pub(in crate::storage) fn list(conn: &Connection) -> rusqlite::Result<Vec<Self>> {
        let mut query =
            conn.prepare("SELECT id,name FROM main.report_data_sources ORDER BY slot")?;
        let rows = query.query_map([], |row| {
            Ok(Self {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        rows.collect()
    }
}

#[derive(Debug, Serialize)]
pub struct PersonalSourceRenameReceipt {
    pub revision: i64,
    pub sources: Vec<PartsSource>,
}
