//! Wire types shared with sync-server (docs/sync.md).
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    pub sha256: String,
    pub size: u64,
}

/// A profile as the server stores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteProfile {
    pub id: String,
    pub revision: u64,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub trim_db: f64,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub files: BTreeMap<String, FileRef>,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub device: String,
}

impl RemoteProfile {
    pub fn content(&self) -> Content {
        Content {
            name: self.name.clone(),
            trim_db: self.trim_db,
            text: self.text.clone(),
            files: self.files.clone(),
        }
    }
}

/// What a profile holds, wherever it lives. Its hash decides whether a side
/// changed since the last sync.
#[derive(Debug, Clone, PartialEq)]
pub struct Content {
    pub name: String,
    pub trim_db: f64,
    pub text: String,
    pub files: BTreeMap<String, FileRef>,
}

impl Content {
    pub fn hash(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.name.trim().as_bytes());
        hasher.update([0]);
        // Rounded so float formatting on either side never reads as an edit.
        hasher.update(format!("{:.4}", self.trim_db).as_bytes());
        hasher.update([0]);
        hasher.update(self.text.as_bytes());
        for (path, file) in &self.files {
            hasher.update([0]);
            hasher.update(path.as_bytes());
            hasher.update([0]);
            hasher.update(file.sha256.as_bytes());
        }
        hex(&hasher.finalize())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChangesPage {
    pub cursor: u64,
    #[serde(default)]
    pub more: bool,
    pub profiles: Vec<RemoteProfile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PutProfile<'a> {
    pub base_revision: u64,
    pub deleted: bool,
    pub name: &'a str,
    pub trim_db: f64,
    pub text: &'a str,
    pub files: &'a BTreeMap<String, FileRef>,
}

/// Account overview for settings screens.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub email: String,
    pub device: String,
    pub bytes: u64,
    pub profiles: u64,
    #[serde(default)]
    pub devices: Vec<DeviceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device: String,
    pub last_seen: u64,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
