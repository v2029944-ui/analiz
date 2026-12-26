//! Local, opt-in report designer. No path, access level or workbook capability
//! can be supplied by JavaScript. Only the desktop picker can issue a choice.
use crate::{
    storage::{
        managed::session::{ManagedReply, ManagedRequest, Session},
        shared_runtime::{Access, Runtime},
    },
    DataModel,
};
use std::{path::PathBuf, sync::Mutex};
use tauri::{Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

pub(crate) struct Designer {
    session: Mutex<Session>,
    #[cfg(feature = "ci-webview2")]
    fixtures: Option<PathBuf>,
}

impl Designer {
    pub(crate) fn new(
        directory: PathBuf,
        #[cfg(feature = "ci-webview2")] fixtures: Option<PathBuf>,
    ) -> Self {
        Self {
            session: Mutex::new(Session::new(directory)),
            #[cfg(feature = "ci-webview2")]
            fixtures,
        }
    }

    fn session(&self) -> Result<std::sync::MutexGuard<'_, Session>, String> {
        self.session.lock().map_err(|_| "Сеанс конструктора недоступен.".to_owned())
    }

    fn csv(&self, window: &WebviewWindow) -> Result<Option<PathBuf>, String> {
        #[cfg(feature = "ci-webview2")]
        if let Some(directory) = &self.fixtures {
            // No dialog in a hidden diagnostic window. Tests opt in by
            // preparing this one directory in the isolated smoke profile.
            let out = directory.join("output");
            return Ok(out.is_dir().then(|| out.join("report.csv")));
        }
        window.app_handle().dialog().file().set_parent(window)
            .set_title("Сохранить отчёт в новый файл CSV")
            .add_filter("Таблица CSV", &["csv"]).set_file_name("Отчёт.csv")
            .blocking_save_file().map(|file| file.into_path().map_err(|e| e.to_string())).transpose()
    }

    fn pick(&self, window: &WebviewWindow, folder: bool) -> Result<Option<PathBuf>, String> {
        #[cfg(feature = "ci-webview2")]
        if let Some(directory) = &self.fixtures {
            // Only the fixed test input under the validated smoke profile.
            return Ok(Some(if folder { directory.clone() } else { directory.join("single.xlsx") }));
        }
        let picker = window.app_handle().dialog().file().set_parent(window);
        let selected = if folder {
            picker.set_title("Папка с книгами отчёта").blocking_pick_folder()
        } else {
            picker.set_title("Книга для конструктора отчётов")
                .add_filter("Книги Excel", &["xlsx"]).blocking_pick_file()
        };
        selected.map(|file| file.into_path().map_err(|e| e.to_string())).transpose()
    }
}

#[tauri::command]
pub async fn native_managed_report(
    window: WebviewWindow,
    workspace_token: String,
    request: ManagedRequest,
) -> Result<ManagedReply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if window.label() != "main" || !window.state::<DataModel>().parts_only() {
            return Err("Конструктор доступен в главном окне личного профиля.".into());
        }
        let runtime = window.state::<Runtime>();
        runtime.desktop_route()?;
        let designer = window.state::<Designer>();
        let token = Some(workspace_token.as_str());
        let choice = if let ManagedRequest::Choose { stamp, folder } = &request {
            runtime.execute(token, Access::PersonalOnly, |_| designer.session()?.require_choice(stamp))?;
            // Do not hold a workspace or data lock over a native modal dialog.
            designer.pick(&window, *folder)?
        } else if let ManagedRequest::ChooseCsv { stamp, .. } = &request {
            runtime.execute(token, Access::PersonalOnly, |_| designer.session()?.require_output(stamp))?;
            designer.csv(&window)?
        } else { None };
        runtime.execute(token, Access::PersonalOnly, |_| {
            designer.session()?.call(&workspace_token, request, choice)
        })
    }).await.map_err(|e| e.to_string())?
}
