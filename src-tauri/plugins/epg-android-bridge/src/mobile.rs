use serde::de::DeserializeOwned;
use tauri::{
    plugin::{PluginApi, PluginHandle},
    AppHandle, Runtime,
};

use crate::models::*;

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

    pub fn keystore_encrypt(
        &self,
        payload: KeystoreEncryptRequest,
    ) -> Result<KeystoreEncryptResponse, String> {
        self.0
            .run_mobile_plugin("keystoreEncrypt", payload)
            .map_err(|e| e.to_string())
    }

    pub fn keystore_decrypt(
        &self,
        payload: KeystoreDecryptRequest,
    ) -> Result<KeystoreDecryptResponse, String> {
        self.0
            .run_mobile_plugin("keystoreDecrypt", payload)
            .map_err(|e| e.to_string())
    }

    pub fn open_oauth_custom_tab(
        &self,
        payload: OpenOAuthCustomTabRequest,
    ) -> Result<OpenOAuthCustomTabResponse, String> {
        self.0
            .run_mobile_plugin("openOAuthCustomTab", payload)
            .map_err(|e| e.to_string())
    }

    pub fn await_oauth_callback(&self) -> Result<OAuthCallbackResponse, String> {
        self.0
            .run_mobile_plugin("awaitOAuthCallback", ())
            .map_err(|e| e.to_string())
    }

    pub fn cancel_oauth(&self) -> Result<(), String> {
        let _: serde_json::Value = self
            .0
            .run_mobile_plugin("cancelOAuth", ())
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn saf_save_text_file(
        &self,
        payload: SafSaveTextFileRequest,
    ) -> Result<SafSaveTextFileResponse, String> {
        self.0
            .run_mobile_plugin("safSaveTextFile", payload)
            .map_err(|e| e.to_string())
    }

    pub fn saf_read_text_file(
        &self,
        payload: SafReadTextFileRequest,
    ) -> Result<SafReadTextFileResponse, String> {
        self.0
            .run_mobile_plugin("safReadTextFile", payload)
            .map_err(|e| e.to_string())
    }

    pub fn share_text_file(
        &self,
        payload: ShareTextFileRequest,
    ) -> Result<ShareTextFileResponse, String> {
        self.0
            .run_mobile_plugin("shareTextFile", payload)
            .map_err(|e| e.to_string())
    }

    pub fn saf_save_binary_file(
        &self,
        payload: SafSaveBinaryFileRequest,
    ) -> Result<SafSaveTextFileResponse, String> {
        self.0
            .run_mobile_plugin("safSaveBinaryFile", payload)
            .map_err(|e| e.to_string())
    }

    pub fn saf_read_binary_file(
        &self,
        payload: SafReadTextFileRequest,
    ) -> Result<SafReadBinaryFileResponse, String> {
        self.0
            .run_mobile_plugin("safReadBinaryFile", payload)
            .map_err(|e| e.to_string())
    }

    pub fn share_binary_file(
        &self,
        payload: ShareBinaryFileRequest,
    ) -> Result<ShareTextFileResponse, String> {
        self.0
            .run_mobile_plugin("shareBinaryFile", payload)
            .map_err(|e| e.to_string())
    }

    pub fn configure_system_bars(
        &self,
        payload: ConfigureSystemBarsRequest,
    ) -> Result<OkResponse, String> {
        self.0
            .run_mobile_plugin("configureSystemBars", payload)
            .map_err(|e| e.to_string())
    }

    pub fn move_task_to_back(&self) -> Result<OkResponse, String> {
        self.0
            .run_mobile_plugin("moveTaskToBack", ())
            .map_err(|e| e.to_string())
    }

    pub fn set_sync_wake_lock(&self, payload: WakeLockRequest) -> Result<WakeLockResponse, String> {
        self.0
            .run_mobile_plugin("setSyncWakeLock", payload)
            .map_err(|e| e.to_string())
    }

    pub fn can_request_package_installs(&self) -> Result<CanInstallPackagesResponse, String> {
        self.0
            .run_mobile_plugin("canRequestPackageInstalls", ())
            .map_err(|e| e.to_string())
    }

    pub fn open_unknown_sources_settings(&self) -> Result<OkResponse, String> {
        self.0
            .run_mobile_plugin("openUnknownSourcesSettings", ())
            .map_err(|e| e.to_string())
    }

    pub fn install_apk(&self, payload: InstallApkRequest) -> Result<InstallApkResponse, String> {
        self.0
            .run_mobile_plugin("installApk", payload)
            .map_err(|e| e.to_string())
    }
}
