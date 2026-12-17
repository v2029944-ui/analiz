//! Storage API shared by the desktop commands and the headless storage test harness.
//! Commands own the webview, while SQLite state and write guards stay in storage.
pub mod storage;
