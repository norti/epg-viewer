use tauri::{
    plugin::{Builder, TauriPlugin},
    AppHandle, Manager, Runtime,
};

#[cfg(desktop)]
mod desktop;
#[cfg(mobile)]
mod mobile;
pub mod models;

#[cfg(desktop)]
use desktop::EpgAndroidBridge;
#[cfg(mobile)]
use mobile::EpgAndroidBridge;

pub trait EpgAndroidBridgeExt<R: Runtime> {
    fn epg_android_bridge(&self) -> &EpgAndroidBridge<R>;
}

impl<R: Runtime, T: Manager<R>> EpgAndroidBridgeExt<R> for T {
    fn epg_android_bridge(&self) -> &EpgAndroidBridge<R> {
        self.state::<EpgAndroidBridge<R>>().inner()
    }
}

#[tauri::command]
async fn ping<R: Runtime>(
    app: AppHandle<R>,
    payload: models::PingRequest,
) -> Result<models::PingResponse, String> {
    app.epg_android_bridge().ping(payload)
}

#[tauri::command]
async fn saf_save_text_file<R: Runtime>(
    app: AppHandle<R>,
    payload: models::SafSaveTextFileRequest,
) -> Result<models::SafSaveTextFileResponse, String> {
    tauri::async_runtime::spawn_blocking(move || app.epg_android_bridge().saf_save_text_file(payload))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn saf_read_text_file<R: Runtime>(
    app: AppHandle<R>,
    payload: models::SafReadTextFileRequest,
) -> Result<models::SafReadTextFileResponse, String> {
    tauri::async_runtime::spawn_blocking(move || app.epg_android_bridge().saf_read_text_file(payload))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn share_text_file<R: Runtime>(
    app: AppHandle<R>,
    payload: models::ShareTextFileRequest,
) -> Result<models::ShareTextFileResponse, String> {
    tauri::async_runtime::spawn_blocking(move || app.epg_android_bridge().share_text_file(payload))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn saf_save_binary_file<R: Runtime>(
    app: AppHandle<R>,
    payload: models::SafSaveBinaryFileRequest,
) -> Result<models::SafSaveTextFileResponse, String> {
    tauri::async_runtime::spawn_blocking(move || app.epg_android_bridge().saf_save_binary_file(payload))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn saf_read_binary_file<R: Runtime>(
    app: AppHandle<R>,
    payload: models::SafReadTextFileRequest,
) -> Result<models::SafReadBinaryFileResponse, String> {
    tauri::async_runtime::spawn_blocking(move || app.epg_android_bridge().saf_read_binary_file(payload))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn share_binary_file<R: Runtime>(
    app: AppHandle<R>,
    payload: models::ShareBinaryFileRequest,
) -> Result<models::ShareTextFileResponse, String> {
    tauri::async_runtime::spawn_blocking(move || app.epg_android_bridge().share_binary_file(payload))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn configure_system_bars<R: Runtime>(
    app: AppHandle<R>,
    payload: models::ConfigureSystemBarsRequest,
) -> Result<models::OkResponse, String> {
    app.epg_android_bridge().configure_system_bars(payload)
}

#[tauri::command]
async fn move_task_to_back<R: Runtime>(app: AppHandle<R>) -> Result<models::OkResponse, String> {
    app.epg_android_bridge().move_task_to_back()
}

#[tauri::command]
async fn set_sync_wake_lock<R: Runtime>(
    app: AppHandle<R>,
    payload: models::WakeLockRequest,
) -> Result<models::WakeLockResponse, String> {
    app.epg_android_bridge().set_sync_wake_lock(payload)
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("epg-android-bridge")
        .invoke_handler(tauri::generate_handler![
            ping,
            saf_save_text_file,
            saf_read_text_file,
            share_text_file,
            saf_save_binary_file,
            saf_read_binary_file,
            share_binary_file,
            configure_system_bars,
            move_task_to_back,
            set_sync_wake_lock,
        ])
        .setup(|app, api| {
            #[cfg(mobile)]
            let bridge = mobile::init(app, api)?;
            #[cfg(desktop)]
            let bridge = desktop::init(app, api)?;
            app.manage(bridge);
            Ok(())
        })
        .build()
}
