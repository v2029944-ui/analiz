//! Explicitly created report databases. Never upgrade an existing file on open.
mod registry;
mod workbook;
pub use workbook::{HeaderSample, SheetRef};
pub mod session;
mod database;
mod document;
mod contributions;
mod recovery;
mod parts;
pub mod exchange;
mod sum;
mod summary;
#[path = "exchange/report_csv.rs"]
mod report_csv;
mod import;
pub use import::{Action, Approvals, Peer, Preview};
pub use summary::{AnalysisOptions, ComparisonRule, DetailPage, ReportAnalysis};
pub use report_csv::{ReportBlock, ReportSheet};
pub use summary::{DivisionResult, Metrics, Query, Selection, Summary, Window};
pub use recovery::Receipt;
pub use document::{Binding, Period};
#[cfg(test)]
use document::Document;

pub use database::{Catalog, Snapshot, Stamp};
pub use registry::*;
#[cfg(test)]
use database::{APPLICATION_ID, FORMAT};
use sha2::{Digest, Sha256};
use serde::{Deserialize, Serialize};
type Result<T, E = String> = std::result::Result<T, E>;

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn encoded<T: Serialize>(value: &T, limit: usize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value).map_err(err)?;
    if bytes.len() > limit {
        return Err("Данные превышают допустимый размер. Разделите документ.".into());
    }
    Ok(bytes)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub index: u32,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub sheet: String,
    pub header: u32,
    pub start: u32,
    pub columns: Vec<Column>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RawRow {
    pub line: u32,
    pub division: String,
    pub work: String,
    pub values: Vec<Option<f64>>,
}

#[derive(Clone, Debug)]
pub struct Workbook {
    pub rows: Vec<RawRow>,
    pub digest: String,
}

#[cfg(test)]
mod tests;
