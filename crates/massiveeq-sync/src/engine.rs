//! One sync pass: pull remote changes, push local ones (docs/sync.md).
use crate::local::{Deleted, Local, LocalProfile};
use crate::protocol::{Content, PutProfile, RemoteProfile, sha256_hex};
use crate::remote::{PutOutcome, Remote, RemoteError};
use crate::state::{Known, SyncState};
use massiveeq_core::StorageError;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Remote(#[from] RemoteError),
    #[error("profile storage: {0}")]
    Storage(#[from] StorageError),
    #[error("not signed in")]
    SignedOut,
    #[error("downloaded file {0} did not match its hash")]
    Corrupt(String),
    #[error("profiles kept changing during sync; it will try again")]
    Unsettled,
}

impl SyncError {
    /// A problem with one profile only (too large for the server, invalid
    /// here, or a damaged file): sync skips that profile and carries on.
    fn is_per_profile(&self) -> bool {
        matches!(
            self,
            Self::Remote(RemoteError::Refused(_))
                | Self::Storage(StorageError::InvalidProfile(_))
                | Self::Corrupt(_)
        )
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Report {
    /// Profiles created, changed or deleted here from the server.
    pub pulled: usize,
    /// Profiles sent to the server.
    pub pushed: usize,
    /// Profiles edited on both sides; the other side's version was kept as a copy.
    pub conflicts: usize,
    /// Profiles that could not sync, by id, with the reason. They are tried
    /// again next time; the rest sync as usual.
    pub skipped: BTreeMap<String, String>,
}

impl Report {
    pub fn changed_local(&self) -> bool {
        self.pulled > 0 || self.conflicts > 0
    }

    /// A message for the sync status when some profiles were skipped.
    pub fn problem(&self) -> Option<String> {
        let mut reasons = self.skipped.values();
        let first = reasons.next()?;
        Some(match reasons.len() {
            0 => format!("could not sync {first}"),
            more => format!("could not sync {first} (and {more} more)"),
        })
    }

    fn skip(&mut self, id: &str, name: &str, error: &SyncError) {
        self.skipped
            .insert(id.to_owned(), format!("\"{}\": {error}", name.trim()));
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
    Err(SyncError::Unsettled)
}

fn pull(
    state: &mut SyncState,
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    report: &mut Report,
) -> Result<(), SyncError> {
    // A skipped profile is fetched again next time: the cursor stays before it.
    let mut scan = state.cursor;
    let mut retry_from: Option<u64> = None;
    loop {
        let page = remote.changes(scan)?;
        for profile in &page.profiles {
            match apply_remote(state, local, remote, profile, report) {
                Err(error) if error.is_per_profile() => {
                    report.skip(&profile.id, &profile.name, &error);
                    let before = profile.revision.saturating_sub(1);
                    retry_from = Some(retry_from.map_or(before, |r| r.min(before)));
                }
                result => result?,
            }
        }
        scan = scan.max(page.cursor);
        state.cursor = retry_from.map_or(scan, |r| scan.min(r));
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
    // A local edit can land while files download; then decide again with it.
    for _ in 0..3 {
        if apply_remote_once(state, local, remote, profile, report)? {
            return Ok(());
        }
    }
    Err(SyncError::Unsettled)
}

/// Ok(false) when the local profile changed meanwhile and nothing was done.
fn apply_remote_once(
    state: &mut SyncState,
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    profile: &RemoteProfile,
    report: &mut Report,
) -> Result<bool, SyncError> {
    let known = state.profiles.get(&profile.id).cloned();
    if known
        .as_ref()
        .is_some_and(|k| k.revision >= profile.revision)
    {
        return Ok(true);
    }
    let here = local.profile(&profile.id)?;
    let local_hash = here.as_ref().map(|p| p.content.hash());
    let changed_here = match (&local_hash, &known) {
        (Some(hash), Some(k)) => k.hash.as_ref() != Some(hash),
        (Some(_), None) => true,
        (None, Some(k)) => k.hash.is_some(), // deleted here since the last sync
        (None, None) => false,
    };

    if profile.deleted {
        if let (true, Some(_)) = (changed_here, &local_hash) {
            // Edited here, deleted there: keep the edit; push will restore it.
            let hash = known.and_then(|k| k.hash);
            state.profiles.insert(
                profile.id.clone(),
                Known {
                    revision: profile.revision,
                    hash,
                },
            );
            return Ok(true);
        }
        // Deleted on both sides needs nothing more. A device's last profile
        // stays (Known.hash None makes push send it back as a new revision).
        if let Some(hash) = &local_hash {
            match local.delete(&profile.id, hash)? {
                Deleted::Changed => return Ok(false),
                Deleted::LastProfile => {}
                Deleted::Deleted => report.pulled += 1,
            }
        }
        state.profiles.insert(
            profile.id.clone(),
            Known {
                revision: profile.revision,
                hash: None,
            },
        );
        return Ok(true);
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
            return Ok(true);
        }
        // Both sides changed: this device's version keeps the id (and its
        // output assignments); the other version becomes a copy.
        let files = download(local, remote, here.as_ref(), profile)?;
        let copy = Content {
            name: copy_name(local, &profile.name, &profile.device)?,
            ..remote_content
        };
        local.write(&uuid::Uuid::new_v4().to_string(), None, &copy, &files)?;
        let old_hash = known.and_then(|k| k.hash);
        state.profiles.insert(
            profile.id.clone(),
            Known {
                revision: profile.revision,
                hash: old_hash,
            },
        );
        report.conflicts += 1;
        return Ok(true);
    }

    // Unchanged here, or deleted here while edited there: take the remote
    // version, unless the profile was edited while its files downloaded.
    let files = download(local, remote, here.as_ref(), profile)?;
    let Some(hash) = local.write(&profile.id, local_hash.as_deref(), &remote_content, &files)?
    else {
        return Ok(false);
    };
    state.profiles.insert(
        profile.id.clone(),
        Known {
            revision: profile.revision,
            hash: Some(hash),
        },
    );
    report.pulled += 1;
    Ok(true)
}

/// Fetches a remote profile's files, reusing identical local ones.
fn download(
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    here: Option<&LocalProfile>,
    profile: &RemoteProfile,
) -> Result<Vec<crate::local::Blob>, SyncError> {
    // Charge expanded size, including repeated references, before fetching.
    if profile.files.len() > 32
        || profile.files.iter().any(|(p, f)| {
            !massiveeq_core::storage::is_sync_path(p)
                || f.size > 24 * 1024 * 1024
                || f.sha256.len() != 64
                || !f.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        })
        || profile.files.values().map(|f| f.size).sum::<u64>() > 64 * 1024 * 1024
    {
        return Err(StorageError::InvalidProfile(
            "Invalid sync assets or expanded size over 64 MiB".into(),
        )
        .into());
    }
    let mut unique = BTreeMap::<&str, std::sync::Arc<Vec<u8>>>::new();
    let mut files = Vec::new();
    for (path, file) in &profile.files {
        if let Some(bytes) = unique.get(file.sha256.as_str()) {
            if bytes.len() as u64 != file.size {
                return Err(SyncError::Corrupt(path.clone()));
            }
            files.push((path.clone(), bytes.clone()));
            continue;
        }
        let reusable = here.and_then(|p| {
            p.content
                .files
                .iter()
                .find(|(_, f)| f.sha256 == file.sha256)
                .map(|(local_path, _)| local_path.clone())
        });
        let bytes = match reusable {
            Some(local_path) => local.read_file(&profile.id, &local_path)?,
            None => remote.download(&file.sha256, file.size)?,
        };
        if bytes.len() as u64 != file.size || sha256_hex(&bytes) != file.sha256 {
            return Err(SyncError::Corrupt(path.clone()));
        }
        let bytes = std::sync::Arc::new(bytes);
        unique.insert(&file.sha256, bytes.clone());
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

    let hashes = profiles
        .iter()
        .filter(|p| {
            state.profiles.get(&p.id).and_then(|k| k.hash.as_ref()) != Some(&p.content.hash())
        })
        .flat_map(|p| p.content.files.values().map(|f| f.sha256.clone()))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let mut missing = HashSet::new();
    for chunk in hashes.chunks(1000) {
        missing.extend(remote.missing(chunk)?);
    }
    for profile in &profiles {
        let hash = profile.content.hash();
        let known = state.profiles.get(&profile.id);
        if known.and_then(|k| k.hash.as_ref()) == Some(&hash) {
            continue;
        }
        // One profile the server refuses (too large, say) must not hold up
        // the others: report it and carry on.
        match upload_files(local, remote, profile, &mut missing)
            .and_then(|()| push_profile(state, local, remote, profile, hash, report))
        {
            Ok(done) => clean &= done,
            Err(error) if error.is_per_profile() => {
                report.skip(&profile.id, &profile.content.name, &error);
            }
            Err(error) => return Err(error),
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
            PutOutcome::Conflict(Some(current)) => {
                // Edited elsewhere after this device last saw it: the edit wins.
                match apply_remote(state, local, remote, &current, report) {
                    Ok(()) => clean = false,
                    Err(error) if error.is_per_profile() => {
                        report.skip(&id, &current.name, &error);
                    }
                    Err(error) => return Err(error),
                }
            }
            PutOutcome::Conflict(None) => {
                // The server no longer has it (its tombstone expired after a
                // long time offline): nothing left to delete.
                state.profiles.remove(&id);
            }
        }
    }
    Ok(clean)
}

/// Sends one changed profile. Ok(false) when a conflict needs another pull.
fn push_profile(
    state: &mut SyncState,
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    profile: &LocalProfile,
    hash: String,
    report: &mut Report,
) -> Result<bool, SyncError> {
    let base = state.profiles.get(&profile.id).map_or(0, |k| k.revision);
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
        PutOutcome::Conflict(Some(current)) => {
            apply_remote(state, local, remote, &current, report)?;
            return Ok(false);
        }
        PutOutcome::Conflict(None) if base > 0 => {
            // The server has no record of it: deleted elsewhere so long ago
            // that the tombstone expired. Keep the edit, sent as a new profile.
            state.profiles.remove(&profile.id);
            return Ok(false);
        }
        PutOutcome::Conflict(None) => return Ok(false),
    }
    Ok(true)
}

fn upload_files(
    local: &mut dyn Local,
    remote: &mut dyn Remote,
    profile: &LocalProfile,
    missing: &mut HashSet<String>,
) -> Result<(), SyncError> {
    for (path, file) in &profile.content.files {
        if missing.contains(&file.sha256) {
            let bytes = local.read_file(&profile.id, path)?;
            remote.upload(&file.sha256, &bytes)?;
            missing.remove(&file.sha256);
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
        fail_after_page: bool,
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
            if server.fail_after_page && since > 0 {
                return Err(RemoteError::Network("page failed".into()));
            }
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
                more: server.fail_after_page,
                profiles,
            })
        }

        fn put(&mut self, id: &str, body: &PutProfile<'_>) -> Result<PutOutcome, RemoteError> {
            let mut server = self.server.borrow_mut();
            if body.text.len() > 256 * 1024 {
                return Err(RemoteError::Refused("profile text is too large".into()));
            }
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

        fn download(&mut self, sha256: &str, _size: u64) -> Result<Vec<u8>, RemoteError> {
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

        /// Syncs with `race` run once just before sync first changes a
        /// local profile, as if the user saved an edit while files downloaded.
        fn sync_racing(
            &mut self,
            server: &std::cell::RefCell<Server>,
            race: impl FnOnce(&Storage) + 'static,
        ) -> Report {
            let mut client = Client {
                server,
                device: self.name,
            };
            let mut local = Racing {
                inner: StorageLocal {
                    storage: &self.storage,
                },
                race: Some(Box::new(race)),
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
        // Only files the profile uses travel; a curve always does.
        let curves = pc.storage.profile_dir(&id).join("curves");
        std::fs::create_dir_all(&curves).unwrap();
        std::fs::write(curves.join("target.json"), b"{}").unwrap();

        assert_eq!(pc.sync(&server).pushed, 1);
        assert_eq!(phone.sync(&server).pulled, 1);
        assert_eq!(phone.texts()["HD 600"], A);
        assert_eq!(
            std::fs::read(phone.storage.profile_dir(&id).join("curves/target.json")).unwrap(),
            b"{}"
        );

        phone.edit(&id, B);
        assert_eq!(phone.sync(&server).pushed, 1);
        assert_eq!(
            pc.sync(&server),
            Report {
                pulled: 1,
                ..Report::default()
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

    type Race = Box<dyn FnOnce(&Storage)>;

    struct Racing<'a> {
        inner: StorageLocal<'a>,
        race: Option<Race>,
    }

    impl Racing<'_> {
        fn race(&mut self) {
            if let Some(race) = self.race.take() {
                race(self.inner.storage);
            }
        }
    }

    impl Local for Racing<'_> {
        fn profile(&mut self, id: &str) -> Result<Option<LocalProfile>, StorageError> {
            self.inner.profile(id)
        }
        fn profiles(&mut self) -> Result<Vec<LocalProfile>, StorageError> {
            self.inner.profiles()
        }
        fn read_file(&mut self, id: &str, path: &str) -> Result<Vec<u8>, StorageError> {
            self.inner.read_file(id, path)
        }
        fn write(
            &mut self,
            id: &str,
            expected: Option<&str>,
            content: &Content,
            files: &[crate::local::Blob],
        ) -> Result<Option<String>, StorageError> {
            self.race();
            self.inner.write(id, expected, content, files)
        }
        fn delete(&mut self, id: &str, expected: &str) -> Result<Deleted, StorageError> {
            self.race();
            self.inner.delete(id, expected)
        }
        fn names(&mut self) -> Result<Vec<String>, StorageError> {
            self.inner.names()
        }
    }

    fn edit_in(storage: &Storage, id: &str, text: &str) {
        let mut library = storage.load_library().unwrap();
        let name = library.profiles[id].name.clone();
        storage
            .put_profile(&mut library, id, &name, text, 0.0)
            .unwrap();
    }

    #[test]
    fn an_edit_saved_during_sync_is_never_overwritten() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let mut phone = Device::new("Phone");
        let id = pc.create("HD 600", A);
        pc.create("Other", A);
        pc.sync(&server);
        phone.sync(&server);

        // The phone's edit arrives while the PC saves its own: both are kept.
        phone.edit(&id, B);
        phone.sync(&server);
        let race_id = id.clone();
        let report = pc.sync_racing(&server, move |storage| edit_in(storage, &race_id, C));
        assert_eq!(report.conflicts, 1);
        assert_eq!(pc.texts()["HD 600"], C);
        assert_eq!(pc.texts()["HD 600 (Phone)"], B);
        phone.sync(&server);
        assert_eq!(phone.texts(), pc.texts());

        // Deleted on the phone while edited on the PC mid-sync: the edit stays.
        let mut library = phone.storage.load_library().unwrap();
        phone.storage.delete_profile(&mut library, &id).unwrap();
        phone.sync(&server);
        let race_id = id.clone();
        pc.sync_racing(&server, move |storage| edit_in(storage, &race_id, A));
        assert_eq!(pc.texts()["HD 600"], A);
        phone.sync(&server);
        assert_eq!(phone.texts()["HD 600"], A);
    }

    #[test]
    fn an_expired_tombstone_does_not_block_sync() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let edited = pc.create("Edited", A);
        let deleted = pc.create("Deleted", A);
        pc.create("Other", A);
        pc.sync(&server);

        // Deleted elsewhere long ago; the server has since forgotten both.
        server.borrow_mut().profiles.remove(&edited);
        server.borrow_mut().profiles.remove(&deleted);
        pc.edit(&edited, B);
        let mut library = pc.storage.load_library().unwrap();
        pc.storage.delete_profile(&mut library, &deleted).unwrap();

        let report = pc.sync(&server);
        assert_eq!(report.pushed, 1);
        assert_eq!(server.borrow().profiles[&edited].text, B);
        assert!(!server.borrow().profiles.contains_key(&deleted));
        assert!(!pc.state.profiles.contains_key(&deleted));
        assert_eq!(pc.sync(&server), Report::default());
    }

    #[test]
    fn sync_that_never_settles_is_an_error() {
        struct Stubborn<'a>(Client<'a>);
        impl Remote for Stubborn<'_> {
            fn changes(&mut self, since: u64) -> Result<ChangesPage, RemoteError> {
                self.0.changes(since)
            }
            fn put(&mut self, _: &str, _: &PutProfile<'_>) -> Result<PutOutcome, RemoteError> {
                Ok(PutOutcome::Conflict(None))
            }
            fn missing(&mut self, hashes: &[String]) -> Result<Vec<String>, RemoteError> {
                self.0.missing(hashes)
            }
            fn upload(&mut self, sha256: &str, bytes: &[u8]) -> Result<(), RemoteError> {
                self.0.upload(sha256, bytes)
            }
            fn download(&mut self, sha256: &str, size: u64) -> Result<Vec<u8>, RemoteError> {
                self.0.download(sha256, size)
            }
        }
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        pc.create("HD 600", A);
        let mut remote = Stubborn(Client {
            server: &server,
            device: "PC",
        });
        let mut local = StorageLocal {
            storage: &pc.storage,
        };
        assert!(matches!(
            sync(&mut pc.state, &mut local, &mut remote),
            Err(SyncError::Unsettled)
        ));
    }

    #[test]
    fn download_checks_expanded_size_and_reuses_blobs() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let id = pc.create("Synthetic", A);
        pc.sync(&server);
        let mut p = server.borrow().profiles[&id].clone();
        let mut local = StorageLocal {
            storage: &pc.storage,
        };
        let mut remote = Client {
            server: &server,
            device: "PC",
        };
        let sha = sha256_hex(b"hello");
        for i in 0..3 {
            p.files.insert(
                format!("curves/{i}.json"),
                FileRef {
                    size: 24 * 1024 * 1024,
                    sha256: sha.clone(),
                },
            );
        }
        assert!(download(&mut local, &mut remote, None, &p).is_err());
        server.borrow_mut().files.insert(sha, b"hello".to_vec());
        assert!(
            download(&mut local, &mut remote, None, &{
                let mut p = p.clone();
                p.files.pop_last();
                p
            })
            .is_err()
        );
        for file in p.files.values_mut() {
            file.size = 5;
        }
        let files = download(&mut local, &mut remote, None, &p).unwrap();
        assert!(std::sync::Arc::ptr_eq(&files[0].1, &files[2].1));
    }

    #[test]
    fn later_page_failure_preserves_retry_cursor() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let id = pc.create("Bad", A);
        pc.sync(&server);
        server.borrow_mut().profiles.get_mut(&id).unwrap().text = "Include: missing.txt".into();
        server.borrow_mut().fail_after_page = true;
        let mut phone = Device::new("phone");
        let mut local = StorageLocal {
            storage: &phone.storage,
        };
        let mut remote = Client {
            server: &server,
            device: "phone",
        };
        assert!(matches!(
            sync(&mut phone.state, &mut local, &mut remote),
            Err(SyncError::Remote(RemoteError::Network(_)))
        ));
        assert_eq!(phone.state.cursor, 0);
    }

    #[test]
    fn one_bad_profile_does_not_stop_the_others() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let mut phone = Device::new("Phone");
        let big = pc.create("Big", &format!("{A}{}", "# padding\n".repeat(30_000)));
        pc.create("Small", A);
        let report = pc.sync(&server);
        assert_eq!(report.pushed, 1);
        assert_eq!(report.skipped.keys().collect::<Vec<_>>(), [&big]);
        assert_eq!(
            report.problem().unwrap(),
            "could not sync \"Big\": profile text is too large"
        );

        // A profile this device can't store is skipped too, and tried again.
        let bad = "0b9a3b8e-0000-4000-8000-000000000001";
        let empty = BTreeMap::new();
        let body = PutProfile {
            base_revision: 0,
            deleted: false,
            name: "Bad",
            trim_db: 0.0,
            text: "Include: elsewhere.txt\n",
            files: &empty,
        };
        Client {
            server: &server,
            device: "Web",
        }
        .put(bad, &body)
        .unwrap();
        phone.create("Phone EQ", B);
        let report = phone.sync(&server);
        assert_eq!(report.skipped.keys().collect::<Vec<_>>(), [bad]);
        assert_eq!(report.pushed, 1);
        assert!(phone.texts().contains_key("Small"));
        assert_eq!(phone.sync(&server).skipped.len(), 1);
    }

    #[test]
    fn a_delete_made_on_both_sides_is_not_sent_again() {
        let server = std::cell::RefCell::new(Server::default());
        let mut pc = Device::new("PC");
        let mut phone = Device::new("Phone");
        let gone = pc.create("Gone", A);
        pc.create("Keep", A);
        pc.sync(&server);
        phone.sync(&server);
        let mut library = pc.storage.load_library().unwrap();
        pc.storage.delete_profile(&mut library, &gone).unwrap();
        let mut library = phone.storage.load_library().unwrap();
        phone.storage.delete_profile(&mut library, &gone).unwrap();
        pc.sync(&server);
        let revision = server.borrow().profiles[&gone].revision;
        assert_eq!(phone.sync(&server).pushed, 0);
        assert_eq!(server.borrow().profiles[&gone].revision, revision);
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
