use crate::google::GoogleToken;
use crate::trakt::secret::{default_secret_store, protect_str, unprotect_str, SecretStore};
use crate::trakt::{now_epoch_secs, now_iso_utc};
use crate::AppState;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tauri::{Emitter, Manager};
#[cfg(not(target_os = "android"))]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(not(target_os = "android"))]
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};
use zeroize::Zeroizing;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GoogleAuthStartData {
    pub auth_url: String,
    pub port: u16,
    pub opened: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GoogleProfile {
    pub sub: Option<String>,
    pub email: String,
    pub name: String,
    pub picture: Option<String>,
}

pub struct PkceData {
    pub code_verifier: String,
    pub code_challenge: String,
}

#[derive(Deserialize)]
pub(crate) struct GoogleTokenResponse {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: i64,
    pub id_token: Option<String>,
}

#[derive(Deserialize)]
struct GoogleOAuthError {
    error: Option<String>,
}

pub enum CallbackOutcome {
    Code(String),
    OAuthError(String),
    Cancelled,
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn get_google_client_credentials(
    conn: &Connection,
    store: &dyn SecretStore,
) -> Result<(String, Zeroizing<String>), String> {
    let custom_id: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'google_client_id_override'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let custom_secret: Option<Zeroizing<String>> = conn
        .query_row(
            "SELECT client_secret_blob FROM google_auth WHERE id = 1",
            [],
            |r| r.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
        .and_then(|b| unprotect_str(store, &b).ok())
        .filter(|s| !s.trim().is_empty());

    let client_id = custom_id
        .or_else(|| {
            option_env!("GOOGLE_CLIENT_ID")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .ok_or_else(|| "GOOGLE_NOT_CONFIGURED".to_string())?;

    // Note: For Google "Desktop app" (installed) OAuth clients, the client secret embedded via
    // option_env!("GOOGLE_CLIENT_SECRET") is not a confidential secret; PKCE + loopback protect
    // the auth flow. Ensure Cloud Console grants only minimal scopes and monitor usage quotas.
    let client_secret = custom_secret
        .or_else(|| {
            option_env!("GOOGLE_CLIENT_SECRET")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| Zeroizing::new(s.to_string()))
        })
        .ok_or_else(|| "GOOGLE_NOT_CONFIGURED".to_string())?;

    Ok((client_id, client_secret))
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn get_google_android_client_id(conn: &Connection) -> Result<String, String> {
    let custom_id: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'google_android_client_id_override'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    custom_id
        .or_else(|| {
            option_env!("GOOGLE_ANDROID_CLIENT_ID")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .ok_or_else(|| "GOOGLE_NOT_CONFIGURED".to_string())
}

pub fn is_google_configured(conn: &Connection, store: &dyn SecretStore) -> bool {
    #[cfg(target_os = "android")]
    {
        let _ = store;
        get_google_android_client_id(conn).is_ok()
    }
    #[cfg(not(target_os = "android"))]
    {
        get_google_client_credentials(conn, store).is_ok()
    }
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn android_redirect_scheme_from_client_id(client_id: &str) -> Option<String> {
    let trimmed = client_id.trim();
    let suffix = ".apps.googleusercontent.com";
    let prefix = trimmed.strip_suffix(suffix)?;
    if prefix.is_empty() {
        return None;
    }
    Some(format!("com.googleusercontent.apps.{prefix}"))
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn parse_android_callback_url(
    callback_url: &str,
    expected_state: &str,
) -> Result<String, String> {
    let parsed = reqwest::Url::parse(callback_url)
        .map_err(|_| "Érvénytelen OAuth callback URL".to_string())?;

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut error: Option<String> = None;

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }

    if let Some(err) = error {
        return Err(format!("Google hozzáférés megtagadva: {err}"));
    }
    if state.as_deref() != Some(expected_state) {
        return Err("Érvénytelen OAuth state paraméter (CSRF ellenőrzés sikertelen)".into());
    }
    match code.filter(|c| !c.is_empty()) {
        Some(c) => Ok(c),
        None => Err("Hiányzó auth kód a callback kérésben".into()),
    }
}

pub fn generate_pkce() -> PkceData {
    let mut verifier_bytes = [0u8; 64];
    OsRng.fill_bytes(&mut verifier_bytes);
    let code_verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);

    let challenge_bytes = Sha256::digest(code_verifier.as_bytes());
    let code_challenge = URL_SAFE_NO_PAD.encode(challenge_bytes);

    PkceData {
        code_verifier,
        code_challenge,
    }
}

pub fn generate_state_nonce() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn parse_callback_target(
    request_target: &str,
    expected_state: &str,
) -> Option<Result<String, String>> {
    let parsed = reqwest::Url::parse(&format!("http://127.0.0.1{}", request_target)).ok()?;
    if parsed.path() != "/callback" {
        return None;
    }

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut error: Option<String> = None;

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }

    if let Some(err) = error {
        return Some(Err(format!("Google hozzáférés megtagadva: {err}")));
    }
    if state.as_deref() != Some(expected_state) {
        return Some(Err(
            "Érvénytelen OAuth state paraméter (CSRF ellenőrzés sikertelen)".into(),
        ));
    }
    match code.filter(|c| !c.is_empty()) {
        Some(c) => Some(Ok(c)),
        None => Some(Err("Hiányzó auth kód a callback kérésben".into())),
    }
}

#[cfg(not(target_os = "android"))]
async fn read_request_target(stream: &mut TcpStream) -> Option<String> {
    tokio::time::timeout(Duration::from_secs(3), async {
        let mut buf = Vec::with_capacity(1024);
        let mut tmp = [0u8; 1024];
        loop {
            if buf.len() >= 8192 {
                break;
            }
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            let take = n.min(8192 - buf.len());
            buf.extend_from_slice(&tmp[..take]);
            if buf.windows(2).any(|w| w == b"\r\n") || buf.contains(&b'\n') {
                break;
            }
        }
        if buf.is_empty() {
            return None;
        }
        let request = String::from_utf8_lossy(&buf);
        let first_line = request.lines().next()?;
        first_line.split_whitespace().nth(1).map(str::to_string)
    })
    .await
    .ok()
    .flatten()
}

#[cfg(not(target_os = "android"))]
async fn send_http_response(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(not(target_os = "android"))]
pub async fn start_loopback_server(
    expected_state: String,
    mut cancel_rx: watch::Receiver<bool>,
) -> Result<(u16, oneshot::Receiver<CallbackOutcome>), String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Nem sikerült loopback szervert indítani: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();

    let (result_tx, result_rx) = oneshot::channel::<CallbackOutcome>();
    let (conn_tx, mut conn_rx) = tokio::sync::mpsc::channel::<CallbackOutcome>(4);

    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                accept_res = listener.accept() => {
                    let Ok((mut stream, _)) = accept_res else {
                        break;
                    };
                    let conn_tx = conn_tx.clone();
                    let expected_state = expected_state.clone();
                    // Process each connection in its own short-lived task so speculative
                    // empty TCP preconnects never stall the real OAuth callback.
                    tauri::async_runtime::spawn(async move {
                        let Some(target) = read_request_target(&mut stream).await else {
                            return;
                        };
                        match parse_callback_target(&target, &expected_state) {
                            None => {
                                send_http_response(&mut stream, "404 Not Found", "Not Found").await;
                            }
                            Some(Ok(code)) => {
                                let html = "<!doctype html><html><head><meta charset=\"utf-8\"><title>EPG Viewer</title></head>\
                                    <body style=\"font-family:sans-serif;background:#181920;color:#fff;padding:40px;text-align:center\">\
                                    <h2>Sikeres Google bejelentkezés!</h2>\
                                    <p>Bezárhatja ezt a lapot, és visszatérhet az EPG Viewer alkalmazáshoz.</p></body></html>";
                                send_http_response(&mut stream, "200 OK", html).await;
                                let _ = conn_tx.send(CallbackOutcome::Code(code)).await;
                            }
                            Some(Err(err_msg)) => {
                                let html = "<!doctype html><html><head><meta charset=\"utf-8\"><title>EPG Viewer</title></head>\
                                    <body style=\"font-family:sans-serif;background:#181920;color:#fff;padding:40px;text-align:center\">\
                                    <h2>Bejelentkezés sikertelen</h2>\
                                    <p>Bezárhatja ezt a lapot, és újrapróbálhatja az EPG Viewer alkalmazásban.</p></body></html>";
                                send_http_response(&mut stream, "400 Bad Request", html).await;
                                let _ = conn_tx.send(CallbackOutcome::OAuthError(err_msg)).await;
                            }
                        }
                    });
                }
                Some(outcome) = conn_rx.recv() => {
                    let _ = result_tx.send(outcome);
                    break;
                }
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        let _ = result_tx.send(CallbackOutcome::Cancelled);
                        break;
                    }
                }
            }
        }
    });

    Ok((port, result_rx))
}

pub async fn cancel_google_auth(state: &AppState) {
    cancel_google_auth_with_app(state, None).await;
}

pub async fn cancel_google_auth_with_app(state: &AppState, app: Option<&tauri::AppHandle>) {
    let mut guard = state.google.auth_cancel.lock().await;
    if let Some(tx) = guard.take() {
        let _ = tx.send(true);
    }
    #[cfg(target_os = "android")]
    if let Some(app_handle) = app {
        use tauri_plugin_epg_android_bridge::EpgAndroidBridgeExt;
        let _ = app_handle.epg_android_bridge().cancel_oauth();
    }
    #[cfg(not(target_os = "android"))]
    let _ = app;
}

pub async fn start_google_auth(
    state: &AppState,
    app: tauri::AppHandle,
) -> Result<GoogleAuthStartData, String> {
    cancel_google_auth_with_app(state, Some(&app)).await;

    #[cfg(target_os = "android")]
    let client_id = state.run_ro(|conn| get_google_android_client_id(conn)).await?;

    #[cfg(not(target_os = "android"))]
    let (client_id, client_secret) = state
        .run_ro(|conn| {
            let store = default_secret_store();
            get_google_client_credentials(conn, store.as_ref())
        })
        .await?;

    let pkce = generate_pkce();
    let csrf_state = generate_state_nonce();

    let (cancel_tx, mut cancel_rx) = watch::channel(false);

    #[cfg(target_os = "android")]
    let (port, redirect_scheme, redirect_uri, result_rx_opt): (
        u16,
        String,
        String,
        Option<oneshot::Receiver<CallbackOutcome>>,
    ) = {
        let scheme = android_redirect_scheme_from_client_id(&client_id)
            .ok_or_else(|| "Érvénytelen GOOGLE_ANDROID_CLIENT_ID formátum".to_string())?;
        let uri = format!("{scheme}:/oauth2redirect");
        (0, scheme, uri, None)
    };

    #[cfg(not(target_os = "android"))]
    let (port, redirect_uri, result_rx) = {
        let (p, rx) = start_loopback_server(csrf_state.clone(), cancel_rx.clone()).await?;
        let uri = format!("http://127.0.0.1:{p}/callback");
        (p, uri, rx)
    };

    let scopes = [
        "openid",
        "https://www.googleapis.com/auth/userinfo.profile",
        "https://www.googleapis.com/auth/userinfo.email",
        "https://www.googleapis.com/auth/drive.appdata",
        "https://www.googleapis.com/auth/calendar.events",
        "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
    ]
    .join(" ");

    let auth_url = reqwest::Url::parse_with_params(
        "https://accounts.google.com/o/oauth2/v2/auth",
        &[
            ("client_id", client_id.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("response_type", "code"),
            ("scope", scopes.as_str()),
            ("code_challenge", pkce.code_challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent"),
            ("state", csrf_state.as_str()),
        ],
    )
    .map_err(|e| e.to_string())?
    .to_string();

    {
        let mut guard = state.google.auth_cancel.lock().await;
        *guard = Some(cancel_tx);
    }

    #[cfg(target_os = "android")]
    let open_res = {
        use tauri_plugin_epg_android_bridge::{
            models::OpenOAuthCustomTabRequest, EpgAndroidBridgeExt,
        };
        app.epg_android_bridge()
            .open_oauth_custom_tab(OpenOAuthCustomTabRequest {
                auth_url: auth_url.clone(),
                redirect_scheme,
            })
            .map(|r| r.opened)
            .unwrap_or(false)
    };

    #[cfg(not(target_os = "android"))]
    let open_res = tauri_plugin_opener::OpenerExt::opener(&app)
        .open_url(&auth_url, None::<&str>)
        .is_ok();

    let verifier = pkce.code_verifier;
    let app_handle = app.clone();
    let captured_client_id = client_id.clone();
    #[cfg(not(target_os = "android"))]
    let captured_client_secret = client_secret;

    #[cfg(target_os = "android")]
    let _ = result_rx_opt;
    #[cfg(not(target_os = "android"))]
    let _ = &mut cancel_rx;

    tauri::async_runtime::spawn(async move {
        let st = app_handle.state::<AppState>();

        #[cfg(target_os = "android")]
        let outcome = {
            use tauri_plugin_epg_android_bridge::EpgAndroidBridgeExt;
            let app_for_wait = app_handle.clone();
            let expected_state = csrf_state.clone();
            let wait_fut = tokio::task::spawn_blocking(move || {
                app_for_wait.epg_android_bridge().await_oauth_callback()
            });
            tokio::select! {
                res = tokio::time::timeout(Duration::from_secs(300), wait_fut) => {
                    match res {
                        Ok(Ok(Ok(cb))) => {
                            if cb.status == "callback" {
                                if let Some(url) = cb.url {
                                    match parse_android_callback_url(&url, &expected_state) {
                                        Ok(code) => CallbackOutcome::Code(code),
                                        Err(msg) => CallbackOutcome::OAuthError(msg),
                                    }
                                } else {
                                    CallbackOutcome::Cancelled
                                }
                            } else {
                                CallbackOutcome::Cancelled
                            }
                        }
                        Ok(Ok(Err(e))) => CallbackOutcome::OAuthError(e),
                        Ok(Err(e)) => CallbackOutcome::OAuthError(e.to_string()),
                        Err(_) => {
                            cancel_google_auth_with_app(st.inner(), Some(&app_handle)).await;
                            CallbackOutcome::OAuthError("google_login_timeout".to_string())
                        }
                    }
                }
                _ = cancel_rx.changed() => {
                    CallbackOutcome::Cancelled
                }
            }
        };

        #[cfg(not(target_os = "android"))]
        let outcome = match tokio::time::timeout(Duration::from_secs(300), result_rx).await {
            Ok(Ok(o)) => o,
            Ok(Err(_)) => CallbackOutcome::Cancelled,
            Err(_) => {
                cancel_google_auth(st.inner()).await;
                CallbackOutcome::OAuthError("google_login_timeout".to_string())
            }
        };

        {
            let mut guard = st.google.auth_cancel.lock().await;
            *guard = None;
        }

        match outcome {
            CallbackOutcome::Code(code) => {
                #[cfg(target_os = "android")]
                let exchange_res = exchange_code_for_tokens_with_creds(
                    st.inner(),
                    &code,
                    &verifier,
                    &redirect_uri,
                    &captured_client_id,
                    None,
                )
                .await;
                #[cfg(not(target_os = "android"))]
                let exchange_res = exchange_code_for_tokens_with_creds(
                    st.inner(),
                    &code,
                    &verifier,
                    &redirect_uri,
                    &captured_client_id,
                    Some(captured_client_secret.as_str()),
                )
                .await;

                match exchange_res {
                    Ok(tokens) => {
                        if let Err(e) = save_google_tokens(st.inner(), &tokens).await {
                            let _ = app_handle.emit(
                                "google-auth-state",
                                json!({ "status": "error", "message": e }),
                            );
                            return;
                        }
                        let profile = fetch_and_save_google_profile(st.inner()).await.ok();
                        let _ = app_handle.emit(
                            "google-auth-state",
                            json!({ "status": "ok", "profile": profile }),
                        );
                    }
                    Err(e) => {
                        let _ = app_handle.emit(
                            "google-auth-state",
                            json!({ "status": "error", "message": e }),
                        );
                    }
                }
            }
            CallbackOutcome::OAuthError(msg) => {
                let _ = app_handle.emit(
                    "google-auth-state",
                    json!({ "status": "error", "message": msg }),
                );
            }
            CallbackOutcome::Cancelled => {
                let _ = app_handle.emit("google-auth-state", json!({ "status": "cancelled" }));
            }
        }
    });

    Ok(GoogleAuthStartData {
        auth_url,
        port,
        opened: open_res,
    })
}

async fn exchange_code_for_tokens_with_creds(
    state: &AppState,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
    client_id: &str,
    client_secret: Option<&str>,
) -> Result<GoogleTokenResponse, String> {
    #[cfg(target_os = "android")]
    let resp = {
        let _ = client_secret;
        state
            .google
            .client
            .post("https://oauth2.googleapis.com/token")
            .form(&[
                ("code", code),
                ("client_id", client_id),
                ("redirect_uri", redirect_uri),
                ("grant_type", "authorization_code"),
                ("code_verifier", code_verifier),
            ])
            .send()
            .await
            .map_err(|e| format!("GOOGLE_OFFLINE: {e}"))?
    };

    #[cfg(not(target_os = "android"))]
    let resp = {
        let secret = client_secret.ok_or_else(|| "Hiányzó Google client secret".to_string())?;
        state
            .google
            .client
            .post("https://oauth2.googleapis.com/token")
            .form(&[
                ("code", code),
                ("client_id", client_id),
                ("client_secret", secret),
                ("redirect_uri", redirect_uri),
                ("grant_type", "authorization_code"),
                ("code_verifier", code_verifier),
            ])
            .send()
            .await
            .map_err(|e| format!("GOOGLE_OFFLINE: {e}"))?
    };

    if !resp.status().is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        return Err(format!("Token csere sikertelen: {err_body}"));
    }

    resp.json::<GoogleTokenResponse>()
        .await
        .map_err(|e| e.to_string())
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn save_google_tokens_in_conn(
    conn: &mut Connection,
    store: &dyn SecretStore,
    tokens: &GoogleTokenResponse,
) -> Result<GoogleToken, String> {
    let expires_at = now_epoch_secs() + tokens.expires_in - 60;
    let access_blob = protect_str(store, &tokens.access_token)?;

    let (refresh_plain, refresh_blob) = if let Some(ref rt) = tokens.refresh_token {
        (Zeroizing::new(rt.clone()), protect_str(store, rt)?)
    } else {
        let existing_blob: String = conn
            .query_row(
                "SELECT refresh_blob FROM google_auth WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .map_err(|_| "Hiányzó Google refresh token".to_string())?;
        let existing_plain = unprotect_str(store, &existing_blob)?;
        (existing_plain, existing_blob)
    };

    let id_sub = tokens.id_token.as_deref().and_then(extract_jwt_sub);
    let now = now_iso_utc();

    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO google_auth (id, access_blob, refresh_blob, client_secret_blob, expires_at, id_token_sub, created_at)
         VALUES (1, ?1, ?2, NULL, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET
            access_blob = excluded.access_blob,
            refresh_blob = excluded.refresh_blob,
            expires_at = excluded.expires_at,
            id_token_sub = COALESCE(excluded.id_token_sub, google_auth.id_token_sub),
            created_at = excluded.created_at",
        params![access_blob, refresh_blob, expires_at, id_sub, now],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;

    Ok(GoogleToken {
        access_token: Zeroizing::new(tokens.access_token.clone()),
        refresh_token: refresh_plain,
        expires_at,
    })
}

async fn load_google_tokens_async(state: &AppState) -> Result<Option<GoogleToken>, String> {
    let row: Option<(String, String, i64)> = state
        .run_ro(|conn| {
            Ok(conn
                .query_row(
                    "SELECT access_blob, refresh_blob, expires_at FROM google_auth WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .ok())
        })
        .await?;

    let Some((access_blob, refresh_blob, expires_at)) = row else {
        return Ok(None);
    };
    if access_blob.trim().is_empty() || refresh_blob.trim().is_empty() {
        return Ok(None);
    }

    let decoded = tokio::task::spawn_blocking(move || {
        let store = default_secret_store();
        match (
            unprotect_str(store.as_ref(), &access_blob),
            unprotect_str(store.as_ref(), &refresh_blob),
        ) {
            (Ok(access_token), Ok(refresh_token)) => Some(GoogleToken {
                access_token,
                refresh_token,
                expires_at,
            }),
            _ => None,
        }
    })
    .await
    .map_err(|e| e.to_string())?;

    if decoded.is_none() {
        let conn = state.db.lock().await;
        let _ = clear_google_tokens_in_conn(&conn);
        let _ = conn.execute("DELETE FROM google_sync_state", []);
        let _ = conn.execute("DELETE FROM google_calendar_events", []);
    }

    Ok(decoded)
}

async fn save_google_tokens_async(
    state: &AppState,
    tokens: &GoogleTokenResponse,
) -> Result<GoogleToken, String> {
    let expires_at = now_epoch_secs() + tokens.expires_in - 60;
    let existing_refresh_blob: Option<String> = if tokens.refresh_token.is_none() {
        state
            .run_ro(|conn| {
                Ok(conn
                    .query_row("SELECT refresh_blob FROM google_auth WHERE id = 1", [], |r| {
                        r.get::<_, String>(0)
                    })
                    .ok())
            })
            .await?
    } else {
        None
    };

    let access_plain = tokens.access_token.clone();
    let refresh_opt = tokens.refresh_token.clone();
    let (access_blob, refresh_blob, refresh_plain) = tokio::task::spawn_blocking(move || {
        let store = default_secret_store();
        let access_blob = protect_str(store.as_ref(), &access_plain)?;
        let (refresh_plain, refresh_blob) = if let Some(rt) = refresh_opt {
            let b = protect_str(store.as_ref(), &rt)?;
            (Zeroizing::new(rt), b)
        } else {
            let existing_blob =
                existing_refresh_blob.ok_or_else(|| "Hiányzó Google refresh token".to_string())?;
            let existing_plain = unprotect_str(store.as_ref(), &existing_blob)?;
            (existing_plain, existing_blob)
        };
        Ok::<_, String>((access_blob, refresh_blob, refresh_plain))
    })
    .await
    .map_err(|e| e.to_string())??;

    let id_sub = tokens.id_token.as_deref().and_then(extract_jwt_sub);
    let now = now_iso_utc();
    {
        let mut conn = state.db.lock().await;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO google_auth (id, access_blob, refresh_blob, client_secret_blob, expires_at, id_token_sub, created_at)
             VALUES (1, ?1, ?2, NULL, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                access_blob = excluded.access_blob,
                refresh_blob = excluded.refresh_blob,
                expires_at = excluded.expires_at,
                id_token_sub = COALESCE(excluded.id_token_sub, google_auth.id_token_sub),
                created_at = excluded.created_at",
            params![access_blob, refresh_blob, expires_at, id_sub, now],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
    }

    Ok(GoogleToken {
        access_token: Zeroizing::new(tokens.access_token.clone()),
        refresh_token: refresh_plain,
        expires_at,
    })
}

async fn save_google_tokens(state: &AppState, tokens: &GoogleTokenResponse) -> Result<(), String> {
    let mem_tok = save_google_tokens_async(state, tokens).await?;
    let mut guard = state.google.token.lock().await;
    *guard = Some(mem_tok);
    Ok(())
}

pub async fn fetch_and_save_google_profile(state: &AppState) -> Result<GoogleProfile, String> {
    let token = ensure_valid_google_token(state).await?;
    let resp = state
        .google
        .client
        .get("https://www.googleapis.com/oauth2/v3/userinfo")
        .bearer_auth(token.as_str())
        .send()
        .await
        .map_err(|e| format!("GOOGLE_OFFLINE: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Google profil lekérés sikertelen ({})", resp.status()));
    }

    let val: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let email = val["email"].as_str().unwrap_or("").to_string();
    let name = val["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if email.is_empty() {
                "Google User".to_string()
            } else {
                email.clone()
            }
        });
    let profile = GoogleProfile {
        sub: val["sub"].as_str().map(str::to_string),
        email,
        name,
        picture: val["picture"].as_str().map(str::to_string),
    };

    let json_str = serde_json::to_string(&profile).map_err(|e| e.to_string())?;
    let conn = state.db.lock().await;
    conn.execute(
        "INSERT INTO google_sync_state (key, value) VALUES ('profile_json', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![json_str],
    )
    .map_err(|e| e.to_string())?;

    Ok(profile)
}

fn extract_jwt_sub(id_token: &str) -> Option<String> {
    let payload_b64 = id_token.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    let val: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    val["sub"].as_str().map(str::to_string)
}

fn clear_google_tokens_in_conn(conn: &Connection) -> Result<(), String> {
    let has_custom_secret: bool = conn
        .query_row(
            "SELECT client_secret_blob IS NOT NULL AND TRIM(client_secret_blob) != '' FROM google_auth WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);

    if has_custom_secret {
        conn.execute(
            "UPDATE google_auth SET access_blob = '', refresh_blob = '', expires_at = 0, id_token_sub = NULL WHERE id = 1",
            [],
        )
        .map_err(|e| e.to_string())?;
    } else {
        conn.execute("DELETE FROM google_auth WHERE id = 1", [])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn load_google_tokens_from_db(
    conn: &Connection,
    store: &dyn SecretStore,
) -> Result<Option<GoogleToken>, String> {
    let row: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT access_blob, refresh_blob, expires_at FROM google_auth WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();

    let Some((access_blob, refresh_blob, expires_at)) = row else {
        return Ok(None);
    };
    if access_blob.trim().is_empty() || refresh_blob.trim().is_empty() {
        return Ok(None);
    }

    match (
        unprotect_str(store, &access_blob),
        unprotect_str(store, &refresh_blob),
    ) {
        (Ok(access_token), Ok(refresh_token)) => Ok(Some(GoogleToken {
            access_token,
            refresh_token,
            expires_at,
        })),
        _ => {
            // Unreadable DPAPI blob (e.g. DB moved to another Windows account/machine): clear cleanly.
            let _ = clear_google_tokens_in_conn(conn);
            let _ = conn.execute("DELETE FROM google_sync_state", []);
            let _ = conn.execute("DELETE FROM google_calendar_events", []);
            Ok(None)
        }
    }
}

pub async fn ensure_valid_google_token(state: &AppState) -> Result<Zeroizing<String>, String> {
    let mut guard = state.google.token.lock().await;
    if guard.is_none() {
        *guard = load_google_tokens_async(state).await?;
    }

    let Some(ref tok) = *guard else {
        return Err("GOOGLE_NOT_LOGGED_IN".to_string());
    };

    if tok.expires_at > now_epoch_secs() + 300 {
        return Ok(tok.access_token.clone());
    }

    refresh_token_locked(state, &mut guard).await
}

pub async fn force_refresh_google_token(
    state: &AppState,
    failed_access_token: &str,
) -> Result<Zeroizing<String>, String> {
    let mut guard = state.google.token.lock().await;
    if guard.is_none() {
        *guard = load_google_tokens_async(state).await?;
    }
    let Some(ref current) = *guard else {
        return Err("GOOGLE_NOT_LOGGED_IN".to_string());
    };
    if !failed_access_token.is_empty() && current.access_token.as_str() != failed_access_token {
        return Ok(current.access_token.clone());
    }
    refresh_token_locked(state, &mut guard).await
}

async fn refresh_token_locked(
    state: &AppState,
    guard: &mut Option<GoogleToken>,
) -> Result<Zeroizing<String>, String> {
    let refresh_token = match guard.as_ref() {
        Some(t) => t.refresh_token.clone(),
        None => return Err("GOOGLE_NOT_LOGGED_IN".to_string()),
    };

    #[cfg(target_os = "android")]
    let resp = {
        let client_id = state.run_ro(|conn| get_google_android_client_id(conn)).await?;
        state
            .google
            .client
            .post("https://oauth2.googleapis.com/token")
            .form(&[
                ("refresh_token", refresh_token.as_str()),
                ("client_id", client_id.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await
            .map_err(|e| format!("GOOGLE_OFFLINE: {e}"))?
    };

    #[cfg(not(target_os = "android"))]
    let resp = {
        let (client_id, client_secret) = state
            .run_ro(|conn| {
                let store = default_secret_store();
                get_google_client_credentials(conn, store.as_ref())
            })
            .await?;
        state
            .google
            .client
            .post("https://oauth2.googleapis.com/token")
            .form(&[
                ("refresh_token", refresh_token.as_str()),
                ("client_id", client_id.as_str()),
                ("client_secret", client_secret.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await
            .map_err(|e| format!("GOOGLE_OFFLINE: {e}"))?
    };

    let status = resp.status().as_u16();
    if status == 200 {
        let new_tokens: GoogleTokenResponse = resp.json().await.map_err(|e| e.to_string())?;
        let updated = save_google_tokens_async(state, &new_tokens).await?;
        let access = updated.access_token.clone();
        *guard = Some(updated);
        return Ok(access);
    }

    let body = resp.text().await.unwrap_or_default();
    let parsed_err = serde_json::from_str::<GoogleOAuthError>(&body).ok();
    let is_invalid_grant = status == 401
        || (status == 400
            && parsed_err.as_ref().and_then(|e| e.error.as_deref()) == Some("invalid_grant"));

    if is_invalid_grant {
        *guard = None;
        let conn = state.db.lock().await;
        let _ = clear_google_tokens_in_conn(&conn);
        let _ = conn.execute("DELETE FROM google_sync_state", []);
        return Err("GOOGLE_SESSION_EXPIRED".to_string());
    }

    Err(format!("Google token frissítés sikertelen ({status}): {body}"))
}

pub async fn google_logout(state: &AppState) -> Result<(), String> {
    cancel_google_auth(state).await;

    let token_to_revoke: Option<Zeroizing<String>> = {
        let mut guard = state.google.token.lock().await;
        if let Some(t) = guard.take() {
            Some(t.refresh_token)
        } else {
            load_google_tokens_async(state)
                .await
                .ok()
                .flatten()
                .map(|t| t.refresh_token)
        }
    };

    if let Some(tok) = token_to_revoke {
        let _ = state
            .google
            .client
            .post("https://oauth2.googleapis.com/revoke")
            .form(&[("token", tok.as_str())])
            .send()
            .await;
    }

    {
        let mut staged = state.google.staged_download.lock().await;
        *staged = None;
    }

    let conn = state.db.lock().await;
    clear_google_tokens_in_conn(&conn)?;
    let _ = conn.execute("DELETE FROM google_sync_state", []);
    let _ = conn.execute("DELETE FROM google_pending_actions", []);
    let _ = conn.execute("DELETE FROM google_http_cache", []);
    let _ = conn.execute("DELETE FROM google_calendar_events", []);
    Ok(())
}
