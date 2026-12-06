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

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("epg-android-bridge")
        .invoke_handler(tauri::generate_handler![ping])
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
