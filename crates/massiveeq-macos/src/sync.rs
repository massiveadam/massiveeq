//! macOS sync requests with credentials supplied by the app Keychain.
use massiveeq_core::Storage;
use massiveeq_sync::{Http, RemoteError, StorageLocal, SyncError, SyncState};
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

pub fn handle(
    path: &str,
    request: &str,
    token: Option<&str>,
    mut store_token: impl FnMut(Option<&str>) -> Result<(), String>,
) -> String {
    let result = serde_json::from_str::<Request>(request)
        .map_err(|error| format!("invalid request: {error}"))
        .and_then(|request| run(Path::new(path), request, token, &mut store_token));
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

#[derive(Deserialize, serde::Serialize)]
struct Credential {
    server: String,
    email: String,
    token: String,
}

fn save(
    state: &SyncState,
    path: &Path,
    store_token: &mut impl FnMut(Option<&str>) -> Result<(), String>,
) -> Result<(), String> {
    let credential = state
        .token
        .as_ref()
        .zip(state.email.as_ref())
        .map(|(token, email)| {
            serde_json::to_string(&Credential {
                server: state.server.clone(),
                email: email.clone(),
                token: token.clone(),
            })
        })
        .transpose()
        .map_err(|e| e.to_string())?;
    store_token(credential.as_deref())?;
    let mut metadata = state.clone();
    metadata.token = None;
    metadata.save(path).map_err(|error| error.to_string())
}

fn run(
    path: &Path,
    request: Request,
    token: Option<&str>,
    store_token: &mut impl FnMut(Option<&str>) -> Result<(), String>,
) -> Result<Value, String> {
    let mut state = SyncState::load(path, "Mac");
    let legacy = state.token.take();
    // The complete configured service URL (including any path prefix) and
    // account must match. A bare Keychain secret has no trustworthy binding.
    state.token = token
        .and_then(|value| serde_json::from_str::<Credential>(value).ok())
        .filter(|c| {
            c.server == state.server
                && Some(&c.email) == state.email.as_ref()
                && !c.email.is_empty()
                && !c.token.is_empty()
        })
        .map(|c| c.token);
    if token.is_none() && state.email.is_some() {
        state.token = legacy.clone();
    }
    if massiveeq_sync::validate_server_url(&state.server).is_err() {
        state.sign_out();
    }
    if legacy.is_some() {
        save(&state, path, store_token)?;
    }
    match request {
        Request::Status => Ok(status(&state)),
        Request::SetServer { server } => {
            let server = server.trim().trim_end_matches('/').to_owned();
            if !server.starts_with("https://")
                || massiveeq_sync::validate_server_url(&server).is_err()
            {
                return Err("the server address must start with https://".into());
            }
            if server != state.server {
                state.sign_out();
                state.server = server;
                save(&state, path, store_token)?;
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
            save(&state, path, store_token)?;
            Ok(status(&state))
        }
        Request::Sync { device } => {
            state.device = device;
            let storage =
                Storage::new(path.to_owned(), path.to_owned()).map_err(|e| e.to_string())?;
            let mut remote = Http::new(&state.server, state.token.clone());
            let result = massiveeq_sync::sync(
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
            save(&state, path, store_token)?;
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
            save(&state, path, store_token)?;
            Ok(status(&state))
        }
        Request::DeleteAccount => {
            Http::new(&state.server, state.token.clone())
                .delete_account()
                .map_err(|e| e.to_string())?;
            state.sign_out();
            save(&state, path, store_token)?;
            Ok(status(&state))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "massiveeq-macos-sync-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn migrates_legacy_token_before_removing_it_from_disk() {
        let directory = Directory::new();
        let mut state = SyncState::new("Mac");
        state.email = Some("user@example.com".into());
        state.token = Some("legacy-credential".into());
        state.save(&directory.0).unwrap();
        let mut credential = None;
        let response = handle(directory.path(), r#"{"op":"status"}"#, None, |token| {
            assert_eq!(
                SyncState::load(&directory.0, "Mac").token.as_deref(),
                Some("legacy-credential")
            );
            credential = token.map(str::to_owned);
            Ok(())
        });
        assert!(
            serde_json::from_str::<Value>(&response).unwrap()["ok"]["signed_in"]
                .as_bool()
                .unwrap()
        );
        assert_eq!(
            serde_json::from_str::<Credential>(&credential.unwrap())
                .unwrap()
                .token,
            "legacy-credential"
        );
        assert!(SyncState::load(&directory.0, "Mac").token.is_none());
        assert!(
            !fs::read_to_string(SyncState::path(&directory.0))
                .unwrap()
                .contains("legacy-credential")
        );
    }

    #[test]
    fn failed_keychain_migration_preserves_the_existing_credential() {
        let directory = Directory::new();
        let mut state = SyncState::new("Mac");
        state.email = Some("user@example.com".into());
        state.token = Some("legacy-credential".into());
        state.save(&directory.0).unwrap();
        let response = handle(directory.path(), r#"{"op":"status"}"#, None, |_| {
            Err("Keychain unavailable".into())
        });
        assert!(serde_json::from_str::<Value>(&response).unwrap()["error"].is_string());
        assert_eq!(SyncState::load(&directory.0, "Mac").token, state.token);
    }

    #[test]
    fn loads_keychain_token_and_clears_it_on_server_change() {
        let directory = Directory::new();
        let mut state = SyncState::new("Mac");
        state.email = Some("user@example.com".into());
        let bound =
            json!({"server":state.server,"email":state.email,"token":"credential"}).to_string();
        let signed_in = |secret: &str| {
            let response = handle(
                directory.path(),
                r#"{"op":"status"}"#,
                Some(secret),
                |_| panic!(),
            );
            serde_json::from_str::<Value>(&response).unwrap()["ok"]["signed_in"] == true
        };
        assert!(!signed_in(&bound));
        state.save(&directory.0).unwrap();
        assert!(!signed_in("credential"));
        let mut other = state.clone();
        other.email = Some("other@example.com".into());
        other.save(&directory.0).unwrap();
        assert!(!signed_in(&bound));
        other.email = state.email.clone();
        other.server = "https://self.example.com".into();
        other.save(&directory.0).unwrap();
        assert!(!signed_in(&bound));
        state.save(&directory.0).unwrap();
        let status = handle(directory.path(), r#"{"op":"status"}"#, Some(&bound), |_| {
            panic!("status must not write credentials")
        });
        assert_eq!(
            serde_json::from_str::<Value>(&status).unwrap()["ok"]["signed_in"],
            true
        );
        let mut cleared = false;
        let response = handle(
            directory.path(),
            r#"{"op":"set_server","server":"https://example.org"}"#,
            Some(&bound),
            |token| {
                assert!(token.is_none());
                cleared = true;
                Ok(())
            },
        );
        assert!(cleared);
        assert_eq!(
            serde_json::from_str::<Value>(&response).unwrap()["ok"]["signed_in"],
            false
        );
        let state = SyncState::load(&directory.0, "Mac");
        assert!(state.token.is_none());
        assert_eq!(state.server, "https://example.org");
    }

    #[test]
    fn sign_out_removes_credentials_and_preserves_profiles() {
        let directory = Directory::new();
        fs::write(directory.0.join("state.json"), "local profile metadata").unwrap();
        let mut cleared = false;
        let response = handle(directory.path(), r#"{"op":"sign_out"}"#, None, |token| {
            cleared = token.is_none();
            Ok(())
        });
        assert!(cleared);
        assert_eq!(
            serde_json::from_str::<Value>(&response).unwrap()["ok"]["signed_in"],
            false
        );
        assert_eq!(
            fs::read_to_string(directory.0.join("state.json")).unwrap(),
            "local profile metadata"
        );
    }
}
