//! The device's side: the profile library in the desktop storage layout.
use crate::protocol::{Content, FileRef, sha256_hex};
use massiveeq_core::{Library, Storage, StorageError};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct LocalProfile {
    pub id: String,
    pub content: Content,
}

/// What sync needs from a device. The daemon implements it over its locked
/// state; Android and tests use [`StorageLocal`].
pub trait Local {
    fn profiles(&mut self) -> Result<Vec<LocalProfile>, StorageError>;
    fn read_file(&mut self, id: &str, path: &str) -> Result<Vec<u8>, StorageError>;
    /// Create or replace a profile with exactly this content.
    fn write(
        &mut self,
        id: &str,
        content: &Content,
        files: &[(String, Vec<u8>)],
    ) -> Result<(), StorageError>;
    /// Remove a profile; Ok(false) when it is the last one and must stay.
    fn delete(&mut self, id: &str) -> Result<bool, StorageError>;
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
    for path in storage.profile_files(id)? {
        let bytes = std::fs::read(storage.profile_dir(id).join(&path))?;
        files.insert(
            path,
            FileRef {
                sha256: sha256_hex(&bytes),
                size: bytes.len() as u64,
            },
        );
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

pub fn write_profile(
    storage: &Storage,
    library: &mut Library,
    id: &str,
    content: &Content,
    files: &[(String, Vec<u8>)],
) -> Result<(), StorageError> {
    storage
        .write_synced_profile(
            library,
            id,
            &content.name,
            content.trim_db,
            &content.text,
            files,
        )
        .map(|_| ())
}

pub fn delete_profile(
    storage: &Storage,
    library: &mut Library,
    id: &str,
) -> Result<bool, StorageError> {
    if !library.profiles.contains_key(id) {
        return Ok(true);
    }
    match storage.delete_profile(library, id) {
        Ok(()) => Ok(true),
        Err(StorageError::LastProfile) => Ok(false),
        Err(error) => Err(error),
    }
}

impl Local for StorageLocal<'_> {
    fn profiles(&mut self) -> Result<Vec<LocalProfile>, StorageError> {
        read_all(self.storage, &self.library()?)
    }

    fn read_file(&mut self, id: &str, path: &str) -> Result<Vec<u8>, StorageError> {
        Ok(std::fs::read(self.storage.profile_dir(id).join(path))?)
    }

    fn write(
        &mut self,
        id: &str,
        content: &Content,
        files: &[(String, Vec<u8>)],
    ) -> Result<(), StorageError> {
        let mut library = self.library()?;
        write_profile(self.storage, &mut library, id, content, files)
    }

    fn delete(&mut self, id: &str) -> Result<bool, StorageError> {
        let mut library = self.library()?;
        delete_profile(self.storage, &mut library, id)
    }

    fn names(&mut self) -> Result<Vec<String>, StorageError> {
        Ok(self
            .library()?
            .profiles
            .values()
            .map(|p| p.name.clone())
            .collect())
    }
}
