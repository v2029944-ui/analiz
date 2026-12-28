//! Keep the updater IPC and its checked Update resource. Own the final install
//! call so it can be refused while a personal restore or switch is pending.
use crate::storage::AppRestoreLock;
use serde::Serialize;
use std::{error::Error, time::Duration};
use tauri::{
    http::{HeaderMap, HeaderName, HeaderValue},
    ipc::{Channel, Invoke},
    plugin::{Plugin, TauriPlugin},
    AppHandle, Manager, ResourceId, Runtime, Webview,
};
use tauri_plugin_updater::{Builder, Config, Update};

pub(crate) struct GuardedUpdater<R: Runtime>(TauriPlugin<R, Config>);

impl<R: Runtime> GuardedUpdater<R> {
    pub(crate) fn new(pubkey: &str) -> Self {
        Self(Builder::new().pubkey(pubkey).build())
    }
}

impl<R: Runtime> Plugin<R> for GuardedUpdater<R> {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn initialize(
        &mut self,
        app: &AppHandle<R>,
        config: serde_json::Value,
    ) -> Result<(), Box<dyn Error>> {
        self.0.initialize(app, config)
    }

    fn extend_api(&mut self, invoke: Invoke<R>) -> bool {
        match invoke.message.command() {
            "check" => self.0.extend_api(invoke),
            "download_and_install" => {
                let handler: fn(Invoke<R>) -> bool = tauri::generate_handler![download_and_install];
                handler(invoke)
            }
            // Keep every other install path closed even if a capability is added later.
            _ => false,
        }
    }
}

// Wire format of the pinned updater's progress channel. Its command module
// is private, while the checked Update resource and install API are public.
#[derive(Clone, Serialize)]
#[serde(tag = "event", content = "data")]
enum DownloadEvent {
    #[serde(rename_all = "camelCase")]
    Started {
        content_length: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    Progress {
        chunk_length: usize,
    },
    Finished,
}

#[tauri::command]
async fn download_and_install<R: Runtime>(
    webview: Webview<R>,
    rid: ResourceId,
    on_event: Channel<DownloadEvent>,
    headers: Option<Vec<(String, String)>>,
    timeout: Option<u64>,
    restart_after_install: Option<bool>,
) -> Result<(), String> {
    let mut update = (*webview
        .resources_table()
        .get::<Update>(rid)
        .map_err(|e| e.to_string())?)
    .clone();
    if let Some(headers) = headers {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            let name = name.parse::<HeaderName>().map_err(|e| e.to_string())?;
            let value = value.parse::<HeaderValue>().map_err(|e| e.to_string())?;
            map.append(name, value);
        }
        update.headers = map;
    }
    if let Some(timeout) = timeout {
        update.timeout = Some(Duration::from_millis(timeout));
    }
    if let Some(restart) = restart_after_install {
        update = update.restart_after_install(restart);
    }

    let app = webview.app_handle().clone();
    app.try_state::<AppRestoreLock>()
        .ok_or("Личный профиль ещё не открыт.")?
        .install_update(|| Ok(()))?;
    let bytes = download(&app, &update, on_event, timeout).await?;

    tauri::async_runtime::spawn_blocking(move || {
        let lease = app
            .try_state::<AppRestoreLock>()
            .ok_or("Личный профиль ещё не открыт.")?;
        lease.install_update(|| {
            #[cfg(feature = "ci-webview2")]
            if update.target == crate::personal_switch_smoke::UPDATER_TEST_TARGET {
                // A probe resource can never reach the platform installer.
                return crate::personal_switch_smoke::smoke_personal_update_install(
                    &app, &update, &bytes,
                );
            }
            update.install(bytes).map_err(|e| e.to_string())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn download<R: Runtime>(
    app: &AppHandle<R>,
    update: &Update,
    on_event: Channel<DownloadEvent>,
    timeout_ms: Option<u64>,
) -> Result<Vec<u8>, String> {
    #[cfg(feature = "ci-webview2")]
    if update.target == crate::personal_switch_smoke::UPDATER_TEST_TARGET {
        let app = app.clone();
        let update = update.clone();
        let bytes = tauri::async_runtime::spawn_blocking(move || {
            crate::personal_switch_smoke::download_personal_update_fixture(
                &app, &update, timeout_ms,
            )
        })
        .await
        .map_err(|error| error.to_string())??;
        let _ = on_event.send(DownloadEvent::Started {
            content_length: Some(bytes.len() as u64),
        });
        let _ = on_event.send(DownloadEvent::Progress {
            chunk_length: bytes.len(),
        });
        let _ = on_event.send(DownloadEvent::Finished);
        return Ok(bytes);
    }
    let _ = timeout_ms;
    if app.state::<crate::DataModel>().parts_only()
        && !crate::runtime_options::preview_asset(
            &update.current_version,
            &update.version,
            update.download_url.as_str(),
        )
    {
        return Err("Неверная версия или адрес установщика Preview.".into());
    }
    let mut first_chunk = true;
    update
        .download(
            |chunk_length, content_length| {
                if first_chunk {
                    first_chunk = false;
                    let _ = on_event.send(DownloadEvent::Started { content_length });
                }
                let _ = on_event.send(DownloadEvent::Progress { chunk_length });
            },
            || {
                let _ = on_event.send(DownloadEvent::Finished);
            },
        )
        .await
        .map_err(|e| e.to_string())
}
