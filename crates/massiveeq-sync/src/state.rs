//! The client's record of what it last agreed with the server: sync.json in
//! the config directory, beside state.json.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_SERVER: &str = "https://sync.massiveeq.org";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Known {
    /// The server revision this device last saw.
    pub revision: u64,
    /// The content hash both sides agreed on; None after a delete.
    pub hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncState {
    pub server: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub cursor: u64,
    #[serde(default)]
    pub profiles: BTreeMap<String, Known>,
    /// Milliseconds since the epoch of the last finished sync.
    #[serde(default)]
    pub last_sync: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
}

impl SyncState {
    pub fn new(device: impl Into<String>) -> Self {
        Self {
            server: DEFAULT_SERVER.to_owned(),
            email: None,
            token: None,
            device: device.into(),
            cursor: 0,
            profiles: BTreeMap::new(),
            last_sync: None,
            last_error: None,
        }
    }

    pub fn path(config_dir: &Path) -> PathBuf {
        config_dir.join("sync.json")
    }

    /// Reads sync.json, or a signed-out state when there is none.
    pub fn load(config_dir: &Path, device: &str) -> Self {
        fs::read(Self::path(config_dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .unwrap_or_else(|| Self::new(device))
    }

    /// Writes atomically, readable only by the owner: it holds the token.
    pub fn save(&self, config_dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(config_dir)?;
        let mut temp = tempfile_in(config_dir)?;
        temp.1
            .write_all(&serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        temp.1.sync_all()?;
        drop(temp.1);
        fs::rename(&temp.0, Self::path(config_dir))
    }

    pub fn signed_in(&self) -> bool {
        self.token.is_some()
    }

    /// Forget the account and everything agreed with it; local profiles stay.
    pub fn sign_out(&mut self) {
        self.email = None;
        self.token = None;
        self.cursor = 0;
        self.profiles.clear();
        self.last_sync = None;
        self.last_error = None;
    }
}

fn tempfile_in(dir: &Path) -> std::io::Result<(PathBuf, fs::File)> {
    let path = dir.join(format!(".sync.json.{}", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&path)?;
    Ok((path, file))
}
