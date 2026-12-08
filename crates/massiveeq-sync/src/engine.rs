//! One sync pass: pull remote changes, push local ones (docs/sync.md).
use crate::local::{Local, LocalProfile};
use crate::protocol::{Content, PutProfile, RemoteProfile, sha256_hex};
use crate::remote::{PutOutcome, Remote, RemoteError};
use crate::state::{Known, SyncState};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Remote(#[from] RemoteError),
    #[error("profile storage: {0}")]
    Storage(#[from] massiveeq_core::StorageError),
    #[error("not signed in")]
    SignedOut,
    #[error("downloaded file {0} did not match its hash")]
    Corrupt(String),
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Report {
    /// Profiles created, changed or deleted here from the server.
    pub pulled: usize,
    /// Profiles sent to the server.
    pub pushed: usize,
    /// Profiles edited on both sides; the other side's version was kept as a copy.
    pub conflicts: usize,
}

impl Report {
    pub fn changed_local(&self) -> bool {
        self.pulled > 0 || self.conflicts > 0
    }
}

/// Runs one full sync. `state` is updated as it goes; the caller saves it
/// (also after an error, so finished steps are not repeated).
pub fn sync(
    state: &mut SyncState,
    local: &mut dyn Local,
    remote: &mut dyn Remote,
) -> Result<Report, SyncError> {
    if !state.signed_in() {
        return Err(SyncError::SignedOut);
    }
    let mut report = Report::default();
    // A conflict on push means someone else wrote first: pull and try again.
    for _ in 0..4 {
        pull(state, local, remote, &mut report)?;
        if push(state, local, remote, &mut report)? {
            return Ok(report);
        }
    }
    Ok(report)
}

fn pull(
    state: &mut SyncState,
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    report: &mut Report,
) -> Result<(), SyncError> {
    loop {
        let page = remote.changes(state.cursor)?;
        for profile in &page.profiles {
            apply_remote(state, local, remote, profile, report)?;
        }
        state.cursor = state.cursor.max(page.cursor);
        if !page.more || page.profiles.is_empty() {
            return Ok(());
        }
    }
}

/// Brings one remote profile into the device, keeping local edits.
fn apply_remote(
    state: &mut SyncState,
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    profile: &RemoteProfile,
    report: &mut Report,
) -> Result<(), SyncError> {
    let known = state.profiles.get(&profile.id).cloned();
    if known
        .as_ref()
        .is_some_and(|k| k.revision >= profile.revision)
    {
        return Ok(());
    }
    let here = local.profiles()?.into_iter().find(|p| p.id == profile.id);
    let local_hash = here.as_ref().map(|p| p.content.hash());
    let changed_here = match (&local_hash, &known) {
        (Some(hash), Some(k)) => k.hash.as_ref() != Some(hash),
        (Some(_), None) => true,
        (None, Some(k)) => k.hash.is_some(), // deleted here since the last sync
        (None, None) => false,
    };

    if profile.deleted {
        if changed_here {
            // Edited here, deleted there: keep the edit; push will restore it.
            let hash = known.and_then(|k| k.hash);
            state.profiles.insert(
                profile.id.clone(),
                Known {
                    revision: profile.revision,
                    hash,
                },
            );
            return Ok(());
        }
        if here.is_some() && !local.delete(&profile.id)? {
            // The device's last profile stays; push it back as a new revision.
            state.profiles.insert(
                profile.id.clone(),
                Known {
                    revision: profile.revision,
                    hash: None,
                },
            );
            return Ok(());
        }
        if here.is_some() {
            report.pulled += 1;
        }
        state.profiles.insert(
            profile.id.clone(),
            Known {
                revision: profile.revision,
                hash: None,
            },
        );
        return Ok(());
    }

    let remote_content = profile.content();
    if let (true, Some(hash)) = (changed_here, &local_hash) {
        if *hash == remote_content.hash() {
            // Both sides made the same change.
            state.profiles.insert(
                profile.id.clone(),
                Known {
                    revision: profile.revision,
                    hash: Some(hash.clone()),
                },
            );
            return Ok(());
        }
        // Both sides changed: this device's version keeps the id (and its
        // output assignments); the other version becomes a copy.
        let files = download(local, remote, here.as_ref(), profile)?;
        let copy = Content {
            name: copy_name(local, &profile.name, &profile.device)?,
            ..remote_content
        };
        local.write(&uuid::Uuid::new_v4().to_string(), &copy, &files)?;
        let old_hash = known.and_then(|k| k.hash);
        state.profiles.insert(
            profile.id.clone(),
            Known {
                revision: profile.revision,
                hash: old_hash,
            },
        );
        report.conflicts += 1;
        return Ok(());
    }

    // Unchanged here, or deleted here while edited there: take the remote version.
    let files = download(local, remote, here.as_ref(), profile)?;
    local.write(&profile.id, &remote_content, &files)?;
    let written = local.profiles()?.into_iter().find(|p| p.id == profile.id);
    let hash = written.map(|p| p.content.hash());
    state.profiles.insert(
        profile.id.clone(),
        Known {
            revision: profile.revision,
            hash,
        },
    );
    report.pulled += 1;
    Ok(())
}

/// Fetches a remote profile's files, reusing identical local ones.
fn download(
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    here: Option<&LocalProfile>,
    profile: &RemoteProfile,
) -> Result<Vec<(String, Vec<u8>)>, SyncError> {
    let mut files = Vec::new();
    for (path, file) in &profile.files {
        let reusable = here.and_then(|p| {
            p.content
                .files
                .iter()
                .find(|(_, f)| f.sha256 == file.sha256)
                .map(|(local_path, _)| local_path.clone())
        });
        let bytes = match reusable {
            Some(local_path) => local.read_file(&profile.id, &local_path)?,
            None => remote.download(&file.sha256)?,
        };
        if sha256_hex(&bytes) != file.sha256 {
            return Err(SyncError::Corrupt(path.clone()));
        }
        files.push((path.clone(), bytes));
    }
    Ok(files)
}

fn copy_name(local: &mut dyn Local, name: &str, device: &str) -> Result<String, SyncError> {
    let from = if device.trim().is_empty() {
        "other device".to_owned()
    } else {
        device.trim().to_owned()
    };
    let base = format!("{name} ({from})");
    let names: HashSet<String> = local.names()?.into_iter().collect();
    if !names.contains(&base) {
        return Ok(base);
    }
    Ok((2..)
        .map(|n| format!("{base} {n}"))
        .find(|c| !names.contains(c))
        .unwrap())
}

/// Sends local changes. Returns false when a conflict needs another pull.
fn push(
    state: &mut SyncState,
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    report: &mut Report,
) -> Result<bool, SyncError> {
    let profiles = local.profiles()?;
    let mut clean = true;
    let present: HashSet<&str> = profiles.iter().map(|p| p.id.as_str()).collect();

    for profile in &profiles {
        let hash = profile.content.hash();
        let known = state.profiles.get(&profile.id);
        if known.and_then(|k| k.hash.as_ref()) == Some(&hash) {
            continue;
        }
        upload_files(local, remote, profile)?;
        let base = known.map_or(0, |k| k.revision);
        let body = PutProfile {
            base_revision: base,
            deleted: false,
            name: &profile.content.name,
            trim_db: profile.content.trim_db,
            text: &profile.content.text,
            files: &profile.content.files,
        };
        match remote.put(&profile.id, &body)? {
            PutOutcome::Written(written) => {
                state.profiles.insert(
                    profile.id.clone(),
                    Known {
                        revision: written.revision,
                        hash: Some(hash),
                    },
                );
                report.pushed += 1;
            }
            PutOutcome::Conflict(current) => {
                clean = false;
                if let Some(current) = current {
                    apply_remote(state, local, remote, &current, report)?;
                }
            }
        }
    }

    // Deleted here since the last sync.
    let deleted: Vec<(String, u64)> = state
        .profiles
        .iter()
        .filter(|(id, k)| k.hash.is_some() && !present.contains(id.as_str()))
        .map(|(id, k)| (id.clone(), k.revision))
        .collect();
    let empty = BTreeMap::new();
    for (id, base) in deleted {
        let body = PutProfile {
            base_revision: base,
            deleted: true,
            name: "",
            trim_db: 0.0,
            text: "",
            files: &empty,
        };
        match remote.put(&id, &body)? {
            PutOutcome::Written(written) => {
                state.profiles.insert(
                    id,
                    Known {
                        revision: written.revision,
                        hash: None,
                    },
                );
                report.pushed += 1;
            }
            PutOutcome::Conflict(current) => {
                clean = false;
                if let Some(current) = current {
                    // Edited elsewhere after this device last saw it: the edit wins.
                    apply_remote(state, local, remote, &current, report)?;
                }
            }
        }
    }
    Ok(clean)
}

fn upload_files(
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    profile: &LocalProfile,
) -> Result<(), SyncError> {
    let hashes: Vec<String> = profile
        .content
        .files
        .values()
        .map(|f| f.sha256.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    for sha in remote.missing(&hashes)? {
        if let Some((path, _)) = profile.content.files.iter().find(|(_, f)| f.sha256 == sha) {
            let bytes = local.read_file(&profile.id, path)?;
            remote.upload(&sha, &bytes)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::StorageLocal;
    use crate::protocol::{ChangesPage, FileRef};
    use massiveeq_core::Storage;
    use std::collections::HashMap;

    /// The server's rules, in memory (sync-server/src/index.ts).
    #[derive(Default)]
    struct Server {
        seq: u64,
        profiles: BTreeMap<String, RemoteProfile>,
        files: HashMap<String, Vec<u8>>,
    }

    struct Client<'a> {
        server: &'a std::cell::RefCell<Server>,
        device: &'static str,
    }

    impl Remote for Client<'_> {
        fn changes(&mut self, since: u64) -> Result<ChangesPage, RemoteError> {
            let server = self.server.borrow();
            let mut profiles: Vec<_> = server
                .profiles
                .values()
                .filter(|p| p.revision > since)
                .cloned()
                .collect();
            profiles.sort_by_key(|p| p.revision);
            let cursor = profiles.last().map_or(since, |p| p.revision);
            Ok(ChangesPage {
                cursor,
                more: false,
                profiles,
            })
        }

        fn put(&mut self, id: &str, body: &PutProfile<'_>) -> Result<PutOutcome, RemoteError> {
            let mut server = self.server.borrow_mut();
            let current = server.profiles.get(id).cloned();
            let current_revision = current.as_ref().map_or(0, |p| p.revision);
            if current_revision != body.base_revision {
                return Ok(PutOutcome::Conflict(current));
            }
            for file in body.files.values() {
                assert!(
                    server.files.contains_key(&file.sha256),
                    "file uploaded first"
                );
            }
            server.seq += 1;
            let profile = RemoteProfile {
                id: id.to_owned(),
                revision: server.seq,
                deleted: body.deleted,
                name: body.name.to_owned(),
                trim_db: body.trim_db,
                text: body.text.to_owned(),
                files: body.files.clone(),
                updated_at: 0,
                device: self.device.to_owned(),
            };
            server.profiles.insert(id.to_owned(), profile.clone());
            Ok(PutOutcome::Written(profile))
        }

        fn missing(&mut self, hashes: &[String]) -> Result<Vec<String>, RemoteError> {
            let server = self.server.borrow();
            Ok(hashes
                .iter()
                .filter(|h| !server.files.contains_key(*h))
                .cloned()
                .collect())
        }

        fn upload(&mut self, sha256: &str, bytes: &[u8]) -> Result<(), RemoteError> {
            assert_eq!(sha256_hex(bytes), sha256);
            self.server
                .borrow_mut()
                .files
                .insert(sha256.to_owned(), bytes.to_vec());
            Ok(())
        }

        fn download(&mut self, sha256: &str) -> Result<Vec<u8>, RemoteError> {
            Ok(self.server.borrow().files[sha256].clone())
        }
    }

    struct Device {
        _dir: tempfile::TempDir,
        storage: Storage,
        state: SyncState,
        name: &'static str,
    }

    impl Device {
        fn new(name: &'static str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let storage = Storage::new(dir.path().join("data"), dir.path().join("config")).unwrap();
            let mut state = SyncState::new(name);
            state.token = Some("t".into());
            Self {
                _dir: dir,
                storage,
                state,
                name,
            }
        }

        fn sync(&mut self, server: &std::cell::RefCell<Server>) -> Report {
            let mut client = Client {
                server,
                device: self.name,
            };
            let mut local = StorageLocal {
                storage: &self.storage,
            };
            sync(&mut self.state, &mut local, &mut client).unwrap()
        }

        fn create(&self, name: &str, text: &str) -> String {
            let mut library = self.storage.load_library().unwrap();
            let id = self.storage.create_profile(&mut library, name).unwrap().id;
            self.storage
                .put_profile(&mut library, &id, name, text, 0.0)
                .unwrap();
            id
        }

        fn edit(&self, id: &str, text: &str) {
            let mut library = self.storage.load_library().unwrap();
            let name = library.profiles[id].name.clone();
            self.storage
                .put_profile(&mut library, id, &name, text, 0.0)
                .unwrap();
        }

        fn texts(&self) -> BTreeMap<String, String> {
            let library = self.storage.load_library().unwrap();
            self.storage
                .list_profiles(&library)
                .unwrap()
                .into_iter()
                .map(|p| (p.name, p.text))
                .collect()
        }
    }

    const A: &str = "Preamp: -1 dB\n";
    const B: &str = "Preamp: -2 dB\n";
    const C: &str = "Preamp: -3 dB\n";

    #[test]
    fn profiles_and_files_travel_both_ways() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let mut phone = Device::new("Phone");
        let id = pc.create("HD 600", A);
        std::fs::write(
            pc.storage.profile_dir(&id).join("assets/ir.wav"),
            b"impulse",
        )
        .unwrap();

        assert_eq!(pc.sync(&server).pushed, 1);
        assert_eq!(phone.sync(&server).pulled, 1);
        assert_eq!(phone.texts()["HD 600"], A);
        assert_eq!(
            std::fs::read(phone.storage.profile_dir(&id).join("assets/ir.wav")).unwrap(),
            b"impulse"
        );

        phone.edit(&id, B);
        assert_eq!(phone.sync(&server).pushed, 1);
        assert_eq!(
            pc.sync(&server),
            Report {
                pulled: 1,
                pushed: 0,
                conflicts: 0
            }
        );
        assert_eq!(pc.texts()["HD 600"], B);

        // Nothing changed: nothing moves.
        assert_eq!(pc.sync(&server), Report::default());
        assert_eq!(phone.sync(&server), Report::default());
    }

    #[test]
    fn edits_on_both_sides_keep_both() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let mut phone = Device::new("Phone");
        let id = pc.create("HD 600", A);
        pc.sync(&server);
        phone.sync(&server);

        pc.edit(&id, B);
        phone.edit(&id, C);
        pc.sync(&server);
        let report = phone.sync(&server);
        assert_eq!(report.conflicts, 1);
        // The phone keeps its edit under the original id and gets the PC's as a copy.
        let texts = phone.texts();
        assert_eq!(texts["HD 600"], C);
        assert_eq!(texts["HD 600 (PC)"], B);
        // After the PC syncs, both devices hold both versions.
        pc.sync(&server);
        assert_eq!(pc.texts(), phone.texts());
    }

    #[test]
    fn deletes_travel_but_never_eat_edits_or_the_last_profile() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let mut phone = Device::new("Phone");
        let keep = pc.create("Keep", A);
        let gone = pc.create("Gone", A);
        pc.sync(&server);
        phone.sync(&server);

        let mut library = pc.storage.load_library().unwrap();
        pc.storage.delete_profile(&mut library, &gone).unwrap();
        assert_eq!(pc.sync(&server).pushed, 1);
        phone.sync(&server);
        assert!(!phone.texts().contains_key("Gone"));

        // Deleted on the PC while edited on the phone: the edit survives.
        let mut library = pc.storage.load_library().unwrap();
        let extra = pc.storage.create_profile(&mut library, "Extra").unwrap().id;
        pc.sync(&server);
        phone.sync(&server);
        let mut library = pc.storage.load_library().unwrap();
        pc.storage.delete_profile(&mut library, &extra).unwrap();
        phone.edit(&extra, C);
        pc.sync(&server);
        phone.sync(&server);
        pc.sync(&server);
        assert_eq!(pc.texts()["Extra"], C);

        // The last profile on a device is never deleted by sync: a device
        // holding only "Keep" keeps it and restores it for everyone.
        let mut lone = Device::new("Lone");
        lone.sync(&server);
        let mut library = lone.storage.load_library().unwrap();
        lone.storage.delete_profile(&mut library, &extra).unwrap();
        lone.sync(&server);
        // Another device deletes "Keep", the lone device's only profile.
        let base = server.borrow().profiles[&keep].revision;
        let empty = BTreeMap::new();
        let tombstone = PutProfile {
            base_revision: base,
            deleted: true,
            name: "",
            trim_db: 0.0,
            text: "",
            files: &empty,
        };
        assert!(matches!(
            Client {
                server: &server,
                device: "Web"
            }
            .put(&keep, &tombstone),
            Ok(PutOutcome::Written(_))
        ));
        lone.sync(&server);
        assert_eq!(lone.texts().keys().collect::<Vec<_>>(), ["Keep"]);
        assert!(!server.borrow().profiles[&keep].deleted);
        pc.sync(&server);
        assert!(pc.texts().contains_key("Keep"));
    }

    #[test]
    fn a_new_device_merges_its_own_profiles() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let mut phone = Device::new("Phone");
        pc.create("PC EQ", A);
        phone.create("Phone EQ", B);
        pc.sync(&server);
        phone.sync(&server);
        pc.sync(&server);
        assert_eq!(pc.texts().len(), 2);
        assert_eq!(pc.texts(), phone.texts());
    }

    #[test]
    fn content_hash_ignores_float_noise() {
        let a = Content {
            name: "X".into(),
            trim_db: -1.0,
            text: String::new(),
            files: BTreeMap::new(),
        };
        let b = Content {
            trim_db: -1.000_000_01,
            name: " X ".into(),
            ..a.clone()
        };
        assert_eq!(a.hash(), b.hash());
        let mut files = BTreeMap::new();
        files.insert(
            "assets/a.wav".into(),
            FileRef {
                sha256: "1".into(),
                size: 1,
            },
        );
        assert_ne!(a.hash(), Content { files, ..a.clone() }.hash());
    }
}
