//! Profile library and editor requests shared by the native app bridges.
//!
//! The app process is the only writer of the library. It uses the desktop
//! storage layout (`state.json` plus `profiles/<id>/profile.txt` and assets),
//! so profiles move between devices unchanged.

use crate::{
    Library, ProfileAnalysis, ProfileDocument, ProfileInfo, Storage, analyze_profile,
    analyze_profile_preview, editing, parse_text, serialize_profile,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Every profile plus output assignments and bypass state.
    List,
    QuickProfiles,
    Create {
        name: String,
    },
    Put {
        sync_base: Option<String>,
        id: String,
        name: String,
        text: String,
        #[serde(default)]
        trim_db: f64,
    },
    CommitDraft {
        id: String,
        directory: PathBuf,
    },
    /// A new profile from Equalizer APO, AutoEQ or Squiglink text.
    ImportText {
        name: String,
        text: String,
    },
    ImportFile {
        path: PathBuf,
    },
    SetStereoConvolution {
        sync_base: Option<String>,
        id: String,
        path: Option<PathBuf>,
        channels: crate::ChannelSelection,
    },
    Curves {
        id: String,
    },
    SetCurve {
        id: String,
        kind: crate::CurveKind,
        path: Option<PathBuf>,
    },
    Placement {
        id: String,
        path: Option<PathBuf>,
    },
    SetTargetAdjustment {
        id: String,
        adjustment: crate::TargetAdjustment,
    },
    ReadMeasurement {
        path: PathBuf,
    },
    MeasurementTakes {
        id: String,
    },
    SetMeasurementTakes {
        id: String,
        set: crate::MeasurementSet,
    },
    ListeningPreview {
        id: String,
        text: String,
        sample_rate: f64,
        trim_db: f64,
    },
    FitBass {
        id: String,
        document: ProfileDocument,
        sample_rate: f64,
        trim_db: f64,
    },
    Delete {
        id: String,
    },
    /// Assign a profile to an output, or clear it with `profile: null`.
    Assign {
        device: String,
        profile: Option<String>,
    },
    SetComparison {
        device: String,
        bank: Option<crate::ComparisonSet>,
    },
    SetBypass {
        device: String,
        bypassed: bool,
    },
    SetGlobalBypass {
        bypassed: bool,
    },
    /// Parse text into the structured document the editor works on.
    Parse {
        name: String,
        text: String,
    },
    /// Turn an edited document back into profile text.
    Serialize {
        document: ProfileDocument,
    },
    SerializeEdit {
        document: ProfileDocument,
    },
    ToneCorrection {
        document: ProfileDocument,
        frequency: f64,
        channels: crate::ChannelSelection,
        octave: bool,
        delta_db: f64,
        /// Width of a new band as a Q; overrides `octave` and the default
        /// width for the frequency.
        #[serde(default)]
        q: Option<f64>,
        /// Highest boost a press may reach, from 0 to 12 dB; defaults to
        /// `tone_fix::BOOST_CAP_DB`.
        #[serde(default)]
        boost_cap_db: Option<f64>,
    },
    /// Frequency response and gain staging for the graph.
    Analyze {
        text: String,
        #[serde(default)]
        trim_db: f64,
        sample_rate: f64,
        #[serde(default)]
        preview: bool,
    },
    /// The same analysis for a document the editor holds.
    AnalyzeDocument {
        id: Option<String>,
        document: ProfileDocument,
        #[serde(default)]
        trim_db: f64,
        sample_rate: f64,
        #[serde(default)]
        preview: bool,
    },
    /// Bass shelf and tilt as the desktop's knobs read them.
    Tone {
        document: ProfileDocument,
    },
    /// Set the 105 Hz bass shelf (±12 dB), as the desktop's Bass knob does.
    SetBass {
        document: ProfileDocument,
        value: f64,
    },
    /// Set the tilt in dB per octave around 1 kHz.
    SetTilt {
        document: ProfileDocument,
        value: f64,
    },
    /// What the engine needs to play an output: the assigned profile's text,
    /// its directory (for convolution assets), trim, and bypass state.
    Resolve {
        device: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickProfile {
    pub id: String,
    pub name: String,
    pub activatable: bool,
    pub band_count: usize,
    pub filters: Vec<QuickFilter>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickFilter {
    pub index: usize,
    pub enabled: bool,
    pub kind: String,
    pub frequency_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

impl From<ProfileInfo> for QuickProfile {
    fn from(profile: ProfileInfo) -> Self {
        let document = parse_text(&profile.name, &profile.text);
        let band_count = document.filters.len()
            + document
                .graphic_eqs
                .iter()
                .map(|equalizer| equalizer.points.len())
                .sum::<usize>();
        let filters = document
            .filters
            .iter()
            .enumerate()
            .map(|(index, filter)| QuickFilter {
                index,
                enabled: filter.enabled,
                kind: filter.kind.apo_name().to_owned(),
                frequency_hz: filter.frequency,
                gain_db: filter.gain_db,
                q: filter.q,
            })
            .collect();
        Self {
            id: profile.id,
            name: profile.name,
            activatable: profile.activatable,
            band_count,
            filters,
        }
    }
}

#[derive(Debug, Serialize)]
struct LibraryState {
    profiles: Vec<ProfileInfo>,
    assignments: HashMap<String, String>,
    comparison_sets: HashMap<String, crate::ComparisonSet>,
    bypassed_devices: Vec<String>,
    global_bypass: bool,
}

pub type Analyze =
    fn(&ProfileDocument, Option<&Path>, f64, f64, bool) -> Result<ProfileAnalysis, String>;

/// Runs one request and returns `{"ok": ...}` or `{"error": "..."}`.
pub fn handle(data_dir: &str, config_dir: &str, request: &str) -> String {
    handle_with_analysis(data_dir, config_dir, request, None)
}

pub fn handle_with_analysis(
    data_dir: &str,
    config_dir: &str,
    request: &str,
    analyze: Option<Analyze>,
) -> String {
    let result = serde_json::from_str::<Request>(request)
        .map_err(|error| format!("invalid request: {error}"))
        .and_then(|request| run(data_dir, config_dir, request, analyze));
    match result {
        Ok(value) => json!({ "ok": value }).to_string(),
        Err(error) => json!({ "error": error }).to_string(),
    }
}

/// The sample rates an analysis may be asked for, in Hz.
const MIN_ANALYSIS_RATE: f64 = 8_000.0;
const MAX_ANALYSIS_RATE: f64 = 768_000.0;

fn run(
    data_dir: &str,
    config_dir: &str,
    request: Request,
    analyze: Option<Analyze>,
) -> Result<Value, String> {
    let response = |document: &ProfileDocument,
                    directory: Option<&Path>,
                    rate: f64,
                    trim: f64,
                    preview: bool| {
        // JSON has no NaN or infinity: an analysis holding one would reach
        // the apps as null. Keep the inputs to ones that analyze cleanly.
        if !(MIN_ANALYSIS_RATE..=MAX_ANALYSIS_RATE).contains(&rate) {
            return Err(format!("Invalid sample rate {rate} Hz."));
        }
        if !trim.is_finite() {
            return Err("Invalid trim.".to_owned());
        }
        let trim = trim.clamp(-24.0, 24.0);
        if let Some(analyze) = analyze {
            analyze(document, directory, rate, trim, preview)
        } else if preview {
            Ok(analyze_profile_preview(document, rate, trim))
        } else {
            Ok(analyze_profile(document, rate, trim))
        }
    };
    // Requests that never touch storage.
    match &request {
        Request::Parse { name, text } => return to_value(&parse_text(name.as_str(), text)),
        Request::Serialize { document } => return Ok(Value::String(serialize_profile(document))),
        Request::SerializeEdit { document } => {
            return Ok(json!({
                "text": serialize_profile(document),
                "tone": tone_controls(document),
            }));
        }
        Request::ToneCorrection {
            document,
            frequency,
            channels,
            octave,
            delta_db,
            q,
            boost_cap_db,
        } => {
            if !(20.0..=20_000.0).contains(frequency)
                || ![-3.0, -1.0, 1.0, 3.0].contains(delta_db)
                || q.is_some_and(|q| !(0.1..=30.0).contains(&q))
                || boost_cap_db.is_some_and(|cap| !(0.0..=12.0).contains(&cap))
            {
                return Err("Invalid tone correction.".into());
            }
            use editing::tone_fix;
            let mut edited = document.clone();
            let width = if let Some(q) = q {
                tone_fix::octaves_for_q(*q)
            } else if *octave {
                1.0
            } else {
                tone_fix::octaves_for_q(tone_fix::q_at(*frequency))
            };
            let outcome = tone_fix::apply_with_cap(
                &mut edited,
                *frequency,
                width,
                *channels,
                *delta_db,
                boost_cap_db.unwrap_or(tone_fix::BOOST_CAP_DB),
                |current| {
                    [crate::Channel::Left, crate::Channel::Right]
                        .into_iter()
                        .filter(|ear| channels.contains(*ear))
                        .all(|ear| {
                            current.filters_for(ear).count() < crate::MAX_FILTERS_PER_CHANNEL
                        })
                },
            )
            .ok_or("The profile has reached its band limit.")?;
            return Ok(json!({
                "document": (edited != *document).then_some(edited),
                "capped": outcome.capped,
                "index": outcome.index,
            }));
        }
        Request::Analyze {
            text,
            trim_db,
            sample_rate,
            preview,
        } => {
            let document = parse_text("", text);
            return to_value(&response(
                &document,
                None,
                *sample_rate,
                *trim_db,
                *preview,
            )?);
        }
        Request::AnalyzeDocument {
            id,
            document,
            trim_db,
            sample_rate,
            preview,
        } => {
            let directory = id
                .as_ref()
                .map(|id| {
                    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                        return Err("Invalid profile id");
                    }
                    Ok(Path::new(data_dir).join("profiles").join(id))
                })
                .transpose()?;
            return to_value(&response(
                document,
                directory.as_deref(),
                *sample_rate,
                *trim_db,
                *preview,
            )?);
        }
        Request::ReadMeasurement { path } => {
            let name = path
                .file_name()
                .ok_or("missing measurement filename")?
                .to_string_lossy();
            let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
            return to_value(&crate::MeasurementTake {
                ear: crate::measurement_ear_hint(&name).unwrap_or(crate::MeasurementEar::Both),
                name: name.into_owned(),
                points: crate::parse_curve(&text, crate::CurveKind::Measurement)?,
            });
        }
        Request::Tone { document } => return Ok(tone_controls(document)),
        Request::SetBass { document, value } => {
            let mut document = document.clone();
            editing::set_bass(&mut document, *value)?;
            return to_value(&document);
        }
        Request::SetTilt { document, value } => {
            let mut document = document.clone();
            editing::set_tilt(&mut document, *value)?;
            return to_value(&document);
        }
        _ => {}
    }

    let storage = Storage::new(PathBuf::from(data_dir), PathBuf::from(config_dir))
        .map_err(|error| error.to_string())?;
    let mut library = storage.load_library().map_err(|error| error.to_string())?;
    if let Request::Put {
        id,
        sync_base: Some(base),
        ..
    }
    | Request::SetStereoConvolution {
        id,
        sync_base: Some(base),
        ..
    } = &request
    {
        library.check_sync_base(id, base)?;
    }
    let value = match request {
        Request::List => to_value(&state(&storage, &library)?)?,
        Request::QuickProfiles => {
            let profiles = storage
                .list_profiles(&library)
                .map_err(|error| error.to_string())?;
            to_value(
                &profiles
                    .into_iter()
                    .map(QuickProfile::from)
                    .collect::<Vec<_>>(),
            )?
        }
        Request::Create { name } => to_value(
            &storage
                .create_profile(&mut library, &name)
                .map_err(|error| error.to_string())?,
        )?,
        Request::Put {
            sync_base: _,
            id,
            name,
            text,
            trim_db,
        } => to_value(
            &storage
                .put_profile(&mut library, &id, &name, &text, trim_db)
                .map_err(|error| error.to_string())?,
        )?,
        Request::CommitDraft { id, directory } => {
            if !library.profiles.contains_key(&id) {
                return Err(format!("no profile {id}"));
            }
            let draft =
                Storage::new(directory.clone(), directory).map_err(|error| error.to_string())?;
            let draft_library = draft.load_library().map_err(|error| error.to_string())?;
            let record = draft_library
                .profiles
                .get(&id)
                .ok_or_else(|| format!("no draft {id}"))?;
            let profile = draft
                .get_profile(record)
                .map_err(|error| error.to_string())?;
            let files = draft
                .profile_files(&id)
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|path| {
                    std::fs::read(draft.profile_dir(&id).join(&path)).map(|data| (path, data))
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            to_value(
                &storage
                    .write_synced_profile(
                        &mut library,
                        &id,
                        &profile.name,
                        profile.manual_trim_db,
                        &profile.text,
                        &files,
                    )
                    .map_err(|error| error.to_string())?,
            )?
        }
        Request::ImportText { name, text } => {
            let parsed = parse_text(name.as_str(), &text);
            if !parsed.convolutions.is_empty() {
                return Err(
                    "This profile uses convolution. Import it with its impulse file.".into(),
                );
            }
            let created = storage
                .create_profile(&mut library, &name)
                .map_err(|error| error.to_string())?;
            match storage.put_profile(&mut library, &created.id, &created.name, &text, 0.0) {
                Ok(info) => to_value(&info)?,
                Err(error) => {
                    // Leave no empty profile behind when the text is invalid.
                    let _ = storage.delete_profile(&mut library, &created.id);
                    return Err(error.to_string());
                }
            }
        }
        Request::ImportFile { path } => to_value(
            &storage
                .import_profile(&mut library, &path)
                .map_err(|error| error.to_string())?,
        )?,
        Request::SetStereoConvolution {
            id, path, channels, ..
        } => {
            let record = library
                .profiles
                .get(&id)
                .ok_or_else(|| format!("no profile {id}"))?;
            let profile = if let Some(path) = path {
                let (_, _, count) = crate::pipewire::audio_file_info(&path).ok_or(
                    "Could not read the impulse response. Choose a valid WAV, AIFF, or CAF file.",
                )?;
                if !matches!(count, 1 | 2 | 4) {
                    return Err(
                        "Choose a mono, stereo, or four-channel true stereo impulse response."
                            .into(),
                    );
                }
                storage.set_convolution(&library, &id, &path, channels)
            } else {
                let profile = storage
                    .get_profile(record)
                    .map_err(|error| error.to_string())?;
                let mut document = parse_text(&profile.name, &profile.text);
                if document.convolutions.is_empty() {
                    return to_value(&profile);
                }
                document.convolutions.clear();
                storage.put_profile(
                    &mut library,
                    &id,
                    &profile.name,
                    &serialize_profile(&document),
                    profile.manual_trim_db,
                )
            }
            .map_err(|error| error.to_string())?;
            to_value(&profile)?
        }
        Request::Curves { id } => {
            let curves = profile_curves(&storage, &library, &id)?;
            to_value(&crate::listening::CurveOverview::from(&curves))?
        }
        Request::SetCurve { id, kind, path } => {
            let curves = storage
                .set_curve(&library, &id, kind, path.as_deref())
                .map_err(|error| error.to_string())?;
            to_value(&crate::listening::CurveOverview::from(&curves))?
        }
        Request::Placement { id, path } => {
            let curves = storage
                .add_placement(&library, &id, path.as_deref())
                .map_err(|error| error.to_string())?;
            to_value(&crate::listening::CurveOverview::from(&curves))?
        }
        Request::SetTargetAdjustment { id, adjustment } => {
            let curves = storage
                .set_target_adjustment(&library, &id, adjustment)
                .map_err(|error| error.to_string())?;
            to_value(&crate::listening::CurveOverview::from(&curves))?
        }
        Request::MeasurementTakes { id } => {
            let curves = profile_curves(&storage, &library, &id)?;
            let takes = curves
                .measurement_set
                .unwrap_or_else(|| crate::MeasurementSet {
                    takes: curves
                        .measurement
                        .into_iter()
                        .chain(curves.placements)
                        .enumerate()
                        .map(|(index, points)| crate::MeasurementTake {
                            name: if index == 0 {
                                "Measurement".into()
                            } else {
                                format!("Placement {index}")
                            },
                            ear: crate::MeasurementEar::Both,
                            points,
                        })
                        .collect(),
                    ..crate::MeasurementSet::default()
                });
            to_value(&takes)?
        }
        Request::SetMeasurementTakes { id, set } => {
            let curves = storage
                .set_measurements(&library, &id, set)
                .map_err(|error| error.to_string())?;
            to_value(&crate::listening::CurveOverview::from(&curves))?
        }
        Request::ListeningPreview {
            id,
            text,
            sample_rate,
            trim_db,
        } => {
            let curves = profile_curves(&storage, &library, &id)?;
            let document = parse_text("", &text);
            let directory = storage.profile_dir(&id);
            let analysis = response(
                &document,
                Some(directory.as_path()),
                sample_rate,
                trim_db,
                true,
            )?;
            let overlay = crate::listening::curve_overlay(&curves, &analysis);
            json!({ "analysis": analysis, "overlay": overlay })
        }
        Request::FitBass {
            id,
            document,
            sample_rate,
            trim_db,
        } => {
            let curves = profile_curves(&storage, &library, &id)?;
            if analyze.is_none() && !document.convolutions.is_empty() {
                return Err("Bass fitting is unavailable for this impulse response.".into());
            }
            let directory = storage.profile_dir(&id);
            let analysis = response(
                &document,
                Some(directory.as_path()),
                sample_rate,
                trim_db,
                true,
            )?;
            to_value(&crate::listening::fit_profile_bass(
                &curves, &document, &analysis,
            )?)?
        }
        Request::Delete { id } => {
            storage
                .delete_profile(&mut library, &id)
                .map_err(|error| error.to_string())?;
            to_value(&state(&storage, &library)?)?
        }
        Request::Assign { device, profile } => {
            match profile {
                Some(id) => {
                    if !library.profiles.contains_key(&id) {
                        return Err(format!("no profile {id}"));
                    }
                    library.assignments.insert(device.clone(), id);
                }
                None => {
                    library.assignments.remove(&device);
                }
            }
            if let Some(bank) = library.comparison_sets.get_mut(&device) {
                bank.enabled = false;
            }
            save(&storage, &library)?;
            to_value(&state(&storage, &library)?)?
        }
        Request::SetComparison { device, bank } => {
            if let Some(bank) = bank {
                let unique = bank.profile_ids.iter().collect::<HashSet<_>>();
                if !(2..=crate::MAX_COMPARISON_PROFILES).contains(&unique.len())
                    || unique.len() != bank.profile_ids.len()
                    || !bank.profile_ids.contains(&bank.active_profile_id)
                    || !bank.profile_ids.iter().all(|id| {
                        id == crate::COMPARISON_BYPASS_ID || library.profiles.contains_key(id)
                    })
                {
                    return Err("Choose 2–9 unique comparison candidates.".into());
                }
                library.comparison_sets.insert(device, bank);
            } else {
                library.comparison_sets.remove(&device);
            }
            save(&storage, &library)?;
            to_value(&state(&storage, &library)?)?
        }
        Request::SetBypass { device, bypassed } => {
            if bypassed {
                library.bypassed_devices.insert(device);
            } else {
                library.bypassed_devices.remove(&device);
            }
            save(&storage, &library)?;
            to_value(&state(&storage, &library)?)?
        }
        Request::SetGlobalBypass { bypassed } => {
            library.global_bypass = bypassed;
            save(&storage, &library)?;
            to_value(&state(&storage, &library)?)?
        }
        Request::Resolve { device } => resolve(&storage, &library, &device)?,
        Request::Parse { .. }
        | Request::Serialize { .. }
        | Request::SerializeEdit { .. }
        | Request::ToneCorrection { .. }
        | Request::Analyze { .. }
        | Request::AnalyzeDocument { .. }
        | Request::ReadMeasurement { .. }
        | Request::Tone { .. }
        | Request::SetBass { .. }
        | Request::SetTilt { .. } => unreachable!("handled above"),
    };
    Ok(value)
}

fn tone_controls(document: &ProfileDocument) -> Value {
    json!({
        "bass_db": editing::bass_db(document),
        "tilt_db_per_octave": editing::tilt_db_per_octave(document),
    })
}

fn profile_curves(storage: &Storage, library: &Library, id: &str) -> Result<crate::Curves, String> {
    if !library.profiles.contains_key(id) {
        return Err(format!("no profile {id}"));
    }
    Ok(storage.curves(id))
}

fn resolve(storage: &Storage, library: &Library, device: &str) -> Result<Value, String> {
    if library.global_bypass {
        return Ok(json!({ "engine_off": true }));
    }
    let Some(id) = library
        .assignments
        .get(device)
        .filter(|id| library.profiles.contains_key(*id))
    else {
        return Ok(json!({ "engine_off": true }));
    };
    let record = &library.profiles[id];
    let text = std::fs::read_to_string(storage.profile_path(id)).map_err(|e| e.to_string())?;
    Ok(json!({
        "engine_off": false,
        "profile_id": id,
        "name": record.name,
        "text": text,
        "profile_dir": storage.profile_dir(id),
        "trim_db": record.manual_trim_db,
        "bypassed": library.bypassed_devices.contains(device),
    }))
}

fn state(storage: &Storage, library: &Library) -> Result<LibraryState, String> {
    let mut bypassed_devices = library.bypassed_devices.iter().cloned().collect::<Vec<_>>();
    bypassed_devices.sort();
    Ok(LibraryState {
        profiles: storage
            .list_profiles(library)
            .map_err(|error| error.to_string())?,
        assignments: library.assignments.clone(),
        comparison_sets: library.comparison_sets.clone(),
        bypassed_devices,
        global_bypass: library.global_bypass,
    })
}

fn save(storage: &Storage, library: &Library) -> Result<(), String> {
    storage
        .save_library(library)
        .map_err(|error| error.to_string())
}

fn to_value<T: Serialize>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(dir: &tempfile::TempDir, request: Value) -> Value {
        let data = dir.path().join("data");
        let config = dir.path().join("config");
        let response = handle(
            data.to_str().unwrap(),
            config.to_str().unwrap(),
            &request.to_string(),
        );
        serde_json::from_str(&response).unwrap()
    }

    #[test]
    fn stale_draft_cannot_overwrite_a_pull() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = Storage::new(tmp.path().join("data"), tmp.path().join("config")).unwrap();
        let mut lib = storage.load_library().unwrap();
        let p = storage.create_profile(&mut lib, "Room").unwrap();
        storage
            .write_synced_profile(&mut lib, &p.id, "Room", 0., "Preamp: -6 dB", &[])
            .unwrap();
        let result = call(
            &tmp,
            json!({"op":"put","id":p.id,"sync_base":p.sync_base,"name":"Draft","text":"Preamp: -3 dB"}),
        );
        assert!(result["error"].as_str().unwrap().contains("sync"));
        assert_eq!(
            storage.get_profile(&lib.profiles[&p.id]).unwrap().text,
            "Preamp: -6 dB"
        );
    }
    #[test]
    fn imported_text_can_be_assigned_and_resolved_for_an_output() {
        let dir = tempfile::tempdir().unwrap();
        let text = "Preamp: -3 dB\nFilter 1: ON PK Fc 1000 Hz Gain -9 dB Q 8\n";
        let imported = call(
            &dir,
            json!({"op": "import_text", "name": "Arya", "text": text}),
        );
        let id = imported["ok"]["id"].as_str().unwrap().to_owned();
        call(
            &dir,
            json!({"op": "assign", "device": "usb:Apple", "profile": id}),
        );
        let resolved = call(&dir, json!({"op": "resolve", "device": "usb:Apple"}));
        assert_eq!(resolved["ok"]["engine_off"], false);
        assert_eq!(resolved["ok"]["text"], text);
        let other = call(&dir, json!({"op": "resolve", "device": "speaker"}));
        assert_eq!(other["ok"]["engine_off"], true);
        call(&dir, json!({"op": "set_global_bypass", "bypassed": true}));
        let off = call(&dir, json!({"op": "resolve", "device": "usb:Apple"}));
        assert_eq!(off["ok"]["engine_off"], true);
    }

    #[test]
    fn invalid_imports_report_the_error_and_leave_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        call(&dir, json!({"op": "create", "name": "Keep"}));
        let response = call(
            &dir,
            json!({"op": "import_text", "name": "Bad", "text": "Filter 1: ON PK Fc banana"}),
        );
        assert!(response["error"].is_string());
        let listed = call(&dir, json!({"op": "list"}));
        assert_eq!(listed["ok"]["profiles"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_tone_correction_takes_a_chosen_width_and_names_its_band() {
        let dir = tempfile::tempdir().unwrap();
        let text = "Filter 1: ON PK Fc 100 Hz Gain -2 dB Q 1\n";
        let document = call(&dir, json!({"op": "parse", "name": "", "text": text}))["ok"].clone();
        let correct = |document: &Value, frequency: f64, q: Option<f64>| {
            call(
                &dir,
                json!({"op": "tone_correction", "document": document, "frequency": frequency,
                       "channels": "All", "octave": false, "delta_db": -3.0, "q": q}),
            )
        };
        let added = correct(&document, 2_000.0, Some(6.0));
        assert_eq!(added["ok"]["index"], 1);
        let band = &added["ok"]["document"]["filters"][1];
        assert!((band["q"].as_f64().unwrap() - 6.0).abs() < 0.01, "{band}");
        assert_eq!(band["gain_db"], -3.0);
        // Within a twelfth of an octave, the press adjusts the existing band.
        let adjusted = correct(&document, 102.0, None);
        assert_eq!(adjusted["ok"]["index"], 0);
        assert_eq!(adjusted["ok"]["document"]["filters"][0]["gain_db"], -5.0);
        assert!(correct(&document, 2_000.0, Some(0.0))["error"].is_string());
    }

    #[test]
    fn a_tone_correction_can_allow_a_higher_boost() {
        let dir = tempfile::tempdir().unwrap();
        let mut document = call(&dir, json!({"op": "parse", "name": "", "text": ""}))["ok"].clone();
        let boost = |document: &Value, cap: Option<f64>| {
            call(
                &dir,
                json!({"op": "tone_correction", "document": document, "frequency": 4_000.0,
                       "channels": "All", "octave": false, "delta_db": 3.0, "boost_cap_db": cap}),
            )["ok"]
                .clone()
        };
        for _ in 0..3 {
            document = boost(&document, Some(10.0))["document"].clone();
        }
        let fourth = boost(&document, Some(10.0));
        assert_eq!(fourth["capped"], true);
        assert_eq!(fourth["document"]["filters"][0]["gain_db"], 10.0);
        // Without the option, the desktop's +3 dB still applies.
        let fresh = call(&dir, json!({"op": "parse", "name": "", "text": ""}))["ok"].clone();
        let once = boost(&fresh, None);
        let held = boost(&once["document"], None);
        assert_eq!(held["capped"], true);
        assert!(held["document"].is_null());
    }

    fn has_null(value: &Value) -> bool {
        match value {
            Value::Null => true,
            Value::Array(items) => items.iter().any(has_null),
            Value::Object(fields) => fields.values().any(has_null),
            _ => false,
        }
    }

    #[test]
    fn analysis_never_sends_null_for_a_non_finite_number() {
        let dir = tempfile::tempdir().unwrap();
        // Thousands of +60 dB preamps, and a parser-valid wide band just
        // below Nyquist whose bandwidth term overflows.
        let text = "Preamp: 60 dB\n".repeat(20_000)
            + "Filter: ON PK Fc 23990 Hz Gain 6 dB BW Oct 13\n\
               Filter: ON LP Fc 23990 Hz BW Oct 13\n";
        for preview in [false, true] {
            let analysis = call(
                &dir,
                json!({"op": "analyze", "text": text, "sample_rate": 48_000.0, "preview": preview}),
            );
            assert!(analysis["ok"].is_object(), "{analysis}");
            assert!(!has_null(&analysis["ok"]), "{analysis}");
        }
        for (rate, trim) in [(0.0, 0.0), (-48_000.0, 0.0), (1e12, 0.0)] {
            let analysis = call(
                &dir,
                json!({"op": "analyze", "text": "", "sample_rate": rate, "trim_db": trim}),
            );
            assert!(analysis["error"].is_string(), "{rate} Hz: {analysis}");
        }
        let analysis = call(
            &dir,
            json!({"op": "analyze", "text": "", "sample_rate": 48_000.0, "trim_db": 1e300}),
        );
        assert_eq!(analysis["ok"]["manual_trim_db"], 24.0);
    }

    #[test]
    fn bass_uses_the_desktop_shelf() {
        let dir = tempfile::tempdir().unwrap();
        let parsed = call(&dir, json!({"op": "parse", "name": "x", "text": ""}));
        let set = call(
            &dir,
            json!({"op": "set_bass", "document": parsed["ok"], "value": 4.0}),
        );
        let tone = call(&dir, json!({"op": "tone", "document": set["ok"]}));
        assert_eq!(tone["ok"]["bass_db"], 4.0);
        assert_eq!(set["ok"]["filters"][0]["frequency"], 105.0);
        let too_much = call(
            &dir,
            json!({"op": "set_bass", "document": parsed["ok"], "value": 40.0}),
        );
        assert!(too_much["error"].is_string());
    }

    #[test]
    fn documents_round_trip_through_parse_and_serialize() {
        let dir = tempfile::tempdir().unwrap();
        let text = "Preamp: -3 dB\nFilter 1: ON PK Fc 1000 Hz Gain -9 dB Q 8\n";
        let parsed = call(&dir, json!({"op": "parse", "name": "x", "text": text}));
        let document = parsed["ok"].clone();
        let serialized = call(&dir, json!({"op": "serialize", "document": document}));
        let reparsed = call(
            &dir,
            json!({"op": "parse", "name": "x", "text": serialized["ok"]}),
        );
        assert_eq!(reparsed["ok"]["filters"], document["filters"]);
    }
}
