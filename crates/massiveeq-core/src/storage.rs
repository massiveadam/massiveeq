use crate::file_io::{MAX_IMPORT_BYTES, MAX_PROFILE_BYTES, read_bytes, read_text};
use crate::{
    ChannelSelection, Convolution, ProfileDocument, ProfileInfo, RememberedDevice, parse_file,
    parse_text, serialize_profile,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use thiserror::Error;
use uuid::Uuid;

/// The bass and treble applied to a profile's target, beside its curves.
const TARGET_ADJUSTMENT_FILE: &str = "target-adjustment.json";

#[derive(Debug, Error)]
pub enum StorageError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Parse(#[from] crate::ParseError),
    #[error("profile {0} does not exist")]
    MissingProfile(String),
    #[error("profile cannot be activated: {0}")]
    InvalidProfile(String),
    #[error("state schema {found} is newer than this build supports ({supported})")]
    UnsupportedSchema { found: u32, supported: u32 },
    #[error("the final profile cannot be deleted; edit it or create another profile first")]
    LastProfile,
}

const LIBRARY_SCHEMA_VERSION: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileRecord {
    /// Identity of the last whole-profile replacement, independent of local autosaves.
    #[serde(default)]
    pub sync_base: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub manual_trim_db: f64,
}

pub const COMPARISON_BYPASS_ID: &str = "__bypass__";
pub const MAX_COMPARISON_PROFILES: usize = 9;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComparisonSet {
    pub profile_ids: Vec<String>,
    pub active_profile_id: String,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    pub last_transaction: String,
    pub schema_version: u32,
    #[serde(default)]
    pub profiles: BTreeMap<String, ProfileRecord>,
    #[serde(default)]
    pub assignments: HashMap<String, String>,
    #[serde(default)]
    pub bypassed_devices: HashSet<String>,
    #[serde(default)]
    pub remembered_devices: HashMap<String, RememberedDevice>,
    #[serde(default)]
    pub global_bypass: bool,
    #[serde(default)]
    pub comparison_sets: HashMap<String, ComparisonSet>,
    /// Per-output volume handling, by device storage key.
    #[serde(default)]
    pub volume: HashMap<String, crate::VolumeSettings>,
}

impl Library {
    pub fn check_sync_base(&self, id: &str, base: &str) -> Result<(), String> {
        if self.profiles.get(id).is_some_and(|p| p.sync_base == base) {
            Ok(())
        } else {
            Err("This profile changed during sync. Copy your edits before reloading it.".into())
        }
    }
}

impl Default for Library {
    fn default() -> Self {
        Self {
            last_transaction: String::new(),
            schema_version: LIBRARY_SCHEMA_VERSION,
            profiles: BTreeMap::new(),
            assignments: HashMap::new(),
            bypassed_devices: HashSet::new(),
            remembered_devices: HashMap::new(),
            global_bypass: false,
            comparison_sets: HashMap::new(),
            volume: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Storage {
    data_dir: PathBuf,
    state_path: PathBuf,
}

// Library writers serialize their read/modify/write operations. Also exclude
// recovery by read-only clients while the two renames are in progress.
static COMMIT: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Storage {
    pub fn discover() -> Result<Self, StorageError> {
        let data = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("massiveeq");
        let config = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("massiveeq");
        Self::new(data, config)
    }

    pub fn new(data_dir: PathBuf, config_dir: PathBuf) -> Result<Self, StorageError> {
        create_private_dirs(data_dir.join("profiles"))?;
        create_private_dirs(&config_dir)?;
        Ok(Self {
            data_dir,
            state_path: config_dir.join("state.json"),
        })
    }

    /// Where state.json (and sync.json) live.
    pub fn config_dir(&self) -> &Path {
        self.state_path.parent().unwrap_or_else(|| Path::new("."))
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn load_library(&self) -> Result<Library, StorageError> {
        let _guard = COMMIT.lock().unwrap_or_else(|e| e.into_inner());
        if !self.state_path.try_exists()? {
            return Ok(Library::default());
        }
        let mut library: Library = serde_json::from_slice(&fs::read(&self.state_path)?)?;
        if library.schema_version > LIBRARY_SCHEMA_VERSION {
            return Err(StorageError::UnsupportedSchema {
                found: library.schema_version,
                supported: LIBRARY_SCHEMA_VERSION,
            });
        }
        self.recover(&library)?;
        library.schema_version = LIBRARY_SCHEMA_VERSION;
        Ok(library)
    }

    // A journal holds the previous directory (or just profile.txt for a
    // local edit). The manifest rename is the commit point. Recovery can be
    // interrupted and repeated, including between removal and restoration.
    fn recover(&self, library: &Library) -> Result<(), StorageError> {
        let journal = self.data_dir.join("profiles/.rollback");
        if !journal.try_exists()? {
            return Ok(());
        }
        let (id, transaction): (String, String) =
            serde_json::from_slice(&fs::read(journal.join("intent"))?)?;
        if !library.profiles.contains_key(&id) || !valid_id(&id) {
            return Err(StorageError::InvalidProfile(
                "Invalid recovery record".into(),
            ));
        }
        if transaction != library.last_transaction {
            let old = journal.join("directory");
            if old.try_exists()? {
                let root = self.profile_dir(&id);
                if root.try_exists()? {
                    fs::remove_dir_all(&root)?;
                }
                fs::rename(old, root)?;
            }
            let text = journal.join("text");
            if text.try_exists()? {
                fs::rename(text, self.profile_path(&id))?;
            }
        }
        // Retire the journal atomically before best-effort garbage collection.
        let trash = self
            .data_dir
            .join("profiles")
            .join(format!(".retired-{}", Uuid::new_v4()));
        fs::rename(journal, &trash)?;
        let _ = fs::remove_dir_all(trash);
        Ok(())
    }

    fn replace(
        &self,
        library: &mut Library,
        record: ProfileRecord,
        text: &str,
        staged: Option<tempfile::TempDir>,
    ) -> Result<ProfileInfo, StorageError> {
        let _guard = COMMIT.lock().unwrap_or_else(|e| e.into_inner());
        self.recover(library)?;
        let id = &record.id;
        let mut next = library.clone();
        next.profiles.insert(id.clone(), record.clone());
        next.last_transaction = Uuid::new_v4().to_string();
        let root = self.profile_dir(id);
        let parent = self.data_dir.join("profiles");
        let journal = parent.join(".rollback");
        let replacing = library.profiles.contains_key(id);
        if replacing {
            let temp = tempfile::tempdir_in(&parent)?;
            atomic_write(
                &temp.path().join("intent"),
                &serde_json::to_vec(&(id, &next.last_transaction))?,
            )?;
            fs::rename(temp.path(), &journal)?;
        }
        let result = (|| {
            if let Some(staged) = staged {
                atomic_write(&staged.path().join("profile.txt"), text.as_bytes())?;
                if replacing {
                    fs::rename(&root, journal.join("directory"))?;
                } else if root.try_exists()? {
                    fs::remove_dir_all(&root)?;
                }
                fs::rename(staged.path(), root)?;
            } else {
                fs::hard_link(self.profile_path(id), journal.join("text"))?;
                atomic_write(&self.profile_path(id), text.as_bytes())?;
            }
            let info = self.get_profile(&record)?;
            self.save_library(&next)?;
            Ok(info)
        })();
        if result.is_ok() {
            *library = next;
            let _ = self.recover(library);
        } else {
            self.recover(library)?;
        }
        result
    }

    pub fn save_library(&self, library: &Library) -> Result<(), StorageError> {
        atomic_write(&self.state_path, &serde_json::to_vec_pretty(library)?)
    }

    pub fn profile_dir(&self, id: &str) -> PathBuf {
        self.data_dir.join("profiles").join(id)
    }
    pub fn profile_path(&self, id: &str) -> PathBuf {
        self.profile_dir(id).join("profile.txt")
    }

    pub fn list_profiles(&self, library: &Library) -> Result<Vec<ProfileInfo>, StorageError> {
        let mut profiles = library
            .profiles
            .values()
            .map(|record| self.get_profile(record))
            .collect::<Result<Vec<_>, _>>()?;
        crate::sort_profiles(&mut profiles);
        Ok(profiles)
    }

    pub fn get_profile(&self, record: &ProfileRecord) -> Result<ProfileInfo, StorageError> {
        let text = read_text(&self.profile_path(&record.id), MAX_PROFILE_BYTES)?;
        let parsed = parse_text(record.name.clone(), &text);
        let impulse_layout = self
            .validate_stored_convolutions(&record.id, &parsed)
            .ok()
            .and_then(|()| parsed.convolutions.first())
            .and_then(|convolution| {
                let path = self.profile_dir(&record.id).join(&convolution.path);
                let (_, _, channels) = crate::pipewire::audio_file_info(&path)?;
                crate::ImpulseLayout::from_channels(channels)
            });
        Ok(ProfileInfo {
            sync_base: record.sync_base.clone(),
            id: record.id.clone(),
            name: record.name.clone(),
            text,
            manual_trim_db: record.manual_trim_db,
            activatable: parsed.is_activatable(),
            diagnostics: parsed.diagnostics,
            impulse_layout,
        })
    }

    pub fn create_profile(
        &self,
        library: &mut Library,
        name: &str,
    ) -> Result<ProfileInfo, StorageError> {
        let id = Uuid::new_v4().to_string();
        let record = ProfileRecord {
            sync_base: Uuid::new_v4().to_string(),
            id: id.clone(),
            name: unique_name(library, name),
            manual_trim_db: 0.0,
        };
        create_private_dirs(self.profile_dir(&id).join("assets"))?;
        let profile = ProfileDocument::empty(record.name.clone());
        atomic_write(
            &self.profile_path(&id),
            serialize_profile(&profile).as_bytes(),
        )?;
        let info = self.get_profile(&record)?;
        let mut next = library.clone();
        next.profiles.insert(id, record);
        self.save_library(&next)?;
        *library = next;
        Ok(info)
    }

    pub fn put_profile(
        &self,
        library: &mut Library,
        id: &str,
        name: &str,
        text: &str,
        manual_trim_db: f64,
    ) -> Result<ProfileInfo, StorageError> {
        if !manual_trim_db.is_finite() {
            return Err(StorageError::InvalidProfile(
                "manual trim must be a finite number".into(),
            ));
        }
        validate_text_size(text)?;
        let parsed = parse_text(name, text);
        if !parsed.is_activatable() {
            let message = parsed
                .diagnostics
                .iter()
                .map(|d| format!("{}:{}: {}", d.source, d.line, d.message))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(StorageError::InvalidProfile(message));
        }
        self.validate_stored_convolutions(id, &parsed)?;
        let record = library
            .profiles
            .get(id)
            .cloned()
            .ok_or_else(|| StorageError::MissingProfile(id.into()))?;
        let mut record = record;
        record.name = name.trim().to_owned();
        record.manual_trim_db = manual_trim_db.clamp(-24.0, 24.0);
        self.replace(library, record, text, None)
    }

    pub fn import_profile(
        &self,
        library: &mut Library,
        source: &Path,
    ) -> Result<ProfileInfo, StorageError> {
        let source = source.canonicalize()?;
        let root = source
            .parent()
            .ok_or_else(|| StorageError::InvalidProfile("Missing import folder".into()))?;
        let mut parsed = parse_file(&source)?;
        if !parsed.is_activatable() {
            let message = parsed
                .diagnostics
                .iter()
                .filter(|d| matches!(d.level, crate::DiagnosticLevel::Error))
                .map(|d| format!("{}:{}: {}", d.source, d.line, d.message))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(StorageError::InvalidProfile(message));
        }
        if parsed.convolutions.len() > 4 {
            return Err(StorageError::InvalidProfile(
                "At most four convolutions are supported".into(),
            ));
        }
        let id = Uuid::new_v4().to_string();
        parsed.name = unique_name(library, &parsed.name);
        let profile_dir = self.profile_dir(&id);
        let asset_dir = profile_dir.join("assets");
        create_private_dirs(&asset_dir)?;
        let convolution_count = parsed.convolutions.len();
        for convolution in &mut parsed.convolutions {
            convolution.path = convolution.path.canonicalize()?;
            if !convolution.path.starts_with(root) {
                return Err(StorageError::InvalidProfile(
                    "Impulse responses must be inside the imported profile folder".into(),
                ));
            }
            crate::file_io::open_regular(&convolution.path, MAX_IMPORT_BYTES)?;
            let Some((frames, sample_rate, ir_channels)) =
                crate::pipewire::audio_file_info(&convolution.path)
            else {
                return Err(StorageError::InvalidProfile(format!(
                    "Could not read convolution file {} with libsndfile",
                    convolution.path.display()
                )));
            };
            if frames <= 0
                || !(8_000..=384_000).contains(&sample_rate)
                || frames as f64 / sample_rate as f64 > 10.0
            {
                return Err(StorageError::InvalidProfile(format!(
                    "Convolution file {} is longer than the 10 second version 1 limit",
                    convolution.path.display()
                )));
            }
            crate::validate_impulse(ir_channels, convolution.channels, convolution_count)
                .map_err(StorageError::InvalidProfile)?;
            let file_name = convolution
                .path
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or("impulse.wav");
            let destination = unique_asset_path(&asset_dir, file_name);
            atomic_write(
                &destination,
                &read_bytes(&convolution.path, MAX_IMPORT_BYTES)?,
            )?;
            convolution.path =
                PathBuf::from("assets").join(destination.file_name().expect("asset filename"));
        }
        let text = serialize_profile(&parsed);
        validate_text_size(&text)?;
        atomic_write(&profile_dir.join("profile.txt"), text.as_bytes())?;
        let record = ProfileRecord {
            sync_base: Uuid::new_v4().to_string(),
            id: id.clone(),
            name: parsed.name.clone(),
            manual_trim_db: 0.0,
        };
        let info = self.get_profile(&record)?;
        let mut next = library.clone();
        next.profiles.insert(id, record);
        self.save_library(&next)?;
        *library = next;
        Ok(info)
    }

    pub fn set_convolution(
        &self,
        library: &Library,
        id: &str,
        source: &Path,
        channels: ChannelSelection,
    ) -> Result<ProfileInfo, StorageError> {
        let record = library
            .profiles
            .get(id)
            .ok_or_else(|| StorageError::MissingProfile(id.into()))?;
        crate::file_io::open_regular(source, MAX_IMPORT_BYTES)?;
        let Some((frames, sample_rate, ir_channels)) = crate::pipewire::audio_file_info(source)
        else {
            return Err(StorageError::InvalidProfile(format!(
                "Could not read convolution file {} with libsndfile",
                source.display()
            )));
        };
        if frames <= 0
            || !(8_000..=384_000).contains(&sample_rate)
            || frames as f64 / sample_rate as f64 > 10.0
        {
            return Err(StorageError::InvalidProfile(
                "Convolution files are limited to 10 seconds".into(),
            ));
        }
        // Multichannel IRs feed both ears, whatever channel was picked.
        let channels = match crate::ImpulseLayout::from_channels(ir_channels) {
            Some(layout) if layout.is_matrix() => ChannelSelection::All,
            _ => channels,
        };
        crate::validate_impulse(ir_channels, channels, 1).map_err(StorageError::InvalidProfile)?;

        let asset_dir = self.profile_dir(id).join("assets");
        create_private_dirs(&asset_dir)?;
        let file_name = source
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("impulse.wav");
        let destination = unique_asset_path(&asset_dir, file_name);
        atomic_write(&destination, &read_bytes(source, MAX_IMPORT_BYTES)?)?;

        let text = read_text(&self.profile_path(id), MAX_PROFILE_BYTES)?;
        let mut document = parse_text(&record.name, &text);
        // The IR replaces any previous one; EQ stays and is applied on top.
        document.convolutions.clear();
        document.convolutions.push(Convolution {
            channels,
            path: PathBuf::from("assets").join(destination.file_name().expect("asset filename")),
        });
        atomic_write(
            &self.profile_path(id),
            serialize_profile(&document).as_bytes(),
        )?;
        self.get_profile(record)
    }

    /// The files in a profile's folder besides `profile.txt`, as relative
    /// paths with `/` separators (`assets/ir.wav`, `curves/target.json`).
    /// Only paths sync can carry are listed; see [`is_sync_path`].
    pub fn profile_files(&self, id: &str) -> Result<Vec<String>, StorageError> {
        let root = self.profile_dir(id);
        let mut files = Vec::new();
        for folder in SYNC_FOLDERS {
            let Ok(entries) = fs::read_dir(root.join(folder)) else {
                continue;
            };
            for entry in entries {
                let entry = entry?;
                if !entry.file_type()?.is_file() {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let path = format!("{folder}/{name}");
                if is_sync_path(&path) {
                    files.push(path);
                }
            }
        }
        let text = read_text(&self.profile_path(id), MAX_PROFILE_BYTES)?;
        for ir in parse_text("", &text).convolutions {
            if !files.iter().any(|path| Path::new(path) == ir.path) {
                return Err(StorageError::InvalidProfile(format!(
                    "Missing or non-portable impulse response: {}",
                    ir.path.display()
                )));
            }
        }
        files.sort();
        Ok(files)
    }

    /// [`Self::profile_files`] without the impulse responses the profile no
    /// longer uses, for sync. Replacing or removing an impulse response leaves
    /// the old file behind (an editor may still undo to it); other devices
    /// need only the ones in use, and Android loads every asset it is sent.
    pub fn shared_profile_files(&self, id: &str) -> Result<Vec<String>, StorageError> {
        let text = read_text(&self.profile_path(id), MAX_PROFILE_BYTES)?;
        let document = parse_text("", &text);
        Ok(self
            .profile_files(id)?
            .into_iter()
            .filter(|path| is_shared_file(&document, path))
            .collect())
    }

    /// Writes a whole profile received from sync: its record, its text, and
    /// exactly `files` in its folder. Creates the profile when `id` is new.
    /// Text and assets are validated together before replacing stored files.
    pub fn write_synced_profile(
        &self,
        library: &mut Library,
        id: &str,
        name: &str,
        manual_trim_db: f64,
        text: &str,
        files: &[(String, Vec<u8>)],
    ) -> Result<ProfileInfo, StorageError> {
        let buffers = files
            .iter()
            .map(|(path, bytes)| (path.clone(), bytes.as_slice()))
            .collect::<Vec<_>>();
        self.write_synced_buffers(library, id, name, manual_trim_db, text, &buffers)
    }

    pub fn write_synced_buffers(
        &self,
        library: &mut Library,
        id: &str,
        name: &str,
        manual_trim_db: f64,
        text: &str,
        files: &[(String, &[u8])],
    ) -> Result<ProfileInfo, StorageError> {
        if !valid_id(id) {
            return Err(StorageError::InvalidProfile(format!(
                "bad profile id {id:?}"
            )));
        }
        if let Some((path, _)) = files.iter().find(|(path, _)| !is_sync_path(path)) {
            return Err(StorageError::InvalidProfile(format!(
                "bad file path {path:?}"
            )));
        }
        validate_text_size(text)?;
        let parsed = parse_text(name, text);
        if !parsed.is_activatable() || !manual_trim_db.is_finite() {
            return Err(StorageError::InvalidProfile(
                "Invalid synced profile".into(),
            ));
        }
        if files.len() > 128
            || files
                .iter()
                .any(|(_, bytes)| bytes.len() > MAX_IMPORT_BYTES)
        {
            return Err(StorageError::InvalidProfile(
                "Profile assets exceed size limits".into(),
            ));
        }
        let staged = tempfile::tempdir_in(self.data_dir.join("profiles"))?;
        let mut staged_blobs = HashMap::new();
        for (path, bytes) in files {
            let dest = staged.path().join(path);
            if let Some(source) = staged_blobs.get(&(bytes.as_ptr(), bytes.len())) {
                create_private_dirs(dest.parent().unwrap())?;
                fs::hard_link(source, &dest)?;
            } else {
                atomic_write(&dest, bytes)?;
                staged_blobs.insert((bytes.as_ptr(), bytes.len()), dest);
            }
        }
        validate_convolutions(staged.path(), &parsed)?;
        let trim = manual_trim_db.clamp(-24.0, 24.0);
        create_private_dirs(staged.path().join("assets"))?;
        let record = ProfileRecord {
            sync_base: Uuid::new_v4().to_string(),
            id: id.to_owned(),
            name: if name.trim().is_empty() {
                "Untitled Profile".to_owned()
            } else {
                name.trim().to_owned()
            },
            manual_trim_db: trim,
        };
        self.replace(library, record, text, Some(staged))
    }

    pub fn delete_profile(&self, library: &mut Library, id: &str) -> Result<(), StorageError> {
        if library.profiles.len() == 1 && library.profiles.contains_key(id) {
            return Err(StorageError::LastProfile);
        }
        let mut next = library.clone();
        if next.profiles.remove(id).is_none() {
            return Err(StorageError::MissingProfile(id.into()));
        }
        next.assignments.retain(|_, assigned| assigned != id);
        next.comparison_sets.retain(|_, comparison| {
            comparison.profile_ids.retain(|profile_id| profile_id != id);
            if comparison.active_profile_id == id {
                comparison.active_profile_id =
                    comparison.profile_ids.first().cloned().unwrap_or_default();
            }
            comparison.profile_ids.len() >= 2
        });
        self.save_library(&next)?;
        *library = next;
        let _ = fs::remove_dir_all(self.profile_dir(id));
        Ok(())
    }

    /// Save (or with `None`, remove) a measurement or target curve shown
    /// behind this profile's EQ. Replacing a curve also clears its provenance
    /// metadata, since it was declared for the old data. Returns the
    /// profile's curves afterwards.
    pub fn set_curve(
        &self,
        library: &Library,
        id: &str,
        kind: crate::CurveKind,
        source: Option<&Path>,
    ) -> Result<crate::Curves, StorageError> {
        if !library.profiles.contains_key(id) {
            return Err(StorageError::MissingProfile(id.into()));
        }
        let directory = self.profile_dir(id).join("curves");
        let destination = directory.join(kind.file_name());
        match source {
            Some(source) => {
                let text = read_text(source, MAX_PROFILE_BYTES)?;
                crate::parse_curve(&text, kind).map_err(StorageError::InvalidProfile)?;
                create_private_dirs(&directory)?;
                let sidecar = directory.join(kind.metadata_file_name());
                if sidecar.exists() {
                    fs::remove_file(sidecar)?;
                }
                atomic_write(&destination, text.as_bytes())?;
                // Placements belong to the measurement they were taken with.
                if kind == crate::CurveKind::Measurement {
                    remove_measurement_set(&directory)?;
                    remove_placements(&directory)?;
                }
            }
            None => {
                if destination.exists() {
                    fs::remove_file(&destination)?;
                }
                let sidecar = directory.join(kind.metadata_file_name());
                if sidecar.exists() {
                    fs::remove_file(sidecar)?;
                }
                if kind == crate::CurveKind::Measurement {
                    remove_measurement_set(&directory)?;
                    remove_placements(&directory)?;
                }
            }
        }
        Ok(self.curves(id))
    }

    /// Add another measurement of the same headphone, taken after putting it
    /// on again, or with `None` remove every placement. Needs a measurement.
    pub fn add_placement(
        &self,
        library: &Library,
        id: &str,
        source: Option<&Path>,
    ) -> Result<crate::Curves, StorageError> {
        if !library.profiles.contains_key(id) {
            return Err(StorageError::MissingProfile(id.into()));
        }
        let directory = self.profile_dir(id).join("curves");
        let Some(source) = source else {
            remove_placements(&directory)?;
            return Ok(self.curves(id));
        };
        if directory.join("measurements.json").exists() {
            return Err(StorageError::InvalidProfile(
                "Open Measurements to add or remove per-ear takes.".into(),
            ));
        }
        if !directory
            .join(crate::CurveKind::Measurement.file_name())
            .exists()
        {
            return Err(StorageError::InvalidProfile(
                "load a measurement before adding placements".into(),
            ));
        }
        let existing = placement_files(&directory);
        if existing.len() >= crate::MAX_PLACEMENTS {
            return Err(StorageError::InvalidProfile(format!(
                "a measurement can have at most {} placements",
                crate::MAX_PLACEMENTS
            )));
        }
        let text = read_text(source, MAX_PROFILE_BYTES)?;
        crate::parse_curve(&text, crate::CurveKind::Measurement)
            .map_err(StorageError::InvalidProfile)?;
        let next = existing
            .iter()
            .filter_map(|path| placement_number(path))
            .max()
            .unwrap_or(0)
            + 1;
        atomic_write(
            &directory.join(format!("placement-{next:02}.txt")),
            text.as_bytes(),
        )?;
        Ok(self.curves(id))
    }

    /// Replace the user-declared provenance of an existing curve. The curve
    /// must already be stored; metadata for a missing curve would be
    /// orphaned. Strings are trimmed and length-limited before saving.
    pub fn set_curve_metadata(
        &self,
        library: &Library,
        id: &str,
        kind: crate::CurveKind,
        metadata: crate::CurveMetadata,
    ) -> Result<crate::Curves, StorageError> {
        if !library.profiles.contains_key(id) {
            return Err(StorageError::MissingProfile(id.into()));
        }
        let directory = self.profile_dir(id).join("curves");
        if kind == crate::CurveKind::Measurement
            && let Some(mut stored) = read_measurement_set(&directory)
        {
            stored.metadata = Some(validate_curve_metadata(metadata)?);
            atomic_write(
                &directory.join("measurements.json"),
                &serde_json::to_vec(&stored)?,
            )?;
            return Ok(self.curves(id));
        }
        if !directory.join(kind.file_name()).exists() {
            return Err(StorageError::InvalidProfile(format!(
                "no {kind:?} curve is stored for this profile"
            )));
        }
        let metadata = validate_curve_metadata(metadata)?;
        atomic_write(
            &directory.join(kind.metadata_file_name()),
            &serde_json::to_vec_pretty(&metadata)?,
        )?;
        Ok(self.curves(id))
    }

    /// Save the bass and treble applied to this profile's target. It is the
    /// listener's taste, so it stays when the target is replaced.
    pub fn set_target_adjustment(
        &self,
        library: &Library,
        id: &str,
        adjustment: crate::TargetAdjustment,
    ) -> Result<crate::Curves, StorageError> {
        if !library.profiles.contains_key(id) {
            return Err(StorageError::MissingProfile(id.into()));
        }
        let limit = crate::preference::ADJUSTMENT_LIMIT_DB;
        if ![adjustment.bass_db, adjustment.treble_db]
            .iter()
            .all(|gain| gain.is_finite() && gain.abs() <= limit)
        {
            return Err(StorageError::InvalidProfile(format!(
                "target bass and treble must be within ±{limit} dB"
            )));
        }
        let directory = self.profile_dir(id).join("curves");
        let path = directory.join(TARGET_ADJUSTMENT_FILE);
        if adjustment.is_neutral() {
            if path.exists() {
                fs::remove_file(path)?;
            }
        } else {
            create_private_dirs(&directory)?;
            atomic_write(&path, &serde_json::to_vec_pretty(&adjustment)?)?;
        }
        Ok(self.curves(id))
    }

    /// The curves saved with a profile; unreadable files are left out. A
    /// missing or malformed metadata sidecar never hides a valid curve.
    pub fn curves(&self, id: &str) -> crate::Curves {
        let directory = self.profile_dir(id).join("curves");
        let read = |kind: crate::CurveKind| {
            crate::parse_curve(
                &fs::read_to_string(directory.join(kind.file_name())).ok()?,
                kind,
            )
            .ok()
        };
        let read_metadata = |kind: crate::CurveKind| {
            serde_json::from_slice(&fs::read(directory.join(kind.metadata_file_name())).ok()?).ok()
        };
        let measurement = read(crate::CurveKind::Measurement);
        let placements = if measurement.is_some() {
            placement_files(&directory)
                .iter()
                .filter_map(|path| {
                    crate::parse_curve(
                        &fs::read_to_string(path).ok()?,
                        crate::CurveKind::Measurement,
                    )
                    .ok()
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut curves = crate::Curves {
            measurement,
            target: read(crate::CurveKind::Target),
            measurement_metadata: read_metadata(crate::CurveKind::Measurement),
            target_metadata: read_metadata(crate::CurveKind::Target),
            placements,
            measurement_set: None,
            measurement_channels: None,
            target_adjustment: fs::read(directory.join(TARGET_ADJUSTMENT_FILE))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default(),
        };
        if let Some(stored) = read_measurement_set(&directory)
            && let Ok(averages) = stored.set.averages()
        {
            curves.measurement = Some(averages.merged());
            curves.measurement_channels =
                (stored.set.output == crate::MeasurementOutput::Separate).then_some(averages);
            curves.measurement_metadata = stored.metadata;
            curves.measurement_set = Some(stored.set);
            curves.placements.clear();
        }
        curves
    }

    /// Save original takes and options together. The derived average never
    /// replaces its inputs; an invalid request leaves existing curves intact.
    pub fn set_measurements(
        &self,
        library: &Library,
        id: &str,
        set: crate::MeasurementSet,
    ) -> Result<crate::Curves, StorageError> {
        if !library.profiles.contains_key(id) {
            return Err(StorageError::MissingProfile(id.into()));
        }
        set.averages().map_err(StorageError::InvalidProfile)?;
        let previous = self.curves(id);
        let unchanged = previous
            .measurement_set
            .as_ref()
            .is_some_and(|old| old.takes == set.takes)
            || (previous.measurement_set.is_none()
                && previous.measurement.as_ref().is_some_and(|measurement| {
                    let old = std::iter::once(measurement)
                        .chain(&previous.placements)
                        .collect::<Vec<_>>();
                    old.len() == set.takes.len()
                        && old.iter().zip(&set.takes).all(|(points, take)| {
                            take.ear == crate::MeasurementEar::Both && **points == take.points
                        })
                }));
        let stored = StoredMeasurementSet {
            set,
            metadata: if unchanged {
                previous.measurement_metadata
            } else {
                None
            },
        };
        let directory = self.profile_dir(id).join("curves");
        atomic_write(
            &directory.join("measurements.json"),
            &serde_json::to_vec(&stored)?,
        )?;
        Ok(self.curves(id))
    }

    pub fn export_profile(
        &self,
        library: &Library,
        id: &str,
        destination: &Path,
    ) -> Result<(), StorageError> {
        if !library.profiles.contains_key(id) {
            return Err(StorageError::MissingProfile(id.into()));
        }
        let export = self.export_contents(library, id)?;
        export.write_new(destination)?;
        Ok(())
    }

    pub fn export_contents(
        &self,
        library: &Library,
        id: &str,
    ) -> Result<ExportedProfile, StorageError> {
        let record = library
            .profiles
            .get(id)
            .ok_or_else(|| StorageError::MissingProfile(id.into()))?;
        let profile = self.get_profile(record)?;
        self.validate_stored_convolutions(id, &parse_text(&record.name, &profile.text))?;
        let files = self
            .profile_files(id)?
            .into_iter()
            .filter(|path| path.starts_with("assets/"))
            .map(|path| {
                Ok((
                    path.clone(),
                    read_bytes(&self.profile_dir(id).join(&path), MAX_IMPORT_BYTES)?,
                ))
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        Ok(ExportedProfile {
            text: profile.text,
            files,
        })
    }

    pub fn parsed_profile(
        &self,
        library: &Library,
        id: &str,
    ) -> Result<(ProfileDocument, f64), StorageError> {
        let record = library
            .profiles
            .get(id)
            .ok_or_else(|| StorageError::MissingProfile(id.into()))?;
        let text = read_text(&self.profile_path(id), MAX_PROFILE_BYTES)?;
        Ok((parse_text(&record.name, &text), record.manual_trim_db))
    }

    fn validate_stored_convolutions(
        &self,
        id: &str,
        profile: &ProfileDocument,
    ) -> Result<(), StorageError> {
        if profile.convolutions.is_empty() {
            return Ok(());
        }
        validate_convolutions(&self.profile_dir(id), profile)
    }
}

const MAX_METADATA_SOURCE_LEN: usize = 2048;
const MAX_METADATA_FIELD_LEN: usize = 256;

/// Trim metadata strings and enforce their length bounds.
/// A profile's placement files, oldest first.
fn placement_files(directory: &Path) -> Vec<std::path::PathBuf> {
    let mut files = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| placement_number(path).is_some())
        .collect::<Vec<_>>();
    files.sort_by_key(|path| placement_number(path));
    files
}

fn placement_number(path: &Path) -> Option<u32> {
    path.file_name()?
        .to_str()?
        .strip_prefix("placement-")?
        .strip_suffix(".txt")?
        .parse()
        .ok()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredMeasurementSet {
    set: crate::MeasurementSet,
    metadata: Option<crate::CurveMetadata>,
}

fn read_measurement_set(directory: &Path) -> Option<StoredMeasurementSet> {
    let stored: StoredMeasurementSet =
        serde_json::from_slice(&fs::read(directory.join("measurements.json")).ok()?).ok()?;
    stored.set.averages().ok()?;
    Some(stored)
}

fn remove_measurement_set(directory: &Path) -> Result<(), StorageError> {
    let path = directory.join("measurements.json");
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn remove_placements(directory: &Path) -> Result<(), StorageError> {
    for path in placement_files(directory) {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn validate_curve_metadata(
    metadata: crate::CurveMetadata,
) -> Result<crate::CurveMetadata, StorageError> {
    let metadata = crate::CurveMetadata {
        source: metadata.source.trim().to_owned(),
        fixture: metadata.fixture.trim().to_owned(),
        baseline: metadata.baseline.trim().to_owned(),
        ..metadata
    };
    let check = |field: &str, value: &str, limit: usize| {
        if value.chars().count() > limit {
            Err(StorageError::InvalidProfile(format!(
                "curve metadata {field} is limited to {limit} characters"
            )))
        } else {
            Ok(())
        }
    };
    check("source", &metadata.source, MAX_METADATA_SOURCE_LEN)?;
    check("fixture", &metadata.fixture, MAX_METADATA_FIELD_LEN)?;
    check("baseline", &metadata.baseline, MAX_METADATA_FIELD_LEN)?;
    Ok(metadata)
}

/// Profile subfolders whose files sync carries.
/// Whether a profile's file goes with it to other devices: every curve, and
/// the impulse responses its text uses.
pub fn is_shared_file(document: &ProfileDocument, path: &str) -> bool {
    path.strip_prefix("assets/").is_none_or(|name| {
        document
            .convolutions
            .iter()
            .any(|convolution| convolution.path.file_name().and_then(|n| n.to_str()) == Some(name))
    })
}

pub const SYNC_FOLDERS: [&str; 2] = ["assets", "curves"];

/// A profile-relative file path sync may carry: one level inside `assets/`
/// or `curves/`, with a plain file name.
pub fn is_sync_path(path: &str) -> bool {
    let Some((folder, name)) = path.split_once('/') else {
        return false;
    };
    SYNC_FOLDERS.contains(&folder)
        && !name.is_empty()
        && name.len() <= 200
        && name != "."
        && name != ".."
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._()+,-".contains(c))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    create_private_dirs(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path)
        .map_err(|error| StorageError::Io(error.error))?;
    Ok(())
}

fn unique_name(library: &Library, requested: &str) -> String {
    let base = if requested.trim().is_empty() {
        "Untitled Profile"
    } else {
        requested.trim()
    };
    if !library.profiles.values().any(|p| p.name == base) {
        return base.to_owned();
    }
    for number in 2.. {
        let candidate = format!("{base} {number}");
        if !library.profiles.values().any(|p| p.name == candidate) {
            return candidate;
        }
    }
    unreachable!()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn unique_asset_path(dir: &Path, file_name: &str) -> PathBuf {
    if file_name.len() > 180 || !is_sync_path(&format!("assets/{file_name}")) {
        return dir.join(format!("impulse-{}.wav", Uuid::new_v4()));
    }
    let requested = dir.join(file_name);
    if !requested.exists() {
        return requested;
    }
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|v| v.to_str())
        .unwrap_or("impulse");
    let extension = Path::new(file_name)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("wav");
    for number in 2.. {
        let candidate = dir.join(format!("{stem}-{number}.{extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod sync_tests {
    use super::*;

    #[test]
    fn synced_text_and_assets_are_validated_before_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        storage
            .write_synced_profile(&mut library, "abc", "Good", 0.0, "Preamp: -2 dB", &[])
            .unwrap();
        for text in [
            "Include: child.txt".to_owned(),
            "Convolution: /tmp/ir.wav".into(),
            "Convolution: assets/missing.wav".into(),
            "x".repeat(MAX_PROFILE_BYTES + 1),
        ] {
            assert!(
                storage
                    .write_synced_profile(&mut library, "abc", "Bad", 0.0, &text, &[])
                    .is_err()
            );
            assert_eq!(
                storage.get_profile(&library.profiles["abc"]).unwrap().text,
                "Preamp: -2 dB"
            );
        }
    }

    #[test]
    fn export_does_not_replace_existing_files() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("profile.txt");
        let export = ExportedProfile {
            text: "Preamp: -3 dB".into(),
            files: vec![],
        };
        export.write_new(&path).unwrap();
        assert!(export.write_new(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), export.text);
        let assets = temp.path().join("assets");
        std::fs::create_dir(&assets).unwrap();
        std::fs::write(assets.join("ir.wav"), "original").unwrap();
        let export = ExportedProfile {
            text: "Preamp: -4 dB".into(),
            files: vec![("assets/ir.wav".into(), b"new".to_vec())],
        };
        assert!(export.write_new(&temp.path().join("other.txt")).is_err());
        assert_eq!(std::fs::read(assets.join("ir.wav")).unwrap(), b"original");
        assert!(!temp.path().join("other.txt").exists());
    }

    #[test]
    fn synced_profiles_replace_their_files() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let files = vec![
            ("assets/ir.wav".to_owned(), b"one".to_vec()),
            ("curves/target.json".to_owned(), b"{}".to_vec()),
        ];
        let info = storage
            .write_synced_profile(
                &mut library,
                "abc-1",
                " Synced ",
                99.0,
                "Preamp: -2 dB\n",
                &files,
            )
            .unwrap();
        assert_eq!(info.name, "Synced");
        assert_eq!(info.manual_trim_db, 24.0);
        assert_eq!(
            storage.profile_files("abc-1").unwrap(),
            vec!["assets/ir.wav", "curves/target.json"]
        );
        storage
            .write_synced_profile(&mut library, "abc-1", "Synced", 0.0, "", &files[..1])
            .unwrap();
        assert_eq!(
            storage.profile_files("abc-1").unwrap(),
            vec!["assets/ir.wav"]
        );
        assert_eq!(
            storage.load_library().unwrap().profiles["abc-1"].name,
            "Synced"
        );
    }

    #[test]
    fn sync_paths_stay_inside_the_profile() {
        assert!(is_sync_path("assets/IR 48k (L).wav"));
        assert!(is_sync_path("curves/measurements.json"));
        for bad in [
            "profile.txt",
            "assets/../x",
            "assets/.hidden",
            "other/x",
            "assets/a/b",
            "assets/",
        ] {
            assert!(!is_sync_path(bad), "{bad}");
        }
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        assert!(
            storage
                .write_synced_profile(
                    &mut library,
                    "x",
                    "X",
                    0.0,
                    "",
                    &[("assets/../../evil".into(), vec![])]
                )
                .is_err()
        );
        assert!(
            storage
                .write_synced_profile(&mut library, "../x", "X", 0.0, "", &[])
                .is_err()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_measurements_round_trip_and_do_not_change_eq_or_target() {
        use crate::{
            CurveKind, MeasurementEar, MeasurementOutput, MeasurementSet, MeasurementTake,
        };
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "Takes").unwrap();
        let source = temp.path().join("target.txt");
        fs::write(
            &source,
            (0..30)
                .map(|i| format!("{} 0\n", 20.0 * 1000.0_f64.powf(i as f64 / 29.0)))
                .collect::<String>(),
        )
        .unwrap();
        let before = storage
            .set_curve(&library, &profile.id, CurveKind::Target, Some(&source))
            .unwrap();
        let points = crate::parse_curve(
            &fs::read_to_string(&source).unwrap(),
            CurveKind::Measurement,
        )
        .unwrap();
        let mut set = MeasurementSet {
            takes: vec![
                MeasurementTake {
                    name: "Left.txt".into(),
                    ear: MeasurementEar::Left,
                    points: points.clone(),
                },
                MeasurementTake {
                    name: "Right.txt".into(),
                    ear: MeasurementEar::Right,
                    points,
                },
            ],
            ..Default::default()
        };
        let curves = storage
            .set_measurements(&library, &profile.id, set.clone())
            .unwrap();
        assert_eq!(curves.target, before.target);
        assert_eq!(curves.measurement_set, Some(set.clone()));
        assert!(curves.measurement_channels.is_some());
        assert_eq!(
            storage
                .get_profile(library.profiles.get(&profile.id).unwrap())
                .unwrap()
                .text,
            profile.text
        );
        let metadata = crate::CurveMetadata {
            source: "My measurements".into(),
            ..Default::default()
        };
        storage
            .set_curve_metadata(
                &library,
                &profile.id,
                CurveKind::Measurement,
                metadata.clone(),
            )
            .unwrap();
        set.output = MeasurementOutput::Merged;
        let curves = storage
            .set_measurements(&library, &profile.id, set.clone())
            .unwrap();
        assert!(curves.measurement_channels.is_none());
        assert_eq!(curves.measurement_metadata, Some(metadata));
        assert_eq!(curves.measurement_set.as_ref().unwrap().takes.len(), 2);
        let saved = fs::read(
            storage
                .profile_dir(&profile.id)
                .join("curves/measurements.json"),
        )
        .unwrap();
        let mut invalid = set.clone();
        invalid.takes.clear();
        assert!(
            storage
                .set_measurements(&library, &profile.id, invalid)
                .is_err()
        );
        assert_eq!(
            fs::read(
                storage
                    .profile_dir(&profile.id)
                    .join("curves/measurements.json")
            )
            .unwrap(),
            saved
        );
        set.takes[0].points[0].low = 1.0;
        set.takes[0].points[0].high = 1.0;
        assert!(
            storage
                .set_measurements(&library, &profile.id, set)
                .unwrap()
                .measurement_metadata
                .is_none()
        );
        assert!(
            storage
                .add_placement(&library, &profile.id, Some(&source))
                .is_err()
        );
        let restarted = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        assert_eq!(
            restarted
                .curves(&profile.id)
                .measurement_set
                .unwrap()
                .takes
                .len(),
            2
        );
        let replaced = storage
            .set_curve(&library, &profile.id, CurveKind::Measurement, Some(&source))
            .unwrap();
        assert!(replaced.measurement_set.is_none());
        storage
            .set_curve(&library, &profile.id, CurveKind::Measurement, None)
            .unwrap();
        assert!(storage.curves(&profile.id).measurement.is_none());
        assert!(storage.curves(&profile.id).target.is_some());
    }

    fn write_test_wav(path: &Path) {
        write_test_wav_channels(path, 1);
    }

    fn write_test_wav_channels(path: &Path, channels: u16) {
        let samples = vec![0_i16; 48 * channels as usize];
        let data_size = (samples.len() * 2) as u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&48_000_u32.to_le_bytes());
        bytes.extend_from_slice(&(96_000 * channels as u32).to_le_bytes());
        bytes.extend_from_slice(&(2 * channels).to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn write_test_curve_source(path: &Path) {
        let text = (0..30)
            .map(|i| format!("{},{}\n", 20 * (i + 1) * (i + 1), i))
            .collect::<String>();
        std::fs::write(path, format!("frequency,raw\n{text}")).unwrap();
    }

    fn declared_metadata() -> crate::CurveMetadata {
        crate::CurveMetadata {
            source: "  AutoEq export  ".into(),
            fixture: "B&K 5128".into(),
            compensation: crate::CurveCompensation::DiffuseField,
            baseline: "Harman 2018".into(),
            transducer: crate::CurveTransducer::OverEar,
        }
    }

    #[test]
    fn curve_metadata_roundtrips_and_is_trimmed() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "HD 650").unwrap();
        let source = temp.path().join("hd650.csv");
        write_test_curve_source(&source);
        storage
            .set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                Some(&source),
            )
            .unwrap();

        let curves = storage
            .set_curve_metadata(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                declared_metadata(),
            )
            .unwrap();
        let metadata = curves.measurement_metadata.unwrap();
        assert_eq!(metadata.source, "AutoEq export");
        assert_eq!(
            metadata.compensation,
            crate::CurveCompensation::DiffuseField
        );
        assert_eq!(metadata.transducer, crate::CurveTransducer::OverEar);

        let reloaded = storage.curves(&profile.id);
        assert_eq!(reloaded.measurement_metadata, Some(metadata));
        assert!(reloaded.target_metadata.is_none());
    }

    #[test]
    fn curves_without_metadata_sidecars_stay_loadable() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "HD 650").unwrap();
        let source = temp.path().join("hd650.csv");
        write_test_curve_source(&source);
        let curves = storage
            .set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                Some(&source),
            )
            .unwrap();
        assert!(curves.measurement.is_some());
        assert!(curves.measurement_metadata.is_none());
    }

    #[test]
    fn target_adjustment_is_saved_bounded_and_kept_with_a_new_target() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "HD 650").unwrap();
        let adjustment = crate::TargetAdjustment {
            bass_db: 3.5,
            treble_db: -2.0,
        };
        let curves = storage
            .set_target_adjustment(&library, &profile.id, adjustment)
            .unwrap();
        assert_eq!(curves.target_adjustment, adjustment);
        let source = temp.path().join("target.csv");
        write_test_curve_source(&source);
        let curves = storage
            .set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Target,
                Some(&source),
            )
            .unwrap();
        assert_eq!(curves.target_adjustment, adjustment);
        for gain in [f64::NAN, 40.0] {
            let bad = crate::TargetAdjustment {
                bass_db: gain,
                treble_db: 0.0,
            };
            assert!(
                storage
                    .set_target_adjustment(&library, &profile.id, bad)
                    .is_err()
            );
        }
        assert_eq!(storage.curves(&profile.id).target_adjustment, adjustment);
        let curves = storage
            .set_target_adjustment(&library, &profile.id, Default::default())
            .unwrap();
        assert!(curves.target_adjustment.is_neutral());
        assert!(
            !storage
                .profile_dir(&profile.id)
                .join("curves")
                .join(TARGET_ADJUSTMENT_FILE)
                .exists()
        );
    }

    #[test]
    fn malformed_metadata_sidecar_does_not_hide_the_curve() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "HD 650").unwrap();
        let source = temp.path().join("hd650.csv");
        write_test_curve_source(&source);
        storage
            .set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                Some(&source),
            )
            .unwrap();
        std::fs::write(
            storage
                .profile_dir(&profile.id)
                .join("curves")
                .join(crate::CurveKind::Measurement.metadata_file_name()),
            "{ not valid json",
        )
        .unwrap();
        let curves = storage.curves(&profile.id);
        assert_eq!(curves.measurement.unwrap().len(), 30);
        assert!(curves.measurement_metadata.is_none());
    }

    #[test]
    fn replacing_or_removing_a_curve_clears_its_provenance() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "HD 650").unwrap();
        let source = temp.path().join("hd650.csv");
        write_test_curve_source(&source);
        storage
            .set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                Some(&source),
            )
            .unwrap();
        storage
            .set_curve_metadata(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                declared_metadata(),
            )
            .unwrap();
        let sidecar = storage
            .profile_dir(&profile.id)
            .join("curves")
            .join(crate::CurveKind::Measurement.metadata_file_name());
        assert!(sidecar.exists());

        // Replacing the curve drops the old provenance.
        let replacement = temp.path().join("other.csv");
        write_test_curve_source(&replacement);
        let curves = storage
            .set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                Some(&replacement),
            )
            .unwrap();
        assert!(curves.measurement.is_some());
        assert!(curves.measurement_metadata.is_none());
        assert!(!sidecar.exists());

        // Removing the curve removes the sidecar too.
        storage
            .set_curve_metadata(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                declared_metadata(),
            )
            .unwrap();
        assert!(sidecar.exists());
        let curves = storage
            .set_curve(&library, &profile.id, crate::CurveKind::Measurement, None)
            .unwrap();
        assert!(curves.measurement.is_none());
        assert!(curves.measurement_metadata.is_none());
        assert!(!sidecar.exists());
    }

    #[test]
    fn curve_metadata_requires_a_known_profile_an_existing_curve_and_bounded_strings() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "HD 650").unwrap();

        assert!(matches!(
            storage.set_curve_metadata(
                &library,
                "no-such-profile",
                crate::CurveKind::Measurement,
                declared_metadata()
            ),
            Err(StorageError::MissingProfile(_))
        ));
        // No curve stored yet.
        assert!(matches!(
            storage.set_curve_metadata(
                &library,
                &profile.id,
                crate::CurveKind::Target,
                declared_metadata()
            ),
            Err(StorageError::InvalidProfile(_))
        ));

        let source = temp.path().join("hd650.csv");
        write_test_curve_source(&source);
        storage
            .set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Target,
                Some(&source),
            )
            .unwrap();
        let mut long_source = declared_metadata();
        long_source.source = "x".repeat(2049);
        assert!(matches!(
            storage.set_curve_metadata(
                &library,
                &profile.id,
                crate::CurveKind::Target,
                long_source
            ),
            Err(StorageError::InvalidProfile(_))
        ));
        let mut long_fixture = declared_metadata();
        long_fixture.fixture = "y".repeat(257);
        assert!(matches!(
            storage.set_curve_metadata(
                &library,
                &profile.id,
                crate::CurveKind::Target,
                long_fixture
            ),
            Err(StorageError::InvalidProfile(_))
        ));
        // Bounds are inclusive.
        let mut at_bounds = declared_metadata();
        at_bounds.source = "x".repeat(2048);
        at_bounds.fixture = "y".repeat(256);
        at_bounds.baseline = "z".repeat(256);
        storage
            .set_curve_metadata(&library, &profile.id, crate::CurveKind::Target, at_bounds)
            .unwrap();
    }

    #[test]
    fn curves_are_saved_with_the_profile_and_can_be_cleared() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "HD 650").unwrap();
        let source = temp.path().join("hd650.csv");
        let text = (0..30)
            .map(|i| format!("{},{}\n", 20 * (i + 1) * (i + 1), i))
            .collect::<String>();
        std::fs::write(&source, format!("frequency,raw\n{text}")).unwrap();
        let curves = storage
            .set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Measurement,
                Some(&source),
            )
            .unwrap();
        assert_eq!(curves.measurement.unwrap().len(), 30);
        assert!(curves.target.is_none());
        let curves = storage
            .set_curve(&library, &profile.id, crate::CurveKind::Measurement, None)
            .unwrap();
        assert!(curves.measurement.is_none());
        std::fs::write(&source, "not a curve").unwrap();
        assert!(matches!(
            storage.set_curve(
                &library,
                &profile.id,
                crate::CurveKind::Target,
                Some(&source)
            ),
            Err(StorageError::InvalidProfile(_))
        ));
    }

    #[test]
    fn placements_follow_their_measurement() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "HD 600").unwrap();
        let source = temp.path().join("take.csv");
        write_test_curve_source(&source);
        // Placements need a measurement to belong to.
        assert!(
            storage
                .add_placement(&library, &profile.id, Some(&source))
                .is_err()
        );
        let measurement = crate::CurveKind::Measurement;
        storage
            .set_curve(&library, &profile.id, measurement, Some(&source))
            .unwrap();
        for _ in 0..2 {
            storage
                .add_placement(&library, &profile.id, Some(&source))
                .unwrap();
        }
        assert_eq!(storage.curves(&profile.id).placements.len(), 2);
        for _ in 2..crate::MAX_PLACEMENTS {
            storage
                .add_placement(&library, &profile.id, Some(&source))
                .unwrap();
        }
        assert!(
            storage
                .add_placement(&library, &profile.id, Some(&source))
                .is_err()
        );
        // A new measurement is a new headphone or session: placements go.
        let curves = storage
            .set_curve(&library, &profile.id, measurement, Some(&source))
            .unwrap();
        assert!(curves.placements.is_empty());
        storage
            .add_placement(&library, &profile.id, Some(&source))
            .unwrap();
        let curves = storage.add_placement(&library, &profile.id, None).unwrap();
        assert!(curves.placements.is_empty() && curves.measurement.is_some());
    }

    #[test]
    fn replaced_impulse_responses_stay_on_this_device_only() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "Room").unwrap();
        let source = temp.path().join("room.wav");
        write_test_wav_channels(&source, 2);
        for _ in 0..3 {
            storage
                .set_convolution(&library, &profile.id, &source, ChannelSelection::All)
                .unwrap();
        }
        // The old files stay for undo, but only the one in use is shared.
        let assets = |files: Vec<String>| {
            files
                .into_iter()
                .filter(|path| path.starts_with("assets/"))
                .count()
        };
        assert_eq!(assets(storage.profile_files(&profile.id).unwrap()), 3);
        assert_eq!(
            assets(storage.shared_profile_files(&profile.id).unwrap()),
            1
        );
        storage
            .put_profile(&mut library, &profile.id, "Room", "Preamp: -1 dB", 0.0)
            .unwrap();
        assert_eq!(
            assets(storage.shared_profile_files(&profile.id).unwrap()),
            0
        );
    }

    #[test]
    fn surround_impulse_feeds_both_ears_and_reports_its_layout() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "BRIR").unwrap();
        let source = temp.path().join("hesuvi.wav");
        write_test_wav_channels(&source, 14);
        let updated = storage
            .set_convolution(&library, &profile.id, &source, ChannelSelection::Left)
            .unwrap();
        assert_eq!(
            updated.impulse_layout,
            Some(crate::ImpulseLayout::Surround71)
        );
        let parsed = parse_text(&updated.name, &updated.text);
        assert_eq!(parsed.convolutions[0].channels, ChannelSelection::All);

        let odd = temp.path().join("six.wav");
        write_test_wav_channels(&odd, 6);
        assert!(matches!(
            storage.set_convolution(&library, &profile.id, &odd, ChannelSelection::All),
            Err(StorageError::InvalidProfile(_))
        ));
    }

    #[test]
    fn imports_confine_impulses_to_the_source_folder() {
        let dir = tempfile::tempdir().unwrap();
        let store = Storage::new(dir.path().join("data"), dir.path().join("config")).unwrap();
        let mut lib = store.load_library().unwrap();
        let root = dir.path().join("import");
        fs::create_dir(&root).unwrap();
        let wav = dir.path().join("other.wav");
        write_test_wav(&wav);
        std::os::unix::fs::symlink(&wav, root.join("link.wav")).unwrap();
        let text = root.join("input.txt");
        for path in ["../other.wav", "link.wav", wav.to_str().unwrap()] {
            fs::write(&text, format!("Convolution: {path}")).unwrap();
            assert!(store.import_profile(&mut lib, &text).is_err());
        }
        assert!(lib.profiles.is_empty());
    }
    #[test]
    fn failed_manifest_preserves_text_assets_and_records() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Storage::new(dir.path().join("data"), dir.path().join("config")).unwrap();
        let mut lib = store.load_library().unwrap();
        let a = store.create_profile(&mut lib, "A").unwrap();
        store.create_profile(&mut lib, "B").unwrap();
        let source = dir.path().join("Café [L].wav");
        write_test_wav(&source);
        let original = store
            .set_convolution(&lib, &a.id, &source, ChannelSelection::All)
            .unwrap();
        assert_eq!(store.export_contents(&lib, &a.id).unwrap().files.len(), 1);
        assert_eq!(store.shared_profile_files(&a.id).unwrap().len(), 1);
        let state = store.state_path.clone();
        store.state_path = dir.path().to_owned();
        assert!(
            store
                .put_profile(&mut lib, &a.id, "X", "Preamp: -2 dB", 2.)
                .is_err()
        );
        assert!(
            store
                .write_synced_profile(&mut lib, &a.id, "X", 2., "Preamp: -2 dB", &[])
                .is_err()
        );
        assert!(store.delete_profile(&mut lib, &a.id).is_err());
        assert_eq!(lib.profiles[&a.id].name, "A");
        store.state_path = state;
        let recovered = store.load_library().unwrap();
        assert_eq!(store.list_profiles(&recovered).unwrap().len(), 2);
        assert_eq!(
            store.get_profile(&recovered.profiles[&a.id]).unwrap().text,
            original.text
        );
        assert_eq!(
            store
                .export_contents(&recovered, &a.id)
                .unwrap()
                .files
                .len(),
            1
        );
    }

    #[test]
    fn profile_roundtrip_and_atomic_update() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "AirPods").unwrap();
        let updated = storage
            .put_profile(
                &mut library,
                &profile.id,
                "AirPods",
                "Preamp: -6 dB\nFilter: ON PK Fc 1000 Hz Gain 4 dB Q 1",
                0.5,
            )
            .unwrap();
        assert!(updated.text.contains("1000"));
        assert_eq!(storage.load_library().unwrap().profiles.len(), 1);
    }

    #[test]
    fn older_state_migrates_with_an_empty_remembered_device_registry() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config");
        create_private_dirs(&config).unwrap();
        std::fs::write(
            config.join("state.json"),
            r#"{"schema_version":1,"profiles":{},"assignments":{},"bypassed_devices":[],"global_bypass":false}"#,
        )
        .unwrap();
        let storage = Storage::new(temp.path().join("data"), config).unwrap();
        let library = storage.load_library().unwrap();
        assert_eq!(library.schema_version, 3);
        assert!(library.remembered_devices.is_empty());
        assert!(library.comparison_sets.is_empty());
    }

    #[test]
    fn newer_state_schema_is_rejected_without_rewriting_it() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config");
        create_private_dirs(&config).unwrap();
        let state = config.join("state.json");
        let original = br#"{"schema_version":999,"profiles":{},"assignments":{},"bypassed_devices":[],"global_bypass":false}"#;
        std::fs::write(&state, original).unwrap();
        let storage = Storage::new(temp.path().join("data"), config).unwrap();

        assert!(matches!(
            storage.load_library(),
            Err(StorageError::UnsupportedSchema { found: 999, .. })
        ));
        assert_eq!(std::fs::read(state).unwrap(), original);
    }

    #[test]
    fn final_profile_and_non_finite_trim_are_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = Library::default();
        let profile = storage
            .create_profile(&mut library, "Only profile")
            .unwrap();

        assert!(matches!(
            storage.delete_profile(&mut library, &profile.id),
            Err(StorageError::LastProfile)
        ));
        assert!(library.profiles.contains_key(&profile.id));
        assert!(matches!(
            storage.put_profile(&mut library, &profile.id, "Only profile", "", f64::NAN),
            Err(StorageError::InvalidProfile(_))
        ));
        assert_eq!(library.profiles[&profile.id].manual_trim_db, 0.0);
    }

    #[test]
    fn export_copies_profile_and_assets() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "Convolution").unwrap();
        std::fs::write(
            storage.profile_dir(&profile.id).join("assets/left.wav"),
            b"fixture",
        )
        .unwrap();
        let destination = temp.path().join("export/profile.txt");
        storage
            .export_profile(&library, &profile.id, &destination)
            .unwrap();
        assert!(destination.exists());
        assert!(temp.path().join("export/assets/left.wav").exists());
    }

    #[test]
    fn convolution_copies_asset_and_keeps_parametric_filters() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "IR").unwrap();
        storage
            .put_profile(
                &mut library,
                &profile.id,
                "IR",
                "Filter: ON PK Fc 1000 Hz Gain 3 dB Q 1",
                0.0,
            )
            .unwrap();
        let source = temp.path().join("room.wav");
        write_test_wav(&source);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o777)).unwrap();
        }
        let updated = storage
            .set_convolution(&library, &profile.id, &source, ChannelSelection::All)
            .unwrap();
        let parsed = parse_text(&updated.name, &updated.text);
        assert_eq!(parsed.filters.len(), 1);
        assert_eq!(parsed.convolutions.len(), 1);
        assert!(parsed.convolutions[0].path.starts_with("assets"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = storage
                .profile_dir(&profile.id)
                .join(&parsed.convolutions[0].path);
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(path.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
        }
        assert!(
            storage
                .profile_dir(&profile.id)
                .join(&parsed.convolutions[0].path)
                .exists()
        );
    }

    #[test]
    fn profile_info_does_not_inspect_external_impulses() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "IR").unwrap();
        let external = temp.path().join("room.wav");
        write_test_wav(&external);
        std::fs::write(
            storage.profile_path(&profile.id),
            format!("Convolution: {}", external.display()),
        )
        .unwrap();
        assert_eq!(
            storage
                .get_profile(&library.profiles[&profile.id])
                .unwrap()
                .impulse_layout,
            None
        );
    }

    #[test]
    fn raw_profile_update_rejects_missing_or_external_convolution_assets() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = storage.load_library().unwrap();
        let profile = storage.create_profile(&mut library, "IR").unwrap();
        assert!(
            storage
                .put_profile(
                    &mut library,
                    &profile.id,
                    "IR",
                    "Convolution: assets/missing.wav",
                    0.0,
                )
                .is_err()
        );
        assert!(
            storage
                .put_profile(
                    &mut library,
                    &profile.id,
                    "IR",
                    "Convolution: /tmp/external.wav",
                    0.0,
                )
                .is_err()
        );
    }
}

fn validate_convolutions(directory: &Path, profile: &ProfileDocument) -> Result<(), StorageError> {
    if profile.convolutions.is_empty() {
        return Ok(());
    }
    if profile.convolutions.len() > 4 {
        return Err(StorageError::InvalidProfile(
            "At most four convolutions are supported".into(),
        ));
    }
    let root = fs::canonicalize(directory)?;
    for convolution in &profile.convolutions {
        if convolution.path.is_absolute() {
            return Err(StorageError::InvalidProfile(format!(
                "Convolution asset must use a portable path inside the profile: {}",
                convolution.path.display()
            )));
        }
        let requested = directory.join(&convolution.path);
        let canonical = fs::canonicalize(&requested).map_err(|_| {
            StorageError::InvalidProfile(format!(
                "Convolution asset does not exist: {}",
                convolution.path.display()
            ))
        })?;
        if !canonical.starts_with(&root) {
            return Err(StorageError::InvalidProfile(format!(
                "Convolution asset escapes the profile directory: {}",
                convolution.path.display()
            )));
        }
        crate::file_io::open_regular(&canonical, MAX_IMPORT_BYTES)?;
        let Some((frames, sample_rate, channels)) = crate::pipewire::audio_file_info(&canonical)
        else {
            return Err(StorageError::InvalidProfile(format!(
                "Could not decode convolution asset {}",
                convolution.path.display()
            )));
        };
        if frames <= 0 || !(8_000..=384_000).contains(&sample_rate) || channels == 0 {
            return Err(StorageError::InvalidProfile(format!(
                "Convolution asset is empty: {}",
                convolution.path.display()
            )));
        }
        if frames as f64 / sample_rate as f64 > 10.0 {
            return Err(StorageError::InvalidProfile(format!(
                "Convolution asset is longer than 10 seconds: {}",
                convolution.path.display()
            )));
        }
        crate::validate_impulse(channels, convolution.channels, profile.convolutions.len())
            .map_err(StorageError::InvalidProfile)?;
    }
    Ok(())
}

fn validate_text_size(text: &str) -> Result<(), StorageError> {
    if text.len() > MAX_PROFILE_BYTES {
        return Err(StorageError::InvalidProfile(
            "Profile text is too large".into(),
        ));
    }
    Ok(())
}

fn create_private_dirs(path: impl AsRef<Path>) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExportedProfile {
    pub text: String,
    pub files: Vec<(String, Vec<u8>)>,
}

impl ExportedProfile {
    pub fn write_new(&self, destination: &Path) -> Result<(), StorageError> {
        validate_text_size(&self.text)?;
        if self.files.iter().any(|(path, bytes)| {
            !is_sync_path(path) || !path.starts_with("assets/") || bytes.len() > MAX_IMPORT_BYTES
        }) {
            return Err(StorageError::InvalidProfile("Invalid export assets".into()));
        }
        if let Some(parent) = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            create_private_dirs(parent)?;
        }
        // Reserve every destination before writing any contents.
        let mut destinations = Vec::new();
        let mut created = Vec::new();
        let result = (|| -> Result<(), StorageError> {
            destinations.push((new_export_file(destination)?, self.text.as_bytes()));
            created.push(destination.to_owned());
            for (path, bytes) in &self.files {
                let path = destination
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(path);
                create_private_dirs(path.parent().unwrap())?;
                destinations.push((new_export_file(&path)?, bytes.as_slice()));
                created.push(path);
            }
            for (file, bytes) in &mut destinations {
                file.write_all(bytes)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            drop(destinations);
            for path in created {
                let _ = fs::remove_file(path);
            }
            return Err(error);
        }
        Ok(())
    }
}

fn new_export_file(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Expected a regular export file",
        ));
    }
    Ok(file)
}
