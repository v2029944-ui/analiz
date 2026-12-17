//! Error contract shared by SQLite readers, workspace routing and the desktop bridge.
use rusqlite::ErrorCode;
use serde::{ser::SerializeStruct, Serialize, Serializer};
use std::fmt;

#[derive(Debug, PartialEq, Eq)]
pub enum AnalysisReadError {
    Cancelled,
    WorkspaceChanged,
    StaleRevision,
    Busy,
    InvalidFilter,
    Failed(String),
}

impl AnalysisReadError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::WorkspaceChanged => "workspace_changed",
            Self::StaleRevision => "stale_revision",
            Self::Busy => "busy",
            Self::InvalidFilter => "invalid_filter",
            Self::Failed(_) => "analysis_failed",
        }
    }
}

impl fmt::Display for AnalysisReadError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Cancelled => "Чтение аналитики отменено.",
            Self::WorkspaceChanged => {
                "Выбранная база изменилась. Обновите данные и повторите действие."
            }
            Self::StaleRevision => "Stale storage revision; refresh the selection.",
            Self::Busy => "База данных занята другой операцией. Повторите попытку.",
            Self::InvalidFilter => "Analysis filter absent, stale, unsealed, or wrong kind",
            Self::Failed(message) => message,
        })
    }
}

impl Serialize for AnalysisReadError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_struct("AnalysisReadError", 2)?;
        wire.serialize_field("code", self.code())?;
        wire.serialize_field("message", &self.to_string())?;
        wire.end()
    }
}

impl From<rusqlite::Error> for AnalysisReadError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::OperationInterrupted) => Self::Cancelled,
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Busy,
            _ => Self::Failed(error.to_string()),
        }
    }
}

impl From<String> for AnalysisReadError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<&str> for AnalysisReadError {
    fn from(message: &str) -> Self {
        Self::Failed(message.to_owned())
    }
}

impl From<AnalysisReadError> for String {
    fn from(error: AnalysisReadError) -> Self {
        error.to_string()
    }
}
