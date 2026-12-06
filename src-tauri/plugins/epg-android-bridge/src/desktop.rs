use serde::de::DeserializeOwned;
use tauri::{plugin::PluginApi, AppHandle, Runtime};

use crate::models::{PingRequest, PingResponse};

pub struct EpgAndroidBridge<R: Runtime>(#[allow(dead_code)] AppHandle<R>);

pub fn init<R: Runtime, C: DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<EpgAndroidBridge<R>, String> {
    Ok(EpgAndroidBridge(app.clone()))
}

impl<R: Runtime> EpgAndroidBridge<R> {
    pub fn ping(&self, payload: PingRequest) -> Result<PingResponse, String> {
        Ok(PingResponse {
            value: payload.value,
        })
    }
}
