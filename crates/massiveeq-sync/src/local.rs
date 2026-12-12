//! The device's side: the profile library in the desktop storage layout.
use crate::protocol::{Content, FileRef, sha256_hex};
use massiveeq_core::{Library, Storage, StorageError};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct LocalProfile {
    pub id: String,
    pub content: Content,
}

pub type Blob = (String, std::sync::Arc<Vec<u8>>);

// JNI library requests use this same lock. Never hold it across network I/O.
pub static LIBRARY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What [`Local::delete`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleted {
    Deleted,
    /// The device's last profile, which must stay.
    LastProfile,
    /// Edited since sync read it: left alone.
    Changed,
}

/// What sync needs from a device. The daemon implements it over its locked
/// state; Android and tests use [`StorageLocal`].
pub trait Local {
    fn profile(&mut self, id: &str) -> Result<Option<LocalProfile>, StorageError>;
    fn profiles(&mut self) -> Result<Vec<LocalProfile>, StorageError>;
    fn read_file(&mut self, id: &str, path: &str) -> Result<Vec<u8>, StorageError>;
    /// Create or replace a profile with exactly this content, but only if its
    /// content hash is still `expected` (None: the profile does not exist).
    /// Returns the stored content's hash, or None when the profile changed
    /// since sync read it and nothing was written.
    fn write(
        &mut self,
        id: &str,
        expected: Option<&str>,
        content: &Content,
        files: &[crate::local::Blob],
    ) -> Result<Option<String>, StorageError>;
    /// Remove a profile whose content hash is still `expected`.
    fn delete(&mut self, id: &str, expected: &str) -> Result<Deleted, StorageError>;
    /// The names already in use, for naming conflict copies.
    fn names(&mut self) -> Result<Vec<String>, StorageError>;
}

/// [`Local`] over a [`Storage`], reloading the library for each call so it
/// never overwrites another writer's changes with a stale copy.
pub struct StorageLocal<'a> {
    pub storage: &'a Storage,
}

impl StorageLocal<'_> {
    fn library(&self) -> Result<Library, StorageError> {
        self.storage.load_library()
    }
}

pub fn asset_hash(root: &std::path::Path, path: &std::path::Path) -> std::io::Result<String> {
    let file = root.join(path).canonicalize()?;
    if !file.starts_with(root.canonicalize()?) || !file.is_file() {
        return Err(std::io::Error::other("Invalid impulse response path"));
    }
    Ok(file_ref(&file)?.sha256)
}

/// Cache only stable open-file identities. Replacement changes the inode;
/// an in-place write also changes ctime even if the user restores mtime.
pub fn file_ref(path: &std::path::Path) -> std::io::Result<FileRef> {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    use std::sync::{LazyLock, Mutex};
    type Stamp = (u64, u64, u64, i64, i64, i64, i64);
    static CACHE: LazyLock<Mutex<BTreeMap<Stamp, FileRef>>> = LazyLock::new(Default::default);
    let mut file = std::fs::File::open(path)?;
    let stamp = |m: std::fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.ctime(),
            m.ctime_nsec(),
            m.mtime(),
            m.mtime_nsec(),
        )
    };
    let key = stamp(file.metadata()?);
    if let Some(hit) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(hit.clone());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if stamp(file.metadata()?) != key {
        return Err(std::io::Error::other("asset changed during read"));
    }
    let result = FileRef {
        sha256: sha256_hex(&bytes),
        size: bytes.len() as u64,
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= 4096 {
        cache.clear();
    }
    cache.insert(key, result.clone());
    Ok(result)
}

/// Reads a profile's content from storage, hashing its files.
pub fn read_profile(
    storage: &Storage,
    library: &Library,
    id: &str,
) -> Result<Option<LocalProfile>, StorageError> {
    let Some(record) = library.profiles.get(id) else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(storage.profile_path(id))?;
    let mut files = BTreeMap::new();
    for path in storage.shared_profile_files(id)? {
        let file = file_ref(&storage.profile_dir(id).join(&path))?;
        files.insert(path, file);
    }
    Ok(Some(LocalProfile {
        id: id.to_owned(),
        content: Content {
            name: record.name.clone(),
            trim_db: record.manual_trim_db,
            text,
            files,
        },
    }))
}

pub fn read_all(storage: &Storage, library: &Library) -> Result<Vec<LocalProfile>, StorageError> {
    let mut out = Vec::new();
    for id in library.profiles.keys() {
        if let Some(profile) = read_profile(storage, library, id)? {
            out.push(profile);
        }
    }
    Ok(out)
}

fn current_hash(
    storage: &Storage,
    library: &Library,
    id: &str,
) -> Result<Option<String>, StorageError> {
    Ok(read_profile(storage, library, id)?.map(|p| p.content.hash()))
}

/// [`Local::write`]: call it with the library locked against other writers.
pub fn write_profile(
    storage: &Storage,
    library: &mut Library,
    id: &str,
    expected: Option<&str>,
    content: &Content,
    files: &[crate::local::Blob],
) -> Result<Option<String>, StorageError> {
    if current_hash(storage, library, id)?.as_deref() != expected {
        return Ok(None);
    }
    // Older versions also sent impulse responses the profile no longer uses.
    // Leave them out, which removes any left here.
    let document = massiveeq_core::parse_text("", &content.text);
    let files = files
        .iter()
        .filter(|(path, _)| massiveeq_core::storage::is_shared_file(&document, path))
        .map(|(path, bytes)| (path.clone(), bytes.as_slice()))
        .collect::<Vec<_>>();
    let stored = storage.write_synced_buffers(
        library,
        id,
        &content.name,
        content.trim_db,
        &content.text,
        &files,
    )?;
    let mut normalized = content.clone();
    normalized.name = stored.name;
    normalized.trim_db = stored.manual_trim_db;
    normalized
        .files
        .retain(|path, _| massiveeq_core::storage::is_shared_file(&document, path));
    // Only verified downloads supply the matching manifest.
    if normalized.files.len() != files.len() {
        return current_hash(storage, library, id);
    }
    Ok(Some(normalized.hash()))
}

/// [`Local::delete`]: call it with the library locked against other writers.
pub fn delete_profile(
    storage: &Storage,
    library: &mut Library,
    id: &str,
    expected: &str,
) -> Result<Deleted, StorageError> {
    match current_hash(storage, library, id)? {
        None => return Ok(Deleted::Deleted),
        Some(hash) if hash != expected => return Ok(Deleted::Changed),
        Some(_) => {}
    }
    match storage.delete_profile(library, id) {
        Ok(()) => Ok(Deleted::Deleted),
        Err(StorageError::LastProfile) => Ok(Deleted::LastProfile),
        Err(error) => Err(error),
    }
}

impl Local for StorageLocal<'_> {
    fn profile(&mut self, id: &str) -> Result<Option<LocalProfile>, StorageError> {
        let _guard = LIBRARY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        read_profile(self.storage, &self.library()?, id)
    }
    fn profiles(&mut self) -> Result<Vec<LocalProfile>, StorageError> {
        let _guard = LIBRARY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        read_all(self.storage, &self.library()?)
    }

    fn read_file(&mut self, id: &str, path: &str) -> Result<Vec<u8>, StorageError> {
        let _guard = LIBRARY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Ok(std::fs::read(self.storage.profile_dir(id).join(path))?)
    }

    fn write(
        &mut self,
        id: &str,
        expected: Option<&str>,
        content: &Content,
        files: &[crate::local::Blob],
    ) -> Result<Option<String>, StorageError> {
        let _guard = LIBRARY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut library = self.library()?;
        write_profile(self.storage, &mut library, id, expected, content, files)
    }

    fn delete(&mut self, id: &str, expected: &str) -> Result<Deleted, StorageError> {
        let _guard = LIBRARY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut library = self.library()?;
        delete_profile(self.storage, &mut library, id, expected)
    }

    fn names(&mut self) -> Result<Vec<String>, StorageError> {
        let _guard = LIBRARY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Ok(self
            .library()?
            .profiles
            .values()
            .map(|p| p.name.clone())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_path_same_length_asset_is_rehashed() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("ir");
        std::fs::write(&path, b"aaa").unwrap();
        let before = file_ref(&path).unwrap();
        let other = tmp.path().join("new");
        std::fs::write(&other, b"bbb").unwrap();
        std::fs::rename(other, &path).unwrap();
        assert_ne!(before, file_ref(&path).unwrap());
    }
    #[test]
    fn impulse_responses_a_profile_no_longer_uses_are_not_kept() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let content = Content {
            name: "Room".into(),
            trim_db: 0.0,
            text: "Preamp: -2 dB\n".into(),
            files: BTreeMap::new(),
        };
        let files = [
            ("assets/old.wav".to_owned(), b"old".to_vec().into()),
            ("curves/target.json".to_owned(), b"{}".to_vec().into()),
        ];
        let written = write_profile(&storage, &mut library, "abc-1", None, &content, &files)
            .unwrap()
            .unwrap();
        assert_eq!(
            Some(written),
            current_hash(&storage, &library, "abc-1").unwrap()
        );
        assert_eq!(
            storage.profile_files("abc-1").unwrap(),
            vec!["curves/target.json"]
        );
    }
}
