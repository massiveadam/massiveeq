//! The server's side, over HTTPS.
use crate::protocol::{Account, ChangesPage, PutProfile, RemoteProfile};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    #[error("signed out; sign in again")]
    Unauthorized,
    #[error("{0}")]
    Server(String),
    /// The server turned this request down for good (too large, malformed or
    /// not found); repeating it won't help.
    #[error("{0}")]
    Refused(String),
    #[error("could not reach the sync server: {0}")]
    Network(String),
}

pub enum PutOutcome {
    Written(RemoteProfile),
    /// The base revision was stale (or the id was taken): here is what is current.
    Conflict(Option<RemoteProfile>),
}

pub trait Remote {
    fn changes(&mut self, since: u64) -> Result<ChangesPage, RemoteError>;
    fn put(&mut self, id: &str, body: &PutProfile<'_>) -> Result<PutOutcome, RemoteError>;
    fn missing(&mut self, hashes: &[String]) -> Result<Vec<String>, RemoteError>;
    fn upload(&mut self, sha256: &str, bytes: &[u8]) -> Result<(), RemoteError>;
    fn download(&mut self, sha256: &str, size: u64) -> Result<Vec<u8>, RemoteError>;
}

pub struct Http {
    base: String,
    token: Option<String>,
    agent: ureq::Agent,
}

#[derive(Deserialize)]
struct ErrorBody {
    #[serde(default)]
    error: String,
    #[serde(default)]
    current: Option<RemoteProfile>,
}

#[derive(Deserialize)]
struct Missing {
    missing: Vec<String>,
}

#[derive(Deserialize)]
pub struct SignedIn {
    pub token: String,
    pub email: String,
}

impl Http {
    pub fn new(server: &str, token: Option<String>) -> Self {
        static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
        let agent = AGENT
            .get_or_init(|| {
                // ring rather than aws-lc-rs: it cross-compiles for Android with
                // just the NDK. It lacks the post-quantum key exchange; fine for
                // EQ profiles.
                #[allow(deprecated)]
                let provider = Arc::new(rustls::crypto::ring::default_provider());
                let tls = ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(provider)
                    .build();
                ureq::Agent::config_builder()
                    .tls_config(tls)
                    .timeout_global(Some(Duration::from_secs(60)))
                    .timeout_connect(Some(Duration::from_secs(10)))
                    .max_redirects(0)
                    .http_status_as_error(false)
                    .user_agent(concat!("MassiveEQ/", env!("CARGO_PKG_VERSION")))
                    .build()
                    .new_agent()
            })
            .clone();
        Self {
            base: server.trim_end_matches('/').to_owned(),
            token,
            agent,
        }
    }

    fn url(&self, path: &str) -> Result<String, RemoteError> {
        crate::validate_server_url(&self.base)
            .map_err(|message| RemoteError::Server(message.into()))?;
        Ok(format!("{}{path}", self.base))
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.token.as_deref().unwrap_or(""))
    }

    pub fn start_sign_in(&self, email: &str) -> Result<(), RemoteError> {
        let response = self
            .agent
            .post(&self.url("/v1/auth/start")?)
            .send_json(json!({ "email": email }))
            .map_err(network)?;
        check(response).map(|_| ())
    }

    pub fn finish_sign_in(
        &self,
        email: &str,
        code: &str,
        device: &str,
    ) -> Result<SignedIn, RemoteError> {
        let response = self
            .agent
            .post(&self.url("/v1/auth/verify")?)
            .send_json(json!({ "email": email, "code": code, "device": device }))
            .map_err(network)?;
        // A 401 here is a wrong or expired code, not an ended session: keep
        // the server's message.
        read_json(check_with(response, false)?)
    }

    pub fn sign_out(&self) -> Result<(), RemoteError> {
        let response = self
            .agent
            .post(&self.url("/v1/auth/logout")?)
            .header("Authorization", &self.auth())
            .send_empty()
            .map_err(network)?;
        check(response).map(|_| ())
    }

    pub fn account(&self) -> Result<Account, RemoteError> {
        let response = self
            .agent
            .get(&self.url("/v1/account")?)
            .header("Authorization", &self.auth())
            .call()
            .map_err(network)?;
        read_json(check(response)?)
    }

    pub fn delete_account(&self) -> Result<(), RemoteError> {
        let response = self
            .agent
            .delete(&self.url("/v1/account")?)
            .header("Authorization", &self.auth())
            .call()
            .map_err(network)?;
        check(response).map(|_| ())
    }
}

impl Remote for Http {
    fn changes(&mut self, since: u64) -> Result<ChangesPage, RemoteError> {
        let response = self
            .agent
            .get(&self.url(&format!("/v1/changes?since={since}"))?)
            .header("Authorization", &self.auth())
            .call()
            .map_err(network)?;
        read_json(check(response)?)
    }

    fn put(&mut self, id: &str, body: &PutProfile<'_>) -> Result<PutOutcome, RemoteError> {
        let response = self
            .agent
            .put(&self.url(&format!("/v1/profiles/{id}"))?)
            .header("Authorization", &self.auth())
            .send_json(body)
            .map_err(network)?;
        if response.status() == 409 {
            let body: ErrorBody = read_json(response)?;
            if body.error == "files missing" {
                return Err(RemoteError::Server(
                    "the server lost a profile file; sync again".into(),
                ));
            }
            return Ok(PutOutcome::Conflict(body.current));
        }
        Ok(PutOutcome::Written(read_json(check(response)?)?))
    }

    fn missing(&mut self, hashes: &[String]) -> Result<Vec<String>, RemoteError> {
        if hashes.is_empty() {
            return Ok(Vec::new());
        }
        let response = self
            .agent
            .post(&self.url("/v1/files/missing")?)
            .header("Authorization", &self.auth())
            .send_json(json!({ "sha256": hashes }))
            .map_err(network)?;
        Ok(read_json::<Missing>(check(response)?)?.missing)
    }

    fn upload(&mut self, sha256: &str, bytes: &[u8]) -> Result<(), RemoteError> {
        let response = self
            .agent
            .put(&self.url(&format!("/v1/files/{sha256}"))?)
            .header("Authorization", &self.auth())
            .header("Content-Type", "application/octet-stream")
            .send(bytes)
            .map_err(network)?;
        check(response).map(|_| ())
    }

    fn download(&mut self, sha256: &str, size: u64) -> Result<Vec<u8>, RemoteError> {
        let response = self
            .agent
            .get(&self.url(&format!("/v1/files/{sha256}"))?)
            .header("Authorization", &self.auth())
            .call()
            .map_err(network)?;
        let mut response = check(response)?;
        response
            .body_mut()
            .with_config()
            .limit(size + 1)
            .read_to_vec()
            .map_err(network)
    }
}

type Response = ureq::http::Response<ureq::Body>;

fn check(response: Response) -> Result<Response, RemoteError> {
    check_with(response, true)
}

fn check_with(response: Response, session: bool) -> Result<Response, RemoteError> {
    match response.status().as_u16() {
        200..=299 => Ok(response),
        401 if session => Err(RemoteError::Unauthorized),
        _ => {
            let status = response.status();
            let message = read_json::<ErrorBody>(response)
                .map(|body| body.error)
                .unwrap_or_default();
            let message = if message.is_empty() {
                format!("server error {status}")
            } else {
                message
            };
            Err(match status.as_u16() {
                400 | 404 | 413 => RemoteError::Refused(message),
                _ => RemoteError::Server(message),
            })
        }
    }
}

fn read_json<T: serde::de::DeserializeOwned>(mut response: Response) -> Result<T, RemoteError> {
    response
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_json()
        .map_err(|e| RemoteError::Server(format!("unexpected reply: {e}")))
}

fn network(error: ureq::Error) -> RemoteError {
    RemoteError::Network(error.to_string())
}
