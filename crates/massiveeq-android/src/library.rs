//! Profile library requests from the app UI, as JSON in and JSON out.
//!
//! The app process is the only writer of the library. It uses the desktop
//! storage layout (`state.json` plus `profiles/<id>/profile.txt` and assets),
//! so profiles move between devices unchanged.

use massiveeq_core::{
    Library, ProfileDocument, ProfileInfo, Storage, analyze_profile, analyze_profile_preview,
    editing, parse_text, serialize_profile,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf};

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Every profile plus output assignments and bypass state.
    List,
    Create {
        name: String,
    },
    Put {
        id: String,
        name: String,
        text: String,
        #[serde(default)]
        trim_db: f64,
    },
    /// A new profile from Equalizer APO, AutoEQ or Squiglink text.
    ImportText {
        name: String,
        text: String,
    },
    Delete {
        id: String,
    },
    /// Assign a profile to an output, or clear it with `profile: null`.
    Assign {
        device: String,
        profile: Option<String>,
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

#[derive(Debug, Serialize)]
struct LibraryState {
    profiles: Vec<ProfileInfo>,
    assignments: HashMap<String, String>,
    bypassed_devices: Vec<String>,
    global_bypass: bool,
}

/// Runs one request and returns `{"ok": ...}` or `{"error": "..."}`.
pub fn handle(data_dir: &str, config_dir: &str, request: &str) -> String {
    let result = serde_json::from_str::<Request>(request)
        .map_err(|error| format!("invalid request: {error}"))
        .and_then(|request| run(data_dir, config_dir, request));
    match result {
        Ok(value) => json!({ "ok": value }).to_string(),
        Err(error) => json!({ "error": error }).to_string(),
    }
}

fn run(data_dir: &str, config_dir: &str, request: Request) -> Result<Value, String> {
    // Requests that never touch storage.
    match &request {
        Request::Parse { name, text } => return to_value(&parse_text(name.as_str(), text)),
        Request::Serialize { document } => return Ok(Value::String(serialize_profile(document))),
        Request::Analyze {
            text,
            trim_db,
            sample_rate,
            preview,
        } => {
            let document = parse_text("", text);
            let analysis = if *preview {
                analyze_profile_preview(&document, *sample_rate, *trim_db)
            } else {
                analyze_profile(&document, *sample_rate, *trim_db)
            };
            return to_value(&analysis);
        }
        Request::AnalyzeDocument {
            document,
            trim_db,
            sample_rate,
            preview,
        } => {
            let analysis = if *preview {
                analyze_profile_preview(document, *sample_rate, *trim_db)
            } else {
                analyze_profile(document, *sample_rate, *trim_db)
            };
            return to_value(&analysis);
        }
        Request::Tone { document } => {
            return Ok(json!({
                "bass_db": editing::bass_db(document),
                "tilt_db_per_octave": editing::tilt_db_per_octave(document),
            }));
        }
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
    let value = match request {
        Request::List => to_value(&state(&storage, &library)?)?,
        Request::Create { name } => to_value(
            &storage
                .create_profile(&mut library, &name)
                .map_err(|error| error.to_string())?,
        )?,
        Request::Put {
            id,
            name,
            text,
            trim_db,
        } => to_value(
            &storage
                .put_profile(&mut library, &id, &name, &text, trim_db)
                .map_err(|error| error.to_string())?,
        )?,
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
                    library.assignments.insert(device, id);
                }
                None => {
                    library.assignments.remove(&device);
                }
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
        | Request::Analyze { .. }
        | Request::AnalyzeDocument { .. }
        | Request::Tone { .. }
        | Request::SetBass { .. }
        | Request::SetTilt { .. } => unreachable!("handled above"),
    };
    Ok(value)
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
