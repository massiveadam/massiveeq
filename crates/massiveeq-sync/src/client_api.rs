//! Account sync requests shared by the Mac and Android app bridges.
//! Callers serialize these requests with local library writes.
use crate::{Http, RemoteError, StorageLocal, SyncError, SyncState};
use massiveeq_core::Storage;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Status,
    SetServer {
        server: String,
    },
    StartSignIn {
        email: String,
    },
    FinishSignIn {
        email: String,
        code: String,
        device: String,
    },
    Sync {
        device: String,
    },
    Account,
    SignOut,
    DeleteAccount,
}

pub fn handle(data_dir: &str, config_dir: &str, device: &str, request: &str) -> String {
    let result = serde_json::from_str::<Request>(request)
        .map_err(|error| format!("invalid request: {error}"))
        .and_then(|request| run(Path::new(data_dir), Path::new(config_dir), device, request));
    match result {
        Ok(value) => json!({ "ok": value }).to_string(),
        Err(error) => json!({ "error": error }).to_string(),
    }
}

fn status(state: &SyncState) -> Value {
    json!({
        "signed_in": state.signed_in(),
        "email": state.email,
        "server": state.server,
        "last_sync": state.last_sync,
        "last_error": state.last_error,
    })
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn run(
    data_dir: &Path,
    config_dir: &Path,
    default_device: &str,
    request: Request,
) -> Result<Value, String> {
    let mut state = SyncState::load(config_dir, default_device);
    let save = |state: &SyncState| state.save(config_dir).map_err(|e| e.to_string());
    match request {
        Request::Status => Ok(status(&state)),
        Request::SetServer { server } => {
            let server = server.trim().trim_end_matches('/').to_owned();
            crate::validate_server_url(&server).map_err(str::to_owned)?;
            if server != state.server {
                state.sign_out();
                state.server = server;
                save(&state)?;
            }
            Ok(status(&state))
        }
        Request::StartSignIn { email } => {
            Http::new(&state.server, None)
                .start_sign_in(email.trim())
                .map_err(|e| e.to_string())?;
            Ok(json!(true))
        }
        Request::FinishSignIn {
            email,
            code,
            device,
        } => {
            let signed = Http::new(&state.server, None)
                .finish_sign_in(email.trim(), code.trim(), &device)
                .map_err(|e| e.to_string())?;
            state.sign_out();
            state.email = Some(signed.email);
            state.token = Some(signed.token);
            state.device = device;
            save(&state)?;
            Ok(status(&state))
        }
        Request::Sync { device } => {
            state.device = device;
            let storage = Storage::new(data_dir.to_owned(), config_dir.to_owned())
                .map_err(|e| e.to_string())?;
            let mut remote = Http::new(&state.server, state.token.clone());
            let result = crate::sync(
                &mut state,
                &mut StorageLocal { storage: &storage },
                &mut remote,
            );
            match &result {
                Ok(report) => {
                    state.last_sync = Some(now_ms());
                    state.last_error = report.problem();
                }
                Err(SyncError::Remote(RemoteError::Unauthorized)) => {
                    // The session ended elsewhere: sign out here too.
                    state.sign_out();
                    state.last_error = Some("signed out; sign in again".into());
                }
                Err(error) => state.last_error = Some(error.to_string()),
            }
            save(&state)?;
            let report = result.map_err(|e| e.to_string())?;
            Ok(
                json!({ "report": report, "changed": report.changed_local(), "status": status(&state) }),
            )
        }
        Request::Account => {
            let account = Http::new(&state.server, state.token.clone())
                .account()
                .map_err(|e| e.to_string())?;
            serde_json::to_value(account).map_err(|e| e.to_string())
        }
        Request::SignOut => {
            if state.signed_in() {
                // Best effort: signing out here must work offline too.
                let _ = Http::new(&state.server, state.token.clone()).sign_out();
            }
            state.sign_out();
            save(&state)?;
            Ok(status(&state))
        }
        Request::DeleteAccount => {
            Http::new(&state.server, state.token.clone())
                .delete_account()
                .map_err(|e| e.to_string())?;
            state.sign_out();
            save(&state)?;
            Ok(status(&state))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_setting_uses_the_shared_validation_message() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let config = temp.path().join("config");
        let request = json!({ "op": "set_server", "server": "http://example.com" });
        let response: Value = serde_json::from_str(&handle(
            data.to_str().unwrap(),
            config.to_str().unwrap(),
            "test",
            &request.to_string(),
        ))
        .unwrap();
        assert_eq!(response["error"], crate::SERVER_URL_ERROR);
        assert!(!config.exists());
        let request = json!({ "op": "set_server", "server": "http://localhost:8787" });
        let response: Value = serde_json::from_str(&handle(
            data.to_str().unwrap(),
            config.to_str().unwrap(),
            "test",
            &request.to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"]["server"], "http://localhost:8787");
    }
}
