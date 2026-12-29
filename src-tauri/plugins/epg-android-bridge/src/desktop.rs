use serde::de::DeserializeOwned;
use tauri::{plugin::PluginApi, AppHandle, Runtime};

use crate::models::*;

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

    pub fn keystore_encrypt(
        &self,
        _payload: KeystoreEncryptRequest,
    ) -> Result<KeystoreEncryptResponse, String> {
        Err("Android Keystore csak Androidon érhető el".to_string())
    }

    pub fn keystore_decrypt(
        &self,
        _payload: KeystoreDecryptRequest,
    ) -> Result<KeystoreDecryptResponse, String> {
        Err("Android Keystore csak Androidon érhető el".to_string())
    }

    pub fn open_oauth_custom_tab(
        &self,
        _payload: OpenOAuthCustomTabRequest,
    ) -> Result<OpenOAuthCustomTabResponse, String> {
        Ok(OpenOAuthCustomTabResponse { opened: false })
    }

    pub fn await_oauth_callback(&self) -> Result<OAuthCallbackResponse, String> {
        Ok(OAuthCallbackResponse {
            status: "cancelled".to_string(),
            url: None,
        })
    }

    pub fn cancel_oauth(&self) -> Result<(), String> {
        Ok(())
    }

    pub fn saf_save_text_file(
        &self,
        _payload: SafSaveTextFileRequest,
    ) -> Result<SafSaveTextFileResponse, String> {
        Err("SAF csak Androidon érhető el".to_string())
    }

    pub fn saf_read_text_file(
        &self,
        _payload: SafReadTextFileRequest,
    ) -> Result<SafReadTextFileResponse, String> {
        Err("SAF csak Androidon érhető el".to_string())
    }

    pub fn share_text_file(
        &self,
        _payload: ShareTextFileRequest,
    ) -> Result<ShareTextFileResponse, String> {
        Err("Share sheet csak Androidon érhető el".to_string())
    }

    pub fn saf_save_binary_file(
        &self,
        _payload: SafSaveBinaryFileRequest,
    ) -> Result<SafSaveTextFileResponse, String> {
        Err("SAF csak Androidon érhető el".to_string())
    }

    pub fn saf_read_binary_file(
        &self,
        _payload: SafReadTextFileRequest,
    ) -> Result<SafReadBinaryFileResponse, String> {
        Err("SAF csak Androidon érhető el".to_string())
    }

    pub fn share_binary_file(
        &self,
        _payload: ShareBinaryFileRequest,
    ) -> Result<ShareTextFileResponse, String> {
        Err("Share sheet csak Androidon érhető el".to_string())
    }

    pub fn configure_system_bars(
        &self,
        _payload: ConfigureSystemBarsRequest,
    ) -> Result<OkResponse, String> {
        Ok(OkResponse { ok: true })
    }

    pub fn move_task_to_back(&self) -> Result<OkResponse, String> {
        Ok(OkResponse { ok: true })
    }

    pub fn set_sync_wake_lock(&self, _payload: WakeLockRequest) -> Result<WakeLockResponse, String> {
        Ok(WakeLockResponse { active: false })
    }

    pub fn can_request_package_installs(&self) -> Result<CanInstallPackagesResponse, String> {
        Ok(CanInstallPackagesResponse { can_install: false })
    }

    pub fn open_unknown_sources_settings(&self) -> Result<OkResponse, String> {
        Ok(OkResponse { ok: false })
    }

    pub fn install_apk(&self, _payload: InstallApkRequest) -> Result<InstallApkResponse, String> {
        Err("APK telepítés csak Androidon érhető el".to_string())
    }
}
