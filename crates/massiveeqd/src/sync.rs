//! Optional account sync (docs/sync.md). The daemon owns the library, so it
//! runs sync: a few seconds after profile edits, about every 45 minutes when
//! idle, and on request (the editor asks when it opens). Network work runs off the async runtime, and the state lock is
//! taken only around each local read or write, never across a request.
use crate::{AppState, api::Service, refresh_locked};
use massiveeq_core::StorageError;
use massiveeq_sync::local::{Deleted, LocalProfile, delete_profile, read_all, write_profile};
use massiveeq_sync::{Content, Http, Local, RemoteError, Report, SyncError, SyncState};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{Mutex, Notify};

const DEBOUNCE: Duration = Duration::from_secs(5);
/// Idle check-in. Other devices' edits arrive within this, or at once on Sync now.
const INTERVAL: Duration = Duration::from_secs(45 * 60);
/// After a failed sync, wait this long, doubling up to MAX_BACKOFF.
const FIRST_BACKOFF: Duration = Duration::from_secs(5 * 60);
const MAX_BACKOFF: Duration = Duration::from_secs(6 * 60 * 60);

/// `base` give or take 20%, so devices don't all check in together.
fn jittered(base: Duration) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let factor = 0.8 + 0.4 * (f64::from(nanos % 1_000_000) / 1_000_000.0);
    base.mul_f64(factor)
}

#[derive(Clone)]
pub struct SyncHandle {
    inner: Arc<Inner>,
}

struct Inner {
    state: Arc<Mutex<AppState>>,
    config_dir: PathBuf,
    kick: Notify,
    /// One sync at a time.
    running: Mutex<()>,
    /// Bumped whenever sync changes local profiles; the editor watches it.
    generation: AtomicU64,
    connection: OnceLock<zbus::Connection>,
}

impl SyncHandle {
    pub fn new(state: Arc<Mutex<AppState>>, config_dir: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                state,
                config_dir,
                kick: Notify::new(),
                running: Mutex::new(()),
                generation: AtomicU64::new(0),
                connection: OnceLock::new(),
            }),
        }
    }

    pub fn set_connection(&self, connection: zbus::Connection) {
        let _ = self.inner.connection.set(connection);
    }

    /// Profiles changed here: sync soon.
    pub fn kick(&self) {
        self.inner.kick.notify_one();
    }

    pub fn generation(&self) -> u64 {
        self.inner.generation.load(Ordering::Relaxed)
    }

    pub fn load(&self) -> SyncState {
        SyncState::load(&self.inner.config_dir, &device_name())
    }

    pub fn save(&self, state: &SyncState) -> std::io::Result<()> {
        state.save(&self.inner.config_dir)
    }

    pub fn status(&self) -> serde_json::Value {
        let state = self.load();
        serde_json::json!({
            "signed_in": state.signed_in(),
            "email": state.email,
            "server": state.server,
            "device": device_name(),
            "last_sync": state.last_sync,
            "last_error": state.last_error,
            "generation": self.generation(),
        })
    }

    /// The background loop: sync at start, after edits, and when idle; back
    /// off after failures so an outage or a full server isn't hammered.
    pub fn spawn(&self) -> tokio::task::JoinHandle<()> {
        let handle = self.clone();
        tokio::spawn(async move {
            let mut backoff = FIRST_BACKOFF;
            loop {
                let wait = match handle.run().await {
                    Err(_) => {
                        let wait = jittered(backoff);
                        backoff = (backoff * 2).min(MAX_BACKOFF);
                        wait
                    }
                    Ok(_) => {
                        backoff = FIRST_BACKOFF;
                        jittered(INTERVAL)
                    }
                };
                tokio::select! {
                    _ = handle.inner.kick.notified() => {
                        // Let a burst of edits settle into one sync.
                        loop {
                            tokio::select! {
                                _ = handle.inner.kick.notified() => continue,
                                _ = tokio::time::sleep(DEBOUNCE) => break,
                            }
                        }
                    }
                    _ = tokio::time::sleep(wait) => {}
                }
            }
        })
    }

    /// One sync now, if signed in. Ok(None) when signed out.
    pub async fn run(&self) -> Result<Option<Report>, String> {
        let _running = self.inner.running.lock().await;
        let inner = self.inner.clone();
        let result = tokio::task::spawn_blocking(move || {
            let mut state = SyncState::load(&inner.config_dir, &device_name());
            if !state.signed_in() {
                return Ok(None);
            }
            state.device = device_name();
            let mut remote = Http::new(&state.server, state.token.clone());
            let mut local = DaemonLocal {
                state: inner.state.clone(),
            };
            let result = massiveeq_sync::sync(&mut state, &mut local, &mut remote);
            match &result {
                Ok(report) => {
                    state.last_sync = Some(now_ms());
                    state.last_error = report.problem();
                }
                Err(SyncError::Remote(RemoteError::Unauthorized)) => {
                    state.sign_out();
                    state.last_error = Some("signed out; sign in again".into());
                }
                Err(error) => state.last_error = Some(error.to_string()),
            }
            let _ = state.save(&inner.config_dir);
            result.map(Some).map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())?;

        // A later request can fail after earlier local commits.
        if result.is_err() || matches!(&result,Ok(Some(report)) if report.changed_local()) {
            {
                let mut state = self.inner.state.lock().await;
                let _ = refresh_locked(&mut state, false).await;
            }
            self.inner.generation.fetch_add(1, Ordering::Relaxed);
            self.notify("profiles").await;
        }
        self.notify("sync").await;
        result
    }

    async fn notify(&self, topic: &str) {
        let Some(connection) = self.inner.connection.get() else {
            return;
        };
        if let Ok(interface) = connection
            .object_server()
            .interface::<_, Service>("/org/massiveeq/Service1")
            .await
        {
            let _ = Service::changed(interface.signal_emitter(), topic).await;
        }
    }

    /// Runs blocking account calls (sign-in and the like) off the runtime.
    pub async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&SyncHandle) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let handle = self.clone();
        tokio::task::spawn_blocking(move || work(&handle))
            .await
            .map_err(|error| error.to_string())?
    }

    /// Like `blocking`, for calls that change the saved account (sign-in,
    /// sign-out, server change, deletion). Waits for a running sync, which
    /// saves the state it loaded and would otherwise undo the change.
    pub async fn exclusive<T: Send + 'static>(
        &self,
        work: impl FnOnce(&SyncHandle) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let _running = self.inner.running.lock().await;
        self.blocking(work).await
    }
}

/// The library as the daemon holds it in memory, locked per operation.
struct DaemonLocal {
    state: Arc<Mutex<AppState>>,
}

impl Local for DaemonLocal {
    fn profile(&mut self, id: &str) -> Result<Option<LocalProfile>, StorageError> {
        let state = self.state.blocking_lock();
        massiveeq_sync::local::read_profile(&state.storage, &state.library, id)
    }
    fn profiles(&mut self) -> Result<Vec<LocalProfile>, StorageError> {
        let state = self.state.blocking_lock();
        read_all(&state.storage, &state.library)
    }

    fn read_file(&mut self, id: &str, path: &str) -> Result<Vec<u8>, StorageError> {
        let state = self.state.blocking_lock();
        Ok(std::fs::read(state.storage.profile_dir(id).join(path))?)
    }

    // The hash check and the change happen under one lock, so an edit saved
    // over D-Bus while sync was downloading is never overwritten.
    fn write(
        &mut self,
        id: &str,
        expected: Option<&str>,
        content: &Content,
        files: &[massiveeq_sync::local::Blob],
    ) -> Result<Option<String>, StorageError> {
        let mut state = self.state.blocking_lock();
        let state = &mut *state;
        write_profile(
            &state.storage,
            &mut state.library,
            id,
            expected,
            content,
            files,
        )
    }

    fn delete(&mut self, id: &str, expected: &str) -> Result<Deleted, StorageError> {
        let mut state = self.state.blocking_lock();
        let state = &mut *state;
        delete_profile(&state.storage, &mut state.library, id, expected)
    }

    fn names(&mut self) -> Result<Vec<String>, StorageError> {
        let state = self.state.blocking_lock();
        Ok(state
            .library
            .profiles
            .values()
            .map(|p| p.name.clone())
            .collect())
    }
}

/// How this computer appears in the account's device list.
pub fn device_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Linux".to_owned())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
