use serde::de::DeserializeOwned;
use tauri::{
    plugin::{PluginApi, PluginHandle},
    AppHandle, Runtime,
};

use crate::models::{PingRequest, PingResponse};

pub struct EpgAndroidBridge<R: Runtime>(PluginHandle<R>);

pub fn init<R: Runtime, C: DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<EpgAndroidBridge<R>, String> {
    api.register_android_plugin("hu.nrt.epgviewer.bridge", "EpgAndroidBridgePlugin")
        .map(EpgAndroidBridge)
        .map_err(|e| e.to_string())
}

impl<R: Runtime> EpgAndroidBridge<R> {
    pub fn ping(&self, payload: PingRequest) -> Result<PingResponse, String> {
        self.0
            .run_mobile_plugin("ping", payload)
            .map_err(|e| e.to_string())
    }
}
